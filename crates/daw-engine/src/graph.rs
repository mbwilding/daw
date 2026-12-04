use crate::instrument::Voices;
use daw_core::{Project, TrackId, mix};
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

pub const MAX_TRACKS: usize = 1024;
pub const MAX_BLOCK: usize = 256;

pub type Buffer = [f32; MAX_BLOCK * 2];

/// A MIDI message at a timeline frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiEvent {
    pub frame: i64,
    pub message: [u8; 3],
}

impl MidiEvent {
    pub fn note(frame: i64, pitch: u8, velocity: u8) -> Self {
        MidiEvent { frame, message: if velocity > 0 { [0x90, pitch, velocity] } else { [0x80, pitch, 0] } }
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
        MidiEvent { frame, message }
    }
}

/// How finely an expression curve is sent between its points, in beats.
const EXPRESSION_STEP: f64 = 1.0 / 64.0;

/// An item's notes with per-note expression as MPE: each note on a member channel of its own
/// (2 to 16, reused once free), its expression as that channel's pitch bend, pressure and
/// CC 74, set before the note starts and sent along it.
fn mpe(item: &daw_core::Item, tempo: &daw_core::Tempo, frames: &dyn Fn(f64) -> i64, midi: &mut Vec<MidiEvent>) {
    let (Some(notes), expr) = (item.notes(), item.expression()) else { return };
    let mut free_at = [f64::NEG_INFINITY; 15];
    for n in notes {
        let start = item.note_secs(tempo, n.start).max(item.position);
        let end = item.note_secs(tempo, n.start + n.length).min(item.end());
        if end <= start {
            continue;
        }
        let c = (0..15).filter(|&c| free_at[c] <= start).min_by(|&a, &b| free_at[a].total_cmp(&free_at[b])).unwrap_or_else(|| (0..15).min_by(|&a, &b| free_at[a].total_cmp(&free_at[b])).unwrap_or(0));
        free_at[c] = end;
        let ch = c as u8 + 1;
        for kind in daw_core::Expr::ALL {
            let curve = expr.iter().find(|e| n.id != 0 && e.note == n.id && e.kind == kind);
            midi.push(MidiEvent::expression(frames(start), ch, kind, curve.map_or(kind.neutral(), |c| c.value_at(0.0))));
            let Some(curve) = curve else { continue };
            let mut last = curve.value_at(0.0);
            let mut at = EXPRESSION_STEP;
            while at < n.length {
                let v = curve.value_at(at);
                let secs = item.note_secs(tempo, n.start + at);
                if (v - last).abs() > 1e-4 && secs >= start && secs < end {
                    midi.push(MidiEvent::expression(frames(secs), ch, kind, v));
                    last = v;
                }
                at += EXPRESSION_STEP;
            }
        }
        midi.push(MidiEvent { frame: frames(start), message: [0x90 | ch, n.pitch, n.velocity.clamp(1, 127)] });
        midi.push(MidiEvent { frame: frames(end), message: [0x80 | ch, n.pitch, 0] });
    }
}

pub struct Node {
    pub track: TrackId,
    pub slot: usize,
    pub gain: [f32; 2],
    /// The folder it plays through, when it plays through one.
    pub parent: Option<usize>,
    /// Plays into the master: it sends up and has no folder.
    pub to_master: bool,
    pub audible: bool,
    pub items: Vec<Region>,
    /// Input channels heard through the track: left, and right when stereo.
    pub input: Option<(usize, Option<usize>)>,
    /// Mix the items and input to mono before the effects.
    pub mono: bool,
    /// The track's notes and controllers in time order, offs before ons at the same frame.
    pub midi: Vec<MidiEvent>,
    /// Armed with an instrument, so it plays MIDI input.
    pub live: bool,
    /// The external port and channel the track's MIDI goes to, set by the engine.
    pub out: Option<(u8, u8)>,
    /// The track's effects, each with its slot in the chain.
    pub fx: Vec<(usize, Stage)>,
    pub volume_db: f32,
    pub pan: f32,
    pub auto: Vec<Auto>,
    pub sends: Vec<Send>,
    /// MIDI for the track's plugins in the block being worked out, with room set aside so the
    /// audio thread never grows it. Empty with no room when the track has no plugins.
    pub events: Vec<daw_host::Event>,
    /// Holds back the track's own items and input to line up with folder children
    /// or sends that reach it later through plugins with latency.
    pub source_delay: Option<Delay>,
    /// Holds back the track's output to its folder or the master, to line up with slower paths.
    pub out_delay: Option<Delay>,
    /// Frames of plugin latency from the track's sources to its output.
    pub latency: usize,
    /// Effects driven by another track's sound.
    pub keys: Vec<Key>,
    /// The device output pairs it also plays straight to.
    pub hw: Vec<usize>,
    /// Plugins' extra outputs that other tracks play.
    pub outs: Vec<PluginOut>,
}

