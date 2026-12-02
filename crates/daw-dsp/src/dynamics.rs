//! Compressor, gate, limiter and saturation.

use crate::{coeff, db};
use daw_core::fx;

#[derive(Default)]
pub struct Compressor {
    threshold: f32,
    ratio: f32,
    knee: f32,
    makeup: f32,
    attack: f32,
    release: f32,
    /// Gain change in dB, at most 0.
    env: f32,
}

impl Compressor {
    pub fn configure(&mut self, c: &fx::Compressor, rate: f32) {
        self.threshold = c.threshold_db;
        self.ratio = c.ratio.max(1.0);
        self.knee = c.knee_db.max(0.0);
        self.makeup = c.makeup_db;
        self.attack = coeff(c.attack_ms, rate);
        self.release = coeff(c.release_ms, rate);
    }

    fn curve(&self, level_db: f32) -> f32 {
        let over = level_db - self.threshold;
        let slope = 1.0 / self.ratio - 1.0;
        let w = self.knee;
        if 2.0 * over < -w {
            0.0
        } else if w > 0.0 && 2.0 * over.abs() <= w {
            slope * (over + w / 2.0).powi(2) / (2.0 * w)
        } else {
            slope * over
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            let level = 20.0 * frame[0].abs().max(frame[1].abs()).max(1e-9).log10();
            let target = self.curve(level);
            let a = if target < self.env { self.attack } else { self.release };
            self.env = a * self.env + (1.0 - a) * target;
            let g = db(self.env + self.makeup);
            frame[0] *= g;
            frame[1] *= g;
        }
    }

    pub fn reduction_db(&self) -> f32 {
        self.env
    }
}

#[derive(Default)]
pub struct Gate {
    threshold: f32,
    floor: f32,
    attack: f32,
    release: f32,
    hold: usize,
    held: usize,
    gain: f32,
}

impl Gate {
    pub fn configure(&mut self, g: &fx::Gate, rate: f32) {
        self.threshold = db(g.threshold_db);
        self.floor = db(g.range_db);
        self.attack = coeff(g.attack_ms, rate);
        self.release = coeff(g.release_ms, rate);
        self.hold = (g.hold_ms * 0.001 * rate) as usize;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            if frame[0].abs().max(frame[1].abs()) >= self.threshold {
                self.held = self.hold;
            } else if self.held > 0 {
                self.held -= 1;
            }
            let open = self.held > 0;
            let target = if open { 1.0 } else { self.floor };
            let a = if open { self.attack } else { self.release };
            self.gain = a * self.gain + (1.0 - a) * target;
            frame[0] *= self.gain;
            frame[1] *= self.gain;
        }
    }

    pub fn reduction_db(&self) -> f32 {
        20.0 * self.gain.max(1e-6).log10()
    }
}

/// A look-ahead peak limiter: its gain reaches each peak before the delayed audio does, so
/// the output never passes the ceiling.
pub struct Limiter {
    input: f32,
    ceiling: f32,
    release: f32,
    delay: Vec<[f32; 2]>,
    needed: Vec<f32>,
    at: usize,
    env: f32,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let n = ((0.0015 * rate) as usize).max(1);
        Limiter { input: 1.0, ceiling: 1.0, release: 0.0, delay: vec![[0.0; 2]; n], needed: vec![1.0; n], at: 0, env: 1.0 }
    }

    pub fn configure(&mut self, l: &fx::Limiter, rate: f32) {
        self.input = db(l.gain_db);
        self.ceiling = db(l.ceiling_db);
        self.release = coeff(l.release_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let n = self.delay.len();
        for frame in buf.chunks_exact_mut(2) {
            let x = [frame[0] * self.input, frame[1] * self.input];
            let peak = x[0].abs().max(x[1].abs());
            let leaving = std::mem::replace(&mut self.needed[self.at], if peak > self.ceiling { self.ceiling / peak } else { 1.0 });
            let out = std::mem::replace(&mut self.delay[self.at], x);
            self.at = (self.at + 1) % n;
            let target = self.needed.iter().fold(leaving, |m, &g| m.min(g));
            self.env = if target < self.env { target } else { target + (self.env - target) * self.release };
            frame[0] = out[0] * self.env;
            frame[1] = out[1] * self.env;
        }
    }

    pub fn reduction_db(&self) -> f32 {
        20.0 * self.env.max(1e-6).log10()
    }
}

