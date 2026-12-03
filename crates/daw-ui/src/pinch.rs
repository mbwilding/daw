//! Windows sends a precision touchpad pinch as a wheel message flagged with Ctrl while Ctrl
//! isn't down. The window reads Ctrl from the keyboard, so the pinch would scroll. While such a
//! message is handled Ctrl reads as down, so it zooms like a pinch elsewhere, then a still
//! wheel message lets the window see Ctrl is up again.

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, GetKeyboardState, SetKeyboardState, VK_CONTROL};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetParent, IsWindowVisible, WM_MOUSEWHEEL, WM_NCDESTROY};

    const SUBCLASS: usize = 0x6461_7770;
    const MK_CONTROL: u32 = 0x0008;
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    /// Hook the app's windows on this thread. Returns whether one was found.
    pub fn install() -> bool {
        if INSTALLED.load(Ordering::Relaxed) {
            return true;
        }
        unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
            unsafe {
                if IsWindowVisible(hwnd) != 0 && GetParent(hwnd).is_null() {
                    SetWindowSubclass(hwnd, Some(subclass), SUBCLASS, 0);
                    INSTALLED.store(true, Ordering::Relaxed);
                }
            }
            1
        }
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), 0) };
        INSTALLED.load(Ordering::Relaxed)
    }

    pub(super) fn is_pinch(wparam: WPARAM, ctrl_down: bool) -> bool {
        (wparam & 0xFFFF) as u32 & MK_CONTROL != 0 && !ctrl_down
    }

    unsafe extern "system" fn subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
        unsafe {
            if message == WM_MOUSEWHEEL && is_pinch(wparam, GetKeyState(VK_CONTROL as i32) < 0) {
                let mut keys = [0u8; 256];
                if GetKeyboardState(keys.as_mut_ptr()) != 0 {
                    let was = keys[VK_CONTROL as usize];
                    keys[VK_CONTROL as usize] = was | 0x80;
                    SetKeyboardState(keys.as_ptr());
                    let result = DefSubclassProc(hwnd, message, wparam, lparam);
                    keys[VK_CONTROL as usize] = was;
                    SetKeyboardState(keys.as_ptr());
                    DefSubclassProc(hwnd, message, wparam & 0xFFFF & !(MK_CONTROL as usize), lparam);
                    return result;
                }
            }
            if message == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(subclass), SUBCLASS);
            }
            DefSubclassProc(hwnd, message, wparam, lparam)
        }
    }
}

#[cfg(windows)]
pub use imp::install;

#[cfg(not(windows))]
pub fn install() -> bool {
    true
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn only_a_ctrl_flag_without_ctrl_down_is_a_pinch() {
        let ctrl = 0x0008usize | (120usize << 16);
        assert!(super::imp::is_pinch(ctrl, false));
        assert!(!super::imp::is_pinch(ctrl, true), "a real Ctrl + wheel is left alone");
        assert!(!super::imp::is_pinch(120usize << 16, false));
    }
}
