//! What a capture plays through the gear and how what comes back is lined up with it: sweeps,
//! noise and playing across the levels a guitar or bass reaches, with a blip at the start to
//! find the delay by, and a stretch at the end held out to judge the model on. The playing is
//! recordings of a real instrument when given, else plucked strings made here. Gear patched
//! between an output and an input is checked for level and timed for its round trip first.

/// The signal played into the gear, mono, and where its parts sit.
#[derive(Clone)]
pub struct Signal {
    pub audio: Vec<f32>,
    /// The frames held out of training to judge the model by.
    pub validation: (usize, usize),
    /// Where the blip sits.
    pub blip: usize,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
}

fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

fn sweep(out: &mut Vec<f32>, rate: f32, secs: f32, level: f32) {
    let n = (secs * rate) as usize;
    let (f0, f1) = (20.0f32, 20_000.0f32.min(rate * 0.45));
    let k = (f1 / f0).ln();
    for i in 0..n {
        let t = i as f32 / rate;
        let phase = std::f32::consts::TAU * f0 * secs / k * ((t / secs * k).exp() - 1.0);
        let edge = (i.min(n - i) as f32 / (0.01 * rate)).min(1.0);
        out.push(level * edge * phase.sin());
    }
}

fn noise(out: &mut Vec<f32>, rate: f32, secs: f32, level: f32, rng: &mut Rng) {
    let n = (secs * rate) as usize;
    let mut b = [0.0f32; 3];
    for i in 0..n {
        let w = rng.next() * 2.0 - 1.0;
        b[0] = 0.997 * b[0] + 0.029 * w;
        b[1] = 0.985 * b[1] + 0.032 * w;
        b[2] = 0.950 * b[2] + 0.048 * w;
        let pink = (b[0] + b[1] + b[2] + 0.05 * w) * 2.2;
        let edge = (i.min(n - i) as f32 / (0.005 * rate)).min(1.0);
        out.push(level * edge * pink.clamp(-1.0, 1.0));
    }
}

fn silence(out: &mut Vec<f32>, rate: f32, secs: f32) {
    out.resize(out.len() + (secs * rate) as usize, 0.0);
}

struct Note {
    hz: f32,
    secs: f32,
    level: f32,
    mute: bool,
}

/// A plucked string by Karplus and Strong, added in at `at`.
fn pluck(out: &mut [f32], at: usize, rate: f32, Note { hz, secs, level, mute }: Note, rng: &mut Rng) {
    let period = (rate / hz).max(2.0) as usize;
    let mut line: Vec<f32> = (0..period).map(|_| rng.next() * 2.0 - 1.0).collect();
    let mean = line.iter().sum::<f32>() / period as f32;
    line.iter_mut().for_each(|v| *v -= mean);
    let damp = if mute { 0.94 } else { 0.996 };
    let n = (secs * rate) as usize;
    let mut prev = 0.0;
    for i in 0..n.min(out.len().saturating_sub(at)) {
        let k = i % period;
        let next = line[(k + 1) % period];
        let v = damp * 0.5 * (line[k] + next);
        line[k] = v;
        let tone = 0.6 * v + 0.4 * prev;
        prev = v;
        let release = ((n - i) as f32 / (0.02 * rate)).min(1.0);
        out[at + i] += level * tone * release;
    }
}

