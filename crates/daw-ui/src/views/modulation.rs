//! An effect's modulation: a row of its sources under the display, each dragged onto a dial to
//! move it, and the selected source's settings and targets in place of the effect's cards.

use super::fx_kit::{self, CARD_H, circle, controls, group, mod_dial, picker, toggle};
use crate::app::State;
use crate::kit::{Gesture, text_button};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::Param;
use daw_core::modulation::{Envelope, Follower, Lfo, Listen, MidiInput, ModTarget, Modulation, Response, Retrigger, SOURCES, STEPS, SYNCS, Source, SourceKind, Step, StepCurve, Trigger, Xy, curve_param};
use rune_ui::{Color, Drag, El, Phase, PopupItem, PopupMenu, Shape, Tx, canvas, col, el, row, text};

/// What a source chip carries while dragged onto a dial.
#[derive(Clone, Copy, Debug)]
pub struct ModDrag {
    pub source: usize,
    pub output: usize,
}

pub const TABS_H: f32 = 28.0;

pub fn color(kind: &SourceKind) -> Color {
    match kind {
        SourceKind::Lfo(_) => TEAL(),
        SourceKind::Envelope(_) => AMBER(),
        SourceKind::Follower(_) => CYAN(),
        SourceKind::Midi(_) => VIOLET(),
        SourceKind::Xy(_) => ORANGE(),
    }
}

static NONE: Modulation = Modulation { sources: Vec::new(), slots: Vec::new() };

pub fn modulation(s: &State, owner: Option<TrackId>, slot: usize) -> &Modulation {
    s.chain(owner).get(slot).map_or(&NONE, |f| &f.modulation)
}

pub fn change(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Modulation)) {
    s.change_chain(owner, label, g, |fx| {
        if let Some(x) = fx.get_mut(slot) {
            f(&mut x.modulation);
        }
    });
}

fn change_source(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, label: &str, g: Gesture, f: impl FnOnce(&mut SourceKind)) {
    change(s, owner, slot, label, g, |m| {
        if let Some(src) = m.sources.get_mut(i) {
            f(&mut src.kind);
        }
    });
}

/// Send a dragged source to a target, and show the source with its new slot.
pub fn connect(s: &mut State, owner: Option<TrackId>, slot: usize, d: ModDrag, target: ModTarget) {
    change(s, owner, slot, "Modulate", Gesture::Step, |m| {
        m.connect(d.source, d.output, target);
    });
}

/// The selected source, if it still exists and isn't hidden.
pub fn selected(s: &State, m: &Modulation) -> Option<usize> {
    s.mod_tab.filter(|&i| m.sources.get(i).is_some_and(|src| !super::modulation_flow::hidden(s, src)))
}

/// The row of tabs under the display: the effect's controls, then each source.
pub fn tabs(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let m = modulation(s, owner, slot);
    let chosen = selected(s, m);
    let tab = |key: String, label: El, on: bool, c: Color| {
        row()
            .key(key)
            .h(TABS_H)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(TABS_H / 2.0)
            .fill(if on { c.alpha(0.18) } else { fg(0.03) })
            .border(1.0, if on { c.alpha(0.6) } else { fg(0.06) })
            .hover_fill(c.alpha(0.12))
            .child(label)
    };
    let controls = tab("mod-controls".into(), text("Controls").font(SMALL).color(if chosen.is_none() { TEXT() } else { TEXT_2() }), chosen.is_none(), TEAL()).on_press(super::modulation_flow::close_all);
    let shown = |src: &&Source| !super::modulation_flow::hidden(s, src);
    let sources = m.sources.iter().enumerate().filter(|(_, src)| shown(src)).map(|(i, src)| {
        let c = color(&src.kind);
        let live = s.mod_out[i * 2];
        let open = super::modulation_flow::is_open(s, m, i);
        let dot = el().size(8.0, 8.0).radius(4.0).fill(c.alpha(0.35 + 0.65 * live.abs().min(1.0)));
        let label = row().gap(6.0).center_y().child(dot).child(text(src.name.clone()).font(SMALL).color(if open { TEXT() } else { TEXT_2() }));
        tab(format!("mod-tab-{i}"), label, open, c)
            .help("Drag onto a dial to modulate it")
            .on_press(move |s: &mut State| super::modulation_flow::press(s, i))
            .on_hover_change(move |s: &mut State, inside, _| {
                if inside {
                    s.mod_hover = Some(i);
                } else if s.mod_hover == Some(i) {
                    s.mod_hover = None;
                }
            })
            .drag_payload(ModDrag { source: i, output: 0 })
            .drag_preview_label(src.name.clone())
    });
    let hid = m.sources.iter().filter(|src| !shown(src)).count();
    let more = (hid > 0).then(|| text_button("mod-hidden", &format!("{hid} hidden"), None).help("Show every modulation source").on_press(|s: &mut State| super::modulation_flow::toggle(s, super::modulation_flow::Pref::Hide)));
    let add = text_button("mod-add", "+ Modulation", None).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        let full = modulation(s, owner, slot).sources.len() >= SOURCES;
        let menu = SourceKind::KINDS.iter().fold(PopupMenu::new(), |menu, k| menu.item(PopupItem::new(*k, *k).enabled(!full)));
        tx.popup_menu(crate::keys::hint(&s.settings, super::modulation_flow::menu(s, menu.separator())), "mod-add", move |s: &mut State, picked, _| {
            if let Some(p) = picked.and_then(super::modulation_flow::Pref::parse) {
                return super::modulation_flow::toggle(s, p);
            }
            let Some(kind) = picked.and_then(SourceKind::new) else { return };
            let mut at = None;
            change(s, owner, slot, "Add modulation", Gesture::Step, |m| at = m.add(kind));
            super::modulation_flow::show(s, at);
        });
    });
    row().key("mod-tabs").w_full().h(TABS_H).gap(6.0).center_y().child(controls).children(sources).children(more).child(add)
}

