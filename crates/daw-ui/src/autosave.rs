//! Saving unsaved work in the background, and offering it back after a crash.

pub(crate) mod cleanup;

use crate::app::State;
use daw_core::file;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::Receiver};
use std::time::{Duration, Instant, SystemTime};

const EVERY: Duration = Duration::from_secs(30);

/// Unsaved work found from a session that didn't end cleanly.
#[derive(Clone, Debug)]
pub struct Recovery {
    pub name: String,
    pub original: Option<PathBuf>,
    pub saved: SystemTime,
}

impl Recovery {
    pub(crate) fn title(&self) -> String {
        self.original.as_deref().and_then(Path::file_name)
            .map_or_else(|| self.name.clone(), |n| n.to_string_lossy().into_owned())
    }
}

#[derive(Debug)]
struct Choice {
    id: usize,
    path: PathBuf,
    recovery: Recovery,
}

// Autosaves start with a provenance comment and the YAML project name.
// Avoid loading plugins, parsing tracks or searching media for every older copy.
fn header_name(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader, Read};
    let file = std::fs::File::open(path).ok()?;
    for line in BufReader::new(file.take(8192)).lines().take(8) {
        let line = line.ok()?;
        if let Some(name) = line.strip_prefix("name: ") {
            return serde_yaml_ng::from_str(name).ok();
        }
    }
    None
}

/// Hold a lock beside the project, since atomic saves replace the project file.
/// An in-flight writer retains the lock even after the tab is closed.
#[derive(Debug)]
struct Snapshot {
    path: PathBuf,
    _lock: std::fs::File,
    discard: AtomicBool,
}

impl Snapshot {
    fn claim(path: PathBuf) -> std::io::Result<Arc<Self>> {
        let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
        lock.try_lock()?;
        Ok(Arc::new(Self { path, _lock: lock, discard: AtomicBool::new(false) }))
    }

    fn new(dir: &Path) -> std::io::Result<Arc<Self>> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(dir)?;
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("autosave-{}-{stamp}-{n}.{}", std::process::id(), file::EXTENSION);
            let path = dir.join(name);
            if !path.try_exists()? { return Self::claim(path); }
        }
    }

    fn discard(&self) { self.discard.store(true, Ordering::Release); }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // A normal drop (or crash) leaves the snapshot available. Only an explicit
        // discard or a clean document removes it, after the last writer has finished.
        if self.discard.load(Ordering::Acquire) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(self.path.with_extension("path"));
            let _ = std::fs::remove_file(self.path.with_extension("lock"));
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct TabSave {
    snapshot: Option<Arc<Snapshot>>,
    revision: Option<u64>,
    at: Option<Instant>,
    saving: Option<(u64, Receiver<bool>)>,
}

/// A reader or scanner can briefly deny replacement on Windows. Retry on
/// the autosave worker before falling back to the regular 30-second timer.
fn save_with_retry(mut save: impl FnMut() -> Result<(), file::FileError>) -> bool {
    let mut delays = [10, 30, 90, 180].into_iter();
    loop {
        match save() {
            Ok(()) => return true,
            Err(file::FileError::Io(e)) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                let Some(ms) = delays.next() else { return false };
                std::thread::sleep(Duration::from_millis(ms));
            }
            Err(_) => return false,
        }
    }
}

impl TabSave {
    pub(crate) fn clear(&mut self) {
        if let Some(snapshot) = self.snapshot.take() { snapshot.discard(); }
        *self = Self::default();
    }

    pub(crate) fn due(&mut self, history: &daw_core::History, notice: &mut Option<String>) -> bool {
        if let Some((revision, done)) = &self.saving {
            match done.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) if history.dirty() => return false,
                Ok(true) => self.revision = Some(*revision),
                _ if history.dirty() => *notice = Some("Autosave failed. Save manually while DAW retries.".into()),
                _ => {}
            }
            self.saving = None;
        }
        if !history.dirty() {
            if self.snapshot.is_some() { self.clear(); }
            return false;
        }
        self.revision != Some(history.revision()) && self.at.is_none_or(|t| t.elapsed() >= EVERY)
    }

    pub(crate) fn start(&mut self, s: &State, project: &daw_core::Project, history: &daw_core::History, path: &Option<PathBuf>) -> Result<(), String> {
        self.at = Some(Instant::now());
        if self.snapshot.is_none() {
            let dir = s.autosave.directory().ok_or("No autosave directory")?;
            self.snapshot = Some(Snapshot::new(&dir).map_err(|e| e.to_string())?);
        }
        let snapshot = self.snapshot.as_ref().unwrap().clone();
        let original = path.clone();
        let project = project.clone();
        let done = s.on_thread("autosave", move || {
            save_with_retry(|| file::save_recovery(&project, &snapshot.path, original.as_deref()))
        })?;
        self.saving = Some((history.revision(), done));
        Ok(())
    }
}

