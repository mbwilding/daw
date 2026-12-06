//! What a saturation band does around its curve: the amps' tone stacks and cabinets, the
//! breakdown's octave down, the band's own tone controls, its level compensation and the
//! fading of its feedback once the input stops.

use crate::biquad::{Biquad, Shape};
use crate::db;
use daw_core::fx::{SatBand, SatStyle, XCurve};

/// The tone stack before an amp's drive and the speaker cabinet after it.
#[derive(Clone, Copy, Default)]
pub struct Amp {
    pub on: bool,
    stack: [Biquad; 3],
    cab: [Biquad; 3],
}

impl Amp {
    pub fn set(&mut self, style: SatStyle, rate: f32) {
        // Bass, mid and treble of the stack, then the cabinet's low and high edges and its bump.
        let (stack, cab) = match style {
            SatStyle::AmericanClean => ([3.0, -6.0, 4.0], [90.0, 6500.0, 2.0]),
            SatStyle::AmericanLead => ([4.0, -9.0, 3.0], [80.0, 5000.0, 4.0]),
            SatStyle::BritishCrunch => ([-2.0, 5.0, 2.0], [100.0, 5500.0, 3.0]),
            SatStyle::BritishLead => ([-1.0, 7.0, 3.0], [110.0, 4500.0, 5.0]),
            _ => {
                self.on = false;
                return;
            }
        };
        self.on = true;
        self.stack[0].set(Shape::LowShelf, 120.0, 0.7, stack[0], rate);
        self.stack[1].set(Shape::Bell, 650.0, 0.8, stack[1], rate);
        self.stack[2].set(Shape::HighShelf, 3000.0, 0.7, stack[2], rate);
        self.cab[0].set(Shape::HighPass, cab[0], 0.8, 0.0, rate);
        self.cab[1].set(Shape::LowPass, cab[1], 0.9, 0.0, rate);
        self.cab[2].set(Shape::Bell, 2200.0, 1.4, cab[2], rate);
    }

    #[inline]
    pub fn pre(&mut self, c: usize, x: f32) -> f32 {
        self.stack.iter_mut().fold(x, |v, f| f.tick(c, v))
    }

    #[inline]
    pub fn post(&mut self, c: usize, x: f32) -> f32 {
        self.cab.iter_mut().fold(x, |v, f| f.tick(c, v))
    }
}

/// The band's bass, mid, treble and presence after its curve.
#[derive(Clone, Copy, Default)]
pub struct Tone {
    pub on: bool,
    eq: [Biquad; 4],
}

impl Tone {
    pub fn set(&mut self, b: &SatBand, rate: f32) {
        let gains = [b.bass, b.mid, b.treble, b.presence];
        self.on = gains.iter().any(|g| *g != 0.0);
        if !self.on {
            return;
        }
        self.eq[0].set(Shape::LowShelf, 100.0, 0.7, gains[0], rate);
        self.eq[1].set(Shape::Bell, 1000.0, 0.7, gains[1], rate);
        self.eq[2].set(Shape::HighShelf, 5000.0, 0.7, gains[2], rate);
        self.eq[3].set(Shape::Bell, 3500.0, 1.2, gains[3], rate);
    }

    #[inline]
    pub fn run(&mut self, c: usize, x: f32) -> f32 {
        self.eq.iter_mut().fold(x, |v, f| f.tick(c, v))
    }
}

/// A square wave at half the input's pitch, flipping at every other rise through zero and
/// following the input's level: the breakdown's growl an octave down.
#[derive(Clone, Copy, Default)]
pub struct Octave {
    sign: [f32; 2],
    rising: [bool; 2],
    low: [f32; 2],
    env: [f32; 2],
    k: f32,
    fall: f32,
}

impl Octave {
    pub fn set(&mut self, rate: f32) {
        self.k = 1.0 - (-std::f32::consts::TAU * 500.0 / rate).exp();
        self.fall = crate::coeff(30.0, rate);
        for s in &mut self.sign {
            if *s == 0.0 {
                *s = 1.0;
            }
        }
    }

    #[inline]
    pub fn run(&mut self, c: usize, x: f32) -> f32 {
        self.low[c] += self.k * (x - self.low[c]);
        let up = self.low[c] > 0.0;
        if up && !self.rising[c] {
            self.sign[c] = -self.sign[c];
        }
        self.rising[c] = up;
        let a = x.abs();
        self.env[c] = if a > self.env[c] { a } else { a + self.fall * (self.env[c] - a) };
        self.sign[c] * self.env[c]
    }
}

/// How much quieter than its input a style at a drive leaves a sine at −12 dBFS, as the gain
/// that makes up for it.
pub fn makeup(style: SatStyle, drive_db: f32, curves: &[XCurve; 2]) -> f32 {
    const N: usize = 32;
    const AMP: f32 = 0.25;
    let (mut into, mut out) = (0.0, 0.0);
    for k in 0..N {
        let x = AMP * (std::f32::consts::TAU * (k as f32 + 0.5) / N as f32).sin();
        let y = crate::saturate::transfer(style, drive_db, curves, x);
        into += x * x;
        out += y * y;
    }
    if out <= 1e-12 { 1.0 } else { (into / out).sqrt().clamp(db(-36.0), db(12.0)) }
}

/// Lets a band's feedback through while there's sound coming in, and fades it over a few
/// hundred milliseconds once the input falls silent.
#[derive(Clone, Copy, Default)]
pub struct Fade {
    env: f32,
    fall: f32,
}

impl Fade {
    pub fn set(&mut self, rate: f32) {
        self.fall = crate::coeff(100.0, rate);
    }

    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> f32 {
        let a = x[0].abs().max(x[1].abs());
        self.env = if a > self.env { a } else { a + self.fall * (self.env - a) };
        (self.env * 300.0).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_octave_flips_at_half_the_pitch() {
        let rate = 48_000.0;
        let mut o = Octave::default();
        o.set(rate);
        let mut flips = 0;
        let mut last = 0.0f32;
        for i in 0..48_000 {
            let y = o.run(0, (std::f32::consts::TAU * 100.0 * i as f32 / rate).sin());
            if i > 4800 && y.signum() != last.signum() {
                flips += 1;
            }
            last = y;
        }
        assert!((85..=95).contains(&flips), "a 100 Hz tone makes a 50 Hz square, about 90 flips after the start: {flips}");
    }

    #[test]
    fn makeup_undoes_the_drive_at_moderate_levels() {
        let curves = [XCurve::line(), XCurve::soft()];
        assert!((makeup(SatStyle::Smooth, 0.0, &curves) - 1.0).abs() < 0.03);
        let m = makeup(SatStyle::Smooth, 12.0, &curves);
        assert!(m < 0.5 && m > 0.2, "{m}");
    }

    #[test]
    fn feedback_fades_after_the_input_stops() {
        let mut f = Fade::default();
        f.set(48_000.0);
        assert_eq!(f.run([0.5, 0.0]), 1.0);
        let mut g = 1.0;
        for _ in 0..48_000 {
            g = f.run([0.0; 2]);
        }
        assert!(g < 0.01, "{g}");
    }
}
