//! The reverb: early reflections and a diffused feedback delay network of eight lines in two
//! halves, one per side, joined as far as the width asks. Each line's loss is set per frequency
//! so the tail decays as the decay EQ asks, then an EQ.

use crate::biquad::{BandFilter, Biquad, Shape};
use daw_core::fx::{DECAY_BANDS, DecayBand, DecayShape, EqBand, FilterShape, LARGEST_ROOM, NitrousMode, POST_BANDS, PostBand, Reverb, ReverbStyle};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_4, TAU};

const LINES: usize = 8;
const HALF: usize = LINES / 2;
const BASE_MS: [f32; LINES] = [29.7, 37.1, 41.1, 43.7, 53.0, 59.9, 67.7, 73.1];
const LARGEST: f32 = LARGEST_ROOM;
const DEPTH_MS: f32 = 4.0;
/// The tank's allpass in each line, for the styles that diffuse within it.
const TANK_MS: [f32; LINES] = [3.1, 4.3, 5.3, 6.1, 3.7, 4.9, 5.9, 6.7];
const EARLY_MS: [f32; 10] = [7.0, 11.0, 17.0, 23.0, 31.0, 37.0, 43.0, 53.0, 61.0, 73.0];
/// The late echoes character brings in, at a room scale of 1.
const ECHO_MS: [f32; 2] = [97.0, 131.0];
const DIFFUSE_MS: [f32; 6] = [4.7, 3.6, 12.7, 9.3, 15.1, 7.7];
const PRE_SECS: f32 = 0.5;
const GATE_FLOOR: f32 = 0.003;
/// Filters per line: the style's and brightness's high shelf, then the decay bands.
const LOSSES: usize = DECAY_BANDS + 1;

/// The style's own high shelf on the decay: where it starts and how much shorter the highs ring.
fn damping(r: &Reverb) -> (f32, f32) {
    match r.style {
        ReverbStyle::Modern => (3500.0, 0.55),
        ReverbStyle::Vintage => (2500.0, 0.85 - 0.75 * r.damp.clamp(0.0, 1.0)),
        ReverbStyle::Plate => (5000.0, 0.8),
        ReverbStyle::Hall => (4000.0, 0.6),
        ReverbStyle::Nitrous => (6000.0, 0.7),
        ReverbStyle::Basin => (1800.0, 0.35),
    }
}

/// Each line's length at a room scale of 1, in ms, never longer than [`BASE_MS`]'s.
fn lengths(r: &Reverb) -> [f32; LINES] {
    match (r.style, r.nitrous) {
        (ReverbStyle::Nitrous, NitrousMode::Marble) => [19.3, 21.7, 23.9, 26.1, 28.3, 31.1, 33.7, 36.1],
        (ReverbStyle::Nitrous, NitrousMode::Rectangle) => [29.7, 31.0, 41.1, 42.9, 53.0, 55.1, 67.7, 70.3],
        (ReverbStyle::Nitrous, NitrousMode::Hexagon) => [27.1, 33.9, 40.7, 43.1, 47.5, 54.3, 61.1, 67.9],
        (ReverbStyle::Nitrous, NitrousMode::Box) => [14.1, 17.3, 19.9, 23.3, 26.9, 29.3, 33.1, 36.7],
        _ => BASE_MS,
    }
}

/// How lively character makes the start: early reflections and late echoes come up to half way.
fn liveliness(r: &Reverb) -> f32 {
    (r.character * 2.0).clamp(0.0, 1.0)
}

/// How fast in Hz and how deep in ms the lines are swept. Character moves them gently up to
/// half way, then on to a chorus.
fn sweep(r: &Reverb) -> (f32, f32) {
    let c = r.character.clamp(0.0, 1.0);
    let chorus = if c <= 0.5 { 0.3 * c } else { 0.15 + 2.85 * ((c - 0.5) * 2.0).powi(2) };
    match r.style {
        ReverbStyle::Modern => (0.3 + 1.2 * c, chorus),
        ReverbStyle::Plate => (0.3 + 1.2 * c, chorus * 0.6),
        ReverbStyle::Hall => (r.spin_rate, r.spin_depth * DEPTH_MS),
        ReverbStyle::Vintage | ReverbStyle::Nitrous | ReverbStyle::Basin => (r.chorus_rate, r.chorus_depth * 3.0),
    }
}

