//! The Synthesiser's voices. Runs on the audio thread: never allocates once built.

pub mod audio;
pub(crate) mod filter;
pub mod tables;

pub use audio::{SourceAudio, Spectra};
pub use filter::response as filter_response;
pub use tables::{Wavetable, builtin as wavetable};

use crate::modulate::lfo_at;
use daw_core::synthesiser::*;
use filter::{Tuned, VoiceFilter, soft};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

const GRAINS: usize = 32;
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
}

/// An oscillator's running state in one voice, for its audio modes.
#[derive(Clone)]
struct OscRun {
    zone: Option<usize>,
    heads: [f64; UNISON],
    start: f64,
    grains: [Grain; GRAINS],
    spawn: f32,
    scan: f64,
    frame: f32,
    hop: usize,
    cycles: [Vec<f32>; 2],
}

impl OscRun {
    fn new() -> OscRun {
        OscRun { zone: None, heads: [0.0; UNISON], start: 0.0, grains: [Grain::default(); GRAINS], spawn: 0.0, scan: 0.0, frame: 0.0, hop: SPEC_HOP, cycles: [vec![0.0; SPEC_N], vec![0.0; SPEC_N]] }
    }

    fn restart(&mut self, start: f64, fresh: bool) {
        self.heads = [start; UNISON];
        self.start = start;
        self.spawn = 0.0;
        self.scan = 0.0;
        self.frame = 0.0;
        self.hop = SPEC_HOP;
        if fresh {
            self.grains = [Grain::default(); GRAINS];
            self.cycles.iter_mut().for_each(|c| c.fill(0.0));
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

    /// One cycle at `c.f0` whose harmonics follow the spectrum's envelope at its frame.
    fn cycle(&mut self, sp: &Spectra, c: &Cut, out: &mut [f32]) {
        self.buf.fill(Complex::new(0.0, 0.0));
        let ratio = (c.shift / 12.0).exp2();
        let n = ((c.hi.min(c.top) / c.f0.max(1.0)) as usize).min(SPEC_N / 2 - 1);
        let mut energy = 0.0;
        for k in 1..=n {
            let hz = k as f32 * c.f0;
            if hz < c.lo {
                continue;
            }
            let a = sp.envelope(c.frame, hz / ratio);
            energy += a * a;
            let phi = std::f32::consts::PI * (k * k) as f32 / n.max(1) as f32;
            let z = Complex::from_polar(0.5 * a, phi);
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
}

impl Default for LfoRun {
    fn default() -> Self {
        LfoRun { phase: 0.0, age: 0.0, chaos: [0.1, 0.0, 0.0], value: 0.0 }
    }
}

impl LfoRun {
    fn tick(&mut self, l: &SynthLfo, hz: f32, rise: f32, h: f32, envelope: bool) -> f32 {
        self.age += h;
        let v = match l.chaos {
            Chaos::Off => {
                self.phase += hz * h;
                if envelope {
                    self.phase = self.phase.min(0.9999);
                } else {
                    self.phase = self.phase.fract();
                }
                if l.lfo.steps.is_empty() { 0.0 } else { lfo_at(&l.lfo, self.phase + l.lfo.phase, l.lfo.balance, l.lfo.glide, |i| l.lfo.steps[i].value) }
            }
            chaos => {
                let steps = ((hz * h * 200.0).ceil() as usize).clamp(1, 64);
                let dt = (hz * h * 2.0 / steps as f32).min(0.02);
                let [mut x, mut y, mut z] = self.chaos;
                for _ in 0..steps {
                    let (dx, dy, dz) = match chaos {
                        Chaos::Lorenz => (10.0 * (y - x), x * (28.0 - z) - y, x * y - 8.0 / 3.0 * z),
                        _ => (-y - z, x + 0.2 * y, 0.2 + z * (x - 5.7)),
                    };
                    (x, y, z) = (x + dx * dt, y + dy * dt, z + dz * dt);
                }
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    (x, y, z) = (0.1, 0.0, 0.0);
                }
                self.chaos = [x, y, z];
                (x / if chaos == Chaos::Lorenz { 20.0 } else { 10.0 }).clamp(-1.0, 1.0)
            }
        };
        let fade = if rise > 0.0 { (self.age / rise).min(1.0) } else { 1.0 };
        self.value = v * fade;
        self.value
    }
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
    envs: [EnvRun; ENVS],
    lfos: [LfoRun; LFOS],
    vals: [f32; PARAM_COUNT],
    phases: [[f32; UNISON]; OSCS],
    sub_phase: f32,
    noise: [f32; 4],
    fm: [[f32; CTRL]; OSCS],
    /// Each filter's output last block, mono, as a source.
    filt: [[f32; CTRL]; FILTERS],
    filters: [VoiceFilter; FILTERS],
    runs: [OscRun; OSCS],
    amp: f32,
}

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
            envs: [EnvRun::default(); ENVS],
            lfos: [LfoRun::default(); LFOS],
            vals,
            phases: [[0.0; UNISON]; OSCS],
            sub_phase: 0.0,
            noise: [0.0; 4],
            fm: [[0.0; CTRL]; OSCS],
            filt: [[0.0; CTRL]; FILTERS],
            filters: [VoiceFilter::default(), VoiceFilter::default()],
            runs: [OscRun::new(), OscRun::new(), OscRun::new()],
            amp: 0.0,
        }
    }

    fn active(&self) -> bool {
        self.envs[0].stage != Stage::Idle
    }

    fn release(&mut self) {
        self.envs.iter_mut().for_each(EnvRun::release);
    }

