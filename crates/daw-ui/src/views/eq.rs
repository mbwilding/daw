//! The EQ editor: bands as nodes over the live spectrum. Double-click to add a band, or drag
//! the curve to pull one out of it, drag a band to move it (Shift for fine), scroll to change its Q, right-click for its shape, slope and
//! stereo placement.

use std::sync::atomic::{AtomicU32, Ordering};
use super::eq_pick::{self, bit};
use super::fx_kit::{self, CHANGE_DB, FreqView, band_act, band_act_label, band_color, band_head, band_menu, bar, change, circle, controls, editor, group, knob_group, listen, listening, phase_pickers, picker, read, ring, second, switches, toggle, unlisten};
use crate::app::State;
use crate::kit::{Axis, Gesture};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{BRICKWALL, Builtin, Character, EQ_BANDS, EQ_DYN_PARAMS, SplitInto, Eq, EqBand, EqPhase, FilterShape, PanMode, Param, Placement, Unit, slope_name};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, el, text};

pub const RANGES: [f32; 5] = [3.0, 6.0, 12.0, 18.0, 30.0];
const POINTS: usize = 260;
pub(crate) const RATE: f32 = 48_000.0;
static SHOWN_RATE: AtomicU32 = AtomicU32::new(RATE as u32);

/// The sample rate effect responses are drawn at: the one the project plays at.
pub(crate) fn rate() -> f32 {
    SHOWN_RATE.load(Ordering::Relaxed) as f32
}

pub(crate) fn show_rate(rate: u32) {
    SHOWN_RATE.store(rate, Ordering::Relaxed);
}
const HIT: f32 = 12.0;

/// A band being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct EqGrab {
    band: usize,
    freq: f32,
    gain: f32,
    q: f32,
    /// Held with Alt to listen: to the band, or to a narrow sweep that follows the mouse.
    listen: Option<Listen>,
    /// Pressed on the curve: the band is added once the mouse moves.
    pending: bool,
    /// The solo level when listening began, and where the drag has taken it.
    solo: [f32; 2],
    /// Picked up by its dot on the piano, so it moves from note to note.
    note: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Listen {
    Band,
    Sweep,
}

/// The first of each band's dynamic parameters: threshold, range, attack and release.
const DYNAMIC: usize = 3 * EQ_BANDS + 1;
const OUTPUT: usize = 3 * EQ_BANDS;
const INPUT: usize = DYNAMIC + EQ_DYN_PARAMS * EQ_BANDS;
const GAIN_SCALE: usize = INPUT + 1;
const PAN: usize = INPUT + 2;

fn node_y(b: &EqBand, h: f32, range: f32) -> f32 {
    let g = if b.shape.has_gain() { b.gain_db } else { 0.0 };
    h / 2.0 - g.clamp(-range, range) / range * (h / 2.0)
}

fn hit(e: &Eq, v: FreqView, x: f32, y: f32, w: f32, h: f32, range: f32) -> Option<usize> {
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used)
        .map(|(i, b)| (i, (v.x(b.freq, w) - x).hypot(node_y(b, h, range) - y)))
        .filter(|(_, d)| *d <= HIT)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The frozen spectrum's peak under (`x`, `y`): its place in [`State::grab_peaks`] and on the
/// display.
fn peak_at(peaks: &[[f32; 3]], v: FreqView, x: f32, y: f32, w: f32, h: f32) -> Option<(usize, [f32; 2])> {
    peaks
        .iter()
        .map(|p| [v.x(p[0], w), h * (1.0 - p[1])])
        .enumerate()
        .filter(|(_, at)| (at[0] - x).abs() < HIT && (at[1] - y).abs() < 2.0 * HIT)
        .min_by(|a, b| (a.1[0] - x).abs().total_cmp(&(b.1[0] - x).abs()))
}

