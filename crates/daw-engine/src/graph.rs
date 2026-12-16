use crate::instrument::Voices;
pub use crate::over::Overs;
use daw_core::strip::Gains;
use daw_core::{Project, SendMode, TrackId, mix};
use std::collections::HashMap;
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

pub const MAX_BLOCK: usize = 256;

pub type Buffer = [f32; MAX_BLOCK * 2];

/// A MIDI message at a timeline frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiEvent {
    /// Native pitch outside the MIDI wheel range, in cents. Zero uses the MIDI bytes.
    pub wide_cents: i16,
    pub frame: i64,
    pub message: [u8; 3],
}

impl MidiEvent {
    pub fn note(frame: i64, pitch: u8, velocity: u8) -> Self {
        Self::note_on(frame, 0, pitch, velocity)
    }

    /// A note on, or off with no velocity, on `channel`.
    pub fn note_on(frame: i64, channel: u8, pitch: u8, velocity: u8) -> Self {
        let ch = channel & 0x0F;
        MidiEvent { wide_cents: 0, frame, message: if velocity > 0 { [0x90 | ch, pitch, velocity] } else { [0x80 | ch, pitch, 0] } }
    }

    /// Note offs first, then controllers, then note ons.
    fn order(&self) -> (i64, u8) {
        let rank = match self.message[0] & 0xF0 {
            0x80 => 0,
            0x90 if self.message[2] == 0 => 0,
            0x90 => 2,
            _ => 1,
        };
        (self.frame, rank)
    }

    pub fn is_controller(&self) -> bool {
        matches!(self.message[0] & 0xF0, 0xB0 | 0xD0 | 0xE0)
    }

    /// A per-note expression value as MPE sends it on a member channel.
    pub fn expression(frame: i64, channel: u8, kind: daw_core::Expr, value: f32) -> Self {
        use daw_core::Expr;
        let ch = channel & 0x0F;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 127.0).round() as u8;
        let message = match kind {
            Expr::Pitch => {
                let v = (8192.0 + value / daw_core::expression::PITCH_RANGE * 8192.0).round().clamp(0.0, 16383.0) as u16;
                [0xE0 | ch, (v & 0x7F) as u8, (v >> 7) as u8]
            }
            Expr::Pressure => [0xD0 | ch, byte(value), 0],
            Expr::Timbre => [0xB0 | ch, 74, byte(value)],
        };
        MidiEvent { frame, message, wide_cents: if kind == Expr::Pitch { daw_core::expression::wide_cents(value) } else { 0 } }
    }
}

/// The events of `midi`, in time order, from `pos` up to `end`.
pub fn window(midi: &[MidiEvent], pos: i64, end: i64) -> &[MidiEvent] {
    let first = midi.partition_point(|e| e.frame < pos);
    let rest = &midi[first..];
    &rest[..rest.partition_point(|e| e.frame < end)]
}

struct NoteSpan {
    on: MidiEvent,
    end: i64,
    furthest_end: i64,
}

/// Built with the graph, never on the audio thread. Each controller lane
/// stores indices into the sorted timeline so seeking needs no scratch buffer.
pub(crate) struct NoteChase {
    notes: Vec<NoteSpan>,
    expression: Vec<Vec<usize>>,
}

impl NoteChase {
    fn compile(midi: &mut [MidiEvent]) -> Option<Box<Self>> {
        // Both ordinary and MPE clips emit each on/off pair together before
        // sorting. Preserve the exact end even for overlapping unisons.
        let mut notes = Vec::new();
        for pair in midi.windows(2) {
            let [on, off] = [pair[0], pair[1]];
            if on.message[0] & 0xf0 != 0x90 { continue; }
            debug_assert_eq!(off.message[..2], [on.message[0] - 0x10, on.message[1]]);
            notes.push(NoteSpan { on, end: off.frame, furthest_end: off.frame });
        }
        midi.sort_by_key(MidiEvent::order);
        if notes.is_empty() { return None; }
        notes.sort_by_key(|n| n.on.frame);
        let mut furthest = i64::MIN;
        for n in &mut notes {
            furthest = furthest.max(n.end);
            n.furthest_end = furthest;
        }
        let mut lanes = std::collections::BTreeMap::<u8, Vec<usize>>::new();
        for (i, event) in midi.iter().enumerate() {
            let [status, key, _] = event.message;
            if matches!(status & 0xf0, 0xd0 | 0xe0) || (status & 0xf0 == 0xb0 && key == 74) {
                lanes.entry(status).or_default().push(i);
            }
        }
        Some(Box::new(Self { notes, expression: lanes.into_values().collect() }))
    }

    pub(crate) fn emit(&self, midi: &[MidiEvent], pos: i64, mut send: impl FnMut(MidiEvent)) {
        let end = self.notes.partition_point(|n| n.on.frame < pos);
        let start = self.notes[..end].partition_point(|n| n.furthest_end <= pos);
        let held = &self.notes[start..end];
        if held.is_empty() { return; }
        let channels = held.iter().filter(|n| n.end > pos).fold(0u16, |mask, n| mask | (1 << (n.on.message[0] & 15)));
        for lane in &self.expression {
            let i = lane.partition_point(|&i| midi[i].frame < pos);
            if i > 0 {
                let event = midi[lane[i - 1]];
                if channels & (1 << (event.message[0] & 15)) != 0 {
                    send(MidiEvent { frame: pos, ..event });
                }
            }
        }
        for note in held.iter().filter(|n| n.end > pos) {
            send(MidiEvent { frame: pos, ..note.on });
        }
    }
}

/// How finely an expression curve is sent between its points, in beats.
const EXPRESSION_STEP: f64 = 1.0 / 64.0;

