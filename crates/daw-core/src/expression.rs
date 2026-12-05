//! Per-note expression: how one note's pitch, pressure and timbre move while it sounds, as MPE
//! and CLAP note expressions carry it. A note with expression has an id, and its curves are
//! kept beside the notes, timed from the note's start so they travel with it.

use crate::project::Note;
use serde::{Deserialize, Serialize};

/// What a note's expression changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Expr {
    /// Bend in semitones, up to 48 either way.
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
            Expr::Pitch => (-PITCH_RANGE, PITCH_RANGE),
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

/// A value at a beat from the note's start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExprPoint {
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

impl NoteExpression {
    /// The value `at` beats into the note, straight between points and held past the ends.
    pub fn value_at(&self, at: f64) -> f32 {
        let p = &self.points;
        let Some(first) = p.first() else { return self.kind.neutral() };
        if at <= first.at {
            return first.value;
        }
        for w in p.windows(2) {
            if at < w[1].at {
                let t = ((at - w[0].at) / (w[1].at - w[0].at).max(1e-12)) as f32;
                return w[0].value + (w[1].value - w[0].value) * t;
            }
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
        p.value = p.value.clamp(lo, hi);
    });
    points.sort_by(|a, b| a.at.total_cmp(&b.at));
    expression.retain(|e| !(e.note == id && e.kind == kind));
    if !points.is_empty() {
        expression.push(NoteExpression { note: id, kind, points });
    }
    Some(())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64) -> Note {
        Note { start, length: 1.0, pitch: 60, velocity: 100, id: 0, muted: false, channel: 0 }
    }

    #[test]
    fn a_curve_names_its_note_and_reads_between_points() {
        let mut notes = vec![note(0.0), note(1.0)];
        let mut e = Vec::new();
        set_curve(&mut notes, &mut e, 1, Expr::Pitch, vec![ExprPoint { at: 0.5, value: 2.0 }, ExprPoint { at: 0.0, value: 0.0 }, ExprPoint { at: 0.75, value: 99.0 }]).unwrap();
        assert_eq!((notes[0].id, notes[1].id), (0, 1));
        assert_eq!(e[0].points[2].value, PITCH_RANGE, "clamped");
        assert_eq!(e[0].value_at(0.25), 1.0);
        assert_eq!(e[0].value_at(-1.0), 0.0);
        set_curve(&mut notes, &mut e, 0, Expr::Timbre, vec![ExprPoint { at: 0.0, value: 0.9 }]).unwrap();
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
