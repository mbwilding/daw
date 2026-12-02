//! Biquad filters from the RBJ cookbook, and the EQ built from them.

use daw_core::fx::Eq;
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    LowPass,
    HighPass,
    Bell,
    LowShelf,
    HighShelf,
}

/// A stereo biquad in transposed direct form II.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
    pub active: bool,
}

impl Default for Biquad {
    fn default() -> Self {
        Biquad { b: [1.0, 0.0, 0.0], a: [0.0, 0.0], z: [[0.0; 2]; 2], active: false }
    }
}

impl Biquad {
    pub fn set(&mut self, shape: Shape, freq: f32, q: f32, gain_db: f32, rate: f32) {
        let w = 2.0 * PI * (freq / rate).clamp(1e-5, 0.49);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q.max(0.05));
        let a = 10f32.powf(gain_db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::Bell => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            Shape::LowShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) - (a - 1.0) * cos + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * cos), a * ((a + 1.0) - (a - 1.0) * cos - k), (a + 1.0) + (a - 1.0) * cos + k, -2.0 * ((a - 1.0) + (a + 1.0) * cos), (a + 1.0) + (a - 1.0) * cos - k)
            }
            Shape::HighShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) + (a - 1.0) * cos + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * cos), a * ((a + 1.0) + (a - 1.0) * cos - k), (a + 1.0) - (a - 1.0) * cos + k, 2.0 * ((a - 1.0) - (a + 1.0) * cos), (a + 1.0) - (a - 1.0) * cos - k)
            }
        };
        self.b = [b0 / a0, b1 / a0, b2 / a0];
        self.a = [a1 / a0, a2 / a0];
        self.active = true;
    }

    /// The gain at `freq`, in dB.
    pub fn magnitude_db(&self, freq: f32, rate: f32) -> f32 {
        if !self.active {
            return 0.0;
        }
        let w = 2.0 * PI * freq / rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (self.b[0] + self.b[1] * c1 + self.b[2] * c2, -(self.b[1] * s1 + self.b[2] * s2));
        let (dr, di) = (1.0 + self.a[0] * c1 + self.a[1] * c2, -(self.a[0] * s1 + self.a[1] * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).max(1e-30).log10()
    }

    #[inline]
    pub fn tick(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        if !self.active {
            return;
        }
        for frame in buf.as_chunks_mut::<2>().0 {
            frame[0] = self.tick(0, frame[0]);
            frame[1] = self.tick(1, frame[1]);
        }
    }
}

/// The EQ's gain in dB at each of `freqs`.
pub fn eq_response(e: &Eq, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut fx = EqFx::default();
    fx.configure(e, rate);
    freqs.iter().map(|&f| fx.filters.iter().map(|b| b.magnitude_db(f, rate)).sum()).collect()
}

#[derive(Default)]
pub struct EqFx {
    filters: [Biquad; 6],
}

impl EqFx {
    pub fn configure(&mut self, e: &Eq, rate: f32) {
        let f = &mut self.filters;
        if e.low_cut > 20.5 {
            f[0].set(Shape::HighPass, e.low_cut, std::f32::consts::FRAC_1_SQRT_2, 0.0, rate);
        } else {
            f[0].active = false;
        }
        let shapes = [Shape::LowShelf, Shape::Bell, Shape::Bell, Shape::HighShelf];
        for (k, (band, shape)) in e.bands.iter().zip(shapes).enumerate() {
            if band.gain_db.abs() > 0.01 {
                f[k + 1].set(shape, band.freq, band.q, band.gain_db, rate);
            } else {
                f[k + 1].active = false;
            }
        }
        if e.high_cut < 19_900.0 {
            f[5].set(Shape::LowPass, e.high_cut, std::f32::consts::FRAC_1_SQRT_2, 0.0, rate);
        } else {
            f[5].active = false;
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for f in &mut self.filters {
            f.process(buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn through(e: &Eq, freq: f32) -> f32 {
        let mut fx = EqFx::default();
        fx.configure(e, RATE);
        let mut buf = sine(freq, 0.25, 48_000);
        fx.process(&mut buf);
        to_db(rms(&buf[48_000..]) / rms(&sine(freq, 0.25, 24_000)))
    }

    #[test]
    fn bells_shelves_and_cuts_shape_the_response() {
        let mut e = Eq::default();
        assert!(through(&e, 1000.0).abs() < 0.05, "flat by default");
        e.bands[1] = daw_core::fx::Band { freq: 1000.0, gain_db: 12.0, q: 1.0 };
        assert!((through(&e, 1000.0) - 12.0).abs() < 0.3);
        assert!(through(&e, 8000.0) < 1.0);
        e.bands[3].gain_db = -6.0;
        assert!((through(&e, 16_000.0) + 6.0).abs() < 1.0);
        let drawn = eq_response(&e, RATE, &[1000.0, 16_000.0]);
        assert!((drawn[0] - through(&e, 1000.0)).abs() < 0.3 && (drawn[1] - through(&e, 16_000.0)).abs() < 0.5);
        e.low_cut = 500.0;
        assert!(through(&e, 50.0) < -30.0);
        e.high_cut = 2000.0;
        assert!(through(&e, 16_000.0) < -30.0);
    }
}
