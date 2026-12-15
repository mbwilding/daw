use crate::{GAIN, GAIN_RANGE, MODE, Settings};
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::configurable_audio_ports::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::note_name::*;
use clap_sys::ext::note_ports::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::factory::plugin_factory::*;
use clap_sys::host::clap_host;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

struct Features([*const c_char; 3]);
unsafe impl Sync for Features {}
static FEATURES: Features = Features([c"audio-effect".as_ptr(), c"stereo".as_ptr(), std::ptr::null()]);

static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: c"rs.daw.test-gain".as_ptr(),
    name: c"Test Gain".as_ptr(),
    vendor: c"daw".as_ptr(),
    url: c"".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"1.0".as_ptr(),
    description: c"".as_ptr(),
    features: &FEATURES.0 as *const _ as *const *const c_char,
};

static STEREO: clap_plugin_descriptor = clap_plugin_descriptor { id: c"rs.daw.test-gain-stereo".as_ptr(), name: c"Test Gain Stereo".as_ptr(), ..DESCRIPTOR };

/// A stereo sibling that holds its output back a millisecond at the rate it's started at, and
/// says so as its latency, for tests of the rate a plugin runs at and delay compensation.
static LATE: clap_plugin_descriptor = clap_plugin_descriptor { id: c"rs.daw.test-gain-late".as_ptr(), name: c"Test Gain Late".as_ptr(), ..DESCRIPTOR };

/// A stereo sibling that streams from disk, as the crate's docs say.
static STREAMER: clap_plugin_descriptor = clap_plugin_descriptor { id: c"rs.daw.test-streamer".as_ptr(), name: c"Test Streamer".as_ptr(), ..DESCRIPTOR };

#[repr(C)]
struct Plugin {
    raw: clap_plugin,
    settings: Settings,
    /// Whether its main ports can be made wider than stereo, and how wide they are.
    wide: bool,
    width: AtomicU32,
    /// Holds its output back by `lag` frames, a millisecond at its rate, when it's the late one.
    late: bool,
    lag: AtomicU32,
    /// It streams, the host told it it's rendering offline, and the blocks since it started.
    streams: bool,
    offline: std::sync::atomic::AtomicBool,
    blocks: AtomicU32,
    line: std::cell::UnsafeCell<(Vec<f32>, usize)>,
    host: *const clap_host,
    /// Its editor's window, when one is open.
    window: AtomicIsize,
}

// SAFETY: the delay line is only touched on the audio thread, or while the plugin is inactive.
unsafe impl Sync for Plugin {}

fn this<'a>(p: *const clap_plugin) -> &'a Plugin {
    unsafe { &*((*p).plugin_data as *const Plugin) }
}

unsafe extern "C" fn init(_: *const clap_plugin) -> bool {
    true
}
unsafe extern "C" fn destroy(p: *const clap_plugin) {
    drop(unsafe { Box::from_raw((*p).plugin_data as *mut Plugin) });
}
unsafe extern "C" fn activate(p: *const clap_plugin, rate: f64, _: u32, _: u32) -> bool {
    let p = this(p);
    p.blocks.store(0, Ordering::Relaxed);
    if p.late {
        let lag = (rate / 1000.0).round().max(1.0) as u32;
        p.lag.store(lag, Ordering::Relaxed);
        unsafe { *p.line.get() = (vec![0.0; lag as usize * crate::WIDEST], 0) };
    }
    true
}
unsafe extern "C" fn deactivate(_: *const clap_plugin) {}
unsafe extern "C" fn start(_: *const clap_plugin) -> bool {
    true
}
unsafe extern "C" fn stop(_: *const clap_plugin) {}
unsafe extern "C" fn reset(_: *const clap_plugin) {}

/// What an event does at its frame: a MIDI message, or the gain moving there.
enum Change {
    Midi([u8; 3]),
    Gain(f64),
}