/// A plugin's extra output pair that another track plays: the plugin's slot in the chain, the
/// pair, and the track's slot.
pub struct PluginOut {
    pub stage: usize,
    pub pair: usize,
    pub to: usize,
}

/// Device output pairs a track can play straight to.
pub const OUT_PAIRS: usize = 8;

/// An effect in a chain keyed from another track: its slot, and the track's slot.
pub struct Key {
    pub stage: usize,
    pub from: usize,
}

/// New mix settings for the running graph when nothing else changed: fader, pan, mute and solo,
/// send levels and built-in effect settings, so the graph isn't built again.
pub struct Mix {
    pub generation: u64,
    pub master: [f32; 2],
    pub master_fx: Vec<Option<daw_core::Builtin>>,
    pub master_mods: Vec<Modulation>,
    /// By track index.
    pub nodes: Vec<NodeMix>,
}

pub struct NodeMix {
    pub gain: [f32; 2],
    pub audible: bool,
    pub volume_db: f32,
    pub pan: f32,
    /// Each send's gain, by the index of the track it goes to.
    pub sends: Vec<(usize, [f32; 2])>,
    /// Each chain slot's built-in settings.
    pub fx: Vec<Option<daw_core::Builtin>>,
    /// Each chain slot's modulation, where it changed.
    pub mods: Vec<Modulation>,
}

/// A slot's modulation as a [`Mix`] carries it: a new modulator, or none to take it away.
pub enum Modulation {
    Same,
    New(Option<Box<daw_dsp::modulate::Modulator>>),
}

fn modulations(slots: &[daw_core::FxSlot], before: &[daw_core::FxSlot], rate: f32) -> Vec<Modulation> {
    slots
        .iter()
        .enumerate()
        .map(|(k, s)| match before.get(k) {
            Some(b) if b.modulation == s.modulation => Modulation::Same,
            _ => Modulation::New((!s.modulation.is_empty()).then(|| Box::new(daw_dsp::modulate::Modulator::new(&s.modulation, rate)))),
        })
        .collect()
}

impl Mix {
    /// The settings `project` carries; modulators are built only where they differ from `before`.
    pub fn new(project: &Project, before: &Project, generation: u64, rate: f32) -> Mix {
        let gains = |db: f32, pan: f32| {
            let g = mix::db_to_gain(db);
            let [l, r] = mix::pan_gains(pan);
            [g * l, g * r]
        };
        let nodes = project.tracks[..project.tracks.len().min(MAX_TRACKS)]
            .iter()
            .map(|t| NodeMix {
                gain: gains(t.volume_db, t.pan),
                audible: mix::audible(project, t.id),
                volume_db: t.volume_db,
                pan: t.pan,
                sends: t.sends.iter().filter(|s| !s.mute).filter_map(|s| Some((project.index_of(s.to)?, gains(s.level_db, s.pan)))).collect(),
                fx: t.fx.iter().map(|s| s.builtin).collect(),
                mods: modulations(&t.fx, before.track(t.id).map_or(&[], |b| &b.fx), rate),
            })
            .collect();
        let master_mods = modulations(&project.master.fx, &before.master.fx, rate);
        Mix { generation, master: gains(project.master.volume_db, project.master.pan), master_fx: project.master.fx.iter().map(|s| s.builtin).collect(), master_mods, nodes }
    }

