//! Audio Units, through the AudioToolbox C interface, on macOS.

#![allow(non_upper_case_globals, non_snake_case)]

use crate::audio::{Audio, Event, Io};
use crate::queue::AudioEnd;
use crate::{Format, Idle, ParamInfo, PluginInfo, Result, err};
use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type OSStatus = i32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
type CFTypeRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Description {
    kind: u32,
    sub: u32,
    maker: u32,
    flags: u32,
    mask: u32,
}

#[repr(C)]
#[derive(Default)]
struct StreamFormat {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Buffer {
    channels: u32,
    size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct BufferList {
    count: u32,
    buffers: [Buffer; 2],
}

#[repr(C)]
#[derive(Default)]
struct Smpte {
    subframes: i16,
    divisor: i16,
    counter: u32,
    kind: u32,
    flags: u32,
    hours: i16,
    minutes: i16,
    seconds: i16,
    frames: i16,
}

#[repr(C)]
#[derive(Default)]
struct TimeStamp {
    sample_time: f64,
    host_time: u64,
    rate_scalar: f64,
    word_clock: u64,
    smpte: Smpte,
    flags: u32,
    reserved: u32,
}

type RenderCallback = unsafe extern "C" fn(*mut c_void, *mut u32, *const TimeStamp, u32, u32, *mut BufferList) -> OSStatus;

#[repr(C)]
struct CallbackStruct {
    proc_: Option<RenderCallback>,
    refcon: *mut c_void,
}

#[repr(C)]
struct ParameterInfo {
    name: [c_char; 52],
    unit_name: CFTypeRef,
    clump: u32,
    cf_name: CFTypeRef,
    unit: u32,
    min: f32,
    max: f32,
    default: f32,
    flags: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(c: AudioComponent, d: *const Description) -> AudioComponent;
    fn AudioComponentCopyName(c: AudioComponent, name: *mut CFTypeRef) -> OSStatus;
    fn AudioComponentGetDescription(c: AudioComponent, d: *mut Description) -> OSStatus;
    fn AudioComponentGetVersion(c: AudioComponent, v: *mut u32) -> OSStatus;
    fn AudioComponentInstanceNew(c: AudioComponent, u: *mut AudioUnit) -> OSStatus;
    fn AudioComponentInstanceDispose(u: AudioUnit) -> OSStatus;
    fn AudioUnitInitialize(u: AudioUnit) -> OSStatus;
    fn AudioUnitUninitialize(u: AudioUnit) -> OSStatus;
    fn AudioUnitGetPropertyInfo(u: AudioUnit, id: u32, scope: u32, element: u32, size: *mut u32, writable: *mut u8) -> OSStatus;
    fn AudioUnitGetProperty(u: AudioUnit, id: u32, scope: u32, element: u32, data: *mut c_void, size: *mut u32) -> OSStatus;
    fn AudioUnitSetProperty(u: AudioUnit, id: u32, scope: u32, element: u32, data: *const c_void, size: u32) -> OSStatus;
    fn AudioUnitGetParameter(u: AudioUnit, id: u32, scope: u32, element: u32, value: *mut f32) -> OSStatus;
    fn AudioUnitSetParameter(u: AudioUnit, id: u32, scope: u32, element: u32, value: f32, offset: u32) -> OSStatus;
    fn AudioUnitRender(u: AudioUnit, flags: *mut u32, ts: *const TimeStamp, bus: u32, frames: u32, data: *mut BufferList) -> OSStatus;
    fn MusicDeviceMIDIEvent(u: AudioUnit, status: u32, d1: u32, d2: u32, offset: u32) -> OSStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(t: CFTypeRef);
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFPropertyListCreateData(alloc: CFTypeRef, plist: CFTypeRef, format: isize, options: usize, error: *mut CFTypeRef) -> CFTypeRef;
    fn CFPropertyListCreateWithData(alloc: CFTypeRef, data: CFTypeRef, options: usize, format: *mut isize, error: *mut CFTypeRef) -> CFTypeRef;
    fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, len: isize) -> CFTypeRef;
    fn CFDataGetLength(d: CFTypeRef) -> isize;
    fn CFDataGetBytePtr(d: CFTypeRef) -> *const u8;
}

const GLOBAL: u32 = 0;
const INPUT: u32 = 1;
const OUTPUT: u32 = 2;
const CLASS_INFO: u32 = 0;
const PARAMETER_LIST: u32 = 3;
const PARAMETER_INFO: u32 = 4;
const STREAM_FORMAT: u32 = 8;
const LATENCY: u32 = 12;
const MAX_FRAMES: u32 = 14;
const RENDER_CALLBACK: u32 = 23;
const HAS_CF_NAME: u32 = 1 << 27;
const UNIT_INDEXED: u32 = 1;
const UNIT_BOOLEAN: u32 = 2;
const UTF8: u32 = 0x0800_0100;
const XML_FORMAT: isize = 100;
const KINDS: [&[u8; 4]; 3] = [b"aufx", b"aumf", b"aumu"];

fn four(code: u32) -> String {
    String::from_utf8_lossy(&code.to_be_bytes()).into_owned()
}

fn code(s: &str) -> Option<u32> {
    <[u8; 4]>::try_from(s.as_bytes()).ok().map(u32::from_be_bytes)
}

unsafe fn cf_text(s: CFTypeRef) -> String {
    if s.is_null() {
        return String::new();
    }
    let mut buf = [0 as c_char; 512];
    unsafe { CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8) };
    crate::library::field(&buf)
}

