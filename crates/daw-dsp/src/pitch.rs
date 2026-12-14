//! Monophonic pitch tracking. Work on decimated, DC-free samples away from the audio thread.
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed, Release}},
};

/// A single insert's stereo feed. The UI allocates the history on first use.
/// The audio writer never waits on initialization, sends messages or runs detection.
pub struct Tap {
    rate: u32,
    listeners: AtomicUsize,
    written: AtomicUsize,
    data: OnceLock<Box<[AtomicU32]>>,
}

impl Tap {
    pub(crate) fn new(rate: f32) -> Self {
        Self { rate: rate as u32, listeners: AtomicUsize::new(0), written: AtomicUsize::new(0), data: OnceLock::new() }
    }

    pub fn listen(self: &Arc<Self>) -> Listener {
        let size = (self.rate as usize * 2 / 3).max(1).next_power_of_two();
        self.data.get_or_init(|| (0..size).map(|_| AtomicU32::new(0)).collect());
        self.listeners.fetch_add(1, Release);
        Listener(self.clone())
    }

    pub(crate) fn capture(&self, buf: &[f32]) {
        if self.listeners.load(Acquire) == 0 { return; }
        let Some(ring) = self.data.get() else { return };
        let mut pos = self.written.load(Relaxed);
        for &[l, r] in buf.as_chunks::<2>().0 {
            ring[pos & (ring.len() - 1)].store(((l + r) * 0.5).to_bits(), Relaxed);
            pos = pos.wrapping_add(1);
        }
        self.written.store(pos, Release);
    }
}

/// One UI listener serves every view of the same insert.
pub struct Listener(Arc<Tap>);

impl Listener {
    pub fn listens_to(&self, tap: &Arc<Tap>) -> bool { Arc::ptr_eq(&self.0, tap) }
    pub fn rate(&self) -> u32 { self.0.rate }
    pub fn end(&self) -> usize { self.0.written.load(Acquire) }

    pub fn samples(&self, from: usize) -> (usize, Vec<f32>) {
        let ring = self.0.data.get().unwrap();
        let end = self.end();
        let count = end.saturating_sub(from).min(self.rate() as usize / 3);
        (end, (end - count..end).map(|i| f32::from_bits(ring[i & (ring.len() - 1)].load(Relaxed))).collect())
    }
}

impl Drop for Listener {
    fn drop(&mut self) { self.0.listeners.fetch_sub(1, Release); }
}

fn reduce(samples: &[f32], rate: u32, target: usize) -> (Vec<f32>, f32) {
    let n = (rate as usize / target.max(1)).max(1);
    let mut out: Vec<_> = samples.chunks_exact(n).map(|x| x.iter().sum::<f32>() / n as f32).collect();
    let dc = out.iter().sum::<f32>() / out.len().max(1) as f32;
    for x in &mut out {
        *x -= dc;
    }
    (out, rate as f32 / n as f32)
}

/// Normalized square difference with parabolic refinement. Choose the shortest
/// convincing period, letting a stronger fundamental beat an early harmonic.
fn frequency(x: &[f32], rate: f32, low: f32, high: f32) -> Option<f32> {
    period_peak(x, rate, low, high, 0.76)
}

fn period_peak(x: &[f32], rate: f32, low: f32, high: f32, floor: f32) -> Option<f32> {
    let max = ((rate / low).ceil() as usize + 1).min(x.len() / 2);
    let min = ((rate / high) as usize).max(2);
    if max <= min + 1 || rate <= 0.0 {
        return None;
    }
    let n = x.len() - max;
    let a = &x[max..];
    let energy = a.iter().map(|v| v * v).sum::<f32>();
    if energy < n as f32 * 1e-7 {
        return None;
    }
    let mut scores = vec![0.0; max + 1];
    let mut best = 0.0f32;
    for lag in 1..=max {
        let b = &x[max - lag..][..n];
        let mut dot = 0.0;
        let mut power = 0.0;
        for (&l, &r) in a.iter().zip(b) {
            dot += l * r;
            power += r * r;
        }
        let score = 2.0 * dot / (energy + power);
        scores[lag] = score;
        if lag > min && scores[lag - 1] > scores[lag - 2] && scores[lag - 1] >= score {
            best = best.max(scores[lag - 1]);
        }
    }
    let mut trough = scores[1..min].iter().any(|&x| x < 0.5);
    for i in min..max {
        if scores[i] < 0.5 {
            trough = true
        }
        if !trough {
            continue;
        }
        let (a, b, c) = (scores[i - 1], scores[i], scores[i + 1]);
        if b >= (best - if i >= 40 { 0.015 } else { 0.065 }).max(floor) && b > a && b >= c {
            let hz = rate / (i as f32 + 0.5 * (a - c) / (a + c - 2.0 * b));
            if hz >= low && hz <= high {
                return Some(hz);
            }
        }
    }
    None
}

