//! Built-in effects: their settings, and a uniform parameter list for editing and automation.

use serde::{Deserialize, Serialize};

/// How a parameter is shown and dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    Db,
    Hz,
    Ms,
    Ratio,
    Percent,
    Beats,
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
            Unit::Hz => format!("{value:.0} Hz"),
            Unit::Ms if value >= 1000.0 => format!("{:.2} s", value / 1000.0),
            Unit::Ms => format!("{value:.1} ms"),
            Unit::Ratio => format!("{value:.1}:1"),
            Unit::Percent => format!("{:.0}%", value * 100.0),
            Unit::Beats => note_value(value),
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
}

impl FilterShape {
    pub const ALL: [FilterShape; 8] = [FilterShape::Bell, FilterShape::LowShelf, FilterShape::LowCut, FilterShape::HighShelf, FilterShape::HighCut, FilterShape::Notch, FilterShape::BandPass, FilterShape::TiltShelf];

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
        }
    }

    /// Whether the band's gain does anything.
    pub fn has_gain(self) -> bool {
        matches!(self, FilterShape::Bell | FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf)
    }

    pub fn has_slope(self) -> bool {
        matches!(self, FilterShape::LowCut | FilterShape::HighCut)
    }
}

/// Cut slopes in dB per octave.
pub const SLOPES: [u8; 9] = [6, 12, 18, 24, 30, 36, 48, 72, 96];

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
}

