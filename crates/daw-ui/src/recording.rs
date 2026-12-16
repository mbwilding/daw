//! Recording from the transport: which tracks record, where files go, and turning finished
//! recordings into items and takes.

use crate::app::State;
use daw_core::{Edit, Item, Note, Source, Take, TrackId};
use daw_engine::{RecordPlan, RecordTarget, Recording};
use std::path::PathBuf;

pub use daw_session::live_notes::{LiveNote, NoteReader, live_notes};

#[derive(Clone, Debug, Default)]
pub struct Rec {
    /// Where recorded audio starts counting, in seconds.
    pub from: f64,
    pub looping: Option<(f64, f64)>,
    pub tracks: Vec<TrackId>,
    /// Armed tracks with a MIDI input, recording MIDI.
    pub midi: Vec<TrackId>,
    /// Whether audio is being written, so the files have to be waited for.
    pub audio: bool,
    /// Where the transport returns after a count-in.
    pub cursor: f64,
    pub stopping: bool,
    /// The playhead when recording stopped, in frames.
    pub stopped_at: i64,
    /// The MIDI recorded: where, the port it came in on and the message.
    pub events: Vec<(i64, u32, [u8; 3])>,
    /// The same without their ports, for drawing.
    pub heard: Vec<(i64, [u8; 3])>,
    /// The MIDI played so far, drawn while recording.
    pub notes: Vec<LiveNote>,
    pub reader: NoteReader,
    /// The one random color this pass's takes get, when Preferences ask for it.
    pub color: Option<daw_core::Rgb>,
}

/// MIDI recorded over `span` (seconds), as passes from `zero` quarter notes, played into the
/// MIDI item on `t` where recording started (or the first it overlaps), lengthened to hold it,
/// as `mode` says: added, or replacing the notes and controllers there across the whole span,
/// while a recorded note is held, or from the first recorded note on. None when there's no
/// such item, so a new one is made.
fn played_into(t: &daw_core::Track, takes: &[daw_midi::Played], mode: daw_core::RecordMode, span: (f64, f64), zero: f64, tempo: &daw_core::Tempo) -> Option<Edit> {
    use daw_core::RecordMode;
    let overlaps = |i: &&Item| i.notes().is_some() && i.position < span.1 && i.end() > span.0;
    let k = t.items.iter().position(|i| i.notes().is_some() && i.position <= span.0 && i.end() > span.0).or_else(|| t.items.iter().position(|i| overlaps(&i)))?;
    let mut item = t.items[k].clone();
    item.length = item.length.max(span.1 - item.position);
    let clock = item.note_clock(tempo);
    let at = |qn: f64| clock.qn(tempo.secs_at(zero + qn));
    let pass = if mode == RecordMode::MidiOverdub { takes } else { &takes[takes.len() - 1..] };
    let notes: Vec<Note> = pass.iter().flat_map(|p| &p.notes).map(|n| Note { start: at(n.start), length: at(n.start + n.length) - at(n.start), ..*n }).collect();
    let cc: Vec<daw_core::Cc> = pass.iter().flat_map(|p| &p.cc).map(|c| daw_core::Cc { beat: at(c.beat), ..*c }).collect();
    let whole = (clock.qn(span.0), clock.qn(span.1));
    let replaced: Vec<(f64, f64)> = match mode {
        RecordMode::MidiReplace => vec![whole],
        RecordMode::MidiTouchReplace => notes.iter().map(|n| (n.start, n.start + n.length)).collect(),
        RecordMode::MidiLatchReplace => notes.iter().map(|n| n.start).reduce(f64::min).map(|first| (first, whole.1)).into_iter().collect(),
        _ => Vec::new(),
    };
    let gone = |at: f64| replaced.iter().any(|&(a, b)| at >= a && at < b);
    let (old_notes, old_cc) = item.midi_mut()?;
    old_notes.retain(|n| !gone(n.start));
    old_cc.retain(|c| !gone(c.beat));
    old_notes.extend(notes);
    old_notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    old_cc.extend(cc);
    old_cc.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    let mut items = t.items.clone();
    items[k] = item;
    Some(Edit::SetItems { track: t.id, items })
}

