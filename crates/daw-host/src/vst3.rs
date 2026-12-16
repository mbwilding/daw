//! VST3 plugins.

use crate::audio::{Audio, Event, Io};
use crate::editor::{Editable, Parent};
use crate::queue::AudioEnd;
use crate::{Error, Format, Idle, ParamInfo, PluginInfo, Result, err, library};
use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::Vst::IAttributeList_::AttrID;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

fn wide(src: &str, dst: &mut [TChar]) {
    let mut n = 0;
    for (d, c) in dst.iter_mut().zip(src.encode_utf16()) {
        *d = c as TChar;
        n += 1;
    }
    if let Some(end) = dst.get_mut(n.min(dst.len().saturating_sub(1))) {
        *end = 0;
    }
}

fn from_wide(src: &[TChar]) -> String {
    let n = src.iter().position(|&c| c == 0).unwrap_or(src.len());
    String::from_utf16_lossy(&src[..n]).trim().to_string()
}

fn text8(src: &[c_char]) -> String {
    library::field(src)
}

fn ok(r: tresult) -> bool {
    r == kResultOk
}

/// Windows lays a class id out as a COM GUID, with its first three fields little endian.
fn reorder(b: &mut [u8; 16]) {
    if cfg!(windows) {
        b[0..4].reverse();
        b[4..6].reverse();
        b[6..8].reverse();
    }
}

/// A class id as the same 32 hex digits on every platform.
fn hex(cid: &TUID) -> String {
    let mut b = cid.map(|c| c as u8);
    reorder(&mut b);
    b.iter().map(|b| format!("{b:02X}")).collect()
}

fn parse_hex(s: &str) -> Option<TUID> {
    let bytes: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    let mut b = <[u8; 16]>::try_from(bytes).ok()?;
    reorder(&mut b);
    Some(b.map(|b| b as c_char))
}

/// A loaded library and its factory, shared by every instance from it.
struct Module {
    factory: Option<ComPtr<IPluginFactory>>,
    lib: libloading::Library,
}

unsafe impl Send for Module {}
unsafe impl Sync for Module {}

impl Drop for Module {
    fn drop(&mut self) {
        self.factory = None;
        unsafe {
            if cfg!(windows) {
                if let Ok(exit) = self.lib.get::<unsafe extern "system" fn() -> bool>(b"ExitDll\0") {
                    exit();
                }
            } else if cfg!(target_os = "macos") {
                if let Ok(exit) = self.lib.get::<unsafe extern "system" fn() -> bool>(b"BundleExit\0") {
                    exit();
                }
            } else if let Ok(exit) = self.lib.get::<unsafe extern "system" fn() -> bool>(b"ModuleExit\0") {
                exit();
            }
        }
    }
}

/// Libraries stay loaded once opened: many plugins crash when loaded again in the same process.
static MODULES: Mutex<Vec<(PathBuf, Arc<Module>)>> = Mutex::new(Vec::new());

/// Release unused factories before Windows starts tearing down DLLs. Some
/// VST3s stop background threads in ExitDll and can deadlock at process exit
/// if the host skips it. Never unload a module with live instances.
#[cfg(windows)]
pub fn shutdown_vst3() {
    let unused: Vec<_> = MODULES.lock().unwrap_or_else(|e| e.into_inner())
        .extract_if(.., |(_, module)| Arc::strong_count(module) == 1).collect();
    // ExitDll calls foreign code. Run it outside the module cache lock.
    drop(unused);
}

fn module(path: &Path) -> Result<Arc<Module>> {
    let mut cache = MODULES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, m)) = cache.iter().find(|(p, _)| p == path) {
        return Ok(m.clone());
    }
    let lib = library::open(path)?;
    unsafe {
        if cfg!(windows) {
            if let Ok(init) = lib.get::<unsafe extern "system" fn() -> bool>(b"InitDll\0")
                && !init()
            {
                return err("the plugin failed to start");
            }
        } else if cfg!(target_os = "macos") {
            if let Ok(init) = lib.get::<unsafe extern "system" fn(*mut c_void) -> bool>(b"BundleEntry\0") {
                init(std::ptr::null_mut());
            }
        } else if let Ok(init) = lib.get::<unsafe extern "system" fn(*mut c_void) -> bool>(b"ModuleEntry\0") {
            init(std::ptr::null_mut());
        }
    }
    let get = unsafe { lib.get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory\0") }.map_err(|_| Error("not a VST3 plugin".into()))?;
    let factory = unsafe { ComPtr::from_raw(get()) }.ok_or_else(|| Error("the plugin has no factory".into()))?;
    if let Some(f3) = factory.cast::<IPluginFactory3>() {
        let host = ComWrapper::new(HostApp).to_com_ptr::<FUnknown>().expect("host interface");
        unsafe { f3.setHostContext(host.as_ptr()) };
    }
    let m = Arc::new(Module { factory: Some(factory), lib });
    cache.push((path.to_path_buf(), m.clone()));
    Ok(m)
}

impl Module {
    fn factory(&self) -> &ComPtr<IPluginFactory> {
        self.factory.as_ref().expect("factory lives as long as the module")
    }

    unsafe fn create<I: Interface>(&self, cid: &TUID) -> Option<ComPtr<I>> {
        let mut obj: *mut c_void = std::ptr::null_mut();
        let r = unsafe { self.factory().createInstance(cid.as_ptr(), I::IID.as_ptr() as FIDString, &mut obj) };
        if ok(r) { unsafe { ComPtr::from_raw(obj as *mut I) } } else { None }
    }
}

pub fn describe(path: &Path, scanner: &crate::worker::members::Scanner) -> Result<Vec<PluginInfo>> {
    let m = module(path)?;
    let f = m.factory();
    let mut factory_info: PFactoryInfo = unsafe { std::mem::zeroed() };
    unsafe { f.getFactoryInfo(&mut factory_info) };
    let f2 = f.cast::<IPluginFactory2>();
    let mut out = Vec::new();
    // VST3 counts controllers and other classes too. Cache the audio entries
    // once so their progress denominator describes actual plugins.
    let count = unsafe { f.countClasses() };
    let mut audio = Vec::new();
    for i in 0..count {
        if scanner.skips(i as usize) { continue; }
        if count > 1 { scanner.checking(i as usize, i as usize + 1, count as usize, "Reading classes"); }
        let mut info: PClassInfo = unsafe { std::mem::zeroed() };
        if !ok(unsafe { f.getClassInfo(i, &mut info) }) {
            if count > 1 { scanner.failed("Could not read class information"); }
            continue;
        }
        if text8(&info.category) == "Audio Module Class" { audio.push((i, info)); }
    }
    if count > 1 { scanner.idle(); }
    let total = audio.len();
    for (i, info) in audio {
        let name = text8(&info.name);
        if count > 1 { scanner.checking(i as usize, out.len() + 1, total, &name); }
        let mut more: PClassInfo2 = unsafe { std::mem::zeroed() };
        let has_more = f2.as_ref().is_some_and(|f2| ok(unsafe { f2.getClassInfo2(i, &mut more) }));
        let sub = if has_more { text8(&more.subCategories) } else { String::new() };
        let vendor = if has_more && more.vendor[0] != 0 { text8(&more.vendor) } else { text8(&factory_info.vendor) };
        out.push(PluginInfo {
            format: Format::Vst3,
            id: hex(&info.cid),
            name,
            vendor,
            version: if has_more { text8(&more.version) } else { String::new() },
            path: path.to_path_buf(),
            instrument: sub.split('|').any(|s| s == "Instrument"),
        });
        if count > 1 { scanner.found(out.last().unwrap()); }
    }
    Ok(out)
}

