//! Finds transients, the starts of hits and notes, by spectral flux: how much the spectrum
//! grows from one short frame to the next. Peaks of it above a local threshold are onsets,
//! each moved back to where its attack starts.

use crate::Clip;
use rustfft::{FftPlanner, num_complex::Complex};
use std::sync::Arc;

/// Seconds into the clip where hits start. `sensitivity` runs from 0, only the clearest, to 1,
/// nearly every change; `min_gap` is the least time between two.
pub fn transients(clip: &Arc<Clip>, sensitivity: f32, min_gap: f64) -> Vec<f64> {
    let pinned = clip.pin();
    let _ = clip.ensure(0..clip.frames());
    let rate = clip.rate as f64;
    let mono: Vec<f32> = (0..clip.frames()).map(|i| pinned.clip().frame(i).map_or(0.0, |[l, r]| (l + r) * 0.5)).collect();
    drop(pinned);
    let n = ((rate * 0.023) as usize).next_power_of_two().max(256);
    let hop = n / 4;
    if mono.len() < n {
        return Vec::new();
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
    let frames = (mono.len() - n) / hop + 1;
    let mut prev = vec![0.0f32; n / 2];
    let mut buf = vec![Complex::default(); n];
    let mut flux = Vec::with_capacity(frames);
    for k in 0..frames {
        let at = k * hop;
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex::new(mono[at + i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mut sum = 0.0;
        for (p, b) in prev.iter_mut().zip(&buf) {
            let m = (1.0 + 100.0 * b.norm()).ln();
            sum += (m - *p).max(0.0);
            *p = m;
        }
        flux.push(sum);
    }
    if let Some(f) = flux.first_mut() {
        *f = 0.0;
    }
    let top = flux.iter().copied().fold(0.0f32, f32::max);
    if top <= 0.0 {
        return Vec::new();
    }
    let s = sensitivity.clamp(0.0, 1.0);
    let reach = ((0.15 * rate) as usize / hop).max(2);
    let floor = (top * (0.02 + 0.3 * (1.0 - s).powi(2))).max(0.02 * n as f32);
    let lift = 1.2 + 1.3 * (1.0 - s);
    let mut picked: Vec<(usize, f32)> = Vec::new();
    let gap = ((min_gap * rate) as usize / hop).max(1);
    for k in 1..frames.saturating_sub(1) {
        let (a, b) = (k.saturating_sub(reach), (k + reach + 1).min(frames));
        let mean = flux[a..b].iter().sum::<f32>() / (b - a) as f32;
        let near = &flux[k.saturating_sub(3)..(k + 4).min(frames)];
        if flux[k] < floor || flux[k] < mean * lift || near.iter().any(|&v| v > flux[k]) {
            continue;
        }
        match picked.last_mut() {
            Some(last) if k - last.0 < gap => {
                if flux[k] > last.1 {
                    *last = (k, flux[k]);
                }
            }
            _ => picked.push((k, flux[k])),
        }
    }
    let mut starts: Vec<f64> = Vec::with_capacity(picked.len());
    for (k, _) in picked {
        let t = attack(&mono, k * hop, n, hop) as f64 / rate;
        if starts.last().is_none_or(|&last| t - last >= min_gap) {
            starts.push(t);
        }
    }
    starts
}

/// Where the attack inside the frame at `at` starts: the first sample, before the loudest
/// point, whose level rises a tenth of the way from the quiet before it, moved back to a zero
/// crossing up to two thirds of a millisecond before.
fn attack(x: &[f32], at: usize, n: usize, hop: usize) -> usize {
    let (a, b) = (at.saturating_sub(hop), (at + n).min(x.len()));
    if b <= a + 1 {
        return at;
    }
    let env: Vec<f32> = {
        let mut e = 0.0f32;
        x[a..b].iter().map(|v| {
            e = v.abs().max(e * 0.995);
            e
        }).collect()
    };
    let peak_at = env.iter().enumerate().fold(0, |m, (i, &v)| if v > env[m] { i } else { m });
    let quiet = env[..=peak_at].iter().copied().fold(f32::MAX, f32::min);
    let level = quiet + (env[peak_at] - quiet) * 0.1;
    let mut i = env[..=peak_at].iter().position(|&v| v >= level).unwrap_or(peak_at) + a;
    let stop = i.saturating_sub(32);
    while i > stop && i > 0 && (x[i - 1] >= 0.0) == (x[i] >= 0.0) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_each_hit_within_a_couple_of_milliseconds() {
        let rate = 48_000;
        let hits = [0.25, 0.6, 0.85, 1.4, 1.75];
        let mut wave = vec![0.0f32; rate * 2];
        let mut seed = 1u32;
        for (k, &t) in hits.iter().enumerate() {
            let start = (t * rate as f64) as usize;
            let loud = if k % 2 == 0 { 0.8 } else { 0.35 };
            for i in 0..4800 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 9) as f32 / (1 << 23) as f32 - 1.0;
                wave[start + i] += noise * loud * (-(i as f32) / 900.0).exp();
            }
        }
        for (i, s) in wave.iter_mut().enumerate() {
            *s += (i as f32 * 0.02).sin() * 0.03;
        }
        let clip = Arc::new(Clip::from_planes("hits", rate as u32, [wave.clone(), wave]));
        let found = transients(&clip, 0.5, 0.05);
        assert_eq!(found.len(), hits.len(), "{found:?}");
        for (f, h) in found.iter().zip(hits) {
            assert!((f - h).abs() < 0.002, "found {f}, hit at {h}");
        }
    }

    #[test]
    fn a_steady_tone_has_none() {
        let rate = 48_000;
        let wave: Vec<f32> = (0..rate).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let clip = Arc::new(Clip::from_planes("tone", rate as u32, [wave.clone(), wave]));
        assert!(transients(&clip, 0.5, 0.05).is_empty());
    }
}
