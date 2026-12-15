use crate::tempo::Tempo;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TrackId(pub u64);

/// A color, saved as `#RRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u32);

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:06X}", self.0 & 0xFF_FFFF))
    }
}

impl schemars::JsonSchema for Rgb {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Rgb".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "pattern": "^#[0-9A-Fa-f]{6}$", "description": "A color as #RRGGBB." })
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let hex = text.strip_prefix('#').unwrap_or(&text);
        u32::from_str_radix(hex, 16).map(Rgb).map_err(|_| serde::de::Error::custom(format!("not a color: {text}")))
    }
}

/// Stays with an item through moves and edits. Zero means not yet given one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ItemId(pub u64);

/// The shortest and tallest a track's row can be, in points.
pub const MIN_TRACK_H: f32 = 44.0;
pub const MAX_TRACK_H: f32 = 400.0;

pub const PALETTE: [Rgb; 8] = [
    Rgb(0xFF8A4C),
    Rgb(0xFF5C8A),
    Rgb(0xFFC23D),
    Rgb(0xB07CFF),
    Rgb(0x5B8CFF),
    Rgb(0x2FD6B4),
    Rgb(0xA3E05C),
    Rgb(0x5FE0F0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum PluginFormat {
    Builtin,
    Clap,
    Vst3,
    Au,
    Vst2,
    /// A REAPER JS effect, by its path under an Effects folder.
    Js,
}

impl PluginFormat {
    pub const ALL: [PluginFormat; 6] = [PluginFormat::Builtin, PluginFormat::Clap, PluginFormat::Vst3, PluginFormat::Au, PluginFormat::Vst2, PluginFormat::Js];

    pub fn label(self) -> &'static str {
        match self {
            PluginFormat::Builtin => "Built-in",
            PluginFormat::Clap => "CLAP",
            PluginFormat::Vst3 => "VST3",
            PluginFormat::Au => "AU",
            PluginFormat::Vst2 => "VST",
            PluginFormat::Js => "JS",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FxSlot {
    /// Unique within its chain and kept as the chain changes, so automation can find it.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub id: u32,
    pub name: String,
    pub format: PluginFormat,
    pub bypass: bool,
    /// The settings of a built-in effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<crate::fx::Builtin>,
    /// The external plugin, for every format but the built-ins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<crate::plugin::PluginRef>,
    /// The track whose sound drives a compressor or gate in place of its own, as a sidechain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<TrackId>,
    /// A built-in's modulation sources and where they go.
    #[serde(default, skip_serializing_if = "crate::modulation::Modulation::is_empty")]
    pub modulation: crate::modulation::Modulation,
    /// The impulse response a convolution or cab plays the sound through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse: Option<std::path::PathBuf>,
    /// The neural capture an amp plays: a NAM model file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<std::path::PathBuf>,
    /// A built-in instrument, which plays the track's MIDI and adds its sound to what reaches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<crate::instrument::Instrument>,
    /// The channel pair the key comes from: the sidechain track's, or this track's own when
    /// there's no sidechain track and it isn't 0.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub key_pair: u8,
    /// What it hears in a chain drawn as a graph: other slots by id, or the chain's input. With
    /// none it hears the slot before it. See [`crate::flow`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<crate::flow::Link>,
    /// Plays at the output as well as into the slots that hear it, as a split's dry path does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub out: bool,
    /// How much of its output is the effect, the rest its input passed by: 1 is all effect.
    #[serde(default = "crate::serde_util::one::<f32>", skip_serializing_if = "crate::serde_util::is_one")]
    pub wet: f32,
    /// The name of the preset it was last set from, shown beside its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    /// Its parameters moved by LFOs, the track's level and other parameters, as REAPER's
    /// parameter modulation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<crate::param_mod::ParamMod>,
    /// When it plays at the output, the channels of its own feeding each of the output's. With
    /// none each feeds its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_chans: Option<crate::chans::ChanMap>,
    /// Its pin connector: which channels feed its input pins and which its output pins play to.
    /// With none, pin 1 takes channel 1 and so on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<crate::chans::Pins>,
    /// How many times the project's rate it runs at, its sound raised before it and brought
    /// back down after, as REAPER's FX instance oversampling: off, or 2x to 16x.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub oversample: crate::fx::Oversampling,
    /// The oversampling of the container it sits in, as REAPER 7's container oversampling: the
    /// sound is raised once before the first effect of the container and brought down after
    /// the last, every effect between running at the higher rate. Slots side by side with the
    /// same value run as one container.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub container_oversample: crate::fx::Oversampling,
    /// A chain of its own, as REAPER 7's FX containers: its effects run inside it, through its
    /// pins, wet and bypass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<Box<crate::container::Container>>,
    /// Unloaded, keeping its settings, its sound passed by, as REAPER's "FX offline".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offline: bool,
    /// Stops running once what it hears and plays has been silent a while, and starts again
    /// with the next sound, as REAPER's "Force auto-bypass on silence".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_bypass: bool,
    /// Its editor shows in the track's row and in its mixer strip, as REAPER's "Show embedded
    /// UI in TCP" and "in MCP".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub embed_tcp: bool,
    /// Controls exposed under the track header. External effects use host IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub track_controls: Vec<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub embed_mcp: bool,
}

impl FxSlot {
    fn empty(name: String, format: PluginFormat) -> Self {
        FxSlot { id: 0, name, format, bypass: false, builtin: None, plugin: None, sidechain: None, modulation: Default::default(), impulse: None, model: None, instrument: None, key_pair: 0, inputs: Vec::new(), out: false, wet: 1.0, preset: String::new(), mods: Vec::new(), out_chans: None, pins: None, oversample: crate::fx::Oversampling::Off, container_oversample: crate::fx::Oversampling::Off, container: None, offline: false, auto_bypass: false, embed_tcp: false, track_controls: Vec::new(), embed_mcp: false }
    }

    pub(crate) fn empty_named(name: &str) -> Self {
        Self::empty(name.into(), PluginFormat::Builtin)
    }

    pub fn builtin(b: crate::fx::Builtin) -> Self {
        let impulse = matches!(b, crate::fx::Builtin::Cab(_)).then(|| crate::builtin::DEFAULT_CAB_IR.into());
        FxSlot { builtin: Some(b), impulse, ..Self::empty(b.kind().into(), PluginFormat::Builtin) }
    }

    pub fn instrument(i: crate::instrument::Instrument) -> Self {
        let name = i.name().into();
        FxSlot { instrument: Some(i), ..Self::empty(name, PluginFormat::Builtin) }
    }

    /// Whether it plays MIDI: a built-in instrument or an instrument plugin.
    pub fn plays_notes(&self) -> bool {
        self.instrument.is_some() || self.plugin.as_ref().is_some_and(|p| p.instrument)
    }

    pub fn plugin(name: impl Into<String>, format: PluginFormat, plugin: crate::plugin::PluginRef) -> Self {
        FxSlot { plugin: Some(plugin), ..Self::empty(name.into(), format) }
    }

    /// How many times the project's rate it runs at: 1, or 2 to 16 when oversampled.
    pub fn oversample_factor(&self) -> usize {
        self.oversample.factor().min(MAX_OVERSAMPLE)
    }

    /// How many times the project's rate the run of slots it belongs to goes up to, in a chain
    /// oversampled by `chain`: the chain's or its container's, the higher.
    pub fn span_factor(&self, chain: crate::fx::Oversampling) -> usize {
        chain.max(self.container_oversample).factor().min(MAX_OVERSAMPLE)
    }

    /// How many times the project's rate it runs at in a chain oversampled by `chain`: its own
    /// or its chain's or container's, the highest.
    pub fn rate_factor(&self, chain: crate::fx::Oversampling) -> usize {
        self.span_factor(chain).max(self.oversample_factor())
    }

    /// Give each slot in a chain without an id, or sharing one, an id of its own.
    /// Those inside containers are numbered with the rest, so ids are unique across the chain.
    pub fn number(chain: &mut [FxSlot]) {
        let mut seen = std::collections::HashSet::new();
        if crate::container::walk(chain).all(|s| s.id != 0 && seen.insert(s.id)) {
            return;
        }
        let mut next = crate::container::walk(chain).map(|s| s.id).max().unwrap_or(0) + 1;
        seen.clear();
        crate::container::visit_mut(chain, &mut |s| {
            if s.id == 0 || !seen.insert(s.id) {
                s.id = next;
                seen.insert(next);
                next += 1;
            }
        });
    }

    /// Whether it holds a chain of its own.
    pub fn is_container(&self) -> bool {
        self.container.is_some()
    }
}

/// The most times the project's rate an effect slot runs at.
pub const MAX_OVERSAMPLE: usize = 16;

/// The bit that marks a [`TrackId`] as naming an item's take effects rather than a track.
pub const TAKE_CHAIN: u64 = 1 << 62;
/// The bit that marks a [`TrackId`] as naming a track's input effects.
pub const INPUT_CHAIN: u64 = 1 << 61;
/// The bit that marks a [`TrackId`] as standing for the master, see [`TrackId::MASTER`].
pub const MASTER_TRACK: u64 = 1 << 60;

impl ItemId {
    /// The owner that names this item's playing take's effects where an effect chain's owner
    /// is asked for, as `Edit::SetFx` takes it. The engine plays them as a track by this id.
    pub fn chain(self) -> TrackId {
        TrackId(self.0 | TAKE_CHAIN)
    }
}

impl TrackId {
    /// Stands for the master where a track is asked for: razor areas on its envelope lanes.
    pub const MASTER: TrackId = TrackId(MASTER_TRACK);

    /// Output pairs use the master namespace, leaving the master itself at offset zero.
    pub fn monitor_chain(pair: usize) -> TrackId {
        assert!(pair <= u16::MAX as usize);
        TrackId(MASTER_TRACK | (pair as u64 + 1))
    }

    /// Zero-based logical output pair, relative to the first enabled device channel.
    pub fn monitor_pair(self) -> Option<usize> {
        let offset = self.0.wrapping_sub(MASTER_TRACK + 1);
        (offset <= u64::from(u16::MAX)).then_some(offset as usize)
    }

    /// The owner that names this track's input effects where a chain's owner is asked for.
    pub fn input_chain(self) -> TrackId {
        TrackId(self.0 | INPUT_CHAIN)
    }

    /// The item whose take effects this names, if it names one.
    pub fn take_item(self) -> Option<ItemId> {
        (self.0 & TAKE_CHAIN != 0).then_some(ItemId(self.0 & !TAKE_CHAIN))
    }

    /// The track whose input effects this names, if it names one.
    pub fn input_track(self) -> Option<TrackId> {
        (self.0 & INPUT_CHAIN != 0 && self.0 & TAKE_CHAIN == 0).then_some(TrackId(self.0 & !INPUT_CHAIN))
    }
}

/// Names a send for edits and automation. Given out like item ids, so no two people's clash.
/// Zero means not yet given one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SendId(pub u64);

/// Where along the track a send takes its sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    /// After the fader and pan.
    #[default]
    PostFader,
    /// After the effects, before the fader and pan.
    PreFader,
    /// Before the effects.
    PreFx,
}

impl SendMode {
    pub const ALL: [SendMode; 3] = [SendMode::PostFader, SendMode::PreFader, SendMode::PreFx];

    pub fn label(self) -> &'static str {
        match self {
            SendMode::PostFader => "Post-fader",
            SendMode::PreFader => "Pre-fader",
            SendMode::PreFx => "Pre-FX",
        }
    }

    /// Its short name on a cable's pill, or none for the usual post-fader send.
    pub fn tag(self) -> Option<&'static str> {
        match self {
            SendMode::PostFader => None,
            SendMode::PreFader => Some("pre"),
            SendMode::PreFx => Some("pre-FX"),
        }
    }
}

/// What a send carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SendSignal {
    #[default]
    Audio,
    /// The track's MIDI, played by the receiving track's instrument.
    Midi,
    Both,
}

impl SendSignal {
    pub const ALL: [SendSignal; 3] = [SendSignal::Audio, SendSignal::Midi, SendSignal::Both];

    pub fn audio(self) -> bool {
        self != SendSignal::Midi
    }

    pub fn midi(self) -> bool {
        self != SendSignal::Audio
    }

    pub fn label(self) -> &'static str {
        match self {
            SendSignal::Audio => "Audio",
            SendSignal::Midi => "MIDI",
            SendSignal::Both => "Audio and MIDI",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TrackSend {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flat_pan: bool,
    pub to: TrackId,
    pub level_db: f32,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub mode: SendMode,
    /// Where the send sits between the receiving track's left and right.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub id: SendId,
    /// Flips the send's polarity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// Mixes the send to one channel before its pan places it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub signal: SendSignal,
    /// The pair it takes from this track and the pair it lands on in the receiving one.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub chans: crate::chans::Chans,
}

impl TrackSend {
    pub fn new(to: TrackId) -> Self {
        TrackSend { flat_pan: false, to, level_db: 0.0, mode: SendMode::PostFader, pan: 0.0, mute: false, id: SendId(0), polarity: false, mono: false, signal: SendSignal::Audio, chans: Default::default() }
    }

    /// The left and right gain of its level and pan, negated when its polarity is flipped.
    pub fn gain(&self) -> [f32; 2] {
        if self.flat_pan {
            let gain = crate::mix::db_to_gain(self.level_db) * if self.polarity { -1.0 } else { 1.0 };
            return crate::strip::PanLaw::Flat.gains(self.pan).map(|g| g * gain)
        }
        crate::mix::signed_gain(self.level_db, self.pan, self.polarity)
    }

    /// Short names for what's unusual about it, beside the usual post-fader audio send.
    pub fn tags(&self) -> impl Iterator<Item = &'static str> {
        let signal = match self.signal {
            SendSignal::Audio => None,
            SendSignal::Midi => Some("MIDI"),
            SendSignal::Both => Some("+MIDI"),
        };
        let audio = self.signal.audio();
        [self.mode.tag().filter(|_| audio), (self.polarity && audio).then_some("Ø"), (self.mono && audio).then_some("mono"), signal].into_iter().flatten()
    }
}

/// A track's or the master's sound played straight to a device output pair on this machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct HwOut {
    /// 0 is outputs 1 and 2.
    pub pair: u16,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub level_db: f32,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// The track's channel pair it plays: 0 is channels 1 and 2.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub from: u8,
}

impl HwOut {
    pub fn new(pair: u16) -> Self {
        HwOut { pair, level_db: 0.0, pan: 0.0, mute: false, polarity: false, from: 0 }
    }

    /// The left and right gain it plays at: silent when muted.
    pub fn gain(&self) -> [f32; 2] {
        if self.mute { [0.0; 2] } else { crate::mix::signed_gain(self.level_db, self.pan, self.polarity) }
    }

    /// Keep output pairs in order, one entry each, with levels and pans in range.
    pub fn tidy(outs: &mut Vec<HwOut>) {
        outs.sort_by_key(|o| o.pair);
        outs.dedup_by_key(|o| o.pair);
        for o in outs {
            o.level_db = crate::mix::clamp_db(o.level_db);
            o.pan = crate::mix::clamp_pan(o.pan);
            o.from = o.from.min(crate::chans::MAX_PAIRS - 1);
        }
    }
}

/// A MIDI note. `start` and `length` are in beats from the start of its source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Note {
    pub start: f64,
    pub length: f64,
    pub pitch: u8,
    pub velocity: u8,
    /// Names the note for its per-note expression; 0 when it has none.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub id: u32,
    /// Kept in place but not played.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Its MIDI channel, 0 to 15.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub channel: u8,
}

/// A controller value at a beat from the start of its source. Controllers 0 to 127 are MIDI
/// CCs; [`Cc::PITCH_BEND`] is the pitch wheel, centered at 64.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Cc {
    pub beat: f64,
    pub controller: u8,
    pub value: u8,
    /// Its MIDI channel, 0 to 15.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub channel: u8,
    /// How the value gets to the next one of its lane, as REAPER's CC shapes: square holds
    /// it, the others glide there.
    #[serde(default = "Cc::square", skip_serializing_if = "Cc::is_square")]
    pub shape: crate::curve::Shape,
    /// How far a bezier shape bends, from -1 to 1.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tension: f32,
}

impl Default for Cc {
    fn default() -> Self {
        Cc { beat: 0.0, controller: 0, value: 0, channel: 0, shape: crate::curve::Shape::Square, tension: 0.0 }
    }
}

impl Cc {
    pub const MOD: u8 = 1;
    pub const VOLUME: u8 = 7;
    pub const EXPRESSION: u8 = 11;
    pub const SUSTAIN: u8 = 64;
    pub const PITCH_BEND: u8 = 128;

    pub fn new(beat: f64, controller: u8, value: u8) -> Cc {
        Cc { beat, controller, value, ..Cc::default() }
    }

    fn square() -> crate::curve::Shape {
        crate::curve::Shape::Square
    }

    fn is_square(s: &crate::curve::Shape) -> bool {
        *s == crate::curve::Shape::Square
    }

    /// The MIDI message this sends.
    pub fn message(&self) -> [u8; 3] {
        Cc::message_of(self.controller, self.value, self.channel)
    }

