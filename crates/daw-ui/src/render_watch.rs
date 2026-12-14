//! The render window's view of a render as it runs: progress, the file's wave drawn as it's
//! made with where it goes over 0 dB, and pausing and stopping it, as REAPER's render progress
//! window has.

use crate::media::RenderMsg;
use rune_ui::Waker;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// Columns of the wave, across the whole file.
pub const BINS: usize = 1200;

/// How often the render thread sends what it has made.
const EVERY: Duration = Duration::from_millis(40);

/// A file's wave across [`BINS`] columns, a lane for each of its channels: each column's
/// loudest sample in each lane and whether it went over 0 dB, column by column.
#[derive(Clone, Default)]
pub struct Wave {
    pub lanes: usize,
    pub peaks: Vec<f32>,
    pub over: Vec<bool>,
}

impl Wave {
    /// Empty, with `lanes` lanes.
    pub fn clear(&mut self, lanes: usize) {
        self.lanes = lanes.max(1);
        self.peaks.clear();
        self.peaks.resize(self.lanes * BINS, 0.0);
        self.over.clear();
        self.over.resize(self.lanes * BINS, false);
    }

    /// Lane `lane` of column `bin`: its loudest sample, and whether it went over.
    pub fn at(&self, lane: usize, bin: usize) -> (f32, bool) {
        let k = bin * self.lanes + lane;
        (self.peaks.get(k).copied().unwrap_or(0.0), self.over.get(k).copied().unwrap_or(false))
    }
}

/// Pause and stop, set by the window and read by the render thread.
#[derive(Default)]
pub struct Control {
    pub paused: AtomicBool,
    pub stopped: AtomicBool,
}

/// The render window's state: the file being made and how far it has got.
pub struct Watch {
    pub control: Arc<Control>,
    pub file: usize,
    pub files: usize,
    pub name: String,
    pub wave: Wave,
    /// The columns made so far.
    pub filled: usize,
    pub peak: f32,
    pub overs: u64,
    pub done: f32,
    /// Seconds of sound the whole render makes.
    pub secs: f64,
    pub started: Instant,
    /// When it was paused, and how long it has been paused before that.
    pub paused_at: Option<Instant>,
    pub paused_for: Duration,
    /// How long it took, once it's done.
    pub took: Option<Duration>,
    pub stopped: bool,
    /// The window is up: a running render can be hidden and carry on.
    pub shown: bool,
}

impl Watch {
    pub fn new(files: usize, secs: f64) -> Watch {
        Watch {
            control: Arc::default(),
            file: 0,
            files,
            name: String::new(),
            wave: Wave::default(),
            filled: 0,
            peak: 0.0,
            overs: 0,
            done: 0.0,
            secs,
            started: Instant::now(),
            paused_at: None,
            paused_for: Duration::ZERO,
            took: None,
            stopped: false,
            shown: true,
        }
    }

    /// Time spent rendering, leaving out time paused.
    pub fn elapsed(&self) -> Duration {
        if let Some(t) = self.took {
            return t;
        }
        let paused = self.paused_for + self.paused_at.map_or(Duration::ZERO, |p| p.elapsed());
        self.started.elapsed().saturating_sub(paused)
    }

    /// Seconds of sound made each second.
    pub fn speed(&self) -> f64 {
        self.secs * self.done as f64 / self.elapsed().as_secs_f64().max(1e-3)
    }

    /// How long the rest should take at the speed so far.
    pub fn remaining(&self) -> Option<Duration> {
        (self.done > 0.02 && self.took.is_none()).then(|| self.elapsed().mul_f64((1.0 - self.done as f64) / self.done as f64))
    }

    pub fn paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn set_paused(&mut self, on: bool) {
        if on == self.paused() || self.took.is_some() {
            return;
        }
        self.control.paused.store(on, Ordering::Relaxed);
        match self.paused_at.take() {
            Some(at) => self.paused_for += at.elapsed(),
            None => self.paused_at = Some(Instant::now()),
        }
    }

    pub fn stopping(&self) -> bool {
        self.took.is_none() && self.control.stopped.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.control.stopped.store(true, Ordering::Relaxed);
        self.set_paused(false);
        self.control.paused.store(false, Ordering::Relaxed);
    }

    /// Take news from the render thread.
    pub fn hear(&mut self, m: &RenderMsg) {
        match m {
            RenderMsg::File { index, name } => {
                self.file = *index;
                self.name.clone_from(name);
                self.wave.clear(self.wave.lanes);
                self.filled = 0;
            }
            RenderMsg::Wave { from, lanes, peaks, over, peak, overs } => {
                if self.wave.lanes != *lanes {
                    self.wave.clear(*lanes);
                }
                let at = from * lanes;
                let n = peaks.len().min(self.wave.peaks.len().saturating_sub(at));
                self.wave.peaks[at..at + n].copy_from_slice(&peaks[..n]);
                self.wave.over[at..at + n].copy_from_slice(&over[..n]);
                self.filled = self.filled.max((from + peaks.len() / lanes.max(&1)).min(BINS));
                self.peak = self.peak.max(*peak);
                self.overs = *overs;
            }
            RenderMsg::Progress(p) => self.done = *p,
            RenderMsg::Done(_) | RenderMsg::Stopped => {
                if let Some(at) = self.paused_at.take() {
                    self.paused_for += at.elapsed();
                }
                self.took = Some(self.elapsed());
                self.stopped = matches!(m, RenderMsg::Stopped);
                if !self.stopped {
                    self.done = 1.0;
                }
            }
        }
    }
}

