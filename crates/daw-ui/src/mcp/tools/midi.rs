//! The tools for the MIDI editor's extras: note expression, note names, lyrics and MIDI files exported.

use super::{Ctx, one_track, tool};
use crate::app::State;
use crate::media::ItemRef;
use daw_core::note_names::NoteName;
use daw_core::{Edit, Expr, ExprPoint, expression};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn tools() -> [super::Tool; 4] {
    [
        tool(
            "note_expression",
            "Set per-note tuning, release velocity or expression curves on a MIDI item in one undo step. Pass zero-based note indices or omit notes for the current piano roll selection. Curves replace the named dimension. Each point has at (beats from note start), value, optional shape (Linear, Square, Slow, FastStart, FastEnd or Bezier) and optional tension (-1 to 1). An empty curve clears that dimension. Omitted dimensions remain unchanged.",
            note_expression,
        ),
        tool(
            "note_names",
            "A track's MIDI note and CC names, as shown on the piano roll's keys: list them, set them all, load a MIDI note name file (lines of a note number, or CC and a number, then the name; # starts a comment), save them to one, clear them, or rename one note (an empty name takes it away) on every channel or, with `channel` (0 to 15), that channel alone. `order` sets the custom note row view's rows (note numbers bottom up, empty to reset). Every answer has the names, the custom order and `plugin_names`, the names the track's first plugin that names its notes gives (CLAP note names, VST3 program pitch names, VST2 key names), which the editor shows when the track has none of its own. Which rows show is the command tool's rows-all, rows-used, rows-named and rows-custom. Shared with collaborators; one undo step each.",
            note_names,
        ),
        tool(
            "lyrics",
            "A MIDI item's lyrics, as lyric text events: import puts `text` (or the file at `path`) on its notes, a syllable on each note start in time order (chords take one, muted notes none), splitting words at spaces and syllables at hyphens, a new line marked with / on its first syllable; export answers them as text (and writes `path` if given). measures and set_measures work on the whole track, needing no `item`: a line for each measure from the first, syllables split by spaces with a hyphen joining a word's syllables, an empty line for a measure with none; set_measures puts line k on measure k+1's note starts, replacing the track's lyrics, and answers which measures had more syllables than notes. import_track and export_track read and write the track lyrics file (its Import and Export track lyrics), also needing no `item`: a line for each measure; export_track puts a tab between slots `beats` beats long (default 1) or with `tabs` false a space between lyrics; import_track splits each line at any whitespace (each word the next slot) or with `split` tabs at tabs (an empty piece keeps its slot), places them `beats` apart from the measure's start, replaces the track's lyrics and makes a MIDI item where none is. Other text events (markers, cues, notation and the rest) change with edit SetItem, in the take source's `text`.",
            lyrics,
        ),
        tool(
            "export_midi",
            "Write a Standard MIDI File: every track with MIDI (or `tracks`), a track each in a type 1 file with a conductor track or merged into a type 0 file, with the tempo map and time signatures, markers, regions as cues, each track's note names and its items' text and lyrics, and CC shapes written out as their glides. Only the time selection with `range`. Or give `track` and `item` to export one MIDI item from its start, as the MIDI editor does.",
            export_midi,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExpressionArgs {
    /// Track ID and zero-based item index.
    track: u64,
    item: usize,
    notes: Option<Vec<usize>>,
    /// Set the starting pitch relative to the note in cents, retaining any bend. Use instead of pitch.
    tuning_cents: Option<f32>,
    /// MIDI note-off velocity, 0 to 127.
    release_velocity: Option<u8>,
    /// Pitch offsets in semitones, -48 to 48.
    pitch: Option<Vec<ExprPoint>>,
    /// Pressure, 0 to 1.
    pressure: Option<Vec<ExprPoint>>,
    /// Slide, 0 to 1.
    timbre: Option<Vec<ExprPoint>>,
}

fn note_expression(s: &mut State, a: ExpressionArgs, _: &mut Ctx) -> Result<Value, String> {
    let track = one_track(s, a.track)?;
    let r = ItemRef { track, index: a.item };
    let mut indices = match a.notes {
        Some(indices) => indices,
        None if s.item == Some(r) => s.piano.selected.clone(),
        None => return Err("supply note indices for an item outside the current selection".into()),
    };
    indices.sort_unstable();
    indices.dedup();
    if indices.is_empty() { return Err("select at least one note".into()); }
    if a.tuning_cents.is_some() && a.pitch.is_some() { return Err("use tuning_cents or pitch, not both".into()); }
    if a.tuning_cents.is_some_and(|v| !v.is_finite() || v.abs() > expression::PITCH_RANGE * 100.) {
        return Err("tuning_cents must be between -4800 and 4800".into());
    }
    if a.release_velocity.is_some_and(|v| v > 127) { return Err("release_velocity must be 0 to 127".into()); }
    let changes = [(Expr::Pitch, a.pitch), (Expr::Pressure, a.pressure), (Expr::Timbre, a.timbre)];
    if a.tuning_cents.is_none() && a.release_velocity.is_none() && changes.iter().all(|(_, p)| p.is_none()) {
        return Err("supply tuning_cents, release_velocity or an expression curve".into());
    }
    let original = s.item(r).ok_or("no such item")?;
    let mut item = original.clone();
    let (notes, curves) = item.expression_mut().ok_or("not a MIDI item")?;
    for &i in &indices {
        let note = notes.get_mut(i).ok_or_else(|| format!("no note at index {i}"))?;
        if let Some(v) = a.release_velocity { note.release_velocity = v; }
        if let Some(cents) = a.tuning_cents { expression::tune(notes, curves, i, cents); }
        for (kind, points) in &changes {
            let Some(points) = points else { continue };
            let (lo, hi) = kind.range();
            if points.iter().any(|p| !(0.0..=notes[i].length).contains(&p.at) || !(lo..=hi).contains(&p.value) || !(-1.0..=1.0).contains(&p.tension)) {
                return Err(format!("{} point out of range for note {i}", kind.label()));
            }
            expression::set_curve(notes, curves, i, *kind, points.clone()).ok_or("no such note")?;
        }
    }
    if &item != original {
        let edit = Edit::set_item(&s.project, track, a.item, item).ok_or("no such item")?;
        s.try_edit("Note expression", edit).map_err(|e| e.to_string())?;
    }
    Ok(json!({ "notes": indices }))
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
    Order,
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
    /// The channel, 0 to 15, to rename the note on alone, rather than every channel.
    #[serde(default)]
    channel: Option<u8>,
    /// The custom note order, note numbers bottom up, for order.
    #[serde(default)]
    order: Vec<u8>,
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
        NamesAction::Rename => s.rename_note_on(id, a.pitch.filter(|p| *p < 128).ok_or("give pitch, 0 to 127")?, a.channel.filter(|c| *c < 16), a.name.as_deref().unwrap_or("")),
        NamesAction::Order => s.set_note_order(id, daw_core::note_names::tidy_order(a.order)),
    }
    let t = s.project.track(id);
    let plugin = t.and_then(|t| s.engine.as_ref()?.plugin_note_names(&t.fx)).unwrap_or(&[]);
    Ok(json!({ "names": t.map(|t| t.note_names.as_slice()).unwrap_or(&[]), "order": t.map(|t| t.note_order.as_slice()).unwrap_or(&[]), "plugin_names": plugin }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LyricsAction {
    Import,
    Export,
    Measures,
    SetMeasures,
    ImportTrack,
    ExportTrack,
}

#[derive(Deserialize, JsonSchema)]
pub struct LyricsArgs {
    track: u64,
    /// The item's index on the track, for import and export.
    #[serde(default)]
    item: Option<usize>,
    action: LyricsAction,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    path: Option<PathBuf>,
    /// import_track: split each line at tabs or any whitespace (the default).
    #[serde(default)]
    split: daw_core::midi_text::LyricSplit,
    /// import_track and export_track: how many beats a slot lasts, 1 by default.
    #[serde(default)]
    beats: Option<f64>,
    /// export_track: a tab between slots (the default), or with false a space between lyrics.
    #[serde(default)]
    tabs: Option<bool>,
}

fn lyrics(s: &mut State, a: LyricsArgs, _: &mut Ctx) -> Result<Value, String> {
    let track = one_track(s, a.track)?;
    let text = || match (&a.text, &a.path) {
        (Some(t), _) => Ok(t.clone()),
        (None, Some(p)) => std::fs::read_to_string(p).map_err(|e| e.to_string()),
        (None, None) => Err("give text or path".to_string()),
    };
    match a.action {
        LyricsAction::Measures => return Ok(json!({ "lyrics": s.measure_lyrics(track) })),
        LyricsAction::SetMeasures => {
            let p = s.put_measure_lyrics(track, &text()?)?;
            let crowded: Vec<usize> = p.crowded.iter().map(|m| m + 1).collect();
            return Ok(json!({ "placed": p.placed, "syllables": p.syllables, "crowded_measures": crowded, "lyrics": s.measure_lyrics(track) }));
        }
        LyricsAction::ImportTrack => {
            let done = s.import_track_lyrics(track, &text()?, a.split, a.beats.unwrap_or(1.0))?;
            return Ok(json!({ "placed": done.placed, "dropped": done.dropped, "new_item": done.new_item.is_some(), "lyrics": s.track_lyrics(track, Some(a.beats.unwrap_or(1.0))) }));
        }
        LyricsAction::ExportTrack => {
            let text = s.track_lyrics(track, a.tabs.unwrap_or(true).then_some(a.beats.unwrap_or(1.0))).unwrap_or_default();
            if let Some(p) = &a.path {
                std::fs::write(p, &text).map_err(|e| e.to_string())?;
            }
            return Ok(json!({ "lyrics": text }));
        }
        _ => {}
    }
    let r = ItemRef { track, index: a.item.ok_or("give item, its index on the track")? };
    match a.action {
        LyricsAction::Import => {
            let (placed, syllables) = s.import_lyrics(r, &text()?)?;
            Ok(json!({ "placed": placed, "syllables": syllables, "lyrics": s.lyrics_of(r) }))
        }
        LyricsAction::Export => {
            let text = s.lyrics_of(r).unwrap_or_default();
            if let Some(p) = &a.path {
                std::fs::write(p, &text).map_err(|e| e.to_string())?;
            }
            Ok(json!({ "lyrics": text }))
        }
        LyricsAction::Measures | LyricsAction::SetMeasures | LyricsAction::ImportTrack | LyricsAction::ExportTrack => unreachable!("answered above"),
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
    fn note_expression_retunes_the_selection_and_undo_restores_the_bend() {
        let mut s = State::new();
        s.add_track();
        let track = s.project.tracks[0].id;
        let r = ItemRef { track, index: 0 };
        let notes = [60, 64].map(|pitch| daw_core::Note { pitch, velocity: 100, length: 1., ..Default::default() }).to_vec();
        s.edit("Add", Edit::InsertItem { track, index: 0, item: Box::new(daw_core::Item::midi(0., 4., notes)) });
        call(&mut s, "note_expression", json!({
            "track": track.0, "item": 0, "notes": [1],
            "pitch": [{"at": 0, "value": 0.5, "tension": 0.4}, {"at": 1, "value": 2.5}]
        })).unwrap();
        let initial = s.item(r).unwrap().clone();
        s.item = Some(r);
        s.piano.selected = vec![1];
        call(&mut s, "note_expression", json!({"track": track.0, "item": 0, "tuning_cents": 25, "release_velocity": 89})).unwrap();
        let item = s.item(r).unwrap();
        let notes = item.notes().unwrap();
        assert_eq!(notes[0], initial.notes().unwrap()[0]);
        assert_eq!(notes[1].release_velocity, 89);
        let bend = &item.expression()[0];
        assert_eq!(bend.note, notes[1].id);
        assert_eq!(bend.value_at(0.), 0.25);
        assert_eq!(bend.value_at(1.), 2.25);
        assert_eq!(bend.points[0].tension, 0.4);
        s.undo();
        assert_eq!(s.item(r), Some(&initial));
        for invalid in [
            json!({"notes": [0, 2], "release_velocity": 90}),
            json!({"notes": [0], "release_velocity": 128}),
            json!({"notes": [1], "pressure": [{"at": 1.2, "value": 0.1}]}),
        ] {
            let mut args = json!({"track": track.0, "item": 0});
            args.as_object_mut().unwrap().extend(invalid.as_object().unwrap().clone());
            assert!(call(&mut s, "note_expression", args).is_err());
            assert_eq!(s.item(r), Some(&initial));
        }
    }

    #[test]
    fn note_names_lyrics_and_midi_export_work_through_their_tools() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let notes = (0..4).map(|k| daw_core::Note { start: k as f64, length: 0.5, pitch: 60 + k as u8, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }).collect();
        s.edit("Add", daw_core::Edit::InsertItem { track: id, index: 0, item: Box::new(daw_core::Item::midi(0.0, 4.0, notes)) });
        let dir = daw_core::scratch::path("daw-midi-tools");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("names.txt");
        std::fs::write(&file, "# MIDI note/CC name map\n36 Kick\nCC1 Mod\n").unwrap();
        let got = call(&mut s, "note_names", json!({ "track": id.0, "action": "load", "path": file })).unwrap();
        assert_eq!(got["names"].as_array().unwrap().len(), 2);
        call(&mut s, "note_names", json!({ "track": id.0, "action": "rename", "pitch": 60, "name": "Middle" })).unwrap();
        assert_eq!(daw_core::note_names::name_of(&s.project.tracks[0].note_names, 0, 60), Some("Middle"));
        s.undo();
        assert_eq!(daw_core::note_names::name_of(&s.project.tracks[0].note_names, 0, 60), None, "each change is an undo step");
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "item": 0, "action": "import", "text": "Twin-kle twin-kle" })).unwrap();
        assert_eq!((got["placed"].as_u64(), got["lyrics"].as_str()), (Some(4), Some("Twin-kle twin-kle")));
        let mid = dir.join("song.mid");
        call(&mut s, "export_midi", json!({ "path": mid })).unwrap();
        let smf = daw_core::smf::read(&std::fs::read(&mid).unwrap(), "x").unwrap();
        assert_eq!(smf.parts[0].notes.len(), 4);
        assert_eq!(smf.parts[0].names.len(), 2);
        assert_eq!(smf.parts[0].text.iter().filter(|e| e.kind == daw_core::midi_text::TextKind::Lyric).count(), 4);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn names_per_channel_the_custom_order_and_lyrics_by_measure_go_through_their_tools() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let notes = (0..6).map(|k| daw_core::Note { start: k as f64, length: 0.5, pitch: 60 + k as u8, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }).collect();
        let length = s.project.tempo.secs_at(8.0);
        s.edit("Add", daw_core::Edit::InsertItem { track: id, index: 0, item: Box::new(daw_core::Item::midi(0.0, length, notes)) });
        call(&mut s, "note_names", json!({ "track": id.0, "action": "rename", "pitch": 38, "name": "Snare 10", "channel": 9 })).unwrap();
        let names = &s.project.tracks[0].note_names;
        assert_eq!((daw_core::note_names::name_of(names, 9, 38), daw_core::note_names::name_of(names, 0, 38)), (Some("Snare 10"), None));
        let got = call(&mut s, "note_names", json!({ "track": id.0, "action": "order", "order": [36, 38, 36, 42] })).unwrap();
        assert_eq!(got["order"], json!([36, 38, 42]));
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "action": "set_measures", "text": "Ma-ry had a\nlit-tle lamb lamb" })).unwrap();
        assert_eq!(got["crowded_measures"], json!([2]), "the second measure has two notes for four syllables");
        assert_eq!(got["lyrics"], json!("Ma-ry had a\nlit-tle"));
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "action": "measures" })).unwrap();
        assert_eq!(got["lyrics"], json!("Ma-ry had a\nlit-tle"));
        assert!(call(&mut s, "lyrics", json!({ "track": id.0, "action": "export" })).is_err(), "export needs an item");
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "action": "import_track", "text": "Ma ry\nhad\ta", "split": "tabs" })).unwrap();
        assert_eq!(got["lyrics"], json!("Ma ry\r\nhad\ta\r\n"), "the track lyrics file, tabs every beat");
        let got = call(&mut s, "lyrics", json!({ "track": id.0, "action": "export_track", "tabs": false })).unwrap();
        assert_eq!(got["lyrics"], json!("Ma ry\r\nhad a\r\n"));
    }
}
