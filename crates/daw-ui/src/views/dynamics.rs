//! Graphical editors for the compressor, gate, limiter and saturation: a transfer curve to
//! drag, a scrolling history of level and gain reduction (or the shaped wave), and knobs.

use super::fxkit::{H, bar, change, circle, controls, editor, group, grab, knob_group, knob_row, picker, ring, toggle, under, well};
use crate::app::State;
use crate::kit::{Gesture, stat};
use crate::lives::{HISTORY_DB, REDUCTION_DB};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Compressor, CompressorStyle, Dither, DynamicsMode, Gate, Limiter, LimiterStyle, Oversampling, Placement};
use daw_dsp::detect::Curve;
use rune_ui::{Cursor, Drag, El, ElementShader, Shape, ShaderSpec, ShaderUniforms, Tx, WheelEvent, canvas, col, el, row, text};

thread_local! {
    static INPUT: ShaderSpec = ShaderSpec::new(include_str!("spectrum.wgsl"));
    static REDUCTION: ShaderSpec = ShaderSpec::new(include_str!("reduction.wgsl"));
}

/// The quietest level the transfer curve shows.
fn lowest(b: &Builtin) -> f32 {
    match b {
        Builtin::Gate(_) => -80.0,
        Builtin::Limiter(_) => -48.0,
        _ => -60.0,
    }
}

fn gate_curve(g: &Gate) -> Curve {
    Curve { threshold: g.threshold_db, ratio: g.ratio, knee: g.knee_db, range: g.range_db.min(-0.01), mode: DynamicsMode::Expand }
}

/// The output level for an input level, both in dB, before makeup.
fn transfer(b: &Builtin, x: f32) -> f32 {
    match b {
        Builtin::Compressor(c) => x + daw_dsp::compression_db(c.threshold_db, c.ratio, c.knee_db, x).max(-c.range_db),
        Builtin::Gate(g) if g.duck => x + g.range_db - gate_curve(g).gain(x),
        Builtin::Gate(g) => x + gate_curve(g).gain(x),
        Builtin::Limiter(l) => (x + l.gain_db).min(l.ceiling_db),
        _ => x,
    }
}

/// The input level where the curve bends.
fn corner(b: &Builtin) -> f32 {
    match b {
        Builtin::Compressor(c) => c.threshold_db,
        Builtin::Gate(g) => g.threshold_db,
        Builtin::Limiter(l) => l.ceiling_db - l.gain_db,
        _ => 0.0,
    }
}

/// How much the input is lifted before the detector, which moves the curve's live point.
fn pre_gain(b: &Builtin) -> f32 {
    match b {
        Builtin::Limiter(l) => l.gain_db,
        _ => 0.0,
    }
}

fn place(db: f32, lo: f32, side: f32) -> f32 {
    ((db - lo) / -lo).clamp(0.0, 1.0) * side
}

fn transfer_shape(b: &Builtin, side: f32) -> Shape {
    let lo = lowest(b);
    let x = |db: f32| place(db, lo, side);
    let y = |db: f32| side - place(db, lo, side);
    let mut sh = Shape::new();
    let step = if lo < -60.0 { 20.0 } else { 12.0 };
    let mut v = -step;
    while v > lo {
        sh = sh.rect([x(v), 0.0, 1.0, side], fg(0.04)).rect([0.0, y(v), side, 1.0], fg(0.04));
        v -= step;
    }
    sh = sh.stroke(vec![[0.0, side], [side, 0.0]], 1.0, fg(0.12));
    let knee = match b {
        Builtin::Compressor(c) => Some((c.threshold_db, c.knee_db)),
        Builtin::Gate(g) => Some((g.threshold_db, g.knee_db)),
        _ => None,
    };
    if let Some((t, k)) = knee.filter(|(_, k)| *k > 0.0) {
        let (a, z) = (x(t - k / 2.0), x(t + k / 2.0));
        sh = sh.rect([a, 0.0, (z - a).max(1.0), side], CYAN().alpha(0.06));
    }
    if let Builtin::Gate(g) = b
        && g.hysteresis_db > 0.0
    {
        let close = x(g.threshold_db - g.hysteresis_db);
        sh = sh.rect([close, 0.0, 1.0, side], AMBER().alpha(0.2));
    }
    let k = corner(b);
    sh = sh.rect([x(k), 0.0, 1.0, side], AMBER().alpha(0.35));
    let n = 240;
    let line: Vec<[f32; 2]> = (0..=n).map(|i| lo + -lo * i as f32 / n as f32).map(|db| [x(db), y(transfer(b, db))]).collect();
    sh = under(sh, &line, side, CYAN().alpha(0.1)).stroke(line, 2.0, TEXT().alpha(0.92));
    let at = [x(k), y(transfer(b, k))];
    sh = circle(sh, at, 7.0, AMBER());
    ring(sh, at, 10.0, 1.5, TEXT().alpha(0.7))
}

