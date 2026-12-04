//! The reverb's settings: a space and how fast it decays, shaped per frequency, with an EQ
//! after it.

use super::{FilterShape, Param, Placement, Slot, Unit, p, placed};
use serde::{Deserialize, Serialize};

pub const DECAY_BANDS: usize = 6;
pub const POST_BANDS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReverbStyle {
    /// Clean and even, for most things.
    #[default]
    Modern,
    /// Grainier, darker and moving, like old hardware.
    Vintage,
    /// Dense from the first moment and bright, like a plate.
    Plate,
}

impl ReverbStyle {
    pub const ALL: [ReverbStyle; 3] = [ReverbStyle::Modern, ReverbStyle::Vintage, ReverbStyle::Plate];

    pub const fn name(self) -> &'static str {
        match self {
            ReverbStyle::Modern => "Modern",
            ReverbStyle::Vintage => "Vintage",
            ReverbStyle::Plate => "Plate",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum DecayShape {
    #[default]
    Bell,
    LowShelf,
    HighShelf,
    Notch,
}

impl DecayShape {
    pub const ALL: [DecayShape; 4] = [DecayShape::Bell, DecayShape::LowShelf, DecayShape::HighShelf, DecayShape::Notch];

    pub const fn name(self) -> &'static str {
        match self {
            DecayShape::Bell => "Bell",
            DecayShape::LowShelf => "Low shelf",
            DecayShape::HighShelf => "High shelf",
            DecayShape::Notch => "Notch",
        }
    }
}

/// A band of the decay EQ: how much longer or shorter the tail rings around a frequency.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DecayBand {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    pub shape: DecayShape,
    pub freq: f32,
    /// The decay time here against the rest: 2 rings twice as long.
    pub ratio: f32,
    pub q: f32,
}

impl Default for DecayBand {
    fn default() -> Self {
        DecayBand { used: false, on: true, shape: DecayShape::Bell, freq: 1000.0, ratio: 1.0, q: 1.0 }
    }
}

impl Slot for DecayBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

/// A band of the EQ after the reverb.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PostBand {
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

impl Default for PostBand {
    fn default() -> Self {
        PostBand { used: false, on: true, shape: FilterShape::Bell, freq: 1000.0, gain_db: 0.0, q: 0.71, slope: 12, placement: Placement::Stereo }
    }
}

impl Slot for PostBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Reverb {
    pub style: ReverbStyle,
    /// How long the tail takes to fall 60 dB in seconds, which also sizes the room.
    pub space: f32,
    /// The decay against the room's own: 2 rings twice as long in the same room.
    pub decay_rate: f32,
    pub predelay_ms: f32,
    /// Predelay in beats, following the tempo.
    pub predelay_sync: bool,
    pub predelay_beats: f32,
    /// How lively the tail moves: still and smooth at 0, swirling at 1.
    pub character: f32,
    /// How much body the early part has.
    pub thickness: f32,
    /// How far away it sounds: less early sound and a softer start.
    pub distance: f32,
    /// How fast the highs die away against the rest, from dark to bright.
    pub brightness: f32,
    pub width: f32,
    /// How far the tail ducks while the input plays.
    pub ducking: f32,
    /// Cut the tail short once the input stops.
    pub gate: bool,
    pub gate_hold_ms: f32,
    pub gate_sync: bool,
    pub gate_beats: f32,
    /// Hold the tail forever, taking nothing new.
    pub freeze: bool,
    pub mix: f32,
    pub input_db: f32,
    pub output_db: f32,
    /// Make up the post EQ's change in level.
    pub auto_gain: bool,
    #[serde(with = "placed", default = "no_decay")]
    #[schemars(with = "Vec<placed::Placed<DecayBand>>")]
    pub decay: [DecayBand; DECAY_BANDS],
    #[serde(with = "placed", default = "no_post")]
    #[schemars(with = "Vec<placed::Placed<PostBand>>")]
    pub post: [PostBand; POST_BANDS],
}

fn no_decay() -> [DecayBand; DECAY_BANDS] {
    [DecayBand::default(); DECAY_BANDS]
}

fn no_post() -> [PostBand; POST_BANDS] {
    [PostBand::default(); POST_BANDS]
}

