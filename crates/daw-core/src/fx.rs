//! Built-in effects: their settings, and a uniform parameter list for editing and automation.

use serde::{Deserialize, Serialize};

mod delay;
mod motion;
mod reverb;
mod settings;
pub use settings::Setting;
pub use motion::{Chorus, Dimension, FilterFx, Flanger, Phaser, Shifter, Utility};
pub use reverb::{DECAY_BANDS, DECAY_START as REVERB_DECAY_START, DecayBand, DecayShape, POST_BANDS, POST_START as REVERB_POST_START, PostBand, Reverb, ReverbStyle};
pub use delay::{Delay, EchoFilter, EchoShape, FILTERS as DELAY_FILTERS, FilterStyle, Reading, Routing, TAPS, Tap};
pub use delay::{FILTER_START as DELAY_FILTER_START, LONGEST as DELAY_LONGEST, TAP_START as DELAY_TAP_START};

/// How a parameter is shown and dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    Db,
    Hz,
    Ms,
    Ratio,
    Percent,
    Beats,
    Secs,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: Unit,
    /// Dragged and automated on a logarithmic scale.
    pub log: bool,
}

/// A length in beats as a note value, such as 3/16 for three quarters of a beat, or in beats
/// when it isn't a whole number of 64ths.
fn note_value(beats: f32) -> String {
    let n = (beats * 16.0).round() as u32;
    if n == 0 || (beats * 16.0 - n as f32).abs() > 1e-3 {
        return format!("{beats:.3} beats");
    }
    let mut d = 64;
    let mut n = n;
    while n.is_multiple_of(2) && d > 1 {
        n /= 2;
        d /= 2;
    }
    if d == 1 { format!("{n}/1") } else { format!("{n}/{d}") }
}

const fn p(name: &'static str, min: f32, max: f32, default: f32, unit: Unit, log: bool) -> Param {
    Param { name, min, max, default, unit, log }
}

impl Param {
    /// `value` as 0 to 1 along the parameter's scale.
    pub fn normalise(&self, value: f32) -> f32 {
        let v = value.clamp(self.min, self.max);
        if self.log && self.min > 0.0 { (v / self.min).ln() / (self.max / self.min).ln() } else { (v - self.min) / (self.max - self.min) }
    }

    pub fn denormalise(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if self.log && self.min > 0.0 { self.min * (self.max / self.min).powf(t) } else { self.min + (self.max - self.min) * t }
    }

    pub fn format(&self, value: f32) -> String {
        match self.unit {
            Unit::Db => format!("{value:+.1} dB"),
            Unit::Hz if value >= 1000.0 => format!("{:.2} kHz", value / 1000.0),
            Unit::Hz if value.abs() < 10.0 => format!("{value:.2} Hz"),
            Unit::Hz => format!("{value:.0} Hz"),
            Unit::Ms if value >= 1000.0 => format!("{:.2} s", value / 1000.0),
            Unit::Ms => format!("{value:.1} ms"),
            Unit::Ratio => format!("{value:.1}:1"),
            Unit::Percent => format!("{:.0}%", value * 100.0),
            Unit::Beats => note_value(value),
            Unit::Secs => format!("{value:.2} s"),
            Unit::Plain => format!("{value:.2}"),
        }
    }
}

/// Which part of a stereo signal a band works on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    #[default]
    Stereo,
    Left,
    Right,
    Mid,
    Side,
}

impl Placement {
    pub const ALL: [Placement; 5] = [Placement::Stereo, Placement::Left, Placement::Right, Placement::Mid, Placement::Side];

    pub fn name(self) -> &'static str {
        match self {
            Placement::Stereo => "Stereo",
            Placement::Left => "Left",
            Placement::Right => "Right",
            Placement::Mid => "Mid",
            Placement::Side => "Side",
        }
    }
}

/// Which channels a dynamics effect works on and which it listens to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Channels {
    #[default]
    Stereo,
    Left,
    Right,
    Mid,
    Side,
    /// Works on the side when the mid is loud.
    SideByMid,
    /// Works on the mid when the side is loud.
    MidBySide,
}

impl Channels {
    pub const ALL: [Channels; 7] = [Channels::Stereo, Channels::Left, Channels::Right, Channels::Mid, Channels::Side, Channels::SideByMid, Channels::MidBySide];

    pub fn name(self) -> &'static str {
        match self {
            Channels::Stereo => "Stereo",
            Channels::Left => "Left",
            Channels::Right => "Right",
            Channels::Mid => "Mid",
            Channels::Side => "Side",
            Channels::SideByMid => "Side, by the mid",
            Channels::MidBySide => "Mid, by the side",
        }
    }

    /// The part it changes.
    pub fn works(self) -> Placement {
        match self {
            Channels::Stereo => Placement::Stereo,
            Channels::Left => Placement::Left,
            Channels::Right => Placement::Right,
            Channels::Mid | Channels::MidBySide => Placement::Mid,
            Channels::Side | Channels::SideByMid => Placement::Side,
        }
    }

    /// The part its detector hears.
    pub fn hears(self) -> Placement {
        match self {
            Channels::SideByMid => Placement::Mid,
            Channels::MidBySide => Placement::Side,
            c => c.works(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterShape {
    #[default]
    Bell,
    LowShelf,
    LowCut,
    HighShelf,
    HighCut,
    Notch,
    BandPass,
    TiltShelf,
    /// Tilts the whole spectrum about its frequency, by its gain from 20 Hz to 20 kHz.
    FlatTilt,
    /// Shifts the phase about its frequency and leaves the level alone.
    AllPass,
}

impl FilterShape {
    pub const ALL: [FilterShape; 10] = [
        FilterShape::Bell,
        FilterShape::LowShelf,
        FilterShape::LowCut,
        FilterShape::HighShelf,
        FilterShape::HighCut,
        FilterShape::Notch,
        FilterShape::BandPass,
        FilterShape::TiltShelf,
        FilterShape::FlatTilt,
        FilterShape::AllPass,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FilterShape::Bell => "Bell",
            FilterShape::LowShelf => "Low shelf",
            FilterShape::LowCut => "Low cut",
            FilterShape::HighShelf => "High shelf",
            FilterShape::HighCut => "High cut",
            FilterShape::Notch => "Notch",
            FilterShape::BandPass => "Band pass",
            FilterShape::TiltShelf => "Tilt shelf",
            FilterShape::FlatTilt => "Flat tilt",
            FilterShape::AllPass => "All pass",
        }
    }

    /// Whether the band's gain does anything.
    pub fn has_gain(self) -> bool {
        matches!(self, FilterShape::Bell | FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf | FilterShape::FlatTilt)
    }

    /// Whether its Q does anything.
    pub fn has_q(self) -> bool {
        self != FilterShape::FlatTilt
    }

    /// The slopes it can take, in dB per octave.
    pub fn slopes(self) -> &'static [u8] {
        match self {
            FilterShape::LowCut | FilterShape::HighCut => &SLOPES,
            FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf => &SHELF_SLOPES,
            _ => &[],
        }
    }

    pub fn has_slope(self) -> bool {
        !self.slopes().is_empty()
    }
}

/// A cut as steep as it can be: an ideal step in natural and linear phase.
pub const BRICKWALL: u8 = 255;

/// Cut slopes in dB per octave.
pub const SLOPES: [u8; 13] = [6, 12, 18, 24, 30, 36, 42, 48, 60, 72, 84, 96, BRICKWALL];

/// Shelf slopes in dB per octave.
pub const SHELF_SLOPES: [u8; 6] = [6, 12, 18, 24, 36, 48];

pub fn slope_name(slope: u8) -> &'static str {
    match slope {
        6 => "6 dB/oct",
        12 => "12 dB/oct",
        18 => "18 dB/oct",
        24 => "24 dB/oct",
        30 => "30 dB/oct",
        36 => "36 dB/oct",
        42 => "42 dB/oct",
        48 => "48 dB/oct",
        60 => "60 dB/oct",
        72 => "72 dB/oct",
        84 => "84 dB/oct",
        96 => "96 dB/oct",
        BRICKWALL => "Brickwall",
        _ => "Other slope",
    }
}

/// Bands that are saved only when placed, keyed by their index.
trait Slot: Copy + Default {
    fn used(&self) -> bool;
    fn mark(&mut self);
}

mod placed {
    use super::Slot;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// A placed band and its number, counted from 1 as the editors show it.
    #[derive(Serialize, Deserialize, schemars::JsonSchema)]
    pub struct Placed<B> {
        band: usize,
        #[serde(flatten)]
        settings: B,
    }

