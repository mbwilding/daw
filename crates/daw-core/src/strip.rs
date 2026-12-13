//! A channel strip's gain stage, as REAPER lays it out: volume, then pan by the track's pan
//! mode and law, then polarity, all folded into one matrix the engine multiplies by. Also the
//! master's mono modes and how a strip's meter reads.

use crate::automation::{Lane, Target};
use crate::mix::{clamp_pan, db_to_gain};
use serde::{Deserialize, Serialize};

/// What each output side takes from each input side: `[[left from left, left from right],
/// [right from left, right from right]]`.
pub type Gains = [[f32; 2]; 2];

pub const SILENT: Gains = [[0.0; 2]; 2];
pub const UNITY: Gains = [[1.0, 0.0], [0.0, 1.0]];

/// `a` after `b`.
pub fn then(a: &Gains, b: &Gains) -> Gains {
    std::array::from_fn(|o| std::array::from_fn(|i| a[o][0] * b[0][i] + a[o][1] * b[1][i]))
}

/// `g` scaled by `k`.
pub fn scaled(g: &Gains, k: f32) -> Gains {
    g.map(|row| row.map(|x| x * k))
}

/// The gains a fraction `u` of the way from `a` to `b`.
#[inline]
pub fn lerp(a: &Gains, b: &Gains, u: f32) -> Gains {
    std::array::from_fn(|o| std::array::from_fn(|i| a[o][i] + (b[o][i] - a[o][i]) * u))
}

/// A frame through `g`.
#[inline]
pub fn apply(g: &Gains, [l, r]: [f32; 2]) -> [f32; 2] {
    [g[0][0] * l + g[0][1] * r, g[1][0] * l + g[1][1] * r]
}

/// How a track's pan spreads its two sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanMode {
    /// Pan turns the far side down: stereo balance, or mono pan on a mono track.
    #[default]
    Balance,
    /// Width narrows the stereo image and pan moves it.
    Stereo,
    /// Each side has a pan of its own.
    Dual,
    /// REAPER balance with width before the balance control.
    ModernBalance,
    /// Width precedes independently applied static and automated balances.
    LegacyBalance,
    /// REAPER stereo pan moves the image towards mono at either extreme.
    StereoPan,
}

impl PanMode {
    pub const ALL: [PanMode; 6] = [PanMode::ModernBalance, PanMode::StereoPan, PanMode::Dual, PanMode::LegacyBalance, PanMode::Balance, PanMode::Stereo];

    pub fn label(self) -> &'static str {
        match self {
            PanMode::ModernBalance => "Stereo balance / mono pan",
            PanMode::StereoPan => "Stereo pan",
            PanMode::LegacyBalance => "Legacy balance",
            PanMode::Balance => "Balance (original)",
            PanMode::Stereo => "Stereo (original)",
            PanMode::Dual => "Dual pan",
        }
    }
}

/// How loud a sound panned to the center is against one panned to a side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanLaw {
    /// The near side stays at unity and the far side fades: plain balance.
    Flat,
    /// Constant power: the center is 3 dB down.
    Minus3,
    /// Halfway between constant power and constant gain.
    Minus4_5,
    /// Constant gain: the center is 6 dB down.
    Minus6,
    /// Constant power raised so the center is unity, 3 dB up at the sides.
    #[default]
    Minus3Compensated,
    /// Constant gain raised so the center is unity, 6 dB up at the sides.
    Minus6Compensated,
}

impl PanLaw {
    pub const ALL: [PanLaw; 6] = [PanLaw::Flat, PanLaw::Minus3, PanLaw::Minus4_5, PanLaw::Minus6, PanLaw::Minus3Compensated, PanLaw::Minus6Compensated];

    pub fn label(self) -> &'static str {
        match self {
            PanLaw::Flat => "0 dB",
            PanLaw::Minus3 => "−3 dB",
            PanLaw::Minus4_5 => "−4.5 dB",
            PanLaw::Minus6 => "−6 dB",
            PanLaw::Minus3Compensated => "−3 dB, center at unity",
            PanLaw::Minus6Compensated => "−6 dB, center at unity",
        }
    }

    /// The left and right gain of one channel at `pan`, from -1 (left) to 1 (right).
    pub fn gains(self, pan: f32) -> [f32; 2] {
        let p = clamp_pan(pan);
        let angle = (p + 1.0) * std::f32::consts::FRAC_PI_4;
        let power = [angle.cos(), angle.sin()];
        let linear = [(1.0 - p) / 2.0, (1.0 + p) / 2.0];
        match self {
            PanLaw::Flat => [(1.0 - p).min(1.0), (1.0 + p).min(1.0)],
            PanLaw::Minus3 => power,
            PanLaw::Minus4_5 => [(power[0] * linear[0]).sqrt(), (power[1] * linear[1]).sqrt()],
            PanLaw::Minus6 => linear,
            PanLaw::Minus3Compensated => crate::mix::pan_gains(p),
            PanLaw::Minus6Compensated => linear.map(|g| g * 2.0),
        }
    }

    /// One channel's gains at `pan`, a hard panned channel at unity.
    fn placed(self, pan: f32) -> [f32; 2] {
        let edge = self.gains(-1.0)[0];
        self.gains(pan).map(|g| g / edge)
    }
}

