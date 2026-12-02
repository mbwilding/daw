//! Recording from the transport: which tracks record, where files go, and turning finished
//! recordings into items and takes.

use crate::app::State;
use daw_core::{Edit, Item, Note, Take, TrackId};
use daw_engine::{RecordPlan, RecordTarget, Recording};
use std::path::PathBuf;

#[derive(Clone, Debug)]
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
}

/// Turn note ons and offs into notes, one list per loop pass, in beats from `origin`. Without
/// a loop there is one pass ending at `end`; with one, the playhead jumping back starts a new
/// pass and notes still held close at the loop end.
pub fn passes(events: &[(i64, [u8; 3])], from: i64, origin: i64, end: i64, loop_end: Option<i64>, frames_per_beat: f64) -> Vec<Vec<Note>> {
    let mut passes = vec![Vec::new()];
    let mut held: [Option<(i64, u8)>; 128] = [None; 128];
    let mut last = i64::MIN;
    let beats = |f: i64| (f - origin) as f64 / frames_per_beat;
    let close = |notes: &mut Vec<Note>, held: &mut [Option<(i64, u8)>; 128], at: i64| {
        for (pitch, h) in held.iter_mut().enumerate() {
            if let Some((start, velocity)) = h.take()
                && at > start
            {
                notes.push(Note { start: beats(start), length: (at - start) as f64 / frames_per_beat, pitch: pitch as u8, velocity });
            }
        }
    };
    for &(frame, [status, pitch, velocity]) in events {
        if let Some(b) = loop_end
            && frame < last
        {
            close(passes.last_mut().expect("one pass"), &mut held, b);
            passes.push(Vec::new());
        }
        last = frame;
        if frame < from && passes.len() == 1 {
            continue;
        }
        let pitch = (pitch & 0x7F) as usize;
        let on = status & 0xF0 == 0x90 && velocity > 0;
        if let Some((start, v)) = held[pitch].take()
            && frame > start
        {
            passes.last_mut().expect("one pass").push(Note { start: beats(start), length: (frame - start) as f64 / frames_per_beat, pitch: pitch as u8, velocity: v });
        }
        if on {
            held[pitch] = Some((frame, velocity & 0x7F));
        }
    }
    close(passes.last_mut().expect("one pass"), &mut held, loop_end.unwrap_or(end));
    for p in &mut passes {
        p.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    }
    passes.retain(|p| !p.is_empty());
    passes
}

impl State {
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn toggle_record(&mut self) {
        if self.recording.as_ref().is_some_and(|r| !r.stopping) { self.stop() } else { self.start_record() }
    }

    fn record_dir(&self) -> PathBuf {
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
        let midi: Vec<TrackId> = self.project.tracks.iter().filter(|t| t.armed && t.instrument.is_some()).map(|t| t.id).collect();
        let dir = self.record_dir();
        let mut targets = Vec::new();
        for t in self.project.tracks.iter().filter(|t| t.armed && t.instrument.is_none()) {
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
        let looping = (self.project.looping && b > a && cursor < b).then_some((a, b));
        let from = looping.map_or(cursor, |(a, _)| cursor.max(a));
        let start = if self.settings.record.count_in { (cursor - self.project.tempo.bar_secs()).max(0.0) } else { cursor };
        let mut tracks: Vec<TrackId> = targets.iter().map(|t| t.track).collect();
        tracks.extend(&midi);
        let audio = !targets.is_empty();
        let engine = self.engine.as_mut().expect("checked above");
        if audio && let Err(e) = engine.record(RecordPlan { targets, from: frames(from), looping: looping.map(|(a, b)| (frames(a), frames(b))) }) {
            self.notice = Some(format!("Could not record: {e}"));
            return;
        }
        engine.record_midi(!midi.is_empty());
        if start != cursor {
            engine.seek(start);
        }
        engine.play();
        self.playing = true;
        self.recording = Some(Rec { from, looping, tracks, midi, audio, cursor, stopping: false, stopped_at: 0, events: Vec::new() });
    }

    /// Stop recording; audio items appear once the files are closed.
    pub fn stop_record(&mut self) {
        let Some(r) = self.recording.as_mut().filter(|r| !r.stopping) else { return };
        r.stopping = true;
        let cursor = r.cursor;
        if let Some(e) = self.engine.as_mut() {
            e.stop_recording();
            r.stopped_at = e.feed().pos;
            r.events = e.take_midi();
            e.record_midi(false);
            e.stop();
            e.seek(cursor);
        }
        self.playing = false;
        self.cursor = cursor;
        self.lives.place_playhead(&self.project, cursor, self.bars);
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
        let per_beat = self.project.tempo.beat_secs() * rate;
        let from = frames(rec.from);
        let (origin, (position, length), loop_end) = match rec.looping {
            Some((a, b)) => (frames(a), (a, b - a), Some(frames(b))),
            None => (from, (rec.from, (rec.stopped_at - from).max(0) as f64 / rate), None),
        };
        let takes = passes(&rec.events, from, origin, rec.stopped_at, loop_end, per_beat);
        if takes.is_empty() || length <= 0.0 {
            return Vec::new();
        }
        let mut item = Item::midi(position, length, Vec::new());
        item.takes = takes.into_iter().map(Take::midi).collect();
        item.active_take = item.takes.len() - 1;
        let Some(item) = self.punched(item, rec) else { return Vec::new() };
        rec.midi.iter().filter_map(|&track| self.layered(track, item.clone())).collect()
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
        let r = self.recording.as_ref().filter(|r| !r.stopping)?;
        if let Some((a, b)) = r.looping {
            return Some((r.from.max(a), b));
        }
        let e = self.engine.as_mut()?;
        let rate = e.sample_rate();
        let start = e.record_start()? as f64 / rate;
        Some((start.max(r.from), e.secs().max(r.from)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(looping: Option<(f64, f64)>) -> Option<Rec> {
        Some(Rec { from: 0.0, looping, tracks: Vec::new(), midi: Vec::new(), audio: true, cursor: 0.0, stopping: true, stopped_at: 0, events: Vec::new() })
    }

    fn one_track() -> (State, TrackId) {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        (s, id)
    }

    fn take(path: &str, position: i64, length: i64, track: TrackId, files: usize) -> Recording {
        Recording { track, files: (0..files).map(|k| PathBuf::from(format!("{path}{k}.wav"))).collect(), position, length }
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

    #[test]
    fn played_notes_become_one_take_per_loop_pass() {
        let ev = |f: i64, on: bool, p: u8| (f, [if on { 0x90 } else { 0x80 }, p, if on { 100 } else { 0 }]);
        let events = vec![ev(50, true, 60), ev(100, true, 60), ev(150, false, 60), ev(390, true, 64), ev(20, false, 64), ev(40, true, 67), ev(90, false, 67)];
        let p = passes(&events, 100, 0, 0, Some(400), 100.0);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].iter().map(|n| (n.start, n.length, n.pitch)).collect::<Vec<_>>(), vec![(1.0, 0.5, 60), (3.9, 0.1, 64)]);
        assert_eq!(p[1].iter().map(|n| (n.start, n.length, n.pitch)).collect::<Vec<_>>(), vec![(0.4, 0.5, 67)]);
        let once = passes(&[ev(200, true, 48)], 100, 100, 500, None, 100.0);
        assert_eq!((once[0][0].start, once[0][0].length), (1.0, 3.0));
    }

}