    pub fn serialize<S: Serializer, B: Slot + Serialize, const N: usize>(bands: &[B; N], s: S) -> Result<S::Ok, S::Error> {
        bands.iter().enumerate().filter(|(_, b)| b.used()).map(|(i, b)| Placed { band: i + 1, settings: *b }).collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, B: Slot + Deserialize<'de>, const N: usize>(d: D) -> Result<[B; N], D::Error> {
        let mut out = [B::default(); N];
        for p in Vec::<Placed<B>>::deserialize(d)? {
            if let Some(slot) = p.band.checked_sub(1).and_then(|i| out.get_mut(i)) {
                *slot = p.settings;
                slot.mark();
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct EqBand {
    /// Placed on the display. An unused band is hidden and silent.
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    pub shape: FilterShape,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    /// dB per octave, for the cuts.
    pub slope: u8,
    pub placement: Placement,
    /// Move the gain with the level around the band's frequency.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dynamic: bool,
    /// Where a dynamic band starts to move.
    #[serde(default = "eq_threshold")]
    pub threshold_db: f32,
    /// How far a dynamic band's gain moves, below 0 down and above 0 up, from its set gain.
    #[serde(default = "eq_range")]
    pub range_db: f32,
    #[serde(default = "eq_attack")]
    pub attack_ms: f32,
    #[serde(default = "eq_release")]
    pub release_ms: f32,
    /// A dynamic band listens to the slot's sidechain key instead of its own input.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keyed: bool,
    /// Play only what this band shapes, to find what to cut or lift.
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// A dynamic band works on each frequency within it on its own, so only the loud ones move.
    #[serde(default, skip_serializing_if = "is_false")]
    pub spectral: bool,
    /// A bell narrows as its gain grows and widens as it shrinks, as on an analogue desk.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gain_q: bool,
    /// A dynamic band's threshold follows its own long term level, the threshold setting how
    /// far above it the band starts to move.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_threshold: bool,
    /// A dynamic band listens through its own band pass, at `trigger_freq` and `trigger_q`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub free: bool,
    #[serde(default = "eq_trigger_freq")]
    pub trigger_freq: f32,
    #[serde(default = "one")]
    pub trigger_q: f32,
    /// A spectral band judges each frequency by itself at 0, and by the whole band at 1.
    #[serde(default)]
    pub density: f32,
    /// A spectral band's threshold rises by this many dB per octave above its frequency.
    #[serde(default)]
    pub tilt: f32,
}

fn eq_trigger_freq() -> f32 {
    1000.0
}

/// How many dials each EQ band's dynamics have.
pub const EQ_DYN_PARAMS: usize = 8;

impl EqBand {
    /// The Q it plays with at `gain_db`.
    pub fn q_at(&self, gain_db: f32) -> f32 {
        if self.gain_q && self.shape == FilterShape::Bell { self.q * (0.4 + gain_db.abs() / 12.0).clamp(0.4, 2.0) } else { self.q }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn eq_threshold() -> f32 {
    -30.0
}

fn eq_range() -> f32 {
    -6.0
}

fn eq_attack() -> f32 {
    5.0
}

fn eq_release() -> f32 {
    120.0
}

impl Default for EqBand {
    fn default() -> Self {
        EqBand {
            used: false,
            on: true,
            shape: FilterShape::Bell,
            freq: 1000.0,
            gain_db: 0.0,
            q: 1.0,
            slope: 12,
            placement: Placement::Stereo,
            dynamic: false,
            threshold_db: eq_threshold(),
            range_db: eq_range(),
            attack_ms: eq_attack(),
            release_ms: eq_release(),
            keyed: false,
            solo: false,
            spectral: false,
            gain_q: false,
            auto_threshold: false,
            free: false,
            trigger_freq: eq_trigger_freq(),
            trigger_q: 1.0,
            density: 0.0,
            tilt: 0.0,
        }
    }
}

impl Slot for EqBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

impl EqBand {
    /// A band placed at `freq`, shaped as a cut near either end of the range and a bell
    /// elsewhere.
    pub fn at(freq: f32, gain_db: f32) -> EqBand {
        let shape = if freq < 30.0 {
            FilterShape::LowCut
        } else if freq > 15_000.0 {
            FilterShape::HighCut
        } else {
            FilterShape::Bell
        };
        let q = if shape.has_slope() { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        EqBand { used: true, shape, freq, gain_db: if shape.has_gain() { gain_db } else { 0.0 }, q, ..EqBand::default() }
    }

    /// Whether the band changes the sound.
    pub fn active(&self) -> bool {
        self.used && self.on && (!self.shape.has_gain() || self.gain_db.abs() > 0.01 || self.is_dynamic())
    }

    /// Whether the band's gain follows the level.
    pub fn is_dynamic(&self) -> bool {
        self.dynamic && self.shape.has_gain()
    }

    /// Whether the band's gain follows the level of each frequency within it on its own.
    pub fn is_spectral(&self) -> bool {
        self.is_dynamic() && self.spectral
    }
}

/// How the EQ's filters treat phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqPhase {
    /// Digital filters with no delay, whose response cramps a little near the top.
    #[default]
    ZeroLatency,
    /// The analogue filters' own magnitude and phase, all the way up, with a short delay.
    Natural,
    /// No phase shift at all, with a delay set by the resolution.
    Linear,
}

impl EqPhase {
    pub const ALL: [EqPhase; 3] = [EqPhase::ZeroLatency, EqPhase::Natural, EqPhase::Linear];

    pub fn name(self) -> &'static str {
        match self {
            EqPhase::ZeroLatency => "Zero latency",
            EqPhase::Natural => "Natural phase",
            EqPhase::Linear => "Linear phase",
        }
    }
}

/// How long a linear phase filter is: longer is truer in the lows and delays more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Low,
    #[default]
    Medium,
    High,
    VeryHigh,
    Maximum,
}

impl Resolution {
    pub const ALL: [Resolution; 5] = [Resolution::Low, Resolution::Medium, Resolution::High, Resolution::VeryHigh, Resolution::Maximum];

    pub fn name(self) -> &'static str {
        match self {
            Resolution::Low => "Low resolution",
            Resolution::Medium => "Medium resolution",
            Resolution::High => "High resolution",
            Resolution::VeryHigh => "Very high resolution",
            Resolution::Maximum => "Maximum resolution",
        }
    }
}

/// Saturation of what the EQ changes, stronger where the bands lift.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Character {
    #[default]
    Clean,
    /// Gentle, odd harmonics.
    Subtle,
    /// Rounder, with even harmonics too.
    Warm,
}

impl Character {
    pub const ALL: [Character; 3] = [Character::Clean, Character::Subtle, Character::Warm];

    pub fn name(self) -> &'static str {
        match self {
            Character::Clean => "Clean",
            Character::Subtle => "Subtle",
            Character::Warm => "Warm",
        }
    }
}

/// How the multiband splits and puts back the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MbPhase {
    /// A tree of crossovers that sums back flat, with some phase shift at every edge.
    #[default]
    Crossover,
    /// Only bands that are acting touch the sound: at rest it passes with no phase shift.
    Dynamic,
    /// Each band is a shelf or bell whose gain follows it, so only the phase shift of an
    /// analogue EQ comes with the change, and none at rest.
    Minimum,
    /// Bands split with no phase shift at all, with a delay set by the resolution.
    Linear,
}

impl MbPhase {
    pub const ALL: [MbPhase; 4] = [MbPhase::Crossover, MbPhase::Dynamic, MbPhase::Minimum, MbPhase::Linear];

    pub fn name(self) -> &'static str {
        match self {
            MbPhase::Crossover => "Crossover",
            MbPhase::Dynamic => "Dynamic phase",
            MbPhase::Minimum => "Minimum phase",
            MbPhase::Linear => "Linear phase",
        }
    }
}

/// How steeply the multiband's bands fall away at their edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MbSlope {
    Db6,
    Db12,
    #[default]
    Db24,
    Db48,
}

impl MbSlope {
    pub const ALL: [MbSlope; 4] = [MbSlope::Db6, MbSlope::Db12, MbSlope::Db24, MbSlope::Db48];

    pub fn name(self) -> &'static str {
        match self {
            MbSlope::Db6 => "6 dB/oct",
            MbSlope::Db12 => "12 dB/oct",
            MbSlope::Db24 => "24 dB/oct",
            MbSlope::Db48 => "48 dB/oct",
        }
    }

    /// The order of each edge's low and high pass.
    pub fn order(self) -> usize {
        match self {
            MbSlope::Db6 => 1,
            MbSlope::Db12 => 2,
            MbSlope::Db24 => 4,
            MbSlope::Db48 => 8,
        }
    }
}

/// How many times faster than the sample rate an effect works, to catch what lies between and
/// keep what it adds above the top from folding back down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Oversampling {
    #[default]
    Off,
    X2,
    X4,
    X8,
    X16,
    X32,
}

impl Oversampling {
    pub const ALL: [Oversampling; 6] = [Oversampling::Off, Oversampling::X2, Oversampling::X4, Oversampling::X8, Oversampling::X16, Oversampling::X32];

    pub fn factor(self) -> usize {
        1 << self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Oversampling::Off => "No oversampling",
            Oversampling::X2 => "2x oversampling",
            Oversampling::X4 => "4x oversampling",
            Oversampling::X8 => "8x oversampling",
            Oversampling::X16 => "16x oversampling",
            Oversampling::X32 => "32x oversampling",
        }
    }
}

pub const EQ_BANDS: usize = 24;

/// A parametric EQ of up to 24 bands, each any shape, slope and stereo placement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Eq {
    #[serde(with = "placed")]
    #[schemars(with = "Vec<placed::Placed<EqBand>>")]
    pub bands: [EqBand; EQ_BANDS],
    #[serde(default)]
    pub output_db: f32,
    /// Turn the output down by about as much as the bands lift it on average.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_gain: bool,
    #[serde(default)]
    pub phase: EqPhase,
    /// The length of the linear phase filters.
    #[serde(default)]
    pub resolution: Resolution,
    #[serde(default)]
    pub character: Character,
    #[serde(default)]
    pub input_db: f32,
    /// Every band's gain times this: 0 flat, 1 as set, 2 twice as far.
    #[serde(default = "one")]
    pub gain_scale: f32,
    /// Turn the output's polarity over.
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// The output's balance, -1 left to 1 right.
    #[serde(default)]
    pub pan: f32,
}

impl Default for Eq {
    fn default() -> Self {
        Eq {
            bands: [EqBand::default(); EQ_BANDS],
            output_db: 0.0,
            auto_gain: false,
            phase: EqPhase::ZeroLatency,
            resolution: Resolution::Medium,
            character: Character::Clean,
            input_db: 0.0,
            gain_scale: 1.0,
            invert: false,
            pan: 0.0,
        }
    }
}

/// The two halves a band splits into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitInto {
    LeftRight,
    MidSide,
}

impl Eq {
    /// The EQ as it plays: each band's gain and range scaled by the gain scale.
    pub fn scaled(&self) -> Eq {
        let mut e = *self;
        if (self.gain_scale - 1.0).abs() > 1e-6 {
            for b in &mut e.bands {
                b.gain_db *= self.gain_scale;
                b.range_db *= self.gain_scale;
            }
        }
        e
    }

    /// Turn band `i` into two, one on each side of `into`, the second in the first free slot.
    pub fn split(&mut self, i: usize, into: SplitInto) -> Option<usize> {
        let b = *self.bands.get(i).filter(|b| b.used)?;
        let j = self.bands.iter().position(|b| !b.used)?;
        let (a, c) = match into {
            SplitInto::LeftRight => (Placement::Left, Placement::Right),
            SplitInto::MidSide => (Placement::Mid, Placement::Side),
        };
        self.bands[i].placement = a;
        self.bands[j] = EqBand { placement: c, solo: false, ..b };
        Some(j)
    }

    /// The band soloed to listen to, if any.
    pub fn soloed(&self) -> Option<usize> {
        self.bands.iter().position(|b| b.used && b.on && b.solo)
    }

    /// Whether any band listens to the sidechain key.
    pub fn keyed(&self) -> bool {
        self.bands.iter().any(|b| b.used && b.on && b.is_dynamic() && b.keyed)
    }