fn transfer_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

/// Drag the curve's corner: across for the threshold, or the limiter's gain, and up and
/// down for the ratio, the gate's range or the limiter's ceiling.
fn transfer_apply(b: &mut Builtin, _: u8, _: [f32; 2], [dx, dy]: [f32; 2], [side, _]: [f32; 2], _: bool) {
    let lo = lowest(b);
    let per = -lo / side.max(1.0);
    match b {
        Builtin::Compressor(c) => {
            c.threshold_db = (c.threshold_db + dx * per).clamp(-60.0, 0.0);
            c.ratio = (c.ratio * (dy * 0.012).exp()).clamp(1.0, 20.0);
        }
        Builtin::Gate(g) => {
            g.threshold_db = (g.threshold_db + dx * per).clamp(-80.0, 0.0);
            g.range_db = (g.range_db - dy * per).clamp(-80.0, 0.0);
        }
        Builtin::Limiter(l) => {
            l.gain_db = (l.gain_db - dx * per).clamp(0.0, 24.0);
            l.ceiling_db = (l.ceiling_db - dy * per).clamp(-24.0, 0.0);
        }
        _ => {}
    }
}

fn history_y(db: f32) -> f32 {
    H * (1.0 - ((db + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0))
}

fn history_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(1)
}

/// Drag the threshold line up and down, or for the limiter, where limiting starts.
fn history_apply(b: &mut Builtin, _: u8, _: [f32; 2], [_, dy]: [f32; 2], _: [f32; 2], _: bool) {
    let by = dy / H * HISTORY_DB;
    match b {
        Builtin::Compressor(c) => c.threshold_db = (c.threshold_db - by).clamp(-60.0, 0.0),
        Builtin::Gate(g) => g.threshold_db = (g.threshold_db - by).clamp(-80.0, 0.0),
        Builtin::Limiter(l) => l.gain_db = (l.gain_db + by).clamp(0.0, 24.0),
        _ => {}
    }
}

fn history(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    let w = s.lives.fx_size.get()[0].max(120.0);
    let input = s.lives.fx_history.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let reduction = s.lives.fx_reduction.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let mut grid = Shape::new();
    let mut labels = Vec::new();
    for db in [-12.0, -24.0, -36.0, -48.0] {
        grid = grid.rect([0.0, history_y(db), w, 1.0], fg(0.04));
        labels.push(text(format!("−{:.0}", -db)).font(SCALE).color(GHOST()).absolute(w - 20.0, history_y(db) + 2.0));
    }
    let line = history_y(corner(b));
    grid = grid.rect([0.0, line, w, 1.5], AMBER().alpha(0.8));
    let name = if matches!(b, Builtin::Limiter(_)) { "Limits from" } else { "Threshold" };
    labels.push(text(format!("{name} {:.1} dB", corner(b)).replace('-', "−")).font(SCALE).color(AMBER_TEXT()).absolute(8.0, (line - 14.0).max(2.0)));
    labels.push(text(format!("Reduction from the top, to −{REDUCTION_DB:.0} dB")).font(SCALE).color(GHOST()).absolute(8.0, H - 14.0));
    well("fx-display")
        .grow(1.0)
        .min_w(0.0)
        .child(el().absolute(0.0, 0.0).size(w, H).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(INPUT.with(|s| s.clone())).uniforms(input)))
        .child(el().absolute(0.0, 0.0).size(w, H).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(REDUCTION.with(|s| s.clone())).uniforms(reduction)))
        .child(canvas(grid.view_box(w, H)).absolute(0.0, 0.0).size(w, H))
        .children(labels)
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Threshold", history_hit, history_apply))
}

