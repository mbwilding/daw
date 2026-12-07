//! Master bus analysis off the audio thread: spectrum, EBU R128 loudness, peak and phase.

use crate::processor::Shared;
use rustfft::num_complex::Complex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const BANDS: usize = 64;
/// Bands of the watched effect's spectrum, spaced evenly in log frequency over this range.
pub const WATCH_BANDS: usize = 160;
pub const WATCH_LOW: f32 = 10.0;
pub const WATCH_HIGH: f32 = 24_000.0;
const FFT: usize = 8192;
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
    /// Since its readings were last reset: the loudest momentary and short-term loudness,
    /// the loudness range (LRA) in LU and the highest true peak in dB.
    pub watch_stats: [f32; 4],
    /// The watched effect's input and side chain key, as `watch` is, while
    /// [`AnalyserSettings`] asks for them.
    pub watch_pre: [f32; WATCH_BANDS],
    pub watch_key: [f32; WATCH_BANDS],
    /// The signal the watched effect's is compared with ([`crate::Engine::watch_other`]), and
    /// where the two crowd the same frequencies, as `watch` is.
    pub watch_other: [f32; WATCH_BANDS],
    pub watch_collide: [f32; WATCH_BANDS],
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            spectrum: [0.0; BANDS],
            momentary: f32::NEG_INFINITY,
            short_term: f32::NEG_INFINITY,
            integrated: f32::NEG_INFINITY,
            peak_db: f32::NEG_INFINITY,
            correlation: 0.0,
            watch: [0.0; WATCH_BANDS],
            watch_loudness: [f32::NEG_INFINITY; 4],
            watch_pre: [0.0; WATCH_BANDS],
            watch_key: [0.0; WATCH_BANDS],
            watch_other: [0.0; WATCH_BANDS],
            watch_collide: [0.0; WATCH_BANDS],
            watch_stats: [f32::NEG_INFINITY, f32::NEG_INFINITY, 0.0, f32::NEG_INFINITY],
        }
    }
}

/// How the watched effect's spectrum is measured and which signals it shows. Each setting
/// indexes its list of choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnalyserSettings {
    pub pre: bool,
    pub post: bool,
    pub key: bool,
    pub range: u8,
    pub resolution: u8,
    pub speed: u8,
    pub tilt: u8,
    /// Stop falling and build up the most each band has reached.
    pub freeze: bool,
}

impl AnalyserSettings {
    /// The levels the spectrum spans below 0 dB.
    pub const RANGES: [f32; 3] = [60.0, 90.0, 120.0];
    /// The points each spectrum takes at 48 kHz.
    pub const RESOLUTIONS: [usize; 4] = [1024, 2048, 4096, 8192];
    /// How much of each band's level stays each update as it falls, slowest first.
    pub const SPEEDS: [f32; 5] = [0.96, 0.9, 0.8, 0.65, 0.45];
    /// The tilt, in dB per octave about 1 kHz.
    pub const TILTS: [f32; 5] = [0.0, 1.5, 3.0, 4.5, 6.0];

    fn pack(self) -> u32 {
        (self.pre as u32) | (self.post as u32) << 1 | (self.key as u32) << 2 | (self.freeze as u32) << 3 | (self.range as u32 & 15) << 4 | (self.resolution as u32 & 15) << 8 | (self.speed as u32 & 15) << 12 | (self.tilt as u32 & 15) << 16
    }

    fn unpack(v: u32) -> Self {
        let pick = |shift: u32, len: usize| (((v >> shift) & 15) as usize).min(len - 1) as u8;
        AnalyserSettings {
            pre: v & 1 != 0,
            post: v & 2 != 0,
            key: v & 4 != 0,
            freeze: v & 8 != 0,
            range: pick(4, Self::RANGES.len()),
            resolution: pick(8, Self::RESOLUTIONS.len()),
            speed: pick(12, Self::SPEEDS.len()),
            tilt: pick(16, Self::TILTS.len()),
        }
    }
}

impl Default for AnalyserSettings {
    fn default() -> Self {
        AnalyserSettings { pre: false, post: true, key: false, range: 1, resolution: 3, speed: 2, tilt: 3, freeze: false }
    }
}

/// Packed [`AnalyserSettings`] the audio thread checks to know which signals to send.
pub(crate) fn packed_default() -> u32 {
    AnalyserSettings::default().pack()
}

pub(crate) fn pack(s: AnalyserSettings) -> u32 {
    s.pack()
}

/// Whether packed settings ask for the watched effect's input or key.
pub(crate) fn wants(packed: u32) -> (bool, bool) {
    (packed & 1 != 0, packed & 4 != 0)
}

