//! Crash reports kept on this machine: a panic on any thread writes one to the data folder,
//! with the backtrace and the latest log lines, and the next start says so. Nothing is sent
//! anywhere.

use std::path::PathBuf;
use std::time::SystemTime;

/// Where crash reports go.
pub fn folder() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("crashes"))
}

/// Write a report whenever anything panics, then carry on as before.
pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        assert_no_alloc::permit_alloc(|| {
            if let Some(path) = write(info) {
                eprintln!("daw: crash report written to {}", path.display());
            }
            previous(info);
        })
    }));
}

fn write(info: &std::panic::PanicHookInfo) -> Option<PathBuf> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir).ok()?;
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = dir.join(format!("crash-{secs}.txt"));
    std::fs::write(&path, report(info, secs)).ok()?;
    Some(path)
}

fn report(info: &std::panic::PanicHookInfo, secs: u64) -> String {
    let message = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "(no message)".into());
    let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
    let at = info.location().map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
    let log: String = crate::console::lines(100, None, "").iter().map(|l| format!("{:>9.3} {:<5} {}: {}\n", l.at, l.level, l.source, l.text)).collect();
    format!(
        "daw {} on {} {}\nunix time {secs}\n\nthread '{thread}' panicked at {at}:\n{message}\n\nbacktrace:\n{}\n\nlatest log:\n{log}",
        daw_core::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::backtrace::Backtrace::force_capture(),
    )
}

/// Reports written since the last call, newest first, marking them seen.
pub fn unseen() -> Vec<PathBuf> {
    folder().map(|d| unseen_in(&d)).unwrap_or_default()
}

fn unseen_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mark = dir.join("seen");
    let since = std::fs::metadata(&mark).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut new: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| *t > since)
        .collect();
    if !new.is_empty() {
        let _ = std::fs::write(&mark, b"");
    }
    new.sort_by_key(|e| std::cmp::Reverse(e.0));
    new.into_iter().map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_mentioned_once() {
        let dir = std::env::temp_dir().join(format!("daw-crash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(unseen_in(&dir).is_empty());
        std::fs::write(dir.join("crash-1.txt"), "boom").unwrap();
        std::fs::write(dir.join("notes.txt"), "not a crash").unwrap();
        assert_eq!(unseen_in(&dir), vec![dir.join("crash-1.txt")]);
        assert!(unseen_in(&dir).is_empty(), "seen once, not again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