/// The selected source's settings and targets, in place of the effect's cards.
pub fn panel(s: &State, owner: Option<TrackId>, slot: usize, i: usize) -> El {
    let m = modulation(s, owner, slot);
    let src = &m.sources[i];
    let c = color(&src.kind);
    let head = head(s, owner, slot, i, src, c);
    let banded = s.chain(owner).get(slot).and_then(|f| f.builtin.as_ref()).is_some_and(|b| daw_core::modulation::bands(b).1 > 1);
    let body: Vec<El> = match &src.kind {
        SourceKind::Lfo(l) => lfo(s, owner, slot, i, l, &src.kind, c),
        SourceKind::Envelope(e) => envelope(s, owner, slot, i, e, c, banded),
        SourceKind::Follower(f) => follower(s, owner, slot, i, f, c, banded),
        SourceKind::Midi(mi) => midi(owner, slot, i, mi, c),
        SourceKind::Xy(x) => xy(s, owner, slot, i, x, c),
    };
    controls(std::iter::once(head).chain(body).chain([targets(s, owner, slot, m, i)]))
}

/// Which band a source listens to, for effects with bands.
const BANDS: [Option<u8>; 7] = [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)];

fn band_name(b: Option<u8>) -> &'static str {
    match b {
        None => "Every band",
        Some(0) => "Band 1",
        Some(1) => "Band 2",
        Some(2) => "Band 3",
        Some(3) => "Band 4",
        Some(4) => "Band 5",
        _ => "Band 6",
    }
}

fn finish_source_rename(s: &mut State) {
    let Some((owner, slot, i)) = s.renaming_source.take() else { return };
    let name = s.rename.text.trim().to_string();
    if !name.is_empty() && modulation(s, owner, slot).sources.get(i).is_some_and(|src| src.name != name) {
        change(s, owner, slot, "Rename modulation source", Gesture::Step, |m| {
            if let Some(src) = m.sources.get_mut(i) {
                src.name = name;
            }
        });
    }
}

/// The source's name, as a field while it's being renamed.
fn name_field(s: &State, owner: Option<TrackId>, slot: usize, i: usize, name: &str) -> El {
    if s.renaming_source == Some((owner, slot, i)) {
        return crate::kit::field::rename(crate::kit::field::inline("mod-rename", &s.rename, |s: &mut State| &mut s.rename).w(120.0), finish_source_rename, |s: &mut State| s.renaming_source = None);
    }
    let name = name.to_string();
    text_button(&format!("mod-rename-{i}"), "Rename", None).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        s.rename = rune_ui::TextEdit::new(name.clone());
        s.renaming_source = Some((owner, slot, i));
        tx.focus("mod-rename", true);
    })
}

