//! Review only files discovered by the recovery scanner. Never enumerate saved
//! projects, backups or media, and never unlink a path supplied by the project.
use super::{Recovery, Snapshot};
use crate::{app::State, kit, theme::*};
use rune_ui::{El, col, row, text};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc::{Receiver, TryRecvError}};
use std::time::SystemTime;

#[derive(Clone, Debug)]
struct RecoveryFile {
    path: PathBuf,
    recovery: Recovery,
    bytes: u64,
    digest: blake3::Hash,
    date: String,
}

impl RecoveryFile {
    fn read(snapshot: &Snapshot, expected: &Recovery) -> Option<Self> {
        let path = &snapshot.path;
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.modified().ok()? != expected.saved { return None }
        let text = std::fs::read_to_string(path).ok()?;
        // A legacy .path sidecar or a matching file name alone is not proof
        // that DAW wrote the file for recovery.
        let header = text.lines().next()?.strip_prefix("# daw-original ")?;
        let original: Option<PathBuf> = serde_json::from_str(header).ok()?;
        if original != expected.original { return None }
        let name = daw_core::file::from_str(&text).ok()?.name;
        let recovery = Recovery { name, original, saved: expected.saved };
        Some(Self {
            path: path.clone(), recovery, bytes: meta.len(),
            digest: blake3::hash(text.as_bytes()), date: local_date(expected.saved),
        })
    }

    fn original(&self) -> Option<&Path> {
        self.recovery.original.as_deref().filter(|p| p.is_absolute() && p.parent() != self.path.parent())
    }

    fn unchanged(&self, lock: &Snapshot) -> bool {
        self.path == lock.path && !lock.discard.load(std::sync::atomic::Ordering::Acquire)
            && std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == self.bytes
                && m.modified().ok() == Some(self.recovery.saved))
            && std::fs::read(&self.path).is_ok_and(|bytes| blake3::hash(&bytes) == self.digest)
    }
}

#[derive(Debug)]
struct Row {
    copy: RecoveryFile,
    // Index of a strictly newer, validated recovery of the same original.
    keeper: Option<usize>,
    selected: bool,
}

fn review(candidates: Vec<(PathBuf, Recovery)>, offered: Option<Arc<Snapshot>>) -> Vec<Row> {
    let mut copies = Vec::new();
    for (path, recovery) in candidates {
        let Some(lock) = offered.as_ref().filter(|s| s.path == path).cloned()
            .or_else(|| Snapshot::claim(path).ok()) else { continue };
        if let Some(copy) = RecoveryFile::read(&lock, &recovery) { copies.push(copy); }
    }
    copies.sort_by_key(|c| std::cmp::Reverse(c.recovery.saved));
    let mut rows: Vec<Row> = Vec::new();
    for copy in copies {
        // Never group untitled projects by their names. Two projects called
        // "Untitled" can be entirely unrelated.
        let keeper = copy.original().and_then(|path| rows.iter().position(|r| {
            r.copy.recovery.saved > copy.recovery.saved && r.copy.original() == Some(path)
        }));
        rows.push(Row { copy, keeper, selected: false });
    }
    rows
}

#[derive(Debug)]
struct Removed {
    paths: Vec<PathBuf>,
    skipped: usize,
}

fn remove(pairs: Vec<(RecoveryFile, RecoveryFile)>, offered: Option<Arc<Snapshot>>, automatic: bool) -> Removed {
    let mut result = Removed { paths: Vec::new(), skipped: pairs.len() };
    for (old, keep) in pairs {
        if old.original().is_none() || old.original() != keep.original() || old.recovery.saved >= keep.recovery.saved
            || (automatic && old.digest != keep.digest) { continue }
        let Some(newer) = offered.as_ref().filter(|s| s.path == keep.path).cloned()
            .or_else(|| Snapshot::claim(keep.path.clone()).ok()) else { continue };
        let Ok(older) = Snapshot::claim(old.path.clone()) else { continue };
        // Reclaim and verify BOTH files after the review. Another instance may
        // have recovered either file, or rewritten it with the same timestamp.
        if !keep.unchanged(&newer) || !old.unchanged(&older) { continue }
        if std::fs::remove_file(&older.path).is_ok() {
            let _ = std::fs::remove_file(older.path.with_extension("lock"));
            result.paths.push(old.path);
            result.skipped -= 1;
        }
    }
    result
}

