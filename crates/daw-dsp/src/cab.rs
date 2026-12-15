//! A speaker cabinet heard through a microphone, without an impulse response file: the
//! speaker's resonance, cone breakup and roll off, the back, the mic's own voice, proximity,
//! placement and angle, made into one magnitude response and played at minimum phase, as a
//! real cab and mic are. An impulse response file plays in its place when the slot has one.
//! The first block of taps runs directly and the rest by FFT, so it adds no latency.

use crate::biquad::{Biquad, Shape};
use crate::fir::{BLOCK, Convolver, Kernel};
use daw_core::fx::{Cab, Mic, Speaker};
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// The longest response it plays, in seconds.
const LONGEST: f32 = 0.1;

struct Voice {
    res_hz: f32,
    res_q: f32,
    bells: &'static [(f32, f32, f32)],
    lp_hz: f32,
    lp_order: i32,
    ripple_db: f32,
    horn: f32,
}

fn voice(s: Speaker) -> Voice {
    let v = |res_hz, res_q, bells, lp_hz, lp_order, ripple_db| Voice { res_hz, res_q, bells, lp_hz, lp_order, ripple_db, horn: 0.0 };
    match s {
        Speaker::British25 => v(90.0, 1.4, &[(180.0, 1.0, 1.0), (450.0, -1.5, 1.2), (1200.0, 2.0, 1.5), (2600.0, 4.0, 2.0), (3800.0, -3.0, 3.0), (5000.0, 2.0, 4.0)], 5200.0, 6, 2.5),
        Speaker::British30 => v(100.0, 1.5, &[(120.0, 1.0, 1.0), (400.0, -2.0, 1.2), (1500.0, 2.0, 1.2), (2400.0, 5.0, 2.5), (3300.0, 3.0, 3.0), (4200.0, -4.0, 3.0), (5200.0, 3.0, 5.0)], 5600.0, 8, 3.0),
        Speaker::AmericanAlnico => v(80.0, 1.2, &[(250.0, -1.0, 1.0), (600.0, -3.0, 0.9), (2000.0, 1.0, 1.5), (3500.0, 5.0, 2.0), (6500.0, 2.0, 3.0)], 7000.0, 6, 2.0),
        Speaker::American10 => v(110.0, 1.4, &[(300.0, -1.0, 1.0), (900.0, 3.0, 1.0), (2200.0, 3.0, 1.8), (4000.0, -2.0, 3.0)], 5500.0, 6, 2.0),
        Speaker::Jazz15 => v(60.0, 1.2, &[(150.0, 2.0, 1.0), (800.0, -2.0, 1.0), (2000.0, 1.0, 1.5)], 3500.0, 4, 1.5),
        Speaker::Bass410 => Voice { horn: 0.35, ..v(65.0, 1.3, &[(120.0, 2.0, 1.0), (500.0, -2.0, 1.0), (1800.0, 2.0, 1.5), (3000.0, -3.0, 2.0)], 4000.0, 4, 2.0) },
        Speaker::Bass115 => v(45.0, 1.2, &[(100.0, 3.0, 1.0), (400.0, -1.0, 1.0), (1200.0, 1.0, 1.2)], 2800.0, 4, 1.5),
        Speaker::Bass810 => v(55.0, 1.0, &[(200.0, 3.0, 1.0), (350.0, 2.0, 1.0), (800.0, -2.0, 1.0), (2000.0, 2.0, 1.5)], 4500.0, 6, 2.0),
    }
}

struct MicVoice {
    hp_hz: f32,
    bells: &'static [(f32, f32, f32)],
    lp_hz: f32,
    proximity_db: f32,
}

