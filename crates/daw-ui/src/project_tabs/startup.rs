use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

pub(super) struct Restore {
    active: PathBuf,
    before: usize,
    done: Receiver<Vec<(PathBuf, Result<daw_session::Opened, String>)>>,
}

impl State {
    pub(super) fn remember_session(&mut self) {
        // Keep the previous list if the user exits before restoration finishes.
        if self.tabs.restoring.is_some() || self.project_io.animating() { return; }
        let active = self.path.as_ref().or(self.imported_from.as_ref());
        let mut paths = Vec::new();
        for i in 0..self.tabs.count() {
            let path = if i == self.tabs.current { active } else {
                let d = &self.tabs.parked[i - usize::from(i > self.tabs.current)];
                d.path.as_ref().or(d.imported_from.as_ref()).or_else(|| d.pending.as_ref().map(|p| &p.0))
            };
            if let Some(path) = path && !paths.contains(path) { paths.push(path.clone()); }
        }
        self.settings.last_active = active.cloned();
        self.settings.last_tabs = paths;
        self.save_settings();
    }

    pub(crate) fn start_projects(&mut self, mode: Startup) {
        match mode {
            Startup::Blank => return,
            Startup::Prompt => { self.tabs.prompt = Some(Prompt::Startup); return; }
            Startup::New => { self.create_project(false); return; }
            Startup::LastTabs | Startup::LastActive => {}
        }
        let mut paths = self.settings.last_tabs.clone();
        let Some(active) = self.settings.last_active.clone().or_else(|| paths.first().cloned()) else { return };
        let before = paths.iter().position(|p| *p == active).unwrap_or(0);
        paths.retain(|p| *p != active);
        self.open_destination(active.clone(), false);
        if mode == Startup::LastTabs && !paths.is_empty() {
            match self.on_thread("restore-tabs", move || paths.into_iter().map(|path| {
                let opened = daw_session::open(&path);
                (path, opened)
            }).collect()) {
                Ok(done) => self.tabs.restoring = Some(Restore { active, before, done }),
                Err(e) => self.notice = Some(e),
            }
        }
    }

    pub(crate) fn poll_startup_tabs(&mut self) -> bool {
        let Some(restore) = &self.tabs.restoring else { return false };
        if self.project_io.animating() { return false; }
        let results = match restore.done.try_recv() {
            Ok(results) => results,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.tabs.restoring = None;
                self.notice = Some("Could not restore project tabs".into());
                return true;
            }
        };
        let restore = self.tabs.restoring.take().unwrap();
        let unchanged = self.path.as_ref().or(self.imported_from.as_ref()) == Some(&restore.active) && self.tabs.count() == 1;
        let mut failed = Vec::new();
        for (i, (path, result)) in results.into_iter().enumerate() {
            match result {
                Err(_) => failed.push(daw_session::project_name(&path)),
                Ok(opened) if !self.has_open_path(&path) => {
                    self.tabs.parked.push(Document::loaded(path, opened));
                    if unchanged && i < restore.before { self.tabs.current += 1; }
                }
                _ => {}
            }
        }
        if !unchanged && self.path.is_none() && self.imported_from.is_none() && !self.history.dirty()
            && !self.tabs.parked.is_empty() && !self.has_project_content() && self.tab_ready() {
            self.tabs.parked.remove(0).resume(self);
            failed.push(daw_session::project_name(&restore.active));
        }
        if !failed.is_empty() { self.notice = Some(format!("Could not restore {}", failed.join(", "))); }
        true
    }

    pub(crate) fn create_project(&mut self, tab: bool) {
        if let Some(path) = self.settings.project_template.clone() {
            self.use_template(path, tab);
        } else if tab { self.new_tab(); } else { self.new_project(); }
    }
}

pub(super) fn prompt(s: &State) -> El {
    let active = s.settings.last_active.as_ref().or(s.settings.last_tabs.first());
    let mut card = kit::dialog::<State>("startup-choice", "Open a project", 430., 18.).gap(9.);
    let choice = |mode, id, label: &str| {
        kit::text_button(id, label, (mode == Startup::LastTabs).then(CYAN)).w_full()
            .on_press(move |s: &mut State| { s.tabs.cancel(); s.start_projects(mode); })
    };
    if let Some(path) = active {
        card = card.child(kit::label("Previous session"))
            .child(text(daw_session::project_name(path)).font(TITLE).color(TEXT()).truncate().help(kit::shown(path)));
        if s.settings.last_tabs.len() > 1 {
            card = card.child(choice(Startup::LastTabs, "startup-tabs", &format!("Restore all {} tabs", s.settings.last_tabs.len())));
        }
        card = card.child(choice(Startup::LastActive, "startup-active", "Open last active project"));
    }
    card = card.child(kit::label("Start a project"));
    if let Some(path) = &s.settings.project_template {
        card = card.child(choice(Startup::New, "startup-new", "New from default template").help(kit::shown(path)));
    }
    card.child(choice(Startup::Blank, "startup-blank", "New empty project"))
        .child(kit::text_button("startup-open", "Browse projects…", None).w_full()
            .on_press(|s: &mut State, tx: &mut Tx| { s.tabs.cancel(); s.open(tx); }))
}

fn folder() -> PathBuf {
    crate::dirs::data().unwrap_or_else(crate::dirs::projects).join("Project Templates")
}

