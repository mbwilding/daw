//! The parts every dynamics effect is built from: the curve from level to gain change, the
//! ballistics that smooth it, a detector with its sidechain filters and stereo link, a
//! look-ahead delay and a true peak estimate.

use crate::biquad::{Biquad, Shape};
use crate::coeff;
use daw_core::fx::{DynamicsMode, Placement};
use std::f32::consts::FRAC_1_SQRT_2;

/// Decibels to gain through exp2, quicker than powf.
#[inline]
pub fn db_fast(db: f32) -> f32 {
    (db * 0.166_096_4).exp2()
}

/// Gain to decibels through log2, with silence at -180 dB.
#[inline]
pub fn to_db(x: f32) -> f32 {
    6.020_6 * x.max(1e-9).log2()
}

/// How far `x` dB is past 0, rounded over a knee `w` dB wide.
#[inline]
fn past(x: f32, w: f32) -> f32 {
    if w > 0.0 && x.abs() <= w / 2.0 { (x + w / 2.0).powi(2) / (2.0 * w) } else { x.max(0.0) }
}

/// The gain change in dB for a level in dB: compressing above the threshold or expanding below
/// it, downward when `range` is below 0 and upward when above, never past `range`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Curve {
    pub threshold: f32,
    pub ratio: f32,
    pub knee: f32,
    pub range: f32,
    pub mode: DynamicsMode,
}

impl Curve {
    /// A downward compressor with no limit to how far it turns down.
    pub fn compressor(threshold: f32, ratio: f32, knee: f32) -> Curve {
        Curve { threshold, ratio, knee, range: f32::NEG_INFINITY, mode: DynamicsMode::Compress }
    }

    #[inline]
    pub fn gain(&self, level_db: f32) -> f32 {
        let over = level_db - self.threshold;
        let r = self.ratio.max(1.0);
        let w = self.knee.max(0.0);
        let down = self.range < 0.0;
        let g = match (self.mode, down) {
            (DynamicsMode::Compress, true) => (1.0 / r - 1.0) * past(over, w),
            (DynamicsMode::Compress, false) => (1.0 - 1.0 / r) * past(-over, w),
            (DynamicsMode::Expand, true) => -(r - 1.0) * past(-over, w),
            (DynamicsMode::Expand, false) => (r - 1.0) * past(over, w),
        };
        if down { g.max(self.range) } else { g.min(self.range) }
    }
}

/// Smooths a gain change in dB: `attack` while it moves away from 0, `release` back.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ballistics {
    attack: f32,
    release: f32,
    release_ln: f32,
    hold: usize,
    held: usize,
    pub env: f32,
}

impl Ballistics {
    pub fn set(&mut self, attack_ms: f32, release_ms: f32, hold_ms: f32, rate: f32) {
        self.attack = coeff(attack_ms, rate);
        self.release = coeff(release_ms, rate);
        self.release_ln = self.release.max(1e-30).ln();
        self.hold = (hold_ms.max(0.0) * 0.001 * rate) as usize;
    }

    /// Follow `target`, releasing `release_scale` times as fast for this sample, for styles
    /// that bend their timing.
    #[inline]
    pub fn follow_with(&mut self, target: f32, release_scale: f32) -> f32 {
        if target.abs() >= self.env.abs() {
            self.held = self.hold;
            self.env = self.attack * self.env + (1.0 - self.attack) * target;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            let r = if release_scale == 1.0 { self.release } else { (self.release_ln / release_scale.max(0.05)).exp() };
            self.env = r * self.env + (1.0 - r) * target;
        }
        self.env
    }

    /// As `follow_with`, but attacking whenever the gain falls, so a lift (above zero) eases off
    /// quickly as the level rises and comes back at the release.
    #[inline]
    pub fn follow_down(&mut self, target: f32, release_scale: f32) -> f32 {
        if target <= self.env {
            self.held = self.hold;
            self.env = self.attack * self.env + (1.0 - self.attack) * target;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            let r = if release_scale == 1.0 { self.release } else { (self.release_ln / release_scale.max(0.05)).exp() };
            self.env = r * self.env + (1.0 - r) * target;
        }
        self.env
    }

    #[inline]
    pub fn follow(&mut self, target: f32) -> f32 {
        self.follow_with(target, 1.0)
    }

    /// One step of `env` toward `target` at these timings, for envelopes kept elsewhere.
    #[inline]
    pub fn step(&self, env: f32, target: f32) -> f32 {
        let c = if target.abs() >= env.abs() { self.attack } else { self.release };
        c * env + (1.0 - c) * target
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
        self.held = 0;
    }
}

