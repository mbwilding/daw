//! Transport gestures and the edit cursor. Playback decisions live in daw-session.
use super::State;
use daw_core::{Edit, settings::Clicked};

#[derive(Default)]
pub(super) struct TapTempo {
    times: std::collections::VecDeque<std::time::Instant>,
    depth: usize,
    revision: u64,
}

impl State {
    pub fn set_playing(&mut self, on: bool) {
        if !on && self.is_recording() {
            return self.stop_record();
        }
        let pause_at = (!on && self.playing).then(|| self.display_position());
        if on && self.project_io.loading() { return; }
        if let Some(e) = self.engine.as_mut() {
            if on { e.play() } else { e.pause() }
        }
        self.playing = on;
        if !on {
            self.finish_automation();
            // The engine can already be several plugin buffers ahead of what was heard.
            // Establish the same return point for the gray cursor and the next Space.
            if let Some(at) = pause_at { self.seek(at); }
        }
    }

    /// The edit that sets the tempo change in force at the edit cursor (or the start) to `bpm`.
    pub fn tempo_here(&self, bpm: f64) -> Edit {
        let mut t = self.project.tempo.clone();
        let qn = t.qn_at(self.cursor);
        let mut points: Vec<_> = t.points().collect();
        let index = points.iter().take_while(|p| p.at <= qn).count().saturating_sub(1);
        if let Some(p) = points.get_mut(index) {
            p.value = bpm;
        }
        t.set_points(points);
        self.tempo_edit(t, &self.project.tempo)
    }

    pub(crate) fn enter_signature(&mut self, value: &str, at: f64) {
        let sig = value.split_once('/').and_then(|(a, b)| Some((a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?)));
        match sig {
            Some((num, den)) if num > 0 && den > 0 => self.set_signature(at, Some((num, den))),
            _ => self.notice = Some("Enter a time signature such as 7/8".into()),
        }
    }

    /// A ruler click inserts a point. The transport edits the active point instead.
    pub(crate) fn enter_bpm(&mut self, value: &str, at: Option<f64>) {
        use daw_core::tempo::{MIN_BPM, MAX_BPM};
        let Some(bpm) = value.parse::<f64>().ok().filter(|v| (MIN_BPM..=MAX_BPM).contains(v)) else {
            self.notice = Some(format!("Enter a tempo from {MIN_BPM} to {MAX_BPM} BPM"));
            return;
        };
        let Some(qn) = at else {
            self.edit("Tempo", self.tempo_here(bpm));
            return;
        };
        let mut t = self.project.tempo.clone();
        let mut points: Vec<_> = t.points().collect();
        if let Some(point) = points.iter_mut().find(|p| (p.at - qn).abs() < 1e-9) {
            point.value = bpm;
        } else {
            points.push(daw_core::Point::new(qn, bpm).shaped(daw_core::Shape::Square));
        }
        t.set_points(points);
        self.edit("Set tempo marker", self.tempo_edit(t, &self.project.tempo));
    }

    /// Play at the requested speed, kept to the transport range and to hundredths.
    pub fn set_play_rate(&mut self, rate: f32) {
        self.play_rate = ((rate.clamp(daw_engine::MIN_RATE, daw_engine::MAX_RATE) * 100.0).round() / 100.0).clamp(daw_engine::MIN_RATE, daw_engine::MAX_RATE);
    }

    /// Keep the pitch when the play rate changes, or let it follow as tape does.
    pub fn toggle_preserve_pitch(&mut self) {
        let on = !self.project.preserve_pitch;
        self.edit(if on { "Preserve pitch" } else { "Pitch follows the play rate" }, Edit::PreservePitch { on });
    }

    /// The play rate heard at `secs`: the master's play rate lane where it has one, otherwise
    /// the transport's.
    pub fn rate_at(&self, secs: f64) -> f64 {
        self.project.rate_lane().and_then(|l| l.value_at(secs)).unwrap_or(self.play_rate as f64)
    }

    /// REAPER's tap tempo: the tempo at the edit cursor follows the last few taps, a pause of
    /// two seconds starting again, the whole run one undo step.
    pub fn tap_tempo(&mut self) {
        self.tap_tempo_at(std::time::Instant::now());
    }

    pub fn tap_tempo_at(&mut self, now: std::time::Instant) {
        let TapTempo { times: taps, depth, revision } = &mut self.taps;
        if *revision != self.history.revision() || taps.back().is_some_and(|&t| now.duration_since(t).as_secs_f64() > 2.0) {
            taps.clear();
        }
        if taps.is_empty() {
            *depth = self.history.depth();
            *revision = self.history.revision();
        }
        taps.push_back(now);
        if taps.len() > 8 {
            taps.pop_front();
        }
        let (Some(&first), n) = (taps.front(), taps.len()) else { return };
        if n < 2 {
            return;
        }
        let beat = now.duration_since(first).as_secs_f64() / (n - 1) as f64;
        let bpm = (60.0 / beat.max(1e-3)).round();
        let depth = *depth;
        let edit = self.tempo_here(bpm.clamp(daw_core::tempo::MIN_BPM, daw_core::tempo::MAX_BPM));
        self.edit("Tap tempo", edit);
        self.history.squash(depth, "Tap tempo");
        self.taps.revision = self.history.revision();
    }

    /// REAPER's Space: stop back at where playing began, or play.
    pub fn play_stop(&mut self) {
        self.toggle_transport(true);
    }

    /// What the play button does: pause, or play after any pre-roll and count-in.
    pub fn play_pause(&mut self) {
        self.toggle_transport(false);
    }

