//! Compressor, gate, limiter and saturation, built from the parts in [`crate::detect`].

use crate::detect::{Ballistics, Curve, Detector, KeyFilter, Lookahead, TruePeak, db_fast, split, to_db};
use crate::oversample::Oversampler;
use crate::{coeff, db};
use daw_core::fx::{self, CompressorStyle, DynamicsMode, LimiterStyle, Placement};

/// How many dB a compressor turns a level down: nothing below the knee, `ratio` past it, and
/// a smooth bend `knee` dB wide around the threshold.
pub fn compression_db(threshold: f32, ratio: f32, knee: f32, level_db: f32) -> f32 {
    Curve::compressor(threshold, ratio, knee).gain(level_db)
}

/// How a style reads the level and bends the timing: an averaging window, feedback from the
/// output, extra knee, attack scaled, and how its release follows the gain.
struct Character {
    rms_ms: f32,
    feedback: bool,
    knee: f32,
    attack: f32,
    release: Release,
}

#[derive(Clone, Copy, PartialEq)]
enum Release {
    Even,
    /// Slower the deeper it has gone.
    Opto,
    /// Faster the deeper it has gone.
    Lunge,
}

fn character(style: CompressorStyle) -> Character {
    let c = |rms_ms, feedback, knee, attack, release| Character { rms_ms, feedback, knee, attack, release };
    match style {
        CompressorStyle::Clean => c(0.0, false, 0.0, 1.0, Release::Even),
        CompressorStyle::Classic => c(0.0, true, 0.0, 1.0, Release::Even),
        CompressorStyle::Opto => c(5.0, false, 6.0, 1.5, Release::Opto),
        CompressorStyle::Vocal => c(3.0, false, 8.0, 1.0, Release::Even),
        CompressorStyle::Mastering => c(20.0, false, 6.0, 1.0, Release::Even),
        CompressorStyle::Bus => c(10.0, true, 3.0, 1.0, Release::Even),
        CompressorStyle::Punch => c(0.0, false, 0.0, 3.0, Release::Even),
        CompressorStyle::Pumping => c(0.0, false, 0.0, 1.0, Release::Lunge),
    }
}