/// Allocate across a track, not per item. The note IDs used to find curves are
/// local to an item, but the receiving instrument shares one member channel pool.
fn mpe<'a>(items: impl Iterator<Item = &'a daw_core::Item>, tempo: &daw_core::TempoMap, frames: &dyn Fn(f64) -> i64, midi: &mut Vec<MidiEvent>) {
    let mut pending = Vec::new();
    for item in items.filter(|i| !i.expression().is_empty()) {
        let mut curves: HashMap<_, [Option<&daw_core::NoteExpression>; 3]> = HashMap::new();
        for e in item.expression() {
            curves.entry(e.note).or_default()[e.kind as usize].get_or_insert(e);
        }
        let clock = item.note_clock(tempo);
        for &n in item.played_notes(tempo).iter().filter(|n| !n.muted && item.midi_channel.plays(n.channel)) {
            let secs = clock.secs(n.start);
            let start = frames(secs.max(item.position));
            let end = frames(clock.secs(n.start + n.length).min(item.end()));
            if end <= start { continue; }
            let offset = if secs < item.position { (clock.qn(item.position) - n.start).max(0.) } else { 0. };
            let mine = curves.get(&n.id).filter(|_| n.id != 0).copied().unwrap_or_default();
            pending.push((start, end, clock, n, offset, mine));
        }
    }
    if pending.is_empty() { return; }
    // A plain clip may address a member explicitly. Leave its channel alone
    // for the whole track so a lingering bend cannot detune that clip later.
    let mut free_at = [i64::MIN; 15];
    for event in midi.iter() {
        let channel = event.message[0] & 15;
        let status = event.message[0] & 0xf0;
        if channel != 0 && (matches!(status, 0x90 | 0xd0 | 0xe0) || (status == 0xb0 && event.message[1] == 74)) {
            free_at[channel as usize - 1] = i64::MAX;
        }
    }
    pending.sort_by_key(|&(start, _, _, _, _, _)| start);
    for (start, end, clock, n, offset, mine) in pending {
        // Preserve held notes at capacity. A plain overflow note on the
        // manager channel cannot overwrite a sounding note's pitch curve.
        let member = (0..15).min_by_key(|&c| free_at[c]).filter(|&c| free_at[c] <= start);
        let ch = member.map_or(0, |c| c as u8 + 1);
        midi.push(MidiEvent::note_on(start, ch, n.pitch, n.velocity.clamp(1, 127)));
        midi.push(MidiEvent { wide_cents: 0, frame: end, message: [0x80 | ch, n.pitch, n.release_velocity.min(127)] });
        let Some(c) = member else { continue };
        free_at[c] = end;
        for kind in daw_core::Expr::ALL {
            let curve = mine[kind as usize];
            let initial = curve.map_or(kind.neutral(), |c| c.value_at(offset));
            let mut last = MidiEvent::expression(start, ch, kind, initial);
            midi.push(last);
            let Some(curve) = curve else { continue };
            // Sample each segment up to its exact breakpoint. A short bend
            // between two regular ticks must not disappear. Skip flat spans.
            'segments: for pair in curve.points.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                if b.at <= offset || a.value == b.value { continue; }
                let mut at = a.at.max(offset);
                while at < b.at {
                    let next = (at + EXPRESSION_STEP).min(b.at);
                    if next <= at || next >= n.length { break 'segments; }
                    at = next;
                    let frame = frames(clock.secs(n.start + at));
                    if frame >= end { break 'segments; }
                    let value = daw_core::expression::segment_value(a, b, at);
                    let event = MidiEvent::expression(frame, ch, kind, value);
                    if event.message != last.message || event.wide_cents != last.wide_cents {
                        midi.push(event);
                        last = event;
                    }
                }
            }
        }
    }
}

/// An item's controllers on the channels it plays, each glide between points that aren't
/// square sent as the value changes along its shape, as the host plays CC shapes. A looped
/// source's play every pass.
fn controllers<T: daw_core::Timing>(item: &daw_core::Item, tempo: &T, frames: &dyn Fn(f64) -> i64, midi: &mut Vec<MidiEvent>) {
    let clock = item.note_clock(tempo);
    let cc = item.played_cc(tempo);
    let cc = cc.as_ref();
    let (from, to) = (item.position - 1e-9, item.end());
    for (k, c) in cc.iter().enumerate() {
        let Some(ch) = item.midi_channel.map(c.channel) else { continue };
        let at = clock.secs(c.beat);
        if at >= from && at < to {
            midi.push(MidiEvent { wide_cents: 0, frame: frames(at.max(item.position)), message: daw_core::Cc::message_of(c.controller, c.value, ch) });
        }
        for (beat, v) in daw_core::Cc::glide(cc, k) {
            let secs = clock.secs(beat);
            if secs >= from && secs < to {
                midi.push(MidiEvent { wide_cents: 0, frame: frames(secs.max(item.position)), message: daw_core::Cc::message_of(c.controller, v, ch) });
            }
        }
    }
}

pub struct Node {
    pub track: TrackId,
    pub slot: usize,
    pub gain: Gains,
    /// The folder it plays through, when it plays through one.
    pub parent: Option<usize>,
    /// Plays into the master: it sends up and has no folder.
    pub to_master: bool,
    pub audible: bool,
    /// Plain playback with no live, MIDI or stateful source that needs transport continuity.
    pub can_rest_source: bool,
    /// Per-track tail while transport is stopped, independent of other active tracks.
    pub(crate) idle: crate::processor::Idle,
    pub items: Vec<Region>,
    /// Its click source items.
    pub clicks: Vec<ClickRegion>,
    /// Input channels heard through the track: left, and right when stereo.
    pub input: Option<(usize, Option<usize>)>,
    /// Mix the items and input to mono before the effects.
    pub mono: bool,
    /// The track's notes and controllers in time order, offs before ons at the same frame.
    pub midi: Vec<MidiEvent>,
    pub(crate) chase: Option<Box<NoteChase>>,
    /// The controllers in `midi`, for an instrument to catch up on after a jump.
    pub controllers: Vec<MidiEvent>,
    /// Where the graph this one replaces had the track, set by the engine.
    pub prev: Option<usize>,
    /// Armed with an instrument and a MIDI input, so it plays what that input hears: the port
    /// and channel, as [`daw_core::Input::midi_filter`].
    pub live: Option<(u32, u8)>,
    /// The external port and channel the track's MIDI goes to, set by the engine.
    pub out: Option<(u8, u8)>,
    /// The track's effects, each with its slot in the chain.
    pub fx: Vec<(usize, Stage)>,
    /// How much of each effect in `fx` is heard over what it was given, by place.
    pub wet: Box<[f32]>,
    /// Each effect in `fx` that stops on silence, and how long it's been silent, by place.
    pub quiet: Box<[Quiet]>,
    /// Its chain's latency counts toward compensation, as its chain PDC mode says.
    pub compensates: bool,
    /// Each effect in `fx` that runs oversampled, by place.
    pub over: Overs,
    /// How sound runs between them when the chain is drawn as a graph rather than a line.
    pub flow: Option<Box<crate::flow::Flow>>,
    /// The fader, pan and polarity, for automation to move.
    pub stage: daw_core::strip::Stage,
    pub auto: Vec<Auto>,
    pub sends: Vec<Send>,
    /// MIDI for the track's plugins in the block being worked out, with room set aside so the
    /// audio thread never grows it. Empty with no room when the track has no plugins.
    pub events: Vec<daw_host::Event>,
    /// What its chain's plugins passed on in the block, with the SysEx bytes it points into,
    /// for its MIDI output: room is made when it has one. `passes_midi` says the chain has a
    /// plugin that passes MIDI on, so the output plays this rather than the track's notes.
    pub sent: Vec<daw_host::Event>,
    pub sent_sysex: Vec<u8>,
    pub passes_midi: bool,
    /// Its fader's work this block when its own thread did it, as nothing needed its sound
    /// before the fader in between, for the audio thread to read the meters from.
    pub(crate) faded: Option<crate::processor::Measured>,
    /// Nanoseconds its threads spent on its sources and its chain this block, for the audio
    /// thread to add to its cost cell: neighboring cells share a cache line, which threads
    /// would fight over.
    pub(crate) took: (u64, u64),
    /// Holds back the track's own items and input to line up with folder children
    /// or sends that reach it later through plugins with latency.
    pub source_delay: Option<Delay>,
    /// Holds back the track's output to its folder or the master, to line up with slower paths.
    pub out_delay: Option<Delay>,
    /// Frames of plugin latency from the track's sources to its output.
    /// Where the track's cells start in [`Graph::costs`]: the track, then each effect.
    pub cost: usize,
    /// Frames its sound is held back so it lines up with later plugins elsewhere.
    pub compensation: usize,
    pub input_latency: usize,
    pub stage_inputs: Vec<usize>,
    pub latency: usize,
    /// Effects driven by another track's sound.
    pub keys: Vec<Key>,
    /// The device output pairs it also plays straight to, each with its gain and the track's
    /// pair it plays.
    pub hw: Vec<(usize, [f32; 2], usize)>,
    /// Plugins' extra outputs that other tracks play.
    pub outs: Vec<PluginOut>,
    /// Heard only through a soloed track it feeds: its way to the master and devices is quiet,
    /// and into its folder too unless this is true.
    pub feeding: Option<bool>,
    /// The VCA leads whose fader, pan, mute and their automation scale this track's gain.
    pub vca: Vec<VcaLead>,
    /// The pair it plays into its folder or the master from, and the folder's pair it lands on.
    pub parent_chans: (usize, usize),
    /// Stretchers for its items to borrow as they play, made by the engine.
    // Boxed so one moves between items on the audio thread as a pointer.
    #[allow(clippy::vec_box)]
    pub voices: Vec<Box<crate::stretch::Voice>>,
}

/// A VCA lead as its followers hear it.
pub struct VcaLead {
    pub volume_db: f32,
    pub pan: f32,
    /// Its volume, pan and mute lanes.
    pub auto: Vec<Auto>,
    /// It scales the follower's sound before its effects, by its volume and mute alone.
    pub pre_fx: bool,
}

/// How a track's solo state and VCA leads reach the graph, by track index.
fn hearing(project: &Project, routing: &daw_core::Routing) -> (Vec<bool>, Vec<Option<bool>>, Vec<Vec<usize>>) {
    let hear = mix::hearing(routing);
    let audible = hear.iter().map(|h| *h != mix::Hear::Silent).collect();
    let feeding = hear.iter().map(|h| if let mix::Hear::Feeding { folder } = h { Some(*folder) } else { None }).collect();
    let vca = daw_core::group::any_vca(&project.tracks, &project.groups);
    let leads = (0..project.tracks.len()).map(|k| if vca { daw_core::group::vca_leads(&project.tracks, &project.groups, k) } else { Vec::new() }).collect();
    (audible, feeding, leads)
}

/// A track's fader and pan with its VCA leads' added.
fn vca_stage(mut stage: daw_core::strip::Stage, leads: &[usize], tracks: &[daw_core::Track], groups: &[daw_core::group::Group], k: usize) -> daw_core::strip::Stage {
    for l in leads.iter().filter(|&&j| !daw_core::group::vca_pre_fx(tracks, groups, k, j)).filter_map(|&j| tracks.get(j)) {
        stage.db = add_db(stage.db, l.volume_db);
        stage.pan += l.pan;
    }
    stage.pan = mix::clamp_pan(stage.pan);
    stage
}

/// Two fader levels added, silent if either is.
fn add_db(a: f32, b: f32) -> f32 {
    if a <= mix::MIN_DB || b <= mix::MIN_DB { mix::MIN_DB } else { a + b }
}

/// A plugin's extra output pair that another track plays: the plugin's slot in the chain, the
/// pair, and the track's slot.
pub struct PluginOut {
    pub stage: usize,
    pub pair: usize,
    pub to: usize,
}

/// Device output pairs a track can play straight to.
pub const OUT_PAIRS: usize = daw_core::chans::MAX_PAIRS as usize;

/// An effect in a chain keyed from a track's channels: its slot, the track's slot (its own
/// for a key from its own pairs past 1/2), and the pair.
pub struct Key {
    pub delay: Option<Delay>,
    pub stage: usize,
    pub from: usize,
    pub pair: usize,
}

/// New mix settings for the running graph when nothing else changed: fader, pan, mute and solo,
/// send levels and built-in effect settings, so the graph isn't built again.
pub struct Mix {
    pub generation: u64,
    pub master: Gains,
    pub master_stage: daw_core::strip::MasterStage,
    pub master_fx: Vec<Option<daw_core::Builtin>>,
    pub master_mods: Vec<Modulation>,
    /// By track index.
    pub nodes: Vec<NodeMix>,
    pub master_outs: MasterOuts,
    pub master_flow: Option<Box<[f32]>>,
    monitors: Vec<MonitorMix>,
}

struct MonitorMix {
    fx: Vec<Option<daw_core::Builtin>>,
    mods: Vec<Modulation>,
    flow: Option<Box<[f32]>>,
}

/// The master's gain to each device output pair and the master's pair it plays there, or none
/// where it doesn't play.
pub type MasterOuts = [Option<([f32; 2], usize)>; OUT_PAIRS];

/// Which slots of each chain have a stage, by track index then the master, as last built.
#[derive(Clone, Default)]
pub struct Staged {
    pub tracks: Vec<Vec<usize>>,
    regions: Vec<Vec<daw_core::ItemId>>,
    pub master: Vec<usize>,
    monitors: Vec<Vec<usize>>,
}

impl Staged {
    pub fn region(&self, slot: usize, id: daw_core::ItemId) -> Option<usize> {
        let ids = self.regions.get(slot)?;
        let mut matches = ids.iter().enumerate().filter(|(_, i)| **i == id);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    pub fn of(g: &Graph, tracks: usize) -> Staged {
        let monitors = g.monitors.iter().map(|m| crate::flow::staged(&m.fx)).collect();
        let mut s = Staged { monitors, tracks: vec![Vec::new(); tracks], regions: vec![Vec::new(); tracks], master: crate::flow::staged(&g.master_fx) };
        for n in &g.nodes {
            if let Some(t) = s.tracks.get_mut(n.slot) {
                *t = crate::flow::staged(&n.fx);
                s.regions[n.slot] = n.items.iter().map(|r| r.live.item).collect();
            }
        }
        s
    }
}

/// A send's settings as a [`Mix`] carries them.
pub struct SendMix {
    pub id: daw_core::SendId,
    pub gain: [f32; 2],
    pub level_db: f32,
    pub pan: f32,
    pub polarity: bool,
}

pub struct NodeMix {
    pub gain: Gains,
    pub audible: bool,
    pub feeding: Option<bool>,
    /// Each VCA lead's fader and pan, in the node's order.
    pub vca: Vec<(f32, f32)>,
    pub stage: daw_core::strip::Stage,
    pub sends: Vec<SendMix>,
    /// Each device output pair's gain, in [`Node::hw`]'s order.
    pub hw: Vec<[f32; 2]>,
    /// Each chain slot's built-in settings.
    pub fx: Vec<Option<daw_core::Builtin>>,
    /// Each chain slot's modulation, where it changed.
    pub mods: Vec<Modulation>,
    /// Each chain slot's synthesizer parameter values, where they changed.
    pub synths: Vec<Option<Box<SynthValues>>>,
    /// The levels of the chain's cables, when it's a graph.
    pub flow: Option<Box<[f32]>>,
}

pub type SynthValues = [f32; daw_core::synthesizer::PARAM_COUNT];

/// The parameter values of each synthesizer in `slots` that differs from `before`'s.
fn synth_values(slots: &[daw_core::FxSlot], before: &[daw_core::FxSlot]) -> Vec<Option<Box<SynthValues>>> {
    slots
        .iter()
        .zip(before)
        .map(|(s, b)| match (&s.instrument, &b.instrument) {
            (Some(daw_core::Instrument::Synthesizer(x)), Some(daw_core::Instrument::Synthesizer(y))) if x != y => Some(Box::new(x.values())),
            _ => None,
        })
        .collect()
}

/// Whether two slots' instruments are the same, or synthesizers differing only in values.
fn instrument_light(a: &Option<daw_core::Instrument>, b: &Option<daw_core::Instrument>) -> bool {
    match (a, b) {
        (Some(daw_core::Instrument::Synthesizer(x)), Some(daw_core::Instrument::Synthesizer(y))) => x == y || x.differs_only_in_values(y),
        _ => a == b,
    }
}

/// A slot's modulation as a [`Mix`] carries it: a new modulator, or none to take it away.
pub enum Modulation {
    Same,
    New(Option<Box<daw_dsp::modulate::Modulator>>),
}

fn modulations(slots: &[daw_core::FxSlot], before: &[daw_core::FxSlot], rate: f32, os: daw_core::fx::Oversampling) -> Vec<Modulation> {
    slots
        .iter()
        .enumerate()
        .map(|(k, s)| match before.get(k) {
            Some(b) if b.modulation == s.modulation => Modulation::Same,
            _ => Modulation::New((!s.modulation.is_empty()).then(|| Box::new(daw_dsp::modulate::Modulator::new(&s.modulation, rate * s.rate_factor(os) as f32)))),
        })
        .collect()
}

impl Mix {
    /// The settings `project` carries; modulators are built only where they differ from
    /// `before`, which differs from it only in the mix (see [`mix_only`]).
    pub fn new(project: &Project, before: &Project, generation: u64, rate: f32, staged: &Staged) -> Mix {
        let routing = project.routing();
        let (audible, feeding, leads) = hearing(project, &routing);
        let nodes = project.tracks
            .iter()
            .zip(&before.tracks)
            .zip(audible.into_iter().zip(feeding).zip(leads))
            .enumerate()
            .map(|(i, ((t, b), ((audible, feeding), leads)))| NodeMix {
                flow: crate::flow::gains(&t.fx, staged.tracks.get(i).map_or(&[][..], Vec::as_slice)),
                gain: vca_stage(t.stage(project.pan_law), &leads, &project.tracks, &project.groups, i).gains(),
                audible,
                feeding,
                vca: leads.iter().map(|&j| (project.tracks[j].volume_db, project.tracks[j].pan)).collect(),
                stage: t.stage(project.pan_law),
                sends: t.sends.iter().map(|s| SendMix { id: s.id, gain: s.gain(), level_db: s.level_db, pan: s.pan, polarity: s.polarity }).collect(),
                hw: hw_outs(&t.output.pairs).map(|(_, g, _)| g).collect(),
                fx: t.fx.iter().map(|s| s.builtin).collect(),
                mods: modulations(&t.fx, &b.fx, rate, t.fx_oversample),
                synths: synth_values(&t.fx, &b.fx),
            })
            .collect();
        let master_mods = modulations(&project.master.fx, &before.master.fx, rate, project.master.fx_oversample);
        let master_stage = project.master.strip();
        let master_flow = crate::flow::gains(&project.master.fx, &staged.master);
        let monitors = project.monitor_fx.iter().zip(&before.monitor_fx).zip(&staged.monitors)
            .map(|((m, old), slots)| MonitorMix {
                fx: m.fx.iter().map(|s| s.builtin).collect(),
                mods: modulations(&m.fx, &old.fx, rate, m.fx_oversample),
                flow: crate::flow::gains(&m.fx, slots),
            }).collect();
        Mix { generation, monitors, master: master_stage.gains_at([], 0.0), master_stage, master_fx: project.master.fx.iter().map(|s| s.builtin).collect(), master_mods, nodes, master_outs: master_outs(&project.master.outputs, project.master.pairs() as usize), master_flow }
    }

    /// Put these settings into the running graph. Never allocates: replaced modulators stay
    /// in the mix, which is freed off the audio thread.
    pub fn apply(&mut self, g: &mut Graph) {
        g.generation = self.generation;
        g.master = self.master;
        g.master_stage = self.master_stage;
        g.master_outs = self.master_outs;
        for (m, update) in g.monitors.iter_mut().zip(&mut self.monitors) {
            configure(&mut m.fx, &update.fx, &mut update.mods);
            if let (Some(f), Some(gains)) = (m.flow.as_deref_mut(), update.flow.as_deref()) {
                f.set_gains(gains);
            }
        }
        configure(&mut g.master_fx, &self.master_fx, &mut self.master_mods);
        if let (Some(f), Some(gains)) = (g.master_flow.as_deref_mut(), self.master_flow.as_deref()) {
            f.set_gains(gains);
        }
        for node in g.nodes.iter_mut() {
            let Some(n) = self.nodes.get_mut(node.slot) else { continue };
            node.gain = n.gain;
            node.audible = n.audible;
            node.feeding = n.feeding;
            for (l, &(db, pan)) in node.vca.iter_mut().zip(&n.vca) {
                l.volume_db = db;
                l.pan = pan;
            }
            node.stage = n.stage;
            for s in node.sends.iter_mut() {
                if let Some(m) = n.sends.iter().find(|m| m.id == s.id) {
                    (s.gain, s.level_db, s.pan, s.polarity) = (m.gain, m.level_db, m.pan, m.polarity);
                }
            }
            for ((_, gain, _), new) in node.hw.iter_mut().zip(&n.hw) {
                *gain = *new;
            }
            configure(&mut node.fx, &n.fx, &mut n.mods);
            if let (Some(f), Some(gains)) = (node.flow.as_deref_mut(), n.flow.as_deref()) {
                f.set_gains(gains);
            }
            for (k, stage) in node.fx.iter_mut() {
                if let (Stage::Instrument(v), Some(Some(values))) = (stage, n.synths.get(*k)) {
                    v.set_values(values);
                }
            }
        }
    }
}

fn configure(chain: &mut [(usize, Stage)], settings: &[Option<daw_core::Builtin>], mods: &mut [Modulation]) {
    for (k, stage) in chain.iter_mut() {
        let Stage::Builtin(fx) = stage else { continue };
        if let Some(Modulation::New(m)) = mods.get_mut(*k) {
            fx.swap_modulation(m);
        }
        if let Some(Some(b)) = settings.get(*k)
            && fx.settings() != b
        {
            fx.configure(b);
        }
    }
}

/// Whether `a` and `b` differ only in what a [`Mix`] carries, so the running graph can take
/// the change without being built again.
pub fn mix_only(a: &Project, b: &Project) -> bool {
    let slot = |x: &daw_core::FxSlot, y: &daw_core::FxSlot| {
        x.id == y.id && x.key_pair == y.key_pair && x.bypass == y.bypass && x.wet == y.wet && x.auto_bypass == y.auto_bypass && x.impulse == y.impulse && x.model == y.model && instrument_light(&x.instrument, &y.instrument) && x.modulation.hears_notes() == y.modulation.hears_notes() && x.modulation.hears_key() == y.modulation.hears_key() && x.sidechain == y.sidechain && x.inputs.len() == y.inputs.len() && x.inputs.iter().zip(&y.inputs).all(|(a, b)| a.from == b.from && a.chans == b.chans) && x.out == y.out && x.out_chans == y.out_chans && x.pins == y.pins && x.format == y.format && x.oversample == y.oversample && x.container_oversample == y.container_oversample && x.plugin == y.plugin && x.mods == y.mods && x.builtin.as_ref().map(|b| (std::mem::discriminant(b), b.latency_key())) == y.builtin.as_ref().map(|b| (std::mem::discriminant(b), b.latency_key()))
    };
    // A plain line has no gain taps. The first or last non-unity output
    // level can switch between that fast path and a routed chain.
    let chain = |x: &[daw_core::FxSlot], y: &[daw_core::FxSlot]| {
        x.len() == y.len() && daw_core::flow::is_plain(x) == daw_core::flow::is_plain(y) && x.iter().zip(y).all(|(x, y)| slot(x, y))
    };
    let track = |x: &daw_core::Track, y: &daw_core::Track| {
        x.id == y.id
            && x.parent == y.parent
            && x.armed == y.armed
            && x.monitor == y.monitor
            && x.mono == y.mono
            && x.input == y.input
            && x.midi_out == y.midi_out
            && same_pairs(&x.output.pairs, &y.output.pairs)
            && x.plugin_out == y.plugin_out
            && x.parent_send == y.parent_send
            && x.channels == y.channels
            && x.parent_chans == y.parent_chans
            && x.fixed_lanes == y.fixed_lanes
            && x.items == y.items
            && x.automation == y.automation
            && chain(&x.fx, &y.fx)
            && x.fx_oversample == y.fx_oversample
            && x.fx_bypass == y.fx_bypass
            && x.fx_pdc == y.fx_pdc
            && x.sends.len() == y.sends.len()
            && x.sends.iter().zip(&y.sends).all(|(s, t)| s.id == t.id && s.to == t.to && s.flat_pan == t.flat_pan && s.mode == t.mode && s.mute == t.mute && s.mono == t.mono && s.signal == t.signal && s.chans == t.chans)
            && x.groups == y.groups
    };
    a.tempo == b.tempo
        && a.auto_crossfade == b.auto_crossfade
        && a.loop_range == b.loop_range
        && a.looping == b.looping
        && a.metronome == b.metronome
        && a.monitor_fx.len() == b.monitor_fx.len()
        && a.monitor_fx.iter().zip(&b.monitor_fx).all(|(x, y)| x.fx_bypass == y.fx_bypass
            && x.fx_oversample == y.fx_oversample && chain(&x.fx, &y.fx)
            && x.fx.iter().zip(&y.fx).all(|(a, b)| a.instrument == b.instrument
                && a.plugin.as_ref().map(|p| p.instance) == b.plugin.as_ref().map(|p| p.instance)))
        && chain(&a.master.fx, &b.master.fx)
        && a.master.fx_oversample == b.master.fx_oversample
        && a.master.fx_bypass == b.master.fx_bypass
        && a.master.fx_pdc == b.master.fx_pdc
        && a.master.fx.iter().zip(&b.master.fx).all(|(x, y)| x.instrument == y.instrument)
        && same_pairs(&a.master.outputs, &b.master.outputs)
        && a.master.channels == b.master.channels
        && a.groups == b.groups
        && a.master.automation == b.master.automation
        && a.tracks.len() == b.tracks.len()
        && a.tracks.iter().zip(&b.tracks).all(|(x, y)| track(x, y))
}

/// Bring `to` up to `from`, which differs from it only in the mix (see [`mix_only`]), in place.
pub fn copy_mix(to: &mut Project, from: &Project) {
    let chain = |to: &mut [daw_core::FxSlot], from: &[daw_core::FxSlot]| {
        for (x, y) in to.iter_mut().zip(from) {
            x.builtin = y.builtin;
            x.out_gain_db = y.out_gain_db;
            if x.inputs != y.inputs {
                x.inputs.clone_from(&y.inputs);
            }
            if x.instrument != y.instrument {
                x.instrument.clone_from(&y.instrument);
            }
            if x.modulation != y.modulation {
                x.modulation.clone_from(&y.modulation);
            }
        }
    };
    to.master.volume_db = from.master.volume_db;
    to.master.pan = from.master.pan;
    to.master.pan_law = from.master.pan_law;
    (to.master.mute, to.master.mono, to.master.polarity, to.pan_law) = (from.master.mute, from.master.mono, from.master.polarity, from.pan_law);
    to.master.outputs.clone_from(&from.master.outputs);
    chain(&mut to.master.fx, &from.master.fx);
    for (x, y) in to.monitor_fx.iter_mut().zip(&from.monitor_fx) { chain(&mut x.fx, &y.fx); }
    for (x, y) in to.tracks.iter_mut().zip(&from.tracks) {
        x.volume_db = y.volume_db;
        x.pan = y.pan;
        (x.polarity, x.pan_mode, x.width, x.dual_pan, x.pan_law, x.meter) = (y.polarity, y.pan_mode, y.width, y.dual_pan, y.pan_law, y.meter);
        x.mute = y.mute;
        x.listen_mute = y.listen_mute;
        x.solo = y.solo;
        x.solo_plain = y.solo_plain;
        x.solo_defeat = y.solo_defeat;
        for (s, t) in x.sends.iter_mut().zip(&y.sends) {
            s.level_db = t.level_db;
            s.pan = t.pan;
            s.polarity = t.polarity;
        }
        x.output.pairs.clone_from(&y.output.pairs);
        chain(&mut x.fx, &y.fx);
    }
}

/// Whether two lists of output pairs name the same pairs, whatever their levels.
fn same_pairs(a: &[daw_core::HwOut], b: &[daw_core::HwOut]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.pair == y.pair && x.from == y.from)
}

/// The output pairs the engine can play to, each with its gain and the pair it plays.
fn hw_outs(outs: &[daw_core::HwOut]) -> impl Iterator<Item = (usize, [f32; 2], usize)> + '_ {
    outs.iter().filter(|o| (o.pair as usize) < OUT_PAIRS).map(|o| (o.pair as usize, o.gain(), o.from as usize))
}

