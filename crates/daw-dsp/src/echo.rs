//! The delay: two lines read like tape or stretched, taps along them, and a feedback loop of
//! filters, drive, lo-fi, diffusion, dynamics and pitch, on left and right or mid and side.

use crate::biquad::{Biquad, Shape};
use daw_core::fx::{DELAY_FILTERS, DELAY_LONGEST, Delay, EchoFilter, EchoShape, Reading, Routing, TAPS};
use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};

const FADE_SECS: f32 = 0.05;
const GLIDE_SECS: f32 = 0.12;
const PITCH_SECS: f32 = 0.05;
const DIFFUSERS: [usize; 4] = [142, 107, 379, 277];
/// How long the input stays silent before a loop that rings by itself is quietened, and the
/// loop gain it is held to then.
const MUTE_SECS: f32 = 1.0;
const MUTED_GAIN: f32 = 0.5;
const SILENT: f32 = 1e-5;
const SMOOTH_SECS: f32 = 0.02;

/// One side's line: what was written, read back at any fractional delay.
struct Line {
    buf: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(len: usize) -> Line {
        Line { buf: vec![0.0; len.max(8)], at: 0 }
    }

    fn write(&mut self, x: f32) {
        self.buf[self.at] = x;
        self.at = (self.at + 1) % self.buf.len();
    }

    /// The sample written `delay` samples ago, at least one, between samples by a cubic.
    fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len();
        let delay = delay.clamp(1.0, (n - 4) as f32);
        let pos = self.at as f32 - delay + n as f32;
        let i = pos.floor();
        let t = pos - i;
        let i = i as usize;
        let at = |k: usize| self.buf[(i + k + n - 1) % n];
        let (y0, y1, y2, y3) = (at(0), at(1), at(2), at(3));
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * t + c2) * t + c1) * t + y1
    }

    /// The sample written `delay` samples ago, between samples by a straight line, or by a
    /// cubic when `hq`.
    fn read_as(&self, delay: f32, hq: bool) -> f32 {
        if hq {
            return self.read(delay);
        }
        let n = self.buf.len();
        let delay = delay.clamp(1.0, (n - 4) as f32);
        let pos = self.at as f32 - delay + n as f32;
        let i = pos.floor();
        let t = pos - i;
        let (a, b) = (self.buf[i as usize % n], self.buf[(i as usize + 1) % n]);
        a + (b - a) * t
    }
}

/// Where a side's line is read, gliding or crossing over to a new time.
#[derive(Clone, Copy)]
struct Head {
    now: f32,
    from: f32,
    target: f32,
    fade: f32,
}

impl Head {
    fn step(&mut self, reading: Reading, glide: f32, fade_step: f32) {
        match reading {
            Reading::Tape => {
                self.now += (self.target - self.now) * glide;
                self.fade = 1.0;
            }
            Reading::Stretch => {
                if self.fade >= 1.0 && (self.target - self.now).abs() > 0.5 {
                    self.from = self.now;
                    self.now = self.target;
                    self.fade = 0.0;
                }
                self.fade = (self.fade + fade_step).min(1.0);
            }
        }
    }

    fn read(&self, line: &Line, hq: bool) -> f32 {
        if self.fade >= 1.0 {
            return line.read_as(self.now, hq);
        }
        let a = (self.fade * PI * 0.5).sin();
        let b = (self.fade * PI * 0.5).cos();
        line.read_as(self.now, hq) * a + line.read_as(self.from, hq) * b
    }
}

/// A state variable filter whose input and resonance can be driven.
#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// One step at `g` and damping `k` in the style's voice: low, band and high.
    fn tick(&mut self, x: f32, g: f32, k: f32, (drive, hold, bend): (f32, f32, f32)) -> [f32; 3] {
        let v0 = soft(x + bend * self.ic1 * 0.5, drive);
        let k = k + hold * (self.ic1 * k).abs().min(4.0) * 0.25;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = v0 - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = soft(2.0 * v1 - self.ic1, drive * 0.5);
        self.ic2 = 2.0 * v2 - self.ic2;
        [v2, k * v1, v0 - k * v1 - v2]
    }
}

fn soft(x: f32, drive: f32) -> f32 {
    if drive <= 0.0 { x } else { (x * drive).tanh() / drive }
}

/// The center frequency each side hears: below zero pan the left is lower and the right higher.
pub fn side_freqs(f: &EchoFilter) -> [f32; 2] {
    let spread = 4f32.powf(f.pan.clamp(-1.0, 1.0));
    [f.freq * spread, f.freq / spread]
}

/// Which sides filter `i` works on: odd filters (the first, third, fifth) on the left alone and
/// even on the right when routed per side.
pub fn filter_sides(i: usize, routing: Routing) -> [bool; 2] {
    match routing {
        Routing::PerChannel => [i.is_multiple_of(2), !i.is_multiple_of(2)],
        _ => [true; 2],
    }
}

/// About the most a filter lifts any frequency, as a gain.
fn peak_gain(f: &EchoFilter) -> f32 {
    match f.shape {
        EchoShape::LowPass | EchoShape::HighPass => match f.slope {
            6 => 1.0,
            24 => f.q.max(1.0).powi(2),
            _ => f.q.max(1.0),
        },
        EchoShape::Bell | EchoShape::LowShelf | EchoShape::HighShelf => 10f32.powf(f.gain_db.max(0.0) / 20.0),
        EchoShape::BandPass | EchoShape::Notch => 1.0,
    }
}