/// Refit the delay over several cycles at full resolution. Only search near
/// the coarse period, so a neighboring harmonic cannot take over this step.
fn refine(samples: &[f32], rate: u32, hz: f32) -> f32 {
    let cycles = (hz * 0.024).round().clamp(1.0, 24.0);
    let period = rate as f32 * cycles / hz;
    let span = (rate as usize / 5000).max(3).max((period * 0.005) as usize);
    let lag = period.round() as usize;
    let size = (rate as usize / 18).min(samples.len().saturating_sub(lag + span));
    if size < 16 || lag <= span {
        return hz;
    }
    let start = samples.len() - size;
    let tail = &samples[start..];
    let score = |k: usize| {
        let (mut xx, mut xy, mut yy) = (0.0f64, 0.0f64, 0.0f64);
        for (&x, &y) in tail.iter().zip(&samples[start - k..]) {
            xx += f64::from(x * x);
            xy += f64::from(x * y);
            yy += f64::from(y * y);
        }
        1.0 - xy / (xx * yy).sqrt().max(1e-15)
    };
    let mut best = (lag, score(lag));
    for k in lag - span..=lag + span {
        let s = score(k);
        if s < best.1 {
            best = (k, s)
        }
    }
    if best.1 > 0.24 || best.0.abs_diff(lag) == span {
        return hz;
    }
    let (a, b, c) = (score(best.0 - 1), best.1, score(best.0 + 1));
    let delay = best.0 as f64 + 0.5 * (a - c) / (a + c - 2.0 * b).max(1e-12);
    rate as f32 * cycles / delay as f32
}

// A chord can repeat at a very low common subharmonic. Look for energy on
// the string itself, or a run of three consecutive strong partials. Guitar
// pickups and input filters can leave very little of the lowest partial.
fn supports_low_pitch(x: &[f32], rate: f32, hz: f32, require_series: bool) -> bool {
    let step = std::f32::consts::TAU / x.len() as f32;
    let phase = std::f64::consts::TAU * f64::from(hz) / f64::from(rate);
    let windowed = || x.iter().enumerate().map(|(i, &v)| f64::from(v * (1.0 - (step * i as f32).cos())));
    // Goertzel evaluates just the requested frequencies, even between bins.
    // Double precision keeps the recurrence stable near DC.
    let power = |a: f64, b: f64, coeff: f64| a * a + b * b - coeff * a * b;
    let coeff = 2.0 * phase.cos();
    let (mut a, mut b, mut energy) = (0.0, 0.0, 0.0);
    for v in windowed() {
        (a, b) = (v + coeff * a - b, a);
        energy += v * v;
    }
    let scale = energy * x.len() as f64;
    if !require_series && power(a, b, coeff) > scale * 0.003 {
        return true;
    }
    // Avoid counting spectral leakage as neighboring harmonics.
    if x.len() as f32 * hz < 2.5 * rate {
        return false;
    }
    let mut partials: [_; 7] = std::array::from_fn(|i| (2.0 * (phase * (i + 2) as f64).cos(), 0.0, 0.0));
    for v in windowed() {
        for (coeff, a, b) in &mut partials {
            (*a, *b) = (v + *coeff * *a - *b, *a);
        }
    }
    partials.windows(3).any(|group| group.iter().all(|&(coeff, a, b)| power(a, b, coeff) > scale * 0.012))
}

