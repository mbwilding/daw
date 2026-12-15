//! Hosts external plugins. Each format supplies a driver for its raw calls. Everything around
//! them is shared here: saved settings, parameters across threads, the audio layout, scanning
//! and editor windows.

mod audio;
mod catalog;
mod editor;
mod library;
mod plugin;
pub mod protection;
mod queue;
mod run_loop;
pub mod sandbox;
pub mod worker;
mod threads;
pub mod zilla;

#[cfg(feature = "clap")]
mod clap;
#[cfg(feature = "js")]
mod js;
#[cfg(feature = "vst2")]
mod vst2;
#[cfg(feature = "vst3")]
mod vst3;
#[cfg(all(feature = "au", target_os = "macos"))]
mod au;

pub use audio::{AudioValue, Event, Key, MAX_POINTS, MAX_WIDTH, ParamPoint, Processor, SYSEX, Transport, TransportLoop, sysex_at};
pub use catalog::{Catalog, Failed, Seen, candidates, describe, scan, search_paths, update, update_in, update_with_progress};
pub use daw_core::PluginFormat as Format;
pub use editor::{Picture, Place, set_dark};
#[cfg(windows)]
pub use editor::space::{EditorKey, take_editor_key, take_editor_space};
pub use plugin::{PICTURE_AFTER, Plugin, ProjectLoad, load, load_local, load_sandboxed};
#[cfg(feature = "vst3")]
#[doc(hidden)]
pub use vst3::host_context as vst3_host_context;
#[cfg(all(windows, feature = "vst3"))]
pub use vst3::shutdown_vst3;
#[cfg(feature = "js")]
pub use js::{roots as js_roots, set_folder as set_js_folder};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A plugin found on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub format: Format,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub instrument: bool,
}

