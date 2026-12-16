//! Preferences kept between runs, apart from any project.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The audio device to open. `None` fields mean the system default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AudioSettings {
    pub host: Option<String>,
    /// The backend's stable id for the device.
    pub device: Option<String>,
    pub sample_rate: Option<u32>,
    /// Frames per callback.
    pub buffer: Option<u32>,
    /// The input device to record from, on the same audio system. `None` is the default
    /// input; `Some("")` turns input off.
    #[serde(default)]
    pub input: Option<String>,
    /// Work the sound out this many milliseconds ahead while nothing is armed or monitoring
    /// input. None chooses automatically for heavy mixes. Some(0) forces direct playback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead_ms: Option<u32>,
}

/// How many of a device's channels to offer, and what they're called.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Ports {
    /// Zero-based physical channel mapped to project channel one.
    #[serde(default)]
    pub first: u16,
    /// Number of consecutive channels. None uses the rest of the device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u16>,
    /// Names by channel, from the first; an empty one has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

impl Ports {
    pub fn range(&self, total: usize) -> std::ops::Range<usize> {
        let start = usize::from(self.first).min(total);
        start..self.count.map_or(total, |n| (start + usize::from(n)).min(total))
    }

    pub fn name(&self, channel: usize) -> Option<&str> {
        self.names.get(channel).map(|n| n.trim()).filter(|n| !n.is_empty())
    }
}

/// The interface sizes on offer, in percent.
pub const UI_SCALES: [u16; 9] = [75, 90, 100, 110, 125, 150, 175, 200, 250];

/// Custom native plug-in roots supplement the platform defaults. VST2 and VST3 share
/// a path list. Never treat these folders as JS effect roots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct PluginFolders {
    pub vst: Vec<std::path::PathBuf>,
    pub clap: Vec<std::path::PathBuf>,
}

impl PluginFolders {
    pub fn for_format(&self, format: crate::PluginFormat) -> &[std::path::PathBuf] {
        match format {
            crate::PluginFormat::Vst2 | crate::PluginFormat::Vst3 => &self.vst,
            crate::PluginFormat::Clap => &self.clap,
            _ => &[],
        }
    }
}

/// The controller and external instrument must agree with the configured
/// bend ranges. Zero disables member expression on an input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct MpePorts {
    pub input: u8,
    pub output: u8,
    pub inputs: std::collections::BTreeMap<String, u8>,
    pub outputs: std::collections::BTreeMap<String, u8>,
}

impl Default for MpePorts {
    fn default() -> Self {
        Self { input: 48, output: 48, inputs: Default::default(), outputs: Default::default() }
    }
}

impl MpePorts {
    pub fn input_range(&self, name: &str) -> u8 { self.inputs.get(name).copied().unwrap_or(self.input).min(48) }
    pub fn output_range(&self, name: &str) -> u8 { self.outputs.get(name).copied().unwrap_or(self.output).clamp(1, 96) }

