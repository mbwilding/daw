//! Multiband dynamics. A tree of Linkwitz–Riley crossovers, with allpasses lining up the
//! phase of the lower segments, splits the signal into parts that sum back flat, so regions
//! without a band, and bands at rest, pass untouched.

use crate::biquad::{Biquad, Shape};
use crate::db;
use crate::detect::{Ballistics, Curve, Lookahead, split, to_db};
use crate::multiband_phase::{Parallel, Split};
use crate::oversample::GainStage;
use daw_core::fx::{DynBand, MB_BANDS, MbPhase, Multiband, Placement};
use std::f32::consts::FRAC_1_SQRT_2;

/// The low or high pass sections of an edge of `order`: first order, or second with its Q.
pub(crate) fn stages(order: usize) -> &'static [Option<f32>] {
    match order {
        1 => &[None],
        2 => &[None, None],
        4 => &[Some(FRAC_1_SQRT_2), Some(FRAC_1_SQRT_2)],
        _ => &[Some(0.5412), Some(1.3066), Some(0.5412), Some(1.3066)],
    }
}

/// What an edge's low and high passes sum to, which the parts below it pass through to line up.
fn allpasses(order: usize) -> &'static [Option<f32>] {
    match order {
        1 => &[],
        2 => &[None],
        4 => &[Some(FRAC_1_SQRT_2)],
        _ => &[Some(0.5412), Some(1.3066)],
    }
}

pub(crate) fn set_stage(b: &mut Biquad, low: bool, q: Option<f32>, f: f32, rate: f32) {
    match (q, low) {
        (None, true) => b.set(Shape::LowPass1, f, FRAC_1_SQRT_2, 0.0, rate),
        (None, false) => b.set(Shape::HighPass1, f, FRAC_1_SQRT_2, 0.0, rate),
        (Some(q), true) => b.set(Shape::LowPass, f, q, 0.0, rate),
        (Some(q), false) => b.set(Shape::HighPass, f, q, 0.0, rate),
    }
}

const EDGES: usize = 2 * MB_BANDS;
pub(crate) const SEGMENTS: usize = EDGES + 1;

#[derive(Clone, Copy, Default)]
pub(crate) struct Band {
    curve: Curve,
    env: [Ballistics; 2],
    gain: f32,
    link: f32,
    /// How far past full the mix pushes the change.
    deeper: f32,
    pub placement: Placement,
    pub keyed: bool,
    free: bool,
    trigger: Split,
    pub mute: bool,
    /// The mid's and side's levels.
    pub ms: [f32; 2],
}

/// The mid's and side's levels, or the left's and right's, for a balance from -1 to 1.
pub(crate) fn balance(pan: f32) -> [f32; 2] {
    let p = pan.clamp(-1.0, 1.0);
    [(1.0 - p).min(1.0), (1.0 + p).min(1.0)]
}

/// A frame with its mid and side scaled by `ms`.
#[inline]
pub(crate) fn mid_side(f: [f32; 2], ms: [f32; 2]) -> [f32; 2] {
    if ms == [1.0; 2] {
        return f;
    }
    let (m, s) = (0.5 * (f[0] + f[1]) * ms[0], 0.5 * (f[0] - f[1]) * ms[1]);
    [m + s, m - s]
}

/// Everything the bands share as a frame is worked: who is soloed or auditioned, the mix, and
/// the input's and output's gains for each side.
#[derive(Clone, Copy)]
pub(crate) struct Globals {
    pub solo: Option<usize>,
    pub audition: Option<usize>,
    pub keyed: bool,
    pub mix: f32,
    pub input: [f32; 2],
    pub output: [f32; 2],
}

impl Default for Globals {
    fn default() -> Self {
        Globals { solo: None, audition: None, keyed: false, mix: 1.0, input: [1.0; 2], output: [1.0; 2] }
    }
}

