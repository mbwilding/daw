//! Which thread is which, for plugins that ask.

use std::cell::Cell;
use std::sync::OnceLock;
use std::thread::ThreadId;

static MAIN: OnceLock<ThreadId> = OnceLock::new();

thread_local! {
    static AUDIO: Cell<bool> = const { Cell::new(false) };
}

/// Called wherever plugins are loaded, which is always the main thread.
pub fn mark_main() {
    let _ = MAIN.set(std::thread::current().id());
}

pub fn is_main() -> bool {
    MAIN.get().is_none_or(|&id| id == std::thread::current().id())
}

pub fn mark_audio() {
    AUDIO.with(|a| a.set(true));
}

pub fn is_audio() -> bool {
    AUDIO.with(|a| a.get())
}