pub struct Compressor {
    curve: Curve,
    makeup: f32,
    mix: f32,
    placement: Placement,
    feedback: bool,
    release: Release,
    auto_release: bool,
    detector: Detector,
    key: KeyFilter,
    env: [Ballistics; 2],
    /// A slow average of the gain change, for auto release.
    slow: f32,
    slow_coeff: f32,
    look: Lookahead,
    last: [f32; 2],
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Compressor {
            curve: Curve::default(),
            makeup: 0.0,
            mix: 1.0,
            placement: Placement::Stereo,
            feedback: false,
            release: Release::Even,
            auto_release: false,
            detector: Detector::default(),
            key: KeyFilter::default(),
            env: [Ballistics::default(); 2],
            slow: 0.0,
            slow_coeff: coeff(500.0, rate),
            look: Lookahead::new(rate),
            last: [0.0; 2],
        }
    }

    pub fn configure(&mut self, c: &fx::Compressor, rate: f32) {
        let ch = character(c.style);
        self.curve = Curve { threshold: c.threshold_db, ratio: c.ratio.max(1.0), knee: c.knee_db.max(0.0) + ch.knee, range: -c.range_db.max(0.0), mode: DynamicsMode::Compress };
        let auto = if c.auto_gain { -self.curve.gain(-12.0) * 0.5 } else { 0.0 };
        self.makeup = c.makeup_db + auto;
        self.mix = c.mix.clamp(0.0, 1.0);
        self.placement = c.placement;
        self.feedback = ch.feedback;
        self.release = ch.release;
        self.auto_release = c.auto_release;
        self.detector.set(ch.rms_ms, c.link, rate);
        self.key.set(c.key_low, c.key_high, rate);
        for e in &mut self.env {
            e.set(c.attack_ms * ch.attack, c.release_ms, c.hold_ms, rate);
        }
        self.look.set(c.lookahead_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency()
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Compress `buf` by how loud `key` is, or `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let deepest = self.curve.range;
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let heard = match key {
                Some(k) => [k[2 * i], k[2 * i + 1]],
                None if self.feedback => self.last,
                None => split(self.placement, *frame).0,
            };
            let levels = self.detector.level(self.key.run(heard));
            let depth = self.env[0].env.min(self.env[1].env);
            self.slow = self.slow_coeff * self.slow + (1.0 - self.slow_coeff) * depth;
            let mut scale = match self.release {
                Release::Even => 1.0,
                Release::Opto => 1.0 / (1.0 + -depth / 6.0),
                Release::Lunge => 1.0 + -depth / 3.0,
            };
            if self.auto_release {
                scale *= (1.0 + (self.slow - depth).max(0.0) / 3.0).min(4.0) / (1.0 + (depth - self.slow).max(0.0) / 6.0);
            }
            let mut g = [1.0f32; 2];
            for c in 0..2 {
                let target = self.curve.gain(levels[c]).max(deepest);
                let env = self.env[c].follow_with(target, scale);
                g[c] = if env > -1e-4 && self.makeup == 0.0 { 1.0 } else { db_fast(env + self.makeup) };
            }
            let (work, rest) = split(self.placement, self.look.push(*frame));
            let wet = [work[0] * g[0], work[1] * g[1]];
            self.last = wet;
            for c in 0..2 {
                frame[c] = rest[c] + work[c] + (wet[c] - work[c]) * self.mix;
            }
        }
    }

    pub fn reduction_db(&self) -> f32 {
        self.env[0].env.min(self.env[1].env)
    }
}

pub struct Gate {
    curve: Curve,
    close: f32,
    open: [bool; 2],
    hold: usize,
    held: [usize; 2],
    duck: bool,
    mix: f32,
    detector: Detector,
    key: KeyFilter,
    env: [Ballistics; 2],
    look: Lookahead,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Gate { curve: Curve::default(), close: 0.0, open: [false; 2], hold: 0, held: [0; 2], duck: false, mix: 1.0, detector: Detector::default(), key: KeyFilter::default(), env: [Ballistics::default(); 2], look: Lookahead::new(rate) }
    }

    pub fn configure(&mut self, g: &fx::Gate, rate: f32) {
        self.curve = Curve { threshold: g.threshold_db, ratio: g.ratio.max(1.0), knee: g.knee_db.max(0.0), range: g.range_db.min(-0.01), mode: DynamicsMode::Expand };
        self.close = g.threshold_db - g.hysteresis_db.max(0.0);
        self.hold = (g.hold_ms.max(0.0) * 0.001 * rate) as usize;
        self.duck = g.duck;
        self.mix = g.mix.clamp(0.0, 1.0);
        self.detector.set(0.0, 1.0, rate);
        self.detector.hold_peaks(10.0, rate);
        self.key.set(g.key_low, g.key_high, rate);
        for e in &mut self.env {
            e.set(g.release_ms, g.attack_ms, 0.0, rate);
        }
        self.look.set(g.lookahead_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency()
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Open the gate on `key`, or on `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let range = self.curve.range;
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let heard = key.map_or(*frame, |k| [k[2 * i], k[2 * i + 1]]);
            let levels = self.detector.level(self.key.run(heard));
            let mut g = [1.0f32; 2];
            for c in 0..2 {
                if levels[c] >= self.curve.threshold {
                    self.open[c] = true;
                } else if levels[c] < self.close {
                    self.open[c] = false;
                }
                if self.open[c] {
                    self.held[c] = self.hold;
                } else if self.held[c] > 0 {
                    self.held[c] -= 1;
                }
                let target = if self.open[c] || self.held[c] > 0 { 0.0 } else { self.curve.gain(levels[c]) };
                let env = self.env[c].follow(target);
                let change = if self.duck { range - env } else { env };
                g[c] = db_fast(change);
            }
            let x = self.look.push(*frame);
            for c in 0..2 {
                frame[c] = x[c] + (x[c] * g[c] - x[c]) * self.mix;
            }
        }
    }

    pub fn reduction_db(&self) -> f32 {
        let env = self.env[0].env.min(self.env[1].env);
        if self.duck { self.curve.range - env } else { env }
    }
}

