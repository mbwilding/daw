//! Multiband dynamics. A tree of Linkwitz–Riley crossovers, with allpasses lining up the
//! phase of the lower segments, splits the signal into parts that sum back flat, so regions
//! without a band, and bands at rest, pass untouched.

use crate::biquad::{Biquad, Shape};
use crate::{coeff, db};
use daw_core::fx::{DynBand, DynamicsMode, MB_BANDS, Multiband};
use std::f32::consts::FRAC_1_SQRT_2;

const EDGES: usize = 2 * MB_BANDS;

#[derive(Clone, Copy, Default)]
struct Band {
    mode: DynamicsMode,
    threshold: f32,
    ratio: f32,
    range: f32,
    knee: f32,
    attack: f32,
    release: f32,
    gain: f32,
    /// The current gain change in dB.
    env: f32,
}

impl Band {
    fn configure(&mut self, b: &DynBand, rate: f32) {
        self.mode = b.mode;
        self.threshold = b.threshold_db;
        self.ratio = b.ratio.max(1.0);
        self.range = b.range_db;
        self.knee = b.knee_db.max(0.0);
        self.attack = coeff(b.attack_ms, rate);
        self.release = coeff(b.release_ms, rate);
        self.gain = b.gain_db;
    }

    /// How far `x` dB is past 0, rounded over the knee.
    fn past(&self, x: f32) -> f32 {
        let w = self.knee;
        if w > 0.0 && x.abs() <= w / 2.0 {
            (x + w / 2.0).powi(2) / (2.0 * w)
        } else {
            x.max(0.0)
        }
    }

    fn target(&self, level_db: f32) -> f32 {
        let over = level_db - self.threshold;
        let r = self.ratio;
        let down = self.range < 0.0;
        let g = match (self.mode, down) {
            (DynamicsMode::Compress, true) => (1.0 / r - 1.0) * self.past(over),
            (DynamicsMode::Compress, false) => (1.0 - 1.0 / r) * self.past(-over),
            (DynamicsMode::Expand, true) => -(r - 1.0) * self.past(-over),
            (DynamicsMode::Expand, false) => (r - 1.0) * self.past(over),
        };
        if down { g.max(self.range) } else { g.min(self.range) }
    }

    #[inline]
    fn gain(&mut self, peak: f32) -> f32 {
        let target = self.target(20.0 * peak.max(1e-9).log10());
        let a = if target.abs() > self.env.abs() { self.attack } else { self.release };
        self.env = a * self.env + (1.0 - a) * target;
        db(self.env + self.gain)
    }
}

pub struct MultibandFx {
    /// Two low passes then two high passes per edge.
    splits: [[Biquad; 4]; EDGES],
    /// For each segment, the allpass of every edge above it.
    allpass: [[Biquad; EDGES]; EDGES + 1],
    edges: usize,
    /// The band each segment belongs to, low to high; a gap has none.
    owners: [Option<usize>; EDGES + 1],
    bands: [Band; MB_BANDS],
    mix: f32,
    output: f32,
}

impl Default for MultibandFx {
    fn default() -> Self {
        MultibandFx { splits: [[Biquad::default(); 4]; EDGES], allpass: [[Biquad::default(); EDGES]; EDGES + 1], edges: 0, owners: [None; EDGES + 1], bands: [Band::default(); MB_BANDS], mix: 1.0, output: 1.0 }
    }
}

/// The regions of the bands that are on, low to high, with overlaps trimmed.
pub fn regions(m: &Multiband) -> Vec<(usize, f32, f32)> {
    let mut on: Vec<(usize, f32, f32)> = m.bands.iter().enumerate().filter(|(_, b)| b.used && b.on).map(|(i, b)| (i, b.low.min(b.high), b.high.max(b.low))).collect();
    on.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut out: Vec<(usize, f32, f32)> = Vec::new();
    for (i, lo, hi) in on {
        let lo = out.last().map_or(lo, |l| lo.max(l.2));
        if hi > lo * 1.01 {
            out.push((i, lo, hi));
        }
    }
    out
}

