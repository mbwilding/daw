//! The delay's editor: the echoes of both lines laid out in time with their taps, beside the
//! loop's filters over the spectrum, and cards for the time, feedback, loop effects and taps.

use super::fx_kit::{self, change, circle, controls, display_h, editor, group, knobs_in, picker, read, ring, toggle, under};
use super::fx_kit::ModDrops;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, DELAY_FILTER_START, DELAY_FILTERS, DELAY_SLOPES, DELAY_TAP_START, Delay, EchoShape, FilterStyle, Reading, Routing, TAPS};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

const PAD: f32 = 14.0;
const TOP: f32 = 22.0;
const FLOOR: f32 = -48.0;
const HIT: f32 = 12.0;
const GAP: f32 = 8.0;
const DB: f32 = 24.0;

/// What a drag on the display holds.
#[derive(Clone, Copy, Debug)]
pub struct DelayGrab {
    what: Handle,
    start: Delay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Echo,
    Feedback,
    Spread,
    Tap(usize),
    Filter(usize),
}

fn db(v: f32) -> f32 {
    20.0 * v.abs().max(1e-6).log10()
}

fn widths(w: f32) -> (f32, f32) {
    let echoes = ((w - GAP) * 0.58).floor();
    (echoes, (w - GAP - echoes).max(80.0))
}

/// How many seconds the echo view spans: enough for several of the longer line's echoes.
fn span(secs: [f32; 2]) -> f32 {
    (secs[0].max(secs[1]) * 4.5).max(0.2)
}

fn t_x(t: f32, span: f32, w: f32) -> f32 {
    PAD + t / span * (w - 2.0 * PAD).max(1.0)
}

fn x_t(x: f32, span: f32, w: f32) -> f32 {
    (x - PAD) / (w - 2.0 * PAD).max(1.0) * span
}

/// How far from the centre line a level reaches, up for the left line and down for the right.
fn reach(v: f32, h: f32) -> f32 {
    (1.0 - db(v) / FLOOR).clamp(0.0, 1.0) * (h / 2.0 - TOP)
}

fn level_at(dy: f32, h: f32) -> f32 {
    let t = (dy / (h / 2.0 - TOP)).clamp(0.0, 1.0);
    10f32.powf((1.0 - t) * FLOOR / 20.0)
}

/// Each echo of each side: its time, its level and whether it's on the right.
fn echoes(d: &Delay, secs: [f32; 2], span: f32) -> Vec<(f32, f32, bool)> {
    let fb = d.feedback.min(1.5);
    let pan = [1.0 - d.feedback_pan.max(0.0), 1.0 + d.feedback_pan.min(0.0)];
    let mut out = Vec::new();
    if d.ping_pong {
        let first = d.start_right as usize;
        let (mut t, mut v, mut side) = (0.0, d.mix, first);
        for _ in 0..64 {
            t += secs[side];
            if t > span || db(v) < FLOOR {
                break;
            }
            out.push((t, v, side == 1));
            v *= fb * pan[side];
            side ^= 1;
        }
        return out;
    }
    for side in 0..2 {
        let mut v = d.mix;
        for n in 1..64 {
            let t = n as f32 * secs[side];
            if t > span || db(v) < FLOOR {
                break;
            }
            out.push((t, v, side == 1));
            v *= fb * pan[side];
        }
    }
    out
}

fn tap_gains(pan: f32) -> [f32; 2] {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    [a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2]
}

fn handles(d: &Delay, bpm: f32, [w, h]: [f32; 2]) -> Vec<(Handle, [f32; 2])> {
    let secs = d.seconds(bpm);
    let span = span(secs);
    let mid = h / 2.0;
    let list = echoes(d, secs, span);
    let mut out = Vec::new();
    let mut left = list.iter().filter(|e| !e.2);
    if let Some(&(t, v, _)) = left.next() {
        out.push((Handle::Echo, [t_x(t, span, w), mid - reach(v, h)]));
    }
    if let Some(&(t, v, _)) = left.next() {
        out.push((Handle::Feedback, [t_x(t, span, w), mid - reach(v, h)]));
    }
    if let Some(&(t, v, _)) = list.iter().find(|e| e.2) {
        out.push((Handle::Spread, [t_x(t, span, w), mid + reach(v, h)]));
    }
    for (i, tap) in d.taps.iter().enumerate().filter(|(_, t)| t.used) {
        let v = 10f32.powf(tap.level_db / 20.0) * d.mix;
        out.push((Handle::Tap(i), [t_x(tap.time * secs[0], span, w), mid - reach(v * tap_gains(tap.pan)[0], h)]));
    }
    out
}

fn nearest(list: &[(Handle, [f32; 2])], at: [f32; 2]) -> Option<Handle> {
    list.iter().map(|(k, p)| (*k, (p[0] - at[0]).hypot(p[1] - at[1]))).filter(|(_, d)| *d <= HIT * 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(k, _)| k)
}

