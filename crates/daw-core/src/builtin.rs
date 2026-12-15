//! Legacy embedded media references in older project files.

use std::path::Path;

/// Prevent missing legacy assets from being treated as relative file names.
pub fn is_builtin(path: &Path) -> bool {
    path.to_str().is_some_and(|p| p.starts_with("daw:") || p.starts_with("builtin:"))
}