/// What one loop filter needs on the audio thread.
#[derive(Clone, Copy, Default)]
struct Filter {
    live: bool,
    shape: Option<EchoShape>,
    slope: u8,
    /// By stage, then side.
    svf: [[Svf; 2]; 2],
    one: [f32; 2],
    bq: [Biquad; 2],
    g: [f32; 2],
    k: f32,
    voice: (f32, f32, f32),
    sides: [bool; 2],
    peak: f32,
}

impl Filter {
    fn configure(&mut self, f: &EchoFilter, i: usize, routing: Routing, rate: f32) {
        self.live = f.used && f.on;
        if !self.live {
            return;
        }
        if self.shape != Some(f.shape) || self.slope != f.slope {
            self.svf = Default::default();
            self.one = [0.0; 2];
            self.bq = Default::default();
        }
        self.shape = Some(f.shape);
        self.slope = f.slope;
        let freqs = side_freqs(f).map(|x| x.clamp(10.0, rate * 0.45));
        self.g = freqs.map(|x| (PI * x / rate).tan());
        self.k = 1.0 / f.q.max(0.1);
        self.voice = f.style.voice();
        if !f.shape.styled() {
            let shape = match f.shape {
                EchoShape::Bell => Shape::Bell,
                EchoShape::LowShelf => Shape::LowShelf,
                EchoShape::HighShelf => Shape::HighShelf,
                _ => Shape::Notch,
            };
            for (bq, freq) in self.bq.iter_mut().zip(freqs) {
                bq.set(shape, freq, f.q.max(0.1), f.gain_db, rate);
            }
        }
        self.sides = filter_sides(i, routing);
        self.peak = peak_gain(f);
    }

    fn tick(&mut self, c: usize, x: f32) -> f32 {
        let Some(shape) = self.shape else { return x };
        if !self.sides[c] {
            return x;
        }
        if !shape.styled() {
            return self.bq[c].tick(c, x);
        }
        let g = self.g[c];
        if self.slope == 6 && shape != EchoShape::BandPass {
            let v0 = soft(x, self.voice.0);
            let v = (v0 - self.one[c]) * g / (1.0 + g);
            let low = v + self.one[c];
            self.one[c] = low + v;
            return if shape == EchoShape::LowPass { low } else { v0 - low };
        }
        let pick = |o: [f32; 3]| match shape {
            EchoShape::LowPass => o[0],
            EchoShape::HighPass => o[2],
            _ => o[1],
        };
        let y = pick(self.svf[0][c].tick(x, g, self.k, self.voice));
        if self.slope == 24 { pick(self.svf[1][c].tick(y, g, self.k, self.voice)) } else { y }
    }
}

/// A pitch shifter of two heads sweeping a short window, crossfaded.
struct Shifter {
    line: Line,
    phase: f32,
}

impl Shifter {
    fn tick(&mut self, x: f32, ratio: f32, window: f32) -> f32 {
        self.line.write(x);
        self.phase = (self.phase + (1.0 - ratio) / window).rem_euclid(1.0);
        let other = (self.phase + 0.5) % 1.0;
        let w = |p: f32| 1.0 - (2.0 * p - 1.0).abs();
        self.line.read(1.0 + self.phase * window) * w(self.phase) + self.line.read(1.0 + other * window) * w(other)
    }
}

struct Allpass {
    line: Line,
    len: f32,
}

impl Allpass {
    fn tick(&mut self, x: f32, g: f32) -> f32 {
        let held = self.line.read(self.len);
        let v = x + g * held;
        self.line.write(v);
        held - g * v
    }
}

/// Equal power gains for `pan`, both 1 in the middle.
fn pan_gains(pan: f32) -> [f32; 2] {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
    [a.cos() * SQRT_2, a.sin() * SQRT_2]
}

/// A balance: turning towards one side lowers the other.
fn balance(pan: f32) -> [f32; 2] {
    [(1.0 - pan).clamp(0.0, 1.0), (1.0 + pan).clamp(0.0, 1.0)]
}

fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// How much side the input and the output keep at `width`: under full width the input narrows
/// to mono first, then the output; over it the output's side grows.
pub fn widths(width: f32) -> (f32, f32) {
    if width >= 1.0 { (1.0, width) } else { ((2.0 * width - 1.0).max(0.0), (2.0 * width).clamp(0.0, 1.0)) }
}

fn mid_side([a, b]: [f32; 2]) -> [f32; 2] {
    [0.5 * (a + b), 0.5 * (a - b)]
}

pub struct Echo {
    lines: [Line; 2],
    heads: [Head; 2],
    filters: [Filter; DELAY_FILTERS],
    shifters: [Shifter; 2],
    diffusers: [[Allpass; 4]; 2],
    hold: [f32; 2],
    hold_at: f32,
    env: f32,
    gain: f32,
    /// The wet input's and output's gains, gliding to their settings.
    in_gain: [f32; 2],
    out_gain: [f32; 2],
    /// Frames the input has been silent, and how far the loop is held down for it.
    quiet: usize,
    tame: f32,
    /// About the most the loop lifts any frequency each pass.
    loop_peak: f32,
    d: Delay,
    rate: f32,
    started: bool,
}

