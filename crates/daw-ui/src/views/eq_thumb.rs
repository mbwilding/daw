//! A small EQ curve that edits the EQ it shows, as the instance list's are: drag a band's dot
//! for its frequency and gain, double click to add a band or turn one on and off, and scroll
//! over a dot for its Q. Each change is one undo step.

use super::fx_kit::{self, FreqView, band_color, change, circle, read};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Eq, EqBand};
use rune_ui::{Color, Cursor, Drag, El, Phase, Shape, Tx, WheelEvent, canvas};

/// The range either side of 0 dB a thumbnail shows.
pub const DB: f32 = 24.0;
const POINTS: usize = 120;
const HIT: f32 = 9.0;

fn dot(b: &EqBand, size: [f32; 2]) -> [f32; 2] {
    super::eq_pick::dot(b, FreqView::FULL, size, DB)
}

/// The EQ's curve and its bands' dots, `size` big, the curve in `color`.
pub fn shape(e: &Eq, [w, h]: [f32; 2], color: Color) -> Shape {
    let v = FreqView::FULL;
    let freqs: Vec<f32> = (0..=POINTS).map(|i| v.f(i as f32 / POINTS as f32 * w, w)).collect();
    let gains = daw_dsp::eq_response(e, super::eq::rate(), &freqs, |_| true);
    let line: Vec<[f32; 2]> = freqs.iter().zip(gains).map(|(&f, g)| [v.x(f, w), h / 2.0 - g.clamp(-DB * 1.2, DB * 1.2) / DB * (h / 2.0)]).collect();
    let mut sh = Shape::new().stroke(vec![[0.0, h / 2.0], [w, h / 2.0]], 1.0, fg(0.08)).stroke(line, 1.5, color);
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used) {
        sh = circle(sh, dot(b, [w, h]), 3.5, if b.on { band_color(i) } else { GHOST() });
    }
    sh
}

fn hit(b: &Builtin, p: [f32; 2], size: [f32; 2]) -> Option<u8> {
    let Builtin::Eq(e) = b else { return None };
    nearest(e, p, size).map(|i| i as u8)
}

fn nearest(e: &Eq, p: [f32; 2], size: [f32; 2]) -> Option<usize> {
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used)
        .map(|(i, b)| {
            let d = dot(b, size);
            (i, (d[0] - p[0]).hypot(d[1] - p[1]))
        })
        .filter(|(_, d)| *d <= HIT)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn apply(b: &mut Builtin, k: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let Builtin::Eq(e) = b else { return };
    let Some(band) = e.bands.get_mut(k as usize) else { return };
    band.freq = FreqView::FULL.shift(band.freq, dx, w).clamp(10.0, 30_000.0);
    if band.shape.has_gain() {
        band.gain_db = (band.gain_db - dy / (h / 2.0).max(1.0) * DB).clamp(-30.0, 30.0);
    }
}

/// Drag, double click or scroll the EQ in `owner`'s chain at `slot` from its thumbnail.
pub fn drag(s: &mut State, d: &Drag, tx: &Tx, owner: Option<TrackId>, slot: usize) {
    if d.phase == Phase::Down && crate::kit::double(d.clicks) {
        let Some(e) = read::<Eq>(s, owner, slot) else { return };
        let size = [d.w, d.h];
        match nearest(&e, [d.start_x, d.start_y], size) {
            Some(i) => change::<Eq>(s, owner, slot, "Toggle band", Gesture::Step, |e| e.bands[i].on = !e.bands[i].on),
            None => {
                let gain = ((d.h / 2.0 - d.start_y) / (d.h / 2.0).max(1.0) * DB).clamp(-30.0, 30.0);
                let band = EqBand::at(FreqView::FULL.f(d.start_x, d.w), gain);
                change::<Eq>(s, owner, slot, "Add band", Gesture::Step, |e| {
                    let _ = e.add(band);
                });
            }
        }
        return;
    }
    fx_kit::grab(s, d, tx, owner, slot, "Move band", hit, apply);
}

fn wheel(s: &mut State, ev: &WheelEvent, size: [f32; 2], owner: Option<TrackId>, slot: usize) -> bool {
    let Some(e) = read::<Eq>(s, owner, slot) else { return false };
    let Some(i) = nearest(&e, [ev.x, ev.y], size) else { return false };
    let k = (ev.dy * if ev.mods.shift { 0.002 } else { 0.01 }).exp();
    change::<Eq>(s, owner, slot, "Band Q", Gesture::Step, |e| e.bands[i].q = (e.bands[i].q * k).clamp(0.025, 40.0));
    true
}

/// A thumbnail of the EQ in `owner`'s chain at `slot` that edits it, `size` big.
pub fn thumb(owner: Option<TrackId>, slot: usize, e: &Eq, size: [f32; 2], color: Color) -> El {
    let [w, h] = size;
    canvas(shape(e, size, color).view_box(w, h))
        .key(format!("eq-thumb-{}-{slot}", owner.map_or(0, |t| t.0 + 1)))
        .size(w, h)
        .cursor(Cursor::Grab)
        .help("Drag a dot to move its band · double click to add a band or turn one on and off · scroll over a dot for its Q")
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| s.settings.wheel_adjusts && wheel(s, &ev, size, owner, slot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_thumbnail_dot_moves_that_eqs_band_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (a, b) = (Some(s.project.tracks[0].id), Some(s.project.tracks[1].id));
        s.add_fx(a, "EQ");
        s.add_fx(b, "EQ");
        change::<Eq>(&mut s, b, 0, "Bands", Gesture::Step, |e| {
            let _ = e.add(EqBand::at(1000.0, 0.0));
        });
        s.selected = a;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        s.fx_chrome.instances = true;
        let mut rt = crate::cursor::window(s);
        let key = format!("eq-thumb-{}-0", b.unwrap().0 + 1);
        let r = crate::cursor::rect(&rt, &key);
        let [x, y] = dot(&EqBand::at(1000.0, 0.0), [r[2], r[3]]);
        let (x, y) = (r[0] + x, r[1] + y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 10.0, y - 10.0);
        rt.pointer_move(x + 20.0, y - r[3] / 4.0);
        rt.pointer_up(x + 20.0, y - r[3] / 4.0);
        rt.frame(1.0);
        let mut got = None;
        rt.update(|s, _| got = Some((read::<Eq>(s, b, 0).unwrap().bands[0], s.history.undo_label().map(str::to_string))));
        let (band, label) = got.unwrap();
        assert!(band.freq > 1000.0 && (band.gain_db - DB / 2.0).abs() < 0.5, "{band:?}");
        assert_eq!(label.as_deref(), Some("Move band"));
    }
}
