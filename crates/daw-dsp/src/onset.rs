//! Onsets, the starts of hits and notes, found by a detector suited to the sound. Drums use
//! high frequency weighted spectral flux. Guitar adds the rectified complex domain and high
//! frequency content to find picks over ringing and palm muted strings. Bass combines spectral
//! flux with the rise in level under 400 Hz and tracks pitch to find legato transitions.
//! Both use the leading edge of a pick for precise timing when one is present. Anything else
//! uses spectral flux with vibrato suppression. Peaks above a moving median are picked and
//! moved back from where they were detected to where their attacks start.

use crate::biquad::{Biquad, Shape};
use daw_core::settings::Material;
use rustfft::{FftPlanner, num_complex::Complex};

/// How to look for onsets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// The detector, or `Auto` to choose one from the sound.
    pub material: Material,
    /// How readily a change counts, from 0 (only the clearest) to 1 (nearly every change).
    pub sensitivity: f32,
    /// Hits whose peak is under this, in dBFS, are left out.
    pub threshold_db: f32,
    /// Move each onset to the zero crossing nearest its start.
    pub zero_crossings: bool,
    /// The tempo, used to reject repeats much closer than a 32nd on guitar and bass.
    pub bpm: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params { material: Material::Auto, sensitivity: 0.5, threshold_db: -60.0, zero_crossings: false, bpm: 120.0 }
    }
}

/// What a sound was measured as, to choose its detector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Features {
    /// Where the spectrum's energy is centred, in Hz.
    pub centroid_hz: f32,
    /// The share of the energy under 300 Hz.
    pub low_ratio: f32,
    /// Peak over RMS while it sounds, in dB.
    pub crest_db: f32,
    /// The share of the energy over 2.5 kHz.
    pub high_ratio: f32,
    /// How like noise the spectrum is over 2.5 kHz: near 0 for a string's harmonics, about 0.5
    /// for cymbals and snares.
    pub high_flatness: f32,
    /// How periodic it is while it sounds, from 0 to 1.
    pub pitchedness: f32,
    /// The middle pitch of its periodic parts, in Hz, or 0.
    pub pitch_hz: f32,
    /// Onsets a second, by plain spectral flux.
    pub density: f32,
}

/// Where the onsets are, in seconds, and the detector that found them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Onsets {
    pub times: Vec<f64>,
    pub material: Material,
    pub features: Features,
}

/// Find the onsets in `x`, one channel at `rate`.
pub fn detect(x: &[f32], rate: f32, p: &Params) -> Onsets {
    detect_with_gap(x, rate, p, &|_| note_gap(p.bpm))
}

/// Supply the minimum string attack spacing in source seconds at a given
/// offset in the analysed audio. This lets a take follow a changing tempo.
pub fn detect_with_gap(x: &[f32], rate: f32, p: &Params, spacing: &dyn Fn(f64) -> f32) -> Onsets {
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if x.len() < (rate * 0.05) as usize || peak <= 1e-6 {
        return Onsets { material: if p.material == Material::Auto { Material::General } else { p.material }, ..Onsets::default() };
    }
    let frames = Frames::new(x, rate, peak);
    let features = features(x, rate, &frames, peak);
    let material = if p.material == Material::Auto { choose(&features) } else { p.material };
    let times = find(x, rate, &frames, material, p, peak, spacing);
    Onsets { times, material, features }
}

/// The detector `Auto` picks for `x`, with what it measured.
pub fn classify(x: &[f32], rate: f32) -> (Material, Features) {
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if x.len() < (rate * 0.05) as usize || peak <= 1e-6 {
        return (Material::General, Features::default());
    }
    let f = features(x, rate, &Frames::new(x, rate, peak), peak);
    (choose(&f), f)
}

/// The detector for sound measured as `f`: spiky with noise up top is drums, as strings'
/// highs are harmonics; periodic and plucked is guitar, or bass when it sits low; anything
/// else is general.
fn choose(f: &Features) -> Material {
    if f.high_ratio > 0.002 && f.high_flatness > 0.35 && f.crest_db > 9.0 {
        return Material::Drums;
    }
    if f.pitchedness > 0.5 && f.pitch_hz > 0.0 {
        if f.low_ratio > 0.7 && f.pitch_hz < 120.0 {
            return Material::Bass;
        }
        if (70.0..1400.0).contains(&f.pitch_hz) && f.crest_db > 9.0 && f.low_ratio < 0.7 {
            return Material::Guitar;
        }
    }
    Material::General
}

/// The detection functions of every frame, from one pass of a short time Fourier transform.
struct Frames {
    hop: usize,
    n: usize,
    /// Log magnitude flux against the previous frame widened by a bin each way.
    sf: Vec<f32>,
    /// The same weighted toward high frequencies.
    sfw: Vec<f32>,
    /// Rectified complex domain over 800 Hz, where a pick's noise outweighs a ringing string's
    /// fading harmonics: how far the spectrum strays from where the previous two frames'
    /// magnitude and phase predict, in bins that grow, over the frame's magnitude.
    rcd: Vec<f32>,
    /// The magnitude over 800 Hz in each frame and the one before.
    bright: Vec<f32>,
    /// How much the high frequency content rises, in log, over a floor a twentieth of its mean
    /// so the noise of a fading note doesn't count.
    hfc: Vec<f32>,
    /// Sums for the features.
    power: f64,
    centroid: f64,
    low_power: f64,
    high_power: f64,
    high_flat: Weighed,
}