/// A strip's fader, pan and polarity, which together make its [`Gains`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub db: f32,
    pub pan: f32,
    pub balance_trim: f32,
    pub width: f32,
    pub dual: [f32; 2],
    pub mode: PanMode,
    pub law: PanLaw,
    pub polarity: bool,
}

impl Default for Stage {
    fn default() -> Self {
        Stage { db: 0.0, pan: 0.0, balance_trim: 0.0, width: 1.0, dual: [-1.0, 1.0], mode: PanMode::Balance, law: PanLaw::default(), polarity: false }
    }
}

/// Channels from the left and the right placed at `l` and `r` by `law`.
fn place(law: PanLaw, l: f32, r: f32) -> Gains {
    let ([ll, lr], [rl, rr]) = (law.placed(l), law.placed(r));
    [[ll, rl], [lr, rr]]
}

impl Stage {
    pub fn gains(&self) -> Gains {
        let pan = match self.mode {
            PanMode::Balance => {
                let [l, r] = self.law.gains(self.pan);
                [[l, 0.0], [0.0, r]]
            }
            PanMode::ModernBalance | PanMode::LegacyBalance | PanMode::StereoPan => {
                let pan = clamp_pan(self.pan);
                let [l, r] = self.law.gains(pan);
                let side = self.width.clamp(-1.0, 1.0) * 0.5;
                // Balance preserves width. Stereo pan collapses the near side as
                // the image moves, so at the extreme it contains the mono sum.
                let spread = if self.mode == PanMode::StereoPan { 1.0 - pan.abs() } else { 1.0 };
                let left = if pan < 0.0 { side * spread } else { side };
                let right = if pan > 0.0 { side * spread } else { side };
                [[l * (0.5 + left), l * (0.5 - left)], [r * (0.5 - right), r * (0.5 + right)]]
            }
            PanMode::Stereo => {
                let w = self.width.clamp(-1.0, 1.0);
                let (a, b) = ((1.0 + w) / 2.0, (1.0 - w) / 2.0);
                let p = clamp_pan(self.pan);
                let spread = 1.0 - p.abs();
                then(&place(self.law, p - spread, p + spread), &[[a, b], [b, a]])
            }
            PanMode::Dual => place(self.law, self.dual[0], self.dual[1]),
        };
        let mut gains = scaled(&pan, db_to_gain(self.db) * if self.polarity { -1.0 } else { 1.0 });
        if self.balance_trim != 0.0 {
            for (row, gain) in gains.iter_mut().zip(PanLaw::Flat.gains(self.balance_trim)) {
                *row = row.map(|v| v * gain);
            }
        }
        gains
    }

    /// The gains at `secs` with `lanes` moving volume, pan, width and mute.
    pub fn gains_at<'a>(self, lanes: impl IntoIterator<Item = &'a Lane>, secs: f64) -> Gains {
        self.at(lanes, secs).map_or(SILENT, |s| s.gains())
    }

    /// The stage at `secs` with `lanes` moving volume, pan and width, or `None` while muted.
    pub fn at<'a>(mut self, lanes: impl IntoIterator<Item = &'a Lane>, secs: f64) -> Option<Stage> {
        for l in lanes {
            let Some(v) = l.value_at(secs) else { continue };
            match l.target {
                Target::Volume => self.db = l.level(self.db, v),
                Target::Pan if l.trim && matches!(self.mode, PanMode::ModernBalance | PanMode::StereoPan) => self.pan = clamp_pan(self.pan + v as f32),
                Target::Pan if l.trim => self.balance_trim = v as f32,
                Target::Pan => self.pan = v as f32,
                Target::Width if l.trim => self.width *= v as f32,
                Target::Width => self.width = v as f32,
                Target::Mute if v >= 0.5 => return None,
                _ => {}
            }
        }
        Some(self)
    }
}

/// The master's gain stage with its mute and mono mode, which come after its pan.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MasterStage {
    pub stage: Stage,
    pub mono: MonoMode,
    pub mute: bool,
}

impl MasterStage {
    pub fn gains_at<'a>(&self, lanes: impl IntoIterator<Item = &'a Lane>, secs: f64) -> Gains {
        if self.mute {
            return SILENT;
        }
        then(&self.mono.gains(), &self.stage.gains_at(lanes, secs))
    }
}

/// How the master is heard: in stereo, or folded to one channel to check the mix in mono.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MonoMode {
    #[default]
    Stereo,
    /// Left and right summed, on both sides.
    Mono,
    /// The left side alone, on both sides.
    Left,
    /// The right side alone, on both sides.
    Right,
    /// The difference of the sides, what a mono sum loses.
    Side,
}

impl MonoMode {
    pub const ALL: [MonoMode; 5] = [MonoMode::Stereo, MonoMode::Mono, MonoMode::Left, MonoMode::Right, MonoMode::Side];

