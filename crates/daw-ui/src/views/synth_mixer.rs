//! The Synthesizer's mixer: a strip for each source, filter and bus with its meter, level, pan,
//! width, sends, mute, solo and polarity, and the routing between them drawn as cables.

use super::fx_kit::{self, picker};
use super::instrument::Inst;
use super::synthesizer::{SourceDrag, dial, dials};
use crate::app::State;
use crate::kit::{self, Gesture, Palette, text_button};
use crate::theme::*;
use daw_core::strip::PanLaw;
use daw_core::synthesizer::*;
use daw_dsp::synth::mixer::{DIRECT_NODE, Gates, MAIN_NODE, OUT, each_send};
use rune_ui::{Color, El, LineCap, Path, Shape, canvas, col, el, row, text};

const STRIP_W: f32 = 148.0;
const DIALS_W: f32 = 116.0;
const METER_H: f32 = 214.0;
const FLOW_W: f32 = 6.0 * STRIP_W + 5.0 * 8.0 - 20.0;
const FLOW_H: f32 = 132.0;
const NODE_GAP: f32 = 4.0;
const NODE_W: f32 = 66.0;
const NODE_H: f32 = 18.0;

fn color(strip: usize) -> Color {
    match strip {
        o if o < OSCS => fx_kit::band_color(o),
        SUB_STRIP => CYAN(),
        NOISE_STRIP => TEAL(),
        OUT => TEXT_2(),
        k if k < BUS_STRIP => [VIOLET(), AMBER()][k - FILTER_STRIP],
        k => [VIOLET(), AMBER(), CYAN(), TEXT_2()][k - BUS_STRIP],
    }
}

fn on(syn: &Synthesizer, strip: usize, which: usize) -> bool {
    syn.get(strip_switch(strip, which)).is_some_and(|v| v >= 0.5)
}

/// A mute, solo or polarity chip that also learns a controller and takes a dropped source.
fn switch(syn: &Synthesizer, id: Inst, strip: usize, which: usize) -> El {
    let i = strip_switch(strip, which);
    let lit = on(syn, strip, which);
    let (label, c, undo, aria) = [("M", crate::theme::MUTE(), "Mute", "Mute"), ("S", CYAN(), "Solo", "Solo"), ("Ø", VIOLET(), "Polarity", "Flip the polarity of")][which];
    let linked = syn.matrix.iter().any(|r| r.on && r.target as usize == i);
    let chip = kit::chip(&format!("syn-mix-{}-{strip}-{which}", id.key()), label, lit, c, format!("{aria} {}", STRIP_NAMES[strip]), 34.0)
        .on_press(move |s: &mut State| s.change_synth(id, undo, Gesture::Step, |x| x.set(i, if lit { 0.0 } else { 1.0 })))
        .on_payload_drop_as(move |s: &mut State, d: &SourceDrag, _, _| s.synth_connect(id, d.0, i as u16));
    let chip = if linked && !lit { chip.border(1.0, c.alpha(0.6)) } else { chip };
    crate::midi_learn::on_dial(chip, Some(id.track), id.slot, i)
}

/// A note under a route the engine had to settle because it points back where it came from.
fn looped(lit: bool) -> Option<El> {
    lit.then(|| text("Loops back, so it plays to Main").font(TINY).color(accent_text(REC())))
}

fn route(syn: &Synthesizer, id: Inst, k: usize) -> El {
    let key = format!("syn-mix-out-{}-{k}", id.key());
    let fx = &syn.effects;
    let out = |o: Out, put: fn(&mut Synthesizer, Out)| picker(&key, &Out::ALL, Out::name, o, None, move |s: &mut State, v| s.change_synth(id, "Output", Gesture::Step, |x| put(x, v)));
    match k {
        o if o < OSCS => picker(&key, &Out::ALL, Out::name, syn.oscs[o].out, None, move |s: &mut State, v| s.change_synth(id, "Output", Gesture::Step, |x| x.oscs[o].out = v)),
        SUB_STRIP => out(syn.sub.out, |x, v| x.sub.out = v),
        NOISE_STRIP => out(syn.noise.out, |x, v| x.noise.out = v),
        k if k < BUS_STRIP => {
            let f = k - FILTER_STRIP;
            let pick = picker(&key, &FilterOut::ALL, FilterOut::name, fx.filter_outs[f], None, move |s: &mut State, v| s.change_synth(id, "Filter output", Gesture::Step, |x| x.effects.filter_outs[f] = v));
            col().gap(4.0).child(pick).children(looped(f == 1 && fx.filter_outs == [FilterOut::Next; FILTERS]))
        }
        k if k < BUS_STRIP + 2 => {
            let b = k - BUS_STRIP;
            let pick = picker(&key, &BusOut::ALL, BusOut::name, fx.bus_outs[b], None, move |s: &mut State, v| s.change_synth(id, "Bus output", Gesture::Step, |x| x.effects.bus_outs[b] = v));
            col().gap(4.0).child(pick).children(looped(b == 1 && fx.bus_outs == [BusOut::Other; 2]))
        }
        _ => row().h(30.0).center_y().child(text("To the track").font(SMALL).color(FAINT())),
    }
}

