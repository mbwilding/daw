//! The multiband's dynamic and linear phase paths. Each band is taken out of the sound on its
//! own and only its change, the gain less one times the band, is added back, so bands at rest
//! leave the sound untouched. Dynamic phase takes the bands out with filters, linear phase with
//! FFT convolution whose band shapes add up to exactly one.

use crate::biquad::{Biquad, Shape};
use crate::detect::{Lookahead, split};
use crate::fir;
use crate::multiband::{Band, Globals, Part, Stages, mid_side, orders, set_stage, stages, sum};
use daw_core::fx::{MB_BANDS, MbPhase, Multiband};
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
    /// A high pass at `lo` and a low pass at `hi`, of the orders `(low, high)`.
    pub(crate) fn set(&mut self, lo: f32, hi: f32, (low_order, high_order): (usize, usize), rate: f32) {
        let mut n = 0;
        for (on, low, f, order) in [(low_edge(lo), false, lo, low_order), (high_edge(hi, rate), true, hi, high_order)] {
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
fn share(f: f32, lo: f32, hi: f32, (low_order, high_order): (usize, usize), rate: f32) -> f32 {
    let high = if low_edge(lo) { 1.0 - 1.0 / (1.0 + (f / lo).powi(low_order as i32)) } else { 1.0 };
    let low = if high_edge(hi, rate) { 1.0 / (1.0 + (f / hi).powi(high_order as i32)) } else { 1.0 };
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
    bands: fir::Bands<MB_BANDS>,
    /// The key held back to meet the bands.
    key: Lookahead,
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
    /// Each region's edge orders.
    orders: [(usize, usize); MB_BANDS],
    /// What each band's detector hears held back, so it looks ahead only as far as it asks.
    hold: Vec<Lookahead>,
}

impl Parallel {
    pub fn new(m: &Multiband, rate: f32) -> Parallel {
        let linear = (m.phase == MbPhase::Linear).then(|| {
            let bands = fir::Bands::new(m.resolution, rate, 0);
            let mut key = Lookahead::frames(bands.latency());
            key.set_len(bands.latency());
            Box::new(Linear { bands, key })
        });
        Parallel {
            linear,
            filters: [Split::default(); MB_BANDS],
            keys: [Split::default(); MB_BANDS],
            minimum: (m.phase == MbPhase::Minimum).then(|| Box::new([Shaper::default(); MB_BANDS])),
            rate,
            look: (0..=MB_BANDS).map(|_| Lookahead::new(rate)).collect(),
            spans: [(0, 0.0, 0.0); MB_BANDS],
            count: 0,
            orders: [(0, 0); MB_BANDS],
            hold: (0..MB_BANDS).map(|_| Lookahead::new(rate)).collect(),
        }
    }

    pub fn latency(&self) -> usize {
        self.look[0].latency() + self.linear.as_ref().map_or(0, |l| l.bands.latency())
    }

    /// Set up for the regions in play, `spans` low to high.
    pub fn configure(&mut self, spans: &[(usize, f32, f32)], m: &Multiband, rate: f32) {
        let mut wanted = [(0, 0); MB_BANDS];
        for (w, &(i, _, _)) in wanted.iter_mut().zip(spans) {
            *w = orders(m, i);
        }
        let wanted = &wanted[..spans.len()];
        let changed = spans != &self.spans[..self.count] || wanted != &self.orders[..self.count];
        self.rate = rate;
        self.count = spans.len();
        self.spans[..spans.len()].copy_from_slice(spans);
        self.orders[..spans.len()].copy_from_slice(wanted);
        for (j, &(_, lo, hi)) in spans.iter().enumerate() {
            self.filters[j].set(lo, hi, wanted[j], rate);
            self.keys[j].set(lo, hi, wanted[j], rate);
            if let Some(shapers) = self.minimum.as_mut() {
                shapers[j].set(lo, hi, rate);
            }
        }
        for look in &mut self.look {
            look.set(m.lookahead_ms, rate);
        }
        for (i, hold) in self.hold.iter_mut().enumerate() {
            hold.set(m.lookahead_ms - m.ahead_ms(i), rate);
        }
        if let Some(lin) = self.linear.as_mut().filter(|_| changed) {
            lin.bands.design(spans.len(), |j, f| share(f, spans[j].1, spans[j].2, wanted[j], rate));
        }
    }

    pub fn process(&mut self, buf: &mut [f32], key: Option<&[f32]>, bands: &mut [Band; MB_BANDS], mut stages: Option<&mut Stages>, g: Globals) {
        let Globals { solo, mix, .. } = g;
        let n = self.count;
        let keyed = g.keyed && key.is_some();
        let mut now = [[0.0f32; 2]; MB_BANDS];
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let x = [f[0] * g.input[0], f[1] * g.input[1]];
            let mut auditioned = None;
            let mut k = key.filter(|_| keyed).map(|k| [k[2 * i], k[2 * i + 1]]);
            let dry = match self.linear.as_mut() {
                Some(lin) => {
                    k = k.map(|k| lin.key.push(k));
                    lin.bands.split(x, n, &mut now)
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
                let heard = band.listen(self.hold[owner].push(heard), raw);
                if g.audition == Some(owner) {
                    auditioned = Some(heard);
                }
                let gain_db = band.gain_db(heard);
                let seg = self.look[j + 1].push(now[j]);
                if let Some(shapers) = self.minimum.as_mut().filter(|_| shaping) {
                    let gain_db = if band.mute { [MUTED_DB; 2] } else { gain_db };
                    if band.ms != [1.0; 2] && band.placement == daw_core::fx::Placement::Stereo {
                        let ms = [0.5 * (shaped[0] + shaped[1]), 0.5 * (shaped[0] - shaped[1])];
                        let mean = 0.5 * (gain_db[0] + gain_db[1]);
                        let at = band.ms.map(|v| mean + 20.0 * v.max(1e-5).log10());
                        let s = shapers[j].run(ms, at, self.rate);
                        shaped = [s[0] + s[1], s[0] - s[1]];
                        continue;
                    }
                    let (work, rest) = split(band.placement, shaped);
                    let s = shapers[j].run(work, gain_db, self.rate);
                    shaped = [rest[0] + s[0], rest[1] + s[1]];
                    continue;
                }
                let gain = gain_db.map(crate::db);
                let panned = mid_side(seg, band.ms);
                let (work, rest) = split(band.placement, panned);
                parts[j] = match solo {
                    Some(s) if s == owner => (work, rest, gain.map(|v| 1.0 + (v - 1.0) * mix)),
                    Some(_) => ([0.0; 2], [0.0; 2], [1.0; 2]),
                    None if band.mute => ([0.0; 2], [-seg[0], -seg[1]], [1.0; 2]),
                    None => (work, [(panned[0] - seg[0]) * mix, (panned[1] - seg[1]) * mix], gain.map(|v| (v - 1.0) * mix)),
                };
            }
            let y = if shaping {
                std::array::from_fn(|c| late[c] + (shaped[c] - late[c]) * mix)
            } else {
                sum(stages.as_deref_mut(), if solo.is_some() { [0.0; 2] } else { late }, &parts)
            };
            *f = auditioned.unwrap_or([y[0] * g.output[0], y[1] * g.output[1]]);
        }
    }
}

/// How far down a muted band goes in minimum phase, where it is a shelf or bell.
const MUTED_DB: f32 = -90.0;
