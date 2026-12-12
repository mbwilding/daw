//! Desktop project jobs. Workers own snapshots, never the live state or audio processor.
use crate::{app::State, views::save::SaveDialog};
use daw_core::gather::{Gathered, MediaMode};
use std::{path::PathBuf, sync::mpsc::{Receiver, TryRecvError}};

enum ResultOfJob {
    Open(Box<daw_session::Opened>),
    Save(daw_session::Saved),
    Removed(Gathered),
}

struct Job {
    path: PathBuf,
    revision: u64,
    dialog: Option<SaveDialog>,
    writing: bool,
    stale: bool,
    done: Receiver<Result<ResultOfJob, String>>,
}

#[derive(Default)]
pub(crate) struct ProjectIo {
    job: Option<Job>,
}

impl ProjectIo {
    pub fn ready(&self) -> Result<(), String> {
        if self.job.is_some() { Err("A project is already opening or saving.".into()) } else { Ok(()) }
    }

    pub fn replaced(&mut self) {
        if let Some(job) = &mut self.job {
            if job.writing {
                job.stale = true;
            } else {
                self.job = None;
            }
        }
    }
}

impl Drop for ProjectIo {
    fn drop(&mut self) {
        // On exit, finish publishing a requested save. An unaccepted move keeps the sources.
        if let Some(job) = self.job.take().filter(|job| job.writing) {
            let _ = job.done.recv();
        }
    }
}

impl State {
    pub(crate) fn begin_open(&mut self, path: PathBuf) -> Result<(), String> {
        self.project_io.ready()?;
        let input = path.clone();
        let done = self.on_thread("open-project", move || daw_session::open(&input).map(|p| ResultOfJob::Open(Box::new(p))))?;
        self.notice = Some(format!("Opening {}…", crate::kit::shown(&path)));
        self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: None, writing: false, stale: false, done });
        Ok(())
    }

    pub(crate) fn begin_save(&mut self, path: PathBuf, dialog: Option<&SaveDialog>) -> Result<(), String> {
        self.project_io.ready()?;
        self.capture_plugins();
        let snapshot = self.project.clone();
        let target = path.clone();
        let options = dialog.cloned();
        let name = self.save_name.text.trim().to_owned();
        let done = self.on_thread("save-project", move || {
            let (output, mode) = match options {
                Some(d) => (daw_session::destination(&d.folder, &name, d.subfolder)?, d.media),
                None => (target, MediaMode::Leave),
            };
            daw_session::write(snapshot, output, mode).map(ResultOfJob::Save)
        })?;
        self.notice = Some(format!("Saving {}…", crate::kit::shown(&path)));
        self.project_io.job = Some(Job { path, revision: self.history.revision(), dialog: dialog.cloned(), writing: true, stale: false, done });
        Ok(())
    }

    pub(crate) fn poll_project_io(&mut self) -> bool {
        let Some(job) = &self.project_io.job else { return false };
        let result = match job.done.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Project worker stopped unexpectedly".into()),
        };
        let job = self.project_io.job.take().unwrap();
        if job.stale {
            if let Err(e) = result { self.notice = Some(e); }
            return true;
        }
        let unchanged = self.history.revision() == job.revision;
        match result {
            Err(e) => {
                if !job.writing && self.settings.recent.contains(&job.path) && !job.path.exists() {
                    self.settings.remove_recent(&job.path);
                    self.save_settings();
                }
                if let Some(d) = job.dialog { self.save_dialog = Some(d); }
                self.notice = Some(e);
            }
            Ok(ResultOfJob::Open(opened)) => {
                if unchanged && !self.is_recording() {
                    self.accept_open(&job.path, *opened);
                } else {
                    self.notice = Some("Opening cancelled because the current project changed or recording started.".into());
                }
            }
            Ok(ResultOfJob::Save(saved)) => {
                let staged = saved.apply(&mut self.project, &mut self.history, &mut self.path, job.revision);
                let mut moving = false;
                if let Some(d) = job.dialog {
                    moving = d.media == MediaMode::Move;
                    self.settings.save_as = daw_core::settings::SaveAsSettings { subfolder: d.subfolder, media: d.media };
                    if d.media != MediaMode::Leave {
                        self.sync();
                    }
                }
                self.remember_recent(&job.path);
                if moving && unchanged && !self.is_recording() {
                    match self.on_thread("finish-move", move || Ok(ResultOfJob::Removed(staged.finish(true)))) {
                        Ok(done) => self.project_io.job = Some(Job { done, dialog: None, ..job }),
                        Err(e) => self.notice = Some(format!("Saved and kept the original media. {e}")),
                    }
                } else {
                    self.saved_notice(&job.path, &staged.finish(false));
                    if moving {
                        self.notice = Some("Saved a copy. Kept the original media because edits or recording continued.".into());
                    }
                }
            }
            Ok(ResultOfJob::Removed(report)) => self.saved_notice(&job.path, &report),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn finish(s: &mut State) {
        let start = Instant::now();
        while s.project_io.job.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            s.poll_project_io();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn move_only_removes_sources_after_the_live_session_accepts_the_file() {
        for edit in [false, true] {
            let root = daw_core::scratch::path("async-move");
            std::fs::create_dir_all(&root).unwrap();
            let source = root.join("test.wav");
            std::fs::write(&source, b"recording").unwrap();
            let mut s = State::new();
            s.add_track();
            s.project.tracks[0].items.push(daw_core::Item::audio(&source, 0.0, 1.0));
            let d = SaveDialog { folder: root.clone(), subfolder: true, media: MediaMode::Move };
            s.save_name = rune_ui::TextEdit::new("Session".to_owned());
            let path = d.path("Session");
            s.begin_save(path.clone(), Some(&d)).unwrap();
            if edit { s.add_track(); }
            assert!(source.exists());
            finish(&mut s);
            assert_eq!(s.history.dirty(), edit);
            assert_eq!(source.exists(), edit);
            let saved = daw_core::file::load(&path).unwrap();
            assert_eq!(saved.media().next(), s.project.media().next());
            assert!(saved.media().next().unwrap().is_file());
            drop(s);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn a_background_save_never_marks_later_edits_clean_or_replaces_another_project() {
        let path = daw_core::scratch::path("async.daw");
        let mut s = State::new();
        s.add_track();
        s.begin_save(path.clone(), None).unwrap();
        s.add_track();
        finish(&mut s);
        assert_eq!(daw_core::file::load(&path).unwrap().tracks.len(), 1);
        assert!(s.history.dirty());
        assert_eq!(s.project.tracks.len(), 2);
        s.begin_open(path.clone()).unwrap();
        s.add_track();
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), 3);
        s.begin_open(path.clone()).unwrap();
        finish(&mut s);
        assert_eq!(s.project.tracks.len(), 1);
        s.begin_save(path.clone(), None).unwrap();
        s.new_project();
        finish(&mut s);
        assert!(s.path.is_none() && s.project.tracks.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
