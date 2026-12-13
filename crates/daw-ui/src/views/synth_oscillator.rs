//! The Synthesizer's oscillators: a tall panel each, side by side, its picture on top and its
//! controls grouped under it, a panel to add another, and every setting of the one picked.

use super::fx_kit::{self, circle, picker, picker_w};
use super::instrument::Inst;
use super::synthesizer::{Power, dial, dials, field, flag, gesture, head, number, out_row, panel_card, param, well_at};
use crate::app::State;
use crate::kit::{Gesture, chip, ghost_button, icon, on_menu, text_button};
use crate::theme::*;
use daw_core::fx::{Param, Unit};
use daw_core::synthesizer::*;
use rune_ui::{Color, Drag, El, PopupItem, PopupMenu, Shape, Tx, col, row, text};

/// How wide an oscillator's panel is.
pub const PANEL_W: f32 = 336.0;
const SHOW_W: f32 = PANEL_W - 20.0;
const SHOW_H: f32 = 112.0;
const LABEL_W: f32 = 40.0;
const PICK_W: f32 = 98.0;
const MODE_W: f32 = 116.0;

impl State {
    /// Add an oscillator in the first empty slot, as one undo step. Returns the slot.
    pub fn add_synth_osc(&mut self, id: Inst) -> Option<usize> {
        let o = self.synthesizer(id)?.oscs.free()?;
        self.change_synth(id, "Add oscillator", Gesture::Step, |x| {
            x.add_osc();
        });
        Some(o)
    }

    /// Take out oscillator `o` with whatever pointed at it, as one undo step.
    pub fn remove_synth_osc(&mut self, id: Inst, o: usize) -> bool {
        if !self.synthesizer(id).is_some_and(|x| x.oscs.has(o)) {
            return false;
        }
        self.change_synth(id, "Remove oscillator", Gesture::Step, |x| {
            x.remove_osc(o);
        });
        if self.wt_editor.as_ref().is_some_and(|e| e.at == id && e.osc == o) {
            self.wt_editor = None;
        }
        if self.synth_source == ModSource::Osc(o as u8) {
            self.synth_source = ModSource::Env(1);
        }
        if self.synth_osc_focus == Some(o) {
            self.synth_osc_focus = None;
        }
        true
    }

    /// Copy oscillator `o` into the first empty slot, as one undo step. Returns the slot.
    pub fn duplicate_synth_osc(&mut self, id: Inst, o: usize) -> Option<usize> {
        let to = self.synthesizer(id).filter(|x| x.oscs.has(o))?.oscs.free()?;
        self.change_synth(id, "Duplicate oscillator", Gesture::Step, |x| {
            x.duplicate_osc(o);
        });
        Some(to)
    }
}

/// Which of the picked oscillator's settings show in full.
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

fn wave_shape(table: &daw_dsp::synth::Wavetable, position: f32, color: Color, on: bool, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new().rect([0.0, h * 0.6, w, 1.0], fg(0.06));
    let line = |pos: f32| -> Vec<[f32; 2]> {
        let (dx, dy) = (pos * w * 0.16, pos * h * 0.26);
        table.shape(pos, 96).iter().enumerate().map(|(i, v)| [10.0 + dx + i as f32 / 95.0 * (w * 0.78), h * 0.64 - dy - v * h * 0.27]).collect()
    };
    for k in (0..10).rev() {
        sh = sh.stroke(line(k as f32 / 9.0), 1.0, fg(0.07));
    }
    sh.stroke(line(position), 2.0, if on { color } else { fg(0.3) })
}

