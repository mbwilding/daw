//! Only the active project owns the audio engine. Inactive tabs hold the document and
//! editor state by value, with no second device, callback, or idle plugin instances.
use crate::{app::State, kit, theme::*, views, media::ItemRef};
use daw_core::{History, Project, TrackId, settings::Startup};

mod startup;
pub(crate) use startup::templates;
use rune_ui::{CloseResponse, El, Tx, row, text};
use std::{mem, path::PathBuf};

#[derive(Default)]
pub(crate) struct Tabs {
    // The active document occupies the gap at 'current'.
    parked: Vec<Document>,
    restoring: Option<startup::Restore>,
    current: usize,
    prompt: Option<Prompt>,
    after_save: Option<Next>,
    save_when_ready: bool,
    pub scroll: Option<f32>,
}

enum Prompt {
    Startup,
    Open(PathBuf),
    Unsaved(Next),
}

enum Next {
    Close,
    CloseParked(usize),
    Quit,
    Replace(PathBuf),
}

impl Tabs {
    pub fn confirming(&self) -> bool { self.prompt.is_some() }
    pub fn cancel(&mut self) {
        self.prompt = None;
        self.after_save = None;
        self.save_when_ready = false;
    }
    pub fn count(&self) -> usize { self.parked.len() + 1 }
}

macro_rules! document {
    ($($field:ident: $ty:ty),* $(,)?) => {
        struct Document {
            project: Project,
            pending: Option<(PathBuf, daw_core::file::Found, Vec<PathBuf>)>,
            path: Option<PathBuf>,
            rows_y: f32,
            media_dir: Option<PathBuf>,
            project_dir: Option<PathBuf>,
            autosave: crate::autosave::TabSave,
            rate: f32,
            $($field: $ty,)*
        }

        impl Document {
            // Inactive projects only need their document until the first switch.
            fn loaded(source: PathBuf, opened: daw_session::Opened) -> Self {
                let mut doc = Self {
                    pending: Some((source, opened.found, opened.missing)),
                    project: opened.project, path: opened.path, rows_y: 0.,
                    media_dir: None, project_dir: None, rate: 1., autosave: Default::default(),
                    $($field: Default::default(),)*
                };
                doc.import_report = opened.report;
                doc
            }

            fn park(s: &mut State) -> Self {
                s.capture_plugins();
                s.detach_monitors();
                Self {
                    pending: None,
                    autosave: s.park_autosave(),
                    project: mem::take(&mut s.project),
                    path: s.path.take(),
                    rows_y: s.lives.rows_y.get(),
                    media_dir: s.browser.dir.clone(),
                    project_dir: s.browser.project_dir.clone(),
                    rate: s.play_rate,
                    $($field: mem::take(&mut s.$field),)*
                }
            }

            fn resume(self, s: &mut State) {
                let interactive = s.waker.is_some();
                if let Some((source, found, missing)) = self.pending {
                    let opened = daw_session::Opened { project: self.project, path: self.path, report: self.import_report, found, missing };
                    s.accept_open(&source, opened, interactive);
                    if interactive { s.track_project_load(s.project.name.clone()); }
                    return;
                }
                s.install_project(self.project, self.path, interactive);
                s.browser.project_dir = self.project_dir;
                if let Some(dir) = self.media_dir { s.browse_media(dir); }
                s.autosave.tab = self.autosave;
                $(s.$field = self.$field;)*
                s.tabs.scroll = Some(self.rows_y);
                s.set_play_rate(self.rate);
                if let Some(engine) = &mut s.engine { engine.seek(s.cursor); }
                s.lives.place_playhead(&s.project, s.clock_shown(), s.cursor, s.bars);
                s.lives.timeline.invalidate();
                if interactive {
                    s.plugin_status.pending = true;
                    s.track_project_load(s.project.name.clone());
                }
            }
        }
    };
}

