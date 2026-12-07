//! The built-in effects as CLAP and VST3 plugins for other hosts, built from the same code the
//! app runs them with.

mod clap;
#[cfg(windows)]
mod editor;
pub mod effect;
mod vst3;

pub const VENDOR: &str = "daw";
pub const URL: &str = "https://github.com/mbwilding/daw";