    /// The message a controller sends at `value` on `channel`.
    pub fn message_of(controller: u8, value: u8, channel: u8) -> [u8; 3] {
        let ch = channel & 0x0F;
        if controller == Cc::PITCH_BEND {
            let v = (value.min(127) as u16) << 7 | if value >= 64 { (value as u16 - 64) * 2 } else { 0 };
            [0xE0 | ch, (v & 0x7F) as u8, (v >> 7) as u8]
        } else {
            [0xB0 | ch, controller & 0x7F, value.min(127)]
        }
    }

    /// Reads a controller or pitch bend message.
    pub fn from_message(beat: f64, [status, a, b]: [u8; 3]) -> Option<Cc> {
        let channel = status & 0x0F;
        match status & 0xF0 {
            0xB0 => Some(Cc { channel, ..Cc::new(beat, a & 0x7F, b & 0x7F) }),
            0xE0 => Some(Cc { channel, ..Cc::new(beat, Cc::PITCH_BEND, b & 0x7F) }),
            _ => None,
        }
    }

    /// Whether `other` is in the same lane: the same controller on the same channel.
    pub fn same_lane(&self, other: &Cc) -> bool {
        self.controller == other.controller && self.channel == other.channel
    }

    /// The value a lane holds at `beat` from its events in time order, following each one's
    /// shape to the next, as a fraction of 127.
    pub fn lane_value(lane: &[Cc], beat: f64) -> Option<f64> {
        let first = lane.first()?;
        if beat <= first.beat {
            return Some(first.value as f64);
        }
        let i = lane.partition_point(|c| c.beat <= beat);
        let a = &lane[i - 1];
        let Some(b) = lane.get(i) else { return Some(a.value as f64) };
        let span = b.beat - a.beat;
        if span <= 0.0 || a.shape == crate::curve::Shape::Square {
            return Some(a.value as f64);
        }
        let u = a.shape.ease(a.tension as f64, (beat - a.beat) / span);
        Some(a.value as f64 + (b.value as f64 - a.value as f64) * u)
    }

    /// The values `cc[k]` sends on its way to the next event in its lane when its shape isn't
    /// square, each beat a value changes, as REAPER plays and exports CC shapes.
    pub fn glide(cc: &[Cc], k: usize) -> impl Iterator<Item = (f64, u8)> + '_ {
        let c = &cc[k];
        let next = (c.shape != crate::curve::Shape::Square).then(|| cc[k + 1..].iter().find(|n| n.same_lane(c))).flatten();
        let span = next.map_or(0.0, |n| n.beat - c.beat);
        let to = next.map_or(c.value, |n| n.value) as f64;
        let mut last = c.value;
        (1..).map(|s| s as f64 * CC_STEP).take_while(move |b| *b < span).filter_map(move |b| {
            let v = (c.value as f64 + (to - c.value as f64) * c.shape.ease(c.tension as f64, b / span)).round().clamp(0.0, 127.0) as u8;
            (v != last).then(|| {
                last = v;
                (c.beat + b, v)
            })
        })
    }
}

/// How often a CC glide is sampled, in beats.
pub const CC_STEP: f64 = 1.0 / 128.0;

/// A MIDI source's own tempo and time signature, used instead of the project's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SourceTempo {
    pub bpm: f64,
    #[serde(default = "four")]
    pub num: u32,
    #[serde(default = "four")]
    pub den: u32,
}

fn four() -> u32 {
    4
}

/// Which MIDI channels an item plays and where, as REAPER's MIDI item properties: only the
/// channels it lets through ("Only play channels"), each as it is or all moved onto one
/// ("Send as channel").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MidiChannel {
    /// The channels it plays, channel 1 in bit 0.
    #[serde(default = "every_channel", skip_serializing_if = "is_every_channel")]
    pub only: u16,
    /// Every event it plays moved onto this channel, 0 to 15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<u8>,
}

fn every_channel() -> u16 {
    u16::MAX
}

fn is_every_channel(m: &u16) -> bool {
    *m == u16::MAX
}

impl Default for MidiChannel {
    fn default() -> Self {
        MidiChannel::ALL
    }
}

impl MidiChannel {
    pub const ALL: MidiChannel = MidiChannel { only: u16::MAX, send: None };

    /// Only events on channel `c` (0 to 15), as they are.
    pub fn only(c: u8) -> Self {
        MidiChannel { only: 1 << (c & 0x0F), send: None }
    }

    /// Every event, moved onto channel `c` (0 to 15).
    pub fn force(c: u8) -> Self {
        MidiChannel { only: u16::MAX, send: Some(c & 0x0F) }
    }

    /// From REAPER's `FILTER` (the channels played, a bit each) and `OUTCH` (the channel
    /// sent on, from 1) lines of a MIDI source.
    pub fn from_rpp(filter: Option<i64>, send: Option<i64>) -> Self {
        MidiChannel { only: filter.map_or(u16::MAX, |f| (f & 0xFFFF) as u16), send: send.filter(|c| (1..=16).contains(c)).map(|c| (c - 1) as u8) }
    }

    /// The channel an event on `channel` plays on, or none when it's filtered out.
    pub fn map(self, channel: u8) -> Option<u8> {
        let c = channel & 0x0F;
        self.plays(c).then(|| self.send.map_or(c, |s| s & 0x0F))
    }

    pub fn plays(self, channel: u8) -> bool {
        self.only >> (channel & 0x0F) & 1 != 0
    }

    /// The channels played, with `channel` turned on or off.
    pub fn toggled(self, channel: u8) -> Self {
        MidiChannel { only: self.only ^ 1 << (channel & 0x0F), ..self }
    }

    pub fn label(self) -> String {
        let only = match self.only {
            u16::MAX => "All channels".to_string(),
            0 => "No channels".to_string(),
            m => format!("Channels {}", channel_list(m)),
        };
        match self.send {
            Some(c) => format!("{only}, sent on channel {}", c + 1),
            None => only,
        }
    }
}

/// Channels as REAPER's MIDI item properties write them, counted from 1: `1,3-5,16`.
pub fn channel_list(mask: u16) -> String {
    let mut out = String::new();
    let mut c = 0;
    while c < 16 {
        if mask >> c & 1 == 0 {
            c += 1;
            continue;
        }
        let from = c;
        while c + 1 < 16 && mask >> (c + 1) & 1 != 0 {
            c += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        if c > from {
            out.push_str(&format!("{}-{}", from + 1, c + 1));
        } else {
            out.push_str(&(from + 1).to_string());
        }
        c += 1;
    }
    out
}

/// Channels read from a list like `1,3-5,16`, or none when it names no channel from 1 to 16.
pub fn parse_channel_list(text: &str) -> Option<u16> {
    let mut mask = 0u16;
    for part in text.split([',', ' ']).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (a.trim().parse::<u8>().ok()?, b.trim().parse::<u8>().ok()?);
        if !(1..=16).contains(&a) || !(a..=16).contains(&b) {
            return None;
        }
        for c in a..=b {
            mask |= 1 << (c - 1);
        }
    }
    (mask != 0).then_some(mask)
}

/// Still pictures that can go on the timeline.
pub const IMAGE_EXTENSIONS: [&str; 9] = ["png", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff", "tga"];

pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Source {
    Audio {
        path: PathBuf,
        /// Plays only this stretch of the file, as REAPER's section source: looping repeats
        /// just this, and the item's offset counts from its start.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<Section>,
    },
    Midi {
        notes: Vec<Note>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cc: Vec<Cc>,
        /// Takes sharing a pool share their notes: editing one edits them all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pool: Option<u64>,
        /// Per-note expression, by the notes' ids.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        expression: Vec<crate::NoteExpression>,
        /// Lyrics, markers, cue points and other text events, in time order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        text: Vec<crate::midi_text::TextEvent>,
        /// Its own tempo and time signature when it ignores the project's, as REAPER's "ignore
        /// project tempo": its beats then pass at this tempo wherever it's placed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tempo: Option<SourceTempo>,
        /// How many beats long the source is, as REAPER's MIDI source length: a looped item
        /// repeats it this often. 0 until set, when it reaches the item's end.
        #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
        length: f64,
    },
    /// A still picture: it shows in the Video panel and renders, and makes no sound.
    Image {
        path: PathBuf,
    },
    /// Metronome clicks along the tempo map, as REAPER's click source.
    Click(crate::click::ClickSource),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TakePlayback {
    /// Source position at the untrimmed start, in timeline seconds.
    pub origin: f64,
    pub channels: ChannelMode,
    pub rate: f64,
    pub pitch: f64,
    pub preserve: bool,
    pub mode: crate::StretchMode,
    pub reversed: Option<f64>,
    pub stretch: Vec<crate::StretchMarker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Take {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<Box<TakePlayback>>,
    pub name: String,
    pub source: Source,
    /// The take's volume envelope in dB, by seconds of its source, so it stays with the sound
    /// as the item is trimmed, split or moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<crate::Curve>,
    /// Its pan envelope, from -1 (left) to 1 (right), kept as `volume` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<crate::Curve>,
    /// Its mute envelope: muted at 0.5 and above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<crate::Curve>,
    /// Its pitch envelope in semitones, on top of the item's pitch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<crate::Curve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<Box<crate::correction::Correction>>,
    /// Effects on the take's own sound, ahead of its track's: an instrument here plays a MIDI
    /// take's notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxSlot>,
    /// The oversampling of its whole effect chain, as REAPER 7's chain oversampling.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_oversample: crate::fx::Oversampling,
    /// How the chain's plugin delay is made up for, as REAPER's "Chain PDC mode".
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_pdc: crate::container::PdcMode,
    /// Marks inside the take, at seconds of its source, so they stay with its sound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<TakeMarker>,
    /// The take's own volume in dB, on top of the item's, as REAPER's take volume.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub gain_db: f32,
    /// The take's pan, from -1 (left) to 1 (right), as REAPER's take pan.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub balance: f32,
    /// Plays with its polarity flipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// REAPER's transient guides: where its hits are, in seconds of its source, sorted, drawn
    /// over the item without splitting or stretching it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<f64>,
    /// Its custom color, over its item's and track's, as REAPER's take color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
}

/// A mark inside a take, as REAPER's take markers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TakeMarker {
    /// Seconds into the take's source.
    pub at: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
}

/// One of a take's envelopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TakeEnv {
    Volume,
    Pan,
    Mute,
    Pitch,
}

impl TakeEnv {
    pub const ALL: [TakeEnv; 4] = [TakeEnv::Volume, TakeEnv::Pan, TakeEnv::Mute, TakeEnv::Pitch];

    pub fn label(self) -> &'static str {
        match self {
            TakeEnv::Volume => "Volume",
            TakeEnv::Pan => "Pan",
            TakeEnv::Mute => "Mute",
            TakeEnv::Pitch => "Pitch",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            TakeEnv::Volume => "volume",
            TakeEnv::Pan => "pan",
            TakeEnv::Mute => "mute",
            TakeEnv::Pitch => "pitch",
        }
    }

    /// The values it draws between, and the one a new envelope starts flat at.
    pub fn range(self) -> (f64, f64, f64) {
        match self {
            TakeEnv::Volume => (crate::automation::VOLUME_MIN, crate::mix::MAX_DB as f64, 0.0),
            TakeEnv::Pan => (-1.0, 1.0, 0.0),
            TakeEnv::Mute => (0.0, 1.0, 0.0),
            TakeEnv::Pitch => (-24.0, 24.0, 0.0),
        }
    }

    pub fn of(self, take: &Take) -> Option<&crate::Curve> {
        match self {
            TakeEnv::Volume => take.volume.as_ref(),
            TakeEnv::Pan => take.pan.as_ref(),
            TakeEnv::Mute => take.mute.as_ref(),
            TakeEnv::Pitch => take.pitch.as_ref(),
        }
    }

    pub fn of_mut(self, take: &mut Take) -> &mut Option<crate::Curve> {
        match self {
            TakeEnv::Volume => &mut take.volume,
            TakeEnv::Pan => &mut take.pan,
            TakeEnv::Mute => &mut take.mute,
            TakeEnv::Pitch => &mut take.pitch,
        }
    }
}

impl Take {
    pub fn midi(notes: Vec<Note>) -> Self {
        Take { playback: None, name: "MIDI".into(), source: Source::Midi { notes, cc: Vec::new(), pool: None, expression: Vec::new(), text: Vec::new(), tempo: None, length: 0.0 }, volume: None, pan: None, mute: None, pitch: None, correction: None, fx: Vec::new(), fx_oversample: Default::default(), fx_pdc: Default::default(), markers: Vec::new(), gain_db: 0.0, balance: 0.0, polarity: false, guides: Vec::new(), color: None }
    }

    pub fn audio(path: impl Into<PathBuf>) -> Self {
        Self::named(path.into(), |path| Source::Audio { path, section: None })
    }

    pub fn image(path: impl Into<PathBuf>) -> Self {
        Self::named(path.into(), |path| Source::Image { path })
    }

    /// A click source take, named as REAPER names one.
    pub fn click(source: crate::click::ClickSource) -> Self {
        Take { name: crate::click::NAME.into(), source: Source::Click(source), ..Take::midi(Vec::new()) }
    }

    /// A take of the file at `path`, named after it.
    fn named(path: PathBuf, source: impl FnOnce(PathBuf) -> Source) -> Self {
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Take { playback: None, name, source: source(path), volume: None, pan: None, mute: None, pitch: None, correction: None, fx: Vec::new(), fx_oversample: Default::default(), fx_pdc: Default::default(), markers: Vec::new(), gain_db: 0.0, balance: 0.0, polarity: false, guides: Vec::new(), color: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Item {
    #[serde(default)]
    pub id: ItemId,
    pub position: f64,
    pub length: f64,
    /// Seconds into the take where the item starts playing: into the source, or for stretched
    /// audio, along its stretched timeline.
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub fade_in: f64,
    /// Respect explicitly authored item fades, including a zero-length cut.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub exact_fades: bool,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_in_shape: FadeShape,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_out_shape: FadeShape,
    /// How far the fade in is bent from its shape, as REAPER's fade curvature: -1 to 1.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_in_curve: f32,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_out_curve: f32,
    pub takes: Vec<Take>,
    pub active_take: usize,
    pub muted: bool,
    /// Overrides the track color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
    /// What a tempo change does to it, or its track's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timebase: Option<crate::Timebase>,
    /// How fast the source plays outside stretch markers: 2 is twice as fast.
    #[serde(default = "crate::serde_util::one::<f64>", skip_serializing_if = "crate::serde_util::is_one")]
    pub rate: f64,
    /// Semitones the pitch moves by.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pitch: f64,
    /// Whether the pitch stays put when the rate changes; otherwise it moves with it, as on tape.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub preserve_pitch: bool,
    /// What stretches and pitch shifts it, as REAPER's take pitch shift mode.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub stretch_mode: crate::StretchMode,
    /// Moments of the source pinned to places along the stretched take, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretch: Vec<crate::StretchMarker>,
    /// Which of its source's channels it plays, and how.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub channels: ChannelMode,
    /// Which MIDI channel its notes and controllers play on.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub midi_channel: MidiChannel,
    /// Plays its source over again to the item's end, rather than stopping where it ends: an
    /// audio file (or its section), or a MIDI source every `length` beats.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looped: bool,
    /// Which of its track's fixed lanes it sits in, when the track has them.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub lane: u16,
    /// Plays its audio backwards: the source read back from this many seconds into it (the
    /// file's end when it's shorter), so `offset` counts from there towards the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed: Option<f64>,
    /// Can't be moved, trimmed or changed by editing until it's unlocked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Seconds from its start to the point that lands on the grid when it's moved.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub snap_offset: f64,
    /// Notes kept with the item.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// The item group it's in, as REAPER's: items sharing a group pick, move and trim
    /// together. 0 is none.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub group: u64,
}

/// The media pool's name for channels `a` and `b` of `path`.
pub fn channel_key(path: &std::path::Path, [a, b]: [usize; 2]) -> PathBuf {
    PathBuf::from(format!("{}#ch-{a}-{b}", path.display()))
}

/// A stretch of an audio file an item plays in place of all of it, as REAPER's section source.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Section {
    /// Seconds into the file where it starts.
    pub start: f64,
    /// How many seconds of the file it lasts.
    pub length: f64,
    /// Seconds over which its end crossfades into what comes before its start, so it repeats
    /// without a click.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade: f64,
}

impl Section {
    /// The crossfade REAPER gives a new section, 10 ms.
    pub const FADE: f64 = 0.01;
}

/// The media pool's name for `section` of `path`.
pub fn section_key(path: &std::path::Path, s: Section) -> PathBuf {
    PathBuf::from(format!("{}#sec-{}-{}-{}", path.display(), s.start, s.length, s.fade))
}

/// The name a media pool name takes a section of, and the section, if it's one.
pub fn split_section_key(key: &std::path::Path) -> (Cow<'_, Path>, Option<Section>) {
    let s = key.to_string_lossy();
    if let Some((path, rest)) = s.rsplit_once("#sec-") {
        let mut v = rest.splitn(3, '-').map(str::parse::<f64>);
        if let (Some(Ok(start)), Some(Ok(length)), Some(Ok(fade))) = (v.next(), v.next(), v.next()) {
            return (Cow::Owned(PathBuf::from(path)), Some(Section { start, length, fade }));
        }
    }
    (Cow::Borrowed(key), None)
}

/// The most passes of a looped source worked out, and the most events they make.
const MAX_PASSES: i64 = 4096;
const MAX_PASS_EVENTS: usize = 1_000_000;

/// The media pool's name for `path` read backwards from `end` seconds into it.
pub fn reverse_key(path: &std::path::Path, end: f64) -> PathBuf {
    PathBuf::from(format!("{}#rev-{end}", path.display()))
}

/// The name a media pool name reverses, and from how many seconds in, if it's reversed.
pub fn split_reverse_key(key: &std::path::Path) -> (Cow<'_, Path>, Option<f64>) {
    let s = key.to_string_lossy();
    if let Some((path, end)) = s.rsplit_once("#rev-")
        && let Ok(end) = end.parse::<f64>()
    {
        return (Cow::Owned(PathBuf::from(path)), Some(end));
    }
    (Cow::Borrowed(key), None)
}

/// The file a media pool name reads, and the channels it picks, if it picks them.
pub fn split_channel_key(key: &std::path::Path) -> (PathBuf, Option<[usize; 2]>) {
    let key = split_reverse_key(key).0;
    let key = split_section_key(&key).0.into_owned();
    let s = key.to_string_lossy();
    if let Some((path, rest)) = s.rsplit_once("#ch-")
        && let Some((a, b)) = rest.split_once('-')
        && let (Ok(a), Ok(b)) = (a.parse(), b.parse())
    {
        return (PathBuf::from(path), Some([a, b]));
    }
    (key.to_path_buf(), None)
}

/// Which channels of its source an item plays. A mono source plays the same either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMode {
    #[default]
    Normal,
    /// Left and right swapped.
    Reverse,
    /// Left and right mixed to one, on both sides.
    Mono,
    /// The left channel on both sides.
    Left,
    /// The right channel on both sides.
    Right,
    /// One channel of a multichannel source, counted from 0, on both sides.
    Channel(u16),
    /// Two channels of a multichannel source, from this one, as left and right.
    Pair(u16),
}

impl ChannelMode {
    pub const ALL: [ChannelMode; 5] = [ChannelMode::Normal, ChannelMode::Reverse, ChannelMode::Mono, ChannelMode::Left, ChannelMode::Right];

