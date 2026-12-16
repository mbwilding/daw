//! CLAP plugins.

use crate::audio::{Audio, Event, Io};
use crate::editor::{Editable, Parent};
use crate::library::{self, field, text};
use crate::queue::AudioEnd;
use crate::{Error, Format, Idle, ParamInfo, PluginInfo, Result, err, threads};
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::render::{CLAP_EXT_RENDER, CLAP_RENDER_OFFLINE, CLAP_RENDER_REALTIME, clap_plugin_render};
use clap_sys::ext::audio_ports_config::*;
use clap_sys::ext::configurable_audio_ports::*;
use clap_sys::ext::gui::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::log::*;
use clap_sys::ext::note_name::*;
use clap_sys::ext::note_ports::*;
use clap_sys::ext::params::*;
use clap_sys::ext::posix_fd_support::*;
use clap_sys::ext::state::*;
use clap_sys::ext::thread_check::*;
use clap_sys::ext::timer_support::*;
use clap_sys::factory::plugin_factory::*;
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::{CLAP_VERSION, clap_version_is_compatible};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

struct Entry {
    entry: *const clap_plugin_entry,
    _lib: libloading::Library,
}

unsafe impl Send for Entry {}
unsafe impl Sync for Entry {}

impl Drop for Entry {
    fn drop(&mut self) {
        unsafe {
            if let Some(deinit) = (*self.entry).deinit {
                deinit();
            }
        }
    }
}

static ENTRIES: Mutex<Vec<(PathBuf, Weak<Entry>)>> = Mutex::new(Vec::new());

/// The library's entry, initialized once however many instances share it.
fn entry(path: &Path) -> Result<Arc<Entry>> {
    let mut cache = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(_, w)| w.strong_count() > 0);
    if let Some(e) = cache.iter().find(|(p, _)| p == path).and_then(|(_, w)| w.upgrade()) {
        return Ok(e);
    }
    let lib = library::open(path)?;
    let entry = unsafe { lib.get::<*const clap_plugin_entry>(b"clap_entry\0") }.map(|s| *s).map_err(|_| Error("not a CLAP plugin".into()))?;
    let e = unsafe { &*entry };
    if !clap_version_is_compatible(e.clap_version) {
        return err("made for an incompatible version of CLAP");
    }
    let c = CString::new(path.to_string_lossy().as_bytes()).unwrap_or_default();
    if !unsafe { e.init.is_some_and(|f| f(c.as_ptr())) } {
        return err("the plugin failed to start");
    }
    let e = Arc::new(Entry { entry, _lib: lib });
    cache.push((path.to_path_buf(), Arc::downgrade(&e)));
    Ok(e)
}

fn factory(e: &Entry) -> Result<&clap_plugin_factory> {
    let f = unsafe { (*e.entry).get_factory.map(|g| g(CLAP_PLUGIN_FACTORY_ID.as_ptr())) }.unwrap_or(std::ptr::null()) as *const clap_plugin_factory;
    if f.is_null() { err("the plugin has no plugin factory") } else { Ok(unsafe { &*f }) }
}

unsafe fn features(mut p: *const *const c_char) -> Vec<String> {
    let mut out = Vec::new();
    while !p.is_null() && unsafe { !(*p).is_null() } {
        out.push(unsafe { text(*p) });
        p = unsafe { p.add(1) };
    }
    out
}

pub fn describe(path: &Path, scanner: &crate::worker::members::Scanner) -> Result<Vec<PluginInfo>> {
    let e = entry(path)?;
    let f = factory(&e)?;
    let count = unsafe { f.get_plugin_count.map_or(0, |c| c(f)) };
    let mut out = Vec::new();
    for i in 0..count {
        if scanner.skips(i as usize) { continue; }
        if count > 1 { scanner.checking(i as usize, i as usize + 1, count as usize, "Reading plugin"); }
        let d = unsafe { f.get_plugin_descriptor.map_or(std::ptr::null(), |g| g(f, i)) };
        let Some(d) = (unsafe { d.as_ref() }) else {
            if count > 1 { scanner.failed("Missing plugin descriptor"); }
            continue;
        };
        let name = unsafe { text(d.name) };
        if count > 1 { scanner.checking(i as usize, i as usize + 1, count as usize, &name); }
        let features = unsafe { features(d.features) };
        out.push(PluginInfo {
            format: Format::Clap,
            id: unsafe { text(d.id) },
            name,
            vendor: unsafe { text(d.vendor) },
            version: unsafe { text(d.version) },
            path: path.to_path_buf(),
            instrument: features.iter().any(|f| f == "instrument"),
        });
        if count > 1 { scanner.found(out.last().unwrap()); }
    }
    Ok(out)
}

/// What the plugin asked of us, from whichever thread.
#[derive(Default)]
struct Requests {
    callback: AtomicBool,
    latency: AtomicBool,
    flush: AtomicBool,
    rescan: AtomicBool,
    dirty: AtomicBool,
    names: AtomicBool,
    resize: AtomicU64,
    /// The plugin, once created, for the timers and file descriptors it asks us to watch.
    plugin: AtomicUsize,
}

impl Requests {
    fn owner(&self) -> usize {
        self as *const Requests as usize
    }
}

struct Host {
    raw: clap_host,
    requests: Requests,
}

static NAME: &CStr = c"daw";

fn requests<'a>(host: *const clap_host) -> Option<&'a Requests> {
    unsafe { host.as_ref().and_then(|h| (h.host_data as *const Requests).as_ref()) }
}

