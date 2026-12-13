//! FFT convolution for long filters. The input's spectrum is kept for each partition of the
//! filter, so a filter of any length costs the same every block. Stereo rides in one complex
//! FFT, left in the real part and right in the imaginary. Kernels are designed from a wanted
//! frequency response and swapped with a crossfade.

use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Frames per block, which delays the output by as much.
pub const BLOCK: usize = 256;
const SIZE: usize = 2 * BLOCK;

/// A filter's spectrum, one slice per partition of `BLOCK` taps.
#[derive(Clone)]
pub struct Kernel(Vec<C>);

impl Kernel {
    pub fn new(parts: usize) -> Kernel {
        Kernel(vec![C::default(); parts * SIZE])
    }

    /// The filter whose taps are `taps`, in `parts` partitions.
    pub fn from_taps(taps: &[f32], parts: usize) -> Kernel {
        let fft = FftPlanner::new().plan_fft_forward(SIZE);
        let mut k = Kernel::new(parts);
        for (p, chunk) in taps.chunks(BLOCK).take(parts).enumerate() {
            let slot = &mut k.0[p * SIZE..][..SIZE];
            for (s, t) in slot.iter_mut().zip(chunk) {
                *s = C::new(*t, 0.0);
            }
            fft.process(slot);
        }
        k
    }

    fn part(&self, p: usize) -> &[C] {
        &self.0[p * SIZE..][..SIZE]
    }
}

#[derive(Clone)]
pub struct Convolver {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    scratch: Vec<C>,
    parts: usize,
    /// A ring of the latest blocks' spectra, newest at `head`.
    spectra: Vec<C>,
    head: usize,
    /// The last block then the one filling.
    time: Vec<C>,
    fill: usize,
    acc: Vec<C>,
}

impl Convolver {
    pub fn new(parts: usize) -> Convolver {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(SIZE);
        let ifft = planner.plan_fft_inverse(SIZE);
        let scratch = vec![C::default(); fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len())];
        Convolver { fft, ifft, scratch, parts, spectra: vec![C::default(); parts * SIZE], head: 0, time: vec![C::default(); SIZE], fill: 0, acc: vec![C::default(); SIZE] }
    }

    /// Forget everything heard.
    pub fn clear(&mut self) {
        self.spectra.fill(C::default());
        self.time.fill(C::default());
        self.head = 0;
        self.fill = 0;
    }

    /// Where in the block the next frame goes: the output frame at this index plays now.
    pub fn fill(&self) -> usize {
        self.fill
    }

    /// Take a frame. True when it completes a block, whose spectrum is then ready to apply.
    #[inline]
    pub fn push(&mut self, f: [f32; 2]) -> bool {
        self.time[BLOCK + self.fill] = C::new(f[0], f[1]);
        self.fill += 1;
        if self.fill < BLOCK {
            return false;
        }
        self.fill = 0;
        self.head = (self.head + self.parts - 1) % self.parts;
        let slot = &mut self.spectra[self.head * SIZE..][..SIZE];
        slot.copy_from_slice(&self.time);
        self.fft.process_with_scratch(slot, &mut self.scratch);
        self.time.copy_within(BLOCK.., 0);
        true
    }

    /// The same filter on both channels, into a block of output frames.
    pub fn mono(&mut self, k: &Kernel, out: &mut [[f32; 2]]) {
        self.acc.fill(C::default());
        for p in 0..self.parts {
            let s = (self.head + p) % self.parts;
            let x = &self.spectra[s * SIZE..][..SIZE];
            for ((a, x), h) in self.acc.iter_mut().zip(x).zip(k.part(p)) {
                *a += x * h;
            }
        }
        self.finish(out);
    }

    /// A filter for each channel.
    pub fn stereo(&mut self, l: &Kernel, r: &Kernel, out: &mut [[f32; 2]]) {
        self.acc.fill(C::default());
        for p in 0..self.parts {
            let s = (self.head + p) % self.parts;
            let x = &self.spectra[s * SIZE..][..SIZE];
            let (hl, hr) = (l.part(p), r.part(p));
            for i in 0..SIZE {
                let (xl, xr) = unpack(x, i);
                self.acc[i] += xl * hl[i] + C::i() * (xr * hr[i]);
            }
        }
        self.finish(out);
    }

    /// Each output channel filtered from both inputs: left from left, left from right, right
    /// from left and right from right.
    pub fn matrix(&mut self, k: [&Kernel; 4], out: &mut [[f32; 2]]) {
        self.acc.fill(C::default());
        for p in 0..self.parts {
            let s = (self.head + p) % self.parts;
            let x = &self.spectra[s * SIZE..][..SIZE];
            let [ll, lr, rl, rr] = k.map(|k| k.part(p));
            for i in 0..SIZE {
                let (xl, xr) = unpack(x, i);
                self.acc[i] += xl * ll[i] + xr * lr[i] + C::i() * (xl * rl[i] + xr * rr[i]);
            }
        }
        self.finish(out);
    }

    fn finish(&mut self, out: &mut [[f32; 2]]) {
        self.ifft.process_with_scratch(&mut self.acc, &mut self.scratch);
        let scale = 1.0 / SIZE as f32;
        for (o, a) in out.iter_mut().zip(&self.acc[BLOCK..]) {
            *o = [a.re * scale, a.im * scale];
        }
    }
}

