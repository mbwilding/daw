//! Effects that move or place the sound: chorus, flanger, phaser, frequency shifter and
//! dimension, with a filter and a utility.

use super::{Param, Unit, p};
use crate::synthesiser::FilterKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Chorus {
    pub rate_hz: f32,
    /// How far the delay swings, in ms.
    pub depth_ms: f32,
    pub delay_ms: f32,
    pub voices: f32,
    /// How far the right side's swing runs from the left's, 0 to 1.
    pub spread: f32,
    pub feedback: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    pub mix: f32,
}

impl Default for Chorus {
    fn default() -> Self {
        Chorus { rate_hz: 0.6, depth_ms: 3.0, delay_ms: 12.0, voices: 3.0, spread: 0.5, feedback: 0.0, low_cut: 80.0, high_cut: 16_000.0, mix: 0.5 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Flanger {
    pub rate_hz: f32,
    pub depth: f32,
    pub delay_ms: f32,
    pub feedback: f32,
    pub spread: f32,
    pub mix: f32,
}

impl Default for Flanger {
    fn default() -> Self {
        Flanger { rate_hz: 0.25, depth: 0.7, delay_ms: 2.0, feedback: 0.5, spread: 0.25, mix: 0.5 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Phaser {
    pub rate_hz: f32,
    /// How far the notches sweep, in octaves each way.
    pub depth: f32,
    pub freq: f32,
    pub feedback: f32,
    pub stages: f32,
    pub spread: f32,
    pub mix: f32,
}

impl Default for Phaser {
    fn default() -> Self {
        Phaser { rate_hz: 0.4, depth: 1.5, freq: 800.0, feedback: 0.4, stages: 6.0, spread: 0.25, mix: 0.5 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Shifter {
    /// How far every frequency moves, in Hz.
    pub shift_hz: f32,
    pub feedback: f32,
    /// How far the right side moves the other way, 0 (the same) to 1 (opposite).
    pub spread: f32,
    pub mix: f32,
}

impl Default for Shifter {
    fn default() -> Self {
        Shifter { shift_hz: 20.0, feedback: 0.0, spread: 0.0, mix: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Dimension {
    /// How big the space between the copies is.
    pub size: f32,
    pub rate_hz: f32,
    /// How far the copies drift in pitch.
    pub detune: f32,
    pub width: f32,
    pub mix: f32,
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension { size: 0.5, rate_hz: 0.3, detune: 0.3, width: 1.0, mix: 0.4 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FilterFx {
    pub kind: FilterKind,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub mix: f32,
}

impl Default for FilterFx {
    fn default() -> Self {
        FilterFx { kind: FilterKind::LowPass24, cutoff: 2000.0, resonance: 0.2, drive: 0.0, mix: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
}

impl Default for Utility {
    fn default() -> Self {
        Utility { gain_db: 0.0, pan: 0.0, width: 1.0, mono_below: 10.0, invert_left: false, invert_right: false, swap: false, mono: false }
    }
}

pub const CHORUS: [Param; 9] = [
    p("Rate", 0.01, 10.0, 0.6, Unit::Hz, true),
    p("Depth", 0.0, 20.0, 3.0, Unit::Ms, false),
    p("Delay", 1.0, 40.0, 12.0, Unit::Ms, false),
    p("Voices", 1.0, 4.0, 3.0, Unit::Plain, false),
    p("Spread", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Feedback", -0.9, 0.9, 0.0, Unit::Percent, false),
    p("Low cut", 10.0, 2000.0, 80.0, Unit::Hz, true),
    p("High cut", 1000.0, 20_000.0, 16_000.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
];
pub const FLANGER: [Param; 6] = [
    p("Rate", 0.01, 10.0, 0.25, Unit::Hz, true),
    p("Depth", 0.0, 1.0, 0.7, Unit::Percent, false),
    p("Delay", 0.1, 10.0, 2.0, Unit::Ms, true),
    p("Feedback", -0.95, 0.95, 0.5, Unit::Percent, false),
    p("Spread", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
];
pub const PHASER: [Param; 7] = [
    p("Rate", 0.01, 10.0, 0.4, Unit::Hz, true),
    p("Depth", 0.0, 4.0, 1.5, Unit::Plain, false),
    p("Freq", 40.0, 10_000.0, 800.0, Unit::Hz, true),
    p("Feedback", -0.95, 0.95, 0.4, Unit::Percent, false),
    p("Stages", 2.0, 12.0, 6.0, Unit::Plain, false),
    p("Spread", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
];
pub const SHIFTER: [Param; 4] = [p("Shift", -2000.0, 2000.0, 20.0, Unit::Hz, false), p("Feedback", 0.0, 0.95, 0.0, Unit::Percent, false), p("Spread", 0.0, 1.0, 0.0, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false)];
pub const DIMENSION: [Param; 5] = [
    p("Size", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Rate", 0.01, 5.0, 0.3, Unit::Hz, true),
    p("Detune", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.4, Unit::Percent, false),
];
pub const FILTER: [Param; 4] = [p("Cutoff", 20.0, 20_000.0, 2000.0, Unit::Hz, true), p("Resonance", 0.0, 1.0, 0.2, Unit::Percent, false), p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false)];
pub const UTILITY: [Param; 4] = [p("Gain", -48.0, 24.0, 0.0, Unit::Db, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false), p("Width", 0.0, 2.0, 1.0, Unit::Percent, false), p("Mono below", 10.0, 500.0, 10.0, Unit::Hz, true)];

impl Chorus {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.rate_hz, &mut self.depth_ms, &mut self.delay_ms, &mut self.voices, &mut self.spread, &mut self.feedback, &mut self.low_cut, &mut self.high_cut, &mut self.mix].into_iter().nth(i)
    }
}

impl Flanger {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.rate_hz, &mut self.depth, &mut self.delay_ms, &mut self.feedback, &mut self.spread, &mut self.mix].into_iter().nth(i)
    }
}

impl Phaser {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.rate_hz, &mut self.depth, &mut self.freq, &mut self.feedback, &mut self.stages, &mut self.spread, &mut self.mix].into_iter().nth(i)
    }
}

impl Shifter {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.shift_hz, &mut self.feedback, &mut self.spread, &mut self.mix].into_iter().nth(i)
    }
}

impl Dimension {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.size, &mut self.rate_hz, &mut self.detune, &mut self.width, &mut self.mix].into_iter().nth(i)
    }
}

impl FilterFx {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.cutoff, &mut self.resonance, &mut self.drive, &mut self.mix].into_iter().nth(i)
    }

    /// The same filter as the Synthesiser's, for drawing and running it.
    pub fn as_synth(&self) -> crate::synthesiser::Filter {
        crate::synthesiser::Filter { on: true, kind: self.kind, cutoff: self.cutoff, resonance: self.resonance, drive: self.drive, clean: false, mix: self.mix, pan: 0.0, key_track: 0.0 }
    }
}

impl Utility {
    pub(super) fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.gain_db, &mut self.pan, &mut self.width, &mut self.mono_below].into_iter().nth(i)
    }
}