impl State {
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The invalidated engine keeps its reopen flag until it is replaced.
    /// The recording writer still belongs to it while the last buffers drain.
    pub(crate) fn recover_audio(&mut self) {
        if self.is_recording() {
            self.stop_record();
            self.notice = Some("Audio device disconnected. Finishing the recording…".into());
            return;
        }
        if self.playing { self.stop(); }
        self.restart_audio();
    }

    pub fn toggle_record(&mut self) {
        if self.recording.as_ref().is_some_and(|r| !r.stopping) { self.stop() } else { self.start_record() }
    }

    pub(crate) fn record_dir(&self) -> PathBuf {
        match self.path.as_ref().and_then(|p| p.parent()) {
            Some(dir) => dir.join("Audio"),
            None => crate::dirs::projects(),
        }
    }

    pub fn start_record(&mut self) {
        if self.recording.is_some() || self.project_io.loading() {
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
        let recording = |t: &&daw_core::Track| t.armed && t.record_mode != daw_core::RecordMode::Disabled;
        let midi: Vec<TrackId> = p.tracks.iter().filter(recording).filter(|t| t.input.is_midi()).map(|t| t.id).collect();
        let dir = self.record_dir();
        let mut targets = Vec::new();
        for t in self.project.tracks.iter().filter(recording) {
            let Some((left, stereo)) = t.input.audio() else { continue };
            let Some(input) = &input else {
                self.notice = Some(input_error.clone().map_or("No audio input".into(), |e| format!("No audio input: {e}")));
                continue;
            };
            let channels = input.channels as usize;
            let right = stereo.then_some(left + 1);
            if right.unwrap_or(left) >= channels {
                self.notice = Some(format!("{} records {}, but the input has {channels} channels", t.name, t.input.label()));
                continue;
            }
            let printed = t.input_fx.iter().any(|f| !f.bypass);
            targets.push(RecordTarget { track: t.id, left, right, dir: dir.clone(), name: t.name.clone(), printed });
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
        let speed = (lane.is_some() || (self.play_rate - 1.0).abs() > 1e-4).then_some(daw_engine::Speed { rate: self.play_rate as f64, lane });
        let engine = self.engine.as_mut().expect("checked above");
        if audio && let Err(e) = engine.record(RecordPlan { targets, from: frames(from), looping: looping.map(|(a, b)| (frames(a), frames(b))), speed }) {
            self.notice = Some(format!("Could not record: {e}"));
            return;
        }
        engine.record_midi(!midi.is_empty());
        engine.play_lead(lead);
        crate::views::piano::expression::stop(self);
        self.playing = true;
        let color = self.settings.color_recording_pass.then(|| self.random_color());
        self.recording = Some(Rec { from, looping, tracks, midi, audio, cursor, color, ..Default::default() });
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
        let dropouts = engine.recording_dropouts();
        let rec = self.recording.take().expect("checked above");
        self.commit_recording(done, rate, rec, overruns, dropouts);
        true
    }

    /// Put a finished take in as one undo step, with what went wrong while it recorded.
    fn commit_recording(&mut self, done: Option<Result<Vec<Recording>, String>>, rate: f64, rec: Rec, overruns: u64, dropouts: u64) {
        let mut edits = Vec::new();
        let mut files = Vec::new();
        if dropouts == 0 && overruns == 0
            && let Some(Ok(list)) = &done {
            files.extend(list.iter().filter(|r| self.timing_enabled(r.track)).flat_map(|r| r.files.iter().cloned().enumerate().map(move |(pass, path)| (r.track, pass, path))));
        }
        match done {
            Some(Ok(list)) => edits.extend(self.audio_edits(list, rate, &rec)),
            Some(Err(e)) => self.notice = Some(format!("Recording failed: {e}")),
            None => {}
        }
        edits.extend(self.midi_edits(&rec, rate));
        let count = edits.len();
        if count > 0 {
            self.edit("Record", Edit::Batch(edits));
            if !files.is_empty() { self.queue_guitar_timing(files); }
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
        rec.midi.iter().filter_map(|&track| self.midi_edit(rec, rate, track)).collect()
    }

    /// What `track` recorded of the MIDI its input hears: a new item, or played into the MIDI
    /// item where recording started as its record mode says.
    fn midi_edit(&self, rec: &Rec, rate: f64, track: TrackId) -> Option<Edit> {
        let t = self.project.track(track)?;
        let mut ranges = std::collections::HashMap::new();
        let events: Vec<(i64, [u8; 3])> = rec.events.iter().filter(|(_, port, m)| t.input.hears_midi(*port, m[0])).map(|&(f, port, m)| {
            let range = *ranges.entry(port).or_insert_with(|| self.settings.mpe.recording_range(port));
            (f, daw_core::expression::device_input(m, range))
        }).collect();
        let frames = |secs: f64| (secs * rate).round() as i64;
        let from = frames(rec.from);
        let (origin, (position, length), loop_end) = match rec.looping {
            Some((a, b)) => (frames(a), (a, b - a), Some(frames(b))),
            None => (from, (rec.from, (rec.stopped_at - from).max(0) as f64 / rate), None),
        };
        let tempo = &self.project.tempo;
        let zero = tempo.qn_at(origin as f64 / rate);
        let takes = daw_midi::passes(&events, from, rec.stopped_at, loop_end, |f| tempo.qn_at(f as f64 / rate) - zero);
        if takes.is_empty() || length <= 0.0 {
            return None;
        }
        if t.record_mode.into_midi()
            && let Some(edit) = played_into(t, &takes, t.record_mode, (position, position + length), zero, tempo)
        {
            return Some(edit);
        }
        let mut item = Item::midi(position, length, Vec::new());
        item.takes = takes.into_iter().map(|p| Take { name: "MIDI".into(), source: Source::Midi { notes: p.notes, cc: p.cc, pool: None, expression: p.expression, text: Vec::new(), tempo: None, length: 0.0 }, color: rec.color, ..Take::midi(Vec::new()) }).collect();
        item.active_take = item.takes.len() - 1;
        let beats = item.midi_extent(tempo);
        for k in 0..item.takes.len() {
            item.active_take = k;
            item.set_midi_length(beats);
        }
        item.active_take = item.takes.len() - 1;
        item.looped = self.settings.loop_defaults.recorded;
        let mut item = daw_session::recording::punched(item, self.punch_range(rec))?;
        let name = self.midi_take_name(track);
        for take in &mut item.takes {
            take.name.clone_from(&name);
        }
        daw_session::recording::layered(&self.project, track, item)
    }

    /// Default filename pattern for a new recorded or drawn MIDI take. Use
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
            let track = r.track;
            let Some(item) = r.into_item(rate, self.project.preserve_pitch, rec.color, self.settings.loop_defaults.recorded) else { continue };
            let punched = daw_session::recording::punched(item, self.punch_range(rec)).map(|mut i| {
                if self.settings.loop_defaults.punch_section && self.settings.record.punch && rec.looping.is_none() && self.selection.is_some() && i.loop_section(f64::INFINITY) {
                    i.looped = true;
                }
                i
            });
            if let Some(e) = punched.and_then(|i| daw_session::recording::layered(&self.project, track, i)) {
                edits.push(e);
            }
        }
        edits
    }

    fn punch_range(&self, rec: &Rec) -> Option<(f64, f64)> {
        self.selection.filter(|_| self.settings.record.punch && rec.looping.is_none())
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
            let at = r.events.len();
            r.events.extend(e.take_midi());
            r.heard.extend(r.events[at..].iter().map(|&(f, _, m)| (f, m)));
            r.reader.read(&mut r.notes, &r.heard, now, rate);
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
    fn device_loss_finalizes_the_take_before_replacing_the_engine() {
        let mut s = State::new();
        let (engine, _processor) = daw_engine::Engine::offline(&s.project, 48000);
        s.engine = Some(engine);
        s.playing = true;
        s.recording = Some(Rec { cursor: 2.5, ..Default::default() });
        s.recover_audio();
        assert!(s.recording.as_ref().unwrap().stopping);
        assert!(!s.playing);
        assert_eq!(s.cursor, 2.5);
        assert!(s.record_poll());
        assert!(!s.is_recording());
    }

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
        engine.record(RecordPlan { targets: vec![RecordTarget { track: id, left: 0, right: None, dir: dir.clone(), name: "Along".into(), printed: false }], from: 0, looping: None, speed: Some(daw_engine::Speed { rate: rate as f64, lane }) }).unwrap();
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
    fn recording_applies_the_input_device_bend_range_after_channel_filtering() {
        for range in [0, 12, 48] {
            let (mut s, id) = one_track();
            s.edit("Input", Edit::SetInput { id, input: daw_core::Input::Midi { device: Some("Keys".into()), channel: 2 } });
            let port = daw_core::midi_port_key("Keys");
            s.settings.mpe.inputs.insert("Keys".into(), range);
            let r = Rec { midi: vec![id], stopped_at: 48_000, events: vec![
                (0, port, [0x91, 60, 100]), (120, port, [0xE1, 0, 96]),
                (200, port, [0xD1, 100, 0]), (24000, port, [0x81, 60, 0])
            ], ..Default::default() };
            let edits = s.midi_edits(&r, 48_000.);
            s.edit("Record", Edit::Batch(edits));
            let item = &s.project.tracks[0].items[0];
            let curves = item.expression();
            if range == 0 {
                assert!(curves.is_empty());
            } else {
                let pitch = curves.iter().find(|e| e.kind == daw_core::Expr::Pitch).unwrap();
                assert_eq!(pitch.points[0].value, f32::from(range) / 2.);
                assert!(curves.iter().any(|e| e.kind == daw_core::Expr::Pressure));
            }
        }
    }

    #[test]
    fn recorded_midi_is_named_and_looped_as_rpp_does_and_items_rename() {
        let (mut s, id) = one_track();
        s.edit("Name", Edit::Rename { id, name: "Keys".into() });
        s.edit("Input", Edit::SetInput { id, input: daw_core::Input::Midi { device: None, channel: 0 } });
        let r = Rec { midi: vec![id], from: 0.0, stopped_at: 48_000, events: vec![(0, 0, [0x90, 60, 100]), (24_000, 0, [0x80, 60, 0])], ..Default::default() };
        s.settings.loop_defaults.midi = true;
        s.settings.loop_defaults.recorded = false;
        let edits = s.midi_edits(&r, 48_000.0);
        assert!(!edits.is_empty());
        s.edit("Record", Edit::Batch(edits));
        let item = &s.project.tracks[0].items[0];
        assert_eq!(item.take().unwrap().name, "01-Keys-MIDI", "the host names it $tracknumber-$track-MIDI");
        assert!(!item.looped, "recorded MIDI follows the recorded items default");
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
    fn a_track_records_only_the_midi_its_input_hears_and_the_midi_modes_play_into_the_item_there() {
        let (mut s, id) = one_track();
        let keys = daw_core::midi_port_key("Keys");
        s.edit("Input", Edit::SetInput { id, input: daw_core::Input::Midi { device: Some("Keys".into()), channel: 1 } });
        let note = |at: i64, len: i64, port: u32, status: u8, pitch: u8| [(at, port, [status, pitch, 100]), (at + len, port, [status - 0x10, pitch, 0])];
        let mut events: Vec<(i64, u32, [u8; 3])> = [note(0, 12_000, keys, 0x90, 60), note(0, 12_000, daw_core::midi_port_key("Pads"), 0x90, 61), note(0, 12_000, keys, 0x91, 62)].concat();
        events.sort_by_key(|e| e.0);
        let r = Rec { midi: vec![id], from: 1.0, stopped_at: 96_000, events: events.iter().map(|&(f, p, m)| (f + 48_000, p, m)).collect(), ..Default::default() };
        s.edit("Record", Edit::Batch(s.midi_edits(&r, 48_000.0)));
        let pitches = |s: &State| s.project.tracks[0].items.iter().flat_map(|i| i.notes().unwrap_or_default().iter().map(|n| n.pitch)).collect::<Vec<_>>();
        assert_eq!(pitches(&s), [60], "another port and another channel aren't recorded");
        let existing: Vec<Note> = [(0.25, 40), (1.5, 41), (2.2, 42), (2.7, 43)].map(|(start, pitch)| Note { start, length: 0.1, pitch, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }).into();
        let late = Rec { events: note(24_000, 12_000, keys, 0x90, 72).iter().map(|&(f, p, m)| (f + 48_000, p, m)).collect(), ..r.clone() };
        for (mode, want) in [
            (daw_core::RecordMode::MidiOverdub, vec![40, 41, 42, 43, 72]),
            (daw_core::RecordMode::MidiReplace, vec![40, 72]),
            (daw_core::RecordMode::MidiTouchReplace, vec![40, 41, 43, 72]),
            (daw_core::RecordMode::MidiLatchReplace, vec![40, 41, 72]),
        ] {
            s.edit("Items", Edit::SetItems { track: id, items: vec![Item::midi(0.5, 1.0, existing.clone())] });
            s.edit("Mode", Edit::SetRecordMode { id, mode });
            s.edit("Record", Edit::Batch(s.midi_edits(&late, 48_000.0)));
            let mut got = pitches(&s);
            got.sort();
            assert_eq!(got, want, "{mode:?}");
        }
        let item = &s.project.tracks[0].items[0];
        assert!((item.end() - 2.0).abs() < 1e-9, "the item grows to hold the take: {}", item.end());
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
    #[ignore = "requires DAW_QA_RPP and a new DAW_QA_OUTPUT directory"]
    fn imported_guitar_session_round_trip() {
        use daw_core::{gather::MediaMode, settings::GuitarTiming};
        let source = PathBuf::from(std::env::var_os("DAW_QA_RPP").unwrap());
        let dir = PathBuf::from(std::env::var_os("DAW_QA_OUTPUT").unwrap());
        std::fs::create_dir(&dir).unwrap();
        let mut s = State::new();
        let original = daw_session::open(&source).unwrap();
        assert!(original.missing.is_empty(), "{:?}", original.missing);
        assert!(original.path.is_none());
        s.project = original.project;
        let n = s.project.tracks.len();
        s.guitar_template();
        let id = s.project.tracks[n].id;
        s.toggle_fixed_lanes(id);
        s.settings.record.guitar_timing = GuitarTiming::SurgicalApply;
        let recording = take(dir.join("pass").to_str().unwrap(), 0, 96000, id, 2);
        for (path, offset) in recording.files.iter().zip([-400i32, 400]) {
            let mut x = vec![0.0; 96000];
            for k in 1..8 {
                let start = (k * 12000 + offset) as usize;
                for (j, v) in x[start..start+5000].iter_mut().enumerate() {
                    *v = (0.09 * j as f32).sin() * (-0.001 * j as f32).exp() * 0.3;
                }
            }
            daw_media::write_wav_with(path, 48000, &x, 1, daw_media::WavFormat::Float32, &[], &[]).unwrap();
            s.media.insert(std::sync::Arc::new(daw_media::Clip::from_planes(path.clone(), 48000, [x.clone(), x])));
        }
        s.commit_recording(Some(Ok(vec![recording])), 48000.0, rec(Some((0.0, 2.0))).unwrap(), 0, 0);
        for _ in 0..1000 {
            s.timing_poll();
            if s.project.tracks[n].items.iter().all(|i| !i.stretch.is_empty()) { break }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let items = &s.project.tracks[n].items;
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| !i.stretch.is_empty()), "{:?}", s.notice);
        let lane = items[1].lane;
        s.comp_swipe(id, lane, (0.5, 1.5));
        assert_eq!(s.project.tracks[n].fixed_lanes.as_ref().unwrap().comp.len(), 1);
        let path = dir.join("Roundtrip.daw");
        daw_session::write(s.project.clone(), path.clone(), MediaMode::Leave).unwrap();
        s.project.tracks[n+1].volume_db = -12.0;
        daw_session::write(s.project.clone(), path.clone(), MediaMode::Leave).unwrap();
        let reopened = daw_session::open(&path).unwrap();
        assert!(reopened.missing.is_empty());
        assert_eq!(reopened.project.tracks.len(), n+2);
        for (a,b) in s.project.tracks.iter().zip(&reopened.project.tracks) {
            assert!(a.fx == b.fx && a.automation == b.automation, "FX or automation changed on track {:?}", a.id);
        }
        assert_eq!(reopened.project.tracks[n].items, s.project.tracks[n].items);
        assert_eq!(reopened.project.tracks[n+1].volume_db, -12.0);
        let previous = std::fs::read_dir(daw_session::versions::folder(&path)).unwrap().next().unwrap().unwrap().path();
        let recovered = daw_session::open(&previous).unwrap();
        assert!(recovered.path.is_none() && recovered.missing.is_empty());
        assert_eq!(recovered.project.tracks[n+1].volume_db, 0.0);
        assert_eq!(recovered.project.tracks[n].items, reopened.project.tracks[n].items);
    }

    #[test]
    fn guitar_auto_edit_corrects_each_loop_pass_independently_and_undo_keeps_the_recording() {
        use daw_core::settings::GuitarTiming;
        for (fixed, mode) in [(false, GuitarTiming::Apply), (true, GuitarTiming::Apply),
                              (false, GuitarTiming::SurgicalApply), (true, GuitarTiming::SurgicalApply)] {
            let (mut s, id) = one_track();
            s.settings.record.guitar_timing = mode;
            let mut old = Item::audio("old.wav", 0.0, 2.0);
            old.stretch.push(daw_core::StretchMarker::new(0.5, 0.52));
            s.edit("Add", Edit::InsertItem { track: id, index: 0, item: Box::new(old) });
            if fixed { s.toggle_fixed_lanes(id); }
            let recording = take("di", 0, 96000, id, 2);
            for (path, delta) in recording.files.iter().zip([-480, 480]) {
                let mut x = vec![0.0; 96000];
                for k in 1..8 {
                    let start = (12000 * k + delta) as usize;
                    for (j, v) in x[start..start+6000].iter_mut().enumerate() {
                        *v = (0.09 * j as f32).sin() * (-0.001 * j as f32).exp() * 0.5;
                    }
                }
                s.media.insert(std::sync::Arc::new(daw_media::Clip::from_planes(path.clone(), 48000, [x.clone(), x])));
            }
            s.commit_recording(Some(Ok(vec![recording])), 48000.0, rec(Some((0.0, 2.0))).unwrap(), 0, 0);
            let before = s.project.clone();
            for _ in 0..500 {
                s.timing_poll();
                if s.project != before { break }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let track = s.project.track(id).unwrap();
            if !fixed { assert_eq!(track.items[0].active_take, 2); }
            for k in 0..3 {
                let mut it = track.items[if fixed { k } else { 0 }].clone();
                if !fixed { it.select_take(k); }
                if k == 0 {
                    assert_eq!(it.stretch, [daw_core::StretchMarker::new(0.5, 0.52)]);
                } else {
                    let original = if k == 1 { 0.49 } else { 0.51 };
                    let warp = it.warp().unwrap_or_else(|| panic!("pass {k}, fixed {fixed}, {:?}", s.notice));
                    let corrected = warp.pos_at(original);
                    let remaining = if mode == GuitarTiming::SurgicalApply { 0.0 } else { 0.25 };
                    assert!((corrected - (0.5 + remaining * (original - 0.5))).abs() < 0.002, "{k} {corrected}");
                }
            }
            s.undo();
            assert_eq!(s.project, before);
        }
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