impl Default for EqBand {
    fn default() -> Self {
        EqBand { used: false, on: true, shape: FilterShape::Bell, freq: 1000.0, gain_db: 0.0, q: 1.0, slope: 12, placement: Placement::Stereo }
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
        self.used && self.on && (!self.shape.has_gain() || self.gain_db.abs() > 0.01)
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
}

impl Default for Eq {
    fn default() -> Self {
        Eq { bands: [EqBand::default(); EQ_BANDS], output_db: 0.0 }
    }
}

impl Eq {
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
}

impl Default for DynBand {
    fn default() -> Self {
        DynBand { used: false, on: true, mode: DynamicsMode::Compress, low: 100.0, high: 400.0, threshold_db: -24.0, ratio: 2.0, range_db: -12.0, attack_ms: 10.0, release_ms: 150.0, knee_db: 6.0, gain_db: 0.0 }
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
}

fn one() -> f32 {
    1.0
}

impl Default for Multiband {
    fn default() -> Self {
        Multiband { bands: [DynBand::default(); MB_BANDS], output_db: 0.0, mix: 1.0 }
    }
}

impl Multiband {
    /// Place a band an octave wide around `freq`, in the first free slot.
    pub fn add(&mut self, freq: f32) -> Option<usize> {
        let i = self.bands.iter().position(|b| !b.used)?;
        let half = std::f32::consts::SQRT_2;
        self.bands[i] = DynBand { used: true, low: (freq / half).max(10.0), high: (freq * half).min(30_000.0), ..DynBand::default() };
        Some(i)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Compressor { threshold_db: -18.0, ratio: 4.0, attack_ms: 10.0, release_ms: 120.0, knee_db: 6.0, makeup_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Gate {
    pub threshold_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub range_db: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Gate { threshold_db: -45.0, attack_ms: 1.0, hold_ms: 30.0, release_ms: 120.0, range_db: -80.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Delay {
    /// Delay time in beats, so it follows the tempo.
    pub beats: f32,
    pub feedback: f32,
    /// Cutoff of the low pass in the feedback path.
    pub tone: f32,
    pub mix: f32,
    pub ping_pong: f32,
}

impl Default for Delay {
    fn default() -> Self {
        Delay { beats: 0.75, feedback: 0.35, tone: 6000.0, mix: 0.25, ping_pong: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Reverb {
    pub size: f32,
    pub damping: f32,
    pub predelay_ms: f32,
    pub width: f32,
    pub mix: f32,
}

impl Default for Reverb {
    fn default() -> Self {
        Reverb { size: 0.7, damping: 0.5, predelay_ms: 12.0, width: 1.0, mix: 0.25 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Limiter {
    pub gain_db: f32,
    pub ceiling_db: f32,
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter { gain_db: 0.0, ceiling_db: -0.3, release_ms: 60.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Saturation {
    pub drive_db: f32,
    /// Tilt after the drive: below 0.5 darker, above brighter.
    pub tone: f32,
    pub mix: f32,
    pub output_db: f32,
}

impl Default for Saturation {
    fn default() -> Self {
        Saturation { drive_db: 9.0, tone: 0.5, mix: 1.0, output_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[allow(clippy::large_enum_variant)]
pub enum Builtin {
    Eq(Eq),
    Multiband(Multiband),
    Compressor(Compressor),
    Gate(Gate),
    Delay(Delay),
    Reverb(Reverb),
    Limiter(Limiter),
    Saturation(Saturation),
}

const EQ_BAND: [Param; 3] = [p("Freq", 10.0, 30_000.0, 1000.0, Unit::Hz, true), p("Gain", -30.0, 30.0, 0.0, Unit::Db, false), p("Q", 0.025, 40.0, 1.0, Unit::Plain, true)];
const MB_BAND: [Param; 9] = [
    p("Low", 10.0, 30_000.0, 100.0, Unit::Hz, true),
    p("High", 10.0, 30_000.0, 400.0, Unit::Hz, true),
    p("Threshold", -60.0, 0.0, -24.0, Unit::Db, false),
    p("Ratio", 1.0, 100.0, 2.0, Unit::Ratio, true),
    p("Range", -48.0, 24.0, -12.0, Unit::Db, false),
    p("Attack", 0.1, 500.0, 10.0, Unit::Ms, true),
    p("Release", 5.0, 5000.0, 150.0, Unit::Ms, true),
    p("Knee", 0.0, 30.0, 6.0, Unit::Db, false),
    p("Gain", -30.0, 30.0, 0.0, Unit::Db, false),
];

/// Per band parameters named "Band 3 Freq" and so on, then the effect's own.
fn banded(bands: usize, each: &[Param], tail: &[Param]) -> Vec<Param> {
    let mut out: Vec<Param> = (0..bands).flat_map(|b| each.iter().map(move |p| Param { name: Box::leak(format!("Band {} {}", b + 1, p.name).into_boxed_str()), ..*p })).collect();
    out.extend_from_slice(tail);
    out
}

static EQ: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| banded(EQ_BANDS, &EQ_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false)]));
static MULTIBAND: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| banded(MB_BANDS, &MB_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false)]));

const COMPRESSOR: [Param; 6] = [
    p("Threshold", -60.0, 0.0, -18.0, Unit::Db, false),
    p("Ratio", 1.0, 20.0, 4.0, Unit::Ratio, true),
    p("Attack", 0.1, 200.0, 10.0, Unit::Ms, true),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Knee", 0.0, 24.0, 6.0, Unit::Db, false),
    p("Makeup", 0.0, 24.0, 0.0, Unit::Db, false),
];
const GATE: [Param; 5] = [
    p("Threshold", -80.0, 0.0, -45.0, Unit::Db, false),
    p("Attack", 0.05, 50.0, 1.0, Unit::Ms, true),
    p("Hold", 0.0, 500.0, 30.0, Unit::Ms, false),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Range", -80.0, 0.0, -80.0, Unit::Db, false),
];
const DELAY: [Param; 5] = [
    p("Time", 0.0625, 4.0, 0.75, Unit::Beats, true),
    p("Feedback", 0.0, 0.95, 0.35, Unit::Percent, false),
    p("Tone", 500.0, 20_000.0, 6000.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Ping pong", 0.0, 1.0, 0.0, Unit::Percent, false),
];
const REVERB: [Param; 5] = [
    p("Size", 0.0, 1.0, 0.7, Unit::Percent, false),
    p("Damping", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Predelay", 0.0, 200.0, 12.0, Unit::Ms, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
];
const LIMITER: [Param; 3] = [p("Gain", 0.0, 24.0, 0.0, Unit::Db, false), p("Ceiling", -24.0, 0.0, -0.3, Unit::Db, false), p("Release", 1.0, 1000.0, 60.0, Unit::Ms, true)];
const SATURATION: [Param; 4] = [p("Drive", 0.0, 36.0, 9.0, Unit::Db, false), p("Tone", 0.0, 1.0, 0.5, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false), p("Output", -24.0, 12.0, 0.0, Unit::Db, false)];

impl Builtin {
    pub const KINDS: [&'static str; 8] = ["EQ", "Multiband", "Compressor", "Gate", "Delay", "Reverb", "Limiter", "Saturation"];

    /// A built-in by name from [`Builtin::KINDS`], at its defaults.
    pub fn new(kind: &str) -> Option<Builtin> {
        Some(match kind {
            "EQ" => Builtin::Eq(Eq::default()),
            "Multiband" => Builtin::Multiband(Multiband::default()),
            "Compressor" => Builtin::Compressor(Compressor::default()),
            "Gate" => Builtin::Gate(Gate::default()),
            "Delay" => Builtin::Delay(Delay::default()),
            "Reverb" => Builtin::Reverb(Reverb::default()),
            "Limiter" => Builtin::Limiter(Limiter::default()),
            "Saturation" => Builtin::Saturation(Saturation::default()),
            _ => return None,
        })
    }

    /// Whether another track's sound can drive it, as a sidechain.
    pub fn keyable(&self) -> bool {
        matches!(self, Builtin::Compressor(_) | Builtin::Gate(_))
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Builtin::Eq(_) => "EQ",
            Builtin::Multiband(_) => "Multiband",
            Builtin::Compressor(_) => "Compressor",
            Builtin::Gate(_) => "Gate",
            Builtin::Delay(_) => "Delay",
            Builtin::Reverb(_) => "Reverb",
            Builtin::Limiter(_) => "Limiter",
            Builtin::Saturation(_) => "Saturation",
        }
    }

    pub fn params(&self) -> &'static [Param] {
        match self {
            Builtin::Eq(_) => &EQ,
            Builtin::Multiband(_) => &MULTIBAND,
            Builtin::Compressor(_) => &COMPRESSOR,
            Builtin::Gate(_) => &GATE,
            Builtin::Delay(_) => &DELAY,
            Builtin::Reverb(_) => &REVERB,
            Builtin::Limiter(_) => &LIMITER,
            Builtin::Saturation(_) => &SATURATION,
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
                } else {
                    (i == n).then_some(&mut e.output_db)
                }
            }
            Builtin::Multiband(m) => {
                let n = m.bands.len() * 9;
                if i < n {
                    let b = &mut m.bands[i / 9];
                    [&mut b.low, &mut b.high, &mut b.threshold_db, &mut b.ratio, &mut b.range_db, &mut b.attack_ms, &mut b.release_ms, &mut b.knee_db, &mut b.gain_db].into_iter().nth(i % 9)
                } else {
                    [&mut m.output_db, &mut m.mix].into_iter().nth(i - n)
                }
            }
            Builtin::Compressor(c) => [&mut c.threshold_db, &mut c.ratio, &mut c.attack_ms, &mut c.release_ms, &mut c.knee_db, &mut c.makeup_db].into_iter().nth(i),
            Builtin::Gate(g) => [&mut g.threshold_db, &mut g.attack_ms, &mut g.hold_ms, &mut g.release_ms, &mut g.range_db].into_iter().nth(i),
            Builtin::Delay(d) => [&mut d.beats, &mut d.feedback, &mut d.tone, &mut d.mix, &mut d.ping_pong].into_iter().nth(i),
            Builtin::Reverb(r) => [&mut r.size, &mut r.damping, &mut r.predelay_ms, &mut r.width, &mut r.mix].into_iter().nth(i),
            Builtin::Limiter(l) => [&mut l.gain_db, &mut l.ceiling_db, &mut l.release_ms].into_iter().nth(i),
            Builtin::Saturation(s) => [&mut s.drive_db, &mut s.tone, &mut s.mix, &mut s.output_db].into_iter().nth(i),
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
