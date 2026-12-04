//! Graphical editors for the compressor, gate, limiter and saturation: a transfer curve to
//! drag, a scrolling history of level and gain reduction (or the shaped wave), and knobs.

use super::fxkit::{bar, card, change, circle, controls, editor, group, grab, knob_group, knob_row, knobs, picker, ring, toggle, under, well};
use super::fxkit::ModDrops;
use crate::app::State;
use crate::kit::{Gesture, stat};
use crate::lives::{HISTORY_DB, REDUCTION_DB};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Channels, CompCharacter, Compressor, CompressorStyle, Dither, DynamicsMode, Gate, GateStyle, Limiter, LimiterStyle, LoudnessTarget, Oversampling, PULSES, Shaping, SideChain, SideShape, Trigger, pulse_name};
use daw_dsp::detect::Curve;
use rune_ui::{Cursor, Drag, El, ElementShader, Shape, ShaderSpec, ShaderUniforms, Tx, WheelEvent, canvas, el, row, text};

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
        Builtin::Compressor(c) => x + daw_dsp::compressor_db(c, x),
        Builtin::Gate(g) if g.style == GateStyle::Ducking => x + g.range_db - gate_curve(g).gain(x),
        Builtin::Gate(g) if g.style == GateStyle::Upward => x + gate_curve(g).gain(x) - g.range_db,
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

fn history_y(db: f32, h: f32) -> f32 {
    h * (1.0 - ((db + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0))
}

fn history_hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(1)
}

/// Drag the threshold line up and down, or for the limiter, where limiting starts.
fn history_apply(b: &mut Builtin, _: u8, _: [f32; 2], [_, dy]: [f32; 2], [_, h]: [f32; 2], _: bool) {
    let by = dy / h.max(1.0) * HISTORY_DB;
    match b {
        Builtin::Compressor(c) => c.threshold_db = (c.threshold_db - by).clamp(-60.0, 0.0),
        Builtin::Gate(g) => g.threshold_db = (g.threshold_db - by).clamp(-80.0, 0.0),
        Builtin::Limiter(l) => l.gain_db = (l.gain_db + by).clamp(0.0, 24.0),
        _ => {}
    }
}

