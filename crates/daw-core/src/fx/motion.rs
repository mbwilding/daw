//! Effects that move or place the sound: chorus, flanger, phaser, frequency shifter and
//! dimension, with a filter and a utility.

use super::{Param, Unit, p};
use crate::synthesiser::FilterKind;
use serde::{Deserialize, Serialize};

/// An LFO's speed in Hz: free, or one cycle every `beats` at `bpm`.
pub fn lfo_hz(sync: bool, hz: f32, beats: f32, bpm: f32) -> f32 {
    if sync { bpm.max(1.0) / 60.0 / beats.max(1e-3) } else { hz }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Chorus {
    pub rate_hz: f32,
    /// How far the delay swings, in ms.
    pub depth_ms: f32,
    /// The first pair of voices' delay.
    pub delay_ms: f32,
    pub voices: f32,
    /// How far the right side's swing runs from the left's, 0 to 1.
    pub spread: f32,
    pub feedback: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    pub mix: f32,
    /// The second pair of voices' delay.
    pub delay2_ms: f32,
    /// The rate follows the tempo, one cycle every `rate_beats`.
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
}

impl Default for Chorus {
    fn default() -> Self {
        Chorus { rate_hz: 0.6, depth_ms: 3.0, delay_ms: 12.0, voices: 4.0, spread: 0.5, feedback: 0.0, low_cut: 80.0, high_cut: 16_000.0, mix: 0.5, delay2_ms: 17.0, sync: false, rate_beats: 4.0, level_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Flanger {
    pub rate_hz: f32,
    pub depth: f32,
    pub delay_ms: f32,
    pub feedback: f32,
    pub spread: f32,
    pub mix: f32,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
}

impl Default for Flanger {
    fn default() -> Self {
        Flanger { rate_hz: 0.25, depth: 0.7, delay_ms: 2.0, feedback: 0.5, spread: 0.25, mix: 0.5, sync: false, rate_beats: 8.0, level_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Phaser {
    pub rate_hz: f32,
    /// How far the notches sweep, in octaves each way.
    pub depth: f32,
    pub freq: f32,
    pub feedback: f32,
    pub stages: f32,
    pub spread: f32,
    pub mix: f32,
    /// How far apart the stages sit, in octaves from the lowest to the highest.
    pub depth2: f32,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
}

impl Default for Phaser {
    fn default() -> Self {
        Phaser { rate_hz: 0.4, depth: 1.5, freq: 800.0, feedback: 0.4, stages: 6.0, spread: 0.25, mix: 0.5, depth2: 0.0, sync: false, rate_beats: 4.0, level_db: 0.0 }
    }
}

/// A Bode style frequency shifter with a delay in its loop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Shifter {
    /// How much of the range it shifts, −1 to 1.
    pub shift: f32,
    /// The most it shifts, in Hz.
    pub range_hz: f32,
    /// −1 both sides down, 1 both up, and at the centre the left goes up and the right down.
    pub direction: f32,
    /// 0 plays the up and down shifts on both sides alike, 1 keeps them apart.
    pub width: f32,
    /// How much of the delayed sound goes back into the shifter, for echoes that climb or fall.
    pub feedback: f32,
    /// What the delay hears: −1 the down shift, 1 the up shift.
    pub balance: f32,
    /// Chorus and wow and flutter on the delay.
    pub blur: f32,
    /// The delay time follows the tempo, in beats, rather than a frequency in Hz.
    pub sync: bool,
    pub delay_hz: f32,
    pub delay_beats: f32,
    /// Shift both sides' sum.
    pub mono: bool,
    /// Start the shift's turn again on each note.
    pub retrig: bool,
    pub mix: f32,
    pub level_db: f32,
}

impl Default for Shifter {
    fn default() -> Self {
        Shifter { shift: 0.1, range_hz: 200.0, direction: 1.0, width: 1.0, feedback: 0.0, balance: 0.0, blur: 0.0, sync: false, delay_hz: 4.0, delay_beats: 0.5, mono: false, retrig: false, mix: 1.0, level_db: 0.0 }
    }
}

impl Shifter {
    pub fn shift_hz(&self) -> f32 {
        self.shift * self.range_hz
    }

    /// How much of each side is the up shift, the rest being the down shift.
    pub fn ups(&self) -> [f32; 2] {
        let d = self.direction.clamp(-1.0, 1.0);
        let ups = [(1.0 + d).min(1.0), d.max(0.0)];
        let mid = 0.5 * (ups[0] + ups[1]);
        ups.map(|u| mid + (u - mid) * self.width.clamp(0.0, 1.0))
    }

    /// The delay's time in seconds at `bpm`.
    pub fn delay_secs(&self, bpm: f32) -> f32 {
        if self.sync { self.delay_beats * 60.0 / bpm.max(1.0) } else { 1.0 / self.delay_hz.max(0.5) }
    }
}

/// Unison voices that drift sharp and flat, then a pseudo stereo dimension.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Dimension {
    /// How big the dimension's space between the copies is.
    pub size: f32,
    /// How fast the unison voices drift.
    pub rate_hz: f32,
    /// How far the unison voices drift in pitch.
    pub detune: f32,
    pub width: f32,
    /// The dimension's wet and dry.
    pub mix: f32,
    /// How many unison voices: 0 for the dimension alone.
    pub unison: f32,
    /// The unison voices' wet and dry.
    pub hyper_mix: f32,
    /// Start the voices again from no drift on each note.
    pub retrig: bool,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension { size: 0.5, rate_hz: 0.3, detune: 0.3, width: 1.0, mix: 0.4, unison: 0.0, hyper_mix: 0.5, retrig: false, sync: false, rate_beats: 4.0, level_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct FilterFx {
    pub kind: FilterKind,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub mix: f32,
    /// The type's own extra control.
    pub var: f32,
    /// Moves the left cutoff one way and the right the other.
    pub pan: f32,
    pub level_db: f32,
    /// How far the cutoff follows the notes reaching it, 0 to 1.
    pub key_track: f32,
    /// Drive the input only, keeping the resonance clean.
    pub clean: bool,
}

impl Default for FilterFx {
    fn default() -> Self {
        FilterFx { kind: FilterKind::LowPass24, cutoff: 2000.0, resonance: 0.2, drive: 0.0, mix: 1.0, var: 0.5, pan: 0.0, level_db: 0.0, key_track: 0.0, clean: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Utility {
    pub gain_db: f32,
    pub pan: f32,
    pub width: f32,
    /// Below this the sides are taken out, so the lows sit in the middle. 10 Hz is off.
    pub mono_below: f32,
    pub invert_left: bool,
    pub invert_right: bool,
    pub swap: bool,
    pub mono: bool,
    /// A low pass, off at the top of its range.
    pub low_pass: f32,
    /// A high pass, off at the bottom of its range.
    pub high_pass: f32,
    pub mix: f32,
}

impl Default for Utility {
    fn default() -> Self {
        Utility { gain_db: 0.0, pan: 0.0, width: 1.0, mono_below: 10.0, invert_left: false, invert_right: false, swap: false, mono: false, low_pass: 20_000.0, high_pass: 10.0, mix: 1.0 }
    }
}

/// An LFO's free rate, up to 20 Hz.
const fn rate(default: f32) -> Param {
    p("Rate", 0.01, 20.0, default, Unit::Hz, true)
}

/// An LFO's synced rate, from eight bars down to a 32nd.
const fn rate_beats(default: f32) -> Param {
    p("Rate beats", 0.125, 32.0, default, Unit::Beats, true)
}

const LEVEL: Param = p("Level", -24.0, 12.0, 0.0, Unit::Db, false);

pub const CHORUS: [Param; 12] = [
    rate(0.6),
    p("Depth", 0.0, 20.0, 3.0, Unit::Ms, false),
    p("Delay", 1.0, 40.0, 12.0, Unit::Ms, false),
    p("Voices", 1.0, 4.0, 4.0, Unit::Plain, false),
    p("Spread", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Feedback", -0.9, 0.9, 0.0, Unit::Percent, false),
    p("Low cut", 10.0, 2000.0, 80.0, Unit::Hz, true),
    p("High cut", 1000.0, 20_000.0, 16_000.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Delay 2", 1.0, 40.0, 17.0, Unit::Ms, false),
    rate_beats(4.0),
    LEVEL,
];
pub const FLANGER: [Param; 8] = [
    rate(0.25),
    p("Depth", 0.0, 1.0, 0.7, Unit::Percent, false),
    p("Delay", 0.1, 10.0, 2.0, Unit::Ms, true),
    p("Feedback", -0.95, 0.95, 0.5, Unit::Percent, false),
    p("Spread", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate_beats(8.0),
    LEVEL,
];
pub const PHASER: [Param; 10] = [
    rate(0.4),
    p("Depth", 0.0, 4.0, 1.5, Unit::Plain, false),
    p("Freq", 40.0, 10_000.0, 800.0, Unit::Hz, true),
    p("Feedback", -0.95, 0.95, 0.4, Unit::Percent, false),
    p("Stages", 2.0, 12.0, 6.0, Unit::Plain, false),
    p("Spread", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Depth 2", 0.0, 4.0, 0.0, Unit::Plain, false),
    rate_beats(4.0),
    LEVEL,
];
pub const SHIFTER: [Param; 11] = [
    p("Shift", -1.0, 1.0, 0.1, Unit::Percent, false),
    p("Range", 1.0, 5000.0, 200.0, Unit::Hz, true),
    p("Direction", -1.0, 1.0, 1.0, Unit::Plain, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Feedback", 0.0, 0.95, 0.0, Unit::Percent, false),
    p("Balance", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Blur", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Delay", 0.5, 1000.0, 4.0, Unit::Hz, true),
    p("Delay beats", 0.0625, 4.0, 0.5, Unit::Beats, true),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    LEVEL,
];
pub const DIMENSION: [Param; 9] = [
    p("Size", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate(0.3),
    p("Detune", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.4, Unit::Percent, false),
    p("Unison", 0.0, 7.0, 0.0, Unit::Plain, false),
    p("Unison mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate_beats(4.0),
    LEVEL,
];
pub const FILTER: [Param; 8] = [
    p("Cutoff", 20.0, 20_000.0, 2000.0, Unit::Hz, true),
    p("Resonance", 0.0, 1.0, 0.2, Unit::Percent, false),
    p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Var", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    LEVEL,
    p("Key track", 0.0, 1.0, 0.0, Unit::Percent, false),
];
pub const UTILITY: [Param; 7] = [
    p("Gain", -48.0, 24.0, 0.0, Unit::Db, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Mono below", 10.0, 500.0, 10.0, Unit::Hz, true),
    p("Low pass", 200.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("High pass", 10.0, 2000.0, 10.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
];

impl Chorus {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth_ms), r!(this.delay_ms), r!(this.voices), r!(this.spread), r!(this.feedback), r!(this.low_cut), r!(this.high_cut), r!(this.mix), r!(this.delay2_ms), r!(this.rate_beats), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Flanger {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth), r!(this.delay_ms), r!(this.feedback), r!(this.spread), r!(this.mix), r!(this.rate_beats), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Phaser {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth), r!(this.freq), r!(this.feedback), r!(this.stages), r!(this.spread), r!(this.mix), r!(this.depth2), r!(this.rate_beats), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Shifter {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.shift), r!(this.range_hz), r!(this.direction), r!(this.width), r!(this.feedback), r!(this.balance), r!(this.blur), r!(this.delay_hz), r!(this.delay_beats), r!(this.mix), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Dimension {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.size), r!(this.rate_hz), r!(this.detune), r!(this.width), r!(this.mix), r!(this.unison), r!(this.hyper_mix), r!(this.rate_beats), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl FilterFx {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.cutoff), r!(this.resonance), r!(this.drive), r!(this.mix), r!(this.var), r!(this.pan), r!(this.level_db), r!(this.key_track)].into_iter().nth(i)
        }
    }

    /// The same filter as the Synthesiser's, for drawing and running it.
    #[allow(clippy::needless_update)]
    pub fn as_synth(&self) -> crate::synthesiser::Filter {
        crate::synthesiser::Filter { on: true, kind: self.kind, cutoff: self.cutoff, resonance: self.resonance, drive: self.drive, clean: self.clean, mix: self.mix, pan: self.pan, key_track: self.key_track, var: self.var, ..Default::default() }
    }
}

impl Utility {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.gain_db), r!(this.pan), r!(this.width), r!(this.mono_below), r!(this.low_pass), r!(this.high_pass), r!(this.mix)].into_iter().nth(i)
        }
    }
}
