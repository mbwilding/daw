//! Chorus, flanger, phaser, frequency shifter, dimension and utility.

use crate::biquad::{Biquad, Shape};
use crate::sweep::{ChorusFx, FlangerFx, PhaserFx, SWEEP_READINGS};
use daw_core::fx::{Builtin, Dimension, Shifter, Tone, ToneWave, Utility, lfo_hz};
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

/// A one pole low pass, for the utility's mono lows.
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

/// The longest the shifter's delay reads back, in seconds.
const SHIFT_DELAY_SECS: f32 = 2.0;
/// How long the blur's chorus line is, in seconds.
const BLUR_SECS: f32 = 0.03;

pub struct ShifterFx {
    s: Shifter,
    rate: f32,
    pairs: [Hilbert; 2],
    phase: f32,
    lines: [Line; 2],
    blur: [Line; 2],
    echo: [f32; 2],
    delay: f32,
    target: f32,
    /// The wow, flutter and chorus turns of the blur.
    lfo: [f32; 3],
}

impl ShifterFx {
    fn new(rate: f32) -> Self {
        let line = || Line::new((SHIFT_DELAY_SECS * rate) as usize + 4);
        let blur = || Line::new((BLUR_SECS * rate) as usize + 4);
        ShifterFx { s: Shifter::default(), rate, pairs: [Hilbert::new(), Hilbert::new()], phase: 0.0, lines: [line(), line()], blur: [blur(), blur()], echo: [0.0; 2], delay: 0.0, target: 0.0, lfo: [0.0; 3] }
    }

    fn configure(&mut self, s: &Shifter, bpm: f32) {
        self.s = *s;
        self.target = (s.delay_secs(bpm) * self.rate).clamp(1.0, SHIFT_DELAY_SECS * self.rate - 4.0);
        if self.delay == 0.0 {
            self.delay = self.target;
        }
    }

    fn retrigger(&mut self) {
        if self.s.retrig {
            self.phase = 0.0;
            self.lfo = [0.0; 3];
        }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let hz = s.shift_hz();
        let ups = s.ups();
        let (down_w, up_w) = (0.5 * (1.0 - s.balance), 0.5 * (1.0 + s.balance));
        let glide = 1.0 - (-1.0 / (0.05 * self.rate)).exp();
        let steps = [0.7, 5.5, 0.9].map(|r| r / self.rate);
        let ms = self.rate * 0.001;
        for f in buf.as_chunks_mut::<2>().0 {
            let dry = *f;
            let x = if s.mono { [0.5 * (f[0] + f[1]); 2] } else { *f };
            self.phase = (self.phase + hz / self.rate).rem_euclid(1.0);
            for (l, step) in self.lfo.iter_mut().zip(steps) {
                *l = (*l + step).fract();
            }
            self.delay += (self.target - self.delay) * glide;
            let (sin, cos) = (self.phase * TAU).sin_cos();
            let wobble = 1.0 + s.blur * (0.006 * (self.lfo[0] * TAU).sin() + 0.002 * (self.lfo[1] * TAU).sin());
            for c in 0..2 {
                let (i, q) = self.pairs[c].tick(x[c] + self.echo[c] * s.feedback);
                let (up, down) = (i * cos + q * sin, i * cos - q * sin);
                let mut wet = down + (up - down) * ups[c];
                self.lines[c].push(down * down_w + up * up_w);
                self.echo[c] = self.lines[c].read(self.delay * wobble);
                if s.blur > 0.0 {
                    self.blur[c].push(wet);
                    let d = (6.0 + 5.0 * s.blur * (1.0 + ((self.lfo[2] + 0.25 * c as f32) * TAU).sin())) * ms;
                    wet += (self.blur[c].read(d) - wet) * 0.5 * s.blur;
                }
                f[c] = dry[c] + (wet - dry[c]) * s.mix;
            }
        }
    }
}

const TAPS: [f32; 4] = [7.3, 11.7, 17.1, 23.9];
/// The most unison voices the dimension runs.
const UNISON: usize = 7;
/// How slowly the dimension's copies swell and fade.
const SWELL_HZ: f32 = 0.13;

