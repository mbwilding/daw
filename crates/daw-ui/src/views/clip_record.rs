//! Recording played notes into a synth clip: overdub passes around its loop, or extending it.
//! Notes wait in red until they're committed, so a pass can be thrown away.

use super::instrument::Inst;
use crate::app::State;
use crate::kit::Gesture;
use daw_core::synthesiser::{CLIP_BEATS, Clip, ClipNote, TICKS};
use daw_engine::Captured;
use schemars::JsonSchema;
use serde::Deserialize;

/// How a recording moves through the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordMode {
    /// Round the loop again and again, adding notes each pass.
    Overdub,
    /// On past the end, lengthening the clip.
    Extend,
}

pub struct ClipRecording {
    pub at: Inst,
    pub clip: usize,
    pub mode: RecordMode,
    /// The clip's position, unwrapped, at stream clock `since` when it starts, after any
    /// quantised wait; `None` until its trigger comes through.
    from: Option<(f64, i64)>,
    trigger: u8,
    held: Vec<(u8, f64, u8)>,
    pub pending: Vec<ClipNote>,
    captured: Vec<Captured>,
}

/// Where unwrapped position `u` plays in `c` while overdubbing: up to the loop's end, then
/// round the loop.
fn wrapped(c: &Clip, u: f64) -> f64 {
    let end = c.end.clamp(1, c.length.max(1)) as f64;
    if u < end {
        return u.max(0.0);
    }
    let start = if c.wrap { c.start.min(c.end.saturating_sub(1)) as f64 } else { 0.0 };
    start + (u - end).rem_euclid((end - start).max(1.0))
}

impl ClipRecording {
    fn ticks_per_frame(c: &Clip, bpm: f64, rate: f64) -> f64 {
        bpm / 60.0 * TICKS as f64 * c.speed.max(0.01) as f64 / rate
    }

    /// Turn captured note messages into pending notes.
    fn take(&mut self, c: &Clip, root: u8, bpm: f64, rate: f64) {
        let tpf = Self::ticks_per_frame(c, bpm, rate);
        for m in std::mem::take(&mut self.captured) {
            let [status, pitch, velocity] = m.message;
            let on = status & 0xF0 == 0x90 && velocity > 0;
            if !m.live {
                if on && pitch == self.trigger && self.from.is_none() {
                    let wait = daw_dsp::synth::sequence::quantise_wait(m.beats, c.quantise as f64, m.playing) * 60.0 / bpm * rate;
                    self.from = Some((daw_dsp::synth::sequence::start_tick(c, m.beats * TICKS as f64), m.clock + wait.round() as i64));
                }
                continue;
            }
            let Some((u0, since)) = self.from else { continue };
            let u = u0 + (m.clock - since) as f64 * tpf;
            if on {
                self.held.retain(|h| h.0 != pitch);
                self.held.push((pitch, u.max(u0), velocity));
            } else if let Some(i) = self.held.iter().position(|h| h.0 == pitch) {
                let (p, began, v) = self.held.swap_remove(i);
                if u > began {
                    self.note(c, root, p, began, u, v);
                }
            }
        }
    }

    fn note(&mut self, c: &Clip, root: u8, pitch: u8, began: f64, ended: f64, velocity: u8) {
        let at = match self.mode {
            RecordMode::Overdub => wrapped(c, began),
            RecordMode::Extend => began,
        };
        let at = at.round().clamp(0.0, (CLIP_BEATS * TICKS - 1) as f64) as u32;
        let length = (ended - began).round().max(1.0) as u32;
        let pitch = (pitch as i32 - root as i32).clamp(i8::MIN as i32, i8::MAX as i32) as i8;
        self.pending.push(ClipNote { at, length, pitch, velocity, muted: false });
    }

    /// Change mode now, carrying on from where the clip is.
    fn switch(&mut self, c: &Clip, mode: RecordMode, clock: Option<i64>, bpm: f64, rate: f64) {
        if let (Some((u0, since)), Some(now)) = (self.from, clock) {
            let u = u0 + (now - since) as f64 * Self::ticks_per_frame(c, bpm, rate);
            let here = if self.mode == RecordMode::Overdub { wrapped(c, u) } else { u };
            let shift = here - u;
            self.held.iter_mut().for_each(|h| h.1 += shift);
            self.from = Some((here, now));
        }
        self.mode = mode;
    }
}

/// `c` with `notes` in it, lengthened to the bar past the last of them.
fn committed(c: &Clip, notes: &[ClipNote]) -> Clip {
    let mut c = c.clone();
    let last = notes.iter().map(|n| n.at + n.length).max().unwrap_or(0);
    if last > c.length {
        c.set_length(last.div_ceil(4 * TICKS) * 4 * TICKS);
    }
    c.notes.extend(notes.iter().copied().filter(|n| n.at < c.length));
    c.sort();
    c
}