impl MultibandFx {
    pub fn configure(&mut self, m: &Multiband, rate: f32) {
        let mut edges = [0.0f32; EDGES];
        let mut n = 0;
        let mut owners = [None; EDGES + 1];
        for (i, lo, hi) in regions(m) {
            if lo > 15.0 && (n == 0 || (lo - edges[n - 1]).abs() > 0.5) {
                edges[n] = lo;
                n += 1;
            }
            owners[n] = Some(i);
            if hi < 20_000.0 && hi < rate * 0.45 {
                edges[n] = hi;
                n += 1;
            }
        }
        for (k, &f) in edges[..n].iter().enumerate() {
            let [a, b, c, d] = &mut self.splits[k];
            a.set(Shape::LowPass, f, FRAC_1_SQRT_2, 0.0, rate);
            b.set(Shape::LowPass, f, FRAC_1_SQRT_2, 0.0, rate);
            c.set(Shape::HighPass, f, FRAC_1_SQRT_2, 0.0, rate);
            d.set(Shape::HighPass, f, FRAC_1_SQRT_2, 0.0, rate);
            for seg in &mut self.allpass[..k] {
                seg[k].set(Shape::AllPass, f, FRAC_1_SQRT_2, 0.0, rate);
            }
        }
        if n != self.edges {
            self.splits.iter_mut().flatten().for_each(Biquad::reset);
            self.allpass.iter_mut().flatten().for_each(Biquad::reset);
        }
        self.edges = n;
        self.owners = owners;
        for (band, b) in self.bands.iter_mut().zip(&m.bands) {
            band.configure(b, rate);
        }
        self.mix = m.mix.clamp(0.0, 1.0);
        self.output = db(m.output_db);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let n = self.edges;
        for f in buf.as_chunks_mut::<2>().0 {
            let mut rest = *f;
            let mut flat = [0.0f32; 2];
            let mut out = [0.0f32; 2];
            for k in 0..=n {
                let mut seg = if k < n {
                    let [a, b, c, d] = &mut self.splits[k];
                    let low = [b.tick(0, a.tick(0, rest[0])), b.tick(1, a.tick(1, rest[1]))];
                    rest = [d.tick(0, c.tick(0, rest[0])), d.tick(1, c.tick(1, rest[1]))];
                    low
                } else {
                    rest
                };
                for ap in self.allpass[k].iter_mut().take(n).skip(k + 1) {
                    seg = [ap.tick(0, seg[0]), ap.tick(1, seg[1])];
                }
                let g = match self.owners[k] {
                    Some(i) => self.bands[i].gain(seg[0].abs().max(seg[1].abs())),
                    None => 1.0,
                };
                for c in 0..2 {
                    flat[c] += seg[c];
                    out[c] += seg[c] * g;
                }
            }
            f[0] = (flat[0] + (out[0] - flat[0]) * self.mix) * self.output;
            f[1] = (flat[1] + (out[1] - flat[1]) * self.mix) * self.output;
        }
    }

    /// Each band's gain change in dB.
    pub fn changes(&self) -> [f32; MB_BANDS] {
        std::array::from_fn(|i| self.bands[i].env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn region(low: f32, high: f32) -> DynBand {
        DynBand { used: true, low, high, threshold_db: -24.0, ratio: 4.0, range_db: -12.0, attack_ms: 1.0, release_ms: 50.0, knee_db: 0.0, ..DynBand::default() }
    }

    fn run(m: &Multiband, input: &[f32]) -> Vec<f32> {
        let mut fx = MultibandFx::default();
        fx.configure(m, RATE);
        let mut buf = input.to_vec();
        fx.process(&mut buf);
        buf
    }

    #[test]
    fn at_rest_the_bands_sum_back_to_the_input() {
        let mut m = Multiband::default();
        m.bands[0] = DynBand { threshold_db: 0.0, ..region(80.0, 300.0) };
        m.bands[1] = DynBand { threshold_db: 0.0, ..region(2000.0, 6000.0) };
        for freq in [40.0, 97.0, 300.0, 1000.0, 2000.0, 3100.0, 12_000.0] {
            let out = run(&m, &sine(freq, 0.3, 48_000));
            let change = to_db(rms(&out[48_000..]) / rms(&sine(freq, 0.3, 24_000)));
            assert!(change.abs() < 0.05, "{freq} Hz: {change} dB");
        }
    }

    #[test]
    fn a_band_works_on_its_region_and_leaves_the_rest() {
        let mut m = Multiband::default();
        m.bands[2] = region(50.0, 200.0);
        let low = run(&m, &sine(100.0, 1.0, 48_000));
        assert!(to_db(peak(&low[48_000..])) < -7.0, "{}", to_db(peak(&low[48_000..])));
        let high = run(&m, &sine(5000.0, 1.0, 48_000));
        assert!(to_db(peak(&high[48_000..])).abs() < 0.1);
        m.bands[2].range_db = 6.0;
        let quiet = run(&m, &sine(100.0, 0.01, 48_000));
        assert!(peak(&quiet[48_000..]) > 0.015, "upward compression lifts a quiet band");
    }

    #[test]
    fn overlapping_bands_are_trimmed() {
        let mut m = Multiband::default();
        m.bands[0] = region(100.0, 1000.0);
        m.bands[1] = region(500.0, 4000.0);
        let r = regions(&m);
        assert_eq!(r.len(), 2);
        assert_eq!((r[1].1, r[1].2), (1000.0, 4000.0));
    }
}
