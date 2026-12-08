//! Pointer shapes that depend on what is under the pointer inside one element, such as a
//! band's edge on an effect's display, which draws everything on one canvas.

use crate::fx_host::FxHost;
use rune_ui::{Cursor, El, PointerEvent, Tx};

/// Follow the pointer over `surface`, keeping the shape `pick` chooses for where it is.
pub fn hover<S: FxHost>(e: El, surface: &'static str, pick: impl Fn(&S, &PointerEvent) -> Cursor + 'static) -> El {
    hover_mut(e, surface, move |s, p| pick(s, p))
}

/// [`hover`], for a surface that also keeps something of its own about where the pointer is.
pub fn hover_mut<S: FxHost>(e: El, surface: &'static str, pick: impl Fn(&mut S, &PointerEvent) -> Cursor + 'static) -> El {
    e.on_pointer_move_local(move |s: &mut S, p: PointerEvent, _: &mut Tx| {
        let c = Some((surface, pick(s, &p)));
        if s.ui_mut().hover_cursor != c {
            s.ui_mut().hover_cursor = c;
        }
    })
    .on_hover_change(move |s: &mut S, inside, _| {
        if !inside && s.ui_mut().hover_cursor.is_some_and(|(k, _)| k == surface) {
            s.ui_mut().hover_cursor = None;
        }
    })
}