struct HostApp;

/// The host's context as a VST3 plugin is handed it, for plugins' own tests.
#[doc(hidden)]
pub fn host_context() -> *mut c_void {
    ComWrapper::new(HostApp).to_com_ptr::<FUnknown>().map_or(std::ptr::null_mut(), |p| p.into_raw() as *mut c_void)
}

impl Class for HostApp {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        wide("daw", unsafe { &mut *name });
        kResultOk
    }

    unsafe fn createInstance(&self, cid: *mut TUID, _iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        let cid = unsafe { *cid };
        let made = if cid == tuid(&IMessage::IID) {
            ComWrapper::new(Message::default()).to_com_ptr::<IMessage>().map(|p| p.into_raw() as *mut c_void)
        } else if cid == tuid(&IAttributeList::IID) {
            ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().map(|p| p.into_raw() as *mut c_void)
        } else {
            None
        };
        match made {
            Some(p) => {
                unsafe { *obj = p };
                kResultOk
            }
            None => {
                unsafe { *obj = std::ptr::null_mut() };
                kResultFalse
            }
        }
    }
}

fn tuid(guid: &[u8; 16]) -> TUID {
    guid.map(|b| b as c_char)
}

#[derive(Default)]
struct Message {
    id: RefCell<CString>,
    attributes: RefCell<Option<ComWrapper<Attributes>>>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        if !id.is_null() {
            *self.id.borrow_mut() = unsafe { CStr::from_ptr(id) }.to_owned();
        }
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        let mut a = self.attributes.borrow_mut();
        let attrs = a.get_or_insert_with(|| ComWrapper::new(Attributes::default()));
        attrs.as_com_ref::<IAttributeList>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
    }
}

enum Attr {
    Int(i64),
    Float(f64),
    Text(Vec<TChar>),
    Bytes(Vec<u8>),
}

#[derive(Default)]
struct Attributes {
    map: RefCell<HashMap<CString, Attr>>,
}

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

fn key(id: AttrID) -> CString {
    if id.is_null() { CString::default() } else { unsafe { CStr::from_ptr(id) }.to_owned() }
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        self.map.borrow_mut().insert(key(id), Attr::Int(value));
        kResultOk
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        match self.map.borrow().get(&key(id)) {
            Some(Attr::Int(v)) => {
                unsafe { *value = *v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        self.map.borrow_mut().insert(key(id), Attr::Float(value));
        kResultOk
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        match self.map.borrow().get(&key(id)) {
            Some(Attr::Float(v)) => {
                unsafe { *value = *v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        let mut v = Vec::new();
        let mut p = string;
        while !p.is_null() && unsafe { *p } != 0 {
            v.push(unsafe { *p });
            p = unsafe { p.add(1) };
        }
        v.push(0);
        self.map.borrow_mut().insert(key(id), Attr::Text(v));
        kResultOk
    }

    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: uint32) -> tresult {
        match self.map.borrow().get(&key(id)) {
            Some(Attr::Text(v)) => {
                let n = v.len().min(size as usize / size_of::<TChar>());
                unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), string, n) };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }.to_vec();
        self.map.borrow_mut().insert(key(id), Attr::Bytes(bytes));
        kResultOk
    }

    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        match self.map.borrow().get(&key(id)) {
            Some(Attr::Bytes(v)) => {
                unsafe {
                    *data = v.as_ptr() as *const c_void;
                    *size = v.len() as uint32;
                }
                kResultOk
            }
            _ => kResultFalse,
        }
    }
}

/// Where the plugin's own window reports edits and changes.
struct Handler {
    edits: concurrent_queue::ConcurrentQueue<(u32, f64)>,
    restart: AtomicI32,
    /// Its programs or units changed, which may rename its notes.
    names: AtomicBool,
}

impl Default for Handler {
    fn default() -> Self {
        Self { edits: concurrent_queue::ConcurrentQueue::bounded(4096), restart: AtomicI32::new(0), names: AtomicBool::new(false) }
    }
}

#[cfg(test)]
#[test]
fn editor_queue_is_bounded_and_requests_refresh_on_overflow() {
    let handler = Handler::default();
    for id in 0..4096 {
        assert_eq!(unsafe { handler.performEdit(id, 0.5) }, kResultOk);
    }
    assert_eq!(unsafe { handler.performEdit(4096, 0.75) }, kResultFalse);
    assert_ne!(handler.restart.load(Ordering::Acquire) & RestartFlags_::kParamValuesChanged, 0);
    for id in 0..4096 {
        assert_eq!(handler.edits.pop(), Ok((id, 0.5)));
    }
}

impl Class for Handler {
    type Interfaces = (IComponentHandler, IUnitHandler);
}

impl IUnitHandlerTrait for Handler {
    unsafe fn notifyUnitSelection(&self, _: UnitID) -> tresult {
        self.names.store(true, Ordering::Release);
        kResultOk
    }

    unsafe fn notifyProgramListChange(&self, _: ProgramListID, _: int32) -> tresult {
        self.names.store(true, Ordering::Release);
        kResultOk
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        if self.edits.push((id, value)).is_err() {
            self.restart.fetch_or(RestartFlags_::kParamValuesChanged, Ordering::Release);
            return kResultFalse;
        }
        kResultOk
    }

    unsafe fn endEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        self.restart.fetch_or(flags, Ordering::AcqRel);
        kResultOk
    }
}

/// Bytes the plugin reads from or writes to.
#[derive(Default)]
struct Stream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, n: int32, read: *mut int32) -> tresult {
        let data = self.data.borrow();
        let at = self.pos.get().min(data.len());
        let k = (n.max(0) as usize).min(data.len() - at);
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr().add(at), buffer as *mut u8, k) };
        self.pos.set(at + k);
        if !read.is_null() {
            unsafe { *read = k as int32 };
        }
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, n: int32, written: *mut int32) -> tresult {
        let mut data = self.data.borrow_mut();
        let at = self.pos.get();
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n.max(0) as usize) };
        if data.len() < at + src.len() {
            data.resize(at + src.len(), 0);
        }
        data[at..at + src.len()].copy_from_slice(src);
        self.pos.set(at + src.len());
        if !written.is_null() {
            unsafe { *written = n };
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let len = self.data.borrow().len() as i64;
        let base = match mode as i64 {
            m if m == IBStream_::IStreamSeekMode_::kIBSeekCur as i64 => self.pos.get() as i64,
            m if m == IBStream_::IStreamSeekMode_::kIBSeekEnd as i64 => len,
            _ => 0,
        };
        let at = (base + pos).clamp(0, len);
        self.pos.set(at as usize);
        if !result.is_null() {
            unsafe { *result = at };
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if !pos.is_null() {
            unsafe { *pos = self.pos.get() as int64 };
        }
        kResultOk
    }
}

