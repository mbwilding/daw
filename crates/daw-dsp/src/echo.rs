//! The delay: two lines read like tape or stretched, taps along them, and a feedback loop of
//! filters, drive, lo-fi, diffusion, dynamics and pitch.

use crate::biquad::{Biquad, Shape};
use daw_core::fx::{DELAY_FILTERS, DELAY_LONGEST, Delay, EchoFilter, EchoShape, Reading, Routing, TAPS};
use std::f32::consts::PI;

const FADE_SECS: f32 = 0.05;
const GLIDE_SECS: f32 = 0.12;
const PITCH_SECS: f32 = 0.05;
const DIFFUSERS: [usize; 4] = [142, 107, 379, 277];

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

    fn read(&self, line: &Line) -> f32 {
        if self.fade >= 1.0 {
            return line.read(self.now);
        }
        let a = (self.fade * PI * 0.5).sin();
        let b = (self.fade * PI * 0.5).cos();
        line.read(self.now) * a + line.read(self.from) * b
    }
}

/// A state variable filter whose input and resonance can be driven.
#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

fn soft(x: f32, drive: f32) -> f32 {
    if drive <= 0.0 { x } else { (x * drive).tanh() / drive }
}

/// What one loop filter needs on the audio thread.
#[derive(Clone, Copy, Default)]
struct Filter {
    live: bool,
    shape: Option<EchoShape>,
    svf: [Svf; 2],
    bq: Biquad,
    g: f32,
    k: f32,
    voice: (f32, f32, f32),
    weight: [f32; 2],
}

impl Filter {
    fn configure(&mut self, f: &EchoFilter, routing: Routing, rate: f32) {
        self.live = f.used && f.on;
        if !self.live {
            return;
        }
        if self.shape != Some(f.shape) {
            self.svf = Default::default();
            self.bq.reset();
        }
        self.shape = Some(f.shape);
        let freq = f.freq.clamp(10.0, rate * 0.45);
        self.g = (PI * freq / rate).tan();
        self.k = 1.0 / f.q.max(0.1);
        self.voice = f.style.voice();
        if !f.shape.styled() {
            let shape = match f.shape {
                EchoShape::Bell => Shape::Bell,
                EchoShape::LowShelf => Shape::LowShelf,
                EchoShape::HighShelf => Shape::HighShelf,
                _ => Shape::Notch,
            };
            self.bq.set(shape, freq, f.q.max(0.1), f.gain_db, rate);
        }
        self.weight = match routing {
            Routing::PerChannel => [(f.pan <= 0.0) as u8 as f32, (f.pan >= 0.0) as u8 as f32],
            _ => [(1.0 - f.pan).clamp(0.0, 1.0), (1.0 + f.pan).clamp(0.0, 1.0)],
        };
    }

