//! Modulation for a built-in effect: sources (stepped LFOs, envelope generators, envelope
//! followers, MIDI and XY pads) and slots that send a source to a parameter, to another slot's
//! amount or to a source's own parameter.

use crate::fx::{Param, Unit};
use serde::{Deserialize, Serialize};

pub const SOURCES: usize = 16;
pub const SLOTS: usize = 50;
pub const STEPS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Modulation {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Source {
    pub name: String,
    pub kind: SourceKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Lfo(Lfo),
    Envelope(Envelope),
    Follower(Follower),
    Midi(MidiSource),
    Xy(Xy),
}

/// How a step moves on to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepCurve {
    Linear,
    Sqr,
    Sqrt,
    #[default]
    Sine,
}

impl StepCurve {
    pub const ALL: [StepCurve; 4] = [StepCurve::Linear, StepCurve::Sqr, StepCurve::Sqrt, StepCurve::Sine];

    pub fn name(self) -> &'static str {
        match self {
            StepCurve::Linear => "Linear",
            StepCurve::Sqr => "Square",
            StepCurve::Sqrt => "Square root",
            StepCurve::Sine => "Sine",
        }
    }

    pub fn shape(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            StepCurve::Linear => t,
            StepCurve::Sqr => t * t,
            StepCurve::Sqrt => t.sqrt(),
            StepCurve::Sine => 0.5 - 0.5 * (std::f32::consts::PI * t).cos(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Step {
    /// −1 to 1.
    pub value: f32,
    pub curve: StepCurve,
    /// How much of the step glides into the next, 0 to 1.
    pub glide: f32,
    /// Take a new random value each time the step comes round.
    pub random: bool,
}

/// Whether notes restart a source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Retrigger {
    #[default]
    Free,
    /// Every note restarts it.
    Notes,
    /// Only a note played with none held restarts it.
    Legato,
}

impl Retrigger {
    pub const ALL: [Retrigger; 3] = [Retrigger::Free, Retrigger::Notes, Retrigger::Legato];

    pub fn name(self) -> &'static str {
        match self {
            Retrigger::Free => "Free running",
            Retrigger::Notes => "Retrigger",
            Retrigger::Legato => "Legato",
        }
    }
}

/// Cycle lengths a synced LFO can take, in bars.
pub const SYNCS: [(f32, &str); 11] = [(16.0, "16 bars"), (8.0, "8 bars"), (4.0, "4 bars"), (2.0, "2 bars"), (1.0, "1 bar"), (0.5, "1/2"), (0.25, "1/4"), (0.125, "1/8"), (0.0625, "1/16"), (0.03125, "1/32"), (0.015625, "1/64")];

/// An LFO of up to 16 steps, each gliding into the next along its curve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Lfo {
    pub steps: Vec<Step>,
    /// Cycles a second while free.
    pub rate_hz: f32,
    /// The cycle in bars while synced to the tempo.
    pub sync: Option<f32>,
    /// Scales a synced cycle, 0.5 to 2, for dotted and triplet lengths.
    pub offset: f32,
    /// Shares the cycle between its halves, −1 to 1.
    pub balance: f32,
    /// Added to every step's glide, −1 to 1.
    pub glide: f32,
    /// Where the cycle starts, 0 to 1.
    pub phase: f32,
    pub retrigger: Retrigger,
    /// Steps snap to semitones over two octaves.
    pub snap: bool,
}

impl Default for Lfo {
    fn default() -> Self {
        let step = |value| Step { value, curve: StepCurve::Sine, glide: 1.0, random: false };
        Lfo { steps: vec![step(1.0), step(-1.0)], rate_hz: 1.0, sync: None, offset: 1.0, balance: 0.0, glide: 0.0, phase: 0.0, retrigger: Retrigger::Free, snap: false }
    }
}

/// What starts an envelope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// The effect's input crossing the threshold.
    #[default]
    Input,
    /// The sidechain key crossing the threshold.
    Key,
    Notes,
}

