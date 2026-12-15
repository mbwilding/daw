//! Audio items played at a rate, stretched or pitch shifted live, as the host plays them:
//! Signalsmith Stretch (or our own windowed stretch, as the item's mode asks) follows an item's
//! [`Warp`] and the project's play rate block by block, and a rate that lets the pitch follow
//! it is resampled. Stretchers are made off the audio thread and lent to items as they play.
//!
//! The graph runs in real time whatever the play rate: only reading media follows it, so live
//! input and everything after the items sounds as it does at 1.
//!
//! An item's source is read ahead by the stretcher's latency, so what comes out lines up with
//! the timeline and needs no compensating. A stretcher starts its output latency before the
//! item does, so the item starts on time and in phase; landing inside an item, it's primed by
//! working out that latency's worth of sound at once.

use crate::graph::MAX_BLOCK;
use crate::windowed::Windowed;
use daw_core::{ItemId, StretchMode, Warp};
use daw_media::{Clip, PAGE};
use signalsmith_stretch::Stretch;
use std::sync::{Arc, LazyLock, Mutex};

/// The most source frames a stretcher takes in one step, past its preroll.
const SPAN: usize = MAX_BLOCK * 24;

/// How near, in timeline frames, a block's start must be to where the last one ended to carry
/// on from it.
const JOIN: f64 = 1e-3;

/// Where each output frame of a block reads the timeline, as the play rate moves it. The graph
/// runs in real time; only reading media follows the rate.
#[derive(Clone, Copy, Debug)]
pub struct Span<'a> {
    /// The timeline frame `at` counts from.
    pub pos: i64,
    /// Where output frame `i` reads the timeline, in frames past `pos`, with one more for where
    /// the next block starts.
    pub at: &'a [f64],
    /// Plays at 1, `at[i]` being `i`.
    pub unit: bool,
    /// A rate other than 1 keeps the pitch, rather than letting it follow as tape does.
    pub keep: bool,
}

impl Span<'_> {
    pub fn frames(&self) -> usize {
        self.at.len() - 1
    }

    /// The timeline frame output frame `i` reads.
    #[inline]
    pub fn time(&self, i: usize) -> f64 {
        self.pos as f64 + self.at[i]
    }

    /// Timeline frames per output frame across the block.
    pub fn rate(&self) -> f64 {
        let n = self.frames();
        if self.unit || n == 0 { 1.0 } else { (self.at[n] - self.at[0]) / n as f64 }
    }

    /// The first output frame reading `j` frames past `pos` or later, or `frames()` for none.
    pub fn frame_past(&self, j: f64) -> usize {
        let n = self.frames();
        if self.unit {
            return j.ceil().clamp(0.0, n as f64) as usize;
        }
        self.at[..n].partition_point(|&x| x < j)
    }

    /// The first output frame reading timeline frame `t` or later, or `frames()` for none.
    pub fn frame(&self, t: f64) -> usize {
        self.frame_past(t - self.pos as f64)
    }

    /// Whole timeline frames the block moves the playhead.
    pub fn moved(&self) -> i64 {
        self.at[self.frames()].floor() as i64
    }

    /// Reads the timeline backwards, as a scrub dragged to the left does.
    pub fn backward(&self) -> bool {
        self.at[self.frames()] < self.at[0]
    }

    /// The output frames reading timeline frames `a` to `b`, whichever way the block reads.
    pub fn frames_within(&self, a: f64, b: f64) -> (usize, usize) {
        if !self.backward() {
            return (self.frame(a), self.frame(b));
        }
        let n = self.frames();
        let past = |t: f64| self.at[..n].partition_point(|&x| self.pos as f64 + x >= t);
        (past(b), past(a))
    }
}

/// Fade `new` in over `old` across their length, equal power.
fn crossfade(new: &mut [f32], old: &[f32]) {
    let n = new.len() / 2;
    for (k, (f, o)) in new.as_chunks_mut::<2>().0.iter_mut().zip(old.as_chunks::<2>().0).enumerate() {
        let x = (k + 1) as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
        let (g_old, g_new) = (x.cos(), x.sin());
        *f = [f[0] * g_new + o[0] * g_old, f[1] * g_new + o[1] * g_old];
    }
}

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

/// The delays of the stretcher `mode` uses, at `rate`.
pub fn latency_of(rate: u32, mode: StretchMode) -> Latency {
    match mode {
        StretchMode::Signalsmith => latency(rate),
        StretchMode::Windowed { window_ms, .. } => {
            let (input, preroll) = crate::windowed::delays(crate::windowed::frames(window_ms, rate));
            Latency { input, output: 0, preroll }
        }
    }
}

