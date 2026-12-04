//! The multiband's dynamic and linear phase paths. Each band is taken out of the sound on its
//! own and only its change, the gain less one times the band, is added back, so bands at rest
//! leave the sound untouched. Dynamic phase takes the bands out with filters, linear phase with
//! FFT convolution whose band shapes add up to exactly one.

use crate::biquad::{Biquad, Shape};
use crate::detect::{Lookahead, split};
use crate::fir::{self, BLOCK, Convolver, Designer, Kernel, Morph};
use crate::multiband::{Band, Part, Stages, set_stage, stages, sum};
use daw_core::fx::{MB_BANDS, MbPhase, Multiband};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::FRAC_1_SQRT_2;

/// One region as a high pass at its low edge and a low pass at its high edge, each falling
/// away at the slope's order.
#[derive(Clone, Copy, Default)]
pub(crate) struct Split {
    stages: [Biquad; 8],
    n: usize,
}

/// Whether an edge at `f` cuts anything, or lies past the ends.
fn low_edge(f: f32) -> bool {
    f > 15.0
}

fn high_edge(f: f32, rate: f32) -> bool {
    f < 20_000.0 && f < rate * 0.45
}

impl Split {
    pub(crate) fn set(&mut self, lo: f32, hi: f32, order: usize, rate: f32) {
        let mut n = 0;
        for (on, low, f) in [(low_edge(lo), false, lo), (high_edge(hi, rate), true, hi)] {
            for &q in stages(order).iter().filter(|_| on) {
                set_stage(&mut self.stages[n], low, q, f, rate);
                n += 1;
            }
        }
        if n != self.n {
            self.stages.iter_mut().for_each(Biquad::reset);
        }
        self.n = n;
    }

    #[inline]
    pub(crate) fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        let mut out = f;
        for b in &mut self.stages[..self.n] {
            out = [b.tick(0, out[0]), b.tick(1, out[1])];
        }
        out
    }
}

/// How much of the sound at `f` belongs to a band from `lo` to `hi`: a Linkwitz–Riley
/// magnitude of `order` at each edge, so neighbours and the gaps add up to one.
fn share(f: f32, lo: f32, hi: f32, order: i32, rate: f32) -> f32 {
    let high = if low_edge(lo) { 1.0 - 1.0 / (1.0 + (f / lo).powi(order)) } else { 1.0 };
    let low = if high_edge(hi, rate) { 1.0 / (1.0 + (f / hi).powi(order)) } else { 1.0 };
    high * low
}

/// A band in minimum phase: a shelf for an open end, a bell between, its gain following the
/// band's change, a filter for each channel so they can move apart.
#[derive(Clone, Copy, Default)]
struct Shaper {
    shape: Option<(Shape, f32, f32)>,
    eq: [Biquad; 2],
    at: [f32; 2],
}

impl Shaper {
    fn set(&mut self, lo: f32, hi: f32, rate: f32) {
        self.shape = match (low_edge(lo), high_edge(hi, rate)) {
            (false, true) => Some((Shape::LowShelf, hi, FRAC_1_SQRT_2)),
            (true, false) => Some((Shape::HighShelf, lo, FRAC_1_SQRT_2)),
            (true, true) => {
                let mid = (lo * hi).sqrt();
                Some((Shape::Bell, mid, (mid / (hi - lo).max(1.0)).clamp(0.2, 10.0)))
            }
            (false, false) => None,
        };
        self.at = [f32::NAN; 2];
    }

