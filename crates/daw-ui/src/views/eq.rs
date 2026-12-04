//! The EQ editor: bands as nodes over the live spectrum. Double-click to add a band, drag
//! to move it (Shift for fine), scroll to change its Q, right-click for its shape, slope and
//! stereo placement.

use super::fxkit::{self, CHANGE_DB, H, band_act, band_act_label, band_color, band_head, band_menu, change, circle, controls, display, freq_x, group, hint, knob_group, picker, processing, read, ring, toggle, x_freq};
use crate::app::State;
use crate::kit::{Axis, Gesture, chip, text_button};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Character, EQ_BANDS, Eq, EqBand, EqPhase, FilterShape, Placement, SLOPES};
use rune_ui::{Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, text};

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

/// The first of each band's dynamic parameters: threshold, range, attack and release.
const DYNAMIC: usize = 3 * EQ_BANDS + 1;
const OUTPUT: usize = 3 * EQ_BANDS;

fn slope_name(slope: u8) -> &'static str {
    match slope {
        6 => "6 dB/oct",
        12 => "12 dB/oct",
        18 => "18 dB/oct",
        24 => "24 dB/oct",
        30 => "30 dB/oct",
        36 => "36 dB/oct",
        48 => "48 dB/oct",
        72 => "72 dB/oct",
        _ => "96 dB/oct",
    }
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
    let Some(e) = read::<Eq>(s, owner, slot) else { return };
    let (w, h, range) = (d.w, d.h, s.eq_range);
    match d.phase {
        Phase::Down => {
            s.eq_grab = None;
            match (hit(&e, d.x, d.y, w, h, range), d.clicks) {
                (Some(i), 2) => act(s, owner, slot, i, "toggle"),
                (Some(i), _) => {
                    let b = e.bands[i];
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: b.freq, gain: b.gain_db, q: b.q });
                    change::<Eq>(s, owner, slot, "Move band", Gesture::Begin, |_| {});
                }
                (None, 2) => {
                    let gain = (h / 2.0 - d.y) / (h / 2.0) * range;
                    let band = EqBand::at(x_freq(d.x, w), gain);
                    let Some(i) = e.bands.iter().position(|b| !b.used) else { return };
                    s.eq_band = Some(i);
                    s.eq_grab = Some(EqGrab { band: i, freq: band.freq, gain: band.gain_db, q: band.q });
                    change::<Eq>(s, owner, slot, "Add band", Gesture::Begin, |e| e.bands[i] = band);
                }
                (None, _) => s.eq_band = None,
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
            if s.eq_grab.take().is_some() {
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
    let factor = (e.dy * 0.01).exp();
    change::<Eq>(s, owner, slot, "Band Q", Gesture::Step, |eq| eq.bands[i].q = (eq.bands[i].q * factor).clamp(0.025, 40.0));
    true
}

fn band_menu_at(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(e) = read::<Eq>(s, owner, slot) else { return };
    let b = e.bands[i];
    let shapes = FilterShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(b.shape == *sh)));
    let slopes = SLOPES.iter().fold(PopupMenu::new(), |m, sl| m.item(PopupItem::new(format!("slope:{sl}"), format!("{sl} dB/oct")).checked(b.slope == *sl)));
    let menu = shapes
        .separator()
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
fn match_button(s: &State, id: TrackId, slot: usize, busy: bool) -> El {
    let p = &s.project;
    let others: Vec<(String, String)> = p.tracks.iter().filter(|t| t.id != id && !t.items.is_empty()).map(|t| (t.id.0.to_string(), t.name.clone())).collect();
    text_button("eq-match", if busy { "Matching…" } else { "Match…" }, None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
        if busy || others.is_empty() {
            return;
        }
        tx.popup_menu(PopupMenu::picker(others.clone(), ""), "eq-match", move |s: &mut State, picked, _| {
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

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let b = Builtin::Eq(*e);
    let range = s.eq_range;
    let scale = chip("eq-range", &format!("±{range:.0} dB"), false, TEAL(), "Display range", 62.0).on_press(move |s: &mut State| {
        let k = RANGES.iter().position(|r| *r == s.eq_range).unwrap_or(2);
        s.eq_range = RANGES[(k + 1) % RANGES.len()];
    });
    let auto = toggle("eq-auto-gain", "Auto gain", e.auto_gain, TEAL(), "Make up for the bands' overall lift or cut", move |s: &mut State| {
        change::<Eq>(s, owner, slot, "Auto gain", Gesture::Step, |e| e.auto_gain = !e.auto_gain)
    });
    let matching = s.matching.as_ref().is_some_and(|m| Some(m.track) == owner);
    let tools = col().gap(5.0).child(scale).child(auto).children(owner.map(|id| match_button(s, id, slot, matching)));
    let output = group("Output", [tools, fxkit::param_knob(owner, slot, &b, OUTPUT)]);
    let character = picker("eq-character", &Character::ALL, Character::name, e.character, None, move |s: &mut State, v| change::<Eq>(s, owner, slot, "Character", Gesture::Step, |e| e.character = v));
    let how = processing(
        "eq",
        &EqPhase::ALL,
        EqPhase::name,
        e.phase,
        (e.phase == EqPhase::Linear).then_some(e.resolution),
        move |s: &mut State, v| change::<Eq>(s, owner, slot, "Phase mode", Gesture::Step, |e| e.phase = v),
        move |s: &mut State, v| change::<Eq>(s, owner, slot, "Resolution", Gesture::Step, |e| e.resolution = v),
        [character],
    );
    let key = match owner {
        Some(id) if e.keyed() => Some(group("Key", [fxkit::sidechain(s, id, slot)])),
        _ => None,
    };
    let Some(i) = s.eq_band.filter(|&i| e.bands[i].used) else {
        return controls([hint("Double-click to add a band · drag to move, Shift for fine · scroll for Q · right-click for shape"), how, output].into_iter().chain(key));
    };
    let band = e.bands[i];
    let c = band_color(i);
    let head = band_head("eq", i, band, move |s: &mut State, id: &str| act(s, owner, slot, i, id));
    let shape = picker("eq-shape", &FilterShape::ALL, FilterShape::name, band.shape, Some(c), move |s: &mut State, v| {
        let k = FilterShape::ALL.iter().position(|x| *x == v).unwrap_or(0);
        act(s, owner, slot, i, &format!("shape:{k}"));
    });
    let slope = band.shape.has_slope().then(|| picker("eq-slope", &SLOPES, slope_name, band.slope, None, move |s: &mut State, v| act(s, owner, slot, i, &format!("slope:{v}"))));
    let filter = group("Filter", [col().gap(5.0).child(shape).children(slope)]);
    let gain = if band.shape.has_gain() { vec![3 * i, 3 * i + 1, 3 * i + 2] } else { vec![3 * i, 3 * i + 2] };
    let mut switches = vec![toggle("eq-dynamic", "Dynamic", band.dynamic, c, "Move the band's gain with the level it hears", move |s: &mut State| act(s, owner, slot, i, "dynamic"))];
    if band.dynamic {
        switches.push(toggle("eq-spectral", "Spectral", band.spectral, c, "Move each frequency in the band on its own, so only the loud ones come down", move |s: &mut State| act(s, owner, slot, i, "spectral")));
    }
    if band.dynamic && owner.is_some() {
        switches.push(toggle("eq-key", "Key", band.keyed, CYAN(), "Listen to the sidechain key", move |s: &mut State| act(s, owner, slot, i, "key")));
    }
    let mut dynamic = vec![col().gap(5.0).children(switches)];
    if band.dynamic {
        dynamic.extend(fxkit::knobs(owner, slot, &b, (0..4).map(|k| DYNAMIC + 4 * i + k)));
    }
    controls([head, filter, knob_group("Band", owner, slot, &b, gain), group("Dynamic", dynamic), how, output].into_iter().chain(key))
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, e: &Eq) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = H;
    let range = s.eq_range;
    let selected = s.eq_band.filter(|&i| e.bands[i].used);
    let layers = vec![
        canvas(curves(e, selected, w, h, range).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
        el().absolute(0.0, 0.0).size(w, h).children(node_labels(e, w, h, range)),
        el().absolute(0.0, 0.0).size(w, h).children(live_dots(s, e, w, h, range)),
    ];
    let shown = display(s, "fx-display", [w, h], range, if range > 12.0 { 6.0 } else { 3.0 }, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| wheel(s, ev, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(eq) = read::<Eq>(s, owner, slot) else { return };
            if let Some(i) = hit(&eq, p.x, p.y, p.w, p.h, s.eq_range) {
                s.eq_band = Some(i);
                band_menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(if s.eq_grab.is_some() { Cursor::Grabbing } else { s.hovered("eq").unwrap_or(Cursor::Default) });
    let shown = crate::cursor::hover(shown, "eq", move |s, p| {
        let over = read::<Eq>(s, owner, slot).and_then(|e| hit(&e, p.x, p.y, p.w, p.h, s.eq_range));
        if over.is_some() { Cursor::Grab } else { Cursor::Default }
    });
    col().grow(1.0).min_w(0.0).gap(10.0).child(shown).child(band_panel(s, owner, slot, e))
}