fn head(s: &State, owner: Option<TrackId>, slot: usize, i: usize, src: &Source, c: Color) -> El {
    let handle = |output: usize, label: &str| {
        row()
            .key(format!("mod-handle-{i}-{output}"))
            .h(30.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(8.0)
            .fill(c.alpha(0.14))
            .border(1.0, c.alpha(0.5))
            .child(text("⠿").font(SMALL).color(c))
            .child(text(label.to_string()).font(SMALL).color(TEXT()))
            .help("Drag onto a dial to modulate it")
            .drag_payload(ModDrag { source: i, output })
            .drag_preview_label(label.to_string())
    };
    let handles: Vec<El> = if src.kind.outputs() == 2 { vec![handle(0, "X"), handle(1, "Y")] } else { vec![handle(0, "Drag")] };
    let remove = text_button(&format!("mod-remove-{i}"), "Remove", None).on_press(move |s: &mut State| {
        change(s, owner, slot, "Remove modulation", Gesture::Step, |m| m.remove(i));
        super::modulation_flow::close_all(s);
    });
    group(&src.name, [col().gap(6.0).children(handles).child(row().gap(4.0).child(name_field(s, owner, slot, i, &src.name)).child(remove).child(super::fx_chrome::part_button(owner, slot, daw_core::preset::Part::ModSource, i)))])
}

/// A dial for one of a source's own parameters, which other sources can move.
fn source_dial(owner: Option<TrackId>, slot: usize, i: usize, kind: &SourceKind, index: usize, c: Color) -> El {
    let p = kind.params()[index];
    let value = kind.get(index).unwrap_or(p.default);
    let target = ModTarget::Source { source: i as u8, param: index as u8 };
    mod_dial(format!("mod-{i}-{index}"), p, value, p.name, c, Some((owner, slot, target)), move |s: &mut State, v, g| change_source(s, owner, slot, i, p.name, g, |k| k.set(index, v)))
}

/// A dial for a setting that slots can't move.
pub(crate) fn plain_dial(key: String, p: Param, value: f32, c: Color, set: impl Fn(&mut State, f32, Gesture) + Clone + 'static) -> El {
    mod_dial(key, p, value, p.name, c, None, set)
}

pub(crate) fn lfo_shape(l: &Lfo, w: f32, h: f32, selected: Option<usize>, live: f32, c: Color) -> Shape {
    let n = l.steps.len().max(1);
    let y = |v: f32| h / 2.0 - v * (h / 2.0 - 6.0);
    let mut sh = Shape::new().rect([0.0, h / 2.0, w, 1.0], fg(0.08));
    for k in 1..n {
        let x = w * daw_dsp::modulate::lfo_at(l, 0.0, 0.0, 0.0, |_| 0.0).abs().min(0.0) + w * k as f32 / n as f32;
        sh = sh.rect([x, 0.0, 1.0, h], fg(0.05));
    }
    if let Some(i) = selected.filter(|&i| i < n) {
        sh = sh.rect([w * i as f32 / n as f32, 0.0, w / n as f32, h], c.alpha(0.1));
    }
    let line: Vec<[f32; 2]> = (0..=200).map(|k| k as f32 / 200.0).map(|p| [p * w, y(daw_dsp::modulate::lfo_at(l, p, l.balance, l.glide, |j| l.steps[j].value))]).collect();
    sh = sh.stroke(line, 2.0, c);
    for (k, step) in l.steps.iter().enumerate() {
        let at = [w * (k as f32 + 0.5) / n as f32, y(step.value)];
        sh = circle(sh, at, if selected == Some(k) { 5.0 } else { 3.5 }, if step.random { TEXT() } else { c });
    }
    sh.rect([0.0, y(live) - 0.5, w, 1.0], c.alpha(0.5))
}

const GRAPH_W: f32 = 240.0;

#[allow(clippy::too_many_arguments)]
fn lfo(s: &State, owner: Option<TrackId>, slot: usize, i: usize, l: &Lfo, kind: &SourceKind, c: Color) -> Vec<El> {
    let n = l.steps.len();
    let chosen = s.mod_step.filter(|&k| k < n);
    let live = s.mod_out[i * 2];
    let steps_graph = canvas(lfo_shape(l, GRAPH_W, CARD_H, chosen, live, c).view_box(GRAPH_W, CARD_H)).size(GRAPH_W, CARD_H).radius(8.0).fill(WELL().alpha(0.9)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let k = ((d.x / GRAPH_W.max(1.0)) * n as f32).clamp(0.0, n as f32 - 1.0) as usize;
        let v = (1.0 - 2.0 * (d.y - 6.0) / (CARD_H - 12.0)).clamp(-1.0, 1.0);
        let g = match d.phase {
            Phase::Down => {
                s.mod_step = Some(k);
                Gesture::Begin
            }
            Phase::Move => Gesture::Update,
            Phase::Up if d.cancelled() => Gesture::Cancel,
            Phase::Up => Gesture::Commit,
        };
        let k = s.mod_step.unwrap_or(k);
        change_source(s, owner, slot, i, "LFO step", g, |kind| {
            if let SourceKind::Lfo(l) = kind
                && let Some(step) = l.steps.get_mut(k)
                && !matches!(g, Gesture::Commit | Gesture::Cancel)
            {
                step.value = v;
            }
        });
    });
    let more = text_button(&format!("mod-step-add-{i}"), "+", None).on_press(move |s: &mut State| {
        change_source(s, owner, slot, i, "Add step", Gesture::Step, |k| {
            if let SourceKind::Lfo(l) = k
                && l.steps.len() < STEPS
            {
                let at = s_after(l);
                let step = l.steps[at.min(l.steps.len() - 1)];
                l.steps.insert(at + 1, step);
            }
        })
    });
    let fewer = text_button(&format!("mod-step-remove-{i}"), "−", None).on_press(move |s: &mut State| {
        let at = s.mod_step;
        change_source(s, owner, slot, i, "Remove step", Gesture::Step, |k| {
            if let SourceKind::Lfo(l) = k
                && l.steps.len() > 1
            {
                let k = at.filter(|&k| k < l.steps.len()).unwrap_or(l.steps.len() - 1);
                l.steps.remove(k);
            }
        });
        s.mod_step = None;
    });
    let graph = group("Steps", [row().gap(6.0).child(steps_graph).child(col().gap(6.0).child(more).child(fewer))]);
    let sync = sync_picker(format!("mod-sync-{i}"), l.sync, move |s: &mut State, sync| {
        change_source(s, owner, slot, i, "LFO sync", Gesture::Step, |kind| {
            if let SourceKind::Lfo(l) = kind {
                l.sync = sync;
            }
        })
    });
    let retrigger = picker(&format!("mod-retrigger-{i}"), &Retrigger::ALL, Retrigger::name, l.retrigger, None, move |s: &mut State, v| {
        change_source(s, owner, slot, i, "LFO trigger", Gesture::Step, |k| {
            if let SourceKind::Lfo(l) = k {
                l.retrigger = v;
            }
        })
    });
    let snap = toggle(&format!("mod-snap-{i}"), "Snap", l.snap, c, "Steps snap to semitones over two octaves", move |s: &mut State| {
        change_source(s, owner, slot, i, "LFO snap", Gesture::Step, |k| {
            if let SourceKind::Lfo(l) = k {
                l.snap = !l.snap;
            }
        })
    });
    let rate = if l.sync.is_some() { source_dial(owner, slot, i, kind, 1, c) } else { source_dial(owner, slot, i, kind, 0, c) };
    let timing = group("Timing", [col().gap(5.0).child(sync).child(retrigger).child(snap), rate, source_dial(owner, slot, i, kind, 2, c), source_dial(owner, slot, i, kind, 3, c), source_dial(owner, slot, i, kind, 4, c)]);
    let mut cards = vec![graph, timing];
    if let Some(k) = chosen {
        let step: Step = l.steps[k];
        let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Step)>| {
            change_source(s, owner, slot, i, label, g, |kind| {
                if let SourceKind::Lfo(l) = kind
                    && let Some(step) = l.steps.get_mut(k)
                {
                    f(step);
                }
            })
        };
        let curve = picker(&format!("mod-curve-{i}"), &StepCurve::ALL, StepCurve::name, step.curve, None, move |s: &mut State, v| set(s, "Step curve", Gesture::Step, Box::new(move |st| st.curve = v)));
        let random = toggle(&format!("mod-random-{i}"), "Random", step.random, c, "A new random value each time the step comes round", move |s: &mut State| set(s, "Step random", Gesture::Step, Box::new(|st| st.random = !st.random)));
        let value = plain_dial(format!("mod-value-{i}"), Param { name: "Value", min: -1.0, max: 1.0, default: 0.0, unit: daw_core::fx::Unit::Plain, log: false }, step.value, c, move |s: &mut State, v, g| set(s, "Step value", g, Box::new(move |st| st.value = v)));
        let glide = plain_dial(format!("mod-glide-{i}"), Param { name: "Glide", min: 0.0, max: 1.0, default: 1.0, unit: daw_core::fx::Unit::Percent, log: false }, step.glide, c, move |s: &mut State, v, g| set(s, "Step glide", g, Box::new(move |st| st.glide = v)));
        cards.push(group(&format!("Step {}", k + 1), [col().gap(5.0).child(curve).child(random), value, glide]));
    }
    cards
}