    /// Resolve a recorded port once per take, not once per MIDI event.
    pub fn recording_range(&self, port: u32) -> u8 {
        self.inputs.iter().find(|(name, _)| crate::midi_port_key(name) == port).map_or(self.input, |(_, r)| *r).min(48)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Startup {
    LastActive,
    #[default]
    LastTabs,
    New,
    Blank,
    Prompt,
}

impl Startup {
    pub const OPTIONS: [(Self, &'static str, &'static str); 5] = [
        (Self::LastActive, "startup-active", "Last active project"),
        (Self::LastTabs, "startup-tabs", "Last project tabs"),
        (Self::New, "startup-new", "New project"),
        (Self::Blank, "startup-blank", "New project, ignore default template"),
        (Self::Prompt, "startup-prompt", "Prompt"),
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Settings {
    #[serde(default)]
    pub startup: Startup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_template: Option<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_tabs: Vec<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active: Option<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub mpe: MpePorts,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub plugin_folders: PluginFolders,
    #[serde(default)]
    pub audio: AudioSettings,
    /// Each input device's channels as this machine uses them, by `host/device name`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub input_ports: std::collections::BTreeMap<String, Ports>,
    /// Each output device's channels as this machine uses them, by `host/device name`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub output_ports: std::collections::BTreeMap<String, Ports>,
    /// Physical first channels of preferred master pairs, by output device.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub master_output_pairs: std::collections::BTreeMap<String, Vec<usize>>,
    /// Prefer saved project destinations over this device's remembered master pairs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_project_master_outputs: bool,
    /// Your name and port for shared sessions.
    #[serde(default)]
    pub collab: CollabSettings,
    /// The chain new tracks start with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub default_track_fx: Vec<crate::FxSlot>,
    #[serde(default)]
    pub record: RecordSettings,
    #[serde(default)]
    pub theme: Theme,
    /// The whole interface's size in percent, or 100 when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_scale: Option<u16>,
    /// How much blur and glow the window draws.
    #[serde(default, skip_serializing_if = "Effects::is_auto")]
    pub effects: Effects,
    /// A colors file in the themes folder, by name, laid over the theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
    /// Draw a shader behind the arrange view: the theme's, or the built-in glow.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ambient: bool,
    /// The file browser beside the arrange view is folded away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_browser: bool,
    /// Reveal the main toolbar and project tabs on top-edge hover.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_toolbar: bool,
    /// Start an audio preview when selecting a file in the media browser.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_audition: bool,
    /// Folder shortcuts in the media browser, shared by all projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_folders: Vec<std::path::PathBuf>,
    /// Hide the quick color palette alongside the track view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_track_colors: bool,
    /// Color a folder's descendants unless a child has its own override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_colors: Option<bool>,
    /// Highlight on the upper half of clip bodies, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_shine: Option<u8>,
    /// The panel under the arrange view shows only its tabs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_dock: bool,
    /// Prefer individual tool windows. An explicit Dock command restores the bottom panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panels_in_windows: Option<bool>,
    /// Duration of the master waveform. Unset uses three seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_wave_seconds: Option<u8>,
    /// Show the mono sum instead of following the master channel mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub master_wave_mono: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain_waveform: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain_stereo_image: bool,
    /// Tuner hardware input and calibration apply across projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuner_input: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tuner_enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_tuner: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuner_tolerance: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuner_reference: Option<u16>,
    /// Arrange preview layers are per user. Missing flags leave previews enabled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_master_audio_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_master_midi_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_parent_audio_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_parent_midi_preview: bool,
    /// The tempo track shows under the ruler.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_tempo: bool,
    /// Center the audible playhead instead of paging at the arranger edge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub center_playhead: bool,
    /// Effect editors draw no lines from a modulation source to what it moves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_mod_flow: bool,
    /// Opening a modulation source leaves the others open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_mod_open: bool,
    /// Effect editors list only the modulation sources played by hand: XY pads and sliders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_mod_sources: bool,
    /// How Save As was last set.
    #[serde(default)]
    pub save_as: SaveAsSettings,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub backups: Backups,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clean_recovery_copies: bool,
    /// Panel homes and the selected tab on each dock edge.
    #[serde(default, skip_serializing_if = "crate::layout::Docking::is_empty")]
    pub docking: crate::layout::Docking,
    /// Panels in windows of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<crate::layout::Panel>,
    /// The panels given a dock tab by being opened, beside those that always have one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dock_tabs: Vec<crate::layout::Panel>,
    /// Where each panel's window last sat.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub frames: std::collections::BTreeMap<crate::layout::Panel, crate::layout::Frame>,
    /// The browser's width and the docked panels' heights, where they've been dragged.
    #[serde(default, skip_serializing_if = "crate::layout::Sizes::is_empty")]
    pub sizes: crate::layout::Sizes,
    /// Don't make this app open .daw files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leave_daw_files: bool,
    /// How the metronome sounds, for every project.
    #[serde(default)]
    pub metronome: Metronome,
    /// Projects opened or saved lately, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<std::path::PathBuf>,
    /// External FX added from the browser and picker, newest first.
    #[serde(skip)]
    pub recent_plugins: Vec<(crate::PluginFormat, String)>,
    /// Folders of NAM models the Amp's library lists, beside this person's own captures.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_folders: Vec<std::path::PathBuf>,
    /// How many recent projects to keep; 50 when left out, 0 keeps none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_max: Option<usize>,
    /// Saved layouts, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<crate::layout::Layout>,
    /// Chains of actions run as one, which can be bound to keys like any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
    /// Keys bound to actions by their command ids, in place of the defaults: chords such as
    /// "mod+shift+s", or none to leave an action without keys.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub keys: std::collections::BTreeMap<String, Vec<String>>,
    /// Mouse buttons and MIDI controls that run actions: "mouse:back", "shift+mouse:middle",
    /// "midi:note:9:36" or "midi:cc:0:64" (channel from 0, then number), to a command id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub triggers: std::collections::BTreeMap<String, String>,
    /// What dragging does with keys held, as "place:keys" to an action, in place of the defaults.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub mouse: std::collections::BTreeMap<String, String>,
    /// Allow wheel and trackpad scrolling to edit mixer and effect controls.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wheel_adjusts: bool,
    /// Scroll tracks and MIDI rows instead of zooming time with the wheel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wheel_scrolls_tracks: bool,
    /// Leave cursor tracking enabled for absolute pointing devices.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_adjust_cursor: bool,
    /// What loading a built-in effect's preset leaves as it is.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_locks: crate::preset::Locks,    /// The mixer shows only tracks outside folders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixer_top_level: bool,
    /// Center the mixer strips when they all fit in view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixer_center: bool,
    /// Scroll the master with the tracks instead of keeping it visible.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scroll_master: bool,
    /// The Performance sidebar opens temporarily from the right edge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_performance: bool,
    /// Keep an explicit right-side choice when the default is left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_left: Option<bool>,
    /// The mixer draws its routing cables above the strips.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixer_routing: bool,
    /// What the MIDI editor draws.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub midi_view: MidiView,
    /// The browser's sections folded away, by name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub folded: std::collections::BTreeSet<String>,
    /// Item groups and track media and razor edit grouping are off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_item_grouping: bool,
    /// Which of a following track's items a media edit on its lead reaches.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub media_match: crate::group::MediaMatch,
    /// How transients are found, for stretch markers, Tab to transient and dynamic split.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub transients: Transients,
    /// How dynamic split was last set.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub dynamic_split: DynamicSplit,
    /// What the transport's second clock shows under the bars and beats.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub clock: crate::timecode::TimeUnit,
    /// Which clicks move playback as well as the edit cursor while playing.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub seek_on_click: SeekOnClick,
    /// Which new items loop their source.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub loop_defaults: LoopDefaults,
    /// Limit unlooped item edge edits to the bounds of the source media.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limit_edges: bool,
    /// The Video panel stretches pictures to fill it; off, it keeps their aspect ratio with
    /// black bars.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_stretch: bool,
    /// Resize the floating Video window to the original picture size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_fit_window: bool,
    /// The program audio items open in; the system's
    /// own choice for the file when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_editor: Option<std::path::PathBuf>,
    /// The control surfaces this machine drives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<crate::control_surface::ControlSurface>,
    /// What color new tracks get: none, a random one or the palette's in turn.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub new_track_color: crate::color::NewTrackColor,
    /// Assign one random color per recording pass that adds takes or lanes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub color_recording_pass: bool,
    /// What custom colors tint.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tint: Tint,
    /// Number pad item nudge distance in seconds, defaulting to 10 ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge: Option<f64>,
    /// Close the render window once a render finishes.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub close_render_window: bool,
    /// Colors picked lately, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_colors: Vec<crate::Rgb>,
    /// The color picker's own palette.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_colors: Vec<crate::Rgb>,
}

/// How many colors the picker keeps as recent.
pub const RECENT_COLORS: usize = 10;
/// How many colors the picker's own palette holds.
pub const CUSTOM_COLORS: usize = 16;

impl Settings {
    pub fn master_left(&self) -> bool {
        self.master_left.unwrap_or(true)
    }

    pub fn parent_colors(&self) -> bool {
        self.parent_colors.unwrap_or(true)
    }

    pub fn nudge(&self) -> f64 {
        self.nudge.unwrap_or(0.010).max(0.0001)
    }
}

/// Which custom colors tint something: the track's, the item's and the take's, the most
/// particular winning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TintBy {
    pub track: bool,
    pub item: bool,
    pub take: bool,
}

impl Default for TintBy {
    fn default() -> Self {
        TintBy { track: true, item: true, take: true }
    }
}

/// Color tinting preferences. Track label tinting is optional.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Tint {
    /// "Tint media item waveform peaks to".
    pub peaks: TintBy,
    /// "Tint media item background to".
    pub backgrounds: TintBy,
    /// "Set track label background to custom track colors".
    pub track_label: bool,
    /// "Tint track panel backgrounds".
    pub track_panel: bool,
    /// "Automatically color any media items that share pooled MIDI events".
    pub pooled: bool,
}

impl Default for Tint {
    fn default() -> Self {
        Tint { peaks: TintBy::default(), backgrounds: TintBy::default(), track_label: false, track_panel: false, pooled: true }
    }
}

/// MIDI editor view options and their defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct MidiView {
    /// A bar inside each note as long as its velocity is loud.
    pub velocity_handles: bool,
    pub note_names: bool,
    pub velocity_numbers: bool,
    /// Note names on the piano roll's keys.
    pub key_names: bool,
}

impl Default for MidiView {
    fn default() -> Self {
        MidiView { velocity_handles: true, note_names: false, velocity_numbers: false, key_names: true }
    }
}

/// Clicks seek playback everywhere but on items by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct SeekOnClick {
    pub ruler: bool,
    pub items: bool,
    /// Empty areas of tracks.
    pub tracks: bool,
    /// Empty area below the tracks.
    pub below: bool,
}