impl State {
    pub fn autosave_tick(&mut self) {
        if !self.autosave.enabled { return; }
        self.autosave_parked();
        if !self.project_io.loading() && self.autosave.tab.due(&self.history, &mut self.notice) {
            self.capture_plugins();
            self.start_autosave();
        }
    }

    fn start_autosave(&mut self) {
        let mut tab = std::mem::take(&mut self.autosave.tab);
        if let Err(e) = tab.start(self, &self.project, &self.history, &self.path) {
            self.notice = Some(format!("Could not start autosave. {e}"));
        }
        self.autosave.tab = tab;
    }

    /// The tab already captured its plugins. Don't wait for the regular timer
    /// to save edits made just before switching to another tab.
    pub(crate) fn park_autosave(&mut self) -> TabSave {
        if self.autosave.enabled {
            self.autosave.tab.at = None;
            if self.autosave.tab.due(&self.history, &mut self.notice) { self.start_autosave(); }
        }
        std::mem::take(&mut self.autosave.tab)
    }

    /// Offer the newest available project, skipping any owned by another
    /// running instance or already recovered into one of this instance's tabs.
    pub fn check_recovery(&mut self) {
        if !self.autosave.enabled || self.autosave.offered.is_some() { return; }
        let Some(dir) = self.autosave.directory() else { return };
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut projects: Vec<_> = entries.flatten().filter_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            let numbered = |prefix: &str, count| stem.strip_prefix(prefix).is_some_and(|s| {
                s.split('-').count() == count && s.split('-').all(|part| part.parse::<u128>().is_ok())
            });
            if path.extension()? != file::EXTENSION || !(matches!(stem, "autosave" | "recovery")
                || numbered("autosave-", 3) || numbered("recovery-", 1)) { return None; }
            let meta = entry.metadata().ok()?;
            meta.is_file().then_some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path))
        }).collect();
        projects.sort_unstable_by(|a, b| b.cmp(a));
        self.autosave.others.clear();
        for (id, (saved, path)) in projects.into_iter().enumerate() {
            let Ok(snapshot) = Snapshot::claim(path) else { continue };
            let project = &snapshot.path;
            if !project.is_file() { continue; }
            let original = file::recovery_original(project, &project.with_extension("path"));
            if self.autosave.offered.is_none() {
                // Skip a damaged newest copy without deleting it or hiding a valid one.
                let Some(name) = std::fs::read_to_string(project).ok()
                    .and_then(|text| file::from_str(&text).ok()).map(|p| p.name) else { continue };
                self.autosave.offered = Some(snapshot);
                self.offer_recovery(Recovery { name, original, saved });
            } else {
                let name = header_name(project).unwrap_or_else(|| "Untitled".into());
                self.autosave.others.push(Choice {
                    id, path: project.clone(), recovery: Recovery { name, original, saved },
                });
                // Leave this copy available to other instances until actually picked.
            }
        }
        if self.settings.clean_recovery_copies && !self.autosave.others.is_empty() {
            self.review_recovery(true);
        }
    }

    pub fn offer_recovery(&mut self, r: Recovery) {
        let what = r.title();
        self.notify(format!("Unsaved changes to {what} were kept from {}.", ago(r.saved)), vec![("recover", "Recover"), ("discard-recovery", "Discard")]);
        self.recovery = Some(r);
    }

    pub fn recover(&mut self) {
        if self.autosave.cleanup.removing() {
            self.notice = Some("Recovery cleanup is finishing. Try again from File > Recover projects.".into());
            return;
        }
        if !self.autosave.enabled || !self.tab_ready() { return; }
        let (Some(snapshot), Some(r)) = (self.autosave.offered.clone(), self.recovery.clone()) else { return };
        if self.restore_snapshot(snapshot, r) {
            self.autosave.offered = None;
            self.recovery = None;
        }
    }

    pub(crate) fn recover_choice(&mut self, id: usize) {
        if !self.autosave.enabled || !self.tab_ready() { return; }
        let Some(index) = self.autosave.others.iter().position(|c| c.id == id) else { return };
        let choice = &self.autosave.others[index];
        let snapshot = Snapshot::claim(choice.path.clone()).ok().filter(|s| {
            std::fs::metadata(&s.path).and_then(|m| m.modified()).ok() == Some(choice.recovery.saved)
        });
        let Some(snapshot) = snapshot else {
            self.notice = Some("This recovery copy changed or is in use by another window.".into());
            return;
        };
        if self.restore_snapshot(snapshot, choice.recovery.clone()) {
            self.autosave.others.remove(index);
        }
    }

    fn restore_snapshot(&mut self, snapshot: Arc<Snapshot>, r: Recovery) -> bool {
        let project = &snapshot.path;
        let dir = r.original.as_deref().and_then(|o| file::folder(o).ok()).or_else(|| file::folder(project).ok()).unwrap_or_default();
        match file::read_in(project, &dir) {
            Ok((p, _)) => {
                let missing = daw_session::missing_files(&p);
                if self.history.dirty() || self.path.is_some() || !self.project.tracks.is_empty() {
                    self.new_tab();
                }
                // A recovered version must not create a second writer to an open document.
                let original = r.original.filter(|path| !self.has_open_path(path));
                self.replace_project(p, original);
                self.missing = crate::views::missing::Missing::new(missing);
                self.history.touch();
                // Reuse this claimed file so even another immediate crash is recoverable.
                self.autosave.tab.snapshot = Some(snapshot);
                self.notice = Some("Recovered unsaved changes. Save to keep them.".into());
                true
            }
            Err(e) => {
                self.notice = Some(format!("Could not recover: {e}"));
                false
            }
        }
    }

    pub fn discard_recovery(&mut self) {
        if self.autosave.cleanup.removing() {
            self.notice = Some("Recovery cleanup is finishing. Try again from File > Recover projects.".into());
            return;
        }
        if self.recovery.take().is_some() && self.autosave.enabled {
            if let Some(snapshot) = self.autosave.offered.take() { snapshot.discard(); }
            if self.notice_actions().iter().any(|(id, _)| *id == "recover") { self.notice = None; }
        }
    }
}

