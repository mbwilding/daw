use crate::{Clip, Peaks, PeaksBuilder, Progress, load_with, prune_cache};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Debug)]
pub enum Status {
    Loading,
    Ready(Arc<Clip>),
    Failed(String),
}

/// What's known of a file while it loads.
#[derive(Clone, Debug, Default)]
struct Loading {
    secs: Option<f64>,
    progress: f32,
    peaks: Option<(Arc<Peaks>, u32)>,
}

/// How often a loading file's waveform is redrawn.
const PEAKS_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

enum Job {
    Load(PathBuf),
    Stretch { key: PathBuf, family: u64, source: Arc<Clip>, warp: daw_core::Warp },
}

/// Stretched renders by family: the newest asked for, and the newest finished.
#[derive(Default)]
struct Family {
    wanted: Option<PathBuf>,
    ready: Option<PathBuf>,
}

struct Inner {
    clips: Mutex<HashMap<PathBuf, Status>>,
    loading: Mutex<HashMap<PathBuf, Loading>>,
    families: Mutex<HashMap<u64, Family>>,
    revision: AtomicU64,
    rate: u32,
    cache: Option<PathBuf>,
    wake: Wake,
}

/// Decoded clips by path, loaded by background workers at one sample rate.
pub struct Pool {
    inner: Arc<Inner>,
    jobs: Option<Sender<Job>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    /// Long files are cached in `cache` and streamed from there.
    pub fn new(rate: u32, workers: usize, cache: Option<PathBuf>, wake: Wake) -> Self {
        if let Some(dir) = cache.clone() {
            let _ = std::thread::Builder::new().name("media-prune".into()).spawn(move || prune_cache(&dir, 30));
        }
        let inner = Arc::new(Inner { clips: Mutex::new(HashMap::new()), loading: Mutex::default(), families: Mutex::default(), revision: AtomicU64::new(0), rate, cache, wake });
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let workers = (0..workers.max(1))
            .map(|k| {
                let (inner, rx) = (inner.clone(), rx.clone());
                std::thread::Builder::new().name(format!("media-{k}")).spawn(move || work(&inner, &rx)).expect("spawn media worker")
            })
            .collect();
        Self { inner, jobs: Some(tx), workers }
    }

    pub fn rate(&self) -> u32 {
        self.inner.rate
    }

    /// Bumps each time a load finishes, so callers know to look again.
    pub fn revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Acquire)
    }

    pub fn status(&self, path: &Path) -> Option<Status> {
        self.inner.clips.lock().unwrap().get(path).cloned()
    }

    /// How long a file is: from its header while it loads, then from the decoded clip.
    pub fn length(&self, path: &Path) -> Option<f64> {
        match self.status(path)? {
            Status::Ready(c) => Some(c.secs()),
            Status::Loading => self.inner.loading.lock().unwrap().get(path).and_then(|l| l.secs),
            Status::Failed(_) => None,
        }
    }

    /// The waveform of the part of a file decoded so far, with the rate its frames count at.
    pub fn partial(&self, path: &Path) -> Option<(Arc<Peaks>, u32)> {
        if !matches!(self.status(path)?, Status::Loading) {
            return None;
        }
        self.inner.loading.lock().unwrap().get(path)?.peaks.clone()
    }

    /// How far through loading a file is, from 0 to 1, while it loads.
    pub fn progress(&self, path: &Path) -> Option<f32> {
        matches!(self.status(path)?, Status::Loading).then(|| self.inner.loading.lock().unwrap().get(path).map_or(0.0, |l| l.progress))
    }

    pub fn get(&self, path: &Path) -> Option<Arc<Clip>> {
        match self.status(path)? {
            Status::Ready(c) => Some(c),
            _ => None,
        }
    }

    /// Start loading `path` unless it is loaded, loading, or failed before.
    pub fn request(&self, path: &Path) {
        let mut clips = self.inner.clips.lock().unwrap();
        if clips.contains_key(path) {
            return;
        }
        clips.insert(path.to_path_buf(), Status::Loading);
        drop(clips);
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Job::Load(path.to_path_buf()));
        }
        let (inner, path) = (self.inner.clone(), path.to_path_buf());
        let _ = std::thread::Builder::new().name("media-probe".into()).spawn(move || {
            let Some(secs) = crate::probe_secs(&daw_core::project::split_channel_key(&path).0) else { return };
            let clips = inner.clips.lock().unwrap();
            if matches!(clips.get(&path), Some(Status::Loading)) {
                inner.loading.lock().unwrap().entry(path).or_default().secs = Some(secs);
                drop(clips);
                bump(&inner);
            }
        });
    }

    /// Render `source` stretched along `warp` under `key`, unless it's there or on its way.
    /// Renders sharing a `family` replace each other: one asked for later skips any waiting.
    pub fn request_stretch(&self, key: &Path, family: u64, source: Arc<Clip>, warp: daw_core::Warp) {
        let mut clips = self.inner.clips.lock().unwrap();
        let mut families = self.inner.families.lock().unwrap();
        let f = families.entry(family).or_default();
        if clips.contains_key(key) {
            if matches!(clips.get(key), Some(Status::Loading)) {
                f.wanted = Some(key.to_path_buf());
            }
            return;
        }
        f.wanted = Some(key.to_path_buf());
        clips.insert(key.to_path_buf(), Status::Loading);
        drop((clips, families));
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Job::Stretch { key: key.to_path_buf(), family, source, warp });
        }
    }

    /// The clip for `key`, or while a stretched render is on its way, the last one finished
    /// for the same item.
    pub fn get_or_previous(&self, key: &Path, family: u64) -> Option<Arc<Clip>> {
        self.get(key).or_else(|| {
            let ready = self.inner.families.lock().unwrap().get(&family)?.ready.clone()?;
            self.get(&ready)
        })
    }

    /// Add a clip decoded elsewhere.
    pub fn insert(&self, clip: Arc<Clip>) {
        self.inner.clips.lock().unwrap().insert(clip.path.clone(), Status::Ready(clip));
        self.inner.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Forget a failed load so it can be tried again.
    pub fn retry(&self, path: &Path) {
        let mut clips = self.inner.clips.lock().unwrap();
        if matches!(clips.get(path), Some(Status::Failed(_))) {
            clips.remove(path);
        }
        drop(clips);
        self.request(path);
    }
}

