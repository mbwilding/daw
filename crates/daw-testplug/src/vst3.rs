// The SDK constants are signed on Windows and unsigned elsewhere.
#![allow(clippy::unnecessary_cast)]

use crate::{GAIN, GAIN_RANGE, MODE, Settings};
use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::sync::Arc;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

fn copy8(src: &str, dst: &mut [c_char]) {
    for (d, b) in dst.iter_mut().zip(src.bytes().chain(std::iter::once(0))) {
        *d = b as c_char;
    }
}

fn copy16(src: &str, dst: &mut [TChar]) {
    for (d, c) in dst.iter_mut().zip(src.encode_utf16().chain(std::iter::once(0))) {
        *d = c as TChar;
    }
}

fn plain(id: u32, n: f64) -> f64 {
    match id {
        GAIN => GAIN_RANGE.0 + (GAIN_RANGE.1 - GAIN_RANGE.0) * n,
        _ => (n * 2.0).round(),
    }
}

fn normal(id: u32, v: f64) -> f64 {
    match id {
        GAIN => (v - GAIN_RANGE.0) / (GAIN_RANGE.1 - GAIN_RANGE.0),
        _ => v / 2.0,
    }
}

unsafe fn read_all(stream: *mut IBStream) -> String {
    let Some(s) = (unsafe { ComRef::from_raw(stream) }) else { return String::new() };
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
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

struct Processor {
    settings: Arc<Settings>,
    /// Whether its main buses can be made wider than stereo, and their speakers.
    wide: bool,
    main: Cell<SpeakerArrangement>,
    /// It streams from disk, as Test Streamer, and the blocks since it started.
    streams: bool,
    blocks: Cell<u32>,
}

impl Class for Processor {
    type Interfaces = (IComponent, IAudioProcessor);
}

impl Processor {
    const CID: TUID = uid(0x5A1D0001, 0x44415754, 0x47414E31, 0x00000001);
    const STEREO_CID: TUID = uid(0x5A1D0001, 0x44415754, 0x47414E31, 0x00000003);
    const STREAMER_CID: TUID = uid(0x5A1D0001, 0x44415754, 0x47414E31, 0x00000004);

    fn new(wide: bool, streams: bool) -> Processor {
        Processor { settings: Arc::default(), wide, main: Cell::new(SpeakerArr::kStereo), streams, blocks: Cell::new(0) }
    }
}

impl IPluginBaseTrait for Processor {
    unsafe fn initialize(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Processor {
    unsafe fn getControllerClassId(&self, cid: *mut TUID) -> tresult {
        unsafe { *cid = Controller::CID };
        kResultOk
    }
    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }
    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> i32 {
        match (media == MediaTypes_::kAudio as MediaType, dir == BusDirections_::kInput as BusDirection) {
            (false, true) => 1,
            (false, false) => 0,
            (true, _) => 2,
        }
    }
    unsafe fn getBusInfo(&self, media: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        if index < 0 || index >= unsafe { self.getBusCount(media, dir) } {
            return kInvalidArgument;
        }
        let bus = unsafe { &mut *bus };
        if media != MediaTypes_::kAudio as MediaType {
            bus.mediaType = media;
            bus.direction = dir;
            bus.channelCount = 16;
            copy16("MIDI", &mut bus.name);
            bus.busType = BusTypes_::kMain as BusType;
            bus.flags = BusInfo_::BusFlags_::kDefaultActive as _;
            return kResultOk;
        }
        bus.mediaType = media;
        bus.direction = dir;
        bus.channelCount = if index == 0 { self.main.get().count_ones() as i32 } else { 2 };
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
    unsafe fn setActive(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        if self.settings.load(&unsafe { read_all(state) }) { kResultOk } else { kResultFalse }
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let text = self.settings.save();
        let mut n = 0;
        unsafe { s.write(text.as_ptr() as *mut c_void, text.len() as i32, &mut n) };
        kResultOk
    }
}

impl IAudioProcessorTrait for Processor {
    unsafe fn setBusArrangements(&self, inputs: *mut SpeakerArrangement, n_in: i32, outputs: *mut SpeakerArrangement, n_out: i32) -> tresult {
        if n_in < 1 || n_out < 1 {
            return kResultFalse;
        }
        let (main, out) = unsafe { (*inputs, *outputs) };
        let n = main.count_ones() as usize;
        let side = n_in < 2 || unsafe { *inputs.add(1) } == SpeakerArr::kStereo;
        let fits = if self.wide { (2..=crate::WIDEST).contains(&n) && n.is_multiple_of(2) } else { main == SpeakerArr::kStereo };
        if main != out || !side || !fits {
            return kResultFalse;
        }
        self.main.set(main);
        kResultTrue
    }
    unsafe fn getBusArrangement(&self, dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        if index < 0 || index >= unsafe { self.getBusCount(MediaTypes_::kAudio as MediaType, dir) } {
            return kInvalidArgument;
        }
        unsafe { *arr = if index == 0 { self.main.get() } else { SpeakerArr::kStereo } };
        kResultOk
    }
    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size as i64 == SymbolicSampleSizes_::kSample32 as i64 { kResultOk } else { kNotImplemented }
    }
    unsafe fn getLatencySamples(&self) -> u32 {
        0
    }
    unsafe fn setupProcessing(&self, _: *mut ProcessSetup) -> tresult {
        kResultOk
    }
    unsafe fn setProcessing(&self, _: TBool) -> tresult {
        self.blocks.set(0);
        kResultOk
    }
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let d = unsafe { &*data };
        let blocks = self.blocks.get();
        self.blocks.set(blocks + 1);
        let silent = self.streams && d.processMode != ProcessModes_::kOffline as i32 && blocks < crate::STREAM_BLOCKS;
        let mut gains = [(0i32, 0f64); 64];
        let mut moves = 0;
        let start_gain = self.settings.get(GAIN);
        if let Some(changes) = unsafe { ComRef::from_raw(d.inputParameterChanges) } {
            for i in 0..unsafe { changes.getParameterCount() } {
                let Some(q) = (unsafe { ComRef::from_raw(changes.getParameterData(i)) }) else { continue };
                let id = unsafe { q.getParameterId() };
                for k in 0..unsafe { q.getPointCount() } {
                    let (mut offset, mut value) = (0, 0.0);
                    if unsafe { q.getPoint(k, &mut offset, &mut value) } != kResultOk {
                        continue;
                    }
                    if id == GAIN && moves < gains.len() {
                        gains[moves] = (offset, plain(id, value));
                        moves += 1;
                    } else if id != GAIN {
                        self.settings.set(id, plain(id, value));
                    }
                }
            }
        }
        if let Some(events) = unsafe { ComRef::from_raw(d.inputEvents) } {
            for i in 0..unsafe { events.getEventCount() } {
                let mut e: Event = unsafe { std::mem::zeroed() };
                if unsafe { events.getEvent(i, &mut e) } != kResultOk {
                    continue;
                }
                let held = &self.settings.held;
                match e.r#type as u32 {
                    t if t == Event_::EventTypes_::kNoteOnEvent as u32 => {
                        held.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    t if t == Event_::EventTypes_::kNoteOffEvent as u32 => {
                        held.store((held.load(std::sync::atomic::Ordering::Relaxed) - 1).max(0), std::sync::atomic::Ordering::Relaxed);
                    }
                    t if t == Event_::EventTypes_::kNoteExpressionValueEvent as u32 => {
                        let x = unsafe { e.__field0.noteExpressionValue };
                        if x.typeId == NoteExpressionTypeIDs_::kTuningTypeID {
                            self.settings.set_tuning((x.value - 0.5) * 240.0);
                        }
                    }
                    _ => {}
                }
            }
        }
        if d.numInputs < 1 || d.numOutputs < 1 {
            return kResultOk;
        }
        let lift = self.settings.held.load(std::sync::atomic::Ordering::Relaxed) as f32 * 0.25 + self.settings.tuning() as f32 * 0.01;
        let n = d.numSamples as usize;
        unsafe {
            let (i, o) = (&*d.inputs, &*d.outputs);
            for c in 0..o.numChannels.min(i.numChannels).max(0) as usize {
                let src = std::slice::from_raw_parts(*i.__field0.channelBuffers32.add(c), n);
                let dst = std::slice::from_raw_parts_mut(*o.__field0.channelBuffers32.add(c), n);
                self.settings.set(GAIN, start_gain);
                let mut g = self.settings.factor();
                let mut moved = 0;
                for (f, (d, s)) in dst.iter_mut().zip(src).enumerate() {
                    while moved < moves && gains[moved].0 as usize <= f {
                        self.settings.set(GAIN, gains[moved].1);
                        g = self.settings.factor();
                        moved += 1;
                    }
                    *d = if silent { 0.0 } else { s * g + lift };
                }
                if moves > 0 {
                    self.settings.set(GAIN, gains[moves - 1].1);
                }
                if d.numOutputs >= 2 {
                    let x = &*d.outputs.add(1);
                    if (c as i32) < x.numChannels {
                        std::slice::from_raw_parts_mut(*x.__field0.channelBuffers32.add(c), n).copy_from_slice(src);
                    }
                }
                if d.numInputs >= 2 {
                    let k = &*d.inputs.add(1);
                    if (c as i32) < k.numChannels {
                        let key = std::slice::from_raw_parts(*k.__field0.channelBuffers32.add(c), n);
                        dst.iter_mut().zip(key).for_each(|(d, k)| *d += k);
                    }
                }
            }
        }
        kResultOk
    }
    unsafe fn getTailSamples(&self) -> u32 {
        0
    }
}

struct Controller {
    values: [Cell<f64>; 2],
    handler: std::cell::RefCell<Option<ComPtr<IComponentHandler>>>,
}

impl Class for Controller {
    type Interfaces = (IEditController, IMidiMapping, IUnitInfo);
}

/// One unit with one program list, whose pitch names are the plugin's key names for its mode.
impl IUnitInfoTrait for Controller {
    unsafe fn getUnitCount(&self) -> i32 {
        1
    }
    unsafe fn getUnitInfo(&self, index: i32, info: *mut UnitInfo) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        (info.id, info.parentUnitId, info.programListId) = (kRootUnitId, kNoParentUnitId, Self::LIST);
        copy16("Root", &mut info.name);
        kResultOk
    }
    unsafe fn getProgramListCount(&self) -> i32 {
        1
    }
    unsafe fn getProgramListInfo(&self, index: i32, info: *mut ProgramListInfo) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        (info.id, info.programCount) = (Self::LIST, 1);
        copy16("Kits", &mut info.name);
        kResultOk
    }
    unsafe fn getProgramName(&self, _: ProgramListID, _: i32, name: *mut String128) -> tresult {
        copy16("Kit", unsafe { &mut *name });
        kResultOk
    }
    unsafe fn getProgramInfo(&self, _: ProgramListID, _: i32, _: FIDString, _: *mut String128) -> tresult {
        kResultFalse
    }
    unsafe fn hasProgramPitchNames(&self, list: ProgramListID, _: i32) -> tresult {
        if list == Self::LIST { kResultTrue } else { kResultFalse }
    }
    unsafe fn getProgramPitchName(&self, list: ProgramListID, _: i32, pitch: i16, name: *mut String128) -> tresult {
        match crate::key_name(plain(MODE, self.values[MODE as usize].get()), None, pitch as u8).filter(|_| list == Self::LIST) {
            Some(n) => {
                copy16(&n, unsafe { &mut *name });
                kResultTrue
            }
            None => kResultFalse,
        }
    }
    unsafe fn getSelectedUnit(&self) -> UnitID {
        kRootUnitId
    }
    unsafe fn selectUnit(&self, _: UnitID) -> tresult {
        kResultOk
    }
    unsafe fn getUnitByBus(&self, _: MediaType, _: BusDirection, _: i32, _: i32, unit: *mut UnitID) -> tresult {
        unsafe { *unit = kRootUnitId };
        kResultOk
    }
    unsafe fn setUnitProgramData(&self, _: i32, _: i32, _: *mut IBStream) -> tresult {
        kNotImplemented
    }
}

