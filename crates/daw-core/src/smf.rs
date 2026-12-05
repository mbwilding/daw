//! Standard MIDI Files: each track's channels as parts of notes and controllers, in beats,
//! with the file's tempo map and markers.

use crate::curve::{Point, Shape};
use crate::{Cc, Note, Tempo};
use midly::{MetaMessage, MidiMessage, Timing, TrackEventKind};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

pub const EXTENSIONS: [&str; 5] = ["mid", "midi", "smf", "kar", "rmi"];

pub fn is_midi(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// One channel of one track, with its notes and controllers in quarter notes from the file's start.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub channel: u8,
    pub notes: Vec<Note>,
    pub cc: Vec<Cc>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Smf {
    /// The parts that have notes, in the file's track order then by channel.
    pub parts: Vec<Part>,
    /// Where the file ends, in quarter notes.
    pub length: f64,
    /// The file's tempo and time signatures from its start, when it gives any.
    pub tempo: Option<Tempo>,
    /// Marker names by quarter note.
    pub markers: Vec<(f64, String)>,
}

/// Reads a MIDI file's bytes. Notes keep their beats, so they follow the project's tempo; a
/// file timed in SMPTE frames is read at 120 BPM. Parts are named after their track, or `stem`
/// when the track has no name, with the channel added when names would repeat.
pub fn read(bytes: &[u8], stem: &str) -> Result<Smf, String> {
    let smf = midly::Smf::parse(bytes).map_err(|e| e.to_string())?;
    let per_qn = match smf.header.timing {
        Timing::Metrical(ppq) => ppq.as_int().max(1) as f64,
        Timing::Timecode(fps, sub) => fps.as_f32() as f64 * sub.max(1) as f64 * 0.5,
    };
    let metrical = matches!(smf.header.timing, Timing::Metrical(_));
    let mut parts = Vec::new();
    let mut end = 0u64;
    let mut tempos: Vec<(u64, f64)> = Vec::new();
    let mut sigs: Vec<(u64, u32, u32)> = Vec::new();
    let mut markers = Vec::new();
    for track in &smf.tracks {
        let mut name = None;
        let mut held: BTreeMap<(u8, u8), VecDeque<(u64, u8)>> = BTreeMap::new();
        let mut chans: BTreeMap<u8, (Vec<Note>, Vec<Cc>)> = BTreeMap::new();
        let mut tick = 0u64;
        let beat = |t: u64| t as f64 / per_qn;
        for ev in track {
            tick += ev.delta.as_int() as u64;
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) if name.is_none() => name = Some(String::from_utf8_lossy(n).trim().to_string()).filter(|n| !n.is_empty()),
                TrackEventKind::Meta(MetaMessage::Tempo(us)) if us.as_int() > 0 => tempos.push((tick, 60e6 / us.as_int() as f64)),
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, pow, ..)) if num > 0 && pow < 8 => sigs.push((tick, num as u32, 1 << pow)),
                TrackEventKind::Meta(MetaMessage::Marker(m)) => markers.push((beat(tick), String::from_utf8_lossy(m).trim().to_string())),
                TrackEventKind::Midi { channel, message } => {
                    let ch = channel.as_int();
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => held.entry((ch, key.as_int())).or_default().push_back((tick, vel.as_int())),
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                            if let Some((on, velocity)) = held.get_mut(&(ch, key.as_int())).and_then(VecDeque::pop_front) {
                                chans.entry(ch).or_default().0.push(Note { start: beat(on), length: beat(tick - on), pitch: key.as_int(), velocity, id: 0, muted: false });
                            }
                        }
                        MidiMessage::Controller { controller, value } => chans.entry(ch).or_default().1.push(Cc { beat: beat(tick), controller: controller.as_int(), value: value.as_int() }),
                        MidiMessage::PitchBend { bend } => chans.entry(ch).or_default().1.push(Cc { beat: beat(tick), controller: Cc::PITCH_BEND, value: (bend.0.as_int() >> 7) as u8 }),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for ((ch, pitch), ons) in held {
            for (on, velocity) in ons {
                chans.entry(ch).or_default().0.push(Note { start: beat(on), length: beat(tick - on), pitch, velocity, id: 0, muted: false });
            }
        }
        end = end.max(tick);
        let base = name.unwrap_or_else(|| stem.to_string());
        for (channel, (mut notes, cc)) in chans.into_iter().filter(|(_, (n, _))| !n.is_empty()) {
            notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
            parts.push(Part { name: base.clone(), channel, notes, cc });
        }
    }
    if parts.is_empty() {
        return Err("it has no notes".into());
    }
    let repeats: Vec<bool> = parts.iter().map(|p| parts.iter().filter(|q| q.name == p.name).count() > 1).collect();
    for (p, _) in parts.iter_mut().zip(repeats).filter(|(_, r)| *r) {
        p.name = format!("{} ch {}", p.name, p.channel + 1);
    }
    let last = parts.iter().flat_map(|p| p.notes.iter().map(|n| n.start + n.length)).fold(0.0, f64::max);
    let tempo = (metrical && (!tempos.is_empty() || !sigs.is_empty())).then(|| tempo_map(tempos, sigs, per_qn));
    markers.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(Smf { parts, length: (end as f64 / per_qn).max(last), tempo, markers })
}