document! {
    history: History,
    zooms: crate::zoom_history::Zooms,
    view: f64,
    bars: f32,
    cursor: f64,
    grid: crate::grid::Grid,
    snap: bool,
    selected: Option<TrackId>,
    picked: std::collections::HashSet<TrackId>,
    master_picked: bool,
    item: Option<ItemRef>,
    picked_items: Vec<daw_core::ItemId>,
    points: Option<views::curve::Picked>,
    marks_picked: Vec<views::marks::Mark>,
    razor: Vec<daw_core::razor::Area>,
    selection: Option<(f64, f64)>,
    piano: views::piano::Piano,
    fx_master: bool,
    fx_extra: Option<TrackId>,
    fx_focus: Option<usize>,
    fx_inside: Option<(Option<TrackId>, Vec<u32>)>,
    import_report: Option<Vec<String>>,
    imported_from: Option<PathBuf>,
    missing: Option<views::missing::Missing>,
    render_folder: Option<PathBuf>,
    render_pattern: Option<String>,
    timing: crate::tighten::Timing,
    correction: crate::correction::Panel,
    transients: crate::transients::Transients,
}

impl State {
    pub(crate) fn autosave_parked(&mut self) {
        for i in 0..self.tabs.parked.len() {
            let d = &mut self.tabs.parked[i];
            if !d.autosave.due(&d.history, &mut self.notice) { continue; }
            // An earlier write was still running on switch, or a retry is due.
            let mut tab = mem::take(&mut d.autosave);
            let d = &self.tabs.parked[i];
            if let Err(e) = tab.start(self, &d.project, &d.history, &d.path) {
                self.notice = Some(format!("Could not autosave an inactive project. {e}"));
            }
            self.tabs.parked[i].autosave = tab;
        }
    }

    pub(crate) fn tab_ready(&mut self) -> bool {
        let reason = if self.is_recording() || self.rendering.is_some() || self.freezing.is_some()
            || self.gluing.is_some() || self.matching.is_some() || self.capture.is_some()
        {
            Some("Finish recording or rendering before changing projects.".into())
        } else if self.collab.is_some() {
            Some("Leave the shared session before changing projects.".into())
        } else {
            self.project_io.ready().err()
        };
        if let Some(reason) = reason {
            self.notice = Some(reason);
            return false;
        }
        true
    }

    pub(crate) fn new_tab(&mut self) {
        if !self.tab_ready() { return; }
        let snap = self.snap;
        let grid = self.grid;
        let doc = Document::park(self);
        self.tabs.parked.insert(self.tabs.current, doc);
        self.tabs.current = self.tabs.parked.len();
        self.new_project();
        self.snap = snap;
        self.grid = grid;
        self.set_play_rate(1.0);
        self.tabs.scroll = Some(0.0);
    }

    fn tab_at(&self, index: usize) -> (&Project, &History) {
        if index == self.tabs.current { return (&self.project, &self.history); }
        let d = &self.tabs.parked[index - usize::from(index > self.tabs.current)];
        (&d.project, &d.history)
    }

    fn tab_for_path(&self, path: &std::path::Path) -> Option<usize> {
        let matches = |p: &PathBuf| daw_core::settings::same_file(p, path);
        if self.path.as_ref().is_some_and(matches) { return Some(self.tabs.current); }
        let i = self.tabs.parked.iter().position(|d| d.path.as_ref().is_some_and(matches))?;
        Some(i + usize::from(i >= self.tabs.current))
    }

    pub(crate) fn has_open_path(&self, path: &std::path::Path) -> bool {
        self.tab_for_path(path).is_some()
    }

    /// Revisit an open native document instead of creating two writers for one file.
    pub(crate) fn activate_path(&mut self, path: &std::path::Path) -> bool {
        let Some(i) = self.tab_for_path(path) else { return false };
        self.switch_tab(i);
        true
    }

    pub(crate) fn switch_tab(&mut self, index: usize) {
        if index == self.tabs.current || index > self.tabs.parked.len() || !self.tab_ready() { return; }
        let doc = Document::park(self);
        self.tabs.parked.insert(self.tabs.current, doc);
        self.tabs.current = index;
        self.tabs.parked.remove(index).resume(self);
    }

