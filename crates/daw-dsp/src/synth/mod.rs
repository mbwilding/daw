//! The Synthesizer's voices. Runs on the audio thread: never allocates once built.

pub mod audio;
pub(crate) mod filter;
pub mod formula;
pub mod mixer;
pub mod sequence;
pub mod tables;
mod warp;
pub mod wavetable_edit;

pub use audio::{SourceAudio, Spectra};
pub use filter::response as filter_response;
pub use tables::{Wavetable, builtin as wavetable};

use crate::modulate::lfo_at;
use daw_core::curve::Curve;
use daw_core::synthesizer::*;
use daw_core::strip::{Gains, PanMode, Stage as StripStage, apply, scaled};
use filter::{Tuned, VoiceFilter, soft};
use mixer::{Gates, OUT};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use sequence::{ArpRun, Ev, SeqRun, Timing};
use std::sync::Arc;

/// The controller that, at 64 and above, has keys play as played past the clips, so a clip can
/// record them; one of the controllers MIDI leaves undefined.
pub const RECORD_THROUGH_CC: u8 = 119;
const GRAINS: usize = 64;
/// A spectral oscillator's cycle length, and how often it's made again.
const SPEC_N: usize = 1024;
const SPEC_HOP: usize = 256;

#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    on: bool,
    pos: f64,
    step: f64,
    age: f32,
    len: f32,
    pan: [f32; 2],
    window: f32,
    skew: f32,
    warps: [f32; 2],
}

/// An oscillator's running state in one voice.
#[derive(Clone)]
struct OscRun {
    begun: bool,
    zone: Option<usize>,
    heads: [f64; UNISON],
    dirs: [f64; UNISON],
    /// Where this note's sample starts and stops, in frames.
    bounds: [f64; 2],
    /// Slices play at their own pitch.
    native: bool,
    grains: [Grain; GRAINS],
    spawns: [f32; UNISON],
    scan: f64,
    frame: f32,
    hop: usize,
    cycles: [Vec<f32>; 2],
    poles: [[[f32; 2]; 2]; UNISON],
    own: [f32; UNISON],
    cuts: [[f32; 8]; 2],
    env: EnvRun,
    delay: f32,
    lift: f32,
}

impl OscRun {
    fn new() -> OscRun {
        OscRun {
            begun: false,
            zone: None,
            heads: [0.0; UNISON],
            dirs: [1.0; UNISON],
            bounds: [0.0; 2],
            native: false,
            grains: [Grain::default(); GRAINS],
            spawns: [0.0; UNISON],
            scan: 0.0,
            frame: 0.0,
            hop: SPEC_HOP,
            cycles: [vec![0.0; SPEC_N], vec![0.0; SPEC_N]],
            poles: [[[0.0; 2]; 2]; UNISON],
            own: [0.0; UNISON],
            cuts: [[0.0; 8]; 2],
            env: EnvRun::default(),
            delay: 0.0,
            lift: 0.0,
        }
    }

    fn restart(&mut self, fresh: bool) {
        self.begun = false;
        self.spawns = [0.0; UNISON];
        self.scan = 0.0;
        self.frame = 0.0;
        self.hop = SPEC_HOP;
        self.delay = 0.0;
        self.lift = 0.0;
        self.env.start();
        if fresh {
            self.grains = [Grain::default(); GRAINS];
            self.cycles.iter_mut().for_each(|c| c.fill(0.0));
            self.poles = [[[0.0; 2]; 2]; UNISON];
            self.own = [0.0; UNISON];
            self.cuts = [[0.0; 8]; 2];
            self.env = EnvRun::default();
            self.env.start();
        }
    }
}

/// What a spectral cycle is made from.
struct Cut {
    frame: f32,
    f0: f32,
    shift: f32,
    lo: f32,
    hi: f32,
    top: f32,
    /// Whether the low and high cuts apply here, before the warps.
    cuts: bool,
    smooth: bool,
    mask_cut: f32,
    mask_mix: f32,
    lock: bool,
}

struct SpecFft {
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl SpecFft {
    fn new() -> SpecFft {
        let fft = FftPlanner::new().plan_fft_inverse(SPEC_N);
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        SpecFft { fft, buf: vec![Complex::new(0.0, 0.0); SPEC_N], scratch }
    }

    /// One cycle at `c.f0` whose harmonics follow the spectrum's envelope at its frame, through
    /// the cuts and the drawn `mask`.
    fn cycle(&mut self, sp: &Spectra, c: &Cut, mask: &Curve, seed: &mut u32, out: &mut [f32]) {
        self.buf.fill(Complex::new(0.0, 0.0));
        let ratio = (c.shift / 12.0).exp2();
        let n = ((c.top / c.f0.max(1.0)) as usize).min(SPEC_N / 2 - 1);
        let span = (c.top / 20.0).log2().max(1.0);
        let mut energy = 0.0;
        for k in 1..=n {
            let hz = k as f32 * c.f0;
            let raw = sp.envelope(c.frame, hz / ratio);
            energy += raw * raw;
            let mut g = 1.0;
            if c.cuts {
                if c.smooth {
                    g = 1.0 / ((1.0 + (c.lo / hz).powi(8)) * (1.0 + (hz / c.hi.max(1.0)).powi(8))).sqrt();
                } else if hz < c.lo || hz > c.hi {
                    continue;
                }
            }
            if c.mask_mix > 0.0 {
                let x = (hz / 20.0).max(1.0).log2() / span + 1.0 - c.mask_cut;
                let m = mask.value_at(x.clamp(0.0, 1.0) as f64).map_or(1.0, |v| v as f32).clamp(0.0, 1.0);
                g *= 1.0 - c.mask_mix + c.mask_mix * m;
            }
            let phi = if c.lock { std::f32::consts::PI * (k * k) as f32 / n.max(1) as f32 } else { random(seed) * std::f32::consts::TAU };
            let z = Complex::from_polar(0.5 * raw * g, phi);
            self.buf[k] = z;
            self.buf[SPEC_N - k] = z.conj();
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let scale = if energy > 1e-12 { sp.level(c.frame) * 0.9 / (energy * 0.5).sqrt() } else { 0.0 };
        for (o, b) in out.iter_mut().zip(&self.buf) {
            *o = b.re * scale;
        }
    }
}

#[inline]
fn read_cycle(c: &[f32], t: f32) -> f32 {
    let x = t * SPEC_N as f32;
    let i = (x as usize) % SPEC_N;
    let f = x - x.floor();
    c[i] + (c[(i + 1) % SPEC_N] - c[i]) * f
}

/// A one-pole step towards `x` by `g`.
#[inline]
fn pole(st: &mut f32, x: f32, g: f32) -> f32 {
    *st += g * (x - *st);
    *st
}

/// How far a one-pole moves each sample to roll off at `fc`.
fn pole_coef(fc: f32, rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * fc.clamp(1.0, rate * 0.49) / rate).exp()
}

/// `x` through `poles` low-pass poles by `hi` then as many high-pass ones by `lo`.
#[inline]
fn band(st: &mut [f32; 8], x: f32, lo: f32, hi: f32, poles: usize) -> f32 {
    let mut y = x;
    for p in st[..poles].iter_mut() {
        y = pole(p, y, hi);
    }
    for p in st[4..4 + poles].iter_mut() {
        y -= pole(p, y, lo);
    }
    y
}

/// Frames between modulation updates.
const CTRL: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
}

/// Progress `t` along a curve from −1 (fast then slow) through 0 (straight) to 1 (slow then fast).
fn curve(t: f32, c: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let k = c * 6.0;
    if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
}

#[derive(Clone, Copy, Debug, Default)]
struct EnvRun {
    stage: Stage,
    p: f32,
    level: f32,
    from: f32,
}

impl EnvRun {
    fn start(&mut self) {
        (self.stage, self.p, self.from) = (Stage::Attack, 0.0, self.level);
    }

    fn release(&mut self) {
        if self.stage != Stage::Idle {
            (self.stage, self.p, self.from) = (Stage::Release, 0.0, self.level);
        }
    }

    /// Step `h` seconds with times `[attack, hold, decay, sustain, release]`.
    fn tick(&mut self, e: &Env, t: &[f32], h: f32) -> f32 {
        let step = |p: &mut f32, secs: f32| {
            *p += if secs <= 1e-4 { 1.0 } else { h / secs };
            *p >= 1.0
        };
        let sustain = t[3].clamp(0.0, 1.0);
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                let done = step(&mut self.p, t[0]);
                self.level = self.from + (1.0 - self.from) * curve(self.p, e.attack_curve);
                if done {
                    (self.stage, self.p, self.level) = (Stage::Hold, 0.0, 1.0);
                }
            }
            Stage::Hold => {
                if step(&mut self.p, t[1]) {
                    (self.stage, self.p) = (Stage::Decay, 0.0);
                }
            }
            Stage::Decay => {
                let done = step(&mut self.p, t[2]);
                self.level = sustain + (1.0 - sustain) * (1.0 - curve(self.p, e.decay_curve));
                if done {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = sustain,
            Stage::Release => {
                let done = step(&mut self.p, t[4]);
                self.level = self.from * (1.0 - curve(self.p, e.release_curve));
                if done || self.level < 1e-5 {
                    (self.stage, self.level) = (Stage::Idle, 0.0);
                }
            }
        }
        self.level
    }
}

#[derive(Clone, Copy, Debug)]
struct LfoRun {
    phase: f32,
    age: f32,
    chaos: [f32; 3],
    value: f32,
    held: f32,
    seed: u32,
    smooth: f32,
}

impl Default for LfoRun {
    fn default() -> Self {
        LfoRun { phase: 0.0, age: 0.0, chaos: [0.1, 0.0, 0.0], value: 0.0, held: 0.0, seed: 0x2545_F491, smooth: 0.0 }
    }
}

/// What an LFO runs by this block.
struct LfoArgs {
    hz: f32,
    rise: f32,
    delay: f32,
    smooth: f32,
    swing: f32,
    /// Where the song puts its cycle, when it follows the song.
    host: Option<f32>,
}

impl LfoRun {
    fn begin(seed: u32, chaos: [f32; 3]) -> LfoRun {
        LfoRun { chaos, held: seed as f32 / u32::MAX as f32 * 2.0 - 1.0, seed, ..LfoRun::default() }
    }

    fn tick(&mut self, l: &SynthLfo, a: &LfoArgs, h: f32, held: bool) -> f32 {
        self.age += h;
        if self.age < a.delay {
            self.value = 0.0;
            return 0.0;
        }
        let before = self.phase;
        match a.host {
            Some(p) => self.phase = p,
            None => self.phase += a.hz * h,
        }
        if l.mode == LfoMode::Envelope {
            if self.phase >= 1.0 {
                self.phase = match l.loopback {
                    Some(back) if held => back.clamp(0.0, 0.999),
                    _ => 0.9999,
                };
            }
        } else {
            self.phase = self.phase.rem_euclid(1.0);
        }
        let wrapped = self.phase < before;
        let mut x = match l.direction {
            LfoDirection::Forward => self.phase,
            LfoDirection::Reverse => 1.0 - self.phase,
            LfoDirection::PingPong => 1.0 - (2.0 * self.phase - 1.0).abs(),
        };
        if l.swing && a.swing > 0.0 {
            let m = 0.5 + a.swing.min(1.0) * 0.25;
            x = if x < m { x / m * 0.5 } else { 0.5 + (x - m) / (1.0 - m) * 0.5 };
        }
        let v = match l.kind {
            LfoKind::Steps => {
                if l.lfo.steps.is_empty() {
                    0.0
                } else {
                    lfo_at(&l.lfo, x + l.lfo.phase, l.lfo.balance, l.lfo.glide, |i| l.lfo.steps[i].value)
                }
            }
            LfoKind::Curve => l.curve.value_at((x + l.lfo.phase).fract() as f64).map_or(0.0, |y| y as f32),
            LfoKind::Random => {
                if wrapped {
                    self.held = random(&mut self.seed) * 2.0 - 1.0;
                }
                self.held
            }
            chaos => {
                let steps = ((a.hz * h * 200.0).ceil() as usize).clamp(1, 64);
                let dt = (a.hz * h * 2.0 / steps as f32).min(0.02);
                let [mut x, mut y, mut z] = self.chaos;
                for _ in 0..steps {
                    let (dx, dy, dz) = match chaos {
                        LfoKind::Lorenz => (10.0 * (y - x), x * (28.0 - z) - y, x * y - 8.0 / 3.0 * z),
                        _ => (-y - z, x + 0.2 * y, 0.2 + z * (x - 5.7)),
                    };
                    (x, y, z) = (x + dx * dt, y + dy * dt, z + dz * dt);
                }
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    (x, y, z) = (0.1, 0.0, 0.0);
                }
                self.chaos = [x, y, z];
                (x / if chaos == LfoKind::Lorenz { 20.0 } else { 10.0 }).clamp(-1.0, 1.0)
            }
        };
        let v = if a.smooth > 0.0 {
            let tau = (a.smooth * a.smooth * 0.5 / a.hz.max(0.01)).max(1e-4);
            self.smooth += (v - self.smooth) * (1.0 - (-h / tau).exp());
            self.smooth
        } else {
            self.smooth = v;
            v
        };
        let fade = if a.rise > 0.0 { ((self.age - a.delay) / a.rise).clamp(0.0, 1.0) } else { 1.0 };
        self.value = v * fade;
        self.value
    }
}

/// The noise source's running state in one voice.
#[derive(Clone, Copy, Debug, Default)]
struct NoiseRun {
    begun: bool,
    head: f64,
    color: [[f32; 4]; 2],
    tilt: [f32; 2],
}

#[derive(Clone)]
struct Voice {
    held: bool,
    sustained: bool,
    channel: u8,
    pitch: u8,
    velocity: f32,
    random: f32,
    age: u64,
    note: f32,
    glide_from: f32,
    glide_p: f32,
    /// Something plays without the first envelope, so the voice lasts as long as any envelope.
    loose: bool,
    envs: [EnvRun; ENVS],
    lfos: [LfoRun; LFOS],
    vals: [f32; PARAM_COUNT],
    phases: [[f32; UNISON]; OSCS],
    /// A random number for each unison voice, fixed for the note.
    unit_rand: [[f32; UNISON]; OSCS],
    sub_phase: f32,
    noise: NoiseRun,
    fm: [[f32; CTRL]; OSCS],
    sub_buf: [f32; CTRL],
    noise_buf: [f32; CTRL],
    /// Each filter's output last block, mono, as a source.
    filt: [[f32; CTRL]; FILTERS],
    filters: [VoiceFilter; FILTERS],
    runs: [OscRun; OSCS],
    amp: f32,
    flat: f32,
    random2: f32,
    random3: f32,
    /// Pan, detune, cutoff and envelope time, −1 to 1, for the voice control's spreads.
    strays: [f32; 4],
    index: f32,
    count: u64,
    voice_mods: [f32; 2],
    vel_mod: f32,
    note_mod: f32,
    release_velocity: f32,
    pressure: f32,
    glide_scale: f32,
    glide_curve: f32,
    slews: [f32; SLEWS],
}

/// The most matrix links that slew.
const SLEWS: usize = 32;

impl Voice {
    fn new(vals: [f32; PARAM_COUNT]) -> Voice {
        Voice {
            held: false,
            sustained: false,
            channel: 0,
            pitch: 0,
            velocity: 0.0,
            random: 0.0,
            age: 0,
            note: 0.0,
            glide_from: 0.0,
            glide_p: 1.0,
            loose: false,
            envs: [EnvRun::default(); ENVS],
            lfos: [LfoRun::default(); LFOS],
            vals,
            phases: [[0.0; UNISON]; OSCS],
            unit_rand: [[0.5; UNISON]; OSCS],
            sub_phase: 0.0,
            noise: NoiseRun::default(),
            fm: [[0.0; CTRL]; OSCS],
            sub_buf: [0.0; CTRL],
            noise_buf: [0.0; CTRL],
            filt: [[0.0; CTRL]; FILTERS],
            filters: [VoiceFilter::default(), VoiceFilter::default()],
            runs: std::array::from_fn(|_| OscRun::new()),
            amp: 0.0,
            flat: 0.0,
            random2: 0.0,
            random3: 0.0,
            strays: [0.0; 4],
            index: 0.0,
            count: 0,
            voice_mods: [0.0; 2],
            vel_mod: 0.0,
            note_mod: 0.0,
            release_velocity: 0.0,
            pressure: 0.0,
            glide_scale: 1.0,
            glide_curve: 0.0,
            slews: [0.0; SLEWS],
        }
    }

    fn active(&self) -> bool {
        self.envs[0].stage != Stage::Idle || (self.loose && self.envs.iter().any(|e| e.stage != Stage::Idle))
    }

    fn release(&mut self) {
        self.envs.iter_mut().for_each(EnvRun::release);
        self.runs.iter_mut().for_each(|r| r.env.release());
    }

    fn pitch_now(&self) -> f32 {
        let p = self.glide_p.min(1.0);
        let p = if self.glide_curve == 0.0 || p >= 1.0 { p } else { curve(p, -self.glide_curve) };
        self.glide_from + (self.note - self.glide_from) * p
    }
}

#[derive(Clone, Copy, Debug)]
struct Member {
    bend: f32,
    pressure: f32,
    timbre: f32,
}

impl Default for Member {
    fn default() -> Self {
        Member { bend: 0.0, pressure: 0.0, timbre: 0.5 }
    }
}

#[derive(Clone, Copy, Debug)]
struct Controls {
    sustain: bool,
    bend: f32,
    wheel: f32,
    pressure: f32,
    volume: f32,
    expression: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Controls { sustain: false, bend: 0.0, wheel: 0.0, pressure: 0.0, volume: 1.0, expression: 1.0 }
    }
}

fn random(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32
}

fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A voice's channels: into Filter A and B, then main, direct and the two buses.
type Chans = [[[f32; 2]; CTRL]; 6];
type Ramp = [f32; CTRL];
type Stereo = [[f32; 2]; CTRL];
const TO_A: usize = 0;
const TO_B: usize = 1;
const MAIN: usize = 2;
const DIRECT: usize = 3;
const BUS1: usize = 4;

fn add(to: &mut Stereo, x: &Stereo, n: usize, g: f32, env: Option<&Ramp>) {
    if g == 0.0 {
        return;
    }
    for i in 0..n {
        let e = g * env.map_or(1.0, |r| r[i]);
        to[i][0] += x[i][0] * e;
        to[i][1] += x[i][1] * e;
    }
}