    /// Put these settings into the running graph. Never allocates: replaced modulators stay
    /// in the mix, which is freed off the audio thread.
    pub fn apply(&mut self, g: &mut Graph) {
        g.generation = self.generation;
        g.master = self.master;
        configure(&mut g.master_fx, &self.master_fx, &mut self.master_mods);
        for node in g.nodes.iter_mut() {
            let Some(n) = self.nodes.get_mut(node.slot) else { continue };
            node.gain = n.gain;
            node.audible = n.audible;
            node.volume_db = n.volume_db;
            node.pan = n.pan;
            for s in node.sends.iter_mut() {
                if let Some(&(_, gain)) = n.sends.iter().find(|(to, _)| *to == s.slot) {
                    s.gain = gain;
                }
            }
            configure(&mut node.fx, &n.fx, &mut n.mods);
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
        x.id == y.id && x.bypass == y.bypass && x.impulse == y.impulse && x.instrument == y.instrument && x.modulation.hears_notes() == y.modulation.hears_notes() && x.sidechain == y.sidechain && x.format == y.format && x.plugin == y.plugin && x.builtin.as_ref().map(|b| (std::mem::discriminant(b), b.latency_key())) == y.builtin.as_ref().map(|b| (std::mem::discriminant(b), b.latency_key()))
    };
    let chain = |x: &[daw_core::FxSlot], y: &[daw_core::FxSlot]| x.len() == y.len() && x.iter().zip(y).all(|(x, y)| slot(x, y));
    let track = |x: &daw_core::Track, y: &daw_core::Track| {
        x.id == y.id
            && x.parent == y.parent
            && x.armed == y.armed
            && x.monitor == y.monitor
            && x.mono == y.mono
            && x.input == y.input
            && x.midi_out == y.midi_out
            && x.output == y.output
            && x.plugin_out == y.plugin_out
            && x.items == y.items
            && x.automation == y.automation
            && chain(&x.fx, &y.fx)
            && x.sends.len() == y.sends.len()
            && x.sends.iter().zip(&y.sends).all(|(s, t)| s.to == t.to && s.pre_fader == t.pre_fader && s.mute == t.mute)
    };
    a.tempo == b.tempo
        && a.loop_range == b.loop_range
        && a.looping == b.looping
        && a.metronome == b.metronome
        && chain(&a.master.fx, &b.master.fx)
        && a.master.outputs == b.master.outputs
        && a.tracks.len() == b.tracks.len()
        && a.tracks.iter().zip(&b.tracks).all(|(x, y)| track(x, y))
}

/// A fixed delay in frames, for plugin delay compensation.
pub struct Delay {
    buf: Box<[[f32; 2]]>,
    at: usize,
}

impl Delay {
    pub fn new(frames: usize) -> Option<Delay> {
        (frames > 0).then(|| Delay { buf: vec![[0.0; 2]; frames].into_boxed_slice(), at: 0 })
    }

    /// Put a frame in and take out the one from `frames` ago.
    #[inline]
    pub fn push(&mut self, f: [f32; 2]) -> [f32; 2] {
        let out = std::mem::replace(&mut self.buf[self.at], f);
        self.at = if self.at + 1 == self.buf.len() { 0 } else { self.at + 1 };
        out
    }

