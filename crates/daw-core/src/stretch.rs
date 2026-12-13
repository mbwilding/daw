//! Time stretching and pitch shifting audio items. An item's take plays along its own stretched
//! timeline, the one its `offset` counts in; a [`Warp`] maps that timeline to the source.

use serde::{Deserialize, Serialize};

/// Pins a moment of the source to a place in the stretched take; audio between markers is
/// stretched to fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StretchMarker {
    /// Seconds along the stretched take, the timeline the item's offset counts in.
    pub pos: f64,
    /// Seconds into the source that play there.
    pub source: f64,
    /// How the rate changes on the way to the next marker, as REAPER's slope: from the
    /// stretch's average times `1 - slope` at this marker to times `1 + slope` at the next.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub slope: f64,
}

/// How an item's audio is stretched and pitch shifted, as REAPER's take pitch shift mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StretchMode {
    /// Signalsmith Stretch, a phase vocoder: clean on most material.
    #[default]
    Signalsmith,
    /// REAPER's Simple windowed: the source cut into grains `window_ms` long that crossfade
    /// over `fade_ms`. Cheap, and clear on speech and drums; sustained notes can flutter.
    Windowed { window_ms: f32, fade_ms: f32 },
}

impl StretchMode {
    /// REAPER's Simple windowed windows, in the order of its submodes.
    pub const WINDOWS: [f32; 10] = [50.0, 75.0, 100.0, 150.0, 225.0, 300.0, 40.0, 30.0, 20.0, 10.0];
    /// Each window's fades, as fractions of it.
    pub const FADES: [f32; 4] = [2.0, 3.0, 5.0, 7.0];
    pub const MAX_WINDOW_MS: f32 = 300.0;

    /// A windowed mode, its window from 5 to 300 ms and its fade from 1 ms to half of that.
    pub fn windowed(window_ms: f32, fade_ms: f32) -> Self {
        let window_ms = if window_ms.is_finite() { window_ms.clamp(5.0, Self::MAX_WINDOW_MS) } else { 50.0 };
        let fade_ms = if fade_ms.is_finite() { fade_ms.clamp(1.0, window_ms / 2.0) } else { window_ms / 2.0 };
        StretchMode::Windowed { window_ms, fade_ms }
    }

    /// REAPER's pitch shift mode number (mode << 16 | submode): its Simple windowed modes come
    /// in as ours; every other engine plays with Signalsmith. `None` for -1, the project's.
    pub fn from_rpp(v: i64) -> Option<Self> {
        if v < 0 {
            return None;
        }
        let (mode, sub) = (v >> 16, (v & 0xFFFF) as usize);
        Some(match (mode, sub) {
            (2, 40) => Self::windowed(5.0, 2.0),
            (2, s) if s < 40 => {
                let w = Self::WINDOWS[s / 4];
                Self::windowed(w, (w / Self::FADES[s % 4]).floor())
            }
            _ => StretchMode::Signalsmith,
        })
    }

    pub fn label(&self) -> String {
        match self {
            StretchMode::Signalsmith => "Signalsmith Stretch".into(),
            StretchMode::Windowed { window_ms, fade_ms } => format!("Simple windowed: {window_ms} ms, {fade_ms} ms fades"),
        }
    }
}

impl StretchMarker {
    pub fn new(pos: f64, source: f64) -> Self {
        StretchMarker { pos, source, slope: 0.0 }
    }
}

/// The furthest a slope goes, short of stopping the source at one end.
pub const MAX_SLOPE: f64 = 0.99;

/// Of the way from marker `a` to `b` along the source, how far along the take it plays, when
/// `u` of the way along the take: the rate rises from `1 - s` to `1 + s` times the average.
fn sloped(u: f64, s: f64) -> f64 {
    u + s * (u * u - u)
}

/// The inverse of [`sloped`]: how far along the take `x` of the way along the source plays.
fn unsloped(x: f64, s: f64) -> f64 {
    if s.abs() < 1e-12 {
        return x;
    }
    let b = 1.0 - s;
    (-b + (b * b + 4.0 * s * x).max(0.0).sqrt()) / (2.0 * s)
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
    /// What stretches it.
    pub mode: StretchMode,
    /// A take pitch envelope: semitones more at seconds along the stretched take.
    pub bend: crate::Curve,
}

