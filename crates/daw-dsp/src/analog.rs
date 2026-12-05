//! The analogue filters the EQ's digital ones are drawn from, as responses in frequency. Natural
//! and linear phase are designed from these, so they keep their shape all the way to the top.

use daw_core::fx::{BRICKWALL, EqBand, FilterShape};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{FRAC_1_SQRT_2, PI};

/// A second order section in s, normalised to its frequency: (b0 + b1 s + b2 s²) / (a0 + a1 s + a2 s²).
#[derive(Clone, Copy, Default)]
pub(crate) struct Section {
    pub(crate) freq: f32,
    pub(crate) num: [f32; 3],
    pub(crate) den: [f32; 3],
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

pub(crate) const MOST: usize = 14;

/// The most first order corners a fractional slope's ladder takes, two to a section.
const LADDER: usize = 10;

/// The highest corner of an analogue flat tilt.
const TILT_TOP: f32 = 60_000.0;

/// Pole and zero pairs in a flat tilt's ladder, two to a section.
const TILT_PAIRS: usize = 16;

/// Octaves from 20 Hz to 20 kHz, which a flat tilt's gain spreads across.
const TILT_SPAN: f32 = 9.965_784;

/// A flat tilt from 5 Hz to `top`: alternating corners spaced so each zero and pole step by
/// the slope, scaled to unity at the band's frequency.
pub(crate) fn tilt(b: &EqBand, gain_db: f32, top: f32, s: &mut [Section]) -> usize {
    let slope = gain_db / TILT_SPAN;
    let (lo, hi) = (5.0f32, top.max(100.0));
    let step = (hi / lo).log2() / TILT_PAIRS as f32;
    let gap = 2f32.powf(step * slope.abs() / 6.0);
    let corner = |k: usize| lo * 2f32.powf(step * k as f32);
    let n = TILT_PAIRS / 2;
    for (j, sec) in s.iter_mut().enumerate().take(n) {
        let (c1, c2) = (corner(2 * j), corner(2 * j + 1));
        let ([z1, z2], [p1, p2]) = if slope >= 0.0 { ([c1, c2], [c1 * gap, c2 * gap]) } else { ([c1 * gap, c2 * gap], [c1, c2]) };
        let f = (c1 * c2).sqrt();
        *sec = Section::new(f, [1.0, f / z1 + f / z2, f * f / (z1 * z2)], [1.0, f / p1 + f / p2, f * f / (p1 * p2)]);
    }
    let at: C = s[..n].iter().map(|x| x.at(b.freq)).product();
    let k = 1.0 / at.norm().max(1e-9);
    s[0].num = s[0].num.map(|v| v * k);
    n
}

/// A Butterworth shelf of `order`, `low` or high, lifting by `gain_db`, with its middle at `f`.
fn shelf_of(order: usize, low: bool, gain_db: f32, f: f32, s: &mut [Section]) -> usize {
    let v = 10f32.powf(gain_db / 20.0);
    let c = v.powf(1.0 / order as f32);
    let freq = if low { f / v.powf(0.5 / order as f32) } else { f * v.powf(0.5 / order as f32) };
    let mut n = 0;
    if order % 2 == 1 {
        s[0] = if low { Section::new(freq, [c, 1.0, 0.0], [1.0, 1.0, 0.0]) } else { Section::new(freq, [1.0, c, 0.0], [1.0, 1.0, 0.0]) };
        n = 1;
    }
    for k in 1..=order / 2 {
        let sigma = (PI * (2 * k - 1) as f32 / (2 * order) as f32).sin();
        s[n] = if low { Section::new(freq, [c * c, 2.0 * c * sigma, 1.0], [1.0, 2.0 * sigma, 1.0]) } else { Section::new(freq, [1.0, 2.0 * c * sigma, c * c], [1.0, 2.0 * sigma, 1.0]) };
        n += 1;
    }
    n
}

/// The sections of `b` with its gain at `gain_db`, as the digital EQ builds it.
fn sections(b: &EqBand, gain_db: f32) -> ([Section; MOST], usize) {
    sections_to(b, gain_db, TILT_TOP)
}

/// A second order section from s² + `a` s + `c` over s² + `b` s + `d`, s counted in `f`.
fn quadratic(f: f32, num: [f32; 2], den: [f32; 2]) -> Section {
    let rho = den[1].max(1e-12).sqrt();
    Section::new(f * rho, [num[1] / (rho * rho), num[0] / rho, 1.0], [den[1] / (rho * rho), den[0] / rho, 1.0])
}

/// The roots of s² - `r`·`bw` s + 1, which the band transform takes a prototype root `r` to.
fn band_roots(r: C, bw: f32) -> [C; 2] {
    let rb = r * bw;
    let d = (rb * rb - C::new(4.0, 0.0)).sqrt();
    [(rb + d) * 0.5, (rb - d) * 0.5]
}

/// The quadratic factor (a, c) of s² + a s + c with roots `x` and its conjugate.
fn factor(x: C) -> [f32; 2] {
    [-2.0 * x.re, x.norm_sqr()]
}

/// Bells, notches and all passes of `order` (one for each 12 dB per octave): a Butterworth low
/// shelf or low pass of that order moved about `f` by the band transform, so the band keeps
/// its edges while its skirts grow steeper.
fn peak(shape: FilterShape, order: usize, gain_db: f32, f: f32, q: f32, s: &mut [Section]) -> usize {
    let bw = 1.0 / q;
    let g = 10f32.powf(gain_db / 20.0);
    let (wp, wz) = (g.powf(-0.5 / order as f32), g.powf(0.5 / order as f32));
    let mut n = 0;
    for k in 1..=order.div_ceil(2) {
        let theta = PI / 2.0 + PI * (2 * k - 1) as f32 / (2 * order) as f32;
        let unit = C::new(theta.cos(), theta.sin());
        let real = 2 * k - 1 == order;
        let (poles, zeros) = match shape {
            FilterShape::Bell => (band_roots(unit * wp, bw), Some(band_roots(unit * wz, bw))),
            _ => (band_roots(unit.inv(), bw), None),
        };
        if real {
            let den = if shape == FilterShape::Bell { [wp * bw, 1.0] } else { [bw, 1.0] };
            let num = match shape {
                FilterShape::Bell => [wz * bw, 1.0],
                FilterShape::Notch => [0.0, 1.0],
                _ => [-bw, 1.0],
            };
            s[n] = quadratic(f, num, den);
            n += 1;
            continue;
        }
        for (j, &p) in poles.iter().enumerate() {
            let den = factor(p);
            let num = match (shape, zeros) {
                (FilterShape::Bell, Some(z)) => factor(z[j]),
                (FilterShape::Notch, _) => [0.0, 1.0],
                _ => [-den[0], den[1]],
            };
            s[n] = quadratic(f, num, den);
            n += 1;
        }
    }
    n
}

/// A Butterworth cut at `f` of `slope` dB per octave, a high pass when `high`: whole orders
/// as sections, the last with `q`, and what is left of a 6 dB step as a ladder of first order
/// corners that tilts by just that much, out to `end`.
fn cut_of(high: bool, slope: f32, f: f32, q: f32, end: f32, s: &mut [Section]) -> usize {
    let order = ((slope / 6.0).floor() as usize).min(16);
    let frac = if order >= 16 { 0.0 } else { slope / 6.0 - order as f32 };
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
    if frac > 0.01 {
        n += ladder(high, frac, f, end, &mut s[n..]);
    }
    n
}

/// First order corners from `f` out to `end`, each pole a share `frac` of the gap to its zero,
/// so the response falls by `frac` times 6 dB per octave past `f`.
fn ladder(high: bool, frac: f32, f: f32, end: f32, s: &mut [Section]) -> usize {
    let span = (if high { f / end.max(1.0) } else { end / f }).log2().max(1.0);
    let corners = ((span / 0.75).ceil() as usize).clamp(2, LADDER).next_multiple_of(2);
    let step = 2f32.powf(0.75);
    let corner = |k: usize| if high { f / step.powi(k as i32) } else { f * step.powi(k as i32) };
    let gap = step.powf(frac);
    let mut n = 0;
    for pair in 0..corners / 2 {
        let (c1, c2) = (corner(2 * pair), corner(2 * pair + 1));
        let ([z1, z2], [p1, p2]) = if high { ([c1 / gap, c2 / gap], [c1, c2]) } else { ([c1 * gap, c2 * gap], [c1, c2]) };
        let w = (p1 * p2).sqrt();
        let (num, den) = if high { ([1.0, (z1 + z2) / w, z1 * z2 / (w * w)], [1.0, (p1 + p2) / w, p1 * p2 / (w * w)]) } else { ([z1 * z2 / (w * w), (z1 + z2) / w, 1.0], [p1 * p2 / (w * w), (p1 + p2) / w, 1.0]) };
        let num = if high { [num[2], num[1], num[0]] } else { num };
        let den = if high { [den[2], den[1], den[0]] } else { den };
        let k = if high { 1.0 } else { p1 * p2 / (z1 * z2) };
        s[n] = Section::new(w, num.map(|v| v * k), den);
        n += 1;
    }
    n
}

/// Scale `s` so its response at `f` is one.
fn unity_at(s: &mut [Section], f: f32) {
    let at: C = s.iter().map(|x| x.at(f)).product();
    if let Some(first) = s.first_mut() {
        let k = 1.0 / at.norm().max(1e-9);
        first.num = first.num.map(|v| v * k);
    }
}

/// The sections of `b`, a flat tilt's corners running up to `top`. A brickwall has none: it
/// is an ideal step.
pub(crate) fn sections_to(b: &EqBand, gain_db: f32, top: f32) -> ([Section; MOST], usize) {
    let mut s = [Section::default(); MOST];
    let (f, q) = (b.freq, b.q_at(gain_db).max(0.01));
    let slope = b.slope_db();
    if !b.plain_slope() {
        let n = match b.shape {
            FilterShape::Bell | FilterShape::Notch | FilterShape::AllPass => peak(b.shape, ((slope / 12.0).round() as usize).clamp(1, 8), gain_db, f, q, &mut s),
            FilterShape::LowCut | FilterShape::HighCut if slope < BRICKWALL as f32 => cut_of(b.shape == FilterShape::LowCut, slope, f, q, if b.shape == FilterShape::LowCut { 10.0 } else { top }, &mut s),
            FilterShape::BandPass => {
                let width = 2f32.powf((1.0 / (2.0 * q)).asinh() / std::f32::consts::LN_2);
                let half = slope / 2.0;
                let n = cut_of(true, half, f / width, FRAC_1_SQRT_2, 10.0, &mut s);
                let n = n + cut_of(false, half, f * width, FRAC_1_SQRT_2, top, &mut s[n..]);
                unity_at(&mut s[..n], f);
                n
            }
            _ => 0,
        };
        if n > 0 || slope == 0.0 {
            return (s, n);
        }
    }
    let steep = slope != 12.0;
    let shelf_order = ((slope / 6.0).round() as usize).clamp(1, 8);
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
        FilterShape::LowShelf if steep => shelf_of(shelf_order, true, gain_db, f, &mut s),
        FilterShape::HighShelf if steep => shelf_of(shelf_order, false, gain_db, f, &mut s),
        FilterShape::LowShelf => {
            s[0] = shelf(a, q, true);
            1
        }
        FilterShape::HighShelf => {
            s[0] = shelf(a, q, false);
            1
        }
        FilterShape::TiltShelf if steep => {
            let n = shelf_of(shelf_order, true, -gain_db / 2.0, f, &mut s);
            n + shelf_of(shelf_order, false, gain_db / 2.0, f, &mut s[n..])
        }
        FilterShape::FlatTilt => tilt(b, gain_db, top, &mut s),
        FilterShape::AllPass => {
            s[0] = Section::new(f, [1.0, -1.0 / q, 1.0], [1.0, 1.0 / q, 1.0]);
            1
        }
        FilterShape::LowCut | FilterShape::HighCut if slope >= BRICKWALL as f32 => 0,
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
        FilterShape::LowCut | FilterShape::HighCut => cut_of(b.shape == FilterShape::LowCut, slope.clamp(6.0, 96.0), f, q, 10.0, &mut s),
    };
    (s, n)
}