/// A channel's level, pan, width and sends, by what it has.
fn knobs(syn: &Synthesizer, id: Inst, k: usize) -> Vec<El> {
    let c = color(k);
    let d = |i: usize, label: &'static str| dial(syn, id, i, label, c);
    let source = |b: usize, [level, pan, balance, bus]: [usize; 4], width: Option<usize>, out: Out| {
        [d(b + level, "Level"), d(b + pan, "Pan")].into_iter().chain(width.map(|w| d(b + w, "Width"))).chain((out == Out::Filter).then(|| d(b + balance, "A · B"))).chain([d(b + bus, "Bus 1"), d(b + bus + 1, "Bus 2")]).collect()
    };
    match k {
        o if o < OSCS => source(OSC_START + o * OSC_PARAMS, [OSC_LEVEL, OSC_PAN, OSC_BALANCE, OSC_BUS1], Some(OSC_WIDTH), syn.oscs[o].out),
        SUB_STRIP => source(SUB_START, [SUB_LEVEL, SUB_PAN, SUB_BALANCE, SUB_BUS1], None, syn.sub.out),
        NOISE_STRIP => source(NOISE_START, [NOISE_LEVEL, NOISE_PAN, NOISE_BALANCE, NOISE_BUS1], Some(NOISE_STEREO), syn.noise.out),
        k if k < BUS_STRIP => {
            let b = FILTER_START + (k - FILTER_STRIP) * FILTER_PARAMS;
            vec![d(b + FILTER_LEVEL, "Level"), d(b + FILTER_MIX, "Mix"), d(b + FILTER_BUS1, "Bus 1"), d(b + FILTER_BUS2, "Bus 2")]
        }
        k => {
            let b = k - BUS_STRIP;
            vec![d(MIX_START + MIX_BUS1 + b, "Level"), d(MIX_START + MIX_PAN + b, "Pan"), d(MIX_START + MIX_WIDTH + b, "Width")]
        }
    }
}

fn strip(s: &State, syn: &Synthesizer, id: Inst, k: usize, gates: &Gates) -> El {
    let c = color(k);
    let heard = gates.heard(k);
    let title = row()
        .gap(6.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(if heard { c } else { fg(0.14) }).box_shadow(glow(c, if heard { 6.0 } else { 0.0 }, if heard { 0.8 } else { 0.0 })))
        .child(text(STRIP_NAMES[k].to_uppercase()).font(TINY).color(if heard { TEXT_2() } else { FAINT() }));
    let meter = kit::meter::stereo(&s.lives.syn_meters[k], METER_H, 4.0, 2.0, &Palette::of(c));
    let reading = |label: &str, m: &kit::Meter, what: &str| {
        row().gap(4.0).center_y().child(text(label).font(TINY).color(FAINT())).child(text("−∞").key(format!("syn-mix-{what}-{k}")).font(MONO).color(TEXT_2()).w(36.0).live_text(&m.readout).label(format!("{} {what}", STRIP_NAMES[k])))
    };
    let readings = row().gap(10.0).child(reading("PEAK", &s.lives.syn_meters[k], "peak")).child(reading("RMS", &s.lives.syn_rms[k], "RMS"));
    let chips = row().gap(4.0).children((0..3).map(|w| switch(syn, id, k, w)));
    col()
        .key(format!("syn-mix-strip-{k}"))
        .w(STRIP_W)
        .gap(8.0)
        .padding(8.0)
        .radius(10.0)
        .fill(fg(0.025))
        .border(1.0, fg(0.06))
        .child(title)
        .child(row().gap(6.0).items_start().child(meter).child(dials(knobs(syn, id, k)).w(DIALS_W)))
        .child(readings)
        .child(chips)
        .child(route(syn, id, k))
}

/// Whether strip `k` is there: every one but the oscillators the Synthesizer doesn't have.
fn shown(syn: &Synthesizer, k: usize) -> bool {
    k >= OSCS || syn.oscs.has(k)
}

/// How tall the routing picture is, for the sources there are.
fn flow_h(syn: &Synthesizer) -> f32 {
    ((syn.oscs.count() + 2) as f32 * (NODE_H + NODE_GAP)).max(FLOW_H)
}