    /// Whether any band works frequency by frequency.
    pub fn spectral(&self) -> bool {
        self.bands.iter().any(|b| b.active() && b.is_spectral())
    }

    /// Place a band in the first free slot.
    pub fn add(&mut self, band: EqBand) -> Option<usize> {
        let i = self.bands.iter().position(|b| !b.used)?;
        self.bands[i] = EqBand { used: true, ..band };
        Some(i)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DynamicsMode {
    #[default]
    Compress,
    Expand,
}

impl DynamicsMode {
    pub const ALL: [DynamicsMode; 2] = [DynamicsMode::Compress, DynamicsMode::Expand];

    pub fn name(self) -> &'static str {
        match self {
            DynamicsMode::Compress => "Compress",
            DynamicsMode::Expand => "Expand",
        }
    }
}

/// One region of the multiband: dynamics applied to the frequencies between `low` and `high`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DynBand {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    pub mode: DynamicsMode,
    pub low: f32,
    pub high: f32,
    pub threshold_db: f32,
    pub ratio: f32,
    /// The most the gain may change: below 0 turns the band down, above 0 lifts it.
    pub range_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub gain_db: f32,
    /// Which part of the stereo signal the band works on.
    #[serde(default)]
    pub placement: Placement,
    /// Play only this band.
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// Listen to the slot's sidechain key, through the band's filters, instead of the input.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keyed: bool,
    /// How much the channels share the band's gain: 1 for both alike.
    #[serde(default = "one")]
    pub link: f32,
    /// Listen through its own filters, from `trigger_low` to `trigger_high`, instead of the band's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub free: bool,
    #[serde(default = "trigger_low")]
    pub trigger_low: f32,
    #[serde(default = "trigger_high")]
    pub trigger_high: f32,
}

fn trigger_low() -> f32 {
    100.0
}

fn trigger_high() -> f32 {
    400.0
}

impl Default for DynBand {
    fn default() -> Self {
        DynBand {
            used: false,
            on: true,
            mode: DynamicsMode::Compress,
            low: 100.0,
            high: 400.0,
            threshold_db: -24.0,
            ratio: 2.0,
            range_db: -12.0,
            attack_ms: 10.0,
            release_ms: 150.0,
            knee_db: 6.0,
            gain_db: 0.0,
            placement: Placement::Stereo,
            solo: false,
            keyed: false,
            link: 1.0,
            free: false,
            trigger_low: trigger_low(),
            trigger_high: trigger_high(),
        }
    }
}

impl Slot for DynBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

pub const MB_BANDS: usize = 6;

/// Dynamics in up to six frequency regions, with untouched gaps between them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Multiband {
    #[serde(with = "placed")]
    #[schemars(with = "Vec<placed::Placed<DynBand>>")]
    pub bands: [DynBand; MB_BANDS],
    #[serde(default)]
    pub output_db: f32,
    #[serde(default = "one")]
    pub mix: f32,
    /// How far ahead the bands hear the sound, so they can act before a peak.
    #[serde(default)]
    pub lookahead_ms: f32,
    #[serde(default)]
    pub phase: MbPhase,
    /// The length of the linear phase band filters.
    #[serde(default)]
    pub resolution: Resolution,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub slope: MbSlope,
    /// Runs the whole multiband at a higher rate, but for linear phase.
    #[serde(default)]
    pub oversampling: Oversampling,
}

fn one() -> f32 {
    1.0
}

impl Default for Multiband {
    fn default() -> Self {
        Multiband { bands: [DynBand::default(); MB_BANDS], output_db: 0.0, mix: 1.0, lookahead_ms: 0.0, phase: MbPhase::Crossover, resolution: Resolution::Medium, input_db: 0.0, slope: MbSlope::Db24, oversampling: Oversampling::Off }
    }
}

impl Multiband {
    /// Place a band an octave wide around `freq`, in the first free slot.
    pub fn add(&mut self, freq: f32) -> Option<usize> {
        let i = self.bands.iter().position(|b| !b.used)?;
        let half = std::f32::consts::SQRT_2;
        let (low, high) = ((freq / half).max(10.0), (freq * half).min(30_000.0));
        self.bands[i] = DynBand { used: true, low, high, trigger_low: low, trigger_high: high, ..DynBand::default() };
        Some(i)
    }

    /// The band soloed to listen to, if any.
    pub fn soloed(&self) -> Option<usize> {
        self.bands.iter().position(|b| b.used && b.on && b.solo)
    }

    pub fn keyed(&self) -> bool {
        self.bands.iter().any(|b| b.used && b.on && b.keyed)
    }
}

/// How a compressor's detector and timing behave, after the classic designs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompressorStyle {
    /// Peak detection, even timing: does what the knobs say.
    #[default]
    Clean,
    /// A little averaging and knee, for most things.
    Versatile,
    /// Averaged level and a slow, soft attack.
    Smooth,
    /// Lets the start of each hit through before clamping down.
    Punch,
    /// Lifts what is under the threshold instead of turning down what is over it.
    Upward,
    /// Three bands, each turned down above the threshold and lifted below it.
    ToTheMax,
    /// Feedback and a release that slows as it deepens, like a light and a photocell.
    OptoElectric,
    /// Feedback and a knee so wide the ratio grows with the level, like a valve.
    VariMu,
    /// Feedback from the output, as older hardware did.
    Classic,
    /// Releases slower the more it has compressed, like an optical cell.
    Opto,
    /// Smoothed level and a soft knee that follows the voice.
    Vocal,
    /// Averaged level and gentle timing for a whole mix.
    Mastering,
    /// Feedback with averaged level, to glue a group together.
    Bus,
    /// Release that lunges back, for audible pumping.
    Pumping,
}

impl CompressorStyle {
    pub const ALL: [CompressorStyle; 14] = [
        Self::Clean,
        Self::Versatile,
        Self::Smooth,
        Self::Punch,
        Self::Upward,
        Self::ToTheMax,
        Self::OptoElectric,
        Self::VariMu,
        Self::Classic,
        Self::Opto,
        Self::Vocal,
        Self::Mastering,
        Self::Bus,
        Self::Pumping,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Versatile => "Versatile",
            Self::Smooth => "Smooth",
            Self::Punch => "Punch",
            Self::Upward => "Upward",
            Self::ToTheMax => "To the max",
            Self::OptoElectric => "Opto electric",
            Self::VariMu => "Variable mu",
            Self::Classic => "Classic",
            Self::Opto => "Opto",
            Self::Vocal => "Vocal",
            Self::Mastering => "Mastering",
            Self::Bus => "Bus",
            Self::Pumping => "Pumping",
        }
    }

    /// Whether it lifts quiet parts: alone, or as well as turning loud ones down.
    pub fn lifts(self) -> bool {
        matches!(self, Self::Upward | Self::ToTheMax)
    }

    /// Whether it turns loud parts down.
    pub fn lowers(self) -> bool {
        self != Self::Upward
    }
}

/// How a gate opens and closes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateStyle {
    /// Even and exact: does what the knobs say.
    #[default]
    Clean,
    /// Fast and hard, with some hysteresis so it doesn't chatter.
    Classic,
    /// Averaged level and a gentle close, for voices.
    Vocal,
    /// Holds through a note's decay and lets it ring out slowly.
    Guitar,
    /// Lifts what is over the threshold instead of turning down what is under it.
    Upward,
    /// Turns down while what it hears is loud.
    Ducking,
}

impl GateStyle {
    pub const ALL: [GateStyle; 6] = [GateStyle::Clean, GateStyle::Classic, GateStyle::Vocal, GateStyle::Guitar, GateStyle::Upward, GateStyle::Ducking];

    pub fn name(self) -> &'static str {
        match self {
            GateStyle::Clean => "Clean",
            GateStyle::Classic => "Classic",
            GateStyle::Vocal => "Vocal",
            GateStyle::Guitar => "Guitar",
            GateStyle::Upward => "Upward",
            GateStyle::Ducking => "Ducking",
        }
    }
}

/// What a dynamics effect's detector hears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Its own sound, or the key's when one is picked.
    #[default]
    Sound,
    /// A pulse on every division of the beat, for pumping in time.
    Pulse,
    /// The notes that reach it, each as loud as it is hit.
    Notes,
}

impl Trigger {
    pub const ALL: [Trigger; 3] = [Trigger::Sound, Trigger::Pulse, Trigger::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Trigger::Sound => "Triggered by the sound",
            Trigger::Pulse => "Triggered by a pulse",
            Trigger::Notes => "Triggered by notes",
        }
    }
}

/// The shape of a side chain EQ band.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SideShape {
    #[default]
    Bell,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
}

impl SideShape {
    pub const ALL: [SideShape; 5] = [SideShape::Bell, SideShape::LowShelf, SideShape::HighShelf, SideShape::LowCut, SideShape::HighCut];

    pub fn name(self) -> &'static str {
        match self {
            SideShape::Bell => "Bell",
            SideShape::LowShelf => "Low shelf",
            SideShape::HighShelf => "High shelf",
            SideShape::LowCut => "Low cut",
            SideShape::HighCut => "High cut",
        }
    }
}

/// One band of the EQ on what a detector hears.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SideBand {
    pub used: bool,
    pub shape: SideShape,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

pub const SIDE_BANDS: usize = 6;

/// Where each side chain band starts when added.
pub const SIDE_STARTS: [(SideShape, f32); SIDE_BANDS] = [(SideShape::LowCut, 100.0), (SideShape::Bell, 300.0), (SideShape::Bell, 1000.0), (SideShape::Bell, 3000.0), (SideShape::HighShelf, 8000.0), (SideShape::HighCut, 15_000.0)];

/// What a dynamics effect listens to: its trigger, an EQ on it, and audition.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SideChain {
    #[serde(default)]
    pub trigger: Trigger,
    /// Beats between pulses.
    #[serde(default = "quarter")]
    pub pulse: f32,
    #[serde(default = "side_bands")]
    pub eq: [SideBand; SIDE_BANDS],
    /// Play what the detector hears instead of the effect.
    #[serde(default, skip_serializing_if = "is_false")]
    pub audition: bool,
}

/// The pulse lengths offered, in beats.
pub const PULSES: [f32; 7] = [0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 1.0 / 3.0];

