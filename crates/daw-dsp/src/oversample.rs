//! Oversampling by powers of two through a cascade of half band filters, each doubling or
//! halving the rate. Half of a half band filter's taps are zero, so each stage costs about half
//! its length per sample.

/// Taps of each stage from the outside in: the first sees the most of the spectrum, so it is
/// the steepest.
const STAGES: [(usize, f32); 5] = [(63, 9.0), (31, 8.0), (19, 7.0), (19, 7.0), (19, 7.0)];

fn bessel_i0(x: f32) -> f32 {
    let (mut sum, mut term) = (1.0f32, 1.0f32);
    for k in 1..30 {
        term *= (x / (2.0 * k as f32)).powi(2);
        sum += term;
    }
    sum
}

/// The nonzero taps off the centre of a half band low pass of `n` taps, `n` being 3 more than a
/// multiple of 4, scaled so they sum to a half.
fn half_band(n: usize, beta: f32) -> Vec<f32> {
    let c = (n - 1) / 2;
    let mut taps: Vec<f32> = (0..n)
        .step_by(2)
        .map(|i| {
            let d = i as f32 - c as f32;
            let sinc = (std::f32::consts::FRAC_PI_2 * d).sin() / (std::f32::consts::PI * d);
            let r = 2.0 * i as f32 / (n - 1) as f32 - 1.0;
            sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
        })
        .collect();
    let sum: f32 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t *= 0.5 / sum);
    taps.reverse();
    taps
}

/// A history of stereo frames, written twice so the latest `len` read as one slice.
struct Line {
    buf: Vec<[f32; 2]>,
    at: usize,
    len: usize,
}

impl Line {
    fn new(len: usize) -> Line {
        Line { buf: vec![[0.0; 2]; 2 * len], at: 0, len }
    }

    /// Add a frame; the slice runs oldest to newest.
    #[inline]
    fn push(&mut self, x: [f32; 2]) -> &[[f32; 2]] {
        self.buf[self.at] = x;
        self.buf[self.at + self.len] = x;
        self.at = if self.at + 1 == self.len { 0 } else { self.at + 1 };
        &self.buf[self.at..self.at + self.len]
    }
}

#[inline]
fn dot(taps: &[f32], line: &[[f32; 2]]) -> [f32; 2] {
    let mut out = [0.0f32; 2];
    for (t, x) in taps.iter().zip(line) {
        out[0] += t * x[0];
        out[1] += t * x[1];
    }
    out
}

struct Stage {
    /// The even taps, oldest first.
    taps: Vec<f32>,
    /// How far back the centre tap reads, in input frames.
    centre: usize,
    up: Line,
    down: Line,
    odd: Line,
}

impl Stage {
    fn new(n: usize, beta: f32) -> Stage {
        let taps = half_band(n, beta);
        let len = taps.len();
        let centre = (n - 3) / 4;
        Stage { taps, centre, up: Line::new(len), down: Line::new(len), odd: Line::new(centre + 2) }
    }

    /// The delay of going up and back down, in frames at the stage's lower rate.
    fn latency(&self) -> usize {
        2 * self.centre + 1
    }

    #[inline]
    fn up(&mut self, x: [f32; 2]) -> [[f32; 2]; 2] {
        let len = self.taps.len();
        let line = self.up.push(x);
        let a = dot(&self.taps, line);
        let b = line[len - 1 - self.centre];
        [[2.0 * a[0], 2.0 * a[1]], b]
    }

    #[inline]
    fn down(&mut self, even: [f32; 2], odd: [f32; 2]) -> [f32; 2] {
        let a = dot(&self.taps, self.down.push(even));
        let late = self.odd.push(odd)[0];
        [a[0] + 0.5 * late[0], a[1] + 0.5 * late[1]]
    }
}

pub struct Oversampler {
    stages: Vec<Stage>,
    buf: Vec<[f32; 2]>,
    spare: Vec<[f32; 2]>,
    /// A delay at the higher rate that rounds the whole delay up to whole frames.
    pad: Option<Line>,
    latency: usize,
}

