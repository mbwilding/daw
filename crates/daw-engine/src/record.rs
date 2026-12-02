//! Recording. The input callback feeds one ring that a writer thread drains to WAV files and
//! another the processor reads for monitoring. Recorded audio is placed by matching the input
//! capture time against the playback time of a known playhead position, which takes both
//! device latencies into account.

use crate::processor::Shared;
use daw_core::TrackId;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_INPUTS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct RecordTarget {
    pub track: TrackId,
    pub left: usize,
    pub right: Option<usize>,
    /// Files go in `dir` as `{name}-001.wav` and so on.
    pub dir: PathBuf,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordPlan {
    pub targets: Vec<RecordTarget>,
    /// Audio before this timeline frame is dropped, as during a count-in.
    pub from: i64,
    /// The loop range in frames, when passes become takes.
    pub looping: Option<(i64, i64)>,
}

/// One track's recorded audio. Each loop pass is its own file, starting at the loop start;
/// without looping there is one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub track: TrackId,
    pub files: Vec<PathBuf>,
    pub position: i64,
    pub length: i64,
}

/// A playhead position and the time its first frame reaches the speakers, written by the
/// output callback and read by the input callback without locking.
#[derive(Default)]
pub(crate) struct Anchor {
    seq: AtomicU64,
    pos: AtomicI64,
    nanos: AtomicU64,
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
    rolling: bool,
}

fn push(p: &mut rtrb::Producer<f32>, n: usize, it: impl Iterator<Item = f32>) -> bool {
    match p.write_chunk_uninit(n) {
        Ok(chunk) => {
            chunk.fill_from_iter(it);
            true
        }
        Err(_) => false,
    }
}

impl Capture {
    pub(crate) fn new(shared: Arc<Shared>, disk: rtrb::Producer<f32>, mix: rtrb::Producer<f32>) -> Self {
        Self { shared, disk, mix, rolling: false }
    }

