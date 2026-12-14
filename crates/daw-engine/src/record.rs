//! Recording. The input callback feeds one ring that a writer thread drains to WAV files and
//! another the processor reads for monitoring. Recorded audio is placed by matching the input
//! capture time against the playback time of a known playhead position, which takes both
//! device latencies into account.
//!
//! A track with input FX records what they give, as REAPER's record input does: the processor
//! runs them on the monitoring ring's input and hands their output to the writer through a third
//! ring, each piece marked with where its input came in on that ring, which the input callback
//! also marks where recording starts. The writer puts each frame's processed sound in the place
//! of its input, so knobs turned during the take are in the file.

use crate::processor::Shared;
use daw_core::TrackId;
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_INPUTS: usize = daw_core::chans::MAX_CHANNELS as usize;

#[derive(Clone, Debug, PartialEq)]
pub struct RecordTarget {
    pub track: TrackId,
    pub left: usize,
    pub right: Option<usize>,
    /// Files go in `dir` as `{name}-001.wav` and so on.
    pub dir: PathBuf,
    pub name: String,
    /// It records through its input FX: what they give is written, not the input, which is
    /// written only where they gave nothing (before they were added, or after they went).
    pub printed: bool,
}

/// Frames of input FX output in each piece handed to the writer.
pub(crate) const WET_FRAMES: usize = 128;

/// A piece of a track's input FX output: `len` frames of stereo whose input came in at frame
/// `at` of the monitoring ring.
#[derive(Clone, Copy)]
pub(crate) struct Wet {
    track: TrackId,
    at: i64,
    len: usize,
    frames: [[f32; 2]; WET_FRAMES],
}

pub(crate) type WetTap = Arc<Mutex<rtrb::Consumer<Wet>>>;

/// Hand the writer `buf`, interleaved stereo out of `track`'s input FX, whose first frame's input
/// came in at frame `at` of the monitoring ring. Dropped when the ring is full. For the audio
/// thread: never allocates.
pub(crate) fn print(p: &mut rtrb::Producer<Wet>, track: TrackId, at: i64, buf: &[f32]) {
    for (k, chunk) in buf.as_chunks::<2>().0.chunks(WET_FRAMES).enumerate() {
        let mut w = Wet { track, at: at + (k * WET_FRAMES) as i64, len: chunk.len(), frames: [[0.0; 2]; WET_FRAMES] };
        w.frames[..chunk.len()].copy_from_slice(chunk);
        let _ = p.push(w);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordPlan {
    pub targets: Vec<RecordTarget>,
    /// Audio before this timeline frame is dropped, as during a count-in.
    pub from: i64,
    /// The loop range in frames, when passes become takes.
    pub looping: Option<(i64, i64)>,
    /// How fast the timeline runs while recording, or `None` at 1.
    pub speed: Option<Speed>,
}

/// How fast the timeline runs: the transport's rate, or the master's play rate lane where it
/// has one. Input is recorded in real time, so a file covers more or less of the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Speed {
    pub rate: f64,
    pub lane: Option<daw_core::Lane>,
}

impl Speed {
    /// Timeline frames per real frame at timeline frame `at`, at `sample_rate`.
    pub fn at(&self, at: f64, sample_rate: u32) -> f64 {
        let r = self.lane.as_ref().and_then(|l| l.value_at(at / sample_rate as f64)).unwrap_or(self.rate);
        r.clamp(daw_core::automation::RATE_MIN, daw_core::automation::RATE_MAX)
    }
}

/// One track's recorded audio. Each loop pass is its own file, starting at the loop start;
/// without looping there is one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub track: TrackId,
    pub files: Vec<PathBuf>,
    pub position: i64,
    /// Timeline frames it covers.
    pub length: i64,
    /// Frames in its longest file: `length` at a rate of 1, fewer or more when the timeline ran
    /// faster or slower than real time.
    pub real: i64,
    /// Where its files' frames fall along `length`, as (timeline frame, file frame) pairs from
    /// its start, while a play rate lane moved the rate; empty at a steady rate.
    pub warp: Vec<(i64, i64)>,
}