    pub fn label(self) -> Cow<'static, str> {
        match self {
            ChannelMode::Normal => "Stereo".into(),
            ChannelMode::Reverse => "Stereo, swapped".into(),
            ChannelMode::Mono => "Mono (left and right mixed)".into(),
            ChannelMode::Left => "Mono, left only".into(),
            ChannelMode::Right => "Mono, right only".into(),
            ChannelMode::Channel(n) => format!("Mono, channel {}", n + 1).into(),
            ChannelMode::Pair(n) => format!("Stereo, channels {}/{}", n + 1, n + 2).into(),
        }
    }

    /// The modes a source with `channels` channels offers.
    pub fn for_source(channels: usize) -> impl Iterator<Item = ChannelMode> {
        let singles = (2..channels).map(|n| ChannelMode::Channel(n as u16));
        let pairs = (2..channels.saturating_sub(1)).step_by(2).map(|n| ChannelMode::Pair(n as u16));
        Self::ALL.into_iter().chain(singles).chain(pairs)
    }

    /// Whether this mode plays one channel.
    pub fn is_mono(self) -> bool {
        matches!(self, ChannelMode::Mono | ChannelMode::Left | ChannelMode::Right | ChannelMode::Channel(_))
    }

    /// The source channels decoded as left and right, when they aren't the first two.
    pub fn picks(self) -> Option<[usize; 2]> {
        match self {
            ChannelMode::Channel(n) => Some([n as usize; 2]),
            ChannelMode::Pair(n) => Some([n as usize, n as usize + 1]),
            _ => None,
        }
    }

    /// A frame as this mode plays it.
    #[inline]
    pub fn apply(self, [l, r]: [f32; 2]) -> [f32; 2] {
        match self {
            ChannelMode::Normal | ChannelMode::Channel(_) | ChannelMode::Pair(_) => [l, r],
            ChannelMode::Reverse => [r, l],
            ChannelMode::Mono => {
                let m = (l + r) * 0.5;
                [m, m]
            }
            ChannelMode::Left => [l, l],
            ChannelMode::Right => [r, r],
        }
    }
}

/// How a fade's level moves from silence to full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum FadeShape {
    Linear,
    #[default]
    EqualPower,
    /// Most of the change near the silent end.
    Fast,
    /// Most of the change near the full end.
    Slow,
    SCurve,
    QuadraticIn,
    QuadraticOut,
    ReaperPower,
}

impl FadeShape {
    pub const ALL: [FadeShape; 8] = [FadeShape::Linear, FadeShape::EqualPower, FadeShape::Fast, FadeShape::Slow, FadeShape::SCurve, FadeShape::QuadraticIn, FadeShape::QuadraticOut, FadeShape::ReaperPower];

    /// The level `x` of the way from the silent end, both from 0 to 1.
    pub fn gain(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeShape::QuadraticIn => x * x,
            FadeShape::QuadraticOut => x * (2.0 - x),
            // REAPER's 1.1 curve. The fourth-degree polynomial has slope pi/2
            // at the silent end and levels off at unity.
            FadeShape::ReaperPower => {
                let k = 1.0 - std::f32::consts::FRAC_PI_4;
                let y = 1.0 - x;
                1.0 - y * y * (1.0 + k * (1.0 - y * y))
            }
            FadeShape::Linear => x,
            FadeShape::EqualPower => (x * std::f32::consts::FRAC_PI_2).sin(),
            FadeShape::Fast => 1.0 - (1.0 - x).powi(3),
            FadeShape::Slow => x * x * x,
            FadeShape::SCurve => x * x * (3.0 - 2.0 * x),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FadeShape::QuadraticIn => "Quadratic slow",
            FadeShape::QuadraticOut => "Quadratic fast",
            FadeShape::ReaperPower => "REAPER power",
            FadeShape::Linear => "Linear",
            FadeShape::EqualPower => "Equal power",
            FadeShape::Fast => "Fast",
            FadeShape::Slow => "Slow",
            FadeShape::SCurve => "S-curve",
        }
    }

    /// [`FadeShape::gain`] bent by `curve`, from -1 (rising late) to 1 (rising early).
    pub fn curved(self, x: f32, curve: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        self.gain(if curve == 0.0 { x } else { x.powf(4f32.powf(-curve.clamp(-1.0, 1.0))) })
    }

    pub fn id(self) -> &'static str {
        match self {
            FadeShape::QuadraticIn => "quadratic-slow",
            FadeShape::QuadraticOut => "quadratic-fast",
            FadeShape::ReaperPower => "reaper-power",
            FadeShape::Linear => "linear",
            FadeShape::EqualPower => "equal-power",
            FadeShape::Fast => "fast",
            FadeShape::Slow => "slow",
            FadeShape::SCurve => "s-curve",
        }
    }
}

/// A fade's shape and how far it's bent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fade {
    pub shape: FadeShape,
    pub curve: f32,
}

impl Fade {
    /// The level `x` of the way from the silent end, both from 0 to 1.
    #[inline]
    pub fn gain(self, x: f32) -> f32 {
        self.shape.curved(x, self.curve)
    }
}

impl Item {
    /// Its fade in and fade out, shapes and curves.
    pub fn fade_shapes(&self) -> [Fade; 2] {
        [Fade { shape: self.fade_in_shape, curve: self.fade_in_curve }, Fade { shape: self.fade_out_shape, curve: self.fade_out_curve }]
    }

    /// How the audio is stretched, unless it plays as it is or isn't audio.
    pub fn warp(&self) -> Option<crate::Warp> {
        self.audio_path()?;
        let bend = self.take().and_then(|t| t.pitch.as_ref()).filter(|c| !c.is_empty());
        if self.stretch.is_empty() && self.rate == 1.0 && self.pitch == 0.0 && bend.is_none() {
            return None;
        }
        let mut w = crate::Warp { mode: self.stretch_mode, ..crate::Warp::new(&self.stretch, self.rate, self.pitch, self.preserve_pitch) };
        if let Some(c) = bend {
            w.bend = crate::Curve { points: c.points.iter().map(|p| crate::Point { at: p.at / self.rate.max(1e-6), ..*p }).collect() };
        }
        (!w.is_identity()).then_some(w)
    }