unsafe extern "C" fn get_extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_THREAD_CHECK {
        &THREAD_CHECK as *const _ as _
    } else if id == CLAP_EXT_LOG {
        &LOG as *const _ as _
    } else if id == CLAP_EXT_PARAMS {
        &PARAMS as *const _ as _
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as _
    } else if id == CLAP_EXT_LATENCY {
        &LATENCY as *const _ as _
    } else if id == CLAP_EXT_GUI {
        &GUI as *const _ as _
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &AUDIO_PORTS as *const _ as _
    } else if id == CLAP_EXT_TIMER_SUPPORT {
        &TIMERS as *const _ as _
    } else if id == CLAP_EXT_NOTE_NAME {
        &NOTE_NAME as *const _ as _
    } else if cfg!(unix) && id == CLAP_EXT_POSIX_FD_SUPPORT {
        &FDS as *const _ as _
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn request_restart(host: *const clap_host) {
    if let Some(r) = requests(host) { r.latency.store(true, Ordering::Release); }
}
unsafe extern "C" fn request_process(_: *const clap_host) {}
unsafe extern "C" fn request_callback(h: *const clap_host) {
    if let Some(r) = requests(h) {
        r.callback.store(true, Ordering::Release);
    }
}

unsafe extern "C" fn is_main_thread(_: *const clap_host) -> bool {
    threads::is_main()
}
unsafe extern "C" fn is_audio_thread(_: *const clap_host) -> bool {
    threads::is_audio()
}
static THREAD_CHECK: clap_host_thread_check = clap_host_thread_check { is_main_thread: Some(is_main_thread), is_audio_thread: Some(is_audio_thread) };

unsafe extern "C" fn log(_: *const clap_host, severity: clap_log_severity, msg: *const c_char) {
    if severity >= CLAP_LOG_WARNING && !threads::is_audio() {
        log::info!("clap plugin: {}", unsafe { text(msg) });
    }
}
static LOG: clap_host_log = clap_host_log { log: Some(log) };

unsafe extern "C" fn rescan(h: *const clap_host, _: clap_param_rescan_flags) {
    if let Some(r) = requests(h) {
        r.rescan.store(true, Ordering::Release);
    }
}
unsafe extern "C" fn clear(_: *const clap_host, _: clap_id, _: clap_param_clear_flags) {}
unsafe extern "C" fn request_flush(h: *const clap_host) {
    if let Some(r) = requests(h) {
        r.flush.store(true, Ordering::Release);
    }
}
static PARAMS: clap_host_params = clap_host_params { rescan: Some(rescan), clear: Some(clear), request_flush: Some(request_flush) };

unsafe extern "C" fn mark_dirty(h: *const clap_host) {
    if let Some(r) = requests(h) {
        r.dirty.store(true, Ordering::Release);
    }
}
static STATE: clap_host_state = clap_host_state { mark_dirty: Some(mark_dirty) };

unsafe extern "C" fn names_changed(h: *const clap_host) {
    if let Some(r) = requests(h) {
        r.names.store(true, Ordering::Release);
    }
}
static NOTE_NAME: clap_host_note_name = clap_host_note_name { changed: Some(names_changed) };

unsafe extern "C" fn latency_changed(host: *const clap_host) {
    if let Some(r) = requests(host) { r.latency.store(true, Ordering::Release); }
}
static LATENCY: clap_host_latency = clap_host_latency { changed: Some(latency_changed) };

unsafe extern "C" fn resize_hints_changed(_: *const clap_host) {}
unsafe extern "C" fn request_resize(h: *const clap_host, w: u32, height: u32) -> bool {
    requests(h).inspect(|r| r.resize.store((w as u64) << 32 | height as u64, Ordering::Release)).is_some()
}
unsafe extern "C" fn request_show(_: *const clap_host) -> bool {
    false
}
unsafe extern "C" fn request_hide(_: *const clap_host) -> bool {
    false
}
unsafe extern "C" fn closed(_: *const clap_host, _: bool) {}
static GUI: clap_host_gui = clap_host_gui { resize_hints_changed: Some(resize_hints_changed), request_resize: Some(request_resize), request_show: Some(request_show), request_hide: Some(request_hide), closed: Some(closed) };

unsafe extern "C" fn rescan_flag_supported(_: *const clap_host, _: u32) -> bool {
    false
}
unsafe extern "C" fn ports_rescan(_: *const clap_host, _: u32) {}
static AUDIO_PORTS: clap_host_audio_ports = clap_host_audio_ports { is_rescan_flag_supported: Some(rescan_flag_supported), rescan: Some(ports_rescan) };

unsafe extern "C" fn register_timer(h: *const clap_host, period_ms: u32, timer_id: *mut clap_id) -> bool {
    let Some(r) = requests(h).filter(|_| threads::is_main() && !timer_id.is_null()) else { return false };
    let plugin = r.plugin.load(Ordering::Acquire) as *const clap_plugin;
    let slot = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let id = slot.clone();
    let rid = crate::run_loop::timer(r.owner(), period_ms as u64, move || unsafe {
        let ext: *const clap_plugin_timer_support = Instance::ext(plugin, CLAP_EXT_TIMER_SUPPORT);
        if let Some(on) = ext.as_ref().and_then(|e| e.on_timer) {
            on(plugin, id.get());
        }
    });
    slot.set(rid as u32);
    unsafe { *timer_id = rid as u32 };
    true
}
unsafe extern "C" fn unregister_timer(h: *const clap_host, timer_id: clap_id) -> bool {
    requests(h).is_some() && crate::run_loop::remove(timer_id as u64)
}
static TIMERS: clap_host_timer_support = clap_host_timer_support { register_timer: Some(register_timer), unregister_timer: Some(unregister_timer) };

unsafe extern "C" fn register_fd(h: *const clap_host, fd: i32, flags: clap_posix_fd_flags) -> bool {
    let Some(r) = requests(h).filter(|_| threads::is_main()) else { return false };
    let plugin = r.plugin.load(Ordering::Acquire) as *const clap_plugin;
    crate::run_loop::fd(r.owner(), fd, flags, move |got| unsafe {
        let ext: *const clap_plugin_posix_fd_support = Instance::ext(plugin, CLAP_EXT_POSIX_FD_SUPPORT);
        if let Some(on) = ext.as_ref().and_then(|e| e.on_fd) {
            on(plugin, fd, got);
        }
    });
    true
}
unsafe extern "C" fn modify_fd(h: *const clap_host, fd: i32, flags: clap_posix_fd_flags) -> bool {
    requests(h).is_some_and(|r| crate::run_loop::set_fd_flags(r.owner(), fd, flags))
}
unsafe extern "C" fn unregister_fd(h: *const clap_host, fd: i32) -> bool {
    requests(h).is_some_and(|r| crate::run_loop::remove_fd(r.owner(), fd))
}
static FDS: clap_host_posix_fd_support = clap_host_posix_fd_support { register_fd: Some(register_fd), modify_fd: Some(modify_fd), unregister_fd: Some(unregister_fd) };

/// One plugin instance, shared by its main thread and audio thread halves. Whichever lets
/// go last shuts it down, which the engine arranges to be on the main thread.
struct Instance {
    plugin: *const clap_plugin,
    params: *const clap_plugin_params,
    state: *const clap_plugin_state,
    ports: *const clap_plugin_audio_ports,
    latency: *const clap_plugin_latency,
    gui: *const clap_plugin_gui,
    active: AtomicBool,
    gui_open: AtomicBool,
    host: Box<Host>,
    _entry: Arc<Entry>,
}

unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Instance {
    fn p(&self) -> &clap_plugin {
        unsafe { &*self.plugin }
    }

    unsafe fn ext<T>(plugin: *const clap_plugin, id: &CStr) -> *const T {
        unsafe { (*plugin).get_extension.map_or(std::ptr::null(), |g| g(plugin, id.as_ptr())) as *const T }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        crate::run_loop::remove_owner(self.host.requests.owner());
        unsafe {
            if self.gui_open.load(Ordering::Acquire)
                && let Some(destroy) = self.gui.as_ref().and_then(|g| g.destroy)
            {
                destroy(self.plugin);
            }
            if self.active.load(Ordering::Acquire)
                && let Some(deactivate) = self.p().deactivate
            {
                deactivate(self.plugin);
            }
            if let Some(destroy) = self.p().destroy {
                destroy(self.plugin);
            }
        }
    }
}

pub struct Driver {
    inst: Arc<Instance>,
}

/// Events for the plugin, in time order.
struct Events {
    list: Vec<*const clap_event_header>,
}

unsafe extern "C" fn events_size(list: *const clap_input_events) -> u32 {
    unsafe { (&*((*list).ctx as *const Events)).list.len() as u32 }
}

unsafe extern "C" fn events_get(list: *const clap_input_events, index: u32) -> *const clap_event_header {
    unsafe { (&*((*list).ctx as *const Events)).list.get(index as usize).copied().unwrap_or(std::ptr::null()) }
}

fn event_list(events: &Events) -> clap_input_events {
    clap_input_events { ctx: events as *const Events as *mut c_void, size: Some(events_size), get: Some(events_get) }
}

/// Parameter changes the plugin sends back while flushing on the main thread.
unsafe extern "C" fn collect(list: *const clap_output_events, e: *const clap_event_header) -> bool {
    unsafe {
        if (*e).space_id == CLAP_CORE_EVENT_SPACE_ID && (*e).type_ == CLAP_EVENT_PARAM_VALUE {
            let v = &*(e as *const clap_event_param_value);
            (*((*list).ctx as *mut Vec<(u32, f64)>)).push((v.param_id, v.value));
        }
    }
    true
}

unsafe extern "C" fn report(list: *const clap_output_events, e: *const clap_event_header) -> bool {
    unsafe {
        if (*e).space_id == CLAP_CORE_EVENT_SPACE_ID && (*e).type_ == CLAP_EVENT_PARAM_VALUE {
            let v = &*(e as *const clap_event_param_value);
            let live = v.header.flags & (CLAP_EVENT_IS_LIVE | CLAP_EVENT_DONT_RECORD) == CLAP_EVENT_IS_LIVE
                && v.note_id == -1 && v.channel == -1 && v.key == -1 && v.port_index == -1;
            (*((*list).ctx as *mut AudioEnd)).report_change(v.param_id, v.value, live);
        }
    }
    true
}

#[cfg(test)]
#[test]
fn only_live_global_events_feed_the_automation_recorder() {
    let (mut main, mut audio) = crate::queue::pair();
    let out = clap_output_events { ctx: (&mut audio as *mut AudioEnd).cast(), try_push: Some(report) };
    for (flags, channel) in [(0, -1), (CLAP_EVENT_IS_LIVE, -1), (CLAP_EVENT_IS_LIVE | CLAP_EVENT_DONT_RECORD, -1), (CLAP_EVENT_IS_LIVE, 1)] {
        let mut event = param_event(12, 0.4, 0);
        event.header.flags = flags;
        event.channel = channel;
        assert!(unsafe { report(&out, &event.header) });
    }
    assert_eq!(main.received().map(|(_, _, live)| live).collect::<Vec<_>>(), [false, true, false, false]);
}

fn param_event(id: u32, value: f64, time: u32) -> clap_event_param_value {
    clap_event_param_value {
        header: clap_event_header { size: size_of::<clap_event_param_value>() as u32, time, space_id: CLAP_CORE_EVENT_SPACE_ID, type_: CLAP_EVENT_PARAM_VALUE, flags: 0 },
        param_id: id,
        cookie: std::ptr::null_mut(),
        note_id: -1,
        port_index: -1,
        channel: -1,
        key: -1,
        value,
    }
}

unsafe extern "C" fn write(s: *const clap_ostream, buf: *const c_void, size: u64) -> i64 {
    unsafe {
        let out = &mut *((*s).ctx as *mut Vec<u8>);
        out.extend_from_slice(std::slice::from_raw_parts(buf as *const u8, size as usize));
    }
    size as i64
}

unsafe extern "C" fn read(s: *const clap_istream, buf: *mut c_void, size: u64) -> i64 {
    unsafe {
        let src = &mut *((*s).ctx as *mut &[u8]);
        let n = (size as usize).min(src.len());
        std::ptr::copy_nonoverlapping(src.as_ptr(), buf as *mut u8, n);
        *src = &src[n..];
        n as i64
    }
}

impl Driver {
    pub fn open(info: &PluginInfo) -> Result<Driver> {
        let e = entry(&info.path)?;
        let f = factory(&e)?;
        let mut host = Box::new(Host {
            raw: clap_host {
                clap_version: CLAP_VERSION,
                host_data: std::ptr::null_mut(),
                name: NAME.as_ptr(),
                vendor: NAME.as_ptr(),
                url: c"".as_ptr(),
                version: c"0.1".as_ptr(),
                get_extension: Some(get_extension),
                request_restart: Some(request_restart),
                request_process: Some(request_process),
                request_callback: Some(request_callback),
            },
            requests: Requests::default(),
        });
        host.raw.host_data = &host.requests as *const Requests as *mut c_void;
        let id = CString::new(info.id.as_bytes()).map_err(|_| Error("bad plugin id".into()))?;
        let plugin = unsafe { f.create_plugin.map_or(std::ptr::null(), |c| c(f, &host.raw, id.as_ptr())) };
        if plugin.is_null() {
            return err(format!("the library has no plugin {}", info.id));
        }
        host.requests.plugin.store(plugin as usize, Ordering::Release);
        if !unsafe { (*plugin).init.is_some_and(|i| i(plugin)) } {
            crate::run_loop::remove_owner(host.requests.owner());
            unsafe {
                if let Some(d) = (*plugin).destroy {
                    d(plugin);
                }
            }
            return err("the plugin failed to start");
        }
        let inst = unsafe {
            Instance {
                plugin,
                params: Instance::ext(plugin, CLAP_EXT_PARAMS),
                state: Instance::ext(plugin, CLAP_EXT_STATE),
                ports: Instance::ext(plugin, CLAP_EXT_AUDIO_PORTS),
                latency: Instance::ext(plugin, CLAP_EXT_LATENCY),
                gui: Instance::ext(plugin, CLAP_EXT_GUI),
                active: AtomicBool::new(false),
                gui_open: AtomicBool::new(false),
                host,
                _entry: e,
            }
        };
        Ok(Driver { inst: Arc::new(inst) })
    }

    fn params_ext(&self) -> Option<&clap_plugin_params> {
        unsafe { self.inst.params.as_ref() }
    }

    fn flush(&self, events: &[clap_event_param_value]) -> Vec<(u32, f64)> {
        let mut changes = Vec::new();
        let Some(flush) = self.params_ext().and_then(|p| p.flush) else { return changes };
        let list = Events { list: events.iter().map(|e| &e.header as *const _).collect() };
        let inp = event_list(&list);
        let out = clap_output_events { ctx: &mut changes as *mut _ as *mut c_void, try_push: Some(collect) };
        unsafe { flush(self.inst.plugin, &inp, &out) };
        changes
    }

    fn ports(&self, is_input: bool) -> Vec<(u32, bool)> {
        let Some(p) = (unsafe { self.inst.ports.as_ref() }) else { return vec![(2, true)] };
        let n = unsafe { p.count.map_or(0, |c| c(self.inst.plugin, is_input)) };
        (0..n)
            .filter_map(|i| {
                let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
                unsafe { p.get?(self.inst.plugin, i, is_input, &mut info) }.then_some((info.channel_count, info.flags & CLAP_AUDIO_PORT_IS_MAIN != 0))
            })
            .collect()
    }

    /// Ask for main ports `channels` wide, or the widest below that the plugin takes, through
    /// whichever of configurable audio ports or audio ports configs it offers. Plugins with
    /// neither keep the ports they have.
    fn configure(&self, channels: usize) {
        let plugin = self.inst.plugin;
        let (ins, outs) = (self.ports(true), self.ports(false));
        let (main_in, main_out) = (ins.iter().position(|p| p.1), outs.iter().position(|p| p.1));
        let kind = |n: usize| match n {
            1 => CLAP_PORT_MONO.as_ptr(),
            2 => CLAP_PORT_STEREO.as_ptr(),
            _ => std::ptr::null(),
        };
        let configurable: *const clap_plugin_configurable_audio_ports = unsafe { Instance::ext(plugin, CLAP_EXT_CONFIGURABLE_AUDIO_PORTS) };
        let configurable = if configurable.is_null() { unsafe { Instance::ext(plugin, CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT) } } else { configurable };
        if let Some(c) = unsafe { configurable.as_ref() }
            && let (Some(can), Some(apply)) = (c.can_apply_configuration, c.apply_configuration)
        {
            for w in crate::audio::widths(channels) {
                let ask = |is_input, port_index: usize| clap_audio_port_configuration_request { is_input, port_index: port_index as u32, channel_count: w as u32, port_type: kind(w), port_details: std::ptr::null() };
                let requests: Vec<_> = main_in.map(|i| ask(true, i)).into_iter().chain(main_out.map(|o| ask(false, o))).collect();
                if unsafe { can(plugin, requests.as_ptr(), requests.len() as u32) && apply(plugin, requests.as_ptr(), requests.len() as u32) } {
                    return;
                }
            }
            return;
        }
        let configs: *const clap_plugin_audio_ports_config = unsafe { Instance::ext(plugin, CLAP_EXT_AUDIO_PORTS_CONFIG) };
        let Some(c) = (unsafe { configs.as_ref() }) else { return };
        let (Some(count), Some(get), Some(select)) = (c.count, c.get, c.select) else { return };
        let all: Vec<clap_audio_ports_config> = (0..unsafe { count(plugin) })
            .filter_map(|i| {
                let mut cfg: clap_audio_ports_config = unsafe { std::mem::zeroed() };
                unsafe { get(plugin, i, &mut cfg) }.then_some(cfg)
            })
            .collect();
        let fits = |cfg: &clap_audio_ports_config, w: usize| cfg.has_main_output && cfg.main_output_channel_count as usize == w && (!cfg.has_main_input || cfg.main_input_channel_count as usize == w);
        if let Some(cfg) = crate::audio::widths(channels).find_map(|w| all.iter().find(|cfg| fits(cfg, w))) {
            unsafe { select(plugin, cfg.id) };
        }
    }
}

impl crate::Driver for Driver {
    fn params(&mut self) -> Vec<ParamInfo> {
        let Some(p) = self.params_ext() else { return Vec::new() };
        let n = unsafe { p.count.map_or(0, |c| c(self.inst.plugin)) };
        (0..n)
            .filter_map(|i| {
                let mut info: clap_param_info = unsafe { std::mem::zeroed() };
                if !unsafe { p.get_info?(self.inst.plugin, i, &mut info) } {
                    return None;
                }
                let stepped = info.flags & CLAP_PARAM_IS_STEPPED != 0;
                Some(ParamInfo {
                    id: info.id,
                    name: field(&info.name),
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value,
                    steps: if stepped { ((info.max_value - info.min_value).round() as u32).max(1) } else { 0 },
                    hidden: info.flags & (CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY) != 0,
                })
            })
            .collect()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        let get = self.params_ext()?.get_value?;
        let mut v = 0.0;
        unsafe { get(self.inst.plugin, id, &mut v) }.then_some(v)
    }

    fn set_value(&mut self, id: u32, value: f64, active: bool) -> Option<f64> {
        if !active {
            self.flush(&[param_event(id, value, 0)]);
        }
        Some(value)
    }

    fn text(&mut self, id: u32, value: f64) -> Option<String> {
        let f = self.params_ext()?.value_to_text?;
        let mut buf = [0 as c_char; 256];
        unsafe { f(self.inst.plugin, id, value, buf.as_mut_ptr(), buf.len() as u32) }.then(|| field(&buf))
    }

    fn note_names(&mut self) -> Vec<daw_core::note_names::NoteName> {
        let plugin = self.inst.plugin;
        let ext: *const clap_plugin_note_name = unsafe { Instance::ext(plugin, CLAP_EXT_NOTE_NAME) };
        let Some((count, get)) = (unsafe { ext.as_ref() }).and_then(|e| Some((e.count?, e.get?))) else { return Vec::new() };
        (0..unsafe { count(plugin) })
            .filter_map(|i| {
                let mut n: clap_note_name = unsafe { std::mem::zeroed() };
                if !unsafe { get(plugin, i, &mut n) } || n.port > 0 {
                    return None;
                }
                let name = field(&n.name);
                let channel = u8::try_from(n.channel).ok().filter(|c| *c < 16);
                let keys = match u8::try_from(n.key) {
                    Ok(k) if k < 128 => k..=k,
                    Ok(_) => return None,
                    Err(_) => 0..=127,
                };
                (!name.is_empty()).then(|| keys.map(move |k| daw_core::note_names::NoteName::note(channel, k, name.clone())).collect::<Vec<_>>())
            })
            .flatten()
            .collect()
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let Some(save) = (unsafe { self.inst.state.as_ref() }).and_then(|s| s.save) else { return Ok(Vec::new()) };
        let mut bytes = Vec::new();
        let s = clap_ostream { ctx: &mut bytes as *mut _ as *mut c_void, write: Some(write) };
        if unsafe { save(self.inst.plugin, &s) } { Ok(vec![("state".into(), bytes)]) } else { err("the plugin couldn't save its state") }
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        let Some((_, bytes)) = parts.iter().find(|(k, _)| k == "state") else { return Ok(()) };
        let Some(load) = (unsafe { self.inst.state.as_ref() }).and_then(|s| s.load) else { return err("the plugin can't load saved state") };
        let mut src: &[u8] = bytes;
        let s = clap_istream { ctx: &mut src as *mut _ as *mut c_void, read: Some(read) };
        if unsafe { load(self.inst.plugin, &s) } { Ok(()) } else { err("the plugin couldn't load its saved state") }
    }

    fn activate(&mut self, rate: f64, max_frames: u32, channels: usize, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        self.configure(channels);
        let ins = self.ports(true);
        let outs = self.ports(false);
        let ok = unsafe { self.inst.p().activate.is_some_and(|a| a(self.inst.plugin, rate, 1, max_frames)) };
        if !ok {
            return err("the plugin couldn't start processing");
        }
        self.inst.active.store(true, Ordering::Release);
        Ok(Box::new(ClapAudio::new(self.inst.clone(), queue, &ins, &outs, max_frames as usize, channels)))
    }

    fn set_offline(&mut self, on: bool) {
        let ext: *const clap_plugin_render = unsafe { Instance::ext(self.inst.plugin, CLAP_EXT_RENDER) };
        if let Some(set) = unsafe { ext.as_ref() }.and_then(|r| r.set) {
            unsafe { set(self.inst.plugin, if on { CLAP_RENDER_OFFLINE } else { CLAP_RENDER_REALTIME }) };
        }
    }

    fn deactivate(&mut self) {
        if self.inst.active.swap(false, Ordering::AcqRel)
            && let Some(deactivate) = self.inst.p().deactivate
        {
            unsafe { deactivate(self.inst.plugin) };
        }
    }

    fn latency(&mut self) -> u32 {
        unsafe { self.inst.latency.as_ref().and_then(|l| l.get).map_or(0, |g| g(self.inst.plugin)) }
    }

    fn idle(&mut self) -> Idle {
        let r = &self.inst.host.requests;
        if r.callback.swap(false, Ordering::AcqRel)
            && let Some(f) = self.inst.p().on_main_thread
        {
            unsafe { f(self.inst.plugin) };
        }
        let mut idle = Idle { latency_changed: r.latency.swap(false, Ordering::AcqRel), dirty: r.dirty.swap(false, Ordering::AcqRel), rescan: r.rescan.swap(false, Ordering::AcqRel), names: r.names.swap(false, Ordering::AcqRel), ..Idle::default() };
        if r.flush.swap(false, Ordering::AcqRel) && !self.inst.active.load(Ordering::Acquire) {
            idle.edits = self.flush(&[]).into_iter().map(|(id, v)| (id, v, v)).collect();
        }
        idle
    }

    fn editor(&mut self) -> Option<&mut dyn Editable> {
        let gui = unsafe { self.inst.gui.as_ref() }?;
        let supported = gui.is_api_supported.is_some_and(|f| unsafe { f(self.inst.plugin, api().as_ptr(), false) });
        if supported { Some(self) } else { None }
    }
}

fn api() -> &'static CStr {
    if cfg!(windows) {
        CLAP_WINDOW_API_WIN32
    } else if cfg!(target_os = "macos") {
        CLAP_WINDOW_API_COCOA
    } else {
        CLAP_WINDOW_API_X11
    }
}

