//! What a render does to its mix before it's written: the rate and channels, fades, a level,
//! a brickwall limit and dither, and the levels of the result.

use crate::analyzer::Loudness;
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
    /// Stereo frames with either channel beyond full scale before encoding.
    pub overs: usize,
    /// Approximate bass, mid and treble RMS in dBFS, split at 250 Hz and 4 kHz.
    pub bands: [f32; 3],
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
    let mut overs = 0;
    let mut energy = [0.0f64; 3];
    let mut low = [[0.0f64; 2]; 2];
    let [a, b] = [250.0, 4000.0].map(|hz| 1.0 - (-std::f64::consts::TAU * hz / rate.max(1) as f64).exp());
    for &[l, r] in frames {
        peak = peak.max(l.abs()).max(r.abs());
        overs += usize::from(l.abs().max(r.abs()) > 1.0);
        for (x, [bass, body]) in [l as f64, r as f64].into_iter().zip(&mut low) {
            *bass += a * (x - *bass);
            *body += b * (x - *body);
            energy[0] += *bass * *bass;
            energy[1] += (*body - *bass).powi(2);
            energy[2] += (x - *body).powi(2);
        }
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
        overs,
        bands: energy.map(|e| db((e / (frames.len().max(1)*2) as f64).sqrt())),
        peak: db(peak as f64),
        true_peak: db(true_peak.max(peak) as f64),
        lufs,
        short_term: if short_term.is_finite() { short_term } else { momentary.max(lufs) },
        momentary: if momentary.is_finite() { momentary } else { lufs },
        rms: db((sum / (frames.len().max(1) * 2) as f64).sqrt()),
    }
}

/// What finishing did to a file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaped {
    /// The rate it's now at.
    pub rate: u32,
    /// The gain normalizing gave, in dB.
    pub gain: f32,
    /// Seconds later than its span's start that it now starts: what trimming cut from the
    /// front, less the silence padded there (negative when padding outweighs it).
    pub shift: f64,
}

/// Bring the interleaved stereo `audio`, rendered at `rate`, to what `spec` asks: silence
/// trimmed and padded, its rate and channels, fades, level and limit. Dither waits for the
/// format each file is written in ([`dither_channels`]). `together` is the gain in dB an
/// earlier file of the same render took, for normalizing files alike.
pub fn finish(audio: &mut Vec<f32>, rate: u32, spec: &RenderSpec, together: Option<f32>) -> Result<Shaped, String> {
    let shift = trim_and_pad(audio, 2, rate, spec);
    let to = spec.format.rate_for(spec.rate.unwrap_or(rate));
    if to != rate {
        *audio = daw_media::resample_stereo_with(audio, rate, to, spec.resample).map_err(|e| e.to_string())?;
    }
    let rate = to;
    if spec.mono {
        daw_dsp::mono(audio);
    }
    fade(audio, rate, spec.fade_in, spec.fade_out);
    let mut gain = 0.0;
    if let Some(n) = spec.normalize {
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
    Ok(Shaped { rate, gain, shift })
}

/// Cut what's under `spec`'s thresholds from the ends of `audio` (interleaved with `channels`
/// at `rate`), keeping at least one frame, then pad it with the silence it asks for. Returns
/// the seconds its start moved later by.
pub fn trim_and_pad(audio: &mut Vec<f32>, channels: usize, rate: u32, spec: &RenderSpec) -> f64 {
    let channels = channels.max(1);
    let loud = |db: f32| daw_core::mix::db_to_gain(db).max(1e-9);
    let frames = audio.len() / channels;
    let heard = |f: &[f32], at: f32| f.iter().any(|s| s.abs() > at);
    let first = spec.trim_start.map_or(0, |db| audio.chunks_exact(channels).position(|f| heard(f, loud(db))).unwrap_or(frames.saturating_sub(1)));
    let last = spec.trim_end.map_or(frames, |db| audio.chunks_exact(channels).rposition(|f| heard(f, loud(db))).map_or(first + 1, |k| k + 1).max(first + 1)).min(frames);
    if last < frames {
        audio.truncate(last * channels);
    }
    if first > 0 {
        audio.drain(..first * channels);
    }
    let pad = |secs: f64| (secs.max(0.0) * rate as f64).round() as usize * channels;
    let (before, after) = (pad(spec.pad_start), pad(spec.pad_end));
    if before > 0 {
        audio.splice(0..0, std::iter::repeat_n(0.0, before));
    }
    audio.extend(std::iter::repeat_n(0.0, after));
    (first as f64 - (before / channels) as f64) / rate as f64
}

/// [`finish`] for `audio` interleaved with `channels` channels, an even count: trimmed as one,
/// then each pair through it on its own, normalized by one gain from every pair's lefts and
/// rights summed.
pub fn finish_wide(audio: &mut Vec<f32>, channels: usize, rate: u32, spec: &RenderSpec, together: Option<f32>) -> Result<Shaped, String> {
    if channels <= 2 {
        return finish(audio, rate, spec, together);
    }
    let shift = trim_and_pad(audio, channels, rate, spec);
    let pairs = channels / 2;
    let mut each: Vec<Vec<f32>> = (0..pairs).map(|p| audio.chunks_exact(channels).flat_map(|f| [f[2 * p], f[2 * p + 1]]).collect()).collect();
    let gain = match spec.normalize {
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
    let spec = RenderSpec { mono: false, trim_start: None, trim_end: None, pad_start: 0.0, pad_end: 0.0, normalize: spec.normalize.map(|n| daw_core::render::Normalize { together: true, ..n }), ..spec.clone() };
    let mut out = Shaped { rate, gain: 0.0, shift };
    for p in &mut each {
        out = Shaped { shift, ..finish(p, rate, &spec, gain)? };
    }
    let frames = each[0].len() / 2;
    audio.clear();
    audio.extend((0..frames).flat_map(|i| each.iter().flat_map(move |p| [p[2 * i], p[2 * i + 1]])));
    Ok(out)
}

/// `audio` (interleaved with `channels`) as `spec`'s format writes it: dithered to its bits
/// when asked, otherwise as it is.
pub fn for_format<'a>(audio: &'a [f32], channels: usize, spec: &RenderSpec) -> std::borrow::Cow<'a, [f32]> {
    match (spec.dither, spec.format.bits()) {
        (true, Some(bits)) => {
            let mut out = audio.to_vec();
            dither_channels(&mut out, channels, bits, spec.shaping);
            out.into()
        }
        _ => audio.into(),
    }
}

