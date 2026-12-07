use crate::graph::Graph;
use crate::processor::Shared;
use daw_media::{Clip, PAGE, Page};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// How far ahead of and behind the playhead pages stay loaded, in seconds; ahead is heard
/// seconds, so it reaches further along the timeline at a faster play rate.
const AHEAD: f64 = 4.0;
const BEHIND: f64 = 0.5;

/// Where an item reads its clip.
pub(crate) struct Span {
    pub clip: Arc<Clip>,
    start: i64,
    end: i64,
    offset: i64,
    /// Frames before `start` it begins reading, for a stretcher to start on time.
    lead: i64,
    map: Option<crate::stretch::Map>,
}

impl Span {
    pub fn of(r: &crate::graph::Region) -> Span {
        Span { clip: r.clip.clone(), start: r.start, end: r.end, offset: r.offset, lead: r.lead(), map: Some(r.live.map.clone()) }
    }

    /// The clip's frames it reads to play timeline frames `a` to `b`, if any.
    pub fn source(&self, a: i64, b: i64) -> Option<(usize, usize)> {
        let (a, b) = (a.max(self.start - self.lead), b.min(self.end));
        (a < b).then(|| crate::stretch::source_range(self.map.as_ref(), (self.start, self.offset), (a, b), self.clip.frames()))
    }
}

#[derive(Default)]
struct Want {
    spans: Arc<[Span]>,
    preview: Option<Arc<Clip>>,
    looping: Option<(i64, i64)>,
    cursor: i64,
    stop: bool,
}

pub(crate) struct Streamer {
    want: Arc<(Mutex<Want>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Streamer {
    pub fn spawn(shared: Arc<Shared>, rate: f64) -> Self {
        let want: Arc<(Mutex<Want>, Condvar)> = Arc::default();
        let w = want.clone();
        let thread = std::thread::Builder::new().name("disk".into()).spawn(move || run(&w, &shared, rate)).expect("spawn disk thread");
        Self { want, thread: Some(thread) }
    }

    fn update(&self, f: impl FnOnce(&mut Want)) {
        let (lock, cv) = &*self.want;
        f(&mut lock.lock().unwrap());
        cv.notify_one();
    }

    pub fn graph(&self, g: &Graph) {
        let spans: Arc<[Span]> = g.nodes.iter().flat_map(|n| &n.items).filter(|r| r.clip.is_streamed()).map(Span::of).collect();
        let looping = g.looping.then_some(g.loop_range);
        self.update(|w| {
            w.spans = spans;
            w.looping = looping;
        });
    }

    pub fn preview(&self, clip: Option<Arc<Clip>>) {
        self.update(|w| w.preview = clip.filter(|c| c.is_streamed()));
    }

    pub fn seek(&self, pos: i64) {
        self.update(|w| w.cursor = pos);
    }

    /// Stop the thread. The audio thread must have stopped first, since this frees every
    /// page waiting out its grace period.
    pub fn stop(&mut self) {
        self.update(|w| w.stop = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(want: &(Mutex<Want>, Condvar), shared: &Shared, rate: f64) {
    let behind = (BEHIND * rate) as i64;
    let key = |c: &Arc<Clip>| Arc::as_ptr(c) as usize;
    let mut known: HashMap<usize, Arc<Clip>> = HashMap::new();
    let mut retired: Vec<(u64, Box<Page>)> = Vec::new();
    let mut needed: HashSet<(usize, usize)> = HashSet::new();
    loop {
        let (spans, preview, looping, cursor) = {
            let (lock, cv) = want;
            let w = lock.lock().unwrap();
            let (w, _) = cv.wait_timeout(w, Duration::from_millis(20)).unwrap();
            if w.stop {
                break;
            }
            (w.spans.clone(), w.preview.clone(), w.looping, w.cursor)
        };
        let pos = shared.pos.load(Ordering::Relaxed);
        let moving = f32::from_bits(shared.moving.load(Ordering::Relaxed)).max(1.0) as f64;
        let ahead = (AHEAD * rate * moving) as i64;
        let windows = [Some((pos - behind, pos + ahead)), Some((cursor - behind, cursor + ahead)), looping.map(|(a, _)| (a, a + ahead))];
        needed.clear();
        for (w0, w1) in windows.into_iter().flatten() {
            for s in spans.iter() {
                let Some((src0, src1)) = s.source(w0, w1) else { continue };
                let last = src1.min(s.clip.frames()).saturating_sub(1) / PAGE;
                for page in src0 / PAGE..=last.min(s.clip.page_count().saturating_sub(1)) {
                    if needed.insert((key(&s.clip), page)) {
                        let _ = s.clip.load(page);
                    }
                }
            }
        }
        if let Some(c) = &preview {
            let at = shared.preview_at.load(Ordering::Relaxed);
            for page in at / PAGE..=((at + ahead as usize) / PAGE).min(c.page_count().saturating_sub(1)) {
                needed.insert((key(c), page));
                let _ = c.load(page);
            }
        }
        for c in spans.iter().map(|s| &s.clip).chain(preview.iter()) {
            known.entry(key(c)).or_insert_with(|| c.clone());
        }
        known.retain(|_, c| {
            let mut any = false;
            for page in 0..c.page_count() {
                if !c.resident(page) {
                    continue;
                }
                if needed.contains(&(key(c), page)) {
                    any = true;
                } else if let Some(p) = unsafe { c.evict(page) } {
                    // SAFETY: the page is kept in `retired` until the audio thread finishes the
                    // cycle it may be in now.
                    retired.push((shared.cycles.load(Ordering::SeqCst), p));
                } else {
                    any = true;
                }
            }
            any
        });
        let now = shared.cycles.load(Ordering::SeqCst);
        retired.retain(|(stamp, _)| now <= *stamp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::compile;
    use daw_core::{Item, Project};
    use std::time::Instant;

    fn streamed(frames: usize) -> (Arc<Clip>, std::path::PathBuf) {
        let path = daw_core::scratch::path("daw-stream.pcm");
        let bytes: Vec<u8> = (0..frames * 2).flat_map(|i| ((i / 2) as f32).to_le_bytes()).collect();
        std::fs::write(&path, bytes).unwrap();
        (Arc::new(Clip::from_cache("long.wav", 48_000, frames, daw_media::Peaks::default(), &path).unwrap()), path)
    }

    fn until(what: impl Fn() -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            if what() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn pages_follow_the_playhead_and_wait_out_the_audio_cycle() {
        let pages = 40;
        let (clip, file) = streamed(PAGE * pages);
        let mut project = Project::default();
        let mut t = project.new_track();
        t.items.push(Item::audio("long.wav", 0.0, clip.secs()));
        project.tracks.push(t);
        let shared = crate::processor::Shared::new();
        let mut s = Streamer::spawn(shared.clone(), 48_000.0);
        let c = clip.clone();
        s.graph(&compile(&project, 48_000.0, 1, &move |_| Some(c.clone()), &mut |_, _, _| None));
        assert!(until(|| clip.resident(0) && clip.resident(5)), "pages ahead of the playhead load");
        assert!(!clip.resident(pages - 1));
        let far = (PAGE * (pages - 3)) as i64;
        shared.pos.store(far, Ordering::Relaxed);
        s.seek(far);
        assert!(until(|| clip.resident(pages - 1) && !clip.resident(0)), "old pages are evicted");
        assert_eq!(clip.frame(PAGE * (pages - 1) + 3), Some([(PAGE * (pages - 1) + 3) as f32; 2]));
        s.stop();
        drop(clip);
        let _ = std::fs::remove_file(file);
    }
}
