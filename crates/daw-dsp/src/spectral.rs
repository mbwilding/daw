//! Spectral dynamics for EQ bands: the sound is taken apart into short overlapping spectra,
//! each frequency within a band is compared with the threshold on its own, and only the loud
//! ones move, by as much as the band's shape reaches there.

use crate::analog;
use crate::detect::{Ballistics, Curve, db_fast, to_db};
use daw_core::fx::{DynamicsMode, EQ_BANDS, Eq, EqBand};
use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Below this share of the band's reach a frequency is left alone.
const REACH: f32 = 0.02;

struct Band {
    on: bool,
    keyed: bool,
    curve: Curve,
    timing: Ballistics,
    settings: EqBand,
    /// How much of the band's gain change each bin takes, and the bins where that is worth it.
    weight: Vec<f32>,
    from: usize,
    to: usize,
    env: Vec<f32>,
    reading: f32,
    /// Each bin's distance in octaves from the band's frequency, for the tilt.
    octaves: Vec<f32>,
    density: f32,
    tilt: f32,
    /// The band's long term level in dB, when its threshold follows it.
    auto: Option<f32>,
    keep: f32,
}

pub struct Spectral {
    n: usize,
    hop: usize,
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    scratch: Vec<C>,
    window: Vec<f32>,
    input: Vec<[f32; 2]>,
    key: Vec<[f32; 2]>,
    output: Vec<[f32; 2]>,
    count: usize,
    frame: Vec<C>,
    key_frame: Vec<C>,
    gains: Vec<f32>,
    bands: Vec<Band>,
    keyed: bool,
}

/// A Hann window of `n` points, for FFT frames.
pub fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect()
}

