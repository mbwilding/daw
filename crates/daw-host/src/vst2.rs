//! VST 2.4 plugins, through clean room definitions of the interface.

use crate::audio::{Audio, Event, Io};
use crate::editor::{Editable, Parent};
use crate::library::{self, fill};
use crate::queue::AudioEnd;
use crate::{Error, Format, Idle, ParamInfo, PluginInfo, Result, err, threads};
use daw_vst2_sys::{self as v, AEffect, effect as op, flags, host as h};
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

thread_local! {
    /// The shell plugin being created, which a shell asks for while it starts.
    static LOADING: Cell<i32> = const { Cell::new(0) };
    // Callbacks on another thread or outside processing have no current block.
    static PROCESSING: Cell<(*mut AEffect, *const v::TimeInfo)> = const { Cell::new((std::ptr::null_mut(), std::ptr::null())) };
}

/// Changes the plugin made to its own parameters, written from any thread without locking:
/// the latest value of each, and a bit for each changed since the main thread last looked.
struct Automated {
    values: Box<[AtomicU32]>,
    dirty: Box<[AtomicU64]>,
}

impl Automated {
    fn new(params: usize) -> Self {
        Automated { values: (0..params).map(|_| AtomicU32::new(0)).collect(), dirty: (0..params.div_ceil(64)).map(|_| AtomicU64::new(0)).collect() }
    }

    fn set(&self, id: usize, value: f32) {
        if let Some(v) = self.values.get(id) {
            v.store(value.to_bits(), Ordering::Relaxed);
            self.dirty[id / 64].fetch_or(1 << (id % 64), Ordering::Release);
        }
    }

    fn take(&self) -> impl Iterator<Item = (u32, f64)> + '_ {
        self.dirty.iter().enumerate().flat_map(move |(w, word)| {
            let mut bits = word.swap(0, Ordering::Acquire);
            std::iter::from_fn(move || {
                (bits != 0).then(|| {
                    let id = w * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    (id as u32, f32::from_bits(self.values[id].load(Ordering::Relaxed)) as f64)
                })
            })
        })
    }
}

struct Shared {
    automated: Automated,
    resize: AtomicU64,
    rate: AtomicU64,
    block: AtomicU32,
    redraw: AtomicBool,
    offline: AtomicBool,
}

fn shared<'a>(effect: *mut AEffect) -> Option<&'a Shared> {
    unsafe { effect.as_ref().and_then(|e| (e.host_data as *const Shared).as_ref()) }
}

unsafe fn copy_text(ptr: *mut c_void, s: &str) {
    if !ptr.is_null() {
        let buf = unsafe { std::slice::from_raw_parts_mut(ptr as *mut c_char, 64) };
        fill(buf, s);
    }
}

unsafe extern "C" fn callback(effect: *mut AEffect, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
    let s = shared(effect);
    match opcode {
        h::VERSION => 2400,
        h::GET_TIME => {
            let (owner, info) = PROCESSING.get();
            if owner == effect { info as isize } else { 0 }
        }
        h::CURRENT_ID => LOADING.get() as isize,
        h::AUTOMATE => {
            if let (Some(s), Ok(id)) = (s, usize::try_from(index)) {
                s.automated.set(id, opt);
            }
            0
        }
        h::GET_SAMPLE_RATE => s.map_or(48_000, |s| f64::from_bits(s.rate.load(Ordering::Relaxed)) as isize),
        h::GET_BLOCK_SIZE => s.map_or(512, |s| s.block.load(Ordering::Relaxed) as isize),
        h::SIZE_WINDOW => {
            if let Some(s) = s {
                s.resize.store((index as u64) << 32 | (value as u32 as u64), Ordering::Release);
            }
            1
        }
        h::GET_VENDOR_STRING | h::GET_PRODUCT_STRING => {
            unsafe { copy_text(ptr, "daw") };
            1
        }
        h::GET_VENDOR_VERSION => 1,
        h::CAN_DO => {
            let what = if ptr.is_null() { &b""[..] } else { unsafe { CStr::from_ptr(ptr as *const c_char) }.to_bytes() };
            match what {
                b"sendVstTimeInfo" | b"sendVstEvents" | b"sendVstMidiEvent" | b"sizeWindow" | b"startStopProcess" | b"supportShell" | b"shellCategory" => 1,
                _ => -1,
            }
        }
        // kVstProcessLevelOffline while rendering, so it may take its time; else realtime or user.
        h::GET_CURRENT_PROCESS_LEVEL => match s {
            Some(s) if s.offline.load(Ordering::Relaxed) => 4,
            _ if threads::is_audio() => 2,
            _ => 1,
        },
        h::GET_LANGUAGE => 1,
        h::UPDATE_DISPLAY => {
            if let Some(s) = s {
                s.redraw.store(true, Ordering::Release);
            }
            1
        }
        h::BEGIN_EDIT | h::END_EDIT | h::IDLE => 1,
        _ => 0,
    }
}

