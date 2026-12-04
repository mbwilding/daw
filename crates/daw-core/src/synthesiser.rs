//! The Synthesiser: three wavetable oscillators, a sub and a noise source through two filters,
//! moved by envelopes, LFOs and macros through a modulation matrix.

use crate::fx::{Param, Unit};
use crate::modulation::Lfo;
use serde::{Deserialize, Serialize};

pub const OSCS: usize = 3;
pub const FILTERS: usize = 2;
pub const ENVS: usize = 4;
pub const LFOS: usize = 10;
pub const MACROS: usize = 8;
pub const ROUTES: usize = 64;
pub const UNISON: usize = 16;
pub const VOICES: usize = 32;

/// The built-in wavetables, each a sweep of shapes from its start to its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Table {
    /// Sine, triangle, saw, square.
    #[default]
    Basic,
    /// A pulse narrowing from square.
    Pulse,
    /// Harmonics added one at a time.
    Harmonics,
    /// A voice moving through its vowels.
    Formant,
    /// A saw hard synced ever higher.
    Sync,
    /// Two operators, the modulation rising.
    Fm,
    /// Organ drawbars pulled out in turn.
    Organ,
    /// Stepped, folded digital shapes.
    Digital,
}

impl Table {
    pub const ALL: [Table; 8] = [Table::Basic, Table::Pulse, Table::Harmonics, Table::Formant, Table::Sync, Table::Fm, Table::Organ, Table::Digital];

    pub fn name(self) -> &'static str {
        match self {
            Table::Basic => "Basic shapes",
            Table::Pulse => "Pulse",
            Table::Harmonics => "Harmonics",
            Table::Formant => "Formant",
            Table::Sync => "Sync",
            Table::Fm => "FM",
            Table::Organ => "Organ",
            Table::Digital => "Digital",
        }
    }
}

/// How an oscillator bends its cycle before reading it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Warp {
    #[default]
    Off,
    Sync,
    BendPlus,
    BendMinus,
    Pwm,
    Asym,
    Mirror,
    Flip,
    Quantise,
    /// Frequency modulation from the oscillator before it.
    Fm,
    /// Amplitude modulation from the oscillator before it.
    Am,
    Ring,
}

impl Warp {
    pub const ALL: [Warp; 12] = [Warp::Off, Warp::Sync, Warp::BendPlus, Warp::BendMinus, Warp::Pwm, Warp::Asym, Warp::Mirror, Warp::Flip, Warp::Quantise, Warp::Fm, Warp::Am, Warp::Ring];

    pub fn name(self) -> &'static str {
        match self {
            Warp::Off => "Off",
            Warp::Sync => "Sync",
            Warp::BendPlus => "Bend +",
            Warp::BendMinus => "Bend −",
            Warp::Pwm => "PWM",
            Warp::Asym => "Asym",
            Warp::Mirror => "Mirror",
            Warp::Flip => "Flip",
            Warp::Quantise => "Quantise",
            Warp::Fm => "FM",
            Warp::Am => "AM",
            Warp::Ring => "Ring",
        }
    }
}

/// Which filters a source plays through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Send {
    #[default]
    A,
    B,
    Both,
    /// Straight to the output, past the filters.
    Direct,
}

impl Send {
    pub const ALL: [Send; 4] = [Send::A, Send::B, Send::Both, Send::Direct];

