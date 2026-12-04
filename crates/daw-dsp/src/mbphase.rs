//! The multiband's dynamic and linear phase paths. Each band is taken out of the sound on its
//! own and only its change, the gain less one times the band, is added back, so bands at rest
//! leave the sound untouched. Dynamic phase takes the bands out with filters, linear phase with
//! FFT convolution whose band shapes add up to exactly one.

use crate::biquad::{Biquad, Shape};
use crate::detect::{Lookahead, split};
use crate::fir::{self, BLOCK, Convolver, Designer, Kernel, Morph};
use crate::multiband::Band;
use daw_core::fx::{MB_BANDS, MbPhase, Multiband};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::FRAC_1_SQRT_2;

/// One band's region as a high pass at its low edge and a low pass at its high edge, each a
/// fourth order Linkwitz–Riley.
#[derive(Clone, Copy, Default)]
struct Split([Biquad; 4]);

impl Split {
    fn set(&mut self, lo: f32, hi: f32, rate: f32) {
        for (i, b) in self.0.iter_mut().enumerate() {
            let (shape, f, on) = if i < 2 { (Shape::HighPass, lo, lo > 15.0) } else { (Shape::LowPass, hi, hi < 20_000.0 && hi < rate * 0.45) };
            if on {
                b.set(shape, f, FRAC_1_SQRT_2, 0.0, rate);
            } else {
                *b = Biquad::default();
            }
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

/// How much of the sound at `f` belongs to a band from `lo` to `hi`: an eighth order
/// Linkwitz–Riley magnitude at each edge, so neighbours and the gaps add up to one.
fn share(f: f32, lo: f32, hi: f32, rate: f32) -> f32 {
    let high = if lo > 15.0 { 1.0 - 1.0 / (1.0 + (f / lo).powi(8)) } else { 1.0 };
    let low = if hi < 20_000.0 && hi < rate * 0.45 { 1.0 / (1.0 + (f / hi).powi(8)) } else { 1.0 };
    high * low
}

struct Linear {
    conv: Convolver,
    design: Designer,
    sets: Morph<[Kernel; MB_BANDS]>,
    out: [Vec<[f32; 2]>; MB_BANDS],
    alt: Vec<[f32; 2]>,
    shape: Vec<C>,
    freqs: Vec<f32>,
    dry: Lookahead,
    key: Lookahead,
}

impl Linear {
    fn latency(&self) -> usize {
        BLOCK + self.design.delay()
    }
}

pub(crate) struct Parallel {
    linear: Option<Box<Linear>>,
    filters: [Split; MB_BANDS],
    keys: [Split; MB_BANDS],
    /// The dry sound then each band, delayed by the look-ahead.
    look: Vec<Lookahead>,
    /// The regions in play, low to high: the band each belongs to and its edges.
    spans: [(usize, f32, f32); MB_BANDS],
    count: usize,
}

impl Parallel {
    pub fn new(m: &Multiband, rate: f32) -> Parallel {
        let mut linear = (m.phase == MbPhase::Linear).then(|| {
            let len = fir::taps(m.resolution, rate);
            let design = Designer::new(len, len / 2);
            let parts = design.parts();
            let latency = BLOCK + design.delay();
            let set = || std::array::from_fn(|_| Kernel::new(parts));
            Box::new(Linear {
                conv: Convolver::new(parts),
                sets: Morph::new(set(), set()),
                out: std::array::from_fn(|_| vec![[0.0; 2]; BLOCK]),
                alt: vec![[0.0; 2]; BLOCK],
                shape: vec![C::default(); design.bins()],
                freqs: (0..design.bins()).map(|i| design.freq(i, rate)).collect(),
                dry: Lookahead::frames(latency),
                key: Lookahead::frames(latency),
                design,
            })
        });
        if let Some(lin) = linear.as_mut() {
            let n = lin.latency();
            lin.dry.set_len(n);
            lin.key.set_len(n);
        }
        Parallel {
            linear,
            filters: [Split::default(); MB_BANDS],
            keys: [Split::default(); MB_BANDS],
            look: (0..=MB_BANDS).map(|_| Lookahead::new(rate)).collect(),
            spans: [(0, 0.0, 0.0); MB_BANDS],
            count: 0,
        }
    }

    pub fn latency(&self) -> usize {
        self.look[0].latency() + self.linear.as_ref().map_or(0, |l| l.latency())
    }

    /// Set up for the regions in play, `spans` low to high.
    pub fn configure(&mut self, spans: &[(usize, f32, f32)], m: &Multiband, rate: f32) {
        let changed = spans != &self.spans[..self.count];
        self.count = spans.len();
        self.spans[..spans.len()].copy_from_slice(spans);
        for (j, &(_, lo, hi)) in spans.iter().enumerate() {
            self.filters[j].set(lo, hi, rate);
            self.keys[j].set(lo, hi, rate);
        }
        for look in &mut self.look {
            look.set(m.lookahead_ms, rate);
        }
        if let Some(lin) = self.linear.as_mut().filter(|_| changed) {
            let kernels = lin.sets.next();
            for (j, &(_, lo, hi)) in spans.iter().enumerate() {
                for (s, &f) in lin.shape.iter_mut().zip(&lin.freqs) {
                    *s = C::new(share(f, lo, hi, rate), 0.0);
                }
                lin.design.design(&lin.shape, &mut kernels[j]);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(&mut self, buf: &mut [f32], key: Option<&[f32]>, bands: &mut [Band; MB_BANDS], solo: Option<usize>, keyed: bool, mix: f32, output: f32) {
        let n = self.count;
        let keyed = keyed && key.is_some();
        let mut now = [[0.0f32; 2]; MB_BANDS];
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let x = *f;
            let mut k = key.filter(|_| keyed).map(|k| [k[2 * i], k[2 * i + 1]]);
            let dry = match self.linear.as_mut() {
                Some(lin) => {
                    let at = lin.conv.fill();
                    for (j, b) in now.iter_mut().enumerate().take(n) {
                        *b = lin.out[j][at];
                    }
                    k = k.map(|k| lin.key.push(k));
                    let dry = lin.dry.push(x);
                    if lin.conv.push(x) {
                        let (cur, next) = lin.sets.step();
                        for j in 0..n {
                            match next {
                                Some(next) => {
                                    lin.conv.mono(&cur[j], &mut lin.alt);
                                    lin.conv.mono(&next[j], &mut lin.out[j]);
                                    fir::crossfade(&lin.alt, &mut lin.out[j]);
                                }
                                None => lin.conv.mono(&cur[j], &mut lin.out[j]),
                            }
                        }
                    }
                    dry
                }
                None => {
                    for (b, filter) in now.iter_mut().zip(&mut self.filters).take(n) {
                        *b = filter.run(x);
                    }
                    x
                }
            };
            let late = self.look[0].push(dry);
            let mut out = late;
            let mut flat = late;
            if solo.is_some() {
                out = [0.0; 2];
                flat = [0.0; 2];
            }
            for j in 0..n {
                let owner = self.spans[j].0;
                let band = &mut bands[owner];
                let heard = match k {
                    Some(k) if band.keyed => self.keys[j].run(k),
                    _ => now[j],
                };
                let g = band.gain(heard);
                let seg = self.look[j + 1].push(now[j]);
                let (work, rest) = split(band.placement, seg);
                match solo {
                    Some(s) if s == owner => {
                        for c in 0..2 {
                            out[c] += rest[c] + work[c] * g[c];
                            flat[c] += seg[c];
                        }
                    }
                    Some(_) => {}
                    None => {
                        for c in 0..2 {
                            out[c] += work[c] * (g[c] - 1.0);
                        }
                    }
                }
            }
            f[0] = (flat[0] + (out[0] - flat[0]) * mix) * output;
            f[1] = (flat[1] + (out[1] - flat[1]) * mix) * output;
        }
    }
}
