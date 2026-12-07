//! Recording from the transport: which tracks record, where files go, and turning finished
//! recordings into items and takes.

use crate::app::State;
use daw_core::{Edit, Item, Source, Take, TrackId};
use daw_engine::{RecordPlan, RecordTarget, Recording};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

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

/// A stopped take whose files are being played through their tracks' input FX, as REAPER prints
/// them, before it goes in.
pub struct Printing {
    rec: Rec,
    list: Vec<Recording>,
    rate: f64,
    overruns: u64,
    dropouts: u64,
    done: Receiver<Result<(), String>>,
}

/// A track playing nothing but `t`'s input FX at unity, for printing them.
fn input_chain(t: &daw_core::Track) -> daw_core::Track {
    daw_core::Track { fx: t.input_fx.clone(), fx_oversample: t.input_fx_oversample, pan_law: Some(daw_core::strip::PanLaw::Flat), ..daw_core::Track::new(t.id, t.name.clone(), t.color) }
}

/// Play the file at `path` through `track`'s effects and write what comes out back in its place,
/// with as many channels as it had.
fn print(base: &daw_core::Project, mut track: daw_core::Track, path: &Path, rate: u32, catalog: &daw_engine::daw_host::Catalog) -> Result<(), String> {
    let clip = Arc::new(daw_media::load(path, rate, None).map_err(|e| e.to_string())?);
    let secs = clip.secs();
    if secs <= 0.0 {
        return Ok(());
    }
    track.items = vec![Item::audio(path, 0.0, secs)];
    let mut p = base.clone();
    (p.tracks, p.metronome) = (vec![track], false);
    let out = daw_engine::render_range(&p, rate, catalog, |q| (q == path).then(|| clip.clone()), (0.0, secs), 0.0, |_| {});
    let frames = clip.frames().min(out.len() / 2);
    let mono = clip.source_channels == 1;
    let data: Vec<f32> = if mono { out[..frames * 2].iter().step_by(2).copied().collect() } else { out[..frames * 2].to_vec() };
    let tmp = path.with_extension("printing.wav");
    daw_media::write_wav_with(&tmp, rate, &data, if mono { 1 } else { 2 }, daw_media::WavFormat::Float32, &[], &[]).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

impl State {
    /// The work that prints input FX into the files in `list`, for those recorded on tracks with
    /// any playing; none when there are none.
    fn print_job(&self, list: &[Recording]) -> Option<impl FnOnce() -> Result<(), String> + Send + 'static> {
        let jobs: Vec<(PathBuf, daw_core::Track)> = list
            .iter()
            .filter_map(|r| Some((r, self.project.track(r.track).filter(|t| t.input_fx.iter().any(|f| !f.bypass))?)))
            .flat_map(|(r, t)| r.files.iter().map(move |f| (f.clone(), input_chain(t))))
            .collect();
        if jobs.is_empty() {
            return None;
        }
        let base = self.project.with(Vec::new(), daw_core::project::Master::default());
        let (catalog, rate) = (self.catalog.clone(), self.media.rate());
        Some(move || jobs.into_iter().try_for_each(|(path, track)| print(&base, track, &path, rate, &catalog)))
    }

    /// Put a printed take in once its files are done. Returns whether it went in.
    fn printing_poll(&mut self) -> bool {
        let Some(p) = &self.printing else { return false };
        let result = match p.done.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("the printing thread stopped".into()),
        };
        let Some(p) = self.printing.take() else { return false };
        if self.notice.as_deref() == Some("Printing input FX…") {
            self.notice = None;
        }
        self.commit_recording(Some(Ok(p.list)), p.rate, p.rec, p.overruns, p.dropouts);
        if let Err(e) = result {
            self.notice = Some(format!("Couldn't print the input FX ({e}); some takes are dry"));
        }
        true
    }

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
        if self.printing_poll() {
            return true;
        }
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
        let done = match done {
            Some(Ok(list)) => match self.print_job(&list).map(|job| self.on_thread("print input FX", job)) {
                Some(Ok(rx)) => {
                    self.printing = Some(Printing { rec, list, rate, overruns, dropouts, done: rx });
                    self.notice = Some("Printing input FX…".into());
                    return true;
                }
                Some(Err(e)) => {
                    self.notice = Some(format!("Couldn't print the input FX ({e}); the takes are dry"));
                    Some(Ok(list))
                }
                None => Some(Ok(list)),
            },
            other => other,
        };
        self.commit_recording(done, rate, rec, overruns, dropouts);
        true
    }

    /// Put a finished take in as one undo step, with what went wrong while it recorded.
    fn commit_recording(&mut self, done: Option<Result<Vec<Recording>, String>>, rate: f64, rec: Rec, overruns: u64, dropouts: u64) {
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
            self.notice = Some(format!("The audio input dropped samples {dropouts} time(s) while recording; a larger buffer in Preferences > Audio > Audio device settings may help"));
        }
        if overruns > 0 {
            self.notice = Some(format!("The disk fell behind {overruns} times while recording; the take has gaps"));
        }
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
        item.takes = takes.into_iter().map(|p| Take { name: "MIDI".into(), source: Source::Midi { notes: p.notes, cc: p.cc, pool: None, expression: p.expression, text: Vec::new(), tempo: None, length: 0.0 }, ..Take::midi(Vec::new()) }).collect();
        item.active_take = item.takes.len() - 1;
        let beats = item.midi_extent(tempo);
        for k in 0..item.takes.len() {
            item.active_take = k;
            item.set_midi_length(beats);
        }
        item.active_take = item.takes.len() - 1;
        item.looped = self.settings.loop_defaults.recorded;
        let Some(item) = self.punched(item, rec) else { return Vec::new() };
        rec.midi
            .iter()
            .filter_map(|&track| {
                let mut item = item.clone();
                let name = self.midi_take_name(track);
                for take in &mut item.takes {
                    take.name.clone_from(&name);
                }
                self.layered(track, item)
            })
            .collect()
    }

    /// The name REAPER gives a new in-project MIDI take, recorded or drawn: its default
    /// wildcards `$tracknumber-$track-MIDI`, or `$tracknumber-MIDI` on a track with no name.
    pub(crate) fn midi_take_name(&self, track: TrackId) -> String {
        let number = self.project.tracks.iter().position(|t| t.id == track).map_or(0, |i| i + 1);
        match self.project.track(track).map(|t| t.name.trim()).filter(|n| !n.is_empty()) {
            Some(name) => format!("{number:02}-{name}-MIDI"),
            None => format!("{number:02}-MIDI"),
        }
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
            item.looped = self.settings.loop_defaults.recorded;
            let punched = self.punched(item, rec).map(|mut i| {
                if self.settings.loop_defaults.punch_section && self.settings.record.punch && rec.looping.is_none() && self.selection.is_some() && i.loop_section(f64::INFINITY) {
                    i.looped = true;
                }
                i
            });
            if let Some(e) = punched.and_then(|i| self.layered(r.track, i)) {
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
    fn input_fx_are_printed_into_what_was_recorded() {
        let (mut s, id) = one_track();
        let dir = daw_core::scratch::path("daw-print-input-fx");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rate = s.media.rate();
        let (wet, dry) = (dir.join("wet.wav"), dir.join("dry.wav"));
        for path in [&wet, &dry] {
            daw_media::write_wav_with(path, rate, &vec![0.5f32; rate as usize / 2], 1, daw_media::WavFormat::Float32, &[], &[]).unwrap();
        }
        let mut gain = daw_core::Builtin::new("Utility").unwrap();
        gain.set(0, -6.0206);
        s.edit("FX", Edit::SetFx { owner: Some(id.input_chain()), fx: vec![daw_core::FxSlot::builtin(gain)] });
        s.add_track();
        let plain = s.project.tracks.iter().find(|t| t.id != id).unwrap().id;
        let list = vec![Recording { files: vec![wet.clone()], ..take("", 0, 100, id, 0) }, Recording { files: vec![dry.clone()], ..take("", 0, 100, plain, 0) }];
        let job = s.print_job(&list).expect("a track records through input FX");
        job().unwrap();
        let level = |p: &Path| {
            let c = daw_media::load(p, rate, None).unwrap();
            (c.source_channels, c.frame(c.frames() / 2).unwrap()[0])
        };
        let (ch, v) = level(&wet);
        assert_eq!(ch, 1, "a mono take stays mono");
        assert!((v - 0.25).abs() < 1e-3, "the input FX are in the file: {v}");
        assert!((level(&dry).1 - 0.5).abs() < 1e-6, "a track without them records dry");
        s.edit("Bypass", Edit::SetFx { owner: Some(id.input_chain()), fx: vec![daw_core::FxSlot { bypass: true, ..s.project.track(id).unwrap().input_fx[0].clone() }] });
        assert!(s.print_job(&list).is_none(), "bypassed input FX aren't printed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const SR: usize = 48_000;

    /// A burst of `hz` for `frames` at `level`, starting at frame `at` of `buf` (left of each
    /// interleaved pair when `stride` is 2).
    fn burst(buf: &mut [f32], stride: usize, at: usize, frames: usize, hz: f32, level: f32) {
        for i in 0..frames {
            if let Some(s) = buf.get_mut((at + i) * stride) {
                *s += (i as f32 * std::f32::consts::TAU * hz / SR as f32).sin() * level;
            }
        }
    }

    /// Hears a sound start: rising past 0.3 after at least 50 ms under half that, so a
    /// stretcher's smear around a click isn't heard as another.
    struct Ear {
        quiet: usize,
        ready: bool,
    }

    impl Ear {
        fn new() -> Self {
            Ear { quiet: 0, ready: true }
        }

        fn hears(&mut self, v: f32) -> bool {
            let v = v.abs();
            if self.ready && v > 0.3 {
                (self.ready, self.quiet) = (false, 0);
                return true;
            }
            self.quiet = if v > 0.15 { 0 } else { self.quiet + 1 };
            self.ready |= self.quiet >= SR / 20;
            false
        }
    }

    /// Where sounds start in the left of interleaved stereo `buf`, in frames.
    fn onsets(buf: &[f32]) -> Vec<usize> {
        let mut ear = Ear::new();
        buf.chunks(2).enumerate().filter(|(_, f)| ear.hears(f[0])).map(|(i, _)| i).collect()
    }

    fn strength(buf: &[f32], hz: f64) -> f64 {
        let c = 2.0 * (std::f64::consts::TAU * hz / SR as f64).cos();
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for f in buf.chunks(2) {
            let s = f[0] as f64 + c * s1 - s2;
            (s2, s1) = (s1, s);
        }
        (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt()
    }

    /// A take recorded along with a click track, and where its clicks land.
    struct Along {
        item: Item,
        /// The take's clicks on the timeline by the item's rate and stretch markers, in seconds.
        placed: Vec<f64>,
        /// Where they're heard when the project plays back at 1.0x, in seconds.
        played: Vec<f64>,
        /// How strong the playback is at 1 kHz, the pitch they were played at, and at 2 kHz.
        pitch: (f64, f64),
    }

    /// Record a player clicking along with a click track every 0.125 s of timeline while it
    /// plays at `rate` (or the rate lane), playing each click the moment they hear the
    /// backing's, then play the take back at 1.0x.
    fn record_along(keep: bool, rate: f32, lane: Option<daw_core::Lane>) -> Along {
        let dir = daw_core::scratch::path(&format!("daw-along-{keep}-{}", lane.is_some()));
        let (mut s, _) = one_track();
        s.add_track();
        let id = s.project.tracks[1].id;
        s.project.preserve_pitch = keep;
        s.project.metronome = false;
        let mut clicks = vec![0.0f32; SR * 12];
        for k in 0..96 {
            burst(&mut clicks, 1, k * SR / 8, 1_440, 3_000.0, 0.5);
        }
        let clip = std::sync::Arc::new(daw_media::Clip::from_planes("clicks.wav", SR as u32, [clicks.clone(), clicks]));
        s.project.tracks[0].items.push(Item::audio("clicks.wav", 0.0, 12.0));
        if let Some(l) = lane.clone() {
            s.project.master.automation.push(l);
        }
        let (mut engine, mut proc) = daw_engine::Engine::offline(&s.project, SR as u32);
        let c = clip.clone();
        engine.sync(&s.project, move |_| Some(c.clone()));
        engine.set_rate(rate, keep);
        engine.offline_input(&[], 2, None);
        engine.record(RecordPlan { targets: vec![RecordTarget { track: id, left: 0, right: None, dir: dir.clone(), name: "Along".into() }], from: 0, looping: None, speed: Some(daw_engine::Speed { rate: rate as f64, lane }) }).unwrap();
        let began = std::time::Instant::now();
        while !engine.offline_input(&[], 2, None) {
            assert!(began.elapsed().as_secs() < 5, "recording never started");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        engine.play();
        let (mut ear, mut playing) = (Ear::new(), None::<usize>);
        for _ in 0..300 {
            let mut out = vec![0.0; 480 * 2];
            proc.process(&mut out, 2);
            let mut input = vec![0.0; 480 * 2];
            for (i, f) in out.chunks(2).enumerate() {
                if ear.hears(f[0]) {
                    playing = Some(0);
                }
                if let Some(k) = playing {
                    input[i * 2] = (k as f32 * std::f32::consts::TAU * 1_000.0 / SR as f32).sin() * 0.5;
                    playing = (k + 1 < 1_440).then_some(k + 1);
                }
            }
            engine.offline_input(&input, 2, Some(proc.transport().1));
        }
        assert_eq!(engine.record_start(), Some(0));
        engine.stop_recording();
        engine.offline_input(&[], 2, None);
        let list = loop {
            if let Some(r) = engine.recordings() {
                break r.unwrap();
            }
            assert!(began.elapsed().as_secs() < 10, "recording never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        drop((engine, proc));
        s.place_recordings(list, SR as f64, rec(None));
        let item = s.project.track(id).unwrap().items[0].clone();
        let take = std::sync::Arc::new(daw_media::decode(item.audio_path().unwrap(), SR as u32).unwrap());
        let _ = std::fs::remove_dir_all(dir);
        let recorded: Vec<f32> = (0..take.page_count()).filter_map(|i| take.page(i)).flat_map(|p| p.0.iter().copied()).collect();
        let warp = daw_core::stretch::Warp::new(&item.stretch, item.rate, 0.0, item.preserve_pitch);
        let placed = onsets(&recorded).into_iter().map(|f| item.position + warp.pos_at(f as f64 / SR as f64)).collect();
        let mut p = s.project.clone();
        p.master.automation.clear();
        p.tracks[0].mute = true;
        let out = daw_engine::render_range(&p, SR as u32, &s.catalog, |path| Some(if path.ends_with("clicks.wav") { clip.clone() } else { take.clone() }), (0.0, item.end() + 0.5), 0.0, |_| {});
        let played = onsets(&out).into_iter().map(|f| f as f64 / SR as f64).collect();
        Along { item, placed, played, pitch: (strength(&out, 1_000.0), strength(&out, 2_000.0)) }
    }

    /// How far the clicks are from the backing's they were played against, in seconds, past
    /// the first: that one is heard as playback starts, while the stretcher fills.
    fn off_the_grid(at: &[f64]) -> f64 {
        at.iter().skip(1).map(|t| (t - (t * 8.0).round() / 8.0).abs()).fold(0.0, f64::max)
    }

    /// Check a take recorded along at a rate: on the grid where it was played, and played back
    /// at the pitch it was played at, or as tape faster and higher. Kept pitch plays back
    /// through the stretcher, whose 120 ms window smears a click's start earlier by up to about
    /// 6 ms, depending on where it falls among the stretcher's frames.
    fn lines_up(a: &Along, keep: bool, what: &str) {
        assert!(a.placed.len() >= 10 && a.played.len() >= 10, "{what}: {:?} {:?}", a.placed, a.played);
        assert!(off_the_grid(&a.placed) < 0.001, "{what}: each click sits on the backing's it was played against: {:?}", a.placed);
        let slack = if keep { 0.0065 } else { 0.0005 };
        assert!(off_the_grid(&a.played) < slack, "{what}: and is heard there at 1.0x: {:?}", a.played);
        let (low, high) = a.pitch;
        if keep {
            assert!(low > high * 4.0, "{what}: the take keeps the pitch it was played at: {low} at 1 kHz, {high} at 2 kHz");
        } else {
            assert!(high > low * 2.0, "{what}: as tape, played faster is higher: {low} at 1 kHz, {high} at 2 kHz");
        }
    }

    #[test]
    fn a_take_recorded_at_half_speed_sits_where_it_was_played_and_plays_back_twice_as_fast() {
        for keep in [true, false] {
            let a = record_along(keep, 0.5, None);
            assert!((a.item.rate - 2.0).abs() < 1e-9 && a.item.stretch.is_empty(), "keep pitch {keep}: recorded in real time, it plays twice as fast: {}", a.item.rate);
            assert_eq!(a.item.preserve_pitch, keep);
            lines_up(&a, keep, &format!("keep pitch {keep}"));
        }
    }

    #[test]
    fn a_take_recorded_along_a_rate_lane_sits_where_it_was_played() {
        let mut lane = daw_core::Lane::new(daw_core::Target::PlayRate);
        lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.5), daw_core::Point::new(3.0, 1.0)]);
        for keep in [true, false] {
            let a = record_along(keep, 1.0, Some(lane.clone()));
            assert!(!a.item.stretch.is_empty(), "keep pitch {keep}: the lane's changing rate is kept as stretch markers");
            lines_up(&a, keep, &format!("lane, keep pitch {keep}"));
        }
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
    fn recorded_midi_is_named_and_looped_as_reaper_does_and_items_rename() {
        let (mut s, id) = one_track();
        s.edit("Name", Edit::Rename { id, name: "Keys".into() });
        let r = Rec { midi: vec![id], from: 0.0, stopped_at: 48_000, events: vec![(0, [0x90, 60, 100]), (24_000, [0x80, 60, 0])], ..Default::default() };
        s.settings.loop_defaults.midi = true;
        s.settings.loop_defaults.recorded = false;
        let edits = s.midi_edits(&r, 48_000.0);
        assert!(!edits.is_empty());
        s.edit("Record", Edit::Batch(edits));
        let item = &s.project.tracks[0].items[0];
        assert_eq!(item.take().unwrap().name, "01-Keys-MIDI", "REAPER 7.86 names it $tracknumber-$track-MIDI");
        assert!(!item.looped, "recorded MIDI follows the recorded items default, as REAPER's does");
        s.edit("Name", Edit::Rename { id, name: String::new() });
        assert_eq!(s.midi_take_name(id), "01-MIDI");
        s.edit("Name", Edit::Rename { id, name: "Keys".into() });
        let r = crate::media::ItemRef { track: id, index: 0 };
        s.renaming_item = Some(r);
        s.rename = rune_ui::TextEdit::new("  Hook  ".to_string());
        s.finish_item_rename();
        assert_eq!(s.item(r).unwrap().take().unwrap().name, "Hook");
        assert_eq!(s.renaming_item, None);
        s.undo();
        assert_eq!(s.item(r).unwrap().take().unwrap().name, "01-Keys-MIDI", "a rename undoes");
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
