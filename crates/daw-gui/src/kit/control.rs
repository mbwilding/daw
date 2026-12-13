//! Draggable value controls. Each reports a gesture so the caller can make a whole drag one
//! undo step.

use super::scale;
use crate::theme::*;
use rune_ui::{Color, Cursor, Drag, El, LineCap, Phase, Shape, canvas, el, row};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    Begin,
    Update,
    Commit,
    Cancel,
    /// A single complete change, from a key or a double click.
    Step,
}

type OnChange<S, T> = Rc<dyn Fn(&mut S, T, Gesture)>;

thread_local! {
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether Shift was held as the control being dragged was taken, so it moves alone, without
/// its group or the other selected tracks.
pub fn alone() -> bool {
    ALONE.get()
}

/// Hold Shift for [`alone`], as tests do.
#[doc(hidden)]
pub fn hold_alone(on: bool) {
    ALONE.set(on);
}

thread_local! {
    static FINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How much less a control moves under Ctrl (⌘), as REAPER's fine adjustment.
const FINE_BY: f32 = 0.1;

// Rune chooses a single pointer-lock target for the window. Arm only the
// hovered relative control. The next view after Up omits the handler to
// release capture, then Rune rebuilds unlocked for the next adjustment.
thread_local! {
    static ARM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HOVER: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static RELATIVE: std::cell::Cell<Option<Drag>> = const { std::cell::Cell::new(None) };
}

pub fn pointer_frame(enabled: bool, locked: bool) {
    ARM.set(enabled && (!locked || RELATIVE.get().is_some()));
}

pub fn relative_drag<S: 'static>(key: &str, e: El, handler: impl Fn(&mut S, &mut Drag, &mut rune_ui::Tx) + 'static) -> El {
    if !ARM.get() { return e.on_drag(handler) }
    let armed = HOVER.with_borrow(|k| k.as_deref() == Some(key));
    let name = key.to_owned();
    let e = e.on_hover_change(move |_: &mut S, inside, _| {
        HOVER.with_borrow_mut(|k| {
            if inside { *k = Some(name.clone()); }
            else if k.as_deref() == Some(&name) { *k = None; }
        });
    });
    if !armed { return e.on_drag(handler) }
    let handler = Rc::new(handler);
    let update = handler.clone();
    e.pointer_lock(move |s: &mut S, [dx, dy], tx| {
        let Some(mut d) = RELATIVE.get() else { return };
        d.phase = Phase::Move;
        d.dx += dx;
        d.dy += dy;
        d.x = d.start_x + d.dx;
        d.y = d.start_y + d.dy;
        update(s, &mut d, tx);
        RELATIVE.set(Some(d));
    }).on_drag(move |s: &mut S, d: &mut Drag, tx| {
        match d.phase {
            Phase::Down => {
                handler(s, d, tx);
                RELATIVE.set(Some(*d));
            }
            Phase::Up => {
                if let Some(last) = RELATIVE.take().filter(|p| p.phase == Phase::Move) {
                    (d.dx, d.dy, d.x, d.y) = (last.dx, last.dy, last.x, last.y);
                }
                handler(s, d, tx);
            }
            Phase::Move => handler(s, d, tx),
        }
    })
}

fn drag<S: 'static, T: Copy + Into<f64> + From<f32> + 'static>(key: &str, e: El, start: f32, from: impl Fn(f32, &Drag) -> T + 'static, initial: T, on: OnChange<S, T>) -> El {
    let moved = move |d: &Drag| {
        let k = if FINE.get() { FINE_BY } else { 1.0 };
        let mut d = *d;
        (d.dx, d.dy) = (d.dx * k, d.dy * k);
        from(d.data, &d)
    };
    relative_drag(key, e.cursor(Cursor::ResizeNs), move |s: &mut S, d: &mut Drag, tx| match d.phase {
        Phase::Down => {
            d.data = start;
            // A view rebuild can replace this closure during the gesture.
            d.set_data_xy([initial.into() as f32, 0.0]);
            ALONE.set(tx.mods().shift);
            FINE.set(tx.mods().cmd || tx.mods().ctrl);
            on(s, initial, Gesture::Begin);
        }
        Phase::Move => on(s, moved(d), Gesture::Update),
        Phase::Up if d.cancelled() => on(s, T::from(d.data_xy()[0]), Gesture::Cancel),
        Phase::Up => on(s, moved(d), Gesture::Commit),
    })
}

/// A vertical volume fader on the shared meter scale. `height` is the thumb's travel.
pub fn fader<S: 'static>(key: &str, db: f32, height: f32, color: Color, aria: &str, on: impl Fn(&mut S, f32, Gesture) + 'static) -> El {
    let on: OnChange<S, f32> = Rc::new(on);
    let top = scale::db_to_top(db);
    let y = top * height;
    let (step, reset) = (on.clone(), on.clone());
    let body = el()
        .key(key)
        .grow(1.0)
        .h(height)
        .role("slider")
        .focusable(true)
        .label(format!("{aria} {}", scale::db_text(db)))
        .child(el().absolute(0.0, 0.0).w_full().h(height).center().child(el().w(4.0).h_full().radius(2.0).fill(fg(0.08))))
        .child(el().absolute(0.0, y).w_full().h(height - y).center().child(el().w(4.0).h_full().radius(2.0).fill(color.alpha(0.55))))
        .child(
            el().absolute(0.0, y - 9.0).w_full().h(18.0).center().child(
                row()
                    .size(34.0, 18.0)
                    .radius(5.0)
                    .gradient(THUMB_TOP(), KNOB())
                    .border(1.0, fg(0.25))
                    .shadow(4.0, 10.0, SHADOW())
                    .center()
                    .child(el().w(22.0).h(2.0).fill(color).box_shadow(glow(color, 6.0, 1.0))),
            ),
        )
        .on_step(move |s: &mut S, delta, _| step(s, (db.max(-60.0) + delta as f32 * 0.5).min(daw_core::mix::MAX_DB), Gesture::Step))
        .on_double_press(move |s: &mut S| reset(s, 0.0, Gesture::Step));
    drag(key, body, top, |start, d| scale::top_to_db((start + d.dy / d.h.max(1.0)).clamp(0.0, 1.0)), db, on)
}

