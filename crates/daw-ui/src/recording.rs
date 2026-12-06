//! Recording from the transport: which tracks record, where files go, and turning finished
//! recordings into items and takes.

use crate::app::State;
use daw_core::{Edit, Item, Source, Take, TrackId};
use daw_engine::{RecordPlan, RecordTarget, Recording};
use std::path::PathBuf;

/// A note recorded so far, in seconds on the timeline; one still held ends at the playhead.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LiveNote {
    pub start: f64,
    pub end: f64,
    pub pitch: u8,
}

/// The notes in `events` (timeline frames at `rate`), those still held running to `now`. In a
/// loop only the pass being played shows.
pub fn live_notes(events: &[(i64, [u8; 3])], now: f64, rate: f64) -> Vec<LiveNote> {
    let mut notes = Vec::new();
    NoteReader::default().read(&mut notes, events, now, rate);
    notes
}

/// [`live_notes`] kept up as events come in, reading each once.
#[derive(Clone, Debug)]
pub struct NoteReader {
    held: [Option<f64>; 128],
    last: i64,
    /// Events read so far, and notes finished, which come first in the list.
    read: usize,
    done: usize,
}

impl Default for NoteReader {
    fn default() -> Self {
        Self { held: [None; 128], last: i64::MIN, read: 0, done: 0 }
    }
}

impl NoteReader {
    /// Bring `notes` up to all of `events`, of which those read before are unchanged.
    pub fn read(&mut self, notes: &mut Vec<LiveNote>, events: &[(i64, [u8; 3])], now: f64, rate: f64) {
        notes.truncate(self.done);
        for &(f, [status, pitch, velocity]) in events.get(self.read..).unwrap_or_default() {
            if f < self.last {
                notes.clear();
                self.held = [None; 128];
            }
            self.last = f;
            let at = f as f64 / rate;
            let pitch = pitch.min(127);
            match status & 0xF0 {
                0x90 if velocity > 0 => self.held[pitch as usize] = Some(at),
                0x80 | 0x90 => {
                    if let Some(start) = self.held[pitch as usize].take() {
                        notes.push(LiveNote { start, end: at.max(start), pitch });
                    }
                }
                _ => {}
            }
        }
        self.read = events.len();
        self.done = notes.len();
        let end = now.max(self.last as f64 / rate);
        notes.extend(self.held.iter().enumerate().filter_map(|(p, h)| h.map(|start| LiveNote { start, end: end.max(start), pitch: p as u8 })));
    }
}

#[derive(Clone, Debug, Default)]
pub struct Rec {
    /// Where recorded audio starts counting, in seconds.
    pub from: f64,
    pub looping: Option<(f64, f64)>,
    pub tracks: Vec<TrackId>,
    /// Armed tracks with an instrument, recording MIDI.
    pub midi: Vec<TrackId>,
    /// Whether audio is being written, so the files have to be waited for.
    pub audio: bool,
    /// Where the transport returns after a count-in.
    pub cursor: f64,
    pub stopping: bool,
    /// The playhead when recording stopped, in frames.
    pub stopped_at: i64,
    pub events: Vec<(i64, [u8; 3])>,
    /// The MIDI played so far, drawn while recording.
    pub notes: Vec<LiveNote>,
    pub reader: NoteReader,
}

impl State {
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn toggle_record(&mut self) {
        if self.recording.as_ref().is_some_and(|r| !r.stopping) { self.stop() } else { self.start_record() }
    }

    pub(crate) fn record_dir(&self) -> PathBuf {
        match self.path.as_ref().and_then(|p| p.parent()) {
            Some(dir) => dir.join("Audio"),
            None => crate::dirs::data().map(|d| d.join("recordings")).unwrap_or_else(|| std::env::temp_dir().join("daw-recordings")),
        }
    }

