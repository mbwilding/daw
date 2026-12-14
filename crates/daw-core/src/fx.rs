//! Built-in effects: their settings, and a uniform parameter list for editing and automation.

use serde::{Deserialize, Serialize};

/// The frequencies an effect's display and its watched spectrum span, in Hz.
pub const WATCH_LOW: f32 = 10.0;
pub const WATCH_HIGH: f32 = 24_000.0;
/// Bands of the watched effect's spectrum, spaced evenly in log frequency over this range.
pub const WATCH_BANDS: usize = 160;

/// How the watched effect's spectrum is measured and which signals it shows. Each setting
/// indexes its list of choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnalyzerSettings {
    pub pre: bool,
    pub post: bool,
    pub key: bool,
    pub range: u8,
    pub resolution: u8,
    pub speed: u8,
    pub tilt: u8,
    /// Stop falling and build up the most each band has reached.
    pub freeze: bool,
}

impl AnalyzerSettings {
    /// The levels the spectrum spans below 0 dB.
    pub const RANGES: [f32; 3] = [60.0, 90.0, 120.0];
    /// The points each spectrum takes at 48 kHz.
    pub const RESOLUTIONS: [usize; 4] = [1024, 2048, 4096, 8192];
    /// How much of each band's level stays each update as it falls, slowest first.
    pub const SPEEDS: [f32; 5] = [0.96, 0.9, 0.8, 0.65, 0.45];
    /// The tilt, in dB per octave about 1 kHz.
    pub const TILTS: [f32; 5] = [0.0, 1.5, 3.0, 4.5, 6.0];

    /// The settings in one word, for the audio thread to read.
    pub fn pack(self) -> u32 {
        (self.pre as u32) | (self.post as u32) << 1 | (self.key as u32) << 2 | (self.freeze as u32) << 3 | (self.range as u32 & 15) << 4 | (self.resolution as u32 & 15) << 8 | (self.speed as u32 & 15) << 12 | (self.tilt as u32 & 15) << 16
    }

    pub fn unpack(v: u32) -> Self {
        let pick = |shift: u32, len: usize| (((v >> shift) & 15) as usize).min(len - 1) as u8;
        AnalyzerSettings {
            pre: v & 1 != 0,
            post: v & 2 != 0,
            key: v & 4 != 0,
            freeze: v & 8 != 0,
            range: pick(4, Self::RANGES.len()),
            resolution: pick(8, Self::RESOLUTIONS.len()),
            speed: pick(12, Self::SPEEDS.len()),
            tilt: pick(16, Self::TILTS.len()),
        }
    }
}

impl Default for AnalyzerSettings {
    fn default() -> Self {
        AnalyzerSettings { pre: false, post: true, key: false, range: 1, resolution: 3, speed: 2, tilt: 3, freeze: false }
    }
}


mod amp;
mod delay;
mod filter;
mod limiter;
mod motion;
mod reverb;
mod settings;
pub use settings::Setting;
pub use amp::{AMP_KNOBS, Amp, Cab, Mic, Speaker};
pub use limiter::{DisplayMode, LimiterMeter, LoudnessScale, LoudnessTime, MeterScale};
pub use motion::{CHORUS_FAST, CHORUS_VOICES, Chorus, ChorusMode, ChorusVoice, Dimension, FLANGER_TZ_MS, Flanger, LfoShape, PHASER_ENV_OCTAVES, PHASER_STAGES, Phaser, Shifter, Tone, ToneWave, Utility, lfo_hz};
pub use filter::{BAND_PARAMS as FILTER_BAND_PARAMS, COMPACT_FILTERS, FILTER_START as FILTER_FX_START, FILTERS as FILTER_FX_FILTERS, FilterBand, FilterFx, FilterFxShape, FilterMode, FilterRouting, LONGEST_DELAY as FILTER_LONGEST_DELAY, SLOPES as FILTER_SLOPES};
pub use filter::{QUALITIES as FILTER_QUALITIES, band as filter_band, param as filter_param, quality_name as filter_quality_name};
pub use reverb::{DECAY_BANDS, DECAY_START as REVERB_DECAY_START, DecayBand, DecayShape, LARGEST_ROOM, NitrousMode, POST_BANDS, POST_START as REVERB_POST_START, PostBand, Reverb, ReverbStyle};
pub use delay::{Delay, EchoFilter, EchoShape, FILTERS as DELAY_FILTERS, FilterStyle, Reading, Routing, TAPS, Tap};
pub use delay::{FILTER_START as DELAY_FILTER_START, LONGEST as DELAY_LONGEST, TAP_START as DELAY_TAP_START};
pub use delay::SLOPES as DELAY_SLOPES;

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
    /// Decibels against true peaks, between samples too.
    DbTp,
    /// A switch: off below a half, on from it.
    Switch,
    /// A whole number of things, such as voices or stages.
    Count,
    /// A pitch change in semitones, which also takes cents typed as `50c`.
    Semitones,
    /// A pitch change in cents, which also takes semitones typed as `1st`.
    Cents,
    /// How many times as fast, such as a play rate, which also takes a percentage.
    Times,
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
    pub fn normalize(&self, value: f32) -> f32 {
        let v = value.clamp(self.min, self.max);
        if self.log && self.min > 0.0 { (v / self.min).ln() / (self.max / self.min).ln() } else { (v - self.min) / (self.max - self.min) }
    }

    pub fn denormalize(&self, t: f32) -> f32 {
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
            Unit::Secs => {
                let t = format!("{value:.3}");
                format!("{} s", if t.ends_with('0') { &t[..t.len() - 1] } else { &t })
            }
            Unit::Plain => format!("{value:.2}"),
            Unit::DbTp => format!("{value:+.1} dBTP"),
            Unit::Switch => (if value >= 0.5 { "On" } else { "Off" }).to_string(),
            Unit::Count => format!("{}", value.round() as i64),
            Unit::Semitones => format!("{value:+.2} st"),
            Unit::Cents => format!("{value:+.0} ct"),
            Unit::Times => format!("{value:.3}×"),
        }
    }

    /// A value typed for this parameter, within its range: a number with or without its unit,
    /// and for a frequency a note name such as `A4` too.
    pub fn parse(&self, text: &str) -> Option<f32> {
        let v = self.unit.parse(text)?;
        v.is_finite().then(|| v.clamp(self.min.min(self.max), self.max.max(self.min)))
    }
}

impl Unit {
    /// A value typed in this unit: a number, or a number followed by a unit it may be written
    /// in, such as `2.5k` or `1.2 kHz` for a frequency and `1.5 s` for milliseconds.
    pub fn parse(self, text: &str) -> Option<f32> {
        let t = text.trim().to_ascii_lowercase();
        let t = t.as_str();
        let num = |s: &str| s.trim().parse::<f32>().ok();
        let scaled = |s: &str, units: &[(&str, f32)]| units.iter().find_map(|(u, k)| s.strip_suffix(u).and_then(num).map(|v| v * k)).or_else(|| num(s));
        match self {
            Unit::Hz => note_hz(text).or_else(|| scaled(t, &[("khz", 1000.0), ("hz", 1.0), ("k", 1000.0)])),
            Unit::Db => scaled(t, &[("db", 1.0)]),
            Unit::DbTp => scaled(t, &[("dbtp", 1.0), ("db", 1.0)]),
            Unit::Ms => scaled(t, &[("ms", 1.0), ("s", 1000.0)]),
            Unit::Secs => scaled(t, &[("ms", 0.001), ("s", 1.0)]),
            Unit::Percent => num(t.strip_suffix('%').unwrap_or(t)).map(|v| v / 100.0),
            Unit::Ratio => num(t.strip_suffix(":1").unwrap_or(t)),
            Unit::Beats => match t.split_once('/') {
                Some((n, d)) => Some(4.0 * num(n)? / num(d).filter(|d| *d != 0.0)?),
                None => scaled(t, &[("beats", 1.0), ("beat", 1.0)]),
            },
            Unit::Switch => match t {
                "on" | "yes" | "true" => Some(1.0),
                "off" | "no" | "false" => Some(0.0),
                _ => num(t).map(|v| if v >= 0.5 { 1.0 } else { 0.0 }),
            },
            Unit::Plain | Unit::Count => num(t),
            Unit::Semitones => scaled(t, &[("semitones", 1.0), ("semitone", 1.0), ("st", 1.0), ("cents", 0.01), ("ct", 0.01), ("c", 0.01)]),
            Unit::Cents => scaled(t, &[("cents", 1.0), ("ct", 1.0), ("c", 1.0), ("semitones", 100.0), ("semitone", 100.0), ("st", 100.0)]),
            Unit::Times => scaled(t, &[("×", 1.0), ("x", 1.0), ("%", 0.01)]),
        }
    }
}

/// The frequency of a note name such as `A4`, `C#3`, `Db3` or `C-1`, with A4 at 440 Hz, and
/// cents after it such as `A4+12` or `A4-30c`.
pub fn note_hz(text: &str) -> Option<f32> {
    const STEPS: [(char, i32); 7] = [('C', 0), ('D', 2), ('E', 4), ('F', 5), ('G', 7), ('A', 9), ('B', 11)];
    let mut rest = text.trim();
    let first = rest.chars().next()?;
    let mut semis = STEPS.iter().find(|(c, _)| *c == first.to_ascii_uppercase())?.1;
    rest = &rest[first.len_utf8()..];
    while let Some(c) = rest.chars().next() {
        match c {
            '#' | '\u{266F}' => semis += 1,
            'b' | '\u{266D}' => semis -= 1,
            _ => break,
        }
        rest = &rest[c.len_utf8()..];
    }
    let sign = usize::from(rest.starts_with('-'));
    let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
    let octave: i32 = rest.get(..sign + digits).filter(|_| digits > 0)?.parse().ok()?;
    rest = rest[sign + digits..].trim();
    let cents = if rest.is_empty() {
        0.0
    } else {
        let c = rest.strip_suffix("cents").or_else(|| rest.strip_suffix("ct")).or_else(|| rest.strip_suffix('c')).unwrap_or(rest).trim();
        if !c.starts_with(['+', '-']) {
            return None;
        }
        c.parse::<f32>().ok()?
    };
    let note = (octave + 1) * 12 + semis;
    Some(440.0 * ((note - 69) as f32 / 12.0 + cents / 1200.0).exp2())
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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
            FilterShape::Bell | FilterShape::Notch | FilterShape::AllPass => &PEAK_SLOPES,
            FilterShape::BandPass => &PASS_SLOPES,
            FilterShape::FlatTilt => &[],
        }
    }

    /// The gentlest slope it takes, in dB per octave.
    pub fn min_slope(self) -> f32 {
        match self {
            FilterShape::Bell | FilterShape::Notch => 12.0,
            FilterShape::LowCut | FilterShape::HighCut | FilterShape::BandPass => 0.0,
            _ => 6.0,
        }
    }

    /// The steepest slope it takes short of a brickwall, in dB per octave.
    pub fn max_slope(self) -> f32 {
        match self {
            FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf => 48.0,
            _ => 96.0,
        }
    }

    pub fn has_slope(self) -> bool {
        !self.slopes().is_empty()
    }

    /// The Q a new band of this shape starts at: flat for cuts and shelves, an octave and a
    /// bit wide for the rest.
    pub fn natural_q(self) -> f32 {
        match self {
            FilterShape::LowCut | FilterShape::HighCut | FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf => std::f32::consts::FRAC_1_SQRT_2,
            _ => 1.0,
        }
    }
}

