//! The reverb: early reflections and a diffused feedback delay network of eight lines, each
//! line's loss set per frequency so the tail decays as the decay EQ asks, then an EQ.

use crate::biquad::{BandFilter, Biquad, Shape};
use daw_core::fx::{DECAY_BANDS, DecayBand, DecayShape, EqBand, FilterShape, POST_BANDS, PostBand, Reverb, ReverbStyle};
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

const LINES: usize = 8;
const BASE_MS: [f32; LINES] = [29.7, 37.1, 41.1, 43.7, 53.0, 59.9, 67.7, 73.1];
const LARGEST: f32 = 2.2;
const DEPTH_MS: f32 = 3.0;
const EARLY_MS: [f32; 10] = [7.0, 11.0, 17.0, 23.0, 31.0, 37.0, 43.0, 53.0, 61.0, 73.0];
const DIFFUSE_MS: [f32; 6] = [4.7, 3.6, 12.7, 9.3, 15.1, 7.7];
const PRE_SECS: f32 = 0.5;
const GATE_FLOOR: f32 = 0.003;
/// Filters per line: the style's and brightness's high shelf, then the decay bands.
const LOSSES: usize = DECAY_BANDS + 1;

/// How big the room is for a decay time: line lengths scale with this.
fn size(space: f32) -> f32 {
    (space / 2.0).powf(0.35).clamp(0.4, LARGEST)
}

/// The style's own high shelf on the decay: where it starts and how much shorter the highs ring.
fn damping(style: ReverbStyle) -> (f32, f32) {
    match style {
        ReverbStyle::Modern => (3500.0, 0.55),
        ReverbStyle::Vintage => (2500.0, 0.4),
        ReverbStyle::Plate => (5000.0, 0.8),
    }
}

/// The loss filters for a line of `len` samples: a scalar gain and up to [`LOSSES`] sections.
fn losses(r: &Reverb, len: f32, rate: f32, out: &mut [Biquad; LOSSES]) -> (f32, usize) {
    let a0 = -60.0 * len / (rate * r.decay_secs());
    let (shelf, ratio) = damping(r.style);
    let ratio = (ratio * (1.2 * r.brightness).exp2()).clamp(0.1, 4.0);
    let mut n = 0;
    out[n].set(Shape::HighShelf, shelf, FRAC_1_SQRT_2, a0 * (1.0 / ratio - 1.0), rate);
    n += 1;
    for b in r.decay.iter().filter(|b| b.used && b.on) {
        let gain = a0 * (1.0 / b.ratio.clamp(0.25, 4.0) - 1.0);
        let shape = match b.shape {
            DecayShape::Bell => Shape::Bell,
            DecayShape::LowShelf => Shape::LowShelf,
            DecayShape::HighShelf => Shape::HighShelf,
            DecayShape::Notch => Shape::Notch,
        };
        out[n].set(shape, b.freq, b.q.max(0.1), gain, rate);
        n += 1;
    }
    (10f32.powf(a0 / 20.0), n)
}

/// The tail's decay time in seconds at each of `freqs`, as the lines will make it.
pub fn reverb_decay_curve(r: &Reverb, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let len = BASE_MS.iter().sum::<f32>() / LINES as f32 * 0.001 * rate * size(r.space);
    let mut filters = [Biquad::default(); LOSSES];
    let (g, n) = losses(r, len, rate, &mut filters);
    let a0 = 20.0 * g.log10();
    freqs
        .iter()
        .map(|&f| {
            let db = a0 + filters[..n].iter().map(|b| b.magnitude_db(f, rate)).sum::<f32>();
            if db >= -1e-4 { 40.0 } else { (-60.0 * len / (rate * db)).min(40.0) }
        })
        .collect()
}

fn post_band(b: &PostBand) -> EqBand {
    EqBand { used: true, on: true, shape: b.shape, freq: b.freq, gain_db: b.gain_db, q: b.q, slope: if matches!(b.shape, FilterShape::LowCut | FilterShape::HighCut) { b.slope } else { 12 }, placement: b.placement, ..EqBand::default() }
}

/// The post EQ's response in dB at each of `freqs`, auto gain included.
pub fn reverb_post_response(r: &Reverb, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut sum = vec![if r.auto_gain { -auto_gain_db(r, rate) } else { 0.0 }; freqs.len()];
    for b in r.post.iter().filter(|b| b.used && b.on) {
        let mut f = BandFilter::default();
        f.configure(&post_band(b), rate);
        for (s, &x) in sum.iter_mut().zip(freqs) {
            *s += f.magnitude_db(x, rate);
        }
    }
    sum
}