    /// Delay interleaved stereo in place.
    pub fn run(&mut self, x: &mut [f32]) {
        for f in x.as_chunks_mut::<2>().0 {
            *f = self.push(*f);
        }
    }
}

/// Line up every path through the graph so that sound meeting at a folder, a send's target or
/// the master arrives together, whatever latency its plugins add on the way. `latency` gives
/// each running stage's delay in frames.
pub fn compensate(g: &mut Graph, latency: &mut dyn FnMut(&Stage) -> usize) {
    let slots = g.buffers.len();
    let mut arrive = vec![0usize; slots];
    let mut master = 0usize;
    let mut out = vec![0usize; g.nodes.len()];
    for (k, node) in g.nodes.iter_mut().enumerate() {
        let own: usize = node.fx.iter().map(|(_, s)| latency(s)).sum();
        node.latency = own;
        out[k] = arrive[node.slot] + own;
        match node.parent.filter(|&p| p != node.slot) {
            Some(p) => arrive[p] = arrive[p].max(out[k]),
            None if node.to_master => master = master.max(out[k]),
            None => {}
        }
        for s in &node.sends {
            arrive[s.slot] = arrive[s.slot].max(out[k]);
        }
    }
    for (k, node) in g.nodes.iter_mut().enumerate() {
        let sources = !node.items.is_empty() || node.input.is_some();
        node.source_delay = if sources { Delay::new(arrive[node.slot]) } else { None };
        let to = node.parent.filter(|&p| p != node.slot).map_or(master, |p| arrive[p]);
        node.out_delay = Delay::new(to - out[k]);
        for s in node.sends.iter_mut() {
            s.delay = Delay::new(arrive[s.slot] - out[k]);
        }
        node.latency = out[k];
    }
    g.latency = master + g.master_fx.iter().map(|(_, s)| latency(s)).sum::<usize>();
}

/// How many MIDI events a track's plugins can hear in one block.
pub const EVENTS: usize = 1024;

/// A copy of a track's sound into a track worked out after it.
pub struct Send {
    pub slot: usize,
    pub gain: [f32; 2],
    pub pre: bool,
    pub delay: Option<Delay>,
}

/// An automation lane the audio thread plays: volume, pan, mute, or a built-in effect's
/// parameter. Plugin parameters are moved from the main thread, through the plugin.
pub struct Auto {
    pub lane: daw_core::Lane,
    /// For a parameter, its effect's place in [`Node::fx`] and the parameter's index.
    pub param: Option<(usize, usize)>,
}

impl Node {
    /// The left and right gain at `secs` with automation applied.
    pub fn gain_at(&self, secs: f64) -> [f32; 2] {
        if !self.audible {
            return [0.0; 2];
        }
        let mut db = self.volume_db;
        let mut pan = self.pan;
        for a in self.auto.iter().filter(|a| a.param.is_none()) {
            let Some(v) = a.lane.value_at(secs) else { continue };
            match a.lane.target {
                daw_core::Target::Volume => db = if v <= daw_core::automation::VOLUME_MIN { mix::MIN_DB } else { v as f32 },
                daw_core::Target::Pan => pan = v as f32,
                daw_core::Target::Mute if v >= 0.5 => return [0.0; 2],
                _ => {}
            }
        }
        let g = mix::db_to_gain(db);
        let [l, r] = mix::pan_gains(pan);
        [g * l, g * r]
    }

