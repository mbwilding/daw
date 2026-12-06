//! Impulse responses built into the app, played from memory under paths of their own.

use crate::builtin::Builtins;
use std::path::{Path, PathBuf};

/// "Zilla Djent", then cabs voiced to speakers' published curves (`daw_dsp::speakers` makes
/// them), named for the speaker and cabinet.
static IMPULSES: Builtins = Builtins::new(
    daw_core::builtin::IMPULSE,
    "wav",
    &[
        ("Zilla Djent", include_bytes!("impulses/ZillaCabDjent.wav")),
        ("V30 4x12", include_bytes!("impulses/V30-4x12.wav")),
        ("V30 2x12 Open", include_bytes!("impulses/V30-2x12-Open.wav")),
        ("V30 1x12 Open", include_bytes!("impulses/V30-1x12-Open.wav")),
        ("T75 4x12", include_bytes!("impulses/T75-4x12.wav")),
        ("T75 2x12 Open", include_bytes!("impulses/T75-2x12-Open.wav")),
        ("T75 1x12 Open", include_bytes!("impulses/T75-1x12-Open.wav")),
        ("Greenback 4x12", include_bytes!("impulses/Greenback-4x12.wav")),
        ("Greenback 2x12 Open", include_bytes!("impulses/Greenback-2x12-Open.wav")),
        ("Greenback 1x12 Open", include_bytes!("impulses/Greenback-1x12-Open.wav")),
        ("G12H 4x12", include_bytes!("impulses/G12H-4x12.wav")),
        ("G12H 2x12 Open", include_bytes!("impulses/G12H-2x12-Open.wav")),
        ("G12H 1x12 Open", include_bytes!("impulses/G12H-1x12-Open.wav")),
        ("C12N 4x12", include_bytes!("impulses/C12N-4x12.wav")),
        ("C12N 2x12 Open", include_bytes!("impulses/C12N-2x12-Open.wav")),
        ("C12N 1x12 Open", include_bytes!("impulses/C12N-1x12-Open.wav")),
        ("V128 4x12", include_bytes!("impulses/V128-4x12.wav")),
        ("V128 2x12 Open", include_bytes!("impulses/V128-2x12-Open.wav")),
        ("V128 1x12 Open", include_bytes!("impulses/V128-1x12-Open.wav")),
    ],
);

/// The names of the built-in impulses, in order.
pub fn names() -> impl Iterator<Item = &'static str> {
    IMPULSES.names()
}

/// The path a project keeps for the built-in impulse called `name`.
pub fn key(name: &str) -> PathBuf {
    IMPULSES.key(name)
}

/// The name of the built-in impulse at `path`.
pub fn name(path: &Path) -> Option<&'static str> {
    IMPULSES.name(path)
}

/// The WAV file of the built-in impulse at `path`.
pub(crate) fn bytes(path: &Path) -> Option<&'static [u8]> {
    IMPULSES.bytes(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_cab_impulse_is_built_in_and_plays() {
        let path = Path::new(daw_core::builtin::DEFAULT_CAB_IR);
        assert_eq!(name(path), Some("Zilla Djent"));
        assert_eq!(key("Zilla Djent"), path);
        let clip = crate::load(path, 48_000, Some(&daw_core::scratch::path("daw-cab-cache"))).unwrap();
        assert!(clip.frames() > 1_000 && clip.frames() < 480_000, "{}", clip.frames());
    }
}