impl PluginInfo {
    /// How the project refers to this plugin.
    pub fn reference(&self) -> daw_core::PluginRef {
        daw_core::PluginRef { instrument: self.instrument, ..daw_core::PluginRef::new(self.id.clone(), self.vendor.clone(), Some(self.path.clone())) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// How many steps it has, or zero when it is continuous.
    pub steps: u32,
    pub hidden: bool,
}

impl ParamInfo {
    /// Bind an imported lane once, including every repeat's underlying pattern.
    pub fn resolve_lane(&self, lane: &mut daw_core::Lane) {
        let daw_core::Target::Param { param, .. } = &mut lane.target else { return };
        if !lane.normalized { return }
        *param = self.id;
        for point in lane.curve.points.iter_mut().chain(lane.items.iter_mut().flat_map(|i| &mut i.pattern.points)) {
            point.value = self.denormalize(point.value);
        }
        lane.normalized = false;
    }

    pub fn normalize(&self, v: f64) -> f64 {
        if self.max > self.min { ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0) } else { 0.0 }
    }

    pub fn denormalize(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let t = if self.steps > 0 { (t * self.steps as f64).round() / self.steps as f64 } else { t };
        self.min + (self.max - self.min) * t
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

/// Whether this build can host a format on this platform.
pub fn supports(format: Format) -> bool {
    match format {
        Format::Builtin => true,
        Format::Clap => cfg!(feature = "clap"),
        Format::Vst3 => cfg!(feature = "vst3"),
        Format::Vst2 => cfg!(feature = "vst2"),
        Format::Au => cfg!(all(feature = "au", target_os = "macos")),
        Format::Js => cfg!(feature = "js"),
    }
}

/// The formats this build hosts, besides the built-ins.
pub fn formats() -> Vec<Format> {
    [Format::Clap, Format::Vst3, Format::Vst2, Format::Au, Format::Js].into_iter().filter(|&f| supports(f)).collect()
}

/// What a plugin did on its own since the last idle.
#[derive(Default)]
pub(crate) struct Idle {
    /// Parameter changes it made on the main thread: the id, the value to show and the value
    /// to pass on to the audio half.
    pub edits: Vec<(u32, f64, f64)>,
    /// Its state changed in a way the parameters may not show.
    pub dirty: bool,
    /// Its parameter list changed.
    pub rescan: bool,
    pub latency_changed: bool,
    /// The names it gives its notes changed.
    pub names: bool,
}

/// A format's raw calls on the main thread. Only [`Plugin`] uses these.
pub(crate) trait Driver {
    fn params(&mut self) -> Vec<ParamInfo>;
    fn value(&mut self, id: u32) -> Option<f64>;
    fn values(&mut self, params: &[ParamInfo]) -> Vec<f64> {
        params.iter().map(|p| self.value(p.id).unwrap_or(p.default)).collect()
    }
    /// Set a parameter from the main thread, and return the value to send the audio half,
    /// which gets every change through the queue once it runs, or `None` when the driver
    /// has already passed it on.
    fn set_value(&mut self, id: u32, value: f64, active: bool) -> Option<f64>;
    /// Wait until every change set so far will reach the audio half's next block.
    fn settle(&mut self) {}
    /// How a parameter's value becomes what the audio half takes, for changes the audio
    /// thread works out itself.
    fn audio_value(&mut self, _id: u32) -> AudioValue {
        AudioValue::Plain
    }
    /// Show a value the audio half has been given at its own frame, as automation moves it,
    /// without passing it on again.
    fn show_value(&mut self, _id: u32, _value: f64) {}
    /// A value the audio half reported, as the main thread shows it.
    fn plain(&mut self, _id: u32, audio: f64) -> f64 {
        audio
    }
    fn text(&mut self, id: u32, value: f64) -> Option<String>;
    /// The names it gives its notes, as CLAP's note name extension, VST3's program pitch names
    /// and VST2's MIDI key names report them.
    fn note_names(&mut self) -> Vec<daw_core::note_names::NoteName> {
        Vec::new()
    }
    fn save(&mut self) -> Result<Vec<(String, Vec<u8>)>>;
    fn load(&mut self, parts: &[(String, Vec<u8>)]) -> Result<()>;
    /// Start processing with a main bus as near `channels` wide as the plugin takes.
    fn activate(&mut self, rate: f64, max_frames: u32, channels: usize, queue: queue::AudioEnd) -> Result<Box<dyn audio::Audio>>;
    /// Stop processing so it can start again differently, once its audio half has gone.
    fn deactivate(&mut self);
    /// Tell it the sound is rendered, not played, so it may take as long as it needs, as a
    /// sampler streaming from disk does to load every note. Set before it starts processing.
    fn set_offline(&mut self, _on: bool) {}
    fn latency(&mut self) -> u32 {
        0
    }
    /// Run work the plugin asked for on the main thread.
    fn idle(&mut self) -> Idle {
        Idle::default()
    }
    fn editor(&mut self) -> Option<&mut dyn editor::Editable> {
        None
    }
    /// The plugin's window when it lives in another process, which opens it itself.
    fn own_window(&mut self) -> Option<&mut dyn OwnWindow> {
        None
    }
    /// Whether that window is open, as last heard.
    fn window_open(&self) -> Option<bool> {
        None
    }
    /// The plugin's process stopped, so it no longer runs.
    fn crashed(&self) -> bool {
        false
    }
    /// The process the plugin runs in, when it has one of its own.
    fn process_id(&self) -> Option<u32> {
        None
    }
    /// What the plugin draws itself, in the app's own window.
    #[cfg(feature = "js")]
    fn gfx(&mut self) -> Option<&mut dyn Gfx> {
        None
    }
}

#[cfg(feature = "js")]
pub use daw_jsfx::gfx::{Input as GfxInput, MenuItem, cap as mouse_cap, key as key_code};

/// A plugin that draws into the app's window, as a JS effect's `@gfx` does.
#[cfg(feature = "js")]
pub trait Gfx {
    /// The size to draw it at: what it asks for, or 480 by 300 where it names none.
    fn size(&self) -> (u32, u32);
    /// How many frames a second it wants.
    fn hz(&self) -> u32;
    /// Draw a frame `w` by `h` with what the user did since the last, into `out` as opaque
    /// RGBA.
    fn frame(&mut self, w: u32, h: u32, input: &GfxInput, out: &mut Vec<u8>);
    /// The menu it asked for, waiting for an answer.
    fn menu(&self) -> Option<Vec<MenuItem>>;
    /// Answer the menu with an item's id, or 0 for none.
    fn choose(&mut self, id: usize);
    /// The pointer it asked for, 0 for the usual one.
    fn cursor(&self) -> i32;
    /// Whether it draws at the screen's own pixels (`gfx_ext_retina`) rather than at points.
    fn retina(&self) -> bool;
}

/// A plugin window that another process opens and closes.
pub(crate) trait OwnWindow {
    #[cfg(windows)]
    fn sync_bypass(&mut self, bypass: bool) -> bool;
    #[cfg(windows)]
    fn toggle_pin(&mut self) -> Result<bool>;
    fn open(&mut self, title: &str) -> Result<()>;
    fn close(&mut self);
}