fn arc(a0: f32, a1: f32, r: f32) -> Vec<[f32; 2]> {
    (0..=32)
        .map(|k| {
            let a = a0 + (a1 - a0) * k as f32 / 32.0;
            [20.0 + r * a.cos(), 20.0 + r * a.sin()]
        })
        .collect()
}

/// A pan knob from -1 (left) to 1 (right). Drag up or down to turn it.
pub fn pan_knob<S: 'static>(key: &str, pan: f32, color: Color, aria: &str, on: impl Fn(&mut S, f32, Gesture) + 'static) -> El {
    knob(key, Bipolar { value: pan, reset: 0.0, size: 40.0 }, color, aria, &pan_text(pan), on)
}

/// Where a [`knob`] is, from -1 to 1, where a double click puts it, and how big it's drawn.
#[derive(Clone, Copy, Debug)]
pub struct Bipolar {
    pub value: f32,
    pub reset: f32,
    pub size: f32,
}

/// A knob from -1 to 1 lit from the top, such as pan or width. Drag up or down to turn it.
pub fn knob<S: 'static>(key: &str, b: Bipolar, color: Color, aria: &str, shown: &str, on: impl Fn(&mut S, f32, Gesture) + 'static) -> El {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let Bipolar { value: v, reset: rest, size } = b;
    let on: OnChange<S, f32> = Rc::new(on);
    let start = PI * 0.75;
    let top = -FRAC_PI_2;
    let value = top + v * PI * 0.75;
    let mut s = Shape::new().stroke(arc(start, start + PI * 1.5, 15.0), 4.0, fg(0.08));
    if v.abs() > 0.001 {
        s = s.stroke(arc(top.min(value), top.max(value), 15.0), 4.0, color);
    }
    s = s.fill(arc(0.0, TAU, 9.0), KNOB()).line([20.0, 20.0], [20.0 + 9.0 * value.cos(), 20.0 + 9.0 * value.sin()], 2.0, LineCap::Round, TEXT());
    let (step, reset) = (on.clone(), on.clone());
    let body = canvas(s.view_box(40.0, 40.0))
        .key(key)
        .size(size, size)
        .role("slider")
        .focusable(true)
        .label(format!("{aria} {shown}"))
        .help(format!("{aria}: {shown}"))
        .on_step(move |s: &mut S, delta, _| step(s, (v + delta as f32 * 0.05).clamp(-1.0, 1.0), Gesture::Step))
        .on_double_press(move |s: &mut S| reset(s, rest, Gesture::Step));
    drag(key, body, v, |start, d| (start - d.dy / 120.0).clamp(-1.0, 1.0), v, on)
}