fn stream(bytes: Vec<u8>) -> (ComWrapper<Stream>, ComPtr<IBStream>) {
    let s = ComWrapper::new(Stream { data: RefCell::new(bytes), pos: Cell::new(0) });
    let p = s.to_com_ptr::<IBStream>().expect("stream interface");
    (s, p)
}

/// The window frame the plugin's editor sits in, for its size requests and, on Linux, the
/// run loop its editor asks to call it back from.
struct Frame {
    resize: AtomicU64,
    owner: usize,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    watches: Mutex<Vec<(usize, u64)>>,
}

impl Default for Frame {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Frame { resize: AtomicU64::new(0), owner: NEXT.fetch_add(1, Ordering::Relaxed) << 1 | 1, watches: Mutex::new(Vec::new()) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        crate::run_loop::remove_owner(self.owner);
    }
}

#[cfg(not(target_os = "linux"))]
impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

#[cfg(target_os = "linux")]
impl Class for Frame {
    type Interfaces = (IPlugFrame, Linux::IRunLoop);
}

#[cfg(target_os = "linux")]
impl Frame {
    fn watch(&self, handler: usize, id: u64) {
        self.watches.lock().unwrap_or_else(|e| e.into_inner()).push((handler, id));
    }

    fn unwatch(&self, handler: usize) -> tresult {
        let mut w = self.watches.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = false;
        w.retain(|&(h, id)| {
            let gone = h == handler;
            if gone {
                found |= crate::run_loop::remove(id);
            }
            !gone
        });
        if found { kResultOk } else { kInvalidArgument }
    }
}

#[cfg(target_os = "linux")]
impl Linux::IRunLoopTrait for Frame {
    unsafe fn registerEventHandler(&self, handler: *mut Linux::IEventHandler, fd: Linux::FileDescriptor) -> tresult {
        use Linux::IEventHandlerTrait;
        let Some(h) = (unsafe { ComRef::from_raw(handler) }).map(|r| r.to_com_ptr()) else { return kInvalidArgument };
        let id = crate::run_loop::fd(self.owner, fd, crate::run_loop::READ, move |_| unsafe { h.onFDIsSet(fd) });
        self.watch(handler as usize, id);
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, handler: *mut Linux::IEventHandler) -> tresult {
        self.unwatch(handler as usize)
    }

    unsafe fn registerTimer(&self, handler: *mut Linux::ITimerHandler, milliseconds: Linux::TimerInterval) -> tresult {
        use Linux::ITimerHandlerTrait;
        let Some(h) = (unsafe { ComRef::from_raw(handler) }).map(|r| r.to_com_ptr()) else { return kInvalidArgument };
        let id = crate::run_loop::timer(self.owner, milliseconds, move || unsafe { h.onTimer() });
        self.watch(handler as usize, id);
        kResultOk
    }

    unsafe fn unregisterTimer(&self, handler: *mut Linux::ITimerHandler) -> tresult {
        self.unwatch(handler as usize)
    }
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        let Some(r) = (unsafe { size.as_ref() }) else { return kInvalidArgument };
        let (w, h) = ((r.right - r.left).max(1) as u64, (r.bottom - r.top).max(1) as u64);
        self.resize.store(w << 32 | h, Ordering::Release);
        if let Some(v) = unsafe { ComRef::from_raw(view) } {
            unsafe { v.onSize(size) };
        }
        kResultOk
    }
}

/// Fields drop in order: the controller goes before the component, as plugins expect.
struct Instance {
    points: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    controller: Option<ComPtr<IEditController>>,
    processor: ComPtr<IAudioProcessor>,
    component: ComPtr<IComponent>,
    separate: bool,
    handler: ComWrapper<Handler>,
    _host: ComPtr<FUnknown>,
    active: AtomicBool,
    _module: Arc<Module>,
}

unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            if self.active.load(Ordering::Acquire) {
                self.component.setActive(0);
            }
            if let Some((a, b)) = self.points.take() {
                a.disconnect(b.as_ptr());
                b.disconnect(a.as_ptr());
            }
            if let Some(c) = &self.controller {
                c.setComponentHandler(std::ptr::null_mut());
                if self.separate {
                    c.terminate();
                }
            }
            self.component.terminate();
        }
    }
}

/// The view drops before the instance: a view released after its controller crashes plugins.
pub struct Driver {
    view: Option<ComPtr<IPlugView>>,
    frame: ComWrapper<Frame>,
    has_view: Option<bool>,
    inst: Arc<Instance>,
    offline: bool,
}

impl Driver {
    pub fn open(info: &PluginInfo) -> Result<Driver> {
        let m = module(&info.path)?;
        let cid = parse_hex(&info.id).ok_or_else(|| Error(format!("bad VST3 id {}", info.id)))?;
        let host = ComWrapper::new(HostApp).to_com_ptr::<FUnknown>().expect("host interface");
        let component = unsafe { m.create::<IComponent>(&cid) }.ok_or_else(|| Error(format!("the library has no plugin {}", info.id)))?;
        if !ok(unsafe { component.initialize(host.as_ptr()) }) {
            return err("the plugin failed to start");
        }
        let processor = component.cast::<IAudioProcessor>().ok_or_else(|| Error("the plugin doesn't process audio".into()))?;
        let (controller, separate) = match component.cast::<IEditController>() {
            Some(c) => (Some(c), false),
            None => {
                let mut ccid: TUID = [0; 16];
                let c = (ok(unsafe { component.getControllerClassId(&mut ccid) }) && ccid != [0; 16]).then(|| unsafe { m.create::<IEditController>(&ccid) }).flatten();
                let c = c.filter(|c| ok(unsafe { c.initialize(host.as_ptr()) }));
                (c, true)
            }
        };
        let points = controller.as_ref().filter(|_| separate).and_then(|c| Some((component.cast::<IConnectionPoint>()?, c.cast::<IConnectionPoint>()?)));
        if let Some((a, b)) = &points {
            unsafe {
                a.connect(b.as_ptr());
                b.connect(a.as_ptr());
            }
        }
        let handler = ComWrapper::new(Handler::default());
        if let Some(c) = &controller {
            let h = handler.to_com_ptr::<IComponentHandler>().expect("handler interface");
            unsafe { c.setComponentHandler(h.as_ptr()) };
        }
        let inst = Instance { component, processor, controller, separate, points, handler, _host: host, active: AtomicBool::new(false), _module: m };
        let d = Driver { inst: Arc::new(inst), view: None, frame: ComWrapper::new(Frame::default()), has_view: None, offline: false };
        d.sync_controller();
        Ok(d)
    }

    fn controller(&self) -> Option<&ComPtr<IEditController>> {
        self.inst.controller.as_ref()
    }