impl crate::app::State {
    /// Pause the running render, or carry it on.
    pub fn pause_render(&mut self) {
        if self.rendering.is_some()
            && let Some(w) = &mut self.render_watch
        {
            if w.stopping() { return }
            let on = !w.paused();
            w.set_paused(on);
            self.notice = Some(if on { "Render paused" } else { "Rendering…" }.into());
        }
    }

    /// Stop the running render, and the queue behind it. Files already written stay.
    pub fn stop_render(&mut self) {
        if self.rendering.is_some()
            && let Some(w) = &mut self.render_watch
        {
            w.stop();
            self.render_queue_running = false;
            self.notice = Some("Stopping render…".into());
        }
    }

    pub fn show_render_window(&mut self) {
        if let Some(w) = &mut self.render_watch {
            w.shown = true;
        }
    }

    /// Close the render window: a running render carries on out of sight.
    pub fn close_render_window(&mut self) {
        match &mut self.render_watch {
            Some(w) if self.rendering.is_some() => w.shown = false,
            _ => self.render_watch = None,
        }
    }
}

/// The render thread's side: it folds each chunk into the wave's columns, sends what's new
/// now and then, and waits while paused.
pub struct Watcher {
    tx: Sender<RenderMsg>,
    wake: Option<Waker>,
    pub control: Arc<Control>,
    /// Holds the render to a speed, when one is set.
    pub pace: Pace,
    files: f32,
    file: usize,
    shown: u32,
    wave: Wave,
    /// The file is written in mono, so its channels fold into one lane.
    mono: bool,
    /// The first column not yet sent in full, and the last one touched.
    sent: usize,
    upto: usize,
    peak: f32,
    overs: u64,
    last: Instant,
}

impl Watcher {
    pub fn new(tx: Sender<RenderMsg>, wake: Option<Waker>, control: Arc<Control>, files: usize) -> Watcher {
        Watcher { tx, wake, control, pace: Pace::new(None, 0.0), files: files.max(1) as f32, file: 0, shown: 0, wave: Wave::default(), mono: false, sent: 0, upto: 0, peak: 0.0, overs: 0, last: Instant::now() }
    }

    pub fn tell(&self, m: RenderMsg) {
        let _ = self.tx.send(m);
        if let Some(w) = &self.wake {
            w();
        }
    }

    pub fn stopped(&self) -> bool {
        self.control.stopped.load(Ordering::Relaxed)
    }

    /// Start on file `index`, called `name`, written in mono or with every channel rendered.
    pub fn file(&mut self, index: usize, name: String, mono: bool) {
        self.file = index;
        self.mono = mono;
        self.wave.clear(self.wave.lanes);
        (self.sent, self.upto) = (0, 0);
        self.tell(RenderMsg::File { index, name });
    }

    /// Wait out a pause before publishing progress, even on the first chunk.
    pub fn step(&mut self, p: f32) -> bool {
        self.pace.wait(p / 0.85, &self.control);
        while self.control.paused.load(Ordering::Relaxed) && !self.stopped() {
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.stopped() { return false }
        let pct = (((self.file as f32 + p.clamp(0.0, 1.0)) / self.files) * 1000.0) as u32;
        if pct > self.shown {
            self.shown = pct;
            self.tell(RenderMsg::Progress(pct as f32 / 1000.0));
        }
        !self.stopped()
    }

    /// Fold a chunk of the render into the wave, then [`Watcher::step`] to `p`.
    pub fn chunk(&mut self, c: &daw_engine::Chunk<'_>, p: f32) -> bool {
        let ch = c.channels.max(1);
        let lanes = if self.mono { 1 } else { ch };
        if self.wave.lanes != lanes {
            self.wave.clear(lanes);
        }
        let frames = c.frames.max(1) as u64;
        for (i, f) in c.audio.chunks_exact(ch).enumerate() {
            let bin = (((c.at + i) as u64 * BINS as u64) / frames) as usize;
            if bin >= BINS {
                break;
            }
            for lane in 0..lanes {
                let v = if self.mono { f.iter().fold(0.0f32, |m, s| m.max(s.abs())) } else { f[lane].abs() };
                let k = bin * lanes + lane;
                self.wave.peaks[k] = self.wave.peaks[k].max(v);
                if v > 1.0 {
                    self.wave.over[k] = true;
                    self.overs += 1;
                }
                self.peak = self.peak.max(v);
            }
            self.upto = self.upto.max(bin);
        }
        if self.last.elapsed() >= EVERY {
            self.flush();
        }
        self.step(p)
    }

    /// Send the columns made since last time.
    pub fn flush(&mut self) {
        if self.upto < self.sent {
            return;
        }
        let lanes = self.wave.lanes.max(1);
        let span = self.sent * lanes..(self.upto.min(BINS - 1) + 1) * lanes;
        let (peaks, over) = (self.wave.peaks.get(span.clone()).unwrap_or_default().to_vec(), self.wave.over.get(span).unwrap_or_default().to_vec());
        self.tell(RenderMsg::Wave { from: self.sent, lanes, peaks, over, peak: self.peak, overs: self.overs });
        self.sent = self.upto;
        self.last = Instant::now();
    }
}

/// Holds a render to a multiple of real time, as REAPER's limited render speeds.
pub struct Pace {
    limit: Option<f64>,
    began: std::time::Instant,
    /// Seconds of sound the whole job makes.
    secs: f64,
}

impl Pace {
    pub fn new(limit: Option<f64>, secs: f64) -> Self {
        Pace { limit, began: std::time::Instant::now(), secs }
    }

