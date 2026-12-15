use crate::mix::{clamp_db, clamp_pan};
use crate::project::{FxSlot, Input, Item, ItemId, Marker, Output, Project, Rgb, SendId, Source, Track, TrackId};
use crate::tempo::{MAX_BPM, MIN_BPM};

/// A change to the project, undone as one step.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub enum Edit {
    InsertTrack { index: usize, track: Box<Track> },
    RemoveTrack { id: TrackId },
    MoveTrack { id: TrackId, index: usize },
    Volume { id: TrackId, db: f32 },
    Pan { id: TrackId, pan: f32 },
    Mute { id: TrackId, on: bool },
    /// Make a track mono or stereo.
    Mono { id: TrackId, on: bool },
    Solo { id: TrackId, on: bool },
    /// Silence a track for this person only, in a shared session.
    ListenMute { id: TrackId, on: bool },
    Arm { id: TrackId, on: bool },
    TrackTiming { id: TrackId, profile: Option<crate::settings::TimingProfile> },
    Monitor { id: TrackId, on: bool },
    Lanes { id: TrackId, on: bool },
    SetMidiOut { id: TrackId, out: Option<crate::project::MidiOut> },
    SetInput { id: TrackId, input: Input },
    /// How an armed track records, as REAPER's record modes.
    SetRecordMode { id: TrackId, mode: crate::project::RecordMode },
    Rename { id: TrackId, name: String },
    /// A track's custom color, or none to draw it in the theme's, as REAPER's track color.
    Color { id: TrackId, color: Option<Rgb>, #[serde(default)] independent: bool },
    Parent { id: TrackId, parent: Option<TrackId> },
    Collapse { id: TrackId, on: bool },
    /// Set how tall a track's row is in the arrange view, in points, or `None` for the default.
    Height { id: TrackId, height: Option<f32> },
    /// Freeze a track to a render made of it, or thaw it with `None`.
    Freeze { id: TrackId, frozen: Option<crate::freeze::Frozen> },
    /// What moving a track's controls while it plays does to its automation.
    AutoMode { id: TrackId, mode: crate::automation::Mode },
    /// Where a track plays on this machine: through its folder or the master, and straight to
    /// device output pairs (0 is outputs 1 and 2), each with its level, pan, mute and polarity.
    Output { id: TrackId, output: Output },
    /// The device output pairs the master plays to on this machine, each with its level, pan,
    /// mute and polarity.
    MasterOutputs { outputs: Vec<crate::project::HwOut> },
    /// Play one of a plugin's extra output pairs on the track, or stop.
    PluginOut { id: TrackId, out: Option<crate::project::PluginOut> },
    /// A track's sends: copies of its sound to other tracks, before or after its fader.
    SetSends { id: TrackId, sends: Vec<crate::project::TrackSend> },
    /// Replace the FX chain of a track, or of the master with `None`. The owner can also name
    /// an item's playing take's effects (`ItemId::chain`, the item's id with bit 62 set) or a
    /// track's input effects (`TrackId::input_chain`, the track's id with bit 61 set), here and
    /// wherever an edit takes a chain's owner.
    SetFx { owner: Option<TrackId>, fx: Vec<crate::project::FxSlot> },
    /// Oversample a whole chain as one, as REAPER 7's chain oversampling: its sound goes up
    /// once before the first effect, every effect runs at the higher rate, and it comes down
    /// once after the last. The owner is as [`Edit::SetFx`] names it.
    ChainOversample { owner: Option<TrackId>, oversample: crate::fx::Oversampling },
    /// How a chain's plugin delay is made up for, as REAPER's "Chain PDC mode". The owner is
    /// as [`Edit::SetFx`] names it.
    ChainPdc { owner: Option<TrackId>, mode: crate::container::PdcMode },
    /// Bypass a track or master chain while retaining the individual insert switches.
    ChainBypass { owner: Option<TrackId>, bypass: bool },
    MasterVolume { db: f32 },
    MasterPan { pan: f32 },
    Tempo { bpm: f64 },
    /// Replace the whole tempo map: tempo changes and time signatures. With `retime`, items,
    /// automation, markers and regions that keep their beats move with it, as their timebase
    /// says.
    SetTempo {
        tempo: Box<crate::Tempo>,
        #[serde(default = "crate::serde_util::yes")]
        retime: bool,
    },
    /// What a tempo change does to items, automation, markers and regions.
    ProjectTimebase { timebase: crate::Timebase },
    /// A track's own timebase for its items and automation, or the project's with `None`.
    TrackTimebase { id: TrackId, timebase: Option<crate::Timebase> },
    /// What later tempo changes keep when an earlier one changes: their beats, or their time.
    /// Changing the start tempo honors it here; a whole new map is taken as it comes.
    TempoTimebase { timebase: crate::Anchor },
    /// What markers keep when the tempo changes, or the project's timebase with `None`.
    MarkerTimebase { timebase: Option<crate::Anchor> },
    /// What regions keep when the tempo changes, or the project's timebase with `None`.
    RegionTimebase { timebase: Option<crate::Anchor> },
    /// Whether the edit cursor, the stopped play position and the time selection keep their
    /// beats when the tempo changes, or as the project's timebase does with `None`.
    FollowTempo { on: Option<bool> },
    /// Put a track's items in fixed lanes, set which lanes there are and which play, or with
    /// `None` go back to one lane where every item plays.
    FixedLanes { id: TrackId, lanes: Option<crate::project::FixedLanes> },
    /// Replace a track's automation lanes.
    SetAutomation { id: TrackId, lanes: Vec<crate::automation::Lane> },
    /// Show or hide a track's automation lanes.
    ShowAutomation { id: TrackId, on: bool },
    InsertItem { track: TrackId, index: usize, item: Box<Item> },
    RemoveItem { track: TrackId, index: usize },
    SetItem { track: TrackId, index: usize, item: Box<Item> },
    SetItems { track: TrackId, items: Vec<Item> },
    InsertMarker { index: usize, marker: Marker },
    RemoveMarker { index: usize },
    /// Replace the project's regions, the named stretches of time renders can be cut into.
    SetRegions { regions: Vec<crate::project::Region> },
    /// Set the song's key, or none, and whether notes snap to it.
    SetKey { key: Option<crate::scale::Key>, snap: bool },
    /// Draw how one note of a MIDI item bends, presses or brightens while it sounds: `note`
    /// is its index in the active take, points are in beats from its start. No points takes
    /// the curve away. Pooled copies follow.
    NoteExpression { track: TrackId, index: usize, note: usize, kind: crate::Expr, points: Vec<crate::ExprPoint> },
    /// Put an item on a track by its id: the one with that id moves to `index` and becomes
    /// this, or it's added there.
    PutItem { track: TrackId, index: usize, item: Box<Item> },
    /// Take the item with this id off the track.
    DropItem { track: TrackId, id: crate::project::ItemId },
    /// Put an effect into a track's chain, or the master's with `None`, by its slot id, as
    /// PutItem does.
    PutSlot { owner: Option<TrackId>, index: usize, slot: Box<crate::project::FxSlot> },
    DropSlot { owner: Option<TrackId>, id: u32 },
    /// Replace every marker; they're kept in time order.
    SetMarkers { markers: Vec<Marker> },
    /// The stretch of time that loops, in seconds.
    SetLoop { range: (f64, f64) },
    /// Map a MIDI controller on this machine to a parameter, replacing the parameter's mapping
    /// and the controller's.
    MapMidi { map: crate::midi_map::MidiMap },
    /// Forget the MIDI mapping of a parameter.
    UnmapMidi { target: crate::midi_map::MidiTarget },
    /// Replace every MIDI mapping on this machine.
    SetMidiMaps { maps: Vec<crate::midi_map::MidiMap> },
    /// Solo a track alone when soloed, without its sends or what sends to it, or in place.
    SoloPlain { id: TrackId, on: bool },
    /// Keep a track heard as if soloed whenever another track is soloed.
    SoloDefeat { id: TrackId, on: bool },
    /// Put a track group at `index` among the groups by its id, as PutSlot does: id 0 makes a
    /// new one.
    PutGroup { index: usize, group: crate::group::Group },
    /// Take a group away, and every track out of it.
    DropGroup { id: crate::group::GroupId },
    /// Set how a track belongs to a group; one that takes part in nothing takes it out.
    SetMembership { id: TrackId, membership: crate::group::Membership },
    /// Show or hide a track in the mixer.
    ShowInMixer { id: TrackId, on: bool },
    /// Show or hide a track in the arrange view.
    ShowInArrange { id: TrackId, on: bool },
    /// Fold a folder's tracks away in the mixer only.
    CollapseInMixer { id: TrackId, on: bool },
    /// Flip a track's polarity, after its fader and pan and ahead of its post-fader sends.
    Polarity { id: TrackId, on: bool },
    /// How a track's pan spreads its sides: balance, stereo pan with width, or dual pan.
    PanMode { id: TrackId, mode: crate::strip::PanMode },
    /// A track's stereo width in the stereo pan mode, from -1 (sides swapped) through 0 (mono) to 1.
    Width { id: TrackId, width: f32 },
    /// Where each side of a track sits in the dual pan mode, left then right, each -1 to 1.
    DualPan { id: TrackId, pan: [f32; 2] },
    /// A track's own pan law, or the project's with `None`.
    PanLaw { id: TrackId, law: Option<crate::strip::PanLaw> },
    /// The pan law of tracks without one of their own.
    ProjectPanLaw { law: crate::strip::PanLaw },
    /// Play a track through its folder, or the master when it has none, or not.
    ParentSend { id: TrackId, on: bool },
    /// How your meter of a track reads: before or after the fader, peak or RMS.
    Meter { id: TrackId, meter: crate::strip::Metering },
    MasterMute { on: bool },
    /// How you hear the master: stereo, or folded to mono, one side, or the difference.
    MasterMono { mode: crate::strip::MonoMode },
    MasterPolarity { on: bool },
    /// Replace the master's automation lanes: volume, pan and mute.
    MasterAutomation { lanes: Vec<crate::automation::Lane> },
    /// Put a send on track `id` by its id: the one with that id becomes this, staying where it
    /// is or moving to `index`, or it's added there (at the end without one). A send without an
    /// id is given one.
    PutSend { id: TrackId, index: Option<usize>, send: Box<crate::project::TrackSend> },
    /// Take the send with this id off track `id`.
    DropSend { id: TrackId, send: crate::project::SendId },
    /// Your solo option: a track soloed in place that sends to another soloed track is heard
    /// only through it, with its parent send quiet.
    SoloCutsParent { on: bool },
    /// What moving the master's controls while it plays does to its automation.
    MasterAutoMode { mode: crate::automation::Mode },
    /// Show or hide the master's automation lanes under its row in the arrange view.
    MasterShowAutomation { on: bool },
    /// Show or hide the master in the arrange view's track panel, as REAPER's View > Master
    /// track.
    MasterShowInArrange { on: bool },
    /// Show or hide the master's strip in the mixer.
    MasterShowInMixer { on: bool },
    /// How many channels a track carries: even, from 2 to 128. Routes to pairs past it go quiet.
    Channels { id: TrackId, channels: u8 },
    /// The pair a track plays into its folder from, and the folder's pair it lands on (the
    /// master's, for a track with no folder). Either past what its track carries raises that
    /// track's channels, or the master's.
    ParentChannels { id: TrackId, chans: crate::chans::Chans },
    /// How many channels the master carries: even, from 2 to 128, as REAPER's `MASTER_NCH`.
    MasterChannels { channels: u8 },
    /// Seconds a track's items and MIDI play early (below 0) or late.
    PlayOffset { id: TrackId, secs: f64 },
    /// The notes kept with a track.
    TrackNotes { id: TrackId, notes: String },
    /// Replace the names a track gives its MIDI notes.
    NoteNames { id: TrackId, names: Vec<crate::note_names::NoteName> },
    /// The rows of a track's custom note row view in the MIDI editor, note numbers bottom up,
    /// as REAPER's custom note order. Empty shows every row.
    NoteOrder { id: TrackId, order: Vec<u8> },
    /// The notes kept with the project.
    ProjectNotes { notes: String },
    /// The sample rate the project asks for, or the device's with `None`.
    ProjectRate { rate: Option<u32> },
    /// Whether overlapping items crossfade over their overlap.
    AutoCrossfade { on: bool },
    /// Put items, by id, in item group `group`, as REAPER's Group items, so they pick, move and
    /// trim together; 0 takes them out of their groups. A new group's number is any unused one
    /// (get_state's next_id).
    GroupItems { ids: Vec<ItemId>, group: u64 },
    /// An item's custom color, by its id, over its track's, or none.
    ItemColor { id: ItemId, color: Option<Rgb> },
    /// The custom color of an item's take, by the item's id and the take's place, over the
    /// item's, or none.
    TakeColor { id: ItemId, take: usize, color: Option<Rgb> },
    /// Whether the play rate, the transport's and the master's play rate lane, keeps the pitch.
    PreservePitch { on: bool },
    /// The project's video frame rate, which timecode and frame counts use: `base` frames a
    /// second, with `pulldown` "drop" for drop frame or "non_drop" for non drop at 1000/1001
    /// (29.97DF, 29.97ND, 23.976).
    FrameRate { rate: crate::FrameRate },
    /// The project's video settings, as REAPER's: the preferred video size (width and
    /// height, none unset), whether higher tracks' pictures cover lower ones, and whether
    /// pictures and the output are resized to the preferred size, letterboxed or stretched.
    ProjectVideo { video: crate::video::ProjectVideo },
    /// The region render matrix's entire project row: what it renders across the whole
    /// project, and the channels any of them is forced to.
    WholeMatrix { row: crate::project::RenderRow },
    /// Your ripple editing: its mode and what it moves.
    Ripple { ripple: crate::ripple::Ripple },
    /// Put a visual spacer this many points tall above a track, or take it away with `None`.
    Spacer { id: TrackId, height: Option<f32> },
    Batch(Vec<Edit>),
}

/// Who an edit belongs to in a shared session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub enum Scope {
    /// The song and its mix: sent to everyone in the session.
    Shared,
    /// How one person listens and looks: solo, folding, row heights. Never sent.
    Personal,
    /// This computer's hardware: arming, monitoring, inputs, ports and outputs. Never sent.
    Machine,
}

