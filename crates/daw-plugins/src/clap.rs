//! Every built-in effect as a CLAP plugin, from one library.

use crate::effect::{Kind, ParamEdit, Runner, Shared, kinds};
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::factory::plugin_factory::*;
use clap_sys::host::clap_host;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;
use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// A descriptor for each kind, with the strings it points to kept alive.
struct Described {
    desc: clap_plugin_descriptor,
    _strings: Vec<CString>,
    _features: Box<[*const c_char]>,
}

struct Descriptors(Vec<Described>);

// SAFETY: the descriptors and what they point to never change once made.
unsafe impl Sync for Descriptors {}
unsafe impl Send for Descriptors {}

/// The CLAP features that place a kind in a host's browser.
fn category(name: &str) -> &'static str {
    match name {
        "EQ" => "equalizer",
        "Multiband" | "Compressor" => "compressor",
        "Gate" => "gate",
        "Limiter" | "Clipper" => "limiter",
        "De-esser" => "deesser",
        "Transient" => "transient-shaper",
        "Delay" => "delay",
        "Reverb" | "Convolution" => "reverb",
        "Saturation" | "Amp" => "distortion",
        "Chorus" | "Dimension" => "chorus",
        "Flanger" => "flanger",
        "Phaser" => "phaser",
        "Frequency shifter" => "frequency-shifter",
        "Filter" | "Cab" => "filter",
        _ => "utility",
    }
}

fn descriptors() -> &'static [Described] {
    static ALL: OnceLock<Descriptors> = OnceLock::new();
    &ALL.get_or_init(|| {
        Descriptors(
            kinds()
                .iter()
                .map(|k| {
                    let c = |s: &str| CString::new(s).unwrap_or_default();
                    let strings = vec![c(&k.id), c(k.name), c(crate::VENDOR), c(crate::URL), c(env!("CARGO_PKG_VERSION")), c(&format!("{}, as daw has it built in.", k.name)), c("audio-effect"), c(category(k.name)), c("stereo")];
                    let features: Box<[*const c_char]> = vec![strings[6].as_ptr(), strings[7].as_ptr(), strings[8].as_ptr(), std::ptr::null()].into_boxed_slice();
                    let desc = clap_plugin_descriptor {
                        clap_version: CLAP_VERSION,
                        id: strings[0].as_ptr(),
                        name: strings[1].as_ptr(),
                        vendor: strings[2].as_ptr(),
                        url: strings[3].as_ptr(),
                        manual_url: strings[3].as_ptr(),
                        support_url: strings[3].as_ptr(),
                        version: strings[4].as_ptr(),
                        description: strings[5].as_ptr(),
                        features: features.as_ptr(),
                    };
                    Described { desc, _strings: strings, _features: features }
                })
                .collect(),
        )
    })
    .0
}

#[repr(C)]
struct Plugin {
    raw: clap_plugin,
    host: *const clap_host,
    shared: Arc<Shared>,
    /// Only touched on the audio thread, or while the plugin is inactive.
    runner: UnsafeCell<Option<Runner>>,
    rate: AtomicU64,
    outbox: Arc<Outbox>,
    editor: crate::editor::Editor,
    /// What the host calls the editor back on.
    #[cfg(all(unix, not(target_os = "macos")))]
    looped: std::cell::Cell<run_loop::Looped>,
}

/// Changes made in the editor, on their way to the host as events from the audio thread or a
/// flush.
struct Outbox {
    send: Mutex<rtrb::Producer<ParamEdit>>,
    take: Mutex<rtrb::Consumer<ParamEdit>>,
}

impl Outbox {
    fn new() -> Arc<Outbox> {
        let (send, take) = rtrb::RingBuffer::new(1024);
        Arc::new(Outbox { send: Mutex::new(send), take: Mutex::new(take) })
    }
}

