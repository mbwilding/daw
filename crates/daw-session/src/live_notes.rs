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
