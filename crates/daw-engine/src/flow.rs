//! A chain drawn as a graph, ready to run: what each stage hears and through which channels,
//! what plays at the output, a buffer for each stage's sound on every channel, delays lining up
//! paths with different latency, and each stage's pin connector.

use crate::graph::{Buffer, Delay, MAX_BLOCK, Stage};
use daw_core::chans::{ChanBits, ChanMap, channels, first};
use daw_core::flow::{From, outputs, sources};
use crate::processor::{FlowTap, FLOW_SLOTS};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Extra views of signals that differ from a stage's stereo output.
/// A route uses one-based engine slot indices, zero for input or output.
pub(crate) struct Routes {
    taps: Box<[(AtomicU32, FlowTap)]>,
    count: AtomicUsize,
}

fn route_key(from: usize, to: usize) -> u32 {
    if from > FLOW_SLOTS || to > FLOW_SLOTS { return u32::MAX; }
    ((from as u32) << 16) | to as u32
}

impl Default for Routes {
    fn default() -> Self {
        Self { taps: (0..FLOW_SLOTS * 2).map(|_| Default::default()).collect(), count: AtomicUsize::new(0) }
    }
}

impl Routes {
    pub(crate) fn writer(&self) -> RouteWriter<'_> {
        RouteWriter { routes: self, used: 0 }
    }

    pub(crate) fn tap(&self, from: usize, to: usize) -> Option<&FlowTap> {
        self.find(route_key(from, to))
    }

    pub(crate) fn joined_peak(&self, to: usize) -> Option<f32> {
        if to > FLOW_SLOTS { return None; }
        self.find(JOIN | to as u32).map(FlowTap::take_peak)
    }

    fn find(&self, key: u32) -> Option<&FlowTap> {
        let n = self.count.load(Ordering::Acquire);
        self.taps[..n].iter().find(|(id, _)| id.load(Ordering::Acquire) == key)
            .map(|(_, tap)| tap)
    }
}

// A separate key space for the post-sum segment into a slot or Output.
const JOIN: u32 = 1 << 31;

pub(crate) struct RouteWriter<'a> {
    routes: &'a Routes,
    used: usize,
}

impl RouteWriter<'_> {
    pub(crate) fn finish(self) {
        self.routes.count.store(self.used, Ordering::Release);
    }

    // Peak of the actual summed samples. Per-branch peaks can occur at
    // different times or have opposite polarity, so adding them is inaccurate.
    fn joined(&mut self, route: u32, buf: &[f32], own: &[Buffer], pairs: usize) {
        if route == u32::MAX { return; }
        let Some((id, tap)) = self.routes.taps.get(self.used) else { return };
        let mut peak = 0_f32;
        for p in 0..pairs {
            if let Some(samples) = pair(buf, own, p) {
                for &x in samples {
                    if x.abs() > peak.abs() && x.is_finite() { peak = x; }
                }
            }
        }
        // Reusing a tap after changing the graph must not carry an old clip.
        let key = JOIN | (route & 0xffff);
        if id.load(Ordering::Relaxed) != key { tap.take_peak(); }
        tap.publish_peak(peak);
        id.store(key, Ordering::Release);
        self.used += 1;
    }

    /// Measure this tap after compensation, before it mixes with the next
    /// one. Sum any channels sharing a destination before measuring peaks.
    fn capture(&mut self, key: u32, src: &[Buffer], map: Option<&ChanMap>, len: usize) {
        if key == u32::MAX || len < 2 { return; }
        let Some((id, tap)) = self.routes.taps.get(self.used) else { return; };
        let frames = len / 2;
        let mut wave = [0.0_f32; 32];
        let width = (2 * src.len()).min(ChanBits::BITS as usize);
        for d in 0..width {
            let mask = map.map_or(1_u128 << d, |m| m.get(d)) & first(width);
            if mask == 0 { continue; }
            let channel = mask.trailing_zeros() as usize;
            let rest = mask & (mask - 1);
            let main = &src[channel / 2];
            for (i, peak) in wave.iter_mut().enumerate() {
                let start = i * frames / 32;
                let end = ((i + 1) * frames / 32).max(start + 1);
                for frame in start..end {
                    let mut sample = main[2 * frame + channel % 2];
                    for c in channels(rest) { sample += src[c / 2][2 * frame + c % 2]; }
                    if sample.abs() > peak.abs() && sample.is_finite() { *peak = sample; }
                }
            }
        }
        if id.load(Ordering::Relaxed) != key { tap.take_peak(); }
        tap.publish_wave(wave);
        id.store(key, Ordering::Release);
        self.used += 1;
    }
}

