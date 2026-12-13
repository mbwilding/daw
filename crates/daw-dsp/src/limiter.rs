//! The look-ahead limiter. A slow stage follows the sound's average level with the attack and
//! release; a fast stage catches whatever peaks it leaves over the look-ahead, ramping down so
//! it reaches each peak's gain exactly as the peak plays. With true peak limiting, a last
//! stage reads the output between samples and smooths away what the limiting itself pushed
//! over. Then dither, its noise shaped.

use crate::detect::{TruePeak, to_db};
use crate::dynamics::tanh;
use crate::oversample::Oversampler;
use crate::{coeff, db};
use daw_core::fx::{self, LimiterStyle, Shaping};

/// Error feedback taps for each noise shaping: a gentle notch around 3.5 kHz, an ear weighted
/// five tap curve, and a nine tap curve after the ear at low levels.
const BASIC: [f32; 2] = [1.229, -0.49];
const OPTIMIZED: [f32; 5] = [2.033, -2.165, 1.959, -1.590, 0.6149];
const WEIGHTED: [f32; 9] = [2.412, -3.370, 3.937, -4.174, 3.353, -2.205, 1.281, -0.569, 0.0847];
const TAPS: usize = WEIGHTED.len();

/// The error feedback that shapes dither's noise.
pub fn noise_shape(s: Shaping) -> &'static [f32] {
    match s {
        Shaping::Basic => &BASIC,
        Shaping::Optimized => &OPTIMIZED,
        Shaping::Weighted => &WEIGHTED,
    }
}

/// Rounds to a bit depth with triangular dither of two steps peak to peak, its noise pushed
/// up where the ear hears least.
pub struct Ditherer {
    lsb: f32,
    shape: &'static [f32],
    errors: [[f32; TAPS]; 2],
    seed: u32,
}

impl Ditherer {
    pub fn new(bits: u32, shaping: Shaping) -> Ditherer {
        Ditherer { lsb: 2f32.powi(1 - bits as i32), shape: noise_shape(shaping), errors: [[0.0; TAPS]; 2], seed: 0x9E37_79B9 }
    }

    #[inline]
    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    /// Channel `c`'s next sample, rounded to the grid.
    #[inline]
    pub fn tick(&mut self, c: usize, y: f32) -> f32 {
        let d = (self.noise() - self.noise()) * self.lsb;
        let e = &mut self.errors[c];
        let v = y - self.shape.iter().zip(e.iter()).map(|(h, e)| h * e).sum::<f32>();
        let q = (((v + d) / self.lsb).round() * self.lsb).clamp(-1.0, 1.0 - self.lsb);
        e.rotate_right(1);
        e[0] = q - v;
        q
    }

