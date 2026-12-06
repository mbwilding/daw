//! The Synthesiser's editor: three oscillators, the sub and noise, two filters, then envelopes,
//! LFOs and macros to drag onto any dial, the matrix of every link, and the voicing.

use super::fx_kit::{self, arc_in, circle, mod_ring, picker, toggle};
use super::modulation::{lfo_shape, plain_dial, sync_picker};
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, on_menu, text_button};
use crate::theme::*;
use daw_core::fx::{Param, Unit};
use daw_core::modulation::STEPS;
use daw_core::curve::Curve;
use daw_core::synthesiser::*;
use super::instrument::Inst;
use super::clip_record::RecordMode;
use daw_core::Instrument;
use rune_ui::{Color, Drag, El, Phase, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SynthTab {
    #[default]
    Sound,
    Matrix,
    Effects,
    Voicing,
    Mixer,
}

impl SynthTab {
    const ALL: [SynthTab; 5] = [SynthTab::Sound, SynthTab::Mixer, SynthTab::Matrix, SynthTab::Effects, SynthTab::Voicing];

    fn name(self) -> &'static str {
        match self {
            SynthTab::Sound => "Sound",
            SynthTab::Matrix => "Matrix",
            SynthTab::Effects => "Effects",
            SynthTab::Voicing => "Voicing",
            SynthTab::Mixer => "Mixer",
        }
    }
}

/// What a source handle carries while dragged onto a dial.
#[derive(Clone, Copy, Debug)]
pub struct SourceDrag(pub ModSource);

const CARD_W: f32 = 318.0;
const SHOW_W: f32 = 298.0;
const SHOW_H: f32 = 84.0;
const DRAG_AMOUNT: f32 = 0.25;
const OSC_NAMES: [&str; OSCS] = ["Osc A", "Osc B", "Osc C"];
const FILTER_NAMES: [&str; FILTERS] = ["Filter A", "Filter B"];

pub fn source_color(s: ModSource) -> Color {
    match s {
        ModSource::Env(_) => AMBER(),
        ModSource::Lfo(_) => VIOLET(),
        ModSource::Macro(_) => TEAL(),
        ModSource::Osc(_) | ModSource::Filter(_) => CYAN(),
        _ => ORANGE(),
    }
}

impl State {
    pub fn synthesiser(&self, id: Inst) -> Option<&Synthesiser> {
        match self.instrument(id)? {
            Instrument::Synthesiser(s) => Some(s),
            _ => None,
        }
    }

    pub fn change_synth(&mut self, id: Inst, label: &str, g: Gesture, f: impl FnOnce(&mut Synthesiser)) {
        self.change_instrument(id, label, g, |i| {
            if let Instrument::Synthesiser(s) = i {
                f(s);
            }
        });
    }

    /// Link `source` to parameter `target`, or select the link already there.
    pub fn synth_connect(&mut self, id: Inst, source: ModSource, target: u16) {
        if self.synthesiser(id).is_none_or(|s| s.target(target).is_none() || s.matrix.iter().any(|r| r.source == source && r.target == target)) {
            return;
        }
        self.change_synth(id, "Modulate", Gesture::Step, |s| {
            s.connect(source, target, DRAG_AMOUNT);
        });
    }
}

fn gesture(d: &Drag) -> Gesture {
    match d.phase {
        Phase::Down => Gesture::Begin,
        Phase::Move => Gesture::Update,
        Phase::Up if d.cancelled() => Gesture::Cancel,
        Phase::Up => Gesture::Commit,
    }
}

/// A dial for parameter `index`, ringed by what moves it. Drop a source on it to link them.
pub(super) fn dial(syn: &Synthesiser, id: Inst, index: usize, label: &'static str, color: Color) -> El {
    let p = Synthesiser::params()[index];
    link_dial(syn, id, index as u16, p, syn.get(index).unwrap_or(p.default), label, color, move |x, v| x.set(index, v))
}

/// A dial for matrix target `target`, ringed by the links to it, that takes a dropped source.
#[allow(clippy::too_many_arguments)]
fn link_dial(syn: &Synthesiser, id: Inst, target: u16, p: Param, value: f32, label: &'static str, color: Color, put: impl Fn(&mut Synthesiser, f32) + Clone + 'static) -> El {
    let norm = p.normalise(value);
    let bipolar = p.min < 0.0 && p.max > 0.0;
    let rings: Vec<&Route> = syn.matrix.iter().filter(|r| r.on && r.target == target).collect();
    let mut sh = arc_in(norm, bipolar, color, if rings.is_empty() { 13.0 } else { 10.5 });
    for r in &rings {
        sh = mod_ring(sh, norm, r.amount, 0.0, r.source.bipolar() || r.bipolar, 14.6, source_color(r.source));
    }
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    let param = match syn.target(target) {
        Some(daw_core::synthesiser::Target::Param(i)) => Some(i),
        _ => None,
    };
    let dot = param.and_then(|i| {
        MIDI.with(|m| {
            let (maps, learning) = &*m.borrow();
            fx_kit::midi_dot(*learning == Some(i as u16), maps.iter().find(|(p, _)| *p == i as u16).map(|(_, c)| c.label()), 58.0)
        })
    });
    let key = format!("syn-{}-{target}", id.key());
    let face = crate::kit::dial_face_with(label, sh, super::typing::value(&key, p.format(value))).w(58.0).children(dot);
    let (wheel_put, typed_put) = (put.clone(), put.clone());
    let set = move |s: &mut State, v: f64, g: Gesture| s.change_synth(id, label, g, |x| put(x, p.denormalise(v as f32)));
    let typed = move |s: &mut State, v: f32, g: Gesture| s.change_synth(id, label, g, |x| typed_put(x, v));
    let dial = crate::kit::drag_number(&key, norm as f64, range, face, label, set)
        .on_wheel(move |s: &mut State, e: WheelEvent, _| {
            let to = (norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }).clamp(0.0, 1.0);
            s.change_synth(id, label, Gesture::Step, |x| wheel_put(x, p.denormalise(to)));
            true
        })
        .on_payload_drop_as(move |s: &mut State, d: &SourceDrag, _, _| s.synth_connect(id, d.0, target));
    let dial = super::typing::typable(dial, &key, p, value, typed);
    match param {
        Some(i) => crate::midi_learn::on_dial(dial, Some(id.track), id.slot, i),
        None => dial,
    }
}

/// The open synthesiser's parameters that controllers move, and the one learning.
type Mapped = (Vec<(u16, daw_core::midi_map::Control)>, Option<u16>);

thread_local! {
    /// What the synthesiser's editor being drawn has mapped.
    static MIDI: std::cell::RefCell<Mapped> = const { std::cell::RefCell::new((Vec::new(), None)) };
}

fn number(key: String, label: &'static str, value: i32, [min, max, reset]: [i32; 3], color: Color, set: impl Fn(&mut State, i32, Gesture) + 'static) -> El {
    let p = Param { name: label, min: min as f32, max: max as f32, default: reset as f32, unit: Unit::Plain, log: false };
    let norm = p.normalise(value as f32);
    let face = crate::kit::dial_face(label, arc_in(norm, min < 0 && max > 0, color, 13.0), value.to_string()).min_w(58.0).px(4.0);
    let range = NumberRange { per_point: 0.08, min: min as f64, max: max as f64, reset: reset as f64 };
    crate::kit::drag_number(&key, value as f64, range, face, label, move |s: &mut State, v, g| set(s, v.round() as i32, g))
}

pub(super) fn card(key: String, head: El, body: impl IntoIterator<Item = El>) -> El {
    col().key(key).w(CARD_W).gap(8.0).padding(10.0).radius(10.0).fill(fg(0.025)).border(1.0, fg(0.06)).child(head).children(body)
}

pub(super) type Power = Option<(bool, Color, Box<dyn Fn(&mut State)>)>;

pub(super) fn head(title: &str, on: Power, rest: impl IntoIterator<Item = El>) -> El {
    let power = on.map(|(on, c, press)| {
        let light = el().size(8.0, 8.0).radius(4.0).fill(if on { c } else { fg(0.14) }).box_shadow(glow(c, if on { 6.0 } else { 0.0 }, if on { 0.8 } else { 0.0 }));
        row().size(22.0, 22.0).center().radius(6.0).role("switch").focusable(true).label(format!("{title} on")).hover_fill(fg(0.08)).child(light).on_press(move |s: &mut State| press(s))
    });
    row().h(26.0).gap(8.0).center_y().children(power).child(text(title.to_uppercase()).font(TINY).color(FAINT())).child(el().grow(1.0)).children(rest)
}

fn well(sh: Shape) -> El {
    canvas(sh.view_box(SHOW_W, SHOW_H)).size(SHOW_W, SHOW_H).radius(8.0).clip_rounded(8.0).fill(WELL().alpha(0.9))
}

fn wave_shape(table: &daw_dsp::synth::Wavetable, position: f32, color: Color, on: bool) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let mut sh = Shape::new().rect([0.0, h * 0.58, w, 1.0], fg(0.06));
    let line = |pos: f32| -> Vec<[f32; 2]> {
        let (dx, dy) = (pos * 48.0, pos * 22.0);
        table.shape(pos, 96).iter().enumerate().map(|(i, v)| [10.0 + dx + i as f32 / 95.0 * (w - 70.0), h * 0.62 - dy - v * h * 0.28]).collect()
    };
    for k in (0..8).rev() {
        sh = sh.stroke(line(k as f32 / 7.0), 1.0, fg(0.07));
    }
    sh.stroke(line(position), 2.0, if on { color } else { fg(0.3) })
}

/// The file's waveform, its read point and, for grains, how long each is.
fn audio_shape(a: &daw_dsp::synth::SourceAudio, osc: &Osc, color: Color) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let cols = w as usize / 2;
    let n = a.len().max(1);
    let mut sh = Shape::new().rect([0.0, h / 2.0, w, 1.0], fg(0.06));
    for c in 0..cols {
        let (from, to) = (c * n / cols, ((c + 1) * n / cols).max(c * n / cols + 1));
        let stride = ((to - from) / 48).max(1);
        let top = (from..to.min(n)).step_by(stride).map(|i| a.frames[i][0].abs().max(a.frames[i][1].abs())).fold(0.0f32, f32::max);
        let y = top.min(1.0) * (h / 2.0 - 4.0);
        sh = sh.rect([c as f32 * 2.0, h / 2.0 - y, 1.5, 2.0 * y + 1.0], color.alpha(if osc.on { 0.45 } else { 0.15 }));
    }
    let x = osc.position * w;
    if osc.mode == OscMode::Granular {
        let span = (osc.grain_ms * 0.001 * a.rate / n as f32 * w).max(2.0);
        sh = sh.rect([x, 0.0, span, h], color.alpha(0.16));
    }
    sh.rect([x - 1.0, 0.0, 2.0, h], if osc.on { TEXT() } else { fg(0.3) })
}

fn pick_audio(s: &mut State, tx: &mut Tx, id: Inst, o: usize) {
    let options = s.audio_file_options(format!("Audio for {}", OSC_NAMES[o]));
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            s.media.request(&path);
            s.change_synth(id, "Oscillator audio", Gesture::Step, |x| {
                x.audio[o] = Some(path);
                x.oscs[o].cycle = None;
            });
        }
    });
}

fn pick_sfz(s: &mut State, tx: &mut Tx, id: Inst, o: usize) {
    let options = rune_ui::FileDialogOptions {
        title: format!("SFZ instrument for {}", OSC_NAMES[o]),
        directory: s.browser.dir.clone(),
        filters: vec![("SFZ".into(), vec!["sfz".into()])],
        ..rune_ui::FileDialogOptions::default()
    };
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = s.load_sfz(id, o, &path)
        {
            s.notice = Some(e);
        }
    });
}

/// Each region as a block across the keys it plays, as high as its velocities, its root marked.
fn regions_shape(regions: &[Region], color: Color, on: bool) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let x = |k: f32| k / 128.0 * w;
    let y = |v: f32| h - 4.0 - v / 127.0 * (h - 8.0);
    let mut sh = Shape::new();
    for octave in 1..11 {
        sh = sh.rect([x(octave as f32 * 12.0), 0.0, 1.0, h], fg(if octave == 5 { 0.12 } else { 0.05 }));
    }
    let c = if on { color } else { fg(0.3) };
    for r in regions {
        let (x0, x1) = (x(r.keys[0] as f32), x(r.keys[1] as f32 + 1.0));
        let (y0, y1) = (y(r.velocities[1] as f32), y(r.velocities[0] as f32 - 1.0));
        sh = sh.rect([x0, y0, (x1 - x0 - 1.0).max(1.0), (y1 - y0).max(1.0)], c.alpha(0.22)).rect([x0, y0, (x1 - x0 - 1.0).max(1.0), 1.5], c);
        sh = sh.rect([x(r.root as f32 + 0.5) - 0.5, y0, 1.0, y1 - y0], TEXT().alpha(0.5));
    }
    sh
}

/// Which part of each oscillator its card shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OscPage {
    #[default]
    Pitch,
    Unison,
    Warp,
    Mode,
    Out,
}

impl OscPage {
    const ALL: [OscPage; 5] = [OscPage::Pitch, OscPage::Unison, OscPage::Warp, OscPage::Mode, OscPage::Out];

    fn name(self) -> &'static str {
        match self {
            OscPage::Pitch => "Pitch",
            OscPage::Unison => "Unison",
            OscPage::Warp => "Warp",
            OscPage::Mode => "Mode",
            OscPage::Out => "Out",
        }
    }
}

const fn param(name: &'static str, min: f32, max: f32, default: f32, unit: Unit) -> Param {
    Param { name, min, max, default, unit, log: false }
}

/// A dial for a setting that isn't modulated, written by `put`.
fn field(id: Inst, key: String, p: Param, value: f32, c: Color, put: impl Fn(&mut Synthesiser, f32) + Clone + 'static) -> El {
    plain_dial(key, p, value, c, move |s: &mut State, v, g| {
        let put = put.clone();
        s.change_synth(id, p.name, g, move |x| put(x, v))
    })
}

/// A switch for a setting, flipped by `flip`.
fn flag(id: Inst, key: String, label: &'static str, on: bool, c: Color, help: &'static str, flip: impl Fn(&mut Synthesiser) + 'static) -> El {
    toggle(&key, label, on, c, help, move |s: &mut State| s.change_synth(id, label, Gesture::Step, &flip))
}

pub(super) fn dials(items: impl IntoIterator<Item = El>) -> El {
    row().gap(0.0).center_y().flex_wrap().children(items)
}

/// A drawn line across 0 to 1, from `lo` to `hi` up: drag a point to move it, press between
/// points to add one, double click one to remove it.
#[allow(clippy::too_many_arguments)]
fn curve_pad(id: Inst, key: String, curve: &Curve, [w, h]: [f32; 2], [lo, hi]: [f32; 2], c: Color, label: &'static str, i: usize, get: fn(&mut Synthesiser, usize) -> &mut Curve) -> El {
    let to_px = move |at: f64, value: f64| [at as f32 * w, h - 4.0 - (value as f32 - lo) / (hi - lo) * (h - 8.0)];
    let line: Vec<[f32; 2]> = (0..=64).map(|k| k as f64 / 64.0).map(|x| to_px(x, curve.value_at(x).unwrap_or(0.0))).collect();
    let sh = curve.points.iter().fold(Shape::new().stroke(line, 2.0, c), |sh, p| circle(sh, to_px(p.at, p.value), 3.5, c));
    canvas(sh.view_box(w, h)).key(key).size(w, h).radius(8.0).fill(WELL().alpha(0.9)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let at = (d.x / w).clamp(0.0, 1.0) as f64;
        let value = (lo + (1.0 - (d.y - 4.0) / (h - 8.0)) * (hi - lo)).clamp(lo, hi) as f64;
        let (down, clicks, (x, y)) = (d.phase == Phase::Down, d.clicks, (d.x, d.y));
        let mut grabbed = d.data as i64 - 1;
        s.change_synth(id, label, gesture(d), |syn| {
            let cv = get(syn, i);
            let n = cv.points.len();
            if down {
                let hit = cv.points.iter().position(|p| {
                    let q = to_px(p.at, p.value);
                    (q[0] - x).abs() < 8.0 && (q[1] - y).abs() < 8.0
                });
                grabbed = match hit {
                    Some(k) if clicks >= 2 && k > 0 && k + 1 < n => {
                        cv.points.remove(k);
                        -1
                    }
                    Some(k) => k as i64,
                    None => cv.insert(daw_core::curve::Point::new(at, value)) as i64,
                };
            } else if let Ok(k) = usize::try_from(grabbed)
                && k < n
            {
                let (before, after) = (if k == 0 { 0.0 } else { cv.points[k - 1].at }, if k + 1 == n { 1.0 } else { cv.points[k + 1].at });
                let p = &mut cv.points[k];
                p.at = if k == 0 { 0.0 } else if k + 1 == n { 1.0 } else { at.clamp(before, after) };
                p.value = value;
            }
        });
        d.data = (grabbed + 1) as f32;
    })
}