/// The lowest of the values pushed over a sliding window, kept as a queue rising from front to
/// back so its lowest is at the front, each with the count it leaves at.
struct MinWindow {
    queue: Box<[(f32, u64)]>,
    front: usize,
    len: usize,
    count: u64,
}

impl MinWindow {
    fn new(span: usize) -> MinWindow {
        MinWindow { queue: vec![(1.0, 0); span + 2].into_boxed_slice(), front: 0, len: 0, count: 0 }
    }

    /// The lowest of `g` and the `span - 1` values before it.
    #[inline]
    fn push(&mut self, g: f32, span: usize) -> f32 {
        let cap = self.queue.len();
        let back = |s: &Self| (s.front + s.len - 1) % cap;
        while self.len > 0 && self.queue[back(self)].0 >= g {
            self.len -= 1;
        }
        let at = (self.front + self.len) % cap;
        self.queue[at] = (g, self.count + span as u64);
        self.len += 1;
        self.count += 1;
        while self.queue[self.front].1 < self.count {
            self.front = (self.front + 1) % cap;
            self.len -= 1;
        }
        self.queue[self.front].0
    }
}

/// A look-ahead peak limiter: its gain comes down over the look-ahead before each peak, so the
/// output never passes the ceiling, and releases in its style's way.
pub struct Limiter {
    input: f32,
    ceiling: f32,
    dither: Option<f32>,
    seed: u32,
    core: Core,
    /// Raises the rate for the core and brings it back down, when oversampling.
    os: Option<Box<Oversampler>>,
}

/// The limiter itself, at the rate it works at.
struct Core {
    ceiling: f32,
    release: f32,
    release_ln: f32,
    attack: f32,
    link: f32,
    style: LimiterStyle,
    true_peak: bool,
    /// The delayed sound, each frame with the gain each channel needs when it plays.
    delay: Box<[([f32; 2], [f32; 2])]>,
    len: usize,
    at: usize,
    window: [MinWindow; 2],
    env: [f32; 2],
    slow: f32,
    slow_coeff: f32,
    peaks: TruePeak,
    /// The sound held back while the true peak reading catches up with it.
    fifo: [[f32; 2]; TruePeak::LATENCY],
    fifo_at: usize,
}

impl Limiter {
    pub fn new(rate: f32, oversampling: fx::Oversampling) -> Self {
        let factor = oversampling.factor();
        let rate = rate * factor as f32;
        let max = (crate::detect::MAX_LOOKAHEAD_MS * 0.001 * rate) as usize + 2 + factor;
        let mut l = Limiter {
            input: 1.0,
            ceiling: 1.0,
            dither: None,
            seed: 0x9E37_79B9,
            core: Core {
                ceiling: 1.0,
                release: 0.0,
                release_ln: 0.0,
                attack: 0.0,
                link: 1.0,
                style: LimiterStyle::Transparent,
                true_peak: false,
                delay: vec![([0.0; 2], [1.0; 2]); max].into_boxed_slice(),
                len: 1,
                at: 0,
                window: [MinWindow::new(max), MinWindow::new(max)],
                env: [1.0; 2],
                slow: 1.0,
                slow_coeff: coeff(400.0, rate),
                peaks: TruePeak::default(),
                fifo: [[0.0; 2]; TruePeak::LATENCY],
                fifo_at: 0,
            },
            os: (factor > 1).then(|| Box::new(Oversampler::new(factor))),
        };
        l.configure(&fx::Limiter { oversampling, ..fx::Limiter::default() }, rate / factor as f32);
        l
    }

