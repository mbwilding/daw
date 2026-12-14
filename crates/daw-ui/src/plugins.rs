//! Finding installed plugins. Each file is checked in its own process, so a plugin that
//! crashes while loading is listed as failed instead of taking the app down.

use crate::app::State;
use daw_core::PluginFormat;
use daw_engine::daw_host::{self, Catalog, PluginInfo};
use std::io::{Read, Write};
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
    let all = crate::dirs::settings().is_some_and(|p| daw_core::settings::Settings::load(&p).isolate_plugins);
    configure_protection(all);
    if let Some(dir) = js_folder() {
        let _ = std::fs::create_dir_all(&dir);
        daw_host::set_js_folder(dir);
    }
}

pub(crate) fn configure_protection(all: bool) {
    daw_host::protection::configure(crate::dirs::data().map(|p| p.join("plugin-startup")), all);
}

fn format_name(f: PluginFormat) -> String {
    format!("{f:?}")
}

/// Keep stdin open for the lifetime of an isolated plug-in check. If the
/// parent exits during a stalled plug-in call, its timeout loop is gone too.
pub(crate) fn isolated(exe: PathBuf) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::piped());
    cmd
}

pub(crate) fn watch_parent(watch: bool) {
    if watch {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            // Plug-in initialization can hold the loader lock. Avoid running
            // third-party teardown while another thread is still inside it.
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
                TerminateProcess(GetCurrentProcess(), 1);
            }
            std::process::exit(1);
        });
    }
}

/// The child side of an isolated check: describe one file and print what it holds.
pub fn scan_one(format: &str, path: &Path, watch: bool) -> ExitCode {
    watch_parent(watch);
    // The parent can exit while a background scan is still loading a plug-in.
    // A closed result pipe is a canceled scan and should never trigger a crash report.
    let result = match PluginFormat::ALL.into_iter().find(|f| format_name(*f) == format) {
        Some(f) => if !watch && daw_host::worker::requires_legacy_layout(f, path) {
            describe_apart(f, path)
        } else {
            daw_host::describe(f, path)
        }.map_err(|e| e.0)
            .and_then(|found| daw_core::yaml::to_string(&found).map_err(|e| e.to_string())),
        None => Err(format!("unknown format {format}")),
    };
    let (text, status) = match result {
        Ok(text) => (text, ExitCode::SUCCESS),
        Err(message) => (message, ExitCode::from(2)),
    };
    let mut out = std::io::stdout().lock();
    if out.write_all(text.as_bytes()).and_then(|_| out.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    status
}

fn describe_apart(format: PluginFormat, path: &Path) -> daw_host::Result<Vec<PluginInfo>> {
    let fail = |m: &str| daw_host::Error(m.to_string());
    let exe = std::env::current_exe().map_err(|e| fail(&e.to_string()))?;
    let mut cmd = isolated(exe);
    cmd.arg(SUBCOMMAND).arg("--watch-parent").arg(format_name(format)).arg(path).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = daw_host::worker::Worker::spawn(&mut cmd, format, path).map_err(|e| fail(&e.to_string()))?;
    let mut out = child.take_stdout().expect("piped stdout");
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
        #[cfg(windows)]
        Some(s) if s.code() == Some(0xc0000005u32 as i32) => Err(fail("access violation while loading (0xC0000005)")),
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PendingScan {
    Refresh,
    Full,
}

impl State {
    pub(crate) fn rescan_label(&self) -> &'static str {
        if self.plugin_scan_again == Some(PendingScan::Full) {
            "Rescan queued"
        } else if self.plugin_scan.is_some() && !self.plugin_scan_quiet {
            "Rescanning plugins…"
        } else {
            "Rescan plugins"
        }
    }

    pub fn retry_failed_plugins(&mut self) {
        if self.plugin_scan.is_some() || self.catalog.failed.is_empty() {
            return;
        }
        let mut catalog = self.catalog.clone();
        let (done, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("plugin-retry".into()).spawn(move || {
            init();
            catalog.retry_failed(describe_apart);
            let _ = done.send(catalog);
        }).expect("spawn plugin retry");
        self.plugin_scan = Some(rx);
        self.plugin_scan_quiet = false;
        self.notice = Some(format!("Retrying {} failed plugin files…", self.catalog.failed.len()));
    }

    /// Check every plugin file again, and say what was found.
    pub fn rescan_plugins(&mut self) {
        if self.plugin_scan.is_some() {
            if self.plugin_scan_quiet {
                self.plugin_scan_again = Some(PendingScan::Full);
                self.notice = Some("Full rescan queued after the current plugin check.".into());
            }
        } else {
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
            self.plugin_scan_again.get_or_insert(PendingScan::Refresh);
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
                match self.plugin_scan_again.take() {
                    Some(PendingScan::Full) => self.rescan_plugins(),
                    Some(PendingScan::Refresh) => self.refresh_plugins(),
                    None => {}
                }
                return true;
            }
            _ => return false,
        };
        self.plugin_scan = None;
        if let Some(next) = self.plugin_scan_again.take() {
            match next {
                PendingScan::Full => self.rescan_plugins(),
                PendingScan::Refresh => self.plugin_scan = Some(scan(Some(catalog), self.settings.plugin_folders.clone())),
            }
            return true;
        }
        let unchanged = catalog == self.catalog;
        if unchanged && self.plugin_scan_quiet {
            return true;
        }
        if !unchanged && let Some(path) = catalog_path() {
            let _ = catalog.save(&path);
        }
        let found = if self.plugin_scan_quiet {
            let added = catalog.plugins.iter().filter(|p| !self.catalog.plugins.iter().any(|q| q.format == p.format && q.id == p.id)).count();
            let broken = catalog.failed.iter().filter(|f| !self.catalog.failed.iter().any(|g| g.path == f.path)).count();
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
        if unchanged {
            return true;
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

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn manual_rescan_takes_priority_over_queued_folder_changes() {
        let mut s = State::new();
        s.plugin_scan = Some(std::sync::mpsc::channel().1);
        s.plugin_scan_quiet = true;
        s.plugin_folders_changed();
        s.rescan_plugins();
        s.plugin_folders_changed();
        assert_eq!(s.plugin_scan_again, Some(PendingScan::Full));
        assert_eq!(s.rescan_label(), "Rescan queued");
    }

    #[test]
    fn unchanged_full_scan_still_reports_completion() {
        let mut s = State::new();
        let (send, rx) = std::sync::mpsc::channel();
        s.plugin_scan = Some(rx);
        send.send(s.catalog.clone()).unwrap();
        assert!(s.plugin_scan_poll());
        assert!(s.notice.as_deref().unwrap().starts_with("Found "));
        assert_eq!(s.rescan_label(), "Rescan plugins");
    }
}