impl Recording {
    /// Convert the writer's timing to a timeline item on the control thread. All loop
    /// passes of an item share the same timeline and play-rate automation.
    pub fn into_item(self, rate: f64, preserve_pitch: bool, color: Option<daw_core::Rgb>, looped: bool) -> Option<daw_core::Item> {
        if self.length <= 0 || rate <= 0.0 {
            return None;
        }
        let mut files = self.files.into_iter();
        let mut item = daw_core::Item::audio(files.next()?, self.position as f64 / rate, self.length as f64 / rate);
        if self.real > 0 && (self.real != self.length || !self.warp.is_empty()) {
            item.rate = self.real as f64 / self.length as f64;
            item.preserve_pitch = preserve_pitch;
            item.stretch = self.warp.into_iter().map(|(at, frame)| daw_core::StretchMarker::new(at as f64 / rate, frame as f64 / rate)).collect();
        }
        item.takes[0].color = color;
        item.takes.extend(files.map(|path| daw_core::Take { color, ..daw_core::Take::audio(path) }));
        item.active_take = item.takes.len() - 1;
        item.looped = looped;
        Some(item)
    }
}

/// Frames summed into each peak of a live take.
pub const LIVE_FRAMES: i64 = 128;

/// The audio coming in for one track while it records, as a peak range (low, high) for every
/// `LIVE_FRAMES` frames from `start` on the timeline. A loop pass starts it again.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveTake {
    pub track: TrackId,
    pub start: i64,
    pub peaks: Vec<[f32; 2]>,
    /// The file it's being written to.
    pub path: Option<PathBuf>,
}

pub type Live = Arc<Mutex<Vec<LiveTake>>>;


/// A playhead position and the time its first frame reaches the speakers, written by the
/// output callback and read by the input callback without locking.
pub(crate) struct Anchor {
    seq: AtomicU64,
    pos: AtomicI64,
    nanos: AtomicU64,
}

impl Default for Anchor {
    fn default() -> Self {
        // An input callback can arrive before the first output callback.
        Self { seq: AtomicU64::new(0), pos: AtomicI64::new(i64::MIN), nanos: AtomicU64::new(0) }
    }
}

impl Anchor {
    pub fn set(&self, pos: i64, nanos: u64) {
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s + 1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.pos.store(pos, Ordering::Relaxed);
        self.nanos.store(nanos, Ordering::Relaxed);
        self.seq.store(s + 2, Ordering::Release);
    }

    pub fn clear(&self) {
        if self.pos.load(Ordering::Relaxed) != i64::MIN {
            self.set(i64::MIN, 0);
        }
    }

    pub fn get(&self) -> Option<(i64, u64)> {
        for _ in 0..4 {
            let a = self.seq.load(Ordering::Acquire);
            if a & 1 == 1 {
                continue;
            }
            let (pos, nanos) = (self.pos.load(Ordering::Relaxed), self.nanos.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if self.seq.load(Ordering::Relaxed) == a {
                return (pos != i64::MIN).then_some((pos, nanos));
            }
        }
        None
    }
}

/// The input callback's half. Never allocates, locks or blocks.
pub struct Capture {
    shared: Arc<Shared>,
    disk: rtrb::Producer<f32>,
    mix: rtrb::Producer<f32>,
    /// Frames handed to the monitoring ring so far, which the processor counts as it takes them.
    mixed: i64,
    rolling: bool,
    reamp: crate::reamp::Ends,
}

/// Write `n` samples in one go, or none when they don't all fit.
pub(crate) fn push(p: &mut rtrb::Producer<f32>, n: usize, it: impl Iterator<Item = f32>) -> bool {
    match p.write_chunk_uninit(n) {
        Ok(chunk) => {
            chunk.fill_from_iter(it);
            true
        }
        Err(_) => false,
    }
}

impl Capture {
    pub(crate) fn new(shared: Arc<Shared>, disk: rtrb::Producer<f32>, mix: rtrb::Producer<f32>, reamp: crate::reamp::Ends) -> Self {
        Self { shared, disk, mix, mixed: 0, rolling: false, reamp }
    }