/// A cut as steep as it can be: an ideal step in natural and linear phase.
pub const BRICKWALL: u8 = 255;

/// Cut slopes in dB per octave.
pub const SLOPES: [u8; 13] = [6, 12, 18, 24, 30, 36, 42, 48, 60, 72, 84, 96, BRICKWALL];

/// Shelf slopes in dB per octave.
pub const SHELF_SLOPES: [u8; 6] = [6, 12, 18, 24, 36, 48];

/// Bell, notch and all pass slopes: one order for each 12 dB per octave.
pub const PEAK_SLOPES: [u8; 8] = [12, 24, 36, 48, 60, 72, 84, 96];

/// Band pass slopes, half on each side.
pub const PASS_SLOPES: [u8; 9] = [0, 6, 12, 24, 36, 48, 60, 72, 96];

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
        0 => "0 dB/oct",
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
#[serde(default)]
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyed: bool,
    /// Play only what this band shapes, to find what to cut or lift.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// A dynamic band works on each frequency within it on its own, so only the loud ones move.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spectral: bool,
    /// Compare a spectral peak to the surrounding spectrum. Density blends
    /// the local reference toward the band's average power per bin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adaptive: bool,
    /// A bell narrows as its gain grows and widens as it shrinks, as on an analog desk.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gain_q: bool,
    /// A dynamic band's threshold follows its own long term level, the threshold setting how
    /// far above it the band starts to move.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_threshold: bool,
    /// A dynamic band listens through its own band pass, at `trigger_freq` and `trigger_q`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
    #[serde(default = "eq_trigger_freq")]
    pub trigger_freq: f32,
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub trigger_q: f32,
    /// A spectral band judges each frequency by itself at 0, and by the whole band at 1.
    #[serde(default)]
    pub density: f32,
    /// A spectral band's threshold rises by this many dB per octave above its frequency.
    #[serde(default)]
    pub tilt: f32,
    /// Added to `slope` for a slope between the steps, below 1 dB per octave.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub slope_frac: f32,
    /// Play what a dynamic band's detector hears instead of the EQ.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
    /// A dynamic band's attack and release follow its frequency and the sound, its own set aside.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_timing: bool,
}

fn eq_trigger_freq() -> f32 {
    1000.0
}

/// How many dials each EQ band's dynamics have.
pub const EQ_DYN_PARAMS: usize = 8;

impl EqBand {
    /// Its slope in dB per octave, within what its shape takes; a brickwall cut is
    /// [`BRICKWALL`].
    pub fn slope_db(&self) -> f32 {
        if self.slope == BRICKWALL {
            return if matches!(self.shape, FilterShape::LowCut | FilterShape::HighCut) { BRICKWALL as f32 } else { self.shape.max_slope() };
        }
        (self.slope as f32 + self.slope_frac).clamp(self.shape.min_slope(), self.shape.max_slope())
    }

    /// Set its slope in dB per octave, fractions included.
    pub fn set_slope(&mut self, db: f32) {
        let db = db.clamp(self.shape.min_slope(), self.shape.max_slope());
        self.slope = db.floor() as u8;
        self.slope_frac = if db.fract() < 0.01 { 0.0 } else { db.fract() };
    }

    /// Whether it plays its shape's plainest slope, which the cookbook biquads draw exactly.
    pub fn plain_slope(&self) -> bool {
        let s = self.slope_db();
        match self.shape {
            FilterShape::LowCut | FilterShape::HighCut => s == BRICKWALL as f32 || (s > 0.0 && s.fract() == 0.0 && (s as u32).is_multiple_of(6)),
            FilterShape::FlatTilt => true,
            _ => s == 12.0,
        }
    }

    /// The Q it plays with at `gain_db`.
    pub fn q_at(&self, gain_db: f32) -> f32 {
        if self.gain_q && self.shape == FilterShape::Bell { self.q * (0.4 + gain_db.abs() / 12.0).clamp(0.4, 2.0) } else { self.q }
    }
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
            adaptive: false,
            gain_q: false,
            auto_threshold: false,
            free: false,
            trigger_freq: eq_trigger_freq(),
            trigger_q: 1.0,
            density: 0.0,
            tilt: 0.0,
            slope_frac: 0.0,
            audition: false,
            auto_timing: false,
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
        EqBand { used: true, shape, freq, gain_db: if shape.has_gain() { gain_db } else { 0.0 }, q: shape.natural_q(), ..EqBand::default() }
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
    /// The analog filters' own magnitude and phase, all the way up, with a short delay.
    Natural,
    /// No phase shift at all, with a delay set by the resolution.
    Linear,
}

impl EqPhase {
    pub const ALL: [EqPhase; 3] = [EqPhase::ZeroLatency, EqPhase::Natural, EqPhase::Linear];

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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
    /// analog EQ comes with the change, and none at rest.
    Minimum,
    /// Bands split with no phase shift at all, with a delay set by the resolution.
    Linear,
}

impl MbPhase {
    pub const ALL: [MbPhase; 4] = [MbPhase::Crossover, MbPhase::Dynamic, MbPhase::Minimum, MbPhase::Linear];

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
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

    pub const fn name(self) -> &'static str {
        match self {
            Oversampling::Off => "No oversampling",
            Oversampling::X2 => "2x oversampling",
            Oversampling::X4 => "4x oversampling",
            Oversampling::X8 => "8x oversampling",
            Oversampling::X16 => "16x oversampling",
            Oversampling::X32 => "32x oversampling",
        }
    }

    /// The factor alone, as a slot shows it: "2x", or "Off".
    pub const fn short(self) -> &'static str {
        match self {
            Oversampling::Off => "Off",
            Oversampling::X2 => "2x",
            Oversampling::X4 => "4x",
            Oversampling::X8 => "8x",
            Oversampling::X16 => "16x",
            Oversampling::X32 => "32x",
        }
    }

    /// The setting for `shift` doublings, as REAPER saves its FX oversampling: 0 is off.
    pub fn from_shift(shift: i64) -> Oversampling {
        Oversampling::ALL[shift.clamp(0, 5) as usize]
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub gain_scale: f32,
    /// Turn the output's polarity over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// The output's balance, -1 left to 1 right, or -1 mid to 1 side.
    #[serde(default)]
    pub pan: f32,
    /// Whether the output's balance is between left and right or mid and side.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan_mode: PanMode,
    /// The level a soloed band plays at.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub solo_db: f32,
    /// Momentary monitor of the spectral stage's input minus its output.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spectral_delta: bool,
}

/// What an output balance moves between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanMode {
    #[default]
    LeftRight,
    MidSide,
}

impl PanMode {
    pub const ALL: [PanMode; 2] = [PanMode::LeftRight, PanMode::MidSide];

    pub const fn name(self) -> &'static str {
        match self {
            PanMode::LeftRight => "Pan left and right",
            PanMode::MidSide => "Pan mid and side",
        }
    }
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
            pan_mode: PanMode::LeftRight,
            solo_db: 0.0,
            spectral_delta: false,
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
    /// A wide spectral bell for gently suppressing local peaks.
    pub fn tame_resonances() -> Self {
        let mut eq = Self::default();
        eq.add(EqBand { dynamic: true, spectral: true, adaptive: true, auto_threshold: true,
            range_db: -4.0, q: 0.2, attack_ms: 10.0, release_ms: 140.0, ..EqBand::at(2400.0, 0.0) });
        eq
    }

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
        self.bands[j] = EqBand { placement: c, solo: false, audition: false, ..b };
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

    /// The dynamic band whose detector is being listened to, if any.
    pub fn auditioned(&self) -> Option<usize> {
        self.bands.iter().position(|b| b.used && b.on && b.is_dynamic() && !b.is_spectral() && b.audition)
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

    pub const fn name(self) -> &'static str {
        match self {
            DynamicsMode::Compress => "Compress",
            DynamicsMode::Expand => "Expand",
        }
    }
}

/// One region of the multiband: dynamics applied to the frequencies between `low` and `high`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// Listen to the slot's sidechain key, through the band's filters, instead of the input.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyed: bool,
    /// How much the channels share the band's gain: 1 for both alike.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub link: f32,
    /// Listen through its own filters, from `trigger_low` to `trigger_high`, instead of the band's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
    #[serde(default = "trigger_low")]
    pub trigger_low: f32,
    #[serde(default = "trigger_high")]
    pub trigger_high: f32,
    /// Silence the band, leaving the rest playing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    /// Play what the band's detector hears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
    /// The band's level between its mid and side: -1 only the mid, 1 only the side.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan: f32,
    /// How far ahead this band hears, up to the multiband's look-ahead.
    #[serde(default = "band_lookahead")]
    pub lookahead_ms: f32,
    /// The slope of its low edge, or the multiband's when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_low: Option<MbSlope>,
    /// The slope of its high edge, or the multiband's when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_high: Option<MbSlope>,
}

/// The most a multiband band hears ahead.
pub const MB_LOOKAHEAD: f32 = 20.0;

fn band_lookahead() -> f32 {
    MB_LOOKAHEAD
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
            mute: false,
            audition: false,
            pan: 0.0,
            lookahead_ms: MB_LOOKAHEAD,
            slope_low: None,
            slope_high: None,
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
    #[serde(default = "crate::serde_util::one::<f32>")]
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
    /// The output's balance, -1 left to 1 right.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pan: f32,
    /// The input's balance, -1 left to 1 right.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub input_pan: f32,
}

