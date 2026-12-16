//! Standard MIDI Files: each track's channels as parts of notes and controllers, in beats,
//! with the file's tempo map and markers.

use crate::curve::{Point, Shape};
use crate::midi_text::{TextEvent, TextKind};
use crate::{Cc, Note, Tempo};
use midly::{MetaMessage, MidiMessage, Timing, TrackEventKind};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

pub const EXTENSIONS: [&str; 5] = ["mid", "midi", "smf", "kar", "rmi"];

pub fn is_midi(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// One channel of one track, with its notes and controllers in quarter notes from the file's
/// start. The track's text events and note names go with its first part.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub channel: u8,
    pub notes: Vec<Note>,
    pub cc: Vec<Cc>,
    pub text: Vec<TextEvent>,
    pub names: Vec<crate::note_names::NoteName>,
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
        let mut text = Vec::new();
        let mut names = Vec::new();
        let mut track_markers = Vec::new();
        let beat = |t: u64| t as f64 / per_qn;
        for ev in track {
            tick += ev.delta.as_int() as u64;
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) if name.is_none() => name = Some(String::from_utf8_lossy(n).trim().to_string()).filter(|n| !n.is_empty()),
                TrackEventKind::Meta(MetaMessage::Tempo(us)) if us.as_int() > 0 => tempos.push((tick, 60e6 / us.as_int() as f64)),
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, pow, ..)) if num > 0 && pow < 8 => sigs.push((tick, num as u32, 1 << pow)),
                TrackEventKind::Meta(MetaMessage::Marker(m)) => track_markers.push((beat(tick), String::from_utf8_lossy(m).trim().to_string())),
                TrackEventKind::Meta(MetaMessage::Text(t)) if crate::note_names::from_event(&String::from_utf8_lossy(t)).is_some() => names.extend(crate::note_names::from_event(&String::from_utf8_lossy(t))),
                TrackEventKind::Meta(m) => {
                    let (kind, bytes) = match m {
                        MetaMessage::Text(t) => (TextKind::Text, t),
                        MetaMessage::Copyright(t) => (TextKind::Copyright, t),
                        MetaMessage::InstrumentName(t) => (TextKind::Instrument, t),
                        MetaMessage::Lyric(t) => (TextKind::Lyric, t),
                        MetaMessage::CuePoint(t) => (TextKind::Cue, t),
                        MetaMessage::ProgramName(t) => (TextKind::Program, t),
                        MetaMessage::DeviceName(t) => (TextKind::Device, t),
                        _ => continue,
                    };
                    text.push(TextEvent::new(beat(tick), kind, String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string()));
                }
                TrackEventKind::Midi { channel, message } => {
                    let ch = channel.as_int();
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => held.entry((ch, key.as_int())).or_default().push_back((tick, vel.as_int())),
                        MidiMessage::NoteOn { key, vel } | MidiMessage::NoteOff { key, vel } => {
                            if let Some((on, velocity)) = held.get_mut(&(ch, key.as_int())).and_then(VecDeque::pop_front) {
                                chans.entry(ch).or_default().0.push(Note { start: beat(on), length: beat(tick - on), pitch: key.as_int(), velocity, release_velocity: vel.as_int(), id: 0, muted: false, channel: ch });
                            }
                        }
                        MidiMessage::Controller { controller, value } => chans.entry(ch).or_default().1.push(Cc { channel: ch, ..Cc::new(beat(tick), controller.as_int(), value.as_int()) }),
                        MidiMessage::PitchBend { bend } => chans.entry(ch).or_default().1.push(Cc { channel: ch, ..Cc::new(beat(tick), Cc::PITCH_BEND, (bend.0.as_int() >> 7) as u8) }),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for ((ch, pitch), ons) in held {
            for (on, velocity) in ons {
                chans.entry(ch).or_default().0.push(Note { start: beat(on), length: beat(tick - on), pitch, velocity, release_velocity: 0, id: 0, muted: false, channel: ch });
            }
        }
        end = end.max(tick);
        let base = name.unwrap_or_else(|| stem.to_string());
        let first = parts.len();
        for (channel, (mut notes, cc)) in chans.into_iter().filter(|(_, (n, _))| !n.is_empty()) {
            notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
            parts.push(Part { name: base.clone(), channel, notes, cc, text: Vec::new(), names: Vec::new() });
        }
        match parts.get_mut(first) {
            Some(p) => {
                text.extend(track_markers.into_iter().map(|(b, m)| TextEvent::new(b, TextKind::Marker, m)));
                crate::midi_text::sort(&mut text);
                crate::note_names::tidy(&mut names);
                (p.text, p.names) = (text, names);
            }
            None => markers.extend(track_markers),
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

/// `project`'s tempo map up to `at` quarter notes, then `file`'s from there on. This
/// merges a MIDI file's tempo map where the file goes. The file's bars start at `at`, so a file
/// dropped part way through a bar cuts that bar short.
pub fn splice_tempo(project: &Tempo, at: f64, file: &Tempo) -> Tempo {
    if at <= 1e-9 {
        return file.clone();
    }
    let mut out = project.clone();
    out.changes.retain(|p| p.at < at - 1e-9);
    out.changes.push(Point::new(at, file.bpm).shaped(file.shape));
    out.changes.extend(file.changes.iter().map(|p| Point { at: p.at + at, ..*p }));
    out.signatures.retain(|s| s.at < at - 1e-9);
    out.signatures.push(crate::tempo::Signature { at, num: file.num, den: file.den, pattern: None });
    out.signatures.extend(file.signatures.iter().map(|s| crate::tempo::Signature { at: s.at + at, ..*s }));
    out
}

/// A tempo map from tempo and time signature events by tick, the last at a tick winning.
fn tempo_map(mut tempos: Vec<(u64, f64)>, mut sigs: Vec<(u64, u32, u32)>, per_qn: f64) -> Tempo {
    tempos.sort_by_key(|t| t.0);
    sigs.sort_by_key(|s| s.0);
    let clamp = |bpm: f64| bpm.clamp(crate::tempo::MIN_BPM, crate::tempo::MAX_BPM);
    let first = |list: &mut Vec<(u64, f64)>| list.iter().rposition(|t| t.0 == 0).and_then(|k| list.drain(..=k).next_back().map(|t| t.1));
    let mut tempo = Tempo::new(first(&mut tempos).map_or(120.0, clamp), 4, 4);
    for (tick, bpm) in tempos {
        let at = tick as f64 / per_qn;
        if tempo.changes.last().is_some_and(|p| p.at == at) {
            tempo.changes.pop();
        }
        tempo.changes.push(Point::new(at, clamp(bpm)).shaped(Shape::Square));
    }
    for (tick, num, den) in sigs {
        if tick == 0 {
            (tempo.num, tempo.den) = (num, den);
            continue;
        }
        let sig = crate::tempo::Signature { at: tick as f64 / per_qn, num, den, pattern: None };
        match tempo.signatures.last_mut() {
            Some(last) if last.at == sig.at => *last = sig,
            _ => tempo.signatures.push(sig),
        }
    }
    tempo
}

/// Ticks a quarter note in the files written.
pub const PPQ: u16 = 960;

/// What a MIDI file export takes from the project.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Export {
    /// The tracks written, in project order; none writes every track with MIDI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<crate::TrackId>>,
    /// Everything on one track of a type 0 file, rather than a track each in a type 1 file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merge: bool,
    /// Write the tempo map and time signatures; without, the file is at 120 BPM in 4/4 and
    /// notes keep their place in seconds.
    #[serde(default = "crate::serde_util::yes")]
    pub tempo: bool,
    /// Write the project's markers as MIDI markers.
    #[serde(default = "crate::serde_util::yes")]
    pub markers: bool,
    /// Write the project's regions as cue points at their starts, named after them.
    #[serde(default = "crate::serde_util::yes")]
    pub regions: bool,
    /// Write each track's note names as text events at its start.
    #[serde(default = "crate::serde_util::yes")]
    pub note_names: bool,
    /// Only what's between two times in seconds, such as the time selection, moved to the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(f64, f64)>,
}

impl Default for Export {
    fn default() -> Self {
        Export { tracks: None, merge: false, tempo: true, markers: true, regions: true, note_names: true, range: None }
    }
}

/// An event in a track being written: its tick, its order among events at one tick, and its
/// bytes from the status byte on.
type Ev = (u64, u8, Vec<u8>);

fn meta(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, kind];
    vlq(bytes.len() as u32, &mut out);
    out.extend_from_slice(bytes);
    out
}