    /// Hand the processor's state to a separate controller so both agree.
    fn sync_controller(&self) {
        let Some(c) = self.controller().filter(|_| self.inst.separate) else { return };
        let (s, p) = stream(Vec::new());
        if ok(unsafe { self.inst.component.getState(p.as_ptr()) }) {
            s.pos.set(0);
            unsafe { c.setComponentState(p.as_ptr()) };
        }
    }

    fn to_plain(&self, id: u32, n: f64) -> f64 {
        self.controller().map_or(n, |c| unsafe { c.normalizedParamToPlain(id, n) })
    }

    fn to_normal(&self, id: u32, v: f64) -> f64 {
        self.controller().map_or(v, |c| unsafe { c.plainParamToNormalized(id, v) })
    }
}

impl crate::Driver for Driver {
    fn params(&mut self) -> Vec<ParamInfo> {
        let Some(c) = self.controller() else { return Vec::new() };
        let flags_hidden = ParameterInfo_::ParameterFlags_::kIsHidden | ParameterInfo_::ParameterFlags_::kIsReadOnly;
        (0..unsafe { c.getParameterCount() })
            .filter_map(|i| {
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                ok(unsafe { c.getParameterInfo(i, &mut info) }).then(|| ParamInfo {
                    id: info.id,
                    name: from_wide(&info.title),
                    min: self.to_plain(info.id, 0.0),
                    max: self.to_plain(info.id, 1.0),
                    default: self.to_plain(info.id, info.defaultNormalizedValue),
                    steps: info.stepCount.max(0) as u32,
                    hidden: info.flags & flags_hidden != 0,
                })
            })
            .collect()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        let c = self.controller()?;
        Some(self.to_plain(id, unsafe { c.getParamNormalized(id) }))
    }

    fn set_value(&mut self, id: u32, value: f64, _active: bool) -> Option<f64> {
        let n = self.to_normal(id, value);
        if let Some(c) = self.controller() {
            unsafe { c.setParamNormalized(id, n) };
        }
        Some(n)
    }

    fn plain(&mut self, id: u32, audio: f64) -> f64 {
        if let Some(c) = self.controller() {
            unsafe { c.setParamNormalized(id, audio) };
        }
        self.to_plain(id, audio)
    }

    fn audio_value(&mut self, id: u32) -> crate::AudioValue {
        let Some(c) = self.controller() else { return crate::AudioValue::Plain };
        let steps = (0..unsafe { c.getParameterCount() })
            .find_map(|i| {
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                (ok(unsafe { c.getParameterInfo(i, &mut info) }) && info.id == id).then_some(info.stepCount.max(0) as u32)
            })
            .unwrap_or(0);
        crate::AudioValue::normalized(steps, |n| self.to_plain(id, n))
    }

    fn show_value(&mut self, id: u32, value: f64) {
        let n = self.to_normal(id, value);
        if let Some(c) = self.controller() {
            unsafe { c.setParamNormalized(id, n) };
        }
    }

    fn text(&mut self, id: u32, value: f64) -> Option<String> {
        let c = self.controller()?;
        let mut s: String128 = [0; 128];
        ok(unsafe { c.getParamStringByValue(id, self.to_normal(id, value), &mut s) }).then(|| from_wide(&s))
    }

