//! Delay and reverb.

use daw_core::fx;

const MAX_DELAY_SECS: f32 = 8.0;

/// A tempo synced stereo delay with a darkening feedback path and optional ping pong.
pub struct Delay {
    buf: Vec<[f32; 2]>,
    at: usize,
    time: usize,
    feedback: f32,
    lp: f32,
    low: [f32; 2],
    mix: f32,
    cross: f32,
}

impl Delay {
    pub fn new(rate: f32, bpm: f32) -> Self {
        let longest = (4.0 * 60.0 / bpm.max(1.0)).min(MAX_DELAY_SECS);
        Delay { buf: vec![[0.0; 2]; (longest * rate) as usize + 2], at: 0, time: 1, feedback: 0.0, lp: 1.0, low: [0.0; 2], mix: 0.0, cross: 0.0 }
    }

    pub fn configure(&mut self, d: &fx::Delay, rate: f32, bpm: f32) {
        let secs = d.beats * 60.0 / bpm.max(1.0);
        self.time = ((secs * rate) as usize).clamp(1, self.buf.len() - 1);
        self.feedback = d.feedback.clamp(0.0, 0.95);
        self.lp = 1.0 - (-std::f32::consts::TAU * d.tone / rate).exp();
        self.mix = d.mix;
        self.cross = d.ping_pong;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let n = self.buf.len();
        for frame in buf.as_chunks_mut::<2>().0 {
            let read = self.buf[(self.at + n - self.time) % n];
            for c in 0..2 {
                self.low[c] += self.lp * (read[c] - self.low[c]);
            }
            let [l, r] = self.low;
            let x = [frame[0], frame[1]];
            let mono = 0.5 * (x[0] + x[1]);
            let feed = |own: f32, other: f32| (1.0 - self.cross) * own + self.cross * other;
            self.buf[self.at] = [
                (1.0 - self.cross) * x[0] + self.cross * mono + self.feedback * feed(l, r),
                (1.0 - self.cross) * x[1] + self.feedback * feed(r, l),
            ];
            self.at = (self.at + 1) % n;
            frame[0] = x[0] * (1.0 - self.mix) + read[0] * self.mix;
            frame[1] = x[1] * (1.0 - self.mix) + read[1] * self.mix;
        }
    }
}

struct Comb {
    buf: Vec<f32>,
    at: usize,
    store: f32,
}