pub struct DimensionFx {
    s: Dimension,
    rate: f32,
    hz: f32,
    lines: [Line; 2],
    hyper: [Line; 2],
    phases: [f32; UNISON],
    swell: f32,
}

impl DimensionFx {
    fn new(rate: f32) -> Self {
        DimensionFx {
            s: Dimension::default(),
            rate,
            hz: 0.0,
            lines: [Line::new((rate * 0.06) as usize), Line::new((rate * 0.06) as usize)],
            hyper: [Line::new((rate * 0.04) as usize), Line::new((rate * 0.04) as usize)],
            phases: std::array::from_fn(|v| v as f32 / UNISON as f32),
            swell: 0.0,
        }
    }

    fn retrigger(&mut self) {
        if self.s.retrig {
            self.phases = [0.0; UNISON];
        }
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let ms = self.rate * 0.001;
        let scale = 0.3 + s.size * 1.4;
        let voices = (s.unison.round() as usize).min(UNISON);
        let norm = 1.0 / (voices.max(1) as f32).sqrt();
        let depth = s.detune * 4.0;
        for f in buf.as_chunks_mut::<2>().0 {
            let mut y = *f;
            if voices > 0 {
                let mut wet = [0.0f32; 2];
                for c in 0..2 {
                    self.hyper[c].push(f[c]);
                }
                for (v, ph) in self.phases.iter_mut().take(voices).enumerate() {
                    *ph = (*ph + self.hz * (1.0 + 0.17 * v as f32) / self.rate).fract();
                    for (c, w) in wet.iter_mut().enumerate() {
                        let turn = (*ph + 0.25 * c as f32 * (v % 2) as f32) * TAU;
                        let d = (5.0 + 1.3 * v as f32 + depth * 0.5 * (1.0 - turn.cos())) * ms;
                        *w += self.hyper[c].read(d);
                    }
                }
                for c in 0..2 {
                    y[c] = f[c] + (wet[c] * norm - f[c]) * s.hyper_mix;
                }
            }
            if s.mix > 0.0 {
                self.swell = (self.swell + SWELL_HZ / self.rate).fract();
                self.lines[0].push(y[0]);
                self.lines[1].push(y[1]);
                let mut wet = [0.0f32; 2];
                for (k, t) in TAPS.iter().enumerate() {
                    let gain = 0.5 * if k % 2 == 0 { 1.0 } else { -1.0 } * (1.0 + 0.3 * (TAU * self.swell + k as f32 * PI * 0.5).sin());
                    let from = k % 2;
                    let to = (k / 2 + k) % 2;
                    wet[to] += self.lines[from].read(t * scale * ms) * gain;
                }
                let mid = 0.5 * (wet[0] + wet[1]);
                for c in 0..2 {
                    let w = mid + (wet[c] - mid) * s.width;
                    y[c] = y[c] * (1.0 - s.mix * 0.5) + w * s.mix;
                }
            }
            *f = y;
        }
    }
}

/// Complementary splits of the side signal only. Difference the low passes
/// so equal settings reconstruct the input without a phase shift or delay.
struct SideBands {
    state: [f32; 3],
    coeff: [f32; 3],
    width: [f32; 4],
    slew: f32,
}

impl SideBands {
    fn new(rate: f32, width: [f32; 4]) -> Self {
        let coeff = [120.0_f32, 800.0, 5000.0].map(|hz| {
            let g = (std::f32::consts::PI * (hz / rate).min(0.45)).tan();
            g / (1.0 + g)
        });
        Self { state: [0.0; 3], coeff, width, slew: pole(40.0, rate) }
    }

    #[inline]
    fn tick(&mut self, x: f32, target: [f32; 4]) -> f32 {
        for (w, to) in self.width.iter_mut().zip(target) {
            let delta = to - *w;
            *w = if delta.abs() < 1e-5 { to } else { *w + self.slew * delta };
        }
        let mut y = x * self.width[3];
        for i in 0..3 {
            let v = (x - self.state[i]) * self.coeff[i];
            let low = self.state[i] + v;
            self.state[i] = low + v;
            y += low * (self.width[i] - self.width[i + 1]);
        }
        y
    }
}