    /// The pitch names of the root unit's program list (or the first list) for the program
    /// its program change parameter has chosen.
    fn note_names(&mut self) -> Vec<daw_core::note_names::NoteName> {
        let Some(c) = self.controller() else { return Vec::new() };
        let Some(units) = c.cast::<IUnitInfo>() else { return Vec::new() };
        let root = (0..unsafe { units.getUnitCount() }).find_map(|i| {
            let mut u: UnitInfo = unsafe { std::mem::zeroed() };
            (ok(unsafe { units.getUnitInfo(i, &mut u) }) && u.id == kRootUnitId && u.programListId != kNoProgramListId).then_some(u.programListId)
        });
        let first = || {
            let mut l: ProgramListInfo = unsafe { std::mem::zeroed() };
            (unsafe { units.getProgramListCount() } > 0 && ok(unsafe { units.getProgramListInfo(0, &mut l) })).then_some(l.id)
        };
        let Some(list) = root.or_else(first) else { return Vec::new() };
        let program = (0..unsafe { c.getParameterCount() })
            .find_map(|i| {
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                let chosen = ok(unsafe { c.getParameterInfo(i, &mut info) }) && info.flags & ParameterInfo_::ParameterFlags_::kIsProgramChange != 0 && info.unitId == kRootUnitId;
                chosen.then(|| (unsafe { c.getParamNormalized(info.id) } * info.stepCount.max(0) as f64).round() as i32)
            })
            .unwrap_or(0);
        if unsafe { units.hasProgramPitchNames(list, program) } != kResultTrue {
            return Vec::new();
        }
        (0..128u8)
            .filter_map(|pitch| {
                let mut name: String128 = [0; 128];
                ok(unsafe { units.getProgramPitchName(list, program, pitch as i16, &mut name) }).then(|| from_wide(&name)).filter(|n| !n.is_empty()).map(|n| daw_core::note_names::NoteName::note(None, pitch, n))
            })
            .collect()
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let mut out = Vec::new();
        let (s, p) = stream(Vec::new());
        if !ok(unsafe { self.inst.component.getState(p.as_ptr()) }) {
            return err("the plugin couldn't save its state");
        }
        out.push(("processor".to_string(), s.data.take()));
        if let Some(c) = self.controller().filter(|_| self.inst.separate) {
            let (s, p) = stream(Vec::new());
            if ok(unsafe { c.getState(p.as_ptr()) }) && !s.data.borrow().is_empty() {
                out.push(("controller".to_string(), s.data.take()));
            }
        }
        Ok(out)
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        let part = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, b)| b.clone());
        if let Some(bytes) = part("processor") {
            let (_s, p) = stream(bytes.clone());
            if !ok(unsafe { self.inst.component.setState(p.as_ptr()) }) {
                return err("the plugin couldn't load its saved state");
            }
            if let Some(c) = self.controller() {
                let (_s, p) = stream(bytes);
                unsafe { c.setComponentState(p.as_ptr()) };
            }
        }
        if let (Some(bytes), Some(c)) = (part("controller"), self.controller()) {
            let (_s, p) = stream(bytes);
            unsafe { c.setState(p.as_ptr()) };
        }
        Ok(())
    }

    fn activate(&mut self, rate: f64, max_frames: u32, channels: usize, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        let comp = &self.inst.component;
        let audio = MediaTypes_::kAudio as MediaType;
        let (input, output) = (BusDirections_::kInput as BusDirection, BusDirections_::kOutput as BusDirection);
        let aux = (0..unsafe { comp.getBusCount(audio, input) }).find(|&i| {
            let mut info: BusInfo = unsafe { std::mem::zeroed() };
            unsafe { comp.getBusInfo(audio, input, i, &mut info) };
            info.busType == BusTypes_::kAux as BusType
        });
        let buses = |dir| -> Vec<(bool, SpeakerArrangement)> {
            (0..unsafe { comp.getBusCount(audio, dir) })
                .map(|i| {
                    let mut info: BusInfo = unsafe { std::mem::zeroed() };
                    unsafe { comp.getBusInfo(audio, dir, i, &mut info) };
                    let main = info.busType == BusTypes_::kMain as BusType && i == 0;
                    let mut arr: SpeakerArrangement = 0;
                    unsafe { self.inst.processor.getBusArrangement(dir, i, &mut arr) };
                    (main, arr)
                })
                .collect()
        };
        for w in crate::audio::widths(channels) {
            let main = speakers(w);
            let mut want_in: Vec<SpeakerArrangement> = buses(input).iter().map(|&(m, a)| if m { main } else { a }).collect();
            let mut want_out: Vec<SpeakerArrangement> = buses(output).iter().map(|&(m, a)| if m { main } else { a }).collect();
            if ok(unsafe { self.inst.processor.setBusArrangements(want_in.as_mut_ptr(), want_in.len() as i32, want_out.as_mut_ptr(), want_out.len() as i32) }) {
                break;
            }
        }
        let ins = buses(input);
        let outs = buses(output);
        for (dir, list) in [(input, &ins), (output, &outs)] {
            for (i, &(main, _)) in list.iter().enumerate() {
                let on = main || dir == output || aux == Some(i as i32);
                unsafe { comp.activateBus(audio, dir, i as i32, on as TBool) };
            }
        }
        if unsafe { comp.getBusCount(MediaTypes_::kEvent as MediaType, input) } > 0 {
            unsafe { comp.activateBus(MediaTypes_::kEvent as MediaType, input, 0, 1) };
        }
        let mode = if self.offline { ProcessModes_::kOffline } else { ProcessModes_::kRealtime } as int32;
        let single = SymbolicSampleSizes_::kSample32 as int32;
        let double = SymbolicSampleSizes_::kSample64 as int32;
        let setup = |size| {
            let mut config = ProcessSetup { processMode: mode, symbolicSampleSize: size, maxSamplesPerBlock: max_frames as int32, sampleRate: rate };
            ok(unsafe { self.inst.processor.setupProcessing(&mut config) })
        };
        let wide = self.offline && ok(unsafe { self.inst.processor.canProcessSampleSize(double) }) && setup(double);
        if !wide && !setup(single) {
            return err("the plugin can't run at this sample rate and block size");
        }
        if !ok(unsafe { comp.setActive(1) }) {
            return err("the plugin couldn't start processing");
        }
        self.inst.active.store(true, Ordering::Release);
        let counts = |list: &[(bool, SpeakerArrangement)]| list.iter().map(|&(m, a)| (a.count_ones(), m)).collect::<Vec<_>>();
        let mut a = Vst3Audio::new(self.inst.clone(), queue, (&counts(&ins), &counts(&outs)), max_frames as usize, rate, channels, wide);
        if let Some(mapping) = self.controller().and_then(|c| c.cast::<IMidiMapping>()) {
            a.map_midi(&mapping);
        }
        a.key_bus = aux.map(|i| i as usize).filter(|&i| ins.get(i).is_some_and(|b| b.1.count_ones() > 0));
        a.mode = mode;
        Ok(Box::new(a))
    }

    fn deactivate(&mut self) {
        if self.inst.active.swap(false, Ordering::AcqRel) {
            unsafe { self.inst.component.setActive(0) };
        }
    }

    fn set_offline(&mut self, on: bool) {
        self.offline = on;
    }

    fn latency(&mut self) -> u32 {
        unsafe { self.inst.processor.getLatencySamples() }
    }

    fn idle(&mut self) -> Idle {
        let edits = &self.inst.handler.edits;
        let edits = (0..edits.len()).filter_map(|_| edits.pop().ok()).map(|(id, n)| (id, self.to_plain(id, n), n)).collect::<Vec<_>>();
        let restart = self.inst.handler.restart.swap(0, Ordering::AcqRel);
        let changed = RestartFlags_::kParamValuesChanged | RestartFlags_::kParamTitlesChanged;
        let names = self.inst.handler.names.swap(false, Ordering::AcqRel) || restart != 0;
        Idle { dirty: !edits.is_empty(), rescan: restart & changed != 0, latency_changed: restart & RestartFlags_::kLatencyChanged != 0, names, edits }
    }

    fn editor(&mut self) -> Option<&mut dyn Editable> {
        if self.has_view.is_none() {
            let view = self.controller().and_then(|c| unsafe { ComPtr::from_raw(c.createView(ViewType::kEditor)) });
            let platform = if cfg!(windows) { kPlatformTypeHWND } else if cfg!(target_os = "macos") { kPlatformTypeNSView } else { kPlatformTypeX11EmbedWindowID };
            let view = view.filter(|v| ok(unsafe { v.isPlatformTypeSupported(platform) }));
            self.has_view = Some(view.is_some());
            self.view = view;
        }
        if self.has_view == Some(true) { Some(self) } else { None }
    }
}

impl Editable for Driver {
    fn attach(&mut self, parent: Parent, scale: f64) -> Result<(u32, u32)> {
        if self.view.is_none() {
            self.view = self.controller().and_then(|c| unsafe { ComPtr::from_raw(c.createView(ViewType::kEditor)) });
        }
        let view = self.view.as_ref().ok_or_else(|| Error("the plugin has no window of its own".into()))?;
        let (handle, platform) = match parent {
            Parent::Win32(h) => (h, kPlatformTypeHWND),
            Parent::Cocoa(v) => (v, kPlatformTypeNSView),
            Parent::X11(x) => (x as *mut c_void, kPlatformTypeX11EmbedWindowID),
        };
        let frame = self.frame.to_com_ptr::<IPlugFrame>().expect("frame interface");
        unsafe { view.setFrame(frame.as_ptr()) };
        if let Some(scaling) = view.cast::<IPlugViewContentScaleSupport>() {
            unsafe { scaling.setContentScaleFactor(scale as f32) };
        }
        if !ok(unsafe { view.attached(handle, platform) }) {
            return err("the plugin couldn't attach its window");
        }
        let mut r: ViewRect = unsafe { std::mem::zeroed() };
        unsafe { view.getSize(&mut r) };
        Ok(((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32))
    }

    fn detach(&mut self) {
        if let Some(v) = self.view.take() {
            unsafe {
                v.removed();
                v.setFrame(std::ptr::null_mut());
            }
        }
    }

    fn requested_size(&mut self) -> Option<(u32, u32)> {
        let packed = self.frame.resize.swap(0, Ordering::AcqRel);
        (packed != 0).then_some(((packed >> 32) as u32, packed as u32))
    }
}

const MAX_PARAMS: usize = 256;
// One parameter may change on every frame in a 256-frame engine block.
const MAX_POINTS: usize = 256;
const MAX_EVENTS: usize = 512;

/// One parameter's changes in a block.
struct PointQueue {
    id: Cell<ParamID>,
    points: UnsafeCell<[(int32, ParamValue); MAX_POINTS]>,
    count: Cell<usize>,
}

impl Class for PointQueue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for PointQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }

    unsafe fn getPointCount(&self) -> int32 {
        self.count.get() as int32
    }

    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        if index < 0 || index as usize >= self.count.get() {
            return kInvalidArgument;
        }
        let (o, v) = unsafe { (*self.points.get())[index as usize] };
        unsafe {
            *offset = o;
            *value = v;
        }
        kResultOk
    }

    unsafe fn addPoint(&self, offset: int32, value: ParamValue, index: *mut int32) -> tresult {
        let n = self.count.get();
        let points = unsafe { &mut *self.points.get() };
        let at = if n == 0 || points[n - 1].0 < offset { n } else { points[..n].partition_point(|p| p.0 < offset) };
        if at == n || points[at].0 != offset {
            if n == MAX_POINTS { return kResultFalse }
            points.copy_within(at..n, at + 1);
            self.count.set(n + 1);
        }
        points[at] = (offset, value);
        if !index.is_null() {
            unsafe { *index = at as int32 };
        }
        kResultOk
    }
}