/// How far the two halves are joined each pass, as a rotation: none at full width and above,
/// fully crossed at half width and below.
fn crossing(width: f32) -> f32 {
    FRAC_PI_4 * ((1.0 - width.clamp(0.5, 1.0)) * 2.0)
}

/// How much of the side the output keeps: none at zero width, all from half, more above full.
fn side_gain(width: f32) -> f32 {
    if width <= 0.5 { (width * 2.0).max(0.0) } else { width.max(1.0) }
}

/// The loss filters for a line of `len` samples: a scalar gain and up to [`LOSSES`] sections.
fn losses(r: &Reverb, len: f32, rate: f32, out: &mut [Biquad; LOSSES]) -> (f32, usize) {
    let a0 = -60.0 * len / (rate * r.decay_secs());
    let (shelf, ratio) = damping(r);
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
    let len = lengths(r).iter().sum::<f32>() / LINES as f32 * 0.001 * rate * r.room_scale();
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

/// The post EQ's average change in level over the audible range, in dB. Never allocates, so
/// modulation can reach it on the audio thread.
fn auto_gain_db(r: &Reverb, rate: f32) -> f32 {
    const N: usize = 32;
    let freqs: [f32; N] = std::array::from_fn(|k| 40.0 * (16_000.0f32 / 40.0).powf(k as f32 / (N - 1) as f32));
    let mut sum = 0.0;
    for b in r.post.iter().filter(|b| b.used && b.on) {
        let mut f = BandFilter::default();
        f.configure(&post_band(b), rate);
        sum += freqs.iter().map(|&x| f.magnitude_db(x, rate).max(-24.0)).sum::<f32>() / N as f32;
    }
    sum
}

fn soft(x: f32, drive: f32) -> f32 {
    if drive <= 1e-3 { x } else { (x * drive).tanh() / drive }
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
    tank: Diffuser,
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
    /// Where character's late echoes read and how loud they are.
    echoes: [usize; 2],
    echo_gain: f32,
    /// How far each side takes from the other on the way in, and the low pass distance puts on
    /// the early sound.
    crossfeed: f32,
    early_lp: [f32; 2],
    early_coef: f32,
    diffusers: [[Diffuser; 6]; 2],
    diffusing: usize,
    diffusion: f32,
    tank: f32,
    /// Thickness's drive into the tank and within it.
    drive_in: f32,
    drive_loop: f32,
    /// The rotation joining the halves, as its cosine and sine, and the side the output keeps.
    cross: [f32; 2],
    side: f32,
    cuts: [Option<Biquad>; 2],
    tone: Option<Biquad>,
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
            tank: Diffuser { buf: vec![0.0; (TANK_MS[k] * 0.001 * rate) as usize + 1], at: 0 },
        };
        let diffusers = |c: usize| DIFFUSE_MS.map(|ms| Diffuser { buf: vec![0.0; ((ms * (1.0 + 0.07 * c as f32)) * 0.001 * rate) as usize + 1], at: 0 });
        ReverbFx {
            lines: std::array::from_fn(line),
            pre: vec![[0.0; 2]; ((PRE_SECS + 0.2) * rate) as usize + 4],
            pre_at: 0,
            pre_len: 0,
            early: [(0, 0.0, [0.0; 2]); 10],
            early_gain: 0.0,
            echoes: [0; 2],
            echo_gain: 0.0,
            crossfeed: 0.0,
            early_lp: [0.0; 2],
            early_coef: 1.0,
            diffusers: [diffusers(0), diffusers(1)],
            diffusing: 4,
            diffusion: 0.6,
            tank: 0.0,
            drive_in: 0.0,
            drive_loop: 0.0,
            cross: [1.0, 0.0],
            side: 1.0,
            cuts: [None, None],
            tone: None,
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
        let sz = r.room_scale();
        let (speed, depth_ms) = sweep(r);
        self.depth = depth_ms * 0.001 * rate;
        let lens = lengths(r);
        for (k, line) in self.lines.iter_mut().enumerate() {
            line.target = lens[k] * sz * 0.001 * rate;
            if !self.started {
                line.len = line.target;
            }
            line.step = (0.25 + 0.12 * k as f32) * speed / rate;
            let (g, n) = losses(r, line.target, rate, &mut line.loss);
            line.gain = g;
            line.count = n;
        }
        self.started = true;
        let distance = r.distance.clamp(0.0, 1.0);
        let distance_ms = 30.0 * distance;
        self.pre_len = ((r.predelay_secs(bpm) * rate) as usize).min(self.pre.len() - 1);
        let room = self.pre.len() - self.pre_len - 2;
        let er = if r.style == ReverbStyle::Vintage { 0.4 + 1.2 * r.er_size } else { sz.min(1.6) };
        for (k, e) in self.early.iter_mut().enumerate() {
            let ms = EARLY_MS[k] * er + distance_ms;
            let pan = if k % 2 == 0 { -0.7 } else { 0.7 } * (1.0 - k as f32 / 14.0);
            let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            e.0 = ((ms * 0.001 * rate) as usize).min(room);
            e.1 = 0.8f32.powi(k as i32);
            e.2 = [a.cos(), a.sin()];
        }
        let lively = liveliness(r);
        self.echoes = ECHO_MS.map(|ms| ((ms * er.min(1.4) + distance_ms) * 0.001 * rate) as usize).map(|n| n.min(room));
        self.echo_gain = 0.12 * lively * (1.0 - 0.6 * distance);
        let plate = r.style == ReverbStyle::Plate;
        self.early_gain = if plate { 0.0 } else { 0.35 * (0.3 + 0.7 * r.thickness) * (1.0 - 0.8 * distance) * (0.6 + 0.8 * lively) };
        self.early_coef = 1.0 - (-TAU * 16_000.0 * 0.2f32.powf(distance) / rate).exp();
        self.late_gain = 0.25 * (0.6 + 0.4 * distance);
        (self.diffusing, self.diffusion, self.tank) = match r.style {
            ReverbStyle::Modern => (4, 0.45 + 0.3 * r.thickness, 0.25 * r.thickness),
            ReverbStyle::Vintage => (4, 0.2 + 0.55 * r.diff_a, 0.65 * r.diff_b),
            ReverbStyle::Plate => (6, 0.45 + 0.3 * r.thickness, 0.25 * r.thickness),
            ReverbStyle::Hall => (6, 0.55 + 0.2 * r.thickness, 0.3),
            ReverbStyle::Nitrous => (6, 0.2 + 0.55 * r.diffusion, 0.6 * r.diffusion),
            ReverbStyle::Basin => (6, 0.7, 0.5),
        };
        self.diffusion = (self.diffusion + 0.15 * distance).min(0.85);
        if distance > 0.5 {
            self.diffusing = 6;
        }
        let thick = r.thickness.clamp(0.0, 1.0);
        self.drive_in = 3.0 * thick * thick;
        self.drive_loop = 0.8 * thick;
        let theta = crossing(r.width);
        self.cross = [theta.cos(), theta.sin()];
        self.crossfeed = 0.5 * (2.0 * theta).sin();
        self.side = side_gain(r.width);
        let cut = |slot: &mut Option<Biquad>, on: bool, shape: Shape, f: f32, gain: f32| match (on, slot.as_mut()) {
            (false, _) => *slot = None,
            (true, Some(b)) => b.set(shape, f, FRAC_1_SQRT_2, gain, rate),
            (true, None) => {
                let mut b = Biquad::default();
                b.set(shape, f, FRAC_1_SQRT_2, gain, rate);
                *slot = Some(b);
            }
        };
        cut(&mut self.cuts[0], r.low_cut > 20.5, Shape::HighPass, r.low_cut.min(rate * 0.45), 0.0);
        cut(&mut self.cuts[1], r.high_cut < 19_900.0 && r.high_cut < rate * 0.45, Shape::LowPass, r.high_cut, 0.0);
        cut(&mut self.tone, r.brightness.abs() > 1e-3, Shape::HighShelf, 2500.0f32.min(rate * 0.45), 4.0 * r.brightness.clamp(-1.0, 1.0));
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
        let [cos, sin] = self.cross;
        let frozen = r.freeze;
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0], frame[1]];
            let input = if frozen { [0.0; 2] } else { x };
            self.pre[self.pre_at] = input;
            let at = |back: usize| self.pre[(self.pre_at + n - back) % n];
            let delayed = at(self.pre_len);
            let mut early = [0.0f32; 2];
            if self.early_gain > 0.0 {
                let own = 1.0 - self.crossfeed;
                for &(t, g, pan) in &self.early {
                    let s = at(self.pre_len + t);
                    early[0] += (own * s[0] + self.crossfeed * s[1]) * g * pan[0];
                    early[1] += (own * s[1] + self.crossfeed * s[0]) * g * pan[1];
                }
                for (lp, e) in self.early_lp.iter_mut().zip(early.iter_mut()) {
                    *lp += (*e - *lp) * self.early_coef;
                    *e = *lp;
                }
            }
            let mut echoed = [0.0f32; 2];
            if self.echo_gain > 0.0 {
                for (k, &t) in self.echoes.iter().enumerate() {
                    let s = at(self.pre_len + t);
                    echoed[k] += s[k] * self.echo_gain;
                    echoed[1 - k] += s[1 - k] * self.echo_gain * 0.5;
                }
            }
            self.pre_at = (self.pre_at + 1) % n;
            let mut diffused = delayed.map(|v| soft(v, self.drive_in));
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
            let late = [outs[0] - outs[1] + outs[2] - outs[3], outs[4] - outs[5] + outs[6] - outs[7]];
            let mut mixed = [0.0f32; LINES];
            for h in 0..2 {
                let sum = outs[h * HALF..(h + 1) * HALF].iter().sum::<f32>() * (2.0 / HALF as f32);
                for k in h * HALF..(h + 1) * HALF {
                    mixed[k] = outs[k] - sum;
                }
            }
            for k in 0..HALF {
                let (a, b) = (mixed[k], mixed[k + HALF]);
                mixed[k] = cos * a + sin * b;
                mixed[k + HALF] = cos * b - sin * a;
            }
            for (k, line) in self.lines.iter_mut().enumerate() {
                let mut v = mixed[k];
                if !frozen {
                    v *= line.gain;
                    for f in line.loss[..line.count].iter_mut() {
                        v = f.tick(0, v);
                    }
                    v = soft(v, self.drive_loop);
                }
                if self.tank > 0.0 {
                    v = line.tank.tick(v, self.tank);
                }
                let h = k / HALF;
                let feed = ((1.0 - self.crossfeed) * diffused[h] + self.crossfeed * diffused[1 - h]) * if k % 2 == 0 { 1.0 } else { -1.0 };
                let w = v + feed;
                line.buf[line.at] = if w.abs() < 1e-20 { 0.0 } else { w };
                line.at = (line.at + 1) % line.buf.len();
            }
            let mut wet = [0, 1].map(|c| early[c] * self.early_gain + echoed[c] + late[c] * self.late_gain);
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
            for b in self.cuts.iter_mut().chain(std::iter::once(&mut self.tone)).flatten() {
                wet = [b.tick(0, wet[0]), b.tick(1, wet[1])];
            }
            if self.posts > 0 {
                let mut pair = wet;
                for f in self.post[..self.posts].iter_mut() {
                    f.process(&mut pair);
                }
                wet = pair;
            }
            let mid = 0.5 * (wet[0] + wet[1]) * self.makeup;
            let side = 0.5 * (wet[0] - wet[1]) * self.side * self.makeup;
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
/// predelay, decay time, decay per frequency and tone, in the Modern style, keeping `base`'s mix.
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
    let mut r = Reverb { decay: [DecayBand::default(); DECAY_BANDS], post: [PostBand::default(); POST_BANDS], style: ReverbStyle::Modern, auto_gain: false, freeze: false, gate: false, ..*base };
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
    let centers: Vec<f32> = spots.iter().map(|s| OCTAVES[s.2]).collect();
    for _ in 0..6 {
        let ours = reverb_decay_curve(&r, rate, &centers);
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
    fn every_style_and_tank_shape_rings_and_stays_finite() {
        for style in ReverbStyle::ALL {
            for nitrous in NitrousMode::ALL {
                let ir = impulse_response(&Reverb { style, nitrous, space: 1.0, ..Reverb::default() }, 1.5);
                assert!(ir.iter().all(|v| v.is_finite()), "{style:?} {nitrous:?}");
                assert!(rms(&ir[(0.3 * RATE) as usize * 2..]) > 1e-4, "{style:?} {nitrous:?} rings");
            }
        }
    }

    #[test]
    fn more_feedback_rings_longer_and_the_cuts_trim_what_it_adds() {
        for style in [ReverbStyle::Nitrous, ReverbStyle::Basin] {
            let short = rt60(&impulse_response(&Reverb { style, feedback: 0.6, ..Reverb::default() }, 3.0));
            let long = rt60(&impulse_response(&Reverb { style, feedback: 0.95, ..Reverb::default() }, 6.0));
            assert!(long > short * 2.0, "{style:?}: {short} then {long}");
        }
        let hall = Reverb { style: ReverbStyle::Hall, space: 1.0, mix: 1.0, ..Reverb::default() };
        let low = |r: &Reverb| {
            let mut fx = ReverbFx::new(RATE);
            fx.configure(r, RATE, 120.0);
            let mut buf = sine(60.0, 0.5, RATE as usize);
            fx.process(&mut buf);
            rms(&buf[RATE as usize..])
        };
        assert!(low(&Reverb { low_cut: 600.0, ..hall }) < low(&hall) * 0.2, "the low cut takes out the lows");
        let small = rt60(&impulse_response(&Reverb { style: ReverbStyle::Nitrous, size: 0.0, ..Reverb::default() }, 4.0));
        let big = rt60(&impulse_response(&Reverb { style: ReverbStyle::Nitrous, size: 1.0, ..Reverb::default() }, 8.0));
        assert!(big > small * 1.5, "the same feedback rings longer in a bigger tank: {small} {big}");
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
        let mut r = Reverb { auto_gain: false, ..Reverb::default() };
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
        let vintage = reverb_fit(&ir, RATE, &Reverb { style: ReverbStyle::Vintage, ..Reverb::default() }).unwrap();
        assert_eq!(vintage.style, ReverbStyle::Modern, "matching takes the most natural style");
    }

    /// The left and right energy of the tail of a left only impulse at `width`.
    fn sides(width: f32) -> (f32, f32) {
        let mut fx = ReverbFx::new(RATE);
        fx.configure(&Reverb { width, mix: 1.0, character: 0.0, ..Reverb::default() }, RATE, 120.0);
        let mut buf = vec![0.0; RATE as usize * 2];
        buf[0] = 1.0;
        fx.process(&mut buf);
        let side = |c: usize| rms(&buf.chunks(2).map(|f| f[c]).collect::<Vec<_>>());
        (side(0), side(1))
    }

    #[test]
    fn width_runs_from_mono_through_crossed_to_independent_sides() {
        let (l, r) = sides(1.0);
        assert!(r < l * 0.05, "full width keeps each side to itself: {l} {r}");
        let (l, r) = sides(0.5);
        assert!((r / l - 1.0).abs() < 0.35, "half width crosses each side fully into the other: {l} {r}");
        let mut fx = ReverbFx::new(RATE);
        fx.configure(&Reverb { width: 0.0, mix: 1.0, ..Reverb::default() }, RATE, 120.0);
        let mut buf = sine(330.0, 0.5, RATE as usize / 4);
        buf.iter_mut().skip(1).step_by(2).for_each(|v| *v = 0.0);
        fx.process(&mut buf);
        assert!(buf.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-5), "none is mono");
        let side = |w: f32| {
            let mut fx = ReverbFx::new(RATE);
            fx.configure(&Reverb { width: w, mix: 1.0, ..Reverb::default() }, RATE, 120.0);
            let mut buf = sine(330.0, 0.5, RATE as usize / 2);
            buf.iter_mut().skip(1).step_by(2).for_each(|v| *v = 0.0);
            fx.process(&mut buf);
            rms(&buf.chunks(2).map(|f| f[0] - f[1]).collect::<Vec<_>>())
        };
        assert!(side(2.0) > side(1.0) * 1.6, "above full width lifts the side");
    }

    #[test]
    fn thickness_drives_the_tank_and_thin_stays_linear() {
        let run = |thickness: f32, amp: f32| {
            let mut fx = ReverbFx::new(RATE);
            fx.configure(&Reverb { thickness, mix: 1.0, ..Reverb::default() }, RATE, 120.0);
            let mut buf = sine(220.0, amp, RATE as usize / 2);
            fx.process(&mut buf);
            rms(&buf)
        };
        let ratio = |t: f32| run(t, 0.9) / run(t, 0.09);
        assert!((ratio(0.0) - 10.0).abs() < 0.05, "thin is linear: {}", ratio(0.0));
        assert!(ratio(1.0) < 9.0, "thick saturates loud input: {}", ratio(1.0));
    }

    #[test]
    fn distance_darkens_the_early_sound_and_character_livens_it() {
        let early = |r: Reverb| {
            let run = |with_early: bool| {
                let mut fx = ReverbFx::new(RATE);
                fx.configure(&Reverb { predelay_ms: 0.0, mix: 1.0, ..r }, RATE, 120.0);
                if !with_early {
                    fx.early_gain = 0.0;
                }
                let mut buf = vec![0.0; (0.12 * RATE) as usize * 2];
                buf[0] = 1.0;
                buf[1] = 1.0;
                fx.process(&mut buf);
                buf
            };
            let ir: Vec<f32> = run(true).iter().zip(run(false)).map(|(a, b)| a - b).collect();
            let mut high = ir.clone();
            let mut hp = Biquad::default();
            hp.set(Shape::HighPass, 6000.0, FRAC_1_SQRT_2, 0.0, RATE);
            hp.process(&mut high);
            (rms(&high), rms(&ir))
        };
        let (near_high, near) = early(Reverb { distance: 0.0, ..Reverb::default() });
        let (far_high, far) = early(Reverb { distance: 1.0, ..Reverb::default() });
        assert!(far_high / far < near_high / near * 0.7, "far is darker: {} {}", near_high / near, far_high / far);
        let echoes = |character: f32| {
            let ir = impulse_response(&Reverb { character, predelay_ms: 0.0, distance: 0.0, ..Reverb::default() }, 0.2);
            let at = (ECHO_MS[0] * Reverb::default().room_scale().min(1.4) * 0.001 * RATE) as usize;
            ir[at * 2].abs()
        };
        assert!(echoes(0.5) > echoes(0.0) + 0.05, "character brings in late echoes: {} {}", echoes(0.0), echoes(0.5));
        assert!(sweep(&Reverb { character: 1.0, ..Reverb::default() }).1 > sweep(&Reverb { character: 0.5, ..Reverb::default() }).1 * 5.0, "and a chorus above half way");
    }

    #[test]
    fn brightness_tilts_the_tone() {
        let high = |brightness: f32| {
            let mut fx = ReverbFx::new(RATE);
            fx.configure(&Reverb { brightness, mix: 1.0, ..Reverb::default() }, RATE, 120.0);
            let mut buf = sine(8000.0, 0.3, RATE as usize / 4);
            fx.process(&mut buf);
            rms(&buf)
        };
        assert!(high(1.0) > high(0.0) * 1.3 && high(-1.0) < high(0.0) * 0.8);
    }
}
