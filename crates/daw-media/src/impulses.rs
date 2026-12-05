//! Impulse responses built into the app, played from memory under paths of their own.

use std::path::{Path, PathBuf};

/// Each built-in impulse's name and its WAV file.
const IMPULSES: &[(&str, &[u8])] = &[("Zilla Djent", include_bytes!("impulses/ZillaCabDjent.wav"))];

/// The names of the built-in impulses, in order.
pub fn names() -> impl Iterator<Item = &'static str> {
    IMPULSES.iter().map(|(n, _)| *n)
}

/// The path a project keeps for the built-in impulse called `name`.
pub fn key(name: &str) -> PathBuf {
    PathBuf::from(format!("{}{name}.wav", daw_core::builtin::IMPULSE))
}

/// The name of the built-in impulse at `path`.
pub fn name(path: &Path) -> Option<&'static str> {
    let rest = path.to_str()?.strip_prefix(daw_core::builtin::IMPULSE)?.strip_suffix(".wav")?;
    names().find(|n| *n == rest)
}

/// The WAV file of the built-in impulse at `path`.
pub(crate) fn bytes(path: &Path) -> Option<&'static [u8]> {
    let n = name(path)?;
    IMPULSES.iter().find(|(m, _)| *m == n).map(|(_, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_cab_impulse_is_built_in_and_plays() {
        let path = Path::new(daw_core::builtin::DEFAULT_CAB_IR);
        assert_eq!(name(path), Some("Zilla Djent"));
        assert_eq!(key("Zilla Djent"), path);
        let clip = crate::load(path, 48_000, Some(&std::env::temp_dir())).unwrap();
        assert!(clip.frames() > 1_000 && clip.frames() < 480_000, "{}", clip.frames());
    }
}
