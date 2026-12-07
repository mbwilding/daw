//! A compiled effect and running instances of it.

use crate::compile::{self, Compiler, Uses};
use crate::run::{MIDI_MAX, Machine, MidiEvent, Node, Shared};
use crate::source::{Header, Source};
use crate::{Error, fft, text};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, Weak};

/// REAPER's memory size, in slots.
pub const MEMORY: usize = 8 << 20;
const MEMORY_MAX: usize = 32 << 20;
/// The size of `gmem[]`, the default one and a named one.
const GMEM: usize = 1 << 20;
const GMEM_NAMED: usize = 8 << 20;
/// What REAPER adds to every input sample unless `ext_nodenorm` is set, so silence never
/// reaches a filter as an exact zero.
const DENORMAL_LIFT: f64 = 1e-30;
/// The most channels an effect has, `spl0` to `spl63`.
pub const CHANNELS: usize = 64;
/// Room for `@serialize` to write, in bytes, when saving from the audio thread.
pub const SERIAL_ROOM: usize = 1 << 20;

/// The project's place in time, as the effect's variables show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub tempo: f64,
    pub playing: bool,
    /// Seconds from the project's start at the block's first frame.
    pub seconds: f64,
    /// Quarter notes from the project's start at the block's first frame.
    pub beats: f64,
    pub ts_num: f64,
    pub ts_denom: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Transport { tempo: 120.0, playing: false, seconds: 0.0, beats: 0.0, ts_num: 4.0, ts_denom: 4.0 }
    }
}

/// An effect compiled from its source, shared by every instance.
pub struct Program {
    pub header: Header,
    /// The file it came from, when it came from one.
    pub path: Option<PathBuf>,
    /// Each file slider's choices, by slider from 0.
    pub files: Vec<Vec<String>>,
    /// the Data folder beside the Effects folder, where file sliders and `file_open` look.
    pub data_dir: Option<PathBuf>,
    init: Option<Node>,
    slider: Option<Node>,
    block: Option<Node>,
    sample: Option<Node>,
    serialize: Option<Node>,
    gfx: Option<Node>,
    vars: HashMap<String, u32>,
    count: usize,
    strings: Vec<String>,
    globals: Vec<String>,
    uses: Uses,
    /// Why the `@gfx` code didn't compile, when it didn't. The effect still runs, with the
    /// slider panel in place of its drawing.
    pub gfx_error: Option<Error>,
}

fn registry<T>(map: &'static Mutex<Option<HashMap<String, Weak<T>>>>, name: &str, make: impl FnOnce() -> T) -> Arc<T> {
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(found) = map.get(name).and_then(Weak::upgrade) {
        return found;
    }
    let made = Arc::new(make());
    map.insert(name.to_string(), Arc::downgrade(&made));
    made
}

fn gmem(name: &str) -> Arc<Shared> {
    static MAP: Mutex<Option<HashMap<String, Weak<Shared>>>> = Mutex::new(None);
    registry(&MAP, name, || Shared::new(if name.is_empty() { GMEM } else { GMEM_NAMED }))
}

fn global(name: &str) -> Arc<AtomicU64> {
    static MAP: Mutex<Option<HashMap<String, Weak<AtomicU64>>>> = Mutex::new(None);
    registry(&MAP, name, AtomicU64::default)
}

/// The Effects folder a file found as `id` sits in: `id`'s parts taken off its path.
pub fn root_of(path: &Path, id: &str) -> Option<PathBuf> {
    let mut root = path.to_path_buf();
    for _ in id.split(['/', '\\']).filter(|p| !p.is_empty()) {
        root = root.parent()?.to_path_buf();
    }
    Some(root)
}

impl Program {
    /// Compile a file, looking for its imports beside it and under `roots`.
    pub fn load(path: &Path, roots: &[PathBuf]) -> Result<Program, Error> {
        let bytes = std::fs::read(path).map_err(|e| Error { line: 0, msg: format!("{}: {e}", path.display()) })?;
        let mut p = Program::compile(&String::from_utf8_lossy(&bytes), Some(path), roots)?;
        p.data_dir = roots.iter().map(|r| r.with_file_name("Data")).find(|d| d.is_dir());
        p.files = p.header.sliders.iter().map(|s| s.folder.as_ref().and_then(|f| p.data_dir.as_ref().map(|d| list(&d.join(f)))).unwrap_or_default()).collect();
        Ok(p)
    }