/// `project`'s tempo map up to `at` quarter notes, then `file`'s from there on, as REAPER
/// merges a MIDI file's tempo map where the file goes. Time signatures start at the bar
/// nearest `at`.
pub fn splice_tempo(project: &Tempo, at: f64, file: &Tempo) -> Tempo {
    if at <= 1e-9 {
        return file.clone();
    }
    let bar = project.bar_at_qn(at).round() as u32;
    let mut out = project.clone();
    out.changes.retain(|p| p.at < at - 1e-9);
    out.changes.push(Point::new(at, file.bpm).shaped(file.shape));
    out.changes.extend(file.changes.iter().map(|p| Point { at: p.at + at, ..*p }));
    out.signatures.retain(|s| s.bar < bar);
    if bar > 0 {
        out.signatures.push(crate::tempo::Signature { bar, num: file.num, den: file.den });
    } else {
        (out.num, out.den) = (file.num, file.den);
    }
    out.signatures.extend(file.signatures.iter().map(|s| crate::tempo::Signature { bar: s.bar + bar, ..*s }));
    out
}

/// A tempo map from tempo and time signature events by tick, the last at a tick winning.
fn tempo_map(mut tempos: Vec<(u64, f64)>, mut sigs: Vec<(u64, u32, u32)>, per_qn: f64) -> Tempo {
    tempos.sort_by_key(|t| t.0);
    sigs.sort_by_key(|s| s.0);
    let clamp = |bpm: f64| bpm.clamp(crate::tempo::MIN_BPM, crate::tempo::MAX_BPM);
    let first = |list: &mut Vec<(u64, f64)>| list.iter().rposition(|t| t.0 == 0).map(|k| list.drain(..=k).last().map(|t| t.1)).flatten();
    let mut tempo = Tempo::new(first(&mut tempos).map_or(120.0, clamp), 4, 4);
    for (tick, bpm) in tempos {
        let at = tick as f64 / per_qn;
        if tempo.changes.last().is_some_and(|p| p.at == at) {
            tempo.changes.pop();
        }
        tempo.changes.push(Point::new(at, clamp(bpm)).shaped(Shape::Square));
    }
    let (mut bar, mut from, mut len) = (0.0, 0.0, 4.0);
    for (tick, num, den) in sigs {
        let qn = tick as f64 / per_qn;
        bar += ((qn - from) / len).round();
        from = qn;
        len = num as f64 * 4.0 / den as f64;
        if bar == 0.0 {
            (tempo.num, tempo.den) = (num, den);
            continue;
        }
        let sig = crate::tempo::Signature { bar: bar as u32, num, den };
        match tempo.signatures.last_mut() {
            Some(last) if last.bar == sig.bar => *last = sig,
            _ => tempo.signatures.push(sig),
        }
    }
    tempo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vlq(mut v: u32, out: &mut Vec<u8>) {
        let mut b = vec![(v & 0x7F) as u8];
        v >>= 7;
        while v > 0 {
            b.push((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
        out.extend(b.iter().rev());
    }

    fn file(ppq: u16, tracks: &[Vec<(u32, Vec<u8>)>]) -> Vec<u8> {
        let mut out = b"MThd".to_vec();
        out.extend(6u32.to_be_bytes());
        out.extend((if tracks.len() > 1 { 1u16 } else { 0 }).to_be_bytes());
        out.extend((tracks.len() as u16).to_be_bytes());
        out.extend(ppq.to_be_bytes());
        for t in tracks {
            let mut body = Vec::new();
            for (delta, ev) in t {
                vlq(*delta, &mut body);
                body.extend(ev);
            }
            body.extend([0, 0xFF, 0x2F, 0]);
            out.extend(b"MTrk");
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(body);
        }
        out
    }

    #[test]
    fn notes_controllers_and_names_come_through_by_track_and_channel() {
        let mut name = vec![0xFF, 0x03, 5];
        name.extend(b"Piano");
        let piano = vec![(0, name), (0, vec![0x90, 60, 100]), (0, vec![0xB0, 64, 127]), (480, vec![0x80, 60, 0]), (240, vec![0x90, 64, 90]), (240, vec![0x90, 64, 0])];
        let drums = vec![(0, vec![0x99, 36, 120]), (120, vec![0x89, 36, 0]), (0, vec![0x92, 40, 70]), (0, vec![0xE2, 0, 0x60]), (960, vec![0x82, 40, 0])];
        let mut conductor = vec![(0, vec![0xFF, 0x51, 3, 0x09, 0x27, 0xC0]), (0, vec![0xFF, 0x58, 4, 3, 2, 24, 8])];
        conductor.push((960, vec![0xFF, 0x06, 5, b'V', b'e', b'r', b's', b'e']));
        conductor.push((480, vec![0xFF, 0x51, 3, 0x07, 0xA1, 0x20]));
        conductor.push((0, vec![0xFF, 0x58, 4, 4, 2, 24, 8]));
        let smf = read(&file(480, &[conductor, piano, drums]), "song").unwrap();
        let tempo = smf.tempo.as_ref().unwrap();
        assert!((tempo.bpm - 100.0).abs() < 1e-9 && (tempo.num, tempo.den) == (3, 4));
        assert_eq!(tempo.changes.len(), 1);
        assert!((tempo.changes[0].at - 3.0).abs() < 1e-9 && (tempo.changes[0].value - 120.0).abs() < 1e-9);
        assert_eq!(tempo.signatures, [crate::tempo::Signature { bar: 1, num: 4, den: 4 }]);
        assert_eq!(smf.markers, [(2.0, "Verse".to_string())]);
        let names: Vec<&str> = smf.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Piano", "song ch 3", "song ch 10"]);
        let p = &smf.parts[0];
        assert_eq!(p.notes, [Note { start: 0.0, length: 1.0, pitch: 60, velocity: 100, id: 0, muted: false }, Note { start: 1.5, length: 0.5, pitch: 64, velocity: 90, id: 0, muted: false }]);
        assert_eq!(p.cc, [Cc { beat: 0.0, controller: 64, value: 127 }]);
        assert_eq!(smf.parts[1].cc, [Cc { beat: 0.25, controller: Cc::PITCH_BEND, value: 0x60 }]);
        assert_eq!(smf.parts[2].notes[0].length, 0.25);
        assert!((smf.length - 3.0).abs() < 1e-9, "{}", smf.length);
    }

    #[test]
    fn a_files_tempo_map_takes_over_from_where_it_lands() {
        let mut file = Tempo::new(90.0, 3, 4);
        file.changes.push(Point::new(6.0, 140.0).shaped(Shape::Square));
        file.signatures.push(crate::tempo::Signature { bar: 2, num: 7, den: 8 });
        assert_eq!(splice_tempo(&Tempo::default(), 0.0, &file), file);
        let mut project = Tempo::default();
        project.changes.push(Point::new(20.0, 150.0));
        let out = splice_tempo(&project, 8.0, &file);
        assert_eq!((out.bpm, out.num, out.den), (120.0, 4, 4));
        let at: Vec<(f64, f64)> = out.changes.iter().map(|p| (p.at, p.value)).collect();
        assert_eq!(at, [(8.0, 90.0), (14.0, 140.0)]);
        assert_eq!(out.signatures, [crate::tempo::Signature { bar: 2, num: 3, den: 4 }, crate::tempo::Signature { bar: 4, num: 7, den: 8 }]);
    }

    #[test]
    fn a_note_left_on_ends_with_its_track_and_an_empty_file_says_so() {
        let smf = read(&file(96, &[vec![(0, vec![0x90, 50, 80]), (192, vec![0xB0, 1, 3])]]), "x").unwrap();
        assert_eq!(smf.parts[0].notes[0].length, 2.0);
        assert_eq!(smf.parts[0].name, "x");
        assert!(smf.tempo.is_none() && smf.markers.is_empty());
        assert!(read(&file(96, &[vec![(0, vec![0xB0, 1, 3])]]), "x").is_err());
        assert!(is_midi(Path::new("a.MID")) && !is_midi(Path::new("a.wav")));
    }
}
