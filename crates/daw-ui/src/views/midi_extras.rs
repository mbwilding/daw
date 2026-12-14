//! The MIDI editor's extras, as REAPER's: note names loaded, saved and shown on the keys,
//! lyrics and other text events, CC shapes, and MIDI files exported from the project or an item.

use crate::app::State;
use crate::kit;
use crate::media::ItemRef;
use crate::theme::*;
use daw_core::midi_text::{TextEvent, TextKind};
use daw_core::note_names::{self, NoteName};
use daw_core::{Edit, TrackId};
use rune_ui::{El, PopupItem, PopupMenu, Tx, text};
use std::path::Path;

/// What a one line question answers.
#[derive(Clone, Debug, PartialEq)]
pub enum AskFor {
    /// A note's name on one channel, or every channel with none.
    NoteName { track: TrackId, pitch: u8, channel: Option<u8> },
    /// A text event to add, or to change when it has an index (emptied, it goes).
    Text { item: ItemRef, index: Option<usize>, beat: f64, kind: TextKind },
    /// A marker's name, by its place.
    Marker(usize),
    /// A region's name, by its place.
    Region(usize),
    /// The tempo and time signature of the tempo marker at this many quarter notes.
    Tempo(f64),
    RulerTempo(f64),
    RulerSignature(f64),
    /// A MIDI CC point's value, by its item and place among the item's controllers.
    CcValue { item: ItemRef, index: usize },
    /// An effect's name in its chain, as REAPER's Rename FX instance.
    FxName { owner: Option<TrackId>, slot: usize },
    /// A controller's name on a track, for every channel, as REAPER's Rename CC lane.
    CcName { track: TrackId, number: u8 },
}

/// A question asked in a small dialog, answered with a line of text.
#[derive(Clone, Debug)]
pub struct Ask {
    pub title: String,
    pub edit: rune_ui::TextEdit,
    pub what: AskFor,
}

/// The choices of File > Export project MIDI.
#[derive(Clone, Debug, PartialEq)]
pub struct MidiExportDialog {
    pub opts: daw_core::smf::Export,
    /// Only the selected tracks, rather than every track with MIDI.
    pub selected: bool,
    /// Only the time selection.
    pub selection: bool,
}

/// REAPER's lyrics window: a track's lyrics edited a measure a line.
#[derive(Clone, Debug)]
pub struct LyricsEditor {
    pub track: TrackId,
    pub edit: rune_ui::TextEdit,
}

/// REAPER's Import and Export track lyrics: a file of a measure a line, its choices shown
/// before the file is picked, as REAPER shows them in its file dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackLyricsDialog {
    pub track: TrackId,
    pub import: bool,
    /// Import: how a line splits into lyrics.
    pub split: daw_core::midi_text::LyricSplit,
    /// Export: a tab between slots this many beats long, rather than spaces between lyrics.
    pub tabs: bool,
    pub beats: f64,
}

const MIDI_FILTER: (&str, &str) = ("MIDI", "mid");
const TEXT_FILTER: (&str, &str) = ("Text", "txt");

fn filter((name, ext): (&str, &str)) -> Vec<(String, Vec<String>)> {
    vec![(name.into(), vec![ext.into()])]
}

impl State {
    /// The track whose note names the MIDI editor shows: the open item's, or the selected one.
    pub fn note_names_track(&self) -> Option<TrackId> {
        super::piano::target(self).map(|(r, _)| r.track).or(self.selected).filter(|&id| self.project.track(id).is_some())
    }

    /// The names the MIDI editor shows for a track's notes: its own, or where it has none,
    /// those the first plugin on it that names its notes gives, as they change.
    pub fn shown_note_names(&self, id: TrackId) -> &[NoteName] {
        let Some(t) = self.project.track(id) else { return &[] };
        if !t.note_names.is_empty() {
            return &t.note_names;
        }
        self.engine.as_ref().and_then(|e| e.plugin_note_names(&t.fx)).unwrap_or(&[])
    }

    /// Show the MIDI editor's rows as `view` does.
    pub fn set_note_rows(&mut self, view: super::piano::RowView) {
        if self.piano.rows != view && view == super::piano::RowView::All {
            // Pitches changed in a filtered view may lie outside the previous viewport.
            self.piano.fitted = None;
            self.fit_piano();
        }
        self.piano.rows = view;
        self.piano.first = 0;
    }

    /// Set a track's custom note order: note numbers bottom up, or none to take it away.
    pub fn set_note_order(&mut self, id: TrackId, order: Vec<u8>) {
        if self.project.track(id).is_some_and(|t| t.note_order != order) {
            self.edit(if order.is_empty() { "Reset custom note order" } else { "Custom note order" }, Edit::NoteOrder { id, order });
        }
    }

