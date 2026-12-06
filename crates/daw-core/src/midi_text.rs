//! Text events in MIDI items: lyrics, markers, cue points and the rest of the MIDI file meta
//! texts, and REAPER's notation events. Lyrics go on and come off notes as plain text, as
//! REAPER's MIDI editor does it.

use crate::{Item, Note, Tempo};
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

/// One line's syllables: words split at spaces, a word's syllables at hyphens, each but the
/// last keeping its hyphen so they join up again.
pub fn line_syllables(line: &str) -> Vec<&str> {
    line.split_whitespace().flat_map(|w| w.split_inclusive('-')).filter(|p| *p != "-").collect()
}

/// Syllables as a line: each followed by a space, unless it ends in a hyphen and joins the next.
pub fn syllable_line<'a>(syllables: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for w in syllables {
        if !out.is_empty() && !out.ends_with('-') {
            out.push(' ');
        }
        out.push_str(w.trim());
    }
    out
}

/// A lyric or a note start on a track, in seconds, and the item it's in.
struct Mark<'a> {
    secs: f64,
    item: usize,
    text: &'a str,
}

/// The measure, from 0, that `secs` falls in.
fn measure(tempo: &Tempo, secs: f64) -> usize {
    (tempo.to_bars(secs) + 1e-9).floor().max(0.0) as usize
}

/// Every MIDI item's lyrics, or with `onsets` its note starts (chords as one), where the item
/// shows them, in time order.
fn marks<'a>(items: &'a [Item], tempo: &Tempo, onsets: bool) -> Vec<Mark<'a>> {
    let mut out = Vec::new();
    for (k, item) in items.iter().enumerate() {
        let Some(notes) = item.notes() else { continue };
        let clock = item.note_clock(tempo);
        let shown = |secs: f64| secs >= item.position - 1e-9 && secs < item.end() - 1e-9;
        if onsets {
            out.extend(self::onsets(notes, f64::MIN).into_iter().map(|b| clock.secs(b)).filter(|&t| shown(t)).map(|secs| Mark { secs, item: k, text: "" }));
        } else {
            out.extend(item.text().iter().filter(|e| e.kind == TextKind::Lyric).map(|e| (clock.secs(e.beat), e.text.as_str())).filter(|&(t, _)| shown(t)).map(|(secs, text)| Mark { secs, item: k, text }));
        }
    }
    out.sort_by(|a, b| a.secs.total_cmp(&b.secs));
    if onsets {
        out.dedup_by(|a, b| (a.secs - b.secs).abs() < 1e-6);
    }
    out
}

/// A track's lyrics as REAPER's lyrics window shows them: a line for each measure from the
/// first, its syllables in time order with a space between words and a hyphen joining a word's
/// syllables, empty where a measure has none, through the last measure with a note or lyric.
pub fn measure_lyrics(items: &[Item], tempo: &Tempo) -> String {
    let lyrics = marks(items, tempo, false);
    let last = marks(items, tempo, true).iter().chain(&lyrics).map(|m| measure(tempo, m.secs)).max();
    let Some(last) = last else { return String::new() };
    let mut lines = vec![Vec::new(); last + 1];
    for m in &lyrics {
        lines[measure(tempo, m.secs)].push(m.text);
    }
    lines.into_iter().map(syllable_line).collect::<Vec<_>>().join("\n")
}

/// What putting lyrics on a track's notes did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub placed: usize,
    pub syllables: usize,
    /// The measures, from 0, with more syllables than notes: the rest weren't placed.
    pub crowded: Vec<usize>,
}