impl Echo {
    /// Longest gap before another repeat can emerge. Read both heads while
    /// a time change is gliding or crossfading, in the effect's own rate.
    pub(super) fn gap_seconds(&self) -> f32 {
        let [left, right] = self.heads.each_ref().map(|h| {
            let frames = h.target.max(h.now);
            if h.fade < 1.0 { frames.max(h.from) } else { frames }
        });
        let frames = if self.d.tap_delay { left + right } else { left.max(right) };
        frames / self.rate + if self.d.pitched() { PITCH_SECS } else { 0.0 }
    }

    pub fn new(rate: f32) -> Echo {
        let len = (DELAY_LONGEST * rate) as usize + 8;
        let window = (PITCH_SECS * rate) as usize + 8;
        let scale = rate / 44_100.0;
        let diffusers = || DIFFUSERS.map(|n| Allpass { line: Line::new((n as f32 * scale) as usize + 8), len: n as f32 * scale });
        Echo {
            lines: [Line::new(len), Line::new(len)],
            heads: [Head { now: 1.0, from: 1.0, target: 1.0, fade: 1.0 }; 2],
            filters: [Filter::default(); DELAY_FILTERS],
            shifters: [Shifter { line: Line::new(window), phase: 0.0 }, Shifter { line: Line::new(window), phase: 0.0 }],
            diffusers: [diffusers(), diffusers()],
            hold: [0.0; 2],
            hold_at: 0.0,
            env: 0.0,
            gain: 1.0,
            in_gain: [1.0; 2],
            out_gain: [1.0; 2],
            quiet: 0,
            tame: 1.0,
            loop_peak: 0.0,
            d: Delay::default(),
            rate,
            started: false,
        }
    }

    pub fn configure(&mut self, d: &Delay, rate: f32, bpm: f32) {
        self.d = *d;
        let secs = d.seconds(bpm);
        for (h, s) in self.heads.iter_mut().zip(secs) {
            h.target = (s * rate).max(1.0);
            if !self.started {
                h.now = h.target;
                h.from = h.target;
            }
        }
        let (in_to, out_to) = Self::gains(d);
        if !self.started {
            (self.in_gain, self.out_gain) = (in_to, out_to);
        }
        self.started = true;
        for (i, (f, s)) in self.filters.iter_mut().zip(&d.filters).enumerate() {
            f.configure(s, i, d.routing, rate);
        }
        let peak = [0, 1].map(|c| {
            let mut live = self.filters.iter().filter(|f| f.live && f.sides[c]).map(|f| f.peak).peekable();
            match d.routing {
                Routing::Parallel if live.peek().is_some() => live.fold(0.0, f32::max),
                _ => live.product(),
            }
        });
        let fb = d.feedback * (1.0 - d.feedback_pan.max(0.0)).max(1.0 + d.feedback_pan.min(0.0));
        self.loop_peak = fb * peak[0].max(peak[1]);
    }

    /// The wet input's gains and the wet output's, by side.
    fn gains(d: &Delay) -> ([f32; 2], [f32; 2]) {
        let input = balance(d.input_pan).map(|g| g * gain(d.input_db));
        let (out, wet) = (balance(d.output_pan), balance(d.wet_pan));
        let level = gain(d.output_db) * gain(d.wet_db);
        (input, [out[0] * wet[0] * level, out[1] * wet[1] * level])
    }

    fn filter(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut out = x;
        match self.d.routing {
            Routing::Parallel => {
                let mut sum = [0.0; 2];
                let mut n = 0;
                for f in self.filters.iter_mut().filter(|f| f.live) {
                    for c in 0..2 {
                        sum[c] += f.tick(c, x[c]);
                    }
                    n += 1;
                }
                if n > 0 {
                    out = sum.map(|s| s / n as f32);
                }
            }
            _ => {
                for f in self.filters.iter_mut().filter(|f| f.live) {
                    for (c, o) in out.iter_mut().enumerate() {
                        *o = f.tick(c, *o);
                    }
                }
            }
        }
        out
    }

