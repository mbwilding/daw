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

pub fn settings() -> Option<PathBuf> {
    data().map(|d| d.join("settings.yaml"))
}

/// The Windows Documents folder can be redirected to another drive or OneDrive.
#[cfg(windows)]
fn documents() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::Win32::{Foundation::MAX_PATH, UI::Shell::{
        CSIDL_FLAG_DONT_VERIFY, CSIDL_PERSONAL, SHGFP_TYPE_CURRENT, SHGetFolderPathW,
    }};
    let mut path = [0u16; MAX_PATH as usize];
    // SAFETY: the API writes at most MAX_PATH UTF-16 units into this buffer.
    let hr = unsafe {
        SHGetFolderPathW(null_mut(), (CSIDL_PERSONAL | CSIDL_FLAG_DONT_VERIFY) as i32,
            null_mut(), SHGFP_TYPE_CURRENT as u32, path.as_mut_ptr())
    };
    let n = path.iter().position(|&c| c == 0)?;
    (hr == 0 && n > 0).then(|| PathBuf::from(OsString::from_wide(&path[..n])))
        .or_else(|| env("USERPROFILE").map(|p| p.join("Documents")))
}

#[cfg(not(windows))]
fn documents() -> Option<PathBuf> {
    env("HOME").map(|p| p.join("Documents"))
}

/// Shared default for new projects and recordings made before the first save.
/// File writers create the folder on demand, never when opening a dialog.
pub(crate) fn projects() -> PathBuf {
    if cfg!(test) { return tests().join("Documents").join("DAW"); }
    if let Some(p) = portable() { return p.join("Projects"); }
    documents().unwrap_or_else(|| PathBuf::from(".")).join("DAW")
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