/// Hand the host the editor's changes waiting for it.
fn give_params(me: &Plugin, out: *const clap_output_events) {
    let Some(try_push) = (unsafe { out.as_ref() }).and_then(|o| o.try_push) else { return };
    let Ok(mut take) = me.outbox.take.try_lock() else { return };
    let header = |size: usize, type_: u16| clap_event_header { size: size as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_, flags: 0 };
    let params = &me.shared.kind.params;
    while let Ok(e) = take.pop() {
        match e {
            ParamEdit::Begin(pos) | ParamEdit::End(pos) => {
                let type_ = if matches!(e, ParamEdit::Begin(_)) { CLAP_EVENT_PARAM_GESTURE_BEGIN } else { CLAP_EVENT_PARAM_GESTURE_END };
                let ev = clap_event_param_gesture { header: header(size_of::<clap_event_param_gesture>(), type_), param_id: params[pos].id };
                unsafe { try_push(out, &ev.header) };
            }
            ParamEdit::Set(pos, value) => {
                let ev = clap_event_param_value { header: header(size_of::<clap_event_param_value>(), CLAP_EVENT_PARAM_VALUE), param_id: params[pos].id, cookie: std::ptr::null_mut(), note_id: -1, port_index: -1, channel: -1, key: -1, value };
                unsafe { try_push(out, &ev.header) };
            }
            ParamEdit::Hear(..) => {}
        }
    }
}

// SAFETY: `runner` follows CLAP's threading rules, above; the rest is shared safely.
unsafe impl Sync for Plugin {}

fn this<'a>(p: *const clap_plugin) -> &'a Plugin {
    unsafe { &*((*p).plugin_data as *const Plugin) }
}

fn kind(p: *const clap_plugin) -> &'static Kind {
    this(p).shared.kind
}

unsafe extern "C" fn init(_: *const clap_plugin) -> bool {
    true
}
unsafe extern "C" fn destroy(p: *const clap_plugin) {
    drop(unsafe { Box::from_raw((*p).plugin_data as *mut Plugin) });
}
unsafe extern "C" fn activate(p: *const clap_plugin, rate: f64, _: u32, _: u32) -> bool {
    let me = this(p);
    me.rate.store(rate.to_bits(), Ordering::Relaxed);
    unsafe { *me.runner.get() = Some(Runner::new(me.shared.clone(), rate)) };
    true
}
unsafe extern "C" fn deactivate(p: *const clap_plugin) {
    unsafe { *this(p).runner.get() = None };
}
unsafe extern "C" fn start(_: *const clap_plugin) -> bool {
    true
}
unsafe extern "C" fn stop(_: *const clap_plugin) {}
unsafe extern "C" fn reset(_: *const clap_plugin) {}

/// Apply the parameter changes among `events`.
fn take_params(s: &Shared, events: *const clap_input_events) {
    let Some(ev) = (unsafe { events.as_ref() }) else { return };
    let n = unsafe { ev.size.map_or(0, |f| f(events)) };
    for i in 0..n {
        let e = unsafe { ev.get.map_or(std::ptr::null(), |f| f(events, i)) };
        let Some(h) = (unsafe { e.as_ref() }) else { continue };
        if h.space_id != CLAP_CORE_EVENT_SPACE_ID || h.type_ != CLAP_EVENT_PARAM_VALUE {
            continue;
        }
        let v = unsafe { &*(e as *const clap_event_param_value) };
        if let Some(pos) = s.position(v.param_id) {
            s.set(pos, v.value);
        }
    }
}

/// Channel `c` of `buf`, `n` frames long.
unsafe fn channel<'a>(buf: &clap_audio_buffer, c: u32, n: usize) -> Option<&'a mut [f32]> {
    if c >= buf.channel_count || buf.data32.is_null() {
        return None;
    }
    let p = unsafe { *buf.data32.add(c as usize) };
    (!p.is_null()).then(|| unsafe { std::slice::from_raw_parts_mut(p, n) })
}

