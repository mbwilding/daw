//! Master bus analysis off the audio thread: spectrum, EBU R128 loudness, peak and phase.

use crate::processor::Shared;
use rustfft::num_complex::Complex;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const BANDS: usize = 64;
pub use daw_core::fx::{AnalyserSettings, WATCH_BANDS, WATCH_HIGH, WATCH_LOW};
const FFT: usize = 8192;
pub use daw_dsp::analysis::{FLOOR_DB, KEY, Loudness, POST, PRE, Spectrum, blocks, collisions};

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

pub(crate) fn spawn(sample_rate: f64, mut taps: rtrb::Consumer<f32>, (mut watch_taps, mut other_taps): (rtrb::Consumer<f32>, rtrb::Consumer<f32>), mut out: triple_buffer::Input<Analysis>, shared: Arc<Shared>, wave: Arc<std::sync::Mutex<crate::waveform::History>>) -> std::thread::JoinHandle<()> {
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
                    wave.lock().unwrap().clear();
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
                let got = {
                    let mut history = wave.lock().unwrap();
                    frames(&mut taps, |l, r| {
                        meter.push(l, r);
                        history.push(l, r);
                    })
                };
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
    let window = daw_dsp::hann(N);
    let audio = stereo.as_chunks::<2>().0;
    let mut scratch = vec![Complex::default(); fft.get_inplace_scratch_len()];
    let mut power = vec![0.0f64; N / 2];
    let mut frames = 0;
    let mut buf = vec![Complex::default(); N];
    for start in (0..audio.len().saturating_sub(N - 1).max(1)).step_by(N / 2) {
        let part = &audio[start..(start + N).min(audio.len())];
        let rms = (part.iter().map(|[a, b]| a*a + b*b).sum::<f32>() / (2 * part.len().max(1)) as f32).sqrt();
        if rms < 1e-3 {
            continue;
        }
        // One complex FFT packs L and R. Averaging the two mirrored bins
        // cancels the cross term, retaining even completely out-of-phase audio.
        let offset = (N - part.len()) / 2;
        for ((b, [l, r]), w) in buf[offset..].iter_mut().zip(part).zip(&window[offset..]) {
            *b = Complex::new(l * w, r * w);
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        for (k, p) in power.iter_mut().enumerate().skip(1) {
            *p += 0.25 * (buf[k].norm_sqr() + buf[N-k].norm_sqr()) as f64;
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
    fn stereo_phase_cannot_hide_a_short_reference() {
        let mut tone: Vec<_> = (0..4096).flat_map(|i| [(i as f32 * std::f32::consts::TAU / 48.0).sin(); 2]).collect();
        let level = |buf: &[f32]| super::average_spectrum(buf, 48000, &[1000.0])[0];
        let a = level(&tone);
        for r in tone.iter_mut().skip(1).step_by(2) { *r = -*r; }
        assert!(a > 0.0 && (level(&tone) - a).abs() < 0.01);
    }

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
