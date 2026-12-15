//! A native editor owns keyboard focus, so its messages never reach Rune.
//! Inspect only this UI thread, and only route plain Space and Enter in our editor windows.
use super::win32::{CLASS, EMBED_CLASS};
use std::cell::Cell;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_SPACE, VK_RETURN, VK_LWIN, VK_RWIN};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static HOOK: Hook = Hook(unsafe {
        SetWindowsHookExW(WH_GETMESSAGE, Some(on_message), null_mut(), GetCurrentThreadId())
    });
    static TRANSPORT: Cell<Option<EditorKey>> = const { Cell::new(None) };
}

struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { UnhookWindowsHookEx(self.0); }
        }
    }
}

pub(crate) fn install() {
    HOOK.with(|_| {});
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EditorKey {
    Space = 1,
    Enter = 2,
}

pub(crate) fn request(key: EditorKey) {
    TRANSPORT.set(Some(key));
}

/// Called by the UI and by a plugin worker sending its idle response.
pub fn take_editor_key() -> Option<EditorKey> {
    TRANSPORT.take()
}

pub fn take_editor_space() -> bool {
    TRANSPORT.get() == Some(EditorKey::Space) && take_editor_key().is_some()
}

fn editor_target(mut hwnd: HWND) -> bool {
    unsafe {
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0 &&
            (!info.hwndCaret.is_null() || info.flags & GUI_INMENUMODE != 0) {
            return false;
        }
        while !hwnd.is_null() {
            let mut buf = [0u16; 128];
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 { return false; }
            let class = String::from_utf16_lossy(&buf[..n as usize]);
            if class == CLASS || class == EMBED_CLASS {
                return true;
            }
            let class = class.to_ascii_lowercase();
            if class == "edit" || class.starts_with("richedit") || class.contains("textedit")
                || class.contains("textbox") || class.starts_with("combobox") || class.starts_with("windowsforms10.edit")
            {
                return false;
            }
            // Stay within the child hierarchy. Never follow the owner of a modal dialog.
            hwnd = GetAncestor(hwnd, GA_PARENT);
        }
    }
    false
}

unsafe extern "system" fn on_message(code: i32, removed: WPARAM, ptr: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && removed == PM_REMOVE as usize && ptr != 0 {
            let msg = &mut *(ptr as *mut MSG);
            if msg.message == WM_KEYDOWN && (msg.wParam == VK_SPACE as usize || msg.wParam == VK_RETURN as usize)
                && [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().all(|vk| GetKeyState(vk as i32) >= 0)
                && editor_target(msg.hwnd)
            {
                if msg.lParam & (1 << 30) == 0 {
                    request(if msg.wParam == VK_SPACE as usize { EditorKey::Space } else { EditorKey::Enter });
                }
                msg.message = WM_NULL;
            }
        }
        CallNextHookEx(null_mut(), code, removed, ptr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_first_space_or_enter_in_an_editor_routes_to_transport() {
        let editor = crate::editor::Window::new("Playback key test").unwrap();
        let crate::editor::Parent::Win32(root) = editor.parent() else { unreachable!() };
        unsafe {
            let child = |class: &str| {
                let name: Vec<_> = class.encode_utf16().chain([0]).collect();
                let hwnd = CreateWindowExW(0, name.as_ptr(), null_mut(), WS_CHILD, 0, 0, 200, 30, root.cast(), null_mut(), null_mut(), null_mut());
                assert!(!hwnd.is_null());
                hwnd
            };
            let press = |hwnd: HWND, key: u16, repeat: bool| {
                assert_ne!(PostMessageW(hwnd, WM_KEYDOWN, key as usize, (repeat as isize) << 30), 0);
                let mut msg = MSG::default();
                assert_ne!(PeekMessageW(&mut msg, hwnd, WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE), 0);
                msg.message
            };
            let target = child("STATIC");
            for (key, action) in [(VK_SPACE, EditorKey::Space), (VK_RETURN, EditorKey::Enter)] {
                assert_eq!(press(target, key, false), WM_NULL);
                assert_eq!(take_editor_key(), Some(action));
                assert_eq!(press(target, key, true), WM_NULL);
                assert_eq!(press(child("EDIT"), key, false), WM_KEYDOWN);
                assert_eq!(press(child("COMBOBOX"), key, false), WM_KEYDOWN);
                assert_eq!(take_editor_key(), None);
            }
        }
    }
}