impl Band {
    fn configure(&mut self, b: &DynBand, deeper: f32, (low, high): (usize, usize), rate: f32) {
        self.curve = Curve { threshold: b.threshold_db, ratio: b.ratio.max(1.0), knee: b.knee_db.max(0.0), range: b.range_db, mode: b.mode };
        self.link = b.link.clamp(0.0, 1.0);
        self.deeper = deeper;
        self.free = b.free;
        self.mute = b.mute;
        self.ms = balance(b.pan);
        if b.free {
            self.trigger.set(b.trigger_low.min(b.trigger_high), b.trigger_high.max(b.trigger_low), (low, high), rate);
        }
        for e in &mut self.env {
            e.set(b.attack_ms, b.release_ms, 0.0, rate);
        }
        self.gain = b.gain_db;
        self.placement = b.placement;
        self.keyed = b.keyed;
    }

    /// What the detector hears: the band's own region, or `raw` through its own filters.
    #[inline]
    pub fn listen(&mut self, region: [f32; 2], raw: [f32; 2]) -> [f32; 2] {
        if self.free { self.trigger.run(raw) } else { region }
    }

    /// Each channel's gain in dB, sharing the louder one's level by the link.
    #[inline]
    pub fn gain_db(&mut self, heard: [f32; 2]) -> [f32; 2] {
        let (work, _) = split(self.placement, heard);
        let level = [to_db(work[0].abs()), to_db(work[1].abs())];
        let loud = level[0].max(level[1]);
        std::array::from_fn(|c| {
            let target = self.curve.gain(level[c] + (loud - level[c]) * self.link);
            self.env[c].follow(target) * self.deeper + self.gain
        })
    }

    #[inline]
    pub fn gain(&mut self, heard: [f32; 2]) -> [f32; 2] {
        self.gain_db(heard).map(db)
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
    /// The low passes then the high passes of each edge.
    splits: [[[Biquad; 4]; 2]; EDGES],
    /// For each segment, the allpasses of every edge above it.
    allpass: [[[Biquad; 2]; EDGES]; SEGMENTS],
    edges: usize,
    orders: [usize; EDGES],
}

impl Default for Splitter {
    fn default() -> Self {
        Splitter { splits: [[[Biquad::default(); 4]; 2]; EDGES], allpass: [[[Biquad::default(); 2]; EDGES]; SEGMENTS], edges: 0, orders: [4; EDGES] }
    }
}

#[inline]
fn chain(stages: &mut [Biquad], mut f: [f32; 2]) -> [f32; 2] {
    for b in stages {
        f = [b.tick(0, f[0]), b.tick(1, f[1])];
    }
    f
}

impl Splitter {
    /// Edges falling away at `order` (1, 2, 4 or 8) times 6 dB/oct, Linkwitz–Riley from 12 up.
    pub(crate) fn configure_slope(&mut self, edges: &[f32], order: usize, rate: f32) {
        self.configure_slopes(edges, &[order; EDGES][..edges.len()], rate);
    }

    /// Edges each falling away at its own order from `orders`.
    pub(crate) fn configure_slopes(&mut self, edges: &[f32], orders: &[usize], rate: f32) {
        for (k, (&f, &order)) in edges.iter().zip(orders).enumerate() {
            for (side, low) in [(0, true), (1, false)] {
                for (b, &q) in self.splits[k][side].iter_mut().zip(stages(order)) {
                    set_stage(b, low, q, f, rate);
                }
            }
            for seg in &mut self.allpass[..k] {
                for (b, &q) in seg[k].iter_mut().zip(allpasses(order)) {
                    match q {
                        Some(q) => b.set(Shape::AllPass, f, q, 0.0, rate),
                        None => b.set(Shape::AllPass1, f, FRAC_1_SQRT_2, 0.0, rate),
                    }
                }
            }
        }
        if edges.len() != self.edges || orders != &self.orders[..orders.len()] {
            self.splits.iter_mut().flatten().flatten().for_each(Biquad::reset);
            self.allpass.iter_mut().flatten().flatten().for_each(Biquad::reset);
        }
        self.edges = edges.len();
        self.orders[..orders.len()].copy_from_slice(orders);
    }

