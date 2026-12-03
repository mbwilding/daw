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

/// A format's editor calls.
pub(crate) trait Editable {
    /// Attach the editor to `parent` and return the size it wants.
    fn attach(&mut self, parent: Parent) -> Result<(u32, u32)>;
    fn detach(&mut self);
    /// A new size the plugin asked for since the last call.
    fn requested_size(&mut self) -> Option<(u32, u32)> {
        None
    }
}

#[cfg(windows)]
pub(crate) use win32::Window;
#[cfg(windows)]
pub use win32::set_dark;

/// Give plugin windows dark or light title bars to match the app.
#[cfg(not(windows))]
pub fn set_dark(_dark: bool) {}

#[cfg(not(windows))]
pub(crate) struct Window;

#[cfg(not(windows))]
impl Window {
    pub fn new(_title: &str) -> Result<Window> {
        crate::err("plugin windows aren't supported on this platform yet")
    }
    pub fn parent(&self) -> Parent {
        Parent::X11(0)
    }
    pub fn resize(&self, _w: u32, _h: u32) {}
    pub fn show(&self) {}
    pub fn focus(&self) {}
    pub fn closed(&self) -> bool {
        true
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

    const CLASS: &str = "daw-plugin-editor";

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

    pub struct Window {
        hwnd: HWND,
        closed: Arc<AtomicBool>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if msg == WM_CLOSE {
                let flag = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AtomicBool;
                if !flag.is_null() {
                    (*flag).store(true, Ordering::Relaxed);
                }
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
    }

    impl Window {
        pub fn new(title: &str) -> Result<Window> {
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let class = wide(CLASS);
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: std::ptr::null_mut(),
                    hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class.as_ptr(),
                };
                RegisterClassW(&wc);
                let title = wide(title);
                let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), STYLE, CW_USEDEFAULT, CW_USEDEFAULT, 400, 300, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
                if hwnd.is_null() {
                    return crate::err("couldn't create a window for the plugin");
                }
                let closed = Arc::new(AtomicBool::new(false));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(&closed) as isize);
                paint_title(hwnd, DARK.load(Ordering::Relaxed));
                OPEN.lock().unwrap_or_else(|e| e.into_inner()).push(hwnd as isize);
                Ok(Window { hwnd, closed })
            }
        }

        pub fn parent(&self) -> Parent {
            Parent::Win32(self.hwnd)
        }

        /// Fit the window around an editor of this size.
        pub fn resize(&self, w: u32, h: u32) {
            unsafe {
                let mut r = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
                AdjustWindowRectEx(&mut r, STYLE, 0, 0);
                SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }

        pub fn show(&self) {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOW);
                SetForegroundWindow(self.hwnd);
            }
        }

        pub fn focus(&self) {
            self.show();
        }

        pub fn closed(&self) -> bool {
            self.closed.load(Ordering::Relaxed)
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