impl Default for SeekOnClick {
    fn default() -> Self {
        SeekOnClick { ruler: true, items: false, tracks: true, below: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clicked {
    Ruler,
    Items,
    Tracks,
    Below,
}

impl Clicked {
    pub fn parse(s: &str) -> Option<Clicked> {
        [Clicked::Ruler, Clicked::Items, Clicked::Tracks, Clicked::Below].into_iter().find(|c| c.key() == s)
    }

    pub fn key(self) -> &'static str {
        match self {
            Clicked::Ruler => "ruler",
            Clicked::Items => "items",
            Clicked::Tracks => "tracks",
            Clicked::Below => "below",
        }
    }
}

impl SeekOnClick {
    pub fn on(&mut self, c: Clicked) -> &mut bool {
        match c {
            Clicked::Ruler => &mut self.ruler,
            Clicked::Items => &mut self.items,
            Clicked::Tracks => &mut self.tracks,
            Clicked::Below => &mut self.below,
        }
    }
}

/// Item loop defaults determine which new items get "Loop source", so
/// dragging their right edge repeats them. All four kinds loop by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct LoopDefaults {
    /// Imported or dropped media.
    pub imported: bool,
    /// New MIDI items, drawn, inserted or recorded.
    pub midi: bool,
    /// Recorded audio.
    pub recorded: bool,
    /// Glued items.
    pub glued: bool,
    /// Recording audio auto-punched into the time selection plays a section of the take that's
    /// just the time selection, so drawing it longer repeats what was punched in.
    pub punch_section: bool,
}

impl Default for LoopDefaults {
    fn default() -> Self {
        LoopDefaults { imported: true, midi: true, recorded: true, glued: true, punch_section: false }
    }
}

/// What kind of sound transients are looked for in, which picks the detector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    /// Worked out from the sound itself.
    #[default]
    Auto,
    Drums,
    /// A guitar's DI or a clean guitar.
    Guitar,
    /// A bass's DI or a clean bass.
    Bass,
    /// Anything else: vocals, keys, a mix.
    General,
}

