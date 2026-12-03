//! The multiband editor: bands as regions over the live spectrum, each showing its range and
//! its gain change as it happens. Double-click to add a band, drag it to move it and set its
//! range, drag its edges to resize, right-click to compress or expand.

use super::fx::{CHANGE_DB, band_color, circle, display, freq_x, param_knob, x_freq};
use crate::app::State;
use crate::kit::{Axis, Gesture, chip, text_button};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, DynBand, DynamicsMode, MB_BANDS, Multiband};
use rune_ui::{Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, canvas, col, el, row, text};

const EDGE: f32 = 5.0;
const PARAMS: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Body,
    Low,
    High,
}

/// A band being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct MbGrab {
    band: usize,
    part: Part,
    low: f32,
    high: f32,
    range: f32,
}

fn mb_of(s: &State, owner: Option<TrackId>, slot: usize) -> Option<Multiband> {
    match s.chain(owner).get(slot)?.builtin? {
        Builtin::Multiband(m) => Some(m),
        _ => None,
    }
}

fn change(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Multiband)) {
    s.change_builtin(owner, slot, label, g, |b| {
        if let Builtin::Multiband(m) = b {
            f(m);
        }
    });
}

fn y(db: f32, h: f32) -> f32 {
    h / 2.0 - db.clamp(-CHANGE_DB, CHANGE_DB) / CHANGE_DB * (h / 2.0)
}

/// Arrows over a band's edges, a hand over its body.
fn part_cursor(part: Part, held: bool) -> Cursor {
    match part {
        Part::Low | Part::High => Cursor::ResizeEw,
        Part::Body if held => Cursor::Grabbing,
        Part::Body => Cursor::Grab,
    }
}

fn hit(m: &Multiband, selected: Option<usize>, x: f32, w: f32) -> Option<(usize, Part)> {
    let under = |i: usize, b: &DynBand| {
        let (lo, hi) = (freq_x(b.low, w), freq_x(b.high, w));
        if (x - lo).abs() <= EDGE {
            Some((i, Part::Low))
        } else if (x - hi).abs() <= EDGE {
            Some((i, Part::High))
        } else if x > lo && x < hi {
            Some((i, Part::Body))
        } else {
            None
        }
    };
    selected.and_then(|i| m.bands.get(i).filter(|b| b.used).and_then(|b| under(i, b))).or_else(|| m.bands.iter().enumerate().filter(|(_, b)| b.used).find_map(|(i, b)| under(i, b)))
}

