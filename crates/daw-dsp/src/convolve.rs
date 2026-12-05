//! Convolution: the sound through an impulse response, partitioned into FFT blocks so any
//! length costs the same each block. The dry sound waits a block to meet it. The response is a
//! file or one made here, reshaped off the audio thread: stretched, toned, moved to minimum
//! phase, faded in, shortened and darkened along its tail.

use crate::biquad::{Biquad, Shape};
use crate::detect::Lookahead;
use crate::fir::{BLOCK, Convolver, Kernel};
use daw_core::fx::{Convolution, Impulse};
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// The longest impulse response it plays, in seconds.
pub const LONGEST_SECS: f32 = 8.0;

struct Response {
    conv: Convolver,
    left: Kernel,
    right: Kernel,
    out: Vec<[f32; 2]>,
}

pub struct ConvolutionFx {
    response: Option<Box<Response>>,
    predelay: Lookahead,
    dry: Lookahead,
    low: Option<Biquad>,
    high: Option<Biquad>,
    mix: f32,
    width: f32,
}

impl ConvolutionFx {
    pub fn new(rate: f32) -> ConvolutionFx {
        let mut dry = Lookahead::frames(BLOCK);
        dry.set_len(BLOCK);
        ConvolutionFx { response: None, predelay: Lookahead::frames((0.5 * rate) as usize + 1), dry, low: None, high: None, mix: 0.3, width: 1.0 }
    }

