//! Save As: the project's name and folder, whether it gets a folder of its own, and what
//! happens to its media, as in Reaper.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::gather::{self, MediaMode};
use rune_ui::{El, FileDialogOptions, Tx, row, text};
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
        let mut said = format!("Saved {}", crate::kit::shown(&path));
        if g.copied > 0 {
            said += &format!(", copied {} file{}", g.copied, if g.copied == 1 { "" } else { "s" });
        }
        if g.moved > 0 {
            said += &format!(", moved {} file{}", g.moved, if g.moved == 1 { "" } else { "s" });
        }
        if g.samples_kept > 0 {
            said += " (instrument samples are copied, not moved, as a library may be shared)";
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

/// A folder's path with a Browse button that picks another, from `start`, giving it to `set`.
pub fn folder_box(key: &str, folder: &Path, title: &'static str, start: fn(&State) -> Option<PathBuf>, set: fn(&mut State, PathBuf)) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.1)).child(text(kit::shown(folder)).font(BODY).color(TEXT()).truncate()))
        .child(kit::text_button(key, "Browse…", None).on_press_tx(move |s: &mut State, tx: &mut Tx| {
            let options = FileDialogOptions { title: title.into(), directory: start(s), ..FileDialogOptions::default() };
            tx.open_folder(options, move |s: &mut State, r, _| {
                if let Some(dir) = s.chosen(r) {
                    set(s, dir);
                }
            });
        }))
}

fn close(s: &mut State) {
    s.save_dialog = None;
}

fn dialog(s: &mut State) -> Option<&mut SaveDialog> {
    s.save_dialog.as_mut()
}

pub fn view(s: &State, d: &SaveDialog) -> El {
    let path = d.path(&s.save_name.text);
    let exists = path.exists();
    let location = folder_box("save-browse", &d.folder, "Choose where to save", |s| s.save_dialog.as_ref().map(|d| d.folder.clone()), |s, dir| {
        if let Some(d) = dialog(s) {
            d.folder = dir;
        }
    });
    let name = kit::field::plain("save-name", &s.save_name, "Project name", |s: &mut State| &mut s.save_name)
        .on_submit(|s: &mut State, _| s.confirm_save_dialog());
    let media = d.media;
    let card = kit::dialog::<State>("save-dialog", "Save project as", 520.0, 20.0)
        .gap(12.0)
        .child(text("Save project as").font(TITLE).color(TEXT()))
        .child(label("Name"))
        .child(name)
        .child(label("Location"))
        .child(location)
        .child(kit::field::tick("save-subfolder", d.subfolder, false, "Create subdirectory for project", true, |s: &mut State| {
            if let Some(d) = dialog(s) {
                d.subfolder = !d.subfolder;
            }
        }))
        .child(label("Media"))
        .children(MediaMode::ALL.into_iter().map(|m| {
            kit::field::tick(&format!("save-media-{m:?}"), media == m, true, m.label(), true, move |s: &mut State| {
                if let Some(d) = dialog(s) {
                    d.media = m;
                }
            })
        }))
        .children((media == MediaMode::Move).then(|| text("Moving takes the files away from where they were, so other projects that use them won't find them.").font(SMALL).color(AMBER_TEXT()).wrap().max_w(480.0)))
        .child(text(format!("Saves to {}", crate::kit::shown(&path))).font(SMALL).color(DIM()).wrap().max_w(480.0))
        .children(exists.then(|| text("A project with this name is already there and will be replaced.").font(SMALL).color(AMBER_TEXT())))
        .child(kit::dialog_actions([
            kit::cancel("save-cancel", close),
            kit::text_button("save-confirm", if exists { "Replace" } else { "Save" }, Some(CYAN())).on_press(|s: &mut State| s.confirm_save_dialog()),
        ]));
    kit::scrim("save-scrim", card, close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_project_folder_moves_with_its_media_and_finds_what_moved_inside_it() {
        let root = daw_core::scratch::path("daw-save-move");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("kick.wav"), b"k").unwrap();
        let mut s = State::new();
        s.add_track();
        s.project.tracks[0].items.push(daw_core::Item::audio(root.join("kick.wav"), 0.0, 1.0));
        let saved = s.save_project_as(&root, "Night", true, MediaMode::Copy).unwrap();
        let dir = root.join("Night");
        assert_eq!(saved, dir.join("Night.daw"));
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains("path: Audio/kick.wav"), "copied in and named from the project's folder:\n{text}");

        drop(s);
        let rename = |from: &Path, to: &Path| {
            for _ in 0..100 {
                match std::fs::rename(from, to) {
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => std::thread::sleep(std::time::Duration::from_millis(20)),
                    r => return r.unwrap(),
                }
            }
            panic!("{} stayed open", from.display());
        };
        let moved = root.join("Moved");
        rename(&dir, &moved);
        std::fs::create_dir_all(moved.join("Drums")).unwrap();
        rename(&moved.join("Audio").join("kick.wav"), &moved.join("Drums").join("kick.wav"));
        let mut s = State::new();
        s.try_open(&moved.join("Night.daw")).unwrap();
        assert_eq!(s.project.media().collect::<Vec<_>>(), [moved.join("Drums").join("kick.wav").as_path()]);
        assert!(s.notice.as_deref().is_some_and(|n| n.contains("found 1 moved file")), "{:?}", s.notice);
        assert!(s.history.dirty(), "saving keeps where it was found");
        s.try_save(&moved.join("Night.daw")).unwrap();
        assert!(std::fs::read_to_string(moved.join("Night.daw")).unwrap().contains("path: Drums/kick.wav"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