impl Material {
    pub const ALL: [Material; 5] = [Material::Auto, Material::Drums, Material::Guitar, Material::Bass, Material::General];

    pub fn key(self) -> &'static str {
        match self {
            Material::Auto => "auto",
            Material::Drums => "drums",
            Material::Guitar => "guitar",
            Material::Bass => "bass",
            Material::General => "general",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Material::Auto => "Auto",
            Material::Drums => "Drums",
            Material::Guitar => "Guitar",
            Material::Bass => "Bass",
            Material::General => "General",
        }
    }

    pub fn parse(key: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| m.key() == key)
    }
}

/// Transient detection settings, including the kind of sound to look for. Sensitivity 50% and
/// threshold -24 dB are the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Transients {
    /// How readily a change counts as a transient, in percent: 0 takes only the clearest.
    pub sensitivity: f32,
    /// Hits quieter than this, in dBFS, are left out.
    pub threshold_db: f32,
    /// Put each transient on the zero crossing nearest its start.
    pub zero_crossings: bool,
    pub material: Material,
}

impl Default for Transients {
    fn default() -> Self {
        Transients { sensitivity: 50.0, threshold_db: -24.0, zero_crossings: true, material: Material::Auto }
    }
}

impl Transients {
    pub const SENSITIVITY: (f32, f32) = (0.0, 100.0);
    pub const THRESHOLD: (f32, f32) = (-90.0, 0.0);

