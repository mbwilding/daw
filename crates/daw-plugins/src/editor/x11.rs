//! An editor's window on Linux and the BSDs: an X11 child of the window the host gives, with
//! rune drawing into it. Everything runs on the host's main thread, as on Windows: the host's
//! run loop (CLAP's posix fd or timer support, VST3's `IRunLoop`) calls [`service`] when the X
//! connection or the frames pipe can be read, which hands the input to the editors and draws
//! the frames `pace` asked for. libX11 is loaded at run time.

// The keysyms keep X's own names.
#![allow(non_upper_case_globals)]

use super::pace::{self, Slot};
use super::{Params, View, spec};
use rune_plugin::embed::LayerHost;
use rune_plugin::raw_window_handle::{RawDisplayHandle, RawWindowHandle, XlibDisplayHandle, XlibWindowHandle};
use rune_plugin::{Cursor, Key, KeyEvent, Mods, PhysicalInput};
use std::cell::{OnceCell, RefCell};
use std::ffi::{CStr, c_void};
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use x11_dl::keysym::*;
use x11_dl::xlib::{self, Xlib};

/// Points a mouse wheel's notch moves, as rune's own windows have it.
const NOTCH: f32 = 40.0;
const EVENTS: i64 = xlib::ExposureMask | xlib::StructureNotifyMask | xlib::PointerMotionMask | xlib::ButtonPressMask | xlib::ButtonReleaseMask | xlib::KeyPressMask | xlib::KeyReleaseMask | xlib::EnterWindowMask | xlib::LeaveWindowMask;

/// The display's refresh in millihertz, once an editor has asked XRandR, or 0.
static RATE: AtomicU32 = AtomicU32::new(0);

/// This thread's connection to the X server, shared by its editors.
struct X {
    lib: Xlib,
    display: *mut xlib::Display,
    cursors: RefCell<Vec<(Cursor, xlib::Cursor)>>,
    open: RefCell<Vec<(xlib::Window, Rc<RefCell<Inner>>)>>,
}

thread_local! {
    // Never dropped: libX11 can't be unloaded under a connection still open, which Mesa's
    // presenting threads may yet use.
    static X: OnceCell<Option<&'static X>> = const { OnceCell::new() };
}

fn x() -> Option<&'static X> {
    X.with(|x| {
        *x.get_or_init(|| {
            let lib = Xlib::open().ok()?;
            let display = unsafe { (lib.XOpenDisplay)(std::ptr::null()) };
            if display.is_null() {
                return None;
            }
            follow_rate(&lib, display);
            Some(Box::leak(Box::new(X { lib, display, cursors: RefCell::new(Vec::new()), open: RefCell::new(Vec::new()) })))
        })
    })
}

/// Note the display's refresh rate for the frames thread, if XRandR says.
fn follow_rate(lib: &Xlib, display: *mut xlib::Display) {
    // Kept loaded: it hooks itself into the connection.
    let Ok(xrandr) = x11_dl::xrandr::Xrandr::open().map(ManuallyDrop::new) else { return };
    unsafe {
        let screen = (xrandr.XRRGetScreenInfo)(display, (lib.XDefaultRootWindow)(display));
        if screen.is_null() {
            return;
        }
        let hz = (xrandr.XRRConfigCurrentRate)(screen);
        (xrandr.XRRFreeScreenConfigInfo)(screen);
        if hz > 0 {
            RATE.store(hz as u32 * 1000, Ordering::Relaxed);
        }
    }
}

/// The pipe the frames thread wakes the editors' thread through: its read and write ends.
fn pipe() -> Option<(i32, i32)> {
    static PIPE: OnceLock<Option<(i32, i32)>> = OnceLock::new();
    *PIPE.get_or_init(|| {
        let mut fds = [0; 2];
        (unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } == 0).then_some((fds[0], fds[1]))
    })
}

/// What the host's run loop watches for reading on the editors' behalf: the X connection and
/// the frames pipe.
pub(crate) fn fds() -> Option<[i32; 2]> {
    let x = x()?;
    let (read, _) = pipe()?;
    Some([unsafe { (x.lib.XConnectionNumber)(x.display) }, read])
}

