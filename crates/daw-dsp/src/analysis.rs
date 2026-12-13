//! What the analyzers read from a signal, off the audio thread: its spectrum, EBU R128
//! loudness and true peak, and where two spectra crowd each other. The app's engine and the
//! plugins' editors share them, fed tagged blocks of the watched effect's signal.

use daw_core::fx::{AnalyzerSettings, WATCH_BANDS, WATCH_HIGH, WATCH_LOW};
use rustfft::num_complex::Complex;
use std::collections::VecDeque;
use std::sync::Arc;

/// The quietest level the spectrum shows; its bands run from here to 0 dB.
pub const FLOOR_DB: f32 = -72.0;

/// Send a block of the watched effect's interleaved stereo signal, tagged with what it is.
/// Returns whether there was room for it.
pub fn tap(taps: &mut rtrb::Producer<f32>, tag: f32, buf: &[f32]) -> bool {
    match taps.write_chunk_uninit(buf.len() + 2) {
        Ok(chunk) => {
            chunk.fill_from_iter([tag, (buf.len() / 2) as f32].into_iter().chain(buf.iter().copied()));
            true
        }
        Err(_) => false,
    }
}

/// Tags on each block sent from the watched effect.
pub const POST: f32 = 0.0;
pub const PRE: f32 = 1.0;
pub const KEY: f32 = 2.0;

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

/// The mean square that measures `lufs`, so gates compare energies without a log per block.
fn energy(lufs: f64) -> f64 {
    10f64.powf((lufs + 0.691) / 10.0)
}

/// The mean of the energies above `floor`, and how many there were.
fn mean_above(xs: &[f64], floor: f64) -> Option<f64> {
    let (sum, n) = xs.iter().filter(|&&e| e > floor).fold((0.0, 0usize), |(s, n), &e| (s + e, n + 1));
    (n > 0).then(|| sum / n as f64)
}

/// The 100 ms steps in a short-term (3 s) window, and in the true peak hold.
const SUBS: usize = 30;
const PEAKS: usize = 20;

/// Short-term readings in 0.1 LU steps from −70 LUFS up, for the loudness range.
const RANGE_STEPS: usize = 800;

/// The spread of short-term loudness over time, EBU Tech 3342: the readings above −70 LUFS
/// and within 20 LU of their mean, from the 10th to the 95th percentile.
struct Range {
    counts: Box<[u32]>,
    energy: f64,
    n: u64,
}

impl Range {
    fn new() -> Range {
        Range { counts: vec![0; RANGE_STEPS].into_boxed_slice(), energy: 0.0, n: 0 }
    }

    fn step(lufs: f32) -> usize {
        (((lufs + 70.0) * 10.0).max(0.0) as usize).min(RANGE_STEPS - 1)
    }

    fn push(&mut self, short_term: f32) {
        if short_term > -70.0 {
            self.counts[Range::step(short_term)] += 1;
            self.energy += energy(short_term as f64);
            self.n += 1;
        }
    }

    fn lu(&self) -> f32 {
        if self.n == 0 {
            return 0.0;
        }
        let gate = Range::step(lufs(self.energy / self.n as f64) - 20.0);
        let kept: u64 = self.counts[gate..].iter().map(|&c| c as u64).sum();
        if kept == 0 {
            return 0.0;
        }
        let at = |share: f64| {
            let want = (share * kept as f64).ceil().max(1.0) as u64;
            let mut seen = 0;
            for (k, &c) in self.counts.iter().enumerate().skip(gate) {
                seen += c as u64;
                if seen >= want {
                    return k as f32 / 10.0;
                }
            }
            (RANGE_STEPS - 1) as f32 / 10.0
        };
        at(0.95) - at(0.10)
    }
}