impl Warp {
    /// Markers sorted, with any that would run the source backwards or stall it dropped.
    pub fn new(markers: &[StretchMarker], rate: f64, semitones: f64, preserve_pitch: bool) -> Self {
        let mut sorted: Vec<StretchMarker> = markers.iter().copied().filter(|m| m.pos.is_finite() && m.source.is_finite()).collect();
        sorted.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        let mut kept: Vec<StretchMarker> = Vec::with_capacity(sorted.len());
        for mut m in sorted {
            m.slope = if m.slope.is_finite() { m.slope.clamp(-MAX_SLOPE, MAX_SLOPE) } else { 0.0 };
            if kept.last().is_none_or(|l| m.pos - l.pos >= MIN_GAP && m.source - l.source >= MIN_GAP * MIN_RATE) {
                kept.push(m);
            }
        }
        if let Some(l) = kept.last_mut() {
            l.slope = 0.0;
        }
        let rate = if rate.is_finite() { rate.clamp(MIN_RATE, MAX_RATE) } else { 1.0 };
        Warp { markers: kept, rate, semitones: if semitones.is_finite() { semitones.clamp(-48.0, 48.0) } else { 0.0 }, preserve_pitch, bend: crate::Curve::default(), mode: StretchMode::Signalsmith }
    }

    pub fn is_identity(&self) -> bool {
        // Surgical edits pin attacks even when they are already on the grid. Keep the
        // pins editable, but leave the audio untouched if the entire map is linear 1:1.
        self.rate == 1.0 && self.semitones == 0.0 && self.bend.points.iter().all(|p| p.value == 0.0)
            && self.markers.iter().all(|m| m.pos == m.source && m.slope == 0.0)
    }

    /// The source seconds that play `pos` seconds along the stretched take.
    pub fn source_at(&self, pos: f64) -> f64 {
        let m = &self.markers;
        let i = m.partition_point(|k| k.pos <= pos);
        match (i.checked_sub(1).map(|j| m[j]), m.get(i)) {
            (Some(a), Some(b)) => a.source + sloped((pos - a.pos) / (b.pos - a.pos), a.slope) * (b.source - a.source),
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
            (Some(a), Some(b)) => a.pos + unsloped((source - a.source) / (b.source - a.source), a.slope) * (b.pos - a.pos),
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
            (Some(a), Some(b)) => (b.source - a.source) / (b.pos - a.pos) * (1.0 + a.slope * (2.0 * (pos - a.pos) / (b.pos - a.pos) - 1.0)),
            _ => self.rate,
        }
    }

    /// How much frequencies are multiplied by at `pos`.
    pub fn transpose_at(&self, pos: f64) -> f64 {
        let bend = self.bend.value_at(pos).unwrap_or(0.0);
        let shift = ((self.semitones + bend) / 12.0).exp2();
        if self.preserve_pitch { shift } else { shift * self.speed_at(pos) }
    }