/// One sound a stage hears: a stage's output, or the chain's input at `from == stages`.
pub struct Tap {
    from: usize,
    route: u32,
    gain: f32,
    /// For each channel heard, the source's channels feeding it; each its own with none.
    chans: Option<ChanMap>,
    /// One for each pair, when this path waits for a slower one.
    delay: Option<Box<[Delay]>>,
}

/// A stage's pin connector, with how many pins it has each way.
struct StagePins {
    ins_of: ChanMap,
    /// For each channel, the output pins playing to it.
    outs_to: ChanMap,
    ins: usize,
    outs: usize,
}

pub struct Flow {
    /// Whether the chain is a graph: without, it's a plain line whose stages only have pins.
    graph: bool,
    inputs: Box<[Box<[Tap]>]>,
    outs: Box<[Tap]>,
    pairs: usize,
    /// Each stage's output, then the chain's input, `pairs` buffers each.
    bufs: Box<[Buffer]>,
    /// A delayed tap's sound, on every pair.
    scratch: Box<[Buffer]>,
    pins: Box<[Option<StagePins>]>,
    /// What a stage with pins heard, kept for the channels its outputs leave alone.
    held: Box<[Buffer]>,
}

/// Sources with their gains and channels.
type Taps = Vec<(usize, f32, Option<ChanMap>)>;

fn add(taps: &mut Taps, from: usize, gain: f32, chans: Option<ChanMap>) {
    match taps.iter_mut().find(|t| t.0 == from && t.2 == chans) {
        Some(t) => t.1 += gain,
        None => taps.push((from, gain, chans)),
    }
}

fn taps(list: Taps, staged: &[usize], to: usize) -> Box<[Tap]> {
    list.into_iter().map(|(from, gain, chans)| Tap {
        from, gain, chans, delay: None,
        route: route_key(staged.get(from).map_or(0, |slot| slot + 1), to),
    }).collect()
}

/// The slots that have a stage, in order, for a chain.
pub fn staged(chain: &[(usize, Stage)]) -> Vec<usize> {
    chain.iter().map(|(k, _)| *k).collect()
}

/// What each stage hears and what reaches the output, as (source, gain, channels), for `slots`
/// whose stages sit at `staged`. A source of `staged.len()` is the chain's input.
fn plan(slots: &[daw_core::FxSlot], staged: &[usize]) -> (Vec<Taps>, Taps) {
    let n = staged.len();
    let mut heard: Vec<Taps> = Vec::with_capacity(slots.len());
    let mut out_of: Vec<Taps> = Vec::with_capacity(slots.len());
    for k in 0..slots.len() {
        let mut h = Vec::new();
        for (f, l) in sources(slots, k) {
            let g = daw_core::mix::db_to_gain(l.gain_db);
            match f {
                From::Input => add(&mut h, n, g, l.chans.clone()),
                From::Slot(j) => out_of[j].iter().for_each(|(s, x, c)| add(&mut h, *s, x * g, ChanMap::after(l.chans.as_ref(), c.as_ref()))),
            }
        }
        out_of.push(match staged.iter().position(|j| *j == k) {
            Some(i) => vec![(i, 1.0, None)],
            None => h.clone(),
        });
        heard.push(h);
    }
    let mut outs = Vec::new();
    for (k, o) in outputs(slots).into_iter().enumerate() {
        if o {
            let g = daw_core::mix::db_to_gain(slots[k].out_gain_db);
            out_of[k].iter().for_each(|(s, x, c)| add(&mut outs, *s, x * g, ChanMap::after(slots[k].out_chans.as_ref(), c.as_ref())));
        }
    }
    (staged.iter().map(|k| std::mem::take(&mut heard[*k])).collect(), outs)
}

