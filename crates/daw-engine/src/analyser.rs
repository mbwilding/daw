//! Master bus analysis off the audio thread: spectrum, EBU R128 loudness, peak and phase.

use crate::processor::Shared;
use rustfft::num_complex::Complex;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const BANDS: usize = 64;
/// Bands of the watched effect's spectrum, spaced evenly in log frequency over this range.
pub const WATCH_BANDS: usize = 160;
pub const WATCH_LOW: f32 = 10.0;
pub const WATCH_HIGH: f32 = 30_000.0;
const FFT: usize = 4096;
/// The quietest level the spectrum shows; its bands run from here to 0 dB.
pub const FLOOR_DB: f32 = -72.0;

#[derive(Clone, Debug)]
pub struct Analysis {
    pub spectrum: [f32; BANDS],
    pub momentary: f32,
    pub short_term: f32,
    pub integrated: f32,
    pub peak_db: f32,
    pub correlation: f32,
    /// The watched effect's output, 0 to 1 over the analyser's floor.
    pub watch: [f32; WATCH_BANDS],
    /// The watched effect's output loudness: momentary, short-term and integrated, and its
    /// true peak in dB.
    pub watch_loudness: [f32; 4],
}

impl Default for Analysis {
    fn default() -> Self {
        Self { spectrum: [0.0; BANDS], momentary: f32::NEG_INFINITY, short_term: f32::NEG_INFINITY, integrated: f32::NEG_INFINITY, peak_db: f32::NEG_INFINITY, correlation: 0.0, watch: [0.0; WATCH_BANDS], watch_loudness: [f32::NEG_INFINITY; 4] }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The ITU-R BS.1770 K-weighting pre-filter and RLB high pass, for any sample rate.
fn k_weighting(fs: f64) -> [Biquad; 2] {
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        z: [0.0; 2],
    };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [0.0; 2] };
    [shelf, high_pass]
}

fn lufs(mean_square: f64) -> f32 {
    if mean_square <= 1e-12 { f32::NEG_INFINITY } else { (-0.691 + 10.0 * mean_square.log10()) as f32 }
}

/// EBU R128 loudness and true peak of a stereo signal, in 100 ms steps.
pub(crate) struct Loudness {
    filters: [[Biquad; 2]; 2],
    sub_len: usize,
    sub_count: usize,
    sub_energy: f64,
    sub_peak: f32,
    subs: Vec<f64>,
    peaks: Vec<f32>,
    blocks: Vec<f64>,
    true_peak: daw_dsp::TruePeak,
    /// Work out the integrated loudness only when asked, not every 100 ms.
    offline: bool,
    pub momentary: f32,
    pub short_term: f32,
    pub integrated: f32,
    pub peak_db: f32,
}

impl Loudness {
    pub fn new(sample_rate: f64) -> Self {
        let k = k_weighting(sample_rate);
        Self {
            filters: [k, k],
            sub_len: (sample_rate / 10.0) as usize,
            sub_count: 0,
            sub_energy: 0.0,
            sub_peak: 0.0,
            subs: Vec::new(),
            peaks: Vec::new(),
            blocks: Vec::new(),
            true_peak: daw_dsp::TruePeak::default(),
            offline: false,
            momentary: f32::NEG_INFINITY,
            short_term: f32::NEG_INFINITY,
            integrated: f32::NEG_INFINITY,
            peak_db: f32::NEG_INFINITY,
        }
    }

    /// For measuring a whole file: [`Loudness::gated`] gives the integrated loudness at the end.
    pub fn offline(sample_rate: f64) -> Self {
        Self { offline: true, ..Self::new(sample_rate) }
    }

    pub fn reset(&mut self) {
        self.blocks.clear();
        self.peaks.clear();
        self.subs.clear();
        self.integrated = f32::NEG_INFINITY;
    }