impl Edit {
    /// The one device output edited by every step. Reject mixed batches at
    /// the UI boundary so no device edits enter project history or collaboration.
    pub fn monitor_pair(&self) -> Option<usize> {
        match self {
            Self::SetFx { owner, .. } | Self::ChainOversample { owner, .. }
            | Self::ChainBypass { owner, .. } | Self::ChainPdc { owner, .. }
            | Self::PutSlot { owner, .. } | Self::DropSlot { owner, .. } => owner.and_then(TrackId::monitor_pair),
            Self::Batch(steps) => {
                let (first, rest) = steps.split_first()?;
                let pair = first.monitor_pair()?;
                rest.iter().all(|step| step.monitor_pair() == Some(pair)).then_some(pair)
            }
            _ => None,
        }
    }

    pub fn touches_monitor_fx(&self) -> bool {
        match self {
            Self::Batch(steps) => steps.iter().any(Self::touches_monitor_fx),
            _ => self.monitor_pair().is_some(),
        }
    }

    /// The variant's name, as the edit's JSON keys it, read from its serialization without
    /// building it.
    pub fn name(&self) -> &'static str {
        use serde::Serialize;
        self.serialize(VariantName).err().map_or("Edit", |n| n.0)
    }

    /// Whether everyone in a session gets this edit. Monitor chains always stay local.
    pub fn scope(&self) -> Scope {
        if self.touches_monitor_fx() { return Scope::Machine; }
        match self {
            Edit::Solo { .. } | Edit::ListenMute { .. } | Edit::Lanes { .. } | Edit::Collapse { .. } | Edit::Height { .. } | Edit::ShowAutomation { .. } | Edit::Meter { .. } | Edit::MasterMono { .. } | Edit::SoloCutsParent { .. } => Scope::Personal,
            Edit::SoloPlain { .. } | Edit::SoloDefeat { .. } | Edit::ShowInMixer { .. } | Edit::ShowInArrange { .. } | Edit::CollapseInMixer { .. } => Scope::Personal,
            Edit::PutGroup { .. } | Edit::DropGroup { .. } | Edit::SetMembership { .. } => Scope::Shared,
            Edit::TrackTiming { .. } | Edit::Arm { .. } | Edit::Monitor { .. } | Edit::SetMidiOut { .. } | Edit::SetInput { .. } | Edit::SetRecordMode { .. } | Edit::Output { .. } | Edit::MasterOutputs { .. } | Edit::MapMidi { .. } | Edit::UnmapMidi { .. } | Edit::SetMidiMaps { .. } => Scope::Machine,
            Edit::InsertTrack { .. }
            | Edit::RemoveTrack { .. }
            | Edit::MoveTrack { .. }
            | Edit::Volume { .. }
            | Edit::Pan { .. }
            | Edit::Mute { .. }
            | Edit::Mono { .. }
            | Edit::Rename { .. }
            | Edit::Color { .. }
            | Edit::Parent { .. }
            | Edit::Freeze { .. }
            | Edit::AutoMode { .. }
            | Edit::PluginOut { .. }
            | Edit::SetSends { .. }
            | Edit::SetFx { .. }
            | Edit::ChainOversample { .. }
            | Edit::ChainBypass { .. }
            | Edit::ChainPdc { .. }
            | Edit::MasterVolume { .. }
            | Edit::MasterPan { .. }
            | Edit::Tempo { .. }
            | Edit::SetTempo { .. }
            | Edit::ProjectTimebase { .. }
            | Edit::TrackTimebase { .. }
            | Edit::TempoTimebase { .. }
            | Edit::MarkerTimebase { .. }
            | Edit::RegionTimebase { .. }
            | Edit::FollowTempo { .. }
            | Edit::FixedLanes { .. }
            | Edit::SetAutomation { .. }
            | Edit::InsertItem { .. }
            | Edit::RemoveItem { .. }
            | Edit::SetItem { .. }
            | Edit::SetItems { .. }
            | Edit::InsertMarker { .. }
            | Edit::RemoveMarker { .. }
            | Edit::SetRegions { .. }
            | Edit::SetKey { .. }
            | Edit::NoteExpression { .. }
            | Edit::PutItem { .. }
            | Edit::DropItem { .. }
            | Edit::PutSlot { .. }
            | Edit::DropSlot { .. }
            | Edit::SetMarkers { .. }
            | Edit::SetLoop { .. }
            | Edit::Polarity { .. }
            | Edit::PanMode { .. }
            | Edit::Width { .. }
            | Edit::DualPan { .. }
            | Edit::PanLaw { .. }
            | Edit::ProjectPanLaw { .. }
            | Edit::ParentSend { .. }
            | Edit::MasterMute { .. }
            | Edit::MasterPolarity { .. }
            | Edit::MasterAutomation { .. }
            | Edit::PutSend { .. }
            | Edit::DropSend { .. }
            | Edit::MasterAutoMode { .. }
            | Edit::Channels { .. }
            | Edit::ParentChannels { .. }
            | Edit::MasterChannels { .. }
            | Edit::PlayOffset { .. }
            | Edit::TrackNotes { .. }
            | Edit::NoteNames { .. }
            | Edit::NoteOrder { .. }
            | Edit::ProjectNotes { .. }
            | Edit::ProjectRate { .. }
            | Edit::AutoCrossfade { .. }
            | Edit::GroupItems { .. }
            | Edit::ItemColor { .. }
            | Edit::TakeColor { .. } => Scope::Shared,
            Edit::MasterShowAutomation { .. } | Edit::MasterShowInArrange { .. } | Edit::MasterShowInMixer { .. } | Edit::Ripple { .. } => Scope::Personal,
            Edit::PreservePitch { .. } | Edit::FrameRate { .. } | Edit::ProjectVideo { .. } | Edit::WholeMatrix { .. } | Edit::Spacer { .. } => Scope::Shared,
            Edit::Batch(steps) => {
                let rank = |s: &Scope| match s {
                    Scope::Machine => 0,
                    Scope::Personal => 1,
                    Scope::Shared => 2,
                };
                steps.iter().map(Edit::scope).max_by_key(rank).unwrap_or(Scope::Shared)
            }
        }
    }
}

/// A serializer that stops at an enum's variant, giving its name as the error.
struct VariantName;

#[derive(Debug)]
struct Named(&'static str);

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Named {}

impl serde::ser::Error for Named {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Named("Edit")
    }
}

macro_rules! not_a_variant {
    ($($f:ident($($t:ty),*) -> $r:ty;)*) => {
        $(fn $f(self, $(_: $t),*) -> Result<$r, Named> {
            Err(Named("Edit"))
        })*
    };
}

impl serde::Serializer for VariantName {
    type Ok = ();
    type Error = Named;
    type SerializeSeq = serde::ser::Impossible<(), Named>;
    type SerializeTuple = serde::ser::Impossible<(), Named>;
    type SerializeTupleStruct = serde::ser::Impossible<(), Named>;
    type SerializeTupleVariant = serde::ser::Impossible<(), Named>;
    type SerializeMap = serde::ser::Impossible<(), Named>;
    type SerializeStruct = serde::ser::Impossible<(), Named>;
    type SerializeStructVariant = serde::ser::Impossible<(), Named>;