    fn tick(&mut self, c: usize, x: f32) -> f32 {
        let Some(shape) = self.shape else { return x };
        if !shape.styled() {
            return self.bq.tick(c, x);
        }
        let (drive, hold, bend) = self.voice;
        let s = &mut self.svf[c];
        let v0 = soft(x + bend * s.ic1 * 0.5, drive);
        let k = self.k + hold * (s.ic1 * self.k).abs().min(4.0) * 0.25;
        let a1 = 1.0 / (1.0 + self.g * (self.g + k));
        let a2 = self.g * a1;
        let a3 = self.g * a2;
        let v3 = v0 - s.ic2;
        let v1 = a1 * s.ic1 + a2 * v3;
        let v2 = s.ic2 + a2 * s.ic1 + a3 * v3;
        s.ic1 = soft(2.0 * v1 - s.ic1, drive * 0.5);
        s.ic2 = 2.0 * v2 - s.ic2;
        match shape {
            EchoShape::LowPass => v2,
            EchoShape::HighPass => v0 - k * v1 - v2,
            _ => k * v1,
        }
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

pub struct Echo {
    lines: [Line; 2],
    heads: [Head; 2],
    filters: [Filter; DELAY_FILTERS],
    shifters: [Shifter; 2],
    diffusers: [[Allpass; 4]; 2],
    hold: [f32; 2],
    hold_at: f32,
    env_in: f32,
    env_wet: f32,
    gain: f32,
    d: Delay,
    rate: f32,
    started: bool,
}

impl Echo {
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
            env_in: 0.0,
            env_wet: 0.0,
            gain: 1.0,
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
        self.started = true;
        for (f, s) in self.filters.iter_mut().zip(&d.filters) {
            f.configure(s, d.routing, rate);
        }
    }

    fn filter(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut out = x;
        match self.d.routing {
            Routing::Parallel => {
                let mut sum = [0.0; 2];
                let mut n = 0;
                for f in self.filters.iter_mut().filter(|f| f.live) {
                    for c in 0..2 {
                        let y = f.tick(c, x[c]);
                        sum[c] += x[c] + f.weight[c] * (y - x[c]);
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
                        let y = f.tick(c, *o);
                        *o += f.weight[c] * (y - *o);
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
        let (attack, release) = ((-1.0 / (0.005 * rate)).exp(), (-1.0 / (0.25 * rate)).exp());
        let drive = 1.0 + 3.0 * d.drive;
        let hold_len = 1.0 + 12.0 * d.lofi * d.lofi;
        let step = 2.0 / (16.0 - 10.0 * d.lofi).exp2();
        let fb = if d.freeze { 1.0 } else { d.feedback };
        let fb = [fb * (1.0 - d.feedback_pan.max(0.0)) * if d.invert_left { -1.0 } else { 1.0 }, fb * (1.0 + d.feedback_pan.min(0.0)) * if d.invert_right { -1.0 } else { 1.0 }];
        let pitched = d.pitch.abs() > 1e-3;
        let start = d.start_right as usize;
        let taps: [(f32, [f32; 2], bool); TAPS] = d.taps.map(|t| {
            let level = 10f32.powf(t.level_db / 20.0);
            let a = (t.pan.clamp(-1.0, 1.0) + 1.0) * PI * 0.25;
            (t.time, [a.cos() * level * std::f32::consts::SQRT_2, a.sin() * level * std::f32::consts::SQRT_2], t.used && t.on)
        });
        let any_tap = taps.iter().any(|t| t.2);
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0], frame[1]];
            for h in self.heads.iter_mut() {
                h.step(d.reading, glide, fade_step);
            }
            let echo = [self.heads[0].read(&self.lines[0]), self.heads[1].read(&self.lines[1])];
            let mut wet = echo;
            let mut lp = echo;
            if !d.freeze {
                lp = self.filter(lp);
                if d.drive > 0.0 {
                    lp = lp.map(|v| (v * drive).tanh() / drive);
                }
                if d.lofi > 0.0 {
                    self.hold_at += 1.0;
                    if self.hold_at >= hold_len {
                        self.hold_at -= hold_len;
                        self.hold = lp.map(|v| (v / step).round() * step);
                    }
                    lp = self.hold;
                }
                if d.diffuse > 0.0 {
                    let g = 0.6;
                    for (c, v) in lp.iter_mut().enumerate() {
                        let mut y = *v;
                        for a in self.diffusers[c].iter_mut() {
                            y = a.tick(y, g);
                        }
                        *v += d.diffuse * (y - *v);
                    }
                }
                if d.dynamics.abs() > 1e-3 {
                    let level = lp[0].abs().max(lp[1].abs());
                    self.env_wet = level + (self.env_wet - level) * if level > self.env_wet { attack } else { release };
                    let heard = x[0].abs().max(x[1].abs());
                    self.env_in = heard + (self.env_in - heard) * if heard > self.env_in { attack } else { release };
                    let target = if d.dynamics < 0.0 {
                        let threshold = -d.dynamics * 0.25;
                        (self.env_wet / threshold.max(1e-4)).min(1.0).powi(2)
                    } else {
                        let key = self.env_wet.max(self.env_in);
                        let threshold = 1.0 - 0.95 * d.dynamics;
                        if key > threshold { (threshold / key).powf(0.75) } else { 1.0 }
                    };
                    self.gain += (target - self.gain) * 0.002;
                    lp = lp.map(|v| v * self.gain);
                    wet = wet.map(|v| v * self.gain);
                }
                if pitched && d.pitch_in_loop {
                    lp = self.shift(lp);
                }
            }
            if pitched && !d.pitch_in_loop {
                wet = self.shift(wet);
            }
            if any_tap {
                for &(time, gain, _) in taps.iter().filter(|t| t.2) {
                    for c in 0..2 {
                        wet[c] += self.lines[c].read(self.heads[c].now * time) * gain[c];
                    }
                }
            }
            let input = if d.freeze {
                [0.0; 2]
            } else if d.ping_pong {
                let mono = 0.5 * (x[0] + x[1]);
                let mut v = [0.0; 2];
                v[start] = mono;
                v
            } else {
                x
            };
            let feed = if d.ping_pong { [lp[1] * fb[1], lp[0] * fb[0]] } else { [(1.0 - d.cross) * lp[0] * fb[0] + d.cross * lp[1] * fb[1], (1.0 - d.cross) * lp[1] * fb[1] + d.cross * lp[0] * fb[0]] };
            for c in 0..2 {
                self.lines[c].write(limit(input[c] + feed[c]));
            }
            let mid = 0.5 * (wet[0] + wet[1]);
            let side = 0.5 * (wet[0] - wet[1]) * d.width;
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

/// The loop filters' combined response at each of `freqs`, in dB, for the editor.
pub fn echo_response(d: &Delay, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; freqs.len()];
    let live: Vec<&EchoFilter> = d.filters.iter().filter(|f| f.used && f.on).collect();
    if live.is_empty() {
        return out;
    }
    let curves: Vec<Vec<f32>> = live.iter().map(|f| filter_response(f, rate, freqs)).collect();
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

/// One loop filter's response at each of `freqs`, in dB.
pub fn filter_response(f: &EchoFilter, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut bq = Biquad::default();
    let shape = match f.shape {
        EchoShape::LowPass => Shape::LowPass,
        EchoShape::HighPass => Shape::HighPass,
        EchoShape::BandPass => Shape::BandPass,
        EchoShape::Bell => Shape::Bell,
        EchoShape::LowShelf => Shape::LowShelf,
        EchoShape::HighShelf => Shape::HighShelf,
        EchoShape::Notch => Shape::Notch,
    };
    bq.set(shape, f.freq, f.q.max(0.1), f.gain_db, rate);
    freqs.iter().map(|&fr| bq.magnitude_db(fr, rate)).collect()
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
    fn taps_read_along_the_line() {
        let mut d = Delay { feedback: 0.0, ..clean() };
        d.add_tap(0.5).unwrap();
        let mut e = Echo::new(RATE);
        e.configure(&d, RATE, 120.0);
        let mut buf = impulse(RATE as usize);
        e.process(&mut buf);
        let half = (RATE * 0.125) as usize;
        let want = 10f32.powf(-6.0 / 20.0);
        assert!((buf[half * 2] - want).abs() < 0.02, "a centred tap at half the time: {}", buf[half * 2]);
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
            e.configure(&Delay { freeze: true, ..d }, RATE, 120.0);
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
        let mut d = Delay { feedback: 0.9, ..clean() };
        d.add_filter(EchoShape::LowPass, 800.0).unwrap();
        let mut e = Echo::new(RATE);
        e.configure(&d, RATE, 120.0);
        let mut buf = sine(5000.0, 0.5, RATE as usize / 8);
        buf.resize(RATE as usize * 3, 0.0);
        e.process(&mut buf);
        let beat = (RATE * 0.25) as usize;
        let window = |k: usize| rms(&buf[(k * beat) * 2..(k * beat + beat / 2) * 2]);
        assert!(window(4) < window(1) * 0.05, "{} then {}", window(1), window(4));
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
}
