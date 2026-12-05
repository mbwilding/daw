//! Text events in MIDI items: lyrics, markers, cue points and the rest of the MIDI file meta
//! texts, and REAPER's notation events. Lyrics go on and come off notes as plain text, as
//! REAPER's MIDI editor does it.

use crate::Note;
use serde::{Deserialize, Serialize};

/// What a text event is, by the MIDI meta event type it's saved as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    #[default]
    Text,
    Copyright,
    TrackName,
    Instrument,
    Lyric,
    Marker,
    Cue,
    Program,
    Device,
    /// REAPER's notation events (meta type 15): articulations, dynamics and the like.
    Notation,
}

impl TextKind {
    pub const ALL: [TextKind; 10] = [TextKind::Text, TextKind::Lyric, TextKind::Marker, TextKind::Cue, TextKind::Copyright, TextKind::TrackName, TextKind::Instrument, TextKind::Program, TextKind::Device, TextKind::Notation];

    /// Its meta event type.
    pub fn meta(self) -> u8 {
        match self {
            TextKind::Text => 1,
            TextKind::Copyright => 2,
            TextKind::TrackName => 3,
            TextKind::Instrument => 4,
            TextKind::Lyric => 5,
            TextKind::Marker => 6,
            TextKind::Cue => 7,
            TextKind::Program => 8,
            TextKind::Device => 9,
            TextKind::Notation => 15,
        }
    }

    pub fn from_meta(t: u8) -> Option<TextKind> {
        TextKind::ALL.into_iter().find(|k| k.meta() == t)
    }

    /// Its name in command ids.
    pub fn key(self) -> &'static str {
        match self {
            TextKind::Text => "text",
            TextKind::Copyright => "copyright",
            TextKind::TrackName => "track-name",
            TextKind::Instrument => "instrument",
            TextKind::Lyric => "lyric",
            TextKind::Marker => "marker",
            TextKind::Cue => "cue",
            TextKind::Program => "program",
            TextKind::Device => "device",
            TextKind::Notation => "notation",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TextKind::Text => "Text",
            TextKind::Copyright => "Copyright",
            TextKind::TrackName => "Track name",
            TextKind::Instrument => "Instrument",
            TextKind::Lyric => "Lyric",
            TextKind::Marker => "Marker",
            TextKind::Cue => "Cue point",
            TextKind::Program => "Program name",
            TextKind::Device => "Device name",
            TextKind::Notation => "Notation",
        }
    }
}

/// A text event at a beat from the start of its source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TextEvent {
    pub beat: f64,
    #[serde(default)]
    pub kind: TextKind,
    pub text: String,
}

impl TextEvent {
    pub fn new(beat: f64, kind: TextKind, text: impl Into<String>) -> Self {
        TextEvent { beat, kind, text: text.into() }
    }

    /// Its meta event's bytes after the type: the text as UTF-8.
    pub fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }
}

/// Keep text events in time order, lyrics before other kinds at the same beat.
pub fn sort(events: &mut [TextEvent]) {
    events.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.kind.cmp(&b.kind)));
}

/// Lyric text split into syllables, one for each note: words split at spaces and line ends,
/// and a word's syllables at hyphens, each but the last keeping its hyphen so they join up
/// again. A line end is kept as a `/` before the next line's first syllable, as karaoke files
/// mark a new line.
pub fn syllables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (k, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        for (w, word) in line.split_whitespace().enumerate() {
            let parts: Vec<&str> = word.split_inclusive('-').filter(|p| *p != "-").collect();
            for (s, part) in parts.into_iter().enumerate() {
                let new_line = k > 0 && w == 0 && s == 0;
                out.push(if new_line { format!("/{part}") } else { part.to_string() });
            }
        }
    }
    out
}

/// The beats lyrics land on: each start of a note that plays, chords taking one syllable,
/// from `from` on.
pub fn onsets(notes: &[Note], from: f64) -> Vec<f64> {
    let mut at: Vec<f64> = notes.iter().filter(|n| !n.muted && n.start >= from - 1e-9).map(|n| n.start).collect();
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    at
}