impl Spectral {
    /// Frames as long as `resolution` asks: low 1024 points, medium 2048, high and above 4096,
    /// at 48 kHz.
    pub fn with(rate: f32, resolution: daw_core::fx::Resolution) -> Spectral {
        use daw_core::fx::Resolution;
        let base = match resolution {
            Resolution::Low => 1024,
            Resolution::Medium => 2048,
            _ => 4096,
        };
        let n = base * ((rate / 48_000.0).round() as usize).max(1).next_power_of_two();
        let bins = n / 2 + 1;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let scratch = vec![C::default(); fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len())];
        let window = hann(n);
        let band = || Band {
            on: false,
            keyed: false,
            curve: Curve::default(),
            timing: Ballistics::default(),
            settings: EqBand::default(),
            weight: vec![0.0; bins],
            from: 0,
            to: 0,
            env: vec![0.0; bins],
            reading: 0.0,
            octaves: vec![0.0; bins],
            density: 0.0,
            tilt: 0.0,
            auto: None,
            keep: 0.0,
        };
        Spectral {
            n,
            hop: n / 4,
            fft,
            ifft,
            scratch,
            window,
            input: vec![[0.0; 2]; n],
            key: vec![[0.0; 2]; n],
            output: vec![[0.0; 2]; n],
            count: 0,
            frame: vec![C::default(); n],
            key_frame: vec![C::default(); n],
            gains: vec![0.0; bins],
            bands: (0..EQ_BANDS).map(|_| band()).collect(),
            keyed: false,
        }
    }

    pub fn latency(&self) -> usize {
        self.n
    }

    pub fn configure(&mut self, e: &Eq, rate: f32) {
        let frame_rate = rate / self.hop as f32;
        let n = self.n;
        self.keyed = false;
        for (band, b) in self.bands.iter_mut().zip(&e.bands) {
            band.on = b.active() && b.is_spectral();
            if !band.on {
                band.env.fill(0.0);
                band.reading = 0.0;
                continue;
            }
            band.keyed = b.keyed;
            self.keyed |= b.keyed;
            let mode = if b.range_db < 0.0 { DynamicsMode::Compress } else { DynamicsMode::Expand };
            band.curve = Curve { threshold: b.threshold_db, ratio: 2.0, knee: 6.0, range: b.range_db, mode };
            let (attack, release) = if b.auto_timing { crate::biquad::auto_times(b.freq) } else { (b.attack_ms, b.release_ms) };
            band.timing.set(attack, release, 0.0, frame_rate);
            band.density = b.density.clamp(0.0, 1.0);
            band.tilt = b.tilt;
            band.auto = if b.auto_threshold { Some(band.auto.unwrap_or(crate::biquad::AUTO_FROM - 3.0)) } else { None };
            band.keep = crate::coeff(1000.0, frame_rate);
            if band.settings.freq != b.freq || band.to == 0 {
                for (i, o) in band.octaves.iter_mut().enumerate() {
                    *o = ((i as f32 * rate / n as f32).max(1.0) / b.freq).log2();
                }
            }
            let shape = |s: &EqBand| (s.shape, s.freq, s.q, s.slope, s.slope_frac, s.range_db);
            if shape(&band.settings) != shape(b) || band.to == 0 {
                let range = b.range_db;
                for (i, w) in band.weight.iter_mut().enumerate() {
                    let f = i as f32 * rate / n as f32;
                    let reach = 20.0 * analog::response(b, range, f.max(1.0)).norm().max(1e-9).log10();
                    *w = if range.abs() > 0.01 { (reach / range).clamp(0.0, 1.0) } else { 0.0 };
                }
                band.from = band.weight.iter().position(|w| *w >= REACH).unwrap_or(0);
                band.to = band.weight.iter().rposition(|w| *w >= REACH).map_or(0, |i| i + 1);
            }
            band.settings = *b;
        }
    }

    pub fn process(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let (n, hop) = (self.n, self.hop);
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let out = self.output[self.count];
            self.input[n - hop + self.count] = *f;
            if let Some(k) = key {
                self.key[n - hop + self.count] = [k[2 * i], k[2 * i + 1]];
            }
            *f = out;
            self.count += 1;
            if self.count == hop {
                self.count = 0;
                self.output.copy_within(hop.., 0);
                self.output[n - hop..].fill([0.0; 2]);
                self.work(key.is_some());
                self.input.copy_within(hop.., 0);
                self.key.copy_within(hop.., 0);
            }
        }
    }

    fn work(&mut self, has_key: bool) {
        let n = self.n;
        let bins = n / 2 + 1;
        let calibrate = 4.0 / n as f32;
        for (i, slot) in self.frame.iter_mut().enumerate() {
            *slot = C::new(self.input[i][0] * self.window[i], self.input[i][1] * self.window[i]);
        }
        self.fft.process_with_scratch(&mut self.frame, &mut self.scratch);
        let keyed = self.keyed && has_key;
        if keyed {
            for (i, slot) in self.key_frame.iter_mut().enumerate() {
                *slot = C::new(self.key[i][0] * self.window[i], self.key[i][1] * self.window[i]);
            }
            self.fft.process_with_scratch(&mut self.key_frame, &mut self.scratch);
        }
        let level = |x: &[C], i: usize| {
            let m = x[(n - i) % n].conj();
            let (l, r) = ((x[i] + m) * 0.5, (x[i] - m) * 0.5);
            l.norm().max(r.norm()) * calibrate
        };
        self.gains.fill(0.0);
        for band in self.bands.iter_mut().filter(|b| b.on) {
            let heard = if band.keyed && keyed { &self.key_frame } else { &self.frame };
            let mut most = 0.0f32;
            let whole = if band.density > 0.0 || band.auto.is_some() {
                let power: f32 = (band.from..band.to).map(|i| level(heard, i).powi(2) * band.weight[i]).sum();
                10.0 * power.max(1e-12).log10()
            } else {
                0.0
            };
            if let Some(long) = band.auto.as_mut() {
                crate::biquad::follow_level(long, whole - 3.0, band.keep);
                band.curve.threshold = crate::biquad::auto_threshold(band.settings.threshold_db, *long);
            }
            for i in band.from..band.to {
                let own = to_db(level(heard, i));
                let heard = own + (whole - own) * band.density - band.tilt * band.octaves[i];
                let target = band.curve.gain(heard);
                let env = band.timing.step(band.env[i], target);
                band.env[i] = env;
                let change = env * band.weight[i];
                self.gains[i] += change;
                if change.abs() > most.abs() {
                    most = change;
                }
            }
            band.reading = most;
        }
        for i in 0..bins {
            let g = self.gains[i];
            if g != 0.0 {
                let g = db_fast(g);
                self.frame[i] *= g;
                if i > 0 && i < n / 2 {
                    self.frame[n - i] *= g;
                }
            }
        }
        self.ifft.process_with_scratch(&mut self.frame, &mut self.scratch);
        let scale = 1.0 / (n as f32 * 1.5);
        for (i, o) in self.output.iter_mut().enumerate() {
            let w = self.window[i] * scale;
            o[0] += self.frame[i].re * w;
            o[1] += self.frame[i].im * w;
        }
    }

    /// Each spectral band's deepest gain change in dB, as it is now.
    pub fn reading(&self, band: usize) -> Option<f32> {
        self.bands.get(band).filter(|b| b.on).map(|b| b.reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn run(e: &Eq, input: &[f32]) -> Vec<f32> {
        let mut s = Spectral::with(RATE, daw_core::fx::Resolution::Medium);
        s.configure(e, RATE);
        let mut buf = input.to_vec();
        for chunk in buf.chunks_mut(300) {
            s.process(chunk, None);
        }
        buf
    }

    #[test]
    fn only_the_loud_frequencies_in_the_band_move() {
        let mut e = Eq::default();
        e.add(EqBand { dynamic: true, spectral: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, q: 0.5, ..EqBand::at(2000.0, 0.0) });
        let loud: Vec<f32> = sine(2000.0, 0.5, 48_000).iter().zip(sine(2500.0, 0.003, 48_000)).map(|(a, b)| a + b).collect();
        let out = run(&e, &loud);
        let tail = |x: &[f32]| x[2 * 30_000..].to_vec();
        let level = |x: &[f32], f: f32| {
            let mut re = 0.0;
            let mut im = 0.0;
            for (i, s) in x.iter().step_by(2).enumerate() {
                let t = std::f32::consts::TAU * f * i as f32 / RATE;
                re += s * t.cos();
                im += s * t.sin();
            }
            2.0 * (re * re + im * im).sqrt() / (x.len() / 2) as f32
        };
        let (out, inp) = (tail(&out), tail(&loud));
        let loud_change = to_db(level(&out, 2000.0) / level(&inp, 2000.0));
        let quiet_change = to_db(level(&out, 2500.0) / level(&inp, 2500.0));
        assert!(loud_change < -8.0, "the loud tone comes down: {loud_change}");
        assert!(quiet_change.abs() < 1.5, "the quiet one beside it stays: {quiet_change}");
    }

    fn tone_change(e: &Eq, tones: &[(f32, f32)], at: f32) -> f32 {
        let input: Vec<f32> = (0..2 * 48_000).map(|i| tones.iter().map(|(f, a)| a * (std::f32::consts::TAU * f * (i / 2) as f32 / RATE).sin()).sum()).collect();
        let out = run(e, &input);
        let level = |x: &[f32]| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, s) in x.iter().step_by(2).enumerate() {
                let t = std::f32::consts::TAU * at * i as f32 / RATE;
                re += s * t.cos();
                im += s * t.sin();
            }
            (re * re + im * im).sqrt()
        };
        to_db(level(&out[2 * 30_000..]) / level(&input[2 * 30_000..]))
    }

    #[test]
    fn density_judges_by_the_whole_band_and_tilt_raises_the_threshold() {
        let spectral = |density: f32, tilt: f32| EqBand { dynamic: true, spectral: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, q: 0.5, density, tilt, ..EqBand::at(2000.0, 0.0) };
        let mut apart = Eq::default();
        apart.add(spectral(0.0, 0.0));
        let mut together = Eq::default();
        together.add(spectral(1.0, 0.0));
        let tones = [(2000.0, 0.5), (2500.0, 0.003)];
        assert!(tone_change(&apart, &tones, 2500.0).abs() < 1.5, "alone, the quiet tone stays");
        assert!(tone_change(&together, &tones, 2500.0) < -4.0, "judged with the band, it comes down too");

        let mut flat = Eq::default();
        flat.add(spectral(0.0, 0.0));
        let mut tilted = Eq::default();
        tilted.add(spectral(0.0, 6.0));
        let above = [(4000.0, 0.06)];
        assert!(tone_change(&flat, &above, 4000.0) < -1.0, "over the threshold an octave up");
        assert!(tone_change(&tilted, &above, 4000.0).abs() < 0.5, "under it once the threshold tilts up 6 dB there");
    }

    #[test]
    fn at_rest_it_passes_the_sound_delayed() {
        let mut e = Eq::default();
        e.add(EqBand { dynamic: true, spectral: true, threshold_db: 0.0, range_db: -12.0, ..EqBand::at(2000.0, 0.0) });
        let mut input = vec![0.0f32; 2 * 8192];
        input[2 * 100] = 1.0;
        input[2 * 100 + 1] = -1.0;
        let out = run(&e, &input);
        let at = 2 * (100 + 2048);
        assert!((out[at] - 1.0).abs() < 1e-3 && (out[at + 1] + 1.0).abs() < 1e-3, "{} {}", out[at], out[at + 1]);
    }
}