pub fn pulse_name(beats: f32) -> &'static str {
    match beats {
        b if (b - 0.125).abs() < 1e-4 => "1/32",
        b if (b - 0.25).abs() < 1e-4 => "1/16",
        b if (b - 0.5).abs() < 1e-4 => "1/8",
        b if (b - 1.0).abs() < 1e-4 => "1/4",
        b if (b - 2.0).abs() < 1e-4 => "1/2",
        b if (b - 4.0).abs() < 1e-4 => "1 bar",
        _ => "1/8 triplet",
    }
}

fn quarter() -> f32 {
    1.0
}

fn side_bands() -> [SideBand; SIDE_BANDS] {
    SIDE_STARTS.map(|(shape, freq)| SideBand { used: false, shape, freq, gain_db: 0.0, q: 0.71 })
}

impl Default for SideChain {
    fn default() -> Self {
        SideChain { trigger: Trigger::Sound, pulse: quarter(), eq: side_bands(), audition: false }
    }
}

/// The dials of a side chain EQ: each band's frequency, gain and Q, starting where it starts.
fn side_params() -> impl Iterator<Item = Param> {
    (0..SIDE_BANDS).flat_map(|b| {
        let start = [SIDE_STARTS[b].1, 0.0, 0.71];
        EQ_BAND.iter().zip(start).map(move |(p, default)| Param { name: Box::leak(format!("Side band {} {}", b + 1, p.name).into_boxed_str()), default, ..*p })
    })
}

impl SideChain {
    /// Side chain dial `k`, counted from its first.
    fn field(&mut self, k: usize) -> Option<&mut f32> {
        let b = self.eq.get_mut(k / 3)?;
        [&mut b.freq, &mut b.gain_db, &mut b.q].into_iter().nth(k % 3)
    }

    /// Use the first free band, returning it.
    pub fn add(&mut self) -> Option<usize> {
        let i = self.eq.iter().position(|b| !b.used)?;
        self.eq[i].used = true;
        Some(i)
    }
}

/// Colour a compressor adds, driven before or after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompCharacter {
    #[default]
    Off,
    /// Even, warm harmonics.
    Tube,
    /// Odd, harder harmonics, uneven between the halves of the wave.
    Diode,
    /// Harmonics from the top end only.
    Bright,
}

impl CompCharacter {
    pub const ALL: [CompCharacter; 4] = [CompCharacter::Off, CompCharacter::Tube, CompCharacter::Diode, CompCharacter::Bright];

    pub fn name(self) -> &'static str {
        match self {
            CompCharacter::Off => "No character",
            CompCharacter::Tube => "Tube",
            CompCharacter::Diode => "Diode",
            CompCharacter::Bright => "Bright",
        }
    }
}

/// How a limiter shapes its gain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimiterStyle {
    /// Smooth gain that adapts its release to the material.
    #[default]
    Transparent,
    /// Lets transients through a little longer before catching them.
    Punchy,
    /// Releases quickly after short peaks to keep the movement.
    Dynamic,
    /// Fast release and a soft clip before the limiter, for loudness.
    Aggressive,
    /// Slow release with no overshoot.
    Safe,
    /// Between transparent and punchy, for anything.
    Allround,
    /// Catches transients and holds the body in two stages, so it can go loud and stay clean.
    Modern,
    /// Gentle and slow, to glue a group together.
    Bus,
}

impl LimiterStyle {
    pub const ALL: [LimiterStyle; 8] = [Self::Transparent, Self::Punchy, Self::Dynamic, Self::Allround, Self::Modern, Self::Bus, Self::Aggressive, Self::Safe];

    pub fn name(self) -> &'static str {
        match self {
            Self::Transparent => "Transparent",
            Self::Punchy => "Punchy",
            Self::Dynamic => "Dynamic",
            Self::Aggressive => "Aggressive",
            Self::Safe => "Safe",
            Self::Allround => "Allround",
            Self::Modern => "Modern",
            Self::Bus => "Bus",
        }
    }
}

/// How dither noise is shaped: flat, or pushed up where the ear hears least.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shaping {
    #[default]
    Basic,
    /// Error feedback that tilts the noise up toward the top.
    Optimised,
    /// Error feedback that follows the ear's curve, quietest in the middle.
    Weighted,
}

impl Shaping {
    pub const ALL: [Shaping; 3] = [Shaping::Basic, Shaping::Optimised, Shaping::Weighted];

    pub fn name(self) -> &'static str {
        match self {
            Shaping::Basic => "Basic noise shaping",
            Shaping::Optimised => "Optimised noise shaping",
            Shaping::Weighted => "Weighted noise shaping",
        }
    }
}

/// A loudness to aim the limiter's output at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoudnessTarget {
    #[default]
    Off,
    Streaming,
    Apple,
    Broadcast,
    Atsc,
    Club,
}

impl LoudnessTarget {
    pub const ALL: [LoudnessTarget; 6] = [LoudnessTarget::Off, LoudnessTarget::Streaming, LoudnessTarget::Apple, LoudnessTarget::Broadcast, LoudnessTarget::Atsc, LoudnessTarget::Club];

    pub fn name(self) -> &'static str {
        match self {
            LoudnessTarget::Off => "No loudness target",
            LoudnessTarget::Streaming => "Streaming, −14 LUFS",
            LoudnessTarget::Apple => "Apple Music, −16 LUFS",
            LoudnessTarget::Broadcast => "EBU R128, −23 LUFS",
            LoudnessTarget::Atsc => "ATSC A/85, −24 LUFS",
            LoudnessTarget::Club => "Club, −9 LUFS",
        }
    }

    /// The integrated loudness aimed at, in LUFS.
    pub fn lufs(self) -> Option<f32> {
        match self {
            LoudnessTarget::Off => None,
            LoudnessTarget::Streaming => Some(-14.0),
            LoudnessTarget::Apple => Some(-16.0),
            LoudnessTarget::Broadcast => Some(-23.0),
            LoudnessTarget::Atsc => Some(-24.0),
            LoudnessTarget::Club => Some(-9.0),
        }
    }
}

/// Triangular dither for the limiter's output, at a bit depth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Dither {
    #[default]
    Off,
    Bits24,
    Bits22,
    Bits20,
    Bits18,
    Bits16,
}

impl Dither {
    pub const ALL: [Dither; 6] = [Dither::Off, Dither::Bits24, Dither::Bits22, Dither::Bits20, Dither::Bits18, Dither::Bits16];

    pub fn name(self) -> &'static str {
        match self {
            Dither::Off => "No dither",
            Dither::Bits24 => "Dither to 24 bits",
            Dither::Bits22 => "Dither to 22 bits",
            Dither::Bits20 => "Dither to 20 bits",
            Dither::Bits18 => "Dither to 18 bits",
            Dither::Bits16 => "Dither to 16 bits",
        }
    }

    pub fn bits(self) -> Option<u32> {
        match self {
            Dither::Off => None,
            Dither::Bits24 => Some(24),
            Dither::Bits22 => Some(22),
            Dither::Bits20 => Some(20),
            Dither::Bits18 => Some(18),
            Dither::Bits16 => Some(16),
        }
    }
}

/// What a de-esser listens for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeEssMode {
    /// One voice: compares the band with the rest of the voice, so loud and quiet words are
    /// treated alike.
    #[default]
    Voice,
    /// Anything: the band's own level against the threshold.
    Allround,
}

impl DeEssMode {
    pub const ALL: [DeEssMode; 2] = [DeEssMode::Voice, DeEssMode::Allround];

    pub fn name(self) -> &'static str {
        match self {
            DeEssMode::Voice => "Voice",
            DeEssMode::Allround => "Allround",
        }
    }
}

/// What a de-esser turns down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeEssBand {
    /// Only the band it listens to.
    #[default]
    Split,
    /// The whole signal.
    Wide,
}

impl DeEssBand {
    pub const ALL: [DeEssBand; 2] = [DeEssBand::Split, DeEssBand::Wide];

    pub fn name(self) -> &'static str {
        match self {
            DeEssBand::Split => "Split band",
            DeEssBand::Wide => "Wide band",
        }
    }
}

/// Sibilance control: turns down a band of high frequencies when it gets loud.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeEsser {
    pub threshold_db: f32,
    /// The most it turns down, in dB.
    pub range_db: f32,
    /// The band it listens to and works on.
    pub low_hz: f32,
    pub high_hz: f32,
    #[serde(default)]
    pub lookahead_ms: f32,
    /// How much the channels share one gain: 1 for both alike.
    #[serde(default = "one")]
    pub link: f32,
    #[serde(default)]
    pub placement: Channels,
    pub release_ms: f32,
    #[serde(default)]
    pub mode: DeEssMode,
    #[serde(default)]
    pub band: DeEssBand,
    /// Play only what it takes out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub listen: bool,
    /// Play what the detector hears.
    #[serde(default, skip_serializing_if = "is_false")]
    pub audition: bool,
    #[serde(default)]
    pub oversampling: Oversampling,
}

impl Default for DeEsser {
    fn default() -> Self {
        DeEsser { threshold_db: -24.0, range_db: 12.0, low_hz: 5500.0, high_hz: 16_000.0, lookahead_ms: 5.0, link: 1.0, placement: Channels::Stereo, release_ms: 60.0, mode: DeEssMode::Voice, band: DeEssBand::Split, listen: false, audition: false, oversampling: Oversampling::Off }
    }
}

fn off_low() -> f32 {
    10.0
}

fn off_high() -> f32 {
    30_000.0
}

fn full_range() -> f32 {
    60.0
}

fn gate_ratio() -> f32 {
    100.0
}

fn limiter_lookahead() -> f32 {
    1.5
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
    #[serde(default)]
    pub style: CompressorStyle,
    /// The most it turns down, in dB.
    #[serde(default = "full_range")]
    pub range_db: f32,
    /// How long it holds its gain before releasing.
    #[serde(default)]
    pub hold_ms: f32,
    #[serde(default)]
    pub lookahead_ms: f32,
    /// Release faster after short peaks and slower after long ones.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_release: bool,
    /// Low cut on what the detector hears, so bass doesn't drive it.
    #[serde(default = "off_low")]
    pub key_low: f32,
    /// High cut on what the detector hears.
    #[serde(default = "off_high")]
    pub key_high: f32,
    /// How much the channels share one gain: 1 for both alike.
    #[serde(default = "one")]
    pub link: f32,
    /// Compress the whole stereo signal, one channel, or its mid or side, each by itself or
    /// by the other.
    #[serde(default)]
    pub placement: Channels,
    /// Dry and compressed together: 1 for all compressed.
    #[serde(default = "one")]
    pub mix: f32,
    /// Lift the output by about as much as it turns down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_gain: bool,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub character: CompCharacter,
    /// How hard the character is driven.
    #[serde(default = "six")]
    pub drive_db: f32,
    /// Colour after compressing rather than before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub character_after: bool,
    /// Move the threshold with the input's long term level, so it compresses about as much
    /// when the level changes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_threshold: bool,
    /// The dry signal added back at its own level, parallel compression in one knob. The
    /// bottom of its range is off.
    #[serde(default = "dry_off")]
    pub dry_db: f32,
    /// Runs the character at a higher rate, so its harmonics don't fold back.
    #[serde(default)]
    pub oversampling: Oversampling,
    #[serde(default)]
    pub side: SideChain,
}