impl State {
    fn bpm_now(&mut self) -> f64 {
        let at = self.now();
        self.project.tempo.bpm_at(at)
    }

    /// Start recording into clip `clip` of the Synthesiser at `at`: it plays from its start and
    /// the notes played on MIDI inputs go into it.
    pub fn start_clip_record(&mut self, at: Inst, clip: usize, mode: RecordMode) -> Result<(), String> {
        let syn = self.synthesiser(at).ok_or("that slot isn't a Synthesiser")?;
        if clip >= daw_core::synthesiser::CLIPS {
            return Err("there are 16 clips, from 0".into());
        }
        let trigger = syn.sequencer.key_of(clip);
        let seq_on = syn.sequencer.on;
        if self.clip_record.is_some() {
            self.stop_clip_record();
        }
        if !seq_on {
            self.change_synth(at, "Clips", Gesture::Step, |x| x.sequencer.on = true);
        }
        if !self.project.track(at.track).is_some_and(|t| t.armed || t.monitor) {
            self.edit("Arm", daw_core::Edit::Arm { id: at.track, on: true });
        }
        let Some(e) = self.engine.as_mut() else { return Err("no audio engine".into()) };
        e.capture_notes(Some(at.track));
        if self.synth_playing[clip] {
            e.send_midi(at.track, [0x90, trigger, 100]);
            e.send_midi(at.track, [0x80, trigger, 0]);
        }
        e.send_midi(at.track, [0x90, trigger, 100]);
        e.send_midi(at.track, [0xB0, daw_dsp::synth::RECORD_THROUGH_CC, 127]);
        self.synth_playing[clip] = true;
        self.clip_record = Some(Box::new(ClipRecording { at, clip, mode, from: None, trigger, held: Vec::new(), pending: Vec::new(), captured: Vec::new() }));
        Ok(())
    }

    /// Bring in the notes played since the last frame.
    pub fn clip_record_tick(&mut self) {
        let Some(mut r) = self.clip_record.take() else { return };
        if let Some(e) = self.engine.as_mut() {
            e.take_captured(&mut r.captured);
        }
        let rate = self.engine.as_ref().map_or(48_000.0, |e| e.sample_rate());
        let bpm = self.bpm_now();
        if let Some(syn) = self.synthesiser(r.at) {
            let (c, root) = (syn.sequencer.clips[r.clip].clone(), syn.sequencer.root);
            r.take(&c, root, bpm, rate);
        }
        self.clip_record = Some(r);
    }

    pub fn set_clip_record_mode(&mut self, mode: RecordMode) {
        let Some(mut r) = self.clip_record.take() else { return };
        let clock = self.engine.as_ref().and_then(|e| e.clock_now());
        let rate = self.engine.as_ref().map_or(48_000.0, |e| e.sample_rate());
        let bpm = self.bpm_now();
        if let Some(c) = self.synthesiser(r.at).map(|x| x.sequencer.clips[r.clip].clone()) {
            r.switch(&c, mode, clock, bpm, rate);
        }
        self.clip_record = Some(r);
    }

    /// Put the notes recorded so far into the clip, as one undo step.
    pub fn commit_clip_record(&mut self) -> usize {
        self.clip_record_tick();
        let Some(r) = self.clip_record.as_mut() else { return 0 };
        let notes = std::mem::take(&mut r.pending);
        let (at, k) = (r.at, r.clip);
        if notes.is_empty() {
            return 0;
        }
        let Some(done) = self.synthesiser(at).map(|x| committed(&x.sequencer.clips[k], &notes)) else { return 0 };
        let n = notes.len();
        self.change_synth(at, "Record clip", Gesture::Step, |x| x.sequencer.clips[k] = done);
        n
    }

    /// Throw away the notes recorded since the last commit.
    pub fn undo_clip_record(&mut self) {
        self.clip_record_tick();
        if let Some(r) = self.clip_record.as_mut() {
            r.pending.clear();
            r.held.clear();
        }
    }

    /// Commit what's recorded and stop recording; the clip plays on.
    pub fn stop_clip_record(&mut self) -> usize {
        let n = self.commit_clip_record();
        if let Some(r) = self.clip_record.take()
            && let Some(e) = self.engine.as_mut()
        {
            e.capture_notes(None);
            e.send_midi(r.at.track, [0xB0, daw_dsp::synth::RECORD_THROUGH_CC, 0]);
        }
        n
    }

