//! Effects that move or place the sound: chorus, flanger, phaser, frequency shifter and
//! dimension, with a utility.

use super::{Param, Unit, p};
use serde::{Deserialize, Serialize};

/// An LFO's speed in Hz: free, or one cycle every `beats` at `bpm`.
pub fn lfo_hz(sync: bool, hz: f32, beats: f32, bpm: f32) -> f32 {
    if sync { bpm.max(1.0) / 60.0 / beats.max(1e-3) } else { hz }
}

/// The wave a chorus, flanger or phaser sweeps with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LfoShape {
    #[default]
    Sine,
    Triangle,
}

impl LfoShape {
    pub const ALL: [LfoShape; 2] = [LfoShape::Sine, LfoShape::Triangle];

    pub const fn name(self) -> &'static str {
        match self {
            LfoShape::Sine => "Sine",
            LfoShape::Triangle => "Triangle",
        }
    }

    /// The wave at `phase` turns, from −1 to 1, rising through 0 at the start of each turn.
    #[inline]
    pub fn at(self, phase: f32) -> f32 {
        match self {
            LfoShape::Sine => (phase * std::f32::consts::TAU).sin(),
            LfoShape::Triangle => 4.0 * ((phase + 0.75).rem_euclid(1.0) - 0.5).abs() - 1.0,
        }
    }
}

/// How the chorus lays out its voices, after the classic units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChorusMode {
    /// Up to eight voices spread between the two delays, across the stereo field and in time.
    #[default]
    Voices,
    /// Two voices swept by one LFO in opposite directions, one each side, as in a string
    /// ensemble or a Juno.
    Ensemble,
    /// Three voices a third of a turn apart, each with a fast shimmer on its slow sweep.
    Tri,
    /// Two short voices swept against each other, each side hearing its own and the other's
    /// turned over, for width that folds back to mono cleanly.
    Dimension,
}

impl ChorusMode {
    pub const ALL: [ChorusMode; 4] = [ChorusMode::Voices, ChorusMode::Ensemble, ChorusMode::Tri, ChorusMode::Dimension];

    pub const fn name(self) -> &'static str {
        match self {
            ChorusMode::Voices => "Voices",
            ChorusMode::Ensemble => "Ensemble",
            ChorusMode::Tri => "Tri-chorus",
            ChorusMode::Dimension => "Dimension",
        }
    }
}

/// The most voices a chorus runs.
pub const CHORUS_VOICES: usize = 8;
/// How fast the tri-chorus's shimmer runs against its sweep.
pub const CHORUS_FAST: f32 = 6.3;
/// How far the detune pulls the voices' rates apart, each way.
const DETUNE: f32 = 0.3;

/// One chorus voice: where it sits and how it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChorusVoice {
    /// The delay at the bottom of its sweep.
    pub delay_ms: f32,
    /// Where its LFO starts, in turns.
    pub phase: f32,
    /// Its LFO's rate against the chorus's.
    pub rate: f32,
    /// −1 left to 1 right.
    pub pan: f32,
    /// How much of its sweep is the fast shimmer.
    pub fast: f32,
}

/// The delay a flanger's dry sound waits while it flanges through zero, so the wet can run
/// ahead of it: the longest delay it sweeps.
pub const FLANGER_TZ_MS: f32 = 10.0;
/// The shortest delay of a flanger's sweep against its longest.
const FLANGE_LOW: f32 = 1.0 / 20.0;
/// How far a phaser's envelope follower moves its notches at full amount, in octaves.
pub const PHASER_ENV_OCTAVES: f32 = 4.0;
/// The most stages a phaser runs.
pub const PHASER_STAGES: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Chorus {
    pub rate_hz: f32,
    /// How far the delay swings, in ms.
    pub depth_ms: f32,
    /// The first pair of voices' delay.
    pub delay_ms: f32,
    pub voices: f32,
    /// How far the right side's swing runs from the left's, 0 to 1.
    pub spread: f32,
    pub feedback: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    pub mix: f32,
    /// The second pair of voices' delay.
    pub delay2_ms: f32,
    /// The rate follows the tempo, one cycle every `rate_beats`.
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
    pub mode: ChorusMode,
    /// How far the voices' rates drift apart, 0 to 1.
    pub detune: f32,
    /// How far the voices spread across the stereo field, 0 to 1.
    pub width: f32,
    pub shape: LfoShape,
}