    /// Take a block of interleaved input. `start` gives the timeline frame of the block's first
    /// frame, or `None` while the transport isn't rolling.
    #[cfg(test)]
    pub(crate) fn input(&mut self, data: &[f32], channels: usize, start: impl FnOnce() -> Option<i64>) {
        self.input_at(data, channels, start, || None);
    }

    /// As [`Capture::input`], with `clock` placing the block's first frame on the output clock
    /// for a loop through gear.
    pub(crate) fn input_at(&mut self, data: &[f32], channels: usize, start: impl FnOnce() -> Option<i64>, clock: impl FnOnce() -> Option<i64>) {
        self.reamp.input(data, channels.max(1), clock, &self.shared);
        let s = &*self.shared;
        let channels = channels.max(1);
        let ch = channels.min(MAX_INPUTS);
        let frames = data.len() / channels;
        s.in_channels.store(ch as u32, Ordering::Relaxed);
        s.tuner.capture(data, channels);
        let mut peaks = [0.0f32; MAX_INPUTS];
        for f in data.chunks_exact(channels) {
            for c in 0..ch {
                peaks[c] = peaks[c].max(f[c].abs());
            }
        }
        for c in 0..ch {
            s.input_peaks[c].fetch_max(peaks[c].to_bits(), Ordering::Relaxed);
        }
        if s.metering.load(Ordering::Relaxed) {
            s.fresh.store(true, Ordering::Release);
        }
        let samples = || data.chunks_exact(channels).flat_map(|f| f[..ch].iter().copied());
        let recording = s.recording.load(Ordering::Acquire);
        if recording && !self.rolling {
            if let Some(at) = start() {
                s.rec_mix_start.store(self.mixed, Ordering::Relaxed);
                s.rec_start.store(at, Ordering::Release);
                self.rolling = true;
            }
        } else if !recording {
            self.rolling = false;
        }
        if s.monitoring.load(Ordering::Relaxed) && push(&mut self.mix, frames * ch, samples()) {
            self.mixed += frames as i64;
        }
        if self.rolling && !push(&mut self.disk, frames * ch, samples()) {
            s.overruns.fetch_add(1, Ordering::Relaxed);
        }
        s.capturing.store(self.rolling, Ordering::Release);
    }
}

pub(crate) type Tap = Arc<Mutex<rtrb::Consumer<f32>>>;

pub(crate) struct Session {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<Result<Vec<Recording>, String>>>,
}

impl Session {
    pub fn start(shared: Arc<Shared>, (tap, wet): (Tap, WetTap), plan: RecordPlan, rate: u32, live: Live) -> Session {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("record".into())
            .spawn(move || {
                let mut ring = tap.lock().unwrap_or_else(|e| e.into_inner());
                let mut wet = wet.lock().unwrap_or_else(|e| e.into_inner());
                let stale = ring.slots();
                if let Ok(c) = ring.read_chunk(stale) {
                    c.commit_all();
                }
                while wet.pop().is_ok() {}
                shared.rec_start.store(i64::MIN, Ordering::Relaxed);
                let printing = plan.targets.iter().any(|t| t.printed);
                shared.printing.store(printing, Ordering::Release);
                shared.recording.store(true, Ordering::Release);
                let ch = (shared.in_channels.load(Ordering::Relaxed) as usize).clamp(1, MAX_INPUTS);
                let mut w = Writer::new(plan, rate, ch, live);
                let patience = rate as usize / 4;
                let mut stopping_since: Option<Instant> = None;
                let result = loop {
                    while let Ok(piece) = wet.pop() {
                        w.wet(&piece);
                    }
                    let start = shared.rec_start.load(Ordering::Acquire);
                    let mix = shared.rec_mix_start.load(Ordering::Relaxed);
                    let have = ring.slots() / ch;
                    let stopping = flag.load(Ordering::Acquire).then(|| *stopping_since.get_or_insert_with(Instant::now));
                    let waited = have > patience || stopping.is_some_and(|s| s.elapsed() > Duration::from_millis(150));
                    let n = if waited || start == i64::MIN { have } else { have.min(w.ready(mix)) };
                    if n > 0 {
                        let chunk = ring.read_chunk(n * ch).expect("slots were counted");
                        let (a, b) = chunk.as_slices();
                        let r = w.samples(start, mix, a.iter().chain(b).copied());
                        chunk.commit_all();
                        if let Err(e) = r {
                            break Err(e);
                        }
                        continue;
                    }
                    if let Some(since) = stopping
                        && have == 0
                        && (!shared.capturing.load(Ordering::Acquire) || since.elapsed() > Duration::from_millis(500))
                    {
                        break Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                };
                shared.recording.store(false, Ordering::Release);
                shared.printing.store(false, Ordering::Release);
                result.and_then(|_| w.finish()).map_err(|e| e.to_string())
            })
            .expect("spawn record thread");
        Session { stop, handle: Some(handle) }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// The recordings, once the writer has finished.
    pub fn finished(&mut self) -> Option<Result<Vec<Recording>, String>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        Some(self.handle.take()?.join().unwrap_or_else(|_| Err("the recording thread panicked".into())))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

type Wav = hound::WavWriter<BufWriter<File>>;

struct Lane {
    target: RecordTarget,
    /// The peak being summed for the live take, and how many frames it holds.
    peak: [f32; 2],
    count: i64,
    fresh: Vec<[f32; 2]>,
    open: Option<(PathBuf, Wav)>,
    /// Finished files, how many frames of each were recorded rather than padding, and how many
    /// it holds.
    done: Vec<(PathBuf, i64, i64)>,
    /// What its input FX gave, when it records through them.
    wet: Option<Printed>,
}

/// A track's input FX output waiting to be written: `frames` from frame `from` of the monitoring
/// ring on, a frame of NaN where nothing came.
#[derive(Default)]
struct Printed {
    from: i64,
    frames: VecDeque<[f32; 2]>,
}

impl Printed {
    /// The most frames kept ahead of what's written.
    const ROOM: usize = 1 << 18;

    fn end(&self) -> i64 {
        self.from + self.frames.len() as i64
    }

    fn take(&mut self, w: &Wet) {
        let piece = &w.frames[..w.len.min(WET_FRAMES)];
        if self.frames.is_empty() || w.at > self.end() + Self::ROOM as i64 {
            self.frames.clear();
            self.from = w.at;
        }
        let gap = (w.at - self.end()).max(0) as usize;
        self.frames.extend(std::iter::repeat_n([f32::NAN; 2], gap));
        let skip = (self.end() - w.at).max(0) as usize;
        self.frames.extend(piece.iter().skip(skip));
        let over = self.frames.len().saturating_sub(Self::ROOM);
        self.frames.drain(..over);
        self.from += over as i64;
    }

    /// What came for frame `at` of the monitoring ring, once, dropping what came before it.
    fn at(&mut self, at: i64) -> Option<[f32; 2]> {
        let old = ((at - self.from).max(0) as usize).min(self.frames.len());
        self.frames.drain(..old);
        self.from += old as i64;
        if self.from != at || self.frames.is_empty() {
            return None;
        }
        self.from += 1;
        self.frames.pop_front().filter(|f| !f[0].is_nan())
    }
}

struct Writer {
    plan: RecordPlan,
    rate: u32,
    ch: usize,
    lanes: Vec<Lane>,
    /// The timeline frame the next input frame lands on, fractional while the rate isn't 1.
    pos: Option<f64>,
    pass: usize,
    first: Option<i64>,
    real: i64,
    /// Frames in the open files, padding included.
    written: i64,
    /// Where the file's frames fall on the timeline, from where it starts, while a lane moves.
    warp: Vec<(i64, i64)>,
    /// A partial last pass must never replace a complete pass's timing map.
    complete_warp: Vec<(i64, i64)>,
    /// Where the open file starts on the timeline.
    origin: i64,
    live: Live,
    /// Input frames taken so far, the first being where the monitoring ring was when it started.
    taken: i64,
}

fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
    let s = s.trim().to_string();
    if s.is_empty() { "Track".into() } else { s }
}

fn next_free(dir: &Path, name: &str) -> PathBuf {
    let base = safe(name);
    (1..).map(|n| dir.join(format!("{base}-{n:03}.wav"))).find(|p| !p.exists()).expect("a free name")
}

impl Writer {
    fn new(plan: RecordPlan, rate: u32, ch: usize, live: Live) -> Self {
        let lanes = plan.targets.iter().cloned().map(|target| Lane { wet: target.printed.then(Printed::default), target, peak: [0.0; 2], count: 0, fresh: Vec::new(), open: None, done: Vec::new() }).collect();
        *live.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
        Self { plan, rate, ch, lanes, pos: None, pass: 0, first: None, real: 0, written: 0, warp: Vec::new(), complete_warp: Vec::new(), origin: 0, live, taken: 0 }
    }

    /// Keep a piece of a track's input FX output for when its input is written.
    fn wet(&mut self, w: &Wet) {
        if let Some(p) = self.lanes.iter_mut().find(|l| l.target.track == w.track).and_then(|l| l.wet.as_mut()) {
            p.take(w);
        }
    }

    /// How many more input frames can be written with their input FX output to hand, the
    /// first input frame having come in at frame `mix` of the monitoring ring.
    fn ready(&self, mix: i64) -> usize {
        let next = mix + self.taken;
        self.lanes.iter().filter_map(|l| l.wet.as_ref()).map(|p| (p.end() - next).max(0) as usize).min().unwrap_or(usize::MAX)
    }

    /// Hand the peaks summed so far to the live takes.
    fn publish(&mut self) {
        if self.lanes.iter().all(|l| l.fresh.is_empty()) {
            return;
        }
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        for lane in &mut self.lanes {
            if let Some(t) = live.iter_mut().find(|t| t.track == lane.target.track) {
                t.peaks.append(&mut lane.fresh);
            }
        }
    }

    fn close(&mut self) -> std::io::Result<()> {
        for lane in &mut self.lanes {
            if let Some((path, wav)) = lane.open.take() {
                wav.finalize().map_err(std::io::Error::other)?;
                lane.done.push((path, self.real, self.written));
            }
        }
        self.real = 0;
        self.written = 0;
        Ok(())
    }

    fn open(&mut self, pos: i64) -> std::io::Result<()> {
        let (pad, origin) = match self.plan.looping {
            Some((a, _)) if self.pass == 0 => (((pos - a).max(0) as f64 / self.speed_at(pos as f64)).round() as i64, a),
            Some((a, _)) => (0, a),
            None => (0, pos),
        };
        self.first.get_or_insert(pos);
        self.written = pad;
        self.origin = origin;
        self.warp.clear();
        if self.plan.speed.as_ref().is_some_and(|s| s.lane.is_some()) {
            self.warp.extend([(0, 0), (pos - origin, pad)]);
            self.warp.dedup();
        }
        self.publish();
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        live.clear();
        for lane in &mut self.lanes {
            live.push(LiveTake { track: lane.target.track, start: pos, peaks: Vec::new(), path: None });
            lane.peak = [0.0; 2];
            lane.count = 0;
            lane.fresh.clear();
        }
        drop(live);
        for lane in &mut self.lanes {
            std::fs::create_dir_all(&lane.target.dir)?;
            let path = next_free(&lane.target.dir, &lane.target.name);
            let spec = hound::WavSpec { channels: if lane.target.right.is_some() { 2 } else { 1 }, sample_rate: self.rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
            let mut wav = hound::WavWriter::create(&path, spec).map_err(std::io::Error::other)?;
            for _ in 0..pad * spec.channels as i64 {
                wav.write_sample(0.0f32).map_err(std::io::Error::other)?;
            }
            lane.open = Some((path, wav));
        }
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        for (take, lane) in live.iter_mut().zip(&self.lanes) {
            take.path = lane.open.as_ref().map(|(p, _)| p.clone());
        }
        Ok(())
    }

    fn speed_at(&self, at: f64) -> f64 {
        self.plan.speed.as_ref().map_or(1.0, |s| s.at(at, self.rate))
    }

    /// Write input frames, interleaved, the first landing on timeline frame `start` and having
    /// come in at frame `mix` of the monitoring ring.
    fn samples(&mut self, start: i64, mix: i64, mut it: impl Iterator<Item = f32>) -> std::io::Result<()> {
        if start == i64::MIN {
            return Ok(());
        }
        let mut at = *self.pos.get_or_insert(start as f64);
        let warping = self.plan.speed.as_ref().is_some_and(|s| s.lane.is_some());
        let every = (self.rate as i64 / 20).max(1);
        let mut frame = [0.0f32; MAX_INPUTS];
        'frames: loop {
            for s in frame.iter_mut().take(self.ch) {
                match it.next() {
                    Some(v) => *s = v,
                    None => break 'frames,
                }
            }
            let came = mix + self.taken;
            self.taken += 1;
            let pos = at.floor() as i64;
            if let Some((a, b)) = self.plan.looping
                && pos >= b
            {
                at = a as f64 + (at - b as f64).min((b - a) as f64 - 1.0).max(0.0);
                if !self.warp.is_empty() && (self.complete_warp.is_empty() || self.pass == 1) {
                    self.end_warp(b);
                    std::mem::swap(&mut self.warp, &mut self.complete_warp);
                }
                self.close()?;
                self.pass += 1;
            }
            let pos = at.floor() as i64;
            if self.pass == 0 && pos < self.plan.from {
                at += self.speed_at(at);
                continue;
            }
            if self.lanes.first().is_some_and(|l| l.open.is_none()) {
                self.open(pos)?;
            }
            for lane in &mut self.lanes {
                let Some((_, wav)) = lane.open.as_mut() else { continue };
                let t = &lane.target;
                let dry = [frame.get(t.left).copied().unwrap_or(0.0), t.right.map_or(0.0, |r| frame.get(r).copied().unwrap_or(0.0))];
                let [l, r] = lane.wet.as_mut().and_then(|p| p.at(came)).unwrap_or(dry);
                wav.write_sample(l).map_err(std::io::Error::other)?;
                let r = match t.right {
                    Some(_) => {
                        wav.write_sample(r).map_err(std::io::Error::other)?;
                        r
                    }
                    None => l,
                };
                lane.peak = if lane.count == 0 { [l.min(r), l.max(r)] } else { [lane.peak[0].min(l.min(r)), lane.peak[1].max(l.max(r))] };
                lane.count += 1;
                if lane.count == LIVE_FRAMES {
                    lane.fresh.push(lane.peak);
                    lane.count = 0;
                }
            }
            self.real += 1;
            self.written += 1;
            at += self.speed_at(at);
            if warping && self.written % every == 0 {
                self.warp.push((at.round() as i64 - self.origin, self.written));
            }
        }
        self.pos = Some(at);
        self.publish();
        Ok(())
    }

    fn end_warp(&mut self, end: i64) {
        if let Some(last) = self.warp.last_mut() {
            if last.1 == self.written {
                last.0 = end - self.origin;
            } else {
                self.warp.push((end - self.origin, self.written));
            }
        }
    }

    fn finish(mut self) -> std::io::Result<Vec<Recording>> {
        let end = self.pos.map(|p| p.round() as i64);
        if let Some(end) = end {
            self.end_warp(self.plan.looping.map_or(end, |(_, b)| end.min(b)));
        }
        self.close()?;
        let Some(first) = self.first else { return Ok(Vec::new()) };
        let end = end.unwrap_or(first);
        let warp = if self.complete_warp.is_empty() { std::mem::take(&mut self.warp) } else { std::mem::take(&mut self.complete_warp) };
        let pace = self.plan.looping.map_or(1.0, |(a, _)| self.speed_at(a as f64));
        let mut out = Vec::new();
        for lane in self.lanes {
            match self.plan.looping {
                Some((a, b)) => {
                    // Before the first wrap the file only covers the elapsed part of the
                    // loop, including silence padded from the loop start.
                    let len = if self.pass == 0 { end.min(b) - a } else { b - a };
                    let keep_all = lane.done.len() == 1;
                    let (keep, drop): (Vec<_>, Vec<_>) = lane.done.into_iter().partition(|(_, real, _)| keep_all || *real as f64 * pace >= (len / 10).max(1) as f64);
                    for (p, ..) in drop {
                        let _ = std::fs::remove_file(p);
                    }
                    let real = keep.iter().map(|d| d.2).max().unwrap_or(0);
                    out.push(Recording { track: lane.target.track, files: keep.into_iter().map(|(p, ..)| p).collect(), position: a, length: len, real, warp: warp.clone() });
                }
                None => {
                    let real = lane.done.first().map_or(0, |d| d.1);
                    let length = if self.plan.speed.is_some() { end - first } else { real };
                    out.push(Recording { track: lane.target.track, files: lane.done.into_iter().map(|(p, ..)| p).collect(), position: first, length, real, warp: warp.clone() });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(looping: Option<(i64, i64)>) -> (Writer, Live, PathBuf) {
        let dir = daw_core::scratch::path("daw-live");
        let target = RecordTarget { track: TrackId(7), left: 0, right: Some(1), dir: dir.clone(), name: "Vox".into(), printed: false };
        let live = Live::default();
        (Writer::new(RecordPlan { targets: vec![target], from: 1_000, looping, speed: None }, 48_000, 2, live.clone()), live, dir)
    }

    #[test]
    #[ignore = "writes ten minutes of stereo WAV data to the temporary directory"]
    fn ten_minute_punch_and_loop_soak() {
        const PASS: i64 = 48000 * 30;
        let (mut w, _, dir) = writer(Some((1000, 1000 + PASS)));
        let block = [0.125f32; 128];
        // Punch in after 1000 frames, then span twenty passes across block boundaries.
        for _ in 0..(PASS * 20 + 1000) / 64 {
            w.samples(0, 0, block.iter().copied()).unwrap();
        }
        w.samples(0, 0, block[..80].iter().copied()).unwrap();
        let result = w.finish().unwrap();
        assert_eq!(result.len(), 1);
        let take = &result[0];
        assert_eq!((take.position, take.length, take.files.len()), (1000, PASS, 20));
        for path in &take.files {
            let mut wav = hound::WavReader::open(path).unwrap();
            assert_eq!(wav.duration(), PASS as u32);
            assert_eq!(wav.spec().channels, 2);
            assert_eq!(wav.samples::<f32>().next().unwrap().unwrap(), 0.125);
            wav.seek(PASS as u32 - 1).unwrap();
            assert_eq!(wav.samples::<f32>().next().unwrap().unwrap(), 0.125);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn live_takes_follow_the_audio_as_it_is_written() {
        let (mut w, live, dir) = writer(None);
        let frames = LIVE_FRAMES as usize * 10 + 5;
        let input: Vec<f32> = (0..frames).flat_map(|i| if i < LIVE_FRAMES as usize { [0.5, -0.25] } else { [0.1, 0.1] }).collect();
        w.samples(1_000, 0, input.into_iter()).unwrap();
        {
            let live = live.lock().unwrap();
            assert_eq!(live.len(), 1);
            assert_eq!((live[0].track, live[0].start), (TrackId(7), 1_000));
            assert_eq!(live[0].peaks.len(), 10, "only whole peaks are shown");
            assert_eq!(live[0].peaks[0], [-0.25, 0.5]);
            assert_eq!(live[0].peaks[1], [0.1, 0.1]);
        }
        w.finish().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn each_loop_pass_starts_the_live_take_again() {
        let (mut w, live, dir) = writer(Some((0, LIVE_FRAMES * 4)));
        let input = vec![0.2f32; LIVE_FRAMES as usize * 6 * 2];
        w.samples(LIVE_FRAMES * 2, 0, input.into_iter()).unwrap();
        let take = live.lock().unwrap()[0].clone();
        assert_eq!(take.start, 0, "the second pass starts at the loop start");
        assert_eq!(take.peaks.len(), 4);
        w.finish().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stopping_inside_the_first_loop_keeps_the_recorded_speed() {
        let (mut w, _, dir) = writer(Some((0, 48_000)));
        w.samples(12_000, 0, std::iter::repeat_n(0.3f32, 12_000 * 2)).unwrap();
        let r = w.finish().unwrap().pop().unwrap();
        assert_eq!((r.position, r.length, r.real), (0, 24_000, 24_000));
        let item = r.into_item(48_000.0, false, None, false).unwrap();
        assert_eq!((item.length, item.rate), (0.5, 1.0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_partial_last_pass_keeps_the_full_rate_map_even_with_unit_average_rate() {
        let (mut w, _, dir) = writer(Some((0, 48_000)));
        w.plan.from = 0;
        let mut lane = daw_core::Lane::new(daw_core::Target::PlayRate);
        lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.5), daw_core::Point::new(0.25, 1.5)]);
        lane.curve.points[0].shape = daw_core::Shape::Square;
        w.plan.speed = Some(Speed { rate: 1.0, lane: Some(lane) });
        w.samples(0, 0, std::iter::repeat_n(0.3f32, 50_400 * 2)).unwrap();
        let r = w.finish().unwrap().pop().unwrap();
        assert_eq!((r.real, r.length), (48_000, 48_000));
        assert_eq!(r.warp.last(), Some(&(48_000, 48_000)));
        let item = r.into_item(48_000.0, false, None, false).unwrap();
        assert!(item.stretch.iter().any(|m| m.pos == 0.25 && m.source == 0.5));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn at_a_rate_audio_is_recorded_in_real_time_and_covers_the_timeline_it_passed() {
        let rated = |looping, name: &str| {
            let (mut w, ..) = writer(looping);
            let dir = daw_core::scratch::path(&format!("daw-live-rate-{name}"));
            w.lanes[0].target.dir = dir.clone();
            (w, dir)
        };
        let (mut w, dir) = rated(None, "steady");
        w.plan.speed = Some(Speed { rate: 2.0, lane: None });
        w.samples(800, 0, std::iter::repeat_n(0.3f32, 4_000 * 2)).unwrap();
        let r = w.finish().unwrap();
        assert_eq!(r[0].position, 1_000, "the count in still ends where the timeline reaches it");
        assert_eq!((r[0].real, r[0].length), (3_900, 7_800), "each real frame passed two of the timeline");
        assert!(r[0].warp.is_empty());
        let got = hound::WavReader::open(&r[0].files[0]).unwrap().len();
        assert_eq!(got, 3_900 * 2, "the file holds what was played, in real time");
        let _ = std::fs::remove_dir_all(dir);

        let (mut w, dir) = rated(Some((0, 9_600)), "loop");
        w.plan.speed = Some(Speed { rate: 0.5, lane: None });
        w.samples(2_400, 0, std::iter::repeat_n(0.3f32, 30_000 * 2)).unwrap();
        let r = w.finish().unwrap();
        assert_eq!((r[0].length, r[0].real), (9_600, 19_200), "a whole pass at half speed takes twice as long");
        let _ = std::fs::remove_dir_all(dir);

        let (mut w, dir) = rated(None, "lane");
        let mut lane = daw_core::Lane::new(daw_core::Target::PlayRate);
        lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 1.0), daw_core::Point::new(1.0, 2.0)]);
        lane.curve.points[0].shape = daw_core::Shape::Square;
        w.plan.speed = Some(Speed { rate: 1.0, lane: Some(lane) });
        w.samples(1_000, 0, std::iter::repeat_n(0.3f32, 96_000 * 2)).unwrap();
        let r = w.finish().unwrap();
        let warp = &r[0].warp;
        assert_eq!((warp[0], *warp.last().unwrap()), ((0, 0), (r[0].length, r[0].real)));
        let at = |frame: i64| warp[warp.partition_point(|w| w.1 < frame)];
        assert!((at(47_000).0 - 47_000).abs() < 2_400, "at 1 until the lane doubles a second in: {:?}", at(47_000));
        assert_eq!(r[0].length, 47_000 + 49_000 * 2, "then each real frame passes two");
        let _ = std::fs::remove_dir_all(dir);
    }
}