/// Where the summed curve is at `x`, if it's within reach of `y` and there's a band free to add.
fn on_curve(e: &Eq, v: FreqView, x: f32, y: f32, w: f32, h: f32, range: f32) -> Option<[f32; 2]> {
    e.bands.iter().any(|b| !b.used).then_some(())?;
    let db = daw_dsp::eq_response(e, rate(), &[v.f(x, w)], |_| true)[0];
    let at = h / 2.0 - db.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0);
    ((at - y).abs() <= HIT).then_some([x, at])
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(e) = read::<Eq>(s, owner, slot) else { return };
    let (w, h, range) = (d.w, d.h, s.eq_range);
    let v = super::fx_view::view_at(s, owner, slot);
    if let Some(points) = s.eq_sketch.as_mut() {
        let at = [v.f(d.x.clamp(0.0, w), w), ((h / 2.0 - d.y) / (h / 2.0) * range).clamp(-30.0, 30.0)];
        match d.phase {
            Phase::Down => *points = vec![at],
            Phase::Move => points.push(at),
            Phase::Up => {
                let drawn = std::mem::take(points);
                s.eq_sketch = None;
                if !d.cancelled() {
                    s.eq_sketch_apply(owner, slot, &drawn);
                }
            }
        }
        return;
    }
    match d.phase {
        Phase::Down if tx.mods().alt => {
            let over = hit(&e, v, d.x, d.y, w, h, range);
            let (band, how) = match over {
                Some(i) => (i, Listen::Band),
                None => match e.bands.iter().position(|b| !b.used) {
                    Some(k) => (k, Listen::Sweep),
                    None => return,
                },
            };
            let at = v.f(d.x, w);
            s.eq_grab = Some(EqGrab { band, freq: at, gain: 0.0, q: 0.0, listen: Some(how), pending: false, solo: [e.solo_db; 2], note: false });
            if how == Listen::Band {
                s.eq_band = Some(band);
            }
            listen(s, owner, slot, |b| {
                let Builtin::Eq(e) = b else { return };
                e.bands.iter_mut().for_each(|b| b.solo = false);
                if how == Listen::Sweep {
                    e.bands[band] = EqBand { used: true, q: 4.0, freq: at, ..EqBand::default() };
                }
                e.bands[band].solo = true;
            });
        }
        Phase::Move if s.eq_grab.is_some_and(|g| g.listen == Some(Listen::Sweep)) => {
            let Some(g) = s.eq_grab else { return };
            let at = v.f(d.x, w);
            listen(s, owner, slot, |b| {
                if let Builtin::Eq(e) = b {
                    e.bands[g.band].freq = at;
                }
            });
        }
        Phase::Move if s.eq_grab.is_some_and(|g| g.listen.is_some()) => {
            let Some(g) = s.eq_grab.as_mut() else { return };
            let db = (g.solo[0] - d.dy / (h / 2.0) * range).clamp(-30.0, 30.0);
            g.solo[1] = db;
            listen(s, owner, slot, |b| {
                if let Builtin::Eq(e) = b {
                    e.solo_db = db;
                }
            });
        }
        Phase::Move if s.eq_grab.is_some_and(|g| g.pending) => {
            let Some(g) = s.eq_grab.as_mut() else { return };
            g.pending = false;
            let g = *g;
            s.eq_band = Some(g.band);
            change::<Eq>(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[g.band] = EqBand { q: g.q, ..EqBand::at(g.freq, 0.0) });
            drag(s, d, tx, owner, slot);
        }
        Phase::Up if listening(s) => {
            let grab = s.eq_grab.take();
            unlisten(s);
            if let Some(g) = grab.filter(|g| (g.solo[1] - g.solo[0]).abs() > 0.05 && !d.cancelled()) {
                change::<Eq>(s, owner, slot, "Solo level", Gesture::Step, |e| e.solo_db = g.solo[1]);
            }
        }
        Phase::Move if s.fx_view.eq_rect.is_some() => {
            if let Some(r) = s.fx_view.eq_rect.as_mut() {
                (r[2], r[3]) = (d.x.clamp(0.0, w), d.y.clamp(0.0, h));
            }
        }
        Phase::Up if s.fx_view.eq_rect.is_some() => {
            let Some(r) = s.fx_view.eq_rect.take() else { return };
            let mask = if d.cancelled() { 0 } else { eq_pick::in_rect(&e, v, [w, h], range, r) };
            s.eq_band = eq_pick::bands(mask).next();
            s.fx_view.eq_picked = mask & !s.eq_band.map_or(0, bit);
        }
        Phase::Down if s.eq_piano && d.y > h - PIANO_H => {
            s.eq_grab = None;
            let near = e.bands.iter().enumerate().filter(|(_, b)| b.used).map(|(i, b)| (i, (v.x(b.freq, w) - d.x).abs())).filter(|(_, dx)| *dx < HIT).min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = near else { return };
            let b = e.bands[i];
            s.eq_band = Some(i);
            s.fx_view.eq_picked = 0;
            s.eq_grab = Some(EqGrab { band: i, freq: b.freq, gain: b.gain_db, q: b.q, listen: None, pending: false, solo: [0.0; 2], note: true });
            change::<Eq>(s, owner, slot, "Move band", Gesture::Begin, |e| e.bands[i].freq = note_freq(b.freq));
        }
        Phase::Move if s.eq_grab.is_some_and(|g| g.note) => {
            let Some(g) = s.eq_grab else { return };
            let f = note_freq(v.f(d.x.clamp(0.0, w), w));
            change::<Eq>(s, owner, slot, "Move band", Gesture::Update, |e| e.bands[g.band].freq = f);
        }
        Phase::Down if second(tx.mods()) => {
            s.eq_grab = None;
            if let Some(i) = hit(&e, v, d.x, d.y, w, h, range) {
                toggle_pick(s, &e, i);
            }
        }
        Phase::Down => {
            s.eq_grab = None;
            s.fx_view.eq_from = None;
            match (hit(&e, v, d.x, d.y, w, h, range), crate::kit::double(d.clicks)) {
                (Some(i), true) => act(s, owner, slot, i, "toggle"),
                (Some(i), _) => {
                    let b = e.bands[i];
                    let all = eq_pick::picked(&e, s.eq_band, s.fx_view.eq_picked);
                    let together = all & bit(i) != 0 && all.count_ones() > 1;
                    s.fx_view.eq_picked = if together { all & !bit(i) } else { 0 };
                    s.fx_view.eq_from = together.then_some(e);
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: b.freq, gain: b.gain_db, q: b.q, listen: None, pending: false, solo: [0.0; 2], note: false });
                    change::<Eq>(s, owner, slot, if together { "Move bands" } else { "Move band" }, Gesture::Begin, |_| {});
                }
                (None, true) => {
                    let gain = (h / 2.0 - d.y) / (h / 2.0) * range;
                    let band = EqBand::at(v.f(d.x, w), gain);
                    let Some(i) = e.bands.iter().position(|b| !b.used) else { return };
                    s.eq_band = Some(i);
                    s.fx_view.eq_picked = 0;
                    s.eq_grab = Some(EqGrab { band: i, freq: band.freq, gain: band.gain_db, q: band.q, listen: None, pending: false, solo: [0.0; 2], note: false });
                    change::<Eq>(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[i] = band);
                }
                (None, false) => {
                    s.eq_band = None;
                    s.fx_view.eq_picked = 0;
                    if let Some((k, _)) = peak_at(&s.grab_peaks, v, d.x, d.y, w, h) {
                        let [freq, _, q] = s.grab_peaks[k];
                        let band = e.bands.iter().position(|b| !b.used).unwrap_or_default();
                        s.eq_grab = Some(EqGrab { band, freq, gain: 0.0, q, listen: None, pending: true, solo: [0.0; 2], note: false });
                    } else if on_curve(&e, v, d.x, d.y, w, h, range).is_some() {
                        let (freq, band) = (v.f(d.x, w), e.bands.iter().position(|b| !b.used).unwrap_or_default());
                        s.eq_grab = Some(EqGrab { band, freq, gain: 0.0, q: EqBand::at(freq, 0.0).q, listen: None, pending: true, solo: [0.0; 2], note: false });
                    } else {
                        s.fx_view.eq_rect = Some([d.x, d.y, d.x, d.y]);
                    }
                }
            }
        }
        Phase::Move => {
            let Some(g) = s.eq_grab else { return };
            let fine = if tx.mods().shift { 0.15 } else { 1.0 };
            let (dx, dy) = (d.dx * fine, d.dy * fine);
            let gain_shape = e.bands[g.band].shape.has_gain();
            let group = s.fx_view.eq_from.map(|from| (from, s.fx_view.eq_picked | bit(g.band)));
            let label = if group.is_some() { "Move bands" } else { "Move band" };
            change::<Eq>(s, owner, slot, label, Gesture::Update, |e| {
                let gain = (g.gain - dy / (h / 2.0) * range).clamp(-30.0, 30.0);
                let q = (-dy * 0.02).exp();
                if let Some((from, mask)) = group {
                    return eq_pick::move_group(e, &from, mask, g.band, dx, gain, q, v, w);
                }
                let b = &mut e.bands[g.band];
                b.freq = v.shift(g.freq, dx, w);
                if gain_shape {
                    b.gain_db = gain;
                } else {
                    b.q = (g.q * q).clamp(0.025, 40.0);
                }
            });
        }
        Phase::Up => {
            let label = if s.fx_view.eq_from.take().is_some() { "Move bands" } else { "Move band" };
            if s.fx_view.hover_grab {
                s.fx_view.grabbed();
            }
            if s.eq_grab.take().is_some_and(|g| !g.pending) {
                change::<Eq>(s, owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

/// Add band `i` to the bands picked together, or take it out.
fn toggle_pick(s: &mut State, e: &Eq, i: usize) {
    let all = eq_pick::picked(e, s.eq_band, s.fx_view.eq_picked) ^ bit(i);
    s.eq_band = if all & bit(i) != 0 { Some(i) } else { eq_pick::bands(all).next() };
    s.fx_view.eq_picked = all & !s.eq_band.map_or(0, bit);
}

/// The bands an action on band `i` works on: every band picked when it's one of them, else
/// it alone.
fn group_of(s: &State, e: &Eq, i: usize) -> u32 {
    let all = eq_pick::picked(e, s.eq_band, s.fx_view.eq_picked);
    if all & bit(i) != 0 { all } else { bit(i) }
}

fn wheel(s: &mut State, e: WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(eq) = read::<Eq>(s, owner, slot) else { return false };
    let [w, h] = s.fx_lives.size.get();
    let v = super::fx_view::view_at(s, owner, slot);
    let Some(i) = hit(&eq, v, e.x, e.y, w, h, s.eq_range).or(s.eq_band.filter(|&i| eq.bands[i].used)) else { return false };
    let group = group_of(s, &eq, i);
    s.eq_band = Some(i);
    s.fx_view.eq_picked = group & !bit(i);
    let fine = if e.mods.shift { 0.2 } else { 1.0 };
    if second(e.mods) && eq.bands[i].shape.has_gain() {
        change::<Eq>(s, owner, slot, "Band gain", Gesture::Step, |eq| eq.bands[i].gain_db = (eq.bands[i].gain_db + e.dy * 0.05 * fine).clamp(-30.0, 30.0));
    } else if e.mods.alt && eq.bands[i].is_dynamic() {
        change::<Eq>(s, owner, slot, "Band range", Gesture::Step, |eq| eq.bands[i].range_db = (eq.bands[i].range_db + e.dy * 0.05 * fine).clamp(-24.0, 24.0));
    } else {
        let factor = (e.dy * 0.01 * fine).exp();
        change::<Eq>(s, owner, slot, "Band Q", Gesture::Step, |eq| {
            for k in eq_pick::bands(group) {
                eq.bands[k].q = (eq.bands[k].q * factor).clamp(0.025, 40.0);
            }
        });
    }
    true
}

fn band_menu_at(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(e) = read::<Eq>(s, owner, slot) else { return };
    let b = e.bands[i];
    let shapes = FilterShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(b.shape == *sh)));
    let slopes = b.shape.slopes().iter().fold(PopupMenu::new(), |m, sl| m.item(PopupItem::new(format!("slope:{sl}"), slope_name(*sl)).checked(b.slope == *sl)));
    let splits = PopupMenu::new().item(PopupItem::new("split-lr", "Left and right")).item(PopupItem::new("split-ms", "Mid and side"));
    let menu = shapes
        .separator()
        .submenu_enabled("Split into", splits, e.bands.iter().any(|b| !b.used))
        .submenu_enabled("Slope", slopes, b.shape.has_slope())
        .item(PopupItem::new("dynamic", "Make dynamic").checked(b.dynamic))
        .item(PopupItem::new("spectral", "Make spectral").checked(b.spectral).enabled(b.dynamic))
        .item(PopupItem::new("audition", "Audition").checked(b.audition).enabled(b.dynamic))
        .separator()
        .item(PopupItem::new("copy", "Copy"))
        .item(PopupItem::new("paste", "Paste").enabled(s.eq_clipboard.is_some()));
    tx.popup_menu(crate::keys::hint(&s.settings, band_menu(menu, b)), at, move |s: &mut State, picked, _| {
        let Some(id) = picked else { return };
        act(s, owner, slot, i, id);
    });
}

fn act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    if id == "delete"
        && let Some(e) = read::<Eq>(s, owner, slot)
        && group_of(s, &e, i).count_ones() > 1
    {
        let group = group_of(s, &e, i);
        change::<Eq>(s, owner, slot, "Delete bands", Gesture::Step, |e| eq_pick::delete(e, group));
        s.eq_band = None;
        s.fx_view.eq_picked = 0;
        return;
    }
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let n: usize = n.parse().unwrap_or(0);
    let label = match what {
        "shape" => "Band shape",
        "slope" => "Band slope",
        "dynamic" => "Dynamic band",
        "spectral" => "Spectral band",
        "key" => "Band key",
        "audition" => "Audition band",
        "auto-timing" => "Automatic timing",
        "paste" => "Paste band",
        "copy" => {
            s.eq_clipboard = read::<Eq>(s, owner, slot).map(|e| e.bands[i]);
            return;
        }
        _ => band_act_label(id).unwrap_or("Band"),
    };
    let clip = s.eq_clipboard;
    change::<Eq>(s, owner, slot, label, Gesture::Step, |e| match what {
        "shape" => set_shape(&mut e.bands[i], FilterShape::ALL[n.min(FilterShape::ALL.len() - 1)]),
        "slope" => {
            e.bands[i].slope = n as u8;
            e.bands[i].slope_frac = 0.0;
        }
        "dynamic" => e.bands[i].dynamic = !e.bands[i].dynamic,
        "spectral" => {
            let b = &mut e.bands[i];
            b.spectral = !b.spectral;
            if b.spectral && b.tilt == 0.0 {
                b.tilt = SPECTRAL_TILT;
            }
        }
        "audition" => {
            let on = !e.bands[i].audition;
            e.bands.iter_mut().for_each(|b| b.audition = false);
            e.bands[i].audition = on;
        }
        "auto-timing" => e.bands[i].auto_timing = !e.bands[i].auto_timing,
        "paste" => {
            if let Some(c) = clip {
                e.bands[i] = EqBand { used: true, solo: false, audition: false, ..c };
            }
        }
        "key" => e.bands[i].keyed = !e.bands[i].keyed,
        "gain-q" => e.bands[i].gain_q = !e.bands[i].gain_q,
        "split-lr" => drop(e.split(i, SplitInto::LeftRight)),
        "split-ms" => drop(e.split(i, SplitInto::MidSide)),
        "auto-threshold" => e.bands[i].auto_threshold = !e.bands[i].auto_threshold,
        "free" => {
            let b = &mut e.bands[i];
            b.free = !b.free;
            if b.free {
                (b.trigger_freq, b.trigger_q) = (b.freq, b.q.max(0.3));
            }
        }
        _ => band_act(&mut e.bands, i, id),
    });
    if id == "delete" {
        s.eq_band = None;
    }
}