#[derive(Debug)]
enum Work {
    Review(Receiver<Vec<Row>>),
    Remove(Receiver<Removed>),
}

#[derive(Debug, Default)]
pub(super) struct Cleanup {
    open: bool,
    confirming: bool,
    rows: Vec<Row>,
    work: Option<Work>,
    message: Option<String>,
}

impl Cleanup {
    pub(super) fn removing(&self) -> bool { matches!(self.work, Some(Work::Remove(_))) }
}

impl State {
    pub(crate) fn reviewing_recovery(&self) -> bool { self.autosave.cleanup.open }

    pub(crate) fn close_recovery_cleanup(&mut self) {
        let c = &mut self.autosave.cleanup;
        if c.confirming {
            c.confirming = false;
        } else if c.removing() {
            c.open = false;
        } else {
            *c = Cleanup::default();
        }
    }

    pub(crate) fn review_recovery(&mut self, automatic: bool) {
        if !self.autosave.enabled { return }
        if self.autosave.cleanup.work.is_some() {
            if !automatic { self.autosave.cleanup.open = true; }
            return;
        }
        let offered = self.autosave.offered.clone();
        let candidates = offered.iter().zip(self.recovery.iter()).map(|(file, r)| (file.path.clone(), r.clone()))
            .chain(self.autosave.others.iter().map(|c| (c.path.clone(), c.recovery.clone())))
            .filter(|(path, _)| !self.has_open_path(path))
            .collect();
        let mut c = Cleanup { open: !automatic, ..Default::default() };
        match self.on_thread("recovery-review", move || review(candidates, offered)) {
            Ok(rx) => c.work = Some(Work::Review(rx)),
            Err(e) => c.message = Some(e),
        }
        self.autosave.cleanup = c;
    }

    fn remove_recovery(&mut self, automatic: bool) {
        let c = &self.autosave.cleanup;
        if c.work.is_some() || !(automatic || (c.open && c.confirming)) { return }
        let pairs: Vec<_> = c.rows.iter().filter_map(|row| {
            let keep = &c.rows.get(row.keeper?)?.copy;
            if self.has_open_path(&row.copy.path) || self.has_open_path(&keep.path) { return None }
            let eligible = if automatic { row.copy.digest == keep.digest } else { row.selected };
            eligible.then(|| (row.copy.clone(), keep.clone()))
        }).collect();
        let c = &mut self.autosave.cleanup;
        c.confirming = false;
        if pairs.is_empty() {
            if automatic { *c = Cleanup::default(); }
            else { c.message = Some("The selected copies are no longer available.".into()); }
            return;
        }
        let offered = self.autosave.offered.clone();
        let task = self.on_thread("recovery-cleanup", move || remove(pairs, offered, automatic));
        let c = &mut self.autosave.cleanup;
        match task {
            Ok(rx) => c.work = Some(Work::Remove(rx)),
            Err(e) => c.message = Some(e),
        }
    }