/// The step after which a new step goes: the last.
fn s_after(l: &Lfo) -> usize {
    l.steps.len().saturating_sub(1)
}

/// Free running or synced to a length of the beat, as a dropdown; `pick` gets the length.
pub(crate) fn sync_picker(key: String, sync: Option<f32>, pick: impl Fn(&mut State, Option<f32>) + 'static) -> El {
    let at = sync.and_then(|b| SYNCS.iter().position(|s| s.0 == b)).map_or(0, |k| k + 1);
    let label = at.checked_sub(1).map_or("Free", |k| SYNCS[k].1);
    let menu = move |_: &State| std::iter::once("Free").chain(SYNCS.iter().map(|s| s.1)).enumerate().fold(PopupMenu::new(), |m, (k, n)| m.item(PopupItem::new(format!("{k}"), n).checked(k == at)));
    crate::kit::on_menu(text_button(&key, &format!("{label} ▾"), None), key, menu, move |s: &mut State, p| {
        if let Ok(k) = p.parse::<usize>() {
            pick(s, k.checked_sub(1).map(|k| SYNCS[k].0));
        }
    })
}

fn envelope_shape(e: &Envelope, w: f32, h: f32, c: Color) -> Shape {
    let total = e.delay_ms + e.attack_ms + e.decay_ms + e.hold_ms.max(150.0) + e.release_ms;
    let x = |ms: f32| ms / total.max(1.0) * w;
    let y = |v: f32| h - 6.0 - v * (h - 12.0);
    let bend = |t: f32, curve: f32| {
        let k = curve * 6.0;
        if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
    };
    let mut pts = vec![[0.0, y(0.0)], [x(e.delay_ms), y(0.0)]];
    let seg = |pts: &mut Vec<[f32; 2]>, from_ms: f32, len: f32, a: f32, b: f32, curve: f32| {
        for k in 1..=24 {
            let t = k as f32 / 24.0;
            pts.push([x(from_ms + len * t), y(a + (b - a) * bend(t, curve))]);
        }
    };
    let mut at = e.delay_ms;
    seg(&mut pts, at, e.attack_ms, 0.0, 1.0, e.attack_curve);
    at += e.attack_ms;
    seg(&mut pts, at, e.decay_ms, 1.0, e.sustain, e.decay_curve);
    at += e.decay_ms;
    let hold = e.hold_ms.max(150.0);
    pts.push([x(at + hold), y(e.sustain)]);
    at += hold;
    seg(&mut pts, at, e.release_ms, e.sustain, 0.0, e.release_curve);
    let fill = fx_kit::under(Shape::new(), &pts, h, c.alpha(0.12));
    fill.stroke(pts, 2.0, c)
}