impl Frames {
    fn new(x: &[f32], rate: f32, peak: f32) -> Frames {
        let n = ((rate * 0.0213) as usize).next_power_of_two().max(256);
        let hop = n / 4;
        let count = x.len() / hop + 1;
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        let window = crate::spectral::hann(n);
        let norm = 2.0 / window.iter().sum::<f32>();
        let bins = n / 2;
        let hz = rate / n as f32;
        let bin = |f: f32| ((f / hz).round() as usize).clamp(1, bins - 1);
        let (lo, hi) = (bin(30.0), bin(16_000.0));
        let bright = bin(800.0);
        let (flat_lo, flat_hi) = (bin(2500.0), bin(12_000.0));
        let low_cut = bin(300.0);
        let floor = peak * 10f32.powf(-55.0 / 20.0);
        let gamma = 1.0 / floor;
        let weight: Vec<f32> = (0..bins).map(|k| k as f32 / bins as f32).collect();
        let weight_sum: f32 = weight[lo..hi].iter().sum();
        let mut f = Frames {
            hop,
            n,
            sf: Vec::with_capacity(count),
            sfw: Vec::with_capacity(count),
            rcd: Vec::with_capacity(count),
            bright: Vec::with_capacity(count),
            hfc: Vec::with_capacity(count),
            power: 0.0,
            centroid: 0.0,
            low_power: 0.0,
            high_power: 0.0,
            high_flat: Weighed::default(),
        };
        let mut buf = vec![Complex::<f32>::default(); n];
        let mut scratch = vec![Complex::<f32>::default(); fft.get_inplace_scratch_len()];
        let mut log = vec![0.0f32; bins];
        let mut prev_log = vec![0.0f32; bins];
        let mut widened = vec![0.0f32; bins];
        let mut prev = vec![Complex::<f32>::default(); bins];
        let mut prev2 = vec![Complex::<f32>::default(); bins];
        let gate = (peak * 10f32.powf(-50.0 / 20.0)).powi(2) * bins as f32 * 0.05;
        for k in 0..count {
            let start = (k * hop) as isize - (n / 2) as isize;
            for (i, b) in buf.iter_mut().enumerate() {
                let at = start + i as isize;
                let v = if at >= 0 && (at as usize) < x.len() { x[at as usize] } else { 0.0 };
                *b = Complex::new(v * window[i], 0.0);
            }
            fft.process_with_scratch(&mut buf, &mut scratch);
            for (i, w) in widened.iter_mut().enumerate() {
                *w = prev_log[i.saturating_sub(1)].max(prev_log[i]).max(prev_log[(i + 1).min(bins - 1)]);
            }
            let (mut sf, mut sfw) = (0.0f32, 0.0f32);
            let mut high = Band::default();
            let (mut stray, mut total, mut hfc, mut energy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let (mut centroid, mut low_power) = (0.0f32, 0.0f32);
            for i in 1..bins {
                let c = buf[i] * norm;
                let m = c.norm();
                let l = (1.0 + gamma * m).ln();
                log[i] = l;
                if (lo..hi).contains(&i) {
                    let up = (l - widened[i]).max(0.0);
                    sf += up;
                    sfw += weight[i] * up;
                }
                if i >= bright {
                    let (p1, p2) = (prev[i], prev2[i]);
                    let m1 = p1.norm();
                    if m >= m1 {
                        let u1 = if m1 > 1e-12 { p1 / m1 } else { Complex::new(1.0, 0.0) };
                        let m2 = p2.norm();
                        let u2 = if m2 > 1e-12 { p2 / m2 } else { Complex::new(1.0, 0.0) };
                        stray += (c - u1 * u1 * u2.conj() * m1).norm();
                    }
                    total += m + m1;
                    prev2[i] = p1;
                    prev[i] = c;
                }
                let pw = m * m;
                hfc += i as f32 * pw;
                energy += pw;
                centroid += i as f32 * hz * pw;
                if i < low_cut {
                    low_power += pw;
                }
                if (flat_lo..flat_hi).contains(&i) {
                    high.add(pw);
                }
            }
            f.sf.push(sf / (hi - lo) as f32);
            f.sfw.push(sfw / weight_sum);
            f.rcd.push(stray);
            f.bright.push(total);
            f.hfc.push(hfc);
            std::mem::swap(&mut log, &mut prev_log);
            if energy > gate {
                f.power += energy as f64;
                f.centroid += centroid as f64;
                f.low_power += low_power as f64;
                f.high_power += high.sum as f64;
                f.high_flat.weigh(&high);
            }
        }
        let mean_bright = f.bright.iter().sum::<f32>() / count as f32;
        for (r, b) in f.rcd.iter_mut().zip(&f.bright) {
            *r /= b + 0.5 * mean_bright + 1e-20;
        }
        let sounding = f.hfc.iter().filter(|&&h| h > 0.0).count().max(1);
        let quiet = 0.05 * f.hfc.iter().sum::<f32>() / sounding as f32 + 1e-20;
        let mut before = quiet;
        for h in &mut f.hfc {
            let now = *h + quiet;
            *h = (now / before).ln().max(0.0);
            before = now;
        }
        for v in [&mut f.sf, &mut f.sfw, &mut f.rcd, &mut f.hfc] {
            if let Some(first) = v.first_mut() {
                *first = 0.0;
            }
        }
        f
    }

    fn frames(&self, secs: f32, rate: f32) -> usize {
        ((secs * rate) as usize / self.hop).max(1)
    }
}

/// A band's power in one frame, for its spectral flatness.
#[derive(Default)]
struct Band {
    log_sum: f32,
    sum: f32,
    n: usize,
}

impl Band {
    fn add(&mut self, power: f32) {
        self.log_sum += (power + 1e-20).ln();
        self.sum += power;
        self.n += 1;
    }