/// The spectral tilt a band starts with when it turns spectral, in dB per octave, so the
/// highs don't come down more than the lows just for carrying less energy.
const SPECTRAL_TILT: f32 = 3.0;

fn set_shape(b: &mut EqBand, shape: FilterShape) {
    if shape.natural_q() != b.shape.natural_q() {
        b.q = shape.natural_q();
    }
    let brickwall = b.slope == BRICKWALL && matches!(shape, FilterShape::LowCut | FilterShape::HighCut);
    b.shape = shape;
    if b.shape.has_slope() && !brickwall {
        b.set_slope(if b.slope == BRICKWALL { b.shape.max_slope() } else { b.slope as f32 + b.slope_frac });
    }
}

/// A dial for a band's slope in fractions of a dB per octave.
fn fine_slope(owner: Option<TrackId>, slot: usize, i: usize, b: &EqBand, color: rune_ui::Color) -> El {
    let p = Param { name: "Slope", min: b.shape.min_slope(), max: b.shape.max_slope(), default: 12.0f32.clamp(b.shape.min_slope(), b.shape.max_slope()), unit: Unit::Plain, log: false };
    let value = if b.slope == BRICKWALL { p.max } else { b.slope_db() };
    fx_kit::mod_dial(format!("eq-slope-fine-{i}"), p, value, "Slope", color, None, move |s: &mut State, v, g| {
        change::<Eq>(s, owner, slot, "Band slope", g, |e| e.bands[i].set_slope((v * 2.0).round() / 2.0))
    })
}

