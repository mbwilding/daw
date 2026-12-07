//! REAPER's web interface scheme as daw answers it: tab separated `TRANSPORT`, `NTRACK` and
//! `TRACK` lines, and the commands the remote sends back.

/// The lowest level a fader goes to before it's off.
pub const MIN_DB: f32 = -150.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transport {
    pub playing: bool,
    pub recording: bool,
    pub looping: bool,
    pub secs: f64,
    /// Bars, beats and thousandths, as `1.1.000`.
    pub beats: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub name: String,
    pub selected: bool,
    pub mute: bool,
    pub solo: bool,
    pub db: f32,
    pub pan: f32,
    /// The louder side's peak in dB.
    pub peak: f32,
    pub color: u32,
}

/// What the app has said so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub transport: Transport,
    /// By REAPER's numbers: the master first, then each track from 1.
    pub tracks: Vec<Track>,
}

pub fn gain_to_db(g: f32) -> f32 {
    if g > 0.0 { (20.0 * g.log10()).max(MIN_DB) } else { MIN_DB }
}

pub fn db_to_gain(db: f32) -> f32 {
    if db <= MIN_DB + 1.0 { 0.0 } else { 10f32.powf(db / 20.0) }
}

impl Session {
    /// Take in an answer, saying whether anything changed.
    pub fn apply(&mut self, text: &str) -> bool {
        let before = self.clone();
        let mut count = None;
        for line in text.lines() {
            let t: Vec<&str> = line.split('\t').collect();
            match t[0] {
                "TRANSPORT" if t.len() >= 6 => {
                    let state: u8 = t[1].parse().unwrap_or(0);
                    self.transport = Transport { playing: state & 1 != 0, recording: state & 4 != 0, looping: t[3] == "1", secs: t[2].parse().unwrap_or(0.0), beats: t[5].to_string() };
                }
                "NTRACK" if t.len() >= 2 => count = t[1].parse::<usize>().ok(),
                "TRACK" if t.len() >= 14 => {
                    let Ok(n) = t[1].parse::<usize>() else { continue };
                    let flags: u32 = t[3].parse().unwrap_or(0);
                    let track = Track {
                        name: t[2].to_string(),
                        selected: flags & 2 != 0,
                        mute: flags & 8 != 0,
                        solo: flags & 16 != 0,
                        db: gain_to_db(t[4].parse().unwrap_or(0.0)),
                        pan: t[5].parse().unwrap_or(0.0),
                        peak: t[6].parse::<f32>().map_or(MIN_DB, |p| p / 10.0),
                        color: t[13].parse().unwrap_or(0),
                    };
                    if self.tracks.len() <= n {
                        self.tracks.resize_with(n + 1, Track::default);
                    }
                    self.tracks[n] = track;
                }
                _ => {}
            }
        }
        if let Some(n) = count {
            self.tracks.truncate(n + 1);
        }
        *self != before
    }
}

pub fn volume(n: usize, db: f32) -> String {
    format!("SET/TRACK/{n}/VOL/{:.6}", db_to_gain(db))
}

pub fn toggle(n: usize, what: &str) -> String {
    format!("SET/TRACK/{n}/{what}/-1")
}

/// REAPER's action numbers for the transport.
pub const TO_START: &str = "40042";
pub const PLAY: &str = "1007";
pub const PAUSE: &str = "1008";
pub const STOP: &str = "1016";
pub const RECORD: &str = "1013";
pub const LOOP: &str = "SET/REPEAT/-1";

/// What the remote asks for on every poll.
pub const POLL: &str = "TRANSPORT;NTRACK;TRACK";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_and_tracks_follow_the_count() {
        let mut s = Session::default();
        let text = "TRANSPORT\t1\t12.500000\t1\t0:12.500\t7.2.250\nNTRACK\t2\nTRACK\t0\tMASTER\t0\t1.000000\t0.000000\t-60\t-60\t1.000000\t0\t0\t0\t0\t0\nTRACK\t1\tBass\t26\t0.500000\t-0.250000\t-120\t-120\t1.000000\t0\t0\t0\t0\t16777471\nTRACK\t2\tKeys\t16\t0.000000\t0.000000\t-1500\t-1500\t1.000000\t0\t0\t0\t0\t0\n";
        assert!(s.apply(text));
        assert!(!s.apply(text), "the same answer changes nothing");
        let t = &s.transport;
        assert!(t.playing && !t.recording && t.looping && t.beats == "7.2.250" && (t.secs - 12.5).abs() < 1e-9);
        assert_eq!(s.tracks.len(), 3);
        let bass = &s.tracks[1];
        assert!(bass.selected && bass.mute && bass.solo && bass.name == "Bass");
        assert!((bass.db + 6.0206).abs() < 0.01 && (bass.peak + 12.0).abs() < 1e-6);
        assert_eq!(crate::theme::reaper_color(bass.color), Some(crate::theme::hex(0xFF0000)));
        assert_eq!(s.tracks[2].db, MIN_DB);
        assert!(s.apply("NTRACK\t1\n"));
        assert_eq!(s.tracks.len(), 2, "a removed track goes");
    }

    #[test]
    fn commands() {
        assert_eq!(volume(3, 0.0), "SET/TRACK/3/VOL/1.000000");
        assert_eq!(volume(1, MIN_DB), "SET/TRACK/1/VOL/0.000000");
        assert_eq!(toggle(2, "MUTE"), "SET/TRACK/2/MUTE/-1");
        assert!((gain_to_db(db_to_gain(-12.0)) + 12.0).abs() < 1e-4);
    }
}