    /// Move note `pitch`'s row to place `to` among `shown`, the rows of the custom view top down,
    /// as dragging a key in it does.
    pub fn move_note_row(&mut self, id: TrackId, shown: &[u8], pitch: u8, to: usize) {
        let mut rows: Vec<u8> = shown.iter().copied().filter(|&p| p != pitch).collect();
        if rows.len() == shown.len() {
            return;
        }
        rows.insert(to.min(rows.len()), pitch);
        rows.reverse();
        self.set_note_order(id, rows);
    }

    pub fn set_note_names(&mut self, label: &str, id: TrackId, names: Vec<NoteName>) {
        self.edit(label, Edit::NoteNames { id, names });
    }

    /// Replace a track's note names with those in a REAPER note name file. Answers how many.
    pub fn load_note_names(&mut self, id: TrackId, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let names = note_names::parse(&text);
        if names.is_empty() {
            return Err(format!("{} names no notes", path.display()));
        }
        let n = names.len();
        self.set_note_names("Load note names", id, names);
        Ok(n)
    }

    pub fn save_note_names(&self, id: TrackId, path: &Path) -> Result<(), String> {
        let t = self.project.track(id).ok_or("no such track")?;
        std::fs::write(path, note_names::write(&t.note_names, None)).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
    }

    /// Name a note on a track for every channel, or take its name away with an empty one.
    pub fn rename_note(&mut self, id: TrackId, pitch: u8, name: &str) {
        self.rename_note_on(id, pitch, None, name);
    }

    /// Name a note on one channel of a track (every channel with none), or take that name
    /// away with an empty one, as REAPER keeps names per channel.
    pub fn rename_note_on(&mut self, id: TrackId, pitch: u8, channel: Option<u8>, name: &str) {
        let Some(t) = self.project.track(id) else { return };
        let mut names = t.note_names.clone();
        note_names::set(&mut names, channel.map(|c| c & 0x0F), pitch, name);
        self.set_note_names("Rename note", id, names);
    }

    /// The MIDI item the MIDI editor has open, or the selected one.
    pub fn midi_item(&self) -> Option<ItemRef> {
        super::piano::target(self).map(|(r, _)| r).or(self.item).filter(|&r| self.item(r).is_some_and(|i| i.notes().is_some()))
    }

    /// Put lyrics on an item's notes, a syllable on each note start from the first, chords
    /// taking one. Answers how many syllables found a note.
    pub fn import_lyrics(&mut self, r: ItemRef, lyrics: &str) -> Result<(usize, usize), String> {
        let mut item = self.item(r).filter(|i| i.notes().is_some()).cloned().ok_or("That isn't a MIDI item")?;
        let notes = item.notes().map(<[_]>::to_vec).unwrap_or_default();
        let from = notes.first().map_or(0.0, |n| n.start);
        let Some(text) = item.text_mut() else { return Err("That isn't a MIDI item".into()) };
        let placed = daw_core::midi_text::put_lyrics(text, &notes, from, lyrics);
        if placed.1 == 0 {
            return Err("There are no lyrics in that".into());
        }
        self.set_item("Import lyrics", r, item);
        Ok(placed)
    }

    /// An item's lyrics as text, a line for each line the lyrics mark.
    pub fn lyrics_of(&self, r: ItemRef) -> Option<String> {
        self.item(r).map(|i| daw_core::midi_text::lyrics_text(i.text())).filter(|t| !t.is_empty())
    }

    /// A track's lyrics a measure a line from the first, as REAPER's lyrics window shows them.
    pub fn measure_lyrics(&self, id: TrackId) -> Option<String> {
        self.project.track(id).map(|t| daw_core::midi_text::measure_lyrics(&t.items, &self.project.tempo))
    }

    /// Put lyrics laid out a measure a line on a track's notes, line `k` on measure `k + 1`'s,
    /// replacing the lyrics there, as one undo step.
    pub fn put_measure_lyrics(&mut self, id: TrackId, text: &str) -> Result<daw_core::midi_text::Placed, String> {
        let t = self.project.track(id).ok_or("no such track")?;
        if !t.items.iter().any(|i| i.notes().is_some()) {
            return Err("The track has no MIDI items".into());
        }
        let mut items = t.items.clone();
        let (placed, changed) = daw_core::midi_text::put_measure_lyrics(&mut items, &self.project.tempo, text);
        if changed {
            let mut edits: Vec<Edit> = t.items.iter().zip(items).enumerate().filter(|(_, (a, b))| *a != b).filter_map(|(k, (_, b))| Edit::set_item(&self.project, id, k, b)).collect();
            let edit = if edits.len() == 1 { edits.remove(0) } else { Edit::Batch(edits) };
            self.edit("Edit lyrics", edit);
        }
        Ok(placed)
    }

