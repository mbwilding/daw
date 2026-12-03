use crate::{Clip, load_with, prune_cache};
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
#[derive(Clone, Copy, Debug, Default)]
struct Loading {
    secs: Option<f64>,
    progress: f32,
}

struct Inner {
    clips: Mutex<HashMap<PathBuf, Status>>,
    loading: Mutex<HashMap<PathBuf, Loading>>,
    revision: AtomicU64,
    rate: u32,
    cache: Option<PathBuf>,
    wake: Wake,
}

/// Decoded clips by path, loaded by background workers at one sample rate.
pub struct Pool {
    inner: Arc<Inner>,
    jobs: Option<Sender<PathBuf>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    /// Long files are cached in `cache` and streamed from there.
    pub fn new(rate: u32, workers: usize, cache: Option<PathBuf>, wake: Wake) -> Self {
        if let Some(dir) = cache.clone() {
            let _ = std::thread::Builder::new().name("media-prune".into()).spawn(move || prune_cache(&dir, 30));
        }
        let inner = Arc::new(Inner { clips: Mutex::new(HashMap::new()), loading: Mutex::default(), revision: AtomicU64::new(0), rate, cache, wake });
        let (tx, rx) = channel::<PathBuf>();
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
        if let Some(tx) = &self.jobs {
            let _ = tx.send(path.to_path_buf());
        }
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

fn work(inner: &Inner, rx: &Mutex<Receiver<PathBuf>>) {
    loop {
        let job = rx.lock().unwrap().recv();
        let Ok(path) = job else { return };
        let bump = || {
            inner.revision.fetch_add(1, Ordering::AcqRel);
            (inner.wake)();
        };
        if let Some(secs) = crate::probe_secs(&path) {
            inner.loading.lock().unwrap().insert(path.clone(), Loading { secs: Some(secs), progress: 0.0 });
            bump();
        }
        let shown = std::sync::atomic::AtomicU32::new(0);
        let progress = |p: f32| {
            let pct = (p.clamp(0.0, 1.0) * 100.0) as u32;
            if pct > shown.load(Ordering::Relaxed) {
                shown.store(pct, Ordering::Relaxed);
                inner.loading.lock().unwrap().entry(path.clone()).or_default().progress = pct as f32 / 100.0;
                bump();
            }
        };
        let status = match load_with(&path, inner.rate, inner.cache.as_deref(), &progress) {
            Ok(clip) => Status::Ready(Arc::new(clip)),
            Err(e) => Status::Failed(e.to_string()),
        };
        inner.loading.lock().unwrap().remove(&path);
        inner.clips.lock().unwrap().insert(path, status);
        bump();
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.jobs.take();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
