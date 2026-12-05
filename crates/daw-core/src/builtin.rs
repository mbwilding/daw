//! Media built into the app rather than kept in files: the same on every machine, so never
//! gathered, copied or sent to collaborators.

use std::path::Path;

/// Where every built-in path starts.
pub const PREFIX: &str = "daw:";
/// Where built-in impulse responses' paths start.
pub const IMPULSE: &str = "daw:impulse/";
/// Where built-in neural captures' paths start.
pub const MODEL: &str = "daw:model/";
/// The impulse response a new cab plays.
pub const DEFAULT_CAB_IR: &str = "daw:impulse/Zilla Djent.wav";

pub fn is_builtin(path: &Path) -> bool {
    path.to_str().is_some_and(|p| p.starts_with(PREFIX))
}
