//! Audio items played stretched or pitch shifted live, as REAPER plays them: Signalsmith Stretch
//! follows an item's [`Warp`] block by block, and a rate change that lets the pitch follow it
//! is resampled. Stretchers are made off the audio thread and lent to items as they play.
//!
//! An item's source is read ahead by the stretcher's latency, so what comes out lines up with
//! the timeline and needs no compensating. A stretcher starts its output latency before the
//! item does, so the item starts on time and in phase; landing inside an item, it's primed by
//! working out that latency's worth of sound at once.

use crate::graph::MAX_BLOCK;
use daw_core::{ItemId, Warp};
use daw_media::{Clip, PAGE};
use signalsmith_stretch::Stretch;
use std::sync::{Arc, LazyLock, Mutex};

/// The most source frames a stretcher takes in one step, past its preroll.
const SPAN: usize = MAX_BLOCK * 24;

/// A stretcher's delays at a sample rate, and the source it's primed with, in frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Latency {
    pub input: usize,
    pub output: usize,
    pub preroll: usize,
}

/// The delays of the stretcher every live item uses, at `rate`.
pub fn latency(rate: u32) -> Latency {
    static KNOWN: Mutex<Vec<(u32, Latency)>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap();
    if let Some(&(_, l)) = known.iter().find(|k| k.0 == rate) {
        return l;
    }
    let st = Stretch::preset_default(2, rate);
    let l = Latency { input: st.input_latency(), output: st.output_latency(), preroll: (rate as f64 * 0.15).ceil() as usize };
    known.push((rate, l));
    l
}

/// A stretcher and the buffer its input is read into, lent to one item at a time.
pub struct Voice {
    st: Stretch,
    rate: u32,
    input: Box<[f32]>,
}

impl Voice {
    /// Allocates: make it off the audio thread.
    pub fn new(rate: u32) -> Box<Voice> {
        let l = latency(rate);
        Box::new(Voice { st: Stretch::preset_default(2, rate), rate, input: vec![0.0; (l.preroll + SPAN) * 2].into_boxed_slice() })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Stretch,
    Resample,
}

/// How an item's timeline maps to its source, for reading the right part of the source ahead.
#[derive(Clone, Debug)]
pub struct Map {
    pub warp: Arc<Warp>,
    /// Frames of the stretched take before it repeats, for a looped item.
    pub period: Option<f64>,
    pub rate: f64,
    /// Source frames read either side of what plays.
    pub margin: i64,
}

impl Map {
    /// Frames along the stretched take that timeline frame `t` plays, for an item starting at
    /// `start` that is `offset` frames into its take.
    fn take(&self, t: i64, (start, offset): (i64, i64)) -> f64 {
        let p = (offset + t - start) as f64;
        match self.period {
            Some(per) if p >= 0.0 && per > 0.0 => p.rem_euclid(per),
            _ => p,
        }
    }

    /// The source frame that plays `q` frames along the stretched take.
    fn source(&self, q: f64) -> f64 {
        self.warp.source_at(q / self.rate) * self.rate
    }

    fn speed(&self, q: f64) -> f64 {
        self.warp.speed_at(q / self.rate)
    }

    fn transpose(&self, q: f64) -> f32 {
        self.warp.transpose_at(q / self.rate) as f32
    }
}

/// The source frames an item reads to play timeline frames `a` to `b`, given how its timeline
/// maps to its source when it's stretched.
pub fn source_range(map: Option<&Map>, (start, offset): (i64, i64), (a, b): (i64, i64), frames: usize) -> (usize, usize) {
    let Some(m) = map else { return ((offset + a - start).max(0) as usize, (offset + b - start).max(0) as usize) };
    if m.period.is_some() {
        return (0, frames);
    }
    let (x, y) = (m.source(m.take(a, (start, offset))), m.source(m.take(b, (start, offset))));
    let (lo, hi) = (x.min(y).floor() as i64 - m.margin, x.max(y).ceil() as i64 + m.margin);
    (lo.max(0) as usize, hi.max(0) as usize)
}

/// A stretched or pitch shifted item's playing state, kept from graph to graph.
pub struct Live {
    pub item: ItemId,
    pub map: Map,
    mode: Mode,
    lat: Latency,
    /// What the sound depends on: the warp, where the take starts on the timeline, the loop and
    /// the clip.
    key: u64,
    /// Where the graph this one replaces had the item among its track's items, set by the engine.
    pub from: Option<usize>,
    voice: Option<Box<Voice>>,
    /// The timeline frame the voice's output carries on from, or `None` until it's primed.
    next: Option<i64>,
    /// The source frame its input has reached.
    head: i64,
    /// Source frames per output frame it was fed at last.
    speed: f64,
    /// The `key` the voice's sound follows.
    played: u64,
}

impl Live {
    /// How `item` plays along `warp` at `rate`, from `clip`, `period` frames of stretched take
    /// before it repeats when it loops.
    pub fn new(item: ItemId, warp: Warp, rate: f64, period: Option<f64>, (start, offset): (i64, i64), clip: &Arc<Clip>) -> Box<Live> {
        let bent = warp.bend.points.iter().any(|p| p.value != 0.0);
        let mode = if !warp.preserve_pitch && warp.semitones == 0.0 && !bent { Mode::Resample } else { Mode::Stretch };
        if mode == Mode::Resample {
            LazyLock::force(&KERNEL);
        }
        let lat = latency(rate as u32);
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        for v in [warp.key(), (start - offset) as u64, period.map_or(u64::MAX, f64::to_bits), Arc::as_ptr(clip) as usize as u64] {
            h.put(v);
        }
        let margin = (lat.preroll + lat.input + lat.output * 4) as i64;
        Box::new(Live { item, map: Map { warp: Arc::new(warp), period, rate, margin }, mode, lat, key: h.0, from: None, voice: None, next: None, head: 0, speed: 1.0, played: 0 })
    }

