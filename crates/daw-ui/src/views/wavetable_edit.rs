//! The wavetable editor: an oscillator's frames drawn, reshaped, reordered, imported and
//! written by formula, then saved as a table file the oscillator plays.

use super::fx_kit::{circle, picker, toggle};
use super::instrument::Inst;
use crate::app::State;
use crate::kit::{Gesture, on_menu, text_button};
use crate::theme::*;
use daw_core::synthesizer::{OscMode, Synthesizer};
use daw_dsp::synth::formula;
use daw_dsp::synth::tables::CYCLE;
use daw_dsp::synth::wavetable_edit::{self, BinDraw, Frame, Import, MAX_FRAMES, Morph, Part, Process, SortBy, SpectrumOp, Tool};
use rune_ui::{Color, Drag, El, Phase, PopupItem, PopupMenu, Shape, Tx, canvas, col, row, text};
use rune_ui::TextEdit;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::{Path, PathBuf};

const W: f32 = 620.0;
const H: f32 = 200.0;
const STRIP: f32 = 34.0;
const SHOWN_BINS: usize = 128;
const UNDO: usize = 16;

pub struct WtEditor {
    pub at: Inst,
    pub osc: usize,
    pub frames: Vec<Frame>,
    pub selected: usize,
    pub tool: Tool,
    pub grid: usize,
    pub spectral: bool,
    pub phase: bool,
    pub bins: BinDraw,
    pub board: Vec<Frame>,
    pub keys: Option<Vec<usize>>,
    pub undo: Vec<Vec<Frame>>,
    pub import: Import,
    pub error: Option<String>,
    seed: u64,
    last: Option<(usize, f32)>,
}

const TOOLS: [Tool; 13] = [
    Tool::Flat,
    Tool::Sine,
    Tool::SlopeUp,
    Tool::SlopeDown,
    Tool::CurveUp,
    Tool::CurveDown,
    Tool::PeakHalfSine,
    Tool::ValleyHalfSine,
    Tool::Linear,
    Tool::Curved,
    Tool::Nudge,
    Tool::Noise { seed: 0 },
    Tool::Mirror,
];

fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Flat => "Flat",
        Tool::Sine => "Sine",
        Tool::SlopeUp => "Slope up",
        Tool::SlopeDown => "Slope down",
        Tool::CurveUp => "Curve up",
        Tool::CurveDown => "Curve down",
        Tool::PeakHalfSine => "Half sine peak",
        Tool::ValleyHalfSine => "Half sine valley",
        Tool::Linear => "Join, straight",
        Tool::Curved => "Join, curved",
        Tool::Nudge => "Nudge",
        Tool::Noise { .. } => "Noise",
        Tool::Mirror => "Mirror",
    }
}

const GRIDS: [usize; 8] = [0, 2, 4, 8, 16, 32, 64, 128];

fn grid_name(g: usize) -> &'static str {
    match g {
        0 => "Freehand",
        2 => "Grid 2",
        4 => "Grid 4",
        8 => "Grid 8",
        16 => "Grid 16",
        32 => "Grid 32",
        64 => "Grid 64",
        _ => "Grid 128",
    }
}

const IMPORTS: [Import; 8] = [Import::ZeroSnap, Import::Follow, Import::Estimate, Import::Average, Import::Fft(256), Import::Fft(512), Import::Fft(1024), Import::Fft(2048)];

fn import_name(i: Import) -> &'static str {
    match i {
        Import::ZeroSnap => "Follow pitch, snap to zero",
        Import::Follow => "Follow pitch",
        Import::Estimate => "Estimate the note",
        Import::Average => "Fixed cycle length",
        Import::Fft(256) => "Spectra of 256",
        Import::Fft(512) => "Spectra of 512",
        Import::Fft(1024) => "Spectra of 1024",
        Import::Fft(_) => "Spectra of 2048",
        Import::Samples(_) => "Samples per cycle",
    }
}

impl WtEditor {
    fn frame(&self) -> &Frame {
        &self.frames[self.selected.min(self.frames.len() - 1)]
    }

    fn cell(&self) -> usize {
        if self.grid == 0 { 1 } else { wavetable_edit::cell(self.grid) }
    }

    fn seed(&mut self) -> u64 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.seed
    }
}

