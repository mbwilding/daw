//! The chorus's, flanger's and phaser's editors. Each shows what its sweep does now and moves
//! with it: the chorus's voices across delay and the stereo field, the flanger's comb and the
//! phaser's notches over the spectrum, and under each the LFO's coming turns. Dragging sets
//! what's drawn: the delays, depth and width; the comb's place and feedback; the notches'
//! center, range and feedback; and the LFO's rate and depth.

use crate::fx_kit::{self, FreqView, ModDrops, change, circle, controls, display, display_h, editor, grab, group, knobs, picker, ring, toggle, under};
use super::motion::{flip_sync, rate_text, sync, synced};
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, CHORUS_FAST, Chorus, ChorusMode, Flanger, LfoShape, PHASER_ENV_OCTAVES, Phaser};
use rune_ui::{Color, Cursor, Drag, El, Shape, Tx, WheelEvent, canvas, col, el, text};

pub const DB: f32 = 24.0;
/// How tall the LFO strip under the display is.
pub const STRIP: f32 = 36.0;
pub const N: usize = 240;
/// How many of the LFO's turns the strip shows.
pub const TURNS: f32 = 2.0;
/// The chorus map's longest delay, its delays' and depth's tops together.
pub const MAX_MS: f32 = 60.0;
pub const PAD: f32 = 12.0;

pub const BODY: u8 = 1;
pub const DELAY: u8 = 2;
pub const DELAY2: u8 = 3;
pub const LOW: u8 = 4;
pub const HIGH: u8 = 5;
pub const LFO: u8 = 6;

/// The chorus's parameters by place.
pub mod ch {
    pub const DEPTH: usize = 1;
    pub const DELAY: usize = 2;
    pub const VOICES: usize = 3;
    pub const SPREAD: usize = 4;
    pub const FEEDBACK: usize = 5;
    pub const LOW_CUT: usize = 6;
    pub const HIGH_CUT: usize = 7;
    pub const MIX: usize = 8;
    pub const DELAY2: usize = 9;
    pub const LEVEL: usize = 11;
    pub const DETUNE: usize = 12;
    pub const WIDTH: usize = 13;
}

/// The flanger's parameters by place.
pub mod fl {
    pub const DEPTH: usize = 1;
    pub const DELAY: usize = 2;
    pub const FEEDBACK: usize = 3;
    pub const SPREAD: usize = 4;
    pub const MIX: usize = 5;
    pub const LEVEL: usize = 7;
    pub const MANUAL: usize = 8;
    pub const ENV: usize = 9;
}

/// The phaser's parameters by place.
pub mod ph {
    pub const DEPTH: usize = 1;
    pub const FREQ: usize = 2;
    pub const FEEDBACK: usize = 3;
    pub const STAGES: usize = 4;
    pub const SPREAD: usize = 5;
    pub const MIX: usize = 6;
    pub const DEPTH2: usize = 7;
    pub const LEVEL: usize = 9;
    pub const ENV: usize = 10;
}

/// Where the sweep is now, from the engine while it plays the effect, or at rest.
#[derive(Clone, Copy)]
pub struct Now {
    env: f32,
    /// Each side's flanger position or phaser offset in octaves.
    pub at: [f32; 2],
    lfo: f32,
    voices: [f32; daw_core::fx::CHORUS_VOICES],
}

pub fn now<S: FxHost>(s: &S, b: &Builtin) -> Now {
    let r = &s.ui().sweep_live;
    if r.iter().any(|v| *v != 0.0) {
        return Now { env: r[0], at: [r[1], r[2]], lfo: r[3], voices: std::array::from_fn(|v| r[4 + v]) };
    }
    let at = |c: usize| match b {
        Builtin::Flanger(f) => f.sweep(f.shape.at(c as f32 * f.spread * 0.5), 0.0),
        Builtin::Phaser(p) => p.sweep_octaves(p.shape.at(c as f32 * p.stereo * 0.5), 0.0),
        _ => 0.0,
    };
    let voices = match b {
        Builtin::Chorus(c) => c.voices().map(|v| v.phase),
        _ => Default::default(),
    };
    Now { env: 0.0, at: [at(0), at(1)], lfo: 0.0, voices }
}

pub fn gain_y(db: f32, h: f32) -> f32 {
    h / 2.0 - db.clamp(-DB * 1.5, DB * 1.2) / DB * (h / 2.0)
}

