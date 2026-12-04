//! EQ match: bells fitted so an EQ makes one sound's average spectrum follow another's.

use crate::biquad::{band_response, eq_response};
use daw_core::fx::{Eq, EqBand, FilterShape};

/// How many frequencies the spectra are compared at.
pub const POINTS: usize = 96;
/// The most a match lifts or cuts anywhere.
const REACH_DB: f32 = 12.0;
/// Differences smaller than this are left alone.
const CLOSE_DB: f32 = 0.75;

/// The frequencies spectra are compared at, spaced evenly in octaves.
pub fn freqs() -> Vec<f32> {
    (0..POINTS).map(|i| 25.0 * (18_000.0f32 / 25.0).powf(i as f32 / (POINTS - 1) as f32)).collect()
}

/// Bells to add to `eq` so a sound with the spectrum `from` comes out like `to`, both in dB at
/// [`freqs`]. Their overall levels aren't matched, only their shape. At most `most` bands.
pub fn fit(eq: &Eq, from: &[f32], to: &[f32], rate: f32, most: usize) -> Vec<EqBand> {
    let fs = freqs();
    let mut target: Vec<f32> = to.iter().zip(from).map(|(t, f)| t - f).collect();
    for _ in 0..2 {
        target = (0..target.len()).map(|i| (target[i.saturating_sub(1)] + target[i] + target[(i + 1).min(target.len() - 1)]) / 3.0).collect();
    }
    let middle: Vec<f32> = fs.iter().zip(&target).filter(|(f, _)| (100.0..=8000.0).contains(*f)).map(|(_, t)| *t).collect();
    let level = middle.iter().sum::<f32>() / middle.len().max(1) as f32;
    let existing = eq_response(eq, rate, &fs, |_| true);
    let target: Vec<f32> = target.iter().zip(&existing).map(|(t, e)| (t - level).clamp(-REACH_DB, REACH_DB) - e).collect();
    bells(eq, target, rate, most, REACH_DB * 1.5)
}

/// Bells to add to `eq` so its response follows `points`, (frequency, dB) pairs drawn across
/// the display, between the lowest and highest of them. At most `most` bands.
pub fn fit_curve(eq: &Eq, points: &[[f32; 2]], rate: f32, most: usize) -> Vec<EqBand> {
    let mut pts: Vec<[f32; 2]> = points.iter().filter(|p| p[0] > 0.0 && p[1].is_finite()).copied().collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (Some(lo), Some(hi)) = (pts.first(), pts.last()) else { return Vec::new() };
    let (lo, hi) = (lo[0], hi[0]);
    let fs = freqs();
    let existing = eq_response(eq, rate, &fs, |_| true);
    let at = |f: f32| {
        let k = pts.partition_point(|p| p[0] < f).clamp(1, pts.len().max(2) - 1).min(pts.len() - 1);
        let (a, b) = (pts[k.saturating_sub(1)], pts[k]);
        if b[0] <= a[0] {
            return b[1];
        }
        let t = ((f / a[0]).ln() / (b[0] / a[0]).ln()).clamp(0.0, 1.0);
        a[1] + (b[1] - a[1]) * t
    };
    let target: Vec<f32> = fs.iter().zip(&existing).map(|(&f, e)| if (lo..=hi).contains(&f) { at(f).clamp(-30.0, 30.0) - e } else { 0.0 }).collect();
    bells(eq, target, rate, most, 30.0)
}

/// Bells that make up `target`, the change wanted in dB at [`freqs`], each up to `reach`.
fn bells(eq: &Eq, target: Vec<f32>, rate: f32, most: usize, reach: f32) -> Vec<EqBand> {
    let fs = freqs();
    let residual = |bands: &[EqBand]| -> Vec<f32> {
        let mut r = target.clone();
        for b in bands {
            for (r, g) in r.iter_mut().zip(band_response(b, eq.phase, rate, &fs)) {
                *r -= g;
            }
        }
        r
    };
    let mut bands: Vec<EqBand> = Vec::new();
    let mut at = Vec::new();
    while bands.len() < most {
        let r = residual(&bands);
        let Some((k, &peak)) = r.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())) else { break };
        if peak.abs() < CLOSE_DB {
            break;
        }
        let half = |i: &usize| r[*i].signum() == peak.signum() && r[*i].abs() >= peak.abs() / 2.0;
        let lo = (0..k).rev().take_while(half).last().unwrap_or(k);
        let hi = (k + 1..r.len()).take_while(half).last().unwrap_or(k);
        let width = 2f32.powf((fs[hi] / fs[lo]).log2().max(0.25));
        let q = (width.sqrt() / (width - 1.0)).clamp(0.3, 8.0);
        bands.push(EqBand { shape: FilterShape::Bell, q, ..EqBand::at(fs[k], peak) });
        at.push(k);
    }
    for _ in 0..6 {
        let r = residual(&bands);
        for (b, &k) in bands.iter_mut().zip(&at) {
            b.gain_db = (b.gain_db + r[k] * 0.6).clamp(-reach, reach);
        }
    }
    bands.retain(|b| b.gain_db.abs() >= CLOSE_DB / 2.0);
    bands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::RATE;

    #[test]
    fn a_sketched_curve_becomes_bands_that_follow_it() {
        let points = [[200.0, 0.0], [700.0, 6.0], [1000.0, 9.0], [1400.0, 6.0], [5000.0, 0.0]];
        let bands = fit_curve(&Eq::default(), &points, RATE, 8);
        assert!(!bands.is_empty() && bands.len() <= 8);
        let mut e = Eq::default();
        for b in bands {
            e.add(b);
        }
        let got = eq_response(&e, RATE, &[200.0, 1000.0, 5000.0], |_| true);
        assert!(got[0].abs() < 1.5 && (got[1] - 9.0).abs() < 1.5 && got[2].abs() < 1.5, "{got:?}");
        assert!(fit_curve(&Eq::default(), &[[1000.0, 0.0], [2000.0, 0.2]], RATE, 8).is_empty(), "nothing to do for a flat line");
    }

    #[test]
    fn a_known_difference_is_found_again() {
        let fs = freqs();
        let from: Vec<f32> = fs.iter().map(|f| -20.0 - 3.0 * (f / 1000.0).log2()).collect();
        let shape = [EqBand { q: 1.2, ..EqBand::at(250.0, 5.0) }, EqBand { q: 2.0, ..EqBand::at(3000.0, -6.0) }];
        let mut to = from.clone();
        for b in &shape {
            for (t, g) in to.iter_mut().zip(band_response(b, Default::default(), RATE, &fs)) {
                *t += g - 4.0 / shape.len() as f32;
            }
        }
        let bands = fit(&Eq::default(), &from, &to, RATE, 8);
        assert!(!bands.is_empty() && bands.len() <= 8);
        let mut got = from.clone();
        for b in &bands {
            for (g, r) in got.iter_mut().zip(band_response(b, Default::default(), RATE, &fs)) {
                *g += r;
            }
        }
        let diff: Vec<f32> = got.iter().zip(&to).map(|(g, t)| g - t).collect();
        let mean = diff.iter().sum::<f32>() / diff.len() as f32;
        let worst = diff.iter().fold(0.0f32, |m, d| m.max((d - mean).abs()));
        assert!(worst < 1.5, "matched to within {worst} dB with {} bands", bands.len());
        assert!(fit(&Eq::default(), &from, &from, RATE, 8).is_empty(), "the same sound needs nothing");
    }
}
