//! Per-note expression: how one note's pitch, pressure and timbre move while it sounds, as MPE
//! and CLAP note expressions carry it. A note with expression has an id, and its curves are
//! kept beside the notes, timed from the note's start so they travel with it.

use crate::project::Note;
use serde::{Deserialize, Serialize};

/// What a note's expression changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Expr {
    /// Bend in semitones, up to the width of the MIDI keyboard.
    Pitch,
    /// Pressure after the strike, from 0 to 1.
    Pressure,
    /// Brightness, MPE's slide (CC 74), from 0 to 1 with 0.5 as neutral.
    Timbre,
}

impl Expr {
    pub const ALL: [Expr; 3] = [Expr::Pitch, Expr::Pressure, Expr::Timbre];

    /// The value with no expression drawn.
    pub fn neutral(self) -> f32 {
        match self {
            Expr::Pitch | Expr::Pressure => 0.0,
            Expr::Timbre => 0.5,
        }
    }

    pub fn range(self) -> (f32, f32) {
        match self {
            Expr::Pitch => (-KEY_SPAN, KEY_SPAN),
            Expr::Pressure | Expr::Timbre => (0.0, 1.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Expr::Pitch => "Note pitch",
            Expr::Pressure => "Note pressure",
            Expr::Timbre => "Note timbre",
        }
    }
}

/// Semitones a member channel's pitch bend covers each way, MPE's default.
pub const PITCH_RANGE: f32 = 48.0;
/// The distance between MIDI keys 0 and 127, independent of the MPE wire format.
pub const KEY_SPAN: f32 = 127.0;

/// Only wide glides need a separate native value. Ordinary bends retain full
/// wheel precision and stay bit-identical to recorded controller gestures.
pub fn wide_cents(value: f32) -> i16 {
    if value.abs() > PITCH_RANGE { (value.clamp(-KEY_SPAN, KEY_SPAN) * 100.).round() as i16 } else { 0 }
}

/// A value at a beat from the note's start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExprPoint {
    /// Interpolation from here to the next point.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub shape: crate::Shape,
    /// Bezier curvature, from fast start (-1) to fast end (+1).
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tension: f32,
    pub at: f64,
    pub value: f32,
}

/// One kind of expression over one note: the note's id and its points in time order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NoteExpression {
    pub note: u32,
    pub kind: Expr,
    pub points: Vec<ExprPoint>,
}

impl ExprPoint {
    pub fn interpolation(self) -> crate::Shape {
        // Earlier projects stored only tension.
        match self.shape.base() {
            crate::Shape::Linear if self.tension != 0. => crate::Shape::Bezier,
            shape => shape,
        }
    }
}

/// Evaluate the same segment in the editor and the playback scheduler.
pub fn segment_value(a: &ExprPoint, b: &ExprPoint, at: f64) -> f32 {
    let t = ((at - a.at) / (b.at - a.at).max(1e-12)).clamp(0., 1.);
    let eased = a.interpolation().ease(a.tension as f64, t);
    a.value + (b.value - a.value) * eased as f32
}

impl NoteExpression {
    /// The value `at` beats into the note, interpolated between points and held past the ends.
    pub fn value_at(&self, at: f64) -> f32 {
        let p = &self.points;
        let Some(first) = p.first() else { return self.kind.neutral() };
        if at <= first.at {
            return first.value;
        }
        let next = p.partition_point(|point| point.at < at);
        if next > 0 && next < p.len() {
            return segment_value(&p[next - 1], &p[next], at);
        }
        p[p.len() - 1].value
    }
}

/// Give note `index` an id if it has none, and return it.
pub fn name_note(notes: &mut [Note], index: usize) -> Option<u32> {
    let next = notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
    let n = notes.get_mut(index)?;
    if n.id == 0 {
        n.id = next;
    }
    Some(n.id)
}

/// Set one note's curve of `kind`, clamped to its range and sorted; no points removes it.
pub fn set_curve(notes: &mut [Note], expression: &mut Vec<NoteExpression>, index: usize, kind: Expr, mut points: Vec<ExprPoint>) -> Option<()> {
    let id = name_note(notes, index)?;
    let (lo, hi) = kind.range();
    points.retain(|p| p.at.is_finite() && p.value.is_finite());
    points.iter_mut().for_each(|p| {
        p.at = p.at.max(0.0);
        p.tension = if p.tension.is_finite() { p.tension.clamp(-1., 1.) } else { 0. };
        p.value = p.value.clamp(lo, hi);
    });
    points.sort_by(|a, b| a.at.total_cmp(&b.at));
    expression.retain(|e| !(e.note == id && e.kind == kind));
    if !points.is_empty() {
        expression.push(NoteExpression { note: id, kind, points });
    }
    Some(())
}

/// Set the starting pitch relative to the key without flattening bends.
pub fn tune(notes: &mut [Note], curves: &mut Vec<NoteExpression>, i: usize, cents: f32) {
    let Some(note) = notes.get(i) else { return };
    if !cents.is_finite() { return; }
    let start = (cents / 100.).clamp(-KEY_SPAN, KEY_SPAN);
    if let Some(curve) = curves.iter_mut().find(|c| note.id != 0 && c.note == note.id && c.kind == Expr::Pitch && !c.points.is_empty()) {
        let shift = start - curve.value_at(0.);
        for point in &mut curve.points {
            point.value = (point.value + shift).clamp(-KEY_SPAN, KEY_SPAN);
        }
    } else if start != 0. {
        let _ = set_curve(notes, curves, i, Expr::Pitch, vec![ExprPoint { shape: Default::default(), at: 0., value: start, tension: 0. }]);
    }
}

