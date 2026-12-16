//! Hosting a plugin in a process of its own, so a crash takes down only that process. The
//! child is this program run with the launcher's arguments, which ends in [`serve`]. The main
//! thread's calls go over the child's stdin and stdout; audio goes through shared memory, with
//! a named event (Windows) or semaphore (Unix) to wake the child for each block while the audio
//! thread waits on a counter. A plugin that dies or falls behind is passed over dry.

use crate::audio::{Audio, Event, Io};
use crate::queue::{self, AudioEnd};
use crate::{Driver, Error, Idle, ParamInfo, PluginInfo, Result, err};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use crate::worker::Worker;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 8] = b"DAWSBX02";
const MAX_EVENTS: usize = 512;
const MAX_PARAMS: usize = 512;
const MAX_PAIRS: usize = 8;
/// How long a main thread call waits for the child before giving up on it.
const PATIENCE: Duration = Duration::from_secs(10);

static LAUNCHER: OnceLock<fn() -> Command> = OnceLock::new();

/// Say how to start a plugin's own process: this program with arguments that end up in
/// [`serve`]. Without it, the running program is started with `plugin-host`.
pub fn set_launcher(f: fn() -> Command) {
    let _ = LAUNCHER.set(f);
}

fn launch() -> Result<Command> {
    if let Some(f) = LAUNCHER.get() {
        return Ok(f());
    }
    let exe = std::env::current_exe().map_err(|e| Error(e.to_string()))?;
    let mut c = Command::new(exe);
    c.arg("plugin-host");
    Ok(c)
}

fn unique() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("daw-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

// The wire: each message is a length and then fields in order.

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn new(tag: u8) -> W {
        W(vec![tag])
    }
    fn u8(mut self, v: u8) -> W {
        self.0.push(v);
        self
    }
    fn u32(mut self, v: u32) -> W {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn f64(mut self, v: f64) -> W {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn bool(self, v: bool) -> W {
        self.u8(v as u8)
    }
    fn bytes(mut self, b: &[u8]) -> W {
        self = self.u32(b.len() as u32);
        self.0.extend(b);
        self
    }
    fn str(self, s: &str) -> W {
        self.bytes(s.as_bytes())
    }
    fn opt_f64(self, v: Option<f64>) -> W {
        match v {
            Some(v) => self.u8(1).f64(v),
            None => self.u8(0),
        }
    }
}

struct R<'a>(&'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            return err("a message from the plugin's process was cut short");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap_or_default()))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap_or_default()))
    }
    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    fn bytes(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
    fn opt_f64(&mut self) -> Result<Option<f64>> {
        Ok(if self.bool()? { Some(self.f64()?) } else { None })
    }
}

fn write_frame(out: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(body)?;
    out.flush()
}

fn read_frame(input: &mut impl Read) -> Option<Vec<u8>> {
    let mut len = [0; 4];
    input.read_exact(&mut len).ok()?;
    let mut body = vec![0; u32::from_le_bytes(len) as usize];
    input.read_exact(&mut body).ok()?;
    Some(body)
}

/// Read frames on a thread of their own, after skipping anything before the magic.
fn reader(mut input: impl Read + Send + 'static, magic: bool) -> Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sandbox-pipe".into())
        .spawn(move || {
            if magic {
                let mut seen = 0;
                let mut b = [0u8; 1];
                while seen < MAGIC.len() {
                    if input.read_exact(&mut b).is_err() {
                        return;
                    }
                    seen = if b[0] == MAGIC[seen] { seen + 1 } else if b[0] == MAGIC[0] { 1 } else { 0 };
                }
            }
            while let Some(f) = read_frame(&mut input) {
                if tx.send(f).is_err() {
                    return;
                }
            }
        })
        .expect("spawn sandbox reader");
    rx
}

mod op {
    pub const OPEN: u8 = 0;
    pub const PARAMS: u8 = 1;
    pub const VALUE: u8 = 2;
    pub const SET_VALUE: u8 = 3;
    pub const PLAIN: u8 = 4;
    pub const TEXT: u8 = 5;
    pub const SAVE: u8 = 6;
    pub const LOAD: u8 = 7;
    pub const ACTIVATE: u8 = 8;
    pub const LATENCY: u8 = 9;
    pub const IDLE: u8 = 10;
    pub const HAS_EDITOR: u8 = 11;
    pub const OPEN_EDITOR: u8 = 12;
    pub const CLOSE_EDITOR: u8 = 13;
    /// Set a parameter of a running plugin, with no reply: its process passes the value to
    /// its audio half itself, so automation never waits on the pipe.
    pub const NUDGE: u8 = 14;
    /// Answers once every call before it is done, so nudges reach the next block.
    pub const SETTLE: u8 = 15;
    pub const DEACTIVATE: u8 = 16;
    pub const NOTE_NAMES: u8 = 17;
    /// How a parameter's value becomes what the audio half takes.
    pub const AUDIO_VALUE: u8 = 18;
    /// Show a value the audio half was given, with no reply.
    pub const SHOW: u8 = 19;
    /// Rendering offline or playing live.
    pub const OFFLINE: u8 = 20;
    #[cfg(windows)]
    pub const PIN_EDITOR: u8 = 21;
    #[cfg(windows)]
    pub const EMBED: u8 = 22;
    #[cfg(windows)]
    pub const DETACH: u8 = 23;
    pub const VALUES: u8 = 24;
}

// Shared memory and the wake signal.