    /// What the media pool decodes for this item and the engine plays: the audio file, or the
    /// channels of it that its channel mode picks, reversed when it plays backwards. Stretching
    /// happens as it plays.
    pub fn source_key(&self) -> Option<Cow<'_, Path>> {
        let path = self.audio_path()?;
        let picked = match self.channels.picks() {
            Some(p) => Cow::Owned(channel_key(path, p)),
            None => Cow::Borrowed(path),
        };
        let picked = match self.section() {
            Some(s) => Cow::Owned(section_key(&picked, s)),
            None => picked,
        };
        Some(match self.reversed {
            Some(end) => Cow::Owned(reverse_key(&picked, end)),
            None => picked,
        })
    }

    /// Play it backwards, or forwards again, keeping the same stretch of the source in it:
    /// `source_secs` is how long its source is.
    pub fn reverse(&mut self, source_secs: f64) {
        let span = self.length * self.rate;
        let end = match self.reversed.take() {
            Some(end) => end.min(source_secs),
            None => {
                self.reversed = Some(source_secs);
                source_secs
            }
        };
        self.offset = ((end - self.offset * self.rate - span) / self.rate).max(0.0);
        (self.fade_in, self.fade_out) = (self.fade_out, self.fade_in);
        (self.fade_in_shape, self.fade_out_shape) = (self.fade_out_shape, self.fade_in_shape);
        (self.fade_in_curve, self.fade_out_curve) = (self.fade_out_curve, self.fade_in_curve);
    }

    /// How long the stretched take is, given its source's length.
    pub fn take_secs(&self, source_secs: f64) -> f64 {
        self.warp().map_or(source_secs, |w| w.pos_at(source_secs))
    }

    /// Where on the timeline `pos` seconds along the stretched take falls.
    pub fn take_to_time(&self, pos: f64) -> f64 {
        self.position - self.offset + pos
    }

    pub fn time_to_take(&self, secs: f64) -> f64 {
        secs - self.position + self.offset
    }

    /// Where on the timeline the moment `at` seconds into its playing take's source falls.
    pub fn source_to_time(&self, at: f64) -> f64 {
        self.take_to_time(self.take_secs(at))
    }

    /// The moment of its playing take's source heard at `secs` on the timeline.
    pub fn time_to_source(&self, secs: f64) -> f64 {
        let pos = self.time_to_take(secs);
        self.warp().map_or(pos, |w| w.source_at(pos))
    }

    /// Set the rate, keeping the same stretch of the source in the item: its offset and
    /// length scale, and so do stretch markers' places.
    pub fn set_rate(&mut self, rate: f64) {
        let rate = rate.clamp(crate::stretch::MIN_RATE, crate::stretch::MAX_RATE);
        let k = self.rate / rate;
        if !k.is_finite() || k == 1.0 {
            return;
        }
        self.offset *= k;
        self.length *= k;
        self.fade_in *= k;
        self.fade_out *= k;
        for m in &mut self.stretch {
            m.pos *= k;
        }
        self.rate = rate;
    }

    /// Add a stretch marker `pos` seconds along the take, where the source plays now. The first
    /// one also pins the item's start and end, so moving it stretches the audio either side.
    pub fn add_stretch_marker(&mut self, pos: f64) -> bool {
        if self.audio_path().is_none() {
            return false;
        }
        let w = crate::Warp::new(&self.stretch, self.rate, self.pitch, self.preserve_pitch);
        let mut points = vec![pos];
        if self.stretch.is_empty() {
            points.extend([self.offset, self.offset + self.length]);
        }
        let before = self.stretch.len();
        for p in points {
            if self.stretch.iter().all(|m| (m.pos - p).abs() >= crate::stretch::MIN_GAP) {
                self.stretch.push(crate::StretchMarker::new(p, w.source_at(p)));
            }
        }
        self.stretch.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        self.stretch.len() > before
    }

    /// When something `qn` quarter notes into the item's MIDI, from its source's start, sounds.
    pub fn note_secs(&self, tempo: &crate::Tempo, qn: f64) -> f64 {
        self.note_clock(tempo).secs(qn)
    }

    /// How many quarter notes into the item's MIDI `secs` is.
    pub fn note_qn(&self, tempo: &crate::Tempo, secs: f64) -> f64 {
        self.note_clock(tempo).qn(secs)
    }

    /// Turns the item's MIDI beats to seconds and back, finding where its source starts once.
    pub fn note_clock<'a, T: crate::Timing>(&self, tempo: &'a T) -> NoteClock<'a, T> {
        let start = self.position - self.offset;
        NoteClock { tempo, origin: tempo.qn_at(start), start, bpm: self.source_tempo().map(|t| t.bpm).filter(|b| *b > 0.0) }
    }

    pub fn audio(path: impl Into<PathBuf>, position: f64, length: f64) -> Self {
        let path = path.into();
        Self { id: ItemId(0), timebase: None, channels: ChannelMode::Normal, midi_channel: MidiChannel::ALL, stretch_mode: crate::StretchMode::Signalsmith, position, length, offset: 0.0, gain_db: 0.0, exact_fades: false, fade_in: 0.0, fade_out: 0.0, fade_in_shape: FadeShape::default(), fade_out_shape: FadeShape::default(), fade_in_curve: 0.0, fade_out_curve: 0.0, takes: vec![Take::audio(path)], active_take: 0, muted: false, color: None, rate: 1.0, pitch: 0.0, preserve_pitch: true, stretch: Vec::new(), looped: false, lane: 0, reversed: None, locked: false, snap_offset: 0.0, notes: String::new(), group: 0 }
    }

    pub fn midi(position: f64, length: f64, notes: Vec<Note>) -> Self {
        Self { takes: vec![Take::midi(notes)], ..Self::audio("", position, length) }
    }

    pub fn image(path: impl Into<PathBuf>, position: f64, length: f64) -> Self {
        Self { takes: vec![Take::image(path)], ..Self::audio("", position, length) }
    }

    /// A click source item, looped as REAPER inserts one.
    pub fn click(position: f64, length: f64, source: crate::click::ClickSource) -> Self {
        Self { takes: vec![Take::click(source)], looped: true, ..Self::audio("", position, length) }
    }

    /// Its click source's settings, when it plays one.
    pub fn click_source(&self) -> Option<&crate::click::ClickSource> {
        match &self.take()?.source {
            Source::Click(c) => Some(c),
            _ => None,
        }
    }

    pub fn notes(&self) -> Option<&[Note]> {
        match &self.take()?.source {
            Source::Midi { notes, .. } => Some(notes),
            _ => None,
        }
    }

    pub fn notes_mut(&mut self) -> Option<&mut Vec<Note>> {
        self.midi_mut().map(|(n, _)| n)
    }

    pub fn cc(&self) -> &[Cc] {
        match self.take().map(|t| &t.source) {
            Some(Source::Midi { cc, .. }) => cc,
            _ => &[],
        }
    }

    /// The active take's text events: lyrics, markers and the rest.
    pub fn text(&self) -> &[crate::midi_text::TextEvent] {
        match self.take().map(|t| &t.source) {
            Some(Source::Midi { text, .. }) => text,
            _ => &[],
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut Vec<crate::midi_text::TextEvent>> {
        match &mut self.takes.get_mut(self.active_take)?.source {
            Source::Midi { text, .. } => Some(text),
            _ => None,
        }
    }

    /// The active take's own tempo, when it ignores the project's.
    /// Give the MIDI source a tempo of its own, or none to follow the project's.
    pub fn set_source_tempo(&mut self, to: Option<SourceTempo>) {
        if let Some(Source::Midi { tempo, .. }) = self.takes.get_mut(self.active_take).map(|t| &mut t.source) {
            *tempo = to;
        }
    }

    pub fn source_tempo(&self) -> Option<SourceTempo> {
        match self.take().map(|t| &t.source) {
            Some(Source::Midi { tempo, .. }) => *tempo,
            _ => None,
        }
    }

    /// The active take's per-note expression.
    pub fn expression(&self) -> &[crate::NoteExpression] {
        match self.take().map(|t| &t.source) {
            Some(Source::Midi { expression, .. }) => expression,
            _ => &[],
        }
    }

    /// The active take's notes and their expression, to change together.
    pub fn expression_mut(&mut self) -> Option<(&mut Vec<Note>, &mut Vec<crate::NoteExpression>)> {
        match &mut self.takes.get_mut(self.active_take)?.source {
            Source::Midi { notes, expression, .. } => Some((notes, expression)),
            _ => None,
        }
    }

    pub fn midi_mut(&mut self) -> Option<(&mut Vec<Note>, &mut Vec<Cc>)> {
        match &mut self.takes.get_mut(self.active_take)?.source {
            Source::Midi { notes, cc, .. } => Some((notes, cc)),
            _ => None,
        }
    }

    /// The pool the active take's MIDI is shared through.
    pub fn pool(&self) -> Option<u64> {
        match self.take().map(|t| &t.source) {
            Some(Source::Midi { pool, .. }) => *pool,
            _ => None,
        }
    }

    /// The playing take's volume envelope, with points moved to seconds on the timeline.
    pub fn volume_envelope(&self) -> Option<crate::Curve> {
        self.envelope(TakeEnv::Volume)
    }

    /// Give the playing take a volume envelope from points on the timeline, or none.
    pub fn set_volume_envelope(&mut self, envelope: Option<&crate::Curve>) {
        self.set_envelope(TakeEnv::Volume, envelope);
    }

    /// The playing take's envelope of this kind, with its points on the timeline.
    pub fn envelope(&self, kind: TakeEnv) -> Option<crate::Curve> {
        let v = kind.of(self.take()?)?;
        Some(crate::Curve { points: v.points.iter().map(|p| crate::Point { at: self.position + (p.at - self.offset) / self.rate.max(1e-6), ..*p }).collect() })
    }

    /// Give the playing take an envelope of this kind from points on the timeline, or none.
    pub fn set_envelope(&mut self, kind: TakeEnv, envelope: Option<&crate::Curve>) {
        let (position, offset, rate) = (self.position, self.offset, self.rate);
        let Some(take) = self.takes.get_mut(self.active_take) else { return };
        *kind.of_mut(take) = envelope.map(|c| crate::Curve { points: c.points.iter().map(|p| crate::Point { at: offset + (p.at - position) * rate, ..*p }).collect() });
    }

    /// The envelopes its playing take has.
    pub fn envelopes(&self) -> impl Iterator<Item = TakeEnv> + '_ {
        TakeEnv::ALL.into_iter().filter(|k| self.take().is_some_and(|t| k.of(t).is_some()))
    }

    /// How long one pass of a looped item's source lasts along its take, given the source's
    /// length, or `None` when it doesn't loop.
    pub fn loop_period(&self, source_secs: f64) -> Option<f64> {
        self.looped.then(|| self.take_secs(source_secs)).filter(|p| *p > 1e-6)
    }

    /// How many beats long its MIDI source is, once that's been set.
    pub fn midi_length(&self) -> Option<f64> {
        match &self.take()?.source {
            Source::Midi { length, .. } => (*length > 1e-9).then_some(*length),
            _ => None,
        }
    }

    /// Set how many beats long its playing take's MIDI source is.
    pub fn set_midi_length(&mut self, beats: f64) {
        if let Some(Source::Midi { length, .. }) = self.takes.get_mut(self.active_take).map(|t| &mut t.source) {
            *length = beats.max(0.0);
        }
    }

    /// How many beats long its MIDI source is: as set, or out to the item's end until then.
    pub fn midi_extent<T: crate::Timing>(&self, tempo: &T) -> f64 {
        self.midi_length().unwrap_or_else(|| self.note_clock(tempo).qn(self.end()).max(0.0))
    }

    /// The beats a pass of its MIDI lasts, when it loops its source.
    pub fn midi_loop(&self) -> Option<f64> {
        self.midi_length().filter(|_| self.looped)
    }

    /// Loop its source, or stop. A MIDI source without a length of its own takes the beats out
    /// to the item's end, so drawing the item longer repeats what it has, as in REAPER.
    pub fn set_looped<T: crate::Timing>(&mut self, on: bool, tempo: &T) {
        self.looped = on;
        self.settle_midi_length(tempo);
    }

    /// Give a looped MIDI source the length it plays at, if it hasn't one.
    fn settle_midi_length<T: crate::Timing>(&mut self, tempo: &T) {
        if self.looped && self.notes().is_some() && self.midi_length().is_none() {
            let beats = self.midi_extent(tempo);
            self.set_midi_length(beats);
        }
    }

    /// Each pass of its MIDI heard in it, as how many beats it's moved along from its source's
    /// start and how many it lasts: one pass, unmoved and endless, when it doesn't loop.
    pub fn midi_passes<T: crate::Timing>(&self, tempo: &T) -> impl Iterator<Item = (f64, f64)> + use<T> {
        let (ks, len) = match self.midi_loop() {
            Some(len) => {
                let clock = self.note_clock(tempo);
                let (a, b) = (clock.qn(self.position), clock.qn(self.end()));
                let first = (a / len + 1e-9).floor() as i64;
                (first..((b / len - 1e-9).ceil() as i64).clamp(first + 1, first + MAX_PASSES), len)
            }
            None => (0..1, f64::INFINITY),
        };
        ks.map(move |k| if len.is_finite() { (k as f64 * len, len) } else { (0.0, len) })
    }

    /// `list` as it sounds: each pass of a looped MIDI source gets those of its events in the
    /// source's length, moved along to it by `place`; otherwise it's as it is.
    fn passes_of<'a, E: Clone, T: crate::Timing>(&self, tempo: &T, list: &'a [E], beat: impl Fn(&E) -> f64, place: impl Fn(&E, f64, f64) -> E) -> Cow<'a, [E]> {
        if self.midi_loop().is_none() {
            return Cow::Borrowed(list);
        }
        let mut out = Vec::new();
        for (shift, len) in self.midi_passes(tempo).take(MAX_PASS_EVENTS / list.len().max(1)) {
            out.extend(list.iter().filter(|e| (0.0..len).contains(&beat(e))).map(|e| place(e, shift, len)));
        }
        Cow::Owned(out)
    }

    /// Its notes as they sound: a looped source's in every pass, each ended where its pass
    /// ends, as REAPER plays a looped MIDI item.
    pub fn played_notes<T: crate::Timing>(&self, tempo: &T) -> Cow<'_, [Note]> {
        self.passes_of(tempo, self.notes().unwrap_or(&[]), |n| n.start, |n, shift, len| Note { start: n.start + shift, length: n.length.min(len - n.start), ..*n })
    }

    /// Its controllers as they sound, every pass of a looped source.
    pub fn played_cc<T: crate::Timing>(&self, tempo: &T) -> Cow<'_, [Cc]> {
        self.passes_of(tempo, self.cc(), |c| c.beat, |c, shift, _| Cc { beat: c.beat + shift, ..*c })
    }

    /// Its text events as they sound, every pass of a looped source.
    pub fn played_text<T: crate::Timing>(&self, tempo: &T) -> Cow<'_, [crate::midi_text::TextEvent]> {
        self.passes_of(tempo, self.text(), |e| e.beat, |e, shift, _| crate::midi_text::TextEvent { beat: e.beat + shift, ..e.clone() })
    }

    /// Where on the timeline each repeat of its looped source starts inside it, where REAPER
    /// draws a notch: every `source_secs` along an audio take, every pass of MIDI.
    pub fn loop_points<T: crate::Timing>(&self, tempo: &T, source_secs: Option<f64>) -> Vec<f64> {
        let inside = |t: &f64| *t > self.position + 1e-6 && *t < self.end() - 1e-6;
        if self.notes().is_some() {
            if self.midi_loop().is_none() {
                return Vec::new();
            }
            let clock = self.note_clock(tempo);
            return self.midi_passes(tempo).map(|(shift, _)| clock.secs(shift)).filter(inside).collect();
        }
        let Some(p) = source_secs.and_then(|s| self.loop_period(s)) else { return Vec::new() };
        let start = self.position - self.offset;
        let first = (self.offset / p).floor() as i64 + 1;
        (first..first + MAX_PASSES).map(|k| start + k as f64 * p).take_while(|t| *t < self.end() - 1e-6).filter(inside).collect()
    }

    /// Where its source's content lies on the timeline when it doesn't loop: from the source's
    /// start to its end, `source_secs` along the take for audio, or its MIDI's length.
    pub fn source_span<T: crate::Timing>(&self, tempo: &T, source_secs: Option<f64>) -> Option<(f64, f64)> {
        let start = self.position - self.offset;
        if self.notes().is_some() {
            return Some((start, self.note_clock(tempo).secs(self.midi_extent(tempo))));
        }
        source_secs.map(|s| (start, start + self.take_secs(s)))
    }

    /// Move its start to `at`, keeping its end, as REAPER's edge drag does: a looped source's
    /// offset wraps back into its first pass, unlooped MIDI grows its source at the start to
    /// reach it (a pooled one starts later instead), and unlooped audio is silent before its
    /// source starts. `source_secs` is how long an audio source is.
    pub fn trim_start<T: crate::Timing>(&mut self, at: f64, tempo: &T, source_secs: Option<f64>) {
        self.settle_midi_length(tempo);
        let before = self.note_clock(tempo);
        let extent = self.notes().map(|_| self.midi_extent(tempo));
        let end = self.end();
        self.offset += at - self.position;
        self.position = at;
        self.length = (end - at).max(0.0);
        if let Some(mut extent) = extent {
            if let Some(len) = self.midi_loop() {
                let clock = self.note_clock(tempo);
                let passes = (clock.qn(self.position) / len + 1e-9).floor();
                if passes != 0.0 {
                    self.offset = self.position - clock.secs(passes * len);
                }
                return;
            }
            if self.offset < 0.0 && self.pool().is_none() {
                let grow = -before.qn(at);
                self.shift_midi(grow);
                self.offset = 0.0;
                extent += grow;
            }
            let reach = self.note_clock(tempo).qn(self.end());
            self.set_midi_length(extent.max(reach));
        } else if let Some(p) = source_secs.and_then(|s| self.loop_period(s)) {
            self.offset = self.offset.rem_euclid(p);
        }
    }

    /// Move its end to `at`, as REAPER's edge drag does: unlooped MIDI grows its source to
    /// reach it, and never shrinks it.
    pub fn trim_end<T: crate::Timing>(&mut self, at: f64, tempo: &T) {
        self.settle_midi_length(tempo);
        let extent = self.notes().map(|_| self.midi_extent(tempo));
        self.length = (at - self.position).max(0.0);
        if let Some(extent) = extent.filter(|_| !self.looped) {
            let reach = self.note_clock(tempo).qn(self.end());
            self.set_midi_length(extent.max(reach));
        }
    }

    /// Stretch it so the same stretch of its source fills it to `at`, from its start (or from
    /// its end, with `start`), by changing its rate: REAPER's stretch item edge drag.
    pub fn stretch_to(&mut self, start: bool, at: f64) {
        let end = self.end();
        let span = if start { end - at } else { at - self.position };
        if span <= 1e-6 || self.length <= 1e-9 || self.audio_path().is_none() {
            return;
        }
        self.set_rate(self.rate * self.length / span);
        if start {
            self.position = end - self.length;
        }
    }

    /// Move an edge of a MIDI item to `at`, keeping the other, with its events stretched to
    /// fill it as REAPER's Alt edge drag does: notes, controllers, text and a looped source's
    /// length all scale by as much, so every pass stays as it was against the item.
    pub fn stretch_midi_to<T: crate::Timing>(&mut self, start: bool, at: f64, tempo: &T) {
        let clock = self.note_clock(tempo);
        let (qa, qb) = (clock.qn(self.position), clock.qn(self.end()));
        let (from, to) = if start { (at, self.end()) } else { (self.position, at) };
        let span = clock.qn(to) - clock.qn(from);
        if span <= 1e-9 || qb - qa <= 1e-9 || self.notes().is_none() {
            return;
        }
        let k = span / (qb - qa);
        let origin = clock.secs(if start { qb } else { qa } * (1.0 - k));
        if let Some((notes, cc)) = self.midi_mut() {
            notes.iter_mut().for_each(|n| (n.start, n.length) = (n.start * k, n.length * k));
            cc.iter_mut().for_each(|c| c.beat *= k);
        }
        if let Some(text) = self.text_mut() {
            text.iter_mut().for_each(|e| e.beat *= k);
        }
        if let Some(len) = self.midi_length() {
            self.set_midi_length(len * k);
        }
        self.position = from;
        self.length = to - from;
        self.offset = from - origin;
    }

    /// Move its playing take's MIDI events `beats` later in their source.
    fn shift_midi(&mut self, beats: f64) {
        if let Some(Source::Midi { notes, cc, text, .. }) = self.takes.get_mut(self.active_take).map(|t| &mut t.source) {
            notes.iter_mut().for_each(|n| n.start += beats);
            cc.iter_mut().for_each(|c| c.beat += beats);
            text.iter_mut().for_each(|e| e.beat += beats);
        }
    }

    /// Give shared takes independent maps before editing a single pass.
    pub fn separate_take_playback(&mut self) {
        let origin = self.take().and_then(|t| t.playback.as_ref()).map_or(self.offset, |p| p.origin);
        for take in &mut self.takes {
            take.playback.get_or_insert_with(|| Box::new(TakePlayback {
                origin, channels: self.channels, rate: self.rate, pitch: self.pitch,
                preserve: self.preserve_pitch, mode: self.stretch_mode, reversed: self.reversed,
                stretch: self.stretch.clone(),
            }));
        }
    }

    /// Switch passes without losing the trim shared by the pieces of a comp.
    /// Older projects without per-take playback settings keep the item settings.
    pub fn select_take(&mut self, index: usize) {
        if index == self.active_take || index >= self.takes.len() { return }
        let trim = self.take().and_then(|t| t.playback.as_ref()).map_or(0.0, |p| self.offset - p.origin);
        if let Some(old) = self.takes.get_mut(self.active_take).and_then(|t| t.playback.as_mut()) {
            old.channels = self.channels;
            old.rate = self.rate;
            old.pitch = self.pitch;
            old.preserve = self.preserve_pitch;
            old.mode = self.stretch_mode;
            old.reversed = self.reversed;
            old.stretch.clone_from(&self.stretch);
        }
        self.active_take = index;
        if let Some(p) = &self.takes[index].playback {
            self.offset = p.origin + trim;
            self.channels = p.channels;
            self.rate = p.rate;
            self.pitch = p.pitch;
            self.preserve_pitch = p.preserve;
            self.stretch_mode = p.mode;
            self.reversed = p.reversed;
            self.stretch.clone_from(&p.stretch);
        }
    }

    /// Offset, channel choice and time map for the take lane being drawn.
    pub fn take_view(&self, index: usize) -> (f64, ChannelMode, Option<crate::Warp>) {
        if index != self.active_take && let Some(t) = self.takes.get(index) && let Some(p) = &t.playback {
            let trim = self.take().and_then(|t| t.playback.as_ref()).map_or(0.0, |p| self.offset - p.origin);
            let bend = t.pitch.as_ref().filter(|c| !c.is_empty());
            let warp = if p.stretch.is_empty() && p.rate == 1.0 && p.pitch == 0.0 && bend.is_none() {
                None
            } else {
                let mut w = crate::Warp { mode: p.mode, ..crate::Warp::new(&p.stretch, p.rate, p.pitch, p.preserve) };
                if let Some(c) = bend {
                    w.bend = crate::Curve { points: c.points.iter().map(|q| crate::Point { at: q.at / p.rate.max(1e-6), ..*q }).collect() };
                }
                (!w.is_identity()).then_some(w)
            };
            return (p.origin + trim, p.channels, warp)
        }
        (self.offset, self.channels, self.warp())
    }

    pub fn take(&self) -> Option<&Take> {
        self.takes.get(self.active_take)
    }

    /// The custom color it's drawn in: its playing take's, its own, then its track's `track`,
    /// as REAPER's take colors override item colors, which override track colors.
    /// [`Item::shown_color`] from only the colors `by` allows.
    pub fn tinted(&self, track: Option<Rgb>, by: crate::settings::TintBy) -> Option<Rgb> {
        self.take().and_then(|t| t.color).filter(|_| by.take).or(self.color.filter(|_| by.item)).or(track.filter(|_| by.track))
    }

    pub fn shown_color(&self, track: Option<Rgb>) -> Option<Rgb> {
        self.take().and_then(|t| t.color).or(self.color).or(track)
    }

    /// The gain it plays at: its volume and its playing take's, the take's polarity flipping it.
    pub fn play_gain(&self) -> f32 {
        let (db, flip) = self.take().map_or((0.0, false), |t| (t.gain_db, t.polarity));
        let g = crate::mix::db_to_gain(self.gain_db + db);
        if flip { -g } else { g }
    }

    /// The left and right gains its playing take's pan gives.
    pub fn play_balance(&self) -> [f32; 2] {
        match self.take().map_or(0.0, |t| t.balance) {
            0.0 => [1.0; 2],
            pan => crate::mix::pan_gains(pan),
        }
    }

    /// The stretch of its audio file its playing take plays, when it plays only a section.
    pub fn section(&self) -> Option<Section> {
        match &self.take()?.source {
            Source::Audio { section, .. } => *section,
            _ => None,
        }
    }

    /// Play only `to` of its playing take's audio file, or all of it.
    pub fn set_section(&mut self, to: Option<Section>) {
        if let Some(Source::Audio { section, .. }) = self.takes.get_mut(self.active_take).map(|t| &mut t.source) {
            *section = to.filter(|s| s.length > 1e-9).map(|s| Section { start: s.start.max(0.0), fade: s.fade.clamp(0.0, s.length), ..s });
        }
    }

    /// REAPER's "Loop section of audio item source": what it plays of its audio, `source_secs`
    /// long, becomes a section with REAPER's 10 ms crossfade, which its offset then starts at
    /// the beginning of; a reversed item reads its section back from the end, as REAPER's
    /// section reverse. A stretched item is left as it is.
    pub fn loop_section(&mut self, source_secs: f64) -> bool {
        if self.audio_path().is_none() || self.warp().is_some() {
            return false;
        }
        let base = self.section().map_or(0.0, |s| s.start);
        if let Some(end) = self.reversed {
            let top = end.min(source_secs) - self.offset * self.rate;
            let length = (self.length * self.rate).min(top);
            if length <= 1e-6 {
                return false;
            }
            self.set_section(Some(Section { start: base + top - length, length, fade: Section::FADE.min(length) }));
            (self.reversed, self.offset) = (Some(length), 0.0);
            return true;
        }
        let start = self.offset.clamp(0.0, source_secs);
        let length = self.length.min(source_secs - start);
        if length <= 1e-6 {
            return false;
        }
        self.set_section(Some(Section { start: base + start, length, fade: Section::FADE.min(length) }));
        self.offset = 0.0;
        true
    }

    /// Play its whole audio file again in place of a section, what it plays staying where it is.
    pub fn clear_section(&mut self) {
        let Some(c) = self.section() else { return };
        self.set_section(None);
        match self.reversed.as_mut() {
            Some(end) => *end += c.start,
            None => self.offset += c.start,
        }
    }

    /// Play section `to` of its audio file in place of the one it plays. A reversed item that
    /// read its section back from the end goes on doing so.
    pub fn change_section(&mut self, to: Section) {
        let old = self.section();
        self.set_section(Some(to));
        if let (Some(end), Some(new)) = (self.reversed, self.section()) {
            self.reversed = Some(if old.is_some_and(|o| end >= o.length - 1e-9) { new.length } else { end.min(new.length) });
        }
    }

    pub fn audio_path(&self) -> Option<&std::path::Path> {
        match &self.take()?.source {
            Source::Audio { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn image_path(&self) -> Option<&std::path::Path> {
        match &self.take()?.source {
            Source::Image { path } => Some(path),
            _ => None,
        }
    }

    pub fn end(&self) -> f64 {
        self.position + self.length
    }

    /// The parts of it outside `a..b`, and the part inside, split where it crosses them.
    ///
    /// ```
    /// let i = daw_core::Item::audio("a.wav", 0.0, 4.0);
    /// let (outside, inside) = i.cut(1.0, 3.0);
    /// assert_eq!(outside.iter().map(|o| (o.position, o.length)).collect::<Vec<_>>(), [(0.0, 1.0), (3.0, 1.0)]);
    /// assert_eq!(inside.map(|m| (m.position, m.length, m.offset)), Some((1.0, 2.0, 1.0)));
    /// ```
    pub fn cut(&self, a: f64, b: f64) -> (Vec<Item>, Option<Item>) {
        if self.end() <= a || self.position >= b {
            return (vec![self.clone()], None);
        }
        let mut outside = Vec::new();
        let mut rest = self.clone();
        if let Some((l, r)) = rest.split(a) {
            outside.push(l);
            rest = r;
        }
        if let Some((l, r)) = rest.split(b) {
            outside.push(r);
            rest = l;
        }
        (outside, Some(rest))
    }

    /// The two halves either side of `at`, if it falls inside. The fade in stays on the left
    /// and the fade out on the right.
    pub fn split(&self, at: f64) -> Option<(Item, Item)> {
        if !(self.position < at && at < self.end()) {
            return None;
        }
        let mut left = self.clone();
        left.length = at - self.position;
        left.fade_in = left.fade_in.min(left.length);
        left.fade_out = 0.0;
        let mut right = self.clone();
        right.id = ItemId(0);
        right.position = at;
        right.offset += at - self.position;
        right.length = self.end() - at;
        right.fade_in = 0.0;
        right.fade_out = right.fade_out.min(right.length);
        Some((left, right))
    }
}

/// An item's MIDI beats on the timeline, from [`Item::note_clock`].
#[derive(Debug)]
pub struct NoteClock<'a, T = crate::Tempo> {
    tempo: &'a T,
    /// The quarter note the item's source starts at.
    origin: f64,
    /// The second it starts at.
    start: f64,
    /// The source's own tempo, when it ignores the project's.
    bpm: Option<f64>,
}

impl<T> Clone for NoteClock<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for NoteClock<'_, T> {}

impl<T: crate::Timing> NoteClock<'_, T> {
    /// When something `qn` quarter notes into the item's MIDI sounds.
    pub fn secs(&self, qn: f64) -> f64 {
        match self.bpm {
            Some(bpm) => self.start + qn * 60.0 / bpm,
            None => self.tempo.secs_at(self.origin + qn),
        }
    }

    /// How many quarter notes into the item's MIDI `secs` is.
    pub fn qn(&self, secs: f64) -> f64 {
        match self.bpm {
            Some(bpm) => (secs - self.start) * bpm / 60.0,
            None => self.tempo.qn_at(secs) - self.origin,
        }
    }
}