    pub(crate) fn cycle_tab(&mut self, back: bool) {
        let n = self.tabs.count();
        self.switch_tab((self.tabs.current + if back { n - 1 } else { 1 }) % n);
    }

    /// All interactive paths (chooser, recents, browser and drops) share this decision.
    pub fn open_path(&mut self, path: &std::path::Path) {
        if self.tabs.confirming() || self.activate_path(path) || !self.tab_ready() { return; }
        if self.path.is_some() || self.history.dirty() || self.import_report.is_some() || self.has_project_content() {
            self.tabs.prompt = Some(Prompt::Open(path.to_owned()));
        } else {
            self.open_destination(path.to_owned(), false);
        }
    }

    fn choose_destination(&mut self, new_tab: bool) {
        let Some(Prompt::Open(path)) = self.tabs.prompt.take() else { return };
        if !new_tab && self.history.dirty() {
            self.tabs.prompt = Some(Prompt::Unsaved(Next::Replace(path)));
        } else {
            self.open_destination(path, new_tab);
        }
    }

    pub(crate) fn request_tab_close(&mut self) {
        if self.tabs.confirming() || !self.tab_ready() { return; }
        if self.history.dirty() {
            self.tabs.prompt = Some(Prompt::Unsaved(Next::Close));
        } else {
            self.close_current();
        }
    }

    fn request_close_at(&mut self, index: usize) {
        if index == self.tabs.current { return self.request_tab_close(); }
        if index >= self.tabs.count() || self.tabs.confirming() || !self.tab_ready() { return; }
        if self.tab_at(index).1.dirty() {
            self.tabs.prompt = Some(Prompt::Unsaved(Next::CloseParked(index)));
        } else {
            self.close_parked(index);
        }
    }

    // Closing a background project must not reload the active project's plugins.
    fn close_parked(&mut self, index: usize) {
        if index == self.tabs.current || index >= self.tabs.count() { return; }
        self.tabs.parked.remove(index - usize::from(index > self.tabs.current));
        self.tabs.current -= usize::from(index < self.tabs.current);
    }

    fn close_current(&mut self) {
        self.tabs.cancel();
        if !self.tab_ready() { return; }
        if self.tabs.parked.is_empty() {
            self.new_project();
        } else {
            self.tabs.current = self.tabs.current.min(self.tabs.parked.len() - 1);
            self.tabs.parked.remove(self.tabs.current).resume(self);
        }
    }

    fn proceed(&mut self, next: Next, tx: &mut Tx) {
        match next {
            Next::Replace(path) => self.open_destination(path, false),
            Next::Close => self.close_current(),
            Next::CloseParked(index) => self.close_parked(index),
            Next::Quit => {
                if self.tabs.parked.iter().all(|d| !d.history.dirty()) {
                    self.finish_exit();
                    tx.quit();
                    return;
                }
                // Keep a successfully saved tab in the session while resolving other edits.
                if self.history.dirty() { self.close_current(); }
                if self.request_exit() == CloseResponse::Close { tx.quit(); }
            }
        }
    }

    pub(crate) fn finish_tab_save(&mut self, tx: &mut Tx) {
        if self.tabs.save_when_ready && self.project_io.ready().is_ok() {
            self.tabs.save_when_ready = false;
            self.tabs.after_save = Some(Next::Close);
            self.save(tx);
            return;
        }
        if self.tabs.after_save.is_some() && self.save_dialog.is_none() && self.project_io.ready().is_ok()
            && let Some(next) = self.tabs.after_save.take()
            && !self.history.dirty()
        {
            self.proceed(next, tx);
        }
    }