    /// Set automated built-in parameters to their values at `secs`.
    pub fn automate_fx(&mut self, secs: f64) {
        for a in &self.auto {
            let (Some((stage, index)), Some(v)) = (a.param, a.lane.value_at(secs)) else { continue };
            let Some((_, Stage::Builtin(fx))) = self.fx.get_mut(stage) else { continue };
            let old = *fx.settings();
            let mut new = old;
            new.set(index, v as f32);
            if new != old {
                fx.configure(&new);
            }
        }
    }
}

/// The lanes of a track the audio thread plays, matched to the chain as compiled.
fn autos(t: &daw_core::Track, fx: &[(usize, Stage)]) -> Vec<Auto> {
    t.automation
        .iter()
        .filter(|l| !l.off && !l.is_empty())
        .filter_map(|l| {
            let param = match l.target {
                daw_core::Target::Param { fx: id, param } => {
                    let slot = t.fx.iter().position(|s| s.id == id && s.builtin.is_some())?;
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
    /// `run` is only filled for a new instance: a running one moves over from the old graph.
    Plugin { key: u64, bypass: bool, run: Option<daw_host::Processor> },
}

/// Makes a processor for a newly added plugin slot. `None` leaves the slot out, for a plugin
/// that failed to load, `Some(None)` keeps one that is already running.
pub type Plugins<'a> = dyn FnMut(&daw_core::FxSlot) -> Option<Option<daw_host::Processor>> + 'a;

/// A chain's effects ready to run: built-ins that aren't bypassed, and every plugin.
pub fn chain(slots: &[daw_core::FxSlot], rate: f64, bpm: f64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, plugins: &mut Plugins) -> Vec<(usize, Stage)> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(k, s)| match &s.plugin {
            Some(p) => Some((k, Stage::Plugin { key: p.instance, bypass: s.bypass, run: plugins(s)? })),
            None if s.bypass => None,
            None if s.instrument.is_some() => {
                let v = Voices::new(s.instrument.as_ref()?, rate as f32, clips);
                for c in v.clips().filter(|c| c.is_streamed()) {
                    let _ = c.ensure(0..c.frames());
                }
                Some((k, Stage::Instrument(Box::new(v))))
            }
            None => {
                let mut fx = daw_dsp::Fx::new(s.builtin.as_ref()?, rate as f32, bpm as f32);
                if let Some(clip) = s.impulse.as_deref().and_then(clips).filter(|c| c.rate as f64 == rate) {
                    let (id, ir) = impulse(&clip, rate);
                    fx.set_impulse(id, [&ir[0], &ir[1]]);
                }
                fx.modulate(&s.modulation);
                Some((k, Stage::Builtin(fx)))
            }
        })
        .collect()
}

/// An impulse response's channels, up to the longest a convolution plays, and an id for it.
fn impulse(clip: &Clip, rate: f64) -> (u64, [Vec<f32>; 2]) {
    let frames = clip.frames().min((daw_dsp::LONGEST_SECS as f64 * rate) as usize);
    let _ = clip.ensure(0..frames);
    let mut ir = [Vec::with_capacity(frames), Vec::with_capacity(frames)];
    for i in 0..frames {
        let [l, r] = clip.frame(i).unwrap_or([0.0; 2]);
        ir[0].push(l);
        ir[1].push(r);
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    clip.path.hash(&mut h);
    frames.hash(&mut h);
    (h.finish(), ir)
}

/// Hand running built-in state from `old` to the same slots in `new`.
pub fn adopt_chain(new: &mut [(usize, Stage)], old: &mut [(usize, Stage)]) {
    for (k, stage) in new.iter_mut() {
        match stage {
            Stage::Builtin(fx) => {
                if let Some((_, Stage::Builtin(o))) = old.iter_mut().find(|(j, s)| j == k && matches!(s, Stage::Builtin(_))) {
                    fx.adopt(o);
                }
            }
            Stage::Instrument(v) => {
                if let Some((_, Stage::Instrument(o))) = old.iter_mut().find(|(j, s)| j == k && matches!(s, Stage::Instrument(_))) {
                    v.adopt(o);
                }
            }
            Stage::Plugin { .. } => {}
        }
    }
}

impl Graph {
    fn stages(&mut self) -> impl Iterator<Item = &mut Stage> {
        self.nodes.iter_mut().flat_map(|n| n.fx.iter_mut()).chain(self.master_fx.iter_mut()).map(|(_, s)| s)
    }

    /// Move running plugins from the graph being replaced, wherever they sit now, and stop
    /// the ones left behind so they can be dropped off the audio thread.
    pub fn adopt_plugins(&mut self, old: &mut Graph) {
        for stage in self.stages() {
            let Stage::Plugin { key, run: run @ None, .. } = stage else { continue };
            *run = old.stages().find_map(|s| match s {
                Stage::Plugin { key: k, run, .. } if k == key && run.is_some() => run.take(),
                _ => None,
            });
        }
        for stage in old.stages() {
            if let Stage::Plugin { run: Some(p), .. } = stage {
                p.stop();
            }
        }
    }
}

/// An item ready to play: where it sits on the timeline and where it reads its clip, in frames.
#[derive(Clone, Debug)]
pub struct Region {
    pub start: i64,
    pub end: i64,
    pub offset: i64,
    pub gain: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub shapes: [daw_core::FadeShape; 2],
    /// Whether its edges get the short fade that stops clicks. A frozen track's render has its
    /// edges already.
    pub declick: bool,
    pub clip: Arc<Clip>,
    /// The take's volume envelope in dB, by frames from `start`.
    pub volume: Option<Box<daw_core::Curve>>,
    pub channels: daw_core::ChannelMode,
}

/// An immutable render plan compiled off the audio thread. Nodes run deepest first, so a
/// folder's children are summed into its buffer before the folder applies its own fader.
pub struct Graph {
    pub generation: u64,
    pub nodes: Vec<Node>,
    pub buffers: Vec<Buffer>,
    pub master: [f32; 2],
    pub tempo: daw_core::Tempo,
    pub sample_rate: f64,
    pub metronome: bool,
    pub looping: bool,
    pub loop_range: (i64, i64),
    /// Repeat covers the whole project rather than loop points, so recording runs on past it.
    pub loop_whole: bool,
    pub monitoring: bool,
    pub armed: bool,
    pub master_fx: Vec<(usize, Stage)>,
    /// The device output pairs the master plays to.
    pub master_outs: [bool; OUT_PAIRS],
    pub click: ClickSpec,
    /// Frames of plugin latency from the sources to the output, at its longest path.
    pub latency: usize,
    /// Each track's sound after its effects and before its fader, kept for the tracks it
    /// drives as a sidechain.
    pub taps: Vec<Option<Box<Buffer>>>,
    /// Where each level of `nodes` ends. A level's tracks hear only tracks in levels before it,
    /// so they can be worked out at once.
    pub levels: Vec<usize>,
}

/// Sort nodes, given in an order where each comes after what it hears, into levels.
fn leveled(nodes: Vec<Node>, count: usize) -> (Vec<Node>, Vec<usize>) {
    let mut level = vec![0usize; count];
    let mut done = vec![false; count];
    let mut of = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let l = level[node.slot];
        of.push(l);
        done[node.slot] = true;
        let outs = node.parent.filter(|&p| p != node.slot).into_iter().chain(node.sends.iter().map(|s| s.slot)).chain(node.outs.iter().map(|o| o.to));
        for to in outs.filter(|&to| !done[to]) {
            level[to] = level[to].max(l + 1);
        }
        for other in nodes.iter().filter(|o| !done[o.slot] && o.keys.iter().any(|k| k.from == node.slot)) {
            level[other.slot] = level[other.slot].max(l + 1);
        }
    }
    let mut paired: Vec<(usize, Node)> = of.into_iter().zip(nodes).collect();
    paired.sort_by_key(|p| p.0);
    let mut levels = Vec::new();
    for (k, w) in paired.windows(2).enumerate() {
        if w[0].0 != w[1].0 {
            levels.push(k + 1);
        }
    }
    levels.push(paired.len());
    (paired.into_iter().map(|(_, n)| n).collect(), levels)
}

/// One metronome sound: a sample when it's loaded, else a tone.
pub struct ClickVoice {
    pub freq: f32,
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
        let voice = |s: &daw_core::settings::ClickSound| ClickVoice { freq: s.pitch_hz, sample: s.sample.as_deref().and_then(clips) };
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

pub fn compile(project: &Project, sample_rate: f64, generation: u64, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, plugins: &mut Plugins) -> Graph {
    let count = project.tracks.len().min(MAX_TRACKS);
    let mut rank = vec![usize::MAX; project.tracks.len()];
    for (k, i) in project.process_order().into_iter().enumerate() {
        rank[i] = k;
    }
    let mut nodes: Vec<(usize, Node)> = project.tracks[..count]
        .iter()
        .enumerate()
        .map(|(slot, t)| {
            let g = mix::db_to_gain(t.volume_db);
            let [l, r] = mix::pan_gains(t.pan);
            let hw: Vec<usize> = t.output.pairs.iter().map(|&k| k as usize).filter(|&k| k < OUT_PAIRS).collect();
            let parent = t.parent.and_then(|p| project.index_of(p)).filter(|&p| p < count && t.output.master);
            let to_master = t.output.master && parent.is_none();
            let frames = |secs: f64| (secs * sample_rate).round() as i64;
            let items = t
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| !i.muted && i.length > 0.0)
                .filter_map(|(k, i)| {
                    let clip = clips(&i.audio_key()?).filter(|c| c.rate as f64 == sample_rate)?;
                    let (fi, fo) = t.fades(k);
                    Some(Region { start: frames(i.position), end: frames(i.end()), offset: frames(i.offset).max(0), gain: mix::db_to_gain(i.gain_db), shapes: [i.fade_in_shape, i.fade_out_shape], fade_in: (fi * sample_rate) as f32, fade_out: (fo * sample_rate) as f32, declick: t.frozen.is_none(), channels: i.channels, clip, volume: i.volume_envelope().map(|c| Box::new(daw_core::Curve { points: c.points.iter().map(|p| daw_core::Point { at: (p.at - i.position) * sample_rate, ..*p }).collect() })) })
                })
                .collect();
            let mut midi = Vec::new();
            let has_plugins = t.fx.iter().any(|s| s.plugin.is_some());
            let instruments = t.fx.iter().any(|s| !s.bypass && s.instrument.is_some());
            let plays = t.fx.iter().any(|s| !s.bypass && s.plays_notes());
            if plays || t.midi_out.is_some() || has_plugins {
                let tempo = &project.tempo;
                for i in t.items.iter().filter(|i| !i.muted && i.length > 0.0) {
                    let Some(notes) = i.notes() else { continue };
                    if !i.expression().is_empty() {
                        mpe(i, tempo, &frames, &mut midi);
                    }
                    for n in notes.iter().filter(|_| i.expression().is_empty()) {
                        let start = i.note_secs(tempo, n.start).max(i.position);
                        let end = i.note_secs(tempo, n.start + n.length).min(i.end());
                        if end <= start {
                            continue;
                        }
                        midi.push(MidiEvent::note(frames(start), n.pitch, n.velocity.max(1)));
                        midi.push(MidiEvent::note(frames(end), n.pitch, 0));
                    }
                    for c in i.cc() {
                        let at = i.note_secs(tempo, c.beat);
                        if at >= i.position - 1e-9 && at < i.end() {
                            midi.push(MidiEvent { frame: frames(at.max(i.position)), message: c.message() });
                        }
                    }
                }
                midi.sort_by_key(MidiEvent::order);
            }
            let live = t.armed && (plays || t.midi_out.is_some());
            let input = (t.armed && t.monitor && !plays).then(|| {
                let c = t.input.channel as usize;
                (c, t.input.stereo.then_some(c + 1))
            });
            let fx = chain(&t.fx, sample_rate, project.tempo.bpm, clips, plugins);
            let auto = autos(t, &fx);
            let keys = t
                .fx
                .iter()
                .enumerate()
                .filter(|(_, s)| s.plugin.is_some() || s.builtin.as_ref().is_some_and(|b| b.keyable()))
                .filter_map(|(k, s)| {
                    let from = project.index_of(s.sidechain?).filter(|&j| j < count && j != slot && rank[j] < rank[slot])?;
                    Some(Key { stage: k, from })
                })
                .collect();
            let outs = project
                .tracks
                .iter()
                .enumerate()
                .filter_map(|(j, d)| {
                    let o = d.plugin_out.filter(|o| o.track == t.id && o.pair > 0)?;
                    let stage = t.fx.iter().position(|s| s.id == o.fx && s.plugin.is_some())?;
                    (j < count && j != slot && rank[j] > rank[slot]).then_some(PluginOut { stage, pair: o.pair as usize - 1, to: j })
                })
                .collect();
            let sends = t
                .sends
                .iter()
                .filter(|s| !s.mute)
                .filter_map(|s| {
                    let to = project.index_of(s.to).filter(|&j| j < count && rank[j] > rank[slot])?;
                    let g = mix::db_to_gain(s.level_db);
                    let [l, r] = mix::pan_gains(s.pan);
                    Some(Send { slot: to, gain: [g * l, g * r], pre: s.pre_fader, delay: None })
                })
                .collect();
            (rank[slot], Node { track: t.id, slot, gain: [g * l, g * r], parent, to_master, audible: mix::audible(project, t.id), items, input, mono: t.mono, midi, live, out: None, fx, volume_db: t.volume_db, pan: t.pan, auto, sends, events: Vec::with_capacity(if has_plugins || instruments || t.fx.iter().any(|s| s.modulation.hears_notes()) { EVENTS } else { 0 }), source_delay: None, out_delay: None, latency: 0, keys, hw, outs })
        })
        .collect();
    nodes.sort_by_key(|n| n.0);
    let (nodes, levels) = leveled(nodes.into_iter().map(|(_, n)| n).collect(), count);
    let g = mix::db_to_gain(project.master.volume_db);
    let [l, r] = mix::pan_gains(project.master.pan);
    let repeat = project.repeat_range();
    let ((a, b), whole) = repeat.unwrap_or(((0.0, 0.0), false));
    let monitoring = nodes.iter().any(|n| n.input.is_some());
    Graph {
        monitoring,
        armed: project.tracks.iter().any(|t| t.armed),
        generation,
        nodes,
        levels,
        buffers: vec![[0.0; MAX_BLOCK * 2]; count],
        taps: (0..count).map(|j| project.keyed_by(project.tracks[j].id).next().map(|_| Box::new([0.0; MAX_BLOCK * 2]))).collect(),
        master: [g * l, g * r],
        tempo: project.tempo.clone(),
        sample_rate,
        metronome: project.metronome,
        looping: repeat.is_some(),
        loop_range: ((a * sample_rate).round() as i64, (b * sample_rate).round() as i64),
        loop_whole: whole,
        master_fx: chain(&project.master.fx, sample_rate, project.tempo.bpm, clips, plugins),
        master_outs: std::array::from_fn(|k| project.master.outputs.contains(&(k as u16))),
        click: ClickSpec::new(&daw_core::settings::Metronome::default(), sample_rate, clips),
        latency: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let stages = chain(std::slice::from_ref(&slot), 48_000.0, 120.0, &|p: &Path| (p == Path::new("room.wav")).then(|| clip.clone()), &mut |_| None);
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
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_| None);
        let order: Vec<usize> = g.nodes.iter().map(|n| n.slot).collect();
        assert_eq!(order, vec![2, 1, 0]);
        assert_eq!(g.nodes[0].parent, Some(1));
        assert_eq!(g.nodes[2].parent, None);
    }

    #[test]
    fn automation_moves_gain_and_built_in_parameters() {
        use daw_core::{Lane, Point, Shape, Target};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.fx = vec![daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap())];
        daw_core::FxSlot::number(&mut t.fx);
        let fx = t.fx[0].id;
        let lane = |target, points| Lane { target, curve: daw_core::Curve::new(points), off: false, items: Vec::new() };
        t.automation = vec![
            lane(Target::Volume, vec![Point::new(0.0, 0.0), Point::new(1.0, -6.0)]),
            lane(Target::Mute, vec![Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(2.0, 1.0)]),
            lane(Target::Param { fx, param: 0 }, vec![Point::new(0.0, -40.0)]),
        ];
        p.tracks.push(t);
        let mut g = compile(&p, 48_000.0, 1, &|_| None, &mut |_| None);
        let n = &mut g.nodes[0];
        let centre = mix::pan_gains(0.0)[0];
        assert!((n.gain_at(0.0)[0] - centre).abs() < 1e-5);
        assert!((n.gain_at(1.0)[0] - mix::db_to_gain(-6.0) * centre).abs() < 1e-5);
        assert_eq!(n.gain_at(2.5), [0.0; 2], "muted from 2s");
        n.automate_fx(0.0);
        let Stage::Builtin(c) = &n.fx[0].1 else { panic!() };
        assert_eq!(c.settings().get(0), Some(-40.0));
    }

    #[test]
    fn notes_with_expression_play_as_mpe_each_on_a_channel_of_its_own() {
        use daw_core::{Expr, ExprPoint, Item, Note};
        let mut p = Project::default();
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesiser(Default::default())));
        let n = |start, pitch| Note { start, length: 1.0, pitch, velocity: 100, id: 0 };
        let mut item = Item::midi(0.0, 4.0, vec![n(0.0, 60), n(0.0, 64), n(2.0, 67)]);
        let (notes, expr) = item.expression_mut().unwrap();
        daw_core::expression::set_curve(notes, expr, 1, Expr::Pitch, vec![ExprPoint { at: 0.0, value: 0.0 }, ExprPoint { at: 1.0, value: 12.0 }]).unwrap();
        t.items.push(item);
        p.tracks.push(t);
        let g = compile(&p, 48_000.0, 1, &|_| None, &mut |_| None);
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
}