/// Hand the editors their input and draw the frames asked for: the host calls this when a
/// descriptor from [`fds`] is ready, or on its timer.
pub(crate) fn service() {
    let Some(x) = x() else { return };
    if let Some((read, _)) = pipe() {
        let mut buf = [0u8; 64];
        while unsafe { libc::read(read, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }
    x.pump();
    let mut at = 0;
    loop {
        let Some(inner) = x.open.borrow().get(at).map(|(_, i)| i.clone()) else { break };
        at += 1;
        if let Ok(mut inner) = inner.try_borrow_mut()
            && inner.slot.posted()
        {
            inner.draw(x);
        }
    }
    x.pump();
}

/// The display scale from the X resources' `Xft.dpi`, as desktops set it.
pub(crate) fn scale_of(_: *mut c_void) -> f32 {
    let dpi = x().and_then(|x| {
        let text = unsafe { (x.lib.XResourceManagerString)(x.display) };
        if text.is_null() {
            return None;
        }
        let text = unsafe { CStr::from_ptr(text) }.to_str().ok()?;
        text.lines().find_map(|l| l.strip_prefix("Xft.dpi:")).and_then(|v| v.trim().parse::<f32>().ok())
    });
    dpi.map_or(1.0, |d| (d / 96.0).max(1.0))
}

impl X {
    /// Hand each waiting event to its editor.
    fn pump(&self) {
        unsafe {
            while (self.lib.XPending)(self.display) > 0 {
                let mut ev: xlib::XEvent = std::mem::zeroed();
                (self.lib.XNextEvent)(self.display, &mut ev);
                let win = ev.any.window;
                let Some(inner) = self.open.borrow().iter().find(|(w, _)| *w == win).map(|(_, i)| i.clone()) else { continue };
                if let Ok(mut inner) = inner.try_borrow_mut() {
                    inner.handle(self, &mut ev);
                }
            }
        }
    }

    fn cursor(&self, c: Cursor) -> xlib::Cursor {
        if let Some(&(_, made)) = self.cursors.borrow().iter().find(|(k, _)| *k == c) {
            return made;
        }
        let made = unsafe { (self.lib.XCreateFontCursor)(self.display, font_cursor(c)) };
        self.cursors.borrow_mut().push((c, made));
        made
    }
}

/// The X cursor font's shape for `c`.
fn font_cursor(c: Cursor) -> u32 {
    const ARROW: u32 = 68;
    match c {
        Cursor::Pointer => 60,
        Cursor::Text => 152,
        Cursor::Grab | Cursor::Grabbing | Cursor::Move | Cursor::AllScroll => 52,
        Cursor::NotAllowed => 0,
        Cursor::ResizeColumn | Cursor::ResizeEw | Cursor::ResizeE | Cursor::ResizeW => 108,
        Cursor::ResizeRow | Cursor::ResizeNs | Cursor::ResizeN | Cursor::ResizeS => 116,
        Cursor::ResizeNwse => 14,
        Cursor::ResizeNesw => 12,
        Cursor::Crosshair | Cursor::Cell => 34,
        Cursor::Help => 92,
        Cursor::Progress | Cursor::Wait => 150,
        _ => ARROW,
    }
}

/// The modifier keys an event's state holds.
fn mods_of(state: u32) -> Mods {
    let ctrl = state & xlib::ControlMask != 0;
    Mods { shift: state & xlib::ShiftMask != 0, cmd: ctrl, alt: state & xlib::Mod1Mask != 0, ctrl, logo: state & xlib::Mod4Mask != 0 }
}

/// The state bit a modifier key holds down, for the key itself: X reports the state before it.
fn modifier(keysym: u32) -> u32 {
    match keysym {
        XK_Shift_L | XK_Shift_R => xlib::ShiftMask,
        XK_Control_L | XK_Control_R => xlib::ControlMask,
        XK_Alt_L | XK_Alt_R | XK_Meta_L | XK_Meta_R => xlib::Mod1Mask,
        XK_Super_L | XK_Super_R => xlib::Mod4Mask,
        _ => 0,
    }
}

/// The key rune knows for `keysym`, beyond those that type text.
fn key_of(keysym: u32, mods: Mods) -> Option<Key> {
    Some(match keysym {
        XK_Return | XK_KP_Enter => Key::Enter,
        XK_Escape => Key::Escape,
        XK_BackSpace => Key::Backspace,
        XK_Delete | XK_KP_Delete => Key::Delete,
        XK_Tab | XK_ISO_Left_Tab => Key::Tab,
        XK_Left | XK_KP_Left => Key::Left,
        XK_Right | XK_KP_Right => Key::Right,
        XK_Up | XK_KP_Up => Key::Up,
        XK_Down | XK_KP_Down => Key::Down,
        XK_Home | XK_KP_Home => Key::Home,
        XK_End | XK_KP_End => Key::End,
        XK_Prior | XK_KP_Prior => Key::PageUp,
        XK_Next | XK_KP_Next => Key::PageDown,
        XK_a..=XK_z | XK_A..=XK_Z if mods.ctrl && !mods.alt => Key::Command((keysym as u8 as char).to_ascii_lowercase()),
        _ => return None,
    })
}

struct Inner {
    ui: LayerHost<View>,
    slot: Arc<Slot>,
    win: xlib::Window,
    scale: f32,
    pixels: (u32, u32),
    mods: Mods,
    cursor: Cursor,
}

pub(crate) struct Window {
    win: xlib::Window,
    inner: ManuallyDrop<Rc<RefCell<Inner>>>,
    slot: Arc<Slot>,
}

impl Window {
    /// Open inside the host's X window `parent`, `pixels` big at `scale`.
    ///
    /// # Safety
    /// `parent` must be the id of a live X window, outliving the one returned, and this the
    /// host's main thread.
    pub(crate) unsafe fn open(parent: *mut c_void, params: Rc<dyn Params>, pixels: (u32, u32), scale: f32) -> Result<Window, String> {
        super::pin();
        let x = x().ok_or("couldn't reach the X server (is DISPLAY set?)")?;
        let (_, wake_fd) = pipe().ok_or("couldn't make a pipe for the editor's frames")?;
        let (w, h) = (pixels.0.max(1), pixels.1.max(1));
        let win = unsafe {
            let mut attrs: xlib::XSetWindowAttributes = std::mem::zeroed();
            attrs.event_mask = EVENTS;
            attrs.background_pixmap = 0;
            let win = (x.lib.XCreateWindow)(x.display, parent as xlib::Window, 0, 0, w, h, 0, 0, xlib::InputOutput as u32, std::ptr::null_mut(), xlib::CWEventMask | xlib::CWBackPixmap, &mut attrs);
            (x.lib.XMapWindow)(x.display, win);
            (x.lib.XSync)(x.display, xlib::False);
            win
        };
        if win == 0 {
            return Err("couldn't make the editor's X window".into());
        }
        let screen = unsafe { (x.lib.XDefaultScreen)(x.display) };
        let display = RawDisplayHandle::Xlib(XlibDisplayHandle::new(std::ptr::NonNull::new(x.display.cast()), screen));
        let points = (w as f32 / scale, h as f32 / scale);
        let post: pace::Post = Box::new(move || {
            let b = 1u8;
            (unsafe { libc::write(wake_fd, (&b as *const u8).cast(), 1) }) == 1 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN)
        });
        let slot = Slot::new(post, params.changes());
        let view = View::new(params);
        let wake = slot.clone();
        // SAFETY: the window lives until `Drop`, which drops the host first, on this thread.
        let made = unsafe { LayerHost::from_window_handle(display, RawWindowHandle::Xlib(XlibWindowHandle::new(win)), &spec(), view, points, scale, true, Arc::new(move || wake.want())) };
        let mut ui = match made {
            Ok(ui) => ui,
            Err(e) => {
                unsafe {
                    (x.lib.XDestroyWindow)(x.display, win);
                    (x.lib.XFlush)(x.display);
                }
                return Err(e);
            }
        };
        super::menus_inside(ui.runtime_mut());
        let inner = Rc::new(RefCell::new(Inner { ui, slot: slot.clone(), win, scale, pixels: (w, h), mods: Mods::default(), cursor: Cursor::Default }));
        x.open.borrow_mut().push((win, inner.clone()));
        pace::add(slot.clone());
        Ok(Window { win, inner: ManuallyDrop::new(inner), slot })
    }

    pub(crate) fn set_pixels(&self, (w, h): (u32, u32)) {
        let Some(x) = x() else { return };
        unsafe {
            (x.lib.XResizeWindow)(x.display, self.win, w.max(1), h.max(1));
            (x.lib.XFlush)(x.display);
        }
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            let s = inner.scale;
            inner.resize((w.max(1), h.max(1)), s);
        }
    }

    pub(crate) fn set_scale(&self, scale: f32) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            let pixels = inner.pixels;
            inner.resize(pixels, scale);
        }
    }

    pub(crate) fn show(&self, on: bool) {
        let Some(x) = x() else { return };
        unsafe {
            if on {
                (x.lib.XMapWindow)(x.display, self.win);
            } else {
                (x.lib.XUnmapWindow)(x.display, self.win);
            }
            (x.lib.XFlush)(x.display);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        pace::remove(&self.slot);
        let x = x();
        if let Some(x) = &x {
            x.open.borrow_mut().retain(|(w, _)| *w != self.win);
        }
        // The surface goes before the window it draws on.
        unsafe { ManuallyDrop::drop(&mut self.inner) };
        if let Some(x) = x {
            unsafe {
                (x.lib.XDestroyWindow)(x.display, self.win);
                (x.lib.XFlush)(x.display);
            }
        }
    }
}

