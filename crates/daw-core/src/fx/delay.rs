//! The delay's settings: two lines with taps, feedback through effects and filters.

use super::{Param, Slot, Unit, p, placed};
use serde::{Deserialize, Serialize};

pub const TAPS: usize = 16;
pub const FILTERS: usize = 6;
/// The longest a line reads back, in seconds.
pub const LONGEST: f32 = 8.0;

/// How the lines follow a change of time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Reading {
    /// The read head glides to the new time, bending the pitch like tape.
    #[default]
    Tape,
    /// The echoes cross over to the new time, keeping their pitch.
    Stretch,
}

impl Reading {
    pub const ALL: [Reading; 2] = [Reading::Tape, Reading::Stretch];

    pub const fn name(self) -> &'static str {
        match self {
            Reading::Tape => "Tape",
            Reading::Stretch => "Stretch",
        }
    }
}

/// How the loop's filters are joined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Routing {
    /// One after another, each panned between the sides.
    #[default]
    Serial,
    /// Side by side, summed.
    Parallel,
    /// The left side through the filters panned left, the right through those panned right.
    PerChannel,
}

impl Routing {
    pub const ALL: [Routing; 3] = [Routing::Serial, Routing::Parallel, Routing::PerChannel];

    pub const fn name(self) -> &'static str {
        match self {
            Routing::Serial => "Serial",
            Routing::Parallel => "Parallel",
            Routing::PerChannel => "Per side",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum EchoShape {
    #[default]
    LowPass,
    HighPass,
    BandPass,
    Bell,
    LowShelf,
    HighShelf,
    Notch,
}

impl EchoShape {
    pub const ALL: [EchoShape; 7] = [EchoShape::LowPass, EchoShape::HighPass, EchoShape::BandPass, EchoShape::Bell, EchoShape::LowShelf, EchoShape::HighShelf, EchoShape::Notch];

    pub const fn name(self) -> &'static str {
        match self {
            EchoShape::LowPass => "Low pass",
            EchoShape::HighPass => "High pass",
            EchoShape::BandPass => "Band pass",
            EchoShape::Bell => "Bell",
            EchoShape::LowShelf => "Low shelf",
            EchoShape::HighShelf => "High shelf",
            EchoShape::Notch => "Notch",
        }
    }

    /// Whether it has an analogue style rather than a clean shape.
    pub fn styled(self) -> bool {
        matches!(self, EchoShape::LowPass | EchoShape::HighPass | EchoShape::BandPass)
    }

    pub fn has_gain(self) -> bool {
        matches!(self, EchoShape::Bell | EchoShape::LowShelf | EchoShape::HighShelf)
    }
}

/// The analogue character of a pass filter: how hard it is driven and how its resonance sings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum FilterStyle {
    Clean,
    #[default]
    Smooth,
    Warm,
    Round,
    Bright,
    Ladder,
    Diode,
    Acid,
    Gritty,
    Hollow,
    Vintage,
}

impl FilterStyle {
    pub const ALL: [FilterStyle; 11] = [
        FilterStyle::Clean,
        FilterStyle::Smooth,
        FilterStyle::Warm,
        FilterStyle::Round,
        FilterStyle::Bright,
        FilterStyle::Ladder,
        FilterStyle::Diode,
        FilterStyle::Acid,
        FilterStyle::Gritty,
        FilterStyle::Hollow,
        FilterStyle::Vintage,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            FilterStyle::Clean => "Clean",
            FilterStyle::Smooth => "Smooth",
            FilterStyle::Warm => "Warm",
            FilterStyle::Round => "Round",
            FilterStyle::Bright => "Bright",
            FilterStyle::Ladder => "Ladder",
            FilterStyle::Diode => "Diode",
            FilterStyle::Acid => "Acid",
            FilterStyle::Gritty => "Gritty",
            FilterStyle::Hollow => "Hollow",
            FilterStyle::Vintage => "Vintage",
        }
    }

    /// How hard the filter's input is driven, how much its resonance is held back as it grows,
    /// and how far its band output feeds back, which bends the shape.
    pub fn voice(self) -> (f32, f32, f32) {
        match self {
            FilterStyle::Clean => (0.0, 0.0, 0.0),
            FilterStyle::Smooth => (0.6, 0.5, 0.0),
            FilterStyle::Warm => (1.4, 0.4, 0.05),
            FilterStyle::Round => (0.9, 0.7, -0.1),
            FilterStyle::Bright => (0.8, 0.2, 0.15),
            FilterStyle::Ladder => (1.6, 0.35, -0.2),
            FilterStyle::Diode => (2.2, 0.25, 0.1),
            FilterStyle::Acid => (2.8, 0.1, 0.25),
            FilterStyle::Gritty => (3.6, 0.3, 0.0),
            FilterStyle::Hollow => (1.0, 0.6, 0.3),
            FilterStyle::Vintage => (1.8, 0.55, -0.05),
        }
    }
}