/// The left and right spectra at bin `i` of a packed stereo spectrum.
#[inline]
fn unpack(x: &[C], i: usize) -> (C, C) {
    let m = x[(SIZE - i) & (SIZE - 1)].conj();
    ((x[i] + m) * 0.5, (x[i] - m) * C::new(0.0, -0.5))
}

/// Designs kernels of a fixed length from frequency responses.
pub struct Designer {
    len: usize,
    delay: usize,
    ifft: Arc<dyn Fft<f32>>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<C>,
    part: Vec<C>,
    scratch: Vec<C>,
    window: Vec<f32>,
}

impl Designer {
    /// Kernels of `len` taps, a multiple of [`BLOCK`], whose response is centered `delay` taps in.
    pub fn new(len: usize, delay: usize) -> Designer {
        let mut planner = FftPlanner::new();
        let ifft = planner.plan_fft_inverse(len);
        let fft = planner.plan_fft_forward(SIZE);
        let scratch = vec![C::default(); ifft.get_inplace_scratch_len().max(fft.get_inplace_scratch_len())];
        let pi = std::f32::consts::PI;
        let (rise, fall) = ((delay / 2).max(1), ((len - delay) / 2).max(1));
        let window = (0..len)
            .map(|n| {
                if n < rise {
                    0.5 - 0.5 * (pi * n as f32 / rise as f32).cos()
                } else if n >= len - fall {
                    0.5 + 0.5 * (pi * (n - (len - fall)) as f32 / fall as f32).cos()
                } else {
                    1.0
                }
            })
            .collect();
        Designer { len, delay, ifft, fft, buf: vec![C::default(); len], part: vec![C::default(); SIZE], scratch, window }
    }

    pub fn parts(&self) -> usize {
        self.len / BLOCK
    }

    /// How many bins a response has: from 0 Hz to half the rate, `len / 2 + 1`.
    pub fn bins(&self) -> usize {
        self.len / 2 + 1
    }

    /// The frequency of bin `i`.
    pub fn freq(&self, i: usize, rate: f32) -> f32 {
        i as f32 * rate / self.len as f32
    }

    /// The taps' delay, in frames.
    pub fn delay(&self) -> usize {
        self.delay
    }