// A palm mute or new pick can break periodicity over a third of a
// second. Try shorter windows with pick noise filtered out. Verify the
// harmonic series on the original samples before accepting a weaker match.
fn low_attack(x: &[f32], rate: f32) -> Option<f32> {
    let tail = &x[x.len().saturating_sub((rate * 0.21) as usize)..];
    let n = (rate / 300.0) as usize;
    let mut low = Vec::with_capacity(tail.len());
    let mut sum = 0.0;
    for (i, &sample) in tail.iter().enumerate() {
        sum += sample;
        if i >= n { sum -= tail[i - n]; }
        if i + 1 >= n { low.push(sum); }
    }
    for (seconds, minimum) in [(0.16, 14.0), (0.125, 17.0), (0.21, 11.0)] {
        let span = (rate * seconds) as usize;
        let filtered = &low[low.len().saturating_sub(span)..];
        let original = &tail[tail.len().saturating_sub(span)..];
        if let Some(f) = period_peak(filtered, rate, minimum, 300.0, 0.46)
            && f < 40.0 && supports_low_pitch(original, rate, f, true)
        {
            return Some(f);
        }
    }
    None
}

pub fn tuner(samples: &[f32], rate: u32) -> Option<f32> {
    if rate < 8000 || samples.len() < rate as usize / 15 {
        return None;
    }
    let (x, hz) = reduce(samples, rate, 4800);
    let recent = &x[x.len().saturating_sub((hz * 0.09) as usize)..];
    if recent.iter().map(|x| x * x).sum::<f32>() < recent.len() as f32 * 1e-7 {
        return None;
    }
    let long = frequency(&x, hz, 8.0, 1400.0).filter(|&f| f >= 55.0 || supports_low_pitch(&x, hz, f, false));
    if long.is_none() && let Some(f) = low_attack(&x, hz) {
        return Some(refine(samples, rate, f));
    }
    let coarse = if long.is_some_and(|l| l < 40.0) {
        long
    } else {
        let tail = &samples[samples.len().saturating_sub(rate as usize * 9 / 100)..];
        let (short, sr) = reduce(tail, rate, 22000);
        frequency(&short, sr, 28.0, 2150.0).or_else(|| frequency(&short[short.len() / 2..], sr, 75.0, 2150.0)).or(long)
    }?;
    Some(refine(samples, rate, coarse))
}

/// Temporal pitch lock for a 40 ms display tick. Measure in cents so smoothing
/// behaves alike on the lowest bass string and a high vocal.
#[derive(Default)]
pub struct Tracker {
    locked: Option<f32>,
    pending: Option<(f32, u8)>,
    misses: u8,
    settling: f32,
    attack: f32,
    quiet: f32,
}

impl Tracker {
    pub fn update(&mut self, samples: &[f32], rate: u32) -> Option<f32> {
        self.update_elapsed(samples, rate, 0.04)
    }

    /// Use the capture clock, so UI refresh jitter and skipped snapshots don't
    /// change the needle's response. A new pick can temporarily pull a string
    /// sharp. Suppress that excursion without delaying a change of note.
    pub fn update_elapsed(&mut self, samples: &[f32], rate: u32, elapsed: f32) -> Option<f32> {
        let dt = elapsed.clamp(0.001, 0.3);
        // On a low string compare at least a whole cycle on either side.
        // A shorter window can mistake the waveform's own trough for a gap.
        let hz = self.locked.map_or(30.0, |c| (c / 1200.0).exp2().clamp(8.0, 30.0));
        let size = (rate as f32 / hz).ceil() as usize;
        self.attack = (self.attack - dt).max(0.0);
        if size > 0 && samples.len() >= 2 * size {
            let (previous, current) = samples[samples.len() - 2 * size..].split_at(size);
            let power = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>();
            let level = power(current);
            if level < size as f32 * 1e-7 {
                self.quiet += dt;
                if self.quiet >= 0.075 {
                    *self = Self::default();
                    return None;
                }
            } else {
                self.quiet = 0.0;
                if self.locked.is_some() && level > 6.0 * power(previous) {
                    self.attack = 0.14;
                }
            }
        }
        let hz = tuner(samples, rate);
        self.accept_elapsed(hz, dt)
    }

