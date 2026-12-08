//! The saturation editor: its bands side by side over the live spectrum, split by crossovers,
//! each with its drive as a handle to drag up and down, and the selected band's curve beside
//! them. Double-click to split a band, drag a crossover to move it, right-click for a style,
//! scroll for drive and hold Alt to listen to one band.

use super::fx_kit::{self, band_color, band_head, band_menu, bar, change, circle, controls, display, editor, group, knob_group, listen, listening, picker, read, ring, second, toggle, unlisten, well};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, MbSlope, Oversampling, SAT_BAND_PARAMS, SAT_BANDS, SAT_FILTER_START, SAT_MORE_PARAMS, SAT_MORE_START, SAT_PANS_START, SatChannels, SatFamily, SatFilter, SatStyle, Saturation, XCURVE_POINTS};
use rune_ui::{Color, Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, row, text};

const GLOBALS: usize = 5;
const PER: usize = SAT_BAND_PARAMS;
const BALANCE: usize = GLOBALS + PER * SAT_BANDS;
const LOWEST: f32 = -12.0;
const HIGHEST: f32 = 36.0;
/// How far a steady input reaches across the curve.
const REACH: f32 = 1.25;
const EDGE: f32 = 5.0;

/// A band or crossover being dragged, as it was when the drag began.
#[derive(Clone, Copy, Debug)]
pub struct SatGrab {
    band: usize,
    edge: bool,
    start: f32,
}

fn drive_y(d: f32, h: f32) -> f32 {
    let t = ((d - LOWEST) / (HIGHEST - LOWEST)).clamp(0.0, 1.0);
    h - 22.0 - t * (h - 44.0)
}

/// The band under `x`, and whether it's on the crossover at its low edge.
fn hit(m: &Saturation, x: f32, w: f32) -> Option<(usize, bool)> {
    let (spans, n) = m.spans();
    if let Some(&(i, _, _)) = spans[1..n].iter().find(|s| (fx_kit::freq_x(s.1, w) - x).abs() <= EDGE) {
        return Some((i, true));
    }
    m.band_at(fx_kit::x_freq(x, w)).map(|i| (i, false))
}