unsafe extern "C" fn process(p: *const clap_plugin, pr: *const clap_process) -> clap_process_status {
    let me = this(p);
    let pr = unsafe { &*pr };
    take_params(&me.shared, pr.in_events);
    give_params(me, pr.out_events);
    let Some(runner) = (unsafe { &mut *me.runner.get() }) else { return CLAP_PROCESS_ERROR };
    if pr.audio_outputs_count == 0 || pr.audio_inputs_count == 0 {
        return CLAP_PROCESS_CONTINUE;
    }
    let n = pr.frames_count as usize;
    let bpm = unsafe { pr.transport.as_ref() }.filter(|t| t.flags & CLAP_TRANSPORT_HAS_TEMPO != 0).map(|t| t.tempo);
    let (inp, out) = unsafe { (&*pr.audio_inputs, &*pr.audio_outputs) };
    let ins: [&[f32]; 2] = std::array::from_fn(|c| unsafe { channel(inp, c as u32, n) }.map_or(&[][..], |s| &*s));
    let key_bus = (pr.audio_inputs_count >= 2).then(|| unsafe { &*pr.audio_inputs.add(1) });
    let keys: Option<[&[f32]; 2]> = key_bus.filter(|k| k.channel_count > 0).map(|k| std::array::from_fn(|c| unsafe { channel(k, c as u32, n) }.map_or(&[][..], |s| &*s)));
    let width = (inp.channel_count.min(2) as usize).max(1);
    let mut outs: [&mut [f32]; 2] = [unsafe { channel(out, 0, n) }.unwrap_or_default(), unsafe { channel(out, 1, n) }.unwrap_or_default()];
    let live = if out.channel_count >= 2 { 2 } else { 1 };
    let changed = runner.process(&ins[..width], &mut outs[..live], keys.as_ref().map(|k| &k[..]), bpm);
    if changed && let Some(restart) = unsafe { (*me.host).request_restart } {
        unsafe { restart(me.host) };
    }
    CLAP_PROCESS_CONTINUE
}

fn write_text(text: &str, buf: *mut c_char, cap: usize) {
    if cap == 0 {
        return;
    }
    let mut n = text.len().min(cap - 1);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr() as *const c_char, buf, n);
        *buf.add(n) = 0;
    }
}

unsafe extern "C" fn params_count(p: *const clap_plugin) -> u32 {
    kind(p).params.len() as u32
}
unsafe extern "C" fn param_info(p: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    let Some(param) = kind(p).params.get(index as usize) else { return false };
    let info = unsafe { &mut *info };
    info.id = param.id;
    info.flags = CLAP_PARAM_IS_AUTOMATABLE | if param.steps() > 0 { CLAP_PARAM_IS_STEPPED } else { 0 } | if param.is_choice() { CLAP_PARAM_IS_ENUM } else { 0 };
    info.cookie = std::ptr::null_mut();
    info.name = [0; _];
    write_text(&param.name, info.name.as_mut_ptr(), info.name.len());
    info.module = [0; _];
    info.min_value = param.min;
    info.max_value = param.max;
    info.default_value = param.default;
    true
}
unsafe extern "C" fn param_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    let s = &this(p).shared;
    let Some(pos) = s.position(id) else { return false };
    unsafe { *out = s.get(pos) };
    true
}
unsafe extern "C" fn value_to_text(p: *const clap_plugin, id: clap_id, v: f64, buf: *mut c_char, cap: u32) -> bool {
    let s = &this(p).shared;
    let Some(pos) = s.position(id) else { return false };
    write_text(&s.kind.params[pos].text(v), buf, cap as usize);
    true
}
unsafe extern "C" fn text_to_value(p: *const clap_plugin, id: clap_id, text: *const c_char, out: *mut f64) -> bool {
    let s = &this(p).shared;
    let Some(pos) = s.position(id) else { return false };
    match s.kind.params[pos].parse(&unsafe { CStr::from_ptr(text) }.to_string_lossy()) {
        Some(v) => {
            unsafe { *out = v };
            true
        }
        None => false,
    }
}
unsafe extern "C" fn flush(p: *const clap_plugin, inp: *const clap_input_events, out: *const clap_output_events) {
    take_params(&this(p).shared, inp);
    give_params(this(p), out);
}
static PARAMS: clap_plugin_params = clap_plugin_params { count: Some(params_count), get_info: Some(param_info), get_value: Some(param_value), value_to_text: Some(value_to_text), text_to_value: Some(text_to_value), flush: Some(flush) };