struct Instance {
    effect: *mut AEffect,
    active: AtomicBool,
    editor: AtomicBool,
    shared: Box<Shared>,
    _lib: libloading::Library,
}

unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Instance {
    fn new(path: &Path, id: i32) -> Result<Instance> {
        let lib = library::open(path)?;
        let main = unsafe { lib.get::<v::PluginMain>(b"VSTPluginMain\0").or_else(|_| lib.get::<v::PluginMain>(b"main\0")) }.map(|f| *f).map_err(|_| Error("not a VST2 plugin".into()))?;
        LOADING.set(id);
        let effect = unsafe { main(callback) };
        LOADING.set(0);
        if effect.is_null() || unsafe { (*effect).magic } != v::MAGIC {
            return err("the plugin failed to start");
        }
        let params = unsafe { (*effect).num_params }.max(0) as usize;
        let shared = Box::new(Shared { automated: Automated::new(params), resize: AtomicU64::new(0), rate: AtomicU64::new(0), block: AtomicU32::new(0), redraw: AtomicBool::new(false), offline: AtomicBool::new(false) });
        unsafe { (*effect).host_data = &*shared as *const Shared as isize };
        let inst = Instance { effect, active: AtomicBool::new(false), editor: AtomicBool::new(false), shared, _lib: lib };
        inst.call(op::OPEN, 0, 0, std::ptr::null_mut(), 0.0);
        Ok(inst)
    }

    fn e(&self) -> &AEffect {
        unsafe { &*self.effect }
    }

    fn call(&self, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        crate::audio::foreign(|| unsafe { (self.e().dispatcher)(self.effect, opcode, index, value, ptr, opt) })
    }

    fn string(&self, opcode: i32, index: i32) -> String {
        let mut buf = [0 as c_char; 256];
        self.call(opcode, index, 0, buf.as_mut_ptr() as *mut c_void, 0.0);
        library::field(&buf)
    }

    fn info(&self, path: &Path, id: i32, name: String) -> PluginInfo {
        let category = self.call(op::GET_PLUG_CATEGORY, 0, 0, std::ptr::null_mut(), 0.0);
        let version = self.call(op::GET_VENDOR_VERSION, 0, 0, std::ptr::null_mut(), 0.0);
        let name = [name, self.string(op::GET_EFFECT_NAME, 0), self.string(op::GET_PRODUCT_STRING, 0)].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
        PluginInfo {
            format: Format::Vst2,
            id: v::id_text(id),
            name,
            vendor: self.string(op::GET_VENDOR_STRING, 0),
            version: if version > 0 { version.to_string() } else { String::new() },
            path: path.to_path_buf(),
            instrument: category == v::category::SYNTH || self.e().flags & flags::IS_SYNTH != 0,
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if self.editor.load(Ordering::Acquire) {
            self.call(op::EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        }
        if self.active.load(Ordering::Acquire) {
            self.call(op::MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
        }
        self.call(op::CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
    }
}

/// The plugins in a library, or none when it isn't a VST2 plugin at all, as with the helper
/// libraries that often sit beside plugins.
pub fn describe(path: &Path, scanner: &crate::worker::members::Scanner) -> Result<Vec<PluginInfo>> {
    let lib = library::open(path)?;
    let entry = unsafe { lib.get::<v::PluginMain>(b"VSTPluginMain\0").is_ok() || lib.get::<v::PluginMain>(b"main\0").is_ok() };
    if !entry {
        return Ok(Vec::new());
    }
    let inst = Instance::new(path, 0)?;
    if inst.call(op::GET_PLUG_CATEGORY, 0, 0, std::ptr::null_mut(), 0.0) != v::category::SHELL {
        return Ok(vec![inst.info(path, inst.e().unique_id, String::new())]);
    }
    let mut out = Vec::new();
    // VST2 has no upfront count or random access. Checkpoint each result
    // immediately, even if the next call to the iterator never returns.
    for index in 0..4096 {
        let mut name = [0 as c_char; 256];
        let id = inst.call(op::SHELL_GET_NEXT_PLUGIN, 0, 0, name.as_mut_ptr() as *mut c_void, 0.0) as i32;
        if id == 0 { break; }
        if scanner.skips(index) { continue; }
        let name = library::field(&name);
        scanner.checking(index, index + 1, 0, &name);
        let info = inst.info(path, id, name);
        scanner.found(&info);
        out.push(info);
    }
    Ok(out)
}

pub struct Driver {
    inst: Arc<Instance>,
}

impl Driver {
    pub fn open(info: &PluginInfo) -> Result<Driver> {
        let id = v::parse_id(&info.id).ok_or_else(|| Error(format!("bad VST2 id {}", info.id)))?;
        Ok(Driver { inst: Arc::new(Instance::new(&info.path, id)?) })
    }

    fn get(&self, id: u32) -> f32 {
        unsafe { (self.inst.e().get_parameter)(self.inst.effect, id as i32) }
    }

    fn steps(&self, id: u32) -> u32 {
        let mut p = v::ParameterProperties::default();
        if self.inst.call(op::GET_PARAMETER_PROPERTIES, id as i32, 0, &mut p as *mut _ as *mut c_void, 0.0) == 0 {
            return 0;
        }
        if p.flags & v::param_flags::IS_SWITCH != 0 {
            1
        } else if p.flags & v::param_flags::USES_INTEGER_MIN_MAX != 0 {
            (p.max_integer - p.min_integer).max(0) as u32
        } else {
            0
        }
    }
}

impl crate::Driver for Driver {
    fn params(&mut self) -> Vec<ParamInfo> {
        (0..self.inst.e().num_params.max(0) as u32)
            .map(|id| ParamInfo { id, name: self.inst.string(op::GET_PARAM_NAME, id as i32), min: 0.0, max: 1.0, default: self.get(id) as f64, steps: self.steps(id), hidden: false })
            .collect()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        (id < self.inst.e().num_params as u32).then(|| self.get(id) as f64)
    }

    fn set_value(&mut self, id: u32, value: f64, active: bool) -> Option<f64> {
        if !active {
            unsafe { (self.inst.e().set_parameter)(self.inst.effect, id as i32, value as f32) };
        }
        Some(value)
    }

    fn text(&mut self, id: u32, value: f64) -> Option<String> {
        if (self.get(id) as f64 - value).abs() > 1e-6 {
            return None;
        }
        let display = self.inst.string(op::GET_PARAM_DISPLAY, id as i32);
        let label = self.inst.string(op::GET_PARAM_LABEL, id as i32);
        Some(if label.is_empty() { display } else { format!("{display} {label}") })
    }

    fn note_names(&mut self) -> Vec<daw_core::note_names::NoteName> {
        let program = self.inst.call(op::GET_PROGRAM, 0, 0, std::ptr::null_mut(), 0.0) as i32;
        let mut out = Vec::new();
        for channel in 0..16u8 {
            for key in 0..128u8 {
                let mut k = v::MidiKeyName { program, key: key as i32, name: [0; 64], reserved: 0, flags: 0 };
                if self.inst.call(op::GET_MIDI_KEY_NAME, channel as i32, 0, &mut k as *mut _ as *mut c_void, 0.0) == 0 {
                    continue;
                }
                let name = library::field(&k.name);
                if !name.is_empty() {
                    out.push(daw_core::note_names::NoteName::note(Some(channel), key, name));
                }
            }
        }
        daw_core::note_names::merge_channels(out)
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        if self.inst.e().flags & flags::PROGRAM_CHUNKS == 0 {
            return Ok(Vec::new());
        }
        let mut data: *mut c_void = std::ptr::null_mut();
        let len = self.inst.call(op::GET_CHUNK, 0, 0, &mut data as *mut _ as *mut c_void, 0.0);
        if data.is_null() || len <= 0 {
            return Ok(Vec::new());
        }
        Ok(vec![("chunk".into(), unsafe { std::slice::from_raw_parts(data as *const u8, len as usize) }.to_vec())])
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        if let Some((_, bytes)) = parts.iter().find(|(k, _)| k == "chunk") {
            let mut bytes = bytes.clone();
            self.inst.call(op::SET_CHUNK, 0, bytes.len() as isize, bytes.as_mut_ptr() as *mut c_void, 0.0);
        }
        Ok(())
    }

    fn set_offline(&mut self, on: bool) {
        self.inst.shared.offline.store(on, Ordering::Relaxed);
    }

    fn activate(&mut self, rate: f64, max_frames: u32, channels: usize, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        self.inst.shared.rate.store(rate.to_bits(), Ordering::Relaxed);
        self.inst.shared.block.store(max_frames, Ordering::Relaxed);
        self.inst.call(op::SET_SAMPLE_RATE, 0, 0, std::ptr::null_mut(), rate as f32);
        self.inst.call(op::SET_BLOCK_SIZE, 0, max_frames as isize, std::ptr::null_mut(), 0.0);
        let takes_input = self.inst.e().num_inputs > 0;
        for w in crate::audio::widths(channels) {
            let mut input = v::SpeakerArrangement::of(if takes_input { w } else { 0 });
            let mut output = v::SpeakerArrangement::of(w);
            if self.inst.call(op::SET_SPEAKER_ARRANGEMENT, 0, &mut input as *mut _ as isize, &mut output as *mut _ as *mut c_void, 0.0) != 0 {
                break;
            }
        }
        self.inst.call(op::MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);
        self.inst.active.store(true, Ordering::Release);
        Ok(Box::new(Vst2Audio::new(self.inst.clone(), queue, max_frames as usize, channels)))
    }

    fn deactivate(&mut self) {
        if self.inst.active.swap(false, Ordering::AcqRel) {
            self.inst.call(op::MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
        }
    }

    fn latency(&mut self) -> u32 {
        self.inst.e().initial_delay.max(0) as u32
    }

    fn idle(&mut self) -> Idle {
        if self.inst.editor.load(Ordering::Acquire) {
            self.inst.call(op::EDIT_IDLE, 0, 0, std::ptr::null_mut(), 0.0);
        }
        let edits = self.inst.shared.automated.take().map(|(id, v)| (id, v, v)).collect();
        let redraw = self.inst.shared.redraw.swap(false, Ordering::AcqRel);
        Idle { edits, dirty: redraw, names: redraw, ..Idle::default() }
    }

    fn editor(&mut self) -> Option<&mut dyn Editable> {
        if self.inst.e().flags & flags::HAS_EDITOR != 0 { Some(self) } else { None }
    }
}

impl Editable for Driver {
    fn attach(&mut self, parent: Parent, _scale: f64) -> Result<(u32, u32)> {
        let handle = match parent {
            Parent::Win32(p) | Parent::Cocoa(p) => p,
            Parent::X11(x) => x as *mut c_void,
        };
        let mut rect: *mut v::Rect = std::ptr::null_mut();
        self.inst.call(op::EDIT_GET_RECT, 0, 0, &mut rect as *mut _ as *mut c_void, 0.0);
        if self.inst.call(op::EDIT_OPEN, 0, 0, handle, 0.0) == 0 && rect.is_null() {
            return err("the plugin couldn't open its window");
        }
        self.inst.editor.store(true, Ordering::Release);
        self.inst.call(op::EDIT_GET_RECT, 0, 0, &mut rect as *mut _ as *mut c_void, 0.0);
        let r = unsafe { rect.as_ref() }.copied().unwrap_or(v::Rect { top: 0, left: 0, bottom: 300, right: 400 });
        Ok(((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32))
    }

    fn detach(&mut self) {
        if self.inst.editor.swap(false, Ordering::AcqRel) {
            self.inst.call(op::EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        }
    }

    fn requested_size(&mut self) -> Option<(u32, u32)> {
        let packed = self.inst.shared.resize.swap(0, Ordering::AcqRel);
        (packed != 0).then_some(((packed >> 32) as u32, packed as u32))
    }
}

const MAX_EVENTS: usize = 512;

#[repr(C)]
struct EventList {
    count: i32,
    reserved: isize,
    events: [*mut v::MidiEvent; MAX_EVENTS],
}

// Restore the caller's context on return, including nested processing.
struct TimeScope((*mut AEffect, *const v::TimeInfo));

impl Drop for TimeScope {
    fn drop(&mut self) {
        PROCESSING.set(self.0);
    }
}

fn time_info(t: crate::Transport, rate: f64, offset: usize) -> v::TimeInfo {
    use v::TimeInfo;
    let elapsed = if t.playing { offset as f64 / rate } else { 0.0 };
    let ppq = t.beats + elapsed * t.tempo / 60.0;
    let len = t.ts_num.max(1.0) * 4.0 / t.ts_denom.max(1.0);
    let [cycle_start, cycle_end] = t.cycle.unwrap_or_default().beats;
    TimeInfo {
        cycle_start, cycle_end,
        sample_pos: (t.seconds + elapsed) * rate, sample_rate: rate,
        ppq, tempo: t.tempo, bar_start: t.bar_start + ((ppq - t.bar_start) / len).floor() * len,
        numerator: t.ts_num as i32, denominator: t.ts_denom as i32,
        flags: TimeInfo::PPQ | TimeInfo::TEMPO | TimeInfo::BAR | TimeInfo::SIGNATURE
            | if t.recording { TimeInfo::RECORDING } else { 0 }
            | if t.cycle.is_some() { TimeInfo::LOOPING | TimeInfo::CYCLE } else { 0 }
            | if t.playing { TimeInfo::PLAYING } else { 0 },
        ..Default::default()
    }
}

#[test]
fn vst2_split_time_crosses_a_bar_and_stays_put_when_stopped() {
    let mut t = crate::Transport { playing: true, seconds: 2.0, beats: 3.75, ..Default::default() };
    let info = time_info(t, 1024.0, 128);
    assert_eq!((info.sample_pos, info.ppq, info.bar_start), (2176.0, 4.0, 4.0));
    assert_ne!(info.flags & v::TimeInfo::PLAYING, 0);
    t.playing = false;
    let info = time_info(t, 1024.0, 128);
    assert_eq!((info.sample_pos, info.ppq, info.bar_start), (2048.0, 3.75, 0.0));
    assert_eq!(info.flags & v::TimeInfo::PLAYING, 0);
}

struct Vst2Audio {
    transport: crate::Transport,
    time: Box<v::TimeInfo>,
    inst: Arc<Instance>,
    queue: AudioEnd,
    started: bool,
    ins: Vec<Box<[f32]>>,
    outs: Vec<Box<[f32]>>,
    in_ptrs: Vec<*const f32>,
    out_ptrs: Vec<*mut f32>,
    /// The pointers moved along to a part of the block, when parameter changes split it.
    part_in: Vec<*const f32>,
    part_out: Vec<*mut f32>,
    midi: Box<[v::MidiEvent]>,
    list: Box<EventList>,
    /// How many of the track's channels the plugin's first outputs take.
    width: usize,
}

unsafe impl Send for Vst2Audio {}

impl Vst2Audio {
    fn new(inst: Arc<Instance>, queue: AudioEnd, frames: usize, channels: usize) -> Self {
        let width = crate::audio::width_of(inst.e().num_outputs.max(0) as usize, channels);
        let buf = || vec![0.0f32; frames].into_boxed_slice();
        let mut ins: Vec<Box<[f32]>> = (0..inst.e().num_inputs.max(0)).map(|_| buf()).collect();
        let mut outs: Vec<Box<[f32]>> = (0..inst.e().num_outputs.max(0)).map(|_| buf()).collect();
        let in_ptrs = ins.iter_mut().map(|b| b.as_ptr()).collect();
        let out_ptrs = outs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        let mut midi = vec![v::MidiEvent { kind: v::MIDI_TYPE, byte_size: size_of::<v::MidiEvent>() as i32, ..Default::default() }; MAX_EVENTS].into_boxed_slice();
        let mut list = Box::new(EventList { count: 0, reserved: 0, events: [std::ptr::null_mut(); MAX_EVENTS] });
        for (slot, e) in list.events.iter_mut().zip(midi.iter_mut()) {
            *slot = e;
        }
        let (part_in, part_out) = (vec![std::ptr::null(); ins.len()], vec![std::ptr::null_mut(); outs.len()]);
        Vst2Audio { transport: Default::default(), time: Box::default(), inst, queue, started: false, ins, outs, in_ptrs, out_ptrs, part_in, part_out, midi, list, width }
    }
}

impl Audio for Vst2Audio {
    fn transport(&mut self, t: &crate::Transport) {
        self.transport = *t;
    }

    /// Stereo plugins with four inputs or more take a sidechain on the third and fourth.
    fn keyed(&self) -> bool {
        self.width == 2 && self.ins.len() >= 4
    }

    fn width(&self) -> usize {
        self.width
    }

    fn extra_pairs(&self) -> usize {
        self.outs.len().saturating_sub(self.width).div_ceil(2)
    }

    fn extra_out(&self, pair: usize, ch: usize) -> Option<&[f32]> {
        self.outs.get(self.width + pair * 2 + ch).map(|b| &b[..])
    }

    /// Parameter changes split the block where they fall, as VST2 has no way to time them: each
    /// part runs with the changes at its start set first and its own MIDI.
    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, key, frames, params } = io;
        let e = self.inst.e();
        if self.keyed() {
            crate::audio::fill(&mut self.ins[2..4], key.as_ref().map(|k| &k[..]), frames);
        }
        let rate = f64::from_bits(self.inst.shared.rate.load(Ordering::Relaxed));
        *self.time = time_info(self.transport, rate, 0);
        let _scope = TimeScope(PROCESSING.replace((self.inst.effect, std::ptr::from_ref(&*self.time))));
        if !self.started {
            self.inst.call(op::START_PROCESS, 0, 0, std::ptr::null_mut(), 0.0);
            self.started = true;
        }
        while let Some((id, value)) = self.queue.next() {
            unsafe { (e.set_parameter)(self.inst.effect, id as i32, value as f32) };
        }
        let main = self.width.min(self.ins.len());
        crate::audio::fill(&mut self.ins[..main], Some(input), frames);
        for o in &mut self.outs {
            o[..frames].fill(0.0);
        }
        let f = if e.flags & flags::CAN_REPLACING != 0 { e.process_replacing } else { e.process };
        let events = &events[..events.len().min(MAX_EVENTS)];
        let (mut start, mut p, mut sent) = (0usize, 0usize, 0usize);
        while start < frames {
            if start > 0 {
                *self.time = time_info(self.transport, rate, start);
                PROCESSING.set((self.inst.effect, std::ptr::from_ref(&*self.time)));
            }
            while let Some(c) = params.get(p).filter(|c| (c.frame as usize) <= start) {
                unsafe { (e.set_parameter)(self.inst.effect, c.id as i32, c.value as f32) };
                p += 1;
            }
            let end = params.get(p).map_or(frames, |c| (c.frame as usize).clamp(start + 1, frames));
            let mut n = 0;
            while let Some(ev) = events.get(sent).filter(|ev| (ev.frame as usize) < end || end == frames) {
                let m = &mut self.midi[n];
                m.delta_frames = ev.frame.saturating_sub(start as u32) as i32;
                m.data = [ev.data[0], ev.data[1], ev.data[2], 0];
                n += 1;
                sent += 1;
            }
            if n > 0 {
                self.list.count = n as i32;
                self.inst.call(op::PROCESS_EVENTS, 0, 0, &mut *self.list as *mut EventList as *mut c_void, 0.0);
            }
            for (d, s) in self.part_in.iter_mut().zip(&self.in_ptrs) {
                *d = unsafe { s.add(start) };
            }
            for (d, s) in self.part_out.iter_mut().zip(&self.out_ptrs) {
                *d = unsafe { s.add(start) };
            }
            if let Some(f) = f {
                crate::audio::foreign(|| unsafe { f(self.inst.effect, self.part_in.as_ptr(), self.part_out.as_mut_ptr(), (end - start) as i32) });
            }
            start = end;
        }
        crate::audio::drain(Some(&self.outs[..]), input, output, frames);
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.started) {
            self.inst.call(op::STOP_PROCESS, 0, 0, std::ptr::null_mut(), 0.0);
        }
    }
}