impl Comb {
    fn tick(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.at];
        self.store = out * (1.0 - damp) + self.store * damp;
        if self.store.abs() < 1e-20 {
            self.store = 0.0;
        }
        self.buf[self.at] = x + self.store * feedback;
        self.at = (self.at + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    at: usize,
}

impl Allpass {
    fn tick(&mut self, x: f32) -> f32 {
        let held = self.buf[self.at];
        self.buf[self.at] = x + held * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        held - x
    }
}

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

/// Seconds the reverb's tail takes to fall 60 dB at `size`, for its lows and, with
/// `damping` taking the top off each pass, its highs.
pub fn reverb_decay(size: f32, damping: f32) -> (f32, f32) {
    let pass = COMBS.iter().sum::<usize>() as f32 / COMBS.len() as f32 / 44_100.0;
    let g = 0.7 + 0.28 * size.clamp(0.0, 1.0);
    let rt = |g: f32| -3.0 * pass / g.max(1e-3).log10();
    (rt(g), rt(g * (1.0 - 0.4 * damping.clamp(0.0, 1.0))))
}

/// The size whose lows take `secs` to fall 60 dB: [`reverb_decay`] backwards.
pub fn reverb_size(secs: f32) -> f32 {
    let pass = COMBS.iter().sum::<usize>() as f32 / COMBS.len() as f32 / 44_100.0;
    let g = 10f32.powf(-3.0 * pass / secs.max(1e-3));
    ((g - 0.7) / 0.28).clamp(0.0, 1.0)
}

/// The damping at `size` whose highs take `secs` to fall 60 dB.
pub fn reverb_damping(size: f32, secs: f32) -> f32 {
    let pass = COMBS.iter().sum::<usize>() as f32 / COMBS.len() as f32 / 44_100.0;
    let g = 0.7 + 0.28 * size.clamp(0.0, 1.0);
    let high = 10f32.powf(-3.0 * pass / secs.max(1e-3));
    ((1.0 - high / g) / 0.4).clamp(0.0, 1.0)
}

/// A Schroeder–Moorer reverb in the Freeverb arrangement, with a predelay.
pub struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    pre: Vec<[f32; 2]>,
    pre_at: usize,
    pre_len: usize,
    feedback: f32,
    damp: f32,
    wet: [f32; 2],
    dry: f32,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let len = |n: usize, c: usize| (((n + c * SPREAD) as f32 * scale) as usize).max(1);
        Reverb {
            combs: std::array::from_fn(|c| COMBS.iter().map(|&n| Comb { buf: vec![0.0; len(n, c)], at: 0, store: 0.0 }).collect()),
            allpasses: std::array::from_fn(|c| ALLPASSES.iter().map(|&n| Allpass { buf: vec![0.0; len(n, c)], at: 0 }).collect()),
            pre: vec![[0.0; 2]; (0.2 * rate) as usize + 1],
            pre_at: 0,
            pre_len: 0,
            feedback: 0.84,
            damp: 0.2,
            wet: [0.0; 2],
            dry: 1.0,
        }
    }

    pub fn configure(&mut self, r: &fx::Reverb, rate: f32) {
        self.feedback = 0.7 + 0.28 * r.size.clamp(0.0, 1.0);
        self.damp = 0.4 * r.damping.clamp(0.0, 1.0);
        self.pre_len = ((r.predelay_ms * 0.001 * rate) as usize).min(self.pre.len() - 1);
        let wet = 3.0 * r.mix;
        self.wet = [wet * (r.width / 2.0 + 0.5), wet * ((1.0 - r.width) / 2.0)];
        self.dry = 1.0 - r.mix;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let n = self.pre.len();
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0], frame[1]];
            self.pre[self.pre_at] = x;
            let delayed = self.pre[(self.pre_at + n - self.pre_len) % n];
            self.pre_at = (self.pre_at + 1) % n;
            let input = (delayed[0] + delayed[1]) * 0.015;
            let mut out = [0.0f32; 2];
            for c in 0..2 {
                let mut s = 0.0;
                for comb in &mut self.combs[c] {
                    s += comb.tick(input, self.feedback, self.damp);
                }
                for ap in &mut self.allpasses[c] {
                    s = ap.tick(s);
                }
                out[c] = s;
            }
            frame[0] = x[0] * self.dry + out[0] * self.wet[0] + out[1] * self.wet[1];
            frame[1] = x[1] * self.dry + out[1] * self.wet[0] + out[0] * self.wet[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn echoes_land_on_the_beat_and_fade() {
        let mut d = Delay::new(RATE, 120.0);
        d.configure(&fx::Delay { beats: 0.5, feedback: 0.5, tone: 20_000.0, mix: 0.5, ping_pong: 0.0 }, RATE, 120.0);
        let mut buf = vec![0.0; 2 * 48_000];
        buf[0] = 1.0;
        buf[1] = 1.0;
        d.process(&mut buf);
        let at = |f: usize| buf[f * 2];
        assert_eq!(at(0), 0.5);
        assert!(at(11_999).abs() < 1e-6);
        assert!(at(12_000) > 0.4);
        assert!(at(24_000) > 0.15 && at(24_000) < at(12_000));
    }

    #[test]
    fn ping_pong_alternates_sides() {
        let mut d = Delay::new(RATE, 120.0);
        d.configure(&fx::Delay { beats: 0.5, feedback: 0.6, tone: 20_000.0, mix: 1.0, ping_pong: 1.0 }, RATE, 120.0);
        let mut buf = vec![0.0; 2 * 48_000];
        buf[0] = 1.0;
        buf[1] = 1.0;
        d.process(&mut buf);
        let (l1, r1) = (buf[24_000], buf[24_001]);
        let (l2, r2) = (buf[48_000], buf[48_001]);
        assert!(l1 > 0.5 && r1.abs() < 1e-6, "first echo on the left");
        assert!(r2 > 0.1 && l2.abs() < 1e-6, "second on the right");
    }

    #[test]
    fn the_reverb_rings_on_and_dies_away() {
        let mut r = Reverb::new(RATE);
        r.configure(&fx::Reverb::default(), RATE);
        let mut buf = vec![0.0; 2 * 96_000];
        buf[0] = 1.0;
        buf[1] = 1.0;
        r.process(&mut buf);
        let early = rms(&buf[2 * 4800..2 * 24_000]);
        let late = rms(&buf[2 * 72_000..]);
        assert!(early > 1e-3, "{early}");
        assert!(late < early * 0.5, "{late} vs {early}");
    }
}