fn vlq(mut v: u32, out: &mut Vec<u8>) {
    let mut b = [0u8; 5];
    let mut n = 0;
    loop {
        b[n] = (v & 0x7F) as u8 | if n > 0 { 0x80 } else { 0 };
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    out.extend(b[..n].iter().rev());
}

/// A track's chunk from its events, sorted by tick and order, with an end of track.
fn chunk(mut events: Vec<Ev>, out: &mut Vec<u8>) {
    events.sort_by_key(|e| (e.0, e.1));
    let mut body = Vec::new();
    let mut last = 0;
    for (tick, _, bytes) in &events {
        vlq((tick - last) as u32, &mut body);
        body.extend_from_slice(bytes);
        last = *tick;
    }
    body.extend([0, 0xFF, 0x2F, 0]);
    out.extend(b"MTrk");
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
}

/// A whole file from its tracks' events.
fn file(tracks: Vec<Vec<Ev>>) -> Vec<u8> {
    let mut out = b"MThd".to_vec();
    out.extend(6u32.to_be_bytes());
    out.extend((if tracks.len() > 1 { 1u16 } else { 0 }).to_be_bytes());
    out.extend((tracks.len() as u16).to_be_bytes());
    out.extend(PPQ.to_be_bytes());
    for t in tracks {
        chunk(t, &mut out);
    }
    out
}

/// The tempo events of `tempo` from `from` quarter notes to `to`, ramps written as a step every
/// sixteenth note, and its time signatures, in ticks from `from`.
fn tempo_events(tempo: &Tempo, from: f64, to: f64, out: &mut Vec<Ev>) {
    let tick = |qn: f64| ((qn - from).max(0.0) * PPQ as f64).round() as u64;
    let us = |bpm: f64| {
        let v = (60e6 / bpm.max(1.0)).round().clamp(1.0, 16_777_215.0) as u32;
        meta(0x51, &v.to_be_bytes()[1..])
    };
    out.push((0, 1, us(tempo.bpm_at_qn(from))));
    let points: Vec<Point> = tempo.points().collect();
    for (k, p) in points.iter().enumerate() {
        if p.at > from && p.at < to {
            out.push((tick(p.at), 1, us(p.value)));
        }
        let Some(next) = points.get(k + 1) else { continue };
        if p.shape != Shape::Square {
            let mut q = p.at.max(from) + 0.25;
            while q < next.at.min(to) - 1e-9 {
                out.push((tick(q), 1, us(tempo.bpm_at_qn(q))));
                q += 0.25;
            }
        }
    }
    let sig = |num: u32, den: u32| meta(0x58, &[num.clamp(1, 255) as u8, den.max(1).trailing_zeros() as u8, 24, 8]);
    let first = tempo.signatures.iter().rfind(|s| s.at <= from + 1e-9).map_or((tempo.num, tempo.den), |s| (s.num, s.den));
    out.push((0, 2, sig(first.0, first.1)));
    for s in tempo.signatures.iter().filter(|s| s.at > from + 1e-9 && s.at < to) {
        out.push((tick(s.at), 2, sig(s.num, s.den)));
    }
}

/// A MIDI track's events from `track`'s MIDI items as the project plays them: muted items and
/// notes left out, notes cut at their item's end, channels as the item plays them, with its
/// text events, at the ticks `ticks` gives seconds.
fn track_events(track: &crate::Track, map: &crate::TempoMap, ticks: &dyn Fn(f64) -> Option<u64>, end: u64, names: bool) -> Vec<Ev> {
    let mut out = Vec::new();
    if !track.name.is_empty() {
        out.push((0, 0, meta(0x03, track.name.as_bytes())));
    }
    if names {
        out.extend(track.note_names.iter().map(|n| (0, 3, meta(0x01, n.event_text().as_bytes()))));
    }
    for item in track.items.iter().filter(|i| !i.muted && track.plays(i)) {
        if item.notes().is_none() {
            continue;
        }
        let notes = item.played_notes(map);
        let clock = item.note_clock(map);
        let inside = |secs: f64| secs >= item.position - 1e-9 && secs < item.end();
        for n in notes.iter().filter(|n| !n.muted) {
            let Some(ch) = item.midi_channel.map(n.channel) else { continue };
            let (a, b) = (clock.secs(n.start).max(item.position), clock.secs(n.start + n.length).min(item.end()));
            let Some(on) = ticks(a).filter(|_| b > a) else { continue };
            let off = ticks(b).unwrap_or(end).max(on);
            out.push((on, 6, vec![0x90 | ch, n.pitch & 0x7F, n.velocity.clamp(1, 127)]));
            out.push((off, 4, vec![0x80 | ch, n.pitch & 0x7F, n.release_velocity.min(127)]));
        }
        let cc = item.played_cc(map);
        let cc = cc.as_ref();
        for (k, c) in cc.iter().enumerate() {
            let Some(ch) = item.midi_channel.map(c.channel) else { continue };
            for (beat, value) in std::iter::once((c.beat, c.value)).chain(Cc::glide(cc, k)) {
                let secs = clock.secs(beat);
                if let Some(t) = ticks(secs).filter(|_| inside(secs)) {
                    out.push((t, 5, Cc::message_of(c.controller, value, ch).to_vec()));
                }
            }
        }
        for e in item.played_text(map).iter() {
            let secs = clock.secs(e.beat);
            if let Some(t) = ticks(secs).filter(|_| inside(secs)) {
                out.push((t, 3, meta(e.kind.meta(), e.bytes())));
            }
        }
    }
    out
}

/// The project's MIDI as a Standard MIDI File, as `opts` asks.
pub fn export(project: &crate::Project, opts: &Export) -> Result<Vec<u8>, String> {
    let picked = |t: &&crate::Track| opts.tracks.as_ref().is_none_or(|ids| ids.contains(&t.id));
    let tracks: Vec<&crate::Track> = project.tracks.iter().filter(picked).filter(|t| t.items.iter().any(|i| i.notes().is_some())).collect();
    if tracks.is_empty() {
        return Err("no track with MIDI to export".into());
    }
    let written = if opts.tempo { project.tempo.clone() } else { Tempo::new(120.0, 4, 4) };
    let map = crate::TempoMap::new(project.tempo.clone());
    let file_map = crate::TempoMap::new(written.clone());
    let (a, b) = opts.range.filter(|(a, b)| b > a).unwrap_or((0.0, project.end()));
    let (from_qn, to_qn) = (file_map.qn_at(a), file_map.qn_at(b));
    let ticks = |secs: f64| (secs >= a - 1e-9 && secs <= b + 1e-9).then(|| ((file_map.qn_at(secs) - from_qn).max(0.0) * PPQ as f64).round() as u64);
    let end = ((to_qn - from_qn).max(0.0) * PPQ as f64).round() as u64;
    let mut conductor = Vec::new();
    tempo_events(&written, from_qn, to_qn, &mut conductor);
    if opts.markers {
        conductor.extend(project.markers.iter().filter_map(|m| Some((ticks(m.position)?, 3, meta(0x06, m.name.as_bytes())))));
    }
    if opts.regions {
        conductor.extend(project.regions.iter().filter_map(|r| Some((ticks(r.start)?, 3, meta(0x07, r.name.as_bytes())))));
    }
    let mut per_track: Vec<Vec<Ev>> = tracks.iter().map(|t| track_events(t, &map, &ticks, end, opts.note_names)).collect();
    if opts.merge {
        let mut all = conductor;
        for t in &mut per_track {
            t.retain(|e| e.1 != 0);
            all.append(t);
        }
        if let [only] = tracks.as_slice() {
            all.push((0, 0, meta(0x03, only.name.as_bytes())));
        }
        return Ok(file(vec![all]));
    }
    let mut out = vec![conductor];
    out.extend(per_track);
    Ok(file(out))
}

/// One MIDI item as a file of its own, as the MIDI editor exports it: its notes, controllers
/// and text from its start, in its own beats, with the tempo and time signature where it
/// starts (or its own, when it ignores the project's), named after its take.
pub fn export_item(item: &crate::Item, project: &crate::Project) -> Result<Vec<u8>, String> {
    item.notes().ok_or("the item isn't MIDI")?;
    let notes = item.played_notes(&project.tempo);
    let clock = item.note_clock(&project.tempo);
    let origin = clock.qn(item.position);
    let length = clock.qn(item.end()) - origin;
    let tick = |b: f64| ((b - origin).max(0.0) * PPQ as f64).round() as u64;
    let inside = |b: f64| b >= origin - 1e-9 && b < origin + length;
    let mut ev = Vec::new();
    if let Some(name) = item.take().map(|t| t.name.as_str()).filter(|n| !n.is_empty()) {
        ev.push((0, 0, meta(0x03, name.as_bytes())));
    }
    let (bpm, num, den) = match item.source_tempo() {
        Some(t) => (t.bpm, t.num, t.den),
        None => {
            let t = &project.tempo;
            let (n, d) = t.signature(t.bar_at_qn(t.qn_at(item.position)).floor());
            (t.bpm_at(item.position), n, d)
        }
    };
    tempo_events(&Tempo::new(bpm, num, den), 0.0, length, &mut ev);
    for n in notes.iter().filter(|n| !n.muted && n.start + n.length > origin && n.start < origin + length) {
        let Some(ch) = item.midi_channel.map(n.channel) else { continue };
        let (on, off) = (tick(n.start.max(origin)), tick((n.start + n.length).min(origin + length)));
        ev.push((on, 6, vec![0x90 | ch, n.pitch & 0x7F, n.velocity.clamp(1, 127)]));
        ev.push((off.max(on), 4, vec![0x80 | ch, n.pitch & 0x7F, n.release_velocity.min(127)]));
    }
    let cc = item.played_cc(&project.tempo);
    let cc = cc.as_ref();
    for (k, c) in cc.iter().enumerate() {
        let Some(ch) = item.midi_channel.map(c.channel) else { continue };
        for (beat, value) in std::iter::once((c.beat, c.value)).chain(Cc::glide(cc, k)).filter(|(b, _)| inside(*b)) {
            ev.push((tick(beat), 5, Cc::message_of(c.controller, value, ch).to_vec()));
        }
    }
    for e in item.played_text(&project.tempo).iter().filter(|e| inside(e.beat)) {
        ev.push((tick(e.beat), 3, meta(e.kind.meta(), e.bytes())));
    }
    Ok(file(vec![ev]))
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

    fn song() -> crate::Project {
        let mut p = crate::Project { tempo: Tempo::new(120.0, 3, 4), ..Default::default() };
        let mut t = p.new_track();
        t.name = "Lead".into();
        t.note_names = vec![crate::note_names::NoteName::note(None, 60, "Middle"), crate::note_names::NoteName::cc(Some(1), 74, "Cutoff")];
        let notes = vec![Note { start: 0.0, length: 1.0, pitch: 60, velocity: 100, release_velocity: 71, id: 0, muted: false, channel: 1 }, Note { start: 1.0, length: 1.0, pitch: 62, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 1 }];
        let mut item = crate::Item::midi(0.0, 2.0, notes);
        if let Some(crate::Source::Midi { text, cc, .. }) = item.takes.first_mut().map(|t| &mut t.source) {
            *text = vec![TextEvent::new(0.0, TextKind::Lyric, "Hel-"), TextEvent::new(1.0, TextKind::Lyric, "lo"), TextEvent::new(0.5, TextKind::Cue, "Breath")];
            *cc = vec![Cc { shape: Shape::Linear, channel: 1, ..Cc::new(0.0, 74, 0) }, Cc { channel: 1, ..Cc::new(1.0, 74, 127) }];
        }
        t.items.push(item);
        p.tracks.push(t);
        p.markers.push(crate::Marker::new(0.5, "Verse"));
        p.regions.push(crate::project::Region { start: 1.0, end: 2.0, name: "Chorus".into(), color: None, matrix: Default::default() });
        p
    }

    #[test]
    fn exported_midi_reads_back_with_its_text_lyrics_names_and_markers() {
        let p = song();
        let smf = read(&export(&p, &Export::default()).unwrap(), "x").unwrap();
        assert_eq!((smf.tempo.as_ref().unwrap().num, smf.tempo.as_ref().unwrap().den), (3, 4));
        assert_eq!(smf.markers, [(1.0, "Verse".to_string())], "markers go in the conductor track");
        let part = &smf.parts[0];
        assert_eq!(part.name, "Lead");
        assert_eq!(part.notes[0].release_velocity, 71);
        assert_eq!(part.channel, 1);
        assert_eq!(part.notes.iter().map(|n| (n.start, n.pitch, n.channel)).collect::<Vec<_>>(), [(0.0, 60, 1), (1.0, 62, 1)]);
        assert_eq!(part.names, p.tracks[0].note_names);
        let lyrics: Vec<(f64, &str)> = part.text.iter().filter(|e| e.kind == TextKind::Lyric).map(|e| (e.beat, e.text.as_str())).collect();
        assert_eq!(lyrics, [(0.0, "Hel-"), (1.0, "lo")]);
        assert!(part.text.iter().any(|e| e.kind == TextKind::Cue && e.text == "Breath" && e.beat == 0.5));
        let values: Vec<u8> = part.cc.iter().map(|c| c.value).collect();
        assert!(values.len() > 60 && values.windows(2).all(|w| w[1] > w[0]) && values[0] == 0 && *values.last().unwrap() == 127, "a linear CC is written as its glide: {values:?}");
        let half = part.cc.iter().find(|c| (c.beat - 0.5).abs() < 1e-9).unwrap().value;
        assert!((62..=65).contains(&half), "half way up at the middle: {half}");
    }

    #[test]
    fn regions_go_in_as_cues_and_merging_makes_one_track() {
        let p = song();
        let bytes = export(&p, &Export { merge: true, note_names: false, markers: false, ..Export::default() }).unwrap();
        let raw = midly::Smf::parse(&bytes).unwrap();
        assert_eq!((raw.header.format, raw.tracks.len()), (midly::Format::SingleTrack, 1));
        let cue = raw.tracks[0].iter().find_map(|e| match e.kind {
            TrackEventKind::Meta(MetaMessage::CuePoint(t)) if t != b"Breath" => Some(t.to_vec()),
            _ => None,
        });
        assert_eq!(cue.as_deref(), Some(&b"Chorus"[..]));
        let smf = read(&bytes, "x").unwrap();
        assert!(smf.parts[0].names.is_empty() && smf.markers.is_empty());
        assert!(smf.parts[0].text.iter().any(|e| e.kind == TextKind::Cue && e.text == "Chorus" && e.beat == 2.0));
    }

    #[test]
    fn an_item_exports_on_its_own_from_its_start_with_the_channel_it_plays() {
        let mut p = song();
        let item = &mut p.tracks[0].items[0];
        item.position = 1.0;
        item.midi_channel = crate::MidiChannel::force(4);
        let smf = read(&export_item(&p.tracks[0].items[0], &p).unwrap(), "x").unwrap();
        assert_eq!(smf.parts.len(), 1);
        assert_eq!(smf.parts[0].channel, 4);
        assert_eq!(smf.parts[0].notes[0].start, 0.0);
        let only = read(&export(&p, &Export { tracks: Some(Vec::new()), ..Export::default() }).unwrap_or_default(), "x");
        assert!(only.is_err(), "no tracks picked writes nothing");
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
        assert_eq!(tempo.signatures, [crate::tempo::Signature { at: 3.0, num: 4, den: 4, pattern: None }]);
        assert_eq!(smf.markers, [(2.0, "Verse".to_string())]);
        let names: Vec<&str> = smf.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Piano", "song ch 3", "song ch 10"]);
        let p = &smf.parts[0];
        assert_eq!(p.notes, [Note { start: 0.0, length: 1.0, pitch: 60, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }, Note { start: 1.5, length: 0.5, pitch: 64, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }]);
        assert_eq!(p.cc, [Cc::new(0.0, 64, 127)]);
        assert_eq!(smf.parts[1].cc, [Cc { channel: 2, ..Cc::new(0.25, Cc::PITCH_BEND, 0x60) }]);
        assert_eq!(smf.parts[2].notes[0].channel, 9, "notes keep their channel");
        assert_eq!(smf.parts[2].notes[0].length, 0.25);
        assert!((smf.length - 3.0).abs() < 1e-9, "{}", smf.length);
    }

    #[test]
    fn a_files_tempo_map_takes_over_from_where_it_lands() {
        let mut file = Tempo::new(90.0, 3, 4);
        file.changes.push(Point::new(6.0, 140.0).shaped(Shape::Square));
        file.signatures.push(crate::tempo::Signature { at: 6.0, num: 7, den: 8, pattern: None });
        assert_eq!(splice_tempo(&Tempo::default(), 0.0, &file), file);
        let mut project = Tempo::default();
        project.changes.push(Point::new(20.0, 150.0));
        let out = splice_tempo(&project, 8.0, &file);
        assert_eq!((out.bpm, out.num, out.den), (120.0, 4, 4));
        let at: Vec<(f64, f64)> = out.changes.iter().map(|p| (p.at, p.value)).collect();
        assert_eq!(at, [(8.0, 90.0), (14.0, 140.0)]);
        assert_eq!(out.signatures, [crate::tempo::Signature { at: 8.0, num: 3, den: 4, pattern: None }, crate::tempo::Signature { at: 14.0, num: 7, den: 8, pattern: None }]);
        let mid = splice_tempo(&project, 9.0, &file);
        assert_eq!(mid.bar_qn(2.0), 1.0, "a file landing a beat into bar 3 cuts it short");
        assert_eq!(mid.bar_at_qn(9.0), 3.0, "and its own bars start where it lands");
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