    #[inline]
    pub(crate) fn split(&mut self, f: [f32; 2], out: &mut [[f32; 2]; SEGMENTS]) {
        let n = self.edges;
        let mut rest = f;
        for (k, seg_out) in out.iter_mut().enumerate().take(n + 1) {
            let mut seg = if k < n {
                let order = self.orders[k];
                let count = stages(order).len();
                let flip = if order == 2 { -1.0 } else { 1.0 };
                let [low, high] = &mut self.splits[k];
                let l = chain(&mut low[..count], rest);
                let h = chain(&mut high[..count], rest);
                rest = [h[0] * flip, h[1] * flip];
                l
            } else {
                rest
            };
            for (j, ap) in self.allpass[k].iter_mut().enumerate().take(n).skip(k + 1) {
                seg = chain(&mut ap[..allpasses(self.orders[j]).len()], seg);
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
    globals: Globals,
    /// What each band's detector hears held back, so it looks ahead only as far as it asks.
    hold: Vec<Lookahead>,
    /// The dynamic, minimum or linear phase path, in place of the crossover.
    parallel: Option<Box<Parallel>>,
    stages: Option<Box<Stages>>,
}

/// One band's part of a frame: what its gain multiplies, what passes beside it, and the gain.
pub(crate) type Part = ([f32; 2], [f32; 2], [f32; 2]);

/// The bands' gains applied at a higher rate, so fast changes don't fold back, and the dry
/// part brought along with the same delay.
pub(crate) struct Stages {
    bands: [GainStage; MB_BANDS],
    dry: GainStage,
}

impl Stages {
    /// Gains at `m`'s oversampling, for the crossover and dynamic phase: the others change
    /// the sound with filters or take too long already.
    pub(crate) fn for_(m: &Multiband) -> Option<Box<Stages>> {
        let f = m.oversampling.factor();
        (f > 1 && matches!(m.phase, MbPhase::Crossover | MbPhase::Dynamic)).then(|| Box::new(Stages { bands: std::array::from_fn(|_| GainStage::new(f)), dry: GainStage::new(f) }))
    }

    pub(crate) fn latency(stages: &Option<Box<Stages>>) -> usize {
        stages.as_ref().map_or(0, |s| s.dry.latency())
    }
}

/// The dry part plus each band's, through `stages` when oversampling.
#[inline]
pub(crate) fn sum(stages: Option<&mut Stages>, dry: [f32; 2], parts: &[Part; MB_BANDS]) -> [f32; 2] {
    match stages {
        Some(st) => {
            let mut y = st.dry.run([0.0; 2], dry, [1.0; 2]);
            for (stage, &(gained, other, g)) in st.bands.iter_mut().zip(parts) {
                let v = stage.run(gained, other, g);
                y = [y[0] + v[0], y[1] + v[1]];
            }
            y
        }
        None => parts.iter().fold(dry, |y, &(gained, other, g)| [y[0] + other[0] + gained[0] * g[0], y[1] + other[1] + gained[1] * g[1]]),
    }
}

impl MultibandFx {
    /// A multiband built for `m`'s phase mode and oversampling, which it keeps: another needs
    /// another one.
    pub fn with(m: &Multiband, rate: f32) -> Self {
        let mut fx = MultibandFx { parallel: (m.phase != MbPhase::Crossover).then(|| Box::new(Parallel::new(m, rate))), stages: Stages::for_(m), ..MultibandFx::new(rate) };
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
            globals: Globals::default(),
            hold: (0..MB_BANDS).map(|_| Lookahead::new(rate)).collect(),
            parallel: None,
            stages: None,
        }
    }
}

/// The settings every band shares, for `m`.
pub(crate) fn globals(m: &Multiband) -> Globals {
    let out = db(m.output_db);
    Globals { solo: m.soloed(), audition: m.auditioned(), keyed: m.keyed(), mix: m.mix.clamp(0.0, 1.0), input: balance(m.input_pan), output: balance(m.pan).map(|v| v * out) }
}

/// The order of each of band `i`'s edges, low and high.
pub(crate) fn orders(m: &Multiband, i: usize) -> (usize, usize) {
    let (low, high) = m.slopes(i);
    (low.order(), high.order())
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
        let mut edge_orders = [4usize; EDGES];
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
            let (low, high) = orders(m, i);
            if lo > 15.0 && (n == 0 || (lo - edges[n - 1]).abs() > 0.5) {
                edges[n] = lo;
                edge_orders[n] = low;
                n += 1;
            }
            owners[n] = Some(i);
            if hi < 20_000.0 && hi < rate * 0.45 {
                edges[n] = hi;
                edge_orders[n] = high;
                n += 1;
            }
        }
        self.audio.configure_slopes(&edges[..n], &edge_orders[..n], rate);
        self.ahead.configure_slopes(&edges[..n], &edge_orders[..n], rate);
        self.key.configure_slopes(&edges[..n], &edge_orders[..n], rate);
        self.owners = owners;
        let deeper = m.mix.clamp(1.0, 2.0);
        for (i, (band, b)) in self.bands.iter_mut().zip(&m.bands).enumerate() {
            band.configure(b, deeper, orders(m, i), rate);
        }
        for (i, hold) in self.hold.iter_mut().enumerate() {
            hold.set(m.lookahead_ms - m.ahead_ms(i), rate);
        }
        self.globals = globals(m);
        self.look.set(m.lookahead_ms, rate);
        if let Some(p) = self.parallel.as_mut() {
            p.configure(&spans[..placed], m, rate);
        }
    }