    /// A track's lyrics as REAPER's Export track lyrics writes them, with a tab between slots
    /// `tabs` beats long or spaces between lyrics.
    pub fn track_lyrics(&self, id: TrackId, tabs: Option<f64>) -> Option<String> {
        self.project.track(id).map(|t| daw_core::midi_text::track_lyrics(&t.items, &self.project.tempo, tabs))
    }

    /// Put lyrics from a REAPER track lyrics file on a track, as its Import track lyrics does:
    /// the track's lyrics replaced, each landing on its measure's slot in the MIDI item there,
    /// a new MIDI item made for those no item shows. One undo step.
    pub fn import_track_lyrics(&mut self, id: TrackId, text: &str, split: daw_core::midi_text::LyricSplit, beats: f64) -> Result<daw_core::midi_text::TrackLyrics, String> {
        let t = self.project.track(id).ok_or("no such track")?;
        let lyrics = daw_core::midi_text::read_track_lyrics(&self.project.tempo, text, split, beats);
        if lyrics.is_empty() {
            return Err("There are no lyrics in that".into());
        }
        let mut items = t.items.clone();
        let done = daw_core::midi_text::put_track_lyrics(&mut items, &self.project.tempo, &lyrics);
        if done.changed {
            let mut edits: Vec<Edit> = t.items.iter().zip(items).enumerate().filter(|(_, (a, b))| *a != b).filter_map(|(k, (_, b))| Edit::set_item(&self.project, id, k, b)).collect();
            if let Some(item) = done.new_item.clone() {
                edits.push(Edit::InsertItem { track: id, index: t.items.len(), item: Box::new(item) });
            }
            let edit = if edits.len() == 1 { edits.remove(0) } else { Edit::Batch(edits) };
            self.edit("Import track lyrics", edit);
        }
        Ok(done)
    }

    /// Open REAPER's Import or Export track lyrics on the open MIDI item's track, or the
    /// selected one, with its defaults: import splits at any whitespace, export puts a tab
    /// between beats.
    pub fn open_track_lyrics(&mut self, import: bool) {
        let Some(track) = self.midi_item().map(|r| r.track).or(self.note_names_track()) else {
            self.notice = Some(if import { "Select a track to import lyrics to" } else { "Select a track to export its lyrics" }.into());
            return;
        };
        self.track_lyrics = Some(TrackLyricsDialog { track, import, split: daw_core::midi_text::LyricSplit::Whitespace, tabs: true, beats: 1.0 });
    }

    fn confirm_track_lyrics(&mut self, tx: &mut Tx) {
        let Some(d) = self.track_lyrics.clone() else { return };
        if d.import {
            open_then(self, tx, "Import track lyrics", TEXT_FILTER, move |s, path| {
                let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
                let done = s.import_track_lyrics(d.track, &text, d.split, d.beats)?;
                s.track_lyrics = None;
                s.notice = Some(match done.dropped {
                    0 => format!("Imported {} lyrics", done.placed),
                    n => format!("Imported {} lyrics; {n} fell where items other than MIDI are, with no room for a new MIDI item", done.placed),
                });
                Ok(())
            });
        } else {
            let text = self.track_lyrics(d.track, d.tabs.then_some(d.beats)).unwrap_or_default();
            if text.trim().is_empty() {
                self.notice = Some("No lyrics found on track".into());
                return;
            }
            let name = self.project.track(d.track).map_or("Lyrics.txt".to_string(), |t| format!("{} lyrics.txt", if t.name.is_empty() { "Track" } else { t.name.as_str() }));
            save_as(self, tx, "Export track lyrics", TEXT_FILTER, &name, move |s, path| {
                std::fs::write(path, &text).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
                s.track_lyrics = None;
                Ok(())
            });
        }
    }

    /// Open the lyrics window on the open MIDI item's track, or the selected track's.
    pub fn open_lyrics_editor(&mut self) {
        let Some(id) = self.midi_item().map(|r| r.track).or(self.note_names_track()).filter(|&id| self.project.track(id).is_some_and(|t| t.items.iter().any(|i| i.notes().is_some()))) else {
            self.notice = Some("Select a track with MIDI items to edit its lyrics".into());
            return;
        };
        let text = self.measure_lyrics(id).unwrap_or_default();
        self.lyrics_editor = Some(LyricsEditor { track: id, edit: rune_ui::TextEdit::new(&text) });
    }

