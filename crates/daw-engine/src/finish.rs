//! What a render does to its mix before it's written: the rate and channels, fades, a level,
//! a brickwall limit and dither, and the levels of the result.

use crate::analyser::Loudness;
use daw_core::fx::{self, Shaping};
use daw_core::render::{Measure, RenderSpec};

/// How loud a file is, each in dB (dBFS, dBTP or LUFS).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub peak: f32,
    pub true_peak: f32,
    /// Integrated loudness.
    pub lufs: f32,
    /// The loudest short-term loudness.
    pub short_term: f32,
    /// The loudest momentary loudness.
    pub momentary: f32,
    pub rms: f32,
}

impl Levels {
    pub fn of(&self, m: Measure) -> f32 {
        match m {
            Measure::Peak => self.peak,
            Measure::TruePeak => self.true_peak,
            Measure::Lufs => self.lufs,
            Measure::ShortTerm => self.short_term,
            Measure::Momentary => self.momentary,
            Measure::Rms => self.rms,
        }
    }
}

fn db(x: f64) -> f32 {
    if x > 1e-12 { (20.0 * x.log10()) as f32 } else { f32::NEG_INFINITY }
}

/// The levels of interleaved stereo at `rate`.
pub fn measure(audio: &[f32], rate: u32) -> Levels {
    let mut loud = Loudness::offline(rate as f64);
    let mut tp = daw_dsp::TruePeak::default();
    let (mut peak, mut true_peak, mut sum) = (0.0f32, 0.0f32, 0.0f64);
    let (mut short_term, mut momentary) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    let frames = audio.as_chunks::<2>().0;
    for &[l, r] in frames {
        peak = peak.max(l.abs()).max(r.abs());
        sum += (l as f64).powi(2) + (r as f64).powi(2);
        let [a, b] = tp.push([l, r]);
        true_peak = true_peak.max(a).max(b);
        if loud.push(l, r) {
            short_term = short_term.max(loud.short_term);
            momentary = momentary.max(loud.momentary);
        }
    }
    for _ in 0..daw_dsp::TruePeak::LATENCY {
        let [a, b] = tp.push([0.0; 2]);
        true_peak = true_peak.max(a).max(b);
    }
    let lufs = loud.gated();
    Levels {
        peak: db(peak as f64),
        true_peak: db(true_peak.max(peak) as f64),
        lufs,
        short_term: if short_term.is_finite() { short_term } else { momentary.max(lufs) },
        momentary: if momentary.is_finite() { momentary } else { lufs },
        rms: db((sum / (frames.len().max(1) * 2) as f64).sqrt()),
    }
}

/// Bring the interleaved stereo `audio`, rendered at `rate`, to what `spec` asks: its rate and
/// channels, fades, level and limit, and dither to its format's bits. `together` is the gain
/// in dB an earlier file of the same render took, for normalising files alike. Returns the
/// rate it's now at and the gain in dB normalising gave.
pub fn finish(audio: &mut Vec<f32>, rate: u32, spec: &RenderSpec, together: Option<f32>) -> Result<(u32, f32), String> {
    let to = spec.format.rate_for(spec.rate.unwrap_or(rate));
    if to != rate {
        *audio = daw_media::resample_stereo(audio, rate, to).map_err(|e| e.to_string())?;
    }
    let rate = to;
    if spec.mono {
        daw_dsp::mono(audio);
    }
    fade(audio, rate, spec.fade_in, spec.fade_out);
    let mut gain = 0.0;
    if let Some(n) = spec.normalise {
        gain = match together.filter(|_| n.together) {
            Some(g) => g,
            None => {
                let level = measure(audio, rate).of(n.measure);
                let g = if level.is_finite() { n.target - level } else { 0.0 };
                if n.only_louder { g.min(0.0) } else { g }
            }
        };
        let g = daw_core::mix::db_to_gain(gain);
        audio.iter_mut().for_each(|s| *s *= g);
    }
    if let Some(ceiling) = spec.limit {
        limit(audio, rate, ceiling);
    }
    if let (true, Some(bits)) = (spec.dither, spec.format.bits()) {
        dither(audio, bits, spec.shaping, spec.mono);
    }
    Ok((rate, gain))
}

