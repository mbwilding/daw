//! MIDI item operations: scales and chords, quantize and transpose, and turning played or
//! recorded messages into notes.

pub use daw_core::smf;

use daw_core::expression::PITCH_RANGE;
use daw_core::{Cc, Expr, ExprPoint, Note, NoteExpression};

pub use daw_core::scale::{Key, PITCH_CLASSES, Scale};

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
pub fn quantize(notes: &mut [Note], which: &[usize], step: f64, anchor: f64, strength: f64) {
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

/// Stretch `which` notes to reach the next note's start, as legato playing would; the last
/// note keeps its length.
pub fn legato(notes: &mut [Note], which: &[usize]) {
    let mut starts: Vec<f64> = notes.iter().map(|n| n.start).collect();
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
    /// Per-note expression from an MPE controller: pitch bend, pressure and CC 74 on a note's
    /// own channel.
    pub expression: Vec<NoteExpression>,
}

/// A note being held while recording, with what its channel did meanwhile.
struct Held {
    channel: u8,
    pitch: u8,
    start: i64,
    velocity: u8,
    points: Vec<(Expr, i64, f32)>,
}

/// The per-note expression an MPE member channel's message carries.
fn per_note(message: [u8; 3]) -> Option<(Expr, f32)> {
    let [status, a, b] = message;
    if status & 0x0F == 0 {
        return None;
    }
    match status & 0xF0 {
        0xE0 => Some((Expr::Pitch, (((b as i32 & 0x7F) << 7 | (a as i32 & 0x7F)) - 8192) as f32 / 8192.0 * PITCH_RANGE)),
        0xD0 => Some((Expr::Pressure, (a & 0x7F) as f32 / 127.0)),
        0xB0 if a == 74 => Some((Expr::Timbre, (b & 0x7F) as f32 / 127.0)),
        _ => None,
    }
}

/// The smallest change in each kind of expression worth a point of its own.
fn step(kind: Expr) -> f32 {
    match kind {
        Expr::Pitch => 0.02,
        Expr::Pressure | Expr::Timbre => 0.004,
    }
}

/// Turn recorded messages, each at a timeline frame, into notes and controllers in beats as
/// `beats` gives them for a frame, one [`Played`] per loop pass. Without a loop there is one pass ending at `end`;
/// with one, the playhead jumping back starts a new pass and held notes close at the loop end.
/// Messages before `from` in the first pass are the count-in: only their controller values
/// are kept, set at `from`. Bend, pressure and CC 74 on channels 2 to 16 are MPE: they become
/// expression on the note held on that channel.
pub fn passes(events: &[(i64, [u8; 3])], from: i64, end: i64, loop_end: Option<i64>, beats: impl Fn(i64) -> f64) -> Vec<Played> {
    let mut passes = vec![Played::default()];
    let mut held: Vec<Held> = Vec::new();
    let mut channel: [[Option<f32>; 3]; 16] = [[None; 3]; 16];
    let mut chased: Vec<Cc> = Vec::new();
    let mut last = i64::MIN;
    let finish = |p: &mut Played, h: Held, at: i64, release_velocity: u8| {
        if at <= h.start {
            return;
        }
        let mut note = Note { start: beats(h.start), length: beats(at) - beats(h.start), pitch: h.pitch, velocity: h.velocity, release_velocity, id: 0, muted: false, channel: 0 };
        if !h.points.is_empty() {
            note.id = p.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
            for kind in Expr::ALL {
                let mut points: Vec<ExprPoint> = Vec::new();
                let all: Vec<_> = h.points.iter().filter(|(k, f, _)| *k == kind && *f < at).collect();
                for (i, &&(_, f, value)) in all.iter().enumerate() {
                    let at = (beats(f.max(h.start)) - note.start).max(0.0);
                    match points.last_mut() {
                        Some(l) if (at - l.at).abs() < 1e-9 => l.value = value,
                        Some(l) if (value - l.value).abs() < step(kind) && (i + 1 < all.len() || (value - l.value).abs() < 1e-6) => {}
                        _ => points.push(ExprPoint { shape: Default::default(), at, value, tension: 0. }),
                    }
                }
                if !points.is_empty() {
                    p.expression.push(NoteExpression { note: note.id, kind, points });
                }
            }
        }
        p.notes.push(note);
    };
    for &(frame, message) in events {
        if let Some(b) = loop_end
            && frame < last
        {
            let p = passes.last_mut().expect("one pass");
            for h in held.drain(..) {
                finish(p, h, b, 0);
            }
            passes.push(Played::default());
        }
        last = frame;
        let counting_in = frame < from && passes.len() == 1;
        let ch = (message[0] & 0x0F) as usize;
        if let Some((kind, value)) = per_note(message) {
            channel[ch][kind as usize] = Some(value);
            for h in held.iter_mut().filter(|h| h.channel as usize == ch) {
                h.points.push((kind, frame, value));
            }
            continue;
        }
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
        let pitch = pitch & 0x7F;
        if let Some(i) = held.iter().position(|h| h.pitch == pitch && h.channel as usize == ch) {
            let h = held.remove(i);
            finish(passes.last_mut().expect("one pass"), h, frame, if kind == 0x80 { velocity & 0x7f } else { 0 });
        }
        if kind == 0x90 && velocity > 0 {
            let points = if ch == 0 { Vec::new() } else { Expr::ALL.into_iter().filter_map(|k| Some((k, frame, channel[ch][k as usize]?))).collect() };
            held.push(Held { channel: ch as u8, pitch, start: frame, velocity: velocity & 0x7F, points });
        }
    }
    let p = passes.last_mut().expect("one pass");
    for h in held.drain(..) {
        finish(p, h, loop_end.unwrap_or(end), 0);
    }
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
        Note { start, length: 1.0, pitch, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }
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
    fn quantize_and_transpose_change_only_the_chosen_notes() {
        let mut notes = vec![n(0.1, 60), n(1.2, 62), n(2.3, 64)];
        quantize(&mut notes, &[0, 2], 0.5, 0.0, 1.0);
        assert_eq!(notes.iter().map(|n| n.start).collect::<Vec<_>>(), vec![0.0, 1.2, 2.5]);
        quantize(&mut notes, &[1], 1.0, 0.5, 0.5);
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
        assert_eq!(notes.iter().map(|n| n.length).collect::<Vec<_>>(), vec![1.5, 2.0, 2.0, 1.0]);
        let mut one = vec![n(0.0, 60), n(3.0, 62)];
        legato(&mut one, &[0]);
        assert_eq!(one[0].length, 3.0, "a single note reaches the next one");
        let moved = sort(&mut notes);
        assert_eq!(moved, vec![2, 1, 0, 3]);
        assert_eq!(notes.iter().map(|n| (n.start, n.pitch)).collect::<Vec<_>>(), vec![(0.0, 60), (0.0, 64), (2.0, 60), (3.5, 67)]);
    }

    #[test]
    fn only_explicit_note_off_supplies_a_release_velocity() {
        let events = [
            (0, [0x90, 60, 92]),
            (20, [0x90, 60, 70]),
            (40, [0x80, 60, 115]),
            (50, [0x90, 61, 90]),
            (60, [0x90, 61, 0]),
            (70, [0x90, 62, 90]),
        ];
        let p = passes(&events, 0, 80, None, |f| f as f64);
        assert_eq!(p[0].notes.iter().map(|n| n.release_velocity).collect::<Vec<_>>(), [0, 115, 0, 0]);
    }

    #[test]
    fn played_notes_become_one_take_per_loop_pass() {
        let ev = |f: i64, on: bool, p: u8| (f, [if on { 0x90 } else { 0x80 }, p, if on { 100 } else { 0 }]);
        let events = vec![(10, [0xB0, 1, 20]), ev(50, true, 60), (60, [0xB0, 1, 40]), ev(100, true, 60), ev(150, false, 60), (200, [0xE0, 0, 96]), ev(390, true, 64), ev(20, false, 64), ev(40, true, 67), ev(90, false, 67)];
        let p = passes(&events, 100, 0, Some(400), |f| f as f64 / 100.0);
        assert_eq!(p.len(), 2);
        let round = |v: f64| (v * 1e9).round() / 1e9;
        assert_eq!(p[0].notes.iter().map(|n| (n.start, round(n.length), n.pitch)).collect::<Vec<_>>(), vec![(1.0, 0.5, 60), (3.9, 0.1, 64)]);
        assert_eq!(p[0].cc, vec![Cc::new(1.0, 1, 40), Cc::new(2.0, Cc::PITCH_BEND, 96)]);
        assert_eq!(p[1].notes.iter().map(|n| (n.start, n.length, n.pitch)).collect::<Vec<_>>(), vec![(0.4, 0.5, 67)]);
        let once = passes(&[ev(200, true, 48)], 100, 500, None, |f| (f - 100) as f64 / 100.0);
        assert_eq!((once[0].notes[0].start, once[0].notes[0].length), (1.0, 3.0));
    }

    #[test]
    fn an_mpe_controller_records_each_notes_own_bend_pressure_and_timbre() {
        let bend = |semis: f32| {
            let v = (8192.0 + semis / PITCH_RANGE * 8192.0) as u16;
            [0xE1, (v & 0x7F) as u8, (v >> 7) as u8]
        };
        let events = [
            (0, [0xD1, 20, 0]),
            (0, [0x91, 60, 100]),
            (0, [0x92, 64, 90]),
            (50, bend(2.0)),
            (100, bend(2.0)),
            (100, [0xB2, 74, 127]),
            (100, [0xB0, 1, 30]),
            (200, [0x81, 60, 93]),
            (200, [0x82, 64, 0]),
        ];
        let p = passes(&events, 0, 400, None, |f| f as f64 / 100.0);
        let p = &p[0];
        assert_eq!(p.cc.len(), 1, "the master channel's mod wheel stays a controller");
        let c = p.notes.iter().find(|n| n.pitch == 60).unwrap();
        let e = p.notes.iter().find(|n| n.pitch == 64).unwrap();
        assert_eq!((c.release_velocity, e.release_velocity), (93, 0));
        assert!(c.id != 0 && e.id != 0 && c.id != e.id);
        let curve = |id, kind| p.expression.iter().find(|x| x.note == id && x.kind == kind).cloned();
        let pitch = curve(c.id, Expr::Pitch).expect("the first note bent");
        assert!((pitch.value_at(1.0) - 2.0).abs() < 0.01);
        assert_eq!(pitch.points.len(), 1, "an unchanged value isn't written twice");
        assert!((curve(c.id, Expr::Pressure).unwrap().value_at(0.0) - 20.0 / 127.0).abs() < 1e-6, "pressure sent before the note is its first value");
        assert!(curve(e.id, Expr::Pitch).is_none(), "the bend was on the other note's channel");
        assert!((curve(e.id, Expr::Timbre).unwrap().value_at(1.5) - 1.0).abs() < 1e-6);
    }
}