    fn confirm_lyrics(&mut self) {
        let Some(d) = self.lyrics_editor.take() else { return };
        match self.put_measure_lyrics(d.track, &d.edit.text) {
            Ok(p) if !p.crowded.is_empty() => {
                let list: Vec<String> = p.crowded.iter().map(|m| (m + 1).to_string()).collect();
                self.notice = Some(format!("Measures {} have more syllables than notes: {} of {} were placed", list.join(", "), p.placed, p.syllables));
            }
            Ok(_) => {}
            Err(e) => self.notice = Some(e),
        }
    }

    /// Add a text event to an item, change the one at `index`, or take it away with empty text.
    pub fn set_text_event(&mut self, r: ItemRef, index: Option<usize>, event: TextEvent) {
        let Some(mut item) = self.item(r).cloned() else { return };
        let Some(list) = item.text_mut() else { return };
        let label = match index.filter(|&k| k < list.len()) {
            Some(k) if event.text.is_empty() => {
                list.remove(k);
                "Delete text event"
            }
            Some(k) => {
                list[k] = event;
                "Edit text event"
            }
            None if event.text.is_empty() => return,
            None => {
                list.push(event);
                "Add text event"
            }
        };
        daw_core::midi_text::sort(list);
        self.set_item(label, r, item);
    }

    /// Give the points of an item's lane a shape: the picked ones, or those in the time
    /// selection, or all of them.
    pub fn set_cc_shape(&mut self, r: ItemRef, controller: u8, shape: daw_core::Shape, tension: f32) {
        let Some(mut item) = self.item(r).cloned() else { return };
        let clock = item.note_clock(&self.project.tempo);
        let span = self.selection.map(|(a, b)| (clock.qn(a), clock.qn(b)));
        let picked = &self.piano.cc_selected;
        let chosen = |k: usize, c: &daw_core::Cc| c.controller == controller && if picked.is_empty() { span.is_none_or(|(a, b)| c.beat >= a - 1e-9 && c.beat < b) } else { picked.contains(&k) };
        let Some((_, cc)) = item.midi_mut() else { return };
        for (_, c) in cc.iter_mut().enumerate().filter(|(k, c)| chosen(*k, c)) {
            c.shape = shape;
            c.tension = tension;
        }
        self.set_item("CC shape", r, item);
    }

    /// Write the project's MIDI to a file, as File > Export project MIDI.
    pub fn export_midi(&self, path: &Path, opts: &daw_core::smf::Export) -> Result<(), String> {
        let bytes = daw_core::smf::export(&self.project, opts)?;
        std::fs::write(path, bytes).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
    }

    pub fn export_item_midi(&self, r: ItemRef, path: &Path) -> Result<(), String> {
        let item = self.item(r).ok_or("no such item")?;
        let bytes = daw_core::smf::export_item(item, &self.project)?;
        std::fs::write(path, bytes).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
    }

    pub(crate) fn ask(&mut self, title: &str, start: &str, what: AskFor, tx: Option<&mut Tx>) {
        self.ask = Some(Ask { title: title.into(), edit: rune_ui::TextEdit::new(start), what });
        if let Some(tx) = tx {
            tx.focus("ask-text", true);
        }
    }

    /// Ask for a new name for the note last clicked, on every channel or with `channel` on the
    /// MIDI editor's channel alone.
    pub fn ask_note_name(&mut self, channel: bool, tx: Option<&mut Tx>) {
        let Some(id) = self.note_names_track() else { return };
        let pitch = super::piano::target(self).and_then(|(_, item)| self.piano.selected.first().and_then(|&k| item.notes()?.get(k)).map(|n| n.pitch)).or(self.piano.added.map(|n| n.pitch)).or(self.piano.key);
        let Some(pitch) = pitch else {
            self.notice = Some("Click a note first to name its row".into());
            return;
        };
        let channel = channel.then_some(self.piano.channel);
        let current = self.project.track(id).and_then(|t| note_names::name_of(&t.note_names, channel.unwrap_or(0), pitch)).unwrap_or("").to_string();
        let title = match channel {
            Some(c) => format!("Name {} on channel {}", daw_core::instrument::note_name(pitch), c + 1),
            None => format!("Name {}", daw_core::instrument::note_name(pitch)),
        };
        self.ask(&title, &current, AskFor::NoteName { track: id, pitch, channel }, tx);
    }

    /// Ask for a text event's text at the edit cursor in the open item.
    pub fn ask_text_event(&mut self, kind: TextKind, tx: Option<&mut Tx>) {
        let Some(r) = self.midi_item() else { return };
        let Some(item) = self.item(r) else { return };
        let beat = item.note_clock(&self.project.tempo).qn(self.cursor.clamp(item.position, item.end()));
        self.ask(&format!("Add {} at the edit cursor", kind.label().to_lowercase()), "", AskFor::Text { item: r, index: None, beat, kind }, tx);
    }

