//! Multiband dynamics. A tree of Linkwitz–Riley crossovers, with allpasses lining up the
//! phase of the lower segments, splits the signal into parts that sum back flat, so regions
//! without a band, and bands at rest, pass untouched.

use crate::biquad::{Biquad, Shape};
use crate::db;
use crate::detect::{Ballistics, Curve, Lookahead, split, to_db};
use crate::mbphase::Parallel;
use daw_core::fx::{DynBand, MB_BANDS, MbPhase, Multiband, Placement};
use std::f32::consts::FRAC_1_SQRT_2;

const EDGES: usize = 2 * MB_BANDS;
pub(crate) const SEGMENTS: usize = EDGES + 1;

#[derive(Clone, Copy, Default)]
pub(crate) struct Band {
    curve: Curve,
    env: [Ballistics; 2],
    gain: f32,
    link: f32,
    pub placement: Placement,
    pub keyed: bool,
}

impl Band {
    fn configure(&mut self, b: &DynBand, link: f32, rate: f32) {
        self.curve = Curve { threshold: b.threshold_db, ratio: b.ratio.max(1.0), knee: b.knee_db.max(0.0), range: b.range_db, mode: b.mode };
        self.link = link.clamp(0.0, 1.0);
        for e in &mut self.env {
            e.set(b.attack_ms, b.release_ms, 0.0, rate);
        }
        self.gain = b.gain_db;
        self.placement = b.placement;
        self.keyed = b.keyed;
    }

    /// Each channel's gain, sharing the louder one's level by the link.
    #[inline]
    pub fn gain(&mut self, heard: [f32; 2]) -> [f32; 2] {
        let (work, _) = split(self.placement, heard);
        let level = [to_db(work[0].abs()), to_db(work[1].abs())];
        let loud = level[0].max(level[1]);
        std::array::from_fn(|c| {
            let target = self.curve.gain(level[c] + (loud - level[c]) * self.link);
            db(self.env[c].follow(target) + self.gain)
        })
    }

    /// The gain change now, in dB, of the channel that has moved further.
    pub fn depth(&self) -> f32 {
        let [a, b] = [self.env[0].env, self.env[1].env];
        if a.abs() >= b.abs() { a } else { b }
    }
}

/// Splits a signal into the segments between the crossover edges.
#[derive(Clone)]
pub(crate) struct Splitter {
    /// Two low passes then two high passes per edge.
    splits: [[Biquad; 4]; EDGES],
    /// For each segment, the allpass of every edge above it.
    allpass: [[Biquad; EDGES]; SEGMENTS],
    edges: usize,
}

impl Default for Splitter {
    fn default() -> Self {
        Splitter { splits: [[Biquad::default(); 4]; EDGES], allpass: [[Biquad::default(); EDGES]; SEGMENTS], edges: 0 }
    }
}

impl Splitter {
    pub(crate) fn configure(&mut self, edges: &[f32], rate: f32) {
        for (k, &f) in edges.iter().enumerate() {
            let [a, b, c, d] = &mut self.splits[k];
            a.set(Shape::LowPass, f, FRAC_1_SQRT_2, 0.0, rate);
            b.set(Shape::LowPass, f, FRAC_1_SQRT_2, 0.0, rate);
            c.set(Shape::HighPass, f, FRAC_1_SQRT_2, 0.0, rate);
            d.set(Shape::HighPass, f, FRAC_1_SQRT_2, 0.0, rate);
            for seg in &mut self.allpass[..k] {
                seg[k].set(Shape::AllPass, f, FRAC_1_SQRT_2, 0.0, rate);
            }
        }
        if edges.len() != self.edges {
            self.splits.iter_mut().flatten().for_each(Biquad::reset);
            self.allpass.iter_mut().flatten().for_each(Biquad::reset);
        }
        self.edges = edges.len();
    }

    #[inline]
    pub(crate) fn split(&mut self, f: [f32; 2], out: &mut [[f32; 2]; SEGMENTS]) {
        let n = self.edges;
        let mut rest = f;
        for (k, seg_out) in out.iter_mut().enumerate().take(n + 1) {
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
            *seg_out = seg;
        }
    }
}

pub struct MultibandFx {
    audio: Splitter,
    /// The undelayed input split again, when looking ahead.
    ahead: Splitter,
    key: Splitter,
    look: Lookahead,
    /// The band each segment belongs to, low to high; a gap has none.
    owners: [Option<usize>; SEGMENTS],
    bands: [Band; MB_BANDS],
    solo: Option<usize>,
    keyed: bool,
    mix: f32,
    output: f32,
    /// The dynamic or linear phase path, in place of the crossover.
    parallel: Option<Box<Parallel>>,
}

