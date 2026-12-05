//! The de-esser: listens to a band of high frequencies and turns it, or everything, down
//! while it is loud. In voice mode it judges the band against the rest of the voice, so the
//! same sibilance is caught in loud and quiet words. Split mode turns down everything above
//! the band's low edge through a linear phase split, which sums back flat at rest.

use crate::biquad::{Biquad, Shape};
use crate::coeff;
use crate::detect::{Ballistics, Curve, Lookahead, db_fast, split, to_db};
use crate::oversample::GainStage;
use daw_core::fx::{Channels, DeEssBand, DeEssMode, DeEsser};
use std::f32::consts::{FRAC_1_SQRT_2, PI, TAU};

/// The band, as two high passes at its low edge and a low pass at its high edge.
#[derive(Clone, Copy, Default)]
struct Band([Biquad; 3]);

impl Band {
    fn set(&mut self, low: f32, high: f32, rate: f32) {
        self.0[0].set(Shape::HighPass, low, FRAC_1_SQRT_2, 0.0, rate);
        self.0[1].set(Shape::HighPass, low, FRAC_1_SQRT_2, 0.0, rate);
        if high < rate * 0.45 && high < 20_000.0 {
            self.0[2].set(Shape::LowPass, high.max(low * 1.1), FRAC_1_SQRT_2, 0.0, rate);
        } else {
            self.0[2] = Biquad::default();
        }
    }

    #[inline]
    fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        let mut out = f;
        for b in self.0.iter_mut().filter(|b| b.active) {
            out = [b.tick(0, out[0]), b.tick(1, out[1])];
        }
        out
    }
}

/// Where a voice sits in voice mode: its level is compared to this, so the threshold reads as
/// it would on a voice peaking here.
const VOICE_DB: f32 = -12.0;

/// A fourth order Linkwitz–Riley crossover: two low passes and two high passes.
#[derive(Clone, Copy, Default)]
pub(crate) struct Crossover([Biquad; 4]);

impl Crossover {
    pub(crate) fn set(&mut self, freq: f32, rate: f32) {
        for (i, b) in self.0.iter_mut().enumerate() {
            b.set(if i < 2 { Shape::LowPass } else { Shape::HighPass }, freq, FRAC_1_SQRT_2, 0.0, rate);
        }
    }

    /// Carry on from where `old` was, keeping this one's frequency.
    pub(crate) fn keep_state(&mut self, old: &Crossover) {
        for (n, o) in self.0.iter_mut().zip(&old.0) {
            n.z = o.z;
        }
    }

    /// The parts below and above the crossover.
    #[inline]
    pub(crate) fn run(&mut self, f: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let [a, b, c, d] = &mut self.0;
        let low = [b.tick(0, a.tick(0, f[0])), b.tick(1, a.tick(1, f[1]))];
        let high = [d.tick(0, c.tick(0, f[0])), d.tick(1, c.tick(1, f[1]))];
        (low, high)
    }
}

/// The most taps the linear phase split takes.
const MOST_TAPS: usize = 1023;

/// A linear phase split: a windowed sinc low pass, and the input delayed to meet it less the
/// low pass, so the parts add back to the input, only later.
struct LinearSplit {
    taps: Box<[f32]>,
    n: usize,
    /// The last `n` frames twice over, so they can be read in one run oldest first.
    hist: Box<[[f32; 2]]>,
    at: usize,
    freq: f32,
}

impl LinearSplit {
    fn new() -> LinearSplit {
        LinearSplit { taps: vec![0.0; MOST_TAPS].into_boxed_slice(), n: 1, hist: vec![[0.0; 2]; 2 * MOST_TAPS].into_boxed_slice(), at: 0, freq: 0.0 }
    }

    /// Split at `freq`, with about a 5 ms filter at any rate.
    fn set(&mut self, freq: f32, rate: f32) {
        let n = ((rate / 48_000.0 * 255.0) as usize | 1).clamp(31, MOST_TAPS);
        if n == self.n && freq == self.freq {
            return;
        }
        if n != self.n {
            self.hist.fill([0.0; 2]);
            self.at = 0;
        }
        self.n = n;
        self.freq = freq;
        let fc = (freq / rate).clamp(1e-4, 0.49);
        let mid = (n - 1) as f32 / 2.0;
        let span = (n - 1) as f32;
        let mut sum = 0.0;
        for (i, t) in self.taps[..n].iter_mut().enumerate() {
            let x = i as f32 - mid;
            let sinc = if x == 0.0 { 2.0 * fc } else { (TAU * fc * x).sin() / (PI * x) };
            let a = TAU * i as f32 / span;
            *t = sinc * (0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos());
            sum += *t;
        }
        self.taps[..n].iter_mut().for_each(|t| *t /= sum);
    }