fn six() -> f32 {
    6.0
}

/// The bottom of the dry level's range, where it's off.
pub const DRY_OFF: f32 = -60.0;

fn dry_off() -> f32 {
    DRY_OFF
}

impl Default for Compressor {
    fn default() -> Self {
        Compressor {
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            knee_db: 6.0,
            makeup_db: 0.0,
            style: CompressorStyle::Clean,
            range_db: full_range(),
            hold_ms: 0.0,
            lookahead_ms: 0.0,
            auto_release: false,
            key_low: off_low(),
            key_high: off_high(),
            link: 1.0,
            placement: Channels::Stereo,
            mix: 1.0,
            auto_gain: false,
            input_db: 0.0,
            character: CompCharacter::Off,
            drive_db: six(),
            character_after: false,
            auto_threshold: false,
            dry_db: DRY_OFF,
            oversampling: Oversampling::Off,
            side: SideChain::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Gate {
    pub threshold_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub range_db: f32,
    /// How steeply it turns down below the threshold: 100 shuts like a gate, lower expands.
    #[serde(default = "gate_ratio")]
    pub ratio: f32,
    #[serde(default)]
    pub knee_db: f32,
    /// How far under the threshold it must fall before closing again, so it doesn't chatter.
    #[serde(default)]
    pub hysteresis_db: f32,
    #[serde(default)]
    pub lookahead_ms: f32,
    #[serde(default = "off_low")]
    pub key_low: f32,
    #[serde(default = "off_high")]
    pub key_high: f32,
    #[serde(default)]
    pub style: GateStyle,
    #[serde(default = "one")]
    pub mix: f32,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub output_db: f32,
    /// How much the channels share one gain: 1 for both alike.
    #[serde(default = "one")]
    pub link: f32,
    #[serde(default)]
    pub placement: Channels,
    #[serde(default)]
    pub side: SideChain,
    /// Applies the gain at a higher rate, so fast opening doesn't fold back.
    #[serde(default)]
    pub oversampling: Oversampling,
}

impl Default for Gate {
    fn default() -> Self {
        Gate {
            threshold_db: -45.0,
            attack_ms: 1.0,
            hold_ms: 30.0,
            release_ms: 120.0,
            range_db: -80.0,
            ratio: gate_ratio(),
            knee_db: 0.0,
            hysteresis_db: 0.0,
            lookahead_ms: 0.0,
            key_low: off_low(),
            key_high: off_high(),
            style: GateStyle::Clean,
            mix: 1.0,
            input_db: 0.0,
            output_db: 0.0,
            link: 1.0,
            placement: Channels::Stereo,
            side: SideChain::default(),
            oversampling: Oversampling::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Limiter {
    pub gain_db: f32,
    pub ceiling_db: f32,
    pub release_ms: f32,
    #[serde(default)]
    pub style: LimiterStyle,
    /// How long the gain takes to come down ahead of a peak, within the look-ahead.
    #[serde(default)]
    pub attack_ms: f32,
    #[serde(default = "limiter_lookahead")]
    pub lookahead_ms: f32,
    /// How much the channels share the gain that catches a peak: 1 for both alike.
    #[serde(default = "one")]
    pub link: f32,
    /// How much the channels share the gain as it comes back up.
    #[serde(default = "one")]
    pub release_link: f32,
    /// Catch the peaks between samples too, so the converted sound stays under the ceiling.
    #[serde(default, skip_serializing_if = "is_false")]
    pub true_peak: bool,
    #[serde(default)]
    pub dither: Dither,
    #[serde(default)]
    pub shaping: Shaping,
    #[serde(default)]
    pub oversampling: Oversampling,
    /// Take out any offset from zero before limiting.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dc_filter: bool,
    /// Turn the output back down by the gain, to hear the limiting at the same loudness.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unity: bool,
    /// Play only what it takes away.
    #[serde(default, skip_serializing_if = "is_false")]
    pub audition: bool,
    #[serde(default)]
    pub target: LoudnessTarget,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter {
            gain_db: 0.0,
            ceiling_db: -0.3,
            release_ms: 60.0,
            style: LimiterStyle::Transparent,
            attack_ms: 0.0,
            lookahead_ms: limiter_lookahead(),
            link: 1.0,
            release_link: 1.0,
            true_peak: false,
            dither: Dither::Off,
            shaping: Shaping::Basic,
            oversampling: Oversampling::Off,
            dc_filter: false,
            unity: false,
            audition: false,
            target: LoudnessTarget::Off,
        }
    }
}

pub const SAT_BANDS: usize = 6;

/// How a saturation band bends its sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SatStyle {
    Gentle,
    /// A smooth, even curve, the same on both sides.
    #[default]
    Smooth,
    Heavy,
    HardClip,
    CleanTube,
    WarmTube,
    HotTube,
    LightTape,
    Tape,
    HeavyTape,
    Transformer,
    DrivenTransformer,
    CleanAmp,
    Amp,
    LeadAmp,
    Smudge,
    Breakdown,
    Foldback,
    Rectify,
    Destroy,
    BitCrush,
    Decimate,
}

/// The kinds of saturation styles come in, each from subtle to extreme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SatFamily {
    Saturation,
    Tube,
    Tape,
    Transformer,
    Amp,
    Effects,
}

impl SatFamily {
    pub const ALL: [SatFamily; 6] = [SatFamily::Saturation, SatFamily::Tube, SatFamily::Tape, SatFamily::Transformer, SatFamily::Amp, SatFamily::Effects];

    pub fn name(self) -> &'static str {
        match self {
            SatFamily::Saturation => "Saturation",
            SatFamily::Tube => "Tube",
            SatFamily::Tape => "Tape",
            SatFamily::Transformer => "Transformer",
            SatFamily::Amp => "Amp",
            SatFamily::Effects => "Effects",
        }
    }

    /// Its styles, mildest first.
    pub fn styles(self) -> &'static [SatStyle] {
        use SatStyle::*;
        match self {
            SatFamily::Saturation => &[Gentle, Smooth, Heavy, HardClip],
            SatFamily::Tube => &[CleanTube, WarmTube, HotTube],
            SatFamily::Tape => &[LightTape, Tape, HeavyTape],
            SatFamily::Transformer => &[Transformer, DrivenTransformer],
            SatFamily::Amp => &[CleanAmp, Amp, LeadAmp],
            SatFamily::Effects => &[Smudge, Breakdown, Foldback, Rectify, Destroy, BitCrush, Decimate],
        }
    }
}

impl SatStyle {
    pub const ALL: [SatStyle; 22] = [
        SatStyle::Gentle,
        SatStyle::Smooth,
        SatStyle::Heavy,
        SatStyle::HardClip,
        SatStyle::CleanTube,
        SatStyle::WarmTube,
        SatStyle::HotTube,
        SatStyle::LightTape,
        SatStyle::Tape,
        SatStyle::HeavyTape,
        SatStyle::Transformer,
        SatStyle::DrivenTransformer,
        SatStyle::CleanAmp,
        SatStyle::Amp,
        SatStyle::LeadAmp,
        SatStyle::Smudge,
        SatStyle::Breakdown,
        SatStyle::Foldback,
        SatStyle::Rectify,
        SatStyle::Destroy,
        SatStyle::BitCrush,
        SatStyle::Decimate,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SatStyle::Gentle => "Gentle",
            SatStyle::Smooth => "Smooth",
            SatStyle::Heavy => "Heavy",
            SatStyle::HardClip => "Hard clip",
            SatStyle::CleanTube => "Clean tube",
            SatStyle::WarmTube => "Warm tube",
            SatStyle::HotTube => "Hot tube",
            SatStyle::LightTape => "Light tape",
            SatStyle::Tape => "Tape",
            SatStyle::HeavyTape => "Heavy tape",
            SatStyle::Transformer => "Transformer",
            SatStyle::DrivenTransformer => "Driven transformer",
            SatStyle::CleanAmp => "Clean amp",
            SatStyle::Amp => "Crunch amp",
            SatStyle::LeadAmp => "Lead amp",
            SatStyle::Smudge => "Smudge",
            SatStyle::Breakdown => "Breakdown",
            SatStyle::Foldback => "Foldback",
            SatStyle::Rectify => "Rectify",
            SatStyle::Destroy => "Destroy",
            SatStyle::BitCrush => "Bit crush",
            SatStyle::Decimate => "Decimate",
        }
    }

    pub fn family(self) -> SatFamily {
        SatFamily::ALL.into_iter().find(|f| f.styles().contains(&self)).unwrap_or(SatFamily::Saturation)
    }
}

/// One band of the saturation: the part of the sound from its low edge up to the next band's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SatBand {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    #[serde(default)]
    pub style: SatStyle,
    /// Where the band starts. The lowest band reaches to the bottom whatever this says.
    pub low: f32,
    /// Added to the saturation's own drive.
    pub drive_db: f32,
    /// Below 0 turns the band's loud parts down as it saturates, squashing it; above 0 turns
    /// its quiet parts down, widening it.
    #[serde(default)]
    pub dynamics: f32,
    /// Below 0 darker, above brighter.
    #[serde(default)]
    pub tone: f32,
    #[serde(default = "one")]
    pub mix: f32,
    #[serde(default)]
    pub level_db: f32,
    #[serde(default)]
    pub placement: Placement,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// How much of the band's output goes back into it, through a band pass at
    /// `feedback_freq`, so it rings there.
    #[serde(default)]
    pub feedback: f32,
    #[serde(default = "thousand")]
    pub feedback_freq: f32,
}

fn thousand() -> f32 {
    1000.0
}

