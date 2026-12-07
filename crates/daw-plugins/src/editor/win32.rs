//! An editor's window on Windows: a child of the window the host gives, with rune drawing into
//! it, input passed on from the window procedure and a timer asking for frames.

use super::{Source, View, spec};
use rune_plugin::embed::LayerHost;
use rune_plugin::raw_window_handle::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
use std::cell::RefCell;
use std::num::NonZeroIsize;
use std::sync::Arc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: [u16; 11] = {
    let name = b"daw-editor\0";
    let mut wide = [0; 11];
    let mut i = 0;
    while i < wide.len() {
        wide[i] = name[i] as u16;
        i += 1;
    }
    wide
};
const TIMER: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Points a mouse wheel's notch moves, as rune's own windows have it.
const NOTCH: f32 = 40.0;

/// This library's module, which owns the window class.
fn module() -> HINSTANCE {
    let mut m: HMODULE = std::ptr::null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, proc as *const u16, &mut m) };
    m
}

/// Register the window class once per load. Windows keeps a class a DLL registered after the DLL
/// unloads, its procedure gone with it, so one left by an earlier load is replaced.
fn register(module: HINSTANCE) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let class = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: module, hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), lpszClassName: CLASS.as_ptr(), ..std::mem::zeroed() };
        if RegisterClassW(&class) == 0 && GetLastError() == ERROR_CLASS_ALREADY_EXISTS {
            UnregisterClassW(CLASS.as_ptr(), module);
            RegisterClassW(&class);
        }
    });
}

/// The display scale Windows has for `hwnd`, or for the system without one.
pub(crate) fn scale_of(hwnd: *mut std::ffi::c_void) -> f32 {
    let dpi = if hwnd.is_null() { unsafe { GetDpiForSystem() } } else { unsafe { GetDpiForWindow(hwnd as HWND) } };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

struct Inner {
    ui: LayerHost<View>,
    source: Source,
    scale: f32,
    tracking: bool,
}

pub(crate) struct Window {
    hwnd: HWND,
    inner: *mut RefCell<Inner>,
}

fn point(l: LPARAM) -> (f32, f32) {
    ((l & 0xFFFF) as u16 as i16 as f32, ((l >> 16) & 0xFFFF) as u16 as i16 as f32)
}

impl Window {
    /// Open inside `parent`, `pixels` big at `scale`.
    ///
    /// # Safety
    /// `parent` must be a live window on this thread, outliving the one returned.
    pub(crate) unsafe fn open(parent: *mut std::ffi::c_void, source: Source, pixels: (u32, u32), scale: f32) -> Result<Window, String> {
        let module = module();
        register(module);
        let hwnd = unsafe { CreateWindowExW(0, CLASS.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, 0, 0, pixels.0 as i32, pixels.1 as i32, parent as HWND, std::ptr::null_mut(), module, std::ptr::null()) };
        let Some(id) = NonZeroIsize::new(hwnd as isize) else { return Err(format!("CreateWindowExW: error {}", unsafe { GetLastError() })) };
        let mut handle = Win32WindowHandle::new(id);
        handle.hinstance = NonZeroIsize::new(module as isize);
        let points = (pixels.0 as f32 / scale, pixels.1 as f32 / scale);
        let view = View::new(&source);
        // SAFETY: the window lives until `Drop`, which drops the host first, on this thread.
        let made = unsafe { LayerHost::from_window_handle(RawDisplayHandle::Windows(WindowsDisplayHandle::new()), RawWindowHandle::Win32(handle), &spec(), view, points, scale, true, Arc::new(|| {})) };
        let ui = match made {
            Ok(ui) => ui,
            Err(e) => {
                unsafe { DestroyWindow(hwnd) };
                return Err(e);
            }
        };
        let inner = Box::into_raw(Box::new(RefCell::new(Inner { ui, source, scale, tracking: false })));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner as isize);
            SetTimer(hwnd, TIMER, 16, None);
        }
        Ok(Window { hwnd, inner })
    }

    pub(crate) fn set_pixels(&self, (w, h): (u32, u32)) {
        unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, w as i32, h as i32, SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE) };
    }

    pub(crate) fn set_scale(&self, scale: f32) {
        let Ok(mut inner) = (unsafe { &*self.inner }).try_borrow_mut() else { return };
        inner.scale = scale;
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        inner.ui.resize((r.right as f32 / scale, r.bottom as f32 / scale), scale);
    }

    pub(crate) fn show(&self, on: bool) {
        unsafe { ShowWindow(self.hwnd, if on { SW_SHOW } else { SW_HIDE }) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.hwnd, TIMER);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(self.inner));
            DestroyWindow(self.hwnd);
        }
    }
}

impl Inner {
    fn handle(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let s = self.scale;
        let at = |l: LPARAM| {
            let (x, y) = point(l);
            (x / s, y / s)
        };
        match msg {
            WM_TIMER if w == TIMER => {
                let source = &self.source;
                self.ui.runtime_mut().update_if(|v, _| source.fill(&mut v.values));
                self.ui.frame();
            }
            WM_PAINT => {
                unsafe { ValidateRect(hwnd, std::ptr::null()) };
                self.ui.frame();
            }
            WM_ERASEBKGND => return Some(1),
            WM_SIZE => {
                let (pw, ph) = point(l);
                self.ui.resize((pw / s, ph / s), s);
            }
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    self.tracking = unsafe { TrackMouseEvent(&mut t) } != 0;
                }
                let (x, y) = at(l);
                self.ui.runtime_mut().pointer_move(x, y);
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.ui.runtime_mut().pointer_leave();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = at(l);
                self.ui.runtime_mut().pointer_down(x, y);
                unsafe {
                    SetFocus(hwnd);
                    SetCapture(hwnd);
                }
            }
            WM_LBUTTONUP => {
                let (x, y) = at(l);
                self.ui.runtime_mut().pointer_up(x, y);
                unsafe { ReleaseCapture() };
            }
            WM_RBUTTONDOWN => {
                let (x, y) = at(l);
                self.ui.runtime_mut().secondary_down(x, y);
            }
            WM_RBUTTONUP => {
                let (x, y) = at(l);
                self.ui.runtime_mut().secondary_up(x, y);
            }
            WM_MOUSEWHEEL => {
                let (sx, sy) = point(l);
                let mut p = POINT { x: sx as i32, y: sy as i32 };
                unsafe { ScreenToClient(hwnd, &mut p) };
                let notches = ((w >> 16) & 0xFFFF) as u16 as i16 as f32 / WHEEL_DELTA as f32;
                self.ui.runtime_mut().wheel(p.x as f32 / s, p.y as f32 / s, notches * NOTCH);
            }
            _ => return None,
        }
        Some(0)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let cell = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<Inner>;
    // Calls back into the window from inside a handler (focus, capture) fall through.
    if let Some(cell) = unsafe { cell.as_ref() }
        && let Ok(mut inner) = cell.try_borrow_mut()
        && let Some(r) = inner.handle(hwnd, msg, w, l)
    {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