/// Put lyrics laid out as [`measure_lyrics`] writes them on a track's items: line `k` goes on
/// the note starts in measure `k`, a syllable each in time order (chords take one, muted notes
/// none), replacing every lyric the items show. Answers whether any item changed.
pub fn put_measure_lyrics(items: &mut [Item], tempo: &Tempo, text: &str) -> (Placed, bool) {
    let starts: Vec<(f64, usize)> = marks(items, tempo, true).iter().map(|m| (m.secs, m.item)).collect();
    let mut placed = Placed::default();
    let mut new: Vec<Vec<TextEvent>> = vec![Vec::new(); items.len()];
    for (k, line) in text.lines().enumerate() {
        let words = line_syllables(line);
        placed.syllables += words.len();
        let from = starts.partition_point(|&(t, _)| measure(tempo, t) < k);
        let notes = starts[from..].iter().take_while(|&&(t, _)| measure(tempo, t) == k);
        let mut n = 0;
        for (&(secs, item), w) in notes.zip(&words) {
            let beat = items[item].note_clock(tempo).qn(secs);
            new[item].push(TextEvent::new(beat, TextKind::Lyric, *w));
            n += 1;
        }
        placed.placed += n;
        if n < words.len() {
            placed.crowded.push(k);
        }
    }
    let mut changed = false;
    for (item, add) in items.iter_mut().zip(new) {
        let (clock, from, to) = (item.note_clock(tempo), item.position, item.end());
        let Some(list) = item.text_mut() else { continue };
        let before = list.clone();
        list.retain(|e| e.kind != TextKind::Lyric || !(clock.secs(e.beat) >= from - 1e-9 && clock.secs(e.beat) < to - 1e-9));
        list.extend(add);
        sort(list);
        changed |= *list != before;
    }
    (placed, changed)
}

/// How REAPER's Import track lyrics splits a measure's line into lyrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LyricSplit {
    /// At tabs: an empty piece between two tabs keeps its slot.
    Tabs,
    /// At any run of spaces or tabs: each word takes the next slot.
    #[default]
    Whitespace,
}

/// The slot lengths in beats REAPER's track lyrics dialogs offer; 1 is the default.
pub const LYRIC_BEATS: [f64; 5] = [4.0, 2.0, 1.0, 0.5, 0.25];

/// The quarter notes a slot of `beats` beats lasts in bar `bar`, by its time signature's beat.
fn slot_qn(tempo: &Tempo, bar: f64, beats: f64) -> f64 {
    let (_, den) = tempo.signature(bar);
    4.0 / den.max(1) as f64 * beats.max(1.0 / 64.0)
}

/// A track's lyrics as REAPER's Export track lyrics writes its file: a line for each measure
/// from the first through the last with a lyric, empty where a measure has none. With `tabs`
/// each measure is cut into slots that many beats long with a tab between them, trailing empty
/// slots dropped; without, its lyrics are parted by spaces. Lyrics sharing a slot are joined by
/// a space. Lines end CR LF, as REAPER writes them.
pub fn track_lyrics(items: &[Item], tempo: &Tempo, tabs: Option<f64>) -> String {
    let lyrics = marks(items, tempo, false);
    let Some(last) = lyrics.iter().map(|m| measure(tempo, m.secs)).max() else { return String::new() };
    let mut lines: Vec<Vec<String>> = vec![Vec::new(); last + 1];
    for m in &lyrics {
        let bar = measure(tempo, m.secs);
        let slots = &mut lines[bar];
        let slot = match tabs {
            Some(beats) => {
                let into = tempo.qn_at(m.secs) - tempo.qn_at_bar(bar as f64);
                ((into / slot_qn(tempo, bar as f64, beats)) + 1e-6).floor().max(0.0) as usize
            }
            None => slots.len(),
        };
        if slots.len() <= slot {
            slots.resize(slot + 1, String::new());
        }
        if !slots[slot].is_empty() {
            slots[slot].push(' ');
        }
        slots[slot].push_str(m.text.trim());
    }
    let sep = if tabs.is_some() { "\t" } else { " " };
    let mut out = String::new();
    for slots in lines {
        out.push_str(&slots.join(sep));
        out.push_str("\r\n");
    }
    out
}

/// Lyrics laid out as REAPER's Import track lyrics reads a file: line `k` is measure `k + 1`,
/// split as `split` says into slots `beats` beats long from the measure's start. Answers each
/// lyric's time in seconds and its text.
pub fn read_track_lyrics(tempo: &Tempo, text: &str, split: LyricSplit, beats: f64) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for (bar, line) in text.lines().enumerate() {
        let (start, step) = (tempo.qn_at_bar(bar as f64), slot_qn(tempo, bar as f64, beats));
        let mut place = |k: usize, word: &str| {
            if !word.is_empty() {
                out.push((tempo.secs_at(start + k as f64 * step), word.to_string()));
            }
        };
        match split {
            LyricSplit::Tabs => line.split('\t').enumerate().for_each(|(k, w)| place(k, w.trim())),
            LyricSplit::Whitespace => line.split_whitespace().enumerate().for_each(|(k, w)| place(k, w)),
        }
    }
    out
}