    /// Its values brought into range.
    pub fn clamped(mut self) -> Self {
        self.sensitivity = self.sensitivity.clamp(Self::SENSITIVITY.0, Self::SENSITIVITY.1);
        self.threshold_db = self.threshold_db.clamp(Self::THRESHOLD.0, Self::THRESHOLD.1);
        self
    }
}

/// What dynamic split does with the places it finds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitAction {
    /// Split the items there.
    #[default]
    Split,
    /// Pin each with a stretch marker.
    StretchMarkers,
    /// Mark each with a transient guide, leaving the item whole.
    TransientGuides,
}

/// Dynamic split settings for splitting items at transients and where a gate opens and closes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct DynamicSplit {
    pub action: SplitAction,
    /// Split at transients, found as the transient detection settings say.
    pub at_transients: bool,
    /// Split where the gate opens.
    pub gate_opens: bool,
    /// Split where the gate closes.
    pub gate_closes: bool,
    /// The level the gate opens at, in dBFS.
    pub gate_threshold_db: f32,
    /// How far under the threshold the level must fall for the gate to close, in dB.
    pub hysteresis_db: f32,
    /// Quiet shorter than this doesn't close the gate, in milliseconds.
    pub min_silence_ms: f32,
    /// No piece is shorter than this, in milliseconds.
    pub min_length_ms: f32,
    /// The gate opens this long before the level crosses the threshold, in milliseconds.
    pub pre_open_ms: f32,
    /// The gate stays open this long after the level falls, in milliseconds.
    pub extend_ms: f32,
    /// Drop the pieces where the gate is closed.
    pub remove_silence: bool,
    /// The fade in and out each new piece gets, in milliseconds.
    pub fade_ms: f32,
    /// Make a MIDI item on a new track with a note for each slice, up the chromatic scale.
    pub chromatic_midi: bool,
    /// Give that track a Synthesizer playing the slices, each on its note.
    pub slice_sampler: bool,
}

impl Default for DynamicSplit {
    fn default() -> Self {
        DynamicSplit {
            action: SplitAction::Split,
            at_transients: true,
            gate_opens: false,
            gate_closes: false,
            gate_threshold_db: -40.0,
            hysteresis_db: -6.0,
            min_silence_ms: 100.0,
            min_length_ms: 50.0,
            pre_open_ms: 2.0,
            extend_ms: 20.0,
            remove_silence: false,
            fade_ms: 1.0,
            chromatic_midi: false,
            slice_sampler: false,
        }
    }
}

impl DynamicSplit {
    pub const THRESHOLD: (f32, f32) = (-90.0, 0.0);
    pub const HYSTERESIS: (f32, f32) = (-40.0, 0.0);
    pub const MS: (f32, f32) = (0.0, 2000.0);

    /// Its values brought into range.
    pub fn clamped(mut self) -> Self {
        self.gate_threshold_db = self.gate_threshold_db.clamp(Self::THRESHOLD.0, Self::THRESHOLD.1);
        self.hysteresis_db = self.hysteresis_db.clamp(Self::HYSTERESIS.0, Self::HYSTERESIS.1);
        for v in [&mut self.min_silence_ms, &mut self.min_length_ms, &mut self.pre_open_ms, &mut self.extend_ms, &mut self.fade_ms] {
            *v = v.clamp(Self::MS.0, Self::MS.1);
        }
        self
    }

    /// Whether the gate is used at all.
    pub fn gated(&self) -> bool {
        self.gate_opens || self.gate_closes || self.remove_silence
    }
}

/// How much blur and glow the window draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Effects {
    /// Full, until playback can't keep up, then low.
    #[default]
    Auto,
    Full,
    /// No blur or glow, which is lighter on the graphics card and the battery.
    Low,
}

impl Effects {
    pub fn is_auto(&self) -> bool {
        *self == Effects::Auto
    }
}

/// How you appear and listen in shared sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CollabSettings {
    /// The name others see.
    #[serde(default)]
    pub name: String,
    /// The port a hosted session listens on.
    #[serde(default = "collab_port")]
    pub port: u16,
}

impl Default for CollabSettings {
    fn default() -> Self {
        Self { name: String::new(), port: collab_port() }
    }
}

fn collab_port() -> u16 {
    47800
}

/// A custom action: actions run one after another, by command id, under a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Macro {
    pub name: String,
    pub steps: Vec<String>,
    /// Undo everything it changed as one step.
    #[serde(default = "crate::serde_util::yes")]
    pub one_undo: bool,
}