impl Default for SatBand {
    fn default() -> Self {
        SatBand {
            used: false,
            on: true,
            style: SatStyle::Smooth,
            low: 10.0,
            drive_db: 0.0,
            dynamics: 0.0,
            tone: 0.0,
            mix: 1.0,
            level_db: 0.0,
            placement: Placement::Stereo,
            solo: false,
            feedback: 0.0,
            feedback_freq: 1000.0,
        }
    }
}

/// Which pair of channels the saturation bends apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SatChannels {
    #[default]
    Stereo,
    MidSide,
}

impl SatChannels {
    pub const ALL: [SatChannels; 2] = [SatChannels::Stereo, SatChannels::MidSide];

    pub fn name(self) -> &'static str {
        match self {
            SatChannels::Stereo => "Left and right",
            SatChannels::MidSide => "Mid and side",
        }
    }
}

impl Slot for SatBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

fn first_band() -> [SatBand; SAT_BANDS] {
    let mut bands = [SatBand::default(); SAT_BANDS];
    bands[0].used = true;
    bands
}

/// Multiband saturation: up to six bands split by crossovers, each with its own style, drive,
/// dynamics, tone, mix and level, then a tilt and mix for the whole. A saturation saved before
/// it had bands loads as one smooth band and sounds the same.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Saturation {
    pub drive_db: f32,
    /// Tilt after the drive: below 0.5 darker, above brighter.
    pub tone: f32,
    pub mix: f32,
    pub output_db: f32,
    #[serde(default)]
    pub input_db: f32,
    #[serde(with = "placed", default = "first_band")]
    #[schemars(with = "Vec<placed::Placed<SatBand>>")]
    pub bands: [SatBand; SAT_BANDS],
    #[serde(default)]
    pub oversampling: Oversampling,
    /// How steeply the bands' edges fall away.
    #[serde(default)]
    pub slope: MbSlope,
    #[serde(default)]
    pub channels: SatChannels,
    /// Moves up to 12 dB of drive from the first channel (left or mid) to the second (right
    /// or side), or back when below 0.
    #[serde(default)]
    pub balance: f32,
    /// Split the bands with linear phase filters, at the cost of some delay.
    #[serde(default, skip_serializing_if = "is_false")]
    pub linear: bool,
}

impl Default for Saturation {
    fn default() -> Self {
        Saturation {
            drive_db: 9.0,
            tone: 0.5,
            mix: 1.0,
            output_db: 0.0,
            input_db: 0.0,
            bands: first_band(),
            oversampling: Oversampling::Off,
            slope: MbSlope::Db24,
            channels: SatChannels::Stereo,
            balance: 0.0,
            linear: false,
        }
    }
}

impl Saturation {
    /// The bands in play, low to high: each one's index and the edges of its part of the sound,
    /// the lowest starting at 0 Hz and the highest ending at infinity.
    pub fn spans(&self) -> ([(usize, f32, f32); SAT_BANDS], usize) {
        let mut out = [(0, 0.0, f32::INFINITY); SAT_BANDS];
        let mut n = 0;
        for (i, b) in self.bands.iter().enumerate().filter(|(_, b)| b.used) {
            out[n] = (i, b.low, f32::INFINITY);
            n += 1;
        }
        out[..n].sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for k in 0..n {
            if k == 0 {
                out[k].1 = 0.0;
            }
            out[k].2 = if k + 1 < n { out[k + 1].1 } else { f32::INFINITY };
        }
        (out, n)
    }

    /// The band whose part of the sound holds `freq`.
    pub fn band_at(&self, freq: f32) -> Option<usize> {
        let (spans, n) = self.spans();
        spans[..n].iter().find(|s| freq >= s.1 && freq < s.2).map(|s| s.0)
    }

    /// Split the band holding `freq` there, the new upper part starting as a copy of it.
    pub fn add(&mut self, freq: f32) -> Option<usize> {
        let free = self.bands.iter().position(|b| !b.used)?;
        let owner = self.band_at(freq)?;
        self.bands[free] = SatBand { low: freq.clamp(20.0, 20_000.0), solo: false, ..self.bands[owner] };
        Some(free)
    }

    /// Remove a band, its part going to the band below, or above for the lowest. The last band
    /// stays.
    pub fn remove(&mut self, i: usize) {
        let (spans, n) = self.spans();
        if n <= 1 || !self.bands[i].used {
            return;
        }
        if spans[0].0 == i {
            let next = spans[1].0;
            self.bands[next].low = self.bands[i].low;
        }
        self.bands[i] = SatBand::default();
    }

    pub fn soloed(&self) -> Option<usize> {
        self.bands.iter().position(|b| b.used && b.on && b.solo)
    }
}

/// Convolution: the sound through a recorded space's impulse response, the audio file on its
/// effect slot, with predelay, cuts and width on what it adds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Convolution {
    pub mix: f32,
    pub predelay_ms: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    /// How wide the added sound is: 0 mono, 1 as recorded, 2 wider.
    pub width: f32,
    pub output_db: f32,
    #[serde(default)]
    pub input_db: f32,
}

impl Default for Convolution {
    fn default() -> Self {
        Convolution { mix: 0.3, predelay_ms: 0.0, low_cut: 20.0, high_cut: 20_000.0, width: 1.0, output_db: 0.0, input_db: 0.0 }
    }
}

impl Convolution {
    fn field(&mut self, i: usize) -> Option<&mut f32> {
        [&mut self.mix, &mut self.predelay_ms, &mut self.low_cut, &mut self.high_cut, &mut self.width, &mut self.output_db, &mut self.input_db].into_iter().nth(i)
    }
}

const CONVOLUTION: [Param; 7] = [
    p("Mix", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Predelay", 0.0, 500.0, 0.0, Unit::Ms, false),
    p("Low cut", 20.0, 2000.0, 20.0, Unit::Hz, true),
    p("High cut", 1000.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Output", -24.0, 12.0, 0.0, Unit::Db, false),
    p("Input", -36.0, 36.0, 0.0, Unit::Db, false),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[allow(clippy::large_enum_variant)]
pub enum Builtin {
    Eq(Eq),
    Multiband(Multiband),
    Compressor(Compressor),
    Gate(Gate),
    Delay(Delay),
    Reverb(Reverb),
    Convolution(Convolution),
    Limiter(Limiter),
    Saturation(Saturation),
    DeEsser(DeEsser),
    Chorus(Chorus),
    Flanger(Flanger),
    Phaser(Phaser),
    Shifter(Shifter),
    Dimension(Dimension),
    Filter(FilterFx),
    Utility(Utility),
}

const EQ_DYN: [Param; EQ_DYN_PARAMS] = [
    p("Threshold", -60.0, 0.0, -30.0, Unit::Db, false),
    p("Range", -24.0, 24.0, -6.0, Unit::Db, false),
    p("Attack", 0.1, 200.0, 5.0, Unit::Ms, true),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Trigger freq", 10.0, 30_000.0, 1000.0, Unit::Hz, true),
    p("Trigger Q", 0.025, 40.0, 1.0, Unit::Plain, true),
    p("Density", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Tilt", -6.0, 6.0, 0.0, Unit::Db, false),
];
const EQ_BAND: [Param; 3] = [p("Freq", 10.0, 30_000.0, 1000.0, Unit::Hz, true), p("Gain", -30.0, 30.0, 0.0, Unit::Db, false), p("Q", 0.025, 40.0, 1.0, Unit::Plain, true)];
const MB_BAND: [Param; 12] = [
    p("Low", 10.0, 30_000.0, 100.0, Unit::Hz, true),
    p("High", 10.0, 30_000.0, 400.0, Unit::Hz, true),
    p("Threshold", -60.0, 0.0, -24.0, Unit::Db, false),
    p("Ratio", 1.0, 100.0, 2.0, Unit::Ratio, true),
    p("Range", -48.0, 24.0, -12.0, Unit::Db, false),
    p("Attack", 0.1, 500.0, 10.0, Unit::Ms, true),
    p("Release", 5.0, 5000.0, 150.0, Unit::Ms, true),
    p("Knee", 0.0, 30.0, 6.0, Unit::Db, false),
    p("Gain", -30.0, 30.0, 0.0, Unit::Db, false),
    LINK,
    p("Trigger low", 10.0, 30_000.0, 100.0, Unit::Hz, true),
    p("Trigger high", 10.0, 30_000.0, 400.0, Unit::Hz, true),
];

/// Per band parameters named "Band 3 Freq" and so on, then the effect's own.
fn banded(bands: usize, each: &[Param], tail: &[Param]) -> Vec<Param> {
    let mut out: Vec<Param> = (0..bands).flat_map(|b| each.iter().map(move |p| Param { name: Box::leak(format!("Band {} {}", b + 1, p.name).into_boxed_str()), ..*p })).collect();
    out.extend_from_slice(tail);
    out
}

/// Parameters added after the first release go after the old ones, so saved automation keeps
/// pointing at the same parameter.
/// The compressor's dials, then each side chain band's frequency, gain and Q.
pub const COMPRESSOR_SIDE: usize = 16;
static COMPRESSOR: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = COMPRESSOR_BASE.to_vec();
    v.extend(side_params());
    v
});
/// The gate's dials, then its side chain bands'.
pub const GATE_SIDE: usize = 15;
static GATE: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = GATE_BASE.to_vec();
    v.extend(side_params());
    v
});
static EQ: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = banded(EQ_BANDS, &EQ_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false)]);
    v.extend(banded(EQ_BANDS, &EQ_DYN, &[INPUT, p("Gain scale", 0.0, 2.0, 1.0, Unit::Percent, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)]));
    v
});
static MULTIBAND: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| banded(MB_BANDS, &MB_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false), p("Mix", 0.0, 2.0, 1.0, Unit::Percent, false), LOOKAHEAD, INPUT]));

const INPUT: Param = p("Input", -36.0, 36.0, 0.0, Unit::Db, false);
const OUTPUT: Param = p("Output", -36.0, 36.0, 0.0, Unit::Db, false);

const LOOKAHEAD: Param = p("Lookahead", 0.0, 20.0, 0.0, Unit::Ms, false);
const KEY_LOW: Param = p("Key low cut", 10.0, 30_000.0, 10.0, Unit::Hz, true);
const KEY_HIGH: Param = p("Key high cut", 10.0, 30_000.0, 30_000.0, Unit::Hz, true);
const LINK: Param = p("Link", 0.0, 1.0, 1.0, Unit::Percent, false);
const MIX: Param = p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false);