/// A bar of the level a source hears, `heard` 0 to 1 over 60 dB, with its threshold marked.
fn heard_meter(heard: f32, threshold_db: Option<f32>, c: Color) -> El {
    let h = CARD_H - 24.0;
    let mut bar = el().w(6.0).h(h).radius(3.0).clip_rounded(3.0).fill(fg(0.06)).child(el().absolute(0.0, h * (1.0 - heard.clamp(0.0, 1.0))).size(6.0, h).fill(c.alpha(0.8)));
    if let Some(t) = threshold_db {
        bar = bar.child(el().absolute(0.0, h * (1.0 - ((t + 60.0) / 60.0).clamp(0.0, 1.0))).size(6.0, 1.5).fill(AMBER()));
    }
    bar.help("The level it hears")
}

/// The side chain a source listening to the key hears, which only a track's effect has.
fn side_chain(s: &State, owner: Option<TrackId>, slot: usize, key: bool) -> Option<El> {
    owner.filter(|_| key).map(|id| fx_kit::key_inline(s, id, slot))
}

/// Picks the band a source hears, the side chain when it listens to the key, and whether it
/// plays what it hears: only offered when that's other than the effect's whole input.
fn hearing(side: Option<El>, i: usize, band: Option<u8>, audition: bool, banded: bool, pick: impl Fn(&mut State, Option<u8>) + 'static, toggle_audition: impl Fn(&mut State) + 'static) -> Vec<El> {
    let key = side.is_some();
    let pick = (banded && !key).then(|| picker(&format!("mod-band-{i}"), &BANDS, band_name, band, None, pick));
    let audition = (key || (banded && band.is_some())).then(|| toggle(&format!("mod-audition-{i}"), "Audition", audition, AMBER(), "Play what it hears in place of the effect", toggle_audition));
    side.into_iter().chain(pick).chain(audition).collect()
}

