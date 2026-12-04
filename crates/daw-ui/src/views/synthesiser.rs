//! The Synthesiser's editor: three oscillators, the sub and noise, two filters, then envelopes,
//! LFOs and macros to drag onto any dial, the matrix of every link, and the voicing.

use super::fxkit::{self, arc_in, circle, mod_ring, picker, toggle};
use super::modulation::{lfo_shape, plain_dial, sync_picker};
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, text_button};
use crate::theme::*;
use daw_core::fx::{Param, Unit};
use daw_core::modulation::{STEPS, SYNCS};
use daw_core::synthesiser::*;
use daw_core::{Edit, Instrument, TrackId};
use rune_ui::{Color, Drag, El, Phase, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SynthTab {
    #[default]
    Sound,
    Matrix,
    Effects,
    Voicing,
}

impl SynthTab {
    const ALL: [SynthTab; 4] = [SynthTab::Sound, SynthTab::Matrix, SynthTab::Effects, SynthTab::Voicing];

    fn name(self) -> &'static str {
        match self {
            SynthTab::Sound => "Sound",
            SynthTab::Matrix => "Matrix",
            SynthTab::Effects => "Effects",
            SynthTab::Voicing => "Voicing",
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
    pub fn synthesiser(&self, id: TrackId) -> Option<&Synthesiser> {
        match self.project.track(id)?.instrument.as_ref()? {
            Instrument::Synthesiser(s) => Some(s),
            _ => None,
        }
    }

    pub fn change_synth(&mut self, id: TrackId, label: &str, g: Gesture, f: impl FnOnce(&mut Synthesiser)) {
        let Some(mut s) = self.synthesiser(id).cloned() else { return };
        f(&mut s);
        self.gesture(label, Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Box::new(s)))) }, g);
    }

    /// Link `source` to parameter `target`, or select the link already there.
    pub fn synth_connect(&mut self, id: TrackId, source: ModSource, target: u16) {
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
fn dial(syn: &Synthesiser, id: TrackId, index: usize, label: &'static str, color: Color) -> El {
    let p = Synthesiser::params()[index];
    link_dial(syn, id, index as u16, p, syn.get(index).unwrap_or(p.default), label, color, move |x, v| x.set(index, v))
}

/// A dial for matrix target `target`, ringed by the links to it, that takes a dropped source.
#[allow(clippy::too_many_arguments)]
fn link_dial(syn: &Synthesiser, id: TrackId, target: u16, p: Param, value: f32, label: &'static str, color: Color, put: impl Fn(&mut Synthesiser, f32) + Clone + 'static) -> El {
    let norm = p.normalise(value);
    let bipolar = p.min < 0.0 && p.max > 0.0;
    let rings: Vec<&Route> = syn.matrix.iter().filter(|r| r.on && r.target == target).collect();
    let mut sh = arc_in(norm, bipolar, color, if rings.is_empty() { 13.0 } else { 10.5 });
    for r in &rings {
        sh = mod_ring(sh, norm, r.amount, 0.0, r.source.bipolar() || r.bipolar, 14.6, source_color(r.source));
    }
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    let face = col()
        .w(58.0)
        .gap(3.0)
        .py(6.0)
        .center()
        .radius(8.0)
        .hover_fill(fg(0.04))
        .child(text(label).font(TINY).color(FAINT()))
        .child(canvas(sh.view_box(32.0, 32.0)).size(32.0, 32.0))
        .child(text(p.format(value)).font(MONO).color(TEXT()));
    let wheel_put = put.clone();
    let set = move |s: &mut State, v: f64, g: Gesture| s.change_synth(id, label, g, |x| put(x, p.denormalise(v as f32)));
    crate::kit::drag_number(&format!("syn-{}-{target}", id.0), norm as f64, range, face, label, set)
        .on_wheel(move |s: &mut State, e: WheelEvent, _| {
            let to = (norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }).clamp(0.0, 1.0);
            s.change_synth(id, label, Gesture::Step, |x| wheel_put(x, p.denormalise(to)));
            true
        })
        .on_payload_drop_as(move |s: &mut State, d: &SourceDrag, _, _| s.synth_connect(id, d.0, target))
}

fn number(key: String, label: &'static str, value: i32, [min, max, reset]: [i32; 3], color: Color, set: impl Fn(&mut State, i32, Gesture) + 'static) -> El {
    let p = Param { name: label, min: min as f32, max: max as f32, default: reset as f32, unit: Unit::Plain, log: false };
    let norm = p.normalise(value as f32);
    let face = col()
        .w(58.0)
        .gap(3.0)
        .py(6.0)
        .center()
        .radius(8.0)
        .hover_fill(fg(0.04))
        .child(text(label).font(TINY).color(FAINT()))
        .child(canvas(arc_in(norm, min < 0 && max > 0, color, 13.0).view_box(32.0, 32.0)).size(32.0, 32.0))
        .child(text(format!("{value}")).font(MONO).color(TEXT()));
    let range = NumberRange { per_point: 0.08, min: min as f64, max: max as f64, reset: reset as f64 };
    crate::kit::drag_number(&key, value as f64, range, face, label, move |s: &mut State, v, g| set(s, v.round() as i32, g))
}