impl Default for Multiband {
    fn default() -> Self {
        Multiband { bands: [DynBand::default(); MB_BANDS], output_db: 0.0, mix: 1.0, lookahead_ms: 0.0, phase: MbPhase::Crossover, resolution: Resolution::Medium, input_db: 0.0, slope: MbSlope::Db24, oversampling: Oversampling::Off, pan: 0.0, input_pan: 0.0 }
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

    /// The band whose detector is being listened to, if any.
    pub fn auditioned(&self) -> Option<usize> {
        self.bands.iter().position(|b| b.used && b.on && b.audition)
    }

    /// The slopes of band `i`'s low and high edges.
    pub fn slopes(&self, i: usize) -> (MbSlope, MbSlope) {
        let b = &self.bands[i];
        (b.slope_low.unwrap_or(self.slope), b.slope_high.unwrap_or(self.slope))
    }

    /// How far ahead band `i` hears, in ms.
    pub fn ahead_ms(&self, i: usize) -> f32 {
        self.bands[i].lookahead_ms.clamp(0.0, MB_LOOKAHEAD).min(self.lookahead_ms)
    }

    /// Move band `i`'s edge on the side `high` to `f`, carrying a neighbor snapped to it.
    pub fn move_edge(&mut self, i: usize, high: bool, f: f32) {
        let old = if high { self.bands[i].high } else { self.bands[i].low };
        let (lo, hi) = (self.bands[i].low, self.bands[i].high);
        let f = if high { f.max(lo * 1.05) } else { f.min(hi / 1.05) };
        for (k, b) in self.bands.iter_mut().enumerate() {
            if k == i {
                if high { b.high = f } else { b.low = f }
            } else if b.used && high && (b.low / old - 1.0).abs() < 1e-3 {
                b.low = f.min(b.high / 1.05);
            } else if b.used && !high && (b.high / old - 1.0).abs() < 1e-3 {
                b.high = f.max(b.low * 1.05);
            }
        }
    }

    /// Whether band `i`'s edge on the side `high` meets another band's.
    pub fn snapped(&self, i: usize, high: bool) -> Option<usize> {
        let b = &self.bands[i];
        let at = if high { b.high } else { b.low };
        self.bands.iter().enumerate().find(|(k, o)| *k != i && o.used && ((if high { o.low } else { o.high }) / at - 1.0).abs() < 1e-3).map(|(k, _)| k)
    }

    /// Put a new band in the gap between band `i` and the band snapped above it, taking a third
    /// of each.
    pub fn split_at(&mut self, i: usize) -> Option<usize> {
        let j = self.snapped(i, true)?;
        let free = self.bands.iter().position(|b| !b.used)?;
        let (a, b) = (self.bands[i], self.bands[j]);
        let lo = a.low * (a.high / a.low).powf(2.0 / 3.0);
        let hi = b.low * (b.high / b.low).powf(1.0 / 3.0);
        self.bands[i].high = lo;
        self.bands[j].low = hi;
        self.bands[free] = DynBand { used: true, low: lo, high: hi, trigger_low: lo, trigger_high: hi, ..a };
        Some(free)
    }

    /// Leave a small gap between band `i` and the band snapped above it.
    pub fn unsnap(&mut self, i: usize) {
        if let Some(j) = self.snapped(i, true) {
            let at = self.bands[i].high;
            self.bands[i].high = (at / 1.03).max(self.bands[i].low * 1.05);
            self.bands[j].low = (at * 1.03).min(self.bands[j].high / 1.05);
        }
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
        match self {
            Trigger::Sound => "Triggered by the sound",
            Trigger::Pulse => "Triggered by a pulse",
            Trigger::Notes => "Triggered by notes",
        }
    }
}

/// One band of the EQ on what a detector hears: any EQ shape, with its slope, where in the
/// stereo signal it works, and whether it's bypassed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SideBand {
    pub used: bool,
    #[serde(default = "crate::serde_util::yes")]
    pub on: bool,
    pub shape: FilterShape,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    /// dB per octave, for the cuts and shelves.
    #[serde(default = "twelve")]
    pub slope: u8,
    #[serde(default)]
    pub placement: Placement,
}

fn twelve() -> u8 {
    12
}

impl SideBand {
    /// The band as an EQ band, to filter and draw it as the EQ does.
    pub fn eq(&self) -> EqBand {
        EqBand { used: self.used, on: self.on, shape: self.shape, freq: self.freq, gain_db: self.gain_db, q: self.q, slope: self.slope, placement: self.placement, ..EqBand::default() }
    }

    /// Whether it changes what the detector hears.
    pub fn active(&self) -> bool {
        self.eq().active()
    }
}

pub const SIDE_BANDS: usize = 6;

/// Where each side chain band starts when added.
pub const SIDE_STARTS: [(FilterShape, f32); SIDE_BANDS] = [(FilterShape::LowCut, 100.0), (FilterShape::Bell, 300.0), (FilterShape::Bell, 1000.0), (FilterShape::Bell, 3000.0), (FilterShape::HighShelf, 8000.0), (FilterShape::HighCut, 15_000.0)];

/// What a dynamics effect listens to: its trigger, its level, an EQ on it, and audition.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SideChain {
    #[serde(default)]
    pub trigger: Trigger,
    /// Beats between pulses.
    #[serde(default = "quarter")]
    pub pulse: f32,
    /// The pulse's rate scaled, 0.5 to 2, for dotted and triplet feels.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub pulse_offset: f32,
    /// How long each pulse lasts, as a part of the time between them.
    #[serde(default = "pulse_length")]
    pub pulse_length: f32,
    /// Gain on what the detector hears, for a quiet key.
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default = "side_bands")]
    pub eq: [SideBand; SIDE_BANDS],
    /// Play what the detector hears instead of the effect.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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

fn pulse_length() -> f32 {
    0.3
}

fn side_bands() -> [SideBand; SIDE_BANDS] {
    SIDE_STARTS.map(|(shape, freq)| SideBand { used: false, on: true, shape, freq, gain_db: 0.0, q: 0.71, slope: 12, placement: Placement::Stereo })
}

impl Default for SideChain {
    fn default() -> Self {
        SideChain { trigger: Trigger::Sound, pulse: quarter(), pulse_offset: 1.0, pulse_length: pulse_length(), gain_db: 0.0, eq: side_bands(), audition: false }
    }
}

/// The dials of a side chain EQ: each band's frequency, gain and Q, starting where it starts.
fn side_params() -> impl Iterator<Item = Param> {
    (0..SIDE_BANDS).flat_map(|b| {
        let start = [SIDE_STARTS[b].1, 0.0, 0.71];
        EQ_BAND.iter().zip(start).map(move |(p, default)| Param { name: Box::leak(format!("Side band {} {}", b + 1, p.name).into_boxed_str()), default, ..*p })
    })
}

/// The side chain's own dials, after its bands': its level and the pulse's offset and length.
const SIDE_EXTRA: [Param; 3] = [p("Side level", -24.0, 24.0, 0.0, Unit::Db, false), p("Sync offset", 0.5, 2.0, 1.0, Unit::Percent, true), p("Pulse length", 0.05, 1.0, 0.3, Unit::Percent, false)];

/// Where the side chain's own dials start among its dials.
pub const SIDE_DIALS: usize = SIDE_BANDS * 3;

impl SideChain {
    fields! { $
        /// Side chain dial `k`, counted from its first: each band's three, then its own.
        fn (this, k) {
            if k >= SIDE_DIALS {
                return [r!(this.gain_db), r!(this.pulse_offset), r!(this.pulse_length)].into_iter().nth(k - SIDE_DIALS);
            }
            let b = at!(this.eq, k / 3)?;
            [r!(b.freq), r!(b.gain_db), r!(b.q)].into_iter().nth(k % 3)
        }
    }

    /// Use the first free band, returning it.
    pub fn add(&mut self) -> Option<usize> {
        let i = self.eq.iter().position(|b| !b.used)?;
        self.eq[i].used = true;
        Some(i)
    }

    /// Use the first free band at `freq` and `gain_db`, shaped for where it lands.
    pub fn add_at(&mut self, freq: f32, gain_db: f32) -> Option<usize> {
        let i = self.add()?;
        let e = EqBand::at(freq, gain_db);
        self.eq[i] = SideBand { used: true, on: true, shape: e.shape, freq, gain_db: e.gain_db, q: e.q, slope: 12, placement: Placement::Stereo };
        Some(i)
    }
}

/// Color a compressor adds, driven before or after it.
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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
    Optimized,
    /// Error feedback that follows the ear's curve, quietest in the middle.
    Weighted,
}

impl Shaping {
    pub const ALL: [Shaping; 3] = [Shaping::Basic, Shaping::Optimized, Shaping::Weighted];

    pub const fn name(self) -> &'static str {
        match self {
            Shaping::Basic => "Basic noise shaping",
            Shaping::Optimized => "Optimized noise shaping",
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
    /// The limiter's own `custom_lufs`.
    Custom,
}

impl LoudnessTarget {
    pub const ALL: [LoudnessTarget; 7] = [LoudnessTarget::Off, LoudnessTarget::Club, LoudnessTarget::Streaming, LoudnessTarget::Apple, LoudnessTarget::Broadcast, LoudnessTarget::Atsc, LoudnessTarget::Custom];

    pub const fn name(self) -> &'static str {
        match self {
            LoudnessTarget::Off => "No loudness target",
            LoudnessTarget::Streaming => "Streaming, −14 LUFS",
            LoudnessTarget::Apple => "Apple Music, −16 LUFS",
            LoudnessTarget::Broadcast => "EBU R128, −23 LUFS",
            LoudnessTarget::Atsc => "ATSC A/85, −24 LUFS",
            LoudnessTarget::Club => "CD and club, −9 LUFS",
            LoudnessTarget::Custom => "Custom target",
        }
    }

    /// The integrated loudness aimed at, in LUFS, `custom` for a custom target.
    pub fn lufs_or(self, custom: f32) -> Option<f32> {
        if self == LoudnessTarget::Custom { Some(custom) } else { self.lufs() }
    }

