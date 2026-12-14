//! First-run offer and the same review dialog opened later from File or Preferences.
use crate::{app::State, kit::{self, text_button}, theme::*};
use daw_session::import_settings::{Choice, Kind, Source, SOURCES, Value};
use rune_ui::{El, FileDialogOptions, ScrollSpec, Tx, col, row, text};
use std::path::PathBuf;

#[derive(Default)]
pub struct ImportReport {
    pub folders: usize,
    pub projects: usize,
    pub audio: usize,
    pub shortcuts: usize,
    pub chains: daw_session::import_settings::ChainReport,
}

pub struct Dialog {
    pub source: &'static Source,
    pub path: Option<PathBuf>,
    pub choices: Vec<Choice>,
    error: Option<String>,
    first_launch: bool,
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
            Some(Ok(mut items)) => {
                items.retain(|c| match &c.value {
                    Value::Shortcut(_, key) => crate::keys::is_key(key),
                    _ => true,
                });
                let error = items.is_empty().then(|| "No compatible settings found. You can choose another reaper.ini.".into());
                (items, error)
            }
            Some(Err(e)) => (Vec::new(), Some(e)),
            None => (Vec::new(), Some("No settings detected. Browse for a portable installation’s reaper.ini.".into())),
        };
        Self { source, path, choices, error, first_launch: false }
    }

    pub(crate) fn first_launch() -> Option<Self> {
        Self::startup(&crate::dirs::settings()?, || Self::load(None))
    }

    // Decide before boot, which can create the profile while initializing audio.
    fn startup(settings: &std::path::Path, detect: impl FnOnce() -> Self) -> Option<Self> {
        if settings.try_exists().unwrap_or(true) { return None }
        let mut dialog = detect();
        dialog.path.as_ref()?;
        dialog.first_launch = true;
        Some(dialog)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl State {
    pub fn offer_settings_import(&mut self) {
        self.settings_import = Some(Dialog::load(None));
    }

    pub fn apply_import(&mut self, dialog: &Dialog) -> Result<ImportReport, String> {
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
        let has_chains = dialog.choices.iter().any(|c| c.selected && c.kind == Kind::FxChain);
        let chains = if has_chains {
            let ini = dialog.path.as_deref().ok_or("Missing REAPER settings path")?;
            let folder = super::fx_chain::folder().ok_or("No saved FX chain folder available")?;
            daw_session::import_settings::import_chains(ini, &dialog.choices, &folder)
        } else { Default::default() };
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
        let mut summary = String::new();
        if has_chains {
            summary = format!("Saved FX chains: {} added, {} unchanged, {} skipped. ", chains.added, chains.unchanged, chains.skipped.len());
            if let Some(reason) = chains.skipped.first() { summary.push_str(&format!("{reason}. ")); }
        }
        if !has_chains || folders + projects + audio + shortcuts > 0 {
            summary.push_str(&format!("Added {folders} plug-in folders and {projects} recent projects. Changed {audio} audio settings and {shortcuts} shortcuts."));
        }
        self.notice = Some(summary);
        self.save_settings();
        if folders > 0 {
            self.keep_imported_paths(&dialog.choices);
            self.plugin_folders_changed();
        }
        if reopen { self.restart_audio(); }
        if dialog.first_launch { self.open_audio_settings(); }
        Ok(ImportReport { folders, projects, audio, shortcuts, chains })
    }
}

fn dismiss(s: &mut State) {
    if s.settings_import.take().is_some_and(|d| d.first_launch) { s.open_audio_settings(); }
    // Record the first-run decision even if no other setting has changed.
    if crate::dirs::settings().is_some_and(|path| !path.exists()) {
        s.save_settings();
    }
}

fn browse(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions { title: "Choose settings file".into(), filters: vec![("REAPER settings".into(), vec!["ini".into()])], ..Default::default() };
    tx.open_file(options, |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            let mut dialog = Dialog::load(Some(path));
            dialog.first_launch = s.settings_import.as_ref().is_some_and(|d| d.first_launch);
            s.settings_import = Some(dialog);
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
    let title = if d.first_launch { format!("{} detected", d.source.name) }
        else { format!("Import settings from {}", d.source.name) };
    let selected = d.choices.iter().filter(|c| c.selected).count();
    let mut card = kit::dialog::<State>("import-settings-dialog", &title, 620.0, 20.0)
        .gap(12.0)
        .child(text(title).font(TITLE).color(TEXT()))
        .children(d.first_launch.then(|| text("Choose what to import now, or return later through File → Import settings.")
            .key("import-welcome").font(BODY).color(TEXT_2()).wrap().max_w(580.0)))
        .children(d.path.as_deref().map(|p| text(kit::shown(p)).font(SMALL).color(DIM()).wrap().max_w(580.0)))
        .children(d.error.as_ref().map(|e| text(e.clone()).font(BODY).color(AMBER_TEXT()).wrap().max_w(580.0)));
    if !d.choices.is_empty() {
        let mut list = col().key("import-settings-list").max_h(320.0).w_full().gap(5.0).scroll(ScrollSpec::default());
        for kind in [Kind::Audio, Kind::FxChain, Kind::Shortcut, Kind::Vst, Kind::Clap, Kind::Recent] {
            let count = d.choices.iter().filter(|c| c.kind == kind).count();
            if count == 0 { continue }
            let checked = d.choices.iter().filter(|c| c.kind == kind && c.selected).count();
            let key = match kind {
                Kind::Audio => "audio", Kind::FxChain => "chains", Kind::Shortcut => "keys",
                Kind::Vst => "vst", Kind::Clap => "clap", Kind::Recent => "recent",
            };
            let action = if checked == count { "Clear" } else { "Select all" };
            list = list.child(row().center_y().gap(8.0)
                .child(text(format!("{}  {checked}/{count}", kind.label())).font(BODY).color(TEXT()))
                .child(text_button(&format!("import-toggle-{key}"), action, None)
                    .label(format!("{action} • {}", kind.label()))
                    .on_press(move |s: &mut State| {
                        if let Some(d) = &mut s.settings_import {
                            for c in d.choices.iter_mut().filter(|c| c.kind == kind) { c.selected = checked != count; }
                        }
                    })));
            if kind == Kind::FxChain {
                list = list.child(text("Copies go in Load FX chain > REAPER. Existing files are kept.").font(SMALL).color(DIM()));
            }
            for (i, choice) in d.choices.iter().enumerate().filter(|(_, c)| c.kind == kind) {
                let path = match (kind, d.path.as_ref(), choice.path()) {
                    (Kind::FxChain, Some(ini), Some(file)) => kit::shown(file.strip_prefix(ini.with_file_name("FXChains")).unwrap_or(file)),
                    _ => label(s, choice),
                };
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
        card = card.child(text("Audio changes may restart the device. Shortcuts can replace existing bindings. Folders and recent projects are added to your lists.").font(BODY).color(DIM()).wrap().max_w(580.0))
            .child(row().gap(8.0).center_y()
                .child(text_button("import-select-all", "Select all", None).on_press(|s: &mut State| select(s, true)))
                .child(text_button("import-clear-all", "Clear all", None).on_press(|s: &mut State| select(s, false)))
                .child(text(format!("{selected} selected")).font(SMALL).color(DIM())))
            .child(kit::scroll_bar(list));
    }
    card = card.child(kit::dialog_actions([
        text_button("import-browse", "Browse…", None).on_press(browse),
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

    #[test]
    fn first_launch_offers_detected_reaper_once_and_does_not_change_settings_on_skip() {
        let root = daw_core::scratch::path("first-launch-import");
        std::fs::create_dir_all(&root).unwrap();
        let settings = root.join("settings.yaml");
        let ini = root.join("reaper.ini");
        let data = format!("[REAPER]\nvstpath64={}/Plug-ins\nclap_path={}/CLAP\n[recent]\nrecent01={}/test.rpp\n", root.display(), root.display(), root.display());
        std::fs::write(&ini, &data).unwrap();
        let load = || Dialog::load(Some(ini.clone()));
        let mut s = State::new();
        let before = s.settings.clone();
        s.settings_import = Dialog::startup(&settings, load);
        let d = s.settings_import.as_ref().unwrap();
        assert!(d.first_launch && d.choices.iter().all(|c| c.selected));
        assert!(d.choices.iter().any(|c| c.kind == Kind::Vst));
        let mut rt = crate::cursor::window(s);
        let mut clock = 1.0;
        crate::cursor::click_with(&mut rt, "import-toggle-vst", Default::default(), &mut clock);
        let choices = &rt.state.settings_import.as_ref().unwrap().choices;
        assert!(choices.iter().all(|c| c.selected == (c.kind != Kind::Vst)));
        crate::cursor::click_with(&mut rt, "import-dismiss", Default::default(), &mut clock);
        assert!(rt.state.settings_import.is_none());
        assert_eq!(rt.state.settings, before);
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), data);
        before.save(&settings).unwrap();
        assert!(Dialog::startup(&settings, || panic!("existing profiles skip detection")).is_none());
        assert!(!load().first_launch);
    }

    #[test]
    fn long_import_lists_have_a_draggable_bar_and_stationary_actions() {
        let ini = daw_core::scratch::path("many-settings.ini");
        let root = ini.parent().unwrap();
        let mut data = String::from("[recent]\n");
        for i in 1..=60 {
            data.push_str(&format!("recent{i:02}={}/song{i}.rpp\n", root.display()));
        }
        std::fs::write(&ini, data).unwrap();
        let mut s = State::new();
        s.settings_import = Some(Dialog::load(Some(ini)));
        let mut rt = crate::cursor::window(s);
        rt.frame(0.5);
        let before = crate::cursor::rect(&rt, "import-apply");
        let top = crate::cursor::rect(&rt, "import-choice-0")[1];
        let scrollbar = |rt: &rune_ui::Runtime<State>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("scroll-bar")
            && e.path.contains("import-settings-list-scroll-area")).expect("import scrollbar");
        assert_eq!(scrollbar(&rt).opacity, 0.0);
        let (x, y) = crate::cursor::middle(&rt, "import-settings-list");
        rt.pointer_move(x, y);
        rt.frame(0.6);
        rt.frame(0.9);
        assert_eq!(scrollbar(&rt).opacity, 1.0);
        let bar = scrollbar(&rt).rect;
        assert!(bar[2] > 0.0 && bar[3] > 100.0);
        let mut clock = 1.0;
        crate::cursor::drag_with(&mut rt, (bar[0]+bar[2]/2.0, bar[1]+12.0), (0.0, 120.0), Default::default(), &mut clock);
        assert!(crate::cursor::rect(&rt, "import-choice-0")[1] < top - 20.0);
        let scrolled = crate::cursor::rect(&rt, "import-choice-0")[1];
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, -80.0).at(x,y).ticks(Some(-2.0)).notch(true));
        for i in 1..=30 { rt.frame(clock + i as f64 / 60.0); }
        let wheeled = crate::cursor::rect(&rt, "import-choice-0")[1];
        assert!(wheeled < scrolled);
        rt.wheel_xy(x, y, 0.0, 36.0);
        for i in 31..=60 { rt.frame(clock + i as f64 / 60.0); }
        assert!(crate::cursor::rect(&rt, "import-choice-0")[1] > wheeled);
        assert_eq!(crate::cursor::rect(&rt, "import-apply"), before);
    }

    #[test]
    fn no_detected_reaper_skips_startup_and_unreadable_ini_offers_browse() {
        let settings = daw_core::scratch::path("unused-settings.yaml");
        let missing = || Dialog::load(Some(settings.with_extension("ini")));
        assert!(Dialog::startup(&settings, || Dialog { path: None, ..missing() }).is_none());
        let d = Dialog::startup(&settings, missing).unwrap();
        assert!(d.choices.is_empty() && d.error().is_some());
    }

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
        let r = s.apply_import(&dialog).unwrap();
        assert_eq!((r.folders, r.projects, r.audio, r.shortcuts), (0, 0, 2, 0));
        assert_eq!(s.settings.input_ports["ASIO/Test"].names, ["Mic"]);
        assert_eq!(s.settings.audio, original);
        let r = s.apply_import(&dialog).unwrap();
        assert_eq!((r.folders, r.projects, r.audio, r.shortcuts), (0, 0, 0, 0));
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
        assert_eq!(s.apply_import(&dialog).unwrap().shortcuts, 2);
        assert_eq!(crate::keys::bound(&s.settings, "undo"), ["mod+z", "mod+s", "mod+shift+u"]);
        assert!(crate::keys::bound(&s.settings, "save").is_empty());
        assert_eq!(s.apply_import(&dialog).unwrap().shortcuts, 0);
        std::fs::remove_file(dir.join("reaper-kb.ini")).unwrap();
        std::fs::remove_file(dir.join("reaper.ini")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn saved_chains_toggle_as_a_group_and_only_load_on_request() {
        let root = daw_core::scratch::path("saved-chain-import");
        let ini = root.join("reaper.ini");
        let src = root.join("FXChains").join("Import test");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(&ini, "").unwrap();
        let file = "Vocal.RfxChain";
        let chain = r#"BYPASS 1 0 0
<VST "VST3: Pro-Q 4 (FabFilter)" "Pro-Q 4.vst3" 0 "" 0{72C4DB717A4D459AB97E51745D84B39D} ""
AAAAAO5e7f4CAAAAAQAAAAAAAAACAAAAAAAAAAIAAAABAAAAAAAAAAIAAAAAAAAAFQAAAAEAAAAAABAABQAAAAEAAABiYW5kcwAAAAAAAAAA
>
WET 0.5 0
WAK 0 0
BYPASS 0 0 0
<JS "Guitar/tremolo" "tremolo"
4 - 0.5
>
WAK 0 0
"#;
        std::fs::write(src.join(file), chain).unwrap();
        let mut s = State::new();
        let before = s.project.clone();
        s.settings_import = Some(Dialog::load(Some(ini)));
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.0;
        for selected in [true, false] {
            assert_eq!(rt.state.settings_import.as_ref().unwrap().choices[0].selected, selected);
            crate::cursor::click_with(&mut rt, "import-toggle-chains", Default::default(), &mut clock);
        }
        crate::cursor::click_with(&mut rt, "import-apply", Default::default(), &mut clock);
        let s = &mut rt.state;
        assert_eq!(s.project, before);
        let saved = crate::views::fx_chain::folder().unwrap().join("REAPER/Import test").join(file);
        assert_eq!(s.load_fx_chain(None, &saved).unwrap(), 2);
        let fx = &s.project.master.fx;
        assert_eq!(fx[0].name, "Pro-Q 4");
        assert!(fx[0].bypass && !fx[1].bypass);
        assert_eq!(fx[0].wet, 0.5);
        assert_eq!(fx[0].plugin.as_ref().unwrap().state["processor"].as_bytes(), b"bands");
        assert_eq!(fx[1].plugin.as_ref().unwrap().id, "Guitar/tremolo");
        s.undo();
        assert_eq!(s.project, before);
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
            assert!(s.plugin_scan_again.is_some(), "refresh once the existing scan completes");
        });
        let _ = std::fs::remove_file(file);
    }
}