fn card(key: String, head: El, body: impl IntoIterator<Item = El>) -> El {
    col().key(key).w(CARD_W).gap(8.0).padding(10.0).radius(10.0).fill(fg(0.025)).border(1.0, fg(0.06)).child(head).children(body)
}

type Power = Option<(bool, Color, Box<dyn Fn(&mut State)>)>;

fn head(title: &str, on: Power, rest: impl IntoIterator<Item = El>) -> El {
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

fn pick_audio(s: &mut State, tx: &mut Tx, id: TrackId, o: usize) {
    let options = rune_ui::FileDialogOptions {
        title: format!("Audio for {}", OSC_NAMES[o]),
        directory: s.browser.dir.clone(),
        filters: vec![("Audio".into(), daw_media::AUDIO_EXTENSIONS.iter().map(|e| e.to_string()).collect())],
        ..rune_ui::FileDialogOptions::default()
    };
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            s.media.request(&path);
            s.change_synth(id, "Oscillator audio", Gesture::Step, |x| x.audio[o] = Some(path));
        }
    });
}

fn pick_sfz(s: &mut State, tx: &mut Tx, id: TrackId, o: usize) {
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

fn osc_card(s: &State, syn: &Synthesiser, id: TrackId, o: usize) -> El {
    let osc = syn.oscs[o];
    let c = fxkit::band_color(o);
    let b = OSC_START + o * OSC_PARAMS;
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let mode = picker(&format!("syn-mode-{o}"), &OscMode::ALL, OscMode::name, osc.mode, Some(c), move |s: &mut State, m| set(s, "Oscillator mode", Box::new(move |x| x.mode = m)));
    let audio = syn.audio[o].as_ref().and_then(|p| s.media.get(p)).map(|c| daw_engine::source_audio(&c));
    let file = syn.audio[o].as_ref().map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()));
    let regions = syn.regions[o].len();
    let source = match (&file, osc.mode) {
        (_, OscMode::Multisample) if regions == 0 => row().gap(6.0).center_y().child(fxkit::action(&format!("syn-load-{o}"), "Load SFZ…", "Choose an SFZ instrument for this oscillator to play", 120.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o))).child(text("No instrument").font(SMALL).color(FAINT())),
        (_, OscMode::Multisample) => row()
            .gap(6.0)
            .center_y()
            .child(text(format!("{regions} {}", if regions == 1 { "region" } else { "regions" })).font(SMALL).color(TEXT_2()).grow(1.0).min_w(0.0))
            .child(text_button(&format!("syn-load-{o}"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o)))
            .child(text_button(&format!("syn-unload-{o}"), "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Multisample", Gesture::Step, |x| x.regions[o].clear()))),
        (None, OscMode::Wavetable) => row().gap(6.0).center_y().child(picker(&format!("syn-table-{o}"), &Table::ALL, Table::name, osc.table, None, move |s: &mut State, t| set(s, "Wavetable", Box::new(move |x| x.table = t)))).child(fxkit::action(&format!("syn-load-{o}"), "From audio…", "Cut a wavetable from an audio file by its pitch", 110.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o))),
        (None, _) => row().gap(6.0).center_y().child(fxkit::action(&format!("syn-load-{o}"), "Load audio…", "Choose the audio this oscillator plays", 130.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o))).child(text("No file").font(SMALL).color(FAINT())),
        (Some(name), _) => row()
            .gap(6.0)
            .center_y()
            .child(text(name.clone()).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
            .child(text_button(&format!("syn-load-{o}"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o)))
            .child(text_button(&format!("syn-unload-{o}"), "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Oscillator audio", Gesture::Step, |x| x.audio[o] = None))),
    };
    let shape = match (osc.mode, &audio) {
        (OscMode::Multisample, _) => regions_shape(&syn.regions[o], c, osc.on),
        (OscMode::Wavetable, Some(a)) => daw_dsp::synth::audio::table_from(a).map_or_else(Shape::new, |t| wave_shape(&t, osc.position, c, osc.on)),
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
    let octave = number(format!("syn-oct-{o}"), "Octave", osc.octave as i32, [-4, 4, 0], c, move |s, v, g| s.change_synth(id, "Octave", g, |x| x.oscs[o].octave = v as i8));
    let unison = number(format!("syn-uni-{o}"), "Unison", osc.unison as i32, [1, UNISON as i32, 1], c, move |s, v, g| s.change_synth(id, "Unison", g, |x| x.oscs[o].unison = v as u8));
    let warp = |k: usize| {
        let pick = picker(&format!("syn-warp-{o}-{k}"), &Warp::ALL, Warp::name, osc.warps[k], None, move |s: &mut State, w| set(s, "Warp", Box::new(move |x| x.warps[k] = w)));
        row().gap(4.0).center_y().child(pick).child(dial(syn, id, b + OSC_WARP + k, if k == 0 { "Warp" } else { "Warp 2" }, c))
    };
    let random = toggle(&format!("syn-rand-{o}"), "Random phase", osc.random_phase, c, "Start each note's cycle at a random point", move |s: &mut State| set(s, "Random phase", Box::new(|x| x.random_phase = !x.random_phase)));
    let send = picker(&format!("syn-send-{o}"), &Send::ALL, Send::name, osc.send, None, move |s: &mut State, v| set(s, "Send", Box::new(move |x| x.send = v)));
    let ratio = plain_dial(format!("syn-ratio-{o}"), Param { name: "Ratio", min: 0.125, max: 16.0, default: 1.0, unit: Unit::Plain, log: true }, osc.ratio, c, move |s: &mut State, v, g| s.change_synth(id, "Ratio", g, |x| x.oscs[o].ratio = v));
    let root = number(format!("syn-root-{o}"), "Root", osc.root as i32, [0, 127, 60], c, move |s, v, g| s.change_synth(id, "Root", g, |x| x.oscs[o].root = v as u8));
    let mode_row = match osc.mode {
        OscMode::Wavetable => vec![warp(0).child(dial(syn, id, b + 8, "Phase", c)), warp(1).child(ratio), row().gap(6.0).center_y().child(send).child(random)],
        OscMode::Sample => vec![
            row().gap(0.0).center_y().child(root).child(toggle(&format!("syn-loop-{o}"), "Loop", osc.looped, c, "Start again from the position at the end", move |s: &mut State| set(s, "Loop", Box::new(|x| x.looped = !x.looped)))),
            warp(0).child(ratio),
            row().gap(6.0).center_y().child(send),
        ],
        OscMode::Granular => vec![
            row().gap(0.0).child(dial(syn, id, b + OSC_GRAIN, "Size", c)).child(dial(syn, id, b + OSC_DENSITY, "Density", c)).child(dial(syn, id, b + OSC_SPRAY, "Spray", c)).child(dial(syn, id, b + OSC_GRAIN_PITCH, "Pitch", c)).child(dial(syn, id, b + OSC_SCAN, "Scan", c)),
            row().gap(0.0).center_y().child(root).child(ratio).child(picker(&format!("syn-window-{o}"), &GrainWindow::ALL, GrainWindow::name, osc.window, None, move |s: &mut State, w| set(s, "Grain window", Box::new(move |x| x.window = w)))),
            row().gap(6.0).center_y().child(send),
        ],
        OscMode::Multisample => vec![warp(0).child(ratio), row().gap(6.0).center_y().child(send)],
        OscMode::Spectral => vec![
            row().gap(0.0).child(dial(syn, id, b + OSC_SCAN, "Scan", c)).child(dial(syn, id, b + OSC_SHIFT, "Shift", c)).child(dial(syn, id, b + OSC_LOW, "Low cut", c)).child(dial(syn, id, b + OSC_HIGH, "High cut", c)),
            warp(0).child(ratio),
            row().gap(6.0).center_y().child(send).child(random),
        ],
    };
    let mut body = vec![
        source,
        show,
        row().gap(0.0).child(dial(syn, id, b + OSC_POSITION, "Position", c)).child(dial(syn, id, b + 1, "Level", c)).child(dial(syn, id, b + 2, "Pan", c)).child(octave).child(dial(syn, id, b + OSC_SEMITONES, "Semi", c)),
        row().gap(0.0).child(dial(syn, id, b + OSC_FINE, "Fine", c)).child(unison).child(dial(syn, id, b + 5, "Detune", c)).child(dial(syn, id, b + 6, "Blend", c)).child(dial(syn, id, b + 7, "Width", c)),
    ];
    body.extend(mode_row);
    card(format!("syn-osc-{o}"), head(OSC_NAMES[o], Some((osc.on, c, power)), [mode]), body)
}