/// High and low cuts on what a detector hears. A cut at the edge of the range is off.
#[derive(Clone, Copy, Default)]
pub struct KeyFilter {
    low: Biquad,
    high: Biquad,
}

impl KeyFilter {
    pub fn set(&mut self, low_hz: f32, high_hz: f32, rate: f32) {
        if low_hz > 15.0 {
            self.low.set(Shape::HighPass, low_hz, FRAC_1_SQRT_2, 0.0, rate);
        } else {
            self.low = Biquad::default();
        }
        if high_hz < 20_000.0 && high_hz < rate * 0.45 {
            self.high.set(Shape::LowPass, high_hz, FRAC_1_SQRT_2, 0.0, rate);
        } else {
            self.high = Biquad::default();
        }
    }

    #[inline]
    pub fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        let mut out = f;
        for b in [&mut self.low, &mut self.high] {
            if b.active {
                out = [b.tick(0, out[0]), b.tick(1, out[1])];
            }
        }
        out
    }
}

/// High and low cuts on what a detector hears, each an eighth order Butterworth, 48 dB per
/// octave. A cut at the edge of the range is off.
#[derive(Clone, Copy, Default)]
pub struct SteepKey {
    low: [Biquad; 4],
    high: [Biquad; 4],
}

impl SteepKey {
    pub fn set(&mut self, low_hz: f32, high_hz: f32, rate: f32) {
        for (k, (low, high)) in self.low.iter_mut().zip(&mut self.high).enumerate() {
            let q = 1.0 / (2.0 * (std::f32::consts::PI * (2 * k + 1) as f32 / 16.0).cos());
            if low_hz > 15.0 {
                low.set(Shape::HighPass, low_hz, q, 0.0, rate);
            } else {
                *low = Biquad::default();
            }
            if high_hz < 20_000.0 && high_hz < rate * 0.45 {
                high.set(Shape::LowPass, high_hz, q, 0.0, rate);
            } else {
                *high = Biquad::default();
            }
        }
    }

    #[inline]
    pub fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        let mut out = f;
        for b in self.low.iter_mut().chain(self.high.iter_mut()).filter(|b| b.active) {
            out = [b.tick(0, out[0]), b.tick(1, out[1])];
        }
        out
    }
}

/// The level of each channel in dB from its peaks or, with `rms`, an average over a window,
/// with `link` sharing the louder channel's level between both.
#[derive(Clone, Copy, Default)]
pub struct Detector {
    rms: f32,
    decay: f32,
    held: [f32; 2],
    link: f32,
}

impl Detector {
    /// `rms_ms` of 0 reads peaks.
    pub fn set(&mut self, rms_ms: f32, link: f32, rate: f32) {
        self.rms = coeff(rms_ms, rate);
        self.link = link.clamp(0.0, 1.0);
    }

    /// Hold each peak and let it fall away over `ms`, so the level doesn't drop to nothing at
    /// every zero crossing.
    pub fn hold_peaks(&mut self, ms: f32, rate: f32) {
        self.decay = coeff(ms, rate);
    }

    #[inline]
    pub fn level(&mut self, f: [f32; 2]) -> [f32; 2] {
        let raw = if self.rms > 0.0 {
            for c in 0..2 {
                self.held[c] = self.rms * self.held[c] + (1.0 - self.rms) * f[c] * f[c];
            }
            [to_db(self.held[0].sqrt() * std::f32::consts::SQRT_2), to_db(self.held[1].sqrt() * std::f32::consts::SQRT_2)]
        } else if self.decay > 0.0 {
            for c in 0..2 {
                self.held[c] = f[c].abs().max(self.held[c] * self.decay);
            }
            [to_db(self.held[0]), to_db(self.held[1])]
        } else {
            [to_db(f[0].abs()), to_db(f[1].abs())]
        };
        let loud = raw[0].max(raw[1]);
        [raw[0] + (loud - raw[0]) * self.link, raw[1] + (loud - raw[1]) * self.link]
    }
}

/// A frame split into the part an effect works on and the part it leaves alone.
#[inline]
pub fn split(p: Placement, f: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    match p {
        Placement::Stereo => (f, [0.0; 2]),
        Placement::Left => ([f[0], 0.0], [0.0, f[1]]),
        Placement::Right => ([0.0, f[1]], [f[0], 0.0]),
        Placement::Mid => {
            let m = 0.5 * (f[0] + f[1]);
            ([m, m], [f[0] - m, f[1] - m])
        }
        Placement::Side => {
            let s = 0.5 * (f[0] - f[1]);
            ([s, -s], [f[0] - s, f[1] + s])
        }
    }
}

