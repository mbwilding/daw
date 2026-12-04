//! The Synthesiser: three wavetable oscillators, a sub and a noise source through two filters,
//! moved by envelopes, LFOs and macros through a modulation matrix.

use crate::fx::{Param, Unit};
use crate::modulation::Lfo;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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

/// What an oscillator plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum OscMode {
    /// A wavetable: a built-in one, or one cut from its audio file by pitch.
    #[default]
    Wavetable,
    /// Its audio file, pitched by the note against its root.
    Sample,
    /// Short grains of its audio file, layered.
    Granular,
    /// Its audio file's spectrum, resynthesised at the note's pitch.
    Spectral,
    /// Several samples, each played across its own keys and velocities, as from an SFZ file.
    Multisample,
}

impl OscMode {
    pub const ALL: [OscMode; 5] = [OscMode::Wavetable, OscMode::Sample, OscMode::Granular, OscMode::Spectral, OscMode::Multisample];

    pub fn name(self) -> &'static str {
        match self {
            OscMode::Wavetable => "Wavetable",
            OscMode::Sample => "Sample",
            OscMode::Granular => "Granular",
            OscMode::Spectral => "Spectral",
            OscMode::Multisample => "Multisample",
        }
    }

    pub fn needs_audio(self) -> bool {
        !matches!(self, OscMode::Wavetable | OscMode::Multisample)
    }
}

/// One sample of a multisample oscillator and the notes it plays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Region {
    pub path: PathBuf,
    /// The note it sounds at its own pitch.
    pub root: u8,
    pub keys: [u8; 2],
    pub velocities: [u8; 2],
    /// Cents it's tuned by.
    pub tune: f32,
    pub gain_db: f32,
    pub looped: bool,
    /// Where the loop starts and ends, in its frames; the whole sample when none.
    pub loop_frames: Option<[u32; 2]>,
}

impl Region {
    pub fn plays(&self, pitch: u8, velocity: u8) -> bool {
        (self.keys[0]..=self.keys[1]).contains(&pitch) && (self.velocities[0]..=self.velocities[1]).contains(&velocity)
    }
}

/// The fade over each grain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum GrainWindow {
    #[default]
    Hann,
    Triangle,
    /// Quick fades at each end.
    Tukey,
    /// Fast in, slow out.
    Decay,
}

impl GrainWindow {
    pub const ALL: [GrainWindow; 4] = [GrainWindow::Hann, GrainWindow::Triangle, GrainWindow::Tukey, GrainWindow::Decay];

    pub fn name(self) -> &'static str {
        match self {
            GrainWindow::Hann => "Hann",
            GrainWindow::Triangle => "Triangle",
            GrainWindow::Tukey => "Tukey",
            GrainWindow::Decay => "Decay",
        }
    }

    /// The window's level at `t` through the grain.
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            GrainWindow::Hann => 0.5 - 0.5 * (t * std::f32::consts::TAU).cos(),
            GrainWindow::Triangle => 1.0 - (2.0 * t - 1.0).abs(),
            GrainWindow::Tukey => (t.min(1.0 - t) * 8.0).min(1.0),
            GrainWindow::Decay => (t * 40.0).min(1.0) * (1.0 - t).powi(2),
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
    /// Sync with each restart faded in and out, for a smoother edge.
    WindowSync,
    /// Folds the wave back on itself as it's driven past the top.
    Fold,
    /// Rounds the wave over as it's driven harder.
    Drive,
    /// Holds the wave in steps across its cycle.
    Crush,
}

impl Warp {
    pub const ALL: [Warp; 16] = [Warp::Off, Warp::Sync, Warp::WindowSync, Warp::BendPlus, Warp::BendMinus, Warp::Pwm, Warp::Asym, Warp::Mirror, Warp::Flip, Warp::Quantise, Warp::Crush, Warp::Fold, Warp::Drive, Warp::Fm, Warp::Am, Warp::Ring];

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
            Warp::WindowSync => "Window sync",
            Warp::Fold => "Fold",
            Warp::Drive => "Drive",
            Warp::Crush => "Crush",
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
    pub mode: OscMode,
    /// The note a sample plays at its own pitch.
    pub root: u8,
    /// A sample starts again from its position when it reaches its end.
    pub looped: bool,
    pub window: GrainWindow,
    pub grain_ms: f32,
    /// How many grains overlap.
    pub density: f32,
    /// How far each grain's start strays from the position, 0 to 1.
    pub spray: f32,
    /// How far each grain's pitch strays, in semitones.
    pub grain_pitch: f32,
    /// How fast the read point moves through the file: 1 is as recorded, 0 holds it.
    pub scan: f32,
    /// Moves a spectral oscillator's timbre up or down, in semitones.
    pub shift: f32,
    /// A spectral oscillator's lowest and highest frequencies.
    pub low_cut: f32,
    pub high_cut: f32,
    /// Multiplies its pitch, for tuning by ratio: 2 an octave up, 1.5 a fifth.
    pub ratio: f32,
    /// The lowest and highest notes it plays.
    pub keys: [u8; 2],
    /// The softest and hardest velocities it plays.
    pub velocities: [u8; 2],
}