    fn factor(&self) -> usize {
        self.os.as_ref().map_or(1, |o| o.factor())
    }

    pub fn configure(&mut self, l: &fx::Limiter, rate: f32) {
        let rate = rate * self.factor() as f32;
        self.input = db(l.gain_db);
        self.ceiling = db(l.ceiling_db);
        self.dither = l.dither.bits().map(|b| 2f32.powi(1 - b as i32));
        let c = &mut self.core;
        c.ceiling = self.ceiling;
        let release = l.release_ms * match l.style {
            LimiterStyle::Dynamic => 0.5,
            LimiterStyle::Aggressive => 0.35,
            LimiterStyle::Safe => 2.0,
            _ => 1.0,
        };
        c.release = coeff(release, rate);
        c.release_ln = c.release.max(1e-30).ln();
        let lookahead = l.lookahead_ms.clamp(0.1, crate::detect::MAX_LOOKAHEAD_MS);
        let attack = match l.style {
            LimiterStyle::Punchy => l.attack_ms.max(lookahead * 0.5),
            LimiterStyle::Safe => 0.0,
            _ => l.attack_ms,
        };
        c.attack = coeff(attack.min(lookahead), rate);
        c.link = l.link.clamp(0.0, 1.0);
        c.style = l.style;
        c.true_peak = l.true_peak;
        let mut len = ((lookahead * 0.001 * rate) as usize).clamp(1, c.delay.len() - 2);
        if let Some(os) = &self.os {
            let factor = os.factor();
            let held = len + if c.true_peak { TruePeak::LATENCY } else { 0 };
            len += (factor - held % factor) % factor;
        }
        if len != c.len {
            c.delay.fill(([0.0; 2], [1.0; 2]));
            c.at = 0;
            c.len = len;
        }
    }

    pub fn latency(&self) -> usize {
        let held = self.core.len + if self.core.true_peak { TruePeak::LATENCY } else { 0 };
        match &self.os {
            Some(os) => held / os.factor() + os.latency(),
            None => held,
        }
    }

    #[inline]
    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.as_chunks_mut::<2>().0 {
            let x = [frame[0] * self.input, frame[1] * self.input];
            let y = match self.os.as_mut() {
                Some(os) => {
                    for f in os.up(x).iter_mut() {
                        *f = self.core.tick(*f);
                    }
                    os.down()
                }
                None => self.core.tick(x),
            };
            for c in 0..2 {
                let mut y = y[c];
                if let Some(lsb) = self.dither {
                    let d = (self.noise() - self.noise()) * lsb;
                    y = ((y + d) / lsb).round() * lsb;
                }
                frame[c] = y.clamp(-self.ceiling, self.ceiling);
            }
        }
    }

    pub fn reduction_db(&self) -> f32 {
        to_db(self.core.env[0].min(self.core.env[1]))
    }
}

impl Core {
    #[inline]
    fn tick(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        let n = self.len;
        if self.style == LimiterStyle::Aggressive {
            let soft = self.ceiling * 1.4;
            x = x.map(|v| soft * tanh(v / soft));
        }
        let peaks = if self.true_peak {
            let late = std::mem::replace(&mut self.fifo[self.fifo_at], x);
            self.fifo_at = (self.fifo_at + 1) % TruePeak::LATENCY;
            let p = self.peaks.push(x);
            x = late;
            p
        } else {
            [x[0].abs(), x[1].abs()]
        };
        let own = peaks.map(|p| if p > self.ceiling { self.ceiling / p } else { 1.0 });
        let shared = own[0].min(own[1]);
        let need = own.map(|g| shared.powf(self.link) * g.powf(1.0 - self.link));
        let (out, needed) = std::mem::replace(&mut self.delay[self.at], (x, need));
        self.at = if self.at + 1 >= n { 0 } else { self.at + 1 };
        let deepest = self.env[0].min(self.env[1]);
        self.slow = self.slow_coeff * self.slow + (1.0 - self.slow_coeff) * deepest;
        let release = match self.style {
            LimiterStyle::Transparent | LimiterStyle::Dynamic if deepest < self.slow => (self.release_ln * 2.0).exp(),
            _ => self.release,
        };
        let mut y = [0.0f32; 2];
        for c in 0..2 {
            let target = self.window[c].push(need[c], n + 1);
            let env = self.env[c];
            let next = if target < env { self.attack * env + (1.0 - self.attack) * target } else { target + (env - target) * release };
            self.env[c] = next.min(needed[c]);
            y[c] = out[c] * self.env[c];
        }
        y
    }
}