/// The master's gain to each output pair and the pair of its `pairs` it plays there, or none
/// where it doesn't play.
fn master_outs(outs: &[daw_core::HwOut], pairs: usize) -> MasterOuts {
    let mut all = [None; OUT_PAIRS];
    for (k, g, from) in hw_outs(outs).filter(|o| o.2 < pairs) {
        all[k] = Some((g, from));
    }
    all
}

/// A fixed delay in frames, for plugin delay compensation.
pub type Delay = daw_dsp::detect::Lookahead;

fn delay(frames: usize) -> Option<Delay> {
    (frames > 0).then(|| {
        let mut d = Delay::frames(frames);
        d.set_len(frames);
        d
    })
}

/// Line up every path through the graph so that sound meeting at a folder, a send's target or
/// the master arrives together, whatever latency its plugins add on the way. `latency` gives
/// each running stage's delay in frames.
pub fn compensate(g: &mut Graph, latency: &mut dyn FnMut(&Stage) -> usize) {
    let slots = g.buffers.len();
    let mut arrive = vec![0usize; slots];
    let mut master = 0usize;
    let mut out = vec![0usize; g.nodes.len()];
    let mut taps = vec![0usize; slots];
    for (k, node) in g.nodes.iter_mut().enumerate() {
        node.input_latency = arrive[node.slot];
        let (own, inputs) = chain_latency(&node.fx, &mut node.over, node.flow.as_deref_mut(), latency, node.input_latency, node.compensates);
        // External keys are taken after the source chain, before its fader
        // and parent delay. Align each key with its actual receiving stage.
        let mut inputs = inputs;
        let mut extra = 0;
        for key in &node.keys {
            if key.from == node.slot { continue }
            if let Some(i) = node.fx.iter().position(|(stage, fx)| *stage == key.stage && !matches!(fx, Stage::Plugin { bypass: true, .. })) {
                extra = extra.max(taps[key.from].saturating_sub(inputs[i]));
            }
        }
        arrive[node.slot] += extra;
        node.input_latency += extra;
        for offset in &mut inputs { *offset += extra; }
        for key in &mut node.keys {
            key.delay = None;
            if key.from != node.slot && let Some(i) = node.fx.iter().position(|(stage, _)| *stage == key.stage) {
                key.delay = delay(inputs[i].saturating_sub(taps[key.from]));
            }
        }
        node.stage_inputs = inputs;
        out[k] = arrive[node.slot] + own;
        taps[node.slot] = out[k];
        match node.parent.filter(|&p| p != node.slot) {
            Some(p) => arrive[p] = arrive[p].max(out[k]),
            None if node.to_master => master = master.max(out[k]),
            None => {}
        }
        for s in node.sends.iter().filter(|s| s.audio) {
            let from = if s.mode == SendMode::PreFx { arrive[node.slot] } else { out[k] };
            arrive[s.slot] = arrive[s.slot].max(from);
        }
    }
    for (k, node) in g.nodes.iter_mut().enumerate() {
        let sources = !node.items.is_empty() || !node.clicks.is_empty() || node.input.is_some();
        node.source_delay = if sources { delay(arrive[node.slot]) } else { None };
        let to = match node.parent.filter(|&p| p != node.slot) {
            Some(p) => arrive[p],
            None if node.to_master => master,
            None => out[k],
        };
        node.compensation = to - out[k] + if sources { arrive[node.slot] } else { 0 };
        node.out_delay = delay(to - out[k]);
        let tapped = arrive[node.slot];
        for s in node.sends.iter_mut().filter(|s| s.audio) {
            s.delay = delay(arrive[s.slot] - if s.mode == SendMode::PreFx { tapped } else { out[k] });
        }
        node.latency = out[k];
    }
    let (own, inputs) = chain_latency(&g.master_fx, &mut g.master_over, g.master_flow.as_deref_mut(), latency, master, g.master_compensates);
    g.master_latency = own;
    g.master_inputs = inputs;
    g.latency = master + own;
    for m in &mut g.monitors {
        let (_, inputs) = chain_latency(&m.fx, &mut m.over, m.flow.as_deref_mut(), latency, g.latency, true);
        m.inputs = inputs;
    }
    // Include disconnected outputs and branches tapped before the last effect.
    let longest = g.nodes.iter().flat_map(|n| n.stage_inputs.iter().copied().chain([n.latency]))
        .chain(g.master_inputs.iter().copied()).chain(g.monitors.iter().flat_map(|m| m.inputs.iter().copied())).fold(g.latency, usize::max);
    g.timeline = crate::processor::Timeline::new(longest);
}

/// The latency through a chain: the sum of its stages', or the slowest path through its graph,
/// lining the paths up on the way. An oversampled stage's or span's whole delay is made whole
/// frames, and each stage's dry sound held back to match it.
fn chain_latency(fx: &[(usize, Stage)], over: &mut Overs, flow: Option<&mut crate::flow::Flow>, latency: &mut dyn FnMut(&Stage) -> usize, arrival: usize, compensate: bool) -> (usize, Vec<usize>) {
    let raw: Vec<usize> = fx.iter().map(|(_, s)| latency(s)).collect();
    let mut inputs = over.latencies(&raw);
    let total = match flow {
        Some(f) => f.align(&mut inputs),
        None => crate::flow::serial_offsets(&mut inputs),
    };
    for input in &mut inputs {
        *input = arrival + if compensate { *input } else { 0 };
    }
    (if compensate { total } else { 0 }, inputs)
}

/// Make room in each oversampled plugin's stage to bring down its extra output pairs, as many
/// as `pairs` says its plugin, by instance key, has.
pub fn extra_outs(g: &mut Graph, pairs: &dyn Fn(u64) -> usize) {
    let chains = g.nodes.iter_mut().map(|n| (&n.fx, &mut n.over)).chain([(&g.master_fx, &mut g.master_over)])
        .chain(g.monitors.iter_mut().map(|m| (&m.fx, &mut m.over)));
    for (fx, over) in chains {
        for ((_, s), o) in fx.iter().zip(over.each.iter_mut()) {
            if let (Stage::Plugin { key, .. }, Some(o)) = (s, o) {
                o.set_extra(pairs(*key));
            }
        }
    }
}

/// How many MIDI events a track's plugins can hear in one block.
pub const EVENTS: usize = 1024;

/// Give each track the controllers of every track sending it MIDI, through chains of sends, so
/// its instrument catches up on them after a jump as it does on its own.
fn carry_controllers(nodes: &mut [Node]) {
    let mut got: Vec<Vec<MidiEvent>> = vec![Vec::new(); nodes.len()];
    for k in 0..nodes.len() {
        let to: Vec<usize> = nodes[k].sends.iter().filter(|s| s.midi && s.node > k).map(|s| s.node).collect();
        if to.is_empty() {
            continue;
        }
        let pass: Vec<MidiEvent> = nodes[k].midi.iter().filter(|e| e.is_controller()).copied().chain(got[k].iter().copied()).collect();
        for j in to {
            got[j].extend_from_slice(&pass);
        }
    }
    for (n, g) in nodes.iter_mut().zip(got).filter(|(_, g)| !g.is_empty()) {
        n.controllers.extend(g);
        n.controllers.sort_by_key(MidiEvent::order);
    }
}

/// A copy of a track's sound or MIDI into a track worked out after it.
pub struct Send {
    pub id: daw_core::SendId,
    pub slot: usize,
    /// The receiving track's place in [`Graph::nodes`], for its MIDI.
    pub node: usize,
    pub gain: [f32; 2],
    pub mode: SendMode,
    pub mono: bool,
    pub audio: bool,
    pub midi: bool,
    pub delay: Option<Delay>,
    /// What its automation moves from.
    pub level_db: f32,
    pub pan: f32,
    pub polarity: bool,
    pub muted: bool,
    pub flat_pan: bool,
    /// Its volume, pan and mute lanes.
    pub auto: Vec<daw_core::Lane>,
    /// The pair it takes from its track and the pair it lands on in the receiving one.
    pub chans: (usize, usize),
}

impl Send {
    /// The left and right gain at `secs` with automation applied.
    pub fn gain_at(&self, secs: f64) -> [f32; 2] {
        if self.auto.is_empty() {
            return self.gain;
        }
        let mut trim = None;
        let (mut db, mut pan, mut muted) = (self.level_db, self.pan, self.muted);
        for l in &self.auto {
            let Some(v) = l.value_at(secs) else { continue };
            match l.target {
                daw_core::Target::SendVolume { .. } => db = l.level(db, v),
                daw_core::Target::SendPan { .. } if l.trim => trim = Some(v as f32),
                daw_core::Target::SendPan { .. } => pan = v as f32,
                daw_core::Target::SendMute { .. } => muted = v >= 0.5,
                _ => {}
            }
        }
        if muted { return [0.0; 2] }
        if self.flat_pan || trim.is_some() {
            let balance = trim.unwrap_or(0.0);
            let law = daw_core::strip::PanLaw::Flat;
            let [a, b] = law.gains(pan);
            let [c, d] = law.gains(balance);
            let g = mix::db_to_gain(db) * if self.polarity { -1.0 } else { 1.0 };
            return [a*c*g, b*d*g]
        }
        mix::signed_gain(db, pan, self.polarity)
    }

    /// Whether its mute lane silences it at `secs`.
    pub fn muted_at(&self, secs: f64) -> bool {
        self.auto.iter().filter(|l| matches!(l.target, daw_core::Target::SendMute { .. })).find_map(|l| l.value_at(secs)).map_or(self.muted, |v| v >= 0.5)
    }
}

/// An automation lane the audio thread plays: volume, pan, mute, or a built-in effect's
/// parameter. Plugin parameters are moved by their stage's [`crate::plugin_auto::PluginAuto`].
pub struct Auto {
    pub lane: daw_core::Lane,
    /// For a parameter, its effect's place in [`Node::fx`] and the parameter's index.
    pub param: Option<(usize, usize)>,
}

impl Node {
    /// The gains at `secs` with automation applied, its VCA leads' included.
    pub fn gain_at(&self, secs: f64, rate: f64) -> Gains {
        if !self.audible {
            return daw_core::strip::SILENT;
        }
        let mut fade = 1.0;
        let lanes = self.auto.iter().filter(|a| a.param.is_none() && !a.lane.target.pre_fx()).map(|a| &a.lane)
            .filter(|l| include_lane(l, secs, rate, &mut fade));
        let Some(mut stage) = self.stage.at(lanes, secs) else { return daw_core::strip::SILENT };
        for l in self.vca.iter().filter(|l| !l.pre_fx) {
            let Some((d, p)) = levels(l.volume_db, l.pan, &l.auto, secs) else { return daw_core::strip::SILENT };
            stage.db = add_db(stage.db, d);
            stage.pan += p;
        }
        stage.pan = mix::clamp_pan(stage.pan);
        let g = stage.gains();
        if fade == 1.0 { g } else { daw_core::strip::scaled(&g, fade) }
    }

    /// The gain its pre-FX VCA leads put on its sound before its effects at `secs`, or `None`
    /// when it has none.
    pub fn pre_fx_gain(&self, secs: f64) -> Option<f32> {
        let mut leads = self.vca.iter().filter(|l| l.pre_fx).peekable();
        leads.peek()?;
        let mut db = 0.0;
        for l in leads {
            let Some((d, _)) = levels(l.volume_db, l.pan, &l.auto, secs) else { return Some(0.0) };
            db = add_db(db, d);
        }
        Some(mix::db_to_gain(db))
    }

    /// Whether its gain moves within a block, so [`Node::gain_at`] is needed over `gain`.
    pub fn automated(&self) -> bool {
        self.auto.iter().any(|a| a.param.is_none() && !a.lane.target.pre_fx()) || self.vca.iter().any(|l| !l.auto.is_empty())
    }

    /// Set automated built-in parameters to their values at `secs`.
    pub fn automate_fx(&mut self, secs: f64) {
        automate_chain(&self.auto, &mut self.fx, |_| secs);
    }
}

pub fn automate_chain(lanes: &[Auto], stages: &mut [(usize, Stage)], secs: impl Fn(usize) -> f64) {
    for a in lanes {
        let Some((stage, index)) = a.param else { continue };
        let Some((_, Stage::Builtin(fx))) = stages.get_mut(stage) else { continue };
        let b = fx.settings();
        let (Some(p), Some(now)) = (b.params().get(index), b.get(index)) else { continue };
        let Some(v) = a.lane.value_in(secs(stage), (p.min as f64, p.max as f64)) else { continue };
        if now == (v as f32).clamp(p.min, p.max) {
            continue;
        }
        let mut new = *b;
        new.set(index, v as f32);
        fx.configure(&new);
    }
}

/// While a mute is fading, apply its multiplier after the strip instead of
/// feeding the boolean mute to the strip as well.
pub fn include_lane(lane: &daw_core::Lane, secs: f64, rate: f64, fade: &mut f32) -> bool {
    if let Some(v) = lane.mute_transition(secs, rate) {
        *fade *= v;
        return false;
    }
    true
}

