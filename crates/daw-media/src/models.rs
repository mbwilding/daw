//! Neural captures built into the app, for the Amp to play from memory under paths of their own.

use crate::builtin::Builtins;
use std::path::{Path, PathBuf};

static MODELS: Builtins = Builtins::new(daw_core::builtin::MODEL, "nam", &[("Granophyre", include_bytes!("models/Granophyre.nam")), ("EarthQuaker Devices Plumes Small Signal Shredder Overdrive Pedal", include_bytes!("models/Plumes.nam"))]);

/// The names of the built-in models, in order.
pub fn names() -> impl Iterator<Item = &'static str> {
    MODELS.names()
}

/// The path a project keeps for the built-in model called `name`.
pub fn key(name: &str) -> PathBuf {
    MODELS.key(name)
}

/// The name of the built-in model at `path`.
pub fn name(path: &Path) -> Option<&'static str> {
    MODELS.name(path)
}

/// The .nam text of the built-in model at `path`.
pub fn text(path: &Path) -> Option<&'static str> {
    MODELS.bytes(path).and_then(|b| std::str::from_utf8(b).ok())
}