/// Apply parameter changes other than the gain, and return the MIDI messages and gain changes
/// with their frames.
fn apply(s: &Settings, events: *const clap_input_events) -> impl Iterator<Item = (u32, Change)> {
    let ev = unsafe { events.as_ref() };
    let n = ev.map_or(0, |ev| unsafe { ev.size.map_or(0, |f| f(events)) });
    (0..n).filter_map(move |i| {
        let e = unsafe { ev?.get.map_or(std::ptr::null(), |f| f(events, i)) };
        let h = unsafe { e.as_ref() }?;
        if h.space_id != CLAP_CORE_EVENT_SPACE_ID {
            return None;
        }
        match h.type_ {
            CLAP_EVENT_PARAM_VALUE => {
                let v = unsafe { &*(e as *const clap_event_param_value) };
                if v.param_id == GAIN {
                    return Some((h.time, Change::Gain(v.value)));
                }
                s.set(v.param_id, v.value);
                None
            }
            CLAP_EVENT_MIDI => Some((h.time, Change::Midi(unsafe { (*(e as *const clap_event_midi)).data }))),
            CLAP_EVENT_NOTE_ON | CLAP_EVENT_NOTE_OFF => {
                let n = unsafe { &*(e as *const clap_event_note) };
                let on = h.type_ == CLAP_EVENT_NOTE_ON;
                Some((h.time, Change::Midi([if on { 0x90 } else { 0x80 } | (n.channel as u8 & 0x0F), n.key as u8, if on { (n.velocity * 127.0).round().max(1.0) as u8 } else { 0 }])))
            }
            CLAP_EVENT_NOTE_EXPRESSION => {
                let x = unsafe { &*(e as *const clap_event_note_expression) };
                if x.expression_id == CLAP_NOTE_EXPRESSION_TUNING {
                    s.set_tuning(x.value);
                }
                None
            }
            _ => None,
        }
    })
}

/// How a MIDI message changes the number of notes held.
fn held_change(held: i32, m: [u8; 3]) -> i32 {
    match (m[0] & 0xF0, m[2]) {
        (0x90, v) if v > 0 => held + 1,
        (0x80, _) | (0x90, _) => (held - 1).max(0),
        (0xB0, _) if m[1] == 123 => 0,
        _ => held,
    }
}

/// Test Streamer's samples haven't loaded yet: it's playing live and only just started.
fn loading(p: &Plugin) -> bool {
    p.streams && !p.offline.load(Ordering::Relaxed) && p.blocks.fetch_add(1, Ordering::Relaxed) < crate::STREAM_BLOCKS
}

unsafe extern "C" fn render_set(p: *const clap_plugin, mode: clap_sys::ext::render::clap_plugin_render_mode) -> bool {
    this(p).offline.store(mode == clap_sys::ext::render::CLAP_RENDER_OFFLINE, Ordering::Relaxed);
    true
}
unsafe extern "C" fn render_hard(_: *const clap_plugin) -> bool {
    false
}
static RENDER: clap_sys::ext::render::clap_plugin_render = clap_sys::ext::render::clap_plugin_render { has_hard_realtime_requirement: Some(render_hard), set: Some(render_set) };

