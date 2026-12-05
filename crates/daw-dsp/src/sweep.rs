//! The chorus, flanger and phaser, on one engine: a delay line read between samples and swept
//! for the chorus and flanger, a chain of all-pass stages swept for the phaser, both moved by
//! an LFO and an envelope follower.

use daw_core::fx::{CHORUS_FAST, CHORUS_VOICES, Chorus, ChorusMode, ChorusVoice, FLANGER_TZ_MS, Flanger, PHASER_STAGES, Phaser, lfo_hz};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{PI, TAU};

/// How many readings a sweeping effect gives the display: the envelope, each side's sweep, the
/// LFO's turn and each chorus voice's.
pub const SWEEP_READINGS: usize = 4 + CHORUS_VOICES;
/// The envelope follower's floor, in dB below full scale.
const ENV_RANGE: f32 = 48.0;
/// How long a sweep takes to glide to where a change of setting puts it, in seconds.
const GLIDE: f32 = 0.004;
/// How often the phaser works out its stages again, in frames.
const PHASER_TICK: usize = 8;

/// A delay line read between samples on a four point Hermite curve, so a swept delay keeps
/// its highs.
pub(crate) struct ModLine {
    buf: Box<[f32]>,
    at: usize,
}

impl ModLine {
    pub(crate) fn new(len: usize) -> ModLine {
        ModLine { buf: vec![0.0; len.max(8)].into_boxed_slice(), at: 0 }
    }

    #[inline]
    pub(crate) fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % self.buf.len();
        self.buf[self.at] = x;
    }

    /// The sound `delay` samples before the newest pushed.
    #[inline]
    pub(crate) fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len();
        let d = delay.clamp(0.0, (n - 4) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let at = |k: usize| self.buf[(self.at + n - k) % n];
        let (y0, y1, y2) = (at(i), at(i + 1), at(i + 2));
        let ym1 = if i == 0 { y0 } else { at(i - 1) };
        let c1 = 0.5 * (y1 - ym1);
        let c2 = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let c3 = 0.5 * (y2 - ym1) + 1.5 * (y0 - y1);
        ((c3 * f + c2) * f + c1) * f + y0
    }
}

/// How loud the input is, 0 at the floor to 1 at full scale, rising and falling at its times.
#[derive(Clone, Copy, Default)]
struct Follower {
    level: f32,
    rise: f32,
    fall: f32,
}

impl Follower {
    fn set(&mut self, attack_ms: f32, release_ms: f32, rate: f32) {
        let k = |ms: f32| 1.0 - (-1.0 / (ms.max(0.05) * 0.001 * rate)).exp();
        (self.rise, self.fall) = (k(attack_ms), k(release_ms));
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let target = ((20.0 * x.max(1e-6).log10() + ENV_RANGE) / ENV_RANGE).clamp(0.0, 1.0);
        let k = if target > self.level { self.rise } else { self.fall };
        self.level += (target - self.level) * k;
        self.level
    }
}

fn glide(rate: f32) -> f32 {
    1.0 - (-1.0 / (GLIDE * rate)).exp()
}

#[inline]
fn step(phase: f32, hz: f32, rate: f32) -> f32 {
    (phase + hz / rate).fract()
}

/// A one pole low pass, for the chorus's loop.
#[derive(Clone, Copy, Default)]
struct OnePole {
    z: f32,
}

impl OnePole {
    #[inline]
    fn low(&mut self, x: f32, k: f32) -> f32 {
        self.z += k * (x - self.z);
        self.z
    }
}

fn pole(hz: f32, rate: f32) -> f32 {
    1.0 - (-TAU * hz.min(rate * 0.45) / rate).exp()
}

/// The left and right gains of a voice at `pan`.
fn balance(pan: f32) -> [f32; 2] {
    [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)]
}

/// How much of the other voice each side of the dimension hears, turned over, at full width.
const DIMENSION_CROSS: f32 = 0.35;
/// The longest a chorus voice reads back, in seconds.
const CHORUS_SECS: f32 = 0.075;

pub struct ChorusFx {
    s: Chorus,
    rate: f32,
    hz: f32,
    lines: [ModLine; 2],
    voices: [ChorusVoice; CHORUS_VOICES],
    n: usize,
    gains: [[f32; 2]; CHORUS_VOICES],
    /// Each side's level for the voices summed, by their power, and what scales that down to
    /// the most they can reach together, which keeps the feedback below one.
    norm: [f32; 2],
    back: [f32; 2],
    phases: [f32; CHORUS_VOICES],
    fast: f32,
    master: f32,
    low: [OnePole; 2],
    high: [OnePole; 2],
    last: [f32; 2],
}

