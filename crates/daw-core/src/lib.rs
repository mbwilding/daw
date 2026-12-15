//! The project model, edits with undo, and the project file. No audio or UI dependencies.

/// Writes a parameter accessor once and makes it twice: `field` to write and `field_ref` to
/// read, so reading never copies. Call it with `$` first; in the body `r!(place)` borrows a
/// place, `at!(slice, k)` gets an element and `sub!(value, k)` asks a part for its own.
macro_rules! fields {
    ($d:tt $(#[$a:meta])* $vis:vis fn ($s:ident, $i:ident) $body:block) => {
        $(#[$a])*
        $vis fn field(&mut self, $i: usize) -> Option<&mut f32> {
            let $s = self;
            #[allow(unused_macros)]
            macro_rules! r { ($d p:expr) => { &mut $d p } }
            #[allow(unused_macros)]
            macro_rules! at { ($d v:expr, $d k:expr) => { $d v.get_mut($d k) } }
            #[allow(unused_macros)]
            macro_rules! sub { ($d v:expr, $d k:expr) => { $d v.field($d k) } }
            $body
        }

        $(#[$a])*
        $vis fn field_ref(&self, $i: usize) -> Option<&f32> {
            let $s = self;
            #[allow(unused_macros)]
            macro_rules! r { ($d p:expr) => { & $d p } }
            #[allow(unused_macros)]
            macro_rules! at { ($d v:expr, $d k:expr) => { $d v.get($d k) } }
            #[allow(unused_macros)]
            macro_rules! sub { ($d v:expr, $d k:expr) => { $d v.field_ref($d k) } }
            $body
        }
    };
}

pub mod automation;
pub mod blob;
pub mod builtin;
pub mod cc_lfo;
pub mod click;
pub mod color;
pub mod container;
pub mod control_surface;
pub mod fx_chain_file;
pub mod curve;
pub mod edit;
pub mod example;
pub mod expression;
pub mod file;
pub mod flow;
pub mod freeze;
pub mod fx;
pub mod gather;
pub mod glue;
pub mod group;
pub mod instrument;
pub mod lanes;
pub mod layout;
pub mod midi_map;
pub mod midi_text;
pub mod note_names;
pub mod mix;
pub mod modulation;
pub mod param_mod;
pub mod paths;
pub mod play;
pub mod plugin;
pub mod preset;
pub mod project;
pub mod razor;
pub mod rhythm;
pub mod ripple;
pub mod rpp;
pub mod scale;
pub mod scratch;
mod serde_util;
pub mod settings;
pub mod stretch;
pub mod correction;
pub mod strip;
pub mod sync;
pub mod sfz;
pub mod smf;
pub mod synthesizer;
pub mod render;
pub mod wildcard;
pub mod tempo;
pub mod timebase;
pub mod timecode;
pub mod video;
pub mod yaml;
pub mod chans;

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
pub use synthesizer::Synthesizer;
pub use project::{Cc, ChannelMode, MidiChannel, SourceTempo, Fade, FadeShape, FxSlot, Input, Item, RecordMode, midi_port_key, ItemId, Marker, MidiOut, Note, Output, PluginOut, Source, Take, TakeEnv, Master, MonitorFx, PluginFormat, Project, Rgb, Routing, Track, TrackId, TrackSend, PALETTE};
pub use project::{HwOut, Section, SendId, SendMode, SendSignal};
pub use chans::Chans;
pub use settings::{RecordSettings, AudioSettings, Ports, Settings, Theme};
pub use automation::{AutoItem, Lane, Mode, Owner, Target};
pub use curve::{Curve, Point, Shape};
pub use stretch::{RateEdit, StretchMarker, StretchMode, Warp};
pub use tempo::{Signature, Tempo, TempoMap, Timing, clock};
pub use timebase::{Anchor, Timebase};
pub use timecode::{FrameRate, Pulldown};