impl Default for Chorus {
    fn default() -> Self {
        Chorus {
            rate_hz: 0.6,
            depth_ms: 3.0,
            delay_ms: 12.0,
            voices: 4.0,
            spread: 0.5,
            feedback: 0.0,
            low_cut: 80.0,
            high_cut: 16_000.0,
            mix: 0.5,
            delay2_ms: 17.0,
            sync: false,
            rate_beats: 4.0,
            level_db: 0.0,
            mode: ChorusMode::Voices,
            detune: 0.2,
            width: 1.0,
            shape: LfoShape::Sine,
        }
    }
}

impl Chorus {
    pub fn voice_count(&self) -> usize {
        match self.mode {
            ChorusMode::Voices => (self.voices.round() as usize).clamp(1, CHORUS_VOICES),
            ChorusMode::Ensemble | ChorusMode::Dimension => 2,
            ChorusMode::Tri => 3,
        }
    }

    /// Each voice, the first [`Chorus::voice_count`] of them in use.
    pub fn voices(&self) -> [ChorusVoice; CHORUS_VOICES] {
        let n = self.voice_count();
        let w = self.width.clamp(0.0, 1.0);
        let mut out = [ChorusVoice::default(); CHORUS_VOICES];
        for (v, voice) in out.iter_mut().take(n).enumerate() {
            let t = if n > 1 { v as f32 / (n - 1) as f32 } else { 0.5 };
            let c = 2.0 * t - 1.0;
            let rate = 1.0 + self.detune.clamp(0.0, 1.0) * DETUNE * c;
            *voice = match self.mode {
                ChorusMode::Voices => ChorusVoice {
                    delay_ms: if n > 1 { self.delay_ms + (self.delay2_ms - self.delay_ms) * t } else { self.delay_ms },
                    phase: self.spread.clamp(0.0, 1.0) * v as f32 / n as f32,
                    rate,
                    pan: w * c,
                    fast: 0.0,
                },
                ChorusMode::Ensemble | ChorusMode::Dimension => ChorusVoice { delay_ms: self.delay_ms, phase: 0.5 * v as f32, rate, pan: w * c, fast: 0.0 },
                ChorusMode::Tri => ChorusVoice { delay_ms: self.delay_ms, phase: v as f32 / 3.0, rate, pan: w * c, fast: 0.25 },
            };
        }
        out
    }

