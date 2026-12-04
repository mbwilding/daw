//! The de-esser: listens to a band of high frequencies and turns it, or everything, down
//! while it is loud. In voice mode it judges the band against the rest of the voice, so the
//! same sibilance is caught in loud and quiet words. Split mode turns down everything above
//! the band's low edge through a Linkwitz–Riley crossover, which sums back flat at rest.

use crate::biquad::{Biquad, Shape};
use crate::coeff;
use crate::detect::{Ballistics, Curve, Lookahead, db_fast, split, to_db};
use crate::oversample::GainStage;
use daw_core::fx::{Channels, DeEssBand, DeEssMode, DeEsser};
use std::f32::consts::FRAC_1_SQRT_2;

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

pub struct DeEsserFx {
    listen: Band,
    cut: Crossover,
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
}

impl DeEsserFx {
    pub fn new(rate: f32) -> Self {
        DeEsserFx {
            listen: Band::default(),
            cut: Crossover::default(),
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
        }
    }

    pub fn configure(&mut self, d: &DeEsser, rate: f32) {
        self.listen.set(d.low_hz, d.high_hz, rate);
        self.cut.set(d.low_hz, rate);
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
        self.look.set(d.lookahead_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.os.as_ref().map_or(0, |o| o.latency())
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Listen to `key`'s band, or `buf`'s own without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let x = key.map_or_else(|| split(self.placement.hears(), *f).0, |k| [k[2 * i], k[2 * i + 1]]);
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
            let rest = if self.hear { [0.0; 2] } else { rest };
            let (gained, other) = if self.wide {
                (delayed, rest)
            } else {
                let (low, high) = self.cut.run(delayed);
                (high, if self.hear { rest } else { [rest[0] + low[0], rest[1] + low[1]] })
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
    fn voice_mode_judges_the_band_against_the_whole_voice() {
        let d = DeEsser { threshold_db: -20.0, lookahead_ms: 0.0, ..DeEsser::default() };
        let loud = run(d, 8000.0, 0.5);
        let quiet = run(d, 8000.0, 0.02);
        assert!((loud - quiet).abs() < 1.5, "the same sibilance at any level: {loud} {quiet}");
        assert!(loud < -3.0);
    }
}