/// How many pins a stage has each way: two for a built-in, the chain's width for a plugin.
fn pin_counts(stage: &Stage, width: usize) -> usize {
    match stage {
        Stage::Plugin { .. } => width,
        _ => 2,
    }
}

/// The running graph for `slots`, whose stages `chain` holds on `pairs` channel pairs, or `None`
/// for a plain line with no pin connectors. Slots without a stage, as bypassed built-ins are,
/// pass on what they hear.
pub fn build(slots: &[daw_core::FxSlot], chain: &[(usize, Stage)], pairs: usize) -> Option<Box<Flow>> {
    let graph = !daw_core::flow::is_plain(slots);
    let pairs = pairs.max(1);
    let pins: Box<[Option<StagePins>]> = chain
        .iter()
        .map(|(k, stage)| {
            let n = pin_counts(stage, pairs * 2);
            slots.get(*k).and_then(|s| s.pins.as_ref()).map(|p| StagePins { ins_of: p.ins.clone(), outs_to: p.outs.flipped(), ins: n, outs: n })
        })
        .collect();
    let pinned = pins.iter().any(Option::is_some);
    if !graph && !pinned {
        return None;
    }
    let n = chain.len();
    let (inputs, outs) = if graph {
        let staged = staged(chain);
        let (heard, outs) = plan(slots, &staged);
        (heard.into_iter().zip(&staged).map(|(list, slot)| taps(list, &staged, slot + 1)).collect(), taps(outs, &staged, 0))
    } else {
        (Box::default(), Box::default())
    };
    let room = |k: usize| vec![[0.0; MAX_BLOCK * 2]; k].into_boxed_slice();
    Some(Box::new(Flow {
        graph,
        inputs,
        outs,
        pairs,
        bufs: room(if graph { (n + 1) * pairs } else { 0 }),
        scratch: room(if graph { pairs } else { 0 }),
        held: room(if pinned { pairs } else { 0 }),
        pins,
    }))
}

/// Every tap's gain in the order [`Flow::set_gains`] takes them, for a chain whose cables
/// differ from the running one's only in level.
pub fn gains(slots: &[daw_core::FxSlot], staged: &[usize]) -> Option<Box<[f32]>> {
    if daw_core::flow::is_plain(slots) {
        return None;
    }
    let (heard, outs) = plan(slots, staged);
    Some(heard.iter().flatten().chain(&outs).map(|t| t.1).collect())
}

fn delay(frames: usize, pairs: usize) -> Option<Box<[Delay]>> {
    (frames > 0).then(|| {
        (0..pairs)
            .map(|_| {
                let mut d = Delay::frames(frames);
                d.set_len(frames);
                d
            })
            .collect()
    })
}

fn line_up(taps: &mut [Tap], ready: &[usize], pairs: usize) -> usize {
    let most = taps.iter().map(|t| ready[t.from]).max().unwrap_or(0);
    for t in taps {
        t.delay = delay(most - ready[t.from], pairs);
    }
    most
}

/// Pair `p` of a chain's channels: its main buffer, then its pairs past 1/2.
fn pair<'a>(buf: &'a [f32], own: &'a [Buffer], p: usize) -> Option<&'a [f32]> {
    if p == 0 { Some(buf) } else { own.get(p - 1).map(|b| &b[..buf.len()]) }
}

fn pair_mut<'a>(buf: &'a mut [f32], own: &'a mut [Buffer], p: usize) -> Option<&'a mut [f32]> {
    let len = buf.len();
    if p == 0 { Some(buf) } else { own.get_mut(p - 1).map(|b| &mut b[..len]) }
}