fn sources_card(syn: &Synthesiser, id: TrackId) -> El {
    let c = CYAN();
    let sub = syn.sub;
    let noise = syn.noise;
    let sub_power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Sub", Gesture::Step, |x| x.sub.on = !x.sub.on));
    let noise_power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Noise", Gesture::Step, |x| x.noise.on = !x.noise.on));
    let shape = picker("syn-sub-shape", &SubShape::ALL, SubShape::name, sub.shape, Some(c), move |s: &mut State, v| s.change_synth(id, "Sub shape", Gesture::Step, |x| x.sub.shape = v));
    let sub_send = picker("syn-sub-send", &Send::ALL, Send::name, sub.send, None, move |s: &mut State, v| s.change_synth(id, "Send", Gesture::Step, |x| x.sub.send = v));
    let octave = number("syn-sub-oct".into(), "Octave", -(sub.octave as i32), [-2, 0, -1], c, move |s, v, g| s.change_synth(id, "Sub octave", g, |x| x.sub.octave = (-v) as u8));
    let colour = picker("syn-noise-colour", &NoiseColour::ALL, NoiseColour::name, noise.colour, Some(TEAL()), move |s: &mut State, v| s.change_synth(id, "Noise", Gesture::Step, |x| x.noise.colour = v));
    let noise_send = picker("syn-noise-send", &Send::ALL, Send::name, noise.send, None, move |s: &mut State, v| s.change_synth(id, "Send", Gesture::Step, |x| x.noise.send = v));
    card(
        "syn-sources".into(),
        head("Sub", Some((sub.on, c, sub_power)), [shape]),
        [
            row().gap(0.0).center_y().child(octave).child(dial(syn, id, SUB_START, "Level", c)).child(dial(syn, id, SUB_START + 1, "Pan", c)).child(sub_send),
            head("Noise", Some((noise.on, TEAL(), noise_power)), [colour]),
            row().gap(0.0).center_y().child(dial(syn, id, NOISE_START, "Level", TEAL())).child(dial(syn, id, NOISE_START + 1, "Pan", TEAL())).child(noise_send),
        ],
    )
}