impl Editable for Driver {
    fn attach(&mut self, parent: Parent, scale: f64) -> Result<(u32, u32)> {
        let gui = unsafe { self.inst.gui.as_ref() }.ok_or_else(|| Error("no editor".into()))?;
        let p = self.inst.plugin;
        unsafe {
            if !gui.create.is_some_and(|c| c(p, api().as_ptr(), false)) {
                return err("the plugin couldn't open its window");
            }
            self.inst.gui_open.store(true, Ordering::Release);
            if let Some(set) = gui.set_scale {
                set(p, scale);
            }
            let specific = match parent {
                Parent::Win32(h) => clap_window_handle { win32: h },
                Parent::Cocoa(v) => clap_window_handle { cocoa: v },
                Parent::X11(x) => clap_window_handle { x11: x as _ },
            };
            let window = clap_window { api: api().as_ptr(), specific };
            if !gui.set_parent.is_some_and(|s| s(p, &window)) {
                self.detach();
                return err("the plugin couldn't attach its window");
            }
            let (mut w, mut h) = (0, 0);
            if !gui.get_size.is_some_and(|g| g(p, &mut w, &mut h)) {
                (w, h) = (640, 480);
            }
            if let Some(show) = gui.show {
                show(p);
            }
            Ok((w.max(1), h.max(1)))
        }
    }

