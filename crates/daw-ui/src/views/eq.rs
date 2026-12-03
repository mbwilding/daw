//! The EQ editor: bands as nodes over the live spectrum. Double-click to add a band, drag
//! to move it (Shift for fine), scroll to change its Q, right-click for its shape, slope and
//! stereo placement.

use super::fx::{band_color, circle, display, freq_x, param_knob, ring, x_freq};
use crate::app::State;
use crate::kit::{Gesture, chip, text_button};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, EQ_BANDS, Eq, EqBand, FilterShape, Placement, SLOPES};
use rune_ui::{Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

const RANGES: [f32; 4] = [6.0, 12.0, 18.0, 30.0];
const POINTS: usize = 260;
const RATE: f32 = 48_000.0;
const HIT: f32 = 12.0;

/// A band being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct EqGrab {
    band: usize,
    freq: f32,
    gain: f32,
    q: f32,
}

fn eq_of(s: &State, owner: Option<TrackId>, slot: usize) -> Option<Eq> {
    match s.chain(owner).get(slot)?.builtin? {
        Builtin::Eq(e) => Some(e),
        _ => None,
    }
}

fn change(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Eq)) {
    s.change_builtin(owner, slot, label, g, |b| {
        if let Builtin::Eq(e) = b {
            f(e);
        }
    });
}

fn node_y(b: &EqBand, h: f32, range: f32) -> f32 {
    let g = if b.shape.has_gain() { b.gain_db } else { 0.0 };
    h / 2.0 - g.clamp(-range, range) / range * (h / 2.0)
}

fn hit(e: &Eq, x: f32, y: f32, w: f32, h: f32, range: f32) -> Option<usize> {
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used)
        .map(|(i, b)| (i, (freq_x(b.freq, w) - x).hypot(node_y(b, h, range) - y)))
        .filter(|(_, d)| *d <= HIT)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(e) = eq_of(s, owner, slot) else { return };
    let (w, h, range) = (d.w, d.h, s.eq_range);
    match d.phase {
        Phase::Down => {
            s.eq_grab = None;
            match (hit(&e, d.x, d.y, w, h, range), d.clicks) {
                (Some(i), 2) => change(s, owner, slot, "Toggle band", Gesture::Step, |e| e.bands[i].on = !e.bands[i].on),
                (Some(i), _) => {
                    let b = e.bands[i];
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: b.freq, gain: b.gain_db, q: b.q });
                    change(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, 2) => {
                    let gain = (h / 2.0 - d.y) / (h / 2.0) * range;
                    let band = EqBand::at(x_freq(d.x, w), gain);
                    let Some(i) = e.bands.iter().position(|b| !b.used) else { return };
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: band.freq, gain: band.gain_db, q: band.q });
                    change(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[i] = band);
                }
                (None, _) => s.eq_band = None,
            }
        }
        Phase::Move => {
            let Some(g) = s.eq_grab else { return };
            let fine = if tx.mods().shift { 0.15 } else { 1.0 };
            let (dx, dy) = (d.dx * fine, d.dy * fine);
            let gain_shape = e.bands[g.band].shape.has_gain();
            change(s, owner, slot, "Move band", Gesture::Update, |e| {
                let b = &mut e.bands[g.band];
                b.freq = x_freq(freq_x(g.freq, w) + dx, w);
                if gain_shape {
                    b.gain_db = (g.gain - dy / (h / 2.0) * range).clamp(-30.0, 30.0);
                } else {
                    b.q = (g.q * (-dy * 0.02).exp()).clamp(0.025, 40.0);
                }
            });
        }
        Phase::Up => {
            if s.eq_grab.take().is_some() {
                change(s, owner, slot, "Move band", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn wheel(s: &mut State, e: WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(eq) = eq_of(s, owner, slot) else { return false };
    let [w, h] = s.lives.fx_size.get();
    let Some(i) = hit(&eq, e.x, e.y, w, h, s.eq_range).or(s.eq_band.filter(|&i| eq.bands[i].used)) else { return false };
    s.eq_band = Some(i);
    let factor = (e.dy * 0.01).exp();
    change(s, owner, slot, "Band Q", Gesture::Step, |eq| eq.bands[i].q = (eq.bands[i].q * factor).clamp(0.025, 40.0));
    true
}

fn band_menu(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(e) = eq_of(s, owner, slot) else { return };
    let b = e.bands[i];
    let shapes = FilterShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(b.shape == *sh)));
    let slopes = SLOPES.iter().fold(PopupMenu::new(), |m, sl| m.item(PopupItem::new(format!("slope:{sl}"), format!("{sl} dB/oct")).checked(b.slope == *sl)));
    let places = Placement::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, p)| m.item(PopupItem::new(format!("place:{k}"), p.name()).checked(b.placement == *p)));
    let menu = shapes
        .separator()
        .submenu_enabled("Slope", slopes, b.shape.has_slope())
        .submenu("Placement", places)
        .separator()
        .item(PopupItem::new("toggle", if b.on { "Disable band" } else { "Enable band" }))
        .item(PopupItem::new("delete", "Delete band"));
    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
        let Some(id) = picked else { return };
        apply_menu(s, owner, slot, i, id);
    });
}