    pub fn latency(&self) -> usize {
        self.parallel.as_ref().map_or(self.look.latency(), |p| p.latency()) + Stages::latency(&self.stages)
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let g = self.globals;
        if let Some(p) = self.parallel.as_mut() {
            p.process(buf, key, &mut self.bands, self.stages.as_deref_mut(), g);
            return;
        }
        let n = self.audio.edges;
        let ahead = self.look.latency() > 0;
        let keyed = g.keyed && key.is_some();
        let mut segs = [[0.0f32; 2]; SEGMENTS];
        let mut heard = [[0.0f32; 2]; SEGMENTS];
        let mut keys = [[0.0f32; 2]; SEGMENTS];
        for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let input = [f[0] * g.input[0], f[1] * g.input[1]];
            let mut auditioned = None;
            self.audio.split(self.look.push(input), &mut segs);
            if ahead {
                self.ahead.split(input, &mut heard);
            }
            if let Some(k) = key.filter(|_| keyed) {
                self.key.split([k[2 * i], k[2 * i + 1]], &mut keys);
            }
            let mut gaps = [0.0f32; 2];
            let mut parts: [Part; MB_BANDS] = [([0.0; 2], [0.0; 2], [1.0; 2]); MB_BANDS];
            for k in 0..=n {
                let seg = segs[k];
                let owner = self.owners[k];
                let gain = match owner {
                    Some(b) => {
                        let band = &mut self.bands[b];
                        let from_key = band.keyed && keyed;
                        let det = if from_key {
                            keys[k]
                        } else if ahead {
                            heard[k]
                        } else {
                            seg
                        };
                        let raw = match key {
                            Some(key) if from_key => [key[2 * i], key[2 * i + 1]],
                            _ => input,
                        };
                        let det = band.listen(self.hold[b].push(det), raw);
                        if g.audition == Some(b) {
                            auditioned = Some(det);
                        }
                        band.gain(det)
                    }
                    None => [1.0; 2],
                };
                if g.solo.is_some() && owner != g.solo {
                    continue;
                }
                match owner {
                    Some(b) if self.bands[b].mute && g.solo != Some(b) => {}
                    Some(b) => {
                        let band = &self.bands[b];
                        let (work, rest) = split(band.placement, mid_side(seg, band.ms));
                        parts[b] = (work, rest, gain.map(|v| 1.0 + (v - 1.0) * g.mix));
                    }
                    None => gaps = [gaps[0] + seg[0], gaps[1] + seg[1]],
                }
            }
            let y = sum(self.stages.as_deref_mut(), gaps, &parts);
            *f = auditioned.unwrap_or([y[0] * g.output[0], y[1] * g.output[1]]);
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
    use daw_core::fx::MbSlope;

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
        for phase in [MbPhase::Dynamic, MbPhase::Minimum, MbPhase::Linear] {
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
        let mut m = Multiband::default();
        m.bands[0] = DynBand { link: 0.0, ..region(500.0, 2000.0) };
        let input: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 1000.0 * i as f32 / RATE).sin();
            [s, 0.01 * s]
        }).collect();
        let out = run(&m, &input);
        let side = |c: usize| out[48_000..].iter().skip(c).step_by(2).fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(side(0) < 0.5 && (side(1) - 0.01).abs() < 0.002, "{} and {}", side(0), side(1));
        m.bands[0].link = 1.0;
        let linked = run(&m, &input);
        let right = linked[48_000..].iter().skip(1).step_by(2).fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(right < 0.006, "linked, the loud left turns the right down too: {right}");
    }

    #[test]
    fn every_slope_sums_flat_and_free_triggers_listen_elsewhere() {
        let cases = daw_core::fx::MbSlope::ALL.map(|s| (s, daw_core::fx::Oversampling::Off)).into_iter().chain([(daw_core::fx::MbSlope::Db24, daw_core::fx::Oversampling::X2)]);
        for (slope, oversampling) in cases {
            {
                let mut m = Multiband { slope, oversampling, ..Multiband::default() };
                m.bands[0] = DynBand { threshold_db: 0.0, ..region(80.0, 300.0) };
                m.bands[1] = DynBand { threshold_db: 0.0, ..region(2000.0, 6000.0) };
                for freq in [40.0, 150.0, 300.0, 1000.0, 3100.0, 12_000.0] {
                    let out = run(&m, &sine(freq, 0.3, 48_000));
                    let change = to_db(rms(&out[48_000..]) / rms(&sine(freq, 0.3, 24_000)));
                    assert!(change.abs() < 0.1, "{slope:?} {oversampling:?} {freq} Hz: {change} dB");
                }
            }
        }
        let mut m = Multiband::default();
        m.bands[0] = DynBand { free: true, trigger_low: 2000.0, trigger_high: 6000.0, ..region(50.0, 200.0) };
        let low = run(&m, &sine(100.0, 1.0, 48_000));
        assert!(to_db(peak(&low[48_000..])).abs() < 0.2, "it hears nothing up where it listens");
        let mut both: Vec<f32> = sine(100.0, 0.5, 48_000);
        for (v, h) in both.iter_mut().zip(sine(4000.0, 0.5, 48_000)) {
            *v += h;
        }
        let out = run(&m, &both);
        assert!(rms(&out[48_000..]) < rms(&both[48_000..]) * 0.8, "highs where it listens turn the lows down");
    }

    #[test]
    fn mix_past_full_and_oversampling_work_on_the_band() {
        let depth = |mix: f32, oversampling| {
            let mut m = Multiband { mix, oversampling, ..Multiband::default() };
            m.bands[0] = DynBand { range_db: -40.0, ..region(50.0, 200.0) };
            to_db(peak(&run(&m, &sine(100.0, 1.0, 48_000))[48_000..]))
        };
        let (full, double) = (depth(1.0, daw_core::fx::Oversampling::Off), depth(2.0, daw_core::fx::Oversampling::Off));
        assert!(double < full - 4.0, "200% goes further: {full} {double}");
        let over = depth(1.0, daw_core::fx::Oversampling::X2);
        assert!((over - full).abs() < 1.0, "oversampled, it works the same: {full} {over}");
        let m = Multiband { oversampling: daw_core::fx::Oversampling::X4, ..Multiband::default() };
        assert!(MultibandFx::with(&m, RATE).latency() > 0);
        assert_eq!(MultibandFx::with(&Multiband { phase: MbPhase::Linear, ..m }, RATE).latency(), crate::fir::BLOCK + 2048, "linear phase doesn't oversample");
        let dynamic = Multiband { phase: MbPhase::Dynamic, mix: 1.0, ..m };
        let mut d = dynamic;
        d.bands[0] = DynBand { range_db: -40.0, ..region(50.0, 200.0) };
        let out = to_db(peak(&run(&d, &sine(100.0, 1.0, 48_000))[48_000..]));
        assert!(out < -7.0, "dynamic phase oversampled works on the band: {out}");
    }

    #[test]
    fn mute_pan_audition_and_balance_in_every_mode() {
        for phase in [MbPhase::Crossover, MbPhase::Dynamic, MbPhase::Linear] {
            let rest = |b: DynBand| DynBand { threshold_db: 0.0, ..b };
            let mut m = Multiband { phase, ..Multiband::default() };
            m.bands[0] = DynBand { mute: true, ..rest(region(25.0, 500.0)) };
            let lat = MultibandFx::with(&m, RATE).latency();
            let low = run(&m, &sine(110.0, 0.5, 48_000));
            assert!(peak(&low[48_000 + lat..]) < 0.05, "{phase:?}: a muted band is silent");
            let high = run(&m, &sine(5000.0, 0.5, 48_000));
            assert!(peak(&high[48_000 + lat..]) > 0.45, "{phase:?}: the rest plays");

            let mut wide = Multiband { phase, ..Multiband::default() };
            wide.bands[0] = DynBand { pan: -1.0, ..rest(region(25.0, 500.0)) };
            let side: Vec<f32> = sine(110.0, 0.5, 48_000).chunks(2).flat_map(|f| [f[0], -f[0]]).collect();
            assert!(peak(&run(&wide, &side)[48_000 + lat..]) < 0.05, "{phase:?}: panned to the mid, the side goes");
            assert!(peak(&run(&wide, &sine(110.0, 0.5, 48_000))[48_000 + lat..]) > 0.45, "{phase:?}: and the mid stays");

            let mut heard = Multiband { phase, ..Multiband::default() };
            heard.bands[0] = DynBand { audition: true, free: true, trigger_low: 2000.0, trigger_high: 6000.0, ..rest(region(50.0, 200.0)) };
            assert!(peak(&run(&heard, &sine(100.0, 0.5, 48_000))[48_000..]) < 0.05, "{phase:?}: auditioning plays what the detector hears");
            assert!(peak(&run(&heard, &sine(4000.0, 0.5, 48_000))[48_000..]) > 0.4, "{phase:?}");

            let left = Multiband { phase, pan: -1.0, input_pan: 0.0, ..Multiband::default() };
            let out = run(&left, &sine(1000.0, 0.5, 48_000));
            let side_peak = |c: usize| out[48_000..].iter().skip(c).step_by(2).fold(0.0f32, |a, x| a.max(x.abs()));
            assert!(side_peak(0) > 0.45 && side_peak(1) < 1e-4, "{phase:?}: balanced to the left");
        }
    }

    #[test]
    fn each_band_edge_has_its_own_slope() {
        let fall = |slope_high: MbSlope| {
            let mut m = Multiband { phase: MbPhase::Dynamic, ..Multiband::default() };
            m.bands[0] = DynBand { range_db: -40.0, ratio: 100.0, slope_high: Some(slope_high), ..region(50.0, 500.0) };
            to_db(peak(&run(&m, &sine(1000.0, 1.0, 48_000))[48_000..]))
        };
        assert!(fall(MbSlope::Db48) > fall(MbSlope::Db6) + 1.0, "a steep edge reaches less far past it: {} {}", fall(MbSlope::Db48), fall(MbSlope::Db6));
        let mut m = Multiband::default();
        m.bands[0] = DynBand { threshold_db: 0.0, slope_high: Some(MbSlope::Db48), ..region(80.0, 300.0) };
        m.bands[1] = DynBand { threshold_db: 0.0, slope_low: Some(MbSlope::Db12), ..region(2000.0, 6000.0) };
        for freq in [40.0, 300.0, 1000.0, 2000.0, 12_000.0] {
            let change = to_db(rms(&run(&m, &sine(freq, 0.3, 48_000))[48_000..]) / rms(&sine(freq, 0.3, 24_000)));
            assert!(change.abs() < 0.1, "mixed slopes still sum flat at {freq} Hz: {change}");
        }
    }

    #[test]
    fn a_band_hears_only_as_far_ahead_as_it_asks() {
        let onset = |band_ms: f32| {
            let mut m = Multiband { lookahead_ms: 10.0, ..Multiband::default() };
            m.bands[0] = DynBand { range_db: -30.0, ratio: 100.0, knee_db: 0.0, attack_ms: 3.0, lookahead_ms: band_ms, ..region(50.0, 400.0) };
            let mut input = vec![0.0f32; 2 * 9600];
            input[2 * 4800..].copy_from_slice(&sine(200.0, 1.0, 4800));
            let out = run(&m, &input);
            let lat = MultibandFx::with(&m, RATE).latency();
            assert_eq!(lat, 480, "the delay stays the multiband's");
            peak(&out[2 * (4800 + lat)..2 * (4800 + lat + 240)])
        };
        assert!(onset(10.0) < onset(0.0) * 0.5, "looking ahead catches the start: {} {}", onset(10.0), onset(0.0));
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
