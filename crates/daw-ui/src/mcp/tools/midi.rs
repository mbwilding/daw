//! The tools for the MIDI editor's extras: note names, lyrics and MIDI files exported.

use super::{Ctx, one_track, tool};
use crate::app::State;
use crate::media::ItemRef;
use daw_core::notenames::NoteName;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn tools() -> [super::Tool; 3] {
    [
        tool(
            "note_names",
            "A track's MIDI note and CC names, as REAPER's MIDI editor keeps them and shows on the piano roll's keys: list them, set them all, load a REAPER note name file (lines of a note number, or CC and a number, then the name; # starts a comment), save them to one, clear them, or rename one note (an empty name takes it away). Shared with collaborators; one undo step each.",
            note_names,
        ),
        tool(
            "lyrics",
            "A MIDI item's lyrics, as lyric text events: import puts `text` (or the file at `path`) on its notes, a syllable on each note start in time order (chords take one, muted notes none), splitting words at spaces and syllables at hyphens, a new line marked with / on its first syllable; export answers them as text (and writes `path` if given). Other text events (markers, cues, notation and the rest) change with edit SetItem, in the take source's `text`.",
            lyrics,
        ),
        tool(
            "export_midi",
            "Write a Standard MIDI File, as REAPER's File > Export project MIDI: every track with MIDI (or `tracks`), a track each in a type 1 file with a conductor track or merged into a type 0 file, with the tempo map and time signatures, markers, regions as cues, each track's note names and its items' text and lyrics, and CC shapes written out as their glides. Only the time selection with `range`. Or give `track` and `item` to export one MIDI item from its start, as the MIDI editor does.",
            export_midi,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NamesAction {
    List,
    Set,
    Load,
    Save,
    Clear,
    Rename,
}

#[derive(Deserialize, JsonSchema)]
pub struct NoteNamesArgs {
    track: u64,
    action: NamesAction,
    /// The note name file to load or save.
    #[serde(default)]
    path: Option<PathBuf>,
    /// Every name, for set.
    #[serde(default)]
    names: Vec<NoteName>,
    /// The note to rename.
    #[serde(default)]
    pitch: Option<u8>,
    #[serde(default)]
    name: Option<String>,
}

fn note_names(s: &mut State, a: NoteNamesArgs, _: &mut Ctx) -> Result<Value, String> {
    let id = one_track(s, a.track)?;
    let path = || a.path.clone().ok_or("give path");
    match a.action {
        NamesAction::List => {}
        NamesAction::Set => s.set_note_names("Note names", id, a.names),
        NamesAction::Load => {
            s.load_note_names(id, &path()?)?;
        }
        NamesAction::Save => s.save_note_names(id, &path()?)?,
        NamesAction::Clear => s.set_note_names("Clear note names", id, Vec::new()),
        NamesAction::Rename => s.rename_note(id, a.pitch.filter(|p| *p < 128).ok_or("give pitch, 0 to 127")?, a.name.as_deref().unwrap_or("")),
    }
    Ok(json!({ "names": s.project.track(id).map(|t| t.note_names.clone()).unwrap_or_default() }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LyricsAction {
    Import,
    Export,
}

#[derive(Deserialize, JsonSchema)]
pub struct LyricsArgs {
    track: u64,
    /// The item's index on the track.
    item: usize,
    action: LyricsAction,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    path: Option<PathBuf>,
}

fn lyrics(s: &mut State, a: LyricsArgs, _: &mut Ctx) -> Result<Value, String> {
    let r = ItemRef { track: one_track(s, a.track)?, index: a.item };
    match a.action {
        LyricsAction::Import => {
            let text = match (a.text, &a.path) {
                (Some(t), _) => t,
                (None, Some(p)) => std::fs::read_to_string(p).map_err(|e| e.to_string())?,
                (None, None) => return Err("give text or path".into()),
            };
            let (placed, syllables) = s.import_lyrics(r, &text)?;
            Ok(json!({ "placed": placed, "syllables": syllables, "lyrics": s.lyrics_of(r) }))
        }
        LyricsAction::Export => {
            let text = s.lyrics_of(r).unwrap_or_default();
            if let Some(p) = &a.path {
                std::fs::write(p, &text).map_err(|e| e.to_string())?;
            }
            Ok(json!({ "lyrics": text }))
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ExportMidiArgs {
    /// The .mid file to write.
    path: PathBuf,
    #[serde(flatten)]
    opts: daw_core::smf::Export,
    /// With `item`, export that one MIDI item instead.
    #[serde(default)]
    track: Option<u64>,
    #[serde(default)]
    item: Option<usize>,
}

fn export_midi(s: &mut State, a: ExportMidiArgs, _: &mut Ctx) -> Result<Value, String> {
    match (a.track, a.item) {
        (Some(t), Some(index)) => s.export_item_midi(ItemRef { track: one_track(s, t)?, index }, &a.path)?,
        _ => s.export_midi(&a.path, &a.opts)?,
    }
    Ok(json!({ "written": a.path }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(s: &mut State, name: &str, args: Value) -> Result<Value, String> {
        super::super::call(s, name, args, &mut Ctx { tx: None, quit: false }).unwrap()
    }

    #[test]
    fn note_names_lyrics_and_midi_export_work_through_their_tools() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let notes = (0..4).map(|k| daw_core::Note { start: k as f64, length: 0.5, pitch: 60 + k as u8, velocity: 100, id: 0, muted: false, channel: 0 }).collect();
        s.edit("Add", daw_core::Edit::InsertItem { track: id, index: 0, item: Box::new(daw_core::Item::midi(0.0, 4.0, notes)) });
        let dir = std::env::temp_dir().join(format!("daw-midi-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("names.txt");
        std::fs::write(&file, "# MIDI note/CC name map\n36 Kick\nCC1 Mod\n").unwrap();
        let got = call(&mut s, "note_names", json!({ "track": id.0, "action": "load", "path": file })).unwrap();
        assert_eq!(got["names"].as_array().unwrap().len(), 2);
        call(&mut s, "note_names", json!({ "track": id.0, "action": "rename", "pitch": 60, "name": "Middle" })).unwrap();
        assert_eq!(daw_core::notenames::name_of(&s.project.tracks[0].note_names, 0, 60), Some("Middle"));
        s.undo();
        assert_eq!(daw_core::notenames::name_of(&s.project.tracks[0].note_names, 0, 60), None, "each change is an undo step");
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "item": 0, "action": "import", "text": "Twin-kle twin-kle" })).unwrap();
        assert_eq!((got["placed"].as_u64(), got["lyrics"].as_str()), (Some(4), Some("Twin-kle twin-kle")));
        let mid = dir.join("song.mid");
        call(&mut s, "export_midi", json!({ "path": mid })).unwrap();
        let smf = daw_core::smf::read(&std::fs::read(&mid).unwrap(), "x").unwrap();
        assert_eq!(smf.parts[0].notes.len(), 4);
        assert_eq!(smf.parts[0].names.len(), 2);
        assert_eq!(smf.parts[0].text.iter().filter(|e| e.kind == daw_core::miditext::TextKind::Lyric).count(), 4);
        std::fs::remove_dir_all(&dir).ok();
    }
}