    /// Compile source text. `path` places it for imports.
    pub fn compile(text: &str, path: Option<&Path>, roots: &[PathBuf]) -> Result<Program, Error> {
        let src = crate::source::load(text, path, roots)?;
        Program::build(src, path)
    }

    fn build(src: Source, path: Option<&Path>) -> Result<Program, Error> {
        let mut c = Compiler::new();
        for s in &src.header.sliders {
            if let Some(v) = &s.var {
                c.alias(v, compile::SLIDER1 + s.index - 1);
            }
        }
        let mut section = |code: &crate::source::Code, id: u8| -> Result<Option<Node>, Error> {
            if code.text.trim().is_empty() {
                return Ok(None);
            }
            let ast = crate::parse::parse(&crate::lex::lex(&code.text, code.line)?)?;
            c.section(&ast, id, id == 0).map(Some).map_err(|e| Error { line: if e.line == 0 { code.line } else { e.line }, msg: e.msg })
        };
        let init = section(&src.init, 0)?;
        let slider = section(&src.slider, 1)?;
        let block = section(&src.block, 2)?;
        let sample = section(&src.sample, 3)?;
        let serialize = section(&src.serialize, 4)?;
        let (gfx, gfx_error) = match section(&src.gfx, 5) {
            Ok(g) => (g, None),
            Err(e) => (None, Some(e)),
        };
        let files = vec![Vec::new(); src.header.sliders.len()];
        Ok(Program {
            header: src.header,
            path: path.map(Path::to_path_buf),
            files,
            data_dir: None,
            init,
            slider,
            block,
            sample,
            serialize,
            gfx,
            vars: c.take_vars(),
            count: c.count as usize,
            strings: c.strings,
            globals: c.globals,
            uses: c.uses,
            gfx_error,
        })
    }

    /// The slot of a variable the code names.
    pub fn slot(&self, name: &str) -> Option<u32> {
        self.vars.get(&name.to_ascii_lowercase()).copied()
    }

    pub fn has_serialize(&self) -> bool {
        self.serialize.is_some()
    }

    /// Whether it draws: it has `@gfx` code that compiled.
    pub fn has_gfx(&self) -> bool {
        self.gfx.is_some()
    }

    pub(crate) fn gfx_node(&self) -> Option<&Node> {
        self.gfx.as_ref()
    }

    /// The size its drawing asks for, 0 where it names none.
    pub fn gfx_size(&self) -> (u32, u32) {
        self.header.gfx.unwrap_or((0, 0))
    }

    /// How many times a second its drawing runs: 30 unless it asks otherwise.
    pub fn gfx_hz(&self) -> u32 {
        self.header.options.gfx_hz.unwrap_or(30).clamp(1, 120)
    }

    pub(crate) fn var_count(&self) -> usize {
        self.count
    }

    pub(crate) fn memory_size(&self) -> usize {
        self.memory()
    }

    /// How many channels the effect works on: as many as its widest pin list, or the stereo
    /// pair when it names no pins. `none` names none.
    pub fn channels(&self) -> usize {
        let count = |pins: &[String]| pins.iter().filter(|p| !p.eq_ignore_ascii_case("none")).count();
        let h = &self.header;
        if h.in_pins.is_empty() && h.out_pins.is_empty() { 2 } else { count(&h.in_pins).max(count(&h.out_pins)).clamp(1, CHANNELS) }
    }

    fn memory(&self) -> usize {
        self.header.options.maxmem.map_or(MEMORY, |m| m.clamp(1 << 16, MEMORY_MAX))
    }
}