fn mic_voice(m: Mic) -> MicVoice {
    match m {
        Mic::Dynamic => MicVoice { hp_hz: 60.0, bells: &[(5500.0, 4.0, 1.5), (9000.0, -3.0, 1.0)], lp_hz: 14_000.0, proximity_db: 10.0 },
        Mic::BigDynamic => MicVoice { hp_hz: 30.0, bells: &[(400.0, -4.0, 0.8), (4000.0, 4.0, 1.2)], lp_hz: 12_000.0, proximity_db: 8.0 },
        Mic::Ribbon => MicVoice { hp_hz: 30.0, bells: &[(1500.0, -1.0, 1.0)], lp_hz: 9000.0, proximity_db: 14.0 },
        Mic::Condenser => MicVoice { hp_hz: 25.0, bells: &[(10_000.0, 2.0, 1.0)], lp_hz: 20_000.0, proximity_db: 4.0 },
    }
}

/// A bell's gain in dB at `f`, peaking at `gain` at `f0`, `q` wide on a log scale.
pub(crate) fn bell(f: f32, f0: f32, gain: f32, q: f32) -> f32 {
    let x = (f / f0).log2() * q * 1.4;
    gain / (1.0 + x * x)
}

/// A shelf's gain in dB at `f`: `gain` above `f0` (below with a negative slope).
pub(crate) fn shelf(f: f32, f0: f32, gain: f32, up: bool) -> f32 {
    let x = (f / f0).log2() * 2.0;
    let s = 1.0 / (1.0 + (-x).exp());
    gain * if up { s } else { 1.0 - s }
}

pub(crate) fn high_pass(f: f32, f0: f32, q: f32) -> f32 {
    let r = f / f0;
    let m = r * r / ((1.0 - r * r).powi(2) + (r / q).powi(2)).sqrt();
    20.0 * m.max(1e-6).log10()
}

pub(crate) fn low_pass(f: f32, f0: f32, order: i32) -> f32 {
    -10.0 * (1.0 + (f / f0).powi(2 * order)).log10()
}

/// The speaker's breakup: dense small peaks and dips through the upper mids, the same for a
/// speaker every time.
fn ripple(f: f32, s: Speaker, depth: f32, top: f32) -> f32 {
    let mut seed = 0x9e37_79b9u32.wrapping_mul(s as u32 + 1);
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let o = f.max(1.0).log2();
    let mut sum = 0.0;
    for k in 0..6 {
        let rate = 3.0 + 9.0 * next() + k as f32 * 2.0;
        sum += (TAU * (o * rate + next())).sin() / (k as f32 + 1.5);
    }
    let rise = ((o - 1500f32.log2()) / 1.4).clamp(0.0, 1.0);
    let fall = ((top.log2() + 1.0 - o) / 1.0).clamp(0.0, 1.0);
    sum * depth * rise * rise * fall
}

/// The cab's response in dB at `f`, before its cuts and level.
pub fn cab_response(c: &Cab, f: f32) -> f32 {
    let v = voice(c.speaker);
    let m = mic_voice(c.mic);
    let edge = c.position.clamp(0.0, 1.0);
    let off = (c.angle / 90.0).clamp(0.0, 1.0);
    let lp = v.lp_hz * (1.0 - 0.45 * edge) * (1.0 - 0.3 * off);
    let q = if c.closed { v.res_q * 1.4 } else { v.res_q * 0.7 };
    let mut db = high_pass(f, v.res_hz, q) + low_pass(f, lp, v.lp_order);
    if v.horn > 0.0 {
        let cone = 10f32.powf(db / 20.0);
        let horn = v.horn * 10f32.powf((high_pass(f, 3500.0, FRAC_1_SQRT_2) * 2.0 + low_pass(f, 12_000.0 * (1.0 - 0.4 * off), 4)) / 20.0);
        db = 20.0 * (cone + horn).max(1e-6).log10();
    }
    let scale = 1.0 - 0.6 * edge;
    for &(f0, g, bq) in v.bells {
        db += bell(f, f0, if f0 > 2000.0 { g * scale } else { g }, bq);
    }
    db += ripple(f, c.speaker, v.ripple_db * (1.0 - 0.5 * edge), lp);
    if c.closed {
        db += bell(f, v.res_hz * 1.1, 2.0, 1.5);
    } else {
        db += shelf(f, 120.0, -3.0, false);
    }
    db += bell(f, v.res_hz, c.thump_db, 1.5) + bell(f, 300.0, 2.0 * edge, 0.8);
    db += high_pass(f, m.hp_hz, FRAC_1_SQRT_2) + low_pass(f, m.lp_hz, 2);
    for &(f0, g, bq) in m.bells {
        db += bell(f, f0, g * (1.0 - 0.5 * off), bq);
    }
    let near = (-c.distance.max(0.0) / 6.0).exp();
    db += shelf(f, 200.0, m.proximity_db * near, false);
    db += shelf(f, 3000.0, -10.0 * off, true) + shelf(f, 8000.0, -3.0 * (c.distance / 100.0).clamp(0.0, 1.0), true);
    let tau = (0.3 + c.distance.max(0.0) * 0.02) * 0.001;
    let r = 0.25 * (c.distance / 30.0).clamp(0.0, 1.0);
    let comb = (1.0 + r * r + 2.0 * r * (TAU * f * tau).cos()).sqrt();
    db + 20.0 * comb.log10()
}

