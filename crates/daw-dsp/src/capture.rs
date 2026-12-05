//! What a capture plays through the gear and how what comes back is lined up with it: sweeps,
//! noise and playing across the levels a guitar or bass reaches, with a blip at the start to
//! find the delay by, and a stretch at the end held out to judge the model on. The playing is
//! recordings of a real instrument when given, else plucked strings made here.

/// The signal played into the gear, mono, and where its parts sit.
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
}