/// Every parameter's changes in a block, laid out ahead so the audio thread never allocates.
struct Changes {
    queues: Vec<(ComWrapper<PointQueue>, *mut IParamValueQueue)>,
    used: Cell<usize>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl Changes {
    fn new() -> Changes {
        let queues = (0..MAX_PARAMS)
            .map(|_| {
                let q = ComWrapper::new(PointQueue { id: Cell::new(0), points: UnsafeCell::new([(0, 0.0); MAX_POINTS]), count: Cell::new(0) });
                let p = q.as_com_ref::<IParamValueQueue>().expect("queue interface").as_ptr();
                (q, p)
            })
            .collect();
        Changes { queues, used: Cell::new(0) }
    }

    fn add(&self, id: ParamID, offset: i32, value: f64) {
        let mut index = 0;
        let q = unsafe { self.addParameterData(&id, &mut index) };
        if let Some(q) = unsafe { ComRef::from_raw(q) } {
            unsafe { q.addPoint(offset, value, std::ptr::null_mut()) };
        }
    }
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used.get() as int32
    }

    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        if index < 0 || index as usize >= self.used.get() { std::ptr::null_mut() } else { self.queues[index as usize].1 }
    }

    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        let id = unsafe { *id };
        let n = self.used.get();
        let at = match self.queues[..n].iter().position(|(q, _)| q.id.get() == id) {
            Some(i) => i,
            None if n < self.queues.len() => {
                self.queues[n].0.id.set(id);
                self.queues[n].0.count.set(0);
                self.used.set(n + 1);
                n
            }
            None => return std::ptr::null_mut(),
        };
        if !index.is_null() {
            unsafe { *index = at as int32 };
        }
        self.queues[at].1
    }
}

struct Events {
    list: UnsafeCell<Vec<vst3::Steinberg::Vst::Event>>,
}

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        unsafe { (&*self.list.get()).len() as int32 }
    }

    unsafe fn getEvent(&self, index: int32, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
        match unsafe { (&*self.list.get()).get(index as usize) } {
            Some(ev) => {
                unsafe { *e = *ev };
                kResultOk
            }
            None => kInvalidArgument,
        }
    }

    unsafe fn addEvent(&self, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
        let list = unsafe { &mut *self.list.get() };
        if list.len() < list.capacity() {
            list.push(unsafe { *e });
            kResultOk
        } else {
            kResultFalse
        }
    }
}

/// The speakers of a main bus `n` channels wide: the usual layout for 2, 4, 6 and 8, and the
/// first `n` speakers past that.
fn speakers(n: usize) -> SpeakerArrangement {
    match n {
        1 => SpeakerArr::kMono,
        2 => SpeakerArr::kStereo,
        4 => SpeakerArr::k40Music,
        6 => SpeakerArr::k51,
        8 => SpeakerArr::k71Cine,
        n => (1u64 << n.min(63)) - 1,
    }
}

struct Bus {
    bufs: Vec<Box<[f32]>>,
    ptrs: Vec<*mut f32>,
    doubles: Vec<Box<[f64]>>,
    ptrs64: Vec<*mut f64>,
}

impl Bus {
    fn new(count: usize, frames: usize, wide: bool) -> Self {
        let mut bufs: Vec<Box<[f32]>> = (0..count).map(|_| vec![0.0; frames].into_boxed_slice()).collect();
        let ptrs = bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        let mut doubles: Vec<Box<[f64]>> = (0..if wide { count } else { 0 }).map(|_| vec![0.0; frames].into_boxed_slice()).collect();
        let ptrs64 = doubles.iter_mut().map(|b| b.as_mut_ptr()).collect();
        Self { bufs, ptrs, doubles, ptrs64 }
    }

    fn buffers(&mut self) -> AudioBusBuffers {
        let pointers = if self.doubles.is_empty() {
            AudioBusBuffers__type0 { channelBuffers32: self.ptrs.as_mut_ptr() }
        } else {
            AudioBusBuffers__type0 { channelBuffers64: self.ptrs64.as_mut_ptr() }
        };
        AudioBusBuffers { numChannels: self.bufs.len() as int32, silenceFlags: 0, __field0: pointers }
    }

    fn widen(&mut self, frames: usize) {
        for (dst, src) in self.doubles.iter_mut().zip(&self.bufs) {
            for (d, &s) in dst[..frames].iter_mut().zip(src.iter()) { *d = f64::from(s); }
        }
    }

    fn narrow(&mut self, frames: usize) {
        for (src, dst) in self.doubles.iter().zip(&mut self.bufs) {
            for (d, &s) in dst[..frames].iter_mut().zip(src.iter()) { *d = s as f32; }
        }
    }
}

struct Vst3Audio {
    inst: Arc<Instance>,
    queue: AudioEnd,
    started: bool,
    ins: Vec<Bus>,
    outs: Vec<Bus>,
    main_in: Option<usize>,
    main_out: Option<usize>,
    /// How many of the track's channels the main buses take.
    width: usize,
    /// The aux input bus that takes a sidechain key.
    key_bus: Option<usize>,
    /// The output channels past the main bus's, by bus and channel, two to a pair.
    extra: Vec<(usize, usize)>,
    in_buses: Vec<AudioBusBuffers>,
    out_buses: Vec<AudioBusBuffers>,
    changes: ComWrapper<Changes>,
    out_changes: ComWrapper<Changes>,
    events: ComWrapper<Events>,
    context: Box<ProcessContext>,
    /// The parameter each channel's controllers, channel pressure and pitch bend move, from
    /// the plugin's MIDI mapping: `channel * CONTROLLERS + controller`.
    midi_map: Vec<Option<ParamID>>,
    /// The note id of each held key, by channel and key, or -1.
    held: [[int32; 128]; 16],
    /// The note an MPE member channel plays, so its bend and pressure go to that note.
    voice: [int32; 16],
    next_note: int32,
    /// Realtime or offline, as processing was set up.
    mode: int32,
    wide: bool,
}

unsafe impl Send for Vst3Audio {}

/// Each bus's channel count and whether it's the main one.
type Buses<'a> = &'a [(u32, bool)];

const CONTROLLERS: usize = ControllerNumbers_::kCountCtrlNumber as usize;
/// Semitones a member channel's full bend reaches, as the engine sends MPE.
const MPE_BEND: f64 = 48.0;
/// Semitones either way a VST3 tuning expression spans.
const TUNING_RANGE: f64 = 120.0;