impl Default for Reverb {
    fn default() -> Self {
        Reverb {
            style: ReverbStyle::Modern,
            space: 2.0,
            decay_rate: 1.0,
            predelay_ms: 12.0,
            predelay_sync: false,
            predelay_beats: 0.125,
            character: 0.3,
            thickness: 0.5,
            distance: 0.3,
            brightness: 0.0,
            width: 1.0,
            ducking: 0.0,
            gate: false,
            gate_hold_ms: 200.0,
            gate_sync: false,
            gate_beats: 1.0,
            freeze: false,
            mix: 0.25,
            input_db: 0.0,
            output_db: 0.0,
            auto_gain: false,
            decay: no_decay(),
            post: no_post(),
        }
    }
}

impl Reverb {
    /// The tail's decay time in seconds, before the decay EQ.
    pub fn decay_secs(&self) -> f32 {
        (self.space * self.decay_rate).clamp(0.05, 40.0)
    }

    pub fn predelay_secs(&self, bpm: f32) -> f32 {
        if self.predelay_sync { self.predelay_beats * 60.0 / bpm.max(1.0) } else { self.predelay_ms * 0.001 }.clamp(0.0, 0.5)
    }

    pub fn gate_secs(&self, bpm: f32) -> f32 {
        if self.gate_sync { self.gate_beats * 60.0 / bpm.max(1.0) } else { self.gate_hold_ms * 0.001 }
    }

    pub fn add_decay(&mut self, shape: DecayShape, freq: f32) -> Option<usize> {
        let i = self.decay.iter().position(|b| !b.used)?;
        self.decay[i] = DecayBand { used: true, shape, freq, ..DecayBand::default() };
        Some(i)
    }

    pub fn add_post(&mut self, shape: FilterShape, freq: f32) -> Option<usize> {
        let i = self.post.iter().position(|b| !b.used)?;
        self.post[i] = PostBand { used: true, shape, freq, ..PostBand::default() };
        Some(i)
    }
}

const BASE: [Param; 15] = [
    p("Space", 0.2, 10.0, 2.0, Unit::Secs, true),
    p("Decay rate", 0.25, 4.0, 1.0, Unit::Percent, true),
    p("Predelay", 0.0, 500.0, 12.0, Unit::Ms, false),
    p("Predelay beats", 0.0625, 2.0, 0.125, Unit::Beats, true),
    p("Character", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Thickness", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Distance", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Brightness", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Ducking", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Gate hold", 10.0, 2000.0, 200.0, Unit::Ms, true),
    p("Gate beats", 0.0625, 4.0, 1.0, Unit::Beats, true),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Input", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Output", -36.0, 36.0, 0.0, Unit::Db, false),
];
const DECAY: [Param; 3] = [p("Freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true), p("Decay", 0.25, 4.0, 1.0, Unit::Percent, true), p("Q", 0.1, 10.0, 1.0, Unit::Plain, true)];
const POST: [Param; 3] = [p("Freq", 20.0, 20_000.0, 1000.0, Unit::Hz, true), p("Gain", -30.0, 30.0, 0.0, Unit::Db, false), p("Q", 0.1, 18.0, 0.71, Unit::Plain, true)];

pub const DECAY_START: usize = BASE.len();
pub const POST_START: usize = DECAY_START + DECAY_BANDS * DECAY.len();

pub static PARAMS: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = BASE.to_vec();
    let name = |what: &str, i: usize, p: &Param| Param { name: Box::leak(format!("{what} {} {}", i + 1, p.name).into_boxed_str()), ..*p };
    v.extend((0..DECAY_BANDS).flat_map(|i| DECAY.iter().map(move |p| name("Decay band", i, p))));
    v.extend((0..POST_BANDS).flat_map(|i| POST.iter().map(move |p| name("EQ band", i, p))));
    v
});

impl Reverb {
    fields! { $
        pub(super) fn (this, i) {
            if i < DECAY_START {
                let r = this;
                return [
                    r!(r.space),
                    r!(r.decay_rate),
                    r!(r.predelay_ms),
                    r!(r.predelay_beats),
                    r!(r.character),
                    r!(r.thickness),
                    r!(r.distance),
                    r!(r.brightness),
                    r!(r.width),
                    r!(r.ducking),
                    r!(r.gate_hold_ms),
                    r!(r.gate_beats),
                    r!(r.mix),
                    r!(r.input_db),
                    r!(r.output_db),
                ]
                .into_iter()
                .nth(i);
            }
            if i < POST_START {
                let j = i - DECAY_START;
                let b = at!(this.decay, j / DECAY.len())?;
                return [r!(b.freq), r!(b.ratio), r!(b.q)].into_iter().nth(j % DECAY.len());
            }
            let j = i - POST_START;
            let b = at!(this.post, j / POST.len())?;
            [r!(b.freq), r!(b.gain_db), r!(b.q)].into_iter().nth(j % POST.len())
        }
    }
}