impl MultibandFx {
    /// A multiband built for `m`'s phase mode, which it keeps: another mode needs another one.
    pub fn with(m: &Multiband, rate: f32) -> Self {
        let mut fx = MultibandFx { parallel: (m.phase != MbPhase::Crossover).then(|| Box::new(Parallel::new(m, rate))), ..MultibandFx::new(rate) };
        fx.configure(m, rate);
        fx
    }

    pub fn new(rate: f32) -> Self {
        MultibandFx {
            audio: Splitter::default(),
            ahead: Splitter::default(),
            key: Splitter::default(),
            look: Lookahead::new(rate),
            owners: [None; SEGMENTS],
            bands: [Band::default(); MB_BANDS],
            solo: None,
            keyed: false,
            mix: 1.0,
            output: 1.0,
            parallel: None,
        }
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
    /// Runs on the audio thread when only settings change, so it works without allocating.
    pub fn configure(&mut self, m: &Multiband, rate: f32) {
        let mut edges = [0.0f32; EDGES];
        let mut n = 0;
        let mut owners = [None; SEGMENTS];
        let mut on: [(usize, f32, f32); MB_BANDS] = [(0, 0.0, 0.0); MB_BANDS];
        let mut count = 0;
        for (i, b) in m.bands.iter().enumerate().filter(|(_, b)| b.used && b.on) {
            on[count] = (i, b.low.min(b.high), b.high.max(b.low));
            count += 1;
        }
        on[..count].sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let mut top = 0.0f32;
        let mut spans = [(0, 0.0, 0.0); MB_BANDS];
        let mut placed = 0;
        for &(i, lo, hi) in &on[..count] {
            let lo = lo.max(top);
            if hi <= lo * 1.01 {
                continue;
            }
            top = hi;
            spans[placed] = (i, lo, hi);
            placed += 1;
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
        self.audio.configure(&edges[..n], rate);
        self.ahead.configure(&edges[..n], rate);
        self.key.configure(&edges[..n], rate);
        self.owners = owners;
        for (band, b) in self.bands.iter_mut().zip(&m.bands) {
            band.configure(b, m.link, rate);
        }
        self.solo = m.soloed();
        self.keyed = m.keyed();
        self.look.set(m.lookahead_ms, rate);
        self.mix = m.mix.clamp(0.0, 1.0);
        self.output = db(m.output_db);
        if let Some(p) = self.parallel.as_mut() {
            p.configure(&spans[..placed], m, rate);
        }
    }

    pub fn latency(&self) -> usize {
        self.parallel.as_ref().map_or(self.look.latency(), |p| p.latency())
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        if let Some(p) = self.parallel.as_mut() {
            p.process(buf, key, &mut self.bands, self.solo, self.keyed, self.mix, self.output);
            return;
        }
        let n = self.audio.edges;
        let ahead = self.look.latency() > 0;
        let keyed = self.keyed && key.is_some();
        let mut segs = [[0.0f32; 2]; SEGMENTS];
        let mut heard = [[0.0f32; 2]; SEGMENTS];
        let mut keys = [[0.0f32; 2]; SEGMENTS];
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let input = *f;
            self.audio.split(self.look.push(input), &mut segs);
            if ahead {
                self.ahead.split(input, &mut heard);
            }
            if let Some(k) = key.filter(|_| keyed) {
                self.key.split([k[2 * i], k[2 * i + 1]], &mut keys);
            }
            let mut flat = [0.0f32; 2];
            let mut out = [0.0f32; 2];
            for k in 0..=n {
                let seg = segs[k];
                let owner = self.owners[k];
                let g = match owner {
                    Some(b) => {
                        let band = &mut self.bands[b];
                        let det = if band.keyed && keyed {
                            keys[k]
                        } else if ahead {
                            heard[k]
                        } else {
                            seg
                        };
                        band.gain(det)
                    }
                    None => [1.0; 2],
                };
                if self.solo.is_some() && owner != self.solo {
                    continue;
                }
                let (work, rest) = split(owner.map_or(Placement::Stereo, |b| self.bands[b].placement), seg);
                for c in 0..2 {
                    flat[c] += seg[c];
                    out[c] += rest[c] + work[c] * g[c];
                }
            }
            f[0] = (flat[0] + (out[0] - flat[0]) * self.mix) * self.output;
            f[1] = (flat[1] + (out[1] - flat[1]) * self.mix) * self.output;
        }
    }

    /// Each band's gain change in dB.
    pub fn changes(&self) -> [f32; MB_BANDS] {
        std::array::from_fn(|i| self.bands[i].depth())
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
        let mut fx = MultibandFx::with(m, RATE);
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
    fn solo_placement_and_lookahead() {
        let mut m = Multiband::default();
        m.bands[0] = DynBand { threshold_db: 0.0, ..region(80.0, 300.0) };
        m.bands[1] = DynBand { threshold_db: 0.0, solo: true, ..region(2000.0, 6000.0) };
        let low = run(&m, &sine(100.0, 0.5, 48_000));
        assert!(peak(&low[48_000..]) < 0.05, "a solo leaves only its band");
        let high = run(&m, &sine(3500.0, 0.5, 48_000));
        assert!(peak(&high[48_000..]) > 0.35, "its own band plays: {}", peak(&high[48_000..]));
        let mut side = Multiband::default();
        side.bands[0] = DynBand { placement: Placement::Side, ..region(50.0, 200.0) };
        let mono = run(&side, &sine(100.0, 1.0, 48_000));
        assert!((to_db(peak(&mono[48_000..]))).abs() < 0.2, "nothing in the side to turn down");
        let mut ahead = Multiband { lookahead_ms: 2.0, ..Default::default() };
        ahead.bands[0] = region(50.0, 200.0);
        let mut fx = MultibandFx::new(RATE);
        fx.configure(&ahead, RATE);
        assert_eq!(fx.latency(), 96);
        let out = run(&ahead, &sine(100.0, 1.0, 48_000));
        assert!(to_db(peak(&out[48_000..])) < -7.0);
    }

    #[test]
    fn dynamic_and_linear_phase_pass_bands_at_rest_untouched_and_work_on_their_regions() {
        for phase in [MbPhase::Dynamic, MbPhase::Linear] {
            let mut m = Multiband { phase, ..Multiband::default() };
            m.bands[0] = DynBand { threshold_db: 0.0, ..region(80.0, 300.0) };
            m.bands[1] = DynBand { threshold_db: 0.0, ..region(2000.0, 6000.0) };
            let lat = MultibandFx::with(&m, RATE).latency();
            let mut input = vec![0.0f32; 2 * 16_384];
            input[2 * 50] = 1.0;
            input[2 * 50 + 1] = -0.5;
            let out = run(&m, &input);
            for (i, f) in out.as_chunks::<2>().0.iter().enumerate() {
                let want = if i == 50 + lat { [1.0, -0.5] } else { [0.0, 0.0] };
                assert!((f[0] - want[0]).abs() < 1e-3 && (f[1] - want[1]).abs() < 1e-3, "{phase:?} frame {i}: {f:?}");
            }
            let mut work = Multiband { phase, ..Multiband::default() };
            work.bands[2] = region(50.0, 200.0);
            let low = run(&work, &sine(100.0, 1.0, 48_000));
            assert!(to_db(peak(&low[48_000..])) < -7.0, "{phase:?}: {}", to_db(peak(&low[48_000..])));
            let high = run(&work, &sine(5000.0, 1.0, 48_000));
            assert!(to_db(peak(&high[48_000..])).abs() < 0.1, "{phase:?}");
            let mut solo = Multiband { phase, ..Multiband::default() };
            solo.bands[1] = DynBand { threshold_db: 0.0, solo: true, ..region(2000.0, 6000.0) };
            assert!(peak(&run(&solo, &sine(100.0, 0.5, 48_000))[48_000..]) < 0.05, "{phase:?}");
            assert!(peak(&run(&solo, &sine(3500.0, 0.5, 48_000))[48_000..]) > 0.35, "{phase:?}");
        }
        let lin = Multiband { phase: MbPhase::Linear, lookahead_ms: 2.0, ..Multiband::default() };
        assert_eq!(MultibandFx::with(&lin, RATE).latency(), 96 + crate::fir::BLOCK + 2048);
    }

    #[test]
    fn unlinked_bands_turn_each_channel_down_by_itself() {
        let mut m = Multiband { link: 0.0, ..Multiband::default() };
        m.bands[0] = region(500.0, 2000.0);
        let input: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 1000.0 * i as f32 / RATE).sin();
            [s, 0.01 * s]
        }).collect();
        let out = run(&m, &input);
        let side = |c: usize| out[48_000..].iter().skip(c).step_by(2).fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(side(0) < 0.5 && (side(1) - 0.01).abs() < 0.002, "{} and {}", side(0), side(1));
        let linked = run(&Multiband { link: 1.0, ..m }, &input);
        let right = linked[48_000..].iter().skip(1).step_by(2).fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(right < 0.006, "linked, the loud left turns the right down too: {right}");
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
