//! Only the active project owns the audio engine. Inactive tabs hold the document and
//! editor state by value, with no second device, callback, or idle plugin instances.
use crate::{app::State, kit, theme::*, views, media::ItemRef};
use daw_core::{History, Project, TrackId};
use rune_ui::{CloseResponse, El, Tx, row, text};
use std::{mem, path::PathBuf};

#[derive(Default)]
pub(crate) struct Tabs {
    // The active document occupies the gap at 'current'.
    parked: Vec<Document>,
    current: usize,
    pub confirm: bool,
    quit: bool,
    after_save: bool,
    pub scroll: Option<f32>,
}

impl Tabs {
    pub fn count(&self) -> usize { self.parked.len() + 1 }
}

macro_rules! document {
    ($($field:ident: $ty:ty),* $(,)?) => {
        struct Document {
            project: Project,
            path: Option<PathBuf>,
            rows_y: f32,
            autosave: crate::autosave::TabSave,
            rate: f32,
            $($field: $ty,)*
        }

        impl Document {
            fn park(s: &mut State) -> Self {
                s.capture_plugins();
                Self {
                    autosave: s.park_autosave(),
                    project: mem::take(&mut s.project),
                    path: s.path.take(),
                    rows_y: s.lives.rows_y.get(),
                    rate: s.play_rate,
                    $($field: mem::take(&mut s.$field),)*
                }
            }

            fn resume(self, s: &mut State) {
                let interactive = s.waker.is_some();
                s.install_project(self.project, self.path, interactive);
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

    /// Revisit an open native document instead of creating two writers for one file.
    pub(crate) fn activate_path(&mut self, path: &std::path::Path) -> bool {
        let matches = |p: &PathBuf| daw_core::settings::same_file(p, path);
        if self.path.as_ref().is_some_and(matches) { return true; }
        let Some(i) = self.tabs.parked.iter().position(|d| d.path.as_ref().is_some_and(matches)) else { return false; };
        self.switch_tab(i + usize::from(i >= self.tabs.current));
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
        let n = self.tabs.parked.len() + 1;
        self.switch_tab((self.tabs.current + if back { n - 1 } else { 1 }) % n);
    }

    pub(crate) fn request_tab_close(&mut self) {
        self.tabs.quit = false;
        if !self.tab_ready() { return; }
        if self.history.dirty() {
            self.tabs.confirm = true;
        } else {
            self.close_current();
        }
    }

    fn close_current(&mut self) {
        self.tabs.confirm = false;
        if !self.tab_ready() { return; }
        if self.tabs.parked.is_empty() {
            self.new_project();
        } else {
            self.tabs.current = self.tabs.current.min(self.tabs.parked.len() - 1);
            self.tabs.parked.remove(self.tabs.current).resume(self);
        }
    }

    fn finish_close(&mut self, tx: &mut Tx) {
        let quit = mem::take(&mut self.tabs.quit);
        self.close_current();
        if quit && self.request_exit() == CloseResponse::Close {
            tx.quit();
        }
    }

    pub(crate) fn finish_tab_save(&mut self, tx: &mut Tx) {
        if self.tabs.after_save && self.save_dialog.is_none() && self.project_io.ready().is_ok() {
            self.tabs.after_save = false;
            if !self.history.dirty() {
                self.finish_close(tx);
            }
        }
    }

    pub(crate) fn request_exit(&mut self) -> CloseResponse {
        if self.is_recording() {
            self.notice = Some("Stop recording before closing DAW.".into());
            return CloseResponse::Defer;
        }
        if self.history.dirty() {
            self.request_tab_close();
            self.tabs.quit = true;
            return CloseResponse::Defer;
        }
        if let Some(i) = self.tabs.parked.iter().position(|d| d.history.dirty()) {
            self.switch_tab(i + usize::from(i >= self.tabs.current));
            self.notice = Some("Save or close this project before quitting.".into());
            return CloseResponse::Defer;
        }
        self.autosave.replaced();
        for d in &mut self.tabs.parked { d.autosave.clear(); }
        CloseResponse::Close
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
            .fill(if active { CYAN().alpha(0.14) } else { fg(0.035) })
            .child(text(label).key(format!("project-tab-{i}")).font(NAME).color(if active { CYAN() } else { TEXT_2() })
                .px(6.).py(2.).max_w(220.).truncate().cursor(rune_ui::Cursor::Pointer)
                .on_press(move |s: &mut State| s.switch_tab(i)))
            .children(active.then(|| kit::ghost_button("close-project-tab", kit::icon::CLOSE, 22., "Close project tab")
                .on_press(|s: &mut State| s.request_tab_close())))
    });
    Some(row().w_full().gap(6.).px(10.).py(3.).center_y()
        .child(kit::scroll_bar_x(row().key("project-tabs").gap(5.).min_w(0.).shrink().scroll_x().children(tabs)))
        .child(kit::text_button("new-project-tab", "+", None).size(24., 24.).px(0.).radius(6.).help("New project tab").on_press(|s: &mut State| s.new_tab())))
}

pub fn confirmation(s: &State) -> El {
    let card = kit::dialog::<State>("tab-confirm", "Unsaved changes", 440., 18.).gap(16.)
        .child(text(format!("Save changes to {} before closing?", s.project.name)).font(NAME).color(TEXT()).wrap())
        .child(row().gap(8.)
            .child(kit::text_button("tab-cancel", "Cancel", None).on_press(|s: &mut State| s.tabs.confirm = false))
            .child(kit::text_button("tab-discard", "Discard and close", Some(REC())).on_press(|s: &mut State, tx: &mut Tx| s.finish_close(tx)))
            .child(kit::text_button("tab-save", "Save", Some(CYAN())).on_press(|s: &mut State, tx: &mut Tx| {
                s.tabs.confirm = false;
                s.tabs.after_save = true;
                s.save(tx);
            })));
    kit::scrim("tab-confirm-layer", card, |s: &mut State| s.tabs.confirm = false)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(s.tabs.confirm);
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
    fn clicking_the_strip_switches_projects() {
        let mut s = State::new();
        s.project.name = "Original".into();
        s.new_tab();
        let mut rt = crate::cursor::window(s);
        crate::cursor::click_with(&mut rt, "project-tab-0", Default::default(), &mut 0.1);
        assert_eq!(rt.state.project.name, "Original");
    }
}