#[repr(C)]
#[derive(Clone, Copy)]
struct Ev {
    frame: u32,
    wide_cents: i16,
    data: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ParamReport {
    id: u32,
    live: u32,
    v: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Pv {
    id: u32,
    /// The frame it changes at, for a change worked out on the audio thread; main thread
    /// changes come first, at the start.
    frame: u32,
    v: f64,
}

#[repr(C)]
struct Header {
    /// The last block the audio thread handed over, and the last the child finished.
    go: AtomicU64,
    done: AtomicU64,
    quit: AtomicU32,
    frames: u32,
    transport: [f64; 8],
    recording: u32,
    looping: u32,
    cycle: crate::TransportLoop,
    keyed: u32,
    events: u32,
    params_in: u32,
    /// How many of `param_in` come from the main thread, before the timed ones.
    params_queued: u32,
    params_out: u32,
    event: [Ev; MAX_EVENTS],
    param_in: [Pv; MAX_PARAMS],
    param_out: [ParamReport; MAX_PARAMS],
}

// Both Windows workers exchange this exact layout through a shared mapping.
#[cfg(windows)]
const _: () = {
    assert!(std::mem::size_of::<Header>() == 22680);
    assert!(std::mem::offset_of!(Header, param_in) == 6296);
};

const WIDE: usize = crate::audio::MAX_WIDTH;
/// Where each part's channels start after the header, for a track of `wide` channels: the
/// main input as wide as the track, the key's two, the main output and two for each extra pair.
const fn key_at(wide: usize) -> usize {
    wide
}

const fn out_at(wide: usize) -> usize {
    wide + 2
}

const fn extra_at(wide: usize) -> usize {
    2 * wide + 2
}

/// How wide a plugin's main bus can be on a track of `channels`, and so its shared memory.
fn wide_for(channels: usize) -> usize {
    channels.clamp(2, WIDE)
}

fn data_offset() -> usize {
    size_of::<Header>().next_multiple_of(64)
}

fn shm_len(max: usize, wide: usize) -> usize {
    data_offset() + (extra_at(wide) + 2 * MAX_PAIRS) * max * 4
}

struct Shm {
    ptr: *mut u8,
    len: usize,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    name: Option<std::ffi::CString>,
}

unsafe impl Send for Shm {}
unsafe impl Sync for Shm {}

impl Shm {
    fn header(&self) -> *mut Header {
        self.ptr as *mut Header
    }

    fn channel(&self, k: usize, max: usize) -> *mut f32 {
        unsafe { self.ptr.add(data_offset() + k * max * 4) as *mut f32 }
    }

    /// Forget the name, so the memory goes once both sides let go.
    fn unlink(&mut self) {
        #[cfg(unix)]
        if let Some(n) = self.name.take() {
            unsafe { libc::shm_unlink(n.as_ptr()) };
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(windows)]
impl Shm {
    fn create(name: &str, len: usize) -> Result<Shm> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Memory::*;
        let n = wide(&format!("Local\\{name}"));
        let handle = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, (len as u64 >> 32) as u32, len as u32, n.as_ptr()) };
        Self::map(handle, len)
    }

    fn open(name: &str, len: usize) -> Result<Shm> {
        use windows_sys::Win32::System::Memory::*;
        let n = wide(&format!("Local\\{name}"));
        let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, n.as_ptr()) };
        Self::map(handle, len)
    }

    fn map(handle: windows_sys::Win32::Foundation::HANDLE, len: usize) -> Result<Shm> {
        use windows_sys::Win32::System::Memory::*;
        if handle.is_null() {
            return err("couldn't share memory with the plugin's process");
        }
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        if view.Value.is_null() {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            return err("couldn't map memory shared with the plugin's process");
        }
        Ok(Shm { ptr: view.Value as *mut u8, len, handle })
    }
}

#[cfg(windows)]
impl Drop for Shm {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Memory::*;
        let _ = self.len;
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.ptr as *mut _ });
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(unix)]
impl Shm {
    fn create(name: &str, len: usize) -> Result<Shm> {
        Self::map(name, len, true)
    }

    fn open(name: &str, len: usize) -> Result<Shm> {
        Self::map(name, len, false)
    }

    fn map(name: &str, len: usize, create: bool) -> Result<Shm> {
        let n = std::ffi::CString::new(format!("/{name}")).map_err(|_| Error("bad name".into()))?;
        unsafe {
            let flags = if create { libc::O_CREAT | libc::O_EXCL | libc::O_RDWR } else { libc::O_RDWR };
            let fd = libc::shm_open(n.as_ptr(), flags, 0o600 as libc::c_uint);
            if fd < 0 {
                return err("couldn't share memory with the plugin's process");
            }
            if create && libc::ftruncate(fd, len as libc::off_t) != 0 {
                libc::close(fd);
                libc::shm_unlink(n.as_ptr());
                return err("couldn't size memory shared with the plugin's process");
            }
            let ptr = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            libc::close(fd);
            if ptr == libc::MAP_FAILED {
                if create {
                    libc::shm_unlink(n.as_ptr());
                }
                return err("couldn't map memory shared with the plugin's process");
            }
            Ok(Shm { ptr: ptr as *mut u8, len, name: create.then_some(n) })
        }
    }
}

#[cfg(unix)]
impl Drop for Shm {
    fn drop(&mut self) {
        self.unlink();
        unsafe { libc::munmap(self.ptr as *mut _, self.len) };
    }
}

/// Wakes the child for each block.
struct Signal {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    sem: *mut libc::sem_t,
    #[cfg(unix)]
    name: Option<std::ffi::CString>,
}

unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}