    pub(crate) fn request_exit(&mut self) -> CloseResponse {
        if !self.project.monitor_fx.is_empty() { self.capture_plugins(); }
        if self.tabs.confirming() { return CloseResponse::Defer; }
        if self.is_recording() {
            self.notice = Some("Stop recording before closing DAW.".into());
            return CloseResponse::Defer;
        }
        if self.history.dirty() {
            if self.tab_ready() { self.tabs.prompt = Some(Prompt::Unsaved(Next::Quit)); }
            return CloseResponse::Defer;
        }
        if let Some(i) = self.tabs.parked.iter().position(|d| d.history.dirty()) {
            self.switch_tab(i + usize::from(i >= self.tabs.current));
            self.notice = Some("Save or close this project before quitting.".into());
            return CloseResponse::Defer;
        }
        self.finish_exit();
        CloseResponse::Close
    }

    fn finish_exit(&mut self) {
        self.remember_session();
        self.autosave.replaced();
        for d in &mut self.tabs.parked { d.autosave.clear(); }
    }
}

pub fn strip(s: &State) -> Option<El> {
    if s.tabs.parked.is_empty() { return None; }
    let tabs = (0..=s.tabs.parked.len()).map(|i| {
        let (p, h) = s.tab_at(i);
        let active = i == s.tabs.current;
        let name = if p.name.is_empty() { "Untitled" } else { &p.name };
        let label = format!("{name}{}", if h.dirty() { " •" } else { "" });
        row().center_y().gap(4.).radius(7.).pl(6.).pr(3.).h(24.)
            .fill(if active { PANEL().mix(CYAN(), 0.18) } else { PANEL().mix(TEXT_2(), 0.08) })
            .border(1., if active { CYAN().alpha(0.55) } else { fg(0.09) })
            .child(text(label).key(format!("project-tab-{i}")).font(NAME).color(if active { CYAN() } else { TEXT_2() })
                .px(6.).py(2.).max_w(220.).truncate().cursor(rune_ui::Cursor::Pointer)
                .on_press(move |s: &mut State| s.switch_tab(i)))
            .child(kit::ghost_button(&format!("close-project-tab-{i}"), kit::icon::CLOSE, 22., "Close project tab")
                .on_press(move |s: &mut State| s.request_close_at(i)))
    });
    Some(row().w_full().gap(6.).px(10.).py(4.).center_y().fill(SIDE().mix(CYAN(), 0.045))
        .child(kit::scroll_bar_x(row().key("project-tabs").gap(5.).min_w(0.).shrink().scroll_x().children(tabs)))
        .child(kit::text_button("new-project-tab", "+", None).size(24., 24.).px(0.).radius(6.).help("New project tab").on_press(|s: &mut State| s.create_project(true))))
}