    /// The notes waiting to be committed to clip `k` at `at`.
    pub fn pending_clip_notes(&self, at: Inst, k: usize) -> &[ClipNote] {
        self.clip_record.as_ref().filter(|r| r.at == at && r.clip == k).map_or(&[], |r| &r.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> Clip {
        let mut c = Clip::default();
        c.set_length(4 * TICKS);
        c.restart = true;
        c
    }

    fn rec(mode: RecordMode) -> ClipRecording {
        ClipRecording { at: Inst { track: daw_core::TrackId(1), slot: 0 }, clip: 0, mode, from: None, trigger: 48, held: Vec::new(), pending: Vec::new(), captured: Vec::new() }
    }

    fn played(r: &mut ClipRecording, c: &Clip, events: &[(i64, bool, [u8; 3])]) {
        r.captured.extend(events.iter().map(|&(clock, live, message)| Captured { clock, live, message, beats: 0.0, playing: false }));
        r.take(c, 60, 120.0, 48_000.0);
    }

    #[test]
    fn notes_land_where_the_clip_was_from_its_start() {
        let c = clip();
        let mut r = rec(RecordMode::Overdub);
        played(&mut r, &c, &[(1000, true, [0x90, 64, 90]), (2000, false, [0x90, 48, 100]), (2000 + 24_000, true, [0x90, 62, 80]), (2000 + 36_000, true, [0x80, 62, 0])]);
        assert_eq!(r.pending, vec![ClipNote { at: TICKS, length: TICKS / 2, pitch: 2, velocity: 80, muted: false }], "a note before the clip started is dropped; half a second at 120 is a beat");
    }

    fn trigger_at(r: &mut ClipRecording, c: &Clip, clock: i64, beats: f64, playing: bool) {
        r.captured.push(Captured { clock, live: false, message: [0x90, 48, 100], beats, playing });
        r.take(c, 60, 120.0, 48_000.0);
    }

    #[test]
    fn a_clip_waiting_for_its_quantised_start_records_from_when_it_starts() {
        let mut c = clip();
        c.quantise = 4.0;
        let mut r = rec(RecordMode::Overdub);
        trigger_at(&mut r, &c, 0, 3.0, true);
        played(&mut r, &c, &[(12_000, true, [0x90, 60, 100]), (24_000 + 24_000, true, [0x80, 60, 0]), (24_000 + 24_000, true, [0x90, 62, 100]), (24_000 + 36_000, true, [0x80, 62, 0])]);
        assert_eq!(r.pending[0], ClipNote { at: 0, length: TICKS, pitch: 0, velocity: 100, muted: false }, "a beat's wait to the bar: a note held into the start begins with the clip");
        assert_eq!(r.pending[1].at, TICKS, "and the clip's first beat is a beat after the bar");
        let mut r = rec(RecordMode::Overdub);
        trigger_at(&mut r, &c, 0, 3.0, false);
        played(&mut r, &c, &[(24_000, true, [0x90, 60, 100]), (36_000, true, [0x80, 60, 0])]);
        assert_eq!(r.pending[0].at, TICKS, "stopped, it starts at once");
    }

    #[test]
    fn a_clip_carrying_on_from_the_song_records_from_where_the_song_put_it() {
        let mut c = clip();
        c.restart = false;
        let mut r = rec(RecordMode::Overdub);
        trigger_at(&mut r, &c, 0, 6.0, true);
        played(&mut r, &c, &[(0, true, [0x90, 60, 100]), (12_000, true, [0x80, 60, 0])]);
        assert_eq!(r.pending[0].at, 2 * TICKS, "beat 6 of the song is beat 2 round a four beat clip");
    }

    #[test]
    fn overdub_wraps_round_the_loop_and_extend_runs_on() {
        let c = clip();
        let five_beats = 5 * 24_000;
        for (mode, at) in [(RecordMode::Overdub, TICKS), (RecordMode::Extend, 5 * TICKS)] {
            let mut r = rec(mode);
            played(&mut r, &c, &[(0, false, [0x90, 48, 100]), (five_beats, true, [0x90, 60, 100]), (five_beats + 12_000, true, [0x80, 60, 0])]);
            assert_eq!(r.pending[0].at, at, "{mode:?}");
        }
        let mut r = rec(RecordMode::Extend);
        played(&mut r, &c, &[(0, false, [0x90, 48, 100]), (five_beats, true, [0x90, 60, 100]), (five_beats + 12_000, true, [0x80, 60, 0])]);
        let done = committed(&c, &r.pending);
        assert_eq!((done.length, done.notes.len()), (8 * TICKS, 1), "extending lengthens the clip to the next bar");
    }

    #[test]
    fn switching_mode_carries_on_from_where_the_clip_is() {
        let c = clip();
        let mut r = rec(RecordMode::Extend);
        played(&mut r, &c, &[(0, false, [0x90, 48, 100])]);
        r.switch(&c, RecordMode::Overdub, Some(5 * 24_000), 120.0, 48_000.0);
        played(&mut r, &c, &[(5 * 24_000, true, [0x90, 60, 100]), (6 * 24_000, true, [0x80, 60, 0])]);
        assert_eq!(r.pending[0], ClipNote { at: TICKS, length: TICKS, pitch: 0, velocity: 100, muted: false });
    }
}