fn components() -> Vec<AudioComponent> {
    let mut out = Vec::new();
    for kind in KINDS {
        let d = Description { kind: u32::from_be_bytes(*kind), ..Default::default() };
        let mut c = std::ptr::null_mut();
        loop {
            c = unsafe { AudioComponentFindNext(c, &d) };
            if c.is_null() {
                break;
            }
            out.push(c);
        }
    }
    out
}

fn describe_one(c: AudioComponent) -> PluginInfo {
    let mut d = Description::default();
    unsafe { AudioComponentGetDescription(c, &mut d) };
    let mut name: CFTypeRef = std::ptr::null();
    unsafe { AudioComponentCopyName(c, &mut name) };
    let full = unsafe { cf_text(name) };
    if !name.is_null() {
        unsafe { CFRelease(name) };
    }
    let (vendor, title) = full.split_once(": ").map_or((String::new(), full.clone()), |(v, n)| (v.to_string(), n.to_string()));
    let mut version = 0;
    unsafe { AudioComponentGetVersion(c, &mut version) };
    PluginInfo {
        format: Format::Au,
        id: format!("{}:{}:{}", four(d.kind), four(d.sub), four(d.maker)),
        name: title,
        vendor,
        version: format!("{}.{}.{}", version >> 16, (version >> 8) & 0xFF, version & 0xFF),
        path: PathBuf::from("AudioComponents"),
        instrument: d.kind == u32::from_be_bytes(*b"aumu"),
    }
}

pub fn describe() -> Result<Vec<PluginInfo>> {
    Ok(components().into_iter().map(describe_one).collect())
}

struct Instance {
    unit: AudioUnit,
    active: AtomicBool,
}

unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            if self.active.load(Ordering::Acquire) {
                AudioUnitUninitialize(self.unit);
            }
            AudioComponentInstanceDispose(self.unit);
        }
    }
}

pub struct Driver {
    inst: Arc<Instance>,
}

impl Driver {
    pub fn open(info: &PluginInfo) -> Result<Driver> {
        let parts: Vec<u32> = info.id.split(':').filter_map(code).collect();
        let [kind, sub, maker] = parts[..] else { return err(format!("bad Audio Unit id {}", info.id)) };
        let d = Description { kind, sub, maker, flags: 0, mask: 0 };
        let c = unsafe { AudioComponentFindNext(std::ptr::null_mut(), &d) };
        if c.is_null() {
            return err(format!("the Audio Unit {} isn't installed", info.id));
        }
        let mut unit = std::ptr::null_mut();
        if unsafe { AudioComponentInstanceNew(c, &mut unit) } != 0 || unit.is_null() {
            return err("the Audio Unit failed to start");
        }
        Ok(Driver { inst: Arc::new(Instance { unit, active: AtomicBool::new(false) }) })
    }

    fn u(&self) -> AudioUnit {
        self.inst.unit
    }
}

