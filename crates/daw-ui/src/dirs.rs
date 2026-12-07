//! Where the app keeps its own files.

use std::path::PathBuf;

fn env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A `data` folder beside the program when a file named `portable` sits next to it, so the
/// whole app, settings and all, lives on a stick.
pub fn portable() -> Option<PathBuf> {
    static PORTABLE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PORTABLE
        .get_or_init(|| {
            let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
            ["portable", "portable.txt"].iter().any(|f| dir.join(f).is_file()).then(|| dir.join("data"))
        })
        .clone()
}

/// Where tests keep what the app keeps in its own folders, so they never touch the user's.
fn tests() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| daw_core::scratch::path("daw-ui")).clone()
}

/// Settings and autosaves.
pub fn data() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(tests().join("data"));
    }
    if let Some(p) = portable() {
        return Some(p);
    }
    let base = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("daw"))
}

/// Decoded audio, safe to delete.
pub fn cache() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(tests().join("cache").join("media"));
    }
    if let Some(p) = portable() {
        return Some(p.join("cache").join("media"));
    }
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches"))
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("daw").join("media"))
}

/// REAPER's resource folder, where it keeps reaper.ini and its MIDI device list. Tests get an
/// empty folder of their own, so they read REAPER's defaults.
pub fn reaper() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(tests().join("reaper"));
    }
    if cfg!(windows) {
        env("APPDATA").map(|a| a.join("REAPER"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/REAPER"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|c| c.join("REAPER"))
    }
}

/// A file in REAPER's resource folder, if it's there.
pub fn reaper_file(name: &str) -> Option<String> {
    std::fs::read(reaper()?.join(name)).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn settings() -> Option<PathBuf> {
    data().map(|d| d.join("settings.yaml"))
}

/// The first of `first`, then `nth(2)`, `nth(3)` and on, that no file `{name}{ext}` in `dir`
/// has taken.
pub fn free_name(dir: &std::path::Path, first: &str, ext: &str, nth: impl Fn(u32) -> String) -> String {
    let taken = |n: &str| dir.join(format!("{n}{ext}")).exists();
    if !taken(first) {
        return first.to_string();
    }
    (2..).map(nth).find(|n| !taken(n)).expect("a free name")
}
