//! Chorus, flanger, phaser, frequency shifter, dimension, filter and utility.

use crate::synth::filter::{Tuned, VoiceFilter};
use daw_core::fx::{Builtin, Chorus, Dimension, FilterFx, Flanger, Phaser, Shifter, Utility};
use std::f32::consts::{PI, TAU};

/// A delay line read at a fractional delay.
struct Line {
    buf: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(len: usize) -> Line {
        Line { buf: vec![0.0; len.max(4)], at: 0 }
    }

    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % self.buf.len();
        self.buf[self.at] = x;
    }

    #[inline]
    fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len();
        let d = delay.clamp(1.0, (n - 3) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.buf[(self.at + n - i) % n];
        let b = self.buf[(self.at + n - i - 1) % n];
        a + (b - a) * f
    }
}

/// A one pole low pass, for the chorus's cuts and the utility's mono lows.
#[derive(Clone, Copy, Default)]
struct OnePole {
    z: f32,
}

impl OnePole {
    #[inline]
    fn low(&mut self, x: f32, k: f32) -> f32 {
        self.z += k * (x - self.z);
        self.z
    }
}

fn pole(hz: f32, rate: f32) -> f32 {
    1.0 - (-TAU * hz / rate).exp()
}

pub struct ChorusFx {
    s: Chorus,
    rate: f32,
    lines: [Line; 2],
    phase: f32,
    low: [OnePole; 2],
    high: [OnePole; 2],
    last: [f32; 2],
}

impl ChorusFx {
    fn new(rate: f32) -> Self {
        ChorusFx { s: Chorus::default(), rate, lines: [Line::new((rate * 0.08) as usize), Line::new((rate * 0.08) as usize)], phase: 0.0, low: Default::default(), high: Default::default(), last: [0.0; 2] }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let voices = s.voices.round().clamp(1.0, 4.0) as usize;
        let ms = self.rate * 0.001;
        let (kl, kh) = (pole(s.low_cut, self.rate), pole(s.high_cut, self.rate));
        let norm = 1.0 / (voices as f32).sqrt();
        for f in buf.as_chunks_mut::<2>().0 {
            self.phase = (self.phase + s.rate_hz / self.rate).fract();
            for c in 0..2 {
                let x = f[c];
                self.lines[c].push(x + self.last[c] * s.feedback);
                let mut wet = 0.0;
                for v in 0..voices {
                    let ph = self.phase + v as f32 / voices as f32 + c as f32 * s.spread * 0.25;
                    let d = (s.delay_ms + s.depth_ms * 0.5 * (1.0 + (ph * TAU).sin())) * ms;
                    wet += self.lines[c].read(d);
                }
                wet *= norm;
                self.last[c] = wet;
                let wet = self.high[c].low(wet, kh);
                let wet = wet - self.low[c].low(wet, kl);
                f[c] = x + (wet - x) * s.mix;
            }
        }
    }
}

pub struct FlangerFx {
    s: Flanger,
    rate: f32,
    lines: [Line; 2],
    phase: f32,
    last: [f32; 2],
}

impl FlangerFx {
    fn new(rate: f32) -> Self {
        FlangerFx { s: Flanger::default(), rate, lines: [Line::new((rate * 0.03) as usize), Line::new((rate * 0.03) as usize)], phase: 0.0, last: [0.0; 2] }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let ms = self.rate * 0.001;
        for f in buf.as_chunks_mut::<2>().0 {
            self.phase = (self.phase + s.rate_hz / self.rate).fract();
            for c in 0..2 {
                let x = f[c];
                self.lines[c].push(x + self.last[c] * s.feedback);
                let ph = self.phase + c as f32 * s.spread * 0.5;
                let d = (0.05 + s.delay_ms * (1.0 - s.depth * 0.5 * (1.0 + (ph * TAU).sin()))) * ms;
                let wet = self.lines[c].read(d);
                self.last[c] = wet;
                f[c] = x + (wet - x) * s.mix;
            }
        }
    }
}

