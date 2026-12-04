//! Convolution: the sound through an impulse response, partitioned into FFT blocks so any
//! length costs the same each block. The dry sound waits a block to meet it.

use crate::biquad::{Biquad, Shape};
use crate::detect::Lookahead;
use crate::fir::{BLOCK, Convolver, Kernel};
use daw_core::fx::Convolution;
use std::f32::consts::FRAC_1_SQRT_2;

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

    /// Play through `ir`, each channel's taps, scaled so its energy is one.
    pub fn set_impulse(&mut self, ir: [&[f32]; 2]) {
        let energy = ir.iter().map(|c| c.iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
        if energy <= 1e-12 {
            self.response = None;
            return;
        }
        let scale = energy.sqrt().recip();
        let taps = ir.map(|c| c.iter().map(|v| v * scale).collect::<Vec<_>>());
        let parts = taps[0].len().max(taps[1].len()).div_ceil(BLOCK).max(1);
        self.response = Some(Box::new(Response { conv: Convolver::new(parts), left: Kernel::from_taps(&taps[0], parts), right: Kernel::from_taps(&taps[1], parts), out: vec![[0.0; 2]; BLOCK] }));
    }

    pub fn latency(&self) -> usize {
        BLOCK
    }

    pub fn configure(&mut self, c: &Convolution, rate: f32) {
        self.predelay.set_len((c.predelay_ms.clamp(0.0, 500.0) * 0.001 * rate) as usize);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn run(c: &Convolution, ir: [&[f32]; 2], input: &[f32]) -> Vec<f32> {
        let mut fx = ConvolutionFx::new(RATE);
        fx.set_impulse(ir);
        fx.configure(c, RATE);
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
    }

    #[test]
    fn with_no_response_it_passes_the_dry_part() {
        let input = sine(440.0, 0.5, 2000);
        let out = run(&Convolution { mix: 0.25, ..Convolution::default() }, [&[], &[]], &input);
        assert!((out[2 * 1500] - input[2 * (1500 - BLOCK)] * 0.75).abs() < 1e-5);
    }
}