/// [`finish`] for `audio` interleaved with `channels` channels, an even count: each pair goes
/// through it on its own, normalised by one gain from every pair's lefts and rights summed.
pub fn finish_wide(audio: &mut Vec<f32>, channels: usize, rate: u32, spec: &RenderSpec, together: Option<f32>) -> Result<(u32, f32), String> {
    if channels <= 2 {
        return finish(audio, rate, spec, together);
    }
    let pairs = channels / 2;
    let mut each: Vec<Vec<f32>> = (0..pairs).map(|p| audio.chunks_exact(channels).flat_map(|f| [f[2 * p], f[2 * p + 1]]).collect()).collect();
    let gain = match spec.normalise {
        Some(n) => match together.filter(|_| n.together) {
            Some(g) => Some(g),
            None => {
                let mut folded: Vec<f32> = each.iter().fold(vec![0.0; each[0].len()], |mut acc, p| {
                    add(&mut acc, p);
                    acc
                });
                fade(&mut folded, rate, spec.fade_in, spec.fade_out);
                let level = measure(&folded, rate).of(n.measure);
                let g = if level.is_finite() { n.target - level } else { 0.0 };
                Some(if n.only_louder { g.min(0.0) } else { g })
            }
        },
        None => None,
    };
    let spec = RenderSpec { mono: false, normalise: spec.normalise.map(|n| daw_core::render::Normalise { together: true, ..n }), ..spec.clone() };
    let mut out = (rate, 0.0);
    for p in &mut each {
        out = finish(p, rate, &spec, gain)?;
    }
    let frames = each[0].len() / 2;
    audio.clear();
    audio.extend((0..frames).flat_map(|i| each.iter().flat_map(move |p| [p[2 * i], p[2 * i + 1]])));
    Ok(out)
}

fn add(acc: &mut [f32], x: &[f32]) {
    for (a, b) in acc.iter_mut().zip(x) {
        *a += b;
    }
}

/// S-curves in from silence and out to it over the first and last seconds given.
pub fn fade(audio: &mut [f32], rate: u32, fade_in: f64, fade_out: f64) {
    let frames = audio.len() / 2;
    let curve = |t: f32| 0.5 - 0.5 * (std::f32::consts::PI * t.clamp(0.0, 1.0)).cos();
    let n_in = ((fade_in.max(0.0) * rate as f64) as usize).min(frames);
    let n_out = ((fade_out.max(0.0) * rate as f64) as usize).min(frames);
    for i in 0..n_in {
        let g = curve(i as f32 / n_in as f32);
        audio[i * 2] *= g;
        audio[i * 2 + 1] *= g;
    }
    for i in 0..n_out {
        let g = curve(i as f32 / n_out as f32);
        let k = frames - 1 - i;
        audio[k * 2] *= g;
        audio[k * 2 + 1] *= g;
    }
}

/// Hold the true peak under `ceiling_db` with a look-ahead limiter, keeping the timing.
pub fn limit(audio: &mut Vec<f32>, rate: u32, ceiling_db: f32) {
    let settings = fx::Limiter { gain_db: 0.0, ceiling_db, release_ms: 60.0, true_peak: true, oversampling: fx::Oversampling::X4, ..fx::Limiter::default() };
    let mut l = daw_dsp::Limiter::new(rate as f32, settings.oversampling);
    l.configure(&settings, rate as f32);
    let lag = l.latency();
    let len = audio.len();
    audio.extend(std::iter::repeat_n(0.0, lag * 2));
    for chunk in audio.chunks_mut(crate::MAX_BLOCK * 2) {
        l.process(chunk);
    }
    audio.drain(..lag * 2);
    audio.truncate(len);
}

