//! MIDI item operations: scales and chords, quantise and transpose, and turning played or
//! recorded messages into notes.

use daw_core::{Cc, Note};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scale {
    Major,
    Minor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    HarmonicMinor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}

impl Scale {
    pub const ALL: [Scale; 10] = [Scale::Major, Scale::Minor, Scale::Dorian, Scale::Phrygian, Scale::Lydian, Scale::Mixolydian, Scale::HarmonicMinor, Scale::MajorPentatonic, Scale::MinorPentatonic, Scale::Blues];

    pub fn steps(self) -> &'static [u8] {
        match self {
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scale::Major => "Major",
            Scale::Minor => "Minor",
            Scale::Dorian => "Dorian",
            Scale::Phrygian => "Phrygian",
            Scale::Lydian => "Lydian",
            Scale::Mixolydian => "Mixolydian",
            Scale::HarmonicMinor => "Harmonic minor",
            Scale::MajorPentatonic => "Major pentatonic",
            Scale::MinorPentatonic => "Minor pentatonic",
            Scale::Blues => "Blues",
        }
    }
}

/// A scale on a root, 0 for C up to 11 for B.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub root: u8,
    pub scale: Scale,
}

pub const PITCH_CLASSES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

impl Key {
    pub fn contains(&self, pitch: u8) -> bool {
        self.scale.steps().contains(&((pitch + 12 - self.root % 12) % 12))
    }

    pub fn name(&self) -> String {
        format!("{} {}", PITCH_CLASSES[(self.root % 12) as usize], self.scale.name())
    }

    /// The nearest pitch in the key, rounding down on a tie.
    pub fn nearest(&self, pitch: u8) -> u8 {
        (0..=6i32).flat_map(|d| [-d, d]).map(|d| pitch as i32 + d).find(|&p| (0..=127).contains(&p) && self.contains(p as u8)).unwrap_or(pitch as i32) as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
    Single,
    Power,
    Triad,
    Seventh,
    Ninth,
}

impl Chord {
    pub const ALL: [Chord; 5] = [Chord::Single, Chord::Power, Chord::Triad, Chord::Seventh, Chord::Ninth];

    pub fn name(self) -> &'static str {
        match self {
            Chord::Single => "Note",
            Chord::Power => "Power",
            Chord::Triad => "Triad",
            Chord::Seventh => "7th",
            Chord::Ninth => "9th",
        }
    }

    fn size(self) -> usize {
        match self {
            Chord::Single => 1,
            Chord::Power => 2,
            Chord::Triad => 3,
            Chord::Seventh => 4,
            Chord::Ninth => 5,
        }
    }
}

/// The pitches of a chord on `root`. In a seven note key the chord stacks thirds from the
/// key, so it is diatonic; otherwise it is major, or minor when the key has a minor third.
pub fn chord(root: u8, kind: Chord, key: Option<Key>) -> Vec<u8> {
    let offsets: Vec<i32> = match kind {
        Chord::Single => vec![0],
        Chord::Power => vec![0, 7, 12],
        _ => match key.filter(|k| k.scale.steps().len() == 7 && k.contains(root)) {
            Some(k) => {
                let steps = k.scale.steps();
                let degree = steps.iter().position(|&s| s == (root + 12 - k.root % 12) % 12).unwrap_or(0);
                (0..kind.size())
                    .map(|i| {
                        let d = degree + i * 2;
                        steps[d % 7] as i32 + 12 * (d / 7) as i32 - steps[degree] as i32
                    })
                    .collect()
            }
            None => {
                let minor = key.is_some_and(|k| !k.contains(root + 4) && k.contains(root + 3));
                let stack = if minor { [0, 3, 7, 10, 14] } else { [0, 4, 7, 11, 14] };
                stack[..kind.size()].to_vec()
            }
        },
    };
    offsets.into_iter().map(|o| root as i32 + o).filter(|p| (0..=127).contains(p)).map(|p| p as u8).collect()
}

/// Move the starts of `which` notes towards the grid of `step` beats, where `anchor` is the
/// timeline beat at the source's start. `strength` 1 snaps them fully.
pub fn quantise(notes: &mut [Note], which: &[usize], step: f64, anchor: f64, strength: f64) {
    for &i in which {
        let Some(n) = notes.get_mut(i) else { continue };
        let target = ((anchor + n.start) / step).round() * step - anchor;
        n.start = (n.start + (target - n.start) * strength).max(0.0);
    }
}

