//! The parts of a colour picker in the studio glass style: swatches, a saturation and value
//! square, and a hue strip. Callers keep the colour and get changes back through closures.

use crate::theme::*;
use daw_core::colour::from_hsv;
use rune_ui::{Color, Cursor, Drag, El, Key, LineCap, Phase, Shape, Tx, canvas, el};
use std::f32::consts::{FRAC_PI_2, PI};
use std::rc::Rc;

/// The built-in swatches: a bright row, then a deeper one that holds up on the light theme.
pub const SWATCHES: [(u32, &str); 20] = [
    (0xFF4D5E, "Red"),
    (0xFF8A4C, "Orange"),
    (0xFFC23D, "Amber"),
    (0xA3E05C, "Lime"),
    (0x3DDC84, "Green"),
    (0x2FD6B4, "Teal"),
    (0x5FE0F0, "Cyan"),
    (0x5B8CFF, "Blue"),
    (0xB07CFF, "Violet"),
    (0xFF5C8A, "Pink"),
    (0xC9343F, "Deep red"),
    (0xD2652B, "Rust"),
    (0xC99A1E, "Gold"),
    (0x6FA832, "Olive"),
    (0x23A05C, "Forest"),
    (0x1A9C83, "Sea"),
    (0x2A9FC0, "Steel"),
    (0x3D63D6, "Indigo"),
    (0x7F4FD6, "Purple"),
    (0xC8457A, "Plum"),
];

/// How many swatches sit in a row.
pub const PER_ROW: usize = 10;

/// A square of colour `fill` named `name`, `size` points across, ringed when `on`.
pub fn swatch(key: &str, fill: Color, name: &str, on: bool, size: f32) -> El {
    el().key(key)
        .size(size, size)
        .radius(6.0)
        .fill(fill)
        .border(if on { 2.0 } else { 1.0 }, if on { TEXT() } else { fg(0.12) })
        .hover_fill(fill.mix(white(1.0), 0.12))
        .box_shadow(glow(fill, if on { 10.0 } else { 0.0 }, if on { 0.6 } else { 0.0 }))
        .role("radio")
        .checked(on)
        .focusable(true)
        .press_on_return()
        .label(name)
        .help(name)
}

/// The swatch for no colour of its own: the theme's colour `fill`, struck through.
pub fn default_swatch(key: &str, fill: Color, name: &str, on: bool, size: f32) -> El {
    let slash = Shape::new().line([3.0, size - 3.0], [size - 3.0, 3.0], 1.5, LineCap::Round, fg(0.75)).view_box(size, size);
    swatch(key, fill.alpha(0.55), name, on, size).child(canvas(slash).absolute(0.0, 0.0).size(size, size))
}

type OnHsv<S> = Rc<dyn Fn(&mut S, [f32; 3])>;

fn colour(hsv: [f32; 3]) -> Color {
    rgb(from_hsv(hsv[0], hsv[1], hsv[2]))
}

/// The square that picks saturation (across) and value (down) at `hsv`'s hue, `size` points.
/// Drag or click in it; arrows step it, Shift by more.
pub fn sv_area<S: 'static>(key: &str, [w, h]: [f32; 2], hsv: [f32; 3], on: impl Fn(&mut S, [f32; 3]) + 'static) -> El {
    let on: OnHsv<S> = Rc::new(on);
    let [hue, sat, val] = hsv;
    let across: Vec<(f32, Color)> = (0..16).map(|k| k as f32 / 15.0).map(|s| (s, rgb(from_hsv(hue, s, 1.0)))).collect();
    let down: Vec<(f32, Color)> = (0..16).map(|k| k as f32 / 15.0).map(|t| (t, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 - (1.0 - t).powf(2.2) })).collect();
    let ring = el().absolute(sat * w - 7.0, (1.0 - val) * h - 7.0).size(14.0, 14.0).radius(7.0).fill(colour(hsv)).border(2.0, white(1.0)).shadow(2.0, 6.0, SHADOW());
    let (drag, keys) = (on.clone(), on);
    el().key(key)
        .size(w, h)
        .radius(8.0)
        .linear_gradient(FRAC_PI_2, across)
        .border(1.0, fg(0.1))
        .cursor(Cursor::Pointer)
        .role("slider")
        .focusable(true)
        .label(format!("Saturation {:.0}%, brightness {:.0}%", sat * 100.0, val * 100.0))
        .child(el().absolute(0.0, 0.0).size(w, h).radius(8.0).linear_gradient(PI, down))
        .child(ring)
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            if matches!(d.phase, Phase::Down | Phase::Move) {
                drag(s, [hue, (d.x / d.w.max(1.0)).clamp(0.0, 1.0), 1.0 - (d.y / d.h.max(1.0)).clamp(0.0, 1.0)]);
            }
        })
        .on_key(move |s: &mut S, e: &rune_ui::KeyEvent, _| {
            let by = if e.mods.shift { 0.1 } else { 0.02 };
            let (ds, dv) = match e.key {
                Key::Left => (-by, 0.0),
                Key::Right => (by, 0.0),
                Key::Up => (0.0, by),
                Key::Down => (0.0, -by),
                _ => return false,
            };
            keys(s, [hue, (sat + ds).clamp(0.0, 1.0), (val + dv).clamp(0.0, 1.0)]);
            true
        })
}

/// The strip that picks `hsv`'s hue, `w` points wide. Drag or click along it; arrows step it.
pub fn hue_strip<S: 'static>(key: &str, w: f32, hsv: [f32; 3], on: impl Fn(&mut S, [f32; 3]) + 'static) -> El {
    let on: OnHsv<S> = Rc::new(on);
    let [hue, sat, val] = hsv;
    let stops: Vec<(f32, Color)> = (0..=12).map(|k| k as f32 / 12.0).map(|t| (t, rgb(from_hsv(t, 1.0, 1.0)))).collect();
    let thumb = el().absolute(hue * w - 4.0, -3.0).size(8.0, 20.0).radius(4.0).fill(rgb(from_hsv(hue, 1.0, 1.0))).border(2.0, white(1.0)).shadow(2.0, 6.0, SHADOW());
    let (drag, step) = (on.clone(), on);
    el().key(key)
        .size(w, 14.0)
        .radius(7.0)
        .linear_gradient(FRAC_PI_2, stops)
        .border(1.0, fg(0.1))
        .cursor(Cursor::Pointer)
        .role("slider")
        .label(format!("Hue {:.0}°", hue * 360.0))
        .child(thumb)
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            if matches!(d.phase, Phase::Down | Phase::Move) {
                drag(s, [(d.x / d.w.max(1.0)).clamp(0.0, 0.999), sat, val]);
            }
        })
        .on_step(move |s: &mut S, delta, _| step(s, [(hue + delta as f32 / 120.0).rem_euclid(1.0), sat, val]))
}