    #[inline]
    fn run(&mut self, x: [f32; 2], gain_db: [f32; 2], rate: f32) -> [f32; 2] {
        let Some((shape, f, q)) = self.shape else {
            return std::array::from_fn(|c| x[c] * crate::db(gain_db[c]));
        };
        std::array::from_fn(|c| {
            if self.at[c].is_nan() || (gain_db[c] - self.at[c]).abs() >= 0.02 {
                self.at[c] = gain_db[c];
                self.eq[c].set(shape, f, q, gain_db[c], rate);
            }
            self.eq[c].tick(c, x[c])
        })
    }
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
    /// The bands as shelves and bells, in minimum phase.
    minimum: Option<Box<[Shaper; MB_BANDS]>>,
    rate: f32,
    /// The dry sound then each band, delayed by the look-ahead.
    look: Vec<Lookahead>,
    /// The regions in play, low to high: the band each belongs to and its edges.
    spans: [(usize, f32, f32); MB_BANDS],
    count: usize,
    order: f32,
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
            minimum: (m.phase == MbPhase::Minimum).then(|| Box::new([Shaper::default(); MB_BANDS])),
            rate,
            look: (0..=MB_BANDS).map(|_| Lookahead::new(rate)).collect(),
            spans: [(0, 0.0, 0.0); MB_BANDS],
            count: 0,
            order: 0.0,
        }
    }

    pub fn latency(&self) -> usize {
        self.look[0].latency() + self.linear.as_ref().map_or(0, |l| l.latency())
    }

    /// Set up for the regions in play, `spans` low to high.
    pub fn configure(&mut self, spans: &[(usize, f32, f32)], m: &Multiband, rate: f32) {
        let order = m.slope.order();
        let changed = spans != &self.spans[..self.count] || order as f32 != self.order;
        self.order = order as f32;
        self.rate = rate;
        self.count = spans.len();
        self.spans[..spans.len()].copy_from_slice(spans);
        for (j, &(_, lo, hi)) in spans.iter().enumerate() {
            self.filters[j].set(lo, hi, order, rate);
            self.keys[j].set(lo, hi, order, rate);
            if let Some(shapers) = self.minimum.as_mut() {
                shapers[j].set(lo, hi, rate);
            }
        }
        for look in &mut self.look {
            look.set(m.lookahead_ms, rate);
        }
        if let Some(lin) = self.linear.as_mut().filter(|_| changed) {
            let kernels = lin.sets.next();
            for (j, &(_, lo, hi)) in spans.iter().enumerate() {
                for (s, &f) in lin.shape.iter_mut().zip(&lin.freqs) {
                    *s = C::new(share(f, lo, hi, order as i32, rate), 0.0);
                }
                lin.design.design(&lin.shape, &mut kernels[j]);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(&mut self, buf: &mut [f32], key: Option<&[f32]>, bands: &mut [Band; MB_BANDS], mut stages: Option<&mut Stages>, solo: Option<usize>, keyed: bool, mix: f32, output: f32) {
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
            let shaping = self.minimum.is_some() && solo.is_none();
            let mut shaped = late;
            let mut parts: [Part; MB_BANDS] = [([0.0; 2], [0.0; 2], [1.0; 2]); MB_BANDS];
            for j in 0..n {
                let owner = self.spans[j].0;
                let band = &mut bands[owner];
                let (heard, raw) = match k {
                    Some(k) if band.keyed => (self.keys[j].run(k), k),
                    _ => (now[j], dry),
                };
                let heard = band.listen(heard, raw);
                let gain_db = band.gain_db(heard);
                let seg = self.look[j + 1].push(now[j]);
                if let Some(shapers) = self.minimum.as_mut().filter(|_| shaping) {
                    let (work, rest) = split(band.placement, shaped);
                    let s = shapers[j].run(work, gain_db, self.rate);
                    shaped = [rest[0] + s[0], rest[1] + s[1]];
                    continue;
                }
                let g = gain_db.map(crate::db);
                let (work, rest) = split(band.placement, seg);
                parts[j] = match solo {
                    Some(s) if s == owner => (work, rest, g.map(|g| 1.0 + (g - 1.0) * mix)),
                    Some(_) => ([0.0; 2], [0.0; 2], [1.0; 2]),
                    None => (work, [0.0; 2], g.map(|g| (g - 1.0) * mix)),
                };
            }
            let y = if shaping {
                std::array::from_fn(|c| late[c] + (shaped[c] - late[c]) * mix)
            } else {
                sum(stages.as_deref_mut(), if solo.is_some() { [0.0; 2] } else { late }, &parts)
            };
            *f = [y[0] * output, y[1] * output];
        }
    }
}