fn echo_shape(d: &Delay, bpm: f32, chosen: Option<usize>, [w, h]: [f32; 2]) -> Shape {
    let secs = d.seconds(bpm);
    let span = span(secs);
    let mid = h / 2.0;
    let mut sh = Shape::new();
    let beat = 60.0 / bpm.max(1.0);
    let mut k = 0;
    while k as f32 * beat <= span && k < 256 {
        sh = sh.rect([t_x(k as f32 * beat, span, w), TOP - 6.0, 1.0, h - 2.0 * TOP + 12.0], fg(if k % 4 == 0 { 0.07 } else { 0.03 }));
        k += 1;
    }
    for v in [-12.0, -24.0, -36.0] {
        let r = (1.0 - v / FLOOR) * (mid - TOP);
        sh = sh.rect([PAD, mid - r, w - 2.0 * PAD, 1.0], fg(0.03)).rect([PAD, mid + r, w - 2.0 * PAD, 1.0], fg(0.03));
    }
    sh = sh.rect([PAD, mid, w - 2.0 * PAD, 1.0], fg(0.12));
    let dry = reach(1.0 - d.mix, h);
    sh = sh.rounded_rect([t_x(0.0, span, w) - 3.0, mid - dry, 6.0, 2.0 * dry], 3.0, fg(0.3));
    for (n, &(t, v, right)) in echoes(d, secs, span).iter().enumerate() {
        let r = reach(v, h).max(1.0);
        let fade = 1.0 - (n as f32 * 0.02).min(0.5);
        let c = if !d.main_on {
            fg(0.25)
        } else if right {
            VIOLET()
        } else {
            CYAN()
        };
        let y = if right { mid } else { mid - r };
        sh = sh.rounded_rect([t_x(t, span, w) - 3.0, y, 6.0, r], 3.0, c.alpha(fade));
    }
    for (i, tap) in d.taps.iter().enumerate().filter(|(_, t)| t.used) {
        let level = 10f32.powf(tap.level_db / 20.0) * d.mix;
        let g = tap_gains(tap.pan);
        let c = if tap.on { AMBER() } else { fg(0.3) };
        let c = if chosen == Some(i) { c } else { c.alpha(0.7) };
        for side in 0..2 {
            let r = reach(level * g[side], h).max(1.0);
            let x = t_x(tap.time * secs[side], span, w);
            sh = sh.rounded_rect([x - 2.0, if side == 0 { mid - r } else { mid }, 4.0, r], 2.0, c);
        }
    }
    for (k, p) in handles(d, bpm, [w, h]) {
        let c = match k {
            Handle::Echo => CYAN(),
            Handle::Spread => VIOLET(),
            Handle::Tap(_) => AMBER(),
            _ => TEXT(),
        };
        sh = circle(sh, p, 5.0, c);
        let picked = matches!(k, Handle::Tap(i) if chosen == Some(i));
        sh = ring(sh, p, 8.5, if picked { 2.0 } else { 1.5 }, TEXT().alpha(if picked { 0.9 } else { 0.5 }));
    }
    sh
}

fn gain_y(g: f32, h: f32) -> f32 {
    h / 2.0 - g / DB * (h / 2.0)
}

/// Where a filter's dot sits: gain for the shapes with gain, resonance for the others.
fn filter_dot(f: &daw_core::fx::EchoFilter, [w, h]: [f32; 2]) -> [f32; 2] {
    let y = if f.shape.has_gain() { f.gain_db } else { (20.0 * (f.q / 0.707).log10()).clamp(-DB, DB) };
    [fx_kit::freq_x(f.freq, w), gain_y(y, h)]
}