    not_a_variant! {
        serialize_bool(bool) -> ();
        serialize_i8(i8) -> ();
        serialize_i16(i16) -> ();
        serialize_i32(i32) -> ();
        serialize_i64(i64) -> ();
        serialize_u8(u8) -> ();
        serialize_u16(u16) -> ();
        serialize_u32(u32) -> ();
        serialize_u64(u64) -> ();
        serialize_f32(f32) -> ();
        serialize_f64(f64) -> ();
        serialize_char(char) -> ();
        serialize_str(&str) -> ();
        serialize_bytes(&[u8]) -> ();
        serialize_none() -> ();
        serialize_unit() -> ();
        serialize_unit_struct(&'static str) -> ();
        serialize_seq(Option<usize>) -> Self::SerializeSeq;
        serialize_tuple(usize) -> Self::SerializeTuple;
        serialize_tuple_struct(&'static str, usize) -> Self::SerializeTupleStruct;
        serialize_map(Option<usize>) -> Self::SerializeMap;
        serialize_struct(&'static str, usize) -> Self::SerializeStruct;
    }

    fn serialize_some<T: ?Sized + serde::Serialize>(self, _: &T) -> Result<(), Named> {
        Err(Named("Edit"))
    }

    fn serialize_newtype_struct<T: ?Sized + serde::Serialize>(self, _: &'static str, _: &T) -> Result<(), Named> {
        Err(Named("Edit"))
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), Named> {
        Err(Named(variant))
    }

    fn serialize_newtype_variant<T: ?Sized + serde::Serialize>(self, _: &'static str, _: u32, variant: &'static str, _: &T) -> Result<(), Named> {
        Err(Named(variant))
    }

    fn serialize_tuple_variant(self, _: &'static str, _: u32, variant: &'static str, _: usize) -> Result<Self::SerializeTupleVariant, Named> {
        Err(Named(variant))
    }

    fn serialize_struct_variant(self, _: &'static str, _: u32, variant: &'static str, _: usize) -> Result<Self::SerializeStructVariant, Named> {
        Err(Named(variant))
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EditError {
    #[error("no track with id {0:?}")]
    NoTrack(TrackId),
    #[error("a track cannot be its own folder parent")]
    Cycle,
    #[error("no item {1} on track {0:?}")]
    NoItem(TrackId, usize),
    #[error("no marker {0}")]
    NoMarker(usize),
    #[error("{0}")]
    Invalid(String),
}

/// An item cut so `take` plays between `a` and `b`, or all of it when they don't overlap it.
fn comp_pieces(item: &Item, take: usize, (a, b): (f64, f64)) -> Vec<Item> {
    let (a, b) = (a.max(item.position), b.min(item.end()));
    let mut pieces = Vec::new();
    if b <= a {
        let mut whole = item.clone();
        whole.select_take(take);
        pieces.push(whole);
        return pieces;
    }
    let mut rest = item.clone();
    if let Some((left, right)) = rest.split(a) {
        pieces.push(left);
        rest = right;
    }
    let (mut mid, right) = match rest.split(b) {
        Some((m, r)) => (m, Some(r)),
        None => (rest, None),
    };
    mid.select_take(take);
    pieces.push(mid);
    pieces.extend(right);
    pieces
}

/// The edits that put `pieces` where item `index` of `track` is: the first in its place, the
/// rest after it.
fn replace_item(track: TrackId, index: usize, pieces: Vec<Item>, edits: &mut Vec<Edit>) {
    for (k, item) in pieces.into_iter().enumerate() {
        let (index, item) = (index + k, Box::new(item));
        edits.push(if k == 0 { Edit::SetItem { track, index, item } } else { Edit::InsertItem { track, index, item } });
    }
}

/// Take the entry whose `key` is `id` out of `list`, and say where it was.
fn take_by<T, K: PartialEq>(list: &mut Vec<T>, id: K, key: impl Fn(&T) -> K) -> Option<(usize, T)> {
    let k = list.iter().position(|x| key(x) == id)?;
    Some((k, list.remove(k)))
}

/// The most a track's playback offset moves it, in seconds.
pub const MAX_PLAY_OFFSET: f64 = 10.0;

/// The effect chain of a track, the master with `None`, an item's playing take or a track's
/// input, as [`Edit::SetFx`] names them.
fn chain_mut(p: &mut Project, owner: Option<TrackId>) -> Result<&mut Vec<FxSlot>, EditError> {
    p.chain_mut(owner).ok_or(EditError::NoTrack(owner.unwrap_or(TrackId(0))))
}

impl Edit {
    /// Remove a track and lift its children to its parent, as one undoable step.
    pub fn remove_track(project: &Project, id: TrackId) -> Edit {
        let parent = project.track(id).and_then(|t| t.parent);
        let mut steps: Vec<Edit> = project.children(id).map(|c| Edit::Parent { id: c.id, parent }).collect();
        steps.extend(project.tracks.iter().filter(|t| t.sends.iter().any(|s| s.to == id)).map(|t| Edit::SetSends { id: t.id, sends: t.sends.iter().filter(|s| s.to != id).cloned().collect() }));
        steps.extend(project.keyed_by(id).filter_map(|k| project.track(k)).map(|t| Edit::SetFx {
            owner: Some(t.id),
            fx: t.fx.iter().cloned().map(|mut s| {
                if s.sidechain == Some(id) {
                    (s.sidechain, s.key_pair) = (None, 0);
                }
                s
            }).collect(),
        }));
        steps.extend(project.tapped_by(id).map(|t| Edit::PluginOut { id: t, out: None }));
        steps.push(Edit::RemoveTrack { id });
        Edit::Batch(steps)
    }

    /// Move a track, with any tracks inside it, to `gap` among the shown (not folded away)
    /// tracks. It joins the folder of the track above, or goes first inside it when that track
    /// is an open folder.
    pub fn move_track_to(project: &Project, id: TrackId, gap: usize) -> Option<Edit> {
        Self::move_track_nested(project, id, gap, 0)
    }

    /// The shown tracks either side of `gap` among the shown (not folded away) tracks, passing
    /// over track `id` and those inside it.
    fn neighbors(project: &Project, id: TrackId, gap: usize) -> (Option<TrackId>, Option<TrackId>) {
        let inside = |t: TrackId| t == id || project.is_ancestor(id, t);
        let shown: Vec<TrackId> = project.tracks.iter().filter(|t| !project.hidden(t.id)).map(|t| t.id).collect();
        let above = shown[..gap.min(shown.len())].iter().rev().copied().find(|&t| !inside(t));
        let below = shown.get(gap..).into_iter().flatten().copied().find(|&t| !inside(t));
        (above, below)
    }

    /// How deep track `id` dropped at `gap` among the shown tracks can sit: the least, where it
    /// goes by itself, and the most, as REAPER lets a drag sideways choose. Going one deeper
    /// than the track above puts it in that track, making it a folder.
    pub fn nest_range(project: &Project, id: TrackId, gap: usize) -> (usize, usize, usize) {
        let (above, below) = Self::neighbors(project, id, gap);
        let Some(above) = above else { return (0, 0, 0) };
        let deep = project.depth(above);
        let open = project.track(above).is_some_and(|t| !t.collapsed);
        let most = deep + usize::from(open);
        let least = below.map_or(0, |b| project.depth(b)).min(most);
        let alone = if open && project.is_folder(above) { deep + 1 } else { deep };
        (least, alone.clamp(least, most), most)
    }

    /// [`Edit::move_track_to`], `levels` deeper (or shallower when negative) than where it goes
    /// by itself, kept to [`Edit::nest_range`].
    pub fn move_track_nested(project: &Project, id: TrackId, gap: usize, levels: i32) -> Option<Edit> {
        let inside = |t: TrackId| t == id || project.is_ancestor(id, t);
        let (above, below) = Self::neighbors(project, id, gap);
        let (least, alone, most) = Self::nest_range(project, id, gap);
        let depth = (alone as i64 + levels as i64).clamp(least as i64, most as i64) as usize;
        let parent = above.and_then(|a| {
            let deep = project.depth(a);
            if depth > deep {
                return Some(a);
            }
            let mut p = project.track(a)?.parent;
            for _ in depth..deep {
                p = p.and_then(|x| project.track(x)?.parent);
            }
            p
        });
        let order: Vec<TrackId> = project.tracks.iter().map(|t| t.id).collect();
        let (block, mut rest): (Vec<TrackId>, Vec<TrackId>) = order.iter().partition(|&&t| inside(t));
        let at = below.and_then(|b| rest.iter().position(|&t| t == b)).unwrap_or(rest.len());
        rest.splice(at..at, block);

        let mut steps = Vec::new();
        if project.track(id)?.parent != parent {
            steps.push(Edit::Parent { id, parent });
        }
        let mut now = order;
        for (i, &t) in rest.iter().enumerate() {
            if now[i] != t {
                let from = now.iter().position(|&x| x == t)?;
                now.remove(from);
                now.insert(i, t);
                steps.push(Edit::MoveTrack { id: t, index: i });
            }
        }
        (!steps.is_empty()).then_some(Edit::Batch(steps))
    }

    /// Move an item to `position` on track `to`, which may be the track it is on.
    pub fn move_item(project: &Project, from: TrackId, index: usize, to: TrackId, position: f64) -> Option<Edit> {
        let mut item = project.track(from)?.items.get(index)?.clone();
        item.position = position.max(0.0);
        if from == to {
            return Some(Edit::SetItem { track: from, index, item: Box::new(item) });
        }
        let at = project.track(to)?.items.len();
        Some(Edit::Batch(vec![Edit::RemoveItem { track: from, index }, Edit::InsertItem { track: to, index: at, item: Box::new(item) }]))
    }

    /// Move or copy several items in one step, each by id to its track and start. Copies take
    /// fresh ids, leave any MIDI pool, and items copied from one item group share a new one.
    pub fn move_items(p: &Project, moves: &[(ItemId, TrackId, f64)], copy: bool) -> Option<Edit> {
        let moves: Vec<(ItemId, TrackId, f64, i32)> = moves.iter().map(|&(id, to, at)| (id, to, at, 0)).collect();
        Self::move_items_lanes(p, &moves, copy)
    }

    /// [`Edit::move_items`], each item also stepping down (or up, negative) that many fixed
    /// lanes, kept to the lanes of the track it lands on. An item landing on a track without
    /// fixed lanes goes to lane 0.
    pub fn move_items_lanes(p: &Project, moves: &[(ItemId, TrackId, f64, i32)], copy: bool) -> Option<Edit> {
        let mut edits = if copy { Vec::new() } else { Self::removals(p, moves.iter().map(|m| m.0)) };
        let mut lens: std::collections::HashMap<TrackId, usize> = std::collections::HashMap::new();
        let gone: Vec<(TrackId, usize)> = if copy { Vec::new() } else { moves.iter().filter_map(|m| p.find_item(m.0)).collect() };
        let mut groups: Vec<(u64, u64)> = Vec::new();
        let mut fresh = p.next_id;
        for &(id, to, position, step) in moves {
            let (from, index) = p.find_item(id)?;
            let mut item = p.track(from)?.items.get(index)?.clone();
            item.position = position.max(0.0);
            let lanes = p.track(to)?.fixed_lanes.as_ref().map_or(1, |f| f.lanes.len().max(1));
            item.lane = (item.lane as i32 + step).clamp(0, lanes as i32 - 1) as u16;
            if copy {
                item.id = ItemId(0);
                for take in &mut item.takes {
                    if let Source::Midi { pool, .. } = &mut take.source {
                        *pool = None;
                    }
                }
                if item.group != 0 {
                    item.group = match groups.iter().find(|g| g.0 == item.group) {
                        Some(g) => g.1,
                        None => {
                            groups.push((item.group, fresh));
                            fresh += 1;
                            fresh - 1
                        }
                    };
                }
            }
            let len = lens.entry(to).or_insert_with(|| p.track(to).map_or(0, |t| t.items.len()) - gone.iter().filter(|g| g.0 == to).count());
            edits.push(Edit::InsertItem { track: to, index: *len, item: Box::new(item) });
            *len += 1;
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }

    /// Put items `ids` in a new item group of their own.
    pub fn group_items(p: &Project, ids: &[ItemId]) -> Option<Edit> {
        (ids.len() > 1 && ids.iter().all(|&id| p.find_item(id).is_some())).then(|| Edit::GroupItems { ids: ids.to_vec(), group: p.next_id })
    }

    /// Remove several items in one step, by id.
    pub fn remove_items(p: &Project, ids: &[ItemId]) -> Option<Edit> {
        let edits = Self::removals(p, ids.iter().copied());
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }

    fn removals(p: &Project, ids: impl Iterator<Item = ItemId>) -> Vec<Edit> {
        let mut at: Vec<(TrackId, usize)> = ids.filter_map(|id| p.find_item(id)).collect();
        at.sort_by_key(|a| std::cmp::Reverse(a.1));
        at.into_iter().map(|(track, index)| Edit::RemoveItem { track, index }).collect()
    }

    /// Move marker `index` to `position`, keeping markers in time order.
    pub fn move_marker(project: &Project, index: usize, position: f64) -> Option<Edit> {
        let mut marker = project.markers.get(index)?.clone();
        marker.position = position.max(0.0);
        let to = project.markers.partition_point(|m| m.position <= marker.position);
        let to = if to > index { to - 1 } else { to };
        Some(Edit::Batch(vec![Edit::RemoveMarker { index }, Edit::InsertMarker { index: to, marker }]))
    }

    /// Replace item `index` on `track` with `item`. When its MIDI is pooled, every take in the
    /// pool gets the same notes and controllers.
    pub fn set_item(p: &Project, track: TrackId, index: usize, item: Item) -> Option<Edit> {
        let (Some(pool), Some(notes)) = (item.pool(), item.notes()) else {
            p.track(track)?.items.get(index)?;
            return Some(Edit::SetItem { track, index, item: Box::new(item) });
        };
        let (cc, expr, text, tempo) = (item.cc(), item.expression(), item.text(), item.source_tempo());
        let length = item.midi_length().unwrap_or(0.0);
        let pooled = |take: &crate::project::Take| matches!(take.source, Source::Midi { pool: Some(q), .. } if q == pool);
        let mut edits = Vec::new();
        let mut mine = None;
        for t in &p.tracks {
            if t.id == track {
                t.items.get(index)?;
            }
            for (k, other) in t.items.iter().enumerate() {
                if t.id == track && k == index {
                    mine = Some(edits.len());
                    continue;
                }
                if !other.takes.iter().any(pooled) {
                    continue;
                }
                let mut other = other.clone();
                for take in &mut other.takes {
                    if let Source::Midi { notes: n, cc: c, pool: Some(q), expression: x, text: w, tempo: m, length: l } = &mut take.source
                        && *q == pool
                    {
                        n.clear();
                        n.extend_from_slice(notes);
                        c.clear();
                        c.extend_from_slice(cc);
                        x.clear();
                        x.extend_from_slice(expr);
                        w.clear();
                        w.extend_from_slice(text);
                        *m = tempo;
                        *l = length;
                    }
                }
                edits.push(Edit::SetItem { track: t.id, index: k, item: Box::new(other) });
            }
        }
        if let Some(k) = mine {
            edits.insert(k, Edit::SetItem { track, index, item: Box::new(item) });
        }
        Some(if edits.len() == 1 { edits.pop().expect("one edit") } else { Edit::Batch(edits) })
    }

    /// A copy of item `index` placed right after it. A pooled copy of a MIDI item shares its
    /// notes with the original.
    pub fn duplicate(p: &Project, track: TrackId, index: usize, pooled: bool) -> Option<Edit> {
        let t = p.track(track)?;
        let mut original = t.items.get(index)?.clone();
        let mut edits = Vec::new();
        if pooled && original.notes().is_some() && original.pool().is_none() {
            let id = original.id.0;
            if let Some(Source::Midi { pool, .. }) = original.takes.get_mut(original.active_take).map(|t| &mut t.source) {
                *pool = Some(id);
            }
            edits.push(Edit::SetItem { track, index, item: Box::new(original.clone()) });
        }
        let mut copy = original.clone();
        copy.id = ItemId(0);
        copy.position = original.end();
        if !pooled && let Some(Source::Midi { pool, .. }) = copy.takes.get_mut(copy.active_take).map(|t| &mut t.source) {
            *pool = None;
        }
        let at = t.items.iter().position(|i| i.position > original.position).unwrap_or(t.items.len());
        edits.push(Edit::InsertItem { track, index: at, item: Box::new(copy) });
        Some(Edit::Batch(edits))
    }

    /// Copy tracks `ids` to right after the last of them, as Reaper's Duplicate tracks: each
    /// copy keeps its items, effects and sends, and a copy whose folder was copied too goes in
    /// that folder's copy. Returns the edit and the copies' ids, in order.
    pub fn duplicate_tracks(p: &Project, ids: &[TrackId]) -> Option<(Edit, Vec<TrackId>)> {
        let picked: Vec<&Track> = p.tracks.iter().filter(|t| ids.contains(&t.id)).collect();
        let last = p.index_of(picked.last()?.id)?;
        Some(Edit::insert_copies(p, &picked, last + 1))
    }

    /// Insert copies of `picked` at `index`, each with ids of its own, and say what they are.
    /// A copy whose folder is among them goes in that folder's copy, and sends to tracks that
    /// are gone are left behind.
    pub fn insert_copies(p: &Project, picked: &[&Track], index: usize) -> (Edit, Vec<TrackId>) {
        Self::paste_tracks(p, picked, index, false)
    }

    /// Track IDs outside the copied set have meaning only in the original project.
    pub fn paste_tracks(p: &Project, picked: &[&Track], index: usize, foreign: bool) -> (Edit, Vec<TrackId>) {
        let mut groups = std::collections::HashMap::new();
        let mut group = p.tracks.iter().flat_map(|t| &t.items).map(|i| i.group).max().unwrap_or_default();
        let mut next = p.next_id;
        let mut fresh = || {
            next += 1;
            next - 1
        };
        let new_ids: Vec<TrackId> = picked.iter().map(|_| TrackId(fresh())).collect();
        let remap = |id: TrackId| picked.iter().position(|t| t.id == id).map(|j| new_ids[j]).or_else(|| (!foreign && p.track(id).is_some()).then_some(id));
        let mut fork = |slot: &mut crate::FxSlot| {
            slot.sidechain = slot.sidechain.and_then(remap);
            if let Some(plugin) = &mut slot.plugin { *plugin = plugin.duplicate(); }
        };
        let mut edits = Vec::with_capacity(picked.len());
        for (k, t) in picked.iter().enumerate() {
            let mut copy = (*t).clone();
            copy.id = new_ids[k];
            copy.parent = t.parent.and_then(remap);
            copy.plugin_out = copy.plugin_out.and_then(|mut out| { out.track = remap(out.track)?; Some(out) });
            crate::container::visit_mut(&mut copy.fx, &mut fork);
            crate::container::visit_mut(&mut copy.input_fx, &mut fork);
            for i in &mut copy.items {
                i.id = ItemId(fresh());
                if foreign && i.group != 0 {
                    i.group = *groups.entry(i.group).or_insert_with(|| { group += 1; group });
                }
                for take in &mut i.takes {
                    crate::container::visit_mut(&mut take.fx, &mut fork);
                    if let Source::Midi { pool, .. } = &mut take.source {
                        *pool = None;
                    }
                }
            }
            let mut sends = std::collections::HashMap::new();
            copy.sends.retain_mut(|s| {
                let Some(to) = remap(s.to) else { return false };
                s.to = to;
                let id = SendId(fresh());
                sends.insert(s.id, id);
                s.id = id;
                true
            });
            copy.automation.retain_mut(|lane| {
                use crate::Target::{SendVolume, SendPan, SendMute};
                match &mut lane.target {
                    SendVolume { send } | SendPan { send } | SendMute { send } => {
                        let Some(&id) = sends.get(send) else { return false };
                        *send = id;
                    }
                    _ => {}
                }
                true
            });
            edits.push(Edit::InsertTrack { index: index + k, track: Box::new(copy) });
        }
        (Edit::Batch(edits), new_ids)
    }

    /// Make `take` play for the part of item `index` between `a` and `b`, splitting it there;
    /// without an overlap, for the whole item.
    pub fn comp(p: &Project, track: TrackId, index: usize, take: usize, span: (f64, f64)) -> Option<Edit> {
        let item = p.track(track)?.items.get(index)?;
        if take >= item.takes.len() {
            return None;
        }
        let mut edits = Vec::new();
        replace_item(track, index, comp_pieces(item, take, span), &mut edits);
        Some(Edit::Batch(edits))
    }

    /// Make `take` play between `a` and `b` on every item of the track that has it, splitting
    /// them at the edges: swiping across a take lane.
    pub fn comp_span(p: &Project, track: TrackId, take: usize, (a, b): (f64, f64)) -> Option<Edit> {
        let t = p.track(track)?;
        let (a, b) = (a.min(b), a.max(b));
        let mut edits = Vec::new();
        let mut at = 0;
        for item in &t.items {
            let mut n = 1;
            if take < item.takes.len() && item.position < b && a < item.end() {
                let pieces = comp_pieces(item, take, (a, b));
                n = pieces.len();
                if n != 1 || pieces[0].active_take != item.active_take {
                    replace_item(track, at, pieces, &mut edits);
                }
            }
            at += n;
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }

    /// Split every item on `track` that crosses any of `at`, as one step.
    pub fn split_items(project: &Project, track: TrackId, at: &[f64]) -> Option<Edit> {
        let mut edits = Vec::new();
        let mut index = 0;
        for item in &project.track(track)?.items {
            let mut pieces: Vec<Item> = Vec::new();
            for &cut in at {
                if pieces.is_empty() {
                    pieces.extend(item.split(cut).into_iter().flat_map(|(l, r)| [l, r]));
                    continue;
                }
                let mut next = Vec::with_capacity(pieces.len() + 1);
                for piece in pieces {
                    match piece.split(cut) {
                        Some((left, right)) => next.extend([left, right]),
                        None => next.push(piece),
                    }
                }
                pieces = next;
            }
            let n = pieces.len().max(1);
            if !pieces.is_empty() {
                replace_item(track, index, pieces, &mut edits);
            }
            index += n;
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }

    /// Apply to `project` and return the edit that reverts it.
    pub fn apply(self, p: &mut Project) -> Result<Edit, EditError> {
        Ok(match self {
            Edit::InsertTrack { index, track } => {
                let id = track.id;
                p.note_id(id.0);
                for i in &track.items {
                    p.note_id(i.id.0);
                }
                let mut track = *track;
                for i in track.items.iter_mut().filter(|i| i.id.0 == 0) {
                    i.id = p.alloc_item();
                }
                for s in &mut track.sends {
                    if s.id.0 == 0 {
                        s.id = p.alloc_send();
                    } else {
                        p.note_id(s.id.0);
                    }
                }
                crate::FxSlot::number(&mut track.fx);
                p.tracks.insert(index.min(p.tracks.len()), track);
                Edit::RemoveTrack { id }
            }
            Edit::RemoveTrack { id } => {
                let index = p.index_of(id).ok_or(EditError::NoTrack(id))?;
                let track = p.tracks.remove(index);
                Edit::InsertTrack { index, track: Box::new(track) }
            }
            Edit::MoveTrack { id, index } => {
                let from = p.index_of(id).ok_or(EditError::NoTrack(id))?;
                let track = p.tracks.remove(from);
                p.tracks.insert(index.min(p.tracks.len()), track);
                Edit::MoveTrack { id, index: from }
            }
            Edit::Volume { id, db } => swap(p, id, |t| &mut t.volume_db, clamp_db(db), |id, db| Edit::Volume { id, db })?,
            Edit::Pan { id, pan } => swap(p, id, |t| &mut t.pan, clamp_pan(pan), |id, pan| Edit::Pan { id, pan })?,
            Edit::Mute { id, on } => swap(p, id, |t| &mut t.mute, on, |id, on| Edit::Mute { id, on })?,
            Edit::Mono { id, on } => swap(p, id, |t| &mut t.mono, on, |id, on| Edit::Mono { id, on })?,
            Edit::Solo { id, on } => swap(p, id, |t| &mut t.solo, on, |id, on| Edit::Solo { id, on })?,
            Edit::ListenMute { id, on } => swap(p, id, |t| &mut t.listen_mute, on, |id, on| Edit::ListenMute { id, on })?,
            Edit::TrackTiming { id, profile } => swap(p, id, |t| &mut t.timing, profile, |id, profile| Edit::TrackTiming { id, profile })?,
            Edit::Arm { id, on } => swap(p, id, |t| &mut t.armed, on, |id, on| Edit::Arm { id, on })?,
            Edit::Monitor { id, on } => swap(p, id, |t| &mut t.monitor, on, |id, on| Edit::Monitor { id, on })?,
            Edit::Lanes { id, on } => swap(p, id, |t| &mut t.lanes, on, |id, on| Edit::Lanes { id, on })?,
            Edit::SetMidiOut { id, out } => swap(p, id, |t| &mut t.midi_out, out, |id, out| Edit::SetMidiOut { id, out })?,
            Edit::SetInput { id, input } => swap(p, id, |t| &mut t.input, input, |id, input| Edit::SetInput { id, input })?,
            Edit::SetRecordMode { id, mode } => swap(p, id, |t| &mut t.record_mode, mode, |id, mode| Edit::SetRecordMode { id, mode })?,
            Edit::Rename { id, name } => swap(p, id, |t| &mut t.name, name, |id, name| Edit::Rename { id, name })?,
            Edit::Color { id, color, independent } => {
                let track = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
                let undo = Edit::Color { id, color: track.color, independent: track.color_override };
                track.color = color;
                track.color_override = independent;
                undo
            }
            Edit::Collapse { id, on } => swap(p, id, |t| &mut t.collapsed, on, |id, on| Edit::Collapse { id, on })?,
            Edit::Height { id, height } => swap(p, id, |t| &mut t.height, height.map(|h| h.clamp(crate::project::MIN_TRACK_H, crate::project::MAX_TRACK_H)), |id, height| Edit::Height { id, height })?,
            Edit::Freeze { id, frozen } => swap(p, id, |t| &mut t.frozen, frozen, |id, frozen| Edit::Freeze { id, frozen })?,
            Edit::AutoMode { id, mode } => swap(p, id, |t| &mut t.auto_mode, mode, |id, mode| Edit::AutoMode { id, mode })?,
            Edit::Output { id, mut output } => {
                crate::project::HwOut::tidy(&mut output.pairs);
                swap(p, id, |t| &mut t.output, output, |id, output| Edit::Output { id, output })?
            }
            Edit::MasterOutputs { mut outputs } => {
                crate::project::HwOut::tidy(&mut outputs);
                Edit::MasterOutputs { outputs: std::mem::replace(&mut p.master.outputs, outputs) }
            }
            Edit::PluginOut { id, out } => {
                if out.is_some_and(|o| o.track == id || o.pair == 0) {
                    return Err(EditError::Invalid("a track plays another track's plugin, from its second output pair on".into()));
                }
                if out.is_some_and(|o| p.feeds(id, o.track)) {
                    return Err(EditError::Invalid("that would feed the track's sound back into itself".into()));
                }
                swap(p, id, |t| &mut t.plugin_out, out, |id, out| Edit::PluginOut { id, out })?
            }
            Edit::SetSends { id, sends } => {
                p.track(id).ok_or(EditError::NoTrack(id))?;
                let mut kept: Vec<crate::project::TrackSend> = Vec::with_capacity(sends.len());
                for s in sends {
                    let mut s = checked_send(p, id, s)?;
                    if kept.iter().any(|k| k.id == s.id) {
                        s.id = p.alloc_send();
                    }
                    kept.push(s);
                }
                let mut raised = Vec::new();
                for s in &kept {
                    raise(p, id, s.chans.from, &mut raised);
                    raise(p, s.to, s.chans.to, &mut raised);
                }
                with_raised(swap(p, id, |t| &mut t.sends, kept, |id, sends| Edit::SetSends { id, sends })?, raised)
            }
            Edit::PutSend { id, index, send } => {
                p.track(id).ok_or(EditError::NoTrack(id))?;
                let send = checked_send(p, id, *send)?;
                let sid = send.id;
                let mut raised = Vec::new();
                raise(p, id, send.chans.from, &mut raised);
                raise(p, send.to, send.chans.to, &mut raised);
                let sends = &mut p.track_mut(id).ok_or(EditError::NoTrack(id))?.sends;
                let old = take_by(sends, sid, |s| s.id);
                let at = index.or(old.as_ref().map(|o| o.0)).unwrap_or(sends.len()).min(sends.len());
                sends.insert(at, send);
                with_raised(
                    match old {
                        Some((k, was)) => Edit::PutSend { id, index: Some(k), send: Box::new(was) },
                        None => Edit::DropSend { id, send: sid },
                    },
                    raised,
                )
            }
            Edit::Channels { id, channels } => swap(p, id, |t| &mut t.channels, crate::chans::clamp_channels(channels), |id, channels| Edit::Channels { id, channels })?,
            Edit::ParentChannels { id, chans } => {
                let chans = chans.clamped();
                let parent = p.track(id).ok_or(EditError::NoTrack(id))?.parent;
                let mut raised = Vec::new();
                raise(p, id, chans.from, &mut raised);
                match parent {
                    Some(f) => raise(p, f, chans.to, &mut raised),
                    None => raise_master(p, chans.to, &mut raised),
                }
                with_raised(swap(p, id, |t| &mut t.parent_chans, chans, |id, chans| Edit::ParentChannels { id, chans })?, raised)
            }
            Edit::DropSend { id, send } => {
                let sends = &mut p.track_mut(id).ok_or(EditError::NoTrack(id))?.sends;
                let (index, was) = take_by(sends, send, |s| s.id).ok_or_else(|| EditError::Invalid(format!("no send {} on that track", send.0)))?;
                Edit::PutSend { id, index: Some(index), send: Box::new(was) }
            }
            Edit::Parent { id, parent } => {
                if let Some(to) = parent {
                    if to == id || p.feeds(to, id) {
                        return Err(EditError::Cycle);
                    }
                    p.track(to).ok_or(EditError::NoTrack(to))?;
                }
                swap(p, id, |t| &mut t.parent, parent, |id, parent| Edit::Parent { id, parent })?
            }
            Edit::SetFx { owner, mut fx } => {
                let chain = chain_mut(p, owner)?;
                let mut next = crate::container::walk(chain).chain(crate::container::walk(&fx)).map(|s| s.id).max().unwrap_or(0) + 1;
                crate::container::visit_mut(&mut fx, &mut |s| {
                    if s.id == 0 {
                        s.id = next;
                        next += 1;
                    }
                });
                crate::FxSlot::number(&mut fx);
                let instrument = fx.iter().any(crate::FxSlot::plays_notes);
                let was = std::mem::replace(chain, fx);
                if instrument
                    && !was.iter().any(crate::FxSlot::plays_notes)
                    && let Some(t) = owner.and_then(|id| p.track_mut(id))
                    && t.input == Input::default()
                {
                    t.input = Input::Midi { device: None, channel: 0 };
                }
                Edit::SetFx { owner, fx: was }
            }
            Edit::ChainOversample { owner, oversample } => {
                let at = p.chain_oversample_mut(owner).ok_or(EditError::NoTrack(owner.unwrap_or(TrackId(0))))?;
                Edit::ChainOversample { owner, oversample: std::mem::replace(at, oversample.min(crate::fx::Oversampling::X16)) }
            }
            Edit::ChainBypass { owner, bypass } => {
                let at = match owner {
                    Some(id) => match id.monitor_pair() {
                        Some(pair) => &mut p.monitor_fx.get_mut(pair).ok_or(EditError::NoTrack(id))?.fx_bypass,
                        None => &mut p.track_mut(id).ok_or(EditError::NoTrack(id))?.fx_bypass,
                    },
                    None => &mut p.master.fx_bypass,
                };
                Edit::ChainBypass { owner, bypass: std::mem::replace(at, bypass) }
            }
            Edit::ChainPdc { owner, mode } => {
                let at = p.chain_pdc_mut(owner).ok_or(EditError::NoTrack(owner.unwrap_or(TrackId(0))))?;
                Edit::ChainPdc { owner, mode: std::mem::replace(at, mode) }
            }
            Edit::MasterVolume { db } => {
                let old = std::mem::replace(&mut p.master.volume_db, clamp_db(db));
                Edit::MasterVolume { db: old }
            }
            Edit::MasterPan { pan } => {
                let old = std::mem::replace(&mut p.master.pan, clamp_pan(pan));
                Edit::MasterPan { pan: old }
            }
            Edit::SetTempo { tempo, retime } => {
                let mut new = *tempo;
                new.bpm = new.bpm.clamp(MIN_BPM, MAX_BPM);
                for c in &mut new.changes {
                    c.value = c.value.clamp(MIN_BPM, MAX_BPM);
                    c.at = c.at.max(0.0);
                }
                new.changes.sort_by(|a, b| a.at.total_cmp(&b.at));
                new.signatures.retain(|s| s.at > 1e-9 && s.at.is_finite() && s.num > 0 && s.den.is_power_of_two());
                new.signatures.sort_by(|a, b| a.at.total_cmp(&b.at));
                new.signatures.dedup_by(|a, b| (a.at - b.at).abs() < 1e-9);
                if !(new.num > 0 && new.den.is_power_of_two()) {
                    return Err(EditError::Invalid("a time signature needs beats and a power of two below".into()));
                }
                let old = std::mem::replace(&mut p.tempo, new);
                if retime {
                    crate::timebase::retime(p, &old);
                }
                Edit::SetTempo { tempo: Box::new(old), retime }
            }
            Edit::ProjectTimebase { timebase } => Edit::ProjectTimebase { timebase: std::mem::replace(&mut p.timebase, timebase) },
            Edit::TrackTimebase { id, timebase } => {
                let t = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
                Edit::TrackTimebase { id, timebase: std::mem::replace(&mut t.timebase, timebase) }
            }
            Edit::TempoTimebase { timebase } => Edit::TempoTimebase { timebase: std::mem::replace(&mut p.tempo_timebase, timebase) },
            Edit::MarkerTimebase { timebase } => Edit::MarkerTimebase { timebase: std::mem::replace(&mut p.marker_timebase, timebase) },
            Edit::RegionTimebase { timebase } => Edit::RegionTimebase { timebase: std::mem::replace(&mut p.region_timebase, timebase) },
            Edit::FollowTempo { on } => Edit::FollowTempo { on: std::mem::replace(&mut p.follow_tempo, on) },
            Edit::PlayOffset { id, secs } => {
                if !secs.is_finite() {
                    return Err(EditError::Invalid("the offset must be a number of seconds".into()));
                }
                swap(p, id, |t| &mut t.play_offset, secs.clamp(-MAX_PLAY_OFFSET, MAX_PLAY_OFFSET), |id, secs| Edit::PlayOffset { id, secs })?
            }
            Edit::TrackNotes { id, notes } => swap(p, id, |t| &mut t.notes, notes, |id, notes| Edit::TrackNotes { id, notes })?,
            Edit::NoteNames { id, mut names } => {
                crate::note_names::tidy(&mut names);
                swap(p, id, |t| &mut t.note_names, names, |id, names| Edit::NoteNames { id, names })?
            }
            Edit::NoteOrder { id, order } => swap(p, id, |t| &mut t.note_order, crate::note_names::tidy_order(order), |id, order| Edit::NoteOrder { id, order })?,
            Edit::ProjectNotes { notes } => Edit::ProjectNotes { notes: std::mem::replace(&mut p.notes, notes) },
            Edit::ProjectRate { rate } => {
                if rate.is_some_and(|r| !(8_000..=384_000).contains(&r)) {
                    return Err(EditError::Invalid("the rate must be from 8000 to 384000".into()));
                }
                Edit::ProjectRate { rate: std::mem::replace(&mut p.sample_rate, rate) }
            }
            Edit::AutoCrossfade { on } => Edit::AutoCrossfade { on: std::mem::replace(&mut p.auto_crossfade, on) },
            Edit::PreservePitch { on } => Edit::PreservePitch { on: std::mem::replace(&mut p.preserve_pitch, on) },
            Edit::FrameRate { rate } => {
                if rate.base == 0 || rate.base > crate::FrameRate::MAX {
                    return Err(EditError::Invalid(format!("the frame rate must be from 1 to {} frames a second", crate::FrameRate::MAX)));
                }
                Edit::FrameRate { rate: std::mem::replace(&mut p.frame_rate, rate) }
            }
            Edit::ProjectVideo { video } => {
                if video.size.is_some_and(|(w, h)| !(1..=crate::video::MAX_SIDE).contains(&w) || !(1..=crate::video::MAX_SIDE).contains(&h)) {
                    return Err(EditError::Invalid(format!("the preferred video size must be from 1 to {} pixels a side", crate::video::MAX_SIDE)));
                }
                Edit::ProjectVideo { video: std::mem::replace(&mut p.video, video) }
            }
            Edit::WholeMatrix { mut row } => {
                row.render.sort();
                row.render.dedup();
                row.render_channels.retain(|(t, c)| *c > 0 && row.render.contains(t));
                row.render_channels.sort();
                Edit::WholeMatrix { row: std::mem::replace(&mut p.whole_matrix, row) }
            }
            Edit::Ripple { ripple } => Edit::Ripple { ripple: std::mem::replace(&mut p.ripple, ripple) },
            Edit::Spacer { id, height } => {
                let height = height.filter(|h| h.is_finite()).map(|h| h.clamp(crate::project::MIN_SPACER_H, crate::project::MAX_SPACER_H));
                swap(p, id, |t| &mut t.spacer, height, |id, height| Edit::Spacer { id, height })?
            }
            Edit::FixedLanes { id, mut lanes } => {
                if let Some(f) = lanes.as_mut() {
                    f.lanes.truncate(crate::project::MAX_FIXED_LANES);
                    if f.lanes.is_empty() {
                        *f = crate::project::FixedLanes::new(1);
                    }
                }
                let t = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
                Edit::FixedLanes { id, lanes: std::mem::replace(&mut t.fixed_lanes, lanes) }
            }
            Edit::SetAutomation { id, mut lanes } => {
                lanes.retain(|l| l.target != crate::automation::Target::PlayRate);
                tidy_lanes(&mut lanes);
                let t = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
                Edit::SetAutomation { id, lanes: std::mem::replace(&mut t.automation, lanes) }
            }
            Edit::MasterAutomation { mut lanes } => {
                lanes.retain(|l| p.automates(None, l.target));
                tidy_lanes(&mut lanes);
                Edit::MasterAutomation { lanes: std::mem::replace(&mut p.master.automation, lanes) }
            }
            Edit::Polarity { id, on } => swap(p, id, |t| &mut t.polarity, on, |id, on| Edit::Polarity { id, on })?,
            Edit::PanMode { id, mode } => swap(p, id, |t| &mut t.pan_mode, mode, |id, mode| Edit::PanMode { id, mode })?,
            Edit::Width { id, width } => swap(p, id, |t| &mut t.width, width.clamp(-1.0, 1.0), |id, width| Edit::Width { id, width })?,
            Edit::DualPan { id, pan } => swap(p, id, |t| &mut t.dual_pan, pan.map(clamp_pan), |id, pan| Edit::DualPan { id, pan })?,
            Edit::PanLaw { id, law } => swap(p, id, |t| &mut t.pan_law, law, |id, law| Edit::PanLaw { id, law })?,
            Edit::ProjectPanLaw { law } => Edit::ProjectPanLaw { law: std::mem::replace(&mut p.pan_law, law) },
            Edit::SoloCutsParent { on } => Edit::SoloCutsParent { on: std::mem::replace(&mut p.solo_cuts_parent, on) },
            Edit::ParentSend { id, on } => swap(p, id, |t| &mut t.parent_send, on, |id, on| Edit::ParentSend { id, on })?,
            Edit::Meter { id, meter } => swap(p, id, |t| &mut t.meter, meter, |id, meter| Edit::Meter { id, meter })?,
            Edit::MasterMute { on } => Edit::MasterMute { on: std::mem::replace(&mut p.master.mute, on) },
            Edit::MasterMono { mode } => Edit::MasterMono { mode: std::mem::replace(&mut p.master.mono, mode) },
            Edit::MasterPolarity { on } => Edit::MasterPolarity { on: std::mem::replace(&mut p.master.polarity, on) },
            Edit::MasterAutoMode { mode } => Edit::MasterAutoMode { mode: std::mem::replace(&mut p.master.auto_mode, mode) },
            Edit::MasterChannels { channels } => Edit::MasterChannels { channels: std::mem::replace(&mut p.master.channels, crate::chans::clamp_channels(channels)) },
            Edit::MasterShowAutomation { on } => Edit::MasterShowAutomation { on: std::mem::replace(&mut p.master.show_automation, on) },
            Edit::MasterShowInArrange { on } => Edit::MasterShowInArrange { on: !std::mem::replace(&mut p.master.hide_in_arrange, !on) },
            Edit::MasterShowInMixer { on } => Edit::MasterShowInMixer { on: !std::mem::replace(&mut p.master.hide_in_mixer, !on) },
            Edit::ShowAutomation { id, on } => swap(p, id, |t| &mut t.show_automation, on, |id, on| Edit::ShowAutomation { id, on })?,
            Edit::Tempo { bpm } => {
                let was = p.tempo.clone();
                let old = std::mem::replace(&mut p.tempo.bpm, bpm.clamp(MIN_BPM, MAX_BPM));
                let timed = p.tempo_timebase == crate::Anchor::Time && !p.tempo.is_steady();
                if timed {
                    crate::timebase::keep_times(&mut p.tempo, &was);
                }
                crate::timebase::retime(p, &was);
                if timed { Edit::SetTempo { tempo: Box::new(was), retime: true } } else { Edit::Tempo { bpm: old } }
            }
            Edit::InsertItem { track, index, mut item } => {
                if item.id.0 == 0 {
                    item.id = p.alloc_item();
                }
                p.note_id(item.group);
                let items = &mut p.track_mut(track).ok_or(EditError::NoTrack(track))?.items;
                let index = index.min(items.len());
                items.insert(index, *item);
                Edit::RemoveItem { track, index }
            }
            Edit::RemoveItem { track, index } => {
                let items = &mut p.track_mut(track).ok_or(EditError::NoTrack(track))?.items;
                if index >= items.len() {
                    return Err(EditError::NoItem(track, index));
                }
                Edit::InsertItem { track, index, item: Box::new(items.remove(index)) }
            }
            Edit::SetItem { track, index, mut item } => {
                if item.id.0 == 0 {
                    item.id = p.alloc_item();
                }
                p.note_id(item.group);
                let items = &mut p.track_mut(track).ok_or(EditError::NoTrack(track))?.items;
                let slot = items.get_mut(index).ok_or(EditError::NoItem(track, index))?;
                Edit::SetItem { track, index, item: Box::new(std::mem::replace(slot, *item)) }
            }
            Edit::SetItems { track, mut items } => {
                p.track(track).ok_or(EditError::NoTrack(track))?;
                for i in items.iter_mut().filter(|i| i.id.0 == 0) {
                    i.id = p.alloc_item();
                }
                for i in &items {
                    p.note_id(i.group);
                }
                let t = p.track_mut(track).ok_or(EditError::NoTrack(track))?;
                Edit::SetItems { track, items: std::mem::replace(&mut t.items, items) }
            }
            Edit::GroupItems { ids, group } => {
                let mut was: Vec<(u64, Vec<ItemId>)> = Vec::new();
                for &id in &ids {
                    let (track, index) = p.find_item(id).ok_or_else(|| EditError::Invalid(format!("no item with id {}", id.0)))?;
                    let item = p.track_mut(track).and_then(|t| t.items.get_mut(index)).ok_or(EditError::NoItem(track, index))?;
                    let old = std::mem::replace(&mut item.group, group);
                    match was.iter_mut().find(|w| w.0 == old) {
                        Some(w) => w.1.push(id),
                        None => was.push((old, vec![id])),
                    }
                }
                p.note_id(group);
                let mut back: Vec<Edit> = was.into_iter().map(|(group, ids)| Edit::GroupItems { ids, group }).collect();
                if back.len() == 1 { back.pop().expect("one") } else { Edit::Batch(back) }
            }
            Edit::ItemColor { id, color } => {
                let (track, index) = p.find_item(id).ok_or_else(|| EditError::Invalid(format!("no item with id {}", id.0)))?;
                let item = p.track_mut(track).and_then(|t| t.items.get_mut(index)).ok_or(EditError::NoItem(track, index))?;
                Edit::ItemColor { id, color: std::mem::replace(&mut item.color, color) }
            }
            Edit::TakeColor { id, take, color } => {
                let (track, index) = p.find_item(id).ok_or_else(|| EditError::Invalid(format!("no item with id {}", id.0)))?;
                let item = p.track_mut(track).and_then(|t| t.items.get_mut(index)).ok_or(EditError::NoItem(track, index))?;
                let t = item.takes.get_mut(take).ok_or_else(|| EditError::Invalid(format!("item {} has no take {take}", id.0)))?;
                Edit::TakeColor { id, take, color: std::mem::replace(&mut t.color, color) }
            }
            Edit::InsertMarker { index, marker } => {
                let index = index.min(p.markers.len());
                p.markers.insert(index, marker);
                Edit::RemoveMarker { index }
            }
            Edit::RemoveMarker { index } => {
                if index >= p.markers.len() {
                    return Err(EditError::NoMarker(index));
                }
                Edit::InsertMarker { index, marker: p.markers.remove(index) }
            }
            Edit::SetRegions { regions } => {
                let mut regions: Vec<crate::project::Region> = regions.into_iter().filter(|r| r.end > r.start && r.start >= 0.0).collect();
                regions.sort_by(|a, b| a.start.total_cmp(&b.start));
                Edit::SetRegions { regions: std::mem::replace(&mut p.regions, regions) }
            }
            Edit::NoteExpression { track, index, note, kind, points } => {
                let mut item = p.track(track).ok_or(EditError::NoTrack(track))?.items.get(index).ok_or(EditError::NoItem(track, index))?.clone();
                let (notes, expr) = item.expression_mut().ok_or_else(|| EditError::Invalid("not a MIDI item".into()))?;
                crate::expression::set_curve(notes, expr, note, kind, points).ok_or_else(|| EditError::Invalid(format!("no note {note}")))?;
                Edit::set_item(p, track, index, item).ok_or(EditError::NoItem(track, index))?.apply(p)?
            }
            Edit::PutItem { track, index, mut item } => {
                if item.id.0 == 0 {
                    item.id = p.alloc_item();
                }
                let id = item.id;
                p.note_id(id.0);
                p.note_id(item.group);
                let items = &mut p.track_mut(track).ok_or(EditError::NoTrack(track))?.items;
                let old = take_by(items, id, |i| i.id);
                items.insert(index.min(items.len()), *item);
                match old {
                    Some((k, was)) => Edit::PutItem { track, index: k, item: Box::new(was) },
                    None => Edit::DropItem { track, id },
                }
            }
            Edit::DropItem { track, id } => {
                let items = &mut p.track_mut(track).ok_or(EditError::NoTrack(track))?.items;
                let (index, was) = take_by(items, id, |i| i.id).ok_or_else(|| EditError::Invalid(format!("no item {} on that track", id.0)))?;
                Edit::PutItem { track, index, item: Box::new(was) }
            }
            Edit::PutSlot { owner, index, mut slot } => {
                let chain = chain_mut(p, owner)?;
                if slot.id == 0 {
                    slot.id = crate::container::walk(chain).map(|s| s.id).max().unwrap_or(0) + 1;
                }
                let old = take_by(chain, slot.id, |s| s.id);
                if let Some((_, was)) = &old {
                    let was = std::slice::from_ref(was);
                    crate::container::visit_mut(std::slice::from_mut(&mut *slot), &mut |x| {
                        if let (Some(o), Some(n)) = (crate::container::find(was, x.id).and_then(|w| w.plugin.as_ref()), x.plugin.as_mut())
                            && o.id == n.id
                        {
                            n.instance = o.instance;
                        }
                    });
                }
                let id = slot.id;
                chain.insert(index.min(chain.len()), *slot);
                match old {
                    Some((k, was)) => Edit::PutSlot { owner, index: k, slot: Box::new(was) },
                    None => Edit::DropSlot { owner, id },
                }
            }
            Edit::DropSlot { owner, id } => {
                let (index, was) = take_by(chain_mut(p, owner)?, id, |s| s.id).ok_or_else(|| EditError::Invalid(format!("no effect {id} in that chain")))?;
                Edit::PutSlot { owner, index, slot: Box::new(was) }
            }
            Edit::SetMarkers { mut markers } => {
                markers.sort_by(|a, b| a.position.total_cmp(&b.position));
                Edit::SetMarkers { markers: std::mem::replace(&mut p.markers, markers) }
            }
            Edit::SetLoop { range } => {
                let range = (range.0.max(0.0), range.1.max(range.0.max(0.0)));
                Edit::SetLoop { range: std::mem::replace(&mut p.loop_range, range) }
            }
            Edit::MapMidi { map } => {
                if p.target_param(map.target).is_none() {
                    return Err(EditError::Invalid("no built-in effect or instrument parameter there to map".into()));
                }
                let maps = crate::midi_map::mapped(&p.midi_maps, map);
                Edit::SetMidiMaps { maps: std::mem::replace(&mut p.midi_maps, maps) }
            }
            Edit::UnmapMidi { target } => {
                let at = p.midi_maps.iter().position(|m| m.target == target).ok_or_else(|| EditError::Invalid("that parameter has no MIDI mapping".into()))?;
                let old = p.midi_maps.clone();
                p.midi_maps.remove(at);
                Edit::SetMidiMaps { maps: old }
            }
            Edit::SetMidiMaps { maps } => Edit::SetMidiMaps { maps: std::mem::replace(&mut p.midi_maps, maps) },
            Edit::SoloPlain { id, on } => swap(p, id, |t| &mut t.solo_plain, on, |id, on| Edit::SoloPlain { id, on })?,
            Edit::SoloDefeat { id, on } => swap(p, id, |t| &mut t.solo_defeat, on, |id, on| Edit::SoloDefeat { id, on })?,
            Edit::ShowInMixer { id, on } => swap(p, id, |t| &mut t.hide_in_mixer, !on, |id, hide| Edit::ShowInMixer { id, on: !hide })?,
            Edit::ShowInArrange { id, on } => swap(p, id, |t| &mut t.hide_in_arrange, !on, |id, hide| Edit::ShowInArrange { id, on: !hide })?,
            Edit::CollapseInMixer { id, on } => swap(p, id, |t| &mut t.mixer_collapsed, on, |id, on| Edit::CollapseInMixer { id, on })?,
            Edit::PutGroup { index, mut group } => {
                if group.id.0 == 0 {
                    group.id = crate::group::GroupId(p.alloc_id().0);
                }
                let id = group.id;
                p.note_id(id.0);
                let old = take_by(&mut p.groups, id, |g| g.id);
                p.groups.insert(index.min(p.groups.len()), group);
                match old {
                    Some((k, was)) => Edit::PutGroup { index: k, group: was },
                    None => Edit::DropGroup { id },
                }
            }
            Edit::DropGroup { id } => {
                let (index, was) = take_by(&mut p.groups, id, |g| g.id).ok_or_else(|| EditError::Invalid(format!("no group {}", id.0)))?;
                let mut undo = vec![Edit::PutGroup { index, group: was }];
                for t in &mut p.tracks {
                    if let Some((_, m)) = take_by(&mut t.groups, id, |m| m.group) {
                        undo.push(Edit::SetMembership { id: t.id, membership: m });
                    }
                }
                Edit::Batch(undo)
            }
            Edit::SetMembership { id, membership } => {
                let group = membership.group;
                if !membership.is_empty() && !p.groups.iter().any(|g| g.id == group) {
                    return Err(EditError::Invalid(format!("no group {}", group.0)));
                }
                let t = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
                let old = match t.groups.iter().position(|m| m.group == group) {
                    Some(k) if membership.is_empty() => t.groups.remove(k),
                    Some(k) => std::mem::replace(&mut t.groups[k], membership),
                    None => {
                        if !membership.is_empty() {
                            t.groups.push(membership);
                        }
                        crate::group::Membership::new(group)
                    }
                };
                Edit::SetMembership { id, membership: old }
            }
            Edit::SetKey { key, snap } => {
                let old = Edit::SetKey { key: p.key, snap: p.key_snap };
                p.key = key;
                p.key_snap = snap && key.is_some();
                old
            }
            Edit::Batch(steps) => {
                let mut undo = Vec::with_capacity(steps.len());
                for step in steps {
                    match step.apply(p) {
                        Ok(inverse) => undo.push(inverse),
                        Err(e) => {
                            for inverse in undo.into_iter().rev() {
                                let _ = inverse.apply(p);
                            }
                            return Err(e);
                        }
                    }
                }
                undo.reverse();
                Edit::Batch(undo)
            }
        })
    }
}

/// Lanes sorted and kept in range, as an edit stores them.
fn tidy_lanes(lanes: &mut [crate::automation::Lane]) {
    for l in lanes {
        l.curve.sort();
        if let Some((lo, hi)) = l.target.range() {
            l.curve.points.iter_mut().for_each(|q| q.value = q.value.clamp(lo, hi));
        }
        l.curve.points.iter_mut().for_each(|q| q.at = q.at.max(0.0));
        for i in &mut l.items {
            i.position = i.position.max(0.0);
            i.length = i.length.max(0.001);
            i.span = i.span.max(0.001);
            i.pattern.sort();
            i.pattern.points.iter_mut().for_each(|q| q.at = q.at.clamp(0.0, i.span));
            if let Some((lo, hi)) = l.target.range() {
                i.pattern.points.iter_mut().for_each(|q| q.value = q.value.clamp(lo, hi));
            }
        }
    }
}

/// A send from track `from` made ready to keep: its target there and not feeding back, its level
/// and pan in range, and an id of its own.
fn checked_send(p: &mut Project, from: TrackId, mut s: crate::project::TrackSend) -> Result<crate::project::TrackSend, EditError> {
    p.track(s.to).ok_or(EditError::NoTrack(s.to))?;
    if s.to == from || p.feeds(s.to, from) {
        return Err(EditError::Cycle);
    }
    s.level_db = clamp_db(s.level_db);
    s.pan = clamp_pan(s.pan);
    s.chans = s.chans.clamped();
    if s.id.0 == 0 {
        s.id = p.alloc_send();
    } else {
        p.note_id(s.id.0);
    }
    Ok(s)
}

/// Give track `id` channels enough to carry `pair`, noting the edit that takes them back.
fn raise(p: &mut Project, id: TrackId, pair: u8, undo: &mut Vec<Edit>) {
    let need = crate::chans::channels_for(pair);
    if let Some(t) = p.track_mut(id).filter(|t| t.channels < need) {
        undo.push(Edit::Channels { id, channels: t.channels });
        t.channels = need;
    }
}

/// Give the master channels enough for `pair`, noting how to take it back.
fn raise_master(p: &mut Project, pair: u8, undo: &mut Vec<Edit>) {
    let need = crate::chans::channels_for(pair);
    if p.master.channels < need {
        undo.push(Edit::MasterChannels { channels: p.master.channels });
        p.master.channels = need;
    }
}

/// `inverse`, followed by taking back any channels a route raised.
fn with_raised(inverse: Edit, mut raised: Vec<Edit>) -> Edit {
    if raised.is_empty() {
        return inverse;
    }
    raised.insert(0, inverse);
    Edit::Batch(raised)
}

fn swap<T>(p: &mut Project, id: TrackId, field: impl Fn(&mut Track) -> &mut T, value: T, inverse: impl Fn(TrackId, T) -> Edit) -> Result<Edit, EditError> {
    let track = p.track_mut(id).ok_or(EditError::NoTrack(id))?;
    let old = std::mem::replace(field(track), value);
    Ok(inverse(id, old))
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, Edit)>,
    redo: Vec<(String, Edit)>,
    revision: u64,
    saved: u64,
}

impl History {
    pub fn files_mut(&mut self, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
        for (_, edit) in self.undo.iter_mut().chain(&mut self.redo) {
            crate::paths::edit_files_mut(edit, f);
        }
    }

    pub fn apply(&mut self, p: &mut Project, label: impl Into<String>, edit: Edit) -> Result<(), EditError> {
        let inverse = edit.apply(p)?;
        self.record(label, inverse);
        Ok(())
    }

    /// Record an edit already applied by a continuous gesture, such as a fader drag.
    pub fn record(&mut self, label: impl Into<String>, inverse: Edit) {
        self.undo.push((label.into(), inverse));
        self.redo.clear();
        self.revision += 1;
    }

    /// How many steps can be undone, to [`History::squash`] back to.
    pub fn depth(&self) -> usize {
        self.undo.len()
    }

    /// Fold every step recorded since `depth` into one called `label`.
    pub fn squash(&mut self, depth: usize, label: impl Into<String>) {
        if self.undo.len() <= depth {
            return;
        }
        let mut steps: Vec<Edit> = self.undo.drain(depth..).map(|(_, e)| e).collect();
        steps.reverse();
        let edit = if steps.len() == 1 { steps.pop().expect("one step") } else { Edit::Batch(steps) };
        self.undo.push((label.into(), edit));
    }

    /// Undo the last step, giving its name.
    pub fn undo(&mut self, p: &mut Project) -> Option<&str> {
        let (label, edit) = self.undo.pop()?;
        let redo = edit.apply(p).ok()?;
        self.redo.push((label, redo));
        self.revision += 1;
        self.redo_label()
    }

    /// Redo the last step undone, giving its name.
    pub fn redo(&mut self, p: &mut Project) -> Option<&str> {
        let (label, edit) = self.redo.pop()?;
        let undo = edit.apply(p).ok()?;
        self.undo.push((label, undo));
        self.revision += 1;
        self.undo_label()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }

    /// Note a saved setting changed outside the undo history, such as loop or metronome.
    pub fn touch(&mut self) {
        self.revision += 1;
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.revision;
    }

    /// Changes with every edit, undo and redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn dirty(&self) -> bool {
        self.saved != self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_tracks(n: usize) -> Project {
        let mut p = Project::default();
        for _ in 0..n {
            let t = p.new_track();
            p.tracks.push(t);
        }
        p
    }

    #[test]
    fn monitor_chains_keep_pair_edits_local_and_out_of_song_files() {
        use crate::{MonitorFx, fx::Oversampling};
        let mut p = with_tracks(1);
        let original = p.clone();
        p.monitor_fx.resize(2, MonitorFx::default());
        let id = TrackId::monitor_chain(1);
        let owner = Some(id);
        assert_eq!(id.monitor_pair(), Some(1));
        assert_eq!(id.take_item(), None);
        assert_eq!(id.input_track(), None);
        assert_eq!(TrackId::MASTER.monitor_pair(), None);
        assert_eq!(p.chain_pdc(owner), None);
        let mut slot = FxSlot::builtin(crate::fx::Builtin::new("EQ").unwrap());
        slot.name = "Private headphone correction".into();
        let change = Edit::Batch(vec![
            Edit::SetFx { owner, fx: vec![slot] },
            Edit::ChainOversample { owner, oversample: Oversampling::X2 },
            Edit::ChainBypass { owner, bypass: true },
        ]);
        assert_eq!(change.monitor_pair(), Some(1));
        assert_eq!(change.scope(), Scope::Machine);
        let inverse = change.apply(&mut p).unwrap();
        assert_eq!(p.chain_bypass(owner), Some(true));
        assert_eq!(p.chain_oversample(owner), Some(Oversampling::X2));
        assert_ne!(p.chain_of(owner).unwrap()[0].id, 0);
        assert_eq!(p.monitor_fx[0], MonitorFx::default());
        assert_eq!(p.master, original.master);
        assert_eq!(p.tracks, original.tracks);
        assert!(crate::sync::diff(&original, &p).is_empty());
        assert!(crate::render::soloed(&p, None).monitor_fx.is_empty());
        let yaml = crate::file::to_string(&p).unwrap();
        assert_eq!(yaml, crate::file::to_string(&original).unwrap());
        let injected = format!("{yaml}\nmonitor_fx: [{{fx_bypass: true}}]\n");
        assert!(crate::file::from_str(&injected).unwrap().monitor_fx.is_empty());
        let settings = crate::yaml::to_string(&p.monitor_fx).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<Vec<MonitorFx>>(&settings).unwrap(), p.monitor_fx);
        inverse.apply(&mut p).unwrap();
        assert_eq!(p.monitor_fx[1], MonitorFx::default());
    }

    #[test]
    fn monitor_edits_do_not_span_output_pairs_or_project_history() {
        let bypass = |pair| Edit::ChainBypass { owner: Some(TrackId::monitor_chain(pair)), bypass: true };
        for other in [bypass(1), Edit::MasterVolume { db: -3.0 }] {
            let mixed = Edit::Batch(vec![other, Edit::Batch(vec![bypass(0)])]);
            assert!(mixed.touches_monitor_fx());
            assert_eq!(mixed.monitor_pair(), None);
            assert_eq!(mixed.scope(), Scope::Machine);
        }
        assert!(bypass(0).apply(&mut Project::default()).is_err());
    }

    #[test]
    fn an_edit_is_named_as_its_json_keys_it() {
        let id = TrackId(1);
        for e in [Edit::Volume { id, db: -3.0 }, Edit::Batch(Vec::new()), Edit::RemoveTrack { id }] {
            let json = serde_json::to_value(&e).unwrap();
            assert_eq!(json.as_object().and_then(|o| o.keys().next()).map(String::as_str), Some(e.name()));
        }
    }

    #[test]
    fn an_instrument_turns_a_track_on_the_default_input_to_midi_as_reaper_does() {
        use crate::project::{FxSlot, Input};
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.tracks[1].input = Input::Audio { channel: 2, stereo: true };
        let synth = || vec![FxSlot::instrument(crate::Instrument::Synthesizer(Default::default()))];
        for owner in [a, b] {
            Edit::SetFx { owner: Some(owner), fx: synth() }.apply(&mut p).unwrap();
        }
        assert_eq!(p.tracks[0].input, Input::Midi { device: None, channel: 0 });
        assert_eq!(p.tracks[1].input, Input::Audio { channel: 2, stereo: true }, "an input someone chose stays");
    }

    #[test]
    fn the_same_edits_make_the_same_project_everywhere() {
        use crate::project::{FxSlot, Item};
        let edits = |p: &Project| {
            let a = p.tracks[0].id;
            vec![
                Edit::Volume { id: a, db: -3.0 },
                Edit::InsertItem { track: a, index: 0, item: Box::new(Item::audio("a.wav", 1.0, 2.0)) },
                Edit::InsertItem { track: a, index: 1, item: Box::new(Item::audio("b.wav", 4.0, 1.0)) },
                Edit::SetFx { owner: Some(a), fx: vec![FxSlot::builtin(crate::fx::Builtin::new("EQ").expect("EQ")), FxSlot::builtin(crate::fx::Builtin::new("Compressor").expect("Compressor"))] },
                Edit::InsertMarker { index: 0, marker: crate::project::Marker::new(2.0, "Verse") },
                Edit::Batch(vec![Edit::Mute { id: a, on: true }, Edit::Rename { id: a, name: "Gtr".into() }]),
            ]
        };
        let base = with_tracks(2);
        let (mut one, mut two) = (base.clone(), base.clone());
        let mut h = History::default();
        for e in edits(&base) {
            h.apply(&mut one, "x", e.clone()).unwrap();
            e.apply(&mut two).unwrap();
        }
        assert_eq!(one, two, "ids, slot numbers and order come out the same");
        while h.undo(&mut one).is_some() {}
        assert!(one.next_id > base.next_id, "undo never hands an id out again");
        one.next_id = base.next_id;
        assert_eq!(one, base);
    }

    #[test]
    fn personal_and_machine_edits_are_never_shared() {
        let id = TrackId(1);
        assert_eq!(Edit::Solo { id, on: true }.scope(), Scope::Personal);
        assert_eq!(Edit::Arm { id, on: true }.scope(), Scope::Machine);
        assert_eq!(Edit::Mute { id, on: true }.scope(), Scope::Shared);
        assert_eq!(Edit::Batch(vec![Edit::Solo { id, on: true }, Edit::Volume { id, db: 0.0 }]).scope(), Scope::Shared);
        assert_eq!(Edit::Batch(vec![Edit::Solo { id, on: true }, Edit::Arm { id, on: true }]).scope(), Scope::Personal);
    }

    #[test]
    fn squashed_steps_undo_and_redo_together() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        let mut h = History::default();
        h.apply(&mut p, "Mute", Edit::Mute { id: a, on: true }).unwrap();
        let depth = h.depth();
        h.apply(&mut p, "Solo", Edit::Solo { id: b, on: true }).unwrap();
        h.apply(&mut p, "Volume", Edit::Volume { id: b, db: -6.0 }).unwrap();
        h.squash(depth, "Both");
        assert_eq!(h.undo(&mut p), Some("Both"));
        assert!(p.tracks[0].mute && !p.tracks[1].solo && p.tracks[1].volume_db == 0.0);
        h.redo(&mut p);
        assert!(p.tracks[1].solo && p.tracks[1].volume_db == -6.0);
    }

    #[test]
    fn sends_refuse_loops_and_go_when_their_target_does() {
        use crate::project::TrackSend;
        let mut p = with_tracks(3);
        let (a, b, c) = (p.tracks[0].id, p.tracks[1].id, p.tracks[2].id);
        Edit::SetSends { id: a, sends: vec![TrackSend::new(b), TrackSend::new(b)] }.apply(&mut p).unwrap();
        let ids: Vec<_> = p.tracks[0].sends.iter().map(|s| s.id).collect();
        assert!(ids.len() == 2 && ids[0].0 != 0 && ids[0] != ids[1], "two sends to one track, each with an id: {ids:?}");
        Edit::Parent { id: b, parent: Some(c) }.apply(&mut p).unwrap();
        assert!(matches!(Edit::SetSends { id: c, sends: vec![TrackSend::new(a)] }.apply(&mut p), Err(EditError::Cycle)));
        assert!(matches!(Edit::Parent { id: c, parent: Some(a) }.apply(&mut p), Err(EditError::Cycle)));
        assert_eq!(p.process_order(), vec![0, 1, 2]);
        Edit::remove_track(&p, b).apply(&mut p).unwrap();
        assert!(p.tracks[0].sends.is_empty());
    }

    #[test]
    fn sends_are_put_and_dropped_by_id_and_undo() {
        use crate::project::{SendMode, TrackSend};
        let mut p = with_tracks(3);
        let (a, b, c) = (p.tracks[0].id, p.tracks[1].id, p.tracks[2].id);
        Edit::PutSend { id: a, index: None, send: Box::new(TrackSend::new(b)) }.apply(&mut p).unwrap();
        Edit::PutSend { id: a, index: None, send: Box::new(TrackSend { mode: SendMode::PreFx, ..TrackSend::new(c) }) }.apply(&mut p).unwrap();
        let before = p.clone();
        let (first, second) = (p.tracks[0].sends[0].clone(), p.tracks[0].sends[1].id);
        let undo = Edit::PutSend { id: a, index: None, send: Box::new(TrackSend { level_db: 99.0, polarity: true, ..first.clone() }) }.apply(&mut p).unwrap();
        let s = &p.tracks[0].sends[0];
        assert_eq!((s.id, s.level_db, s.polarity), (first.id, crate::mix::MAX_DB, true), "changed in place and clamped");
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before);
        let undo = Edit::DropSend { id: a, send: second }.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].sends.len(), 1);
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert_eq!(Edit::PutSend { id: b, index: None, send: Box::new(TrackSend::new(a)) }.apply(&mut p), Err(EditError::Cycle));
        assert!(Edit::DropSend { id: a, send: crate::project::SendId(999) }.apply(&mut p).is_err());
    }

    #[test]
    fn routes_to_pairs_past_a_track_raise_its_channels_and_undo_lowers_them() {
        use crate::chans::Chans;
        use crate::project::TrackSend;
        let mut p = with_tracks(3);
        let (a, b, c) = (p.tracks[0].id, p.tracks[1].id, p.tracks[2].id);
        let before = p.clone();
        let undo = Edit::PutSend { id: a, index: None, send: Box::new(TrackSend { chans: Chans { from: 0, to: 1 }, ..TrackSend::new(b) }) }.apply(&mut p).unwrap();
        assert_eq!((p.tracks[0].channels, p.tracks[1].channels), (2, 4), "the target is raised to carry 3/4");
        undo.apply(&mut p).unwrap();
        assert_eq!(p.tracks, before.tracks);
        Edit::Parent { id: a, parent: Some(c) }.apply(&mut p).unwrap();
        let undo = Edit::ParentChannels { id: a, chans: Chans { from: 2, to: 90 } }.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].parent_chans, Chans { from: 2, to: 63 }, "kept within 128 channels");
        assert_eq!((p.tracks[0].channels, p.tracks[2].channels), (6, 128));
        undo.apply(&mut p).unwrap();
        assert_eq!((p.tracks[0].channels, p.tracks[2].channels, p.tracks[0].parent_chans), (2, 2, Chans::default()));
        Edit::Channels { id: b, channels: 7 }.apply(&mut p).unwrap();
        assert_eq!(p.tracks[1].channels, 8, "counts are even");
        Edit::Channels { id: b, channels: 200 }.apply(&mut p).unwrap();
        assert_eq!(p.tracks[1].channels, 128);
        let undo = Edit::ParentChannels { id: b, chans: Chans { from: 0, to: 2 } }.apply(&mut p).unwrap();
        assert_eq!(p.master.channels, 6, "a top level track landing on 5/6 raises the master");
        undo.apply(&mut p).unwrap();
        assert_eq!(p.master.channels, 2);
        let undo = Edit::MasterChannels { channels: 9 }.apply(&mut p).unwrap();
        assert_eq!(p.master.channels, 10, "counts are even");
        undo.apply(&mut p).unwrap();
        assert_eq!(p.master.channels, 2);
    }