fn envelope(s: &State, owner: Option<TrackId>, slot: usize, i: usize, e: &Envelope, c: Color, banded: bool) -> Vec<El> {
    let kind = SourceKind::Envelope(*e);
    let graph = group("Envelope", [canvas(envelope_shape(e, GRAPH_W, CARD_H, c).view_box(GRAPH_W, CARD_H)).size(GRAPH_W, CARD_H).radius(8.0).fill(WELL().alpha(0.9))]);
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Envelope)>| {
        change_source(s, owner, slot, i, label, Gesture::Step, |k| {
            if let SourceKind::Envelope(e) = k {
                f(e);
            }
        })
    };
    let trigger = picker(&format!("mod-trigger-{i}"), &Trigger::ALL, Trigger::name, e.trigger, None, move |s: &mut State, v| set(s, "Envelope trigger", Box::new(move |e| e.trigger = v)));
    let neutral = toggle(&format!("mod-neutral-{i}"), "Neutral", e.neutral, c, "Sustain sits at zero: rise above it and fall below", move |s: &mut State| set(s, "Envelope sustain", Box::new(|e| e.neutral = !e.neutral)));
    let mut trig: Vec<El> = vec![col().gap(5.0).child(trigger).child(neutral)];
    if e.trigger != Trigger::Notes {
        let listen = hearing(side_chain(s, owner, slot, e.trigger == Trigger::Key), i, e.band, e.audition, banded, move |s: &mut State, v| set(s, "Envelope band", Box::new(move |e| e.band = v)), move |s: &mut State| set(s, "Envelope audition", Box::new(|e| e.audition = !e.audition)));
        trig.push(col().gap(5.0).children(listen));
        trig.push(source_dial(owner, slot, i, &kind, 0, c));
        trig.push(heard_meter(s.mod_out.get(2 * i + 1).copied().unwrap_or(0.0), Some(e.threshold_db), c));
    }
    let stages = group("Stages", (1..7).map(|k| source_dial(owner, slot, i, &kind, k, c)));
    let curve = |key: &'static str, name: &'static str, v: f32, f: fn(&mut Envelope, f32)| {
        plain_dial(format!("mod-{key}-{i}"), Param { name, ..curve_param() }, v, c, move |s: &mut State, v, g| {
            change_source(s, owner, slot, i, name, g, |k| {
                if let SourceKind::Envelope(e) = k {
                    f(e, v);
                }
            })
        })
    };
    let curves = group("Curves", [curve("attack-curve", "Attack", e.attack_curve, |e, v| e.attack_curve = v), curve("decay-curve", "Decay", e.decay_curve, |e, v| e.decay_curve = v), curve("release-curve", "Release", e.release_curve, |e, v| e.release_curve = v)]);
    vec![graph, group("Trigger", trig), stages, curves]
}

fn follower(s: &State, owner: Option<TrackId>, slot: usize, i: usize, f: &Follower, c: Color, banded: bool) -> Vec<El> {
    let kind = SourceKind::Follower(*f);
    let set = move |s: &mut State, label: &str, g: Box<dyn FnOnce(&mut Follower)>| {
        change_source(s, owner, slot, i, label, Gesture::Step, |k| {
            if let SourceKind::Follower(f) = k {
                g(f);
            }
        })
    };
    let listen = picker(&format!("mod-listen-{i}"), &Listen::ALL, Listen::name, f.listen, None, move |s: &mut State, v| set(s, "Follower input", Box::new(move |f| f.listen = v)));
    let transient = toggle(&format!("mod-transient-{i}"), "Transient", f.transient, c, "Follow only short bursts, such as drum hits", move |s: &mut State| set(s, "Follower mode", Box::new(|f| f.transient = !f.transient)));
    let hear = hearing(side_chain(s, owner, slot, f.listen == Listen::Key), i, f.band, f.audition, banded, move |s: &mut State, v| set(s, "Follower band", Box::new(move |f| f.band = v)), move |s: &mut State| set(s, "Follower audition", Box::new(|f| f.audition = !f.audition)));
    vec![group("Follow", [col().gap(5.0).child(listen).child(transient), col().gap(5.0).children(hear)]), group("Response", (0..3).map(|k| source_dial(owner, slot, i, &kind, k, c)))]
}