/// One echo read from the line on its way, besides the main one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Tap {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    /// Where along the line it reads, as a share of the delay time.
    pub time: f32,
    pub level_db: f32,
    pub pan: f32,
}

impl Default for Tap {
    fn default() -> Self {
        Tap { used: false, on: true, time: 0.5, level_db: -6.0, pan: 0.0 }
    }
}

impl Slot for Tap {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

/// One of the filters in the feedback loop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct EchoFilter {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    pub shape: EchoShape,
    pub style: FilterStyle,
    pub freq: f32,
    pub gain_db: f32,
    /// Resonance for the pass shapes, width for the others.
    pub q: f32,
    /// Spreads the frequency between the sides: below zero the left is lower and the right
    /// higher, by up to two octaves each.
    pub pan: f32,
    /// dB per octave for the pass shapes: 6, 12 or 24.
    #[serde(default = "twelve")]
    pub slope: u8,
}

fn twelve() -> u8 {
    12
}

/// The slopes a pass filter can take, in dB per octave.
pub const SLOPES: [u8; 3] = [6, 12, 24];

impl Default for EchoFilter {
    fn default() -> Self {
        EchoFilter { used: false, on: true, shape: EchoShape::LowPass, style: FilterStyle::Smooth, freq: 6000.0, gain_db: 0.0, q: 0.707, pan: 0.0, slope: 12 }
    }
}

