//! REAPER's File > Project notes, and track notes as SWS keeps them: free text saved with the
//! project or the track, shared with everyone in a session.

use crate::app::State;
use crate::kit;
use crate::theme::*;
use daw_core::{Edit, TrackId};
use rune_ui::{El, TextEdit, text};

/// The notes window: the track's notes, or the project's with no track.
#[derive(Clone, Debug)]
pub struct NotesEditor {
    pub track: Option<TrackId>,
    pub edit: TextEdit,
}

impl State {
    /// The project's notes, or a track's.
    pub fn notes_of(&self, track: Option<TrackId>) -> Option<&str> {
        match track {
            Some(id) => self.project.track(id).map(|t| t.notes.as_str()),
            None => Some(self.project.notes.as_str()),
        }
    }

    pub fn open_notes(&mut self, track: Option<TrackId>) {
        let Some(text) = self.notes_of(track) else { return };
        self.notes_editor = Some(NotesEditor { track, edit: TextEdit::new(text) });
    }

    /// Keep the notes written in the window, as one undo step.
    pub fn confirm_notes(&mut self) {
        let Some(d) = self.notes_editor.take() else { return };
        self.set_notes(d.track, d.edit.text.clone());
    }

    pub fn set_notes(&mut self, track: Option<TrackId>, notes: String) {
        if self.notes_of(track).is_none_or(|n| n == notes) {
            return;
        }
        match track {
            Some(id) => self.edit("Track notes", Edit::TrackNotes { id, notes }),
            None => self.edit("Project notes", Edit::ProjectNotes { notes }),
        }
    }
}

pub fn view(s: &State, d: &NotesEditor) -> El {
    let close = |s: &mut State| s.notes_editor = None;
    let k = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: WELL(), fg: TEXT(), accent: CYAN() });
    let title = match d.track.and_then(|id| s.project.track(id)) {
        Some(t) => format!("Track notes: {}", t.name),
        None => "Project notes".to_string(),
    };
    let editor = rune_kit::CodeEditor::new(&d.edit)
        .style(super::code::STYLE)
        .plain()
        .rows(18)
        .highlight_active_line(false)
        .highlight_matching_brackets(false)
        .auto_indent(false)
        .label(&title)
        .on_edit(|s: &mut State| match s.notes_editor.as_mut() {
            Some(d) => &mut d.edit,
            None => &mut s.spare_edit,
        })
        .build(&k);
    let card = kit::dialog::<State>("notes-dialog", &title, 560.0, 20.0)
        .gap(10.0)
        .child(text(title.clone()).font(TITLE).color(TEXT()))
        .child(rune_ui::el().key("notes-text").w_full().radius(8.0).fill(WELL()).border(1.0, fg(0.12)).child(editor))
        .child(kit::dialog_actions([kit::cancel("notes-cancel", close), kit::text_button("notes-confirm", "OK", Some(CYAN())).on_press(|s: &mut State| s.confirm_notes())]));
    kit::scrim("notes-scrim", card, close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    #[test]
    fn project_and_track_notes_are_written_in_their_window_and_undo_in_one_step() {
        let mut s = State::new();
        s.add_track();
        let id = s.selected.unwrap();
        run(&mut s, Cmd::parse("project-notes").unwrap());
        s.notes_editor.as_mut().unwrap().edit = TextEdit::new("Mix at -14 LUFS\nCheck the bridge");
        s.confirm_notes();
        assert_eq!(s.project.notes, "Mix at -14 LUFS\nCheck the bridge");
        run(&mut s, Cmd::parse("track-notes").unwrap());
        assert_eq!(s.notes_editor.as_ref().unwrap().track, Some(id));
        s.notes_editor.as_mut().unwrap().edit = TextEdit::new("Room mic, 2 m back");
        s.confirm_notes();
        assert_eq!(s.project.track(id).unwrap().notes, "Room mic, 2 m back");
        s.undo();
        assert!(s.project.track(id).unwrap().notes.is_empty());
        assert_eq!(s.project.notes, "Mix at -14 LUFS\nCheck the bridge");
        run(&mut s, Cmd::parse("project-notes").unwrap());
        assert_eq!(s.notes_editor.as_ref().unwrap().edit.text, "Mix at -14 LUFS\nCheck the bridge", "the window opens on what's there");
        s.notes_editor = None;
        s.selected = None;
        assert!(matches!(run(&mut s, Cmd::parse("track-notes").unwrap()), crate::views::menus::Ran::NoTrack));
    }
}