fn apply_menu(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let n: usize = n.parse().unwrap_or(0);
    match what {
        "shape" => change(s, owner, slot, "Band shape", Gesture::Step, |e| set_shape(&mut e.bands[i], FilterShape::ALL[n.min(7)])),
        "slope" => change(s, owner, slot, "Band slope", Gesture::Step, |e| e.bands[i].slope = n as u8),
        "place" => change(s, owner, slot, "Band placement", Gesture::Step, |e| e.bands[i].placement = Placement::ALL[n.min(4)]),
        "toggle" => change(s, owner, slot, "Toggle band", Gesture::Step, |e| e.bands[i].on = !e.bands[i].on),
        "delete" => {
            change(s, owner, slot, "Delete band", Gesture::Step, |e| e.bands[i] = EqBand::default());
            s.eq_band = None;
        }
        _ => {}
    }
}

fn set_shape(b: &mut EqBand, shape: FilterShape) {
    if shape.has_slope() != b.shape.has_slope() {
        b.q = if shape.has_slope() { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
    }
    b.shape = shape;
}

fn curves(e: &Eq, selected: Option<usize>, w: f32, h: f32, range: f32) -> Shape {
    let freqs: Vec<f32> = (0..=POINTS).map(|i| x_freq(i as f32 / POINTS as f32 * w, w)).collect();
    let xs: Vec<f32> = (0..=POINTS).map(|i| i as f32 / POINTS as f32 * w).collect();
    let y = |db: f32| h / 2.0 - db.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0);
    let area = |gains: &[f32]| -> Vec<[f32; 2]> {
        let mut pts: Vec<[f32; 2]> = xs.iter().zip(gains).map(|(&x, &g)| [x, y(g)]).collect();
        pts.push([w, h / 2.0]);
        pts.push([0.0, h / 2.0]);
        pts
    };
    let mut sh = Shape::new();
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.active()) {
        let gains = daw_dsp::band_response(b, RATE, &freqs);
        let c = band_color(i);
        sh = sh.fill(area(&gains), c.alpha(if selected == Some(i) { 0.22 } else { 0.09 }));
    }
    let total = daw_dsp::eq_response(e, RATE, &freqs, |_| true);
    let line: Vec<[f32; 2]> = xs.iter().zip(&total).map(|(&x, &g)| [x, y(g)]).collect();
    sh = sh.stroke(line, 2.0, TEXT().alpha(0.92));
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used) {
        let c = if b.on { band_color(i) } else { GHOST() };
        let at = [freq_x(b.freq, w), node_y(b, h, range)];
        sh = circle(sh, at, 8.0, c.alpha(if b.on { 0.95 } else { 0.6 }));
        if selected == Some(i) {
            sh = ring(sh, at, 11.5, 2.0, TEXT());
        }
    }
    sh
}

fn node_labels(e: &Eq, w: f32, h: f32, range: f32) -> Vec<El> {
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used)
        .map(|(i, b)| {
            let label = match b.placement {
                Placement::Stereo => format!("{}", i + 1),
                p => format!("{}{}", i + 1, &p.name()[..1]),
            };
            let x = freq_x(b.freq, w) - if label.len() > 1 { 6.0 } else { 3.0 };
            text(label).font(SCALE).color(INK()).absolute(x, node_y(b, h, range) - 5.5)
        })
        .collect()
}