/// The file's waveform, its read point and, for grains, how long each is.
fn audio_shape(a: &daw_dsp::synth::SourceAudio, osc: &Osc, color: Color, [w, h]: [f32; 2]) -> Shape {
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

/// Each region as a block across the keys it plays, as high as its velocities, its root marked.
fn regions_shape(regions: &[Region], color: Color, on: bool, [w, h]: [f32; 2]) -> Shape {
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

fn pick_audio(s: &mut State, tx: &mut Tx, id: Inst, o: usize) {
    let options = s.audio_file_options(format!("Audio for {}", OSC_NAMES[o]));
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            s.media.request(&path);
            s.change_synth(id, "Oscillator audio", Gesture::Step, |x| {
                x.oscs.audio[o] = Some(path);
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

/// A row of a panel: a small name, then its controls.
fn section(name: &str, items: impl IntoIterator<Item = El>) -> El {
    row().gap(0.0).center_y().child(text(name.to_uppercase()).font(TINY).color(FAINT()).w(LABEL_W)).child(row().gap(4.0).center_y().children(items))
}

/// What the oscillator plays: its table or file, and what loads or edits it.
fn source_row(s: &State, syn: &Synthesizer, id: Inst, o: usize) -> El {
    let osc = syn.oscs[o];
    let key = |k: &str| format!("syn-{k}-{o}");
    let file = syn.oscs.audio[o].as_ref().map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()));
    let regions = syn.oscs.regions[o].len();
    let _ = s;
    match (&file, osc.mode) {
        (_, OscMode::Multisample) if regions == 0 => row().gap(6.0).center_y().child(fx_kit::action(&key("load"), "Load SFZ…", "Choose an SFZ instrument for this oscillator to play", 110.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o))).child(text("No instrument").font(SMALL).color(FAINT())),
        (_, OscMode::Multisample) => row()
            .gap(6.0)
            .center_y()
            .child(text(format!("{regions} {}", if regions == 1 { "region" } else { "regions" })).font(SMALL).color(TEXT_2()).grow(1.0).min_w(0.0))
            .child(text_button(&key("load"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_sfz(s, tx, id, o)))
            .child(text_button(&key("unload"), "✕", None).on_press(move |s: &mut State| s.change_synth(id, "Multisample", Gesture::Step, |x| x.oscs.regions[o].clear()))),
        (None, OscMode::Wavetable) => row()
            .gap(6.0)
            .center_y()
            .child(picker_w(&key("table"), &Table::ALL, Table::name, osc.table, None, 128.0, move |s: &mut State, t| s.change_synth(id, "Wavetable", Gesture::Step, |x| x.oscs[o].table = t)))
            .child(fx_kit::action(&key("load"), "Audio…", "Cut a wavetable from an audio file by its pitch", 70.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o)))
            .child(fx_kit::action(&key("edit"), "Edit…", "Draw, reshape and import this table's frames", 60.0).on_press(move |s: &mut State| s.open_table_editor(id, o))),
        (None, _) => row().gap(6.0).center_y().child(fx_kit::action(&key("load"), "Load audio…", "Choose the audio this oscillator plays", 110.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o))).child(text("No file").font(SMALL).color(FAINT())),
        (Some(name), _) => row()
            .gap(6.0)
            .center_y()
            .child(text(name.clone()).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
            .child(text_button(&key("load"), "Change…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_audio(s, tx, id, o)))
            .children((osc.mode == OscMode::Wavetable).then(|| text_button(&key("edit"), "Edit…", None).on_press(move |s: &mut State| s.open_table_editor(id, o))))
            .child(text_button(&key("unload"), "✕", None).on_press(move |s: &mut State| {
                s.change_synth(id, "Oscillator audio", Gesture::Step, |x| {
                    x.oscs.audio[o] = None;
                    x.oscs[o].cycle = None
                })
            })),
    }
}

/// The oscillator's picture: its table, file or regions. Drag across it to move the position.
fn display(s: &State, syn: &Synthesizer, id: Inst, o: usize, c: Color) -> El {
    let osc = syn.oscs[o];
    let size = [SHOW_W, SHOW_H];
    let audio = syn.oscs.audio[o].as_ref().and_then(|p| s.media.get(p)).map(|c| daw_engine::source_audio(&c));
    let shape = match (osc.mode, &audio) {
        (OscMode::Multisample, _) => regions_shape(&syn.oscs.regions[o], c, osc.on, size),
        (OscMode::Wavetable, Some(a)) => daw_dsp::synth::audio::wavetable_of(a, osc.cycle).map_or_else(Shape::new, |t| wave_shape(&t, osc.position, c, osc.on, size)),
        (OscMode::Wavetable, None) => wave_shape(&daw_dsp::synth::wavetable(osc.table), osc.position, c, osc.on, size),
        (_, Some(a)) => audio_shape(a, &osc, c, size),
        (_, None) => Shape::new(),
    };
    let tag = format!("{} · {:.0}%", if osc.mode == OscMode::Wavetable { "Position" } else { "Start" }, osc.position * 100.0);
    let shape = circle(shape, [SHOW_W - 10.0, 10.0], 3.0, if osc.on { c } else { fg(0.2) });
    let b = osc_param(o, 0);
    rune_ui::el()
        .key(format!("syn-show-{o}"))
        .size(SHOW_W, SHOW_H)
        .child(well_at(shape, SHOW_W, SHOW_H).help("Drag across to move through the table or file").on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let g = gesture(d);
            let to = (d.x / SHOW_W).clamp(0.0, 1.0);
            s.change_synth(id, "Position", g, |x| x.set(b + OSC_POSITION, to));
        }))
        .children((osc.mode != OscMode::Multisample).then(|| text(tag).font(TINY).color(FAINT()).absolute(8.0, SHOW_H - 16.0)))
}

fn osc_menu(syn: Option<&Synthesizer>, o: usize, focus: bool) -> PopupMenu {
    let room = syn.is_some_and(|x| x.oscs.free().is_some());
    let table = syn.is_some_and(|x| x.oscs[o].mode == OscMode::Wavetable);
    PopupMenu::new()
        .item(PopupItem::new("duplicate", "Duplicate").enabled(room))
        .item(PopupItem::new("remove", "Remove"))
        .separator()
        .item(PopupItem::new("edit", "Edit table…").enabled(table))
        .item(PopupItem::new("more", "Show every setting").checked(focus))
}

/// Oscillator `o`'s panel.
pub fn panel(s: &State, syn: &Synthesizer, id: Inst, o: usize) -> El {
    let osc = syn.oscs[o];
    let c = fx_kit::band_color(o);
    let b = osc_param(o, 0);
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let key = |k: &str| format!("syn-{k}-{o}");
    let focus = s.synth_osc_focus == Some(o);
    let mode = picker_w(&key("mode"), &OscMode::ALL, OscMode::name, osc.mode, Some(c), MODE_W, move |s: &mut State, m| set(s, "Oscillator mode", Box::new(move |x| x.mode = m)));
    let more = chip(&key("more"), "More", focus, c, "Show every setting of this oscillator under the panels", 44.0).on_press(move |s: &mut State| s.synth_osc_focus = if s.synth_osc_focus == Some(o) { None } else { Some(o) });
    let menu_key = key("menu");
    let menu = on_menu(ghost_button(&menu_key, icon::MENU, 24.0, format!("{} menu", OSC_NAMES[o])), menu_key, move |s: &State| osc_menu(s.synthesizer(id), o, s.synth_osc_focus == Some(o)), move |s: &mut State, p| match p {
        "duplicate" => {
            s.duplicate_synth_osc(id, o);
        }
        "remove" => {
            s.remove_synth_osc(id, o);
        }
        "edit" => s.open_table_editor(id, o),
        "more" => s.synth_osc_focus = if s.synth_osc_focus == Some(o) { None } else { Some(o) },
        _ => {}
    });
    let power: Power = Some((osc.on, c, Box::new(move |s: &mut State| set(s, "Oscillator", Box::new(|x| x.on = !x.on)))));
    let octave = number(key("oct"), "Octave", osc.octave as i32, [-4, 4, 0], c, move |s, v, g| s.change_synth(id, "Octave", g, |x| x.oscs[o].octave = v as i8));
    let pitch = match osc.pitch_mode {
        PitchMode::Semitones => dial(syn, id, b + OSC_SEMITONES, "Semi", c),
        PitchMode::Harmonics => number(key("harm"), "Harmonic", osc.harmonic as i32, [1, 64, 1], c, move |s, v, g| s.change_synth(id, "Harmonic", g, |x| x.oscs[o].harmonic = v as u8)),
        PitchMode::Ratio => field(id, key("ratio"), Param { log: true, ..param("Ratio", 0.0625, 16.0, 1.0, Unit::Plain) }, osc.ratio, c, move |x, v| x.oscs[o].ratio = v),
    };
    let voices = number(key("uni"), "Voices", osc.unison as i32, [1, UNISON as i32, 1], c, move |s, v, g| s.change_synth(id, "Unison", g, |x| x.oscs[o].unison = v as u8));
    let warp = |k: usize| picker_w(&format!("syn-warp-{o}-{k}"), &Warp::ALL, Warp::name, osc.warps[k], None, PICK_W, move |s: &mut State, w| set(s, "Warp", Box::new(move |x| x.warps[k] = w)));
    let out = picker_w(&key("out"), &Out::ALL, Out::name, osc.out, None, PICK_W, move |s: &mut State, v| set(s, "Output", Box::new(move |x| x.out = v)));
    let balance = (osc.out == Out::Filter).then(|| dial(syn, id, b + OSC_BALANCE, "A · B", c));
    let start = if osc.mode == OscMode::Wavetable { "Wave" } else { "Start" };
    let body = [
        source_row(s, syn, id, o),
        display(s, syn, id, o, c),
        col()
            .gap(4.0)
            .child(section("Pitch", [octave, pitch, dial(syn, id, b + OSC_FINE, "Fine", c), dial(syn, id, b + OSC_COARSE, "Coarse", c)]))
            .child(section("Unison", [voices, dial(syn, id, b + OSC_DETUNE, "Detune", c), dial(syn, id, b + OSC_BLEND, "Blend", c), dial(syn, id, b + OSC_WIDTH, "Width", c)]))
            .child(section(start, [dial(syn, id, b + OSC_POSITION, if start == "Wave" { "Position" } else { "Start" }, c), dial(syn, id, b + OSC_PHASE, "Phase", c), dial(syn, id, b + OSC_RANDOM_PHASE, "Random", c)]))
            .child(section("Warp", [col().gap(6.0).child(warp(0)).child(warp(1)), dial(syn, id, b + OSC_WARP, "Warp", c), dial(syn, id, b + OSC_WARP2, "Warp 2", c)]))
            .child(section("Out", [dial(syn, id, b + OSC_LEVEL, "Level", c), dial(syn, id, b + OSC_PAN, "Pan", c)].into_iter().chain(balance).chain([out]))),
    ];
    panel_card(format!("syn-osc-{o}"), PANEL_W, head(OSC_NAMES[o], power, [mode, more, menu]), body).border(1.0, if focus { c.alpha(0.5) } else { fg(0.06) })
}

/// The panel at the end of the row that adds an oscillator.
pub fn add_panel(id: Inst, count: usize) -> El {
    col()
        .key("syn-osc-add")
        .w(76.0)
        .self_stretch()
        .min_h(160.0)
        .center()
        .gap(8.0)
        .radius(10.0)
        .fill(fg(0.015))
        .border(1.0, fg(0.08))
        .hover_fill(fg(0.05))
        .role("button")
        .focusable(true)
        .label("Add oscillator")
        .help("Add an oscillator, up to eight")
        .child(icon::PLUS.el(22.0, TEXT_2()))
        .child(text("Add").font(SMALL).color(TEXT_2()))
        .child(text(format!("{count} of {OSCS}")).font(TINY).color(FAINT()))
        .on_press(move |s: &mut State| {
            s.add_synth_osc(id);
        })
}

/// What another oscillator reads in ratio mode: the note, or one of the others there are.
fn ratio_of(syn: &Synthesizer, id: Inst, o: usize) -> El {
    let key = format!("syn-ratio-of-{o}");
    let name = syn.oscs[o].ratio_of.map_or("Note", |k| OSC_NAMES[k as usize]);
    let menu = move |s: &State| {
        let now = s.synthesizer(id).and_then(|x| x.oscs[o].ratio_of);
        let others: Vec<usize> = s.synthesizer(id).map(|x| x.oscs.slots().filter(|&k| k != o).collect()).unwrap_or_default();
        others.into_iter().fold(PopupMenu::new().item(PopupItem::new("note", "Note").checked(now.is_none())), |m, k| m.item(PopupItem::new(k.to_string(), OSC_NAMES[k]).checked(now == Some(k as u8))))
    };
    fx_kit::dropdown_w(&key, PICK_W, name, None, menu, move |s: &mut State, p| {
        let v = p.parse::<u8>().ok();
        s.change_synth(id, "Ratio of", Gesture::Step, |x| x.oscs[o].ratio_of = v);
    })
}

/// Every setting of oscillator `o` the panel leaves out, a page at a time.
pub fn details(s: &State, syn: &Synthesizer, id: Inst, o: usize) -> El {
    let osc = syn.oscs[o];
    let c = fx_kit::band_color(o);
    let b = osc_param(o, 0);
    let set = move |s: &mut State, label: &str, f: Box<dyn FnOnce(&mut Osc)>| s.change_synth(id, label, Gesture::Step, |x| f(&mut x.oscs[o]));
    let key = |k: &str| format!("syn-{k}-{o}");
    let ofield = |k: &str, p: Param, v: f32, put: fn(&mut Osc, f32)| field(id, key(k), p, v, c, move |x, v| put(&mut x.oscs[o], v));
    let oflag = |k: &str, label: &'static str, on: bool, help: &'static str, flip: fn(&mut Osc)| flag(id, key(k), label, on, c, help, move |x| flip(&mut x.oscs[o]));
    let pages = row().gap(3.0).children(OscPage::ALL.map(|p| chip(&format!("syn-page-{}-{o}", p.name()), p.name(), s.synth_osc_page == p, c, p.name(), 56.0).on_press(move |s: &mut State| s.synth_osc_page = p)));
    let close = text_button(&key("details-close"), "✕", None).on_press(|s: &mut State| s.synth_osc_focus = None);
    let audio_mode = osc.mode != OscMode::Wavetable;
    let page: Vec<El> = match s.synth_osc_page {
        OscPage::Pitch => {
            let pitch_mode = picker(&key("pmode"), &PitchMode::ALL, PitchMode::name, osc.pitch_mode, None, move |s: &mut State, v| set(s, "Pitch mode", Box::new(move |x| x.pitch_mode = v)));
            let of = (osc.pitch_mode == PitchMode::Ratio).then(|| ratio_of(syn, id, o));
            let memory = picker(&key("memory"), &PhaseMemory::ALL, PhaseMemory::name, osc.phase_memory, None, move |s: &mut State, v| set(s, "Phase memory", Box::new(move |x| x.phase_memory = v)));
            vec![
                dials([pitch_mode].into_iter().chain(of)),
                dials([memory]),
                dials([
                    oflag("track", "Key track", osc.track_pitch, "Follow the note; off, it holds one pitch", |x| x.track_pitch = !x.track_pitch),
                    oflag("bend", "Bend", osc.track_bend, "Follow the pitch wheel", |x| x.track_bend = !x.track_bend),
                    oflag("legato", "Restart", osc.phase_legato, "Legato notes and stolen voices start their cycles again", |x| x.phase_legato = !x.phase_legato),
                    oflag("smooth", "Smooth", osc.smooth, "Glide between a table's shapes instead of stepping", |x| x.smooth = !x.smooth),
                ]),
            ]
        }
        OscPage::Unison => {
            let umode = picker(&key("umode"), &UnisonMode::ALL, UnisonMode::name, osc.unison_mode, None, move |s: &mut State, v| set(s, "Unison mode", Box::new(move |x| x.unison_mode = v)));
            let stack = picker(&key("stack"), &Stack::ALL, Stack::name, osc.stack, None, move |s: &mut State, v| set(s, "Stack", Box::new(move |x| x.stack = v)));
            let mut v = vec![
                dials([umode, stack, ofield("range", param("Range", 0.0, 48.0, 1.0, Unit::Plain), osc.range, |x, v| x.range = v)]),
                dials([dial(syn, id, b + OSC_SPREAD_POSITION, "Position", c), dial(syn, id, b + OSC_SPREAD_WARP, "Warp", c), dial(syn, id, b + OSC_SPREAD_WARP2, "Warp 2", c)]),
            ];
            if audio_mode {
                let spawn = (osc.mode == OscMode::Granular).then(|| picker(&key("spawn"), &Spawn::ALL, Spawn::name, osc.spawn, None, move |s: &mut State, v| set(s, "Spawn", Box::new(move |x| x.spawn = v))));
                v.push(dials([dial(syn, id, b + OSC_UNISON_START, "Start", c), dial(syn, id, b + OSC_UNISON_SPAN, "Span", c)].into_iter().chain(spawn)));
            }
            v
        }
        OscPage::Warp => {
            let oscs = &syn.oscs;
            let warp = |k: usize| {
                let w = osc.warps[k];
                let src = w.has_source().then(|| {
                    let choices = WarpSource::choices(oscs, o, w == Warp::Pd);
                    let at = choices.iter().position(|v| *v == osc.warp_sources[k]);
                    let src_key = format!("syn-wsrc-{o}-{k}");
                    let menu = move |s: &State| {
                        let Some(x) = s.synthesizer(id) else { return PopupMenu::new() };
                        WarpSource::choices(&x.oscs, o, w == Warp::Pd).iter().enumerate().fold(PopupMenu::new(), |m, (i, v)| m.item(PopupItem::new(format!("{i}"), v.name()).checked(Some(i) == at)))
                    };
                    on_menu(text_button(&src_key, &format!("From {} ▾", osc.warp_sources[k].name()), None), src_key, menu, move |s: &mut State, p| {
                        let v = s.synthesizer(id).and_then(|x| p.parse::<usize>().ok().and_then(|i| WarpSource::choices(&x.oscs, o, w == Warp::Pd).get(i).copied()));
                        if let Some(v) = v {
                            set(s, "Warp source", Box::new(move |x| x.warp_sources[k] = v));
                        }
                    })
                });
                let fm = (w == Warp::Fm).then(|| picker(&format!("syn-fm-{o}-{k}"), &FmKind::ALL, FmKind::name, osc.fm_kinds[k], None, move |s: &mut State, v| set(s, "FM type", Box::new(move |x| x.fm_kinds[k] = v))));
                let name = text(if k == 0 { "Warp" } else { "Warp 2" }).font(SMALL).color(TEXT_2()).w(52.0);
                row().gap(6.0).center_y().child(name).child(text(w.name()).font(SMALL).color(TEXT()).w(110.0)).children(src).children(fm)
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
            vec![col().gap(6.0).child(warp(0)).child(warp(1)), row().child(swap)]
        }
        OscPage::Mode => mode_page(syn, id, o, c),
        OscPage::Out => vec![
            out_row(syn, id, &key("route"), osc.out, osc.env, [b + OSC_BALANCE, b + OSC_BUS1], c, move |x, v| x.oscs[o].out = v, move |x| x.oscs[o].env = !x.oscs[o].env),
            dials([
                oflag("fold", "Fold keys", osc.fold, "Notes outside its keys fold into them instead of staying silent", |x| x.fold = !x.fold),
                oflag("feeds", "Feeds warps", osc.feeds_warps, "Outside its keys it's silent but still feeds other oscillators' warps", |x| x.feeds_warps = !x.feeds_warps),
            ]),
        ],
    };
    let title = format!("{} · {}", OSC_NAMES[o], osc.mode.name());
    col()
        .key("syn-osc-details")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .fill(fg(0.025))
        .border(1.0, c.alpha(0.35))
        .child(head(&title, None, [pages, close]))
        .child(row().gap(16.0).items_start().flex_wrap().children(page))
}

/// The settings only an oscillator's mode has.
fn mode_page(syn: &Synthesizer, id: Inst, o: usize, c: Color) -> Vec<El> {
    let osc = syn.oscs[o];
    let b = osc_param(o, 0);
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
    match osc.mode {
        OscMode::Wavetable => vec![text("Drag across the picture to move through the table. Load audio to cut a table from it, or Edit to draw one.").font(SMALL).color(FAINT()).wrap()],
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
                oflag("norm", "Normalize", osc.normalize, "Raise the sample to full level", |x| x.normalize = !x.normalize),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn synth() -> (State, Inst) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[1].id;
        s.add_instrument(track, "Synthesizer");
        let id = Inst { track, slot: s.chain(Some(track)).len() - 1 };
        (s, id)
    }

    #[test]
    fn adding_duplicating_and_removing_an_oscillator_are_each_one_undo_step() {
        let (mut s, id) = synth();
        assert_eq!(s.synthesizer(id).unwrap().oscs.count(), 1);
        assert_eq!(s.add_synth_osc(id), Some(1));
        assert_eq!(s.history.undo_label(), Some("Add oscillator"));
        let position = |o: usize| osc_param(o, OSC_POSITION) as u16;
        s.synth_connect(id, ModSource::Lfo(0), position(1));
        s.synth_connect(id, ModSource::Osc(1), position(0));
        assert_eq!(s.duplicate_synth_osc(id, 1), Some(2));
        assert_eq!(s.history.undo_label(), Some("Duplicate oscillator"));
        assert!(s.synthesizer(id).unwrap().matrix.iter().any(|r| r.target == position(2) && r.source == ModSource::Lfo(0)), "the copy keeps what moves it");

        s.open_table_editor(id, 1);
        s.synth_osc_focus = Some(1);
        s.synth_source = ModSource::Osc(1);
        assert!(s.remove_synth_osc(id, 1));
        assert_eq!(s.history.undo_label(), Some("Remove oscillator"));
        assert!(s.wt_editor.is_none() && s.synth_osc_focus.is_none() && s.synth_source == ModSource::Env(1));
        let syn = s.synthesizer(id).unwrap();
        assert!(!syn.oscs.has(1) && syn.oscs.has(2));
        assert!(syn.matrix.iter().all(|r| r.source != ModSource::Osc(1) && r.target != position(1)));
        assert!(!s.remove_synth_osc(id, 1), "it's gone already");

        s.undo();
        let syn = s.synthesizer(id).unwrap();
        assert!(syn.oscs.has(1) && syn.matrix.iter().any(|r| r.source == ModSource::Osc(1)));
        s.undo();
        assert_eq!(s.synthesizer(id).unwrap().oscs.count(), 2);
        s.undo();
        s.undo();
        s.undo();
        assert_eq!(s.synthesizer(id).unwrap().oscs.count(), 1);
    }

    #[test]
    fn the_add_panel_fills_the_row_to_eight_and_then_goes() {
        let (mut s, id) = synth();
        s.selected = Some(id.track);
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(id.slot);
        s.fx_full = true;
        let mut rt = crate::cursor::window(s);
        let keys = |rt: &rune_ui::Runtime<State>| rt.elements().into_iter().filter_map(|e| e.key).collect::<Vec<_>>();
        assert!(keys(&rt).iter().any(|k| k == "syn-osc-0"));
        rt.click("syn-osc-add");
        rt.update(move |s, _| {
            assert_eq!(s.synthesizer(id).unwrap().oscs.count(), 2);
            while s.add_synth_osc(id).is_some() {}
        });
        rt.frame(1.0);
        let shown = keys(&rt);
        assert!((0..OSCS).all(|o| shown.contains(&format!("syn-osc-{o}"))), "every oscillator has its panel");
        assert!(!shown.iter().any(|k| k == "syn-osc-add"), "no room for another");
        rt.update(move |s, _| {
            s.remove_synth_osc(id, 3);
        });
        rt.frame(2.0);
        let shown = keys(&rt);
        assert!(!shown.contains(&"syn-osc-3".to_string()) && shown.iter().any(|k| k == "syn-osc-add"));
    }
}
