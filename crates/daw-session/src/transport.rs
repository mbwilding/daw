//! Transport decisions shared by desktop actions and headless commands.
use daw_core::{Tempo, settings::Metronome};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Stop,
    StopRecording,
}

pub fn toggle(playing: bool, recording: bool, return_to_start: bool) -> Action {
    match (playing, recording, return_to_start) {
        (_, true, _) => Action::StopRecording,
        (true, _, true) => Action::Stop,
        (true, _, false) => Action::Pause,
        _ => Action::Play,
    }
}

/// Pre-roll and count-in lengths in frames. Count-in precedes the pre-roll.
pub fn lead(t: &Tempo, m: &Metronome, from: f64, rate: f64, recording: bool) -> (i64, i64) {
    let back = |secs: f64, bars: u32| if bars == 0 { 0.0 } else { secs - t.bar_start(t.to_bars(secs) - bars as f64) };
    let pre = back(from, m.pre_roll.bars(recording)).min(from);
    let count = back(from - pre, m.count_in.bars(recording));
    ((pre * rate).round() as i64, (count * rate).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_takes_precedence_and_space_returns_to_start() {
        assert_eq!(toggle(false, true, true), Action::StopRecording);
        assert_eq!(toggle(true, true, false), Action::StopRecording);
        assert_eq!(toggle(true, false, true), Action::Stop);
        assert_eq!(toggle(true, false, false), Action::Pause);
        assert_eq!(toggle(false, false, true), Action::Play);
    }
}
