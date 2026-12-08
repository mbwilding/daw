//! An editor's window on Windows: a child of the window the host gives, with rune drawing into
//! it, input passed on from the window procedure, and frames at the display's refresh when
//! there's something to show (`pace`).

use super::pace::{self, Slot};
use super::{Params, View, spec};
use rune_plugin::embed::LayerHost;
use rune_plugin::{Cursor, Key, KeyEvent, Mods, PhysicalInput};
use rune_plugin::raw_window_handle::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
use std::cell::RefCell;
use std::num::NonZeroIsize;
use std::sync::Arc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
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
const WM_MOUSELEAVE: u32 = 0x02A3;
/// What the frames thread posts the window when it is time to draw.
const WM_FRAME: u32 = WM_APP + 0x0D;
/// Points a mouse wheel's notch moves, as rune's own windows have it.
const NOTCH: f32 = 40.0;

/// This library's module, which owns the window class.
fn module() -> HINSTANCE {
    let mut m: HMODULE = std::ptr::null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, proc as *const u16, &mut m) };
    m
}

/// Register the window class, and keep this library loaded from now on: rune leaves threads
/// running in it (the shared GPU device's among them) that can't be joined, and they'd crash once
/// the host unloaded it.
fn register(module: HINSTANCE) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut pinned: HMODULE = std::ptr::null_mut();
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN, proc as *const u16, &mut pinned);
        let class = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: module, hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), lpszClassName: CLASS.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&class);
    });
}

/// The display scale Windows has for `hwnd`, or for the system without one.
pub(crate) fn scale_of(hwnd: *mut std::ffi::c_void) -> f32 {
    let dpi = if hwnd.is_null() { unsafe { GetDpiForSystem() } } else { unsafe { GetDpiForWindow(hwnd as HWND) } };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

struct Inner {
    ui: LayerHost<View>,
    slot: Arc<Slot>,
    scale: f32,
    tracking: bool,
    mods: Mods,
    cursor: Cursor,
}

pub(crate) struct Window {
    hwnd: HWND,
    inner: *mut RefCell<Inner>,
    slot: Arc<Slot>,
}

/// The modifier keys held now.
fn held() -> Mods {
    let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk as i32) } < 0;
    let ctrl = down(VK_CONTROL);
    Mods { shift: down(VK_SHIFT), cmd: ctrl, alt: down(VK_MENU), ctrl, logo: down(VK_LWIN) || down(VK_RWIN) }
}

/// The key rune knows for virtual key `vk`, beyond those that type text.
fn key_of(vk: VIRTUAL_KEY, mods: Mods) -> Option<Key> {
    Some(match vk {
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_TAB => Key::Tab,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        0x41..=0x5A if mods.ctrl && !mods.alt => Key::Command((vk as u8 as char).to_ascii_lowercase()),
        _ => return None,
    })
}

fn system_cursor(c: Cursor) -> windows_sys::core::PCWSTR {
    match c {
        Cursor::Pointer => IDC_HAND,
        Cursor::Text => IDC_IBEAM,
        Cursor::Grab | Cursor::Grabbing | Cursor::Move | Cursor::AllScroll => IDC_SIZEALL,
        Cursor::NotAllowed => IDC_NO,
        Cursor::ResizeColumn | Cursor::ResizeEw | Cursor::ResizeE | Cursor::ResizeW => IDC_SIZEWE,
        Cursor::ResizeRow | Cursor::ResizeNs | Cursor::ResizeN | Cursor::ResizeS => IDC_SIZENS,
        Cursor::ResizeNwse => IDC_SIZENWSE,
        Cursor::ResizeNesw => IDC_SIZENESW,
        Cursor::Crosshair | Cursor::Cell => IDC_CROSS,
        Cursor::Help => IDC_HELP,
        Cursor::Progress => IDC_APPSTARTING,
        Cursor::Wait => IDC_WAIT,
        _ => IDC_ARROW,
    }
}

fn point(l: LPARAM) -> (f32, f32) {
    ((l & 0xFFFF) as u16 as i16 as f32, ((l >> 16) & 0xFFFF) as u16 as i16 as f32)
}