    /// A voice's delay in ms with its sweep at `slow` and its shimmer at `fast`, each −1 to 1.
    #[inline]
    pub fn voice_delay(&self, voice: &ChorusVoice, slow: f32, fast: f32) -> f32 {
        let m = slow * (1.0 - voice.fast) + fast * voice.fast;
        (voice.delay_ms + self.depth_ms * 0.5 * (1.0 + m)).max(0.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Flanger {
    pub rate_hz: f32,
    pub depth: f32,
    pub delay_ms: f32,
    pub feedback: f32,
    pub spread: f32,
    pub mix: f32,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
    /// Where the sweep sits with no LFO or envelope moving it, 0 to 1.
    pub manual: f32,
    /// How far the envelope follower moves the sweep, −1 to 1.
    pub env_amount: f32,
    pub env_attack_ms: f32,
    pub env_release_ms: f32,
    /// Delay the dry sound too, so the wet sweeps past it and the notches pass through zero.
    pub through_zero: bool,
    /// Turn the wet over, so the notches fall where the peaks were and cancel at zero.
    pub invert: bool,
    pub shape: LfoShape,
}

impl Default for Flanger {
    fn default() -> Self {
        Flanger {
            rate_hz: 0.25,
            depth: 0.7,
            delay_ms: 4.0,
            feedback: 0.5,
            spread: 0.25,
            mix: 0.5,
            sync: false,
            rate_beats: 8.0,
            level_db: 0.0,
            manual: 0.5,
            env_amount: 0.0,
            env_attack_ms: 10.0,
            env_release_ms: 150.0,
            through_zero: false,
            invert: false,
            shape: LfoShape::Triangle,
        }
    }
}

impl Flanger {
    /// Where the sweep is, 0 to 1, with the LFO at `lfo` (−1 to 1) and the envelope at `env`.
    #[inline]
    pub fn sweep(&self, lfo: f32, env: f32) -> f32 {
        (self.manual + 0.5 * self.depth * lfo + self.env_amount * env).clamp(0.0, 1.0)
    }

    /// The wet's delay behind the dry at sweep position `pos`, in ms: from a twentieth of the
    /// delay to all of it, or through zero from the delay ahead to the delay behind.
    #[inline]
    pub fn offset_ms(&self, pos: f32) -> f32 {
        let pos = pos.clamp(0.0, 1.0);
        if self.through_zero { self.delay_ms * (2.0 * pos - 1.0) } else { self.delay_ms * FLANGE_LOW.powf(1.0 - pos) }
    }

    /// The sweep position whose delay is `ms`, through zero on the side ahead of the dry when
    /// `ahead`: the inverse of [`Flanger::offset_ms`].
    pub fn pos_at(&self, ms: f32, ahead: bool) -> f32 {
        let d = self.delay_ms.max(1e-3);
        let pos = if self.through_zero {
            let t = (ms.abs() / d).min(1.0) * 0.5;
            if ahead { 0.5 - t } else { 0.5 + t }
        } else {
            1.0 - (ms.max(1e-4) / d).ln() / FLANGE_LOW.ln()
        };
        pos.clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Phaser {
    pub rate_hz: f32,
    /// How far the notches sweep, in octaves each way.
    pub depth: f32,
    pub freq: f32,
    pub feedback: f32,
    pub stages: f32,
    /// How far the right side's sweep runs ahead of the left's, as a part of a turn.
    pub stereo: f32,
    pub mix: f32,
    /// How far apart the stages sit, in octaves from the lowest to the highest.
    pub depth2: f32,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
    /// How far the envelope follower moves the notches, −1 to 1 of four octaves.
    pub env_amount: f32,
    pub env_attack_ms: f32,
    pub env_release_ms: f32,
    pub shape: LfoShape,
}

impl Default for Phaser {
    fn default() -> Self {
        Phaser {
            rate_hz: 0.4,
            depth: 1.5,
            freq: 800.0,
            feedback: 0.4,
            stages: 6.0,
            stereo: 0.25,
            mix: 0.5,
            depth2: 0.0,
            sync: false,
            rate_beats: 4.0,
            level_db: 0.0,
            env_amount: 0.0,
            env_attack_ms: 10.0,
            env_release_ms: 150.0,
            shape: LfoShape::Sine,
        }
    }
}

impl Phaser {
    /// How many stages run: an even number, so each pair makes a notch.
    pub fn stage_count(&self) -> usize {
        ((self.stages * 0.5).round() as usize * 2).clamp(2, PHASER_STAGES)
    }

    /// How far the notches have moved from the center, in octaves, with the LFO at `lfo` and
    /// the envelope at `env`.
    #[inline]
    pub fn sweep_octaves(&self, lfo: f32, env: f32) -> f32 {
        self.depth * lfo + self.env_amount * PHASER_ENV_OCTAVES * env
    }

    /// Stage `k` of `n`'s frequency with the notches moved `octaves` from the center.
    #[inline]
    pub fn stage_hz(&self, octaves: f32, k: usize, n: usize) -> f32 {
        let spacing = if n > 1 { self.depth2 / (n - 1) as f32 } else { 0.0 };
        self.freq * (octaves + spacing * (k as f32 - 0.5 * (n - 1) as f32)).exp2()
    }
}

/// A Bode style frequency shifter with a delay in its loop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Shifter {
    /// How much of the range it shifts, −1 to 1.
    pub shift: f32,
    /// The most it shifts, in Hz.
    pub range_hz: f32,
    /// −1 both sides down, 1 both up, and at the center the left goes up and the right down.
    pub direction: f32,
    /// 0 plays the up and down shifts on both sides alike, 1 keeps them apart.
    pub width: f32,
    /// How much of the delayed sound goes back into the shifter, for echoes that climb or fall.
    pub feedback: f32,
    /// What the delay hears: −1 the down shift, 1 the up shift.
    pub balance: f32,
    /// Chorus and wow and flutter on the delay.
    pub blur: f32,
    /// The delay time follows the tempo, in beats, rather than a frequency in Hz.
    pub sync: bool,
    pub delay_hz: f32,
    pub delay_beats: f32,
    /// Shift both sides' sum.
    pub mono: bool,
    /// Start the shift's turn again on each note.
    pub retrig: bool,
    pub mix: f32,
    pub level_db: f32,
}

impl Default for Shifter {
    fn default() -> Self {
        Shifter { shift: 0.1, range_hz: 200.0, direction: 1.0, width: 1.0, feedback: 0.0, balance: 0.0, blur: 0.0, sync: false, delay_hz: 4.0, delay_beats: 0.5, mono: false, retrig: false, mix: 1.0, level_db: 0.0 }
    }
}

impl Shifter {
    pub fn shift_hz(&self) -> f32 {
        self.shift * self.range_hz
    }

    /// How much of each side is the up shift, the rest being the down shift.
    pub fn ups(&self) -> [f32; 2] {
        let d = self.direction.clamp(-1.0, 1.0);
        let ups = [(1.0 + d).min(1.0), d.max(0.0)];
        let mid = 0.5 * (ups[0] + ups[1]);
        ups.map(|u| mid + (u - mid) * self.width.clamp(0.0, 1.0))
    }

    /// The delay's time in seconds at `bpm`.
    pub fn delay_secs(&self, bpm: f32) -> f32 {
        if self.sync { self.delay_beats * 60.0 / bpm.max(1.0) } else { 1.0 / self.delay_hz.max(0.5) }
    }
}

/// Unison voices that drift sharp and flat, then a pseudo stereo dimension.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Dimension {
    /// How big the dimension's space between the copies is.
    pub size: f32,
    /// How fast the unison voices drift.
    pub rate_hz: f32,
    /// How far the unison voices drift in pitch.
    pub detune: f32,
    pub width: f32,
    /// The dimension's wet and dry.
    pub mix: f32,
    /// How many unison voices: 0 for the dimension alone.
    pub unison: f32,
    /// The unison voices' wet and dry.
    pub hyper_mix: f32,
    /// Start the voices again from no drift on each note.
    pub retrig: bool,
    pub sync: bool,
    pub rate_beats: f32,
    pub level_db: f32,
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension { size: 0.5, rate_hz: 0.3, detune: 0.3, width: 1.0, mix: 0.4, unison: 0.0, hyper_mix: 0.5, retrig: false, sync: false, rate_beats: 4.0, level_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Utility {
    pub gain_db: f32,
    pub pan: f32,
    pub width: f32,
    /// Below this the sides are taken out, so the lows sit in the middle. 10 Hz is off.
    pub mono_below: f32,
    /// Relative side gain below 120 Hz, 120–800 Hz, 800 Hz–5 kHz and above.
    pub band_width: [f32; 4],
    pub invert_left: bool,
    pub invert_right: bool,
    pub swap: bool,
    pub mono: bool,
    /// A low pass, off at the top of its range.
    pub low_pass: f32,
    /// A high pass, off at the bottom of its range.
    pub high_pass: f32,
    pub mix: f32,
}

impl Default for Utility {
    fn default() -> Self {
        Utility { gain_db: 0.0, pan: 0.0, width: 1.0, mono_below: 10.0, band_width: [1.0; 4], invert_left: false, invert_right: false, swap: false, mono: false, low_pass: 20_000.0, high_pass: 10.0, mix: 1.0 }
    }
}

/// What a tone generator plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToneWave {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
    WhiteNoise,
    PinkNoise,
}

impl ToneWave {
    pub const ALL: [ToneWave; 6] = [ToneWave::Sine, ToneWave::Triangle, ToneWave::Saw, ToneWave::Square, ToneWave::WhiteNoise, ToneWave::PinkNoise];

    pub const fn name(self) -> &'static str {
        match self {
            ToneWave::Sine => "Sine",
            ToneWave::Triangle => "Triangle",
            ToneWave::Saw => "Saw",
            ToneWave::Square => "Square",
            ToneWave::WhiteNoise => "White noise",
            ToneWave::PinkNoise => "Pink noise",
        }
    }

    pub fn is_noise(self) -> bool {
        matches!(self, ToneWave::WhiteNoise | ToneWave::PinkNoise)
    }
}

/// A test signal: a wave at a frequency, or noise, at a level, added to what comes in or in
/// its place. Sweeping glides the frequency up to another over a time, round and round.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Tone {
    pub wave: ToneWave,
    pub freq: f32,
    pub level_db: f32,
    pub sweep: bool,
    pub sweep_to: f32,
    pub sweep_secs: f32,
    /// Play in place of what comes in rather than adding to it.
    pub replace: bool,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { wave: ToneWave::Sine, freq: 1000.0, level_db: -18.0, sweep: false, sweep_to: 20_000.0, sweep_secs: 10.0, replace: false }
    }
}

pub const TONE: [Param; 4] = [
    p("Freq", 1.0, 20_000.0, 1000.0, Unit::Hz, true),
    p("Level", -60.0, 0.0, -18.0, Unit::Db, false),
    p("Sweep to", 1.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("Sweep time", 0.1, 60.0, 10.0, Unit::Secs, true),
];

impl Tone {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.freq), r!(this.level_db), r!(this.sweep_to), r!(this.sweep_secs)].into_iter().nth(i)
        }
    }
}