/// Put `text`'s syllables on the notes from `from` on, replacing the lyrics there. Syllables
/// past the last note are dropped; returns how many were placed and how many there were.
pub fn put_lyrics(events: &mut Vec<TextEvent>, notes: &[Note], from: f64, text: &str) -> (usize, usize) {
    let words = syllables(text);
    let at = onsets(notes, from);
    events.retain(|e| e.kind != TextKind::Lyric || e.beat < from - 1e-9);
    let placed = words.len().min(at.len());
    events.extend(at.iter().zip(&words).map(|(&beat, w)| TextEvent::new(beat, TextKind::Lyric, w.clone())));
    sort(events);
    (placed, words.len())
}

/// The lyrics as plain text: syllables ending in a hyphen join the next, others are followed
/// by a space, and a `/` or `\` at a syllable's start begins a new line.
pub fn lyrics_text(events: &[TextEvent]) -> String {
    let mut out = String::new();
    for e in events.iter().filter(|e| e.kind == TextKind::Lyric) {
        let mut word = e.text.as_str();
        if let Some(rest) = word.strip_prefix(['/', '\\']) {
            while out.ends_with(' ') {
                out.pop();
            }
            if !out.is_empty() {
                out.push('\n');
            }
            word = rest;
        } else if !out.is_empty() && !out.ends_with(['-', '\n', ' ']) {
            out.push(' ');
        }
        out.push_str(word.trim_end_matches([' ', '\r', '\n']));
        if word.ends_with(['\r', '\n']) {
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

/// The lyric sung on a note starting at `beat`, if one is there.
pub fn lyric_at(events: &[TextEvent], beat: f64) -> Option<&str> {
    events.iter().find(|e| e.kind == TextKind::Lyric && (e.beat - beat).abs() < 1e-6).map(|e| e.text.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64, pitch: u8) -> Note {
        Note { start, length: 0.5, pitch, velocity: 100, ..Note::default() }
    }

    #[test]
    fn syllables_split_at_spaces_and_hyphens_and_mark_new_lines() {
        assert_eq!(syllables("Hap-py birth-day\nto you"), ["Hap-", "py", "birth-", "day", "/to", "you"]);
        assert_eq!(syllables("  a - b  "), ["a", "b"]);
        assert!(syllables("\n\n").is_empty());
    }

    #[test]
    fn lyrics_go_on_note_starts_and_chords_take_one() {
        let notes = [note(0.0, 60), note(0.0, 64), note(1.0, 62), note(2.0, 60), Note { muted: true, ..note(3.0, 60) }, note(4.0, 65)];
        let mut events = vec![TextEvent::new(0.0, TextKind::Marker, "Verse"), TextEvent::new(2.0, TextKind::Lyric, "old")];
        let (placed, all) = put_lyrics(&mut events, &notes, 0.0, "Hel-lo there\nfriend and more");
        assert_eq!((placed, all), (4, 6), "a muted note gets none, and two syllables are left over");
        let lyrics: Vec<(f64, &str)> = events.iter().filter(|e| e.kind == TextKind::Lyric).map(|e| (e.beat, e.text.as_str())).collect();
        assert_eq!(lyrics, [(0.0, "Hel-"), (1.0, "lo"), (2.0, "there"), (4.0, "/friend")]);
        assert!(events.iter().any(|e| e.kind == TextKind::Marker), "other text stays");
        assert_eq!(lyrics_text(&events), "Hel-lo there\nfriend", "hyphens keep syllables joined, so it reads back the same");
        assert_eq!(lyric_at(&events, 1.0), Some("lo"));
    }

    #[test]
    fn lyrics_from_a_later_note_keep_the_earlier_ones() {
        let notes = [note(0.0, 60), note(1.0, 60), note(2.0, 60)];
        let mut events = Vec::new();
        put_lyrics(&mut events, &notes, 0.0, "one two three");
        put_lyrics(&mut events, &notes, 1.0, "deux trois");
        assert_eq!(lyrics_text(&events), "one deux trois");
    }

    #[test]
    fn meta_types_round_trip() {
        for k in TextKind::ALL {
            assert_eq!(TextKind::from_meta(k.meta()), Some(k));
        }
        assert_eq!(TextKind::from_meta(0x7F), None);
    }
}