/// An external MIDI port and channel, 0 to 15.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MidiOut {
    pub port: String,
    #[serde(default)]
    pub channel: u8,
}

/// What a track records and monitors, as REAPER's record input: device audio input `channel`
/// alone or with the next as a pair, MIDI, or nothing. The default is audio input 1 alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Input {
    None,
    Audio { channel: u16, stereo: bool },
    /// MIDI from the input port named `device` (every port when none), on `channel` 1 to 16
    /// (every channel at 0).
    Midi {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        #[serde(default)]
        channel: u8,
    },
}

impl Default for Input {
    fn default() -> Self {
        Input::Audio { channel: 0, stereo: false }
    }
}

/// How an armed track records, as REAPER's record modes: what comes in as new items, MIDI into
/// the MIDI items already there (added, or replacing what's there across the take, while notes
/// are held, or from the first note on), or nothing, only monitoring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordMode {
    #[default]
    Input,
    MidiOverdub,
    MidiReplace,
    MidiTouchReplace,
    MidiLatchReplace,
    Disabled,
}

impl RecordMode {
    pub fn into_midi(self) -> bool {
        matches!(self, RecordMode::MidiOverdub | RecordMode::MidiReplace | RecordMode::MidiTouchReplace | RecordMode::MidiLatchReplace)
    }
}

/// A MIDI input port's key in live MIDI: a hash of its name, never 0, which stands for
/// MIDI from the app itself.
pub fn midi_port_key(name: &str) -> u32 {
    let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    h.max(1)
}

/// Where a track plays straight to on this machine: device output pairs, as many as it likes.
/// Whether it plays through its folder or the master is [`Track::parent_send`], which is shared.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Output {
    /// Device output pairs it also plays straight to, after its fader, each with its own level.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<HwOut>,
}

impl Input {
    pub fn label(&self) -> String {
        match self {
            Input::None => "No input".into(),
            Input::Audio { channel, stereo: true } => format!("In {}/{}", channel + 1, channel + 2),
            Input::Audio { channel, .. } => format!("In {}", channel + 1),
            Input::Midi { device, channel } => {
                let device = device.as_deref().unwrap_or("All MIDI inputs");
                if *channel == 0 { format!("MIDI: {device}") } else { format!("MIDI: {device}, channel {channel}") }
            }
        }
    }

    /// The first device input channel and whether its pair comes too, for an audio input.
    pub fn audio(&self) -> Option<(usize, bool)> {
        match *self {
            Input::Audio { channel, stereo } => Some((channel as usize, stereo)),
            _ => None,
        }
    }

    pub fn is_midi(&self) -> bool {
        matches!(self, Input::Midi { .. })
    }

    /// The port key (0 for every port) and channel (0 for every channel) a MIDI input hears.
    pub fn midi_filter(&self) -> Option<(u32, u8)> {
        match self {
            Input::Midi { device, channel } => Some((device.as_deref().map_or(0, midi_port_key), *channel)),
            _ => None,
        }
    }

    /// Whether a MIDI input hears `status` from the port with `key` (0 from the app itself,
    /// heard by every MIDI input).
    pub fn hears_midi(&self, key: u32, status: u8) -> bool {
        self.midi_filter().is_some_and(|f| hears(f, key, status))
    }
}

/// Whether a MIDI input filter `(port, channel)` as [`Input::midi_filter`] gives hears `status`
/// from the port with `key`.
pub fn hears((port, channel): (u32, u8), key: u32, status: u8) -> bool {
    (key == 0 || port == 0 || port == key) && (channel == 0 || status >= 0xF0 || (status & 0x0F) + 1 == channel)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    /// Its custom color, or none to draw in the theme's, as REAPER's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
    /// A direct color choice on a nested track survives folder recoloring.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub color_override: bool,
    pub volume_db: f32,
    pub pan: f32,
    /// A mono track mixes its items and input to one channel before its effects, so its pan
    /// places them; a stereo track's pan balances its two sides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    pub mute: bool,
    /// Silent for this person only, in a shared session; the shared mute is `mute`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listen_mute: bool,
    pub solo: bool,
    pub armed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<crate::settings::TimingProfile>,
    /// Show each item's takes stacked, for comping.
    #[serde(default)]
    pub lanes: bool,
    /// Sends the track's MIDI to an external port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_out: Option<MidiOut>,
    /// Hear the input through the track while armed.
    #[serde(default)]
    pub monitor: bool,
    #[serde(default)]
    pub input: Input,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub record_mode: RecordMode,
    pub parent: Option<TrackId>,
    pub collapsed: bool,
    pub items: Vec<Item>,
    pub fx: Vec<FxSlot>,
    pub sends: Vec<TrackSend>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Vec<crate::automation::Lane>,
    /// Show the automation lanes under the track.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_automation: bool,
    /// How tall the track's row is in the arrange view, in points, or the default height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Where the track plays on this machine.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub output: Output,
    /// One of a plugin's extra output pairs, played on this track beside its own sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_out: Option<PluginOut>,
    /// What moving the track's controls does to its automation while it plays.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub auto_mode: crate::automation::Mode,
    /// The render that plays in place of the items, instrument and effects, while frozen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<crate::freeze::Frozen>,
    /// The groups it's in and how.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<crate::group::Membership>,
    /// Soloed, it's heard alone, without its sends or what sends to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_plain: bool,
    /// Heard as if soloed when another track is soloed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_defeat: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_in_mixer: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_in_arrange: bool,
    /// A folder whose tracks the mixer leaves out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixer_collapsed: bool,
    /// Flip the polarity after the fader and pan, ahead of the post-fader sends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan_mode: crate::strip::PanMode,
    /// Stereo width in the stereo pan mode, from -1 (sides swapped) through 0 (mono) to 1.
    #[serde(default = "crate::serde_util::one::<f32>", skip_serializing_if = "crate::serde_util::is_one")]
    pub width: f32,
    /// Where each side sits in the dual pan mode: left, then right.
    #[serde(default = "full_spread", skip_serializing_if = "is_full_spread")]
    pub dual_pan: [f32; 2],
    /// The track's own pan law, or the project's with `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_law: Option<crate::strip::PanLaw>,
    /// Play through its folder, or the master when it has none.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub parent_send: bool,
    /// How this person's meter of the track reads.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub meter: crate::strip::Metering,
    /// How many channels it carries: even, from 2 to [`crate::chans::MAX_CHANNELS`].
    #[serde(default = "crate::chans::stereo", skip_serializing_if = "crate::chans::is_stereo")]
    pub channels: u8,
    /// The pair it plays into its folder from, and the folder's pair it lands on. The master
    /// takes only 1/2.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub parent_chans: crate::chans::Chans,
    /// What a tempo change does to its items and automation, or the project's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timebase: Option<crate::Timebase>,
    /// Its items sit in fixed lanes, as REAPER 7's, and only the lanes that play are heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_lanes: Option<FixedLanes>,
    /// Seconds its items and MIDI play early (below 0) or late, as REAPER's track playback
    /// offset. Automation stays where it is.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub play_offset: f64,
    /// Notes kept with the track.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Effects on what it records and monitors, ahead of everything else, as REAPER's input FX.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_fx: Vec<FxSlot>,
    /// The oversampling of its whole effect chain, as REAPER 7's chain oversampling: the sound
    /// goes up once before the first effect and comes down once after the last.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_oversample: crate::fx::Oversampling,
    /// The oversampling of its whole input effect chain.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub input_fx_oversample: crate::fx::Oversampling,
    /// Bypass the whole chain independently of each insert's bypass switch.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_bypass: bool,
    /// How the chain's plugin delay is made up for, as REAPER's "Chain PDC mode".
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_pdc: crate::container::PdcMode,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub input_fx_pdc: crate::container::PdcMode,
    /// A gap this many points tall above the track in the arrange view, and a narrow one
    /// before it in the mixer, as REAPER 7's visual spacers. It moves with the track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacer: Option<f32>,
    /// Names for its MIDI notes, shown on the piano roll's keys, as REAPER's note names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_names: Vec<crate::note_names::NoteName>,
    /// The MIDI editor's rows in its custom note row view, bottom up, as REAPER's
    /// `CUSTOM_NOTE_ORDER`. Empty, the view shows every row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_order: Vec<u8>,
}

/// A spacer's height when it's put in, as REAPER's 16 pixels.
pub const SPACER_H: f32 = 16.0;
/// The least and most a spacer is tall.
pub const MIN_SPACER_H: f32 = 4.0;
pub const MAX_SPACER_H: f32 = 200.0;

/// A track's fixed lanes, top first. Each item sits in one by its `lane`; lanes hold takes or
/// alternatives to comp between, and only those that play are heard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FixedLanes {
    pub lanes: Vec<FixedLane>,
    /// While several lanes play, an item on a later lane silences what earlier lanes hold
    /// under it, crossfading through its fades, as REAPER's "media items in higher numbered
    /// lanes mask playback of lower lanes".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
    /// What recording over items already on the track does.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub record: LaneRecord,
    /// The lane every recording goes into, whatever `record` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_into: Option<u16>,
    /// A recording that needs a lane takes a new one at the bottom, rather than the first
    /// lane with room for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_bottom: bool,
    /// The lane comps are made on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comp_lane: Option<u16>,
    /// The comp lane's areas, in time order: which lane each span of it came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comp: Vec<CompArea>,
    /// Lanes at the bottom left empty by an edit go, as REAPER's "auto-remove empty lanes at
    /// bottom".
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub auto_remove: bool,
    /// A new recording is comped onto the comp lane while there is one, unless REAPER's "do
    /// not auto-comp new recording" turns this off.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub auto_comp: bool,
    /// Each lane is as tall as the track would be (REAPER's big lanes), rather than the lanes
    /// sharing its height.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub big: bool,
    /// The lanes' play buttons are hidden.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_buttons: bool,
}

impl Default for FixedLanes {
    fn default() -> Self {
        FixedLanes { lanes: Vec::new(), mask: false, record: LaneRecord::default(), record_into: None, at_bottom: false, comp_lane: None, comp: Vec::new(), auto_remove: true, auto_comp: true, big: true, hide_buttons: false }
    }
}

/// What recording over items already on a fixed lane track does, as REAPER's "new recording
/// that overlaps existing media items".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LaneRecord {
    /// Each pass takes a lane of its own, which plays alone.
    #[default]
    Lanes,
    /// Each pass takes a lane of its own, which plays with the lanes already playing.
    Layers,
    /// No new lanes: it records into the first lane that plays.
    Keep,
}

impl LaneRecord {
    pub const ALL: [LaneRecord; 3] = [LaneRecord::Lanes, LaneRecord::Layers, LaneRecord::Keep];

    pub fn label(self) -> &'static str {
        match self {
            LaneRecord::Lanes => "Recording adds lanes (new lanes play alone)",
            LaneRecord::Layers => "Recording adds lanes in layers (new lanes play along)",
            LaneRecord::Keep => "Recording doesn't add lanes",
        }
    }
}

/// A span of the comp lane copied from another lane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CompArea {
    pub start: f64,
    pub end: f64,
    /// The lane it was copied from.
    pub lane: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FixedLane {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub plays: bool,
}

impl Default for FixedLane {
    fn default() -> Self {
        FixedLane { name: String::new(), plays: true }
    }
}

/// The most fixed lanes a track has.
pub const MAX_FIXED_LANES: usize = 64;

impl FixedLanes {
    /// `n` lanes, every one playing.
    pub fn new(n: usize) -> Self {
        FixedLanes { lanes: (0..n.clamp(1, MAX_FIXED_LANES)).map(|_| FixedLane::default()).collect(), ..FixedLanes::default() }
    }

    pub fn plays(&self, lane: u16) -> bool {
        self.lanes.get(lane as usize).is_some_and(|l| l.plays)
    }

    /// Play lane `k` alone.
    pub fn solo(&mut self, k: usize) {
        for (j, l) in self.lanes.iter_mut().enumerate() {
            l.plays = j == k;
        }
    }

    /// Lane `k`'s name: its own, or its number.
    pub fn name(&self, k: usize) -> Cow<'_, str> {
        match self.lanes.get(k).map(|l| l.name.as_str()).filter(|n| !n.is_empty()) {
            Some(n) => n.into(),
            None => (k + 1).to_string().into(),
        }
    }
}

impl Track {
    /// Whether `item` is heard: it isn't muted, and its lane plays when the track has fixed lanes.
    pub fn plays(&self, item: &Item) -> bool {
        !item.muted && self.fixed_lanes.as_ref().is_none_or(|f| f.plays(item.lane))
    }

    /// Whether two of its items share a lane, as every item does without fixed lanes.
    pub fn same_lane(&self, a: &Item, b: &Item) -> bool {
        self.fixed_lanes.is_none() || a.lane == b.lane
    }

    /// Its items once the span `a..b` of lane `from` is copied onto lane `to`, over what that
    /// lane held there: how a comp is made from takes on fixed lanes.
    pub fn comped(&self, from: u16, to: u16, span: (f64, f64)) -> Vec<Item> {
        comped(&self.items, from, to, span)
    }
}

/// `items` once the span `a..b` of lane `from` is copied onto lane `to`, over what that lane
/// held there.
pub fn comped(items: &[Item], from: u16, to: u16, (a, b): (f64, f64)) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len() + 2);
    for i in items {
        if i.lane == to {
            out.extend(i.cut(a, b).0);
            continue;
        }
        out.push(i.clone());
        if i.lane == from
            && let Some(mut c) = i.cut(a, b).1
        {
            c.id = ItemId(0);
            c.lane = to;
            out.push(c);
        }
    }
    out
}