    /// The integrated loudness aimed at, in LUFS; none for a custom target, whose level the
    /// limiter holds.
    pub fn lufs(self) -> Option<f32> {
        match self {
            LoudnessTarget::Off => None,
            LoudnessTarget::Streaming => Some(-14.0),
            LoudnessTarget::Apple => Some(-16.0),
            LoudnessTarget::Broadcast => Some(-23.0),
            LoudnessTarget::Atsc => Some(-24.0),
            LoudnessTarget::Club => Some(-9.0),
            LoudnessTarget::Custom => None,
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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

    pub const fn name(self) -> &'static str {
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
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub link: f32,
    #[serde(default)]
    pub placement: Channels,
    pub release_ms: f32,
    #[serde(default)]
    pub mode: DeEssMode,
    #[serde(default)]
    pub band: DeEssBand,
    /// Play only what it takes out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listen: bool,
    /// Play what the detector hears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
    #[serde(default)]
    pub oversampling: Oversampling,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub output_db: f32,
    /// The input's and the output's balance, from -1 (left) to 1 (right).
    #[serde(default)]
    pub input_pan: f32,
    #[serde(default)]
    pub pan: f32,
}

impl Default for DeEsser {
    fn default() -> Self {
        DeEsser { threshold_db: -24.0, range_db: 12.0, low_hz: 5500.0, high_hz: 16_000.0, lookahead_ms: 5.0, link: 1.0, placement: Channels::Stereo, release_ms: 60.0, mode: DeEssMode::Voice, band: DeEssBand::Split, listen: false, audition: false, oversampling: Oversampling::Off, input_db: 0.0, output_db: 0.0, input_pan: 0.0, pan: 0.0 }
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_release: bool,
    /// Low cut on what the detector hears, so bass doesn't drive it.
    #[serde(default = "off_low")]
    pub key_low: f32,
    /// High cut on what the detector hears.
    #[serde(default = "off_high")]
    pub key_high: f32,
    /// How much the channels share one gain: 1 for both alike.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub link: f32,
    /// Compress the whole stereo signal, one channel, or its mid or side, each by itself or
    /// by the other.
    #[serde(default)]
    pub placement: Channels,
    /// Dry and compressed together: 1 for all compressed.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub mix: f32,
    /// Lift the output by about as much as it turns down.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_gain: bool,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub character: CompCharacter,
    /// How hard the character is driven.
    #[serde(default = "six")]
    pub drive_db: f32,
    /// Color after compressing rather than before.
    #[serde(default = "crate::serde_util::yes")]
    pub character_after: bool,
    /// Move the threshold with the input's long term level, so it compresses about as much
    /// when the level changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
    /// The three band style's crossovers.
    #[serde(default = "x_low")]
    pub x_low: f32,
    #[serde(default = "x_high")]
    pub x_high: f32,
    /// How steeply the three band style lifts what is under the threshold.
    #[serde(default = "below_ratio")]
    pub below_ratio: f32,
    /// The three band style's gains, low to high.
    #[serde(default)]
    pub low_db: f32,
    #[serde(default)]
    pub mid_db: f32,
    #[serde(default)]
    pub high_db: f32,
    /// Play what it takes away, to hear what triggers it and how hard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listen: bool,
    /// A fixed delay the lookahead works within, so the lookahead can move without changing the
    /// latency. 0 lets the delay follow the lookahead.
    #[serde(default)]
    pub max_lookahead_ms: f32,
    /// Tilts the compressed signal toward its mid (below 0) or its side (above 0).
    #[serde(default)]
    pub wet_balance: f32,
    #[serde(default)]
    pub output_db: f32,
    /// The input's and the output's balance, from -1 (left) to 1 (right).
    #[serde(default)]
    pub input_pan: f32,
    #[serde(default)]
    pub pan: f32,
}

/// The ratio at the top of its range, where the compressor limits.
pub const LIMIT_RATIO: f32 = 20.0;

/// The fixed lookahead delays offered, in ms: 0 lets the delay follow the lookahead.
pub const MAX_LOOKAHEADS: [f32; 7] = [0.0, 1.0, 2.0, 5.0, 10.0, 15.0, 20.0];

pub const MAX_LOOKAHEAD_NAMES: [&str; 7] = ["Latency follows lookahead", "Fixed 1 ms latency", "Fixed 2 ms latency", "Fixed 5 ms latency", "Fixed 10 ms latency", "Fixed 15 ms latency", "Fixed 20 ms latency"];

pub fn max_lookahead_name(ms: f32) -> &'static str {
    MAX_LOOKAHEAD_NAMES[MAX_LOOKAHEADS.iter().position(|v| *v == ms).unwrap_or(0)]
}

/// The pulse lengths' names, in [`PULSES`] order.
pub const PULSE_NAMES: [&str; 7] = ["1/32", "1/16", "1/8", "1/4", "1/2", "1 bar", "1/8 triplet"];

fn x_low() -> f32 {
    90.0
}

fn x_high() -> f32 {
    2500.0
}

fn below_ratio() -> f32 {
    2.0
}

impl Compressor {
    /// Whether the ratio is at the top of its range, so it limits.
    pub fn limits(&self) -> bool {
        self.ratio >= LIMIT_RATIO
    }

    /// How far ahead it hears: the lookahead, within the fixed delay when there is one.
    pub fn lookahead(&self) -> f32 {
        if self.max_lookahead_ms > 0.0 { self.lookahead_ms.min(self.max_lookahead_ms) } else { self.lookahead_ms }
    }

    /// How long it delays its output for the lookahead.
    pub fn delay_ms(&self) -> f32 {
        if self.max_lookahead_ms > 0.0 { self.max_lookahead_ms } else { self.lookahead_ms }
    }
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
            character_after: true,
            auto_threshold: false,
            dry_db: DRY_OFF,
            oversampling: Oversampling::Off,
            side: SideChain::default(),
            x_low: x_low(),
            x_high: x_high(),
            below_ratio: below_ratio(),
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
            listen: false,
            max_lookahead_ms: 0.0,
            wet_balance: 0.0,
            output_db: 0.0,
            input_pan: 0.0,
            pan: 0.0,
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
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub mix: f32,
    #[serde(default)]
    pub input_db: f32,
    #[serde(default)]
    pub output_db: f32,
    /// How much the channels share one gain: 1 for both alike.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub link: f32,
    #[serde(default)]
    pub placement: Channels,
    #[serde(default)]
    pub side: SideChain,
    /// Applies the gain at a higher rate, so fast opening doesn't fold back.
    #[serde(default)]
    pub oversampling: Oversampling,
    /// Where the upward style starts lifting, and how steeply.
    #[serde(default = "up_threshold")]
    pub up_threshold_db: f32,
    #[serde(default = "up_ratio")]
    pub up_ratio: f32,
    /// What each channel's detector hears, from -1 for the left input to 1 for the right.
    #[serde(default = "minus_one")]
    pub source_left: f32,
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub source_right: f32,
    /// The dry signal added back at its own level. The bottom of its range is off.
    #[serde(default = "dry_off")]
    pub dry_db: f32,
    /// Work on the mid and the side, each as its own channel, instead of left and right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mid_side: bool,
    /// The input's and the output's balance, from -1 (left) to 1 (right).
    #[serde(default)]
    pub input_pan: f32,
    #[serde(default)]
    pub pan: f32,
}

fn up_threshold() -> f32 {
    -20.0
}

fn up_ratio() -> f32 {
    1.5
}

fn minus_one() -> f32 {
    -1.0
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
            up_threshold_db: up_threshold(),
            up_ratio: up_ratio(),
            source_left: -1.0,
            source_right: 1.0,
            dry_db: DRY_OFF,
            mid_side: false,
            input_pan: 0.0,
            pan: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Limiter {
    pub gain_db: f32,
    pub ceiling_db: f32,
    /// How long the slow stage, which follows the sound's average level, holds its gain.
    pub release_ms: f32,
    #[serde(default)]
    pub style: LimiterStyle,
    /// How soon the slow stage sets in: the fast stage catches what it hasn't yet.
    #[serde(default)]
    pub attack_ms: f32,
    /// How far ahead the fast stage hears each peak, to bring its gain down in time.
    #[serde(default = "limiter_lookahead")]
    pub lookahead_ms: f32,
    /// How much the channels share the gain that catches a peak: 1 for both alike.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub link: f32,
    /// How much the channels share the gain as it comes back up.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub release_link: f32,
    /// Catch the peaks between samples too, so the converted sound stays under the ceiling.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub true_peak: bool,
    #[serde(default)]
    pub dither: Dither,
    #[serde(default)]
    pub shaping: Shaping,
    #[serde(default)]
    pub oversampling: Oversampling,
    /// Take out any offset from zero before limiting.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dc_filter: bool,
    /// Turn the output back down by the gain, to hear the limiting at the same loudness.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unity: bool,
    /// Play only what it takes away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audition: bool,
    #[serde(default)]
    pub target: LoudnessTarget,
    #[serde(default = "custom_lufs")]
    pub custom_lufs: f32,
    #[serde(default)]
    pub meter: LimiterMeter,
    /// How much a soft clip at the ceiling shaves peaks before the limiter, from 0 to 1, as
    /// Ozone's Maximizer's soft clip.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub soft_clip: f32,
    /// How far what follows each attack is lowered before limiting, up to 6 dB, so attacks
    /// stand out of the limited sound, as the Maximizer's transient emphasis.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub emphasis: f32,
}

/// What the transient shaper's Mojo works on, as DS-10's modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum TransientMode {
    /// Mojo tightens or loosens the low end.
    Kick,
    /// Mojo works on the body.
    Snare,
    /// Mojo works on the presence.
    #[default]
    Bus,
}

impl TransientMode {
    pub const ALL: [TransientMode; 3] = [TransientMode::Kick, TransientMode::Snare, TransientMode::Bus];

    pub const fn name(self) -> &'static str {
        match self {
            TransientMode::Kick => "Kick",
            TransientMode::Snare => "Snare",
            TransientMode::Bus => "Bus",
        }
    }

    /// What Mojo shapes in this mode.
    pub const fn mojo(self) -> &'static str {
        match self {
            TransientMode::Kick => "Tightness",
            TransientMode::Snare => "Body",
            TransientMode::Bus => "Presence",
        }
    }
}

/// How the transient shaper hears attacks, as DS-10's algorithms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum TransientAlgo {
    /// Fast peaks and an immediate gain, the punchiest.
    #[default]
    Classic,
    /// Levels by power, slower, and an eased gain.
    Natural,
    /// The slowest and gentlest.
    Smooth,
}

impl TransientAlgo {
    pub const ALL: [TransientAlgo; 3] = [TransientAlgo::Classic, TransientAlgo::Natural, TransientAlgo::Smooth];

    pub const fn name(self) -> &'static str {
        match self {
            TransientAlgo::Classic => "Classic",
            TransientAlgo::Natural => "Natural",
            TransientAlgo::Smooth => "Smooth",
        }
    }
}

/// A transient shaper, as XLN's DS-10 Drum Shaper: attack and sustain each up or down, and
/// Mojo shaping the punch in one band chosen by the mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Transient {
    /// From -1 (softer attacks) to 1 (harder).
    pub attack: f32,
    /// From -1 (shorter tails) to 1 (longer).
    pub sustain: f32,
    /// From -1 to 1: more or less punch in the mode's band.
    pub mojo: f32,
    pub mix: f32,
    pub output_db: f32,
    pub mode: TransientMode,
    pub algorithm: TransientAlgo,
}

impl Default for Transient {
    fn default() -> Self {
        Transient { attack: 0.0, sustain: 0.0, mojo: 0.0, mix: 1.0, output_db: 0.0, mode: TransientMode::Bus, algorithm: TransientAlgo::Classic }
    }
}

const TRANSIENT: [Param; 5] = [
    p("Attack", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Sustain", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Mojo", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Output", -24.0, 12.0, 0.0, Unit::Db, false),
];

/// How a clipper bends a sample over its ceiling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ClipShape {
    /// Straight up to the ceiling and flat over it.
    Hard,
    /// A tanh curve from the knee, never quite reaching the ceiling.
    #[default]
    Soft,
    /// A rounded curve that meets the ceiling flat.
    Smooth,
    /// Soft, and lower on the negative side, adding even harmonics.
    Tube,
}

impl ClipShape {
    pub const ALL: [ClipShape; 4] = [ClipShape::Hard, ClipShape::Soft, ClipShape::Smooth, ClipShape::Tube];

    pub const fn name(self) -> &'static str {
        match self {
            ClipShape::Hard => "Hard",
            ClipShape::Soft => "Soft",
            ClipShape::Smooth => "Smooth",
            ClipShape::Tube => "Tube",
        }
    }
}

/// A clipper, as KClip, GClip or StandardCLIP: driven in, shaped under its ceiling sample by
/// sample, and back out.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Clipper {
    pub input_db: f32,
    pub ceiling_db: f32,
    /// How far below the ceiling the bend starts, from 0 to 1. The hard shape has none.
    pub knee: f32,
    /// How much the channels share the louder one's gain: 1 keeps the balance.
    pub link: f32,
    pub mix: f32,
    pub output_db: f32,
    pub shape: ClipShape,
    pub oversampling: Oversampling,
    /// Play only what it takes away.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub delta: bool,
    /// Turn the output back down by the input gain, to hear the clipping at the same level.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unity: bool,
}

impl Default for Clipper {
    fn default() -> Self {
        Clipper { input_db: 0.0, ceiling_db: -0.1, knee: 0.3, link: 0.0, mix: 1.0, output_db: 0.0, shape: ClipShape::Soft, oversampling: Oversampling::X4, delta: false, unity: false }
    }
}

const CLIPPER: [Param; 6] = [
    p("Input", -12.0, 24.0, 0.0, Unit::Db, false),
    p("Ceiling", -24.0, 0.0, -0.1, Unit::Db, false),
    p("Knee", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Link", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Output", -24.0, 12.0, 0.0, Unit::Db, false),
];

fn custom_lufs() -> f32 {
    -16.0
}