/// The longest look-ahead any effect offers.
pub const MAX_LOOKAHEAD_MS: f32 = 20.0;

/// Delays the sound so an effect can hear it before it plays.
pub struct Lookahead {
    buf: Box<[[f32; 2]]>,
    at: usize,
    len: usize,
}

impl Lookahead {
    pub fn new(rate: f32) -> Lookahead {
        Lookahead::frames((MAX_LOOKAHEAD_MS * 0.001 * rate) as usize)
    }

    /// A delay of up to `most` frames.
    pub fn frames(most: usize) -> Lookahead {
        Lookahead { buf: vec![[0.0; 2]; most + 1].into_boxed_slice(), at: 0, len: 0 }
    }

    /// Delay by `len` frames, up to the most it was made for.
    pub fn set_len(&mut self, len: usize) {
        let len = len.min(self.buf.len() - 1);
        if len != self.len {
            self.buf.fill([0.0; 2]);
            self.at = 0;
        }
        self.len = len;
    }

    pub fn set(&mut self, ms: f32, rate: f32) {
        self.set_len((ms.clamp(0.0, MAX_LOOKAHEAD_MS) * 0.001 * rate) as usize);
    }

    pub fn latency(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn push(&mut self, f: [f32; 2]) -> [f32; 2] {
        if self.len == 0 {
            return f;
        }
        let out = std::mem::replace(&mut self.buf[self.at], f);
        self.at = if self.at + 1 >= self.len { 0 } else { self.at + 1 };
        out
    }

    /// Delay interleaved stereo in place.
    pub fn run(&mut self, x: &mut [f32]) {
        for f in x.as_chunks_mut::<2>().0 {
            *f = self.push(*f);
        }
    }
}

/// The peak of the sound between samples too, as a converter would make it, from four times
/// oversampling with a short windowed sinc. Reads 4 samples late.
#[derive(Clone, Copy, Default)]
pub struct TruePeak {
    history: [[f32; 8]; 2],
}

/// Taps of the three in-between phases, over 8 samples.
const PHASES: [[f32; 8]; 3] = {
    let mut out = [[0.0f32; 8]; 3];
    let mut p = 0;
    while p < 3 {
        let frac = (p + 1) as f64 / 4.0;
        let mut k = 0;
        let mut sum = 0.0;
        let mut taps = [0.0f64; 8];
        while k < 8 {
            let x = k as f64 - 3.0 - frac;
            let sinc = if x == 0.0 { 1.0 } else { sin_pi(x) / (std::f64::consts::PI * x) };
            let window = 0.5 + 0.5 * cos_pi(x / 4.0);
            taps[k] = sinc * window;
            sum += taps[k];
            k += 1;
        }
        k = 0;
        while k < 8 {
            out[p][k] = (taps[k] / sum) as f32;
            k += 1;
        }
        p += 1;
    }
    out
};

/// sin(πx) by its Taylor series, for the constant taps.
const fn sin_pi(x: f64) -> f64 {
    let mut r = x - 2.0 * ((x / 2.0) as i64 as f64);
    if r > 1.0 {
        r -= 2.0;
    } else if r < -1.0 {
        r += 2.0;
    }
    let neg = r < 0.0;
    if neg {
        r = -r;
    }
    if r > 0.5 {
        r = 1.0 - r;
    }
    let t = std::f64::consts::PI * r;
    let t2 = t * t;
    let mut term = t;
    let mut sum = t;
    let mut n = 1;
    while n < 12 {
        term *= -t2 / ((2 * n) as f64 * (2 * n + 1) as f64);
        sum += term;
        n += 1;
    }
    if neg { -sum } else { sum }
}

const fn cos_pi(x: f64) -> f64 {
    sin_pi(x + 0.5)
}

impl TruePeak {
    /// Each channel's peak around the sample [`TruePeak::LATENCY`] before this one.
    #[inline]
    pub fn push(&mut self, f: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0f32; 2];
        for (c, h) in self.history.iter_mut().enumerate() {
            h.copy_within(1.., 0);
            h[7] = f[c];
            let mut peak = h[3].abs();
            for taps in &PHASES {
                let v: f32 = taps.iter().zip(h.iter()).map(|(t, s)| t * s).sum();
                peak = peak.max(v.abs());
            }
            out[c] = peak;
        }
        out
    }