    /// Returns whether a 100 ms step just finished.
    pub fn push(&mut self, l: f32, r: f32) -> bool {
        let wl = self.filters[0].iter_mut().fold(l as f64, |x, f| f.run(x));
        let wr = self.filters[1].iter_mut().fold(r as f64, |x, f| f.run(x));
        self.sub_energy += wl * wl + wr * wr;
        let [a, b] = self.true_peak.push([l, r]);
        self.sub_peak = self.sub_peak.max(a).max(b);
        self.sub_count += 1;
        if self.sub_count < self.sub_len {
            return false;
        }
        self.subs.push(self.sub_energy / self.sub_count as f64);
        if self.subs.len() > 30 {
            self.subs.remove(0);
        }
        self.peaks.push(self.sub_peak);
        if self.peaks.len() > 20 {
            self.peaks.remove(0);
        }
        self.sub_energy = 0.0;
        self.sub_peak = 0.0;
        self.sub_count = 0;
        let mean = |xs: &[f64]| xs.iter().sum::<f64>() / xs.len().max(1) as f64;
        if self.subs.len() >= 4 {
            let m = mean(&self.subs[self.subs.len() - 4..]);
            self.momentary = lufs(m);
            self.blocks.push(m);
        }
        self.short_term = if self.subs.len() >= 30 { lufs(mean(&self.subs)) } else { f32::NEG_INFINITY };
        if !self.offline {
            self.integrated = self.gated();
        }
        let peak = self.peaks.iter().copied().fold(0.0f32, f32::max);
        self.peak_db = if peak > 1e-6 { 20.0 * peak.log10() } else { f32::NEG_INFINITY };
        true
    }

    pub fn gated(&self) -> f32 {
        let gated: Vec<f64> = self.blocks.iter().copied().filter(|&e| lufs(e) > -70.0).collect();
        if gated.is_empty() {
            return f32::NEG_INFINITY;
        }
        let relative = lufs(gated.iter().sum::<f64>() / gated.len() as f64) - 10.0;
        let kept: Vec<f64> = gated.into_iter().filter(|&e| lufs(e) > relative).collect();
        if kept.is_empty() { f32::NEG_INFINITY } else { lufs(kept.iter().sum::<f64>() / kept.len() as f64) }
    }

    /// Momentary, short-term and integrated loudness, and the true peak.
    pub fn readings(&self) -> [f32; 4] {
        [self.momentary, self.short_term, self.integrated, self.peak_db]
    }
}

pub(crate) struct Meter {
    loudness: Loudness,
    sub_lr: [f64; 3],
    ring: Vec<f32>,
    ring_at: usize,
    fft: Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    window: Vec<f32>,
    edges: [usize; BANDS + 1],
    pub out: Analysis,
}