    /// Fill `k` with the filter whose response at each bin is `response`, delayed.
    pub fn design(&mut self, response: &[C], k: &mut Kernel) {
        let (len, half) = (self.len, self.len / 2);
        let turn = -std::f32::consts::TAU * self.delay as f32 / len as f32;
        for (i, r) in response.iter().enumerate().take(half + 1) {
            self.buf[i] = r * C::from_polar(1.0, turn * i as f32);
        }
        self.buf[0].im = 0.0;
        self.buf[half].im = 0.0;
        for i in 1..half {
            self.buf[len - i] = self.buf[i].conj();
        }
        self.ifft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let scale = 1.0 / len as f32;
        for p in 0..len / BLOCK {
            for (j, slot) in self.part.iter_mut().enumerate() {
                *slot = if j < BLOCK {
                    let n = p * BLOCK + j;
                    C::new(self.buf[n].re * scale * self.window[n], 0.0)
                } else {
                    C::default()
                };
            }
            self.fft.process_with_scratch(&mut self.part, &mut self.scratch);
            k.0[p * SIZE..][..SIZE].copy_from_slice(&self.part);
        }
    }
}

/// Two sets of kernels, the one playing and the next, so a change crossfades over a block.
pub struct Morph<T> {
    sets: [T; 2],
    cur: usize,
    pending: bool,
}

impl<T> Morph<T> {
    pub fn new(a: T, b: T) -> Morph<T> {
        Morph { sets: [a, b], cur: 0, pending: false }
    }

    /// The set to write new kernels into; it takes over at the next block.
    pub fn next(&mut self) -> &mut T {
        self.pending = true;
        &mut self.sets[1 - self.cur]
    }

    /// At a block: the set playing, and the one taking over from it if one is waiting.
    pub fn step(&mut self) -> (&T, Option<&T>) {
        if self.pending {
            self.pending = false;
            let old = self.cur;
            self.cur = 1 - old;
            (&self.sets[old], Some(&self.sets[self.cur]))
        } else {
            (&self.sets[self.cur], None)
        }
    }
}

/// Blend `from` into `into` over the block, ending on `into`.
pub fn crossfade(from: &[[f32; 2]], into: &mut [[f32; 2]]) {
    let n = into.len() as f32;
    for (i, (a, b)) in from.iter().zip(into.iter_mut()).enumerate() {
        let t = (i as f32 + 0.5) / n;
        *b = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    }
}

/// A sound split into up to `N` bands by linear phase filters designed together, and the dry
/// sound held back to meet them.
pub(crate) struct Bands<const N: usize> {
    conv: Convolver,
    design: Designer,
    sets: Morph<[Kernel; N]>,
    out: [Vec<[f32; 2]>; N],
    alt: Vec<[f32; 2]>,
    shape: Vec<C>,
    freqs: Vec<f32>,
    dry: crate::detect::Lookahead,
}

impl<const N: usize> Bands<N> {
    /// Filters as long as `resolution` asks, with the dry held back `extra` frames past them.
    pub fn new(resolution: daw_core::fx::Resolution, rate: f32, extra: usize) -> Self {
        let len = taps(resolution, rate);
        let design = Designer::new(len, len / 2);
        let parts = design.parts();
        let set = || std::array::from_fn(|_| Kernel::new(parts));
        let late = BLOCK + design.delay() + extra;
        let mut dry = crate::detect::Lookahead::frames(late);
        dry.set_len(late);
        Bands {
            conv: Convolver::new(parts),
            sets: Morph::new(set(), set()),
            out: std::array::from_fn(|_| vec![[0.0; 2]; BLOCK]),
            alt: vec![[0.0; 2]; BLOCK],
            shape: vec![C::default(); design.bins()],
            freqs: (0..design.bins()).map(|i| design.freq(i, rate)).collect(),
            dry,
            design,
        }
    }

    pub fn latency(&self) -> usize {
        BLOCK + self.design.delay()
    }

    /// Design the first `n` bands, `gain(band, freq)` giving each band's share of a frequency.
    /// They take over with a crossfade at the next block.
    pub fn design(&mut self, n: usize, mut gain: impl FnMut(usize, f32) -> f32) {
        let kernels = self.sets.next();
        for (j, kernel) in kernels.iter_mut().enumerate().take(n) {
            for (s, &f) in self.shape.iter_mut().zip(&self.freqs) {
                *s = C::new(gain(j, f), 0.0);
            }
            self.design.design(&self.shape, kernel);
        }
    }