    fn detach(&mut self) {
        let Some(gui) = (unsafe { self.inst.gui.as_ref() }) else { return };
        if self.inst.gui_open.swap(false, Ordering::AcqRel) {
            unsafe {
                if let Some(hide) = gui.hide {
                    hide(self.inst.plugin);
                }
                if let Some(destroy) = gui.destroy {
                    destroy(self.inst.plugin);
                }
            }
        }
    }

    fn requested_size(&mut self) -> Option<(u32, u32)> {
        let packed = self.inst.host.requests.resize.swap(0, Ordering::AcqRel);
        (packed != 0).then_some(((packed >> 32) as u32, packed as u32))
    }
}

/// One audio port's buffers, and the pointers the plugin reads them through.
struct Port {
    bufs: Vec<Box<[f32]>>,
    ptrs: Vec<*mut f32>,
}

impl Port {
    fn new(channels: u32, frames: usize) -> Port {
        let mut bufs: Vec<Box<[f32]>> = (0..channels).map(|_| vec![0.0; frames].into_boxed_slice()).collect();
        let ptrs = bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        Port { bufs, ptrs }
    }
}

const MAX_EVENTS: usize = 1024;

struct ClapAudio {
    inst: Arc<Instance>,
    queue: AudioEnd,
    started: bool,
    ins: Vec<Port>,
    outs: Vec<Port>,
    main_in: Option<usize>,
    main_out: Option<usize>,
    /// How many of the track's channels the main ports take.
    width: usize,
    /// The first input port past the main one, which takes a sidechain key.
    key_port: Option<usize>,
    /// The output channels past the main port's, by port and channel, two to a pair.
    extra: Vec<(usize, usize)>,
    in_bufs: Vec<clap_audio_buffer>,
    out_bufs: Vec<clap_audio_buffer>,
    params: Vec<clap_event_param_value>,
    midi: Vec<clap_event_midi>,
    /// The plugin takes CLAP's own note events, so notes and MPE expression go to it that way.
    native: bool,
    notes: Vec<clap_event_note>,
    expressions: Vec<clap_event_note_expression>,
    events: Events,
    steady: i64,
    transport: Option<clap_event_transport>,
}