#[cfg(windows)]
impl Signal {
    fn create(name: &str) -> Result<Signal> {
        let n = wide(&format!("Local\\{name}e"));
        let handle = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, n.as_ptr()) };
        if handle.is_null() { err("couldn't make an event for the plugin's process") } else { Ok(Signal { handle }) }
    }

    fn open(name: &str) -> Result<Signal> {
        use windows_sys::Win32::System::Threading::*;
        let n = wide(&format!("Local\\{name}e"));
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE, 0, n.as_ptr()) };
        if handle.is_null() { err("couldn't open the event from the host") } else { Ok(Signal { handle }) }
    }

    fn post(&self) {
        unsafe { windows_sys::Win32::System::Threading::SetEvent(self.handle) };
    }

    fn wait(&self) {
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(self.handle, windows_sys::Win32::System::Threading::INFINITE) };
    }

    fn unlink(&mut self) {}
}

#[cfg(windows)]
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

#[cfg(unix)]
impl Signal {
    fn create(name: &str) -> Result<Signal> {
        Self::make(name, true)
    }

    fn open(name: &str) -> Result<Signal> {
        Self::make(name, false)
    }

    fn make(name: &str, create: bool) -> Result<Signal> {
        let n = std::ffi::CString::new(format!("/{name}e")).map_err(|_| Error("bad name".into()))?;
        let sem = unsafe {
            if create {
                libc::sem_open(n.as_ptr(), libc::O_CREAT | libc::O_EXCL, 0o600 as libc::c_uint, 0 as libc::c_uint)
            } else {
                libc::sem_open(n.as_ptr(), 0)
            }
        };
        if sem == libc::SEM_FAILED {
            return err("couldn't make a semaphore for the plugin's process");
        }
        Ok(Signal { sem, name: create.then_some(n) })
    }

    fn post(&self) {
        unsafe { libc::sem_post(self.sem) };
    }

    fn wait(&self) {
        while unsafe { libc::sem_wait(self.sem) } != 0 {}
    }

    fn unlink(&mut self) {
        if let Some(n) = self.name.take() {
            unsafe { libc::sem_unlink(n.as_ptr()) };
        }
    }
}

#[cfg(unix)]
impl Drop for Signal {
    fn drop(&mut self) {
        self.unlink();
        unsafe { libc::sem_close(self.sem) };
    }
}

// The host's side.

/// The main thread half of a plugin in its own process.
pub(crate) struct Remote {
    child: Worker,
    to: Option<Box<dyn Write + Send>>,
    from: Receiver<Vec<u8>>,
    dead: Arc<AtomicBool>,
    has_editor: Option<bool>,
    window_open: bool,
    editor_bypass: bool,
    toggle_bypass: bool,
    #[cfg(windows)]
    embedded: bool,
    #[cfg(windows)]
    size: Option<(u32, u32)>,
    /// Whether nudges went out since the last settle.
    nudged: bool,
}