/// Tags on each block sent from the watched effect.
pub(crate) const POST: f32 = 0.0;
pub(crate) const PRE: f32 = 1.0;
pub(crate) const KEY: f32 = 2.0;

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
pub(crate) struct Loudness {
    filters: [[Biquad; 2]; 2],
    sub_len: usize,
    sub_count: usize,
    sub_energy: f64,
    sub_peak: f32,
    subs: VecDeque<f64>,
    peaks: VecDeque<f32>,
    blocks: Vec<f64>,
    true_peak: daw_dsp::TruePeak,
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
            true_peak: daw_dsp::TruePeak::default(),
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

pub(crate) struct Meter {
    loudness: Loudness,
    sub_lr: [f64; 3],
    ring: Vec<f32>,
    ring_at: usize,
    fft: Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    window: Vec<f32>,
    edges: [usize; BANDS + 1],
    /// Each band's centre, in bins.
    centres: [f32; BANDS],
    pub out: Analysis,
}

impl Meter {
    pub fn new(sample_rate: f64) -> Self {
        let window = daw_dsp::hann(FFT);
        let mut edges = [0usize; BANDS + 1];
        for (i, e) in edges.iter_mut().enumerate() {
            let f = 20.0 * 1000f64.powf(i as f64 / BANDS as f64);
            *e = ((f / sample_rate * FFT as f64).round() as usize).clamp(1, FFT / 2);
        }
        let centres = std::array::from_fn(|b| (20.0 * 1000f64.powf((b as f64 + 0.5) / BANDS as f64) / sample_rate * FFT as f64).min((FFT / 2 - 1) as f64) as f32);
        Self {
            loudness: Loudness::new(sample_rate),
            sub_lr: [0.0; 3],
            ring: vec![0.0; FFT],
            ring_at: 0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(FFT),
            scratch: vec![Complex::default(); FFT],
            window,
            edges,
            centres,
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
            // A band narrower than a bin reads between its neighbours, rather than a step.
            let mag = if hi.saturating_sub(lo) > 1 {
                self.scratch[lo..hi].iter().map(|c| c.norm()).fold(0.0f32, f32::max)
            } else {
                let (i, t) = (self.centres[b] as usize, self.centres[b].fract());
                self.scratch[i].norm() * (1.0 - t) + self.scratch[i + 1].norm() * t
            } / full_scale;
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
    /// For each band: its FFT bins, the bin at its centre, and its octaves from 1 kHz.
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
                let centre = (lo * hi).sqrt();
                let (a, z) = ((lo / hz) as usize, (hi / hz).ceil() as usize);
                (a.min(last), z.clamp(a.min(last) + 1, last + 1), (centre / hz).min(last as f32), (centre / 1000.0).log2())
            })
            .collect();
        Self {
            ring: vec![0.0; n],
            at: 0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(n),
            scratch: vec![Complex::default(); n],
            window: daw_dsp::hann(n),
            bins,
            tilt: 4.5,
            floor: FLOOR_DB,
            decay: 0.8,
            freeze: false,
        }
    }

