//! First-run offer and the same review dialog opened later from File or Preferences.
use crate::{app::State, kit::{self, text_button}, theme::*};
use daw_session::import_settings::{Choice, Kind, Source, SOURCES, Value};
use rune_ui::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};
use std::path::PathBuf;

pub struct Dialog {
    pub source: &'static Source,
    pub path: Option<PathBuf>,
    pub choices: Vec<Choice>,
    error: Option<String>,
}

pub fn label(s: &State, c: &Choice) -> String {
    match &c.value {
        Value::Path(p) => kit::shown(p),
        Value::Audio(a) => a.label(),
        Value::Shortcut(id, key) => {
            let conflicts = crate::keys::conflicts(&s.settings, id, key);
            let mut text = format!("{} → {}", key.replace("mod+", if cfg!(target_os = "macos") { "Cmd+" } else { "Ctrl+" }), id.replace('-', " "));
            if !conflicts.is_empty() { text.push_str(&format!(" • replaces {}", conflicts.join(", "))); }
            text
        }
    }
}

impl Dialog {
    pub fn load(path: Option<PathBuf>) -> Self {
        let (source, path) = match path {
            Some(p) => (&SOURCES[0], Some(p)),
            None => SOURCES.iter().find_map(|s| (s.detect)().map(|p| (s, Some(p)))).unwrap_or((&SOURCES[0], None)),
        };
        let (choices, error) = match path.as_deref().map(source.read) {
            Some(Ok(items)) if !items.is_empty() => (items.into_iter().filter(|c| match &c.value {
                Value::Shortcut(_, key) => crate::keys::is_key(key),
                _ => true,
            }).collect(), None),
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

    pub fn apply_import(&mut self, dialog: &Dialog) -> Result<(usize, usize, usize, usize), String> {
        let mut audio = 0;
        let mut shortcuts = 0;
        let mut draft = self.settings.clone();
        for item in dialog.choices.iter().filter(|c| c.selected) {
            if let Value::Shortcut(id, key) = &item.value {
                let before = crate::keys::bound(&draft, id).len();
                let moved = crate::keys::import_key(&mut draft, id, key);
                shortcuts += usize::from(!moved.is_empty() || crate::keys::bound(&draft, id).len() != before);
            }
            if let Value::Audio(a) = &item.value {
                if self.is_recording() || self.playing {
                    return Err("Stop playback and recording before importing audio settings.".into());
                }
                audio += usize::from(a.apply(&mut draft, daw_engine::imported_devices)?);
            }
        }
        let reopen = draft.audio != self.settings.audio || draft.input_ports != self.settings.input_ports || draft.output_ports != self.settings.output_ports;
        self.settings = draft;
        let (mut folders, mut projects) = (0, 0);
        for choice in &dialog.choices {
            if choice.apply(&mut self.settings) {
                match choice.kind {
                    Kind::Recent => projects += 1,
                    _ => folders += 1,
                }
            }
        }
        self.notice = Some(format!("Added {folders} plug-in folders and {projects} recent projects. Changed {audio} audio settings and {shortcuts} shortcuts."));
        self.save_settings();
        if folders > 0 {
            self.plugin_folders_changed();
        }
        if reopen { self.restart_audio(); }
        Ok((folders, projects, audio, shortcuts))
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

pub fn view(s: &State, d: &Dialog) -> El {
    let title = format!("Import settings from {}", d.source.name);
    let selected = d.choices.iter().filter(|c| c.selected).count();
    let mut card = kit::dialog::<State>("import-settings-dialog", &title, 620.0, 20.0)
        .gap(12.0)
        .child(text(title).font(TITLE).color(TEXT()))
        .children(d.path.as_deref().map(|p| text(kit::shown(p)).font(SMALL).color(DIM()).wrap().max_w(580.0)))
        .children(d.error.as_ref().map(|e| text(e.clone()).font(BODY).color(AMBER_TEXT()).wrap().max_w(580.0)));
    if !d.choices.is_empty() {
        let mut list = col().key("import-settings-list").max_h(320.0).w_full().gap(5.0).scroll(ScrollSpec::default());
        for kind in [Kind::Audio, Kind::Shortcut, Kind::Vst, Kind::Clap, Kind::Recent] {
            let count = d.choices.iter().filter(|c| c.kind == kind).count();
            if count == 0 { continue }
            list = list.child(text(format!("{} ({count})", kind.label())).font(BODY).color(TEXT()));
            for (i, choice) in d.choices.iter().enumerate().filter(|(_, c)| c.kind == kind) {
                let path = label(s, choice);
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
        card = card.child(text("Selected audio settings replace current values and may restart audio. Folders and recent projects are added to existing lists.").font(BODY).color(DIM()).wrap().max_w(580.0))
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
            if let Some(mut dialog) = s.settings_import.take() && let Err(e) = s.apply_import(&dialog) {
                dialog.error = Some(e);
                s.settings_import = Some(dialog);
            }
        }).disabled(selected == 0).opacity(if selected == 0 { 0.4 } else { 1.0 }),
    ]));
    kit::scrim("import-settings-scrim", card, dismiss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn audio_choices_are_selective_and_blocked_during_playback() {
        let file = daw_core::scratch::path("reaper.ini");
        std::fs::write(&file, "[audioconfig]\nmode=3\nasio_driver_name=Test\nasio_input0=0\nasio_input1=3\n[alias_in_Test]\nmap_size=1\nname0=Mic").unwrap();
        let mut dialog = Dialog::load(Some(file));
        assert_eq!(dialog.choices.len(), 3);
        assert!(dialog.choices.iter().all(|c| c.kind == Kind::Audio && c.selected));
        dialog.choices[0].selected = false;
        let mut s = State::new();
        let original = s.settings.audio.clone();
        s.playing = true;
        assert!(s.apply_import(&dialog).is_err());
        assert!(s.settings.input_ports.is_empty());
        s.playing = false;
        assert_eq!(s.apply_import(&dialog).unwrap(), (0, 0, 2, 0));
        assert_eq!(s.settings.input_ports["ASIO/Test"].names, ["Mic"]);
        assert_eq!(s.settings.audio, original);
        assert_eq!(s.apply_import(&dialog).unwrap(), (0, 0, 0, 0));
    }

    #[test]
    fn shortcuts_preview_conflicts_and_preserve_alternate_keys() {
        let dir = daw_core::scratch::path("key-import");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("reaper.ini");
        std::fs::write(&file, "").unwrap();
        std::fs::write(file.with_file_name("reaper-kb.ini"), "KEY 9 83 40029 0 # Ctrl+S\nKEY 13 85 40029 0\nKEY 1 89 40029 32060\nKEY 9 65 _script 0\nKEY 1 82 0 0").unwrap();
        let dialog = Dialog::load(Some(file));
        let mut s = State::new();
        assert_eq!(dialog.choices.len(), 2);
        assert!(dialog.choices.iter().any(|c| label(&s, c).contains("replaces save")));
        assert_eq!(s.apply_import(&dialog).unwrap().3, 2);
        assert_eq!(crate::keys::bound(&s.settings, "undo"), ["mod+z", "mod+s", "mod+shift+u"]);
        assert!(crate::keys::bound(&s.settings, "save").is_empty());
        assert_eq!(s.apply_import(&dialog).unwrap().3, 0);
        std::fs::remove_file(dir.join("reaper-kb.ini")).unwrap();
        std::fs::remove_file(dir.join("reaper.ini")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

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