    fn edit_text_event(&mut self, r: ItemRef, index: usize, tx: &mut Tx) {
        let Some(e) = self.item(r).and_then(|i| i.text().get(index)).cloned() else { return };
        self.ask(&format!("{} (empty to delete)", e.kind.label()), &e.text, AskFor::Text { item: r, index: Some(index), beat: e.beat, kind: e.kind }, Some(tx));
    }

    pub fn confirm_ask(&mut self) {
        let Some(a) = self.ask.take() else { return };
        let answer = a.edit.text.trim().to_string();
        match a.what {
            AskFor::NoteName { track, pitch, channel } => self.rename_note_on(track, pitch, channel, &answer),
            AskFor::Text { item, index, beat, kind } => self.set_text_event(item, index, TextEvent::new(beat, kind, answer)),
            AskFor::Marker(i) => self.rename_marker(i, &answer),
            AskFor::Region(i) => self.rename_region(i, &answer),
            AskFor::Tempo(qn) => self.set_tempo_marker(qn, &answer),
            AskFor::RulerTempo(qn) => self.enter_bpm(&answer, Some(qn)),
            AskFor::RulerSignature(qn) => self.enter_signature(&answer, qn),
            AskFor::CcValue { item, index } => match answer.parse::<u8>() {
                Ok(v) if v <= 127 => self.set_cc_value(item, index, v),
                _ => self.notice = Some(format!("{answer} isn't a value from 0 to 127")),
            },
            AskFor::FxName { owner, slot } if !answer.is_empty() => self.change_chain(owner, "Rename effect", crate::kit::Gesture::Step, |fx| {
                if let Some(f) = fx.get_mut(slot) {
                    f.name = answer;
                }
            }),
            AskFor::FxName { .. } => {}
            AskFor::CcName { track, number } => {
                let Some(t) = self.project.track(track) else { return };
                let mut names = t.note_names.clone();
                note_names::set_cc(&mut names, None, number, &answer);
                self.set_note_names("Rename CC lane", track, names);
            }
        }
    }

    pub fn open_midi_export(&mut self) {
        let has_midi = self.project.tracks.iter().any(|t| t.items.iter().any(|i| i.notes().is_some()));
        if !has_midi {
            self.notice = Some("There's no MIDI in the project to export".into());
            return;
        }
        self.midi_export = Some(MidiExportDialog { opts: daw_core::smf::Export::default(), selected: false, selection: false });
    }

    fn confirm_midi_export(&mut self, tx: &mut Tx) {
        let Some(d) = self.midi_export.clone() else { return };
        let mut opts = d.opts;
        opts.tracks = d.selected.then(|| self.selected_tracks());
        opts.range = self.selection.filter(|_| d.selection);
        let name = format!("{}.mid", self.project.name);
        save_as(self, tx, "Export project MIDI", MIDI_FILTER, &name, move |s, path| {
            s.export_midi(path, &opts)?;
            s.midi_export = None;
            s.notice = Some(format!("Exported {}", path.display()));
            Ok(())
        });
    }
}

/// Choose a file to read, then do `then` with it.
pub fn open_then(s: &mut State, tx: &mut Tx, title: &str, kind: (&str, &str), then: impl FnOnce(&mut State, &Path) -> Result<(), String> + 'static) {
    super::wavetable_edit::pick(s, tx, title, filter(kind), then);
}

/// Choose where to write a file, then do `then` with it.
pub fn save_as(s: &mut State, tx: &mut Tx, title: &str, kind: (&str, &str), name: &str, then: impl FnOnce(&mut State, &Path) -> Result<(), String> + 'static) {
    let ext = kind.1.to_string();
    let options = rune_ui::FileDialogOptions { title: title.into(), directory: s.browser.dir.clone(), filters: filter(kind), file_name: Some(name.into()), ..rune_ui::FileDialogOptions::default() };
    tx.save_file(options, move |s: &mut State, r, _| {
        let Some(path) = s.chosen(r) else { return };
        let path = if path.extension().is_none() { path.with_extension(&ext) } else { path };
        if let Err(e) = then(s, &path) {
            s.notice = Some(e);
        }
    });
}

