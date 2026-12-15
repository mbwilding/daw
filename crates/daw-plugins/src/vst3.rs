//! Every built-in effect as a VST3 plugin, a processor and a controller each, from one bundle.

// The SDK constants are signed on Windows and unsigned elsewhere.
#![allow(clippy::unnecessary_cast)]

use crate::effect::{Kind, Runner, Shared, kinds};
use daw_core::fx::Builtin;
use std::cell::{Cell, RefCell, UnsafeCell};
use std::ffi::{c_char, c_void};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

fn copy8(src: &str, dst: &mut [c_char]) {
    let n = dst.len().saturating_sub(1);
    for (d, b) in dst.iter_mut().zip(src.bytes().take(n).chain(std::iter::once(0))) {
        *d = b as c_char;
    }
}

fn copy16(src: &str, dst: &mut [TChar]) {
    let n = dst.len().saturating_sub(1);
    for (d, c) in dst.iter_mut().zip(src.encode_utf16().take(n).chain(std::iter::once(0))) {
        *d = c as TChar;
    }
}

fn read16(src: *const TChar) -> String {
    if src.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| unsafe { *src.add(i) } != 0).count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(src as *const u16, len) })
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// A kind's class ids, from its plugin id so they never move: its processor's and controller's.
fn cids(k: &Kind) -> (TUID, TUID) {
    let h = fnv(&k.id);
    (uid(0x4441_5746, h, 0x5052_4F43, 0x0000_0001), uid(0x4441_5746, h, 0x4354_4C52, 0x0000_0002))
}

/// The host's browser category for a kind.
fn sub_category(name: &str) -> &'static str {
    match name {
        "EQ" | "Filter" | "Cab" => "Fx|EQ",
        "Multiband" | "Compressor" | "Gate" | "Limiter" | "Clipper" | "De-esser" | "Transient" => "Fx|Dynamics",
        "Delay" => "Fx|Delay",
        "Reverb" | "Convolution" => "Fx|Reverb",
        "Saturation" | "Amp" => "Fx|Distortion",
        "Chorus" | "Flanger" | "Phaser" | "Dimension" => "Fx|Modulation",
        "Frequency shifter" => "Fx|Pitch Shift",
        "Tone generator" => "Fx|Generator",
        _ => "Fx|Tools",
    }
}

/// Kinds whose sound rings on after their input stops.
fn rings(name: &str) -> bool {
    matches!(name, "Delay" | "Reverb" | "Convolution" | "Chorus" | "Flanger" | "Phaser" | "Dimension" | "Filter" | "Frequency shifter")
}

unsafe fn read_all(stream: *mut IBStream) -> String {
    let Some(s) = (unsafe { ComRef::from_raw(stream) }) else { return String::new() };
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let mut n = 0;
        unsafe { s.read(buf.as_mut_ptr() as *mut c_void, buf.len() as i32, &mut n) };
        if n <= 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The message a processor sends the controller it's connected to, naming itself.
const LINK: &std::ffi::CStr = c"daw.link";

/// Processors their controllers can find, by the number each sends its own.
static PROCESSORS: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

fn link_key(s: &Arc<Shared>) -> i64 {
    Arc::as_ptr(s) as i64
}

fn find_processor(key: i64) -> Option<Arc<Shared>> {
    PROCESSORS.lock().ok()?.iter().find(|w| w.as_ptr() as i64 == key)?.upgrade()
}

struct Processor {
    shared: Arc<Shared>,
    host: RefCell<Option<ComPtr<IHostApplication>>>,
    /// Only touched on the audio thread, or while the processor is inactive.
    runner: UnsafeCell<Option<Runner>>,
    rate: Cell<f64>,
}

impl Processor {
    fn new(kind: &'static Kind) -> Processor {
        Processor { shared: Shared::new(kind), host: RefCell::new(None), runner: UnsafeCell::new(None), rate: Cell::new(48_000.0) }
    }
}

impl Class for Processor {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint);
}