fn drag(s: &mut State, d: &mut Drag, owner: Option<TrackId>, slot: usize) {
    let Some(m) = mb_of(s, owner, slot) else { return };
    let (w, h) = (d.w, d.h);
    match d.phase {
        Phase::Down => {
            s.mb_grab = None;
            match (hit(&m, s.mb_band, d.x, w), d.clicks) {
                (Some((i, _)), 2) => change(s, owner, slot, "Toggle band", Gesture::Step, |m| m.bands[i].on = !m.bands[i].on),
                (Some((i, part)), _) => {
                    let b = m.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part, low: b.low, high: b.high, range: b.range_db });
                    change(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, 2) => {
                    let mut next = m;
                    let Some(i) = next.add(x_freq(d.x, w)) else { return };
                    let b = next.bands[i];
                    s.mb_band = Some(i);
                    s.mb_grab = Some(MbGrab { band: i, part: Part::Body, low: b.low, high: b.high, range: b.range_db });
                    change(s, owner, slot, "Add band", Gesture::Begin, |m| *m = next);
                }
                (None, _) => s.mb_band = None,
            }
        }
        Phase::Move => {
            let Some(g) = s.mb_grab else { return };
            let shift = |f: f32| x_freq(freq_x(f, w) + d.dx, w);
            change(s, owner, slot, "Move band", Gesture::Update, |m| {
                let b = &mut m.bands[g.band];
                match g.part {
                    Part::Body => {
                        let k = (shift(g.low) / g.low).clamp(10.0 / g.low, 30_000.0 / g.high);
                        b.low = g.low * k;
                        b.high = g.high * k;
                        b.range_db = (g.range - d.dy / (h / 2.0) * CHANGE_DB).clamp(-48.0, 24.0);
                    }
                    Part::Low => b.low = shift(g.low).min(b.high / 1.05),
                    Part::High => b.high = shift(g.high).max(b.low * 1.05),
                }
            });
        }
        Phase::Up => {
            if s.mb_grab.take().is_some() {
                change(s, owner, slot, "Move band", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn apply_menu(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    match id {
        "compress" => change(s, owner, slot, "Compress", Gesture::Step, |m| m.bands[i].mode = DynamicsMode::Compress),
        "expand" => change(s, owner, slot, "Expand", Gesture::Step, |m| m.bands[i].mode = DynamicsMode::Expand),
        "toggle" => change(s, owner, slot, "Toggle band", Gesture::Step, |m| m.bands[i].on = !m.bands[i].on),
        "delete" => {
            change(s, owner, slot, "Delete band", Gesture::Step, |m| m.bands[i] = DynBand::default());
            s.mb_band = None;
        }
        _ => {}
    }
}

fn band_menu(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(m) = mb_of(s, owner, slot) else { return };
    let b = m.bands[i];
    let menu = PopupMenu::new()
        .item(PopupItem::new("compress", "Compress").checked(b.mode == DynamicsMode::Compress))
        .item(PopupItem::new("expand", "Expand").checked(b.mode == DynamicsMode::Expand))
        .separator()
        .item(PopupItem::new("toggle", if b.on { "Disable band" } else { "Enable band" }))
        .item(PopupItem::new("delete", "Delete band"));
    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            apply_menu(s, owner, slot, i, id);
        }
    });
}

fn regions(m: &Multiband, selected: Option<usize>, w: f32, h: f32) -> Shape {
    let mut sh = Shape::new();
    for (i, b) in m.bands.iter().enumerate().filter(|(_, b)| b.used) {
        let c = if b.on { band_color(i) } else { GHOST() };
        let sel = selected == Some(i);
        let (lo, hi) = (freq_x(b.low, w), freq_x(b.high, w));
        sh = sh.rect([lo, 0.0, hi - lo, h], c.alpha(if sel { 0.13 } else { 0.06 }));
        sh = sh.rect([lo - 1.0, 0.0, 2.0, h], c.alpha(if sel { 0.9 } else { 0.5 }));
        sh = sh.rect([hi - 1.0, 0.0, 2.0, h], c.alpha(if sel { 0.9 } else { 0.5 }));
        let ry = y(b.range_db, h);
        let mut x = lo + 2.0;
        while x < hi - 2.0 {
            sh = sh.rect([x, ry - 0.75, (hi - 2.0 - x).min(6.0), 1.5], c.alpha(0.85));
            x += 10.0;
        }
        sh = circle(sh, [(lo + hi) / 2.0, ry], if sel { 7.0 } else { 5.5 }, c);
    }
    sh
}

/// Each band's gain change as it happens: a bar from the 0 dB line, down or up.
fn changes(s: &State, m: &Multiband, w: f32, h: f32) -> Vec<El> {
    let half = h / 2.0;
    m.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used && b.on)
        .flat_map(|(i, b)| {
            let (lo, hi) = (freq_x(b.low, w), freq_x(b.high, w));
            let c = band_color(i);
            let down = el().absolute(lo + 1.0, half).size((hi - lo - 2.0).max(0.0), half).clip_rounded(0.0).child(el().absolute(0.0, 0.0).size((hi - lo - 2.0).max(0.0), half).fill(c.alpha(0.45)).live_offset(&s.lives.fx_down[i].bind(Axis::Down, half)));
            let up = el().absolute(lo + 1.0, 0.0).size((hi - lo - 2.0).max(0.0), half).clip_rounded(0.0).child(el().absolute(0.0, 0.0).size((hi - lo - 2.0).max(0.0), half).fill(c.alpha(0.45)).live_offset(&s.lives.fx_up[i].bind(Axis::Vertical, half)));
            [down, up]
        })
        .collect()
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let b = Builtin::Multiband(*m);
    let globals = row().gap(6.0).child(param_knob(owner, slot, &b, PARAMS * MB_BANDS + 1)).child(param_knob(owner, slot, &b, PARAMS * MB_BANDS));
    let Some(i) = s.mb_band.filter(|&i| m.bands[i].used) else {
        let hint = text("Double-click to add a band · drag it to move and set its range · drag its edges to resize · right-click to compress or expand").font(SMALL).color(FAINT()).grow(1.0).wrap();
        return row().gap(10.0).center_y().child(hint).child(globals);
    };
    let band = m.bands[i];
    let c = band_color(i);
    let head = col()
        .gap(5.0)
        .w(118.0)
        .child(row().gap(6.0).center_y().child(crate::kit::dot(if band.on { c } else { GHOST() }, 8.0)).child(text(format!("Band {}", i + 1)).font(NAME).color(TEXT())))
        .child(
            row()
                .gap(4.0)
                .child(chip("mb-band-on", if band.on { "On" } else { "Off" }, band.on, c, "Enable band", 38.0).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "toggle")))
                .child(text_button("mb-band-del", "✕", None).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "delete"))),
        );
    let modes = col()
        .gap(5.0)
        .child(chip("mb-compress", "Compress", band.mode == DynamicsMode::Compress, c, "Compress the band", 76.0).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "compress")))
        .child(chip("mb-expand", "Expand", band.mode == DynamicsMode::Expand, c, "Expand the band", 76.0).on_press(move |s: &mut State| apply_menu(s, owner, slot, i, "expand")));
    let pair = |a: usize, z: usize| col().gap(6.0).child(param_knob(owner, slot, &b, PARAMS * i + a)).child(param_knob(owner, slot, &b, PARAMS * i + z));
    let knobs = row().gap(6.0).child(pair(0, 1)).child(pair(2, 3)).child(pair(4, 8)).child(pair(5, 6)).child(col().child(param_knob(owner, slot, &b, PARAMS * i + 7)));
    row().gap(14.0).center_y().child(head).child(modes).child(knobs).child(el().grow(1.0)).child(globals)
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, m: &Multiband) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = 196.0;
    let selected = s.mb_band.filter(|&i| m.bands[i].used);
    let mut layers = changes(s, m, w, h);
    layers.push(canvas(regions(m, selected, w, h).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
    let shown = display(s, "fx-display", [w, h], CHANGE_DB, 6.0, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, _| drag(s, d, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(m) = mb_of(s, owner, slot) else { return };
            if let Some((i, _)) = hit(&m, s.mb_band, p.x, p.w) {
                s.mb_band = Some(i);
                band_menu(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(s.mb_grab.map(|g| part_cursor(g.part, true)).or(s.hovered("multiband")).unwrap_or(Cursor::Default));
    let shown = crate::cursor::hover(shown, "multiband", move |s, p| {
        mb_of(s, owner, slot).and_then(|m| hit(&m, s.mb_band, p.x, p.w)).map_or(Cursor::Default, |(_, part)| part_cursor(part, false))
    });
    col().grow(1.0).min_w(0.0).gap(10.0).child(shown).child(band_panel(s, owner, slot, m))
}