impl Trigger {
    pub const ALL: [Trigger; 3] = [Trigger::Input, Trigger::Key, Trigger::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Trigger::Input => "Input",
            Trigger::Key => "Key",
            Trigger::Notes => "Notes",
        }
    }
}

/// An envelope with delay, attack, decay, sustain, hold and release. Curves run from −1
/// (fast then slow) through 0 (straight) to 1 (slow then fast).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Envelope {
    pub trigger: Trigger,
    pub threshold_db: f32,
    pub delay_ms: f32,
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    /// How long it holds the sustain after its trigger lets go.
    pub hold_ms: f32,
    pub release_ms: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
    /// Sustain sits at zero, so it rises from below and falls back below.
    pub neutral: bool,
    /// Hear only one band of an effect with bands, by its index, when triggered by audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<u8>,
    /// Play what it hears in place of the effect's output, to set it up by ear.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
}

impl Envelope {
    /// Whether it plays what it hears: only when that's other than the effect's whole input.
    pub fn auditioned(&self) -> bool {
        self.audition && (self.trigger == Trigger::Key || (self.trigger == Trigger::Input && self.band.is_some()))
    }
}

impl Default for Envelope {
    fn default() -> Self {
        Envelope { trigger: Trigger::Input, threshold_db: -24.0, delay_ms: 0.0, attack_ms: 10.0, decay_ms: 200.0, sustain: 0.5, hold_ms: 0.0, release_ms: 300.0, attack_curve: 0.0, decay_curve: -0.5, release_curve: -0.5, neutral: false, band: None, audition: false }
    }
}

/// Where a follower or an audio triggered envelope listens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Listen {
    #[default]
    Input,
    Key,
}

impl Listen {
    pub const ALL: [Listen; 2] = [Listen::Input, Listen::Key];

    pub fn name(self) -> &'static str {
        match self {
            Listen::Input => "Input",
            Listen::Key => "Key",
        }
    }
}

/// Follows the level, or only its transients, from 0 at −60 dB to 1 at 0 dB.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Follower {
    pub listen: Listen,
    pub transient: bool,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain_db: f32,
    /// Hear only one band of an effect with bands, by its index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<u8>,
    /// Play what it hears in place of the effect's output, to set it up by ear.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
}

impl Follower {
    /// Whether it plays what it hears: only when that's other than the effect's whole input.
    pub fn auditioned(&self) -> bool {
        self.audition && (self.listen == Listen::Key || self.band.is_some())
    }
}