impl IPluginBaseTrait for Processor {
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        *self.host.borrow_mut() = unsafe { ComRef::from_raw(context) }.and_then(|c| c.cast());
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Processor {
    unsafe fn getControllerClassId(&self, cid: *mut TUID) -> tresult {
        unsafe { *cid = cids(self.shared.kind).1 };
        kResultOk
    }
    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }
    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> i32 {
        match (media == MediaTypes_::kAudio as MediaType, dir == BusDirections_::kInput as BusDirection) {
            (false, _) => 0,
            (true, true) => 1 + self.shared.kind.keyed as i32,
            (true, false) => 1,
        }
    }
    unsafe fn getBusInfo(&self, media: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        if index < 0 || index >= unsafe { self.getBusCount(media, dir) } {
            return kInvalidArgument;
        }
        let bus = unsafe { &mut *bus };
        bus.mediaType = media;
        bus.direction = dir;
        bus.channelCount = 2;
        copy16(if index == 0 { "Main" } else { "Sidechain" }, &mut bus.name);
        bus.busType = if index == 0 { BusTypes_::kMain as BusType } else { BusTypes_::kAux as BusType };
        bus.flags = if index == 0 { BusInfo_::BusFlags_::kDefaultActive as _ } else { 0 };
        kResultOk
    }
    unsafe fn getRoutingInfo(&self, _: *mut RoutingInfo, _: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }
    unsafe fn activateBus(&self, _: MediaType, _: BusDirection, _: i32, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setActive(&self, on: TBool) -> tresult {
        unsafe { *self.runner.get() = (on != 0).then(|| Runner::new(self.shared.clone(), self.rate.get())) };
        kResultOk
    }
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        if self.shared.load(&unsafe { read_all(state) }) { kResultOk } else { kResultFalse }
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let text = self.shared.save();
        let mut at = 0;
        while at < text.len() {
            let mut n = 0;
            if unsafe { s.write(text[at..].as_ptr() as *mut c_void, (text.len() - at) as i32, &mut n) } != kResultOk || n <= 0 {
                return kResultFalse;
            }
            at += n as usize;
        }
        kResultOk
    }
}

/// Channel `c` of `bus`, `n` frames long.
unsafe fn channel<'a>(bus: &AudioBusBuffers, c: i32, n: usize) -> Option<&'a mut [f32]> {
    if c >= bus.numChannels {
        return None;
    }
    let bufs = unsafe { bus.__field0.channelBuffers32 };
    if bufs.is_null() {
        return None;
    }
    let p = unsafe { *bufs.add(c as usize) };
    (!p.is_null()).then(|| unsafe { std::slice::from_raw_parts_mut(p, n) })
}