pub struct PhaserFx {
    s: Phaser,
    rate: f32,
    phase: f32,
    states: [[f32; 12]; 2],
    last: [f32; 2],
    coef: [f32; 2],
    tick: usize,
}

impl PhaserFx {
    fn new(rate: f32) -> Self {
        PhaserFx { s: Phaser::default(), rate, phase: 0.0, states: [[0.0; 12]; 2], last: [0.0; 2], coef: [0.0; 2], tick: 0 }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let stages = (s.stages.round() as usize).clamp(2, 12);
        for f in buf.as_chunks_mut::<2>().0 {
            self.phase = (self.phase + s.rate_hz / self.rate).fract();
            if self.tick == 0 {
                for c in 0..2 {
                    let ph = self.phase + c as f32 * s.spread * 0.5;
                    let hz = (s.freq * (s.depth * (ph * TAU).sin()).exp2()).clamp(20.0, self.rate * 0.45);
                    let w = (PI * hz / self.rate).tan();
                    self.coef[c] = (w - 1.0) / (w + 1.0);
                }
            }
            self.tick = (self.tick + 1) % 16;
            for c in 0..2 {
                let x = f[c];
                let mut v = x + self.last[c] * s.feedback;
                let a = self.coef[c];
                for st in self.states[c].iter_mut().take(stages) {
                    let y = a * v + *st;
                    *st = v - a * y;
                    v = y;
                }
                self.last[c] = v;
                f[c] = x + (v - x) * s.mix;
            }
        }
    }
}

/// One of the allpass sections of a Hilbert pair, in z².
#[derive(Clone, Copy, Default)]
struct Ap2 {
    c: f32,
    x: [f32; 2],
    y: [f32; 2],
}