    /// Changes whenever the stretched sound would.
    pub fn key(&self) -> u64 {
        let mut h = Fnv::default();
        h.put(self.rate.to_bits());
        h.put(self.semitones.to_bits());
        if let StretchMode::Windowed { window_ms, fade_ms } = self.mode {
            h.put((window_ms.to_bits() as u64) << 32 | fade_ms.to_bits() as u64);
        }
        h.put(self.preserve_pitch as u64);
        for m in &self.markers {
            h.put(m.pos.to_bits());
            h.put(m.source.to_bits());
            h.put(m.slope.to_bits());
        }
        for p in &self.bend.points {
            h.put(p.at.to_bits());
            h.put(p.value.to_bits());
            h.put(p.shape as u64 ^ p.tension.to_bits());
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
pub fn quantize(markers: &[StretchMarker], snap: impl Fn(f64) -> f64) -> Vec<StretchMarker> {
    let mut out: Vec<StretchMarker> = Vec::with_capacity(markers.len());
    for m in markers {
        let pos = snap(m.pos);
        if out.last().is_none_or(|l| pos - l.pos >= MIN_GAP) {
            out.push(StretchMarker { pos, ..*m });
        }
    }
    out
}

/// How dragging a marker's rate changes the markers, as Reaper's rate modifiers do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateEdit {
    /// Change the stretch after the marker too.
    pub both: bool,
    /// Keep the markers where they are and slide the source under them.
    pub contents: bool,
    /// Carry every later marker along by as much, so their stretches keep their rates.
    pub ripple: bool,
}

fn rate(a: StretchMarker, b: StretchMarker) -> f64 {
    (b.source - a.source) / (b.pos - a.pos)
}

/// `markers` with the rate of the stretch before marker `k` (and after it, for `both`) times
/// `factor`, and how far the take after them moved. `None` when that would cross a marker.
pub fn edit_rate(markers: &[StretchMarker], k: usize, factor: f64, how: RateEdit) -> Option<(Vec<StretchMarker>, f64)> {
    let n = markers.len();
    if k == 0 || k >= n || !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let last = if how.both && k + 1 < n { k + 1 } else { k };
    let mut out = markers.to_vec();
    for j in k..=last {
        let r = (rate(markers[j - 1], markers[j]) * factor).clamp(MIN_RATE, MAX_RATE);
        if how.contents {
            out[j].source = out[j - 1].source + r * (markers[j].pos - markers[j - 1].pos);
        } else {
            out[j].pos = out[j - 1].pos + (markers[j].source - markers[j - 1].source) / r;
        }
    }
    let moved = if how.contents { out[last].source - markers[last].source } else { out[last].pos - markers[last].pos };
    if how.ripple {
        for m in &mut out[last + 1..] {
            if how.contents {
                m.source += moved;
            } else {
                m.pos += moved;
            }
        }
    }
    let apart = out.windows(2).all(|w| w[1].pos - w[0].pos >= MIN_GAP && w[1].source - w[0].source >= MIN_GAP * MIN_RATE);
    apart.then_some((out, if how.contents || !how.ripple { 0.0 } else { moved }))
}

/// [`edit_rate`] taken as far towards `factor` as it can go without crossing a marker.
pub fn edit_rate_within(markers: &[StretchMarker], k: usize, factor: f64, how: RateEdit) -> Option<(Vec<StretchMarker>, f64)> {
    if let Some(done) = edit_rate(markers, k, factor, how) {
        return Some(done);
    }
    let (mut ok, mut bad) = (0.0f64, factor.ln());
    for _ in 0..40 {
        let mid = (ok + bad) / 2.0;
        if edit_rate(markers, k, mid.exp(), how).is_some() {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    edit_rate(markers, k, ok.exp(), how)
}

/// `markers` with marker `k` playing the source that was `by` seconds before it, so the sound
/// slides under it by `by`.
pub fn move_contents(markers: &[StretchMarker], k: usize, by: f64, rate_outside: f64) -> Option<Vec<StretchMarker>> {
    let w = Warp::new(markers, rate_outside, 0.0, true);
    let m = *markers.get(k)?;
    let lo = k.checked_sub(1).map_or(f64::MIN, |j| markers[j].source + MIN_GAP * MIN_RATE);
    let hi = markers.get(k + 1).map_or(f64::MAX, |n| n.source - MIN_GAP * MIN_RATE);
    let mut out = markers.to_vec();
    out[k].source = w.source_at(m.pos - by).clamp(lo, hi);
    Some(out)
}

/// `markers` with marker `k` and the one after it moved together to put `k` at `pos`, keeping
/// the stretch between them as it is.
pub fn move_pair(markers: &[StretchMarker], k: usize, pos: f64) -> Option<Vec<StretchMarker>> {
    let (a, b) = (*markers.get(k)?, *markers.get(k + 1)?);
    let lo = k.checked_sub(1).map_or(f64::MIN, |j| markers[j].pos + MIN_GAP);
    let hi = markers.get(k + 2).map_or(f64::MAX, |n| n.pos - MIN_GAP - (b.pos - a.pos));
    let by = pos.clamp(lo, hi.max(lo)) - a.pos;
    let mut out = markers.to_vec();
    out[k].pos += by;
    out[k + 1].pos += by;
    Some(out)
}

/// The rate of the stretch before marker `k`.
pub fn rate_before(markers: &[StretchMarker], k: usize) -> Option<f64> {
    (k > 0 && k < markers.len()).then(|| rate(markers[k - 1], markers[k]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pos: f64, source: f64) -> StretchMarker {
        StretchMarker::new(pos, source)
    }

    #[test]
    fn rate_edits_follow_reapers_modifiers() {
        let ms = [m(0.0, 0.0), m(1.0, 1.0), m(2.0, 2.0), m(3.0, 3.0)];
        let (ripple, moved) = edit_rate(&ms, 1, 2.0, RateEdit { ripple: true, ..Default::default() }).unwrap();
        assert_eq!(ripple, [m(0.0, 0.0), m(0.5, 1.0), m(1.5, 2.0), m(2.5, 3.0)]);
        assert_eq!(moved, -0.5);
        let (kept, moved) = edit_rate(&ms, 1, 2.0, RateEdit::default()).unwrap();
        assert_eq!((kept[1], kept[2], moved), (m(0.5, 1.0), m(2.0, 2.0), 0.0));
        assert_eq!(rate_before(&kept, 2), Some(2.0 / 3.0), "the next stretch takes up the change");
        let (contents, _) = edit_rate(&ms, 1, 1.5, RateEdit { contents: true, ..Default::default() }).unwrap();
        assert_eq!((contents[1], contents[2]), (m(1.0, 1.5), m(2.0, 2.0)));
        assert!(edit_rate(&ms, 1, 3.0, RateEdit { contents: true, ..Default::default() }).is_none(), "can't run past the next marker");
        let (stopped, _) = edit_rate_within(&ms, 1, 3.0, RateEdit { contents: true, ..Default::default() }).unwrap();
        assert!(stopped[1].source > 1.99 && stopped[1].source < 2.0);
        let (both, moved) = edit_rate(&ms, 1, 0.5, RateEdit { both: true, ripple: true, ..Default::default() }).unwrap();
        assert_eq!((both[1], both[2], both[3], moved), (m(2.0, 1.0), m(4.0, 2.0), m(5.0, 3.0), 2.0));
        assert!(edit_rate(&ms, 0, 2.0, RateEdit::default()).is_none());
    }

    #[test]
    fn contents_slide_under_a_marker_and_pairs_move_together() {
        let ms = [m(0.0, 0.0), m(1.0, 1.0), m(2.0, 2.0), m(4.0, 4.0)];
        let slid = move_contents(&ms, 1, 0.25, 1.0).unwrap();
        assert_eq!(slid[1], m(1.0, 0.75));
        let pair = move_pair(&ms, 1, 1.5).unwrap();
        assert_eq!((pair[1], pair[2]), (m(1.5, 1.0), m(2.5, 2.0)));
        let stopped = move_pair(&ms, 1, 9.0).unwrap();
        assert!(stopped[2].pos <= 4.0 - MIN_GAP + 1e-12);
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
    fn a_slope_speeds_the_stretch_up_across_it_and_keeps_its_ends() {
        let a = StretchMarker { slope: 0.5, ..m(0.0, 0.0) };
        let w = Warp::new(&[a, m(2.0, 2.0)], 1.0, 0.0, true);
        assert_eq!(w.source_at(2.0), 2.0);
        assert!((w.speed_at(0.0) - 0.5).abs() < 1e-12 && (w.speed_at(2.0 - 1e-9) - 1.5).abs() < 1e-6);
        assert!((w.source_at(1.0) - 0.75).abs() < 1e-12, "slow at the start, so less of the source by the middle");
        for s in [0.1, 0.75, 1.3, 1.99] {
            assert!((w.source_at(w.pos_at(s)) - s).abs() < 1e-9, "{s}");
        }
        assert_ne!(w.key(), Warp::new(&[m(0.0, 0.0), m(2.0, 2.0)], 1.0, 0.0, true).key());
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
    fn quantizing_keeps_markers_in_order_and_apart() {
        let q = quantize(&[m(0.9, 1.0), m(1.05, 1.2), m(2.2, 2.0)], |p| p.round());
        assert_eq!(q, vec![m(1.0, 1.0), m(2.0, 2.0)]);
    }
}