impl Slot for EchoFilter {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Delay {
    /// Follow the tempo, with the time in beats, rather than milliseconds.
    pub sync: bool,
    pub beats: f32,
    pub time_ms: f32,
    /// A synced time's stretch: 1.5 dotted, 2/3 a triplet.
    pub offset: f32,
    /// The right line's time against the left's.
    pub spread: f32,
    pub reading: Reading,
    /// Up to 200%, where the loop's drive holds it.
    pub feedback: f32,
    /// More feedback on the left below zero, on the right above.
    pub feedback_pan: f32,
    /// How much of each side's feedback crosses to the other.
    pub cross: f32,
    pub ping_pong: bool,
    /// Ping pong starts on the right.
    pub start_right: bool,
    pub invert_left: bool,
    pub invert_right: bool,
    /// Hold what is in the loop, taking nothing new, at half or more: a dial so it can be modulated.
    pub freeze: f32,
    pub width: f32,
    pub mix: f32,
    pub input_db: f32,
    pub output_db: f32,
    /// Saturation in the loop.
    pub drive: f32,
    /// Lower sample rate and fewer bits in the loop.
    pub lofi: f32,
    /// Smearing each echo into the next.
    pub diffuse: f32,
    /// Below zero the echoes duck while the input plays, above zero they're squeezed and pump.
    pub dynamics: f32,
    /// Semitones each pass, or once after the loop.
    pub pitch: f32,
    /// The right side shifts the other way.
    pub mirror: bool,
    pub pitch_in_loop: bool,
    pub routing: Routing,
    #[serde(with = "placed", default = "no_taps")]
    #[schemars(with = "Vec<placed::Placed<Tap>>")]
    pub taps: [Tap; TAPS],
    #[serde(with = "placed", default = "first_filter")]
    #[schemars(with = "Vec<placed::Placed<EchoFilter>>")]
    pub filters: [EchoFilter; FILTERS],
    /// The right line follows the left's time, by the spread. Off, it has its own.
    #[serde(default = "crate::serde_util::yes")]
    pub link: bool,
    #[serde(default = "three_sixteenths")]
    pub beats_right: f32,
    #[serde(default = "time_right")]
    pub time_ms_right: f32,
    #[serde(default = "crate::serde_util::one::<f32>")]
    pub offset_right: f32,
    /// Mono, in series: the left line plays once with no feedback, then the right repeats it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tap_delay: bool,
    /// Read the lines between samples by a cubic rather than a straight line.
    #[serde(default = "crate::serde_util::yes")]
    pub high_quality: bool,
    /// The wet signal's level and balance, before the output.
    #[serde(default)]
    pub wet_db: f32,
    #[serde(default)]
    pub wet_pan: f32,
    /// The main echo among the taps: its level, pan and whether it plays.
    #[serde(default)]
    pub main_db: f32,
    #[serde(default)]
    pub main_pan: f32,
    #[serde(default = "crate::serde_util::yes")]
    pub main_on: bool,
    /// Balance into the lines and out of them. The input and output levels act on the wet
    /// signal only.
    #[serde(default)]
    pub input_pan: f32,
    #[serde(default)]
    pub output_pan: f32,
    /// The lines carry mid and side rather than left and right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mid_side: bool,
    /// Quieten a loop that rings by itself once the input has been silent a while.
    #[serde(default = "crate::serde_util::yes")]
    pub auto_mute: bool,
    /// Each loop effect switched on apart from its amount.
    #[serde(default = "crate::serde_util::yes")]
    pub drive_on: bool,
    #[serde(default = "crate::serde_util::yes")]
    pub lofi_on: bool,
    #[serde(default = "crate::serde_util::yes")]
    pub diffuse_on: bool,
    #[serde(default = "crate::serde_util::yes")]
    pub dynamics_on: bool,
    #[serde(default = "crate::serde_util::yes")]
    pub pitch_on: bool,
}

fn three_sixteenths() -> f32 {
    0.75
}

fn time_right() -> f32 {
    375.0
}

fn no_taps() -> [Tap; TAPS] {
    [Tap::default(); TAPS]
}

fn first_filter() -> [EchoFilter; FILTERS] {
    let mut f = [EchoFilter::default(); FILTERS];
    f[0].used = true;
    f
}

impl Default for Delay {
    fn default() -> Self {
        Delay {
            sync: true,
            beats: 0.75,
            time_ms: 375.0,
            offset: 1.0,
            spread: 1.0,
            reading: Reading::Tape,
            feedback: 0.35,
            feedback_pan: 0.0,
            cross: 0.0,
            ping_pong: false,
            start_right: false,
            invert_left: false,
            invert_right: false,
            freeze: 0.0,
            width: 1.0,
            mix: 0.25,
            input_db: 0.0,
            output_db: 0.0,
            drive: 0.0,
            lofi: 0.0,
            diffuse: 0.0,
            dynamics: 0.0,
            pitch: 0.0,
            mirror: false,
            pitch_in_loop: true,
            routing: Routing::Serial,
            taps: [Tap::default(); TAPS],
            filters: first_filter(),
            link: true,
            beats_right: three_sixteenths(),
            time_ms_right: time_right(),
            offset_right: 1.0,
            tap_delay: false,
            high_quality: true,
            wet_db: 0.0,
            wet_pan: 0.0,
            main_db: 0.0,
            main_pan: 0.0,
            main_on: true,
            input_pan: 0.0,
            output_pan: 0.0,
            mid_side: false,
            auto_mute: true,
            drive_on: true,
            lofi_on: true,
            diffuse_on: true,
            dynamics_on: true,
            pitch_on: true,
        }
    }
}

impl Delay {
    pub fn frozen(&self) -> bool {
        self.freeze >= 0.5
    }

    /// Whether the pitch shifter is working.
    pub fn pitched(&self) -> bool {
        self.pitch_on && self.pitch.abs() > 1e-3
    }

    /// The left and right lines' times in seconds at `bpm`, at least 45 ms while pitched.
    pub fn seconds(&self, bpm: f32) -> [f32; 2] {
        let shortest = if self.pitched() { 0.045 } else { 0.005 };
        let left = if self.sync { self.beats * self.offset * 60.0 / bpm.max(1.0) } else { self.time_ms * 0.001 };
        let left = left.clamp(shortest, LONGEST);
        let right = match (self.link, self.sync) {
            (true, _) => left * self.spread,
            (false, true) => self.beats_right * self.offset_right * 60.0 / bpm.max(1.0),
            (false, false) => self.time_ms_right * 0.001,
        };
        [left, right.clamp(shortest, LONGEST)]
    }

    /// The first unused tap, placed at `time`.
    pub fn add_tap(&mut self, time: f32) -> Option<usize> {
        let i = self.taps.iter().position(|t| !t.used)?;
        self.taps[i] = Tap { used: true, time: time.clamp(0.0, 1.0), ..Tap::default() };
        Some(i)
    }

    pub fn add_filter(&mut self, shape: EchoShape, freq: f32) -> Option<usize> {
        let i = self.filters.iter().position(|f| !f.used)?;
        self.filters[i] = EchoFilter { used: true, shape, freq, ..EchoFilter::default() };
        Some(i)
    }

