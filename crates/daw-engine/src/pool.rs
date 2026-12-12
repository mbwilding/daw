//! Worker threads that share a block's tracks with the audio thread. They spin briefly after
//! each block, then sleep until the next one wakes them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

struct Job<'a> {
    f: &'a (dyn Fn(usize) + Sync),
    count: usize,
}

#[derive(Default)]
struct Shared {
    job: AtomicPtr<Job<'static>>,
    epoch: AtomicU64,
    next: crossbeam_utils::CachePadded<AtomicUsize>,
    done: crossbeam_utils::CachePadded<AtomicUsize>,
    inside: AtomicUsize,
    /// How many workers the job wants: the rest keep heading for sleep.
    helpers: AtomicUsize,
    quit: AtomicBool,
}

pub struct Pool {
    shared: Arc<Shared>,
    handles: Vec<JoinHandle<()>>,
    threads: Vec<Thread>,
}

/// How many threads help the audio thread: `DAW_THREADS` when set, else one fewer than the
/// cores, up to 15, leaving the rest of the machine room while it plays.
pub fn workers() -> usize {
    chosen().unwrap_or_else(|| cores().min(15))
}

/// How many threads help a render of `tracks` tracks: one fewer than every core, as no more
/// than the tracks can use.
pub fn render_workers(tracks: usize) -> usize {
    chosen().unwrap_or_else(cores).min(tracks.saturating_sub(1))
}

fn chosen() -> Option<usize> {
    std::env::var("DAW_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).map(|n| n.saturating_sub(1))
}

fn cores() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1)
}

impl Pool {
    pub fn new(workers: usize) -> Pool {
        let shared = Arc::new(Shared::default());
        let handles: Vec<JoinHandle<()>> = (0..workers)
            .filter_map(|k| {
                let s = shared.clone();
                thread::Builder::new().name(format!("daw-audio-{k}")).spawn(move || work(&s, k)).ok()
            })
            .collect();
        let threads = handles.iter().map(|h| h.thread().clone()).collect();
        Pool { shared, handles, threads }
    }

    pub fn workers(&self) -> usize {
        self.threads.len()
    }

    /// Run `f` for every index below `count` across up to `helpers` workers and this thread,
    /// returning once every one has run.
    pub fn run(&self, count: usize, helpers: usize, f: &(dyn Fn(usize) + Sync)) {
        let helpers = helpers.min(self.threads.len()).min(count.saturating_sub(1));
        if helpers == 0 {
            (0..count).for_each(f);
            return;
        }
        let job = Job { f, count };
        let s = &*self.shared;
        s.next.store(0, SeqCst);
        s.done.store(0, SeqCst);
        s.job.store((&job as *const Job).cast_mut().cast(), SeqCst);
        s.helpers.store(helpers, SeqCst);
        s.epoch.fetch_add(1, SeqCst);
        for t in self.threads.iter().take(helpers) {
            t.unpark();
        }
        take(s, &job);
        while s.done.load(SeqCst) < count {
            std::hint::spin_loop();
        }
        s.job.store(null_mut(), SeqCst);
        while s.inside.load(SeqCst) > 0 {
            std::hint::spin_loop();
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        for t in &self.threads {
            t.unpark();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn take(s: &Shared, job: &Job) {
    let mut done = 0;
    loop {
        let i = s.next.fetch_add(1, SeqCst);
        if i >= job.count {
            break;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| (job.f)(i)));
        done += 1;
    }
    if done > 0 {
        s.done.fetch_add(done, SeqCst);
    }
}

fn work(s: &Shared, k: usize) {
    let mut seen = s.epoch.load(SeqCst);
    loop {
        let mut idle = 0u32;
        loop {
            if s.quit.load(SeqCst) {
                return;
            }
            let e = s.epoch.load(SeqCst);
            if e != seen {
                seen = e;
                if k < s.helpers.load(SeqCst) {
                    break;
                }
            }
            idle += 1;
            if idle < 4_000 {
                std::hint::spin_loop();
            } else if idle < 4_100 {
                thread::yield_now();
            } else {
                thread::park_timeout(Duration::from_millis(100));
            }
        }
        s.inside.fetch_add(1, SeqCst);
        let p = s.job.load(SeqCst);
        if !p.is_null() {
            // SAFETY: `run` keeps the job alive until `inside` is back to zero after clearing it.
            assert_no_alloc::assert_no_alloc(|| take(s, unsafe { &*p }));
        }
        s.inside.fetch_sub(1, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_index_runs_once_across_many_rounds() {
        let pool = Pool::new(3);
        let hits: Vec<AtomicUsize> = (0..64).map(|_| AtomicUsize::new(0)).collect();
        for round in 0..2_000 {
            let count = 1 + round % 64;
            pool.run(count, round % 5, &|i| {
                hits[i].fetch_add(1, SeqCst);
            });
        }
        let total: usize = hits.iter().map(|h| h.load(SeqCst)).sum();
        assert_eq!(total, (0..2_000).map(|r| 1 + r % 64).sum::<usize>());
    }
}
