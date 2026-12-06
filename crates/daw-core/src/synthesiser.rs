//! The Synthesiser: up to eight oscillators, a sub and a noise source through two filters,
//! moved by envelopes, LFOs and macros through a modulation matrix.

use crate::curve::{Curve, Point};
use crate::fx::{Param, Unit};
use crate::modulation::Lfo;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The most oscillators it holds, each in its own slot, A to H.
pub const OSCS: usize = 8;
pub const OSC_NAMES: [&str; OSCS] = ["Osc A", "Osc B", "Osc C", "Osc D", "Osc E", "Osc F", "Osc G", "Osc H"];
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

/// An enum of named choices: the first is the default, and each has a name to show.
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $first:ident => $fl:literal $(, $v:ident => $label:literal)* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
        pub enum $name {
            #[default]
            $first,
            $($v,)*
        }

        impl $name {
            pub const ALL: [$name; [$fl $(, $label)*].len()] = [$name::$first $(, $name::$v)*];

            pub fn name(self) -> &'static str {
                match self {
                    $name::$first => $fl,
                    $($name::$v => $label,)*
                }
            }
        }
    };
}

choice! {
    /// The fade over each grain.
    GrainWindow {
        Hann => "Hann",
        Welch => "Welch",
        Gaussian => "Gaussian",
        BlackmanHarris => "Blackman-Harris",
        Sinc => "Sinc",
        Tukey => "Tukey",
        Triangle => "Triangle",
        Trapezoid => "Trapezoid",
        Decay => "Decay",
        DecayReverse => "Decay reversed",
    }
}

impl GrainWindow {
    /// The window's level at `t` through the grain.
    pub fn at(self, t: f32) -> f32 {
        use std::f32::consts::{PI, TAU};
        let t = t.clamp(0.0, 1.0);
        match self {
            GrainWindow::Hann => 0.5 - 0.5 * (t * TAU).cos(),
            GrainWindow::Welch => 1.0 - (2.0 * t - 1.0).powi(2),
            GrainWindow::Gaussian => (-0.5 * ((t - 0.5) / 0.17).powi(2)).exp(),
            GrainWindow::BlackmanHarris => 0.35875 - 0.48829 * (TAU * t).cos() + 0.14128 * (2.0 * TAU * t).cos() - 0.01168 * (3.0 * TAU * t).cos(),
            GrainWindow::Sinc => {
                let x = (t - 0.5) * 4.0 * PI;
                if x.abs() < 1e-4 { 1.0 } else { (x.sin() / x).max(0.0) * (0.5 - 0.5 * (t * TAU).cos()).sqrt() }
            }
            GrainWindow::Tukey => (t.min(1.0 - t) * 8.0).min(1.0),
            GrainWindow::Triangle => 1.0 - (2.0 * t - 1.0).abs(),
            GrainWindow::Trapezoid => (t.min(1.0 - t) * 4.0).min(1.0),
            GrainWindow::Decay => (t * 40.0).min(1.0) * (1.0 - t).powi(2),
            GrainWindow::DecayReverse => ((1.0 - t) * 40.0).min(1.0) * t.powi(2),
        }
    }

    /// The window bent by `skew` (−1 early to 1 late) and blended towards flat by `amount` going
    /// below 1.
    pub fn shaped(self, t: f32, amount: f32, skew: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let t = if skew.abs() < 1e-3 { t } else { t.powf((skew.clamp(-1.0, 1.0) * -1.5).exp2()) };
        1.0 - amount.clamp(0.0, 1.0) * (1.0 - self.at(t))
    }
}

choice! {
    /// How an oscillator bends its cycle before reading it, or shapes what it reads.
    Warp {
        Off => "Off",
        Sync => "Sync",
        WindowSync => "Soft sync",
        BendPlus => "Bend +",
        BendMinus => "Bend −",
        BendBoth => "Bend ±",
        Pwm => "PWM",
        Asym => "Asym +",
        AsymMinus => "Asym −",
        AsymBoth => "Asym ±",
        Flip => "Flip",
        Mirror => "Mirror",
        Remap1 => "Remap",
        Remap2 => "Remap mirrored",
        Remap3 => "Remap sine",
        Remap4 => "Remap ×4",
        Quantise => "Quantise",
        Bits => "Bit crush",
        OddEven => "Odd · even",
        LowPass => "Low pass",
        HighPass => "High pass",
        Tube => "Tube",
        SoftClip => "Soft clip",
        HardClip => "Hard clip",
        Diode1 => "Diode 1",
        Diode2 => "Diode 2",
        LinearFold => "Linear fold",
        Fold => "Sine fold",
        ZeroSquare => "Zero-square",
        AsymDrive => "Asym drive",
        Rectify => "Rectify",
        SineShaper => "Sine shaper",
        Stomp => "Stomp box",
        Tape => "Tape",
        SoftSat => "Soft saturation",
        Drive => "Drive",
        Fm => "FM",
        Pd => "Phase distortion",
        Am => "AM",
        Ring => "Ring",
    }
}

impl Warp {
    /// Whether it bends where the cycle is read, rather than the level read.
    pub fn bends_phase(self) -> bool {
        use Warp::*;
        matches!(self, Sync | WindowSync | BendPlus | BendMinus | BendBoth | Pwm | Asym | AsymMinus | AsymBoth | Mirror | Remap1 | Remap2 | Remap3 | Remap4 | Quantise | Pd)
    }

    /// Whether it reads another sound, picked by its source.
    pub fn has_source(self) -> bool {
        matches!(self, Warp::Fm | Warp::Pd | Warp::Am | Warp::Ring)
    }
}

/// The sound an FM, PD, AM or ring warp reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum WarpSource {
    Osc(u8),
    Sub,
    Noise,
    Filter(u8),
    /// The oscillator itself, for phase distortion.
    Own,
}

impl Default for WarpSource {
    fn default() -> Self {
        WarpSource::Osc(1)
    }
}

impl WarpSource {
    /// The choices for oscillator `o`'s warp: the other oscillators there are, sub, noise and the
    /// filters, and itself for phase distortion.
    pub fn choices(oscs: &Oscs, o: usize, own: bool) -> Vec<WarpSource> {
        let mut v: Vec<WarpSource> = oscs.slots().filter(|&k| k != o).map(|k| WarpSource::Osc(k as u8)).collect();
        v.extend([WarpSource::Sub, WarpSource::Noise, WarpSource::Filter(0), WarpSource::Filter(1)]);
        if own {
            v.push(WarpSource::Own);
        }
        v
    }

    pub fn name(self) -> &'static str {
        match self {
            WarpSource::Osc(k) => OSC_NAMES.get(k as usize).copied().unwrap_or("Osc"),
            WarpSource::Sub => "Sub",
            WarpSource::Noise => "Noise",
            WarpSource::Filter(k) => ["Filter A", "Filter B"].get(k as usize).copied().unwrap_or("Filter"),
            WarpSource::Own => "Itself",
        }
    }
}

choice! {
    /// How FM moves the frequency.
    FmKind {
        ThroughZero => "Through zero",
        Exp => "Exponential",
        Linear => "Linear",
    }
}

choice! {
    /// What the octave and semitone controls tune by.
    PitchMode {
        Semitones => "Semitones",
        Harmonics => "Harmonics",
        Ratio => "Ratio",
    }
}

choice! {
    /// Where each new note's cycles start.
    PhaseMemory {
        AllVoices => "Phase and random",
        Contiguous => "Carry on",
        PerVoice => "Per voice",
    }
}

choice! {
    /// How unison voices spread their detune.
    UnisonMode {
        Linear => "Linear",
        Super => "Super",
        Exp => "Exponential",
        Inv => "Inverse",
        Random => "Random",
    }
}

choice! {
    /// Unison voices stacked at octaves and fifths, or the centre ones dropped.
    Stack {
        Off => "Off",
        Octave1 => "12 · 1×",
        Octave2 => "12 · 2×",
        Octave3 => "12 · 3×",
        Fifth1 => "12+7 · 1×",
        Fifth2 => "12+7 · 2×",
        Fifth3 => "12+7 · 3×",
        CentreDown1 => "Centre −12",
        CentreDown2 => "Centre −24",
    }
}

impl Stack {
    /// The semitones unison voice `j` of `n` is moved by.
    pub fn offset(self, j: usize, n: usize) -> f32 {
        let centre = if n.is_multiple_of(2) { j + 1 == n / 2 || j == n / 2 } else { j == n / 2 };
        let up = |steps: &[f32]| steps[j % steps.len()];
        match self {
            Stack::Off => 0.0,
            Stack::Octave1 => up(&[0.0, 12.0]),
            Stack::Octave2 => up(&[0.0, 12.0, 24.0]),
            Stack::Octave3 => up(&[0.0, 12.0, 24.0, 36.0]),
            Stack::Fifth1 => up(&[0.0, 12.0, 19.0]),
            Stack::Fifth2 => up(&[0.0, 12.0, 19.0, 24.0, 31.0]),
            Stack::Fifth3 => up(&[0.0, 12.0, 19.0, 24.0, 31.0, 36.0, 43.0]),
            Stack::CentreDown1 if centre => -12.0,
            Stack::CentreDown2 if centre => -24.0,
            _ => 0.0,
        }
    }
}

choice! {
    /// Where a source goes.
    Out {
        Filter => "Filters",
        Main => "Main",
        Direct => "Direct",
        None => "None",
    }
}

choice! {
    /// How an audio oscillator loops.
    LoopMode {
        Off => "One shot",
        Forward => "Forward",
        Reverse => "Reverse",
        PingPong => "Ping-pong",
        Tailed => "Tailed",
    }
}

choice! {
    /// How far the scan rate reaches each way.
    ScanRange {
        Two => "±200%",
        Four => "±400%",
        Eight => "±800%",
    }
}

impl ScanRange {
    pub fn reach(self) -> f32 {
        match self {
            ScanRange::Two => 2.0,
            ScanRange::Four => 4.0,
            ScanRange::Eight => 8.0,
        }
    }
}

choice! {
    /// How a sample is cut into slices.
    SliceMode {
        Off => "Off",
        Auto => "Automatic",
        Manual => "Manual",
    }
}

choice! {
    /// What a slice plays.
    SlicePlay {
        ToEnd => "Slice to end",
        Single => "Single slice",
    }
}

choice! {
    /// How the grain rate is set.
    DensityMode {
        Grains => "Grains",
        Free => "Hz",
        Sync => "Tempo",
    }
}

choice! {
    /// How each grain's length is set.
    LengthMode {
        Free => "Time",
        Sync => "Tempo",
        Percent => "Of the period",
    }
}

choice! {
    /// How unison voices stagger their grains.
    Spawn {
        Together => "Together",
        Even => "Even",
        Exp => "Exponential",
        Random => "Random",
    }
}

choice! {
    /// What the pad's vertical axis moves, while it sets the read point across.
    XyTarget {
        None => "None",
        Level => "Level",
        Warp => "Warp",
        Warp2 => "Warp 2",
        Density => "Density",
        GrainLength => "Grain length",
        WindowAmount => "Window amount",
        WindowSkew => "Window skew",
        RandOffset => "Random offset",
        RandDir => "Random direction",
        RandPitch => "Random pitch",
        RandLength => "Random length",
        RandPan => "Random pan",
        RandLevel => "Random level",
        RandWindow => "Random window",
        RandSkew => "Random skew",
        RandWarp => "Random warp",
        RandWarp2 => "Random warp 2",
        SpectralCut => "Spectral cutoff",
        SpectralMix => "Spectral mix",
        LowCut => "Low cut",
        HighCut => "High cut",
    }
}