unsafe extern "C" fn process(p: *const clap_plugin, pr: *const clap_process) -> clap_process_status {
    let s = &this(p).settings;
    let pr = unsafe { &*pr };
    let mut midi = [(0u32, [0u8; 3]); 64];
    let mut count = 0;
    let mut gains = [(0u32, 0f64); 64];
    let mut moves = 0;
    let mode = s.get(MODE);
    let start_gain = s.get(GAIN);
    for (at, c) in apply(s, pr.in_events) {
        match c {
            Change::Midi(m) if count < midi.len() => {
                midi[count] = (at, m);
                count += 1;
            }
            Change::Gain(v) if moves < gains.len() => {
                gains[moves] = (at, v);
                moves += 1;
            }
            _ => {}
        }
    }
    if s.get(MODE) != mode {
        let host = this(p).host;
        if let Some(ask) = unsafe { (*host).request_callback } {
            unsafe { ask(host) };
        }
    }
    let lift = s.tuning() as f32 * 0.01;
    let n = pr.frames_count as usize;
    let me = this(p);
    let lag = if me.late { me.lag.load(Ordering::Relaxed) as usize } else { 0 };
    let silent = loading(me);
    let line = unsafe { &mut *me.line.get() };
    let mut held = [0i32; 2];
    unsafe {
        let (i, o) = (&*pr.audio_inputs, &*pr.audio_outputs);
        for c in 0..o.channel_count.min(i.channel_count) as usize {
            let src = std::slice::from_raw_parts(*i.data32.add(c), n);
            let dst = std::slice::from_raw_parts_mut(*o.data32.add(c), n);
            let mut h = s.held.load(std::sync::atomic::Ordering::Relaxed);
            let mut next = 0;
            s.set(GAIN, start_gain);
            let mut g = s.factor();
            let mut moved = 0;
            for (f, (d, x)) in dst.iter_mut().zip(src).enumerate() {
                while next < count && midi[next].0 as usize <= f {
                    h = held_change(h, midi[next].1);
                    next += 1;
                }
                while moved < moves && gains[moved].0 as usize <= f {
                    s.set(GAIN, gains[moved].1);
                    g = s.factor();
                    moved += 1;
                }
                *d = if silent { 0.0 } else { x * g + h as f32 * 0.25 + lift };
            }
            if moves > 0 {
                s.set(GAIN, gains[moves - 1].1);
            }
            if pr.audio_outputs_count >= 2 {
                let x = &*pr.audio_outputs.add(1);
                if (c as u32) < x.channel_count {
                    std::slice::from_raw_parts_mut(*x.data32.add(c), n).copy_from_slice(src);
                }
            }
            if pr.audio_inputs_count >= 2 {
                let k = &*pr.audio_inputs.add(1);
                if (c as u32) < k.channel_count {
                    let key = std::slice::from_raw_parts(*k.data32.add(c), n);
                    dst.iter_mut().zip(key).for_each(|(d, k)| *d += k);
                }
            }
            while next < count {
                h = held_change(h, midi[next].1);
                next += 1;
            }
            held[c.min(1)] = h;
            if lag > 0 && c < crate::WIDEST {
                for (f, d) in dst.iter_mut().enumerate() {
                    let k = ((line.1 + f) % lag) * crate::WIDEST + c;
                    *d = std::mem::replace(&mut line.0[k], *d);
                }
            }
        }
    }
    if lag > 0 {
        line.1 = (line.1 + n) % lag;
    }
    s.held.store(held[0], std::sync::atomic::Ordering::Relaxed);
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn params_count(_: *const clap_plugin) -> u32 {
    2
}
unsafe extern "C" fn param_info(_: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    let info = unsafe { &mut *info };
    let (name, min, max, flags): (&CStr, f64, f64, u32) = match index {
        0 => (c"Gain", GAIN_RANGE.0, GAIN_RANGE.1, CLAP_PARAM_IS_AUTOMATABLE),
        1 => (c"Mode", 0.0, 2.0, CLAP_PARAM_IS_AUTOMATABLE | CLAP_PARAM_IS_STEPPED | CLAP_PARAM_IS_ENUM),
        _ => return false,
    };
    info.id = index;
    info.flags = flags;
    info.cookie = std::ptr::null_mut();
    info.name = [0; _];
    for (d, &b) in info.name.iter_mut().zip(name.to_bytes()) {
        *d = b as c_char;
    }
    info.module = [0; _];
    info.min_value = min;
    info.max_value = max;
    info.default_value = 0.0;
    true
}
unsafe extern "C" fn param_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    if id > MODE {
        return false;
    }
    unsafe { *out = this(p).settings.get(id) };
    true
}
unsafe extern "C" fn value_to_text(_: *const clap_plugin, id: clap_id, v: f64, buf: *mut c_char, cap: u32) -> bool {
    let text = Settings::text(id, v);
    let n = text.len().min(cap as usize - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr() as *const c_char, buf, n);
        *buf.add(n) = 0;
    }
    true
}
unsafe extern "C" fn text_to_value(_: *const clap_plugin, _: clap_id, text: *const c_char, out: *mut f64) -> bool {
    let t = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    match t.trim_end_matches(" dB").parse() {
        Ok(v) => {
            unsafe { *out = v };
            true
        }
        Err(_) => false,
    }
}
unsafe extern "C" fn flush(p: *const clap_plugin, inp: *const clap_input_events, _: *const clap_output_events) {
    let mode = this(p).settings.get(MODE);
    apply(&this(p).settings, inp).for_each(drop);
    names_follow(p, mode);
}