    fn shift(&mut self, x: [f32; 2]) -> [f32; 2] {
        let window = PITCH_SECS * self.rate;
        let semis = [self.d.pitch, if self.d.mirror { -self.d.pitch } else { self.d.pitch }];
        [0, 1].map(|c| self.shifters[c].tick(x[c], (semis[c] / 12.0).exp2(), window))
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let d = self.d;
        let rate = self.rate;
        let glide = 1.0 - (-1.0 / (GLIDE_SECS * rate)).exp();
        let fade_step = 1.0 / (FADE_SECS * rate);
        let smooth = 1.0 - (-1.0 / (SMOOTH_SECS * rate)).exp();
        let (attack, release) = ((-1.0 / (0.005 * rate)).exp(), (-1.0 / (0.25 * rate)).exp());
        let driven = d.drive_on && d.drive > 0.0;
        let drive = 1.0 + 3.0 * d.drive;
        let crushed = d.lofi_on && d.lofi > 0.0;
        let hold_len = 1.0 + 12.0 * d.lofi * d.lofi;
        let step = 2.0 / (16.0 - 10.0 * d.lofi).exp2();
        let diffuse = if d.diffuse_on { d.diffuse } else { 0.0 };
        let dynamics = if d.dynamics_on { d.dynamics } else { 0.0 };
        let frozen = d.frozen();
        let fb = if frozen { 1.0 } else { d.feedback };
        let fb = [fb * (1.0 - d.feedback_pan.max(0.0)) * if d.invert_left { -1.0 } else { 1.0 }, fb * (1.0 + d.feedback_pan.min(0.0)) * if d.invert_right { -1.0 } else { 1.0 }];
        let pitched = d.pitched();
        let start = d.start_right as usize;
        let taps: [(f32, [f32; 2], bool); TAPS] = d.taps.map(|t| (t.time, pan_gains(t.pan).map(|g| g * gain(t.level_db)), t.used && t.on));
        let any_tap = taps.iter().any(|t| t.2);
        let main = if d.main_on { pan_gains(d.main_pan).map(|g| g * gain(d.main_db)) } else { [0.0; 2] };
        let (in_to, out_to) = Self::gains(&d);
        let (in_side, out_side) = widths(d.width);
        let mute_after = (MUTE_SECS * rate) as usize;
        let muted = if d.auto_mute && !frozen && self.loop_peak > 1.0 { MUTED_GAIN / self.loop_peak } else { 1.0 };
        let hq = d.high_quality;
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0], frame[1]];
            for c in 0..2 {
                self.in_gain[c] += (in_to[c] - self.in_gain[c]) * smooth;
                self.out_gain[c] += (out_to[c] - self.out_gain[c]) * smooth;
            }
            let heard = x[0].abs().max(x[1].abs());
            self.quiet = if heard > SILENT { 0 } else { self.quiet.saturating_add(1) };
            let tame = if self.quiet > mute_after { muted } else { 1.0 };
            self.tame += (tame - self.tame) * smooth * if tame < self.tame { 0.1 } else { 1.0 };
            let mut v = [x[0] * self.in_gain[0], x[1] * self.in_gain[1]];
            if d.mid_side {
                v = mid_side(v);
                v[1] *= in_side;
            } else {
                let [m, s] = mid_side(v);
                v = [m + s * in_side, m - s * in_side];
            }
            for h in self.heads.iter_mut() {
                h.step(d.reading, glide, fade_step);
            }
            let echo = [self.heads[0].read(&self.lines[0], hq), self.heads[1].read(&self.lines[1], hq)];
            let lp = self.filter(echo);
            let mut wet = [lp[0] * main[0], lp[1] * main[1]];
            if pitched && !d.pitch_in_loop {
                wet = self.shift(wet);
            }
            if any_tap {
                for &(time, gain, _) in taps.iter().filter(|t| t.2) {
                    for c in 0..2 {
                        wet[c] += self.lines[c].read_as(self.heads[c].now * time, hq) * gain[c];
                    }
                }
            }
            let (input, back, fb) = if frozen {
                ([0.0; 2], echo, fb)
            } else if d.tap_delay {
                ([0.5 * (v[0] + v[1]), lp[0]], lp, fb.map(|g| g * self.tame))
            } else if d.ping_pong {
                let mut p = [0.0; 2];
                p[start] = 0.5 * (v[0] + v[1]);
                (p, lp, fb.map(|g| g * self.tame))
            } else {
                (v, lp, fb.map(|g| g * self.tame))
            };
            let feed = if d.tap_delay {
                [0.0, back[1] * fb[1]]
            } else if d.ping_pong { [back[1] * fb[1], back[0] * fb[0]] } else { [(1.0 - d.cross) * back[0] * fb[0] + d.cross * back[1] * fb[1], (1.0 - d.cross) * back[1] * fb[1] + d.cross * back[0] * fb[0]] };
            let mut w = [input[0] + feed[0], input[1] + feed[1]];
            if !frozen {
                if driven {
                    w = w.map(|v| (v * drive).tanh() / drive);
                }
                if crushed {
                    self.hold_at += 1.0;
                    if self.hold_at >= hold_len {
                        self.hold_at -= hold_len;
                        self.hold = w.map(|v| (v / step).round() * step);
                    }
                    w = self.hold;
                }
                if diffuse > 0.0 {
                    for (c, v) in w.iter_mut().enumerate() {
                        let mut y = *v;
                        for a in self.diffusers[c].iter_mut() {
                            y = a.tick(y, 0.6);
                        }
                        *v += diffuse * (y - *v);
                    }
                }
                if dynamics.abs() > 1e-3 {
                    let level = w[0].abs().max(w[1].abs());
                    self.env = level + (self.env - level) * if level > self.env { attack } else { release };
                    let target = if dynamics < 0.0 {
                        let threshold = -dynamics * 0.25;
                        (self.env / threshold.max(1e-4)).min(1.0).powi(2)
                    } else {
                        let threshold = 1.0 - 0.95 * dynamics;
                        if self.env > threshold { (threshold / self.env).powf(0.75) } else { 1.0 }
                    };
                    self.gain += (target - self.gain) * 0.002;
                    w = w.map(|v| v * self.gain);
                }
                if pitched && d.pitch_in_loop {
                    w = self.shift(w);
                }
            }
            for (line, v) in self.lines.iter_mut().zip(w) {
                line.write(limit(v));
            }
            if d.tap_delay {
                wet = [0.5 * (wet[0] + wet[1]); 2];
            }
            wet = [wet[0] * self.out_gain[0], wet[1] * self.out_gain[1]];
            if d.mid_side {
                wet = [wet[0] + wet[1], wet[0] - wet[1]];
            }
            let [mid, side] = mid_side(wet);
            let side = side * out_side;
            frame[0] = x[0] * (1.0 - d.mix) + (mid + side) * d.mix;
            frame[1] = x[1] * (1.0 - d.mix) + (mid - side) * d.mix;
        }
    }
}