impl IAudioProcessorTrait for Processor {
    unsafe fn setBusArrangements(&self, inputs: *mut SpeakerArrangement, n_in: i32, outputs: *mut SpeakerArrangement, n_out: i32) -> tresult {
        let ins = unsafe { std::slice::from_raw_parts(inputs, n_in.max(0) as usize) };
        let outs = unsafe { std::slice::from_raw_parts(outputs, n_out.max(0) as usize) };
        let stereo = |a: &SpeakerArrangement| *a == SpeakerArr::kStereo;
        if n_in as i32 == unsafe { self.getBusCount(MediaTypes_::kAudio as MediaType, BusDirections_::kInput as BusDirection) } && n_out == 1 && ins.iter().all(stereo) && outs.iter().all(stereo) { kResultTrue } else { kResultFalse }
    }
    unsafe fn getBusArrangement(&self, dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        if index < 0 || index >= unsafe { self.getBusCount(MediaTypes_::kAudio as MediaType, dir) } {
            return kInvalidArgument;
        }
        unsafe { *arr = SpeakerArr::kStereo };
        kResultOk
    }
    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size as i64 == SymbolicSampleSizes_::kSample32 as i64 { kResultOk } else { kNotImplemented }
    }
    unsafe fn getLatencySamples(&self) -> u32 {
        match unsafe { &*self.runner.get() } {
            Some(r) => r.latency(),
            None => self.shared.latency(self.rate.get()),
        }
    }
    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        if let Some(s) = unsafe { setup.as_ref() } {
            self.rate.set(s.sampleRate.max(1.0));
        }
        kResultOk
    }
    unsafe fn setProcessing(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let d = unsafe { &*data };
        let s = &self.shared;
        if let Some(changes) = unsafe { ComRef::from_raw(d.inputParameterChanges) } {
            for i in 0..unsafe { changes.getParameterCount() } {
                let Some(q) = (unsafe { ComRef::from_raw(changes.getParameterData(i)) }) else { continue };
                let Some(pos) = s.position(unsafe { q.getParameterId() }) else { continue };
                let points = unsafe { q.getPointCount() };
                let (mut offset, mut value) = (0, 0.0);
                if points > 0 && unsafe { q.getPoint(points - 1, &mut offset, &mut value) } == kResultOk {
                    s.set(pos, s.kind.params[pos].denormalize(value));
                }
            }
        }
        let Some(runner) = (unsafe { &mut *self.runner.get() }) else { return kResultOk };
        if d.numInputs < 1 || d.numOutputs < 1 || d.numSamples <= 0 {
            return kResultOk;
        }
        let n = d.numSamples as usize;
        let bpm = unsafe { d.processContext.as_ref() }.filter(|c| c.state & ProcessContext_::StatesAndFlags_::kTempoValid as u32 != 0).map(|c| c.tempo);
        let (inp, out) = unsafe { (&*d.inputs, &*d.outputs) };
        let ins: [&[f32]; 2] = std::array::from_fn(|c| unsafe { channel(inp, c as i32, n) }.map_or(&[][..], |s| &*s));
        let key_bus = (d.numInputs >= 2).then(|| unsafe { &*d.inputs.add(1) });
        let keys: Option<[&[f32]; 2]> = key_bus.filter(|k| k.numChannels > 0).map(|k| std::array::from_fn(|c| unsafe { channel(k, c as i32, n) }.map_or(&[][..], |s| &*s)));
        let width = (inp.numChannels.clamp(1, 2)) as usize;
        let mut outs: [&mut [f32]; 2] = [unsafe { channel(out, 0, n) }.unwrap_or_default(), unsafe { channel(out, 1, n) }.unwrap_or_default()];
        let live = if out.numChannels >= 2 { 2 } else { 1 };
        runner.process(&ins[..width], &mut outs[..live], keys.as_ref().map(|k| &k[..]), bpm);
        kResultOk
    }
    unsafe fn getTailSamples(&self) -> u32 {
        if rings(self.shared.kind.name) { kInfiniteTail } else { 0 }
    }
}

/// Tell the controller which processor it's connected to, so its editor can show the sound.
impl IConnectionPointTrait for Processor {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        let Some(other) = (unsafe { ComRef::from_raw(other) }) else { return kInvalidArgument };
        let Some(host) = self.host.borrow().clone() else { return kResultOk };
        if let Ok(mut list) = PROCESSORS.lock() {
            list.retain(|w| w.strong_count() > 0);
            list.push(Arc::downgrade(&self.shared));
        }
        let mut obj = std::ptr::null_mut();
        let mut id = IMessage_iid;
        unsafe { host.createInstance(&mut id, &mut id, &mut obj) };
        let Some(message) = (unsafe { ComPtr::<IMessage>::from_raw(obj as *mut IMessage) }) else { return kResultOk };
        unsafe {
            message.setMessageID(LINK.as_ptr());
            if let Some(a) = ComRef::from_raw(message.getAttributes()) {
                a.setInt(LINK.as_ptr(), link_key(&self.shared));
            }
            other.notify(message.as_ptr());
        }
        kResultOk
    }
    unsafe fn disconnect(&self, _: *mut IConnectionPoint) -> tresult {
        kResultOk
    }
    unsafe fn notify(&self, _: *mut IMessage) -> tresult {
        kResultOk
    }
}

struct Controller(Rc<Ctl>);