impl XyTarget {
    /// The targets a mode offers.
    pub fn for_mode(mode: OscMode) -> &'static [XyTarget] {
        use XyTarget::*;
        match mode {
            OscMode::Spectral => &[None, Level, Warp, Warp2, SpectralCut, SpectralMix, LowCut, HighCut],
            _ => &[None, Level, Warp, Warp2, Density, GrainLength, WindowAmount, WindowSkew, RandOffset, RandDir, RandPitch, RandLength, RandPan, RandLevel, RandWindow, RandSkew, RandWarp, RandWarp2],
        }
    }

    /// The oscillator parameter it moves.
    pub fn param(self) -> Option<usize> {
        use XyTarget::*;
        Some(match self {
            None => return Option::None,
            Level => OSC_LEVEL,
            Warp => OSC_WARP,
            Warp2 => OSC_WARP + 1,
            Density => OSC_DENSITY,
            GrainLength => OSC_GRAIN,
            WindowAmount => OSC_WINDOW_AMOUNT,
            WindowSkew => OSC_WINDOW_SKEW,
            RandOffset => OSC_SPRAY,
            RandDir => OSC_RAND_DIR,
            RandPitch => OSC_GRAIN_PITCH,
            RandLength => OSC_RAND_LENGTH,
            RandPan => OSC_RAND_PAN,
            RandLevel => OSC_RAND_LEVEL,
            RandWindow => OSC_RAND_WINDOW,
            RandSkew => OSC_RAND_SKEW,
            RandWarp => OSC_RAND_WARP,
            RandWarp2 => OSC_RAND_WARP + 1,
            SpectralCut => OSC_SPEC_CUT,
            SpectralMix => OSC_SPEC_MIX,
            LowCut => OSC_LOW,
            HighCut => OSC_HIGH,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Osc {
    pub on: bool,
    pub table: Table,
    /// Where in the table it reads, from its first shape to its last; where an audio mode starts.
    pub position: f32,
    pub level: f32,
    pub pan: f32,
    pub octave: i8,
    pub semitones: f32,
    /// Cents.
    pub fine: f32,
    /// Semitones too, unsnapped, for wide sweeps.
    pub coarse: f32,
    pub pitch_mode: PitchMode,
    /// The harmonic it plays in harmonics mode.
    pub harmonic: u8,
    /// Multiplies the pitch in ratio mode: 2 an octave up, 1.5 a fifth.
    pub ratio: f32,
    /// In ratio mode, the oscillator whose pitch it's a ratio of; the note when none.
    pub ratio_of: Option<u8>,
    /// Follows the note; when off it plays middle C (an audio mode) or a very low note (a
    /// wavetable, for an LFO).
    pub track_pitch: bool,
    /// With pitch tracking off, an audio mode still follows the pitch wheel.
    pub track_bend: bool,
    pub unison: u8,
    /// How far the unison voices spread, from 0 to 1 of the range.
    pub detune: f32,
    /// The furthest the unison voices spread, in semitones each way.
    pub range: f32,
    pub unison_mode: UnisonMode,
    pub stack: Stack,
    /// The outer unison voices against the centre ones; at 0.75 they're all as loud.
    pub blend: f32,
    pub width: f32,
    /// How far each unison voice's table position fans out.
    pub spread_position: f32,
    /// How far each unison voice's warps fan out.
    pub spread_warps: [f32; 2],
    /// A random start for each unison voice of an audio mode, 0 to 1.
    pub unison_start: f32,
    /// A fixed start offset between unison voices of an audio mode, 0 to 1.
    pub unison_span: f32,
    pub spawn: Spawn,
    /// Where each cycle starts, 0 to 1.
    pub phase: f32,
    /// How much a random offset moves each note's phase, 0 to 1.
    pub random_phase: f32,
    pub phase_memory: PhaseMemory,
    /// Legato notes and stolen voices start their cycles again too, not only fresh voices.
    pub phase_legato: bool,
    /// Glide smoothly between a table's shapes instead of stepping.
    pub smooth: bool,
    /// Its audio is a wavetable of cycles this many samples long, as the table editor saves
    /// them; otherwise each frame is cut at the pitch found in it.
    #[serde(default)]
    pub cycle: Option<u32>,
    pub warps: [Warp; 2],
    pub warp_amounts: [f32; 2],
    pub warp_sources: [WarpSource; 2],
    pub fm_kinds: [FmKind; 2],
    pub out: Out,
    /// Between Filter A (0) and Filter B (1), when going to the filters.
    pub balance: f32,
    /// How much goes to each bus as well, 0 to 1.
    pub bus: [f32; 2],
    /// The first envelope shapes its level when it goes straight out.
    pub env: bool,
    pub mode: OscMode,
    /// The note a sample plays at its own pitch.
    pub root: u8,
    /// Where an audio mode stops, 0 to 1.
    pub end: f32,
    pub loop_mode: LoopMode,
    pub loop_start: f32,
    pub loop_end: f32,
    /// How long the loop's ends fade into each other, 0 to 1 of the loop.
    pub crossfade: f32,
    /// The loop moves with the start.
    pub relative_loop: bool,
    /// Plays on past the loop's end once the note is let go.
    pub exit_loop: bool,
    pub scan_range: ScanRange,
    pub scan_reverse: bool,
    /// The scan rate follows the tempo, 120 being as set.
    pub scan_tempo: bool,
    /// The scan rate follows the note.
    pub scan_key: bool,
    /// A sample's start to end lasts this many beats at the tempo, whatever the note.
    pub length_beats: Option<f32>,
    pub slice_mode: SliceMode,
    pub slice_play: SlicePlay,
    /// How loud a jump must be to start an automatic slice, 0 to 1.
    pub slice_threshold: f32,
    /// The note the first slice plays from.
    pub slice_root: u8,
    /// Fades at the sample's ends, in milliseconds.
    pub fade_ms: f32,
    pub normalise: bool,
    pub reverse: bool,
    pub window: GrainWindow,
    pub grain_ms: f32,
    pub length_mode: LengthMode,
    /// Beats a grain lasts in tempo mode.
    pub grain_beats: f32,
    /// How much of the gap between grains each lasts, in percent mode.
    pub grain_percent: f32,
    pub density_mode: DensityMode,
    /// How many grains overlap in grains mode; grains a second in Hz mode.
    pub density: f32,
    /// Beats between grains in tempo mode.
    pub density_beats: f32,
    /// Start at full density instead of building up from one grain.
    pub jump_start: bool,
    /// The most grains at once, unison's included.
    pub max_grains: u16,
    /// How far each grain's start strays from the position, 0 to 1.
    pub spray: f32,
    /// How far each grain's pitch strays, in semitones.
    pub grain_pitch: f32,
    pub reverse_grains: bool,
    /// How strongly the window shapes each grain, 0 (flat) to 1.
    pub window_amount: f32,
    /// Leans the window early (below 0) or late (above).
    pub window_skew: f32,
    /// The chance a grain plays backwards, 0 to 1.
    pub rand_dir: f32,
    /// How far each grain's length strays, 0 to 1.
    pub rand_length: f32,
    /// How far each grain's pan strays, 0 to 1.
    pub rand_pan: f32,
    /// How far each grain's level drops at random, 0 to 1.
    pub rand_level: f32,
    pub rand_window: f32,
    pub rand_skew: f32,
    pub rand_warps: [f32; 2],
    /// The pad's vertical position, 0 to 1.
    pub xy: f32,
    /// Where a random start for each note can land, 0 to 1 past the start.
    pub random_start: f32,
    /// Grains stay inside the loop.
    pub loop_grains: bool,
    /// The read point sits where the pad puts it, instead of scanning.
    pub manual: bool,
    pub xy_target: XyTarget,
    /// How fast the read point moves through the file, as a share of the scan range each way:
    /// 0 holds it.
    pub scan: f32,
    /// Moves a spectral oscillator's timbre up or down, in semitones.
    pub shift: f32,
    /// A spectral oscillator's lowest and highest frequencies.
    pub low_cut: f32,
    pub high_cut: f32,
    /// The low and high cuts slope gently instead of cutting hard.
    pub cut_smooth: bool,
    /// The low and high cuts come after the warps.
    pub post_warp: bool,
    /// Keeps a spectral oscillator's partials in phase, for tonal sounds.
    pub phase_lock: bool,
    /// Keeps a spectral oscillator's attacks sharp.
    pub transients: bool,
    /// The drawn spectral filter's cutoff, 0 to 1 across the spectrum.
    pub spectral_cut: f32,
    /// How much of a spectral oscillator goes through its drawn filter.
    pub spectral_mix: f32,
    /// Shifts a multisample's choice of sample against the note, in semitones.
    pub timbre: f32,
    /// Moves which slice each key plays, 0 to 1 across them.
    pub slice: f32,
    /// How much velocity changes a multisample's level, 0 to 1.
    pub velocity_track: f32,
    /// A multisample's own envelope over the sample's, with a delay before it.
    pub sample_env: Option<SampleEnv>,
    /// The lowest and highest notes it plays.
    pub keys: [u8; 2],
    /// The softest and hardest velocities it plays.
    pub velocities: [u8; 2],
    /// Notes outside its keys fold into them instead of staying silent.
    pub fold: bool,
    /// Outside its keys it's silent but still feeds other oscillators' warps.
    pub feeds_warps: bool,
    pub switches: Switches,
}

/// A multisample's own envelope: a delay, then attack, hold, decay, sustain and release.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SampleEnv {
    pub delay: f32,
    pub env: Env,
}

impl Osc {
    /// Whether it sounds for `pitch` played at `velocity`.
    pub fn plays(&self, pitch: u8, velocity: u8) -> bool {
        (self.fold || (self.keys[0]..=self.keys[1]).contains(&pitch)) && (self.velocities[0]..=self.velocities[1]).contains(&velocity)
    }

    /// The note it plays for `pitch`: folded by octaves into its keys when it folds.
    pub fn fold_pitch(&self, pitch: f32) -> f32 {
        if !self.fold {
            return pitch;
        }
        let (lo, hi) = (self.keys[0] as f32, self.keys[1] as f32);
        if hi - lo < 11.0 {
            return pitch.clamp(lo, hi);
        }
        let mut p = pitch;
        while p < lo {
            p += 12.0;
        }
        while p > hi {
            p -= 12.0;
        }
        p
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
            coarse: 0.0,
            pitch_mode: PitchMode::Semitones,
            harmonic: 1,
            ratio: 1.0,
            ratio_of: None,
            track_pitch: true,
            track_bend: true,
            unison: 1,
            detune: 0.25,
            range: 1.0,
            unison_mode: UnisonMode::Linear,
            stack: Stack::Off,
            blend: 0.75,
            width: 1.0,
            spread_position: 0.0,
            spread_warps: [0.0; 2],
            unison_start: 0.0,
            unison_span: 0.0,
            spawn: Spawn::Together,
            phase: 0.0,
            random_phase: 1.0,
            phase_memory: PhaseMemory::AllVoices,
            phase_legato: false,
            smooth: true,
            cycle: None,
            warps: [Warp::Off; 2],
            warp_amounts: [0.0; 2],
            warp_sources: [WarpSource::Osc(1); 2],
            fm_kinds: [FmKind::ThroughZero; 2],
            out: Out::Filter,
            balance: 0.0,
            bus: [0.0; 2],
            env: true,
            mode: OscMode::Wavetable,
            root: 60,
            end: 1.0,
            loop_mode: LoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            crossfade: 0.0,
            relative_loop: false,
            exit_loop: false,
            scan_range: ScanRange::Two,
            scan_reverse: false,
            scan_tempo: false,
            scan_key: false,
            length_beats: None,
            slice_mode: SliceMode::Off,
            slice_play: SlicePlay::ToEnd,
            slice_threshold: 0.3,
            slice_root: 36,
            fade_ms: 0.0,
            normalise: false,
            reverse: false,
            window: GrainWindow::Hann,
            grain_ms: 80.0,
            length_mode: LengthMode::Free,
            grain_beats: 0.25,
            grain_percent: 1.0,
            density_mode: DensityMode::Grains,
            density: 4.0,
            density_beats: 0.125,
            jump_start: true,
            max_grains: 64,
            spray: 0.1,
            grain_pitch: 0.0,
            reverse_grains: false,
            window_amount: 1.0,
            window_skew: 0.0,
            rand_dir: 0.0,
            rand_length: 0.0,
            rand_pan: 0.5,
            rand_level: 0.0,
            rand_window: 0.0,
            rand_skew: 0.0,
            rand_warps: [0.0; 2],
            xy: 0.5,
            random_start: 0.0,
            loop_grains: false,
            manual: false,
            xy_target: XyTarget::None,
            scan: 0.0,
            shift: 0.0,
            low_cut: 20.0,
            high_cut: 20_000.0,
            cut_smooth: false,
            post_warp: false,
            phase_lock: true,
            transients: false,
            spectral_cut: 1.0,
            spectral_mix: 1.0,
            timbre: 0.0,
            slice: 0.0,
            velocity_track: 1.0,
            sample_env: None,
            keys: [0, 127],
            velocities: [1, 127],
            fold: false,
            feeds_warps: true,
            switches: Switches::default(),
        }
    }
}

choice! {
    SubShape {
        Sine => "Sine",
        RoundedRect => "Rounded square",
        Triangle => "Triangle",
        Saw => "Saw",
        Square => "Square",
        Pulse => "Pulse",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sub {
    pub on: bool,
    pub shape: SubShape,
    /// Octaves from the note, −4 to 4.
    pub octave: i8,
    /// Semitones on top, unsnapped.
    pub coarse: f32,
    pub phase: f32,
    /// Carry on from the last note's phase instead of starting at `phase`.
    pub contiguous: bool,
    pub level: f32,
    pub pan: f32,
    pub out: Out,
    pub balance: f32,
    pub bus: [f32; 2],
    pub env: bool,
    pub switches: Switches,
}

impl Default for Sub {
    fn default() -> Self {
        Sub { on: false, shape: SubShape::Sine, octave: -1, coarse: 0.0, phase: 0.0, contiguous: false, level: 0.6, pan: 0.0, out: Out::Main, balance: 0.0, bus: [0.0; 2], env: true, switches: Switches::default() }
    }
}

choice! {
    NoiseColour {
        White => "White",
        Pink => "Pink",
        Brown => "Brown",
        Crackle => "Geiger",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Noise {
    pub on: bool,
    /// What it plays without a file.
    pub colour: NoiseColour,
    pub level: f32,
    pub pan: f32,
    /// A file's speed: 0.5 plays it as recorded, each side reaching two octaves.
    pub pitch: f32,
    /// Cents on top of the pitch.
    pub fine: f32,
    /// Where a file starts, 0 to 1.
    pub start: f32,
    /// How far each note's start strays, 0 to 1.
    pub random: f32,
    /// How far apart the channels are, 0 (the same) to 1 (unrelated).
    pub stereo: f32,
    /// A tilt from low pass (below 0) to high pass (above), −1 to 1.
    pub filter: f32,
    /// A file plays once instead of looping.
    pub one_shot: bool,
    /// A file's pitch follows the note.
    pub keytrack: bool,
    pub out: Out,
    pub balance: f32,
    pub bus: [f32; 2],
    pub env: bool,
    pub switches: Switches,
}

impl Default for Noise {
    fn default() -> Self {
        Noise { on: false, colour: NoiseColour::White, level: 0.3, pan: 0.0, pitch: 0.5, fine: 0.0, start: 0.0, random: 1.0, stereo: 1.0, filter: 0.0, one_shot: false, keytrack: false, out: Out::Filter, balance: 0.0, bus: [0.0; 2], env: true, switches: Switches::default() }
    }
}

/// A mixer channel's mute, solo and polarity, each 0 (off) or 1 (on) so they automate, learn
/// controllers and take the matrix like the other parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Switches {
    pub mute: f32,
    pub solo: f32,
    pub polarity: f32,
}

/// The mixer's buses: Bus 1, Bus 2, Main and Direct.
pub const BUSES: usize = 4;
/// The mixer's channels in order: the oscillators, the sub, the noise, the filters, then the buses.
pub const STRIPS: usize = OSCS + 2 + FILTERS + BUSES;
pub const SUB_STRIP: usize = OSCS;
pub const NOISE_STRIP: usize = OSCS + 1;
pub const FILTER_STRIP: usize = OSCS + 2;
pub const BUS_STRIP: usize = FILTER_STRIP + FILTERS;
pub const STRIP_NAMES: [&str; STRIPS] = ["Osc A", "Osc B", "Osc C", "Osc D", "Osc E", "Osc F", "Osc G", "Osc H", "Sub", "Noise", "Filter A", "Filter B", "Bus 1", "Bus 2", "Main", "Direct"];
/// A channel's switches, by their offset from its mute in [`strip_switch`].
pub const MUTE: usize = 0;
pub const SOLO: usize = 1;
pub const POLARITY: usize = 2;

/// The parameter for switch `which` ([`MUTE`], [`SOLO`] or [`POLARITY`]) of mixer channel `strip`.
pub const fn strip_switch(strip: usize, which: usize) -> usize {
    if strip < OSCS {
        OSC_START + strip * OSC_PARAMS + OSC_MUTE + which
    } else if strip == SUB_STRIP {
        SUB_START + SUB_MUTE + which
    } else if strip == NOISE_STRIP {
        NOISE_START + NOISE_MUTE + which
    } else if strip < BUS_STRIP {
        FILTER_START + (strip - FILTER_STRIP) * FILTER_PARAMS + FILTER_MUTE + which
    } else {
        MIX_START + MIX_MUTE + which * BUSES + (strip - BUS_STRIP)
    }
}

macro_rules! filter_kinds {
    ($($v:ident => $name:literal, $group:ident, $var:expr;)*) => {
        /// A filter's type. Each has a Var control whose meaning [`FilterKind::var`] names.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
        pub enum FilterKind {
            #[default]
            $($v,)*
        }

        impl FilterKind {
            pub const ALL: [FilterKind; [$(FilterKind::$v),*].len()] = [$(FilterKind::$v),*];

            pub const fn name(self) -> &'static str {
                match self { $(FilterKind::$v => $name,)* }
            }

            pub const fn group(self) -> FilterGroup {
                match self { $(FilterKind::$v => FilterGroup::$group,)* }
            }

            /// What its Var control does, if anything.
            pub const fn var(self) -> Option<&'static str> {
                match self { $(FilterKind::$v => $var,)* }
            }
        }
    };
}

filter_kinds! {
    LowPass24 => "Low pass 24", Normal, Some("Fat");
    LowPass6 => "Low pass 6", Normal, Some("Fat");
    LowPass12 => "Low pass 12", Normal, Some("Fat");
    LowPass18 => "Low pass 18", Normal, Some("Fat");
    HighPass6 => "High pass 6", Normal, Some("Fat");
    HighPass12 => "High pass 12", Normal, Some("Fat");
    HighPass18 => "High pass 18", Normal, Some("Fat");
    HighPass24 => "High pass 24", Normal, Some("Fat");
    Ladder6 => "Ladder low 6", Normal, Some("Fat");
    Ladder12 => "Ladder low 12", Normal, Some("Fat");
    Ladder18 => "Ladder low 18", Normal, Some("Fat");
    Ladder24 => "Ladder low 24", Normal, Some("Fat");
    BandPass => "Band 12", Multi, Some("Fat");
    Band24 => "Band 24", Multi, Some("Fat");
    Peak12 => "Peak 12", Multi, Some("Fat");
    Peak24 => "Peak 24", Multi, Some("Fat");
    Notch => "Notch 12", Multi, Some("Fat");
    Notch24 => "Notch 24", Multi, Some("Fat");
    LowHigh => "Low · high", Multi, Some("Freq");
    LowBand => "Low · band", Multi, Some("Freq");
    LowPeak => "Low · peak", Multi, Some("Freq");
    LowNotch => "Low · notch", Multi, Some("Freq");
    HighBand => "High · band", Multi, Some("Freq");
    HighPeak => "High · peak", Multi, Some("Freq");
    HighNotch => "High · notch", Multi, Some("Freq");
    BandPeak => "Band · peak", Multi, Some("Freq");
    BandNotch => "Band · notch", Multi, Some("Freq");
    PeakPeak => "Peak · peak", Multi, Some("Freq");
    PeakNotch => "Peak · notch", Multi, Some("Freq");
    NotchNotch => "Notch · notch", Multi, Some("Freq");
    MorphLbh => "Low › band › high", Multi, Some("Morph");
    MorphLph => "Low › peak › high", Multi, Some("Morph");
    MorphLnh => "Low › notch › high", Multi, Some("Morph");
    MorphBpn => "Band › peak › notch", Multi, Some("Morph");
    CombPlus => "Comb +", Flange, Some("Spread");
    CombMinus => "Comb −", Flange, Some("Spread");
    CombLow => "Comb low", Flange, Some("Low freq");
    FlangeLow => "Flange low", Flange, Some("Low freq");
    PhaserLow => "Phaser low", Flange, Some("Low freq");
    CombHigh => "Comb high", Flange, Some("High freq");
    FlangeHigh => "Flange high", Flange, Some("High freq");
    PhaserHigh => "Phaser high", Flange, Some("High freq");
    CombBand => "Comb band", Flange, Some("Width");
    FlangeBand => "Flange band", Flange, Some("Width");
    PhaserBand => "Phaser band", Flange, Some("Width");
    Phaser => "Phaser", Flange, Some("Stages");
    LowShelf6 => "Low EQ 6", Misc, Some("Gain");
    LowShelf12 => "Low EQ 12", Misc, Some("Gain");
    BandEq6 => "Band EQ 6", Misc, Some("Gain");
    BandEq12 => "Band EQ 12", Misc, Some("Gain");
    HighShelf6 => "High EQ 6", Misc, Some("Gain");
    HighShelf12 => "High EQ 12", Misc, Some("Gain");
    RingMod => "Ring mod", Misc, None;
    RingMod2 => "Ring mod ×2", Misc, Some("Spread");
    SampleHold => "Sample and hold", Misc, None;
    SampleHoldMinus => "Sample and hold −", Misc, None;
    Combs => "Combs", Misc, Some("Damp");
    Allpasses => "Allpasses", Misc, Some("Damp");
    Reverb => "Reverb", Misc, Some("Damp");
    DirtyLow => "Dirty low", Misc, Some("Second peak");
    SmoothLow => "Smooth low", Misc, None;
    AddBass => "Add bass", Misc, Some("Through");
    Formant => "Formant I", Misc, Some("Formant");
    Formant2 => "Formant II", Misc, Some("Formant");
    Formant3 => "Formant III", Misc, Some("Formant");
    BandReject => "Band reject", Character, Some("Width");
    DistComb1Low => "Dist comb 1 low", Character, Some("Comb freq");
    DistComb1Band => "Dist comb 1 band", Character, Some("Comb freq");
    DistComb2Low => "Dist comb 2 low", Character, Some("Comb freq");
    DistComb2Band => "Dist comb 2 band", Character, Some("Comb freq");
    ScreamLow => "Scream low", Character, Some("Scream");
    ScreamBand => "Scream band", Character, Some("Scream");
    Buzz => "Buzz", Character, Some("Morph");
    DjMixer => "DJ mixer", Character, None;
    Diffuser => "Diffuser", Character, Some("Stages");
    Ladder => "Ladder", Character, Some("Smooth");
    DiodeLadder => "Diode ladder", Character, Some("Smooth");
    BrightLadder => "Bright ladder", Character, Some("Smooth");
    DirtyLadder => "Dirty ladder", Character, Some("Pain");
    PoleZero => "Pole-zero", Character, Some("Smooth");
    Comb2 => "Comb pair", Character, Some("Freq 2");
    Multimode => "Multimode", Character, Some("Mix");
    BandPass4 => "Band pass 4-pole", Character, None;
}

/// The families the filter menu groups its types into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterGroup {
    Normal,
    Multi,
    Flange,
    Misc,
    Character,
}

impl FilterGroup {
    pub const ALL: [FilterGroup; 5] = [FilterGroup::Normal, FilterGroup::Multi, FilterGroup::Flange, FilterGroup::Misc, FilterGroup::Character];

    pub fn name(self) -> &'static str {
        match self {
            FilterGroup::Normal => "Normal",
            FilterGroup::Multi => "Multi",
            FilterGroup::Flange => "Combs and phasers",
            FilterGroup::Misc => "Misc",
            FilterGroup::Character => "Character",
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
    /// Drop the input 24 dB going in and raise it again coming out, so drive stays clean.
    pub clean: bool,
    pub mix: f32,
    /// Moves the cutoff apart between the channels: left of centre raises the left one.
    pub pan: f32,
    /// How far the cutoff follows the note, 0 to 1.
    pub key_track: f32,
    /// The type's own control, 0 to 1.
    #[serde(default = "half")]
    pub var: f32,
    /// Output level in dB.
    #[serde(default)]
    pub level: f32,
    /// How much goes to each bus as well, 0 to 1.
    #[serde(default)]
    pub bus: [f32; 2],
    pub switches: Switches,
}

fn half() -> f32 {
    0.5
}

impl Default for Filter {
    fn default() -> Self {
        Filter { on: false, kind: FilterKind::LowPass24, cutoff: 3000.0, resonance: 0.2, drive: 0.0, clean: false, mix: 1.0, pan: 0.0, key_track: 0.0, var: 0.5, level: 0.0, bus: [0.0; 2], switches: Switches::default() }
    }
}

choice! {
    /// Where a filter's output goes: on through the other filter, or out.
    FilterOut {
        Main => "Main",
        Next => "Other filter",
        Direct => "Direct",
        None => "None",
    }
}

choice! {
    /// Where a bus goes after its effects.
    BusOut {
        Main => "Main",
        Direct => "Direct",
        Other => "Other bus",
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
    /// Times count beats at the tempo instead of seconds.
    #[serde(default)]
    pub bpm: bool,
    /// Starts again where the voicing's legato wouldn't, and holds where it would.
    #[serde(default)]
    pub legato_inverted: bool,
}

impl Default for Env {
    fn default() -> Self {
        Env { attack: 0.005, hold: 0.0, decay: 1.0, sustain: 1.0, release: 0.2, attack_curve: 0.0, decay_curve: -0.5, release_curve: -0.5, bpm: false, legato_inverted: false }
    }
}

choice! {
    /// When an LFO starts.
    LfoMode {
        Free => "Free",
        Trigger => "Retrigger",
        Envelope => "Envelope",
    }
}

choice! {
    /// What an LFO draws its shape from.
    LfoKind {
        Steps => "Steps",
        Curve => "Curve",
        Lorenz => "Lorenz",
        Rossler => "Rössler",
        Random => "Sample and hold",
    }
}

choice! {
    /// Which way an LFO runs through its shape.
    LfoDirection {
        Forward => "Forward",
        Reverse => "Reverse",
        PingPong => "Ping-pong",
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SynthLfo {
    /// Its steps, rate, sync (with dotted and triplet lengths) and phase, as the effects' LFOs
    /// have them.
    pub lfo: Lfo,
    pub kind: LfoKind,
    pub mode: LfoMode,
    /// One LFO shared by every note, instead of one each.
    pub mono: bool,
    pub direction: LfoDirection,
    /// Its phase follows the song's position while synced.
    pub host: bool,
    /// Swings with the keyboard's swing.
    pub swing: bool,
    /// How long it takes to fade in after a note starts, in seconds, from its first point.
    pub rise: f32,
    /// How long it waits after a note starts, in seconds.
    pub delay: f32,
    /// Smooths its steps, 0 to 1.
    pub smooth: f32,
    /// In envelope mode, where it goes back to while the note's held, 0 to 1; none runs once.
    pub loopback: Option<f32>,
    /// The drawn shape for the curve kind: from 0 to 1 across, −1 to 1 up.
    pub curve: Curve,
}

impl Default for SynthLfo {
    fn default() -> Self {
        SynthLfo {
            lfo: Lfo::default(),
            kind: LfoKind::Steps,
            mode: LfoMode::Trigger,
            mono: false,
            direction: LfoDirection::Forward,
            host: false,
            swing: false,
            rise: 0.0,
            delay: 0.0,
            smooth: 0.0,
            loopback: None,
            curve: Curve::new(vec![Point::new(0.0, 0.0), Point::new(0.25, 1.0).shaped(crate::curve::Shape::Slow), Point::new(0.75, -1.0).shaped(crate::curve::Shape::Slow), Point::new(1.0, 0.0)]),
        }
    }
}

/// What moves a parameter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ModSource {
    /// The note's velocity through the drawn velocity curve.
    #[default]
    Velocity,
    /// The note through the drawn note curve.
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
    Sub,
    Noise,
    /// How many notes are sounding, 0 to 1 of the polyphony.
    ActiveVoices,
    /// Flips each note: 0 then 1 for the first, 0, ⅓, ⅔, 1 round for the second.
    Alternate(u8),
    /// A second random value each note.
    Random2,
    /// A random value each note in eight steps.
    RandomSteps,
    /// How fast the note was let go.
    ReleaseVelocity,
    /// Which voice plays the note, 0 to 1 across the polyphony.
    VoiceIndex,
    /// The voice control's per-voice sequences.
    VoiceMod(u8),
    /// The note's own bend, MPE's X.
    MpeX,
    /// The note's own timbre, MPE's Y.
    MpeY,
    /// The note's own pressure, MPE's Z.
    MpeZ,
    /// Polyphonic aftertouch.
    PolyPressure,
    /// Always 1.
    Fixed,
}

impl ModSource {
    pub fn all() -> Vec<ModSource> {
        let mut v = vec![ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Timbre, ModSource::Random];
        v.extend((0..ENVS as u8).map(ModSource::Env));
        v.extend((0..LFOS as u8).map(ModSource::Lfo));
        v.extend((0..MACROS as u8).map(ModSource::Macro));
        v.extend((0..OSCS as u8).map(ModSource::Osc));
        v.extend((0..FILTERS as u8).map(ModSource::Filter));
        v.extend([ModSource::Sub, ModSource::Noise, ModSource::ActiveVoices, ModSource::Alternate(0), ModSource::Alternate(1), ModSource::Random2, ModSource::RandomSteps, ModSource::ReleaseVelocity, ModSource::VoiceIndex, ModSource::VoiceMod(0), ModSource::VoiceMod(1)]);
        v.extend([ModSource::MpeX, ModSource::MpeY, ModSource::MpeZ, ModSource::PolyPressure, ModSource::Fixed]);
        v
    }

    /// Whether it's a sound, moving pitch and cutoff sample by sample.
    pub fn audio(self) -> bool {
        matches!(self, ModSource::Osc(_) | ModSource::Filter(_) | ModSource::Sub | ModSource::Noise)
    }

    /// Whether `target` follows this source sample by sample: an oscillator's pitch or a
    /// filter's cutoff, from a sound.
    pub fn audio_target(self, target: u16) -> bool {
        let t = target as usize;
        self.audio() && ((OSC_START..OSC_START + OSCS * OSC_PARAMS).contains(&t) && matches!((t - OSC_START) % OSC_PARAMS, OSC_SEMITONES | OSC_FINE | OSC_COARSE) || (FILTER_START..FILTER_START + FILTERS * FILTER_PARAMS).contains(&t) && (t - FILTER_START) % FILTER_PARAMS == FILTER_CUTOFF)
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
            ModSource::Osc(i) => OSC_NAMES.get(i as usize).copied().unwrap_or("Osc ?").into(),
            ModSource::Filter(i) => format!("Filter {}", ["A", "B"].get(i as usize).unwrap_or(&"?")),
            ModSource::Sub => "Sub".into(),
            ModSource::Noise => "Noise".into(),
            ModSource::ActiveVoices => "Voices playing".into(),
            ModSource::Alternate(i) => format!("Alternate {}", i + 1),
            ModSource::Random2 => "Random 2".into(),
            ModSource::RandomSteps => "Random steps".into(),
            ModSource::ReleaseVelocity => "Release velocity".into(),
            ModSource::VoiceIndex => "Voice number".into(),
            ModSource::VoiceMod(i) => format!("Voice mod {}", i + 1),
            ModSource::MpeX => "MPE X".into(),
            ModSource::MpeY => "MPE Y".into(),
            ModSource::MpeZ => "MPE Z".into(),
            ModSource::PolyPressure => "Poly pressure".into(),
            ModSource::Fixed => "Fixed".into(),
        }
    }

    /// Whether it swings either side of zero rather than from 0 to 1.
    pub fn bipolar(self) -> bool {
        matches!(self, ModSource::PitchBend | ModSource::Lfo(_) | ModSource::Osc(_) | ModSource::Filter(_) | ModSource::Sub | ModSource::Noise | ModSource::MpeX)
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
    /// The second source counts down from 1 instead of up.
    #[serde(default)]
    pub aux_invert: bool,
    /// Bends the second source as `curve` bends the first.
    #[serde(default)]
    pub aux_curve: f32,
    /// Scales what the link adds, 0 to 1.
    #[serde(default = "one")]
    pub scale: f32,
    /// Seconds the link takes to rise and to fall, smoothing it.
    #[serde(default)]
    pub slew: [f32; 2],
    /// A drawn curve the source goes through instead of `curve`: nine levels from 0 to 1, evenly
    /// across.
    #[serde(default)]
    pub shape: Option<[f32; 9]>,
}

fn one() -> f32 {
    1.0
}

impl Route {
    pub fn new(source: ModSource, target: u16, amount: f32) -> Route {
        Route { on: true, source, target, amount, aux: None, curve: 0.0, bipolar: false, aux_invert: false, aux_curve: 0.0, scale: 1.0, slew: [0.0; 2], shape: None }
    }

    /// `x`, from 0 to 1, through the drawn shape.
    pub fn shaped(shape: &[f32; 9], x: f32) -> f32 {
        let at = x.clamp(0.0, 1.0) * 8.0;
        let i = (at as usize).min(7);
        shape[i] + (shape[i + 1] - shape[i]) * (at - i as f32)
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
    /// Which notes keep playing when there are too many.
    #[serde(default)]
    pub steal: Steal,
    /// A key played again while it sounds takes over its voice instead of adding one.
    #[serde(default)]
    pub one_per_note: bool,
    /// The glide's shape: above 0 it leaves fast and settles, below it leaves slowly.
    #[serde(default)]
    pub glide_curve: f32,
    /// The glide time is for an octave; shorter leaps take less.
    #[serde(default)]
    pub scaled_glide: bool,
}

impl Default for Voicing {
    fn default() -> Self {
        Voicing { polyphony: 16, mono: false, legato: false, always_glide: false, velocity: 0.7, bend_range: 2.0, steal: Steal::Oldest, one_per_note: false, glide_curve: 0.0, scaled_glide: false }
    }
}

choice! {
    /// Which voice gives way to a new note when every voice is playing: the one that isn't this.
    Steal {
        Oldest => "Keep newest",
        Newest => "Keep oldest",
        Lowest => "Keep highest",
        Highest => "Keep lowest",
        Quietest => "Keep loudest",
    }
}

/// Spread each voice a little apart, and a sequence a step a voice for the voice mod sources.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceControl {
    /// How far each voice's pan strays, 0 to 1.
    pub pan: f32,
    /// How far each voice's pitch strays, in cents.
    pub detune: f32,
    /// How far each voice's filter cutoffs stray, 0 to 1 for up to two octaves each way.
    pub cutoff: f32,
    /// How far each voice's envelope times stray, 0 to 1.
    pub env: f32,
    /// Scales every envelope's times.
    pub env_scale: f32,
    /// Scales every LFO's rate.
    pub lfo_scale: f32,
    /// Two sequences of levels, 0 to 1, a step for each new voice: Voice mod 1 and 2.
    pub steps: [Vec<f32>; 2],
}

impl Default for VoiceControl {
    fn default() -> Self {
        VoiceControl { pan: 0.0, detune: 0.0, cutoff: 0.0, env: 0.0, env_scale: 1.0, lfo_scale: 1.0, steps: [vec![0.0, 1.0], vec![0.0, 0.33, 0.67, 1.0]] }
    }
}

choice! {
    /// How many times over the voices are worked out, to keep high harmonics clean.
    Quality {
        Draft => "Draft",
        High => "High · 2×",
        Ultra => "Ultra · 4×",
    }
}

impl Quality {
    pub fn factor(self) -> usize {
        match self {
            Quality::Draft => 1,
            Quality::High => 2,
            Quality::Ultra => 4,
        }
    }
}

/// What pitch each note plays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tuning {
    /// The A above middle C, in Hz.
    pub concert: f32,
    /// A tuning file's name and each note's offset from equal temperament, in cents.
    pub table: Option<(String, Vec<f32>)>,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning { concert: 440.0, table: None }
    }
}

impl Tuning {
    /// The equal-tempered pitch that sounds as `pitch` does in this tuning.
    pub fn pitch(&self, pitch: f32) -> f32 {
        let mut p = pitch + 12.0 * (self.concert / 440.0).max(1e-3).log2();
        if let Some((_, cents)) = &self.table
            && !cents.is_empty()
        {
            let at = pitch.clamp(0.0, (cents.len() - 1) as f32);
            let i = (at as usize).min(cents.len() - 1);
            let j = (i + 1).min(cents.len() - 1);
            p += (cents[i] + (cents[j] - cents[i]) * (at - i as f32)) / 100.0;
        }
        p
    }

    /// Read an AnaMark tuning file's exact tuning: each note's absolute cents above MIDI note 0's
    /// 8.1758 Hz, turned into offsets.
    pub fn parse_tun(text: &str) -> Option<Vec<f32>> {
        let mut cents = vec![0.0f32; 128];
        let mut found = false;
        let mut section = String::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line.to_ascii_lowercase();
                continue;
            }
            if section != "[exact tuning]" && section != "[tuning]" {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let Some(n) = k.trim().strip_prefix("note").and_then(|n| n.trim().parse::<usize>().ok()).filter(|&n| n < 128) else { continue };
            let Ok(abs) = v.trim().parse::<f32>() else { continue };
            cents[n] = abs - n as f32 * 100.0;
            found = true;
        }
        found.then_some(cents)
    }
}

choice! {
    /// The order an arpeggiator plays the held keys in.
    ArpMode {
        Up => "Up",
        Down => "Down",
        UpDown => "Up and down",
        DownUp => "Down and up",
        UpAndDown => "Up and down, ends twice",
        DownAndUp => "Down and up, ends twice",
        ThumbUp => "Thumb up",
        ThumbUpDown => "Thumb up and down",
        PinkyUp => "Pinky up",
        PinkyUpDown => "Pinky up and down",
        Converge => "Converge",
        Diverge => "Diverge",
        ConDiverge => "Converge and diverge",
        Chord => "Chord",
        Random => "Random",
        RandomNoRepeat => "Random, no repeats",
        Drift => "Drift",
        Shuffle => "Shuffled once",
        Played => "As played",
        Pattern => "Pattern",
    }
}

choice! {
    /// The order an arpeggiator climbs its octaves in.
    ArpRange {
        Up => "Up",
        Down => "Down",
        UpDown => "Up and down",
        DownUp => "Down and up",
        Random => "Random",
    }
}

choice! {
    /// What starts an arpeggio from its beginning again.
    ArpRestart {
        First => "First key",
        Off => "Never",
        Note => "Every key",
        Beats => "Every few beats",
    }
}

choice! {
    /// The order a pattern's steps, or a clip's, run in.
    StepOrder {
        Forward => "Forward",
        Reverse => "Reverse",
        Pendulum => "Pendulum",
        Random => "Random",
        RandomNoRepeat => "Random, no repeats",
        RandomStart => "Random start",
        RandomEnd => "Random end",
        OneShot => "Once",
        Static => "A step a key",
    }
}

choice! {
    /// What a pattern's step plays.
    StepPlay {
        Held => "Held key",
        Newest => "Newest keys",
        Chord => "Chord",
        NewChord => "Chord of new keys",
    }
}

/// One step of an arpeggiator's pattern.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PatternStep {
    /// Which held key it plays, counting from the lowest (or newest), or none for a rest.
    pub key: Option<u8>,
    /// How many steps it lasts.
    pub length: u8,
    /// Semitones up, 0 to 24.
    pub pitch: u8,
    /// Added to the velocity, 0 to 1.
    pub accent: f32,
    /// How far through the step a chord's notes spread, 0 to 1.
    pub strum: f32,
}

