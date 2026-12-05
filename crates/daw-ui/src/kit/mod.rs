//! Reusable components in the studio glass style. They know nothing about projects: callers
//! pass values in and get changes back through closures.

pub mod button;
pub mod control;
pub mod dialog;
pub mod field;
pub mod icon;
pub mod meter;
pub mod picker;
pub mod scale;
pub mod surface;
pub mod tabs;

/// Whether a press is the second of a pair, as [`rune_ui::El::on_double_press`] counts them:
/// a third quick press starts a new pair, so double-clicking again acts again.
pub fn double(clicks: u32) -> bool {
    clicks >= 2 && clicks.is_multiple_of(2)
}

/// A path as this system writes it, with one kind of separator throughout.
pub fn shown(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) { s.replace('/', "\\") } else { s }
}

pub use button::{chip, ghost_button, icon_button, text_button, unavailable};
pub use dialog::{cancel, clear_scrim, dialog, dialog_actions, scrim};
pub use control::{Bipolar, Gesture, NumberRange, dial_face, drag_number, fader, hfader, knob, pan_knob, pan_text, value_tile, width_text};
pub use icon::Icon;
pub use meter::{Axis, Level, Meter, Palette};
pub use picker::{on_menu, picker};
pub use surface::{caption, card, dot, empty_state, hairline, label, pill, stat, vrule, well};
pub use tabs::{segmented, tab, tab_bar};
