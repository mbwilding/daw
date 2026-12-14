//! Finding installed plugins. Each file is checked in its own process, so a plugin that
//! crashes while loading is listed as failed instead of taking the app down.

use crate::app::State;
use daw_core::PluginFormat;
use daw_engine::daw_host::{self, Catalog, PluginInfo};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}};
use std::time::Duration;

const SUBCOMMAND: &str = "scan-plugin";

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
/// parent exits during a stalled plug-in call, the worker must exit as well.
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
            describe_apart(f, path, || false)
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
    // Some DLLs write resource warnings directly to stdout during initialization.
    let text = if watch { format!("{BEGIN}{text}{END}") } else { text };
    let mut out = std::io::stdout().lock();
    if out.write_all(text.as_bytes()).and_then(|_| out.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    status
}

const BEGIN: &str = "\x1eDAW-SCAN\n";
const END: &str = "\x1f";

fn payload(output: &[u8]) -> String {
    let output = String::from_utf8_lossy(output);
    output.rsplit_once(BEGIN).and_then(|(_, body)| body.split_once(END))
        .map(|(text, _)| text.to_owned()).unwrap_or_default()
}

fn describe_apart(format: PluginFormat, path: &Path, interrupted: impl Fn() -> bool) -> daw_host::Result<Vec<PluginInfo>> {
    let fail = |m: &str| daw_host::Error(m.to_string());
    if interrupted() { return Err(fail(SKIPPED)); }
    let exe = std::env::current_exe().map_err(|e| fail(&e.to_string()))?;
    let mut cmd = isolated(exe);
    cmd.arg(SUBCOMMAND).arg("--watch-parent").arg(format_name(format)).arg(path).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = daw_host::worker::Worker::spawn(&mut cmd, format, path).map_err(|e| fail(&e.to_string()))?;
    let mut out = child.take_stdout().expect("piped stdout");
    let (send, result) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        // A vendor helper may inherit stdout and keep it open after the worker exits.
        // Finish at the framed response instead of waiting for that helper to quit.
        let mut bytes = Vec::new();
        let mut buf = [0; 8192];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 { break; }
            bytes.extend_from_slice(&buf[..n]);
            if buf[..n].contains(&0x1f) && bytes.windows(BEGIN.len()).any(|w| w == BEGIN.as_bytes()) {
                break;
            }
        }
        let _ = send.send(payload(&bytes));
        let _ = std::io::copy(&mut out, &mut std::io::sink());
    });
    let status = wait_for_scan(&mut child, &interrupted)?;
    let text = if matches!(status.code(), Some(0 | 2)) {
        loop {
            match result.recv_timeout(Duration::from_millis(50)) {
                Ok(text) => break text,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !interrupted() => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(fail(SKIPPED)),
                Err(_) => return Err(fail("Scanner returned no plugin information")),
            }
        }
    } else { String::new() };
    match status.code() {
        Some(0) => serde_yaml_ng::from_str(&text).map_err(|e| fail(&e.to_string())),
        Some(2) => Err(fail(text.trim())),
        #[cfg(windows)]
        Some(code) if code == 0xc0000005u32 as i32 => Err(fail("access violation while loading (0xC0000005)")),
        _ => Err(fail("crashed while loading")),
    }
}

const SKIPPED: &str = "Skipped during scan";

fn wait_for_scan(child: &mut daw_host::worker::Worker, interrupted: impl Fn() -> bool) -> daw_host::Result<std::process::ExitStatus> {
    loop {
        let reason = match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if !interrupted() => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Ok(None) => SKIPPED.to_owned(),
            Err(e) => e.to_string(),
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(daw_host::Error(reason));
    }
}

pub(crate) fn waves(file: &str) -> bool {
    file.get(..9).is_some_and(|prefix| prefix.eq_ignore_ascii_case("WaveShell"))
}

#[derive(Default)]
pub(crate) struct ScanControl {
    canceled: AtomicBool,
    skip: AtomicUsize,
    skip_waves: AtomicBool,
}

impl ScanControl {
    fn interrupted(&self, number: usize, file: &Path) -> bool {
        self.canceled.load(Ordering::Relaxed) || self.skip.load(Ordering::Relaxed) == number ||
            (self.skip_waves.load(Ordering::Relaxed) && file.file_name().and_then(|n| n.to_str()).is_some_and(waves))
    }

    pub fn skip(&self, number: usize) {
        self.skip.store(number, Ordering::Relaxed);
    }