    /// Frames before the item starts that its stretcher runs, to start on time.
    pub fn lead(&self) -> i64 {
        if self.mode == Mode::Stretch { self.lat.output as i64 } else { 0 }
    }

    pub fn stretches(&self) -> bool {
        self.mode == Mode::Stretch
    }

    /// Carry on from `old`, this item's state in the graph being replaced: its stretcher keeps
    /// playing, and a change in what it plays crossfades on the next block.
    pub fn take_over(&mut self, old: &mut Live) {
        if old.voice.is_none() || self.voice.is_some() {
            return;
        }
        self.voice = old.voice.take();
        (self.next, self.head, self.speed, self.played) = (old.next, old.head, old.speed, old.played);
    }

    /// Give its stretcher back to `pool` while it isn't playing, if there's room for it there.
    pub fn idle(&mut self, pool: &mut Vec<Box<Voice>>) {
        if pool.len() < pool.capacity()
            && let Some(v) = self.voice.take()
        {
            pool.push(v);
            self.next = None;
        }
    }

    /// The stretcher it holds, to go back to the engine with its graph.
    pub fn reclaim(&mut self) -> Option<Box<Voice>> {
        self.voice.take()
    }

    /// Play the block from timeline frame `pos` to `stop` of an item spanning `start` to `end`,
    /// `offset` frames into its take, writing frame `t` at `out[(t - pos) * 2]`. Returns the
    /// frames it wrote. Stretchers come from `pool` and go back to it.
    pub fn play(&mut self, clip: &Clip, (start, end, offset): (i64, i64, i64), (pos, stop): (i64, i64), pool: &mut Vec<Box<Voice>>, out: &mut [f32]) -> (i64, i64) {
        let (last, first) = (stop.min(end), pos.max(start));
        if self.mode == Mode::Resample {
            self.idle(pool);
            self.resample(clip, (start, offset), (first, last), pos, out);
            return (first, last);
        }
        let t0 = pos.max(start - self.lead());
        if t0 >= last {
            return (first, first);
        }
        let mut v = match self.voice.take() {
            Some(v) => v,
            None => {
                self.next = None;
                match pool.pop() {
                    Some(v) => v,
                    None => return (first, first),
                }
            }
        };
        let at = (start, offset);
        let n = (last - t0) as usize;
        let dst = &mut out[(t0 - pos) as usize * 2..(last - pos) as usize * 2];
        match self.next {
            Some(t) if t == t0 && self.played == self.key => self.run(&mut v, clip, at, t0, dst),
            Some(t) if t == t0 => {
                let mut old = [0.0f32; MAX_BLOCK * 2];
                self.coast(&mut v, clip, &mut old[..n * 2]);
                self.prime(&mut v, clip, at, t0);
                self.run(&mut v, clip, at, t0, dst);
                for (k, (f, o)) in dst.as_chunks_mut::<2>().0.iter_mut().zip(old.as_chunks::<2>().0).enumerate() {
                    let x = (k + 1) as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
                    let (g_old, g_new) = (x.cos(), x.sin());
                    *f = [f[0] * g_new + o[0] * g_old, f[1] * g_new + o[1] * g_old];
                }
            }
            _ => {
                self.prime(&mut v, clip, at, t0);
                self.run(&mut v, clip, at, t0, dst);
            }
        }
        out[(t0 - pos) as usize * 2..(first.min(last) - pos) as usize * 2].fill(0.0);
        self.voice = Some(v);
        (first, last)
    }