fn strings(out: &mut Vec<f32>, rate: f32, secs: f32, low: f32, rng: &mut Rng) {
    let start = out.len();
    let n = (secs * rate) as usize;
    out.resize(start + n, 0.0);
    let mut at = 0usize;
    while at < n {
        let notes = if rng.next() < 0.3 { 3 } else { 1 };
        let root = low * 2f32.powf((rng.between(0.0, 36.0)).round() / 12.0);
        let level = db(rng.between(-30.0, -2.0));
        let mute = rng.next() < 0.25;
        let len = if mute { rng.between(0.1, 0.3) } else { rng.between(0.4, 2.2) };
        for (j, step) in [0.0f32, 7.0, 12.0].into_iter().take(notes).enumerate() {
            let strum = (j as f32 * rng.between(0.005, 0.02) * rate) as usize;
            pluck(&mut out[start..], at + strum, rate, Note { hz: root * 2f32.powf(step / 12.0), secs: len, level: level / notes as f32 * 1.6, mute }, rng);
        }
        at += ((len * rng.between(0.5, 1.0)).max(0.08) * rate) as usize;
    }
    let peak = out[start..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 0.99 {
        out[start..].iter_mut().for_each(|v| *v *= 0.99 / peak);
    }
}

fn bursts(out: &mut Vec<f32>, rate: f32, rng: &mut Rng) {
    for hz in [82.0f32, 220.0, 660.0, 1500.0] {
        let n = (1.5 * rate) as usize;
        let phase0 = rng.next();
        for i in 0..n {
            let t = i as f32 / n as f32;
            let level = db(-40.0 + 40.0 * t);
            out.push(level * (std::f32::consts::TAU * (hz * i as f32 / rate + phase0)).sin());
        }
        silence(out, rate, 0.1);
    }
}

/// The capture signal at `rate`, about `secs` long, for pass `pass` of a capture. `low` is the
/// lowest string's pitch: 82 Hz for guitar, 41 Hz for bass. `di` is real playing at `rate`,
/// dry from the instrument: each pass plays its own stretch of it, wrapping round, and its end
/// is held out on every pass. Without it the playing is plucked strings, the same each pass.
/// Every pass is as long as the others, with its parts in the same places.
pub fn signal(rate: f32, secs: f32, low: f32, di: &[f32], pass: usize) -> Signal {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut out = Vec::with_capacity((secs * rate * 1.1) as usize);
    silence(&mut out, rate, 0.5);
    let blip = out.len();
    out.push(0.5);
    silence(&mut out, rate, 0.5);
    for level in [-36.0, -24.0, -12.0, -6.0, -1.0] {
        sweep(&mut out, rate, 3.0, db(level));
        silence(&mut out, rate, 0.15);
    }
    for level in [-42.0, -30.0, -18.0, -9.0, -3.0] {
        noise(&mut out, rate, 1.2, db(level), &mut rng);
        silence(&mut out, rate, 0.1);
    }
    bursts(&mut out, rate, &mut rng);
    let used = out.len() as f32 / rate;
    let left = (secs - used).max(20.0);
    let hold = ((di.len() as f32 * 0.2) as usize).clamp((5.0 * rate) as usize, (20.0 * rate) as usize).min(di.len() / 3);
    let (train, kept) = di.split_at(di.len() - hold);
    if train.is_empty() {
        strings(&mut out, rate, left * 0.85, low, &mut rng);
    } else {
        let n = (left * rate) as usize;
        out.extend(train.iter().cycle().skip(pass * n % train.len()).take(n));
    }
    silence(&mut out, rate, 0.2);
    let held = out.len();
    if train.is_empty() {
        strings(&mut out, rate, left * 0.15, low, &mut Rng(0xD1B5_4A32_D192_ED03));
    } else {
        out.extend_from_slice(kept);
    }
    silence(&mut out, rate, 0.5);
    Signal { validation: (held, out.len()), audio: out, blip }
}

/// How many frames `output` lags `input`, up to `most`: where the response to the blip at
/// `blip` first rises out of the quiet before it, as gear can't answer before it's played.
/// Correlation finds it when the response doesn't stand out. Also gives how loud the response
/// was when it stood out, 0 when it didn't, to trust the clearest of several.
pub fn lag(input: &[f32], output: &[f32], blip: usize, most: usize) -> (usize, f32) {
    let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let after = output.get(blip..(blip + most).min(output.len())).unwrap_or_default();
    let floor = peak(output.get(blip / 2..blip).unwrap_or_default());
    let top = peak(after);
    if top > floor * 4.0 && top > 1e-6 {
        let rise = (top * 0.05).max(floor * 2.0);
        if let Some(i) = after.iter().position(|v| v.abs() > rise) {
            return (i, top);
        }
    }
    let span = (blip + most * 4).min(input.len()).min(output.len().saturating_sub(most));
    let window = &input[..span];
    let energy = |d: usize| {
        let o = &output[d..d + span];
        let dot: f32 = window.iter().zip(o).map(|(a, b)| a * b).sum();
        let norm: f32 = o.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        (dot / norm).abs()
    };
    ((0..=most.min(output.len().saturating_sub(span))).max_by(|&a, &b| energy(a).total_cmp(&energy(b))).unwrap_or(0), 0.0)
}

/// A peak at or past this, in dBFS, is taken to have clipped on the way back.
pub const CLIP_DB: f32 = -0.5;
/// A return quieter than this, in dBFS at its peak, is too low to capture well.
pub const LOW_DB: f32 = -30.0;
/// A return quieter than this is nothing at all: a channel or cable that isn't patched.
pub const SILENT_DB: f32 = -66.0;

/// What a level check made of the test tone that came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Silent,
    Low,
    Good,
    Clipping,
}