    /// Take the tilt, range, speed and freeze from `s`.
    pub fn follow(&mut self, s: AnalyserSettings) {
        self.tilt = AnalyserSettings::TILTS[s.tilt as usize];
        self.floor = -AnalyserSettings::RANGES[s.range as usize];
        self.decay = AnalyserSettings::SPEEDS[s.speed as usize];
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
        for (b, &(lo, hi, centre, octaves)) in self.bins.iter().enumerate() {
            let mag = if hi - lo > 1 {
                self.scratch[lo..hi].iter().map(|c| c.norm()).fold(0.0f32, f32::max)
            } else {
                let (i, t) = (centre.floor() as usize, centre.fract());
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
fn blocks(taps: &mut rtrb::Consumer<f32>, mut each: impl FnMut(f32, f32, f32)) -> [bool; 3] {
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

/// Take every whole stereo frame waiting in `taps`.
fn frames(taps: &mut rtrb::Consumer<f32>, mut each: impl FnMut(f32, f32)) -> bool {
    let n = taps.slots() & !1;
    let Ok(chunk) = taps.read_chunk(n) else { return false };
    let (a, b) = chunk.as_slices();
    let mut it = a.iter().chain(b).copied();
    while let (Some(l), Some(r)) = (it.next(), it.next()) {
        each(l, r);
    }
    chunk.commit_all();
    n > 0
}

pub(crate) fn spawn(sample_rate: f64, mut taps: rtrb::Consumer<f32>, (mut watch_taps, mut other_taps): (rtrb::Consumer<f32>, rtrb::Consumer<f32>), mut out: triple_buffer::Input<Analysis>, shared: Arc<Shared>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("analyser".into())
        .spawn(move || {
            let mut meter = Meter::new(sample_rate);
            let mut settings = AnalyserSettings::unpack(shared.analyser.load(Ordering::Relaxed));
            let spectrum = |s: AnalyserSettings| {
                let mut sp = Spectrum::points(sample_rate, AnalyserSettings::RESOLUTIONS[s.resolution as usize]);
                sp.follow(s);
                sp
            };
            let mut spectra = [spectrum(settings), spectrum(settings), spectrum(settings)];
            let mut other = spectrum(settings);
            let mut comparing = shared.other.load(Ordering::Relaxed);
            let mut watched_loudness = Loudness::new(sample_rate);
            let mut following = shared.watch.load(Ordering::Relaxed);
            let mut last = Analysis::default();
            while !shared.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(16));
                let mut restart = shared.reset_watch.swap(false, Ordering::Relaxed);
                if shared.reset_analysis.swap(false, Ordering::Relaxed) {
                    meter.reset();
                    restart |= shared.auto_reset_watch.load(Ordering::Relaxed);
                }
                let asked = AnalyserSettings::unpack(shared.analyser.load(Ordering::Relaxed));
                if asked != settings {
                    if asked.resolution != settings.resolution {
                        spectra = [spectrum(asked), spectrum(asked), spectrum(asked)];
                        other = spectrum(asked);
                    }
                    spectra.iter_mut().for_each(|s| s.follow(asked));
                    other.follow(asked);
                    settings = asked;
                }
                let got = frames(&mut taps, |l, r| meter.push(l, r));
                let now = shared.watch.load(Ordering::Relaxed);
                if now != following || restart {
                    following = now;
                    watched_loudness = Loudness::new(sample_rate);
                    meter.out.watch_loudness = [f32::NEG_INFINITY; 4];
                    meter.out.watch_stats = Analysis::default().watch_stats;
                }
                let paused = shared.pause_watch.load(Ordering::Relaxed);
                let (readings, stats) = (&mut meter.out.watch_loudness, &mut meter.out.watch_stats);
                let tags = blocks(&mut watch_taps, |tag, l, r| {
                    if tag == POST && !paused && watched_loudness.push(l, r) {
                        *readings = watched_loudness.readings();
                        *stats = watched_loudness.stats();
                    }
                    if let Some(s) = spectra.get_mut(tag as usize) {
                        s.push(0.5 * (l + r));
                    }
                });
                let mut heard = restart;
                let target = shared.other.load(Ordering::Relaxed);
                if target != comparing {
                    comparing = target;
                    meter.out.watch_other.fill(0.0);
                    meter.out.watch_collide.fill(0.0);
                    heard = true;
                }
                if frames(&mut other_taps, |l, r| other.push(0.5 * (l + r))) && target != 0 {
                    other.run(&mut meter.out.watch_other);
                    collisions(&meter.out.watch, &meter.out.watch_other, &mut meter.out.watch_collide);
                    heard = true;
                } else if other.fade(&mut meter.out.watch_other) {
                    collisions(&meter.out.watch, &meter.out.watch_other, &mut meter.out.watch_collide);
                    heard = true;
                }
                for ((sp, shown), (got, wanted)) in spectra.iter_mut().zip([&mut meter.out.watch, &mut meter.out.watch_pre, &mut meter.out.watch_key]).zip(tags.into_iter().zip([true, settings.pre, settings.key])) {
                    if got && wanted {
                        sp.run(shown);
                        heard = true;
                    } else if !wanted && shown.iter().any(|v| *v > 0.0) {
                        shown.fill(0.0);
                        heard = true;
                    } else {
                        heard |= sp.fade(shown);
                    }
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

    #[test]
    fn settings_survive_packing_and_tagged_blocks_come_apart() {
        let s = AnalyserSettings { pre: true, post: false, key: true, range: 2, resolution: 1, speed: 4, tilt: 0, freeze: true };
        assert_eq!(AnalyserSettings::unpack(s.pack()), s);
        let (mut tx, mut rx) = rtrb::RingBuffer::new(64);
        for (tag, v) in [(POST, 0.5f32), (PRE, 0.25), (KEY, 1.0)] {
            crate::record::push(&mut tx, 6, [tag, 2.0, v, v, v, v].into_iter());
        }
        let mut sums = [0.0f32; 3];
        let heard = blocks(&mut rx, |tag, l, r| sums[tag as usize] += l + r);
        assert_eq!(heard, [true; 3]);
        assert_eq!(sums, [2.0, 1.0, 4.0]);
    }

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
        sp.follow(AnalyserSettings { freeze: true, ..AnalyserSettings::default() });
        assert!(!sp.fade(&mut flat) && at(&flat) == loud, "frozen, nothing falls");
        sp.follow(AnalyserSettings { range: 2, ..AnalyserSettings::default() });
        let mut wide = [0.0f32; WATCH_BANDS];
        sp.run(&mut wide);
        assert!(at(&wide) > loud, "a deeper range puts the same level higher up");
    }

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
    let window = daw_dsp::hann(N);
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