    /// The highest level on its grid at or under `v`.
    pub fn floor(&self, v: f32) -> f32 {
        (v / self.lsb).floor() * self.lsb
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

    fn clear(&mut self) {
        self.front = 0;
        self.len = 0;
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

/// A gain that comes down over `span` samples to the lowest it will need, reaching it as the
/// sample needing it plays: the lowest over the window, then averaged over it.
struct Ramp {
    window: MinWindow,
    ring: Box<[f32]>,
    at: usize,
    sum: f64,
}

impl Ramp {
    fn new(most: usize) -> Ramp {
        Ramp { window: MinWindow::new(most + 1), ring: vec![1.0; most + 1].into_boxed_slice(), at: 0, sum: (most + 1) as f64 }
    }

    fn clear(&mut self, span: usize) {
        self.window.clear();
        self.ring.fill(1.0);
        self.at = 0;
        self.sum = span as f64;
    }

    /// Take the gain needed now and give the gain for the sample `span - 1` back.
    #[inline]
    fn push(&mut self, g: f32, span: usize) -> f32 {
        let low = self.window.push(g, span);
        self.sum += (low - self.ring[self.at]) as f64;
        self.ring[self.at] = low;
        self.at = if self.at + 1 >= span { 0 } else { self.at + 1 };
        (self.sum / span as f64).min(1.0) as f32
    }
}

/// How each style limits.
#[derive(Clone, Copy)]
struct Voice {
    /// How quickly the fast stage lets go after a peak, in ms.
    transient_ms: f32,
    /// Scales the release.
    release: f32,
    /// Release faster after short dips than long ones.
    adaptive: bool,
    /// The shortest attack, so the fast stage takes more of the peaks.
    attack_ms: f32,
    /// How far transients are lifted before limiting, keeping their punch.
    emphasis: f32,
    /// A soft clip before the limiter, its knee this far over the ceiling.
    clip: Option<f32>,
}

fn voice(style: LimiterStyle) -> Voice {
    let v = Voice { transient_ms: 8.0, release: 1.0, adaptive: true, attack_ms: 0.0, emphasis: 0.0, clip: None };
    match style {
        LimiterStyle::Transparent => v,
        LimiterStyle::Punchy => Voice { transient_ms: 3.0, release: 0.7, adaptive: false, attack_ms: 5.0, ..v },
        LimiterStyle::Dynamic => Voice { transient_ms: 2.0, release: 0.5, emphasis: 1.0, ..v },
        LimiterStyle::Allround => Voice { transient_ms: 5.0, release: 0.8, attack_ms: 1.0, ..v },
        LimiterStyle::Aggressive => Voice { transient_ms: 1.0, release: 0.35, adaptive: false, clip: Some(1.4), ..v },
        LimiterStyle::Modern => Voice { transient_ms: 1.5, attack_ms: 2.0, ..v },
        LimiterStyle::Bus => Voice { transient_ms: 15.0, release: 3.0, adaptive: false, ..v },
        LimiterStyle::Safe => Voice { transient_ms: 30.0, release: 2.0, ..v },
    }
}

/// A frame as it waits in the delay: the input, what it needed of itself and the slow stage's gain.
type Delayed = ([f32; 2], [f32; 2], [f32; 2]);

/// The two stages, at the rate the limiter works at.
struct Core {
    ceiling: f32,
    voice: Voice,
    attack: f32,
    release: f32,
    release_fast: f32,
    transient: f32,
    link: f32,
    release_link: f32,
    true_peak: bool,
    audition: bool,
    /// The delayed sound, each frame with the least gain each channel needs and the slow
    /// stage's gain when it was heard.
    delay: Box<[Delayed]>,
    len: usize,
    at: usize,
    ramps: [Ramp; 2],
    slow: [f32; 2],
    fast: [f32; 2],
    /// The deepest slow gain, averaged, for the adaptive release.
    average: f32,
    average_coeff: f32,
    gain: [f32; 2],
    /// The transient emphasis's fast and slow levels.
    lift: [f32; 2],
    lift_coeffs: [f32; 3],
    peaks: TruePeak,
    /// The sound held back while the true peak reading catches up with it.
    fifo: [[f32; 2]; TruePeak::LATENCY],
    fifo_at: usize,
}

/// Smooths away true peak overshoot left in the output, over a short look-ahead.
struct Safety {
    ceiling: f32,
    peaks: TruePeak,
    ramp: Ramp,
    delay: Box<[[f32; 2]]>,
    at: usize,
    release: f32,
    gain: f32,
    /// What the peak between the last two samples needed: both samples must meet it.
    last: f32,
}

impl Safety {
    /// Samples it looks ahead, besides the true peak reading's delay.
    fn span(rate: f32) -> usize {
        ((0.0005 * rate) as usize).max(4)
    }

    fn new(rate: f32) -> Safety {
        let span = Safety::span(rate);
        let mut ramp = Ramp::new(span);
        ramp.clear(span + 1);
        Safety { ceiling: 1.0, peaks: TruePeak::default(), ramp, delay: vec![[0.0; 2]; span + TruePeak::LATENCY].into_boxed_slice(), at: 0, release: coeff(20.0, rate), gain: 1.0, last: 1.0 }
    }

    fn latency(&self) -> usize {
        self.delay.len()
    }

    #[inline]
    fn tick(&mut self, y: [f32; 2]) -> [f32; 2] {
        let p = self.peaks.push(y);
        let top = p[0].max(p[1]);
        let now = if top > self.ceiling { self.ceiling / top } else { 1.0 };
        let need = now.min(std::mem::replace(&mut self.last, now));
        let span = self.delay.len() - TruePeak::LATENCY + 1;
        let down = self.ramp.push(need, span);
        self.gain = if down < self.gain { down } else { down + self.release * (self.gain - down) };
        let out = std::mem::replace(&mut self.delay[self.at], y);
        self.at = (self.at + 1) % self.delay.len();
        [out[0] * self.gain, out[1] * self.gain]
    }
}

pub struct Limiter {
    ceiling_db: f32,
    soft_clip: f32,
    emphasis: f32,
    shaper: crate::transient::Shaper,
    input: f32,
    ceiling: f32,
    dither: Option<Ditherer>,
    made: (fx::Dither, Shaping),
    unity: bool,
    dc: Option<f32>,
    dc_state: [[f32; 2]; 2],
    core: Core,
    safety: Box<Safety>,
    /// Raises the rate for the core and brings it back down, when oversampling.
    os: Option<Box<Oversampler>>,
    /// The key, raised to the same rate.
    key_os: Option<Box<Oversampler>>,
}

impl Limiter {
    pub fn new(rate: f32, oversampling: fx::Oversampling) -> Self {
        let factor = oversampling.factor();
        let high = rate * factor as f32;
        let max = (crate::detect::MAX_LOOKAHEAD_MS * 0.001 * high) as usize + 2 + factor;
        let mut l = Limiter {
            ceiling_db: 0.0,
            soft_clip: 0.0,
            emphasis: 0.0,
            shaper: crate::transient::Shaper::new(fx::TransientAlgo::Natural, rate * 1.0),
            input: 1.0,
            ceiling: 1.0,
            dither: None,
            made: (fx::Dither::Off, Shaping::Basic),
            unity: false,
            dc: None,
            dc_state: [[0.0; 2]; 2],
            core: Core {
                ceiling: 1.0,
                voice: voice(LimiterStyle::Transparent),
                attack: 0.0,
                release: 0.0,
                release_fast: 0.0,
                transient: 0.0,
                link: 1.0,
                release_link: 1.0,
                true_peak: false,
                audition: false,
                delay: vec![([0.0; 2], [1.0; 2], [1.0; 2]); max].into_boxed_slice(),
                len: 0,
                at: 0,
                ramps: [Ramp::new(max), Ramp::new(max)],
                slow: [1.0; 2],
                fast: [1.0; 2],
                average: 1.0,
                average_coeff: coeff(400.0, high),
                gain: [1.0; 2],
                lift: [0.0; 2],
                lift_coeffs: [coeff(1.0, high), coeff(20.0, high), coeff(60.0, high)],
                peaks: TruePeak::default(),
                fifo: [[0.0; 2]; TruePeak::LATENCY],
                fifo_at: 0,
            },
            safety: Box::new(Safety::new(rate)),
            os: (factor > 1).then(|| Box::new(Oversampler::new(factor))),
            key_os: (factor > 1).then(|| Box::new(Oversampler::new(factor))),
        };
        l.configure(&fx::Limiter { oversampling, ..fx::Limiter::default() }, rate);
        l
    }

    fn factor(&self) -> usize {
        self.os.as_ref().map_or(1, |o| o.factor())
    }

    pub fn configure(&mut self, l: &fx::Limiter, base: f32) {
        let rate = base * self.factor() as f32;
        self.input = db(l.gain_db);
        self.ceiling = db(l.ceiling_db);
        self.ceiling_db = l.ceiling_db;
        self.soft_clip = l.soft_clip.clamp(0.0, 1.0);
        self.emphasis = l.emphasis.clamp(0.0, 1.0);
        if self.made != (l.dither, l.shaping) || self.dither.is_none() != l.dither.bits().is_none() {
            self.made = (l.dither, l.shaping);
            self.dither = l.dither.bits().map(|b| Ditherer::new(b, l.shaping));
        }
        self.unity = l.unity;
        self.dc = l.dc_filter.then(|| 1.0 - std::f32::consts::TAU * 5.0 / base);
        self.safety.ceiling = self.ceiling;
        let c = &mut self.core;
        let v = voice(l.style);
        c.voice = v;
        c.ceiling = self.ceiling;
        c.release = coeff(l.release_ms * v.release, rate);
        c.release_fast = c.release * c.release;
        c.attack = coeff(l.attack_ms.max(v.attack_ms), rate);
        c.transient = coeff(v.transient_ms, rate);
        c.link = l.link.clamp(0.0, 1.0);
        c.release_link = l.release_link.clamp(0.0, 1.0);
        c.audition = l.audition;
        let mode_changed = c.true_peak != l.true_peak;
        c.true_peak = l.true_peak;
        let lookahead = l.lookahead_ms.clamp(0.1, crate::detect::MAX_LOOKAHEAD_MS);
        let mut len = ((lookahead * 0.001 * rate) as usize).clamp(1, c.delay.len() - 2);
        if let Some(os) = &self.os {
            let factor = os.factor();
            let held = len + if c.true_peak { TruePeak::LATENCY } else { 0 };
            len += (factor - held % factor) % factor;
        }
        if len != c.len || mode_changed {
            // All three delays must restart together. Otherwise a dormant
            // true-peak stage can replay samples from before it was bypassed.
            c.peaks = TruePeak::default();
            c.fifo.fill([0.0; 2]);
            c.fifo_at = 0;
            let safety = &mut self.safety;
            safety.peaks = TruePeak::default();
            safety.delay.fill([0.0; 2]);
            safety.at = 0;
            safety.gain = 1.0;
            safety.last = 1.0;
            safety.ramp.clear(safety.delay.len() - TruePeak::LATENCY + 1);
            c.delay.fill(([0.0; 2], [1.0; 2], [1.0; 2]));
            c.at = 0;
            c.len = len;
            for r in &mut c.ramps {
                r.clear(len + 1);
            }
        }
    }

    pub fn latency(&self) -> usize {
        let held = self.core.len + if self.core.true_peak { TruePeak::LATENCY } else { 0 };
        let core = match &self.os {
            Some(os) => held / os.factor() + os.latency(),
            None => held,
        };
        core + if self.core.true_peak { self.safety.latency() } else { 0 }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Limit `buf` by the peaks of `key`, or its own without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let mut x = [frame[0] * self.input, frame[1] * self.input];
            if let Some(r) = self.dc {
                for (c, v) in x.iter_mut().enumerate() {
                    let [x1, y1] = self.dc_state[c];
                    let y = *v - x1 + r * y1;
                    self.dc_state[c] = [*v, y];
                    *v = y;
                }
            }
            if self.emphasis > 0.0 {
                // After a brickwall the attacks can only stand out if what follows them is lower.
                let (_, tail) = self.shaper.tick(x[0].abs().max(x[1].abs()));
                let lift = db(self.shaper.ease((-tail * 0.5).max(-6.0) * self.emphasis));
                x = x.map(|v| v * lift);
            }
            if self.soft_clip > 0.0 {
                let clip = fx::Clipper { shape: fx::ClipShape::Soft, ceiling_db: self.ceiling_db, knee: 0.6, ..fx::Clipper::default() };
                x = x.map(|v| v + (crate::clip_sample(&clip, v) - v) * self.soft_clip);
            }
            let k = key.map(|k| [k[2 * i] * self.input, k[2 * i + 1] * self.input]);
            let mut y = match self.os.as_mut() {
                Some(os) => {
                    let keys = match (k, self.key_os.as_mut()) {
                        (Some(k), Some(ko)) => Some(ko.up(k)),
                        _ => None,
                    };
                    let up = os.up(x);
                    for (j, f) in up.iter_mut().enumerate() {
                        *f = self.core.tick(*f, keys.as_ref().map(|ks| ks[j]));
                    }
                    os.down()
                }
                None => self.core.tick(x, k),
            };
            if self.core.true_peak {
                y = self.safety.tick(y);
            }
            for c in 0..2 {
                let mut y = y[c];
                if self.core.audition {
                    frame[c] = y;
                    continue;
                }
                y = y.clamp(-self.ceiling, self.ceiling);
                if let Some(d) = self.dither.as_mut() {
                    let top = d.floor(self.ceiling);
                    y = d.tick(c, y).clamp(-top, top);
                }
                frame[c] = if self.unity { y / self.input } else { y };
            }
        }
    }

    /// The gain it takes off now, in dB, below 0.
    pub fn reduction_db(&self) -> f32 {
        let g = self.core.gain[0].min(self.core.gain[1]) * if self.core.true_peak { self.safety.gain } else { 1.0 };
        to_db(g)
    }
}

impl Core {
    #[inline]
    fn tick(&mut self, mut x: [f32; 2], key: Option<[f32; 2]>) -> [f32; 2] {
        let n = self.len;
        let v = self.voice;
        if v.emphasis > 0.0 {
            let level = x[0].abs().max(x[1].abs());
            let [a, r, s] = self.lift_coeffs;
            let [fast, slow] = &mut self.lift;
            *fast = level + if level > *fast { a } else { r } * (*fast - level);
            *slow = level + s * (*slow - level);
            let lift = 1.0 + v.emphasis * 0.4 * (*fast / slow.max(1e-6) - 1.0).clamp(0.0, 1.0);
            x = x.map(|s| s * lift);
        }
        if let Some(knee) = v.clip {
            let soft = self.ceiling * knee;
            x = x.map(|s| soft * tanh(s / soft));
        }
        let heard = key.unwrap_or(x);
        let peaks = if self.true_peak {
            let late = std::mem::replace(&mut self.fifo[self.fifo_at], x);
            self.fifo_at = (self.fifo_at + 1) % TruePeak::LATENCY;
            let p = self.peaks.push(heard);
            x = late;
            p
        } else {
            [heard[0].abs(), heard[1].abs()]
        };
        let own = peaks.map(|p| if p > self.ceiling { self.ceiling / p } else { 1.0 });
        let shared = own[0].min(own[1]);
        let linked = |l: f32| own.map(|g| shared.powf(l) * g.powf(1.0 - l));
        let (need, settle) = (linked(self.link), linked(self.release_link));
        let deepest = self.slow[0].min(self.slow[1]);
        self.average = self.average_coeff * self.average + (1.0 - self.average_coeff) * deepest;
        let release = if v.adaptive && deepest < self.average { self.release_fast } else { self.release };
        let mut residual = [1.0f32; 2];
        for c in 0..2 {
            let s = self.slow[c];
            let to = settle[c];
            self.slow[c] = to + if to < s { self.attack } else { release } * (s - to);
            residual[c] = (need[c] / self.slow[c]).min(1.0);
        }
        let (out, least, slow) = std::mem::replace(&mut self.delay[self.at], (x, own, self.slow));
        self.at = if self.at + 1 >= n { 0 } else { self.at + 1 };
        let mut y = [0.0f32; 2];
        for c in 0..2 {
            let down = self.ramps[c].push(residual[c], n + 1);
            let f = self.fast[c];
            self.fast[c] = if down < f { down } else { down + self.transient * (f - down) };
            let g = (slow[c] * self.fast[c]).min(least[c]);
            self.gain[c] = g;
            y[c] = if self.audition { out[c] * (1.0 - g) } else { out[c] * g };
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn the_window_finds_the_lowest_gain_it_holds() {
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

    #[test]
    fn the_ramp_reaches_a_dip_as_it_arrives_and_eases_down_before() {
        let span = 9;
        let mut r = Ramp::new(32);
        r.clear(span);
        let out: Vec<f32> = (0..30).map(|i| r.push(if i == 10 { 0.1 } else { 1.0 }, span)).collect();
        assert_eq!(out[9], 1.0);
        assert!(out[10] < 1.0 && out[10] > 0.85, "it starts down as soon as it hears the dip: {}", out[10]);
        assert!(out[11..18].windows(2).all(|w| w[1] < w[0]), "and keeps easing down");
        assert!((out[18] - 0.1).abs() < 1e-6, "reaching it `span - 1` later: {}", out[18]);
        assert!(out[19] > 0.1, "then lets go");
    }

    fn limiter(f: impl FnOnce(&mut fx::Limiter)) -> Limiter {
        let mut s = fx::Limiter { gain_db: 6.0, ceiling_db: -1.0, release_ms: 50.0, ..Default::default() };
        f(&mut s);
        let mut l = Limiter::new(RATE, s.oversampling);
        l.configure(&s, RATE);
        l
    }

    #[test]
    fn switching_true_peak_cannot_replay_old_audio() {
        let mut settings = fx::Limiter { true_peak: true, ..Default::default() };
        let mut l = limiter(|p| *p = settings);
        l.process(&mut [0.5; 2048]);
        settings.true_peak = false;
        l.configure(&settings, RATE);
        l.process(&mut [0.0; 2048]);
        settings.true_peak = true;
        l.configure(&settings, RATE);
        let mut silence = [0.0; 2048];
        l.process(&mut silence);
        assert!(silence.iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn the_limiter_never_passes_the_ceiling() {
        for style in LimiterStyle::ALL {
            for attack in [0.0, 1.0, 100.0] {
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
        assert_eq!(limiter(|l| l.true_peak = true).latency(), 76 + Safety::span(RATE) + TruePeak::LATENCY);
    }

    /// How deep the gain goes on average over a steady loud tone with short bursts on top.
    fn depth(f: impl FnOnce(&mut fx::Limiter)) -> (f32, f32) {
        let mut l = limiter(f);
        let mut buf: Vec<f32> = (0..96_000).flat_map(|i| {
            let s = 0.4 * (std::f32::consts::TAU * 120.0 * i as f32 / RATE).sin() + if i % 4800 < 48 { 0.8 } else { 0.0 };
            [s, s]
        }).collect();
        l.process(&mut buf);
        (rms(&buf[96_000..]), peak(&buf[96_000..]))
    }

    #[test]
    fn a_slower_attack_leaves_the_bursts_to_the_fast_stage_and_sounds_louder() {
        let (quick, _) = depth(|l| l.attack_ms = 0.0);
        let (slow, top) = depth(|l| l.attack_ms = 200.0);
        assert!(slow > quick * 1.05, "the slow stage doesn't duck the tone after each burst: {quick} {slow}");
        assert!(top <= db(-1.0) + 1e-5);
    }

    #[test]
    fn styles_sound_different_and_bus_pumps_most() {
        let levels: Vec<f32> = LimiterStyle::ALL.iter().map(|&style| depth(|l| l.style = style).0).collect();
        for (i, a) in levels.iter().enumerate() {
            for b in &levels[i + 1..] {
                assert!((a - b).abs() > 1e-4, "{levels:?}");
            }
        }
        let bus = levels[LimiterStyle::ALL.iter().position(|s| *s == LimiterStyle::Bus).unwrap()];
        assert!(levels.iter().all(|l| *l >= bus - 1e-6), "the bus style holds its gain down longest: {levels:?}");
    }

    /// The highest true peak after the first `skip` frames, read from the start so the reader
    /// doesn't see a step where it begins.
    fn true_peak_of(buf: &[f32], skip: usize) -> f32 {
        let mut check = TruePeak::default();
        to_db(buf.as_chunks::<2>().0.iter().map(|f| check.push(*f)[0]).skip(skip).fold(0.0f32, f32::max))
    }

    fn tone() -> Vec<f32> {
        (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 12_000.0 * i as f32 / RATE + 0.785).sin() * 0.7;
            [s, s]
        }).collect()
    }

    #[test]
    fn true_peak_limiting_keeps_the_peaks_between_samples_under_too() {
        for os in [fx::Oversampling::Off, fx::Oversampling::X4] {
            for style in [LimiterStyle::Aggressive, LimiterStyle::Modern] {
                let mut l = limiter(|l| (l.true_peak, l.gain_db, l.oversampling, l.style, l.lookahead_ms) = (true, 12.0, os, style, 0.1));
                let mut buf = tone();
                l.process(&mut buf);
                let most = true_peak_of(&buf, 2400);
                assert!(most < -0.95, "{os:?} {style:?}: {most}");
            }
        }
    }

    #[test]
    fn oversampling_reports_its_delay_and_catches_more_between_samples() {
        for os in [fx::Oversampling::X2, fx::Oversampling::X4, fx::Oversampling::X32] {
            for true_peak in [false, true] {
                let mut l = limiter(|l| (l.gain_db, l.oversampling, l.true_peak) = (0.0, os, true_peak));
                let lat = l.latency();
                let mut buf = vec![0.0f32; 2 * 4096];
                buf[2 * 10] = 0.5;
                l.process(&mut buf);
                let at = buf.iter().step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
                assert_eq!(at, 10 + lat, "{os:?} {true_peak}");
            }
        }
        let between = |os| {
            let mut l = limiter(|l| (l.gain_db, l.oversampling) = (12.0, os));
            let mut buf = tone();
            l.process(&mut buf);
            assert!(peak(&buf) <= db(-1.0) + 1e-5);
            true_peak_of(&buf, 2400)
        };
        let (plain, over) = (between(fx::Oversampling::Off), between(fx::Oversampling::X8));
        assert!(over < plain - 1.0 && over < 0.0, "{plain} {over}");
    }

    #[test]
    fn dither_lands_on_the_bit_grid() {
        let mut l = limiter(|l| (l.dither, l.gain_db) = (fx::Dither::Bits16, 0.0));
        let mut buf = sine(100.0, 0.25, 4800);
        l.process(&mut buf);
        let lsb = 2f32.powi(-15);
        assert!(buf.iter().all(|v| ((v / lsb) - (v / lsb).round()).abs() < 1e-3));
    }

    /// The share of a signal's power between two frequencies.
    fn band_share(x: &[f32], lo: f32, hi: f32) -> f32 {
        let n = x.len();
        let power = |k: usize| {
            let w = std::f32::consts::TAU * k as f32 / n as f32;
            let (re, im) = x.iter().enumerate().fold((0.0f32, 0.0f32), |(re, im), (i, v)| (re + v * (w * i as f32).cos(), im - v * (w * i as f32).sin()));
            re * re + im * im
        };
        let bin = |f: f32| (f / RATE * n as f32) as usize;
        let total: f32 = (1..n / 2).step_by(8).map(power).sum();
        let part: f32 = (bin(lo)..bin(hi)).filter(|k| k % 8 == 1).map(power).sum();
        part / total
    }

    #[test]
    fn noise_shaping_moves_the_noise_out_of_the_middle_and_stays_on_the_grid() {
        let shaped = |shaping: fx::Shaping| {
            let mut l = limiter(|l| (l.dither, l.shaping, l.gain_db) = (fx::Dither::Bits16, shaping, 0.0));
            let dry = vec![0.0f32; 2 * 4096];
            let mut buf = dry.clone();
            l.process(&mut buf);
            let lsb = 2f32.powi(-15);
            assert!(buf.iter().all(|v| ((v / lsb) - (v / lsb).round()).abs() < 1e-3), "{shaping:?} lands on 16 bits");
            let e: Vec<f32> = buf.iter().step_by(2).copied().collect();
            (band_share(&e, 1000.0, 5000.0), band_share(&e, 15_000.0, 24_000.0))
        };
        let flat = (4000.0 / 24_000.0, 9000.0 / 24_000.0);
        for s in fx::Shaping::ALL {
            let (mid, top) = shaped(s);
            assert!(mid < flat.0 * 0.6, "{s:?} takes noise out of the middle: {mid}");
            assert!(top > flat.1, "{s:?} and puts it at the top: {top}");
        }
        assert!(shaped(fx::Shaping::Optimized).0 < shaped(fx::Shaping::Basic).0, "optimized goes further than basic");
    }

    #[test]
    fn release_link_brings_the_quiet_side_down_with_the_loud_one() {
        let right = |release_link: f32| {
            let mut l = limiter(|l| (l.link, l.release_link) = (0.0, release_link));
            let mut buf: Vec<f32> = (0..48_000).flat_map(|i| [if i % 4800 < 2400 { 1.0 } else { 0.1 }, 0.2]).collect();
            l.process(&mut buf);
            buf[48_000..].iter().skip(1).step_by(2).fold(1.0f32, |a, x| a.min(x.abs()))
        };
        let (apart, together) = (right(0.0), right(1.0));
        assert!((apart - 0.4).abs() < 0.01, "unlinked, the right only takes the gain: {apart}");
        assert!(together < 0.3, "linked, it follows the left down as it releases: {together}");
    }

    #[test]
    fn transient_link_keeps_a_peak_on_one_side_to_that_side() {
        let right = |link: f32| {
            let mut l = limiter(|l| (l.link, l.release_link, l.attack_ms, l.gain_db) = (link, 0.0, 500.0, 0.0));
            let mut buf: Vec<f32> = (0..48_000).flat_map(|i| [if i % 4800 == 100 { 1.5 } else { 0.1 }, 0.5]).collect();
            l.process(&mut buf);
            buf[48_000..].iter().skip(1).step_by(2).fold(1.0f32, |a, x| a.min(x.abs()))
        };
        assert!(right(0.0) > 0.49, "unlinked, the right is left alone: {}", right(0.0));
        assert!(right(1.0) < 0.45, "linked, it dips with the left: {}", right(1.0));
    }

    #[test]
    fn dc_filter_unity_gain_audition_and_key() {
        let mut dc = limiter(|l| (l.dc_filter, l.gain_db) = (true, 0.0));
        let mut buf = vec![0.3f32; 2 * 48_000];
        dc.process(&mut buf);
        assert!(buf[2 * 47_000..].iter().all(|v| v.abs() < 0.01), "the offset is gone");

        let mut unity = limiter(|l| (l.unity, l.gain_db) = (true, 12.0));
        assert!((settle(&mut unity, 0.05) - to_db(0.05)).abs() < 0.2, "quiet sound comes out as it went in");

        let mut listen = limiter(|l| l.audition = true);
        assert!(settle(&mut listen, 0.05) < -60.0, "nothing taken from a quiet sound");
        assert!(settle(&mut listen, 1.0) > -12.0, "plenty from a loud one");

        let mut keyed = limiter(|l| l.gain_db = 0.0);
        let mut buf = sine(200.0, 0.1, 48_000);
        let key = sine(200.0, 2.0, 48_000);
        keyed.process_keyed(&mut buf, Some(&key));
        assert!(peak(&buf[48_000..]) < 0.06, "a loud key turns a quiet sound down");
    }

    #[test]
    fn dynamic_style_keeps_more_of_a_hit_than_transparent() {
        let hit = |style| {
            let mut l = limiter(|l| (l.style, l.gain_db, l.ceiling_db) = (style, 0.0, 0.0));
            let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
                let s = if (24_000..24_480).contains(&i) { 0.6 } else { 0.3 } * (std::f32::consts::TAU * 200.0 * i as f32 / RATE).sin();
                [s, s]
            }).collect();
            l.process(&mut buf);
            peak(&buf[2 * 24_000..2 * 25_000]) / peak(&buf[2 * 30_000..2 * 31_000])
        };
        assert!(hit(LimiterStyle::Dynamic) > hit(LimiterStyle::Transparent) * 1.05);
    }

    fn settle(l: &mut Limiter, amp: f32) -> f32 {
        let mut buf = sine(200.0, amp, 48_000);
        l.process(&mut buf);
        to_db(peak(&buf[48_000..]))
    }
}
