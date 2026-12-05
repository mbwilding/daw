//! REAPER's JS effects, compiled and run in this process by `daw-jsfx`. Sliders are the
//! parameters, and the state keeps every slider's value with what `@serialize` writes.

use crate::audio::{Audio, Event, Io, Transport};
use crate::queue::AudioEnd;
use crate::{Format, Idle, ParamInfo, PluginInfo, Result, err};
use daw_jsfx::{Instance, MidiEvent, Program};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

static OWN: OnceLock<PathBuf> = OnceLock::new();

/// Name the app's own folder of JS effects, looked through beside REAPER's. Call once, early.
pub fn set_folder(dir: PathBuf) {
    let _ = OWN.set(dir);
}

/// Every folder JS effects are found in: REAPER's Effects folder when it's installed, then the
/// app's own.
pub fn roots() -> Vec<PathBuf> {
    daw_jsfx::reaper_effects().into_iter().chain(OWN.get().filter(|d| d.is_dir()).cloned()).collect()
}

/// How often the running effect is asked for its `@serialize` state.
const SNAPSHOT_EVERY: Duration = Duration::from_secs(1);
const FILE_QUEUE: usize = 64;
const MIDI_IN: usize = 1024;
const MIDI_OUT: usize = 1024;

/// Extensions that are never JS effects, so a scan doesn't open them.
const NOT_EFFECTS: &[&str] = &["jsfx-inc", "rpl", "dll", "so", "dylib", "exe", "clap", "vst3", "vst", "component", "wav", "png", "jpg", "txt", "md", "ini", "json"];

/// Whether a file is a JS effect: text with a `desc:` line near the top.
pub(crate) fn is_effect(path: &Path) -> bool {
    use std::io::Read;
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if NOT_EFFECTS.contains(&ext.as_str()) || !path.is_file() {
        return false;
    }
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(64 << 10).read_to_end(&mut head));
    read.is_ok() && !head.contains(&0) && daw_jsfx::header(&String::from_utf8_lossy(&head)).is_some()
}

/// A file's id: its path under the root it's in, with forward slashes, as REAPER names it.
fn id_of(path: &Path, roots: &[PathBuf]) -> String {
    roots
        .iter()
        .find_map(|r| path.strip_prefix(r).ok())
        .map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
        .unwrap_or_else(|| path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
}

pub(crate) fn describe(path: &Path) -> Result<Vec<PluginInfo>> {
    let bytes = std::fs::read(path).map_err(|e| crate::Error(e.to_string()))?;
    let Some(h) = daw_jsfx::header(&String::from_utf8_lossy(&bytes)) else { return err("not a JS effect: it has no desc line") };
    Ok(vec![PluginInfo { format: Format::Js, id: id_of(path, &roots()), name: h.desc, vendor: h.author, version: String::new(), path: path.to_path_buf(), instrument: false }])
}

/// Where an effect a project names by id lives, when the catalog doesn't know it.
pub(crate) fn find(id: &str) -> Option<PluginInfo> {
    let path = roots().into_iter().map(|r| r.join(id)).find(|p| p.is_file())?;
    describe(&path).ok()?.pop()
}

/// What the main thread and the running effect pass each other besides parameters.
struct Link {
    /// Empty buffers for the effect to write its `@serialize` state into.
    blank: rtrb::Producer<Vec<f32>>,
    /// Buffers it filled.
    filled: rtrb::Consumer<Vec<f32>>,
    files: rtrb::Producer<(u32, Option<Arc<[u8]>>)>,
    asked: Option<Instant>,
    spare: Option<Vec<f32>>,
}

pub(crate) struct Driver {
    program: Arc<Program>,
    params: Vec<ParamInfo>,
    values: Vec<f64>,
    /// The `@serialize` state to start from, then the latest the running effect gave.
    state: Option<Vec<f32>>,
    /// Files a file slider loaded that the running effect may still hold, kept so the audio
    /// thread never frees one.
    files: Vec<Arc<[u8]>>,
    latency: u32,
    link: Option<Link>,
}

fn decimals(step: f64) -> usize {
    if step <= 0.0 { 2 } else { (-step.log10()).ceil().clamp(0.0, 6.0) as usize }
}

impl Driver {
    pub fn open(info: &PluginInfo) -> Result<Driver> {
        let mut roots: Vec<PathBuf> = daw_jsfx::root_of(&info.path, &info.id).into_iter().collect();
        roots.extend(self::roots());
        let program = Program::load(&info.path, &roots).map_err(|e| crate::Error(format!("{} didn't compile: {e}", info.name)))?;
        let params = program
            .header
            .sliders
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let (min, max, steps) = match &s.folder {
                    Some(_) => (0.0, program.files[k].len().saturating_sub(1) as f64, program.files[k].len().saturating_sub(1) as u32),
                    None => {
                        let span = (s.max - s.min).abs();
                        let steps = if s.step > 0.0 && span / s.step <= 100_000.0 { (span / s.step).round() as u32 } else { 0 };
                        (s.min, s.max, steps)
                    }
                };
                ParamInfo { id: s.index, name: s.name.clone(), min, max, default: s.default, steps, hidden: s.hidden }
            })
            .collect::<Vec<_>>();
        let program = Arc::new(program);
        let start = Instance::new(program.clone(), 48000.0);
        let values = params.iter().map(|p| start.slider(p.id)).collect();
        Ok(Driver { program, params, values, state: None, files: Vec::new(), latency: 0, link: None })
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.params.iter().position(|p| p.id == id)
    }

    /// The file a file slider picks at `value`, read now so the audio thread needn't.
    fn load_file(&mut self, id: u32, value: f64) -> Option<Arc<[u8]>> {
        let slider = self.program.header.sliders.iter().find(|s| s.index == id)?;
        let folder = slider.folder.as_ref()?;
        let name = self.program.files.get(self.index(id)?)?.get(value.round().max(0.0) as usize)?;
        let path = self.program.data_dir.as_ref()?.join(folder).join(name);
        let data: Arc<[u8]> = std::fs::read(path).ok()?.into();
        self.files.push(data.clone());
        Some(data)
    }
}