/// Manual project backups. A zero version limit retains all dated copies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Backups {
    pub previous: bool,
    pub timestamped: bool,
    pub folder: Option<std::path::PathBuf>,
    pub keep: usize,
}

impl Default for Backups {
    fn default() -> Self {
        Self { previous: true, timestamped: true, folder: None, keep: 20 }
    }
}

/// Save As's choices, remembered from the last time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SaveAsSettings {
    /// Put the project in a folder of its own, named after it.
    pub subfolder: bool,
    pub media: crate::gather::MediaMode,
}

impl Default for SaveAsSettings {
    fn default() -> Self {
        SaveAsSettings { subfolder: true, media: crate::gather::MediaMode::Copy }
    }
}

/// One of the metronome's two sounds: a tone at a pitch, or a sample when one is set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ClickSound {
    pub pitch_hz: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<std::path::PathBuf>,
}

/// The metronome: a sound for the first beat of each bar and one for
/// the others, how loud, and when it plays. It goes straight to the output, past the master.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Metronome {
    pub volume_db: f32,
    /// The first beat of each bar.
    pub accent: ClickSound,
    /// Every other beat.
    pub beat: ClickSound,
    /// Play the first beat's sound on each bar's first beat; off plays the beat sound always.
    pub accent_first_beat: bool,
    /// How long a tone lasts.
    pub length_ms: f32,
    pub wave: crate::instrument::Wave,
    pub during_playback: bool,
    pub during_record: bool,
    /// Bars of click alone before the transport rolls.
    pub count_in: LeadIn,
    /// Bars of the project played from before where the transport starts.
    pub pre_roll: LeadIn,
}

/// Bars played before the transport starts, before playing, recording or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct LeadIn {
    pub playback: bool,
    pub record: bool,
    pub bars: u32,
}

impl Default for LeadIn {
    fn default() -> Self {
        LeadIn { playback: false, record: false, bars: 1 }
    }
}

impl LeadIn {
    pub const BARS: (u32, u32) = (1, 16);

    /// Bars to play before starting to play or record, if any.
    pub fn bars(&self, recording: bool) -> u32 {
        if if recording { self.record } else { self.playback } { self.bars } else { 0 }
    }
}

impl Default for Metronome {
    fn default() -> Self {
        Metronome {
            volume_db: -9.0,
            accent: ClickSound { pitch_hz: 1760.0, sample: None },
            beat: ClickSound { pitch_hz: 1320.0, sample: None },
            accent_first_beat: true,
            length_ms: 35.0,
            wave: crate::instrument::Wave::Sine,
            during_playback: true,
            during_record: true,
            count_in: LeadIn::default(),
            pre_roll: LeadIn::default(),
        }
    }
}

impl Metronome {
    pub const PITCH: (f32, f32) = (100.0, 8000.0);
    pub const LENGTH: (f32, f32) = (5.0, 250.0);
    pub const VOLUME: (f32, f32) = (-60.0, 12.0);

    /// Its values brought into range.
    pub fn clamped(mut self) -> Self {
        self.volume_db = self.volume_db.clamp(Self::VOLUME.0, Self::VOLUME.1);
        self.length_ms = self.length_ms.clamp(Self::LENGTH.0, Self::LENGTH.1);
        for l in [&mut self.count_in, &mut self.pre_roll] {
            l.bars = l.bars.clamp(LeadIn::BARS.0, LeadIn::BARS.1);
        }
        for s in [&mut self.accent, &mut self.beat] {
            s.pitch_hz = s.pitch_hz.clamp(Self::PITCH.0, Self::PITCH.1);
        }
        self
    }

    pub fn samples(&self) -> impl Iterator<Item = &Path> {
        [&self.accent, &self.beat].into_iter().filter_map(|s| s.sample.as_deref())
    }
}

/// Light or dark, or whichever the system uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RecordSettings {
    /// Keep only what falls inside the time selection.
    pub punch: bool,
    #[serde(default)]
    pub guitar_timing: GuitarTiming,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum GuitarTiming {
    #[default]
    Off,
    Preview,
    Apply,
    SurgicalPreview,
    SurgicalApply,
}

