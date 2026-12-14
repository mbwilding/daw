//! Native windows that plugins draw their own editors into.

use crate::Result;
use std::ffi::c_void;

/// The native view a plugin attaches its editor to.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) enum Parent {
    Win32(*mut c_void),
    Cocoa(*mut c_void),
    X11(u64),
}

impl Parent {
    /// How many pixels a point is where the view sits, for the editor to draw at.
    pub fn scale(self) -> f64 {
        #[cfg(windows)]
        if let Parent::Win32(h) = self {
            let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(h.cast()) };
            return if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        }
        1.0
    }
}

/// Where an embedded editor sits in the app's window, in the window's pixels: the editor's
/// top-left, and the part of the window it may show in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub clip: [i32; 4],
}

/// What a plugin's window looked like, as RGBA rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A format's editor calls.
pub(crate) trait Editable {
    /// Attach the editor to `parent`, drawn at `scale` pixels a point, and return the size it
    /// wants in pixels.
    fn attach(&mut self, parent: Parent, scale: f64) -> Result<(u32, u32)>;
    fn detach(&mut self);
    /// A new size the plugin asked for since the last call.
    fn requested_size(&mut self) -> Option<(u32, u32)> {
        None
    }
}

#[cfg(windows)]
pub(crate) use win32::{Embed, Window, pump};

/// A plugin editor's place inside the app's own window.
#[cfg(not(windows))]
pub(crate) struct Embed;