/// Tell the host the note names changed when Mode did, which renames the kick. Main thread only.
fn names_follow(p: *const clap_plugin, mode: f64) {
    let me = this(p);
    if me.settings.get(MODE) == mode {
        return;
    }
    unsafe {
        let ext = (*me.host).get_extension.map_or(std::ptr::null(), |g| g(me.host, CLAP_EXT_NOTE_NAME.as_ptr())) as *const clap_host_note_name;
        if let Some(changed) = ext.as_ref().and_then(|e| e.changed) {
            changed(me.host);
        }
    }
}
static PARAMS: clap_plugin_params = clap_plugin_params { count: Some(params_count), get_info: Some(param_info), get_value: Some(param_value), value_to_text: Some(value_to_text), text_to_value: Some(text_to_value), flush: Some(flush) };

unsafe extern "C" fn save(p: *const clap_plugin, s: *const clap_ostream) -> bool {
    let text = this(p).settings.save();
    unsafe { (*s).write.is_some_and(|w| w(s, text.as_ptr() as *const c_void, text.len() as u64) == text.len() as i64) }
}
unsafe extern "C" fn load(p: *const clap_plugin, s: *const clap_istream) -> bool {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let n = unsafe { (*s).read.map_or(-1, |r| r(s, buf.as_mut_ptr() as *mut c_void, buf.len() as u64)) };
        if n <= 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n as usize]);
    }
    let mode = this(p).settings.get(MODE);
    let ok = this(p).settings.load(&String::from_utf8_lossy(&bytes));
    names_follow(p, mode);
    ok
}
static STATE: clap_plugin_state = clap_plugin_state { save: Some(save), load: Some(load) };

unsafe extern "C" fn ports_count(_: *const clap_plugin, _: bool) -> u32 {
    2
}
unsafe extern "C" fn port_get(p: *const clap_plugin, index: u32, _: bool, info: *mut clap_audio_port_info) -> bool {
    if index > 1 {
        return false;
    }
    let info = unsafe { &mut *info };
    let channels = if index == 0 { this(p).width.load(Ordering::Relaxed) } else { 2 };
    info.id = index;
    info.name = [0; _];
    info.flags = if index == 0 { CLAP_AUDIO_PORT_IS_MAIN } else { 0 };
    info.channel_count = channels;
    info.port_type = if channels == 2 { CLAP_PORT_STEREO.as_ptr() } else { std::ptr::null() };
    info.in_place_pair = CLAP_INVALID_ID;
    true
}
static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(port_get) };

/// The main ports' new width when every request is for them and as wide as each other, an
/// even count up to [`crate::WIDEST`].
fn requested(requests: *const clap_audio_port_configuration_request, count: u32) -> Option<u32> {
    let all = unsafe { std::slice::from_raw_parts(requests, count as usize) };
    let n = all.first()?.channel_count;
    let fits = (2..=crate::WIDEST as u32).contains(&n) && n % 2 == 0;
    (fits && all.iter().all(|r| r.port_index == 0 && r.channel_count == n)).then_some(n)
}
unsafe extern "C" fn can_apply(_: *const clap_plugin, requests: *const clap_audio_port_configuration_request, count: u32) -> bool {
    requested(requests, count).is_some()
}
unsafe extern "C" fn apply_config(p: *const clap_plugin, requests: *const clap_audio_port_configuration_request, count: u32) -> bool {
    let Some(n) = requested(requests, count) else { return false };
    this(p).width.store(n, Ordering::Relaxed);
    true
}
static CONFIGURABLE: clap_plugin_configurable_audio_ports = clap_plugin_configurable_audio_ports { can_apply_configuration: Some(can_apply), apply_configuration: Some(apply_config) };

