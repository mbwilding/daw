//! Finding installed plugins. Each file is checked in its own process, so a plugin that
//! crashes while loading is listed as failed instead of taking the app down.

use crate::app::State;
use daw_core::PluginFormat;
use daw_engine::daw_host::{self, Catalog, PluginInfo};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const SUBCOMMAND: &str = "scan-plugin";
const PATIENCE: Duration = Duration::from_secs(30);

pub fn catalog_path() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("plugins.yaml"))
}

/// The app's own folder of JS effects, the only place they're found.
pub fn js_folder() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("Effects"))
}

/// Make the app's JS effects folder and tell the host about it. Call before loading the
/// catalog or any plugin.
pub fn init() {
    if let Some(dir) = js_folder() {
        let _ = std::fs::create_dir_all(&dir);
        daw_host::set_js_folder(dir);
    }
}

fn format_name(f: PluginFormat) -> String {
    format!("{f:?}")
}

/// The child side of an isolated check: describe one file and print what it holds.
pub fn scan_one(format: &str, path: &Path) -> ExitCode {
    let Some(format) = PluginFormat::ALL.into_iter().find(|f| format_name(*f) == format) else {
        println!("unknown format {format}");
        return ExitCode::from(2);
    };
    match daw_host::describe(format, path) {
        Ok(found) => {
            print!("{}", daw_core::yaml::to_string(&found).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(e) => {
            print!("{}", e.0);
            ExitCode::from(2)
        }
    }
}

fn describe_apart(format: PluginFormat, path: &Path) -> daw_host::Result<Vec<PluginInfo>> {
    let fail = |m: &str| daw_host::Error(m.to_string());
    let exe = std::env::current_exe().map_err(|e| fail(&e.to_string()))?;
    let mut child = Command::new(exe).arg(SUBCOMMAND).arg(format_name(format)).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| fail(&e.to_string()))?;
    let mut out = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    match status {
        None => Err(fail("took too long to load")),
        Some(s) if s.success() => serde_yaml_ng::from_str(&text).map_err(|e| fail(&e.to_string())),
        Some(s) if s.code() == Some(2) => Err(fail(text.trim())),
        Some(_) => Err(fail("crashed while loading")),
    }
}

/// Scan every format's usual folders off the main thread: only files that are new or changed
/// since `known`, or every file without it.
fn scan(known: Option<Catalog>, folders: daw_core::settings::PluginFolders) -> Receiver<Catalog> {
    let (done, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("plugin-scan".into())
        .spawn(move || {
            init();
            let _ = done.send(daw_host::update_in(&known.unwrap_or_default(), |format| folders.for_format(format), describe_apart));
        })
        .expect("spawn plugin scan");
    rx
}

impl State {
    /// Check every plugin file again, and say what was found.
    pub fn rescan_plugins(&mut self) {
        if self.plugin_scan.is_none() {
            self.plugin_scan = Some(scan(None, self.settings.plugin_folders.clone()));
            self.plugin_scan_quiet = false;
            self.notice = Some("Looking for plugins…".into());
        }
    }

    /// Check only new or changed plugin files in the background, saying something only when
    /// that finds something.
    pub fn refresh_plugins(&mut self) {
        if self.plugin_scan.is_none() {
            self.plugin_scan = Some(scan(Some(self.catalog.clone()), self.settings.plugin_folders.clone()));
            self.plugin_scan_quiet = true;
        }
    }

    /// Coalesce changes while the startup scan is still running.
    pub(crate) fn plugin_folders_changed(&mut self) {
        if self.plugin_scan.is_some() {
            self.plugin_scan_again = true;
        } else {
            self.refresh_plugins();
        }
    }

    /// Take a finished scan. Returns whether one finished.
    pub fn plugin_scan_poll(&mut self) -> bool {
        let catalog = match self.plugin_scan.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(c)) => c,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.plugin_scan = None;
                self.notice = Some("The plug-in scan stopped unexpectedly.".into());
                if std::mem::take(&mut self.plugin_scan_again) {
                    self.refresh_plugins();
                }
                return true;
            }
            _ => return false,
        };
        self.plugin_scan = None;
        if std::mem::take(&mut self.plugin_scan_again) {
            self.plugin_scan = Some(scan(Some(catalog), self.settings.plugin_folders.clone()));
            return true;
        }
        if catalog == self.catalog {
            return false;
        }
        if let Some(path) = catalog_path() {
            let _ = catalog.save(&path);
        }
        let added = catalog.plugins.iter().filter(|p| !self.catalog.plugins.iter().any(|q| q.format == p.format && q.id == p.id)).count();
        let broken = catalog.failed.iter().filter(|f| !self.catalog.failed.iter().any(|g| g.path == f.path)).count();
        let found = if self.plugin_scan_quiet {
            match (added, broken) {
                (0, 0) => None,
                (n, 0) => Some(format!("Found {n} new plugin(s)")),
                (n, f) => Some(format!("Found {n} new plugin(s); {f} file(s) couldn't be loaded")),
            }
        } else {
            Some(match (catalog.plugins.len(), catalog.failed.len()) {
                (n, 0) => format!("Found {n} plugin(s)"),
                (n, f) => format!("Found {n} plugin(s); {f} file(s) couldn't be loaded"),
            })
        };
        if found.is_some() {
            self.notice = found;
        }
        let changed = catalog.plugins != self.catalog.plugins;
        self.catalog = catalog;
        if changed {
            if let Some(e) = self.engine.as_mut() {
                e.set_catalog(self.catalog.clone());
            }
            self.sync();
        }
        true
    }

    /// Write changed plugin settings into the project.
    pub fn capture_plugins(&mut self) {
        if self.engine.as_mut().is_some_and(|e| e.capture(&mut self.project)) {
            self.changes += 1;
        }
    }
}