#[cfg(not(windows))]
impl Embed {
    pub fn new() -> Result<Embed> {
        crate::err("editors can't sit in the app's window on this platform yet")
    }
    pub fn parent(&self) -> Parent {
        Parent::X11(0)
    }
    pub fn resize(&self, _w: u32, _h: u32) {}
    pub fn place(&self, _at: Option<Place>) {}
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use x11::{Window, pump};

/// Handle the thread's waiting window messages.
#[cfg(not(any(windows, unix)))]
pub(crate) fn pump() {}
#[cfg(windows)]
pub use win32::set_dark;
#[cfg(windows)]
pub(crate) mod space;

/// Give plugin windows dark or light title bars to match the app.
#[cfg(not(windows))]
pub fn set_dark(_dark: bool) {}

#[cfg(target_os = "macos")]
pub(crate) use cocoa::{Window, pump};

#[cfg(not(any(windows, unix)))]
pub(crate) struct Window;

#[cfg(not(any(windows, unix)))]
impl Window {
    pub fn new(_title: &str) -> Result<Window> {
        crate::err("plugin windows aren't supported on this platform yet")
    }
    pub fn parent(&self) -> Parent {
        Parent::X11(0)
    }
    pub fn resize(&self, _w: u32, _h: u32) {}
    pub fn show(&self) {}
    pub fn show_hidden(&self) {}
    pub fn capture(&self) -> Option<super::Picture> {
        None
    }
    pub fn focus(&self) {}
    pub fn closed(&self) -> bool {
        true
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod x11 {
    use super::Parent;
    use crate::Result;
    use std::cell::{Cell, OnceCell, RefCell};
    use std::collections::HashSet;
    use x11_dl::xlib::{self, Xlib};

    struct X {
        lib: Xlib,
        display: *mut xlib::Display,
        delete: xlib::Atom,
    }

    thread_local! {
        static X: OnceCell<Option<X>> = const { OnceCell::new() };
        static CLOSED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    }

    /// Run `f` with this thread's X connection, opening it the first time.
    fn with<R>(f: impl FnOnce(&X) -> R) -> Option<R> {
        X.with(|x| {
            let x = x.get_or_init(|| {
                let lib = Xlib::open().ok()?;
                let display = unsafe { (lib.XOpenDisplay)(std::ptr::null()) };
                if display.is_null() {
                    return None;
                }
                let delete = unsafe { (lib.XInternAtom)(display, c"WM_DELETE_WINDOW".as_ptr(), xlib::False) };
                Some(X { lib, display, delete })
            });
            x.as_ref().map(f)
        })
    }

    /// Note windows the window manager asked to close, hiding them until the host lets go.
    pub fn pump() {
        with(|x| unsafe {
            while (x.lib.XPending)(x.display) > 0 {
                let mut ev: xlib::XEvent = std::mem::zeroed();
                (x.lib.XNextEvent)(x.display, &mut ev);
                if ev.get_type() == xlib::ClientMessage && ev.client_message.data.get_long(0) as xlib::Atom == x.delete {
                    let w = ev.client_message.window;
                    CLOSED.with(|c| c.borrow_mut().insert(w));
                    (x.lib.XUnmapWindow)(x.display, w);
                }
            }
        });
    }

    /// Have the server draw `win` and what's in it off screen, through the Composite extension
    /// (libXcomposite, loaded at run time), saying whether it will.
    fn redirect(x: &X, win: xlib::Window) -> bool {
        type Redirect = unsafe extern "C" fn(*mut xlib::Display, xlib::Window, i32);
        const MANUAL: i32 = 1;
        static LIB: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
        let (mut op, mut event, mut error) = (0, 0, 0);
        if unsafe { (x.lib.XQueryExtension)(x.display, c"Composite".as_ptr(), &mut op, &mut event, &mut error) } == 0 {
            return false;
        }
        let Some(lib) = LIB.get_or_init(|| unsafe { libloading::Library::new("libXcomposite.so.1") }.ok()) else { return false };
        let Ok(f) = (unsafe { lib.get::<Redirect>(b"XCompositeRedirectWindow\0") }) else { return false };
        unsafe { f(x.display, win, MANUAL) };
        true
    }

    /// A top-level X11 window a plugin's editor embeds itself in.
    pub struct Window {
        win: xlib::Window,
        shown: Cell<bool>,
    }

    impl Window {
        pub fn new(title: &str) -> Result<Window> {
            let title = std::ffi::CString::new(title.replace('\0', "")).unwrap_or_default();
            let win = with(|x| unsafe {
                let root = (x.lib.XDefaultRootWindow)(x.display);
                let win = (x.lib.XCreateSimpleWindow)(x.display, root, 0, 0, 400, 300, 0, 0, 0);
                (x.lib.XStoreName)(x.display, win, title.as_ptr());
                let mut delete = x.delete;
                (x.lib.XSetWMProtocols)(x.display, win, &mut delete, 1);
                (x.lib.XSelectInput)(x.display, win, xlib::StructureNotifyMask);
                (x.lib.XFlush)(x.display);
                win
            });
            match win {
                Some(win) if win != 0 => Ok(Window { win, shown: Cell::new(false) }),
                _ => crate::err("couldn't open an X11 window for the plugin (is DISPLAY set?)"),
            }
        }

        pub fn parent(&self) -> Parent {
            Parent::X11(self.win)
        }

        pub fn resize(&self, w: u32, h: u32) {
            with(|x| unsafe {
                (x.lib.XResizeWindow)(x.display, self.win, w.max(1), h.max(1));
                (x.lib.XFlush)(x.display);
            });
        }

        pub fn show(&self) {
            self.shown.set(true);
            CLOSED.with(|c| c.borrow_mut().remove(&self.win));
            with(|x| unsafe {
                (x.lib.XMapRaised)(x.display, self.win);
                (x.lib.XFlush)(x.display);
            });
        }

        /// Show the window where it can draw but can't be seen: kept from the window manager,
        /// and drawn off screen through the Composite extension where the server has it, or
        /// else moved off the screen.
        pub fn show_hidden(&self) {
            self.shown.set(true);
            with(|x| unsafe {
                let mut attrs: xlib::XSetWindowAttributes = std::mem::zeroed();
                attrs.override_redirect = xlib::True;
                (x.lib.XChangeWindowAttributes)(x.display, self.win, xlib::CWOverrideRedirect, &mut attrs);
                if !redirect(x, self.win) {
                    (x.lib.XMoveWindow)(x.display, self.win, -20_000, -20_000);
                }
                (x.lib.XMapWindow)(x.display, self.win);
                (x.lib.XFlush)(x.display);
            });
        }

        /// What the editor shows now, read back from the server: the window must be drawn off
        /// screen (`show_hidden` under Composite, or a compositing desktop) or on it.
        pub fn capture(&self) -> Option<super::Picture> {
            unsafe extern "C" fn ignore(_: *mut xlib::Display, _: *mut xlib::XErrorEvent) -> i32 {
                0
            }
            with(|x| unsafe {
                let mut attrs: xlib::XWindowAttributes = std::mem::zeroed();
                if (x.lib.XGetWindowAttributes)(x.display, self.win, &mut attrs) == 0 || attrs.map_state != xlib::IsViewable || attrs.width < 8 || attrs.height < 8 {
                    return None;
                }
                let (w, h) = (attrs.width as u32, attrs.height as u32);
                // A window the server can't read back is an error, not a reason to end the process.
                (x.lib.XSync)(x.display, xlib::False);
                let before = (x.lib.XSetErrorHandler)(Some(ignore));
                let image = (x.lib.XGetImage)(x.display, self.win, 0, 0, w, h, !0, xlib::ZPixmap);
                (x.lib.XSync)(x.display, xlib::False);
                (x.lib.XSetErrorHandler)(before);
                let img = image.as_ref()?;
                let mut rgba = Vec::new();
                if img.bits_per_pixel == 32 {
                    rgba.reserve((w * h * 4) as usize);
                    let channel = |p: u32, mask: u64| ((p as u64 & mask) >> mask.trailing_zeros()) as u8;
                    for y in 0..h as usize {
                        let row = img.data.add(y * img.bytes_per_line as usize) as *const u32;
                        for i in 0..w as usize {
                            let p = row.add(i).read_unaligned();
                            rgba.extend_from_slice(&[channel(p, img.red_mask), channel(p, img.green_mask), channel(p, img.blue_mask), 255]);
                        }
                    }
                }
                (x.lib.XDestroyImage)(image);
                (!rgba.is_empty()).then_some(super::Picture { width: w, height: h, rgba })
            })
            .flatten()
            .filter(|p| p.rgba.as_chunks::<4>().0.iter().any(|c| c[..3] != p.rgba[..3]))
        }

        pub fn focus(&self) {
            with(|x| unsafe {
                (x.lib.XRaiseWindow)(x.display, self.win);
                (x.lib.XFlush)(x.display);
            });
        }

        pub fn closed(&self) -> bool {
            self.shown.get() && CLOSED.with(|c| c.borrow().contains(&self.win))
        }
    }

    #[cfg(test)]
    impl Window {
        /// Ask our own window to close, as a window manager would.
        pub fn ask_to_close(&self) {
            with(|x| unsafe {
                let mut ev: xlib::XEvent = std::mem::zeroed();
                ev.client_message.type_ = xlib::ClientMessage;
                ev.client_message.window = self.win;
                ev.client_message.format = 32;
                ev.client_message.data.set_long(0, x.delete as _);
                (x.lib.XSendEvent)(x.display, self.win, xlib::False, 0, &mut ev);
                (x.lib.XSync)(x.display, xlib::False);
            });
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            CLOSED.with(|c| c.borrow_mut().remove(&self.win));
            with(|x| unsafe {
                (x.lib.XDestroyWindow)(x.display, self.win);
                (x.lib.XFlush)(x.display);
            });
        }
    }
}

#[cfg(target_os = "macos")]
mod cocoa {
    use super::Parent;
    use crate::Result;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use std::cell::Cell;

    /// Hand AppKit's waiting events out, for a process that doesn't run its own loop: a
    /// plugin's own process, or one taking a picture of its window.
    pub fn pump() {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        if MainThreadMarker::new().is_none() {
            return;
        }
        let (Some(app_class), Some(date)) = (AnyClass::get(c"NSApplication"), AnyClass::get(c"NSDate")) else { return };
        thread_local! {
            static READY: Cell<bool> = const { Cell::new(false) };
        }
        unsafe {
            let app: *mut AnyObject = msg_send![app_class, sharedApplication];
            if !READY.with(|r| r.replace(true)) {
                let _: bool = msg_send![app, setActivationPolicy: 1isize];
                let _: () = msg_send![app, finishLaunching];
            }
            let mode = NSString::from_str("kCFRunLoopDefaultMode");
            let past: *mut AnyObject = msg_send![date, distantPast];
            loop {
                let ev: *mut AnyObject = msg_send![app, nextEventMatchingMask: usize::MAX, untilDate: past, inMode: &*mode, dequeue: true];
                if ev.is_null() {
                    break;
                }
                let _: () = msg_send![app, sendEvent: ev];
            }
        }
    }

    /// A plain window on the main thread that a plugin's view goes inside. Closing it only
    /// hides it, so the host sees it was closed and lets the plugin go first.
    pub struct Window {
        window: Retained<NSWindow>,
        shown: Cell<bool>,
    }

    impl Window {
        pub fn new(title: &str) -> Result<Window> {
            let Some(mtm) = MainThreadMarker::new() else { return crate::err("plugin windows open from the main thread") };
            let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
            let rect = NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(400.0, 300.0));
            let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(mtm.alloc(), rect, style, NSBackingStoreType::Buffered, false) };
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&NSString::from_str(title));
            window.center();
            Ok(Window { window, shown: Cell::new(false) })
        }

