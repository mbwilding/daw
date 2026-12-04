//! An oscillator's audio file, and what's worked out from it once: a wavetable cut by pitch and
//! a spectrum over time.

use super::tables::{self, Wavetable};
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use std::sync::{Arc, Mutex, Weak};

/// Stereo audio at its own rate.
pub struct SourceAudio {
    pub rate: f32,
    pub frames: Vec<[f32; 2]>,
}

impl SourceAudio {
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The frame at fractional `at`, wrapping.
    #[inline]
    pub fn at(&self, at: f64) -> [f32; 2] {
        let n = self.frames.len();
        if n == 0 {
            return [0.0; 2];
        }
        let at = at.rem_euclid(n as f64);
        let i = at as usize % n;
        let j = (i + 1) % n;
        let f = (at - at.floor()) as f32;
        let (a, b) = (self.frames[i], self.frames[j]);
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
    }

    fn mono(&self, most: usize) -> Vec<f32> {
        self.frames.iter().take(most).map(|f| 0.5 * (f[0] + f[1])).collect()
    }
}

const FFT: usize = 2048;
pub const HOP: usize = 512;
const BINS: usize = 512;

/// How loud each frequency is in each stretch of a file, smoothed into an envelope.
pub struct Spectra {
    pub count: usize,
    bin_hz: f32,
    levels: Vec<f32>,
    data: Vec<f32>,
}

impl Spectra {
    pub fn analyse(a: &SourceAudio) -> Spectra {
        let mono = a.mono((a.rate * 20.0) as usize);
        let window: Vec<f32> = (0..FFT).map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / FFT as f32).cos()).collect();
        let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT);
        let count = (mono.len().saturating_sub(FFT) / HOP + 1).max(1);
        let mut data = vec![0.0; count * BINS];
        let mut levels = vec![0.0; count];
        let mut buf = vec![Complex::new(0.0, 0.0); FFT];
        for f in 0..count {
            for (i, b) in buf.iter_mut().enumerate() {
                *b = Complex::new(mono.get(f * HOP + i).copied().unwrap_or(0.0) * window[i], 0.0);
            }
            fft.process(&mut buf);
            let raw: Vec<f32> = (0..BINS).map(|k| 0.5 * (buf[2 * k].norm() + buf[2 * k + 1].norm())).collect();
            let row = &mut data[f * BINS..(f + 1) * BINS];
            for (k, r) in row.iter_mut().enumerate() {
                let (lo, hi) = (k.saturating_sub(3), (k + 4).min(BINS));
                *r = raw[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
            }
            levels[f] = (mono[f * HOP..(f * HOP + FFT).min(mono.len())].iter().map(|v| v * v).sum::<f32>() / FFT as f32).sqrt();
        }
        let top = levels.iter().cloned().fold(0.0f32, f32::max).max(1e-9);
        levels.iter_mut().for_each(|l| *l /= top);
        Spectra { count, bin_hz: a.rate / (2 * BINS) as f32, levels, data }
    }

    /// How loud frame `frame` (fractional, wrapping) is, 0 to 1 against the loudest.
    pub fn level(&self, frame: f32) -> f32 {
        let (i, j, f) = self.pair(frame);
        self.levels[i] + (self.levels[j] - self.levels[i]) * f
    }

    /// The envelope at `hz` in frame `frame`.
    #[inline]
    pub fn envelope(&self, frame: f32, hz: f32) -> f32 {
        let (i, j, f) = self.pair(frame);
        let b = hz / self.bin_hz;
        if b >= (BINS - 1) as f32 || b < 0.0 {
            return 0.0;
        }
        let k = b as usize;
        let t = b - k as f32;
        let at = |row: usize| {
            let r = &self.data[row * BINS..];
            r[k] + (r[k + 1] - r[k]) * t
        };
        at(i) + (at(j) - at(i)) * f
    }

    fn pair(&self, frame: f32) -> (usize, usize, f32) {
        let n = self.count;
        let at = frame.rem_euclid(n as f32);
        let i = (at as usize).min(n - 1);
        (i, (i + 1) % n, at - i as f32)
    }
}

type Cache<T> = Mutex<Vec<(Weak<SourceAudio>, Arc<T>)>>;

fn cached<T>(cache: &Cache<T>, a: &Arc<SourceAudio>, make: impl FnOnce() -> Option<T>) -> Option<Arc<T>> {
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|(w, _)| w.strong_count() > 0);
    if let Some((_, t)) = c.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(a))) {
        return Some(t.clone());
    }
    let t = Arc::new(make()?);
    c.push((Arc::downgrade(a), t.clone()));
    Some(t)
}

/// The wavetable cut from `a` by its pitch, made once while `a` lives.
pub fn table_from(a: &Arc<SourceAudio>) -> Option<Arc<Wavetable>> {
    static CACHE: Cache<Wavetable> = Mutex::new(Vec::new());
    cached(&CACHE, a, || tables::from_audio(&a.mono((a.rate * 10.0) as usize), a.rate))
}

/// `a`'s spectrum over time, made once while `a` lives.
pub fn spectra_of(a: &Arc<SourceAudio>) -> Arc<Spectra> {
    static CACHE: Cache<Spectra> = Mutex::new(Vec::new());
    cached(&CACHE, a, || Some(Spectra::analyse(a))).unwrap_or_else(|| Arc::new(Spectra::analyse(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spectrum_of_a_tone_peaks_at_its_pitch_and_is_made_once() {
        let rate = 48_000.0;
        let a = Arc::new(SourceAudio { rate, frames: (0..48_000).map(|i| [(i as f32 * std::f32::consts::TAU * 1000.0 / rate).sin(); 2]).collect() });
        let s = spectra_of(&a);
        assert!(s.envelope(3.0, 1000.0) > s.envelope(3.0, 4000.0) * 10.0);
        assert!((s.level(2.0) - 1.0).abs() < 0.05);
        assert!(Arc::ptr_eq(&s, &spectra_of(&a)));
    }
}