impl Default for Follower {
    fn default() -> Self {
        Follower { listen: Listen::Input, transient: false, attack_ms: 5.0, release_ms: 150.0, gain_db: 0.0, band: None, audition: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MidiInput {
    #[default]
    Velocity,
    Note,
    PitchBend,
    ModWheel,
    Aftertouch,
    Controller,
}

impl MidiInput {
    pub const ALL: [MidiInput; 6] = [MidiInput::Velocity, MidiInput::Note, MidiInput::PitchBend, MidiInput::ModWheel, MidiInput::Aftertouch, MidiInput::Controller];

    pub fn name(self) -> &'static str {
        match self {
            MidiInput::Velocity => "Velocity",
            MidiInput::Note => "Note",
            MidiInput::PitchBend => "Pitch bend",
            MidiInput::ModWheel => "Mod wheel",
            MidiInput::Aftertouch => "Aftertouch",
            MidiInput::Controller => "Controller",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
    Square,
    SquareRoot,
    Sine,
}

impl Response {
    pub const ALL: [Response; 6] = [Response::Linear, Response::Exponential, Response::Logarithmic, Response::Square, Response::SquareRoot, Response::Sine];

    pub fn name(self) -> &'static str {
        match self {
            Response::Linear => "Linear",
            Response::Exponential => "Exponential",
            Response::Logarithmic => "Logarithmic",
            Response::Square => "Square",
            Response::SquareRoot => "Square root",
            Response::Sine => "Sine",
        }
    }

    /// `x` from 0 to 1 through the curve.
    pub fn apply(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Response::Linear => x,
            Response::Exponential => ((4.0 * x).exp() - 1.0) / (4.0f32.exp() - 1.0),
            Response::Logarithmic => (1.0 + x * (4.0f32.exp() - 1.0)).ln() / 4.0,
            Response::Square => x * x,
            Response::SquareRoot => x.sqrt(),
            Response::Sine => 0.5 - 0.5 * (std::f32::consts::PI * x).cos(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MidiSource {
    pub input: MidiInput,
    /// The controller number, for `Controller`.
    pub controller: u8,
    pub response: Response,
}

impl Default for MidiSource {
    fn default() -> Self {
        MidiSource { input: MidiInput::Velocity, controller: 1, response: Response::Linear }
    }
}

/// A pad with two outputs, or a slider with one, set by hand or by automation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Xy {
    pub x: f32,
    pub y: f32,
    pub slider: bool,
    /// −1 to 1, or 0 to 1.
    pub bipolar: bool,
}

impl Default for Xy {
    fn default() -> Self {
        Xy { x: 0.0, y: 0.0, slider: false, bipolar: true }
    }
}

/// What a slot moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModTarget {
    /// One of the effect's parameters, by its index in `Builtin::params`.
    Param(u16),
    /// Another slot's amount.
    Amount(u16),
    /// One of a source's own parameters, by its index in [`SourceKind::params`].
    Source { source: u8, param: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Slot {
    pub source: u8,
    /// Which of the source's outputs: an XY pad's second is its Y.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub output: u8,
    pub target: ModTarget,
    /// −1 to 1 of the target's whole range.
    pub amount: f32,
    pub on: bool,
    /// Move the target the other way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
}

const fn p(name: &'static str, min: f32, max: f32, default: f32, unit: Unit, log: bool) -> Param {
    Param { name, min, max, default, unit, log }
}

const LFO_PARAMS: [Param; 5] = [p("Rate", 0.02, 500.0, 1.0, Unit::Hz, true), p("Offset", 0.5, 2.0, 1.0, Unit::Plain, true), p("Balance", -1.0, 1.0, 0.0, Unit::Plain, false), p("Glide", -1.0, 1.0, 0.0, Unit::Plain, false), p("Phase", 0.0, 1.0, 0.0, Unit::Percent, false)];
const ENV_PARAMS: [Param; 7] = [
    p("Threshold", -60.0, 0.0, -24.0, Unit::Db, false),
    p("Delay", 0.0, 2000.0, 0.0, Unit::Ms, false),
    p("Attack", 0.1, 5000.0, 10.0, Unit::Ms, true),
    p("Decay", 1.0, 10_000.0, 200.0, Unit::Ms, true),
    p("Sustain", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Hold", 0.0, 2000.0, 0.0, Unit::Ms, false),
    p("Release", 1.0, 10_000.0, 300.0, Unit::Ms, true),
];
const FOLLOWER_PARAMS: [Param; 3] = [p("Attack", 0.1, 500.0, 5.0, Unit::Ms, true), p("Release", 1.0, 5000.0, 150.0, Unit::Ms, true), p("Gain", -24.0, 24.0, 0.0, Unit::Db, false)];
const XY_PARAMS: [Param; 2] = [p("X", -1.0, 1.0, 0.0, Unit::Plain, false), p("Y", -1.0, 1.0, 0.0, Unit::Plain, false)];
const CURVE_PARAM: Param = p("Curve", -1.0, 1.0, 0.0, Unit::Plain, false);

/// A slot's amount, as a parameter.
pub const AMOUNT: Param = p("Amount", -1.0, 1.0, 0.5, Unit::Percent, false);

impl SourceKind {
    pub fn new(kind: &str) -> Option<SourceKind> {
        Some(match kind {
            "LFO" => SourceKind::Lfo(Lfo::default()),
            "Envelope" => SourceKind::Envelope(Envelope::default()),
            "Follower" => SourceKind::Follower(Follower::default()),
            "MIDI" => SourceKind::Midi(MidiSource::default()),
            "XY" => SourceKind::Xy(Xy::default()),
            "Slider" => SourceKind::Xy(Xy { slider: true, bipolar: false, ..Xy::default() }),
            _ => return None,
        })
    }

    pub const KINDS: [&'static str; 6] = ["LFO", "Envelope", "Follower", "MIDI", "XY", "Slider"];

    /// The name a new source of this kind takes, before its number.
    pub fn label(&self) -> &'static str {
        match self {
            SourceKind::Lfo(_) => "LFO",
            SourceKind::Envelope(_) => "Envelope",
            SourceKind::Follower(_) => "Follower",
            SourceKind::Midi(_) => "MIDI",
            SourceKind::Xy(x) if x.slider => "Slider",
            SourceKind::Xy(_) => "XY",
        }
    }

    pub fn outputs(&self) -> usize {
        match self {
            SourceKind::Xy(x) if !x.slider => 2,
            _ => 1,
        }
    }

    /// Whether its outputs run from −1 to 1 rather than 0 to 1.
    pub fn bipolar(&self) -> bool {
        match self {
            SourceKind::Lfo(_) => true,
            SourceKind::Envelope(e) => e.neutral,
            SourceKind::Midi(m) => m.input == MidiInput::PitchBend,
            SourceKind::Xy(x) => x.bipolar,
            SourceKind::Follower(_) => false,
        }
    }

    /// The source's own parameters that slots can move.
    pub fn params(&self) -> &'static [Param] {
        match self {
            SourceKind::Lfo(_) => &LFO_PARAMS,
            SourceKind::Envelope(_) => &ENV_PARAMS,
            SourceKind::Follower(_) => &FOLLOWER_PARAMS,
            SourceKind::Midi(_) => &[],
            SourceKind::Xy(x) if x.slider => &XY_PARAMS[1..],
            SourceKind::Xy(_) => &XY_PARAMS,
        }
    }

    fields! { $
        fn (this, i) {
            match (this, i) {
                (SourceKind::Lfo(l), _) => [r!(l.rate_hz), r!(l.offset), r!(l.balance), r!(l.glide), r!(l.phase)].into_iter().nth(i),
                (SourceKind::Envelope(e), _) => [r!(e.threshold_db), r!(e.delay_ms), r!(e.attack_ms), r!(e.decay_ms), r!(e.sustain), r!(e.hold_ms), r!(e.release_ms)].into_iter().nth(i),
                (SourceKind::Follower(f), _) => [r!(f.attack_ms), r!(f.release_ms), r!(f.gain_db)].into_iter().nth(i),
                (SourceKind::Xy(x), _) => {
                    if x.slider && i == 0 {
                        Some(r!(x.y))
                    } else {
                        [r!(x.x), r!(x.y)].into_iter().nth(i)
                    }
                }
                (SourceKind::Midi(_), _) => None,
            }
        }
    }

    pub fn get(&self, i: usize) -> Option<f32> {
        self.field_ref(i).copied()
    }

    pub fn set(&mut self, i: usize, v: f32) {
        let Some(p) = self.params().get(i).copied() else { return };
        if let Some(f) = self.field(i) {
            *f = v.clamp(p.min, p.max);
        }
    }
}

/// The most bands an effect splits the sound into for sources to hear one of.
pub const BANDS: usize = crate::fx::SAT_BANDS;
const _: () = assert!(crate::fx::MB_BANDS <= BANDS);

/// The bands of an effect a source can listen to one of, low to high: each one's index and the
/// edges of its part of the sound. None for an effect that doesn't split the sound.
pub fn bands(b: &crate::fx::Builtin) -> ([(usize, f32, f32); BANDS], usize) {
    use crate::fx::Builtin;
    let mut out = [(0, 0.0, f32::INFINITY); BANDS];
    match b {
        Builtin::Saturation(s) => s.spans(),
        Builtin::Multiband(m) => {
            let mut on = [(0, 0.0, 0.0); BANDS];
            let mut n = 0;
            for (i, b) in m.bands.iter().enumerate().filter(|(_, b)| b.used && b.on) {
                on[n] = (i, b.low.min(b.high), b.high.max(b.low));
                n += 1;
            }
            on[..n].sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
            let mut k = 0;
            for &(i, lo, hi) in &on[..n] {
                let lo = if k > 0 { lo.max(out[k - 1].2) } else { lo };
                if hi > lo * 1.01 {
                    out[k] = (i, lo, hi);
                    k += 1;
                }
            }
            (out, k)
        }
        _ => (out, 0),
    }
}

/// An envelope curve, as a parameter.
pub fn curve_param() -> Param {
    CURVE_PARAM
}

impl Modulation {
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// Add a source of `kind`, named for its kind and number.
    pub fn add(&mut self, kind: SourceKind) -> Option<usize> {
        if self.sources.len() >= SOURCES {
            return None;
        }
        let label = kind.label();
        let n = (1..).find(|n| !self.sources.iter().any(|s| s.name == format!("{label} {n}"))).unwrap_or(1);
        self.sources.push(Source { name: format!("{label} {n}"), kind });
        Some(self.sources.len() - 1)
    }

    /// Remove a source and every slot from it or moving it, renumbering the rest.
    pub fn remove(&mut self, source: usize) {
        if source >= self.sources.len() {
            return;
        }
        self.sources.remove(source);
        let s = source as u8;
        let mut k = 0;
        while k < self.slots.len() {
            let slot = self.slots[k];
            let gone = slot.source == s || matches!(slot.target, ModTarget::Source { source, .. } if source == s);
            if gone {
                self.drop_slot(k);
            } else {
                k += 1;
            }
        }
        for slot in &mut self.slots {
            if slot.source > s {
                slot.source -= 1;
            }
            if let ModTarget::Source { source, .. } = &mut slot.target
                && *source > s
            {
                *source -= 1;
            }
        }
    }

    /// Remove a slot, and the slots moving its amount.
    pub fn drop_slot(&mut self, slot: usize) {
        if slot >= self.slots.len() {
            return;
        }
        self.slots.remove(slot);
        let n = slot as u16;
        self.slots.retain(|s| s.target != ModTarget::Amount(n));
        for s in &mut self.slots {
            if let ModTarget::Amount(k) = &mut s.target
                && *k > n
            {
                *k -= 1;
            }
        }
    }

    /// Send a source's output to a target, or return the slot that already does.
    pub fn connect(&mut self, source: usize, output: usize, target: ModTarget) -> Option<usize> {
        let (source, output) = (source as u8, output as u8);
        if let Some(k) = self.slots.iter().position(|s| s.source == source && s.output == output && s.target == target) {
            return Some(k);
        }
        if self.slots.len() >= SLOTS || source as usize >= self.sources.len() || matches!(target, ModTarget::Source { source: t, .. } if t == source) {
            return None;
        }
        self.slots.push(Slot { source, output, target, amount: AMOUNT.default, on: true, invert: false });
        Some(self.slots.len() - 1)
    }

    /// Turn every slot a source feeds the other way.
    pub fn invert_source(&mut self, source: usize) {
        self.slots.iter_mut().filter(|s| s.source as usize == source).for_each(|s| s.invert = !s.invert);
    }

    /// Turn every slot a source feeds on, or off when they all are on.
    pub fn bypass_source(&mut self, source: usize) {
        let on = self.slots.iter().filter(|s| s.source as usize == source).all(|s| s.on);
        self.slots.iter_mut().filter(|s| s.source as usize == source).for_each(|s| s.on = !on);
    }

    /// Remove every slot a source feeds, keeping the source.
    pub fn disconnect_source(&mut self, source: usize) {
        while let Some(k) = self.slots.iter().position(|s| s.source as usize == source) {
            self.drop_slot(k);
        }
    }

    /// The slots that move `target`, by index.
    pub fn slots_for(&self, target: ModTarget) -> impl Iterator<Item = (usize, &Slot)> {
        self.slots.iter().enumerate().filter(move |(_, s)| s.target == target)
    }

    /// Whether any source listens to notes, so the engine sends them.
    pub fn hears_notes(&self) -> bool {
        self.sources.iter().any(|s| match &s.kind {
            SourceKind::Lfo(l) => l.retrigger != Retrigger::Free,
            SourceKind::Envelope(e) => e.trigger == Trigger::Notes,
            SourceKind::Midi(_) => true,
            _ => false,
        })
    }

    /// Whether any source listens to the sidechain key.
    pub fn hears_key(&self) -> bool {
        self.sources.iter().any(|s| match &s.kind {
            SourceKind::Envelope(e) => e.trigger == Trigger::Key,
            SourceKind::Follower(f) => f.listen == Listen::Key,
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_source_takes_its_slots_and_renumbers_the_rest() {
        let mut m = Modulation::default();
        let a = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        let b = m.add(SourceKind::new("Envelope").unwrap()).unwrap();
        let c = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        assert_eq!(m.sources[c].name, "LFO 2");
        let first = m.connect(a, 0, ModTarget::Param(3)).unwrap();
        m.connect(b, 0, ModTarget::Amount(first as u16)).unwrap();
        m.connect(c, 0, ModTarget::Source { source: b as u8, param: 2 }).unwrap();
        m.connect(c, 0, ModTarget::Param(5)).unwrap();
        assert_eq!(m.connect(a, 0, ModTarget::Param(3)), Some(first), "the same pair reuses its slot");
        assert_eq!(m.connect(a, 0, ModTarget::Source { source: a as u8, param: 0 }), None, "a source can't move itself");
        m.remove(b);
        assert_eq!(m.sources.len(), 2);
        assert_eq!(m.slots.len(), 2);
        assert_eq!(m.slots[1].source, 1);
        m.drop_slot(0);
        assert_eq!(m.slots, vec![Slot { source: 1, output: 0, target: ModTarget::Param(5), amount: AMOUNT.default, on: true, invert: false }]);
    }

    #[test]
    fn modulation_round_trips_through_yaml() {
        let mut m = Modulation::default();
        m.add(SourceKind::new("LFO").unwrap());
        m.add(SourceKind::new("XY").unwrap());
        m.connect(1, 1, ModTarget::Param(0));
        let text = crate::yaml::to_string(&m).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<Modulation>(&text).unwrap(), m);
    }

    #[test]
    fn sources_hear_the_bands_of_any_effect_that_splits_the_sound() {
        let mut mb = crate::fx::Multiband::default();
        for (low, high) in [(800.0, 3000.0), (100.0, 1000.0)] {
            let i = mb.add(1000.0).unwrap();
            (mb.bands[i].low, mb.bands[i].high) = (low, high);
        }
        let (spans, n) = bands(&crate::fx::Builtin::Multiband(mb));
        assert_eq!(n, 2);
        assert_eq!((spans[0].1, spans[0].2, spans[1].1, spans[1].2), (100.0, 1000.0, 1000.0, 3000.0), "low to high with the overlap trimmed");
        assert_eq!(bands(&crate::fx::Builtin::new("Delay").unwrap()).1, 0);
        let f = Follower { audition: true, ..Follower::default() };
        assert!(!f.auditioned(), "the whole input is nothing to audition");
        assert!(Follower { listen: Listen::Key, ..f }.auditioned() && Follower { band: Some(1), ..f }.auditioned());
    }

    #[test]
    fn a_sources_slots_change_and_go_together() {
        let mut m = Modulation::default();
        let a = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        let b = m.add(SourceKind::new("LFO").unwrap()).unwrap();
        m.connect(a, 0, ModTarget::Param(0));
        let kept = m.connect(b, 0, ModTarget::Param(1)).unwrap();
        m.connect(a, 0, ModTarget::Param(2));
        m.connect(b, 0, ModTarget::Amount(2));
        m.bypass_source(a);
        assert_eq!(m.slots.iter().filter(|s| !s.on).count(), 2);
        m.disconnect_source(a);
        assert_eq!(m.slots.len(), 1, "the slot moving a dropped slot's amount goes too");
        assert_eq!(m.slots[0].target, ModTarget::Param(1));
        assert_eq!(kept, 1);
    }
}