/// The post EQ's average change in level over the audible range, in dB.
fn auto_gain_db(r: &Reverb, rate: f32) -> f32 {
    let freqs: Vec<f32> = (0..32).map(|k| 40.0 * (16_000.0f32 / 40.0).powf(k as f32 / 31.0)).collect();
    let mut sum = 0.0;
    for b in r.post.iter().filter(|b| b.used && b.on) {
        let mut f = BandFilter::default();
        f.configure(&post_band(b), rate);
        sum += freqs.iter().map(|&x| f.magnitude_db(x, rate).max(-24.0)).sum::<f32>() / freqs.len() as f32;
    }
    sum
}

struct Line {
    buf: Vec<f32>,
    at: usize,
    len: f32,
    target: f32,
    phase: f32,
    step: f32,
    loss: [Biquad; LOSSES],
    count: usize,
    gain: f32,
}

impl Line {
    fn read(&self, depth: f32) -> f32 {
        let n = self.buf.len();
        let d = (self.len + depth * (self.phase * TAU).sin()).clamp(1.0, (n - 2) as f32);
        let pos = self.at as f32 - d + n as f32;
        let i = pos.floor();
        let t = pos - i;
        let i = i as usize;
        let a = self.buf[i % n];
        let b = self.buf[(i + 1) % n];
        a + (b - a) * t
    }
}

struct Diffuser {
    buf: Vec<f32>,
    at: usize,
}

impl Diffuser {
    fn tick(&mut self, x: f32, g: f32) -> f32 {
        let held = self.buf[self.at];
        let v = x + g * held;
        self.buf[self.at] = v;
        self.at = (self.at + 1) % self.buf.len();
        held - g * v
    }
}

pub struct ReverbFx {
    lines: [Line; LINES],
    pre: Vec<[f32; 2]>,
    pre_at: usize,
    pre_len: usize,
    early: [(usize, f32, [f32; 2]); 10],
    early_gain: f32,
    diffusers: [[Diffuser; 6]; 2],
    diffusing: usize,
    diffusion: f32,
    depth: f32,
    post: [BandFilter; POST_BANDS],
    posts: usize,
    makeup: f32,
    late_gain: f32,
    env: f32,
    gate_env: f32,
    gate: f32,
    quiet: usize,
    hold: usize,
    r: Reverb,
    rate: f32,
    started: bool,
}

impl ReverbFx {
    pub fn new(rate: f32) -> ReverbFx {
        let line = |k: usize| Line {
            buf: vec![0.0; ((BASE_MS[k] * LARGEST + DEPTH_MS * 2.0) * 0.001 * rate) as usize + 4],
            at: 0,
            len: 1.0,
            target: 1.0,
            phase: k as f32 / LINES as f32,
            step: 0.0,
            loss: [Biquad::default(); LOSSES],
            count: 0,
            gain: 0.0,
        };
        let diffusers = |c: usize| DIFFUSE_MS.map(|ms| Diffuser { buf: vec![0.0; ((ms * (1.0 + 0.07 * c as f32)) * 0.001 * rate) as usize + 1], at: 0 });
        ReverbFx {
            lines: std::array::from_fn(line),
            pre: vec![[0.0; 2]; ((PRE_SECS + 0.2) * rate) as usize + 4],
            pre_at: 0,
            pre_len: 0,
            early: [(0, 0.0, [0.0; 2]); 10],
            early_gain: 0.0,
            diffusers: [diffusers(0), diffusers(1)],
            diffusing: 4,
            diffusion: 0.6,
            depth: 0.0,
            post: [BandFilter::default(); POST_BANDS],
            posts: 0,
            makeup: 1.0,
            late_gain: 1.0,
            env: 0.0,
            gate_env: 0.0,
            gate: 1.0,
            quiet: 0,
            hold: 0,
            r: Reverb::default(),
            rate,
            started: false,
        }
    }