/// Shift `which` notes by `semitones`, or by key steps when a key is given. Returns false,
/// changing nothing, when a note would leave the MIDI range.
pub fn transpose(notes: &mut [Note], which: &[usize], semitones: i32, key: Option<Key>) -> bool {
    let shifted: Option<Vec<u8>> = which
        .iter()
        .map(|&i| {
            let p = notes.get(i)?.pitch as i32;
            let to = match key {
                Some(k) if semitones.abs() < 12 => {
                    let mut q = k.nearest(p as u8) as i32;
                    for _ in 0..semitones.abs() {
                        q += semitones.signum();
                        while (0..=127).contains(&q) && !k.contains(q as u8) {
                            q += semitones.signum();
                        }
                    }
                    q
                }
                _ => p + semitones,
            };
            (0..=127).contains(&to).then_some(to as u8)
        })
        .collect();
    let Some(shifted) = shifted else { return false };
    for (&i, p) in which.iter().zip(shifted) {
        notes[i].pitch = p;
    }
    true
}

/// Stretch `which` notes to reach the next start among them, as legato playing would.
pub fn legato(notes: &mut [Note], which: &[usize]) {
    let mut starts: Vec<f64> = which.iter().filter_map(|&i| notes.get(i).map(|n| n.start)).collect();
    starts.sort_by(f64::total_cmp);
    starts.dedup();
    for &i in which {
        let Some(n) = notes.get_mut(i) else { continue };
        if let Some(&next) = starts.iter().find(|&&s| s > n.start + 1e-9) {
            n.length = next - n.start;
        }
    }
}

/// Sort notes by start then pitch, returning where each old index went.
pub fn sort(notes: &mut Vec<Note>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| notes[a].start.total_cmp(&notes[b].start).then(notes[a].pitch.cmp(&notes[b].pitch)));
    let sorted: Vec<Note> = order.iter().map(|&i| notes[i]).collect();
    let mut moved = vec![0; notes.len()];
    for (to, &from) in order.iter().enumerate() {
        moved[from] = to;
    }
    *notes = sorted;
    moved
}

/// What one pass of recording played.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Played {
    pub notes: Vec<Note>,
    pub cc: Vec<Cc>,
}