/// Levels from 0 to 1 as bars, set by dragging across them.
fn bars(key: String, values: &[f32], [w, h]: [f32; 2], c: Color, label: &'static str, id: Inst, set: impl Fn(&mut Synthesiser, usize, f32) + Clone + 'static) -> El {
    let n = values.len().max(1);
    let bw = w / n as f32;
    let sh = values.iter().enumerate().fold(Shape::new(), |sh, (k, &v)| {
        let (x0, x1, y) = (k as f32 * bw + 1.5, (k + 1) as f32 * bw - 1.5, h - 2.0 - v.clamp(0.0, 1.0) * (h - 4.0));
        sh.fill(vec![[x0, h - 2.0], [x0, y], [x1, y], [x1, h - 2.0]], c.alpha(0.7))
    });
    canvas(sh.view_box(w, h)).key(key).size(w, h).radius(6.0).fill(WELL().alpha(0.9)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let k = ((d.x / bw) as usize).min(n - 1);
        let v = (1.0 - (d.y - 2.0) / (h - 4.0)).clamp(0.0, 1.0);
        let set = set.clone();
        s.change_synth(id, label, gesture(d), move |x| set(x, k, v));
    })
}

/// Where a source goes: its output, the balance between the filters, its bus sends, and
/// whether the first envelope shapes it going straight out.
#[allow(clippy::too_many_arguments)]
fn out_row(syn: &Synthesiser, id: Inst, key: &str, out: Out, env: bool, [balance, bus]: [usize; 2], c: Color, set_out: impl Fn(&mut Synthesiser, Out) + 'static, flip_env: impl Fn(&mut Synthesiser) + 'static) -> El {
    let pick = picker(&format!("{key}-out"), &Out::ALL, Out::name, out, None, move |s: &mut State, v| s.change_synth(id, "Output", Gesture::Step, |x| set_out(x, v)));
    let extra = match out {
        Out::Filter => Some(dial(syn, id, balance, "A · B", c)),
        Out::Main | Out::Direct => Some(flag(id, format!("{key}-env"), "Envelope", env, c, "The first envelope shapes its level", flip_env)),
        Out::None => None,
    };
    dials([pick].into_iter().chain(extra).chain([dial(syn, id, bus, "Bus 1", c), dial(syn, id, bus + 1, "Bus 2", c)]))
}

fn osc_card(s: &State, syn: &Synthesiser, id: Inst, o: usize) -> El {
    let osc = syn.oscs[o];
    let c = fx_kit::band_color(o);
    let b = OSC_START + o * OSC_PARAMS;
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let key = |k: &str| format!("syn-{k}-{o}");
    let ofield = |k: &str, p: Param, v: f32, put: fn(&mut Osc, f32)| field(id, key(k), p, v, c, move |x, v| put(&mut x.oscs[o], v));
    let oflag = |k: &str, label: &'static str, on: bool, help: &'static str, flip: fn(&mut Osc)| flag(id, key(k), label, on, c, help, move |x| flip(&mut x.oscs[o]));
    let mode = picker(&key("mode"), &OscMode::ALL, OscMode::name, osc.mode, Some(c), move |s: &mut State, m| set(s, "Oscillator mode", Box::new(move |x| x.mode = m)));
    let audio = syn.audio[o].as_ref().and_then(|p| s.media.get(p)).map(|c| daw_engine::source_audio(&c));
    let file = syn.audio[o].as_ref().map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()));
    let regions = syn.regions[o].len();
    let source = match (&file, osc.mode) {
        (_, OscMode::Multisample) if regions == 0 => row().gap(6.0).center_y().child(fx_kit::action(&key("load"), "Load SFZ…", "Choose an SFZ instrument for this oscillator to play", 120.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o))).child(text("No instrument").font(SMALL).color(FAINT())),
        (_, OscMode::Multisample) => row()
            .gap(6.0)
            .center_y()
            .child(text(format!("{regions} {}", if regions == 1 { "region" } else { "regions" })).font(SMALL).color(TEXT_2()).grow(1.0).min_w(0.0))
            .child(text_button(&key("load"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o)))
            .child(text_button(&key("unload"), "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Multisample", Gesture::Step, |x| x.regions[o].clear()))),
        (None, OscMode::Wavetable) => row().gap(6.0).center_y().child(picker(&key("table"), &Table::ALL, Table::name, osc.table, None, move |s: &mut State, t| set(s, "Wavetable", Box::new(move |x| x.table = t)))).child(fx_kit::action(&key("load"), "Audio…", "Cut a wavetable from an audio file by its pitch", 76.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o))).child(fx_kit::action(&key("edit"), "Edit…", "Draw, reshape and import this table's frames", 60.0).on_press(move |s: &mut State| s.open_table_editor(id, o))),
        (None, _) => row().gap(6.0).center_y().child(fx_kit::action(&key("load"), "Load audio…", "Choose the audio this oscillator plays", 130.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o))).child(text("No file").font(SMALL).color(FAINT())),
        (Some(name), _) => row()
            .gap(6.0)
            .center_y()
            .child(text(name.clone()).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
            .child(text_button(&key("load"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o)))
            .children((osc.mode == OscMode::Wavetable).then(|| text_button(&key("edit"), "Edit…", None).on_press(move |s: &mut State| s.open_table_editor(id, o))))
            .child(text_button(&key("unload"), "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Oscillator audio", Gesture::Step, |x| { x.audio[o] = None; x.oscs[o].cycle = None }))),
    };
    let shape = match (osc.mode, &audio) {
        (OscMode::Multisample, _) => regions_shape(&syn.regions[o], c, osc.on),
        (OscMode::Wavetable, Some(a)) => daw_dsp::synth::audio::wavetable_of(a, osc.cycle).map_or_else(Shape::new, |t| wave_shape(&t, osc.position, c, osc.on)),
        (OscMode::Wavetable, None) => wave_shape(&daw_dsp::synth::wavetable(osc.table), osc.position, c, osc.on),
        (_, Some(a)) => audio_shape(a, &osc, c),
        (_, None) => Shape::new(),
    };
    let show = well(shape).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let g = gesture(d);
        let to = (d.x / SHOW_W).clamp(0.0, 1.0);
        s.change_synth(id, "Position", g, |x| x.set(b + OSC_POSITION, to));
    });
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| set(s, "Oscillator", Box::new(|x| x.on = !x.on)));
    let pages = row().gap(3.0).children(OscPage::ALL.map(|p| chip(&format!("syn-page-{}-{o}", p.name()), p.name(), s.synth_osc_page == p, c, p.name(), 56.0).on_press(move |s: &mut State| s.synth_osc_page = p)));
    let audio_mode = osc.mode != OscMode::Wavetable;
    let page: Vec<El> = match s.synth_osc_page {
        OscPage::Pitch => {
            let octave = number(key("oct"), "Octave", osc.octave as i32, [-4, 4, 0], c, move |s, v, g| s.change_synth(id, "Octave", g, |x| x.oscs[o].octave = v as i8));
            let pitch_mode = picker(&key("pmode"), &PitchMode::ALL, PitchMode::name, osc.pitch_mode, None, move |s: &mut State, v| set(s, "Pitch mode", Box::new(move |x| x.pitch_mode = v)));
            let by: Vec<El> = match osc.pitch_mode {
                PitchMode::Semitones => vec![dial(syn, id, b + OSC_SEMITONES, "Semi", c)],
                PitchMode::Harmonics => vec![number(key("harm"), "Harmonic", osc.harmonic as i32, [1, 64, 1], c, move |s, v, g| s.change_synth(id, "Harmonic", g, |x| x.oscs[o].harmonic = v as u8))],
                PitchMode::Ratio => {
                    let names: &'static [Option<u8>] = &[None, Some(0), Some(1), Some(2)];
                    let of = picker(&key("ratio-of"), names, |v| v.map_or("Note", |k| OSC_NAMES[k as usize]), osc.ratio_of, None, move |s: &mut State, v| set(s, "Ratio of", Box::new(move |x| x.ratio_of = v)));
                    vec![ofield("ratio", Param { log: true, ..param("Ratio", 0.0625, 16.0, 1.0, Unit::Plain) }, osc.ratio, |x, v| x.ratio = v), of]
                }
            };
            let memory = picker(&key("memory"), &PhaseMemory::ALL, PhaseMemory::name, osc.phase_memory, None, move |s: &mut State, v| set(s, "Phase memory", Box::new(move |x| x.phase_memory = v)));
            vec![
                dials([dial(syn, id, b + OSC_POSITION, "Position", c), dial(syn, id, b + OSC_LEVEL, "Level", c), dial(syn, id, b + OSC_PAN, "Pan", c), octave, dial(syn, id, b + OSC_FINE, "Fine", c)]),
                dials([pitch_mode].into_iter().chain(by).chain([dial(syn, id, b + OSC_COARSE, "Coarse", c)])),
                dials([dial(syn, id, b + OSC_PHASE, "Phase", c), dial(syn, id, b + OSC_RANDOM_PHASE, "Random", c), memory]),
                dials([
                    oflag("track", "Key track", osc.track_pitch, "Follow the note; off, it holds one pitch", |x| x.track_pitch = !x.track_pitch),
                    oflag("bend", "Bend", osc.track_bend, "Follow the pitch wheel", |x| x.track_bend = !x.track_bend),
                    oflag("legato", "Restart", osc.phase_legato, "Legato notes and stolen voices start their cycles again", |x| x.phase_legato = !x.phase_legato),
                    oflag("smooth", "Smooth", osc.smooth, "Glide between a table's shapes instead of stepping", |x| x.smooth = !x.smooth),
                ]),
            ]
        }
        OscPage::Unison => {
            let unison = number(key("uni"), "Voices", osc.unison as i32, [1, UNISON as i32, 1], c, move |s, v, g| s.change_synth(id, "Unison", g, |x| x.oscs[o].unison = v as u8));
            let umode = picker(&key("umode"), &UnisonMode::ALL, UnisonMode::name, osc.unison_mode, None, move |s: &mut State, v| set(s, "Unison mode", Box::new(move |x| x.unison_mode = v)));
            let stack = picker(&key("stack"), &Stack::ALL, Stack::name, osc.stack, None, move |s: &mut State, v| set(s, "Stack", Box::new(move |x| x.stack = v)));
            let mut v = vec![
                dials([unison, dial(syn, id, b + OSC_DETUNE, "Detune", c), ofield("range", param("Range", 0.0, 48.0, 1.0, Unit::Plain), osc.range, |x, v| x.range = v), dial(syn, id, b + OSC_BLEND, "Blend", c), dial(syn, id, b + OSC_WIDTH, "Width", c)]),
                dials([umode, stack]),
                dials([dial(syn, id, b + OSC_SPREAD_POSITION, "Position", c), dial(syn, id, b + OSC_SPREAD_WARP, "Warp", c), dial(syn, id, b + OSC_SPREAD_WARP2, "Warp 2", c)]),
            ];
            if audio_mode {
                let spawn = (osc.mode == OscMode::Granular).then(|| picker(&key("spawn"), &Spawn::ALL, Spawn::name, osc.spawn, None, move |s: &mut State, v| set(s, "Spawn", Box::new(move |x| x.spawn = v))));
                v.push(dials([dial(syn, id, b + OSC_UNISON_START, "Start", c), dial(syn, id, b + OSC_UNISON_SPAN, "Span", c)].into_iter().chain(spawn)));
            }
            v
        }
        OscPage::Warp => {
            let warp = |k: usize| {
                let w = osc.warps[k];
                let pick = picker(&format!("syn-warp-{o}-{k}"), &Warp::ALL, Warp::name, w, None, move |s: &mut State, w| set(s, "Warp", Box::new(move |x| x.warps[k] = w)));
                let src = w.has_source().then(|| {
                    let choices = WarpSource::choices(o, w == Warp::Pd);
                    let at = choices.iter().position(|v| *v == osc.warp_sources[k]).unwrap_or(0);
                    let src_key = format!("syn-wsrc-{o}-{k}");
                    let menu = move |_: &State| WarpSource::choices(o, w == Warp::Pd).iter().enumerate().fold(PopupMenu::new(), |m, (i, v)| m.item(PopupItem::new(format!("{i}"), v.name()).checked(i == at)));
                    on_menu(text_button(&src_key, &format!("{} ▾", osc.warp_sources[k].name()), None), src_key, menu, move |s: &mut State, p| {
                        if let Some(v) = p.parse::<usize>().ok().and_then(|i| WarpSource::choices(o, w == Warp::Pd).get(i).copied()) {
                            set(s, "Warp source", Box::new(move |x| x.warp_sources[k] = v));
                        }
                    })
                });
                let fm = (w == Warp::Fm).then(|| picker(&format!("syn-fm-{o}-{k}"), &FmKind::ALL, FmKind::name, osc.fm_kinds[k], None, move |s: &mut State, v| set(s, "FM type", Box::new(move |x| x.fm_kinds[k] = v))));
                dials([pick, dial(syn, id, b + OSC_WARP + k, if k == 0 { "Warp" } else { "Warp 2" }, c)].into_iter().chain(src).chain(fm))
            };
            let swap = text_button(&key("swap"), "Swap warps", None).on_press(move |s: &mut State| {
                s.change_synth(id, "Swap warps", Gesture::Step, |x| {
                    let osc = &mut x.oscs[o];
                    osc.warps.swap(0, 1);
                    osc.warp_amounts.swap(0, 1);
                    osc.warp_sources.swap(0, 1);
                    osc.fm_kinds.swap(0, 1);
                })
            });
            vec![warp(0), warp(1), row().child(swap)]
        }
        OscPage::Mode => mode_page(s, syn, id, o, c),
        OscPage::Out => vec![
            out_row(syn, id, &key("route"), osc.out, osc.env, [b + OSC_BALANCE, b + OSC_BUS1], c, move |x, v| x.oscs[o].out = v, move |x| x.oscs[o].env = !x.oscs[o].env),
            dials([
                oflag("fold", "Fold keys", osc.fold, "Notes outside its keys fold into them instead of staying silent", |x| x.fold = !x.fold),
                oflag("feeds", "Feeds warps", osc.feeds_warps, "Outside its keys it's silent but still feeds other oscillators' warps", |x| x.feeds_warps = !x.feeds_warps),
            ]),
        ],
    };
    card(format!("syn-osc-{o}"), head(OSC_NAMES[o], Some((osc.on, c, power)), [mode]), [source, show, pages].into_iter().chain(page))
}