    fn toggle_transport(&mut self, return_to_start: bool) {
        use daw_session::transport::Action;
        match daw_session::transport::toggle(self.playing, self.is_recording(), return_to_start) {
            Action::StopRecording => return self.stop_record(),
            Action::Stop => return self.stop(),
            Action::Pause => return self.set_playing(false),
            Action::Play if self.project_io.loading() => return,
            Action::Play => {}
        }
        let Some(e) = self.engine.as_mut() else { return self.set_playing(true) };
        let from = e.feed().pos as f64 / e.sample_rate();
        let lead = self.lead(from, false);
        if let Some(e) = self.engine.as_mut() {
            e.play_lead(lead);
        }
        self.playing = true;
    }

    /// The pre-roll and count-in the metronome settings ask for before playing or recording
    /// from `from` seconds, each a whole number of bars.
    pub fn lead(&self, from: f64, recording: bool) -> daw_engine::Lead {
        let rate = self.engine.as_ref().map_or(48_000.0, |e| e.sample_rate());
        let (pre_roll, count_in) = daw_session::transport::lead(&self.project.tempo, &self.settings.metronome, from, rate, recording);
        daw_engine::Lead { pre_roll, count_in }
    }

    pub fn stop(&mut self) {
        if self.is_recording() {
            return self.stop_record();
        }
        if let Some(e) = self.engine.as_mut() {
            e.stop();
            if std::mem::take(&mut self.cursor_apart) {
                e.seek(self.cursor);
            }
        }
        self.playing = false;
        self.finish_automation();
        self.lives.place_playhead(&self.project, self.clock_shown(), self.cursor, self.bars);
    }

    /// A click that moves the edit cursor to `secs`. While playing, playback follows only
    /// where the settings say it does.
    pub fn click_seek(&mut self, secs: f64, on: Clicked) {
        let mut seeks = self.settings.seek_on_click;
        if !self.playing || *seeks.on(on) {
            return self.seek(secs);
        }
        self.cursor = secs.max(0.0);
        self.cursor_apart = true;
    }

    pub fn seek(&mut self, secs: f64) {
        let secs = secs.max(0.0);
        self.cursor_apart = false;
        self.cursor = secs;
        if let Some(e) = self.engine.as_mut() {
            e.seek(secs);
        }
        self.lives.place_playhead(&self.project, self.clock_shown(), secs, self.bars);
    }

    /// Follow the mouse to `secs` with the stopped transport as `mode` says, as REAPER's scrub
    /// and looped jog; `None` lets go, leaving the edit cursor where it got to.
    pub fn scrub_to(&mut self, to: Option<(f64, daw_engine::ScrubMode)>) {
        let at = to.map_or(self.cursor, |(secs, _)| secs.max(0.0));
        let to = to.filter(|_| !self.project_io.loading());
        if let Some(e) = self.engine.as_mut() {
            e.scrub(to.map(|(_, mode)| (at, mode)));
            if to.is_none() {
                e.seek(at);
            }
        }
        self.cursor = at;
        self.lives.place_playhead(&self.project, self.clock_shown(), at, self.bars);
    }

    pub(crate) fn display_position(&self) -> f64 {
        if self.playing { self.lives.displayed_secs().unwrap_or(self.cursor) } else { self.cursor }
    }

    pub(crate) fn refresh_clock(&self) {
        let (unit, rate, sample_rate) = self.clock_shown();
        self.lives.clock.set(unit.format(self.display_position(), rate, sample_rate));
    }

    /// How the transport's second clock reads now.
    pub fn clock_shown(&self) -> crate::lives::Clock {
        (self.settings.clock, self.project.frame_rate, self.project.sample_rate.unwrap_or(self.media.rate()))
    }

    /// Show the transport's second clock in `unit`, as REAPER's time units.
    pub fn set_clock_unit(&mut self, unit: daw_core::timecode::TimeUnit) {
        self.settings.clock = unit;
        self.save_settings();
        self.refresh_clock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Instant, Duration};

    #[test]
    fn changing_units_keeps_playback_and_pausing_sets_the_next_return_point() {
        let mut s = State::new();
        s.lives.lane_width.set(900.0);
        s.seek(1.0);
        s.play_stop();
        s.lives.place_playhead(&s.project, s.clock_shown(), 3.25, s.bars);
        let x = s.lives.playhead.get();
        s.set_clock_unit(daw_core::timecode::TimeUnit::Seconds);
        assert_eq!(s.lives.playhead.get(), x);
        assert_eq!(&*s.lives.clock.get(), "3.250");
        assert_eq!(s.cursor, 1.0);
        s.play_pause();
        assert_eq!(s.cursor, 3.25);
        s.play_stop();
        s.lives.place_playhead(&s.project, s.clock_shown(), 6.0, s.bars);
        assert_eq!(s.cursor, 3.25);
        s.play_stop();
        assert_eq!(s.lives.displayed_secs(), Some(3.25));
    }

    #[test]
    fn taps_round_the_average_to_whole_bpm() {
        let mut s = State::new();
        let start = Instant::now();
        s.tap_tempo_at(start);
        s.tap_tempo_at(start + Duration::from_millis(487));
        assert_eq!(s.project.tempo.bpm, 123.0);
        s.tap_tempo_at(start + Duration::from_millis(970));
        assert_eq!(s.project.tempo.bpm, 124.0);
    }

    #[test]
    fn a_track_edit_between_taps_keeps_its_own_undo_step() {
        let mut s = State::new();
        let start = Instant::now();
        s.tap_tempo_at(start);
        s.add_track();
        let count = s.project.tracks.len();
        s.tap_tempo_at(start + Duration::from_millis(500));
        s.tap_tempo_at(start + Duration::from_millis(1100));
        s.undo();
        assert_eq!(s.project.tracks.len(), count);
        s.undo();
        assert_eq!(s.project.tracks.len(), count-1);
    }
}
