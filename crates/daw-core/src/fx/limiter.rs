//! How the limiter's meters and scrolling display read. Saved with the limiter, as its other
//! settings are, but they never change the sound.

use serde::{Deserialize, Serialize};

/// How the scrolling display of level and gain reduction moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    /// Slow, and jumps back to make room when it reaches the right edge.
    #[default]
    SlowDown,
    Fast,
    Slow,
    /// Everything since it was chosen, packed tighter each time it fills.
    Infinite,
    Off,
}

impl DisplayMode {
    pub const ALL: [DisplayMode; 5] = [DisplayMode::SlowDown, DisplayMode::Fast, DisplayMode::Slow, DisplayMode::Infinite, DisplayMode::Off];

    pub const fn name(self) -> &'static str {
        match self {
            DisplayMode::SlowDown => "Slow down",
            DisplayMode::Fast => "Fast",
            DisplayMode::Slow => "Slow",
            DisplayMode::Infinite => "Infinite",
            DisplayMode::Off => "Display off",
        }
    }

    /// UI frames each column of the display holds, at first.
    pub fn frames(self) -> usize {
        match self {
            DisplayMode::Fast => 2,
            DisplayMode::Slow | DisplayMode::SlowDown => 8,
            DisplayMode::Infinite => 1,
            DisplayMode::Off => usize::MAX,
        }
    }
}

/// The output meter's scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeterScale {
    Db16,
    #[default]
    Db32,
    Db48,
    /// K-System: 0 at −12 dBFS.
    K12,
    K14,
    K20,
    /// Loudness, against the target.
    Loudness,
}

impl MeterScale {
    pub const ALL: [MeterScale; 7] = [MeterScale::Db16, MeterScale::Db32, MeterScale::Db48, MeterScale::K12, MeterScale::K14, MeterScale::K20, MeterScale::Loudness];

    pub const fn name(self) -> &'static str {
        match self {
            MeterScale::Db16 => "16 dB",
            MeterScale::Db32 => "32 dB",
            MeterScale::Db48 => "48 dB",
            MeterScale::K12 => "K-12",
            MeterScale::K14 => "K-14",
            MeterScale::K20 => "K-20",
            MeterScale::Loudness => "Loudness",
        }
    }

    /// The range the meter shows below full scale, in dB.
    pub fn range(self) -> f32 {
        match self {
            MeterScale::Db16 => 16.0,
            MeterScale::Db32 | MeterScale::Loudness => 32.0,
            MeterScale::Db48 => 48.0,
            MeterScale::K12 => 36.0,
            MeterScale::K14 => 38.0,
            MeterScale::K20 => 44.0,
        }
    }

    /// Where a K-System scale reads 0, in dBFS.
    pub fn k_zero(self) -> Option<f32> {
        match self {
            MeterScale::K12 => Some(-12.0),
            MeterScale::K14 => Some(-14.0),
            MeterScale::K20 => Some(-20.0),
            _ => None,
        }
    }

    /// How far down the meter a level in dBFS sits, 0 at the top and 1 at the bottom. The
    /// plain scales keep the top `linear` dB spread over half the height, where limiting
    /// happens.
    pub fn place(self, db: f32) -> f32 {
        let range = self.range();
        let d = (-db).clamp(0.0, range);
        let linear = match self {
            MeterScale::Db16 => 5.0,
            MeterScale::Db32 => 8.0,
            MeterScale::Db48 => 12.0,
            _ => return d / range,
        };
        if d <= linear { 0.5 * d / linear } else { 0.5 + 0.5 * (d - linear) / (range - linear) }
    }
}

/// Which loudness reading the loudness meter shows large.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoudnessTime {
    Momentary,
    #[default]
    ShortTerm,
    Integrated,
}

impl LoudnessTime {
    pub const ALL: [LoudnessTime; 3] = [LoudnessTime::Momentary, LoudnessTime::ShortTerm, LoudnessTime::Integrated];

    pub const fn name(self) -> &'static str {
        match self {
            LoudnessTime::Momentary => "Momentary",
            LoudnessTime::ShortTerm => "Short term",
            LoudnessTime::Integrated => "Integrated",
        }
    }
}

/// How far above the target the loudness meter reaches, in LU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoudnessScale {
    #[default]
    Plus9,
    Plus18,
}

impl LoudnessScale {
    pub const ALL: [LoudnessScale; 2] = [LoudnessScale::Plus9, LoudnessScale::Plus18];

    pub const fn name(self) -> &'static str {
        match self {
            LoudnessScale::Plus9 => "+9 LU",
            LoudnessScale::Plus18 => "+18 LU",
        }
    }

    /// The LU above the target at the top, and the span down to the bottom.
    pub fn span(self) -> (f32, f32) {
        match self {
            LoudnessScale::Plus9 => (9.0, 27.0),
            LoudnessScale::Plus18 => (18.0, 54.0),
        }
    }
}

/// What the limiter's meters show.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct LimiterMeter {
    pub display: DisplayMode,
    pub scale: MeterScale,
    pub time: LoudnessTime,
    pub loudness_scale: LoudnessScale,
    /// Read loudness against the target, which shows as 0.
    pub relative: bool,
    /// Above the loudness meter, the loudest short term reading rather than the loudest
    /// momentary one, while the integrated reading is shown.
    pub max_short: bool,
    /// Start the loudness readings again whenever playback starts.
    pub auto_reset: bool,
}

impl Default for LimiterMeter {
    fn default() -> Self {
        LimiterMeter { display: DisplayMode::SlowDown, scale: MeterScale::Db32, time: LoudnessTime::ShortTerm, loudness_scale: LoudnessScale::Plus9, relative: false, max_short: false, auto_reset: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_scales_spread_the_top_over_half_the_meter() {
        assert_eq!(MeterScale::Db16.place(0.0), 0.0);
        assert_eq!(MeterScale::Db16.place(-5.0), 0.5);
        assert_eq!(MeterScale::Db16.place(-16.0), 1.0);
        assert_eq!(MeterScale::K14.place(-19.0), 0.5);
        assert_eq!(MeterScale::Db48.place(-100.0), 1.0);
    }
}
