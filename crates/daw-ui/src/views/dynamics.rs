//! Graphical editors for the compressor, gate, limiter and saturation: a transfer curve to
//! drag, a scrolling history of level and gain reduction (or the shaped wave), and knobs.

use super::fx_kit::{bar, card, change, circle, controls, editor, group, grab, knob_group, knob_row, knobs, picker, ring, toggle, under, well};
use super::fx_kit::ModDrops;
use crate::app::State;
use crate::kit::Gesture;
use crate::lives::{HISTORY_DB, REDUCTION_DB};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, COMPRESSOR_BANDS, COMPRESSOR_EXTRA, COMPRESSOR_MORE, Channels, CompCharacter, Compressor, CompressorStyle, DynamicsMode, FilterShape, GATE_EXTRA, GATE_MORE, Gate, GateStyle, MAX_LOOKAHEADS, Oversampling, PULSES, Placement, SideChain, Trigger, max_lookahead_name, pulse_name, slope_name};
use daw_dsp::detect::Curve;
use rune_ui::{Cursor, Drag, El, ElementShader, Shape, ShaderSpec, ShaderUniforms, Tx, WheelEvent, canvas, el, row, text};

thread_local! {
    static INPUT: ShaderSpec = ShaderSpec::new(daw_gui::fx_kit::SPECTRUM_WGSL);
    static REDUCTION: ShaderSpec = ShaderSpec::new(include_str!("reduction.wgsl"));
    static OUTPUT: ShaderSpec = ShaderSpec::new(include_str!("output.wgsl"));
}

/// The quietest level the transfer curve shows.
fn lowest(b: &Builtin) -> f32 {
    match b {
        Builtin::Gate(_) => -80.0,
        Builtin::Limiter(_) => -48.0,
        Builtin::Clipper(_) => -24.0,
        _ => -60.0,
    }
}

fn gate_curve(g: &Gate) -> Curve {
    Curve { threshold: g.threshold_db, ratio: g.ratio, knee: g.knee_db, range: g.range_db.min(-0.01), mode: DynamicsMode::Expand }
}

/// The upward gate's curve: lifting above its own threshold, no further than the range.
fn lift_curve(g: &Gate) -> Curve {
    Curve { threshold: g.up_threshold_db, ratio: g.up_ratio, knee: g.knee_db, range: (-g.range_db).max(0.01), mode: DynamicsMode::Expand }
}

/// The output level for an input level, both in dB, before makeup.
fn transfer(b: &Builtin, x: f32) -> f32 {
    match b {
        Builtin::Compressor(c) => x + daw_dsp::compressor_db(c, x),
        Builtin::Gate(g) if g.style == GateStyle::Ducking => x + g.range_db - gate_curve(g).gain(x),
        Builtin::Gate(g) if g.style == GateStyle::Upward => x + lift_curve(g).gain(x),
        Builtin::Gate(g) => x + gate_curve(g).gain(x),
        Builtin::Limiter(l) => (x + l.gain_db).min(l.ceiling_db),
        Builtin::Clipper(c) => 20.0 * daw_dsp::clip_sample(c, 10f32.powf((x + c.input_db) / 20.0)).max(1e-9).log10(),
        _ => x,
    }
}

/// The input level where the curve bends.
fn corner(b: &Builtin) -> f32 {
    match b {
        Builtin::Compressor(c) => c.threshold_db,
        Builtin::Gate(g) if g.style == GateStyle::Upward => g.up_threshold_db,
        Builtin::Gate(g) => g.threshold_db,
        Builtin::DeEsser(d) => d.threshold_db,
        Builtin::Limiter(l) => l.ceiling_db - l.gain_db,
        Builtin::Clipper(c) => c.ceiling_db - c.input_db,
        _ => 0.0,
    }
}