/// Holds the loop near full scale, untouched below it.
fn limit(v: f32) -> f32 {
    const ROOM: f32 = 0.25;
    let a = v.abs();
    if a <= 1.0 {
        if a < 1e-20 { 0.0 } else { v }
    } else {
        v.signum() * (1.0 + ROOM * ((a - 1.0) / ROOM).tanh())
    }
}

/// The loop filters' combined response on `side` (0 left, 1 right) at each of `freqs`, in dB.
pub fn echo_side_response(d: &Delay, rate: f32, freqs: &[f32], side: usize) -> Vec<f32> {
    let mut out = vec![0.0; freqs.len()];
    let curves: Vec<Vec<f32>> = d.filters.iter().enumerate().filter(|(i, f)| f.used && f.on && filter_sides(*i, d.routing)[side & 1]).map(|(_, f)| filter_side_response(f, rate, freqs, side)).collect();
    if curves.is_empty() {
        return out;
    }
    for (k, o) in out.iter_mut().enumerate() {
        *o = match d.routing {
            Routing::Parallel => {
                let sum: f32 = curves.iter().map(|c| 10f32.powf(c[k] / 20.0)).sum::<f32>() / curves.len() as f32;
                20.0 * sum.max(1e-6).log10()
            }
            _ => curves.iter().map(|c| c[k]).sum(),
        };
    }
    out
}

/// The loop filters' combined response at each of `freqs`, in dB, the sides averaged.
pub fn echo_response(d: &Delay, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let left = echo_side_response(d, rate, freqs, 0);
    let right = echo_side_response(d, rate, freqs, 1);
    left.iter().zip(&right).map(|(a, b)| 0.5 * (a + b)).collect()
}

/// One loop filter's response at each of `freqs`, in dB, at its own frequency.
pub fn filter_response(f: &EchoFilter, rate: f32, freqs: &[f32]) -> Vec<f32> {
    response(f, f.freq, rate, freqs)
}

/// One loop filter's response on `side` at each of `freqs`, in dB, its pan spreading the frequency.
pub fn filter_side_response(f: &EchoFilter, rate: f32, freqs: &[f32], side: usize) -> Vec<f32> {
    response(f, side_freqs(f)[side & 1], rate, freqs)
}

