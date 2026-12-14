//! Query-scoped scans. A detached worker owns the directory handles and metadata reads.
//! Canceling never joins a worker that may be blocked on a network share.
use super::{Entry, LIMIT, words};
use rune_ui::Waker;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, TryRecvError}};
use std::time::{Duration, Instant};

pub(super) enum Scope {
    Folder(PathBuf),
    Places(Option<PathBuf>),
}

struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Update>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

enum Update {
    Batch(Vec<Entry>),
    Done(bool),
    Failed(String),
}

#[derive(Default)]
pub(super) struct Search {
    query: String,
    entries: Rc<[Entry]>,
    job: Option<Job>,
    pub truncated: bool,
    pub error: Option<String>,
}

impl Search {
    pub fn clear(&mut self) -> bool {
        if self.query.is_empty() { return false }
        *self = Self::default();
        true
    }

    pub fn results(&self, query: &str) -> Rc<[Entry]> {
        if query == self.query { self.entries.clone() } else { Rc::from([]) }
    }

    pub fn busy(&self) -> bool { self.job.is_some() }

    pub fn poll(&mut self, query: &str, scope: impl FnOnce() -> Scope, wake: Option<&Waker>) -> bool {
        if self.query != query {
            *self = Self { query: query.to_string(), ..Self::default() };
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let (stop, scope, wake, terms) = (cancel.clone(), scope(), wake.cloned(), words(query));
            let spawned = std::thread::Builder::new().name("daw-media-search".into()).spawn(move || {
                // Coalesce rapid typing before any filesystem access.
                if matches!(scope, Scope::Folder(_)) {
                    std::thread::sleep(Duration::from_millis(80));
                }
                let publish = |update| {
                    if !stop.load(Ordering::Relaxed) && tx.send(update).is_ok() && let Some(wake) = &wake {
                        wake();
                    }
                };
                match walk(scope, &terms, &stop, &publish) {
                    Ok(limited) => publish(Update::Done(limited)),
                    Err(e) => publish(Update::Failed(e.to_string())),
                }
            });
            match spawned {
                Ok(_) => self.job = Some(Job { cancel, rx }),
                Err(err) => self.error = Some(err.to_string()),
            }
            return true;
        }
        let Some(job) = &self.job else { return false };
        let mut pending = Vec::new();
        let done = loop {
            match job.rx.try_recv() {
                Ok(Update::Batch(mut batch)) => pending.append(&mut batch),
                Ok(Update::Done(limited)) => { self.truncated = limited; break true; }
                Ok(Update::Failed(msg)) => { self.error = Some(msg); break true; }
                Err(TryRecvError::Disconnected) => { self.error = Some("The search stopped unexpectedly.".into()); break true; }
                Err(TryRecvError::Empty) => break false,
            }
        };
        if done { self.job = None; }
        if pending.is_empty() { return done }
        let mut all = self.entries.to_vec();
        all.append(&mut pending);
        self.entries = all.into();
        true
    }
}

fn walk(scope: Scope, terms: &[String], stop: &AtomicBool, publish: &impl Fn(Update)) -> std::io::Result<bool> {
    let projects = matches!(scope, Scope::Places(_));
    let roots = match scope {
        Scope::Folder(root) => vec![root],
        Scope::Places(Some(home)) => vec![home.join("Music"), home.join("Documents"), home.join("Desktop")],
        Scope::Places(None) => return Ok(false),
    };
    let mut batch = Vec::new();
    let mut counts = [0, 0];
    let mut limited = false;
    let mut sent = Instant::now();
    for root in roots {
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            if stop.load(Ordering::Relaxed) { return Ok(false) }
            let files = match std::fs::read_dir(&dir) {
                Ok(files) => files,
                Err(e) if dir == root && !projects => return Err(e),
                Err(_) => continue,
            };
            for file in files.flatten() {
                if stop.load(Ordering::Relaxed) { return Ok(false) }
                let Ok(kind) = file.file_type() else { continue };
                let name = file.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || kind.is_symlink() { continue }
                if kind.is_dir() {
                    // Windows junctions can lead back to an ancestor or another drive.
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                        if !file.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0) { continue }
                    }
                    if !name.eq_ignore_ascii_case("node_modules") && !name.eq_ignore_ascii_case("$recycle.bin") {
                        dirs.push(file.path());
                    }
                    continue;
                }
                if !kind.is_file() { continue }
                let path = file.path();
                let project = projects && daw_core::file::is_project(&path);
                if !project && !crate::media::placeable(&path) { continue }
                let label = if projects { name.to_lowercase() } else { path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().to_lowercase() };
                if !terms.iter().all(|t| label.contains(t)) { continue }
                // A large sample pack should never crowd project matches out of MCP.
                let group = usize::from(project);
                if counts[group] == LIMIT {
                    limited = true;
                    if projects && counts[1 - group] < LIMIT { continue }
                    if !batch.is_empty() { publish(Update::Batch(batch)); }
                    return Ok(true);
                }
                let size = file.metadata().map_or(0, |m| m.len());
                batch.push(Entry { name: name.into_owned(), path, dir: false, size });
                counts[group] += 1;
                if counts[0] + counts[1] == 1 || sent.elapsed() >= Duration::from_millis(50) {
                    publish(Update::Batch(std::mem::take(&mut batch)));
                    sent = Instant::now();
                }
            }
        }
    }
    if !batch.is_empty() { publish(Update::Batch(batch)); }
    Ok(limited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_a_scan_discards_pending_work_and_keeps_tools_independent() {
        let home = daw_core::scratch::path("media-scan");
        let music = home.join("Music");
        std::fs::create_dir_all(music.join("Samples")).unwrap();
        std::fs::write(music.join("song.daw"), b"").unwrap();
        std::fs::write(music.join("song.wav"), b"").unwrap();
        std::fs::write(music.join("Samples/song.mid"), b"").unwrap();
        let stop = AtomicBool::new(false);
        let results = std::cell::RefCell::new(Vec::new());
        walk(Scope::Folder(music.clone()), &words("song"), &stop, &|update| {
            if let Update::Batch(entries) = update {
                results.borrow_mut().extend(entries);
                stop.store(true, Ordering::Relaxed);
            }
        }).unwrap();
        assert_eq!(results.borrow().len(), 1);
        assert_eq!(results.borrow()[0].path, music.join("song.wav"));
        results.borrow_mut().clear();
        stop.store(false, Ordering::Relaxed);
        walk(Scope::Places(Some(home.clone())), &words("song"), &stop, &|update| {
            if let Update::Batch(entries) = update { results.borrow_mut().extend(entries); }
        }).unwrap();
        assert_eq!(results.borrow().len(), 3);
        let _ = std::fs::remove_dir_all(home);
    }
}