impl Verdict {
    /// What to do about it, for the person patching the gear.
    pub fn advice(self) -> &'static str {
        match self {
            Verdict::Silent => "nothing came back: check the output and input channels and the cables, and that the gear is on",
            Verdict::Low => "the return is low: turn up the gear's output or the interface's input gain, or the level sent",
            Verdict::Good => "the level is good",
            Verdict::Clipping => "the return clips: turn down the interface's input gain, the gear's output or the level sent",
        }
    }
}

/// The level of a test tone that came back through gear: its peak and RMS in dBFS, and what
/// that means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub peak_db: f32,
    pub rms_db: f32,
    pub verdict: Verdict,
}

fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-10).log10()
}

/// A second of 1 kHz sine at `level_db` peak, faded in and out, between short silences: what
/// a level check plays. As loud as the capture signal gets, so it shows what the capture will.
pub fn test_tone(rate: f32, level_db: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity((1.4 * rate) as usize);
    silence(&mut out, rate, 0.2);
    let n = rate as usize;
    let fade = (0.02 * rate) as usize;
    for i in 0..n {
        let edge = (i.min(n - i) as f32 / fade as f32).min(1.0);
        out.push(db(level_db) * edge * (std::f32::consts::TAU * 1000.0 * i as f32 / rate).sin());
    }
    silence(&mut out, rate, 0.2);
    out
}

/// How the tone `test_tone` played came back in `back`.
pub fn level(back: &[f32]) -> Level {
    let peak = back.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let loudest = back.chunks(256).map(|c| c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).fold(0.0f32, f32::max);
    let (peak_db, rms_db) = (to_db(peak), to_db(loudest.sqrt()));
    let verdict = match peak_db {
        p if p >= CLIP_DB => Verdict::Clipping,
        p if p < SILENT_DB => Verdict::Silent,
        p if p < LOW_DB => Verdict::Low,
        _ => Verdict::Good,
    };
    Level { peak_db, rms_db, verdict }
}

/// What measures the round trip: a quarter second of silence, then half a second of sweep
/// from 50 Hz to 10 kHz, then silence for it to come back in. Its sharp autocorrelation pins
/// the delay to a frame even through gear that colours it.
pub fn ping(rate: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(rate as usize);
    silence(&mut out, rate, 0.25);
    let n = (0.5 * rate) as usize;
    let (f0, f1, secs) = (50.0f32, 10_000.0f32.min(rate * 0.45), 0.5f32);
    let k = (f1 / f0).ln();
    for i in 0..n {
        let t = i as f32 / rate;
        let phase = std::f32::consts::TAU * f0 * secs / k * ((t / secs * k).exp() - 1.0);
        let edge = (i.min(n - i) as f32 / (0.005 * rate)).min(1.0);
        out.push(0.25 * edge * phase.sin());
    }
    silence(&mut out, rate, 0.25);
    out
}

