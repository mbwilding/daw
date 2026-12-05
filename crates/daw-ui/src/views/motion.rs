//! Editors for the chorus, flanger, phaser, frequency shifter, dimension, filter and utility.
//! Each draws what it does to the sound, and dragging across its display sets the two settings
//! it draws most plainly.

use super::fxkit::{bar, change, circle, controls, display_h, editor, freq_x, grab, knob_group, picker, toggle, under, x_freq};
use super::fxkit::ModDrops;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Dimension, FilterFx, Phaser, Shifter, Utility};
use daw_core::synthesiser::FilterKind;
use rune_ui::{Color, Cursor, Drag, El, Shape, Tx, canvas, el, text};
use std::f32::consts::{PI, TAU};

/// The parameters a drag across the display sets, across and up.
fn axes(b: &Builtin) -> [Option<usize>; 2] {
    match b {
        Builtin::Chorus(_) | Builtin::Flanger(_) => [Some(0), Some(1)],
        Builtin::Phaser(_) => [Some(2), Some(1)],
        Builtin::Shifter(_) => [Some(0), Some(4)],
        Builtin::Dimension(_) => [Some(0), Some(3)],
        Builtin::Filter(_) => [Some(0), Some(1)],
        Builtin::Utility(_) => [Some(1), Some(2)],
        _ => [None, None],
    }
}

/// The cards under the display, each with the parameters it holds. A rate that can follow the
/// tempo is listed by its free dial and swapped for its synced one by [`synced`].
fn cards(b: &Builtin) -> &'static [(&'static str, &'static [usize])] {
    match b {
        Builtin::Chorus(_) => &[("Motion", &[0, 1, 2, 9, 3, 4]), ("Tone", &[5, 6, 7]), ("Out", &[8, 11])],
        Builtin::Flanger(_) => &[("Motion", &[0, 1, 2, 4]), ("Tone", &[3, 5, 7])],
        Builtin::Phaser(_) => &[("Motion", &[0, 1, 7, 2, 5]), ("Tone", &[4, 3]), ("Out", &[6, 9])],
        Builtin::Shifter(_) => &[("Shift", &[0, 1, 2, 3]), ("Delay", &[7, 4, 5, 6]), ("Out", &[9, 10])],
        Builtin::Dimension(_) => &[("Unison", &[1, 5, 2, 6]), ("Dimension", &[0, 3, 4]), ("Out", &[8])],
        Builtin::Filter(_) => &[("Filter", &[0, 1, 2, 4, 5]), ("Out", &[7, 3, 6])],
        Builtin::Utility(_) => &[("Level", &[0, 1]), ("Stereo", &[2, 3]), ("Tone", &[5, 4, 6])],
        _ => &[],
    }
}

