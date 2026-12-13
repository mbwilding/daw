//! Saving unsaved work in the background, and offering it back after a crash.

use crate::app::State;
use daw_core::file;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const EVERY: Duration = Duration::from_secs(30);

/// Unsaved work found from a session that didn't end cleanly.
#[derive(Clone, Debug)]
pub struct Recovery {
    pub name: String,
    pub original: Option<PathBuf>,
    pub saved: SystemTime,
}

fn files() -> Option<(PathBuf, PathBuf)> {
    pair("autosave")
}

/// Where unsaved work from a session that didn't end cleanly waits for an answer, apart from
/// the autosave so this session's autosaves don't overwrite it.
fn kept() -> Option<(PathBuf, PathBuf)> {
    pair("recovery")
}

fn pair(name: &str) -> Option<(PathBuf, PathBuf)> {
    let dir = crate::dirs::data()?.join("autosave");
    Some((dir.join(format!("{name}.{}", file::EXTENSION)), dir.join(format!("{name}.path"))))
}

fn remove(files: Option<(PathBuf, PathBuf)>) {
    if let Some((project, path)) = files {
        let _ = std::fs::remove_file(project);
        let _ = std::fs::remove_file(path);
    }
}

/// Never overwrite a previous unanswered recovery. Keep a standalone native
/// project beside it before promoting the next snapshot.
fn promote(auto: &std::path::Path, legacy: &std::path::Path, project: &std::path::Path, sidecar: &std::path::Path) -> std::io::Result<()> {
    if project.exists() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let archive = project.with_file_name(format!("recovery-{stamp}.{}", file::EXTENSION));
        let mut out = std::fs::OpenOptions::new().create_new(true).write(true).open(&archive)?;
        std::io::copy(&mut std::fs::File::open(project)?, &mut out)?;
        out.sync_all()?;
        log::info!("Kept earlier recovery in {}", archive.display());
    }
    std::fs::rename(auto, project)?;
    if legacy.exists() { std::fs::rename(legacy, sidecar)?; }
    Ok(())
}

impl State {
    /// Write the project aside if it has changed and isn't saved. Clears the autosave once the
    /// project is saved.
    pub fn autosave_tick(&mut self) {
        if let Some((revision, done)) = &self.autosave.saving {
            match done.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(true) if self.autosave.stale => remove(files()),
                Ok(true) => {
                    self.autosave.revision = Some(*revision);
                    self.autosave.release_recovered();
                }
                _ => self.notice = Some("Autosave failed. Save manually while daw retries.".into()),
            }
            self.autosave.stale = false;
            self.autosave.saving = None;
        }
        if !self.autosave.enabled || self.autosave.paused || self.project_io.loading() {
            return;
        }
        if !self.history.dirty() {
            self.autosave.release_recovered();
            if self.autosave.revision.take().is_some() {
                remove(files());
            }
            return;
        }
        let revision = self.history.revision();
        if self.autosave.saving.is_some() || self.autosave.revision == Some(revision) || self.autosave.at.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.autosave.at = Some(Instant::now());
        self.capture_plugins();
        let Some((file, _)) = files() else { return };
        let original = self.path.clone();
        let project = self.project.clone();
        let done = self.on_thread("autosave", move || {
            let _ = file.parent().map(std::fs::create_dir_all);
            file::save_recovery(&project, &file, original.as_deref()).is_ok()
        });
        match done {
            Ok(done) => self.autosave.saving = Some((revision, done)),
            Err(e) => self.notice = Some(format!("Could not start autosave. {e}")),
        }
    }

    /// Look for an autosave left behind by a session that ended with unsaved changes, or one
    /// still unanswered from an earlier start, and offer it back.
    pub fn check_recovery(&mut self) {
        let (Some((auto, auto_path)), Some((project, path))) = (files(), kept()) else { return };
        if auto.exists() && let Err(e) = promote(&auto, &auto_path, &project, &path) {
            self.autosave.paused = true;
            self.notice = Some(format!("Autosave paused to preserve previous work. {e}"));
        }
        let Ok(meta) = std::fs::metadata(&project) else { return };
        let original = file::recovery_original(&project, &path);
        let name = file::load(&project).map(|p| p.name).unwrap_or_else(|_| "Untitled".into());
        self.offer_recovery(Recovery { name, original, saved: meta.modified().unwrap_or(SystemTime::now()) });
    }

    /// Say unsaved work was found, with buttons to recover or discard it. File has the same
    /// two for when the notice has gone.
    pub fn offer_recovery(&mut self, r: Recovery) {
        let what = match &r.original {
            Some(p) => p.file_name().map_or(r.name.clone(), |n| n.to_string_lossy().into_owned()),
            None => r.name.clone(),
        };
        self.notify(format!("Unsaved changes to {what} were kept from {}.", ago(r.saved)), vec![("recover", "Recover"), ("discard-recovery", "Discard")]);
        self.recovery = Some(r);
    }

    pub fn recover(&mut self) {
        if !self.autosave.enabled {
            return;
        }
        let Some(r) = self.recovery.take() else { return };
        let Some((project, _)) = kept() else { return };
        let dir = r.original.as_deref().and_then(|o| file::folder(o).ok()).or_else(|| file::folder(&project).ok()).unwrap_or_default();
        match file::read_in(&project, &dir) {
            Ok((p, _)) => {
                let missing = daw_session::missing_files(&p);
                self.replace_project(p, r.original);
                self.missing = crate::views::missing::Missing::new(missing);
                self.history.touch();
                // Another crash before the next save must still be recoverable.
                self.autosave.recovered = true;
                self.notice = Some("Recovered unsaved changes. Save to keep them.".into());
            }
            Err(e) => {
                self.notice = Some(format!("Could not recover: {e}"));
                self.recovery = Some(r);
            }
        }
    }

    pub fn discard_recovery(&mut self) {
        if self.recovery.take().is_some() && self.autosave.enabled {
            remove(kept());
        }
    }
}