impl crate::Driver for Driver {
    fn params(&mut self) -> Vec<ParamInfo> {
        self.params.clone()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        self.index(id).map(|i| self.values[i])
    }

    fn set_value(&mut self, id: u32, value: f64, _active: bool) -> Option<f64> {
        let i = self.index(id)?;
        let before = self.values[i];
        self.values[i] = value;
        let is_file = self.program.header.sliders.iter().any(|s| s.index == id && s.folder.is_some());
        if is_file && (before - value).abs() > 1e-9 {
            let data = self.load_file(id, value);
            if let Some(link) = self.link.as_mut() {
                let _ = link.files.push((id, data));
            }
        }
        Some(value)
    }

    fn plain(&mut self, id: u32, audio: f64) -> f64 {
        if let Some(i) = self.index(id) {
            self.values[i] = audio;
        }
        audio
    }

    fn text(&mut self, id: u32, value: f64) -> Option<String> {
        let i = self.index(id)?;
        let s = self.program.header.sliders.iter().find(|s| s.index == id)?;
        if s.folder.is_some() {
            return self.program.files.get(i)?.get(value.round().max(0.0) as usize).cloned().or_else(|| s.options.first().cloned());
        }
        if !s.options.is_empty() {
            let k = ((value - s.min) / s.step.max(1e-9)).round();
            if k >= 0.0
                && let Some(o) = s.options.get(k as usize)
            {
                return Some(o.clone());
            }
        }
        Some(format!("{value:.*}", decimals(s.step)))
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let sliders: String = self.params.iter().zip(&self.values).map(|(p, v)| format!("slider{}={}\n", p.id, (v * 1e6).round() / 1e6)).collect();
        let mut parts = vec![("sliders".to_string(), sliders.into_bytes())];
        if let Some(state) = self.state.as_ref().filter(|s| !s.is_empty()) {
            parts.push(("serialize".to_string(), state.iter().flat_map(|v| v.to_le_bytes()).collect()));
        }
        self.ask();
        Ok(parts)
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        for (name, bytes) in parts {
            match name.as_str() {
                "sliders" => {
                    for line in String::from_utf8_lossy(bytes).lines() {
                        let Some((k, v)) = line.split_once('=') else { continue };
                        let (Some(id), Ok(v)) = (k.trim().strip_prefix("slider").and_then(|n| n.parse::<u32>().ok()), v.trim().parse::<f64>()) else { continue };
                        if let Some(i) = self.index(id) {
                            self.values[i] = v;
                        }
                    }
                }
                "serialize" => self.state = Some(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()),
                _ => {}
            }
        }
        Ok(())
    }