pub struct UtilityFx {
    image: SideBands,
    s: Utility,
    rate: f32,
    side: OnePole,
    low_pass: Option<Biquad>,
    high_pass: Option<Biquad>,
}

impl UtilityFx {
    fn configure(&mut self, s: &Utility) {
        self.s = *s;
        let rate = self.rate;
        let cut = |slot: &mut Option<Biquad>, on: bool, shape: Shape, hz: f32| match (on, slot.as_mut()) {
            (false, _) => *slot = None,
            (true, Some(b)) => b.set(shape, hz, std::f32::consts::FRAC_1_SQRT_2, 0.0, rate),
            (true, None) => {
                let mut b = Biquad::default();
                b.set(shape, hz, std::f32::consts::FRAC_1_SQRT_2, 0.0, rate);
                *slot = Some(b);
            }
        };
        cut(&mut self.low_pass, s.low_pass < 19_900.0 && s.low_pass < rate * 0.45, Shape::LowPass, s.low_pass);
        cut(&mut self.high_pass, s.high_pass > 10.5, Shape::HighPass, s.high_pass);
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let gain = daw_core::mix::db_to_gain(s.gain_db);
        let k = pole(s.mono_below, self.rate);
        let bal = [(1.0 - s.pan).min(1.0), (1.0 + s.pan).min(1.0)];
        for f in buf.as_chunks_mut::<2>().0 {
            let dry = *f;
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
            side = self.image.tick(side, s.band_width);
            if s.mono || s.width == 0.0 { side = 0.0; }
            let mut y = [(m + side) * bal[0] * gain, (m - side) * bal[1] * gain];
            for b in [self.low_pass.as_mut(), self.high_pass.as_mut()].into_iter().flatten() {
                y = [b.tick(0, y[0]), b.tick(1, y[1])];
            }
            *f = [dry[0] + (y[0] - dry[0]) * s.mix, dry[1] + (y[1] - dry[1]) * s.mix];
        }
    }
}

/// A tone generator's oscillator: saw and square smoothed at their jumps (polyBLEP) so they
/// don't alias, and noise, white or filtered pink.
pub struct ToneFx {
    s: Tone,
    rate: f32,
    phase: f64,
    /// Seconds into the sweep.
    swept: f32,
    seed: u32,
    pink: [f32; 7],
}