impl crate::Driver for Driver {
    fn params(&mut self) -> Vec<ParamInfo> {
        let mut size = 0;
        if unsafe { AudioUnitGetPropertyInfo(self.u(), PARAMETER_LIST, GLOBAL, 0, &mut size, std::ptr::null_mut()) } != 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / 4];
        unsafe { AudioUnitGetProperty(self.u(), PARAMETER_LIST, GLOBAL, 0, ids.as_mut_ptr() as *mut c_void, &mut size) };
        ids.into_iter()
            .filter_map(|id| {
                let mut p: ParameterInfo = unsafe { std::mem::zeroed() };
                let mut size = size_of::<ParameterInfo>() as u32;
                if unsafe { AudioUnitGetProperty(self.u(), PARAMETER_INFO, GLOBAL, id, &mut p as *mut _ as *mut c_void, &mut size) } != 0 {
                    return None;
                }
                let name = if p.flags & HAS_CF_NAME != 0 && !p.cf_name.is_null() { unsafe { cf_text(p.cf_name) } } else { crate::library::field(&p.name) };
                let steps = if p.unit == UNIT_INDEXED || p.unit == UNIT_BOOLEAN { (p.max - p.min).round().max(1.0) as u32 } else { 0 };
                Some(ParamInfo { id, name, min: p.min as f64, max: p.max as f64, default: p.default as f64, steps, hidden: false })
            })
            .collect()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        let mut v = 0.0;
        (unsafe { AudioUnitGetParameter(self.u(), id, GLOBAL, 0, &mut v) } == 0).then_some(v as f64)
    }

    fn set_value(&mut self, id: u32, value: f64, active: bool) -> f64 {
        if !active {
            unsafe { AudioUnitSetParameter(self.u(), id, GLOBAL, 0, value as f32, 0) };
        }
        value
    }

    fn text(&mut self, _id: u32, _value: f64) -> Option<String> {
        None
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let mut plist: CFTypeRef = std::ptr::null();
        let mut size = size_of::<CFTypeRef>() as u32;
        if unsafe { AudioUnitGetProperty(self.u(), CLASS_INFO, GLOBAL, 0, &mut plist as *mut _ as *mut c_void, &mut size) } != 0 || plist.is_null() {
            return err("the Audio Unit couldn't save its state");
        }
        let data = unsafe { CFPropertyListCreateData(std::ptr::null(), plist, XML_FORMAT, 0, std::ptr::null_mut()) };
        unsafe { CFRelease(plist) };
        if data.is_null() {
            return err("the Audio Unit's state couldn't be written");
        }
        let bytes = unsafe { std::slice::from_raw_parts(CFDataGetBytePtr(data), CFDataGetLength(data) as usize) }.to_vec();
        unsafe { CFRelease(data) };
        Ok(vec![("class-info".into(), bytes)])
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        let Some((_, bytes)) = parts.iter().find(|(k, _)| k == "class-info") else { return Ok(()) };
        let data = unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize) };
        let plist = unsafe { CFPropertyListCreateWithData(std::ptr::null(), data, 0, std::ptr::null_mut(), std::ptr::null_mut()) };
        unsafe { CFRelease(data) };
        if plist.is_null() {
            return err("the saved Audio Unit state isn't readable");
        }
        let status = unsafe { AudioUnitSetProperty(self.u(), CLASS_INFO, GLOBAL, 0, &plist as *const _ as *const c_void, size_of::<CFTypeRef>() as u32) };
        unsafe { CFRelease(plist) };
        if status == 0 { Ok(()) } else { err("the Audio Unit couldn't load its saved state") }
    }

    fn activate(&mut self, rate: f64, max_frames: u32, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        let format = StreamFormat { rate, format: u32::from_be_bytes(*b"lpcm"), flags: 1 | 8 | (1 << 5), bytes_per_packet: 4, frames_per_packet: 1, bytes_per_frame: 4, channels: 2, bits: 32, reserved: 0 };
        let size = size_of::<StreamFormat>() as u32;
        unsafe {
            AudioUnitSetProperty(self.u(), STREAM_FORMAT, INPUT, 0, &format as *const _ as *const c_void, size);
            AudioUnitSetProperty(self.u(), STREAM_FORMAT, OUTPUT, 0, &format as *const _ as *const c_void, size);
            AudioUnitSetProperty(self.u(), MAX_FRAMES, GLOBAL, 0, &max_frames as *const _ as *const c_void, 4);
        }
        let mut audio = Box::new(AuAudio::new(self.inst.clone(), queue, max_frames as usize));
        let callback = CallbackStruct { proc_: Some(feed), refcon: &mut *audio.input as *mut Input as *mut c_void };
        unsafe { AudioUnitSetProperty(self.u(), RENDER_CALLBACK, INPUT, 0, &callback as *const _ as *const c_void, size_of::<CallbackStruct>() as u32) };
        if unsafe { AudioUnitInitialize(self.u()) } != 0 {
            return err("the Audio Unit couldn't start processing");
        }
        self.inst.active.store(true, Ordering::Release);
        Ok(audio)
    }

    fn latency(&mut self) -> u32 {
        let mut secs = 0.0f64;
        let mut size = 8;
        unsafe { AudioUnitGetProperty(self.u(), LATENCY, GLOBAL, 0, &mut secs as *mut _ as *mut c_void, &mut size) };
        (secs * 48_000.0).round() as u32
    }

    fn idle(&mut self) -> Idle {
        Idle::default()
    }
}