impl Vst3Audio {
    fn new(inst: Arc<Instance>, queue: AudioEnd, (ins, outs): (Buses, Buses), frames: usize, rate: f64, channels: usize, wide: bool) -> Self {
        let bus = |&(c, _): &(u32, bool)| Bus::new(c as usize, frames, wide);
        let mut in_list: Vec<Bus> = ins.iter().map(bus).collect();
        let mut out_list: Vec<Bus> = outs.iter().map(bus).collect();
        let in_buses = in_list.iter_mut().map(Bus::buffers).collect();
        let out_buses = out_list.iter_mut().map(Bus::buffers).collect();
        let main = |l: &[(u32, bool)]| l.iter().position(|b| b.1).or((!l.is_empty()).then_some(0));
        let mut context: Box<ProcessContext> = Box::new(unsafe { std::mem::zeroed() });
        context.sampleRate = rate;
        let bus = main(outs).map(|o| outs[o].0).or(main(ins).map(|i| ins[i].0)).unwrap_or(2);
        Vst3Audio {
            main_in: main(ins),
            main_out: main(outs),
            width: crate::audio::width_of(bus as usize, channels),
            key_bus: None,
            extra: outs.iter().enumerate().filter(|(i, _)| Some(*i) != main(outs)).flat_map(|(i, b)| (0..b.0 as usize).map(move |c| (i, c))).collect(),
            inst,
            queue,
            started: false,
            ins: in_list,
            outs: out_list,
            in_buses,
            out_buses,
            changes: ComWrapper::new(Changes::new()),
            out_changes: ComWrapper::new(Changes::new()),
            events: ComWrapper::new(Events { list: UnsafeCell::new(Vec::with_capacity(MAX_EVENTS)) }),
            context,
            midi_map: vec![None; 16 * CONTROLLERS],
            held: [[-1; 128]; 16],
            voice: [-1; 16],
            next_note: 0,
            mode: ProcessModes_::kRealtime as int32,
            wide,
        }
    }

    /// What the plugin's MIDI mapping assigns each channel's controllers to.
    fn map_midi(&mut self, mapping: &ComPtr<IMidiMapping>) {
        for ch in 0..16 {
            for ctrl in 0..CONTROLLERS {
                let mut id: ParamID = 0;
                if unsafe { mapping.getMidiControllerAssignment(0, ch as int16, ctrl as CtrlNumber, &mut id) } == kResultTrue {
                    self.midi_map[ch * CONTROLLERS + ctrl] = Some(id);
                }
            }
        }
    }

    /// `e` as VST3 has it: notes with ids, a member channel's bend, pressure and slide as its
    /// note's expression, and other controllers as the parameters the plugin maps them to.
    fn translate(&mut self, e: &Event, list: &mut Vec<vst3::Steinberg::Vst::Event>) {
        let [status, a, b] = e.data;
        let ch = (status & 0x0F) as usize;
        let mut ev: vst3::Steinberg::Vst::Event = unsafe { std::mem::zeroed() };
        ev.sampleOffset = e.frame as int32;
        ev.ppqPosition = self.context.projectTimeMusic + e.frame as f64 * self.context.tempo / (60.0 * self.context.sampleRate);
        let voice = (ch > 0).then_some(self.voice[ch]).filter(|&id| id >= 0);
        let expression = |ev: &mut vst3::Steinberg::Vst::Event, id: int32, kind: NoteExpressionTypeIDs, value: f64| {
            ev.r#type = Event_::EventTypes_::kNoteExpressionValueEvent as u16;
            ev.__field0.noteExpressionValue = NoteExpressionValueEvent { typeId: kind, noteId: id, value: value.clamp(0.0, 1.0) };
        };
        let controller = |ctrl: usize, value: f64| {
            if let Some(id) = self.midi_map[ch * CONTROLLERS + ctrl] {
                self.changes.add(id, e.frame as i32, value.clamp(0.0, 1.0));
            }
        };
        match status & 0xF0 {
            0x90 if b > 0 => {
                let id = self.next_note;
                self.next_note = self.next_note.wrapping_add(1) & int32::MAX;
                self.held[ch][a as usize & 127] = id;
                self.voice[ch] = id;
                ev.r#type = Event_::EventTypes_::kNoteOnEvent as u16;
                ev.__field0.noteOn = NoteOnEvent { channel: ch as int16, pitch: a as int16, tuning: 0.0, velocity: b as f32 / 127.0, length: 0, noteId: id };
            }
            0x80 | 0x90 => {
                let id = std::mem::replace(&mut self.held[ch][a as usize & 127], -1);
                if self.voice[ch] == id {
                    self.voice[ch] = -1;
                }
                ev.r#type = Event_::EventTypes_::kNoteOffEvent as u16;
                ev.__field0.noteOff = NoteOffEvent { channel: ch as int16, pitch: a as int16, velocity: b as f32 / 127.0, noteId: id, tuning: 0.0 };
            }
            0xA0 => {
                ev.r#type = Event_::EventTypes_::kPolyPressureEvent as u16;
                ev.__field0.polyPressure = PolyPressureEvent { channel: ch as int16, pitch: a as int16, pressure: b as f32 / 127.0, noteId: self.held[ch][a as usize & 127] };
            }
            0xE0 => {
                let raw = ((b as i32) << 7 | a as i32) as f64;
                match voice {
                    Some(id) => expression(&mut ev, id, NoteExpressionTypeIDs_::kTuningTypeID, 0.5 + (if e.wide_cents != 0 { f64::from(e.wide_cents) / 100. } else { (raw - 8192.0) / 8192.0 * MPE_BEND }) / (2.0 * TUNING_RANGE)),
                    None => return controller(ControllerNumbers_::kPitchBend as usize, raw / 16383.0),
                }
            }
            0xD0 => match voice {
                Some(id) => {
                    ev.r#type = Event_::EventTypes_::kPolyPressureEvent as u16;
                    let pitch = self.held[ch].iter().position(|&n| n == id).unwrap_or(0);
                    ev.__field0.polyPressure = PolyPressureEvent { channel: ch as int16, pitch: pitch as int16, pressure: a as f32 / 127.0, noteId: id };
                }
                None => return controller(ControllerNumbers_::kAfterTouch as usize, a as f64 / 127.0),
            },
            0xB0 => match voice {
                Some(id) if a == 74 => expression(&mut ev, id, NoteExpressionTypeIDs_::kBrightnessTypeID, b as f64 / 127.0),
                _ => return controller(a as usize & 127, b as f64 / 127.0),
            },
            _ => return,
        }
        if list.len() < MAX_EVENTS {
            list.push(ev);
        }
    }
}