/// A width as a percentage.
pub fn width_text(width: f32) -> String {
    format!("W {:.0}%", width * 100.0)
}

/// A slim horizontal volume fader on the shared meter scale, for track headers: `h` tall, as
/// wide as it's given.
pub fn hfader<S: 'static>(key: &str, db: f32, h: f32, color: Color, aria: &str, on: impl Fn(&mut S, f32, Gesture) + 'static) -> El {
    let on: OnChange<S, f32> = Rc::new(on);
    let at = 1.0 - scale::db_to_top(db);
    let (step, reset) = (on.clone(), on.clone());
    let thumb = 8.0;
    let body = el()
        .key(key)
        .grow(1.0)
        .h(h)
        .role("slider")
        .focusable(true)
        .label(format!("{aria} {}", scale::db_text(db)))
        .help(format!("{aria}: {}", scale::db_text(db)))
        .child(el().absolute(0.0, (h - 3.0) / 2.0).w_full().h(3.0).radius(1.5).fill(fg(0.08)))
        .child(el().absolute(0.0, (h - 3.0) / 2.0).w_frac(at).h(3.0).radius(1.5).fill(color.alpha(0.55)))
        .child(
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .h(h)
                .child(el().grow(at).h(h))
                .child(el().w(thumb).h(h).radius(3.0).gradient(THUMB_TOP(), KNOB()).border(1.0, fg(0.25)).shadow(2.0, 6.0, SHADOW()).child(el().absolute(thumb / 2.0 - 0.5, 2.0).w(1.0).h(h - 4.0).fill(color)))
                .child(el().grow(1.0 - at).h(h)),
        )
        .on_step(move |s: &mut S, delta, _| step(s, (db.max(-60.0) + delta as f32 * 0.5).min(daw_core::mix::MAX_DB), Gesture::Step))
        .on_double_press(move |s: &mut S| reset(s, 0.0, Gesture::Step));
    drag(key, body, at, |start, d| scale::top_to_db(1.0 - (start + d.dx / d.w.max(1.0)).clamp(0.0, 1.0)), db, on).cursor(Cursor::ResizeEw)
}

pub fn pan_text(pan: f32) -> String {
    let mut out = String::new();
    write_pan(&mut out, pan);
    out
}

/// A pan as "C", "L20" or "R35".
pub fn write_pan(out: &mut String, pan: f32) {
    use std::fmt::Write as _;
    if pan.abs() < 0.005 {
        out.push('C');
    } else {
        let _ = write!(out, "{}{:.0}", if pan < 0.0 { 'L' } else { 'R' }, pan.abs() * 100.0);
    }
}

/// How a dragged number moves: change per point of travel, limits, and the double click value.
#[derive(Clone, Copy, Debug)]
pub struct NumberRange {
    pub per_point: f64,
    pub min: f64,
    pub max: f64,
    pub reset: f64,
}