impl Osc {
    /// Whether it sounds for `pitch` played at `velocity`.
    pub fn plays(&self, pitch: u8, velocity: u8) -> bool {
        (self.keys[0]..=self.keys[1]).contains(&pitch) && (self.velocities[0]..=self.velocities[1]).contains(&velocity)
    }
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
            mode: OscMode::Wavetable,
            root: 60,
            looped: false,
            window: GrainWindow::Hann,
            grain_ms: 80.0,
            density: 4.0,
            spray: 0.1,
            grain_pitch: 0.0,
            scan: 0.0,
            shift: 0.0,
            low_cut: 20.0,
            high_cut: 20_000.0,
            ratio: 1.0,
            keys: [0, 127],
            velocities: [1, 127],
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
    /// An oscillator's sound: at audio rate on the oscillators' pitch and the filters' cutoff,
    /// and as its level elsewhere.
    Osc(u8),
    /// A filter's output, as an oscillator's.
    Filter(u8),
}

impl ModSource {
    pub fn all() -> Vec<ModSource> {
        let mut v = vec![ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Timbre, ModSource::Random];
        v.extend((0..ENVS as u8).map(ModSource::Env));
        v.extend((0..LFOS as u8).map(ModSource::Lfo));
        v.extend((0..MACROS as u8).map(ModSource::Macro));
        v.extend((0..OSCS as u8).map(ModSource::Osc));
        v.extend((0..FILTERS as u8).map(ModSource::Filter));
        v
    }

    /// Whether it's a sound, moving pitch and cutoff sample by sample.
    pub fn audio(self) -> bool {
        matches!(self, ModSource::Osc(_) | ModSource::Filter(_))
    }

    /// Whether `target` follows this source sample by sample: an oscillator's pitch or a
    /// filter's cutoff, from a sound.
    pub fn audio_target(self, target: u16) -> bool {
        let t = target as usize;
        self.audio() && ((OSC_START..OSC_START + OSCS * OSC_PARAMS).contains(&t) && matches!((t - OSC_START) % OSC_PARAMS, OSC_SEMITONES | OSC_FINE) || (FILTER_START..FILTER_START + FILTERS * FILTER_PARAMS).contains(&t) && (t - FILTER_START) % FILTER_PARAMS == FILTER_CUTOFF)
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
            ModSource::Osc(i) => format!("Osc {}", ["A", "B", "C"].get(i as usize).unwrap_or(&"?")),
            ModSource::Filter(i) => format!("Filter {}", ["A", "B"].get(i as usize).unwrap_or(&"?")),
        }
    }

    /// Whether it swings either side of zero rather than from 0 to 1.
    pub fn bipolar(self) -> bool {
        matches!(self, ModSource::PitchBend | ModSource::Lfo(_) | ModSource::Osc(_) | ModSource::Filter(_))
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ArpMode {
    #[default]
    Up,
    Down,
    UpDown,
    DownUp,
    Played,
    Random,
    Chord,
}

impl ArpMode {
    pub const ALL: [ArpMode; 7] = [ArpMode::Up, ArpMode::Down, ArpMode::UpDown, ArpMode::DownUp, ArpMode::Played, ArpMode::Random, ArpMode::Chord];

    pub fn name(self) -> &'static str {
        match self {
            ArpMode::Up => "Up",
            ArpMode::Down => "Down",
            ArpMode::UpDown => "Up and down",
            ArpMode::DownUp => "Down and up",
            ArpMode::Played => "As played",
            ArpMode::Random => "Random",
            ArpMode::Chord => "Chord",
        }
    }
}