/// Send a source where it goes: to the filters by its balance, untouched by the envelope until
/// they've run, or straight out and to the buses shaped by `env`. `g` gates each sum, from
/// [`Gates::chans`].
#[allow(clippy::too_many_arguments)]
fn route(ch: &mut Chans, x: &Stereo, n: usize, out: Out, balance: f32, bus: [f32; 2], env: &Ramp, g: &[f32; 6]) {
    match out {
        Out::Filter => {
            let b = balance.clamp(0.0, 1.0);
            add(&mut ch[TO_A], x, n, (1.0 - b) * g[TO_A], None);
            add(&mut ch[TO_B], x, n, b * g[TO_B], None);
        }
        Out::Main => add(&mut ch[MAIN], x, n, g[MAIN], Some(env)),
        Out::Direct => add(&mut ch[DIRECT], x, n, g[DIRECT], Some(env)),
        Out::None => {}
    }
    add(&mut ch[BUS1], x, n, bus[0] * g[BUS1], Some(env));
    add(&mut ch[BUS1 + 1], x, n, bus[1] * g[BUS1 + 1], Some(env));
}

/// Add a channel's output, shaped by `env`, to its meter's sum for the block.
fn meter_add(acc: &mut Stereo, x: &Stereo, n: usize, env: &Ramp) {
    for ((a, f), e) in acc.iter_mut().zip(x).zip(env).take(n) {
        a[0] += f[0] * e;
        a[1] += f[1] * e;
    }
}

/// The louder of `peak` and the loudest frame of `frames`, each side.
fn peak_of(peak: [f32; 2], frames: &[[f32; 2]]) -> [f32; 2] {
    frames.iter().fold(peak, |[l, r], f| [l.max(f[0].abs()), r.max(f[1].abs())])
}

fn sub_wave(shape: SubShape, t: f32, dt: f32) -> f32 {
    let pulse = |w: f32| (if t < w { 1.0 } else { -1.0 }) + poly_blep(t, dt) - poly_blep((t + 1.0 - w).fract(), dt);
    match shape {
        SubShape::Sine => (t * std::f32::consts::TAU).sin(),
        SubShape::RoundedRect => ((t * std::f32::consts::TAU).sin() * 4.0).tanh() / 4f32.tanh(),
        SubShape::Triangle => 4.0 * ((t + 0.75).fract() - 0.5).abs() - 1.0,
        SubShape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
        SubShape::Square => pulse(0.5),
        SubShape::Pulse => pulse(0.25),
    }
}

/// Where unison voice `j` of `n` sits, −1 to 1, spread by `mode`; `r` is its random number.
fn unison_spread(mode: UnisonMode, j: usize, n: usize, r: f32) -> f32 {
    if n < 2 {
        return 0.0;
    }
    let s = 2.0 * j as f32 / (n - 1) as f32 - 1.0;
    let m = s.abs();
    s.signum()
        * match mode {
            UnisonMode::Linear => m,
            UnisonMode::Super => m.powf(1.5),
            UnisonMode::Exp => m * m,
            UnisonMode::Inv => m.sqrt(),
            UnisonMode::Random => return r * 2.0 - 1.0,
        }
}

/// How loud unison voice `j` of `n` is by `blend`: the center one (two for an even count)
/// against the rest, all alike at 0.75.
fn unison_weight(blend: f32, j: usize, n: usize) -> f32 {
    if n < 3 {
        return 1.0;
    }
    let center = if n % 2 == 1 { j == n / 2 } else { j + 1 == n / 2 || j == n / 2 };
    let b = blend.clamp(0.0, 1.0);
    match (center, b <= 0.75) {
        (true, true) | (false, false) => 1.0,
        (true, false) => 1.0 - (b - 0.75) * 4.0,
        (false, true) => b / 0.75,
    }
}

fn color_noise(c: NoiseColor, st: &mut [f32; 4], white: f32) -> f32 {
    match c {
        NoiseColor::White => white,
        NoiseColor::Pink => {
            st[0] = 0.99765 * st[0] + white * 0.099046;
            st[1] = 0.963 * st[1] + white * 0.2965164;
            st[2] = 0.57 * st[2] + white * 1.0526913;
            (st[0] + st[1] + st[2] + white * 0.1848) * 0.25
        }
        NoiseColor::Brown => {
            st[3] = (st[3] + white * 0.04).clamp(-1.0, 1.0) * 0.998;
            st[3] * 2.5
        }
        NoiseColor::Crackle => {
            if white.abs() > 0.9985 {
                white.signum()
            } else {
                0.0
            }
        }
    }
}

/// Where a sample plays and loops, in frames.
#[derive(Clone, Copy)]
struct Bounds {
    start: f64,
    end: f64,
    ls: f64,
    le: f64,
    mode: LoopMode,
    /// The loop's ends fade over this many frames.
    fade: f64,
}

impl Bounds {
    /// The head moved on by `step` frames in direction `dir`, looping while `looping`; −1 once
    /// it's run off the end.
    #[inline]
    fn step(&self, head: f64, dir: &mut f64, step: f64, looping: bool) -> f64 {
        let mut h = head + step * *dir;
        let span = (self.le - self.ls).max(1.0);
        if looping && self.mode != LoopMode::Off {
            match self.mode {
                LoopMode::Reverse | LoopMode::PingPong if *dir > 0.0 && h >= self.le => {
                    *dir = -1.0;
                    h = self.le - (h - self.le) % span;
                }
                LoopMode::PingPong if *dir < 0.0 && h < self.ls => {
                    *dir = 1.0;
                    h = self.ls + (self.ls - h) % span;
                }
                LoopMode::Reverse if *dir < 0.0 && h < self.ls => h = self.le - (self.ls - h) % span,
                LoopMode::Forward | LoopMode::Tailed if *dir > 0.0 && h >= self.le => h = self.ls + (h - self.le) % span,
                LoopMode::Forward | LoopMode::Tailed if *dir < 0.0 && h < self.ls => h = self.le - (self.ls - h) % span,
                _ => {}
            }
            return h;
        }
        if (*dir > 0.0 && h >= self.end) || (*dir < 0.0 && h < self.start) { -1.0 } else { h }
    }

    /// The frame at `head`, faded into the loop's start as it nears the end.
    #[inline]
    fn read(&self, a: &SourceAudio, head: f64, dir: f64, looping: bool) -> [f32; 2] {
        let x = a.at(head);
        let from = self.le - self.fade;
        if !looping || self.fade < 1.0 || dir < 0.0 || !matches!(self.mode, LoopMode::Forward | LoopMode::Tailed) || head < from || head >= self.le {
            return x;
        }
        let g = ((head - from) / self.fade) as f32;
        let y = a.at(head - (self.le - self.ls));
        [x[0] + (y[0] - x[0]) * g, x[1] + (y[1] - x[1]) * g]
    }
}

/// One track's Synthesizer and its sounding voices.
pub struct SynthEngine {
    s: Synthesizer,
    tables: [Arc<Wavetable>; OSCS],
    audio: [Option<Arc<SourceAudio>>; OSCS],
    spectra: [Option<Arc<Spectra>>; OSCS],
    /// Each oscillator's slice starts, in frames.
    slices: [Vec<f64>; OSCS],
    noise_audio: Option<Arc<SourceAudio>>,
    spec: SpecFft,
    rate: f32,
    base: [f32; PARAM_COUNT],
    base_n: [f32; PARAM_COUNT],
    routes: Vec<Route>,
    /// Links from a sound to an oscillator's pitch or a filter's cutoff, run sample by sample.
    audio_routes: Vec<Route>,
    voices: Vec<Voice>,
    free: [LfoRun; LFOS],
    held: Vec<(u8, u8)>,
    clock: u64,
    last_pitch: Option<f32>,
    bpm: f32,
    ctl: Controls,
    members: [Member; 16],
    seed: u32,
    racks: [Vec<crate::Fx>; 3],
    splitters: [Splitter; 3],
    /// Main, direct, Bus 1 and Bus 2.
    bus: [Vec<f32>; 4],
    arp: ArpRun,
    seq: SeqRun,
    rack_routes: Vec<Route>,
    rack_tick: u8,
    zones: [Vec<Zone>; OSCS],
    /// Where each oscillator's cycles were, for those that carry on from the last note.
    memory: [[f32; UNISON]; OSCS],
    loose: bool,
    /// The rate the output and the racks run at; `rate` is the voices', raised by the quality.
    out_rate: f32,
    factor: usize,
    over: [crate::oversample::Oversampler; 4],
    high: [Vec<f32>; 4],
    beats: f64,
    playing: bool,
    notes: u64,
    share: f32,
    release_velocity: f32,
    events: Vec<Ev>,
    /// Keys play as played, past the clips, while a clip records them.
    through: bool,
    /// The direct bus held back by the main rack's delay, so the two stay in step.
    direct_delay: Vec<[f32; 2]>,
    direct_at: usize,
    /// The sources' and filters' outputs this block, summed over the voices, for their meters.
    meter_acc: [Stereo; BUS_STRIP],
    /// Each mixer channel's loudest frame since [`SynthEngine::take_meters`].
    peaks: [[f32; 2]; STRIPS],
    /// Each mixer channel's summed squares on each side since [`SynthEngine::take_power`], and
    /// the frames summed.
    squares: [[f32; 2]; STRIPS],
    squared: [u32; STRIPS],
}

/// How far a full step of cutoff modulation moves it: the cutoff's whole range.
const CUTOFF_SPAN: f32 = 1000.0;
/// Frames a swept filter keeps one tuning for.
const SWEEP: usize = 8;

/// Filter `buf`, retuning every few frames by the audio offsets when there are any.
fn filter_run(f: &mut VoiceFilter, buf: &mut [[f32; 2]], swept: Option<&[f32; CTRL]>, tune: impl Fn(f32) -> Tuned) {
    let Some(off) = swept else {
        return f.process(&tune(1.0), buf);
    };
    for (c, chunk) in buf.chunks_mut(SWEEP).enumerate() {
        let at = &off[c * SWEEP..c * SWEEP + chunk.len()];
        let mean = at.iter().sum::<f32>() / at.len() as f32;
        f.process(&tune(CUTOFF_SPAN.powf(mean.clamp(-1.0, 1.0))), chunk);
    }
}

/// Keep a filter's output, mono, as a source.
fn keep(to: &mut [f32; CTRL], from: &[[f32; 2]]) {
    for (t, f) in to.iter_mut().zip(from) {
        *t = 0.5 * (f[0] + f[1]);
    }
}

/// The sound a source names: an oscillator's this block (or last, for those after the one
/// reading it), or a filter's.
fn audio_buf(v: &Voice, s: ModSource) -> &[f32; CTRL] {
    match s {
        ModSource::Osc(o) => &v.fm[(o as usize).min(OSCS - 1)],
        ModSource::Filter(k) => &v.filt[(k as usize).min(FILTERS - 1)],
        ModSource::Sub => &v.sub_buf,
        ModSource::Noise => &v.noise_buf,
        _ => &v.fm[0],
    }
}

/// Splits a rack's sound into parts and sums them back: Linkwitz–Riley crossovers, the low part
/// passed through the upper crossover's allpass so the three line up, or mid and side.
struct Splitter {
    split: Split,
    cross: [crate::de_esser::Crossover; 2],
    align: crate::de_esser::Crossover,
    lanes: [Vec<f32>; 3],
}

impl Splitter {
    fn new(split: Split, freqs: [f32; 2], rate: f32) -> Splitter {
        let nyquist = rate * 0.45;
        let (a, b) = (freqs[0].clamp(20.0, nyquist), freqs[1].clamp(20.0, nyquist));
        let (a, b) = (a.min(b), a.max(b));
        let mut cross = [crate::de_esser::Crossover::default(); 2];
        cross[0].set(a, rate);
        cross[1].set(b, rate);
        let mut align = crate::de_esser::Crossover::default();
        align.set(b, rate);
        Splitter { split, cross, align, lanes: std::array::from_fn(|_| vec![0.0; CTRL * 2]) }
    }

    fn adopt(&mut self, old: &mut Splitter) {
        if self.split == old.split {
            for (n, o) in self.cross.iter_mut().zip(&old.cross) {
                n.keep_state(o);
            }
            self.align.keep_state(&old.align);
        }
    }

    fn split(&mut self, buf: &[f32]) {
        let [l0, l1, l2] = &mut self.lanes;
        for (f, &x) in buf.as_chunks::<2>().0.iter().enumerate() {
            let (a, b, c) = match self.split {
                Split::MidSide => {
                    let (m, s) = ((x[0] + x[1]) * 0.5, (x[0] - x[1]) * 0.5);
                    ([m, m], [s, -s], [0.0; 2])
                }
                Split::LowHigh => {
                    let (lo, hi) = self.cross[0].run(x);
                    (lo, hi, [0.0; 2])
                }
                _ => {
                    let (lo, rest) = self.cross[0].run(x);
                    let (mid, hi) = self.cross[1].run(rest);
                    let (p, q) = self.align.run(lo);
                    ([p[0] + q[0], p[1] + q[1]], mid, hi)
                }
            };
            l0[f * 2..f * 2 + 2].copy_from_slice(&a);
            l1[f * 2..f * 2 + 2].copy_from_slice(&b);
            l2[f * 2..f * 2 + 2].copy_from_slice(&c);
        }
    }

    fn join(&self, buf: &mut [f32]) {
        let parts = self.split.lanes().len();
        for (i, y) in buf.iter_mut().enumerate() {
            *y = self.lanes[..parts].iter().map(|l| l[i]).sum();
        }
    }
}

/// A multisample oscillator's region with its audio.
struct Zone {
    region: Region,
    audio: Arc<SourceAudio>,
}

impl SynthEngine {
    pub fn new(s: &Synthesizer, rate: f32) -> SynthEngine {
        SynthEngine::with_audio(s, rate, Default::default())
    }

    /// An engine whose oscillators have `audio`, each from its file.
    pub fn with_audio(s: &Synthesizer, rate: f32, audio: [Option<Arc<SourceAudio>>; OSCS]) -> SynthEngine {
        let base = s.values();
        let params = Synthesizer::params();
        let base_n = std::array::from_fn(|i| params[i].normalize(base[i]));
        let audio: [Option<Arc<SourceAudio>>; OSCS] = std::array::from_fn(|o| {
            let osc = &s.oscs[o];
            audio[o].as_ref().filter(|a| s.oscs.has(o) && !a.is_empty()).map(|a| audio::prepared(a, osc.fade_ms, osc.normalize, osc.reverse))
        });
        let slices = std::array::from_fn(|o| match (&audio[o], s.oscs[o].slice_mode) {
            (Some(a), SliceMode::Auto) => audio::onsets(a, s.oscs[o].slice_threshold).to_vec(),
            (Some(a), SliceMode::Manual) => {
                let mut v: Vec<f64> = s.oscs.slices[o].iter().map(|&f| f.clamp(0.0, 1.0) as f64 * a.len() as f64).collect();
                v.sort_by(f64::total_cmp);
                v
            }
            _ => Vec::new(),
        });
        let factor = s.quality.factor();
        let out_rate = rate;
        let rate = rate * factor as f32;
        let loose = s.oscs.iter().any(|(_, o)| o.on && !o.env && matches!(o.out, Out::Main | Out::Direct))
            || (s.sub.on && !s.sub.env && matches!(s.sub.out, Out::Main | Out::Direct))
            || (s.noise.on && !s.noise.env && matches!(s.noise.out, Out::Main | Out::Direct))
            || (0..FILTERS).any(|k| !s.effects.filter_env[k] && matches!(s.effects.filter_out(k), FilterOut::Main | FilterOut::Direct));
        SynthEngine {
            s: s.clone(),
            tables: std::array::from_fn(|o| match (&audio[o], s.oscs[o].mode) {
                (Some(a), OscMode::Wavetable) => audio::wavetable_of(a, s.oscs[o].cycle).unwrap_or_else(|| wavetable(s.oscs[o].table)),
                _ => wavetable(s.oscs[o].table),
            }),
            spectra: std::array::from_fn(|o| audio[o].as_ref().filter(|_| s.oscs[o].mode == OscMode::Spectral).map(audio::spectra_of)),
            slices,
            audio,
            noise_audio: None,
            spec: SpecFft::new(),
            rate,
            base,
            base_n,
            routes: s.matrix.iter().filter(|r| r.on && (r.target as usize) < PARAM_COUNT && !r.source.audio_target(r.target)).copied().collect(),
            audio_routes: s.matrix.iter().filter(|r| r.on && r.source.audio_target(r.target)).copied().collect(),
            voices: (0..VOICES).map(|_| Voice::new(base)).collect(),
            free: [LfoRun::default(); LFOS],
            held: Vec::with_capacity(128),
            clock: 0,
            last_pitch: None,
            bpm: 120.0,
            ctl: Controls::default(),
            members: [Member::default(); 16],
            seed: 0x9E37_79B9,
            racks: std::array::from_fn(|k| s.effects.racks[k].iter().take(RACK_LEN).map(|r| crate::Fx::new(&r.fx, out_rate, 120.0)).collect()),
            splitters: std::array::from_fn(|k| Splitter::new(s.effects.splits[k], s.effects.crossovers[k], out_rate)),
            bus: std::array::from_fn(|_| vec![0.0; CTRL * 2]),
            arp: ArpRun::new(),
            seq: SeqRun::new(),
            rack_routes: s.matrix.iter().filter(|r| r.on && matches!(s.target(r.target), Some(Target::Rack(..)))).copied().collect(),
            rack_tick: 0,
            zones: Default::default(),
            memory: [[0.0; UNISON]; OSCS],
            loose,
            out_rate,
            factor,
            over: std::array::from_fn(|_| crate::oversample::Oversampler::new(factor)),
            high: std::array::from_fn(|_| if factor > 1 { vec![0.0; CTRL * 2 * factor] } else { Vec::new() }),
            beats: 0.0,
            playing: false,
            notes: 0,
            share: 0.0,
            release_velocity: 0.0,
            events: Vec::with_capacity(1024),
            through: false,
            direct_delay: Vec::new(),
            direct_at: 0,
            meter_acc: [[[0.0; 2]; CTRL]; BUS_STRIP],
            peaks: [[0.0; 2]; STRIPS],
            squares: [[0.0; 2]; STRIPS],
            squared: [0; STRIPS],
        }
        .with_rack_delay()
    }

    /// Size the direct bus's delay to the main rack's.
    fn with_rack_delay(mut self) -> SynthEngine {
        self.direct_delay = vec![[0.0; 2]; self.rack_latency()];
        self
    }

    /// The delay of the main rack's effects that are on: along its one chain, or its slowest lane
    /// when split.
    fn rack_latency(&self) -> usize {
        let fx = &self.s.effects;
        if !fx.racks_on[0] {
            return 0;
        }
        let split = fx.splits[0];
        let mut lanes = [0usize; 3];
        for (p, r) in self.racks[0].iter().zip(&fx.racks[0]) {
            let lane = if split == Split::Off { 0 } else { split.lane(r.lane) };
            if r.on && (split == Split::Off || fx.lanes_on[0][lane]) {
                lanes[lane.min(2)] += p.latency();
            }
        }
        lanes.into_iter().max().unwrap_or(0)
    }

    /// Give the noise source its file.
    pub fn set_noise(&mut self, audio: Option<Arc<SourceAudio>>) {
        self.noise_audio = audio.filter(|a| !a.is_empty());
    }