fn picker_button(key: String, label: String, color: Option<rune_ui::Color>, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    text_button(&key, &label, color).on_press_tx(on)
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let b = Builtin::Eq(*e);
    let output = param_knob(owner, slot, &b, 3 * EQ_BANDS);
    let range = s.eq_range;
    let scale = chip("eq-range", &format!("±{range:.0} dB"), false, TEAL(), "Display range", 62.0).on_press(move |s: &mut State| {
        let k = RANGES.iter().position(|r| *r == s.eq_range).unwrap_or(2);
        s.eq_range = RANGES[(k + 1) % RANGES.len()];
    });
    let Some(i) = s.eq_band.filter(|&i| e.bands[i].used) else {
        let hint = text("Double-click to add a band · drag to move, Shift for fine · scroll for Q · right-click for shape").font(SMALL).color(FAINT()).grow(1.0);
        return row().gap(10.0).center_y().child(hint).child(scale).child(output);
    };
    let band = e.bands[i];
    let c = band_color(i);
    let shape_menu = move |_: &mut State, tx: &mut Tx| {
        let menu = FilterShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(band.shape == *sh)));
        tx.popup_menu(menu, "eq-shape", move |s: &mut State, picked, _| {
            if let Some(id) = picked {
                apply_menu(s, owner, slot, i, id);
            }
        });
    };
    let slope_menu = move |_: &mut State, tx: &mut Tx| {
        let menu = SLOPES.iter().fold(PopupMenu::new(), |m, sl| m.item(PopupItem::new(format!("slope:{sl}"), format!("{sl} dB/oct")).checked(band.slope == *sl)));
        tx.popup_menu(menu, "eq-slope", move |s: &mut State, picked, _| {
            if let Some(id) = picked {
                apply_menu(s, owner, slot, i, id);
            }
        });
    };
    let place_menu = move |_: &mut State, tx: &mut Tx| {
        let menu = Placement::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, p)| m.item(PopupItem::new(format!("place:{k}"), p.name()).checked(band.placement == *p)));
        tx.popup_menu(menu, "eq-place", move |s: &mut State, picked, _| {
            if let Some(id) = picked {
                apply_menu(s, owner, slot, i, id);
            }
        });
    };
    let head = col()
        .gap(5.0)
        .w(118.0)
        .child(row().gap(6.0).center_y().child(crate::kit::dot(if band.on { c } else { GHOST() }, 8.0)).child(text(format!("Band {}", i + 1)).font(NAME).color(TEXT())))
        .child(row().gap(4.0).child(chip("eq-band-on", if band.on { "On" } else { "Off" }, band.on, c, "Enable band", 38.0).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "toggle"))).child(text_button("eq-band-del", "✕", None).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "delete"))));
    let pickers = col()
        .gap(5.0)
        .child(picker_button("eq-shape".into(), band.shape.name().into(), Some(c), shape_menu))
        .child(
            row()
                .gap(5.0)
                .children(band.shape.has_slope().then(|| picker_button("eq-slope".into(), format!("{} dB/oct", band.slope), None, slope_menu)))
                .child(picker_button("eq-place".into(), band.placement.name().into(), (band.placement != Placement::Stereo).then_some(c), place_menu)),
        );
    let knobs = row()
        .gap(6.0)
        .child(param_knob(owner, slot, &b, 3 * i))
        .children(band.shape.has_gain().then(|| param_knob(owner, slot, &b, 3 * i + 1)))
        .child(param_knob(owner, slot, &b, 3 * i + 2));
    row().gap(14.0).center_y().child(head).child(pickers).child(knobs).child(el().grow(1.0)).child(scale).child(output)
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = 196.0;
    let range = s.eq_range;
    let selected = s.eq_band.filter(|&i| e.bands[i].used);
    let layers = vec![
        canvas(curves(e, selected, w, h, range).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
        el().absolute(0.0, 0.0).size(w, h).children(node_labels(e, w, h, range)),
    ];
    let shown = display(s, "fx-display", [w, h], range, if range > 12.0 { 6.0 } else { 3.0 }, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| wheel(s, ev, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(eq) = eq_of(s, owner, slot) else { return };
            if let Some(i) = hit(&eq, p.x, p.y, p.w, p.h, s.eq_range) {
                s.eq_band = Some(i);
                band_menu(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(if s.eq_grab.is_some() { Cursor::Grabbing } else { s.hovered("eq").unwrap_or(Cursor::Default) });
    let shown = crate::cursor::hover(shown, "eq", move |s, p| {
        let over = eq_of(s, owner, slot).and_then(|e| hit(&e, p.x, p.y, p.w, p.h, s.eq_range));
        if over.is_some() { Cursor::Grab } else { Cursor::Default }
    });
    col().grow(1.0).min_w(0.0).gap(10.0).child(shown).child(band_panel(s, owner, slot, e))
}
