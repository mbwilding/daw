//! Automation: lines over time that move a track's volume, pan, mute or an effect's
//! parameters while it plays.

use crate::curve::Curve;
use serde::{Deserialize, Serialize};

/// What a lane moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// Volume in dB.
    Volume,
    /// Pan from -1 (left) to 1 (right).
    Pan,
    /// Muted at 0.5 and above.
    Mute,
    /// A parameter of the effect with id `fx` in the track's chain: a built-in's parameter by
    /// its index, in its own units, or a plugin's by its parameter id, in the plugin's values.
    Param { fx: u32, param: u32 },
}

/// How a track's automation behaves while it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Lanes play and controls don't write.
    #[default]
    Read,
    /// A control writes while it's held, then lets the lane play again.
    Touch,
    /// A control writes from when it's first moved until playback stops.
    Latch,
    /// Volume and pan write from start to stop, and any control moved writes too.
    Write,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Read, Mode::Touch, Mode::Latch, Mode::Write];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Read => "Read",
            Mode::Touch => "Touch",
            Mode::Latch => "Latch",
            Mode::Write => "Write",
        }
    }

    pub fn is_read(&self) -> bool {
        *self == Mode::Read
    }
}

/// The lowest volume a lane draws, which plays as silence.
pub const VOLUME_MIN: f64 = -60.0;

impl Target {
    /// The range for targets that don't depend on an effect.
    pub fn range(self) -> Option<(f64, f64)> {
        match self {
            Target::Volume => Some((VOLUME_MIN, crate::mix::MAX_DB as f64)),
            Target::Pan => Some((-1.0, 1.0)),
            Target::Mute => Some((0.0, 1.0)),
            Target::Param { .. } => None,
        }
    }
}

/// One automated target and its line, with points at seconds on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Lane {
    pub target: Target,
    #[serde(default)]
    pub curve: Curve,
    /// Ignored while playing, kept to come back to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

impl Lane {
    pub fn new(target: Target) -> Lane {
        Lane { target, curve: Curve::default(), off: false }
    }

    /// The value at `secs`, when the lane is on and has points.
    pub fn value_at(&self, secs: f64) -> Option<f64> {
        if self.off { None } else { self.curve.value_at(secs) }
    }
}