#[derive(Default)]
pub struct Saturation {
    drive: f32,
    tilt: f32,
    mix: f32,
    out: f32,
    lp: f32,
    low: [f32; 2],
}

impl Saturation {
    pub fn configure(&mut self, s: &fx::Saturation, rate: f32) {
        self.drive = db(s.drive_db);
        self.tilt = (s.tone - 0.5) * 0.8;
        self.mix = s.mix;
        self.out = db(s.output_db);
        self.lp = 1.0 - (-std::f32::consts::TAU * 1000.0 / rate).exp();
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            for (c, x) in frame.iter_mut().enumerate() {
                let y = (*x * self.drive).tanh();
                self.low[c] += self.lp * (y - self.low[c]);
                let high = y - self.low[c];
                let toned = self.low[c] * (1.0 - self.tilt) + high * (1.0 + self.tilt);
                *x = (*x * (1.0 - self.mix) + toned * self.mix) * self.out;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn the_compressor_settles_to_its_ratio_above_the_threshold() {
        let mut c = Compressor::default();
        c.configure(&fx::Compressor { threshold_db: -20.0, ratio: 4.0, attack_ms: 1.0, release_ms: 50.0, knee_db: 0.0, makeup_db: 0.0 }, RATE);
        let mut buf = sine(200.0, 1.0, 48_000);
        c.process(&mut buf);
        let out = to_db(peak(&buf[48_000..]));
        assert!((out + 15.0).abs() < 1.5, "{out}");
        let mut quiet = sine(200.0, 0.01, 4800);
        c.process(&mut quiet);
        let mut quiet = sine(200.0, 0.01, 48_000);
        c.process(&mut quiet);
        assert!((peak(&quiet[48_000..]) - 0.01).abs() < 0.001, "below the threshold it leaves the level alone");
    }

    #[test]
    fn the_gate_closes_below_its_threshold() {
        let mut g = Gate::default();
        g.configure(&fx::Gate::default(), RATE);
        let mut quiet = sine(200.0, db(-60.0), 48_000);
        g.process(&mut quiet);
        assert!(peak(&quiet[48_000..]) < 1e-5);
        let mut loud = sine(200.0, db(-20.0), 48_000);
        g.process(&mut loud);
        assert!((peak(&loud[48_000..]) - db(-20.0)).abs() < 0.01);
    }

    #[test]
    fn the_limiter_never_passes_the_ceiling() {
        let mut l = Limiter::new(RATE);
        l.configure(&fx::Limiter { gain_db: 6.0, ceiling_db: -1.0, release_ms: 50.0 }, RATE);
        let mut buf = sine(100.0, 1.0, 48_000);
        buf[20_000] = 3.0;
        l.process(&mut buf);
        assert!(peak(&buf) <= db(-1.0) + 1e-5, "{}", peak(&buf));
        assert!(peak(&buf) > db(-1.5));
        assert_eq!(l.latency(), 72);
    }

    #[test]
    fn saturation_rounds_peaks_off() {
        let mut s = Saturation::default();
        s.configure(&fx::Saturation { drive_db: 24.0, tone: 0.5, mix: 1.0, output_db: 0.0 }, RATE);
        let mut buf = sine(100.0, 1.0, 4800);
        s.process(&mut buf);
        assert!(peak(&buf) <= 1.001);
        assert!(rms(&buf) > 0.85, "driven hard, a sine is nearly square");
    }
}