/// The frames an oscillator plays now, to start editing from.
fn frames_of(s: &State, syn: &Synthesizer, o: usize) -> Vec<Frame> {
    let osc = &syn.oscs[o];
    let audio = syn.oscs.audio[o].as_ref().and_then(|p| s.media.get(p)).map(|c| daw_engine::source_audio(&c));
    let table = match audio.as_ref() {
        Some(a) => daw_dsp::synth::audio::wavetable_of(a, osc.cycle),
        None => None,
    }
    .unwrap_or_else(|| daw_dsp::synth::wavetable(osc.table));
    (0..table.frames()).map(|f| std::array::from_fn(|i| table.cycle(f).get(i).copied().unwrap_or(0.0))).collect()
}

impl State {
    pub fn open_table_editor(&mut self, at: Inst, osc: usize) {
        let Some(syn) = self.synthesizer(at).filter(|x| x.oscs.has(osc)) else { return };
        let frames = frames_of(self, syn, osc);
        let selected = ((syn.oscs[osc].position * (frames.len() - 1) as f32).round() as usize).min(frames.len() - 1);
        self.wt_editor = Some(Box::new(WtEditor {
            at,
            osc,
            frames,
            selected,
            tool: Tool::Sine,
            grid: 8,
            spectral: false,
            phase: false,
            bins: BinDraw::default(),
            board: Vec::new(),
            keys: None,
            undo: Vec::new(),
            import: Import::ZeroSnap,
            error: None,
            seed: 0x5EED,
            last: None,
        }));
    }

    /// Work on the open editor's frames, keeping the frames before for undo.
    fn table_edit(&mut self, f: impl FnOnce(&mut WtEditor)) {
        let Some(e) = self.wt_editor.as_mut() else { return };
        if e.undo.len() >= UNDO {
            e.undo.remove(0);
        }
        e.undo.push(e.frames.clone());
        e.error = None;
        f(e);
        if e.frames.is_empty() {
            e.frames.push(wavetable_edit::saw());
        }
        e.frames.truncate(MAX_FRAMES);
        e.selected = e.selected.min(e.frames.len() - 1);
    }

    /// Save the editor's frames as a table file and have its oscillator play it.
    pub fn save_table(&mut self) -> Result<PathBuf, String> {
        let Some(e) = self.wt_editor.as_ref() else { return Err("no table is open".into()) };
        let (at, o) = (e.at, e.osc);
        if !self.synthesizer(at).is_some_and(|x| x.oscs.has(o)) {
            return Err("that oscillator isn't there any more".into());
        }
        let samples = wavetable_edit::export(&e.frames);
        let hash = samples.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3));
        let dir = match self.path.as_ref().and_then(|p| p.parent()) {
            Some(dir) => dir.join("Wavetables"),
            None => crate::dirs::data().map(|d| d.join("wavetables")).unwrap_or_else(|| std::env::temp_dir().join("daw-wavetables")),
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
        let name = self.project.track(at.track).map_or_else(|| "Table".into(), |t| t.name.clone());
        let path = dir.join(format!("{} {}-{:08x}.wav", name.trim(), (b'A' + o as u8) as char, hash as u32));
        write_table(&path, samples)?;
        self.media.request(&path);
        let keep = path.clone();
        self.change_synth(at, "Wavetable", Gesture::Step, move |x| {
            x.oscs.audio[o] = Some(keep);
            x.oscs[o].cycle = Some(CYCLE as u32);
            x.oscs[o].mode = OscMode::Wavetable;
        });
        Ok(path)
    }
}

fn write_table(path: &Path, samples: &[f32]) -> Result<(), String> {
    daw_media::write_wav_with(path, 44_100, samples, 1, daw_media::WavFormat::Float32, &[], &[]).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

fn mono_of(path: &Path) -> Result<Vec<f32>, String> {
    let clip = daw_media::decode(path, 44_100).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    Ok((0..clip.frames().min(44_100 * 60)).map(|i| clip.frame(i).map_or(0.0, |[l, r]| (l + r) * 0.5)).collect())
}

fn png_luminance(path: &Path) -> Result<(Vec<u8>, usize, usize), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("the picture is too big")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let n = info.color_type.samples();
    let (w, h) = (info.width as usize, info.height as usize);
    let lum = buf[..info.buffer_size()]
        .chunks(n)
        .map(|p| match n {
            1 | 2 => p[0],
            _ => (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) as u8,
        })
        .collect();
    Ok((lum, w, h))
}

pub(crate) fn pick(s: &mut State, tx: &mut Tx, title: &str, filters: Vec<(String, Vec<String>)>, then: impl FnOnce(&mut State, &Path) -> Result<(), String> + 'static) {
    let options = rune_ui::FileDialogOptions { title: title.into(), directory: s.browser.dir.clone(), filters, ..rune_ui::FileDialogOptions::default() };
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = then(s, &path)
        {
            s.notice = Some(e);
        }
    });
}