/// A project track can override the machine's after-recording default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum TimingGrid { Project, Adaptive, Straight, Triplet, Dotted }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum AfterRecording { Off, Preview, Apply }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TimingProfile {
    pub material: Material,
    pub surgical: bool,
    pub grid: TimingGrid,
    pub strength: u8,
    pub sensitivity: u8,
    pub protect: bool,
    pub after: AfterRecording,
}

impl Default for TimingProfile {
    fn default() -> Self {
        Self { material: Material::Guitar, surgical: true, grid: TimingGrid::Adaptive, strength: 100,
            sensitivity: 50, protect: true, after: AfterRecording::Off }
    }
}

/// How many recent projects are kept unless the settings say otherwise.
pub const RECENT_MAX: usize = 50;
/// The most the list may be set to keep.
pub const RECENT_LIMIT: usize = 500;

pub fn same_file(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().replace('/', "\\").eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    } else {
        a == b
    }
}

impl Settings {
    /// The interface's size as a zoom, 1 at 100%.
    pub fn ui_zoom(&self) -> f32 {
        self.ui_scale.map_or(1.0, |p| p.clamp(UI_SCALES[0], UI_SCALES[UI_SCALES.len() - 1]) as f32 / 100.0)
    }

    pub fn recent_max(&self) -> usize {
        self.recent_max.unwrap_or(RECENT_MAX).min(RECENT_LIMIT)
    }

    /// Put `path` first in the recent projects, once, keeping as many as asked.
    pub fn add_recent(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent.retain(|p| !same_file(p, &path));
        self.recent.insert(0, path);
        self.recent.truncate(self.recent_max());
    }

    /// Put `c` first among the recent colors, once.
    pub fn add_recent_color(&mut self, c: crate::Rgb) {
        self.recent_colors.retain(|&x| x != c);
        self.recent_colors.insert(0, c);
        self.recent_colors.truncate(RECENT_COLORS);
    }

    /// Keep `c` in the picker's own palette, the oldest going when it's full. Returns whether
    /// it wasn't there already.
    pub fn add_custom_color(&mut self, c: crate::Rgb) -> bool {
        if self.custom_colors.contains(&c) {
            return false;
        }
        if self.custom_colors.len() >= CUSTOM_COLORS {
            self.custom_colors.remove(0);
        }
        self.custom_colors.push(c);
        true
    }

    pub fn remove_recent(&mut self, path: &Path) -> bool {
        let before = self.recent.len();
        self.recent.retain(|p| !same_file(p, path));
        self.recent.len() != before
    }

    /// Keep `max` recent projects from now on, dropping the oldest past it.
    pub fn set_recent_max(&mut self, max: usize) {
        let max = max.min(RECENT_LIMIT);
        self.recent_max = (max != RECENT_MAX).then_some(max);
        self.recent.truncate(max);
    }

    fn history_path(path: &Path, name: &str) -> std::path::PathBuf {
        if path.file_name().is_some_and(|n| n == "settings.yaml") {
            path.with_file_name(name)
        } else {
            path.with_extension(name)
        }
    }

    /// Read settings, or the defaults if the file is missing or unreadable.
    pub fn load(path: &Path) -> Settings {
        let mut settings: Settings = std::fs::read_to_string(path).ok().and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default();
        // Existing inline history migrates on the next successful save.
        if let Ok(text) = std::fs::read_to_string(Self::history_path(path, "recents.yaml"))
            && let Ok(mut recent) = serde_yaml_ng::from_str::<Vec<std::path::PathBuf>>(&text)
        {
            recent.truncate(settings.recent_max());
            settings.recent = recent;
        }
        if let Ok(text) = std::fs::read_to_string(Self::history_path(path, "recent-plugins.yaml"))
            && let Ok(mut plugins) = serde_yaml_ng::from_str::<Vec<(crate::PluginFormat, String)>>(&text)
        {
            plugins.truncate(16);
            settings.recent_plugins = plugins;
        }
        settings
    }

    pub fn remember_plugin(&mut self, format: crate::PluginFormat, id: &str) {
        self.recent_plugins.retain(|(f, key)| *f != format || key != id);
        self.recent_plugins.insert(0, (format, id.to_owned()));
        self.recent_plugins.truncate(16);
    }