impl Ap2 {
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.c * (x + self.y[1]) - self.x[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

const HILBERT: [[f32; 4]; 2] = [[0.692_387_8, 0.936_065_43, 0.988_229_5, 0.998_748_84], [0.402_192_12, 0.856_171_1, 0.972_290_96, 0.995_288_5]];

#[derive(Clone, Copy)]
struct Hilbert {
    paths: [[Ap2; 4]; 2],
    held: f32,
}

impl Hilbert {
    fn new() -> Hilbert {
        let mut paths = [[Ap2::default(); 4]; 2];
        for (p, cs) in paths.iter_mut().zip(HILBERT) {
            for (ap, c) in p.iter_mut().zip(cs) {
                ap.c = c * c;
            }
        }
        Hilbert { paths, held: 0.0 }
    }

    /// The in phase and quadrature parts of `x`.
    #[inline]
    fn tick(&mut self, x: f32) -> (f32, f32) {
        let i = self.paths[0].iter_mut().fold(x, |v, ap| ap.tick(v));
        let q = self.paths[1].iter_mut().fold(x, |v, ap| ap.tick(v));
        let q_held = std::mem::replace(&mut self.held, q);
        (i, q_held)
    }
}

pub struct ShifterFx {
    s: Shifter,
    rate: f32,
    pairs: [Hilbert; 2],
    phase: [f32; 2],
    last: [f32; 2],
}

impl ShifterFx {
    fn new(rate: f32) -> Self {
        ShifterFx { s: Shifter::default(), rate, pairs: [Hilbert::new(), Hilbert::new()], phase: [0.0; 2], last: [0.0; 2] }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let shifts = [s.shift_hz, s.shift_hz * (1.0 - 2.0 * s.spread)];
        for f in buf.as_chunks_mut::<2>().0 {
            for c in 0..2 {
                let x = f[c];
                let (i, q) = self.pairs[c].tick(x + self.last[c] * s.feedback);
                self.phase[c] = (self.phase[c] + shifts[c] / self.rate).rem_euclid(1.0);
                let a = self.phase[c] * TAU;
                let y = i * a.cos() + q * a.sin();
                self.last[c] = y;
                f[c] = x + (y - x) * s.mix;
            }
        }
    }
}

const TAPS: [f32; 4] = [7.3, 11.7, 17.1, 23.9];

pub struct DimensionFx {
    s: Dimension,
    rate: f32,
    lines: [Line; 2],
    phase: f32,
}

impl DimensionFx {
    fn new(rate: f32) -> Self {
        DimensionFx { s: Dimension::default(), rate, lines: [Line::new((rate * 0.06) as usize), Line::new((rate * 0.06) as usize)], phase: 0.0 }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let ms = self.rate * 0.001;
        let scale = 0.3 + s.size * 1.4;
        for f in buf.as_chunks_mut::<2>().0 {
            self.phase = (self.phase + s.rate_hz / self.rate).fract();
            self.lines[0].push(f[0]);
            self.lines[1].push(f[1]);
            let mut wet = [0.0f32; 2];
            for (k, t) in TAPS.iter().enumerate() {
                let wobble = s.detune * 0.6 * (TAU * (self.phase + k as f32 * 0.25)).sin();
                let d = (t * scale + wobble) * ms;
                let from = k % 2;
                let to = (k / 2 + k) % 2;
                wet[to] += self.lines[from].read(d) * 0.5;
            }
            let mid = 0.5 * (wet[0] + wet[1]);
            for c in 0..2 {
                let w = mid + (wet[c] - mid) * s.width;
                f[c] = f[c] * (1.0 - s.mix * 0.5) + w * s.mix;
            }
        }
    }
}

pub struct FilterFxDsp {
    s: FilterFx,
    rate: f32,
    f: VoiceFilter,
}

impl FilterFxDsp {
    fn process(&mut self, buf: &mut [f32]) {
        let f = self.s.as_synth();
        let t = Tuned::new(&f, f.cutoff, f.resonance, f.drive, f.mix, 0.0, self.rate);
        self.f.process(&t, buf.as_chunks_mut::<2>().0);
    }
}

pub struct UtilityFx {
    s: Utility,
    rate: f32,
    side: OnePole,
}

impl UtilityFx {
    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let gain = daw_core::mix::db_to_gain(s.gain_db);
        let k = pole(s.mono_below, self.rate);
        let bal = [(1.0 - s.pan).min(1.0), (1.0 + s.pan).min(1.0)];
        for f in buf.as_chunks_mut::<2>().0 {
            let (mut l, mut r) = (f[0], f[1]);
            if s.swap {
                std::mem::swap(&mut l, &mut r);
            }
            if s.invert_left {
                l = -l;
            }
            if s.invert_right {
                r = -r;
            }
            let m = 0.5 * (l + r);
            let mut side = if s.mono { 0.0 } else { 0.5 * (l - r) * s.width };
            if s.mono_below > 10.5 {
                side -= self.side.low(side, k);
            }
            f[0] = (m + side) * bal[0] * gain;
            f[1] = (m - side) * bal[1] * gain;
        }
    }
}

pub enum Motion {
    Chorus(ChorusFx),
    Flanger(FlangerFx),
    Phaser(PhaserFx),
    Shifter(ShifterFx),
    Dimension(DimensionFx),
    Filter(FilterFxDsp),
    Utility(UtilityFx),
}

impl Motion {
    pub fn new(b: &Builtin, rate: f32) -> Option<Motion> {
        Some(match b {
            Builtin::Chorus(_) => Motion::Chorus(ChorusFx::new(rate)),
            Builtin::Flanger(_) => Motion::Flanger(FlangerFx::new(rate)),
            Builtin::Phaser(_) => Motion::Phaser(PhaserFx::new(rate)),
            Builtin::Shifter(_) => Motion::Shifter(ShifterFx::new(rate)),
            Builtin::Dimension(_) => Motion::Dimension(DimensionFx::new(rate)),
            Builtin::Filter(s) => Motion::Filter(FilterFxDsp { s: *s, rate, f: VoiceFilter::default() }),
            Builtin::Utility(s) => Motion::Utility(UtilityFx { s: *s, rate, side: OnePole::default() }),
            _ => return None,
        })
    }