fn response_shape(f: &Filter, c: Color) -> Shape {
    let (w, h) = (SHOW_W, SHOW_H);
    let freqs: Vec<f32> = (0..=120).map(|i| fxkit::x_freq(i as f32 / 120.0 * w, w)).collect();
    let gains = daw_dsp::synth::filter_response(f, &freqs);
    let y = |g: f32| (h * 0.55 - 20.0 * g.log10() / 24.0 * h * 0.5).clamp(2.0, h - 2.0);
    let mut sh = Shape::new().rect([0.0, h * 0.55, w, 1.0], fg(0.06));
    for f in [100.0, 1000.0, 10_000.0] {
        sh = sh.rect([fxkit::freq_x(f, w), 0.0, 1.0, h], fg(0.05));
    }
    let line: Vec<[f32; 2]> = freqs.iter().zip(&gains).map(|(fr, g)| [fxkit::freq_x(*fr, w), y(*g)]).collect();
    let sh = fxkit::under(sh, &line, h, c.alpha(if f.on { 0.12 } else { 0.03 }));
    let x = fxkit::freq_x(f.cutoff, w);
    circle(sh.stroke(line, 2.0, if f.on { c } else { fg(0.3) }), [x, y(daw_dsp::synth::filter_response(f, &[f.cutoff])[0])], 4.0, if f.on { TEXT() } else { fg(0.3) })
}

fn filter_card(syn: &Synthesiser, id: TrackId, k: usize) -> El {
    let f = syn.filters[k];
    let c = if k == 0 { VIOLET() } else { AMBER() };
    let b = FILTER_START + k * FILTER_PARAMS;
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| s.change_synth(id, "Filter", Gesture::Step, |x| x.filters[k].on = !x.filters[k].on));
    let kind = picker(&format!("syn-fkind-{k}"), &FilterKind::ALL, FilterKind::name, f.kind, Some(c), move |s: &mut State, v| s.change_synth(id, "Filter type", Gesture::Step, |x| x.filters[k].kind = v));
    let show = well(response_shape(&f, c)).on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        let g = gesture(d);
        let fc = fxkit::x_freq(d.x.clamp(0.0, SHOW_W), SHOW_W);
        let res = (1.0 - d.y / SHOW_H).clamp(0.0, 1.0);
        s.change_synth(id, "Cutoff", g, |x| {
            x.set(b + FILTER_CUTOFF, fc);
            x.set(b + 1, res);
        });
    });
    let clean = toggle(&format!("syn-fclean-{k}"), "Clean", f.clean, c, "Drive the input only, keeping the resonance clean", move |s: &mut State| s.change_synth(id, "Clean drive", Gesture::Step, |x| x.filters[k].clean = !x.filters[k].clean));
    let mut body = vec![
        show,
        row().gap(0.0).child(dial(syn, id, b + FILTER_CUTOFF, "Cutoff", c)).child(dial(syn, id, b + 1, "Resonance", c)).child(dial(syn, id, b + 2, "Drive", c)).child(dial(syn, id, b + 3, "Mix", c)).child(dial(syn, id, b + 4, "Pan", c)),
        row().gap(0.0).center_y().child(dial(syn, id, b + 5, "Key track", c)).child(clean),
    ];
    if k == 1 {
        body.push(picker("syn-routing", &FilterRouting::ALL, FilterRouting::name, syn.routing, None, move |s: &mut State, v| s.change_synth(id, "Filter routing", Gesture::Step, |x| x.routing = v)));
    }
    card(format!("syn-filter-{k}"), head(FILTER_NAMES[k], Some((f.on, c, power)), [kind]), body)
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
    fxkit::under(Shape::new(), &pts, h, c.alpha(0.12)).stroke(pts, 2.0, c)
}

fn env_panel(syn: &Synthesiser, id: TrackId, i: usize) -> Vec<El> {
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
                    .child(curve("rc", "Release curve", e.release_curve, |e, v| e.release_curve = v)),
            ),
    ]
}