    pub fn save(&self, path: &Path) -> Result<(), crate::file::FileError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut prefs = self.clone();
        let history = std::mem::take(&mut prefs.recent);
        let text = crate::yaml::to_string(&prefs).map_err(crate::file::FileError::Encode)?;
        fn save_list<T: serde::Serialize>(path: &Path, history: &[T]) -> Result<(), crate::file::FileError> {
            if !history.is_empty() || path.exists() {
                let list = crate::yaml::to_string(&history).map_err(crate::file::FileError::Encode)?;
                if std::fs::read_to_string(path).as_deref().ok() != Some(list.as_str()) {
                    crate::file::write(&list, path)?;
                }
            }
            Ok(())
        }
        save_list(&Self::history_path(path, "recents.yaml"), &history)?;
        save_list(&Self::history_path(path, "recent-plugins.yaml"), &self.recent_plugins)?;
        crate::file::write(&text, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_alignment_defaults_and_explicit_choices_round_trip() {
        let mut s = Settings::default();
        assert!(s.master_left() && !s.mixer_center && !s.scroll_master && !s.hide_performance);
        s.master_left = Some(false);
        s.mixer_center = true;
        let restored: Settings = serde_yaml_ng::from_str(&serde_yaml_ng::to_string(&s).unwrap()).unwrap();
        assert!(!restored.master_left() && restored.mixer_center);
    }

    #[test]
    fn parent_colors_default_on_and_remember_an_explicit_opt_out() {
        assert!(Settings::default().parent_colors());
        let off: Settings = serde_yaml_ng::from_str("parent_colors: false").unwrap();
        assert!(!off.parent_colors());
        assert!(!serde_yaml_ng::from_str::<Settings>(&serde_yaml_ng::to_string(&off).unwrap()).unwrap().parent_colors());
    }

    #[test]
    fn settings_round_trip_and_default_when_missing() {
        let path = crate::scratch::path("daw-settings.yaml");
        assert_eq!(Settings::load(&path), Settings::default());
        let s = Settings { audio: AudioSettings { host: Some("WASAPI".into()), device: Some("x".into()), sample_rate: Some(96_000), buffer: Some(128), input: Some("in".into()), ahead_ms: Some(100) }, record: RecordSettings { punch: true, ..Default::default() }, theme: Theme::Light, backups: Backups { previous: false, timestamped: true, folder: Some("Backup".into()), keep: 10 }, clean_recovery_copies: true, hide_browser: true, hide_dock: false, show_tempo: true, save_as: SaveAsSettings { subfolder: false, media: crate::gather::MediaMode::Move }, ..Settings::default() };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recent_history_migrates_separately_and_clears_without_resurrecting_paths() {
        let dir = crate::scratch::path("history");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.yaml");
        std::fs::write(&path, "recent: [first.daw, second.rpp]\nrecent_max: 9\n").unwrap();
        let mut s = Settings::load(&path);
        assert_eq!(s.recent.len(), 2);
        for format in [crate::PluginFormat::Clap, crate::PluginFormat::Vst3, crate::PluginFormat::Clap] {
            s.remember_plugin(format, "sample-id");
        }
        assert_eq!(s.recent_plugins.len(), 2);
        s.save(&path).unwrap();
        assert!(dir.join("recent-plugins.yaml").is_file());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("sample-id"));
        assert!(dir.join("recents.yaml").is_file());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("first.daw"));
        assert_eq!(Settings::load(&path), s);
        s.recent.clear();
        s.save(&path).unwrap();
        assert!(Settings::load(&path).recent.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recent_projects_go_first_once_and_keep_to_the_limit() {
        let mut s = Settings::default();
        assert_eq!(s.recent_max(), RECENT_MAX);
        for n in 0..60 {
            s.add_recent(Path::new(&format!("/music/song {n}.daw")));
        }
        assert_eq!(s.recent.len(), RECENT_MAX);
        assert!(s.recent[0].ends_with("song 59.daw"));
        s.add_recent(Path::new("/music/song 30.daw"));
        assert!(s.recent[0].ends_with("song 30.daw"));
        assert_eq!(s.recent.len(), RECENT_MAX, "opening one again moves it to the top");
        s.set_recent_max(3);
        assert_eq!(s.recent.len(), 3);
        assert_eq!(s.recent_max, Some(3));
        s.set_recent_max(RECENT_MAX);
        assert_eq!(s.recent_max, None, "the default isn't written");
        assert!(s.remove_recent(&s.recent[1].clone()));
        assert_eq!(s.recent.len(), 2);
        s.set_recent_max(0);
        s.add_recent(Path::new("/music/x.daw"));
        assert!(s.recent.is_empty(), "0 keeps none");
    }
}
