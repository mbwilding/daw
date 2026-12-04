//! Reusable components in the studio glass style. They know nothing about projects: callers
//! pass values in and get changes back through closures.

pub mod button;
pub mod control;
pub mod field;
pub mod icon;
pub mod meter;
pub mod scale;
pub mod surface;
pub mod tabs;

/// A path as this system writes it, with one kind of separator throughout.
pub fn shown(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) { s.replace('/', "\\") } else { s }
}

pub use button::{chip, ghost_button, icon_button, text_button, unavailable};
pub use control::{Gesture, NumberRange, drag_number, fader, mini_fader, pan_knob, pan_text};
pub use icon::Icon;
pub use meter::{Axis, Level, Meter, Palette};
pub use surface::{caption, card, dot, empty_state, hairline, label, pill, stat, vrule, well};
pub use tabs::{segmented, tab_bar};
