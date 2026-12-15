//! Save As: the project's name and folder, whether it gets a folder of its own, and what
//! happens to its media.

use crate::app::State;
use crate::kit::{self, label};
use crate::theme::*;
use daw_core::gather::{self, MediaMode};
use rune_ui::{El, FileDialogOptions, Tx, row, text};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct SaveDialog {
    pub(crate) conflict: Option<(PathBuf, (std::time::SystemTime, u64))>,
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
        if let Err(e) = self.project_io.ready() {
            self.notice = Some(e);
            return;
        }
        let last = self.settings.save_as;
        let folder = match self.path.as_deref().and_then(Path::parent) {
            Some(dir) if last.subfolder && dir.file_name().is_some_and(|n| n.to_string_lossy() == self.project.name) => dir.parent().unwrap_or(dir).to_path_buf(),
            Some(dir) => dir.to_path_buf(),
            None => crate::dirs::projects(),
        };
        self.save_name = rune_ui::TextEdit::new(self.project.name.clone());
        self.save_dialog = Some(SaveDialog { conflict: None, folder, subfolder: last.subfolder, media: last.media });
        tx.focus("save-name", true);
    }

    pub fn confirm_save_dialog(&mut self) {
        self.submit_save(false);
    }

    fn submit_save(&mut self, replace: bool) {
        let Some(mut d) = self.save_dialog.take() else { return };
        let path = d.path(self.save_name.text.trim());
        match crate::media::destination_stamp(&path) {
            Ok(Some(stamp)) if !replace || d.conflict.as_ref() != Some(&(path.clone(), stamp)) => {
                d.conflict = Some((path, stamp));
                self.save_dialog = Some(d);
                return;
            }
            Err(e) => {
                self.notice = Some(e);
                self.save_dialog = Some(d);
                return;
            }
            _ => {}
        }
        if let Err(e) = self.begin_save(path, Some(&d)) {
            self.notice = Some(e);
            self.save_dialog = Some(d);
        }
    }

    /// Save as `name` in `folder`, bringing the media along as asked. Returns where it went.
    pub fn save_project_as(&mut self, folder: &Path, name: &str, subfolder: bool, media: MediaMode) -> Result<PathBuf, String> {
        let path = daw_session::destination(folder, name, subfolder)?;
        let g = self.save_with_media(&path, media)?;
        self.sync();
        self.saved_notice(&path, &g);
        Ok(path)
    }

    pub(crate) fn saved_notice(&mut self, path: &Path, g: &gather::Gathered) {
        let mut said = format!("Saved {}", crate::kit::shown(path));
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
    }
}

/// A folder's path with a Browse button that picks another, from `start`, giving it to `set`.
pub fn folder_box(key: &str, folder: &Path, title: &'static str, start: fn(&State) -> Option<PathBuf>, set: fn(&mut State, PathBuf)) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.1)).child(text(kit::shown(folder)).font(BODY).color(TEXT()).truncate()))
        .child(kit::text_button(key, "Browse…", None).on_press(move |s: &mut State, tx: &mut Tx| {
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
    let path = d.path(s.save_name.text.trim());
    let exists = d.conflict.as_ref().is_some_and(|(old, _)| *old == path);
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
        .children(exists.then(|| text("This project already exists. Replace it or choose another name.").font(SMALL).color(AMBER_TEXT())))
        .child(kit::dialog_actions([
            kit::cancel("save-cancel", close),
            kit::text_button("save-confirm", if exists { "Replace" } else { "Save" }, Some(CYAN())).on_press(move |s: &mut State| s.submit_save(exists)),
        ]));
    kit::scrim("save-scrim", card, close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submitting_a_name_twice_does_not_replace_a_project() {
        let mut s = State::new();
        let folder = daw_core::scratch::path("save-conflict");
        std::fs::create_dir_all(&folder).unwrap();
        let d = SaveDialog { folder, conflict: None, subfolder: false, media: MediaMode::Copy };
        let path = d.path("Demo");
        std::fs::write(&path, "original").unwrap();
        s.save_dialog = Some(d);
        s.save_name = rune_ui::TextEdit::new("Demo");
        s.confirm_save_dialog();
        s.confirm_save_dialog();
        assert_eq!(s.save_dialog.as_ref().unwrap().conflict.as_ref().unwrap().0, path);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn first_save_and_recordings_share_documents_until_the_project_has_a_path() {
        let mut rt = crate::cursor::window(State::new());
        rt.update(|s, tx| s.save_as(tx));
        rt.frame(0.1);
        let first = rt.state.save_dialog.as_ref().unwrap();
        assert!(first.folder.ends_with(Path::new("Documents").join("DAW")));
        assert_eq!(first.folder, rt.state.record_dir());
        crate::cursor::click_with(&mut rt, "save-cancel", Default::default(), &mut 0.2);
        assert!(rt.state.save_dialog.is_none());
        let dir = daw_core::scratch::path("save-project").join("Song");
        rt.update(|s, tx| {
            s.path = Some(dir.join("Song.daw"));
            s.project.name = "Song".into();
            s.settings.save_as.subfolder = true;
            s.save_as(tx);
        });
        assert_eq!(rt.state.record_dir(), dir.join("Audio"));
        assert_eq!(rt.state.save_dialog.as_ref().unwrap().folder, dir.parent().unwrap());
    }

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