/// Drop curves whose note has gone.
pub fn prune(notes: &[Note], expression: &mut Vec<NoteExpression>) {
    expression.retain(|e| notes.iter().any(|n| n.id == e.note));
}

/// After notes are copied, split or deleted: a copy sharing its original's id gets one of its
/// own with a copy of the curves, and curves whose note has gone are dropped.
pub fn tidy(notes: &mut [Note], expression: &mut Vec<NoteExpression>) {
    let mut next = notes.iter().map(|n| n.id).max().unwrap_or(0);
    let mut seen = std::collections::HashSet::new();
    for n in notes.iter_mut().filter(|n| n.id != 0) {
        if seen.insert(n.id) {
            continue;
        }
        next += 1;
        let copies: Vec<NoteExpression> = expression.iter().filter(|e| e.note == n.id).map(|e| NoteExpression { note: next, ..e.clone() }).collect();
        expression.extend(copies);
        n.id = next;
    }
    prune(notes, expression);
}

/// Convert the 14-bit wheel between a hardware device and the engine's
/// canonical MPE range. Never rescale master-channel or system messages.
pub fn scale_bend(mut message: [u8; 3], from: u8, to: u8) -> [u8; 3] {
    if from != to && to != 0 && matches!(message[0], 0xE1..=0xEF) {
        let centered = ((i32::from(message[2]) << 7) | i32::from(message[1])) - 8192;
        let value = ((centered as f32 * f32::from(from) / f32::from(to)).round() as i32 + 8192).clamp(0, 16383);
        message[1] = (value & 127) as u8;
        message[2] = (value >> 7) as u8;
    }
    message
}

/// Apply a controller's setting only after checking its original channel.
/// In standard mode expressive messages control the whole instrument.
pub fn device_input(mut message: [u8; 3], range: u8) -> [u8; 3] {
    if range == 0 {
        if matches!(message, [0xD0..=0xEF, _, _] | [0xB0..=0xBF, 74, _]) {
            message[0] &= 0xF0;
        }
        message
    } else {
        scale_bend(message, range, PITCH_RANGE as u8)
    }
}

#[test]
fn device_bends_use_the_same_pitch_in_both_directions() {
    let wheel = [0xE3, 0, 96];
    let canonical = device_input(wheel, 12);
    assert_eq!(canonical, [0xE3, 0, 72]);
    assert_eq!(scale_bend(canonical, 48, 12), wheel);
    assert_eq!(scale_bend([0xE2, 0, 0], 48, 2), [0xE2, 0, 0]);
    assert_eq!(scale_bend([0xE2, 127, 127], 48, 2), [0xE2, 127, 127]);
    assert_eq!(device_input([0xE0, 0, 96], 12), [0xE0, 0, 96]);
    assert_eq!(device_input(wheel, 0), [0xE0, 0, 96]);
    assert_eq!(device_input([0xD3, 60, 0], 0), [0xD0, 60, 0]);
    assert_eq!(device_input([0xB3, 74, 99], 0), [0xB0, 74, 99]);
    assert_eq!(device_input([0x93, 60, 80], 0), [0x93, 60, 80]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64) -> Note {
        Note { start, length: 1.0, pitch: 60, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }
    }

    #[test]
    fn curved_segments_keep_endpoints_and_bend_in_both_directions() {
        let b = ExprPoint { shape: Default::default(), at: 1., value: 1., tension: 0. };
        let mut a = ExprPoint { shape: Default::default(), at: 0., value: 0., tension: -0.7 };
        assert!(segment_value(&a, &b, 0.5) > 0.5);
        a.tension = 0.7;
        assert!(segment_value(&a, &b, 0.5) < 0.5);
        assert_eq!(segment_value(&a, &b, 0.), 0.);
        assert_eq!(segment_value(&a, &b, 1.), 1.);
    }

    #[test]
    fn a_curve_names_its_note_and_reads_between_points() {
        let mut notes = vec![note(0.0), note(1.0)];
        let mut e = Vec::new();
        set_curve(&mut notes, &mut e, 1, Expr::Pitch, vec![ExprPoint { shape: Default::default(), tension: 0., at: 0.5, value: 2.0 }, ExprPoint { shape: Default::default(), tension: 0., at: 0.0, value: 0.0 }, ExprPoint { shape: Default::default(), tension: 0., at: 0.75, value: 199.0 }]).unwrap();
        assert_eq!((notes[0].id, notes[1].id), (0, 1));
        assert_eq!(e[0].points[2].value, KEY_SPAN, "clamped");
        assert_eq!(e[0].value_at(0.25), 1.0);
        assert_eq!(e[0].value_at(-1.0), 0.0);
        set_curve(&mut notes, &mut e, 0, Expr::Timbre, vec![ExprPoint { shape: Default::default(), tension: 0., at: 0.0, value: 0.9 }]).unwrap();
        assert_eq!(notes[0].id, 2);
        set_curve(&mut notes, &mut e, 1, Expr::Pitch, Vec::new()).unwrap();
        assert_eq!(e.len(), 1, "no points takes the curve away");
        notes.push(notes[0]);
        tidy(&mut notes, &mut e);
        assert_eq!((notes[0].id, notes[2].id, e.len()), (2, 3, 2), "a copied note gets its own id and curves");
        notes.remove(0);
        notes.pop();
        prune(&notes, &mut e);
        assert!(e.is_empty(), "a deleted note's curves go with it");
    }
}