fn lfo_panel(s: &State, syn: &Synthesiser, id: TrackId, i: usize) -> Vec<El> {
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
    let sync_names: Vec<&'static str> = std::iter::once("Free").chain(SYNCS.iter().map(|s| s.1)).collect();
    let at = l.lfo.sync.and_then(|b| SYNCS.iter().position(|s| s.0 == b)).map_or(0, |k| k + 1);
    let sync = sync_picker(format!("syn-sync-{i}"), sync_names, at, move |s: &mut State, k| s.change_synth(id, "LFO sync", Gesture::Step, |x| x.lfos[i].lfo.sync = k.checked_sub(1).map(|k| SYNCS[k].0)));
    let mode = picker(&format!("syn-lfo-mode-{i}"), &LfoMode::ALL, LfoMode::name, l.mode, Some(c), move |s: &mut State, v| s.change_synth(id, "LFO mode", Gesture::Step, |x| x.lfos[i].mode = v));
    let chaos = picker(&format!("syn-lfo-chaos-{i}"), &Chaos::ALL, Chaos::name, l.chaos, None, move |s: &mut State, v| s.change_synth(id, "LFO shape", Gesture::Step, |x| x.lfos[i].chaos = v));
    let mut knobs = row().gap(0.0).center_y();
    if l.lfo.sync.is_none() {
        knobs = knobs.child(dial(syn, id, b, "Rate", c));
    }
    knobs = knobs.child(dial(syn, id, b + 1, "Rise", c));
    vec![
        row().gap(6.0).child(steps).child(col().gap(6.0).child(more).child(fewer)),
        col().gap(6.0).child(row().gap(6.0).child(mode).child(chaos)).child(row().gap(6.0).center_y().child(sync).child(knobs)),
    ]
}

fn macro_panel(s: &State, syn: &Synthesiser, id: TrackId) -> Vec<El> {
    let c = TEAL();
    let knobs = (0..MACROS).map(|m| {
        let src = ModSource::Macro(m as u8);
        col().gap(4.0).center().child(dial(syn, id, MACRO_START + m, ["Macro 1", "Macro 2", "Macro 3", "Macro 4", "Macro 5", "Macro 6", "Macro 7", "Macro 8"][m], c)).child(handle(s, src, 58.0))
    });
    vec![row().gap(2.0).children(knobs)]
}

fn modulation(s: &State, syn: &Synthesiser, id: TrackId) -> El {
    let envs = (0..ENVS).map(|i| handle(s, ModSource::Env(i as u8), 52.0));
    let lfos = (0..LFOS).map(|i| handle(s, ModSource::Lfo(i as u8), 52.0));
    let more = [ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Timbre, ModSource::Random].map(|src| handle(s, src, 82.0));
    let sounds = (0..OSCS as u8).map(ModSource::Osc).chain((0..FILTERS as u8).map(ModSource::Filter)).map(|src| handle(s, src, 70.0)).collect::<Vec<_>>();
    let macros = chip("syn-macros", "Macros", matches!(s.synth_source, ModSource::Macro(_)), TEAL(), "Show the macros", 64.0).on_press(|s: &mut State| s.synth_source = ModSource::Macro(0));
    let panel = match s.synth_source {
        ModSource::Env(i) => env_panel(syn, id, i as usize),
        ModSource::Lfo(i) => lfo_panel(s, syn, id, i as usize),
        ModSource::Macro(_) => macro_panel(s, syn, id),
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
        .child(row().gap(12.0).flex_wrap().children(panel))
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

fn matrix(syn: &Synthesiser, id: TrackId) -> El {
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
        let anchor = src_key.clone();
        let source = text_button(&src_key, &format!("{} ▾", r.source.label()), Some(c)).on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(source_menu(false), &anchor, move |s: &mut State, picked, _| {
                if let Some(src) = picked.and_then(|p| p.parse::<usize>().ok()).and_then(|i| ModSource::all().get(i).copied()) {
                    set(s, "Source", Gesture::Step, Box::new(move |r| r.source = src));
                }
            });
        });
        let target_key = format!("syn-route-target-{k}");
        let anchor = target_key.clone();
        let name = syn.target_name(r.target);
        let menu = target_menu(syn, r.target);
        let target = text_button(&target_key, &format!("{name} ▾"), None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(menu.clone(), &anchor, move |s: &mut State, picked, _| {
                if let Some(t) = picked.and_then(|p| p.parse::<u16>().ok()) {
                    set(s, "Target", Gesture::Step, Box::new(move |r| r.target = t));
                }
            });
        });
        let amount = plain_dial(format!("syn-route-amt-{k}"), Param { name: "Amount", min: -1.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false }, r.amount, c, move |s: &mut State, v, g| set(s, "Amount", g, Box::new(move |r| r.amount = v)));
        let curve = plain_dial(format!("syn-route-curve-{k}"), Param { name: "Curve", min: -1.0, max: 1.0, default: 0.0, unit: Unit::Plain, log: false }, r.curve, c, move |s: &mut State, v, g| set(s, "Curve", g, Box::new(move |r| r.curve = v)));
        let aux_key = format!("syn-route-aux-{k}");
        let anchor = aux_key.clone();
        let aux = text_button(&aux_key, &format!("× {} ▾", r.aux.map_or("None".into(), |a| a.label())), None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(source_menu(true), &anchor, move |s: &mut State, picked, _| {
                let Some(p) = picked else { return };
                let aux = p.parse::<usize>().ok().and_then(|i| ModSource::all().get(i).copied());
                set(s, "Scaled by", Gesture::Step, Box::new(move |r| r.aux = aux));
            });
        });
        let bipolar = chip(&format!("syn-route-bi-{k}"), "±", r.bipolar, c, "Swing the source either side of zero", 28.0).on_press(move |s: &mut State| set(s, "Bipolar", Gesture::Step, Box::new(|r| r.bipolar = !r.bipolar)));
        let remove = text_button(&format!("syn-route-del-{k}"), "✕", None).on_press(move |s: &mut State| {
            s.change_synth(id, "Remove link", Gesture::Step, |x| {
                if k < x.matrix.len() {
                    x.matrix.remove(k);
                }
            })
        });
        row().h(64.0).gap(8.0).px(8.0).center_y().radius(8.0).fill(fg(0.025)).child(on).child(row().w(130.0).child(source)).child(text("→").color(FAINT())).child(row().w(190.0).child(target)).child(amount).child(aux).child(curve).child(bipolar).child(el().grow(1.0)).child(remove)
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