/// The window's half of the MIDI extras' commands: the file dialogs and the clipboard.
pub fn finish(s: &mut State, ui: super::menus::MidiUi, tx: &mut Tx) {
    use super::menus::MidiUi;
    match ui {
        MidiUi::NoteNamesLoad(id) => open_then(s, tx, "Load note names", TEXT_FILTER, move |s, path| s.load_note_names(id, path).map(|n| s.notice = Some(format!("Named {n} notes")))),
        MidiUi::NoteNamesSave(id) => {
            let name = s.project.track(id).map_or("Note names".to_string(), |t| format!("{} note names.txt", t.name));
            save_as(s, tx, "Save note names", TEXT_FILTER, &name, move |s, path| s.save_note_names(id, path));
        }
        MidiUi::LyricsLoad(r) => open_then(s, tx, "Import lyrics", TEXT_FILTER, move |s, path| {
            let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            s.import_lyrics(r, &text).map(|(a, b)| s.notice = Some(placed(a, b)))
        }),
        MidiUi::LyricsSave(r) => save_as(s, tx, "Export lyrics", TEXT_FILTER, "Lyrics.txt", move |s, path| {
            let text = s.lyrics_of(r).ok_or("The item has no lyrics")?;
            std::fs::write(path, text).map_err(|e| e.to_string())
        }),
        MidiUi::LyricsPaste(r) => tx.read_clipboard(move |s: &mut State, content, _| match s.import_lyrics(r, content.text()) {
            Ok((a, b)) => s.notice = Some(placed(a, b)),
            Err(e) => s.notice = Some(e),
        }),
        MidiUi::ExportItem(r) => {
            let name = s.item(r).and_then(|i| i.take()).map_or("MIDI".to_string(), |t| format!("{}.mid", t.name));
            save_as(s, tx, "Export item to MIDI file", MIDI_FILTER, &name, move |s, path| s.export_item_midi(r, path));
        }
        MidiUi::Ask => tx.focus("ask-text", true),
    }
}

fn placed(a: usize, b: usize) -> String {
    if a == b { format!("Put {a} syllables on notes") } else { format!("Put {a} of {b} syllables on notes: the rest had no note") }
}

pub fn ask_view(a: &Ask) -> El {
    let close = |s: &mut State| s.ask = None;
    let input = kit::field::plain("ask-text", &a.edit, &a.title, |s: &mut State| &mut s.ask.get_or_insert_with(|| Ask { title: String::new(), edit: rune_ui::TextEdit::new(""), what: AskFor::NoteName { track: TrackId(0), pitch: 0, channel: None } }).edit).on_submit(|s: &mut State, _| s.confirm_ask());
    let card = kit::dialog::<State>("ask-dialog", &a.title, 420.0, 20.0)
        .gap(12.0)
        .child(text(a.title.clone()).font(TITLE).color(TEXT()))
        .child(input)
        .child(kit::dialog_actions([kit::cancel("ask-cancel", close), kit::text_button("ask-confirm", "OK", Some(CYAN())).on_press(|s: &mut State| s.confirm_ask())]));
    kit::scrim("ask-scrim", card, close)
}

/// The lyrics window: a line for each measure, numbered as the measures are, syllables split
/// by spaces and a word's syllables joined by hyphens.
pub fn lyrics_view(s: &State, d: &LyricsEditor) -> El {
    let close = |s: &mut State| s.lyrics_editor = None;
    let k = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: WELL(), fg: TEXT(), accent: CYAN() });
    let editor = rune_kit::CodeEditor::new(&d.edit)
        .style(super::code::STYLE)
        .plain()
        .rows(18)
        .highlight_active_line(true)
        .highlight_matching_brackets(false)
        .auto_indent(false)
        .label("Lyrics, a measure a line")
        .on_edit(|s: &mut State| match s.lyrics_editor.as_mut() {
            Some(d) => &mut d.edit,
            None => &mut s.spare_edit,
        })
        .build(&k);
    let name = s.project.track(d.track).map_or("", |t| t.name.as_str());
    let card = kit::dialog::<State>("lyrics-dialog", "Lyrics", 560.0, 20.0)
        .gap(10.0)
        .child(text(format!("Lyrics: {name}")).font(TITLE).color(TEXT()))
        .child(text("Each line is a measure, numbered as the measures are. Spaces part words and a hyphen joins a word's syllables (sum-mer); each syllable goes on the next note in its measure, chords taking one. Leave a line empty for a measure with none.").font(SMALL).color(TEXT_2()).wrap())
        .child(rune_ui::el().key("lyrics-text").w_full().radius(8.0).fill(WELL()).border(1.0, fg(0.12)).child(editor))
        .child(kit::dialog_actions([kit::cancel("lyrics-cancel", close), kit::text_button("lyrics-confirm", "OK", Some(CYAN())).on_press(|s: &mut State| s.confirm_lyrics())]));
    kit::scrim("lyrics-scrim", card, close)
}