impl Limiter {
    /// The loudness aimed at, in LUFS.
    pub fn target_lufs(&self) -> Option<f32> {
        self.target.lufs_or(self.custom_lufs)
    }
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
            custom_lufs: custom_lufs(),
            meter: LimiterMeter::default(),
            soft_clip: 0.0,
            emphasis: 0.0,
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
    /// A diode's soft knee, harder on one side.
    Diode1,
    /// A pair of diodes, sharper and brighter.
    Diode2,
    /// Folds back through a sine as the drive grows.
    SineFold,
    /// Silence under a level, squared above it.
    ZeroSquare,
    /// Each half of the wave bent its own way.
    Asym,
    /// Two drawn curves the drive moves between, the same on both halves.
    XShaper,
    /// Two drawn curves the drive moves between, each spanning both halves.
    XShaperAsym,
    SubtleSaturation,
    SubtleTube,
    /// A tube pushed past where it holds together, splitting and sputtering.
    BrokenTube,
    SubtleTape,
    /// A transformer's low end swelling and blooming.
    LushTransformer,
    /// Amps with a tone stack before the drive and a speaker cabinet after it.
    AmericanClean,
    AmericanLead,
    BritishCrunch,
    BritishLead,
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
    Shaper,
}

impl SatFamily {
    pub const ALL: [SatFamily; 7] = [SatFamily::Saturation, SatFamily::Tube, SatFamily::Tape, SatFamily::Transformer, SatFamily::Amp, SatFamily::Effects, SatFamily::Shaper];

    pub const fn name(self) -> &'static str {
        match self {
            SatFamily::Saturation => "Saturation",
            SatFamily::Tube => "Tube",
            SatFamily::Tape => "Tape",
            SatFamily::Transformer => "Transformer",
            SatFamily::Amp => "Amp",
            SatFamily::Effects => "Effects",
            SatFamily::Shaper => "Shaper",
        }
    }

    /// Its styles, mildest first.
    pub fn styles(self) -> &'static [SatStyle] {
        use SatStyle::*;
        match self {
            SatFamily::Saturation => &[SubtleSaturation, Gentle, Smooth, Heavy, HardClip],
            SatFamily::Tube => &[SubtleTube, CleanTube, WarmTube, HotTube, BrokenTube],
            SatFamily::Tape => &[SubtleTape, LightTape, Tape, HeavyTape],
            SatFamily::Transformer => &[Transformer, LushTransformer, DrivenTransformer],
            SatFamily::Amp => &AMPS,
            SatFamily::Effects => &[Smudge, Breakdown, Foldback, Rectify, Destroy, BitCrush, Decimate],
            SatFamily::Shaper => &[Diode1, Diode2, SineFold, ZeroSquare, Asym, XShaper, XShaperAsym],
        }
    }
}

/// The amps, cleanest first.
const AMPS: [SatStyle; 7] = [SatStyle::AmericanClean, SatStyle::CleanAmp, SatStyle::Amp, SatStyle::AmericanLead, SatStyle::BritishCrunch, SatStyle::LeadAmp, SatStyle::BritishLead];

impl SatStyle {
    pub const ALL: [SatStyle; 38] = [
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
        SatStyle::Diode1,
        SatStyle::Diode2,
        SatStyle::SineFold,
        SatStyle::ZeroSquare,
        SatStyle::Asym,
        SatStyle::XShaper,
        SatStyle::XShaperAsym,
        SatStyle::SubtleSaturation,
        SatStyle::SubtleTube,
        SatStyle::BrokenTube,
        SatStyle::SubtleTape,
        SatStyle::LushTransformer,
        SatStyle::AmericanClean,
        SatStyle::AmericanLead,
        SatStyle::BritishCrunch,
        SatStyle::BritishLead,
    ];

    pub const fn name(self) -> &'static str {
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
            SatStyle::Diode1 => "Diode 1",
            SatStyle::Diode2 => "Diode 2",
            SatStyle::SineFold => "Sine fold",
            SatStyle::ZeroSquare => "Zero square",
            SatStyle::Asym => "Asymmetric",
            SatStyle::XShaper => "X-shaper",
            SatStyle::XShaperAsym => "X-shaper asymmetric",
            SatStyle::SubtleSaturation => "Subtle",
            SatStyle::SubtleTube => "Subtle tube",
            SatStyle::BrokenTube => "Broken tube",
            SatStyle::SubtleTape => "Subtle tape",
            SatStyle::LushTransformer => "Lush transformer",
            SatStyle::AmericanClean => "American clean",
            SatStyle::AmericanLead => "American lead",
            SatStyle::BritishCrunch => "British crunch",
            SatStyle::BritishLead => "British lead",
        }
    }

    /// Whether it plays the saturation's drawn curves, the drive moving between them.
    pub fn drawn(self) -> bool {
        matches!(self, SatStyle::XShaper | SatStyle::XShaperAsym)
    }

    pub fn family(self) -> SatFamily {
        SatFamily::ALL.into_iter().find(|f| f.styles().contains(&self)).unwrap_or(SatFamily::Saturation)
    }
}

/// One band of the saturation: the part of the sound from its low edge up to the next band's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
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
    /// Above 0 turns the band's loud parts down as it saturates, squashing and pumping; below 0
    /// turns its quiet parts down, gating and widening it.
    #[serde(default)]
    pub dynamics: f32,
    /// Below 0 darker, above brighter.
    #[serde(default)]
    pub tone: f32,
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub mix: f32,
    #[serde(default)]
    pub level_db: f32,
    #[serde(default)]
    pub placement: Placement,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// How much of the band's output goes back into it, through a band pass at
    /// `feedback_freq`, so it rings there.
    #[serde(default)]
    pub feedback: f32,
    #[serde(default = "thousand")]
    pub feedback_freq: f32,
    /// Shelves and bells after the drive, in dB: 100 Hz, 1 kHz, 5 kHz and 3.5 kHz.
    #[serde(default)]
    pub bass: f32,
    #[serde(default)]
    pub mid: f32,
    #[serde(default)]
    pub treble: f32,
    #[serde(default)]
    pub presence: f32,
    /// Moves up to 12 dB of the band's drive, and up to all of its level, to the second
    /// channel (right or side) above 0, or the first below.
    #[serde(default)]
    pub drive_pan: f32,
    #[serde(default)]
    pub level_pan: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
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
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            presence: 0.0,
            drive_pan: 0.0,
            level_pan: 0.0,
            mute: false,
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

    pub const fn name(self) -> &'static str {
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

/// How many points a drawn shaper curve has, evenly spaced across its input.
pub const XCURVE_POINTS: usize = 17;

/// A drawn transfer curve: each point's output from 0 at the bottom to 1 at the top, at inputs
/// evenly spaced from left to right. Symmetric shaping reads the left edge as silence and the
/// right as full scale; asymmetric reads the middle as silence and the edges as either peak.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct XCurve {
    pub points: [f32; XCURVE_POINTS],
}

impl Default for XCurve {
    fn default() -> Self {
        XCurve::line()
    }
}

impl XCurve {
    /// Output for an input `t` from 0 to 1 along the curve, between points.
    pub fn at(&self, t: f32) -> f32 {
        let x = t.clamp(0.0, 1.0) * (XCURVE_POINTS - 1) as f32;
        let i = (x as usize).min(XCURVE_POINTS - 2);
        let f = x - i as f32;
        self.points[i] + (self.points[i + 1] - self.points[i]) * f
    }

    /// What it makes of `x`, from −1 to 1.
    pub fn shape(&self, x: f32, asym: bool) -> f32 {
        if asym { 2.0 * self.at(0.5 * (x + 1.0)) - 1.0 } else { x.signum() * self.at(x.abs()) }
    }

    pub fn line() -> XCurve {
        XCurve { points: std::array::from_fn(|i| i as f32 / (XCURVE_POINTS - 1) as f32) }
    }

    pub fn soft() -> XCurve {
        XCurve { points: std::array::from_fn(|i| (4.0 * i as f32 / (XCURVE_POINTS - 1) as f32).tanh() / 4f32.tanh()) }
    }
}

fn x_curves() -> [XCurve; 2] {
    [XCurve::line(), XCurve::soft()]
}

/// Where the saturation's filter sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SatFilter {
    #[default]
    Off,
    /// Shapes what goes into the drive.
    Pre,
    /// Shapes what comes out of it.
    Post,
}

impl SatFilter {
    pub const ALL: [SatFilter; 3] = [SatFilter::Off, SatFilter::Pre, SatFilter::Post];

    pub const fn name(self) -> &'static str {
        match self {
            SatFilter::Off => "No filter",
            SatFilter::Pre => "Filter before",
            SatFilter::Post => "Filter after",
        }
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linear: bool,
    /// The curves the X-shaper styles move between, A then B.
    #[serde(default = "x_curves")]
    pub x_curves: [XCurve; 2],
    #[serde(default)]
    pub filter: SatFilter,
    /// The filter's shape: 0 low pass, 0.5 band pass, 1 high pass, and between them a blend.
    #[serde(default)]
    pub filter_type: f32,
    #[serde(default = "thousand")]
    pub filter_freq: f32,
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub filter_q: f32,
    /// How far the filter's frequency follows the notes reaching it, 0 to 1.
    #[serde(default)]
    pub key_track: f32,
    /// Let feedback ring on through silence and grow past where it holds still, rather than
    /// fading once the input stops.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unrestricted: bool,
    /// Turn each band down by what its drive adds at a moderate level, so more drive changes
    /// the color more than the loudness.
    #[serde(default = "crate::serde_util::yes")]
    pub compensate: bool,
    /// Moves level to the second channel (right or side) above 0, the first below.
    #[serde(default)]
    pub input_pan: f32,
    #[serde(default)]
    pub output_pan: f32,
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
            x_curves: x_curves(),
            filter: SatFilter::Off,
            filter_type: 0.0,
            filter_freq: 1000.0,
            filter_q: 1.0,
            key_track: 0.0,
            unrestricted: false,
            compensate: true,
            input_pan: 0.0,
            output_pan: 0.0,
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

    /// The bands soloed, one bit each: any number can be.
    pub fn solos(&self) -> u8 {
        self.bands.iter().enumerate().filter(|(_, b)| b.used && b.on && b.solo).fold(0, |m, (i, _)| m | 1 << i)
    }
}

/// The impulse responses a convolution makes itself, for when no file is on its slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Impulse {
    SmallRoom,
    #[default]
    Room,
    Plate,
    Hall,
    Spring,
}

impl Impulse {
    pub const ALL: [Impulse; 5] = [Impulse::SmallRoom, Impulse::Room, Impulse::Plate, Impulse::Hall, Impulse::Spring];

    pub const fn name(self) -> &'static str {
        match self {
            Impulse::SmallRoom => "Small room",
            Impulse::Room => "Room",
            Impulse::Plate => "Plate",
            Impulse::Hall => "Hall",
            Impulse::Spring => "Spring",
        }
    }
}

