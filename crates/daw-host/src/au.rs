//! Audio Units, through the AudioToolbox C interface, on macOS.

#![allow(non_upper_case_globals, non_snake_case)]

use crate::audio::{Audio, Event, Io};
use crate::editor::{Editable, Parent};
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
const ELEMENT_COUNT: u32 = 11;
const COCOA_UI: u32 = 31;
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
    /// The view the unit's editor shows in its window, while it's open.
    view: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
}

#[link(name = "CoreAudioKit", kind = "framework")]
unsafe extern "C" {}

/// The unit's own Cocoa view, from the bundle and factory class it names.
fn own_view(u: AudioUnit) -> Option<objc2::rc::Retained<objc2::runtime::AnyObject>> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    let mut size = 0;
    if unsafe { AudioUnitGetPropertyInfo(u, COCOA_UI, GLOBAL, 0, &mut size, std::ptr::null_mut()) } != 0 || (size as usize) < 2 * size_of::<CFTypeRef>() {
        return None;
    }
    let mut info: [CFTypeRef; 2] = [std::ptr::null(); 2];
    if unsafe { AudioUnitGetProperty(u, COCOA_UI, GLOBAL, 0, info.as_mut_ptr() as *mut c_void, &mut size) } != 0 {
        return None;
    }
    let [url, class] = info;
    let view = (|| {
        if url.is_null() || class.is_null() {
            return None;
        }
        let bundle: Option<objc2::rc::Retained<AnyObject>> = unsafe { msg_send![AnyClass::get(c"NSBundle")?, bundleWithURL: url as *const AnyObject] };
        let factory_class: *const AnyClass = unsafe { msg_send![&*bundle?, classNamed: class as *const AnyObject] };
        let factory_class = unsafe { factory_class.as_ref() }?;
        let factory: Option<objc2::rc::Retained<AnyObject>> = unsafe { msg_send![factory_class, new] };
        let size = objc2_foundation::NSSize::new(400.0, 300.0);
        unsafe { msg_send![&*factory?, uiViewForAudioUnit: u, withSize: size] }
    })();
    for t in info.into_iter().filter(|t| !t.is_null()) {
        unsafe { CFRelease(t) };
    }
    view
}

/// CoreAudioKit's view of any unit's parameters, for units without one of their own.
fn generic_view(u: AudioUnit) -> Option<objc2::rc::Retained<objc2::runtime::AnyObject>> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    let class = AnyClass::get(c"AUGenericView")?;
    let alloc: objc2::rc::Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    unsafe { msg_send![alloc, initWithAudioUnit: u] }
}

impl Editable for Driver {
    fn attach(&mut self, parent: Parent) -> Result<(u32, u32)> {
        use objc2::msg_send;
        let Parent::Cocoa(parent) = parent else { return err("Audio Units show in Cocoa windows") };
        let Some(view) = own_view(self.u()).or_else(|| generic_view(self.u())) else { return err("the Audio Unit has no view to show") };
        let frame: objc2_foundation::NSRect = unsafe { msg_send![&*view, frame] };
        let parent = parent as *mut objc2::runtime::AnyObject;
        let _: () = unsafe { msg_send![parent, addSubview: &*view] };
        let size = (frame.size.width.round().max(100.0) as u32, frame.size.height.round().max(60.0) as u32);
        self.view = Some(view);
        Ok(size)
    }

    fn detach(&mut self) {
        use objc2::msg_send;
        if let Some(view) = self.view.take() {
            let _: () = unsafe { msg_send![&*view, removeFromSuperview] };
        }
    }