fn voicing(s: &State, syn: &Synthesiser, id: TrackId) -> El {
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
        .child(flag("syn-always", "Always glide", v.always_glide, "Glide every note, not only overlapping ones", |v| v.always_glide = !v.always_glide));
    let top = row().key("syn-voicing").gap(12.0).items_start().child(flags).child(polyphony).child(dial(syn, id, GLIDE, "Glide", c)).child(velocity).child(bend).child(dial(syn, id, GAIN, "Gain", c));
    col().gap(10.0).child(top).child(row().gap(10.0).flex_wrap().items_start().child(arp_card(syn, id)).child(keyboard_card(syn, id)).child(ranges_card(syn, id))).child(clips_card(s, syn, id))
}

/// The lowest and highest pitch a clip's grid shows, from the root.
const CLIP_RANGE: [i8; 2] = [-12, 12];
const CLIP_ROW: f32 = 11.0;

fn note_name(pitch: i32) -> String {
    format!("{}{}", Keyboard::ROOTS[pitch.rem_euclid(12) as usize], pitch.div_euclid(12) - 1)
}

fn clip_shape(clip: &Clip, w: f32, cell: f32, color: Color) -> Shape {
    let rows = (CLIP_RANGE[1] - CLIP_RANGE[0] + 1) as f32;
    let h = rows * CLIP_ROW;
    let y = |p: i8| (CLIP_RANGE[1] - p) as f32 * CLIP_ROW;
    let mut sh = Shape::new();
    for p in CLIP_RANGE[0]..=CLIP_RANGE[1] {
        if [1, 3, 6, 8, 10].contains(&p.rem_euclid(12)) {
            sh = sh.rect([0.0, y(p), w, CLIP_ROW], fg(0.025));
        }
    }
    sh = sh.rect([0.0, y(0), w, CLIP_ROW], color.alpha(0.08));
    for s in 0..=clip.steps {
        sh = sh.rect([s as f32 * cell, 0.0, 1.0, h], fg(if s % 4 == 0 { 0.12 } else { 0.04 }));
    }
    for n in &clip.notes {
        if (CLIP_RANGE[0]..=CLIP_RANGE[1]).contains(&n.pitch) {
            let x = n.step as f32 * cell;
            let len = (n.length.max(1) as f32 * cell).min(w - x);
            sh = sh.rect([x + 1.0, y(n.pitch) + 1.0, (len - 2.0).max(2.0), CLIP_ROW - 2.0], color.alpha(0.35 + 0.65 * n.velocity as f32 / 127.0));
        }
    }
    sh
}