/// REAPER's Import or Export track lyrics choices, then the file.
pub fn track_lyrics_view(s: &State, d: &TrackLyricsDialog) -> El {
    use daw_core::midi_text::{LYRIC_BEATS, LyricSplit};
    let close = |s: &mut State| s.track_lyrics = None;
    let name = s.project.track(d.track).map_or("", |t| t.name.as_str());
    let beats = LYRIC_BEATS.iter().fold(PopupMenu::new(), |m, b| m.item(PopupItem::new(b.to_string(), b.to_string()).checked(*b == d.beats)));
    let beats = kit::picker::<State>("track-lyrics-beats", &d.beats.to_string(), 64.0, move |_| beats.clone(), |s, id| {
        if let (Some(d), Ok(b)) = (s.track_lyrics.as_mut(), id.parse()) {
            d.beats = b;
        }
    });
    let every = rune_ui::row().gap(8.0).center_y();
    let (title, lines, choice, go) = if d.import {
        let split = kit::segmented::<State, LyricSplit>(&[(LyricSplit::Tabs, "Tabs"), (LyricSplit::Whitespace, "Any whitespace")], d.split, |s, v| {
            if let Some(d) = s.track_lyrics.as_mut() {
                d.split = v;
            }
        });
        let choice = every.child(text("Divide lyrics on").font(SMALL).color(TEXT_2())).child(split).child(text("every").font(SMALL).color(TEXT_2())).child(beats).child(text("beats").font(SMALL).color(TEXT_2()));
        ("Import track lyrics", ["Lyrics should be in a text file, one measure per line, separated by spaces or tabs.", "They replace the track's lyrics, as MIDI lyric events; a new MIDI item is made where none is."], choice, "Import…")
    } else {
        let tick = kit::field::tick("track-lyrics-tabs", d.tabs, false, "Divide lyrics with tabs every", true, |s: &mut State| {
            if let Some(d) = s.track_lyrics.as_mut() {
                d.tabs = !d.tabs;
            }
        });
        let choice = every.child(tick).child(beats).child(text("beats").font(SMALL).color(TEXT_2()));
        ("Export track lyrics", ["Lyrics will be exported to a text file, one measure per line, separated by spaces or tabs.", "They come from the MIDI lyric events on the track."], choice, "Export…")
    };
    let card = kit::dialog::<State>("track-lyrics-dialog", title, 520.0, 20.0)
        .gap(10.0)
        .child(text(format!("{title}: {name}")).font(TITLE).color(TEXT()))
        .children(lines.map(|l| text(l).font(SMALL).color(TEXT_2()).wrap()))
        .child(choice)
        .child(kit::dialog_actions([kit::cancel("track-lyrics-cancel", close), kit::text_button("track-lyrics-confirm", go, Some(CYAN())).on_press(|s: &mut State, tx: &mut Tx| s.confirm_track_lyrics(tx))]));
    kit::scrim("track-lyrics-scrim", card, close)
}

pub fn export_view(s: &State, d: &MidiExportDialog) -> El {
    fn set(f: fn(&mut MidiExportDialog)) -> impl Fn(&mut State) + 'static {
        move |s: &mut State| {
            if let Some(d) = s.midi_export.as_mut() {
                f(d);
            }
        }
    }
    let close = |s: &mut State| s.midi_export = None;
    let o = &d.opts;
    let tick = |key: &str, on: bool, label: &str, enabled: bool, f: fn(&mut MidiExportDialog)| kit::field::tick(key, on, false, label, enabled, set(f));
    let card = kit::dialog::<State>("midi-export-dialog", "Export project MIDI", 460.0, 20.0)
        .gap(10.0)
        .child(text("Export project MIDI").font(TITLE).color(TEXT()))
        .child(tick("midi-export-selected", d.selected, "Selected tracks only", true, |d| d.selected = !d.selected))
        .child(tick("midi-export-selection", d.selection, "Time selection only", s.selection.is_some(), |d| d.selection = !d.selection))
        .child(tick("midi-export-merge", o.merge, "Merge to one MIDI track (type 0 file)", true, |d| d.opts.merge = !d.opts.merge))
        .child(tick("midi-export-tempo", o.tempo, "Embed the tempo map and time signatures", true, |d| d.opts.tempo = !d.opts.tempo))
        .child(tick("midi-export-markers", o.markers, "Export markers as MIDI markers", true, |d| d.opts.markers = !d.opts.markers))
        .child(tick("midi-export-regions", o.regions, "Export regions as cues", true, |d| d.opts.regions = !d.opts.regions))
        .child(tick("midi-export-names", o.note_names, "Export each track's note names", true, |d| d.opts.note_names = !d.opts.note_names))
        .child(kit::dialog_actions([kit::cancel("midi-export-cancel", close), kit::text_button("midi-export-confirm", "Export…", Some(CYAN())).on_press(|s: &mut State, tx: &mut Tx| s.confirm_midi_export(tx))]));
    kit::scrim("midi-export-scrim", card, close)
}

