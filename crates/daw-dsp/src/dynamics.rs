//! Compressor, gate, limiter and saturation.

use crate::{coeff, db};

/// Decibels to gain through exp2, quicker than powf.
#[inline]
fn db_fast(db: f32) -> f32 {
    (db * 0.166_096_4).exp2()
}
use daw_core::fx;

/// How many dB a compressor turns a level down: nothing below the knee, `ratio` past it, and
/// a smooth bend `knee` dB wide around the threshold.
pub fn compression_db(threshold: f32, ratio: f32, knee: f32, level_db: f32) -> f32 {
    let over = level_db - threshold;
    let slope = 1.0 / ratio.max(1.0) - 1.0;
    let w = knee.max(0.0);
    if 2.0 * over < -w {
        0.0
    } else if w > 0.0 && 2.0 * over.abs() <= w {
        slope * (over + w / 2.0).powi(2) / (2.0 * w)
    } else {
        slope * over
    }
}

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
        compression_db(self.threshold, self.ratio, self.knee, level_db)
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Compress `buf` by how loud `key` is, or `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let quiet = db_fast(self.threshold - self.knee / 2.0);
        let makeup = db_fast(self.makeup);
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let d = key.map_or(*frame, |k| [k[2 * i], k[2 * i + 1]]);
            let peak = d[0].abs().max(d[1].abs());
            let target = if peak < quiet { 0.0 } else { self.curve(6.020_6 * peak.max(1e-9).log2()) };
            let a = if target < self.env { self.attack } else { self.release };
            self.env = a * self.env + (1.0 - a) * target;
            let g = if self.env > -1e-4 {
                self.env = self.env.min(0.0);
                makeup
            } else {
                db_fast(self.env + self.makeup)
            };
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
        self.process_keyed(buf, None);
    }

    /// Open the gate on `key`, or on `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let d = key.map_or(*frame, |k| [k[2 * i], k[2 * i + 1]]);
            if d[0].abs().max(d[1].abs()) >= self.threshold {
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
    at: usize,
    env: f32,
    /// The gains the look-ahead window needs, as a queue rising from front to back, so its
    /// lowest is at the front: each with the sample count it leaves the window at.
    window: Vec<(f32, u64)>,
    front: usize,
    len: usize,
    count: u64,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let n = ((0.0015 * rate) as usize).max(1);
        Limiter { input: 1.0, ceiling: 1.0, release: 0.0, delay: vec![[0.0; 2]; n], at: 0, env: 1.0, window: vec![(1.0, 0); n + 2], front: 0, len: 0, count: 0 }
    }

    /// The lowest gain needed over the last `delay.len() + 1` samples, `g` the newest.
    #[inline]
    fn lowest(&mut self, g: f32) -> f32 {
        let cap = self.window.len();
        let span = self.delay.len() as u64 + 1;
        let back = |s: &Self| (s.front + s.len - 1) % cap;
        while self.len > 0 && self.window[back(self)].0 >= g {
            self.len -= 1;
        }
        let at = (self.front + self.len) % cap;
        self.window[at] = (g, self.count + span);
        self.len += 1;
        self.count += 1;
        while self.window[self.front].1 < self.count {
            self.front = (self.front + 1) % cap;
            self.len -= 1;
        }
        self.window[self.front].0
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
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0] * self.input, frame[1] * self.input];
            let peak = x[0].abs().max(x[1].abs());
            let target = self.lowest(if peak > self.ceiling { self.ceiling / peak } else { 1.0 });
            let out = std::mem::replace(&mut self.delay[self.at], x);
            self.at = if self.at + 1 == n { 0 } else { self.at + 1 };
            self.env = if target < self.env { target } else { target + (self.env - target) * self.release };
            frame[0] = out[0] * self.env;
            frame[1] = out[1] * self.env;
        }
    }

    pub fn reduction_db(&self) -> f32 {
        20.0 * self.env.max(1e-6).log10()
    }
}

/// tanh to within a ten-thousandth, from Lambert's continued fraction: much quicker than the
/// library's.
#[inline]
pub(crate) fn tanh(x: f32) -> f32 {
    if x.abs() >= 4.97 {
        return x.signum();
    }
    let x2 = x * x;
    let p = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let q = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    (p / q).clamp(-1.0, 1.0)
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
        for frame in buf.as_chunks_mut::<2>().0 {
            for (c, x) in frame.iter_mut().enumerate() {
                let y = tanh(*x * self.drive);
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
    fn the_quick_tanh_matches_the_librarys() {
        for i in -8000..=8000 {
            let x = i as f32 / 1000.0;
            assert!((tanh(x) - x.tanh()).abs() < 1e-4, "tanh({x}) = {} not {}", tanh(x), x.tanh());
        }
    }

    #[test]
    fn the_limiters_window_finds_the_lowest_gain_it_holds() {
        let mut l = Limiter::new(4_000.0);
        let n = l.delay.len() + 1;
        let mut seed = 7u32;
        let mut seen = Vec::new();
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let g = (seed >> 8) as f32 / (1 << 24) as f32;
            seen.push(g);
            let want = seen[seen.len().saturating_sub(n)..].iter().copied().fold(f32::MAX, f32::min);
            assert_eq!(l.lowest(g), want);
        }
    }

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