impl Default for PatternStep {
    fn default() -> Self {
        PatternStep { key: Some(0), length: 1, pitch: 0, accent: 0.0, strum: 0.0 }
    }
}

/// The most steps a pattern holds.
pub const PATTERN_STEPS: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pattern {
    pub steps: Vec<PatternStep>,
    pub order: StepOrder,
    pub play: StepPlay,
    /// A key past the number held wraps round to the lowest; otherwise its step rests.
    pub wrap: bool,
}

impl Default for Pattern {
    fn default() -> Self {
        Pattern { steps: (0..4).map(|k| PatternStep { key: Some(k), ..PatternStep::default() }).collect(), order: StepOrder::Forward, play: StepPlay::Held, wrap: true }
    }
}

/// One of the arpeggiator's settings, picked by its slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ArpSlot {
    pub mode: ArpMode,
    /// Beats each step lasts while synced.
    pub rate: f32,
    /// Steps a second when not synced.
    pub hz: Option<f32>,
    /// How many octaves it climbs.
    pub octaves: u8,
    pub range: ArpRange,
    /// Semitones each octave of the range moves, 12 for octaves.
    pub shift: i8,
    /// Which step it starts from.
    pub offset: u8,
    /// How many times each note plays.
    pub repeats: u8,
    /// How much of each step its note holds, 0 to 1.
    pub gate: f32,
    /// How likely each step is to play, 0 to 1.
    pub chance: f32,
    /// How much later every second step comes, 0 to 1.
    pub swing: f32,
    /// How far each chord's notes spread through the step, 0 to 1.
    pub strum: f32,
    /// A velocity every note plays at instead of its key's.
    pub velocity: Option<u8>,
    /// How far each step moves the velocity towards `target`, 0 to 1.
    pub decay: f32,
    pub target: u8,
    pub restart: ArpRestart,
    /// The beats between restarts, for the beats restart.
    pub restart_beats: f32,
    pub pattern: Pattern,
}