/// Convolution: the sound through a space's impulse response, the audio file on its effect
/// slot or one it makes, reshaped, with predelay, cuts and width on what it adds.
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
    /// The response played when the slot has no file.
    #[serde(default)]
    pub impulse: Impulse,
    /// Predelay in beats, following the tempo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub predelay_sync: bool,
    #[serde(default = "sixteenth")]
    pub predelay_beats: f32,
    /// Stretches the response: below 1 a smaller space, above a bigger one.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub size: f32,
    /// Below 0 darkens the response, above 0 thins it.
    #[serde(default)]
    pub tone: f32,
    /// Play the response at minimum phase, its energy moved to the front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub min_phase: bool,
    /// How much of the response fades in from silence, 0 to 1.
    #[serde(default)]
    pub attack: f32,
    /// How much of the response is kept before it fades out: 1 all of it.
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub decay: f32,
    /// How much faster the highs die away than the rest.
    #[serde(default)]
    pub damp: f32,
    /// The response's level.
    #[serde(default)]
    pub ir_gain_db: f32,
}

fn sixteenth() -> f32 {
    0.25
}

impl Default for Convolution {
    fn default() -> Self {
        Convolution {
            mix: 0.3,
            predelay_ms: 0.0,
            low_cut: 20.0,
            high_cut: 20_000.0,
            width: 1.0,
            output_db: 0.0,
            input_db: 0.0,
            impulse: Impulse::Room,
            predelay_sync: false,
            predelay_beats: sixteenth(),
            size: 1.0,
            tone: 0.0,
            min_phase: false,
            attack: 0.0,
            decay: 1.0,
            damp: 0.0,
            ir_gain_db: 0.0,
        }
    }
}

impl Convolution {
    fields! { $
        fn (this, i) {
            [
                r!(this.mix),
                r!(this.predelay_ms),
                r!(this.low_cut),
                r!(this.high_cut),
                r!(this.width),
                r!(this.output_db),
                r!(this.input_db),
                r!(this.predelay_beats),
                r!(this.size),
                r!(this.tone),
                r!(this.attack),
                r!(this.decay),
                r!(this.damp),
                r!(this.ir_gain_db),
            ]
            .into_iter()
            .nth(i)
        }
    }

    pub fn predelay_secs(&self, bpm: f32) -> f32 {
        if self.predelay_sync { self.predelay_beats * 60.0 / bpm.max(1.0) } else { self.predelay_ms * 0.001 }.clamp(0.0, 0.5)
    }

    /// What reshapes the response, folded to a number: a change means making it again off
    /// the audio thread.
    pub fn shaping(&self) -> u32 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.impulse.hash(&mut h);
        self.min_phase.hash(&mut h);
        for v in [self.size, self.tone, self.attack, self.decay, self.damp, self.ir_gain_db] {
            v.to_bits().hash(&mut h);
        }
        h.finish() as u32
    }
}

const CONVOLUTION: [Param; 14] = [
    p("Mix", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Predelay", 0.0, 500.0, 0.0, Unit::Ms, false),
    p("Low cut", 20.0, 2000.0, 20.0, Unit::Hz, true),
    p("High cut", 1000.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Output", -24.0, 12.0, 0.0, Unit::Db, false),
    p("Input", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Predelay beats", 0.0625, 2.0, 0.25, Unit::Beats, true),
    p("Size", 0.25, 4.0, 1.0, Unit::Percent, true),
    p("Tone", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Attack", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Decay", 0.05, 1.0, 1.0, Unit::Percent, false),
    p("Damp", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("IR gain", -24.0, 24.0, 0.0, Unit::Db, false),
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
    Clipper(Clipper),
    Transient(Transient),
    Saturation(Saturation),
    DeEsser(DeEsser),
    Chorus(Chorus),
    Flanger(Flanger),
    Phaser(Phaser),
    Shifter(Shifter),
    Dimension(Dimension),
    Filter(FilterFx),
    Utility(Utility),
    Amp(Amp),
    Cab(Cab),
    Tone(Tone),
    Tuner,
}

const EQ_DYN: [Param; EQ_DYN_PARAMS] = [
    p("Threshold", -60.0, 0.0, -30.0, Unit::Db, false),
    p("Range", -30.0, 30.0, -6.0, Unit::Db, false),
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
/// The compressor's dials added after its side chain's: the three band style's.
pub const COMPRESSOR_BANDS: usize = COMPRESSOR_SIDE + SIDE_BANDS * 3;
/// The compressor's side chain level and pulse dials, after the three band style's.
pub const COMPRESSOR_EXTRA: usize = COMPRESSOR_BANDS + COMPRESSOR_TAIL.len();
/// The compressor's dials added after those: output and wet balance.
pub const COMPRESSOR_MORE: usize = COMPRESSOR_EXTRA + SIDE_EXTRA.len();
static COMPRESSOR: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = COMPRESSOR_BASE.to_vec();
    v.extend(side_params());
    v.extend_from_slice(&COMPRESSOR_TAIL);
    v.extend_from_slice(&SIDE_EXTRA);
    v.extend_from_slice(&[OUTPUT, p("Wet balance", -1.0, 1.0, 0.0, Unit::Percent, false)]);
    v.extend_from_slice(&PANS);
    v
});
const COMPRESSOR_TAIL: [Param; 6] = [
    p("X-low", 40.0, 1000.0, 90.0, Unit::Hz, true),
    p("X-high", 1000.0, 12_000.0, 2500.0, Unit::Hz, true),
    p("Below", 1.0, 20.0, 2.0, Unit::Ratio, true),
    p("Low gain", -24.0, 24.0, 0.0, Unit::Db, false),
    p("Mid gain", -24.0, 24.0, 0.0, Unit::Db, false),
    p("High gain", -24.0, 24.0, 0.0, Unit::Db, false),
];
/// The gate's dials, then its side chain bands'.
pub const GATE_SIDE: usize = 15;
/// The gate's side chain level and pulse dials, after its bands'.
pub const GATE_EXTRA: usize = GATE_SIDE + SIDE_DIALS;
/// The gate's dials added after those: the upward style's, the detectors' sources and dry.
pub const GATE_MORE: usize = GATE_EXTRA + SIDE_EXTRA.len();
static GATE: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = GATE_BASE.to_vec();
    v.extend(side_params());
    v.extend_from_slice(&SIDE_EXTRA);
    v.extend_from_slice(&GATE_TAIL);
    v
});
/// The input and output balance the compressor, gate and de-esser end with.
const PANS: [Param; 2] = [p("Input pan", -1.0, 1.0, 0.0, Unit::Plain, false), p("Output pan", -1.0, 1.0, 0.0, Unit::Plain, false)];
const GATE_TAIL: [Param; 7] = [
    p("Up threshold", -60.0, 0.0, -20.0, Unit::Db, false),
    p("Up ratio", 1.0, 4.0, 1.5, Unit::Ratio, true),
    p("Left source", -1.0, 1.0, -1.0, Unit::Plain, false),
    p("Right source", -1.0, 1.0, 1.0, Unit::Plain, false),
    p("Dry", DRY_OFF, 12.0, DRY_OFF, Unit::Db, false),
    PANS[0],
    PANS[1],
];
static EQ: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = banded(EQ_BANDS, &EQ_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false)]);
    v.extend(banded(EQ_BANDS, &EQ_DYN, &[INPUT, p("Gain scale", 0.0, 2.0, 1.0, Unit::Percent, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)]));
    v
});
static MULTIBAND: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = banded(MB_BANDS, &MB_BAND, &[p("Output", -36.0, 36.0, 0.0, Unit::Db, false), p("Mix", 0.0, 2.0, 1.0, Unit::Percent, false), LOOKAHEAD, INPUT]);
    v.extend(banded(MB_BANDS, &MB_BAND_MORE, &[p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false), p("Input pan", -1.0, 1.0, 0.0, Unit::Plain, false)]));
    v
});
/// Each multiband band's dials added after the first ones: its mid and side balance and how
/// far ahead it hears.
pub const MB_BAND_MORE_PARAMS: usize = 2;
const MB_BAND_MORE: [Param; MB_BAND_MORE_PARAMS] = [p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false), p("Lookahead", 0.0, MB_LOOKAHEAD, MB_LOOKAHEAD, Unit::Ms, false)];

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
const LIMITER: [Param; 10] = [
    p("Gain", 0.0, 24.0, 0.0, Unit::Db, false),
    p("Ceiling", -24.0, 0.0, -0.3, Unit::Db, false),
    p("Release", 1.0, 10_000.0, 60.0, Unit::Ms, true),
    p("Attack", 0.0, 1000.0, 0.0, Unit::Ms, false),
    p("Lookahead", 0.1, 20.0, 1.5, Unit::Ms, true),
    p("Transient link", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Release link", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Custom target", -36.0, -5.0, -16.0, Unit::Db, false),
    p("Soft clip", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Emphasis", 0.0, 1.0, 0.0, Unit::Percent, false),
];
/// The limiter's parameters while it limits true peaks, its ceiling read in dBTP.
const LIMITER_TP: [Param; 10] = {
    let mut ps = LIMITER;
    ps[1].unit = Unit::DbTp;
    ps
};
const DE_ESSER: [Param; 11] = [
    p("Threshold", -60.0, 0.0, -24.0, Unit::Db, false),
    p("Range", 0.0, 24.0, 12.0, Unit::Db, false),
    p("Low", 1000.0, 20_000.0, 5500.0, Unit::Hz, true),
    p("High", 1000.0, 30_000.0, 16_000.0, Unit::Hz, true),
    p("Lookahead", 0.0, 15.0, 5.0, Unit::Ms, false),
    LINK,
    p("Release", 5.0, 500.0, 60.0, Unit::Ms, true),
    INPUT,
    OUTPUT,
    PANS[0],
    PANS[1],
];
pub const SAT_BAND_PARAMS: usize = 8;
const SAT_BAND: [Param; SAT_BAND_PARAMS] = [
    p("Drive", -12.0, 36.0, 0.0, Unit::Db, false),
    p("Dynamics", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Tone", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Level", -60.0, 36.0, 0.0, Unit::Db, false),
    p("Low", 10.0, 30_000.0, 10.0, Unit::Hz, true),
    p("Feedback", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Feedback freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true),
];
static SATURATION: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = vec![p("Drive", 0.0, 36.0, 9.0, Unit::Db, false), p("Tone", 0.0, 1.0, 0.5, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false), p("Output", -36.0, 36.0, 0.0, Unit::Db, false), INPUT];
    v.extend(banded(SAT_BANDS, &SAT_BAND, &[p("Balance", -1.0, 1.0, 0.0, Unit::Percent, false)]));
    v.extend_from_slice(&SAT_FILTER);
    v.extend(banded(SAT_BANDS, &SAT_BAND_MORE, &SAT_PANS));
    v
});
/// Each band's tone and pans, after the filter dials: band `i`'s start at
/// `SAT_MORE_START + i * SAT_MORE_PARAMS`, then the input and output pans.
pub const SAT_MORE_START: usize = SAT_FILTER_START + 4;
pub const SAT_MORE_PARAMS: usize = 6;
pub const SAT_PANS_START: usize = SAT_MORE_START + SAT_BANDS * SAT_MORE_PARAMS;
const SAT_BAND_MORE: [Param; SAT_MORE_PARAMS] = [
    p("Bass", -12.0, 12.0, 0.0, Unit::Db, false),
    p("Mid", -12.0, 12.0, 0.0, Unit::Db, false),
    p("Treble", -12.0, 12.0, 0.0, Unit::Db, false),
    p("Presence", -12.0, 12.0, 0.0, Unit::Db, false),
    p("Drive pan", -1.0, 1.0, 0.0, Unit::Percent, false),
    p("Level pan", -1.0, 1.0, 0.0, Unit::Percent, false),
];
const SAT_PANS: [Param; 2] = [p("Input pan", -1.0, 1.0, 0.0, Unit::Percent, false), p("Output pan", -1.0, 1.0, 0.0, Unit::Percent, false)];
/// Where the saturation's filter dials start.
pub const SAT_FILTER_START: usize = 5 + SAT_BANDS * SAT_BAND_PARAMS + 1;
const SAT_FILTER: [Param; 4] = [
    p("Filter type", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Filter freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true),
    p("Filter Q", 0.1, 18.0, 1.0, Unit::Plain, true),
    p("Key track", 0.0, 1.0, 0.0, Unit::Percent, false),
];

