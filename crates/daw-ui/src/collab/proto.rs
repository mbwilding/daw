//! What people in a session say to each other.

use daw_core::{Edit, Project, TrackId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Changes whenever what's said changes; a host turns away anyone speaking another version.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub name: String,
    pub version: u32,
    /// The plugins this person has, by id, so the host knows what they can't play.
    pub plugins: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Person {
    /// 0 is the host.
    pub peer: u16,
    pub name: String,
    pub colour: daw_core::project::Rgb,
}

/// Where someone is and what they're doing, for drawing them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Presence {
    pub peer: u16,
    pub playhead: f64,
    pub playing: bool,
    pub recording: bool,
    pub track: Option<TrackId>,
}

/// A track's sound up to and including effect `upto`, rendered by the host for someone who
/// can't run one of those effects. It plays in place of the track's items and those effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proxy {
    pub path: PathBuf,
    pub start: f64,
    pub length: f64,
    pub upto: u32,
    /// The controls of the plugins it stands in for, by slot id, to turn without them.
    #[serde(default)]
    pub controls: Vec<(u32, Vec<Control>)>,
}

/// A plugin parameter, as someone without the plugin can still set it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Control {
    /// As the project saves it.
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// How many steps it has, or zero when it's continuous.
    pub steps: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Msg {
    Hello(Hello),
    /// The host lets someone in: who they are, where their ids start and the project.
    Welcome { peer: u16, next_id: u64, project: Box<Project>, people: Vec<Person> },
    Refused { why: String },
    /// Changes to the song and mix, in the order the host applied them. `whole` is false when
    /// the host couldn't apply some of what `by` sent.
    Edits { by: u16, edits: Vec<Edit>, whole: bool },
    People { people: Vec<Person> },
    Presence(Presence),
    /// Everyone plays from `at` seconds.
    PlayAll { at: f64 },
    /// A guest asks the host for files the project uses, by the host's paths.
    Need { paths: Vec<PathBuf> },
    /// Part of a file, in the bytes that come with it. `key` names the file across its parts.
    Part {
        key: String,
        name: String,
        done: bool,
        /// Write over the file from here rather than add to its end, as for a header finished last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<u64>,
    },
    /// The host keeps a guest's file, sent under `key`, at `path`.
    Stored { key: String, path: PathBuf },
    /// The render a guest plays for a track in place of effects it can't run, or none.
    Proxy { track: TrackId, proxy: Option<Proxy> },
    /// The level of a recording as it comes in: `peaks` from number `from`, each `per`
    /// seconds long, from `start` on the timeline.
    Live { by: u16, track: TrackId, start: f64, per: f64, from: usize, peaks: Vec<[f32; 2]> },
    /// The MIDI someone has played so far into a track they're recording, from `start`.
    LiveNotes { by: u16, track: TrackId, start: f64, notes: Vec<crate::recording::LiveNote> },
    /// Someone stopped recording.
    LiveDone { by: u16 },
    Bye,
}