fn transfer_view(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    s.lives.fx_graph.set([H, lowest(b), pre_gain(b)]);
    let dot = el().absolute(-4.5, -4.5).size(9.0, 9.0).radius(4.5).fill(TEXT()).border(1.5, CYAN()).live_offset(&s.lives.fx_dot);
    well("fx-transfer")
        .w(H)
        .child(canvas(transfer_shape(b, H).view_box(H, H)).absolute(0.0, 0.0).size(H, H))
        .child(dot)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Transfer curve", transfer_hit, transfer_apply))
}

/// The sidechain key on the bar's right, when the effect sits on a track.
fn key_bar(s: &State, owner: Option<TrackId>, slot: usize) -> Vec<El> {
    owner.map(|id| super::fxkit::key_inline(s, id, slot)).into_iter().collect()
}

fn key_filter(b: &Builtin, owner: Option<TrackId>, slot: usize) -> Option<El> {
    owner.map(|_| knob_group("Key filter", owner, slot, b, [9, 10]))
}

fn compressor_controls(s: &State, b: &Builtin, c: &Compressor, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let set = move |label: &'static str, f: fn(&mut Compressor)| move |s: &mut State| change::<Compressor>(s, owner, slot, label, Gesture::Step, f);
    let style = picker("comp-style", &CompressorStyle::ALL, CompressorStyle::name, c.style, Some(CYAN()), move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Style", Gesture::Step, |c| c.style = v));
    let place = picker("comp-place", &Placement::ALL, Placement::name, c.placement, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Placement", Gesture::Step, |c| c.placement = v));
    let top = bar(
        [
            style,
            place,
            toggle("comp-auto-release", "Auto release", c.auto_release, CYAN(), "Release faster after short peaks and slower after long ones", set("Auto release", |c| c.auto_release = !c.auto_release)),
            toggle("comp-auto-gain", "Auto gain", c.auto_gain, CYAN(), "Make up for the gain the curve takes away", set("Auto gain", |c| c.auto_gain = !c.auto_gain)),
        ],
        key_bar(s, owner, slot),
    );
    let cards = controls(
        [knob_group("Curve", owner, slot, b, [0, 1, 4, 6]), knob_group("Timing", owner, slot, b, [2, 3, 7, 8])]
            .into_iter()
            .chain(key_filter(b, owner, slot))
            .chain([knob_group("Output", owner, slot, b, [11, 5, 12])]),
    );
    (top, cards)
}

fn gate_controls(s: &State, b: &Builtin, g: &Gate, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let duck = toggle("gate-duck", "Duck", g.duck, CYAN(), "Turn down while the key is loud instead of while it is quiet", move |s: &mut State| change::<Gate>(s, owner, slot, "Duck", Gesture::Step, |g| g.duck = !g.duck));
    let top = bar([duck], key_bar(s, owner, slot));
    let cards = controls(
        [knob_group("Curve", owner, slot, b, [0, 4, 5, 6, 7]), knob_group("Timing", owner, slot, b, [1, 2, 3, 8])]
            .into_iter()
            .chain(key_filter(b, owner, slot))
            .chain([knob_group("Output", owner, slot, b, [11])]),
    );
    (top, cards)
}

fn limiter_controls(s: &State, b: &Builtin, l: &Limiter, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let style = picker("lim-style", &LimiterStyle::ALL, LimiterStyle::name, l.style, Some(CYAN()), move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Style", Gesture::Step, |l| l.style = v));
    let dither = picker("lim-dither", &Dither::ALL, Dither::name, l.dither, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Dither", Gesture::Step, |l| l.dither = v));
    let true_peak = toggle("lim-true-peak", "True peak", l.true_peak, CYAN(), "Catch the peaks between samples too", move |s: &mut State| change::<Limiter>(s, owner, slot, "True peak", Gesture::Step, |l| l.true_peak = !l.true_peak));
    let oversampling = picker("lim-oversampling", &Oversampling::ALL, Oversampling::name, l.oversampling, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Oversampling", Gesture::Step, |l| l.oversampling = v));
    let lives = &s.lives;
    let reading = |name: &str, key: &str, live: &rune_ui::LiveText| stat(name, text("−∞").key(key).font(MONO).color(TEXT()).w(72.0).live_text(live));
    let loudness = group(
        "Output loudness",
        [
            reading("Momentary", "lim-lufs-m", &lives.fx_loudness[0]),
            reading("Short-term", "lim-lufs-s", &lives.fx_loudness[1]),
            reading("Integrated", "lim-lufs-i", &lives.fx_loudness[2]),
            reading("True peak", "lim-true-peak-db", &lives.fx_loudness[3]),
        ],
    );
    let top = bar([style, oversampling, dither, true_peak], []);
    let cards = controls([
        knob_group("Level", owner, slot, b, [0, 1]),
        knob_group("Timing", owner, slot, b, [3, 2, 4, 5]),
        loudness,
    ]);
    (top, cards)
}

/// The compressor, gate or limiter: its transfer curve with the input's live point, the input
/// level and gain reduction scrolling past, and its controls grouped by what they do.
pub fn view(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let second_param = if matches!(b, Builtin::Gate(_)) { 4 } else { 1 };
    let tip = match b {
        Builtin::Compressor(_) => "Drag the curve across for the threshold, up and down for the ratio · scroll for the threshold, Ctrl for the ratio",
        Builtin::Gate(_) => "Drag the curve across for the threshold, up and down for the range · scroll for the threshold, Ctrl for the range",
        _ => "Drag the curve across for gain, up and down for the ceiling · scroll for gain, Ctrl for the ceiling",
    };
    let curve = transfer_view(s, b, owner, slot).help(tip).on_wheel(move |s: &mut State, e: WheelEvent, _| {
        super::fxkit::wheel_param(s, owner, slot, if super::fxkit::second(e.mods) { second_param } else { 0 }, &e);
        true
    });
    let top = row().gap(12.0).child(curve).child(history(s, b, owner, slot));
    let (strip, cards) = match b {
        Builtin::Compressor(c) => compressor_controls(s, b, c, owner, slot),
        Builtin::Gate(g) => gate_controls(s, b, g, owner, slot),
        Builtin::Limiter(l) => limiter_controls(s, b, l, owner, slot),
        _ => return col().grow(1.0).min_w(0.0).gap(10.0).child(top).child(knob_row(s, b, owner, slot, "")),
    };
    editor(top, strip, cards)
}

/// The saturation's output for an input sample, before its tone filter.
fn shaped(b: &Builtin, x: f32) -> f32 {
    let Builtin::Saturation(sat) = b else { return x };
    let drive = daw_core::mix::db_to_gain(sat.drive_db);
    ((1.0 - sat.mix) * x + sat.mix * (x * drive).tanh()) * daw_core::mix::db_to_gain(sat.output_db)
}

/// Amplitude the saturation's displays reach at their edges.
const REACH: f32 = 1.25;

fn wave_y(v: f32, h: f32) -> f32 {
    h / 2.0 - (v / REACH).clamp(-1.0, 1.0) * (h / 2.0 - 4.0)
}

fn saturation_shape(b: &Builtin, side: f32) -> Shape {
    let x = |v: f32| side / 2.0 + v / REACH * side / 2.0;
    let mut sh = Shape::new().rect([side / 2.0, 0.0, 1.0, side], fg(0.06)).rect([0.0, side / 2.0, side, 1.0], fg(0.06));
    for v in [-1.0, 1.0] {
        sh = sh.rect([x(v), 0.0, 1.0, side], fg(0.04)).rect([0.0, wave_y(v, side), side, 1.0], fg(0.04));
    }
    sh = sh.stroke(vec![[0.0, side], [side, 0.0]], 1.0, fg(0.12));
    let line: Vec<[f32; 2]> = (0..=200).map(|i| -REACH + 2.0 * REACH * i as f32 / 200.0).map(|v| [x(v), wave_y(shaped(b, v), side)]).collect();
    sh.stroke(line, 2.0, AMBER())
}

fn wave_shape(b: &Builtin, w: f32) -> Shape {
    let n = 400;
    let at = |i: usize| i as f32 / n as f32;
    let input = |t: f32| 0.9 * (t * std::f32::consts::TAU * 2.0).sin();
    let mut sh = Shape::new().rect([0.0, H / 2.0, w, 1.0], fg(0.08));
    for v in [-1.0, 1.0] {
        sh = sh.rect([0.0, wave_y(v, H), w, 1.0], fg(0.04));
    }
    let dry: Vec<[f32; 2]> = (0..=n).map(|i| [at(i) * w, wave_y(input(at(i)), H)]).collect();
    let wet: Vec<[f32; 2]> = (0..=n).map(|i| [at(i) * w, wave_y(shaped(b, input(at(i))), H)]).collect();
    under(sh.stroke(dry, 1.0, fg(0.25)), &wet, H / 2.0, AMBER().alpha(0.1)).stroke(wet, 2.0, AMBER())
}

fn drive_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn output_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(1)
}

/// Up and down on the curve drives harder; on the wave, it sets the output level.
fn saturation_apply(b: &mut Builtin, h: u8, _: [f32; 2], [_, dy]: [f32; 2], _: [f32; 2], _: bool) {
    let Builtin::Saturation(sat) = b else { return };
    if h == 0 {
        sat.drive_db = (sat.drive_db - dy * 0.2).clamp(0.0, 36.0);
    } else {
        sat.output_db = (sat.output_db - dy * 0.15).clamp(-24.0, 12.0);
    }
}

/// The saturation: its transfer curve and a sine wave through it.
pub fn saturation(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    s.lives.fx_graph.set([0.0, -60.0, 0.0]);
    let w = s.lives.fx_size.get()[0].max(120.0);
    let curve = well("fx-transfer")
        .w(H)
        .child(canvas(saturation_shape(b, H).view_box(H, H)).absolute(0.0, 0.0).size(H, H))
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drive", drive_hit, saturation_apply));
    let wave = well("fx-display")
        .grow(1.0)
        .min_w(0.0)
        .child(canvas(wave_shape(b, w).view_box(w, H)).absolute(0.0, 0.0).size(w, H))
        .child(text("A sine through it").font(SCALE).color(GHOST()).absolute(8.0, 4.0))
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Output", output_hit, saturation_apply));
    let top = row().gap(12.0).child(curve).child(wave);
    col().grow(1.0).min_w(0.0).gap(10.0).child(top).child(knob_row(s, b, owner, slot, "Drag the curve up for more drive, the wave for the output level"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_the_curve_moves_threshold_and_ratio_within_range() {
        let mut b = Builtin::new("Compressor").unwrap();
        transfer_apply(&mut b, 0, [0.0; 2], [H / 6.0, 50.0], [H, H], false);
        let Builtin::Compressor(c) = b else { panic!() };
        assert!((c.threshold_db - -8.0).abs() < 1e-3, "{}", c.threshold_db);
        assert!(c.ratio > 4.0);
        transfer_apply(&mut b, 0, [0.0; 2], [H * 10.0, -1e4], [H, H], false);
        let Builtin::Compressor(c) = b else { panic!() };
        assert_eq!((c.threshold_db, c.ratio), (0.0, 1.0));
        let mut l = Builtin::new("Limiter").unwrap();
        transfer_apply(&mut l, 0, [0.0; 2], [-H / 8.0, 0.0], [H, H], false);
        let Builtin::Limiter(l) = l else { panic!() };
        assert!((l.gain_db - 6.0).abs() < 1e-3, "moving the corner left lifts the gain: {}", l.gain_db);
    }
}