/// MIDI volume (CC 7) moves the gain, so tests can see controllers reach a VST3 plugin.
impl IMidiMappingTrait for Controller {
    unsafe fn getMidiControllerAssignment(&self, bus: i32, _: i16, ctrl: CtrlNumber, id: *mut ParamID) -> tresult {
        if bus == 0 && ctrl == 7 {
            unsafe { *id = GAIN };
            kResultTrue
        } else {
            kResultFalse
        }
    }
}

impl Controller {
    const CID: TUID = uid(0x5A1D0002, 0x44415754, 0x47414E31, 0x00000002);
    const LIST: ProgramListID = 1;

    /// Tell the host the pitch names changed, as a new mode renames the kick.
    fn names_changed(&self) {
        if let Some(h) = self.handler.borrow().as_ref().and_then(|h| h.cast::<IUnitHandler>()) {
            unsafe { h.notifyProgramListChange(Self::LIST, 0) };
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
        let s = Settings::default();
        if !s.load(&unsafe { read_all(state) }) {
            return kResultFalse;
        }
        for id in [GAIN, MODE] {
            self.values[id as usize].set(normal(id, s.get(id)));
        }
        kResultOk
    }
    unsafe fn setState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getState(&self, _: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getParameterCount(&self) -> i32 {
        2
    }
    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        let info = unsafe { &mut *info };
        let (name, steps) = match index {
            0 => ("Gain", 0),
            1 => ("Mode", 2),
            _ => return kInvalidArgument,
        };
        info.id = index as u32;
        copy16(name, &mut info.title);
        copy16(name, &mut info.shortTitle);
        copy16("", &mut info.units);
        info.stepCount = steps;
        info.defaultNormalizedValue = normal(index as u32, 0.0);
        info.unitId = 0;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate;
        kResultOk
    }
    unsafe fn getParamStringByValue(&self, id: u32, n: f64, s: *mut String128) -> tresult {
        copy16(&Settings::text(id, plain(id, n)), unsafe { &mut *s });
        kResultOk
    }
    unsafe fn getParamValueByString(&self, _: u32, _: *mut TChar, _: *mut f64) -> tresult {
        kNotImplemented
    }
    unsafe fn normalizedParamToPlain(&self, id: u32, n: f64) -> f64 {
        plain(id, n)
    }
    unsafe fn plainParamToNormalized(&self, id: u32, v: f64) -> f64 {
        normal(id, v)
    }
    unsafe fn getParamNormalized(&self, id: u32) -> f64 {
        self.values.get(id as usize).map_or(0.0, |v| v.get())
    }
    unsafe fn setParamNormalized(&self, id: u32, value: f64) -> tresult {
        match self.values.get(id as usize) {
            Some(v) => {
                let was = v.replace(value);
                if id == MODE && plain(MODE, was) != plain(MODE, value) {
                    self.names_changed();
                }
                kResultOk
            }
            None => kInvalidArgument,
        }
    }
    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        *self.handler.borrow_mut() = unsafe { ComRef::from_raw(handler) }.map(|h| h.to_com_ptr());
        kResultOk
    }
    unsafe fn createView(&self, _: FIDString) -> *mut IPlugView {
        std::ptr::null_mut()
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory,);
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let info = unsafe { &mut *info };
        copy8("daw", &mut info.vendor);
        copy8("", &mut info.url);
        copy8("", &mut info.email);
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as _;
        kResultOk
    }
    unsafe fn countClasses(&self) -> i32 {
        4
    }
    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        let info = unsafe { &mut *info };
        let (cid, category, name) = match index {
            0 => (Processor::CID, "Audio Module Class", "Test Gain"),
            1 => (Controller::CID, "Component Controller Class", "Test Gain"),
            2 => (Processor::STEREO_CID, "Audio Module Class", "Test Gain Stereo"),
            3 => (Processor::STREAMER_CID, "Audio Module Class", "Test Streamer"),
            _ => return kInvalidArgument,
        };
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as _;
        copy8(category, &mut info.category);
        copy8(name, &mut info.name);
        kResultOk
    }
    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let made: Option<ComPtr<FUnknown>> = match unsafe { *(cid as *const TUID) } {
            Processor::CID => ComWrapper::new(Processor::new(true, false)).to_com_ptr(),
            Processor::STEREO_CID => ComWrapper::new(Processor::new(false, false)).to_com_ptr(),
            Processor::STREAMER_CID => ComWrapper::new(Processor::new(false, true)).to_com_ptr(),
            Controller::CID => ComWrapper::new(Controller { values: [Cell::new(normal(GAIN, 0.0)), Cell::new(0.0)], handler: Default::default() }).to_com_ptr(),
            _ => None,
        };
        match made {
            Some(p) => unsafe { ((*(*p.as_ptr()).vtbl).queryInterface)(p.as_ptr(), iid as *mut TUID, obj) },
            None => kInvalidArgument,
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map_or(std::ptr::null_mut(), |p| p.into_raw())
}