/// A fader and pan at `secs` with their lanes applied, or `None` while a mute lane mutes.
fn levels(volume_db: f32, pan: f32, auto: &[Auto], secs: f64) -> Option<(f32, f32)> {
    let (mut db, mut pan) = (volume_db, pan);
    for a in auto.iter().filter(|a| a.param.is_none()) {
        let Some(v) = a.lane.value_at(secs) else { continue };
        match a.lane.target {
            daw_core::Target::Volume => db = a.lane.level(db, v),
            daw_core::Target::Pan => pan = v as f32,
            daw_core::Target::Mute if v >= 0.5 => return None,
            _ => {}
        }
    }
    Some((db, pan))
}

/// The lanes of a track the audio thread plays, matched to the chain as compiled.
fn autos(t: &daw_core::Track, fx: &[(usize, Stage)]) -> Vec<Auto> {
    chain_autos(&t.automation, &t.fx, fx)
}

fn chain_autos(lanes: &[daw_core::Lane], slots: &[daw_core::FxSlot], fx: &[(usize, Stage)]) -> Vec<Auto> {
    lanes.iter()
        .filter(|l| !l.off && !l.is_empty())
        .filter_map(|l| {
            let param = match l.target {
                daw_core::Target::SendVolume { .. } | daw_core::Target::SendPan { .. } | daw_core::Target::SendMute { .. } => return None,
                daw_core::Target::Param { fx: id, param } => {
                    let slot = slots.iter().position(|s| s.id == id && s.builtin.is_some())?;
                    let stage = fx.iter().position(|(k, s)| *k == slot && matches!(s, Stage::Builtin(_)))?;
                    Some((stage, param as usize))
                }
                _ => None,
            };
            Some(Auto { lane: l.clone(), param })
        })
        .collect()
}

/// One effect in a chain.
#[allow(clippy::large_enum_variant)]
pub enum Stage {
    Builtin(daw_dsp::Fx),
    /// A built-in instrument, adding what it plays to the sound.
    Instrument(Box<Voices>),
    /// A hosted plugin. It stays in the graph while bypassed so it keeps running state, and
    /// `run` is only filled for a new instance: a running one moves over from the old graph,
    /// from where `from` says it was: its node, or `None` for the master, and its stage.
    Plugin { key: u64, bypass: bool, run: Option<daw_host::Processor>, from: Option<(Option<usize>, usize)>, auto: Option<Box<crate::plugin_auto::PluginAuto>> },
}

/// Makes a processor for a newly added plugin slot on a track of so many channels, running at
/// so many times the project's rate. `None` leaves the slot out, for a plugin that failed to
/// load, `Some(None)` keeps one that is already running.
pub type Plugins<'a> = dyn FnMut(&daw_core::FxSlot, usize, usize) -> Option<Option<daw_host::Processor>> + 'a;

/// A chain's effects ready to run on a track of `channels`: built-ins that aren't bypassed,
/// and every plugin.
pub fn chain(slots: &[daw_core::FxSlot], (os, bypass): (daw_core::fx::Oversampling, bool), channels: usize, rate: f64, bpm: f64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, plugins: &mut Plugins) -> Vec<(usize, Stage)> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(k, s)| match &s.plugin {
            Some(p) => Some((k, Stage::Plugin { key: p.instance, bypass: bypass || s.bypass, run: plugins(s, channels, s.rate_factor(os))?, from: None, auto: None })),
            None if bypass || s.bypass => None,
            None if s.instrument.is_some() => {
                let v = Voices::new(s.instrument.as_ref()?, (rate * s.rate_factor(os) as f64) as f32, clips);
                for c in v.clips().filter(|c| c.is_streamed()) {
                    let _ = c.ensure(0..c.frames());
                }
                Some((k, Stage::Instrument(Box::new(v))))
            }
            None => {
                let high = rate * s.rate_factor(os) as f64;
                let mut fx = daw_dsp::Fx::new(s.builtin.as_ref()?, high as f32, bpm as f32);
                if s.pins.is_none() {
                    fx.widen(channels / 2);
                }
                if let Some(clip) = s.impulse.as_deref().and_then(clips).filter(|c| c.rate as f64 == rate) {
                    let (id, ir) = impulse(&clip, rate, high);
                    fx.set_impulse(id, [&ir[0], &ir[1]]);
                }
                if let Some((id, model)) = s.model.as_deref().and_then(crate::models::load) {
                    fx.set_model(id, model);
                }
                fx.modulate(&s.modulation);
                Some((k, Stage::Builtin(fx)))
            }
        })
        .collect()
}

// Keep a small fixed number of counters available for live insertions.
const PATCH_SLOTS: usize = 8;

pub struct ChainPatch {
    node: usize,
    generation: u64,
    fx: Vec<(usize, Stage)>,
    keep: Vec<Option<usize>>,
    stage_inputs: Vec<usize>,
    wet: Box<[f32]>,
    quiet: Box<[Quiet]>,
    over: Overs,
    flow: Option<Box<crate::flow::Flow>>,
    auto: Vec<Auto>,
}

impl ChainPatch {
    /// Only an isolated change to a latency-free native chain can reuse the route,
    /// MIDI buffers and delay compensation of the running graph.
    pub fn prepare(before: &mut Project, next: &Project, places: &mut Places, staged: &mut Staged, costs: &mut crate::perf::Costs, generation: u64, rate: f64) -> Option<Box<Self>> {
        let k = before.tracks.iter().zip(&next.tracks).position(|(a, b)| a.fx != b.fx)?;
        let t = &next.tracks[k];
        let node = places.node(t.id)?;
        let old = &before.tracks[k].fx;
        if t.fx_bypass || t.fx.len().max(old.len()) > PATCH_SLOTS || next.tracks.iter().filter(|x| x.id == t.id).nth(1).is_some()
            || old.iter().chain(&t.fx).any(|s| s.builtin.is_none() || s.plugin.is_some() || s.instrument.is_some()
                || s.container.is_some() || s.sidechain.is_some() || s.key_pair != 0 || s.impulse.is_some() || s.model.is_some()
                || s.modulation.hears_notes() || s.modulation.hears_key() || s.rate_factor(t.fx_oversample) != 1
                || s.span_factor(t.fx_oversample) != 1 || !s.mods.is_empty())
        { return None }
        let old = std::mem::replace(&mut before.tracks[k].fx, t.fx.clone());
        if before != next {
            before.tracks[k].fx = old;
            return None;
        }
        let pairs = t.pairs() as usize;
        let fx = chain(&t.fx, (t.fx_oversample, t.fx_bypass), pairs * 2, rate, next.tempo.bpm, &|_| None, &mut |_, _, _| None);
        let mut over = crate::over::overs(&t.fx, t.fx_oversample, &fx, pairs);
        let mut flow = crate::flow::build(&t.fx, &fx, pairs);
        let (latency, stage_inputs) = chain_latency(&fx, &mut over, flow.as_deref_mut(), &mut |_| 0, 0, true);
        if !fx.iter().all(|(_, s)| matches!(s, Stage::Builtin(f) if f.latency() == 0))
            || latency != 0 || !costs.patch(node, &fx, &over.ids) {
            before.tracks[k].fx = old;
            return None;
        }
        places.tuners.retain(|(owner, _, _), _| *owner != Some(t.id));
        places.register_tuners(Some(t.id), &fx, &over.ids);
        let keep = fx.iter().map(|(slot, stage)| {
            if matches!(stage, Stage::Builtin(f) if f.tuner().is_some()) { return None; }
            staged.tracks[k].iter().position(|&i| old[i] == t.fx[*slot])
        }).collect();
        staged.tracks[k] = crate::flow::staged(&fx);
        Some(Box::new(Self {
            node, generation, keep, stage_inputs, wet: wets(&t.fx, &fx), quiet: quiets(&t.fx, &fx, rate),
            over, flow, auto: autos(t, &fx), fx,
        }))
    }

    pub fn apply(&mut self, g: &mut Graph) {
        use std::mem::swap;
        let n = &mut g.nodes[self.node];
        for (i, prev) in self.keep.iter().enumerate() {
            if let Some(j) = *prev {
                swap(&mut self.fx[i].1, &mut n.fx[j].1);
                swap(&mut self.quiet[i], &mut n.quiet[j]);
            }
        }
        // Native patches have no internal delay. All stages hear the arrival
        // time of the existing route, even when the slot count changes.
        self.stage_inputs.fill(n.input_latency);
        swap(&mut self.stage_inputs, &mut n.stage_inputs);
        swap(&mut self.fx, &mut n.fx);
        swap(&mut self.wet, &mut n.wet);
        swap(&mut self.quiet, &mut n.quiet);
        swap(&mut self.over, &mut n.over);
        swap(&mut self.flow, &mut n.flow);
        swap(&mut self.auto, &mut n.auto);
        g.generation = self.generation;
    }
}

/// How long an effect set to auto-bypass waits through silence before it stops.
pub const QUIET_SECS: f64 = 1.0;

/// Below this, a sample counts as silence for auto-bypass: about -120 dB.
pub const QUIET_LEVEL: f32 = 1e-6;

/// An effect's auto-bypass on silence: how many frames of silence stop it, 0 when it never
/// stops, and how many it has had.
#[derive(Clone, Copy, Debug, Default)]
pub struct Quiet {
    pub hold: u32,
    pub heard: u32,
}

/// Each compiled stage's auto-bypass, from its slot.
fn quiets(slots: &[daw_core::FxSlot], fx: &[(usize, Stage)], rate: f64) -> Box<[Quiet]> {
    let hold = (QUIET_SECS * rate) as u32;
    fx.iter().map(|(k, _)| Quiet { hold: if slots.get(*k).is_some_and(|s| s.auto_bypass) { hold.max(1) } else { 0 }, heard: 0 }).collect()
}

/// Each compiled stage's wet share, from its slot.
fn wets(slots: &[daw_core::FxSlot], fx: &[(usize, Stage)]) -> Box<[f32]> {
    fx.iter().map(|(k, _)| slots.get(*k).map_or(1.0, |s| if s.wet.is_finite() { s.wet.clamp(0.0, 1.0) } else { 1.0 })).collect()
}

/// An impulse response's channels, up to the longest a convolution plays, and an id for it.
/// It's resampled to `high` for a convolution that runs oversampled.
fn impulse(clip: &Clip, rate: f64, high: f64) -> (u64, [Vec<f32>; 2]) {
    let frames = clip.frames().min((daw_dsp::LONGEST_SECS as f64 * rate) as usize);
    let _ = clip.ensure(0..frames);
    let mut both = vec![0.0; frames * 2];
    clip.read(0, &mut both);
    if high != rate
        && let Ok(raised) = daw_media::resample_stereo(&both, rate as u32, high as u32)
    {
        both = raised;
    }
    let ir = [0, 1].map(|c| both.iter().skip(c).step_by(2).copied().collect());
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    clip.path.hash(&mut h);
    frames.hash(&mut h);
    (high as u64).hash(&mut h);
    (h.finish(), ir)
}

/// The old graph owns the replacement buffers until retirement. Transferring
/// matching lines costs a pointer swap, regardless of the compensation length.
fn carry_delay(new: &mut Option<Delay>, old: &mut Option<Delay>) {
    if let (Some(a), Some(b)) = (new, old) && a.latency() == b.latency() {
        std::mem::swap(a, b);
    }
}

impl Node {
    pub fn carry_delays(&mut self, old: &mut Self, same_slots: bool) {
        carry_delay(&mut self.source_delay, &mut old.source_delay);
        if !same_slots { return; }
        if self.parent == old.parent && self.parent_chans == old.parent_chans && self.to_master == old.to_master {
            carry_delay(&mut self.out_delay, &mut old.out_delay);
        }
        for send in self.sends.iter_mut().filter(|s| s.delay.is_some()) {
            if let Some(prev) = old.sends.iter_mut().find(|s| s.id == send.id && s.slot == send.slot && s.mode == send.mode && s.chans == send.chans) {
                carry_delay(&mut send.delay, &mut prev.delay);
            }
        }
        for key in self.keys.iter_mut().filter(|k| k.delay.is_some()) {
            if let Some(prev) = old.keys.iter_mut().find(|k| k.from == key.from && k.pair == key.pair && k.stage == key.stage) {
                carry_delay(&mut key.delay, &mut prev.delay);
            }
        }
    }
}

/// Hand running built-in state from `old` to the same slots in `new`, where they run at the
/// same rate.
pub fn adopt_chain((new, new_over): (&mut [(usize, Stage)], &mut Overs), (old, old_over): (&mut [(usize, Stage)], &mut Overs)) {
    let factor = |o: &Option<Box<crate::over::Over>>| o.as_ref().map_or(1, |o| o.factor());
    new_over.adopt_spans(old_over);
    for (i, (k, stage)) in new.iter_mut().enumerate() {
        let id = new_over.ids[i];
        let prev = if id != 0 { old_over.ids.iter().position(|&other| other == id) }
            else { old.iter().position(|(j, _)| j == k).filter(|&j| old_over.ids[j] == 0) };
        let Some(j) = prev else { continue };
        let f = new_over.each.get(i).map_or(1, factor);
        if old_over.each.get(j).map_or(1, factor) != f {
            continue;
        }
        if let (Some(Some(n)), Some(Some(o))) = (new_over.each.get_mut(i), old_over.each.get_mut(j)) {
            n.adopt(o);
        }
        if let (Some(n), Some(o)) = (&mut new_over.dry[i], &mut old_over.dry[j]) {
            n.adopt(o);
        }
        match stage {
            Stage::Builtin(fx) => {
                if let Stage::Builtin(o) = &mut old[j].1 {
                    fx.adopt(o);
                }
            }
            Stage::Instrument(v) => {
                if let Stage::Instrument(o) = &mut old[j].1 {
                    v.adopt(o);
                }
            }
            Stage::Plugin { .. } => {}
        }
    }
}

/// Blocks between sorting each level's tracks by what they cost.
const REORDER: u32 = 64;

/// Nanoseconds of a block's work worth handing another thread.
const SHARE: u64 = 25_000;

fn helpers_for(ns: u64) -> usize {
    (ns / REORDER as u64 / SHARE) as usize
}

impl Graph {
    /// Stopped blocks can train the scheduler to run sleeping chains serially.
    /// Restore startup parallelism while measuring playback again.
    pub fn resume_workers(&mut self) {
        self.helpers.fill(usize::MAX);
        self.source_helpers = usize::MAX;
        self.level_ns.fill(0);
        self.source_ns = 0;
        self.source_cost.fill(0);
        for (s, n) in self.spent.iter_mut().zip(&self.nodes) {
            *s = (self.costs[n.cost].load(std::sync::atomic::Ordering::Relaxed), 0);
        }
        self.blocks = 0;
    }

    /// Every [`REORDER`] blocks, sort each level's tracks by what they cost since last time,
    /// costliest first.
    pub fn reorder(&mut self) {
        self.blocks = self.blocks.wrapping_add(1);
        if !self.blocks.is_multiple_of(REORDER) {
            return;
        }
        for (s, n) in self.spent.iter_mut().zip(&self.nodes) {
            let total = self.costs[n.cost].load(std::sync::atomic::Ordering::Relaxed);
            *s = (total, total.saturating_sub(s.0));
        }
        // Source rendering is independent of the routing levels. A stretched clip
        // can be expensive even when its track has no effects.
        self.source_order.sort_unstable_by_key(|&i| std::cmp::Reverse(self.source_cost[i]));
        self.source_cost.fill(0);
        self.source_helpers = helpers_for(std::mem::take(&mut self.source_ns));
        let mut from = 0;
        for (l, &to) in self.levels.iter().enumerate() {
            self.order[from..to].sort_unstable_by_key(|&i| std::cmp::Reverse(self.spent[i].1));
            self.helpers[l] = helpers_for(std::mem::take(&mut self.level_ns[l]));
            from = to;
        }
    }