/// What putting lyrics read from a file on a track did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackLyrics {
    pub placed: usize,
    /// A new MIDI item for the lyrics no MIDI item showed, from the start of the first one's
    /// measure to the end of the last one's, when nothing on the track was there.
    pub new_item: Option<Item>,
    /// Lyrics no MIDI item showed and a new one couldn't hold, as something else was there.
    pub dropped: usize,
    pub changed: bool,
}

/// Put `lyrics`, times in seconds, on a track's items as REAPER's Import track lyrics does:
/// every lyric the MIDI items show goes, each new one lands in the MIDI item that shows its
/// time, and those none shows go in a new MIDI item made for them.
pub fn put_track_lyrics(items: &mut [Item], tempo: &Tempo, lyrics: &[(f64, String)]) -> TrackLyrics {
    let mut done = TrackLyrics::default();
    let shows = |item: &Item, secs: f64| item.notes().is_some() && secs >= item.position - 1e-9 && secs < item.end() - 1e-9;
    for item in items.iter_mut() {
        let (clock, from, to) = (item.note_clock(tempo), item.position, item.end());
        let Some(list) = item.text_mut() else { continue };
        let before = list.len();
        list.retain(|e| e.kind != TextKind::Lyric || !(clock.secs(e.beat) >= from - 1e-9 && clock.secs(e.beat) < to - 1e-9));
        done.changed |= list.len() != before;
    }
    let mut stray = Vec::new();
    for (secs, word) in lyrics {
        match items.iter_mut().find(|i| shows(i, *secs)) {
            Some(item) => {
                let beat = item.note_clock(tempo).qn(*secs);
                if let Some(list) = item.text_mut() {
                    list.push(TextEvent::new(beat, TextKind::Lyric, word.clone()));
                    done.placed += 1;
                    done.changed = true;
                }
            }
            None => stray.push((*secs, word)),
        }
    }
    for item in items.iter_mut() {
        if let Some(list) = item.text_mut() {
            sort(list);
        }
    }
    let (Some(first), Some(last)) = (stray.first(), stray.last()) else { return done };
    let start = tempo.bar_start(measure(tempo, first.0) as f64);
    let end = tempo.bar_start(measure(tempo, last.0) as f64 + 1.0);
    if items.iter().any(|i| i.position < end - 1e-9 && i.end() > start + 1e-9) {
        done.dropped = stray.len();
        return done;
    }
    let mut item = Item::midi(start, end - start, Vec::new());
    let beats = item.midi_extent(tempo);
    item.set_midi_length(beats);
    let clock = item.note_clock(tempo);
    if let Some(list) = item.text_mut() {
        list.extend(stray.iter().map(|(secs, w)| TextEvent::new(clock.qn(*secs), TextKind::Lyric, (*w).clone())));
        sort(list);
    }
    done.placed += stray.len();
    done.new_item = Some(item);
    done.changed = true;
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_lyrics_files_read_and_write_as_reapers_do() {
        let tempo = Tempo::default();
        let secs = |qn: f64| tempo.secs_at(qn);
        let mut items = vec![Item::midi(0.0, secs(8.0), vec![note(0.0, 60)])];
        let file = "A\t\tC\r\n\r\nD E\tF\r\nG\r\n";
        let tabs = read_track_lyrics(&tempo, file, LyricSplit::Tabs, 1.0);
        let at: Vec<(f64, &str)> = tabs.iter().map(|(t, w)| (tempo.qn_at(*t), w.as_str())).collect();
        assert_eq!(at, [(0.0, "A"), (2.0, "C"), (8.0, "D E"), (9.0, "F"), (12.0, "G")], "REAPER 7.86 put these where its Import track lyrics did, tabs every beat");
        let words = read_track_lyrics(&tempo, file, LyricSplit::Whitespace, 1.0);
        let at: Vec<f64> = words.iter().map(|(t, _)| tempo.qn_at(*t)).collect();
        assert_eq!(at, [0.0, 1.0, 8.0, 9.0, 10.0, 12.0], "any whitespace, the default, packs each word on the next beat");
        items[0].text_mut().unwrap().push(TextEvent::new(1.0, TextKind::Lyric, "old"));
        let done = put_track_lyrics(&mut items, &tempo, &tabs);
        assert_eq!((done.placed, done.dropped), (5, 0));
        assert!(done.new_item.as_ref().is_some_and(|i| (i.position, i.end()) == (secs(8.0), secs(16.0))), "measures 3 and 4 get a new item: {:?}", done.new_item.as_ref().map(|i| (i.position, i.end())));
        let mut all = items.clone();
        all.extend(done.new_item);
        assert_eq!(track_lyrics(&all, &tempo, Some(1.0)), file, "it writes back what REAPER wrote, old lyrics gone");
        assert_eq!(track_lyrics(&all, &tempo, None), "A C\r\n\r\nD E F\r\nG\r\n", "without tabs, spaces part them");
        assert_eq!(track_lyrics(&all, &tempo, Some(2.0)), "A\tC\r\n\r\nD E F\r\nG\r\n", "slots two beats long share a space");
    }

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

    fn track(tempo: &Tempo) -> Vec<Item> {
        let secs = |qn: f64| tempo.secs_at(qn);
        let first = vec![note(0.0, 60), note(0.0, 64), note(1.0, 62), note(2.0, 60), note(3.0, 60), note(4.0, 62), note(5.0, 64)];
        let second = vec![note(0.0, 60), note(2.0, 62), Note { muted: true, ..note(3.0, 60) }];
        vec![Item::midi(0.0, secs(8.0), first), Item::midi(secs(12.0), secs(4.0), second)]
    }

    #[test]
    fn lyrics_lay_a_measure_on_each_line_and_read_back_the_same() {
        let tempo = Tempo::default();
        let mut items = track(&tempo);
        let text = "Twin-kle twin-kle\nlit-tle\n\nhow I";
        let (placed, changed) = put_measure_lyrics(&mut items, &tempo, text);
        assert!(changed);
        assert_eq!(placed, Placed { placed: 8, syllables: 8, crowded: vec![] });
        let at: Vec<(f64, &str)> = items[0].text().iter().map(|e| (e.beat, e.text.as_str())).collect();
        assert_eq!(at, [(0.0, "Twin-"), (1.0, "kle"), (2.0, "twin-"), (3.0, "kle"), (4.0, "lit-"), (5.0, "tle")], "a chord takes one syllable");
        let at: Vec<(f64, &str)> = items[1].text().iter().map(|e| (e.beat, e.text.as_str())).collect();
        assert_eq!(at, [(0.0, "how"), (2.0, "I")], "measure 4 is the second item's, whose muted note gets none");
        assert_eq!(measure_lyrics(&items, &tempo), text, "it reads back as it was written");
        assert!(!put_measure_lyrics(&mut items, &tempo, text).1, "the same lyrics again change nothing");
    }

    #[test]
    fn lyrics_follow_the_bars_of_the_tempo_map() {
        let mut tempo = Tempo::default();
        tempo.set_signature(4.0, Some((3, 4)));
        let mut items = track(&tempo);
        let (placed, _) = put_measure_lyrics(&mut items, &tempo, "a b c d e\nf g\nnone here\n\nlast");
        assert_eq!(placed.crowded, [0, 2], "measure 1 has four note starts and measure 3 none");
        assert_eq!((placed.placed, placed.syllables), (7, 10));
        assert_eq!(measure_lyrics(&items, &tempo), "a b c d\nf g\n\n\nlast", "a 3/4 bar from beat 4 holds two notes; measures with nothing are empty lines");
    }

    #[test]
    fn rewriting_lyrics_clears_the_old_ones_only_where_items_show_them() {
        let tempo = Tempo::default();
        let mut items = track(&tempo);
        items[0].text_mut().unwrap().extend([TextEvent::new(1.0, TextKind::Lyric, "old"), TextEvent::new(20.0, TextKind::Lyric, "hidden"), TextEvent::new(0.0, TextKind::Marker, "Verse")]);
        put_measure_lyrics(&mut items, &tempo, "\nnew");
        let kept: Vec<&str> = items[0].text().iter().map(|e| e.text.as_str()).collect();
        assert_eq!(kept, ["Verse", "new", "hidden"]);
        assert_eq!(syllable_line(line_syllables(" hap-py  birth - day ")), "hap-py birth day");
    }

    #[test]
    fn meta_types_round_trip() {
        for k in TextKind::ALL {
            assert_eq!(TextKind::from_meta(k.meta()), Some(k));
        }
        assert_eq!(TextKind::from_meta(0x7F), None);
    }
}
