//! Distinguish straight and triplet subdivisions locally in musical time.
use crate::tempo::{Step, TempoMap};
use std::collections::BTreeMap;

#[derive(Default)]
struct Votes {
    straight: bool,
    triplet: u8,
}

/// A group is four straight subdivisions, restarting at every bar. Only
/// notes exclusive to one grid count. Repeated hits at the same phase
/// cannot turn a swung pair into a full triplet.
pub struct Rhythm<'a> {
    map: &'a TempoMap,
    unit: f64,
    groups: BTreeMap<(i32, i64), Votes>,
}

impl<'a> Rhythm<'a> {
    pub fn new(map: &'a TempoMap, division: u32, attacks: &[f64]) -> Self {
        let mut r = Self { map, unit: 4.0 / division.max(1) as f64, groups: BTreeMap::new() };
        for &t in attacks {
            let (key, x) = r.position(t);
            let votes = r.groups.entry(key).or_default();
            let phase = x.rem_euclid(2.0);
            if (phase - 1.0).abs() < 0.16 { votes.straight = true; }
            if (phase - 2.0 / 3.0).abs() < 0.16 { votes.triplet |= 1; }
            if (phase - 4.0 / 3.0).abs() < 0.16 { votes.triplet |= 2; }
        }
        r
    }

    fn position(&self, secs: f64) -> ((i32, i64), f64) {
        let q = self.map.qn_at(secs);
        let (bar, start, ..) = self.map.measure_at(q);
        let x = (q - start) / self.unit;
        ((bar, (x / 4.0).floor() as i64), x)
    }

    /// Preserve unclear syncopation and notes already within 3 ms of a
    /// grid line. Cap corrections relative to the subdivision at fast tempos.
    pub fn target(&self, secs: f64) -> f64 {
        let (key, x) = self.position(secs);
        let step = match self.groups.get(&key) {
            Some(Votes { straight: false, triplet: 3 }) => self.unit * 2.0 / 3.0,
            Some(Votes { straight: true, triplet: 0 }) => self.unit,
            _ if (x - (x / 2.0).round() * 2.0).abs() < 0.16 => self.unit * 2.0,
            _ => return secs,
        };
        let q = self.map.qn_at(secs);
        let grid = self.map.tempo().snap_qn(q, Step::Qn(step));
        let goal = self.map.secs_at(grid);
        if (grid - q).abs() > 0.22 * step.min(self.unit) || (goal - secs).abs() < 0.003 { secs } else { goal }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_triplet_and_ambiguous_figures_across_a_tempo_change() {
        let mut tempo = crate::Tempo::new(150.0, 4, 4);
        tempo.changes.push(crate::Point::new(4.0, 110.0).shaped(crate::Shape::Square));
        let map = TempoMap::new(tempo);
        let notes = [3.25, 3.75, 4.0 + 1.0/3.0, 4.0 + 2.0/3.0, 5.0 + 1.0/3.0, 6.25];
        let mut times = notes.map(|q| map.secs_at(q) + 0.008);
        times[5] -= 0.007;
        let rhythm = Rhythm::new(&map, 16, &times);
        for i in 0..4 {
            assert!((rhythm.target(times[i]) - map.secs_at(notes[i])).abs() < 1e-8);
        }
        assert_eq!(rhythm.target(times[4]), times[4]);
        assert_eq!(rhythm.target(times[5]), times[5]);
    }
}