    pub fn build_monitors(&mut self, project: &Project, pairs: usize, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, plugins: &mut Plugins) {
        let count = pairs.min(OUT_PAIRS).min(project.monitor_fx.len());
        let Some(last) = project.monitor_fx[..count].iter().rposition(|m| !m.fx.is_empty()) else { return };
        self.monitors = project.monitor_fx[..=last].iter().map(|m| {
            let fx = chain(&m.fx, (m.fx_oversample, m.fx_bypass), 2, self.sample_rate, project.tempo.bpm, clips, plugins);
            let wet = wets(&m.fx, &fx);
            let quiet = quiets(&m.fx, &fx, self.sample_rate);
            let over = crate::over::overs(&m.fx, m.fx_oversample, &fx, 1);
            let flow = if m.fx_bypass { None } else { crate::flow::build(&m.fx, &fx, 1) };
            Monitor { fx, over, wet, quiet, flow, inputs: Vec::new() }
        }).collect();
    }

    fn stages(&mut self) -> impl Iterator<Item = &mut Stage> {
        self.nodes.iter_mut().flat_map(|n| n.fx.iter_mut()).chain(self.master_fx.iter_mut()).chain(self.monitors.iter_mut().flat_map(|m| &mut m.fx)).map(|(_, s)| s)
    }

    /// Leave the running processors of the plugins `restarts` names in the graph this one
    /// replaces, so they're stopped and dropped and the plugins can start again differently.
    pub fn leave_behind(&mut self, restarts: impl Fn(u64) -> bool) {
        for stage in self.stages() {
            if let Stage::Plugin { key, from, .. } = stage
                && restarts(*key)
            {
                *from = None;
            }
        }
    }

    /// Move a plugin started again into its stage, leaving it in `p` when no stage waits for it.
    pub fn install(&mut self, key: u64, p: &mut Option<daw_host::Processor>) {
        if let Some(Stage::Plugin { run, .. }) = self.stages().find(|s| matches!(s, Stage::Plugin { key: k, run: None, .. } if *k == key)) {
            *run = p.take();
        }
    }

    /// Move running plugins from the graph being replaced, wherever they sit now, and stop
    /// the ones left behind so they can be dropped off the audio thread.
    pub fn adopt_plugins(&mut self, old: &mut Graph) {
        for stage in self.stages() {
            let Stage::Plugin { key, run: run @ None, from: Some((node, at)), .. } = stage else { continue };
            let chain = match *node {
                Some(n) if n >= old.nodes.len() => old.monitors.get_mut(n - old.nodes.len()).map(|m| &mut m.fx),
                Some(n) => old.nodes.get_mut(n).map(|n| &mut n.fx),
                None => Some(&mut old.master_fx),
            };
            if let Some((_, Stage::Plugin { key: k, run: was, .. })) = chain.and_then(|c| c.get_mut(*at))
                && k == key
            {
                *run = was.take();
            }
        }
        for stage in old.stages() {
            if let Stage::Plugin { run: Some(p), .. } = stage {
                p.stop();
            }
        }
    }
}

/// Where a graph put each track and plugin, so the graph that replaces it can say where to
/// find what it takes over and the audio thread needn't search.
#[derive(Default)]
pub struct Places {
    nodes: HashMap<TrackId, usize>,
    tuners: HashMap<(Option<TrackId>, u32, usize), Arc<daw_dsp::pitch::Tap>>,
    plugins: HashMap<u64, (Option<usize>, usize)>,
    /// Where each audio item is among its track's items.
    items: HashMap<daw_core::ItemId, usize>,
}

impl Places {
    /// Resolve indices here so a live fader or item edit never scans the graph in a callback.
    pub fn node(&self, track: TrackId) -> Option<usize> {
        self.nodes.get(&track).copied()
    }

    pub fn tuner(&self, owner: Option<TrackId>, id: u32, slot: usize) -> Option<&Arc<daw_dsp::pitch::Tap>> {
        self.tuners.get(&(owner, id, if id == 0 { slot } else { 0 }))
    }

    fn register_tuners(&mut self, owner: Option<TrackId>, fx: &[(usize, Stage)], ids: &[u32]) {
        for ((slot, stage), &id) in fx.iter().zip(ids) {
            if let Stage::Builtin(fx) = stage && let Some(tap) = fx.tuner() {
                self.tuners.insert((owner, id, if id == 0 { *slot } else { 0 }), tap.clone());
            }
        }
    }

    pub fn of(g: &Graph) -> Places {
        let mut p = Places::default();
        p.register_tuners(None, &g.master_fx, &g.master_over.ids);
        for (k, n) in g.nodes.iter().enumerate() {
            p.nodes.entry(n.track).or_insert(k);
            p.register_tuners(Some(n.track), &n.fx, &n.over.ids);
            for (j, r) in n.items.iter().enumerate() {
                p.items.insert(r.live.item, j);
            }
        }
        for (pair, m) in g.monitors.iter().enumerate() {
            p.register_tuners(Some(TrackId::monitor_chain(pair)), &m.fx, &m.over.ids);
        }
        // Monitor chains follow the track indices in the processor lookup
        // only. They have no track slot, route or project meter.
        let chains = g.nodes.iter().map(|n| &n.fx).chain(g.monitors.iter().map(|m| &m.fx))
            .enumerate().map(|(k, fx)| (Some(k), fx)).chain([(None, &g.master_fx)]);
        for (node, chain) in chains {
            for (at, (_, s)) in chain.iter().enumerate() {
                if let Stage::Plugin { key, .. } = s {
                    p.plugins.entry(*key).or_insert((node, at));
                }
            }
        }
        p
    }

    /// Point `g`'s nodes and plugins at where the graph it replaces had them.
    pub fn link(&self, g: &mut Graph) {
        for n in &mut g.nodes {
            n.prev = self.nodes.get(&n.track).copied();
            for r in n.items.iter_mut() {
                r.live.from = self.items.get(&r.live.item).copied();
            }
        }
        for s in g.stages() {
            if let Stage::Plugin { key, from, .. } = s {
                *from = self.plugins.get(key).copied();
            }
        }
    }
}

/// An item ready to play: where it sits on the timeline and where it reads its clip, in frames.
#[derive(Debug)]
pub struct Region {
    /// Fade anchors in timeline frames, including sub-sample offsets.
    pub fade_bounds: [f64; 2],
    pub start: i64,
    pub end: i64,
    pub offset: i64,
    pub gain: f32,
    /// The left and right gains of its take's pan.
    pub balance: [f32; 2],
    pub fade_in: f32,
    pub fade_out: f32,
    pub shapes: [daw_core::Fade; 2],
    /// Whether its edges get the short fade that stops clicks. A frozen track's render has its
    /// edges already.
    pub declick: bool,
    pub clip: Arc<Clip>,
    /// The take's volume envelope in dB, by frames from `start`.
    pub volume: Option<Box<daw_core::Curve>>,
    /// The take's pan envelope, by frames from `start`.
    pub pan: Option<Box<daw_core::Curve>>,
    /// The take's mute envelope, by frames from `start`.
    pub mute: Option<Box<daw_core::Curve>>,
    pub channels: daw_core::ChannelMode,
    /// Plays the clip over again to its end.
    pub looped: bool,
    /// How it plays: as it is, or stretched or pitch shifted along its warp, when `offset`
    /// counts along the stretched take; and at the play rate.
    pub live: Box<crate::stretch::Live>,
}

impl Region {
    pub fn edges(&self) -> Edges<'_> {
        Edges { fade_bounds: self.fade_bounds, start: self.start, gain: self.gain, balance: self.balance, fade_in: self.fade_in, fade_out: self.fade_out, shapes: self.shapes, declick: self.declick, channels: self.channels, volume: self.volume.as_deref(), pan: self.pan.as_deref(), mute: self.mute.as_deref() }
    }

    /// Frames before its start that it begins working out its sound.
    pub fn lead(&self) -> i64 {
        self.live.lead()
    }
}

/// What an item does to its sound on the way into its track: where it starts and ends in
/// timeline frames, its gain, fades, channels and take envelopes.
pub struct Edges<'a> {
    pub fade_bounds: [f64; 2],
    pub start: i64,
    pub gain: f32,
    pub balance: [f32; 2],
    pub fade_in: f32,
    pub fade_out: f32,
    pub shapes: [daw_core::Fade; 2],
    pub declick: bool,
    pub channels: daw_core::ChannelMode,
    pub volume: Option<&'a daw_core::Curve>,
    pub pan: Option<&'a daw_core::Curve>,
    pub mute: Option<&'a daw_core::Curve>,
}

impl Edges<'_> {
    pub fn enveloped(&self) -> bool {
        self.volume.is_some() || self.pan.is_some() || self.mute.is_some()
    }

    /// The left and right gain its take envelopes give at timeline frame `at`.
    pub fn envelope_gains(&self, at: f64) -> [f32; 2] {
        let x = at - self.start as f64;
        let level = self.volume.as_ref().and_then(|v| v.value_at(x)).map_or(1.0, |db| if db <= daw_core::automation::VOLUME_MIN { 0.0 } else { daw_core::mix::db_to_gain(db as f32) });
        let level = if self.mute.as_ref().and_then(|m| m.value_at(x)).is_some_and(|m| m >= 0.5) { 0.0 } else { level };
        match self.pan.as_ref().and_then(|p| p.value_at(x)) {
            Some(pan) => daw_core::mix::pan_gains(pan as f32).map(|g| g * level),
            None => [level; 2],
        }
    }
}

/// A click source item ready to play: its clicks in timeline frames, worked out from the
/// tempo map when the graph is built, so a tempo change is heard as soon as it's made, and
/// how each of its sounds plays. Its sound depends only on where the timeline is, so seeks,
/// loops and play rates need no state, and outside the item it does nothing. Its edges get no
/// fade beyond its own, so a click on its first frame is heard whole.
#[derive(Debug)]
pub struct ClickRegion {
    pub start: i64,
    pub end: i64,
    pub gain: f32,
    pub balance: [f32; 2],
    pub fade_in: f32,
    pub fade_out: f32,
    pub shapes: [daw_core::Fade; 2],
    pub volume: Option<Box<daw_core::Curve>>,
    pub pan: Option<Box<daw_core::Curve>>,
    pub mute: Option<Box<daw_core::Curve>>,
    /// Each click's timeline frame and sound, in order.
    pub clicks: Box<[(i64, u8)]>,
    pub sounds: [ClickTone; 4],
    /// Its sounds keep their pitch and length whatever the play rate.
    pub preserve: bool,
    /// The most frames any of its sounds lasts.
    pub longest: usize,
}

/// One of a click source's sounds: its sample when it has one that loaded, else its tone
/// worked out frame by frame when the graph is built, at its level.
#[derive(Debug)]
pub struct ClickTone {
    pub frames: usize,
    pub gain: f32,
    pub tone: Box<[f32]>,
    pub sample: Option<Arc<Clip>>,
}

impl ClickTone {
    /// Its sound `x` frames after it starts, or nothing once it's over.
    #[inline]
    fn frame<'a>(&'a self, x: f64, read: &mut Option<crate::instrument::Reader<'a>>) -> Option<[f32; 2]> {
        if x < 0.0 || x >= self.frames as f64 {
            return None;
        }
        if let Some(c) = &self.sample {
            let [l, r] = read.get_or_insert_with(|| crate::instrument::Reader::new(c)).frame(x as usize)?;
            return Some([l * self.gain, r * self.gain]);
        }
        let i = x as usize;
        let a = self.tone.get(i).copied().unwrap_or(0.0);
        let b = self.tone.get(i + 1).copied().unwrap_or(0.0);
        let s = a + (b - a) * (x - i as f64) as f32;
        Some([s, s])
    }
}

impl ClickRegion {
    pub fn edges(&self) -> Edges<'_> {
        Edges { fade_bounds: [self.start as f64, (self.end - 1) as f64], start: self.start, gain: self.gain, balance: self.balance, fade_in: self.fade_in, fade_out: self.fade_out, shapes: self.shapes, declick: false, channels: daw_core::ChannelMode::Normal, volume: self.volume.as_deref(), pan: self.pan.as_deref(), mute: self.mute.as_deref() }
    }

    /// Add its clicks for the block into `out` by output frame, as `span` reads the timeline,
    /// and give the output frames the item covers.
    pub fn render(&self, span: &crate::stretch::Span, out: &mut [f32]) -> (usize, usize) {
        let (a, b) = (span.frame(self.start as f64), span.frame(self.end as f64));
        if a >= b {
            return (a, a);
        }
        let scale = if self.preserve { 1.0 / span.rate().max(1e-6) } else { 1.0 };
        let back = self.longest as f64 / scale + 1.0;
        let (t0, t1) = (span.time(a), span.time(b));
        let first = self.clicks.partition_point(|c| (c.0 as f64) < t0 - back);
        for &(at, sound) in &self.clicks[first..] {
            if at as f64 >= t1 {
                break;
            }
            let tone = &self.sounds[sound as usize & 3];
            let mut read = None;
            for k in span.frame(at as f64).max(a)..b {
                let Some([l, r]) = tone.frame((span.time(k) - at as f64) * scale, &mut read) else { break };
                out[k * 2] += l;
                out[k * 2 + 1] += r;
            }
        }
        (a, b)
    }
}

/// An item's click source as it plays, if it is one.
fn click_region(i: &daw_core::Item, h: (f64, f64), tempo: &daw_core::TempoMap, sample_rate: f64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>) -> Option<ClickRegion> {
    let c = i.click_source()?;
    let frames = |secs: f64| (secs * sample_rate).round() as i64;
    let pitch = if c.preserve_pitch { 1.0 } else { 2f64.powf(i.pitch / 12.0) * i.rate };
    let sounds: [ClickTone; 4] = std::array::from_fn(|k| {
        let sample = c.sounds[k].sample.as_deref().and_then(clips).filter(|s| s.rate as f64 == sample_rate);
        let gain = c.gain(k);
        let tone: Box<[f32]> = if sample.is_some() { Box::new([]) } else { c.tone(k, pitch, sample_rate).into_iter().map(|s| s * gain).collect() };
        let frames = sample.as_ref().map_or(tone.len(), |s| s.frames());
        ClickTone { frames, gain, tone, sample }
    });
    let mut clicks = Vec::new();
    c.each(i, tempo, i.position, i.end(), |k| clicks.push((frames(k.at), k.sound)));
    let (fi, fo) = h;
    Some(ClickRegion {
        start: frames(i.position),
        end: frames(i.end()),
        gain: i.play_gain(),
        balance: i.play_balance(),
        fade_in: (fi * sample_rate) as f32,
        fade_out: (fo * sample_rate) as f32,
        shapes: i.fade_shapes(),
        volume: region_curve(i, daw_core::TakeEnv::Volume, sample_rate),
        pan: region_curve(i, daw_core::TakeEnv::Pan, sample_rate),
        mute: region_curve(i, daw_core::TakeEnv::Mute, sample_rate),
        clicks: clicks.into_boxed_slice(),
        longest: sounds.iter().map(|s| s.frames).max().unwrap_or(0),
        sounds,
        preserve: c.preserve_pitch,
    })
}

/// A take envelope with its points moved to frames from the item's start.
fn region_curve(item: &daw_core::Item, kind: daw_core::TakeEnv, sample_rate: f64) -> Option<Box<daw_core::Curve>> {
    item.envelope(kind).map(|c| Box::new(daw_core::Curve { points: c.points.iter().map(|p| daw_core::Point { at: (p.at - item.position) * sample_rate, ..*p }).collect() }))
}

/// A listening path downstream of both the master and direct sends. It has
/// internal delay alignment, but adds no latency to the project graph.
pub struct Monitor {
    pub fx: Vec<(usize, Stage)>,
    pub over: Overs,
    pub wet: Box<[f32]>,
    pub quiet: Box<[Quiet]>,
    pub flow: Option<Box<crate::flow::Flow>>,
    pub inputs: Vec<usize>,
}