/// The analogue response of `b` with its gain at `gain_db`, at each frequency of `freqs`,
/// multiplied into `out`.
pub fn apply(b: &EqBand, gain_db: f32, freqs: impl Iterator<Item = f32>, out: &mut [C]) {
    let (s, n) = sections(b, gain_db);
    let brick = matches!(b.shape, FilterShape::LowCut | FilterShape::HighCut) && b.slope_db() >= BRICKWALL as f32;
    for (o, f) in out.iter_mut().zip(freqs) {
        for sec in &s[..n] {
            *o *= sec.at(f);
        }
        if brick {
            *o *= brickwall(b, f);
        }
    }
}

/// An ideal cut, eased over a twelfth of an octave so its ringing stays short.
fn brickwall(b: &EqBand, f: f32) -> f32 {
    let x = ((f.max(1e-3) / b.freq).log2() * 12.0).clamp(-0.5, 0.5) + 0.5;
    let pass = 0.5 - 0.5 * (PI * x).cos();
    if b.shape == FilterShape::LowCut { pass } else { 1.0 - pass }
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
        for shape in FilterShape::ALL {
            for slope in [12, 30] {
            let b = EqBand { used: true, shape, freq: 500.0, gain_db: 9.0, q: 1.3, slope, ..EqBand::default() };
            let freqs = [50.0, 200.0, 400.0, 900.0, 2000.0];
            let digital = band_response(&b, EqPhase::ZeroLatency, 48_000.0, &freqs);
            for (f, d) in freqs.iter().zip(digital) {
                let a = 20.0 * response(&b, b.gain_db, *f).norm().max(1e-9).log10();
                assert!((a - d).abs() < 0.2 || (a < -60.0 && d < -60.0), "{shape:?} {slope} at {f} Hz: {a} vs {d}");
            }
            }
        }
        let high = EqBand { used: true, freq: 16_000.0, gain_db: 12.0, q: 1.0, ..EqBand::default() };
        let at_peak = 20.0 * response(&high, 12.0, 16_000.0).norm().log10();
        let above = 20.0 * response(&high, 12.0, 23_000.0).norm().log10();
        assert!((at_peak - 12.0).abs() < 0.01 && above > 6.0, "no cramping: {above}");
    }

    fn db_at(b: &EqBand, f: f32) -> f32 {
        20.0 * response(b, b.gain_db, f).norm().max(1e-9).log10()
    }

    #[test]
    fn a_flat_tilt_slopes_evenly_through_its_frequency() {
        let b = EqBand { used: true, shape: FilterShape::FlatTilt, freq: 1000.0, gain_db: 10.0, ..EqBand::default() };
        let per_octave = 10.0 / TILT_SPAN;
        for octaves in [-5.0f32, -2.0, 0.0, 1.0, 3.0] {
            let f = 1000.0 * 2f32.powf(octaves);
            assert!((db_at(&b, f) - per_octave * octaves).abs() < 0.3, "{octaves} octaves: {}", db_at(&b, f));
        }
        let digital = band_response(&b, EqPhase::ZeroLatency, 48_000.0, &[125.0, 1000.0, 8000.0]);
        assert!((digital[0] + 3.0 * per_octave).abs() < 0.3 && digital[1].abs() < 0.2 && (digital[2] - 3.0 * per_octave).abs() < 0.4, "{digital:?}");
    }

    #[test]
    fn steeper_shelves_all_pass_brickwalls_and_gain_q() {
        let shelf = |slope: u8| EqBand { used: true, shape: FilterShape::LowShelf, freq: 1000.0, gain_db: 12.0, q: 0.71, slope, ..EqBand::default() };
        let (gentle, steep) = (shelf(12), shelf(48));
        assert!((db_at(&steep, 1000.0) - 6.0).abs() < 0.3, "half way at its frequency: {}", db_at(&steep, 1000.0));
        assert!(db_at(&steep, 500.0) > db_at(&gentle, 500.0) + 0.5 && db_at(&steep, 2000.0) < db_at(&gentle, 2000.0) - 0.5, "steeper either side");
        assert!((db_at(&shelf(6), 1000.0) - 6.0).abs() < 0.3);

        let all = EqBand { used: true, shape: FilterShape::AllPass, freq: 1000.0, q: 2.0, ..EqBand::default() };
        for f in [100.0, 1000.0, 9000.0] {
            assert!(db_at(&all, f).abs() < 0.01);
            assert!(band_response(&all, EqPhase::ZeroLatency, 48_000.0, &[f])[0].abs() < 0.01);
        }
        assert!((response(&all, 0.0, 1000.0).arg().abs() - PI).abs() < 0.01, "half a turn at its frequency");

        let brick = EqBand { used: true, shape: FilterShape::HighCut, freq: 1000.0, slope: daw_core::fx::BRICKWALL, ..EqBand::default() };
        assert!(db_at(&brick, 900.0).abs() < 0.01 && db_at(&brick, 1100.0) < -100.0, "an ideal step");
        assert!(band_response(&brick, EqPhase::ZeroLatency, 48_000.0, &[2000.0])[0] < -90.0, "as steep as it goes at zero latency");

        let bell = |gain_q: bool| EqBand { used: true, freq: 1000.0, gain_db: 3.0, q: 1.0, gain_q, ..EqBand::default() };
        assert!(db_at(&bell(true), 2000.0) > db_at(&bell(false), 2000.0) + 0.3, "a small lift is wider");
        assert!(bell(true).q_at(18.0) > 1.0, "and a big one narrower");
    }
}