/// Add channel `c` of `src` (pairs of interleaved frames) into channel `d` of `dst`, scaled.
fn mix_chan(dst: &mut [f32], d: usize, src: &[f32], c: usize, gain: f32) {
    for (o, s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src.as_chunks::<2>().0) {
        o[d & 1] += s[c & 1] * gain;
    }
}

/// The channels set in `bits` below `width`.
fn bits(bits: ChanBits, width: usize) -> impl Iterator<Item = usize> {
    channels(bits & first(width))
}

/// Replace each stage's latency with the arrival time of its input.
pub fn serial_offsets(latency: &mut [usize]) -> usize {
    let mut at = 0;
    for delay in latency {
        at += std::mem::replace(delay, at);
    }
    at
}

impl Flow {
    /// Preserve parallel-branch compensation for routes with unchanged endpoints.
    pub fn carry_delays(&mut self, old: &mut Self) {
        if self.pairs != old.pairs || self.inputs.len() != old.inputs.len() { return; }
        let inputs = self.inputs.iter_mut().chain([&mut self.outs]);
        let previous = old.inputs.iter_mut().chain([&mut old.outs]);
        for (taps, prior) in inputs.zip(previous) {
            for tap in taps.iter_mut().filter(|t| t.delay.is_some()) {
                if let Some(prev) = prior.iter_mut().find(|t| t.from == tap.from && t.chans == tap.chans)
                    && let (Some(new), Some(old)) = (&mut tap.delay, &mut prev.delay)
                    && new.len() == old.len() && new.first().map(Delay::latency) == old.first().map(Delay::latency)
                {
                    std::mem::swap(new, old);
                }
            }
        }
    }

    /// Take new levels for every tap, as [`gains`] lists them.
    pub fn set_gains(&mut self, gains: &[f32]) {
        for (t, g) in self.inputs.iter_mut().flat_map(|i| i.iter_mut()).chain(self.outs.iter_mut()).zip(gains) {
            t.gain = *g;
        }
    }

    /// Delay the paths that reach each stage and the output sooner, given each stage's
    /// latency, and return the latency from the chain's input to its output.
    pub fn align(&mut self, latency: &mut [usize]) -> usize {
        if !self.graph {
            return serial_offsets(latency);
        }
        let n = self.inputs.len();
        let mut ready = vec![0usize; n + 1];
        for i in 0..n {
            let input = line_up(&mut self.inputs[i], &ready, self.pairs);
            ready[i] = input + latency.get_mut(i).map_or(0, |delay| std::mem::replace(delay, input));
        }
        line_up(&mut self.outs, &ready, self.pairs)
    }

    /// Keep the chain's input, before the first stage runs.
    pub fn start(&mut self, buf: &[f32], own: &[Buffer]) {
        if self.graph {
            let n = self.inputs.len();
            self.keep(n, buf, own);
        }
    }

    /// Fill the chain's channels with what stage `stage` hears, or with the output for `None`.
    #[cfg(test)]
    pub fn gather(&mut self, stage: Option<usize>, buf: &mut [f32], own: &mut [Buffer]) {
        self.gather_watched(stage, buf, own, None)
    }