fn midi(owner: Option<TrackId>, slot: usize, i: usize, mi: &daw_core::modulation::MidiSource, c: Color) -> Vec<El> {
    let set = move |s: &mut State, label: &str, g: Box<dyn FnOnce(&mut daw_core::modulation::MidiSource)>| {
        change_source(s, owner, slot, i, label, Gesture::Step, |k| {
            if let SourceKind::Midi(m) = k {
                g(m);
            }
        })
    };
    let input = picker(&format!("mod-midi-{i}"), &MidiInput::ALL, MidiInput::name, mi.input, None, move |s: &mut State, v| set(s, "MIDI input", Box::new(move |m| m.input = v)));
    let response = picker(&format!("mod-response-{i}"), &Response::ALL, Response::name, mi.response, None, move |s: &mut State, v| set(s, "MIDI response", Box::new(move |m| m.response = v)));
    let mut cards = vec![group("MIDI", [col().gap(5.0).child(input).child(response)])];
    if mi.input == MidiInput::Controller {
        let p = Param { name: "Controller", min: 0.0, max: 127.0, default: 1.0, unit: daw_core::fx::Unit::Plain, log: false };
        cards.push(group("Controller", [plain_dial(format!("mod-cc-{i}"), p, mi.controller as f32, c, move |s: &mut State, v, g| {
            change_source(s, owner, slot, i, "MIDI controller", g, |k| {
                if let SourceKind::Midi(m) = k {
                    m.controller = v.round().clamp(0.0, 127.0) as u8;
                }
            })
        })]));
    }
    cards
}

fn xy(s: &State, owner: Option<TrackId>, slot: usize, i: usize, x: &Xy, c: Color) -> Vec<El> {
    let side = CARD_H;
    let w = if x.slider { 40.0 } else { side };
    let (lo, span) = if x.bipolar { (-1.0, 2.0) } else { (0.0, 1.0) };
    let px = |v: f32| (v - lo) / span;
    let mut sh = Shape::new().rect([w / 2.0, 0.0, 1.0, side], fg(0.05)).rect([0.0, side / 2.0, w, 1.0], fg(0.05));
    let at = [if x.slider { w / 2.0 } else { px(x.x) * w }, side - px(x.y) * side];
    sh = circle(sh, at, 7.0, c);
    let pad = canvas(sh.view_box(w, side)).size(w, side).radius(8.0).fill(WELL().alpha(0.9)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let vx = lo + (d.x / w).clamp(0.0, 1.0) * span;
        let vy = lo + (1.0 - d.y / side).clamp(0.0, 1.0) * span;
        let g = match d.phase {
            Phase::Down => Gesture::Begin,
            Phase::Move => Gesture::Update,
            Phase::Up if d.cancelled() => Gesture::Cancel,
            Phase::Up => Gesture::Commit,
        };
        change_source(s, owner, slot, i, "XY", g, |k| {
            if let SourceKind::Xy(x) = k
                && matches!(g, Gesture::Begin | Gesture::Update)
            {
                if !x.slider {
                    x.x = vx;
                }
                x.y = vy;
            }
        });
    });
    let _ = s;
    let bipolar = toggle(&format!("mod-bipolar-{i}"), "Bipolar", x.bipolar, c, "Run from −1 to 1 rather than 0 to 1", move |s: &mut State| {
        change_source(s, owner, slot, i, "XY range", Gesture::Step, |k| {
            if let SourceKind::Xy(x) = k {
                x.bipolar = !x.bipolar;
                if !x.bipolar {
                    x.x = x.x.max(0.0);
                    x.y = x.y.max(0.0);
                }
            }
        })
    });
    vec![group(if x.slider { "Slider" } else { "Pad" }, [pad]), group("Range", [bipolar])]
}

/// What a slot moves, in words.
fn target_name(s: &State, owner: Option<TrackId>, slot: usize, m: &Modulation, t: ModTarget) -> String {
    match t {
        ModTarget::Param(k) => s.chain(owner).get(slot).and_then(|f| f.builtin).and_then(|b| b.params().get(k as usize).map(|p| p.name.to_string())).unwrap_or_else(|| format!("Parameter {k}")),
        ModTarget::Source { source, param } => m.sources.get(source as usize).map(|src| format!("{} {}", src.name, src.kind.params().get(param as usize).map_or("", |p| p.name))).unwrap_or_default(),
        ModTarget::Amount(k) => m.slots.get(k as usize).map(|sl| format!("{} amount", target_name(s, owner, slot, m, sl.target))).unwrap_or_default(),
    }
}