/// The settings only an oscillator's mode has.
fn mode_page(s: &State, syn: &Synthesiser, id: Inst, o: usize, c: Color) -> Vec<El> {
    let osc = syn.oscs[o];
    let b = OSC_START + o * OSC_PARAMS;
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let key = |k: &str| format!("syn-{k}-{o}");
    let ofield = |k: &str, p: Param, v: f32, put: fn(&mut Osc, f32)| field(id, key(k), p, v, c, move |x, v| put(&mut x.oscs[o], v));
    let oflag = |k: &str, label: &'static str, on: bool, help: &'static str, flip: fn(&mut Osc)| flag(id, key(k), label, on, c, help, move |x| flip(&mut x.oscs[o]));
    let root = number(key("root"), "Root", osc.root as i32, [0, 127, 60], c, move |s, v, g| s.change_synth(id, "Root", g, |x| x.oscs[o].root = v as u8));
    let scan = || {
        let range = picker(&key("srange"), &ScanRange::ALL, ScanRange::name, osc.scan_range, None, move |s: &mut State, v| set(s, "Scan range", Box::new(move |x| x.scan_range = v)));
        dials([
            range,
            oflag("srev", "Reverse", osc.scan_reverse, "Play backwards", |x| x.scan_reverse = !x.scan_reverse),
            oflag("stempo", "Tempo", osc.scan_tempo, "The scan rate follows the tempo", |x| x.scan_tempo = !x.scan_tempo),
            oflag("skey", "Key", osc.scan_key, "The scan rate follows the note", |x| x.scan_key = !x.scan_key),
        ])
    };
    let pad = || {
        let targets = XyTarget::for_mode(osc.mode);
        let target = picker(&key("xyt"), targets, XyTarget::name, osc.xy_target, None, move |s: &mut State, v| set(s, "Pad target", Box::new(move |x| x.xy_target = v)));
        dials([oflag("manual", "Pad", osc.manual, "Set the read point by hand instead of scanning; up and down moves the target", |x| x.manual = !x.manual), target, dial(syn, id, b + OSC_XY, "Pad Y", c)])
    };
    let _ = s;
    match osc.mode {
        OscMode::Wavetable => vec![text("Drag across the picture to move through the table. Load audio to cut a table from it.").font(SMALL).color(FAINT()).wrap()],
        OscMode::Sample => {
            let loop_mode = picker(&key("loop"), &LoopMode::ALL, LoopMode::name, osc.loop_mode, None, move |s: &mut State, v| set(s, "Loop", Box::new(move |x| x.loop_mode = v)));
            let slice_mode = picker(&key("slice"), &SliceMode::ALL, SliceMode::name, osc.slice_mode, None, move |s: &mut State, v| set(s, "Slicing", Box::new(move |x| x.slice_mode = v)));
            let slice_play = picker(&key("splay"), &SlicePlay::ALL, SlicePlay::name, osc.slice_play, None, move |s: &mut State, v| set(s, "Slice play", Box::new(move |x| x.slice_play = v)));
            let slice_root = number(key("sroot"), "First slice", osc.slice_root as i32, [0, 127, 36], c, move |s, v, g| s.change_synth(id, "Slice root", g, |x| x.oscs[o].slice_root = v as u8));
            let beats = ofield("beats", param("Beats", 0.0, 64.0, 0.0, Unit::Plain), osc.length_beats.unwrap_or(0.0), |x, v| x.length_beats = (v >= 0.25).then_some(v));
            let mut v = vec![
                dials([root, dial(syn, id, b + OSC_END, "End", c), dial(syn, id, b + OSC_RANDOM_START, "Random", c), beats]),
                dials([loop_mode, dial(syn, id, b + OSC_LOOP_START, "Loop start", c), dial(syn, id, b + OSC_LOOP_END, "Loop end", c), dial(syn, id, b + OSC_CROSSFADE, "Crossfade", c)]),
                dials([
                    oflag("rel", "Relative", osc.relative_loop, "The loop moves with the start", |x| x.relative_loop = !x.relative_loop),
                    oflag("exit", "Exit", osc.exit_loop, "Play on past the loop once the note is let go", |x| x.exit_loop = !x.exit_loop),
                    oflag("srev", "Reverse", osc.scan_reverse, "Play backwards from the end", |x| x.scan_reverse = !x.scan_reverse),
                ]),
                dials([slice_mode, slice_play]),
            ];
            if osc.slice_mode != SliceMode::Off {
                v.push(dials([slice_root, dial(syn, id, b + OSC_SLICE, "Shift", c)].into_iter().chain((osc.slice_mode == SliceMode::Auto).then(|| ofield("thresh", param("Threshold", 0.0, 1.0, 0.3, Unit::Percent), osc.slice_threshold, |x, v| x.slice_threshold = v)))));
            }
            v.push(dials([
                ofield("fade", param("Fade", 0.0, 500.0, 0.0, Unit::Ms), osc.fade_ms, |x, v| x.fade_ms = v),
                oflag("norm", "Normalise", osc.normalise, "Raise the sample to full level", |x| x.normalise = !x.normalise),
                oflag("rev", "Flip", osc.reverse, "Reverse the sample itself", |x| x.reverse = !x.reverse),
            ]));
            v
        }
        OscMode::Granular => {
            let window = picker(&key("window"), &GrainWindow::ALL, GrainWindow::name, osc.window, None, move |s: &mut State, w| set(s, "Grain window", Box::new(move |x| x.window = w)));
            let density_mode = picker(&key("dmode"), &DensityMode::ALL, DensityMode::name, osc.density_mode, None, move |s: &mut State, v| set(s, "Density mode", Box::new(move |x| x.density_mode = v)));
            let length_mode = picker(&key("lmode"), &LengthMode::ALL, LengthMode::name, osc.length_mode, None, move |s: &mut State, v| set(s, "Length mode", Box::new(move |x| x.length_mode = v)));
            let density = match osc.density_mode {
                DensityMode::Sync => ofield("dbeats", param("Beats apart", 0.03125, 4.0, 0.125, Unit::Plain), osc.density_beats, |x, v| x.density_beats = v),
                _ => dial(syn, id, b + OSC_DENSITY, "Density", c),
            };
            let length = match osc.length_mode {
                LengthMode::Sync => ofield("gbeats", param("Beats long", 0.03125, 4.0, 0.25, Unit::Plain), osc.grain_beats, |x, v| x.grain_beats = v),
                LengthMode::Percent => ofield("gpct", param("Length", 0.1, 8.0, 1.0, Unit::Plain), osc.grain_percent, |x, v| x.grain_percent = v),
                LengthMode::Free => dial(syn, id, b + OSC_GRAIN, "Size", c),
            };
            let most = number(key("max"), "Most", osc.max_grains as i32, [1, 64, 64], c, move |s, v, g| s.change_synth(id, "Most grains", g, |x| x.oscs[o].max_grains = v as u16));
            vec![
                dials([density_mode, density, length_mode, length]),
                dials([dial(syn, id, b + OSC_SCAN, "Scan", c), root, most, oflag("jump", "Jump", osc.jump_start, "Start at full density", |x| x.jump_start = !x.jump_start)]),
                scan(),
                dials([window, dial(syn, id, b + OSC_WINDOW_AMOUNT, "Window", c), dial(syn, id, b + OSC_WINDOW_SKEW, "Skew", c)]),
                dials([dial(syn, id, b + OSC_SPRAY, "Offset", c), dial(syn, id, b + OSC_RAND_DIR, "Direction", c), dial(syn, id, b + OSC_GRAIN_PITCH, "Pitch", c), dial(syn, id, b + OSC_RAND_LENGTH, "Length", c), dial(syn, id, b + OSC_RAND_PAN, "Pan", c)]),
                dials([dial(syn, id, b + OSC_RAND_LEVEL, "Level", c), dial(syn, id, b + OSC_RAND_WINDOW, "Window", c), dial(syn, id, b + OSC_RAND_SKEW, "Skew", c), dial(syn, id, b + OSC_RAND_WARP, "Warp", c), dial(syn, id, b + OSC_RAND_WARP2, "Warp 2", c)]),
                dials([
                    oflag("grev", "Reverse", osc.reverse_grains, "Every grain plays backwards", |x| x.reverse_grains = !x.reverse_grains),
                    oflag("gloop", "In loop", osc.loop_grains, "Grains stay between the loop points", |x| x.loop_grains = !x.loop_grains),
                    dial(syn, id, b + OSC_LOOP_START, "Loop start", c),
                    dial(syn, id, b + OSC_LOOP_END, "Loop end", c),
                ]),
                pad(),
            ]
        }
        OscMode::Spectral => vec![
            dials([dial(syn, id, b + OSC_SCAN, "Scan", c), dial(syn, id, b + OSC_SHIFT, "Shift", c), dial(syn, id, b + OSC_LOW, "Low cut", c), dial(syn, id, b + OSC_HIGH, "High cut", c), root]),
            scan(),
            dials([dial(syn, id, b + OSC_SPEC_CUT, "Filter", c), dial(syn, id, b + OSC_SPEC_MIX, "Filter mix", c)]),
            dials([
                oflag("csmooth", "Gentle", osc.cut_smooth, "The low and high cuts slope gently", |x| x.cut_smooth = !x.cut_smooth),
                oflag("post", "After warp", osc.post_warp, "The low and high cuts come after the warps", |x| x.post_warp = !x.post_warp),
                oflag("lock", "Phase lock", osc.phase_lock, "Keep the partials in phase, for tonal sounds", |x| x.phase_lock = !x.phase_lock),
                oflag("trans", "Transients", osc.transients, "Keep attacks sharp", |x| x.transients = !x.transients),
            ]),
            pad(),
        ],
        OscMode::Multisample => {
            let mut v = vec![dials([
                dial(syn, id, b + OSC_TIMBRE, "Timbre", c),
                dial(syn, id, b + OSC_RANDOM_START, "Random", c),
                ofield("vtrack", param("Velocity", 0.0, 1.0, 1.0, Unit::Percent), osc.velocity_track, |x, v| x.velocity_track = v),
                oflag("senv", "Own envelope", osc.sample_env.is_some(), "Shape each sample with its own envelope", |x| x.sample_env = if x.sample_env.is_some() { None } else { Some(SampleEnv { delay: 0.0, env: Env::default() }) }),
            ])];
            if let Some(se) = osc.sample_env {
                let ef = |k: &str, name: &'static str, max: f32, v: f32, put: fn(&mut SampleEnv, f32)| {
                    field(id, key(k), param(name, 0.0, max, 0.0, if name == "Sustain" { Unit::Percent } else { Unit::Secs }), v, c, move |x, v| {
                        if let Some(se) = x.oscs[o].sample_env.as_mut() {
                            put(se, v);
                        }
                    })
                };
                v.push(dials([
                    ef("sdelay", "Delay", 5.0, se.delay, |e, v| e.delay = v),
                    ef("satt", "Attack", 10.0, se.env.attack, |e, v| e.env.attack = v),
                    ef("shold", "Hold", 10.0, se.env.hold, |e, v| e.env.hold = v),
                    ef("sdec", "Decay", 20.0, se.env.decay, |e, v| e.env.decay = v),
                    ef("ssus", "Sustain", 1.0, se.env.sustain, |e, v| e.env.sustain = v),
                    ef("srel", "Release", 20.0, se.env.release, |e, v| e.env.release = v),
                ]));
            }
            v.push(dials([oflag("exit", "Exit loop", osc.exit_loop, "Play on past a region's loop once the note is let go", |x| x.exit_loop = !x.exit_loop)]));
            v
        }
    }
}

fn sub_card(syn: &Synthesiser, id: Inst) -> El {
    let c = CYAN();
    let sub = syn.sub;
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Sub", Gesture::Step, |x| x.sub.on = !x.sub.on));
    let shape = picker("syn-sub-shape", &SubShape::ALL, SubShape::name, sub.shape, Some(c), move |s: &mut State, v| s.change_synth(id, "Sub shape", Gesture::Step, |x| x.sub.shape = v));
    let octave = number("syn-sub-oct".into(), "Octave", sub.octave as i32, [-4, 4, -1], c, move |s, v, g| s.change_synth(id, "Sub octave", g, |x| x.sub.octave = v as i8));
    card(
        "syn-sub".into(),
        head("Sub", Some((sub.on, c, power)), [shape]),
        [
            dials([octave, dial(syn, id, SUB_START + SUB_COARSE, "Coarse", c), dial(syn, id, SUB_START + SUB_LEVEL, "Level", c), dial(syn, id, SUB_START + SUB_PAN, "Pan", c), dial(syn, id, SUB_START + SUB_PHASE, "Phase", c)]),
            dials([flag(id, "syn-sub-cont".into(), "Carry on", sub.contiguous, c, "Keep the cycle running between notes instead of starting at the phase", |x| x.sub.contiguous = !x.sub.contiguous)]),
            out_row(syn, id, "syn-sub-route", sub.out, sub.env, [SUB_START + SUB_BALANCE, SUB_START + SUB_BUS1], c, |x, v| x.sub.out = v, |x| x.sub.env = !x.sub.env),
        ],
    )
}

fn pick_noise(s: &mut State, tx: &mut Tx, id: Inst) {
    let options = s.audio_file_options("Audio for the noise");
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            s.media.request(&path);
            s.change_synth(id, "Noise audio", Gesture::Step, |x| x.noise_audio = Some(path));
        }
    });
}

fn noise_card(syn: &Synthesiser, id: Inst) -> El {
    let c = TEAL();
    let nz = syn.noise;
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Noise", Gesture::Step, |x| x.noise.on = !x.noise.on));
    let nflag = |k: &str, label: &'static str, on: bool, help: &'static str, flip: fn(&mut Noise)| flag(id, format!("syn-noise-{k}"), label, on, c, help, move |x| flip(&mut x.noise));
    let source = match &syn.noise_audio {
        Some(p) => row()
            .gap(6.0)
            .center_y()
            .child(text(p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
            .child(text_button("syn-noise-load", "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_noise(s, tx, id)))
            .child(text_button("syn-noise-unload", "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Noise audio", Gesture::Step, |x| x.noise_audio = None))),
        None => row()
            .gap(6.0)
            .center_y()
            .child(picker("syn-noise-colour", &NoiseColour::ALL, NoiseColour::name, nz.colour, Some(c), move |s: &mut State, v| s.change_synth(id, "Noise", Gesture::Step, |x| x.noise.colour = v)))
            .child(fx_kit::action("syn-noise-load", "Load audio…", "Play a file as the noise", 110.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_noise(s, tx, id))),
    };
    let b = NOISE_START;
    card(
        "syn-noise".into(),
        head("Noise", Some((nz.on, c, power)), []),
        [
            source,
            dials([dial(syn, id, b + NOISE_LEVEL, "Level", c), dial(syn, id, b + NOISE_PAN, "Pan", c), dial(syn, id, b + NOISE_STEREO, "Stereo", c), dial(syn, id, b + NOISE_FILTER, "Filter", c)]),
            dials([dial(syn, id, b + NOISE_PITCH, "Pitch", c), dial(syn, id, b + NOISE_FINE, "Fine", c), dial(syn, id, b + NOISE_BEGIN, "Start", c), dial(syn, id, b + NOISE_RANDOM, "Random", c)]),
            dials([nflag("once", "One shot", nz.one_shot, "Play the file once instead of looping", |x| x.one_shot = !x.one_shot), nflag("key", "Key track", nz.keytrack, "The file's pitch follows the note", |x| x.keytrack = !x.keytrack)]),
            out_row(syn, id, "syn-noise-route", nz.out, nz.env, [b + NOISE_BALANCE, b + NOISE_BUS1], c, |x, v| x.noise.out = v, |x| x.noise.env = !x.noise.env),
        ],
    )
}

fn response_shape(f: &Filter, c: Color) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let freqs: Vec<f32> = (0..=120).map(|i| fx_kit::x_freq(i as f32 / 120.0 * w, w)).collect();
    let gains = daw_dsp::synth::filter_response(f, &freqs);
    let y = |g: f32| (h * 0.55 - 20.0 * g.max(1e-6).log10() / 24.0 * h * 0.5).clamp(2.0, h - 2.0);
    let mut sh = Shape::new().rect([0.0, h * 0.55, w, 1.0], fg(0.06));
    for f in [100.0, 1000.0, 10_000.0] {
        sh = sh.rect([fx_kit::freq_x(f, w), 0.0, 1.0, h], fg(0.05));
    }
    let line: Vec<[f32; 2]> = freqs.iter().zip(&gains).map(|(fr, g)| [fx_kit::freq_x(*fr, w), y(*g)]).collect();
    let sh = fx_kit::under(sh, &line, h, c.alpha(if f.on { 0.12 } else { 0.03 }));
    let x = fx_kit::freq_x(f.cutoff, w);
    circle(sh.stroke(line, 2.0, if f.on { c } else { fg(0.3) }), [x, y(daw_dsp::synth::filter_response(f, &[f.cutoff])[0])], 4.0, if f.on { TEXT() } else { fg(0.3) })
}

/// The filter types, a submenu for each family.
fn kind_menu(current: FilterKind) -> PopupMenu {
    FilterGroup::ALL.iter().fold(PopupMenu::new(), |m, &g| {
        let sub = FilterKind::ALL.iter().enumerate().filter(|(_, k)| k.group() == g).fold(PopupMenu::new(), |m, (i, k)| m.item(PopupItem::new(format!("{i}"), k.name()).checked(*k == current)));
        m.submenu(g.name(), sub)
    })
}

fn filter_card(syn: &Synthesiser, id: Inst, k: usize) -> El {
    let f = syn.filters[k];
    let c = if k == 0 { VIOLET() } else { AMBER() };
    let b = FILTER_START + k * FILTER_PARAMS;
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Filter", Gesture::Step, |x| x.filters[k].on = !x.filters[k].on));
    let kind_key = format!("syn-fkind-{k}");
    let current = f.kind;
    let kind = on_menu(text_button(&kind_key, &format!("{} ▾", f.kind.name()), Some(c)), kind_key, move |_| kind_menu(current), move |s: &mut State, p| {
        if let Some(v) = p.parse::<usize>().ok().and_then(|i| FilterKind::ALL.get(i).copied()) {
            s.change_synth(id, "Filter type", Gesture::Step, |x| x.filters[k].kind = v);
        }
    });
    let show = well(response_shape(&f, c)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let g = gesture(d);
        let fc = fx_kit::x_freq(d.x.clamp(0.0, SHOW_W), SHOW_W);
        let res = (1.0 - d.y / SHOW_H).clamp(0.0, 1.0);
        s.change_synth(id, "Cutoff", g, |x| {
            x.set(b + FILTER_CUTOFF, fc);
            x.set(b + FILTER_RESONANCE, res);
        });
    });
    let clean = flag(id, format!("syn-fclean-{k}"), "Clean", f.clean, c, "Run quieter inside so loud input stays clean", move |x| x.filters[k].clean = !x.filters[k].clean);
    let var = f.kind.var().map(|name| dial(syn, id, b + FILTER_VAR, name, c));
    let out = picker(&format!("syn-fout-{k}"), &FilterOut::ALL, FilterOut::name, syn.effects.filter_outs[k], None, move |s: &mut State, v| s.change_synth(id, "Filter output", Gesture::Step, |x| x.effects.filter_outs[k] = v));
    let env = (matches!(syn.effects.filter_out(k), FilterOut::Main | FilterOut::Direct)).then(|| flag(id, format!("syn-fenv-{k}"), "Envelope", syn.effects.filter_env[k], c, "The first envelope shapes its level", move |x| x.effects.filter_env[k] = !x.effects.filter_env[k]));
    card(
        format!("syn-filter-{k}"),
        head(FILTER_NAMES[k], Some((f.on, c, power)), [kind]),
        [
            show,
            dials([dial(syn, id, b + FILTER_CUTOFF, "Cutoff", c), dial(syn, id, b + FILTER_RESONANCE, "Resonance", c), dial(syn, id, b + FILTER_DRIVE, "Drive", c), dial(syn, id, b + FILTER_MIX, "Mix", c), dial(syn, id, b + FILTER_PAN, "Pan", c)]),
            dials([dial(syn, id, b + FILTER_KEY, "Key track", c)].into_iter().chain(var).chain([dial(syn, id, b + FILTER_LEVEL, "Level", c), clean])),
            dials([out].into_iter().chain(env).chain([dial(syn, id, b + FILTER_BUS1, "Bus 1", c), dial(syn, id, b + FILTER_BUS2, "Bus 2", c)])),
        ],
    )
}

/// A handle for a source: press to show it, drag onto a dial to link it.
fn handle(s: &State, src: ModSource, w: f32) -> El {
    let c = source_color(src);
    let on = s.synth_source == src;
    let label = src.label();
    chip(&format!("syn-src-{label}"), &label, on, c, "Drag onto a dial to modulate it", w).on_press(move |s: &mut State| s.synth_source = src).drag_payload(SourceDrag(src)).drag_preview_label(label.clone())
}

fn env_shape(e: &Env, c: Color) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let hold_s = 0.25 * (e.attack + e.hold + e.decay + e.release).max(0.2);
    let total = e.attack + e.hold + e.decay + hold_s + e.release;
    let x = |t: f32| t / total.max(1e-3) * w;
    let y = |v: f32| h - 6.0 - v * (h - 12.0);
    let bend = |t: f32, k: f32| {
        let k = k * 6.0;
        if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
    };
    let mut pts = vec![[0.0, y(0.0)]];
    let mut seg = |from: f32, len: f32, a: f32, b: f32, k: f32| {
        for i in 1..=24 {
            let t = i as f32 / 24.0;
            pts.push([x(from + len * t), y(a + (b - a) * bend(t, k))]);
        }
    };
    let mut at = 0.0;
    seg(at, e.attack, 0.0, 1.0, e.attack_curve);
    at += e.attack;
    seg(at, e.hold, 1.0, 1.0, 0.0);
    at += e.hold;
    seg(at, e.decay, 1.0, e.sustain, e.decay_curve);
    at += e.decay;
    seg(at, hold_s, e.sustain, e.sustain, 0.0);
    at += hold_s;
    seg(at, e.release, e.sustain, 0.0, e.release_curve);
    fx_kit::under(Shape::new(), &pts, h, c.alpha(0.12)).stroke(pts, 2.0, c)
}