/// Plays the held notes one after another in time with the song.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Arp {
    pub on: bool,
    pub mode: ArpMode,
    /// Beats each step lasts.
    pub rate: f32,
    /// How many octaves up the pattern climbs before starting again.
    pub octaves: u8,
    /// How much of each step its note holds, 0 to 1.
    pub gate: f32,
    /// How much later every second step comes, 0 to 1.
    pub swing: f32,
    /// Keep playing the last notes held after they're let go, until new ones are pressed.
    pub latch: bool,
}

impl Default for Arp {
    fn default() -> Self {
        Arp { on: false, mode: ArpMode::Up, rate: 0.25, octaves: 1, gate: 0.6, swing: 0.0, latch: false }
    }
}

impl Arp {
    pub const RATES: [(f32, &'static str); 8] = [(0.125, "1/32"), (1.0 / 6.0, "1/16 T"), (0.25, "1/16"), (1.0 / 3.0, "1/8 T"), (0.5, "1/8"), (1.0, "1/4"), (2.0, "1/2"), (4.0, "1 bar")];

    pub fn rate_name(rate: f32) -> &'static str {
        Arp::RATES.iter().min_by(|a, b| (a.0 - rate).abs().total_cmp(&(b.0 - rate).abs())).map_or("?", |r| r.1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Scale {
    #[default]
    Chromatic,
    Major,
    Minor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    HarmonicMinor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}

impl Scale {
    pub const ALL: [Scale; 11] = [Scale::Chromatic, Scale::Major, Scale::Minor, Scale::Dorian, Scale::Phrygian, Scale::Lydian, Scale::Mixolydian, Scale::HarmonicMinor, Scale::MajorPentatonic, Scale::MinorPentatonic, Scale::Blues];

    pub fn name(self) -> &'static str {
        match self {
            Scale::Chromatic => "Chromatic",
            Scale::Major => "Major",
            Scale::Minor => "Minor",
            Scale::Dorian => "Dorian",
            Scale::Phrygian => "Phrygian",
            Scale::Lydian => "Lydian",
            Scale::Mixolydian => "Mixolydian",
            Scale::HarmonicMinor => "Harmonic minor",
            Scale::MajorPentatonic => "Major pentatonic",
            Scale::MinorPentatonic => "Minor pentatonic",
            Scale::Blues => "Blues",
        }
    }

    /// The degrees it holds, a bit for each semitone above the root.
    fn mask(self) -> u16 {
        let bits: &[u8] = match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        };
        bits.iter().fold(0, |m, b| m | 1 << b)
    }
}

/// How many clips the sequencer holds, one for each key of its trigger octave.
pub const CLIPS: usize = 12;
/// The most steps a clip runs.
pub const CLIP_STEPS: u8 = 64;

/// A note in a clip: where it starts and how long it lasts in steps, and its pitch in semitones
/// from the sequencer's root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ClipNote {
    pub step: u8,
    pub length: u8,
    pub pitch: i8,
    pub velocity: u8,
}

/// A loop of notes the sequencer plays while its key is held.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Clip {
    pub steps: u8,
    pub notes: Vec<ClipNote>,
}

impl Default for Clip {
    fn default() -> Self {
        Clip { steps: 16, notes: Vec::new() }
    }
}

impl Clip {
    /// Add a note one step long at `step` and `pitch`, or remove the note starting there.
    pub fn toggle(&mut self, step: u8, pitch: i8, velocity: u8) {
        match self.notes.iter().position(|n| n.pitch == pitch && (n.step..n.step + n.length.max(1)).contains(&step)) {
            Some(i) => {
                self.notes.remove(i);
            }
            None if step < self.steps => self.notes.push(ClipNote { step, length: 1, pitch, velocity }),
            None => {}
        }
    }
}

/// Clips of notes, each started by a key in the trigger octave and looped while it's held.
/// Keys outside that octave move the playing clip from its root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sequencer {
    pub on: bool,
    /// Beats per step.
    pub rate: f32,
    /// The octave whose keys start the clips, C of octave 4 being middle C.
    pub trigger: i8,
    /// The note a clip's pitch 0 plays.
    pub root: u8,
    pub clips: [Clip; CLIPS],
}

impl Default for Sequencer {
    fn default() -> Self {
        Sequencer { on: false, rate: 0.25, trigger: 1, root: 60, clips: Default::default() }
    }
}

impl Sequencer {
    /// The clip a key starts, if it's in the trigger octave.
    pub fn clip_for(&self, pitch: u8) -> Option<usize> {
        let c = (self.trigger as i32 + 1) * 12;
        (c..c + CLIPS as i32).contains(&(pitch as i32)).then(|| (pitch as i32 - c) as usize)
    }
}