pub(crate) fn templates() -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(folder()).into_iter().flatten().flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("daw")) && p.is_file())
        .collect();
    files.sort_by_cached_key(|p| daw_session::project_name(p).to_lowercase());
    files
}

fn picker(title: &str) -> rune_ui::FileDialogOptions {
    let directory = folder();
    let _ = std::fs::create_dir_all(&directory);
    rune_ui::FileDialogOptions {
        title: title.into(), directory: Some(directory),
        filters: vec![("Project template".into(), vec!["daw".into()])],
        ..Default::default()
    }
}

impl State {
    pub(crate) fn choose_project_template(&mut self, default: bool, tx: &mut Tx) {
        let title = if default { "Choose default project template" } else { "New project from template" };
        tx.open_file(picker(title), move |s: &mut State, r, _| {
            let Some(path) = s.chosen(r) else { return };
            if default {
                s.settings.project_template = Some(path);
                s.save_settings();
            } else {
                s.use_template(path, s.path.is_some() || s.import_report.is_some() || s.history.dirty());
            }
        });
    }

    pub(crate) fn save_project_template(&mut self, tx: &mut Tx) {
        let mut options = picker("Save as project template");
        options.file_name = Some("Template.daw".into());
        tx.save_file(options, |s: &mut State, r, _| {
            if let Some(mut path) = s.chosen(r) {
                if path.extension().is_none() { path.set_extension("daw"); }
                s.save_template_copy(path);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn finish(s: &mut State) {
        let start = Instant::now();
        while s.tabs.restoring.is_some() || s.project_io.ready().is_err() {
            assert!(start.elapsed() < Duration::from_secs(10));
            s.poll_project_io();
            s.advance_open(start.elapsed().as_secs_f64());
            s.poll_startup_tabs();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn restore_open_files_in_order_with_active_middle_tab_and_missing_file() {
        let dir = daw_core::scratch::path("startup-tabs");
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["Lead.daw", "Mix.daw", "Bass.daw"].map(|n| dir.join(n));
        let mut s = State::new();
        for (i, path) in files.iter().enumerate() {
            if i > 0 { s.new_tab(); }
            s.try_save(path).unwrap();
        }
        s.switch_tab(1);
        assert_eq!(s.request_exit(), rune_ui::CloseResponse::Close);
        assert_eq!(s.settings.startup, Startup::LastTabs);
        assert_eq!(s.settings.last_tabs, files);
        let config = dir.join("settings.yaml");
        s.settings.save(&config).unwrap();
        let mut r = State::new();
        r.settings = daw_core::Settings::load(&config);
        r.start_projects(r.settings.startup);
        finish(&mut r);
        assert_eq!(r.tabs.count(), 3);
        assert_eq!(r.tabs.current, 1);
        assert_eq!(r.path.as_ref(), Some(&files[1]));
        for (i, path) in files.iter().enumerate() {
            r.switch_tab(i);
            assert_eq!(r.path.as_ref(), Some(path));
        }
        let mut single = State::new();
        single.settings = s.settings.clone();
        single.start_projects(Startup::LastActive);
        assert_eq!(single.tabs.count(), 1);
        assert_eq!(single.path.as_ref(), Some(&files[1]));
        let mut missing = State::new();
        missing.settings = s.settings.clone();
        missing.settings.last_tabs.insert(0, dir.join("Gone.daw"));
        missing.start_projects(Startup::LastTabs);
        finish(&mut missing);
        assert_eq!(missing.tabs.current, 1);
        assert_eq!(missing.tabs.count(), 3);
        assert!(missing.notice.as_deref().unwrap().contains("Gone"));
    }

    #[test]
    fn prompt_opens_a_blank_project_without_changing_the_preference() {
        let mut s = State::new();
        s.settings.startup = Startup::Prompt;
        s.settings.project_template = Some("Tracking.daw".into());
        s.start_projects(s.settings.startup);
        let mut rt = crate::cursor::window(s);
        assert!(rt.state.tabs.confirming());
        crate::cursor::click_with(&mut rt, "startup-blank", Default::default(), &mut 0.3);
        assert!(!rt.state.tabs.confirming());
        assert_eq!(rt.state.settings.startup, Startup::Prompt);
        assert!(rt.state.project_io.ready().is_ok());
        assert!(rt.state.path.is_none());
    }

    #[test]
    fn templates_are_independent_unsaved_copies_and_blank_bypasses_them() {
        let dir = daw_core::scratch::path("startup-template");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Tracking.daw");
        let mut s = State::new();
        s.try_save(&dir.join("Original.daw")).unwrap();
        s.add_track();
        let original = s.path.clone();
        s.save_template_copy(path.clone());
        finish(&mut s);
        assert_eq!(s.path, original);
        assert!(s.history.dirty());
        let bytes = std::fs::read(&path).unwrap();
        let mut r = State::new();
        r.settings.project_template = Some(path.clone());
        r.start_projects(Startup::Blank);
        assert!(r.project.tracks.is_empty());
        r.start_projects(Startup::New);
        finish(&mut r);
        assert!(r.path.is_none());
        assert_eq!(r.project.name, "Untitled");
        assert_eq!(r.project.tracks.len(), 1);
        r.add_track();
        r.create_project(true);
        finish(&mut r);
        assert_eq!(r.tabs.count(), 2);
        assert_eq!(r.project.tracks.len(), 1);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(r.settings.recent.is_empty());
    }
}
