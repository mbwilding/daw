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

impl State {
    /// Write the project aside if it has changed and isn't saved. Clears the autosave once the
    /// project is saved.
    pub fn autosave_tick(&mut self) {
        if let Some((revision, done)) = &self.autosave.saving
            && let Ok(saved) = done.try_recv()
        {
            if saved {
                self.autosave.revision = Some(*revision);
            }
            self.autosave.saving = None;
        }
        if !self.autosave.enabled {
            return;
        }
        if !self.history.dirty() {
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
        let Some((file, path)) = files() else { return };
        let original = self.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let project = self.project.clone();
        let done = self.on_thread("autosave", move || {
            let _ = file.parent().map(std::fs::create_dir_all);
            file::save_copy(&project, &file).is_ok() && std::fs::write(&path, original).is_ok()
        });
        self.autosave.saving = done.ok().map(|done| (revision, done));
    }

    /// Look for an autosave left behind by a session that ended with unsaved changes, or one
    /// still unanswered from an earlier start, and offer it back.
    pub fn check_recovery(&mut self) {
        let (Some((auto, auto_path)), Some((project, path))) = (files(), kept()) else { return };
        if auto.exists() && std::fs::rename(&auto, &project).is_ok() {
            let _ = std::fs::rename(&auto_path, &path);
        }
        let Ok(meta) = std::fs::metadata(&project) else { return };
        let original = std::fs::read_to_string(&path).ok().filter(|p| !p.is_empty()).map(PathBuf::from);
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
                remove(kept());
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
    revision: Option<u64>,
    at: Option<Instant>,
    /// The revision being written on a thread, which says whether it was.
    saving: Option<(u64, std::sync::mpsc::Receiver<bool>)>,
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
