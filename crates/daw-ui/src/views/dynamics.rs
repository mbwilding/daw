//! Graphical editors for the compressor, gate, limiter and saturation: a transfer curve to
//! drag, a scrolling history of level and gain reduction (or the shaped wave), and knobs.

use super::fx::{circle, param_knob, ring, sidechain, under};
use crate::app::State;
use crate::kit::Gesture;
use crate::lives::{HISTORY_DB, REDUCTION_DB};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::Builtin;
use rune_ui::{Cursor, Drag, El, ElementShader, Phase, Shape, ShaderSpec, ShaderUniforms, Tx, canvas, col, el, row, text};

/// How tall the editors' displays are, and how wide the transfer curve.
pub const H: f32 = 196.0;

thread_local! {
    static INPUT: ShaderSpec = ShaderSpec::new(include_str!("spectrum.wgsl"));
    static REDUCTION: ShaderSpec = ShaderSpec::new(include_str!("reduction.wgsl"));
}

/// Which handle a press at a point in an area of a size picks up.
pub type Hit = fn(&Builtin, [f32; 2], [f32; 2]) -> Option<u8>;
/// Set a built-in, as it was when the drag began, for a handle moved by an offset within an
/// area of a size, from where it was picked up, finely with Shift.
pub type Apply = fn(&mut Builtin, u8, [f32; 2], [f32; 2], [f32; 2], bool);

/// Drag a handle of a built-in's display: one undo step per drag.
#[allow(clippy::too_many_arguments)]
pub fn grab(s: &mut State, d: &Drag, tx: &Tx, owner: Option<TrackId>, slot: usize, label: &'static str, hit: Hit, apply: Apply) {
    match d.phase {
        Phase::Down => {
            let Some(b) = s.chain(owner).get(slot).and_then(|x| x.builtin) else { return };
            let Some(h) = hit(&b, [d.start_x, d.start_y], [d.w, d.h]) else { return };
            s.fx_grab = Some((h, b));
            s.change_builtin(owner, slot, label, Gesture::Begin, |_| {});
        }
        Phase::Move => {
            let Some((h, start)) = s.fx_grab else { return };
            let fine = tx.mods().shift;
            let k = if fine { 0.15 } else { 1.0 };
            let (from, by, size) = ([d.start_x, d.start_y], [d.dx * k, d.dy * k], [d.w, d.h]);
            s.change_builtin(owner, slot, label, Gesture::Update, |b| {
                *b = start;
                apply(b, h, from, by, size, fine);
            });
        }
        Phase::Up => {
            if s.fx_grab.take().is_some() {
                s.change_builtin(owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

/// The quietest level the transfer curve shows.
fn lowest(b: &Builtin) -> f32 {
    match b {
        Builtin::Gate(_) => -80.0,
        Builtin::Limiter(_) => -48.0,
        _ => -60.0,
    }
}

/// The output level for an input level, both in dB, before makeup.
fn transfer(b: &Builtin, x: f32) -> f32 {
    match b {
        Builtin::Compressor(c) => x + daw_dsp::compression_db(c.threshold_db, c.ratio, c.knee_db, x),
        Builtin::Gate(g) if x < g.threshold_db => x + g.range_db,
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
    if let Builtin::Compressor(c) = b
        && c.knee_db > 0.0
    {
        let (a, z) = (x(c.threshold_db - c.knee_db / 2.0), x(c.threshold_db + c.knee_db / 2.0));
        sh = sh.rect([a, 0.0, (z - a).max(1.0), side], CYAN().alpha(0.06));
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

fn well(key: &str) -> El {
    el().key(key).h(H).radius(10.0).clip_rounded(10.0).fill(WELL().alpha(0.9)).border(1.0, fg(0.06))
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

pub fn knob_row(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize, hint: &str) -> El {
    let knobs = row().gap(6.0).children((0..b.params().len()).map(|i| param_knob(owner, slot, b, i)));
    let key = match owner {
        Some(id) if b.keyable() => Some(sidechain(s, id, slot)),
        _ => None,
    };
    row().gap(18.0).center_y().child(knobs).children(key).child(text(hint.to_string()).font(SMALL).color(FAINT()).grow(1.0).wrap())
}

/// The compressor, gate or limiter: its transfer curve with the input's live point, and the
/// input level and gain reduction scrolling past.
pub fn view(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let hint = match b {
        Builtin::Limiter(_) => "Drag the curve: across for gain, up and down for the ceiling",
        Builtin::Gate(_) => "Drag the curve: across for the threshold, up and down for the range",
        _ => "Drag the curve: across for the threshold, up and down for the ratio",
    };
    let top = row().gap(12.0).child(transfer_view(s, b, owner, slot)).child(history(s, b, owner, slot));
    col().grow(1.0).min_w(0.0).gap(10.0).child(top).child(knob_row(s, b, owner, slot, hint))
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