impl Builtin {
    pub const KINDS: [&'static str; 23] = ["EQ", "Multiband", "Compressor", "Gate", "Delay", "Reverb", "Convolution", "Limiter", "Clipper", "Transient", "Saturation", "De-esser", "Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Filter", "Utility", "Amp", "Cab", "Tone generator", "Tuner"];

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
            "Clipper" => Builtin::Clipper(Clipper::default()),
            "Transient" => Builtin::Transient(Transient::default()),
            "Saturation" => Builtin::Saturation(Saturation::default()),
            "De-esser" => Builtin::DeEsser(DeEsser::default()),
            "Chorus" => Builtin::Chorus(Chorus::default()),
            "Flanger" => Builtin::Flanger(Flanger::default()),
            "Phaser" => Builtin::Phaser(Phaser::default()),
            "Frequency shifter" => Builtin::Shifter(Shifter::default()),
            "Dimension" => Builtin::Dimension(Dimension::default()),
            "Filter" => Builtin::Filter(FilterFx::default()),
            "Utility" => Builtin::Utility(Utility::default()),
            "Tone generator" => Builtin::Tone(Tone::default()),
            "Tuner" => Builtin::Tuner,
            "Amp" => Builtin::Amp(Amp::default()),
            "Cab" => Builtin::Cab(Cab::default()),
            _ => return None,
        })
    }

    /// The gain in dB before the effect and the gain after it that the host applies, for the
    /// effects whose own processing doesn't.
    pub fn gains(&self) -> (f32, f32) {
        match self {
            Builtin::Eq(e) => (e.input_db, 0.0),
            Builtin::Multiband(m) => (m.input_db, 0.0),
            Builtin::Compressor(c) => (c.input_db, c.output_db),
            Builtin::DeEsser(d) => (d.input_db, d.output_db),
            Builtin::Gate(g) => (g.input_db, g.output_db),
            Builtin::Saturation(s) => (s.input_db, 0.0),
            Builtin::Clipper(c) => (c.input_db, c.output_db - if c.unity { c.input_db } else { 0.0 }),
            Builtin::Transient(t) => (0.0, t.output_db),
            Builtin::Delay(_) => (0.0, 0.0),
            Builtin::Reverb(r) => (r.input_db, r.output_db),
            Builtin::Convolution(c) => (c.input_db, c.output_db),
            Builtin::Chorus(c) => (0.0, c.level_db),
            Builtin::Flanger(f) => (0.0, f.level_db),
            Builtin::Phaser(p) => (0.0, p.level_db),
            Builtin::Shifter(f) => (0.0, f.level_db),
            Builtin::Dimension(d) => (0.0, d.level_db),
            Builtin::Amp(a) => (a.input_db, a.output_db),
            Builtin::Cab(c) => (0.0, c.output_db),
            _ => (0.0, 0.0),
        }
    }

    /// The input's and output's balance the host applies with [`Builtin::gains`], from -1
    /// (left) to 1 (right), for the effects whose own processing doesn't.
    pub fn pans(&self) -> (f32, f32) {
        match self {
            Builtin::Compressor(c) => (c.input_pan, c.pan),
            Builtin::DeEsser(d) => (d.input_pan, d.pan),
            Builtin::Gate(g) => (g.input_pan, g.pan),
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
            Builtin::Clipper(c) => c.oversampling as u32,
            Builtin::Saturation(s) => s.oversampling as u32 | (s.linear as u32) << 3,
            Builtin::Gate(g) => g.oversampling as u32,
            Builtin::DeEsser(d) => d.oversampling as u32 | ((d.band == DeEssBand::Split) as u32) << 3,
            Builtin::Compressor(c) => c.oversampling as u32 | ((c.character != CompCharacter::Off) as u32) << 3 | (c.character_after as u32) << 4 | ((c.style == CompressorStyle::ToTheMax) as u32) << 5,
            Builtin::Convolution(c) => c.shaping(),
            Builtin::Filter(f) => f.layout(),
            Builtin::Flanger(f) => f.through_zero as u32,
            Builtin::Amp(a) => (a.size * 16.0).round() as u32,
            Builtin::Cab(c) => c.shaping(),
            _ => 0,
        }
    }

    /// How far ahead it hears the sound, which delays its output.
    pub fn lookahead_ms(&self) -> f32 {
        match self {
            Builtin::Compressor(c) => c.delay_ms(),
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
            Builtin::Clipper(_) => "Clipper",
            Builtin::Transient(_) => "Transient",
            Builtin::Saturation(_) => "Saturation",
            Builtin::DeEsser(_) => "De-esser",
            Builtin::Chorus(_) => "Chorus",
            Builtin::Flanger(_) => "Flanger",
            Builtin::Phaser(_) => "Phaser",
            Builtin::Shifter(_) => "Frequency shifter",
            Builtin::Dimension(_) => "Dimension",
            Builtin::Filter(_) => "Filter",
            Builtin::Utility(_) => "Utility",
            Builtin::Tone(_) => "Tone generator",
            Builtin::Tuner => "Tuner",
            Builtin::Amp(_) => "Amp",
            Builtin::Cab(_) => "Cab",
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
            Builtin::Limiter(l) if l.true_peak => &LIMITER_TP,
            Builtin::Limiter(_) => &LIMITER,
            Builtin::Clipper(_) => &CLIPPER,
            Builtin::Transient(_) => &TRANSIENT,
            Builtin::Saturation(_) => &SATURATION,
            Builtin::DeEsser(_) => &DE_ESSER,
            Builtin::Chorus(_) => &motion::CHORUS,
            Builtin::Flanger(_) => &motion::FLANGER,
            Builtin::Phaser(_) => &motion::PHASER,
            Builtin::Shifter(_) => &motion::SHIFTER,
            Builtin::Dimension(_) => &motion::DIMENSION,
            Builtin::Filter(_) => &filter::PARAMS,
            Builtin::Utility(_) => &motion::UTILITY,
            Builtin::Tone(_) => &motion::TONE,
            Builtin::Tuner => &[],
            Builtin::Amp(_) => &amp::AMP,
            Builtin::Cab(_) => &amp::CAB,
        }
    }

    fields! { $
        /// Parameter `i`'s field, without allocating, so the audio thread can automate it.
        fn (this, i) {
            match this {
                Builtin::Eq(e) => {
                    let n = e.bands.len() * 3;
                    if i < n {
                        let b = r!(e.bands[i / 3]);
                        [r!(b.freq), r!(b.gain_db), r!(b.q)].into_iter().nth(i % 3)
                    } else if i == n {
                        Some(r!(e.output_db))
                    } else if i - n - 1 < e.bands.len() * EQ_DYN_PARAMS {
                        let j = i - n - 1;
                        let b = r!(e.bands[j / EQ_DYN_PARAMS]);
                        [r!(b.threshold_db), r!(b.range_db), r!(b.attack_ms), r!(b.release_ms), r!(b.trigger_freq), r!(b.trigger_q), r!(b.density), r!(b.tilt)].into_iter().nth(j % EQ_DYN_PARAMS)
                    } else {
                        [r!(e.input_db), r!(e.gain_scale), r!(e.pan)].into_iter().nth(i - n - 1 - e.bands.len() * EQ_DYN_PARAMS)
                    }
                }
                Builtin::Multiband(m) => {
                    let each = MB_BAND.len();
                    let n = m.bands.len() * each;
                    let more = n + 4;
                    if i < n {
                        let b = r!(m.bands[i / each]);
                        [r!(b.low), r!(b.high), r!(b.threshold_db), r!(b.ratio), r!(b.range_db), r!(b.attack_ms), r!(b.release_ms), r!(b.knee_db), r!(b.gain_db), r!(b.link), r!(b.trigger_low), r!(b.trigger_high)].into_iter().nth(i % each)
                    } else if i < more {
                        [r!(m.output_db), r!(m.mix), r!(m.lookahead_ms), r!(m.input_db)].into_iter().nth(i - n)
                    } else if i < more + m.bands.len() * MB_BAND_MORE_PARAMS {
                        let j = i - more;
                        let b = r!(m.bands[j / MB_BAND_MORE_PARAMS]);
                        [r!(b.pan), r!(b.lookahead_ms)].into_iter().nth(j % MB_BAND_MORE_PARAMS)
                    } else {
                        [r!(m.pan), r!(m.input_pan)].into_iter().nth(i - more - m.bands.len() * MB_BAND_MORE_PARAMS)
                    }
                }
                Builtin::Compressor(c) => {
                    if i >= COMPRESSOR_MORE {
                        return [r!(c.output_db), r!(c.wet_balance), r!(c.input_pan), r!(c.pan)].into_iter().nth(i - COMPRESSOR_MORE);
                    }
                    if i >= COMPRESSOR_EXTRA {
                        return sub!(c.side, SIDE_DIALS + i - COMPRESSOR_EXTRA);
                    }
                    if i >= COMPRESSOR_BANDS {
                        return [r!(c.x_low), r!(c.x_high), r!(c.below_ratio), r!(c.low_db), r!(c.mid_db), r!(c.high_db)].into_iter().nth(i - COMPRESSOR_BANDS);
                    }
                    if i >= COMPRESSOR_SIDE {
                        return sub!(c.side, i - COMPRESSOR_SIDE);
                    }
                    [
                    r!(c.threshold_db),
                    r!(c.ratio),
                    r!(c.attack_ms),
                    r!(c.release_ms),
                    r!(c.knee_db),
                    r!(c.makeup_db),
                    r!(c.range_db),
                    r!(c.hold_ms),
                    r!(c.lookahead_ms),
                    r!(c.key_low),
                    r!(c.key_high),
                    r!(c.link),
                    r!(c.mix),
                    r!(c.input_db),
                    r!(c.drive_db),
                    r!(c.dry_db),
                ]
                .into_iter()
                .nth(i)
                }
                Builtin::Gate(g) => {
                    if i >= GATE_MORE {
                        return [r!(g.up_threshold_db), r!(g.up_ratio), r!(g.source_left), r!(g.source_right), r!(g.dry_db), r!(g.input_pan), r!(g.pan)].into_iter().nth(i - GATE_MORE);
                    }
                    if i >= GATE_SIDE {
                        return sub!(g.side, i - GATE_SIDE);
                    }
                    [
                    r!(g.threshold_db),
                    r!(g.attack_ms),
                    r!(g.hold_ms),
                    r!(g.release_ms),
                    r!(g.range_db),
                    r!(g.ratio),
                    r!(g.knee_db),
                    r!(g.hysteresis_db),
                    r!(g.lookahead_ms),
                    r!(g.key_low),
                    r!(g.key_high),
                    r!(g.mix),
                    r!(g.input_db),
                    r!(g.output_db),
                    r!(g.link),
                ]
                .into_iter()
                .nth(i)
                }
                Builtin::Delay(d) => sub!(d, i),
                Builtin::Reverb(r) => sub!(r, i),
                Builtin::Convolution(c) => sub!(c, i),
                Builtin::Limiter(l) => [r!(l.gain_db), r!(l.ceiling_db), r!(l.release_ms), r!(l.attack_ms), r!(l.lookahead_ms), r!(l.link), r!(l.release_link), r!(l.custom_lufs), r!(l.soft_clip), r!(l.emphasis)].into_iter().nth(i),
                Builtin::Clipper(c) => [r!(c.input_db), r!(c.ceiling_db), r!(c.knee), r!(c.link), r!(c.mix), r!(c.output_db)].into_iter().nth(i),
                Builtin::Transient(t) => [r!(t.attack), r!(t.sustain), r!(t.mojo), r!(t.mix), r!(t.output_db)].into_iter().nth(i),
                Builtin::Saturation(s) => match i.checked_sub(5) {
                    None => [r!(s.drive_db), r!(s.tone), r!(s.mix), r!(s.output_db), r!(s.input_db)].into_iter().nth(i),
                    Some(j) if j == SAT_BANDS * SAT_BAND_PARAMS => Some(r!(s.balance)),
                    Some(_) if i >= SAT_PANS_START => [r!(s.input_pan), r!(s.output_pan)].into_iter().nth(i - SAT_PANS_START),
                    Some(_) if i >= SAT_MORE_START => {
                        let b = at!(s.bands, (i - SAT_MORE_START) / SAT_MORE_PARAMS)?;
                        [r!(b.bass), r!(b.mid), r!(b.treble), r!(b.presence), r!(b.drive_pan), r!(b.level_pan)].into_iter().nth((i - SAT_MORE_START) % SAT_MORE_PARAMS)
                    }
                    Some(j) if j > SAT_BANDS * SAT_BAND_PARAMS => [r!(s.filter_type), r!(s.filter_freq), r!(s.filter_q), r!(s.key_track)].into_iter().nth(j - SAT_BANDS * SAT_BAND_PARAMS - 1),
                    Some(j) => {
                        let b = at!(s.bands, j / SAT_BAND_PARAMS)?;
                        [r!(b.drive_db), r!(b.dynamics), r!(b.tone), r!(b.mix), r!(b.level_db), r!(b.low), r!(b.feedback), r!(b.feedback_freq)].into_iter().nth(j % SAT_BAND_PARAMS)
                    }
                },
                Builtin::DeEsser(d) => [r!(d.threshold_db), r!(d.range_db), r!(d.low_hz), r!(d.high_hz), r!(d.lookahead_ms), r!(d.link), r!(d.release_ms), r!(d.input_db), r!(d.output_db), r!(d.input_pan), r!(d.pan)].into_iter().nth(i),
                Builtin::Chorus(c) => sub!(c, i),
                Builtin::Flanger(f) => sub!(f, i),
                Builtin::Phaser(f) => sub!(f, i),
                Builtin::Shifter(f) => sub!(f, i),
                Builtin::Dimension(d) => sub!(d, i),
                Builtin::Filter(f) => sub!(f, i),
                Builtin::Utility(u) => sub!(u, i),
                Builtin::Tone(t) => sub!(t, i),
                    Builtin::Tuner => None,
                Builtin::Amp(a) => sub!(a, i),
                Builtin::Cab(c) => sub!(c, i),
            }
        }
    }

    pub fn get(&self, index: usize) -> Option<f32> {
        self.field_ref(index).copied()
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
    fn typed_values_read_in_their_units_and_frequencies_as_notes() {
        let hz = |t: &str| note_hz(t).map(|v| (v * 100.0).round() / 100.0);
        assert_eq!(hz("A4"), Some(440.0));
        assert_eq!(hz("a3"), Some(220.0));
        assert_eq!(hz("C4"), Some(261.63));
        assert_eq!(hz("C#3"), hz("Db3"));
        assert_eq!(hz("C#3"), Some(138.59));
        assert_eq!(hz("C-1"), Some(8.18));
        assert_eq!(hz("A4+1200"), Some(880.0));
        assert_eq!(hz("A4 -100c"), hz("G#4"));
        assert_eq!(hz("A4+12"), Some(443.06));
        assert_eq!([hz("H4"), hz("A"), hz("A4x"), hz("4A")], [None; 4]);
        let freq = p("Freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true);
        assert_eq!(freq.parse("A4"), Some(440.0));
        assert_eq!(freq.parse("2.5k"), Some(2500.0));
        assert_eq!(freq.parse("1.2 kHz"), Some(1200.0));
        assert_eq!(freq.parse("300 Hz"), Some(300.0));
        assert_eq!(freq.parse("C-1"), Some(20.0), "held in range");
        assert_eq!(freq.parse("loud"), None);
        assert_eq!(p("Gain", -24.0, 24.0, 0.0, Unit::Db, false).parse("-3.5 dB"), Some(-3.5));
        assert_eq!(p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false).parse("40%"), Some(0.4));
        assert_eq!(p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false).parse("40"), Some(0.4));
        assert_eq!(p("Attack", 0.1, 5000.0, 10.0, Unit::Ms, true).parse("1.5 s"), Some(1500.0));
        assert_eq!(p("Ratio", 1.0, 20.0, 4.0, Unit::Ratio, false).parse("8:1"), Some(8.0));
        assert_eq!(p("Time", 0.0625, 8.0, 1.0, Unit::Beats, false).parse("3/16"), Some(0.75));
        assert_eq!(p("On", 0.0, 1.0, 0.0, Unit::Switch, false).parse("on"), Some(1.0));
        let pitch = p("Pitch", -48.0, 48.0, 0.0, Unit::Semitones, false);
        assert_eq!([pitch.parse("+3"), pitch.parse("-2 st"), pitch.parse("50c"), pitch.parse("-25 cents")], [Some(3.0), Some(-2.0), Some(0.5), Some(-0.25)]);
        assert_eq!(pitch.format(-1.5), "-1.50 st");
        let cents = p("Cents", -99.0, 99.0, 0.0, Unit::Cents, false);
        assert_eq!([cents.parse("12"), cents.parse("-30 ct"), cents.parse("0.5st")], [Some(12.0), Some(-30.0), Some(50.0)]);
        let rate = p("Rate", 0.05, 20.0, 1.0, Unit::Times, false);
        assert_eq!([rate.parse("1.5"), rate.parse("0.835x"), rate.parse("2×"), rate.parse("50%")], [Some(1.5), Some(0.835), Some(2.0), Some(0.5)]);
        assert_eq!(rate.format(0.835), "0.835×");
        let secs = p("Position", 0.0, 100.0, 0.0, Unit::Secs, false);
        assert_eq!([secs.format(1.5), secs.format(1.234)], ["1.50 s", "1.234 s"]);
    }

    #[test]
    fn delay_times_read_as_note_values() {
        assert_eq!([0.0625, 0.75, 1.0, 1.5, 4.0, 0.7].map(note_value), ["1/64", "3/16", "1/4", "3/8", "1/1", "0.700 beats"]);
    }

    #[test]
    fn the_ceiling_reads_in_dbtp_while_true_peaks_are_limited() {
        let mut l = Limiter::default();
        let ceiling = |l: Limiter| Builtin::Limiter(l).params()[1].format(-1.0);
        assert_eq!(ceiling(l), "-1.0 dB");
        l.true_peak = true;
        assert_eq!(ceiling(l), "-1.0 dBTP");
        assert!(Builtin::Limiter(l).params().iter().zip(&LIMITER).all(|(a, b)| a.name == b.name && a.min == b.min && a.max == b.max));
    }

    #[test]
    fn every_builtin_lists_a_param_per_field_starting_at_its_default() {
        for kind in Builtin::KINDS {
            let mut b = Builtin::new(kind).unwrap();
            assert_eq!(b.kind(), kind);
            let params = b.params();
            assert!(b.field(params.len()).is_none(), "{kind}");
            assert_eq!(params.is_empty(), matches!(b, Builtin::Tuner), "{kind}");
            for (i, p) in params.iter().enumerate() {
                assert_eq!(b.get(i), Some(p.default), "{kind} {}", p.name);
                assert!((p.denormalize(p.normalize(p.default)) - p.default).abs() < p.default.abs() * 1e-4 + 1e-4);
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
        let mb = Builtin::new("Multiband").unwrap();
        assert_eq!(mb.params()[MB_BANDS * 12 + 3].name, "Input");
        assert_eq!(mb.params()[MB_BANDS * 12 + 4].name, "Band 1 Pan", "new parameters go after the old ones");
        assert_eq!(mb.params().last().unwrap().name, "Input pan");
        assert_eq!(Builtin::new("Multiband").unwrap().params()[9].name, "Band 1 Link");
        assert_eq!(Builtin::new("Compressor").unwrap().params()[13].name, "Input");
        assert_eq!(Builtin::new("Gate").unwrap().params()[12..GATE_SIDE].iter().map(|p| p.name).collect::<Vec<_>>(), ["Input", "Output", "Link"]);
        assert_eq!(Builtin::new("Saturation").unwrap().params()[4].name, "Input");
    }

    #[test]
    fn the_dynamics_new_dials_go_after_the_old_and_side_bands_load_from_before() {
        let c = Builtin::new("Compressor").unwrap();
        assert_eq!([COMPRESSOR_EXTRA, COMPRESSOR_MORE, COMPRESSOR_MORE + 1].map(|i| c.params()[i].name), ["Side level", "Output", "Wet balance"]);
        let g = Builtin::new("Gate").unwrap();
        assert_eq!([GATE_EXTRA + 1, GATE_MORE, GATE_MORE + 4].map(|i| g.params()[i].name), ["Sync offset", "Up threshold", "Dry"]);
        assert_eq!(Builtin::new("De-esser").unwrap().params()[8..].iter().map(|p| p.name).collect::<Vec<_>>(), ["Output", "Input pan", "Output pan"]);
        let band = |used: bool| format!("- used: {used}\n  shape: low_cut\n  freq: 120.0\n  gain_db: 0.0\n  q: 0.71\n");
        let old = format!("trigger: sound\neq:\n{}{}", band(true), band(false).repeat(5));
        let side: SideChain = serde_yaml_ng::from_str(&old).unwrap();
        assert_eq!((side.eq[0].shape, side.eq[0].on, side.eq[0].slope, side.eq[0].placement, side.gain_db), (FilterShape::LowCut, true, 12, Placement::Stereo, 0.0));
        let mut c = Compressor { lookahead_ms: 8.0, max_lookahead_ms: 5.0, ..Compressor::default() };
        assert_eq!((c.lookahead(), Builtin::Compressor(c).lookahead_ms()), (5.0, 5.0));
        c.max_lookahead_ms = 0.0;
        assert_eq!(Builtin::Compressor(c).lookahead_ms(), 8.0, "with no fixed delay the latency follows the lookahead");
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