    pub fn configure(&mut self, r: &Reverb, rate: f32, bpm: f32) {
        self.r = *r;
        let sz = size(r.space);
        let speed = match r.style {
            ReverbStyle::Vintage => 1.2,
            ReverbStyle::Modern => 0.5,
            ReverbStyle::Plate => 0.3,
        };
        self.depth = r.character * speed * 0.001 * rate;
        for (k, line) in self.lines.iter_mut().enumerate() {
            line.target = BASE_MS[k] * sz * 0.001 * rate;
            if !self.started {
                line.len = line.target;
            }
            line.step = (0.25 + 0.12 * k as f32) * (0.4 + r.character) / rate;
            let (g, n) = losses(r, line.target, rate, &mut line.loss);
            line.gain = g;
            line.count = n;
        }
        self.started = true;
        let distance_ms = 30.0 * r.distance;
        self.pre_len = ((r.predelay_secs(bpm) * rate) as usize).min(self.pre.len() - 1);
        for (k, e) in self.early.iter_mut().enumerate() {
            let ms = EARLY_MS[k] * sz.min(1.6) + distance_ms;
            let pan = if k % 2 == 0 { -0.7 } else { 0.7 } * (1.0 - k as f32 / 14.0);
            let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            e.0 = ((ms * 0.001 * rate) as usize).min(self.pre.len() - self.pre_len - 2);
            e.1 = 0.8f32.powi(k as i32);
            e.2 = [a.cos(), a.sin()];
        }
        let plate = r.style == ReverbStyle::Plate;
        self.early_gain = if plate { 0.0 } else { 0.35 * (0.3 + 0.7 * r.thickness) * (1.0 - 0.8 * r.distance) };
        self.late_gain = 0.25 * (0.6 + 0.4 * r.distance);
        self.diffusing = match r.style {
            ReverbStyle::Modern => 4,
            ReverbStyle::Vintage => 2,
            ReverbStyle::Plate => 6,
        };
        self.diffusion = 0.45 + 0.3 * r.thickness;
        self.posts = 0;
        for b in r.post.iter().filter(|b| b.used && b.on) {
            self.post[self.posts].configure(&post_band(b), rate);
            self.posts += 1;
        }
        self.makeup = if r.auto_gain { 10f32.powf(-auto_gain_db(r, rate) / 20.0) } else { 1.0 };
        self.hold = (r.gate_secs(bpm) * rate) as usize;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let r = self.r;
        let n = self.pre.len();
        let (attack, release) = ((-1.0 / (0.01 * self.rate)).exp(), (-1.0 / (0.2 * self.rate)).exp());
        let (open, close) = (1.0 - (-1.0 / (0.005 * self.rate)).exp(), 1.0 - (-1.0 / (0.06 * self.rate)).exp());
        let glide = 1.0 - (-1.0 / (0.2 * self.rate)).exp();
        let quick = (-1.0 / (0.02 * self.rate)).exp();
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0], frame[1]];
            let input = if r.freeze { [0.0; 2] } else { x };
            self.pre[self.pre_at] = input;
            let at = |back: usize| self.pre[(self.pre_at + n - back) % n];
            let delayed = at(self.pre_len);
            let mut early = [0.0f32; 2];
            if self.early_gain > 0.0 {
                for &(t, g, pan) in &self.early {
                    let s = at(self.pre_len + t);
                    let mono = 0.5 * (s[0] + s[1]);
                    early[0] += mono * g * pan[0];
                    early[1] += mono * g * pan[1];
                }
            }
            self.pre_at = (self.pre_at + 1) % n;
            let mut diffused = delayed;
            for (c, d) in diffused.iter_mut().enumerate() {
                for ap in self.diffusers[c][..self.diffusing].iter_mut() {
                    *d = ap.tick(*d, self.diffusion);
                }
            }
            let mut outs = [0.0f32; LINES];
            for (k, line) in self.lines.iter_mut().enumerate() {
                line.len += (line.target - line.len) * glide;
                line.phase = (line.phase + line.step).fract();
                outs[k] = line.read(self.depth);
            }
            let sum: f32 = outs.iter().sum::<f32>() * (2.0 / LINES as f32);
            let late = [outs[0] - outs[2] + outs[4] - outs[6], outs[1] - outs[3] + outs[5] - outs[7]];
            for (k, line) in self.lines.iter_mut().enumerate() {
                let mut v = outs[k] - sum;
                if !r.freeze {
                    v *= line.gain;
                    for f in line.loss[..line.count].iter_mut() {
                        v = f.tick(0, v);
                    }
                }
                let feed = diffused[k / 4] * if k % 2 == 0 { 1.0 } else { -1.0 };
                let w = v + feed;
                line.buf[line.at] = if w.abs() < 1e-20 { 0.0 } else { w };
                line.at = (line.at + 1) % line.buf.len();
            }
            let mut wet = [early[0] * self.early_gain + late[0] * self.late_gain, early[1] * self.early_gain + late[1] * self.late_gain];
            let heard = x[0].abs().max(x[1].abs());
            self.env = heard + (self.env - heard) * if heard > self.env { attack } else { release };
            if r.ducking > 0.0 {
                let g = 1.0 / (1.0 + r.ducking * 12.0 * self.env);
                wet = wet.map(|v| v * g);
            }
            if r.gate {
                self.gate_env = heard.max(self.gate_env * quick);
                if self.gate_env > GATE_FLOOR {
                    self.quiet = 0;
                    self.gate += (1.0 - self.gate) * open;
                } else {
                    self.quiet = self.quiet.saturating_add(1);
                    if self.quiet > self.hold {
                        self.gate -= self.gate * close;
                    }
                }
                wet = wet.map(|v| v * self.gate);
            }
            if self.posts > 0 {
                let mut pair = wet;
                for f in self.post[..self.posts].iter_mut() {
                    f.process(&mut pair);
                }
                wet = pair;
            }
            let mid = 0.5 * (wet[0] + wet[1]) * self.makeup;
            let side = 0.5 * (wet[0] - wet[1]) * r.width * self.makeup;
            frame[0] = x[0] * (1.0 - r.mix) + (mid + side) * r.mix;
            frame[1] = x[1] * (1.0 - r.mix) + (mid - side) * r.mix;
        }
    }
}