/// A controller's state, shared with its editor.
struct Ctl {
    kind: &'static Kind,
    /// Each parameter's value, from 0 to 1, and a count moved with each change.
    values: RefCell<Vec<f64>>,
    changes: Arc<std::sync::atomic::AtomicU32>,
    /// The settings beyond the parameters, as the processor's state had them.
    template: Cell<Builtin>,
    handler: RefCell<Option<ComPtr<IComponentHandler>>>,
    /// What decides the effect's latency, as the values last stood.
    key: Cell<(u32, u32)>,
    /// The processor, once it says which it is.
    link: Arc<OnceLock<Arc<Shared>>>,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint);
}

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, _: *mut IConnectionPoint) -> tresult {
        kResultOk
    }
    unsafe fn disconnect(&self, _: *mut IConnectionPoint) -> tresult {
        kResultOk
    }
    unsafe fn notify(&self, message: *mut IMessage) -> tresult {
        let Some(m) = (unsafe { ComRef::from_raw(message) }) else { return kInvalidArgument };
        let id = unsafe { m.getMessageID() };
        if id.is_null() || unsafe { std::ffi::CStr::from_ptr(id) } != LINK {
            return kResultFalse;
        }
        let mut key = 0;
        if let Some(a) = unsafe { ComRef::from_raw(m.getAttributes()) }
            && unsafe { a.getInt(LINK.as_ptr(), &mut key) } == kResultOk
            && let Some(shared) = find_processor(key)
            && shared.kind.id == self.kind.id
        {
            let _ = self.link.set(shared);
        }
        kResultOk
    }
}

impl std::ops::Deref for Controller {
    type Target = Ctl;
    fn deref(&self) -> &Ctl {
        &self.0
    }
}

impl Controller {
    fn new(kind: &'static Kind) -> Controller {
        let values = RefCell::new(kind.params.iter().map(|p| p.normalize(p.default)).collect());
        Controller(Rc::new(Ctl { kind, values, changes: Default::default(), template: Cell::new(kind.default), handler: RefCell::new(None), key: Cell::new(kind.default.latency_key()), link: Default::default() }))
    }
}

impl Ctl {
    fn changed(&self) {
        self.changes.fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Set parameter `pos` to `n`, from 0 to 1.
    fn put(&self, pos: usize, n: f64) {
        let n = n.clamp(0.0, 1.0);
        let was = std::mem::replace(&mut self.values.borrow_mut()[pos], n);
        if was == n {
            return;
        }
        self.changed();
        if self.kind.params[pos].is_choice() || self.kind.params[pos].name == "Lookahead" {
            self.follow_latency();
        }
    }

    /// Tell the host the latency changed when a value changed what decides it.
    fn follow_latency(&self) {
        let plain: Vec<f64> = self.kind.params.iter().zip(self.values.borrow().iter()).map(|(p, &n)| p.denormalize(n)).collect();
        let key = self.kind.with_values(&self.template.get(), &plain).latency_key();
        if self.key.replace(key) != key
            && let Some(h) = self.handler.borrow().as_ref()
        {
            unsafe { h.restartComponent(RestartFlags_::kLatencyChanged as i32) };
        }
    }
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        let s = Shared::new(self.kind);
        if !s.load(&unsafe { read_all(state) }) {
            return kResultFalse;
        }
        *self.values.borrow_mut() = self.kind.params.iter().enumerate().map(|(k, p)| p.normalize(s.get(k))).collect();
        self.template.set(s.template());
        self.key.set(s.settings().latency_key());
        self.changed();
        kResultOk
    }
    unsafe fn setState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getParameterCount(&self) -> i32 {
        self.kind.params.len() as i32
    }
    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        let Some(p) = usize::try_from(index).ok().and_then(|i| self.kind.params.get(i)) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        info.id = p.id;
        copy16(&p.name, &mut info.title);
        copy16(&p.name, &mut info.shortTitle);
        copy16("", &mut info.units);
        info.stepCount = p.steps() as i32;
        info.defaultNormalizedValue = p.normalize(p.default);
        info.unitId = kRootUnitId;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate | if p.is_choice() { ParameterInfo_::ParameterFlags_::kIsList } else { 0 };
        kResultOk
    }
    unsafe fn getParamStringByValue(&self, id: u32, n: f64, s: *mut String128) -> tresult {
        let Some(&pos) = self.kind.by_id.get(&id) else { return kInvalidArgument };
        let p = &self.kind.params[pos];
        copy16(&p.text(p.denormalize(n)), unsafe { &mut *s });
        kResultOk
    }
    unsafe fn getParamValueByString(&self, id: u32, text: *mut TChar, out: *mut f64) -> tresult {
        let Some(&pos) = self.kind.by_id.get(&id) else { return kInvalidArgument };
        let p = &self.kind.params[pos];
        match p.parse(&read16(text)) {
            Some(v) => {
                unsafe { *out = p.normalize(v) };
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn normalizedParamToPlain(&self, id: u32, n: f64) -> f64 {
        self.kind.by_id.get(&id).map_or(n, |&pos| self.kind.params[pos].denormalize(n))
    }
    unsafe fn plainParamToNormalized(&self, id: u32, v: f64) -> f64 {
        self.kind.by_id.get(&id).map_or(v, |&pos| self.kind.params[pos].normalize(v))
    }
    unsafe fn getParamNormalized(&self, id: u32) -> f64 {
        self.kind.by_id.get(&id).map_or(0.0, |&pos| self.values.borrow()[pos])
    }
    unsafe fn setParamNormalized(&self, id: u32, value: f64) -> tresult {
        let Some(&pos) = self.kind.by_id.get(&id) else { return kInvalidArgument };
        self.put(pos, value);
        kResultOk
    }
    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        *self.handler.borrow_mut() = unsafe { ComRef::from_raw(handler) }.map(|h| h.to_com_ptr());
        kResultOk
    }
    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        if name.is_null() || unsafe { std::ffi::CStr::from_ptr(name) } != unsafe { std::ffi::CStr::from_ptr(ViewType::kEditor) } {
            return std::ptr::null_mut();
        }
        let view = View {
            ctl: self.0.clone(),
            editor: Default::default(),
            frame: RefCell::new(None),
            #[cfg(all(unix, not(target_os = "macos")))]
            looped: RefCell::new(None),
        };
        ComWrapper::new(view).to_com_ptr::<IPlugView>().map_or(std::ptr::null_mut(), |p| p.into_raw())
    }
}