/// The lag in `lags` at which `back` best matches `sent`, by cross correlation, and how well:
/// the correlation there over the two signals' energies, near 1 when `back` is `sent` delayed
/// and only scaled. Polarity is ignored, as some gear turns it over.
pub fn correlate(sent: &[f32], back: &[f32], lags: std::ops::Range<usize>) -> (usize, f32) {
    use rustfft::FftPlanner;
    use rustfft::num_complex::Complex32 as C;
    let n = (sent.len() + back.len()).next_power_of_two();
    let mut planner = FftPlanner::new();
    let (fwd, inv) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let spread = |s: &[f32]| {
        let mut v = vec![C::default(); n];
        v.iter_mut().zip(s).for_each(|(c, &x)| c.re = x);
        fwd.process(&mut v);
        v
    };
    let (a, mut b) = (spread(sent), spread(back));
    b.iter_mut().zip(&a).for_each(|(b, a)| *b *= a.conj());
    inv.process(&mut b);
    let top = lags.end.min(back.len());
    let best = (lags.start..top.max(lags.start + 1)).max_by(|&x, &y| b[x % n].re.abs().total_cmp(&b[y % n].re.abs())).unwrap_or(0);
    let energy = |s: &[f32]| s.iter().map(|v| (v * v) as f64).sum::<f64>();
    let held = back.get(best..(best + sent.len()).min(back.len())).unwrap_or_default();
    let norm = (energy(sent) * energy(held)).sqrt().max(1e-30);
    (best, (b[best % n].re.abs() as f64 / n as f64 / norm) as f32)
}

/// The round trip through gear patched between an output and an input: how many frames
/// `back` lags `sent` (from `ping`), up to `most`, with how sure the match is.
pub fn round_trip(sent: &[f32], back: &[f32], most: usize) -> (usize, f32) {
    correlate(sent, back, 0..most + 1)
}

/// `back` lined up with what was sent, `len` frames of it from `lag` frames in, kept late by
/// `margin` frames as a model can learn a short delay but not answer before it's played.
pub fn line_up(back: &[f32], lag: usize, margin: usize, len: usize) -> Vec<f32> {
    let from = lag.saturating_sub(margin);
    let lead = margin.saturating_sub(lag);
    let mut out = vec![0.0; lead];
    out.extend(back.iter().skip(from).take(len - lead.min(len)));
    out.resize(len, 0.0);
    out
}