/// `mag` (linear, over FFT bins up to half the size) as a minimum phase impulse response of
/// `len` taps, its level brought to unity across the guitar's range.
pub(crate) fn min_phase(mag: &mut [f32], n: usize, rate: f32, len: usize) -> Vec<f32> {
    let (lo, hi) = ((100.0 * n as f32 / rate) as usize, (5000.0 * n as f32 / rate) as usize);
    let mean = mag[lo.max(1)..hi.min(mag.len())].iter().map(|m| m * m).sum::<f32>() / (hi.min(mag.len()) - lo.max(1)).max(1) as f32;
    let norm = mean.sqrt().max(1e-9).recip();
    let mut planner = FftPlanner::<f32>::new();
    let (fwd, inv) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let mut buf: Vec<C> = (0..n).map(|i| C::new((mag[i.min(n - i)] * norm).max(1e-7).ln(), 0.0)).collect();
    inv.process(&mut buf);
    let scale = 1.0 / n as f32;
    for (i, v) in buf.iter_mut().enumerate() {
        let fold = match i {
            0 => 1.0,
            i if i < n / 2 => 2.0,
            i if i == n / 2 => 1.0,
            _ => 0.0,
        };
        *v = C::new(v.re * scale * fold, 0.0);
    }
    fwd.process(&mut buf);
    for v in buf.iter_mut() {
        *v = v.exp();
    }
    inv.process(&mut buf);
    let mut ir: Vec<f32> = buf.iter().take(len).map(|v| v.re * scale).collect();
    let fade = len / 8;
    for (k, v) in ir[len - fade..].iter_mut().enumerate() {
        *v *= 0.5 + 0.5 * (std::f32::consts::PI * k as f32 / fade as f32).cos();
    }
    ir
}

fn taps_for(rate: f32) -> (usize, usize) {
    let len = ((LONGEST * rate) as usize).next_multiple_of(BLOCK).max(2 * BLOCK);
    (len, (4 * len).next_power_of_two())
}

/// The impulse response the cab makes at `rate`, with a distant room mic mixed in.
pub fn cab_impulse(c: &Cab, rate: f32) -> Vec<f32> {
    let (len, n) = taps_for(rate);
    let mut mag: Vec<f32> = (0..=n / 2).map(|i| 10f32.powf(cab_response(c, (i as f32 * rate / n as f32).max(1.0)) / 20.0)).collect();
    let mut ir = min_phase(&mut mag, n, rate, len);
    let room = c.room.clamp(0.0, 1.0);
    if room > 0.0 {
        let far = Cab { distance: 120.0, angle: 30.0, room: 0.0, ..*c };
        let mut mag: Vec<f32> = (0..=n / 2).map(|i| 10f32.powf(cab_response(&far, (i as f32 * rate / n as f32).max(1.0)) / 20.0)).collect();
        let far = min_phase(&mut mag, n, rate, len);
        for (k, (ms, g)) in [(3.5, 0.7), (7.1, 0.45), (11.3, 0.3), (17.9, 0.2)].into_iter().enumerate() {
            let at = (ms * 0.001 * rate) as usize;
            let g = g * room * if k % 2 == 0 { 1.0 } else { -1.0 };
            for (o, v) in ir.iter_mut().skip(at).zip(&far) {
                *o += v * g;
            }
        }
    }
    ir
}