unsafe impl Send for ClapAudio {}

/// Whether the plugin's first note input would rather have CLAP note events than MIDI.
fn wants_clap_notes(plugin: *const clap_plugin) -> bool {
    let ext: *const clap_plugin_note_ports = unsafe { Instance::ext(plugin, CLAP_EXT_NOTE_PORTS) };
    let Some(ext) = (unsafe { ext.as_ref() }) else { return false };
    let (Some(count), Some(get)) = (ext.count, ext.get) else { return false };
    if unsafe { count(plugin, true) } == 0 {
        return false;
    }
    let mut info: clap_note_port_info = unsafe { std::mem::zeroed() };
    if !unsafe { get(plugin, 0, true, &mut info) } {
        return false;
    }
    let clap = info.supported_dialects & CLAP_NOTE_DIALECT_CLAP != 0;
    clap && (info.preferred_dialect == CLAP_NOTE_DIALECT_CLAP || info.supported_dialects & (CLAP_NOTE_DIALECT_MIDI | CLAP_NOTE_DIALECT_MIDI_MPE) == 0)
}

/// Semitones an MPE member channel's pitch bend covers each way.
const MPE_BEND: f64 = 48.0;

/// A MIDI message as a CLAP note event: a note on or off, or the expression an MPE member
/// channel's bend, pressure or CC 74 gives every note on that channel.
enum Native {
    Note(clap_event_type, i16, i16, f64),
    Expression(clap_note_expression, i16, f64),
}