/// The step a saw or square takes at phase 0, smoothed over the samples either side.
fn blep(t: f64, dt: f64) -> f64 {
    if t < dt {
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

impl ToneFx {
    fn new(s: &Tone, rate: f32) -> ToneFx {
        ToneFx { s: *s, rate, phase: 0.0, swept: 0.0, seed: 0x1234_5678, pink: [0.0; 7] }
    }

    fn white(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Paul Kellet's pink filter over white noise.
    fn pink(&mut self) -> f32 {
        let w = self.white();
        let b = &mut self.pink;
        b[0] = 0.99886 * b[0] + w * 0.0555179;
        b[1] = 0.99332 * b[1] + w * 0.0750759;
        b[2] = 0.96900 * b[2] + w * 0.153_852;
        b[3] = 0.86650 * b[3] + w * 0.3104856;
        b[4] = 0.55000 * b[4] + w * 0.5329522;
        b[5] = -0.7616 * b[5] - w * 0.0168980;
        let y = b.iter().sum::<f32>() + w * 0.5362;
        b[6] = w * 0.115926;
        y * 0.11
    }

    fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let gain = daw_core::mix::db_to_gain(s.level_db);
        let step = 1.0 / self.rate;
        let secs = s.sweep_secs.max(0.01);
        for f in buf.as_chunks_mut::<2>().0 {
            let hz = if s.sweep { s.freq * (s.sweep_to / s.freq.max(1e-3)).powf(self.swept / secs) } else { s.freq };
            if s.sweep {
                self.swept += step;
                if self.swept >= secs {
                    self.swept -= secs;
                }
            }
            let dt = (hz as f64 / self.rate as f64).clamp(0.0, 0.5);
            let p = self.phase;
            let x = match s.wave {
                ToneWave::Sine => (p * std::f64::consts::TAU).sin() as f32,
                ToneWave::Triangle => (1.0 - 4.0 * (p - 0.5).abs()) as f32,
                ToneWave::Saw => (2.0 * p - 1.0 - blep(p, dt)) as f32,
                ToneWave::Square => ((if p < 0.5 { 1.0 } else { -1.0 }) + blep(p, dt) - blep((p + 0.5).fract(), dt)) as f32,
                ToneWave::WhiteNoise => self.white(),
                ToneWave::PinkNoise => self.pink(),
            };
            self.phase = (p + dt).fract();
            let y = x * gain;
            *f = if s.replace { [y, y] } else { [f[0] + y, f[1] + y] };
        }
    }
}

pub enum Motion {
    Chorus(Box<ChorusFx>),
    Flanger(Box<FlangerFx>),
    Phaser(Box<PhaserFx>),
    Shifter(Box<ShifterFx>),
    Dimension(DimensionFx),
    Utility(UtilityFx),
    Tone(ToneFx),
}

impl Motion {
    pub fn new(b: &Builtin, rate: f32) -> Option<Motion> {
        Some(match b {
            Builtin::Chorus(_) => Motion::Chorus(Box::new(ChorusFx::new(rate))),
            Builtin::Flanger(_) => Motion::Flanger(Box::new(FlangerFx::new(rate))),
            Builtin::Phaser(_) => Motion::Phaser(Box::new(PhaserFx::new(rate))),
            Builtin::Shifter(_) => Motion::Shifter(Box::new(ShifterFx::new(rate))),
            Builtin::Dimension(_) => Motion::Dimension(DimensionFx::new(rate)),
            Builtin::Utility(s) => Motion::Utility(UtilityFx { image: SideBands::new(rate, s.band_width), s: *s, rate, side: OnePole::default(), low_pass: None, high_pass: None }),
            Builtin::Tone(s) => Motion::Tone(ToneFx::new(s, rate)),
            _ => return None,
        })
    }

    /// Take new settings of the same kind at a tempo; false when they're another kind.
    pub fn configure(&mut self, b: &Builtin, bpm: f32) -> bool {
        match (self, b) {
            (Motion::Chorus(m), Builtin::Chorus(s)) => m.configure(s, bpm),
            (Motion::Flanger(m), Builtin::Flanger(s)) => m.configure(s, bpm),
            (Motion::Phaser(m), Builtin::Phaser(s)) => m.configure(s, bpm),
            (Motion::Shifter(m), Builtin::Shifter(s)) => m.configure(s, bpm),
            (Motion::Dimension(m), Builtin::Dimension(s)) => (m.s, m.hz) = (*s, lfo_hz(s.sync, s.rate_hz, s.rate_beats, bpm)),
            (Motion::Utility(m), Builtin::Utility(s)) => m.configure(s),
            (Motion::Tone(m), Builtin::Tone(s)) => {
                m.s = *s;
                m.swept = m.swept.min(s.sweep_secs);
            }
            _ => return false,
        }
        true
    }

    /// A note started on the track: what retriggers starts again.
    pub fn note(&mut self, _key: u8) {
        match self {
            Motion::Shifter(m) => m.retrigger(),
            Motion::Dimension(m) => m.retrigger(),
            _ => {}
        }
    }

    /// Frames it delays its output by: a flanger's dry sound through zero.
    pub fn latency(&self) -> usize {
        match self {
            Motion::Flanger(m) => m.latency(),
            _ => 0,
        }
    }

    /// Where a chorus, flanger or phaser's sweep is, for the display: how many readings it
    /// wrote into `out`.
    pub fn readings(&self, out: &mut [f32]) -> usize {
        let out = &mut out[..SWEEP_READINGS];
        out.fill(0.0);
        match self {
            Motion::Chorus(m) => m.readings(out),
            Motion::Flanger(m) => m.readings(out),
            Motion::Phaser(m) => m.readings(out),
            _ => return 0,
        }
        SWEEP_READINGS
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        match self {
            Motion::Chorus(m) => m.process(buf),
            Motion::Flanger(m) => m.process(buf),
            Motion::Phaser(m) => m.process(buf),
            Motion::Shifter(m) => m.process(buf),
            Motion::Dimension(m) => m.process(buf),
            Motion::Utility(m) => m.process(buf),
            Motion::Tone(m) => m.process(buf),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn run_at(b: Builtin, input: impl Fn(usize) -> [f32; 2], frames: usize, bpm: f32) -> Vec<f32> {
        let mut m = Motion::new(&b, RATE).unwrap();
        m.configure(&b, bpm);
        let mut buf: Vec<f32> = (0..frames).flat_map(input).collect();
        m.process(&mut buf);
        buf
    }

    fn run(b: Builtin, input: impl Fn(usize) -> [f32; 2], frames: usize) -> Vec<f32> {
        run_at(b, input, frames, 120.0)
    }

    fn sine(hz: f32) -> impl Fn(usize) -> [f32; 2] {
        move |i| [(i as f32 * TAU * hz / RATE).sin() * 0.5; 2]
    }

    fn channel(b: &[f32], c: usize) -> Vec<f32> {
        b.chunks(2).map(|f| f[c]).collect()
    }

    fn crossings_of(l: &[f32]) -> usize {
        l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    fn crossings(b: &[f32]) -> usize {
        crossings_of(&channel(b, 0))
    }

    #[test]
    fn side_bands_preserve_the_mid_and_separate_bass_from_air() {
        let tone = |hz: f32| move |i: usize| {
            let side = (i as f32 * TAU * hz / RATE).sin() * 0.5;
            [0.25 + side, 0.25 - side]
        };
        let bass = Builtin::Utility(Utility { band_width: [1.0, 0.0, 0.0, 0.0], ..Default::default() });
        for hz in [40.0, 10000.0] {
            let neutral = run(Builtin::Utility(Utility::default()), tone(hz), 4800);
            let out = run(bass, tone(hz), 4800);
            let mut peak = 0.0_f32;
            for (i, pair) in out.as_chunks::<2>().0.iter().enumerate().skip(2400) {
                assert!((pair[0] + pair[1] - 0.5).abs() < 1e-6);
                assert!((neutral[i * 2] - tone(hz)(i)[0]).abs() < 1e-6);
                peak = peak.max((pair[0] - pair[1]).abs());
            }
            assert!(if hz < 120.0 { peak > 0.90 } else { peak < 0.02 }, "{hz}: {peak}");
        }
    }

    #[test]
    fn the_shifter_moves_a_tone_by_its_shift() {
        let up = Shifter { shift: 1.0, ..Shifter::default() };
        let c = crossings(&run(Builtin::Shifter(up), sine(1000.0), 48_000)[24_000..]);
        assert!((c as f32 - 1200.0 * 0.75).abs() < 4.0, "{c}");
        let down = crossings(&run(Builtin::Shifter(Shifter { shift: -1.0, ..up }), sine(1000.0), 48_000)[24_000..]);
        assert!((down as f32 - 800.0 * 0.75).abs() < 4.0, "{down}");
    }

    #[test]
    fn at_the_centre_the_shifter_moves_each_side_its_own_way() {
        let s = Shifter { shift: 1.0, direction: 0.0, ..Shifter::default() };
        let out = run(Builtin::Shifter(s), sine(1000.0), 48_000);
        let (l, r) = (crossings_of(&channel(&out, 0)[12_000..]), crossings_of(&channel(&out, 1)[12_000..]));
        assert!((l as f32 - 900.0).abs() < 4.0 && (r as f32 - 600.0).abs() < 4.0, "{l} {r}");
        let narrow = run(Builtin::Shifter(Shifter { width: 0.0, ..s }), sine(1000.0), 4800);
        assert!(narrow.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-5), "no width plays both alike");
    }

    #[test]
    fn the_shifters_feedback_echoes_through_its_delay() {
        let s = Shifter { shift: 0.5, feedback: 0.8, delay_hz: 10.0, mix: 1.0, ..Shifter::default() };
        let mut input = vec![0.0f32; 2 * 48_000];
        for v in input[..2 * 480].iter_mut() {
            *v = 0.5;
        }
        let mut m = Motion::new(&Builtin::Shifter(s), RATE).unwrap();
        m.configure(&Builtin::Shifter(s), 120.0);
        m.process(&mut input);
        let echo = input[2 * 6000..2 * 9000].iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(echo > 0.01, "an echo comes round a tenth of a second later: {echo}");
        assert!(input.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn unison_voices_widen_and_retrigger_starts_them_again() {
        let d = Dimension { unison: 5.0, hyper_mix: 1.0, mix: 0.0, detune: 1.0, rate_hz: 3.0, retrig: true, ..Dimension::default() };
        let out = run(Builtin::Dimension(d), sine(440.0), 9600);
        assert!(out.iter().all(|v| v.is_finite()));
        let side: f32 = out.chunks(2).map(|f| (f[0] - f[1]).abs()).sum();
        assert!(side > 1.0, "the voices move apart on each side");
        let mut m = Motion::new(&Builtin::Dimension(d), RATE).unwrap();
        m.configure(&Builtin::Dimension(d), 120.0);
        let mut buf = vec![0.0; 2 * 4800];
        m.process(&mut buf);
        m.note(60);
        let Motion::Dimension(x) = &m else { panic!() };
        assert!(x.phases.iter().all(|p| *p == 0.0));
    }

    #[test]
    fn every_effect_stays_finite_and_a_full_dry_mix_passes_through() {
        for kind in ["Chorus", "Flanger", "Phaser", "Frequency shifter", "Dimension", "Utility"] {
            let b = Builtin::new(kind).unwrap();
            let out = run(b, sine(440.0), 9600);
            assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{kind}");
        }
        let want: Vec<f32> = (0..4800).flat_map(sine(440.0)).collect();
        let mono = run(Builtin::Utility(Utility { mono: true, ..Utility::default() }), |i| [i as f32 * 1e-4, -(i as f32) * 1e-4], 100);
        assert!(mono.iter().all(|v| v.abs() < 1e-6), "opposite sides cancel in mono");
        let cut = run(Builtin::Utility(Utility { low_pass: 500.0, ..Utility::default() }), sine(8000.0), 9600);
        assert!(cut[4800..].iter().all(|v| v.abs() < 0.02), "the utility's low pass");
        let half = run(Builtin::Utility(Utility { gain_db: -96.0, mix: 0.5, ..Utility::default() }), sine(440.0), 4800);
        assert!(half.iter().zip(&want).all(|(a, b)| (a - b * 0.5).abs() < 1e-4), "half mixed with silence");
    }

    #[test]
    fn the_tone_generator_plays_each_wave_at_its_pitch_and_level_and_sweeps() {
        let tone = |t: Tone| run(Builtin::Tone(t), |_| [0.25, 0.25], 48_000);
        for wave in [ToneWave::Sine, ToneWave::Triangle, ToneWave::Saw, ToneWave::Square] {
            let out = tone(Tone { wave, freq: 100.0, level_db: -6.0, replace: true, ..Tone::default() });
            let n = crossings(&out);
            assert!((99..=101).contains(&n), "{wave:?}: a hundred cycles a second: {n}");
            let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((peak - 0.501).abs() < 0.05, "{wave:?}: peaks at -6 dB: {peak}");
        }
        let added = tone(Tone { level_db: -60.0, ..Tone::default() });
        assert!(added.iter().all(|v| (v - 0.25).abs() < 0.0011), "added to what comes in");
        for wave in [ToneWave::WhiteNoise, ToneWave::PinkNoise] {
            let out = tone(Tone { wave, level_db: 0.0, replace: true, ..Tone::default() });
            let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len() as f32).sqrt();
            assert!((0.1..0.8).contains(&rms) && out.iter().all(|v| v.abs() <= 1.5), "{wave:?}: noise at a sensible level: {rms}");
        }
        let swept = tone(Tone { sweep: true, freq: 100.0, sweep_to: 1600.0, sweep_secs: 1.0, replace: true, ..Tone::default() });
        let l = channel(&swept, 0);
        let (early, late) = (crossings_of(&l[..4800]), crossings_of(&l[43_200..]));
        assert!((10..14).contains(&early) && (125..155).contains(&late), "a sweep rises from 100 Hz to 1600 Hz in a second: {early} then {late} in a tenth");
    }
}