/// A number edited by dragging up or down, such as tempo.
pub fn drag_number<S: 'static>(key: &str, value: f64, r: NumberRange, face: El, aria: &str, on: impl Fn(&mut S, f64, Gesture) + 'static) -> El {
    let NumberRange { per_point, min, max, reset: reset_to } = r;
    let on: OnChange<S, f64> = Rc::new(on);
    let (step, reset) = (on.clone(), on.clone());
    let body = face
        .key(key)
        .role("slider")
        .focusable(true)
        .label(aria)
        .help(format!("{aria}: drag up or down, double click to reset"))
        .on_step(move |s: &mut S, delta, _| step(s, (value + delta as f64).clamp(min, max), Gesture::Step))
        .on_double_press(move |s: &mut S| reset(s, reset_to, Gesture::Step));
    drag(key, body, value as f32, move |start, d| ((start as f64 - d.dy as f64 * per_point).clamp(min, max) * 100.0).round() / 100.0, value, on)
}

/// The face of a dragged value: its name over its value, on a tile `w` wide.
pub fn value_tile(label: impl Into<String>, value: impl Into<String>, w: f32) -> El {
    value_tile_with(label, rune_ui::text(value.into()).font(MONO).color(TEXT()).truncate(), w)
}

/// [`value_tile`] with its value line given whole, such as a field while it's typed into.
pub fn value_tile_with(label: impl Into<String>, value: El, w: f32) -> El {
    rune_ui::col()
        .w(w)
        .gap(3.0)
        .py(6.0)
        .px(6.0)
        .radius(8.0)
        .fill(fg(0.035))
        .border(1.0, fg(0.07))
        .hover_fill(fg(0.07))
        .child(rune_ui::text(label.into()).font(TINY).color(FAINT()).truncate())
        .child(value)
}

/// The face of a dial: its name, `arc` drawn in a 32 point square, and its value.
pub fn dial_face(label: impl Into<String>, arc: Shape, value: impl Into<String>) -> El {
    dial_face_with(label, arc, rune_ui::text(value.into()).font(MONO).color(TEXT()))
}

/// [`dial_face`] with its value line given whole, such as a field while it's typed into.
pub fn dial_face_with(label: impl Into<String>, arc: Shape, value: El) -> El {
    rune_ui::col()
        .gap(3.0)
        .py(6.0)
        .center()
        .radius(8.0)
        .hover_fill(fg(0.04))
        .child(rune_ui::text(label.into()).font(TINY).color(FAINT()))
        .child(canvas(arc.view_box(32.0, 32.0)).size(32.0, 32.0))
        .child(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::{Env, Runtime, Key, KeyEvent};

    #[test]
    fn only_hovered_knob_locks_and_release_or_escape_restores_pointer() {
        let mut rt = Runtime::new([0.0f32; 2], |values, cx| {
            pointer_frame(true, cx.pointer_locked());
            row().children((0..2).map(|i| pan_knob(&format!("pan-{i}"), values[i], TEAL(), "Pan",
                move |s: &mut [f32; 2], v, _| s[i] = v)))
        }, (120.0, 60.0), Env::new(true, 1.0));
        let frame = |rt: &mut Runtime<[f32; 2]>, n: f64| {
            for i in 0..3 { rt.frame(n + i as f64 * 0.016); }
        };
        frame(&mut rt, 0.0);
        for (i, x) in [20.0, 60.0, 60.0].into_iter().enumerate() {
            let start = 1.0 + i as f64;
            rt.pointer_move(x, 20.0);
            frame(&mut rt, start);
            rt.pointer_down(x, 20.0);
            frame(&mut rt, start+0.1);
            assert!(rt.pointer_locked(), "capture {i}");
            rt.pointer_motion(0.0, -30.0);
            frame(&mut rt, start+0.2);
            rt.pointer_motion(0.0, -30.0);
            frame(&mut rt, start+0.3);
            if i == 2 { rt.key(KeyEvent::from(Key::Escape)); }
            else { rt.pointer_up(x, 20.0); }
            frame(&mut rt, start+0.4);
            assert!(!rt.pointer_locked(), "release {i}");
            assert_eq!(rt.state, [0.5, if i == 0 { 0.0 } else { 0.5 }]);
        }
        pointer_frame(false, false);
    }
}
