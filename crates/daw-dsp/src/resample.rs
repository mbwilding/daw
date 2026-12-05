//! Streaming sample rate conversion by windowed sinc, for running something made at one rate
//! (a neural capture) inside a project at another. Built off the audio thread; running it
//! never allocates.

use std::collections::VecDeque;

const PHASES: usize = 256;
const CROSSINGS: f64 = 12.0;
const BETA: f64 = 8.0;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

/// One direction of a conversion: input samples in, output samples out at `step` input
/// samples per output sample.
#[derive(Clone)]
pub struct Stage {
    step: f64,
    pos: f64,
    half: usize,
    table: Box<[f32]>,
    buf: Box<[f32]>,
    len: usize,
}

impl Stage {
    /// A stage taking up to `max_in` samples at a time.
    pub fn new(step: f64, max_in: usize) -> Stage {
        let fc = 0.5 * (1.0 / step).min(1.0) * 0.92;
        let half = (CROSSINGS / (2.0 * fc)).ceil() as usize;
        let taps = 2 * half;
        let norm = bessel_i0(BETA);
        let mut table = vec![0.0f32; (PHASES + 1) * taps];
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * taps..(p + 1) * taps];
            let mut sum = 0.0;
            for (j, c) in row.iter_mut().enumerate() {
                let d = frac + half as f64 - 1.0 - j as f64;
                let x = 2.0 * fc * d;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let w = (d / half as f64).clamp(-1.0, 1.0);
                let v = sinc * bessel_i0(BETA * (1.0 - w * w).max(0.0).sqrt()) / norm;
                *c = v as f32;
                sum += v;
            }
            for c in row.iter_mut() {
                *c = (*c as f64 / sum) as f32;
            }
        }
        Stage { step, pos: half as f64, half, table: table.into(), buf: vec![0.0; max_in + 2 * half + 4].into(), len: half }
    }

    /// How many input samples it holds back before its output catches up.
    pub fn latency(&self) -> usize {
        self.half
    }

    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.len = self.half;
        self.pos = self.half as f64;
    }

    /// Take `input` and write what it makes into `out`, returning how many it wrote.
    pub fn run(&mut self, input: &[f32], out: &mut [f32]) -> usize {
        let room = self.buf.len() - self.len;
        let input = &input[..input.len().min(room)];
        self.buf[self.len..self.len + input.len()].copy_from_slice(input);
        self.len += input.len();
        let taps = 2 * self.half;
        let mut made = 0;
        while made < out.len() {
            let whole = self.pos as usize;
            if whole + self.half >= self.len {
                break;
            }
            let frac = (self.pos - whole as f64) * PHASES as f64;
            let p = (frac as usize).min(PHASES - 1);
            let t = (frac - p as f64) as f32;
            let (a, b) = (&self.table[p * taps..(p + 1) * taps], &self.table[(p + 1) * taps..(p + 2) * taps]);
            let x = &self.buf[whole + 1 - self.half..whole + 1 + self.half];
            let mut y = 0.0;
            for ((x, a), b) in x.iter().zip(a).zip(b) {
                y += x * (a + (b - a) * t);
            }
            out[made] = y;
            made += 1;
            self.pos += self.step;
        }
        let drop = (self.pos as usize + 1).saturating_sub(self.half).min(self.len);
        self.buf.copy_within(drop..self.len, 0);
        self.len -= drop;
        self.pos -= drop as f64;
        made
    }
}

/// Run something at `inner` Hz from a stream at `outer` Hz: down to its rate, through it, and
/// back, keeping the stream's sample count.
#[derive(Clone)]
pub struct Bridge {
    up: Stage,
    down: Stage,
    inner: Box<[f32]>,
    back: Box<[f32]>,
    fifo: VecDeque<f32>,
    lead: usize,
}

impl Bridge {
    /// A bridge taking up to `max` outer samples at a time.
    pub fn new(outer: f64, inner: f64, max: usize) -> Bridge {
        let ratio = inner / outer;
        let most_inner = (max as f64 * ratio).ceil() as usize + 4;
        let up = Stage::new(outer / inner, max);
        let down = Stage::new(inner / outer, most_inner);
        let lead = (up.latency() as f64 + down.latency() as f64 / ratio).ceil() as usize + 3;
        let mut fifo = VecDeque::with_capacity(4 * max + 64);
        fifo.extend(std::iter::repeat_n(0.0, lead));
        Bridge { up, down, inner: vec![0.0; most_inner].into(), back: vec![0.0; max + 8].into(), fifo, lead }
    }

    /// The most inner samples one call hands `f`.
    pub fn most_inner(&self) -> usize {
        self.inner.len()
    }

    /// How far the output lags the input, in outer samples.
    pub fn latency(&self) -> usize {
        self.lead
    }

    pub fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
        self.fifo.clear();
        self.fifo.extend(std::iter::repeat_n(0.0, self.lead));
    }

    /// Run `io` through `f`, which works in place on the inner rate's samples.
    pub fn run(&mut self, io: &mut [f32], f: impl FnOnce(&mut [f32])) {
        let k = self.up.run(io, &mut self.inner);
        f(&mut self.inner[..k]);
        let j = self.down.run(&self.inner[..k], &mut self.back);
        if self.fifo.len() + j <= self.fifo.capacity() {
            self.fifo.extend(&self.back[..j]);
        }
        for v in io.iter_mut() {
            *v = self.fifo.pop_front().unwrap_or(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: f64, hz: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32).collect()
    }

    #[test]
    fn a_round_trip_keeps_the_count_and_the_sound_late_by_its_latency() {
        for (outer, inner) in [(44_100.0, 48_000.0), (96_000.0, 48_000.0), (48_000.0, 44_100.0)] {
            let mut b = Bridge::new(outer, inner, 256);
            let x = sine(outer, 1000.0, 48_000);
            let mut y = x.clone();
            for c in y.chunks_mut(256) {
                b.run(c, |_| {});
            }
            let lag = b.latency();
            let err = x[..40_000].iter().zip(&y[lag..lag + 40_000]).skip(2_000).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(err < 0.02, "{outer} via {inner}: off by {err} at lag {lag}");
        }
    }
}