fn env_panel(syn: &Synthesiser, id: Inst, i: usize) -> Vec<El> {
    let e = syn.envs[i];
    let c = AMBER();
    let b = ENV_START + i * ENV_PARAMS;
    let curve = |key: &str, label: &'static str, v: f32, f: fn(&mut Env, f32)| {
        let p = Param { name: label, min: -1.0, max: 1.0, default: 0.0, unit: Unit::Plain, log: false };
        plain_dial(format!("syn-{key}-{i}"), p, v, c, move |s: &mut State, v, g| s.change_synth(id, label, g, |x| f(&mut x.envs[i], v)))
    };
    let note = if i == 0 { "Shapes every note's level" } else { "Drag onto a dial to use it" };
    vec![
        col().gap(6.0).child(well(env_shape(&e, c))).child(text(note).font(TINY).color(FAINT())),
        col()
            .gap(0.0)
            .child(row().gap(0.0).child(dial(syn, id, b, "Attack", c)).child(dial(syn, id, b + 1, "Hold", c)).child(dial(syn, id, b + 2, "Decay", c)).child(dial(syn, id, b + 3, "Sustain", c)).child(dial(syn, id, b + 4, "Release", c)))
            .child(
                row()
                    .gap(0.0)
                    .child(curve("ac", "Attack curve", e.attack_curve, |e, v| e.attack_curve = v))
                    .child(curve("dc", "Decay curve", e.decay_curve, |e, v| e.decay_curve = v))
                    .child(curve("rc", "Release curve", e.release_curve, |e, v| e.release_curve = v))
                    .child(
                        col()
                            .gap(4.0)
                            .child(flag(id, format!("syn-env-bpm-{i}"), "Beats", e.bpm, c, "Times count beats at the tempo", move |x| x.envs[i].bpm = !x.envs[i].bpm))
                            .child(flag(id, format!("syn-env-inv-{i}"), "Legato inverted", e.legato_inverted, c, "Starts again where legato wouldn't, and holds where it would", move |x| {
                                x.envs[i].legato_inverted = !x.envs[i].legato_inverted
                            })),
                    ),
            ),
    ]
}

fn lfo_panel(s: &State, syn: &Synthesiser, id: Inst, i: usize) -> Vec<El> {
    let Some(l) = syn.lfos.get(i).cloned() else { return Vec::new() };
    let c = VIOLET();
    let b = LFO_START + i * LFO_PARAMS;
    let n = l.lfo.steps.len();
    let chosen = s.synth_step.filter(|&k| k < n);
    let steps = canvas(lfo_shape(&l.lfo, SHOW_W, SHOW_H, chosen, 0.0, c).view_box(SHOW_W, SHOW_H)).size(SHOW_W, SHOW_H).radius(8.0).fill(WELL().alpha(0.9)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let k = ((d.x / SHOW_W) * n as f32).clamp(0.0, n as f32 - 1.0) as usize;
        let v = (1.0 - 2.0 * (d.y - 6.0) / (SHOW_H - 12.0)).clamp(-1.0, 1.0);
        let g = gesture(d);
        if d.phase == Phase::Down {
            s.synth_step = Some(k);
        }
        let k = s.synth_step.unwrap_or(k);
        s.change_synth(id, "LFO step", g, |x| {
            if let Some(step) = x.lfos.get_mut(i).and_then(|l| l.lfo.steps.get_mut(k)) {
                step.value = v;
            }
        });
    });
    let more = text_button(&format!("syn-step-add-{i}"), "+", None).on_press(move |s: &mut State| {
        s.change_synth(id, "Add step", Gesture::Step, |x| {
            if let Some(l) = x.lfos.get_mut(i)
                && l.lfo.steps.len() < STEPS
            {
                let last = *l.lfo.steps.last().unwrap_or(&daw_core::modulation::Step { value: 0.0, curve: daw_core::modulation::StepCurve::Linear, glide: 1.0, random: false });
                l.lfo.steps.push(last);
            }
        })
    });
    let fewer = text_button(&format!("syn-step-remove-{i}"), "−", None).on_press(move |s: &mut State| {
        let at = s.synth_step;
        s.change_synth(id, "Remove step", Gesture::Step, |x| {
            if let Some(l) = x.lfos.get_mut(i)
                && l.lfo.steps.len() > 1
            {
                let k = at.filter(|&k| k < l.lfo.steps.len()).unwrap_or(l.lfo.steps.len() - 1);
                l.lfo.steps.remove(k);
            }
        });
        s.synth_step = None;
    });
    let sync = sync_picker(format!("syn-sync-{i}"), l.lfo.sync, move |s: &mut State, sync| s.change_synth(id, "LFO sync", Gesture::Step, |x| x.lfos[i].lfo.sync = sync));
    let mode = picker(&format!("syn-lfo-mode-{i}"), &LfoMode::ALL, LfoMode::name, l.mode, Some(c), move |s: &mut State, v| s.change_synth(id, "LFO mode", Gesture::Step, |x| x.lfos[i].mode = v));
    let kind = picker(&format!("syn-lfo-kind-{i}"), &LfoKind::ALL, LfoKind::name, l.kind, None, move |s: &mut State, v| s.change_synth(id, "LFO shape", Gesture::Step, |x| x.lfos[i].kind = v));
    let direction = picker(&format!("syn-lfo-dir-{i}"), &LfoDirection::ALL, LfoDirection::name, l.direction, None, move |s: &mut State, v| s.change_synth(id, "LFO direction", Gesture::Step, |x| x.lfos[i].direction = v));
    let mut knobs = row().gap(0.0).center_y();
    if l.lfo.sync.is_none() {
        knobs = knobs.child(dial(syn, id, b, "Rate", c));
    }
    knobs = knobs.child(dial(syn, id, b + 1, "Rise", c)).child(dial(syn, id, b + 2, "Delay", c)).child(dial(syn, id, b + 3, "Smooth", c));
    if l.mode == LfoMode::Envelope {
        let back = Param { name: "Loop from", min: 0.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false };
        knobs = knobs.child(flag(id, format!("syn-lfo-loop-{i}"), "Loop", l.loopback.is_some(), c, "Go back while the note's held", move |x| x.lfos[i].loopback = x.lfos[i].loopback.xor(Some(0.0))));
        if let Some(at) = l.loopback {
            knobs = knobs.child(field(id, format!("syn-lfo-back-{i}"), back, at, c, move |x, v| x.lfos[i].loopback = Some(v)));
        }
    }
    let flags = row()
        .gap(6.0)
        .child(flag(id, format!("syn-lfo-mono-{i}"), "Mono", l.mono, c, "One LFO shared by every note", move |x| x.lfos[i].mono = !x.lfos[i].mono))
        .child(flag(id, format!("syn-lfo-host-{i}"), "Song", l.host, c, "Follow the song's position while synced", move |x| x.lfos[i].host = !x.lfos[i].host))
        .child(flag(id, format!("syn-lfo-swing-{i}"), "Swing", l.swing, c, "Swing with the keyboard's swing", move |x| x.lfos[i].swing = !x.lfos[i].swing));
    let shape = match l.kind {
        LfoKind::Steps => row().gap(6.0).child(steps).child(col().gap(6.0).child(more).child(fewer)),
        LfoKind::Curve => row().child(curve_pad(id, format!("syn-lfo-curve-{i}"), &l.curve, [SHOW_W, SHOW_H], [-1.0, 1.0], c, "LFO curve", i, |x, i| &mut x.lfos[i].curve)),
        _ => row().w(SHOW_W).h(SHOW_H).center().radius(8.0).fill(WELL().alpha(0.9)).child(text(l.kind.name()).font(SMALL).color(FAINT())),
    };
    vec![shape, col().gap(6.0).child(row().gap(6.0).child(mode).child(kind).child(direction)).child(flags).child(row().gap(6.0).center_y().child(sync).child(knobs))]
}

fn macro_panel(s: &State, syn: &Synthesiser, id: Inst) -> Vec<El> {
    let c = TEAL();
    let knobs = (0..MACROS).map(|m| {
        let src = ModSource::Macro(m as u8);
        col().gap(4.0).center().child(dial(syn, id, MACRO_START + m, ["Macro 1", "Macro 2", "Macro 3", "Macro 4", "Macro 5", "Macro 6", "Macro 7", "Macro 8"][m], c)).child(handle(s, src, 58.0))
    });
    vec![row().gap(2.0).children(knobs)]
}

fn modulation(s: &State, syn: &Synthesiser, id: Inst) -> El {
    let envs = (0..ENVS).map(|i| handle(s, ModSource::Env(i as u8), 52.0));
    let lfos = (0..LFOS).map(|i| handle(s, ModSource::Lfo(i as u8), 52.0));
    let more = [ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Timbre, ModSource::Random].map(|src| handle(s, src, 82.0));
    let sounds = (0..OSCS as u8).map(ModSource::Osc).chain((0..FILTERS as u8).map(ModSource::Filter)).chain([ModSource::Sub, ModSource::Noise]).map(|src| handle(s, src, 70.0)).collect::<Vec<_>>();
    let voice = [
        ModSource::Random2,
        ModSource::RandomSteps,
        ModSource::Alternate(0),
        ModSource::Alternate(1),
        ModSource::ReleaseVelocity,
        ModSource::VoiceIndex,
        ModSource::ActiveVoices,
        ModSource::VoiceMod(0),
        ModSource::VoiceMod(1),
        ModSource::MpeX,
        ModSource::MpeY,
        ModSource::MpeZ,
        ModSource::PolyPressure,
        ModSource::Fixed,
    ]
    .map(|src| handle(s, src, 96.0));
    let macros = chip("syn-macros", "Macros", matches!(s.synth_source, ModSource::Macro(_)), TEAL(), "Show the macros", 64.0).on_press(|s: &mut State| s.synth_source = ModSource::Macro(0));
    let panel = match s.synth_source {
        ModSource::Env(i) => env_panel(syn, id, i as usize),
        ModSource::Lfo(i) => lfo_panel(s, syn, id, i as usize),
        ModSource::Macro(_) => macro_panel(s, syn, id),
        ModSource::Velocity => vec![curve_pad(id, "syn-vel-curve".into(), &syn.velocity_curve, [SHOW_W, SHOW_H], [0.0, 1.0], ORANGE(), "Velocity curve", 0, |x, _| &mut x.velocity_curve), text("What each velocity gives, softest on the left.").font(SMALL).color(FAINT())],
        ModSource::Note => vec![curve_pad(id, "syn-note-curve".into(), &syn.note_curve, [SHOW_W, SHOW_H], [0.0, 1.0], ORANGE(), "Note curve", 0, |x, _| &mut x.note_curve), text("What each key gives, lowest on the left.").font(SMALL).color(FAINT())],
        ModSource::VoiceMod(m) => voice_mod_panel(syn, id, m as usize),
        other if other.audio() => vec![text(format!("{} moves oscillators' pitch and filters' cutoff sample by sample, for FM and audio rate sweeps. On anything else it follows its level.", other.label())).font(SMALL).color(FAINT()).wrap()],
        other => vec![text(format!("{} comes from the keyboard. Drag its handle onto a dial to use it.", other.label())).font(SMALL).color(FAINT()).wrap()],
    };
    col()
        .key("syn-mod")
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .fill(fg(0.025))
        .border(1.0, fg(0.06))
        .child(row().gap(4.0).flex_wrap().children(envs).children(lfos).child(macros))
        .child(row().gap(4.0).flex_wrap().children(more).children(sounds))
        .child(row().gap(4.0).flex_wrap().children(voice))
        .child(row().gap(12.0).flex_wrap().children(panel))
}

fn voice_mod_panel(syn: &Synthesiser, id: Inst, m: usize) -> Vec<El> {
    let c = CYAN();
    let steps = &syn.voice_control.steps[m];
    let count = number(format!("syn-vmod-n-{m}"), "Steps", steps.len() as i32, [1, 16, 2], c, move |s, n, g| s.change_synth(id, "Voice mod steps", g, |x| x.voice_control.steps[m].resize(n as usize, 0.0)));
    vec![
        bars(format!("syn-vmod-{m}"), steps, [SHOW_W, SHOW_H], c, "Voice mod", id, move |x, k, v| {
            if let Some(step) = x.voice_control.steps[m].get_mut(k) {
                *step = v;
            }
        }),
        col().gap(6.0).child(count).child(text("Each new note takes the next step.").font(SMALL).color(FAINT())),
    ]
}

fn source_menu(none: bool) -> PopupMenu {
    let base = if none { PopupMenu::new().item(PopupItem::new("none", "None")) } else { PopupMenu::new() };
    ModSource::all().iter().enumerate().fold(base, |m, (k, src)| m.item(PopupItem::new(format!("{k}"), src.label())))
}

fn target_menu(syn: &Synthesiser, current: u16) -> PopupMenu {
    let mut menu = Synthesiser::params().iter().enumerate().fold(PopupMenu::new(), |m, (k, p)| m.item(PopupItem::new(format!("{k}"), p.name).checked(k == current as usize)));
    for (k, rack) in syn.effects.racks.iter().enumerate() {
        for (i, r) in rack.iter().enumerate() {
            let sub = shown_params(&r.fx).into_iter().fold(PopupMenu::new(), |m, p| {
                let t = rack_target(k, i, p);
                m.item(PopupItem::new(format!("{t}"), r.fx.params()[p].name).checked(t == current))
            });
            menu = menu.submenu(format!("{} · {}", Bus::ALL[k].name(), r.fx.kind()), sub);
        }
    }
    menu
}