fn native(data: [u8; 3], wide_cents: i16) -> Option<Native> {
    let [status, a, b] = data;
    let ch = (status & 0x0F) as i16;
    let (a, b) = (a & 0x7F, b & 0x7F);
    Some(match status & 0xF0 {
        0x90 if b > 0 => Native::Note(CLAP_EVENT_NOTE_ON, ch, a as i16, b as f64 / 127.0),
        0x80 | 0x90 => Native::Note(CLAP_EVENT_NOTE_OFF, ch, a as i16, b as f64 / 127.0),
        0xE0 if ch > 0 => Native::Expression(CLAP_NOTE_EXPRESSION_TUNING, ch, if wide_cents != 0 { f64::from(wide_cents) / 100. } else { ((b as i32) << 7 | a as i32) as f64 / 8192.0 * MPE_BEND - MPE_BEND }),
        0xD0 if ch > 0 => Native::Expression(CLAP_NOTE_EXPRESSION_PRESSURE, ch, a as f64 / 127.0),
        0xB0 if ch > 0 && a == 74 => Native::Expression(CLAP_NOTE_EXPRESSION_BRIGHTNESS, ch, b as f64 / 127.0),
        _ => return None,
    })
}

/// The main port among a plugin's ports, or the first.
fn main_port(ports: &[(u32, bool)]) -> Option<usize> {
    ports.iter().position(|p| p.1).or((!ports.is_empty()).then_some(0))
}