impl Inner {
    fn draw(&mut self, x: &X) {
        let cursor = super::draw(&mut self.ui, &self.slot);
        if cursor != self.cursor {
            self.cursor = cursor;
            unsafe {
                (x.lib.XDefineCursor)(x.display, self.win, x.cursor(cursor));
                (x.lib.XFlush)(x.display);
            }
        }
    }

    fn rt(&mut self) -> &mut rune_plugin::Runtime<View> {
        self.ui.runtime_mut()
    }

    fn resize(&mut self, pixels: (u32, u32), scale: f32) {
        self.pixels = pixels;
        self.scale = scale;
        self.ui.resize((pixels.0 as f32 / scale, pixels.1 as f32 / scale), scale);
        self.slot.want();
    }

    /// Tell rune when the modifier keys held change.
    fn follow_mods(&mut self, state: u32) {
        let now = mods_of(state);
        if now != self.mods {
            self.mods = now;
            self.ui.runtime_mut().physical_input(PhysicalInput::Modifiers(now));
        }
    }

    fn handle(&mut self, x: &X, ev: &mut xlib::XEvent) {
        let s = self.scale;
        match ev.get_type() {
            xlib::Expose => {}
            xlib::ConfigureNotify => {
                let c = unsafe { ev.configure };
                let pixels = (c.width.max(1) as u32, c.height.max(1) as u32);
                if pixels != self.pixels {
                    self.resize(pixels, s);
                }
            }
            xlib::MotionNotify => {
                let m = unsafe { ev.motion };
                self.follow_mods(m.state);
                self.rt().pointer_move(m.x as f32 / s, m.y as f32 / s);
            }
            xlib::EnterNotify => {
                let c = unsafe { ev.crossing };
                self.follow_mods(c.state);
                self.rt().pointer_move(c.x as f32 / s, c.y as f32 / s);
            }
            xlib::LeaveNotify => {
                let c = unsafe { ev.crossing };
                // A button held keeps the pointer, as a capture does on Windows.
                if c.mode != xlib::NotifyNormal || c.state & (xlib::Button1Mask | xlib::Button3Mask) != 0 {
                    return;
                }
                self.rt().pointer_leave();
            }
            xlib::ButtonPress => {
                let b = unsafe { ev.button };
                self.follow_mods(b.state);
                let (px, py) = (b.x as f32 / s, b.y as f32 / s);
                match b.button {
                    1 => {
                        self.rt().pointer_down(px, py);
                        unsafe { (x.lib.XSetInputFocus)(x.display, self.win, xlib::RevertToParent, xlib::CurrentTime) };
                    }
                    3 => self.rt().secondary_down(px, py),
                    4 => self.rt().wheel(px, py, NOTCH),
                    5 => self.rt().wheel(px, py, -NOTCH),
                    6 => self.rt().wheel_xy(px, py, NOTCH, 0.0),
                    7 => self.rt().wheel_xy(px, py, -NOTCH, 0.0),
                    _ => return,
                }
            }
            xlib::ButtonRelease => {
                let b = unsafe { ev.button };
                self.follow_mods(b.state);
                let (px, py) = (b.x as f32 / s, b.y as f32 / s);
                match b.button {
                    1 => self.rt().pointer_up(px, py),
                    3 => self.rt().secondary_up(px, py),
                    _ => return,
                }
            }
            t @ (xlib::KeyPress | xlib::KeyRelease) => {
                let mut text = [0u8; 16];
                let mut keysym = 0;
                let n = unsafe { (x.lib.XLookupString)(&mut ev.key, text.as_mut_ptr().cast(), text.len() as i32, &mut keysym, std::ptr::null_mut()) };
                let keysym = keysym as u32;
                let bit = modifier(keysym);
                let state = unsafe { ev.key.state };
                self.follow_mods(if t == xlib::KeyPress { state | bit } else { state & !bit });
                if t == xlib::KeyRelease || bit != 0 {
                    return;
                }
                let mods = self.mods;
                if let Some(key) = key_of(keysym, mods) {
                    self.rt().key(KeyEvent { key, mods });
                } else if !(mods.ctrl && !mods.alt) {
                    // XLookupString gives Latin-1.
                    let typed: String = text[..n.clamp(0, text.len() as i32) as usize].iter().map(|&b| b as char).filter(|c| !c.is_control()).collect();
                    if typed.is_empty() {
                        return;
                    }
                    self.rt().key(KeyEvent { key: Key::Text(typed), mods });
                }
            }
            _ => return,
        }
        self.slot.want();
    }
}

/// The display's refresh at the rate XRandR gives, or 60 Hz: X has no vblank to wait on
/// without a GPU context of its own.
pub(crate) struct Clock;

impl pace::Vblank for Clock {
    fn new() -> Clock {
        Clock
    }

    fn wait(&mut self) {
        let rate = RATE.load(Ordering::Relaxed);
        let period = if rate >= 20_000 { std::time::Duration::from_nanos(1_000_000_000_000 / rate as u64) } else { pace::FRAME };
        pace::sleep_to_tick(period);
    }
}