    pub fn start_record(&mut self) {
        if self.recording.is_some() {
            return;
        }
        let Some(engine) = self.engine.as_ref() else { return };
        let input = engine.info().input.clone();
        let input_error = engine.info().input_error.clone();
        if !self.project.tracks.iter().any(|t| t.armed) {
            let Some(id) = self.selected.or(self.project.tracks.first().map(|t| t.id)) else {
                self.notice = Some("Add a track to record onto".into());
                return;
            };
            self.edit("Arm", Edit::Arm { id, on: true });
        }
        let p = &self.project;
        let midi: Vec<TrackId> = p.tracks.iter().filter(|t| t.armed && p.plays_midi(t.id)).map(|t| t.id).collect();
        let dir = self.record_dir();
        let mut targets = Vec::new();
        for t in self.project.tracks.iter().filter(|t| t.armed && !midi.contains(&t.id)) {
            let Some(input) = &input else {
                self.notice = Some(input_error.clone().map_or("No audio input".into(), |e| format!("No audio input: {e}")));
                continue;
            };
            let channels = input.channels as usize;
            let left = t.input.channel as usize;
            let right = t.input.stereo.then_some(left + 1);
            if right.unwrap_or(left) >= channels {
                self.notice = Some(format!("{} records {}, but the input has {channels} channels", t.name, t.input.label()));
                continue;
            }
            targets.push(RecordTarget { track: t.id, left, right, dir: dir.clone(), name: t.name.clone() });
        }
        if targets.is_empty() && midi.is_empty() {
            return;
        }
        let rate = self.engine.as_ref().map_or(48_000.0, |e| e.sample_rate());
        let frames = |secs: f64| (secs * rate).round() as i64;
        let cursor = self.cursor;
        let (a, b) = self.project.loop_range;
        let looping = (self.project.looping && self.project.has_loop() && cursor < b).then_some((a, b));
        let from = looping.map_or(cursor, |(a, _)| cursor.max(a));
        let lead = self.lead(cursor, true);
        let mut tracks: Vec<TrackId> = targets.iter().map(|t| t.track).collect();
        tracks.extend(&midi);
        let audio = !targets.is_empty();
        let lane = self.project.rate_lane().cloned();
        let speed = (lane.is_some() || (self.play_rate - 1.0).abs() > 1e-4).then(|| daw_engine::Speed { rate: self.play_rate as f64, lane });
        let engine = self.engine.as_mut().expect("checked above");
        if audio && let Err(e) = engine.record(RecordPlan { targets, from: frames(from), looping: looping.map(|(a, b)| (frames(a), frames(b))), speed }) {
            self.notice = Some(format!("Could not record: {e}"));
            return;
        }
        engine.record_midi(!midi.is_empty());
        engine.play_lead(lead);
        self.playing = true;
        self.recording = Some(Rec { from, looping, tracks, midi, audio, cursor, ..Default::default() });
    }

    /// Stop recording; audio items appear once the files are closed.
    pub fn stop_record(&mut self) {
        let Some(r) = self.recording.as_mut().filter(|r| !r.stopping) else { return };
        r.stopping = true;
        let cursor = r.cursor;
        if let Some(e) = self.engine.as_mut() {
            e.stop_recording();
            r.stopped_at = e.feed().pos;
            r.events.extend(e.take_midi());
            e.record_midi(false);
            e.stop();
            e.seek(cursor);
        }
        self.playing = false;
        self.cursor = cursor;
        self.lives.place_playhead(&self.project, self.clock_shown(), cursor, self.bars);
    }

    pub fn record_poll(&mut self) -> bool {
        let Some(engine) = self.engine.as_mut() else { return false };
        let Some(rec) = self.recording.as_ref() else { return false };
        if !rec.stopping {
            return true;
        }
        let rate = engine.sample_rate();
        let done = if rec.audio {
            match engine.recordings() {
                Some(done) => Some(done),
                None => return false,
            }
        } else {
            None
        };
        let overruns = engine.overruns();
        let dropouts = engine.dropouts();
        let rec = self.recording.take().expect("checked above");
        let mut edits = Vec::new();
        match done {
            Some(Ok(list)) => edits.extend(self.audio_edits(list, rate, &rec)),
            Some(Err(e)) => self.notice = Some(format!("Recording failed: {e}")),
            None => {}
        }
        edits.extend(self.midi_edits(&rec, rate));
        let count = edits.len();
        if count > 0 {
            self.edit("Record", Edit::Batch(edits));
            self.notice = Some(if count == 1 { "Recorded 1 track".into() } else { format!("Recorded {count} tracks") });
        }
        if dropouts > 0 {
            self.notice = Some(format!("The audio input dropped samples {dropouts} time(s) while recording; a larger buffer in Options › Audio device may help"));
        }
        if overruns > 0 {
            self.notice = Some(format!("The disk fell behind {overruns} times while recording; the take has gaps"));
        }
        true
    }