/// Whether the effect's rate or time follows the tempo, and its free and synced dials.
fn sync(b: &Builtin) -> Option<(bool, usize, usize)> {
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
fn synced(b: &Builtin, i: usize) -> usize {
    match sync(b) {
        Some((true, free, beats)) if i == free => beats,
        _ => i,
    }
}

fn flip_sync(b: &mut Builtin) {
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
fn rate_text(b: &Builtin) -> String {
    let i = sync(b).map_or(0, |(_, free, _)| synced(b, free));
    b.get(i).map(|v| b.params()[i].format(v)).unwrap_or_default()
}

fn hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn apply(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let [x, y] = axes(b);
    let along = [(from[0] + by[0]) / w.max(1.0), 1.0 - (from[1] + by[1]) / h.max(1.0)];
    for (i, t) in [x, y].into_iter().zip(along) {
        if let Some(i) = i {
            let p = b.params()[i];
            b.set(i, p.denormalise(t.clamp(0.0, 1.0)));
        }
    }
}

const SPAN: f32 = 2.0;
const N: usize = 240;

/// Curves of delay over two seconds, one per voice and side, as offsets from the middle of the
/// display between -1 and 1.
fn sweeps(b: &Builtin) -> Vec<(Vec<f32>, bool)> {
    let ts = (0..=N).map(|i| i as f32 / N as f32 * SPAN);
    match b {
        Builtin::Chorus(c) => {
            let voices = c.voices.round().clamp(1.0, 4.0) as usize;
            let mut out = Vec::new();
            for side in 0..2 {
                for v in 0..voices {
                    let ph = v as f32 / voices as f32 + side as f32 * c.spread * 0.25;
                    out.push((ts.clone().map(|t| (c.depth_ms / 20.0).sqrt() * ((c.rate_hz * t + ph) * TAU).sin()).collect(), side == 1));
                }
            }
            out
        }
        Builtin::Flanger(f) => {
            let curve = |side: f32| ts.clone().map(|t| f.depth * ((f.rate_hz * t + side * f.spread * 0.5) * TAU).sin()).collect();
            vec![(curve(0.0), false), (curve(1.0), true)]
        }
        _ => Vec::new(),
    }
}

fn sweep_shape(b: &Builtin, [w, h]: [f32; 2]) -> Shape {
    let curves = sweeps(b);
    let mut sh = Shape::new();
    for s in 1..(SPAN as usize * 4) {
        sh = sh.rect([s as f32 / (SPAN * 4.0) * w, 0.0, 1.0, h], fg(if s % 4 == 0 { 0.07 } else { 0.03 }));
    }
    let mid = h / 2.0 + 8.0;
    let y = |v: f32| mid - v * (h / 2.0 - 20.0);
    sh = sh.rect([0.0, mid, w, 1.0], fg(0.09));
    for (curve, right) in curves {
        let line: Vec<[f32; 2]> = curve.iter().enumerate().map(|(i, v)| [i as f32 / N as f32 * w, y(*v)]).collect();
        let c = if right { VIOLET() } else { CYAN() };
        sh = sh.stroke(line, 2.0, c.alpha(0.85));
    }
    sh
}

/// A phaser's gain at `hz` with its notches centred on `centre`.
fn phaser_gain(p: &Phaser, centre: f32, hz: f32, rate: f32) -> f32 {
    let w = (PI * centre.clamp(20.0, rate * 0.45) / rate).tan();
    let a = (w - 1.0) / (w + 1.0);
    let om = TAU * hz / rate;
    let z = [om.cos(), -om.sin()];
    let mul = |x: [f32; 2], y: [f32; 2]| [x[0] * y[0] - x[1] * y[1], x[0] * y[1] + x[1] * y[0]];
    let div = |x: [f32; 2], y: [f32; 2]| {
        let d = y[0] * y[0] + y[1] * y[1];
        [(x[0] * y[0] + x[1] * y[1]) / d, (x[1] * y[0] - x[0] * y[1]) / d]
    };
    let one = div([a + z[0], z[1]], [1.0 + a * z[0], a * z[1]]);
    let stages = (p.stages.round() as usize).clamp(2, 12);
    let all = (0..stages).fold([1.0, 0.0], |acc, _| mul(acc, one));
    let wet = div(all, [1.0 - p.feedback * all[0], -p.feedback * all[1]]);
    let out = [1.0 - p.mix + p.mix * wet[0], p.mix * wet[1]];
    (out[0] * out[0] + out[1] * out[1]).sqrt()
}

const DB_TOP: f32 = 12.0;
const DB_BOTTOM: f32 = -36.0;

fn db_y(g: f32, h: f32) -> f32 {
    let db = 20.0 * g.max(1e-6).log10();
    (6.0 + (DB_TOP - db) / (DB_TOP - DB_BOTTOM) * (h - 24.0)).clamp(2.0, h - 2.0)
}

fn freq_shape(gains: impl Fn(f32) -> f32, faint: &[&dyn Fn(f32) -> f32], band: Option<(f32, f32)>, color: Color, [w, h]: [f32; 2]) -> Shape {
    let freqs: Vec<f32> = (0..=N).map(|i| x_freq(i as f32 / N as f32 * w, w)).collect();
    let mut sh = Shape::new();
    if let Some((lo, hi)) = band {
        let (a, b) = (freq_x(lo, w).max(0.0), freq_x(hi, w).min(w));
        sh = sh.rect([a, 0.0, (b - a).max(1.0), h], color.alpha(0.06));
    }
    for g in faint {
        let line: Vec<[f32; 2]> = freqs.iter().map(|f| [freq_x(*f, w), db_y(g(*f), h)]).collect();
        sh = sh.stroke(line, 1.0, color.alpha(0.35));
    }
    let line: Vec<[f32; 2]> = freqs.iter().map(|f| [freq_x(*f, w), db_y(gains(*f), h)]).collect();
    let sh = under(sh.rect([0.0, db_y(1.0, h), w, 1.0], fg(0.1)), &line, db_y(1.0, h), color.alpha(0.12));
    sh.stroke(line, 2.0, color)
}

/// How far each side moves, in Hz, its up and down shifts blended as the direction asks.
fn side_shifts(s: &Shifter) -> [f32; 2] {
    s.ups().map(|u| s.shift_hz() * (2.0 * u - 1.0))
}

fn shifter_shape(sh_: &Shifter, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new().stroke(vec![[0.0, h], [w, 0.0]], 1.0, fg(0.12));
    let y = |f: f32| h - freq_x(f.abs().clamp(10.0, 30_000.0), h);
    let [l, r] = side_shifts(sh_);
    for (shift, c) in [(l, CYAN()), (r, VIOLET())] {
        let line: Vec<[f32; 2]> = (0..=N).map(|i| x_freq(i as f32 / N as f32 * w, w)).map(|f| [freq_x(f, w), y(f + shift)]).collect();
        sh = sh.stroke(line, 2.0, c.alpha(0.85));
    }
    sh
}

const TAPS: [f32; 4] = [7.3, 11.7, 17.1, 23.9];

fn dimension_shape(d: &Dimension, [w, h]: [f32; 2]) -> Shape {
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

fn utility_shape(u: &Utility, [w, h]: [f32; 2]) -> Shape {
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

fn caption(b: &Builtin) -> String {
    match b {
        Builtin::Chorus(c) => format!("{} · {} voices · {:.1} and {:.1} ms ± {:.1}", rate_text(b), c.voices.round(), c.delay_ms + c.depth_ms / 2.0, c.delay2_ms + c.depth_ms / 2.0, c.depth_ms / 2.0),
        Builtin::Flanger(f) => format!("{} · {:.1} ms · feedback {:.0}%", rate_text(b), f.delay_ms, f.feedback * 100.0),
        Builtin::Phaser(p) => format!("{:.0} Hz ± {:.1} octaves · {} stages · {}", p.freq, p.depth, p.stages.round(), rate_text(b)),
        Builtin::Shifter(s) => {
            let [l, r] = side_shifts(s);
            format!("{l:+.1} Hz left, {r:+.1} Hz right · delay {}", b.params()[synced(b, 7)].format(b.get(synced(b, 7)).unwrap_or(0.0)))
        }
        Builtin::Dimension(d) => format!("{} unison · {} · size {:.0}% · width {:.0}%", d.unison.round(), rate_text(b), d.size * 100.0, d.width * 100.0),
        Builtin::Filter(f) => format!("{} · {:.0} Hz", f.kind.name(), f.cutoff),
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

const HINT: &str = "Drag across the display to set what it draws · Shift for fine";

fn shape(b: &Builtin, size: [f32; 2]) -> Shape {
    let rate = 48_000.0;
    match b {
        Builtin::Chorus(_) | Builtin::Flanger(_) => sweep_shape(b, size),
        Builtin::Phaser(p) => {
            let (lo, hi) = (p.freq * (-p.depth).exp2(), p.freq * p.depth.exp2());
            freq_shape(|f| phaser_gain(p, p.freq, f, rate), &[&|f| phaser_gain(p, lo, f, rate), &|f| phaser_gain(p, hi, f, rate)], Some((lo, hi)), VIOLET(), size)
        }
        Builtin::Shifter(sh) => shifter_shape(sh, size),
        Builtin::Dimension(d) => dimension_shape(d, size),
        Builtin::Filter(f) => {
            let sf = f.as_synth();
            freq_shape(|hz| daw_dsp::synth::filter_response(&sf, &[hz])[0], &[], None, AMBER(), size)
        }
        Builtin::Utility(u) => utility_shape(u, size),
        _ => Shape::new(),
    }
}

fn top_bar(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let flip = move |key: &'static str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Builtin)| toggle(key, label, on, TEAL(), help, move |s: &mut State| s.change_builtin(owner, slot, label, Gesture::Step, f));
    let sync = sync(b).map(|(on, _, _)| flip("motion-sync", "Sync", on, "Follow the tempo", flip_sync));
    match *b {
        Builtin::Filter(f) => bar(
            [
                picker("filter-kind", &FilterKind::ALL, FilterKind::name, f.kind, Some(AMBER()), move |s: &mut State, v| change::<FilterFx>(s, owner, slot, "Filter type", Gesture::Step, |f| f.kind = v)),
                flip("filter-clean", "Clean", f.clean, "Drive the input only, keeping the resonance clean", |b| {
                    if let Builtin::Filter(f) = b {
                        f.clean = !f.clean;
                    }
                }),
            ],
            [],
        ),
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
            let flip = |key: &'static str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Utility)| toggle(key, label, on, TEAL(), help, move |s: &mut State| change::<Utility>(s, owner, slot, label, Gesture::Step, f));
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
        _ => bar(sync, []),
    }
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = display_h(s);
    let size = [w.max(100.0), h];
    let mut shown = el()
        .key("fx-display")
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(canvas(shape(b, size).view_box(size[0], h)).absolute(0.0, 0.0).size(size[0], h))
        .child(text(caption(b)).font(SCALE).color(TEXT_2()).absolute(10.0, 6.0));
    if matches!(b, Builtin::Chorus(_) | Builtin::Flanger(_)) {
        shown = shown.child(text("L").font(SCALE).color(CYAN()).absolute(w - 22.0, 6.0)).child(text("R").font(SCALE).color(VIOLET()).absolute(w - 12.0, 6.0));
    }
    let shown = shown
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drag", hit, apply))
        .mod_drops(owner, slot, |b, [x, y], [w, h]| {
            let [across, up] = axes(b);
            if x / w.max(1.0) > 1.0 - y / h.max(1.0) { across.or(up) } else { up.or(across) }
        })
        .help(HINT)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair });
    let groups: Vec<El> = cards(b).iter().map(|(title, ids)| knob_group(title, owner, slot, b, ids.iter().map(|&i| synced(b, i)))).collect();
    editor(s, owner, slot, shown, top_bar(owner, slot, b), controls(groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_editor_drags_settings_it_has_and_a_phaser_notches() {
        for kind in ["Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Filter", "Utility"] {
            let mut b = Builtin::new(kind).unwrap();
            let n = b.params().len();
            assert!(axes(&b).iter().flatten().all(|&i| i < n), "{kind}");
            assert!(cards(&b).iter().flat_map(|(_, ids)| ids.iter()).all(|&i| i < n), "{kind}");
            apply(&mut b, 0, [0.0, 0.0], [400.0, 0.0], [400.0, 200.0], false);
            let [x, y] = axes(&b);
            assert_eq!(b.get(x.unwrap()), Some(b.params()[x.unwrap()].max), "{kind}");
            assert_eq!(b.get(y.unwrap()), Some(b.params()[y.unwrap()].max), "{kind}");
            let mut shown: Vec<usize> = cards(&b).iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
            shown.extend(sync(&b).map(|(_, _, beats)| beats));
            shown.sort_unstable();
            shown.dedup();
            assert_eq!(shown, (0..n).collect::<Vec<_>>(), "{kind} shows every dial");
        }
        let mut c = Builtin::new("Chorus").unwrap();
        flip_sync(&mut c);
        assert_eq!(synced(&c, 0), 10, "a synced chorus shows its rate in beats");
        let p = Phaser { feedback: 0.0, mix: 0.5, ..Phaser::default() };
        let gains: Vec<f32> = (0..200).map(|i| phaser_gain(&p, 800.0, 20.0 * 1.035f32.powi(i), 48_000.0)).collect();
        assert!(gains.iter().cloned().fold(1.0, f32::min) < 0.05, "a full notch at half mix");
    }
}