/// An impulse response file's taps brought to unity across the guitar's range, up to the
/// longest it plays.
pub fn file_impulse(ir: &[f32], rate: f32) -> Vec<f32> {
    let (len, n) = taps_for(rate);
    let len = len.min(ir.len().next_multiple_of(BLOCK).max(2 * BLOCK));
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let mut buf: Vec<C> = ir.iter().take(len).map(|v| C::new(*v, 0.0)).chain(std::iter::repeat(C::default())).take(n).collect();
    fwd.process(&mut buf);
    let (lo, hi) = ((100.0 * n as f32 / rate) as usize, (5000.0 * n as f32 / rate) as usize);
    let mean = buf[lo.max(1)..hi].iter().map(|v| v.norm_sqr()).sum::<f32>() / (hi - lo.max(1)).max(1) as f32;
    let norm = mean.sqrt().max(1e-9).recip();
    let mut out: Vec<f32> = ir.iter().take(len).map(|v| v * norm).collect();
    out.resize(len, 0.0);
    out
}

/// The part of a long impulse past the direct head: its convolver, kernel and output.
type Tail = (Convolver, Kernel, Vec<[f32; 2]>);

pub struct CabFx {
    pub(super) active: bool,
    head: Box<[f32; BLOCK]>,
    history: Box<[[f32; 2 * BLOCK]; 2]>,
    at: usize,
    tail: Option<Box<Tail>>,
    low: Biquad,
    high: Biquad,
    cuts: (bool, bool),
    mix: f32,
    /// Frames in a row whose two sides matched: past a block, the right side's convolution is
    /// the left's, so it isn't worked out again.
    same: usize,
}

impl CabFx {
    pub fn new(c: &Cab, rate: f32) -> CabFx {
        let mut fx = CabFx { active: false, head: Box::new([0.0; BLOCK]), history: Box::new([[0.0; 2 * BLOCK]; 2]), at: 0, tail: None, low: Biquad::default(), high: Biquad::default(), cuts: (false, false), mix: 1.0, same: 0 };
        if c.synthetic { fx.set_taps(&cab_impulse(c, rate)); }
        fx.configure(c, rate);
        fx
    }

    /// Play through `taps`, made off the audio thread.
    pub fn set_taps(&mut self, taps: &[f32]) {
        self.active = !taps.is_empty();
        let n = taps.len().min(BLOCK);
        self.head.fill(0.0);
        for (k, t) in taps[..n].iter().enumerate() {
            self.head[BLOCK - 1 - k] = *t;
        }
        self.tail = (taps.len() > BLOCK).then(|| {
            let rest = &taps[BLOCK..];
            let parts = rest.len().div_ceil(BLOCK);
            Box::new((Convolver::new(parts), Kernel::from_taps(rest, parts), vec![[0.0; 2]; BLOCK]))
        });
    }