fn response(f: &EchoFilter, freq: f32, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut bq = Biquad::default();
    let (shape, stages) = match (f.shape, f.slope) {
        (EchoShape::LowPass, 6) => (Shape::LowPass1, 1.0),
        (EchoShape::HighPass, 6) => (Shape::HighPass1, 1.0),
        (EchoShape::LowPass, s) => (Shape::LowPass, if s >= 24 { 2.0 } else { 1.0 }),
        (EchoShape::HighPass, s) => (Shape::HighPass, if s >= 24 { 2.0 } else { 1.0 }),
        (EchoShape::BandPass, s) => (Shape::BandPass, if s >= 24 { 2.0 } else { 1.0 }),
        (EchoShape::Bell, _) => (Shape::Bell, 1.0),
        (EchoShape::LowShelf, _) => (Shape::LowShelf, 1.0),
        (EchoShape::HighShelf, _) => (Shape::HighShelf, 1.0),
        (EchoShape::Notch, _) => (Shape::Notch, 1.0),
    };
    bq.set(shape, freq.clamp(10.0, rate * 0.45), f.q.max(0.1), f.gain_db, rate);
    freqs.iter().map(|&fr| bq.magnitude_db(fr, rate) * stages).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::{RATE, peak, rms, sine};

    fn impulse(frames: usize) -> Vec<f32> {
        let mut buf = vec![0.0; frames * 2];
        buf[0] = 1.0;
        buf[1] = 1.0;
        buf
    }

    fn clean() -> Delay {
        let mut d = Delay { beats: 0.5, feedback: 0.5, mix: 1.0, ..Delay::default() };
        d.filters = [EchoFilter::default(); DELAY_FILTERS];
        d
    }

    #[test]
    fn echoes_land_on_the_beat_and_fade() {
        let mut e = Echo::new(RATE);
        e.configure(&clean(), RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let at = |i: usize| buf[i * 2].abs();
        let beat = (RATE * 0.25) as usize;
        assert!(at(beat) > 0.9, "first echo after half a beat at 120: {}", at(beat));
        assert!((at(2 * beat) - 0.5).abs() < 0.05, "second at the feedback: {}", at(2 * beat));
        assert!(at(beat / 2) < 1e-3);
    }

    #[test]
    fn ping_pong_alternates_sides_from_the_chosen_one() {
        for start_right in [false, true] {
            let mut e = Echo::new(RATE);
            e.configure(&Delay { ping_pong: true, start_right, feedback: 0.8, ..clean() }, RATE, 120.0);
            let mut buf = impulse(RATE as usize);
            e.process(&mut buf);
            let beat = (RATE * 0.25) as usize;
            let (first, second) = ([buf[beat * 2], buf[beat * 2 + 1]], [buf[beat * 4], buf[beat * 4 + 1]]);
            let (a, b) = if start_right { (1, 0) } else { (0, 1) };
            assert!(first[a] > 0.3 && first[b].abs() < 1e-3, "{first:?}");
            assert!(second[b] > 0.3 && second[a].abs() < 1e-3, "{second:?}");
        }
    }

    #[test]
    fn spread_sets_the_right_side_apart() {
        let mut e = Echo::new(RATE);
        e.configure(&Delay { spread: 2.0, feedback: 0.0, ..clean() }, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let beat = (RATE * 0.25) as usize;
        assert!(buf[beat * 2] > 0.9 && buf[beat * 2 + 1].abs() < 1e-3);
        assert!(buf[beat * 4 + 1] > 0.9);
    }

    #[test]
    fn unlinked_sides_keep_their_own_times() {
        let d = Delay { link: false, beats: 0.5, offset: 1.5, beats_right: 1.0, offset_right: 4.0 / 3.0, ..clean() };
        let [l, r] = d.seconds(120.0);
        assert!((l - 0.375).abs() < 1e-5 && (r - 2.0 / 3.0).abs() < 1e-5, "dotted eighth left, quarter triplet right: {l} {r}");
        let ms = Delay { sync: false, link: false, time_ms: 100.0, time_ms_right: 250.0, ..clean() };
        assert_eq!(ms.seconds(120.0), [0.1, 0.25]);
    }

    #[test]
    fn tap_then_delay_plays_once_then_repeats_from_there() {
        let d = Delay { tap_delay: true, link: false, beats: 0.5, beats_right: 0.5, feedback: 0.5, ..clean() };
        let mut e = Echo::new(RATE);
        e.configure(&d, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let step = (RATE * 0.25) as usize;
        let at = |i: usize| [buf[i * 2], buf[i * 2 + 1]];
        assert!(at(step)[0] > 0.2 && (at(step)[0] - at(step)[1]).abs() < 1e-6, "the tap, in the middle: {:?}", at(step));
        assert!(at(2 * step)[0] > 0.2, "then the delay: {:?}", at(2 * step));
        assert!(at(3 * step)[0] > 0.05 && at(3 * step)[0] < at(2 * step)[0], "and its feedback");
    }

    #[test]
    fn low_quality_reads_between_samples_by_a_line() {
        let mut e = Echo::new(RATE);
        e.configure(&Delay { high_quality: false, sync: false, time_ms: 10.01, feedback: 0.0, ..clean() }, RATE, 120.0);
        let mut buf = sine(1000.0, 0.5, 4800);
        e.process(&mut buf);
        assert!(buf.iter().all(|v| v.is_finite()) && peak(&buf[4800..]) > 0.4);
    }

    #[test]
    fn taps_read_along_the_line() {
        let mut d = Delay { feedback: 0.0, ..clean() };
        d.add_tap(0.5).unwrap();
        let mut e = Echo::new(RATE);
        e.configure(&d, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let half = (RATE * 0.125) as usize;
        let want = 10f32.powf(-6.0 / 20.0);
        assert!((buf[half * 2] - want).abs() < 0.02, "a centered tap at half the time: {}", buf[half * 2]);
    }

    #[test]
    fn feedback_past_unity_holds_under_full_scale() {
        let mut e = Echo::new(RATE);
        e.configure(&Delay { feedback: 2.0, drive: 0.5, ..clean() }, RATE, 120.0);
        let mut buf = sine(220.0, 0.5, RATE as usize * 4);
        e.process(&mut buf);
        assert!(peak(&buf) <= 1.6, "{}", peak(&buf));
        assert!(rms(&buf[buf.len() / 2..]) > 0.2, "it keeps going");
    }

    #[test]
    fn freeze_holds_the_loop_and_takes_nothing_new() {
        let d = Delay { feedback: 0.3, ..clean() };
        let run = |late: &mut Vec<f32>| {
            let mut e = Echo::new(RATE);
            e.configure(&d, RATE, 120.0);
            let mut buf = sine(220.0, 0.5, RATE as usize / 2);
            e.process(&mut buf);
            e.configure(&Delay { freeze: 1.0, ..d }, RATE, 120.0);
            e.process(late);
            late.clone()
        };
        let quiet = run(&mut vec![0.0; RATE as usize * 2]);
        let loud = run(&mut sine(880.0, 0.5, RATE as usize * 2));
        assert!(rms(&quiet[quiet.len() - RATE as usize / 2..]) > 0.1, "still sounding");
        assert!(quiet.iter().zip(&loud).all(|(a, b)| (a - b).abs() < 1e-6), "the input doesn't reach the echoes");
    }

    #[test]
    fn a_low_pass_in_the_loop_darkens_each_echo() {
        let plain = Delay { feedback: 0.9, ..clean() };
        let mut dark = plain;
        dark.add_filter(EchoShape::LowPass, 800.0).unwrap();
        let windows = |d: &Delay| {
            let mut e = Echo::new(RATE);
            e.configure(d, RATE, 120.0);
            let mut buf = sine(5000.0, 0.5, RATE as usize / 8);
            buf.resize(RATE as usize * 3, 0.0);
            e.process(&mut buf);
            let beat = (RATE * 0.25) as usize;
            [1, 4].map(|k| rms(&buf[(k * beat) * 2..(k * beat + beat / 2) * 2]))
        };
        let (p, d) = (windows(&plain), windows(&dark));
        assert!(d[0] < p[0] * 0.05 && d[1] < p[1] * 0.01, "{p:?} then {d:?}");
    }

    #[test]
    fn pitch_in_the_loop_climbs_each_pass() {
        let d = Delay { pitch: 12.0, feedback: 0.8, ..clean() };
        let mut e = Echo::new(RATE);
        e.configure(&d, RATE, 120.0);
        let mut buf = sine(220.0, 0.5, RATE as usize / 8);
        buf.resize(RATE as usize * 2, 0.0);
        e.process(&mut buf);
        let beat = (RATE * 0.25) as usize;
        let crossings = |k: usize| buf[(k * beat + 1000) * 2..(k * beat + 4000) * 2].chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        let (one, two) = (crossings(1), crossings(2));
        assert!(two as f32 > one as f32 * 1.6, "an octave up each pass: {one} then {two}");
    }

    #[test]
    fn the_editor_sees_the_loop_filters() {
        let mut d = Delay { filters: [EchoFilter::default(); DELAY_FILTERS], ..Delay::default() };
        d.add_filter(EchoShape::HighPass, 500.0).unwrap();
        let r = echo_response(&d, RATE, &[50.0, 5000.0]);
        assert!(r[0] < -20.0 && r[1].abs() < 1.0, "{r:?}");
    }

    /// The first echo's level on each side for `d` fed `buf`, over a quarter of the delay.
    fn first_echo(d: &Delay, buf: Vec<f32>) -> [f32; 2] {
        let mut e = Echo::new(RATE);
        e.configure(d, RATE, 120.0);
        let mut buf = buf;
        buf.resize(RATE as usize * 2, 0.0);
        e.process(&mut buf);
        let beat = (RATE * 0.25) as usize;
        let side = |c: usize| rms(&buf[beat * 2..(beat + beat / 4) * 2].chunks(2).map(|f| f[c]).collect::<Vec<_>>());
        [side(0), side(1)]
    }

    #[test]
    fn steeper_slopes_cut_harder() {
        let cut = |slope: u8| {
            let mut d = Delay { feedback: 0.0, ..clean() };
            let i = d.add_filter(EchoShape::LowPass, 1000.0).unwrap();
            d.filters[i].slope = slope;
            d.filters[i].style = daw_core::fx::FilterStyle::Clean;
            first_echo(&d, sine(4000.0, 0.5, RATE as usize / 4))[0]
        };
        let (six, twelve, twentyfour) = (cut(6), cut(12), cut(24));
        assert!(six > twelve * 2.0 && twelve > twentyfour * 2.0, "{six} {twelve} {twentyfour}");
        let mut d = clean();
        let i = d.add_filter(EchoShape::LowPass, 1000.0).unwrap();
        d.filters[i].slope = 24;
        let r = echo_response(&d, RATE, &[4000.0]);
        d.filters[i].slope = 6;
        assert!(r[0] < echo_response(&d, RATE, &[4000.0])[0] - 20.0, "the display follows");
    }

    #[test]
    fn filter_pan_spreads_its_frequency_between_the_sides() {
        let mut d = Delay { feedback: 0.0, ..clean() };
        let i = d.add_filter(EchoShape::LowPass, 1000.0).unwrap();
        d.filters[i].pan = -1.0;
        let [l, r] = first_echo(&d, sine(2000.0, 0.5, RATE as usize / 4));
        assert!(r > l * 4.0, "the left cuts at 250 Hz, the right at 4 kHz: {l} {r}");
        let curves = [0, 1].map(|s| echo_side_response(&d, RATE, &[2000.0], s)[0]);
        assert!(curves[0] < curves[1] - 12.0, "{curves:?}");
    }

    #[test]
    fn per_side_routing_sends_odd_filters_left_and_even_right() {
        let mut d = Delay { feedback: 0.0, routing: Routing::PerChannel, ..clean() };
        d.add_filter(EchoShape::HighPass, 4000.0).unwrap();
        let [l, r] = first_echo(&d, sine(200.0, 0.5, RATE as usize / 4));
        assert!(r > l * 10.0, "the first filter only cuts the left: {l} {r}");
        d.add_filter(EchoShape::HighPass, 4000.0).unwrap();
        let [_, r] = first_echo(&d, sine(200.0, 0.5, RATE as usize / 4));
        assert!(r < l * 2.0, "and the second the right");
    }

    #[test]
    fn mid_side_puts_the_spread_on_the_side() {
        let d = Delay { spread: 2.0, feedback: 0.0, ..clean() };
        let mut e = Echo::new(RATE);
        e.configure(&Delay { mid_side: true, ..d }, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let beat = (RATE * 0.25) as usize;
        assert!(buf[beat * 2] > 0.9 && (buf[beat * 2] - buf[beat * 2 + 1]).abs() < 1e-4, "a mono input stays in the middle");
        assert!(buf[beat * 4].abs() < 1e-3, "and leaves the side line empty");
    }

    #[test]
    fn narrowing_monos_the_input_before_the_output() {
        let left_only = || {
            let mut b = vec![0.0; RATE as usize * 2];
            b[0] = 1.0;
            b
        };
        let d = Delay { spread: 2.0, feedback: 0.0, ..clean() };
        let run = |width: f32| {
            let mut e = Echo::new(RATE);
            e.configure(&Delay { width, ..d }, RATE, 120.0);
            let mut buf = left_only();
            e.process(&mut buf);
            let beat = (RATE * 0.25) as usize;
            (buf[beat * 2], buf[beat * 2 + 1], buf[beat * 4 + 1])
        };
        let (l, _, r) = run(1.0);
        assert!(l > 0.9 && r.abs() < 1e-3, "full width keeps the sides apart");
        let (l, _, r) = run(0.5);
        assert!((l - 0.5).abs() < 0.02 && (r - 0.5).abs() < 0.02, "half width monos the input only: {l} {r}");
        let (l, rr, _) = run(0.0);
        assert!((l - rr).abs() < 1e-4, "none monos the output too");
    }

    #[test]
    fn wet_main_and_gains_shape_only_the_echoes() {
        let base = Delay { feedback: 0.0, mix: 0.5, ..clean() };
        let level = |d: &Delay| first_echo(d, impulse(1).into_iter().chain(std::iter::repeat(0.0)).take(4).collect());
        let plain = level(&base);
        let quieter = level(&Delay { wet_db: -6.0, ..base });
        assert!((quieter[0] / plain[0] - 0.5).abs() < 0.02, "{plain:?} {quieter:?}");
        let panned = level(&Delay { wet_pan: 1.0, ..base });
        assert!(panned[0] < 1e-6 && (panned[1] / plain[1] - 1.0).abs() < 0.02, "{panned:?}");
        let mut taps = Delay { main_on: false, ..base };
        assert!(level(&taps)[0] < 1e-6, "the main echo can be turned off");
        taps.add_tap(0.5);
        let mut e = Echo::new(RATE);
        e.configure(&taps, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        assert!(buf[(RATE * 0.125) as usize * 2] > 0.1, "while the taps still play");
        let mut e = Echo::new(RATE);
        e.configure(&Delay { input_db: -36.0, output_db: 6.0, ..base }, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        assert!((buf[0] - 0.5).abs() < 1e-6, "the dry signal is untouched");
        let beat = (RATE * 0.25) as usize;
        assert!((buf[beat * 2] / 0.5 - gain(-30.0)).abs() < 0.005, "the echo takes both: {}", buf[beat * 2]);
    }

    #[test]
    fn a_ringing_loop_is_quietened_once_the_input_stops() {
        let run = |auto_mute: bool| {
            let mut d = Delay { feedback: 0.6, auto_mute, ..clean() };
            let i = d.add_filter(EchoShape::LowPass, 1000.0).unwrap();
            d.filters[i].q = 12.0;
            let mut e = Echo::new(RATE);
            e.configure(&d, RATE, 120.0);
            let mut buf = sine(1000.0, 0.5, RATE as usize / 8);
            buf.resize(RATE as usize * 6 * 2, 0.0);
            e.process(&mut buf);
            rms(&buf[buf.len() - RATE as usize..])
        };
        let (left, muted) = (run(false), run(true));
        assert!(left > 0.05, "it rings by itself: {left}");
        assert!(muted < left * 0.01, "until muted: {muted}");
    }

    #[test]
    fn effects_switch_off_apart_from_their_amounts_and_pitch_lengthens_the_shortest_time() {
        let d = Delay { drive: 1.0, feedback: 1.2, ..clean() };
        let run = |d: &Delay| {
            let mut e = Echo::new(RATE);
            e.configure(d, RATE, 120.0);
            let mut buf = sine(220.0, 0.9, RATE as usize);
            e.process(&mut buf);
            buf
        };
        let off = run(&Delay { drive_on: false, ..d });
        let none = run(&Delay { drive: 0.0, ..d });
        assert!(off.iter().zip(&none).all(|(a, b)| (a - b).abs() < 1e-6));
        assert!(run(&d).iter().zip(&none).any(|(a, b)| (a - b).abs() > 1e-3));
        let short = Delay { sync: false, time_ms: 10.0, ..clean() };
        assert!((short.seconds(120.0)[0] - 0.01).abs() < 1e-6);
        assert!((Delay { pitch: 5.0, ..short }.seconds(120.0)[0] - 0.045).abs() < 1e-6);
        assert!((Delay { pitch: 5.0, pitch_on: false, ..short }.seconds(120.0)[0] - 0.01).abs() < 1e-6);
    }

    #[test]
    fn freeze_is_a_dial_modulation_can_reach() {
        let mut b = daw_core::fx::Builtin::Delay(clean());
        let i = b.params().iter().position(|p| p.name == "Freeze").unwrap();
        b.set(i, 0.7);
        let daw_core::fx::Builtin::Delay(d) = b else { unreachable!() };
        assert!(d.frozen());
    }
}