/// Where a feedback amount sits on the display, from the bottom (−1) to the top (1).
pub fn feedback_y(fb: f32, h: f32) -> f32 {
    h / 2.0 - fb * (h / 2.0 - PAD - 6.0)
}

pub fn freqs(w: f32) -> Vec<f32> {
    (0..=N).map(|i| fx_kit::x_freq(i as f32 / N as f32 * w, w)).collect()
}

pub fn line(gains: &[f32], freqs: &[f32], [w, h]: [f32; 2]) -> Vec<[f32; 2]> {
    gains.iter().zip(freqs).map(|(g, &f)| [fx_kit::freq_x(f, w), gain_y(*g, h)]).collect()
}

/// The comb's first peak, where the dot sits: one over the delay at the manual position. Through
/// zero the dot sits across the display by the manual position instead, as the comb passes
/// through the top on its way from ahead to behind.
pub fn comb_hz(f: &Flanger, pos: f32) -> f32 {
    (1000.0 / f.offset_ms(pos).abs().max(1e-3)).clamp(fx_kit::FreqView::FULL.lo, fx_kit::FreqView::FULL.hi)
}

pub fn chorus_x(ms: f32, w: f32) -> f32 {
    PAD + ms / MAX_MS * (w - 2.0 * PAD)
}

pub fn chorus_y(pan: f32, h: f32) -> f32 {
    let (top, bottom) = (26.0, h - 22.0);
    top + (pan.clamp(-1.0, 1.0) + 1.0) * 0.5 * (bottom - top)
}

pub fn chorus_shape(c: &Chorus, n: &Now, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new();
    for ms in (5..MAX_MS as usize).step_by(5) {
        sh = sh.rect([chorus_x(ms as f32, w), 0.0, 1.0, h], fg(if ms % 10 == 0 { 0.06 } else { 0.03 }));
    }
    sh = sh.rect([0.0, chorus_y(0.0, h), w, 1.0], fg(0.08));
    let handle = |sh: Shape, ms: f32, color: Color| sh.rect([chorus_x(ms, w) - 1.0, 0.0, 2.0, h], color.alpha(0.5));
    sh = handle(sh, c.delay_ms, TEAL());
    if c.mode == ChorusMode::Voices && c.voice_count() > 1 {
        sh = handle(sh, c.delay2_ms, TEAL().alpha(0.7));
    }
    let fast = (n.lfo * CHORUS_FAST).fract();
    let fast = (fast * std::f32::consts::TAU).sin();
    for (v, voice) in c.voices().iter().take(c.voice_count()).enumerate() {
        let color = fx_kit::band_color(v);
        let y = chorus_y(voice.pan, h);
        let (lo, hi) = (chorus_x(c.voice_delay(voice, -1.0, -1.0), w), chorus_x(c.voice_delay(voice, 1.0, 1.0), w));
        sh = sh.rounded_rect([lo, y - 3.0, (hi - lo).max(2.0), 6.0], 3.0, color.alpha(0.22));
        let at = chorus_x(c.voice_delay(voice, c.shape.at(n.voices[v]), fast), w);
        sh = circle(sh, [at, y], 5.5, color);
    }
    sh
}

pub fn flanger_shape(f: &Flanger, n: &Now, piano: bool, [w, h]: [f32; 2]) -> Shape {
    let fs = freqs(w);
    let mut sh = Shape::new();
    let (lo, hi) = (f.sweep(-1.0, 0.0), f.sweep(1.0, 0.0));
    for pos in [lo, hi] {
        sh = sh.stroke(line(&daw_dsp::flanger_response(f, pos, crate::fx_kit::rate(), &fs), &fs, [w, h]), 1.0, fg(0.18));
    }
    let left = line(&daw_dsp::flanger_response(f, n.at[0], crate::fx_kit::rate(), &fs), &fs, [w, h]);
    sh = under(sh, &left, h / 2.0, CYAN().alpha(0.1));
    if (n.at[0] - n.at[1]).abs() > 1e-3 {
        sh = sh.stroke(line(&daw_dsp::flanger_response(f, n.at[1], crate::fx_kit::rate(), &fs), &fs, [w, h]), 1.5, VIOLET().alpha(0.85));
    }
    sh = sh.stroke(left, 2.0, CYAN());
    if piano {
        sh = fx_kit::piano(sh, FreqView::FULL, [w, h]);
    }
    let x = if f.through_zero { f.manual * w } else { fx_kit::freq_x(comb_hz(f, f.manual), w) };
    let dot = [x, feedback_y(f.feedback, h)];
    sh = ring(circle(sh, dot, 6.5, TEAL()), dot, 9.5, 1.5, TEXT().alpha(0.7));
    sh
}