    #[test]
    fn a_track_height_stays_in_range_and_undoes() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let undo = Edit::Height { id, height: Some(9000.0) }.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].height, Some(crate::project::MAX_TRACK_H));
        undo.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].height, None);
    }

    #[test]
    fn undo_redo_round_trips() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let before = p.clone();
        let mut h = History::default();
        h.apply(&mut p, "Volume", Edit::Volume { id, db: -6.0 }).unwrap();
        h.apply(&mut p, "Mute", Edit::Mute { id, on: true }).unwrap();
        assert!(h.dirty());
        let after = p.clone();
        h.undo(&mut p);
        h.undo(&mut p);
        assert_eq!(p, before);
        h.redo(&mut p);
        h.redo(&mut p);
        assert_eq!(p, after);
    }

    #[test]
    fn moving_an_item_between_tracks_undoes() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.track_mut(a).unwrap().items.push(Item::audio("kick.wav", 1.0, 2.0));
        p.assign_item_ids();
        let before = p.clone();
        let mut h = History::default();
        let edit = Edit::move_item(&p, a, 0, b, 4.0).unwrap();
        h.apply(&mut p, "Move", edit).unwrap();
        assert!(p.track(a).unwrap().items.is_empty());
        assert_eq!(p.track(b).unwrap().items[0].position, 4.0);
        h.undo(&mut p);
        assert_eq!(p, before);
        assert_eq!(Edit::RemoveItem { track: a, index: 3 }.apply(&mut p), Err(EditError::NoItem(a, 3)));
    }

    #[test]
    fn item_groups_form_undo_and_copy_to_new_groups() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.track_mut(a).unwrap().items.push(Item::audio("kick.wav", 1.0, 2.0));
        p.track_mut(b).unwrap().items.push(Item::audio("snare.wav", 1.0, 2.0));
        p.assign_item_ids();
        let ids = [p.tracks[0].items[0].id, p.tracks[1].items[0].id];
        let before = p.clone();
        let mut h = History::default();
        let e = Edit::group_items(&p, &ids).unwrap();
        assert_eq!(e.scope(), Scope::Shared);
        h.apply(&mut p, "Group items", e).unwrap();
        let g = p.tracks[0].items[0].group;
        assert!(g != 0 && p.tracks[1].items[0].group == g && p.next_id > g);
        let moves: Vec<(ItemId, TrackId, f64)> = vec![(ids[0], a, 5.0), (ids[1], b, 5.0)];
        let e = Edit::move_items(&p, &moves, true).unwrap();
        h.apply(&mut p, "Copy", e).unwrap();
        let copies = [p.tracks[0].items[1].group, p.tracks[1].items[1].group];
        assert!(copies[0] != g && copies[0] != 0 && copies[0] == copies[1], "the copies share a group of their own");
        h.undo(&mut p);
        h.undo(&mut p);
        assert_eq!(p.tracks, before.tracks);
        assert!(Edit::group_items(&p, &ids[..1]).is_none(), "a group needs two items");
    }

    #[test]
    fn items_step_through_fixed_lanes_kept_to_the_lanes_there() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.track_mut(a).unwrap().fixed_lanes = Some(crate::project::FixedLanes::new(3));
        p.track_mut(a).unwrap().items = vec![Item::audio("x.wav", 0.0, 1.0), Item { lane: 1, ..Item::audio("y.wav", 2.0, 1.0) }];
        p.assign_item_ids();
        let (x, y) = (p.tracks[0].items[0].id, p.tracks[0].items[1].id);
        Edit::move_items_lanes(&p, &[(x, a, 0.0, 2), (y, a, 2.0, 2)], false).unwrap().apply(&mut p).unwrap();
        let lanes: Vec<(ItemId, u16)> = p.tracks[0].items.iter().map(|i| (i.id, i.lane)).collect();
        assert_eq!(lanes, [(x, 2), (y, 2)]);
        Edit::move_items_lanes(&p, &[(x, b, 0.0, 0)], false).unwrap().apply(&mut p).unwrap();
        assert_eq!(p.tracks[1].items[0].lane, 0, "a track without lanes has only lane 0");
    }

    #[test]
    fn remove_track_lifts_children_and_restores() {
        let mut p = with_tracks(3);
        let (a, b, c) = (p.tracks[0].id, p.tracks[1].id, p.tracks[2].id);
        p.track_mut(b).unwrap().parent = Some(a);
        p.track_mut(c).unwrap().parent = Some(b);
        let before = p.clone();
        let mut h = History::default();
        let edit = Edit::remove_track(&p, b);
        h.apply(&mut p, "Remove", edit).unwrap();
        assert_eq!(p.track(c).unwrap().parent, Some(a));
        assert!(p.track(b).is_none());
        h.undo(&mut p);
        assert_eq!(p, before);
    }

    #[test]
    fn crossfade_partners_are_the_items_crossing_an_edge() {
        let mut p = with_tracks(1);
        let t = &mut p.tracks[0];
        t.items = vec![Item::audio("a.wav", 0.0, 4.0), Item::audio("b.wav", 3.0, 4.0), Item::audio("c.wav", 3.5, 0.2), Item::audio("d.wav", 10.0, 1.0)];
        assert_eq!((t.crossfade_partner(0, true), t.crossfade_partner(1, false)), (Some(1), Some(0)));
        assert_eq!((t.crossfade_partner(0, false), t.crossfade_partner(1, true), t.crossfade_partner(2, true), t.crossfade_partner(3, false)), (None, None, None, None), "c sits inside both, d touches nothing");
        let f = crate::Fade { shape: crate::FadeShape::Linear, curve: 1.0 };
        assert!(f.gain(0.25) > 0.6 && crate::Fade { curve: -1.0, ..f }.gain(0.25) < 0.01 && crate::Fade { curve: 0.0, ..f }.gain(0.25) == 0.25, "a curve bends a fade early or late");
    }

    #[test]
    fn overlapping_items_crossfade() {
        let mut p = with_tracks(1);
        let t = &mut p.tracks[0];
        t.items.push(Item::audio("a.wav", 0.0, 4.0));
        t.items.push(Item::audio("b.wav", 3.0, 4.0));
        t.items.push(Item::audio("c.wav", 4.5, 1.0));
        assert_eq!(t.fades(0), (0.0, 1.0));
        assert_eq!(t.fades(1), (1.0, 0.0), "c sits inside b, so b doesn't fade for it");
        assert_eq!(t.fades(2), (0.0, 0.0));
        t.items[0].fade_in = 3.5;
        let (fi, fo) = t.fades(0);
        assert!((fi + fo - 4.0).abs() < 1e-9 && fi > fo);
        t.items.push(Item::audio("d.wav", 0.5, 2.0));
        t.items.push(Item { muted: true, ..Item::audio("e.wav", 5.0, 3.0) });
        t.items.push(Item::audio("f.wav", 6.5, 2.0));
        let one_by_one: Vec<_> = (0..t.items.len()).map(|k| t.fades(k)).collect();
        assert_eq!(t.fades_all(), one_by_one, "a sweep finds what each item finds alone");
    }

    #[test]
    fn markers_stay_in_order_and_split_cuts_every_crossing_item() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        for at in [4.0, 1.0, 2.0] {
            let index = p.marker_index(at);
            Edit::InsertMarker { index, marker: Marker::new(at, String::new()) }.apply(&mut p).unwrap();
        }
        assert_eq!(p.markers.iter().map(|m| m.position).collect::<Vec<_>>(), vec![1.0, 2.0, 4.0]);
        let before = p.clone();
        let undo = Edit::move_marker(&p, 0, 3.0).unwrap().apply(&mut p).unwrap();
        assert_eq!(p.markers.iter().map(|m| m.position).collect::<Vec<_>>(), vec![2.0, 3.0, 4.0]);
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before);

        p.track_mut(id).unwrap().items.push(Item::audio("a.wav", 0.0, 4.0));
        let undo = Edit::split_items(&p, id, &[1.0, 3.0]).unwrap().apply(&mut p).unwrap();
        let items = &p.track(id).unwrap().items;
        assert_eq!(items.iter().map(|i| (i.position, i.length, i.offset)).collect::<Vec<_>>(), vec![(0.0, 1.0, 0.0), (1.0, 2.0, 1.0), (3.0, 1.0, 3.0)]);
        assert!(Edit::split_items(&p, id, &[5.0]).is_none());
        undo.apply(&mut p).unwrap();
        assert_eq!(p.track(id).unwrap().items.len(), 1);
    }

    #[test]
    fn items_keep_their_ids_and_new_halves_get_fresh_ones() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        Edit::InsertItem { track: a, index: 0, item: Box::new(Item::audio("x.wav", 0.0, 4.0)) }.apply(&mut p).unwrap();
        let id = p.track(a).unwrap().items[0].id;
        assert_ne!(id.0, 0);
        let edit = Edit::move_item(&p, a, 0, b, 1.0).unwrap();
        edit.apply(&mut p).unwrap();
        assert_eq!(p.find_item(id), Some((b, 0)));
        Edit::split_items(&p, b, &[2.0]).unwrap().apply(&mut p).unwrap();
        let items = &p.track(b).unwrap().items;
        assert_eq!(items[0].id, id);
        assert!(items[1].id.0 != 0 && items[1].id != id);
        let mut q = p.clone();
        q.tracks[0].items.push(items[0].clone());
        q.assign_item_ids();
        let mut ids: Vec<_> = q.tracks.iter().flat_map(|t| &t.items).map(|i| i.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn pooled_copies_share_their_notes() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        let note = |pitch| crate::project::Note { start: 0.0, length: 1.0, pitch, velocity: 100, id: 0, muted: false, channel: 0 };
        Edit::InsertItem { track: a, index: 0, item: Box::new(Item::midi(0.0, 2.0, vec![note(60)])) }.apply(&mut p).unwrap();
        Edit::duplicate(&p, a, 0, true).unwrap().apply(&mut p).unwrap();
        Edit::duplicate(&p, a, 0, false).unwrap().apply(&mut p).unwrap();
        let pooled = p.tracks[0].items[2].clone();
        Edit::InsertItem { track: b, index: 0, item: Box::new(pooled) }.apply(&mut p).unwrap();
        let mut edited = p.tracks[0].items[0].clone();
        edited.notes_mut().unwrap().push(note(64));
        Edit::set_item(&p, a, 0, edited).unwrap().apply(&mut p).unwrap();
        let counts = |t: usize| p.tracks[t].items.iter().map(|i| (i.position, i.notes().unwrap().len())).collect::<Vec<_>>();
        assert_eq!(counts(0), vec![(0.0, 2), (2.0, 1), (2.0, 2)]);
        assert_eq!(counts(1), vec![(2.0, 2)]);

        let bend = vec![crate::ExprPoint { at: 0.0, value: 0.0 }, crate::ExprPoint { at: 1.0, value: 2.0 }];
        let undo = Edit::NoteExpression { track: a, index: 0, note: 1, kind: crate::Expr::Pitch, points: bend }.apply(&mut p).unwrap();
        let curved = |p: &Project, t: usize, i: usize| p.tracks[t].items[i].expression().len();
        assert_eq!((curved(&p, 0, 0), curved(&p, 1, 0), curved(&p, 0, 1)), (1, 1, 0), "pooled copies follow");
        assert!(p.tracks[1].items[0].notes().unwrap()[1].id != 0);
        undo.apply(&mut p).unwrap();
        assert_eq!((curved(&p, 0, 0), curved(&p, 1, 0)), (0, 0));
        assert!(Edit::NoteExpression { track: a, index: 0, note: 9, kind: crate::Expr::Pitch, points: Vec::new() }.apply(&mut p).is_err());
    }

    #[test]
    fn comping_plays_another_take_inside_the_selection() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let mut item = Item::audio("a.wav", 0.0, 4.0);
        item.takes.push(crate::project::Take::audio("b.wav"));
        Edit::InsertItem { track: id, index: 0, item: Box::new(item) }.apply(&mut p).unwrap();
        let before = p.clone();
        let undo = Edit::comp(&p, id, 0, 1, (1.0, 2.0)).unwrap().apply(&mut p).unwrap();
        let after = p.clone();
        let redo = undo.apply(&mut p).unwrap();
        assert_eq!(Project { next_id: before.next_id, ..p.clone() }, before, "undo puts the one item back");
        redo.apply(&mut p).unwrap();
        assert_eq!(p, after, "redo makes the same pieces with the same ids");
        let items = &p.track(id).unwrap().items;
        let got: Vec<_> = items.iter().map(|i| (i.position, i.length, i.offset, i.active_take)).collect();
        assert_eq!(got, vec![(0.0, 1.0, 0.0, 0), (1.0, 1.0, 1.0, 1), (2.0, 2.0, 2.0, 0)]);
        Edit::comp(&p, id, 2, 1, (9.0, 9.5)).unwrap().apply(&mut p).unwrap();
        assert_eq!(p.track(id).unwrap().items[2].active_take, 1);
    }

    #[test]
    fn swiping_a_take_comps_across_every_piece_it_crosses() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let mut item = Item::audio("a.wav", 0.0, 4.0);
        item.takes.push(crate::project::Take::audio("b.wav"));
        item.takes.push(crate::project::Take::audio("c.wav"));
        Edit::InsertItem { track: id, index: 0, item: Box::new(item) }.apply(&mut p).unwrap();
        Edit::comp_span(&p, id, 1, (2.5, 1.0)).unwrap().apply(&mut p).unwrap();
        Edit::comp_span(&p, id, 2, (1.5, 3.0)).unwrap().apply(&mut p).unwrap();
        let got: Vec<_> = p.track(id).unwrap().items.iter().map(|i| (i.position, i.length, i.active_take)).collect();
        assert_eq!(got, vec![(0.0, 1.0, 0), (1.0, 0.5, 1), (1.5, 1.0, 2), (2.5, 0.5, 2), (3.0, 1.0, 0)]);
        assert!(Edit::comp_span(&p, id, 2, (1.5, 3.0)).is_none(), "nothing changes the second time");
        assert!(Edit::comp_span(&p, id, 5, (0.0, 4.0)).is_none(), "a take no item has");
    }

    #[test]
    fn parent_cycles_are_rejected() {
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        Edit::Parent { id: b, parent: Some(a) }.apply(&mut p).unwrap();
        assert_eq!(Edit::Parent { id: a, parent: Some(b) }.apply(&mut p), Err(EditError::Cycle));
    }

    fn names(p: &Project) -> Vec<(String, Option<String>)> {
        p.tracks.iter().map(|t| (t.name.clone(), t.parent.and_then(|id| p.track(id)).map(|f| f.name.clone()))).collect()
    }

    fn named(n: usize) -> Project {
        let mut p = with_tracks(n);
        for (i, t) in p.tracks.iter_mut().enumerate() {
            t.name = ((b'A' + i as u8) as char).to_string();
        }
        p
    }

    fn shape(p: &Project) -> Vec<String> {
        names(p).into_iter().map(|(n, f)| f.map_or(n.clone(), |f| format!("{f}/{n}"))).collect()
    }

    #[test]
    fn moving_a_track_down_and_back_up() {
        let mut p = named(4);
        let a = p.tracks[0].id;
        let undo = Edit::move_track_to(&p, a, 3).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["B", "C", "A", "D"]);
        undo.apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["A", "B", "C", "D"]);
        let d = p.tracks[3].id;
        Edit::move_track_to(&p, d, 0).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["D", "A", "B", "C"]);
    }

    #[test]
    fn dropping_a_track_where_it_is_does_nothing() {
        let p = named(3);
        let b = p.tracks[1].id;
        assert!(Edit::move_track_to(&p, b, 1).is_none());
        assert!(Edit::move_track_to(&p, b, 2).is_none());
    }

    #[test]
    fn a_folder_moves_with_its_tracks_and_drops_join_folders() {
        let mut p = named(5);
        let id = |p: &Project, i: usize| p.tracks[i].id;
        let (a, b, c) = (id(&p, 0), id(&p, 1), id(&p, 2));
        Edit::Parent { id: b, parent: Some(a) }.apply(&mut p).unwrap();
        Edit::Parent { id: c, parent: Some(a) }.apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["A", "A/B", "A/C", "D", "E"]);

        Edit::move_track_to(&p, a, 5).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["D", "E", "A", "A/B", "A/C"]);

        let d = p.tracks[0].id;
        Edit::move_track_to(&p, d, 3).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["E", "A", "A/D", "A/B", "A/C"]);

        Edit::move_track_to(&p, d, 0).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["D", "E", "A", "A/B", "A/C"]);
        assert!(Edit::move_track_to(&p, a, 4).is_none());
    }

    #[test]
    fn dragging_deeply_nested_tracks_keeps_every_parent() {
        let mut p = named(17);
        let ids: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
        for (i, &id) in ids.iter().enumerate().skip(1) {
            Edit::move_track_nested(&p, id, i, 1).unwrap().apply(&mut p).unwrap();
            assert_eq!(p.track(id).unwrap().parent, Some(ids[i - 1]));
            assert_eq!(p.depth(id), i);
        }
        Edit::move_track_nested(&p, ids[16], 16, -16).unwrap().apply(&mut p).unwrap();
        assert_eq!(p.depth(ids[16]), 0);
        assert_eq!(p.depth(ids[15]), 15);
    }

    #[test]
    fn a_drag_sideways_nests_a_track_or_takes_it_out() {
        let mut p = named(4);
        let id = |p: &Project, n: &str| p.tracks.iter().find(|t| t.name == n).unwrap().id;
        let (b, c, d) = (id(&p, "B"), id(&p, "C"), id(&p, "D"));
        Edit::move_track_nested(&p, c, 2, 1).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["A", "B", "B/C", "D"], "in place, one deeper goes inside the track above");
        assert_eq!(Edit::nest_range(&p, d, 3), (0, 1, 2), "after a folder's last track it stays in the folder by itself");
        Edit::move_track_nested(&p, d, 0, 5).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["D", "A", "B", "B/C"], "nothing above to go into");
        Edit::move_track_nested(&p, d, 4, 1).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["A", "B", "B/C", "C/D"], "under C, two deep");
        Edit::move_track_nested(&p, d, 4, -5).unwrap().apply(&mut p).unwrap();
        assert_eq!(shape(&p), ["A", "B", "B/C", "D"], "back out to the top at the end");
        assert_eq!(Edit::nest_range(&p, b, 1), (0, 0, 1));
        assert_eq!(Edit::nest_range(&p, d, 2), (1, 1, 1), "between a folder and its first track it can only go inside");
    }

    #[test]
    fn colors_set_by_id_and_undo() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let mut item = Item::audio("a.wav", 0.0, 1.0);
        item.takes.push(item.takes[0].clone());
        p.tracks[0].items.push(item);
        p.assign_item_ids();
        let item = p.tracks[0].items[0].id;
        let before = p.clone();
        let mut h = History::default();
        h.apply(&mut p, "Set track color", Edit::Color { id, color: Some(Rgb(0x112233)), independent: false }).unwrap();
        h.apply(&mut p, "Set item color", Edit::ItemColor { id: item, color: Some(Rgb(0x445566)) }).unwrap();
        h.apply(&mut p, "Set take color", Edit::TakeColor { id: item, take: 1, color: Some(Rgb(0x778899)) }).unwrap();
        let t = &p.tracks[0];
        assert_eq!((t.color, t.items[0].color, t.items[0].takes[0].color, t.items[0].takes[1].color), (Some(Rgb(0x112233)), Some(Rgb(0x445566)), None, Some(Rgb(0x778899))));
        assert!(Edit::TakeColor { id: item, take: 2, color: None }.apply(&mut p.clone()).is_err(), "no such take");
        assert!(Edit::ItemColor { id: ItemId(999), color: None }.apply(&mut p.clone()).is_err(), "no such item");
        assert_eq!(Edit::ItemColor { id: item, color: None }.scope(), Scope::Shared);
        while h.undo(&mut p).is_some() {}
        assert_eq!(p, before);
    }

    #[test]
    fn groups_come_and_go_with_their_members_and_undo() {
        use crate::group::{Group, GroupId, Membership, Role};
        let mut p = with_tracks(2);
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        let before = p.clone();
        let mut h = History::default();
        h.apply(&mut p, "Group", Edit::PutGroup { index: 0, group: Group { id: GroupId(0), name: "Drums".into(), color: Rgb(0xFF0000), on: true } }).unwrap();
        let g = p.groups[0].id;
        assert_ne!(g.0, 0);
        assert!(Edit::SetMembership { id: a, membership: Membership::all(GroupId(999)) }.apply(&mut p.clone()).is_err(), "no such group");
        h.apply(&mut p, "Join", Edit::SetMembership { id: a, membership: Membership::all(g) }).unwrap();
        h.apply(&mut p, "Join", Edit::SetMembership { id: b, membership: Membership { volume: Some(Role::Follow), ..Membership::new(g) } }).unwrap();
        assert_eq!(p.tracks[1].groups.len(), 1);
        h.apply(&mut p, "Leave", Edit::SetMembership { id: b, membership: Membership::new(g) }).unwrap();
        assert!(p.tracks[1].groups.is_empty(), "taking part in nothing leaves");
        let joined = p.clone();
        h.apply(&mut p, "Drop", Edit::DropGroup { id: g }).unwrap();
        assert!(p.groups.is_empty() && p.tracks[0].groups.is_empty());
        h.undo(&mut p);
        assert_eq!(p, joined, "dropping undoes with the members");
        while h.undo(&mut p).is_some() {}
        p.next_id = before.next_id;
        assert_eq!(p, before);
        assert_eq!(Edit::PutGroup { index: 0, group: Group { id: GroupId(0), name: String::new(), color: Rgb(0), on: true } }.scope(), Scope::Shared);
        assert_eq!(Edit::SoloPlain { id: a, on: true }.scope(), Scope::Personal);
        assert_eq!(Edit::ShowInMixer { id: a, on: false }.scope(), Scope::Personal);
    }

    #[test]
    fn failed_batch_rolls_back() {
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let before = p.clone();
        let r = Edit::Batch(vec![Edit::Mute { id, on: true }, Edit::Solo { id: TrackId(999), on: true }]).apply(&mut p);
        assert!(r.is_err());
        assert_eq!(p, before);
    }

    #[test]
    fn strip_controls_are_shared_meters_and_master_mono_are_personal_and_all_undo() {
        use crate::strip::{Metering, MonoMode, PanLaw, PanMode};
        let mut p = with_tracks(1);
        let id = p.tracks[0].id;
        let before = p.clone();
        let edits = vec![
            Edit::Polarity { id, on: true },
            Edit::PanMode { id, mode: PanMode::Dual },
            Edit::Width { id, width: 3.0 },
            Edit::DualPan { id, pan: [-2.0, 0.5] },
            Edit::PanLaw { id, law: Some(PanLaw::Minus6) },
            Edit::ProjectPanLaw { law: PanLaw::Flat },
            Edit::ParentSend { id, on: false },
            Edit::MasterMute { on: true },
            Edit::MasterPolarity { on: true },
            Edit::MasterAutomation { lanes: vec![crate::automation::Lane::new(crate::automation::Target::Pan), crate::automation::Lane::new(crate::automation::Target::Param { fx: 1, param: 0 })] },
            Edit::MasterAutoMode { mode: crate::automation::Mode::Latch },
        ];
        assert!(edits.iter().all(|e| e.scope() == Scope::Shared));
        assert_eq!(Edit::Meter { id, meter: Metering { pre_fader: true, rms: false } }.scope(), Scope::Personal);
        assert_eq!(Edit::MasterMono { mode: MonoMode::Mono }.scope(), Scope::Personal);
        assert_eq!(Edit::MasterShowAutomation { on: true }.scope(), Scope::Personal);
        assert_eq!(Edit::MasterShowInArrange { on: false }.scope(), Scope::Personal);
        assert_eq!(Edit::MasterShowInMixer { on: false }.scope(), Scope::Personal);
        let mut h = History::default();
        for e in edits {
            h.apply(&mut p, "x", e).unwrap();
        }
        let t = &p.tracks[0];
        assert_eq!((t.width, t.dual_pan, t.parent_send), (1.0, [-1.0, 0.5], false), "kept in range");
        assert_eq!(p.master.automation.len(), 1, "a parameter with no matching master effect is rejected");
        assert_eq!(p.master.auto_mode, crate::automation::Mode::Latch);
        while h.undo(&mut p).is_some() {}
        assert_eq!(p, before);
    }
}