    /// Take new settings of the same kind; false when they're another kind.
    pub fn configure(&mut self, b: &Builtin) -> bool {
        match (self, b) {
            (Motion::Chorus(m), Builtin::Chorus(s)) => m.s = *s,
            (Motion::Flanger(m), Builtin::Flanger(s)) => m.s = *s,
            (Motion::Phaser(m), Builtin::Phaser(s)) => m.s = *s,
            (Motion::Shifter(m), Builtin::Shifter(s)) => m.s = *s,
            (Motion::Dimension(m), Builtin::Dimension(s)) => m.s = *s,
            (Motion::Filter(m), Builtin::Filter(s)) => m.s = *s,
            (Motion::Utility(m), Builtin::Utility(s)) => m.s = *s,
            _ => return false,
        }
        true
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        match self {
            Motion::Chorus(m) => m.process(buf),
            Motion::Flanger(m) => m.process(buf),
            Motion::Phaser(m) => m.process(buf),
            Motion::Shifter(m) => m.process(buf),
            Motion::Dimension(m) => m.process(buf),
            Motion::Filter(m) => m.process(buf),
            Motion::Utility(m) => m.process(buf),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn run(b: Builtin, input: impl Fn(usize) -> [f32; 2], frames: usize) -> Vec<f32> {
        let mut m = Motion::new(&b, RATE).unwrap();
        m.configure(&b);
        let mut buf: Vec<f32> = (0..frames).flat_map(input).collect();
        m.process(&mut buf);
        buf
    }

    fn sine(hz: f32) -> impl Fn(usize) -> [f32; 2] {
        move |i| [(i as f32 * TAU * hz / RATE).sin() * 0.5; 2]
    }

    fn crossings(b: &[f32]) -> usize {
        let l: Vec<f32> = b.chunks(2).map(|f| f[0]).collect();
        l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    #[test]
    fn the_shifter_moves_a_tone_by_its_shift() {
        let out = run(Builtin::Shifter(Shifter { shift_hz: 200.0, ..Shifter::default() }), sine(1000.0), 48_000);
        let c = crossings(&out[24_000..]);
        assert!((c as f32 - 1200.0 * 0.75).abs() < 4.0, "{c}");
        let down = crossings(&run(Builtin::Shifter(Shifter { shift_hz: -200.0, ..Shifter::default() }), sine(1000.0), 48_000)[24_000..]);
        assert!((down as f32 - 800.0 * 0.75).abs() < 4.0, "{down}");
    }

    #[test]
    fn every_effect_stays_finite_and_a_full_dry_mix_passes_through() {
        for kind in ["Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Filter", "Utility"] {
            let b = Builtin::new(kind).unwrap();
            let out = run(b, sine(440.0), 9600);
            assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{kind}");
        }
        let dry = run(Builtin::Chorus(Chorus { mix: 0.0, ..Chorus::default() }), sine(440.0), 4800);
        let want: Vec<f32> = (0..4800).flat_map(sine(440.0)).collect();
        assert!(dry.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6));
        let mono = run(Builtin::Utility(Utility { mono: true, ..Utility::default() }), |i| [i as f32 * 1e-4, -(i as f32) * 1e-4], 100);
        assert!(mono.iter().all(|v| v.abs() < 1e-6), "opposite sides cancel in mono");
        let low = run(Builtin::Filter(FilterFx { cutoff: 300.0, ..FilterFx::default() }), sine(5000.0), 9600);
        assert!(low[4800..].iter().all(|v| v.abs() < 0.02));
    }
}