/// How much the input is lifted before the detector, which moves the curve's live point.
fn pre_gain(b: &Builtin) -> f32 {
    match b {
        Builtin::Limiter(l) => l.gain_db,
        Builtin::Clipper(c) => c.input_db,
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
        Builtin::Gate(g) if g.style == GateStyle::Upward => {
            g.up_threshold_db = (g.up_threshold_db + dx * per).clamp(-60.0, 0.0);
            g.range_db = (g.range_db + dy * per).clamp(-80.0, 0.0);
        }
        Builtin::Gate(g) => {
            g.threshold_db = (g.threshold_db + dx * per).clamp(-80.0, 0.0);
            g.range_db = (g.range_db - dy * per).clamp(-80.0, 0.0);
        }
        Builtin::Limiter(l) => {
            l.gain_db = (l.gain_db - dx * per).clamp(0.0, 24.0);
            l.ceiling_db = (l.ceiling_db - dy * per).clamp(-24.0, 0.0);
        }
        Builtin::Clipper(c) => {
            c.input_db = (c.input_db - dx * per).clamp(-12.0, 24.0);
            c.ceiling_db = (c.ceiling_db - dy * per).clamp(-24.0, 0.0);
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
        Builtin::Gate(g) if g.style == GateStyle::Upward => g.up_threshold_db = (g.up_threshold_db - by).clamp(-60.0, 0.0),
        Builtin::Gate(g) => g.threshold_db = (g.threshold_db - by).clamp(-80.0, 0.0),
        Builtin::DeEsser(d) => d.threshold_db = (d.threshold_db - by).clamp(-60.0, 0.0),
        Builtin::Limiter(l) => l.gain_db = (l.gain_db + by).clamp(0.0, 24.0),
        Builtin::Clipper(c) => c.input_db = (c.input_db + by).clamp(-12.0, 24.0),
        _ => {}
    }
}

/// As [`history_apply`], the limiter's ceiling moving the other way, as Alt does.
fn history_apply_linked(b: &mut Builtin, h: u8, from: [f32; 2], by: [f32; 2], size: [f32; 2], fine: bool) {
    let start = *b;
    history_apply(b, h, from, by, size, fine);
    if let (Builtin::Limiter(l), Builtin::Limiter(was)) = (b, start) {
        super::limiter::link_ceiling(l, &was);
    }
}

fn history(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    history_in(s, b, owner, slot, "fx-display", s.fx_lives.size.get()[0].max(120.0))
}

/// The input level and gain reduction scrolling past, `w` wide, with the threshold to drag.
pub(super) fn history_in(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize, key: &str, w: f32) -> El {
    let h = super::fx_kit::display_h(s);
    s.fx_lives.scroll.set(match b {
        Builtin::Limiter(l) => Some(l.meter.display),
        Builtin::Clipper(_) | Builtin::Transient(_) => Some(daw_core::fx::DisplayMode::default()),
        _ => None,
    });
    s.fx_lives.set_history_size([w, h]);
    let input = s.fx_lives.history.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let reduction = s.fx_lives.reduction.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let mut grid = Shape::new();
    let mut labels = Vec::new();
    for db in [-12.0, -24.0, -36.0, -48.0] {
        grid = grid.rect([0.0, history_y(db, h), w, 1.0], fg(0.04));
        labels.push(text(format!("−{:.0}", -db)).font(SCALE).color(GHOST()).absolute(w - 20.0, history_y(db, h) + 2.0));
    }
    let threshold = !matches!(b, Builtin::Transient(_));
    let line = history_y(corner(b), h);
    if threshold {
        grid = grid.rect([0.0, line, w, 1.5], AMBER().alpha(0.8));
    }
    let name = match b {
        Builtin::Limiter(_) => "Limits from",
        Builtin::Clipper(_) => "Clips from",
        _ => "Threshold",
    };
    let at = if line < 20.0 { line + 5.0 } else { line - 19.0 };
    if threshold {
        labels.push(super::fx_kit::tag(format!("{name} {:.1} dB", corner(b)).replace('-', "−"), AMBER_TEXT(), 6.0, at));
    } else {
        labels.push(super::fx_kit::tag("Input, with the output over it".to_string(), GHOST(), 6.0, 5.0));
    }
    labels.push(super::fx_kit::tag(format!("Reduction from the top, to −{REDUCTION_DB:.0} dB"), GHOST(), 6.0, h - 19.0));
    let layer = |spec: &'static std::thread::LocalKey<ShaderSpec>, u: ShaderUniforms| el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(spec.with(|s| s.clone())).uniforms(u));
    let output = match b {
        Builtin::Limiter(l) => {
            s.fx_lives.lift.set(if l.unity { l.gain_db } else { 0.0 });
            Some(layer(&OUTPUT, s.fx_lives.output.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l))))
        }
        Builtin::Clipper(c) => {
            s.fx_lives.lift.set(if c.unity { c.input_db } else { 0.0 });
            Some(layer(&OUTPUT, s.fx_lives.output.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l))))
        }
        Builtin::Transient(_) => {
            s.fx_lives.lift.set(0.0);
            Some(layer(&OUTPUT, s.fx_lives.output.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l))))
        }
        _ => None,
    };
    let peaks = output.is_some().then(|| s.fx_lives.labels.iter().map(|(at, live)| super::limiter::peak_label(at, live)));
    well(key, h)
        .grow(1.0)
        .min_w(0.0)
        .child(layer(&INPUT, input))
        .children(output)
        .child(layer(&REDUCTION, reduction))
        .child(canvas(grid.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .children(labels)
        .children(peaks.into_iter().flatten())
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let apply = if tx.mods().alt { history_apply_linked } else { history_apply };
            grab(s, d, tx, owner, slot, "Threshold", history_hit, apply)
        })
        .mod_drops::<State>(owner, slot, level_target)
}