    fn pitch_now(&self) -> f32 {
        self.glide_from + (self.note - self.glide_from) * self.glide_p.min(1.0)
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

fn pan_gains(p: f32) -> [f32; 2] {
    let a = (p.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    [a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2]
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

type Buses = [[[f32; 2]; CTRL]; 3];

#[inline]
fn send(bufs: &mut Buses, to: Send, i: usize, l: f32, r: f32) {
    let mut add = |k: usize| {
        bufs[k][i][0] += l;
        bufs[k][i][1] += r;
    };
    match to {
        Send::A => add(0),
        Send::B => add(1),
        Send::Both => {
            add(0);
            add(1);
        }
        Send::Direct => add(2),
    }
}

fn sub_wave(shape: SubShape, t: f32, dt: f32) -> f32 {
    match shape {
        SubShape::Sine => (t * std::f32::consts::TAU).sin(),
        SubShape::Triangle => 4.0 * ((t + 0.75).fract() - 0.5).abs() - 1.0,
        SubShape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
        SubShape::Square => (if t < 0.5 { 1.0 } else { -1.0 }) + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt),
    }
}

/// A cycle bent from point `t` by `w` at `a`.
#[inline]
fn warp_phase(w: Warp, a: f32, t: f32, src: f32) -> f32 {
    match w {
        Warp::Sync | Warp::WindowSync => (t * (1.0 + a * 15.0)).fract(),
        Warp::Crush => {
            let q = 2.0 + (1.0 - a) * (1.0 - a) * 254.0;
            (t * q).floor() / q
        }
        Warp::BendPlus | Warp::BendMinus => {
            let e = if w == Warp::BendPlus { 1.0 + a * 3.0 } else { 1.0 / (1.0 + a * 3.0) };
            if t < 0.5 { 0.5 * (2.0 * t).powf(e) } else { 1.0 - 0.5 * (2.0 - 2.0 * t).powf(e) }
        }
        Warp::Pwm => {
            let w = 1.0 - a * 0.95;
            if t < w { t / w } else { 0.0 }
        }
        Warp::Asym => {
            let m = 0.5 - a * 0.45;
            if t < m { 0.5 * t / m } else { 0.5 + 0.5 * (t - m) / (1.0 - m) }
        }
        Warp::Mirror => {
            let m = if t < 0.5 { 2.0 * t } else { 2.0 - 2.0 * t };
            (t + (m - t) * a).clamp(0.0, 0.99999)
        }
        Warp::Fm => (t + a * 2.0 * src).rem_euclid(1.0),
        _ => t,
    }
}

#[inline]
fn warp_out(w: Warp, a: f32, t: f32, x: f32, src: f32) -> f32 {
    match w {
        Warp::Flip if t >= 1.0 - a => -x,
        Warp::Quantise if a > 0.0 => {
            let q = 2.0 + (1.0 - a) * 62.0;
            (x * q).round() / q
        }
        Warp::Am => x * (1.0 - a + a * (0.5 + 0.5 * src)),
        Warp::Ring => x * (1.0 - a + a * src),
        Warp::Pwm if t >= 1.0 - a * 0.95 => 0.0,
        Warp::WindowSync => x * (1.0 - (a * 4.0).min(1.0) * (1.0 - (std::f32::consts::PI * t).sin())),
        Warp::Fold => (x * (1.0 + a * 7.0) * std::f32::consts::FRAC_PI_2).sin(),
        Warp::Drive => {
            let k = 1.0 + a * 15.0;
            (x * k).tanh() / k.tanh()
        }
        _ => x,
    }
}

/// The arpeggiator's keys and where it is in its pattern.
/// The clip playing, where it is, and the notes it holds down with the steps they have left.
struct SeqRun {
    clip: Option<usize>,
    key: u8,
    fresh: bool,
    pos: f64,
    step: u8,
    transpose: i8,
    sounding: Vec<(u8, u8)>,
}

impl SeqRun {
    fn new() -> SeqRun {
        SeqRun { clip: None, key: 0, fresh: false, pos: 0.0, step: 0, transpose: 0, sounding: Vec::with_capacity(128) }
    }
}

struct ArpRun {
    keys: Vec<(u8, u8)>,
    down: usize,
    pos: f64,
    step: usize,
    gated: bool,
    fresh: bool,
    playing: Vec<u8>,
    seq: Vec<(u8, u8)>,
}

impl ArpRun {
    fn new() -> ArpRun {
        ArpRun { keys: Vec::with_capacity(64), down: 0, pos: 0.0, step: 0, gated: false, fresh: false, playing: Vec::with_capacity(64), seq: Vec::with_capacity(64 * 8 * 2) }
    }
}

/// One track's Synthesiser and its sounding voices.
pub struct SynthEngine {
    s: Synthesiser,
    tables: [Arc<Wavetable>; OSCS],
    audio: [Option<Arc<SourceAudio>>; OSCS],
    spectra: [Option<Arc<Spectra>>; OSCS],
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
    bus: [Vec<f32>; 3],
    arp: ArpRun,
    seq: SeqRun,
    rack_routes: Vec<Route>,
    rack_tick: u8,
    zones: [Vec<Zone>; OSCS],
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
        _ => &v.fm[0],
    }
}

/// Splits a rack's sound into parts and sums them back: Linkwitz–Riley crossovers, the low part
/// passed through the upper crossover's allpass so the three line up, or mid and side.
struct Splitter {
    split: Split,
    cross: [crate::deesser::Crossover; 2],
    align: crate::deesser::Crossover,
    lanes: [Vec<f32>; 3],
}

impl Splitter {
    fn new(split: Split, freqs: [f32; 2], rate: f32) -> Splitter {
        let nyquist = rate * 0.45;
        let (a, b) = (freqs[0].clamp(20.0, nyquist), freqs[1].clamp(20.0, nyquist));
        let (a, b) = (a.min(b), a.max(b));
        let mut cross = [crate::deesser::Crossover::default(); 2];
        cross[0].set(a, rate);
        cross[1].set(b, rate);
        let mut align = crate::deesser::Crossover::default();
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
    pub fn new(s: &Synthesiser, rate: f32) -> SynthEngine {
        SynthEngine::with_audio(s, rate, Default::default())
    }

    /// An engine whose oscillators have `audio`, each from its file.
    pub fn with_audio(s: &Synthesiser, rate: f32, audio: [Option<Arc<SourceAudio>>; OSCS]) -> SynthEngine {
        let base = s.values();
        let params = Synthesiser::params();
        let base_n = std::array::from_fn(|i| params[i].normalise(base[i]));
        let audio: [Option<Arc<SourceAudio>>; OSCS] = std::array::from_fn(|o| audio[o].clone().filter(|a| !a.is_empty()));
        SynthEngine {
            s: s.clone(),
            tables: std::array::from_fn(|o| match (&audio[o], s.oscs[o].mode) {
                (Some(a), OscMode::Wavetable) => audio::table_from(a).unwrap_or_else(|| wavetable(s.oscs[o].table)),
                _ => wavetable(s.oscs[o].table),
            }),
            spectra: std::array::from_fn(|o| audio[o].as_ref().filter(|_| s.oscs[o].mode == OscMode::Spectral).map(audio::spectra_of)),
            audio,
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
            racks: std::array::from_fn(|k| s.effects.racks[k].iter().take(RACK_LEN).map(|r| crate::Fx::new(&r.fx, rate, 120.0)).collect()),
            splitters: std::array::from_fn(|k| Splitter::new(s.effects.splits[k], s.effects.crossovers[k], rate)),
            bus: std::array::from_fn(|_| vec![0.0; CTRL * 2]),
            arp: ArpRun::new(),
            seq: SeqRun::new(),
            rack_routes: s.matrix.iter().filter(|r| r.on && matches!(s.target(r.target), Some(Target::Rack(..)))).copied().collect(),
            rack_tick: 0,
            zones: Default::default(),
        }
    }

    /// Give oscillator `o` its multisample regions, each with its audio.
    pub fn set_zones(&mut self, o: usize, zones: Vec<(Region, Arc<SourceAudio>)>) {
        if let Some(z) = self.zones.get_mut(o) {
            *z = zones.into_iter().filter(|(_, a)| !a.is_empty()).map(|(region, audio)| Zone { region, audio }).collect();
        }
    }

    /// Take over what's sounding in the engine this one replaces.
    pub fn adopt(&mut self, old: &mut SynthEngine) {
        std::mem::swap(&mut self.voices, &mut old.voices);
        std::mem::swap(&mut self.held, &mut old.held);
        std::mem::swap(&mut self.arp, &mut old.arp);
        std::mem::swap(&mut self.seq, &mut old.seq);
        (self.free, self.clock, self.last_pitch, self.bpm, self.ctl, self.members, self.seed) = (old.free, old.clock, old.last_pitch, old.bpm, old.ctl, old.members, old.seed);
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

    pub fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }

    fn polyphony(&self) -> usize {
        if self.s.voicing.mono { 1 } else { (self.s.voicing.polyphony as usize).clamp(1, VOICES) }
    }

    fn start_voice(&mut self, slot: usize, channel: u8, pitch: u8, velocity: u8, glide_from: Option<f32>, retrigger: bool) {
        let r = random(&mut self.seed);
        let mut phases = [[0.0; UNISON]; OSCS];
        for (o, osc) in self.s.oscs.iter().enumerate() {
            for p in phases[o].iter_mut() {
                *p = if osc.random_phase { random(&mut self.seed) } else { osc.phase };
            }
        }
        self.clock += 1;
        let glide = self.s.glide;
        let v = &mut self.voices[slot];
        let fresh = !v.active();
        v.held = true;
        v.sustained = false;
        v.channel = channel;
        v.pitch = pitch;
        v.velocity = velocity as f32 / 127.0;
        v.age = self.clock;
        v.random = r;
        let from = glide_from.filter(|_| glide > 0.0);
        v.glide_from = from.unwrap_or(pitch as f32);
        v.glide_p = if from.is_some() { 0.0 } else { 1.0 };
        v.note = pitch as f32;
        if retrigger {
            for (o, run) in v.runs.iter_mut().enumerate() {
                if self.s.oscs[o].mode == OscMode::Multisample {
                    run.zone = self.zones[o].iter().position(|z| z.region.plays(pitch, velocity));
                    let len = run.zone.map_or(0, |k| self.zones[o][k].audio.len());
                    run.restart(self.base[OSC_START + o * OSC_PARAMS + OSC_POSITION] as f64 * len as f64, fresh);
                    continue;
                }
                let len = self.audio[o].as_ref().map_or(0, |a| a.len());
                run.restart(self.base[OSC_START + o * OSC_PARAMS + OSC_POSITION] as f64 * len as f64, fresh);
            }
            if fresh {
                v.phases = phases;
                v.sub_phase = 0.0;
                v.filters.iter_mut().for_each(VoiceFilter::clear);
                v.amp = 0.0;
                v.envs = [EnvRun::default(); ENVS];
            }
            v.envs.iter_mut().for_each(EnvRun::start);
            for (run, l) in v.lfos.iter_mut().zip(&self.s.lfos) {
                if l.mode != LfoMode::Free {
                    *run = LfoRun { phase: 0.0, age: 0.0, ..*run };
                }
            }
        }
        self.last_pitch = Some(pitch as f32);
    }

    fn note_on(&mut self, channel: u8, pitch: u8, velocity: u8) {
        if self.s.sequencer.on {
            if let Some(k) = self.s.sequencer.clip_for(pitch) {
                self.seq_stop();
                self.seq.clip = Some(k);
                self.seq.key = pitch;
                self.seq.fresh = true;
                return;
            }
            if self.seq.clip.is_some() {
                self.seq.transpose = (pitch as i32 - self.s.sequencer.root as i32).clamp(-48, 48) as i8;
                return;
            }
        }
        let pitch = self.s.keyboard.map(pitch);
        if !self.s.arp.on {
            return self.play_on(channel, pitch, velocity);
        }
        let a = &mut self.arp;
        if a.down == 0 && self.s.arp.latch {
            a.keys.clear();
        }
        a.down += 1;
        if a.keys.is_empty() {
            a.fresh = true;
        }
        if !a.keys.iter().any(|k| k.0 == pitch) && a.keys.len() < a.keys.capacity() {
            a.keys.push((pitch, velocity));
        }
    }

    fn note_off(&mut self, channel: u8, pitch: u8) {
        if self.seq.clip.is_some() && self.s.sequencer.on {
            if pitch == self.seq.key {
                self.seq_stop();
            }
            if self.s.sequencer.clip_for(pitch).is_some() || pitch != self.seq.key {
                return;
            }
        }
        let pitch = self.s.keyboard.map(pitch);
        if !self.s.arp.on {
            return self.play_off(channel, pitch);
        }
        let a = &mut self.arp;
        a.down = a.down.saturating_sub(1);
        if !self.s.arp.latch {
            a.keys.retain(|k| k.0 != pitch);
        }
        if a.keys.is_empty() {
            self.arp_release();
        }
    }

    fn seq_stop(&mut self) {
        self.seq.clip = None;
        self.seq.transpose = 0;
        let mut sounding = std::mem::take(&mut self.seq.sounding);
        for &(p, _) in &sounding {
            self.play_off(0, p);
        }
        sounding.clear();
        self.seq.sounding = sounding;
    }

    fn seq_fire(&mut self, k: usize) {
        let step = self.seq.step;
        let base = self.s.sequencer.root as i32 + self.seq.transpose as i32;
        let notes = &self.s.sequencer.clips[k].notes;
        for i in 0..notes.len() {
            let n = self.s.sequencer.clips[k].notes[i];
            if n.step != step || self.seq.sounding.len() >= self.seq.sounding.capacity() {
                continue;
            }
            let pitch = self.s.keyboard.map((base + n.pitch as i32).clamp(0, 127) as u8);
            self.play_on(0, pitch, n.velocity.max(1));
            self.seq.sounding.push((pitch, n.length.max(1)));
        }
    }

    /// Step the playing clip on by `n` frames, letting notes go at their ends and starting
    /// those on each new step.
    fn seq_tick(&mut self, n: usize) {
        let Some(k) = self.seq.clip.filter(|_| self.s.sequencer.on) else {
            if !self.seq.sounding.is_empty() {
                self.seq_stop();
            }
            return;
        };
        let steps = self.s.sequencer.clips[k].steps.clamp(1, CLIP_STEPS);
        let step_len = self.s.sequencer.rate.max(1.0 / 64.0) as f64 * 60.0 / self.bpm as f64 * self.rate as f64;
        if self.seq.fresh {
            self.seq.fresh = false;
            self.seq.pos = 0.0;
            self.seq.step = 0;
            self.seq_fire(k);
        }
        if self.seq.pos >= step_len {
            self.seq.pos -= step_len;
            self.seq.step = (self.seq.step + 1) % steps;
            let mut i = 0;
            while i < self.seq.sounding.len() {
                let (p, left) = self.seq.sounding[i];
                if left <= 1 {
                    self.seq.sounding.swap_remove(i);
                    self.play_off(0, p);
                } else {
                    self.seq.sounding[i].1 = left - 1;
                    i += 1;
                }
            }
            self.seq_fire(k);
        }
        self.seq.pos += n as f64;
    }

    fn arp_release(&mut self) {
        let mut playing = std::mem::take(&mut self.arp.playing);
        for &p in &playing {
            self.play_off(0, p);
        }
        playing.clear();
        self.arp.playing = playing;
    }

    /// The notes of step `step`: one, or every key at once for a chord.
    fn arp_fire(&mut self) {
        let arp = self.s.arp;
        let mut seq = std::mem::take(&mut self.arp.seq);
        seq.clear();
        let octaves = (arp.octaves as usize).clamp(1, 8);
        let mut sorted = [(0u8, 0u8); 64];
        let n = self.arp.keys.len().min(64);
        sorted[..n].copy_from_slice(&self.arp.keys[..n]);
        if arp.mode != ArpMode::Played {
            sorted[..n].sort_unstable();
        }
        let step = self.arp.step;
        if arp.mode == ArpMode::Chord {
            let up = (step % octaves) as u8 * 12;
            seq.extend(sorted[..n].iter().map(|&(p, v)| (p.saturating_add(up).min(127), v)));
        } else {
            for o in 0..octaves {
                for &(p, v) in &sorted[..n] {
                    if seq.len() < seq.capacity() / 2 {
                        seq.push((p.saturating_add(o as u8 * 12).min(127), v));
                    }
                }
            }
            let len = seq.len();
            if matches!(arp.mode, ArpMode::UpDown | ArpMode::DownUp) && len > 2 {
                for i in (1..len - 1).rev() {
                    seq.push(seq[i]);
                }
            }
            if matches!(arp.mode, ArpMode::Down | ArpMode::DownUp) {
                seq.reverse();
            }
            let at = match arp.mode {
                ArpMode::Random => ((random(&mut self.seed) * seq.len() as f32) as usize).min(seq.len().saturating_sub(1)),
                _ => step % seq.len().max(1),
            };
            if let Some(&one) = seq.get(at) {
                seq.clear();
                seq.push(one);
            }
        }
        for &(p, v) in &seq {
            self.play_on(0, p, v);
            if self.arp.playing.len() < self.arp.playing.capacity() {
                self.arp.playing.push(p);
            }
        }
        self.arp.seq = seq;
        self.arp.gated = false;
    }

    /// Move the arpeggiator on `n` frames, ending and starting its notes on the way.
    fn arp_tick(&mut self, n: usize) {
        let arp = self.s.arp;
        if !arp.on || self.arp.keys.is_empty() {
            if !self.arp.playing.is_empty() {
                self.arp_release();
            }
            return;
        }
        let step_len = arp.rate.max(1.0 / 64.0) as f64 * 60.0 / self.bpm as f64 * self.rate as f64;
        let len = |step: usize| step_len * (1.0 + arp.swing.clamp(0.0, 1.0) as f64 * 0.5 * if step.is_multiple_of(2) { 1.0 } else { -1.0 });
        if self.arp.fresh {
            self.arp.fresh = false;
            self.arp.pos = 0.0;
            self.arp.step = 0;
            self.arp_release();
            self.arp_fire();
        }
        let this = len(self.arp.step);
        if !self.arp.gated && self.arp.pos >= this * arp.gate.clamp(0.05, 1.0) as f64 {
            self.arp.gated = true;
            if arp.gate < 1.0 {
                self.arp_release();
            }
        }
        if self.arp.pos >= this {
            self.arp.pos -= this;
            self.arp.step += 1;
            self.arp_release();
            self.arp_fire();
        }
        self.arp.pos += n as f64;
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
        let slot = (0..poly)
            .find(|&i| !self.voices[i].active())
            .or_else(|| (0..poly).filter(|&i| !self.voices[i].held).min_by_key(|&i| self.voices[i].age))
            .unwrap_or_else(|| (0..poly).min_by_key(|&i| self.voices[i].age).unwrap_or(0));
        let from = if glide_always { self.last_pitch } else { None };
        self.start_voice(slot, channel, pitch, velocity, from, true);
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
        let sustain = self.ctl.sustain;
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch && v.channel == channel) {
            v.held = false;
            if sustain {
                v.sustained = true;
            } else {
                v.release();
            }
        }
    }

    fn set_sustain(&mut self, on: bool) {
        self.ctl.sustain = on;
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
        self.seq.clip = None;
        self.seq.sounding.clear();
        self.held.clear();
        self.arp.keys.clear();
        self.arp.playing.clear();
        self.arp.down = 0;
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.sustained = false;
            v.release();
        }
    }

    /// Play a note, controller or bend. Channels 2 to 16 are MPE members.
    pub fn message(&mut self, [status, a, b]: [u8; 3]) {
        let (a, b) = (a & 0x7F, b & 0x7F);
        let ch = status & 0x0F;
        let m = &mut self.members[ch as usize];
        let bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0;
        match status & 0xF0 {
            0x90 if b > 0 => self.note_on(ch, a, b),
            0x80 | 0x90 => self.note_off(ch, a),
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

    /// Add `out.len() / 2` frames into interleaved stereo `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        for block in out.chunks_mut(CTRL * 2) {
            self.block(block);
        }
    }

    fn block(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        let h = n as f32 / self.rate;
        let lfos = self.s.lfos.len().min(LFOS);
        for k in 0..lfos {
            if self.s.lfos[k].mode == LfoMode::Free {
                let hz = self.lfo_hz(k, &self.base);
                self.free[k].tick(&self.s.lfos[k], hz, 0.0, h, false);
            }
        }
        self.arp_tick(n);
        self.seq_tick(n);
        let global = self.ctl.volume * self.ctl.expression;
        let mut voices = std::mem::take(&mut self.voices);
        let mut bus = std::mem::take(&mut self.bus);
        for b in bus.iter_mut() {
            b[..n * 2].fill(0.0);
        }
        for v in voices.iter_mut().filter(|v| v.active()) {
            self.voice_block(v, &mut bus, n, h, global);
        }
        self.voices = voices;
        self.modulate_racks();
        let [main, b1, b2] = &mut bus;
        for (k, b) in [(1, b1), (2, b2)] {
            self.run_rack(k, &mut b[..n * 2]);
            let to = if self.s.effects.to_main[k - 1] { &mut main[..n * 2] } else { &mut *out };
            to.iter_mut().zip(&b[..n * 2]).for_each(|(o, x)| *o += x);
        }
        self.run_rack(0, &mut main[..n * 2]);
        out.iter_mut().zip(&main[..n * 2]).for_each(|(o, x)| *o += x);
        self.bus = bus;
    }

    fn run_rack(&mut self, k: usize, buf: &mut [f32]) {
        let split = self.s.effects.splits[k];
        if split == Split::Off {
            for (fx, r) in self.racks[k].iter_mut().zip(&self.s.effects.racks[k]) {
                if r.on {
                    fx.process(buf);
                }
            }
            return;
        }
        let sp = &mut self.splitters[k];
        sp.split(buf);
        let n = buf.len();
        for (fx, r) in self.racks[k].iter_mut().zip(&self.s.effects.racks[k]) {
            if r.on {
                fx.process(&mut sp.lanes[split.lane(r.lane)][..n]);
            }
        }
        sp.join(buf);
    }

    fn source(&self, v: &Voice, s: ModSource) -> f32 {
        let m = self.members[v.channel as usize];
        match s {
            ModSource::Velocity => v.velocity,
            ModSource::Note => v.pitch as f32 / 127.0,
            ModSource::ModWheel => self.ctl.wheel,
            ModSource::Aftertouch => self.ctl.pressure.max(m.pressure),
            ModSource::PitchBend => (self.ctl.bend + m.bend / daw_core::expression::PITCH_RANGE).clamp(-1.0, 1.0),
            ModSource::Timbre => m.timbre,
            ModSource::Random => v.random,
            ModSource::Env(i) => v.envs.get(i as usize).map_or(0.0, |e| e.level),
            ModSource::Lfo(i) => match self.s.lfos.get(i as usize) {
                Some(l) if l.mode == LfoMode::Free => self.free[i as usize].value,
                Some(_) => v.lfos[i as usize].value,
                None => 0.0,
            },
            ModSource::Macro(i) => self.base.get(MACRO_START + i as usize).copied().unwrap_or(0.0),
            ModSource::Osc(_) | ModSource::Filter(_) => {
                let b = audio_buf(v, s);
                (b.iter().map(|x| x * x).sum::<f32>() / CTRL as f32).sqrt() * std::f32::consts::SQRT_2
            }
        }
    }

    /// What link `r` adds, in its target's range from 0 to 1, for voice `v`.
    fn route_value(&self, v: &Voice, r: &Route) -> f32 {
        let mut x = self.source(v, r.source);
        if !r.source.bipolar() && r.bipolar {
            x = 2.0 * x - 1.0;
        }
        if r.curve != 0.0 {
            x = x.signum() * curve(x.abs(), r.curve);
        }
        if let Some(aux) = r.aux {
            x *= self.source(v, aux);
        }
        r.amount * x
    }

    /// The audio routes' offset to parameter `target` at each frame, in its normalised units.
    fn audio_offsets(&self, v: &Voice, target: usize, n: usize) -> Option<[f32; CTRL]> {
        let mut out: Option<[f32; CTRL]> = None;
        for r in self.audio_routes.iter().filter(|r| r.target as usize == target) {
            let src = audio_buf(v, r.source);
            let scale = r.amount * r.aux.map_or(1.0, |a| self.source(v, a));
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
                        let now = param.normalise(b.get(p).unwrap_or(param.default));
                        b.set(p, param.denormalise((now + self.route_value(&self.voices[newest], r)).clamp(0.0, 1.0)));
                        touched = true;
                    }
                }
                if touched {
                    self.racks[k][i].configure(&b);
                }
            }
        }
    }

    fn voice_block(&mut self, v: &mut Voice, outs: &mut [Vec<f32>; 3], n: usize, h: f32, global: f32) {
        let rate = self.rate;
        for (e, run) in v.envs.iter_mut().enumerate() {
            let t = &v.vals[ENV_START + e * ENV_PARAMS..ENV_START + (e + 1) * ENV_PARAMS];
            run.tick(&self.s.envs[e], t, h);
        }
        for k in 0..self.s.lfos.len().min(LFOS) {
            let l = &self.s.lfos[k];
            if l.mode != LfoMode::Free {
                let hz = self.lfo_hz(k, &v.vals);
                let rise = v.vals[LFO_START + k * LFO_PARAMS + 1];
                v.lfos[k].tick(l, hz, rise, h, l.mode == LfoMode::Envelope);
            }
        }
        let params = Synthesiser::params();
        v.vals = self.base;
        let mut acc = [0.0f32; PARAM_COUNT];
        for r in &self.routes {
            acc[r.target as usize] += self.route_value(v, r);
        }
        for r in &self.routes {
            let t = r.target as usize;
            v.vals[t] = params[t].denormalise(self.base_n[t] + acc[t]);
        }
        if self.s.glide > 0.0 && v.glide_p < 1.0 {
            v.glide_p = (v.glide_p + h / v.vals[GLIDE].max(1e-3)).min(1.0);
        }
        let m = self.members[v.channel as usize];
        let pitch = v.pitch_now() + self.ctl.bend * self.s.voicing.bend_range + m.bend;
        let vals = v.vals;

        let mut bufs = [[[0.0f32; 2]; CTRL]; 3];

        for o in 0..OSCS {
            let osc = &self.s.oscs[o];
            if !osc.on || !osc.plays(v.pitch, (v.velocity * 127.0).round() as u8) {
                continue;
            }
            let b = OSC_START + o * OSC_PARAMS;
            let units = (osc.unison as usize).clamp(1, UNISON);
            let note = pitch + osc.octave as f32 * 12.0 + vals[b + OSC_SEMITONES] + vals[b + OSC_FINE] / 100.0 + 12.0 * osc.ratio.clamp(0.0625, 16.0).log2();
            let (level, pan, detune, blend, width) = (vals[b + 1], vals[b + 2], vals[b + 5], vals[b + 6], vals[b + 7]);
            let mut dts = [0.0f32; UNISON];
            let mut gains = [[0.0f32; 2]; UNISON];
            let mut weights = [0.0f32; UNISON];
            let mut norm = 0.0;
            for j in 0..units {
                let spread = if units == 1 { 0.0 } else { 2.0 * j as f32 / (units - 1) as f32 - 1.0 };
                dts[j] = hz(note + spread * detune) / rate;
                let w = if units == 1 { 1.0 } else { 1.0 - spread.abs() * (1.0 - blend) };
                weights[j] = w;
                norm += w * w;
                let g = pan_gains(pan + spread * width);
                gains[j] = [g[0] * w * level, g[1] * w * level];
            }
            let norm = 1.0 / norm.max(1e-6).sqrt();
            for j in 0..units {
                weights[j] *= norm;
                gains[j][0] *= norm;
                gains[j][1] *= norm;
            }
            let (w0, w1) = (osc.warps[0], osc.warps[1]);
            let (a0, a1) = (vals[b + OSC_WARP], vals[b + OSC_WARP + 1]);
            let position = vals[b + OSC_POSITION];
            let src = if o == 0 { v.fm[OSCS - 1] } else { v.fm[o - 1] };
            let mut bend = [1.0f32; CTRL];
            let semis = self.audio_offsets(v, b + OSC_SEMITONES, n);
            let cents = self.audio_offsets(v, b + OSC_FINE, n);
            if semis.is_some() || cents.is_some() {
                let (ps, pf) = (&params[b + OSC_SEMITONES], &params[b + OSC_FINE]);
                for i in 0..n {
                    let st = semis.map_or(0.0, |x| x[i] * (ps.max - ps.min)) + cents.map_or(0.0, |x| x[i] * (pf.max - pf.min) / 100.0);
                    bend[i] = (st / 12.0).clamp(-8.0, 8.0).exp2();
                }
            }
            let mut mono = [0.0f32; CTRL];
            let run = &mut v.runs[o];
            match (osc.mode, self.audio[o].as_deref()) {
                (OscMode::Wavetable, _) => {
                    let sync = [(w0, a0), (w1, a1)].iter().map(|&(w, a)| if matches!(w, Warp::Sync | Warp::WindowSync) { 1.0 + a * 15.0 } else { 1.0 }).fold(1.0, f32::max);
                    let table = &self.tables[o];
                    let level_i = table.level(dts[units - 1] * sync);
                    let phases = &mut v.phases[o];
                    for i in 0..n {
                        let s = src[i];
                        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                        for j in 0..units {
                            let t0 = phases[j];
                            let t1 = warp_phase(w0, a0, t0, s);
                            let t2 = warp_phase(w1, a1, t1, s);
                            let mut x = table.read(level_i, position, t2);
                            x = warp_out(w0, a0, t0, x, s);
                            x = warp_out(w1, a1, t0, x, s);
                            m += x * weights[j];
                            l += x * gains[j][0];
                            r += x * gains[j][1];
                            let p = t0 + dts[j] * bend[i];
                            phases[j] = p - p.floor();
                        }
                        mono[i] = m;
                        send(&mut bufs, osc.send, i, l, r);
                    }
                }
                (OscMode::Multisample, _) => {
                    if let Some(z) = run.zone.and_then(|k| self.zones[o].get(k)) {
                        let a = &z.audio;
                        let len = a.len() as f64;
                        let root = hz(z.region.root as f32 - z.region.tune / 100.0);
                        let gain = daw_core::mix::db_to_gain(z.region.gain_db);
                        let looped = z.region.looped;
                        let (ls, le) = match z.region.loop_frames {
                            Some([a, b]) if looped => (a as f64, (b as f64).min(len)),
                            _ => (0.0, len),
                        };
                        let span = (le - ls).max(1.0);
                        for i in 0..n {
                            let s = src[i];
                            let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                            for j in 0..units {
                                let head = run.heads[j];
                                if head < 0.0 {
                                    continue;
                                }
                                let x = a.at(head);
                                let (x0, x1) = (warp_out(w1, a1, 0.0, warp_out(w0, a0, 0.0, x[0] * gain, s), s), warp_out(w1, a1, 0.0, warp_out(w0, a0, 0.0, x[1] * gain, s), s));
                                m += 0.5 * (x0 + x1) * weights[j];
                                l += x0 * gains[j][0];
                                r += x1 * gains[j][1];
                                let mut next = head + (dts[j] * bend[i] * rate / root * a.rate / rate) as f64;
                                if looped && next >= le {
                                    next = ls + (next - le) % span;
                                } else if next >= len {
                                    next = -1.0;
                                }
                                run.heads[j] = next;
                            }
                            mono[i] = m;
                            send(&mut bufs, osc.send, i, l, r);
                        }
                    }
                }
                (_, None) => {}
                (OscMode::Sample, Some(a)) => {
                    let len = a.len() as f64;
                    let root = hz(osc.root as f32);
                    let loop_len = (len - run.start).max(1.0);
                    for i in 0..n {
                        let s = src[i];
                        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                        for j in 0..units {
                            let head = run.heads[j];
                            if head < 0.0 {
                                continue;
                            }
                            let x = a.at(head);
                            let (x0, x1) = (warp_out(w1, a1, 0.0, warp_out(w0, a0, 0.0, x[0], s), s), warp_out(w1, a1, 0.0, warp_out(w0, a0, 0.0, x[1], s), s));
                            m += 0.5 * (x0 + x1) * weights[j];
                            l += x0 * gains[j][0];
                            r += x1 * gains[j][1];
                            let mut next = head + (dts[j] * bend[i] * rate / root * a.rate / rate) as f64;
                            if next >= len {
                                next = if osc.looped { run.start + (next - len) % loop_len } else { -1.0 };
                            }
                            run.heads[j] = next;
                        }
                        mono[i] = m;
                        send(&mut bufs, osc.send, i, l, r);
                    }
                }
                (OscMode::Granular, Some(a)) => {
                    let len = a.len() as f64;
                    let grain_len = (vals[b + OSC_GRAIN] * 0.001 * rate).max(16.0);
                    let density = vals[b + OSC_DENSITY].max(1.0);
                    let (spray, spread) = (vals[b + OSC_SPRAY], vals[b + OSC_GRAIN_PITCH]);
                    let step = (hz(note) / hz(osc.root as f32) * a.rate / rate) as f64;
                    run.scan = (run.scan + (vals[b + OSC_SCAN] * n as f32 * a.rate / rate) as f64).rem_euclid(len.max(1.0));
                    let base = position as f64 * len + run.scan;
                    let gain = level / density.sqrt();
                    for (i, out_m) in mono.iter_mut().enumerate().take(n) {
                        run.spawn -= 1.0;
                        if run.spawn <= 0.0 {
                            run.spawn += grain_len / density;
                            if let Some(g) = run.grains.iter_mut().find(|g| !g.on) {
                                let (r1, r2, r3) = (random(&mut self.seed), random(&mut self.seed), random(&mut self.seed));
                                let p = pan_gains(pan + (r3 * 2.0 - 1.0) * width * 0.5);
                                *g = Grain {
                                    on: true,
                                    pos: base + (r1 as f64 - 0.5) * spray as f64 * 0.5 * len,
                                    step: step * (((r2 * 2.0 - 1.0) * spread) / 12.0).exp2() as f64,
                                    age: 0.0,
                                    len: grain_len,
                                    pan: [p[0] * gain, p[1] * gain],
                                };
                            }
                        }
                        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                        for g in run.grains.iter_mut().filter(|g| g.on) {
                            let w = osc.window.at(g.age / g.len);
                            let x = a.at(g.pos);
                            l += x[0] * w * g.pan[0];
                            r += x[1] * w * g.pan[1];
                            m += 0.5 * (x[0] + x[1]) * w;
                            g.pos += g.step;
                            g.age += 1.0;
                            g.on = g.age < g.len;
                        }
                        *out_m = m / density.sqrt();
                        send(&mut bufs, osc.send, i, l, r);
                    }
                }
                (OscMode::Spectral, Some(a)) => {
                    let Some(sp) = self.spectra[o].as_deref() else { continue };
                    run.frame += vals[b + OSC_SCAN] * n as f32 * a.rate / rate / audio::HOP as f32;
                    let phases = &mut v.phases[o];
                    for i in 0..n {
                        if run.hop >= SPEC_HOP {
                            run.hop = 0;
                            let [old, new] = &mut run.cycles;
                            old.copy_from_slice(new);
                            let cut = Cut { frame: position * (sp.count - 1) as f32 + run.frame, f0: hz(note), shift: vals[b + OSC_SHIFT], lo: vals[b + OSC_LOW], hi: vals[b + OSC_HIGH], top: rate * 0.45 };
                            self.spec.cycle(sp, &cut, new);
                        }
                        let t = run.hop as f32 / SPEC_HOP as f32;
                        run.hop += 1;
                        let s = src[i];
                        let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                        for j in 0..units {
                            let p0 = phases[j];
                            let x0 = read_cycle(&run.cycles[0], p0);
                            let mut x = x0 + (read_cycle(&run.cycles[1], p0) - x0) * t;
                            x = warp_out(w1, a1, p0, warp_out(w0, a0, p0, x, s), s);
                            m += x * weights[j];
                            l += x * gains[j][0];
                            r += x * gains[j][1];
                            let p = p0 + dts[j] * bend[i];
                            phases[j] = p - p.floor();
                        }
                        mono[i] = m;
                        send(&mut bufs, osc.send, i, l, r);
                    }
                }
            }
            v.fm[o] = mono;
        }

        if self.s.sub.on {
            let sub = &self.s.sub;
            let dt = hz(pitch - 12.0 * sub.octave.min(2) as f32) / rate;
            let g = pan_gains(vals[SUB_START + 1]);
            let level = vals[SUB_START];
            for i in 0..n {
                let x = sub_wave(sub.shape, v.sub_phase, dt) * level;
                v.sub_phase = (v.sub_phase + dt).fract();
                send(&mut bufs, sub.send, i, x * g[0], x * g[1]);
            }
        }

        if self.s.noise.on {
            let noise = &self.s.noise;
            let g = pan_gains(vals[NOISE_START + 1]);
            let level = vals[NOISE_START];
            for i in 0..n {
                let white = random(&mut self.seed) * 2.0 - 1.0;
                let st = &mut v.noise;
                let x = match noise.colour {
                    NoiseColour::White => white,
                    NoiseColour::Pink => {
                        st[0] = 0.99765 * st[0] + white * 0.099046;
                        st[1] = 0.963 * st[1] + white * 0.2965164;
                        st[2] = 0.57 * st[2] + white * 1.0526913;
                        (st[0] + st[1] + st[2] + white * 0.1848) * 0.25
                    }
                    NoiseColour::Brown => {
                        st[3] = (st[3] + white * 0.04).clamp(-1.0, 1.0) * 0.998;
                        st[3] * 2.5
                    }
                    NoiseColour::Crackle => {
                        if white.abs() > 0.9985 { white.signum() } else { 0.0 }
                    }
                };
                let x = x * level;
                send(&mut bufs, noise.send, i, x * g[0], x * g[1]);
            }
        }

        let [mut a, mut bb, direct] = bufs;
        let tune = |k: usize, by: f32| {
            let f = &self.s.filters[k];
            let b = FILTER_START + k * FILTER_PARAMS;
            let fc = vals[b + FILTER_CUTOFF] * ((pitch - 60.0) / 12.0 * vals[b + 5]).exp2() * by;
            Tuned::new(f, fc, vals[b + 1], vals[b + 2], vals[b + 3], vals[b + 4], rate)
        };
        let (fa, fb) = (self.s.filters[0].on, self.s.filters[1].on);
        if fa {
            let swept = self.audio_offsets(v, FILTER_START + FILTER_CUTOFF, n);
            filter_run(&mut v.filters[0], &mut a[..n], swept.as_ref(), |by| tune(0, by));
            keep(&mut v.filt[0], &a[..n]);
        }
        let swept = if fb { self.audio_offsets(v, FILTER_START + FILTER_PARAMS + FILTER_CUTOFF, n) } else { None };
        match self.s.routing {
            FilterRouting::Serial => {
                for i in 0..n {
                    bb[i][0] += a[i][0];
                    bb[i][1] += a[i][1];
                }
                if fb {
                    filter_run(&mut v.filters[1], &mut bb[..n], swept.as_ref(), |by| tune(1, by));
                }
            }
            FilterRouting::Parallel => {
                if fb {
                    filter_run(&mut v.filters[1], &mut bb[..n], swept.as_ref(), |by| tune(1, by));
                }
            }
        }
        if fb {
            keep(&mut v.filt[1], &bb[..n]);
        }

        let vs = self.s.voicing.velocity.clamp(0.0, 1.0);
        let target = v.envs[0].level * (1.0 - vs + vs * v.velocity * v.velocity) * daw_core::mix::db_to_gain(vals[GAIN]) * global * 0.5;
        let step = (target - v.amp) / n as f32;
        let parallel = self.s.routing == FilterRouting::Parallel;
        let to = self.s.effects.outs.map(|b| b as usize);
        let mut used = [false; 3];
        used[to[1]] = true;
        used[to[2]] = true;
        if parallel {
            used[to[0]] = true;
        }
        for i in 0..n {
            v.amp += step;
            let mut acc = [[0.0f32; 2]; 3];
            if parallel {
                acc[to[0]][0] += a[i][0];
                acc[to[0]][1] += a[i][1];
            }
            acc[to[1]][0] += bb[i][0];
            acc[to[1]][1] += bb[i][1];
            acc[to[2]][0] += direct[i][0];
            acc[to[2]][1] += direct[i][1];
            for k in 0..3 {
                if used[k] {
                    outs[k][2 * i] += soft(acc[k][0] * v.amp * 0.5) * 2.0;
                    outs[k][2 * i + 1] += soft(acc[k][1] * v.amp * 0.5) * 2.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut s = Synthesiser::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = false;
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
        let level = |outs: [Bus; 3], to_main: bool, rack: usize| {
            let mut s = Synthesiser::default();
            s.effects.outs = outs;
            s.effects.to_main = [to_main; 2];
            s.effects.racks[rack].push(quiet);
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 60, 100]);
            peak(&run(&mut e, 0.3)[4800..])
        };
        let loud = level([Bus::Main; 3], true, 1);
        assert!(loud > 0.05, "nothing on bus 1 leaves the sound alone: {loud}");
        assert!(level([Bus::Bus1; 3], false, 1) < loud * 0.01, "bus 1's rack turns it down");
        assert!(level([Bus::Bus1; 3], true, 0) < loud * 0.01, "and bus 1 feeds the main rack");
        assert!(level([Bus::Main, Bus::Main, Bus::Bus2], false, 2) > loud * 0.5, "only the direct part goes to bus 2, and it has none");

        let mut s = Synthesiser::default();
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
    fn the_arpeggiator_climbs_its_octaves_in_time_and_stops_or_latches() {
        let mut s = Synthesiser { arp: Arp { on: true, rate: 0.25, octaves: 2, gate: 0.5, ..Arp::default() }, ..Synthesiser::default() };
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

        s.arp = Arp { on: true, mode: ArpMode::Chord, latch: true, ..s.arp };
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
        let mut s = Synthesiser::default();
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
            let mut s = Synthesiser::default();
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
        let render = |f: &dyn Fn(&mut Synthesiser)| {
            let mut s = Synthesiser::default();
            s.oscs[0].position = 0.0;
            s.oscs[0].random_phase = false;
            s.oscs[1] = Osc { on: true, level: 0.0, position: 0.0, random_phase: false, ..s.oscs[1] };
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
        let mut s = Synthesiser::default();
        s.sequencer.on = true;
        s.sequencer.rate = 0.25;
        let clip = &mut s.sequencer.clips[2];
        clip.steps = 4;
        clip.toggle(0, 0, 100);
        clip.toggle(2, 7, 100);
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
    fn a_split_rack_sums_back_flat_and_works_on_each_part_alone() {
        use daw_core::fx::{Builtin, Utility};
        let tone = |hz: f32, i: usize| (i as f32 * std::f32::consts::TAU * hz / RATE).sin();
        let run_split = |split: Split, lanes: &[(u8, f32)], l: f32, r: f32, hz: f32| {
            let mut s = Synthesiser::default();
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
    fn an_eq_and_a_multiband_in_a_rack_shape_the_sound() {
        use daw_core::fx::Builtin;
        let level = |kind: &str, cut: bool| {
            let mut s = Synthesiser::default();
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
    fn a_ratio_multiplies_the_pitch_and_crush_steps_the_wave() {
        let mut s = Synthesiser::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = false;
        s.oscs[0].ratio = 1.5;
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let c = crossings(&run(&mut e, 0.5)[24_000..]);
        assert!((c as f32 - 660.0 * 0.25).abs() <= 2.0, "{c}");
        let stepped = (0..1000).map(|i| warp_phase(Warp::Crush, 0.9, i as f32 / 1000.0, 0.0)).collect::<Vec<_>>();
        assert!(stepped.windows(2).filter(|w| w[0] != w[1]).count() < 10);
        assert!((warp_out(Warp::Drive, 1.0, 0.0, 1.0, 0.0) - 1.0).abs() < 1e-5, "full scale stays full scale");
    }

    #[test]
    fn an_oscillator_is_silent_outside_its_keys_and_velocities() {
        let mut s = Synthesiser::default();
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
        let mut s = Synthesiser::default();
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
        let mut s = Synthesiser::default();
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
            let mut s = Synthesiser::default();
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
        let mut s = Synthesiser::default();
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
        let mut poly = Synthesiser::default();
        poly.voicing.polyphony = 2;
        let mut e = SynthEngine::new(&poly, RATE);
        for p in [60, 64, 67] {
            e.message([0x90, p, 100]);
        }
        assert_eq!(e.sounding(), 2);
    }

    #[test]
    fn every_filter_and_warp_stays_finite() {
        for kind in FilterKind::ALL {
            for warp in Warp::ALL {
                let mut s = Synthesiser::default();
                s.oscs[0].warps = [warp, Warp::Off];
                s.oscs[0].warp_amounts = [0.7, 0.0];
                s.oscs[1].on = true;
                s.oscs[1].table = Table::Fm;
                s.filters[0] = Filter { on: true, kind, resonance: 0.9, drive: 0.5, ..Filter::default() };
                s.sub.on = true;
                s.noise.on = true;
                s.noise.colour = NoiseColour::Pink;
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

    fn audio_osc(mode: OscMode) -> Synthesiser {
        let mut s = Synthesiser::default();
        s.filters[0].on = false;
        s.oscs[0] = Osc { on: true, mode, root: 57, looped: true, position: 0.0, random_phase: false, ..Osc::default() };
        s
    }

    #[test]
    fn a_sample_an_octave_above_its_root_plays_at_double_speed() {
        let s = audio_osc(OscMode::Sample);
        let mut e = SynthEngine::with_audio(&s, RATE, [Some(tone(220.0, 0.5)), None, None]);
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 1.0);
        let c = crossings(&out[48_000..72_000]);
        assert!((c as f32 - 440.0 * 0.25).abs() <= 3.0, "{c}");
        let mut once = s.clone();
        once.oscs[0].looped = false;
        let mut e = SynthEngine::with_audio(&once, RATE, [Some(tone(220.0, 0.1)), None, None]);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out[48_000..]) < 1e-6, "stops at its end");
    }

    #[test]
    fn spectral_plays_the_note_and_granular_layers_grains() {
        let s = audio_osc(OscMode::Spectral);
        let mut e = SynthEngine::with_audio(&s, RATE, [Some(tone(440.0, 1.0)), None, None]);
        e.message([0x90, 45, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05, "{}", peak(&out));
        let mono: Vec<f32> = out[12_000..36_000].chunks(2).map(|f| f[0]).collect();
        let period = tables::pitch_period(&mono, RATE).unwrap();
        assert!((RATE / period - 110.0).abs() < 2.0, "{}", RATE / period);
        let mut g = audio_osc(OscMode::Granular);
        g.oscs[0].density = 8.0;
        g.oscs[0].spray = 0.5;
        let mut e = SynthEngine::with_audio(&g, RATE, [Some(tone(440.0, 1.0)), None, None]);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05 && out.iter().all(|v| v.is_finite()));
        let mut missing = SynthEngine::new(&g, RATE);
        missing.message([0x90, 57, 100]);
        assert!(peak(&run(&mut missing, 0.1)) < 1e-9, "no file, no sound");
    }
}
