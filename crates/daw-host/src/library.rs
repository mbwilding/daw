//! Finding and loading the binary inside a plugin file or bundle.

use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// The loadable binary: the file itself, or the right one inside a bundle folder.
pub(crate) fn binary(path: &Path) -> PathBuf {
    if !path.is_dir() {
        return path.to_path_buf();
    }
    let name = path.file_name().unwrap_or_default();
    let stem = path.file_stem().unwrap_or_default();
    if cfg!(target_os = "macos") {
        path.join("Contents").join("MacOS").join(stem)
    } else if cfg!(windows) {
        let contents = path.join("Contents");
        if cfg!(target_arch = "aarch64") {
            return contents.join("arm64-win").join(name);
        }
        let native = contents.join("x86_64-win").join(name);
        let x86 = contents.join("x86-win").join(name);
        if cfg!(target_arch = "x86") || (!native.is_file() && x86.is_file()) { x86 } else { native }
    } else {
        let arch = if cfg!(target_arch = "aarch64") { "aarch64-linux" } else { "x86_64-linux" };
        path.join("Contents").join(arch).join(stem).with_extension("so")
    }
}

pub(crate) fn open(path: &Path) -> Result<libloading::Library> {
    let bin = binary(path);
    unsafe { libloading::Library::new(&bin) }.map_err(|e| Error(format!("couldn't load {}: {e}", bin.display())))
}

/// A C string from a plugin, or empty.
pub(crate) unsafe fn text(p: *const std::ffi::c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// A fixed size C string field from a plugin.
pub(crate) fn field(buf: &[std::ffi::c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// Copy `s` into a fixed size C string field, cut to fit.
pub(crate) fn fill(buf: &mut [std::ffi::c_char], s: &str) {
    let n = s.len().min(buf.len().saturating_sub(1));
    for (d, &b) in buf.iter_mut().zip(&s.as_bytes()[..n]) {
        *d = b as std::ffi::c_char;
    }
    if let Some(end) = buf.get_mut(n) {
        *end = 0;
    }
}