/// tanh to within a ten-thousandth, from Lambert's continued fraction: much quicker than the
/// library's.
#[inline]
pub(crate) fn tanh(x: f32) -> f32 {
    if x.abs() >= 4.97 {
        return x.signum();
    }
    let x2 = x * x;
    let p = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let q = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    (p / q).clamp(-1.0, 1.0)
}

#[derive(Default)]
pub struct Saturation {
    drive: f32,
    tilt: f32,
    mix: f32,
    out: f32,
    lp: f32,
    low: [f32; 2],
}

impl Saturation {
    pub fn configure(&mut self, s: &fx::Saturation, rate: f32) {
        self.drive = db(s.drive_db);
        self.tilt = (s.tone - 0.5) * 0.8;
        self.mix = s.mix;
        self.out = db(s.output_db);
        self.lp = 1.0 - (-std::f32::consts::TAU * 1000.0 / rate).exp();
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for frame in buf.as_chunks_mut::<2>().0 {
            for (c, x) in frame.iter_mut().enumerate() {
                let y = tanh(*x * self.drive);
                self.low[c] += self.lp * (y - self.low[c]);
                let high = y - self.low[c];
                let toned = self.low[c] * (1.0 - self.tilt) + high * (1.0 + self.tilt);
                *x = (*x * (1.0 - self.mix) + toned * self.mix) * self.out;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn the_quick_tanh_matches_the_librarys() {
        for i in -8000..=8000 {
            let x = i as f32 / 1000.0;
            assert!((tanh(x) - x.tanh()).abs() < 1e-4, "tanh({x}) = {} not {}", tanh(x), x.tanh());
        }
    }

    #[test]
    fn the_limiters_window_finds_the_lowest_gain_it_holds() {
        let mut w = MinWindow::new(64);
        let n = 13;
        let mut seed = 7u32;
        let mut seen = Vec::new();
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let g = (seed >> 8) as f32 / (1 << 24) as f32;
            seen.push(g);
            let want = seen[seen.len().saturating_sub(n)..].iter().copied().fold(f32::MAX, f32::min);
            assert_eq!(w.push(g, n), want);
        }
    }

    fn compressor(f: impl FnOnce(&mut fx::Compressor)) -> Compressor {
        let mut s = fx::Compressor { threshold_db: -20.0, ratio: 4.0, attack_ms: 1.0, release_ms: 50.0, knee_db: 0.0, ..Default::default() };
        f(&mut s);
        let mut c = Compressor::new(RATE);
        c.configure(&s, RATE);
        c
    }

    #[test]
    fn the_compressor_settles_to_its_ratio_above_the_threshold() {
        let mut c = compressor(|_| {});
        let mut buf = sine(200.0, 1.0, 48_000);
        c.process(&mut buf);
        let out = to_db(peak(&buf[48_000..]));
        assert!((out + 15.0).abs() < 1.5, "{out}");
        let mut quiet = sine(200.0, 0.01, 48_000);
        c.process(&mut quiet);
        let mut quiet = sine(200.0, 0.01, 48_000);
        c.process(&mut quiet);
        assert!((peak(&quiet[48_000..]) - 0.01).abs() < 0.001, "below the threshold it leaves the level alone");
    }

    #[test]
    fn range_mix_and_lookahead_shape_the_compressor() {
        let settle = |c: &mut Compressor| {
            let mut buf = sine(200.0, 1.0, 48_000);
            c.process(&mut buf);
            to_db(peak(&buf[48_000..]))
        };
        assert!((settle(&mut compressor(|c| c.range_db = 3.0)) + 3.0).abs() < 0.5, "never more than the range");
        let half = settle(&mut compressor(|c| c.mix = 0.5));
        assert!(half > -6.5 && half < -3.0, "half dry: {half}");
        let mut ahead = compressor(|c| c.lookahead_ms = 5.0);
        assert_eq!(ahead.latency(), 240);
        let mut hit = vec![0.0; 2 * 4800];
        for f in hit[2 * 2000..].chunks_mut(2) {
            f[0] = 1.0;
            f[1] = 1.0;
        }
        ahead.process(&mut hit);
        assert!(hit[2 * 2240] < 0.9, "it is already turning down when the hit plays");
        for style in CompressorStyle::ALL {
            assert!(settle(&mut compressor(|c| c.style = style)) < -6.0, "{style:?} compresses");
        }
    }

    #[test]
    fn mid_side_compression_leaves_the_other_part_alone() {
        let mut c = compressor(|c| c.placement = Placement::Side);
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 200.0 * i as f32 / RATE).sin();
            [s, s]
        }).collect();
        c.process(&mut buf);
        assert!((peak(&buf[48_000..]) - 1.0).abs() < 1e-3, "a mono signal has no side to compress");
    }

    #[test]
    fn the_gate_closes_below_its_threshold() {
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate::default(), RATE);
        let mut quiet = sine(200.0, db(-60.0), 48_000);
        g.process(&mut quiet);
        assert!(peak(&quiet[48_000..]) < 1e-5);
        let mut loud = sine(200.0, db(-20.0), 48_000);
        g.process(&mut loud);
        assert!((peak(&loud[48_000..]) - db(-20.0)).abs() < 0.01);
    }

    #[test]
    fn the_gate_expands_ducks_and_holds_open_with_hysteresis() {
        let run = |s: fx::Gate, amp: f32| {
            let mut g = Gate::new(RATE);
            g.configure(&s, RATE);
            let mut buf = sine(200.0, amp, 48_000);
            g.process(&mut buf);
            to_db(peak(&buf[48_000..]))
        };
        let gentle = run(fx::Gate { ratio: 2.0, threshold_db: -30.0, ..Default::default() }, db(-40.0));
        assert!((gentle + 50.0).abs() < 1.0, "2:1 below the threshold doubles the distance: {gentle}");
        let ducked = run(fx::Gate { duck: true, range_db: -12.0, threshold_db: -30.0, ..Default::default() }, db(-10.0));
        assert!((ducked + 22.0).abs() < 1.0, "a loud key turns it down by the range: {ducked}");
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate { threshold_db: -30.0, hysteresis_db: 10.0, hold_ms: 0.0, ..Default::default() }, RATE);
        let mut open = sine(200.0, db(-20.0), 4800);
        g.process(&mut open);
        let mut between = sine(200.0, db(-35.0), 48_000);
        g.process(&mut between);
        assert!((to_db(peak(&between[48_000..])) + 35.0).abs() < 0.1, "stays open until 10 dB under");
    }

    fn limiter(f: impl FnOnce(&mut fx::Limiter)) -> Limiter {
        let mut s = fx::Limiter { gain_db: 6.0, ceiling_db: -1.0, release_ms: 50.0, ..Default::default() };
        f(&mut s);
        let mut l = Limiter::new(RATE, fx::Oversampling::Off);
        l.configure(&s, RATE);
        l
    }

    #[test]
    fn the_limiter_never_passes_the_ceiling() {
        for style in LimiterStyle::ALL {
            for attack in [0.0, 1.0] {
                let mut l = limiter(|l| {
                    l.style = style;
                    l.attack_ms = attack;
                });
                let mut buf = sine(100.0, 1.0, 48_000);
                buf[20_000] = 3.0;
                l.process(&mut buf);
                assert!(peak(&buf) <= db(-1.0) + 1e-5, "{style:?} {}", peak(&buf));
                assert!(peak(&buf) > db(-1.5), "{style:?}");
            }
        }
        assert_eq!(limiter(|_| {}).latency(), 72);
        assert_eq!(limiter(|l| l.true_peak = true).latency(), 76);
    }

    #[test]
    fn true_peak_limiting_keeps_the_peaks_between_samples_under_too() {
        let mut l = limiter(|l| {
            l.true_peak = true;
            l.gain_db = 12.0;
        });
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 12_000.0 * i as f32 / RATE + 0.785).sin() * 0.7;
            [s, s]
        }).collect();
        l.process(&mut buf);
        let mut check = TruePeak::default();
        let most = buf[4800..].as_chunks::<2>().0.iter().fold(0.0f32, |m, f| m.max(check.push(*f)[0]));
        assert!(to_db(most) < -0.8, "{}", to_db(most));
    }

    #[test]
    fn oversampling_reports_its_delay_and_catches_more_between_samples() {
        let made = |os: fx::Oversampling, gain_db: f32| {
            let s = fx::Limiter { gain_db, ceiling_db: -1.0, release_ms: 50.0, oversampling: os, ..Default::default() };
            let mut l = Limiter::new(RATE, os);
            l.configure(&s, RATE);
            l
        };
        for os in [fx::Oversampling::X2, fx::Oversampling::X4, fx::Oversampling::X32] {
            let mut l = made(os, 0.0);
            let lat = l.latency();
            let mut buf = vec![0.0f32; 2 * 4096];
            buf[2 * 10] = 0.5;
            l.process(&mut buf);
            let at = buf.iter().step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            assert_eq!(at, 10 + lat, "{os:?}");
        }
        let tone = || -> Vec<f32> {
            (0..48_000).flat_map(|i| {
                let s = (std::f32::consts::TAU * 12_000.0 * i as f32 / RATE + 0.785).sin() * 0.7;
                [s, s]
            }).collect()
        };
        let between = |os| {
            let mut l = made(os, 12.0);
            let mut buf = tone();
            l.process(&mut buf);
            assert!(peak(&buf) <= db(-1.0) + 1e-5);
            let mut check = TruePeak::default();
            to_db(buf[4800..].as_chunks::<2>().0.iter().fold(0.0f32, |m, f| m.max(check.push(*f)[0])))
        };
        let (plain, over) = (between(fx::Oversampling::Off), between(fx::Oversampling::X8));
        assert!(over < plain - 1.0 && over < 0.0, "{plain} {over}");
    }

    #[test]
    fn dither_lands_on_the_bit_grid() {
        let mut l = limiter(|l| {
            l.dither = fx::Dither::Bits16;
            l.gain_db = 0.0;
        });
        let mut buf = sine(100.0, 0.25, 4800);
        l.process(&mut buf);
        let lsb = 2f32.powi(-15);
        assert!(buf.iter().all(|v| ((v / lsb) - (v / lsb).round()).abs() < 1e-3));
    }

    #[test]
    fn saturation_rounds_peaks_off() {
        let mut s = Saturation::default();
        s.configure(&fx::Saturation { drive_db: 24.0, tone: 0.5, mix: 1.0, output_db: 0.0 }, RATE);
        let mut buf = sine(100.0, 1.0, 4800);
        s.process(&mut buf);
        assert!(peak(&buf) <= 1.001);
        assert!(rms(&buf) > 0.85, "driven hard, a sine is nearly square");
    }
}