fn full_spread() -> [f32; 2] {
    [-1.0, 1.0]
}

fn is_full_spread(p: &[f32; 2]) -> bool {
    *p == full_spread()
}

impl Track {
    /// The fades item `index` plays with: its own, lengthened to cross any item that overlaps
    /// its start or end. An item wholly inside another doesn't cross it.
    pub fn fades(&self, index: usize) -> (f64, f64) {
        let Some(i) = self.items.get(index) else { return (0.0, 0.0) };
        let (mut fi, mut fo) = (i.fade_in, i.fade_out);
        for (k, j) in self.items.iter().enumerate() {
            if k == index || !self.plays(j) || !self.plays(i) || !self.same_lane(i, j) {
                continue;
            }
            if j.position < i.position && i.position < j.end() && j.end() < i.end() {
                fi = fi.max(j.end() - i.position);
            }
            if i.position < j.position && j.position < i.end() && i.end() < j.end() {
                fo = fo.max(i.end() - j.position);
            }
        }
        fit_fades(i.length, (fi, fo))
    }

    /// The item crossing item `index`'s end (or its start, `out` false) on its lane: one that
    /// starts inside it and ends after it (or starts before it and ends inside it), the one
    /// overlapping it most. Its fade in and `index`'s fade out (or the other way round) are a
    /// crossfade.
    pub fn crossfade_partner(&self, index: usize, out: bool) -> Option<usize> {
        let i = self.items.get(index)?;
        let crosses = |j: &Item| if out { i.position < j.position && j.position < i.end() && i.end() < j.end() } else { j.position < i.position && i.position < j.end() && j.end() < i.end() };
        let overlap = |j: &Item| if out { i.end() - j.position } else { j.end() - i.position };
        self.items.iter().enumerate().filter(|&(k, j)| k != index && self.same_lane(i, j) && crosses(j)).max_by(|a, b| overlap(a.1).total_cmp(&overlap(b.1))).map(|(k, _)| k)
    }

    /// The fades every item plays with, by index: [`Track::fades_all`] when overlaps
    /// crossfade, otherwise each item's own.
    pub fn fades_with(&self, crossfade: bool) -> Vec<(f64, f64)> {
        if crossfade { self.fades_all() } else { self.items.iter().map(|i| fit_fades(i.length, (i.fade_in, i.fade_out))).collect() }
    }

    /// [`Track::fades`] for every item, by index, in one sweep along the track.
    pub fn fades_all(&self) -> Vec<(f64, f64)> {
        let items = &self.items;
        let mut out: Vec<(f64, f64)> = items.iter().map(|i| (i.fade_in, i.fade_out)).collect();
        let mut order: Vec<usize> = (0..items.len()).filter(|&k| self.plays(&items[k])).collect();
        order.sort_by(|&a, &b| items[a].position.total_cmp(&items[b].position));
        let mut open: Vec<usize> = Vec::new();
        for (n, &k) in order.iter().enumerate() {
            let i = &items[k];
            open.retain(|&j| i.position < items[j].end());
            for j in open.iter().map(|&j| &items[j]) {
                if j.position < i.position && j.end() < i.end() && self.same_lane(i, j) {
                    out[k].0 = out[k].0.max(j.end() - i.position);
                }
            }
            for j in order[n + 1..].iter().map(|&j| &items[j]).take_while(|j| j.position < i.end()) {
                if i.position < j.position && i.end() < j.end() && self.same_lane(i, j) {
                    out[k].1 = out[k].1.max(i.end() - j.position);
                }
            }
            open.push(k);
        }
        for (f, i) in out.iter_mut().zip(items) {
            *f = fit_fades(i.length, *f);
        }
        out
    }

    /// How many channel pairs it carries.
    pub fn pairs(&self) -> u8 {
        crate::chans::clamp_channels(self.channels) / 2
    }

    pub fn send(&self, id: SendId) -> Option<&TrackSend> {
        self.sends.iter().find(|s| s.id == id)
    }

    /// A copy without its items, effects or automation, for building a changed track without
    /// cloning what's replaced.
    pub fn shell(&self) -> Track {
        let Track { id, name, color, color_override, volume_db, pan, mono, mute, listen_mute, solo, armed, timing, lanes, midi_out, monitor, input, record_mode, parent, collapsed, items: _, fx: _, sends, automation: _, show_automation, height, output, plugin_out, auto_mode, frozen, groups, solo_plain, solo_defeat, hide_in_mixer, hide_in_arrange, mixer_collapsed, polarity, pan_mode, width, dual_pan, pan_law, parent_send, meter, channels, parent_chans, timebase, fixed_lanes, play_offset, notes, input_fx, fx_oversample, input_fx_oversample, fx_bypass, fx_pdc, input_fx_pdc, spacer, note_names, note_order } = self;
        Track {
            id: *id,
            name: name.clone(),
            color: *color,
            color_override: *color_override,
            volume_db: *volume_db,
            pan: *pan,
            mono: *mono,
            mute: *mute,
            listen_mute: *listen_mute,
            solo: *solo,
            armed: *armed,
            timing: *timing,
            lanes: *lanes,
            midi_out: midi_out.clone(),
            monitor: *monitor,
            input: input.clone(),
            record_mode: *record_mode,
            parent: *parent,
            collapsed: *collapsed,
            items: Vec::new(),
            fx: Vec::new(),
            sends: sends.clone(),
            automation: Vec::new(),
            show_automation: *show_automation,
            height: *height,
            output: output.clone(),
            plugin_out: *plugin_out,
            auto_mode: *auto_mode,
            frozen: frozen.clone(),
            groups: groups.clone(),
            solo_plain: *solo_plain,
            solo_defeat: *solo_defeat,
            hide_in_mixer: *hide_in_mixer,
            hide_in_arrange: *hide_in_arrange,
            mixer_collapsed: *mixer_collapsed,
            polarity: *polarity,
            pan_mode: *pan_mode,
            width: *width,
            dual_pan: *dual_pan,
            pan_law: *pan_law,
            parent_send: *parent_send,
            meter: *meter,
            channels: *channels,
            parent_chans: *parent_chans,
            timebase: *timebase,
            fixed_lanes: fixed_lanes.clone(),
            play_offset: *play_offset,
            notes: notes.clone(),
            input_fx: input_fx.clone(),
            fx_oversample: *fx_oversample,
            input_fx_oversample: *input_fx_oversample,
            fx_bypass: *fx_bypass,
            fx_pdc: *fx_pdc,
            input_fx_pdc: *input_fx_pdc,
            spacer: *spacer,
            note_names: note_names.clone(),
            note_order: note_order.clone(),
        }
    }

    /// The track's gain stage, with `law` when it has none of its own.
    pub fn stage(&self, law: crate::strip::PanLaw) -> crate::strip::Stage {
        crate::strip::Stage { db: self.volume_db, pan: self.pan, balance_trim: 0.0, width: self.width, dual: self.dual_pan, mode: self.pan_mode, law: self.pan_law.unwrap_or(law), polarity: self.polarity }
    }

    pub fn new(id: TrackId, name: impl Into<String>, color: Option<Rgb>) -> Self {
        Self {
            id,
            name: name.into(),
            color,
            color_override: false,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            listen_mute: false,
            mono: false,
            solo: false,
            armed: false,
            timing: None,
            lanes: false,
            midi_out: None,
            monitor: false,
            input: Input::default(),
            record_mode: RecordMode::default(),
            parent: None,
            collapsed: false,
            items: Vec::new(),
            fx: Vec::new(),
            sends: Vec::new(),
            automation: Vec::new(),
            show_automation: false,
            height: None,
            auto_mode: Default::default(),
            frozen: None,
            output: Output::default(),
            plugin_out: None,
            groups: Vec::new(),
            solo_plain: false,
            solo_defeat: false,
            hide_in_mixer: false,
            hide_in_arrange: false,
            mixer_collapsed: false,
            polarity: false,
            pan_mode: crate::strip::PanMode::ModernBalance,
            width: 1.0,
            dual_pan: full_spread(),
            pan_law: None,
            parent_send: true,
            meter: Default::default(),
            channels: crate::chans::STEREO,
            parent_chans: Default::default(),
            timebase: None,
            fixed_lanes: None,
            play_offset: 0.0,
            notes: String::new(),
            input_fx: Vec::new(),
            fx_oversample: Default::default(),
            input_fx_oversample: Default::default(),
            fx_bypass: false,
            fx_pdc: Default::default(),
            input_fx_pdc: Default::default(),
            spacer: None,
            note_names: Vec::new(),
            note_order: Vec::new(),
        }
    }
}

/// Fades shortened in proportion when together they're longer than the item.
pub(crate) fn fit_fades(length: f64, (fi, fo): (f64, f64)) -> (f64, f64) {
    let total = fi + fo;
    if total > length && total > 0.0 {
        let k = length / total;
        (fi * k, fo * k)
    } else {
        (fi, fo)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Master {
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan_law: crate::strip::PanLaw,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan_mode: crate::strip::PanMode,
    pub volume_db: f32,
    pub pan: f32,
    pub fx: Vec<FxSlot>,
    /// The device output pairs the master plays to on this machine, each with its own level.
    #[serde(default = "first_pair")]
    pub outputs: Vec<HwOut>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    /// How this person hears the master: in stereo or folded to mono.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub mono: crate::strip::MonoMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    /// Lanes moving the master's volume, pan and mute.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Vec<crate::automation::Lane>,
    /// What moving the master's controls while it plays does to its automation.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub auto_mode: crate::automation::Mode,
    /// This person sees the master's automation lanes under its row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_automation: bool,
    /// This person keeps the master out of the arrange view's track panel, as REAPER's
    /// `MASTERTRACKVIEW` with its first field 0.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_in_arrange: bool,
    /// This person keeps the master's strip out of the mixer, as REAPER's `MIXERUIFLAGS` 256.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_in_mixer: bool,
    /// How many channels it carries, as REAPER's `MASTER_NCH`: even, from 2 to
    /// [`crate::chans::MAX_CHANNELS`]. Tracks with no folder land on its pairs by their
    /// `parent_chans`, and its plugins, meters, outputs and renders take every one.
    #[serde(default = "crate::chans::stereo", skip_serializing_if = "crate::chans::is_stereo")]
    pub channels: u8,
    /// The oversampling of its whole effect chain, as REAPER 7's chain oversampling.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_oversample: crate::fx::Oversampling,
    /// Bypass the whole chain independently of each insert's bypass switch.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_bypass: bool,
    /// How the chain's plugin delay is made up for, as REAPER's "Chain PDC mode".
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fx_pdc: crate::container::PdcMode,
}

impl Master {
    /// The master's gain stage, balanced with the center at unity whatever the tracks' law,
    /// then its mono mode and mute.
    pub fn strip(&self) -> crate::strip::MasterStage {
        let stage = crate::strip::Stage { mode: self.pan_mode, law: self.pan_law, db: self.volume_db, pan: self.pan, polarity: self.polarity, ..Default::default() };
        crate::strip::MasterStage { stage, mono: self.mono, mute: self.mute }
    }

    /// How many channel pairs it carries.
    pub fn pairs(&self) -> u8 {
        crate::chans::clamp_channels(self.channels) / 2
    }
}

fn first_pair() -> Vec<HwOut> {
    vec![HwOut::new(0)]
}

impl Default for Master {
    fn default() -> Self {
        Master { pan_mode: Default::default(), pan_law: Default::default(), volume_db: 0.0, pan: 0.0, fx: Vec::new(), outputs: first_pair(), mute: false, mono: Default::default(), polarity: false, automation: Vec::new(), auto_mode: Default::default(), show_automation: false, hide_in_arrange: false, hide_in_mixer: false, channels: crate::chans::STEREO, fx_oversample: Default::default(), fx_bypass: false, fx_pdc: Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Region {
    pub name: String,
    pub start: f64,
    pub end: f64,
    /// Its custom color, or none for the theme's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
    /// Its row of the region render matrix.
    #[serde(flatten)]
    pub matrix: RenderRow,
}

/// A row of the region render matrix: a region's, or the entire project's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RenderRow {
    /// What it renders: the master mix, tracks, or both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub render: Vec<RenderTarget>,
    /// The channel count a matrix cell forces its file to, as REAPER's number in a cell: 1 for
    /// mono, 2, 4, 6 and so on. What isn't listed takes the render's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub render_channels: Vec<(RenderTarget, u16)>,
}

impl RenderRow {
    /// Tick or untick `target`.
    pub fn toggle(&mut self, target: RenderTarget) {
        match self.render.iter().position(|t| *t == target) {
            Some(i) => {
                self.render.remove(i);
            }
            None => {
                self.render.push(target);
                self.render.sort();
            }
        }
    }

    /// The channels the matrix forces `target`'s file to here, if it does.
    pub fn channels(&self, target: RenderTarget) -> Option<u16> {
        self.render_channels.iter().find(|(t, _)| *t == target).map(|&(_, c)| c).filter(|&c| c > 0)
    }

    /// Force `target`'s file to `channels`, or with none, to the render's own.
    pub fn set_channels(&mut self, target: RenderTarget, channels: Option<u16>) {
        self.render_channels.retain(|(t, _)| *t != target);
        if let Some(c) = channels.filter(|&c| c > 0) {
            self.render_channels.push((target, c));
            self.render_channels.sort();
        }
    }
}

/// Something the region render matrix can render for a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderTarget {
    Master,
    Track(TrackId),
}

/// A plugin's extra output pair: the track and effect slot it's on, and which pair, 1 being the
/// plugin's outputs 3 and 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PluginOut {
    pub track: TrackId,
    pub fx: u32,
    pub pair: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Marker {
    pub position: f64,
    #[serde(default)]
    pub name: String,
    /// Which of the ruler's marker lanes it sits in, from the top, as REAPER 7's ruler lanes.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub lane: u16,
    /// Its custom color, or none for the theme's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
}

impl Marker {
    /// A marker at `position` seconds in the first marker lane.
    pub fn new(position: f64, name: impl Into<String>) -> Self {
        Marker { position, name: name.into(), lane: 0, color: None }
    }
}

/// Machine-local listening effects on a hardware output pair. A monitor chain
/// comes after the final mix and never participates in project delay compensation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorFx {
    pub fx: Vec<FxSlot>,
    pub fx_bypass: bool,
    pub fx_oversample: crate::fx::Oversampling,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Project {
    /// Runtime view of the active device's chains for shared FX editing. Only
    /// the app's device settings can persist or supply these, never a song.
    #[serde(skip)]
    pub monitor_fx: Vec<MonitorFx>,
    pub name: String,
    #[serde(default)]
    pub format_version: crate::file::Version,
    pub tempo: Tempo,
    pub tracks: Vec<Track>,
    pub master: Master,
    pub regions: Vec<Region>,
    /// Kept in time order.
    #[serde(default)]
    pub markers: Vec<Marker>,
    pub loop_range: (f64, f64),
    pub looping: bool,
    pub metronome: bool,
    /// The song's key: the piano roll shades its notes and builds chords from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<crate::scale::Key>,
    /// New and moved notes land on the key's notes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key_snap: bool,
    pub next_id: u64,
    /// This machine's MIDI controllers mapped to effect and instrument parameters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_maps: Vec<crate::midi_map::MidiMap>,
    /// Track groups, in the order they're listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<crate::group::Group>,
    /// The pan law of tracks without one of their own.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan_law: crate::strip::PanLaw,
    /// This person's solo option: a track soloed in place that sends to another soloed track
    /// is heard only through it, with its parent send quiet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_cuts_parent: bool,
    /// What a tempo change does to items, automation, markers and regions, unless a track or
    /// item chooses for itself.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub timebase: crate::Timebase,
    /// What later tempo changes keep when an earlier one changes: their beats, or their time.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tempo_timebase: crate::Anchor,
    /// What markers keep when the tempo changes, or the project's timebase with `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_timebase: Option<crate::Anchor>,
    /// What regions keep when the tempo changes, or the project's timebase with `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_timebase: Option<crate::Anchor>,
    /// Whether the edit cursor and time selection keep their beats when the tempo changes, or
    /// as the project's timebase does with `None`. See [`Project::follows_tempo`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_tempo: Option<bool>,
    /// Notes kept with the project.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// The sample rate the project asks for: the device runs at it when it can, and renders
    /// default to it. `None` takes the device's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// Overlapping items on a track crossfade over their overlap; off, they play over each
    /// other with only their own fades, as REAPER without auto crossfade.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub auto_crossfade: bool,
    /// The play rate keeps the pitch, or changes it as tape would: for the transport's rate
    /// and the master's play rate lane, in playback and renders.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub preserve_pitch: bool,
    /// The video frame rate timecode and frame counts use, as REAPER's project frame rate.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub frame_rate: crate::FrameRate,
    /// The preferred video size and how pictures are resized to it, as REAPER's project
    /// video settings.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub video: crate::video::ProjectVideo,
    /// The region render matrix's entire project row: what renders across the whole project
    /// when the matrix renders all regions.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub whole_matrix: RenderRow,
    /// This person's ripple editing: whether edits shift what comes after, and how far.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub ripple: crate::ripple::Ripple,
    /// How another program last had the project in view and set up, for this person to start
    /// from when it opens. Never saved or sent.
    #[serde(skip)]
    pub opened: Option<Box<Opened>>,
}

/// A view and settings brought in with a project from another program, which the window takes
/// on as it opens the project. Each is `None` where the project didn't say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opened {
    /// Keep explicit imported hardware routes, even when they happen to be 1/2.
    pub explicit_master_outputs: bool,
    /// Points per second across the arrange view.
    pub zoom: Option<f64>,
    /// Seconds at the arrange view's left edge.
    pub scroll: Option<f64>,
    pub cursor: Option<f64>,
    /// The grid's note, 4 for quarters, and whether it's triplet (`Some(true)`) or dotted.
    pub grid: Option<(u32, Option<bool>)>,
    pub render: Option<crate::render::RenderSpec>,
    /// The transport's play rate.
    pub rate: Option<f64>,
    /// Where renders go and the file name pattern.
    pub render_folder: Option<PathBuf>,
    pub render_pattern: Option<String>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            monitor_fx: Vec::new(),
            name: "Untitled".into(),
            format_version: Default::default(),
            tempo: Tempo::default(),
            tracks: Vec::new(),
            master: Master { pan_mode: crate::strip::PanMode::ModernBalance, pan_law: crate::strip::PanLaw::Flat, ..Master::default() },
            regions: Vec::new(),
            markers: Vec::new(),
            loop_range: (0.0, 0.0),
            looping: false,
            metronome: true,
            key: None,
            key_snap: false,
            next_id: 1,
            midi_maps: Vec::new(),
            groups: Vec::new(),
            pan_law: crate::strip::PanLaw::Flat,
            solo_cuts_parent: false,
            timebase: Default::default(),
            tempo_timebase: Default::default(),
            marker_timebase: None,
            region_timebase: None,
            follow_tempo: None,
            notes: String::new(),
            sample_rate: None,
            auto_crossfade: true,
            preserve_pitch: true,
            frame_rate: Default::default(),
            video: Default::default(),
            whole_matrix: RenderRow::default(),
            ripple: Default::default(),
            opened: None,
        }
    }
}