/// Round to `bits` with triangular dither, its noise shaped by `shaping`; with `mono`, both
/// sides get the left's.
pub fn dither(audio: &mut [f32], bits: u8, shaping: Shaping, mono: bool) {
    let mut d = daw_dsp::Ditherer::new(bits as u32, shaping);
    for f in audio.as_chunks_mut::<2>().0 {
        for (c, s) in f.iter_mut().enumerate().take(if mono { 1 } else { 2 }) {
            *s = d.tick(c, *s);
        }
        if mono {
            f[1] = f[0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::render::{Normalise, RenderFormat};

    const RATE: u32 = 48_000;

    fn tone(amp: f32, secs: f32) -> Vec<f32> {
        (0..(RATE as f32 * secs) as usize).flat_map(|i| {
            let v = (i as f32 * std::f32::consts::TAU * 997.0 / RATE as f32).sin() * amp;
            [v, v]
        }).collect()
    }

    #[test]
    fn a_full_scale_sine_measures_as_it_should() {
        let l = measure(&tone(1.0, 4.0), RATE);
        assert!(l.peak.abs() < 0.01, "{l:?}");
        assert!((l.rms + 3.01).abs() < 0.05, "{l:?}");
        assert!(l.lufs.abs() < 0.2, "a 997 Hz sine at 0 dBFS on both sides reads 0 LUFS: {l:?}");
        assert!((l.short_term - l.lufs).abs() < 0.3 && (l.momentary - l.lufs).abs() < 0.3, "{l:?}");
    }

    #[test]
    fn each_measure_normalises_to_its_target() {
        for measure in Measure::ALL {
            let mut audio = tone(0.1, 4.0);
            let spec = RenderSpec { normalise: Some(Normalise { measure, target: -14.0, only_louder: false, together: false }), ..Default::default() };
            finish(&mut audio, RATE, &spec, None).unwrap();
            let got = super::measure(&audio, RATE).of(measure);
            assert!((got + 14.0).abs() < 0.1, "{measure:?} reads {got}");
        }
        let mut quiet = tone(0.1, 1.0);
        let spec = RenderSpec { normalise: Some(Normalise { measure: Measure::Peak, target: -1.0, only_louder: true, together: false }), ..Default::default() };
        assert_eq!(finish(&mut quiet, RATE, &spec, None).unwrap().1, 0.0, "only louder leaves a quiet file alone");
        assert_eq!(finish(&mut quiet, RATE, &RenderSpec { normalise: Some(Normalise { together: true, ..spec.normalise.unwrap() }), ..spec.clone() }, Some(-4.0)).unwrap().1, -4.0);
    }

    #[test]
    fn the_limit_holds_the_true_peak_and_keeps_the_timing() {
        let mut audio = tone(0.5, 1.0);
        audio[48_000] = 1.5;
        let spec = RenderSpec { normalise: Some(Normalise { measure: Measure::Peak, target: 6.0, only_louder: false, together: false }), limit: Some(-1.0), ..Default::default() };
        finish(&mut audio, RATE, &spec, None).unwrap();
        assert_eq!(audio.len(), 96_000);
        let l = measure(&audio, RATE);
        assert!(l.true_peak <= -0.9, "{l:?}");
        let quiet = tone(0.5, 1.0);
        let mut copy = quiet.clone();
        limit(&mut copy, RATE, 0.0);
        assert!(copy.iter().zip(&quiet).skip(2000).take(1000).all(|(a, b)| (a - b).abs() < 1e-3), "nothing under the ceiling moves");
    }

    #[test]
    fn rate_mono_fades_and_dither_shape_the_file() {
        let mut audio: Vec<f32> = tone(0.5, 1.0).chunks(2).flat_map(|f| [f[0], 0.0]).collect();
        let spec = RenderSpec { rate: Some(44_100), mono: true, fade_in: 0.1, fade_out: 0.1, dither: true, format: RenderFormat::Wav16, ..Default::default() };
        let (rate, _) = finish(&mut audio, RATE, &spec, None).unwrap();
        assert_eq!(rate, 44_100);
        assert!((audio.len() as i64 / 2 - 44_100).abs() < 50, "{}", audio.len() / 2);
        assert!(audio.chunks(2).all(|f| f[0] == f[1]), "mono is the same both sides");
        assert!(audio[..20].iter().all(|s| s.abs() < 0.01) && audio[audio.len() - 20..].iter().all(|s| s.abs() < 0.01), "fades reach silence");
        let mid = &audio[44_100..44_200];
        assert!(mid.iter().any(|s| s.abs() > 0.2), "the middle stays");
        assert!(audio.iter().all(|v| (v * 32768.0 - (v * 32768.0).round()).abs() < 1e-3), "every sample lands on 16 bits");
        let (rate, _) = finish(&mut tone(0.1, 0.1), RATE, &RenderSpec { format: RenderFormat::Opus, rate: Some(96_000), ..Default::default() }, None).unwrap();
        assert_eq!(rate, 48_000, "Opus is 48 kHz whatever is asked");
    }
}