impl crate::editor::Params for Ctl {
    fn processor(&self) -> Option<&Shared> { self.link.get().map(Arc::as_ref) }
    fn kind(&self) -> &'static Kind {
        self.kind
    }
    fn changes(&self) -> crate::editor::pace::Changes {
        crate::editor::pace::Changes::Count(self.changes.clone(), self.link.clone())
    }
    fn set_template(&self, b: Builtin) {
        self.template.set(b);
        if let Some(s) = self.link.get() {
            s.set_template(b);
        }
        if let Some(h) = self.handler.borrow().as_ref().and_then(|h| h.cast::<IComponentHandler2>()) {
            unsafe { h.setDirty(1) };
        }
        self.follow_latency();
    }
    fn rate(&self) -> f64 {
        self.link.get().map_or(48_000.0, |s| f64::from_bits(s.rate.load(std::sync::atomic::Ordering::Relaxed)))
    }
    fn watch(&self) -> Option<&crate::effect::Watch> {
        self.link.get().map(|s| &s.watch)
    }
    fn get(&self, pos: usize) -> f64 {
        self.kind.params[pos].denormalize(self.values.borrow()[pos])
    }
    fn template(&self) -> Builtin {
        self.template.get()
    }
    fn edit(&self, e: crate::editor::ParamEdit) {
        use crate::editor::ParamEdit;
        let id = |pos: usize| self.kind.params[pos].id;
        let handler = self.handler.borrow().clone();
        match e {
            ParamEdit::Begin(pos) => {
                if let Some(h) = &handler {
                    unsafe { h.beginEdit(id(pos)) };
                }
            }
            ParamEdit::Set(pos, v) => {
                let n = self.kind.params[pos].normalize(v);
                self.put(pos, n);
                if let Some(h) = &handler {
                    unsafe { h.performEdit(id(pos), n) };
                }
            }
            ParamEdit::End(pos) => {
                if let Some(h) = &handler {
                    unsafe { h.endEdit(id(pos)) };
                }
            }
            ParamEdit::Hear(..) => {}
        }
    }
}

/// A controller's editor, in a window of its own inside the host's.
struct View {
    ctl: Rc<Ctl>,
    editor: crate::editor::Editor,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    /// The host's run loop and what it calls back, while open.
    #[cfg(all(unix, not(target_os = "macos")))]
    looped: RefCell<Option<(ComPtr<Linux::IRunLoop>, ComPtr<Linux::IEventHandler>)>>,
}

