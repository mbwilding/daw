//! REAPER's JS effects (JSFX), in pure Rust: the file format, the EEL2 language compiled once
//! into a tree of nodes, and a machine to run it that never allocates once made.

mod compile;
mod effect;
mod fft;
mod file;
pub mod gfx;
pub mod lang;
mod lex;
mod parse;
mod run;
mod source;
mod text;
mod view;

#[cfg(test)]
mod gfx_tests;
#[cfg(test)]
mod tests;

pub use effect::{CHANNELS, Instance, MEMORY, Program, SERIAL_ROOM, Transport, root_of};
pub use run::{MidiEvent, SYSEX, sysex_at};
pub use view::{Change, Snapshot, View, WINDOW as GFX_WINDOW};
pub use source::{Header, Options, Slider};

/// Why an effect didn't compile, and the line it was on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: u32,
    pub msg: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.line > 0 { write!(f, "line {}: {}", self.line, self.msg) } else { f.write_str(&self.msg) }
    }
}

impl std::error::Error for Error {}

/// The header of a JS effect file, without compiling its code: enough to list it. Text that
/// isn't an effect, with no `desc:` line, gives `None`.
pub fn header(text: &str) -> Option<Header> {
    let text = source::clean(text);
    let head = text.split("\n@").next().unwrap_or("");
    let h = source::split(head).header;
    (!h.desc.is_empty()).then_some(h)
}

/// REAPER's Effects folder, when it's installed: only tests look there, to check its effects
/// run here.
#[cfg(test)]
pub(crate) fn reaper_effects() -> Option<std::path::PathBuf> {
    let env = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let dir = if cfg!(windows) {
        env("APPDATA").map(|a| a.join("REAPER"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/REAPER"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|c| c.join("REAPER"))
    }?
    .join("Effects");
    dir.is_dir().then_some(dir)
}
