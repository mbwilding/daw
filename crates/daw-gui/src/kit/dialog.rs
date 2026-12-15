use super::button::text_button;
use crate::theme::*;
use rune_ui::{El, col, el, row};

/// A modal dialog's card, `w` points wide, named `title` for screen readers. Presses inside
/// stay inside, so they don't reach the scrim behind it.
pub fn dialog<S: 'static>(key: &str, title: &str, w: f32, padding: f32) -> El {
    col()
        .key(key)
        .w(w)
        .padding(padding)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label(title)
        .on_press(|_: &mut S| {})
}

/// The dimmed backdrop behind a dialog, centering it. A press on it or Escape closes the dialog,
/// and Tab stays inside it.
pub fn scrim<S: 'static>(key: &str, card: El, close: impl Fn(&mut S) + 'static) -> El {
    clear_scrim(key, card, close).fill(hex(0x000000).alpha(0.45)).center()
}

/// A backdrop that leaves what's behind as it is, for a dialog placed by its own anchor. Only
/// the window's root goes inert, so a menu opened from the dialog, drawn beside the root, stays live.
pub fn clear_scrim<S: 'static>(key: &str, card: El, close: impl Fn(&mut S) + 'static) -> El {
    let close = std::rc::Rc::new(close);
    let dismiss = close.clone();
    el().key(key).raise().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_press(move |s: &mut S| close(s)).modal(false, move |s: &mut S| dismiss(s)).modal_scope("root").child(card)
}

/// Reserve space for the anchor, fixed header, footer and outer margins.
pub fn dialog_body(key: &str, body: El, height: f32, reserved: f32, cap: f32) -> El {
    super::scroll_bar(col().key(key).w_full().max_h((height - reserved).clamp(32., cap))
        .scroll(rune_ui::ScrollSpec::default()).child(body))
}

/// A dialog's buttons, along its bottom on the right.
pub fn dialog_actions(buttons: impl IntoIterator<Item = El>) -> El {
    row().w_full().gap(10.0).justify_end().children(buttons)
}

/// A dialog's footer as the host lays them out: buttons that open or reset something on the left,
/// the ones that close it on the right, the default last.
pub fn dialog_footer(left: impl IntoIterator<Item = El>, right: impl IntoIterator<Item = El>) -> El {
    row().w_full().gap(10.0).center_y().children(left).child(el().grow(1.0)).children(right)
}

/// A dialog's Cancel button.
pub fn cancel<S: 'static>(key: &str, close: impl Fn(&mut S) + 'static) -> El {
    text_button(key, "Cancel", None).on_press(close)
}
