//! Band-limited wavetables: every frame kept at each octave's harmonic count, so a note reads
//! the copy with nothing above Nyquist.

use daw_core::synthesizer::Table;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};

pub const FRAMES: usize = 64;
pub const CYCLE: usize = 2048;
const TOP: usize = 512;
const LEVELS: usize = 10;

struct Level {
    len: usize,
    harmonics: usize,
    data: Vec<f32>,
}

pub struct Wavetable {
    frames: usize,
    levels: Vec<Level>,
}

impl Wavetable {
    /// Build from single cycles of [`CYCLE`] samples each.
    pub fn from_cycles(cycles: &[Vec<f32>]) -> Wavetable {
        let frames = cycles.len().max(1);
        let mut planner = FftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(CYCLE);
        let spectra: Vec<Vec<Complex<f32>>> = cycles
            .iter()
            .map(|c| {
                let mut b: Vec<Complex<f32>> = (0..CYCLE).map(|i| Complex::new(c.get(i).copied().unwrap_or(0.0), 0.0)).collect();
                fwd.process(&mut b);
                b[0] = Complex::new(0.0, 0.0);
                b
            })
            .collect();
        let mut levels = Vec::with_capacity(LEVELS);
        let mut peaks = vec![0.0f32; frames];
        for l in 0..LEVELS {
            let harmonics = TOP >> l;
            let len = (harmonics * 4).max(64);
            let inv = planner.plan_fft_inverse(len);
            let mut data = vec![0.0; frames * len];
            for (f, spec) in spectra.iter().enumerate() {
                let mut b = vec![Complex::new(0.0, 0.0); len];
                for h in 1..=harmonics.min(len / 2 - 1) {
                    b[h] = spec[h];
                    b[len - h] = spec[CYCLE - h];
                }
                inv.process(&mut b);
                let out = &mut data[f * len..(f + 1) * len];
                for (o, v) in out.iter_mut().zip(&b) {
                    *o = v.re / CYCLE as f32;
                }
                if l == 0 {
                    peaks[f] = out.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
                }
                let scale = 1.0 / peaks[f];
                out.iter_mut().for_each(|v| *v *= scale);
            }
            levels.push(Level { len, harmonics, data });
        }
        Wavetable { frames, levels }
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Frame `f`'s full cycle of [`CYCLE`] samples, as it's read.
    pub fn cycle(&self, f: usize) -> &[f32] {
        let l = &self.levels[0];
        let f = f.min(self.frames - 1);
        &l.data[f * l.len..(f + 1) * l.len]
    }

    /// The copy to read for a note whose cycle steps `dt` (frequency over rate) each sample.
    pub fn level(&self, dt: f32) -> usize {
        let room = 0.5 / dt.max(1e-6);
        self.levels.iter().position(|l| l.harmonics as f32 <= room).unwrap_or(LEVELS - 1)
    }

    /// The table at `position` (0 to 1 across its frames) and phase `t` (0 to 1).
    #[inline]
    pub fn read(&self, level: usize, position: f32, t: f32) -> f32 {
        let l = &self.levels[level];
        let fp = position.clamp(0.0, 1.0) * (self.frames - 1) as f32;
        let f0 = (fp as usize).min(self.frames - 1);
        let f1 = (f0 + 1).min(self.frames - 1);
        let ff = fp - f0 as f32;
        let x = t * l.len as f32;
        let i0 = (x as usize) % l.len;
        let i1 = (i0 + 1) % l.len;
        let xf = x - x.floor();
        let a = &l.data[f0 * l.len..];
        let b = &l.data[f1 * l.len..];
        let va = a[i0] + (a[i1] - a[i0]) * xf;
        let vb = b[i0] + (b[i1] - b[i0]) * xf;
        va + (vb - va) * ff
    }

    /// As [`Wavetable::read`], stepping between frames instead of gliding when not `smooth`.
    #[inline]
    pub fn read_at(&self, level: usize, position: f32, t: f32, smooth: bool) -> f32 {
        if smooth {
            return self.read(level, position, t);
        }
        let step = (position.clamp(0.0, 1.0) * (self.frames - 1) as f32).round() / (self.frames - 1).max(1) as f32;
        self.read(level, step, t)
    }

    /// `points` samples of one cycle at `position`, for drawing.
    pub fn shape(&self, position: f32, points: usize) -> Vec<f32> {
        (0..points).map(|i| self.read(0, position, i as f32 / points as f32)).collect()
    }
}

fn blend(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn generate(table: Table, u: f32, x: f32) -> f32 {
    let sine = |x: f32| (x * TAU).sin();
    match table {
        Table::Basic => {
            let tri = 4.0 * ((x + 0.75).fract() - 0.5).abs() - 1.0;
            let saw = 2.0 * (x + 0.5).fract() - 1.0;
            let square = if x < 0.5 { 1.0 } else { -1.0 };
            let s = u * 3.0;
            match s {
                s if s < 1.0 => blend(sine(x), tri, s),
                s if s < 2.0 => blend(tri, saw, s - 1.0),
                s => blend(saw, square, s - 2.0),
            }
        }
        Table::Pulse => {
            let w = 0.5 - u * 0.47;
            if x < w { 1.0 } else { -1.0 }
        }
        Table::Harmonics => {
            let top = 1.0 + u * 31.0;
            (1..=32).map(|n| (top - (n - 1) as f32).clamp(0.0, 1.0) * sine(x * n as f32) / n as f32).sum()
        }
        Table::Formant => {
            const VOWELS: [[f32; 3]; 5] = [[800.0, 1150.0, 2900.0], [400.0, 1600.0, 2700.0], [350.0, 2300.0, 3000.0], [450.0, 800.0, 2830.0], [325.0, 700.0, 2530.0]];
            let v = u * 4.0;
            let (i, f) = ((v as usize).min(3), v - (v as usize).min(3) as f32);
            let formants: Vec<f32> = (0..3).map(|k| blend(VOWELS[i][k], VOWELS[i + 1][k], f)).collect();
            (1..=40)
                .map(|n| {
                    let hz = n as f32 * 110.0;
                    let a: f32 = formants.iter().enumerate().map(|(k, fc)| (-((hz - fc) / (90.0 + 40.0 * k as f32)).powi(2)).exp() / (1.0 + k as f32)).sum();
                    a * sine(x * n as f32)
                })
                .sum()
        }
        Table::Sync => {
            let r = 1.0 + u * 7.0;
            let t = (x * r).fract();
            (2.0 * t - 1.0) * (1.0 - x).sqrt()
        }
        Table::Fm => sine(x + u * 0.8 * sine(x * 2.0)),
        Table::Organ => {
            const BARS: [usize; 6] = [1, 2, 3, 4, 6, 8];
            BARS.iter().enumerate().map(|(k, &n)| (u * 6.0 - k as f32 + 1.0).clamp(0.0, 1.0) * sine(x * n as f32)).sum()
        }
        Table::Digital => {
            let mut v = sine(x) * (1.0 + u * 6.0);
            while v.abs() > 1.0 {
                v = v.signum() * 2.0 - v;
            }
            let steps = 2.0 + (1.0 - u) * 14.0;
            (v * steps).round() / steps
        }
    }
}

/// A built-in table, made the first time it's asked for.
pub fn builtin(table: Table) -> Arc<Wavetable> {
    static CACHE: [OnceLock<Arc<Wavetable>>; Table::ALL.len()] = [const { OnceLock::new() }; Table::ALL.len()];
    let i = Table::ALL.iter().position(|t| *t == table).unwrap_or(0);
    CACHE[i]
        .get_or_init(|| {
            let cycles: Vec<Vec<f32>> = (0..FRAMES).map(|f| (0..CYCLE).map(|i| generate(table, f as f32 / (FRAMES - 1) as f32, i as f32 / CYCLE as f32)).collect()).collect();
            Arc::new(Wavetable::from_cycles(&cycles))
        })
        .clone()
}

/// A wavetable from a recording: its pitch found from where it repeats, then cut into cycles
/// spread across it. `None` when no steady pitch shows.
pub fn from_audio(mono: &[f32], rate: f32) -> Option<Wavetable> {
    let period = pitch_period(mono, rate)?;
    let cycles = (mono.len() as f32 / period) as usize;
    if cycles < 1 {
        return None;
    }
    let frames = cycles.min(FRAMES);
    let cut: Vec<Vec<f32>> = (0..frames)
        .map(|k| {
            let start = if frames == 1 { 0.0 } else { (k * (cycles - 1) / (frames - 1)) as f32 * period };
            (0..CYCLE)
                .map(|i| {
                    let x = start + i as f32 / CYCLE as f32 * period;
                    let j = x as usize;
                    let f = x - j as f32;
                    let a = mono.get(j).copied().unwrap_or(0.0);
                    let b = mono.get(j + 1).copied().unwrap_or(a);
                    a + (b - a) * f
                })
                .collect()
        })
        .collect();
    Some(Wavetable::from_cycles(&cut))
}

/// The period of `mono` in samples by autocorrelation, between 30 Hz and 2 kHz.
pub fn pitch_period(mono: &[f32], rate: f32) -> Option<f32> {
    let look = &mono[..mono.len().min((rate * 0.25) as usize)];
    let (lo, hi) = ((rate / 2000.0) as usize, ((rate / 30.0) as usize).min(look.len() / 2));
    if hi <= lo + 2 {
        return None;
    }
    let energy: f32 = look.iter().map(|v| v * v).sum();
    if energy <= 1e-9 {
        return None;
    }
    let corr = |lag: usize| look.iter().zip(&look[lag..]).map(|(a, b)| a * b).sum::<f32>();
    let scores: Vec<f32> = (lo..=hi).map(corr).collect();
    let best = scores.iter().cloned().fold(f32::MIN, f32::max);
    if best < energy * 0.3 {
        return None;
    }
    let mut k = scores.iter().position(|&s| s >= best * 0.9)?;
    while k + 1 < scores.len() && scores[k + 1] > scores[k] {
        k += 1;
    }
    let lag = lo + k;
    let (a, b, c) = (corr(lag.saturating_sub(1)), corr(lag), corr(lag + 1));
    let d = a - 2.0 * b + c;
    let shift = if d.abs() > 1e-12 { 0.5 * (a - c) / d } else { 0.0 };
    Some(lag as f32 + shift.clamp(-0.5, 0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_high_note_reads_a_copy_without_harmonics_past_nyquist() {
        let t = builtin(Table::Basic);
        let rate = 48_000.0;
        let dt = 4000.0 / rate;
        let level = t.level(dt);
        assert!(t.levels[level].harmonics as f32 * 4000.0 <= rate * 0.5);
        assert_eq!(t.level(20.0 / rate), 0);
        let sine = t.shape(0.0, 64);
        assert!((sine[16] - 1.0).abs() < 0.02, "{}", sine[16]);
    }

    #[test]
    fn the_pitch_of_a_recording_is_found_and_cut_into_frames() {
        let rate = 48_000.0;
        let mono: Vec<f32> = (0..24_000).map(|i| (i as f32 * TAU * 220.0 / rate).sin()).collect();
        let period = pitch_period(&mono, rate).unwrap();
        assert!((period - rate / 220.0).abs() < 0.5, "{period}");
        let t = from_audio(&mono, rate).unwrap();
        assert_eq!(t.frames(), FRAMES);
        assert!(pitch_period(&vec![0.0; 1000], rate).is_none());
    }
}
