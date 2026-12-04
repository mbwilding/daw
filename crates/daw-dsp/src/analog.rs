//! The analogue filters the EQ's digital ones are drawn from, as responses in frequency. Natural
//! and linear phase are designed from these, so they keep their shape all the way to the top.

use daw_core::fx::{EqBand, FilterShape};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{FRAC_1_SQRT_2, PI};

/// A second order section in s, normalised to its frequency: (b0 + b1 s + b2 s²) / (a0 + a1 s + a2 s²).
#[derive(Clone, Copy, Default)]
struct Section {
    freq: f32,
    num: [f32; 3],
    den: [f32; 3],
}

impl Section {
    fn new(freq: f32, num: [f32; 3], den: [f32; 3]) -> Section {
        Section { freq, num, den }
    }

    #[inline]
    fn at(&self, f: f32) -> C {
        let w = f / self.freq;
        let n = C::new(self.num[0] - self.num[2] * w * w, self.num[1] * w);
        let d = C::new(self.den[0] - self.den[2] * w * w, self.den[1] * w);
        n / d
    }
}

const MOST: usize = 9;

/// The sections of `b` with its gain at `gain_db`, as the digital EQ builds it.
fn sections(b: &EqBand, gain_db: f32) -> ([Section; MOST], usize) {
    let mut s = [Section::default(); MOST];
    let (f, q) = (b.freq, b.q.max(0.01));
    let a = 10f32.powf(gain_db / 40.0);
    let shelf = |a: f32, q: f32, low: bool| {
        let k = a.sqrt() / q;
        if low { Section::new(f, [a * a, a * k, a], [1.0, k, a]) } else { Section::new(f, [a, a * k, a * a], [a, k, 1.0]) }
    };
    let n = match b.shape {
        FilterShape::Bell => {
            s[0] = Section::new(f, [1.0, a / q, 1.0], [1.0, 1.0 / (a * q), 1.0]);
            1
        }
        FilterShape::LowShelf => {
            s[0] = shelf(a, q, true);
            1
        }
        FilterShape::HighShelf => {
            s[0] = shelf(a, q, false);
            1
        }
        FilterShape::Notch => {
            s[0] = Section::new(f, [1.0, 0.0, 1.0], [1.0, 1.0 / q, 1.0]);
            1
        }
        FilterShape::BandPass => {
            s[0] = Section::new(f, [0.0, 1.0 / q, 0.0], [1.0, 1.0 / q, 1.0]);
            1
        }
        FilterShape::TiltShelf => {
            let (half, q) = (10f32.powf(gain_db / 80.0), q.min(0.71));
            s[0] = shelf(1.0 / half, q, true);
            s[1] = shelf(half, q, false);
            2
        }
        FilterShape::LowCut | FilterShape::HighCut => {
            let high = b.shape == FilterShape::LowCut;
            let order = (b.slope as usize / 6).clamp(1, 15);
            let pairs = order / 2;
            let mut n = 0;
            if order % 2 == 1 {
                s[0] = if high { Section::new(f, [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]) } else { Section::new(f, [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]) };
                n = 1;
            }
            for k in 0..pairs {
                let mut pq = 1.0 / (2.0 * (PI * (2 * k + 1) as f32 / (2 * order) as f32).cos());
                if k + 1 == pairs {
                    pq *= q / FRAC_1_SQRT_2;
                }
                s[n] = if high { Section::new(f, [0.0, 0.0, 1.0], [1.0, 1.0 / pq, 1.0]) } else { Section::new(f, [1.0, 0.0, 0.0], [1.0, 1.0 / pq, 1.0]) };
                n += 1;
            }
            n
        }
    };
    (s, n)
}

/// The analogue response of `b` with its gain at `gain_db`, at each frequency of `freqs`,
/// multiplied into `out`.
pub fn apply(b: &EqBand, gain_db: f32, freqs: impl Iterator<Item = f32>, out: &mut [C]) {
    let (s, n) = sections(b, gain_db);
    for (o, f) in out.iter_mut().zip(freqs) {
        for sec in &s[..n] {
            *o *= sec.at(f);
        }
    }
}

/// The analogue response of `b` at `f`.
pub fn response(b: &EqBand, gain_db: f32, f: f32) -> C {
    let mut out = [C::new(1.0, 0.0)];
    apply(b, gain_db, std::iter::once(f), &mut out);
    out[0]
}

/// What the soloed band lets through, as the digital solo filter does.
pub fn solo(b: &EqBand, f: f32) -> C {
    let s = match b.shape {
        FilterShape::LowShelf | FilterShape::LowCut => Section::new(b.freq, [1.0, 0.0, 0.0], [1.0, 1.0 / FRAC_1_SQRT_2, 1.0]),
        FilterShape::HighShelf | FilterShape::HighCut => Section::new(b.freq, [0.0, 0.0, 1.0], [1.0, 1.0 / FRAC_1_SQRT_2, 1.0]),
        _ => {
            let q = b.q.max(0.3);
            Section::new(b.freq, [0.0, 1.0 / q, 0.0], [1.0, 1.0 / q, 1.0])
        }
    };
    s.at(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biquad::band_response;
    use daw_core::fx::EqPhase;

    #[test]
    fn analogue_matches_digital_low_down_and_holds_its_shape_up_top() {
        let shapes = [FilterShape::Bell, FilterShape::LowShelf, FilterShape::HighShelf, FilterShape::Notch, FilterShape::BandPass, FilterShape::TiltShelf, FilterShape::LowCut, FilterShape::HighCut];
        for shape in shapes {
            let b = EqBand { used: true, shape, freq: 500.0, gain_db: 9.0, q: 1.3, slope: 30, ..EqBand::default() };
            let freqs = [50.0, 200.0, 400.0, 900.0, 2000.0];
            let digital = band_response(&b, EqPhase::ZeroLatency, 48_000.0, &freqs);
            for (f, d) in freqs.iter().zip(digital) {
                let a = 20.0 * response(&b, b.gain_db, *f).norm().max(1e-9).log10();
                assert!((a - d).abs() < 0.2 || (a < -60.0 && d < -60.0), "{shape:?} at {f} Hz: {a} vs {d}");
            }
        }
        let high = EqBand { used: true, freq: 16_000.0, gain_db: 12.0, q: 1.0, ..EqBand::default() };
        let at_peak = 20.0 * response(&high, 12.0, 16_000.0).norm().log10();
        let above = 20.0 * response(&high, 12.0, 23_000.0).norm().log10();
        assert!((at_peak - 12.0).abs() < 0.01 && above > 6.0, "no cramping: {above}");
    }
}