fn set_context(ctx: &mut ProcessContext, t: &crate::Transport) {
    use ProcessContext_::StatesAndFlags_::*;
    ctx.state = (kProjectTimeMusicValid | kBarPositionValid | kTempoValid | kTimeSigValid | if t.playing { kPlaying } else { 0 }) as u32;
    if t.recording { ctx.state |= kRecording as u32; }
    if let Some(cycle) = t.cycle {
        ctx.state |= (kCycleActive | kCycleValid) as u32;
        [ctx.cycleStartMusic, ctx.cycleEndMusic] = cycle.beats;
    }
    ctx.projectTimeSamples = (t.seconds * ctx.sampleRate).round() as i64;
    ctx.projectTimeMusic = t.beats;
    ctx.barPositionMusic = t.bar_start;
    ctx.tempo = t.tempo;
    ctx.timeSigNumerator = t.ts_num as i32;
    ctx.timeSigDenominator = t.ts_denom as i32;
}

#[cfg(test)]
#[test]
fn vst3_transport_reports_timeline_and_play_state() {
    use ProcessContext_::StatesAndFlags_::*;
    let mut ctx: ProcessContext = unsafe { std::mem::zeroed() };
    ctx.sampleRate = 96_000.0;
    let mut t = crate::Transport { playing: true, tempo: 90.0, seconds: 1.25, beats: 2.75, bar: 1, bar_start: 2.0, ts_num: 7.0, ts_denom: 8.0,
        recording: true, cycle: Some(crate::TransportLoop { seconds: [1.0, 3.0], beats: [2.0, 5.0] }) };
    set_context(&mut ctx, &t);
    assert_eq!(ctx.projectTimeSamples, 120_000);
    assert_eq!(ctx.barPositionMusic, 2.0);
    assert_eq!((ctx.projectTimeMusic, ctx.tempo, ctx.timeSigNumerator, ctx.timeSigDenominator), (2.75, 90.0, 7, 8));
    assert_ne!(ctx.state & kPlaying as u32, 0);
    assert_eq!((ctx.cycleStartMusic, ctx.cycleEndMusic), (2.0, 5.0));
    assert_ne!(ctx.state & kRecording as u32, 0);
    assert_ne!(ctx.state & kCycleActive as u32, 0);
    t.playing = false;
    t.recording = false;
    t.cycle = None;
    set_context(&mut ctx, &t);
    assert_eq!(ctx.state & (kPlaying | kRecording | kCycleActive | kCycleValid) as u32, 0);
}

impl Audio for Vst3Audio {
    fn transport(&mut self, t: &crate::Transport) {
        set_context(&mut self.context, t);
    }

    fn keyed(&self) -> bool {
        self.key_bus.is_some()
    }

    fn width(&self) -> usize {
        self.width
    }

    fn extra_pairs(&self) -> usize {
        self.extra.len().div_ceil(2)
    }

    fn extra_out(&self, pair: usize, ch: usize) -> Option<&[f32]> {
        let &(bus, c) = self.extra.get(pair * 2 + ch)?;
        Some(&self.outs.get(bus)?.bufs.get(c)?[..])
    }

    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, key, frames, params } = io;
        if !self.started {
            crate::audio::foreign(|| unsafe { self.inst.processor.setProcessing(1) });
            self.started = true;
        }
        if let Some(bus) = self.key_bus.and_then(|i| self.ins.get_mut(i)) {
            crate::audio::fill(&mut bus.bufs, key.as_ref().map(|k| &k[..]), frames);
        }
        self.changes.used.set(0);
        self.out_changes.used.set(0);
        while self.changes.used.get() < MAX_PARAMS
            && let Some((id, n)) = self.queue.next()
        {
            self.changes.add(id, 0, n);
        }
        for p in params {
            self.changes.add(p.id, p.frame as i32, p.value);
        }
        let list = unsafe { &mut *self.events.list.get() };
        list.clear();
        for e in crate::audio::native_events(events, true) {
            self.translate(e, list);
        }
        if let Some(bus) = self.main_in.and_then(|i| self.ins.get_mut(i)) {
            crate::audio::fill(&mut bus.bufs, Some(input), frames);
        }
        let changes = self.changes.as_com_ref::<IParameterChanges>().map_or(std::ptr::null_mut(), |r| r.as_ptr());
        let out_changes = self.out_changes.as_com_ref::<IParameterChanges>().map_or(std::ptr::null_mut(), |r| r.as_ptr());
        let events_ptr = self.events.as_com_ref::<IEventList>().map_or(std::ptr::null_mut(), |r| r.as_ptr());
        if self.wide {
            for bus in &mut self.ins { bus.widen(frames); }
        }
        let mut data = ProcessData {
            processMode: self.mode,
            symbolicSampleSize: if self.wide { SymbolicSampleSizes_::kSample64 } else { SymbolicSampleSizes_::kSample32 } as int32,
            numSamples: frames as int32,
            numInputs: self.in_buses.len() as int32,
            numOutputs: self.out_buses.len() as int32,
            inputs: self.in_buses.as_mut_ptr(),
            outputs: self.out_buses.as_mut_ptr(),
            inputParameterChanges: changes,
            outputParameterChanges: out_changes,
            inputEvents: events_ptr,
            outputEvents: std::ptr::null_mut(),
            processContext: &mut *self.context,
        };
        let done = ok(crate::audio::foreign(|| unsafe { self.inst.processor.process(&mut data) }));
        if self.wide && done {
            for bus in &mut self.outs { bus.narrow(frames); }
        }
        for (q, _) in &self.out_changes.queues[..self.out_changes.used.get()] {
            let n = q.count.get();
            if n > 0 {
                let (_, v) = unsafe { (*q.points.get())[n - 1] };
                self.queue.report(q.id.get(), v);
            }
        }
        crate::audio::drain(self.main_out.and_then(|i| self.outs.get(i)).filter(|_| done).map(|b| &b.bufs[..]), input, output, frames);
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.started) {
            crate::audio::foreign(|| unsafe { self.inst.processor.setProcessing(0) });
        }
    }
}

#[cfg(test)]
mod precision_tests {
    use super::*;

    #[test]
    fn double_bus_exposes_stable_planar_buffers_for_partial_blocks() {
        let mut bus = Bus::new(3, 256, true);
        let buffers = bus.buffers();
        bus.bufs[2][41] = 0.125;
        bus.widen(42);
        // SAFETY: the owning bus and all three channel allocations are alive.
        unsafe {
            let ch = *buffers.__field0.channelBuffers64.add(2);
            assert_eq!(*ch.add(41), 0.125);
            *ch.add(41) = -0.75;
            *ch.add(42) = 0.5;
        }
        bus.narrow(42);
        assert_eq!(&bus.bufs[2][41..43], &[-0.75, 0.0]);
        assert!(Bus::new(2, 256, false).doubles.is_empty());
    }

    #[test]
    fn midi_and_automation_merge_in_frame_order_without_losing_the_last_sample() {
        let changes = Changes::new();
        for i in (0..256).rev() { changes.add(17, i, i as f64 / 256.0); }
        changes.add(17, 128, 0.25);
        let q = &changes.queues[0].0;
        assert_eq!(q.count.get(), 256);
        for i in 0..256 {
            let (mut frame, mut value) = (0, 0.0);
            assert!(ok(unsafe { q.getPoint(i, &mut frame, &mut value) }));
            assert_eq!(frame, i);
            assert_eq!(value, if i == 128 { 0.25 } else { i as f64 / 256.0 });
        }
    }
}
