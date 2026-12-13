//! Editors for the frequency shifter, dimension, utility and tone generator. Each draws what it does to the
//! sound, and dragging across its display sets the two settings it draws most plainly. The
//! chorus, flanger and phaser have their own in [`super::sweep`], sharing the tempo sync here.

use crate::fx_kit::{bar, change, circle, controls, display_h, editor, freq_x, grab, knob_group, picker, toggle, x_freq};
use crate::fx_kit::ModDrops;
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Dimension, Shifter, Tone, ToneWave, Utility};
use rune_ui::{Cursor, Drag, El, Shape, Tx, canvas, el, text};
use std::f32::consts::PI;

/// The parameters a drag across the display sets, across and up.
pub fn axes(b: &Builtin) -> [Option<usize>; 2] {
    match b {
        Builtin::Shifter(_) => [Some(0), Some(4)],
        Builtin::Dimension(_) => [Some(0), Some(3)],
        Builtin::Utility(_) => [Some(1), Some(2)],
        Builtin::Tone(_) => [Some(0), Some(1)],
        _ => [None, None],
    }
}

/// The cards under the display, each with the parameters it holds. A rate that can follow the
/// tempo is listed by its free dial and swapped for its synced one by [`synced`].
pub fn cards(b: &Builtin) -> &'static [(&'static str, &'static [usize])] {
    match b {
        Builtin::Shifter(_) => &[("Shift", &[0, 1, 2, 3]), ("Delay", &[7, 4, 5, 6]), ("Out", &[9, 10])],
        Builtin::Dimension(_) => &[("Unison", &[1, 5, 2, 6]), ("Dimension", &[0, 3, 4]), ("Out", &[8])],
        Builtin::Utility(_) => &[("Level", &[0, 1]), ("Stereo", &[2, 3]), ("Width · 120 / 800 / 5k", &[7, 8, 9, 10]), ("Tone", &[5, 4, 6])],
        Builtin::Tone(_) => &[("Tone", &[0, 1]), ("Sweep", &[2, 3])],
        _ => &[],
    }
}

/// Whether the effect's rate or time follows the tempo, and its free and synced dials.
pub fn sync(b: &Builtin) -> Option<(bool, usize, usize)> {
    match b {
        Builtin::Chorus(c) => Some((c.sync, 0, 10)),
        Builtin::Flanger(f) => Some((f.sync, 0, 6)),
        Builtin::Phaser(p) => Some((p.sync, 0, 8)),
        Builtin::Shifter(s) => Some((s.sync, 7, 8)),
        Builtin::Dimension(d) => Some((d.sync, 1, 7)),
        _ => None,
    }
}

/// Dial `i`, or the synced one in its place while the effect follows the tempo.
pub fn synced(b: &Builtin, i: usize) -> usize {
    match sync(b) {
        Some((true, free, beats)) if i == free => beats,
        _ => i,
    }
}

pub fn flip_sync(b: &mut Builtin) {
    match b {
        Builtin::Chorus(c) => c.sync = !c.sync,
        Builtin::Flanger(f) => f.sync = !f.sync,
        Builtin::Phaser(p) => p.sync = !p.sync,
        Builtin::Shifter(s) => s.sync = !s.sync,
        Builtin::Dimension(d) => d.sync = !d.sync,
        _ => {}
    }
}

/// The rate as it reads, in Hz or as a note value.
pub fn rate_text(b: &Builtin) -> String {
    let i = sync(b).map_or(0, |(_, free, _)| synced(b, free));
    b.get(i).map(|v| b.params()[i].format(v)).unwrap_or_default()
}

pub fn hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

pub fn apply(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let [x, y] = axes(b);
    let along = [(from[0] + by[0]) / w.max(1.0), 1.0 - (from[1] + by[1]) / h.max(1.0)];
    for (i, t) in [x, y].into_iter().zip(along) {
        if let Some(i) = i {
            let p = b.params()[i];
            b.set(i, p.denormalise(t.clamp(0.0, 1.0)));
        }
    }
}

pub const N: usize = 240;

/// How far each side moves, in Hz, its up and down shifts blended as the direction asks.
pub fn side_shifts(s: &Shifter) -> [f32; 2] {
    s.ups().map(|u| s.shift_hz() * (2.0 * u - 1.0))
}

pub fn shifter_shape(sh_: &Shifter, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new().stroke(vec![[0.0, h], [w, 0.0]], 1.0, fg(0.12));
    let y = |f: f32| h - freq_x(f.abs().clamp(10.0, 30_000.0), h);
    let [l, r] = side_shifts(sh_);
    for (shift, c) in [(l, CYAN()), (r, VIOLET())] {
        let line: Vec<[f32; 2]> = (0..=N).map(|i| x_freq(i as f32 / N as f32 * w, w)).map(|f| [freq_x(f, w), y(f + shift)]).collect();
        sh = sh.stroke(line, 2.0, c.alpha(0.85));
    }
    sh
}