fn curves(e: &Eq, picked: u32, v: FreqView, w: f32, h: f32, range: f32) -> Shape {
    let freqs: Vec<f32> = (0..=POINTS).map(|i| v.f(i as f32 / POINTS as f32 * w, w)).collect();
    let xs: Vec<f32> = (0..=POINTS).map(|i| i as f32 / POINTS as f32 * w).collect();
    let y = |db: f32| h / 2.0 - db.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0);
    let points = |gains: &[f32]| -> Vec<[f32; 2]> { xs.iter().zip(gains).map(|(&x, &g)| [x, y(g)]).collect() };
    let mut sh = Shape::new();
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.active()) {
        let gains = daw_dsp::band_response(b, e.phase, rate(), &freqs);
        let c = band_color(i);
        sh = fx_kit::fill_to(sh, &points(&gains), h / 2.0, c.alpha(if picked & bit(i) != 0 { 0.22 } else { 0.09 }));
    }
    let total = daw_dsp::eq_response(e, rate(), &freqs, |_| true);
    sh = sh.stroke(points(&total), 2.0, TEXT().alpha(0.92));
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used && b.is_dynamic()) {
        let x = v.x(b.freq, w);
        let (from, to) = (node_y(b, h, range), node_y(&EqBand { gain_db: b.gain_db + b.range_db, ..*b }, h, range));
        sh = sh.rect([x - 1.0, from.min(to), 2.0, (to - from).abs()], band_color(i).alpha(0.5));
        sh = ring(sh, [x, to], 5.0, 1.5, band_color(i).alpha(0.8));
    }
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used) {
        let c = if b.on { band_color(i) } else { GHOST() };
        let at = [v.x(b.freq, w), node_y(b, h, range)];
        sh = circle(sh, at, 8.0, c.alpha(if b.on { 0.95 } else { 0.6 }));
        if picked & bit(i) != 0 {
            sh = ring(sh, at, 11.5, 2.0, TEXT());
        }
    }
    sh
}

/// What the curves were last drawn from: the EQ, the bands picked, the display's size and range
/// and the frequencies it shows.
type CurvesFrom = (Eq, u32, [u32; 6]);

thread_local! {
    static CURVES_SEEN: std::cell::RefCell<(Option<CurvesFrom>, u64)> = const { std::cell::RefCell::new((None, 0)) };
}

/// The curves, drawn again only when what they show changes. An EQ compares but doesn't hash,
/// so its version counts the changes seen.
fn curves_memo(e: &Eq, picked: u32, v: FreqView, w: f32, h: f32, range: f32) -> El {
    let inputs = (*e, picked, [w.to_bits(), h.to_bits(), range.to_bits(), v.lo.to_bits(), v.hi.to_bits(), rate().to_bits()]);
    let version = CURVES_SEEN.with_borrow_mut(|(seen, version)| {
        if seen.as_ref() != Some(&inputs) {
            *seen = Some(inputs);
            *version += 1;
        }
        *version
    });
    memo("eq-curves", version, || canvas(curves(e, picked, v, w, h, range).view_box(w, h)).absolute(0.0, 0.0).size(w, h))
}

fn node_labels(e: &Eq, v: FreqView, w: f32, h: f32, range: f32) -> Vec<El> {
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used)
        .map(|(i, b)| {
            let label = match b.placement {
                Placement::Stereo => format!("{}", i + 1),
                p => format!("{}{}", i + 1, &p.name()[..1]),
            };
            let x = v.x(b.freq, w) - if label.len() > 1 { 6.0 } else { 3.0 };
            text(label).font(SCALE).color(INK()).absolute(x, node_y(b, h, range) - 5.5)
        })
        .collect()
}

/// Pick a track to shape this one like: its sound and this track's before the EQ are compared
/// and bands added to make up the difference.
fn match_button(id: TrackId, slot: usize, busy: bool) -> El {
    use crate::eq_match::{DETAIL, MatchReference};
    fx_kit::action("eq-match", if busy { "Matching…" } else { "Match…" }, "Match another track's sound or an audio file's", 96.0).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        if busy {
            return;
        }
        let bands = s.eq_match_bands;
        let detail = DETAIL.iter().fold(PopupMenu::new(), |m, &n| m.item(PopupItem::new(format!("detail:{n}"), format!("{n} bands")).checked(bands == n)));
        let menu = s.project.tracks.iter().filter(|t| t.id != id && !t.items.is_empty()).fold(PopupMenu::new(), |m, t| m.item(PopupItem::new(format!("track:{}", t.id.0), t.name.clone())));
        let menu = menu.separator().item(PopupItem::new("file", "Audio file…")).submenu("Detail", detail);
        tx.popup_menu(crate::keys::hint(&s.settings, menu), "eq-match", move |s: &mut State, picked, tx| {
            let Some((what, n)) = picked.map(|p| p.split_once(':').unwrap_or((p, ""))) else { return };
            let reference = match what {
                "detail" => {
                    s.eq_match_bands = n.parse().unwrap_or(crate::eq_match::MOST);
                    return;
                }
                "file" => {
                    let options = s.audio_file_options("Match an audio file");
                    tx.open_file(options, move |s: &mut State, r, _| {
                        if let Some(path) = s.chosen(r)
                            && let Err(e) = s.eq_match(id, slot, MatchReference::File(path), Some(s.eq_match_bands))
                        {
                            s.notice = Some(e);
                        }
                    });
                    return;
                }
                _ => match n.parse() {
                    Ok(t) => MatchReference::Track(TrackId(t)),
                    Err(_) => return,
                },
            };
            if let Err(e) = s.eq_match(id, slot, reference, Some(s.eq_match_bands)) {
                s.notice = Some(e);
            }
        });
    })
}

/// A dot on each dynamic band that moves with its gain change as it happens.
fn live_dots(s: &State, e: &Eq, v: FreqView, w: f32, h: f32, range: f32) -> Vec<El> {
    let size = CHANGE_DB / range * (h / 2.0);
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used && b.on && b.is_dynamic())
        .map(|(i, b)| {
            let (axis, level, base) = if b.range_db < 0.0 { (Axis::Down, &s.fx_lives.down[i], node_y(b, h, range) + size) } else { (Axis::Vertical, &s.fx_lives.up[i], node_y(b, h, range) - size) };
            el().absolute(v.x(b.freq, w) - 4.0, base - 4.0).size(8.0, 8.0).radius(4.0).fill(TEXT()).border(1.5, band_color(i)).live_offset(&level.bind(axis, size))
        })
        .collect()
}