/// Where the crossover at band `i`'s low edge may go, keeping clear of its neighbours.
fn edge_room(m: &Saturation, i: usize) -> (f32, f32) {
    let (spans, n) = m.spans();
    let Some(k) = spans[..n].iter().position(|s| s.0 == i) else { return (20.0, 20_000.0) };
    let below = if k >= 2 { spans[k - 1].1 * 1.1 } else { 20.0 };
    let above = if k + 1 < n { spans[k + 1].1 / 1.1 } else { 20_000.0 };
    (below, above.max(below))
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(m) = read::<Saturation>(s, owner, slot) else { return };
    let (w, h) = (d.w, d.h);
    match d.phase {
        Phase::Down if tx.mods().alt => {
            let Some(band) = m.band_at(fx_kit::x_freq(d.x, w)) else { return };
            s.sat_band = Some(band);
            listen(s, owner, slot, |b| {
                if let Builtin::Saturation(m) = b {
                    m.bands.iter_mut().for_each(|b| b.solo = false);
                    m.bands[band].solo = true;
                }
            });
        }
        Phase::Down if crate::kit::double(d.clicks) => {
            s.sat_grab = None;
            let mut next = m;
            let Some(i) = next.add(fx_kit::x_freq(d.x, w)) else { return };
            s.sat_band = Some(i);
            change::<Saturation>(s, owner, slot, "Add band", Gesture::Step, |m| *m = next);
        }
        Phase::Down => match hit(&m, d.x, w) {
            Some((i, edge)) => {
                s.sat_band = Some(i);
                let b = m.bands[i];
                s.sat_grab = Some(SatGrab { band: i, edge, start: if edge { b.low } else { b.drive_db } });
                change::<Saturation>(s, owner, slot, if edge { "Move crossover" } else { "Band drive" }, Gesture::Begin, |_| {});
            }
            None => s.sat_band = None,
        },
        Phase::Move if listening(s) => {}
        Phase::Move => {
            let Some(g) = s.sat_grab else { return };
            let fine = if tx.mods().shift { 0.2 } else { 1.0 };
            if g.edge {
                let (lo, hi) = edge_room(&m, g.band);
                let to = fx_kit::x_freq(d.x, w).clamp(lo, hi);
                change::<Saturation>(s, owner, slot, "Move crossover", Gesture::Update, |m| m.bands[g.band].low = to);
            } else {
                let to = (g.start - d.dy / (h - 44.0) * (HIGHEST - LOWEST) * fine).clamp(LOWEST, HIGHEST);
                change::<Saturation>(s, owner, slot, "Band drive", Gesture::Update, |m| m.bands[g.band].drive_db = to);
            }
        }
        Phase::Up if listening(s) => unlisten(s),
        Phase::Up => {
            if let Some(g) = s.sat_grab.take() {
                let label = if g.edge { "Move crossover" } else { "Band drive" };
                change::<Saturation>(s, owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    if let Some(k) = id.strip_prefix("style:").and_then(|k| k.parse::<usize>().ok()) {
        let style = SatStyle::ALL[k.min(SatStyle::ALL.len() - 1)];
        return change::<Saturation>(s, owner, slot, "Band style", Gesture::Step, |m| m.bands[i].style = style);
    }
    match id {
        "solo" => return change::<Saturation>(s, owner, slot, "Solo band", Gesture::Step, |m| m.bands[i].solo = !m.bands[i].solo),
        "mute" => return change::<Saturation>(s, owner, slot, "Mute band", Gesture::Step, |m| m.bands[i].mute = !m.bands[i].mute),
        _ => {}
    }
    if id == "delete" {
        change::<Saturation>(s, owner, slot, "Delete band", Gesture::Step, |m| m.remove(i));
        s.sat_band = None;
        return;
    }
    change::<Saturation>(s, owner, slot, fx_kit::band_act_label(id).unwrap_or("Band"), Gesture::Step, |m| fx_kit::band_act(&mut m.bands, i, id));
}

fn menu_at(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(m) = read::<Saturation>(s, owner, slot) else { return };
    let b = m.bands[i];
    let styles = SatFamily::ALL.iter().fold(PopupMenu::new(), |menu, f| {
        let inner = f.styles().iter().fold(PopupMenu::new(), |m, st| {
            let k = SatStyle::ALL.iter().position(|x| x == st).unwrap_or(0);
            m.item(PopupItem::new(format!("style:{k}"), st.name()).checked(b.style == *st))
        });
        menu.submenu(f.name(), inner)
    });
    tx.popup_menu(crate::keys::hint(&s.settings, band_menu(styles.separator(), b)), at, move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            act(s, owner, slot, i, id);
        }
    });
}

fn wheel(s: &mut State, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(m) = read::<Saturation>(s, owner, slot) else { return false };
    let Some(i) = m.band_at(fx_kit::x_freq(e.x, s.fx_ui.fx_lives.size.get()[0])) else { return false };
    s.sat_band = Some(i);
    let fine = if e.mods.shift { 0.2 } else { 1.0 };
    if second(e.mods) {
        change::<Saturation>(s, owner, slot, "Band mix", Gesture::Step, |m| m.bands[i].mix = (m.bands[i].mix + e.dy * 0.002 * fine).clamp(0.0, 1.0));
    } else if e.mods.alt {
        change::<Saturation>(s, owner, slot, "Band dynamics", Gesture::Step, |m| m.bands[i].dynamics = (m.bands[i].dynamics + e.dy * 0.002 * fine).clamp(-1.0, 1.0));
    } else {
        change::<Saturation>(s, owner, slot, "Band drive", Gesture::Step, |m| m.bands[i].drive_db = (m.bands[i].drive_db + e.dy * 0.05 * fine).clamp(LOWEST, HIGHEST));
    }
    true
}

/// Keys while the display has focus: Tab and Shift+Tab pick a band, Escape lets it go, Left and
/// Right move its crossover (Shift for fine), Up and Down set its drive, Delete removes it, S
/// solos it (any number can be), M mutes it and E turns it on or off.
fn key(s: &mut State, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(m) = read::<Saturation>(s, owner, slot) else { return false };
    let (spans, n) = m.spans();
    let order: Vec<usize> = spans[..n].iter().map(|s| s.0).collect();
    let selected = s.sat_band.filter(|&i| m.bands[i].used);
    match &k.key {
        Key::Tab => {
            let at = selected.and_then(|i| order.iter().position(|&u| u == i));
            s.sat_band = Some(order[at.map_or(0, |a| if k.mods.shift { (a + n - 1) % n } else { (a + 1) % n })]);
            return true;
        }
        Key::Escape if selected.is_some() => {
            s.sat_band = None;
            return true;
        }
        _ => {}
    }
    let Some(i) = selected else { return false };
    let fine = k.mods.shift;
    match &k.key {
        Key::Delete | Key::Backspace => act(s, owner, slot, i, "delete"),
        Key::Left | Key::Right if order[0] != i => {
            let (lo, hi) = edge_room(&m, i);
            let to = fx_kit::nudge_freq(m.bands[i].low, if k.key == Key::Left { -1.0 } else { 1.0 }, fine).clamp(lo, hi);
            change::<Saturation>(s, owner, slot, "Move crossover", Gesture::Step, |m| m.bands[i].low = to);
        }
        Key::Up | Key::Down => {
            let by = if k.key == Key::Up { 1.0 } else { -1.0 } * if fine { 0.1 } else { 1.0 };
            change::<Saturation>(s, owner, slot, "Band drive", Gesture::Step, |m| m.bands[i].drive_db = (m.bands[i].drive_db + by).clamp(LOWEST, HIGHEST));
        }
        Key::Text(t) if !k.mods.cmd && !k.mods.ctrl && !k.mods.alt => match t.to_lowercase().as_str() {
            "s" => act(s, owner, slot, i, "solo"),
            "m" => act(s, owner, slot, i, "mute"),
            "e" => act(s, owner, slot, i, "toggle"),
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn bands_shape(m: &Saturation, selected: Option<usize>, w: f32, h: f32) -> Shape {
    let (spans, n) = m.spans();
    let mut sh = Shape::new();
    for d in [0.0, 12.0, 24.0, 36.0] {
        sh = sh.rect([0.0, drive_y(d, h), w, 1.0], fg(if d == 0.0 { 0.08 } else { 0.035 }));
    }
    for (k, &(i, lo, hi)) in spans[..n].iter().enumerate() {
        let b = m.bands[i];
        let x0 = if k == 0 { 0.0 } else { fx_kit::freq_x(lo, w) };
        let x1 = if k + 1 == n { w } else { fx_kit::freq_x(hi, w) };
        let c = if b.on { band_color(i) } else { GHOST() };
        let chosen = selected == Some(i);
        let y = drive_y(b.drive_db, h);
        sh = sh.rect([x0, y, x1 - x0, h - y], c.alpha(if chosen { 0.16 } else { 0.07 }));
        sh = sh.rect([x0 + 2.0, y - 1.0, (x1 - x0 - 4.0).max(0.0), 2.0], c.alpha(if chosen { 1.0 } else { 0.6 }));
        if k > 0 {
            sh = sh.rect([x0 - 0.75, 0.0, 1.5, h], fg(if chosen { 0.45 } else { 0.25 }));
        }
        let mid = [(x0 + x1) / 2.0, y];
        sh = circle(sh, mid, if chosen { 6.0 } else { 5.0 }, c);
        if chosen {
            sh = ring(sh, mid, 9.0, 1.5, c.alpha(0.6));
        }
    }
    sh
}

/// Each modulated band's drive: a bar for how far its sources can take it and a dot where it is.
fn moving(m: &Saturation, owner: Option<TrackId>, slot: usize, w: f32, h: f32) -> Shape {
    let (spans, n) = m.spans();
    let drive_param = Builtin::Saturation(*m).params()[GLOBALS];
    let reach = drive_param.max - drive_param.min;
    let mut sh = Shape::new();
    for (k, &(i, lo, hi)) in spans[..n].iter().enumerate() {
        let x0 = if k == 0 { 0.0 } else { fx_kit::freq_x(lo, w) };
        let x1 = if k + 1 == n { w } else { fx_kit::freq_x(hi, w) };
        let drive = m.bands[i].drive_db;
        for (j, (c, amount, live, bipolar)) in fx_kit::rings(owner, slot, drive_target(i)).into_iter().enumerate() {
            let x = (x0 + x1) / 2.0 + 14.0 + 7.0 * j as f32;
            let from = if bipolar { drive - amount * reach } else { drive };
            let (a, b) = (drive_y(drive + amount * reach, h), drive_y(from, h));
            sh = sh.rect([x - 1.5, a.min(b), 3.0, (a - b).abs()], c.alpha(0.45));
            sh = circle(sh, [x, drive_y(drive + live * reach, h)], 3.5, c);
        }
    }
    sh
}

fn labels(m: &Saturation, w: f32, h: f32) -> Vec<El> {
    let (spans, n) = m.spans();
    let scale = [0.0f32, 12.0, 24.0, 36.0].map(|d| text(if d == 0.0 { "0".to_string() } else { format!("+{d:.0}") }).font(SCALE).color(GHOST()).absolute(w - 22.0, drive_y(d, h) - 11.0));
    scale.into_iter().chain(spans[..n]
        .iter()
        .enumerate()
        .map(|(k, &(i, lo, _))| {
            let x0 = if k == 0 { 0.0 } else { fx_kit::freq_x(lo, w) };
            let b = m.bands[i];
            text(b.style.name().to_uppercase()).font(TINY).color(if b.on { band_color(i) } else { GHOST() }).absolute(x0 + 8.0, 8.0)
        }))
        .collect()
}

fn curve_y(v: f32, h: f32) -> f32 {
    h / 2.0 - (v / REACH).clamp(-1.0, 1.0) * (h / 2.0 - 4.0)
}

/// The selected band's curve: what its style, drive, mix and level make of a steady input.
fn curve_shape(m: &Saturation, i: usize, side: f32) -> Shape {
    let b = m.bands[i];
    let x = |v: f32| side / 2.0 + v / REACH * side / 2.0;
    let mut sh = Shape::new().rect([side / 2.0, 0.0, 1.0, side], fg(0.06)).rect([0.0, side / 2.0, side, 1.0], fg(0.06));
    for v in [-1.0, 1.0] {
        sh = sh.rect([x(v), 0.0, 1.0, side], fg(0.04)).rect([0.0, curve_y(v, side), side, 1.0], fg(0.04));
    }
    sh = sh.stroke(vec![[0.0, side], [side, 0.0]], 1.0, fg(0.12));
    let level = daw_core::mix::db_to_gain(b.level_db);
    let line: Vec<[f32; 2]> = (0..=240)
        .map(|k| -REACH + 2.0 * REACH * k as f32 / 240.0)
        .map(|v| {
            let y = daw_dsp::transfer(b.style, m.drive_db + b.drive_db, &m.x_curves, v);
            [x(v), curve_y((v * (1.0 - b.mix) + y * b.mix) * level, side)]
        })
        .collect();
    sh.stroke(line, 2.0, if b.on { band_color(i) } else { GHOST() })
}

/// The X-shaper's two curves over input from left to right, the one being drawn on top.
fn drawn_shape(m: &Saturation, drawing: usize, side: f32, color: Color) -> Shape {
    let mut sh = Shape::new().rect([side / 2.0, 0.0, 1.0, side], fg(0.06)).rect([0.0, side / 2.0, side, 1.0], fg(0.06)).stroke(vec![[0.0, side], [side, 0.0]], 1.0, fg(0.12));
    let at = |k: usize, v: f32| [side * k as f32 / (XCURVE_POINTS - 1) as f32, side - v.clamp(0.0, 1.0) * side];
    for c in [1 - drawing, drawing] {
        let pts: Vec<[f32; 2]> = m.x_curves[c].points.iter().enumerate().map(|(k, &v)| at(k, v)).collect();
        let col = if c == drawing { color } else { GHOST() };
        if c == drawing {
            for p in &pts {
                sh = circle(sh, *p, 3.0, col);
            }
        }
        sh = sh.stroke(pts, if c == drawing { 2.0 } else { 1.0 }, col);
    }
    sh
}

/// Draws the X-shaper's current curve under the pointer, filling in the points it skipped since the last move.
fn draw(s: &mut State, d: &Drag, owner: Option<TrackId>, slot: usize, side: f32) {
    let c = s.sat_curve.min(1);
    let k = ((d.x / side) * (XCURVE_POINTS - 1) as f32).round().clamp(0.0, (XCURVE_POINTS - 1) as f32) as usize;
    let v = (1.0 - d.y / side).clamp(0.0, 1.0);
    let label = "Draw curve";
    match d.phase {
        Phase::Down => {
            s.sat_grab = Some(SatGrab { band: c, edge: false, start: k as f32 });
            change::<Saturation>(s, owner, slot, label, Gesture::Begin, |m| m.x_curves[c].points[k] = v);
        }
        Phase::Move => {
            let Some(g) = s.sat_grab.as_mut() else { return };
            let from = g.start as usize;
            g.start = k as f32;
            change::<Saturation>(s, owner, slot, label, Gesture::Update, |m| {
                let p = &mut m.x_curves[c].points;
                let was = p[from];
                let (lo, hi) = (from.min(k), from.max(k));
                for (j, point) in p.iter_mut().enumerate().take(hi + 1).skip(lo) {
                    let t = if hi == lo { 1.0 } else { (j as f32 - from as f32) / (k as f32 - from as f32) };
                    *point = was + (v - was) * t;
                }
            });
        }
        Phase::Up => {
            if s.sat_grab.take().is_some() {
                change::<Saturation>(s, owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn sat_bar(owner: Option<TrackId>, slot: usize, m: &Saturation) -> El {
    let os = picker("sat-oversampling", &Oversampling::ALL, Oversampling::name, m.oversampling, None, move |s: &mut State, v| change::<Saturation>(s, owner, slot, "Oversampling", Gesture::Step, |m| m.oversampling = v));
    let slope = picker("sat-slope", &MbSlope::ALL, MbSlope::name, m.slope, None, move |s: &mut State, v| change::<Saturation>(s, owner, slot, "Slope", Gesture::Step, |m| m.slope = v));
    let channels = picker("sat-channels", &SatChannels::ALL, SatChannels::name, m.channels, None, move |s: &mut State, v| change::<Saturation>(s, owner, slot, "Channels", Gesture::Step, |m| m.channels = v));
    let linear = toggle("sat-linear", "Linear phase", m.linear, TEAL(), "Split the bands without phase shift, at the cost of some delay", move |s: &mut State| {
        change::<Saturation>(s, owner, slot, "Linear phase", Gesture::Step, |m| m.linear = !m.linear)
    });
    let filter = picker("sat-filter", &SatFilter::ALL, SatFilter::name, m.filter, Some(AMBER()), move |s: &mut State, v| change::<Saturation>(s, owner, slot, "Filter", Gesture::Step, |m| m.filter = v));
    let unrestricted = toggle("sat-unrestricted", "Unrestricted", m.unrestricted, AMBER(), "Let feedback ring on through silence and grow past where it holds still", move |s: &mut State| {
        change::<Saturation>(s, owner, slot, "Unrestricted feedback", Gesture::Step, |m| m.unrestricted = !m.unrestricted)
    });
    let compensate = toggle("sat-compensate", "Level comp", m.compensate, TEAL(), "Turn each band down by what its drive adds, so drive changes the colour more than the loudness", move |s: &mut State| {
        change::<Saturation>(s, owner, slot, "Level compensation", Gesture::Step, |m| m.compensate = !m.compensate)
    });
    bar([os, slope, channels, linear, filter, compensate, unrestricted], [])
}

fn band_panel(s: &State, owner: Option<TrackId>, slot: usize, m: &Saturation) -> El {
    let b = Builtin::Saturation(*m);
    let global = knob_group("Global", owner, slot, &b, [4, SAT_PANS_START, 0, 1, BALANCE, 2, 3, SAT_PANS_START + 1]);
    let filter = (m.filter != SatFilter::Off).then(|| knob_group("Filter", owner, slot, &b, SAT_FILTER_START..SAT_FILTER_START + 4));
    let Some(i) = s.sat_band.filter(|&i| m.bands[i].used) else {
        return controls([fx_kit::no_band(HINT), global].into_iter().chain(filter));
    };
    let band = m.bands[i];
    let c = band_color(i);
    let pick_style = move |s: &mut State, v: SatStyle| {
        let k = SatStyle::ALL.iter().position(|x| *x == v).unwrap_or(0);
        act(s, owner, slot, i, &format!("style:{k}"));
    };
    let family = picker("sat-family", &SatFamily::ALL, SatFamily::name, band.style.family(), Some(c), move |s: &mut State, f: SatFamily| {
        let styles = f.styles();
        pick_style(s, styles[styles.len() / 2]);
    });
    let style = picker("sat-style", band.style.family().styles(), SatStyle::name, band.style, Some(c), pick_style);
    let mute = toggle("sat-band-mute", "Mute", band.mute, AMBER(), "Silence this band (M)", move |s: &mut State| act(s, owner, slot, i, "mute"));
    let head = band_head("sat", i, band, move |s: &mut State, id: &str| act(s, owner, slot, i, id), [family, style, mute], []);
    let more = SAT_MORE_START + SAT_MORE_PARAMS * i;
    let dials = fx_kit::knobs_in(owner, slot, &b, [0, 1, 2, 3, 4].map(|k| GLOBALS + PER * i + k).into_iter().chain([more + 4, more + 5]), c);
    let tone = fx_kit::knobs_in(owner, slot, &b, more..more + 4, c);
    let ring = fx_kit::knobs_in(owner, slot, &b, (6..8).map(|k| GLOBALS + PER * i + k), c);
    let curves = band.style.drawn().then(|| group("Curve", [crate::kit::segmented(&[(0usize, "A"), (1, "B")], s.sat_curve, |s: &mut State, c| s.sat_curve = c)]));
    controls([head, group("Band", dials), group("Tone", tone)].into_iter().chain(curves).chain([group("Feedback", ring), global]).chain(filter))
}

/// Band `i`'s drive, as a modulation target.
fn drive_target(i: usize) -> daw_core::modulation::ModTarget {
    daw_core::modulation::ModTarget::Param((GLOBALS + PER * i) as u16)
}

const HINT: &str = "Drop a modulation source on a band to move its drive · Double-click to split a band · drag a band up and down for drive, a crossover to move it · scroll for drive, Ctrl for mix, Alt for dynamics · hold Alt to listen to a band · right-click for its style · Tab picks a band, arrows move it";

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, m: &Saturation) -> El {
    let [w, _] = s.fx_ui.fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let selected = s.sat_band.filter(|&i| i < SAT_BANDS && m.bands[i].used);
    let shown_band = selected.unwrap_or_else(|| m.spans().0[0].0);
    let mut layers = vec![
        canvas(bands_shape(m, selected, w, h).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
        canvas(moving(m, owner, slot, w, h).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
    ];
    layers.extend(labels(m, w, h));
    let shown = display(s, "fx-display", [w, h], 18.0, f32::INFINITY, layers)
        .on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: PointerEvent, _: &mut Tx| {
            let Some(i) = read::<Saturation>(s, owner, slot).and_then(|m| m.band_at(fx_kit::x_freq(p.x, p.w))) else { return };
            s.sat_band = Some(i);
            super::modulation::connect(s, owner, slot, *d, drive_target(i));
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| wheel(s, &e, owner, slot))
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .help(HINT)
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(m) = read::<Saturation>(s, owner, slot) else { return };
            if let Some(i) = m.band_at(fx_kit::x_freq(p.x, p.w)) {
                s.sat_band = Some(i);
                menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .cursor(match s.sat_grab {
            Some(g) if g.edge => Cursor::ResizeEw,
            Some(_) => Cursor::ResizeNs,
            None => s.fx_ui.hovered("saturation").unwrap_or(Cursor::Default),
        });
    let shown = crate::cursor::hover::<State>(shown, "saturation", move |s, p| match read::<Saturation>(s, owner, slot).and_then(|m| hit(&m, p.x, p.w)) {
        Some((_, true)) => Cursor::ResizeEw,
        Some(_) => Cursor::ResizeNs,
        None => Cursor::Default,
    });
    let style = m.bands[shown_band].style;
    if style.drawn() {
        let drawing = s.sat_curve.min(1);
        let pad = well("fx-transfer", h)
            .w(h)
            .child(canvas(drawn_shape(m, drawing, h, band_color(shown_band)).view_box(h, h)).absolute(0.0, 0.0).size(h, h))
            .child(text(format!("{} · curve {}", style.name(), ["A", "B"][drawing])).font(SCALE).color(GHOST()).absolute(8.0, 4.0))
            .cursor(Cursor::Crosshair)
            .help("Draw the curve: A sounds with no drive, B at full drive and the drive blends them")
            .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| draw(s, d, owner, slot, h));
        let top = row().gap(12.0).child(pad).child(shown.grow(1.0).min_w(0.0));
        return editor(s, owner, slot, top, sat_bar(owner, slot, m), band_panel(s, owner, slot, m));
    }
    let curve = well("fx-transfer", h)
        .w(h)
        .child(canvas(curve_shape(m, shown_band, h).view_box(h, h)).absolute(0.0, 0.0).size(h, h))
        .child(text(m.bands[shown_band].style.name()).font(SCALE).color(GHOST()).absolute(8.0, 4.0))
        .cursor(Cursor::ResizeNs)
        .help("The selected band's curve: drag up and down for its drive")
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(m) = read::<Saturation>(s, owner, slot) else { return };
            let i = shown_band;
            match d.phase {
                Phase::Down => {
                    s.sat_grab = Some(SatGrab { band: i, edge: false, start: m.bands[i].drive_db });
                    change::<Saturation>(s, owner, slot, "Band drive", Gesture::Begin, |_| {});
                }
                Phase::Move => {
                    let Some(g) = s.sat_grab else { return };
                    let to = (g.start - d.dy * 0.2).clamp(LOWEST, HIGHEST);
                    change::<Saturation>(s, owner, slot, "Band drive", Gesture::Update, |m| m.bands[i].drive_db = to);
                }
                Phase::Up => {
                    if s.sat_grab.take().is_some() {
                        change::<Saturation>(s, owner, slot, "Band drive", if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
                    }
                }
            }
        });
    let top = row().gap(12.0).child(curve).child(shown.grow(1.0).min_w(0.0));
    editor(s, owner, slot, top, sat_bar(owner, slot, m), band_panel(s, owner, slot, m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::Mods;

    #[test]
    fn keys_pick_drive_and_delete_bands() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Saturation");
        change::<Saturation>(&mut s, id, 0, "Split", Gesture::Step, |m| {
            m.add(500.0);
            m.add(4000.0);
        });
        let press = |s: &mut State, key: Key| super::key(s, &KeyEvent { key, mods: Mods::default() }, id, 0);
        assert!(press(&mut s, Key::Tab));
        assert_eq!(s.sat_band, Some(0), "the lowest band first");
        press(&mut s, Key::Tab);
        let i = s.sat_band.unwrap();
        let before = read::<Saturation>(&s, id, 0).unwrap().bands[i];
        press(&mut s, Key::Up);
        press(&mut s, Key::Right);
        let after = read::<Saturation>(&s, id, 0).unwrap().bands[i];
        assert_eq!(after.drive_db, before.drive_db + 1.0);
        assert!(after.low > before.low);
        press(&mut s, Key::Delete);
        let m = read::<Saturation>(&s, id, 0).unwrap();
        assert_eq!(m.spans().1, 2);
        assert_eq!(s.sat_band, None);
    }

    #[test]
    fn a_band_handle_modulates_that_band_drive() {
        let m = Saturation::default();
        for i in 0..SAT_BANDS {
            let daw_core::modulation::ModTarget::Param(k) = drive_target(i) else { panic!() };
            assert_eq!(Builtin::Saturation(m).params()[k as usize].name, format!("Band {} Drive", i + 1));
        }
    }
}