/// An LFO's free rate, up to 20 Hz.
const fn rate(default: f32) -> Param {
    p("Rate", 0.01, 20.0, default, Unit::Hz, true)
}

/// An LFO's synced rate, from eight bars down to a 32nd.
const fn rate_beats(default: f32) -> Param {
    p("Rate beats", 0.125, 32.0, default, Unit::Beats, true)
}

const LEVEL: Param = p("Level", -24.0, 12.0, 0.0, Unit::Db, false);

const ENV: [Param; 3] = [p("Env amount", -1.0, 1.0, 0.0, Unit::Percent, false), p("Env attack", 0.1, 500.0, 10.0, Unit::Ms, true), p("Env release", 5.0, 2000.0, 150.0, Unit::Ms, true)];

pub const CHORUS: [Param; 14] = [
    rate(0.6),
    p("Depth", 0.0, 20.0, 3.0, Unit::Ms, false),
    p("Delay", 1.0, 40.0, 12.0, Unit::Ms, false),
    p("Voices", 1.0, CHORUS_VOICES as f32, 4.0, Unit::Count, false),
    p("Spread", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Feedback", -0.9, 0.9, 0.0, Unit::Percent, false),
    p("Low cut", 10.0, 2000.0, 80.0, Unit::Hz, true),
    p("High cut", 1000.0, 20_000.0, 16_000.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Delay 2", 1.0, 40.0, 17.0, Unit::Ms, false),
    rate_beats(4.0),
    LEVEL,
    p("Detune", 0.0, 1.0, 0.2, Unit::Percent, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
];
pub const FLANGER: [Param; 12] = [
    rate(0.25),
    p("Depth", 0.0, 1.0, 0.7, Unit::Percent, false),
    p("Delay", 0.1, FLANGER_TZ_MS, 4.0, Unit::Ms, true),
    p("Feedback", -0.95, 0.95, 0.5, Unit::Percent, false),
    p("Spread", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate_beats(8.0),
    LEVEL,
    p("Manual", 0.0, 1.0, 0.5, Unit::Percent, false),
    ENV[0],
    ENV[1],
    ENV[2],
];
pub const PHASER: [Param; 13] = [
    rate(0.4),
    p("Depth", 0.0, 4.0, 1.5, Unit::Plain, false),
    p("Freq", 40.0, 10_000.0, 800.0, Unit::Hz, true),
    p("Feedback", -0.95, 0.95, 0.4, Unit::Percent, false),
    p("Stages", 2.0, PHASER_STAGES as f32, 6.0, Unit::Count, false),
    p("Stereo", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Depth 2", 0.0, 4.0, 0.0, Unit::Plain, false),
    rate_beats(4.0),
    LEVEL,
    ENV[0],
    ENV[1],
    ENV[2],
];
pub const SHIFTER: [Param; 11] = [
    p("Shift", -1.0, 1.0, 0.1, Unit::Percent, false),
    p("Range", 1.0, 5000.0, 200.0, Unit::Hz, true),
    p("Direction", -1.0, 1.0, 1.0, Unit::Plain, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Feedback", 0.0, 0.95, 0.0, Unit::Percent, false),
    p("Balance", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Blur", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Delay", 0.5, 1000.0, 4.0, Unit::Hz, true),
    p("Delay beats", 0.0625, 4.0, 0.5, Unit::Beats, true),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    LEVEL,
];
pub const DIMENSION: [Param; 9] = [
    p("Size", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate(0.3),
    p("Detune", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.4, Unit::Percent, false),
    p("Unison", 0.0, 7.0, 0.0, Unit::Count, false),
    p("Unison mix", 0.0, 1.0, 0.5, Unit::Percent, false),
    rate_beats(4.0),
    LEVEL,
];
pub const UTILITY: [Param; 11] = [
    p("Gain", -48.0, 24.0, 0.0, Unit::Db, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Mono below", 10.0, 500.0, 10.0, Unit::Hz, true),
    p("Low pass", 200.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("High pass", 10.0, 2000.0, 10.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Bass width", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Low mids", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("High mids", 0.0, 2.0, 1.0, Unit::Percent, false),
    p("Air width", 0.0, 2.0, 1.0, Unit::Percent, false),
];

impl Chorus {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth_ms), r!(this.delay_ms), r!(this.voices), r!(this.spread), r!(this.feedback), r!(this.low_cut), r!(this.high_cut), r!(this.mix), r!(this.delay2_ms), r!(this.rate_beats), r!(this.level_db), r!(this.detune), r!(this.width)].into_iter().nth(i)
        }
    }
}

impl Flanger {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth), r!(this.delay_ms), r!(this.feedback), r!(this.spread), r!(this.mix), r!(this.rate_beats), r!(this.level_db), r!(this.manual), r!(this.env_amount), r!(this.env_attack_ms), r!(this.env_release_ms)].into_iter().nth(i)
        }
    }
}

impl Phaser {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.rate_hz), r!(this.depth), r!(this.freq), r!(this.feedback), r!(this.stages), r!(this.stereo), r!(this.mix), r!(this.depth2), r!(this.rate_beats), r!(this.level_db), r!(this.env_amount), r!(this.env_attack_ms), r!(this.env_release_ms)].into_iter().nth(i)
        }
    }
}

impl Shifter {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.shift), r!(this.range_hz), r!(this.direction), r!(this.width), r!(this.feedback), r!(this.balance), r!(this.blur), r!(this.delay_hz), r!(this.delay_beats), r!(this.mix), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Dimension {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.size), r!(this.rate_hz), r!(this.detune), r!(this.width), r!(this.mix), r!(this.unison), r!(this.hyper_mix), r!(this.rate_beats), r!(this.level_db)].into_iter().nth(i)
        }
    }
}

impl Utility {
    fields! { $
        pub(super) fn (this, i) {
            match i {
                7..=10 => Some(r!(this.band_width[i - 7])),
                _ => [r!(this.gain_db), r!(this.pan), r!(this.width), r!(this.mono_below), r!(this.low_pass), r!(this.high_pass), r!(this.mix)].into_iter().nth(i),
            }
        }
    }
}