fn audio_filter() -> Vec<(String, Vec<String>)> {
    vec![("Audio".into(), daw_media::AUDIO_EXTENSIONS.iter().map(|e| e.to_string()).collect())]
}

/// One thing done to the open table, as the editor's buttons and menus do it.
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum TableStep {
    /// Write the table by formula (see the tool's description), on the selected frame or each.
    Formula { text: String, #[serde(default)] every_frame: bool },
    /// Replace the table with frames cut from an audio file.
    ImportAudio {
        path: String,
        #[serde(default)]
        how: ImportHow,
        /// Samples per cycle, or a note name such as C#2 at 44.1 kHz; overrides `how`.
        #[serde(default)]
        split: Option<String>,
    },
    /// Add a frame from a file taken as one cycle, after the selected frame.
    SingleCycle { path: String },
    /// Replace the table with a PNG's columns, top to bottom, black silent and white full.
    Image { path: String },
    /// Run a menu item by its id: frame, all, frames or harmonics.
    Menu { menu: TableMenu, item: String },
    Select { frame: usize },
    Tool { grid: usize },
    /// Write the table as a WAV of 2048 samples a frame.
    Export { path: String },
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum TableMenu {
    /// The selected frame (PROCESSES ids).
    Frame,
    /// Every frame: process, sort, morph and more ids.
    All,
    Frames,
    /// The selected frame's harmonics.
    Harmonics,
}

#[derive(Deserialize, JsonSchema, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImportHow {
    #[default]
    ZeroSnap,
    Follow,
    Estimate,
    Average,
    Fft256,
    Fft512,
    Fft1024,
    Fft2048,
}

impl ImportHow {
    fn method(self) -> Import {
        IMPORTS[self as usize]
    }
}

/// Every menu item's id, for the MCP tool's description.
pub fn menu_ids() -> String {
    let ids = |l: &[(&str, &str)]| l.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(" ");
    format!("frame: {}; all: the same, then {} {} {}; frames: {}; harmonics: {}", ids(&PROCESSES), ids(&SORTS), ids(&MORPHS), ids(&MORE), ids(&FRAME_OPS), ids(&SPECTRUM_OPS))
}

impl State {
    fn import_frames(&mut self, path: &Path, method: Import, split: Option<&str>) -> Result<(), String> {
        let mono = mono_of(path)?;
        let method = split.and_then(wavetable_edit::parse_split).map_or(method, Import::Samples);
        let frames = wavetable_edit::import_audio(&mono, 44_100.0, method).ok_or("No pitch shows in that audio")?;
        self.table_edit(|e| {
            e.frames = frames;
            e.selected = 0;
            e.keys = None;
        });
        Ok(())
    }

    fn import_cycle(&mut self, path: &Path) -> Result<(), String> {
        let frame = wavetable_edit::single_cycle(&mono_of(path)?);
        self.table_edit(|e| {
            let at = (e.selected + 1).min(e.frames.len());
            e.frames.insert(at, frame);
            e.selected = at;
        });
        Ok(())
    }

    fn import_picture(&mut self, path: &Path) -> Result<(), String> {
        let (lum, w, h) = png_luminance(path)?;
        let frames = wavetable_edit::import_image(&lum, w, h).ok_or("That picture is empty")?;
        self.table_edit(|e| {
            e.frames = frames;
            e.selected = 0;
            e.keys = None;
        });
        Ok(())
    }

    fn export_table(&self, path: &Path) -> Result<(), String> {
        let e = self.wt_editor.as_ref().ok_or("no table is open")?;
        write_table(path, wavetable_edit::export(&e.frames))
    }

    /// Do `step` to the open table.
    pub fn table_step(&mut self, step: TableStep) -> Result<(), String> {
        let open = self.wt_editor.as_ref().ok_or("no table is open")?;
        let known = |l: &[(&str, &str)], id: &str| l.iter().any(|(k, _)| *k == id);
        match step {
            TableStep::Formula { text, every_frame } => {
                self.wt_formula = TextEdit::new(&text);
                run_formula(self, every_frame);
                if let Some(err) = self.wt_editor.as_ref().and_then(|e| e.error.clone()) {
                    return Err(err);
                }
            }
            TableStep::ImportAudio { path, how, split } => self.import_frames(Path::new(&path), how.method(), split.as_deref())?,
            TableStep::SingleCycle { path } => self.import_cycle(Path::new(&path))?,
            TableStep::Image { path } => self.import_picture(Path::new(&path))?,
            TableStep::Menu { menu, item } => {
                let ok = match menu {
                    TableMenu::Frame => known(&PROCESSES, &item),
                    TableMenu::All => [&PROCESSES[..], &SORTS, &MORPHS, &MORE].iter().any(|l| known(l, &item)),
                    TableMenu::Frames => known(&FRAME_OPS, &item),
                    TableMenu::Harmonics => known(&SPECTRUM_OPS, &item),
                };
                if !ok {
                    return Err(format!("no {item} in that menu: {}", menu_ids()));
                }
                let run = match menu {
                    TableMenu::Frame => run_single,
                    TableMenu::All => run_all,
                    TableMenu::Frames => run_frames,
                    TableMenu::Harmonics => run_spectrum,
                };
                run(self, &item);
            }
            TableStep::Select { frame } => {
                let n = open.frames.len();
                if let Some(e) = self.wt_editor.as_mut() {
                    e.selected = frame.min(n - 1);
                }
            }
            TableStep::Tool { grid } => {
                if let Some(e) = self.wt_editor.as_mut() {
                    e.grid = grid.min(CYCLE / 2);
                }
            }
            TableStep::Export { path } => self.export_table(Path::new(&path))?,
        }
        Ok(())
    }
}

fn import_audio(s: &mut State, tx: &mut Tx) {
    pick(s, tx, "Audio to cut into frames", audio_filter(), |s, path| {
        let method = s.wt_editor.as_ref().map_or(Import::ZeroSnap, |e| e.import);
        let split = s.wt_formula.text.clone();
        s.import_frames(path, method, Some(&split))
    });
}

fn import_cycle(s: &mut State, tx: &mut Tx) {
    pick(s, tx, "A single cycle to add as a frame", audio_filter(), |s, path| s.import_cycle(path));
}

fn import_image(s: &mut State, tx: &mut Tx) {
    pick(s, tx, "A picture, a frame for each column", vec![("PNG".into(), vec!["png".into()])], |s, path| s.import_picture(path));
}

fn export(s: &mut State, tx: &mut Tx) {
    let options = rune_ui::FileDialogOptions { title: "Save the table".into(), directory: s.browser.dir.clone(), filters: vec![("WAV".into(), vec!["wav".into()])], ..rune_ui::FileDialogOptions::default() };
    tx.save_file(options, move |s: &mut State, r, _| {
        let Some(path) = s.chosen(r) else { return };
        let path = if path.extension().is_none() { path.with_extension("wav") } else { path };
        if let Err(err) = s.export_table(&path) {
            s.notice = Some(err);
        }
    });
}

fn wave_shape(e: &WtEditor, c: Color) -> Shape {
    let y = |v: f32| H * 0.5 - v.clamp(-1.0, 1.0) * (H * 0.5 - 6.0);
    let mut sh = Shape::new().rect([0.0, H * 0.5, W, 1.0], fg(0.08));
    if e.grid > 0 {
        for k in 1..e.grid {
            sh = sh.rect([k as f32 * W / e.grid as f32, 0.0, 1.0, H], fg(if e.grid > 32 { 0.03 } else { 0.06 }));
        }
    }
    for d in [-1i32, 1] {
        if let Some(f) = e.frames.get((e.selected as i32 + d) as usize) {
            let pts: Vec<[f32; 2]> = (0..=256).map(|i| [i as f32 / 256.0 * W, y(f[(i * CYCLE / 256).min(CYCLE - 1)])]).collect();
            sh = sh.stroke(pts, 1.0, c.alpha(0.2));
        }
    }
    let f = e.frame();
    let pts: Vec<[f32; 2]> = (0..=512).map(|i| [i as f32 / 512.0 * W, y(f[(i * CYCLE / 512).min(CYCLE - 1)])]).collect();
    sh.stroke(pts, 2.0, c)
}

fn spectrum_shape(e: &WtEditor, c: Color) -> Shape {
    let spec = wavetable_edit::spectrum(e.frame());
    let bw = W / SHOWN_BINS as f32;
    (0..SHOWN_BINS).fold(Shape::new(), |sh, b| {
        let v = if e.phase { spec.phase[b] } else { spec.height(b, e.bins).min(1.0) };
        let top = H - 2.0 - v * (H - 4.0);
        sh.rect([b as f32 * bw + 0.5, top, (bw - 1.0).max(1.0), H - 2.0 - top], if e.phase { VIOLET() } else { c }.alpha(0.75))
    })
}

fn strip_shape(e: &WtEditor, c: Color) -> Shape {
    let n = e.frames.len();
    let fw = W / n as f32;
    let mut sh = Shape::new();
    for (k, f) in e.frames.iter().enumerate().step_by((n / 64).max(1)) {
        let rms = (f.iter().step_by(16).map(|v| v * v).sum::<f32>() / (CYCLE / 16) as f32).sqrt();
        let h = (rms * 1.4).min(1.0) * (STRIP - 6.0);
        sh = sh.rect([k as f32 * fw, STRIP - 3.0 - h, fw.max(1.0), h], c.alpha(0.35));
    }
    if let Some(keys) = &e.keys {
        for &k in keys {
            sh = circle(sh, [(k as f32 + 0.5) * fw, 5.0], 2.5, TEXT_2());
        }
    }
    sh.rect([e.selected as f32 * fw, 0.0, fw.max(2.0), STRIP], TEXT().alpha(0.7))
}

fn draw_at(e: &mut WtEditor, x: f32, y: f32) {
    let i = ((x / W) * CYCLE as f32).clamp(0.0, (CYCLE - 1) as f32) as usize;
    let v = (1.0 - 2.0 * y / H).clamp(-1.0, 1.0);
    let sel = e.selected.min(e.frames.len() - 1);
    if e.grid == 0 {
        let (from, end, a, b) = match e.last {
            Some((j, w)) if j < i => (j, i, w, v),
            Some((j, w)) => (i, j, v, w),
            None => (i, i, v, v),
        };
        let span = (end - from).max(1) as f32;
        for (k, s) in e.frames[sel][from..=end].iter_mut().enumerate() {
            *s = a + (b - a) * k as f32 / span;
        }
        e.last = Some((i, v));
        return;
    }
    let cell = e.cell();
    let start = i / cell * cell;
    let tool = match e.tool {
        Tool::Noise { .. } => Tool::Noise { seed: e.seed() },
        t => t,
    };
    wavetable_edit::draw(&mut e.frames[sel], start..start + cell, tool, v);
}

pub const PROCESSES: [(&str, &str); 10] = [
        ("normalize", "Normalize"),
        ("dc", "Remove DC"),
        ("flipv", "Flip upside down"),
        ("fliph", "Flip back to front"),
        ("zero", "Start on a zero crossing"),
        ("silence", "Silence"),
        ("fade", "Fade the edges"),
        ("xfade", "Crossfade the edges"),
        ("filter", "Keep the grid's harmonics"),
        ("redux", "Hold samples by the grid"),
];

fn items(list: &[(&str, &str)]) -> PopupMenu {
    list.iter().fold(PopupMenu::new(), |m, (k, l)| m.item(PopupItem::new(*k, *l)))
}

fn process_menu() -> PopupMenu {
    items(&PROCESSES)
}

fn process_of(id: &str, cell: usize, grid: usize) -> Option<Process> {
    Some(match id {
        "normalize" => Process::Normalize,
        "dc" => Process::RemoveDc,
        "flipv" => Process::FlipVertical,
        "fliph" => Process::FlipHorizontal,
        "zero" => Process::ZeroCrossing,
        "silence" => Process::Silence,
        "fade" => Process::FadeEdges(cell.max(8)),
        "xfade" => Process::CrossfadeEdges(cell.max(8)),
        "filter" => Process::Filter(grid.max(1)),
        "redux" => Process::Redux(cell.max(2)),
        _ => return None,
    })
}

pub const SORTS: [(&str, &str); 8] = [("s-peak", "By loudest harmonic"), ("s-centroid", "By brightness"), ("s-amount", "By peak level"), ("s-count", "By harmonics used"), ("s-high", "By highest harmonic"), ("s-fund", "By fundamental"), ("s-random", "Shuffle"), ("s-reverse", "Reverse")];
pub const MORPHS: [(&str, &str); 5] = [("m-cross", "Crossfade"), ("m-spec", "Spectral"), ("m-specf", "Spectral, no fundamental"), ("m-specp", "Spectral, phases zeroed"), ("m-undo", "Take the morph out")];
pub const MORE: [(&str, &str); 12] = [
        ("same", "Normalize all alike"),
        ("nofund", "Remove the fundamental"),
        ("nolow", "Remove harmonics under the grid"),
        ("nudge", "Nudge the fundamental"),
        ("spectra", "This frame's spectrum to all"),
        ("phases", "This frame's phases to all"),
        ("blur-bins", "Blur across harmonics"),
        ("blur-frames", "Blur across frames"),
        ("half", "Half as many frames"),
        ("double", "Twice as many frames"),
        ("pwm", "Pulse width from this frame"),
        ("init", "Start again from a saw"),
];

fn all_menu() -> PopupMenu {
    process_menu().separator().submenu("Sort", items(&SORTS)).submenu("Morph", items(&MORPHS)).separator().submenu("More", items(&MORE))
}

pub const FRAME_OPS: [(&str, &str); 9] = [
        ("insert", "Insert a frame"),
        ("remove", "Remove this frame"),
        ("copy", "Copy this frame"),
        ("paste", "Paste after this frame"),
        ("left", "Move left"),
        ("right", "Move right"),
        ("to", "Remove the frames before"),
        ("from", "Remove the frames after"),
        ("reduce", "Keep every second frame"),
];

fn frames_menu() -> PopupMenu {
    items(&FRAME_OPS)
}

pub const SPECTRUM_OPS: [(&str, &str); 11] = [
        ("clear", "Clear"),
        ("clear-hf", "Clear above the grid"),
        ("clear-lf", "Clear below the grid"),
        ("saw", "Saw"),
        ("rand-low", "Randomize the grid's harmonics"),
        ("rand-all", "Randomize every harmonic"),
        ("gaps", "Random gaps"),
        ("fade", "Fade upwards"),
        ("oct-up", "Octave up"),
        ("oct-down", "Octave down"),
        ("repeat", "Repeat the grid's harmonics"),
];

fn spectrum_menu() -> PopupMenu {
    items(&SPECTRUM_OPS)
}

fn run_single(s: &mut State, id: &str) {
    s.table_edit(|e| {
        let (cell, grid, sel) = (e.cell(), e.grid.max(1), e.selected);
        if let Some(p) = process_of(id, cell, grid) {
            wavetable_edit::process(&mut e.frames[sel], p);
        }
    })
}

fn run_all(s: &mut State, id: &str) {
    s.table_edit(|e| {
        let (cell, grid, sel) = (e.cell(), e.grid.max(1), e.selected);
        let seed = e.seed();
        let t = &mut e.frames;
        if let Some(p) = process_of(id, cell, grid) {
            return wavetable_edit::process_all(t, p);
        }
        let by = match id {
            "s-peak" => Some(SortBy::PeakBin),
            "s-centroid" => Some(SortBy::Centroid),
            "s-amount" => Some(SortBy::PeakAmount),
            "s-count" => Some(SortBy::BinCount),
            "s-high" => Some(SortBy::HighestBin),
            "s-fund" => Some(SortBy::Fundamental),
            "s-random" => Some(SortBy::Random(seed)),
            "s-reverse" => Some(SortBy::Reverse),
            _ => None,
        };
        if let Some(by) = by {
            return wavetable_edit::sort(t, by);
        }
        let morph = match id {
            "m-cross" => Some(Morph::Crossfade),
            "m-spec" => Some(Morph::Spectral),
            "m-specf" => Some(Morph::SpectralZeroFundamental),
            "m-specp" => Some(Morph::SpectralZeroPhases),
            _ => None,
        };
        if let Some(m) = morph {
            e.keys = wavetable_edit::morph(t, m);
            return;
        }
        match id {
            "m-undo" => {
                if let Some(keys) = e.keys.take() {
                    wavetable_edit::remove_morph(t, &keys);
                }
            }
            "same" => wavetable_edit::normalize_same(t),
            "nofund" => wavetable_edit::remove_fundamental(t),
            "nolow" => wavetable_edit::remove_low_spectra(t, grid),
            "nudge" => wavetable_edit::nudge_fundamental(t),
            "spectra" => wavetable_edit::copy_part(t, sel, Part::Spectra),
            "phases" => wavetable_edit::copy_part(t, sel, Part::Phases),
            "blur-bins" => wavetable_edit::blur_bins(t, grid, Part::Spectra),
            "blur-frames" => wavetable_edit::blur_frames(t, grid, Part::Spectra),
            "half" => wavetable_edit::resize_half(t),
            "double" => wavetable_edit::resize_double(t),
            "pwm" => wavetable_edit::pwm(t, sel),
            "init" => wavetable_edit::init_all(t),
            _ => {}
        }
    });
}

fn run_frames(s: &mut State, id: &str) {
    s.table_edit(|e| {
        let sel = e.selected;
        let t = &mut e.frames;
        match id {
            "insert" => {
                wavetable_edit::insert(t, sel + 1);
                e.selected = sel + 1;
            }
            "remove" => {
                wavetable_edit::remove(t, sel..sel + 1);
            }
            "copy" => e.board = wavetable_edit::copy(t, sel..sel + 1),
            "paste" => {
                let board = e.board.clone();
                wavetable_edit::paste(t, sel + 1, &board);
            }
            "left" if sel > 0 => {
                wavetable_edit::move_frame(t, sel, sel - 1);
                e.selected = sel - 1;
            }
            "right" if sel + 1 < t.len() => {
                wavetable_edit::move_frame(t, sel, sel + 1);
                e.selected = sel + 1;
            }
            "to" => {
                wavetable_edit::remove_to(t, sel);
                e.selected = 0;
            }
            "from" => {
                wavetable_edit::remove_from(t, sel);
            }
            "reduce" => wavetable_edit::reduce(t, 2),
            _ => {}
        }
        e.keys = None;
    });
}

fn run_spectrum(s: &mut State, id: &str) {
    s.table_edit(|e| {
        let grid = e.grid.max(1);
        let seed = e.seed();
        let op = match id {
            "clear" => SpectrumOp::ClearAll,
            "clear-hf" => SpectrumOp::ClearHf(grid),
            "clear-lf" => SpectrumOp::ClearLf(grid),
            "saw" => SpectrumOp::Saw,
            "rand-low" => SpectrumOp::RandomizeLow { bins: grid, half: true, seed },
            "rand-all" => SpectrumOp::RandomizeAll(seed),
            "gaps" => SpectrumOp::Gaps(seed),
            "fade" => SpectrumOp::ProgressiveFade,
            "oct-up" => SpectrumOp::OctaveUp,
            "oct-down" => SpectrumOp::OctaveDown,
            "repeat" => SpectrumOp::RepeatGroup(grid),
            _ => return,
        };
        let sel = e.selected;
        wavetable_edit::spectrum_op(&mut e.frames[sel], op);
    });
}

fn run_formula(s: &mut State, all: bool) {
    let text = s.wt_formula.text.clone();
    let Some(e) = s.wt_editor.as_mut() else { return };
    let mut frames = e.frames.clone();
    match formula::Formula::compile(&text) {
        Ok(f) => {
            if all {
                f.apply_every(&mut frames, e.selected);
            } else {
                f.apply(&mut frames, e.selected);
            }
            s.table_edit(|e| e.frames = frames);
        }
        Err(err) => e.error = Some(err.to_string()),
    }
}

fn menu_button(key: &str, label: &str, menu: fn() -> PopupMenu, run: fn(&mut State, &str)) -> El {
    on_menu(text_button(key, &format!("{label} ▾"), None), key.to_string(), move |_| menu(), move |s: &mut State, id| run(s, id))
}

pub fn panel(s: &State, e: &WtEditor, c: Color) -> El {
    let n = e.frames.len();
    let edit_view = if e.spectral { spectrum_shape(e, c) } else { wave_shape(e, c) };
    let spectral = e.spectral;
    let area = canvas(edit_view.view_box(W, H))
        .key("wt-area")
        .size(W, H)
        .radius(8.0)
        .fill(WELL().alpha(0.9))
        .help(if spectral { "Drag to set each harmonic's level, or its phase" } else { "Drag to draw with the tool, a grid cell at a time" })
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let (x, y, down) = (d.x, d.y, d.phase == Phase::Down);
            if down {
                s.table_edit(|e| e.last = None);
            }
            let Some(e) = s.wt_editor.as_mut() else { return };
            if e.spectral {
                let bin = ((x / W) * SHOWN_BINS as f32).clamp(0.0, (SHOWN_BINS - 1) as f32) as usize;
                let v = (1.0 - y / H).clamp(0.0, 1.0);
                let (phase, bins, sel) = (e.phase, e.bins, e.selected);
                let mut spec = wavetable_edit::spectrum(&e.frames[sel]);
                let changed = if phase { spec.draw_phase(bin, v, bins) } else { spec.draw(bin, v, bins) };
                if changed {
                    wavetable_edit::set_spectrum(&mut e.frames[sel], &spec);
                }
            } else {
                draw_at(e, x, y);
            }
        });
    let strip = canvas(strip_shape(e, c).view_box(W, STRIP)).key("wt-strip").size(W, STRIP).radius(6.0).fill(WELL().alpha(0.9)).help("Pick a frame").on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        if let Some(e) = s.wt_editor.as_mut() {
            e.selected = ((d.x / W) * n as f32).clamp(0.0, n as f32 - 1.0) as usize;
        }
    });
    let set = |f: fn(&mut WtEditor)| move |s: &mut State| s.wt_editor.as_mut().map_or((), |e| f(e));
    let tool = picker("wt-tool", &TOOLS, tool_name, e.tool, Some(c), |s: &mut State, t| s.wt_editor.as_mut().map_or((), |e| e.tool = t));
    let grid = picker("wt-grid", &GRIDS, grid_name, e.grid, None, |s: &mut State, g| s.wt_editor.as_mut().map_or((), |e| e.grid = g));
    let view = row()
        .gap(6.0)
        .child(toggle("wt-wave", "Wave", !e.spectral, c, "Draw the frame's shape", set(|e| e.spectral = false)))
        .child(toggle("wt-spec", "Harmonics", e.spectral && !e.phase, c, "Draw the frame's harmonics", set(|e| (e.spectral, e.phase) = (true, false))))
        .child(toggle("wt-phase", "Phases", e.spectral && e.phase, c, "Draw the harmonics' phases", set(|e| (e.spectral, e.phase) = (true, true))));
    let bins = e.spectral.then(|| {
        row()
            .gap(6.0)
            .child(toggle("wt-even", "Even only", e.bins.even_only, c, "Draw only the even harmonics", set(|e| e.bins.even_only = !e.bins.even_only)))
            .child(toggle("wt-odd", "Odd only", e.bins.odd_only, c, "Draw only the odd harmonics", set(|e| e.bins.odd_only = !e.bins.odd_only)))
            .child(toggle("wt-quarter", "Quarters", e.bins.quarters, c, "Snap to quarter levels", set(|e| e.bins.quarters = !e.bins.quarters)))
            .child(toggle("wt-scaled", "Scaled", e.bins.scale_by_bin, c, "Draw a saw flat", set(|e| e.bins.scale_by_bin = !e.bins.scale_by_bin)))
    });
    let frame_label = text(format!("Frame {} of {n}", e.selected + 1)).font(SMALL).color(TEXT_2());
    let undo = text_button("wt-undo", "Undo", None).on_press(|s: &mut State| {
        if let Some(e) = s.wt_editor.as_mut()
            && let Some(back) = e.undo.pop()
        {
            e.frames = back;
            e.selected = e.selected.min(e.frames.len() - 1);
        }
    });
    let menus = row()
        .gap(6.0)
        .flex_wrap()
        .child(menu_button("wt-single", "Frame", process_menu, run_single))
        .child(menu_button("wt-all", "All", all_menu, run_all))
        .child(menu_button("wt-frames", "Frames", frames_menu, run_frames))
        .child(menu_button("wt-spectrum", "Harmonics", spectrum_menu, run_spectrum))
        .child(undo);
    let import = row()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(picker("wt-import-how", &IMPORTS, import_name, e.import, None, |s: &mut State, i| s.wt_editor.as_mut().map_or((), |e| e.import = i)))
        .child(text_button("wt-import", "Import audio…", None).on_press(import_audio))
        .child(text_button("wt-cycle", "Add a single cycle…", None).on_press(import_cycle))
        .child(text_button("wt-image", "From a picture…", None).on_press(import_image))
        .child(text_button("wt-export", "Export…", None).on_press(export));
    let formula = row()
        .gap(6.0)
        .center_y()
        .child(text("Formula").font(SMALL).color(TEXT_2()))
        .child(crate::kit::field::plain("wt-formula", &s.wt_formula, "sin(2*pi*x)", |s: &mut State| &mut s.wt_formula).w(300.0).on_submit(|s: &mut State, _| run_formula(s, false)))
        .child(text_button("wt-formula-one", "This frame", None).on_press(|s: &mut State| run_formula(s, false)))
        .child(text_button("wt-formula-all", "Every frame", None).on_press(|s: &mut State| run_formula(s, true)));
    let error = e.error.as_ref().map(|m| text(m.clone()).font(SMALL).color(accent_text(REC())));
    let done = row()
        .gap(6.0)
        .child(text_button("wt-save", "Use this table", Some(c)).on_press(|s: &mut State| {
            if let Err(e) = s.save_table() {
                s.notice = Some(e);
            }
        }))
        .child(text_button("wt-close", "Close", None).on_press(|s: &mut State| s.wt_editor = None));
    col()
        .key("wt-editor")
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .fill(fg(0.03))
        .border(1.0, c.alpha(0.3))
        .child(row().gap(10.0).center_y().child(text(format!("Table editor · Oscillator {}", ["A", "B", "C"][e.osc.min(2)])).font(SMALL).color(TEXT())).child(frame_label).child(view).child(tool).child(grid))
        .children(bins)
        .child(area)
        .child(strip)
        .child(menus)
        .child(import)
        .child(formula)
        .children(error)
        .child(done)
}