    fn activate(&mut self, rate: f64, _max_frames: u32, channels: usize, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        let mut inst = Instance::new(self.program.clone(), rate);
        for (p, &v) in self.params.iter().zip(&self.values) {
            inst.set_slider(p.id, v);
        }
        let file_sliders: Vec<(u32, f64)> = self.program.header.sliders.iter().filter(|s| s.folder.is_some()).filter_map(|s| Some((s.index, self.values[self.index(s.index)?]))).collect();
        for (id, v) in file_sliders {
            let data = self.load_file(id, v);
            inst.set_slider_file(id, data);
        }
        inst.start(self.state.as_deref());
        for (id, v) in inst.take_changes() {
            if let Some(i) = self.index(id) {
                self.values[i] = v;
            }
        }
        self.latency = inst.latency();
        let room = || Vec::with_capacity(daw_jsfx::SERIAL_ROOM);
        if self.program.has_serialize() {
            let mut first = room();
            inst.save_state(&mut first);
            self.state = Some(first);
        }
        let (blank, blank_rx) = rtrb::RingBuffer::new(2);
        let (filled_tx, filled) = rtrb::RingBuffer::new(2);
        let (files, files_rx) = rtrb::RingBuffer::new(FILE_QUEUE);
        self.link = Some(Link { blank, filled, files, asked: None, spare: self.program.has_serialize().then(room) });
        Ok(Box::new(JsAudio {
            width: crate::audio::width_of(self.program.channels(), channels),
            inst,
            queue,
            transport: daw_jsfx::Transport::default(),
            midi_in: vec![MidiEvent::default(); MIDI_IN].into_boxed_slice(),
            midi_out: vec![Event { frame: 0, data: [0; 3] }; MIDI_OUT].into_boxed_slice(),
            out_len: 0,
            blank: blank_rx,
            filled: filled_tx,
            files: files_rx,
        }))
    }

    fn deactivate(&mut self) {
        self.idle();
        self.link = None;
    }

    fn latency(&mut self) -> u32 {
        self.latency
    }

    fn idle(&mut self) -> Idle {
        let mut idle = Idle::default();
        self.files.retain(|f| Arc::strong_count(f) > 1);
        let Some(link) = self.link.as_mut() else { return idle };
        while let Ok(buf) = link.filled.pop() {
            link.asked = Some(Instant::now());
            let old = self.state.replace(buf);
            idle.dirty |= old.as_ref() != self.state.as_ref();
            link.spare = Some(old.filter(|o| o.capacity() >= daw_jsfx::SERIAL_ROOM).unwrap_or_else(|| Vec::with_capacity(daw_jsfx::SERIAL_ROOM)));
        }
        if link.asked.is_none_or(|t| t.elapsed() >= SNAPSHOT_EVERY) {
            self.ask();
        }
        idle
    }
}

impl Driver {
    /// Ask the running effect for its `@serialize` state, unless a request is already out.
    fn ask(&mut self) {
        let Some(link) = self.link.as_mut() else { return };
        if let Some(buf) = link.spare.take() {
            if let Err(rtrb::PushError::Full(b)) = link.blank.push(buf) {
                link.spare = Some(b);
            }
            link.asked = Some(Instant::now());
        }
    }
}

struct JsAudio {
    width: usize,
    inst: Instance,
    queue: AudioEnd,
    transport: daw_jsfx::Transport,
    midi_in: Box<[MidiEvent]>,
    midi_out: Box<[Event]>,
    out_len: usize,
    blank: rtrb::Consumer<Vec<f32>>,
    filled: rtrb::Producer<Vec<f32>>,
    files: rtrb::Consumer<(u32, Option<Arc<[u8]>>)>,
}

impl Audio for JsAudio {
    fn process(&mut self, io: Io, events: &[Event]) {
        while let Some((id, v)) = self.queue.next() {
            self.inst.set_slider(id, v);
        }
        while let Ok((id, data)) = self.files.pop() {
            self.inst.set_slider_file(id, data);
        }
        let n = events.len().min(self.midi_in.len());
        for (d, e) in self.midi_in.iter_mut().zip(&events[..n]) {
            *d = MidiEvent { frame: e.frame.min(io.frames as u32), data: e.data };
        }
        self.inst.process_channels(io.input, io.output, &self.midi_in[..n], &self.transport);
        for (id, v) in self.inst.take_changes() {
            self.queue.report(id, v);
        }
        let out = self.inst.midi_out();
        self.out_len = out.len().min(self.midi_out.len());
        for (d, e) in self.midi_out.iter_mut().zip(out) {
            *d = Event { frame: e.frame, data: e.data };
        }
        if let Ok(mut buf) = self.blank.pop() {
            self.inst.save_state(&mut buf);
            let _ = self.filled.push(buf);
        }
    }

    fn width(&self) -> usize {
        self.width
    }

    fn transport(&mut self, t: &Transport) {
        self.transport = daw_jsfx::Transport { tempo: t.tempo, playing: t.playing, seconds: t.seconds, beats: t.beats, ts_num: t.ts_num, ts_denom: t.ts_denom };
    }

    fn midi_out(&self) -> Option<&[Event]> {
        Some(&self.midi_out[..self.out_len])
    }

    fn sysex_in(&mut self, bytes: &[u8]) -> bool {
        self.inst.give_sysex(bytes);
        true
    }

    fn sysex_out(&self) -> &[u8] {
        self.inst.sysex_out()
    }
}