impl ChorusFx {
    pub(crate) fn new(rate: f32) -> Self {
        let len = (CHORUS_SECS * rate) as usize + 8;
        let mut fx = ChorusFx {
            s: Chorus::default(),
            rate,
            hz: 0.0,
            lines: [ModLine::new(len), ModLine::new(len)],
            voices: [ChorusVoice::default(); CHORUS_VOICES],
            n: 1,
            gains: [[1.0; 2]; CHORUS_VOICES],
            norm: [1.0; 2],
            back: [1.0; 2],
            phases: [0.0; CHORUS_VOICES],
            fast: 0.0,
            master: 0.0,
            low: Default::default(),
            high: Default::default(),
            last: [0.0; 2],
        };
        fx.configure(&Chorus::default(), 120.0);
        fx.phases = std::array::from_fn(|v| fx.voices[v].phase);
        fx
    }

    pub(crate) fn configure(&mut self, s: &Chorus, bpm: f32) {
        let was = self.voices;
        self.s = *s;
        self.hz = lfo_hz(s.sync, s.rate_hz, s.rate_beats, bpm);
        self.voices = s.voices();
        self.n = s.voice_count();
        for v in 0..CHORUS_VOICES {
            self.phases[v] = (self.phases[v] + self.voices[v].phase - was[v].phase).rem_euclid(1.0);
            self.gains[v] = if s.mode == ChorusMode::Dimension { [1.0; 2] } else { balance(self.voices[v].pan) };
        }
        let cross = DIMENSION_CROSS * s.width.clamp(0.0, 1.0);
        for c in 0..2 {
            let g = self.gains[..self.n].iter().map(|g| g[c]);
            let power: f32 = g.clone().map(|g| g * g).sum();
            let most: f32 = g.sum();
            (self.norm[c], self.back[c]) = if s.mode == ChorusMode::Dimension { (1.0, 1.0 / (1.0 + cross)) } else { (1.0 / power.max(1e-6).sqrt(), power.sqrt() / most.max(1e-6)) };
        }
    }

    pub(crate) fn readings(&self, out: &mut [f32]) {
        out[3] = self.master;
        out[4..4 + CHORUS_VOICES].copy_from_slice(&self.phases);
    }

    pub(crate) fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let ms = self.rate * 0.001;
        let (kl, kh) = (pole(s.low_cut, self.rate), pole(s.high_cut, self.rate));
        let dimension = s.mode == ChorusMode::Dimension;
        let cross = DIMENSION_CROSS * s.width.clamp(0.0, 1.0);
        for f in buf.as_chunks_mut::<2>().0 {
            self.master = step(self.master, self.hz, self.rate);
            self.fast = step(self.fast, self.hz * CHORUS_FAST, self.rate);
            let fast = (self.fast * TAU).sin();
            let mut sum = [0.0f32; 2];
            if dimension {
                let mut taps = [[0.0f32; 2]; 2];
                for (v, tap) in taps.iter_mut().enumerate() {
                    self.phases[v] = step(self.phases[v], self.hz * self.voices[v].rate, self.rate);
                    let d = s.voice_delay(&self.voices[v], s.shape.at(self.phases[v]), fast) * ms;
                    *tap = [self.lines[0].read(d), self.lines[1].read(d)];
                }
                for c in 0..2 {
                    let (own, other) = if c == 0 { (taps[0][c], taps[1][c]) } else { (taps[1][c], taps[0][c]) };
                    sum[c] = own - cross * other;
                }
            } else {
                for v in 0..self.n {
                    self.phases[v] = step(self.phases[v], self.hz * self.voices[v].rate, self.rate);
                    let d = s.voice_delay(&self.voices[v], s.shape.at(self.phases[v]), fast) * ms;
                    for (c, out) in sum.iter_mut().enumerate() {
                        *out += self.lines[c].read(d) * self.gains[v][c];
                    }
                }
            }
            for c in 0..2 {
                let x = f[c];
                let high = self.high[c].low(sum[c] * self.norm[c], kh);
                let wet = high - self.low[c].low(high, kl);
                self.last[c] = wet * self.back[c];
                self.lines[c].push(x + self.last[c] * s.feedback);
                f[c] = x + (wet - x) * s.mix;
            }
        }
    }
}