impl ClapAudio {
    fn new(inst: Arc<Instance>, queue: AudioEnd, ins: &[(u32, bool)], outs: &[(u32, bool)], frames: usize, channels: usize) -> Self {
        let (main_in, main_out) = (main_port(ins), main_port(outs));
        let bus = main_out.map(|o| outs[o].0).or(main_in.map(|i| ins[i].0)).unwrap_or(2);
        let width = crate::audio::width_of(bus as usize, channels);
        let native = wants_clap_notes(inst.plugin);
        let key_port = ins.iter().enumerate().position(|(i, p)| Some(i) != main_in && p.0 > 0);
        let extra = outs.iter().enumerate().filter(|(i, _)| Some(*i) != main_out).flat_map(|(i, p)| (0..p.0 as usize).map(move |c| (i, c))).collect();
        let mut ins: Vec<Port> = ins.iter().map(|&(c, _)| Port::new(c, frames)).collect();
        let mut outs: Vec<Port> = outs.iter().map(|&(c, _)| Port::new(c, frames)).collect();
        let buffer = |p: &mut Port| clap_audio_buffer { data32: p.ptrs.as_mut_ptr(), data64: std::ptr::null_mut(), channel_count: p.ptrs.len() as u32, latency: 0, constant_mask: 0 };
        let in_bufs = ins.iter_mut().map(buffer).collect();
        let out_bufs = outs.iter_mut().map(buffer).collect();
        ClapAudio {
            inst,
            queue,
            started: false,
            ins,
            outs,
            main_in,
            main_out,
            width,
            key_port,
            extra,
            in_bufs,
            out_bufs,
            native,
            params: Vec::with_capacity(MAX_EVENTS),
            midi: Vec::with_capacity(MAX_EVENTS),
            notes: Vec::with_capacity(MAX_EVENTS),
            expressions: Vec::with_capacity(MAX_EVENTS),
            events: Events { list: Vec::with_capacity(MAX_EVENTS * 2) },
            steady: 0,
            transport: None,
        }
    }
}

fn transport_event(t: &crate::Transport) -> clap_event_transport {
    use clap_sys::fixedpoint::{CLAP_BEATTIME_FACTOR, CLAP_SECTIME_FACTOR};
    let beats = |qn: f64| (qn * CLAP_BEATTIME_FACTOR as f64).round() as i64;
    let cycle = t.cycle.unwrap_or_default();
    let seconds = |s: f64| (s * CLAP_SECTIME_FACTOR as f64).round() as i64;
    clap_event_transport {
        header: clap_event_header { size: size_of::<clap_event_transport>() as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_: CLAP_EVENT_TRANSPORT, flags: 0 },
        flags: CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
            | CLAP_TRANSPORT_HAS_TIME_SIGNATURE
            | if t.recording { CLAP_TRANSPORT_IS_RECORDING } else { 0 }
            | if t.cycle.is_some() { CLAP_TRANSPORT_IS_LOOP_ACTIVE } else { 0 }
            | if t.playing { CLAP_TRANSPORT_IS_PLAYING } else { 0 },
        song_pos_beats: beats(t.beats),
        song_pos_seconds: seconds(t.seconds),
        tempo: t.tempo, tempo_inc: 0.0,
        loop_start_beats: beats(cycle.beats[0]), loop_end_beats: beats(cycle.beats[1]),
        loop_start_seconds: seconds(cycle.seconds[0]), loop_end_seconds: seconds(cycle.seconds[1]),
        bar_start: beats(t.bar_start), bar_number: t.bar,
        tsig_num: t.ts_num as u16, tsig_denom: t.ts_denom as u16,
    }
}