impl Project {
    /// An effect chain by its owner: a track's, the master's with `None`, an item's playing
    /// take's ([`ItemId::chain`]), track input effects ([`TrackId::input_chain`]) or
    /// a machine-local output chain ([`TrackId::monitor_chain`]).
    pub fn chain(&self, owner: Option<TrackId>) -> Option<&Vec<FxSlot>> {
        let Some(id) = owner else { return Some(&self.master.fx) };
        if let Some(pair) = id.monitor_pair() {
            return Some(&self.monitor_fx.get(pair)?.fx);
        }
        if let Some(t) = self.track(id) {
            return Some(&t.fx);
        }
        if let Some(item) = id.take_item() {
            return self.tracks.iter().flat_map(|t| &t.items).find(|i| i.id == item).and_then(|i| i.take()).map(|t| &t.fx);
        }
        Some(&self.track(id.input_track()?)?.input_fx)
    }

    pub fn chain_mut(&mut self, owner: Option<TrackId>) -> Option<&mut Vec<FxSlot>> {
        let Some(id) = owner else { return Some(&mut self.master.fx) };
        if let Some(pair) = id.monitor_pair() {
            return Some(&mut self.monitor_fx.get_mut(pair)?.fx);
        }
        if let Some(k) = self.index_of(id) {
            return Some(&mut self.tracks[k].fx);
        }
        if let Some(item) = id.take_item() {
            let i = self.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).find(|i| i.id == item)?;
            let k = i.active_take;
            return i.takes.get_mut(k).map(|t| &mut t.fx);
        }
        Some(&mut self.track_mut(id.input_track()?)?.input_fx)
    }

    /// Whole-chain bypass is available on tracks, the master and monitor outputs.
    pub fn chain_bypass(&self, owner: Option<TrackId>) -> Option<bool> {
        let Some(id) = owner else { return Some(self.master.fx_bypass) };
        if let Some(pair) = id.monitor_pair() {
            return Some(self.monitor_fx.get(pair)?.fx_bypass);
        }
        Some(self.track(id)?.fx_bypass)
    }

    /// How a chain is oversampled as a whole, by its owner as [`Project::chain`] names it.
    pub fn chain_oversample(&self, owner: Option<TrackId>) -> Option<crate::fx::Oversampling> {
        let Some(id) = owner else { return Some(self.master.fx_oversample) };
        if let Some(pair) = id.monitor_pair() {
            return Some(self.monitor_fx.get(pair)?.fx_oversample);
        }
        if let Some(t) = self.track(id) {
            return Some(t.fx_oversample);
        }
        if let Some(item) = id.take_item() {
            return self.tracks.iter().flat_map(|t| &t.items).find(|i| i.id == item).and_then(|i| i.take()).map(|t| t.fx_oversample);
        }
        Some(self.track(id.input_track()?)?.input_fx_oversample)
    }

    pub fn chain_oversample_mut(&mut self, owner: Option<TrackId>) -> Option<&mut crate::fx::Oversampling> {
        let Some(id) = owner else { return Some(&mut self.master.fx_oversample) };
        if let Some(pair) = id.monitor_pair() {
            return Some(&mut self.monitor_fx.get_mut(pair)?.fx_oversample);
        }
        if let Some(k) = self.index_of(id) {
            return Some(&mut self.tracks[k].fx_oversample);
        }
        if let Some(item) = id.take_item() {
            let i = self.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).find(|i| i.id == item)?;
            let k = i.active_take;
            return i.takes.get_mut(k).map(|t| &mut t.fx_oversample);
        }
        Some(&mut self.track_mut(id.input_track()?)?.input_fx_oversample)
    }

    /// How a chain's plugin delay is made up for, by its owner as [`Project::chain`] names it.
    pub fn chain_pdc(&self, owner: Option<TrackId>) -> Option<crate::container::PdcMode> {
        let Some(id) = owner else { return Some(self.master.fx_pdc) };
        if let Some(t) = self.track(id) {
            return Some(t.fx_pdc);
        }
        if let Some(item) = id.take_item() {
            return self.tracks.iter().flat_map(|t| &t.items).find(|i| i.id == item).and_then(|i| i.take()).map(|t| t.fx_pdc);
        }
        Some(self.track(id.input_track()?)?.input_fx_pdc)
    }

    pub fn chain_pdc_mut(&mut self, owner: Option<TrackId>) -> Option<&mut crate::container::PdcMode> {
        let Some(id) = owner else { return Some(&mut self.master.fx_pdc) };
        if let Some(k) = self.index_of(id) {
            return Some(&mut self.tracks[k].fx_pdc);
        }
        if let Some(item) = id.take_item() {
            let i = self.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).find(|i| i.id == item)?;
            let k = i.active_take;
            return i.takes.get_mut(k).map(|t| &mut t.fx_pdc);
        }
        Some(&mut self.track_mut(id.input_track()?)?.input_fx_pdc)
    }

    /// The track and item a take chain owner names.
    /// The track a chain's owner belongs to: the track itself, or the one holding the item or
    /// input a take or input chain names.
    pub fn chain_track(&self, owner: TrackId) -> Option<TrackId> {
        if self.track(owner).is_some() {
            return Some(owner);
        }
        self.chain_item(owner).map(|(t, _)| t.id).or_else(|| owner.input_track().filter(|id| self.track(*id).is_some()))
    }

    pub fn chain_item(&self, owner: TrackId) -> Option<(&Track, &Item)> {
        let item = owner.take_item()?;
        self.tracks.iter().find_map(|t| t.items.iter().find(|i| i.id == item).map(|i| (t, i)))
    }

    pub fn alloc_id(&mut self) -> TrackId {
        let id = TrackId(self.next_id);
        self.next_id += 1;
        id
    }

    pub fn new_track(&mut self) -> Track {
        let id = self.alloc_id();
        let n = self.tracks.len();
        Track::new(id, format!("Track {}", n + 1), None)
    }

    pub fn index_of(&self, id: TrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    /// The folders `id` is inside, innermost first, stopping at one that isn't there or a loop.
    pub fn ancestors(&self, id: TrackId) -> impl Iterator<Item = TrackId> + '_ {
        ancestors(id, self.tracks.len(), |id| self.track(id))
    }

    pub fn depth(&self, id: TrackId) -> usize {
        self.ancestors(id).count()
    }

    pub fn is_ancestor(&self, ancestor: TrackId, of: TrackId) -> bool {
        self.ancestors(of).any(|p| p == ancestor)
    }

    /// How tracks feed each other, worked out once to ask many routing questions.
    pub fn routing(&self) -> Routing<'_> {
        Routing::new(self)
    }

    /// Whether `from`'s sound reaches `to`, through folders and sends.
    pub fn feeds(&self, from: TrackId, to: TrackId) -> bool {
        self.routing().feeds(from, to)
    }

    /// The tracks playing an output of one of `id`'s plugins.
    pub fn tapped_by(&self, id: TrackId) -> impl Iterator<Item = TrackId> + '_ {
        self.tracks.iter().filter(move |t| t.id != id && t.plugin_out.is_some_and(|o| o.track == id)).map(|t| t.id)
    }

    /// The tracks with an effect that `id` drives as a sidechain.
    pub fn keyed_by(&self, id: TrackId) -> impl Iterator<Item = TrackId> + '_ {
        self.tracks.iter().filter(move |t| t.id != id && t.fx.iter().any(|s| s.sidechain == Some(id))).map(|t| t.id)
    }

    /// Track indices in the order their sound is worked out: each after every track that feeds
    /// it through a folder, a send or a sidechain.
    pub fn process_order(&self) -> Vec<usize> {
        self.routing().process_order()
    }

    /// Whether the track plays MIDI: through an instrument in its chain or an external MIDI port.
    /// Armed tracks that do record MIDI rather than audio.
    pub fn plays_midi(&self, id: TrackId) -> bool {
        self.track(id).is_some_and(|t| t.midi_out.is_some() || t.fx.iter().any(FxSlot::plays_notes))
    }

    pub fn is_folder(&self, id: TrackId) -> bool {
        self.tracks.iter().any(|t| t.parent == Some(id))
    }

    pub fn children(&self, id: TrackId) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.parent == Some(id))
    }

    pub fn hidden(&self, id: TrackId) -> bool {
        self.ancestors(id).map_while(|p| self.track(p)).any(|t| t.collapsed)
    }

    /// A copy with `tracks` and `master` in place of its own, which are never cloned, to play or
    /// render: it leaves out the MIDI mappings.
    pub fn with(&self, tracks: Vec<Track>, master: Master) -> Project {
        let Project { monitor_fx: _, name, format_version, tempo, tracks: _, master: _, regions, markers, loop_range, looping, metronome, key, key_snap, next_id, midi_maps: _, groups, pan_law, solo_cuts_parent, timebase, tempo_timebase, marker_timebase, region_timebase, follow_tempo, notes: _, sample_rate, auto_crossfade, preserve_pitch, frame_rate, video, whole_matrix, ripple, opened: _ } = self;
        Project {
            monitor_fx: Vec::new(),
            name: name.clone(),
            format_version: *format_version,
            tempo: tempo.clone(),
            tracks,
            master,
            regions: regions.clone(),
            markers: markers.clone(),
            loop_range: *loop_range,
            looping: *looping,
            metronome: *metronome,
            key: *key,
            key_snap: *key_snap,
            next_id: *next_id,
            midi_maps: Vec::new(),
            groups: groups.clone(),
            pan_law: *pan_law,
            solo_cuts_parent: *solo_cuts_parent,
            timebase: *timebase,
            tempo_timebase: *tempo_timebase,
            marker_timebase: *marker_timebase,
            region_timebase: *region_timebase,
            follow_tempo: *follow_tempo,
            notes: String::new(),
            sample_rate: *sample_rate,
            auto_crossfade: *auto_crossfade,
            preserve_pitch: *preserve_pitch,
            frame_rate: *frame_rate,
            video: *video,
            whole_matrix: whole_matrix.clone(),
            ripple: *ripple,
            opened: None,
        }
    }

    pub fn end(&self) -> f64 {
        self.tracks.iter().flat_map(|t| &t.items).map(|i| i.position + i.length).fold(0.0, f64::max)
    }

    /// Whether loop points are set.
    pub fn has_loop(&self) -> bool {
        self.loop_range.1 - self.loop_range.0 > 1e-6
    }

    /// What repeat plays over, as in Reaper: the loop points, or with none the whole project.
    /// The flag is true for the whole project.
    pub fn repeat_range(&self) -> Option<((f64, f64), bool)> {
        if !self.looping {
            None
        } else if self.has_loop() {
            Some((self.loop_range, false))
        } else {
            let end = self.end();
            (end > 1e-6).then_some(((0.0, end), true))
        }
    }

    pub fn alloc_item(&mut self) -> ItemId {
        let id = ItemId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Give every item and send without an id, or with one already used, a fresh one.
    pub fn assign_item_ids(&mut self) {
        for t in &mut self.tracks {
            FxSlot::number(&mut t.fx);
        }
        FxSlot::number(&mut self.master.fx);
        let mut seen = HashSet::with_capacity(self.tracks.iter().map(|t| t.items.len()).sum());
        let mine = crate::sync::peer_of(self.next_id);
        let ids = self.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id.0).chain(t.sends.iter().map(|s| s.id.0)));
        let mut next = self.next_id.max(ids.filter(|&id| crate::sync::peer_of(id) == mine).map(|id| id + 1).max().unwrap_or(1));
        for t in &mut self.tracks {
            for i in &mut t.items {
                if i.id.0 == 0 || !seen.insert(i.id.0) {
                    i.id = ItemId(next);
                    seen.insert(next);
                    next += 1;
                }
            }
            for s in &mut t.sends {
                if s.id.0 == 0 || !seen.insert(s.id.0) {
                    s.id = SendId(next);
                    seen.insert(next);
                    next += 1;
                }
            }
        }
        self.next_id = next.max(self.next_id);
    }

    pub fn alloc_send(&mut self) -> SendId {
        let id = SendId(self.next_id);
        self.next_id += 1;
        id
    }

    /// The track with the send `id`, and the send.
    pub fn find_send(&self, id: SendId) -> Option<(&Track, &TrackSend)> {
        self.tracks.iter().find_map(|t| t.send(id).map(|s| (t, s)))
    }

    /// Every send into track `id`, with the track it comes from.
    pub fn receives(&self, id: TrackId) -> impl Iterator<Item = (&Track, &TrackSend)> {
        self.tracks.iter().flat_map(move |t| t.sends.iter().filter(move |s| s.to == id).map(move |s| (t, s)))
    }

    /// The track and index of the item with `id`.
    pub fn find_item(&self, id: ItemId) -> Option<(TrackId, usize)> {
        self.tracks.iter().find_map(|t| t.items.iter().position(|i| i.id == id).map(|k| (t.id, k)))
    }

    /// Where a marker at `position` belongs to keep markers in time order.
    pub fn marker_index(&self, position: f64) -> usize {
        self.markers.partition_point(|m| m.position <= position)
    }

    /// The picture showing at `secs`: an image, or a video file (by `is_video`), of the highest
    /// unmuted track with an unmuted item there, and how far into the file. Like REAPER, higher
    /// tracks cover lower ones, or the other way round when the project's video settings say,
    /// and a muted folder or another track's solo hides a track's pictures only when they say.
    pub fn picture_at(&self, secs: f64, is_video: impl Fn(&std::path::Path) -> bool) -> Option<(&std::path::Path, f64)> {
        let shown = self.shows_video();
        let mut tracks = self.tracks.iter().zip(shown).filter(|(_, a)| *a).map(|(t, _)| t);
        if self.video.top_covers { tracks.find_map(|t| picture_on(t, secs, &is_video)) } else { tracks.rev().find_map(|t| picture_on(t, secs, &is_video)) }
    }

    /// Whether each track's pictures show, by index: not when it's muted, nor inside a muted
    /// folder or silenced by another track's solo when the project's video settings say so.
    fn shows_video(&self) -> Vec<bool> {
        let r = self.routing();
        let solo = (self.video.solo_hides && self.tracks.iter().any(|t| t.solo)).then(|| crate::mix::audible_all(&r));
        let muted = |id: TrackId| self.track(id).is_some_and(|t| t.mute);
        self.tracks
            .iter()
            .enumerate()
            .map(|(k, t)| !t.mute && !(self.video.muted_parents_hide && r.ancestors(t.id).any(muted)) && solo.as_ref().is_none_or(|a| a[k]))
            .collect()
    }

    /// Every picture file on the timeline: images, and videos by `is_video`.
    pub fn pictures(&self, is_video: impl Fn(&std::path::Path) -> bool) -> impl Iterator<Item = &std::path::Path> {
        self.tracks.iter().flat_map(|t| &t.items).filter_map(move |i| i.image_path().or_else(|| i.audio_path().filter(|p| is_video(p))))
    }

    /// Every file the engine decodes: audio, video, samples, impulse responses and renders,
    /// built-in impulses included.
    pub fn media(&self) -> impl Iterator<Item = &std::path::Path> {
        let mut out = Vec::new();
        crate::paths::each(self, &mut |kind, path| {
            if matches!(kind, crate::paths::Kind::Sound | crate::paths::Kind::Sample) {
                out.push(path.as_path());
            }
        });
        out.into_iter()
    }
}