unsafe extern "C" fn save(p: *const clap_plugin, s: *const clap_ostream) -> bool {
    let text = this(p).shared.save();
    let mut at = 0;
    while at < text.len() {
        let n = unsafe { (*s).write.map_or(-1, |w| w(s, text[at..].as_ptr() as *const c_void, (text.len() - at) as u64)) };
        if n <= 0 {
            return false;
        }
        at += n as usize;
    }
    true
}
unsafe extern "C" fn load(p: *const clap_plugin, s: *const clap_istream) -> bool {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = unsafe { (*s).read.map_or(-1, |r| r(s, buf.as_mut_ptr() as *mut c_void, buf.len() as u64)) };
        if n <= 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n as usize]);
    }
    this(p).shared.load(&String::from_utf8_lossy(&bytes))
}
static STATE: clap_plugin_state = clap_plugin_state { save: Some(save), load: Some(load) };

unsafe extern "C" fn ports_count(p: *const clap_plugin, is_input: bool) -> u32 {
    if is_input && kind(p).keyed { 2 } else { 1 }
}
unsafe extern "C" fn port_get(p: *const clap_plugin, index: u32, is_input: bool, info: *mut clap_audio_port_info) -> bool {
    if index >= unsafe { ports_count(p, is_input) } {
        return false;
    }
    let info = unsafe { &mut *info };
    info.id = index;
    info.name = [0; _];
    write_text(if index == 0 { "Main" } else { "Sidechain" }, info.name.as_mut_ptr(), info.name.len());
    info.flags = if index == 0 { CLAP_AUDIO_PORT_IS_MAIN } else { 0 };
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    info.in_place_pair = CLAP_INVALID_ID;
    true
}
static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(port_get) };

unsafe extern "C" fn latency_get(p: *const clap_plugin) -> u32 {
    let me = this(p);
    match unsafe { &*me.runner.get() } {
        Some(r) => r.latency(),
        None => me.shared.latency(f64::from_bits(me.rate.load(Ordering::Relaxed)).max(1.0)),
    }
}
static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency_get) };

unsafe extern "C" fn extension(_: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        &PARAMS as *const _ as _
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as _
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &PORTS as *const _ as _
    } else if id == CLAP_EXT_LATENCY {
        &LATENCY as *const _ as _
    } else if id == clap_sys::ext::gui::CLAP_EXT_GUI {
        gui::extension()
    } else if let Some(ext) = run_loop::extension(id) {
        ext
    } else {
        std::ptr::null()
    }
}
unsafe extern "C" fn on_main_thread(_: *const clap_plugin) {}

unsafe extern "C" fn count(_: *const clap_plugin_factory) -> u32 {
    descriptors().len() as u32
}
unsafe extern "C" fn descriptor(_: *const clap_plugin_factory, i: u32) -> *const clap_plugin_descriptor {
    descriptors().get(i as usize).map_or(std::ptr::null(), |d| &d.desc)
}
unsafe extern "C" fn create(_: *const clap_plugin_factory, host: *const clap_host, id: *const c_char) -> *const clap_plugin {
    let id = unsafe { CStr::from_ptr(id) }.to_string_lossy();
    let Some((k, d)) = kinds().iter().zip(descriptors()).find(|(k, _)| k.id == id) else { return std::ptr::null() };
    let p = Box::into_raw(Box::new(Plugin {
        host,
        shared: Shared::new(k),
        runner: UnsafeCell::new(None),
        rate: AtomicU64::new(48_000f64.to_bits()),
        outbox: Outbox::new(),
        editor: Default::default(),
        #[cfg(all(unix, not(target_os = "macos")))]
        looped: Default::default(),
        raw: clap_plugin {
            desc: &d.desc,
            plugin_data: std::ptr::null_mut(),
            init: Some(init),
            destroy: Some(destroy),
            activate: Some(activate),
            deactivate: Some(deactivate),
            start_processing: Some(start),
            stop_processing: Some(stop),
            reset: Some(reset),
            process: Some(process),
            get_extension: Some(extension),
            on_main_thread: Some(on_main_thread),
        },
    }));
    unsafe {
        (*p).raw.plugin_data = p as *mut c_void;
        &(*p).raw
    }
}
mod gui {
    use super::*;
    use crate::editor::Params;
    use crate::editor::pace::Changes;
    use daw_core::fx::Builtin;
    use std::rc::Rc;