    fn requested_size(&mut self) -> Option<(u32, u32)> {
        None
    }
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
        Ok(Driver { inst: Arc::new(Instance { unit, active: AtomicBool::new(false) }), view: None })
    }

    fn u(&self) -> AudioUnit {
        self.inst.unit
    }

    /// How many buses the unit has in `scope`.
    fn buses(&self, scope: u32) -> u32 {
        let (mut n, mut size) = (0u32, 4u32);
        if unsafe { AudioUnitGetProperty(self.u(), ELEMENT_COUNT, scope, 0, &mut n as *mut _ as *mut c_void, &mut size) } != 0 {
            return 1;
        }
        n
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
        let set_format = |scope: u32, bus: u32| unsafe { AudioUnitSetProperty(self.u(), STREAM_FORMAT, scope, bus, &format as *const _ as *const c_void, size) } == 0;
        set_format(INPUT, 0);
        set_format(OUTPUT, 0);
        unsafe { AudioUnitSetProperty(self.u(), MAX_FRAMES, GLOBAL, 0, &max_frames as *const _ as *const c_void, 4) };
        let keyed = self.buses(INPUT) >= 2 && set_format(INPUT, 1);
        let extra: Vec<u32> = (1..self.buses(OUTPUT)).filter(|&bus| set_format(OUTPUT, bus)).collect();
        let mut audio = Box::new(AuAudio::new(self.inst.clone(), queue, max_frames as usize, keyed, extra));
        let feed_from = |bus: u32, input: &mut Input| {
            let callback = CallbackStruct { proc_: Some(feed), refcon: input as *mut Input as *mut c_void };
            unsafe { AudioUnitSetProperty(self.u(), RENDER_CALLBACK, INPUT, bus, &callback as *const _ as *const c_void, size_of::<CallbackStruct>() as u32) };
        };
        feed_from(0, &mut audio.input);
        if let Some(key) = audio.key.as_mut() {
            feed_from(1, key);
        }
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

    fn editor(&mut self) -> Option<&mut dyn Editable> {
        Some(self)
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
    /// The sidechain bus's input, when the unit has one.
    key: Option<Box<Input>>,
    outs: [Box<[f32]>; 2],
    /// Output buses past the main one, each with its two channels.
    extra: Vec<(u32, [Box<[f32]>; 2])>,
    time: f64,
}

unsafe impl Send for AuAudio {}

impl AuAudio {
    fn new(inst: Arc<Instance>, queue: AudioEnd, frames: usize, keyed: bool, extra: Vec<u32>) -> Self {
        let buf = || vec![0.0f32; frames].into_boxed_slice();
        let input = || Box::new(Input { bufs: [buf(), buf()], frames: 0 });
        AuAudio { inst, queue, input: input(), key: keyed.then(input), outs: [buf(), buf()], extra: extra.into_iter().map(|bus| (bus, [buf(), buf()])).collect(), time: 0.0 }
    }
}

/// Render output bus `bus` into `outs`, keeping whatever the unit hands back. Says whether it
/// rendered.
fn render(u: AudioUnit, ts: &TimeStamp, bus: u32, frames: usize, outs: &mut [Box<[f32]>; 2]) -> bool {
    let bytes = (frames * 4) as u32;
    let [l, r] = outs;
    let mut list = BufferList { count: 2, buffers: [Buffer { channels: 1, size: bytes, data: l.as_mut_ptr() as *mut c_void }, Buffer { channels: 1, size: bytes, data: r.as_mut_ptr() as *mut c_void }] };
    let mut flags = 0;
    if unsafe { AudioUnitRender(u, &mut flags, ts, bus, frames as u32, &mut list) } != 0 {
        return false;
    }
    for (dst, b) in [l, r].into_iter().zip(list.buffers) {
        if !b.data.is_null() && b.data as *const f32 != dst.as_ptr() {
            dst[..frames].copy_from_slice(unsafe { std::slice::from_raw_parts(b.data as *const f32, frames) });
        }
    }
    true
}

impl Audio for AuAudio {
    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, frames, key } = io;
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
        if let Some(k) = self.key.as_mut() {
            k.frames = frames;
            match key {
                Some([l, r]) => {
                    k.bufs[0][..frames].copy_from_slice(l);
                    k.bufs[1][..frames].copy_from_slice(r);
                }
                None => k.bufs.iter_mut().for_each(|b| b[..frames].fill(0.0)),
            }
        }
        let ts = TimeStamp { sample_time: self.time, flags: 1, ..Default::default() };
        self.time += frames as f64;
        if render(u, &ts, 0, frames, &mut self.outs) {
            out_l.copy_from_slice(&self.outs[0][..frames]);
            out_r.copy_from_slice(&self.outs[1][..frames]);
        } else {
            out_l.copy_from_slice(input[0]);
            out_r.copy_from_slice(input[1]);
        }
        for (bus, outs) in &mut self.extra {
            if !render(u, &ts, *bus, frames, outs) {
                outs.iter_mut().for_each(|b| b[..frames].fill(0.0));
            }
        }
    }

    fn keyed(&self) -> bool {
        self.key.is_some()
    }

    fn extra_pairs(&self) -> usize {
        self.extra.len()
    }

    fn extra_out(&self, pair: usize, ch: usize) -> Option<&[f32]> {
        self.extra.get(pair).map(|(_, b)| &b[ch.min(1)][..])
    }
}