/// The files in a folder, sorted as REAPER lists them for a file slider.
fn list(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// A sample for the host, with anything that isn't a number silenced so one effect's
/// arithmetic can't poison the mix.
fn finite(v: f64) -> f32 {
    let s = v as f32;
    if s.is_finite() { s } else { 0.0 }
}

/// A running effect: its own memory and variables over a shared [`Program`].
pub struct Instance {
    program: Arc<Program>,
    pub(crate) m: Machine,
    srate: f64,
    pub(crate) slider_due: bool,
    playing: bool,
    /// Each slider's value as last told to or by the host, to find what the code changed.
    known: Box<[f64]>,
    changed: Box<[(u32, f64)]>,
    changes: usize,
}

impl Instance {
    /// Make room for the effect's memory and set each slider to its default. Not for the
    /// audio thread; call [`Self::start`] before processing.
    pub fn new(program: Arc<Program>, srate: f64) -> Instance {
        let p = &program;
        let mut m = Machine::new(p.count, p.memory());
        m.midi.with_sysex();
        if p.uses.gmem {
            m.gmem = Some(gmem(p.header.options.gmem.as_deref().unwrap_or("")));
        }
        m.globals = p.globals.iter().map(|g| global(g)).collect();
        m.text = text::Text::new(&p.strings, p.uses.strings);
        if p.uses.fft {
            m.fft = Some(fft::tables());
        }
        if p.uses.mdct {
            m.work = vec![0.0; fft::MAX].into_boxed_slice();
        }
        if p.serialize.is_some() {
            m.files.serial.data = Vec::with_capacity(SERIAL_ROOM);
        }
        m.files.first_slider = compile::SLIDER1;
        m.files.slider = vec![None; compile::SLIDERS as usize];
        m.files.data_dir = p.data_dir.clone();
        let mut known = vec![0.0; compile::SLIDERS as usize].into_boxed_slice();
        for s in &p.header.sliders {
            let v = match &s.folder {
                Some(_) => p.files.get(s.index as usize - 1).and_then(|f| f.iter().position(|n| Some(n) == s.options.first())).unwrap_or(0) as f64,
                None => s.default,
            };
            m.vars[(compile::SLIDER1 + s.index - 1) as usize] = v;
            known[s.index as usize - 1] = v;
        }
        let changed = vec![(0, 0.0); compile::SLIDERS as usize].into_boxed_slice();
        Instance { program, m, srate, slider_due: false, playing: false, known, changed, changes: 0 }
    }

    pub fn program(&self) -> &Arc<Program> {
        &self.program
    }

    fn run(&mut self, node: fn(&Program) -> &Option<Node>) {
        if let Some(n) = node(&self.program) {
            n.eval(&mut self.m);
        }
    }

    fn reset_vars(&mut self) {
        let v = &mut self.m.vars;
        v[compile::SRATE as usize] = self.srate;
        v[compile::NUM_CH as usize] = self.program.channels() as f64;
        if v[compile::TEMPO as usize] == 0.0 {
            v[compile::TEMPO as usize] = 120.0;
            v[compile::TS_NUM as usize] = 4.0;
            v[compile::TS_DENOM as usize] = 4.0;
        }
    }

    /// Run `@init`, then bring back saved state through `@serialize` when there is some, then
    /// run `@slider`. Reading the disk is allowed here, so call it off the audio thread.
    pub fn start(&mut self, state: Option<&[u8]>) {
        self.reset_vars();
        self.m.files.can_read = true;
        self.run(|p| &p.init);
        if let Some(data) = state {
            self.load_state(data);
        }
        self.run(|p| &p.slider);
        self.m.files.can_read = false;
        self.slider_due = false;
        self.note_changes();
        self.changes = 0;
    }

    /// Run `@serialize` reading `data`. Not for the audio thread.
    pub fn load_state(&mut self, data: &[u8]) {
        if self.program.serialize.is_none() {
            return;
        }
        let s = &mut self.m.files.serial;
        s.data.clear();
        s.data.extend_from_slice(data);
        if s.data.capacity() < SERIAL_ROOM {
            s.data.reserve(SERIAL_ROOM - s.data.len());
        }
        s.pos = 0;
        s.writing = false;
        s.active = true;
        self.run(|p| &p.serialize);
        self.m.files.serial.active = false;
    }

    /// Run `@serialize` writing into `out`, which keeps its room: what doesn't fit is dropped.
    /// Never allocates, so the audio thread can call it.
    pub fn save_state(&mut self, out: &mut Vec<u8>) {
        out.clear();
        if self.program.serialize.is_none() {
            return;
        }
        let s = &mut self.m.files.serial;
        std::mem::swap(&mut s.data, out);
        s.pos = 0;
        s.writing = true;
        s.active = true;
        self.run(|p| &p.serialize);
        let s = &mut self.m.files.serial;
        s.active = false;
        std::mem::swap(&mut s.data, out);
    }

    /// Set slider `n`, counted from 1, running `@slider` before the next block.
    pub fn set_slider(&mut self, n: u32, v: f64) {
        if (1..=compile::SLIDERS).contains(&n) {
            self.m.vars[(compile::SLIDER1 + n - 1) as usize] = v;
            self.known[n as usize - 1] = v;
            self.slider_due = true;
        }
    }

    pub fn slider(&self, n: u32) -> f64 {
        if (1..=compile::SLIDERS).contains(&n) { self.m.vars[(compile::SLIDER1 + n - 1) as usize] } else { 0.0 }
    }

    /// Give file slider `n` the bytes of the file it picks, read ahead of time.
    pub fn set_slider_file(&mut self, n: u32, data: Option<Arc<[u8]>>) {
        if let Some(slot) = self.m.files.slider.get_mut(n as usize - 1) {
            *slot = data;
        }
    }

    /// A variable's value by name, when the code names it.
    pub fn var(&self, name: &str) -> Option<f64> {
        self.program.slot(name).map(|s| self.m.vars[s as usize])
    }

    pub fn set_var(&mut self, name: &str, v: f64) {
        if let Some(s) = self.program.slot(name) {
            self.m.vars[s as usize] = v;
        }
    }

    pub fn memory(&self) -> &[f64] {
        &self.m.ram
    }

    pub fn string(&self, handle: f64) -> String {
        self.m.text.string(handle)
    }

    /// Frames of delay the effect reports through `pdc_delay`.
    pub fn latency(&self) -> u32 {
        self.m.vars[compile::PDC_DELAY as usize].max(0.0) as u32
    }

    fn note_changes(&mut self) {
        for s in &self.program.header.sliders {
            let i = s.index as usize - 1;
            let v = self.m.vars[compile::SLIDER1 as usize + i];
            if v.to_bits() != self.known[i].to_bits() {
                self.known[i] = v;
                if self.changes < self.changed.len() {
                    self.changed[self.changes] = (s.index, v);
                    self.changes += 1;
                }
            }
        }
    }

    /// Sliders the effect's own code changed since the last call, by number from 1.
    pub fn take_changes(&mut self) -> impl Iterator<Item = (u32, f64)> + '_ {
        let n = std::mem::take(&mut self.changes);
        self.changed[..n].iter().copied()
    }

    /// Run frames `a` to `b` of a block: the transport where they start, `@slider` when a
    /// slider changed, `@block` and `@sample`.
    fn piece(&mut self, input: &[&[f32]], output: &mut [&mut [f32]], (a, b): (usize, usize), t: &Transport) {
        let ch = input.len().min(output.len()).min(CHANNELS);
        let secs = a as f64 / self.srate.max(1.0);
        let v = &mut self.m.vars;
        v[compile::TEMPO as usize] = t.tempo;
        v[compile::PLAY_STATE as usize] = if t.playing { 1.0 } else { 0.0 };
        v[compile::PLAY_POSITION as usize] = t.seconds + if t.playing { secs } else { 0.0 };
        v[compile::BEAT_POSITION as usize] = t.beats + if t.playing { secs * t.tempo / 60.0 } else { 0.0 };
        v[compile::TS_NUM as usize] = t.ts_num;
        v[compile::TS_DENOM as usize] = t.ts_denom;
        if t.playing && !self.playing && v[compile::EXT_NOINIT as usize] == 0.0 {
            self.reset_vars();
            self.run(|p| &p.init);
            self.slider_due = true;
        }
        self.playing = t.playing;
        if std::mem::take(&mut self.slider_due) {
            self.run(|p| &p.slider);
        }
        self.m.vars[compile::SAMPLESBLOCK as usize] = (b - a) as f64;
        self.run(|p| &p.block);
        let lift = if self.m.vars[compile::EXT_NODENORM as usize] == 0.0 { DENORMAL_LIFT } else { 0.0 };
        match &self.program.sample {
            Some(sample) => {
                for i in a..b {
                    for (v, x) in self.m.vars[..ch].iter_mut().zip(input) {
                        *v = x[i] as f64 + lift;
                    }
                    sample.eval(&mut self.m);
                    for (v, out) in self.m.vars[..ch].iter().zip(output.iter_mut()) {
                        out[i] = finite(*v);
                    }
                }
            }
            None => {
                for (out, x) in output.iter_mut().zip(input).take(ch) {
                    out[a..b].copy_from_slice(&x[a..b]);
                }
            }
        }
    }

    /// Process a block of stereo in place of the outputs, with the track's MIDI. Never
    /// allocates, locks or formats.
    pub fn process(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2], midi: &[MidiEvent], t: &Transport) {
        let [l, r] = output;
        self.process_channels(&input, &mut [l, r], midi, t);
    }

    /// [`Self::process`] over any number of channels up to 64, `spl0` being the first.
    pub fn process_channels(&mut self, input: &[&[f32]], output: &mut [&mut [f32]], midi: &[MidiEvent], t: &Transport) {
        self.process_timed(input, output, midi, t, std::iter::empty());
    }

    /// [`Self::process_channels`] with slider changes inside the block, `(frame, slider, value)`
    /// in frame order: the block is cut at each, and `@slider`, `@block` and `@sample` run on
    /// each piece, so a change lands on its frame. MIDI is read and sent from the piece's start.
    pub fn process_timed(&mut self, input: &[&[f32]], output: &mut [&mut [f32]], midi: &[MidiEvent], t: &Transport, changes: impl Iterator<Item = (u32, u32, f64)>) {
        let ch = input.len().min(output.len()).min(CHANNELS);
        let frames = input[..ch].iter().map(|c| c.len()).chain(output[..ch].iter().map(|c| c.len())).min().unwrap_or(0);
        let n = midi.len().min(MIDI_MAX);
        self.m.midi.input[..n].copy_from_slice(&midi[..n]);
        self.m.midi.in_len = n;
        self.m.midi.in_pos = 0;
        self.m.midi.out_len = 0;
        self.m.midi.syx_out_len = 0;
        let mut changes = changes.peekable();
        let mut a = 0;
        loop {
            while let Some(&(_, s, v)) = changes.peek().filter(|c| c.0 as usize <= a) {
                self.set_slider(s, v);
                changes.next();
            }
            let b = changes.peek().map_or(frames, |c| (c.0 as usize).clamp(a + 1, frames.max(a + 1))).min(frames);
            let last = b >= frames;
            let midi = &mut self.m.midi;
            midi.base = a as u32;
            let end = if last { n } else { midi.in_pos + midi.input[midi.in_pos..n].partition_point(|e| (e.frame as usize) < b) };
            midi.in_len = end;
            self.piece(input, output, (a, b), t);
            let midi = &mut self.m.midi;
            for k in midi.in_pos..end {
                let e = midi.input[k];
                midi.pass(e);
            }
            midi.in_pos = end;
            if last {
                break;
            }
            a = b;
        }
        for (_, s, v) in changes {
            self.set_slider(s, v);
        }
        let midi = &mut self.m.midi;
        midi.base = 0;
        let out = &mut midi.output[..midi.out_len];
        for i in 1..out.len() {
            let mut j = i;
            while j > 0 && out[j - 1].frame > out[j].frame {
                out.swap(j - 1, j);
                j -= 1;
            }
        }
        self.note_changes();
    }

    /// The MIDI the last block sent on: what the code sent, and what it didn't take in.
    pub fn midi_out(&self) -> &[MidiEvent] {
        &self.m.midi.output[..self.m.midi.out_len]
    }

    /// The SysEx bytes the last block's [`Self::midi_out`] points into.
    pub fn sysex_out(&self) -> &[u8] {
        &self.m.midi.syx_out[..self.m.midi.syx_out_len]
    }

    /// The SysEx bytes the next block's MIDI points into, kept as far as there's room.
    pub fn give_sysex(&mut self, bytes: &[u8]) {
        let midi = &mut self.m.midi;
        let n = bytes.len().min(midi.syx_in.len());
        midi.syx_in[..n].copy_from_slice(&bytes[..n]);
        midi.syx_in_len = n;
    }
}