    /// Play through `ir`, each channel's taps, scaled so its energy is one and then by `gain_db`.
    pub fn set_impulse(&mut self, ir: [&[f32]; 2], gain_db: f32) {
        let energy = ir.iter().map(|c| c.iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
        if energy <= 1e-12 {
            self.response = None;
            return;
        }
        let scale = energy.sqrt().recip() * crate::db(gain_db);
        let taps = ir.map(|c| c.iter().map(|v| v * scale).collect::<Vec<_>>());
        let parts = taps[0].len().max(taps[1].len()).div_ceil(BLOCK).max(1);
        self.response = Some(Box::new(Response { conv: Convolver::new(parts), left: Kernel::from_taps(&taps[0], parts), right: Kernel::from_taps(&taps[1], parts), out: vec![[0.0; 2]; BLOCK] }));
    }

    pub fn latency(&self) -> usize {
        BLOCK
    }

    pub fn configure(&mut self, c: &Convolution, rate: f32, bpm: f32) {
        self.predelay.set_len((c.predelay_secs(bpm) * rate) as usize);
        let cut = |slot: &mut Option<Biquad>, on: bool, shape: Shape, f: f32| match (on, slot.as_mut()) {
            (false, _) => *slot = None,
            (true, Some(b)) => b.set(shape, f, FRAC_1_SQRT_2, 0.0, rate),
            (true, None) => {
                let mut b = Biquad::default();
                b.set(shape, f, FRAC_1_SQRT_2, 0.0, rate);
                *slot = Some(b);
            }
        };
        cut(&mut self.low, c.low_cut > 20.5, Shape::HighPass, c.low_cut.min(rate * 0.45));
        cut(&mut self.high, c.high_cut < 19_900.0 && c.high_cut < rate * 0.45, Shape::LowPass, c.high_cut);
        self.mix = c.mix.clamp(0.0, 1.0);
        self.width = c.width.clamp(0.0, 2.0);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for f in buf.as_chunks_mut::<2>().0 {
            let x = *f;
            let dry = self.dry.push(x);
            let mut wet = [0.0; 2];
            if let Some(r) = self.response.as_mut() {
                wet = r.out[r.conv.fill()];
                if r.conv.push(self.predelay.push(x)) {
                    r.conv.stereo(&r.left, &r.right, &mut r.out);
                }
                for (c, w) in wet.iter_mut().enumerate() {
                    if let Some(b) = self.low.as_mut() {
                        *w = b.tick(c, *w);
                    }
                    if let Some(b) = self.high.as_mut() {
                        *w = b.tick(c, *w);
                    }
                }
                let (mid, side) = ((wet[0] + wet[1]) * 0.5, (wet[0] - wet[1]) * 0.5 * self.width);
                wet = [mid + side, mid - side];
            }
            *f = [dry[0] * (1.0 - self.mix) + wet[0] * self.mix, dry[1] * (1.0 - self.mix) + wet[1] * self.mix];
        }
    }
}

/// Noise from a seed, the same every time.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

/// A one pole low pass whose cutoff falls along `x` from `top` Hz by `octaves` at the end.
fn darken(x: &mut [f32], top: f32, octaves: f32, rate: f32) {
    let n = x.len().max(1) as f32;
    let mut y = 0.0;
    for (i, v) in x.iter_mut().enumerate() {
        let hz = (top * (-octaves * i as f32 / n).exp2()).min(rate * 0.45);
        let k = 1.0 - (-TAU * hz / rate).exp();
        y += k * (*v - y);
        *v = y;
    }
}

/// An impulse response made here, for a convolution with no file: stereo, its two sides
/// different noise shaped by each kind's room.
pub fn synthetic(kind: Impulse, rate: f32) -> [Vec<f32>; 2] {
    let (secs, rt60, early, swell, top, octaves) = match kind {
        Impulse::SmallRoom => (0.6, 0.35, 0.012, 0.002, 12_000.0, 2.5),
        Impulse::Room => (1.4, 0.9, 0.025, 0.005, 10_000.0, 3.0),
        Impulse::Plate => (2.6, 1.9, 0.0, 0.0005, 16_000.0, 1.5),
        Impulse::Hall => (4.5, 3.0, 0.045, 0.03, 8000.0, 3.5),
        Impulse::Spring => (2.2, 1.6, 0.0, 0.0, 5000.0, 1.0),
    };
    let len = (secs * rate) as usize;
    let decay = -6.9 / (rt60 * rate);
    std::array::from_fn(|c| {
        let mut noise = Noise(0x9E37_79B9 ^ (c as u32 + 1).wrapping_mul(0x85EB_CA6B) ^ kind as u32);
        let mut ir = vec![0.0f32; len];
        if kind == Impulse::Spring {
            let trip = (0.031 * rate) as usize;
            let chirp = (0.024 * rate) as usize;
            let mut phase = 0.0f32;
            for start in (0..len).step_by(trip.max(1)) {
                let gain = (decay * start as f32).exp();
                for k in 0..chirp.min(len - start) {
                    let t = k as f32 / chirp as f32;
                    phase += TAU * (4200.0 * (1.0 - t) + 180.0 * t) / rate;
                    ir[start + k] += gain * (1.0 - t) * phase.sin() * 0.6;
                }
                phase += 0.7 + c as f32;
            }
            for (i, v) in ir.iter_mut().enumerate() {
                *v += 0.15 * noise.next() * (decay * i as f32).exp();
            }
        } else {
            let at = (early * rate) as usize;
            for (i, v) in ir.iter_mut().enumerate() {
                let rise = if swell > 0.0 { 1.0 - (-(i as f32) / (swell * rate)).exp() } else { 1.0 };
                let late = if i >= at { 1.0 } else { 0.0 };
                *v = noise.next() * (decay * i as f32).exp() * rise * late;
            }
            for k in 0..8usize {
                let t = (early * rate * (0.2 + 0.1 * k as f32 + 0.05 * noise.next())) as usize;
                if t < len {
                    ir[t] += 0.6 * 0.8f32.powi(k as i32) * if (k + c) % 2 == 0 { 1.0 } else { -1.0 };
                }
            }
        }
        ir[0] += if kind == Impulse::Plate { 0.0 } else { 0.4 };
        darken(&mut ir, top, octaves, rate);
        ir
    })
}

/// `x` moved to minimum phase: the same magnitude, its energy as early as it can be.
fn min_phase(x: &[f32]) -> Vec<f32> {
    let n = (2 * x.len()).next_power_of_two().max(64);
    let mut planner = FftPlanner::<f32>::new();
    let (fwd, inv) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let mut buf: Vec<C> = x.iter().map(|v| C::new(*v, 0.0)).chain(std::iter::repeat(C::default())).take(n).collect();
    fwd.process(&mut buf);
    for v in buf.iter_mut() {
        *v = C::new(v.norm().max(1e-9).ln(), 0.0);
    }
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
    buf.iter().take(x.len()).map(|v| v.re * scale).collect()
}

/// `ir` reshaped by `c`'s size, phase, tone, attack, decay and damping.
pub fn shape(c: &Convolution, ir: [&[f32]; 2], rate: f32) -> [Vec<f32>; 2] {
    let longest = (LONGEST_SECS * rate) as usize;
    ir.map(|x| {
        let size = c.size.clamp(0.25, 4.0);
        let len = ((x.len() as f32 * size) as usize).min(longest);
        let mut y: Vec<f32> = if (size - 1.0).abs() < 1e-4 {
            x[..len.min(x.len())].to_vec()
        } else {
            (0..len)
                .map(|i| {
                    let at = i as f32 / size;
                    let k = at as usize;
                    let f = at - k as f32;
                    let a = x.get(k).copied().unwrap_or(0.0);
                    let b = x.get(k + 1).copied().unwrap_or(0.0);
                    (a + (b - a) * f) / size.sqrt()
                })
                .collect()
        };
        if y.is_empty() {
            return y;
        }
        if c.min_phase {
            y = min_phase(&y);
        }
        if c.tone < -1e-3 {
            darken(&mut y, 20_000.0 * (c.tone * 7.0).exp2(), 0.0, rate);
        } else if c.tone > 1e-3 {
            let hz = 20.0 * (c.tone * 9.0).exp2();
            let k = 1.0 - (-TAU * hz / rate).exp();
            let mut low = 0.0;
            for v in y.iter_mut() {
                low += k * (*v - low);
                *v -= low;
            }
        }
        if c.damp > 1e-3 {
            darken(&mut y, 18_000.0, 9.0 * c.damp, rate);
        }
        let n = y.len() as f32;
        if c.attack > 1e-3 {
            let fade = (c.attack.clamp(0.0, 1.0) * n).max(1.0);
            for (i, v) in y.iter_mut().take(fade as usize).enumerate() {
                *v *= 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / fade).cos();
            }
        }
        if c.decay < 0.999 {
            let k = (1.0 / c.decay.clamp(0.05, 1.0) - 1.0) * 6.9 / n;
            let keep = ((9.2 / k) as usize).min(y.len());
            y.truncate(keep.max(1));
            for (i, v) in y.iter_mut().enumerate() {
                *v *= (-k * i as f32).exp();
            }
        }
        y
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn run(c: &Convolution, ir: [&[f32]; 2], input: &[f32]) -> Vec<f32> {
        let mut fx = ConvolutionFx::new(RATE);
        fx.set_impulse(ir, 0.0);
        fx.configure(c, RATE, 120.0);
        let mut buf = input.to_vec();
        for chunk in buf.chunks_mut(200) {
            fx.process(chunk);
        }
        buf
    }

    #[test]
    fn an_impulse_plays_back_the_response_a_block_late() {
        let mut ir = vec![0.0f32; 3000];
        ir[0] = 0.6;
        ir[2500] = 0.8;
        let mut input = vec![0.0f32; 2 * 8000];
        input[0] = 1.0;
        input[1] = 1.0;
        let c = Convolution { mix: 1.0, low_cut: 10.0, high_cut: 20_000.0, ..Convolution::default() };
        let out = run(&c, [&ir, &ir], &input);
        let at = |n: usize| out[2 * (BLOCK + n)];
        assert!((at(0) - 0.6).abs() < 0.02 && (at(2500) - 0.8).abs() < 0.02, "{} {}", at(0), at(2500));
        assert!(at(1200).abs() < 1e-3);
    }

    #[test]
    fn predelay_mix_and_width_shape_what_it_adds() {
        let ir = [1.0f32];
        let mut input = vec![0.0f32; 2 * 2000];
        input[0] = 1.0;
        let c = Convolution { mix: 0.5, predelay_ms: 10.0, low_cut: 10.0, high_cut: 20_000.0, width: 0.0, ..Convolution::default() };
        let out = run(&c, [&ir, &ir], &input);
        assert!((out[2 * BLOCK] - 0.5).abs() < 1e-4, "half the dry, a block late");
        let wet = 2 * (BLOCK + 480);
        assert!((out[wet] - 0.25).abs() < 0.02 && (out[wet + 1] - 0.25).abs() < 0.02, "the left alone made mono, 10 ms later: {} {}", out[wet], out[wet + 1]);
        let synced = Convolution { predelay_sync: true, predelay_beats: 0.25, ..c };
        assert!((synced.predelay_secs(120.0) - 0.125).abs() < 1e-6, "a sixteenth at 120");
    }

    #[test]
    fn with_no_response_it_passes_the_dry_part() {
        let input = sine(440.0, 0.5, 2000);
        let out = run(&Convolution { mix: 0.25, ..Convolution::default() }, [&[], &[]], &input);
        assert!((out[2 * 1500] - input[2 * (1500 - BLOCK)] * 0.75).abs() < 1e-5);
    }

    #[test]
    fn every_made_response_decays_and_differs_between_sides() {
        for kind in Impulse::ALL {
            let [l, r] = synthetic(kind, RATE);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{kind:?}");
            let energy = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
            let n = l.len();
            assert!(energy(&l[..n / 4]) > 20.0 * energy(&l[3 * n / 4..]), "{kind:?} decays");
            assert!(l.iter().zip(&r).any(|(a, b)| (a - b).abs() > 1e-3), "{kind:?} is stereo");
        }
    }

    #[test]
    fn shaping_stretches_fades_shortens_and_moves_energy_forward() {
        let [ir, _] = synthetic(Impulse::Hall, RATE);
        let plain = Convolution::default();
        let energy = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
        let [same, _] = shape(&plain, [&ir, &ir], RATE);
        assert_eq!(same, ir);
        let [big, _] = shape(&Convolution { size: 2.0, ..plain }, [&ir, &ir], RATE);
        assert_eq!(big.len(), (ir.len() * 2).min((LONGEST_SECS * RATE) as usize));
        let [short, _] = shape(&Convolution { decay: 0.3, ..plain }, [&ir, &ir], RATE);
        assert!(short.len() < ir.len() && energy(&short) < energy(&ir));
        let [faded, _] = shape(&Convolution { attack: 0.5, ..plain }, [&ir, &ir], RATE);
        assert!(faded[..100].iter().all(|v| v.abs() < 0.05), "starts from silence");
        let head = |x: &[f32]| energy(&x[..x.len() / 20]) / energy(x);
        let [min, _] = shape(&Convolution { min_phase: true, attack: 0.0, ..plain }, [&ir[..24_000], &ir[..24_000]], RATE);
        assert!(head(&min) >= head(&ir[..24_000]) * 0.99, "{} {}", head(&min), head(&ir[..24_000]));
        let [dark, _] = shape(&Convolution { tone: -1.0, ..plain }, [&ir, &ir], RATE);
        let diff = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / energy(x);
        assert!(diff(&dark) < diff(&ir) * 0.5, "darker has less high end");
    }
}