impl Meter {
    pub fn new(sample_rate: f64) -> Self {
        let window = (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
        let mut edges = [0usize; BANDS + 1];
        for (i, e) in edges.iter_mut().enumerate() {
            let f = 20.0 * 1000f64.powf(i as f64 / BANDS as f64);
            *e = ((f / sample_rate * FFT as f64).round() as usize).clamp(1, FFT / 2);
        }
        Self {
            loudness: Loudness::new(sample_rate),
            sub_lr: [0.0; 3],
            ring: vec![0.0; FFT],
            ring_at: 0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(FFT),
            scratch: vec![Complex::default(); FFT],
            window,
            edges,
            out: Analysis::default(),
        }
    }

    pub fn reset(&mut self) {
        self.loudness.reset();
        self.out.integrated = f32::NEG_INFINITY;
    }

    pub fn push(&mut self, l: f32, r: f32) {
        self.ring[self.ring_at] = 0.5 * (l + r);
        self.ring_at = (self.ring_at + 1) % FFT;
        self.sub_lr[0] += (l * r) as f64;
        self.sub_lr[1] += (l * l) as f64;
        self.sub_lr[2] += (r * r) as f64;
        if self.loudness.push(l, r) {
            let [lr, ll, rr] = self.sub_lr;
            let c = if ll > 1e-9 && rr > 1e-9 { (lr / (ll * rr).sqrt()) as f32 } else { 0.0 };
            self.out.correlation = self.out.correlation * 0.7 + c * 0.3;
            self.sub_lr = [0.0; 3];
            [self.out.momentary, self.out.short_term, self.out.integrated, self.out.peak_db] = self.loudness.readings();
        }
    }

    pub fn spectrum(&mut self) {
        for i in 0..FFT {
            let s = self.ring[(self.ring_at + i) % FFT];
            self.scratch[i] = Complex::new(s * self.window[i], 0.0);
        }
        self.fft.process(&mut self.scratch);
        let full_scale = FFT as f32 / 4.0;
        for b in 0..BANDS {
            let (lo, hi) = (self.edges[b], self.edges[b + 1].max(self.edges[b] + 1).min(FFT / 2));
            let mag = self.scratch[lo..hi].iter().map(|c| c.norm()).fold(0.0f32, f32::max) / full_scale;
            let db = if mag > 1e-9 { 20.0 * mag.log10() } else { FLOOR_DB };
            let level = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
            let old = self.out.spectrum[b];
            self.out.spectrum[b] = if level > old { level } else { old * 0.86 + level * 0.14 };
        }
    }
}

/// A spectrum alone, for the watched effect. A 4.5 dB per octave tilt keeps a mix level.
pub(crate) struct Spectrum {
    ring: Vec<f32>,
    at: usize,
    fft: Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    window: Vec<f32>,
    /// For each band: its FFT bins, the bin at its centre, and its tilt in dB.
    bins: Vec<(usize, usize, f32, f32)>,
}

impl Spectrum {
    pub fn new(sample_rate: f64) -> Self {
        let n = 2 * FFT;
        let hz = sample_rate as f32 / n as f32;
        let last = n / 2 - 1;
        let bins = (0..WATCH_BANDS)
            .map(|b| {
                let edge = |t: f32| WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf(t);
                let (lo, hi) = (edge(b as f32 / WATCH_BANDS as f32), edge((b + 1) as f32 / WATCH_BANDS as f32));
                let centre = (lo * hi).sqrt();
                let (a, z) = ((lo / hz) as usize, (hi / hz).ceil() as usize);
                (a.min(last), z.clamp(a.min(last) + 1, last + 1), (centre / hz).min(last as f32), 4.5 * (centre / 1000.0).log2())
            })
            .collect();
        Self {
            ring: vec![0.0; n],
            at: 0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(n),
            scratch: vec![Complex::default(); n],
            window: (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect(),
            bins,
        }
    }

    pub fn push(&mut self, s: f32) {
        self.ring[self.at] = s;
        self.at = (self.at + 1) % self.ring.len();
    }

    pub fn run(&mut self, out: &mut [f32; WATCH_BANDS]) {
        let n = self.ring.len();
        for i in 0..n {
            self.scratch[i] = Complex::new(self.ring[(self.at + i) % n] * self.window[i], 0.0);
        }
        self.fft.process(&mut self.scratch);
        let full_scale = n as f32 / 4.0;
        for (b, &(lo, hi, centre, tilt)) in self.bins.iter().enumerate() {
            let mag = if hi - lo > 1 {
                self.scratch[lo..hi].iter().map(|c| c.norm()).fold(0.0f32, f32::max)
            } else {
                let (i, t) = (centre.floor() as usize, centre.fract());
                self.scratch[i].norm() * (1.0 - t) + self.scratch[(i + 1).min(n / 2)].norm() * t
            } / full_scale;
            let db = if mag > 1e-9 { 20.0 * mag.log10() + tilt } else { FLOOR_DB };
            let level = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
            let old = out[b];
            out[b] = if level > old { level } else { old * 0.8 + level * 0.2 };
        }
    }
}

pub(crate) fn spawn(sample_rate: f64, mut taps: rtrb::Consumer<f32>, mut watch_taps: rtrb::Consumer<f32>, mut out: triple_buffer::Input<Analysis>, shared: Arc<Shared>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("analyser".into())
        .spawn(move || {
            let mut meter = Meter::new(sample_rate);
            let mut watched = Spectrum::new(sample_rate);
            let mut watched_loudness = Loudness::new(sample_rate);
            let mut following = shared.watch.load(Ordering::Relaxed);
            let mut last = Analysis::default();
            while !shared.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(16));
                if shared.reset_analysis.swap(false, Ordering::Relaxed) {
                    meter.reset();
                }
                let mut got = false;
                while let (Ok(l), Ok(r)) = (taps.pop(), taps.pop()) {
                    meter.push(l, r);
                    got = true;
                }
                let now = shared.watch.load(Ordering::Relaxed);
                if now != following {
                    following = now;
                    watched_loudness = Loudness::new(sample_rate);
                    meter.out.watch_loudness = [f32::NEG_INFINITY; 4];
                }
                let mut heard = false;
                while let (Ok(l), Ok(r)) = (watch_taps.pop(), watch_taps.pop()) {
                    watched.push(0.5 * (l + r));
                    if watched_loudness.push(l, r) {
                        meter.out.watch_loudness = watched_loudness.readings();
                    }
                    heard = true;
                }
                if heard {
                    watched.run(&mut meter.out.watch);
                } else if meter.out.watch.iter().any(|v| *v > 0.0) {
                    meter.out.watch.iter_mut().for_each(|v| *v = if *v > 0.004 { *v * 0.8 } else { 0.0 });
                    heard = true;
                }
                if heard && !got {
                    out.write(meter.out.clone());
                    shared.fresh.store(true, Ordering::Release);
                    continue;
                }
                if !got {
                    continue;
                }
                meter.spectrum();
                let changed = heard || meter.out.spectrum.iter().zip(&last.spectrum).any(|(a, b)| (a - b).abs() > 0.002)
                    || meter.out.momentary.to_bits() != last.momentary.to_bits()
                    || meter.out.peak_db.to_bits() != last.peak_db.to_bits();
                if changed {
                    out.write(meter.out.clone());
                    last = meter.out.clone();
                    shared.fresh.store(true, Ordering::Release);
                }
            }
        })
        .expect("spawn analyser thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(meter: &mut Meter, fs: f64, freq: f64, amp: f32, secs: f64) {
        for i in 0..(secs * fs) as usize {
            let s = amp * (std::f64::consts::TAU * freq * i as f64 / fs).sin() as f32;
            meter.push(s, s);
        }
    }

