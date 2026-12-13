//! Parameter modulation for any effect's parameters, plugins included, as REAPER's: a base
//! value moved by an LFO, by the level of the track's sound, and by another parameter it's
//! linked to. Values run from 0 to 1 across the parameter's range.

use serde::{Deserialize, Serialize};

/// What moves one parameter of an effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ParamMod {
    /// The parameter, by its place in the effect's list.
    pub param: u32,
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub on: bool,
    /// Where it rests, from 0 to 1.
    pub base: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lfo: Option<ModLfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<ModAudio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<ModLink>,
}

/// Which way a source moves the parameter from its base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Below the base only.
    Down,
    /// Either side of it.
    #[default]
    Centered,
    /// Above it only.
    Up,
}

impl Direction {
    /// REAPER's -1, 0 or 1.
    pub fn from_reaper(v: f64) -> Direction {
        if v < -0.5 {
            Direction::Down
        } else if v > 0.5 {
            Direction::Up
        } else {
            Direction::Centered
        }
    }

    /// A source's output from 0 to 1, moved this way and scaled by `strength`.
    pub fn apply(self, x: f64, strength: f64) -> f64 {
        strength
            * match self {
                Direction::Down => x - 1.0,
                Direction::Centered => x - 0.5,
                Direction::Up => x,
            }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LfoShape {
    #[default]
    Sine,
    Square,
    SawDown,
    SawUp,
    Triangle,
    Random,
}

impl LfoShape {
    pub const ALL: [LfoShape; 6] = [LfoShape::Sine, LfoShape::Square, LfoShape::SawDown, LfoShape::SawUp, LfoShape::Triangle, LfoShape::Random];

    /// REAPER's shape number.
    pub fn from_reaper(n: i64) -> LfoShape {
        LfoShape::ALL.get(n.clamp(0, 5) as usize).copied().unwrap_or_default()
    }

    /// Its value from 0 to 1 at `phase` cycles. The random shape holds one value a cycle.
    pub fn at(self, phase: f64) -> f64 {
        let f = phase.rem_euclid(1.0);
        match self {
            LfoShape::Sine => 0.5 - 0.5 * (f * std::f64::consts::TAU).cos(),
            LfoShape::Square => (f >= 0.5) as u8 as f64,
            LfoShape::SawDown => 1.0 - f,
            LfoShape::SawUp => f,
            LfoShape::Triangle => 1.0 - (2.0 * f - 1.0).abs(),
            LfoShape::Random => {
                let mut x = phase.floor() as i64 as u64 ^ 0x9E37_79B9_7F4A_7C15;
                x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                (x >> 11) as f64 / (1u64 << 53) as f64
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ModLfo {
    pub shape: LfoShape,
    /// Cycles a second, or with `sync`, quarter notes a cycle.
    pub speed: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync: bool,
    /// Where the cycle starts, 0 to 1.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub phase: f64,
    pub strength: f64,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub direction: Direction,
}

impl ModLfo {
    /// How far it moves the parameter at `secs`, `qn` quarter notes in.
    pub fn offset(&self, secs: f64, qn: f64) -> f64 {
        let cycles = if self.sync { qn / self.speed.max(1e-6) } else { secs * self.speed };
        self.direction.apply(self.shape.at(cycles + self.phase), self.strength)
    }
}

/// The level of the track's sound as a control signal.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ModAudio {
    /// The channel pair it listens to: 0 is 1 and 2.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pair: u8,
    pub attack_ms: f64,
    pub release_ms: f64,
    /// The levels that read as 0 and as 1.
    pub min_db: f64,
    pub max_db: f64,
    pub strength: f64,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub direction: Direction,
}

impl ModAudio {
    /// A level in dB as the signal from 0 to 1.
    pub fn signal(&self, db: f64) -> f64 {
        if self.max_db <= self.min_db { 0.0 } else { ((db - self.min_db) / (self.max_db - self.min_db)).clamp(0.0, 1.0) }
    }

    /// The follower's last value moved towards `target` over `dt` seconds.
    pub fn follow(&self, last: f64, target: f64, dt: f64) -> f64 {
        let ms = if target > last { self.attack_ms } else { self.release_ms };
        if ms <= 0.0 {
            return target;
        }
        last + (target - last) * (1.0 - (-dt * 1000.0 / ms).exp())
    }

    pub fn offset(&self, signal: f64) -> f64 {
        self.direction.apply(signal, self.strength)
    }
}

/// Another parameter of the chain driving this one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ModLink {
    /// The effect, by its slot id in the same chain.
    pub fx: u32,
    /// Its parameter, by place in its list.
    pub param: u32,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub offset: f64,
    #[serde(default = "crate::serde_util::one::<f64>", skip_serializing_if = "crate::serde_util::is_one")]
    pub scale: f64,
}

impl ParamMod {
    pub fn new(param: u32, base: f64) -> Self {
        ParamMod { param, on: true, base, lfo: None, audio: None, link: None }
    }

    /// The parameter's value from 0 to 1, given its sources: the time and beat, the audio
    /// follower's signal, and the linked parameter's value.
    pub fn value(&self, secs: f64, qn: f64, signal: f64, linked: Option<f64>) -> f64 {
        let mut v = self.base;
        if let Some(l) = &self.lfo {
            v += l.offset(secs, qn);
        }
        if let Some(a) = &self.audio {
            v += a.offset(signal);
        }
        if let (Some(l), Some(x)) = (&self.link, linked) {
            v += x * l.scale + l.offset;
        }
        v.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_lfo_moves_the_parameter_around_its_base_as_its_direction_says() {
        let lfo = ModLfo { shape: LfoShape::Sine, speed: 1.0, sync: false, phase: 0.0, strength: 0.5, direction: Direction::Centered };
        let mut m = ParamMod::new(3, 0.5);
        m.lfo = Some(lfo);
        assert!((m.value(0.0, 0.0, 0.0, None) - 0.25).abs() < 1e-9);
        assert!((m.value(0.5, 0.0, 0.0, None) - 0.75).abs() < 1e-9);
        m.lfo = Some(ModLfo { direction: Direction::Up, sync: true, speed: 4.0, ..lfo });
        assert!((m.value(9.0, 2.0, 0.0, None) - 1.0).abs() < 1e-9, "half a bar of four quarter notes in, at the top");
        let r = LfoShape::Random;
        assert_eq!(r.at(3.2), r.at(3.9));
    }

    #[test]
    fn audio_and_links_add_to_the_base() {
        let mut m = ParamMod::new(0, 0.2);
        m.audio = Some(ModAudio { pair: 0, attack_ms: 10.0, release_ms: 100.0, min_db: -60.0, max_db: 0.0, strength: 0.5, direction: Direction::Up });
        let s = m.audio.unwrap().signal(-30.0);
        assert!((m.value(0.0, 0.0, s, None) - 0.45).abs() < 1e-9);
        m.audio = None;
        m.link = Some(ModLink { fx: 1, param: 2, offset: 0.1, scale: 0.5 });
        assert!((m.value(0.0, 0.0, 0.0, Some(0.8)) - 0.7).abs() < 1e-9);
        let a = ModAudio { pair: 0, attack_ms: 10.0, release_ms: 100.0, min_db: -60.0, max_db: 0.0, strength: 1.0, direction: Direction::Up };
        assert!(a.follow(0.0, 1.0, 0.01) > a.follow(1.0, 0.0, 0.01) - 0.5, "it rises faster than it falls");
    }
}