#[derive(Debug, Default)]
pub struct Autosave {
    pub enabled: bool,
    paused: bool,
    stale: bool,
    recovered: bool,
    revision: Option<u64>,
    at: Option<Instant>,
    /// The revision being written on a thread, which says whether it was.
    saving: Option<(u64, std::sync::mpsc::Receiver<bool>)>,
}

impl Autosave {
    fn release_recovered(&mut self) {
        if std::mem::take(&mut self.recovered) { remove(kept()); }
    }

    pub(crate) fn replaced(&mut self) {
        // Revisions restart at zero in every project.
        self.stale = self.saving.is_some();
        self.at = None;
        if self.revision.take().is_some() { remove(files()); }
        self.recovered = false;
    }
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

    #[test]
    fn disconnected_workers_allow_another_autosave() {
        let mut state = State::new();
        let (tx, rx) = std::sync::mpsc::channel();
        state.autosave.saving = Some((1, rx));
        drop(tx);
        state.autosave_tick();
        assert!(state.autosave.saving.is_none());
        assert!(state.autosave.revision.is_none());
    }

    #[test]
    fn another_crash_keeps_the_previous_unanswered_project() {
        let dir = daw_core::scratch::path("recover");
        std::fs::create_dir_all(&dir).unwrap();
        let (auto, keep) = (dir.join("auto.daw"), dir.join("recovery.daw"));
        let (old, path) = (dir.join("auto.path"), dir.join("recovery.path"));
        let mut p = daw_core::Project { name: "First".into(), ..Default::default() };
        file::save_copy(&p, &auto).unwrap();
        std::fs::write(&old, "prior.daw").unwrap();
        promote(&auto, &old, &keep, &path).unwrap();
        assert_eq!(file::recovery_original(&keep, &path), Some("prior.daw".into()));
        p.name = "Second".into();
        file::save_recovery(&p, &auto, None).unwrap();
        promote(&auto, &old, &keep, &path).unwrap();
        assert_eq!(file::recovery_original(&keep, &path), None);
        assert_eq!(file::load(&keep).unwrap().name, "Second");
        let archive = std::fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("recovery-")).unwrap();
        assert_eq!(file::load(&archive.path()).unwrap().name, "First");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