/// What the keys play: moved by a number of semitones, then held to a scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Keyboard {
    pub transpose: i8,
    /// The scale's root, 0 for C to 11 for B.
    pub root: u8,
    pub scale: Scale,
}

impl Keyboard {
    pub const ROOTS: [&'static str; 12] = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];

    /// The note `pitch` plays: transposed, then moved to the nearest note in the scale, down
    /// when two are as near.
    pub fn map(&self, pitch: u8) -> u8 {
        let p = (pitch as i32 + self.transpose as i32).clamp(0, 127);
        let mask = self.scale.mask();
        let has = |n: i32| mask >> ((n - self.root as i32).rem_euclid(12)) & 1 == 1;
        let near = (0..12).find_map(|d| [p - d, p + d].into_iter().find(|&n| (0..=127).contains(&n) && has(n))).unwrap_or(p);
        near as u8
    }
}

/// Where a voice's part goes after the filters: the main effect rack or one of the two buses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Bus {
    #[default]
    Main,
    Bus1,
    Bus2,
}

impl Bus {
    pub const ALL: [Bus; 3] = [Bus::Main, Bus::Bus1, Bus::Bus2];

    pub fn name(self) -> &'static str {
        match self {
            Bus::Main => "Main",
            Bus::Bus1 => "Bus 1",
            Bus::Bus2 => "Bus 2",
        }
    }
}

/// An effect in one of the racks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RackFx {
    pub on: bool,
    pub fx: crate::fx::Builtin,
    /// Which of the rack's split parts it works on, from 0; ignored when the rack isn't split.
    #[serde(default)]
    pub lane: u8,
}

impl RackFx {
    pub fn new(fx: crate::fx::Builtin) -> RackFx {
        RackFx { on: true, fx, lane: 0 }
    }
}

/// How a rack splits its sound into parts, each with its own effects, summed after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Split {
    #[default]
    Off,
    LowHigh,
    LowMidHigh,
    MidSide,
}

impl Split {
    pub const ALL: [Split; 4] = [Split::Off, Split::LowHigh, Split::LowMidHigh, Split::MidSide];

    pub fn name(self) -> &'static str {
        match self {
            Split::Off => "No split",
            Split::LowHigh => "Low and high",
            Split::LowMidHigh => "Low, mid and high",
            Split::MidSide => "Mid and side",
        }
    }

    /// Its parts' names; none when off.
    pub fn lanes(self) -> &'static [&'static str] {
        match self {
            Split::Off => &[],
            Split::LowHigh => &["Low", "High"],
            Split::LowMidHigh => &["Low", "Mid", "High"],
            Split::MidSide => &["Mid", "Side"],
        }
    }

    /// The part an effect set to `lane` works on.
    pub fn lane(self, lane: u8) -> usize {
        (lane as usize).min(self.lanes().len().saturating_sub(1))
    }
}

/// The longest a rack gets.
pub const RACK_LEN: usize = 16;
/// Matrix targets from here on are the racks' effects' parameters.
pub const RACK_TARGETS: u16 = 0x4000;
const RACK_PARAMS: usize = 256;

/// The matrix target for parameter `p` of effect `i` in rack `k`.
pub fn rack_target(k: usize, i: usize, p: usize) -> u16 {
    RACK_TARGETS + ((k * RACK_LEN + i) * RACK_PARAMS + p) as u16
}

/// The rack, effect and parameter a matrix target names, when it names one.
pub fn rack_param(t: u16) -> Option<(usize, usize, usize)> {
    let x = t.checked_sub(RACK_TARGETS)? as usize;
    let (slot, p) = (x / RACK_PARAMS, x % RACK_PARAMS);
    (slot < 3 * RACK_LEN).then_some((slot / RACK_LEN, slot % RACK_LEN, p))
}

/// What a matrix link moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Param(usize),
    /// Rack, effect and parameter.
    Rack(usize, usize, usize),
}

/// The effect racks: the main one and two buses, and what reaches each.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Effects {
    /// Main, Bus 1 and Bus 2.
    pub racks: [Vec<RackFx>; 3],
    /// Where Filter A's output, Filter B's (or the pair's, in series) and the unfiltered sound go.
    pub outs: [Bus; 3],
    /// Whether each bus feeds the main rack after its own, rather than going straight out.
    pub to_main: [bool; 2],
    /// How each rack splits its sound.
    #[serde(default)]
    pub splits: [Split; 3],
    /// Each rack's crossovers in Hz: low to mid (or high), and mid to high.
    #[serde(default = "crossovers")]
    pub crossovers: [[f32; 2]; 3],
}