/// The picture `t` shows at `secs`, from its latest item there that plays.
fn picture_on<'a>(t: &'a Track, secs: f64, is_video: &impl Fn(&std::path::Path) -> bool) -> Option<(&'a std::path::Path, f64)> {
    t.items.iter().rev().filter(|i| t.plays(i) && secs >= i.position && secs < i.end()).find_map(|i| match i.image_path() {
        Some(p) => Some((p, 0.0)),
        None => i.audio_path().filter(|p| is_video(p)).map(|p| (p, i.warp().map_or(i.time_to_take(secs), |w| w.source_at(i.time_to_take(secs))))),
    })
}

/// The folders `id` is inside, innermost first, found through `track`. A missing folder is the
/// last; a loop stops after as many steps as there are tracks.
fn ancestors<'a>(id: TrackId, count: usize, track: impl Fn(TrackId) -> Option<&'a Track>) -> impl Iterator<Item = TrackId> {
    let mut at = track(id).and_then(|t| t.parent);
    std::iter::from_fn(move || {
        let p = at?;
        at = track(p).and_then(|t| t.parent);
        Some(p)
    })
    .take(count + 1)
}

/// How a project's tracks feed each other, worked out once so that routing questions asked of
/// every track don't each search the track list.
pub struct Routing<'a> {
    tracks: &'a [Track],
    groups: &'a [crate::group::Group],
    index: HashMap<TrackId, usize>,
    /// The tracks, by index in order, with an effect each track drives as a sidechain.
    keyed: HashMap<TrackId, Vec<usize>>,
    /// The tracks, by index in order, playing an output of one of each track's plugins.
    tapped: HashMap<TrackId, Vec<usize>>,
    folders: HashSet<TrackId>,
    cuts_parent: bool,
}

impl<'a> Routing<'a> {
    pub fn new(p: &'a Project) -> Self {
        let tracks = p.tracks.as_slice();
        let mut index = HashMap::with_capacity(tracks.len());
        let mut keyed: HashMap<TrackId, Vec<usize>> = HashMap::new();
        let mut tapped: HashMap<TrackId, Vec<usize>> = HashMap::new();
        let mut folders = HashSet::new();
        for (k, t) in tracks.iter().enumerate() {
            index.entry(t.id).or_insert(k);
            folders.extend(t.parent);
            for key in t.fx.iter().filter_map(|s| s.sidechain).filter(|&key| key != t.id) {
                let by = keyed.entry(key).or_default();
                if by.last() != Some(&k) {
                    by.push(k);
                }
            }
            if let Some(o) = t.plugin_out.filter(|o| o.track != t.id) {
                tapped.entry(o.track).or_default().push(k);
            }
        }
        Routing { tracks, groups: &p.groups, index, keyed, tapped, folders, cuts_parent: p.solo_cuts_parent }
    }

    pub fn tracks(&self) -> &'a [Track] {
        self.tracks
    }

    pub fn groups(&self) -> &'a [crate::group::Group] {
        self.groups
    }

    /// Whether a track soloed in place that sends to another soloed track keeps its parent send
    /// quiet.
    pub fn solo_cuts_parent(&self) -> bool {
        self.cuts_parent
    }

    /// Every track, by index, whose sound reaches any of the tracks at `to`: the reverse of
    /// [`Routing::fed_by`], through folders, sends, keys and plugin outputs.
    pub fn feeding(&self, to: impl IntoIterator<Item = usize>) -> Vec<bool> {
        let mut into: Vec<Vec<usize>> = vec![Vec::new(); self.tracks.len()];
        for (k, t) in self.tracks.iter().enumerate() {
            for j in self.outs(t).filter_map(|id| self.index(id)) {
                into[j].push(k);
            }
        }
        let mut seen = vec![false; self.tracks.len()];
        let mut todo: Vec<usize> = to.into_iter().collect();
        for &k in &todo {
            seen[k] = true;
        }
        while let Some(k) = todo.pop() {
            for &j in &into[k] {
                if !seen[j] {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
        seen
    }

    pub fn index(&self, id: TrackId) -> Option<usize> {
        self.index.get(&id).copied()
    }

    pub fn track(&self, id: TrackId) -> Option<&'a Track> {
        self.index(id).map(|k| &self.tracks[k])
    }

    /// The folders `id` is inside, innermost first.
    pub fn ancestors(&self, id: TrackId) -> impl Iterator<Item = TrackId> + '_ {
        ancestors(id, self.tracks.len(), |id| self.track(id))
    }

    pub fn depth(&self, id: TrackId) -> usize {
        self.ancestors(id).count()
    }

    pub fn is_ancestor(&self, ancestor: TrackId, of: TrackId) -> bool {
        self.ancestors(of).any(|p| p == ancestor)
    }

    /// Whether a folder `id` is inside is folded.
    pub fn hidden(&self, id: TrackId) -> bool {
        self.ancestors(id).map_while(|p| self.track(p)).any(|t| t.collapsed)
    }

    pub fn is_folder(&self, id: TrackId) -> bool {
        self.folders.contains(&id)
    }

    /// The tracks, by index in order, with an effect `id` drives as a sidechain.
    pub fn keyed_by(&self, id: TrackId) -> &[usize] {
        self.keyed.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The tracks, by index in order, playing an output of one of `id`'s plugins.
    pub fn tapped_by(&self, id: TrackId) -> &[usize] {
        self.tapped.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Where track `t`'s sound goes: its folder, its sends, and the tracks it keys or that tap
    /// its plugins.
    fn outs<'s>(&'s self, t: &'s Track) -> impl Iterator<Item = TrackId> + 's {
        let tracks = self.tracks;
        let by = move |m: &'s HashMap<TrackId, Vec<usize>>| m.get(&t.id).into_iter().flatten().map(move |&k| tracks[k].id);
        t.parent.into_iter().chain(t.sends.iter().map(|s| s.to)).chain(by(&self.keyed)).chain(by(&self.tapped))
    }

    /// Every track, by index, that the sound of the tracks at `starts` reaches. Stops with
    /// `None` as soon as `stop` is true of a track reached.
    fn reach(&self, starts: impl IntoIterator<Item = usize>, mut stop: impl FnMut(TrackId) -> bool) -> Option<Vec<bool>> {
        let mut seen = vec![false; self.tracks.len()];
        let mut todo: Vec<usize> = starts.into_iter().collect();
        for &k in &todo {
            seen[k] = true;
        }
        while let Some(k) = todo.pop() {
            for next in self.outs(&self.tracks[k]) {
                if stop(next) {
                    return None;
                }
                if let Some(j) = self.index(next)
                    && !seen[j]
                {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
        Some(seen)
    }

    /// Whether `from`'s sound reaches `to`, through folders and sends.
    pub fn feeds(&self, from: TrackId, to: TrackId) -> bool {
        from == to || self.index(from).is_some_and(|k| self.reach([k], |id| id == to).is_none())
    }

    /// Whether each track, by index, hears the sound of any track in `from`.
    pub fn fed_by(&self, from: impl IntoIterator<Item = TrackId>) -> Vec<bool> {
        self.reach(from.into_iter().filter_map(|id| self.index(id)), |_| false).unwrap_or_default()
    }

    /// Track indices in the order their sound is worked out: each after every track that feeds
    /// it through a folder, a send or a sidechain.
    pub fn process_order(&self) -> Vec<usize> {
        let n = self.tracks.len();
        let edges: Vec<Vec<usize>> = self
            .tracks
            .iter()
            .map(|t| {
                let mut v: Vec<usize> = self.outs(t).filter_map(|id| self.index(id)).filter(|&j| self.tracks[j].id != t.id).collect();
                v.dedup();
                v
            })
            .collect();
        let mut waiting = vec![0usize; n];
        for e in &edges {
            for &j in e {
                waiting[j] += 1;
            }
        }
        let mut order: Vec<usize> = Vec::with_capacity(n);
        let mut ready: Vec<usize> = (0..n).rev().filter(|&i| waiting[i] == 0).collect();
        while let Some(i) = ready.pop() {
            order.push(i);
            for &j in edges[i].iter().rev() {
                waiting[j] -= 1;
                if waiting[j] == 0 {
                    ready.push(j);
                }
            }
        }
        let mut placed = vec![false; n];
        for &i in &order {
            placed[i] = true;
        }
        order.extend((0..n).filter(|&i| !placed[i]));
        order
    }
}

#[cfg(test)]
mod loop_tests {
    use super::*;
    use crate::Tempo;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn note(start: f64, length: f64) -> Note {
        Note { start, length, pitch: 60, velocity: 100, id: 0, muted: false, channel: 0 }
    }

    /// A two second file at one second, as dragged in REAPER 7.86.
    fn wav(looped: bool) -> Item {
        Item { looped, ..Item::audio("a.wav", 1.0, 2.0) }
    }

    /// A MIDI item from one to three seconds at 120 bpm, its source four beats long.
    fn clip(looped: bool) -> Item {
        let mut item = Item::midi(1.0, 2.0, vec![note(0.0, 1.0), note(3.5, 2.0)]);
        item.set_looped(looped, &Tempo::default());
        item.set_midi_length(4.0);
        item
    }

    #[test]
    fn looped_audio_repeats_past_either_edge_its_offset_wrapping() {
        let t = Tempo::default();
        let mut i = wav(true);
        i.trim_end(6.0, &t);
        assert!(close(i.length, 5.0));
        assert_eq!(i.loop_points(&t, Some(2.0)), vec![3.0, 5.0]);
        i.trim_start(0.28, &t, Some(2.0));
        assert!(close(i.position, 0.28) && close(i.offset, 1.28) && close(i.end(), 6.0), "REAPER wraps the offset to 1.28: {i:?}");
        assert!(close(i.loop_points(&t, Some(2.0))[0], 1.0));
    }

    #[test]
    fn unlooped_audio_grows_with_silence_at_either_edge() {
        let t = Tempo::default();
        let mut i = wav(false);
        i.trim_end(6.0, &t);
        i.trim_start(0.28, &t, Some(2.0));
        assert!(close(i.length, 5.72) && close(i.offset, -0.72), "REAPER leaves a negative offset: {i:?}");
        assert!(i.loop_points(&t, Some(2.0)).is_empty());
        assert_eq!(i.source_span(&t, Some(2.0)), Some((1.0, 3.0)));
    }

    #[test]
    fn looped_midi_keeps_its_source_and_repeats_it() {
        let t = Tempo::default();
        let mut i = clip(true);
        i.trim_end(6.0, &t);
        assert_eq!(i.midi_length(), Some(4.0));
        assert_eq!(i.loop_points(&t, None), vec![3.0, 5.0]);
        let played = i.played_notes(&t);
        let starts: Vec<(f64, f64)> = played.iter().map(|n| (n.start, n.length)).collect();
        assert_eq!(starts, vec![(0.0, 1.0), (3.5, 0.5), (4.0, 1.0), (7.5, 0.5), (8.0, 1.0), (11.5, 0.5)], "each pass's notes end where it does");
        i.trim_start(0.38, &t, None);
        assert!(close(i.offset, 1.38) && i.midi_length() == Some(4.0), "REAPER wraps the offset to 1.38: {i:?}");
        assert!(close(i.loop_points(&t, None)[0], 1.0));
    }

    #[test]
    fn stretching_a_midi_items_edge_scales_its_events_and_passes() {
        let t = Tempo::default();
        let mut i = clip(true);
        i.trim_end(6.0, &t);
        i.stretch_midi_to(false, 11.0, &t);
        let notes: Vec<(f64, f64)> = i.notes().unwrap().iter().map(|n| (n.start, n.length)).collect();
        assert_eq!(notes, vec![(0.0, 2.0), (7.0, 4.0)]);
        assert!(close(i.position, 1.0) && close(i.length, 10.0) && close(i.offset, 0.0) && i.midi_length() == Some(8.0), "{i:?}");
        assert_eq!(i.loop_points(&t, None), vec![5.0, 9.0], "each pass twice as long");
        let mut i = clip(true);
        i.trim_end(6.0, &t);
        i.stretch_midi_to(true, 3.5, &t);
        assert!(close(i.position, 3.5) && close(i.end(), 6.0) && close(i.offset, 0.0) && i.midi_length() == Some(2.0), "{i:?}");
        let points = i.loop_points(&t, None);
        assert!(points.len() == 2 && close(points[0], 4.5) && close(points[1], 5.5), "{points:?}");
    }

    #[test]
    fn unlooped_midi_grows_its_source_to_either_edge_and_never_shrinks_it() {
        let t = Tempo::default();
        let mut i = clip(false);
        i.trim_end(6.02, &t);
        assert!(close(i.midi_length().unwrap(), 10.04), "REAPER grows the source to 10.04 beats");
        i.trim_end(2.0, &t);
        assert!(close(i.midi_length().unwrap(), 10.04));
        let mut i = clip(false);
        i.trim_start(0.38, &t, None);
        assert!(close(i.offset, 0.0) && close(i.midi_length().unwrap(), 5.24), "REAPER grows the source at its start to 5.24 beats: {i:?}");
        let clock = i.note_clock(&t);
        assert!(close(clock.secs(i.notes().unwrap()[0].start), 1.0), "the notes keep their places");
        assert!(i.loop_points(&t, None).is_empty());
    }

    #[test]
    fn a_pooled_midi_item_starts_later_in_its_source_rather_than_moving_its_notes() {
        let t = Tempo::default();
        let mut i = clip(false);
        if let Source::Midi { pool, .. } = &mut i.takes[0].source {
            *pool = Some(7);
        }
        i.trim_start(0.5, &t, None);
        assert!(close(i.offset, -0.5) && i.notes().unwrap()[0].start == 0.0);
    }

    #[test]
    fn a_new_midi_source_takes_the_items_length_when_it_starts_looping() {
        let t = Tempo::default();
        let mut i = Item::midi(1.0, 2.0, vec![note(0.0, 1.0)]);
        assert_eq!(i.midi_length(), None);
        i.set_looped(true, &t);
        assert_eq!(i.midi_length(), Some(4.0));
        i.trim_end(5.0, &t);
        assert_eq!(i.played_notes(&t).len(), 2);
    }

    #[test]
    fn looping_a_section_starts_it_at_the_offset_with_reapers_crossfade() {
        let t = Tempo::default();
        let mut i = Item { offset: 0.5, length: 1.0, ..wav(false) };
        assert!(i.loop_section(2.0));
        assert_eq!(i.section(), Some(Section { start: 0.5, length: 1.0, fade: Section::FADE }));
        assert_eq!(i.offset, 0.0);
        assert_eq!(i.source_key().unwrap(), Path::new("a.wav#sec-0.5-1-0.01"));
        i.looped = true;
        i.trim_end(4.0, &t);
        assert_eq!(i.loop_points(&t, Some(1.0)), vec![2.0, 3.0]);
    }

    /// REAPER's take reverse on a trimmed item: the same stretch of the file plays backwards
    /// between the same edges, and the edges can still be dragged out over the rest of it.
    #[test]
    fn reversing_a_trimmed_item_plays_the_same_audio_backwards_and_still_extends() {
        for rate in [1.0, 2.0] {
            let source = 6.0;
            let mut i = Item { position: 10.0, offset: 1.0 / rate, length: 2.0 / rate, rate, ..wav(false) };
            let heard = |i: &Item, at: f64| {
                let pos = (i.offset + at - i.position) * i.rate;
                i.reversed.map_or(pos, |end| end - pos)
            };
            let (start, end) = (heard(&i, i.position), heard(&i, i.end()));
            i.reverse(source);
            assert!(close(heard(&i, i.position), end) && close(heard(&i, i.end()), start), "the same audio, backwards, at {rate}x");
            let tempo = crate::Tempo::default();
            i.trim_end(i.end() + 0.5 / rate, &tempo);
            assert!(close(heard(&i, i.end()), start - 0.5), "the right edge reveals what was before the left one");
            i.trim_start(i.position - 0.5 / rate, &tempo, Some(source));
            assert!(close(heard(&i, i.position), end + 0.5), "and the left what was after the right");
            i.reverse(source);
            assert!(i.reversed.is_none() && close(heard(&i, i.position), start - 0.5), "reversing again gives the extended item forwards");
        }
    }

    #[test]
    fn a_reversed_items_section_plays_back_from_its_end_as_reapers_section_reverse() {
        let mut i = Item { offset: 0.5, length: 1.0, ..wav(false) };
        i.reverse(4.0);
        assert!(close(i.offset, 2.5));
        assert!(i.loop_section(4.0));
        assert_eq!(i.section(), Some(Section { start: 0.5, length: 1.0, fade: Section::FADE }));
        assert_eq!((i.reversed, i.offset), (Some(1.0), 0.0), "read back from the section's end");
        i.change_section(Section { start: 0.5, length: 1.5, fade: Section::FADE });
        assert_eq!(i.reversed, Some(1.5), "and from its new end when it's longer");
        i.change_section(Section { start: 0.5, length: 1.0, fade: Section::FADE });
        i.clear_section();
        assert_eq!((i.section(), i.reversed, i.offset), (None, Some(1.5), 0.0), "the whole file again, from the same place");
    }

    #[test]
    fn stretching_an_edge_changes_the_rate_to_fit() {
        let mut i = wav(false);
        i.stretch_to(false, 5.0);
        assert!(close(i.length, 4.0) && close(i.rate, 0.5));
        i.stretch_to(true, 3.0);
        assert!(close(i.position, 3.0) && close(i.end(), 5.0) && close(i.rate, 1.0));
    }
}