fn clips_card(s: &State, syn: &Synthesiser, id: TrackId) -> El {
    let q = &syn.sequencer;
    let c = TEAL();
    let k = s.synth_clip.min(CLIPS - 1);
    let clip = &q.clips[k];
    let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Sequencer)>| s.change_synth(id, label, g, |x| f(&mut x.sequencer));
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| set(s, "Clip sequencer", Gesture::Step, Box::new(|q| q.on = !q.on)));
    let rate = picker("syn-seq-rate", &ARP_RATES, Arp::rate_name, ARP_RATES.into_iter().min_by(|x, y| (x - q.rate).abs().total_cmp(&(y - q.rate).abs())).unwrap_or(0.25), None, move |s: &mut State, r| set(s, "Clip rate", Gesture::Step, Box::new(move |q| q.rate = r)));
    let trigger = number("syn-seq-trigger".into(), "Trigger octave", q.trigger as i32, [-1, 8, 1], c, move |s, n, g| set(s, "Trigger octave", g, Box::new(move |q| q.trigger = n as i8)));
    let root = number("syn-seq-root".into(), "Root", q.root as i32, [0, 127, 60], c, move |s, n, g| set(s, "Clip root", g, Box::new(move |q| q.root = n as u8)));
    let steps = number("syn-seq-steps".into(), "Steps", clip.steps as i32, [1, CLIP_STEPS as i32, 16], c, move |s, n, g| set(s, "Clip steps", g, Box::new(move |q| q.clips[k].steps = n as u8)));
    let base = (q.trigger as i32 + 1) * 12;
    let chips = row().gap(3.0).children((0..CLIPS).map(|j| {
        let label = format!("{}{}", note_name(base + j as i32), if q.clips[j].notes.is_empty() { "" } else { " •" });
        chip(&format!("syn-seq-clip-{j}"), &label, j == k, c, "Show this clip; its key starts it", 50.0).on_press(move |s: &mut State| s.synth_clip = j)
    }));
    let cell = (720.0 / clip.steps.max(1) as f32).clamp(10.0, 40.0);
    let w = cell * clip.steps.max(1) as f32;
    let h = (CLIP_RANGE[1] - CLIP_RANGE[0] + 1) as f32 * CLIP_ROW;
    let grid = canvas(clip_shape(clip, w, cell, c).view_box(w, h))
        .key("syn-seq-grid")
        .size(w, h)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(WELL().alpha(0.9))
        .help("Click to add a note or take one away")
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            if d.phase != rune_ui::Phase::Down {
                return;
            }
            let step = (d.x / cell).floor().max(0.0) as u8;
            let pitch = (CLIP_RANGE[1] as f32 - (d.y / CLIP_ROW).floor()).clamp(CLIP_RANGE[0] as f32, CLIP_RANGE[1] as f32) as i8;
            set(s, "Clip note", Gesture::Step, Box::new(move |q| q.clips[k].toggle(step, pitch, 100)));
        });
    let names = el().w(30.0).h(h).children([CLIP_RANGE[1], 0, CLIP_RANGE[0]].map(|p| {
        let y = (CLIP_RANGE[1] - p) as f32 * CLIP_ROW;
        text(note_name(q.root as i32 + p as i32)).font(TINY).color(if p == 0 { TEXT_2() } else { FAINT() }).absolute(0.0, (y - 1.0).min(h - 12.0))
    }));
    let grid = row().gap(4.0).child(names).child(grid);
    let width = (w + 34.0).max(CLIPS as f32 * 53.0) + 20.0;
    let clear = text_button("syn-seq-clear", "Clear", None).on_press(move |s: &mut State| set(s, "Clear clip", Gesture::Step, Box::new(move |q| q.clips[k].notes.clear())));
    card(
        "syn-seq".into(),
        head("Clip sequencer", Some((q.on, c, power)), [rate]),
        [row().gap(0.0).center_y().child(trigger).child(root).child(text(note_name(q.root as i32)).font(SMALL).color(TEXT_2()).w(40.0)).child(steps).child(clear), chips, grid],
    )
    .w(width)
}

const ARP_RATES: [f32; 8] = [0.125, 1.0 / 6.0, 0.25, 1.0 / 3.0, 0.5, 1.0, 2.0, 4.0];
const ROOTS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

fn root_name(r: u8) -> &'static str {
    Keyboard::ROOTS[r as usize % 12]
}

fn arp_card(syn: &Synthesiser, id: TrackId) -> El {
    let a = syn.arp;
    let c = ORANGE();
    let set = move |s: &mut State, label: &str, g: Gesture, f: Box<dyn FnOnce(&mut Arp)>| s.change_synth(id, label, g, |x| f(&mut x.arp));
    let power: Box<dyn Fn(&mut State)> = Box::new(move |s: &mut State| set(s, "Arpeggiator", Gesture::Step, Box::new(|a| a.on = !a.on)));
    let mode = picker("syn-arp-mode", &ArpMode::ALL, ArpMode::name, a.mode, Some(c), move |s: &mut State, m| set(s, "Arp mode", Gesture::Step, Box::new(move |a| a.mode = m)));
    let rate = picker("syn-arp-rate", &ARP_RATES, Arp::rate_name, ARP_RATES.into_iter().min_by(|x, y| (x - a.rate).abs().total_cmp(&(y - a.rate).abs())).unwrap_or(0.25), None, move |s: &mut State, r| set(s, "Arp rate", Gesture::Step, Box::new(move |a| a.rate = r)));
    let octaves = number("syn-arp-oct".into(), "Octaves", a.octaves as i32, [1, 4, 1], c, move |s, n, g| set(s, "Arp octaves", g, Box::new(move |a| a.octaves = n as u8)));
    let gate = plain_dial("syn-arp-gate".into(), Param { name: "Gate", min: 0.05, max: 1.0, default: 0.6, unit: Unit::Percent, log: false }, a.gate, c, move |s: &mut State, v, g| set(s, "Arp gate", g, Box::new(move |a| a.gate = v)));
    let swing = plain_dial("syn-arp-swing".into(), Param { name: "Swing", min: 0.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false }, a.swing, c, move |s: &mut State, v, g| set(s, "Arp swing", g, Box::new(move |a| a.swing = v)));
    let latch = toggle("syn-arp-latch", "Latch", a.latch, c, "Keep playing the last notes after they're let go", move |s: &mut State| set(s, "Arp latch", Gesture::Step, Box::new(|a| a.latch = !a.latch)));
    card("syn-arp".into(), head("Arpeggiator", Some((a.on, c, power)), [mode]), [row().gap(8.0).center_y().child(rate).child(latch), row().gap(0.0).child(octaves).child(gate).child(swing)])
}

fn keyboard_card(syn: &Synthesiser, id: TrackId) -> El {
    let k = syn.keyboard;
    let c = TEAL();
    let transpose = number("syn-key-transpose".into(), "Transpose", k.transpose as i32, [-24, 24, 0], c, move |s, n, g| s.change_synth(id, "Transpose", g, |x| x.keyboard.transpose = n as i8));
    let root = picker("syn-key-root", &ROOTS, root_name, k.root, None, move |s: &mut State, r| s.change_synth(id, "Root", Gesture::Step, |x| x.keyboard.root = r));
    let scale = picker("syn-key-scale", &Scale::ALL, Scale::name, k.scale, Some(c), move |s: &mut State, v| s.change_synth(id, "Scale", Gesture::Step, |x| x.keyboard.scale = v));
    card("syn-keyboard".into(), head("Keyboard", None, []), [row().gap(8.0).center_y().child(root).child(scale), row().child(transpose)])
}