fn matrix(syn: &Synthesiser, id: Inst) -> El {
    let rows = syn.matrix.iter().enumerate().map(|(k, r)| {
        let r = *r;
        let c = source_color(r.source);
        let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Route)>| {
            s.change_synth(id, label, g, |x| {
                if let Some(r) = x.matrix.get_mut(k) {
                    f(r);
                }
            })
        };
        let on = chip(&format!("syn-route-on-{k}"), if r.on { "On" } else { "Off" }, r.on, c, "Turn this link on or off", 40.0).on_press(move |s: &mut State| set(s, "Link", Gesture::Step, Box::new(|r| r.on = !r.on)));
        let src_key = format!("syn-route-src-{k}");
        let source = on_menu(text_button(&src_key, &format!("{} ▾", r.source.label()), Some(c)), src_key, |_| source_menu(false), move |s: &mut State, p| {
            if let Some(src) = p.parse::<usize>().ok().and_then(|i| ModSource::all().get(i).copied()) {
                set(s, "Source", Gesture::Step, Box::new(move |r| r.source = src));
            }
        });
        let target_key = format!("syn-route-target-{k}");
        let name = syn.target_name(r.target);
        let current = r.target;
        let menu = move |s: &State| s.synthesiser(id).map_or_else(PopupMenu::new, |syn| target_menu(syn, current));
        let target = on_menu(text_button(&target_key, &format!("{name} ▾"), None), target_key, menu, move |s: &mut State, p| {
            if let Ok(t) = p.parse::<u16>() {
                set(s, "Target", Gesture::Step, Box::new(move |r| r.target = t));
            }
        });
        let amount = plain_dial(format!("syn-route-amt-{k}"), Param { name: "Amount", min: -1.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false }, r.amount, c, move |s: &mut State, v, g| set(s, "Amount", g, Box::new(move |r| r.amount = v)));
        let curve = plain_dial(format!("syn-route-curve-{k}"), Param { name: "Curve", min: -1.0, max: 1.0, default: 0.0, unit: Unit::Plain, log: false }, r.curve, c, move |s: &mut State, v, g| set(s, "Curve", g, Box::new(move |r| r.curve = v)));
        let aux_key = format!("syn-route-aux-{k}");
        let aux = on_menu(text_button(&aux_key, &format!("× {} ▾", r.aux.map_or("None".into(), |a| a.label())), None), aux_key, |_| source_menu(true), move |s: &mut State, p| {
            let aux = p.parse::<usize>().ok().and_then(|i| ModSource::all().get(i).copied());
            set(s, "Scaled by", Gesture::Step, Box::new(move |r| r.aux = aux));
        });
        let bipolar = chip(&format!("syn-route-bi-{k}"), "±", r.bipolar, c, "Swing the source either side of zero", 28.0).on_press(move |s: &mut State| set(s, "Bipolar", Gesture::Step, Box::new(|r| r.bipolar = !r.bipolar)));
        let plain = |name: &'static str, min: f32, max: f32, default: f32, unit: Unit| Param { name, min, max, default, unit, log: false };
        let aux_extra = r.aux.map(|_| {
            let invert = chip(&format!("syn-route-ainv-{k}"), "1−", r.aux_invert, c, "Count the second source down from 1", 32.0).on_press(move |s: &mut State| set(s, "Invert", Gesture::Step, Box::new(|r| r.aux_invert = !r.aux_invert)));
            let curve = plain_dial(format!("syn-route-acurve-{k}"), plain("Aux curve", -1.0, 1.0, 0.0, Unit::Plain), r.aux_curve, c, move |s: &mut State, v, g| set(s, "Aux curve", g, Box::new(move |r| r.aux_curve = v)));
            row().gap(0.0).center_y().child(invert).child(curve)
        });
        let scale = plain_dial(format!("syn-route-scale-{k}"), plain("Scale", 0.0, 1.0, 1.0, Unit::Percent), r.scale, c, move |s: &mut State, v, g| set(s, "Scale", g, Box::new(move |r| r.scale = v)));
        let rise = plain_dial(format!("syn-route-rise-{k}"), plain("Rise", 0.0, 4.0, 0.0, Unit::Secs), r.slew[0], c, move |s: &mut State, v, g| set(s, "Slew", g, Box::new(move |r| r.slew[0] = v)));
        let fall = plain_dial(format!("syn-route-fall-{k}"), plain("Fall", 0.0, 4.0, 0.0, Unit::Secs), r.slew[1], c, move |s: &mut State, v, g| set(s, "Slew", g, Box::new(move |r| r.slew[1] = v)));
        let drawn = chip(&format!("syn-route-drawn-{k}"), "Drawn", r.shape.is_some(), c, "Send the source through a drawn curve", 56.0).on_press(move |s: &mut State| {
            set(s, "Drawn curve", Gesture::Step, Box::new(|r| r.shape = if r.shape.is_some() { None } else { Some(std::array::from_fn(|i| i as f32 / 8.0)) }))
        });
        let shape = r.shape.map(|sh| {
            bars(format!("syn-route-shape-{k}"), &sh, [90.0, 40.0], c, "Drawn curve", id, move |x, i, v| {
                if let Some(sh) = x.matrix.get_mut(k).and_then(|r| r.shape.as_mut()) {
                    sh[i] = v;
                }
            })
        });
        let remove = text_button(&format!("syn-route-del-{k}"), "✕", None).on_press(move |s: &mut State| {
            s.change_synth(id, "Remove link", Gesture::Step, |x| {
                if k < x.matrix.len() {
                    x.matrix.remove(k);
                }
            })
        });
        row()
            .gap(8.0)
            .px(8.0)
            .py(4.0)
            .center_y()
            .flex_wrap()
            .radius(8.0)
            .fill(fg(0.025))
            .child(on)
            .child(row().w(130.0).child(source))
            .child(text("→").color(FAINT()))
            .child(row().w(190.0).child(target))
            .child(amount)
            .child(curve)
            .child(bipolar)
            .child(aux)
            .children(aux_extra)
            .child(scale)
            .child(rise)
            .child(fall)
            .child(drawn)
            .children(shape)
            .child(el().grow(1.0))
            .child(remove)
    });
    let add = (syn.matrix.len() < ROUTES).then(|| {
        text_button("syn-route-add", "+ Link", Some(TEAL())).on_press(move |s: &mut State| {
            s.change_synth(id, "Add link", Gesture::Step, |x| {
                x.matrix.push(Route::new(ModSource::Velocity, (OSC_START + 1) as u16, 0.0));
            })
        })
    });
    let empty = syn.matrix.is_empty().then(|| text("Nothing moves the sound yet. Drag a source's handle onto a dial, or add a link here.").font(SMALL).color(FAINT()));
    col().key("syn-matrix").gap(6.0).children(empty).children(rows).children(add)
}

fn voicing(s: &State, syn: &Synthesiser, id: Inst) -> El {
    let v = syn.voicing;
    let c = CYAN();
    let flag = |key: &str, label: &str, on: bool, help: &str, f: fn(&mut Voicing)| toggle(key, label, on, c, help, move |s: &mut State| s.change_synth(id, "Voicing", Gesture::Step, |x| f(&mut x.voicing)));
    let polyphony = number("syn-poly".into(), "Voices", v.polyphony as i32, [1, VOICES as i32, 16], c, move |s, n, g| s.change_synth(id, "Polyphony", g, |x| x.voicing.polyphony = n as u8));
    let velocity = plain_dial("syn-velocity".into(), Param { name: "Velocity", min: 0.0, max: 1.0, default: 0.7, unit: Unit::Percent, log: false }, v.velocity, c, move |s: &mut State, n, g| s.change_synth(id, "Velocity", g, |x| x.voicing.velocity = n));
    let bend = plain_dial("syn-bend".into(), Param { name: "Bend range", min: 0.0, max: 48.0, default: 2.0, unit: Unit::Plain, log: false }, v.bend_range, c, move |s: &mut State, n, g| s.change_synth(id, "Bend range", g, |x| x.voicing.bend_range = n.round()));
    let flags = col()
        .gap(6.0)
        .child(flag("syn-mono", "Mono", v.mono, "Play one note at a time", |v| v.mono = !v.mono))
        .child(flag("syn-legato", "Legato", v.legato, "In mono, a note played over another glides without starting again", |v| v.legato = !v.legato))
        .child(flag("syn-always", "Always glide", v.always_glide, "Glide every note, not only overlapping ones", |v| v.always_glide = !v.always_glide))
        .child(flag("syn-scaled", "Scaled glide", v.scaled_glide, "The glide time is for an octave; shorter leaps take less", |v| v.scaled_glide = !v.scaled_glide))
        .child(flag("syn-one-per-note", "One per key", v.one_per_note, "A key played again takes over its voice", |v| v.one_per_note = !v.one_per_note));
    let steal = picker("syn-steal", &Steal::ALL, Steal::name, v.steal, None, move |s: &mut State, v| s.change_synth(id, "Voice stealing", Gesture::Step, |x| x.voicing.steal = v));
    let glide_curve = plain_dial("syn-glide-curve".into(), Param { name: "Glide curve", min: -1.0, max: 1.0, default: 0.0, unit: Unit::Plain, log: false }, v.glide_curve, c, move |s: &mut State, n, g| s.change_synth(id, "Glide curve", g, |x| x.voicing.glide_curve = n));
    let quality = picker("syn-quality", &Quality::ALL, Quality::name, syn.quality, None, move |s: &mut State, v| s.change_synth(id, "Quality", Gesture::Step, |x| x.quality = v));
    let top = row()
        .key("syn-voicing")
        .gap(12.0)
        .items_start()
        .flex_wrap()
        .child(flags)
        .child(col().gap(6.0).child(polyphony).child(steal).child(quality))
        .child(dial(syn, id, GLIDE, "Glide", c))
        .child(glide_curve)
        .child(velocity)
        .child(bend)
        .child(dial(syn, id, GAIN, "Gain", c));
    col()
        .gap(10.0)
        .child(top)
        .child(row().gap(10.0).flex_wrap().items_start().child(arp_card(s, syn, id)).child(keyboard_card(syn, id)).child(tuning_card(syn, id)).child(voice_control_card(syn, id)).child(ranges_card(syn, id)))
        .child(clips_card(s, syn, id))
}

/// The lowest and highest pitch a clip's grid shows, from the root.
const CLIP_RANGE: [i8; 2] = [-12, 12];
const CLIP_ROW: f32 = 11.0;

fn note_name(pitch: i32) -> String {
    format!("{}{}", Keyboard::ROOTS[pitch.rem_euclid(12) as usize], pitch.div_euclid(12) - 1)
}

/// The pitches a clip's grid shows, top to bottom.
fn clip_rows(clip: &Clip, fold: bool) -> Vec<i8> {
    if !fold {
        return (CLIP_RANGE[0]..=CLIP_RANGE[1]).rev().collect();
    }
    let mut rows: Vec<i8> = clip.notes.iter().map(|n| n.pitch).chain([0]).collect();
    rows.sort_unstable_by(|a, b| b.cmp(a));
    rows.dedup();
    rows
}

fn clip_shape(clip: &Clip, rows: &[i8], w: f32, ppt: f32, chosen: &[usize], pending: &[ClipNote], color: Color) -> Shape {
    let h = rows.len() as f32 * CLIP_ROW;
    let y = |p: i8| rows.iter().position(|&r| r == p).map(|i| i as f32 * CLIP_ROW);
    let mut sh = Shape::new();
    for &p in rows {
        if let Some(y) = y(p).filter(|_| [1, 3, 6, 8, 10].contains(&p.rem_euclid(12))) {
            sh = sh.rect([0.0, y, w, CLIP_ROW], fg(0.025));
        }
    }
    if let Some(y) = y(0) {
        sh = sh.rect([0.0, y, w, CLIP_ROW], color.alpha(0.08));
    }
    let grid = clip.grid.max(1);
    for t in (0..=clip.length).step_by(grid as usize) {
        sh = sh.rect([t as f32 * ppt, 0.0, 1.0, h], fg(if t % TICKS == 0 { 0.12 } else { 0.04 }));
    }
    let (start, end) = (clip.start.min(clip.length) as f32 * ppt, clip.end.min(clip.length) as f32 * ppt);
    sh = sh.rect([0.0, 0.0, start, h], BG().alpha(0.45)).rect([end, 0.0, (w - end).max(0.0), h], BG().alpha(0.45));
    sh = sh.rect([clip.offset as f32 * ppt, 0.0, 2.0, h], color.alpha(0.8));
    for (i, n) in clip.notes.iter().enumerate() {
        let Some(ny) = y(n.pitch) else { continue };
        let x = n.at as f32 * ppt;
        let len = (n.length.max(1) as f32 * ppt).min(w - x);
        let a = if n.muted { 0.15 } else { 0.35 + 0.65 * n.velocity as f32 / 127.0 };
        let c = if chosen.contains(&i) { TEXT() } else { color };
        sh = sh.rect([x + 1.0, ny + 1.0, (len - 2.0).max(2.0), CLIP_ROW - 2.0], c.alpha(a));
    }
    for n in pending {
        let Some(ny) = y(n.pitch) else { continue };
        let x = (n.at as f32 * ppt).min(w - 2.0);
        let len = (n.length.max(1) as f32 * ppt).min(w - x);
        sh = sh.rect([x + 1.0, ny + 1.0, (len - 2.0).max(2.0), CLIP_ROW - 2.0], REC().alpha(0.4 + 0.6 * n.velocity as f32 / 127.0));
    }
    sh
}

const GRIDS: [u32; 6] = [TICKS / 8, TICKS / 6, TICKS / 4, TICKS / 3, TICKS / 2, TICKS];
const SPEEDS: [f32; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
const QUANTISE: [f32; 5] = [0.0, 0.25, 1.0, 2.0, 4.0];

fn grid_name(g: u32) -> &'static str {
    Arp::rate_name(g as f32 / TICKS as f32)
}

fn speed_name(v: f32) -> &'static str {
    match v {
        0.25 => "¼ speed",
        0.5 => "½ speed",
        2.0 => "2× speed",
        4.0 => "4× speed",
        _ => "As written",
    }
}

fn quantise_name(v: f32) -> &'static str {
    match v {
        0.0 => "Start at once",
        0.25 => "Next 1/16",
        1.0 => "Next beat",
        2.0 => "Next half bar",
        _ => "Next bar",
    }
}

/// Where a tick falls, as bars, beats and sixteenths.
fn bbs(ticks: u32) -> String {
    format!("{}.{}.{}", ticks / (4 * TICKS) + 1, ticks / TICKS % 4 + 1, ticks % TICKS / (TICKS / 4) + 1)
}

/// Work `op` on the shown clip's chosen notes, keeping the result chosen.
fn clip_op(s: &mut State, id: Inst, k: usize, label: &str, g: Gesture, op: ClipOp) {
    let chosen = s.synth_notes.clone();
    let mut kept = Vec::new();
    s.change_synth(id, label, g, |x| {
        let kb = x.keyboard;
        kept = x.sequencer.clips[k].apply(op, &chosen, &kb);
    });
    s.synth_notes = kept;
}

/// Start or stop clip `k` from here, as its key would.
fn play_clip(s: &mut State, id: Inst, k: usize) {
    let Some(syn) = s.synthesiser(id) else { return };
    let (key, hold) = (syn.sequencer.key_of(k), syn.sequencer.clips[k].hold);
    let on = !s.synth_playing[k];
    s.synth_playing[k] = on;
    if let Some(e) = s.engine.as_ref() {
        if on || !hold {
            e.send_midi(id.track, [0x90, key, 100]);
        }
        if !on || !hold {
            e.send_midi(id.track, [0x80, key, 0]);
        }
    }
}

fn copy_notes(s: &mut State, id: Inst, k: usize) {
    let chosen = s.synth_notes.clone();
    s.synth_board = s.synthesiser(id).map_or_else(Vec::new, |x| {
        let notes = &x.sequencer.clips[k].notes;
        if chosen.is_empty() { notes.clone() } else { chosen.iter().filter_map(|&i| notes.get(i).copied()).collect() }
    });
}

/// How wide a clip's grid is per tick.
fn clip_scale(clip: &Clip) -> f32 {
    let grid = clip.grid.max(1);
    (720.0 / clip.length.div_ceil(grid).max(1) as f32).clamp(8.0, 40.0) / grid as f32
}

fn clip_grid(s: &State, clip: &Clip, root: u8, id: Inst, k: usize, c: Color) -> El {
    let rows = clip_rows(clip, s.synth_fold);
    let grid = clip.grid.max(1);
    let ppt = clip_scale(clip);
    let w = clip.length as f32 * ppt;
    let h = rows.len() as f32 * CLIP_ROW;
    let shape = clip_shape(clip, &rows, w, ppt, &s.synth_notes, s.pending_clip_notes(id, k), c);
    let names = el().w(30.0).h(h).children(rows.iter().enumerate().filter(|(i, p)| s.synth_fold || **p % 12 == 0 || *i == 0).map(|(i, &p)| {
        text(note_name(root as i32 + p as i32)).font(TINY).color(if p == 0 { TEXT_2() } else { FAINT() }).absolute(0.0, (i as f32 * CLIP_ROW - 1.0).min(h - 12.0))
    }));
    let pad = canvas(shape.view_box(w, h))
        .key("syn-seq-grid")
        .size(w, h)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(WELL().alpha(0.9))
        .help("Click to add a note and drag to lengthen it; drag a note to move it, its end to resize it; double click to remove it")
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(clip) = s.synthesiser(id).map(|x| x.sequencer.clips[k].clone()) else { return };
            let row = ((d.y / CLIP_ROW).floor().max(0.0) as usize).min(rows.len().saturating_sub(1));
            let pitch = rows.get(row).copied().unwrap_or(0);
            let tick = (d.x / ppt).max(0.0) as u32;
            let g = gesture(d);
            if d.phase == Phase::Down {
                s.synth_drag = (0, 0);
                match clip.note_at(tick, pitch) {
                    Some(i) if d.clicks >= 2 => {
                        s.synth_notes = vec![i];
                        clip_op(s, id, k, "Remove note", Gesture::Step, ClipOp::Delete);
                        d.data = 0.0;
                    }
                    Some(i) => {
                        let n = clip.notes[i];
                        if !s.synth_notes.contains(&i) {
                            s.synth_notes = vec![i];
                        }
                        d.data = if ((n.at + n.length) as f32 * ppt - d.x) < 6.0 { 2.0 } else { 1.0 };
                    }
                    None => {
                        let at = tick / grid * grid;
                        let mut added = None;
                        s.change_synth(id, "Add note", Gesture::Step, |x| {
                            let c = &mut x.sequencer.clips[k];
                            if at < c.length {
                                c.notes.push(ClipNote { at, length: grid, pitch, velocity: 100, muted: false });
                                c.sort();
                                added = c.note_at(at, pitch);
                            }
                        });
                        s.synth_notes = added.into_iter().collect();
                        d.data = 2.0;
                    }
                }
                return;
            }
            let dt = ((d.dx / ppt) / grid as f32).round() as i32 * grid as i32;
            let dp = -(d.dy / CLIP_ROW).round() as i32;
            let (pt, pp) = s.synth_drag;
            match d.data as i32 {
                1 if (dt, dp) != (pt, pp) => {
                    s.synth_drag = (dt, dp);
                    clip_op(s, id, k, "Move notes", g, ClipOp::Move(dt - pt, (dp - pp) as i8));
                }
                2 if dt != pt => {
                    s.synth_drag = (dt, 0);
                    clip_op(s, id, k, "Resize notes", g, ClipOp::Resize(dt - pt));
                }
                _ => {}
            }
        });
    let vel_h = 36.0;
    let stems = clip.notes.iter().enumerate().fold(Shape::new(), |sh, (i, n)| {
        let x = n.at as f32 * ppt;
        let top = vel_h - 2.0 - n.velocity as f32 / 127.0 * (vel_h - 4.0);
        sh.rect([x + 1.0, top, 3.0, vel_h - 2.0 - top], if s.synth_notes.contains(&i) { TEXT() } else { c }.alpha(0.8))
    });
    let velocity = canvas(stems.view_box(w, vel_h)).key("syn-seq-vel").size(w, vel_h).radius(6.0).fill(WELL().alpha(0.9)).help("Drag to set the chosen notes' velocity").on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let v = ((1.0 - (d.y - 2.0) / (vel_h - 4.0)) * 127.0).round().clamp(1.0, 127.0) as u8;
        if s.synth_notes.is_empty()
            && let Some(clip) = s.synthesiser(id).map(|x| &x.sequencer.clips[k])
        {
            let t = d.x / ppt;
            s.synth_notes = clip.notes.iter().enumerate().min_by(|a, b| (a.1.at as f32 - t).abs().total_cmp(&(b.1.at as f32 - t).abs())).map(|(i, _)| vec![i]).unwrap_or_default();
        }
        if !s.synth_notes.is_empty() {
            clip_op(s, id, k, "Velocity", gesture(d), ClipOp::Velocity(v));
        }
    });
    col().gap(4.0).child(row().gap(4.0).child(names).child(pad)).child(row().gap(4.0).child(el().w(30.0)).child(velocity))
}