const COMPRESSOR_BASE: [Param; 16] = [
    p("Threshold", -60.0, 0.0, -18.0, Unit::Db, false),
    p("Ratio", 1.0, 20.0, 4.0, Unit::Ratio, true),
    p("Attack", 0.005, 250.0, 10.0, Unit::Ms, true),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Knee", 0.0, 72.0, 6.0, Unit::Db, false),
    p("Makeup", 0.0, 24.0, 0.0, Unit::Db, false),
    p("Range", 0.0, 60.0, 60.0, Unit::Db, false),
    p("Hold", 0.0, 500.0, 0.0, Unit::Ms, false),
    LOOKAHEAD,
    KEY_LOW,
    KEY_HIGH,
    LINK,
    p("Mix", 0.0, 2.0, 1.0, Unit::Percent, false),
    INPUT,
    p("Drive", 0.0, 24.0, 6.0, Unit::Db, false),
    p("Dry", DRY_OFF, 12.0, DRY_OFF, Unit::Db, false),
];
const GATE_BASE: [Param; 15] = [
    p("Threshold", -80.0, 0.0, -45.0, Unit::Db, false),
    p("Attack", 0.05, 50.0, 1.0, Unit::Ms, true),
    p("Hold", 0.0, 500.0, 30.0, Unit::Ms, false),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Range", -80.0, 0.0, -80.0, Unit::Db, false),
    p("Ratio", 1.0, 100.0, 100.0, Unit::Ratio, true),
    p("Knee", 0.0, 24.0, 0.0, Unit::Db, false),
    p("Hysteresis", 0.0, 24.0, 0.0, Unit::Db, false),
    LOOKAHEAD,
    KEY_LOW,
    KEY_HIGH,
    MIX,
    INPUT,
    OUTPUT,
    LINK,
];
const LIMITER: [Param; 7] = [
    p("Gain", 0.0, 24.0, 0.0, Unit::Db, false),
    p("Ceiling", -24.0, 0.0, -0.3, Unit::Db, false),
    p("Release", 1.0, 1000.0, 60.0, Unit::Ms, true),
    p("Attack", 0.0, 10.0, 0.0, Unit::Ms, false),
    p("Lookahead", 0.1, 20.0, 1.5, Unit::Ms, true),
    p("Transient link", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Release link", 0.0, 1.0, 1.0, Unit::Percent, false),
];
const DE_ESSER: [Param; 7] = [
    p("Threshold", -60.0, 0.0, -24.0, Unit::Db, false),
    p("Range", 0.0, 24.0, 12.0, Unit::Db, false),
    p("Low", 1000.0, 20_000.0, 5500.0, Unit::Hz, true),
    p("High", 1000.0, 30_000.0, 16_000.0, Unit::Hz, true),
    p("Lookahead", 0.0, 15.0, 5.0, Unit::Ms, false),
    LINK,
    p("Release", 5.0, 500.0, 60.0, Unit::Ms, true),
];
pub const SAT_BAND_PARAMS: usize = 8;
const SAT_BAND: [Param; SAT_BAND_PARAMS] = [
    p("Drive", -12.0, 36.0, 0.0, Unit::Db, false),
    p("Dynamics", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Tone", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Level", -24.0, 24.0, 0.0, Unit::Db, false),
    p("Low", 10.0, 30_000.0, 10.0, Unit::Hz, true),
    p("Feedback", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Feedback freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true),
];
static SATURATION: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = vec![p("Drive", 0.0, 36.0, 9.0, Unit::Db, false), p("Tone", 0.0, 1.0, 0.5, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false), p("Output", -24.0, 12.0, 0.0, Unit::Db, false), INPUT];
    v.extend(banded(SAT_BANDS, &SAT_BAND, &[p("Balance", -1.0, 1.0, 0.0, Unit::Percent, false)]));
    v
});

impl Builtin {
    pub const KINDS: [&'static str; 17] = ["EQ", "Multiband", "Compressor", "Gate", "Delay", "Reverb", "Convolution", "Limiter", "Saturation", "De-esser", "Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Filter", "Utility"];

    /// A built-in by name from [`Builtin::KINDS`], at its defaults.
    pub fn new(kind: &str) -> Option<Builtin> {
        Some(match kind {
            "EQ" => Builtin::Eq(Eq::default()),
            "Multiband" => Builtin::Multiband(Multiband::default()),
            "Compressor" => Builtin::Compressor(Compressor::default()),
            "Gate" => Builtin::Gate(Gate::default()),
            "Delay" => Builtin::Delay(Delay::default()),
            "Reverb" => Builtin::Reverb(Reverb::default()),
            "Convolution" => Builtin::Convolution(Convolution::default()),
            "Limiter" => Builtin::Limiter(Limiter::default()),
            "Saturation" => Builtin::Saturation(Saturation::default()),
            "De-esser" => Builtin::DeEsser(DeEsser::default()),
            "Chorus" => Builtin::Chorus(Chorus::default()),
            "Flanger" => Builtin::Flanger(Flanger::default()),
            "Phaser" => Builtin::Phaser(Phaser::default()),
            "Frequency shifter" => Builtin::Shifter(Shifter::default()),
            "Dimension" => Builtin::Dimension(Dimension::default()),
            "Filter" => Builtin::Filter(FilterFx::default()),
            "Utility" => Builtin::Utility(Utility::default()),
            _ => return None,
        })
    }

    /// The gain in dB before the effect and the gain after it that the host applies, for the
    /// effects whose own processing doesn't.
    pub fn gains(&self) -> (f32, f32) {
        match self {
            Builtin::Eq(e) => (e.input_db, 0.0),
            Builtin::Multiband(m) => (m.input_db, 0.0),
            Builtin::Compressor(c) => (c.input_db, 0.0),
            Builtin::Gate(g) => (g.input_db, g.output_db),
            Builtin::Saturation(s) => (s.input_db, 0.0),
            Builtin::Delay(d) => (d.input_db, d.output_db),
            Builtin::Reverb(r) => (r.input_db, r.output_db),
            Builtin::Convolution(c) => (c.input_db, c.output_db),
            _ => (0.0, 0.0),
        }
    }

    /// Whether another track's sound can drive it, as a sidechain.
    /// What its detector hears, for the effects with a side chain.
    pub fn side(&self) -> Option<&SideChain> {
        match self {
            Builtin::Compressor(c) => Some(&c.side),
            Builtin::Gate(g) => Some(&g.side),
            _ => None,
        }
    }

    pub fn side_mut(&mut self) -> Option<&mut SideChain> {
        match self {
            Builtin::Compressor(c) => Some(&mut c.side),
            Builtin::Gate(g) => Some(&mut g.side),
            _ => None,
        }
    }

    /// The index of its first side chain dial.
    pub fn side_params(&self) -> Option<usize> {
        match self {
            Builtin::Compressor(_) => Some(COMPRESSOR_SIDE),
            Builtin::Gate(_) => Some(GATE_SIDE),
            _ => None,
        }
    }

    pub fn keyable(&self) -> bool {
        matches!(self, Builtin::Compressor(_) | Builtin::Gate(_) | Builtin::Eq(_) | Builtin::Multiband(_) | Builtin::Limiter(_) | Builtin::DeEsser(_))
    }

    /// What decides how long it delays its output: a change to this rebuilds the graph so
    /// the delay is compensated.
    pub fn latency_key(&self) -> (u32, u32) {
        (self.lookahead_ms().to_bits(), self.layout())
    }

    /// The modes that change how the running effect is built, which it can't switch between
    /// on the audio thread.
    pub fn layout(&self) -> u32 {
        match self {
            Builtin::Eq(e) => e.phase as u32 | (e.resolution as u32) << 2 | (e.spectral() as u32) << 5,
            Builtin::Multiband(m) => m.phase as u32 | (m.resolution as u32) << 2 | (m.oversampling as u32) << 6,
            Builtin::Limiter(l) => l.true_peak as u32 | (l.oversampling as u32) << 1,
            Builtin::Saturation(s) => s.oversampling as u32 | (s.linear as u32) << 3,
            Builtin::Gate(g) => g.oversampling as u32,
            Builtin::DeEsser(d) => d.oversampling as u32,
            _ => 0,
        }
    }

    /// How far ahead it hears the sound, which delays its output.
    pub fn lookahead_ms(&self) -> f32 {
        match self {
            Builtin::Compressor(c) => c.lookahead_ms,
            Builtin::Gate(g) => g.lookahead_ms,
            Builtin::Limiter(l) => l.lookahead_ms,
            Builtin::Multiband(m) => m.lookahead_ms,
            Builtin::DeEsser(d) => d.lookahead_ms,
            _ => 0.0,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Builtin::Eq(_) => "EQ",
            Builtin::Multiband(_) => "Multiband",
            Builtin::Compressor(_) => "Compressor",
            Builtin::Gate(_) => "Gate",
            Builtin::Delay(_) => "Delay",
            Builtin::Reverb(_) => "Reverb",
            Builtin::Convolution(_) => "Convolution",
            Builtin::Limiter(_) => "Limiter",
            Builtin::Saturation(_) => "Saturation",
            Builtin::DeEsser(_) => "De-esser",
            Builtin::Chorus(_) => "Chorus",
            Builtin::Flanger(_) => "Flanger",
            Builtin::Phaser(_) => "Phaser",
            Builtin::Shifter(_) => "Frequency shifter",
            Builtin::Dimension(_) => "Dimension",
            Builtin::Filter(_) => "Filter",
            Builtin::Utility(_) => "Utility",
        }
    }

    pub fn params(&self) -> &'static [Param] {
        match self {
            Builtin::Eq(_) => &EQ,
            Builtin::Multiband(_) => &MULTIBAND,
            Builtin::Compressor(_) => &COMPRESSOR,
            Builtin::Gate(_) => &GATE,
            Builtin::Delay(_) => &delay::PARAMS,
            Builtin::Reverb(_) => &reverb::PARAMS,
            Builtin::Convolution(_) => &CONVOLUTION,
            Builtin::Limiter(_) => &LIMITER,
            Builtin::Saturation(_) => &SATURATION,
            Builtin::DeEsser(_) => &DE_ESSER,
            Builtin::Chorus(_) => &motion::CHORUS,
            Builtin::Flanger(_) => &motion::FLANGER,
            Builtin::Phaser(_) => &motion::PHASER,
            Builtin::Shifter(_) => &motion::SHIFTER,
            Builtin::Dimension(_) => &motion::DIMENSION,
            Builtin::Filter(_) => &motion::FILTER,
            Builtin::Utility(_) => &motion::UTILITY,
        }
    }