fn ranges_card(syn: &Synthesiser, id: TrackId) -> El {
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
    fn change_rack(&mut self, id: TrackId, label: &str, g: Gesture, f: impl FnOnce(&mut Effects)) {
        self.change_synth(id, label, g, |x| f(&mut x.effects));
    }

    /// Read an SFZ instrument into oscillator `o`, making it a multisample. Returns how many
    /// regions it has.
    pub fn load_sfz(&mut self, id: TrackId, o: usize, path: &std::path::Path) -> Result<usize, String> {
        if o >= OSCS {
            return Err(format!("the Synthesiser has {OSCS} oscillators, counting from 0"));
        }
        self.synthesiser(id).ok_or("that track's instrument isn't a Synthesiser")?;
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
    pub fn add_rack_fx(&mut self, id: TrackId, k: usize, kind: &str) {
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
    (None, name)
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

fn rack_card(syn: &Synthesiser, id: TrackId, k: usize, chosen: Option<(usize, usize)>) -> El {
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
    let split_row = row().gap(6.0).center_y().child(split_pick).children(cross);
    let feed = (k > 0).then(|| {
        let to_main = syn.effects.to_main[k - 1];
        chip(&format!("syn-rack-feed-{k}"), if to_main { "→ Main" } else { "→ Out" }, to_main, c, "Send this bus through the main rack, or straight out", 64.0)
            .on_press(move |s: &mut State| s.change_rack(id, "Bus output", Gesture::Step, |e| e.to_main[k - 1] = !e.to_main[k - 1]))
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
    let anchor = add_key.clone();
    let add = text_button(&add_key, "+ Add effect", Some(c)).on_press_tx(move |_: &mut State, tx: &mut Tx| {
        let menu = RACK_KINDS.iter().fold(PopupMenu::new(), |m, kind| m.item(PopupItem::new(*kind, *kind)));
        tx.popup_menu(menu, &anchor, move |s: &mut State, picked, _| {
            if let Some(kind) = picked {
                s.add_rack_fx(id, k, kind);
            }
        });
    });
    let empty = rack.is_empty().then(|| text("Nothing here yet".to_string()).font(SMALL).color(FAINT()));
    card(format!("syn-rack-card-{k}"), head(Bus::ALL[k].name(), None, feed), std::iter::once(split_row).chain(rows).chain(empty).chain((rack.len() < RACK_LEN).then_some(add)))
}

fn effects(s: &State, syn: &Synthesiser, id: TrackId) -> El {
    let outs = row().gap(12.0).center_y().children(Effects::OUTS.iter().enumerate().map(|(j, name)| {
        let disabled = j == 0 && syn.routing == FilterRouting::Serial;
        let pick = picker(&format!("syn-out-{j}"), &Bus::ALL, Bus::name, syn.effects.outs[j], Some(RACK_COLORS[syn.effects.outs[j] as usize]()), move |s: &mut State, b| s.change_rack(id, "Output", Gesture::Step, |e| e.outs[j] = b));
        let label = if disabled { format!("{name} (into B)") } else { name.to_string() };
        row().gap(6.0).center_y().child(text(label).font(SMALL).color(if disabled { FAINT() } else { TEXT_2() })).child(pick)
    }));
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
                    row().gap(6.0).center_y().child(text(st.name).font(SMALL).color(TEXT_2())).child(fxkit::choices(&key, st.options, st.at, None, put))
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

pub fn view(s: &State, id: TrackId, syn: &Synthesiser) -> El {
    let tabs = row().gap(4.0).children(SynthTab::ALL.map(|t| chip(&format!("syn-tab-{}", t.name()), t.name(), s.synth_tab == t, CYAN(), t.name(), 76.0).on_press(move |s: &mut State| s.synth_tab = t)));
    let body = match s.synth_tab {
        SynthTab::Sound => col()
            .gap(10.0)
            .child(row().gap(10.0).flex_wrap().children((0..OSCS).map(|o| osc_card(s, syn, id, o))))
            .child(row().gap(10.0).flex_wrap().child(sources_card(syn, id)).children((0..FILTERS).map(|k| filter_card(syn, id, k))))
            .child(modulation(s, syn, id)),
        SynthTab::Matrix => col().gap(10.0).child(matrix(syn, id)).child(modulation(s, syn, id)),
        SynthTab::Effects => col().gap(10.0).child(effects(s, syn, id)).child(modulation(s, syn, id)),
        SynthTab::Voicing => voicing(s, syn, id),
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
        let id = s.project.tracks[1].id;
        s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Default::default()))) });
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
        let id = s.project.tracks[1].id;
        s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Default::default()))) });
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
        let id = s.project.tracks[1].id;
        s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Default::default()))) });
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