    /// Take a block of interleaved input. `start` gives the timeline frame of the block's first
    /// frame, or `None` while the transport isn't rolling.
    pub(crate) fn input(&mut self, data: &[f32], channels: usize, start: impl FnOnce() -> Option<i64>) {
        let s = &*self.shared;
        let channels = channels.max(1);
        let ch = channels.min(MAX_INPUTS);
        let frames = data.len() / channels;
        s.in_channels.store(ch as u32, Ordering::Relaxed);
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
        if s.monitoring.load(Ordering::Relaxed) {
            push(&mut self.mix, frames * ch, samples());
        }
        let recording = s.recording.load(Ordering::Acquire);
        if recording && !self.rolling {
            if let Some(at) = start() {
                s.rec_start.store(at, Ordering::Release);
                self.rolling = true;
            }
        } else if !recording {
            self.rolling = false;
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
    pub fn start(shared: Arc<Shared>, tap: Tap, plan: RecordPlan, rate: u32) -> Session {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("record".into())
            .spawn(move || {
                let mut ring = tap.lock().unwrap_or_else(|e| e.into_inner());
                let stale = ring.slots();
                if let Ok(c) = ring.read_chunk(stale) {
                    c.commit_all();
                }
                shared.rec_start.store(i64::MIN, Ordering::Relaxed);
                shared.recording.store(true, Ordering::Release);
                let ch = (shared.in_channels.load(Ordering::Relaxed) as usize).clamp(1, MAX_INPUTS);
                let mut w = Writer::new(plan, rate, ch);
                let mut stopping_since: Option<Instant> = None;
                let result = loop {
                    let n = ring.slots() / ch * ch;
                    if n > 0 {
                        let chunk = ring.read_chunk(n).expect("slots were counted");
                        let (a, b) = chunk.as_slices();
                        let start = shared.rec_start.load(Ordering::Acquire);
                        let r = w.samples(start, a.iter().chain(b).copied());
                        chunk.commit_all();
                        if let Err(e) = r {
                            break Err(e);
                        }
                        continue;
                    }
                    if flag.load(Ordering::Acquire) {
                        let since = *stopping_since.get_or_insert_with(Instant::now);
                        if !shared.capturing.load(Ordering::Acquire) || since.elapsed() > Duration::from_millis(500) {
                            break Ok(());
                        }
                    }
                    std::thread::sleep(Duration::from_millis(4));
                };
                shared.recording.store(false, Ordering::Release);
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
    open: Option<(PathBuf, Wav)>,
    /// Finished files and how many frames of each were recorded rather than padding.
    done: Vec<(PathBuf, i64)>,
}

struct Writer {
    plan: RecordPlan,
    rate: u32,
    ch: usize,
    lanes: Vec<Lane>,
    pos: Option<i64>,
    pass: usize,
    first: Option<i64>,
    real: i64,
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
    fn new(plan: RecordPlan, rate: u32, ch: usize) -> Self {
        let lanes = plan.targets.iter().cloned().map(|target| Lane { target, open: None, done: Vec::new() }).collect();
        Self { plan, rate, ch, lanes, pos: None, pass: 0, first: None, real: 0 }
    }

    fn close(&mut self) -> std::io::Result<()> {
        for lane in &mut self.lanes {
            if let Some((path, wav)) = lane.open.take() {
                wav.finalize().map_err(std::io::Error::other)?;
                lane.done.push((path, self.real));
            }
        }
        self.real = 0;
        Ok(())
    }

    fn open(&mut self, pos: i64) -> std::io::Result<()> {
        let pad = match self.plan.looping {
            Some((a, _)) if self.pass == 0 => (pos - a).max(0),
            _ => 0,
        };
        self.first.get_or_insert(pos);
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
        Ok(())
    }

    fn samples(&mut self, start: i64, mut it: impl Iterator<Item = f32>) -> std::io::Result<()> {
        if start == i64::MIN {
            return Ok(());
        }
        let mut pos = *self.pos.get_or_insert(start);
        let mut frame = [0.0f32; MAX_INPUTS];
        'frames: loop {
            for s in frame.iter_mut().take(self.ch) {
                match it.next() {
                    Some(v) => *s = v,
                    None => break 'frames,
                }
            }
            if let Some((a, b)) = self.plan.looping
                && pos >= b
            {
                pos = a;
                self.close()?;
                self.pass += 1;
            }
            if self.pass == 0 && pos < self.plan.from {
                pos += 1;
                continue;
            }
            if self.lanes.first().is_some_and(|l| l.open.is_none()) {
                self.open(pos)?;
            }
            for lane in &mut self.lanes {
                let Some((_, wav)) = lane.open.as_mut() else { continue };
                let t = &lane.target;
                wav.write_sample(frame.get(t.left).copied().unwrap_or(0.0)).map_err(std::io::Error::other)?;
                if let Some(r) = t.right {
                    wav.write_sample(frame.get(r).copied().unwrap_or(0.0)).map_err(std::io::Error::other)?;
                }
            }
            self.real += 1;
            pos += 1;
        }
        self.pos = Some(pos);
        Ok(())
    }

    fn finish(mut self) -> std::io::Result<Vec<Recording>> {
        self.close()?;
        let Some(first) = self.first else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for lane in self.lanes {
            match self.plan.looping {
                Some((a, b)) => {
                    let len = b - a;
                    let keep_all = lane.done.len() == 1;
                    let (keep, drop): (Vec<_>, Vec<_>) = lane.done.into_iter().partition(|(_, real)| keep_all || *real >= (len / 10).max(1));
                    for (p, _) in drop {
                        let _ = std::fs::remove_file(p);
                    }
                    out.push(Recording { track: lane.target.track, files: keep.into_iter().map(|(p, _)| p).collect(), position: a, length: len });
                }
                None => {
                    let length = lane.done.first().map_or(0, |d| d.1);
                    out.push(Recording { track: lane.target.track, files: lane.done.into_iter().map(|(p, _)| p).collect(), position: first, length });
                }
            }
        }
        Ok(out)
    }
}