    #[cfg(test)]
    fn accept(&mut self, hz: Option<f32>) -> Option<f32> {
        self.accept_elapsed(hz, 0.04)
    }

    fn accept_elapsed(&mut self, hz: Option<f32>, dt: f32) -> Option<f32> {
        if let Some(hz) = hz {
            let next = 1200.0 * hz.log2();
            if let Some(prev) = self.locked
                && (prev - next).abs() < 65.0
            {
                // Measured half time on a sustained 20-cent step.
                let half_time = if self.settling > 0.0 { 0.030 } else { 0.16 };
                self.settling = (self.settling - dt).max(0.0);
                let weight = if self.attack > 0.0 { 0.0 } else { 1.0 - (-dt / half_time).exp2() };
                self.locked = Some(prev + weight * (next - prev));
                self.pending = None;
                self.misses = 0;
            } else {
                let (candidate, n) = self.pending.filter(|(p, _)| (next - p).abs() < 45.0).unwrap_or((next, 0));
                let avg = (candidate + next) * 0.5;
                self.pending = Some((avg, n + 1));
                let needed = if self.locked.is_some_and(|p| (p - next).abs() > 900.0) {
                    4
                } else if hz < 65.0 {
                    3
                } else {
                    2
                };
                if n + 1 >= needed {
                    self.locked = Some(avg);
                    self.settling = 0.16;
                    self.attack = 0.0;
                    self.pending = None;
                    self.misses = 0;
                } else {
                    self.misses += 1;
                }
            }
        } else {
            self.pending = None;
            self.misses += 1;
        }
        // A disrupted low note needs more cycles to recover. The independent
        // silence gate still clears the needle promptly on a deliberate mute.
        let limit = if self.locked.is_some_and(|c| c < 1200.0 * 30.0f32.log2()) { 6 } else { 4 };
        if self.misses >= limit {
            self.locked = None;
            self.misses = 0;
        }
        self.locked.map(|x| (x / 1200.0).exp2())
    }
}