    /// Wait until the share `done` of the job is due.
    fn wait(&self, done: f32, control: &Control) {
        let Some(x) = self.limit else { return };
        let due = std::time::Duration::from_secs_f64((self.secs * done.clamp(0.0, 1.0) as f64 / x).max(0.0));
        while let Some(rest) = due.checked_sub(self.began.elapsed()) {
            if control.stopped.load(Ordering::Relaxed) { break }
            std::thread::sleep(rest.min(Duration::from_millis(20)));
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use daw_engine::Chunk;

    #[test]
    fn the_wave_fills_as_chunks_come_and_marks_where_it_goes_over() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Watcher::new(tx, None, Arc::default(), 1);
        let mut watch = Watch::new(1, 1.0);
        w.file(0, "Song.wav".into(), false);
        let frames = BINS * 10;
        let mut quiet: Vec<f32> = (0..frames).map(|k| if k % 2 == 0 { 0.25 } else { 0.5 }).collect();
        quiet[frames / 2 + 3] = 1.5;
        for (k, half) in quiet.chunks(frames / 2).enumerate() {
            assert!(w.chunk(&Chunk { done: 0.5 * (k + 1) as f32, audio: half, channels: 2, at: k * frames / 4, frames: frames / 2 }, 0.5 * (k + 1) as f32));
            w.flush();
        }
        for m in rx.try_iter() {
            watch.hear(&m);
        }
        assert_eq!((watch.name.as_str(), watch.filled, watch.overs), ("Song.wav", BINS, 1));
        assert!((watch.peak - 1.5).abs() < 1e-6);
        assert!((watch.done - 1.0).abs() < 1e-6);
        assert_eq!(watch.wave.lanes, 2, "a lane for each channel");
        let over: Vec<(usize, usize)> = (0..BINS).flat_map(|k| [(k, 0), (k, 1)]).filter(|&(k, l)| watch.wave.at(l, k).1).collect();
        assert_eq!(over, [(BINS / 2, 1)], "the right channel went over");
        assert!((0..BINS).all(|k| watch.wave.at(0, k).0 == 0.25 && watch.wave.at(1, k).0 == if k == BINS / 2 { 1.5 } else { 0.5 }));
    }

    #[test]
    fn a_mono_file_folds_its_channels_into_one_lane() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Watcher::new(tx, None, Arc::default(), 1);
        let mut watch = Watch::new(1, 1.0);
        w.file(0, "Bass.wav".into(), true);
        let audio: Vec<f32> = (0..BINS * 2).map(|k| if k % 2 == 0 { 0.25 } else { -0.5 }).collect();
        w.chunk(&Chunk { done: 1.0, audio: &audio, channels: 2, at: 0, frames: BINS }, 1.0);
        w.flush();
        for m in rx.try_iter() {
            watch.hear(&m);
        }
        assert_eq!((watch.wave.lanes, watch.filled), (1, BINS));
        assert!((0..BINS).all(|k| watch.wave.at(0, k).0 == 0.5));
    }

    #[test]
    fn a_paused_render_waits_and_a_stopped_one_ends() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watch = Watch::new(1, 1.0);
        let mut w = Watcher::new(tx, None, watch.control.clone(), 1);
        watch.set_paused(true);
        let control = watch.control.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            control.stopped.store(true, Ordering::Relaxed);
        });
        let began = Instant::now();
        assert!(!w.step(0.5), "it ends once stopped");
        assert!(began.elapsed() >= Duration::from_millis(50), "it waited while paused");
        stopper.join().unwrap();
        assert!(!rx.try_iter().any(|m| matches!(m, RenderMsg::Progress(_))), "a paused first chunk must not advance progress");
    }
}
