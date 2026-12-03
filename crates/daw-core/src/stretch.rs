//! Time stretching and pitch shifting audio items. An item's take plays along its own stretched
//! timeline, the one its `offset` counts in; a [`Warp`] maps that timeline to the source.

use serde::{Deserialize, Serialize};

/// Pins a moment of the source to a place in the stretched take; audio between markers is
/// stretched to fit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StretchMarker {
    /// Seconds along the stretched take, the timeline the item's offset counts in.
    pub pos: f64,
    /// Seconds into the source that play there.
    pub source: f64,
}

pub const MIN_RATE: f64 = 0.05;
pub const MAX_RATE: f64 = 20.0;
/// The closest two markers can be, in seconds.
pub const MIN_GAP: f64 = 0.002;

/// The map from an item's stretched timeline to its source, and how its pitch moves.
#[derive(Clone, Debug, PartialEq)]
pub struct Warp {
    /// In order, with both `pos` and `source` rising.
    pub markers: Vec<StretchMarker>,
    /// Source seconds per second outside the markers.
    pub rate: f64,
    pub semitones: f64,
    pub preserve_pitch: bool,
}

impl Warp {
    /// Markers sorted, with any that would run the source backwards or stall it dropped.
    pub fn new(markers: &[StretchMarker], rate: f64, semitones: f64, preserve_pitch: bool) -> Self {
        let mut sorted: Vec<StretchMarker> = markers.iter().copied().filter(|m| m.pos.is_finite() && m.source.is_finite()).collect();
        sorted.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        let mut kept: Vec<StretchMarker> = Vec::with_capacity(sorted.len());
        for m in sorted {
            if kept.last().is_none_or(|l| m.pos - l.pos >= MIN_GAP && m.source - l.source >= MIN_GAP * MIN_RATE) {
                kept.push(m);
            }
        }
        let rate = if rate.is_finite() { rate.clamp(MIN_RATE, MAX_RATE) } else { 1.0 };
        Warp { markers: kept, rate, semitones: if semitones.is_finite() { semitones.clamp(-48.0, 48.0) } else { 0.0 }, preserve_pitch }
    }

    pub fn is_identity(&self) -> bool {
        self.markers.is_empty() && self.rate == 1.0 && self.semitones == 0.0
    }

    /// The source seconds that play `pos` seconds along the stretched take.
    pub fn source_at(&self, pos: f64) -> f64 {
        let m = &self.markers;
        let i = m.partition_point(|k| k.pos <= pos);
        match (i.checked_sub(1).map(|j| m[j]), m.get(i)) {
            (Some(a), Some(b)) => a.source + (pos - a.pos) * (b.source - a.source) / (b.pos - a.pos),
            (Some(a), None) => a.source + (pos - a.pos) * self.rate,
            (None, Some(b)) => b.source + (pos - b.pos) * self.rate,
            (None, None) => pos * self.rate,
        }
    }

    /// Where along the stretched take `source` seconds of the source play.
    pub fn pos_at(&self, source: f64) -> f64 {
        let m = &self.markers;
        let i = m.partition_point(|k| k.source <= source);
        match (i.checked_sub(1).map(|j| m[j]), m.get(i)) {
            (Some(a), Some(b)) => a.pos + (source - a.source) * (b.pos - a.pos) / (b.source - a.source),
            (Some(a), None) => a.pos + (source - a.source) / self.rate,
            (None, Some(b)) => b.pos + (source - b.source) / self.rate,
            (None, None) => source / self.rate,
        }
    }

    /// Source seconds played per second at `pos`.
    pub fn speed_at(&self, pos: f64) -> f64 {
        let m = &self.markers;
        let i = m.partition_point(|k| k.pos <= pos);
        match (i.checked_sub(1).map(|j| m[j]), m.get(i)) {
            (Some(a), Some(b)) => (b.source - a.source) / (b.pos - a.pos),
            _ => self.rate,
        }
    }

    /// How much frequencies are multiplied by at `pos`.
    pub fn transpose_at(&self, pos: f64) -> f64 {
        let shift = (self.semitones / 12.0).exp2();
        if self.preserve_pitch { shift } else { shift * self.speed_at(pos) }
    }

    /// Changes whenever the stretched sound would.
    pub fn key(&self) -> u64 {
        let mut h = Fnv::default();
        h.put(self.rate.to_bits());
        h.put(self.semitones.to_bits());
        h.put(self.preserve_pitch as u64);
        for m in &self.markers {
            h.put(m.pos.to_bits());
            h.put(m.source.to_bits());
        }
        h.0
    }
}

pub(crate) struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn put(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
}

/// `markers` moved onto the nearest of `grid` (stretched-take seconds, rising), keeping them in
/// order and apart; markers that would land on the one before are dropped.
pub fn quantise(markers: &[StretchMarker], snap: impl Fn(f64) -> f64) -> Vec<StretchMarker> {
    let mut out: Vec<StretchMarker> = Vec::with_capacity(markers.len());
    for m in markers {
        let pos = snap(m.pos);
        if out.last().is_none_or(|l| pos - l.pos >= MIN_GAP) {
            out.push(StretchMarker { pos, source: m.source });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pos: f64, source: f64) -> StretchMarker {
        StretchMarker { pos, source }
    }

    #[test]
    fn markers_stretch_the_audio_between_them_and_the_rate_plays_outside() {
        let w = Warp::new(&[m(2.0, 1.0), m(1.0, 1.0 - 1.0), m(4.0, 2.0)], 1.0, 0.0, true);
        assert_eq!(w.markers.len(), 3);
        assert_eq!(w.source_at(1.5), 0.5);
        assert_eq!(w.source_at(3.0), 1.5);
        assert_eq!(w.source_at(5.0), 3.0);
        assert_eq!(w.source_at(0.0), -1.0);
        for s in [-1.0, 0.25, 1.0, 1.7, 2.0, 9.0] {
            assert!((w.source_at(w.pos_at(s)) - s).abs() < 1e-12, "{s}");
        }
        assert_eq!(w.speed_at(3.0), 0.5);
        assert_eq!(w.speed_at(9.0), 1.0);
    }

    #[test]
    fn markers_that_would_run_the_source_backwards_are_dropped() {
        let w = Warp::new(&[m(1.0, 1.0), m(2.0, 0.5), m(3.0, 3.0)], 1.0, 0.0, true);
        assert_eq!(w.markers, vec![m(1.0, 1.0), m(3.0, 3.0)]);
    }

    #[test]
    fn pitch_follows_the_rate_unless_it_is_preserved() {
        let tape = Warp::new(&[], 2.0, 12.0, false);
        assert!((tape.transpose_at(0.0) - 4.0).abs() < 1e-12);
        let kept = Warp::new(&[], 2.0, 12.0, true);
        assert!((kept.transpose_at(0.0) - 2.0).abs() < 1e-12);
        assert!(Warp::new(&[], 1.0, 0.0, false).is_identity());
        assert_ne!(tape.key(), kept.key());
    }

    #[test]
    fn quantising_keeps_markers_in_order_and_apart() {
        let q = quantise(&[m(0.9, 1.0), m(1.05, 1.2), m(2.2, 2.0)], |p| p.round());
        assert_eq!(q, vec![m(1.0, 1.0), m(2.0, 2.0)]);
    }
}