/// Separate stable voiced intervals, bridging short detector dropouts.
/// Repeated notes break at breaths. Sustained pitch changes split a legato phrase.
pub fn vocals(samples: &[f32], rate: u32, start: f64) -> Vec<daw_core::correction::VocalNote> {
    use daw_core::correction::VocalNote;
    let (x, hz) = reduce(samples, rate, 6000);
    let window = (hz * 0.05).round() as usize;
    if window < 8 || x.len() < window {
        return vec![];
    }
    let mut notes = Vec::new();
    let mut frames = Vec::<Option<i16>>::new();
    for i in 0.. {
        let lo = (i as f32 * hz * 0.01).round() as usize;
        let Some(block) = x.get(lo..lo + window) else { break };
        let pitch = frequency(block, hz, 55.0, 1150.0);
        frames.push(pitch.map(|f| (6900.0 + 1200.0 * (f / 440.0).log2()).round() as i16));
    }
    let mut i = 0;
    while i < frames.len() {
        let Some(first) = frames[i] else {
            i += 1;
            continue;
        };
        let begin = i;
        let mut cents = vec![first];
        i += 1;
        while i < frames.len() {
            let prev = *cents.last().unwrap();
            let Some(v) = frames[i] else {
                if frames.get(i + 1).copied().flatten().is_some_and(|n| n.abs_diff(prev) < 80) {
                    cents.push(prev);
                    i += 1;
                    continue;
                }
                break;
            };
            let mean = cents.iter().rev().take(10).map(|&c| c as i32).sum::<i32>() / cents.len().min(10) as i32;
            if (v as i32 - mean).abs() > 75 {
                if frames[i..].iter().take(4).flatten().filter(|&&p| (p as i32 - mean).abs() > 60).count() >= 3 {
                    break;
                }
                cents.push(prev);
            } else {
                cents.push(v);
            }
            i += 1;
        }
        if cents.len() >= 5 {
            notes.push(VocalNote { start: start + 0.02 + begin as f64 * 0.01, cents, target: None, bypass: false });
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vocal_phrases_skip_breaths_and_retain_detuning() {
        let mut x = Vec::new();
        for f in [263.0, 0.0, 293.665, 0.0, 293.665] {
            x.extend((0..12000).map(|i| (std::f32::consts::TAU * i as f32 * f / 48000.0).sin()));
        }
        let notes = vocals(&x, 48000, 1.2);
        assert_eq!(notes.len(), 3);
        assert!((notes[0].center() - 60.09).abs() < 0.04);
        assert!((notes[1].start - 1.7).abs() < 0.04);
        assert_eq!(notes[2].goal(None, 0.0), 62);
    }
    #[test]
    fn lock_ignores_single_octave_spikes_and_expires_on_silence() {
        let mut t = Tracker::default();
        for _ in 0..3 {
            t.accept(Some(41.2));
        }
        assert!((t.accept(Some(82.4)).unwrap() - 41.2).abs() < 0.01);
        assert!((t.accept(Some(41.2)).unwrap() - 41.2).abs() < 0.01);
        for _ in 0..3 {
            assert!(t.accept(None).is_some());
        }
        assert!(t.accept(None).is_none());
    }

    #[test]
    fn needle_halves_a_pitch_step_in_160_ms_at_different_poll_rates() {
        for count in [2, 4, 8] {
            let mut t = Tracker::default();
            for _ in 0..12 { t.accept(Some(110.0)); }
            let sharp = 110.0 * 2.0f32.powf(20.0 / 1200.0);
            let mut hz = 0.0;
            for _ in 0..count {
                hz = t.accept_elapsed(Some(sharp), 0.16 / count as f32).unwrap();
            }
            assert!((1200.0 * (hz / 110.0).log2() - 10.0).abs() < 0.01);
        }
    }

    #[test]
    fn repick_rejects_a_brief_sharp_attack_and_releases_when_muted() {
        let mut t = Tracker::default();
        let mut phase = 0.0f32;
        let mut x = Vec::new();
        for block in 0..30 {
            let (hz, amp) = match block {
                0..=15 => (110.0, 0.04),
                16..=17 => (111.5, 0.35),
                18..=26 => (110.0, 0.30),
                _ => (0.0, 0.0),
            };
            for _ in 0..1920 {
                phase = (phase + std::f32::consts::TAU * hz / 48000.0) % std::f32::consts::TAU;
                x.push(amp * phase.sin());
            }
            let got = t.update(&x[x.len().saturating_sub(16000)..], 48000);
            if (15..27).contains(&block) {
                assert!((1200.0 * (got.unwrap() / 110.0).log2()).abs() < 1.0, "{block}: {got:?}");
            }
            if block == 29 { assert!(got.is_none()); }
        }
    }

    #[test]
    fn weak_low_string_has_a_series_of_partials_but_a_fifth_does_not() {
        for freq in [10.301, 13.75, 20.602, 27.5, 41.203] {
            let signal = |partials: &[f32]| (0..14700).map(|i| {
                let phase = std::f32::consts::TAU * freq * i as f32 / 44100.0;
                partials.iter().map(|h| (phase * h).sin() * 0.15).sum::<f32>()
            }).collect::<Vec<_>>();
            let x = signal(&[3., 4., 5., 6., 7.]);
            let got = tuner(&x, 44100).unwrap();
            assert!((1200.0 * (got / freq).log2()).abs() < 1.0, "{freq} measured {got}");
            let (x, sr) = reduce(&signal(&[2., 3.]), 44100, 4800);
            assert!(!supports_low_pitch(&x, sr, freq, false));
        }
    }

    #[test]
    fn a_short_low_pick_recovers_from_a_different_preceding_note() {
        for rate in [44100, 48000, 96000] {
            let mut samples = Vec::new();
            for (hz, ms) in [(24.5, 170), (18.354, 160)] {
                samples.extend((0..rate * ms / 1000).map(|i| {
                    let t = i as f32 / rate as f32;
                    let phase = std::f32::consts::TAU * t * hz;
                    let harmonics = (2..=7).map(|h| (h as f32 * phase).sin()).sum::<f32>();
                    0.09 * harmonics + 0.25 * (-45.0 * t).exp() * (t * 2600.0).sin()
                }));
            }
            let (x, sr) = reduce(&samples, rate, 4800);
            assert!(frequency(&x, sr, 8.0, 1400.0).is_none());
            let got = tuner(&samples, rate).unwrap();
            assert!((1200.0 * (got / 18.354).log2()).abs() < 5.0, "{rate}: {got}");
        }
    }

    #[test]
    fn chromatic_accuracy_with_fractional_cents() {
        for rate in [44100, 48000, 96000] {
            let mut worst = 0.0f32;
            for key in 4..=95 {
                let f = 440.0 * 2.0f32.powf((key as f32 - 69.0 + 0.173) / 12.0);
                let x: Vec<_> = (0..rate / 3)
                    .map(|i| {
                        let a = std::f32::consts::TAU * f * i as f32 / rate as f32;
                        0.5 * a.sin() + 0.25 * (2.0 * a).sin() + 0.18 * (3.0 * a).sin()
                    })
                    .collect();
                let got = tuner(&x, rate).unwrap();
                let err = (1200.0 * (f / got).log2()).abs();
                worst = worst.max(err);
                assert!(err < 1.0, "{rate} expected {f} got {got} off {err} cents");
            }
            eprintln!("rate {rate} worst {worst} cents");
        }
    }

    #[test]
    fn sharp_attack_and_loud_octave_settle_to_low_string() {
        for freq in [8.176, 9.177, 10.301, 13.75, 16.352, 18.354, 20.602, 23.125, 27.5, 30.868, 41.2, 82.407, 164.814] {
            let mut t = Tracker::default();
            let mut phase = 0.0f64;
            let x: Vec<_> = (0..48000)
                .map(|i| {
                    let sec = i as f32 / 48000.0;
                    let hit = (-sec * 22.0).exp();
                    phase += std::f64::consts::TAU * f64::from(freq * (1.0 + 0.04 * hit)) / 48000.0;
                    let phase = phase as f32;
                    (0.28 * phase.sin() + (0.5 + hit) * (2.0 * phase).sin() + 0.06 * (3.0 * phase).sin()) * (-sec * 1.7).exp()
                        + hit * 0.15 * (i as f32 * 0.927).sin()
                })
                .collect();
            let mut readings = Vec::new();
            for end in (1920usize..=48000).step_by(1920) {
                if let Some(f) = t.update(&x[end.saturating_sub(16000)..end], 48000) {
                    readings.push((end, (1200.0 * (f / freq).log2()).abs()));
                }
            }
            assert!(
                readings.len() >= 14
                    && readings.iter().all(|&(_, e)| e < 50.0)
                    && readings.iter().filter(|&&(end, _)| end > 24000).all(|&(_, e)| e < 2.0),
                "{freq} {readings:?}"
            );
        }
    }

    #[test]
    fn extended_range_and_harmonics() {
        for rate in [44100, 48000, 96000] {
            for freq in [8.176, 9.177, 10.301, 13.75, 16.352, 20.602, 30.87, 41.203, 82.407, 329.628, 440.0] {
                let x: Vec<_> = (0..rate / 3)
                    .map(|i| {
                        let a = std::f32::consts::TAU * freq * i as f32 / rate as f32;
                        0.1 + 0.3 * a.sin() + 0.45 * (2.0 * a).sin() + 0.1 * (3.0 * a).sin()
                    })
                    .collect();
                let f = tuner(&x, rate).unwrap();
                assert!((1200.0 * (f / freq).log2()).abs() < 4.0, "{freq} measured {f}");
            }
        }
        assert_eq!(tuner(&[0.0; 16000], 48000), None);
    }
}