    /// Give oscillator `o` its multisample regions, each with its audio.
    pub fn set_zones(&mut self, o: usize, zones: Vec<(Region, Arc<SourceAudio>)>) {
        if let Some(z) = self.zones.get_mut(o) {
            *z = zones.into_iter().filter(|(_, a)| !a.is_empty()).map(|(region, audio)| Zone { region, audio }).collect();
        }
    }

    /// Each mixer channel's loudest frame on each side since this was last asked, linear.
    pub fn take_meters(&mut self) -> [[f32; 2]; STRIPS] {
        std::mem::take(&mut self.peaks)
    }

    /// Each mixer channel's mean square on each side since this was last asked, for an RMS
    /// reading.
    pub fn take_power(&mut self) -> [[f32; 2]; STRIPS] {
        let counts = std::mem::take(&mut self.squared);
        let sums = std::mem::take(&mut self.squares);
        std::array::from_fn(|k| if counts[k] == 0 { [0.0; 2] } else { sums[k].map(|s| s / counts[k] as f32) })
    }

    /// Add squares `sq` summed over `n` frames to channel `k`'s.
    fn add_squares(&mut self, k: usize, sq: [f32; 2], n: usize) {
        let s = &mut self.squares[k];
        *s = [s[0] + sq[0], s[1] + sq[1]];
        self.squared[k] += n as u32;
    }

    /// Fold the sources' and filters' first `n` frames into their peaks and squares and start
    /// their sums again.
    fn fold_meters(&mut self, n: usize) {
        for k in 0..BUS_STRIP {
            let acc = &mut self.meter_acc[k][..n];
            let peak = peak_of(self.peaks[k], acc);
            let sq = acc.iter().fold([0.0f32; 2], |s, f| [s[0] + f[0] * f[0], s[1] + f[1] * f[1]]);
            acc.fill([0.0; 2]);
            self.peaks[k] = peak;
            self.add_squares(k, sq, n);
        }
    }

    /// Bus `k`'s level, pan and width, by the pan law, with its polarity and gate `gate`.
    fn bus_gains(&self, k: usize, gate: f32) -> Gains {
        let b = &self.base;
        let stage = StripStage { balance_trim: 0.0, db: b[MIX_START + MIX_BUS1 + k], pan: b[MIX_START + MIX_PAN + k], width: b[MIX_START + MIX_WIDTH + k], dual: [-1.0, 1.0], mode: PanMode::Stereo, law: self.s.pan_law, polarity: false };
        scaled(&stage.gains(), gate)
    }

    /// The delay oversampling adds, in frames at the output rate.
    pub fn latency(&self) -> usize {
        (if self.factor > 1 { self.over[0].latency() } else { 0 }) + self.direct_delay.len()
    }

    /// Take new parameter values in place, as when only they changed. Never allocates.
    pub fn set_values(&mut self, values: &[f32; PARAM_COUNT]) {
        let params = Synthesizer::params();
        for (i, &v) in values.iter().enumerate() {
            self.s.set(i, v);
            self.base[i] = v;
            self.base_n[i] = params[i].normalize(v);
        }
    }

    /// Take over what's sounding in the engine this one replaces.
    pub fn adopt(&mut self, old: &mut SynthEngine) {
        std::mem::swap(&mut self.voices, &mut old.voices);
        for o in (0..OSCS).filter(|&o| !self.s.oscs.has(o)) {
            for v in &mut self.voices {
                v.fm[o] = [0.0; CTRL];
            }
        }
        std::mem::swap(&mut self.held, &mut old.held);
        std::mem::swap(&mut self.arp, &mut old.arp);
        std::mem::swap(&mut self.seq, &mut old.seq);
        (self.free, self.clock, self.last_pitch, self.bpm, self.ctl, self.members, self.seed) = (old.free, old.clock, old.last_pitch, old.bpm, old.ctl, old.members, old.seed);
        (self.beats, self.playing, self.notes) = (old.beats, old.playing, old.notes);
        if self.factor == old.factor {
            std::mem::swap(&mut self.over, &mut old.over);
        }
        for (new, old) in self.splitters.iter_mut().zip(old.splitters.iter_mut()) {
            new.adopt(old);
        }
        for (new, old) in self.racks.iter_mut().zip(old.racks.iter_mut()) {
            for (n, o) in new.iter_mut().zip(old.iter_mut()) {
                n.set_tempo(self.bpm);
                n.adopt(o);
            }
        }
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        self.bpm = bpm.max(1.0);
        for fx in self.racks.iter_mut().flatten() {
            fx.set_tempo(self.bpm);
        }
    }

    /// Where the song is, in quarter notes, for the LFOs that follow it.
    pub fn set_position(&mut self, beats: f64, playing: bool) {
        (self.beats, self.playing) = (beats, playing);
    }

