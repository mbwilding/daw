//! First-run offer and the same review dialog opened later from File or Preferences.
use crate::{app::State, kit::{self, text_button}, theme::*};
use daw_session::import_settings::{Choice, Kind, Source, SOURCES};
use rune_ui::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};
use std::path::PathBuf;

pub struct Dialog {
    pub source: &'static Source,
    pub path: Option<PathBuf>,
    pub choices: Vec<Choice>,
    error: Option<String>,
}

impl Dialog {
    pub fn load(path: Option<PathBuf>) -> Self {
        let (source, path) = match path {
            Some(p) => (&SOURCES[0], Some(p)),
            None => SOURCES.iter().find_map(|s| (s.detect)().map(|p| (s, Some(p)))).unwrap_or((&SOURCES[0], None)),
        };
        let (choices, error) = match path.as_deref().map(source.read) {
            Some(Ok(items)) if !items.is_empty() => (items, None),
            Some(Ok(_)) => (Vec::new(), Some("No compatible settings found in this file.".into())),
            Some(Err(e)) => (Vec::new(), Some(e)),
            None => (Vec::new(), Some("No settings detected. Browse for a portable installation’s reaper.ini.".into())),
        };
        Self { source, path, choices, error }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl State {
    pub fn offer_settings_import(&mut self, first_run: bool) {
        let dialog = Dialog::load(None);
        if !first_run || !dialog.choices.is_empty() {
            self.settings_import = Some(dialog);
        }
    }

    pub fn apply_import(&mut self, dialog: &Dialog) -> (usize, usize) {
        let (mut folders, mut projects) = (0, 0);
        for choice in &dialog.choices {
            if choice.apply(&mut self.settings) {
                match choice.kind {
                    Kind::Recent => projects += 1,
                    _ => folders += 1,
                }
            }
        }
        self.notice = Some(format!("Added {folders} plug-in folders and {projects} recent projects."));
        self.save_settings();
        if folders > 0 {
            self.plugin_folders_changed();
        }
        (folders, projects)
    }
}

fn dismiss(s: &mut State) {
    s.settings_import = None;
    // Record the first-run decision even if no other setting has changed.
    if crate::dirs::settings().is_some_and(|path| !path.exists()) {
        s.save_settings();
    }
}

fn browse(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions { title: "Choose settings file".into(), filters: vec![("REAPER settings".into(), vec!["ini".into()])], ..Default::default() };
    tx.open_file(options, |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            s.settings_import = Some(Dialog::load(Some(path)));
        }
    });
}

fn select(s: &mut State, selected: bool) {
    if let Some(d) = &mut s.settings_import {
        for option in &mut d.choices {
            option.selected = selected;
        }
    }
}

pub fn view(d: &Dialog) -> El {
    let title = format!("Import settings from {}", d.source.name);
    let selected = d.choices.iter().filter(|c| c.selected).count();
    let mut card = kit::dialog::<State>("import-settings-dialog", &title, 620.0, 20.0)
        .gap(12.0)
        .child(text(title).font(TITLE).color(TEXT()))
        .children(d.path.as_deref().map(|p| text(kit::shown(p)).font(SMALL).color(DIM()).wrap().max_w(580.0)))
        .children(d.error.as_ref().map(|e| text(e.clone()).font(BODY).color(AMBER_TEXT()).wrap().max_w(580.0)));
    if !d.choices.is_empty() {
        let mut list = col().key("import-settings-list").max_h(320.0).w_full().gap(5.0).scroll(ScrollSpec::default());
        for kind in [Kind::Vst, Kind::Clap, Kind::Recent] {
            let count = d.choices.iter().filter(|c| c.kind == kind).count();
            if count == 0 { continue }
            list = list.child(text(format!("{} ({count})", kind.label())).font(BODY).color(TEXT()));
            for (i, choice) in d.choices.iter().enumerate().filter(|(_, c)| c.kind == kind) {
                let path = kit::shown(&choice.path);
                let key = format!("import-choice-{i}");
                list = list.child(kit::field::tick_face(&key, choice.selected, false, "", true)
                    .label(path.clone()).child(text(path).font(SMALL).color(TEXT_2()).wrap().max_w(530.0))
                    .on_press(move |s: &mut State| {
                        if let Some(choice) = s.settings_import.as_mut().and_then(|d| d.choices.get_mut(i)) {
                            choice.selected = !choice.selected;
                        }
                    }));
            }
        }
        card = card.child(text("Existing settings stay in place. New plug-in folders are scanned in the background. Recent projects are appended up to your limit.").font(BODY).color(DIM()).wrap().max_w(580.0))
            .child(row().gap(8.0).center_y()
                .child(text_button("import-select-all", "Select all", None).on_press(|s: &mut State| select(s, true)))
                .child(text_button("import-clear-all", "Clear all", None).on_press(|s: &mut State| select(s, false)))
                .child(text(format!("{selected} selected")).font(SMALL).color(DIM())))
            .child(list);
    }
    card = card.child(kit::dialog_actions([
        text_button("import-browse", "Browse…", None).on_press_tx(browse),
        text_button("import-dismiss", "Not now", None).on_press(dismiss),
        text_button("import-apply", "Import selected", Some(CYAN())).on_press(|s: &mut State| {
            if let Some(dialog) = s.settings_import.take() {
                s.apply_import(&dialog);
            }
        }).disabled(selected == 0).opacity(if selected == 0 { 0.4 } else { 1.0 }),
    ]));
    kit::scrim("import-settings-scrim", card, dismiss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_starts_checked_and_only_selected_entries_are_added() {
        let file = daw_core::scratch::path("reaper.ini");
        let root = file.parent().unwrap();
        std::fs::write(&file, format!("[reaper]\nvstpath64={}/VST\nclap_path_win64={}/CLAP\n[recent]\nrecent01={}/new.rpp\n", root.display(), root.display(), root.display())).unwrap();
        let mut s = State::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        s.plugin_scan = Some(rx);
        s.settings_import = Some(Dialog::load(Some(file.clone())));
        let mut rt = crate::cursor::window(s);
        for (step, key) in ["import-clear-all", "import-select-all", "import-choice-0", "import-apply"].iter().enumerate() {
            rt.update(|s, _| {
                let choices = &s.settings_import.as_ref().unwrap().choices;
                assert_eq!(choices.iter().filter(|c| c.selected).count(), [3, 0, 3, 2][step]);
                assert!(s.settings.recent.is_empty());
                assert_eq!(s.settings.plugin_folders, Default::default());
            });
            let (x, y) = crate::cursor::middle(&rt, key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame((step + 1) as f64);
        }
        rt.update(|s, _| {
            assert!(s.settings_import.is_none());
            assert!(s.settings.plugin_folders.vst.is_empty());
            assert_eq!(s.settings.plugin_folders.clap, [root.join("CLAP")]);
            assert_eq!(s.settings.recent, [root.join("new.rpp")]);
            assert!(s.plugin_scan_again, "refresh once the existing scan completes");
        });
        let _ = std::fs::remove_file(file);
    }
}