    /// Spread `n` taps evenly along the line, rising in level towards the main echo.
    pub fn even_taps(&mut self, n: usize) {
        self.taps = [Tap::default(); TAPS];
        let n = n.min(TAPS);
        for (i, tap) in self.taps.iter_mut().take(n).enumerate() {
            let t = (i + 1) as f32 / (n + 1) as f32;
            *tap = Tap { used: true, time: t, level_db: -18.0 * (1.0 - t), pan: if i % 2 == 0 { -0.5 } else { 0.5 }, ..Tap::default() };
        }
    }
}

const BASE: [Param; 26] = [
    p("Time", 0.0625, 16.0, 0.75, Unit::Beats, true),
    p("Time ms", 5.0, 4000.0, 375.0, Unit::Ms, true),
    p("Offset", 0.5, 2.0, 1.0, Unit::Percent, false),
    p("Spread", 0.25, 4.0, 1.0, Unit::Percent, true),
    p("Feedback", 0.0, 2.0, 0.35, Unit::Percent, false),
    p("Feedback pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Cross", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Lo-fi", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Diffuse", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Dynamics", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Pitch", -12.0, 12.0, 0.0, Unit::Plain, false),
    p("Input", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Output", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Right time", 0.0625, 16.0, 0.75, Unit::Beats, true),
    p("Right time ms", 5.0, 4000.0, 375.0, Unit::Ms, true),
    p("Right offset", 0.5, 2.0, 1.0, Unit::Percent, false),
    p("Freeze", 0.0, 1.0, 0.0, Unit::Plain, false),
    p("Wet", -36.0, 12.0, 0.0, Unit::Db, false),
    p("Wet pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Main level", -60.0, 6.0, 0.0, Unit::Db, false),
    p("Main pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Input pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Output pan", -1.0, 1.0, 0.0, Unit::Plain, false),
];
const TAP: [Param; 3] = [p("Time", 0.0, 1.0, 0.5, Unit::Percent, false), p("Level", -60.0, 6.0, -6.0, Unit::Db, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)];
const FILTER: [Param; 4] = [p("Freq", 20.0, 20_000.0, 6000.0, Unit::Hz, true), p("Gain", -24.0, 24.0, 0.0, Unit::Db, false), p("Q", 0.1, 18.0, 0.707, Unit::Plain, true), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)];

pub const TAP_START: usize = BASE.len();
pub const FILTER_START: usize = TAP_START + TAPS * TAP.len();

pub static PARAMS: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = BASE.to_vec();
    v.extend((0..TAPS).flat_map(|t| TAP.iter().map(move |p| Param { name: Box::leak(format!("Tap {} {}", t + 1, p.name).into_boxed_str()), ..*p })));
    v.extend((0..FILTERS).flat_map(|f| FILTER.iter().map(move |p| Param { name: Box::leak(format!("Filter {} {}", f + 1, p.name).into_boxed_str()), ..*p })));
    v
});

impl Delay {
    fields! { $
        pub(super) fn (this, i) {
            if i < TAP_START {
                let d = this;
                return [
                    r!(d.beats),
                    r!(d.time_ms),
                    r!(d.offset),
                    r!(d.spread),
                    r!(d.feedback),
                    r!(d.feedback_pan),
                    r!(d.cross),
                    r!(d.width),
                    r!(d.mix),
                    r!(d.drive),
                    r!(d.lofi),
                    r!(d.diffuse),
                    r!(d.dynamics),
                    r!(d.pitch),
                    r!(d.input_db),
                    r!(d.output_db),
                    r!(d.beats_right),
                    r!(d.time_ms_right),
                    r!(d.offset_right),
                    r!(d.freeze),
                    r!(d.wet_db),
                    r!(d.wet_pan),
                    r!(d.main_db),
                    r!(d.main_pan),
                    r!(d.input_pan),
                    r!(d.output_pan),
                ]
                .into_iter()
                .nth(i);
            }
            if i < FILTER_START {
                let j = i - TAP_START;
                let t = at!(this.taps, j / TAP.len())?;
                return [r!(t.time), r!(t.level_db), r!(t.pan)].into_iter().nth(j % TAP.len());
            }
            let j = i - FILTER_START;
            let f = at!(this.filters, j / FILTER.len())?;
            [r!(f.freq), r!(f.gain_db), r!(f.q), r!(f.pan)].into_iter().nth(j % FILTER.len())
        }
    }
}