/// The stretchers and the buffer their input is read into, lent to one item at a time.
pub struct Voice {
    st: Stretch,
    win: Windowed,
    /// The windowed stretcher plays, not Signalsmith's.
    windowed: bool,
    rate: u32,
    input: Box<[f32]>,
}

impl Voice {
    /// Allocates: make it off the audio thread.
    pub fn new(rate: u32) -> Box<Voice> {
        let most = latency(rate).preroll.max(latency_of(rate, StretchMode::windowed(StretchMode::MAX_WINDOW_MS, 1.0)).preroll) + SPAN;
        Box::new(Voice { st: Stretch::preset_default(2, rate), win: Windowed::new(rate, most), windowed: false, rate, input: vec![0.0; most * 2].into_boxed_slice() })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Start afresh with the stretcher `mode` asks for.
    fn begin(&mut self, mode: StretchMode, seed: u32) {
        match mode {
            StretchMode::Signalsmith => {
                self.windowed = false;
                self.st.reset();
                self.st.seed(seed);
            }
            StretchMode::Windowed { window_ms, fade_ms } => {
                self.windowed = true;
                self.win.configure(crate::windowed::frames(window_ms, self.rate), crate::windowed::frames(fade_ms, self.rate));
            }
        }
    }

    fn transpose(&mut self, by: f32) {
        if self.windowed { self.win.set_transpose_factor(by) } else { self.st.set_transpose_factor(by, None) }
    }

    /// Start from the first `n` frames of its input buffer.
    fn seek(&mut self, n: usize, speed: f64) {
        if self.windowed { self.win.seek(&self.input[..n * 2], speed) } else { self.st.seek(&self.input[..n * 2], speed) }
    }

    /// Take the first `k` frames of its input buffer and give `out`.
    fn process(&mut self, k: usize, out: &mut [f32]) {
        if self.windowed { self.win.process(&self.input[..k * 2], out) } else { self.st.process(&self.input[..k * 2], out) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Plays its source as it is.
    Plain,
    /// Its own rate lets the pitch follow.
    Resample,
    /// Stretch markers, a pitch shift or a rate keeping the pitch.
    Stretch,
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
    /// The take plays its source as it is.
    pub plain: bool,
}

impl Map {
    /// Frames along the stretched take that timeline frame `t` plays, for an item starting at
    /// `start` that is `offset` frames into its take.
    fn take(&self, t: f64, (start, offset): (i64, i64)) -> f64 {
        let p = offset as f64 + t - start as f64;
        match self.period {
            Some(per) if per > 0.0 => p.rem_euclid(per),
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

    fn transpose(&self, q: f64) -> f64 {
        self.warp.transpose_at(q / self.rate)
    }
}

/// The source frames an item reads to play timeline frames `a` to `b`, given how its timeline
/// maps to its source.
pub fn source_range(map: Option<&Map>, (start, offset): (i64, i64), (a, b): (i64, i64), frames: usize) -> (usize, usize) {
    let plain = |margin: i64| (((offset + a - start) - margin).max(0) as usize, ((offset + b - start) + margin).max(0) as usize);
    let Some(m) = map else { return plain(0) };
    if m.plain {
        return plain(m.margin);
    }
    if m.period.is_some() {
        return (0, frames);
    }
    let (x, y) = (m.source(m.take(a as f64, (start, offset))), m.source(m.take(b as f64, (start, offset))));
    let (lo, hi) = (x.min(y).floor() as i64 - m.margin, x.max(y).ceil() as i64 + m.margin);
    (lo.max(0) as usize, hi.max(0) as usize)
}

/// An audio item's playing state, kept from graph to graph.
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
    next: Option<f64>,
    /// The source frame its input has reached.
    head: i64,
    /// Source frames per output frame it was fed at last.
    speed: f64,
    /// The `key` the voice's sound follows.
    played: u64,
    /// Where the last block it was heard in ended on the timeline, and whether its stretcher
    /// played it, to fade between the two when that changes.
    heard: Option<(f64, bool)>,
}

impl Live {
    /// How `item` plays along `warp` (or as it is with none), from `clip`, `period` frames of
    /// stretched take before it repeats when it loops.
    pub fn new(item: ItemId, warp: Option<Warp>, rate: f64, period: Option<f64>, (start, offset): (i64, i64), clip: &Arc<Clip>) -> Box<Live> {
        let plain = warp.is_none();
        let warp = warp.unwrap_or_else(|| Warp::new(&[], 1.0, 0.0, true));
        let bent = warp.bend.points.iter().any(|p| p.value != 0.0);
        let mode = match () {
            _ if plain => Mode::Plain,
            _ if !warp.preserve_pitch && warp.semitones == 0.0 && !bent => Mode::Resample,
            _ => Mode::Stretch,
        };
        LazyLock::force(&KERNEL);
        let lat = latency_of(rate as u32, warp.mode);
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        for v in [warp.key(), (start - offset) as u64, period.map_or(u64::MAX, f64::to_bits), Arc::as_ptr(clip) as usize as u64] {
            h.put(v);
        }
        let margin = (lat.preroll + lat.input + lat.output * crate::processor::MAX_RATE as usize) as i64;
        Box::new(Live { item, map: Map { warp: Arc::new(warp), period, rate, margin, plain }, mode, lat, key: h.0, from: None, voice: None, next: None, head: 0, speed: 1.0, played: 0, heard: None })
    }

    /// Frames before the item starts that its stretcher may run, to start on time at the
    /// fastest play rate.
    pub fn lead(&self) -> i64 {
        (self.lat.output as f64 * crate::processor::MAX_RATE as f64).ceil() as i64
    }

    /// Stretched by its own warp, whatever the play rate.
    pub fn stretches(&self) -> bool {
        self.mode == Mode::Stretch
    }

    /// Plays its source as it is, with no stretcher to let go of: at 1 it's read straight.
    pub fn plain(&self) -> bool {
        self.mode == Mode::Plain && self.voice.is_none()
    }

    /// It was read straight up to timeline frame `t`.
    pub fn mark(&mut self, t: f64) {
        self.heard = Some((t, false));
    }

    /// Carry on from `old`, this item's state in the graph being replaced: its stretcher keeps
    /// playing, and a change in what it plays crossfades on the next block.
    pub fn take_over(&mut self, old: &mut Live) {
        self.heard = old.heard;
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

    /// Play a block of an item spanning timeline frames `start` to `end`, `offset` frames into
    /// its take, writing output frame `i` at `out[i * 2]`, each reading the timeline where
    /// `span` says. Returns the output frames it wrote. Stretchers come from `pool` and go back
    /// to it: one is used where the item's own warp needs it, or where the play rate isn't 1
    /// and keeps the pitch; otherwise the source is resampled, the pitch following the rate.
    pub fn play(&mut self, clip: &Clip, (start, end, offset): (i64, i64, i64), span: &Span, pool: &mut Vec<Box<Voice>>, out: &mut [f32]) -> (usize, usize) {
        let n = span.frames();
        let (first, last) = span.frames_within(start as f64, end as f64);
        let at = (start, offset);
        let joined = self.heard.filter(|h| (h.0 - span.time(0)).abs() < JOIN).map(|h| h.1);
        let heard = (first < last).then(|| span.time(n));
        self.heard = heard.map(|t| (t, false));
        let wants = (self.mode == Mode::Stretch || (span.keep && !span.unit)) && !span.backward();
        if !wants || (self.voice.is_none() && pool.is_empty()) {
            let mut old = [0.0f32; MAX_BLOCK * 2];
            let mut leaving = false;
            if let Some(mut v) = self.voice.take() {
                leaving = joined == Some(true) && first < last;
                if leaving {
                    self.coast(&mut v, clip, &mut old[..n * 2]);
                }
                self.voice = Some(v);
                self.idle(pool);
            }
            self.resample(clip, at, span, (first, last), out);
            if leaving {
                crossfade(&mut out[first * 2..last * 2], &old[first * 2..last * 2]);
            }
            return (first, last);
        }
        let rate = span.rate();
        let ahead = self.lat.output as f64 * rate;
        let pitch = if span.keep { 1.0 } else { rate };
        let s0 = span.frame(start as f64 - ahead);
        if s0 >= last {
            return (first, first);
        }
        let Some(mut v) = self.voice.take().or_else(|| {
            self.next = None;
            pool.pop()
        }) else {
            return (first, first);
        };
        let m = last - s0;
        let (ta, tb) = (span.time(s0), span.time(last));
        let close = self.next.is_some_and(|t| (t - ta).abs() < JOIN);
        let dst = &mut out[s0 * 2..last * 2];
        if close && self.played == self.key {
            self.run(&mut v, clip, at, (ta, tb), (ahead, pitch), dst);
        } else if close {
            let mut old = [0.0f32; MAX_BLOCK * 2];
            self.coast(&mut v, clip, &mut old[..m * 2]);
            self.prime(&mut v, clip, at, ta, (ahead, rate, pitch));
            self.run(&mut v, clip, at, (ta, tb), (ahead, pitch), dst);
            crossfade(dst, &old[..m * 2]);
        } else {
            let entering = joined == Some(false);
            let mut old = [0.0f32; MAX_BLOCK * 2];
            if entering {
                self.resample(clip, at, span, (first, last), &mut old);
            }
            self.prime(&mut v, clip, at, ta, (ahead, rate, pitch));
            self.run(&mut v, clip, at, (ta, tb), (ahead, pitch), dst);
            if entering {
                crossfade(&mut out[first * 2..last * 2], &old[first * 2..last * 2]);
            }
        }
        out[s0 * 2..first.min(last) * 2].fill(0.0);
        self.voice = Some(v);
        self.heard = heard.map(|t| (t, true));
        (first, last)
    }

    /// Start the stretcher so its next output is timeline frame `t`, reading `ahead` timeline
    /// frames ahead at `rate` timeline frames per output frame, its pitch moved by `pitch`.
    /// Before the item's lead it starts there; later, it starts a latency earlier and works
    /// that out at once, so the first frame it plays is full and in phase. Its random phases,
    /// past a 2x stretch, start from the item's id, so a render comes out the same every time.
    fn prime(&mut self, v: &mut Voice, clip: &Clip, at: (i64, i64), t: f64, (ahead, rate, pitch): (f64, f64, f64)) {
        let lin = self.lat.input as i64;
        let warm = t > at.0 as f64 - ahead;
        let from = if warm { t - ahead } else { t };
        let q = self.map.take(from, at);
        let head = self.map.source(q + ahead).round() as i64 + lin;
        let n = self.lat.preroll;
        // Item IDs change on duplication. Keep identical warps phase coherent.
        v.begin(self.map.warp.mode, 1);
        clip.read(head - n as i64, &mut v.input[..n * 2]);
        v.transpose((self.map.transpose(q + ahead) * pitch) as f32);
        let speed = self.map.speed(q) * rate;
        v.seek(n, speed);
        (self.head, self.speed, self.next, self.played) = (head, speed, Some(from), self.key);
        let mut scratch = [0.0f32; MAX_BLOCK * 2];
        let total = if warm { self.lat.output } else { 0 };
        let mut done = 0;
        while done < total {
            let k = (total - done).min(MAX_BLOCK);
            let (a, b) = (from + done as f64 * rate, from + (done + k) as f64 * rate);
            self.run(v, clip, at, (a, b), (ahead, pitch), &mut scratch[..k * 2]);
            done += k;
        }
        self.next = Some(t);
    }

    /// Fill `out` with the stretcher's output across timeline frames `ta` to `tb`, feeding it
    /// the source that plays `ahead` timeline frames later.
    fn run(&mut self, v: &mut Voice, clip: &Clip, at: (i64, i64), (ta, tb): (f64, f64), (ahead, pitch): (f64, f64), out: &mut [f32]) {
        let lin = self.lat.input as i64;
        let n = out.len() / 2;
        let end = self.map.take(tb, at);
        let target = self.map.source(end + ahead).round() as i64 + lin;
        let mid = self.map.take(ta + ((tb - ta) / 2.0).floor(), at) + ahead;
        v.transpose((self.map.transpose(mid) * pitch) as f32);
        let need = target - self.head;
        if need < 0 || need as usize > v.input.len() / 2 {
            let m = self.lat.preroll;
            clip.read(target - m as i64, &mut v.input[..m * 2]);
            self.speed = self.map.speed(mid) * (tb - ta) / n.max(1) as f64;
            v.seek(m, self.speed);
            v.process(0, out);
        } else {
            let k = need as usize;
            clip.read(self.head, &mut v.input[..k * 2]);
            v.process(k, out);
            self.speed = k as f64 / n as f64;
        }
        self.head = target;
        self.next = Some(tb);
    }

    /// Fill `out` with what the stretcher would have played next, carrying on as it was, for
    /// the sound a change fades out of.
    fn coast(&mut self, v: &mut Voice, clip: &Clip, out: &mut [f32]) {
        let k = ((out.len() / 2) as f64 * self.speed).round().clamp(0.0, (v.input.len() / 2) as f64) as usize;
        clip.read(self.head, &mut v.input[..k * 2]);
        v.process(k, out);
        self.head += k as i64;
    }

    /// Output frames `a` to `b` read from the source where `span` reads the timeline, so the
    /// pitch follows the item's rate and the play rate.
    fn resample(&self, clip: &Clip, at: (i64, i64), span: &Span, (a, b): (usize, usize), out: &mut [f32]) {
        if a >= b {
            return;
        }
        let m = &self.map;
        let speed = (m.speed(m.take(span.time((a + b) / 2), at)) * span.rate()).abs();
        let scale = speed.clamp(1.0, MAX_SCALE);
        let reach = (HALF as f64 * scale).ceil() as i64;
        let mut page = Pager::default();
        for i in a..b {
            let x = m.source(m.take(span.time(i), at));
            let base = x.floor() as i64;
            let (mut l, mut r, mut sum) = (0.0f32, 0.0f32, 0.0f32);
            for k in base - reach + 1..=base + reach {
                let w = kernel(((k as f64 - x).abs() / scale) as f32);
                if w == 0.0 {
                    continue;
                }
                let [fl, fr] = page.frame(clip, k);
                l += fl * w;
                r += fr * w;
                sum += w;
            }
            let g = if sum > 1e-6 { 1.0 / sum } else { 0.0 };
            out[i * 2] = l * g;
            out[i * 2 + 1] = r * g;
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
        let live = &mut *r.live;
        let Some(o) = live.from.and_then(|k| old.get_mut(k)).map(|o| &mut *o.live).filter(|o| o.item == live.item) else { continue };
        live.take_over(o);
    }
}

/// How many stretchers a track's items need at once: the most whose runs, from their lead to
/// their end, overlap. Only those stretched by their own warp count, unless `all`: at a play
/// rate other than 1 that keeps the pitch, every item is stretched.
pub fn needed(items: &[crate::graph::Region], all: bool) -> usize {
    let mut edges: Vec<(i64, i32)> = items.iter().filter(|r| all || r.live.stretches()).map(|r| (r.start - r.lead(), r.end)).flat_map(|(a, b)| [(a, 1), (b, -1)]).collect();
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
    #[allow(clippy::vec_box)]
    list: Vec<Box<Voice>>,
}

impl Spares {
    /// Give each of `g`'s tracks the stretchers its items need, from those kept or new ones:
    /// enough for every item when `all`, as a play rate keeping the pitch needs. Returns how
    /// many more each track would need for that, with room made for them.
    pub fn fill(&mut self, g: &mut crate::graph::Graph, all: bool) -> Vec<usize> {
        let rate = g.sample_rate as u32;
        self.list.retain(|v| v.rate == rate);
        let mut short = Vec::with_capacity(g.nodes.len());
        for node in &mut g.nodes {
            let most = needed(&node.items, true);
            let want = if all { most } else { needed(&node.items, false) };
            short.push(most - want);
            if most == 0 {
                continue;
            }
            node.voices.reserve_exact(most + node.items.len());
            for _ in 0..want {
                node.voices.push(self.list.pop().unwrap_or_else(|| Voice::new(rate)));
            }
        }
        short
    }

    /// Stretchers for each track, `short` of them, from those kept or new ones.
    pub fn make(&mut self, short: &[usize], rate: u32) -> Vec<Vec<Box<Voice>>> {
        self.list.retain(|v| v.rate == rate);
        short.iter().map(|&k| (0..k).map(|_| self.list.pop().unwrap_or_else(|| Voice::new(rate))).collect()).collect()
    }

    /// Keep stretchers the audio thread handed back.
    pub fn keep(&mut self, lists: &mut [Vec<Box<Voice>>]) {
        for l in lists {
            self.list.append(l);
        }
    }

    /// Keep the stretchers of a graph the audio thread let go of.
    pub fn reclaim(&mut self, g: &mut crate::graph::Graph) {
        for node in &mut g.nodes {
            self.list.append(&mut node.voices);
            self.list.extend(node.items.iter_mut().filter_map(|r| r.live.reclaim()));
        }
    }
}

/// Stretchers for the tracks of the running graph, when the play rate comes to keep the pitch
/// and every item needs one. Goes back empty, or full when the graph had moved on.
pub struct TopUp {
    pub generation: u64,
    pub lists: Vec<Vec<Box<Voice>>>,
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
const MAX_SCALE: f64 = 16.0;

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