impl Remote {
    pub fn open(info: &PluginInfo) -> Result<Remote> {
        let mut cmd = launch()?;
        let mut child = Worker::spawn(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()), info.format, &info.path).map_err(|e| Error(format!("couldn't start the plugin's process: {e}")))?;
        let to = child.take_stdin();
        let from = reader(child.take_stdout().expect("piped stdout"), true);
        let mut r = Remote { child, to, from, dead: Arc::new(AtomicBool::new(false)), has_editor: None, window_open: false, editor_bypass: false, toggle_bypass: false,
            #[cfg(windows)] embedded: false,
            #[cfg(windows)] size: None,
            nudged: false };
        let yaml = serde_yaml_ng::to_string(info).map_err(|e| Error(e.to_string()))?;
        r.call(W::new(op::OPEN).str(&yaml))?;
        Ok(r)
    }

    /// Send a call that has no answer.
    fn tell(&mut self, w: W) {
        if !self.dead.load(Ordering::Relaxed) && !self.to.as_mut().is_some_and(|to| write_frame(to, &w.0).is_ok()) {
            self.dead.store(true, Ordering::Relaxed);
        }
    }

    fn wait_reply(&self) -> Option<Vec<u8>> {
        // A foreign child HWND can synchronously notify its parent during
        // creation, resize or detach. Service sent messages while waiting,
        // without consuming posted keyboard, mouse or application events.
        #[cfg(windows)]
        if self.embedded {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let start = Instant::now();
            loop {
                match self.from.recv_timeout(Duration::from_millis(2)) {
                    Ok(bytes) => return Some(bytes),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                    Err(_) if start.elapsed() >= PATIENCE => return None,
                    Err(_) => unsafe {
                        let mut msg = std::mem::zeroed();
                        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
                    },
                }
            }
        }
        self.from.recv_timeout(PATIENCE).ok()
    }

    /// Send a call and wait for its answer: the body after the success byte.
    fn call(&mut self, w: W) -> Result<Vec<u8>> {
        if self.dead.load(Ordering::Relaxed) {
            return err("the plugin's process has stopped");
        }
        let sent = self.to.as_mut().is_some_and(|to| write_frame(to, &w.0).is_ok());
        let reply = sent.then(|| self.wait_reply()).flatten();
        let Some(reply) = reply else {
            self.dead.store(true, Ordering::Relaxed);
            let _ = self.child.kill();
            return err("the plugin's process stopped answering");
        };
        let mut r = R(&reply);
        match r.u8()? {
            0 => Ok(r.0.to_vec()),
            _ => err(r.str()?),
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.to = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_params(b: &[u8]) -> Result<Vec<ParamInfo>> {
    let mut r = R(b);
    let n = r.u32()?;
    (0..n).map(|_| Ok(ParamInfo { id: r.u32()?, name: r.str()?, min: r.f64()?, max: r.f64()?, default: r.f64()?, steps: r.u32()?, hidden: r.bool()? })).collect()
}

/// Note names as the pipe carries them: a count, then each one's channel (16 for every
/// channel), number and name.
fn write_names(mut w: W, names: &[daw_core::note_names::NoteName]) -> W {
    w = w.u32(names.len() as u32);
    for n in names {
        w = w.u8(n.channel.unwrap_or(16)).u8(n.number).str(&n.name);
    }
    w
}

fn read_names(b: &[u8]) -> Result<Vec<daw_core::note_names::NoteName>> {
    let mut r = R(b);
    let n = r.u32()?;
    (0..n).map(|_| Ok(daw_core::note_names::NoteName::note(Some(r.u8()?).filter(|c| *c < 16), r.u8()?, r.str()?))).collect()
}

fn write_parts(mut w: W, parts: &[(String, Vec<u8>)]) -> W {
    w = w.u32(parts.len() as u32);
    for (k, b) in parts {
        w = w.str(k).bytes(b);
    }
    w
}

fn read_parts(r: &mut R) -> Result<Vec<(String, Vec<u8>)>> {
    let n = r.u32()?;
    (0..n).map(|_| Ok((r.str()?, r.bytes()?.to_vec()))).collect()
}

impl Driver for Remote {
    fn params(&mut self) -> Vec<ParamInfo> {
        self.call(W::new(op::PARAMS)).and_then(|b| read_params(&b)).unwrap_or_default()
    }

    fn value(&mut self, id: u32) -> Option<f64> {
        self.call(W::new(op::VALUE).u32(id)).ok().and_then(|b| R(&b).opt_f64().ok().flatten())
    }

    fn values(&mut self, params: &[ParamInfo]) -> Vec<f64> {
        if params.is_empty() { return Vec::new(); }
        let request = params.iter().fold(W::new(op::VALUES), |w, p| w.u32(p.id));
        let reply = self.call(request).unwrap_or_default();
        let mut r = R(&reply);
        params.iter().map(|p| r.opt_f64().ok().flatten().unwrap_or(p.default)).collect()
    }

    fn set_value(&mut self, id: u32, value: f64, active: bool) -> Option<f64> {
        if active {
            self.tell(W::new(op::NUDGE).u32(id).f64(value));
            self.nudged = true;
            return None;
        }
        Some(self.call(W::new(op::SET_VALUE).u32(id).f64(value).bool(active)).ok().and_then(|b| R(&b).f64().ok()).unwrap_or(value))
    }

    fn audio_value(&mut self, id: u32) -> crate::AudioValue {
        let read = |b: Vec<u8>| -> Result<crate::AudioValue> {
            let mut r = R(&b);
            if !r.bool()? {
                return Ok(crate::AudioValue::Plain);
            }
            let stepped = r.bool()?;
            let n = r.u32()? as usize;
            let at = (0..n.min(1024)).map(|_| r.f64()).collect::<Result<Vec<_>>>()?;
            Ok(crate::AudioValue::Normalized { at: at.into_boxed_slice(), stepped })
        };
        self.call(W::new(op::AUDIO_VALUE).u32(id)).and_then(read).unwrap_or_default()
    }

    fn show_value(&mut self, id: u32, value: f64) {
        self.tell(W::new(op::SHOW).u32(id).f64(value));
    }

    fn plain(&mut self, id: u32, audio: f64) -> f64 {
        self.call(W::new(op::PLAIN).u32(id).f64(audio)).ok().and_then(|b| R(&b).f64().ok()).unwrap_or(audio)
    }

    fn text(&mut self, id: u32, value: f64) -> Option<String> {
        let b = self.call(W::new(op::TEXT).u32(id).f64(value)).ok()?;
        let mut r = R(&b);
        if r.bool().ok()? { r.str().ok() } else { None }
    }

    fn note_names(&mut self) -> Vec<daw_core::note_names::NoteName> {
        self.call(W::new(op::NOTE_NAMES)).and_then(|b| read_names(&b)).unwrap_or_default()
    }

    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let b = self.call(W::new(op::SAVE))?;
        read_parts(&mut R(&b))
    }

    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()> {
        self.call(write_parts(W::new(op::LOAD), parts)).map(|_| ())
    }

    fn activate(&mut self, rate: f64, max_frames: u32, channels: usize, queue: AudioEnd) -> Result<Box<dyn Audio>> {
        let name = unique();
        let max = max_frames.max(1) as usize;
        let wide = wide_for(channels);
        let mut shm = Shm::create(&name, shm_len(max, wide))?;
        unsafe { std::ptr::write_bytes(shm.ptr, 0, size_of::<Header>()) };
        let mut signal = Signal::create(&name)?;
        let reply = self.call(W::new(op::ACTIVATE).f64(rate).u32(max as u32).str(&name).u32(channels as u32));
        shm.unlink();
        signal.unlink();
        let b = reply?;
        let mut r = R(&b);
        let (keyed, pairs, width) = (r.bool()?, (r.u32()? as usize).min(MAX_PAIRS), (r.u32()? as usize).clamp(2, wide));
        let buf = || vec![0.0f32; max].into_boxed_slice();
        let patience = Duration::from_secs_f64((max as f64 / rate.max(1.0) * 1.5).max(0.005));
        Ok(Box::new(RemoteAudio { transport: Default::default(), shm, signal, queue, max, keyed, width, wide, extra: (0..pairs).map(|_| [buf(), buf()]).collect(), posted: 0, behind: false, dead: self.dead.clone(), patience }))
    }

    fn deactivate(&mut self) {
        let _ = self.call(W::new(op::DEACTIVATE));
    }

    fn set_offline(&mut self, on: bool) {
        let _ = self.call(W::new(op::OFFLINE).bool(on));
    }

    fn settle(&mut self) {
        if std::mem::take(&mut self.nudged) {
            let _ = self.call(W::new(op::SETTLE));
        }
    }

    fn latency(&mut self) -> u32 {
        self.call(W::new(op::LATENCY)).ok().and_then(|b| R(&b).u32().ok()).unwrap_or(0)
    }

    fn idle(&mut self) -> Idle {
        if !self.dead.load(Ordering::Relaxed) && matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
            self.dead.store(true, Ordering::Relaxed);
        }
        let Ok(b) = self.call(W::new(op::IDLE).bool(self.editor_bypass)) else {
            self.window_open = false;
            return Idle::default();
        };
        let read = || -> Result<(Idle, bool, bool, u32, u32)> {
            let mut r = R(&b);
            let n = r.u32()?;
            let edits = (0..n).map(|_| Ok((r.u32()?, r.f64()?, r.f64()?))).collect::<Result<_>>()?;
            let result = (Idle { edits, dirty: r.bool()?, rescan: r.bool()?, names: r.bool()?, latency_changed: r.bool()? }, r.bool()?, r.bool()?, r.u32()?, r.u32()?);
            #[cfg(windows)]
            match r.u8()? {
                1 => crate::editor::space::request(crate::EditorKey::Space),
                2 => crate::editor::space::request(crate::EditorKey::Enter),
                _ => {}
            }
            Ok(result)
        };
        let (idle, open, toggle, width, height) = read().unwrap_or_default();
        #[cfg(windows)]
        if self.embedded && width != 0 && height != 0 { self.size = Some((width, height)); }
        #[cfg(not(windows))]
        let _ = (width, height);
        self.toggle_bypass = open && (self.toggle_bypass ^ toggle);
        self.window_open = open;
        idle
    }

    fn crashed(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    fn process_id(&self) -> Option<u32> {
        Some(self.child.id())
    }

    #[cfg(windows)]
    fn editor(&mut self) -> Option<&mut dyn crate::editor::Editable> {
        self.own_window()?;
        Some(self)
    }

    fn own_window(&mut self) -> Option<&mut dyn crate::OwnWindow> {
        if self.has_editor.is_none() {
            self.has_editor = Some(self.call(W::new(op::HAS_EDITOR)).ok().and_then(|b| R(&b).bool().ok()).unwrap_or(false));
        }
        if self.has_editor == Some(true) { Some(self) } else { None }
    }

    fn window_open(&self) -> Option<bool> {
        Some(self.window_open)
    }
}

#[cfg(windows)]
impl crate::editor::Editable for Remote {
    fn attach(&mut self, parent: crate::editor::Parent, scale: f64) -> Result<(u32, u32)> {
        let crate::editor::Parent::Win32(hwnd) = parent else { return err("expected a Windows editor host") };
        // Windows user handles are shared across processes in their low 32 bits.
        self.embedded = true;
        let result = self.call(W::new(op::EMBED).u32(hwnd as usize as u32).f64(scale)).and_then(|b| {
            let mut r = R(&b);
            Ok((r.u32()?, r.u32()?))
        });
        self.embedded = result.is_ok();
        result
    }

    fn detach(&mut self) {
        if self.embedded {
            let _ = self.call(W::new(op::DETACH));
            self.embedded = false;
            self.size = None;
        }
    }

    fn requested_size(&mut self) -> Option<(u32, u32)> {
        self.size.take()
    }
}

impl crate::OwnWindow for Remote {
    #[cfg(windows)]
    fn sync_bypass(&mut self, bypass: bool) -> bool {
        self.editor_bypass = bypass;
        std::mem::take(&mut self.toggle_bypass)
    }

    #[cfg(windows)]
    fn toggle_pin(&mut self) -> Result<bool> {
        R(&self.call(W::new(op::PIN_EDITOR))?).bool()
    }

    fn open(&mut self, title: &str) -> Result<()> {
        self.call(W::new(op::OPEN_EDITOR).str(title))?;
        self.window_open = true;
        Ok(())
    }

    fn close(&mut self) {
        let _ = self.call(W::new(op::CLOSE_EDITOR));
        self.window_open = false;
    }
}

/// The audio thread's half of a plugin in its own process.
struct RemoteAudio {
    transport: crate::Transport,
    shm: Shm,
    signal: Signal,
    queue: AudioEnd,
    max: usize,
    keyed: bool,
    width: usize,
    wide: usize,
    extra: Vec<[Box<[f32]>; 2]>,
    posted: u64,
    /// A block went over its time and the child hasn't finished it yet.
    behind: bool,
    dead: Arc<AtomicBool>,
    patience: Duration,
}

unsafe impl Send for RemoteAudio {}

impl Audio for RemoteAudio {
    fn transport(&mut self, t: &crate::Transport) {
        self.transport = *t;
    }

    fn process(&mut self, io: Io, events: &[Event]) {
        let Io { input, output, key, frames, params } = io;
        let dry = |output: &mut [&mut [f32]]| {
            for (o, i) in output.iter_mut().zip(input) {
                o.copy_from_slice(i);
            }
        };
        let h = self.shm.header();
        let done = unsafe { &(*h).done };
        if self.dead.load(Ordering::Relaxed) || frames > self.max {
            return dry(output);
        }
        if self.behind {
            if done.load(Ordering::Acquire) != self.posted {
                return dry(output);
            }
            self.behind = false;
        }
        unsafe {
            let hd = &mut *h;
            hd.frames = frames as u32;
            let t = self.transport;
            hd.recording = t.recording.into();
            hd.looping = t.cycle.is_some().into();
            hd.cycle = t.cycle.unwrap_or_default();
            hd.transport = [t.seconds, t.beats, t.tempo, t.ts_num, t.ts_denom, f64::from(t.playing), f64::from(t.bar), t.bar_start];
            for (c, i) in input.iter().enumerate().take(self.wide) {
                std::ptr::copy_nonoverlapping(i.as_ptr(), self.shm.channel(c, self.max), frames);
            }
            hd.keyed = key.is_some() as u32;
            if let Some([l, r]) = key {
                std::ptr::copy_nonoverlapping(l.as_ptr(), self.shm.channel(key_at(self.wide), self.max), frames);
                std::ptr::copy_nonoverlapping(r.as_ptr(), self.shm.channel(key_at(self.wide) + 1, self.max), frames);
            }
            let n = events.len().min(MAX_EVENTS);
            for (slot, e) in hd.event.iter_mut().zip(&events[..n]) {
                *slot = Ev { wide_cents: e.wide_cents, frame: e.frame, data: [e.data[0], e.data[1], e.data[2], 0] };
            }
            hd.events = n as u32;
            let mut p = 0;
            while p < MAX_PARAMS {
                let Some((id, v)) = self.queue.next() else { break };
                hd.param_in[p] = Pv { id, frame: 0, v };
                p += 1;
            }
            hd.params_queued = p as u32;
            for c in params.iter().take(MAX_PARAMS - p) {
                hd.param_in[p] = Pv { id: c.id, frame: c.frame, v: c.value };
                p += 1;
            }
            hd.params_in = p as u32;
        }
        self.posted += 1;
        unsafe { (*h).go.store(self.posted, Ordering::Release) };
        self.signal.post();
        let deadline = Instant::now() + self.patience;
        let mut spins = 0u32;
        while done.load(Ordering::Acquire) != self.posted {
            if Instant::now() > deadline {
                self.behind = true;
                return dry(output);
            }
            spins += 1;
            if spins < 64 { std::hint::spin_loop() } else { std::thread::yield_now() }
        }
        unsafe {
            for (c, o) in output.iter_mut().enumerate().take(self.wide) {
                o.copy_from_slice(std::slice::from_raw_parts(self.shm.channel(out_at(self.wide) + c, self.max), frames));
            }
            for (k, [l, r]) in self.extra.iter_mut().enumerate() {
                l[..frames].copy_from_slice(std::slice::from_raw_parts(self.shm.channel(extra_at(self.wide) + 2 * k, self.max), frames));
                r[..frames].copy_from_slice(std::slice::from_raw_parts(self.shm.channel(extra_at(self.wide) + 1 + 2 * k, self.max), frames));
            }
            let hd = &*h;
            for pv in &hd.param_out[..(hd.params_out as usize).min(MAX_PARAMS)] {
                self.queue.report_change(pv.id, pv.v, pv.live != 0);
            }
        }
    }

    fn keyed(&self) -> bool {
        self.keyed
    }

    fn width(&self) -> usize {
        self.width
    }

    fn extra_pairs(&self) -> usize {
        self.extra.len()
    }

    fn extra_out(&self, pair: usize, ch: usize) -> Option<&[f32]> {
        self.extra.get(pair).map(|b| &b[ch.min(1)][..])
    }

    fn set_patience(&mut self, patience: Duration) {
        self.patience = patience;
    }
}

impl Drop for RemoteAudio {
    fn drop(&mut self) {
        unsafe { (*self.shm.header()).quit.store(1, Ordering::Release) };
        self.signal.post();
    }
}

// The child's side.

/// The plugin process: answer the host's calls until it lets go. Returns the exit code.
pub fn serve() -> i32 {
    crate::threads::mark_main();
    let out = protocol_out();
    let Some(mut out) = out else { return 3 };
    if out.write_all(MAGIC).and_then(|_| out.flush()).is_err() {
        return 3;
    }
    let calls = reader(std::io::stdin(), false);
    let mut host = Host::default();
    loop {
        match calls.recv_timeout(Duration::from_millis(10)) {
            Ok(call) if call.first() == Some(&op::NUDGE) => host.nudge(&call[1..]),
            Ok(call) if call.first() == Some(&op::SHOW) => host.show(&call[1..]),
            Ok(call) => {
                let reply = match host.handle(&call) {
                    Ok(w) => {
                        let mut b = vec![0];
                        b.extend(w.0);
                        b
                    }
                    Err(e) => W::new(1).str(&e.0).0,
                };
                if write_frame(&mut out, &reply).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        host.tick();
    }
    host.stop();
    0
}

/// Where replies go: stdout, with anything a plugin prints sent to stderr instead on Unix.
fn protocol_out() -> Option<Box<dyn Write>> {
    #[cfg(unix)]
    unsafe {
        use std::os::fd::FromRawFd;
        let fd = libc::dup(1);
        if fd < 0 {
            return None;
        }
        libc::dup2(2, 1);
        Some(Box::new(std::fs::File::from_raw_fd(fd)))
    }
    #[cfg(not(unix))]
    Some(Box::new(std::io::stdout()))
}

#[derive(Default)]
struct Host {
    driver: Option<Box<dyn Driver>>,
    window: Option<crate::editor::Window>,
    embedded: bool,
    worker: Option<(Arc<Shm>, Arc<Signal>, std::thread::JoinHandle<()>)>,
    /// Parameter changes for the running plugin's audio half.
    nudges: Option<rtrb::Producer<(u32, f64)>>,
}

impl Host {
    fn driver(&mut self) -> Result<&mut Box<dyn Driver>> {
        self.driver.as_mut().ok_or_else(|| Error("no plugin is open".into()))
    }

    fn show(&mut self, call: &[u8]) {
        let mut r = R(call);
        if let (Ok(id), Ok(v), Some(d)) = (r.u32(), r.f64(), self.driver.as_mut()) {
            d.show_value(id, v);
        }
    }

    fn nudge(&mut self, call: &[u8]) {
        let mut r = R(call);
        let (Ok(id), Ok(v)) = (r.u32(), r.f64()) else { return };
        let Some(Some(audio)) = self.driver.as_mut().map(|d| d.set_value(id, v, true)) else { return };
        if let Some(n) = self.nudges.as_mut() {
            let _ = n.push((id, audio));
        }
    }

    fn handle(&mut self, call: &[u8]) -> Result<W> {
        let mut r = R(call);
        let w = W::default();
        Ok(match r.u8()? {
            op::OPEN => {
                let info: PluginInfo = serde_yaml_ng::from_str(&r.str()?).map_err(|e| Error(e.to_string()))?;
                self.driver = Some(crate::plugin::driver(&info)?);
                w
            }
            op::PARAMS => {
                let params = self.driver()?.params();
                let mut w = w.u32(params.len() as u32);
                for p in params {
                    w = w.u32(p.id).str(&p.name).f64(p.min).f64(p.max).f64(p.default).u32(p.steps).bool(p.hidden);
                }
                w
            }
            op::VALUES => {
                let driver = self.driver()?;
                let mut reply = w;
                while !r.0.is_empty() { reply = reply.opt_f64(driver.value(r.u32()?)); }
                reply
            }
            op::VALUE => {
                let id = r.u32()?;
                w.opt_f64(self.driver()?.value(id))
            }
            op::SET_VALUE => {
                let (id, v, active) = (r.u32()?, r.f64()?, r.bool()?);
                w.f64(self.driver()?.set_value(id, v, active).unwrap_or(v))
            }
            op::AUDIO_VALUE => match self.driver()?.audio_value(r.u32()?) {
                crate::AudioValue::Plain => w.bool(false),
                crate::AudioValue::Normalized { at, stepped } => at.iter().fold(w.bool(true).bool(stepped).u32(at.len() as u32), |w, v| w.f64(*v)),
            },
            op::PLAIN => {
                let (id, v) = (r.u32()?, r.f64()?);
                w.f64(self.driver()?.plain(id, v))
            }
            op::TEXT => {
                let (id, v) = (r.u32()?, r.f64()?);
                match self.driver()?.text(id, v) {
                    Some(t) => w.bool(true).str(&t),
                    None => w.bool(false),
                }
            }
            op::NOTE_NAMES => write_names(w, &self.driver()?.note_names()),
            op::SAVE => write_parts(w, &self.driver()?.save()?),
            op::LOAD => {
                let parts = read_parts(&mut r)?;
                self.driver()?.load(&parts)?;
                w
            }
            op::ACTIVATE => {
                let (rate, max, name, channels) = (r.f64()?, r.u32()? as usize, r.str()?, r.u32()? as usize);
                self.activate(rate, max, &name, channels)?
            }
            op::OFFLINE => {
                let on = r.bool()?;
                self.driver()?.set_offline(on);
                w
            }
            op::DEACTIVATE => {
                self.stop_worker();
                self.driver()?.deactivate();
                w
            }
            op::LATENCY => w.u32(self.driver()?.latency()),
            op::SETTLE => w,
            op::IDLE => {
                let idle = self.driver()?.idle();
                let mut w = w.u32(idle.edits.len() as u32);
                for (id, show, audio) in idle.edits {
                    w = w.u32(id).f64(show).f64(audio);
                }
                let bypass = r.bool()?;
                #[cfg(windows)]
                let toggle = self.window.as_ref().is_some_and(|w| w.sync_bypass(bypass));
                #[cfg(not(windows))]
                let toggle = { let _ = bypass; false };
                let (width, height) = if self.embedded {
                    self.driver()?.editor().and_then(|e| e.requested_size()).unwrap_or_default()
                } else { (0, 0) };
                let w = w.bool(idle.dirty).bool(idle.rescan).bool(idle.names).bool(idle.latency_changed).bool(self.window.is_some()).bool(toggle).u32(width).u32(height);
                #[cfg(windows)]
                let w = w.u8(crate::take_editor_key().map_or(0, |key| key as u8));
                w
            }
            op::HAS_EDITOR => w.bool(self.driver()?.editor().is_some()),
            #[cfg(windows)]
            op::EMBED => {
                crate::editor::space::install();
                if self.window.is_some() || self.embedded { return err("editor already open"); }
                let parent = crate::editor::Parent::Win32(r.u32()? as usize as *mut _);
                let scale = r.f64()?;
                let editor = self.driver()?.editor().ok_or_else(|| Error("no plugin editor".into()))?;
                let (width, height) = editor.attach(parent, scale)?;
                self.embedded = true;
                w.u32(width).u32(height)
            }
            #[cfg(windows)]
            op::DETACH => {
                self.close_editor();
                w
            }
            op::OPEN_EDITOR => {
                let title = r.str()?;
                if let Some(win) = &self.window {
                    win.focus();
                    return Ok(w);
                }
                let window = crate::editor::Window::new(&title)?;
                let editor = self.driver()?.editor().ok_or_else(|| Error("this plugin has no window of its own".into()))?;
                let (wd, ht) = editor.attach(window.parent(), window.parent().scale())?;
                #[cfg(windows)]
                window.controls();
                window.resize(wd, ht);
                window.show();
                self.window = Some(window);
                w
            }
            #[cfg(windows)]
            op::PIN_EDITOR => {
                let Some(window) = &self.window else { return err("editor is closed") };
                w.bool(window.toggle_pin()?)
            }
            op::CLOSE_EDITOR => {
                self.close_editor();
                w
            }
            t => return err(format!("unknown call {t}")),
        })
    }

    fn activate(&mut self, rate: f64, max: usize, name: &str, channels: usize) -> Result<W> {
        if self.worker.is_some() {
            self.stop_worker();
            self.driver()?.deactivate();
        }
        let wide = wide_for(channels);
        let shm = Arc::new(Shm::open(name, shm_len(max, wide))?);
        let signal = Arc::new(Signal::open(name)?);
        let (mut main, audio_end) = queue::pair();
        let (nudges, mut nudged) = rtrb::RingBuffer::new(1024);
        let mut audio = self.driver()?.activate(rate, max as u32, channels, audio_end)?;
        let (keyed, pairs, width) = (audio.keyed(), audio.extra_pairs().min(MAX_PAIRS), audio.width().clamp(2, wide));
        let (s, g) = (shm.clone(), signal.clone());
        let thread = std::thread::Builder::new()
            .name("sandbox-audio".into())
            .spawn(move || {
                crate::threads::mark_audio();
                let h = s.header();
                let mut done = 0u64;
                let mut events: Vec<Event> = Vec::with_capacity(MAX_EVENTS);
                let mut points: Vec<crate::ParamPoint> = Vec::with_capacity(MAX_PARAMS);
                loop {
                    g.wait();
                    let hd = unsafe { &mut *h };
                    if hd.quit.load(Ordering::Acquire) != 0 {
                        break;
                    }
                    let go = hd.go.load(Ordering::Acquire);
                    if go == done {
                        continue;
                    }
                    let (queued, all) = ((hd.params_queued as usize).min(MAX_PARAMS), (hd.params_in as usize).min(MAX_PARAMS));
                    for pv in &hd.param_in[..queued.min(all)] {
                        main.send(pv.id, pv.v);
                    }
                    points.clear();
                    points.extend(hd.param_in[queued.min(all)..all].iter().map(|pv| crate::ParamPoint { frame: pv.frame, id: pv.id, value: pv.v }));
                    while let Ok((id, v)) = nudged.pop() {
                        main.send(id, v);
                    }
                    let frames = (hd.frames as usize).min(max);
                    events.clear();
                    events.extend(hd.event[..(hd.events as usize).min(MAX_EVENTS)].iter().map(|e| Event { wide_cents: e.wide_cents, frame: e.frame, data: [e.data[0], e.data[1], e.data[2]] }));
                    let ch = |k: usize| unsafe { std::slice::from_raw_parts_mut(s.channel(k, max), frames) };
                    let ins: [&[f32]; WIDE] = std::array::from_fn(|c| if c < width { &*ch(c) } else { &[] });
                    let mut outs: [&mut [f32]; WIDE] = std::array::from_fn(|c| if c < width { ch(out_at(wide) + c) } else { Default::default() });
                    let io = Io { input: &ins[..width], output: &mut outs[..width], key: (hd.keyed != 0).then(|| [&*ch(key_at(wide)), &*ch(key_at(wide) + 1)]), frames, params: &points };
                    let [seconds, beats, tempo, ts_num, ts_denom, playing, bar, bar_start] = hd.transport;
                    audio.transport(&crate::Transport {
                        seconds, beats, tempo, ts_num, ts_denom, playing: playing != 0.0, bar: bar as i32, bar_start,
                        recording: hd.recording != 0, cycle: (hd.looping != 0).then_some(hd.cycle),
                    });
                    audio.process(io, &events);
                    for k in 0..pairs {
                        for c in 0..2 {
                            if let Some(src) = audio.extra_out(k, c) {
                                ch(extra_at(wide) + 2 * k + c).copy_from_slice(&src[..frames]);
                            }
                        }
                    }
                    let mut n = 0;
                    for (id, v, live) in main.received().take(MAX_PARAMS) {
                        hd.param_out[n] = ParamReport { id, live: live.into(), v };
                        n += 1;
                    }
                    hd.params_out = n as u32;
                    done = go;
                    hd.done.store(go, Ordering::Release);
                }
                audio.stop();
            })
            .map_err(|e| Error(e.to_string()))?;
        self.worker = Some((shm, signal, thread));
        self.nudges = Some(nudges);
        Ok(W::default().bool(keyed).u32(pairs as u32).u32(width as u32))
    }

    /// Stop the audio thread of the plugin's last start, if it has one.
    fn stop_worker(&mut self) {
        self.nudges = None;
        if let Some((shm, signal, thread)) = self.worker.take() {
            unsafe { (*shm.header()).quit.store(1, Ordering::Release) };
            signal.post();
            let _ = thread.join();
        }
    }

    fn close_editor(&mut self) {
        let window = self.window.take();
        if (std::mem::take(&mut self.embedded) || window.is_some())
            && let Some(e) = self.driver.as_mut().and_then(|d| d.editor())
        {
            e.detach();
        }
    }

    /// Keep the plugin's windows and callbacks going between calls.
    fn tick(&mut self) {
        crate::editor::pump();
        crate::run_loop::run(Instant::now());
        if self.window.as_ref().is_some_and(|w| w.closed()) {
            self.close_editor();
        }
        if let (Some(win), Some(d)) = (&self.window, self.driver.as_mut())
            && let Some((w, h)) = d.editor().and_then(|e| e.requested_size())
        {
            win.resize(w, h);
        }
    }

    fn stop(&mut self) {
        self.close_editor();
        self.stop_worker();
        self.driver = None;
    }
}