/// A track's names for the rows the keyboard shows, each row and its note, on the MIDI
/// editor's channel: its own names, or its plugin's. A name for that channel alone that isn't
/// every channel's says which channel it's for.
pub fn row_names(s: &State, track: TrackId, rows: impl Iterator<Item = (usize, u8)>) -> Vec<(usize, String)> {
    let names = s.shown_note_names(track);
    if names.is_empty() {
        return Vec::new();
    }
    let ch = s.piano.channel;
    rows.filter_map(|(k, p)| {
        let name = note_names::name_of(names, ch, p)?;
        Some((k, if note_names::differs(names, ch, p) { format!("{}:{name}", ch + 1) } else { name.to_string() }))
    })
    .collect()
}

/// The text events lane: each event a flag with its text where it is. A press on one edits it,
/// a double press on empty space adds a text event there.
pub fn text_lane(r: ItemRef, item: &daw_core::Item, w: f32, x_of: impl Fn(f64) -> f32) -> El {
    let mut flags = Vec::new();
    for (k, e) in item.text().iter().enumerate() {
        let x = x_of(e.beat);
        if !(-4.0..w).contains(&x) {
            continue;
        }
        let tone = if e.kind == TextKind::Lyric { VIOLET() } else { CYAN() };
        let label = if e.text.is_empty() { e.kind.label().to_string() } else { e.text.clone() };
        flags.push(
            rune_ui::row()
                .key(format!("text-event-{k}"))
                .absolute(x, 4.0 + (k % 3) as f32 * 18.0)
                .h(16.0)
                .px(4.0)
                .gap(3.0)
                .radius(3.0)
                .fill(tone.alpha(0.18))
                .border(1.0, tone.alpha(0.5))
                .center_y()
                .help(format!("{}: {}", e.kind.label(), e.text))
                .child(text(label).font(TINY).color(TEXT()).truncate().max_w(140.0))
                .on_press(move |s: &mut State, tx: &mut Tx| s.edit_text_event(r, k, tx))
                .on_secondary_press(move |s: &mut State, _, _| {
                    if let Some(e) = s.item(r).and_then(|i| i.text().get(k)).cloned() {
                        s.set_text_event(r, Some(k), TextEvent { text: String::new(), ..e });
                    }
                }),
        );
    }
    rune_ui::el().key("piano-text").grow(1.0).h_full().min_w(0.0).children(flags)
}

/// The menu of what can be done with the open item's text, names and lyrics.
pub fn menu(s: &State) -> PopupMenu {
    let item = super::piano::target(s).is_some();
    let names = s.note_names_track().and_then(|id| s.project.track(id)).is_some_and(|t| !t.note_names.is_empty());
    let lyrics = s.midi_item().and_then(|r| s.item(r)).is_some_and(|i| i.text().iter().any(|e| e.kind == TextKind::Lyric));
    let kinds = TextKind::ALL.iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(format!("midi-text-{}", k.key()), k.label()).enabled(item)));
    PopupMenu::new()
        .submenu(
            "Note names",
            PopupMenu::new()
                .item(PopupItem::new("note-names-load", "Load note names from file…").enabled(s.note_names_track().is_some()))
                .item(PopupItem::new("note-names-save", "Save note names to file…").enabled(names))
                .item(PopupItem::new("note-names-clear", "Clear note names").enabled(names))
                .item(PopupItem::new("note-rename", "Rename last clicked note…").enabled(item))
                .item(PopupItem::new("note-rename-channel", format!("Rename last clicked note on channel {}…", s.piano.channel + 1)).enabled(item)),
        )
        .submenu(
            "Lyrics",
            PopupMenu::new()
                .item(PopupItem::new("lyrics-edit", "Lyrics… (a measure a line)").enabled(s.note_names_track().is_some()))
                .item(PopupItem::new("lyrics-paste", "Import lyrics from the clipboard").enabled(item))
                .item(PopupItem::new("lyrics-load", "Import lyrics from file…").enabled(item))
                .item(PopupItem::new("lyrics-copy", "Copy lyrics").enabled(lyrics))
                .item(PopupItem::new("lyrics-save", "Export lyrics to file…").enabled(lyrics))
                .separator()
                .item(PopupItem::new("lyrics-import-track", "Import track lyrics…").enabled(s.note_names_track().is_some()))
                .item(PopupItem::new("lyrics-export-track", "Export track lyrics…").enabled(s.note_names_track().is_some())),
        )
        .submenu("Insert text event at edit cursor", kinds)
        .item(PopupItem::new("midi-export-item", "Export item to MIDI file…").enabled(item))
}
