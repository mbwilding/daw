//! Pointer shapes that depend on what is under the pointer inside one element, such as a note's
//! edge in the piano roll, which draws all its notes on one canvas.

#[cfg(test)]
use crate::app::State;

pub use daw_gui::cursor::{hover, hover_mut};

/// The app in a headless window, for tests that point at things.
#[cfg(test)]
pub fn window(s: State) -> rune_ui::Runtime<State> {
    let mut rt = rune_ui::Runtime::new(s, crate::app::view, (1600.0, 960.0), rune_ui::Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

/// The pointer's shape at (`x`, `y`) once the app has seen it move there.
#[cfg(test)]
pub fn at(rt: &mut rune_ui::Runtime<State>, x: f32, y: f32) -> rune_ui::Cursor {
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

/// The middle of the element keyed `key`.
#[cfg(test)]
pub fn middle(rt: &rune_ui::Runtime<State>, key: &str) -> (f32, f32) {
    let r = rect(rt, key);
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

/// Keys held as tests press: Ctrl (and ⌘), Alt and Shift.
#[cfg(test)]
pub fn mods(ctrl: bool, alt: bool, shift: bool) -> rune_ui::Mods {
    rune_ui::Mods { cmd: ctrl, ctrl, alt, shift, ..Default::default() }
}

/// Where a test points: the middle of an element by its key, or a point.
#[cfg(test)]
pub trait Spot {
    fn spot(&self, rt: &rune_ui::Runtime<State>) -> (f32, f32);
}

#[cfg(test)]
impl Spot for &str {
    fn spot(&self, rt: &rune_ui::Runtime<State>) -> (f32, f32) {
        middle(rt, self)
    }
}

#[cfg(test)]
impl Spot for (f32, f32) {
    fn spot(&self, _: &rune_ui::Runtime<State>) -> (f32, f32) {
        *self
    }
}

/// A click at `at` with `m` held, then a pause so the next isn't a double click.
#[cfg(test)]
pub fn click_with(rt: &mut rune_ui::Runtime<State>, at: impl Spot, m: rune_ui::Mods, clock: &mut f64) {
    let (x, y) = at.spot(rt);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    *clock += 0.6;
    rt.frame(*clock);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
}

/// A double click at `at` with `m` held.
#[cfg(test)]
pub fn double_with(rt: &mut rune_ui::Runtime<State>, at: impl Spot, m: rune_ui::Mods, clock: &mut f64) {
    let (x, y) = at.spot(rt);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    *clock += 0.6;
    rt.frame(*clock);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
}

/// A drag from `at` by (`dx`, `dy`) with `m` held.
#[cfg(test)]
pub fn drag_with(rt: &mut rune_ui::Runtime<State>, at: impl Spot, (dx, dy): (f32, f32), m: rune_ui::Mods, clock: &mut f64) {
    let (x, y) = at.spot(rt);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
    rt.pointer_down(x, y);
    for k in 1..=8 {
        rt.pointer_move(x + dx * k as f32 / 8.0, y + dy * k as f32 / 8.0);
        rt.frame(*clock + k as f64 * 0.016);
    }
    rt.pointer_up(x + dx, y + dy);
    *clock += 0.6;
    rt.frame(*clock);
    rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
}
