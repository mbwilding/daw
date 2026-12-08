//! Frames for the editors at the display's refresh: a thread waits for each vblank and asks the
//! editors with something to show to draw then, so a fast screen gets every frame and an idle
//! editor draws nothing. It runs only while an editor is open. Each platform gives the vblank to
//! wait on ([`Vblank`]) and the way a frame reaches the editor's thread ([`Post`]).

use crate::effect::Shared;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A frame of a 60 Hz display, for clocks that can't say.
pub(crate) const FRAME: Duration = Duration::from_micros(16_667);

/// What the frames thread waits on for the display.
pub(crate) trait Vblank: Sized {
    fn new() -> Self;
    /// Wait until the display next refreshes.
    fn wait(&mut self);
}

/// Ask an editor's thread to draw, saying whether the ask went.
pub(crate) type Post = Box<dyn Fn() -> bool + Send + Sync>;

/// A count that moves whenever the values an editor shows change.
pub(crate) enum Changes {
    Shared(Arc<Shared>),
    /// A count, and the effect's sound once it's known which effect the count belongs to.
    Count(Arc<AtomicU32>, Arc<std::sync::OnceLock<Arc<Shared>>>),
}

impl Changes {
    fn get(&self) -> u32 {
        match self {
            Changes::Shared(s) => s.changes().wrapping_add(s.watch.heard.load(Ordering::Acquire)),
            Changes::Count(c, link) => c.load(Ordering::Acquire).wrapping_add(link.get().map_or(0, |s| s.watch.heard.load(Ordering::Acquire))),
        }
    }
}

/// An open editor, as the thread sees it.
pub(crate) struct Slot {
    post: Post,
    changes: Changes,
    seen: AtomicU32,
    /// It has something to show: input, an animation, rune asking.
    wanted: AtomicBool,
    /// A frame is posted and not yet drawn.
    posted: AtomicBool,
    /// When rune next wants a frame, in microseconds from `epoch()`, or 0.
    due: AtomicU64,
}

fn epoch() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

fn micros(at: Instant) -> u64 {
    at.saturating_duration_since(epoch()).as_micros() as u64 + 1
}

impl Slot {
    pub(crate) fn new(post: Post, changes: Changes) -> Arc<Slot> {
        let seen = AtomicU32::new(changes.get());
        Arc::new(Slot { post, changes, seen, wanted: AtomicBool::new(true), posted: AtomicBool::new(false), due: AtomicU64::new(0) })
    }

    pub(crate) fn want(&self) {
        self.wanted.store(true, Ordering::Release);
    }

    /// A frame is posted and not yet drawn.
    #[cfg(all(unix, not(target_os = "macos")))]
    pub(crate) fn posted(&self) -> bool {
        self.posted.load(Ordering::Acquire)
    }

    /// The posted frame is being drawn: what it says next.
    pub(crate) fn drew(&self, animating: bool, wake_after: Option<f64>) {
        self.posted.store(false, Ordering::Release);
        if animating {
            self.want();
        }
        let due = wake_after.map_or(0, |s| micros(Instant::now() + Duration::from_secs_f64(s.max(0.0))));
        self.due.store(due, Ordering::Release);
    }

    fn tick(&self, now: u64) {
        if self.posted.load(Ordering::Acquire) {
            return;
        }
        let changes = self.changes.get();
        let changed = self.seen.swap(changes, Ordering::AcqRel) != changes;
        let due = self.due.load(Ordering::Acquire);
        let wanted = self.wanted.swap(false, Ordering::AcqRel) | changed | (due != 0 && now >= due);
        if wanted && !self.posted.swap(true, Ordering::AcqRel) && !(self.post)() {
            self.posted.store(false, Ordering::Release);
            self.want();
        }
    }
}

#[derive(Default)]
struct Pacer {
    slots: Vec<Arc<Slot>>,
    thread: Option<JoinHandle<()>>,
    /// Which thread is current: one told to stop may still be finishing as the next starts.
    run: u64,
}

static PACER: Mutex<Pacer> = Mutex::new(Pacer { slots: Vec::new(), thread: None, run: 0 });

fn pacer() -> std::sync::MutexGuard<'static, Pacer> {
    PACER.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn add(slot: Arc<Slot>) {
    let mut p = pacer();
    p.slots.push(slot);
    if p.thread.is_none() {
        p.run += 1;
        let run = p.run;
        p.thread = std::thread::Builder::new().name("daw-editor-frames".into()).spawn(move || frames(run)).ok();
    }
}

pub(crate) fn remove(slot: &Arc<Slot>) {
    let mut p = pacer();
    p.slots.retain(|s| !Arc::ptr_eq(s, slot));
    let stopped = if p.slots.is_empty() { p.thread.take() } else { None };
    drop(p);
    if let Some(t) = stopped {
        let _ = t.join();
    }
}

fn frames(run: u64) {
    let mut clock = super::platform::Clock::new();
    loop {
        clock.wait();
        let p = pacer();
        if p.run != run || p.slots.is_empty() {
            return;
        }
        let now = micros(Instant::now());
        for s in &p.slots {
            s.tick(now);
        }
    }
}

/// Sleep to the next tick of a clock running at `period`, for displays whose vblank can't be
/// waited on.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn sleep_to_tick(period: Duration) {
    let p = period.as_nanos().max(1);
    let since = epoch().elapsed().as_nanos();
    std::thread::sleep(Duration::from_nanos((p - since % p) as u64));
}