fn filter_hit(d: &Delay, at: [f32; 2], size: [f32; 2]) -> Option<usize> {
    d.filters.iter().enumerate().filter(|(_, f)| f.used).map(|(i, f)| (i, filter_dot(f, size))).map(|(i, p)| (i, (p[0] - at[0]).hypot(p[1] - at[1]))).filter(|(_, d)| *d <= HIT * 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

fn filter_shape(d: &Delay, rate: f32, chosen: Option<usize>, [w, h]: [f32; 2]) -> Shape {
    let freqs: Vec<f32> = (0..=160).map(|k| fx_kit::x_freq(k as f32 / 160.0 * w, w)).collect();
    let mut sh = Shape::new();
    for (i, f) in d.filters.iter().enumerate().filter(|(_, f)| f.used && f.on) {
        let line: Vec<[f32; 2]> = daw_dsp::echo_filter_response(f, rate, &freqs).iter().zip(&freqs).map(|(g, &fr)| [fx_kit::freq_x(fr, w), gain_y(g.clamp(-DB * 1.5, DB), h)]).collect();
        let c = fx_kit::band_color(i);
        if chosen == Some(i) {
            sh = under(sh, &line, h / 2.0, c.alpha(0.12));
        }
        sh = sh.stroke(line, 1.0, c.alpha(0.5));
    }
    let line = |g: Vec<f32>| -> Vec<[f32; 2]> { g.iter().zip(&freqs).map(|(g, &fr)| [fx_kit::freq_x(fr, w), gain_y(g.clamp(-DB * 1.5, DB), h)]).collect() };
    let split = d.routing == Routing::PerChannel || d.filters.iter().any(|f| f.used && f.on && f.pan.abs() > 1e-3);
    if split {
        let colors = if d.mid_side { [TEAL(), AMBER()] } else { [CYAN(), VIOLET()] };
        for (side, c) in colors.into_iter().enumerate() {
            sh = sh.stroke(line(daw_dsp::echo_side_response(d, rate, &freqs, side)), 1.0, c.alpha(0.8));
        }
    }
    sh = sh.stroke(line(daw_dsp::echo_response(d, rate, &freqs)), 2.0, TEXT());
    for (i, f) in d.filters.iter().enumerate().filter(|(_, f)| f.used) {
        let p = filter_dot(f, [w, h]);
        let c = if f.on { fx_kit::band_color(i) } else { fg(0.3) };
        sh = circle(sh, p, 6.0, c);
        if chosen == Some(i) {
            sh = ring(sh, p, 9.5, 2.0, TEXT().alpha(0.9));
        }
    }
    sh
}

fn bpm(s: &State) -> f32 {
    s.project.tempo.bpm as f32
}

fn echo_drag(s: &mut State, dr: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(d) = read::<Delay>(s, owner, slot) else { return };
    let size = [dr.w, dr.h];
    let tempo = bpm(s);
    match dr.phase {
        Phase::Down if crate::kit::double(dr.clicks) => {
            s.delay_grab = None;
            let secs = d.seconds(tempo);
            let t = (x_t(dr.x, span(secs), dr.w) / secs[0]).clamp(0.0, 1.0);
            let mut next = d;
            if let Some(i) = next.add_tap(t) {
                s.delay_tap = Some(i);
                change::<Delay>(s, owner, slot, "Add tap", Gesture::Step, |x| *x = next);
            }
        }
        Phase::Down => match nearest(&handles(&d, tempo, size), [dr.x, dr.y]) {
            Some(what) => {
                if let Handle::Tap(i) = what {
                    s.delay_tap = Some(i);
                }
                s.delay_grab = Some(DelayGrab { what, start: d });
                change::<Delay>(s, owner, slot, "Delay", Gesture::Begin, |_| {});
            }
            None => s.delay_tap = None,
        },
        Phase::Move => {
            let Some(g) = s.delay_grab else { return };
            let fine = tx.mods().shift;
            let k = if fine { 0.15 } else { 1.0 };
            let start = g.start;
            let secs = start.seconds(tempo);
            let span = span(secs);
            let Some(&(_, [x, y])) = handles(&start, tempo, size).iter().find(|(h, _)| *h == g.what) else { return };
            let (x, y) = (x + dr.dx * k, y + dr.dy * k);
            let mid = dr.h / 2.0;
            change::<Delay>(s, owner, slot, "Delay", Gesture::Update, |d| {
                *d = start;
                match g.what {
                    Handle::Echo => {
                        let t = x_t(x, span, dr.w).max(0.005);
                        if d.sync {
                            let beats = t * tempo / 60.0 / d.offset;
                            d.beats = if fine { beats } else { (beats / 0.125).round().max(1.0) * 0.125 }.clamp(0.0625, 16.0);
                        } else {
                            d.time_ms = (t * 1000.0).clamp(5.0, 4000.0);
                        }
                        d.mix = level_at(mid - y, dr.h).clamp(0.0, 1.0);
                    }
                    Handle::Feedback if start.mix > 0.0 => {
                        let pan = 1.0 - start.feedback_pan.max(0.0);
                        d.feedback = (level_at(mid - y, dr.h) / start.mix / pan.max(0.05)).clamp(0.0, 1.5);
                    }
                    Handle::Spread => {
                        let t = x_t(x, span, dr.w);
                        let first = if start.ping_pong && !start.start_right { secs[0] } else { 0.0 };
                        d.spread = ((t - first) / secs[0]).clamp(0.25, 4.0);
                    }
                    Handle::Tap(i) => {
                        let tap = &mut d.taps[i];
                        tap.time = (x_t(x, span, dr.w) / secs[0]).clamp(0.0, 1.0);
                        let g = tap_gains(tap.pan)[0].max(0.05);
                        tap.level_db = db(level_at(mid - y, dr.h) / start.mix.max(1e-3) / g).clamp(-60.0, 6.0);
                    }
                    _ => {}
                }
            });
        }
        Phase::Up => {
            if s.delay_grab.take().is_some() {
                change::<Delay>(s, owner, slot, "Delay", if dr.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn filter_drag(s: &mut State, dr: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(d) = read::<Delay>(s, owner, slot) else { return };
    let size = [dr.w, dr.h];
    match dr.phase {
        Phase::Down if crate::kit::double(dr.clicks) => {
            s.delay_grab = None;
            let freq = fx_kit::x_freq(dr.x, dr.w);
            let shape = if freq < 300.0 {
                EchoShape::HighPass
            } else if freq > 3000.0 {
                EchoShape::LowPass
            } else {
                EchoShape::Bell
            };
            let mut next = d;
            if let Some(i) = next.add_filter(shape, freq) {
                s.delay_filter = Some(i);
                change::<Delay>(s, owner, slot, "Add filter", Gesture::Step, |x| *x = next);
            }
        }
        Phase::Down => match filter_hit(&d, [dr.x, dr.y], size) {
            Some(i) => {
                s.delay_filter = Some(i);
                s.delay_grab = Some(DelayGrab { what: Handle::Filter(i), start: d });
                change::<Delay>(s, owner, slot, "Delay filter", Gesture::Begin, |_| {});
            }
            None => s.delay_filter = None,
        },
        Phase::Move => {
            let Some(DelayGrab { what: Handle::Filter(i), start }) = s.delay_grab else { return };
            let k = if tx.mods().shift { 0.15 } else { 1.0 };
            let [x, y] = filter_dot(&start.filters[i], size);
            let (x, y) = (x + dr.dx * k, y + dr.dy * k);
            let v = ((dr.h / 2.0 - y) / (dr.h / 2.0) * DB).clamp(-DB, DB);
            change::<Delay>(s, owner, slot, "Delay filter", Gesture::Update, |d| {
                *d = start;
                let f = &mut d.filters[i];
                f.freq = fx_kit::x_freq(x, dr.w).clamp(20.0, 20_000.0);
                if f.shape.has_gain() {
                    f.gain_db = v;
                } else if f.shape != EchoShape::Notch {
                    f.q = (0.707 * 10f32.powf(v / 20.0)).clamp(0.1, 18.0);
                }
            });
        }
        Phase::Up => {
            if s.delay_grab.take().is_some() {
                change::<Delay>(s, owner, slot, "Delay filter", if dr.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

fn filter_menu(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(d) = read::<Delay>(s, owner, slot) else { return };
    let f = d.filters[i];
    let shapes = EchoShape::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, sh)| m.item(PopupItem::new(format!("shape:{k}"), sh.name()).checked(f.shape == *sh)));
    let styles = FilterStyle::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, st)| m.item(PopupItem::new(format!("style:{k}"), st.name()).checked(f.style == *st)));
    let mut menu = PopupMenu::new().submenu("Shape", shapes);
    if f.shape.styled() {
        menu = menu.submenu("Style", styles);
    }
    if sloped(f.shape) {
        let slopes = DELAY_SLOPES.iter().enumerate().fold(PopupMenu::new(), |m, (k, sl)| m.item(PopupItem::new(format!("slope:{k}"), slope_name(*sl)).checked(f.slope == *sl)));
        menu = menu.submenu("Slope", slopes);
    }
    let menu = menu.separator().item(PopupItem::new("toggle", if f.on { "Disable filter" } else { "Enable filter" })).item(PopupItem::new("delete", "Delete filter"));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        let Some(id) = picked else { return };
        filter_act(s, owner, slot, i, id);
    });
}

fn filter_act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    if let Some(k) = id.strip_prefix("shape:").and_then(|k| k.parse::<usize>().ok()) {
        return change::<Delay>(s, owner, slot, "Filter shape", Gesture::Step, |d| d.filters[i].shape = EchoShape::ALL[k.min(EchoShape::ALL.len() - 1)]);
    }
    if let Some(k) = id.strip_prefix("style:").and_then(|k| k.parse::<usize>().ok()) {
        return change::<Delay>(s, owner, slot, "Filter style", Gesture::Step, |d| d.filters[i].style = FilterStyle::ALL[k.min(FilterStyle::ALL.len() - 1)]);
    }
    if let Some(k) = id.strip_prefix("slope:").and_then(|k| k.parse::<usize>().ok()) {
        return change::<Delay>(s, owner, slot, "Filter slope", Gesture::Step, |d| d.filters[i].slope = DELAY_SLOPES[k.min(DELAY_SLOPES.len() - 1)]);
    }
    match id {
        "toggle" => change::<Delay>(s, owner, slot, "Filter on", Gesture::Step, |d| d.filters[i].on = !d.filters[i].on),
        "delete" => {
            change::<Delay>(s, owner, slot, "Delete filter", Gesture::Step, |d| d.filters[i] = Default::default());
            s.delay_filter = None;
        }
        _ => {}
    }
}

/// Whether a shape takes a slope: the low and high pass.
fn sloped(shape: EchoShape) -> bool {
    matches!(shape, EchoShape::LowPass | EchoShape::HighPass)
}

fn slope_name(v: u8) -> &'static str {
    match v {
        6 => "6 dB/oct",
        24 => "24 dB/oct",
        _ => "12 dB/oct",
    }
}

fn key(s: &mut State, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    if !matches!(k.key, Key::Delete | Key::Backspace) {
        return false;
    }
    if let Some(i) = s.delay_tap.take() {
        change::<Delay>(s, owner, slot, "Delete tap", Gesture::Step, |d| d.taps[i] = Default::default());
        return true;
    }
    if let Some(i) = s.delay_filter.take() {
        change::<Delay>(s, owner, slot, "Delete filter", Gesture::Step, |d| d.filters[i] = Default::default());
        return true;
    }
    false
}

fn filter_wheel(s: &mut State, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(i) = s.delay_filter else { return false };
    let by = (e.dy * if e.mods.shift { 0.002 } else { 0.01 }).exp();
    change::<Delay>(s, owner, slot, "Filter Q", Gesture::Step, |d| d.filters[i].q = (d.filters[i].q * by).clamp(0.1, 18.0));
    true
}

/// Note a press of the tap button, and set the time from the last few presses.
fn tap_tempo(s: &mut State, owner: Option<TrackId>, slot: usize) {
    let now = std::time::Instant::now();
    if s.delay_tapped.back().is_some_and(|t| now.duration_since(*t).as_secs_f32() > 2.0) {
        s.delay_tapped.clear();
    }
    s.delay_tapped.push_back(now);
    if s.delay_tapped.len() > 5 {
        s.delay_tapped.pop_front();
    }
    let n = s.delay_tapped.len();
    if n < 2 {
        return;
    }
    let every = s.delay_tapped[n - 1].duration_since(s.delay_tapped[0]).as_secs_f32() / (n - 1) as f32;
    let tempo = bpm(s);
    change::<Delay>(s, owner, slot, "Tap tempo", Gesture::Step, |d| {
        if d.sync {
            d.beats = (every * tempo / 60.0 / d.offset).clamp(0.0625, 16.0);
        } else {
            d.time_ms = (every * 1000.0).clamp(5.0, 4000.0);
        }
    });
}

fn set_taps(s: &mut State, owner: Option<TrackId>, slot: usize, how: &str) {
    change::<Delay>(s, owner, slot, "Taps", Gesture::Step, |d| {
        let n = d.taps.iter().filter(|t| t.used).count().clamp(2, TAPS);
        match how {
            "even" => d.even_taps(if d.taps.iter().any(|t| t.used) { n } else { 4 }),
            "ramp" | "fall" => {
                d.even_taps(n.max(4));
                let k = d.taps.iter().filter(|t| t.used).count();
                for (j, t) in d.taps.iter_mut().filter(|t| t.used).enumerate() {
                    let rise = (j + 1) as f32 / k as f32;
                    t.level_db = -30.0 + 30.0 * if how == "ramp" { rise } else { 1.0 - rise + 1.0 / k as f32 };
                }
            }
            "centre" => d.taps.iter_mut().for_each(|t| t.pan = 0.0),
            "random" => {
                let mut seed = 0x9e37_79b9u32 ^ (n as u32 * 2_654_435_761);
                let mut next = || {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as f32 / u32::MAX as f32
                };
                d.even_taps(n.max(4));
                for t in d.taps.iter_mut().filter(|t| t.used) {
                    t.time = 0.05 + 0.9 * next();
                    t.level_db = -24.0 + 24.0 * next();
                    t.pan = next() * 2.0 - 1.0;
                }
            }
            _ => d.taps = [Default::default(); TAPS],
        }
    });
    s.delay_tap = None;
}

fn time_card(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let sync = toggle(&format!("delay-sync-{slot}"), "Sync", d.sync, CYAN(), "Follow the tempo", move |s: &mut State| change::<Delay>(s, owner, slot, "Delay sync", Gesture::Step, |d| d.sync = !d.sync));
    let reading = picker(&format!("delay-reading-{slot}"), &Reading::ALL, Reading::name, d.reading, None, move |s: &mut State, v| change::<Delay>(s, owner, slot, "Delay reading", Gesture::Step, |d| d.reading = v));
    let tap = fx_kit::action(&format!("delay-tap-{slot}"), "Tap", "Press in time to set the delay", 92.0).on_press(move |s: &mut State| tap_tempo(s, owner, slot));
    let link = toggle(&format!("delay-link-{slot}"), "Link", d.link, CYAN(), "The right side follows the left by the spread, or keeps its own time", move |s: &mut State| change::<Delay>(s, owner, slot, "Delay link", Gesture::Step, |d| d.link = !d.link));
    let _ = s;
    let dials: &[usize] = match (d.sync, d.link) {
        (true, true) => &[0, 2, 3],
        (false, true) => &[1, 3],
        (true, false) => &[0, 2, 16, 18],
        (false, false) => &[1, 17],
    };
    let switches = row().gap(5.0).child(col().gap(5.0).child(sync).child(link)).child(col().gap(5.0).child(reading).child(tap));
    group("Time", std::iter::once(switches).chain(knobs_in(owner, slot, b, dials.iter().copied(), CYAN())))
}

fn delay_bar(owner: Option<TrackId>, slot: usize, d: &Delay) -> El {
    let flip = |key: &str, label: &'static str, on: bool, help: &str, f: fn(&mut Delay)| toggle(&format!("delay-{key}-{slot}"), label, on, TEAL(), help, move |s: &mut State| change::<Delay>(s, owner, slot, label, Gesture::Step, f));
    fx_kit::bar(
        [
            flip("tapdelay", "Tap then delay", d.tap_delay, "The taps play first and feed the delay, which echoes them", |d| d.tap_delay = !d.tap_delay),
            flip("hq", "High quality", d.high_quality, "Read between samples smoothly; off reads them straight for a grainier sound", |d| d.high_quality = !d.high_quality),
            flip("ms", "Mid/side", d.mid_side, "The lines carry mid and side rather than left and right", |d| d.mid_side = !d.mid_side),
            flip("mute", "Auto mute", d.auto_mute, "Quieten a loop that rings by itself once the input has been silent a second", |d| d.auto_mute = !d.auto_mute),
        ],
        [],
    )
}

fn feedback_card(owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let flip = |key: &str, label: &str, on: bool, help: &str, f: fn(&mut Delay)| toggle(&format!("delay-{key}-{slot}"), label, on, CYAN(), help, move |s: &mut State| change::<Delay>(s, owner, slot, "Delay", Gesture::Step, f));
    let left = col()
        .gap(5.0)
        .child(flip("ping", "Ping pong", d.ping_pong, "Echoes go left and right in turn", |d| d.ping_pong = !d.ping_pong))
        .child(flip("start", "Start right", d.start_right, "Ping pong starts on the right", |d| d.start_right = !d.start_right))
        .child(flip("freeze", "Freeze", d.frozen(), "Hold what's in the loop and take nothing new · drop a modulation source here to move it", |d| d.freeze = if d.frozen() { 0.0 } else { 1.0 }).mod_drops::<State>(owner, slot, |b, _, _| fx_kit::param_named(b, "Freeze")));
    let right = col()
        .gap(5.0)
        .child(flip("inv-l", "Invert L", d.invert_left, "Flip the left feedback's polarity", |d| d.invert_left = !d.invert_left))
        .child(flip("inv-r", "Invert R", d.invert_right, "Flip the right feedback's polarity", |d| d.invert_right = !d.invert_right));
    group("Feedback", [left, right].into_iter().chain(knobs_in(owner, slot, b, [4, 5, 6], CYAN())))
}

/// The loop's effects, each switched on apart from its amount.
fn loop_card(owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let flip = |key: &str, label: &'static str, on: bool, help: &str, f: fn(&mut Delay)| toggle(&format!("delay-{key}-{slot}"), label, on, TEAL(), help, move |s: &mut State| change::<Delay>(s, owner, slot, label, Gesture::Step, f));
    let switches = col()
        .gap(5.0)
        .child(row().gap(5.0).child(flip("drive-on", "Drive", d.drive_on, "Saturate what goes into the lines", |d| d.drive_on = !d.drive_on)).child(flip("lofi-on", "Lo-fi", d.lofi_on, "Fewer samples and bits in the lines", |d| d.lofi_on = !d.lofi_on)))
        .child(row().gap(5.0).child(flip("diffuse-on", "Diffuse", d.diffuse_on, "Blur each echo into the next", |d| d.diffuse_on = !d.diffuse_on)).child(flip("dyn-on", "Dynamics", d.dynamics_on, "Gate below the middle, compress above it", |d| d.dynamics_on = !d.dynamics_on)));
    group("Loop", std::iter::once(switches).chain(knobs_in(owner, slot, b, [9, 10, 11, 12], TEAL())))
}

fn pitch_card(owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let on = toggle(&format!("delay-pitch-on-{slot}"), "On", d.pitch_on, VIOLET(), "Shift the echoes' pitch; the shortest delay becomes 45 ms", move |s: &mut State| change::<Delay>(s, owner, slot, "Pitch on", Gesture::Step, |d| d.pitch_on = !d.pitch_on));
    let mirror = toggle(&format!("delay-mirror-{slot}"), "Mirror", d.mirror, VIOLET(), "The right side shifts the other way", move |s: &mut State| change::<Delay>(s, owner, slot, "Pitch mirror", Gesture::Step, |d| d.mirror = !d.mirror));
    let in_loop = toggle(&format!("delay-inloop-{slot}"), "In loop", d.pitch_in_loop, VIOLET(), "Shift again each pass, or once after the loop", move |s: &mut State| change::<Delay>(s, owner, slot, "Pitch in loop", Gesture::Step, |d| d.pitch_in_loop = !d.pitch_in_loop));
    group("Pitch", std::iter::once(col().gap(5.0).child(on).child(mirror).child(in_loop)).chain(knobs_in(owner, slot, b, [13], VIOLET())))
}

fn taps_card(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let act = |how: &'static str, label: &str, help: &str| fx_kit::action(&format!("delay-taps-{how}-{slot}"), label, help, 72.0).on_press(move |s: &mut State| set_taps(s, owner, slot, how));
    let actions = col()
        .gap(5.0)
        .child(row().gap(5.0).child(act("even", "Even", "Space the taps evenly")).child(act("ramp", "Ramp up", "Even taps rising to the echo")).child(act("fall", "Ramp down", "Even taps falling to the echo")))
        .child(row().gap(5.0).child(act("random", "Random", "Scatter the taps")).child(act("centre", "Centre", "Put every tap in the middle")).child(act("clear", "Clear", "Remove every tap")))
        .child(row().gap(5.0).center_y().child(fx_kit::hint("Tap patterns")).child(super::fx_chrome::part_button(owner, slot, daw_core::preset::Part::DelayTaps, 0)));
    let chosen = s.delay_tap.filter(|&i| i < TAPS && d.taps[i].used);
    let Some(i) = chosen else {
        let main = toggle(&format!("delay-main-on-{slot}"), "Main echo", d.main_on, CYAN(), "Play the main echo at the delay time, beside the taps", move |s: &mut State| change::<Delay>(s, owner, slot, "Main echo", Gesture::Step, |d| d.main_on = !d.main_on));
        return group("Taps", [actions, col().gap(5.0).child(main).child(fx_kit::hint("Double-click the echoes to add a tap").max_w(150.0))].into_iter().chain(knobs_in(owner, slot, b, [22, 23], CYAN())));
    };
    let tap = d.taps[i];
    let on = toggle(&format!("delay-tap-on-{slot}"), "On", tap.on, AMBER(), "Turn this tap on or off", move |s: &mut State| change::<Delay>(s, owner, slot, "Tap on", Gesture::Step, |d| d.taps[i].on = !d.taps[i].on));
    let remove = fx_kit::action(&format!("delay-tap-remove-{slot}"), "Remove", "Remove this tap", 92.0).on_press(move |s: &mut State| {
        change::<Delay>(s, owner, slot, "Delete tap", Gesture::Step, |d| d.taps[i] = Default::default());
        s.delay_tap = None;
    });
    group(&format!("Tap {}", i + 1), [actions, col().gap(5.0).child(on).child(remove)].into_iter().chain(knobs_in(owner, slot, b, (0..3).map(|k| DELAY_TAP_START + 3 * i + k), AMBER())))
}

fn filter_card(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin, d: &Delay) -> El {
    let routing = picker(&format!("delay-routing-{slot}"), &Routing::ALL, Routing::name, d.routing, None, move |s: &mut State, v| change::<Delay>(s, owner, slot, "Filter routing", Gesture::Step, |d| d.routing = v));
    let chosen = s.delay_filter.filter(|&i| i < DELAY_FILTERS && d.filters[i].used);
    let Some(i) = chosen else {
        return group("Filters", [routing, fx_kit::hint("Double-click the filters to add one").max_w(180.0)]);
    };
    let f = d.filters[i];
    let c = fx_kit::band_color(i);
    let shape = picker(&format!("delay-shape-{slot}"), &EchoShape::ALL, EchoShape::name, f.shape, Some(c), move |s: &mut State, v| change::<Delay>(s, owner, slot, "Filter shape", Gesture::Step, |d| d.filters[i].shape = v));
    let mut pick = col().gap(5.0).child(shape);
    if f.shape.styled() {
        pick = pick.child(picker(&format!("delay-style-{slot}"), &FilterStyle::ALL, FilterStyle::name, f.style, Some(c), move |s: &mut State, v| change::<Delay>(s, owner, slot, "Filter style", Gesture::Step, |d| d.filters[i].style = v)));
    }
    if sloped(f.shape) {
        pick = pick.child(picker(&format!("delay-slope-{slot}"), &DELAY_SLOPES, slope_name, f.slope, None, move |s: &mut State, v| change::<Delay>(s, owner, slot, "Filter slope", Gesture::Step, |d| d.filters[i].slope = v)));
    }
    let pick = pick.child(routing);
    let on = toggle(&format!("delay-filter-on-{slot}"), "On", f.on, c, "Turn this filter on or off", move |s: &mut State| change::<Delay>(s, owner, slot, "Filter on", Gesture::Step, |d| d.filters[i].on = !d.filters[i].on));
    let remove = fx_kit::action(&format!("delay-filter-remove-{slot}"), "Remove", "Remove this filter", 92.0).on_press(move |s: &mut State| {
        change::<Delay>(s, owner, slot, "Delete filter", Gesture::Step, |d| d.filters[i] = Default::default());
        s.delay_filter = None;
    });
    let dials: Vec<usize> = [0, 1, 2, 3].into_iter().filter(|&k| k != 1 || f.shape.has_gain()).map(|k| DELAY_FILTER_START + 4 * i + k).collect();
    group(&format!("Filter {}", i + 1), [pick, col().gap(5.0).child(on).child(remove)].into_iter().chain(knobs_in(owner, slot, b, dials, c)))
}

const HINT: &str = "Drag the first echo for time and mix, the second for feedback, the first violet echo to set the right side apart · double-click to add a tap · Delete removes the selected tap";
const FILTER_HINT: &str = "Double-click to add a filter · drag a dot for frequency and gain or resonance · scroll for Q · right-click for its shape and style";

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, d: &Delay) -> El {
    s.fx_ui.fx_lives.graph.set([0.0, -60.0, 0.0]);
    let Some(b) = s.chain(owner).get(slot).and_then(|f| f.builtin) else { return el() };
    let [w, _] = s.fx_ui.fx_lives.size.get();
    let h = display_h(s);
    let (ew, fw) = widths(w.max(300.0));
    let tempo = bpm(s);
    let chosen_tap = s.delay_tap.filter(|&i| i < TAPS && d.taps[i].used);
    let chosen_filter = s.delay_filter.filter(|&i| i < DELAY_FILTERS && d.filters[i].used);
    let secs = d.seconds(tempo);
    let time = if d.sync { b.params()[0].format(d.beats) } else { b.params()[1].format(d.time_ms) };
    let mut caption = format!("{time} · {:.0} ms left, {:.0} ms right · feedback {:.0}%", secs[0] * 1000.0, secs[1] * 1000.0, d.feedback * 100.0);
    if d.frozen() {
        caption.push_str(" · frozen");
    }
    let echo_panel = el()
        .key("delay-echoes")
        .w(ew)
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(canvas(echo_shape(d, tempo, chosen_tap, [ew, h]).view_box(ew, h)).absolute(0.0, 0.0).size(ew, h))
        .child(text(caption).font(SCALE).color(TEXT_2()).absolute(PAD, 5.0))
        .child(text("L").font(SCALE).color(CYAN()).absolute(4.0, TOP))
        .child(text("R").font(SCALE).color(VIOLET()).absolute(4.0, h - TOP - 10.0))
        .help(HINT)
        .cursor(if s.delay_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| echo_drag(s, dr, tx, owner, slot))
        .mod_drops::<State>(owner, slot, |b, _, _| fx_kit::param_named(b, "Time"));
    let rate = super::eq::rate();
    let filters = fx_kit::display(s, "delay-filters", [fw, h], DB, 12.0, vec![canvas(filter_shape(d, rate, chosen_filter, [fw, h]).view_box(fw, h)).absolute(0.0, 0.0).size(fw, h)])
        .w(fw)
        .help(FILTER_HINT)
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| filter_wheel(s, &e, owner, slot))
        .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| filter_drag(s, dr, tx, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(d) = read::<Delay>(s, owner, slot) else { return };
            if let Some(i) = filter_hit(&d, [p.x, p.y], [p.w, p.h]) {
                s.delay_filter = Some(i);
                filter_menu(s, tx, p.window(), owner, slot, i);
            }
        });
    let shown = row().key("fx-display").w_full().h(h).gap(GAP).child(echo_panel).child(filters);
    let cards = controls([
        time_card(s, owner, slot, &b, d),
        feedback_card(owner, slot, &b, d),
        loop_card(owner, slot, &b, d),
        pitch_card(owner, slot, &b, d),
        taps_card(s, owner, slot, &b, d),
        filter_card(s, owner, slot, &b, d),
        group("Wet", knobs_in(owner, slot, &b, [20, 21, 7, 8], TEAL())),
        group("In and out", knobs_in(owner, slot, &b, [14, 24, 15, 25], TEAL())),
    ]);
    editor(s, owner, slot, shown, delay_bar(owner, slot, d), cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delay_scene() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Delay");
        (s, id)
    }

    #[test]
    fn taps_and_filters_are_added_shaped_and_removed() {
        let (mut s, id) = delay_scene();
        set_taps(&mut s, id, 0, "even");
        assert_eq!(read::<Delay>(&s, id, 0).unwrap().taps.iter().filter(|t| t.used).count(), 4);
        set_taps(&mut s, id, 0, "clear");
        assert!(read::<Delay>(&s, id, 0).unwrap().taps.iter().all(|t| !t.used));
        filter_act(&mut s, id, 0, 0, "shape:3");
        assert_eq!(read::<Delay>(&s, id, 0).unwrap().filters[0].shape, EchoShape::Bell);
        s.delay_filter = Some(0);
        let del = KeyEvent { key: Key::Delete, mods: rune_ui::Mods::default() };
        assert!(key(&mut s, &del, id, 0));
        assert!(read::<Delay>(&s, id, 0).unwrap().filters.iter().all(|f| !f.used));
    }

    #[test]
    fn the_first_echo_sits_on_the_delay_time() {
        let d = Delay::default();
        let list = handles(&d, 120.0, [600.0, 200.0]);
        let secs = d.seconds(120.0);
        let (_, p) = list[0];
        assert!((x_t(p[0], span(secs), 600.0) - secs[0]).abs() < 1e-3);
    }
}