/// EBU R128 loudness and true peak of a stereo signal, in 100 ms steps.
pub struct Loudness {
    filters: [[Biquad; 2]; 2],
    sub_len: usize,
    sub_count: usize,
    sub_energy: f64,
    sub_peak: f32,
    subs: VecDeque<f64>,
    peaks: VecDeque<f32>,
    blocks: Vec<f64>,
    true_peak: crate::TruePeak,
    /// Work out the integrated loudness only when asked, not every 100 ms.
    offline: bool,
    range: Range,
    most_momentary: f32,
    most_short: f32,
    most_peak: f32,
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
            subs: VecDeque::with_capacity(SUBS + 1),
            peaks: VecDeque::with_capacity(PEAKS + 1),
            blocks: Vec::new(),
            true_peak: crate::TruePeak::default(),
            offline: false,
            range: Range::new(),
            most_momentary: f32::NEG_INFINITY,
            most_short: f32::NEG_INFINITY,
            most_peak: f32::NEG_INFINITY,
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
        self.subs.push_back(self.sub_energy / self.sub_count as f64);
        if self.subs.len() > SUBS {
            self.subs.pop_front();
        }
        self.peaks.push_back(self.sub_peak);
        if self.peaks.len() > PEAKS {
            self.peaks.pop_front();
        }
        self.sub_energy = 0.0;
        self.sub_peak = 0.0;
        self.sub_count = 0;
        if self.subs.len() >= 4 {
            let m = self.subs.iter().rev().take(4).sum::<f64>() / 4.0;
            self.momentary = lufs(m);
            self.blocks.push(m);
        }
        self.short_term = if self.subs.len() >= SUBS { lufs(self.subs.iter().sum::<f64>() / SUBS as f64) } else { f32::NEG_INFINITY };
        self.range.push(self.short_term);
        self.most_momentary = self.most_momentary.max(self.momentary);
        self.most_short = self.most_short.max(self.short_term);
        if !self.offline {
            self.integrated = self.gated();
        }
        let peak = self.peaks.iter().copied().fold(0.0f32, f32::max);
        self.peak_db = if peak > 1e-6 { 20.0 * peak.log10() } else { f32::NEG_INFINITY };
        self.most_peak = self.most_peak.max(self.peak_db);
        true
    }

    /// The loudest momentary and short-term readings, the loudness range in LU and the highest
    /// true peak, since it started.
    pub fn stats(&self) -> [f32; 4] {
        [self.most_momentary, self.most_short, self.range.lu(), self.most_peak]
    }

    pub fn gated(&self) -> f32 {
        let Some(above) = mean_above(&self.blocks, energy(-70.0)) else { return f32::NEG_INFINITY };
        let relative = energy(lufs(above) as f64 - 10.0);
        mean_above(&self.blocks, relative.max(energy(-70.0))).map_or(f32::NEG_INFINITY, lufs)
    }

    /// Momentary, short-term and integrated loudness, and the true peak.
    pub fn readings(&self) -> [f32; 4] {
        [self.momentary, self.short_term, self.integrated, self.peak_db]
    }
}

/// A spectrum alone, for the watched effect. A 4.5 dB per octave tilt keeps a mix level.
pub struct Spectrum {
    ring: Vec<f32>,
    at: usize,
    fft: Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    window: Vec<f32>,
    /// For each band: its FFT bins, the bin at its center, and its octaves from 1 kHz.
    bins: Vec<(usize, usize, f32, f32)>,
    /// The tilt in dB per octave, the floor in dB, how much stays as a band falls, and whether
    /// it holds its peaks.
    tilt: f32,
    floor: f32,
    decay: f32,
    freeze: bool,
}

impl Spectrum {
    /// A spectrum of `points` at 48 kHz, scaled with the rate.
    pub fn points(sample_rate: f64, points: usize) -> Self {
        let n = points * ((sample_rate / 48_000.0).round() as usize).max(1).next_power_of_two();
        let hz = sample_rate as f32 / n as f32;
        let last = n / 2 - 1;
        let bins = (0..WATCH_BANDS)
            .map(|b| {
                let edge = |t: f32| WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf(t);
                let (lo, hi) = (edge(b as f32 / WATCH_BANDS as f32), edge((b + 1) as f32 / WATCH_BANDS as f32));
                let center = (lo * hi).sqrt();
                let (a, z) = ((lo / hz) as usize, (hi / hz).ceil() as usize);
                (a.min(last), z.clamp(a.min(last) + 1, last + 1), (center / hz).min(last as f32), (center / 1000.0).log2())
            })
            .collect();
        Self {
            ring: vec![0.0; n],
            at: 0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(n),
            scratch: vec![Complex::default(); n],
            window: crate::hann(n),
            bins,
            tilt: 4.5,
            floor: FLOOR_DB,
            decay: 0.8,
            freeze: false,
        }
    }

    /// Take the tilt, range, speed and freeze from `s`.
    pub fn follow(&mut self, s: AnalyzerSettings) {
        self.tilt = AnalyzerSettings::TILTS[s.tilt as usize];
        self.floor = -AnalyzerSettings::RANGES[s.range as usize];
        self.decay = AnalyzerSettings::SPEEDS[s.speed as usize];
        self.freeze = s.freeze;
    }

    /// Let `out` fall while nothing new is heard. Returns whether anything is still showing.
    pub fn fade(&self, out: &mut [f32; WATCH_BANDS]) -> bool {
        if self.freeze || !out.iter().any(|v| *v > 0.0) {
            return false;
        }
        out.iter_mut().for_each(|v| *v = if *v > 0.004 { *v * self.decay } else { 0.0 });
        true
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
        for (b, &(lo, hi, center, octaves)) in self.bins.iter().enumerate() {
            let mag = if hi - lo > 1 {
                self.scratch[lo..hi].iter().map(|c| c.norm()).fold(0.0f32, f32::max)
            } else {
                let (i, t) = (center.floor() as usize, center.fract());
                self.scratch[i].norm() * (1.0 - t) + self.scratch[(i + 1).min(n / 2)].norm() * t
            } / full_scale;
            let db = if mag > 1e-9 { 20.0 * mag.log10() + self.tilt * octaves } else { self.floor };
            let level = ((db - self.floor) / -self.floor).clamp(0.0, 1.0);
            let old = out[b];
            out[b] = if level > old || self.freeze { level.max(old) } else { old * self.decay + level * (1.0 - self.decay) };
        }
    }
}