    fn delay(&self) -> usize {
        (self.n - 1) / 2
    }

    /// The parts below and above the split, both [`LinearSplit::delay`] frames late.
    #[inline]
    fn run(&mut self, f: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let n = self.n;
        self.hist[self.at] = f;
        self.hist[self.at + n] = f;
        let window = &self.hist[self.at + 1..self.at + 1 + n];
        self.at = if self.at + 1 >= n { 0 } else { self.at + 1 };
        let mut low = [0.0f32; 2];
        for (t, s) in self.taps[..n].iter().zip(window) {
            low[0] += t * s[0];
            low[1] += t * s[1];
        }
        let centre = window[(n - 1) / 2];
        (low, [centre[0] - low[0], centre[1] - low[1]])
    }
}

pub struct DeEsserFx {
    listen: Band,
    split: LinearSplit,
    curve: Curve,
    env: [Ballistics; 2],
    link: f32,
    voice: bool,
    wide: bool,
    hear: bool,
    audition: bool,
    placement: Channels,
    os: Option<Box<GainStage>>,
    /// The level of the whole voice, averaged, for voice mode.
    whole: [f32; 2],
    whole_coeff: f32,
    look: Lookahead,
    /// Holds back the part it leaves alone to meet the split's parts.
    rest_late: Lookahead,
    /// Holds back what it hears when the split delays the sound longer than the lookahead.
    hear_late: Lookahead,
}

impl DeEsserFx {
    pub fn new(rate: f32) -> Self {
        DeEsserFx {
            listen: Band::default(),
            split: LinearSplit::new(),
            curve: Curve::default(),
            env: [Ballistics::default(); 2],
            link: 1.0,
            voice: true,
            wide: false,
            hear: false,
            audition: false,
            placement: Channels::Stereo,
            os: None,
            whole: [0.0; 2],
            whole_coeff: coeff(30.0, rate),
            look: Lookahead::new(rate),
            rest_late: Lookahead::new(rate),
            hear_late: Lookahead::new(rate),
        }
    }