    #[test]
    fn full_scale_1k_sine_reads_about_zero_lufs_stereo() {
        let mut m = Meter::new(48_000.0);
        sine(&mut m, 48_000.0, 1000.0, 1.0, 4.0);
        assert!((m.out.short_term - 0.0).abs() < 0.3, "{}", m.out.short_term);
        assert!((m.out.integrated - 0.0).abs() < 0.3, "{}", m.out.integrated);
        assert!(m.out.peak_db.abs() < 0.1);
        assert!(m.out.correlation > 0.95);
    }

    #[test]
    fn spectrum_peaks_near_the_tone() {
        let mut m = Meter::new(48_000.0);
        sine(&mut m, 48_000.0, 1000.0, 0.5, 0.2);
        m.spectrum();
        let top = (0..BANDS).max_by(|&a, &b| m.out.spectrum[a].total_cmp(&m.out.spectrum[b])).unwrap();
        let centre = 20.0 * 1000f64.powf((top as f64 + 0.5) / BANDS as f64);
        assert!((800.0..1250.0).contains(&centre), "band centre {centre}");
    }

    #[test]
    fn silence_is_gated() {
        let mut m = Meter::new(44_100.0);
        sine(&mut m, 44_100.0, 1000.0, 0.0, 1.0);
        assert_eq!(m.out.integrated, f32::NEG_INFINITY);
    }
}

/// A sound's average spectrum in dB at `freqs`, each over a third of an octave around it,
/// leaving out its quiet stretches so gaps don't pull it down.
pub fn average_spectrum(stereo: &[f32], rate: u32, freqs: &[f32]) -> Vec<f32> {
    const N: usize = 8192;
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
    let window: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect();
    let mono: Vec<f32> = stereo.as_chunks::<2>().0.iter().map(|f| 0.5 * (f[0] + f[1])).collect();
    let mut power = vec![0.0f64; N / 2];
    let mut frames = 0;
    let mut buf = vec![Complex::default(); N];
    for start in (0..mono.len().saturating_sub(N - 1)).step_by(N / 2) {
        let part = &mono[start..start + N];
        let rms = (part.iter().map(|x| x * x).sum::<f32>() / N as f32).sqrt();
        if rms < 1e-3 {
            continue;
        }
        for ((b, x), w) in buf.iter_mut().zip(part).zip(&window) {
            *b = Complex::new(x * w, 0.0);
        }
        fft.process(&mut buf);
        for (p, b) in power.iter_mut().zip(&buf) {
            *p += b.norm_sqr() as f64;
        }
        frames += 1;
    }
    let bin = rate as f32 / N as f32;
    freqs
        .iter()
        .map(|&f| {
            let (lo, hi) = (((f / 2f32.powf(1.0 / 6.0)) / bin).floor() as usize, ((f * 2f32.powf(1.0 / 6.0)) / bin).ceil() as usize);
            let (lo, hi) = (lo.clamp(1, N / 2 - 1), hi.clamp(1, N / 2 - 1));
            let p = power[lo..=hi.max(lo)].iter().sum::<f64>() / ((hi.max(lo) - lo + 1) * frames.max(1)) as f64;
            (10.0 * (p.max(1e-20)).log10()) as f32
        })
        .collect()
}

#[cfg(test)]
mod spectrum_tests {
    #[test]
    fn a_tone_stands_out_where_it_is() {
        let rate = 48_000;
        let tone: Vec<f32> = (0..rate * 2).flat_map(|i| [(i as f32 * 1000.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5; 2]).collect();
        let freqs = [250.0, 1000.0, 4000.0];
        let s = super::average_spectrum(&tone, rate as u32, &freqs);
        assert!(s[1] > s[0] + 30.0 && s[1] > s[2] + 30.0, "{s:?}");
        assert!(super::average_spectrum(&vec![0.0; 96_000], 48_000, &freqs).iter().all(|v| *v < -150.0), "silence has nothing");
    }
}