/// The lag of a capture's recording, near the round trip `expected` measured just before:
/// the opening of `signal` (its blip and sweeps) matched within `window` frames either side,
/// as the devices' clocks can slip a little between takes. Keeps `expected` when the match
/// isn't clear.
pub fn refine(signal: &Signal, back: &[f32], expected: usize, window: usize, rate: f32) -> usize {
    let head = &signal.audio[..(signal.blip + (8.0 * rate) as usize).min(signal.audio.len())];
    let back = &back[..(expected + window + head.len()).min(back.len())];
    let (lag, sure) = correlate(head, back, expected.saturating_sub(window)..expected + window + 1);
    if sure > 0.3 { lag } else { expected }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signal_reaches_full_level_holds_out_its_end_and_finds_a_delay() {
        let s = signal(48_000.0, 40.0, 82.0, &[], 0);
        let peak = s.audio.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((0.8..=1.0).contains(&peak), "{peak}");
        assert!(s.audio.len() as f32 / 48_000.0 > 35.0);
        assert!(s.validation.1 == s.audio.len() && s.validation.0 > s.audio.len() / 2);
        let delayed: Vec<f32> = std::iter::repeat_n(0.0, 37).chain(s.audio.iter().map(|v| (2.0 * v).tanh() * 0.7)).collect();
        assert_eq!(lag(&s.audio, &delayed, s.blip, 2_000).0, 37);
    }

    #[test]
    fn playing_given_takes_a_new_stretch_each_pass_and_holds_out_the_same_end() {
        let di: Vec<f32> = (0..48_000 * 60).map(|i| (i as f32 * 0.01).sin() * 0.3 * (1.0 + (i / 48_000) as f32 * 0.01)).collect();
        let (a, b) = (signal(48_000.0, 60.0, 82.0, &di, 0), signal(48_000.0, 60.0, 82.0, &di, 1));
        assert_eq!(a.audio.len(), b.audio.len());
        assert_eq!((a.validation, a.blip), (b.validation, b.blip));
        let (held, end) = a.validation;
        assert_eq!(a.audio[held..end], b.audio[held..end], "the same playing is held out on every pass");
        assert_eq!(a.audio[held..held + 1000], di[di.len() - 12 * 48_000..][..1000], "the end of the playing is held out");
        let play = held - (0.2 * 48_000.0) as usize - 1000..held - (0.2 * 48_000.0) as usize;
        assert_ne!(a.audio[play.clone()], b.audio[play], "each pass plays its own stretch");
    }

    /// Gear on a loop: a drive and a gentle low pass, a delay, a little noise, and the
    /// interface's input clipping at full scale.
    fn gear(x: &[f32], gain: f32, delay: usize) -> Vec<f32> {
        let mut seed = 7u32;
        let mut low = 0.0f32;
        std::iter::repeat_n(0.0, delay)
            .chain(x.iter().map(|&v| {
                low += 0.7 * ((4.0 * v).tanh() * 0.6 * gain - low);
                low
            }))
            .map(|v| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (v + 1e-4 * ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5)).clamp(-1.0, 1.0)
            })
            .collect()
    }

    #[test]
    fn a_level_check_tells_clipping_and_quiet_returns_from_good_ones() {
        let tone = test_tone(48_000.0, -1.0);
        let verdict = |gain: f32| level(&gear(&tone, gain, 300)).verdict;
        assert_eq!(verdict(0.0), Verdict::Silent);
        assert_eq!(verdict(0.01), Verdict::Low);
        assert_eq!(verdict(0.8), Verdict::Good);
        assert_eq!(verdict(2.0), Verdict::Clipping);
        let l = level(&gear(&tone, 0.8, 300));
        assert!(l.rms_db < l.peak_db && l.peak_db > -10.0, "{l:?}");
    }

    #[test]
    fn the_round_trip_is_found_to_the_frame_and_the_capture_lined_up_by_it() {
        let rate = 48_000.0;
        let sent = ping(rate);
        for delay in [0, 1, 517, 4_093] {
            let (lag, sure) = round_trip(&sent, &gear(&sent, 0.8, delay), 9_600);
            assert!(lag.abs_diff(delay) <= 1 && sure > 0.5, "{delay}: {lag} ({sure})");
        }
        let signal = signal(rate, 30.0, 82.0, &[], 0);
        let rt = round_trip(&sent, &gear(&sent, 0.8, 1_234), 9_600).0;
        let back = gear(&signal.audio, 0.8, 1_234 + 40);
        let lag = refine(&signal, &back, rt, 256, rate);
        assert!(lag.abs_diff(1_274) <= 1, "a slip between takes is followed: {lag}");
        let margin = 16;
        let lined = line_up(&back, lag, margin, signal.audio.len());
        let clean = gear(&signal.audio, 0.8, margin);
        let n = signal.audio.len();
        let err: f32 = lined.iter().zip(&clean).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / clean.iter().map(|v| v * v).sum::<f32>();
        assert!(err < 1e-3, "lined up with the gear's own answer, kept late by the margin: {err}");
        assert_eq!(lined.len(), n);
        assert_eq!(refine(&signal, &vec![0.0; back.len()], rt, 256, rate), rt, "no clear match keeps the measured round trip");
    }

}