pub fn phaser_range(p: &Phaser) -> (f32, f32) {
    (p.freq * (-p.depth).exp2(), p.freq * p.depth.exp2())
}

pub fn phaser_shape(p: &Phaser, n: &Now, piano: bool, [w, h]: [f32; 2]) -> Shape {
    let fs = freqs(w);
    let (lo, hi) = phaser_range(p);
    let mut sh = Shape::new();
    let (a, b) = (fx_kit::freq_x(lo, w), fx_kit::freq_x(hi, w));
    sh = sh.rect([a, 0.0, (b - a).max(1.0), h], VIOLET().alpha(0.05)).rect([a - 1.0, 0.0, 2.0, h], VIOLET().alpha(0.5)).rect([b - 1.0, 0.0, 2.0, h], VIOLET().alpha(0.5));
    let left = line(&daw_dsp::phaser_response(p, n.at[0], crate::fx_kit::rate(), &fs), &fs, [w, h]);
    sh = under(sh, &left, h / 2.0, VIOLET().alpha(0.1));
    if (n.at[0] - n.at[1]).abs() > 1e-3 {
        sh = sh.stroke(line(&daw_dsp::phaser_response(p, n.at[1], crate::fx_kit::rate(), &fs), &fs, [w, h]), 1.5, CYAN().alpha(0.8));
    }
    sh = sh.stroke(left, 2.0, VIOLET());
    for hz in daw_dsp::phaser_notches(p, n.at[0], crate::fx_kit::rate()) {
        let x = fx_kit::freq_x(hz, w);
        sh = sh.fill(vec![[x - 4.0, h - 8.0], [x + 4.0, h - 8.0], [x, h - 2.0]], VIOLET().alpha(0.9));
    }
    if piano {
        sh = fx_kit::piano(sh, FreqView::FULL, [w, h]);
    }
    let dot = [fx_kit::freq_x(p.freq, w), feedback_y(p.feedback, h)];
    ring(circle(sh, dot, 6.5, TEAL()), dot, 9.5, 1.5, TEXT().alpha(0.7))
}