unsafe extern "C" fn note_ports_count(_: *const clap_plugin, is_input: bool) -> u32 {
    is_input as u32
}
unsafe extern "C" fn note_port_get(_: *const clap_plugin, index: u32, is_input: bool, info: *mut clap_note_port_info) -> bool {
    if !is_input || index != 0 {
        return false;
    }
    let info = unsafe { &mut *info };
    info.id = 0;
    info.supported_dialects = CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
    info.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    true
}
static NOTE_PORTS: clap_plugin_note_ports = clap_plugin_note_ports { count: Some(note_ports_count), get: Some(note_port_get) };

/// The names it gives its notes, as [`crate::key_name`] says, and as CLAP lets a name cover
/// every key, "Any" for each on channel 16.
fn note_names(mode: f64) -> [(i16, i16, String); 4] {
    let name = |key| crate::key_name(mode, Some(9), key).unwrap_or_default();
    [(-1, 36, name(36)), (-1, 38, name(38)), (9, 42, name(42)), (15, -1, "Any".into())]
}
unsafe extern "C" fn note_name_count(_: *const clap_plugin) -> u32 {
    4
}
unsafe extern "C" fn note_name_get(p: *const clap_plugin, index: u32, out: *mut clap_note_name) -> bool {
    let Some((channel, key, name)) = note_names(this(p).settings.get(MODE)).into_iter().nth(index as usize) else { return false };
    let out = unsafe { &mut *out };
    out.name = [0; _];
    for (d, &b) in out.name.iter_mut().zip(name.as_bytes()) {
        *d = b as c_char;
    }
    (out.port, out.key, out.channel) = (-1, key, channel);
    true
}
static NOTE_NAME: clap_plugin_note_name = clap_plugin_note_name { count: Some(note_name_count), get: Some(note_name_get) };

unsafe extern "C" fn latency_get(p: *const clap_plugin) -> u32 {
    this(p).lag.load(Ordering::Relaxed)
}
static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency_get) };

unsafe extern "C" fn extension(p: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_CONFIGURABLE_AUDIO_PORTS && this(p).wide {
        &CONFIGURABLE as *const _ as _
    } else if id == CLAP_EXT_PARAMS {
        &PARAMS as *const _ as _
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as _
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &PORTS as *const _ as _
    } else if id == CLAP_EXT_NOTE_PORTS {
        &NOTE_PORTS as *const _ as _
    } else if id == CLAP_EXT_NOTE_NAME {
        &NOTE_NAME as *const _ as _
    } else if id == CLAP_EXT_LATENCY && this(p).late {
        &LATENCY as *const _ as _
    } else if id == clap_sys::ext::render::CLAP_EXT_RENDER && this(p).streams {
        &RENDER as *const _ as _
    } else if cfg!(windows) && id == clap_sys::ext::gui::CLAP_EXT_GUI {
        gui::extension()
    } else {
        std::ptr::null()
    }
}
/// Mode changed while processing: say so to the host from the main thread.
unsafe extern "C" fn on_main_thread(p: *const clap_plugin) {
    names_follow(p, f64::NAN);
}