    pub(crate) fn gather_watched(&mut self, stage: Option<usize>, buf: &mut [f32], own: &mut [Buffer], mut routes: Option<&mut RouteWriter<'_>>) {
        if !self.graph {
            return;
        }
        let Flow { inputs, outs, bufs, scratch, pairs, .. } = self;
        let pairs = *pairs;
        let taps = match stage {
            Some(i) => &mut inputs[i][..],
            None => &mut outs[..],
        };
        let len = buf.len();
        for p in 0..pairs {
            if let Some(d) = pair_mut(buf, own, p) {
                d.fill(0.0);
            }
        }
        for t in taps.iter_mut() {
            let from = &bufs[t.from * pairs..(t.from + 1) * pairs];
            let src: &[Buffer] = match t.delay.as_mut() {
                Some(ds) => {
                    for ((s, f), d) in scratch.iter_mut().zip(from).zip(ds.iter_mut()) {
                        s[..len].copy_from_slice(&f[..len]);
                        d.run(&mut s[..len]);
                    }
                    scratch
                }
                None => from,
            };
            if let Some(writer) = routes.as_deref_mut()
                && (pairs > 1 || t.chans.is_some() || t.delay.is_some()) {
                writer.capture(t.route, src, t.chans.as_ref(), len);
            }
            match &t.chans {
                None => {
                    for (p, s) in src.iter().enumerate() {
                        if let Some(d) = pair_mut(buf, own, p) {
                            for (o, x) in d.iter_mut().zip(&s[..len]) {
                                *o += x * t.gain;
                            }
                        }
                    }
                }
                Some(m) => {
                    for d in 0..pairs * 2 {
                        let Some(dst) = pair_mut(buf, own, d / 2) else { continue };
                        for c in bits(m.get(d), pairs * 2) {
                            mix_chan(dst, d, &src[c / 2][..len], c, t.gain);
                        }
                    }
                }
            }
        }
        if taps.len() > 1 && let Some(writer) = routes {
            writer.joined(taps[0].route, buf, own, pairs);
        }
    }

    /// Keep stage `stage`'s output for the stages after it.
    pub fn keep(&mut self, stage: usize, buf: &[f32], own: &[Buffer]) {
        if !self.graph {
            return;
        }
        let len = buf.len();
        for p in 0..self.pairs {
            if let Some(s) = pair(buf, own, p) {
                self.bufs[stage * self.pairs + p][..len].copy_from_slice(s);
            }
        }
    }

    /// Whether stage `stage` has a pin connector.
    pub fn has_pins(&self, stage: usize) -> bool {
        self.pins.get(stage).is_some_and(Option::is_some)
    }

    /// Pair `p` of what the stage with pins now running heard, `len` samples of it.
    pub fn held(&self, p: usize, len: usize) -> Option<&[f32]> {
        self.held.get(p).map(|h| &h[..len])
    }

    /// Before stage `stage` runs, give each of its input pins the channels its pin connector
    /// takes, keeping what it heard.
    pub fn pins_in(&mut self, stage: usize, buf: &mut [f32], own: &mut [Buffer]) {
        let Some(Some(sp)) = self.pins.get(stage) else { return };
        let len = buf.len();
        let width = self.pairs * 2;
        for (p, h) in self.held.iter_mut().enumerate() {
            match pair(buf, own, p) {
                Some(s) => h[..len].copy_from_slice(s),
                None => h[..len].fill(0.0),
            }
        }
        for p in 0..width {
            let Some(dst) = pair_mut(buf, own, p / 2) else { continue };
            for f in dst.as_chunks_mut::<2>().0 {
                f[p & 1] = 0.0;
            }
            if p >= sp.ins {
                continue;
            }
            for c in bits(sp.ins_of.get(p), width) {
                mix_chan(dst, p, &self.held[c / 2][..len], c, 1.0);
            }
        }
    }