    /// Take in a frame; hand back the dry sound held back, and the first `n` bands' parts in
    /// `parts`.
    #[inline]
    pub fn split(&mut self, x: [f32; 2], n: usize, parts: &mut [[f32; 2]]) -> [f32; 2] {
        let at = self.conv.fill();
        for (j, part) in parts.iter_mut().enumerate().take(n) {
            *part = self.out[j][at];
        }
        let dry = self.dry.push(x);
        if self.conv.push(x) {
            let (cur, next) = self.sets.step();
            for j in 0..n {
                match next {
                    Some(next) => {
                        self.conv.mono(&cur[j], &mut self.alt);
                        self.conv.mono(&next[j], &mut self.out[j]);
                        crossfade(&self.alt, &mut self.out[j]);
                    }
                    None => self.conv.mono(&cur[j], &mut self.out[j]),
                }
            }
        }
        dry
    }
}

/// The kernel length for a resolution at a sample rate, longer at higher rates so the low end
/// stays as fine.
pub fn taps(resolution: daw_core::fx::Resolution, rate: f32) -> usize {
    let scale = ((rate / 48_000.0).round() as usize).max(1).next_power_of_two();
    (2048 << resolution as usize) * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(conv: &mut Convolver, input: &[[f32; 2]], mut apply: impl FnMut(&mut Convolver, &mut [[f32; 2]])) -> Vec<[f32; 2]> {
        let mut block = vec![[0.0f32; 2]; BLOCK];
        input
            .iter()
            .map(|&f| {
                let out = block[conv.fill()];
                if conv.push(f) {
                    apply(conv, &mut block);
                }
                out
            })
            .collect()
    }

    #[test]
    fn a_flat_response_is_a_pure_delay_on_each_channel() {
        let mut d = Designer::new(1024, 300);
        let mut k = Kernel::new(d.parts());
        d.design(&vec![C::new(1.0, 0.0); d.bins()], &mut k);
        let mut conv = Convolver::new(d.parts());
        let mut input = vec![[0.0f32; 2]; 4096];
        input[10] = [1.0, -0.5];
        let out = run(&mut conv, &input, |c, b| c.mono(&k, b));
        let at = 10 + BLOCK + 300;
        assert!((out[at][0] - 1.0).abs() < 1e-3 && (out[at][1] + 0.5).abs() < 1e-3, "{:?}", out[at]);
        assert!(out.iter().enumerate().filter(|(i, _)| *i != at).all(|(_, f)| f[0].abs() < 1e-3 && f[1].abs() < 1e-3));
    }

    #[test]
    fn stereo_and_matrix_kernels_keep_the_channels_apart() {
        let mut d = Designer::new(512, 256);
        let parts = d.parts();
        let [mut one, mut half, mut zero] = [Kernel::new(parts), Kernel::new(parts), Kernel::new(parts)];
        d.design(&vec![C::new(1.0, 0.0); d.bins()], &mut one);
        d.design(&vec![C::new(0.5, 0.0); d.bins()], &mut half);
        d.design(&vec![C::default(); d.bins()], &mut zero);
        let mut input = vec![[0.0f32; 2]; 2048];
        input[0] = [1.0, 1.0];
        let at = BLOCK + 256;
        let out = run(&mut Convolver::new(parts), &input, |c, b| c.stereo(&one, &half, b));
        assert!((out[at][0] - 1.0).abs() < 1e-3 && (out[at][1] - 0.5).abs() < 1e-3);
        input[0] = [1.0, 0.0];
        let swap = run(&mut Convolver::new(parts), &input, |c, b| c.matrix([&zero, &zero, &one, &zero], b));
        assert!(swap[at][0].abs() < 1e-3 && (swap[at][1] - 1.0).abs() < 1e-3, "left moves to the right: {:?}", swap[at]);
    }
}