/// Round interleaved `audio` with `channels` channels to `bits` with triangular dither, its
/// noise shaped by `shaping`.
pub fn dither_channels(audio: &mut [f32], channels: usize, bits: u8, shaping: Shaping) {
    let channels = channels.max(1);
    let mut d: Vec<daw_dsp::Ditherer> = (0..channels.div_ceil(2)).map(|_| daw_dsp::Ditherer::new(bits as u32, shaping)).collect();
    for f in audio.chunks_exact_mut(channels) {
        for (c, s) in f.iter_mut().enumerate() {
            *s = d[c / 2].tick(c % 2, *s);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::render::{Normalize, RenderFormat};

    const RATE: u32 = 48_000;

    fn tone(amp: f32, secs: f32) -> Vec<f32> {
        (0..(RATE as f32 * secs) as usize).flat_map(|i| {
            let v = (i as f32 * std::f32::consts::TAU * 997.0 / RATE as f32).sin() * amp;
            [v, v]
        }).collect()
    }

    #[test]
    fn render_checks_count_frames_and_separate_tonal_ranges() {
        assert_eq!(measure(&[1.1, -1.2, 0.0, -1.1, 1.0, 1.0], 48000).overs, 2);
        for (k, hz) in [60.0, 1000.0, 14000.0].into_iter().enumerate() {
            let audio: Vec<_> = (0..48000).flat_map(|i| [(i as f32 * hz * std::f32::consts::TAU / 48000.0).sin(); 2]).collect();
            let bands = measure(&audio, 48000).bands;
            assert!(bands.iter().all(|v| *v <= bands[k]), "{bands:?}");
        }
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
    fn each_measure_normalizes_to_its_target() {
        for measure in Measure::ALL {
            let mut audio = tone(0.1, 4.0);
            let spec = RenderSpec { normalize: Some(Normalize { measure, target: -14.0, only_louder: false, together: false }), ..Default::default() };
            finish(&mut audio, RATE, &spec, None).unwrap();
            let got = super::measure(&audio, RATE).of(measure);
            assert!((got + 14.0).abs() < 0.1, "{measure:?} reads {got}");
        }
        let mut quiet = tone(0.1, 1.0);
        let spec = RenderSpec { normalize: Some(Normalize { measure: Measure::Peak, target: -1.0, only_louder: true, together: false }), ..Default::default() };
        assert_eq!(finish(&mut quiet, RATE, &spec, None).unwrap().gain, 0.0, "only louder leaves a quiet file alone");
        assert_eq!(finish(&mut quiet, RATE, &RenderSpec { normalize: Some(Normalize { together: true, ..spec.normalize.unwrap() }), ..spec.clone() }, Some(-4.0)).unwrap().gain, -4.0);
    }

    #[test]
    fn the_limit_holds_the_true_peak_and_keeps_the_timing() {
        let mut audio = tone(0.5, 1.0);
        audio[48_000] = 1.5;
        let spec = RenderSpec { normalize: Some(Normalize { measure: Measure::Peak, target: 6.0, only_louder: false, together: false }), limit: Some(-1.0), ..Default::default() };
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
        let rate = finish(&mut audio, RATE, &spec, None).unwrap().rate;
        assert_eq!(rate, 44_100);
        assert!((audio.len() as i64 / 2 - 44_100).abs() < 50, "{}", audio.len() / 2);
        assert!(audio.chunks(2).all(|f| f[0] == f[1]), "mono is the same both sides");
        let audio = for_format(&audio, 2, &spec).into_owned();
        assert!(audio[..20].iter().all(|s| s.abs() < 0.01) && audio[audio.len() - 20..].iter().all(|s| s.abs() < 0.01), "fades reach silence");
        let mid = &audio[44_100..44_200];
        assert!(mid.iter().any(|s| s.abs() > 0.2), "the middle stays");
        assert!(audio.iter().all(|v| (v * 32768.0 - (v * 32768.0).round()).abs() < 1e-3), "every sample lands on 16 bits");
        let rate = finish(&mut tone(0.1, 0.1), RATE, &RenderSpec { format: RenderFormat::Opus, rate: Some(96_000), ..Default::default() }, None).unwrap().rate;
        assert_eq!(rate, 48_000, "Opus is 48 kHz whatever is asked");
    }

    #[test]
    fn silence_is_trimmed_to_each_threshold_and_padded() {
        let mut audio = vec![0.0f32; 2 * 4800];
        audio.extend((0..4800).flat_map(|i| {
            let v = 0.002 + 0.5 * (i as f32 / 4800.0);
            [v, -v]
        }));
        audio.extend(vec![0.0005f32; 2 * 9600]);
        let spec = RenderSpec { trim_start: Some(-60.0), trim_end: Some(-60.0), ..Default::default() };
        let mut cut = audio.clone();
        let shift = trim_and_pad(&mut cut, 2, RATE, &spec);
        assert!((shift - 0.1).abs() < 1e-9, "a tenth of a second of silence went from the front: {shift}");
        assert_eq!(cut.len(), 2 * 4800, "the quiet tail under -60 dBFS went too");
        let spec = RenderSpec { trim_start: Some(-20.0), trim_end: None, pad_start: 0.05, pad_end: 0.25, ..Default::default() };
        let mut cut = audio.clone();
        let shift = trim_and_pad(&mut cut, 2, RATE, &spec);
        let loud = (0..4800).position(|i| 0.002 + 0.5 * (i as f32 / 4800.0) > 0.1).unwrap();
        assert!((shift - (4800 + loud) as f64 / 48_000.0 + 0.05).abs() < 1e-9, "{shift}");
        assert!(cut[..2400 * 2].iter().all(|s| *s == 0.0) && cut[2400 * 2].abs() > 0.1, "padded with silence before the first loud frame");
        assert_eq!(cut.len(), audio.len() - (4800 + loud) * 2 + 2 * (2400 + 12_000));
        let mut silent = vec![0.0f32; 200];
        trim_and_pad(&mut silent, 2, RATE, &RenderSpec { trim_start: Some(-90.0), trim_end: Some(-90.0), ..Default::default() });
        assert_eq!(silent.len(), 2, "all silence keeps a frame");
    }

    #[test]
    fn best_export_rejects_aliases_and_preserves_passband_and_alignment() {
        let convert = |audio: &[f32]| daw_media::resample_stereo_with(audio, 96000, 48000, Default::default()).unwrap();
        let tone = |i: usize, hz: f64| (std::f64::consts::TAU * hz * i as f64 / 96000.0).sin() as f32;
        let audio: Vec<_> = (0..96001).flat_map(|i| [tone(i, 18000.0), tone(i, 30000.0)]).collect();
        let out = convert(&audio);
        assert_eq!(out.len(), 48001 * 2);
        for i in 2048..46000 {
            assert!((out[2 * i] - tone(i * 2, 18000.0)).abs() < 1e-6);
            assert!(out[2 * i + 1].abs() < 1e-6);
        }
        let mut short = vec![0.0; 130];
        short[64] = 1.0;
        let impulse = convert(&short);
        assert_eq!(impulse.len(), 66);
        assert_eq!(impulse.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0, 32);
    }

    #[test]
    fn each_resample_mode_keeps_a_tone_and_its_length() {
        use daw_core::render::Resample;
        for mode in Resample::ALL {
            let audio = tone(0.5, 1.0);
            let out = daw_media::resample_stereo_with(&audio, RATE, 44_100, mode).unwrap();
            assert!((out.len() as i64 / 2 - 44_100).abs() < 64, "{mode:?}: {}", out.len() / 2);
            let mid = &out[20_000..60_000];
            let rms = (mid.iter().map(|s| s * s).sum::<f32>() / mid.len() as f32).sqrt();
            assert!((rms - 0.5 / std::f32::consts::SQRT_2).abs() < 0.03, "{mode:?} keeps the level: {rms}");
        }
    }
}