impl Class for View {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

/// The kind of window the host hands the editor here.
fn ours(platform: FIDString) -> bool {
    #[cfg(windows)]
    let want = kPlatformTypeHWND;
    #[cfg(target_os = "macos")]
    let want = kPlatformTypeNSView;
    #[cfg(all(unix, not(target_os = "macos")))]
    let want = kPlatformTypeX11EmbedWindowID;
    !platform.is_null() && unsafe { std::ffi::CStr::from_ptr(platform) } == unsafe { std::ffi::CStr::from_ptr(want) }
}

fn rect((w, h): (u32, u32)) -> ViewRect {
    ViewRect { left: 0, top: 0, right: w as i32, bottom: h as i32 }
}

fn pixels(r: &ViewRect) -> (u32, u32) {
    ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
}

/// What the host's run loop calls on Linux when the editors' descriptors are ready.
#[cfg(all(unix, not(target_os = "macos")))]
struct Wake;

#[cfg(all(unix, not(target_os = "macos")))]
impl Class for Wake {
    type Interfaces = (Linux::IEventHandler,);
}

#[cfg(all(unix, not(target_os = "macos")))]
impl Linux::IEventHandlerTrait for Wake {
    unsafe fn onFDIsSet(&self, _: Linux::FileDescriptor) {
        crate::editor::service();
    }
}

impl View {
    /// Have the host's run loop call the editors back, saying whether it will: only Linux
    /// needs it, where the editors have no message loop of their own.
    fn start_loop(&self) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use Linux::IRunLoopTrait;
            self.stop_loop();
            let run = self.frame.borrow().as_ref().and_then(|f| f.cast::<Linux::IRunLoop>());
            let (Some(run), Some(fds)) = (run, crate::editor::fds()) else { return false };
            let Some(wake) = ComWrapper::new(Wake).to_com_ptr::<Linux::IEventHandler>() else { return false };
            if !fds.iter().all(|&fd| unsafe { run.registerEventHandler(wake.as_ptr(), fd) } == kResultOk) {
                unsafe { run.unregisterEventHandler(wake.as_ptr()) };
                return false;
            }
            *self.looped.borrow_mut() = Some((run, wake));
        }
        true
    }

    fn stop_loop(&self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some((run, wake)) = self.looped.borrow_mut().take() {
            use Linux::IRunLoopTrait;
            unsafe { run.unregisterEventHandler(wake.as_ptr()) };
        }
    }
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, platform: FIDString) -> tresult {
        if ours(platform) { kResultTrue } else { kResultFalse }
    }
    unsafe fn attached(&self, parent: *mut c_void, platform: FIDString) -> tresult {
        if !ours(platform) || parent.is_null() || !unsafe { self.editor.open(parent, self.ctl.clone()) } {
            return kResultFalse;
        }
        if !self.start_loop() {
            self.editor.close();
            return kResultFalse;
        }
        kResultOk
    }
    unsafe fn removed(&self) -> tresult {
        self.stop_loop();
        self.editor.close();
        kResultOk
    }
    unsafe fn onWheel(&self, _: f32) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyDown(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyUp(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        let Some(size) = (unsafe { size.as_mut() }) else { return kInvalidArgument };
        *size = rect(self.editor.pixels());
        kResultOk
    }
    unsafe fn onSize(&self, size: *mut ViewRect) -> tresult {
        let Some(size) = (unsafe { size.as_ref() }) else { return kInvalidArgument };
        self.editor.set_pixels(pixels(size));
        kResultOk
    }
    unsafe fn onFocus(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        *self.frame.borrow_mut() = unsafe { ComRef::from_raw(frame) }.map(|f| f.to_com_ptr());
        kResultOk
    }
    unsafe fn canResize(&self) -> tresult {
        kResultTrue
    }
    unsafe fn checkSizeConstraint(&self, size: *mut ViewRect) -> tresult {
        let Some(size) = (unsafe { size.as_mut() }) else { return kInvalidArgument };
        let (w, h) = pixels(size);
        let (min_w, min_h) = self.editor.smallest();
        *size = ViewRect { left: size.left, top: size.top, right: size.left + w.max(min_w) as i32, bottom: size.top + h.max(min_h) as i32 };
        kResultTrue
    }
}