    /// After stage `stage` runs, play its output pins to the channels its pin connector says,
    /// the channels none plays to keeping what the stage heard.
    pub fn pins_out(&mut self, stage: usize, buf: &mut [f32], own: &mut [Buffer]) {
        let Some(Some(sp)) = self.pins.get(stage) else { return };
        let len = buf.len();
        let width = self.pairs * 2;
        for c in 0..width {
            let from = sp.outs_to.get(c) & first(sp.outs);
            if from == 0 {
                continue;
            }
            let h = &mut self.held[c / 2][..len];
            for f in h.as_chunks_mut::<2>().0 {
                f[c & 1] = 0.0;
            }
            for q in bits(from, width) {
                if let Some(src) = pair(buf, own, q / 2) {
                    mix_chan(h, c, src, q, 1.0);
                }
            }
        }
        for (p, h) in self.held.iter().enumerate() {
            if let Some(d) = pair_mut(buf, own, p) {
                d.copy_from_slice(&h[..len]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::FxSlot;
    use daw_core::chans::Pins;
    use daw_core::flow::{branch, set_chans};
    use daw_core::fx::Builtin;

    fn utility(gain_db: f32) -> FxSlot {
        let mut b = Builtin::new("Utility").unwrap();
        b.set(0, gain_db);
        FxSlot::builtin(b)
    }

    fn stages(slots: &[FxSlot]) -> Vec<(usize, Stage)> {
        slots.iter().enumerate().map(|(k, s)| (k, Stage::Builtin(daw_dsp::Fx::new(s.builtin.as_ref().unwrap(), 48_000.0, 120.0)))).collect()
    }

    #[test]
    fn parallel_paths_sum_at_the_output_and_bypassed_slots_pass_their_sound_on() {
        let mut slots = vec![utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let chain: Vec<(usize, Stage)> = vec![(0, Stage::Builtin(daw_dsp::Fx::new(slots[0].builtin.as_ref().unwrap(), 48_000.0, 120.0)))];
        let mut f = build(&slots, &chain, 1).unwrap();
        assert_eq!(f.align(&mut [0]), 0);
        let mut buf = [0.5f32; 8];
        f.start(&buf, &[]);
        f.gather(Some(0), &mut buf, &mut []);
        f.keep(0, &buf, &[]);
        f.gather(None, &mut buf, &mut []);
        assert_eq!(buf, [1.0; 8], "the second slot has no stage, so it passes the input on beside the first");
    }

    #[test]
    fn output_trim_mixes_after_a_split_without_changing_the_other_send() {
        let mut slots = vec![utility(0.0), utility(0.0)];
        FxSlot::number(&mut slots);
        slots[0].out = true;
        slots[0].out_gain_db = -6.0206;
        let chain = stages(&slots);
        let mut f = build(&slots, &chain, 1).unwrap();
        f.align(&mut [0, 0]);
        let mut buf = [0.5; 8];
        f.keep(0, &buf, &[]);
        f.gather(Some(1), &mut buf, &mut []);
        assert_eq!(buf, [0.5; 8], "the second effect still hears the full signal");
        f.keep(1, &buf, &[]);
        f.gather(None, &mut buf, &mut []);
        assert!((buf[0] - 0.75).abs() < 1e-6);

        slots[0].out_gain_db = daw_core::mix::MIN_DB;
        let levels = gains(&slots, &staged(&chain)).unwrap();
        assert_no_alloc::assert_no_alloc(|| {
            f.set_gains(&levels);
            f.gather(None, &mut buf, &mut []);
        });
        assert_eq!(buf, [0.5; 8], "muting the direct return leaves the other lane");
    }

    #[test]
    fn a_path_with_less_latency_waits_for_the_other() {
        let mut slots = vec![utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let mut f = build(&slots, &stages(&slots), 2).unwrap();
        assert_eq!(f.align(&mut [3, 0]), 3);
        assert!(f.outs.iter().any(|t| t.from == 1 && t.delay.as_ref().is_some_and(|d| d.len() == 2 && d[0].latency() == 3)), "each pair waits");
        assert!(f.outs.iter().any(|t| t.from == 0 && t.delay.is_none()));
    }

    /// Four channels as a main pair and one more, each channel's frames all `v[c]`.
    fn four(v: [f32; 4]) -> ([f32; 8], [Buffer; 1]) {
        let mut own = [[0.0; MAX_BLOCK * 2]];
        for f in own[0][..8].as_chunks_mut::<2>().0 {
            *f = [v[2], v[3]];
        }
        ([v[0], v[1], v[0], v[1], v[0], v[1], v[0], v[1]], own)
    }

    fn read(buf: &[f32], own: &[Buffer]) -> [f32; 4] {
        [buf[0], buf[1], own[0][0], own[0][1]]
    }

    #[test]
    fn a_link_routes_the_channels_its_map_says_on_every_pair() {
        let mut slots = vec![utility(0.0), utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let mut swap = ChanMap::default();
        for (d, c) in [(0, 3), (1, 2), (2, 0), (3, 0)] {
            swap.set(d, c, true);
        }
        set_chans(&mut slots, From::Slot(0), 1, Some(swap));
        let mut f = build(&slots, &stages(&slots), 2).unwrap();
        f.align(&mut [0, 0, 0]);
        let (mut buf, mut own) = four([1.0, 2.0, 3.0, 4.0]);
        f.start(&buf, &own);
        f.gather(Some(0), &mut buf, &mut own);
        f.keep(0, &buf, &own);
        f.gather(Some(1), &mut buf, &mut own);
        assert_eq!(read(&buf, &own), [4.0, 3.0, 1.0, 1.0], "4 into 1, 3 into 2, 1 into both 3 and 4");
        f.keep(1, &buf, &own);
        let (b2, o2) = four([1.0, 2.0, 3.0, 4.0]);
        let (mut b3, mut o3) = (b2, o2);
        f.gather(Some(2), &mut b3, &mut o3);
        f.keep(2, &b3, &o3);
        f.gather(None, &mut buf, &mut own);
        assert_eq!(read(&buf, &own), [5.0, 5.0, 4.0, 5.0], "the swapped path and the straight one sum at the output");
    }

    #[test]
    fn a_watched_join_measures_clipping_and_cancellation_after_lane_gain() {
        let mut slots = vec![utility(0.)];
        branch(&mut slots, From::Input, utility(0.));
        slots[1].out_gain_db = -6.0206;
        let mut f = build(&slots, &stages(&slots), 1).unwrap();
        let routes = Routes::default();
        let mut buf = [0.75; 32];
        f.keep(0, &buf, &[]);
        for (level, expected) in [(0.75, 1.125_f32), (-1.5, 0.)] {
            buf.fill(level);
            f.keep(1, &buf, &[]);
            assert_no_alloc::assert_no_alloc(|| {
                let mut writer = routes.writer();
                f.gather_watched(None, &mut buf, &mut [], Some(&mut writer));
                writer.finish();
            });
            assert!((routes.joined_peak(0).unwrap() - expected).abs() < 1e-5);
            assert!(routes.joined_peak(1).is_none());
        }
    }

    #[test]
    fn watched_route_uses_delayed_mapped_audio_without_allocating() {
        let mut slots = vec![utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let mut map = ChanMap::default();
        map.put(0, (1 << 2) | (1 << 3));
        slots[1].out_chans = Some(map);
        let mut f = build(&slots, &stages(&slots), 2).unwrap();
        f.align(&mut [3, 0]);
        let (mut buf, mut own) = four([0.9, 0.9, -0.5, 0.25]);
        f.keep(1, &buf, &own);
        let routes = Routes::default();
        assert_no_alloc::assert_no_alloc(|| {
            let mut writer = routes.writer();
            f.gather_watched(None, &mut buf, &mut own, Some(&mut writer));
            writer.finish();
        });
        let tap = routes.tap(2, 0).unwrap();
        let wave = tap.waveform();
        assert_eq!(tap.take_peak(), -0.25);
        assert_eq!(wave[..24], [0.0; 24]);
        assert_eq!(wave[24..], [-0.25; 8]);
        assert_eq!(buf[6], -0.25);
    }

    #[test]
    fn a_pin_connector_feeds_its_pins_and_passes_the_channels_it_leaves() {
        let mut slots = vec![utility(0.0)];
        let mut pins = Pins::straight(2, 2);
        pins.ins = ChanMap::default();
        pins.ins.set(0, 2, true);
        pins.ins.set(1, 3, true);
        pins.outs = ChanMap::default();
        pins.outs.set(0, 2, true);
        pins.outs.set(1, 3, true);
        slots[0].pins = Some(pins);
        let chain = stages(&slots);
        let mut f = build(&slots, &chain, 2).expect("a plain line with pins still runs through a flow");
        assert!(!f.graph);
        let (mut buf, mut own) = four([1.0, 2.0, 3.0, 4.0]);
        f.pins_in(0, &mut buf, &mut own);
        assert_eq!(read(&buf, &own), [3.0, 4.0, 0.0, 0.0], "the pins hear 3 and 4");
        for x in buf.iter_mut() {
            *x *= 10.0;
        }
        f.pins_out(0, &mut buf, &mut own);
        assert_eq!(read(&buf, &own), [1.0, 2.0, 30.0, 40.0], "they play back onto 3 and 4, and 1 and 2 pass by");
    }

    #[test]
    fn pins_and_cables_reach_past_channel_16_without_allocating() {
        let pairs = 20;
        let mut slots = vec![utility(0.0), utility(0.0)];
        let mut pins = Pins::straight(2, 2);
        pins.ins.put(0, 1 << 33);
        pins.outs.put(0, 1 << 37);
        slots[0].pins = Some(pins);
        branch(&mut slots, From::Input, utility(0.0));
        let mut m = ChanMap::straight(pairs * 2);
        m.put(30, 1 << 39);
        set_chans(&mut slots, From::Slot(0), 1, Some(m));
        let mut f = build(&slots, &stages(&slots), pairs).unwrap();
        f.align(&mut [0, 0, 0]);
        let mut buf = [0.0f32; 8];
        let mut own = vec![[0.0f32; MAX_BLOCK * 2]; pairs - 1];
        let fill = |buf: &mut [f32; 8], own: &mut [Buffer]| {
            for c in 0..pairs * 2 {
                let b = if c < 2 { &mut buf[..] } else { &mut own[c / 2 - 1][..8] };
                for fr in b.as_chunks_mut::<2>().0 {
                    fr[c & 1] = c as f32 + 1.0;
                }
            }
        };
        let read = |buf: &[f32; 8], own: &[Buffer], c: usize| if c < 2 { buf[c] } else { own[c / 2 - 1][c & 1] };
        fill(&mut buf, &mut own);
        assert_no_alloc::assert_no_alloc(|| {
            f.start(&buf, &own);
            f.gather(Some(0), &mut buf, &mut own);
            f.pins_in(0, &mut buf, &mut own);
        });
        assert_eq!((read(&buf, &own, 0), read(&buf, &own, 1), read(&buf, &own, 33)), (34.0, 2.0, 0.0), "pin 1 hears channel 34");
        assert_no_alloc::assert_no_alloc(|| f.pins_out(0, &mut buf, &mut own));
        assert_eq!((read(&buf, &own, 37), read(&buf, &own, 0), read(&buf, &own, 1)), (34.0, 1.0, 2.0), "pin 1 plays to channel 38, and 1 passes by");
        f.keep(0, &buf, &own);
        assert_no_alloc::assert_no_alloc(|| f.gather(Some(1), &mut buf, &mut own));
        assert_eq!((read(&buf, &own, 30), read(&buf, &own, 29)), (40.0, 30.0), "the cable feeds channel 31 from 40 and leaves 30 as it was");
    }

    #[test]
    fn an_output_map_sends_a_slot_to_the_channels_it_names() {
        let mut slots = vec![utility(0.0)];
        let mut m = ChanMap::default();
        m.set(2, 0, true);
        m.set(3, 1, true);
        slots[0].out_chans = Some(m);
        let mut f = build(&slots, &stages(&slots), 2).unwrap();
        f.align(&mut [0]);
        let (mut buf, mut own) = four([1.0, 2.0, 3.0, 4.0]);
        f.start(&buf, &own);
        f.gather(Some(0), &mut buf, &mut own);
        f.keep(0, &buf, &own);
        f.gather(None, &mut buf, &mut own);
        assert_eq!(read(&buf, &own), [0.0, 0.0, 1.0, 2.0]);
    }
}