fn clips_card(s: &State, syn: &Synthesiser, id: Inst) -> El {
    let q = &syn.sequencer;
    let c = TEAL();
    let k = s.synth_clip.min(CLIPS - 1);
    let clip = &q.clips[k];
    let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Sequencer)>| s.change_synth(id, label, g, |x| f(&mut x.sequencer));
    let edit = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Clip)>| s.change_synth(id, label, g, |x| f(&mut x.sequencer.clips[k]));
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| set(s, "Clips", Gesture::Step, Box::new(|q| q.on = !q.on)));
    let poly = toggle("syn-seq-poly", "Several at once", q.poly, c, "Let several clips play together", move |s: &mut State| set(s, "Clip trigger", Gesture::Step, Box::new(|q| q.poly = !q.poly)));
    let trigger = number("syn-seq-trigger".into(), "Trigger octave", q.trigger as i32, [-1, 8, 1], c, move |s, n, g| set(s, "Trigger octave", g, Box::new(move |q| q.trigger = n as i8)));
    let root = number("syn-seq-root".into(), "Root", q.root as i32, [0, 127, 60], c, move |s, n, g| set(s, "Clip root", g, Box::new(move |q| q.root = n as u8)));
    let chips = row().gap(3.0).flex_wrap().children((0..CLIPS).map(|j| {
        let cl = &q.clips[j];
        let name = if cl.name.is_empty() { note_name(q.key_of(j) as i32) } else { cl.name.clone() };
        let label = format!("{name}{}", if cl.notes.is_empty() { "" } else { " •" });
        chip(&format!("syn-seq-clip-{j}"), &label, j == k, c, "Show this clip; its key starts it", 58.0).on_press(move |s: &mut State| {
            s.synth_clip = j;
            s.synth_notes.clear();
        })
    }));
    let playing = s.synth_playing[k];
    let play = chip("syn-seq-play", if playing { "■ Stop" } else { "▶ Play" }, playing, c, "Start or stop this clip as its key would", 64.0).on_press(move |s: &mut State| play_clip(s, id, k));
    let name: El = if s.synth_naming == Some(k) {
        let field = crate::kit::field::inline("syn-seq-name", &s.synth_name, |s: &mut State| &mut s.synth_name);
        crate::kit::field::rename(
            field,
            move |s: &mut State| {
                let name = s.synth_name.text.trim().to_string();
                s.synth_naming = None;
                s.change_synth(id, "Rename clip", Gesture::Step, |x| x.sequencer.clips[k].name = name);
            },
            |s: &mut State| s.synth_naming = None,
        )
    } else {
        text_button("syn-seq-rename", "Rename", None).on_press(move |s: &mut State| {
            let name = s.synthesiser(id).map_or_else(String::new, |x| x.sequencer.clips[k].name.clone());
            s.synth_name = rune_ui::TextEdit::new(&name);
            s.synth_naming = Some(k);
        })
    };
    let copy = text_button("syn-seq-copy-clip", "Copy clip", None).on_press(move |s: &mut State| s.synth_clip_copy = s.synthesiser(id).map(|x| x.sequencer.clips[k].clone()));
    let paste = s.synth_clip_copy.is_some().then(|| {
        text_button("syn-seq-paste-clip", "Paste clip", None).on_press(move |s: &mut State| {
            if let Some(clip) = s.synth_clip_copy.clone() {
                s.change_synth(id, "Paste clip", Gesture::Step, |x| x.sequencer.clips[k] = clip);
            }
        })
    });
    let erase = text_button("syn-seq-erase", "Erase", None).on_press(move |s: &mut State| {
        s.synth_notes.clear();
        s.change_synth(id, "Erase clip", Gesture::Step, |x| x.sequencer.clips[k] = Clip::default());
    });
    let length = number("syn-seq-len".into(), "Beats", (clip.length / TICKS) as i32, [1, CLIP_BEATS as i32, 4], c, move |s, n, g| edit(s, "Clip length", g, Box::new(move |c| c.set_length(n as u32 * TICKS))));
    let grid = picker("syn-seq-grid-size", &GRIDS, grid_name, clip.grid, None, move |s: &mut State, v| edit(s, "Clip grid", Gesture::Step, Box::new(move |c| c.grid = v)));
    let order = picker("syn-seq-order", &StepOrder::ALL, StepOrder::name, clip.order, Some(c), move |s: &mut State, v| edit(s, "Clip order", Gesture::Step, Box::new(move |c| c.order = v)));
    let keys = picker("syn-seq-keys", &KeySpan::ALL, KeySpan::name, clip.keys, None, move |s: &mut State, v| edit(s, "Clip keys", Gesture::Step, Box::new(move |c| c.keys = v)));
    let speed = picker("syn-seq-speed", &SPEEDS, speed_name, clip.speed, None, move |s: &mut State, v| edit(s, "Clip speed", Gesture::Step, Box::new(move |c| c.speed = v)));
    let quantise = picker("syn-seq-quant", &QUANTISE, quantise_name, clip.quantise, None, move |s: &mut State, v| edit(s, "Clip start", Gesture::Step, Box::new(move |c| c.quantise = v)));
    let transpose = number("syn-seq-transpose".into(), "Transpose", clip.transpose as i32, [-24, 24, 0], c, move |s, n, g| edit(s, "Clip transpose", g, Box::new(move |c| c.transpose = n as i8)));
    let g = clip.grid.max(1);
    let steps = clip.length.div_ceil(g) as i32;
    let marker = |key: &str, label: &'static str, v: u32, f: fn(&mut Clip, u32)| number(format!("syn-seq-{key}"), label, (v / g) as i32, [0, steps, 0], c, move |s, n, gs| edit(s, label, gs, Box::new(move |c| f(c, n as u32 * c.grid.max(1)))));
    let start = marker("start", "Loop start", clip.start, |c, v| c.start = v.min(c.end.saturating_sub(c.grid.max(1))));
    let end = marker("end", "Loop end", clip.end, |c, v| c.end = v.clamp(c.start + c.grid.max(1), c.length));
    let offset = marker("offset", "Starts at", clip.offset, |c, v| c.offset = v.min(c.length.saturating_sub(1)));
    let flag = |key: &str, label: &'static str, on: bool, help: &'static str, f: fn(&mut Clip)| toggle(key, label, on, c, help, move |s: &mut State| edit(s, label, Gesture::Step, Box::new(f)));
    let flags = row()
        .gap(6.0)
        .flex_wrap()
        .child(flag("syn-seq-restart", "Restart", clip.restart, "Its key starts it from the beginning, not where the song is", |c| c.restart = !c.restart))
        .child(flag("syn-seq-velocity", "Key velocity", clip.velocity, "Its key's velocity scales its notes", |c| c.velocity = !c.velocity))
        .child(flag("syn-seq-hold", "Hold", clip.hold, "It stops when its key is let go; otherwise its key starts and stops it", |c| c.hold = !c.hold))
        .child(flag("syn-seq-wrap", "Wrap to loop", clip.wrap, "After the end it goes back to the loop's start, not the beginning", |c| c.wrap = !c.wrap))
        .child(toggle("syn-seq-fold", "Fold", s.synth_fold, c, "Only show the pitches the clip uses", |s: &mut State| s.synth_fold = !s.synth_fold));
    let op = |key: &str, label: &'static str, o: ClipOp| text_button(&format!("syn-seq-op-{key}"), label, None).on_press(move |s: &mut State| clip_op(s, id, k, label, Gesture::Step, o));
    let ops = row()
        .gap(4.0)
        .flex_wrap()
        .child(text_button("syn-seq-all", "Select all", None).on_press(move |s: &mut State| s.synth_notes = s.synthesiser(id).map_or_else(Vec::new, |x| (0..x.sequencer.clips[k].notes.len()).collect())))
        .child(text_button("syn-seq-cut", "Cut", None).on_press(move |s: &mut State| {
            copy_notes(s, id, k);
            clip_op(s, id, k, "Cut notes", Gesture::Step, ClipOp::Delete);
        }))
        .child(text_button("syn-seq-copy", "Copy", None).on_press(move |s: &mut State| copy_notes(s, id, k)))
        .child(text_button("syn-seq-paste", "Paste", None).on_press(move |s: &mut State| {
            let board = s.synth_board.clone();
            s.change_synth(id, "Paste notes", Gesture::Step, |x| {
                let c = &mut x.sequencer.clips[k];
                c.notes.extend(board.into_iter().filter(|n| n.at < c.length));
                c.sort();
            });
        }))
        .child(op("dup", "Duplicate", ClipOp::Duplicate))
        .child(op("del", "Delete", ClipOp::Delete))
        .child(op("chop", "Chop", ClipOp::Chop))
        .child(op("scale", "To scale", ClipOp::ConformToScale))
        .child(op("legato", "Legato", ClipOp::Legato))
        .child(op("mute", "Mute", ClipOp::Mute))
        .child(op("quant", "Quantise", ClipOp::Quantise(1.0)))
        .child(op("rev", "Reverse", ClipOp::Reverse))
        .child(op("half", "Time ½", ClipOp::ScaleTime(0.5)))
        .child(op("twice", "Time 2×", ClipOp::ScaleTime(2.0)))
        .child(op("clip-half", "Clip ½", ClipOp::ScaleClip(0.5)))
        .child(op("clip-twice", "Clip 2×", ClipOp::ScaleClip(2.0)));
    let record = record_row(s, id, k, c);
    let width = (clip.length as f32 * clip_scale(clip) + 34.0).max(760.0) + 20.0;
    card(
        "syn-seq".into(),
        head("Clips", Some((q.on, c, power)), [poly]),
        [
            row().gap(0.0).center_y().child(trigger).child(root).child(text(note_name(q.root as i32)).font(SMALL).color(TEXT_2()).w(40.0)),
            chips,
            row().gap(6.0).center_y().flex_wrap().child(play).child(name).child(copy).children(paste).child(erase).child(text(format!("Length {}", bbs(clip.length))).font(SMALL).color(FAINT())),
            row().gap(6.0).center_y().flex_wrap().child(length).child(grid).child(order).child(keys).child(speed).child(quantise).child(transpose),
            row().gap(0.0).center_y().child(start).child(end).child(offset),
            flags,
            record,
            clip_grid(s, clip, q.root, id, k, c),
            ops,
        ],
    )
    .w(width)
}

const RECORD_MODES: [RecordMode; 2] = [RecordMode::Overdub, RecordMode::Extend];

fn record_row(s: &State, id: Inst, k: usize, c: Color) -> El {
    let here = s.clip_record.as_ref().filter(|r| r.at == id && r.clip == k);
    let mode = here.map_or(s.synth_record_mode, |r| r.mode);
    let pick = picker("syn-seq-rec-mode", &RECORD_MODES, |m| if m == RecordMode::Overdub { "Overdub" } else { "Extend" }, mode, None, |s: &mut State, m| {
        s.synth_record_mode = m;
        s.set_clip_record_mode(m);
    });
    let click = toggle("syn-seq-rec-click", "Metronome", s.project.metronome, c, "Hear the metronome while recording", |s: &mut State| s.toggle_metronome());
    let row = row().gap(6.0).center_y().flex_wrap().child(text("Record").font(SMALL).color(TEXT_2())).child(pick).child(click);
    let Some(r) = here else {
        return row.child(text_button("syn-seq-rec", "● Record", Some(REC())).help("Play the clip from its start and record the notes played on MIDI inputs into it").on_press(move |s: &mut State| {
            let mode = s.synth_record_mode;
            if let Err(e) = s.start_clip_record(id, k, mode) {
                s.notice = Some(e);
            }
        }));
    };
    let waiting = r.pending.len();
    row.child(text_button("syn-seq-rec-commit", "Keep", None).help("Put the notes recorded so far into the clip").on_press(|s: &mut State| {
        s.commit_clip_record();
    }))
    .child(text_button("syn-seq-rec-undo", "Undo pass", None).help("Throw away the notes recorded since the last keep").on_press(|s: &mut State| s.undo_clip_record()))
    .child(text_button("syn-seq-rec-stop", "■ Done", Some(REC())).help("Keep everything recorded and stop recording; the clip plays on").on_press(|s: &mut State| {
        s.stop_clip_record();
    }))
    .child(text(format!("{waiting} waiting")).font(SMALL).color(if waiting > 0 { REC() } else { FAINT() }))
}

const ARP_RATES: [f32; 12] = [0.0625, 0.125, 1.0 / 6.0, 0.25, 0.375, 1.0 / 3.0, 0.5, 0.75, 2.0 / 3.0, 1.0, 2.0, 4.0];
const ROOTS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const RESTART_BEATS: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

fn beats_name(v: f32) -> &'static str {
    match v {
        1.0 => "Every beat",
        2.0 => "Every 2 beats",
        4.0 => "Every bar",
        8.0 => "Every 2 bars",
        _ => "Every 4 bars",
    }
}

fn root_name(r: u8) -> &'static str {
    Keyboard::ROOTS[r as usize % 12]
}

