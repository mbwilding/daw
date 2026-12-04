//! The daw user interface: a reusable component kit (`kit`), design tokens (`theme`), and the
//! application views wired to the project model and audio engine.

pub mod about;
mod app;
mod autorec;
mod autosave;
mod collab;
mod eqmatch;
mod freeze;
mod keys;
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
pub mod mcp;
mod pinch;
mod ports;
mod media;
pub mod pictures;
pub mod plugins;
mod recording;
mod timeline;
mod tracksel;
pub mod kit;
pub mod theme;
mod views;
pub mod video;

pub use app::{Options, run};