impl Default for ArpSlot {
    fn default() -> Self {
        ArpSlot {
            mode: ArpMode::Up,
            rate: 0.25,
            hz: None,
            octaves: 1,
            range: ArpRange::Up,
            shift: 12,
            offset: 0,
            repeats: 1,
            gate: 0.6,
            chance: 1.0,
            swing: 0.0,
            strum: 0.0,
            velocity: None,
            decay: 0.0,
            target: 0,
            restart: ArpRestart::First,
            restart_beats: 4.0,
            pattern: Pattern::default(),
        }
    }
}

/// How many settings the arpeggiator holds.
pub const ARP_SLOTS: usize = 12;

/// Plays the held notes one after another in time with the song.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Arp {
    pub on: bool,
    pub slots: [ArpSlot; ARP_SLOTS],
    /// The slot playing.
    pub slot: u8,
    /// The octave whose keys pick the slot instead of playing, if any.
    pub trigger: Option<i8>,
    /// Keep playing the last notes held after they're let go, until new ones are pressed.
    pub latch: bool,
    /// The sustain pedal latches while it's down.
    pub pedal_latch: bool,
    /// The keys play as they are too.
    pub thru: bool,
    /// A new arpeggio waits for the next of these many beats while the song plays; 0 starts at once.
    pub quantise: f32,
}