    fn midi_edits(&self, rec: &Rec, rate: f64) -> Vec<Edit> {
        if rec.midi.is_empty() {
            return Vec::new();
        }
        let frames = |secs: f64| (secs * rate).round() as i64;
        let from = frames(rec.from);
        let (origin, (position, length), loop_end) = match rec.looping {
            Some((a, b)) => (frames(a), (a, b - a), Some(frames(b))),
            None => (from, (rec.from, (rec.stopped_at - from).max(0) as f64 / rate), None),
        };
        let tempo = &self.project.tempo;
        let zero = tempo.qn_at(origin as f64 / rate);
        let takes = daw_midi::passes(&rec.events, from, rec.stopped_at, loop_end, |f| tempo.qn_at(f as f64 / rate) - zero);
        if takes.is_empty() || length <= 0.0 {
            return Vec::new();
        }
        let mut item = Item::midi(position, length, Vec::new());
        item.takes = takes.into_iter().map(|p| Take { name: "MIDI".into(), source: Source::Midi { notes: p.notes, cc: p.cc, pool: None, expression: p.expression, text: Vec::new(), tempo: None }, ..Take::midi(Vec::new()) }).collect();
        item.active_take = item.takes.len() - 1;
        let Some(item) = self.punched(item, rec) else { return Vec::new() };
        rec.midi
            .iter()
            .filter_map(|&track| {
                let mut item = item.clone();
                let name = self.project.track(track).map(|t| t.name.clone()).unwrap_or_default();
                for take in &mut item.takes {
                    take.name = name.clone();
                }
                self.layered(track, item)
            })
            .collect()
    }

    fn audio_edits(&mut self, list: Vec<Recording>, rate: f64, rec: &Rec) -> Vec<Edit> {
        let mut edits = Vec::new();
        for r in list {
            if r.files.is_empty() || r.length <= 0 {
                for f in &r.files {
                    let _ = std::fs::remove_file(f);
                }
                continue;
            }
            for f in &r.files {
                self.media.request(f);
            }
            let mut item = Item::audio(&r.files[0], r.position as f64 / rate, r.length as f64 / rate);
            if r.real != r.length && r.real > 0 {
                item.rate = r.real as f64 / r.length as f64;
                item.preserve_pitch = self.project.preserve_pitch;
                item.stretch = r.warp.iter().map(|&(at, frame)| daw_core::StretchMarker::new(at as f64 / rate, frame as f64 / rate)).collect();
            }
            item.takes = r.files.iter().map(Take::audio).collect();
            item.active_take = item.takes.len() - 1;
            if let Some(e) = self.punched(item, rec).and_then(|i| self.layered(r.track, i)) {
                edits.push(e);
            }
        }
        edits
    }

    /// With punch on and no loop, only what falls inside the time selection.
    fn punched(&self, mut item: Item, rec: &Rec) -> Option<Item> {
        if !self.settings.record.punch || rec.looping.is_some() {
            return Some(item);
        }
        let Some((a, b)) = self.selection else { return Some(item) };
        let (start, end) = (item.position.max(a), item.end().min(b));
        if end <= start {
            return None;
        }
        item.offset += start - item.position;
        item.position = start;
        item.length = end - start;
        Some(item)
    }

    /// The track's items with `item` recorded over them: added as takes to an item it matches
    /// exactly, as repeated loop recording does, otherwise replacing what it overlaps.
    fn layered(&self, track: TrackId, item: Item) -> Option<Edit> {
        let t = self.project.track(track)?;
        if t.fixed_lanes.is_some() {
            let (items, lanes) = t.record_lanes(item);
            return Some(Edit::Batch(vec![Edit::SetItems { track, items }, Edit::FixedLanes { id: track, lanes: Some(lanes) }]));
        }
        let mut items = Vec::new();
        let mut merged = false;
        for existing in &t.items {
            let same_kind = existing.notes().is_some() == item.notes().is_some();
            if !merged && same_kind && (existing.position - item.position).abs() < 1e-3 && (existing.length - item.length).abs() < 1e-3 && (existing.offset - item.offset).abs() < 1e-3 {
                let mut e = existing.clone();
                e.takes.extend(item.takes.iter().cloned());
                e.active_take = e.takes.len() - 1;
                items.push(e);
                merged = true;
                continue;
            }
            let (start, end) = (item.position, item.end());
            if existing.end() <= start || existing.position >= end {
                items.push(existing.clone());
                continue;
            }
            if existing.position < start
                && let Some((left, _)) = existing.split(start)
            {
                items.push(left);
            }
            if existing.end() > end
                && let Some((_, right)) = existing.split(end)
            {
                items.push(right);
            }
        }
        if !merged {
            items.push(item);
        }
        items.sort_by(|a, b| a.position.total_cmp(&b.position));
        Some(Edit::SetItems { track, items })
    }

