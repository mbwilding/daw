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
            b.gain_db = (b.gain_db + r[k] * 0.6).clamp(-REACH_DB * 1.5, REACH_DB * 1.5);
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