impl Default for Arp {
    fn default() -> Self {
        Arp { on: false, slots: Default::default(), slot: 0, trigger: None, latch: false, pedal_latch: true, thru: false, quantise: 0.0 }
    }
}

impl Arp {
    pub const RATES: [(f32, &'static str); 12] = [
        (0.0625, "1/64"),
        (0.125, "1/32"),
        (1.0 / 6.0, "1/16 T"),
        (0.25, "1/16"),
        (0.375, "1/16 D"),
        (1.0 / 3.0, "1/8 T"),
        (0.5, "1/8"),
        (0.75, "1/8 D"),
        (2.0 / 3.0, "1/4 T"),
        (1.0, "1/4"),
        (2.0, "1/2"),
        (4.0, "1 bar"),
    ];

    pub fn rate_name(rate: f32) -> &'static str {
        Arp::RATES.iter().min_by(|a, b| (a.0 - rate).abs().total_cmp(&(b.0 - rate).abs())).map_or("?", |r| r.1)
    }

    pub fn current(&self) -> &ArpSlot {
        &self.slots[self.slot as usize % ARP_SLOTS]
    }

    /// The slot a key picks, if it's in the trigger octave.
    pub fn slot_for(&self, pitch: u8) -> Option<usize> {
        let c = (self.trigger? as i32 + 1) * 12;
        (c..c + ARP_SLOTS as i32).contains(&(pitch as i32)).then(|| (pitch as i32 - c) as usize)
    }
}

macro_rules! scales {
    ($($v:ident => $name:literal, [$($d:literal),*];)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
        pub enum Scale {
            #[default]
            $($v,)*
        }

        impl Scale {
            pub const ALL: [Scale; [$(Scale::$v),*].len()] = [$(Scale::$v),*];

            pub fn name(self) -> &'static str {
                match self { $(Scale::$v => $name,)* }
            }

            /// The degrees it holds, a bit for each semitone above the root.
            fn mask(self) -> u16 {
                match self { $(Scale::$v => 0 $(| 1 << $d)*,)* }
            }
        }
    };
}

scales! {
    Chromatic => "Chromatic", [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    Major => "Major", [0, 2, 4, 5, 7, 9, 11];
    Minor => "Minor", [0, 2, 3, 5, 7, 8, 10];
    Dorian => "Dorian", [0, 2, 3, 5, 7, 9, 10];
    Phrygian => "Phrygian", [0, 1, 3, 5, 7, 8, 10];
    Lydian => "Lydian", [0, 2, 4, 6, 7, 9, 11];
    Mixolydian => "Mixolydian", [0, 2, 4, 5, 7, 9, 10];
    Locrian => "Locrian", [0, 1, 3, 5, 6, 8, 10];
    HarmonicMinor => "Harmonic minor", [0, 2, 3, 5, 7, 8, 11];
    MelodicMinor => "Melodic minor", [0, 2, 3, 5, 7, 9, 11];
    HarmonicMajor => "Harmonic major", [0, 2, 4, 5, 7, 8, 11];
    PhrygianDominant => "Phrygian dominant", [0, 1, 4, 5, 7, 8, 10];
    DoubleHarmonic => "Double harmonic", [0, 1, 4, 5, 7, 8, 11];
    HungarianMinor => "Hungarian minor", [0, 2, 3, 6, 7, 8, 11];
    LydianDominant => "Lydian dominant", [0, 2, 4, 6, 7, 9, 10];
    Altered => "Altered", [0, 1, 3, 4, 6, 8, 10];
    WholeTone => "Whole tone", [0, 2, 4, 6, 8, 10];
    Diminished => "Diminished", [0, 2, 3, 5, 6, 8, 9, 11];
    DiminishedHalf => "Half-whole diminished", [0, 1, 3, 4, 6, 7, 9, 10];
    Augmented => "Augmented", [0, 3, 4, 7, 8, 11];
    MajorPentatonic => "Major pentatonic", [0, 2, 4, 7, 9];
    MinorPentatonic => "Minor pentatonic", [0, 3, 5, 7, 10];
    Blues => "Blues", [0, 3, 5, 6, 7, 10];
    MajorBlues => "Major blues", [0, 2, 3, 4, 7, 9];
    Bebop => "Bebop dominant", [0, 2, 4, 5, 7, 9, 10, 11];
    Hirajoshi => "Hirajōshi", [0, 2, 3, 7, 8];
    InSen => "In-sen", [0, 1, 5, 7, 10];
    Iwato => "Iwato", [0, 1, 5, 6, 10];
    Pelog => "Pelog", [0, 1, 3, 7, 8];
    Egyptian => "Egyptian", [0, 2, 5, 7, 10];
    Prometheus => "Prometheus", [0, 2, 4, 6, 9, 10];
    Enigmatic => "Enigmatic", [0, 1, 4, 6, 8, 10, 11];
}

/// How many clips the sequencer holds, one for each key of its trigger octave.
pub const CLIPS: usize = 12;
/// Ticks in a beat, the clips' finest timing.
pub const TICKS: u32 = 96;
/// The longest clip, in beats.
pub const CLIP_BEATS: u32 = 64;

/// A note in a clip: where it starts and how long it lasts in ticks, and its pitch in semitones
/// from the sequencer's root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ClipNote {
    pub at: u32,
    pub length: u32,
    pub pitch: i8,
    pub velocity: u8,
    #[serde(default)]
    pub muted: bool,
}

choice! {
    /// What the keys outside the trigger octave do to a playing clip.
    KeySpan {
        Mono => "Last key transposes",
        Poly => "Each key plays a copy",
        Offset => "Transposes while held",
        Off => "Nothing",
    }
}

/// A loop of notes the sequencer plays while its key is held.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Clip {
    pub name: String,
    /// How long it is, in ticks.
    pub length: u32,
    pub notes: Vec<ClipNote>,
    pub keys: KeySpan,
    pub transpose: i8,
    /// The order its steps play in, a step being `grid` ticks.
    pub order: StepOrder,
    pub grid: u32,
    /// How fast it plays, 1 being as written.
    pub speed: f32,
    /// It waits for the next of these many beats to start while the song plays; 0 starts at once.
    pub quantise: f32,
    /// Its key starts it from the beginning; otherwise it carries on from where the song is.
    pub restart: bool,
    /// Its key's velocity scales its notes.
    pub velocity: bool,
    /// It stops when its key is let go; otherwise its key starts and stops it.
    pub hold: bool,
    /// Where its loop runs, in ticks.
    pub start: u32,
    pub end: u32,
    /// Where it starts playing, in ticks, before reaching the loop.
    pub offset: u32,
    /// After the end it goes back to the start; otherwise to the beginning.
    pub wrap: bool,
}

impl Default for Clip {
    fn default() -> Self {
        Clip {
            name: String::new(),
            length: 4 * TICKS,
            notes: Vec::new(),
            keys: KeySpan::Mono,
            transpose: 0,
            order: StepOrder::Forward,
            grid: TICKS / 4,
            speed: 1.0,
            quantise: 0.0,
            restart: true,
            velocity: false,
            hold: true,
            start: 0,
            end: 4 * TICKS,
            offset: 0,
            wrap: true,
        }
    }
}

/// The ways a clip's notes are worked on, chosen ones by their indices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ClipOp {
    /// Copies the chosen notes straight after the last of them.
    Duplicate,
    Delete,
    /// Cuts each chosen note into pieces a grid step long.
    Chop,
    /// Moves each chosen note to the nearest note in the keyboard's scale.
    ConformToScale,
    /// Stretches each chosen note to the next one.
    Legato,
    /// Mutes the chosen notes, or unmutes them if they're all muted.
    Mute,
    /// Moves each chosen note's start to the grid, by the share given, 0 to 1.
    Quantise(f32),
    /// Plays the chosen notes backwards in the span they cover.
    Reverse,
    /// Scales the chosen notes' timing from the first of them.
    ScaleTime(f32),
    /// Scales the whole clip's timing and length.
    ScaleClip(f32),
    /// Moves the chosen notes by ticks and semitones.
    Move(i32, i8),
    /// Changes the chosen notes' lengths by ticks.
    Resize(i32),
    /// Sets the chosen notes' velocity.
    Velocity(u8),
}

impl Clip {
    /// The note at `tick` and `pitch`, if one covers it.
    pub fn note_at(&self, tick: u32, pitch: i8) -> Option<usize> {
        self.notes.iter().position(|n| n.pitch == pitch && (n.at..n.at + n.length.max(1)).contains(&tick))
    }

    /// Add a note a grid step long at `tick` and `pitch`, or remove the note there.
    pub fn toggle(&mut self, tick: u32, pitch: i8, velocity: u8) {
        match self.note_at(tick, pitch) {
            Some(i) => {
                self.notes.remove(i);
            }
            None if tick < self.length => {
                let at = tick / self.grid.max(1) * self.grid.max(1);
                self.notes.push(ClipNote { at, length: self.grid.max(1), pitch, velocity, muted: false });
                self.sort();
            }
            None => {}
        }
    }

    pub fn sort(&mut self) {
        self.notes.sort_by_key(|n| (n.at, n.pitch));
    }

    /// Set its length, keeping the loop inside it.
    pub fn set_length(&mut self, ticks: u32) {
        let old = self.length;
        self.length = ticks.clamp(TICKS / 4, CLIP_BEATS * TICKS);
        if self.end == old || self.end > self.length {
            self.end = self.length;
        }
        self.start = self.start.min(self.end.saturating_sub(1));
        self.offset = self.offset.min(self.length.saturating_sub(1));
    }

    /// Work `op` on the notes at `chosen`, every note when it's empty. Returns the indices of
    /// the notes it leaves chosen.
    pub fn apply(&mut self, op: ClipOp, chosen: &[usize], keyboard: &Keyboard) -> Vec<usize> {
        let all: Vec<usize> = if chosen.is_empty() { (0..self.notes.len()).collect() } else { chosen.iter().copied().filter(|&i| i < self.notes.len()).collect() };
        let grid = self.grid.max(1);
        let picked: Vec<ClipNote> = all.iter().map(|&i| self.notes[i]).collect();
        let first = picked.iter().map(|n| n.at).min().unwrap_or(0);
        let last = picked.iter().map(|n| n.at + n.length).max().unwrap_or(0);
        let keep = |notes: &mut Vec<ClipNote>, all: &[usize]| {
            let mut sorted = all.to_vec();
            sorted.sort_unstable();
            for &i in sorted.iter().rev() {
                notes.remove(i);
            }
        };
        let mut fresh: Vec<ClipNote> = match op {
            ClipOp::Duplicate => {
                let span = last - first;
                let copies: Vec<ClipNote> = picked.iter().map(|n| ClipNote { at: n.at + span, ..*n }).filter(|n| n.at < CLIP_BEATS * TICKS).collect();
                if last + span > self.length {
                    self.set_length((last + span).div_ceil(TICKS) * TICKS);
                }
                self.notes.extend(copies.iter().copied());
                self.sort();
                return copies.iter().filter_map(|c| self.notes.iter().position(|n| n == c)).collect();
            }
            ClipOp::Delete => {
                keep(&mut self.notes, &all);
                return Vec::new();
            }
            ClipOp::Chop => picked.iter().flat_map(|n| (0..n.length.div_ceil(grid)).map(move |k| ClipNote { at: n.at + k * grid, length: grid.min(n.length - k * grid), ..*n })).collect(),
            ClipOp::ConformToScale => picked.iter().map(|n| ClipNote { pitch: (keyboard.map((60 + n.pitch as i32).clamp(0, 127) as u8) as i32 - 60 - keyboard.transpose as i32).clamp(-60, 67) as i8, ..*n }).collect(),
            ClipOp::Legato => {
                let mut v = picked.clone();
                v.sort_by_key(|n| n.at);
                let starts: Vec<u32> = v.iter().map(|n| n.at).collect();
                for n in v.iter_mut() {
                    let next = starts.iter().copied().find(|&s| s > n.at).unwrap_or(self.length.max(n.at + 1));
                    n.length = next - n.at;
                }
                v
            }
            ClipOp::Mute => {
                let all_muted = picked.iter().all(|n| n.muted);
                picked.iter().map(|n| ClipNote { muted: !all_muted, ..*n }).collect()
            }
            ClipOp::Quantise(share) => picked.iter().map(|n| {
                let to = ((n.at as f32 / grid as f32).round() * grid as f32) as i64;
                ClipNote { at: (n.at as i64 + ((to - n.at as i64) as f32 * share.clamp(0.0, 1.0)).round() as i64).max(0) as u32, ..*n }
            }).collect(),
            ClipOp::Reverse => picked.iter().map(|n| ClipNote { at: first + (last - (n.at + n.length)), ..*n }).collect(),
            ClipOp::ScaleTime(k) => picked.iter().map(|n| ClipNote { at: first + ((n.at - first) as f32 * k) as u32, length: ((n.length as f32 * k) as u32).max(1), ..*n }).collect(),
            ClipOp::ScaleClip(k) => {
                let k = k.max(0.01);
                for n in self.notes.iter_mut() {
                    n.at = (n.at as f32 * k) as u32;
                    n.length = ((n.length as f32 * k) as u32).max(1);
                }
                self.start = (self.start as f32 * k) as u32;
                self.end = (self.end as f32 * k) as u32;
                self.offset = (self.offset as f32 * k) as u32;
                self.length = ((self.length as f32 * k) as u32).clamp(TICKS / 4, CLIP_BEATS * TICKS);
                self.end = self.end.min(self.length);
                self.notes.retain(|n| n.at < self.length);
                return all;
            }
            ClipOp::Move(dt, dp) => picked.iter().map(|n| ClipNote { at: (n.at as i64 + dt as i64).max(0) as u32, pitch: (n.pitch as i32 + dp as i32).clamp(-60, 67) as i8, ..*n }).collect(),
            ClipOp::Resize(dl) => picked.iter().map(|n| ClipNote { length: (n.length as i64 + dl as i64).max(1) as u32, ..*n }).collect(),
            ClipOp::Velocity(v) => picked.iter().map(|n| ClipNote { velocity: v.clamp(1, 127), ..*n }).collect(),
        };
        keep(&mut self.notes, &all);
        fresh.retain(|n| n.at < self.length);
        self.notes.extend(fresh.iter().copied());
        self.sort();
        fresh.iter().filter_map(|c| self.notes.iter().position(|n| n == c)).collect()
    }
}