unsafe extern "C" fn count(_: *const clap_plugin_factory) -> u32 {
    4
}
unsafe extern "C" fn descriptor(_: *const clap_plugin_factory, i: u32) -> *const clap_plugin_descriptor {
    match i {
        0 => &DESCRIPTOR,
        1 => &STEREO,
        2 => &LATE,
        3 => &STREAMER,
        _ => std::ptr::null(),
    }
}
unsafe extern "C" fn create(_: *const clap_plugin_factory, host: *const clap_host, id: *const c_char) -> *const clap_plugin {
    let id = unsafe { CStr::from_ptr(id) };
    let Some(desc) = [&DESCRIPTOR, &STEREO, &LATE, &STREAMER].into_iter().find(|d| unsafe { CStr::from_ptr(d.id) } == id) else { return std::ptr::null() };
    let p = Box::into_raw(Box::new(Plugin {
        wide: std::ptr::eq(desc, &DESCRIPTOR),
        width: AtomicU32::new(2),
        late: std::ptr::eq(desc, &LATE),
        lag: AtomicU32::new(0),
        streams: std::ptr::eq(desc, &STREAMER),
        offline: std::sync::atomic::AtomicBool::new(false),
        blocks: AtomicU32::new(0),
        line: std::cell::UnsafeCell::new((Vec::new(), 0)),
        host,
        window: AtomicIsize::new(0),
        raw: clap_plugin {
            desc,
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
        settings: Settings::default(),
    }));
    unsafe {
        (*p).raw.plugin_data = p as *mut c_void;
        &(*p).raw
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

/// A plain editor of a fixed size, so a host's windows can be checked.
#[cfg(windows)]
mod gui {
    use super::*;
    use clap_sys::ext::gui::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub const SIZE: (u32, u32) = (320, 200);

    unsafe extern "C" fn supported(_: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
        !floating && unsafe { CStr::from_ptr(api) } == CLAP_WINDOW_API_WIN32
    }
    unsafe extern "C" fn preferred(_: *const clap_plugin, api: *mut *const c_char, floating: *mut bool) -> bool {
        unsafe {
            *api = CLAP_WINDOW_API_WIN32.as_ptr();
            *floating = false;
        }
        true
    }
    unsafe extern "C" fn create(_: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
        unsafe { supported(std::ptr::null(), api, floating) }
    }
    unsafe extern "C" fn destroy(p: *const clap_plugin) {
        let hwnd = this(p).window.swap(0, Ordering::AcqRel);
        if hwnd != 0 {
            unsafe { DestroyWindow(hwnd as _) };
        }
    }
    unsafe extern "C" fn set_scale(_: *const clap_plugin, _: f64) -> bool {
        true
    }
    unsafe extern "C" fn get_size(_: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
        unsafe { (*w, *h) = SIZE };
        true
    }
    unsafe extern "C" fn no(_: *const clap_plugin) -> bool {
        false
    }
    unsafe extern "C" fn yes(_: *const clap_plugin) -> bool {
        true
    }
    unsafe extern "C" fn hints(_: *const clap_plugin, _: *mut clap_gui_resize_hints) -> bool {
        false
    }
    unsafe extern "C" fn adjust(_: *const clap_plugin, _: *mut u32, _: *mut u32) -> bool {
        false
    }
    unsafe extern "C" fn set_size(_: *const clap_plugin, _: u32, _: u32) -> bool {
        false
    }
    unsafe extern "C" fn set_parent(p: *const clap_plugin, window: *const clap_window) -> bool {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, SIZE.0 as i32, SIZE.1 as i32, (*window).specific.win32 as _, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        this(p).window.store(hwnd as isize, Ordering::Release);
        !hwnd.is_null()
    }
    unsafe extern "C" fn set_transient(_: *const clap_plugin, _: *const clap_window) -> bool {
        false
    }
    unsafe extern "C" fn suggest_title(_: *const clap_plugin, _: *const c_char) {}

    static GUI: clap_plugin_gui = clap_plugin_gui {
        is_api_supported: Some(supported),
        get_preferred_api: Some(preferred),
        create: Some(create),
        destroy: Some(destroy),
        set_scale: Some(set_scale),
        get_size: Some(get_size),
        can_resize: Some(no),
        get_resize_hints: Some(hints),
        adjust_size: Some(adjust),
        set_size: Some(set_size),
        set_parent: Some(set_parent),
        set_transient: Some(set_transient),
        suggest_title: Some(suggest_title),
        show: Some(yes),
        hide: Some(yes),
    };

    pub fn extension() -> *const c_void {
        &GUI as *const _ as _
    }
}

#[cfg(not(windows))]
mod gui {
    pub fn extension() -> *const std::ffi::c_void {
        std::ptr::null()
    }
}