    pub fn name(self) -> &'static str {
        match self {
            Send::A => "Filter A",
            Send::B => "Filter B",
            Send::Both => "Both filters",
            Send::Direct => "Direct",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Osc {
    pub on: bool,
    pub table: Table,
    /// Where in the table it reads, from its first shape to its last.
    pub position: f32,
    pub level: f32,
    pub pan: f32,
    pub octave: i8,
    pub semitones: f32,
    /// Cents.
    pub fine: f32,
    pub unison: u8,
    /// How far the unison voices spread, from 0 to 1 (a semitone each way).
    pub detune: f32,
    /// The outer unison voices against the centre ones.
    pub blend: f32,
    pub width: f32,
    /// Where each cycle starts, 0 to 1.
    pub phase: f32,
    /// Start each note at a random phase instead.
    pub random_phase: bool,
    pub warps: [Warp; 2],
    pub warp_amounts: [f32; 2],
    pub send: Send,
}

impl Default for Osc {
    fn default() -> Self {
        Osc {
            on: false,
            table: Table::Basic,
            position: 2.0 / 3.0,
            level: 0.75,
            pan: 0.0,
            octave: 0,
            semitones: 0.0,
            fine: 0.0,
            unison: 1,
            detune: 0.25,
            blend: 0.75,
            width: 1.0,
            phase: 0.0,
            random_phase: true,
            warps: [Warp::Off; 2],
            warp_amounts: [0.0; 2],
            send: Send::A,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum SubShape {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
}

impl SubShape {
    pub const ALL: [SubShape; 4] = [SubShape::Sine, SubShape::Triangle, SubShape::Saw, SubShape::Square];

    pub fn name(self) -> &'static str {
        match self {
            SubShape::Sine => "Sine",
            SubShape::Triangle => "Triangle",
            SubShape::Saw => "Saw",
            SubShape::Square => "Square",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sub {
    pub on: bool,
    pub shape: SubShape,
    /// Octaves below the note, 0 to 2.
    pub octave: u8,
    pub level: f32,
    pub pan: f32,
    pub send: Send,
}

impl Default for Sub {
    fn default() -> Self {
        Sub { on: false, shape: SubShape::Sine, octave: 1, level: 0.6, pan: 0.0, send: Send::Direct }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum NoiseColour {
    #[default]
    White,
    Pink,
    Brown,
    /// Sparse clicks, like dust on vinyl.
    Crackle,
}

impl NoiseColour {
    pub const ALL: [NoiseColour; 4] = [NoiseColour::White, NoiseColour::Pink, NoiseColour::Brown, NoiseColour::Crackle];

    pub fn name(self) -> &'static str {
        match self {
            NoiseColour::White => "White",
            NoiseColour::Pink => "Pink",
            NoiseColour::Brown => "Brown",
            NoiseColour::Crackle => "Crackle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Noise {
    pub on: bool,
    pub colour: NoiseColour,
    pub level: f32,
    pub pan: f32,
    pub send: Send,
}

impl Default for Noise {
    fn default() -> Self {
        Noise { on: false, colour: NoiseColour::White, level: 0.3, pan: 0.0, send: Send::A }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum FilterKind {
    #[default]
    LowPass24,
    LowPass12,
    HighPass24,
    HighPass12,
    BandPass,
    Notch,
    Ladder,
    CombPlus,
    CombMinus,
    Formant,
    Phaser,
    Diffuser,
}

impl FilterKind {
    pub const ALL: [FilterKind; 12] = [
        FilterKind::LowPass24,
        FilterKind::LowPass12,
        FilterKind::HighPass24,
        FilterKind::HighPass12,
        FilterKind::BandPass,
        FilterKind::Notch,
        FilterKind::Ladder,
        FilterKind::CombPlus,
        FilterKind::CombMinus,
        FilterKind::Formant,
        FilterKind::Phaser,
        FilterKind::Diffuser,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FilterKind::LowPass24 => "Low pass 24",
            FilterKind::LowPass12 => "Low pass 12",
            FilterKind::HighPass24 => "High pass 24",
            FilterKind::HighPass12 => "High pass 12",
            FilterKind::BandPass => "Band pass",
            FilterKind::Notch => "Notch",
            FilterKind::Ladder => "Ladder",
            FilterKind::CombPlus => "Comb +",
            FilterKind::CombMinus => "Comb −",
            FilterKind::Formant => "Formant",
            FilterKind::Phaser => "Phaser",
            FilterKind::Diffuser => "Diffuser",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Filter {
    pub on: bool,
    pub kind: FilterKind,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    /// Drive the input only, keeping the resonance clean.
    pub clean: bool,
    pub mix: f32,
    pub pan: f32,
    /// How far the cutoff follows the note, 0 to 1.
    pub key_track: f32,
}

impl Default for Filter {
    fn default() -> Self {
        Filter { on: false, kind: FilterKind::LowPass24, cutoff: 3000.0, resonance: 0.2, drive: 0.0, clean: false, mix: 1.0, pan: 0.0, key_track: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum FilterRouting {
    #[default]
    Serial,
    Parallel,
}

impl FilterRouting {
    pub const ALL: [FilterRouting; 2] = [FilterRouting::Serial, FilterRouting::Parallel];

    pub fn name(self) -> &'static str {
        match self {
            FilterRouting::Serial => "Serial",
            FilterRouting::Parallel => "Parallel",
        }
    }
}

/// Times in seconds, sustain as a level from 0 to 1, curves from −1 (fast start) to 1 (slow).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Env {
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
}

impl Default for Env {
    fn default() -> Self {
        Env { attack: 0.005, hold: 0.0, decay: 1.0, sustain: 1.0, release: 0.2, attack_curve: 0.0, decay_curve: -0.5, release_curve: -0.5 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum LfoMode {
    /// Runs on its own, shared by every note.
    #[default]
    Free,
    /// Starts again on each note.
    Trigger,
    /// Runs once per note, then holds its end.
    Envelope,
}

impl LfoMode {
    pub const ALL: [LfoMode; 3] = [LfoMode::Free, LfoMode::Trigger, LfoMode::Envelope];

    pub fn name(self) -> &'static str {
        match self {
            LfoMode::Free => "Free",
            LfoMode::Trigger => "Trigger",
            LfoMode::Envelope => "Envelope",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Chaos {
    /// The drawn steps.
    #[default]
    Off,
    Lorenz,
    Rossler,
}

impl Chaos {
    pub const ALL: [Chaos; 3] = [Chaos::Off, Chaos::Lorenz, Chaos::Rossler];

    pub fn name(self) -> &'static str {
        match self {
            Chaos::Off => "Drawn",
            Chaos::Lorenz => "Lorenz",
            Chaos::Rossler => "Rössler",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SynthLfo {
    /// Its shape, rate and sync, as the effects' LFOs have them.
    pub lfo: Lfo,
    pub mode: LfoMode,
    pub chaos: Chaos,
    /// How long it takes to fade in after a note starts, in seconds.
    pub rise: f32,
}

impl Default for SynthLfo {
    fn default() -> Self {
        SynthLfo { lfo: Lfo::default(), mode: LfoMode::Trigger, chaos: Chaos::Off, rise: 0.0 }
    }
}

/// What moves a parameter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ModSource {
    #[default]
    Velocity,
    Note,
    ModWheel,
    Aftertouch,
    PitchBend,
    /// MPE timbre, CC 74.
    Timbre,
    /// A new random value each note.
    Random,
    Env(u8),
    Lfo(u8),
    Macro(u8),
}

impl ModSource {
    pub fn all() -> Vec<ModSource> {
        let mut v = vec![ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Timbre, ModSource::Random];
        v.extend((0..ENVS as u8).map(ModSource::Env));
        v.extend((0..LFOS as u8).map(ModSource::Lfo));
        v.extend((0..MACROS as u8).map(ModSource::Macro));
        v
    }

    pub fn label(self) -> String {
        match self {
            ModSource::Velocity => "Velocity".into(),
            ModSource::Note => "Note".into(),
            ModSource::ModWheel => "Mod wheel".into(),
            ModSource::Aftertouch => "Aftertouch".into(),
            ModSource::PitchBend => "Pitch bend".into(),
            ModSource::Timbre => "Timbre".into(),
            ModSource::Random => "Random".into(),
            ModSource::Env(i) => format!("Env {}", i + 1),
            ModSource::Lfo(i) => format!("LFO {}", i + 1),
            ModSource::Macro(i) => format!("Macro {}", i + 1),
        }
    }

    /// Whether it swings either side of zero rather than from 0 to 1.
    pub fn bipolar(self) -> bool {
        matches!(self, ModSource::PitchBend | ModSource::Lfo(_))
    }
}

/// One link of the matrix: a source moving a parameter by an amount.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Route {
    pub on: bool,
    pub source: ModSource,
    /// The parameter it moves, by its index in [`Synthesiser::params`].
    pub target: u16,
    /// −1 to 1, in units of the parameter's whole range.
    pub amount: f32,
    /// A second source scaling the first.
    pub aux: Option<ModSource>,
    /// Bend the source before it's applied: below zero faster at first, above slower.
    pub curve: f32,
    /// Swing a 0 to 1 source either side of zero.
    pub bipolar: bool,
}

impl Route {
    pub fn new(source: ModSource, target: u16, amount: f32) -> Route {
        Route { on: true, source, target, amount, aux: None, curve: 0.0, bipolar: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Voicing {
    pub polyphony: u8,
    /// One note at a time.
    pub mono: bool,
    /// In mono, a note played over another glides without starting the envelopes again.
    pub legato: bool,
    /// Glide every note, not only overlapping ones.
    pub always_glide: bool,
    /// How much harder notes play louder, 0 to 1.
    pub velocity: f32,
    /// The pitch wheel's reach each way in semitones.
    pub bend_range: f32,
}

impl Default for Voicing {
    fn default() -> Self {
        Voicing { polyphony: 16, mono: false, legato: false, always_glide: false, velocity: 0.7, bend_range: 2.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Synthesiser {
    pub oscs: [Osc; OSCS],
    pub sub: Sub,
    pub noise: Noise,
    pub filters: [Filter; FILTERS],
    pub routing: FilterRouting,
    /// The first shapes every note's level.
    pub envs: [Env; ENVS],
    pub lfos: Vec<SynthLfo>,
    pub macros: [f32; MACROS],
    pub matrix: Vec<Route>,
    pub voicing: Voicing,
    /// Seconds a glide takes.
    pub glide: f32,
    pub gain_db: f32,
}

impl Default for Synthesiser {
    fn default() -> Self {
        let mut oscs = [Osc::default(); OSCS];
        oscs[0].on = true;
        let mut filters = [Filter::default(); FILTERS];
        filters[0] = Filter { on: true, ..Filter::default() };
        let mut envs = [Env::default(); ENVS];
        envs[1] = Env { attack: 0.002, decay: 0.5, sustain: 0.2, release: 0.3, ..Env::default() };
        Synthesiser {
            oscs,
            sub: Sub::default(),
            noise: Noise::default(),
            filters,
            routing: FilterRouting::Serial,
            envs,
            lfos: vec![SynthLfo::default(); LFOS],
            macros: [0.0; MACROS],
            matrix: vec![Route::new(ModSource::Env(1), (FILTER_START + FILTER_CUTOFF) as u16, 0.3)],
            voicing: Voicing::default(),
            glide: 0.0,
            gain_db: -6.0,
        }
    }
}

const OSC: [Param; 11] = [
    p("Position", 0.0, 1.0, 2.0 / 3.0, Unit::Percent, false),
    p("Level", 0.0, 1.0, 0.75, Unit::Percent, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Semitones", -24.0, 24.0, 0.0, Unit::Plain, false),
    p("Fine", -100.0, 100.0, 0.0, Unit::Plain, false),
    p("Detune", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Blend", 0.0, 1.0, 0.75, Unit::Percent, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Phase", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Warp", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Warp 2", 0.0, 1.0, 0.0, Unit::Percent, false),
];
const SUB: [Param; 2] = [p("Level", 0.0, 1.0, 0.6, Unit::Percent, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)];
const NOISE: [Param; 2] = [p("Level", 0.0, 1.0, 0.3, Unit::Percent, false), p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false)];
const FILTER: [Param; 6] = [
    p("Cutoff", 20.0, 20_000.0, 3000.0, Unit::Hz, true),
    p("Resonance", 0.0, 1.0, 0.2, Unit::Percent, false),
    p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Key track", 0.0, 1.0, 0.0, Unit::Percent, false),
];
const ENV: [Param; 5] = [
    p("Attack", 0.0, 10.0, 0.005, Unit::Secs, false),
    p("Hold", 0.0, 10.0, 0.0, Unit::Secs, false),
    p("Decay", 0.001, 20.0, 1.0, Unit::Secs, true),
    p("Sustain", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Release", 0.001, 20.0, 0.2, Unit::Secs, true),
];
const LFO: [Param; 2] = [p("Rate", 0.01, 1000.0, 1.0, Unit::Hz, true), p("Rise", 0.0, 10.0, 0.0, Unit::Secs, false)];

pub const OSC_START: usize = 0;
pub const SUB_START: usize = OSC_START + OSCS * OSC.len();
pub const NOISE_START: usize = SUB_START + 2;
pub const FILTER_START: usize = NOISE_START + 2;
pub const ENV_START: usize = FILTER_START + FILTERS * FILTER.len();
pub const LFO_START: usize = ENV_START + ENVS * ENV.len();
pub const MACRO_START: usize = LFO_START + LFOS * LFO.len();
pub const GLIDE: usize = MACRO_START + MACROS;
pub const GAIN: usize = GLIDE + 1;
pub const PARAM_COUNT: usize = GAIN + 1;
pub const OSC_PARAMS: usize = OSC.len();
pub const FILTER_PARAMS: usize = FILTER.len();
pub const ENV_PARAMS: usize = ENV.len();
pub const LFO_PARAMS: usize = LFO.len();
pub const OSC_POSITION: usize = 0;
pub const OSC_SEMITONES: usize = 3;
pub const OSC_FINE: usize = 4;
pub const FILTER_CUTOFF: usize = 0;

const fn p(name: &'static str, min: f32, max: f32, default: f32, unit: Unit, log: bool) -> Param {
    Param { name, min, max, default, unit, log }
}

pub static PARAMS: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let named = |prefix: String, p: &Param| Param { name: Box::leak(format!("{prefix} {}", p.name).into_boxed_str()), ..*p };
    let mut v = Vec::new();
    for o in 0..OSCS {
        v.extend(OSC.iter().map(|p| named(format!("Osc {}", (b'A' + o as u8) as char), p)));
    }
    v.extend(SUB.iter().map(|p| named("Sub".into(), p)));
    v.extend(NOISE.iter().map(|p| named("Noise".into(), p)));
    for f in 0..FILTERS {
        v.extend(FILTER.iter().map(|p| named(format!("Filter {}", (b'A' + f as u8) as char), p)));
    }
    for e in 0..ENVS {
        v.extend(ENV.iter().map(|p| named(format!("Env {}", e + 1), p)));
    }
    for l in 0..LFOS {
        v.extend(LFO.iter().map(|p| named(format!("LFO {}", l + 1), p)));
    }
    v.extend((0..MACROS).map(|m| Param { name: Box::leak(format!("Macro {}", m + 1).into_boxed_str()), min: 0.0, max: 1.0, default: 0.0, unit: Unit::Percent, log: false }));
    v.push(p("Glide", 0.0, 5.0, 0.0, Unit::Secs, false));
    v.push(p("Gain", -48.0, 12.0, -6.0, Unit::Db, false));
    v
});

macro_rules! field {
    ($s:expr, $i:expr, $($m:tt)*) => {{
        let i = $i;
        if i < SUB_START {
            let o = & $($m)* $s.oscs[(i / OSC.len()).min(OSCS - 1)];
            match i % OSC.len() {
                9 => Some(& $($m)* o.warp_amounts[0]),
                10 => Some(& $($m)* o.warp_amounts[1]),
                k => [& $($m)* o.position, & $($m)* o.level, & $($m)* o.pan, & $($m)* o.semitones, & $($m)* o.fine, & $($m)* o.detune, & $($m)* o.blend, & $($m)* o.width, & $($m)* o.phase].into_iter().nth(k),
            }
        } else if i < NOISE_START {
            [& $($m)* $s.sub.level, & $($m)* $s.sub.pan].into_iter().nth(i - SUB_START)
        } else if i < FILTER_START {
            [& $($m)* $s.noise.level, & $($m)* $s.noise.pan].into_iter().nth(i - NOISE_START)
        } else if i < ENV_START {
            let j = i - FILTER_START;
            let f = & $($m)* $s.filters[(j / FILTER.len()).min(FILTERS - 1)];
            [& $($m)* f.cutoff, & $($m)* f.resonance, & $($m)* f.drive, & $($m)* f.mix, & $($m)* f.pan, & $($m)* f.key_track].into_iter().nth(j % FILTER.len())
        } else if i < LFO_START {
            let j = i - ENV_START;
            let e = & $($m)* $s.envs[(j / ENV.len()).min(ENVS - 1)];
            [& $($m)* e.attack, & $($m)* e.hold, & $($m)* e.decay, & $($m)* e.sustain, & $($m)* e.release].into_iter().nth(j % ENV.len())
        } else if i < MACRO_START {
            let j = i - LFO_START;
            match $s.lfos.get(j / LFO.len()) {
                Some(_) => {
                    let l = & $($m)* $s.lfos[j / LFO.len()];
                    [& $($m)* l.lfo.rate_hz, & $($m)* l.rise].into_iter().nth(j % LFO.len())
                }
                None => None,
            }
        } else if i < GLIDE {
            match i - MACRO_START {
                k if k < MACROS => Some(& $($m)* $s.macros[k]),
                _ => None,
            }
        } else if i == GLIDE {
            Some(& $($m)* $s.glide)
        } else if i == GAIN {
            Some(& $($m)* $s.gain_db)
        } else {
            None
        }
    }};
}

impl Synthesiser {
    pub fn params() -> &'static [Param] {
        &PARAMS
    }

    pub fn get(&self, i: usize) -> Option<f32> {
        field!(self, i,).copied()
    }

    /// Set parameter `i`, clamped to its range.
    pub fn set(&mut self, i: usize, value: f32) {
        let Some(p) = PARAMS.get(i).copied() else { return };
        if let Some(v) = field!(self, i, mut) {
            *v = value.clamp(p.min, p.max);
        }
    }

    /// Every parameter's value, by index.
    pub fn values(&self) -> [f32; PARAM_COUNT] {
        std::array::from_fn(|i| self.get(i).unwrap_or(0.0))
    }

    /// The first free matrix slot, linking `source` to parameter `target`.
    pub fn connect(&mut self, source: ModSource, target: u16, amount: f32) -> Option<usize> {
        if let Some(i) = self.matrix.iter().position(|r| r.source == source && r.target == target) {
            return Some(i);
        }
        if self.matrix.len() >= ROUTES || target as usize >= PARAMS.len() {
            return None;
        }
        self.matrix.push(Route::new(source, target, amount));
        Some(self.matrix.len() - 1)
    }

    /// A simple patch: one oscillator through one filter that `env_amount` of the second
    /// envelope opens.
    pub fn patch(osc: Osc, filter: Filter, env_amount: f32, amp: Env, filter_env: Env, gain_db: f32) -> Synthesiser {
        let mut s = Synthesiser::default();
        s.oscs[0] = Osc { on: true, ..osc };
        s.filters[0] = Filter { on: true, ..filter };
        s.envs[0] = amp;
        s.envs[1] = filter_env;
        s.matrix = vec![Route::new(ModSource::Env(1), (FILTER_START + FILTER_CUTOFF) as u16, env_amount)];
        s.gain_db = gain_db;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_a_field_starting_at_its_default() {
        let s = Synthesiser::default();
        let values = s.values();
        assert_eq!(values.len(), PARAMS.len());
        for (i, p) in PARAMS.iter().enumerate() {
            if p.name.starts_with("Env 2") {
                continue;
            }
            assert!((values[i] - p.default).abs() < 1e-4, "{} is {} not {}", p.name, values[i], p.default);
        }
        assert_eq!(PARAMS.len(), PARAM_COUNT);
        let mut s = s;
        s.set(GAIN, 100.0);
        assert_eq!(s.get(GAIN), Some(12.0));
        assert_eq!(PARAMS[FILTER_START + FILTER_CUTOFF].name, "Filter A Cutoff");
    }

    #[test]
    fn the_matrix_links_once_and_holds_at_most_its_slots() {
        let mut s = Synthesiser { matrix: Vec::new(), ..Synthesiser::default() };
        assert_eq!(s.connect(ModSource::Lfo(0), 0, 0.5), Some(0));
        assert_eq!(s.connect(ModSource::Lfo(0), 0, 0.2), Some(0));
        for t in 1..ROUTES as u16 {
            s.connect(ModSource::Macro(0), t, 0.1);
        }
        assert_eq!(s.connect(ModSource::Macro(1), 0, 0.1), None);
    }
}