    #[cfg(test)]
    fn place_recordings(&mut self, list: Vec<Recording>, rate: f64, rec: Option<Rec>) {
        let rec = rec.expect("tests pass a recording");
        let edits = self.audio_edits(list, rate, &rec);
        if !edits.is_empty() {
            self.edit("Record", Edit::Batch(edits));
        }
    }

    /// The span to draw as recording on an armed track, in seconds.
    pub fn recording_span(&mut self) -> Option<(f64, f64)> {
        let e = self.engine.as_mut()?;
        let r = self.recording.as_mut().filter(|r| !r.stopping)?;
        let rate = e.sample_rate();
        let now = e.secs();
        if !r.midi.is_empty() {
            r.events.extend(e.take_midi());
            r.reader.read(&mut r.notes, &r.events, now, rate);
        }
        if let Some((a, b)) = r.looping {
            return Some((r.from.max(a), b));
        }
        let start = match e.record_start() {
            Some(f) => f as f64 / rate,
            None if r.audio => return None,
            None => r.from,
        };
        Some((start.max(r.from), now.max(r.from)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_show_as_they_are_played_and_a_loop_shows_its_pass() {
        let ev = [(0, [0x90, 60, 100]), (100, [0x91, 64, 90]), (200, [0x80, 60, 0]), (300, [0x90, 64, 0])];
        let notes = live_notes(&ev[..3], 4.5, 100.0);
        assert_eq!(notes, vec![LiveNote { start: 0.0, end: 2.0, pitch: 60 }, LiveNote { start: 1.0, end: 4.5, pitch: 64 }]);
        assert_eq!(live_notes(&ev, 3.0, 100.0)[1], LiveNote { start: 1.0, end: 3.0, pitch: 64 });
        let looped = [(500, [0x90, 60, 100]), (600, [0x80, 60, 0]), (100, [0x90, 67, 100])];
        assert_eq!(live_notes(&looped, 1.5, 100.0), vec![LiveNote { start: 1.0, end: 1.5, pitch: 67 }]);
        let (mut reader, mut notes) = (NoteReader::default(), Vec::new());
        for (k, now) in [(1, 0.5), (3, 4.5), (4, 3.0)] {
            reader.read(&mut notes, &ev[..k], now, 100.0);
            assert_eq!(notes, live_notes(&ev[..k], now, 100.0), "read as they come, the same notes");
        }
    }

    fn rec(looping: Option<(f64, f64)>) -> Option<Rec> {
        Some(Rec { looping, audio: true, stopping: true, ..Default::default() })
    }

    fn one_track() -> (State, TrackId) {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        (s, id)
    }

    fn take(path: &str, position: i64, length: i64, track: TrackId, files: usize) -> Recording {
        Recording { track, files: (0..files).map(|k| PathBuf::from(format!("{path}{k}.wav"))).collect(), position, length, real: length, warp: Vec::new() }
    }

    #[test]
    fn a_take_recorded_at_a_rate_plays_back_lined_up_with_the_timeline() {
        let (mut s, id) = one_track();
        s.project.preserve_pitch = false;
        let fast = Recording { real: 500, ..take("fast", 1000, 1000, id, 1) };
        s.place_recordings(vec![fast], 1000.0, rec(None));
        let item = &s.project.track(id).unwrap().items[0];
        assert_eq!((item.position, item.length), (1.0, 1.0), "it covers the timeline the transport passed");
        assert_eq!((item.rate, item.preserve_pitch), (0.5, false), "half a second of sound plays across it, at the pitch it was sung");
        assert!(item.stretch.is_empty());
        let laned = Recording { real: 1500, warp: vec![(0, 0), (500, 500), (1000, 1500)], ..take("lane", 3000, 1000, id, 1) };
        s.place_recordings(vec![laned], 1000.0, rec(None));
        let item = s.project.track(id).unwrap().items.iter().find(|i| i.position == 3.0).unwrap();
        let warp = daw_core::stretch::Warp::new(&item.stretch, item.rate, 0.0, item.preserve_pitch);
        assert!((warp.source_at(0.5) - 0.5).abs() < 1e-9 && (warp.source_at(1.0) - 1.5).abs() < 1e-9, "stretch markers follow the lane");
    }

    #[test]
    fn recording_on_fixed_lanes_gives_each_pass_a_lane_and_plays_the_last() {
        let (mut s, id) = one_track();
        s.edit("Add", Edit::InsertItem { track: id, index: 0, item: Box::new(Item::audio("old.wav", 0.0, 4.0)) });
        s.toggle_fixed_lanes(id);
        s.place_recordings(vec![take("loop", 1000, 1000, id, 3)], 1000.0, rec(Some((1.0, 2.0))));
        let t = s.project.track(id).unwrap();
        let lanes: Vec<(u16, &str)> = t.items.iter().map(|i| (i.lane, i.take().unwrap().name.as_str())).collect();
        assert_eq!(lanes, [(0, "old"), (1, "loop0"), (2, "loop1"), (3, "loop2")]);
        let f = t.fixed_lanes.as_ref().unwrap();
        assert_eq!(f.lanes.iter().map(|l| l.plays).collect::<Vec<_>>(), [false, false, false, true], "earlier lanes stop playing");
        s.undo();
        assert_eq!(s.project.track(id).unwrap().fixed_lanes.as_ref().unwrap().lanes.len(), 1, "the recording undoes as one");
        s.set_lane_record(id, daw_core::project::LaneRecord::Layers);
        s.place_recordings(vec![take("over", 1000, 1000, id, 1)], 1000.0, rec(None));
        let t = s.project.track(id).unwrap();
        assert!(t.fixed_lanes.as_ref().unwrap().lanes.iter().all(|l| l.plays), "layers play along");
        s.record_into_lane(id, Some(0));
        s.place_recordings(vec![take("in", 3000, 500, id, 1)], 1000.0, rec(None));
        let lane0: Vec<(f64, f64)> = s.project.track(id).unwrap().items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end())).collect();
        assert_eq!(lane0, [(0.0, 3.0), (3.0, 3.5), (3.5, 4.0)], "into the chosen lane, over what's there");
    }

    #[test]
    fn recorded_midi_is_named_after_its_track_and_items_rename() {
        let (mut s, id) = one_track();
        s.edit("Name", Edit::Rename { id, name: "Keys".into() });
        let r = Rec { midi: vec![id], from: 0.0, stopped_at: 48_000, events: vec![(0, [0x90, 60, 100]), (24_000, [0x80, 60, 0])], ..Default::default() };
        let edits = s.midi_edits(&r, 48_000.0);
        assert!(!edits.is_empty());
        s.edit("Record", Edit::Batch(edits));
        let item = &s.project.tracks[0].items[0];
        assert_eq!(item.take().unwrap().name, "Keys");
        let r = crate::media::ItemRef { track: id, index: 0 };
        s.renaming_item = Some(r);
        s.rename = rune_ui::TextEdit::new("  Hook  ".to_string());
        s.finish_item_rename();
        assert_eq!(s.item(r).unwrap().take().unwrap().name, "Hook");
        assert_eq!(s.renaming_item, None);
        s.undo();
        assert_eq!(s.item(r).unwrap().take().unwrap().name, "Keys", "a rename undoes");
    }

    #[test]
    fn recording_over_audio_replaces_it_and_repeated_loops_add_takes() {
        let (mut s, id) = one_track();
        s.edit("Add", Edit::InsertItem { track: id, index: 0, item: Box::new(Item::audio("old.wav", 0.0, 4.0)) });
        s.place_recordings(vec![take("a", 1000, 2000, id, 1)], 1000.0, rec(None));
        let items = &s.project.track(id).unwrap().items;
        let spans: Vec<_> = items.iter().map(|i| (i.position, i.length, i.offset)).collect();
        assert_eq!(spans, vec![(0.0, 1.0, 0.0), (1.0, 2.0, 0.0), (3.0, 1.0, 3.0)]);
        s.place_recordings(vec![take("b", 1000, 2000, id, 2)], 1000.0, rec(Some((1.0, 3.0))));
        let items = &s.project.track(id).unwrap().items;
        assert_eq!(items.len(), 3);
        assert_eq!((items[1].takes.len(), items[1].active_take), (3, 2));
        s.undo();
        assert_eq!(s.project.track(id).unwrap().items[1].takes.len(), 1);
    }

    #[test]
    fn punch_keeps_only_the_time_selection() {
        let (mut s, id) = one_track();
        s.settings.record.punch = true;
        s.selection = Some((1.5, 2.0));
        s.place_recordings(vec![take("p", 1000, 2000, id, 1)], 1000.0, rec(None));
        let i = &s.project.track(id).unwrap().items[0];
        assert_eq!((i.position, i.length, i.offset), (1.5, 0.5, 0.5));
    }
}