    pub fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }

    fn polyphony(&self) -> usize {
        if self.s.voicing.mono { 1 } else { (self.s.voicing.polyphony as usize).clamp(1, VOICES) }
    }

    fn start_voice(&mut self, slot: usize, channel: u8, pitch: u8, velocity: u8, glide_from: Option<f32>, retrigger: bool) {
        let [r, r2, r3] = std::array::from_fn(|_| random(&mut self.seed));
        let mut rands = [[0.0; UNISON]; OSCS];
        rands.iter_mut().flatten().for_each(|x| *x = random(&mut self.seed));
        let strays: [f32; 4] = std::array::from_fn(|_| random(&mut self.seed) * 2.0 - 1.0);
        let seeds: [u32; LFOS] = std::array::from_fn(|_| (random(&mut self.seed) * u32::MAX as f32) as u32 | 1);
        self.clock += 1;
        if retrigger {
            self.notes += 1;
        }
        let count = self.notes;
        let poly = self.polyphony();
        let voicing = self.s.voicing;
        let vc = &self.s.voice_control;
        let voice_mods: [f32; 2] = std::array::from_fn(|i| vc.steps[i].get(count as usize % vc.steps[i].len().max(1)).copied().unwrap_or(0.0));
        let unit = |x: f32, c: &Curve| c.value_at(x as f64).map_or(x, |y| y as f32);
        let (vel_mod, note_mod) = (unit(velocity as f32 / 127.0, &self.s.velocity_curve), unit(pitch as f32 / 127.0, &self.s.note_curve));
        let shared = (retrigger && !voicing.mono && voicing.legato)
            .then(|| self.voices.iter().enumerate().filter(|(i, v)| *i != slot && v.held && v.active()).max_by_key(|(_, v)| v.age).map(|(_, v)| v.envs))
            .flatten();
        let glide = self.s.glide;
        let (memory, loose, base) = (self.memory, self.loose, &self.base);
        let v = &mut self.voices[slot];
        let fresh = !v.active();
        let overlap = voicing.mono && v.held && !fresh;
        v.held = true;
        v.sustained = false;
        v.channel = channel;
        v.pitch = pitch;
        v.velocity = velocity as f32 / 127.0;
        v.age = self.clock;
        v.loose = loose;
        if retrigger {
            (v.random, v.random2, v.random3) = (r, r2, r3);
            v.strays = strays;
            v.index = slot as f32 / (poly.max(2) - 1) as f32;
            v.count = count;
            v.voice_mods = voice_mods;
            v.release_velocity = 0.0;
            v.pressure = 0.0;
        }
        (v.vel_mod, v.note_mod) = (vel_mod, note_mod);
        let from = glide_from.filter(|_| glide > 0.0);
        v.glide_from = from.unwrap_or(pitch as f32);
        v.glide_p = if from.is_some() { 0.0 } else { 1.0 };
        v.glide_scale = match from {
            Some(f) if voicing.scaled_glide => ((pitch as f32 - f).abs() / 12.0).max(0.02),
            _ => 1.0,
        };
        v.glide_curve = voicing.glide_curve;
        v.note = pitch as f32;
        for (o, osc) in self.s.oscs.iter() {
            let keep = if fresh { osc.phase_memory == PhaseMemory::PerVoice } else { !osc.phase_legato };
            if keep {
                continue;
            }
            let b = OSC_START + o * OSC_PARAMS;
            for j in 0..UNISON {
                v.phases[o][j] = match osc.phase_memory {
                    PhaseMemory::Contiguous if fresh => memory[o][j],
                    _ => (base[b + OSC_PHASE] + base[b + OSC_RANDOM_PHASE] * rands[o][j]).fract(),
                };
            }
        }
        if retrigger {
            v.unit_rand = rands;
            for (o, run) in v.runs.iter_mut().enumerate().filter(|(o, _)| self.s.oscs.has(*o)) {
                if self.s.oscs[o].mode == OscMode::Multisample {
                    let key = (pitch as f32 + base[OSC_START + o * OSC_PARAMS + OSC_TIMBRE]).round().clamp(0.0, 127.0) as u8;
                    run.zone = self.zones[o].iter().position(|z| z.region.plays(key, velocity));
                }
                run.restart(fresh);
            }
            if fresh {
                v.filters.iter_mut().for_each(VoiceFilter::clear);
                v.amp = 0.0;
                v.flat = 0.0;
                v.envs = [EnvRun::default(); ENVS];
                v.noise = NoiseRun::default();
                v.slews = [0.0; SLEWS];
            }
            if !self.s.sub.contiguous {
                v.sub_phase = base[SUB_START + SUB_PHASE];
            }
            v.noise.begun = false;
            for fx in self.racks.iter_mut().flatten() {
                fx.note(pitch);
            }
            for ((run, l), &seed) in v.lfos.iter_mut().zip(&self.s.lfos).zip(&seeds) {
                if l.mode != LfoMode::Free {
                    *run = LfoRun::begin(seed, run.chaos);
                }
            }
        }
        for (e, env) in v.envs.iter_mut().zip(&self.s.envs) {
            if if overlap { retrigger != env.legato_inverted } else { retrigger } {
                e.start();
            }
        }
        if let Some(envs) = shared {
            v.envs = envs;
        }
        if retrigger {
            for (k, l) in self.s.lfos.iter().enumerate().take(LFOS) {
                if l.mono && l.mode != LfoMode::Free {
                    self.free[k] = LfoRun::begin(seeds[k], self.free[k].chaos);
                }
            }
        }
        self.last_pitch = Some(pitch as f32);
    }

    fn note_on(&mut self, channel: u8, pitch: u8, velocity: u8) {
        if self.s.sequencer.on && !self.through {
            if let Some(k) = self.s.sequencer.clip_for(pitch) {
                let start_in = self.start_in(self.s.sequencer.clips[k].quantize);
                let mut ev = std::mem::take(&mut self.events);
                self.seq.trigger(k, velocity, &self.s.sequencer, start_in, self.beats * TICKS as f64, &mut ev);
                return self.play_events(ev);
            }
            if self.seq.key_down(pitch, &self.s.sequencer) {
                return;
            }
        }
        if self.s.arp.on
            && let Some(k) = self.s.arp.slot_for(pitch)
        {
            self.arp.slot = Some(k);
            return;
        }
        let pitch = self.s.keyboard.map(pitch);
        if !self.s.arp.on {
            return self.play_on(channel, pitch, velocity);
        }
        self.arp.press(pitch, velocity, &self.s.arp);
        if self.s.arp.thru {
            self.play_on(channel, pitch, velocity);
        }
    }

    fn note_off(&mut self, channel: u8, pitch: u8) {
        if self.s.sequencer.on && !self.through {
            if let Some(k) = self.s.sequencer.clip_for(pitch) {
                let mut ev = std::mem::take(&mut self.events);
                self.seq.untrigger(k, &self.s.sequencer, &mut ev);
                return self.play_events(ev);
            }
            if self.seq.key_up(pitch, &self.s.sequencer) {
                return;
            }
        }
        if self.s.arp.on && self.s.arp.slot_for(pitch).is_some() {
            return;
        }
        let pitch = self.s.keyboard.map(pitch);
        if !self.s.arp.on {
            return self.play_off(channel, pitch);
        }
        if self.arp.lift(pitch, &self.s.arp, self.ctl.sustain) {
            self.arp_release();
        }
        if self.s.arp.thru {
            self.play_off(channel, pitch);
        }
    }

    fn play_events(&mut self, mut ev: Vec<Ev>) {
        for e in ev.drain(..) {
            match e {
                Ev::On(p, v) => self.play_on(0, p, v),
                Ev::Off(p) => self.play_off(0, p),
            }
        }
        self.events = ev;
    }

    /// Frames until the next of `beats` while the song plays, for a quantized start.
    fn start_in(&self, beats: f32) -> f64 {
        sequence::quantize_wait(self.beats, beats as f64, self.playing) * 60.0 / self.bpm as f64 * self.out_rate as f64
    }

    fn arp_release(&mut self) {
        let mut ev = std::mem::take(&mut self.events);
        self.arp.release(&mut ev);
        self.play_events(ev);
    }

    /// Move the playing clips on `n` frames.
    fn seq_tick(&mut self, n: usize) {
        let mut ev = std::mem::take(&mut self.events);
        if self.s.sequencer.on {
            let per = TICKS as f64 * self.bpm as f64 / 60.0 / self.out_rate as f64;
            self.seq.tick(&self.s.sequencer, per, n, &self.s.keyboard, &mut ev);
        } else if self.seq.playing() || !self.seq.sounding.is_empty() {
            self.seq.stop_all(&mut ev);
        }
        self.play_events(ev);
    }

    /// Move the arpeggiator on `n` frames, ending and starting its notes on the way.
    fn arp_tick(&mut self, n: usize) {
        let mut ev = std::mem::take(&mut self.events);
        if self.s.arp.on {
            let slot = &self.s.arp.slots[self.arp.slot.unwrap_or(self.s.arp.slot as usize) % ARP_SLOTS];
            let beat = 60.0 / self.bpm as f64 * self.out_rate as f64;
            let step = match slot.hz {
                Some(hz) => self.out_rate as f64 / hz.max(0.01) as f64,
                None => slot.rate.max(1.0 / 64.0) as f64 * beat,
            };
            let t = Timing { step, beat, start_in: self.start_in(self.s.arp.quantize), swing: self.s.keyboard.swing as f64 };
            self.arp.tick(slot, &t, n, &mut ev);
        } else if !self.arp.playing.is_empty() {
            self.arp.release(&mut ev);
        }
        self.play_events(ev);
    }

    fn play_on(&mut self, channel: u8, pitch: u8, velocity: u8) {
        if self.held.len() < self.held.capacity() {
            self.held.push((channel, pitch));
        }
        let glide_always = self.s.voicing.always_glide;
        if self.s.voicing.mono {
            let overlapping = self.voices[0].active() && self.voices[0].held;
            let from = if overlapping || glide_always { self.voices[0].active().then_some(self.voices[0].pitch_now()).or(self.last_pitch) } else { None };
            let retrigger = !(overlapping && self.s.voicing.legato);
            return self.start_voice(0, channel, pitch, velocity, from, retrigger);
        }
        let poly = self.polyphony();
        let same = || (0..poly).find(|&i| self.voices[i].active() && self.voices[i].pitch == pitch && self.voices[i].channel == channel);
        let slot = self
            .s
            .voicing
            .one_per_note
            .then(same)
            .flatten()
            .or_else(|| (0..poly).find(|&i| !self.voices[i].active()))
            .or_else(|| (0..poly).filter(|&i| !self.voices[i].held).min_by_key(|&i| self.voices[i].age))
            .unwrap_or_else(|| self.steal(poly));
        let from = if glide_always { self.last_pitch } else { None };
        self.start_voice(slot, channel, pitch, velocity, from, true);
    }

    /// The held voice that gives way when every voice is playing.
    fn steal(&self, poly: usize) -> usize {
        let key = |v: &Voice| -> i64 {
            match self.s.voicing.steal {
                Steal::Oldest => v.age as i64,
                Steal::Newest => -(v.age as i64),
                Steal::Lowest => v.pitch as i64,
                Steal::Highest => -(v.pitch as i64),
                Steal::Quietest => (v.velocity * 1000.0) as i64,
            }
        };
        (0..poly).min_by_key(|&i| (key(&self.voices[i]), self.voices[i].age)).unwrap_or(0)
    }

    fn play_off(&mut self, channel: u8, pitch: u8) {
        if let Some(i) = self.held.iter().rposition(|&n| n == (channel, pitch)) {
            self.held.remove(i);
        }
        if self.s.voicing.mono {
            let v = &self.voices[0];
            if v.held && v.pitch == pitch && v.channel == channel {
                if let Some(&(ch, back)) = self.held.last() {
                    let from = Some(self.voices[0].pitch_now());
                    let velocity = (self.voices[0].velocity * 127.0) as u8;
                    self.start_voice(0, ch, back, velocity, from, false);
                    return;
                }
            } else {
                return;
            }
        }
        let (sustain, rv) = (self.ctl.sustain, self.release_velocity);
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch && v.channel == channel) {
            v.held = false;
            v.release_velocity = rv;
            if sustain {
                v.sustained = true;
            } else {
                v.release();
            }
        }
    }

    fn set_sustain(&mut self, on: bool) {
        self.ctl.sustain = on;
        if !on && self.s.arp.on && self.arp.pedal_up(&self.s.arp) {
            self.arp_release();
        }
        if !on {
            for v in self.voices.iter_mut().filter(|v| v.sustained) {
                v.sustained = false;
                v.release();
            }
        }
    }

    pub fn reset_controllers(&mut self) {
        self.set_sustain(false);
        self.ctl = Controls::default();
        self.members = [Member::default(); 16];
    }

    pub fn release_all(&mut self) {
        let mut ev = std::mem::take(&mut self.events);
        self.seq.stop_all(&mut ev);
        ev.clear();
        self.events = ev;
        self.held.clear();
        self.arp.clear();
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.sustained = false;
            v.release();
        }
    }

    /// Play a note, controller or bend. Channels 2 to 16 are MPE members.
    pub fn message(&mut self, data: [u8; 3]) {
        self.expression(data, 0);
    }

    pub fn expression(&mut self, [status, a, b]: [u8; 3], wide_cents: i16) {
        let (a, b) = (a & 0x7F, b & 0x7F);
        let ch = status & 0x0F;
        let m = &mut self.members[ch as usize];
        let bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0;
        match status & 0xF0 {
            0x90 if b > 0 => self.note_on(ch, a, b),
            0x80 | 0x90 => {
                self.release_velocity = if status & 0xF0 == 0x80 { b as f32 / 127.0 } else { 0.5 };
                self.note_off(ch, a)
            }
            0xA0 => {
                let key = self.s.keyboard.map(a);
                for v in self.voices.iter_mut().filter(|v| v.channel == ch && v.pitch == key) {
                    v.pressure = b as f32 / 127.0;
                }
            }
            0xE0 if ch > 0 && wide_cents != 0 => m.bend = f32::from(wide_cents) / 100.,
            0xE0 if ch > 0 => m.bend = bend * daw_core::expression::PITCH_RANGE,
            0xD0 if ch > 0 => m.pressure = a as f32 / 127.0,
            0xB0 if ch > 0 && a == 74 => m.timbre = b as f32 / 127.0,
            0xE0 => self.ctl.bend = bend,
            0xD0 => self.ctl.pressure = a as f32 / 127.0,
            0xB0 => match a {
                1 => self.ctl.wheel = b as f32 / 127.0,
                7 => self.ctl.volume = (b as f32 / 127.0).powi(2),
                11 => self.ctl.expression = (b as f32 / 127.0).powi(2),
                64 => self.set_sustain(b >= 64),
                74 => self.members[0].timbre = b as f32 / 127.0,
                120 | 123 => self.release_all(),
                121 => self.reset_controllers(),
                RECORD_THROUGH_CC => self.through = b >= 64,
                _ => {}
            },
            _ => {}
        }
    }

    fn lfo_hz(&self, k: usize, vals: &[f32; PARAM_COUNT]) -> f32 {
        let l = &self.s.lfos[k].lfo;
        match l.sync {
            Some(bars) => self.bpm / 60.0 / (bars * 4.0 * l.offset).max(1e-3),
            None => vals[LFO_START + k * LFO_PARAMS],
        }
    }

    fn lfo_args(&self, k: usize, vals: &[f32; PARAM_COUNT]) -> LfoArgs {
        let l = &self.s.lfos[k];
        let b = LFO_START + k * LFO_PARAMS;
        let free = l.mode == LfoMode::Free;
        let host = match l.lfo.sync {
            Some(bars) if l.host && self.playing && l.mode != LfoMode::Envelope => Some((self.beats / (bars as f64 * 4.0 * l.lfo.offset as f64).max(1e-3)).rem_euclid(1.0) as f32),
            _ => None,
        };
        LfoArgs {
            hz: self.lfo_hz(k, vals) * self.s.voice_control.lfo_scale.max(0.0),
            rise: if free { 0.0 } else { vals[b + 1] },
            delay: if free { 0.0 } else { vals[b + 2] },
            smooth: vals[b + 3],
            swing: self.s.keyboard.swing,
            host,
        }
    }

    /// Add `out.len() / 2` frames into interleaved stereo `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        for block in out.chunks_mut(CTRL * 2) {
            self.block(block);
        }
    }

    fn block(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        let h = n as f32 / self.out_rate;
        let held = self.voices.iter().any(|v| v.held);
        for k in 0..self.s.lfos.len().min(LFOS) {
            let l = &self.s.lfos[k];
            if l.mode == LfoMode::Free || l.mono {
                let a = self.lfo_args(k, &self.base);
                self.free[k].tick(&self.s.lfos[k], &a, h, held);
            }
        }
        self.arp_tick(n);
        self.seq_tick(n);
        self.share = self.sounding() as f32 / self.polyphony() as f32;
        self.beats += h as f64 * self.bpm as f64 / 60.0;
        let global = self.ctl.volume * self.ctl.expression;
        let mut voices = std::mem::take(&mut self.voices);
        let mut bus = std::mem::take(&mut self.bus);
        for b in bus.iter_mut() {
            b[..n * 2].fill(0.0);
        }
        let f = self.factor;
        if f == 1 {
            for v in voices.iter_mut().filter(|v| v.active()) {
                self.voice_block(v, &mut bus, 0, n, h, global);
            }
            self.fold_meters(n);
        } else {
            let mut high = std::mem::take(&mut self.high);
            let hn = n * f;
            for b in high.iter_mut() {
                b[..hn * 2].fill(0.0);
            }
            let mut at = 0;
            while at < hn {
                let m = (hn - at).min(CTRL);
                for v in voices.iter_mut().filter(|v| v.active()) {
                    self.voice_block(v, &mut high, at, m, m as f32 / self.rate, global);
                }
                self.fold_meters(m);
                at += m;
            }
            for (k, over) in self.over.iter_mut().enumerate() {
                for i in 0..n {
                    for (j, x) in over.high().iter_mut().enumerate() {
                        let at = 2 * (i * f + j);
                        *x = [high[k][at], high[k][at + 1]];
                    }
                    let [l, r] = over.down();
                    bus[k][2 * i] = l;
                    bus[k][2 * i + 1] = r;
                }
            }
            self.high = high;
        }
        self.voices = voices;
        self.modulate_racks();
        let gates = Gates::new(&self.s, &self.base);
        let order = if self.s.effects.bus_out(1) == BusOut::Other { [1, 0] } else { [0, 1] };
        for k in order {
            let mut b = std::mem::take(&mut bus[2 + k]);
            self.run_rack(k + 1, &mut b[..n * 2]);
            let (to, node) = match self.s.effects.bus_out(k) {
                BusOut::Main => (0, BUS_STRIP + 2),
                BusOut::Direct => (1, BUS_STRIP + 3),
                BusOut::Other => (3 - k, BUS_STRIP + 1 - k),
            };
            let g = self.bus_gains(k, gates.send(BUS_STRIP + k, node));
            let mut peak = self.peaks[BUS_STRIP + k];
            let mut sq = [0.0f32; 2];
            for (o, x) in bus[to][..n * 2].as_chunks_mut::<2>().0.iter_mut().zip(b[..n * 2].as_chunks::<2>().0) {
                let y = apply(&g, *x);
                peak = peak_of(peak, &[y]);
                sq = [sq[0] + y[0] * y[0], sq[1] + y[1] * y[1]];
                o[0] += y[0];
                o[1] += y[1];
            }
            self.peaks[BUS_STRIP + k] = peak;
            self.add_squares(BUS_STRIP + k, sq, n);
            bus[2 + k] = b;
        }
        let [main, direct, ..] = &mut bus;
        self.run_rack(0, &mut main[..n * 2]);
        if !self.direct_delay.is_empty() {
            let len = self.direct_delay.len();
            for f in direct[..n * 2].as_chunks_mut::<2>().0 {
                let held = std::mem::replace(&mut self.direct_delay[self.direct_at], *f);
                *f = held;
                self.direct_at = (self.direct_at + 1) % len;
            }
        }
        let (gm, gd) = (self.bus_gains(MIX_MAIN, gates.send(BUS_STRIP + 2, OUT)), self.bus_gains(MIX_DIRECT, gates.send(BUS_STRIP + 3, OUT)));
        let [mut pm, mut pd] = [self.peaks[BUS_STRIP + 2], self.peaks[BUS_STRIP + 3]];
        let [mut sm, mut sd] = [[0.0f32; 2]; 2];
        for ((o, m), d) in out.as_chunks_mut::<2>().0.iter_mut().zip(main.as_chunks::<2>().0).zip(direct.as_chunks::<2>().0) {
            let (m, d) = (apply(&gm, *m), apply(&gd, *d));
            pm = peak_of(pm, &[m]);
            pd = peak_of(pd, &[d]);
            sm = [sm[0] + m[0] * m[0], sm[1] + m[1] * m[1]];
            sd = [sd[0] + d[0] * d[0], sd[1] + d[1] * d[1]];
            o[0] += m[0] + d[0];
            o[1] += m[1] + d[1];
        }
        [self.peaks[BUS_STRIP + 2], self.peaks[BUS_STRIP + 3]] = [pm, pd];
        self.add_squares(BUS_STRIP + 2, sm, n);
        self.add_squares(BUS_STRIP + 3, sd, n);
        self.bus = bus;
    }

    fn run_rack(&mut self, k: usize, buf: &mut [f32]) {
        let fx = &self.s.effects;
        if !fx.racks_on[k] {
            return;
        }
        let split = fx.splits[k];
        if split == Split::Off {
            for (p, r) in self.racks[k].iter_mut().zip(&fx.racks[k]) {
                if r.on {
                    p.process(buf);
                }
            }
            return;
        }
        let sp = &mut self.splitters[k];
        sp.split(buf);
        let n = buf.len();
        for (p, r) in self.racks[k].iter_mut().zip(&fx.racks[k]) {
            let lane = split.lane(r.lane);
            if r.on && fx.lanes_on[k][lane] {
                p.process(&mut sp.lanes[lane][..n]);
            }
        }
        sp.join(buf);
    }

    fn source(&self, v: &Voice, s: ModSource) -> f32 {
        let m = self.members[v.channel as usize];
        match s {
            ModSource::Velocity => v.vel_mod,
            ModSource::Note => v.note_mod,
            ModSource::ModWheel => self.ctl.wheel,
            ModSource::Aftertouch => self.ctl.pressure.max(m.pressure),
            ModSource::PitchBend => (self.ctl.bend + m.bend / daw_core::expression::PITCH_RANGE).clamp(-1.0, 1.0),
            ModSource::Timbre => m.timbre,
            ModSource::Random => v.random,
            ModSource::Env(i) => v.envs.get(i as usize).map_or(0.0, |e| e.level),
            ModSource::Lfo(i) => match self.s.lfos.get(i as usize) {
                Some(l) if l.mode == LfoMode::Free || l.mono => self.free[i as usize].value,
                Some(_) => v.lfos[i as usize].value,
                None => 0.0,
            },
            ModSource::Macro(i) => self.base.get(MACRO_START + i as usize).copied().unwrap_or(0.0),
            ModSource::Osc(_) | ModSource::Filter(_) | ModSource::Sub | ModSource::Noise => {
                let b = audio_buf(v, s);
                (b.iter().map(|x| x * x).sum::<f32>() / CTRL as f32).sqrt() * std::f32::consts::SQRT_2
            }
            ModSource::ActiveVoices => self.share,
            ModSource::Alternate(0) => (v.count % 2) as f32,
            ModSource::Alternate(_) => (v.count % 4) as f32 / 3.0,
            ModSource::Random2 => v.random2,
            ModSource::RandomSteps => (v.random3 * 8.0).floor().min(7.0) / 7.0,
            ModSource::ReleaseVelocity => v.release_velocity,
            ModSource::VoiceIndex => v.index,
            ModSource::VoiceMod(i) => v.voice_mods[(i as usize).min(1)],
            ModSource::MpeX => (m.bend / daw_core::expression::PITCH_RANGE).clamp(-1.0, 1.0),
            ModSource::MpeY => m.timbre,
            ModSource::MpeZ => m.pressure,
            ModSource::PolyPressure => v.pressure,
            ModSource::Fixed => 1.0,
        }
    }

    /// What a link's second source scales it by.
    fn aux_value(&self, v: &Voice, r: &Route) -> f32 {
        let Some(aux) = r.aux else { return 1.0 };
        let mut y = self.source(v, aux);
        if r.aux_invert {
            y = 1.0 - y;
        }
        if r.aux_curve != 0.0 {
            y = y.signum() * curve(y.abs(), r.aux_curve);
        }
        y
    }

    /// What link `r` adds, in its target's range from 0 to 1, for voice `v`.
    fn route_value(&self, v: &Voice, r: &Route) -> f32 {
        let mut x = self.source(v, r.source);
        let bipolar = r.source.bipolar();
        match &r.shape {
            Some(shape) if bipolar => x = Route::shaped(shape, (x + 1.0) * 0.5) * 2.0 - 1.0,
            Some(shape) => x = Route::shaped(shape, x),
            None if r.curve != 0.0 => x = x.signum() * curve(x.abs(), r.curve),
            None => {}
        }
        if !bipolar && r.bipolar {
            x = 2.0 * x - 1.0;
        }
        r.amount * r.scale * x * self.aux_value(v, r)
    }

    /// The audio routes' offset to parameter `target` at each frame, in its normalized units.
    fn audio_offsets(&self, v: &Voice, target: usize, n: usize) -> Option<[f32; CTRL]> {
        let mut out: Option<[f32; CTRL]> = None;
        for r in self.audio_routes.iter().filter(|r| r.target as usize == target) {
            let src = audio_buf(v, r.source);
            let scale = r.amount * r.scale * self.aux_value(v, r);
            let o = out.get_or_insert([0.0; CTRL]);
            for i in 0..n {
                let x = src[i];
                o[i] += scale * if r.curve != 0.0 { x.signum() * curve(x.abs().min(1.0), r.curve) } else { x };
            }
        }
        out
    }

    /// Move the rack effects' linked settings, by the newest voice's sources.
    fn modulate_racks(&mut self) {
        if self.rack_routes.is_empty() {
            return;
        }
        self.rack_tick = (self.rack_tick + 1) % 4;
        if self.rack_tick != 1 {
            return;
        }
        let newest = (0..self.voices.len()).filter(|&i| self.voices[i].active()).max_by_key(|&i| self.voices[i].age).unwrap_or(0);
        for k in 0..3 {
            for i in 0..self.racks[k].len() {
                let Some(base) = self.s.effects.racks[k].get(i).map(|r| r.fx) else { continue };
                let mut b = base;
                let mut touched = false;
                for r in &self.rack_routes {
                    if let Some((_, _, p)) = rack_param(r.target).filter(|t| t.0 == k && t.1 == i) {
                        let Some(param) = b.params().get(p).copied() else { continue };
                        let now = param.normalize(b.get(p).unwrap_or(param.default));
                        b.set(p, param.denormalize((now + self.route_value(&self.voices[newest], r)).clamp(0.0, 1.0)));
                        touched = true;
                    }
                }
                if touched {
                    self.racks[k][i].configure(&b);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn voice_block(&mut self, v: &mut Voice, outs: &mut [Vec<f32>; 4], off: usize, n: usize, h: f32, global: f32) {
        let vc = &self.s.voice_control;
        let beat = 60.0 / self.bpm;
        for (e, run) in v.envs.iter_mut().enumerate() {
            let env = &self.s.envs[e];
            let mut t = [0.0f32; ENV_PARAMS];
            t.copy_from_slice(&v.vals[ENV_START + e * ENV_PARAMS..][..ENV_PARAMS]);
            let k = vc.env_scale.max(0.0) * (v.strays[3] * vc.env).exp2() * if env.bpm { beat } else { 1.0 };
            for i in [0, 1, 2, 4] {
                t[i] *= k;
            }
            run.tick(env, &t, h);
        }
        for k in 0..self.s.lfos.len().min(LFOS) {
            let l = &self.s.lfos[k];
            if l.mode != LfoMode::Free && !l.mono {
                let a = self.lfo_args(k, &v.vals);
                v.lfos[k].tick(l, &a, h, v.held || v.sustained);
            }
        }
        let params = Synthesizer::params();
        v.vals = self.base;
        let mut acc = [0.0f32; PARAM_COUNT];
        for (i, r) in self.routes.iter().enumerate() {
            let mut x = self.route_value(v, r);
            if i < SLEWS && r.slew.iter().any(|&t| t > 0.0) {
                let s = &mut v.slews[i];
                let t = r.slew[usize::from(x < *s)];
                *s = if t > 0.0 { *s + (x - *s) * (1.0 - (-h / t).exp()) } else { x };
                x = *s;
            }
            acc[r.target as usize] += x;
        }
        for r in &self.routes {
            let t = r.target as usize;
            v.vals[t] = params[t].denormalize(self.base_n[t] + acc[t]);
        }
        let vc = &self.s.voice_control;
        if vc.cutoff > 0.0 {
            for k in 0..FILTERS {
                let i = FILTER_START + k * FILTER_PARAMS + FILTER_CUTOFF;
                v.vals[i] = (v.vals[i] * (v.strays[2] * vc.cutoff * 2.0).exp2()).clamp(params[i].min, params[i].max);
            }
        }
        for (o, osc) in self.s.oscs.iter() {
            if let Some(p) = osc.xy_target.param().filter(|_| osc.manual && matches!(osc.mode, OscMode::Granular | OscMode::Spectral)) {
                let b = OSC_START + o * OSC_PARAMS;
                v.vals[b + p] = params[b + p].denormalize(v.vals[b + OSC_XY]);
            }
        }
        if self.s.glide > 0.0 && v.glide_p < 1.0 {
            v.glide_p = (v.glide_p + h / (v.vals[GLIDE] * v.glide_scale).max(1e-3)).min(1.0);
        }
        let m = self.members[v.channel as usize];
        let bend = self.ctl.bend * self.s.voicing.bend_range + m.bend;
        let glided = self.s.tuning.pitch(v.pitch_now()) + v.strays[1] * self.s.voice_control.detune / 100.0;
        let vals = v.vals;
        let p = (v.strays[0] * self.s.voice_control.pan).clamp(-1.0, 1.0);
        let spread = [(1.0 - p).min(1.0), (1.0 + p).min(1.0)];

        let vs = self.s.voicing.velocity.clamp(0.0, 1.0);
        let flat_to = (1.0 - vs + vs * v.velocity * v.velocity) * daw_core::mix::db_to_gain(vals[GAIN]) * global * 0.5;
        let env_to = v.envs[0].level * flat_to;
        let (de, df) = ((env_to - v.amp) / n as f32, (flat_to - v.flat) / n as f32);
        let (mut env, mut flat) = ([0.0; CTRL], [0.0; CTRL]);
        for i in 0..n {
            v.amp += de;
            v.flat += df;
            env[i] = v.amp;
            flat[i] = v.flat;
        }

        let gates = Gates::new(&self.s, &vals);
        let mut ch: Chans = [[[0.0; 2]; CTRL]; 6];
        self.render_sub(v, &mut ch, n, &vals, glided + bend, &env, &flat, &gates);
        self.render_noise(v, &mut ch, n, &vals, glided, &env, &flat, &gates);
        for o in 0..OSCS {
            if self.s.oscs.has(o) {
                self.render_osc(v, o, &mut ch, n, &vals, glided, bend, h, &env, &flat, &gates);
            }
        }
        self.run_filters(v, &mut ch, n, &vals, glided + bend, &env, &flat, &gates);
        for (k, c) in [MAIN, DIRECT, BUS1, BUS1 + 1].into_iter().enumerate() {
            let out = &mut outs[k];
            for (i, x) in ch[c][..n].iter().enumerate() {
                out[2 * (off + i)] += soft(x[0] * 0.5) * 2.0 * spread[0];
                out[2 * (off + i) + 1] += soft(x[1] * 0.5) * 2.0 * spread[1];
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sub(&mut self, v: &mut Voice, ch: &mut Chans, n: usize, vals: &[f32; PARAM_COUNT], pitch: f32, env: &Ramp, flat: &Ramp, gates: &Gates) {
        let sub = self.s.sub;
        if !sub.on {
            v.sub_buf = [0.0; CTRL];
            return;
        }
        let dt = hz(pitch + sub.octave as f32 * 12.0 + vals[SUB_START + SUB_COARSE]) / self.rate;
        let g = self.s.pan_law.gains(vals[SUB_START + SUB_PAN]);
        let level = vals[SUB_START + SUB_LEVEL];
        let mut x: Stereo = [[0.0; 2]; CTRL];
        for (i, f) in x.iter_mut().enumerate().take(n) {
            let s = sub_wave(sub.shape, v.sub_phase, dt);
            v.sub_buf[i] = s;
            *f = [s * level * g[0], s * level * g[1]];
            v.sub_phase = (v.sub_phase + dt).fract();
        }
        let e = if sub.env || sub.out == Out::Filter { env } else { flat };
        route(ch, &x, n, sub.out, vals[SUB_START + SUB_BALANCE], [vals[SUB_START + SUB_BUS1], vals[SUB_START + SUB_BUS2]], e, &gates.chans(SUB_STRIP));
        if gates.heard(SUB_STRIP) {
            meter_add(&mut self.meter_acc[SUB_STRIP], &x, n, e);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_noise(&mut self, v: &mut Voice, ch: &mut Chans, n: usize, vals: &[f32; PARAM_COUNT], glided: f32, env: &Ramp, flat: &Ramp, gates: &Gates) {
        let nz = self.s.noise;
        if !nz.on {
            v.noise_buf = [0.0; CTRL];
            return;
        }
        let b = NOISE_START;
        let rate = self.rate;
        let stereo = vals[b + NOISE_STEREO].clamp(0.0, 1.0);
        let mut x: Stereo = [[0.0; 2]; CTRL];
        let st = &mut v.noise;
        if let Some(a) = self.noise_audio.as_deref() {
            let len = a.len() as f64;
            if !st.begun {
                st.begun = true;
                let begin = vals[b + NOISE_BEGIN].clamp(0.0, 1.0);
                st.head = ((begin + random(&mut self.seed) * vals[b + NOISE_RANDOM] * (1.0 - begin)) as f64 * len).min(len - 1.0);
            }
            let key = if nz.keytrack { (glided - 60.0) / 12.0 } else { 0.0 };
            let step = (((vals[b + NOISE_PITCH] - 0.5) * 8.0 + vals[b + NOISE_FINE] / 1200.0 + key).exp2() * a.rate / rate) as f64;
            for f in x.iter_mut().take(n) {
                if st.head < 0.0 {
                    break;
                }
                let y = a.at(st.head);
                let (m, s) = ((y[0] + y[1]) * 0.5, (y[0] - y[1]) * 0.5 * stereo);
                *f = [m + s, m - s];
                st.head += step;
                if st.head >= len {
                    st.head = if nz.one_shot { -1.0 } else { st.head - len };
                }
            }
        } else {
            for f in x.iter_mut().take(n) {
                let w0 = random(&mut self.seed) * 2.0 - 1.0;
                let w1 = w0 + (random(&mut self.seed) * 2.0 - 1.0 - w0) * stereo;
                *f = [color_noise(nz.color, &mut st.color[0], w0), color_noise(nz.color, &mut st.color[1], w1)];
            }
        }
        let tilt = vals[b + NOISE_FILTER];
        if tilt.abs() > 1e-3 {
            let g = pole_coef(if tilt < 0.0 { 20_000.0 * (tilt * 10.0).exp2() } else { 20.0 * (tilt * 10.0).exp2() }, rate);
            for f in x.iter_mut().take(n) {
                for c in 0..2 {
                    let lp = pole(&mut st.tilt[c], f[c], g);
                    f[c] = if tilt < 0.0 { lp } else { f[c] - lp };
                }
            }
        }
        let g = self.s.pan_law.gains(vals[b + NOISE_PAN]);
        let level = vals[b + NOISE_LEVEL];
        for (i, f) in x.iter_mut().enumerate().take(n) {
            v.noise_buf[i] = 0.5 * (f[0] + f[1]);
            *f = [f[0] * level * g[0], f[1] * level * g[1]];
        }
        let e = if nz.env || nz.out == Out::Filter { env } else { flat };
        route(ch, &x, n, nz.out, vals[b + NOISE_BALANCE], [vals[b + NOISE_BUS1], vals[b + NOISE_BUS2]], e, &gates.chans(NOISE_STRIP));
        if gates.heard(NOISE_STRIP) {
            meter_add(&mut self.meter_acc[NOISE_STRIP], &x, n, e);
        }
    }

    /// Oscillator `o`'s note before unison: its key, tuned by its pitch mode.
    fn osc_note(&self, o: usize, key: f32, vals: &[f32; PARAM_COUNT]) -> f32 {
        let plain = |o: usize| {
            let b = OSC_START + o * OSC_PARAMS;
            self.s.oscs[o].octave as f32 * 12.0 + vals[b + OSC_COARSE] + vals[b + OSC_FINE] / 100.0
        };
        let osc = &self.s.oscs[o];
        let b = OSC_START + o * OSC_PARAMS;
        match osc.pitch_mode {
            PitchMode::Semitones => key + plain(o) + vals[b + OSC_SEMITONES],
            PitchMode::Harmonics => key + plain(o) + 12.0 * (osc.harmonic.max(1) as f32).log2(),
            PitchMode::Ratio => {
                let from = osc.ratio_of.map(usize::from).filter(|&s| s != o && self.s.oscs.has(s)).map_or(key, |s| key + plain(s) + vals[OSC_START + s * OSC_PARAMS + OSC_SEMITONES]);
                from + plain(o) + 12.0 * osc.ratio.clamp(0.0625, 16.0).log2()
            }
        }
    }

    /// How much the audio routes to an oscillator's tuning speed it up, each frame.
    fn pitch_offsets(&self, v: &Voice, b: usize, n: usize) -> Ramp {
        let params = Synthesizer::params();
        let mut bend = [1.0f32; CTRL];
        let parts = [(OSC_SEMITONES, 1.0), (OSC_FINE, 0.01), (OSC_COARSE, 1.0)].map(|(p, scale)| (self.audio_offsets(v, b + p, n), (params[b + p].max - params[b + p].min) * scale));
        if parts.iter().all(|p| p.0.is_none()) {
            return bend;
        }
        for (i, x) in bend.iter_mut().enumerate().take(n) {
            let st: f32 = parts.iter().map(|(o, span)| o.map_or(0.0, |x| x[i] * span)).sum();
            *x = (st / 12.0).clamp(-8.0, 8.0).exp2();
        }
        bend
    }

    #[allow(clippy::too_many_arguments)]
    fn render_osc(&mut self, v: &mut Voice, o: usize, ch: &mut Chans, n: usize, vals: &[f32; PARAM_COUNT], glided: f32, bend: f32, h: f32, env: &Ramp, flat: &Ramp, gates: &Gates) {
        let osc = self.s.oscs[o];
        let rate = self.rate;
        let plays = osc.plays(v.pitch, (v.velocity * 127.0).round() as u8);
        if !osc.on || !(plays || osc.feeds_warps) {
            v.fm[o] = [0.0; CTRL];
            return;
        }
        let b = OSC_START + o * OSC_PARAMS;
        let key = if osc.track_pitch {
            osc.fold_pitch(glided)
        } else if osc.mode == OscMode::Wavetable {
            0.0
        } else {
            60.0
        };
        let note = self.osc_note(o, key, vals) + if osc.track_bend { bend } else { 0.0 };
        let bends = self.pitch_offsets(v, b, n);
        let u = Unison::new(&osc, vals, b, if plays { vals[b + OSC_LEVEL] } else { 0.0 }, &v.unit_rand[o], self.s.pan_law);
        let w = Warps { kinds: osc.warps, fm: osc.fm_kinds, srcs: osc.warp_sources.map(|s| warp_buf(v, s)), own: osc.warp_sources.map(|s| s == WarpSource::Own), remap: &self.s.oscs.remaps[o] };
        let dt0 = hz(note) / rate;
        let (pitch, velocity, released) = (v.pitch, v.velocity, !v.held && !v.sustained);
        let run = &mut v.runs[o];
        let phases = &mut v.phases[o];
        let mut st: Stereo = [[0.0; 2]; CTRL];
        let mut mono = [0.0f32; CTRL];
        let mut own_env = None;
        let seed = &mut self.seed;
        let len_of = |a: &SourceAudio| a.len() as f64;
        match (osc.mode, self.audio[o].as_deref()) {
            (OscMode::Wavetable, _) => {
                let sync = (0..2).map(|k| if matches!(w.kinds[k], Warp::Sync | Warp::WindowSync) { 1.0 + vals[b + OSC_WARP + k] * 15.0 } else { 1.0 }).fold(1.0, f32::max);
                let table = &self.tables[o];
                let top = u.ratio[..u.n].iter().copied().fold(1.0, f32::max);
                let li = table.level(dt0 * top * sync);
                let pos: [f32; UNISON] = std::array::from_fn(|j| (vals[b + OSC_POSITION] + u.lin[j] * vals[b + OSC_SPREAD_POSITION] * 0.5).clamp(0.0, 1.0));
                let odd = w.kinds.contains(&Warp::OddEven);
                for i in 0..n {
                    let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                    for j in 0..u.n {
                        let t0 = phases[j];
                        let sx = w.sources(i, run.own[j]);
                        let t = w.bend(u.amt[j], t0, sx);
                        let mut x = table.read_at(li, pos[j], t, osc.smooth);
                        let half = if odd { table.read_at(li, pos[j], (t + 0.5).fract(), osc.smooth) } else { 0.0 };
                        for k in 0..2 {
                            x = if w.kinds[k] == Warp::OddEven { warp::odd_even(u.amt[j][k], x, half) } else { warp::out(w.kinds[k], u.amt[j][k], t0, x, sx[k], &mut run.poles[j][k][0], rate) };
                        }
                        run.own[j] = x;
                        m += x * u.weights[j];
                        l += x * u.gains[j][0];
                        r += x * u.gains[j][1];
                        phases[j] = (t0 + dt0 * u.ratio[j] * bends[i] * w.fm(u.amt[j], sx)).rem_euclid(1.0);
                    }
                    mono[i] = m;
                    st[i] = [l, r];
                }
            }
            (OscMode::Multisample, _) => {
                if let Some(z) = run.zone.and_then(|k| self.zones[o].get(k)) {
                    let a = &z.audio;
                    let len = len_of(a);
                    let (ls, le) = match z.region.loop_frames {
                        Some([x, y]) if z.region.looped => (x as f64, (y as f64).min(len)),
                        _ => (0.0, len),
                    };
                    let bounds = Bounds { start: 0.0, end: len, ls, le: le.max(ls + 1.0), mode: if z.region.looped { LoopMode::Forward } else { LoopMode::Off }, fade: 0.0 };
                    if !run.begun {
                        run.begun = true;
                        begin_heads(run, &u, vals, b, 0.0, len, false, seed);
                    }
                    let speed = (hz(note) / hz(z.region.root as f32 - z.region.tune / 100.0) * a.rate / rate) as f64;
                    let gain = daw_core::mix::db_to_gain(z.region.gain_db) * (1.0 - osc.velocity_track + osc.velocity_track * velocity);
                    play_sample(run, phases, a, &bounds, !(released && osc.exit_loop), speed, gain, dt0, &u, &w, &bends, n, rate, &mut st, &mut mono);
                }
                if let Some(se) = osc.sample_env {
                    run.delay += h;
                    let e = &se.env;
                    let level = if run.delay < se.delay { 0.0 } else { run.env.tick(e, &[e.attack, e.hold, e.decay, e.sustain, e.release], h) };
                    own_env = Some(flat.map(|f| f * level));
                }
            }
            (_, None) => {}
            (OscMode::Sample, Some(a)) => {
                let len = len_of(a);
                if !run.begun {
                    run.begun = true;
                    let (mut start, mut end) = (vals[b + OSC_POSITION] as f64 * len, (vals[b + OSC_END] as f64 * len).max(1.0));
                    let sl = &self.slices[o];
                    run.native = osc.slice_mode != SliceMode::Off && !sl.is_empty();
                    if run.native {
                        let count = sl.len() as i32;
                        let at = ((pitch as i32 - osc.slice_root as i32) + (vals[b + OSC_SLICE] * count as f32).round() as i32).rem_euclid(count) as usize;
                        start = sl[at];
                        if osc.slice_play == SlicePlay::Single {
                            end = sl.get(at + 1).copied().unwrap_or(len);
                        }
                    }
                    if end < start {
                        std::mem::swap(&mut start, &mut end);
                    }
                    run.bounds = [start, end];
                    begin_heads(run, &u, vals, b, start, end, osc.scan_reverse, seed);
                }
                let [start, end] = run.bounds;
                let room = (end - start).max(1.0);
                let at = |p: usize| vals[b + p] as f64 * if osc.relative_loop { room } else { len } + if osc.relative_loop { start } else { 0.0 };
                let (mut ls, mut le, mut mode) = (at(OSC_LOOP_START), at(OSC_LOOP_END), osc.loop_mode);
                if le < ls {
                    std::mem::swap(&mut ls, &mut le);
                    mode = match mode {
                        LoopMode::Forward => LoopMode::Reverse,
                        LoopMode::Reverse => LoopMode::Forward,
                        m => m,
                    };
                }
                let le = le.max(ls + 1.0);
                let bounds = Bounds { start, end, ls, le, mode, fade: vals[b + OSC_CROSSFADE] as f64 * (le - ls) };
                let looping = !(released && (osc.exit_loop || mode == LoopMode::Tailed));
                let speed = match osc.length_beats.filter(|&beats| beats > 0.0 && !run.native) {
                    Some(beats) => room / (beats as f64 * 60.0 / self.bpm as f64 * rate as f64),
                    None if run.native => (a.rate / rate) as f64,
                    None => (hz(note) / hz(osc.root as f32) * a.rate / rate) as f64,
                };
                play_sample(run, phases, a, &bounds, looping, speed, 1.0, dt0, &u, &w, &bends, n, rate, &mut st, &mut mono);
            }
            (OscMode::Granular, Some(a)) => {
                let len = len_of(a);
                let beat = 60.0 / self.bpm * rate;
                let base_len = match osc.length_mode {
                    LengthMode::Sync => osc.grain_beats * beat,
                    _ => vals[b + OSC_GRAIN] * 0.001 * rate,
                };
                let density = vals[b + OSC_DENSITY].max(1.0);
                let interval = match osc.density_mode {
                    DensityMode::Grains => base_len / density,
                    DensityMode::Free => rate / density,
                    DensityMode::Sync => osc.density_beats * beat,
                }
                .max(1.0);
                let glen = if osc.length_mode == LengthMode::Percent { osc.grain_percent * interval } else { base_len }.max(16.0);
                if !osc.manual {
                    run.scan = (run.scan + (scan_rate(&osc, vals[b + OSC_SCAN], self.bpm, note) * n as f32 * a.rate / rate) as f64).rem_euclid(len.max(1.0));
                }
                let (ls, le) = (vals[b + OSC_LOOP_START] as f64 * len, vals[b + OSC_LOOP_END] as f64 * len);
                let (ls, le) = (ls.min(le), ls.max(le));
                let overlap = (glen / interval).max(1.0) * u.n as f32;
                let g = GrainSpec {
                    pos: vals[b + OSC_POSITION] as f64 * len + run.scan,
                    len,
                    step: (hz(note) / hz(osc.root as f32) * a.rate / rate) as f64,
                    glen,
                    gain: 1.0 / overlap.sqrt(),
                    law: self.s.pan_law,
                };
                let cap = (osc.max_grains as usize).clamp(1, GRAINS);
                let mut live = run.grains.iter().filter(|g| g.on).count();
                if !run.begun {
                    run.begun = true;
                    for j in 0..u.n {
                        let f = j as f32 / u.n as f32;
                        run.spawns[j] = interval
                            * match osc.spawn {
                                Spawn::Together => 0.0,
                                Spawn::Even => f,
                                Spawn::Exp => f * f,
                                Spawn::Random => random(seed),
                            };
                        let mut age = interval;
                        while osc.jump_start && age < glen && live < cap {
                            if let Some(slot) = run.grains.iter_mut().find(|g| !g.on) {
                                *slot = g.make(&osc, vals, b, &u, j, age, seed);
                                live += 1;
                            }
                            age += interval;
                        }
                    }
                }
                let looped = osc.loop_grains && le - ls > 1.0;
                for i in 0..n {
                    for j in 0..u.n {
                        run.spawns[j] -= 1.0;
                        if run.spawns[j] <= 0.0 {
                            run.spawns[j] += interval;
                            if live < cap
                                && let Some(slot) = run.grains.iter_mut().find(|g| !g.on)
                            {
                                *slot = g.make(&osc, vals, b, &u, j, 0.0, seed);
                                live += 1;
                            }
                        }
                    }
                    let sx = w.sources(i, 0.0);
                    let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                    for gr in run.grains.iter_mut().filter(|g| g.on) {
                        let t = gr.age / gr.len;
                        let win = osc.window.shaped(t, gr.window, gr.skew);
                        let x = w.shape(gr.warps, t, a.at(gr.pos), sx, &mut [[0.0; 2]; 2], rate);
                        l += x[0] * win * gr.pan[0];
                        r += x[1] * win * gr.pan[1];
                        m += 0.5 * (x[0] + x[1]) * win * g.gain;
                        gr.pos += gr.step;
                        if looped && (gr.pos >= le || gr.pos < ls) {
                            gr.pos = ls + (gr.pos - ls).rem_euclid(le - ls);
                        }
                        gr.age += 1.0;
                        if gr.age >= gr.len {
                            gr.on = false;
                            live -= 1;
                        }
                    }
                    mono[i] = m;
                    st[i] = [l, r];
                }
            }
            (OscMode::Spectral, Some(a)) => {
                if let Some(sp) = self.spectra[o].as_deref() {
                    run.frame += scan_rate(&osc, vals[b + OSC_SCAN], self.bpm, note) * n as f32 * a.rate / rate / audio::HOP as f32;
                    let (lo, hi) = (vals[b + OSC_LOW], vals[b + OSC_HIGH]);
                    let at = vals[b + OSC_POSITION] * (sp.count - 1) as f32 + run.frame;
                    let cut = Cut {
                        frame: at,
                        f0: hz(note),
                        shift: vals[b + OSC_SHIFT],
                        lo,
                        hi,
                        top: rate * 0.45,
                        cuts: !osc.post_warp,
                        smooth: osc.cut_smooth,
                        mask_cut: vals[b + OSC_SPEC_CUT],
                        mask_mix: vals[b + OSC_SPEC_MIX],
                        lock: osc.phase_lock,
                    };
                    let post = osc.post_warp.then(|| (pole_coef(lo, rate), pole_coef(hi, rate), if osc.cut_smooth { 2 } else { 4 }));
                    for i in 0..n {
                        if run.hop >= SPEC_HOP {
                            run.hop = 0;
                            let [old, new] = &mut run.cycles;
                            old.copy_from_slice(new);
                            self.spec.cycle(sp, &cut, &self.s.oscs.masks[o], seed, new);
                            if osc.transients {
                                run.lift = (run.lift + (sp.level(at) - sp.level(at - 1.0)).max(0.0) * 2.0).min(1.0);
                            }
                        }
                        let t = run.hop as f32 / SPEC_HOP as f32;
                        run.hop += 1;
                        let raw = if run.lift > 1e-4 {
                            run.lift *= 0.9995;
                            let y = a.at(at as f64 * audio::HOP as f64 + run.hop as f64 * (a.rate / rate) as f64);
                            0.5 * (y[0] + y[1]) * run.lift
                        } else {
                            0.0
                        };
                        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                        for j in 0..u.n {
                            let t0 = phases[j];
                            let sx = w.sources(i, run.own[j]);
                            let p = w.bend(u.amt[j], t0, sx);
                            let x0 = read_cycle(&run.cycles[0], p);
                            let x = x0 + (read_cycle(&run.cycles[1], p) - x0) * t + raw;
                            let x = w.shape(u.amt[j], t0, [x; 2], sx, &mut run.poles[j], rate)[0];
                            run.own[j] = x;
                            m += x * u.weights[j];
                            l += x * u.gains[j][0];
                            r += x * u.gains[j][1];
                            phases[j] = (t0 + dt0 * u.ratio[j] * bends[i] * w.fm(u.amt[j], sx)).rem_euclid(1.0);
                        }
                        if let Some((glo, ghi, poles)) = post {
                            l = band(&mut run.cuts[0], l, glo, ghi, poles);
                            r = band(&mut run.cuts[1], r, glo, ghi, poles);
                        }
                        mono[i] = m;
                        st[i] = [l, r];
                    }
                }
            }
        }
        v.fm[o] = mono;
        self.memory[o] = v.phases[o];
        let e = match &own_env {
            Some(e) => e,
            None if osc.env || osc.out == Out::Filter => env,
            None => flat,
        };
        route(ch, &st, n, osc.out, vals[b + OSC_BALANCE], [vals[b + OSC_BUS1], vals[b + OSC_BUS2]], e, &gates.chans(o));
        if gates.heard(o) {
            meter_add(&mut self.meter_acc[o], &st, n, e);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_filters(&mut self, v: &mut Voice, ch: &mut Chans, n: usize, vals: &[f32; PARAM_COUNT], pitch: f32, env: &Ramp, flat: &Ramp, gates: &Gates) {
        let fx = &self.s.effects;
        let order = if fx.b_first() { [1, 0] } else { [0, 1] };
        for k in order {
            let b = FILTER_START + k * FILTER_PARAMS;
            let f = &self.s.filters[k];
            if f.on {
                let swept = self.audio_offsets(v, b + FILTER_CUTOFF, n);
                let rate = self.rate;
                let tune = |by: f32| {
                    let fc = vals[b + FILTER_CUTOFF] * ((pitch - 60.0) / 12.0 * vals[b + FILTER_KEY]).exp2() * by;
                    Tuned::with(f, fc, vals[b + FILTER_RESONANCE], vals[b + FILTER_DRIVE], vals[b + FILTER_MIX], vals[b + FILTER_PAN], vals[b + FILTER_VAR], vals[b + FILTER_LEVEL], rate)
                };
                filter_run(&mut v.filters[k], &mut ch[TO_A + k][..n], swept.as_ref(), tune);
            }
            keep(&mut v.filt[k], &ch[TO_A + k][..n]);
            let x = ch[TO_A + k];
            let e = if fx.filter_env[k] { env } else { flat };
            let g = gates.chans(FILTER_STRIP + k);
            match fx.filter_out(k) {
                FilterOut::Main => add(&mut ch[MAIN], &x, n, g[MAIN], Some(e)),
                FilterOut::Direct => add(&mut ch[DIRECT], &x, n, g[DIRECT], Some(e)),
                FilterOut::Next => add(&mut ch[TO_B - k], &x, n, g[TO_B - k], None),
                FilterOut::None => {}
            }
            add(&mut ch[BUS1], &x, n, vals[b + FILTER_BUS1] * g[BUS1], Some(e));
            add(&mut ch[BUS1 + 1], &x, n, vals[b + FILTER_BUS2] * g[BUS1 + 1], Some(e));
            if gates.heard(FILTER_STRIP + k) {
                meter_add(&mut self.meter_acc[FILTER_STRIP + k], &x, n, e);
            }
        }
    }
}

/// An oscillator's unison voices for a block: where each sits, its pitch, level and warps.
struct Unison {
    n: usize,
    lin: [f32; UNISON],
    ratio: [f32; UNISON],
    gains: [[f32; 2]; UNISON],
    weights: [f32; UNISON],
    amt: [[f32; 2]; UNISON],
}

impl Unison {
    fn new(osc: &Osc, vals: &[f32; PARAM_COUNT], b: usize, level: f32, rand: &[f32; UNISON], law: daw_core::strip::PanLaw) -> Unison {
        let n = (osc.unison as usize).clamp(1, UNISON);
        let mut u = Unison { n, lin: [0.0; UNISON], ratio: [1.0; UNISON], gains: [[0.0; 2]; UNISON], weights: [0.0; UNISON], amt: [[0.0; 2]; UNISON] };
        let (pan, detune, blend, width) = (vals[b + OSC_PAN], vals[b + OSC_DETUNE], vals[b + OSC_BLEND], vals[b + OSC_WIDTH]);
        let mut norm = 0.0;
        for j in 0..n {
            u.lin[j] = if n == 1 { 0.0 } else { 2.0 * j as f32 / (n - 1) as f32 - 1.0 };
            let semis = unison_spread(osc.unison_mode, j, n, rand[j]) * detune * osc.range + osc.stack.offset(j, n);
            u.ratio[j] = (semis / 12.0).exp2();
            let w = unison_weight(blend, j, n);
            u.weights[j] = w;
            norm += w * w;
            let g = law.gains(pan + u.lin[j] * width);
            u.gains[j] = [g[0] * w * level, g[1] * w * level];
            for k in 0..2 {
                u.amt[j][k] = (vals[b + OSC_WARP + k] + u.lin[j] * vals[b + OSC_SPREAD_WARP + k] * 0.5).clamp(0.0, 1.0);
            }
        }
        let norm = 1.0 / norm.max(1e-6).sqrt();
        for j in 0..n {
            u.weights[j] *= norm;
            u.gains[j][0] *= norm;
            u.gains[j][1] *= norm;
        }
        u
    }
}

/// An oscillator's two warps with the sounds they read this block.
struct Warps<'a> {
    kinds: [Warp; 2],
    fm: [FmKind; 2],
    srcs: [[f32; CTRL]; 2],
    own: [bool; 2],
    remap: &'a Curve,
}

impl Warps<'_> {
    #[inline]
    fn sources(&self, i: usize, own: f32) -> [f32; 2] {
        [if self.own[0] { own } else { self.srcs[0][i] }, if self.own[1] { own } else { self.srcs[1][i] }]
    }

    /// Where point `t` reads from once the phase warps have bent it.
    #[inline]
    fn bend(&self, amt: [f32; 2], t: f32, sx: [f32; 2]) -> f32 {
        let mut p = t;
        for k in 0..2 {
            if self.kinds[k].bends_phase() {
                p = warp::phase(self.kinds[k], amt[k], p, sx[k], self.remap);
            }
        }
        p
    }

    /// How much the FM warps speed the cycle up.
    #[inline]
    fn fm(&self, amt: [f32; 2], sx: [f32; 2]) -> f32 {
        let mut f = 1.0;
        for k in 0..2 {
            if self.kinds[k] == Warp::Fm {
                f *= warp::fm(self.fm[k], amt[k], sx[k]);
            }
        }
        f
    }

    /// A stereo frame through the shaping warps.
    #[inline]
    fn shape(&self, amt: [f32; 2], t: f32, mut x: [f32; 2], sx: [f32; 2], poles: &mut [[f32; 2]; 2], rate: f32) -> [f32; 2] {
        for k in 0..2 {
            if self.kinds[k] != Warp::Off && !self.kinds[k].bends_phase() {
                for c in 0..2 {
                    x[c] = warp::out(self.kinds[k], amt[k], t, x[c], sx[k], &mut poles[k][c], rate);
                }
            }
        }
        x
    }
}

fn warp_buf(v: &Voice, s: WarpSource) -> [f32; CTRL] {
    match s {
        WarpSource::Osc(k) => v.fm[(k as usize).min(OSCS - 1)],
        WarpSource::Sub => v.sub_buf,
        WarpSource::Noise => v.noise_buf,
        WarpSource::Filter(k) => v.filt[(k as usize).min(FILTERS - 1)],
        WarpSource::Own => [0.0; CTRL],
    }
}

/// How fast an audio oscillator's read point moves, in the file's own time.
fn scan_rate(osc: &Osc, scan: f32, bpm: f32, note: f32) -> f32 {
    let mut s = scan * osc.scan_range.reach();
    if osc.scan_tempo {
        s *= bpm / 120.0;
    }
    if osc.scan_key {
        s *= hz(note) / hz(osc.root as f32);
    }
    if osc.scan_reverse { -s } else { s }
}

/// Set each unison voice's read head for a new note between `start` and `end`: a random start
/// for the note, a random one for each voice and a fixed spread between them.
#[allow(clippy::too_many_arguments)]
fn begin_heads(run: &mut OscRun, u: &Unison, vals: &[f32; PARAM_COUNT], b: usize, start: f64, end: f64, reverse: bool, seed: &mut u32) {
    let room = (end - start).max(1.0);
    let note = random(seed) as f64 * vals[b + OSC_RANDOM_START] as f64 * room;
    for j in 0..UNISON {
        let spread = vals[b + OSC_UNISON_SPAN] as f64 * j as f64 / u.n as f64 + random(seed) as f64 * vals[b + OSC_UNISON_START] as f64;
        let off = (note + spread * room) % room;
        run.heads[j] = if reverse { end - 1.0 - off } else { start + off };
        run.dirs[j] = if reverse { -1.0 } else { 1.0 };
    }
}

/// Play a sample through each unison voice into `st` and `mono`.
#[allow(clippy::too_many_arguments)]
fn play_sample(run: &mut OscRun, phases: &mut [f32; UNISON], a: &SourceAudio, bounds: &Bounds, looping: bool, speed: f64, gain: f32, dt0: f32, u: &Unison, w: &Warps, bends: &Ramp, n: usize, rate: f32, st: &mut Stereo, mono: &mut Ramp) {
    let warped = w.kinds.iter().any(|k| k.bends_phase());
    for i in 0..n {
        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
        for j in 0..u.n {
            let head = run.heads[j];
            if head < 0.0 {
                continue;
            }
            let sx = w.sources(i, run.own[j]);
            let cycle = dt0 * u.ratio[j] * bends[i];
            let step = speed * (u.ratio[j] * bends[i]) as f64;
            let t0 = phases[j];
            let read = if warped { head + (w.bend(u.amt[j], t0, sx) - t0) as f64 * step / cycle.max(1e-9) as f64 * run.dirs[j] } else { head };
            let x = w.shape(u.amt[j], t0, bounds.read(a, read, run.dirs[j], looping).map(|x| x * gain), sx, &mut run.poles[j], rate);
            run.own[j] = 0.5 * (x[0] + x[1]);
            m += run.own[j] * u.weights[j];
            l += x[0] * u.gains[j][0];
            r += x[1] * u.gains[j][1];
            run.heads[j] = bounds.step(head, &mut run.dirs[j], step * w.fm(u.amt[j], sx).abs() as f64, looping);
            phases[j] = (t0 + cycle).fract();
        }
        mono[i] = m;
        st[i] = [l, r];
    }
}

/// What every grain of a block shares.
struct GrainSpec {
    pos: f64,
    len: f64,
    step: f64,
    glen: f32,
    gain: f32,
    law: daw_core::strip::PanLaw,
}

impl GrainSpec {
    /// A new grain for unison voice `j`, already `age` frames old, strayed by the randoms.
    #[allow(clippy::too_many_arguments)]
    fn make(&self, osc: &Osc, vals: &[f32; PARAM_COUNT], b: usize, u: &Unison, j: usize, age: f32, seed: &mut u32) -> Grain {
        let mut r = || random(seed);
        let bi = |r: f32| r * 2.0 - 1.0;
        let dir = if osc.reverse_grains ^ (r() < vals[b + OSC_RAND_DIR]) { -1.0 } else { 1.0 };
        let pitch = bi(r()) * vals[b + OSC_GRAIN_PITCH];
        let len = (self.glen * (1.0 + bi(r()) * vals[b + OSC_RAND_LENGTH] * 0.9)).max(16.0);
        let pan = vals[b + OSC_PAN] + u.lin[j] * vals[b + OSC_WIDTH] + bi(r()) * vals[b + OSC_RAND_PAN];
        let level = vals[b + OSC_LEVEL] * (1.0 - vals[b + OSC_RAND_LEVEL] * r()) * self.gain * u.weights[j] * (u.n as f32).sqrt();
        let spread = vals[b + OSC_UNISON_SPAN] as f64 * j as f64 / u.n as f64 + r() as f64 * vals[b + OSC_UNISON_START] as f64;
        let step = self.step * (u.ratio[j] * (pitch / 12.0).exp2()) as f64 * dir;
        let pos = self.pos + ((r() as f64 - 0.5) * vals[b + OSC_SPRAY] as f64 * 0.5 + spread) * self.len + step * age as f64;
        let g = self.law.gains(pan);
        let window = vals[b + OSC_WINDOW_AMOUNT] * (1.0 - vals[b + OSC_RAND_WINDOW] * r());
        let skew = (vals[b + OSC_WINDOW_SKEW] + bi(r()) * vals[b + OSC_RAND_SKEW]).clamp(-1.0, 1.0);
        let warps = [0, 1].map(|k| (u.amt[j][k] + bi(r()) * vals[b + OSC_RAND_WARP + k]).clamp(0.0, 1.0));
        Grain { on: true, pos, step, age, len, pan: [g[0] * level, g[1] * level], window, skew, warps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audio for Osc A alone.
    fn first(a: Option<Arc<SourceAudio>>) -> [Option<Arc<SourceAudio>>; OSCS] {
        std::array::from_fn(|o| if o == 0 { a.clone() } else { None })
    }

    const RATE: f32 = 48_000.0;

    fn run(e: &mut SynthEngine, secs: f32) -> Vec<f32> {
        let mut out = vec![0.0; (secs * RATE) as usize * 2];
        e.render(&mut out);
        out
    }

    fn run_frames(e: &mut SynthEngine, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        e.render(&mut out);
        out
    }

    fn peak(b: &[f32]) -> f32 {
        b.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    fn crossings(b: &[f32]) -> usize {
        let l: Vec<f32> = b.chunks(2).map(|f| f[0]).collect();
        l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    #[test]
    fn a_note_sounds_at_its_pitch_then_fades_after_release() {
        let mut s = Synthesizer::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = 0.0;
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05);
        let c = crossings(&out[24_000..]);
        assert!((c as f32 - 440.0 * 0.25).abs() <= 2.0, "{c}");
        e.message([0x80, 69, 0]);
        let tail = run(&mut e, 1.0);
        assert_eq!(e.sounding(), 0);
        assert!(peak(&tail[tail.len() - 200..]) < 1e-6);
    }

    #[test]
    fn parts_reach_their_bus_and_its_rack_and_a_delay_rings_on_after_the_notes() {
        use daw_core::fx::{Builtin, Delay, Utility};
        let quiet = RackFx::new(Builtin::Utility(Utility { gain_db: -48.0, ..Utility::default() }));
        let level = |f: &dyn Fn(&mut Synthesizer)| {
            let mut s = Synthesizer::default();
            f(&mut s);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            peak(&run(&mut e, 0.3)[4800..])
        };
        let to_bus = |s: &mut Synthesizer| {
            s.oscs[0].out = Out::None;
            s.oscs[0].bus[0] = 1.0;
        };
        let loud = level(&|_| {});
        assert!(loud > 0.05, "{loud}");
        assert!(level(&|s| s.effects.racks[1].push(quiet)) > loud * 0.5, "nothing on bus 1 leaves the sound alone");
        assert!(level(&|s| {
            to_bus(s);
            s.effects.racks[1].push(quiet);
        }) < loud * 0.01, "bus 1's rack turns it down");
        assert!(level(&|s| {
            to_bus(s);
            s.effects.racks[0].push(quiet);
        }) < loud * 0.01, "and bus 1 feeds the main rack");
        assert!(level(&|s| {
            to_bus(s);
            s.effects.bus_outs[0] = BusOut::Direct;
            s.effects.racks[0].push(quiet);
        }) > loud * 0.3, "unless it goes direct");
        assert!(level(&|s| {
            s.oscs[0].out = Out::Direct;
            s.effects.racks[0].push(quiet);
        }) > loud * 0.3, "a direct source skips the filters and the main rack");
        assert!(level(&|s| s.effects.filter_outs[0] = FilterOut::None) < 1e-6, "a filter going nowhere is silent");
        assert!(level(&|s| s.effects.racks_on[0] = false) > 0.0);

        let mut s = Synthesizer::default();
        s.effects.racks[0].push(RackFx::new(Builtin::Delay(Delay { mix: 0.5, feedback: 0.6, ..Delay::default() })));
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        run(&mut e, 0.2);
        e.message([0x80, 60, 0]);
        let tail = run(&mut e, 1.5);
        assert_eq!(e.sounding(), 0);
        assert!(peak(&tail[RATE as usize * 2..]) > 0.01, "the echoes outlast the voices");
        let mut fresh = SynthEngine::new(&s, RATE);
        fresh.adopt(&mut e);
        assert!(peak(&run(&mut fresh, 0.05)) > 0.005, "and carry on through an edit");
    }

    #[test]
    fn the_chorus_flanger_and_phaser_each_run_in_a_rack() {
        use daw_core::fx::Builtin;
        let render = |kind: Option<&str>| {
            let mut s = Synthesizer::default();
            if let Some(kind) = kind {
                s.effects.racks[0].push(RackFx::new(Builtin::new(kind).unwrap()));
            }
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            run(&mut e, 0.5)
        };
        let dry = render(None);
        for kind in ["Chorus", "Flanger", "Phaser"] {
            let out = render(Some(kind));
            assert!(out.iter().all(|v| v.is_finite()) && peak(&out[4800..]) > 0.05, "{kind} sounds");
            let moved: f32 = out.iter().zip(&dry).map(|(a, b)| (a - b).abs()).sum::<f32>() / out.len() as f32;
            assert!(moved > 1e-3, "{kind} changes the sound: {moved}");
        }
    }

        #[test]
    fn the_arpeggiator_climbs_its_octaves_in_time_and_stops_or_latches() {
        let mut s = Synthesizer { arp: Arp { on: true, ..Arp::default() }, ..Synthesizer::default() };
        s.arp.slots[0] = ArpSlot { rate: 0.25, octaves: 2, gate: 0.5, ..ArpSlot::default() };
        let mut e = SynthEngine::new(&s, RATE);
        e.set_tempo(120.0);
        for p in [67, 60, 64] {
            e.message([0x90, p, 100]);
        }
        let step = (0.125 * RATE) as usize;
        let held = |e: &SynthEngine| e.voices.iter().filter(|v| v.active() && v.held).map(|v| v.pitch).collect::<Vec<_>>();
        let mut heard = Vec::new();
        for _ in 0..8 {
            run_frames(&mut e, 16);
            heard.extend(held(&e));
            run_frames(&mut e, step / 2);
            assert!(held(&e).is_empty(), "each note holds half its step");
            run_frames(&mut e, step - 16 - step / 2);
        }
        assert_eq!(heard, [60, 64, 67, 72, 76, 79, 60, 64]);
        for p in [67, 60, 64] {
            e.message([0x80, p, 0]);
        }
        run_frames(&mut e, step * 2);
        assert!(e.arp.playing.is_empty() && held(&e).is_empty(), "letting go stops it");

        s.arp.latch = true;
        s.arp.slots[0].mode = ArpMode::Chord;
        s.keyboard = Keyboard { scale: Scale::Major, ..Keyboard::default() };
        let mut e = SynthEngine::new(&s, RATE);
        e.set_tempo(120.0);
        e.message([0x90, 61, 100]);
        e.message([0x90, 66, 100]);
        e.message([0x80, 61, 0]);
        e.message([0x80, 66, 0]);
        run_frames(&mut e, 16);
        let mut chord = held(&e);
        chord.sort();
        assert_eq!(chord, [60, 65], "latched, held to C major, played together");
    }

    #[test]
    fn a_multisample_plays_the_region_for_each_note_and_velocity_at_its_pitch() {
        let tone = |hz: f32| Arc::new(SourceAudio { rate: RATE, frames: (0..48_000).map(|i| [(i as f32 * std::f32::consts::TAU * hz / RATE).sin(); 2]).collect() });
        let region = |root: u8, keys: [u8; 2], velocities: [u8; 2]| Region { path: "x.wav".into(), root, keys, velocities, tune: 0.0, gain_db: 0.0, looped: false, loop_frames: None };
        let mut s = Synthesizer::default();
        s.oscs[0].mode = OscMode::Multisample;
        s.oscs[0].position = 0.0;
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.set_zones(0, vec![(region(57, [0, 63], [1, 127]), tone(220.0)), (region(69, [64, 127], [1, 90]), tone(440.0)), (region(69, [64, 127], [91, 127]), tone(1000.0))]);
        let pitch_of = |e: &mut SynthEngine, note: u8, vel: u8| {
            e.release_all();
            run(e, 0.5);
            e.message([0x90, note, vel]);
            crossings(&run(e, 0.5)[24_000..]) as f32 / 0.25
        };
        let near = |got: f32, want: f32| (got - want).abs() < 12.0;
        assert!(near(pitch_of(&mut e, 59, 100), 220.0 * 2f32.powf(2.0 / 12.0)), "a low note bends the low sample");
        assert!(near(pitch_of(&mut e, 69, 60), 440.0), "a soft high note");
        assert!(near(pitch_of(&mut e, 69, 120), 1000.0), "a hard one takes the other layer");
        e.release_all();
        run(&mut e, 0.5);
        e.message([0x90, 69, 100]);
        run(&mut e, 1.2);
        assert!(peak(&run(&mut e, 0.1)) < 1e-6, "an unlooped sample stops at its end");
    }

    #[test]
    fn a_macro_linked_to_a_rack_effect_moves_it() {
        use daw_core::fx::{Builtin, Utility};
        let level = |amount: f32| {
            let mut s = Synthesizer::default();
            s.effects.racks[0].push(RackFx::new(Builtin::Utility(Utility::default())));
            s.macros[0] = 1.0;
            s.connect(ModSource::Macro(0), rack_target(0, 0, 0), amount);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            peak(&run(&mut e, 0.3)[9600..])
        };
        let (still, down) = (level(0.0), level(-0.6));
        assert!(down < still * 0.1, "the macro turns the utility's gain down: {down} against {still}");
    }

    #[test]
    fn oscillators_move_pitch_and_cutoff_at_audio_rate() {
        let rms = |b: &[f32]| (b.iter().map(|x| x * x).sum::<f32>() / b.len() as f32).sqrt();
        let render = |f: &dyn Fn(&mut Synthesizer)| {
            let mut s = Synthesizer::default();
            s.oscs[0].position = 0.0;
            s.oscs[0].random_phase = 0.0;
            s.add_osc();
            s.oscs[1] = Osc { on: true, level: 0.0, position: 0.0, random_phase: 0.0, ..s.oscs[1] };
            s.filters[0].on = false;
            f(&mut s);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 57, 100]);
            run(&mut e, 0.5)[12_000..].to_vec()
        };
        let plain = render(&|_| {});
        let fm = render(&|s| {
            s.connect(ModSource::Osc(1), (OSC_START + OSC_SEMITONES) as u16, 0.25);
        });
        let diff: Vec<f32> = plain.iter().zip(&fm).map(|(a, b)| a - b).collect();
        assert!(fm.iter().all(|x| x.is_finite()) && rms(&diff) > rms(&plain) * 0.3, "B bends A's pitch every sample");
        assert!(crossings(&fm) > crossings(&plain), "FM adds partials above the note");

        let dark = |amount: f32| {
            render(&|s| {
                s.oscs[0].table = Table::Basic;
                s.oscs[0].position = 1.0;
                s.filters[0] = Filter { on: true, kind: FilterKind::LowPass24, cutoff: 150.0, ..Filter::default() };
                s.matrix.clear();
                if amount != 0.0 {
                    s.connect(ModSource::Osc(1), FILTER_START as u16, amount);
                }
            })
        };
        let (still, swept) = (dark(0.0), dark(0.6));
        assert!(rms(&swept) > rms(&still) * 1.5, "B opens A's cutoff with each cycle: {} against {}", rms(&swept), rms(&still));

        let followed = render(&|s| {
            s.oscs[1].level = 0.0;
            s.connect(ModSource::Osc(1), GAIN as u16, -0.5);
        });
        assert!(rms(&followed) < rms(&plain) * 0.8, "elsewhere B's level turns the gain down");
    }

    #[test]
    fn a_trigger_key_loops_its_clip_and_other_keys_move_it() {
        let mut s = Synthesizer::default();
        s.sequencer.on = true;
        let clip = &mut s.sequencer.clips[2];
        clip.set_length(TICKS);
        clip.toggle(0, 0, 100);
        clip.toggle(TICKS / 2, 7, 100);
        let mut e = SynthEngine::new(&s, RATE);
        let held = |e: &SynthEngine| {
            let mut p: Vec<u8> = e.voices.iter().filter(|v| v.active() && v.held).map(|v| v.pitch).collect();
            p.sort();
            p
        };
        let step = (0.25 * 60.0 / 120.0 * RATE) as usize;
        e.message([0x90, 26, 100]);
        run(&mut e, 0.01);
        assert_eq!(held(&e), [60], "D1 starts the third clip at its root");
        run_frames(&mut e, step * 2);
        assert_eq!(held(&e), [67], "the first note let go after its step, the fifth on step 2");
        e.message([0x90, 62, 100]);
        run_frames(&mut e, step * 2);
        assert_eq!(held(&e), [62], "it loops, moved up a tone by D4");
        e.message([0x80, 26, 0]);
        run(&mut e, 0.01);
        assert!(held(&e).is_empty(), "letting the trigger go stops it");
        e.message([0x90, 64, 100]);
        run(&mut e, 0.01);
        assert_eq!(held(&e), [64], "with no clip playing, keys play as usual");
    }

    #[test]
    fn clips_play_in_their_order_and_toggle_when_not_held() {
        let steps = |order: StepOrder, hold: bool, n: usize| {
            let mut s = Synthesizer::default();
            s.sequencer.on = true;
            let clip = &mut s.sequencer.clips[0];
            clip.set_length(TICKS);
            for k in 0..4 {
                clip.notes.push(ClipNote { at: k * TICKS / 4, length: TICKS / 8, pitch: k as i8, velocity: 100, muted: false });
            }
            clip.order = order;
            clip.hold = hold;
            let mut e = SynthEngine::new(&s, RATE);
            let step = (0.25 * 60.0 / 120.0 * RATE) as usize;
            e.message([0x90, 24, 100]);
            if !hold {
                e.message([0x80, 24, 0]);
            }
            let mut heard = Vec::new();
            for _ in 0..n {
                run_frames(&mut e, 32);
                heard.extend(e.voices.iter().filter(|v| v.active() && v.held).map(|v| v.pitch - 60));
                run_frames(&mut e, step - 32);
            }
            (heard, e)
        };
        assert_eq!(steps(StepOrder::Forward, true, 5).0, [0, 1, 2, 3, 0]);
        assert_eq!(steps(StepOrder::Reverse, true, 5).0, [3, 2, 1, 0, 3]);
        assert_eq!(steps(StepOrder::Pendulum, true, 7).0, [0, 1, 2, 3, 2, 1, 0]);
        assert_eq!(steps(StepOrder::OneShot, true, 6).0, [0, 1, 2, 3]);
        let (heard, mut e) = steps(StepOrder::Forward, false, 3);
        assert_eq!(heard, [0, 1, 2], "it keeps playing once let go");
        e.message([0x90, 24, 100]);
        run(&mut e, 0.3);
        assert_eq!(e.voices.iter().filter(|v| v.active() && v.held).count(), 0, "pressed again, it stops");
    }

    #[test]
    fn recording_through_plays_keys_as_played_past_the_clips() {
        let mut s = Synthesizer::default();
        s.sequencer.on = true;
        s.sequencer.clips[0].notes.push(ClipNote { at: 0, length: TICKS, pitch: 7, velocity: 100, muted: false });
        s.sequencer.clips[0].keys = KeySpan::Mono;
        let mut e = SynthEngine::new(&s, RATE);
        let sounding = |e: &SynthEngine| e.voices.iter().filter(|v| v.active() && v.held).map(|v| v.pitch).collect::<Vec<_>>();
        e.message([0x90, 24, 100]);
        run_frames(&mut e, 64);
        assert_eq!(sounding(&e), [67], "the trigger key starts the clip");
        e.message([0xB0, RECORD_THROUGH_CC, 127]);
        e.message([0x90, 26, 90]);
        e.message([0x90, 72, 90]);
        run_frames(&mut e, 64);
        let mut heard = sounding(&e);
        heard.sort_unstable();
        assert_eq!(heard, [26, 67, 72], "keys sound as played and don't transpose the clip");
    }

    #[test]
    fn a_split_rack_sums_back_flat_and_works_on_each_part_alone() {
        use daw_core::fx::{Builtin, Utility};
        let tone = |hz: f32, i: usize| (i as f32 * std::f32::consts::TAU * hz / RATE).sin();
        let run_split = |split: Split, lanes: &[(u8, f32)], l: f32, r: f32, hz: f32| {
            let mut s = Synthesizer::default();
            s.effects.splits[0] = split;
            s.effects.crossovers[0] = [300.0, 3000.0];
            for &(lane, gain_db) in lanes {
                s.effects.racks[0].push(RackFx { lane, ..RackFx::new(Builtin::Utility(Utility { gain_db, ..Utility::default() })) });
            }
            let mut e = SynthEngine::new(&s, RATE);
            let mut out = vec![0.0; 4800 * 2];
            let mut i = 0;
            for chunk in out.chunks_mut(CTRL * 2) {
                for f in chunk.as_chunks_mut::<2>().0 {
                    f[0] = l * tone(hz, i);
                    f[1] = r * tone(hz, i);
                    i += 1;
                }
                e.run_rack(0, chunk);
            }
            let tail = &out[2400 * 2..];
            let rms = |c: usize| (tail.iter().skip(c).step_by(2).map(|x| x * x).sum::<f32>() / 2400.0).sqrt() * std::f32::consts::SQRT_2;
            [rms(0), rms(1)]
        };
        for hz in [80.0, 1000.0, 8000.0] {
            for split in [Split::LowHigh, Split::LowMidHigh, Split::MidSide] {
                let [l, r] = run_split(split, &[], 0.5, 0.3, hz);
                assert!((l - 0.5).abs() < 0.03 && (r - 0.3).abs() < 0.03, "{split:?} at {hz} Hz sums back flat: {l} {r}");
            }
        }
        let low_cut = |hz| run_split(Split::LowMidHigh, &[(0, -60.0)], 0.5, 0.5, hz)[0];
        assert!(low_cut(60.0) < 0.05 && low_cut(1000.0) > 0.4 && low_cut(10_000.0) > 0.4, "only the low part is turned down");
        let [l, r] = run_split(Split::MidSide, &[(1, -60.0)], 0.5, 0.1, 1000.0);
        assert!((l - 0.3).abs() < 0.02 && (r - 0.3).abs() < 0.02, "no side leaves only the mid: {l} {r}");
    }

    #[test]
    fn the_direct_bus_waits_for_the_main_racks_delay_and_the_synth_reports_it() {
        use daw_core::fx::Builtin;
        let onset = |rack: bool| {
            let mut s = Synthesizer::default();
            s.oscs[0].out = Out::Direct;
            if rack {
                s.effects.racks[0].push(RackFx::new(Builtin::new("Limiter").unwrap()));
            }
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            let out = run(&mut e, 0.2);
            (out.iter().position(|x| x.abs() > 1e-4).unwrap() / 2, e.latency())
        };
        let (dry, none) = onset(false);
        let (held, late) = onset(true);
        assert_eq!(none, 0);
        assert!(late > 0, "a limiter looks ahead");
        assert_eq!(held - dry, late);
    }

    #[test]
    fn an_eq_and_a_multiband_in_a_rack_shape_the_sound() {
        use daw_core::fx::Builtin;
        let level = |kind: &str, cut: bool| {
            let mut s = Synthesizer::default();
            s.filters[0].on = false;
            let mut fx = Builtin::new(kind).unwrap();
            fx.seed();
            match &mut fx {
                Builtin::Eq(e) if cut => {
                    let low = e.bands.iter_mut().find(|b| b.used).unwrap();
                    (low.freq, low.gain_db) = (20_000.0, -24.0);
                }
                Builtin::Multiband(m) if cut => m.bands.iter_mut().filter(|b| b.used).for_each(|b| b.gain_db = -24.0),
                _ => {}
            }
            s.effects.racks[0].push(RackFx::new(fx));
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 57, 100]);
            peak(&run(&mut e, 0.4)[9600..])
        };
        for kind in ["EQ", "Multiband"] {
            let (flat, cut) = (level(kind, false), level(kind, true));
            assert!(flat > 0.05 && cut < flat * 0.4, "{kind}: {cut} against {flat}");
        }
    }

    #[test]
    fn a_ratio_multiplies_the_pitch() {
        let mut s = Synthesizer::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = 0.0;
        s.oscs[0].pitch_mode = PitchMode::Ratio;
        s.oscs[0].ratio = 1.5;
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let c = crossings(&run(&mut e, 0.5)[24_000..]);
        assert!((c as f32 - 660.0 * 0.25).abs() <= 2.0, "{c}");
    }

    #[test]
    fn an_oscillator_is_silent_outside_its_keys_and_velocities() {
        let mut s = Synthesizer::default();
        s.oscs[0].keys = [0, 59];
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        assert!(peak(&run(&mut e, 0.1)) < 1e-6);
        e.message([0x90, 48, 100]);
        assert!(peak(&run(&mut e, 0.1)) > 0.01);
        s.oscs[0].keys = [0, 127];
        s.oscs[0].velocities = [64, 127];
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 40]);
        assert!(peak(&run(&mut e, 0.1)) < 1e-6);
    }

    #[test]
    fn unison_spreads_voices_across_the_stereo_field() {
        let mut s = Synthesizer::default();
        s.oscs[0].unison = 7;
        s.oscs[0].detune = 0.3;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        let diff: f32 = out.chunks(2).map(|f| (f[0] - f[1]).abs()).sum();
        assert!(diff > 1.0, "{diff}");
        let mut mono = s.clone();
        mono.oscs[0].width = 0.0;
        let mut e = SynthEngine::new(&mono, RATE);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.2);
        assert!(out.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-4));
    }

    #[test]
    fn an_lfo_routed_to_pitch_wobbles_it_and_a_macro_moves_the_cutoff() {
        let mut s = Synthesizer::default();
        s.oscs[0].position = 0.0;
        s.filters[0].on = false;
        s.lfos[0].lfo.rate_hz = 1.0;
        s.connect(ModSource::Lfo(0), (OSC_START + OSC_SEMITONES) as u16, 0.25);
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 1.0);
        let first = crossings(&out[..24_000]);
        let second = crossings(&out[24_000..48_000]);
        assert!(first.abs_diff(second) > 20, "{first} {second}");

        let bright = |m: f32| {
            let mut s = Synthesizer::default();
            s.filters[0].cutoff = 200.0;
            s.matrix.clear();
            s.connect(ModSource::Macro(0), (FILTER_START + FILTER_CUTOFF) as u16, 0.5);
            s.macros[0] = m;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 45, 100]);
            let out = run(&mut e, 0.3);
            out.chunks(2).map(|f| f[0]).collect::<Vec<f32>>().windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
        };
        assert!(bright(1.0) > bright(0.0) * 2.0, "{} {}", bright(1.0), bright(0.0));
    }

    #[test]
    fn mono_legato_glides_without_starting_the_envelope_again() {
        let mut s = Synthesizer::default();
        s.voicing.mono = true;
        s.voicing.legato = true;
        s.glide = 0.2;
        s.envs[0] = Env { attack: 0.3, ..Env::default() };
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        run(&mut e, 0.1);
        let level = e.voices[0].envs[0].level;
        e.message([0x90, 67, 100]);
        run(&mut e, 0.01);
        assert!(e.voices[0].envs[0].level > level, "kept rising");
        assert_eq!(e.sounding(), 1);
        let mid = e.voices[0].pitch_now();
        assert!(mid > 60.0 && mid < 67.0, "{mid}");
        e.message([0x80, 67, 0]);
        assert_eq!(e.voices[0].note, 60.0, "back to the held note");
        let mut poly = Synthesizer::default();
        poly.voicing.polyphony = 2;
        let mut e = SynthEngine::new(&poly, RATE);
        for p in [60, 64, 67] {
            e.message([0x90, p, 100]);
        }
        assert_eq!(e.sounding(), 2);
    }

    #[test]
    fn only_the_oscillators_there_are_run() {
        let play = |s: &Synthesizer| {
            let mut e = SynthEngine::new(s, RATE);
            e.message([0x90, 57, 100]);
            run(&mut e, 0.1)
        };
        let mut one = Synthesizer::default();
        one.oscs[0].random_phase = 0.0;
        let want = play(&one);
        let mut ghost = one.clone();
        ghost.oscs.osc[3] = Osc { on: true, level: 1.0, octave: 1, ..Osc::default() };
        assert_eq!(play(&ghost), want, "an empty slot's settings don't sound");
        let mut many = one.clone();
        while many.add_osc().is_some() {}
        assert_ne!(play(&many), want);
        for o in 1..OSCS {
            many.remove_osc(o);
        }
        assert_eq!(many.oscs.count(), 1);
        assert_eq!(play(&many), want, "taking them out leaves what was there");
    }

    #[test]
    fn every_filter_and_warp_stays_finite() {
        for kind in FilterKind::ALL {
            for warp in Warp::ALL {
                let mut s = Synthesizer::default();
                s.oscs[0].warps = [warp, Warp::Off];
                s.oscs[0].warp_amounts = [0.7, 0.0];
                s.add_osc();
                s.oscs[1].table = Table::Fm;
                s.filters[0] = Filter { on: true, kind, resonance: 0.9, drive: 0.5, ..Filter::default() };
                s.sub.on = true;
                s.noise.on = true;
                s.noise.color = NoiseColor::Pink;
                let mut e = SynthEngine::new(&s, RATE);
                e.message([0x90, 48, 127]);
                let out = run(&mut e, 0.05);
                assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{kind:?} {warp:?}");
            }
        }
    }

    fn tone(hz_: f32, secs: f32) -> Arc<SourceAudio> {
        Arc::new(SourceAudio { rate: RATE, frames: (0..(secs * RATE) as usize).map(|i| [(i as f32 * std::f32::consts::TAU * hz_ / RATE).sin() * 0.8; 2]).collect() })
    }

    fn audio_osc(mode: OscMode) -> Synthesizer {
        let mut s = Synthesizer::default();
        s.filters[0].on = false;
        s.oscs[0] = Osc { on: true, mode, root: 57, loop_mode: LoopMode::Forward, position: 0.0, random_phase: 0.0, ..Osc::default() };
        s
    }

    #[test]
    fn a_sample_an_octave_above_its_root_plays_at_double_speed() {
        let s = audio_osc(OscMode::Sample);
        let mut e = SynthEngine::with_audio(&s, RATE, first(Some(tone(220.0, 0.5))));
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 1.0);
        let c = crossings(&out[48_000..72_000]);
        assert!((c as f32 - 440.0 * 0.25).abs() <= 3.0, "{c}");
        let mut once = s.clone();
        once.oscs[0].loop_mode = LoopMode::Off;
        let mut e = SynthEngine::with_audio(&once, RATE, first(Some(tone(220.0, 0.1))));
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out[48_000..]) < 1e-6, "stops at its end");
    }

    #[test]
    fn spectral_plays_the_note_and_granular_layers_grains() {
        let s = audio_osc(OscMode::Spectral);
        let mut e = SynthEngine::with_audio(&s, RATE, first(Some(tone(440.0, 1.0))));
        e.message([0x90, 45, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05, "{}", peak(&out));
        let mono: Vec<f32> = out[12_000..36_000].chunks(2).map(|f| f[0]).collect();
        let period = tables::pitch_period(&mono, RATE).unwrap();
        assert!((RATE / period - 110.0).abs() < 2.0, "{}", RATE / period);
        let mut g = audio_osc(OscMode::Granular);
        g.oscs[0].density = 8.0;
        g.oscs[0].spray = 0.5;
        let mut e = SynthEngine::with_audio(&g, RATE, first(Some(tone(440.0, 1.0))));
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05 && out.iter().all(|v| v.is_finite()));
        let mut missing = SynthEngine::new(&g, RATE);
        missing.message([0x90, 57, 100]);
        assert!(peak(&run(&mut missing, 0.1)) < 1e-9, "no file, no sound");
    }

    fn hz_of(out: &[f32]) -> f32 {
        let mono: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        RATE / tables::pitch_period(&mono, RATE).unwrap_or(1.0)
    }

    #[test]
    fn blend_weighs_the_center_against_the_outer_voices() {
        assert!((0..5).all(|j| unison_weight(0.75, j, 5) == 1.0), "all alike at 0.75");
        assert_eq!((0..5).map(|j| unison_weight(0.0, j, 5)).collect::<Vec<_>>(), [0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!((0..4).map(|j| unison_weight(1.0, j, 4)).collect::<Vec<_>>(), [1.0, 0.0, 0.0, 1.0], "two center voices for an even count");
        assert!((0..2).all(|j| unison_weight(0.0, j, 2) == 1.0), "two voices are always alike");
        assert_eq!(unison_spread(UnisonMode::Exp, 0, 3, 0.5), -1.0);
        assert!(unison_spread(UnisonMode::Inv, 1, 5, 0.5).abs() > unison_spread(UnisonMode::Exp, 1, 5, 0.5).abs());
    }

    #[test]
    fn harmonics_and_the_sub_tune_by_their_own_rules() {
        let mut s = Synthesizer::default();
        s.oscs[0] = Osc { on: true, position: 0.0, random_phase: 0.0, pitch_mode: PitchMode::Harmonics, harmonic: 3, ..s.oscs[0] };
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 45, 100]);
        let got = hz_of(&run(&mut e, 0.5)[24_000..]);
        assert!((got - 330.0).abs() < 4.0, "the third harmonic of 110 Hz: {got}");

        let mut s = Synthesizer::default();
        s.oscs[0].on = false;
        s.sub = Sub { on: true, shape: SubShape::Sine, octave: -1, ..Sub::default() };
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let got = hz_of(&run(&mut e, 0.5)[24_000..]);
        assert!((got - 220.0).abs() < 3.0, "an octave down: {got}");
    }

    #[test]
    fn each_filter_sends_its_output_where_it_is_told() {
        let level = |f: &dyn Fn(&mut Synthesizer)| {
            let mut s = Synthesizer::default();
            s.oscs[0].balance = 1.0;
            s.filters[1] = Filter { on: true, cutoff: 8000.0, ..Filter::default() };
            f(&mut s);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 57, 100]);
            peak(&run(&mut e, 0.3)[4800..])
        };
        let loud = level(&|_| {});
        assert!(loud > 0.05, "{loud}");
        assert!(level(&|s| s.effects.filter_outs[1] = FilterOut::None) < 1e-6);
        assert!(level(&|s| s.effects.filter_outs = [FilterOut::None, FilterOut::Next]) < 1e-6, "B into A, and A goes nowhere");
        assert!(level(&|s| s.effects.filter_outs = [FilterOut::Main, FilterOut::Next]) > loud * 0.3, "B into A, out of A");
        assert!(level(&|s| s.effects.filter_outs = [FilterOut::Next, FilterOut::Next]) > loud * 0.3, "pointing at each other, B goes out");
    }

    #[test]
    fn without_the_envelope_a_source_plays_at_once() {
        let first = |env: bool| {
            let mut s = Synthesizer::default();
            s.envs[0].attack = 1.0;
            s.oscs[0].out = Out::Main;
            s.oscs[0].env = env;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 57, 100]);
            peak(&run(&mut e, 0.05))
        };
        assert!(first(false) > first(true) * 5.0, "{} against {}", first(false), first(true));
    }

    #[test]
    fn samples_loop_by_their_mode_and_leave_the_loop_when_let_go() {
        let tail = |mode: LoopMode, exit: bool| {
            let mut s = audio_osc(OscMode::Sample);
            s.oscs[0].loop_mode = mode;
            s.oscs[0].exit_loop = exit;
            s.oscs[0].loop_start = 0.2;
            s.oscs[0].loop_end = 0.6;
            s.envs[0].release = 2.0;
            let mut e = SynthEngine::with_audio(&s, RATE, first(Some(tone(220.0, 0.2))));
            e.message([0x90, 57, 100]);
            let held = peak(&run(&mut e, 0.5)[36_000..]);
            e.message([0x80, 57, 0]);
            let after = peak(&run(&mut e, 0.5)[24_000..]);
            (held, after)
        };
        assert!(tail(LoopMode::Off, false).0 < 1e-6, "a one shot stops");
        for mode in [LoopMode::Forward, LoopMode::Reverse, LoopMode::PingPong] {
            let (held, after) = tail(mode, false);
            assert!(held > 0.05 && after > 0.02, "{mode:?} keeps looping: {held} {after}");
        }
        assert!(tail(LoopMode::Tailed, false).1 < 1e-6, "a tailed loop plays out once let go");
        assert!(tail(LoopMode::Forward, true).1 < 1e-6, "and so does any with exit");
    }

    #[test]
    fn automatic_slices_put_each_hit_on_its_own_key() {
        let rate = RATE;
        let frames: Vec<[f32; 2]> = (0..48_000)
            .map(|i| {
                let hz = if i < 24_000 { 220.0 } else { 660.0 };
                let x = if i % 24_000 < 12_000 { (i as f32 * std::f32::consts::TAU * hz / rate).sin() * 0.8 } else { 0.0 };
                [x; 2]
            })
            .collect();
        let audio = Arc::new(SourceAudio { rate, frames });
        let mut s = audio_osc(OscMode::Sample);
        s.oscs[0].slice_mode = SliceMode::Auto;
        s.oscs[0].slice_play = SlicePlay::Single;
        s.oscs[0].slice_root = 36;
        let pitch_of = |key: u8| {
            let mut e = SynthEngine::with_audio(&s, RATE, first(Some(audio.clone())));
            e.message([0x90, key, 100]);
            hz_of(&run(&mut e, 0.2)[2400..])
        };
        assert!((pitch_of(36) - 220.0).abs() < 4.0, "{}", pitch_of(36));
        assert!((pitch_of(37) - 660.0).abs() < 8.0, "{}", pitch_of(37));
    }

    #[test]
    fn the_noise_plays_its_file_once_or_round_and_round() {
        let mut s = Synthesizer::default();
        s.oscs[0].on = false;
        s.noise = Noise { on: true, out: Out::Main, random: 0.0, ..Noise::default() };
        let play = |s: &Synthesizer| {
            let mut e = SynthEngine::new(s, RATE);
            e.set_noise(Some(tone(440.0, 0.1)));
            e.message([0x90, 60, 100]);
            peak(&run(&mut e, 0.3)[12_000..])
        };
        assert!(play(&s) > 0.01, "it loops");
        s.noise.one_shot = true;
        assert!(play(&s) < 1e-6, "once only");
    }

    #[test]
    fn every_audio_mode_setting_stays_finite() {
        for mode in [OscMode::Sample, OscMode::Granular, OscMode::Spectral] {
            for k in 0..4 {
                let mut s = audio_osc(mode);
                let o = &mut s.oscs[0];
                o.unison = 3;
                o.unison_start = 0.3;
                o.unison_span = 0.2;
                o.spawn = Spawn::ALL[k];
                o.density_mode = DensityMode::ALL[k % 3];
                o.length_mode = LengthMode::ALL[k % 3];
                o.window = GrainWindow::ALL[k * 2];
                o.jump_start = k % 2 == 0;
                o.loop_grains = k > 1;
                o.manual = k == 3;
                o.xy_target = XyTarget::Density;
                o.post_warp = k % 2 == 1;
                o.cut_smooth = k > 1;
                o.transients = true;
                o.phase_lock = k != 2;
                o.warps = [Warp::ALL[k * 7 + 1], Warp::Fm];
                o.warp_amounts = [0.6, 0.4];
                o.scan = 0.3;
                o.loop_mode = LoopMode::ALL[k + 1];
                let mut e = SynthEngine::with_audio(&s, RATE, first(Some(tone(330.0, 0.3))));
                e.message([0x90, 50, 110]);
                let out = run(&mut e, 0.3);
                assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{mode:?} {k}");
            }
        }
    }

    #[test]
    fn the_tuning_moves_the_pitch() {
        let pitch_at = |t: Tuning| {
            let mut s = Synthesizer::default();
            s.oscs[0] = Osc { position: 0.0, random_phase: 0.0, ..s.oscs[0] };
            s.filters[0].on = false;
            s.tuning = t;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 69, 100]);
            hz_of(&run(&mut e, 0.5)[24_000..])
        };
        assert!((pitch_at(Tuning { concert: 432.0, table: None }) - 432.0).abs() < 4.0);
        let mut cents = vec![0.0; 128];
        cents[69] = 100.0;
        assert!((pitch_at(Tuning { concert: 440.0, table: Some(("up".into(), cents)) }) - 466.2).abs() < 5.0);
        let tun = "[Exact Tuning]\nnote 69 = 7000\n";
        assert_eq!(Tuning::parse_tun(tun).map(|c| c[69]), Some(100.0));
    }

    #[test]
    fn oversampling_keeps_the_pitch_and_level() {
        let play = |q: Quality| {
            let mut s = Synthesizer::default();
            s.oscs[0] = Osc { position: 0.0, random_phase: 0.0, ..s.oscs[0] };
            s.quality = q;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 69, 100]);
            let out = run(&mut e, 0.5);
            (hz_of(&out[24_000..]), peak(&out[24_000..]))
        };
        let (hz1, p1) = play(Quality::Draft);
        for q in [Quality::High, Quality::Ultra] {
            let (hz, p) = play(q);
            assert!((hz - hz1).abs() < 3.0, "{q:?}: {hz} against {hz1}");
            assert!((p / p1 - 1.0).abs() < 0.25, "{q:?}: {p} against {p1}");
        }
    }

    #[test]
    fn the_steal_priority_picks_which_note_gives_way() {
        let left = |steal: Steal| {
            let mut s = Synthesizer::default();
            s.voicing.polyphony = 2;
            s.voicing.steal = steal;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 40]);
            run(&mut e, 0.01);
            e.message([0x90, 72, 120]);
            run(&mut e, 0.01);
            e.message([0x90, 66, 100]);
            run(&mut e, 0.01);
            let mut kept: Vec<u8> = e.voices.iter().filter(|v| v.active() && v.held).map(|v| v.pitch).collect();
            kept.sort();
            kept
        };
        assert_eq!(left(Steal::Oldest), [66, 72]);
        assert_eq!(left(Steal::Newest), [60, 66]);
        assert_eq!(left(Steal::Lowest), [66, 72]);
        assert_eq!(left(Steal::Highest), [60, 66]);
        assert_eq!(left(Steal::Quietest), [66, 72]);
    }

    #[test]
    fn one_voice_per_key_takes_the_old_one_over() {
        let mut s = Synthesizer::default();
        s.voicing.one_per_note = true;
        let mut e = SynthEngine::new(&s, RATE);
        for _ in 0..3 {
            e.message([0x90, 60, 100]);
            run(&mut e, 0.01);
            e.message([0x80, 60, 0]);
            run(&mut e, 0.01);
        }
        assert_eq!(e.sounding(), 1);
    }

    #[test]
    fn the_new_sources_give_what_they_say() {
        let mut s = Synthesizer::default();
        s.voice_control.steps[0] = vec![0.25, 0.75];
        let mut e = SynthEngine::new(&s, RATE);
        let mut seen = Vec::new();
        for key in [60, 62, 64] {
            e.message([0x90, key, 100]);
            run(&mut e, 0.01);
            let v = e.voices.iter().filter(|v| v.active()).max_by_key(|v| v.age).unwrap().clone();
            seen.push((e.source(&v, ModSource::Alternate(0)), e.source(&v, ModSource::VoiceMod(0)), e.source(&v, ModSource::Fixed)));
        }
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [1.0, 0.0, 1.0]);
        assert_eq!(seen.iter().map(|s| s.1).collect::<Vec<_>>(), [0.75, 0.25, 0.75]);
        assert!(seen.iter().all(|s| s.2 == 1.0));
        assert!((e.share - 3.0 / 16.0).abs() < 1e-6);
        e.message([0xA0, 62, 127]);
        e.message([0x80, 64, 32]);
        let v = e.voices.iter().find(|v| v.pitch == 62).unwrap().clone();
        assert_eq!(e.source(&v, ModSource::PolyPressure), 1.0);
        let v = e.voices.iter().find(|v| v.pitch == 64).unwrap().clone();
        assert!((e.source(&v, ModSource::ReleaseVelocity) - 32.0 / 127.0).abs() < 1e-6);
    }

    #[test]
    fn a_route_slews_scales_and_follows_its_drawn_curve() {
        let mut s = Synthesizer::default();
        let mut r = Route::new(ModSource::Fixed, (OSC_START + OSC_LEVEL) as u16, 1.0);
        r.scale = 0.5;
        r.shape = Some([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5]);
        s.matrix = vec![r];
        let e = SynthEngine::new(&s, RATE);
        let v = Voice::new(e.base);
        assert!((e.route_value(&v, &e.routes[0]) - 0.25).abs() < 1e-6);

        let mut s = Synthesizer::default();
        s.oscs[0].level = 0.0;
        let mut r = Route::new(ModSource::Fixed, (OSC_START + OSC_LEVEL) as u16, 1.0);
        r.slew = [0.5, 0.0];
        s.matrix = vec![r];
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        run(&mut e, 0.05);
        let early = e.voices[0].vals[OSC_START + OSC_LEVEL];
        run(&mut e, 2.0);
        let late = e.voices[0].vals[OSC_START + OSC_LEVEL];
        assert!(early < late * 0.3 && late > 0.9, "{early} {late}");
    }

    #[test]
    fn lfos_run_by_their_kind_direction_and_delay() {
        let at = |f: &dyn Fn(&mut SynthLfo), secs: f32| {
            let mut s = Synthesizer::default();
            s.lfos[0].lfo.rate_hz = 1.0;
            f(&mut s.lfos[0]);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            run(&mut e, secs);
            e.voices[0].lfos[0].value
        };
        assert_eq!(at(&|l| l.delay = 1.0, 0.5), 0.0, "still waiting");
        let late = at(&|_| {}, 0.75);
        let rev = at(&|l| l.direction = LfoDirection::Reverse, 0.25);
        assert!((late - rev).abs() < 0.1, "reversed, a quarter in is three quarters in: {late} {rev}");
        let a = at(&|l| l.kind = LfoKind::Random, 0.3);
        let b = at(&|l| l.kind = LfoKind::Random, 0.6);
        assert_eq!(a, b, "held within a cycle");
        let c = at(&|l| l.kind = LfoKind::Curve, 0.25);
        assert!((c - 1.0).abs() < 0.05, "the default curve peaks a quarter in: {c}");
        let held = at(&|l| { l.mode = LfoMode::Envelope; l.loopback = Some(0.5); }, 3.3);
        let once = at(&|l| l.mode = LfoMode::Envelope, 3.3);
        assert!(held != once, "{held} {once}");
    }

    #[test]
    fn beats_envelopes_follow_the_tempo() {
        let level = |bpm: f32| {
            let mut s = Synthesizer::default();
            s.envs[0].attack = 1.0;
            s.envs[0].bpm = true;
            let mut e = SynthEngine::new(&s, RATE);
            e.set_tempo(bpm);
            e.message([0x90, 60, 100]);
            run(&mut e, 0.25);
            e.voices[0].envs[0].level
        };
        assert!(level(240.0) > level(60.0) * 2.0);
    }

    #[test]
    fn legato_with_mono_off_shares_the_envelope() {
        let mut s = Synthesizer::default();
        s.voicing.legato = true;
        s.envs[0].attack = 1.0;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        run(&mut e, 0.5);
        e.message([0x90, 64, 100]);
        run(&mut e, 0.01);
        let levels: Vec<f32> = e.voices.iter().filter(|v| v.active()).map(|v| v.envs[0].level).collect();
        assert_eq!(levels.len(), 2);
        assert!(levels.iter().all(|&l| l > 0.4), "{levels:?}");
    }
}