    /// The geometric mean of its power over the arithmetic mean.
    fn flatness(&self) -> f32 {
        if self.n == 0 || self.sum <= 0.0 { 0.0 } else { ((self.log_sum / self.n as f32).exp() / (self.sum / self.n as f32)).clamp(0.0, 1.0) }
    }
}

/// A band's flatness over many frames, each weighed by its power.
#[derive(Default)]
struct Weighed {
    sum: f64,
    weight: f64,
}

impl Weighed {
    fn weigh(&mut self, b: &Band) {
        self.sum += (b.flatness() * b.sum) as f64;
        self.weight += b.sum as f64;
    }

    fn mean(&self) -> f32 {
        if self.weight > 0.0 { (self.sum / self.weight) as f32 } else { 0.0 }
    }
}

fn features(x: &[f32], rate: f32, frames: &Frames, peak: f32) -> Features {
    let pitch = Pitch::track(x, rate, 0.02, peak, true);
    let mut voiced: Vec<f32> = pitch.frames.iter().filter(|p| p.loud && p.clarity > 0.85).map(|p| p.f0).collect();
    let (mut sum, mut weight) = (0.0f32, 0.0f32);
    for p in pitch.frames.iter().filter(|p| p.loud) {
        sum += p.clarity * p.level;
        weight += p.level;
    }
    let block = (rate * 0.01) as usize;
    let blocks: Vec<f32> = x.chunks(block.max(1)).map(|c| c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).collect();
    let loudest = blocks.iter().copied().fold(0.0f32, f32::max);
    let sounding: Vec<f32> = blocks.iter().copied().filter(|&b| b > loudest * 1e-4).collect();
    let rms = (sounding.iter().sum::<f32>() / sounding.len().max(1) as f32).sqrt();
    let general = pick(&frames.sf, &Picking::new(0.5, 1.0, 0.1, frames, rate));
    let power = frames.power.max(1e-30);
    Features {
        centroid_hz: (frames.centroid / power) as f32,
        low_ratio: (frames.low_power / power) as f32,
        high_ratio: (frames.high_power / power) as f32,
        crest_db: 20.0 * (peak / rms.max(1e-9)).log10(),
        high_flatness: frames.high_flat.mean(),
        pitchedness: if weight > 0.0 { sum / weight } else { 0.0 },
        pitch_hz: median(&mut voiced),
        density: general.len() as f32 / (x.len() as f32 / rate),
    }
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// How peaks of a detection function are picked.
struct Picking {
    /// Frames each side of the moving median.
    median: usize,
    /// Frames each side a peak must be the highest of.
    around: usize,
    /// The median is multiplied by this, then `delta` is added, in units of the function's mean.
    lambda: f32,
    delta: f32,
}

impl Picking {
    /// Picking at `sensitivity`, with `delta` at the middle sensitivity.
    fn new(sensitivity: f32, delta: f32, median_secs: f32, f: &Frames, rate: f32) -> Picking {
        let s = sensitivity.clamp(0.0, 1.0);
        Picking { median: f.frames(median_secs, rate), around: f.frames(0.02, rate), lambda: 1.0 + (1.0 - s), delta: delta * 8f32.powf(1.0 - 2.0 * s) }
    }
}

/// `v` divided by its mean, so thresholds read the same for loud and quiet sounds.
fn normalised(v: &[f32]) -> Vec<f32> {
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
    let k = if mean > 1e-12 { 1.0 / mean } else { 0.0 };
    v.iter().map(|x| x * k).collect()
}

/// The frames where `odf`, divided by its mean, peaks above its moving median, with how high.
fn pick(odf: &[f32], p: &Picking) -> Vec<(usize, f32)> {
    let odf = normalised(odf);
    let len = odf.len();
    let mut window: Vec<f32> = Vec::with_capacity(2 * p.median + 1);
    let mut out = Vec::new();
    for k in 1..len.saturating_sub(1) {
        let v = odf[k];
        if v <= p.delta || odf[k.saturating_sub(p.around)..(k + p.around + 1).min(len)].iter().any(|&o| o > v) {
            continue;
        }
        window.clear();
        window.extend_from_slice(&odf[k.saturating_sub(p.median)..(k + p.median + 1).min(len)]);
        let mid = window.len() / 2;
        let med = *window.select_nth_unstable_by(mid, f32::total_cmp).1;
        if v >= p.lambda * med + p.delta {
            out.push((k, v));
        }
    }
    out
}

/// Leave some tolerance for timing variation on consecutive 32nds. A
/// hard 32nd cutoff would discard a whole note for one sample of jitter.
fn note_gap(bpm: f64) -> f32 {
    ((0.9 * 60.0 / bpm.max(1.0) / 8.0) as f32).clamp(0.015, 0.125)
}

/// `v`'s parts divided by their means, added with weights.
fn mix(parts: &[(&[f32], f32)]) -> Vec<f32> {
    let mut out = vec![0.0f32; parts.first().map_or(0, |p| p.0.len())];
    for &(v, w) in parts {
        for (o, x) in out.iter_mut().zip(normalised(v)) {
            *o += w * x;
        }
    }
    out
}

/// A pick leaves a short burst of high-frequency energy. Compare the
/// waveform's curvature against its peak over the preceding string cycles
/// so a repeated pick can be found under a much louder ringing note.
/// Return the leading edge, never the loudest part of the burst.
fn pick_edge(x: &[f32], rate: f32, centre: usize, half: usize, peak: f32, sensitivity: f32) -> Option<usize> {
    let lag = ((rate / 24000.0).round() as usize).max(1);
    let ms = ((rate * 0.001) as usize).max(1);
    let from = centre.saturating_sub(half).max(2 * lag);
    let to = (centre + half).min(x.len());
    if from >= to { return None }
    let edge = |i: usize| (x[i] - 2.0 * x[i - lag] + x[i - 2 * lag]).abs();
    let bed = (from.saturating_sub(24 * ms).max(2 * lag)..from).map(edge).fold(peak * 0.0001, f32::max);
    let top = (from..to).map(edge).fold(0.0, f32::max);
    if top < bed * (5.0 - 2.0 * sensitivity.clamp(0.0, 1.0)) { return None }
    let first = (from..to).find(|&i| edge(i) > (bed * 1.8).max(top * 0.09))?;
    let attack = (first..(first + ms).min(to)).map(edge).fold(0.0, f32::max);
    (attack > top * 0.42).then_some(first)
}

/// Low notes can put most of their energy into just a few milliseconds
/// per cycle. Compare the peaks across complete cycles to avoid mistaking
/// the recovery from a trough for a fresh pluck.
fn bass_rise(x: &[f32], rate: f32, centre: usize, half: usize, peak: f32) -> f32 {
    let from = centre.saturating_sub(half);
    let before = from.saturating_sub((rate * 0.045) as usize);
    let after = (centre + (rate * 0.02) as usize).min(x.len());
    let maximum = |v: &[f32]| v.iter().map(|x| x.abs()).fold(peak * 0.001, f32::max);
    maximum(&x[from..after]) / maximum(&x[before..from])
}

fn find(x: &[f32], rate: f32, f: &Frames, material: Material, p: &Params, peak: f32, spacing: &dyn Fn(f64) -> f32) -> Vec<f64> {
    let s = p.sensitivity;
    let (peaks, refine, gap) = match material {
        Material::Drums => (pick(&f.sfw, &Picking::new(s, 1.0, 0.06, f, rate)), Refine::sharp(rate, 0.025), 0.025),
        Material::Guitar => (pick(&mix(&[(&f.sfw, 1.0), (&f.rcd, 1.0), (&f.hfc, 0.25)]), &Picking::new(s, 1.5, 0.1, f, rate)), Refine::sharp(rate, 0.03), 0.0),
        Material::Bass => (pick(&mix(&[(&low_flux(x, rate, f.hop, f.sf.len(), peak), 1.0), (&f.sf, 0.5), (&f.sfw, 0.35)]), &Picking::new(s, 1.0, 0.15, f, rate)), Refine::slow(rate), 0.0),
        Material::General | Material::Auto => (pick(&f.sf, &Picking::new(s, 1.0, 0.1, f, rate)), Refine::sharp(rate, 0.03), 0.03),
    };
    let gap_at = |i: usize| {
        let secs = if gap > 0.0 { gap } else { spacing(i as f64 / rate as f64).clamp(0.015, 0.125) };
        (secs * rate) as usize
    };
    let bass = (material == Material::Bass).then(|| Pitch::track(x, rate, 0.004, peak, false));
    let mut hits: Vec<Attack> = Vec::with_capacity(peaks.len());
    let mut after = 0usize;
    for (k, strength) in peaks {
        let centre = k * f.hop;
        let gap = gap_at(centre);
        let half = if material == Material::Bass { f.n / 2 + f.hop } else { f.n / 2 };
        if matches!(material, Material::Guitar | Material::Bass)
            && let Some(at) = pick_edge(x, rate, centre, half, peak, s) {
            hits.push(Attack { at, strength });
            after = at + gap / 4;
            continue;
        }
        let at = if let Some(track) = &bass {
            let rise = bass_rise(x, rate, centre, f.n / 2, peak);
            if rise < 1.5 - 0.5 * s.clamp(0.0, 1.0) {
                continue;
            }
            let (at, _) = refine.attack(x, centre, f.n, after, peak);
            after = at + gap / 4;
            // For a soft finger attack the change of pitch often gives
            // a better location than a slow rise in amplitude.
            let near = if rise < 2.0 { centre } else { at };
            if rise < 4.0 && let Some((before, next)) = track.periods_around(near, rate) {
                changepoint(x, near, before, next, (0.04 * rate) as usize)
            } else {
                at
            }
        } else {
            let (at, sharp) = refine.attack(x, centre, f.n, after, peak);
            if material == Material::Guitar && sharp < 0.35 {
                continue;
            }
            after = at + gap / 4;
            at
        };
        hits.push(Attack { at, strength });
    }
    if let Some(track) = bass {
        // Check the nearest attack in the original list. The final spacing
        // pass handles neighbouring pitch changes with equal strength.
        hits.sort_by_key(|h| h.at);
        let attacks = hits.len();
        for c in track.changes(x, rate, s) {
            let gap = gap_at(c);
            let i = hits[..attacks].partition_point(|h| h.at + gap <= c);
            if i == attacks || hits[i].at.abs_diff(c) >= gap {
                hits.push(Attack { at: c, strength: 0.0 });
            }
        }
        hits.sort_by_key(|h| h.at);
    }
    let level = 10f32.powf(p.threshold_db / 20.0);
    let reach = (rate * 0.03) as usize;
    let mut out: Vec<Attack> = Vec::with_capacity(hits.len());
    for mut h in hits {
        if x[h.at..(h.at + reach).min(x.len())].iter().fold(0.0f32, |m, v| m.max(v.abs())) < level {
            continue;
        }
        if p.zero_crossings {
            h.at = zero_crossing(x, h.at, (rate * 0.001) as usize);
        }
        match out.last_mut() {
            Some(last) if h.at < last.at + gap_at(last.at) => {
                if h.strength > last.strength {
                    *last = h;
                }
            }
            _ => out.push(h),
        }
    }
    out.into_iter().map(|h| h.at as f64 / rate as f64).collect()
}

/// The sign change nearest `at` within `reach` samples, before it when two are as near.
fn zero_crossing(x: &[f32], at: usize, reach: usize) -> usize {
    let crosses = |i: usize| i > 0 && i < x.len() && (x[i - 1] >= 0.0) != (x[i] >= 0.0);
    for d in 0..=reach {
        if crosses(at.saturating_sub(d)) {
            return at.saturating_sub(d);
        }
        if crosses(at + d) {
            return at + d;
        }
    }
    at
}

/// How a detection is moved back to where the attack starts.
struct Refine {
    /// Follow the first difference, which a pick or stick shows in, rather than the level.
    diff: bool,
    /// The envelope's release per sample, or none to hold the loudest of the last `hold`
    /// samples, which doesn't ripple with a low note's long cycles.
    release: Option<f32>,
    hold: usize,
    /// How far before the detection to look for the quiet before the attack, in samples.
    lookback: usize,
    /// How far back the quiet a rise is measured from may be, in samples.
    rise: usize,
    /// The share of the rise from the quiet to the peak where the attack is put.
    share: f32,
}

#[derive(Clone, Copy, Debug)]
struct Attack {
    at: usize,
    /// How far its detection function peaked over its mean.
    strength: f32,
}

/// The loudest of the last `hold` values of `v` at each place.
fn held(v: impl Iterator<Item = f32>, hold: usize) -> Vec<f32> {
    let mut tops: std::collections::VecDeque<(usize, f32)> = std::collections::VecDeque::new();
    v.enumerate()
        .map(|(i, x)| {
            while tops.back().is_some_and(|&(_, b)| b <= x) {
                tops.pop_back();
            }
            tops.push_back((i, x));
            while tops.front().is_some_and(|&(f, _)| f + hold < i) {
                tops.pop_front();
            }
            tops[0].1
        })
        .collect()
}

impl Refine {
    fn sharp(rate: f32, lookback: f32) -> Refine {
        Refine { diff: true, release: Some(crate::coeff(2.0, rate)), hold: 0, lookback: (lookback * rate) as usize, rise: (0.01 * rate) as usize, share: 0.15 }
    }

    /// For bass, whose attack is slower and whose cycles are long.
    fn slow(rate: f32) -> Refine {
        Refine { diff: false, release: None, hold: (0.025 * rate) as usize, lookback: (0.08 * rate) as usize, rise: (0.04 * rate) as usize, share: 0.05 }
    }

    /// Where the attack detected in the frame centred on `centre` starts, no earlier than
    /// `after`, and the fraction of the rise reached in its first millisecond
    /// for sharp attacks (four milliseconds for bass).
    fn attack(&self, x: &[f32], centre: usize, n: usize, after: usize, peak: f32) -> (usize, f32) {
        let end = (centre + n / 2).min(x.len());
        let from = centre.saturating_sub(n / 2);
        let start = from.saturating_sub(self.lookback).max(after.min(from));
        if end <= start + 2 {
            return (centre.min(x.len().saturating_sub(1)), 1.0);
        }
        let signal = (start..end).map(|i| if self.diff { x[i] - x[i.saturating_sub(1)] } else { x[i] }.abs());
        let env: Vec<f32> = match self.release {
            Some(r) => {
                let mut e = 0.0f32;
                signal.map(|v| {
                    e = v.max(e * r);
                    e
                }).collect()
            }
            None => held(signal, self.hold),
        };
        let floor = peak * 1e-3;
        let s0 = from - start;
        let top = env[s0..].iter().copied().fold(0.0f32, f32::max);
        let mut lows: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let (mut best, mut best_at, mut quiet) = (0.0f32, s0, 0.0f32);
        for (i, &v) in env.iter().enumerate() {
            while lows.back().is_some_and(|&b| env[b] >= v) {
                lows.pop_back();
            }
            lows.push_back(i);
            while lows.front().is_some_and(|&f| f + self.rise < i) {
                lows.pop_front();
            }
            if i >= s0 && v >= 0.5 * top {
                let low = env[lows[0]];
                let ratio = v / (low + floor);
                if ratio > best {
                    (best, best_at, quiet) = (ratio, i, low);
                }
            }
        }
        let loud = env[best_at];
        let mut before: Vec<f32> = env[best_at.saturating_sub(2 * self.rise)..best_at.saturating_sub(self.rise / 2)].to_vec();
        let bed = if before.is_empty() {
            quiet
        } else {
            let mid = before.len() / 2;
            (*before.select_nth_unstable_by(mid, f32::total_cmp).1).min(loud)
        };
        let level = bed + (loud - bed) * self.share;
        let ms = self.rise / 10;
        let mut first = 0;
        let mut run = 0;
        for i in (0..=best_at).rev() {
            if env[i] < level {
                run += 1;
                if run > ms / 3 {
                    first = i + run;
                    break;
                }
            } else {
                run = 0;
            }
        }
        if run > 0 && first == 0 {
            first = run;
        }
        let soon = env[(first + ms).min(env.len() - 1)];
        let later = env[first..(first + 20 * ms).min(env.len())].iter().copied().fold(0.0f32, f32::max);
        let sharp = (soon - bed).max(0.0) / (later - bed).max(floor);
        (start + first, sharp)
    }
}

/// A pitch track by YIN on a copy brought down to about 4 kHz.
struct Pitch {
    frames: Vec<PitchFrame>,
    /// Samples of the original between frames.
    hop: usize,
    /// Samples of the original each frame's window starts before its centre.
    half: usize,
}

#[derive(Clone, Copy, Debug)]
struct PitchFrame {
    f0: f32,
    /// One minus YIN's aperiodicity at the chosen period.
    clarity: f32,
    level: f32,
    loud: bool,
}

impl Pitch {
    /// The pitch every `hop_secs`; with `above` it ignores what's under 150 Hz but for the
    /// harmonics over it, so a kick's boom doesn't make drums sound pitched.
    fn track(x: &[f32], rate: f32, hop_secs: f32, peak: f32, above: bool) -> Pitch {
        let down = ((rate / 4000.0) as usize).max(1);
        let sr = rate / down as f32;
        let mut lp = [Biquad::default(); 6];
        for (k, b) in lp.iter_mut().enumerate() {
            match k {
                0..4 => b.set(Shape::LowPass, (sr * 0.4).min(1500.0), [0.5098, 0.6013, 0.9000, 2.5629][k], 0.0, rate),
                _ if above => b.set(Shape::HighPass, 150.0, [0.5412, 1.3066][k - 4], 0.0, rate),
                _ => {}
            }
        }
        let y: Vec<f32> = x
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| {
                let v = lp.iter_mut().filter(|b| b.active).fold(v, |v, b| b.tick(0, v));
                (i % down == 0).then_some(v)
            })
            .collect();
        let w = (sr * 0.032) as usize;
        // The open B of a five-string bass is 30.9 Hz, and dropped A is 27.5 Hz.
        let longest = (sr / if above { 38.0 } else { 25.0 }) as usize;
        let shortest = ((sr / 1200.0) as usize).max(2);
        let hop_d = ((hop_secs * sr) as usize).max(1);
        let gate = peak * 10f32.powf(-45.0 / 20.0);
        let mut frames = Vec::new();
        let mut d = vec![0.0f32; longest + 1];
        let mut j = 0;
        while j + w + longest < y.len() {
            let seg = &y[j..j + w + longest];
            let level = (seg[..w].iter().map(|v| v * v).sum::<f32>() / w as f32).sqrt();
            let loud = level > gate;
            let mut frame = PitchFrame { f0: 0.0, clarity: 0.0, level, loud };
            if loud {
                d[0] = 1.0;
                let mut run = 0.0f32;
                let mut chosen = None;
                for tau in 1..=longest {
                    let s: f32 = (0..w).map(|i| {
                        let e = seg[i] - seg[i + tau];
                        e * e
                    }).sum();
                    run += s;
                    d[tau] = if run > 0.0 { s * tau as f32 / run } else { 1.0 };
                    // Stop once YIN's first qualifying minimum and its right
                    // neighbour are known. Only weak frames need the full search.
                    if tau > shortest && d[tau - 1] < 0.3 && (tau == longest || d[tau] >= d[tau - 1]) {
                        chosen = Some(tau - 1);
                        break;
                    }
                }
                let t = chosen.unwrap_or_else(|| (shortest..longest).min_by(|&a, &b| d[a].total_cmp(&d[b])).unwrap_or(shortest));
                let (a, b, c) = (d[t - 1], d[t], d[(t + 1).min(longest)]);
                let bend = a - 2.0 * b + c;
                let shift = if bend.abs() > 1e-9 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
                frame.f0 = sr / (t as f32 + shift);
                frame.clarity = (1.0 - b).clamp(0.0, 1.0);
            }
            frames.push(frame);
            j += hop_d;
        }
        Pitch { frames, hop: hop_d * down, half: w * down / 2 }
    }

    /// The periods in samples just before and just after `at`, where both are clear.
    fn periods_around(&self, at: usize, rate: f32) -> Option<(usize, usize)> {
        let (near, far) = ((0.01 * rate) as usize, (0.08 * rate) as usize);
        let period = |a: usize, b: usize| {
            let bound = |i: usize| i.saturating_sub(self.half).div_ceil(self.hop).min(self.frames.len());
            let mut v: Vec<f32> = self.frames[bound(a)..bound(b)].iter().filter(|p| p.loud && p.clarity > 0.8).map(|p| p.f0).collect();
            (v.len() >= 3).then(|| (rate / median(&mut v)).round() as usize)
        };
        Some((period(at.saturating_sub(far), at.saturating_sub(near))?, period(at + near, at + far)?))
    }

    /// Where the pitch steps to a new note at the same level, as with a hammer on or a slide,
    /// each placed on the sample where one period stops fitting and the other starts.
    fn changes(&self, x: &[f32], rate: f32, sensitivity: f32) -> Vec<usize> {
        let m = ((0.03 * rate) as usize / self.hop).max(3);
        let least = 0.5 + 0.5 * (1.0 - sensitivity.clamp(0.0, 1.0));
        // Each window serves as the trailing pitch for one split and
        // the leading pitch for another. Compute its median only once.
        let mut pitches = Vec::with_capacity(m);
        let semis: Vec<_> = self.frames.windows(m).map(|window| {
            pitches.clear();
            pitches.extend(window.iter().filter(|p| p.loud && p.clarity > 0.8).map(|p| p.f0));
            (pitches.len() * 10 >= m * 7).then(|| 12.0 * (median(&mut pitches) / 440.0).log2())
        }).collect();
        let mut jumps: Vec<(usize, f32, f32, f32)> = Vec::new();
        for k in m..semis.len() {
            let (Some(before), Some(after)) = (semis[k - m], semis[k]) else { continue };
            let jump = (after - before).abs();
            if jump < least || (jump - 12.0).abs() < 0.5 {
                continue;
            }
            match jumps.last_mut() {
                Some(last) if k - last.0 <= 2 * m => {
                    if jump > last.1 {
                        *last = (k, jump, before, after);
                    }
                }
                _ => jumps.push((k, jump, before, after)),
            }
        }
        jumps
            .into_iter()
            .map(|(k, _, before, after)| {
                let period = |semi: f32| (rate / (440.0 * (semi / 12.0).exp2())).round() as usize;
                let centre = k * self.hop + self.half;
                changepoint(x, centre, period(before), period(after), (0.06 * rate) as usize)
            })
            .collect()
    }
}

/// The sample near `centre` where the signal stops repeating every `before` samples and starts
/// repeating every `after`: the split that leaves the least error either side.
fn changepoint(x: &[f32], centre: usize, before: usize, after: usize, reach: usize) -> usize {
    let before = fit_period(x, centre.saturating_sub(reach + 3 * before), centre.saturating_sub(reach), before);
    let after = fit_period(x, centre + reach, centre + reach + 3 * after, after);
    let a = centre.saturating_sub(reach + before).max(before);
    let b = (centre + reach + after).min(x.len().saturating_sub(after));
    if b <= a + 2 {
        return centre.min(x.len().saturating_sub(1));
    }
    let (mut left, mut right) = (0.0f64, 0.0f64);
    let (mut best, mut score) = (a, 0.0);
    for j in a..b {
        left += ((x[j] - x[j - before]) as f64).powi(2);
        right += ((x[j] - x[j + after]) as f64).powi(2);
        if left - right < score {
            score = left - right;
            best = j + 1;
        }
    }
    best
}

/// The period near `guess` samples that best repeats `x[a..b]`.
fn fit_period(x: &[f32], a: usize, b: usize, guess: usize) -> usize {
    let b = b.min(x.len());
    let a = a.max(guess + guess / 20 + 1);
    if b <= a {
        return guess;
    }
    let error = |p: usize| (a..b).map(|j| (x[j] - x[j - p]).powi(2)).sum::<f32>();
    (guess - guess / 25..=guess + guess / 25)
        .map(|p| (p, error(p)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(guess, |(p, _)| p)
}

/// How much the level under 400 Hz rises over 10 ms, in log, at each of `count` frames `hop`
/// apart: the attack of a low note, smoothed enough that its own cycles don't show.
fn low_flux(x: &[f32], rate: f32, hop: usize, count: usize, peak: f32) -> Vec<f32> {
    let mut lp = [Biquad::default(); 2];
    for (b, q) in lp.iter_mut().zip([0.5412, 1.3066]) {
        b.set(Shape::LowPass, 400.0, q, 0.0, rate);
    }
    let k = 1.0 - crate::coeff(10.0, rate);
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    let floor = (peak * 10f32.powf(-60.0 / 20.0)).powi(2);
    let mut level = Vec::with_capacity(count);
    for (i, &v) in x.iter().enumerate() {
        let y = lp.iter_mut().fold(v, |v, b| b.tick(0, v));
        s1 += k * (y * y - s1);
        s2 += k * (s1 - s2);
        if i % hop == 0 {
            level.push((s2 + floor).ln());
        }
    }
    level.resize(count, level.last().copied().unwrap_or(0.0));
    let d = ((0.01 * rate) as usize / hop).max(1);
    (0..count).map(|i| if i < d { 0.0 } else { (level[i] - level[i - d]).max(0.0) }).collect()
}

/// Where a gate opens and closes on `x`, as spans in seconds: open from where the level reaches
/// `threshold_db` until it falls `hysteresis_db` under it for `min_silence` seconds, each span
/// opened `pre_open` seconds early and held `extend` seconds late.
pub fn gate(x: &[f32], rate: f32, threshold_db: f32, hysteresis_db: f32, min_silence: f32, pre_open: f32, extend: f32) -> Vec<(f64, f64)> {
    let open_at = 10f32.powf(threshold_db / 20.0);
    let close_at = 10f32.powf((threshold_db + hysteresis_db.min(0.0)) / 20.0);
    let release = crate::coeff(10.0, rate);
    let quiet_for = (min_silence * rate) as usize;
    let mut e = 0.0f32;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<usize> = None;
    let mut quiet_since: Option<usize> = None;
    for (i, &v) in x.iter().enumerate() {
        e = v.abs().max(e * release);
        match open {
            None if e >= open_at => {
                open = Some(i);
                quiet_since = None;
            }
            Some(start) => {
                if e < close_at {
                    let since = *quiet_since.get_or_insert(i);
                    if i - since >= quiet_for {
                        spans.push((start, since));
                        open = None;
                        quiet_since = None;
                    }
                } else {
                    quiet_since = None;
                }
            }
            None => {}
        }
    }
    if let Some(start) = open {
        spans.push((start, quiet_since.unwrap_or(x.len())));
    }
    let (pre, post) = ((pre_open * rate) as usize, (extend * rate) as usize);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        let a = a.saturating_sub(pre) as f64 / rate as f64;
        let b = (b + post).min(x.len()) as f64 / rate as f64;
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

#[cfg(test)]
#[path = "onset_tests.rs"]
mod tests;

#[cfg(test)]
mod di_tests {
    use super::*;
    use std::f32::consts::TAU;

    /// A repeatable DI excitation over a ringing low string. The wideband
    /// pick starts immediately, before the fundamental reaches full level.
    fn picked(rate: usize, bass: bool) -> (Vec<f32>, Vec<usize>) {
        let gap = rate as f64 / 16.0;
        let hz = if bass { 41.2 } else { 110.0 };
        let mut seed = 47_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as i32 as f32 / 2147483648.0
        };
        let mut audio: Vec<_> = (0..rate * 2).map(|_| 0.00003 * noise()).collect();
        let mut truth = Vec::new();
        for (k, amp) in [0.4, 0.21, 0.35, 0.035, 0.26, 0.18, 0.28, 0.075, 0.32, 0.19, 0.27, 0.31].iter().enumerate() {
            let start = (rate as f64 * 0.1073 + gap * k as f64).round() as usize;
            truth.push(start);
            let mut pick = 0.0;
            for (i, sample) in audio[start..].iter_mut().enumerate() {
                let t = i as f32 / rate as f32;
                let phase = TAU * hz * t;
                let note = (phase.sin() + 0.22 * (3.0 * phase).sin()) * (-t / 0.16).exp() * (t / 0.004).min(1.0);
                pick += 0.32 * (noise() - pick);
                *sample += amp * (note + 0.4 * pick * (-t / 0.0018).exp());
            }
        }
        (audio, truth)
    }

    #[test]
    fn di_picks_resolve_32nd_notes() {
        for rate in [44100, 48000, 96000] {
            for material in [Material::Guitar, Material::Bass] {
                let (x, truth) = picked(rate, material == Material::Bass);
                let o = detect(&x, rate as f32, &Params { material, ..Params::default() });
                let frames: Vec<usize> = o.times.iter().map(|t| (t * rate as f64).round() as usize).collect();
                assert_eq!(frames.len(), truth.len(), "{material:?} at {rate}");
                for (got, expected) in frames.into_iter().zip(truth) {
                    assert!(got.abs_diff(expected) <= rate / 1000, "{material:?} {got} vs {expected} at {rate}");
                }
            }
        }
    }

    #[test]
    fn di_vibrato_is_not_a_train_of_notes() {
        let rate = 48000.0;
        for (material, f) in [(Material::Guitar, 110.0), (Material::Bass, 41.2), (Material::Bass, 27.5)] {
            let mut phase = 0.0_f32;
            let audio: Vec<_> = (0..96000).map(|i| {
                let t = i as f32 / rate;
                phase += TAU * f * (1.0 + 0.012 * (TAU * 5.0 * t).sin()) / rate;
                0.4 * (-t / 1.6).exp() * (phase.sin() + 0.15 * (phase * 7.0).sin())
            }).collect();
            let o = detect(&audio, rate, &Params { material, ..Params::default() });
            assert!(o.times.iter().all(|t| *t < 0.01), "{material:?}: {:?}", o.times);
        }
    }
}