/// Turn recorded messages, each at a timeline frame, into notes and controllers in beats as
/// `beats` gives them for a frame, one [`Played`] per loop pass. Without a loop there is one pass ending at `end`;
/// with one, the playhead jumping back starts a new pass and held notes close at the loop end.
/// Messages before `from` in the first pass are the count-in: only their controller values
/// are kept, set at `from`.
pub fn passes(events: &[(i64, [u8; 3])], from: i64, end: i64, loop_end: Option<i64>, beats: impl Fn(i64) -> f64) -> Vec<Played> {
    let mut passes = vec![Played::default()];
    let mut held: [Option<(i64, u8)>; 128] = [None; 128];
    let mut chased: Vec<Cc> = Vec::new();
    let mut last = i64::MIN;
    let close = |notes: &mut Vec<Note>, held: &mut [Option<(i64, u8)>; 128], at: i64| {
        for (pitch, h) in held.iter_mut().enumerate() {
            if let Some((start, velocity)) = h.take()
                && at > start
            {
                notes.push(Note { start: beats(start), length: beats(at) - beats(start), pitch: pitch as u8, velocity });
            }
        }
    };
    for &(frame, message) in events {
        if let Some(b) = loop_end
            && frame < last
        {
            close(&mut passes.last_mut().expect("one pass").notes, &mut held, b);
            passes.push(Played::default());
        }
        last = frame;
        let counting_in = frame < from && passes.len() == 1;
        if let Some(cc) = Cc::from_message(beats(frame.max(from)), message) {
            if counting_in {
                chased.retain(|c| c.controller != cc.controller);
                chased.push(cc);
            } else {
                passes.last_mut().expect("one pass").cc.push(cc);
            }
            continue;
        }
        if counting_in {
            continue;
        }
        let [status, pitch, velocity] = message;
        let kind = status & 0xF0;
        if !matches!(kind, 0x80 | 0x90) {
            continue;
        }
        let pitch = (pitch & 0x7F) as usize;
        if let Some((start, v)) = held[pitch].take()
            && frame > start
        {
            passes.last_mut().expect("one pass").notes.push(Note { start: beats(start), length: beats(frame) - beats(start), pitch: pitch as u8, velocity: v });
        }
        if kind == 0x90 && velocity > 0 {
            held[pitch] = Some((frame, velocity & 0x7F));
        }
    }
    close(&mut passes.last_mut().expect("one pass").notes, &mut held, loop_end.unwrap_or(end));
    let first = &mut passes[0];
    let mut cc = chased;
    cc.append(&mut first.cc);
    first.cc = cc;
    for p in &mut passes {
        p.notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    }
    passes.retain(|p| !p.notes.is_empty() || !p.cc.is_empty());
    passes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start: f64, pitch: u8) -> Note {
        Note { start, length: 1.0, pitch, velocity: 100 }
    }

    #[test]
    fn chords_follow_the_key() {
        let c = Key { root: 0, scale: Scale::Major };
        assert_eq!(chord(62, Chord::Triad, Some(c)), vec![62, 65, 69]);
        assert_eq!(chord(67, Chord::Seventh, Some(c)), vec![67, 71, 74, 77]);
        assert_eq!(chord(60, Chord::Triad, None), vec![60, 64, 67]);
        let a = Key { root: 9, scale: Scale::MinorPentatonic };
        assert_eq!(chord(57, Chord::Triad, Some(a)), vec![57, 60, 64]);
        assert_eq!(chord(60, Chord::Power, None), vec![60, 67, 72]);
    }

    #[test]
    fn keys_hold_their_notes() {
        let d = Key { root: 2, scale: Scale::Dorian };
        assert!(d.contains(62) && d.contains(71) && !d.contains(70));
        assert_eq!(d.nearest(70), 69);
        assert_eq!(d.name(), "D Dorian");
    }

    #[test]
    fn quantise_and_transpose_change_only_the_chosen_notes() {
        let mut notes = vec![n(0.1, 60), n(1.2, 62), n(2.3, 64)];
        quantise(&mut notes, &[0, 2], 0.5, 0.0, 1.0);
        assert_eq!(notes.iter().map(|n| n.start).collect::<Vec<_>>(), vec![0.0, 1.2, 2.5]);
        quantise(&mut notes, &[1], 1.0, 0.5, 0.5);
        assert!((notes[1].start - 1.35).abs() < 1e-9);
        let c = Key { root: 0, scale: Scale::Major };
        assert!(transpose(&mut notes, &[0, 1, 2], 1, Some(c)));
        assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), vec![62, 64, 65]);
        assert!(transpose(&mut notes, &[0], 12, Some(c)));
        assert_eq!(notes[0].pitch, 74);
        assert!(!transpose(&mut notes, &[0, 1], 60, None));
        assert_eq!(notes[1].pitch, 64);
    }

    #[test]
    fn legato_and_sort() {
        let mut notes = vec![n(2.0, 60), n(0.0, 64), n(0.0, 60), n(3.5, 67)];
        legato(&mut notes, &[0, 1, 2]);
        assert_eq!(notes.iter().map(|n| n.length).collect::<Vec<_>>(), vec![1.0, 2.0, 2.0, 1.0]);
        let moved = sort(&mut notes);
        assert_eq!(moved, vec![2, 1, 0, 3]);
        assert_eq!(notes.iter().map(|n| (n.start, n.pitch)).collect::<Vec<_>>(), vec![(0.0, 60), (0.0, 64), (2.0, 60), (3.5, 67)]);
    }

    #[test]
    fn played_notes_become_one_take_per_loop_pass() {
        let ev = |f: i64, on: bool, p: u8| (f, [if on { 0x90 } else { 0x80 }, p, if on { 100 } else { 0 }]);
        let events = vec![(10, [0xB0, 1, 20]), ev(50, true, 60), (60, [0xB0, 1, 40]), ev(100, true, 60), ev(150, false, 60), (200, [0xE0, 0, 96]), ev(390, true, 64), ev(20, false, 64), ev(40, true, 67), ev(90, false, 67)];
        let p = passes(&events, 100, 0, Some(400), |f| f as f64 / 100.0);
        assert_eq!(p.len(), 2);
        let round = |v: f64| (v * 1e9).round() / 1e9;
        assert_eq!(p[0].notes.iter().map(|n| (n.start, round(n.length), n.pitch)).collect::<Vec<_>>(), vec![(1.0, 0.5, 60), (3.9, 0.1, 64)]);
        assert_eq!(p[0].cc, vec![Cc { beat: 1.0, controller: 1, value: 40 }, Cc { beat: 2.0, controller: Cc::PITCH_BEND, value: 96 }]);
        assert_eq!(p[1].notes.iter().map(|n| (n.start, n.length, n.pitch)).collect::<Vec<_>>(), vec![(0.4, 0.5, 67)]);
        let once = passes(&[ev(200, true, 48)], 100, 500, None, |f| (f - 100) as f64 / 100.0);
        assert_eq!((once[0].notes[0].start, once[0].notes[0].length), (1.0, 3.0));
    }
}