/// The input the unit pulls through its render callback.
struct Input {
    bufs: [Box<[f32]>; 2],
    frames: usize,
}

unsafe extern "C" fn feed(refcon: *mut c_void, _: *mut u32, _: *const TimeStamp, _: u32, frames: u32, data: *mut BufferList) -> OSStatus {
    let input = unsafe { &*(refcon as *const Input) };
    let list = unsafe { &mut *data };
    let n = (frames as usize).min(input.frames);
    for (b, src) in list.buffers.iter_mut().take(list.count as usize).zip(&input.bufs) {
        if !b.data.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), b.data as *mut f32, n) };
        }
    }
    0
}

struct AuAudio {
    inst: Arc<Instance>,
    queue: AudioEnd,
    input: Box<Input>,
    outs: [Box<[f32]>; 2],
    time: f64,
}

unsafe impl Send for AuAudio {}

impl AuAudio {
    fn new(inst: Arc<Instance>, queue: AudioEnd, frames: usize) -> Self {
        let buf = || vec![0.0f32; frames].into_boxed_slice();
        AuAudio { inst, queue, input: Box::new(Input { bufs: [buf(), buf()], frames: 0 }), outs: [buf(), buf()], time: 0.0 }
    }
}

impl Audio for AuAudio {
    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, frames, .. } = io;
        let [out_l, out_r] = output;
        let u = self.inst.unit;
        while let Some((id, v)) = self.queue.next() {
            unsafe { AudioUnitSetParameter(u, id, GLOBAL, 0, v as f32, 0) };
        }
        for e in events {
            unsafe { MusicDeviceMIDIEvent(u, e.data[0] as u32, e.data[1] as u32, e.data[2] as u32, e.frame) };
        }
        self.input.bufs[0][..frames].copy_from_slice(input[0]);
        self.input.bufs[1][..frames].copy_from_slice(input[1]);
        self.input.frames = frames;
        let bytes = (frames * 4) as u32;
        let mut list = BufferList { count: 2, buffers: [Buffer { channels: 1, size: bytes, data: self.outs[0].as_mut_ptr() as *mut c_void }, Buffer { channels: 1, size: bytes, data: self.outs[1].as_mut_ptr() as *mut c_void }] };
        let ts = TimeStamp { sample_time: self.time, flags: 1, ..Default::default() };
        let mut flags = 0;
        let ok = unsafe { AudioUnitRender(u, &mut flags, &ts, 0, frames as u32, &mut list) } == 0;
        self.time += frames as f64;
        if ok {
            for (dst, b) in [out_l, out_r].into_iter().zip(list.buffers) {
                dst.copy_from_slice(unsafe { std::slice::from_raw_parts(b.data as *const f32, frames) });
            }
        } else {
            out_l.copy_from_slice(input[0]);
            out_r.copy_from_slice(input[1]);
        }
    }
}