    pub fn configure(&mut self, d: &DeEsser, rate: f32) {
        self.listen.set(d.low_hz, d.high_hz, rate);
        self.curve = Curve::compressor(d.threshold_db, 8.0, 6.0);
        self.curve.range = -d.range_db.max(0.01);
        for e in &mut self.env {
            e.set(0.5, d.release_ms, 0.0, rate);
        }
        self.link = d.link.clamp(0.0, 1.0);
        self.voice = d.mode == DeEssMode::Voice;
        self.wide = d.band == DeEssBand::Wide;
        self.hear = d.listen;
        self.audition = d.audition;
        self.placement = d.placement;
        GainStage::follow(&mut self.os, d.oversampling);
        let ahead = (d.lookahead_ms.clamp(0.0, crate::detect::MAX_LOOKAHEAD_MS) * 0.001 * rate) as usize;
        let split = if self.wide {
            0
        } else {
            self.split.set(d.low_hz, rate);
            self.split.delay()
        };
        self.look.set_len(ahead.saturating_sub(split));
        self.rest_late.set_len(split);
        self.hear_late.set_len(split.saturating_sub(ahead));
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.rest_late.latency() + self.os.as_ref().map_or(0, |o| o.latency())
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Listen to `key`'s band, or `buf`'s own without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let x = self.hear_late.push(key.map_or_else(|| split(self.placement.hears(), *f).0, |k| [k[2 * i], k[2 * i + 1]]));
            let s = self.listen.run(x);
            if self.audition {
                *f = s;
                continue;
            }
            let mut level = [to_db(s[0].abs()), to_db(s[1].abs())];
            if self.voice {
                for c in 0..2 {
                    self.whole[c] = self.whole_coeff * self.whole[c] + (1.0 - self.whole_coeff) * x[c] * x[c];
                    let whole = to_db((self.whole[c] * 2.0).sqrt());
                    level[c] += VOICE_DB - whole.max(-60.0);
                }
            }
            let loud = level[0].max(level[1]);
            let mut g = [1.0f32; 2];
            for c in 0..2 {
                let heard = level[c] + (loud - level[c]) * self.link;
                g[c] = db_fast(self.env[c].follow(self.curve.gain(heard)));
            }
            let (delayed, rest) = split(self.placement.works(), self.look.push(*f));
            let (gained, other) = if self.wide {
                (delayed, if self.hear { [0.0; 2] } else { rest })
            } else {
                let rest = self.rest_late.push(rest);
                let (low, high) = self.split.run(delayed);
                (high, if self.hear { [0.0; 2] } else { [rest[0] + low[0], rest[1] + low[1]] })
            };
            let g = if self.hear { g.map(|g| 1.0 - g) } else { g };
            *f = match self.os.as_deref_mut() {
                Some(os) => os.run(gained, other, g),
                None => [other[0] + gained[0] * g[0], other[1] + gained[1] * g[1]],
            };
        }
    }

    pub fn reduction_db(&self) -> f32 {
        self.env[0].env.min(self.env[1].env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn run(d: DeEsser, freq: f32, amp: f32) -> f32 {
        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&d, RATE);
        let mut buf = sine(freq, amp, 48_000);
        fx.process(&mut buf);
        to_db(rms(&buf[48_000..]) / (amp * std::f32::consts::FRAC_1_SQRT_2))
    }

    #[test]
    fn oversampled_keyed_and_auditioned() {
        let d = DeEsser { mode: DeEssMode::Allround, lookahead_ms: 0.0, ..DeEsser::default() };
        let over = DeEsser { oversampling: daw_core::fx::Oversampling::X4, ..d };
        assert!(run(over, 8000.0, 0.5) < -6.0, "still catches sibilance");
        assert!(run(over, 300.0, 0.5).abs() < 0.5, "and passes the rest flat");

        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&d, RATE);
        let mut buf = sine(8000.0, 0.05, 48_000);
        let key = sine(8000.0, 0.5, 48_000);
        fx.process_keyed(&mut buf, Some(&key));
        assert!(rms(&buf[48_000..]) < 0.05 * 0.7 * 0.5, "a sibilant key turns quiet highs down");

        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&DeEsser { audition: true, ..d }, RATE);
        let mut low = sine(300.0, 0.5, 48_000);
        fx.process(&mut low);
        assert!(peak(&low[48_000..]) < 0.05, "audition plays only the band it listens to");
    }

    #[test]
    fn it_turns_down_loud_highs_and_leaves_the_rest() {
        let d = DeEsser { mode: DeEssMode::Allround, lookahead_ms: 0.0, ..DeEsser::default() };
        assert!(run(d, 8000.0, 0.5) < -6.0, "a loud 8 kHz tone is sibilance");
        assert!(run(d, 300.0, 0.5).abs() < 0.5, "a loud 300 Hz tone isn't");
        assert!(run(d, 8000.0, 0.005).abs() < 0.5, "quiet highs stay");
        let wide = run(DeEsser { band: DeEssBand::Wide, ..d }, 8000.0, 0.5);
        assert!(wide < -6.0);
        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&DeEsser { listen: true, ..d }, RATE);
        let mut low = sine(300.0, 0.5, 48_000);
        fx.process(&mut low);
        assert!(peak(&low[48_000..]) < 0.05, "listening plays only what it takes out");
    }

    #[test]
    fn the_linear_phase_split_sums_flat_and_reports_its_delay() {
        let d = DeEsser { mode: DeEssMode::Allround, threshold_db: 0.0, lookahead_ms: 0.0, ..DeEsser::default() };
        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&d, RATE);
        let lat = fx.latency();
        assert!(lat > 50 && lat < 200, "{lat}");
        let mut buf = vec![0.0f32; 2 * 4800];
        buf[2 * 10] = 0.1;
        buf[2 * 10 + 1] = 0.1;
        fx.process(&mut buf);
        assert!((buf[2 * (10 + lat)] - 0.1).abs() < 1e-4, "the impulse comes back whole, {lat} late");
        let elsewhere = buf.iter().enumerate().filter(|(i, _)| i / 2 != 10 + lat).fold(0.0f32, |m, (_, x)| m.max(x.abs()));
        assert!(elsewhere < 1e-5, "and nothing else: {elsewhere}");
        let wide = DeEsser { band: DeEssBand::Wide, ..d };
        fx.configure(&wide, RATE);
        assert_eq!(fx.latency(), 0);
        let ahead = DeEsser { lookahead_ms: 5.0, ..d };
        let mut fx = DeEsserFx::new(RATE);
        fx.configure(&ahead, RATE);
        assert_eq!(fx.latency(), 240, "the split's delay sits within a longer lookahead");
    }

    #[test]
    fn voice_mode_judges_the_band_against_the_whole_voice() {
        let d = DeEsser { threshold_db: -20.0, lookahead_ms: 0.0, ..DeEsser::default() };
        let loud = run(d, 8000.0, 0.5);
        let quiet = run(d, 8000.0, 0.02);
        assert!((loud - quiet).abs() < 1.5, "the same sibilance at any level: {loud} {quiet}");
        assert!(loud < -3.0);
    }
}