    /// Start the stretcher so its next output is timeline frame `t`. Before the item's lead it
    /// starts there; later, it starts a latency earlier and works that out at once, so the
    /// first frame it plays is full and in phase.
    fn prime(&mut self, v: &mut Voice, clip: &Clip, at: (i64, i64), t: i64) {
        let (lin, lout) = (self.lat.input as i64, self.lat.output as i64);
        let warm = t > at.0 - lout;
        let from = if warm { t - lout } else { t };
        let q = self.map.take(from, at);
        let head = self.map.source(q + lout as f64).round() as i64 + lin;
        let n = self.lat.preroll;
        v.st.reset();
        clip.read(head - n as i64, &mut v.input[..n * 2]);
        v.st.set_transpose_factor(self.map.transpose(q + lout as f64), None);
        let speed = self.map.speed(q);
        v.st.seek(&v.input[..n * 2], speed);
        (self.head, self.speed, self.next, self.played) = (head, speed, Some(from), self.key);
        let mut scratch = [0.0f32; MAX_BLOCK * 2];
        let mut at_t = from;
        while at_t < t {
            let k = ((t - at_t) as usize).min(MAX_BLOCK);
            self.run(v, clip, at, at_t, &mut scratch[..k * 2]);
            at_t += k as i64;
        }
    }

    /// Fill `out` with the stretcher's output from timeline frame `t` on, feeding it the source
    /// that plays a latency later.
    fn run(&mut self, v: &mut Voice, clip: &Clip, at: (i64, i64), t: i64, out: &mut [f32]) {
        let (lin, lout) = (self.lat.input as i64, self.lat.output as f64);
        let n = out.len() / 2;
        let end = self.map.take(t + n as i64, at);
        let target = self.map.source(end + lout).round() as i64 + lin;
        let mid = self.map.take(t + n as i64 / 2, at) + lout;
        v.st.set_transpose_factor(self.map.transpose(mid), None);
        let need = target - self.head;
        if need < 0 || need as usize > v.input.len() / 2 {
            let m = self.lat.preroll;
            clip.read(target - m as i64, &mut v.input[..m * 2]);
            self.speed = self.map.speed(mid);
            v.st.seek(&v.input[..m * 2], self.speed);
            v.st.process(&v.input[..0], out);
        } else {
            let k = need as usize;
            clip.read(self.head, &mut v.input[..k * 2]);
            v.st.process(&v.input[..k * 2], &mut *out);
            self.speed = k as f64 / n as f64;
        }
        self.head = target;
        self.next = Some(t + n as i64);
    }

    /// Fill `out` with what the stretcher would have played next, carrying on as it was, for
    /// the sound a change fades out of.
    fn coast(&mut self, v: &mut Voice, clip: &Clip, out: &mut [f32]) {
        let k = ((out.len() / 2) as f64 * self.speed).round().clamp(0.0, (v.input.len() / 2) as f64) as usize;
        clip.read(self.head, &mut v.input[..k * 2]);
        v.st.process(&v.input[..k * 2], out);
        self.head += k as i64;
    }

    /// Timeline frames `a` to `b` read from the source at its speed, so the pitch follows it.
    fn resample(&self, clip: &Clip, at: (i64, i64), (a, b): (i64, i64), pos: i64, out: &mut [f32]) {
        if a >= b {
            return;
        }
        let m = &self.map;
        let speed = m.speed(m.take((a + b) / 2, at)).abs();
        let scale = speed.clamp(1.0, MAX_SCALE);
        let reach = (HALF as f64 * scale).ceil() as i64;
        let mut page = Pager::default();
        for t in a..b {
            let x = m.source(m.take(t, at));
            let base = x.floor() as i64;
            let (mut l, mut r, mut sum) = (0.0f32, 0.0f32, 0.0f32);
            for i in base - reach + 1..=base + reach {
                let w = kernel(((i as f64 - x).abs() / scale) as f32);
                if w == 0.0 {
                    continue;
                }
                let [fl, fr] = page.frame(clip, i);
                l += fl * w;
                r += fr * w;
                sum += w;
            }
            let k = (t - pos) as usize * 2;
            let g = if sum > 1e-6 { 1.0 / sum } else { 0.0 };
            out[k] = l * g;
            out[k + 1] = r * g;
        }
    }
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Live").field("item", &self.item).field("mode", &self.mode).field("playing", &self.voice.is_some()).finish()
    }
}