/// An immutable render plan compiled off the audio thread. Nodes run deepest first, so a
/// folder's children are summed into its buffer before the folder applies its own fader.
pub struct Graph {
    pub monitors: Vec<Monitor>,
    pub generation: u64,
    pub nodes: Vec<Node>,
    pub buffers: Vec<Buffer>,
    /// The master's gains while it has no automation.
    pub master: Gains,
    pub master_stage: daw_core::strip::MasterStage,
    /// Lanes moving the master's volume, pan and mute.
    pub master_auto: Vec<daw_core::Lane>,
    pub master_params: Vec<Auto>,
    /// The master's play rate lane, which sets how fast the timeline runs while it plays.
    pub rate: Option<Box<daw_core::Lane>>,
    pub tempo: daw_core::TempoMap,
    pub sample_rate: f64,
    pub metronome: bool,
    pub looping: bool,
    pub loop_range: (i64, i64),
    /// Repeat covers the whole project rather than loop points, so recording runs on past it.
    pub loop_whole: bool,
    pub monitoring: bool,
    pub armed: bool,
    /// Every armed input can go straight to disk without the output graph.
    pub dry_capture: bool,
    pub master_fx: Vec<(usize, Stage)>,
    pub master_wet: Box<[f32]>,
    pub master_quiet: Box<[Quiet]>,
    pub master_compensates: bool,
    /// Longest compensated path within the master's own FX chain.
    pub master_latency: usize,
    pub master_inputs: Vec<usize>,
    pub timeline: crate::processor::Timeline,
    pub master_flow: Option<Box<crate::flow::Flow>>,
    pub master_over: Overs,
    pub master_outs: MasterOuts,
    /// The master's channel pairs past 1/2, which tracks with no folder can land on.
    pub master_extra: Box<[Buffer]>,
    /// Routing commits in graph order, rounding once per master channel before its FX.
    pub master_sum: Box<[[f64; MAX_BLOCK * 2]]>,
    pub click: ClickSpec,
    /// Frames of plugin latency from the sources to the output, at its longest path.
    pub latency: usize,
    /// Nanoseconds the audio thread has spent on each track and effect, laid out by
    /// [`Node::cost`] and `master_cost`, for the engine to read while it plays.
    pub costs: Arc<[std::sync::atomic::AtomicU64]>,
    pub master_cost: usize,
    /// Each track's sound after its effects and before its fader, every pair of it, kept for
    /// the tracks it drives as a sidechain.
    pub taps: Vec<Option<Box<[Buffer]>>>,
    /// Where each level of `nodes` ends. A level's tracks hear only tracks in levels before it,
    /// so they can be worked out at once.
    pub levels: Vec<usize>,
    pub early: Option<Early>,
    /// The order each level's tracks go to the threads: the costliest first, so a heavy one
    /// isn't left to start last while the other threads wait for it.
    pub order: Box<[usize]>,
    /// Each track's cost so far and since the order was last sorted, by node.
    pub spent: Box<[(u64, u64)]>,
    pub blocks: u32,
    /// How many helper threads each level's chains are worth, and the sources, from what
    /// they cost lately: light work runs quicker on fewer threads than on all of them.
    pub helpers: Box<[usize]>,
    pub source_helpers: usize,
    /// Nanoseconds spent on each level's chains and on the sources since the helpers were
    /// last worked out.
    pub level_ns: Box<[u64]>,
    pub source_ns: u64,
    pub source_order: Box<[usize]>,
    pub source_cost: Box<[u64]>,
    /// Some track sends its MIDI to another.
    pub midi_sends: bool,
    /// Each track's channel pairs past 1/2, by slot: none for a stereo track.
    pub extra: Vec<Box<[Buffer]>>,
    /// Each track's levels since the UI last read them, by slot.
    pub meters: crate::processor::Levels,
    /// Room for every track's levels in the feed, one for each of its three buffers, when the
    /// feed has had less: the audio thread trades each buffer for one as it meets it, and a
    /// graph with none takes the one it replaces.
    pub room: Vec<crate::processor::Levels>,
}

/// A short branch can wait behind unrelated effects on a deeper branch.
/// Try starting its intermediate chains one FX level earlier. Keep this plan
/// only when it reduces the sum of the longest chains at the barriers.
fn overlap_chains(nodes: &[Node], levels: &[usize], tracks: &[daw_core::Track]) -> Option<Vec<usize>> {
    if levels.len() < 2 { return None; }
    let count = tracks.len();
    let mut earliest = vec![0; count];
    let mut fixed = vec![false; count];
    let mut original = vec![0; count];
    let mut at = vec![0; count];
    let mut widths = vec![0; levels.len()];
    let mut from = 0;
    for (level, &end) in levels.iter().enumerate() {
        for n in &nodes[from..end] {
            original[n.slot] = level;
            // Pre-FX sends are summed before the level's other contributions.
            // Keep every contributor to those destinations in its original level.
            for send in &n.sends {
                if send.audio && send.mode == SendMode::PreFx {
                    fixed[send.slot] = true;
                }
            }
        }
        from = end;
    }
    let mut previous = None;
    let mut before = 0;
    from = 0;
    for (level, &end) in levels.iter().enumerate() {
        let group = &nodes[from..end];
        let longest = group.iter().map(|n| n.fx.len()).max().unwrap_or(0);
        before += longest;
        for n in group {
            let targets = n.parent.into_iter().chain(n.sends.iter().map(|s| s.slot))
                .chain(n.outs.iter().map(|o| o.to));
            // Leave feedback graphs alone. Sidechain taps have to be ready too.
            if targets.clone().any(|to| original[to] <= level) {
                return None;
            }
            let mut ready = earliest[n.slot];
            for key in &n.keys {
                if key.from != n.slot {
                    if original[key.from] >= level { return None; }
                    ready = ready.max(at[key.from] + 1);
                }
            }
            // Stable sorting preserves the order of contributors in a level.
            // Never cross an earlier contribution to a shared destination.
            // Shared device outputs also need stable audio and same-frame MIDI order.
            let external = n.to_master || !n.hw.is_empty() || tracks[n.slot].midi_out.is_some();
            let chosen = previous.filter(|&prev| !n.fx.is_empty() && !external && ready <= prev
                && targets.clone().all(|to| !fixed[to] && earliest[to] <= prev + 1)).unwrap_or(level);
            at[n.slot] = chosen;
            widths[chosen] = widths[chosen].max(n.fx.len());
            for to in targets {
                earliest[to] = earliest[to].max(chosen + 1);
            }
        }
        if longest > 0 { previous = Some(level); }
        from = end;
    }
    (widths.iter().sum::<usize>() < before).then_some(at)
}

fn regroup(nodes: &mut [Node], levels: &mut Vec<usize>, positions: &[usize]) {
    nodes.sort_by_key(|n| positions[n.slot]);
    levels.clear();
    for (k, pair) in nodes.windows(2).enumerate() {
        if positions[pair[0].slot] != positions[pair[1].slot] { levels.push(k + 1); }
    }
    levels.push(nodes.len());
}

/// A later folder and the earlier levels that can share its serial work.
#[derive(Clone, Copy, Debug)]
pub struct Early {
    pub level: usize,
    pub index: usize,
    pub first: Option<usize>,
}

/// A folder fed exclusively by plain leaf tracks can start its inserts
/// alongside another branch. Route its children first in their original
/// order. Leave all shared destinations and the master sum in place.
fn early_folder(nodes: &mut [Node], levels: &mut Vec<usize>, tracks: &[daw_core::Track]) -> Option<Early> {
    if levels.len() < 3 || !nodes.iter().any(|n| n.input.is_some()) { return None; }
    let mut incoming = vec![false; tracks.len()];
    let mut keyed = vec![false; tracks.len()];
    let mut children = vec![0; tracks.len()];
    for n in nodes.iter() {
        for s in &n.sends { incoming[s.slot] = true; }
        for o in &n.outs { incoming[o.to] = true; }
        for key in &n.keys { keyed[key.from] = true; }
        if let Some(p) = n.parent { children[p] += 1; }
    }
    for n in nodes.iter() {
        if let Some(p) = n.parent
            && (children[n.slot] != 0 || incoming[n.slot] || keyed[n.slot] || !n.fx.is_empty() || !n.keys.is_empty()
                || !n.hw.is_empty() || !n.sends.is_empty() || !n.outs.is_empty() || tracks[n.slot].midi_out.is_some())
        {
            incoming[p] = true;
        }
    }
    let folder = nodes.iter().filter(|n| children[n.slot] > 0 && !incoming[n.slot] && n.to_master
        && !tracks[n.slot].fx_bypass && n.fx.len() >= 6 && n.sends.is_empty() && n.keys.is_empty() && n.outs.is_empty()
        && n.auto.is_empty() && n.vca.is_empty() && tracks[n.slot].midi_out.is_none())
        .max_by_key(|n| n.fx.len())?.slot;
    let index = nodes.iter().position(|n| n.slot == folder)?;
    let mut from = 0;
    let mut best = None;
    for (level, &end) in levels.iter().enumerate() {
        if end > index { break; }
        let width = nodes[from..end].iter().map(|n| n.fx.len()).max().unwrap_or(0);
        if level > 0 && width >= 3 && nodes[from..end].iter().filter(|n| !n.fx.is_empty()).count() >= 2 {
            best = best.max(Some((width, level)));
        }
        from = end;
    }
    let (_, level) = best?;
    let mut positions = vec![0; tracks.len()];
    from = 0;
    for (i, &end) in levels.iter().enumerate() {
        for n in &nodes[from..end] {
            positions[n.slot] = if n.parent == Some(folder) { 0 } else { i };
        }
        from = end;
    }
    regroup(nodes, levels, &positions);
    let index = nodes.iter().position(|n| n.slot == folder)?;
    let level = levels.iter().position(|&end| positions[nodes[end - 1].slot] == level)?;
    let first = (1..level).rev().find(|&i| {
        nodes[levels[i - 1]..levels[i]].iter().any(|n| n.fx.len() >= 4)
    });
    Some(Early { index, level, first })
}

/// Sort nodes, given in an order where each comes after what it hears, into levels.
fn leveled(nodes: Vec<Node>, tracks: &[daw_core::Track]) -> (Vec<Node>, Vec<usize>) {
    let count = tracks.len();
    // Work back from the output. Independent final chains share one dispatch,
    // even when one sits above several levels of folders. Leave plain routing
    // between DSP levels so a wire doesn't make a whole extra FX barrier.
    let mut remaining = vec![None; count];
    let mut keyed: Vec<Vec<usize>> = vec![Vec::new(); count];
    for n in &nodes {
        for k in &n.keys {
            keyed[k.from].push(n.slot);
        }
    }
    for node in nodes.iter().rev() {
        let outs = node.parent.into_iter().chain(node.sends.iter().map(|s| s.slot))
            .chain(node.outs.iter().map(|o| o.to)).chain(keyed[node.slot].iter().copied());
        // Only destinations later in the original topological order participate.
        let (depth, step) = outs.filter_map(|to| remaining[to]).max().unwrap_or((0usize, 0usize));
        remaining[node.slot] = Some(if node.fx.is_empty() { (depth, step + 1) } else { (depth + 1, 0) });
    }
    let mut paired: Vec<_> = nodes.into_iter().map(|n| (std::cmp::Reverse(remaining[n.slot]), n)).collect();
    paired.sort_by_key(|p| p.0);
    let mut levels = Vec::new();
    for (k, w) in paired.windows(2).enumerate() {
        if w[0].0 != w[1].0 {
            levels.push(k + 1);
        }
    }
    levels.push(paired.len());
    let mut nodes: Vec<_> = paired.into_iter().map(|(_, n)| n).collect();
    if let Some(at) = overlap_chains(&nodes, &levels, tracks) {
        regroup(&mut nodes, &mut levels, &at);
    }
    (nodes, levels)
}

/// One metronome sound: a sample when it's loaded, else a tone.
pub struct ClickVoice {
    pub freq: f32,
    /// Scales the tone to sound as loud as a sine at its pitch.
    pub trim: f32,
    pub sample: Option<Arc<Clip>>,
}

/// How the metronome sounds, from the app's settings.
pub struct ClickSpec {
    pub gain: f32,
    /// The first beat of a bar, then the others.
    pub voices: [ClickVoice; 2],
    pub accent: bool,
    /// A tone's length in frames.
    pub len: usize,
    pub wave: daw_core::Wave,
    pub playback: bool,
    pub record: bool,
}

impl ClickSpec {
    pub fn new(m: &daw_core::settings::Metronome, sample_rate: f64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>) -> ClickSpec {
        let voice = |s: &daw_core::settings::ClickSound| ClickVoice {
            freq: s.pitch_hz,
            trim: click_trim(m.wave, s.pitch_hz as f64, sample_rate),
            sample: s.sample.as_deref().and_then(clips),
        };
        ClickSpec {
            gain: mix::db_to_gain(m.volume_db),
            voices: [voice(&m.accent), voice(&m.beat)],
            accent: m.accent_first_beat,
            len: ((m.length_ms / 1000.0) as f64 * sample_rate).max(1.0) as usize,
            wave: m.wave,
            playback: m.during_playback,
            record: m.during_record,
        }
    }
}

/// The partials of a click tone peaking at 1, folded back below Nyquist as the plain waveform
/// aliases.
fn click_partials(wave: daw_core::Wave, freq: f64, sample_rate: f64) -> impl Iterator<Item = (f64, f64)> + Clone {
    use std::f64::consts::PI;
    (1..=256u32).filter_map(move |n| {
        let n = n as f64;
        let odd = n % 2.0 == 1.0;
        let peak = match wave {
            daw_core::Wave::Sine => (n == 1.0).then_some(1.0)?,
            daw_core::Wave::Square => odd.then_some(4.0 / (PI * n))?,
            daw_core::Wave::Triangle => odd.then_some(8.0 / (PI * PI * n * n))?,
            daw_core::Wave::Saw => 2.0 / (PI * n),
        };
        let folded = (n * freq + sample_rate / 2.0).rem_euclid(sample_rate) - sample_rate / 2.0;
        Some((folded.abs(), peak))
    })
}

/// The level a click tone plays at so every wave sounds as loud as a sine at that pitch, by
/// ISO 532-1 loudness at a moderate listening level.
pub fn click_trim(wave: daw_core::Wave, freq: f64, sample_rate: f64) -> f32 {
    const LISTENING_DB: f64 = 70.0;
    if wave == daw_core::Wave::Sine {
        return 1.0;
    }
    let sine = daw_dsp::loudness::sone(&daw_dsp::loudness::levels(click_partials(daw_core::Wave::Sine, freq, sample_rate), LISTENING_DB));
    daw_dsp::loudness::gain_for(sine, click_partials(wave, freq, sample_rate), LISTENING_DB) as f32
}

