//! The project model, edits with undo, and the project file. No audio or UI dependencies.

pub mod automation;
pub mod blob;
pub mod curve;
pub mod edit;
pub mod example;
pub mod expression;
pub mod file;
pub mod freeze;
pub mod fx;
pub mod gather;
pub mod instrument;
pub mod layout;
pub mod mix;
pub mod modulation;
pub mod plugin;
pub mod project;
pub mod scale;
pub mod settings;
pub mod stretch;
pub mod sync;
pub mod sfz;
pub mod synthesiser;
pub mod render;
pub mod tempo;
pub mod yaml;

pub use edit::{Edit, EditError, History, Scope};
pub use expression::{Expr, ExprPoint, NoteExpression};

/// The app's version: the one CI releases it as, or the workspace's for a local build.
pub const VERSION: &str = match option_env!("DAW_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
pub use fx::Builtin;
pub use plugin::{Blob, PluginRef};
pub use instrument::{Envelope, Instrument, Sampler, Wave, Zone, note_name, parse_note};
pub use synthesiser::Synthesiser;
pub use project::{Cc, ChannelMode, FadeShape, FxSlot, Input, Item, ItemId, Marker, MidiOut, Note, Output, PluginOut, Source, Take, Master, PluginFormat, Project, Rgb, Track, TrackId, TrackSend, PALETTE};
pub use settings::{RecordSettings, AudioSettings, Ports, Settings, Theme};
pub use automation::{AutoItem, Lane, Mode, Target};
pub use curve::{Curve, Point, Shape};
pub use stretch::{RateEdit, StretchMarker, Warp};
pub use tempo::{Signature, Tempo, clock};