/// Clips of notes, each started by a key of the trigger octave and played in time with the
/// song. Keys outside that octave move the playing clip from its root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sequencer {
    pub on: bool,
    /// The octave whose keys start the clips, C of octave 4 being middle C.
    pub trigger: i8,
    /// The note a clip's pitch 0 plays.
    pub root: u8,
    /// Several clips can play at once; otherwise a new one stops the last.
    pub poly: bool,
    pub clips: [Clip; CLIPS],
}

impl Default for Sequencer {
    fn default() -> Self {
        Sequencer { on: false, trigger: 1, root: 60, poly: false, clips: Default::default() }
    }
}

impl Sequencer {
    /// The clip a key starts, if it's in the trigger octave.
    pub fn clip_for(&self, pitch: u8) -> Option<usize> {
        let c = (self.trigger as i32 + 1) * 12;
        (c..c + CLIPS as i32).contains(&(pitch as i32)).then(|| (pitch as i32 - c) as usize)
    }

    /// The key that starts clip `k`.
    pub fn key_of(&self, k: usize) -> u8 {
        ((self.trigger as i32 + 1) * 12 + k as i32).clamp(0, 127) as u8
    }
}

/// What the keys play: moved by a number of semitones, then held to a scale.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Keyboard {
    pub transpose: i8,
    /// The scale's root, 0 for C to 11 for B.
    pub root: u8,
    pub scale: Scale,
    /// Delays every other step of the arpeggiator, clips and swinging LFOs, 0 to 1.
    #[serde(default)]
    pub swing: f32,
    /// The steps that swing, in beats.
    #[serde(default = "sixteenth")]
    pub swing_rate: f32,
}

fn sixteenth() -> f32 {
    0.25
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard { transpose: 0, root: 0, scale: Scale::Chromatic, swing: 0.0, swing_rate: 0.25 }
    }
}

impl Keyboard {
    /// How far a step at `pos` beats is pushed late by the swing, in beats.
    pub fn swung(&self, pos: f64) -> f64 {
        let rate = self.swing_rate.max(1.0 / 64.0) as f64;
        if (pos / rate).round() as i64 % 2 == 1 { self.swing.clamp(0.0, 1.0) as f64 * rate * 0.5 } else { 0.0 }
    }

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

/// The effect racks: the main one and two buses, where each bus goes, and the output levels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Effects {
    /// Main, Bus 1 and Bus 2.
    pub racks: [Vec<RackFx>; 3],
    /// Whether each rack's effects run.
    pub racks_on: [bool; 3],
    /// Where each filter's output goes.
    pub filter_outs: [FilterOut; FILTERS],
    /// The first envelope shapes each filter's level going out.
    pub filter_env: [bool; FILTERS],
    /// Where each bus goes after its effects.
    pub bus_outs: [BusOut; 2],
    /// Each bus's level in dB.
    pub bus_levels: [f32; 2],
    /// The main rack's output and the direct output, in dB.
    pub main_level: f32,
    pub direct_level: f32,
    /// How each rack splits its sound.
    pub splits: [Split; 3],
    /// Each rack's crossovers in Hz: low to mid (or high), and mid to high.
    pub crossovers: [[f32; 2]; 3],
    /// Each split part's effects are skipped when off.
    pub lanes_on: [[bool; 3]; 3],
    /// Bus 1, Bus 2, Main and Direct's pan, width (−1 swaps the sides) and switches.
    pub pans: [f32; BUSES],
    pub widths: [f32; BUSES],
    pub switches: [Switches; BUSES],
}

impl Default for Effects {
    fn default() -> Self {
        Effects {
            racks: Default::default(),
            racks_on: [true; 3],
            filter_outs: [FilterOut::Main; FILTERS],
            filter_env: [true; FILTERS],
            bus_outs: [BusOut::Main; 2],
            bus_levels: [0.0; 2],
            main_level: 0.0,
            direct_level: 0.0,
            splits: [Split::Off; 3],
            crossovers: [[250.0, 2500.0]; 3],
            lanes_on: [[true; 3]; 3],
            pans: [0.0; BUSES],
            widths: [1.0; BUSES],
            switches: [Switches::default(); BUSES],
        }
    }
}

impl Effects {
    /// Where filter `k` sends its output once the order's settled: a pair pointing at each other
    /// runs A into B, and B goes to main.
    pub fn filter_out(&self, k: usize) -> FilterOut {
        let out = self.filter_outs[k];
        if k == 1 && out == FilterOut::Next && self.filter_outs[0] == FilterOut::Next { FilterOut::Main } else { out }
    }

    /// Whether Filter B runs before Filter A.
    pub fn b_first(&self) -> bool {
        self.filter_out(1) == FilterOut::Next
    }

    /// Where bus `k` goes once the order's settled: two buses pointing at each other send Bus 2
    /// to main.
    pub fn bus_out(&self, k: usize) -> BusOut {
        let out = self.bus_outs[k];
        if k == 1 && out == BusOut::Other && self.bus_outs[0] == BusOut::Other { BusOut::Main } else { out }
    }
}

/// The oscillators, each in a slot from A to H that stays its own while others come and go, so
/// links, automation and controllers keep pointing at the same one. A slot without one holds
/// the blank settings and doesn't run.
#[derive(Clone, Debug, PartialEq)]
pub struct Oscs {
    /// Which slots hold an oscillator.
    pub used: [bool; OSCS],
    pub osc: [Osc; OSCS],
    /// Each oscillator's audio file, for a table cut from it or its other modes.
    pub audio: [Option<PathBuf>; OSCS],
    /// Each oscillator's samples for its multisample mode.
    pub regions: [Vec<Region>; OSCS],
    /// Each oscillator's drawn remap curve for its remap warps, from 0 to 1 both ways.
    pub remaps: [Curve; OSCS],
    /// Each oscillator's slice starts, 0 to 1 through its file, for manual slicing.
    pub slices: [Vec<f32>; OSCS],
    /// Each spectral oscillator's drawn filter across its frequencies, 0 to 1 both ways.
    pub masks: [Curve; OSCS],
}

fn line() -> Curve {
    Curve::new(vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)])
}

fn flat() -> Curve {
    Curve::new(vec![Point::new(0.0, 1.0), Point::new(1.0, 1.0)])
}

impl Default for Oscs {
    fn default() -> Self {
        Oscs {
            used: [false; OSCS],
            osc: std::array::from_fn(Oscs::blank),
            audio: Default::default(),
            regions: Default::default(),
            remaps: std::array::from_fn(|_| line()),
            slices: Default::default(),
            masks: std::array::from_fn(|_| flat()),
        }
    }
}

impl std::ops::Index<usize> for Oscs {
    type Output = Osc;

    fn index(&self, o: usize) -> &Osc {
        &self.osc[o]
    }
}

impl std::ops::IndexMut<usize> for Oscs {
    fn index_mut(&mut self, o: usize) -> &mut Osc {
        &mut self.osc[o]
    }
}

impl Oscs {
    /// The settings an empty slot `o` holds: a new oscillator's, off, its warps reading the next.
    fn blank(o: usize) -> Osc {
        Osc { warp_sources: [WarpSource::Osc(((o + 1) % OSCS) as u8); 2], ..Osc::default() }
    }

    pub fn has(&self, o: usize) -> bool {
        self.used.get(o).copied().unwrap_or(false)
    }

    /// The slots holding an oscillator, in order.
    pub fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        (0..OSCS).filter(|&o| self.used[o])
    }

    /// Each oscillator with its slot.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &Osc)> {
        self.slots().map(|o| (o, &self.osc[o]))
    }

    pub fn count(&self) -> usize {
        self.used.iter().filter(|&&u| u).count()
    }

    /// The first empty slot.
    pub fn free(&self) -> Option<usize> {
        self.used.iter().position(|&u| !u)
    }

    /// Empty slot `o`.
    fn clear(&mut self, o: usize) {
        self.used[o] = false;
        self.osc[o] = Oscs::blank(o);
        self.audio[o] = None;
        self.regions[o] = Vec::new();
        self.remaps[o] = line();
        self.slices[o] = Vec::new();
        self.masks[o] = flat();
    }
}

/// An oscillator as saved, with its slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SavedOsc {
    /// Its slot, 0 for A to 7 for H.
    pub slot: u8,
    pub osc: Osc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
    #[serde(default = "line")]
    pub remap: Curve,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<f32>,
    #[serde(default = "flat")]
    pub mask: Curve,
}

impl Serialize for Oscs {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        let saved: Vec<SavedOsc> = self
            .slots()
            .map(|o| SavedOsc { slot: o as u8, osc: self.osc[o], audio: self.audio[o].clone(), regions: self.regions[o].clone(), remap: self.remaps[o].clone(), slices: self.slices[o].clone(), mask: self.masks[o].clone() })
            .collect();
        saved.serialize(ser)
    }
}