impl IPlugViewContentScaleSupportTrait for View {
    unsafe fn setContentScaleFactor(&self, factor: f32) -> tresult {
        if self.editor.set_scale(factor) { kResultOk } else { kResultFalse }
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory, IPluginFactory2);
}

/// Class `index`: each kind's processor, then its controller.
fn class(index: i32) -> Option<(&'static Kind, bool)> {
    let i = usize::try_from(index).ok()?;
    Some((kinds().get(i / 2)?, i % 2 == 0))
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let info = unsafe { &mut *info };
        copy8(crate::VENDOR, &mut info.vendor);
        copy8(crate::URL, &mut info.url);
        copy8("", &mut info.email);
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as _;
        kResultOk
    }
    unsafe fn countClasses(&self) -> i32 {
        kinds().len() as i32 * 2
    }
    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        let Some((k, processor)) = class(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        let (p, c) = cids(k);
        info.cid = if processor { p } else { c };
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as _;
        copy8(if processor { "Audio Module Class" } else { "Component Controller Class" }, &mut info.category);
        copy8(k.name, &mut info.name);
        kResultOk
    }
    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let want = unsafe { *(cid as *const TUID) };
        let made: Option<ComPtr<FUnknown>> = kinds().iter().find_map(|k| {
            let (p, c) = cids(k);
            if want == p {
                ComWrapper::new(Processor::new(k)).to_com_ptr()
            } else if want == c {
                ComWrapper::new(Controller::new(k)).to_com_ptr()
            } else {
                None
            }
        });
        match made {
            Some(p) => unsafe { ((*(*p.as_ptr()).vtbl).queryInterface)(p.as_ptr(), iid as *mut TUID, obj) },
            None => kInvalidArgument,
        }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        let Some((k, processor)) = class(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        let (p, c) = cids(k);
        info.cid = if processor { p } else { c };
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as _;
        copy8(if processor { "Audio Module Class" } else { "Component Controller Class" }, &mut info.category);
        copy8(k.name, &mut info.name);
        info.classFlags = 0;
        copy8(if processor { sub_category(k.name) } else { "" }, &mut info.subCategories);
        copy8(crate::VENDOR, &mut info.vendor);
        copy8(env!("CARGO_PKG_VERSION"), &mut info.version);
        copy8("VST 3.8.0", &mut info.sdkVersion);
        kResultOk
    }
}

#[unsafe(no_mangle)]
extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map_or(std::ptr::null_mut(), |p| p.into_raw())
}

#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "system" fn ModuleEntry(_: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "system" fn ModuleExit() -> bool {
    true
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
extern "system" fn bundleEntry(_: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
extern "system" fn bundleExit() -> bool {
    true
}

#[cfg(windows)]
#[unsafe(no_mangle)]
extern "system" fn InitDll() -> bool {
    true
}

#[cfg(windows)]
#[unsafe(no_mangle)]
extern "system" fn ExitDll() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_controller_finds_the_processor_it_is_connected_to() {
        let kind = crate::effect::kind_by_id("rs.daw.compressor").unwrap();
        let other = crate::effect::kind_by_id("rs.daw.limiter").unwrap();
        let host = daw_host::vst3_host_context() as *mut FUnknown;
        let processor = ComWrapper::new(Processor::new(kind));
        let decoy = ComWrapper::new(Processor::new(other));
        let controller = ComWrapper::new(Controller::new(kind));
        let point = controller.to_com_ptr::<IConnectionPoint>().unwrap();
        unsafe {
            processor.initialize(host);
            decoy.initialize(host);
            controller.initialize(host);
            decoy.connect(point.as_ptr());
            assert!(controller.link.get().is_none(), "another effect's processor isn't taken");
            processor.connect(point.as_ptr());
        }
        assert!(controller.link.get().is_some_and(|s| Arc::ptr_eq(s, &processor.shared)), "it found its own");
        use crate::editor::Params;
        assert!(controller.0.watch().is_some(), "so its editor can show the sound");
    }
}