/// Where node `k` (a channel or [`OUT`]) sits in a routing picture `h` high: its column, by
/// what it is, and its row within it among the ones there are.
fn node_at(syn: &Synthesizer, k: usize, h: f32) -> [f32; 2] {
    let sources = syn.oscs.count() + 2;
    let (column, i, n) = match k {
        k if k < OSCS => (0, syn.oscs.slots().take_while(|&o| o < k).count(), sources),
        k if k < FILTER_STRIP => (0, sources - (FILTER_STRIP - k), sources),
        k if k < BUS_STRIP => (1, k - FILTER_STRIP, FILTERS),
        k if k < MAIN_NODE => (2, k - BUS_STRIP, 2),
        k if k <= DIRECT_NODE => (3, k - MAIN_NODE, 2),
        _ => (4, 0, 1),
    };
    let step = (FLOW_W - NODE_W) / 4.0;
    let at = if column == 2 { [0.1, 0.9][i] } else { (i as f32 + 0.5) / n as f32 };
    [column as f32 * step, (h - NODE_H) * at]
}

/// Every send as a cable, brighter and thicker the more it sends, faint where a mute or solo
/// stops it.
fn flow(syn: &Synthesizer, gates: &Gates) -> El {
    let h = flow_h(syn);
    let mut sh = Shape::new().view_box(FLOW_W, h);
    each_send(syn, &syn.values(), |from, to, amount| {
        if amount <= 0.0 {
            return;
        }
        let ([x0, y0], [x1, y1]) = (node_at(syn, from, h), node_at(syn, to, h));
        let (y0, y1) = (y0 + NODE_H / 2.0, y1 + NODE_H / 2.0);
        let path = if (x0 - x1).abs() < 1.0 {
            let x = x0 + NODE_W;
            Path::new().move_to([x, y0]).cubic_to([x + 26.0, y0], [x + 26.0, y1], [x, y1])
        } else {
            let (a, b) = (x0 + NODE_W, x1);
            let mid = (a + b) / 2.0;
            Path::new().move_to([a, y0]).cubic_to([mid, y0], [mid, y1], [b, y1])
        };
        let c = color(from);
        let (alpha, wide) = if gates.send(from, to) != 0.0 { (0.3 + 0.7 * amount, 1.0 + 1.5 * amount) } else { (0.12, 1.0) };
        sh = std::mem::take(&mut sh).stroke_path(&path, wide * 4.0, LineCap::Round, c.alpha(0.1 * alpha)).stroke_path(&path, wide, LineCap::Round, c.alpha(alpha));
    });
    let mut labels = Vec::with_capacity(STRIPS + 1);
    for k in (0..=STRIPS).filter(|&k| shown(syn, k)) {
        let [x, y] = node_at(syn, k, h);
        let heard = k == OUT || gates.heard(k);
        let c = color(k);
        sh = sh.rounded_rect([x, y, NODE_W, NODE_H], NODE_H / 2.0, c.alpha(if heard { 0.22 } else { 0.06 }));
        let name = STRIP_NAMES.get(k).copied().unwrap_or("Out");
        labels.push(text(name).font(TINY).color(if heard { TEXT() } else { FAINT() }).absolute(x + 9.0, y + 3.0));
    }
    el().key("syn-mix-flow").size(FLOW_W, h).child(canvas(sh).size(FLOW_W, h)).children(labels)
}

pub fn view(s: &State, syn: &Synthesizer, id: Inst) -> El {
    let gates = Gates::new(syn, &syn.values());
    let law = picker("syn-mix-law", &PanLaw::ALL, PanLaw::label, syn.pan_law, None, move |s: &mut State, v| s.change_synth(id, "Pan law", Gesture::Step, |x| x.pan_law = v));
    let soloing = (0..STRIPS).any(|k| shown(syn, k) && on(syn, k, SOLO));
    let unsolo = soloing.then(|| {
        text_button("syn-mix-unsolo", "Clear solos", None).on_press(move |s: &mut State| {
            s.change_synth(id, "Clear solos", Gesture::Step, |x| {
                for k in 0..STRIPS {
                    x.set(strip_switch(k, SOLO), 0.0);
                }
            })
        })
    });
    let routing = col()
        .key("syn-mix-routing")
        .w(FLOW_W + 20.0)
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .fill(fg(0.025))
        .border(1.0, fg(0.06))
        .child(row().h(26.0).gap(8.0).center_y().child(text("ROUTING").font(TINY).color(FAINT())).child(el().grow(1.0)).children(unsolo).child(text("Pan law").font(SMALL).color(TEXT_2())).child(law))
        .child(flow(syn, &gates));
    let strips = row().gap(8.0).items_start().children((0..STRIPS).filter(|&k| shown(syn, k)).map(|k| strip(s, syn, id, k, &gates)));
    col().key("syn-mixer").gap(10.0).child(routing).child(crate::kit::scroll_bar_x(row().key("syn-mix-strips").w_full().scroll_x().scroll_edge_fade(28.0).child(strips)))
}