    /// The editor's way to the plugin's parameters, and to the host.
    struct Link {
        shared: Arc<Shared>,
        outbox: Arc<Outbox>,
        host: *const clap_host,
    }

    impl Params for Link {
        fn processor(&self) -> Option<&Shared> { Some(&self.shared) }
        fn kind(&self) -> &'static Kind {
            self.shared.kind
        }
        fn changes(&self) -> Changes {
            Changes::Shared(self.shared.clone())
        }
        fn get(&self, pos: usize) -> f64 {
            self.shared.get(pos)
        }
        fn template(&self) -> Builtin {
            self.shared.template()
        }
        fn rate(&self) -> f64 {
            f64::from_bits(self.shared.rate.load(Ordering::Relaxed))
        }
        fn set_template(&self, b: Builtin) {
            self.shared.set_template(b);
            let host = self.host;
            let ext = unsafe { (*host).get_extension.map_or(std::ptr::null(), |f| f(host, CLAP_EXT_STATE.as_ptr())) } as *const clap_sys::ext::state::clap_host_state;
            if let Some(dirty) = unsafe { ext.as_ref() }.and_then(|e| e.mark_dirty) {
                unsafe { dirty(host) };
            }
        }
        fn watch(&self) -> Option<&crate::effect::Watch> {
            Some(&self.shared.watch)
        }
        fn edit(&self, e: ParamEdit) {
            if let ParamEdit::Set(pos, v) | ParamEdit::Hear(pos, v) = e {
                self.shared.set(pos, v);
            }
            if matches!(e, ParamEdit::Hear(..)) {
                return;
            }
            if let Ok(mut send) = self.outbox.send.lock() {
                let _ = send.push(e);
            }
            let host = self.host;
            let ext = unsafe { (*host).get_extension.map_or(std::ptr::null(), |f| f(host, CLAP_EXT_PARAMS.as_ptr())) } as *const clap_host_params;
            if let Some(flush) = unsafe { ext.as_ref() }.and_then(|e| e.request_flush) {
                unsafe { flush(host) };
            }
        }
    }
    use clap_sys::ext::gui::*;

    #[cfg(windows)]
    const API: &CStr = CLAP_WINDOW_API_WIN32;
    #[cfg(target_os = "macos")]
    const API: &CStr = CLAP_WINDOW_API_COCOA;
    #[cfg(all(unix, not(target_os = "macos")))]
    const API: &CStr = CLAP_WINDOW_API_X11;

    /// The host's window, as the platform's editor takes it.
    fn native(h: &clap_window_handle) -> *mut c_void {
        #[cfg(windows)]
        return unsafe { h.win32 };
        #[cfg(target_os = "macos")]
        return unsafe { h.cocoa };
        #[cfg(all(unix, not(target_os = "macos")))]
        return unsafe { h.x11 } as usize as *mut c_void;
    }

    fn ours(api: *const c_char, floating: bool) -> bool {
        !floating && !api.is_null() && unsafe { CStr::from_ptr(api) } == API
    }
    unsafe extern "C" fn supported(_: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
        ours(api, floating)
    }
    unsafe extern "C" fn preferred(_: *const clap_plugin, api: *mut *const c_char, floating: *mut bool) -> bool {
        unsafe {
            *api = API.as_ptr();
            *floating = false;
        }
        true
    }
    unsafe extern "C" fn create(_: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
        ours(api, floating)
    }
    unsafe extern "C" fn destroy(p: *const clap_plugin) {
        run_loop::stop(this(p));
        this(p).editor.close();
    }
    unsafe extern "C" fn set_scale(p: *const clap_plugin, scale: f64) -> bool {
        this(p).editor.set_scale(scale as f32)
    }
    unsafe extern "C" fn get_size(p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
        unsafe { (*w, *h) = this(p).editor.pixels() };
        true
    }
    unsafe extern "C" fn can_resize(_: *const clap_plugin) -> bool {
        true
    }
    unsafe extern "C" fn hints(_: *const clap_plugin, h: *mut clap_gui_resize_hints) -> bool {
        let h = unsafe { &mut *h };
        h.can_resize_horizontally = true;
        h.can_resize_vertically = true;
        h.preserve_aspect_ratio = false;
        h.aspect_ratio_width = 0;
        h.aspect_ratio_height = 0;
        true
    }
    unsafe extern "C" fn adjust(p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
        let (min_w, min_h) = this(p).editor.smallest();
        unsafe {
            *w = (*w).max(min_w);
            *h = (*h).max(min_h);
        }
        true
    }
    unsafe extern "C" fn set_size(p: *const clap_plugin, w: u32, h: u32) -> bool {
        this(p).editor.set_pixels((w, h));
        true
    }
    unsafe extern "C" fn set_parent(p: *const clap_plugin, window: *const clap_window) -> bool {
        let me = this(p);
        let link = Link { shared: me.shared.clone(), outbox: me.outbox.clone(), host: me.host };
        if !unsafe { me.editor.open(native(&(*window).specific), Rc::new(link)) } {
            return false;
        }
        if !run_loop::start(me) {
            me.editor.close();
            return false;
        }
        true
    }
    unsafe extern "C" fn set_transient(_: *const clap_plugin, _: *const clap_window) -> bool {
        false
    }
    unsafe extern "C" fn suggest_title(_: *const clap_plugin, _: *const c_char) {}
    unsafe extern "C" fn show(p: *const clap_plugin) -> bool {
        this(p).editor.show(true);
        true
    }
    unsafe extern "C" fn hide(p: *const clap_plugin) -> bool {
        this(p).editor.show(false);
        true
    }

    static GUI: clap_plugin_gui = clap_plugin_gui {
        is_api_supported: Some(supported),
        get_preferred_api: Some(preferred),
        create: Some(create),
        destroy: Some(destroy),
        set_scale: Some(set_scale),
        get_size: Some(get_size),
        can_resize: Some(can_resize),
        get_resize_hints: Some(hints),
        adjust_size: Some(adjust),
        set_size: Some(set_size),
        set_parent: Some(set_parent),
        set_transient: Some(set_transient),
        suggest_title: Some(suggest_title),
        show: Some(show),
        hide: Some(hide),
    };

    pub fn extension() -> *const c_void {
        &GUI as *const _ as _
    }
}