const OCTAVES: [f32; 7] = [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

/// The decay time of an impulse response, from how long its remaining energy takes to fall
/// from −5 to −25 dB, tripled. `None` when it never falls that far.
fn decay_time(mono: &[f32], rate: f32) -> Option<f32> {
    let mut left = vec![0.0f64; mono.len()];
    let mut acc = 0.0f64;
    for (i, v) in mono.iter().enumerate().rev() {
        acc += (*v as f64) * (*v as f64);
        left[i] = acc;
    }
    if acc <= 0.0 {
        return None;
    }
    let db = |i: usize| 10.0 * (left[i] / acc).log10();
    let start = (0..left.len()).find(|&i| db(i) < -5.0)?;
    let end = (start..left.len()).find(|&i| db(i) < -25.0)?;
    Some(3.0 * (end - start) as f32 / rate)
}

/// The energy of `mono` in the octave around each of [`OCTAVES`], in dB, and its decay time there.
fn octaves(mono: &[f32], rate: f32) -> Vec<(f32, Option<f32>)> {
    OCTAVES
        .iter()
        .map(|&f| {
            let mut bq = [Biquad::default(); 2];
            bq[0].set(Shape::BandPass, f, 1.41, 0.0, rate);
            bq[1].set(Shape::BandPass, f, 1.41, 0.0, rate);
            let band: Vec<f32> = mono.iter().map(|&x| {
                let y = bq[0].tick(0, x);
                bq[1].tick(0, y)
            }).collect();
            let energy = 10.0 * (band.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().max(1e-20)).log10() as f32;
            (energy, decay_time(&band, rate))
        })
        .collect()
}

/// Settings that sound like the impulse response `ir` (interleaved stereo at `rate`): its
/// predelay, decay time, decay per frequency and tone, starting from `base`'s style and mix.
pub fn reverb_fit(ir: &[f32], rate: f32, base: &Reverb) -> Result<Reverb, String> {
    let mono: Vec<f32> = ir.chunks(2).map(|f| 0.5 * (f[0] + f.get(1).copied().unwrap_or(f[0]))).collect();
    let peak = mono.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak <= 1e-6 {
        return Err("the file is silent".into());
    }
    let onset = mono.iter().position(|v| v.abs() > peak * 0.1).unwrap_or(0);
    let mono = &mono[onset..];
    let broad = decay_time(mono, rate).ok_or("the file doesn't decay far enough to measure")?;
    let theirs = octaves(mono, rate);
    let mut r = Reverb { decay: [DecayBand::default(); DECAY_BANDS], post: [PostBand::default(); POST_BANDS], auto_gain: false, freeze: false, gate: false, ..*base };
    r.predelay_sync = false;
    r.decay_rate = 1.0;
    let mid = theirs[3].1.unwrap_or(broad);
    r.space = mid.clamp(0.2, 10.0);
    r.decay_rate = (mid / r.space).clamp(0.25, 4.0);
    let own_onset = {
        let mut fx = ReverbFx::new(rate);
        fx.configure(&Reverb { mix: 1.0, predelay_ms: 0.0, ..r }, rate, 120.0);
        let mut buf = vec![0.0; (0.3 * rate) as usize * 2];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        let first: Vec<f32> = buf.chunks(2).map(|f| 0.5 * (f[0] + f[1])).collect();
        let top = first.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        first.iter().position(|v| v.abs() > top * 0.1).unwrap_or(0)
    };
    r.predelay_ms = (onset.saturating_sub(own_onset) as f32 / rate * 1000.0).clamp(0.0, 200.0);
    let spots = [(DecayShape::LowShelf, 180.0, 0usize), (DecayShape::Bell, 400.0, 2), (DecayShape::Bell, 2000.0, 4), (DecayShape::HighShelf, 6000.0, 6)];
    for (shape, freq, _) in spots {
        r.add_decay(shape, freq);
    }
    let centres: Vec<f32> = spots.iter().map(|s| OCTAVES[s.2]).collect();
    for _ in 0..6 {
        let ours = reverb_decay_curve(&r, rate, &centres);
        for (k, s) in spots.iter().enumerate() {
            let want = theirs[s.2].1.unwrap_or(mid);
            r.decay[k].ratio = (r.decay[k].ratio * (want / ours[k]).powf(0.8)).clamp(0.25, 4.0);
        }
    }
    let mut fx = ReverbFx::new(rate);
    fx.configure(&Reverb { mix: 1.0, predelay_ms: 0.0, ..r }, rate, 120.0);
    let mut own = vec![0.0; ((r.decay_secs() * 1.5).min(12.0) * rate) as usize * 2];
    own[0] = 1.0;
    own[1] = 1.0;
    fx.process(&mut own);
    let own: Vec<f32> = own.chunks(2).map(|f| 0.5 * (f[0] + f[1])).collect();
    let ours = octaves(&own, rate);
    let tilt = |k: usize| (theirs[k].0 - theirs[3].0) - (ours[k].0 - ours[3].0);
    let tones = [(FilterShape::LowShelf, 150.0, 0usize), (FilterShape::Bell, 500.0, 2), (FilterShape::Bell, 2500.0, 5), (FilterShape::HighShelf, 7000.0, 6)];
    for (shape, freq, k) in tones {
        let gain = tilt(k).clamp(-12.0, 12.0);
        if gain.abs() >= 1.0
            && let Some(i) = r.add_post(shape, freq)
        {
            r.post[i].gain_db = gain;
            r.post[i].q = if shape == FilterShape::Bell { 0.9 } else { 0.71 };
        }
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::{RATE, rms, sine};

    fn impulse_response(r: &Reverb, secs: f32) -> Vec<f32> {
        let mut fx = ReverbFx::new(RATE);
        fx.configure(&Reverb { mix: 1.0, ..*r }, RATE, 120.0);
        let mut buf = vec![0.0; (secs * RATE) as usize * 2];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        buf
    }

    /// How long the energy left takes to fall from −5 to −35 dB, doubled: the decay time.
    fn rt60(buf: &[f32]) -> f32 {
        let energy: Vec<f32> = buf.chunks(2).map(|f| f[0] * f[0] + f[1] * f[1]).collect();
        let mut left = vec![0.0f64; energy.len()];
        let mut acc = 0.0f64;
        for (i, e) in energy.iter().enumerate().rev() {
            acc += *e as f64;
            left[i] = acc;
        }
        let db = |i: usize| 10.0 * (left[i] / left[0]).log10();
        let find = |level: f64| (0..left.len()).find(|&i| db(i) < level).unwrap_or(left.len()) as f32 / RATE;
        2.0 * (find(-35.0) - find(-5.0))
    }

    #[test]
    fn the_tail_lasts_as_long_as_the_space_says() {
        for space in [0.8, 2.0, 4.0] {
            let r = Reverb { space, brightness: 1.0, style: ReverbStyle::Plate, ..Reverb::default() };
            let got = rt60(&impulse_response(&r, space * 2.0));
            assert!((got / space - 1.0).abs() < 0.3, "{space} s asked, {got} s heard");
        }
    }

    #[test]
    fn decay_rate_stretches_the_tail_in_the_same_room() {
        let short = rt60(&impulse_response(&Reverb { decay_rate: 0.5, ..Reverb::default() }, 4.0));
        let long = rt60(&impulse_response(&Reverb { decay_rate: 2.0, ..Reverb::default() }, 8.0));
        assert!(long > short * 2.5, "{short} then {long}");
    }

    #[test]
    fn a_decay_band_makes_its_region_ring_longer_and_the_curve_shows_it() {
        let mut r = Reverb::default();
        let i = r.add_decay(DecayShape::LowShelf, 250.0).unwrap();
        r.decay[i].ratio = 3.0;
        let curve = reverb_decay_curve(&r, RATE, &[80.0, 2000.0]);
        assert!(curve[0] > curve[1] * 2.0, "{curve:?}");
        let ir = impulse_response(&r, 6.0);
        let late = &ir[(3.0 * RATE) as usize * 2..];
        let mut low = late.to_vec();
        let mut lp = Biquad::default();
        lp.set(Shape::LowPass, 150.0, FRAC_1_SQRT_2, 0.0, RATE);
        lp.process(&mut low);
        assert!(rms(&low) > rms(late) * 0.6, "the late tail is mostly lows");
    }

    #[test]
    fn freeze_holds_the_tail_and_ignores_new_sound() {
        let r = Reverb { space: 0.5, mix: 1.0, ..Reverb::default() };
        let mut fx = ReverbFx::new(RATE);
        fx.configure(&r, RATE, 120.0);
        let mut buf = sine(330.0, 0.5, RATE as usize / 2);
        fx.process(&mut buf);
        fx.configure(&Reverb { freeze: true, ..r }, RATE, 120.0);
        let mut later = vec![0.0; RATE as usize * 3];
        fx.process(&mut later);
        let start = rms(&later[..RATE as usize]);
        let end = rms(&later[later.len() - RATE as usize..]);
        assert!(end > start * 0.7, "{start} then {end}");
    }

    #[test]
    fn the_gate_cuts_the_tail_once_the_input_stops() {
        let r = Reverb { space: 6.0, gate: true, gate_hold_ms: 100.0, mix: 1.0, ..Reverb::default() };
        let mut fx = ReverbFx::new(RATE);
        fx.configure(&r, RATE, 120.0);
        let mut buf = sine(330.0, 0.5, RATE as usize / 2);
        buf.resize(RATE as usize * 4, 0.0);
        fx.process(&mut buf);
        assert!(rms(&buf[(RATE * 1.5) as usize * 2..]) < 1e-3);
    }

    #[test]
    fn ducking_holds_the_tail_down_under_the_input() {
        let run = |ducking: f32| {
            let mut fx = ReverbFx::new(RATE);
            fx.configure(&Reverb { ducking, mix: 1.0, ..Reverb::default() }, RATE, 120.0);
            let mut buf = sine(330.0, 0.5, RATE as usize);
            fx.process(&mut buf);
            rms(&buf[RATE as usize..])
        };
        assert!(run(1.0) < run(0.0) * 0.3);
    }

    #[test]
    fn the_post_eq_and_its_auto_gain() {
        let mut r = Reverb::default();
        let i = r.add_post(daw_core::fx::FilterShape::HighShelf, 4000.0).unwrap();
        r.post[i].gain_db = -12.0;
        let plain = reverb_post_response(&r, RATE, &[200.0, 15_000.0]);
        assert!(plain[0].abs() < 0.5 && plain[1] < -10.0, "{plain:?}");
        r.auto_gain = true;
        let made_up = reverb_post_response(&r, RATE, &[200.0]);
        assert!(made_up[0] > 0.5, "{made_up:?}");
    }

    #[test]
    fn fitting_an_impulse_response_finds_its_decay_and_where_it_rings_longer() {
        let mut source = Reverb { space: 3.0, predelay_ms: 40.0, ..Reverb::default() };
        let i = source.add_decay(DecayShape::LowShelf, 200.0).unwrap();
        source.decay[i].ratio = 2.0;
        let ir = impulse_response(&source, 8.0);
        let fit = reverb_fit(&ir, RATE, &Reverb::default()).unwrap();
        assert!((fit.predelay_ms - 40.0).abs() < 5.0, "predelay {}", fit.predelay_ms);
        let want = reverb_decay_curve(&source, RATE, &[125.0, 1000.0, 8000.0]);
        let got = reverb_decay_curve(&fit, RATE, &[125.0, 1000.0, 8000.0]);
        for (w, g) in want.iter().zip(&got) {
            assert!((g / w - 1.0).abs() < 0.3, "wanted {want:?}, fitted {got:?}");
        }
        assert!(reverb_fit(&vec![0.0; 1000], RATE, &Reverb::default()).is_err());
    }
}