pub const TAPS: [f32; 4] = [7.3, 11.7, 17.1, 23.9];

pub fn dimension_shape(d: &Dimension, [w, h]: [f32; 2]) -> Shape {
    let scale = 0.3 + d.size * 1.4;
    let x = |ms: f32| ms / 40.0 * w;
    let mid = h / 2.0;
    let mut sh = Shape::new().rect([0.0, mid, w, 1.0], fg(0.1));
    for ms in [10.0, 20.0, 30.0] {
        sh = sh.rect([x(ms), 0.0, 1.0, h], fg(0.04));
    }
    for (k, t) in TAPS.iter().enumerate() {
        let to = (k / 2 + k) % 2;
        let at = x(t * scale);
        let wob = x(d.detune * 0.6).max(1.0);
        let len = (h / 2.0 - 16.0) * (0.4 + 0.6 * d.width);
        let (c, top) = if to == 0 { (CYAN(), mid - len) } else { (VIOLET(), mid) };
        sh = sh.rect([at - wob, top, wob * 2.0, len], c.alpha(0.12)).rect([at - 1.0, top, 2.0, len], c);
    }
    sh
}

pub fn utility_shape(u: &Utility, [w, h]: [f32; 2]) -> Shape {
    let c = [w / 2.0, h - 10.0];
    let r = (h - 28.0).min(w / 2.0 - 10.0).max(10.0);
    let arc = |from: f32, to: f32| -> Vec<[f32; 2]> {
        (0..=48).map(|i| from + (to - from) * i as f32 / 48.0).map(|a| [c[0] + r * a.cos(), c[1] - r * a.sin()]).collect()
    };
    let mut sh = Shape::new().stroke(arc(0.0, PI), 1.0, fg(0.12)).rect([c[0], c[1] - r, 1.0, r], fg(0.08));
    let pan = if u.swap { -u.pan } else { u.pan };
    let centre = PI / 2.0 - pan * PI / 4.0;
    let half = if u.mono { 0.0 } else { u.width.min(2.0) * PI / 4.0 };
    let (from, to) = ((centre - half).max(0.0), (centre + half).min(PI));
    let mut wedge = vec![c];
    wedge.extend(arc(from, to));
    let tint = if u.invert_left != u.invert_right { AMBER() } else { TEAL() };
    sh = sh.fill(wedge, tint.alpha(0.18)).stroke(arc(from, to), 2.0, tint);
    circle(sh, [c[0] + r * 0.6 * centre.cos(), c[1] - r * 0.6 * centre.sin()], 4.0, TEXT())
}

