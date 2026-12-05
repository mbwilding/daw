//! The daw user interface: a reusable component kit (`kit`), design tokens (`theme`), and the
//! application views wired to the project model and audio engine.

pub mod about;
mod app;
mod autorec;
mod autosave;
mod capture;
mod code;
mod reamp;
mod collab;
mod eqmatch;
mod freeze;
mod glue;
mod keys;
mod lanes;
mod mouse;
mod palette;
mod scripts;
mod shaders;
pub mod crash;
mod cursor;
pub mod console;
mod windows;
mod dirs;
pub mod filetype;
pub mod grid;
mod demo;
mod lives;
pub mod lsp;
pub mod mcp;
mod pinch;
mod popup;
mod ports;
mod media;
mod midilearn;
pub mod pictures;
pub mod plugins;
mod presets;
mod recording;
mod timeline;
mod tracksel;
mod itemsel;
pub mod kit;
pub mod theme;
mod views;
pub mod video;

pub use app::{Options, run};