    pub(crate) fn recovery_cleanup_poll(&mut self) -> bool {
        let c = &mut self.autosave.cleanup;
        let Some(work) = &c.work else { return false };
        enum Reply { Review(Vec<Row>), Removed(Removed) }
        let reply = match work {
            Work::Review(rx) => rx.try_recv().map(Reply::Review),
            Work::Remove(rx) => rx.try_recv().map(Reply::Removed),
        };
        if matches!(reply, Err(TryRecvError::Empty)) { return false }
        c.work = None;
        match reply {
            Ok(Reply::Review(rows)) => {
                c.rows = rows;
                if !c.open {
                    if self.settings.clean_recovery_copies { self.remove_recovery(true); }
                    else { *c = Cleanup::default(); }
                }
            }
            Ok(Reply::Removed(done)) => {
                self.autosave.others.retain(|choice| !done.paths.contains(&choice.path));
                let open = c.open;
                *c = Cleanup::default();
                if open {
                    self.review_recovery(false);
                    let mut message = if done.paths.len() == 1 { "Discarded one recovery copy.".into() } else { format!("Discarded {} recovery copies.", done.paths.len()) };
                    if done.skipped > 0 { message.push_str(&format!(" Kept {} changed or unavailable copies.", done.skipped)); }
                    self.autosave.cleanup.message = Some(message);
                }
            }
            Err(_) => c.message = Some("Recovery cleanup stopped unexpectedly.".into()),
        }
        true
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 { return format!("{bytes} B") }
    if bytes < 1 << 20 { return format!("{:.1} KB", bytes as f64 / 1024.0) }
    format!("{:.1} MB", bytes as f64 / (1 << 20) as f64)
}

fn local_date(time: SystemTime) -> String {
    let Ok(since_epoch) = time.duration_since(SystemTime::UNIX_EPOCH) else { return super::ago(time) };
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
        let ticks = since_epoch.as_nanos() / 100 + 116_444_736_000_000_000;
        let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        // SAFETY: All time buffers are valid for the call. A null zone uses the system zone.
        if unsafe { FileTimeToSystemTime(&file, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0 } {
            return format!("{:04}-{:02}-{:02}  {:02}:{:02}", local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute);
        }
    }
    #[cfg(unix)]
    {
        let secs = since_epoch.as_secs() as libc::time_t;
        let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
        // SAFETY: localtime_r initializes out on success.
        if !unsafe { libc::localtime_r(&secs, out.as_mut_ptr()) }.is_null() {
            let local = unsafe { out.assume_init() };
            return format!("{:04}-{:02}-{:02}  {:02}:{:02}", local.tm_year + 1900, local.tm_mon + 1, local.tm_mday, local.tm_hour, local.tm_min);
        }
    }
    super::ago(time)
}

fn entry(c: &Cleanup, i: usize, r: &Row) -> El {
    let copy = &r.copy;
    let label = match copy.recovery.name.as_str() {
        "" | "Untitled" if copy.original().is_some() => copy.recovery.title(),
        "" => "Untitled".into(),
        name => name.to_owned(),
    };
    let detail = copy.recovery.original.as_deref().map(kit::shown).unwrap_or_else(|| "Never saved".into());
    let status = match r.keeper {
        None if copy.original().is_none() => "Protected",
        None => "Newest",
        Some(n) if c.rows[n].copy.digest == copy.digest => "Identical",
        Some(_) => "Older",
    };
    let selectable = r.keeper.is_some() && !c.confirming;
    let line = row().key(format!("recovery-row-{i}")).w_full().gap(10.).px(10.).py(8.).center_y().radius(7.)
        .fill(if r.selected { CYAN().alpha(0.09) } else { fg(0.025) })
        .child(text(if r.selected { "✓" } else if selectable { "□" } else { "" }).w(14.).font(TITLE).color(if r.selected { CYAN() } else { DIM() }))
        .child(col().min_w(0.).grow(1.).gap(4.)
            .child(text(label.clone()).font(NAME).color(TEXT()).truncate())
            .child(text(detail.clone()).font(SMALL).color(DIM()).truncate()))
        .child(col().gap(4.)
            .child(text(copy.date.clone()).font(SMALL).color(TEXT_2()))
            .child(text(format!("{}   ·   {status}", size(copy.bytes))).font(SMALL).color(if selectable { CYAN() } else { DIM() })))
        .help(detail);
    if !selectable { return line }
    line.role("checkbox").label(format!("Select {label}, {}", copy.date)).checked(r.selected).focusable(true).press_on_return().hover_fill(fg(0.08))
        .on_press(move |s: &mut State| {
            if let Some(row) = s.autosave.cleanup.rows.get_mut(i) { row.selected ^= true; }
        })
}

pub(crate) fn view(s: &State, width: f32, height: f32) -> Option<El> {
    let c = &s.autosave.cleanup;
    if !c.open { return None }
    let n = c.rows.iter().filter(|r| r.selected).count();
    let bytes = c.rows.iter().filter(|r| r.selected).map(|r| r.copy.bytes).sum::<u64>();
    let title = if c.confirming { "Discard selected recovery copies?" } else { "Clean up recovery copies" };
    let cancel = kit::text_button("cleanup-close", if c.confirming { "Back" } else { "Close" }, None)
        .on_press(State::close_recovery_cleanup);
    let mut card = kit::dialog::<State>("recovery-cleanup", title, (width - 28.).clamp(280., 640.), 16.).gap(12.)
        .child(text(title).font(TITLE).color(TEXT()).wrap());
    if let Some(message) = &c.message {
        card = card.child(text(message.clone()).font(SMALL).color(TEXT_2()).wrap());
    }
    if c.work.is_some() {
        let label = if c.removing() { "Checking and discarding selected copies…" } else { "Checking recovery copies…" };
        card = card.child(text(label).font(BODY).color(DIM())).child(kit::dialog_actions([cancel]));
    } else {
        let hint = if c.confirming {
            "These older versions will be permanently deleted. A newer recovery copy of each project will remain."
        } else if c.rows.is_empty() {
            "No recovery copies are available to clean up. Open projects and copies in use are excluded."
        } else {
            "Select older copies to discard. The newest recovery of each project and all never-saved projects stay protected."
        };
        card = card.child(text(hint).font(BODY).color(TEXT_2()).wrap());
        if !c.rows.is_empty() {
            let count = if c.confirming { n } else { c.rows.len() };
            let list = col().key(if c.confirming { "cleanup-selected" } else { "cleanup-list" }).gap(4.).w_full()
                .h((count as f32 * 60.).min((height - 268.).clamp(62., 364.)))
                .scroll(rune_ui::ScrollSpec::default())
                .children(c.rows.iter().enumerate().filter(|(_, r)| !c.confirming || r.selected).map(|(i, r)| entry(c, i, r)));
            card = card.child(kit::scroll_bar(list));
        }
        if !c.confirming {
            card = card.child(kit::field::check("cleanup-auto", "Remove older identical copies at startup", s.settings.clean_recovery_copies)
                .focusable(true).press_on_return().on_press(|s: &mut State, tx: &mut rune_ui::Tx| crate::views::menus::pick(s, "clean-recovery", tx)));
        }
        let action = if c.confirming {
            kit::text_button("cleanup-confirm", "Discard", Some(REC())).on_press(|s: &mut State| s.remove_recovery(false))
        } else {
            kit::text_button("cleanup-review", "Review…", Some(CYAN())).disabled(n == 0).opacity(if n == 0 { 0.4 } else { 1. })
                .on_press(|s: &mut State| s.autosave.cleanup.confirming = true)
        };
        card = card.child(kit::dialog_footer([text(format!("{n} selected  ·  {}", size(bytes))).font(SMALL).color(DIM()).min_w(0.).truncate()], [cancel, action]));
    }
    Some(kit::scrim("recovery-cleanup-layer", card, State::close_recovery_cleanup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::file;
    use std::time::{Duration, Instant};

    fn instance(root: &Path) -> State {
        let mut s = State::new();
        s.autosave.enabled = true;
        s.autosave.root = Some(root.to_owned());
        s
    }

    fn copy(root: &Path, age: u64, name: &str, original: Option<&Path>) -> PathBuf {
        std::fs::create_dir_all(root).unwrap();
        let path = root.join(format!("autosave-10-200-{age}.daw"));
        let project = daw_core::Project { name: name.into(), ..Default::default() };
        file::save_recovery(&project, &path, original).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        path
    }

    fn finish(s: &mut State) {
        let start = Instant::now();
        while s.autosave.cleanup.work.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            s.recovery_cleanup_poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn startup_removes_only_older_identical_recoveries_of_the_same_original() {
        let dir = daw_core::scratch::path("cleanup-duplicates");
        let root = dir.join("autosave");
        let path = dir.join("session.daw");
        let newest = copy(&root, 10, "Session", Some(&path));
        let duplicate = copy(&root, 20, "Session", Some(&path));
        let branch = copy(&root, 30, "Alternate", Some(&path));
        let other = copy(&root, 40, "Session", Some(&dir.join("elsewhere/session.daw")));
        let untitled = copy(&root, 50, "Untitled", None);
        let second = copy(&root, 60, "Untitled", None);
        let live = copy(&root, 70, "Session", Some(&path));
        let lock = Snapshot::claim(live.clone()).unwrap();
        let backup = root.join("session-2026.daw");
        std::fs::copy(&duplicate, &backup).unwrap();
        std::fs::write(&path, "saved project").unwrap();
        let media = dir.join("session.wav");
        std::fs::write(&media, "media").unwrap();
        let ordinary = root.join("recovery-20.daw");
        file::save_copy(&daw_core::Project::default(), &ordinary).unwrap();
        let mut s = instance(&root);
        s.settings.clean_recovery_copies = true;
        s.check_recovery();
        finish(&mut s);
        assert!(!duplicate.exists());
        assert!(!s.autosave.others.iter().any(|c| c.path == duplicate));
        assert!(s.recovery.is_some() && !s.reviewing_recovery());
        for kept in [newest, branch, other, untitled, second, live, backup, path, media, ordinary] {
            assert!(kept.exists(), "{}", kept.display());
        }
        drop((lock, s));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_review_requires_confirmation_and_preserves_the_newest_version() {
        let dir = daw_core::scratch::path("recovery-review-ui");
        let root = dir.join("autosave");
        let path = dir.join("song.daw");
        let newest = copy(&root, 10, "New mix", Some(&path));
        let older = copy(&root, 20, "Old mix", Some(&path));
        let mut s = instance(&root);
        s.check_recovery();
        assert!(s.autosave.cleanup.work.is_none());
        let cmd = crate::views::menus::Cmd::parse("review-recovery").unwrap();
        let _ = crate::views::menus::run(&mut s, cmd);
        finish(&mut s);
        assert_eq!(s.autosave.cleanup.rows.len(), 2);
        assert_eq!(s.autosave.cleanup.rows[1].keeper, Some(0));
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        rt.frame(t);
        for key in ["recovery-row-1", "cleanup-review", "cleanup-close", "cleanup-review"] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
            assert!(older.exists());
        }
        assert!(rt.state.autosave.cleanup.confirming);
        crate::cursor::click_with(&mut rt, "cleanup-confirm", Default::default(), &mut t);
        rt.update(|s, _| finish(s));
        assert!(!older.exists() && newest.exists());
        assert_eq!(rt.state.autosave.cleanup.rows.len(), 1);
        assert!(rt.state.autosave.cleanup.rows[0].keeper.is_none());
        drop(rt);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cleanup_rechecks_both_locks_and_contents_after_review() {
        let dir = daw_core::scratch::path("cleanup-locks");
        let root = dir.join("autosave");
        let path = dir.join("song.daw");
        let newest = copy(&root, 10, "New", Some(&path));
        let older = copy(&root, 20, "Old", Some(&path));
        let mut s = instance(&root);
        s.check_recovery();
        s.review_recovery(false);
        finish(&mut s);
        let pair = || vec![(s.autosave.cleanup.rows[1].copy.clone(), s.autosave.cleanup.rows[0].copy.clone())];
        assert_eq!(remove(pair(), None, false).skipped, 1, "keeper locked by a different window");
        let other_window = Snapshot::claim(older.clone()).unwrap();
        assert_eq!(remove(pair(), s.autosave.offered.clone(), false).skipped, 1);
        drop(other_window);
        let original = std::fs::read_to_string(&newest).unwrap();
        std::fs::write(&newest, original.replace("New", "Mix")).unwrap();
        std::fs::OpenOptions::new().write(true).open(&newest).unwrap()
            .set_modified(s.autosave.cleanup.rows[0].copy.recovery.saved).unwrap();
        assert_eq!(remove(pair(), s.autosave.offered.clone(), false).skipped, 1, "rewritten with the same size and timestamp");
        assert!(older.exists() && newest.exists());
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