#[derive(Debug, Default)]
pub struct Autosave {
    pub enabled: bool,
    pub(crate) tab: TabSave,
    offered: Option<Arc<Snapshot>>,
    others: Vec<Choice>,
    cleanup: cleanup::Cleanup,
    #[cfg(test)]
    root: Option<PathBuf>,
}

impl Autosave {
    pub(crate) fn choices(&self) -> impl Iterator<Item = (usize, &Recovery)> {
        self.others.iter().map(|c| (c.id, &c.recovery))
    }

    fn directory(&self) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(dir) = &self.root { return Some(dir.clone()); }
        Some(crate::dirs::data()?.join("autosave"))
    }

    pub(crate) fn replaced(&mut self) { self.tab.clear(); }
}

/// "3 minutes ago" and the like.
pub fn ago(t: SystemTime) -> String {
    let secs = t.elapsed().map_or(0, |d| d.as_secs());
    match secs {
        0..60 => "moments ago".into(),
        60..120 => "a minute ago".into(),
        120..3600 => format!("{} minutes ago", secs / 60),
        3600..7200 => "an hour ago".into(),
        7200..86_400 => format!("{} hours ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(dir: &Path) -> State {
        let mut state = State::new();
        state.autosave.enabled = true;
        state.autosave.root = Some(dir.to_owned());
        state
    }

    fn wait_for(s: &mut State, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        loop {
            s.autosave_tick();
            if ready(s) { return; }
            assert!(start.elapsed() < Duration::from_secs(10), "autosave timed out: {:?}", s.notice);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_transient_sharing_violation_retries_but_disk_full_does_not() {
        let mut attempts = 0;
        assert!(save_with_retry(|| {
            attempts += 1;
            if attempts == 1 { return Err(std::io::Error::from_raw_os_error(32).into()); }
            Ok(())
        }));
        assert_eq!(attempts, 2);
        assert!(!save_with_retry(|| {
            attempts += 1;
            Err(std::io::Error::from_raw_os_error(112).into())
        }));
        assert_eq!(attempts, 3);
    }

    #[test]
    fn disconnected_workers_allow_another_autosave() {
        let mut state = State::new();
        state.history.touch();
        let (tx, rx) = std::sync::mpsc::channel();
        state.autosave.tab.saving = Some((1, rx));
        drop(tx);
        assert!(state.autosave.tab.due(&state.history, &mut state.notice));
        assert!(state.autosave.tab.saving.is_none());
        assert!(state.autosave.tab.revision.is_none());
        assert!(state.notice.is_some());
    }

    #[test]
    fn a_switch_flushes_newer_edits_and_a_second_instance_cannot_claim_live_tabs() {
        let dir = daw_core::scratch::path("parked-autosaves");
        let mut s = instance(&dir);
        s.project.name = "Before".into();
        s.add_track();
        s.autosave_tick();
        let first = s.autosave.tab.snapshot.as_ref().unwrap().path.clone();
        s.project.name = "First".into();
        s.add_track();
        s.new_tab();
        s.project.name = "Second".into();
        s.add_track();
        wait_for(&mut s, |s| s.autosave.tab.revision.is_some() && file::load(&first).is_ok_and(|p| p.name == "First"));
        let second = s.autosave.tab.snapshot.as_ref().unwrap().path.clone();
        assert_ne!(first, second);
        let mut other = instance(&dir);
        other.check_recovery();
        assert!(other.recovery.is_none());
        s.switch_tab(0);
        assert_eq!(s.autosave.tab.snapshot.as_ref().unwrap().path, first);
        s.history.mark_saved();
        wait_for(&mut s, |_| !first.exists());
        assert!(second.exists());
        drop(s);
        other.check_recovery();
        assert_eq!(other.recovery.as_ref().unwrap().name, "Second");
        other.discard_recovery();
        assert!(!second.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_latest_valid_project_prompts_and_the_menu_can_restore_an_older_one() {
        let dir = daw_core::scratch::path("recover-choice");
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let older = dir.join("recovery-1.daw");
        for (name, age, path) in [("Old: song", 120, older.clone()), ("Latest", 60, dir.join("autosave.daw"))] {
            file::save_recovery(&daw_core::Project { name: name.into(), ..Default::default() }, &path, None).unwrap();
            std::fs::OpenOptions::new().write(true).open(path).unwrap().set_modified(now - Duration::from_secs(age)).unwrap();
        }
        let broken = dir.join("recovery-3.daw");
        std::fs::write(&broken, "invalid: [").unwrap();
        let mut s = instance(&dir);
        s.check_recovery();
        assert_eq!(s.recovery.as_ref().unwrap().name, "Latest");
        let (id, r) = s.autosave.choices().next().unwrap();
        assert_eq!(r.name, "Old: song");
        let lock = Snapshot::claim(older).unwrap();
        s.recover_choice(id);
        assert!(!s.history.dirty());
        drop(lock);
        let cmd = crate::views::menus::Cmd::parse(&format!("recover-copy-{id}")).unwrap();
        let _ = crate::views::menus::run(&mut s, cmd);
        assert_eq!(s.project.name, "Old: song");
        assert!(s.autosave.choices().next().is_none());
        assert_eq!(s.recovery.as_ref().unwrap().name, "Latest");
        assert!(s.notice_actions().is_empty());
        s.discard_recovery();
        assert!(s.recovery.is_none());
        assert!(broken.exists());
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn another_crash_keeps_the_previous_unanswered_project() {
        let dir = daw_core::scratch::path("recover");
        std::fs::create_dir_all(&dir).unwrap();
        let (auto, keep) = (dir.join("autosave.daw"), dir.join("recovery.daw"));
        let mut p = daw_core::Project { name: "First".into(), ..Default::default() };
        file::save_copy(&p, &keep).unwrap();
        std::fs::write(keep.with_extension("path"), "prior.daw").unwrap();
        p.name = "Second".into();
        file::save_recovery(&p, &auto, None).unwrap();
        let mut s = instance(&dir);
        s.check_recovery();
        let first = s.recovery.as_ref().unwrap().name.clone();
        s.recover();
        assert!(s.history.dirty());
        assert_eq!(s.project.name, first);
        assert!(s.recovery.is_none());
        assert!(s.notice_actions().is_empty());
        let (id, next) = s.autosave.choices().next().unwrap();
        assert_ne!(next.name, first);
        s.recover_choice(id);
        assert!(s.recovery.is_none());
        assert_eq!(s.tabs.count(), 2);
        assert!(s.history.dirty());
        wait_for(&mut s, |s| s.autosave.tab.revision.is_some());
        s.switch_tab(0);
        wait_for(&mut s, |s| s.autosave.tab.revision.is_some());
        // Both documents must still be offered after another unclean exit.
        drop(s);
        let mut s = instance(&dir);
        let mut recovered = Vec::new();
        s.check_recovery();
        let r = s.recovery.as_ref().unwrap();
        recovered.push((r.name.clone(), r.original.clone()));
        s.discard_recovery();
        assert!(s.notice_actions().is_empty());
        recovered.extend(s.autosave.choices().map(|(_, r)| (r.name.clone(), r.original.clone())));
        assert!(recovered.contains(&("First".into(), Some("prior.daw".into()))));
        assert!(recovered.contains(&("Second".into(), None)));
        assert!(s.recovery.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn in_flight_worker_only_clears_its_own_snapshot_after_close() {
        let dir = daw_core::scratch::path("closing-save");
        let writer = Snapshot::new(&dir).unwrap();
        let path = writer.path.clone();
        let mut s = instance(&dir);
        s.autosave.tab.snapshot = Some(writer.clone());
        s.new_project();
        let live = Snapshot::new(&dir).unwrap();
        file::save_copy(&s.project, &live.path).unwrap();
        file::save_copy(&s.project, &path).unwrap();
        assert!(path.exists());
        drop(writer);
        assert!(!path.exists() && live.path.exists());
        live.discard();
        drop(live);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
