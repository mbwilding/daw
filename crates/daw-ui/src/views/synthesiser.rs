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
    Voicing,
}

impl SynthTab {
    const ALL: [SynthTab; 3] = [SynthTab::Sound, SynthTab::Matrix, SynthTab::Voicing];

    fn name(self) -> &'static str {
        match self {
            SynthTab::Sound => "Sound",
            SynthTab::Matrix => "Matrix",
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
    pub fn synth_connect(&mut self, id: TrackId, source: ModSource, target: usize) {
        if self.synthesiser(id).is_some_and(|s| s.matrix.iter().any(|r| r.source == source && r.target as usize == target)) {
            return;
        }
        self.change_synth(id, "Modulate", Gesture::Step, |s| {
            s.connect(source, target as u16, DRAG_AMOUNT);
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
    let value = syn.get(index).unwrap_or(p.default);
    let norm = p.normalise(value);
    let bipolar = p.min < 0.0 && p.max > 0.0;
    let rings: Vec<&Route> = syn.matrix.iter().filter(|r| r.on && r.target as usize == index).collect();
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
    let set = move |s: &mut State, v: f64, g: Gesture| s.change_synth(id, label, g, |x| x.set(index, p.denormalise(v as f32)));
    crate::kit::drag_number(&format!("syn-{}-{index}", id.0), norm as f64, range, face, label, set)
        .on_wheel(move |s: &mut State, e: WheelEvent, _| {
            let to = (norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }).clamp(0.0, 1.0);
            s.change_synth(id, label, Gesture::Step, |x| x.set(index, p.denormalise(to)));
            true
        })
        .on_payload_drop_as(move |s: &mut State, d: &SourceDrag, _, _| s.synth_connect(id, d.0, index))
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

fn osc_card(s: &State, syn: &Synthesiser, id: TrackId, o: usize) -> El {
    let osc = syn.oscs[o];
    let c = fxkit::band_color(o);
    let b = OSC_START + o * OSC_PARAMS;
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let mode = picker(&format!("syn-mode-{o}"), &OscMode::ALL, OscMode::name, osc.mode, Some(c), move |s: &mut State, m| set(s, "Oscillator mode", Box::new(move |x| x.mode = m)));
    let audio = syn.audio[o].as_ref().and_then(|p| s.media.get(p)).map(|c| daw_engine::source_audio(&c));
    let file = syn.audio[o].as_ref().map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()));
    let source = match (&file, osc.mode) {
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
    let root = number(format!("syn-root-{o}"), "Root", osc.root as i32, [0, 127, 60], c, move |s, v, g| s.change_synth(id, "Root", g, |x| x.oscs[o].root = v as u8));
    let mode_row = match osc.mode {
        OscMode::Wavetable => vec![warp(0).child(dial(syn, id, b + 8, "Phase", c)), warp(1), row().gap(6.0).center_y().child(send).child(random)],
        OscMode::Sample => vec![
            row().gap(0.0).center_y().child(root).child(toggle(&format!("syn-loop-{o}"), "Loop", osc.looped, c, "Start again from the position at the end", move |s: &mut State| set(s, "Loop", Box::new(|x| x.looped = !x.looped)))),
            warp(0),
            row().gap(6.0).center_y().child(send),
        ],
        OscMode::Granular => vec![
            row().gap(0.0).child(dial(syn, id, b + OSC_GRAIN, "Size", c)).child(dial(syn, id, b + OSC_DENSITY, "Density", c)).child(dial(syn, id, b + OSC_SPRAY, "Spray", c)).child(dial(syn, id, b + OSC_GRAIN_PITCH, "Pitch", c)).child(dial(syn, id, b + OSC_SCAN, "Scan", c)),
            row().gap(0.0).center_y().child(root).child(picker(&format!("syn-window-{o}"), &GrainWindow::ALL, GrainWindow::name, osc.window, None, move |s: &mut State, w| set(s, "Grain window", Box::new(move |x| x.window = w)))),
            row().gap(6.0).center_y().child(send),
        ],
        OscMode::Spectral => vec![
            row().gap(0.0).child(dial(syn, id, b + OSC_SCAN, "Scan", c)).child(dial(syn, id, b + OSC_SHIFT, "Shift", c)).child(dial(syn, id, b + OSC_LOW, "Low cut", c)).child(dial(syn, id, b + OSC_HIGH, "High cut", c)),
            warp(0),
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
    let macros = chip("syn-macros", "Macros", matches!(s.synth_source, ModSource::Macro(_)), TEAL(), "Show the macros", 64.0).on_press(|s: &mut State| s.synth_source = ModSource::Macro(0));
    let panel = match s.synth_source {
        ModSource::Env(i) => env_panel(syn, id, i as usize),
        ModSource::Lfo(i) => lfo_panel(s, syn, id, i as usize),
        ModSource::Macro(_) => macro_panel(s, syn, id),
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
        .child(row().gap(4.0).flex_wrap().children(more))
        .child(row().gap(12.0).flex_wrap().children(panel))
}

fn source_menu(none: bool) -> PopupMenu {
    let base = if none { PopupMenu::new().item(PopupItem::new("none", "None")) } else { PopupMenu::new() };
    ModSource::all().iter().enumerate().fold(base, |m, (k, src)| m.item(PopupItem::new(format!("{k}"), src.label())))
}

fn target_menu(current: u16) -> PopupMenu {
    Synthesiser::params().iter().enumerate().fold(PopupMenu::new(), |m, (k, p)| m.item(PopupItem::new(format!("{k}"), p.name).checked(k == current as usize)))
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
        let name = Synthesiser::params().get(r.target as usize).map_or("?", |p| p.name);
        let target = text_button(&target_key, &format!("{name} ▾"), None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(target_menu(r.target), &anchor, move |s: &mut State, picked, _| {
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

fn voicing(syn: &Synthesiser, id: TrackId) -> El {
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
    row().key("syn-voicing").gap(12.0).items_start().child(flags).child(polyphony).child(dial(syn, id, GLIDE, "Glide", c)).child(velocity).child(bend).child(dial(syn, id, GAIN, "Gain", c))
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
        SynthTab::Voicing => voicing(syn, id),
    };
    col().gap(10.0).min_w(0.0).child(tabs).child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_dropped_on_a_dial_links_once_and_undoes_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[1].id;
        s.edit("Instrument", Edit::SetInstrument { id, instrument: Some(Box::new(Instrument::Synthesiser(Default::default()))) });
        let before = s.synthesiser(id).unwrap().matrix.len();
        s.synth_connect(id, ModSource::Lfo(2), OSC_START + OSC_POSITION);
        s.synth_connect(id, ModSource::Lfo(2), OSC_START + OSC_POSITION);
        let m = &s.synthesiser(id).unwrap().matrix;
        assert_eq!(m.len(), before + 1);
        assert_eq!(m.last().unwrap().amount, DRAG_AMOUNT);
        s.undo();
        assert_eq!(s.synthesiser(id).unwrap().matrix.len(), before);
        let _ = view(&s, id, s.synthesiser(id).unwrap());
    }
}
