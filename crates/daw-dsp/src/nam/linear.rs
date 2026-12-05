use super::NamError;
use super::conv::Conv;
use crate::fir::{BLOCK, Convolver, Kernel};

/// Responses up to this long are convolved directly; longer ones convolve their first
/// `BLOCK` taps directly and the rest by FFT, which keeps it free of latency.
const DIRECT: usize = 1024;

#[derive(Clone)]
struct Tail {
    conv: Convolver,
    kernel: Kernel,
    out: Vec<[f32; 2]>,
    input: usize,
    output: usize,
}

/// An impulse response per channel, or one shared by every channel, plus a bias.
#[derive(Clone)]
pub struct Linear {
    pub inputs: usize,
    pub outputs: usize,
    rf: usize,
    head: Conv,
    bias: Box<[f32]>,
    tails: Vec<Tail>,
    m: usize,
}

impl Linear {
    pub fn new(inputs: usize, outputs: usize, rf: usize, bias: bool, weights: &[f32]) -> Result<Linear, NamError> {
        if inputs != outputs && inputs != 1 && outputs != 1 {
            return Err(NamError::new("Linear needs equal channel counts or one input or output channel"));
        }
        if rf == 0 {
            return Err(NamError::new("Linear needs a receptive field"));
        }
        let shared = inputs == outputs;
        let kernels = if shared { 1 } else { inputs.max(outputs) };
        let biases = if shared { 1 } else { outputs };
        if weights.len() != rf * kernels + if bias { biases } else { 0 } {
            return Err(NamError::new("Linear parameter count doesn't match its responses and biases"));
        }
        let taps = if rf <= DIRECT { rf } else { BLOCK };
        let mut head = if shared { Conv::new(inputs, outputs, taps, 1, inputs, false)? } else { Conv::new(inputs, outputs, taps, 1, 1, false)? };
        let paths = inputs.max(outputs);
        let mut tails = Vec::new();
        for p in 0..paths {
            let ir = &weights[if shared { 0 } else { p * rf }..][..rf];
            let (o, i) = if shared || inputs == 1 { (p, 0) } else { (0, p) };
            for k in 0..taps {
                head.set(o, i, k, ir[taps - 1 - k]);
            }
            if rf > taps {
                let tail = &ir[taps..];
                let parts = tail.len().div_ceil(BLOCK);
                tails.push(Tail { conv: Convolver::new(parts), kernel: Kernel::from_taps(tail, parts), out: vec![[0.0; 2]; BLOCK], input: if inputs == 1 { 0 } else { p }, output: if outputs == 1 { 0 } else { p } });
            }
        }
        let bias = (0..outputs).map(|o| if bias { weights[rf * kernels + if biases == 1 { 0 } else { o }] } else { 0.0 }).collect();
        Ok(Linear { inputs, outputs, rf, head, bias, tails, m: 0 })
    }

    pub fn prewarm_samples(&self) -> usize {
        self.rf
    }

    pub fn prepare(&mut self, m: usize) {
        self.m = m;
        self.head.prepare(m);
    }

    pub fn clear(&mut self) {
        self.head.clear();
        for t in &mut self.tails {
            t.conv.clear();
            t.out.fill([0.0; 2]);
        }
    }

    pub fn process(&mut self, x: &[f32], xs: usize, y: &mut [f32], ys: usize, n: usize) {
        self.head.process(x, xs, n);
        for (o, b) in self.bias.iter().enumerate() {
            for (d, s) in y[o * ys..][..n].iter_mut().zip(&self.head.out[o * self.m..][..n]) {
                *d = b + s;
            }
        }
        for t in &mut self.tails {
            for f in 0..n {
                let wet = t.out[t.conv.fill()][0];
                if t.conv.push([x[t.input * xs + f], 0.0]) {
                    t.conv.mono(&t.kernel, &mut t.out);
                }
                y[t.output * ys + f] += wet;
            }
        }
    }
}