    pub fn skip_waves(&self) {
        self.skip_waves.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct ScanProgress {
    pub completed: usize,
    pub total: usize,
    pub file: String,
    pub skippable: bool,
}

pub(crate) enum ScanEvent {
    Checking(ScanProgress),
    Finished(Catalog),
}

enum Scan {
    Refresh(Catalog),
    Full,
    Retry(Catalog),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PendingScan {
    Refresh,
    Full,
}

impl State {
    pub(crate) fn cancel_scan(&mut self) {
        self.scan_control.canceled.store(true, Ordering::Relaxed);
        self.plugin_scan = None;
        self.scan_progress = None;
        self.plugin_scan_again = None;
        if self.notice_actions().is_empty() {
            self.notice = Some("Scan canceled. Plugin list unchanged.".into());
        }
    }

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
        self.start_scan(Scan::Retry(self.catalog.clone()));
    }

    fn start_scan(&mut self, scan: Scan) {
        let quiet = matches!(scan, Scan::Refresh(_));
        self.plugin_scan_quiet = quiet;
        self.scan_progress = (!quiet).then(|| ScanProgress {
            completed: 0, total: 0, skippable: false, file: "Finding plugin files…".into(),
        });
        let control = Arc::new(ScanControl::default());
        self.scan_control = control.clone();
        let folders = self.settings.plugin_folders.clone();
        let wake = self.waker.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("plugin-scan".into()).spawn(move || {
            init();
            let send = |event| {
                if tx.send(event).is_err() {
                    control.canceled.store(true, Ordering::Relaxed);
                } else if let Some(wake) = &wake { wake(); }
            };
            let number = std::cell::Cell::new(0);
            let report = |completed: usize, total, format, path: &Path| {
                if control.canceled.load(Ordering::Relaxed) { return false; }
                number.set(completed + 1);
                let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let skippable = format != PluginFormat::Js;
                send(ScanEvent::Checking(ScanProgress { completed, total, file, skippable }));
                true
            };
            let probe = |format, path: &Path| describe_apart(format, path, || control.interrupted(number.get(), path));
            let result = match scan {
                Scan::Retry(mut catalog) => {
                    catalog.retry_with_progress(probe, report);
                    catalog
                }
                other => {
                    let known = if let Scan::Refresh(c) = other { c } else { Catalog::default() };
                    daw_host::update_with_progress(&known, |format| folders.for_format(format), probe, report)
                }
            };
            send(ScanEvent::Finished(result));
        }).expect("spawn plugin scan");
        self.plugin_scan = Some(rx);
    }

    /// Check every plugin file again, and say what was found.
    pub fn rescan_plugins(&mut self) {
        if self.plugin_scan.is_some() {
            if self.plugin_scan_quiet {
                self.plugin_scan_again = Some(PendingScan::Full);
                self.notice = Some("Full rescan queued after the current plugin check.".into());
            }
        } else {
            self.start_scan(Scan::Full);
        }
    }

    /// Check only new or changed plugin files in the background, saying something only when
    /// that finds something.
    pub fn refresh_plugins(&mut self) {
        if self.plugin_scan.is_none() {
            self.start_scan(Scan::Refresh(self.catalog.clone()));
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

    /// Coalesce rapid checks into a single redraw per frame.
    pub fn plugin_scan_poll(&mut self) -> bool {
        let Some(rx) = &self.plugin_scan else { return false };
        let mut changed_progress = false;
        let catalog = loop {
            match rx.try_recv() {
                Ok(ScanEvent::Checking(progress)) => {
                    self.scan_progress = Some(progress);
                    changed_progress = true;
                }
                Ok(ScanEvent::Finished(c)) => break c,
                Err(std::sync::mpsc::TryRecvError::Empty) => return changed_progress,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.plugin_scan = None;
                    self.scan_progress = None;
                    self.notice = Some("The plug-in scan stopped unexpectedly.".into());
                    match self.plugin_scan_again.take() {
                        Some(PendingScan::Full) => self.rescan_plugins(),
                        Some(PendingScan::Refresh) => self.refresh_plugins(),
                        None => {}
                    }
                    return true;
                }
            }
        };
        self.plugin_scan = None;
        self.scan_progress = None;
        if let Some(next) = self.plugin_scan_again.take() {
            match next {
                PendingScan::Full => self.rescan_plugins(),
                PendingScan::Refresh => self.start_scan(Scan::Refresh(catalog)),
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
        let summary = |count: usize, broken: usize| {
            let new = if self.plugin_scan_quiet { "new " } else { "" };
            let suffix = if count == 1 { "" } else { "s" };
            let mut message = format!("Found {count} {new}plugin{suffix}");
            if broken > 0 {
                let files = if broken == 1 { "file" } else { "files" };
                message.push_str(&format!(" · {broken} {files} failed to load"));
            }
            message
        };
        let found = if self.plugin_scan_quiet {
            let added = catalog.plugins.iter().filter(|p| !self.catalog.plugins.iter().any(|q| q.format == p.format && q.id == p.id)).count();
            let broken = catalog.failed.iter().filter(|f| !self.catalog.failed.iter().any(|g| g.path == f.path)).count();
            (added + broken > 0).then(|| summary(added, broken))
        } else {
            Some(summary(catalog.plugins.len(), catalog.failed.len()))
        };
        if found.is_some() && self.notice_actions().is_empty() {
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
    fn skips_are_bound_to_the_displayed_file_and_scan() {
        let mut s = State::new();
        let control = s.scan_control.clone();
        let waves = Path::new("WaveShell1-VST3 17.2_x64.vst3");
        let other = Path::new("EQ.vst3");
        control.skip(3);
        assert!(control.interrupted(3, waves));
        assert!(!control.interrupted(4, waves));
        control.skip_waves();
        assert!(control.interrupted(4, waves));
        assert!(control.interrupted(5, Path::new("waveshell1-vst.dll")));
        assert!(!control.interrupted(6, other));
        let old = s.catalog.clone();
        let (send, rx) = std::sync::mpsc::channel();
        s.plugin_scan = Some(rx);
        s.plugin_scan_again = Some(PendingScan::Full);
        s.cancel_scan();
        assert!(control.interrupted(6, other));
        assert!(send.send(ScanEvent::Finished(Catalog::default())).is_err());
        assert!(s.plugin_scan_again.is_none());
        assert_eq!(s.catalog, old);
        assert!(!ScanControl::default().interrupted(4, waves));
    }

    #[test]
    fn skipping_reaps_the_active_scanner() {
        if std::env::var_os("DAW_TEST_STALLED_SCAN").is_some() {
            std::thread::sleep(Duration::from_secs(15));
            return;
        }
        let mut cmd = isolated(std::env::current_exe().unwrap());
        cmd.arg("--exact").arg("plugins::scan_tests::skipping_reaps_the_active_scanner")
            .env("DAW_TEST_STALLED_SCAN", "1").stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = daw_host::worker::Worker::spawn(&mut cmd, PluginFormat::Vst3, Path::new("test.vst3")).unwrap();
        let start = std::time::Instant::now();
        let err = wait_for_scan(&mut child, || start.elapsed() >= Duration::from_millis(80)).unwrap_err();
        assert_eq!(err.0, SKIPPED);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn plugin_stdout_is_not_part_of_the_scan_result() {
        let output = format!("Warning: Unable to load resource: combo-background.png\r\n{BEGIN}[]{END}cleanup");
        assert_eq!(payload(output.as_bytes()), "[]");
        assert!(payload(b"plugin output only").is_empty());
    }

    #[test]
    fn startup_stays_quiet_until_a_file_needs_checking() {
        let mut s = State::new();
        let (send, rx) = std::sync::mpsc::channel();
        s.plugin_scan_quiet = true;
        s.plugin_scan = Some(rx);
        assert!(!s.plugin_scan_poll());
        assert!(s.scan_progress.is_none());
        for i in 0..3 {
            assert!(send.send(ScanEvent::Checking(ScanProgress { completed: i, total: 3, skippable: true, file: format!("{i}.dll") })).is_ok());
        }
        assert!(s.plugin_scan_poll());
        assert_eq!(s.scan_progress.as_ref().unwrap().file, "2.dll");
        assert!(send.send(ScanEvent::Finished(s.catalog.clone())).is_ok());
        assert!(s.plugin_scan_poll());
        assert!(s.scan_progress.is_none() && s.notice.is_none());
    }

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
        assert!(send.send(ScanEvent::Finished(s.catalog.clone())).is_ok());
        assert!(s.plugin_scan_poll());
        assert!(s.notice.as_deref().unwrap().starts_with("Found "));
        assert_eq!(s.rescan_label(), "Rescan plugins");
    }
}
