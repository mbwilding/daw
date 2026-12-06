//! Paths in the temp folder for tests to work in, apart from every other test.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A path in the temp folder that no other call, test or test run shares, ending in `name`
/// (keeping its extension). Nothing is there: whatever an earlier run with the same process id
/// left is removed. Its parent exists, so it can be made a file or a folder.
pub fn path(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join("daw-tests");
    let _ = std::fs::create_dir_all(&root);
    let p = root.join(format!("{}-{n}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    let _ = std::fs::remove_file(&p);
    p
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_call_gets_its_own_path() {
        let (a, b) = (super::path("x.wav"), super::path("x.wav"));
        assert_ne!(a, b);
        assert_eq!(a.extension().unwrap(), "wav");
        assert!(a.parent().unwrap().is_dir() && !a.exists());
    }
}
