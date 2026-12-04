//! A voice's filter: state variable, ladder, comb, formant, phaser and diffuser, in stereo.

use daw_core::synthesiser::{Filter, FilterKind};
use std::f32::consts::PI;

pub const LINE: usize = 4096;
const DIFFUSE: [f32; 4] = [1.0, 0.77, 0.59, 0.41];
const VOWELS: [[f32; 3]; 5] = [[800.0, 1150.0, 2900.0], [400.0, 1600.0, 2700.0], [350.0, 2300.0, 3000.0], [450.0, 800.0, 2830.0], [325.0, 700.0, 2530.0]];

#[inline]
pub fn soft(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

#[derive(Clone, Copy, Default)]
struct Svf {
    ic: [f32; 2],
}

#[derive(Clone, Copy, Default)]
struct Coef {
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Coef {
    fn new(fc: f32, k: f32, rate: f32) -> Coef {
        let g = (PI * fc.clamp(10.0, rate * 0.49) / rate).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        Coef { k, a1, a2: g * a1, a3: g * g * a1 }
    }
}

impl Svf {
    /// Low, band and high pass outputs.
    #[inline]
    fn tick(&mut self, c: &Coef, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic[1];
        let v1 = c.a1 * self.ic[0] + c.a2 * v3;
        let v2 = self.ic[1] + c.a2 * self.ic[0] + c.a3 * v3;
        self.ic = [2.0 * v1 - self.ic[0], 2.0 * v2 - self.ic[1]];
        (v2, v1, x - c.k * v1 - v2)
    }
}

/// One channel's running state.
#[derive(Clone)]
struct Side {
    svf: [Svf; 3],
    ladder: [f32; 4],
    allpass: [f32; 4],
    feedback: f32,
    line: Vec<f32>,
    at: usize,
}

impl Side {
    fn new() -> Side {
        Side { svf: [Svf::default(); 3], ladder: [0.0; 4], allpass: [0.0; 4], feedback: 0.0, line: vec![0.0; LINE], at: 0 }
    }

    fn clear(&mut self) {
        self.svf = [Svf::default(); 3];
        self.ladder = [0.0; 4];
        self.allpass = [0.0; 4];
        self.feedback = 0.0;
        self.line.fill(0.0);
    }

    #[inline]
    fn tap(&self, delay: f32) -> f32 {
        let d = delay.clamp(1.0, (LINE - 2) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.line[(self.at + LINE - i) % LINE];
        let b = self.line[(self.at + LINE - i - 1) % LINE];
        a + (b - a) * f
    }
}

/// The filter's coefficients for the current block.
#[derive(Clone, Copy, Default)]
pub struct Tuned {
    kind: FilterKind,
    coefs: [Coef; 3],
    gains: [f32; 3],
    ladder_g: f32,
    res: f32,
    delay: f32,
    allpass: f32,
    drive: f32,
    clean: bool,
    mix: f32,
    pan: [f32; 2],
}

impl Tuned {
    /// Tune `f` to cutoff `fc` (after modulation and key tracking).
    pub fn new(f: &Filter, fc: f32, resonance: f32, drive: f32, mix: f32, pan: f32, rate: f32) -> Tuned {
        let res = resonance.clamp(0.0, 1.0);
        let fc = fc.clamp(20.0, 20_000.0);
        let k = 2.0 - 1.98 * res;
        let mut t = Tuned { kind: f.kind, res, drive, clean: f.clean, mix: mix.clamp(0.0, 1.0), pan: [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)], ..Tuned::default() };
        match f.kind {
            FilterKind::LowPass24 | FilterKind::HighPass24 => {
                t.coefs[0] = Coef::new(fc, std::f32::consts::SQRT_2, rate);
                t.coefs[1] = Coef::new(fc, k, rate);
            }
            FilterKind::LowPass12 | FilterKind::HighPass12 | FilterKind::BandPass | FilterKind::Notch => t.coefs[0] = Coef::new(fc, k, rate),
            FilterKind::Ladder => t.ladder_g = 1.0 - (-2.0 * PI * fc.min(rate * 0.45) / rate).exp(),
            FilterKind::CombPlus | FilterKind::CombMinus | FilterKind::Diffuser => t.delay = rate / fc,
            FilterKind::Formant => {
                let v = ((fc / 20.0).log2() / 9.97 * 4.0).clamp(0.0, 4.0);
                let (i, x) = ((v as usize).min(3), v - (v as usize).min(3) as f32);
                for k in 0..3 {
                    let hz = VOWELS[i][k] + (VOWELS[i + 1][k] - VOWELS[i][k]) * x;
                    t.coefs[k] = Coef::new(hz, 0.25 - 0.2 * res, rate);
                    t.gains[k] = [1.0, 0.6, 0.35][k];
                }
            }
            FilterKind::Phaser => {
                let w = (PI * fc.min(rate * 0.45) / rate).tan();
                t.allpass = (w - 1.0) / (w + 1.0);
            }
        }
        t
    }

    /// The level after `drive` pushes into the filter, for the curve drawn.
    fn pre(&self, x: f32) -> f32 {
        if self.drive <= 0.0 { x } else { soft(x * (1.0 + self.drive * 15.0)) / (1.0 + self.drive * 3.0) }
    }
}

/// Both channels of one filter in one voice.
#[derive(Clone)]
pub struct VoiceFilter {
    sides: [Side; 2],
}

impl Default for VoiceFilter {
    fn default() -> Self {
        VoiceFilter { sides: [Side::new(), Side::new()] }
    }
}

impl VoiceFilter {
    pub fn clear(&mut self) {
        self.sides.iter_mut().for_each(Side::clear);
    }

    /// Filter `buf` (interleaved stereo frames) in place.
    pub fn process(&mut self, t: &Tuned, buf: &mut [[f32; 2]]) {
        for (c, side) in self.sides.iter_mut().enumerate() {
            for frame in buf.iter_mut() {
                let dry = frame[c];
                let x = t.pre(dry);
                let y = match t.kind {
                    FilterKind::LowPass12 => side.svf[0].tick(&t.coefs[0], x).0,
                    FilterKind::HighPass12 => side.svf[0].tick(&t.coefs[0], x).2,
                    FilterKind::BandPass => side.svf[0].tick(&t.coefs[0], x).1,
                    FilterKind::Notch => {
                        let (lp, _, hp) = side.svf[0].tick(&t.coefs[0], x);
                        lp + hp
                    }
                    FilterKind::LowPass24 => {
                        let a = side.svf[0].tick(&t.coefs[0], x).0;
                        side.svf[1].tick(&t.coefs[1], a).0
                    }
                    FilterKind::HighPass24 => {
                        let a = side.svf[0].tick(&t.coefs[0], x).2;
                        side.svf[1].tick(&t.coefs[1], a).2
                    }
                    FilterKind::Ladder => {
                        let g = t.ladder_g;
                        let s = &mut side.ladder;
                        let input = soft(x * (1.0 + t.res) - t.res * 3.9 * s[3]);
                        s[0] += g * (input - soft(s[0]));
                        s[1] += g * (soft(s[0]) - soft(s[1]));
                        s[2] += g * (soft(s[1]) - soft(s[2]));
                        s[3] += g * (soft(s[2]) - soft(s[3]));
                        s[3]
                    }
                    FilterKind::CombPlus | FilterKind::CombMinus => {
                        let fb = t.res * 0.97 * if t.kind == FilterKind::CombMinus { -1.0 } else { 1.0 };
                        let y = x + fb * side.tap(t.delay);
                        side.at = (side.at + 1) % LINE;
                        side.line[side.at] = if t.clean { y } else { soft(y) };
                        y * (1.0 - t.res * 0.5)
                    }
                    FilterKind::Formant => (0..3).map(|k| side.svf[k].tick(&t.coefs[k], x).1 * t.gains[k]).sum::<f32>() * 2.0,
                    FilterKind::Phaser => {
                        let mut v = x + side.feedback * t.res * 0.9;
                        for s in side.allpass.iter_mut() {
                            let y = t.allpass * v + *s;
                            *s = v - t.allpass * y;
                            v = y;
                        }
                        side.feedback = v;
                        0.5 * (x + v)
                    }
                    FilterKind::Diffuser => {
                        let g = 0.3 + 0.6 * t.res;
                        let mut v = x;
                        let seg = LINE / 4;
                        for (k, scale) in DIFFUSE.iter().enumerate() {
                            let d = (t.delay * scale).clamp(1.0, (seg - 2) as f32) as usize;
                            let base = k * seg;
                            let read = side.line[base + (side.at + seg - d) % seg];
                            let w = v + g * read;
                            let y = read - g * w;
                            side.line[base + side.at % seg] = w;
                            v = y;
                        }
                        side.at = (side.at + 1) % seg;
                        v
                    }
                };
                let y = if t.clean || t.drive <= 0.0 { y } else { soft(y) };
                frame[c] = (dry + (y - dry) * t.mix) * t.pan[c];
            }
        }
    }
}

/// How the filter shapes each of `freqs`, as a gain, for drawing.
pub fn response(f: &Filter, freqs: &[f32]) -> Vec<f32> {
    let res = f.resonance.clamp(0.0, 1.0);
    let k = 2.0 - 1.98 * res;
    let fc = f.cutoff.clamp(20.0, 20_000.0);
    freqs
        .iter()
        .map(|&hz| {
            let w = hz / fc;
            let s = num::C(0.0, w);
            let svf = |k: f32| {
                let d = s * s + s * k + num::C(1.0, 0.0);
                (num::C(1.0, 0.0) / d, s / d, s * s / d)
            };
            let g = match f.kind {
                FilterKind::LowPass12 => svf(k).0.abs(),
                FilterKind::HighPass12 => svf(k).2.abs(),
                FilterKind::BandPass => svf(k).1.abs(),
                FilterKind::Notch => (svf(k).0 + svf(k).2).abs(),
                FilterKind::LowPass24 => svf(std::f32::consts::SQRT_2).0.abs() * svf(k).0.abs(),
                FilterKind::HighPass24 => svf(std::f32::consts::SQRT_2).2.abs() * svf(k).2.abs(),
                FilterKind::Ladder => {
                    let one = num::C(1.0, 0.0) / (s + num::C(1.0, 0.0));
                    let p4 = one * one * one * one;
                    (p4 * (1.0 + res) / (num::C(1.0, 0.0) + p4 * (res * 3.9))).abs()
                }
                FilterKind::CombPlus | FilterKind::CombMinus => {
                    let fb = res * 0.97 * if f.kind == FilterKind::CombMinus { -1.0 } else { 1.0 };
                    let ph = 2.0 * PI * hz / fc;
                    (1.0 - res * 0.5) / num::C(1.0 - fb * ph.cos(), fb * ph.sin()).abs()
                }
                FilterKind::Formant => {
                    let v = ((fc / 20.0).log2() / 9.97 * 4.0).clamp(0.0, 4.0);
                    let (i, x) = ((v as usize).min(3), v - (v as usize).min(3) as f32);
                    (0..3)
                        .map(|j| {
                            let c = VOWELS[i][j] + (VOWELS[i + 1][j] - VOWELS[i][j]) * x;
                            let kk = 0.25 - 0.2 * res;
                            let s = num::C(0.0, hz / c);
                            let d = s * s + s * kk + num::C(1.0, 0.0);
                            (s / d).abs() * [1.0, 0.6, 0.35][j]
                        })
                        .sum::<f32>()
                        * 2.0
                }
                FilterKind::Phaser => {
                    let ph = -4.0 * 2.0 * (hz / fc).atan();
                    0.5 * num::C(1.0 + ph.cos(), ph.sin()).abs()
                }
                FilterKind::Diffuser => 1.0,
            };
            let g = if f.on { 1.0 + (g - 1.0) * f.mix } else { 1.0 };
            g.max(1e-6)
        })
        .collect()
}

mod num {
    use std::ops::{Add, Div, Mul};

    #[derive(Clone, Copy)]
    pub struct C(pub f32, pub f32);

    impl C {
        pub fn abs(self) -> f32 {
            (self.0 * self.0 + self.1 * self.1).sqrt()
        }
    }

    impl Add for C {
        type Output = C;
        fn add(self, o: C) -> C {
            C(self.0 + o.0, self.1 + o.1)
        }
    }

    impl Mul for C {
        type Output = C;
        fn mul(self, o: C) -> C {
            C(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
        }
    }

    impl Mul<f32> for C {
        type Output = C;
        fn mul(self, k: f32) -> C {
            C(self.0 * k, self.1 * k)
        }
    }

    impl Div for C {
        type Output = C;
        fn div(self, o: C) -> C {
            let d = o.0 * o.0 + o.1 * o.1;
            C((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(kind: FilterKind, hz: f32) -> f32 {
        let rate = 48_000.0;
        let f = Filter { on: true, kind, cutoff: 1000.0, resonance: 0.0, ..Filter::default() };
        let t = Tuned::new(&f, f.cutoff, f.resonance, 0.0, 1.0, 0.0, rate);
        let mut vf = VoiceFilter::default();
        let mut buf: Vec<[f32; 2]> = (0..9600).map(|i| [(i as f32 * 2.0 * PI * hz / rate).sin(); 2]).collect();
        vf.process(&t, &mut buf);
        buf[4800..].iter().fold(0.0f32, |m, f| m.max(f[0].abs()))
    }

    #[test]
    fn the_pass_filters_keep_their_side_of_the_cutoff() {
        assert!(level(FilterKind::LowPass24, 100.0) > 0.9);
        assert!(level(FilterKind::LowPass24, 8000.0) < 0.02);
        assert!(level(FilterKind::HighPass12, 100.0) < 0.05);
        assert!(level(FilterKind::Ladder, 8000.0) < 0.05);
        assert!(level(FilterKind::Ladder, 100.0) > 0.5);
        let f = Filter { on: true, kind: FilterKind::LowPass24, cutoff: 1000.0, resonance: 0.0, ..Filter::default() };
        let r = response(&f, &[100.0, 8000.0]);
        assert!(r[0] > 0.9 && r[1] < 0.02, "{r:?}");
    }
}