/// Moves stretchers from the items of the graph being replaced to the same items in `new`.
pub fn adopt(new: &mut [crate::graph::Region], old: &mut [crate::graph::Region]) {
    for r in new.iter_mut() {
        let Some(live) = r.live.as_deref_mut() else { continue };
        let Some(o) = live.from.and_then(|k| old.get_mut(k)).and_then(|o| o.live.as_deref_mut()).filter(|o| o.item == live.item) else { continue };
        live.take_over(o);
    }
}

/// How many stretchers a track's items need at once: the most whose runs, from their lead to
/// their end, overlap.
pub fn needed(items: &[crate::graph::Region]) -> usize {
    let mut edges: Vec<(i64, i32)> = items.iter().filter_map(|r| r.live.as_deref().filter(|l| l.stretches()).map(|l| (r.start - l.lead(), r.end))).flat_map(|(a, b)| [(a, 1), (b, -1)]).collect();
    edges.sort_unstable();
    let (mut now, mut most) = (0i32, 0i32);
    for (_, d) in edges {
        now += d;
        most = most.max(now);
    }
    most as usize
}

/// Stretchers handed back from retired graphs, kept for the next ones.
#[derive(Default)]
pub struct Spares {
    list: Vec<Box<Voice>>,
}

impl Spares {
    /// Give each of `g`'s tracks the stretchers its items need, from those kept or new ones.
    pub fn fill(&mut self, g: &mut crate::graph::Graph) {
        let rate = g.sample_rate as u32;
        self.list.retain(|v| v.rate == rate);
        for node in &mut g.nodes {
            let want = needed(&node.items);
            if want == 0 {
                continue;
            }
            let lives = node.items.iter().filter(|r| r.live.is_some()).count();
            node.voices.reserve_exact(want + lives);
            for _ in 0..want {
                node.voices.push(self.list.pop().unwrap_or_else(|| Voice::new(rate)));
            }
        }
    }

    /// Keep the stretchers of a graph the audio thread let go of.
    pub fn reclaim(&mut self, g: &mut crate::graph::Graph) {
        for node in &mut g.nodes {
            self.list.append(&mut node.voices);
            self.list.extend(node.items.iter_mut().filter_map(|r| r.live.as_deref_mut()?.reclaim()));
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }
}

/// Reads frames of a clip, keeping the page it's on.
#[derive(Default)]
struct Pager<'a> {
    index: usize,
    page: Option<&'a daw_media::Page>,
}

impl<'a> Pager<'a> {
    #[inline]
    fn frame(&mut self, clip: &'a Clip, i: i64) -> [f32; 2] {
        if i < 0 || i as usize >= clip.frames() {
            return [0.0; 2];
        }
        let i = i as usize;
        if self.page.is_none() || self.index != i / PAGE {
            self.index = i / PAGE;
            self.page = clip.page(self.index);
        }
        match self.page {
            Some(p) => {
                let j = (i % PAGE) * 2;
                [p.0[j], p.0[j + 1]]
            }
            None => [0.0; 2],
        }
    }
}

/// Half the resampler's taps at its own rate.
const HALF: usize = 8;
/// Steps of the kernel table per frame.
const STEPS: usize = 512;
/// The most the resampler widens its kernel to filter a source played faster.
const MAX_SCALE: f64 = 4.0;

/// A Kaiser windowed sinc from 0 to `HALF` frames out.
static KERNEL: LazyLock<Box<[f32]>> = LazyLock::new(|| {
    let beta = 8.0f64;
    let i0 = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..32 {
            term *= (x / 2.0) * (x / 2.0) / (k * k) as f64;
            sum += term;
        }
        sum
    };
    (0..=HALF * STEPS + 1)
        .map(|k| {
            let d = k as f64 / STEPS as f64;
            if d >= HALF as f64 {
                return 0.0;
            }
            let sinc = if d == 0.0 { 1.0 } else { (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d) };
            let w = i0(beta * (1.0 - (d / HALF as f64).powi(2)).sqrt()) / i0(beta);
            (sinc * w) as f32
        })
        .collect()
});

#[inline]
fn kernel(d: f32) -> f32 {
    let x = d * STEPS as f32;
    let k = x as usize;
    if k >= HALF * STEPS {
        return 0.0;
    }
    let f = x - k as f32;
    KERNEL[k] * (1.0 - f) + KERNEL[k + 1] * f
}

struct Fnv(u64);

impl Fnv {
    fn put(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
}
