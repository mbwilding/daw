//! Pointer shapes that depend on what is under the pointer inside one element, such as a note's
//! edge in the piano roll, which draws all its notes on one canvas.

use crate::app::State;
use rune_ui::{Cursor, El, PointerEvent, Tx};

/// Follow the pointer over `surface`, keeping the shape `pick` chooses for where it is.
pub fn hover(e: El, surface: &'static str, pick: impl Fn(&State, &PointerEvent) -> Cursor + 'static) -> El {
    hover_mut(e, surface, move |s, p| pick(s, p))
}

/// [`hover`], for a surface that also keeps something of its own about where the pointer is.
pub fn hover_mut(e: El, surface: &'static str, pick: impl Fn(&mut State, &PointerEvent) -> Cursor + 'static) -> El {
    e.on_pointer_move_local(move |s: &mut State, p: PointerEvent, _: &mut Tx| {
        let c = Some((surface, pick(s, &p)));
        if s.hover_cursor != c {
            s.hover_cursor = c;
        }
    })
    .on_hover_change(move |s: &mut State, inside, _| {
        if !inside && s.hover_cursor.is_some_and(|(k, _)| k == surface) {
            s.hover_cursor = None;
        }
    })
}

/// The app in a headless window, for tests that point at things.
#[cfg(test)]
pub fn window(s: State) -> rune_ui::Runtime<State> {
    let mut rt = rune_ui::Runtime::new(s, crate::app::view, (1600.0, 960.0), rune_ui::Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

/// The pointer's shape at (`x`, `y`) once the app has seen it move there.
#[cfg(test)]
pub fn at(rt: &mut rune_ui::Runtime<State>, x: f32, y: f32) -> Cursor {
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(2.0 / 60.0);
    rt.cursor()
}

/// Where the element keyed `key` was laid out: x, y, width and height.
#[cfg(test)]
pub fn rect(rt: &rune_ui::Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect
}

impl State {
    /// The shape picked for the pointer over `surface`, while it is there.
    pub fn hovered(&self, surface: &str) -> Option<Cursor> {
        self.hover_cursor.filter(|(k, _)| *k == surface).map(|(_, c)| c)
    }
}