/// Two cycles of the wave at its level, or a stretch of noise, across the display; a sweep
/// draws its glide from start to end, low to high.
pub fn tone_shape(t: &Tone, [w, h]: [f32; 2]) -> Shape {
    let mid = h / 2.0;
    let amp = (h / 2.0 - 18.0).max(4.0) * daw_core::mix::db_to_gain(t.level_db);
    let mut seed = 0x9E37_79B9u32;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let cycles = |x: f32| if t.sweep { 2.0 * x * (1.0 + (t.sweep_to / t.freq.max(1e-3)).log2().clamp(0.0, 4.0)) } else { 2.0 * x };
    let points: Vec<[f32; 2]> = (0..=N)
        .map(|i| {
            let x = i as f32 / N as f32;
            let p = cycles(x).fract();
            let v = match t.wave {
                ToneWave::Sine => (p * 2.0 * PI).sin(),
                ToneWave::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
                ToneWave::Saw => 2.0 * p - 1.0,
                ToneWave::Square => {
                    if p < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                ToneWave::WhiteNoise => noise(),
                ToneWave::PinkNoise => noise() * 0.6,
            };
            [x * w, mid - v * amp]
        })
        .collect();
    Shape::new().rect([0.0, mid, w, 1.0], fg(0.1)).stroke(points, 2.0, if t.wave.is_noise() { VIOLET() } else { TEAL() })
}

pub fn caption(b: &Builtin) -> String {
    match b {
        Builtin::Tone(t) => {
            let level = format!("{:.1} dB", t.level_db);
            let what = if t.wave.is_noise() {
                t.wave.name().to_string()
            } else if t.sweep {
                format!("{} {:.0} Hz to {:.0} Hz over {:.1} s", t.wave.name(), t.freq, t.sweep_to, t.sweep_secs)
            } else {
                format!("{} {:.0} Hz", t.wave.name(), t.freq)
            };
            format!("{what} · {level}{}", if t.replace { " · replacing the input" } else { "" })
        }
        Builtin::Shifter(s) => {
            let [l, r] = side_shifts(s);
            format!("{l:+.1} Hz left, {r:+.1} Hz right · delay {}", b.params()[synced(b, 7)].format(b.get(synced(b, 7)).unwrap_or(0.0)))
        }
        Builtin::Dimension(d) => format!("{} unison · {} · size {:.0}% · width {:.0}%", d.unison.round(), rate_text(b), d.size * 100.0, d.width * 100.0),
        Builtin::Utility(u) => {
            let mut s = format!("{:+.1} dB · width {:.0}%", u.gain_db, u.width * 100.0);
            if u.mono_below > 10.5 {
                s.push_str(&format!(" · mono below {:.0} Hz", u.mono_below));
            }
            s
        }
        _ => String::new(),
    }
}

pub const HINT: &str = "Drag across the display to set what it draws · Shift for fine";

pub fn shape(b: &Builtin, size: [f32; 2]) -> Shape {
    match b {
        Builtin::Shifter(sh) => shifter_shape(sh, size),
        Builtin::Dimension(d) => dimension_shape(d, size),
        Builtin::Utility(u) => utility_shape(u, size),
        Builtin::Tone(t) => tone_shape(t, size),
        _ => Shape::new(),
    }
}

pub fn top_bar<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let flip = move |key: &'static str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Builtin)| toggle(key, label, on, TEAL(), help, move |s: &mut S| s.change_builtin(owner, slot, label, Gesture::Step, f));
    let sync = sync(b).map(|(on, _, _)| flip("motion-sync", "Sync", on, "Follow the tempo", flip_sync));
    match *b {
        Builtin::Shifter(sh) => bar(
            sync.into_iter().chain([
                flip("shift-mono", "Mono in", sh.mono, "Shift both sides' sum", |b| {
                    if let Builtin::Shifter(s) = b {
                        s.mono = !s.mono;
                    }
                }),
                flip("shift-retrig", "Retrigger", sh.retrig, "Start the shift's turn again on each note", |b| {
                    if let Builtin::Shifter(s) = b {
                        s.retrig = !s.retrig;
                    }
                }),
            ]),
            [],
        ),
        Builtin::Dimension(d) => bar(
            sync.into_iter().chain([flip("dim-retrig", "Retrigger", d.retrig, "Start the unison voices again from no drift on each note", |b| {
                if let Builtin::Dimension(d) = b {
                    d.retrig = !d.retrig;
                }
            })]),
            [],
        ),
        Builtin::Utility(u) => {
            let flip = |key: &'static str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Utility)| toggle(key, label, on, TEAL(), help, move |s: &mut S| change::<Utility>(s, owner, slot, label, Gesture::Step, f));
            bar(
                [
                    flip("util-mono", "Mono", u.mono, "Sum both sides to the middle", |u| u.mono = !u.mono),
                    flip("util-swap", "Swap", u.swap, "Swap left and right", |u| u.swap = !u.swap),
                    flip("util-inv-l", "Invert L", u.invert_left, "Turn the left side's polarity over", |u| u.invert_left = !u.invert_left),
                    flip("util-inv-r", "Invert R", u.invert_right, "Turn the right side's polarity over", |u| u.invert_right = !u.invert_right),
                ],
                [],
            )
        }
        Builtin::Tone(t) => {
            let flip = |key: &'static str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Tone)| toggle(key, label, on, TEAL(), help, move |s: &mut S| change::<Tone>(s, owner, slot, label, Gesture::Step, f));
            bar(
                [
                    picker("tone-wave", &ToneWave::ALL, ToneWave::name, t.wave, Some(TEAL()), move |s: &mut S, v| change::<Tone>(s, owner, slot, "Waveform", Gesture::Step, |t| t.wave = v)).help("What it plays"),
                    flip("tone-sweep", "Sweep", t.sweep, "Glide from the frequency up to Sweep to over Sweep time, round and round", |t| t.sweep = !t.sweep),
                    flip("tone-replace", "Replace input", t.replace, "Play in place of what comes in, rather than adding to it", |t| t.replace = !t.replace),
                ],
                [],
            )
        }
        _ => bar(sync, []),
    }
}

pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let [w, _] = s.ui().fx_lives.size.get();
    let h = display_h(s);
    let size = [w.max(100.0), h];
    let shown = el()
        .key("fx-display")
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(canvas(shape(b, size).view_box(size[0], h)).absolute(0.0, 0.0).size(size[0], h))
        .child(text(caption(b)).font(SCALE).color(TEXT_2()).absolute(10.0, 6.0));
    let shown = shown
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drag", hit, apply))
        .mod_drops::<S>(owner, slot, |b, [x, y], [w, h]| {
            let [across, up] = axes(b);
            if x / w.max(1.0) > 1.0 - y / h.max(1.0) { across.or(up) } else { up.or(across) }
        })
        .help(HINT)
        .cursor(if s.ui().fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair });
    let groups: Vec<El> = cards(b).iter().map(|(title, ids)| knob_group::<S>(title, owner, slot, b, ids.iter().map(|&i| synced(b, i)))).collect();
    editor(s, owner, slot, shown, top_bar::<S>(owner, slot, b), controls(groups))
}