impl Oversampler {
    /// Up and down by `factor`, a power of two up to 32.
    pub fn new(factor: usize) -> Oversampler {
        let n = (factor.trailing_zeros() as usize).min(STAGES.len());
        let stages: Vec<Stage> = STAGES[..n].iter().map(|&(t, b)| Stage::new(t, b)).collect();
        let raw: usize = stages.iter().enumerate().map(|(k, s)| s.latency() << (n - k)).sum();
        let factor = 1 << n;
        let pad = (factor - raw % factor) % factor;
        Oversampler { stages, buf: vec![[0.0; 2]; factor], spare: vec![[0.0; 2]; factor], pad: (pad > 0).then(|| Line::new(pad + 1)), latency: (raw + pad) / factor }
    }

    pub fn factor(&self) -> usize {
        self.buf.len()
    }

    /// The delay of going up and back down, in frames at the lower rate.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// One frame raised to `factor` frames at the higher rate, to work on and hand to `down`.
    pub fn up(&mut self, x: [f32; 2]) -> &mut [[f32; 2]] {
        self.buf[0] = x;
        let mut len = 1;
        for stage in &mut self.stages {
            for j in 0..len {
                let [a, b] = stage.up(self.buf[j]);
                self.spare[2 * j] = a;
                self.spare[2 * j + 1] = b;
            }
            len *= 2;
            self.buf[..len].copy_from_slice(&self.spare[..len]);
        }
        &mut self.buf
    }

    /// The frames `up` gave, worked on, brought back down to one.
    pub fn down(&mut self) -> [f32; 2] {
        if let Some(pad) = self.pad.as_mut() {
            for f in self.buf.iter_mut() {
                *f = pad.push(*f)[0];
            }
        }
        let mut len = self.buf.len();
        for stage in self.stages.iter_mut().rev() {
            len /= 2;
            for j in 0..len {
                self.buf[j] = stage.down(self.buf[2 * j], self.buf[2 * j + 1]);
            }
        }
        self.buf[0]
    }
}

/// Applies a gain that moves each frame to part of the sound at a higher rate, so a fast
/// gain change doesn't fold back, and brings the rest along with the same delay.
pub struct GainStage {
    gained: Oversampler,
    other: Oversampler,
    last: [f32; 2],
}

impl GainStage {
    pub fn new(factor: usize) -> GainStage {
        GainStage { gained: Oversampler::new(factor), other: Oversampler::new(factor), last: [1.0; 2] }
    }

    pub fn factor(&self) -> usize {
        self.gained.factor()
    }

    pub fn latency(&self) -> usize {
        self.gained.latency()
    }

    /// `gained` times `g`, plus `other`, the gain sliding from the last frame's to `g`.
    #[inline]
    pub fn run(&mut self, gained: [f32; 2], other: [f32; 2], g: [f32; 2]) -> [f32; 2] {
        let n = self.gained.factor() as f32;
        let last = self.last;
        for (j, f) in self.gained.up(gained).iter_mut().enumerate() {
            let t = (j + 1) as f32 / n;
            for c in 0..2 {
                f[c] *= last[c] + (g[c] - last[c]) * t;
            }
        }
        self.other.up(other);
        self.last = g;
        let (a, b) = (self.gained.down(), self.other.down());
        [a[0] + b[0], a[1] + b[1]]
    }

    /// Keep a stage at `o`'s factor, making or dropping it as it changes.
    pub fn follow(stage: &mut Option<Box<GainStage>>, o: daw_core::fx::Oversampling) {
        let factor = o.factor();
        if stage.as_ref().map_or(1, |s| s.factor()) != factor {
            *stage = (factor > 1).then(|| Box::new(GainStage::new(factor)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn through(factor: usize, input: &[f32]) -> Vec<f32> {
        let mut os = Oversampler::new(factor);
        input
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|f| {
                os.up(*f);
                os.down()
            })
            .collect()
    }

    #[test]
    fn up_and_down_is_a_whole_delay_that_keeps_the_band() {
        for factor in [2, 4, 8, 32] {
            let delay = Oversampler::new(factor).latency();
            let mut input = vec![0.0f32; 2 * 512];
            input[2 * 10] = 1.0;
            let out = through(factor, &input);
            let peak_at = out.iter().step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            assert_eq!(peak_at, 10 + delay, "{factor}x");
            for freq in [100.0, 5000.0, 18_000.0] {
                let out = through(factor, &sine(freq, 0.5, 24_000));
                let change = to_db(rms(&out[24_000..]) / rms(&sine(freq, 0.5, 12_000)));
                assert!(change.abs() < 0.1, "{factor}x at {freq} Hz: {change}");
            }
        }
    }
}