pub struct FlangerFx {
    s: Flanger,
    rate: f32,
    hz: f32,
    /// What has been through the feedback loop, swept.
    lines: [ModLine; 2],
    /// The dry sound, held back while flanging through zero.
    dry: [ModLine; 2],
    lfo: f32,
    env: Follower,
    level: f32,
    pos: [f32; 2],
    fresh: bool,
    glide: f32,
    /// The dry sound's delay through zero, in samples.
    tz: f32,
}

impl FlangerFx {
    pub(crate) fn new(rate: f32) -> Self {
        let tz = (FLANGER_TZ_MS * 0.001 * rate).round();
        let len = (2.0 * tz) as usize + 16;
        FlangerFx {
            s: Flanger::default(),
            rate,
            hz: 0.0,
            lines: [ModLine::new(len), ModLine::new(len)],
            dry: [ModLine::new(tz as usize + 8), ModLine::new(tz as usize + 8)],
            lfo: 0.0,
            env: Follower::default(),
            level: 0.0,
            pos: [0.0; 2],
            fresh: true,
            glide: glide(rate),
            tz,
        }
    }

    pub(crate) fn configure(&mut self, s: &Flanger, bpm: f32) {
        self.s = *s;
        self.hz = lfo_hz(s.sync, s.rate_hz, s.rate_beats, bpm);
        self.env.set(s.env_attack_ms, s.env_release_ms, self.rate);
    }

    pub(crate) fn latency(&self) -> usize {
        if self.s.through_zero { self.tz as usize } else { 0 }
    }

    pub(crate) fn readings(&self, out: &mut [f32]) {
        out[..4].copy_from_slice(&[self.level, self.pos[0], self.pos[1], self.lfo]);
    }

    pub(crate) fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let ms = self.rate * 0.001;
        let sign = if s.invert { -1.0 } else { 1.0 };
        for f in buf.as_chunks_mut::<2>().0 {
            self.lfo = step(self.lfo, self.hz, self.rate);
            self.level = self.env.tick(f[0].abs().max(f[1].abs()));
            for c in 0..2 {
                let x = f[c];
                let to = s.sweep(s.shape.at(self.lfo + c as f32 * s.spread * 0.5), self.level);
                self.pos[c] = if self.fresh { to } else { self.pos[c] + (to - self.pos[c]) * self.glide };
                let off = s.offset_ms(self.pos[c]) * ms;
                let back = off.abs().max(1.0);
                let rec = self.lines[c].read(back - 1.0);
                let mut s_n = x + s.feedback * rec;
                if !s_n.is_finite() {
                    s_n = 0.0;
                }
                self.lines[c].push(s_n);
                let (wet, dry) = if s.through_zero {
                    self.dry[c].push(x);
                    (self.lines[c].read(self.tz + off), self.dry[c].read(self.tz))
                } else {
                    (rec, x)
                };
                f[c] = dry + (sign * wet - dry) * s.mix;
            }
            self.fresh = false;
        }
    }
}

pub struct PhaserFx {
    s: Phaser,
    rate: f32,
    hz: f32,
    lfo: f32,
    env: Follower,
    level: f32,
    octaves: [f32; 2],
    states: [[f32; PHASER_STAGES]; 2],
    coef: [[f32; PHASER_STAGES]; 2],
    last: [f32; 2],
    tick: usize,
    fresh: bool,
    glide: f32,
}

impl PhaserFx {
    pub(crate) fn new(rate: f32) -> Self {
        PhaserFx {
            s: Phaser::default(),
            rate,
            hz: 0.0,
            lfo: 0.0,
            env: Follower::default(),
            level: 0.0,
            octaves: [0.0; 2],
            states: [[0.0; PHASER_STAGES]; 2],
            coef: [[0.0; PHASER_STAGES]; 2],
            last: [0.0; 2],
            tick: 0,
            fresh: true,
            glide: 1.0 - (-(PHASER_TICK as f32) / (GLIDE * rate)).exp(),
        }
    }

    pub(crate) fn configure(&mut self, s: &Phaser, bpm: f32) {
        self.s = *s;
        self.hz = lfo_hz(s.sync, s.rate_hz, s.rate_beats, bpm);
        self.env.set(s.env_attack_ms, s.env_release_ms, self.rate);
    }

    pub(crate) fn readings(&self, out: &mut [f32]) {
        out[..4].copy_from_slice(&[self.level, self.octaves[0], self.octaves[1], self.lfo]);
    }