impl Window {
    /// Open inside `parent`, `pixels` big at `scale`.
    ///
    /// # Safety
    /// `parent` must be a live window on this thread, outliving the one returned.
    pub(crate) unsafe fn open(parent: *mut std::ffi::c_void, params: std::rc::Rc<dyn Params>, pixels: (u32, u32), scale: f32) -> Result<Window, String> {
        let module = module();
        register(module);
        let hwnd = unsafe { CreateWindowExW(0, CLASS.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, 0, 0, pixels.0 as i32, pixels.1 as i32, parent as HWND, std::ptr::null_mut(), module, std::ptr::null()) };
        let Some(id) = NonZeroIsize::new(hwnd as isize) else { return Err(format!("CreateWindowExW: error {}", unsafe { GetLastError() })) };
        let mut handle = Win32WindowHandle::new(id);
        handle.hinstance = NonZeroIsize::new(module as isize);
        let points = (pixels.0 as f32 / scale, pixels.1 as f32 / scale);
        let to = hwnd as usize;
        let slot = Slot::new(Box::new(move || unsafe { PostMessageW(to as HWND, WM_FRAME, 0, 0) } != 0), params.changes());
        let view = View::new(params);
        let wake = slot.clone();
        // SAFETY: the window lives until `Drop`, which drops the host first, on this thread.
        let made = unsafe { LayerHost::from_window_handle(RawDisplayHandle::Windows(WindowsDisplayHandle::new()), RawWindowHandle::Win32(handle), &spec(), view, points, scale, true, Arc::new(move || wake.want())) };
        let mut ui = match made {
            Ok(ui) => ui,
            Err(e) => {
                unsafe { DestroyWindow(hwnd) };
                return Err(e);
            }
        };
        super::menus_inside(ui.runtime_mut());
        let inner = Box::into_raw(Box::new(RefCell::new(Inner { ui, slot: slot.clone(), scale, tracking: false, mods: Mods::default(), cursor: Cursor::Default })));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner as isize) };
        pace::add(slot.clone());
        Ok(Window { hwnd, inner, slot })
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
        inner.slot.want();
    }

    pub(crate) fn show(&self, on: bool) {
        unsafe { ShowWindow(self.hwnd, if on { SW_SHOW } else { SW_HIDE }) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        pace::remove(&self.slot);
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(self.inner));
            DestroyWindow(self.hwnd);
        }
    }
}

impl Inner {
    fn draw(&mut self) {
        let cursor = super::draw(&mut self.ui, &self.slot);
        if cursor != self.cursor {
            self.cursor = cursor;
            if self.tracking {
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), system_cursor(cursor))) };
            }
        }
    }

    /// Tell rune when the modifier keys held change.
    fn follow_mods(&mut self) -> Mods {
        let now = held();
        if now != self.mods {
            self.mods = now;
            self.ui.runtime_mut().physical_input(PhysicalInput::Modifiers(now));
        }
        now
    }

    fn handle(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let s = self.scale;
        let at = |l: LPARAM| {
            let (x, y) = point(l);
            (x / s, y / s)
        };
        if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_CHAR) {
            self.follow_mods();
        }
        match msg {
            WM_GETDLGCODE => return Some(DLGC_WANTALLKEYS as LRESULT),
            WM_SETCURSOR if (l & 0xFFFF) as u32 == HTCLIENT => {
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), system_cursor(self.cursor))) };
                return Some(1);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let Some(key) = key_of(w as VIRTUAL_KEY, self.mods) else { return (w as VIRTUAL_KEY == VK_MENU).then_some(0) };
                self.ui.runtime_mut().key(KeyEvent { key, mods: self.mods });
            }
            WM_KEYUP | WM_SYSKEYUP if w as VIRTUAL_KEY == VK_MENU => {}
            WM_CHAR => {
                let c = char::from_u32(w as u32).filter(|c| !c.is_control())?;
                if self.mods.ctrl && !self.mods.alt {
                    return Some(0);
                }
                self.ui.runtime_mut().key(KeyEvent { key: Key::Text(c.to_string()), mods: self.mods });
            }
            WM_FRAME => {
                self.draw();
                return Some(0);
            }
            WM_PAINT => {
                unsafe { ValidateRect(hwnd, std::ptr::null()) };
                self.draw();
                return Some(0);
            }
            WM_ERASEBKGND => return Some(1),
            WM_SIZE => {
                let (pw, ph) = point(l);
                self.ui.resize((pw / s, ph / s), s);
                self.draw();
                return Some(0);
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
        self.slot.want();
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

/// The display's refresh, from DWM's timing, or a 60 Hz frame when it won't say.
pub(crate) struct Clock;

impl pace::Vblank for Clock {
    fn new() -> Clock {
        Clock
    }

    fn wait(&mut self) {
        use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
        use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
        let wait = unsafe {
            let mut t: DWM_TIMING_INFO = std::mem::zeroed();
            t.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
            let (mut qpc, mut freq) = (0i64, 0i64);
            if DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut t) < 0 || t.qpcRefreshPeriod == 0 || QueryPerformanceCounter(&mut qpc) == 0 || QueryPerformanceFrequency(&mut freq) == 0 || freq <= 0 {
                pace::FRAME
            } else {
                let (period, last) = (t.qpcRefreshPeriod as i64, t.qpcVBlank as i64);
                let next = last + ((qpc - last).div_euclid(period) + 1) * period;
                let wait = std::time::Duration::from_nanos(((next - qpc).max(0) as i128 * 1_000_000_000 / freq as i128) as u64);
                if wait > pace::FRAME * 4 { pace::FRAME } else { wait }
            }
        };
        std::thread::sleep(wait);
    }
}