impl<'de> Deserialize<'de> for Oscs {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let mut oscs = Oscs::default();
        for s in Vec::<SavedOsc>::deserialize(de)? {
            let o = s.slot as usize;
            if o >= OSCS {
                return Err(serde::de::Error::custom(format!("oscillator slot {o} is past the last, {}", OSCS - 1)));
            }
            oscs.used[o] = true;
            oscs.osc[o] = s.osc;
            oscs.audio[o] = s.audio;
            oscs.regions[o] = s.regions;
            oscs.remaps[o] = s.remap;
            oscs.slices[o] = s.slices;
            oscs.masks[o] = s.mask;
        }
        Ok(oscs)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Synthesiser {
    /// The oscillators there are, each with its slot.
    #[schemars(with = "Vec<SavedOsc>")]
    pub oscs: Oscs,
    pub sub: Sub,
    pub noise: Noise,
    /// The noise source's file, when it plays one.
    pub noise_audio: Option<PathBuf>,
    pub filters: [Filter; FILTERS],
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
    pub sequencer: Sequencer,
    /// What the velocity source gives for each velocity, both from 0 to 1.
    pub velocity_curve: Curve,
    /// What the note source gives for each note, both from 0 to 1 across the keys.
    pub note_curve: Curve,
    pub voice_control: VoiceControl,
    pub quality: Quality,
    pub tuning: Tuning,
    /// How every pan in it shares a sound between the sides.
    pub pan_law: crate::strip::PanLaw,
}

impl Default for Synthesiser {
    fn default() -> Self {
        let mut oscs = Oscs::default();
        oscs.used[0] = true;
        oscs[0].on = true;
        let mut filters = [Filter::default(); FILTERS];
        filters[0] = Filter { on: true, ..Filter::default() };
        let mut envs = [Env::default(); ENVS];
        envs[1] = Env { attack: 0.002, decay: 0.5, sustain: 0.2, release: 0.3, ..Env::default() };
        Synthesiser {
            oscs,
            sub: Sub::default(),
            noise: Noise::default(),
            noise_audio: None,
            filters,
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
            velocity_curve: line(),
            note_curve: line(),
            voice_control: VoiceControl::default(),
            quality: Quality::Draft,
            tuning: Tuning::default(),
            pan_law: crate::strip::PanLaw::default(),
        }
    }
}

/// A table of parameters, each with its index constant and the field it reads and writes.
macro_rules! param_table {
    ($d:tt $enum:ident, $table:ident, $ty:ty { $($konst:ident = $var:ident : ($($path:tt)+) => $p:expr,)* }) => {
        #[allow(dead_code)]
        #[derive(Clone, Copy)]
        enum $enum {
            $($var,)*
        }
        $(pub const $konst: usize = $enum::$var as usize;)*
        const $table: [Param; [$($enum::$var),*].len()] = [$($p,)*];

        impl $ty {
            fields! { $d
                fn (this, i) {
                    $(if i == $konst {
                        return Some(r!(this.$($path)+));
                    })*
                    None
                }
            }
        }
    };
}

param_table! { $ OscP, OSC, Osc {
    OSC_POSITION = Position: (position) => p("Position", 0.0, 1.0, 2.0 / 3.0, Unit::Percent, false),
    OSC_LEVEL = Level: (level) => p("Level", 0.0, 1.0, 0.75, Unit::Percent, false),
    OSC_PAN = Pan: (pan) => p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    OSC_SEMITONES = Semitones: (semitones) => p("Semitones", -24.0, 24.0, 0.0, Unit::Plain, false),
    OSC_FINE = Fine: (fine) => p("Fine", -100.0, 100.0, 0.0, Unit::Plain, false),
    OSC_DETUNE = Detune: (detune) => p("Detune", 0.0, 1.0, 0.25, Unit::Percent, false),
    OSC_BLEND = Blend: (blend) => p("Blend", 0.0, 1.0, 0.75, Unit::Percent, false),
    OSC_WIDTH = Width: (width) => p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_PHASE = Phase: (phase) => p("Phase", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_WARP = Warp1: (warp_amounts[0]) => p("Warp", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_WARP2 = Warp2: (warp_amounts[1]) => p("Warp 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_GRAIN = Grain: (grain_ms) => p("Grain size", 5.0, 1000.0, 80.0, Unit::Ms, true),
    OSC_DENSITY = Density: (density) => p("Density", 1.0, 256.0, 4.0, Unit::Plain, true),
    OSC_SPRAY = Spray: (spray) => p("Random offset", 0.0, 1.0, 0.1, Unit::Percent, false),
    OSC_GRAIN_PITCH = GrainPitch: (grain_pitch) => p("Random pitch", 0.0, 24.0, 0.0, Unit::Plain, false),
    OSC_SCAN = Scan: (scan) => p("Scan", -1.0, 1.0, 0.0, Unit::Plain, false),
    OSC_SHIFT = Shift: (shift) => p("Shift", -24.0, 24.0, 0.0, Unit::Plain, false),
    OSC_LOW = Low: (low_cut) => p("Low cut", 20.0, 20_000.0, 20.0, Unit::Hz, true),
    OSC_HIGH = High: (high_cut) => p("High cut", 20.0, 20_000.0, 20_000.0, Unit::Hz, true),
    OSC_COARSE = Coarse: (coarse) => p("Coarse", -48.0, 48.0, 0.0, Unit::Plain, false),
    OSC_RANDOM_PHASE = RandomPhase: (random_phase) => p("Phase random", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_BALANCE = Balance: (balance) => p("Filter balance", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_BUS1 = Bus1: (bus[0]) => p("Bus 1", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_BUS2 = Bus2: (bus[1]) => p("Bus 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_SPREAD_POSITION = SpreadPosition: (spread_position) => p("Unison position", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_SPREAD_WARP = SpreadWarp1: (spread_warps[0]) => p("Unison warp", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_SPREAD_WARP2 = SpreadWarp2: (spread_warps[1]) => p("Unison warp 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_UNISON_START = UnisonStart: (unison_start) => p("Unison start", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_UNISON_SPAN = UnisonSpan: (unison_span) => p("Unison span", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_END = End: (end) => p("End", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_LOOP_START = LoopStart: (loop_start) => p("Loop start", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_LOOP_END = LoopEnd: (loop_end) => p("Loop end", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_CROSSFADE = Crossfade: (crossfade) => p("Crossfade", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_WINDOW_AMOUNT = WindowAmount: (window_amount) => p("Window amount", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_WINDOW_SKEW = WindowSkew: (window_skew) => p("Window skew", -1.0, 1.0, 0.0, Unit::Plain, false),
    OSC_RAND_DIR = RandDir: (rand_dir) => p("Random direction", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_LENGTH = RandLength: (rand_length) => p("Random length", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_PAN = RandPan: (rand_pan) => p("Random pan", 0.0, 1.0, 0.5, Unit::Percent, false),
    OSC_RAND_LEVEL = RandLevel: (rand_level) => p("Random level", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_WINDOW = RandWindow: (rand_window) => p("Random window", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_SKEW = RandSkew: (rand_skew) => p("Random skew", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_WARP = RandWarp1: (rand_warps[0]) => p("Random warp", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RAND_WARP2 = RandWarp2: (rand_warps[1]) => p("Random warp 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_XY = Xy: (xy) => p("Pad", 0.0, 1.0, 0.5, Unit::Percent, false),
    OSC_SPEC_CUT = SpecCut: (spectral_cut) => p("Spectral cutoff", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_SPEC_MIX = SpecMix: (spectral_mix) => p("Spectral mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    OSC_TIMBRE = Timbre: (timbre) => p("Timbre", -24.0, 24.0, 0.0, Unit::Plain, false),
    OSC_SLICE = Slice: (slice) => p("Slice", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_RANDOM_START = RandomStart: (random_start) => p("Random start", 0.0, 1.0, 0.0, Unit::Percent, false),
    OSC_MUTE = Mute: (switches.mute) => SWITCHES[0],
    OSC_SOLO = Solo: (switches.solo) => SWITCHES[1],
    OSC_POLARITY = Polarity: (switches.polarity) => SWITCHES[2],
}}

param_table! { $ SubP, SUB, Sub {
    SUB_LEVEL = Level: (level) => p("Level", 0.0, 1.0, 0.6, Unit::Percent, false),
    SUB_PAN = Pan: (pan) => p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    SUB_COARSE = Coarse: (coarse) => p("Coarse", -24.0, 24.0, 0.0, Unit::Plain, false),
    SUB_PHASE = Phase: (phase) => p("Phase", 0.0, 1.0, 0.0, Unit::Percent, false),
    SUB_BALANCE = Balance: (balance) => p("Filter balance", 0.0, 1.0, 0.0, Unit::Percent, false),
    SUB_BUS1 = Bus1: (bus[0]) => p("Bus 1", 0.0, 1.0, 0.0, Unit::Percent, false),
    SUB_BUS2 = Bus2: (bus[1]) => p("Bus 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    SUB_MUTE = Mute: (switches.mute) => SWITCHES[0],
    SUB_SOLO = Solo: (switches.solo) => SWITCHES[1],
    SUB_POLARITY = Polarity: (switches.polarity) => SWITCHES[2],
}}

param_table! { $ NoiseP, NOISE, Noise {
    NOISE_LEVEL = Level: (level) => p("Level", 0.0, 1.0, 0.3, Unit::Percent, false),
    NOISE_PAN = Pan: (pan) => p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    NOISE_PITCH = Pitch: (pitch) => p("Pitch", 0.0, 1.0, 0.5, Unit::Percent, false),
    NOISE_FINE = Fine: (fine) => p("Fine", -100.0, 100.0, 0.0, Unit::Plain, false),
    NOISE_BEGIN = Start: (start) => p("Start", 0.0, 1.0, 0.0, Unit::Percent, false),
    NOISE_RANDOM = Random: (random) => p("Random start", 0.0, 1.0, 1.0, Unit::Percent, false),
    NOISE_STEREO = Stereo: (stereo) => p("Stereo", 0.0, 1.0, 1.0, Unit::Percent, false),
    NOISE_FILTER = FilterTilt: (filter) => p("Filter", -1.0, 1.0, 0.0, Unit::Plain, false),
    NOISE_BALANCE = Balance: (balance) => p("Filter balance", 0.0, 1.0, 0.0, Unit::Percent, false),
    NOISE_BUS1 = Bus1: (bus[0]) => p("Bus 1", 0.0, 1.0, 0.0, Unit::Percent, false),
    NOISE_BUS2 = Bus2: (bus[1]) => p("Bus 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    NOISE_MUTE = Mute: (switches.mute) => SWITCHES[0],
    NOISE_SOLO = Solo: (switches.solo) => SWITCHES[1],
    NOISE_POLARITY = Polarity: (switches.polarity) => SWITCHES[2],
}}

param_table! { $ FilterP, FILTER, Filter {
    FILTER_CUTOFF = Cutoff: (cutoff) => p("Cutoff", 20.0, 20_000.0, 3000.0, Unit::Hz, true),
    FILTER_RESONANCE = Resonance: (resonance) => p("Resonance", 0.0, 1.0, 0.2, Unit::Percent, false),
    FILTER_DRIVE = Drive: (drive) => p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false),
    FILTER_MIX = Mix: (mix) => p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    FILTER_PAN = Pan: (pan) => p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    FILTER_KEY = Key: (key_track) => p("Key track", 0.0, 1.0, 0.0, Unit::Percent, false),
    FILTER_VAR = Var: (var) => p("Var", 0.0, 1.0, 0.5, Unit::Percent, false),
    FILTER_LEVEL = Level: (level) => p("Level", -24.0, 24.0, 0.0, Unit::Db, false),
    FILTER_BUS1 = Bus1: (bus[0]) => p("Bus 1", 0.0, 1.0, 0.0, Unit::Percent, false),
    FILTER_BUS2 = Bus2: (bus[1]) => p("Bus 2", 0.0, 1.0, 0.0, Unit::Percent, false),
    FILTER_MUTE = Mute: (switches.mute) => SWITCHES[0],
    FILTER_SOLO = Solo: (switches.solo) => SWITCHES[1],
    FILTER_POLARITY = Polarity: (switches.polarity) => SWITCHES[2],
}}

param_table! { $ MixP, MIX, Effects {
    MIX_BUS1 = Bus1: (bus_levels[0]) => p("Bus 1 level", -48.0, 12.0, 0.0, Unit::Db, false),
    MIX_BUS2 = Bus2: (bus_levels[1]) => p("Bus 2 level", -48.0, 12.0, 0.0, Unit::Db, false),
    MIX_MAIN = Main: (main_level) => p("Main level", -48.0, 12.0, 0.0, Unit::Db, false),
    MIX_DIRECT = Direct: (direct_level) => p("Direct level", -48.0, 12.0, 0.0, Unit::Db, false),
    MIX_PAN = PanB1: (pans[0]) => p("Bus 1 pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    MIX_PAN_B2 = PanB2: (pans[1]) => p("Bus 2 pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    MIX_PAN_MAIN = PanMain: (pans[2]) => p("Main pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    MIX_PAN_DIRECT = PanDirect: (pans[3]) => p("Direct pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    MIX_WIDTH = WidthB1: (widths[0]) => p("Bus 1 width", -1.0, 1.0, 1.0, Unit::Percent, false),
    MIX_WIDTH_B2 = WidthB2: (widths[1]) => p("Bus 2 width", -1.0, 1.0, 1.0, Unit::Percent, false),
    MIX_WIDTH_MAIN = WidthMain: (widths[2]) => p("Main width", -1.0, 1.0, 1.0, Unit::Percent, false),
    MIX_WIDTH_DIRECT = WidthDirect: (widths[3]) => p("Direct width", -1.0, 1.0, 1.0, Unit::Percent, false),
    MIX_MUTE = MuteB1: (switches[0].mute) => Param { name: "Bus 1 mute", ..SWITCHES[0] },
    MIX_MUTE_B2 = MuteB2: (switches[1].mute) => Param { name: "Bus 2 mute", ..SWITCHES[0] },
    MIX_MUTE_MAIN = MuteMain: (switches[2].mute) => Param { name: "Main mute", ..SWITCHES[0] },
    MIX_MUTE_DIRECT = MuteDirect: (switches[3].mute) => Param { name: "Direct mute", ..SWITCHES[0] },
    MIX_SOLO = SoloB1: (switches[0].solo) => Param { name: "Bus 1 solo", ..SWITCHES[1] },
    MIX_SOLO_B2 = SoloB2: (switches[1].solo) => Param { name: "Bus 2 solo", ..SWITCHES[1] },
    MIX_SOLO_MAIN = SoloMain: (switches[2].solo) => Param { name: "Main solo", ..SWITCHES[1] },
    MIX_SOLO_DIRECT = SoloDirect: (switches[3].solo) => Param { name: "Direct solo", ..SWITCHES[1] },
    MIX_POLARITY = PolarityB1: (switches[0].polarity) => Param { name: "Bus 1 polarity", ..SWITCHES[2] },
    MIX_POLARITY_B2 = PolarityB2: (switches[1].polarity) => Param { name: "Bus 2 polarity", ..SWITCHES[2] },
    MIX_POLARITY_MAIN = PolarityMain: (switches[2].polarity) => Param { name: "Main polarity", ..SWITCHES[2] },
    MIX_POLARITY_DIRECT = PolarityDirect: (switches[3].polarity) => Param { name: "Direct polarity", ..SWITCHES[2] },
}}

const SWITCHES: [Param; 3] = [p("Mute", 0.0, 1.0, 0.0, Unit::Switch, false), p("Solo", 0.0, 1.0, 0.0, Unit::Switch, false), p("Polarity", 0.0, 1.0, 0.0, Unit::Switch, false)];

const ENV: [Param; 5] = [
    p("Attack", 0.0, 10.0, 0.005, Unit::Secs, false),
    p("Hold", 0.0, 10.0, 0.0, Unit::Secs, false),
    p("Decay", 0.001, 20.0, 1.0, Unit::Secs, true),
    p("Sustain", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Release", 0.001, 20.0, 0.2, Unit::Secs, true),
];
const LFO: [Param; 4] = [p("Rate", 0.01, 1000.0, 1.0, Unit::Hz, true), p("Rise", 0.0, 10.0, 0.0, Unit::Secs, false), p("Delay", 0.0, 10.0, 0.0, Unit::Secs, false), p("Smooth", 0.0, 1.0, 0.0, Unit::Percent, false)];

pub const OSC_START: usize = 0;
pub const SUB_START: usize = OSC_START + OSCS * OSC.len();
pub const NOISE_START: usize = SUB_START + SUB.len();
pub const FILTER_START: usize = NOISE_START + NOISE.len();
pub const MIX_START: usize = FILTER_START + FILTERS * FILTER.len();
pub const ENV_START: usize = MIX_START + MIX.len();
pub const LFO_START: usize = ENV_START + ENVS * ENV.len();
pub const MACRO_START: usize = LFO_START + LFOS * LFO.len();
pub const GLIDE: usize = MACRO_START + MACROS;
pub const GAIN: usize = GLIDE + 1;
pub const PARAM_COUNT: usize = GAIN + 1;
pub const OSC_PARAMS: usize = OSC.len();
pub const SUB_PARAMS: usize = SUB.len();
pub const NOISE_PARAMS: usize = NOISE.len();
pub const FILTER_PARAMS: usize = FILTER.len();
pub const ENV_PARAMS: usize = ENV.len();
pub const LFO_PARAMS: usize = LFO.len();

const fn p(name: &'static str, min: f32, max: f32, default: f32, unit: Unit, log: bool) -> Param {
    Param { name, min, max, default, unit, log }
}

/// The oscillator slot parameter `i` belongs to, if it's an oscillator's.
pub fn osc_of(i: usize) -> Option<usize> {
    (OSC_START..SUB_START).contains(&i).then(|| (i - OSC_START) / OSC_PARAMS)
}

/// Parameter `p` of oscillator slot `o`.
pub const fn osc_param(o: usize, p: usize) -> usize {
    OSC_START + o * OSC_PARAMS + p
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
    v.extend(MIX.iter().copied());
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

impl Synthesiser {
    pub fn params() -> &'static [Param] {
        &PARAMS
    }

    fields! { $
        fn (this, i) {
            if i < SUB_START {
                sub!(this.oscs.osc[(i / OSC_PARAMS).min(OSCS - 1)], i % OSC_PARAMS)
            } else if i < NOISE_START {
                sub!(this.sub, i - SUB_START)
            } else if i < FILTER_START {
                sub!(this.noise, i - NOISE_START)
            } else if i < MIX_START {
                let j = i - FILTER_START;
                sub!(this.filters[(j / FILTER_PARAMS).min(FILTERS - 1)], j % FILTER_PARAMS)
            } else if i < ENV_START {
                sub!(this.effects, i - MIX_START)
            } else if i < LFO_START {
                let j = i - ENV_START;
                let e = r!(this.envs[(j / ENV.len()).min(ENVS - 1)]);
                [r!(e.attack), r!(e.hold), r!(e.decay), r!(e.sustain), r!(e.release)].into_iter().nth(j % ENV.len())
            } else if i < MACRO_START {
                let j = i - LFO_START;
                let l = at!(this.lfos, j / LFO.len())?;
                [r!(l.lfo.rate_hz), r!(l.rise), r!(l.delay), r!(l.smooth)].into_iter().nth(j % LFO.len())
            } else if i < GLIDE {
                at!(this.macros, i - MACRO_START)
            } else if i == GLIDE {
                Some(r!(this.glide))
            } else if i == GAIN {
                Some(r!(this.gain_db))
            } else {
                None
            }
        }
    }

    pub fn get(&self, i: usize) -> Option<f32> {
        self.field_ref(i).copied()
    }

    /// Set parameter `i`, clamped to its range. An empty oscillator slot's stay as they are.
    pub fn set(&mut self, i: usize, value: f32) {
        let Some(p) = PARAMS.get(i).copied() else { return };
        if osc_of(i).is_some_and(|o| !self.oscs.has(o)) {
            return;
        }
        if let Some(v) = self.field(i) {
            *v = value.clamp(p.min, p.max);
        }
    }

    /// Every parameter's value, by index.
    pub fn values(&self) -> [f32; PARAM_COUNT] {
        std::array::from_fn(|i| self.get(i).unwrap_or(0.0))
    }

    /// Whether `other` differs from it only in parameter values.
    pub fn differs_only_in_values(&self, other: &Synthesiser) -> bool {
        let mut c = other.clone();
        for (i, v) in self.values().into_iter().enumerate() {
            c.set(i, v);
        }
        c == *self
    }

    /// Every audio file it plays.
    pub fn files(&self) -> impl Iterator<Item = &std::path::Path> {
        self.oscs.audio.iter().flatten().chain(&self.noise_audio).chain(self.oscs.regions.iter().flatten().map(|r| &r.path)).map(PathBuf::as_path)
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.oscs.audio.iter_mut().flatten().chain(&mut self.noise_audio).chain(self.oscs.regions.iter_mut().flatten().map(|r| &mut r.path))
    }

    /// Whether `src` is there to modulate with: an oscillator only while its slot holds one.
    pub fn has_source(&self, src: ModSource) -> bool {
        match src {
            ModSource::Osc(o) => self.oscs.has(o as usize),
            _ => true,
        }
    }

    /// Put a new oscillator in the first empty slot, returning the slot.
    pub fn add_osc(&mut self) -> Option<usize> {
        let o = self.oscs.free()?;
        self.oscs.clear(o);
        self.oscs.used[o] = true;
        self.oscs[o].on = true;
        Some(o)
    }

    /// Take out oscillator `o` with the links to and from it; whatever else read it reads
    /// something still there.
    pub fn remove_osc(&mut self, o: usize) -> bool {
        if !self.oscs.has(o) {
            return false;
        }
        self.oscs.clear(o);
        let gone = ModSource::Osc(o as u8);
        self.matrix.retain(|r| r.source != gone && osc_of(r.target as usize) != Some(o));
        for r in &mut self.matrix {
            if r.aux == Some(gone) {
                r.aux = None;
            }
        }
        let used = self.oscs.used;
        for k in (0..OSCS).filter(|&k| used[k]) {
            let fallback = (1..OSCS).map(|d| (k + d) % OSCS).find(|&j| used[j]).map_or(WarpSource::Sub, |j| WarpSource::Osc(j as u8));
            let osc = &mut self.oscs[k];
            if osc.ratio_of == Some(o as u8) {
                osc.ratio_of = None;
            }
            for w in &mut osc.warp_sources {
                if *w == WarpSource::Osc(o as u8) {
                    *w = fallback;
                }
            }
        }
        true
    }

    /// Copy oscillator `o`, with its audio and the links that move it, into the first empty
    /// slot, returning the slot.
    pub fn duplicate_osc(&mut self, o: usize) -> Option<usize> {
        if !self.oscs.has(o) {
            return None;
        }
        let to = self.oscs.free()?;
        let x = &mut self.oscs;
        x.used[to] = true;
        x.osc[to] = x.osc[o];
        x.audio[to] = x.audio[o].clone();
        x.regions[to] = x.regions[o].clone();
        x.remaps[to] = x.remaps[o].clone();
        x.slices[to] = x.slices[o].clone();
        x.masks[to] = x.masks[o].clone();
        let shift = |t: u16| (t as usize - o * OSC_PARAMS + to * OSC_PARAMS) as u16;
        let links: Vec<Route> = self.matrix.iter().filter(|r| osc_of(r.target as usize) == Some(o)).map(|r| Route { target: shift(r.target), ..*r }).collect();
        for r in links {
            if self.matrix.len() >= ROUTES {
                break;
            }
            self.matrix.push(r);
        }
        Some(to)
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
            None => ((t as usize) < PARAMS.len() && osc_of(t as usize).is_none_or(|o| self.oscs.has(o))).then_some(Target::Param(t as usize)),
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
        let k = Keyboard { transpose: 0, root: 0, scale: Scale::Major, ..Keyboard::default() };
        assert_eq!([60, 61, 63, 66, 71].map(|p| k.map(p)), [60, 60, 62, 65, 71]);
        let k = Keyboard { transpose: 2, root: 9, scale: Scale::MinorPentatonic, ..Keyboard::default() };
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
    fn each_mixer_channel_has_its_switches_as_parameters_on_the_value_path() {
        let mut s = Synthesiser::default();
        while s.add_osc().is_some() {}
        for (k, name) in STRIP_NAMES.iter().enumerate() {
            for (w, what) in ["mute", "solo", "polarity"].into_iter().enumerate() {
                let p = PARAMS[strip_switch(k, w)];
                assert!(matches!(p.unit, Unit::Switch) && p.name.starts_with(name) && p.name.to_lowercase().ends_with(what), "{k} {w}: {}", p.name);
                let mut flipped = s.clone();
                flipped.set(strip_switch(k, w), 1.0);
                assert!(s.differs_only_in_values(&flipped) && flipped != s);
            }
        }
        assert_eq!(PARAMS[MIX_START + MIX_WIDTH + 2].name, "Main width");
    }

    #[test]
    fn the_matrix_links_once_and_holds_at_most_its_slots() {
        let mut s = Synthesiser { matrix: Vec::new(), ..Synthesiser::default() };
        assert_eq!(s.connect(ModSource::Lfo(0), 0, 0.5), Some(0));
        assert_eq!(s.connect(ModSource::Lfo(0), 0, 0.2), Some(0));
        for t in 1..ROUTES {
            s.connect(ModSource::Macro(0), (SUB_START + t) as u16, 0.1);
        }
        assert_eq!(s.connect(ModSource::Macro(1), 0, 0.1), None);
    }

    #[test]
    fn a_new_synthesiser_has_one_oscillator_and_takes_up_to_eight() {
        let mut s = Synthesiser::default();
        assert_eq!(s.oscs.slots().collect::<Vec<_>>(), [0]);
        assert!(s.oscs[0].on);
        for o in 1..OSCS {
            assert_eq!(s.add_osc(), Some(o));
            assert!(s.oscs[o].on);
        }
        assert_eq!(s.add_osc(), None, "eight at most");
        assert_eq!(s.oscs.count(), OSCS);
        assert_eq!(PARAMS[osc_param(7, OSC_LEVEL)].name, "Osc H Level");
        assert_eq!(STRIP_NAMES[SUB_STRIP], "Sub");
    }

    #[test]
    fn removing_an_oscillator_drops_what_pointed_at_it_and_keeps_the_rest_in_their_slots() {
        let mut s = Synthesiser { matrix: Vec::new(), ..Synthesiser::default() };
        s.add_osc();
        s.add_osc();
        assert!(s.connect(ModSource::Lfo(0), osc_param(1, OSC_POSITION) as u16, 0.5).is_some());
        assert!(s.connect(ModSource::Lfo(1), osc_param(2, OSC_LEVEL) as u16, 0.5).is_some());
        assert!(s.connect(ModSource::Osc(1), osc_param(0, OSC_SEMITONES) as u16, 0.5).is_some());
        let mut aux = Route::new(ModSource::Macro(0), (FILTER_START + FILTER_CUTOFF) as u16, 0.2);
        aux.aux = Some(ModSource::Osc(1));
        s.matrix.push(aux);
        s.oscs[2].pitch_mode = PitchMode::Ratio;
        s.oscs[2].ratio_of = Some(1);
        s.oscs[0].warp_sources = [WarpSource::Osc(1), WarpSource::Noise];
        s.oscs.audio[1] = Some("b.wav".into());
        s.set(osc_param(2, OSC_LEVEL), 0.3);
        assert!(s.remove_osc(1));
        assert!(!s.remove_osc(1), "already gone");
        assert_eq!(s.oscs.slots().collect::<Vec<_>>(), [0, 2]);
        assert_eq!(s.matrix.len(), 2, "links to and from it went: {:?}", s.matrix);
        assert_eq!(s.matrix[0].target as usize, osc_param(2, OSC_LEVEL), "Osc C's link still points at Osc C");
        assert_eq!(s.matrix[1].aux, None);
        assert_eq!((s.oscs[2].ratio_of, s.oscs[2].level), (None, 0.3));
        assert_eq!(s.oscs[0].warp_sources, [WarpSource::Osc(2), WarpSource::Noise]);
        assert_eq!(s.files().count(), 0);
        assert!(s.target(osc_param(1, OSC_LEVEL) as u16).is_none(), "nothing to link to there");
        s.set(osc_param(1, OSC_LEVEL), 0.1);
        assert_eq!(s.oscs[1], Oscs::blank(1), "an empty slot stays blank");
        assert_eq!(s.add_osc(), Some(1), "the gap fills first");
        assert_eq!(s.oscs[1].level, Osc::default().level);
    }

    #[test]
    fn duplicating_an_oscillator_copies_it_with_its_links_into_the_first_empty_slot() {
        let mut s = Synthesiser { matrix: Vec::new(), ..Synthesiser::default() };
        s.oscs[0].table = Table::Formant;
        s.oscs.audio[0] = Some("a.wav".into());
        s.connect(ModSource::Lfo(0), osc_param(0, OSC_POSITION) as u16, 0.4);
        s.connect(ModSource::Osc(0), (FILTER_START + FILTER_CUTOFF) as u16, 0.1);
        assert_eq!(s.duplicate_osc(0), Some(1));
        assert_eq!(s.duplicate_osc(5), None, "nothing in that slot");
        assert_eq!((s.oscs[1].table, s.oscs.audio[1].clone()), (Table::Formant, Some("a.wav".into())));
        assert_eq!(s.matrix.len(), 3);
        assert_eq!((s.matrix[2].source, s.matrix[2].target as usize, s.matrix[2].amount), (ModSource::Lfo(0), osc_param(1, OSC_POSITION), 0.4));
        while s.add_osc().is_some() {}
        assert_eq!(s.duplicate_osc(0), None, "no room");
    }

    #[test]
    fn only_the_oscillators_there_are_are_saved_and_load_back_in_their_slots() {
        let mut s = Synthesiser::default();
        s.add_osc();
        s.add_osc();
        s.remove_osc(1);
        s.oscs[2].table = Table::Organ;
        s.oscs.regions[2].push(Region { path: "r.wav".into(), root: 60, keys: [0, 127], velocities: [1, 127], tune: 0.0, gain_db: 0.0, looped: false, loop_frames: None });
        let json = serde_json::to_value(&s).unwrap();
        let saved = json["oscs"].as_array().unwrap();
        assert_eq!(saved.iter().map(|o| o["slot"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 2]);
        assert!(saved[0].get("audio").is_none() && saved[0]["osc"]["table"] == "Basic", "{}", saved[0]);
        let back: Synthesiser = serde_json::from_value(json).unwrap();
        assert_eq!(back, s);
        let yaml = serde_yaml_ng::to_string(&s).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<Synthesiser>(&yaml).unwrap(), s);
        assert!(serde_json::from_str::<Oscs>(r#"[{"slot": 9}]"#).is_err());
    }

    #[test]
    fn clips_toggle_notes_and_trigger_from_their_octave() {
        let mut c = Clip::default();
        c.toggle(30, 5, 90);
        assert_eq!((c.notes[0].at, c.notes[0].length), (24, 24), "snapped to the grid, a step long");
        c.notes[0].length = 96;
        c.toggle(100, 5, 90);
        assert!(c.notes.is_empty(), "a press anywhere on a note takes it away");
        c.toggle(5 * TICKS, 0, 90);
        assert!(c.notes.is_empty(), "past the clip's end does nothing");
        let q = Sequencer::default();
        assert_eq!([q.clip_for(24), q.clip_for(35), q.clip_for(36), q.clip_for(23)], [Some(0), Some(11), None, None]);
    }
}
