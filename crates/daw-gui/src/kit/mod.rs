//! Reusable components in the studio glass style. They know nothing about projects: callers
//! pass values in and get changes back through closures.

pub mod button;
pub mod color;
pub mod control;
pub mod dialog;
pub mod field;
pub mod icon;
pub mod meter;
pub mod picker;
pub mod scale;
pub mod surface;
pub mod tabs;

// Rune's native overlay shows while the pointer is anywhere in the viewport
// or a thumb is being dragged. It never changes the layout or wheel target.
fn bar_style() -> rune_kit::ScrollBarStyle {
    use crate::theme::fg;
    rune_kit::ScrollBarStyle::native(fg(0.42), fg(0.7)).width(8.0).hover_width(10.0).inside()
}

#[track_caller]
pub fn scroll_bar(viewport: rune_ui::El) -> rune_ui::El {
    rune_kit::ScrollBar::scroll_bar_styled(viewport, bar_style())
}

#[track_caller]
pub fn inset_scroll_bar(viewport: rune_ui::El, right: f32) -> rune_ui::El {
    use crate::theme::fg;
    let style = rune_kit::ScrollBarStyle::neutral(true).thumb(fg(0.42)).thumb_hover(fg(0.7))
        .width(8.).hover_width(10.).inside().track_offset(0., right);
    rune_kit::ScrollBar::scroll_bar_styled(viewport, style)
}

#[track_caller]
pub fn scroll_bar_x(viewport: rune_ui::El) -> rune_ui::El {
    // A wheel over a horizontal strip advances through its contents. Rune
    // preserves two-axis gestures and chains at the ends to a vertical parent.
    rune_kit::ScrollBar::scroll_bar_styled(viewport.scroll_x_wheel(true), bar_style().horizontal())
}

#[track_caller]
pub fn scroll_bars_xy(viewport: rune_ui::El) -> rune_ui::El {
    rune_kit::ScrollBar::scroll_bars_xy_styled(viewport, bar_style(), bar_style().horizontal())
}

/// Whether a press is the second of a pair, as [`rune_ui::El::on_double_press`] counts them:
/// a third quick press starts a new pair, so double-clicking again acts again.
pub fn double(clicks: u32) -> bool {
    clicks >= 2 && clicks.is_multiple_of(2)
}

/// A click on `index` with `m` held, as Reaper takes one wherever things are picked: plain picks
/// it alone unless it's picked already, Ctrl adds it or takes it away, Shift picks `between`
/// it and the one clicked last, and Ctrl Shift adds those. The one clicked goes last. Returns
/// false when it was taken away, so nothing drags.
pub fn pick(picked: &mut Vec<usize>, index: usize, m: rune_ui::Mods, between: impl Fn(usize, usize) -> Vec<usize>) -> bool {
    if m.shift
        && let Some(&from) = picked.last()
    {
        let run = between(from, index);
        if !m.cmd {
            picked.clear();
        }
        for i in run {
            if !picked.contains(&i) {
                picked.push(i);
            }
        }
        picked.retain(|&i| i != index);
        picked.push(index);
        return true;
    }
    if m.cmd {
        if let Some(k) = picked.iter().position(|&i| i == index) {
            picked.remove(k);
            return false;
        }
        picked.push(index);
    } else if !picked.contains(&index) {
        *picked = vec![index];
    }
    true
}

/// A path as this system writes it, with one kind of separator throughout.
pub fn shown(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) { s.replace('/', "\\") } else { s }
}

pub use button::{chip, ghost_button, icon_button, icon_chip, text_button, unavailable};
pub use dialog::{cancel, clear_scrim, dialog, dialog_actions, dialog_footer, scrim};
pub use control::{Bipolar, Gesture, NumberRange, dial_face, dial_face_with, drag_number, fader, hfader, knob, pan_knob, pan_text, value_tile, value_tile_with, width_text};
pub use icon::Icon;
pub use meter::{Axis, Level, Meter, Palette};
pub use picker::{on_menu, picker};
pub use surface::{caption, card, dot, empty_state, hairline, label, pill, stat, vrule, well};
pub use tabs::{segmented, segmented_fill, tab, tab_bar};

/// The area between a top and bottom line, from `(x, top, bottom)` columns, as triangles: a
/// waveform drawn this way paints without being triangulated again each frame.
pub fn strip(columns: impl IntoIterator<Item = (f32, f32, f32)>) -> Vec<[f32; 2]> {
    let columns: Vec<_> = columns.into_iter().collect();
    columns
        .windows(2)
        .flat_map(|w| {
            let ((x0, t0, b0), (x1, t1, b1)) = (w[0], w[1]);
            [[x0, t0], [x1, t1], [x1, b1], [x0, t0], [x1, b1], [x0, b0]]
        })
        .collect()
}
