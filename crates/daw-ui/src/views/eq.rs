//! The EQ editor: bands as nodes over the live spectrum. Double-click to add a band, or drag
//! the curve to pull one out of it, drag a band to move it (Shift for fine), scroll to change its Q, right-click for its shape, slope and
//! stereo placement.

use super::fxkit::{self, CHANGE_DB, band_act, band_act_label, band_color, band_head, band_menu, bar, change, circle, controls, display, editor, freq_x, group, knob_group, listen, listening, phase_pickers, picker, read, ring, second, switches, toggle, unlisten, x_freq};
use crate::app::State;
use crate::kit::{Axis, Gesture};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Character, EQ_BANDS, EQ_DYN_PARAMS, SplitInto, Eq, EqBand, EqPhase, FilterShape, Placement, slope_name};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, el, text};

const RANGES: [f32; 5] = [3.0, 6.0, 12.0, 18.0, 30.0];
const POINTS: usize = 260;
pub(crate) const RATE: f32 = 48_000.0;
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

/// Where the summed curve is at `x`, if it's within reach of `y` and there's a band free to add.
fn on_curve(e: &Eq, x: f32, y: f32, w: f32, h: f32, range: f32) -> Option<[f32; 2]> {
    e.bands.iter().any(|b| !b.used).then_some(())?;
    let db = daw_dsp::eq_response(e, RATE, &[x_freq(x, w)], |_| true)[0];
    let at = h / 2.0 - db.clamp(-range * 1.2, range * 1.2) / range * (h / 2.0);
    ((at - y).abs() <= HIT).then_some([x, at])
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(e) = read::<Eq>(s, owner, slot) else { return };
    let (w, h, range) = (d.w, d.h, s.eq_range);
    if let Some(points) = s.eq_sketch.as_mut() {
        let at = [x_freq(d.x.clamp(0.0, w), w), ((h / 2.0 - d.y) / (h / 2.0) * range).clamp(-30.0, 30.0)];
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
            let over = hit(&e, d.x, d.y, w, h, range);
            let (band, how) = match over {
                Some(i) => (i, Listen::Band),
                None => match e.bands.iter().position(|b| !b.used) {
                    Some(k) => (k, Listen::Sweep),
                    None => return,
                },
            };
            let at = x_freq(d.x, w);
            s.eq_grab = Some(EqGrab { band, freq: at, gain: 0.0, q: 0.0, listen: Some(how), pending: false });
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
            let at = x_freq(d.x, w);
            listen(s, owner, slot, |b| {
                if let Builtin::Eq(e) = b {
                    e.bands[g.band].freq = at;
                }
            });
        }
        Phase::Move if s.eq_grab.is_some_and(|g| g.listen.is_some()) => {}
        Phase::Move if s.eq_grab.is_some_and(|g| g.pending) => {
            let Some(g) = s.eq_grab.as_mut() else { return };
            g.pending = false;
            let g = *g;
            s.eq_band = Some(g.band);
            change::<Eq>(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[g.band] = EqBand::at(g.freq, 0.0));
            drag(s, d, tx, owner, slot);
        }
        Phase::Up if listening(s) => {
            s.eq_grab = None;
            unlisten(s);
        }
        Phase::Down => {
            s.eq_grab = None;
            match (hit(&e, d.x, d.y, w, h, range), crate::kit::double(d.clicks)) {
                (Some(i), true) => act(s, owner, slot, i, "toggle"),
                (Some(i), _) => {
                    let b = e.bands[i];
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: b.freq, gain: b.gain_db, q: b.q, listen: None, pending: false });
                    change::<Eq>(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, true) => {
                    let gain = (h / 2.0 - d.y) / (h / 2.0) * range;
                    let band = EqBand::at(x_freq(d.x, w), gain);
                    let Some(i) = e.bands.iter().position(|b| !b.used) else { return };
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: band.freq, gain: band.gain_db, q: band.q, listen: None, pending: false });
                    change::<Eq>(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[i] = band);
                }
                (None, false) => {
                    s.eq_band = None;
                    if on_curve(&e, d.x, d.y, w, h, range).is_some() {
                        let (freq, band) = (x_freq(d.x, w), e.bands.iter().position(|b| !b.used).unwrap_or_default());
                        s.eq_grab = Some(EqGrab { band, freq, gain: 0.0, q: EqBand::at(freq, 0.0).q, listen: None, pending: true });
                    }
                }
            }
        }
        Phase::Move => {
            let Some(g) = s.eq_grab else { return };
            let fine = if tx.mods().shift { 0.15 } else { 1.0 };
            let (dx, dy) = (d.dx * fine, d.dy * fine);
            let gain_shape = e.bands[g.band].shape.has_gain();
            change::<Eq>(s, owner, slot, "Move band", Gesture::Update, |e| {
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
            if s.eq_grab.take().is_some_and(|g| !g.pending) {
                change::<Eq>(s, owner, slot, "Move band", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn wheel(s: &mut State, e: WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(eq) = read::<Eq>(s, owner, slot) else { return false };
    let [w, h] = s.lives.fx_size.get();
    let Some(i) = hit(&eq, e.x, e.y, w, h, s.eq_range).or(s.eq_band.filter(|&i| eq.bands[i].used)) else { return false };
    s.eq_band = Some(i);
    let fine = if e.mods.shift { 0.2 } else { 1.0 };
    if second(e.mods) && eq.bands[i].shape.has_gain() {
        change::<Eq>(s, owner, slot, "Band gain", Gesture::Step, |eq| eq.bands[i].gain_db = (eq.bands[i].gain_db + e.dy * 0.05 * fine).clamp(-30.0, 30.0));
    } else if e.mods.alt && eq.bands[i].is_dynamic() {
        change::<Eq>(s, owner, slot, "Band range", Gesture::Step, |eq| eq.bands[i].range_db = (eq.bands[i].range_db + e.dy * 0.05 * fine).clamp(-24.0, 24.0));
    } else {
        let factor = (e.dy * 0.01 * fine).exp();
        change::<Eq>(s, owner, slot, "Band Q", Gesture::Step, |eq| eq.bands[i].q = (eq.bands[i].q * factor).clamp(0.025, 40.0));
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
        .item(PopupItem::new("dynamic", "Dynamic").checked(b.dynamic))
        .item(PopupItem::new("spectral", "Spectral").checked(b.spectral).enabled(b.dynamic));
    tx.popup_menu(band_menu(menu, b), at, move |s: &mut State, picked, _| {
        let Some(id) = picked else { return };
        act(s, owner, slot, i, id);
    });
}

fn act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let n: usize = n.parse().unwrap_or(0);
    let label = match what {
        "shape" => "Band shape",
        "slope" => "Band slope",
        "dynamic" => "Dynamic band",
        "spectral" => "Spectral band",
        "key" => "Band key",
        _ => band_act_label(id).unwrap_or("Band"),
    };
    change::<Eq>(s, owner, slot, label, Gesture::Step, |e| match what {
        "shape" => set_shape(&mut e.bands[i], FilterShape::ALL[n.min(FilterShape::ALL.len() - 1)]),
        "slope" => e.bands[i].slope = n as u8,
        "dynamic" => e.bands[i].dynamic = !e.bands[i].dynamic,
        "spectral" => e.bands[i].spectral = !e.bands[i].spectral,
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

fn set_shape(b: &mut EqBand, shape: FilterShape) {
    if shape.has_slope() != b.shape.has_slope() {
        b.q = if shape.has_slope() { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
    }
    b.shape = shape;
    if b.shape.has_slope() && !b.shape.slopes().contains(&b.slope) {
        b.slope = 12;
    }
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
        let gains = daw_dsp::band_response(b, e.phase, RATE, &freqs);
        let c = band_color(i);
        sh = sh.fill(area(&gains), c.alpha(if selected == Some(i) { 0.22 } else { 0.09 }));
    }
    let total = daw_dsp::eq_response(e, RATE, &freqs, |_| true);
    let line: Vec<[f32; 2]> = xs.iter().zip(&total).map(|(&x, &g)| [x, y(g)]).collect();
    sh = sh.stroke(line, 2.0, TEXT().alpha(0.92));
    for (i, b) in e.bands.iter().enumerate().filter(|(_, b)| b.used && b.is_dynamic()) {
        let x = freq_x(b.freq, w);
        let (from, to) = (node_y(b, h, range), node_y(&EqBand { gain_db: b.gain_db + b.range_db, ..*b }, h, range));
        sh = sh.rect([x - 1.0, from.min(to), 2.0, (to - from).abs()], band_color(i).alpha(0.5));
        sh = ring(sh, [x, to], 5.0, 1.5, band_color(i).alpha(0.8));
    }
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

/// What the curves were last drawn from: the EQ, the band selected and the display's size.
type CurvesFrom = (Eq, Option<usize>, [u32; 3]);

thread_local! {
    static CURVES_SEEN: std::cell::RefCell<(Option<CurvesFrom>, u64)> = const { std::cell::RefCell::new((None, 0)) };
}

/// The curves, drawn again only when what they show changes. An EQ compares but doesn't hash,
/// so its version counts the changes seen.
fn curves_memo(e: &Eq, selected: Option<usize>, w: f32, h: f32, range: f32) -> El {
    let inputs = (*e, selected, [w.to_bits(), h.to_bits(), range.to_bits()]);
    let version = CURVES_SEEN.with_borrow_mut(|(seen, version)| {
        if seen.as_ref() != Some(&inputs) {
            *seen = Some(inputs);
            *version += 1;
        }
        *version
    });
    memo("eq-curves", version, || canvas(curves(e, selected, w, h, range).view_box(w, h)).absolute(0.0, 0.0).size(w, h))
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

/// Pick a track to shape this one like: its sound and this track's before the EQ are compared
/// and bands added to make up the difference.
fn match_button(id: TrackId, slot: usize, busy: bool) -> El {
    fxkit::action("eq-match", if busy { "Matching…" } else { "Match…" }, "Match another track's sound", 96.0).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        let others: Vec<(String, String)> = s.project.tracks.iter().filter(|t| t.id != id && !t.items.is_empty()).map(|t| (t.id.0.to_string(), t.name.clone())).collect();
        if busy || others.is_empty() {
            return;
        }
        tx.popup_menu(PopupMenu::picker(others, ""), "eq-match", move |s: &mut State, picked, _| {
            let Some(reference) = picked.and_then(|p| p.parse().ok()).map(TrackId) else { return };
            if let Err(e) = s.eq_match(id, slot, reference) {
                s.notice = Some(e);
            }
        });
    })
}

/// A dot on each dynamic band that moves with its gain change as it happens.
fn live_dots(s: &State, e: &Eq, w: f32, h: f32, range: f32) -> Vec<El> {
    let size = CHANGE_DB / range * (h / 2.0);
    e.bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.used && b.on && b.is_dynamic())
        .map(|(i, b)| {
            let (axis, level, base) = if b.range_db < 0.0 { (Axis::Down, &s.lives.fx_down[i], node_y(b, h, range) + size) } else { (Axis::Vertical, &s.lives.fx_up[i], node_y(b, h, range) - size) };
            el().absolute(freq_x(b.freq, w) - 4.0, base - 4.0).size(8.0, 8.0).radius(4.0).fill(TEXT()).border(1.5, band_color(i)).live_offset(&level.bind(axis, size))
        })
        .collect()
}

/// The bar under the display: phase, filter length, character, auto gain, the display's range,
/// matching, and the sidechain key when a band listens to it.
fn eq_bar(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let range = s.eq_range;
    let scale = fxkit::action("eq-range", &format!("±{range:.0} dB"), "Display range", 72.0).on_press(move |s: &mut State| {
        let k = RANGES.iter().position(|r| *r == s.eq_range).unwrap_or(3);
        s.eq_range = RANGES[(k + 1) % RANGES.len()];
    });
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
    let sketch = toggle("eq-sketch", "Sketch", s.eq_sketch.is_some(), AMBER(), "Draw a curve across the display and get bands that follow it", |s: &mut State| {
        s.eq_sketch = if s.eq_sketch.is_some() { None } else { Some(Vec::new()) };
    });
    let matching = s.matching.as_ref().is_some_and(|m| Some(m.track) == owner);
    let key = owner.filter(|_| e.keyed()).map(|id| fxkit::key_inline(s, id, slot));
    bar(phase.into_iter().chain([character, auto, invert, scale, sketch]).chain(owner.map(|id| match_button(id, slot, matching))), key)
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let b = Builtin::Eq(*e);
    let output = knob_group("Gain", owner, slot, &b, [INPUT, GAIN_SCALE, PAN, OUTPUT]);
    let Some(i) = s.eq_band.filter(|&i| e.bands[i].used) else {
        return controls([fxkit::no_band(HINT), output]);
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
    let mut more = Vec::new();
    if band.dynamic {
        toggles.push(toggle("eq-spectral", "Spectral", band.spectral, c, "Move each frequency in the band on its own, so only the loud ones come down", move |s: &mut State| act(s, owner, slot, i, "spectral")));
        if owner.is_some() {
            toggles.push(toggle("eq-key", "Key", band.keyed, CYAN(), "Listen to the sidechain key", move |s: &mut State| act(s, owner, slot, i, "key")));
        }
        more.push(toggle("eq-auto-threshold", "Auto", band.auto_threshold, c, "Follow the band's own long term level, the threshold setting how far above it to start", move |s: &mut State| act(s, owner, slot, i, "auto-threshold")));
        if !band.spectral {
            more.push(toggle("eq-free", "Free", band.free, CYAN(), "Listen through a band pass of its own instead of the band", move |s: &mut State| act(s, owner, slot, i, "free")));
        }
    }
    let mut dynamic = vec![switches(toggles)];
    if !more.is_empty() {
        dynamic.push(switches(more));
    }
    if band.dynamic {
        let mut dials = vec![0, 1, 2, 3];
        if band.free && !band.spectral {
            dials.extend([4, 5]);
        }
        if band.spectral {
            dials.extend([6, 7]);
        }
        dynamic.extend(fxkit::knobs_in(owner, slot, &b, dials.into_iter().map(|k| DYNAMIC + EQ_DYN_PARAMS * i + k), c));
    }
    controls([head, group("Shape", gain_q.into_iter().chain(fxkit::knobs_in(owner, slot, &b, gain, c))), group("Dynamics", dynamic), output])
}

const HINT: &str = "Double-click to add a band, or drag the curve · drag to move, Shift for fine · scroll for Q, Ctrl for gain, Alt for range · hold Alt to listen to a band, or anywhere to sweep · right-click for shape · Tab picks a band, arrows move it, Delete removes it";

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
            return true;
        }
        Key::Escape if selected.is_some() => {
            s.eq_band = None;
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
            change::<Eq>(s, owner, slot, "Band frequency", Gesture::Step, |e| e.bands[i].freq = fxkit::nudge_freq(e.bands[i].freq, steps, fine));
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

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = fxkit::display_h(s);
    let range = s.eq_range;
    let selected = s.eq_band.filter(|&i| e.bands[i].used);
    let layers = vec![
        curves_memo(e, selected, w, h, range),
        el().absolute(0.0, 0.0).size(w, h).children(node_labels(e, w, h, range)),
        el().absolute(0.0, 0.0).size(w, h).children(live_dots(s, e, w, h, range)),
    ]
    .into_iter()
    .chain(s.eq_sketch.as_ref().filter(|p| p.len() > 1).map(|p| {
        let line: Vec<[f32; 2]> = p.iter().map(|[f, g]| [freq_x(*f, w), h / 2.0 - g / range * (h / 2.0)]).collect();
        canvas(Shape::new().stroke(line, 2.0, AMBER()).view_box(w, h)).absolute(0.0, 0.0).size(w, h)
    }))
    .chain(s.eq_ghost.filter(|_| s.eq_grab.is_none() && s.eq_sketch.is_none() && s.hovered("eq").is_some()).map(|at| {
        canvas(ring(Shape::new(), at, 7.0, 1.5, TEXT().alpha(0.7)).view_box(w, h)).absolute(0.0, 0.0).size(w, h)
    }))
    .collect::<Vec<_>>();
    let shown = display(s, "fx-display", [w, h], range, if range > 12.0 { 6.0 } else { 3.0 }, layers)
        .on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: PointerEvent, _: &mut Tx| {
            let Some(i) = read::<Eq>(s, owner, slot).and_then(|e| hit(&e, p.x, p.y, p.w, p.h, s.eq_range)) else { return };
            s.eq_band = Some(i);
            super::modulation::connect(s, owner, slot, *d, daw_core::modulation::ModTarget::Param((3 * i + 1) as u16));
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| wheel(s, ev, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(eq) = read::<Eq>(s, owner, slot) else { return };
            if let Some(i) = hit(&eq, p.x, p.y, p.w, p.h, s.eq_range) {
                s.eq_band = Some(i);
                band_menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .help(HINT)
        .cursor(if s.eq_grab.is_some() { Cursor::Grabbing } else { s.hovered("eq").unwrap_or(Cursor::Default) });
    let shown = crate::cursor::hover_mut(shown, "eq", move |s, p| {
        let Some(e) = read::<Eq>(s, owner, slot) else { return Cursor::Default };
        let over = hit(&e, p.x, p.y, p.w, p.h, s.eq_range);
        let ghost = (over.is_none() && s.eq_sketch.is_none()).then(|| on_curve(&e, p.x, p.y, p.w, p.h, s.eq_range)).flatten();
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