/// The bar under the display: phase, filter length, character, auto gain, the display's range,
/// matching, and the sidechain key when a band listens to it.
fn eq_bar(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let scale = fx_kit::range_picker("eq-range", &RANGES, s.eq_range, |s: &mut State, r| s.eq_range = r);
    let auto = toggle("eq-auto-gain", "Auto gain", e.auto_gain, TEAL(), "Make up for the bands' overall lift or cut", move |s: &mut State| {
        change::<Eq>(s, owner, slot, "Auto gain", Gesture::Step, |e| e.auto_gain = !e.auto_gain)
    });
    let character = picker("eq-character", &Character::ALL, Character::name, e.character, None, move |s: &mut State, v| change::<Eq>(s, owner, slot, "Character", Gesture::Step, |e| e.character = v));
    let phase = phase_pickers(
        "eq",
        &EqPhase::ALL,
        EqPhase::name,
        e.phase,
        (e.phase == EqPhase::Linear).then_some(e.resolution),
        move |s: &mut State, v| change::<Eq>(s, owner, slot, "Phase mode", Gesture::Step, |e| e.phase = v),
        move |s: &mut State, v| change::<Eq>(s, owner, slot, "Resolution", Gesture::Step, |e| e.resolution = v),
    );
    let invert = toggle("eq-invert", "Invert", e.invert, TEAL(), "Turn the output's polarity over", move |s: &mut State| change::<Eq>(s, owner, slot, "Invert", Gesture::Step, |e| e.invert = !e.invert));
    let pan_mode = picker("eq-pan-mode", &PanMode::ALL, PanMode::name, e.pan_mode, None, move |s: &mut State, v| change::<Eq>(s, owner, slot, "Pan mode", Gesture::Step, |e| e.pan_mode = v));
    let sketch = toggle("eq-sketch", "Sketch", s.eq_sketch.is_some(), AMBER(), "Draw a curve across the display and get bands that follow it", |s: &mut State| {
        s.eq_sketch = if s.eq_sketch.is_some() { None } else { Some(Vec::new()) };
    });
    let matching = s.matching.as_ref().is_some_and(|m| Some(m.track) == owner);
    let key = owner.filter(|_| e.keyed()).map(|id| fx_kit::key_inline(s, id, slot));
    let analyser = fx_kit::analyser_menu(s, e.keyed());
    let compare = super::eq_compare::naming(s).unwrap_or_else(|| super::eq_compare::menu_button(s));
    let piano = toggle("eq-piano", "Piano", s.eq_piano, TEAL(), "A piano along the bottom: press a band's dot to tune it to the nearest note, or drag it from note to note", |s: &mut State| s.eq_piano = !s.eq_piano);
    bar(phase.into_iter().chain([character, auto, invert, pan_mode, scale, sketch, analyser, compare, piano]).chain(owner.map(|id| match_button(id, slot, matching))), key)
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let b = Builtin::Eq(*e);
    let output = knob_group("Gain", owner, slot, &b, [INPUT, GAIN_SCALE, PAN, OUTPUT]);
    let Some(i) = s.eq_band.filter(|&i| e.bands[i].used) else {
        return controls([fx_kit::no_band(HINT), output]);
    };
    let band = e.bands[i];
    let c = band_color(i);
    let shape = picker("eq-shape", &FilterShape::ALL, FilterShape::name, band.shape, Some(c), move |s: &mut State, v| {
        let k = FilterShape::ALL.iter().position(|x| *x == v).unwrap_or(0);
        act(s, owner, slot, i, &format!("shape:{k}"));
    });
    let slope = band.shape.has_slope().then(|| picker("eq-slope", band.shape.slopes(), slope_name, band.slope, None, move |s: &mut State, v| act(s, owner, slot, i, &format!("slope:{v}"))));
    let head = band_head("eq", i, band, move |s: &mut State, id: &str| act(s, owner, slot, i, id), std::iter::once(shape).chain(slope), []);
    let gain: Vec<usize> = [(0, true), (1, band.shape.has_gain()), (2, band.shape.has_q())].into_iter().filter(|(_, on)| *on).map(|(k, _)| 3 * i + k).collect();
    let mut toggles = vec![toggle("eq-dynamic", "Dynamic", band.dynamic, c, "Move the band's gain with the level it hears (D)", move |s: &mut State| act(s, owner, slot, i, "dynamic"))];
    let gain_q = (band.shape == FilterShape::Bell).then(|| switches(vec![toggle("eq-gain-q", "Gain Q", band.gain_q, c, "Narrow the bell as its gain grows and widen it as it shrinks, as an analogue desk does", move |s: &mut State| act(s, owner, slot, i, "gain-q"))]));
    let fine = band.shape.has_slope().then(|| fine_slope(owner, slot, i, &band, c));
    let solo_level = band.solo.then(|| {
        let p = Param { name: "Solo level", min: -30.0, max: 30.0, default: 0.0, unit: Unit::Db, log: false };
        fx_kit::mod_dial("eq-solo-level".into(), p, e.solo_db, "Solo", c, None, move |s: &mut State, v, g| change::<Eq>(s, owner, slot, "Solo level", g, |e| e.solo_db = v))
    });
    let mut more = Vec::new();
    if band.dynamic {
        toggles.push(toggle("eq-spectral", "Spectral", band.spectral, c, "Move each frequency in the band on its own, so only the loud ones come down", move |s: &mut State| act(s, owner, slot, i, "spectral")));
        if owner.is_some() {
            toggles.push(toggle("eq-key", "Key", band.keyed, CYAN(), "Listen to the sidechain key", move |s: &mut State| act(s, owner, slot, i, "key")));
        }
        more.push(toggle("eq-auto-threshold", "Auto", band.auto_threshold, c, "Follow the band's own long term level, the threshold setting how far above it to start", move |s: &mut State| act(s, owner, slot, i, "auto-threshold")));
        more.push(toggle("eq-auto-timing", "Auto timing", band.auto_timing, c, "Set the attack and release from the band's frequency: slower for lows, faster for highs", move |s: &mut State| act(s, owner, slot, i, "auto-timing")));
        if !band.spectral {
            more.push(toggle("eq-free", "Free", band.free, CYAN(), "Listen through a band pass of its own instead of the band", move |s: &mut State| act(s, owner, slot, i, "free")));
        }
        more.push(toggle("eq-audition", "Audition", band.audition, AMBER(), "Hear what the band's detector hears", move |s: &mut State| act(s, owner, slot, i, "audition")));
    }
    let mut dynamic = vec![switches(toggles)];
    if !more.is_empty() {
        dynamic.push(switches(more));
    }
    if band.dynamic {
        let mut dials = if band.auto_timing { vec![0, 1] } else { vec![0, 1, 2, 3] };
        if band.free && !band.spectral {
            dials.extend([4, 5]);
        }
        if band.spectral {
            dials.extend([6, 7]);
        }
        dynamic.extend(fx_kit::knobs_in(owner, slot, &b, dials.into_iter().map(|k| DYNAMIC + EQ_DYN_PARAMS * i + k), c));
    }
    controls([head, group("Shape", gain_q.into_iter().chain(fx_kit::knobs_in(owner, slot, &b, gain, c)).chain(fine).chain(solo_level)), group("Dynamics", dynamic), output])
}