pub fn compile(project: &Project, sample_rate: f64, generation: u64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, plugins: &mut Plugins) -> Graph {
    let count = project.tracks.len();
    let routing = project.routing();
    let (audible, feeding, leads) = hearing(project, &routing);
    let tempo = daw_core::TempoMap::new(project.tempo.clone());
    let mut rank = vec![usize::MAX; project.tracks.len()];
    for (k, i) in routing.process_order().into_iter().enumerate() {
        rank[i] = k;
    }
    let pairs: Vec<usize> = project.tracks[..count].iter().map(|t| t.pairs() as usize).collect();
    let master_pairs = project.master.pairs() as usize;
    // A muted send can open later. Keep its destination and MIDI storage in the graph.
    let active = |t: &daw_core::Track, s: &daw_core::TrackSend| !s.mute || t.automation.iter().any(|l|
        !l.off && !l.is_empty() && l.target == daw_core::Target::SendMute { send: s.id });
    let hears_midi: std::collections::HashSet<TrackId> = project.tracks.iter().flat_map(|t| t.sends.iter().filter(move |s| active(t, s))).filter(|s| s.signal.midi()).map(|s| s.to).collect();
    let mut nodes: Vec<(usize, Node)> = project.tracks[..count]
        .iter()
        .enumerate()
        .map(|(slot, t)| {
            let hw: Vec<(usize, [f32; 2], usize)> = hw_outs(&t.output.pairs).filter(|o| o.2 < pairs[slot]).collect();
            let sends_midi = t.sends.iter().any(|s| active(t, s) && s.signal.midi());
            let hears = hears_midi.contains(&t.id);
            let pc = (t.parent_chans.from as usize, t.parent_chans.to as usize);
            let folder = t.parent.and_then(|p| routing.index(p)).filter(|&p| p < count);
            let parent = folder.filter(|&p| t.parent_send && pc.0 < pairs[slot] && pc.1 < pairs[p]);
            let to_master = t.parent_send && folder.is_none() && pc.0 < pairs[slot] && pc.1 < master_pairs;
            let parent_chans = pc;
            let frames = |secs: f64| (secs * sample_rate).round() as i64;
            let heard = t.heard(project.auto_crossfade);
            let items: Vec<Region> = heard
                .iter()
                .filter_map(|h| {
                    let i = h.item.as_ref();
                    let clip = clips(&i.source_key()?).filter(|c| c.rate as f64 == sample_rate)?;
                    let (fi, fo) = h.fades;
                    let start = frames(i.position);
                    let warp = i.playback_warp();
                    // Round the source-to-timeline displacement once. Rounding both
                    // endpoints independently shifts some edits by a sample.
                    let offset = if warp.is_none() { start.saturating_add(frames(i.offset - i.position)) } else { frames(i.offset) };
                    let period = i.looped.then(|| warp.as_ref().map_or(clip.frames() as f64, |w| w.pos_at(clip.secs()) * sample_rate));
                    let live = crate::stretch::Live::new(i.id, warp, sample_rate, period, (start, offset), &clip);
                    let end = frames(i.end());
                    // RPP playback starts the fade-in at the fractional item position and
                    // measures the fade-out from the rounded start and rounded duration.
                    let fade_bounds = if i.exact_fades {
                        let fade_end = start as f64 + frames(i.length) as f64 + (fo * sample_rate - frames(fo) as f64);
                        [i.position * sample_rate, fade_end]
                    } else {
                        [start as f64, (end - 1) as f64]
                    };
                    Some(Region { fade_bounds, start, end, offset, live, gain: i.play_gain(), balance: i.play_balance(), shapes: i.fade_shapes(), fade_in: (fi * sample_rate) as f32, fade_out: (fo * sample_rate) as f32, declick: t.frozen.is_none() && !i.exact_fades, channels: i.channels, clip, volume: region_curve(i, daw_core::TakeEnv::Volume, sample_rate), pan: region_curve(i, daw_core::TakeEnv::Pan, sample_rate), mute: region_curve(i, daw_core::TakeEnv::Mute, sample_rate), looped: i.looped })
                })
                .collect();
            let clicks = if heard.iter().any(|h| h.item.click_source().is_some()) { heard.iter().filter_map(|h| click_region(&h.item, h.fades, &tempo, sample_rate, clips)).collect() } else { Vec::new() };
            let mut midi = Vec::new();
            let has_plugins = t.fx.iter().any(|s| s.plugin.is_some());
            let instruments = !t.fx_bypass && t.fx.iter().any(|s| !s.bypass && s.instrument.is_some());
            let plays = !t.fx_bypass && t.fx.iter().any(|s| !s.bypass && s.plays_notes());
            if plays || t.midi_out.is_some() || has_plugins || sends_midi {
                for i in heard.iter().map(|h| h.item.as_ref()) {
                    if i.notes().is_none() {
                        continue;
                    }
                    let clock = i.note_clock(&tempo);
                    let notes = if i.expression().is_empty() { i.played_notes(&tempo) } else { std::borrow::Cow::Borrowed(&[][..]) };
                    for n in notes.iter().filter(|n| !n.muted) {
                        let Some(ch) = i.midi_channel.map(n.channel) else { continue };
                        let start = clock.secs(n.start).max(i.position);
                        let end = clock.secs(n.start + n.length).min(i.end());
                        if end <= start {
                            continue;
                        }
                        midi.push(MidiEvent::note_on(frames(start), ch, n.pitch, n.velocity.max(1)));
                        midi.push(MidiEvent { wide_cents: 0, frame: frames(end), message: [0x80 | ch, n.pitch, n.release_velocity.min(127)] });
                    }
                    controllers(i, &tempo, &frames, &mut midi);
                }
                mpe(heard.iter().map(|h| h.item.as_ref()), &tempo, &frames, &mut midi);
            }
            let chase = NoteChase::compile(&mut midi);
            let controllers = if instruments { midi.iter().filter(|e| e.is_controller()).copied().collect() } else { Vec::new() };
            let live = t.input.midi_filter().filter(|_| t.armed && (plays || t.midi_out.is_some() || sends_midi));
            let input = t.input.audio().filter(|_| t.armed && t.monitor && !plays).map(|(c, stereo)| (c, stereo.then_some(c + 1)));
            let fx = chain(&t.fx, (t.fx_oversample, t.fx_bypass), t.pairs() as usize * 2, sample_rate, project.tempo.bpm, clips, plugins);
            let wet = wets(&t.fx, &fx);
            let quiet = quiets(&t.fx, &fx, sample_rate);
            // A muted source can feed silence into an explicitly auto-bypassed chain.
            // Keep all delay, stretch, MIDI, routing and recording paths primed.
            let can_rest_source = !t.armed && !hears && !instruments && !plays && t.id.input_track().is_none()
                && t.sends.is_empty() && t.automation.is_empty()
                && items.iter().all(|r| r.live.plain()) && t.items.iter().all(|i| i.audio_path().is_some());
            let compensates = t.fx_pdc.compensates(false);
            let over = crate::over::overs(&t.fx, t.fx_oversample, &fx, t.pairs() as usize);
            let flow = if t.fx_bypass { None } else { crate::flow::build(&t.fx, &fx, t.pairs() as usize) };
            let auto = autos(t, &fx);
            let keys = t
                .fx
                .iter()
                .enumerate()
                .filter(|(_, s)| s.plugin.is_some() || s.builtin.as_ref().is_some_and(|b| b.keyable() || s.modulation.hears_key()))
                .filter_map(|(k, s)| {
                    let pair = s.key_pair as usize;
                    let Some(key) = s.sidechain else { return (pair > 0 && pair < pairs[slot]).then_some(Key { delay: None, stage: k, from: slot, pair }) };
                    let from = routing.index(key).filter(|&j| j < count && j != slot && rank[j] < rank[slot] && pair < pairs[j])?;
                    Some(Key { delay: None, stage: k, from, pair })
                })
                .collect();
            let outs = routing
                .tapped_by(t.id)
                .iter()
                .filter_map(|&j| {
                    let o = project.tracks[j].plugin_out.filter(|o| o.track == t.id && o.pair > 0)?;
                    let stage = t.fx.iter().position(|s| s.id == o.fx && s.plugin.is_some())?;
                    (j < count && j != slot && rank[j] > rank[slot]).then_some(PluginOut { stage, pair: o.pair as usize - 1, to: j })
                })
                .collect();
            let sends = t
                .sends
                .iter()
                .filter(|s| active(t, s))
                .filter_map(|s| {
                    let to = routing.index(s.to).filter(|&j| j < count && rank[j] > rank[slot] && (s.chans.to as usize) < pairs[j] && (s.chans.from as usize) < pairs[slot])?;
                    let auto = t.automation.iter().filter(|l| l.target.send() == Some(s.id) && !l.off && !l.is_empty()).cloned().collect();
                    Some(Send { id: s.id, flat_pan: s.flat_pan, muted: s.mute, slot: to, node: 0, gain: s.gain(), mode: s.mode, mono: s.mono, audio: s.signal.audio(), midi: s.signal.midi(), delay: None, level_db: s.level_db, pan: s.pan, polarity: s.polarity, auto, chans: (s.chans.from as usize, s.chans.to as usize) })
                })
                .collect();
            let vca = leads[slot].iter().filter(|&&j| j < count).map(|&j| {
                let l = &project.tracks[j];
                VcaLead { volume_db: l.volume_db, pan: l.pan, auto: autos(l, &[]), pre_fx: daw_core::group::vca_pre_fx(&project.tracks, &project.groups, slot, j) }
            }).collect();
            let stage = t.stage(project.pan_law);
            (rank[slot], Node { track: t.id, slot, gain: vca_stage(stage, &leads[slot], &project.tracks, &project.groups, slot).gains(), feeding: feeding[slot], vca, parent, to_master, audible: audible[slot], can_rest_source, idle: Default::default(), items, clicks, input, mono: t.mono, midi, chase, controllers, prev: None, live, out: None, fx, wet, quiet, compensates, over, flow, stage, auto, sends, events: Vec::with_capacity(if has_plugins || instruments || sends_midi || hears || t.fx.iter().any(|s| s.modulation.hears_notes()) { EVENTS } else { 0 }), sent: Vec::new(), sent_sysex: Vec::new(), passes_midi: false, faded: None, took: (0, 0), source_delay: None, out_delay: None, cost: 0, compensation: 0, input_latency: 0, stage_inputs: Vec::new(), latency: 0, keys, hw, outs, parent_chans, voices: Vec::new() })
        })
        .collect();
    nodes.sort_by_key(|n| n.0);
    let (mut nodes, mut levels) = leveled(nodes.into_iter().map(|(_, n)| n).collect(), &project.tracks);
    let early = early_folder(&mut nodes, &mut levels, &project.tracks);
    let mut place = vec![0; count];
    for (k, n) in nodes.iter().enumerate() {
        place[n.slot] = k;
    }
    for s in nodes.iter_mut().flat_map(|n| n.sends.iter_mut()) {
        s.node = place[s.slot];
    }
    let midi_sends = nodes.iter().any(|n| n.sends.iter().any(|s| s.midi));
    if midi_sends {
        carry_controllers(&mut nodes);
    }
    let master_fx = chain(&project.master.fx, (project.master.fx_oversample, project.master.fx_bypass), master_pairs * 2, sample_rate, project.tempo.bpm, clips, plugins);
    let master_wet = wets(&project.master.fx, &master_fx);
    let master_quiet = quiets(&project.master.fx, &master_fx, sample_rate);
    let master_over = crate::over::overs(&project.master.fx, project.master.fx_oversample, &master_fx, master_pairs);
    let master_flow = if project.master.fx_bypass { None } else { crate::flow::build(&project.master.fx, &master_fx, master_pairs) };
    let mut cells = 0;
    for n in &mut nodes {
        n.cost = cells;
        cells += 1 + n.fx.len().max(PATCH_SLOTS);
    }
    let master_cost = cells;
    cells += 1 + master_fx.len();
    let repeat = project.repeat_range();
    let ((a, b), whole) = repeat.unwrap_or(((0.0, 0.0), false));
    let monitoring = nodes.iter().any(|n| n.input.is_some());
    Graph {
        monitors: Vec::new(),
        early,
        monitoring,
        armed: project.tracks.iter().any(|t| t.armed),
        dry_capture: project.tracks.iter().filter(|t| t.armed)
            .all(|t| !t.monitor && t.input.audio().is_some() && t.input_fx.is_empty()),
        generation,
        order: (0..nodes.len()).collect(),
        spent: vec![(0, 0); nodes.len()].into_boxed_slice(),
        blocks: 0,
        helpers: vec![usize::MAX; levels.len()].into_boxed_slice(),
        source_helpers: usize::MAX,
        level_ns: vec![0; levels.len()].into_boxed_slice(),
        source_ns: 0,
        source_order: (0..nodes.len()).collect(),
        source_cost: vec![0; nodes.len()].into_boxed_slice(),
        nodes,
        levels,
        buffers: vec![[0.0; MAX_BLOCK * 2]; count],
        taps: project.tracks[..count].iter().zip(&pairs).map(|(t, &n)| (!routing.keyed_by(t.id).is_empty()).then(|| vec![[0.0; MAX_BLOCK * 2]; n].into_boxed_slice())).collect(),
        master: project.master.strip().gains_at([], 0.0),
        master_stage: project.master.strip(),
        master_auto: project.master.automation.iter().filter(|l| !l.off && !l.is_empty() && !matches!(l.target, daw_core::Target::PlayRate | daw_core::Target::Param { .. })).cloned().collect(),
        master_params: chain_autos(&project.master.automation, &project.master.fx, &master_fx).into_iter().filter(|a| a.param.is_some()).collect(),
        rate: project.rate_lane().cloned().map(Box::new),
        tempo,
        sample_rate,
        metronome: project.metronome,
        looping: repeat.is_some(),
        loop_range: ((a * sample_rate).round() as i64, (b * sample_rate).round() as i64),
        loop_whole: whole,
        master_fx,
        master_wet,
        master_quiet,
        master_compensates: project.master.fx_pdc.compensates(true),
        master_latency: 0,
        master_inputs: Vec::new(),
        timeline: Default::default(),
        master_flow,
        master_over,
        master_outs: master_outs(&project.master.outputs, master_pairs),
        master_sum: vec![[0.0; MAX_BLOCK * 2]; master_pairs].into_boxed_slice(),
        master_extra: vec![[0.0; MAX_BLOCK * 2]; master_pairs - 1].into_boxed_slice(),
        click: ClickSpec::new(&daw_core::settings::Metronome::default(), sample_rate, clips),
        latency: 0,
        costs: (0..cells).map(|_| std::sync::atomic::AtomicU64::new(0)).collect(),
        master_cost,
        midi_sends,
        extra: pairs.iter().map(|&n| vec![[0.0; MAX_BLOCK * 2]; n - 1].into_boxed_slice()).collect(),
        meters: crate::processor::Levels::new(count),
        room: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_hands_out_its_costliest_tracks_first() {
        let mut p = Project::default();
        for _ in 0..4 {
            let t = p.new_track();
            p.tracks.push(t);
        }
        let mut g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        assert_eq!(g.levels, [4]);
        let spend = |g: &Graph, ns: [u64; 4]| {
            for (n, ns) in g.nodes.iter().zip(ns) {
                g.costs[n.cost].fetch_add(ns, std::sync::atomic::Ordering::Relaxed);
            }
        };
        g.source_cost.copy_from_slice(&[20, 10, 40, 30]);
        spend(&g, [10, 40, 20, 30]);
        (0..REORDER).for_each(|_| g.reorder());
        assert_eq!(*g.order, [1, 3, 2, 0]);
        assert_eq!(*g.source_order, [2, 3, 0, 1]);
        assert_eq!(*g.source_cost, [0; 4]);
        spend(&g, [50, 0, 0, 0]);
        (0..REORDER - 1).for_each(|_| g.reorder());
        assert_eq!(*g.order, [1, 3, 2, 0], "only every so often");
        g.reorder();
        assert_eq!(g.order[0], 0, "by what they cost lately");
    }

    #[test]
    fn every_click_wave_sounds_as_loud_as_a_sine() {
        use daw_core::Wave::*;
        for freq in [880.0, 1320.0, 1760.0] {
            let [square, saw, triangle] = [Square, Saw, Triangle].map(|w| super::click_trim(w, freq, 48000.0));
            assert!(square < saw && saw < triangle && triangle <= 1.05, "{freq} Hz");
            let sone = |w, trim: f32| daw_dsp::loudness::sone(&daw_dsp::loudness::levels(super::click_partials(w, freq, 48000.0).map(|(f, a)| (f, a * trim as f64)), 70.0));
            let sine = sone(Sine, 1.0);
            for (w, trim) in [(Square, square), (Saw, saw), (Triangle, triangle)] {
                assert!((sone(w, trim) / sine - 1.0).abs() < 0.01, "{w:?} at {freq} Hz");
            }
        }
    }

    #[test]
    fn a_convolution_plays_through_its_impulse_response() {
        let mut slot = daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Convolution").unwrap());
        if let Some(daw_core::fx::Builtin::Convolution(c)) = slot.builtin.as_mut() {
            c.mix = 1.0;
        }
        slot.impulse = Some(std::path::PathBuf::from("room.wav"));
        let mut planes = [vec![0.0f32; 3000], vec![0.0f32; 3000]];
        planes[0][2000] = 1.0;
        planes[1][2000] = 1.0;
        let clip = Arc::new(Clip::from_planes("room.wav", 48_000, planes));
        let stages = chain(std::slice::from_ref(&slot), (daw_core::fx::Oversampling::Off, false), 2, 48_000.0, 120.0, &|p: &Path| (p == Path::new("room.wav")).then(|| clip.clone()), &mut |_, _, _| None);
        let Some((_, Stage::Builtin(mut fx))) = stages.into_iter().next() else { panic!("a built-in stage") };
        let mut buf = vec![0.0f32; 2 * 4000];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        let at = 2 * (fx.latency() + 2000);
        assert!((buf[at] - 1.0).abs() < 1e-3, "the echo lands where the response has it: {}", buf[at]);
    }

    #[test]
    fn children_are_processed_before_their_folder() {
        let mut p = Project::default();
        for _ in 0..3 {
            let t = p.new_track();
            p.tracks.push(t);
        }
        let (folder, child, grandchild) = (p.tracks[0].id, p.tracks[1].id, p.tracks[2].id);
        p.track_mut(child).unwrap().parent = Some(folder);
        p.track_mut(grandchild).unwrap().parent = Some(child);
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        let order: Vec<usize> = g.nodes.iter().map(|n| n.slot).collect();
        assert_eq!(order, vec![2, 1, 0]);
        assert_eq!(g.nodes[0].parent, Some(1));
        assert_eq!(g.nodes[2].parent, None);
    }

    #[test]
    fn a_track_hearing_midi_through_sends_catches_up_on_their_controllers() {
        use daw_core::{Cc, Item, SendSignal, TrackSend};
        let mut p = Project::default();
        for _ in 0..3 {
            let t = p.new_track();
            p.tracks.push(t);
        }
        let ids: Vec<TrackId> = p.tracks.iter().map(|t| t.id).collect();
        let mut keys = Item::midi(0.0, 4.0, Vec::new());
        keys.midi_mut().unwrap().1.push(Cc::new(1.0, Cc::MOD, 90));
        p.tracks[0].items.push(keys);
        p.tracks[0].sends.push(TrackSend { signal: SendSignal::Midi, ..TrackSend::new(ids[1]) });
        p.tracks[1].sends.push(TrackSend { signal: SendSignal::Midi, ..TrackSend::new(ids[2]) });
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        let at = |id: TrackId| g.nodes.iter().find(|n| n.track == id).unwrap();
        let modwheel = |n: &Node| n.controllers.iter().any(|e| e.message == [0xB0, Cc::MOD, 90]);
        assert!(modwheel(at(ids[1])) && modwheel(at(ids[2])), "passed along both sends");
        p.tracks[1].sends[0].signal = SendSignal::Audio;
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        assert!(!g.nodes.iter().find(|n| n.track == ids[2]).unwrap().controllers.iter().any(|e| e.message[1] == Cc::MOD), "not through an audio send");
    }

    #[test]
    fn cc_shapes_glide_and_items_force_their_channel() {
        use daw_core::{Cc, Item, MidiChannel, Shape};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "out".into(), channel: 0 });
        p.tracks.push(t);
        let mut keys = Item::midi(0.0, 4.0, vec![daw_core::Note { start: 0.0, length: 1.0, pitch: 60, velocity: 100, release_velocity: 87, id: 0, muted: false, channel: 3 }]);
        let cc = &mut keys.midi_mut().unwrap().1;
        cc.push(Cc { shape: Shape::Bezier, tension: 0.6, channel: 3, ..Cc::new(0.0, Cc::MOD, 0) });
        cc.push(Cc { channel: 3, ..Cc::new(2.0, Cc::MOD, 127) });
        keys.midi_channel = MidiChannel::force(9);
        p.tracks[0].items.push(keys);
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        let n = &g.nodes[0];
        assert!(n.midi.iter().any(|e| e.message == [0x89, 60, 87]), "note-off carries its own velocity on the forced channel");
        assert!(n.midi.iter().any(|e| e.message == [0x99, 60, 100]), "the note plays on the forced channel");
        let values: Vec<(i64, u8)> = n.midi.iter().filter(|e| e.message[0] == 0xB9 && e.message[1] == Cc::MOD).map(|e| (e.frame, e.message[2])).collect();
        assert!(values.len() > 100 && values.windows(2).all(|w| w[1].1 > w[0].1 && w[1].0 >= w[0].0), "the bezier glides up a step at a time");
        let half = values.iter().find(|(f, _)| *f >= 24_000).unwrap().1;
        let linear = 64;
        assert!(half + 10 < linear, "a positive tension bends towards a fast end, so it's under a straight line half way: {half}");
        let mut only = p.clone();
        only.tracks[0].items[0].midi_channel = MidiChannel::only(2);
        let g = compile(&only, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        assert!(g.nodes[0].midi.is_empty(), "a channel filter leaves out the other channels");
    }

    #[test]
    fn automation_moves_gain_and_built_in_parameters() {
        use daw_core::{Lane, Point, Shape, Target};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.fx = vec![daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap())];
        daw_core::FxSlot::number(&mut t.fx);
        let fx = t.fx[0].id;
        let lane = |target, points| Lane { target, curve: daw_core::Curve::new(points), off: false, items: Vec::new(), trim: false, normalized: false };
        t.automation = vec![
            lane(Target::Volume, vec![Point::new(0.0, 0.0), Point::new(1.0, -6.0)]),
            lane(Target::Mute, vec![Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(2.0, 1.0)]),
            lane(Target::Param { fx, param: 0 }, vec![Point::new(0.0, -40.0)]),
        ];
        p.tracks.push(t);
        p.master.fx = p.tracks[0].fx.clone();
        p.master.automation.push(lane(Target::Param { fx, param: 0 }, vec![Point::new(0.0, -32.0)]));
        let mut g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        automate_chain(&g.master_params, &mut g.master_fx, |_| 0.0);
        let Stage::Builtin(master) = &g.master_fx[0].1 else { panic!() };
        assert_eq!(master.settings().get(0), Some(-32.0));
        let n = &mut g.nodes[0];
        let center = mix::pan_gains(0.0)[0];
        assert!((n.gain_at(0.0, 48000.0)[0][0] - center).abs() < 1e-5);
        assert!((n.gain_at(1.0, 48000.0)[0][0] - mix::db_to_gain(-6.0) * center).abs() < 1e-5);
        assert_eq!(n.gain_at(2.5, 48000.0), daw_core::strip::SILENT, "muted from 2s");
        n.automate_fx(0.0);
        let Stage::Builtin(c) = &n.fx[0].1 else { panic!() };
        assert_eq!(c.settings().get(0), Some(-40.0));
    }

    fn bent_clip(position: f64, pitch: u8, bend: f32) -> daw_core::Item {
        let note = daw_core::Note { start: 0., length: 4., pitch, velocity: 100, release_velocity: 45, id: 0, muted: false, channel: 0 };
        let mut item = daw_core::Item::midi(position, 1., vec![note]);
        let (notes, expr) = item.expression_mut().unwrap();
        daw_core::expression::set_curve(notes, expr, 0, daw_core::Expr::Pitch, vec![daw_core::ExprPoint { shape: Default::default(), at: 0., value: bend, tension: 0. }]).unwrap();
        item
    }

    #[test]
    fn chase_restarts_only_held_voices_with_current_member_expression() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "out".into(), channel: 0 });
        t.items = vec![bent_clip(0., 60, 60.), bent_clip(0.25, 67, -3.)];
        p.tracks.push(t);
        let g = compile(&p, 48_000., 1, &|_| None, &mut |_, _, _| None);
        let n = &g.nodes[0];
        let events = |pos| {
            let mut events = Vec::with_capacity(16);
            assert_no_alloc::assert_no_alloc(|| n.chase.as_ref().unwrap().emit(&n.midi, pos, |e| events.push(e)));
            events
        };
        assert!(events(0).is_empty());
        assert_eq!(events(12000).last(), Some(&MidiEvent::note_on(12000, 1, 60, 100)));
        let chord = events(24000);
        assert!(chord.contains(&MidiEvent::expression(24000, 1, daw_core::Expr::Pitch, 60.)));
        assert!(chord.contains(&MidiEvent::expression(24000, 2, daw_core::Expr::Pitch, -3.)));
        assert_eq!(chord.iter().filter(|e| !e.is_controller()).count(), 2);
        assert!(events(48000).iter().all(|e| e.message[0] & 15 == 2));
        assert!(events(60000).is_empty());
    }

    #[test]
    fn overlapping_clips_share_member_channels_but_keep_their_own_bends() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "out".into(), channel: 0 });
        // Reversed clip order, same local expression ID, opposite bends.
        t.items = vec![bent_clip(0.25, 67, -3.), bent_clip(0., 60, 4.)];
        p.tracks.push(t);
        let g = compile(&p, 48_000., 1, &|_| None, &mut |_, _, _| None);
        let events = &g.nodes[0].midi;
        for (ch, pitch, frame, bend) in [(1, 60, 0, 4.), (2, 67, 12000, -3.)] {
            assert!(events.contains(&MidiEvent::note_on(frame, ch, pitch, 100)));
            assert!(events.contains(&MidiEvent::expression(frame, ch, daw_core::Expr::Pitch, bend)));
            assert!(events.iter().any(|e| e.message == [0x80 | ch, pitch, 45]));
        }
    }

    #[test]
    fn mpe_keeps_short_bend_peaks_and_uses_the_editors_curve() {
        use daw_core::{Expr, ExprPoint};
        let mut item = bent_clip(0., 60, 0.);
        let curve = &mut item.expression_mut().unwrap().1[0];
        curve.points[0].tension = 0.7;
        curve.points.extend([
            ExprPoint { shape: Default::default(), at: 0.5, value: 2., tension: 0. },
            ExprPoint { shape: Default::default(), at: 0.502, value: 8., tension: 0. },
            ExprPoint { shape: Default::default(), at: 0.504, value: 2., tension: 0. },
        ]);
        let expected = curve.value_at(0.25);
        let tempo = daw_core::TempoMap::new(daw_core::Tempo::new(120., 4, 4));
        let mut events = Vec::new();
        mpe([&item].into_iter(), &tempo, &|t| (48000. * t).round() as i64, &mut events);
        assert!(events.contains(&MidiEvent::expression(6000, 1, Expr::Pitch, expected)));
        assert!(events.contains(&MidiEvent::expression(12048, 1, Expr::Pitch, 8.)));
    }

    #[test]
    fn mpe_overflow_never_rebends_held_or_explicitly_routed_notes() {
        let p = Project::default();
        let tempo = daw_core::TempoMap::new(p.tempo);
        let mut events = vec![MidiEvent::note_on(0, 1, 39, 80)];
        let mut clips: Vec<_> = (40..55).map(|pitch| bent_clip(0., pitch, 2.)).collect();
        clips.push(bent_clip(1., 55, 4.));
        mpe(clips.iter(), &tempo, &|t| (48000. * t).round() as i64, &mut events);
        assert!(events.contains(&MidiEvent::note_on(0, 0, 54, 100)));
        assert!(events.contains(&MidiEvent::note_on(48000, 2, 55, 100)));
        let bends: Vec<_> = events.iter().filter(|e| e.frame == 0 && e.message[0] & 0xf0 == 0xe0).map(|e| e.message[0] & 15).collect();
        assert_eq!(bends, (2..16).collect::<Vec<_>>());
    }

    #[test]
    fn notes_with_expression_play_as_mpe_each_on_a_channel_of_its_own() {
        use daw_core::{Expr, ExprPoint, Item, Note};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        let n = |start, pitch| Note { start, length: 1.0, pitch, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut item = Item::midi(0.0, 4.0, vec![n(0.0, 60), n(0.0, 64), n(2.0, 67)]);
        let (notes, expr) = item.expression_mut().unwrap();
        daw_core::expression::set_curve(notes, expr, 1, Expr::Pitch, vec![ExprPoint { shape: Default::default(), at: 0.0, value: 0.0, tension: 0. }, ExprPoint { shape: Default::default(), at: 1.0, value: 12.0, tension: 0. }]).unwrap();
        t.items.push(item);
        p.tracks.push(t);
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        let midi = &g.nodes[0].midi;
        let ons: Vec<(u8, u8)> = midi.iter().filter(|e| e.message[0] & 0xF0 == 0x90).map(|e| (e.message[0] & 0x0F, e.message[1])).collect();
        assert_eq!(ons.len(), 3);
        assert!(ons.iter().all(|&(c, _)| c > 0), "member channels only");
        assert_ne!(ons[0].0, ons[1].0, "notes sounding together get channels of their own");
        let ch = ons.iter().find(|o| o.1 == 64).unwrap().0;
        let bends: Vec<&MidiEvent> = midi.iter().filter(|e| e.message[0] == 0xE0 | ch).collect();
        assert!(bends.len() > 10, "the curve is sent along the note");
        let last = bends.last().unwrap().message;
        let semis = (((last[2] as i32) << 7 | last[1] as i32) - 8192) as f32 / 8192.0 * daw_core::expression::PITCH_RANGE;
        assert!(semis > 11.0, "{semis}");
        let on = midi.iter().position(|e| e.message[0] == 0x90 | ch).unwrap();
        let first = midi.iter().position(|e| e.message[0] == 0xE0 | ch).unwrap();
        assert!(first < on, "the starting bend is set before the note sounds");
    }

    #[test]
    fn a_looped_midi_item_plays_its_source_again_each_pass_ending_its_notes_at_each_pass() {
        use daw_core::{Item, Note, Source};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "out".into(), channel: 0 });
        let n = |start, length, pitch| Note { start, length, pitch, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut item = Item::midi(0.0, 6.0, vec![n(0.0, 1.0, 60), n(3.5, 2.0, 64)]);
        item.looped = true;
        item.set_midi_length(4.0);
        if let Source::Midi { pool, .. } = &mut item.takes[0].source {
            *pool = Some(1);
        }
        let copy = Item { position: 8.0, length: 3.0, ..item.clone() };
        t.items.extend([item, copy]);
        p.tracks.push(t);
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_, _, _| None);
        let at = |secs: f64| (secs * 48_000.0).round() as i64;
        let on = |pitch: u8| g.nodes[0].midi.iter().filter(|e| e.message[0] == 0x90 && e.message[1] == pitch && e.message[2] > 0).map(|e| e.frame).collect::<Vec<_>>();
        let off = |pitch: u8| g.nodes[0].midi.iter().filter(|e| e.message[1] == pitch && (e.message[0] == 0x80 || (e.message[0] == 0x90 && e.message[2] == 0))).map(|e| e.frame).collect::<Vec<_>>();
        assert_eq!(on(60), [0.0, 2.0, 4.0, 8.0, 10.0].map(at), "every pass of both pooled items");
        assert_eq!(on(64), [1.75, 3.75, 5.75, 9.75].map(at));
        assert_eq!(off(64), [2.0, 4.0, 6.0, 10.0].map(at), "a note past its pass's end stops there");
        let midi = &g.nodes[0].midi;
        let k = midi.iter().position(|e| e.frame == at(2.0) && e.message[1] == 64).unwrap();
        let next = midi.iter().position(|e| e.frame == at(2.0) && e.message[0] == 0x90 && e.message[1] == 60).unwrap();
        assert!(k < next, "the last pass's note off comes before the next pass starts");
    }
}