    pub fn label(self) -> &'static str {
        match self {
            MonoMode::Stereo => "Stereo",
            MonoMode::Mono => "Mono (L+R)",
            MonoMode::Left => "Left only",
            MonoMode::Right => "Right only",
            MonoMode::Side => "Side (L−R)",
        }
    }

    /// A short name for a button.
    pub fn short(self) -> &'static str {
        match self {
            MonoMode::Stereo => "ST",
            MonoMode::Mono => "MONO",
            MonoMode::Left => "L",
            MonoMode::Right => "R",
            MonoMode::Side => "L−R",
        }
    }

    pub fn gains(self) -> Gains {
        match self {
            MonoMode::Stereo => UNITY,
            MonoMode::Mono => [[0.5, 0.5], [0.5, 0.5]],
            MonoMode::Left => [[1.0, 0.0], [1.0, 0.0]],
            MonoMode::Right => [[0.0, 1.0], [0.0, 1.0]],
            MonoMode::Side => [[0.5, -0.5], [0.5, -0.5]],
        }
    }
}

/// How a track's meter reads, for this person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Metering {
    /// Read before the fader, pan and polarity rather than after them.
    #[serde(default)]
    pub pre_fader: bool,
    /// Show the RMS level rather than the peak.
    #[serde(default)]
    pub rms: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Gains, b: Gains) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn balance_with_the_default_law_is_the_old_fixed_law() {
        for pan in [-1.0, -0.4, 0.0, 0.7, 1.0] {
            let s = Stage { db: -3.0, pan, ..Stage::default() };
            let [l, r] = crate::mix::stereo_gain(-3.0, pan);
            assert!(near(s.gains(), [[l, 0.0], [0.0, r]]), "{pan}");
        }
    }

    #[test]
    fn each_law_puts_the_center_where_it_says() {
        let center = |law: PanLaw| crate::mix::gain_to_db(law.gains(0.0)[0]);
        for (law, db) in [(PanLaw::Flat, 0.0), (PanLaw::Minus3, -3.01), (PanLaw::Minus4_5, -4.52), (PanLaw::Minus6, -6.02), (PanLaw::Minus3Compensated, 0.0), (PanLaw::Minus6Compensated, 0.0)] {
            assert!((center(law) - db).abs() < 0.02, "{law:?}: {}", center(law));
        }
        assert_eq!(PanLaw::Flat.gains(1.0), [0.0, 1.0]);
        assert!((PanLaw::Minus6Compensated.gains(1.0)[1] - 2.0).abs() < 1e-6);
    }

    #[test]
    fn stereo_pan_narrows_with_width_and_moves_the_image() {
        let at = |pan, width| Stage { mode: PanMode::Stereo, pan, width, ..Stage::default() }.gains();
        assert!(near(at(0.0, 1.0), UNITY), "full width at the center leaves it alone");
        assert!(near(at(0.0, 0.0), [[0.5, 0.5], [0.5, 0.5]]), "no width is mono, no louder");
        assert!(near(at(0.0, -1.0), [[0.0, 1.0], [1.0, 0.0]]), "negative width swaps the sides");
        let right = at(1.0, 1.0);
        assert!(right[0][0].abs() < 1e-6 && right[0][1].abs() < 1e-6 && right[1][0] > 0.99 && right[1][1] > 0.99, "panned hard right, both sides land right: {right:?}");
    }

    #[test]
    fn dual_pan_places_each_side_and_polarity_flips_everything() {
        let s = Stage { mode: PanMode::Dual, dual: [1.0, -1.0], law: PanLaw::Minus3, ..Stage::default() };
        assert!(near(s.gains(), [[0.0, 1.0], [1.0, 0.0]]));
        let centered = Stage { dual: [0.0, 0.0], ..s }.gains();
        assert!((centered[0][0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5, "a mono source at the center is the law's center");
        let flipped = Stage { polarity: true, db: -6.0, ..Stage::default() }.gains();
        assert!((flipped[0][0] + db_to_gain(-6.0)).abs() < 1e-6 && flipped[0][1] == 0.0);
    }

    #[test]
    fn automation_moves_width_and_mute_silences() {
        use crate::curve::{Curve, Point};
        let lane = |target, v| Lane { target, curve: Curve::new(vec![Point::new(0.0, v)]), off: false, items: Vec::new(), trim: false, normalized: false };
        let s = Stage { mode: PanMode::Stereo, ..Stage::default() };
        assert!(near(s.gains_at(&[lane(Target::Width, 0.0)], 1.0), [[0.5, 0.5], [0.5, 0.5]]));
        assert_eq!(s.gains_at(&[lane(Target::Mute, 1.0)], 1.0), SILENT);
    }

    #[test]
    fn mono_modes_fold_the_master() {
        assert_eq!(apply(&MonoMode::Mono.gains(), [1.0, 0.0]), [0.5, 0.5]);
        assert_eq!(apply(&MonoMode::Right.gains(), [1.0, 0.25]), [0.25, 0.25]);
        assert_eq!(apply(&MonoMode::Side.gains(), [1.0, 1.0]), [0.0, 0.0]);
        assert_eq!(then(&MonoMode::Left.gains(), &[[2.0, 0.0], [0.0, 3.0]]), [[2.0, 0.0], [2.0, 0.0]]);
    }
}