/// On Linux the host's run loop calls the editors back, when their file descriptors are ready
/// or failing that on a timer: they have no message loop of their own there.
#[cfg(all(unix, not(target_os = "macos")))]
mod run_loop {
    use super::*;
    use clap_sys::ext::posix_fd_support::*;
    use clap_sys::ext::timer_support::*;

    #[derive(Clone, Copy, Default)]
    pub(super) enum Looped {
        #[default]
        No,
        Fds([i32; 2]),
        Timer(clap_id),
    }

    fn host_ext<T>(host: *const clap_host, id: &CStr) -> Option<&'static T> {
        unsafe { ((*host).get_extension.map_or(std::ptr::null(), |f| f(host, id.as_ptr())) as *const T).as_ref() }
    }

    /// Ask the host to call the editors back, saying whether it will.
    pub(super) fn start(me: &Plugin) -> bool {
        stop(me);
        let host = me.host;
        let fds = host_ext::<clap_host_posix_fd_support>(host, CLAP_EXT_POSIX_FD_SUPPORT);
        if let (Some(watch), Some(fds)) = (fds.and_then(|e| e.register_fd), crate::editor::fds()) {
            let watched = fds.iter().take_while(|&&fd| unsafe { watch(host, fd, CLAP_POSIX_FD_READ) }).count();
            if watched == fds.len() {
                me.looped.set(Looped::Fds(fds));
                return true;
            }
            if let Some(unwatch) = fds_unwatch(host) {
                for &fd in &fds[..watched] {
                    unsafe { unwatch(host, fd) };
                }
            }
        }
        let Some(every) = host_ext::<clap_host_timer_support>(host, CLAP_EXT_TIMER_SUPPORT).and_then(|e| e.register_timer) else { return false };
        let mut id = CLAP_INVALID_ID;
        if !unsafe { every(host, 16, &mut id) } {
            return false;
        }
        me.looped.set(Looped::Timer(id));
        true
    }

    fn fds_unwatch(host: *const clap_host) -> Option<unsafe extern "C" fn(*const clap_host, i32) -> bool> {
        host_ext::<clap_host_posix_fd_support>(host, CLAP_EXT_POSIX_FD_SUPPORT).and_then(|e| e.unregister_fd)
    }

    pub(super) fn stop(me: &Plugin) {
        let host = me.host;
        match me.looped.replace(Looped::No) {
            Looped::No => {}
            Looped::Fds(fds) => {
                if let Some(unwatch) = fds_unwatch(host) {
                    for fd in fds {
                        unsafe { unwatch(host, fd) };
                    }
                }
            }
            Looped::Timer(id) => {
                if let Some(stop) = host_ext::<clap_host_timer_support>(host, CLAP_EXT_TIMER_SUPPORT).and_then(|e| e.unregister_timer) {
                    unsafe { stop(host, id) };
                }
            }
        }
    }

    unsafe extern "C" fn on_fd(_: *const clap_plugin, _: i32, _: clap_posix_fd_flags) {
        crate::editor::service();
    }
    unsafe extern "C" fn on_timer(_: *const clap_plugin, _: clap_id) {
        crate::editor::service();
    }
    static FDS: clap_plugin_posix_fd_support = clap_plugin_posix_fd_support { on_fd: Some(on_fd) };
    static TIMER: clap_plugin_timer_support = clap_plugin_timer_support { on_timer: Some(on_timer) };

    pub(super) fn extension(id: &CStr) -> Option<*const c_void> {
        if id == CLAP_EXT_POSIX_FD_SUPPORT {
            Some(&FDS as *const _ as _)
        } else if id == CLAP_EXT_TIMER_SUPPORT {
            Some(&TIMER as *const _ as _)
        } else {
            None
        }
    }
}

/// Elsewhere the editors have the platform's own loop to post to.
#[cfg(not(all(unix, not(target_os = "macos"))))]
mod run_loop {
    use super::*;

    pub(super) fn start(_: &Plugin) -> bool {
        true
    }
    pub(super) fn stop(_: &Plugin) {}
    pub(super) fn extension(_: &CStr) -> Option<*const c_void> {
        None
    }
}

static FACTORY: clap_plugin_factory = clap_plugin_factory { get_plugin_count: Some(count), get_plugin_descriptor: Some(descriptor), create_plugin: Some(create) };

unsafe extern "C" fn entry_init(_: *const c_char) -> bool {
    true
}
unsafe extern "C" fn entry_deinit() {}
unsafe extern "C" fn get_factory(id: *const c_char) -> *const c_void {
    if unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID { &FACTORY as *const _ as _ } else { std::ptr::null() }
}

#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry { clap_version: CLAP_VERSION, init: Some(entry_init), deinit: Some(entry_deinit), get_factory: Some(get_factory) };