fn arp_card(s: &State, syn: &Synthesiser, id: Inst) -> El {
    let a = &syn.arp;
    let c = ORANGE();
    let k = a.slot as usize % ARP_SLOTS;
    let sl = &a.slots[k];
    let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Arp)>| s.change_synth(id, label, g, |x| f(&mut x.arp));
    let all = s.synth_arp_all;
    let slot = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn Fn(&mut ArpSlot)>| {
        s.change_synth(id, label, g, |x| {
            if all {
                x.arp.slots.iter_mut().for_each(&f);
            } else {
                f(&mut x.arp.slots[k]);
            }
        })
    };
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| set(s, "Arpeggiator", Gesture::Step, Box::new(|a| a.on = !a.on)));
    let slots = row().gap(3.0).flex_wrap().children((0..ARP_SLOTS).map(|j| {
        chip(&format!("syn-arp-slot-{j}"), &format!("{}", j + 1), j == k, c, "Play and show this slot", 28.0).on_press(move |s: &mut State| set(s, "Arp slot", Gesture::Step, Box::new(move |a| a.slot = j as u8)))
    }));
    let mode = picker("syn-arp-mode", &ArpMode::ALL, ArpMode::name, sl.mode, Some(c), move |s: &mut State, m| slot(s, "Arp mode", Gesture::Step, Box::new(move |a| a.mode = m)));
    let synced = sl.hz.is_none();
    let sync = toggle("syn-arp-sync", "Sync", synced, c, "Steps follow the tempo", move |s: &mut State| slot(s, "Arp sync", Gesture::Step, Box::new(|a| a.hz = if a.hz.is_some() { None } else { Some(8.0) })));
    let rate = if synced {
        picker("syn-arp-rate", &ARP_RATES, Arp::rate_name, ARP_RATES.into_iter().min_by(|x, y| (x - sl.rate).abs().total_cmp(&(y - sl.rate).abs())).unwrap_or(0.25), None, move |s: &mut State, r| slot(s, "Arp rate", Gesture::Step, Box::new(move |a| a.rate = r)))
    } else {
        let p = Param { name: "Rate", min: 0.5, max: 50.0, default: 8.0, unit: Unit::Hz, log: true };
        plain_dial("syn-arp-hz".into(), p, sl.hz.unwrap_or(8.0), c, move |s: &mut State, v, g| slot(s, "Arp rate", g, Box::new(move |a| a.hz = Some(v))))
    };
    let pct = |name: &'static str, default: f32| Param { name, min: 0.0, max: 1.0, default, unit: Unit::Percent, log: false };
    let dial = |key: &str, p: Param, v: f32, f: fn(&mut ArpSlot, f32)| plain_dial(format!("syn-arp-{key}"), p, v, c, move |s: &mut State, v, g| slot(s, p.name, g, Box::new(move |a| f(a, v))));
    let num = |key: &str, label: &'static str, v: i32, range: [i32; 3], f: fn(&mut ArpSlot, i32)| number(format!("syn-arp-{key}"), label, v, range, c, move |s, n, g| slot(s, label, g, Box::new(move |a| f(a, n))));
    let range = picker("syn-arp-range", &ArpRange::ALL, ArpRange::name, sl.range, None, move |s: &mut State, v| slot(s, "Arp range", Gesture::Step, Box::new(move |a| a.range = v)));
    let restart = picker("syn-arp-restart", &ArpRestart::ALL, ArpRestart::name, sl.restart, None, move |s: &mut State, v| slot(s, "Arp restart", Gesture::Step, Box::new(move |a| a.restart = v)));
    let restart_beats = (sl.restart == ArpRestart::Beats).then(|| picker("syn-arp-restart-beats", &RESTART_BEATS, beats_name, sl.restart_beats, None, move |s: &mut State, v| slot(s, "Arp restart", Gesture::Step, Box::new(move |a| a.restart_beats = v))));
    let fixed = toggle("syn-arp-fixed", "Fixed velocity", sl.velocity.is_some(), c, "Every note plays at one velocity", move |s: &mut State| slot(s, "Arp velocity", Gesture::Step, Box::new(|a| a.velocity = if a.velocity.is_some() { None } else { Some(100) })));
    let fixed_v = sl.velocity.map(|v| num("vel", "Velocity", v as i32, [1, 127, 100], |a, n| a.velocity = Some(n as u8)));
    let global = row()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(toggle("syn-arp-latch", "Latch", a.latch, c, "Keep playing the last notes after they're let go", move |s: &mut State| set(s, "Arp latch", Gesture::Step, Box::new(|a| a.latch = !a.latch))))
        .child(toggle("syn-arp-pedal", "Pedal latches", a.pedal_latch, c, "The sustain pedal latches while it's down", move |s: &mut State| set(s, "Arp pedal", Gesture::Step, Box::new(|a| a.pedal_latch = !a.pedal_latch))))
        .child(toggle("syn-arp-thru", "Thru", a.thru, c, "The keys play as they are too", move |s: &mut State| set(s, "Arp thru", Gesture::Step, Box::new(|a| a.thru = !a.thru))))
        .child(picker("syn-arp-quant", &QUANTISE, quantise_name, a.quantise, None, move |s: &mut State, v| set(s, "Arp start", Gesture::Step, Box::new(move |a| a.quantise = v))))
        .child(toggle("syn-arp-trigger", "Slot keys", a.trigger.is_some(), c, "Keys of one octave pick the slot", move |s: &mut State| set(s, "Arp slot keys", Gesture::Step, Box::new(|a| a.trigger = if a.trigger.is_some() { None } else { Some(0) }))));
    let trigger = a.trigger.map(|t| number("syn-arp-trigger-oct".into(), "Slot octave", t as i32, [-1, 8, 0], c, move |s, n, g| set(s, "Arp slot keys", g, Box::new(move |a| a.trigger = Some(n as i8)))));
    let body = [
        slots,
        row().gap(8.0).center_y().flex_wrap().child(mode).child(sync).child(rate).child(range).child(restart).children(restart_beats),
        row()
            .gap(0.0)
            .center_y()
            .flex_wrap()
            .child(num("oct", "Octaves", sl.octaves as i32, [1, 8, 1], |a, n| a.octaves = n as u8))
            .child(num("shift", "Shift", sl.shift as i32, [-24, 24, 12], |a, n| a.shift = n as i8))
            .child(num("offset", "Offset", sl.offset as i32, [0, 31, 0], |a, n| a.offset = n as u8))
            .child(num("repeats", "Repeats", sl.repeats as i32, [1, 8, 1], |a, n| a.repeats = n as u8))
            .child(dial("gate", Param { min: 0.05, ..pct("Gate", 0.6) }, sl.gate, |a, v| a.gate = v))
            .child(dial("chance", pct("Chance", 1.0), sl.chance, |a, v| a.chance = v))
            .child(dial("swing", pct("Swing", 0.0), sl.swing, |a, v| a.swing = v))
            .child(dial("strum", pct("Strum", 0.0), sl.strum, |a, v| a.strum = v))
            .child(dial("decay", pct("Decay", 0.0), sl.decay, |a, v| a.decay = v))
            .child(num("target", "Towards", sl.target as i32, [0, 127, 0], |a, n| a.target = n as u8))
            .child(fixed)
            .children(fixed_v),
        global.children(trigger),
    ];
    let pattern = (sl.mode == ArpMode::Pattern).then(|| pattern_editor(&sl.pattern, id, k, c));
    let edit_all = toggle("syn-arp-all", "Edit all", all, c, "Changes go to every slot, not just this one", |s: &mut State| s.synth_arp_all = !s.synth_arp_all);
    card("syn-arp".into(), head("Arpeggiator", Some((a.on, c, power)), [edit_all]), body.into_iter().chain(pattern))
}

const PATTERN_KEYS: usize = 8;
const PATTERN_CELL: f32 = 22.0;
const PATTERN_ROW: f32 = 12.0;

fn pattern_editor(p: &Pattern, id: Inst, k: usize, c: Color) -> El {
    let n = p.steps.len().max(1);
    let (w, h) = (n as f32 * PATTERN_CELL, (PATTERN_KEYS + 1) as f32 * PATTERN_ROW);
    let mut sh = Shape::new();
    for r in (0..=PATTERN_KEYS).step_by(2) {
        sh = sh.rect([0.0, r as f32 * PATTERN_ROW, w, PATTERN_ROW], fg(0.025));
    }
    for (i, st) in p.steps.iter().enumerate() {
        let row = st.key.map_or(PATTERN_KEYS, |key| PATTERN_KEYS - 1 - (key as usize).min(PATTERN_KEYS - 1));
        let x = i as f32 * PATTERN_CELL;
        let color = if st.key.is_some() { c.alpha(0.5 + st.accent * 0.5) } else { fg(0.15) };
        sh = sh.rect([x + 1.0, row as f32 * PATTERN_ROW + 1.0, PATTERN_CELL * st.length.max(1) as f32 - 2.0, PATTERN_ROW - 2.0], color);
    }
    let grid = canvas(sh.view_box(w, h)).key("syn-arp-pattern").size(w, h).radius(6.0).fill(WELL().alpha(0.9)).help("Which held key each step plays, lowest at the bottom; the bottom row rests").on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        if d.phase != Phase::Down {
            return;
        }
        let i = ((d.x / PATTERN_CELL) as usize).min(n - 1);
        let row = ((d.y / PATTERN_ROW) as usize).min(PATTERN_KEYS);
        let key = (row < PATTERN_KEYS).then(|| (PATTERN_KEYS - 1 - row) as u8);
        s.change_synth(id, "Pattern step", Gesture::Step, |x| {
            if let Some(st) = x.arp.slots[k].pattern.steps.get_mut(i) {
                st.key = if st.key == key { None } else { key };
            }
        });
    });
    let lane = |key: &str, label: &'static str, values: Vec<f32>, f: fn(&mut PatternStep, f32)| {
        let lane = bars(format!("syn-arp-lane-{key}"), &values, [w, 30.0], c, label, id, move |x, i, v| {
            if let Some(st) = x.arp.slots[k].pattern.steps.get_mut(i) {
                f(st, v);
            }
        });
        row().gap(6.0).center_y().child(text(label).font(TINY).color(FAINT()).w(52.0)).child(lane)
    };
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Pattern)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.arp.slots[k].pattern));
    let order = picker("syn-arp-pat-order", &StepOrder::ALL, StepOrder::name, p.order, None, move |s: &mut State, v| set(s, "Pattern order", Box::new(move |p| p.order = v)));
    let play = picker("syn-arp-pat-play", &StepPlay::ALL, StepPlay::name, p.play, None, move |s: &mut State, v| set(s, "Pattern play", Box::new(move |p| p.play = v)));
    let wrap = toggle("syn-arp-pat-wrap", "Wrap", p.wrap, c, "A key past the number held wraps round; otherwise its step rests", move |s: &mut State| set(s, "Pattern wrap", Box::new(|p| p.wrap = !p.wrap)));
    let more = text_button("syn-arp-pat-add", "+", None).on_press(move |s: &mut State| {
        set(
            s,
            "Add step",
            Box::new(|p| {
                if p.steps.len() < PATTERN_STEPS {
                    let last = p.steps.last().copied().unwrap_or_default();
                    p.steps.push(last);
                }
            }),
        )
    });
    let fewer = text_button("syn-arp-pat-remove", "−", None).on_press(move |s: &mut State| {
        set(
            s,
            "Remove step",
            Box::new(|p| {
                if p.steps.len() > 1 {
                    p.steps.pop();
                }
            }),
        )
    });
    col()
        .gap(4.0)
        .child(row().gap(6.0).center_y().child(text("Pattern").font(SMALL).color(TEXT_2())).child(order).child(play).child(wrap).child(more).child(fewer))
        .child(row().gap(6.0).child(text("Key").font(TINY).color(FAINT()).w(52.0)).child(grid))
        .child(lane("pitch", "Pitch", p.steps.iter().map(|s| s.pitch as f32 / 24.0).collect(), |st, v| st.pitch = (v * 24.0).round() as u8))
        .child(lane("length", "Length", p.steps.iter().map(|s| (s.length.max(1) - 1) as f32 / 7.0).collect(), |st, v| st.length = 1 + (v * 7.0).round() as u8))
        .child(lane("accent", "Accent", p.steps.iter().map(|s| s.accent).collect(), |st, v| st.accent = v))
        .child(lane("strum", "Strum", p.steps.iter().map(|s| s.strum).collect(), |st, v| st.strum = v))
}

fn keyboard_card(syn: &Synthesiser, id: Inst) -> El {
    let k = syn.keyboard;
    let c = TEAL();
    let transpose = number("syn-key-transpose".into(), "Transpose", k.transpose as i32, [-24, 24, 0], c, move |s, n, g| s.change_synth(id, "Transpose", g, |x| x.keyboard.transpose = n as i8));
    let root = picker("syn-key-root", &ROOTS, root_name, k.root, None, move |s: &mut State, r| s.change_synth(id, "Root", Gesture::Step, |x| x.keyboard.root = r));
    let scale = picker("syn-key-scale", &Scale::ALL, Scale::name, k.scale, Some(c), move |s: &mut State, v| s.change_synth(id, "Scale", Gesture::Step, |x| x.keyboard.scale = v));
    let swing = field(id, "syn-key-swing".into(), Param { name: "Swing", min: 0.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false }, k.swing, c, |x, v| x.keyboard.swing = v);
    let swing_rate = picker("syn-key-swing-rate", &ARP_RATES, Arp::rate_name, ARP_RATES.into_iter().min_by(|x, y| (x - k.swing_rate).abs().total_cmp(&(y - k.swing_rate).abs())).unwrap_or(0.25), None, move |s: &mut State, r| {
        s.change_synth(id, "Swing rate", Gesture::Step, |x| x.keyboard.swing_rate = r)
    });
    card("syn-keyboard".into(), head("Keyboard", None, []), [row().gap(8.0).center_y().child(root).child(scale), row().gap(6.0).center_y().child(transpose).child(swing).child(swing_rate)])
}

fn pick_tuning(s: &mut State, tx: &mut Tx, id: Inst) {
    let options = rune_ui::FileDialogOptions { title: "Tuning file".into(), directory: s.browser.dir.clone(), filters: vec![("Tuning".into(), vec!["tun".into()])], ..rune_ui::FileDialogOptions::default() };
    tx.open_file(options, move |s: &mut State, r, _| {
        let Some(path) = s.chosen(r) else { return };
        match std::fs::read_to_string(&path).ok().as_deref().and_then(Tuning::parse_tun) {
            Some(cents) => {
                let name = path.file_stem().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                s.change_synth(id, "Tuning", Gesture::Step, move |x| x.tuning.table = Some((name, cents)));
            }
            None => s.notice = Some(format!("{} has no tuning in it", path.display())),
        }
    });
}

fn tuning_card(syn: &Synthesiser, id: Inst) -> El {
    let c = TEAL();
    let t = &syn.tuning;
    let concert = field(id, "syn-concert".into(), Param { name: "Concert A", min: 400.0, max: 480.0, default: 440.0, unit: Unit::Hz, log: false }, t.concert, c, |x, v| x.tuning.concert = v);
    let name = t.table.as_ref().map_or("Equal".to_string(), |(n, _)| n.clone());
    let load = text_button("syn-tun-load", &format!("{name} ▾"), None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_tuning(s, tx, id));
    let clear = t.table.is_some().then(|| text_button("syn-tun-clear", "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Tuning", Gesture::Step, |x| x.tuning.table = None)));
    card("syn-tuning".into(), head("Tuning", None, []), [row().gap(6.0).center_y().child(load).children(clear), row().child(concert)])
}

fn voice_control_card(syn: &Synthesiser, id: Inst) -> El {
    let c = CYAN();
    let v = &syn.voice_control;
    let p = |name: &'static str, max: f32, default: f32, unit: Unit| Param { name, min: 0.0, max, default, unit, log: false };
    let knobs = [
        field(id, "syn-vc-pan".into(), p("Pan", 1.0, 0.0, Unit::Percent), v.pan, c, |x, n| x.voice_control.pan = n),
        field(id, "syn-vc-detune".into(), p("Detune", 50.0, 0.0, Unit::Plain), v.detune, c, |x, n| x.voice_control.detune = n),
        field(id, "syn-vc-cutoff".into(), p("Cutoff", 1.0, 0.0, Unit::Percent), v.cutoff, c, |x, n| x.voice_control.cutoff = n),
        field(id, "syn-vc-env".into(), p("Env", 1.0, 0.0, Unit::Percent), v.env, c, |x, n| x.voice_control.env = n),
        field(id, "syn-vc-env-scale".into(), p("Env scale", 4.0, 1.0, Unit::Plain), v.env_scale, c, |x, n| x.voice_control.env_scale = n),
        field(id, "syn-vc-lfo-scale".into(), p("LFO scale", 4.0, 1.0, Unit::Plain), v.lfo_scale, c, |x, n| x.voice_control.lfo_scale = n),
    ];
    card("syn-voice-control".into(), head("Voice control", None, []), [dials(knobs), text("Each voice strays a little, differently every note.").font(TINY).color(FAINT())])
}

fn ranges_card(syn: &Synthesiser, id: Inst) -> El {
    let rows = (0..OSCS).map(|o| {
        let osc = syn.oscs[o];
        let c = if osc.on { CYAN() } else { fg(0.3) };
        let field = move |key: &str, label: &'static str, value: u8, range: [i32; 3], f: fn(&mut Osc, u8)| {
            number(format!("syn-range-{key}-{o}"), label, value as i32, range, c, move |s, n, g| s.change_synth(id, "Oscillator range", g, |x| f(&mut x.oscs[o], n as u8)))
        };
        row()
            .gap(0.0)
            .center_y()
            .child(text(OSC_NAMES[o].to_string()).font(TINY).color(FAINT()).w(44.0))
            .child(field("lo", "Low key", osc.keys[0], [0, 127, 0], |o, n| o.keys = [n.min(o.keys[1]), o.keys[1]]))
            .child(field("hi", "High key", osc.keys[1], [0, 127, 127], |o, n| o.keys = [o.keys[0], n.max(o.keys[0])]))
            .child(field("vlo", "Soft", osc.velocities[0], [1, 127, 1], |o, n| o.velocities = [n.min(o.velocities[1]), o.velocities[1]]))
            .child(field("vhi", "Hard", osc.velocities[1], [1, 127, 127], |o, n| o.velocities = [o.velocities[0], n.max(o.velocities[0])]))
    });
    card("syn-ranges".into(), head("Note and velocity ranges", None, []), rows)
}

/// The built-ins a rack offers.
const RACK_KINDS: [&str; 16] = ["EQ", "Multiband", "Compressor", "Gate", "Limiter", "Saturation", "De-esser", "Delay", "Reverb", "Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Filter", "Utility"];
const RACK_COLORS: [fn() -> Color; 3] = [CYAN, VIOLET, AMBER];

impl State {
    fn change_rack(&mut self, id: Inst, label: &str, g: Gesture, f: impl FnOnce(&mut Effects)) {
        self.change_synth(id, label, g, |x| f(&mut x.effects));
    }

    /// Read an SFZ instrument into oscillator `o`, making it a multisample. Returns how many
    /// regions it has.
    pub fn load_sfz(&mut self, id: Inst, o: usize, path: &std::path::Path) -> Result<usize, String> {
        if o >= OSCS {
            return Err(format!("the Synthesiser has {OSCS} oscillators, counting from 0"));
        }
        self.synthesiser(id).ok_or("that slot isn't a Synthesiser")?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        let regions = daw_core::sfz::parse(&text, path.parent().unwrap_or(std::path::Path::new(".")));
        if regions.is_empty() {
            return Err(format!("{} has no regions with samples", path.display()));
        }
        for r in &regions {
            self.media.request(&r.path);
        }
        let n = regions.len();
        self.change_synth(id, "Multisample", Gesture::Step, |x| {
            x.regions[o] = regions;
            x.oscs[o].mode = OscMode::Multisample;
        });
        Ok(n)
    }

    /// Put a `kind` at the end of rack `k` and show it.
    pub fn add_rack_fx(&mut self, id: Inst, k: usize, kind: &str) {
        let Some(mut fx) = daw_core::fx::Builtin::new(kind) else { return };
        fx.seed();
        let Some(at) = self.synthesiser(id).map(|s| s.effects.racks[k].len()).filter(|&n| n < RACK_LEN) else { return };
        self.change_rack(id, "Add effect", Gesture::Step, |e| e.racks[k].push(RackFx::new(fx)));
        self.synth_fx = Some((k, at));
    }
}