    /// Parameter `i`'s field, without allocating, so the audio thread can automate it.
    fn field(&mut self, i: usize) -> Option<&mut f32> {
        match self {
            Builtin::Eq(e) => {
                let n = e.bands.len() * 3;
                if i < n {
                    let b = &mut e.bands[i / 3];
                    [&mut b.freq, &mut b.gain_db, &mut b.q].into_iter().nth(i % 3)
                } else if i == n {
                    Some(&mut e.output_db)
                } else if i - n - 1 < e.bands.len() * EQ_DYN_PARAMS {
                    let j = i - n - 1;
                    let b = &mut e.bands[j / EQ_DYN_PARAMS];
                    [&mut b.threshold_db, &mut b.range_db, &mut b.attack_ms, &mut b.release_ms, &mut b.trigger_freq, &mut b.trigger_q, &mut b.density, &mut b.tilt].into_iter().nth(j % EQ_DYN_PARAMS)
                } else {
                    [&mut e.input_db, &mut e.gain_scale, &mut e.pan].into_iter().nth(i - n - 1 - e.bands.len() * EQ_DYN_PARAMS)
                }
            }
            Builtin::Multiband(m) => {
                let each = MB_BAND.len();
                let n = m.bands.len() * each;
                if i < n {
                    let b = &mut m.bands[i / each];
                    [&mut b.low, &mut b.high, &mut b.threshold_db, &mut b.ratio, &mut b.range_db, &mut b.attack_ms, &mut b.release_ms, &mut b.knee_db, &mut b.gain_db, &mut b.link, &mut b.trigger_low, &mut b.trigger_high].into_iter().nth(i % each)
                } else {
                    [&mut m.output_db, &mut m.mix, &mut m.lookahead_ms, &mut m.input_db].into_iter().nth(i - n)
                }
            }
            Builtin::Compressor(c) => {
                if i >= COMPRESSOR_SIDE {
                    return c.side.field(i - COMPRESSOR_SIDE);
                }
                [
                &mut c.threshold_db,
                &mut c.ratio,
                &mut c.attack_ms,
                &mut c.release_ms,
                &mut c.knee_db,
                &mut c.makeup_db,
                &mut c.range_db,
                &mut c.hold_ms,
                &mut c.lookahead_ms,
                &mut c.key_low,
                &mut c.key_high,
                &mut c.link,
                &mut c.mix,
                &mut c.input_db,
                &mut c.drive_db,
                &mut c.dry_db,
            ]
            .into_iter()
            .nth(i)
            }
            Builtin::Gate(g) => {
                if i >= GATE_SIDE {
                    return g.side.field(i - GATE_SIDE);
                }
                [
                &mut g.threshold_db,
                &mut g.attack_ms,
                &mut g.hold_ms,
                &mut g.release_ms,
                &mut g.range_db,
                &mut g.ratio,
                &mut g.knee_db,
                &mut g.hysteresis_db,
                &mut g.lookahead_ms,
                &mut g.key_low,
                &mut g.key_high,
                &mut g.mix,
                &mut g.input_db,
                &mut g.output_db,
                &mut g.link,
            ]
            .into_iter()
            .nth(i)
            }
            Builtin::Delay(d) => d.field(i),
            Builtin::Reverb(r) => r.field(i),
            Builtin::Convolution(c) => c.field(i),
            Builtin::Limiter(l) => [&mut l.gain_db, &mut l.ceiling_db, &mut l.release_ms, &mut l.attack_ms, &mut l.lookahead_ms, &mut l.link, &mut l.release_link].into_iter().nth(i),
            Builtin::Saturation(s) => match i.checked_sub(5) {
                None => [&mut s.drive_db, &mut s.tone, &mut s.mix, &mut s.output_db, &mut s.input_db].into_iter().nth(i),
                Some(j) if j == SAT_BANDS * SAT_BAND_PARAMS => Some(&mut s.balance),
                Some(j) => {
                    let b = s.bands.get_mut(j / SAT_BAND_PARAMS)?;
                    [&mut b.drive_db, &mut b.dynamics, &mut b.tone, &mut b.mix, &mut b.level_db, &mut b.low, &mut b.feedback, &mut b.feedback_freq].into_iter().nth(j % SAT_BAND_PARAMS)
                }
            },
            Builtin::DeEsser(d) => [&mut d.threshold_db, &mut d.range_db, &mut d.low_hz, &mut d.high_hz, &mut d.lookahead_ms, &mut d.link, &mut d.release_ms].into_iter().nth(i),
            Builtin::Chorus(c) => c.field(i),
            Builtin::Flanger(f) => f.field(i),
            Builtin::Phaser(f) => f.field(i),
            Builtin::Shifter(f) => f.field(i),
            Builtin::Dimension(d) => d.field(i),
            Builtin::Filter(f) => f.field(i),
            Builtin::Utility(u) => u.field(i),
        }
    }

    pub fn get(&self, index: usize) -> Option<f32> {
        let mut b = *self;
        b.field(index).map(|v| *v)
    }

    /// Set parameter `index`, clamped to its range.
    pub fn set(&mut self, index: usize, value: f32) {
        let Some(param) = self.params().get(index).copied() else { return };
        if let Some(v) = self.field(index) {
            *v = value.clamp(param.min, param.max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_times_read_as_note_values() {
        assert_eq!([0.0625, 0.75, 1.0, 1.5, 4.0, 0.7].map(note_value), ["1/64", "3/16", "1/4", "3/8", "1/1", "0.700 beats"]);
    }

    #[test]
    fn every_builtin_lists_a_param_per_field_starting_at_its_default() {
        for kind in Builtin::KINDS {
            let mut b = Builtin::new(kind).unwrap();
            assert_eq!(b.kind(), kind);
            let params = b.params();
            assert!(b.field(params.len() - 1).is_some() && b.field(params.len()).is_none(), "{kind}");
            for (i, p) in params.iter().enumerate() {
                assert_eq!(b.get(i), Some(p.default), "{kind} {}", p.name);
                assert!((p.denormalise(p.normalise(p.default)) - p.default).abs() < p.default.abs() * 1e-4 + 1e-4);
            }
        }
        let mut c = Builtin::new("Compressor").unwrap();
        c.set(1, 100.0);
        assert_eq!(c.get(1), Some(20.0));
        assert_eq!(Builtin::new("EQ").unwrap().params()[4].name, "Band 2 Gain");
        let eq = Builtin::new("EQ").unwrap();
        assert_eq!(eq.params()[3 * EQ_BANDS].name, "Output", "new parameters go after the old ones");
        assert_eq!(eq.params()[3 * EQ_BANDS + 1 + EQ_DYN_PARAMS * 2 + 1].name, "Band 3 Range");
        assert_eq!(eq.params().last().unwrap().name, "Pan");
        assert_eq!(Builtin::new("Multiband").unwrap().params().last().unwrap().name, "Input");
        assert_eq!(Builtin::new("Multiband").unwrap().params()[9].name, "Band 1 Link");
        assert_eq!(Builtin::new("Compressor").unwrap().params()[13].name, "Input");
        assert_eq!(Builtin::new("Gate").unwrap().params()[12..GATE_SIDE].iter().map(|p| p.name).collect::<Vec<_>>(), ["Input", "Output", "Link"]);
        assert_eq!(Builtin::new("Saturation").unwrap().params()[4].name, "Input");
    }

    #[test]
    fn effects_saved_before_their_new_controls_load_at_the_new_defaults() {
        let old = "!Compressor\nthreshold_db: -20.0\nratio: 3.0\nattack_ms: 5.0\nrelease_ms: 80.0\nknee_db: 0.0\nmakeup_db: 2.0\n";
        let Builtin::Compressor(c) = serde_yaml_ng::from_str::<Builtin>(old).unwrap() else { panic!() };
        assert_eq!((c.threshold_db, c.range_db, c.mix, c.link, c.key_low), (-20.0, 60.0, 1.0, 1.0, 10.0));
        let old = "!Limiter\ngain_db: 3.0\nceiling_db: -1.0\nrelease_ms: 50.0\n";
        let Builtin::Limiter(l) = serde_yaml_ng::from_str::<Builtin>(old).unwrap() else { panic!() };
        assert_eq!(l.lookahead_ms, 1.5);
    }

    #[test]
    fn an_old_saturation_is_one_smooth_band_and_bands_split_and_merge() {
        let old = "!Saturation
drive_db: 12.0
tone: 0.5
mix: 1.0
output_db: 0.0
";
        let Builtin::Saturation(mut s) = serde_yaml_ng::from_str::<Builtin>(old).unwrap() else { panic!() };
        assert_eq!(s.spans().1, 1);
        assert_eq!(s.bands[0].style, SatStyle::Smooth);
        assert_eq!((s.bands[0].drive_db, s.bands[0].mix, s.bands[0].level_db), (0.0, 1.0, 0.0));
        let mid = s.add(1000.0).unwrap();
        let top = s.add(5000.0).unwrap();
        assert_eq!(s.band_at(50.0), Some(0));
        assert_eq!(s.band_at(2000.0), Some(mid));
        assert_eq!(s.band_at(10_000.0), Some(top));
        let text = crate::yaml::to_string(&Builtin::Saturation(s)).unwrap();
        let Builtin::Saturation(back) = serde_yaml_ng::from_str::<Builtin>(&text).unwrap() else { panic!() };
        assert_eq!(back, s);
        s.remove(0);
        assert_eq!(s.band_at(50.0), Some(mid), "the lowest band's part goes to the next");
        s.remove(mid);
        s.remove(top);
        assert_eq!(s.spans().1, 1, "the last band stays");
    }

    #[test]
    fn only_placed_bands_are_saved_and_they_come_back_in_their_slots() {
        let mut e = Eq::default();
        e.add(EqBand::at(20.0, 0.0));
        e.bands[5] = EqBand { used: true, gain_db: 4.0, placement: Placement::Side, ..EqBand::default() };
        let text = crate::yaml::to_string(&Builtin::Eq(e)).unwrap();
        assert_eq!(text.matches("shape").count(), 2);
        let back: Builtin = serde_yaml_ng::from_str(&text).unwrap();
        assert_eq!(back, Builtin::Eq(e));
        let Builtin::Eq(back) = back else { unreachable!() };
        assert_eq!(back.bands[0].shape, FilterShape::LowCut);
        assert!(back.bands[5].used && !back.bands[1].used);
    }
}