    /// Samples it reads behind its input.
    pub const LATENCY: usize = 4;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::RATE;

    #[test]
    fn the_curve_compresses_expands_and_stops_at_its_range() {
        let c = Curve::compressor(-20.0, 4.0, 0.0);
        assert_eq!(c.gain(-30.0), 0.0);
        assert!((c.gain(-8.0) + 9.0).abs() < 1e-4);
        let limited = Curve { range: -6.0, ..c };
        assert_eq!(limited.gain(0.0), -6.0);
        let gate = Curve { threshold: -40.0, ratio: 100.0, knee: 0.0, range: -80.0, mode: DynamicsMode::Expand };
        assert_eq!(gate.gain(-30.0), 0.0);
        assert_eq!(gate.gain(-50.0), -80.0);
        assert!((crate::compression_db(-20.0, 4.0, 6.0, -19.0) - Curve::compressor(-20.0, 4.0, 6.0).gain(-19.0)).abs() < 1e-6);
    }

    #[test]
    fn ballistics_hold_before_releasing() {
        let mut b = Ballistics::default();
        b.set(0.0, 1.0, 10.0, RATE);
        b.follow(-10.0);
        for _ in 0..400 {
            b.follow(0.0);
        }
        assert_eq!(b.env, -10.0, "held for 10 ms");
        for _ in 0..2000 {
            b.follow(0.0);
        }
        assert!(b.env > -0.01);
    }

    #[test]
    fn the_detector_links_channels_and_filters_the_key() {
        let mut d = Detector::default();
        d.set(0.0, 1.0, RATE);
        let [l, r] = d.level([0.5, 0.05]);
        assert!((l - r).abs() < 1e-6);
        d.set(0.0, 0.0, RATE);
        let [l, r] = d.level([0.5, 0.05]);
        assert!((l - r - 20.0).abs() < 0.01);
        let mut k = KeyFilter::default();
        k.set(1000.0, 30_000.0, RATE);
        let mut most = 0.0f32;
        for i in 0..48_000 {
            let s = (std::f32::consts::TAU * 50.0 * i as f32 / RATE).sin();
            let [a, _] = k.run([s, s]);
            if i > 24_000 {
                most = most.max(a.abs());
            }
        }
        assert!(most < 0.01, "a low cut at 1 kHz takes 50 Hz out of the key: {most}");
    }

    #[test]
    fn the_steep_key_falls_48_db_an_octave() {
        let through = |hz: f32| {
            let mut k = SteepKey::default();
            k.set(1000.0, 30_000.0, RATE);
            let mut most = 0.0f32;
            for i in 0..48_000 {
                let s = (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
                if i > 24_000 {
                    most = most.max(k.run([s, s])[0].abs());
                } else {
                    k.run([s, s]);
                }
            }
            to_db(most)
        };
        let octave_down = through(500.0);
        assert!((octave_down + 48.0).abs() < 3.0, "an octave under the cut is about 48 dB down: {octave_down}");
        assert!(through(4000.0).abs() < 0.5, "above it passes");
    }

    #[test]
    fn placement_splits_and_puts_back_together() {
        for p in Placement::ALL {
            let f = [0.7, -0.2];
            let (work, rest) = split(p, f);
            assert!((work[0] + rest[0] - f[0]).abs() < 1e-6 && (work[1] + rest[1] - f[1]).abs() < 1e-6, "{p:?}");
        }
        assert_eq!(split(Placement::Mid, [1.0, 1.0]).1, [0.0, 0.0]);
    }

    #[test]
    fn the_lookahead_delays_by_its_length() {
        let mut l = Lookahead::new(RATE);
        l.set(1.0, RATE);
        assert_eq!(l.latency(), 48);
        let out: Vec<f32> = (0..100).map(|i| l.push([i as f32, 0.0])[0]).collect();
        assert_eq!(out[48], 0.0);
        assert_eq!(out[49], 1.0);
    }

    #[test]
    fn true_peak_finds_the_peak_between_samples() {
        let mut t = TruePeak::default();
        let f = RATE / 4.0;
        let mut sample = 0.0f32;
        let mut truth = 0.0f32;
        for i in 0..2000 {
            let s = (std::f32::consts::TAU * f * i as f32 / RATE + std::f32::consts::FRAC_PI_4).sin();
            sample = sample.max(s.abs());
            truth = truth.max(t.push([s, s])[0]);
        }
        assert!(sample < 0.72, "the samples miss the top: {sample}");
        assert!(truth > 0.95 && truth < 1.08, "{truth}");
    }
}