    pub fn configure(&mut self, c: &Cab, rate: f32) {
        self.cuts = (c.low_cut > 20.5, c.high_cut < 19_900.0 && c.high_cut < rate * 0.45);
        self.low.set(Shape::HighPass, c.low_cut.min(rate * 0.45), FRAC_1_SQRT_2, 0.0, rate);
        self.high.set(Shape::LowPass, c.high_cut.min(rate * 0.45), FRAC_1_SQRT_2, 0.0, rate);
        self.mix = c.mix.clamp(0.0, 1.0);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        if !self.active { return; }
        for f in buf.as_chunks_mut::<2>().0 {
            let x = *f;
            for c in 0..2 {
                self.history[c][self.at] = x[c];
                self.history[c][self.at + BLOCK] = x[c];
            }
            self.at = (self.at + 1) % BLOCK;
            self.same = if x[0] == x[1] { self.same + 1 } else { 0 };
            let mut wet = [0.0f32; 2];
            let sides = if self.same >= BLOCK { 1 } else { 2 };
            for (c, w) in wet.iter_mut().enumerate().take(sides) {
                let h = &self.history[c][self.at..self.at + BLOCK];
                *w = h.iter().zip(self.head.iter()).map(|(a, b)| a * b).sum();
            }
            if sides == 1 {
                wet[1] = wet[0];
            }
            if let Some(t) = self.tail.as_deref_mut() {
                let (conv, kernel, out) = t;
                let late = out[conv.fill()];
                wet = [wet[0] + late[0], wet[1] + late[1]];
                if conv.push(x) {
                    conv.mono(kernel, out);
                }
            }
            for (c, w) in wet.iter_mut().enumerate() {
                if self.cuts.0 {
                    *w = self.low.tick(c, *w);
                }
                if self.cuts.1 {
                    *w = self.high.tick(c, *w);
                }
            }
            *f = [x[0] + (wet[0] - x[0]) * self.mix, x[1] + (wet[1] - x[1]) * self.mix];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::RATE;

    fn level_at(c: &Cab, hz: f32) -> f32 {
        cab_response(c, hz)
    }

    #[test]
    fn a_cab_rolls_off_the_fizz_and_the_mic_moving_out_darkens_it() {
        let c = Cab { synthetic: true, ..Default::default() };
        assert!(level_at(&c, 2500.0) - level_at(&c, 10_000.0) > 20.0, "speakers fall away above about 5 kHz");
        let edge = Cab { position: 1.0, ..c };
        assert!(level_at(&edge, 4000.0) < level_at(&c, 4000.0) - 3.0);
        let back = Cab { distance: 30.0, ..c };
        assert!(level_at(&back, 120.0) < level_at(&c, 120.0) - 3.0, "close mics lift the lows");
        let horn = Cab { speaker: Speaker::Bass410, ..c };
        let no_horn = Cab { speaker: Speaker::Bass810, ..c };
        assert!(level_at(&horn, 8000.0) > level_at(&no_horn, 8000.0) + 10.0);
    }

    #[test]
    fn an_empty_cab_is_dry_until_an_impulse_arrives() {
        let c = Cab::default();
        assert!(!c.synthetic);
        assert_ne!(c.shaping(), Cab { synthetic: true, ..c }.shaping());
        let mut fx = CabFx::new(&c, RATE);
        let dry = [0.25, -0.5, 0.0, 1.0];
        let mut audio = dry;
        fx.process(&mut audio);
        assert_eq!(audio, dry);
        fx.set_taps(&[0.5]);
        fx.process(&mut audio);
        assert_eq!(audio, dry.map(|x| x * 0.5));
    }

    #[test]
    fn the_impulse_plays_its_response_with_no_latency() {
        let c = Cab { synthetic: true, ..Default::default() };
        let taps = cab_impulse(&c, RATE);
        let peak = taps.iter().enumerate().fold((0, 0.0f32), |m, (k, v)| if v.abs() > m.1 { (k, v.abs()) } else { m });
        assert!(peak.0 < 48, "minimum phase puts the energy up front: peak at {}", peak.0);
        let mut fx = CabFx::new(&Cab { low_cut: 20.0, high_cut: 20_000.0, ..c }, RATE);
        let mut buf = vec![0.0f32; 2 * 4096];
        buf[0] = 1.0;
        buf[1] = 1.0;
        for chunk in buf.chunks_mut(2 * 64) {
            fx.process(chunk);
        }
        let heard: Vec<f32> = buf.iter().step_by(2).copied().collect();
        let worst = heard.iter().zip(&taps).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-4, "direct head and FFT tail add up to the taps: {worst}");
    }
}