fn targets(s: &State, owner: Option<TrackId>, slot: usize, m: &Modulation, i: usize) -> El {
    let c = color(&m.sources[i].kind);
    let rows: Vec<El> = m
        .slots
        .iter()
        .enumerate()
        .filter(|(_, sl)| sl.source as usize == i)
        .map(|(k, sl)| {
            let name = target_name(s, owner, slot, m, sl.target);
            let amount = mod_dial(format!("mod-amount-{k}"), daw_core::modulation::AMOUNT, sl.amount, "Amount", c, Some((owner, slot, ModTarget::Amount(k as u16))), move |s: &mut State, v, g| {
                change(s, owner, slot, "Modulation amount", g, |m| {
                    if let Some(sl) = m.slots.get_mut(k) {
                        sl.amount = v;
                    }
                })
            });
            let on = toggle(&format!("mod-on-{k}"), "On", sl.on, c, "Turn this modulation on or off", move |s: &mut State| {
                change(s, owner, slot, "Modulation on", Gesture::Step, |m| {
                    if let Some(sl) = m.slots.get_mut(k) {
                        sl.on = !sl.on;
                    }
                })
            });
            let invert = toggle(&format!("mod-invert-{k}"), "−", sl.invert, c, "Move the target the other way", move |s: &mut State| {
                change(s, owner, slot, "Invert modulation", Gesture::Step, |m| {
                    if let Some(sl) = m.slots.get_mut(k) {
                        sl.invert = !sl.invert;
                    }
                })
            });
            let remove = text_button(&format!("mod-drop-{k}"), "✕", None).on_press(move |s: &mut State| change(s, owner, slot, "Remove modulation", Gesture::Step, |m| m.drop_slot(k)));
            col().w(150.0).gap(4.0).center().child(text(name).font(TINY).color(TEXT_2())).child(amount).child(row().gap(4.0).child(on).child(invert).child(remove))
        })
        .collect();
    if rows.is_empty() {
        return group("Targets", [fx_kit::hint("Drag the handle onto any dial to modulate it").max_w(220.0)]);
    }
    let all = col()
        .gap(4.0)
        .child(text_button(&format!("mod-invert-all-{i}"), "Invert all", None).on_press(move |s: &mut State| change(s, owner, slot, "Invert modulation", Gesture::Step, |m| m.invert_source(i))))
        .child(text_button(&format!("mod-bypass-all-{i}"), "Bypass all", None).on_press(move |s: &mut State| change(s, owner, slot, "Bypass modulation", Gesture::Step, |m| m.bypass_source(i))))
        .child(text_button(&format!("mod-clear-all-{i}"), "Remove all", None).on_press(move |s: &mut State| change(s, owner, slot, "Remove modulation", Gesture::Step, |m| m.disconnect_source(i))));
    group("Targets", std::iter::once(all).chain(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_dropped_on_a_dial_modulates_it_and_removing_it_cleans_up() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Compressor");
        change(&mut s, id, 0, "Add", Gesture::Step, |m| {
            m.add(SourceKind::new("LFO").unwrap());
        });
        connect(&mut s, id, 0, ModDrag { source: 0, output: 0 }, ModTarget::Param(1));
        let m = modulation(&s, id, 0);
        assert_eq!(m.slots.len(), 1);
        assert_eq!(m.slots[0].target, ModTarget::Param(1));
        s.undo();
        assert!(modulation(&s, id, 0).slots.is_empty(), "connecting is one undo step");
        s.redo();
        change(&mut s, id, 0, "Remove", Gesture::Step, |m| m.remove(0));
        assert!(modulation(&s, id, 0).is_empty());
    }

    #[test]
    fn a_sources_targets_flip_and_clear_together_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Delay");
        change(&mut s, id, 0, "Add", Gesture::Step, |m| {
            m.add(SourceKind::new("LFO").unwrap());
        });
        let freeze = daw_core::fx::Builtin::new("Delay").unwrap().params().iter().position(|p| p.name == "Freeze").unwrap();
        connect(&mut s, id, 0, ModDrag { source: 0, output: 0 }, ModTarget::Param(freeze as u16));
        connect(&mut s, id, 0, ModDrag { source: 0, output: 0 }, ModTarget::Param(4));
        change(&mut s, id, 0, "Invert all", Gesture::Step, |m| m.invert_source(0));
        assert!(modulation(&s, id, 0).slots.iter().all(|sl| sl.invert), "freeze is a target like any dial");
        change(&mut s, id, 0, "Remove all", Gesture::Step, |m| m.disconnect_source(0));
        assert!(modulation(&s, id, 0).slots.is_empty());
        s.undo();
        assert_eq!(modulation(&s, id, 0).slots.len(), 2, "removing them all is one undo step");
    }
}