/// The LFO's next turns: each curve 0 at the bottom to 1 at the top, and its color.
pub fn lfo_curves(b: &Builtin, n: &Now) -> Vec<(Vec<f32>, Color)> {
    let ts = |from: f32| (0..=N).map(move |i| from + i as f32 / N as f32 * TURNS);
    match b {
        Builtin::Chorus(c) => c
            .voices()
            .iter()
            .take(c.voice_count())
            .enumerate()
            .map(|(v, voice)| {
                let from = n.voices[v];
                let curve = ts(0.0).map(|t| {
                    let m = c.shape.at(from + t * voice.rate) * (1.0 - voice.fast) + ((n.lfo + t) * CHORUS_FAST * std::f32::consts::TAU).sin() * voice.fast;
                    0.5 + 0.5 * m
                });
                (curve.collect(), fx_kit::band_color(v))
            })
            .collect(),
        Builtin::Flanger(f) => [CYAN(), VIOLET()].into_iter().enumerate().map(|(c, color)| (ts(n.lfo + c as f32 * f.spread * 0.5).map(|t| f.sweep(f.shape.at(t), n.env)).collect(), color)).collect(),
        Builtin::Phaser(p) => [VIOLET(), CYAN()]
            .into_iter()
            .enumerate()
            .map(|(c, color)| {
                let reach = PHASER_ENV_OCTAVES;
                (ts(n.lfo + c as f32 * p.stereo * 0.5).map(|t| 0.5 + 0.5 * p.sweep_octaves(p.shape.at(t), n.env) / reach).collect(), color)
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn strip_shape(b: &Builtin, n: &Now, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new();
    for k in 1..(TURNS as usize * 4) {
        sh = sh.rect([k as f32 / (TURNS * 4.0) * w, 0.0, 1.0, h], fg(if k % 4 == 0 { 0.08 } else { 0.03 }));
    }
    let y = |v: f32| h - 5.0 - v.clamp(0.0, 1.0) * (h - 10.0);
    sh = sh.rect([0.0, y(0.5), w, 1.0], fg(0.07));
    for (curve, color) in lfo_curves(b, n) {
        let pts: Vec<[f32; 2]> = curve.iter().enumerate().map(|(i, v)| [i as f32 / N as f32 * w, y(*v)]).collect();
        let first = pts[0];
        sh = circle(sh.stroke(pts, 1.5, color.alpha(0.85)), first, 3.0, color);
    }
    let amount = match b {
        Builtin::Flanger(f) => f.env_amount,
        Builtin::Phaser(p) => p.env_amount,
        _ => 0.0,
    };
    if amount != 0.0 {
        let tall = (h - 10.0) * n.env.clamp(0.0, 1.0);
        sh = sh.rect([w - 8.0, 5.0, 4.0, h - 10.0], fg(0.06)).rect([w - 8.0, h - 5.0 - tall, 4.0, tall], AMBER().alpha(0.8));
    }
    sh
}

pub fn hit(b: &Builtin, [x, _]: [f32; 2], [w, _]: [f32; 2]) -> Option<u8> {
    match b {
        Builtin::Chorus(c) => {
            let near = |ms: f32| (chorus_x(ms, w) - x).abs();
            let two = c.mode == ChorusMode::Voices && c.voice_count() > 1;
            Some(match (near(c.delay_ms), near(c.delay2_ms)) {
                (d1, d2) if two && d2 < 8.0 && d2 <= d1 => DELAY2,
                (d1, _) if d1 < 8.0 => DELAY,
                _ => BODY,
            })
        }
        Builtin::Phaser(p) => {
            let (lo, hi) = phaser_range(p);
            Some(match fx_kit::region_hit(lo, hi, x, w) {
                Some(fx_kit::Part::Low) => LOW,
                Some(fx_kit::Part::High) => HIGH,
                _ => BODY,
            })
        }
        _ => Some(BODY),
    }
}

/// Move parameter `i` from `start`'s value by `by` of its whole range.
pub fn nudge(b: &mut Builtin, start: &Builtin, i: usize, by: f32) {
    let p = b.params()[i];
    b.set(i, p.denormalize(p.normalize(start.get(i).unwrap_or(p.default)) + by));
}

pub fn apply(b: &mut Builtin, handle: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let ms = MAX_MS / (w - 2.0 * PAD).max(1.0);
    let up = -dy / (h / 2.0 - PAD - 6.0).max(1.0);
    let across = dx / w.max(1.0);
    let octaves = FreqView::FULL.octaves();
    let moves: [Option<(usize, f32)>; 2] = match (*b, handle) {
        (Builtin::Chorus(c), DELAY) => [Some((ch::DELAY, c.delay_ms + dx * ms)), None],
        (Builtin::Chorus(c), DELAY2) => [Some((ch::DELAY2, c.delay2_ms + dx * ms)), None],
        (Builtin::Chorus(c), _) => [Some((ch::DEPTH, c.depth_ms + dx * ms)), Some((ch::WIDTH, c.width - dy / (h * 0.5).max(1.0)))],
        (Builtin::Flanger(f), _) => {
            let manual = if f.through_zero { f.manual + across } else { f.pos_at(1000.0 / FreqView::FULL.shift(comb_hz(&f, f.manual), dx, w), f.manual < 0.5) };
            [Some((fl::MANUAL, manual)), Some((fl::FEEDBACK, f.feedback + up))]
        }
        (Builtin::Phaser(p), LOW) => [Some((ph::DEPTH, p.depth - across * octaves)), None],
        (Builtin::Phaser(p), HIGH) => [Some((ph::DEPTH, p.depth + across * octaves)), None],
        (Builtin::Phaser(p), _) => [Some((ph::FREQ, FreqView::FULL.shift(p.freq, dx, w))), Some((ph::FEEDBACK, p.feedback + up))],
        _ => [None, None],
    };
    for (i, v) in moves.into_iter().flatten() {
        b.set(i, v);
    }
}

pub fn strip_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(LFO)
}

/// Across the strip for the rate, up and down for the depth.
pub fn strip_apply(b: &mut Builtin, _: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, _]: [f32; 2], _: bool) {
    let start = *b;
    let rate = synced(b, 0);
    let faster = if rate == 0 { 1.0 } else { -1.0 };
    nudge(b, &start, rate, faster * dx / w.max(1.0));
    nudge(b, &start, 1, -dy / 120.0);
}

/// What a modulation source dropped on the display moves.
pub fn drop_target(b: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<usize> {
    Some(match b {
        Builtin::Chorus(_) => ch::DEPTH,
        Builtin::Flanger(_) => fl::MANUAL,
        _ => ph::FREQ,
    })
}

pub fn strip_drop(b: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<usize> {
    Some(synced(b, 0))
}

/// What the wheel over the display steps.
pub fn wheeled(b: &Builtin) -> usize {
    match b {
        Builtin::Chorus(c) if c.mode == ChorusMode::Voices => ch::VOICES,
        Builtin::Chorus(_) => ch::DETUNE,
        Builtin::Flanger(_) => fl::FEEDBACK,
        _ => ph::STAGES,
    }
}

pub fn caption(b: &Builtin, n: &Now) -> String {
    let rate = rate_text(b);
    match b {
        Builtin::Chorus(c) => {
            let delays = if c.mode == ChorusMode::Voices && c.voice_count() > 1 { format!("{:.1} to {:.1} ms", c.delay_ms, c.delay2_ms) } else { format!("{:.1} ms", c.delay_ms) };
            format!("{} · {} voices · {rate} · {delays} + {:.1} ms", c.mode.name(), c.voice_count(), c.depth_ms)
        }
        Builtin::Flanger(f) => {
            let tz = if f.through_zero { " through zero" } else { "" };
            format!("{rate} · {:+.2} ms{tz} · feedback {:+.0}%", f.offset_ms(n.at[0]), f.feedback * 100.0)
        }
        Builtin::Phaser(p) => format!("{} stages · {} notches · {:.0} Hz ± {:.1} octaves · {rate}", p.stage_count(), p.stage_count() / 2, p.freq, p.depth),
        _ => String::new(),
    }
}

pub const HINTS: [&str; 3] = [
    "Drag a delay line to move it, or the voices across for depth and up for width · drag the LFO strip across for rate and up for depth · scroll for voices",
    "Drag the comb's dot across to sweep it by hand and up or down for feedback · drag the LFO strip across for rate and up for depth · scroll for feedback",
    "Drag the dot across for the center and up or down for feedback, the range's edges for depth · drag the LFO strip across for rate and up for depth · scroll for stages",
];

pub fn top_bar<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let on = sync(b).is_some_and(|(on, _, _)| on);
    let sync = toggle(&format!("sweep-sync-{slot}"), "Sync", on, TEAL(), "Follow the tempo", move |s: &mut S| s.change_builtin(owner, slot, "Sync", Gesture::Step, flip_sync));
    let current = match b {
        Builtin::Chorus(c) => c.shape,
        Builtin::Flanger(f) => f.shape,
        Builtin::Phaser(p) => p.shape,
        _ => LfoShape::Sine,
    };
    let shape = picker(&format!("sweep-shape-{slot}"), &LfoShape::ALL, LfoShape::name, current, None, move |s: &mut S, v| {
        s.change_builtin(owner, slot, "LFO shape", Gesture::Step, |b| match b {
            Builtin::Chorus(c) => c.shape = v,
            Builtin::Flanger(f) => f.shape = v,
            Builtin::Phaser(p) => p.shape = v,
            _ => {}
        })
    });
    let mut left = Vec::new();
    match *b {
        Builtin::Chorus(c) => left.push(picker(&format!("chorus-mode-{slot}"), &ChorusMode::ALL, ChorusMode::name, c.mode, Some(TEAL()), move |s: &mut S, v| change::<Chorus>(s, owner, slot, "Chorus mode", Gesture::Step, |c| c.mode = v))),
        Builtin::Flanger(f) => {
            let flip = |key: &str, label: &'static str, on: bool, help: &str, op: fn(&mut Flanger)| toggle(&format!("flanger-{key}-{slot}"), label, on, TEAL(), help, move |s: &mut S| change::<Flanger>(s, owner, slot, label, Gesture::Step, op));
            left.push(flip("tz", "Through zero", f.through_zero, "Delay the dry sound too, so the wet sweeps past it and the notches pass through zero", |f| f.through_zero = !f.through_zero));
            left.push(flip("invert", "Invert", f.invert, "Turn the wet over, so the notches fall where the peaks were", |f| f.invert = !f.invert));
        }
        _ => {}
    }
    left.extend([sync, shape]);
    fx_kit::bar(left, [])
}

pub fn cards<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let rate = synced(b, 0);
    let card = |title: &str, ids: &[usize]| group(title, knobs::<S>(owner, slot, b, ids.iter().copied()));
    let env = |at: usize| card("Envelope", &[at, at + 1, at + 2]);
    let cards = match b {
        Builtin::Chorus(c) => {
            let voices = c.mode == ChorusMode::Voices;
            let mut place = Vec::new();
            if voices {
                place.push(ch::VOICES);
            }
            place.push(ch::DELAY);
            if voices {
                place.push(ch::DELAY2);
            }
            place.push(ch::WIDTH);
            let mut motion = vec![rate, ch::DEPTH];
            if voices {
                motion.push(ch::SPREAD);
            }
            motion.push(ch::DETUNE);
            vec![card("Voices", &place), card("Motion", &motion), card("Feedback", &[ch::FEEDBACK, ch::LOW_CUT, ch::HIGH_CUT]), card("Output", &[ch::MIX, ch::LEVEL])]
        }
        Builtin::Flanger(_) => vec![card("Sweep", &[fl::MANUAL, rate, fl::DEPTH, fl::SPREAD]), card("Comb", &[fl::DELAY, fl::FEEDBACK]), env(fl::ENV), card("Output", &[fl::MIX, fl::LEVEL])],
        _ => vec![card("Sweep", &[ph::FREQ, rate, ph::DEPTH, ph::SPREAD]), card("Stages", &[ph::STAGES, ph::DEPTH2, ph::FEEDBACK]), env(ph::ENV), card("Output", &[ph::MIX, ph::LEVEL])],
    };
    controls(cards)
}

pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let [w, _] = s.ui().fx_lives.size.get();
    let w = w.max(200.0);
    let h = (display_h(s) - STRIP - fx_kit::GAP).max(80.0);
    let n = now(s, b);
    let kind = match b {
        Builtin::Chorus(_) => 0,
        Builtin::Flanger(_) => 1,
        _ => 2,
    };
    let mut layers = vec![];
    let main = match b {
        Builtin::Chorus(c) => {
            layers.push(canvas(chorus_shape(c, &n, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
            layers.push(text("L").font(SCALE).color(accent_text(CYAN())).absolute(w - 16.0, chorus_y(-1.0, h) - 8.0));
            layers.push(text("R").font(SCALE).color(accent_text(VIOLET())).absolute(w - 16.0, chorus_y(1.0, h) - 8.0));
            for ms in (10..MAX_MS as usize).step_by(10) {
                layers.push(text(format!("{ms} ms")).font(SCALE).color(GHOST()).absolute(chorus_x(ms as f32, w) + 3.0, h - 16.0));
            }
            fx_kit::well("fx-display", h).w_full()
        }
        Builtin::Flanger(f) => {
            layers.push(canvas(flanger_shape(f, &n, s.ui().filter_piano, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
            display(s, "fx-display", [w, h], DB, 12.0, Vec::new())
        }
        Builtin::Phaser(p) => {
            layers.push(canvas(phaser_shape(p, &n, s.ui().filter_piano, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h));
            display(s, "fx-display", [w, h], DB, 12.0, Vec::new())
        }
        _ => el(),
    };
    layers.push(fx_kit::tag(caption(b, &n), TEXT_2(), 8.0, 5.0));
    let wheel = wheeled(b);
    let main = main
        .children(layers)
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drag", hit, apply))
        .on_wheel(move |s: &mut S, e: WheelEvent, _| {
            if !s.wheel_adjusts() { return false }
            fx_kit::wheel_param(s, owner, slot, wheel, &e);
            true
        })
        .mod_drops::<S>(owner, slot, drop_target)
        .help(HINTS[kind])
        .cursor(if s.ui().fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair });
    let strip = fx_kit::well("fx-lfo", STRIP)
        .w_full()
        .child(canvas(strip_shape(b, &n, [w, STRIP]).view_box(w, STRIP)).absolute(0.0, 0.0).size(w, STRIP))
        .child(fx_kit::tag(format!("LFO · {}", rate_text(b)), TEXT_2(), 6.0, 3.0))
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "LFO", strip_hit, strip_apply))
        .mod_drops::<S>(owner, slot, strip_drop)
        .help("Drag across for the LFO's rate, up and down for its depth · drop a modulation source here to move the rate")
        .cursor(Cursor::ResizeEw);
    let shown = col().w_full().gap(fx_kit::GAP).child(main).child(strip);
    editor(s, owner, slot, shown, top_bar::<S>(owner, slot, b), cards::<S>(owner, slot, b))
}