    pub(crate) fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let n = s.stage_count();
        for f in buf.as_chunks_mut::<2>().0 {
            self.lfo = step(self.lfo, self.hz, self.rate);
            self.level = self.env.tick(f[0].abs().max(f[1].abs()));
            if self.tick == 0 {
                for c in 0..2 {
                    let to = s.sweep_octaves(s.shape.at(self.lfo + c as f32 * s.spread * 0.5), self.level);
                    self.octaves[c] = if self.fresh { to } else { self.octaves[c] + (to - self.octaves[c]) * self.glide };
                    for (k, a) in self.coef[c].iter_mut().take(n).enumerate() {
                        *a = allpass_coef(s.stage_hz(self.octaves[c], k, n), self.rate);
                    }
                }
                self.fresh = false;
            }
            self.tick = (self.tick + 1) % PHASER_TICK;
            for c in 0..2 {
                let x = f[c];
                let mut v = x + self.last[c] * s.feedback;
                for (st, a) in self.states[c].iter_mut().zip(self.coef[c]).take(n) {
                    let y = a * v + *st;
                    *st = v - a * y;
                    v = y;
                }
                if !v.is_finite() {
                    self.states[c] = [0.0; PHASER_STAGES];
                    v = 0.0;
                }
                self.last[c] = v;
                f[c] = x + (v - x) * s.mix;
            }
        }
    }
}

fn allpass_coef(hz: f32, rate: f32) -> f32 {
    let w = (PI * hz.clamp(10.0, rate * 0.45) / rate).tan();
    (w - 1.0) / (w + 1.0)
}

fn to_db(h: C) -> f32 {
    20.0 * h.norm().max(1e-6).log10()
}

fn z1(hz: f32, rate: f32) -> C {
    let w = TAU * hz / rate;
    C::new(w.cos(), -w.sin())
}

/// What the flanger does at each of `freqs` with its sweep at `pos`, in dB.
pub fn flanger_response(f: &Flanger, pos: f32, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let off = f.offset_ms(pos) * 0.001 * rate;
    let back = off.abs().max(1.0);
    let sign = if f.invert { -1.0 } else { 1.0 };
    let wet_delay = if f.through_zero { off } else { back };
    freqs
        .iter()
        .map(|&hz| {
            let w = TAU * hz / rate;
            let wet = C::from_polar(sign, -w * wet_delay) / (C::new(1.0, 0.0) - C::from_polar(f.feedback, -w * back));
            to_db(C::new(1.0 - f.mix, 0.0) + wet * f.mix)
        })
        .collect()
}

/// What the phaser does at each of `freqs` with its notches moved `octaves`, in dB.
pub fn phaser_response(p: &Phaser, octaves: f32, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let n = p.stage_count();
    let coefs: Vec<f32> = (0..n).map(|k| allpass_coef(p.stage_hz(octaves, k, n), rate)).collect();
    let one = C::new(1.0, 0.0);
    freqs
        .iter()
        .map(|&hz| {
            let z = z1(hz, rate);
            let all = coefs.iter().fold(one, |h, &a| h * (z + a) / (one + z * a));
            let wet = all / (one - z * all * p.feedback);
            to_db(one * (1.0 - p.mix) + wet * p.mix)
        })
        .collect()
}

/// Where the phaser's notches fall with them moved `octaves`, without feedback: where the
/// stages turn the phase an odd number of half turns.
pub fn phaser_notches(p: &Phaser, octaves: f32, rate: f32) -> Vec<f32> {
    let n = p.stage_count();
    let coefs: Vec<f32> = (0..n).map(|k| allpass_coef(p.stage_hz(octaves, k, n), rate)).collect();
    let phase = |hz: f32| -> f32 {
        let z = z1(hz, rate);
        let one = C::new(1.0, 0.0);
        coefs.iter().map(|&a| ((z + a) / (one + z * a)).arg()).map(|x| if x > 0.0 { x - TAU } else { x }).sum()
    };
    let top = rate * 0.49;
    (0..n / 2)
        .filter_map(|k| {
            let want = -PI * (2 * k + 1) as f32;
            let (mut lo, mut hi) = (1.0f32, top);
            if phase(hi) > want {
                return None;
            }
            for _ in 0..40 {
                let mid = (lo * hi).sqrt();
                if phase(mid) > want { lo = mid } else { hi = mid }
            }
            Some((lo * hi).sqrt())
        })
        .collect()
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