fn bump(inner: &Inner) {
    inner.revision.fetch_add(1, Ordering::AcqRel);
    (inner.wake)();
}

fn work(inner: &Inner, rx: &Mutex<Receiver<Job>>) {
    loop {
        let job = rx.lock().unwrap().recv();
        let path = match job {
            Ok(Job::Load(path)) => path,
            Ok(Job::Stretch { key, family, source, warp }) => {
                stretch_job(inner, key, family, &source, &warp);
                continue;
            }
            Err(_) => return,
        };
        let shown = std::sync::atomic::AtomicU32::new(0);
        let start = std::time::Instant::now();
        let peaks = Mutex::new((PeaksBuilder::default(), start.checked_sub(PEAKS_EVERY).unwrap_or(start)));
        let progress = |p: Progress| {
            let pct = (p.fraction.clamp(0.0, 1.0) * 100.0) as u32;
            let mut changed = pct > shown.load(Ordering::Relaxed);
            let mut b = peaks.lock().unwrap();
            if b.0.rate != p.rate {
                b.0 = PeaksBuilder::new(p.rate);
            }
            b.0.feed(p.planes, false);
            let drawn = (b.1.elapsed() >= PEAKS_EVERY).then(|| {
                b.1 = std::time::Instant::now();
                (Arc::new(b.0.peaks()), p.rate)
            });
            drop(b);
            if changed || drawn.is_some() {
                shown.store(pct.max(shown.load(Ordering::Relaxed)), Ordering::Relaxed);
                let mut loading = inner.loading.lock().unwrap();
                let l = loading.entry(path.clone()).or_default();
                l.progress = shown.load(Ordering::Relaxed) as f32 / 100.0;
                if let Some(d) = drawn {
                    l.peaks = Some(d);
                    changed = true;
                }
                drop(loading);
                if changed {
                    bump(inner);
                }
            }
        };
        let status = match load_with(&path, inner.rate, inner.cache.as_deref(), &progress) {
            Ok(clip) => Status::Ready(Arc::new(clip)),
            Err(e) => Status::Failed(e.to_string()),
        };
        let mut clips = inner.clips.lock().unwrap();
        inner.loading.lock().unwrap().remove(&path);
        clips.insert(path, status);
        drop(clips);
        bump(inner);
    }
}

fn stretch_job(inner: &Inner, key: PathBuf, family: u64, source: &Arc<Clip>, warp: &daw_core::Warp) {
    let stale = inner.families.lock().unwrap().get(&family).is_some_and(|f| f.wanted.as_ref() != Some(&key));
    if stale {
        inner.clips.lock().unwrap().remove(&key);
        return;
    }
    let shown = std::sync::atomic::AtomicU32::new(0);
    let clip = crate::stretch(source, warp, &key, &|p| {
        let pct = (p * 100.0) as u32;
        if pct >= shown.load(Ordering::Relaxed) + 5 {
            shown.store(pct, Ordering::Relaxed);
            inner.loading.lock().unwrap().entry(key.clone()).or_default().progress = p;
            bump(inner);
        }
    });
    let mut clips = inner.clips.lock().unwrap();
    inner.loading.lock().unwrap().remove(&key);
    let mut families = inner.families.lock().unwrap();
    let f = families.entry(family).or_default();
    if let Some(old) = f.ready.replace(key.clone()).filter(|old| *old != key) {
        clips.remove(&old);
    }
    clips.insert(key, Status::Ready(Arc::new(clip)));
    drop((clips, families));
    bump(inner);
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.jobs.take();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