fn crossovers() -> [[f32; 2]; 3] {
    [[250.0, 2500.0]; 3]
}

impl Default for Effects {
    fn default() -> Self {
        Effects { racks: Default::default(), outs: [Bus::Main; 3], to_main: [true; 2], splits: [Split::Off; 3], crossovers: crossovers() }
    }
}

impl Effects {
    pub const OUTS: [&'static str; 3] = ["Filter A", "Filter B", "Direct"];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Synthesiser {
    pub oscs: [Osc; OSCS],
    /// Each oscillator's audio file, for a table cut from it or its other modes.
    pub audio: [Option<PathBuf>; OSCS],
    /// Each oscillator's samples for its multisample mode.
    pub regions: [Vec<Region>; OSCS],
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
    pub effects: Effects,
    pub arp: Arp,
    pub keyboard: Keyboard,
    #[serde(default)]
    pub sequencer: Sequencer,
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
            audio: Default::default(),
            regions: Default::default(),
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
            effects: Effects::default(),
            arp: Arp::default(),
            keyboard: Keyboard::default(),
            sequencer: Sequencer::default(),
        }
    }
}

const OSC: [Param; 19] = [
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
    p("Grain size", 5.0, 1000.0, 80.0, Unit::Ms, true),
    p("Density", 1.0, 32.0, 4.0, Unit::Plain, true),
    p("Spray", 0.0, 1.0, 0.1, Unit::Percent, false),
    p("Grain pitch", 0.0, 12.0, 0.0, Unit::Plain, false),
    p("Scan", -2.0, 2.0, 0.0, Unit::Plain, false),
    p("Shift", -24.0, 24.0, 0.0, Unit::Plain, false),
    p("Low cut", 20.0, 20_000.0, 20.0, Unit::Hz, true),
    p("High cut", 20.0, 20_000.0, 20_000.0, Unit::Hz, true),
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
pub const OSC_WARP: usize = 9;
pub const OSC_GRAIN: usize = 11;
pub const OSC_DENSITY: usize = 12;
pub const OSC_SPRAY: usize = 13;
pub const OSC_GRAIN_PITCH: usize = 14;
pub const OSC_SCAN: usize = 15;
pub const OSC_SHIFT: usize = 16;
pub const OSC_LOW: usize = 17;
pub const OSC_HIGH: usize = 18;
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
                k if k < 9 => [& $($m)* o.position, & $($m)* o.level, & $($m)* o.pan, & $($m)* o.semitones, & $($m)* o.fine, & $($m)* o.detune, & $($m)* o.blend, & $($m)* o.width, & $($m)* o.phase].into_iter().nth(k),
                k => [& $($m)* o.grain_ms, & $($m)* o.density, & $($m)* o.spray, & $($m)* o.grain_pitch, & $($m)* o.scan, & $($m)* o.shift, & $($m)* o.low_cut, & $($m)* o.high_cut].into_iter().nth(k - 11),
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

    /// Every audio file it plays.
    pub fn files(&self) -> impl Iterator<Item = &std::path::Path> {
        self.audio.iter().flatten().chain(self.regions.iter().flatten().map(|r| &r.path)).map(PathBuf::as_path)
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.audio.iter_mut().flatten().chain(self.regions.iter_mut().flatten().map(|r| &mut r.path))
    }

    /// The first free matrix slot, linking `source` to parameter `target`.
    pub fn connect(&mut self, source: ModSource, target: u16, amount: f32) -> Option<usize> {
        if let Some(i) = self.matrix.iter().position(|r| r.source == source && r.target == target) {
            return Some(i);
        }
        if self.matrix.len() >= ROUTES || self.target(target).is_none() {
            return None;
        }
        self.matrix.push(Route::new(source, target, amount));
        Some(self.matrix.len() - 1)
    }

    /// What matrix target `t` reaches, when it reaches anything.
    pub fn target(&self, t: u16) -> Option<Target> {
        match rack_param(t) {
            Some((k, i, p)) => self.effects.racks.get(k)?.get(i).filter(|r| p < r.fx.params().len()).map(|_| Target::Rack(k, i, p)),
            None => ((t as usize) < PARAMS.len()).then_some(Target::Param(t as usize)),
        }
    }

    /// Matrix target `t`'s name: the parameter's, or the rack, effect and parameter for an effect.
    pub fn target_name(&self, t: u16) -> String {
        match self.target(t) {
            Some(Target::Param(i)) => PARAMS[i].name.to_string(),
            Some(Target::Rack(k, i, p)) => {
                let fx = self.effects.racks[k][i].fx;
                format!("{} · {} · {}", Bus::ALL[k].name(), fx.kind(), fx.params()[p].name)
            }
            None => "?".into(),
        }
    }

    /// The parameter behind matrix target `t`.
    pub fn target_param(&self, t: u16) -> Option<Param> {
        match self.target(t)? {
            Target::Param(i) => Some(PARAMS[i]),
            Target::Rack(k, i, p) => Some(self.effects.racks[k][i].fx.params()[p]),
        }
    }

    /// Swap effects `i` and `j` of rack `k`, their links going with them.
    pub fn swap_fx(&mut self, k: usize, i: usize, j: usize) {
        let n = self.effects.racks[k].len();
        if i >= n || j >= n {
            return;
        }
        self.effects.racks[k].swap(i, j);
        for r in &mut self.matrix {
            if let Some((rk, ri, p)) = rack_param(r.target).filter(|t| t.0 == k) {
                let to = if ri == i { j } else if ri == j { i } else { ri };
                r.target = rack_target(rk, to, p);
            }
        }
    }

    /// Take effect `i` out of rack `k`, with its links.
    pub fn remove_fx(&mut self, k: usize, i: usize) {
        if i >= self.effects.racks[k].len() {
            return;
        }
        self.effects.racks[k].remove(i);
        self.matrix.retain(|r| rack_param(r.target).is_none_or(|t| (t.0, t.1) != (k, i)));
        for r in &mut self.matrix {
            if let Some((rk, ri, p)) = rack_param(r.target).filter(|t| t.0 == k && t.1 > i) {
                r.target = rack_target(rk, ri - 1, p);
            }
        }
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
    fn links_to_a_rack_effect_follow_it_when_it_moves_and_go_with_it() {
        let mut s = Synthesiser::default();
        let fx = |k: &str| RackFx::new(crate::fx::Builtin::new(k).unwrap());
        s.effects.racks[1] = vec![fx("Chorus"), fx("Delay"), fx("Phaser")];
        assert!(s.connect(ModSource::Lfo(0), rack_target(1, 1, 8), 0.5).is_some());
        assert!(s.connect(ModSource::Lfo(1), rack_target(1, 2, 0), 0.5).is_some());
        assert!(s.connect(ModSource::Lfo(1), rack_target(2, 0, 0), 0.5).is_none(), "no effect there");
        assert_eq!(s.target_name(rack_target(1, 1, 8)), "Bus 1 · Delay · Mix");
        s.swap_fx(1, 0, 1);
        assert_eq!(s.target_name(s.matrix[1].target), "Bus 1 · Delay · Mix");
        s.remove_fx(1, 0);
        assert_eq!(s.matrix.len(), 2, "the delay's link went with it");
        assert_eq!(s.target_name(s.matrix[1].target), "Bus 1 · Phaser · Rate");
        assert_eq!(rack_param(rack_target(2, 15, 255)), Some((2, 15, 255)));
    }

    #[test]
    fn the_keyboard_transposes_then_holds_to_its_scale() {
        let k = Keyboard { transpose: 0, root: 0, scale: Scale::Major };
        assert_eq!([60, 61, 63, 66, 71].map(|p| k.map(p)), [60, 60, 62, 65, 71]);
        let k = Keyboard { transpose: 2, root: 9, scale: Scale::MinorPentatonic };
        assert_eq!(k.map(58), 60, "transposed to C, which A minor pentatonic holds");
        assert_eq!(Keyboard::default().map(127), 127);
        assert_eq!(Arp::rate_name(0.25), "1/16");
    }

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

    #[test]
    fn clips_toggle_notes_and_trigger_from_their_octave() {
        let mut c = Clip::default();
        c.toggle(3, 5, 90);
        c.notes[0].length = 4;
        c.toggle(5, 5, 90);
        assert!(c.notes.is_empty(), "a press anywhere on a note takes it away");
        c.toggle(20, 0, 90);
        assert!(c.notes.is_empty(), "past the clip's end does nothing");
        let q = Sequencer::default();
        assert_eq!([q.clip_for(24), q.clip_for(35), q.clip_for(36), q.clip_for(23)], [Some(0), Some(11), None, None]);
    }
}