/// A parameter's band, as "Band 2" in "Band 2 Gain", and the rest of its name.
fn band_label(name: &'static str) -> (Option<&'static str>, &'static str) {
    let mut words = name.splitn(3, ' ');
    if let (Some(a), Some(n), Some(rest)) = (words.next(), words.next(), words.next())
        && n.chars().all(|c| c.is_ascii_digit())
    {
        return (Some(&name[..a.len() + 1 + n.len()]), rest);
    }
    (None, fx_kit::short_label(name))
}

/// Which parameters of a built-in have dials here: the bands not in use are left out.
fn shown_params(b: &daw_core::fx::Builtin) -> Vec<usize> {
    use daw_core::fx::{Builtin, DELAY_FILTER_START, DELAY_TAP_START, EQ_DYN_PARAMS, REVERB_DECAY_START, REVERB_POST_START, SAT_BAND_PARAMS, SAT_BANDS};
    let n = b.params().len();
    let keep = |i: usize| match b {
        Builtin::Eq(e) => {
            let n = e.bands.len() * 3;
            match i {
                i if i < n => e.bands[i / 3].used,
                i if i > n && i - n - 1 < e.bands.len() * EQ_DYN_PARAMS => {
                    let (j, k) = ((i - n - 1) / EQ_DYN_PARAMS, (i - n - 1) % EQ_DYN_PARAMS);
                    e.bands.get(j).is_some_and(|b| b.used && b.dynamic && (k < 4 || (k < 6 && b.free && !b.spectral) || (k >= 6 && b.spectral)))
                }
                _ => true,
            }
        }
        Builtin::Multiband(m) => i >= m.bands.len() * 12 || m.bands[i / 12].used && (i % 12 < 10 || m.bands[i / 12].free),
        Builtin::Saturation(s) => !(5..5 + SAT_BANDS * SAT_BAND_PARAMS).contains(&i) || s.bands.get((i - 5) / SAT_BAND_PARAMS).is_some_and(|b| b.used),
        Builtin::Delay(d) if i >= DELAY_FILTER_START => d.filters.get((i - DELAY_FILTER_START) / 4).is_some_and(|f| f.used),
        Builtin::Delay(d) if i >= DELAY_TAP_START => d.taps.get((i - DELAY_TAP_START) / 3).is_some_and(|t| t.used),
        Builtin::Reverb(r) if i >= REVERB_POST_START => r.post.get((i - REVERB_POST_START) / 3).is_some_and(|b| b.used),
        Builtin::Reverb(r) if i >= REVERB_DECAY_START => r.decay.get((i - REVERB_DECAY_START) / 3).is_some_and(|b| b.used),
        _ => true,
    };
    (0..n).filter(|&i| keep(i)).collect()
}

fn rack_card(syn: &Synthesiser, id: Inst, k: usize, chosen: Option<(usize, usize)>) -> El {
    let c = RACK_COLORS[k]();
    let rack = &syn.effects.racks[k];
    let split = syn.effects.splits[k];
    let split_pick = picker(&format!("syn-rack-split-{k}"), &Split::ALL, Split::name, split, None, move |s: &mut State, v| s.change_rack(id, "Split", Gesture::Step, |e| e.splits[k] = v));
    let crossings = match split {
        Split::LowHigh => 1,
        Split::LowMidHigh => 2,
        _ => 0,
    };
    let cross = (0..crossings).map(|j| {
        let name = if crossings == 1 { "Crossover" } else { ["Low to mid", "Mid to high"][j] };
        let param = Param { name, min: 40.0, max: 16_000.0, default: [250.0, 2500.0][j], unit: Unit::Hz, log: true };
        plain_dial(format!("syn-rack-cross-{k}-{j}"), param, syn.effects.crossovers[k][j], c, move |s: &mut State, v, g| s.change_rack(id, "Crossover", g, |e| e.crossovers[k][j] = v))
    });
    let split_row = row().gap(6.0).center_y().flex_wrap().child(split_pick).children(cross);
    let feed = (k > 0).then(|| picker(&format!("syn-rack-feed-{k}"), &BusOut::ALL, BusOut::name, syn.effects.bus_outs[k - 1], None, move |s: &mut State, v| s.change_rack(id, "Bus output", Gesture::Step, |e| e.bus_outs[k - 1] = v)));
    let on = syn.effects.racks_on[k];
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_rack(id, "Rack on", Gesture::Step, |e| e.racks_on[k] = !e.racks_on[k]));
    let lanes = split.lanes().iter().enumerate().map(|(j, name)| {
        let lit = syn.effects.lanes_on[k][j];
        chip(&format!("syn-rack-laneon-{k}-{j}"), name, lit, c, "Run this part's effects, or let it pass", 48.0).on_press(move |s: &mut State| s.change_rack(id, "Split part on", Gesture::Step, |e| e.lanes_on[k][j] = !e.lanes_on[k][j]))
    });
    let rows = rack.iter().enumerate().map(|(i, r)| {
        let picked = chosen == Some((k, i));
        let light = el().size(8.0, 8.0).radius(4.0).fill(if r.on { c } else { fg(0.14) }).box_shadow(glow(c, if r.on { 6.0 } else { 0.0 }, if r.on { 0.8 } else { 0.0 }));
        let power = row().size(22.0, 22.0).center().radius(6.0).role("switch").focusable(true).label("Effect on").hover_fill(fg(0.08)).child(light).on_press(move |s: &mut State| {
            s.change_rack(id, "Effect on", Gesture::Step, |e| {
                if let Some(r) = e.racks[k].get_mut(i) {
                    r.on = !r.on;
                }
            })
        });
        let name = row()
            .key(format!("syn-rack-{k}-{i}"))
            .grow(1.0)
            .h(26.0)
            .px(8.0)
            .center_y()
            .radius(6.0)
            .role("button")
            .focusable(true)
            .fill(if picked { c.alpha(0.14) } else { fg(0.0) })
            .hover_fill(c.alpha(0.1))
            .child(text(r.fx.kind().to_string()).font(SMALL).color(if r.on { TEXT() } else { FAINT() }))
            .on_press(move |s: &mut State| s.synth_fx = Some((k, i)));
        let shift = move |by: isize| {
            move |s: &mut State| {
                let to = i as isize + by;
                if to >= 0 {
                    s.change_synth(id, "Move effect", Gesture::Step, |x| x.swap_fx(k, i, to as usize));
                }
                if s.synth_fx == Some((k, i)) && to >= 0 {
                    s.synth_fx = Some((k, to as usize));
                }
            }
        };
        let up = text_button(&format!("syn-rack-up-{k}-{i}"), "▲", None).on_press(shift(-1));
        let down = text_button(&format!("syn-rack-down-{k}-{i}"), "▼", None).on_press(shift(1));
        let remove = text_button(&format!("syn-rack-del-{k}-{i}"), "✕", None).on_press(move |s: &mut State| {
            s.change_synth(id, "Remove effect", Gesture::Step, |x| x.remove_fx(k, i));
            if s.synth_fx.is_some_and(|(rk, _)| rk == k) {
                s.synth_fx = None;
            }
        });
        let lane = (split != Split::Off).then(|| {
            let lanes = split.lanes();
            let at = split.lane(r.lane);
            text_button(&format!("syn-rack-lane-{k}-{i}"), lanes[at], Some(c)).help("Which part of the split it works on: click for the next").on_press(move |s: &mut State| {
                s.change_rack(id, "Split part", Gesture::Step, |e| {
                    if let Some(r) = e.racks[k].get_mut(i) {
                        r.lane = ((at + 1) % lanes.len()) as u8;
                    }
                })
            })
        });
        row().gap(4.0).center_y().child(power).child(name).children(lane).child(up).child(down).child(remove)
    });
    let add_key = format!("syn-rack-add-{k}");
    let menu = |_: &State| RACK_KINDS.iter().fold(PopupMenu::new(), |m, kind| m.item(PopupItem::new(*kind, *kind)));
    let add = on_menu(text_button(&add_key, "+ Add effect", Some(c)), add_key, menu, move |s: &mut State, kind| s.add_rack_fx(id, k, kind));
    let empty = rack.is_empty().then(|| text("Nothing here yet".to_string()).font(SMALL).color(FAINT()));
    let lanes = (split != Split::Off).then(|| row().gap(3.0).children(lanes));
    card(format!("syn-rack-card-{k}"), head(Bus::ALL[k].name(), Some((on, c, power)), feed), std::iter::once(split_row).chain(lanes).chain(rows).chain(empty).chain((rack.len() < RACK_LEN).then_some(add)))
}

fn effects(s: &State, syn: &Synthesiser, id: Inst) -> El {
    let outs = row().gap(0.0).center_y().flex_wrap().children([
        dial(syn, id, MIX_START + MIX_BUS1, "Bus 1", VIOLET()),
        dial(syn, id, MIX_START + MIX_BUS2, "Bus 2", AMBER()),
        dial(syn, id, MIX_START + MIX_MAIN, "Main", CYAN()),
        dial(syn, id, MIX_START + MIX_DIRECT, "Direct", TEXT_2()),
    ]);
    let chosen = s.synth_fx.filter(|&(k, i)| i < syn.effects.racks[k].len());
    let racks = row().gap(10.0).flex_wrap().items_start().children((0..3).map(|k| rack_card(syn, id, k, chosen)));
    let dials = chosen.map(|(k, i)| {
        let fx = syn.effects.racks[k][i].fx;
        let c = RACK_COLORS[k]();
        let per_row = match s.lives.fx_room.get()[0] {
            room if room > 0.0 => ((room - 40.0) / 68.0).floor().max(4.0) as usize,
            _ => 12,
        };
        let mut groups: Vec<(Option<&'static str>, Vec<El>)> = vec![(None, Vec::new())];
        for p in shown_params(&fx) {
            let param = fx.params()[p];
            let (group, label) = band_label(param.name);
            let knob = link_dial(syn, id, rack_target(k, i, p), param, fx.get(p).unwrap_or(param.default), label, c, move |x, v| {
                if let Some(r) = x.effects.racks[k].get_mut(i) {
                    r.fx.set(p, v);
                }
            });
            match groups.iter_mut().find(|(g, _)| *g == group) {
                Some((_, knobs)) => knobs.push(knob),
                None => groups.push((group, vec![knob])),
            }
        }
        let settings = fx.settings();
        let room = match s.lives.fx_room.get()[0] {
            room if room > 0.0 => (room - 60.0).min(900.0),
            _ => 900.0,
        };
        let mut lines: Vec<Vec<El>> = Vec::new();
        let mut used = f32::MAX;
        for (j, st) in settings.into_iter().enumerate() {
            let chars = |s: &str| s.chars().count() as f32;
            let w = if st.is_switch() {
                (36.0 + 7.0 * chars(st.name)).max(92.0)
            } else {
                7.5 * chars(st.name) + 6.0 + (52.0 + 8.0 * st.options.iter().map(|o| chars(o)).fold(0.0, f32::max)).max(132.0)
            } + 10.0;
            if used + w > room {
                lines.push(Vec::new());
                used = 0.0;
            }
            used += w;
            lines.last_mut().expect("pushed").push({
                let put = move |s: &mut State, v: usize| {
                    s.change_rack(id, st.name, Gesture::Step, |e| {
                        if let Some(r) = e.racks[k].get_mut(i) {
                            r.fx.set_setting(j, v);
                        }
                    })
                };
                let key = format!("syn-rack-set-{k}-{i}-{j}");
                if st.is_switch() {
                    let at = st.at;
                    toggle(&key, st.name, at == 1, c, st.name, move |s: &mut State| put(s, 1 - at))
                } else {
                    row().gap(6.0).center_y().child(text(st.name).font(SMALL).color(TEXT_2())).child(fx_kit::choices(&key, st.options, st.at, None, put))
                }
            });
        }
        let extras = lines.into_iter().map(|line| row().gap(10.0).center_y().children(line));
        let mut rows = Vec::new();
        for (group, knobs) in groups {
            let mut knobs = knobs.into_iter().peekable();
            let mut first = true;
            while knobs.peek().is_some() {
                let tag = group.map(|g| text(if first { g } else { "" }).font(SMALL).color(TEXT_2()).w(64.0));
                let take = if group.is_some() { per_row.saturating_sub(1).max(1) } else { per_row };
                rows.push(row().gap(2.0).center_y().children(tag).children(knobs.by_ref().take(take)));
                first = false;
            }
        }
        col()
            .key("syn-rack-dials")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .padding(10.0)
            .radius(10.0)
            .fill(fg(0.025))
            .border(1.0, fg(0.06))
            .child(head(&format!("{} · {}", Bus::ALL[k].name(), fx.kind()), None, []))
            .children(extras)
            .children(rows)
    });
    col().key("syn-effects").w_full().min_w(0.0).gap(10.0).child(outs).child(racks).children(dials)
}

pub fn view(s: &State, id: Inst, syn: &Synthesiser) -> El {
    let fx = s.project.track(id.track).and_then(|t| t.fx.get(id.slot)).map(|f| f.id);
    MIDI.with(|m| {
        *m.borrow_mut() = match fx {
            Some(fx) => (s.midi_maps_of(Some(id.track), fx), s.midi.learning.filter(|t| t.owner == Some(id.track) && t.fx == fx).map(|t| t.param)),
            None => (Vec::new(), None),
        }
    });
    let tabs = row().gap(4.0).children(SynthTab::ALL.map(|t| chip(&format!("syn-tab-{}", t.name()), t.name(), s.synth_tab == t, CYAN(), t.name(), 76.0).on_press(move |s: &mut State| s.synth_tab = t)));
    let body = match s.synth_tab {
        SynthTab::Sound => col()
            .gap(10.0)
            .child(row().gap(10.0).flex_wrap().children((0..OSCS).map(|o| osc_card(s, syn, id, o))))
            .children(s.wt_editor.as_ref().filter(|e| e.at == id).map(|e| super::wavetable_edit::panel(s, e, fx_kit::band_color(e.osc))))
            .child(row().gap(10.0).flex_wrap().child(sub_card(syn, id)).child(noise_card(syn, id)).children((0..FILTERS).map(|k| filter_card(syn, id, k))))
            .child(modulation(s, syn, id)),
        SynthTab::Matrix => col().gap(10.0).child(matrix(syn, id)).child(modulation(s, syn, id)),
        SynthTab::Effects => col().gap(10.0).child(effects(s, syn, id)).child(modulation(s, syn, id)),
        SynthTab::Voicing => voicing(s, syn, id),
        SynthTab::Mixer => col().gap(10.0).child(super::synth_mixer::view(s, syn, id)).child(modulation(s, syn, id)),
    };
    col().gap(10.0).min_w(0.0).child(tabs).child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_sfz_file_makes_an_oscillator_a_multisample_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[1].id;
        s.add_instrument(track, "Synthesiser");
        let id = Inst { track, slot: s.chain(Some(track)).len() - 1 };
        let dir = std::env::temp_dir().join(format!("daw-sfz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("kit.sfz");
        std::fs::write(&file, "<region> sample=kick.wav key=36
<region> sample=snare.wav key=38").unwrap();
        assert_eq!(s.load_sfz(id, 1, &file), Ok(2));
        let syn = s.synthesiser(id).unwrap();
        assert_eq!((syn.oscs[1].mode, syn.regions[1][1].path.clone()), (OscMode::Multisample, dir.join("snare.wav")));
        assert!(s.load_sfz(id, 3, &file).is_err());
        std::fs::write(&file, "// nothing").unwrap();
        assert!(s.load_sfz(id, 0, &file).is_err());
        s.undo();
        assert!(s.synthesiser(id).unwrap().regions[1].is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_effect_added_to_a_bus_is_shown_with_only_the_dials_it_uses() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[1].id;
        s.add_instrument(track, "Synthesiser");
        let id = Inst { track, slot: s.chain(Some(track)).len() - 1 };
        s.add_rack_fx(id, 1, "Delay");
        s.add_rack_fx(id, 1, "Chorus");
        assert_eq!(s.synth_fx, Some((1, 1)));
        let rack = &s.synthesiser(id).unwrap().effects.racks[1];
        assert_eq!(rack.iter().map(|r| r.fx.kind()).collect::<Vec<_>>(), ["Delay", "Chorus"]);
        let delay = rack[0].fx;
        assert!(shown_params(&delay).len() < delay.params().len(), "unused taps and filters are left out");
        assert!(RACK_KINDS.iter().all(|k| daw_core::fx::Builtin::new(k).is_some()));
        s.undo();
        assert_eq!(s.synthesiser(id).unwrap().effects.racks[1].len(), 1);
    }

    #[test]
    fn a_source_dropped_on_a_dial_links_once_and_undoes_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[1].id;
        s.add_instrument(track, "Synthesiser");
        let id = Inst { track, slot: s.chain(Some(track)).len() - 1 };
        let before = s.synthesiser(id).unwrap().matrix.len();
        s.synth_connect(id, ModSource::Lfo(2), (OSC_START + OSC_POSITION) as u16);
        s.synth_connect(id, ModSource::Lfo(2), (OSC_START + OSC_POSITION) as u16);
        let m = &s.synthesiser(id).unwrap().matrix;
        assert_eq!(m.len(), before + 1);
        assert_eq!(m.last().unwrap().amount, DRAG_AMOUNT);
        s.undo();
        assert_eq!(s.synthesiser(id).unwrap().matrix.len(), before);
        let _ = view(&s, id, s.synthesiser(id).unwrap());
    }
}