/// Where two spectra, each 0 to 1 per band, crowd the same frequencies: in each band, how high
/// the quieter of the two reaches where both are near their own loudest and close to each
/// other in level, so either could mask the other. 0 where they don't collide.
pub fn collisions(a: &[f32; WATCH_BANDS], b: &[f32; WATCH_BANDS], out: &mut [f32; WATCH_BANDS]) {
    const NEAR: f32 = 0.22;
    const BELOW_TOP: f32 = 0.35;
    let top = |s: &[f32; WATCH_BANDS]| s.iter().copied().fold(0.0f32, f32::max);
    let (ta, tb) = (top(a), top(b));
    for ((o, &x), &y) in out.iter_mut().zip(a).zip(b) {
        let low = x.min(y);
        let near = (1.0 - (x - y).abs() / NEAR).clamp(0.0, 1.0);
        let strong = ((x - (ta - BELOW_TOP)).min(y - (tb - BELOW_TOP)) / 0.1).clamp(0.0, 1.0);
        *o = if low > 0.05 { low * near * strong } else { 0.0 };
    }
}

/// Take every whole tagged block waiting from the watched effect, handing each frame to `each`
/// with its tag. Returns which of post, pre and key were heard.
pub fn blocks(taps: &mut rtrb::Consumer<f32>, mut each: impl FnMut(f32, f32, f32)) -> [bool; 3] {
    let mut heard = [false; 3];
    while taps.slots() >= 2 {
        let (Ok(tag), Ok(n)) = (taps.pop(), taps.pop()) else { break };
        let Ok(chunk) = taps.read_chunk((n as usize * 2).min(taps.slots())) else { break };
        let (a, b) = chunk.as_slices();
        let mut it = a.iter().chain(b).copied();
        while let (Some(l), Some(r)) = (it.next(), it.next()) {
            each(tag, l, r);
        }
        chunk.commit_all();
        if let Some(h) = heard.get_mut(tag as usize) {
            *h = true;
        }
    }
    heard
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collisions_show_where_both_spectra_are_loud_together() {
        let tone = |at: usize| -> [f32; WATCH_BANDS] { std::array::from_fn(|i| if i.abs_diff(at) < 3 { 0.8 } else { 0.1 }) };
        let mut out = [0.0; WATCH_BANDS];
        collisions(&tone(80), &tone(80), &mut out);
        assert!(out[80] > 0.7, "the same tone collides: {}", out[80]);
        assert_eq!(out[20], 0.0, "quiet bands don't");
        collisions(&tone(40), &tone(120), &mut out);
        assert!(out.iter().all(|v| *v == 0.0), "tones far apart don't collide");
        let mut quiet = tone(80);
        quiet[80] = 0.3;
        collisions(&tone(80), &quiet, &mut out);
        assert!(out[80] < 0.05, "one far quieter than the other can't mask it");
    }

    #[test]
    fn a_frozen_spectrum_holds_its_peaks_and_tilt_and_range_move_it() {
        let rate = 48_000.0;
        let mut sp = Spectrum::points(rate, 2048);
        let mut flat = [0.0f32; WATCH_BANDS];
        for i in 0..2048 {
            sp.push((i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / rate as f32).sin());
        }
        sp.run(&mut flat);
        let at = |out: &[f32; WATCH_BANDS]| out.iter().copied().fold(0.0f32, f32::max);
        let loud = at(&flat);
        sp.follow(AnalyzerSettings { freeze: true, ..AnalyzerSettings::default() });
        assert!(!sp.fade(&mut flat) && at(&flat) == loud, "frozen, nothing falls");
        sp.follow(AnalyzerSettings { range: 2, ..AnalyzerSettings::default() });
        let mut wide = [0.0f32; WATCH_BANDS];
        sp.run(&mut wide);
        assert!(at(&wide) > loud, "a deeper range puts the same level higher up");
    }

    #[test]
    fn loudness_range_spans_the_middle_of_the_short_term_readings() {
        let fs = 48_000.0;
        let mut l = Loudness::new(fs);
        let tone = |l: &mut Loudness, amp: f32, secs: f64| {
            for i in 0..(secs * fs) as usize {
                let s = amp * (std::f64::consts::TAU * 1000.0 * i as f64 / fs).sin() as f32;
                l.push(s, s);
            }
        };
        tone(&mut l, 0.1, 20.0);
        let [_, most_short, range, peak] = l.stats();
        assert!(range < 0.5, "a steady tone has almost no range: {range}");
        assert!((most_short - -20.0).abs() < 0.5, "{most_short}");
        assert!((peak - -20.0).abs() < 0.2, "{peak}");
        tone(&mut l, 0.01, 20.0);
        let range = l.stats()[2];
        assert!((range - 20.0).abs() < 2.0, "two levels 20 dB apart: {range}");
        tone(&mut l, 0.0, 30.0);
        assert!((l.stats()[2] - range).abs() < 0.2, "silence is gated out");
    }
}