fn history(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    let w = s.lives.fx_size.get()[0].max(120.0);
    let h = super::fxkit::display_h(s);
    let input = s.lives.fx_history.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let reduction = s.lives.fx_reduction.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let mut grid = Shape::new();
    let mut labels = Vec::new();
    for db in [-12.0, -24.0, -36.0, -48.0] {
        grid = grid.rect([0.0, history_y(db, h), w, 1.0], fg(0.04));
        labels.push(text(format!("−{:.0}", -db)).font(SCALE).color(GHOST()).absolute(w - 20.0, history_y(db, h) + 2.0));
    }
    let line = history_y(corner(b), h);
    grid = grid.rect([0.0, line, w, 1.5], AMBER().alpha(0.8));
    let name = if matches!(b, Builtin::Limiter(_)) { "Limits from" } else { "Threshold" };
    let at = if line < 20.0 { line + 5.0 } else { line - 19.0 };
    labels.push(super::fxkit::tag(format!("{name} {:.1} dB", corner(b)).replace('-', "−"), AMBER_TEXT(), 6.0, at));
    labels.push(super::fxkit::tag(format!("Reduction from the top, to −{REDUCTION_DB:.0} dB"), GHOST(), 6.0, h - 19.0));
    well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .child(el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(INPUT.with(|s| s.clone())).uniforms(input)))
        .child(el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(REDUCTION.with(|s| s.clone())).uniforms(reduction)))
        .child(canvas(grid.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .children(labels)
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Threshold", history_hit, history_apply))
        .mod_drops(owner, slot, level_target)
}

/// What a modulation source dropped on the graphs moves: the threshold, or the limiter's gain.
fn level_target(b: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<usize> {
    super::fxkit::param_named(b, "Threshold").or_else(|| super::fxkit::param_named(b, "Gain"))
}

fn transfer_view(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    let h = super::fxkit::display_h(s);
    s.lives.fx_graph.set([h, lowest(b), pre_gain(b)]);
    let dot = el().absolute(-4.5, -4.5).size(9.0, 9.0).radius(4.5).fill(TEXT()).border(1.5, CYAN()).live_offset(&s.lives.fx_dot);
    well("fx-transfer", h)
        .w(h)
        .child(canvas(transfer_shape(b, h).view_box(h, h)).absolute(0.0, 0.0).size(h, h))
        .child(dot)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Transfer curve", transfer_hit, transfer_apply))
        .mod_drops(owner, slot, level_target)
}

/// The sidechain key on the bar's right, when the effect sits on a track.
pub(super) fn key_bar(s: &State, owner: Option<TrackId>, slot: usize) -> Vec<El> {
    owner.map(|id| super::fxkit::key_inline(s, id, slot)).into_iter().collect()
}


fn compressor_controls(s: &State, b: &Builtin, c: &Compressor, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let set = move |label: &'static str, f: fn(&mut Compressor)| move |s: &mut State| change::<Compressor>(s, owner, slot, label, Gesture::Step, f);
    let style = picker("comp-style", &CompressorStyle::ALL, CompressorStyle::name, c.style, Some(CYAN()), move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Style", Gesture::Step, |c| c.style = v));
    let place = picker("comp-place", &Channels::ALL, Channels::name, c.placement, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Placement", Gesture::Step, |c| c.placement = v));
    let character = picker("comp-character", &CompCharacter::ALL, CompCharacter::name, c.character, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Character", Gesture::Step, |c| c.character = v));
    let oversampling = picker("comp-oversampling", &Oversampling::ALL, Oversampling::name, c.oversampling, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Oversampling", Gesture::Step, |c| c.oversampling = v));
    let top = bar(
        [
            style,
            place,
            toggle("comp-auto-threshold", "Auto threshold", c.auto_threshold, CYAN(), "Move the threshold with the input's long term level", set("Auto threshold", |c| c.auto_threshold = !c.auto_threshold)),
            toggle("comp-auto-release", "Auto release", c.auto_release, CYAN(), "Release faster after short peaks and slower after long ones", set("Auto release", |c| c.auto_release = !c.auto_release)),
            toggle("comp-auto-gain", "Auto gain", c.auto_gain, CYAN(), "Make up for the gain the curve takes away", set("Auto gain", |c| c.auto_gain = !c.auto_gain)),
        ],
        key_bar(s, owner, slot),
    );
    let on = c.character != CompCharacter::Off;
    let after = on.then(|| toggle("comp-after", "After", c.character_after, CYAN(), "Colour after compressing rather than before", set("Character after", |c| c.character_after = !c.character_after)));
    let pickers = rune_ui::col().gap(6.0).w(170.0).child(character).child(oversampling).children(after);
    let colour = group("Character", std::iter::once(pickers).chain(on.then(|| super::fxkit::knobs(owner, slot, b, [14])).into_iter().flatten()));
    let cards = controls(
        [
            knob_group("Curve", owner, slot, b, [0, 1, 4, 6]),
            knob_group("Timing", owner, slot, b, [2, 3, 7, 8]),
            side_card(c.side, owner, slot),
            knob_group("Detector", owner, slot, b, [9, 10, 11]),
        ]
        .into_iter()
        .chain(side_bands(b, owner, slot))
        .chain([knob_group("Gain", owner, slot, b, [13, 5, 12, 15]), colour]),
    );
    (top, cards)
}

/// What the detector hears: the trigger, the pulse's length or a new EQ band, and audition.
/// Change the side chain of whichever effect is in the slot.
fn side_change(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, f: impl FnOnce(&mut SideChain)) {
    s.change_builtin(owner, slot, label, Gesture::Step, |b| {
        if let Some(side) = b.side_mut() {
            f(side);
        }
    });
}

fn side_card(side: SideChain, owner: Option<TrackId>, slot: usize) -> El {
    let trigger = picker("comp-trigger", &Trigger::ALL, Trigger::name, side.trigger, None, move |s: &mut State, v| side_change(s, owner, slot, "Trigger", |c| c.trigger = v));
    let third = match side.trigger {
        Trigger::Pulse => picker("comp-pulse", &PULSES, pulse_name, PULSES.into_iter().find(|p| (p - side.pulse).abs() < 1e-4).unwrap_or(1.0), None, move |s: &mut State, v| {
            side_change(s, owner, slot, "Pulse", |c| c.pulse = v)
        }),
        Trigger::Sound if side.eq.iter().any(|b| !b.used) => {
            crate::kit::text_button("comp-side-add", "+ EQ band", None).help("Add a band to the EQ on what the detector hears").on_press(move |s: &mut State| side_change(s, owner, slot, "Side chain band", |c| {
                c.add();
            }))
        }
        _ => el(),
    };
    let audition = toggle("comp-audition", "Audition", side.audition, AMBER(), "Play what the detector hears", move |s: &mut State| side_change(s, owner, slot, "Audition", |c| c.audition = !c.audition));
    group("Side chain", [rune_ui::col().gap(6.0).w(190.0).child(trigger).child(audition).child(third)])
}

/// A card for each side chain EQ band in use: its shape (press to change), remove, and dials.
fn side_bands(b: &Builtin, owner: Option<TrackId>, slot: usize) -> Vec<El> {
    let (Some(side), Some(first)) = (b.side(), b.side_params()) else { return Vec::new() };
    if side.trigger != Trigger::Sound {
        return Vec::new();
    }
    side
        .eq
        .iter()
        .enumerate()
        .filter(|(_, band)| band.used)
        .map(|(k, band)| {
            let next = SideShape::ALL[(SideShape::ALL.iter().position(|s| *s == band.shape).unwrap_or(0) + 1) % SideShape::ALL.len()];
            let shape = text(format!("SIDE {} · {}", k + 1, band.shape.name().to_uppercase()))
                .key(format!("comp-side-shape-{k}"))
                .font(TINY)
                .color(CYAN_TEXT())
                .role("button")
                .focusable(true)
                .help("Change the band's shape")
                .on_press(move |s: &mut State| side_change(s, owner, slot, "Side chain band shape", move |c| c.eq[k].shape = next));
            let remove = text("×").key(format!("comp-side-remove-{k}")).font(SMALL).color(FAINT()).role("button").focusable(true).help("Remove the band").on_press(move |s: &mut State| {
                side_change(s, owner, slot, "Remove side chain band", move |c| c.eq[k].used = false)
            });
            let base = first + 3 * k;
            let dials: Vec<usize> = if matches!(band.shape, SideShape::LowCut | SideShape::HighCut) { vec![base, base + 2] } else { vec![base, base + 1, base + 2] };
            card(row().w_full().gap(6.0).child(shape).child(el().grow(1.0)).child(remove), knobs(owner, slot, b, dials))
        })
        .collect()
}

fn gate_controls(s: &State, b: &Builtin, g: &Gate, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let style = picker("gate-style", &GateStyle::ALL, GateStyle::name, g.style, Some(CYAN()), move |s: &mut State, v| change::<Gate>(s, owner, slot, "Style", Gesture::Step, |g| g.style = v));
    let place = picker("gate-place", &Channels::ALL, Channels::name, g.placement, None, move |s: &mut State, v| change::<Gate>(s, owner, slot, "Placement", Gesture::Step, |g| g.placement = v));
    let oversampling = picker("gate-oversampling", &Oversampling::ALL, Oversampling::name, g.oversampling, None, move |s: &mut State, v| change::<Gate>(s, owner, slot, "Oversampling", Gesture::Step, |g| g.oversampling = v));
    let top = bar([style, place, oversampling], key_bar(s, owner, slot));
    let cards = controls(
        [
            knob_group("Curve", owner, slot, b, [0, 4, 5, 6, 7]),
            knob_group("Timing", owner, slot, b, [1, 2, 3, 8]),
            side_card(g.side, owner, slot),
            knob_group("Detector", owner, slot, b, [9, 10, 14]),
        ]
        .into_iter()
        .chain(side_bands(b, owner, slot))
        .chain([knob_group("Gain", owner, slot, b, [12, 11, 13])]),
    );
    (top, cards)
}

fn limiter_controls(s: &State, b: &Builtin, l: &Limiter, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let style = picker("lim-style", &LimiterStyle::ALL, LimiterStyle::name, l.style, Some(CYAN()), move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Style", Gesture::Step, |l| l.style = v));
    let dither = picker("lim-dither", &Dither::ALL, Dither::name, l.dither, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Dither", Gesture::Step, |l| l.dither = v));
    let true_peak = toggle("lim-true-peak", "True peak", l.true_peak, CYAN(), "Catch the peaks between samples too", move |s: &mut State| change::<Limiter>(s, owner, slot, "True peak", Gesture::Step, |l| l.true_peak = !l.true_peak));
    let oversampling = picker("lim-oversampling", &Oversampling::ALL, Oversampling::name, l.oversampling, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Oversampling", Gesture::Step, |l| l.oversampling = v));
    let shaping = picker("lim-shaping", &Shaping::ALL, Shaping::name, l.shaping, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Noise shaping", Gesture::Step, |l| l.shaping = v));
    let target = picker("lim-target", &LoudnessTarget::ALL, LoudnessTarget::name, l.target, None, move |s: &mut State, v| change::<Limiter>(s, owner, slot, "Loudness target", Gesture::Step, |l| l.target = v));
    let set = move |label: &'static str, f: fn(&mut Limiter)| move |s: &mut State| change::<Limiter>(s, owner, slot, label, Gesture::Step, f);
    let dc = toggle("lim-dc", "DC filter", l.dc_filter, CYAN(), "Take out any offset from zero before limiting", set("DC filter", |l| l.dc_filter = !l.dc_filter));
    let unity = toggle("lim-unity", "Unity gain", l.unity, CYAN(), "Turn the output back down by the gain, to hear the limiting at the same loudness", set("Unity gain", |l| l.unity = !l.unity));
    let audition = toggle("lim-audition", "Audition", l.audition, AMBER(), "Play only what it takes away", set("Audition", |l| l.audition = !l.audition));
    let lives = &s.lives;
    let reading = |name: &str, key: &str, live: &rune_ui::LiveText| stat(name, text("−∞").key(key).font(MONO).color(TEXT()).w(72.0).live_text(live));
    let loudness = group(
        "Output loudness",
        [
            reading("Momentary", "lim-lufs-m", &lives.fx_loudness[0]),
            reading("Short-term", "lim-lufs-s", &lives.fx_loudness[1]),
            reading("Integrated", "lim-lufs-i", &lives.fx_loudness[2]),
            reading("True peak", "lim-true-peak-db", &lives.fx_loudness[3]),
        ]
        .into_iter()
        .chain(l.target.lufs().map(|v| stat("Target", text(format!("{v:.0}").replace('-', "−")).key("lim-target-lufs").font(MONO).color(AMBER_TEXT()).w(56.0)))),
    );
    let top = bar([style, oversampling, true_peak, dc, unity, audition], key_bar(s, owner, slot));
    let output = group("Output", [rune_ui::col().gap(6.0).w(220.0).child(dither).children((l.dither != Dither::Off).then_some(shaping)).child(target)]);
    let cards = controls([
        knob_group("Level", owner, slot, b, [0, 1]),
        knob_group("Timing", owner, slot, b, [3, 2, 4]),
        knob_group("Link", owner, slot, b, [5, 6]),
        output,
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
        _ => (bar([], []), knob_row(s, b, owner, slot)),
    };
    editor(s, owner, slot, top, strip, cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_dropped_on_the_graphs_move_the_level() {
        let name = |kind: &str| {
            let b = Builtin::new(kind).unwrap();
            level_target(&b, [0.0; 2], [1.0; 2]).map(|i| b.params()[i].name)
        };
        assert_eq!(name("Compressor"), Some("Threshold"));
        assert_eq!(name("Gate"), Some("Threshold"));
        assert_eq!(name("Limiter"), Some("Gain"));
        let mut m = daw_core::fx::Multiband::default();
        m.bands[0] = daw_core::fx::DynBand { used: true, low: 10.0, high: 30_000.0, ..m.bands[0] };
        let b = Builtin::Multiband(m);
        let i = super::super::multiband::threshold_target(&b, [10.0, 0.0], [1000.0, 300.0]).unwrap();
        assert_eq!(b.params()[i].name, "Band 1 Threshold");
    }
    use crate::views::fxkit::H;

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