pub fn confirmation(s: &State) -> Option<El> {
    let cancel = kit::text_button("tab-cancel", "Cancel", None).on_press(|s: &mut State| s.tabs.cancel());
    let current = if s.project.name.is_empty() { "Untitled" } else { &s.project.name };
    let card = match s.tabs.prompt.as_ref()? {
        Prompt::Startup => startup::prompt(s),
        Prompt::Open(path) => {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            kit::dialog::<State>("tab-open", "Open project", 440., 18.).gap(12.)
                .child(text(format!("Open {file}")).font(TITLE).color(TEXT()).truncate().help(kit::shown(path)))
                .child(text(format!("Keep {current} open in its own tab or replace it?")).font(BODY).color(TEXT_2()).wrap())
                .child(kit::dialog_footer([cancel], [
                    kit::text_button("tab-replace", "Replace current", None).on_press(|s: &mut State| s.choose_destination(false)),
                    kit::text_button("tab-open-new", "Open in new tab", Some(CYAN())).on_press(|s: &mut State| s.choose_destination(true)),
                ]))
        }
        Prompt::Unsaved(next) => {
            let current = if let Next::CloseParked(index) = next {
                let name = &s.tab_at(*index).0.name;
                if name.is_empty() { "Untitled" } else { name }
            } else { current };
            let (verb, discard) = match next {
                Next::Replace(_) => ("replacing it", "Discard and replace"),
                _ => ("closing", "Discard and close"),
            };
            kit::dialog::<State>("tab-confirm", "Unsaved changes", 440., 18.).gap(16.)
                .child(text(format!("Save changes to {current} before {verb}?")).font(NAME).color(TEXT()).wrap())
                .child(kit::dialog_footer([cancel], [
                    kit::text_button("tab-discard", discard, Some(REC())).on_press(|s: &mut State, tx: &mut Tx| {
                        if let Some(Prompt::Unsaved(next)) = s.tabs.prompt.take() { s.proceed(next, tx); }
                    }),
                    kit::text_button("tab-save", "Save", Some(CYAN())).on_press(|s: &mut State, tx: &mut Tx| {
                        if let Some(Prompt::Unsaved(next)) = s.tabs.prompt.take() {
                            if let Next::CloseParked(index) = next {
                                // Only saving needs the document's live plugin state.
                                // A later switch cancels this request via install_project.
                                s.switch_tab(index);
                                if s.tabs.current == index { s.tabs.save_when_ready = true; }
                                return;
                            }
                            s.tabs.after_save = Some(next);
                            s.save(tx);
                        }
                    }),
                ]))
        }
    };
    Some(kit::scrim("tab-confirm-layer", card, |s: &mut State| s.tabs.cancel()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_has_a_close_button_and_background_close_keeps_the_current_project() {
        let mut s = State::new();
        s.add_track();
        s.project.name = "Guitar".into();
        s.new_tab();
        s.new_tab();
        s.project.name = "Bass".into();
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        for i in 0..3 {
            assert!(crate::cursor::rect(&rt, &format!("close-project-tab-{i}"))[2] > 0.);
        }
        for key in ["close-project-tab-1", "close-project-tab-0", "tab-cancel"] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
        }
        assert_eq!(rt.state.tabs.count(), 2);
        assert_eq!(rt.state.tabs.current, 1);
        assert_eq!(rt.state.project.name, "Bass");
        assert_eq!(rt.state.tab_at(0).0.name, "Guitar");
        for key in ["close-project-tab-0", "tab-discard"] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
        }
        assert_eq!(rt.state.tabs.count(), 1);
        assert_eq!(rt.state.tabs.current, 0);
        assert_eq!(rt.state.project.name, "Bass");
    }

    #[test]
    fn switching_retains_independent_history_selection_and_view() {
        let mut s = State::new();
        s.add_track();
        let selected = s.selected;
        let n = s.project.tracks.len();
        s.cursor = 12.5;
        s.bars = 14.;
        s.view = 2.;
        s.grid.div = 64;
        s.path = Some("original.daw".into());
        s.new_tab();
        assert!(s.path.is_none() && !s.history.dirty());
        s.add_track();
        s.add_track();
        s.grid.div = 8;
        let m = s.project.tracks.len();
        s.cycle_tab(true);
        assert_eq!(s.path.as_deref(), Some(std::path::Path::new("original.daw")));
        assert_eq!((s.cursor, s.bars, s.view, s.grid.div), (12.5, 14., 2., 64));
        assert_eq!(s.selected, selected);
        s.undo();
        assert_eq!(s.project.tracks.len(), n - 1);
        s.cycle_tab(false);
        assert_eq!((s.project.tracks.len(), s.grid.div), (m, 8));
        s.undo();
        assert_eq!(s.project.tracks.len(), m - 1);
    }

    #[test]
    fn background_edits_block_quit_and_close_needs_explicit_discard() {
        let mut s = State::new();
        s.add_track();
        s.new_tab();
        assert_eq!(s.request_exit(), CloseResponse::Defer);
        assert!(s.history.dirty());
        s.request_tab_close();
        assert!(s.tabs.confirming());
        assert_eq!(s.tabs.count(), 2);
        s.close_current();
        assert_eq!(s.tabs.count(), 1);
        assert_eq!(s.request_exit(), CloseResponse::Close);
    }

    #[test]
    fn reopening_a_native_project_preserves_its_unsaved_tab() {
        let mut s = State::new();
        s.path = Some("edit.daw".into());
        s.add_track();
        s.new_tab();
        s.open_path(std::path::Path::new("edit.daw"));
        assert!(s.history.dirty());
        assert_eq!(s.tabs.count(), 2);
        assert_eq!(s.tabs.current, 0);
    }

    #[test]
    fn opening_from_a_blank_tab_and_explicit_new_tab_skips_the_choice() {
        let path = daw_core::scratch::path("blank-open.daw");
        daw_core::file::save(&Project::default(), &path).unwrap();
        let mut s = State::new();
        s.open_path(&path);
        assert_eq!(s.path.as_ref(), Some(&path));
        assert_eq!(s.tabs.count(), 1);
        s.new_project();
        s.add_track();
        s.open_destination(path.clone(), true);
        assert!(!s.tabs.confirming());
        assert_eq!(s.tabs.count(), 2);
        assert!(s.has_open_path(&path));
        s.switch_tab(0);
        assert!(s.has_open_path(&path));
        assert!(s.history.dirty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn dropped_project_can_open_alongside_or_replace_only_after_confirming_discard() {
        let path = daw_core::scratch::path("dropped-project.daw");
        daw_core::file::save(&Project::default(), &path).unwrap();
        for replace in [false, true] {
            let mut s = State::new();
            s.add_track();
            s.drop_files(std::slice::from_ref(&path), None, 0.);
            let mut rt = crate::cursor::window(s);
            let mut now = 0.1;
            let mut click = |rt: &mut rune_ui::Runtime<State>, id: &str| crate::cursor::click_with(rt, id, Default::default(), &mut now);
            if replace {
                click(&mut rt, "tab-replace");
                assert!(rt.state.history.dirty());
                click(&mut rt, "tab-cancel");
                assert_eq!(rt.state.project.tracks.len(), 1);
                rt.update(|s, _| s.open_path(&path));
                rt.frame(2.);
                click(&mut rt, "tab-replace");
                click(&mut rt, "tab-discard");
                assert_eq!(rt.state.tabs.count(), 1);
            } else {
                click(&mut rt, "tab-open-new");
                assert_eq!(rt.state.tabs.count(), 2);
                assert!(rt.state.tab_at(0).1.dirty());
            }
            assert!(!rt.state.tabs.confirming());
            assert_eq!(rt.state.path.as_ref(), Some(&path));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn replace_after_save_only_continues_if_no_edits_arrive_during_save() {
        for edit in [false, true] {
            let old = daw_core::scratch::path("before.daw");
            let new = daw_core::scratch::path("after.daw");
            daw_core::file::save(&Project::default(), &new).unwrap();
            let mut s = State::new();
            s.path = Some(old.clone());
            s.add_track();
            s.open_path(&new);
            s.choose_destination(false);
            let mut rt = crate::cursor::window(s);
            crate::cursor::click_with(&mut rt, "tab-save", Default::default(), &mut 0.1);
            if edit { rt.state.add_track(); }
            let start = std::time::Instant::now();
            while !rt.state.poll_project_io() {
                assert!(start.elapsed() < std::time::Duration::from_secs(10));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            rt.update(|s, tx| s.finish_tab_save(tx));
            assert_eq!(daw_core::file::load(&old).unwrap().tracks.len(), 1);
            assert_eq!(rt.state.path.as_ref(), Some(if edit { &old } else { &new }));
            assert_eq!(rt.state.history.dirty(), edit);
            std::fs::remove_file(old).unwrap();
            std::fs::remove_file(new).unwrap();
        }
    }

    #[test]
    fn clicking_the_strip_switches_projects() {
        let mut s = State::new();
        s.project.name = "Original".into();
        s.new_tab();
        let mut rt = crate::cursor::window(s);
        crate::cursor::click_with(&mut rt, "project-tab-0", Default::default(), &mut 0.1);
        assert_eq!(rt.state.project.name, "Original");
    }
}