const HINT: &str = "Double-click to add a band, or drag the curve · drag to move, Shift for fine · Ctrl-click or drag a box to pick several and move them together · scroll for Q, Ctrl for gain, Alt for range · hold Alt to listen to a band, or anywhere to sweep · right-click for shape · drag the frequency scale to zoom · Tab picks a band, arrows move it, Delete removes it";

/// Keys while the display has focus: Tab and Shift+Tab pick a band, Escape lets it go, the
/// arrows move it (Shift for fine), Delete removes it, S solos it, E turns it on or off and D
/// makes it dynamic.
fn key(s: &mut State, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(e) = read::<Eq>(s, owner, slot) else { return false };
    let m = k.mods;
    let used: Vec<usize> = (0..EQ_BANDS).filter(|&i| e.bands[i].used).collect();
    let selected = s.eq_band.filter(|&i| e.bands[i].used);
    match &k.key {
        Key::Tab if !used.is_empty() => {
            let at = selected.and_then(|i| used.iter().position(|&u| u == i));
            let n = used.len();
            s.eq_band = Some(used[at.map_or(0, |a| if m.shift { (a + n - 1) % n } else { (a + 1) % n })]);
            s.fx_view.eq_picked = 0;
            return true;
        }
        Key::Escape if selected.is_some() => {
            s.eq_band = None;
            s.fx_view.eq_picked = 0;
            return true;
        }
        _ => {}
    }
    let Some(i) = selected else { return false };
    let fine = m.shift;
    let has_gain = e.bands[i].shape.has_gain();
    match &k.key {
        Key::Delete | Key::Backspace => act(s, owner, slot, i, "delete"),
        Key::Left | Key::Right => {
            let steps = if k.key == Key::Left { -1.0 } else { 1.0 };
            change::<Eq>(s, owner, slot, "Band frequency", Gesture::Step, |e| e.bands[i].freq = fx_kit::nudge_freq(e.bands[i].freq, steps, fine));
        }
        Key::Up | Key::Down => {
            let up = k.key == Key::Up;
            change::<Eq>(s, owner, slot, if has_gain { "Band gain" } else { "Band Q" }, Gesture::Step, |e| {
                let b = &mut e.bands[i];
                if has_gain {
                    b.gain_db = (b.gain_db + if up { 1.0 } else { -1.0 } * if fine { 0.1 } else { 0.5 }).clamp(-30.0, 30.0);
                } else {
                    b.q = (b.q * if up { 1.1f32 } else { 1.0 / 1.1 }).clamp(0.025, 40.0);
                }
            });
        }
        Key::Text(t) if !m.cmd && !m.ctrl && !m.alt => match t.to_lowercase().as_str() {
            "s" => act(s, owner, slot, i, "solo"),
            "e" => act(s, owner, slot, i, "toggle"),
            "d" => act(s, owner, slot, i, "dynamic"),
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The height of the piano along the bottom of the display.
const PIANO_H: f32 = 16.0;

/// The equal tempered note nearest `f`, tuned to A4 at 440 Hz.
fn note_freq(f: f32) -> f32 {
    440.0 * 2f32.powf((12.0 * (f.max(1.0) / 440.0).log2()).round() / 12.0)
}

/// A piano's 88 keys along the bottom of the display, from A0 to C8, with a dot for each band
/// to quantise it to the nearest note or drag it from note to note.
fn piano(e: &Eq, v: FreqView, w: f32, h: f32) -> El {
    let top = h - PIANO_H;
    let mut sh = Shape::new().rect([0.0, top, w, PIANO_H], WELL().alpha(0.85));
    for m in 21..=108 {
        let f = 440.0 * 2f32.powf((m as f32 - 69.0) / 12.0);
        let (x0, x1) = (v.x(f * 2f32.powf(-1.0 / 24.0), w), v.x(f * 2f32.powf(1.0 / 24.0), w));
        let black = matches!(m % 12, 1 | 3 | 6 | 8 | 10);
        sh = sh.rect([x0 + 0.5, top + 1.0, (x1 - x0 - 1.0).max(0.5), PIANO_H - 2.0], if black { fg(0.03) } else { fg(0.16) });
    }
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used) {
        sh = circle(sh, [v.x(b.freq, w), top + PIANO_H / 2.0], 4.0, band_color(i));
    }
    canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h)
}

/// The spectrum's clearest peaks while it is frozen, for grabbing: each one's frequency, height
/// from 0 to 1 and a Q as wide as it is, loudest first.
pub(crate) fn peaks(spectrum: &[f32]) -> Vec<[f32; 3]> {
    use daw_engine::{WATCH_HIGH, WATCH_LOW};
    let n = spectrum.len();
    let octaves_per_band = (WATCH_HIGH / WATCH_LOW).log2() / n.max(1) as f32;
    let freq = |i: usize| WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf((i as f32 + 0.5) / n as f32);
    let mut found: Vec<[f32; 3]> = (3..n.saturating_sub(3))
        .filter(|&i| (20.0..=20_000.0).contains(&freq(i)) && spectrum[i] > 0.15)
        .filter(|&i| spectrum[i - 3..=i + 3].iter().all(|v| *v <= spectrum[i]))
        .filter_map(|i| {
            let v = spectrum[i];
            let floor = |side: &mut dyn Iterator<Item = usize>| side.map(|j| spectrum[j]).fold(v, f32::min);
            let prominence = v - floor(&mut (i.saturating_sub(10)..i)).max(floor(&mut (i + 1..(i + 11).min(n))));
            (prominence > PEAK_PROMINENCE).then(|| {
                let half = v - PEAK_PROMINENCE / 2.0;
                let lo = (0..i).rev().find(|&j| spectrum[j] < half).unwrap_or(0);
                let hi = (i + 1..n).find(|&j| spectrum[j] < half).unwrap_or(n - 1);
                let width = 2f32.powf(((hi - lo) as f32 * octaves_per_band).max(0.05));
                [freq(i), v, (width.sqrt() / (width - 1.0)).clamp(0.5, 18.0)]
            })
        })
        .collect();
    found.sort_by(|a, b| b[1].total_cmp(&a[1]));
    found.truncate(GRAB_PEAKS);
    found
}

/// How far above its surroundings a peak stands, as a share of the analyser's range, to be
/// grabbed.
const PEAK_PROMINENCE: f32 = 0.05;
const GRAB_PEAKS: usize = 8;

fn peak_tags(s: &State, v: FreqView, w: f32, h: f32) -> Vec<El> {
    s.grab_peaks
        .iter()
        .flat_map(|&[f, level, _]| {
            let (x, y) = (v.x(f, w), h * (1.0 - level));
            let label = if f >= 1000.0 { format!("{:.2}k", f / 1000.0) } else { format!("{f:.0}") };
            [el().absolute(x - 4.0, y - 4.0).size(8.0, 8.0).radius(4.0).border(1.5, TEXT().alpha(0.8)), fx_kit::tag(label, TEXT_2(), x + 6.0, (y - 18.0).max(0.0))]
        })
        .collect()
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let [w, _] = s.fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let range = s.eq_range;
    let v = super::fx_view::view_at(s, owner, slot);
    let selected = s.eq_band.filter(|&i| e.bands[i].used);
    let picked = eq_pick::picked(e, selected, s.fx_view.eq_picked);
    let rect = s.fx_view.eq_rect.map(|[x0, y0, x1, y1]| {
        let (l, t) = (x0.min(x1), y0.min(y1));
        el().absolute(l, t).size((x1 - x0).abs(), (y1 - y0).abs()).radius(3.0).fill(TEXT().alpha(0.06)).border(1.0, TEXT().alpha(0.4))
    });
    let zoom_top = h - fx_kit::ZOOM_H - if s.eq_piano { PIANO_H } else { 0.0 };
    let layers = super::eq_compare::layers(s, v, [w, h])
        .into_iter()
        .chain([
            curves_memo(e, picked, v, w, h, range),
            el().absolute(0.0, 0.0).size(w, h).children(node_labels(e, v, w, h, range)),
            el().absolute(0.0, 0.0).size(w, h).children(live_dots(s, e, v, w, h, range)),
            el().absolute(0.0, 0.0).size(w, h).children(peak_tags(s, v, w, h)),
        ])
        .chain(super::instances::overlays(s, (owner, slot), v, w, h, range))
        .chain(s.eq_piano.then(|| piano(e, v, w, h)))
        .chain(s.eq_sketch.as_ref().filter(|p| p.len() > 1).map(|p| {
            let line: Vec<[f32; 2]> = p.iter().map(|[f, g]| [v.x(*f, w), h / 2.0 - g / range * (h / 2.0)]).collect();
            canvas(Shape::new().stroke(line, 2.0, AMBER()).view_box(w, h)).absolute(0.0, 0.0).size(w, h)
        }))
        .chain(s.eq_ghost.filter(|_| s.eq_grab.is_none() && s.eq_sketch.is_none() && s.hovered("eq").is_some()).map(|at| {
            canvas(ring(Shape::new(), at, 7.0, 1.5, TEXT().alpha(0.7)).view_box(w, h)).absolute(0.0, 0.0).size(w, h)
        }))
        .chain(rect)
        .chain(s.eq_sketch.is_none().then(|| fx_kit::zoom_strip::<State>(owner, slot, [w, zoom_top])))
        .collect::<Vec<_>>();
    let shown = fx_kit::display_in(s, "fx-display", [w, h], v, range, if range > 12.0 { 6.0 } else { 3.0 }, layers)
        .on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: PointerEvent, _: &mut Tx| {
            let v = super::fx_view::view_at(s, owner, slot);
            let Some(i) = read::<Eq>(s, owner, slot).and_then(|e| hit(&e, v, p.x, p.y, p.w, p.h, s.eq_range)) else { return };
            s.eq_band = Some(i);
            super::modulation::connect(s, owner, slot, *d, daw_core::modulation::ModTarget::Param((3 * i + 1) as u16));
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| wheel(s, ev, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(eq) = read::<Eq>(s, owner, slot) else { return };
            let v = super::fx_view::view_at(s, owner, slot);
            if let Some(i) = hit(&eq, v, p.x, p.y, p.w, p.h, s.eq_range) {
                if group_of(s, &eq, i).count_ones() < 2 {
                    s.eq_band = Some(i);
                    s.fx_view.eq_picked = 0;
                }
                band_menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .help(HINT)
        .cursor(if s.eq_grab.is_some() { Cursor::Grabbing } else { s.hovered("eq").unwrap_or(Cursor::Default) });
    let shown = crate::cursor::hover_mut(shown, "eq", move |s, p| {
        s.fx_view.pointer = Some([p.x, p.y]);
        let Some(e) = read::<Eq>(s, owner, slot) else { return Cursor::Default };
        let v = super::fx_view::view_at(s, owner, slot);
        let over = hit(&e, v, p.x, p.y, p.w, p.h, s.eq_range);
        let ghost = (over.is_none() && s.eq_sketch.is_none()).then(|| peak_at(&s.grab_peaks, v, p.x, p.y, p.w, p.h).map(|(_, at)| at).or_else(|| on_curve(&e, v, p.x, p.y, p.w, p.h, s.eq_range))).flatten();
        if s.eq_ghost != ghost {
            s.eq_ghost = ghost;
        }
        if over.is_some() || ghost.is_some() { Cursor::Grab } else { Cursor::Default }
    });
    editor(s, owner, slot, shown, eq_bar(s, owner, slot, e), band_panel(s, owner, slot, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::freq_x;
    use rune_ui::Mods;

    fn press(s: &mut State, owner: Option<TrackId>, key: Key, mods: Mods) -> bool {
        super::key(s, &KeyEvent { key, mods }, owner, 0)
    }

    fn setup() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "EQ");
        change::<Eq>(&mut s, id, 0, "Bands", Gesture::Step, |e| {
            e.add(EqBand::at(100.0, 3.0));
            e.add(EqBand::at(1000.0, -2.0));
        });
        (s, id)
    }

    #[test]
    fn double_clicking_a_band_again_toggles_it_again() {
        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let range = s.eq_range;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let band = EqBand::at(100.0, 3.0);
        let (x, y) = (r[0] + freq_x(band.freq, r[2]), r[1] + node_y(&band, r[3], range));
        let mut t = 0.0;
        let mut toggles = |rt: &mut rune_ui::Runtime<State>, presses: usize| {
            let mut was = None;
            rt.update(|s, _| was = read::<Eq>(s, id, 0).map(|e| e.bands[0].on));
            for _ in 0..presses {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            t += 1.0;
            rt.frame(t);
            let mut now = None;
            rt.update(|s, _| now = read::<Eq>(s, id, 0).map(|e| e.bands[0].on));
            was.unwrap() != now.unwrap()
        };
        assert!(toggles(&mut rt, 2), "a double-click toggles the band");
        assert!(!toggles(&mut rt, 4), "a second double-click straight after toggles it back");
        assert!(toggles(&mut rt, 2), "and later ones keep toggling");
    }

    #[test]
    fn dragging_the_curve_pulls_a_band_out_of_it() {
        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let range = s.eq_range;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let used = |rt: &mut rune_ui::Runtime<State>| {
            let mut n = 0;
            rt.update(|s, _| n = read::<Eq>(s, id, 0).map_or(0, |e| e.bands.iter().filter(|b| b.used).count()));
            n
        };
        let x = freq_x(5000.0, r[2]);
        let mut curve = 0.0;
        rt.update(|s, _| curve = read::<Eq>(s, id, 0).map_or(0.0, |e| daw_dsp::eq_response(&e, RATE, &[5000.0], |_| true)[0]));
        let y = r[3] / 2.0 - curve / range * (r[3] / 2.0);
        let (x, y) = (r[0] + x, r[1] + y + 4.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0);
        assert_eq!(used(&mut rt), 2, "a click on the curve adds nothing");
        rt.frame(2.0);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 40.0);
        rt.pointer_up(x, y - 40.0);
        rt.frame(3.0);
        assert_eq!(used(&mut rt), 3, "a drag from it adds a band");
        let mut added = None;
        rt.update(|s, _| added = read::<Eq>(s, id, 0).map(|e| e.bands[2]));
        let b = added.unwrap();
        assert!((b.freq - 5000.0).abs() < 100.0 && b.gain_db > 1.0, "{b:?}");
        rt.pointer_down(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.9);
        rt.pointer_move(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.8);
        rt.pointer_up(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.8);
        rt.frame(4.0);
        assert_eq!(used(&mut rt), 3, "a drag away from the curve adds nothing");
    }

    #[test]
    fn keys_pick_move_solo_and_delete_bands() {
        let (mut s, id) = setup();
        let none = Mods::default();
        assert!(!press(&mut s, id, Key::Left, none), "nothing selected, nothing moves");
        assert!(press(&mut s, id, Key::Tab, none));
        let first = s.eq_band.unwrap();
        assert!(press(&mut s, id, Key::Tab, none));
        assert_ne!(s.eq_band, Some(first));
        assert!(press(&mut s, id, Key::Tab, Mods { shift: true, ..none }));
        assert_eq!(s.eq_band, Some(first));
        let before = read::<Eq>(&s, id, 0).unwrap().bands[first];
        press(&mut s, id, Key::Right, none);
        press(&mut s, id, Key::Up, none);
        press(&mut s, id, Key::Text("s".into()), none);
        let after = read::<Eq>(&s, id, 0).unwrap().bands[first];
        assert!((after.freq / before.freq - 2f32.powf(1.0 / 12.0)).abs() < 1e-3);
        assert!((after.gain_db - before.gain_db - 0.5).abs() < 1e-4);
        assert!(after.solo);
        press(&mut s, id, Key::Delete, none);
        assert!(!read::<Eq>(&s, id, 0).unwrap().bands[first].used);
        assert_eq!(s.eq_band, None);
    }

    #[test]
    fn a_frozen_spectrum_peak_is_grabbed_into_a_band() {
        let n = daw_engine::WATCH_BANDS;
        let at = |f: f32| ((f / daw_engine::WATCH_LOW).log2() / (daw_engine::WATCH_HIGH / daw_engine::WATCH_LOW).log2() * n as f32) as usize;
        let mut spectrum = vec![0.3f32; n];
        for (k, v) in [(-2, 0.4), (-1, 0.5), (0, 0.6), (1, 0.5), (2, 0.4)] {
            spectrum[(at(2000.0) as i32 + k) as usize] = v;
        }
        let found = peaks(&spectrum);
        assert_eq!(found.len(), 1, "{found:?}");
        let [f, v, q] = found[0];
        assert!((f / 2000.0 - 1.0).abs() < 0.05 && v == 0.6 && q > 1.0, "{found:?}");

        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        s.grab_peaks = found;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let (x, y) = (r[0] + freq_x(f, r[2]), r[1] + r[3] * (1.0 - v));
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 40.0);
        rt.pointer_up(x, y + 40.0);
        rt.frame(1.0);
        let mut added = None;
        rt.update(|s, _| added = read::<Eq>(s, id, 0).map(|e| e.bands[2]));
        let b = added.unwrap();
        assert!(b.used && (b.freq / f - 1.0).abs() < 0.02 && b.gain_db < -1.0 && (b.q - q).abs() < 1e-3, "dragging a peak down cuts it: {b:?}");
    }

    #[test]
    fn bands_copy_paste_and_keep_a_slope_their_shape_can_take() {
        let (mut s, id) = setup();
        act(&mut s, id, 0, 1, "copy");
        act(&mut s, id, 0, 0, "paste");
        let e = read::<Eq>(&s, id, 0).unwrap();
        assert_eq!(e.bands[0].freq, e.bands[1].freq, "pasted over the first");
        act(&mut s, id, 0, 0, "shape:0");
        act(&mut s, id, 0, 0, "slope:6");
        let k = FilterShape::ALL.iter().position(|x| *x == FilterShape::Bell).unwrap();
        act(&mut s, id, 0, 0, &format!("shape:{k}"));
        let b = read::<Eq>(&s, id, 0).unwrap().bands[0];
        assert_eq!((b.shape, b.slope_db()), (FilterShape::Bell, 12.0), "a bell is never gentler than 12 dB/oct");
        act(&mut s, id, 0, 0, "slope:48");
        assert_eq!(read::<Eq>(&s, id, 0).unwrap().bands[0].slope, 48, "and can be steeper");
    }

    #[test]
    fn a_sketch_adds_bands_in_one_step() {
        let (mut s, id) = setup();
        let before = read::<Eq>(&s, id, 0).unwrap().bands.iter().filter(|b| b.used).count();
        let added = s.eq_sketch_apply(id, 0, &[[2000.0, 0.0], [4000.0, -8.0], [8000.0, 0.0]]);
        assert!(added > 0);
        assert_eq!(read::<Eq>(&s, id, 0).unwrap().bands.iter().filter(|b| b.used).count(), before + added);
        assert_eq!(s.history.undo_label(), Some("Sketch"));
    }

    #[test]
    fn listening_leaves_no_trace() {
        let (mut s, id) = setup();
        let label = s.history.undo_label().map(str::to_string);
        let before = read::<Eq>(&s, id, 0).unwrap();
        listen(&mut s, id, 0, |b| {
            if let Builtin::Eq(e) = b {
                e.bands[0].solo = true;
            }
        });
        listen(&mut s, id, 0, |b| {
            if let Builtin::Eq(e) = b {
                e.bands[0].freq = 5000.0;
            }
        });
        assert!(read::<Eq>(&s, id, 0).unwrap().bands[0].solo);
        unlisten(&mut s);
        let after = read::<Eq>(&s, id, 0).unwrap();
        assert_eq!(after.bands[0].freq, before.bands[0].freq);
        assert!(!after.bands[0].solo);
        assert_eq!(s.history.undo_label().map(str::to_string), label);
    }
}