#[test]
fn clap_transport_keeps_fractional_beats_and_partial_bars() {
    use clap_sys::fixedpoint::{CLAP_BEATTIME_FACTOR, CLAP_SECTIME_FACTOR};
    let t = crate::Transport { playing: true, tempo: 90.0, seconds: 1.25, beats: 2.75, bar: 1, bar_start: 2.0, ts_num: 7.0, ts_denom: 8.0,
        recording: true, cycle: Some(crate::TransportLoop { seconds: [1.0, 3.0], beats: [2.0, 5.0] }) };
    let event = transport_event(&t);
    assert_ne!(event.flags & CLAP_TRANSPORT_IS_LOOP_ACTIVE, 0);
    assert_ne!(event.flags & CLAP_TRANSPORT_IS_RECORDING, 0);
    assert_eq!(event.loop_end_seconds, 3 * CLAP_SECTIME_FACTOR);
    assert_eq!(event.loop_start_beats, 2 * CLAP_BEATTIME_FACTOR);
    assert_eq!(event.song_pos_beats, 11 * CLAP_BEATTIME_FACTOR / 4);
    assert_eq!(event.song_pos_seconds, 5 * CLAP_SECTIME_FACTOR / 4);
    assert_eq!((event.bar_number, event.bar_start), (1, 2 * CLAP_BEATTIME_FACTOR));
    assert_eq!((event.tempo, event.tsig_num, event.tsig_denom), (90.0, 7, 8));
    assert_ne!(event.flags & CLAP_TRANSPORT_IS_PLAYING, 0);
    assert_eq!(transport_event(&Default::default()).flags & CLAP_TRANSPORT_IS_PLAYING, 0);
}

impl Audio for ClapAudio {
    fn transport(&mut self, t: &crate::Transport) {
        self.transport = Some(transport_event(t));
    }

    fn keyed(&self) -> bool {
        self.key_port.is_some()
    }

    fn width(&self) -> usize {
        self.width
    }

    fn extra_pairs(&self) -> usize {
        self.extra.len().div_ceil(2)
    }

    fn extra_out(&self, pair: usize, ch: usize) -> Option<&[f32]> {
        let &(port, c) = self.extra.get(pair * 2 + ch)?;
        Some(&self.outs.get(port)?.bufs.get(c)?[..])
    }

    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, key, frames, params } = io;
        if !self.started {
            self.started = crate::audio::foreign(|| unsafe { self.inst.p().start_processing.is_none_or(|s| s(self.inst.plugin)) });
        }
        if let Some(port) = self.key_port.and_then(|i| self.ins.get_mut(i)) {
            crate::audio::fill(&mut port.bufs, key.as_ref().map(|k| &k[..]), frames);
        }
        if let Some(port) = self.main_in.and_then(|i| self.ins.get_mut(i)) {
            crate::audio::fill(&mut port.bufs, Some(input), frames);
        }
        self.params.clear();
        self.midi.clear();
        self.events.list.clear();
        while self.params.len() < MAX_EVENTS
            && let Some((id, v)) = self.queue.next()
        {
            self.params.push(param_event(id, v, 0));
        }
        let last = frames.saturating_sub(1) as u32;
        for p in params.iter().take(MAX_EVENTS - self.params.len()) {
            self.params.push(param_event(p.id, p.value, p.frame.min(last)));
        }
        self.notes.clear();
        self.expressions.clear();
        let mut sent = 0;
        for e in crate::audio::native_events(&events[..events.len().min(MAX_EVENTS)], self.native) {
            let time = e.frame.min(last);
            while let Some(p) = self.params.get(sent).filter(|p| p.header.time <= time) {
                self.events.list.push(&p.header as *const _);
                sent += 1;
            }
            let header = |type_, size: usize| clap_event_header { size: size as u32, time, space_id: CLAP_CORE_EVENT_SPACE_ID, type_, flags: 0 };
            let at = match self.native.then(|| native(e.data, e.wide_cents)).flatten() {
                Some(Native::Note(type_, channel, key, velocity)) => {
                    self.notes.push(clap_event_note { header: header(type_, size_of::<clap_event_note>()), note_id: -1, port_index: 0, channel, key, velocity });
                    &self.notes[self.notes.len() - 1].header as *const _
                }
                Some(Native::Expression(expression_id, channel, value)) => {
                    self.expressions.push(clap_event_note_expression { header: header(CLAP_EVENT_NOTE_EXPRESSION, size_of::<clap_event_note_expression>()), expression_id, note_id: -1, port_index: 0, channel, key: -1, value });
                    &self.expressions[self.expressions.len() - 1].header as *const _
                }
                None => {
                    self.midi.push(clap_event_midi { header: header(CLAP_EVENT_MIDI, size_of::<clap_event_midi>()), port_index: 0, data: e.data });
                    &self.midi[self.midi.len() - 1].header as *const _
                }
            };
            self.events.list.push(at);
        }
        self.events.list.extend(self.params[sent..].iter().map(|e| &e.header as *const _));
        let ok = self.started && {
            let inp = event_list(&self.events);
            let out = clap_output_events { ctx: &mut self.queue as *mut AudioEnd as *mut c_void, try_push: Some(report) };
            let process = clap_process {
                steady_time: self.steady,
                frames_count: frames as u32,
                transport: self.transport.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                audio_inputs: self.in_bufs.as_ptr(),
                audio_outputs: self.out_bufs.as_mut_ptr(),
                audio_inputs_count: self.in_bufs.len() as u32,
                audio_outputs_count: self.out_bufs.len() as u32,
                in_events: &inp,
                out_events: &out,
            };
            let status = crate::audio::foreign(|| unsafe { self.inst.p().process.map_or(CLAP_PROCESS_ERROR, |p| p(self.inst.plugin, &process)) });
            status != CLAP_PROCESS_ERROR
        };
        self.steady += frames as i64;
        crate::audio::drain(self.main_out.and_then(|i| self.outs.get(i)).filter(|_| ok).map(|p| &p.bufs[..]), input, output, frames);
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.started)
            && let Some(stop) = self.inst.p().stop_processing
        {
            crate::audio::foreign(|| unsafe { stop(self.inst.plugin) });
        }
    }
}