        pub fn parent(&self) -> Parent {
            Parent::Cocoa(self.window.contentView().map_or(std::ptr::null_mut(), |v| Retained::as_ptr(&v) as *mut _))
        }

        pub fn resize(&self, w: u32, h: u32) {
            self.window.setContentSize(NSSize::new(w as f64, h as f64));
        }

        pub fn show(&self) {
            self.shown.set(true);
            self.window.makeKeyAndOrderFront(None);
        }

        pub fn show_hidden(&self) {
            self.shown.set(true);
            self.window.setFrameTopLeftPoint(NSPoint::new(-20_000.0, -20_000.0));
            self.window.orderBack(None);
        }

        pub fn capture(&self) -> Option<super::Picture> {
            None
        }

        pub fn focus(&self) {
            self.window.makeKeyAndOrderFront(None);
        }

        pub fn closed(&self) -> bool {
            self.shown.get() && !self.window.isVisible()
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.window.close();
        }
    }
}

#[cfg(windows)]
mod win32 {
    use super::Parent;
    use crate::Result;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub(super) const CLASS: &str = "daw-plugin-editor";

    static DARK: AtomicBool = AtomicBool::new(true);
    static OPEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    fn paint_title(hwnd: HWND, dark: bool) {
        let on: i32 = dark.into();
        unsafe {
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&on as *const i32).cast(), 4);
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }

    /// Give plugin windows, open now or later, dark or light title bars.
    pub fn set_dark(dark: bool) {
        if DARK.swap(dark, Ordering::Relaxed) == dark {
            return;
        }
        for &hwnd in OPEN.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            paint_title(hwnd as HWND, dark);
        }
    }

    /// The app's own window on this thread, to keep plugin windows above: the largest visible
    /// top-level window that isn't a plugin's.
    fn owner() -> HWND {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        struct Best {
            hwnd: HWND,
            area: i64,
        }
        unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> i32 {
            unsafe {
                let best = &mut *(l as *mut Best);
                let mut name = [0u16; 64];
                let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
                let ours = String::from_utf16_lossy(&name[..n]) == CLASS;
                if !ours && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() && GetParent(hwnd).is_null() {
                    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    GetWindowRect(hwnd, &mut r);
                    let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                    if area > best.area {
                        *best = Best { hwnd, area };
                    }
                }
                1
            }
        }
        let mut best = Best { hwnd: std::ptr::null_mut(), area: 0 };
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), &mut best as *mut Best as LPARAM) };
        best.hwnd
    }

    /// Handle the thread's waiting window messages.
    pub fn pump() {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub struct Window {
        hwnd: HWND,
        flags: Arc<WindowFlags>,
    }

    #[derive(Default)]
    struct WindowFlags {
        closed: AtomicBool,
        bypass: AtomicBool,
        requested: AtomicBool,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    pub(super) const EMBED_CLASS: &str = "daw-plugin-embed";

    fn register(name: &str, proc: WNDPROC) -> Vec<u16> {
        super::space::install();
        let class = wide(name);
        unsafe {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: proc,
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: GetModuleHandleW(std::ptr::null()),
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
        }
        class
    }

    /// A plugin editor's place inside the app's window: a clipping window over the part of the
    /// app it shows in, holding the editor at its own size so it scrolls under the clip.
    pub struct Embed {
        clip: HWND,
        inner: HWND,
    }

    impl Embed {
        pub fn new() -> Result<Embed> {
            Self::in_window(owner() as isize)
        }

        pub fn in_window(handle: isize) -> Result<Embed> {
            let app = handle as HWND;
            // Only attach to a live UI window on this thread.
            if app.is_null() || unsafe { GetWindowThreadProcessId(app, std::ptr::null_mut()) != windows_sys::Win32::System::Threading::GetCurrentThreadId() } {
                return crate::err("there's no app window to show the plugin in");
            }
            let class = register(EMBED_CLASS, Some(DefWindowProcW));
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
                let clip = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), style, 0, 0, 1, 1, app, std::ptr::null_mut(), instance, std::ptr::null());
                if clip.is_null() {
                    return crate::err("couldn't make room for the plugin in the app's window");
                }
                let inner = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), style | WS_VISIBLE, 0, 0, 1, 1, clip, std::ptr::null_mut(), instance, std::ptr::null());
                if inner.is_null() {
                    DestroyWindow(clip);
                    return crate::err("couldn't make room for the plugin in the app's window");
                }
                Ok(Embed { clip, inner })
            }
        }

        pub fn parent(&self) -> Parent {
            Parent::Win32(self.inner)
        }

        pub fn resize(&self, w: u32, h: u32) {
            unsafe { SetWindowPos(self.inner, std::ptr::null_mut(), 0, 0, w as i32, h as i32, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }

        /// Show the editor at `at`, or hide it.
        pub fn place(&self, at: Option<super::Place>) {
            unsafe {
                match at {
                    Some(p) if p.clip[2] > 0 && p.clip[3] > 0 => {
                        let [x, y, w, h] = p.clip;
                        SetWindowPos(self.inner, std::ptr::null_mut(), p.x - x, p.y - y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        SetWindowPos(self.clip, HWND_TOP, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    }
                    _ => {
                        ShowWindow(self.clip, SW_HIDE);
                    }
                }
            }
        }

        #[cfg(test)]
        pub(super) fn handles(&self) -> (HWND, HWND) {
            (self.clip, self.inner)
        }
    }

    impl Drop for Embed {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.clip) };
        }
    }

    const PIN_EDITOR: usize = 0x1f00;
    const BYPASS_EDITOR: usize = 0x1f10;

    fn label(hwnd: HWND, id: usize, name: &str) {
        unsafe {
            let menu = GetMenu(hwnd);
            if !menu.is_null() {
                ModifyMenuW(menu, id as u32, MF_BYCOMMAND | MF_STRING, id, wide(name).as_ptr());
                DrawMenuBar(hwnd);
            }
        }
    }

    fn toggle_pin(hwnd: HWND) -> Result<bool> {
        unsafe {
            let pin = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0;
            let order = if pin { HWND_TOPMOST } else { HWND_NOTOPMOST };
            if SetWindowPos(hwnd, order, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE) == 0 {
                return crate::err("couldn't change the plugin window order");
            }
            CheckMenuItem(GetSystemMenu(hwnd, 0), PIN_EDITOR as u32, MF_BYCOMMAND | if pin { MF_CHECKED } else { MF_UNCHECKED });
            label(hwnd, PIN_EDITOR, if pin { "\u{2713} Pinned" } else { "Pin on top" });
            Ok(pin)
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if (msg == WM_SYSCOMMAND && w & 0xfff0 == PIN_EDITOR) || (msg == WM_COMMAND && l == 0 && w == PIN_EDITOR) {
                let _ = toggle_pin(hwnd);
                return 0;
            }
            if msg == WM_CLOSE || (msg == WM_COMMAND && l == 0 && w == BYPASS_EDITOR) {
                let flags = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowFlags;
                if let Some(flags) = flags.as_ref() {
                    if msg == WM_CLOSE {
                        flags.closed.store(true, Ordering::Relaxed);
                        ShowWindow(hwnd, SW_HIDE);
                    } else {
                        flags.requested.fetch_xor(true, Ordering::Relaxed);
                    }
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
    }

    impl Window {
        pub fn new(title: &str) -> Result<Window> {
            let class = register(CLASS, Some(proc));
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let title = wide(title);
                let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), STYLE, CW_USEDEFAULT, CW_USEDEFAULT, 400, 300, owner(), std::ptr::null_mut(), instance, std::ptr::null());
                if hwnd.is_null() {
                    return crate::err("couldn't create a window for the plugin");
                }
                let flags = Arc::new(WindowFlags::default());
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(&flags) as _);
                AppendMenuW(GetSystemMenu(hwnd, 0), MF_STRING, PIN_EDITOR, wide("Pin on top").as_ptr());
                paint_title(hwnd, DARK.load(Ordering::Relaxed));
                OPEN.lock().unwrap_or_else(|e| e.into_inner()).push(hwnd as isize);
                Ok(Window { hwnd, flags })
            }
        }

        /// Use non-client space so the plugin receives its exact requested
        /// pixels. Hidden preview captures have no controls.
        pub fn controls(&self) {
            unsafe {
                let menu = CreateMenu();
                if menu.is_null() { return; }
                AppendMenuW(menu, MF_STRING, BYPASS_EDITOR, wide("\u{25cf} Enabled").as_ptr());
                AppendMenuW(menu, MF_STRING, PIN_EDITOR, wide("Pin on top").as_ptr());
                if SetMenu(self.hwnd, menu) == 0 { DestroyMenu(menu); }
            }
        }

        pub fn sync_bypass(&self, bypass: bool) -> bool {
            if self.flags.bypass.swap(bypass, Ordering::Relaxed) != bypass {
                label(self.hwnd, BYPASS_EDITOR, if bypass { "\u{25cb} Bypassed" } else { "\u{25cf} Enabled" });
            }
            self.flags.requested.swap(false, Ordering::Relaxed)
        }

        pub fn toggle_pin(&self) -> Result<bool> {
            toggle_pin(self.hwnd)
        }

        pub fn parent(&self) -> Parent {
            Parent::Win32(self.hwnd)
        }

        /// Fit the window around an editor of this size.
        pub fn resize(&self, w: u32, h: u32) {
            unsafe {
                let mut r = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
                windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi(&mut r, STYLE, (!GetMenu(self.hwnd).is_null()).into(), 0, windows_sys::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd));
                SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }

        pub fn show(&self) {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOW);
                SetForegroundWindow(self.hwnd);
            }
        }

        /// Show the window where it can draw but can't be seen or clicked: almost transparent,
        /// never focused and kept off the taskbar.
        pub fn show_hidden(&self) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT};
            unsafe {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex as _);
                SetLayeredWindowAttributes(self.hwnd, 0, 1, LWA_ALPHA);
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }

        /// What the editor shows now, GPU drawn parts included.
        pub fn capture(&self) -> Option<super::Picture> {
            use windows_sys::Win32::Graphics::Gdi::*;
            use windows_sys::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
            const PW_CLIENTONLY: PRINT_WINDOW_FLAGS = 1;
            const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = 2;
            unsafe {
                let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetClientRect(self.hwnd, &mut r);
                let (w, h) = ((r.right - r.left).max(0), (r.bottom - r.top).max(0));
                if w < 8 || h < 8 {
                    return None;
                }
                let screen = GetDC(self.hwnd);
                let dc = CreateCompatibleDC(screen);
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = w;
                info.bmiHeader.biHeight = -h;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut bits = std::ptr::null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                let mut out = None;
                if !bitmap.is_null() && !bits.is_null() {
                    let old = SelectObject(dc, bitmap);
                    if PrintWindow(self.hwnd, dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0 {
                        let bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
                        let rgba = bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
                        out = Some(super::Picture { width: w as u32, height: h as u32, rgba });
                    }
                    SelectObject(dc, old);
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                ReleaseDC(self.hwnd, screen);
                out.filter(|p: &super::Picture| p.rgba.as_chunks::<4>().0.iter().any(|c| c[..3] != p.rgba[..3]))
            }
        }

        pub fn focus(&self) {
            self.show();
        }

        pub fn closed(&self) -> bool {
            self.flags.closed.load(Ordering::Relaxed)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            OPEN.lock().unwrap_or_else(|e| e.into_inner()).retain(|&h| h != self.hwnd as isize);
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod x11_tests {
    use super::*;

    #[test]
    fn an_x11_window_notices_when_it_is_asked_to_close() {
        let Ok(w) = Window::new("test") else {
            assert!(std::env::var_os("DAW_X11_TEST_STRICT").is_none(), "no X display");
            return;
        };
        w.resize(320, 200);
        w.show();
        pump();
        assert!(!w.closed());
        assert!(matches!(w.parent(), Parent::X11(id) if id != 0));
        w.ask_to_close();
        pump();
        assert!(w.closed());
        w.show();
        assert!(!w.closed(), "showing it again opens it");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    #[test]
    fn plugin_windows_are_owned_by_the_app_window() {
        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let app = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, -32000, -32000, 800, 600, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            assert!(!app.is_null());
            ShowWindow(app, SW_SHOWNOACTIVATE);
            let plugin = super::Window::new("test").unwrap();
            let super::Parent::Win32(hwnd) = plugin.parent() else { unreachable!() };
            assert_eq!(GetWindow(hwnd.cast(), GW_OWNER), app);
            plugin.controls();
            plugin.resize(320, 200);
            let mut rc = std::mem::zeroed();
            GetClientRect(hwnd.cast(), &mut rc);
            assert_eq!((rc.right, rc.bottom), (320, 200));
            let menu = GetMenu(hwnd.cast());
            assert_eq!(GetMenuItemCount(menu), 2);
            SendMessageW(hwnd.cast(), WM_COMMAND, GetMenuItemID(menu, 0) as usize, 0);
            assert!(plugin.sync_bypass(false));
            assert!(!plugin.sync_bypass(true));
            SendMessageW(hwnd.cast(), WM_COMMAND, GetMenuItemID(menu, 1) as usize, 0);
            assert_ne!(GetWindowLongPtrW(hwnd.cast(), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
            assert!(!plugin.toggle_pin().unwrap());
            assert!(plugin.toggle_pin().unwrap());
            assert_ne!(GetWindowLongPtrW(hwnd.cast(), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
            SendMessageW(hwnd.cast(), WM_SYSCOMMAND, 0x1f00, 0);
            assert_eq!(GetWindowLongPtrW(hwnd.cast(), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
            drop(plugin);
            DestroyWindow(app);
        }
    }

    #[test]
    fn an_embedded_editor_sits_in_the_app_window_clipped_to_where_it_shows() {
        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let app = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, -32000, -32000, 800, 600, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            ShowWindow(app, SW_SHOWNOACTIVATE);
            let inspector = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, -32000, -32000, 400, 300, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let floating = super::Embed::in_window(inspector as isize).unwrap();
            assert_eq!(GetParent(floating.handles().0), inspector);
            assert!(GetMenu(inspector).is_null());
            drop(floating);
            DestroyWindow(inspector);
            let embed = super::Embed::new().unwrap();
            let (clip, inner) = embed.handles();
            assert_eq!(GetParent(clip), app);
            embed.resize(400, 300);
            embed.place(Some(super::Place { x: 10, y: 20, clip: [10, 50, 200, 100] }));
            assert_ne!(IsWindowVisible(clip), 0);
            let rect = |h| {
                let mut r: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                GetWindowRect(h, &mut r);
                windows_sys::Win32::Graphics::Gdi::MapWindowPoints(std::ptr::null_mut(), app, (&mut r as *mut windows_sys::Win32::Foundation::RECT).cast(), 2);
                [r.left, r.top, r.right - r.left, r.bottom - r.top]
            };
            assert_eq!(rect(clip), [10, 50, 200, 100], "the clip covers where it shows");
            assert_eq!(rect(inner), [10, 20, 400, 300], "the editor keeps its own place and size");
            embed.place(None);
            assert_eq!(IsWindowVisible(clip), 0);
            drop(embed);
            DestroyWindow(app);
        }
    }
}
