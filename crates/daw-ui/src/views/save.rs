//! Save As: the project's name and folder, whether it gets a folder of its own, and what
//! happens to its media, as in Reaper.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::gather::{self, MediaMode};
use rune_ui::{El, FileDialogOptions, Tx, col, el, row, text, text_input};
use std::path::{Path, PathBuf};

pub struct SaveDialog {
    pub folder: PathBuf,
    pub subfolder: bool,
    pub media: MediaMode,
}

impl SaveDialog {
    pub fn path(&self, name: &str) -> PathBuf {
        gather::project_path(&self.folder, name, self.subfolder)
    }
}

impl State {
    /// Open Save As, starting from where the project is and the choices made last time.
    pub fn open_save_dialog(&mut self, tx: &mut Tx) {
        let last = self.settings.save_as;
        let folder = match self.path.as_deref().and_then(Path::parent) {
            Some(dir) if last.subfolder && dir.file_name().is_some_and(|n| n.to_string_lossy() == self.project.name) => dir.parent().unwrap_or(dir).to_path_buf(),
            Some(dir) => dir.to_path_buf(),
            None => crate::views::browser::documents().or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(".")),
        };
        self.save_name = rune_ui::TextEdit::new(self.project.name.clone());
        self.save_dialog = Some(SaveDialog { folder, subfolder: last.subfolder, media: last.media });
        tx.focus("save-name", true);
    }

    pub fn confirm_save_dialog(&mut self) {
        let Some(d) = self.save_dialog.take() else { return };
        let name = self.save_name.text.trim().to_string();
        if let Err(e) = self.save_project_as(&d.folder, &name, d.subfolder, d.media) {
            self.notice = Some(e);
            self.save_dialog = Some(d);
            return;
        }
        self.settings.save_as = daw_core::settings::SaveAsSettings { subfolder: d.subfolder, media: d.media };
        self.save_settings();
    }

    /// Save as `name` in `folder`, bringing the media along as asked. Returns where it went.
    pub fn save_project_as(&mut self, folder: &Path, name: &str, subfolder: bool, media: MediaMode) -> Result<PathBuf, String> {
        if name.trim().is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
            return Err("Give the project a name without / \\ : * ? \" < > |".into());
        }
        let path = gather::project_path(folder, name, subfolder);
        let dir = path.parent().unwrap_or(folder).to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
        let g = gather::gather(&mut self.project, &dir, media);
        self.try_save(&path)?;
        self.sync();
        let mut said = format!("Saved {}", path.display());
        if g.copied > 0 {
            said += &format!(", copied {} file{}", g.copied, if g.copied == 1 { "" } else { "s" });
        }
        if g.moved > 0 {
            said += &format!(", moved {} file{}", g.moved, if g.moved == 1 { "" } else { "s" });
        }
        if !g.missing.is_empty() {
            said += &format!(". {} file{} missing", g.missing.len(), if g.missing.len() == 1 { " is" } else { "s are" });
        }
        if let Some((p, why)) = g.failed.first() {
            said += &format!(". {}: {why}", p.display());
        }
        self.notice = Some(said);
        Ok(path)
    }
}

fn tick(key: &str, on: bool, round: bool, name: &str, press: impl Fn(&mut State) + 'static) -> El {
    let mark = el().size(16.0, 16.0).radius(if round { 8.0 } else { 4.0 }).border(1.5, if on { CYAN() } else { fg(0.3) }).center().children(on.then(|| el().size(8.0, 8.0).radius(if round { 4.0 } else { 2.0 }).fill(CYAN())));
    row()
        .key(key)
        .gap(10.0)
        .py(3.0)
        .center_y()
        .role(if round { "radio" } else { "checkbox" })
        .label(name.to_string())
        .on_press(move |s: &mut State| press(s))
        .child(mark)
        .child(text(name.to_string()).font(BODY).color(TEXT()))
}

fn dialog(s: &mut State) -> Option<&mut SaveDialog> {
    s.save_dialog.as_mut()
}

pub fn view(s: &State, d: &SaveDialog) -> El {
    let path = d.path(&s.save_name.text);
    let exists = path.exists();
    let folder = d.folder.display().to_string();
    let location = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.1)).child(text(folder).font(BODY).color(TEXT()).truncate()))
        .child(kit::text_button("save-browse", "Browse…", None).on_press_tx(|s: &mut State, tx: &mut Tx| {
            let start = s.save_dialog.as_ref().map(|d| d.folder.clone());
            let options = FileDialogOptions { title: "Choose where to save".into(), directory: start, ..FileDialogOptions::default() };
            tx.open_folder(options, |s: &mut State, r, _| {
                if let (Some(dir), Some(d)) = (s.chosen(r), s.save_dialog.as_mut()) {
                    d.folder = dir;
                }
            });
        }));
    let name = text_input(&s.save_name, BODY)
        .key("save-name")
        .single_line()
        .w_full()
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .fill(WELL())
        .border(1.0, fg(0.12))
        .color(TEXT())
        .label("Project name")
        .on_edit(|s: &mut State| &mut s.save_name)
        .on_submit(|s: &mut State, _| s.confirm_save_dialog());
    let media = d.media;
    let card = col()
        .key("save-dialog")
        .w(520.0)
        .padding(20.0)
        .gap(12.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Save project as")
        .on_press(|_: &mut State| {})
        .child(text("Save project as").font(TITLE).color(TEXT()))
        .child(label("Name"))
        .child(name)
        .child(label("Location"))
        .child(location)
        .child(tick("save-subfolder", d.subfolder, false, "Create subdirectory for project", |s| {
            if let Some(d) = dialog(s) {
                d.subfolder = !d.subfolder;
            }
        }))
        .child(label("Media"))
        .children(MediaMode::ALL.into_iter().map(|m| {
            tick(&format!("save-media-{m:?}"), media == m, true, m.label(), move |s| {
                if let Some(d) = dialog(s) {
                    d.media = m;
                }
            })
        }))
        .children((media == MediaMode::Move).then(|| text("Moving takes the files away from where they were, so other projects that use them won't find them.").font(SMALL).color(AMBER_TEXT()).wrap().max_w(480.0)))
        .child(text(format!("Saves to {}", path.display())).font(SMALL).color(DIM()).wrap().max_w(480.0))
        .children(exists.then(|| text("A project with this name is already there and will be replaced.").font(SMALL).color(AMBER_TEXT())))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_end()
                .child(kit::text_button("save-cancel", "Cancel", None).on_press(|s: &mut State| s.save_dialog = None))
                .child(kit::text_button("save-confirm", if exists { "Replace" } else { "Save" }, Some(CYAN())).on_press(|s: &mut State| s.confirm_save_dialog())),
        );
    el().key("save-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.save_dialog = None).child(card)
}