/// What a modulation source dropped on the graphs moves: the threshold, or the limiter's gain.
fn level_target(b: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<usize> {
    let threshold = if matches!(b, Builtin::Gate(g) if g.style == GateStyle::Upward) { "Up threshold" } else { "Threshold" };
    super::fx_kit::param_named(b, threshold).or_else(|| super::fx_kit::param_named(b, "Gain")).or_else(|| super::fx_kit::param_named(b, "Input"))
}

fn transfer_view(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize, h: f32) -> El {
    s.fx_lives.graph.set([h, lowest(b), pre_gain(b)]);
    let dot = el().absolute(-4.5, -4.5).size(9.0, 9.0).radius(4.5).fill(TEXT()).border(1.5, CYAN()).live_offset(&s.fx_lives.dot);
    well("fx-transfer", h)
        .w(h)
        .child(canvas(transfer_shape(b, h).view_box(h, h)).absolute(0.0, 0.0).size(h, h))
        .child(dot)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Transfer curve", transfer_hit, transfer_apply))
        .mod_drops::<State>(owner, slot, level_target)
}

/// The sidechain key on the bar's right, when the effect sits on a track.
pub(super) fn key_bar(s: &State, owner: Option<TrackId>, slot: usize) -> Vec<El> {
    owner.map(|id| super::fx_kit::key_inline(s, id, slot)).into_iter().collect()
}


fn compressor_controls(s: &State, b: &Builtin, c: &Compressor, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let set = move |label: &'static str, f: fn(&mut Compressor)| move |s: &mut State| change::<Compressor>(s, owner, slot, label, Gesture::Step, f);
    let style = picker("comp-style", &CompressorStyle::ALL, CompressorStyle::name, c.style, Some(CYAN()), move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Style", Gesture::Step, |c| c.style = v));
    let place = picker("comp-place", &Channels::ALL, Channels::name, c.placement, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Placement", Gesture::Step, |c| c.placement = v));
    let character = picker("comp-character", &CompCharacter::ALL, CompCharacter::name, c.character, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Character", Gesture::Step, |c| c.character = v));
    let oversampling = picker("comp-oversampling", &Oversampling::ALL, Oversampling::name, c.oversampling, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Oversampling", Gesture::Step, |c| c.oversampling = v));
    let latency = picker("comp-max-lookahead", &MAX_LOOKAHEADS, max_lookahead_name, c.max_lookahead_ms, None, move |s: &mut State, v| change::<Compressor>(s, owner, slot, "Lookahead latency", Gesture::Step, |c| c.max_lookahead_ms = v));
    let top = bar(
        [
            style,
            place,
            toggle("comp-auto-threshold", "Auto threshold", c.auto_threshold, CYAN(), "Move the threshold with the input's long term level", set("Auto threshold", |c| c.auto_threshold = !c.auto_threshold)),
            toggle("comp-auto-release", "Auto release", c.auto_release, CYAN(), "Release faster after short peaks and slower after long ones", set("Auto release", |c| c.auto_release = !c.auto_release)),
            toggle("comp-auto-gain", "Auto gain", c.auto_gain, CYAN(), "Make up for the gain the curve takes away", set("Auto gain", |c| c.auto_gain = !c.auto_gain)),
            toggle("comp-listen", "Listen", c.listen, AMBER(), "Hear only what it takes away, to hear what sets it off and how hard", set("Listen", |c| c.listen = !c.listen)),
        ],
        key_bar(s, owner, slot),
    );
    let on = c.character != CompCharacter::Off;
    let after = on.then(|| toggle("comp-after", "After", c.character_after, CYAN(), "Colour after compressing rather than before", set("Character after", |c| c.character_after = !c.character_after)));
    let pickers = rune_ui::col().gap(6.0).w(170.0).child(character).child(oversampling).children(after);
    let colour = group("Character", std::iter::once(pickers).chain(on.then(|| super::fx_kit::knobs(owner, slot, b, [14])).into_iter().flatten()));
    let limit = c.limits().then(|| rune_ui::text("LIMIT").font(TINY).color(AMBER()).help("The ratio at its top limits: nothing passes the threshold"));
    let curve = group("Curve", super::fx_kit::knobs(owner, slot, b, [0, 1, 4, 6]).into_iter().chain(limit));
    let max = (c.style == CompressorStyle::ToTheMax).then(|| {
        [
            knob_group("Bands", owner, slot, b, [COMPRESSOR_BANDS, COMPRESSOR_BANDS + 1, COMPRESSOR_BANDS + 2]),
            knob_group("Band gain", owner, slot, b, [COMPRESSOR_BANDS + 3, COMPRESSOR_BANDS + 4, COMPRESSOR_BANDS + 5]),
        ]
    });
    let timing = group("Timing", std::iter::once(rune_ui::col().gap(6.0).w(170.0).child(latency)).chain(knobs(owner, slot, b, [2, 3, 7, 8])));
    let cards = controls(
        [curve]
            .into_iter()
            .chain(max.into_iter().flatten())
            .chain([timing, side_card(b, c.side, owner, slot, COMPRESSOR_EXTRA), knob_group("Detector", owner, slot, b, [9, 10, 11])])
            .chain(side_bands(b, owner, slot))
            .chain([knob_group("Gain", owner, slot, b, [13, 5, COMPRESSOR_MORE + 1, 12, 15, COMPRESSOR_MORE, COMPRESSOR_MORE + 2, COMPRESSOR_MORE + 3]), colour]),
    );
    (top, cards)
}

/// Change the side chain of whichever effect is in the slot.
fn side_change(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, f: impl FnOnce(&mut SideChain)) {
    s.change_builtin(owner, slot, label, Gesture::Step, |b| {
        if let Some(side) = b.side_mut() {
            f(side);
        }
    });
}

/// What the detector hears: the trigger, the pulse's length or a new EQ band, audition, and the
/// side chain's level, or the pulse's offset and length, from its dials at `extra`.
fn side_card(b: &Builtin, side: SideChain, owner: Option<TrackId>, slot: usize, extra: usize) -> El {
    let trigger = picker("comp-trigger", &Trigger::ALL, Trigger::name, side.trigger, None, move |s: &mut State, v| side_change(s, owner, slot, "Trigger", |c| c.trigger = v));
    let third = match side.trigger {
        Trigger::Pulse => picker("comp-pulse", &PULSES, pulse_name, PULSES.into_iter().find(|p| (p - side.pulse).abs() < 1e-4).unwrap_or(1.0), None, move |s: &mut State, v| {
            side_change(s, owner, slot, "Pulse", |c| c.pulse = v)
        }),
        Trigger::Sound if side.eq.iter().any(|b| !b.used) => {
            crate::kit::text_button("comp-side-add", "+ EQ band", None).help("Add a band to the EQ on what the detector hears, or double click the side chain display").on_press(move |s: &mut State| side_change(s, owner, slot, "Side chain band", |c| {
                c.add();
            }))
        }
        _ => el(),
    };
    let audition = toggle("comp-audition", "Audition", side.audition, AMBER(), "Play what the detector hears", move |s: &mut State| side_change(s, owner, slot, "Audition", |c| c.audition = !c.audition));
    let dials: &[usize] = if side.trigger == Trigger::Pulse { &[1, 2, 0] } else { &[0] };
    let dials = knobs(owner, slot, b, dials.iter().map(|k| extra + k));
    group("Side chain", std::iter::once(rune_ui::col().gap(6.0).w(190.0).child(trigger).child(audition).child(third)).chain(dials))
}

/// A card for each side chain EQ band in use: its shape, slope and placement, on, remove, and
/// dials.
fn side_bands(b: &Builtin, owner: Option<TrackId>, slot: usize) -> Vec<El> {
    let (Some(side), Some(first)) = (b.side(), b.side_params()) else { return Vec::new() };
    if side.trigger != Trigger::Sound {
        return Vec::new();
    }
    side.eq
        .iter()
        .enumerate()
        .filter(|(_, band)| band.used)
        .map(|(k, band)| {
            let c = super::fx_kit::band_color(k);
            let title = rune_ui::row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(crate::kit::dot(if band.on { c } else { GHOST() }, 7.0))
                .child(text(format!("SIDE BAND {}", k + 1)).font(TINY).color(if band.on { c } else { FAINT() }))
                .child(el().grow(1.0))
                .child(text(if band.on { "On" } else { "Off" }).key(format!("comp-side-on-{k}")).font(TINY).color(if band.on { CYAN_TEXT() } else { FAINT() }).role("button").focusable(true).help("Bypass the band or bring it back").on_press(move |s: &mut State| {
                    side_change(s, owner, slot, "Side chain band on", move |c| c.eq[k].on = !c.eq[k].on)
                }))
                .child(text("×").key(format!("comp-side-remove-{k}")).font(SMALL).color(FAINT()).role("button").focusable(true).help("Remove the band").on_press(move |s: &mut State| {
                    side_change(s, owner, slot, "Remove side chain band", move |c| c.eq[k].used = false)
                }));
            let shape = picker(&format!("comp-side-shape-{k}"), &FilterShape::ALL, FilterShape::name, band.shape, Some(c), move |s: &mut State, v| {
                side_change(s, owner, slot, "Side chain band shape", move |c| {
                    c.eq[k].shape = v;
                    if !v.slopes().contains(&c.eq[k].slope) {
                        c.eq[k].slope = 12;
                    }
                })
            });
            let slope = band.shape.has_slope().then(|| {
                let slopes = band.shape.slopes();
                picker(&format!("comp-side-slope-{k}"), slopes, slope_name, band.slope, None, move |s: &mut State, v| side_change(s, owner, slot, "Side chain band slope", move |c| c.eq[k].slope = v))
            });
            let place = picker(&format!("comp-side-place-{k}"), &Placement::ALL, Placement::name, band.placement, None, move |s: &mut State, v| side_change(s, owner, slot, "Side chain band placement", move |c| c.eq[k].placement = v));
            let base = first + 3 * k;
            let dials = [Some(base), band.shape.has_gain().then_some(base + 1), band.shape.has_q().then_some(base + 2)].into_iter().flatten();
            card(title, std::iter::once(rune_ui::col().gap(6.0).w(150.0).child(shape).children(slope).child(place)).chain(knobs(owner, slot, b, dials)))
        })
        .collect()
}

/// How far the side chain display reaches either side of 0 dB.
const SIDE_DB: f32 = 24.0;

fn side_y(db: f32, h: f32) -> f32 {
    h / 2.0 - db.clamp(-SIDE_DB, SIDE_DB) / SIDE_DB * (h / 2.0)
}

/// Where a side chain band's dot sits: at its frequency, and its gain when it has one.
fn side_dot(band: &daw_core::fx::SideBand, [w, h]: [f32; 2]) -> [f32; 2] {
    [super::fx_kit::freq_x(band.freq, w), if band.shape.has_gain() { side_y(band.gain_db, h) } else { h / 2.0 }]
}

/// The side chain EQ's summed curve and each band's dot.
fn side_shape(side: &SideChain, [w, h]: [f32; 2]) -> Shape {
    let n = 160;
    let freqs: Vec<f32> = (0..=n).map(|i| super::fx_kit::x_freq(w * i as f32 / n as f32, w)).collect();
    let mut sum = vec![0.0f32; freqs.len()];
    for band in side.eq.iter().filter(|b| b.active()) {
        for (s, g) in sum.iter_mut().zip(daw_dsp::band_response(&band.eq(), daw_core::fx::EqPhase::ZeroLatency, super::eq::rate(), &freqs)) {
            *s += g;
        }
    }
    let line: Vec<[f32; 2]> = freqs.iter().zip(&sum).map(|(f, g)| [super::fx_kit::freq_x(*f, w), side_y(*g, h)]).collect();
    let mut sh = under(Shape::new(), &line, h / 2.0, AMBER().alpha(0.12)).stroke(line, 2.0, AMBER().alpha(0.9));
    for (k, band) in side.eq.iter().enumerate().filter(|(_, b)| b.used) {
        let c = super::fx_kit::band_color(k);
        let at = side_dot(band, [w, h]);
        sh = circle(sh, at, 6.0, if band.on { c } else { GHOST() });
        sh = ring(sh, at, 8.0, 1.2, TEXT().alpha(0.6));
    }
    sh
}

/// The used side chain band whose dot is nearest a point, within reach.
fn side_hit(b: &Builtin, p: [f32; 2], size: [f32; 2]) -> Option<u8> {
    let side = b.side()?;
    side.eq
        .iter()
        .enumerate()
        .filter(|(_, band)| band.used)
        .map(|(k, band)| {
            let d = side_dot(band, size);
            (k, (d[0] - p[0]).hypot(d[1] - p[1]))
        })
        .filter(|(_, d)| *d <= 12.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k as u8)
}

/// Drag a side chain band: across for its frequency, up and down for its gain.
fn side_apply(b: &mut Builtin, k: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let Some(band) = b.side_mut().and_then(|s| s.eq.get_mut(k as usize)) else { return };
    band.freq = super::fx_kit::x_freq(super::fx_kit::freq_x(band.freq, w) + dx, w).clamp(10.0, 30_000.0);
    if band.shape.has_gain() {
        band.gain_db = (band.gain_db - dy / (h / 2.0).max(1.0) * SIDE_DB).clamp(-30.0, 30.0);
    }
}

fn side_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    if d.phase == rune_ui::Phase::Down && crate::kit::double(d.clicks) {
        let (freq, gain) = (super::fx_kit::x_freq(d.x, d.w), (d.h / 2.0 - d.y) / (d.h / 2.0).max(1.0) * SIDE_DB);
        side_change(s, owner, slot, "Side chain band", move |c| {
            c.add_at(freq, gain);
        });
        return;
    }
    grab(s, d, tx, owner, slot, "Side chain band", side_hit, side_apply);
}

const SIDE_HINT: &str = "The EQ on what the detector hears · drag a band across for its frequency, up and down for its gain · double click to add one";

/// The side chain EQ over the live spectrum, while it has bands and listens to the sound.
fn side_view(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> Option<El> {
    let side = b.side().filter(|side| side.trigger == Trigger::Sound && side.eq.iter().any(|band| band.used))?;
    let h = super::fx_kit::display_h(s);
    let w = (h * 1.8).floor();
    let layers = vec![canvas(side_shape(side, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h)];
    Some(
        super::fx_kit::display_key(s, "side-eq", [w, h], SIDE_DB, 12.0, s.chain(owner).get(slot).is_some_and(|f| f.sidechain.is_some()), layers)
            .w(w)
            .help(SIDE_HINT)
            .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| side_drag(s, d, tx, owner, slot)),
    )
}

fn gate_controls(s: &State, b: &Builtin, g: &Gate, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let style = picker("gate-style", &GateStyle::ALL, GateStyle::name, g.style, Some(CYAN()), move |s: &mut State, v| change::<Gate>(s, owner, slot, "Style", Gesture::Step, |g| g.style = v));
    let place = picker("gate-place", &Channels::ALL, Channels::name, g.placement, None, move |s: &mut State, v| change::<Gate>(s, owner, slot, "Placement", Gesture::Step, |g| g.placement = v));
    let oversampling = picker("gate-oversampling", &Oversampling::ALL, Oversampling::name, g.oversampling, None, move |s: &mut State, v| change::<Gate>(s, owner, slot, "Oversampling", Gesture::Step, |g| g.oversampling = v));
    let mid_side = toggle("gate-mid-side", "Mid/side", g.mid_side, CYAN(), "Work on the mid and the side, each as its own channel, instead of left and right", move |s: &mut State| {
        change::<Gate>(s, owner, slot, "Mid/side", Gesture::Step, |g| g.mid_side = !g.mid_side)
    });
    let top = bar([style, place, oversampling, mid_side], key_bar(s, owner, slot));
    let curve: &[usize] = if g.style == GateStyle::Upward { &[GATE_MORE, 4, GATE_MORE + 1, 6] } else { &[0, 4, 5, 6, 7] };
    let cards = controls(
        [
            knob_group("Curve", owner, slot, b, curve.iter().copied()),
            knob_group("Timing", owner, slot, b, [1, 2, 3, 8]),
            side_card(b, g.side, owner, slot, GATE_EXTRA),
            knob_group("Detector", owner, slot, b, [9, 10, 14, GATE_MORE + 2, GATE_MORE + 3]),
        ]
        .into_iter()
        .chain(side_bands(b, owner, slot))
        .chain([knob_group("Gain", owner, slot, b, [12, 11, GATE_MORE + 4, 13, GATE_MORE + 5, GATE_MORE + 6])]),
    );
    (top, cards)
}

/// The compressor, gate or limiter: its transfer curve with the input's live point, the input
/// level and gain reduction scrolling past, and its controls grouped by what they do.
pub fn view(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    let second_param = if matches!(b, Builtin::Gate(_)) { 4 } else { 1 };
    let tip = match b {
        Builtin::Compressor(_) => "Drag the curve across for the threshold, up and down for the ratio · scroll for the threshold, Ctrl for the ratio",
        Builtin::Gate(_) => "Drag the curve across for the threshold, up and down for the range · scroll for the threshold, Ctrl for the range",
        Builtin::Clipper(_) => "Drag the curve across for the input, up and down for the ceiling · scroll for the input, Ctrl for the ceiling",
        _ => "Drag the curve across for gain, up and down for the ceiling · scroll for gain, Ctrl for the ceiling",
    };
    let compact = matches!(b, Builtin::Limiter(_)) && s.limiter_compact;
    let h = if compact { super::fx_kit::display_h(s).min(super::limiter::COMPACT_H) } else { super::fx_kit::display_h(s) };
    let curve = transfer_view(s, b, owner, slot, h).help(tip).on_wheel(move |s: &mut State, e: WheelEvent, _| {
        super::fx_kit::wheel_param(s, owner, slot, if super::fx_kit::second(e.mods) { second_param } else { 0 }, &e);
        true
    });
    let top = row().gap(12.0).child(curve).children((!compact).then(|| history(s, b, owner, slot))).children(side_view(s, b, owner, slot));
    let (strip, cards) = match b {
        Builtin::Compressor(c) => compressor_controls(s, b, c, owner, slot),
        Builtin::Gate(g) => gate_controls(s, b, g, owner, slot),
        Builtin::Limiter(l) => super::limiter::editor_controls(s, b, l, owner, slot),
        Builtin::Clipper(c) => super::clipper::editor_controls(s, b, c, owner, slot),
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
        m.bands[0] = daw_core::fx::DynBand { used: true, low: 10.0, high: 1000.0, ..m.bands[0] };
        m.bands[1] = daw_core::fx::DynBand { used: true, low: 1000.0, high: 30_000.0, ..m.bands[1] };
        let b = Builtin::Multiband(m);
        let at = |v| super::super::multiband::threshold_target(&b, v, [10.0, 0.0], [1000.0, 300.0]).map(|i| b.params()[i].name);
        assert_eq!(at(crate::views::fx_kit::FreqView::FULL), Some("Band 1 Threshold"));
        assert_eq!(at(crate::views::fx_kit::FreqView { lo: 2000.0, hi: 20_000.0 }), Some("Band 2 Threshold"), "a zoomed display finds the band under the drop");
    }
    use crate::views::fx_kit::H;

    #[test]
    fn dragging_a_side_chain_band_moves_its_frequency_and_gain() {
        let mut b = Builtin::new("Compressor").unwrap();
        let k = b.side_mut().unwrap().add_at(1000.0, 0.0).unwrap();
        let size = [600.0, H];
        let at = side_dot(&b.side().unwrap().eq[k], size);
        assert_eq!(side_hit(&b, at, size), Some(k as u8));
        assert_eq!(side_hit(&b, [at[0] + 40.0, at[1]], size), None);
        side_apply(&mut b, k as u8, at, [60.0, -H / 4.0], size, false);
        let band = b.side().unwrap().eq[k];
        assert!(band.freq > 1000.0 && (band.gain_db - SIDE_DB / 2.0).abs() < 1e-3, "{band:?}");
        let mut g = Builtin::new("Gate").unwrap();
        if let Builtin::Gate(gate) = &mut g {
            gate.style = GateStyle::Upward;
        }
        assert_eq!(level_target(&g, [0.0; 2], [1.0; 2]).map(|i| g.params()[i].name), Some("Up threshold"));
        assert_eq!(corner(&g), -20.0, "the upward style bends at its own threshold");
    }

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

    #[test]
    fn alt_dragging_the_limiter_history_links_the_ceiling() {
        let start = Builtin::new("Limiter").unwrap();
        let mut b = start;
        history_apply_linked(&mut b, 1, [0.0; 2], [0.0, H / 10.0], [H, H], false);
        let (Builtin::Limiter(l), Builtin::Limiter(was)) = (b, start) else { panic!() };
        assert!((l.gain_db - was.gain_db - HISTORY_DB / 10.0).abs() < 1e-3, "{}", l.gain_db);
        assert!((l.ceiling_db - (was.ceiling_db - HISTORY_DB / 10.0)).abs() < 1e-3, "{}", l.ceiling_db);
    }
}
