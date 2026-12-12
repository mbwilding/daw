//! Lines through points with a shape for each stretch between them: automation, and the
//! tempo map.

use serde::{Deserialize, Serialize};

/// How a line gets from one point to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Straight there.
    #[default]
    Linear,
    /// Stay put, then jump at the next point.
    Square,
    /// Ease out and in: slow at both ends.
    Slow,
    /// Move quickly at first, then settle.
    FastStart,
    /// Start slowly, then move quickly at the end.
    FastEnd,
    /// Bend by the point's tension: towards a fast start below 0, a fast end above.
    Bezier,
    /// Imported dB points connected in linear amplitude.
    LinearGain,
    /// Imported dB points connected in REAPER fader position.
    LinearFader,
}

impl Shape {
    // Only offer shapes that also make sense for tempo, MIDI and arbitrary parameters.
    pub const ALL: [Shape; 6] = [Shape::Linear, Shape::Square, Shape::Slow, Shape::FastStart, Shape::FastEnd, Shape::Bezier];

    pub fn label(self) -> &'static str {
        match self {
            Shape::Linear => "Linear",
            Shape::Square => "Square",
            Shape::Slow => "Slow start/end",
            Shape::FastStart => "Fast start",
            Shape::FastEnd => "Fast end",
            Shape::Bezier => "Bezier",
            Shape::LinearGain => "Linear gain",
            Shape::LinearFader => "Linear fader",
        }
    }

    /// How far along the way from 0 to 1 the line is at `u` of the stretch.
    pub fn ease(self, tension: f64, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Shape::Linear | Shape::LinearGain | Shape::LinearFader => u,
            Shape::Square => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Shape::Slow => u * u * (3.0 - 2.0 * u),
            Shape::FastStart => 1.0 - (1.0 - u).powi(3),
            Shape::FastEnd => u.powi(3),
            Shape::Bezier => {
                let t = tension.clamp(-1.0, 1.0);
                if t >= 0.0 { u.powf(1.0 + 3.0 * t) } else { 1.0 - (1.0 - u).powf(1.0 - 3.0 * t) }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Point {
    /// Where the point sits: seconds for automation, quarter notes for tempo.
    pub at: f64,
    pub value: f64,
    /// The shape of the stretch from here to the next point.
    #[serde(default)]
    pub shape: Shape,
    /// How far a bezier stretch bends, from -1 to 1.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub tension: f64,
}

/// REAPER's fader: gain is `FADER_K * x * (1 + x)` where `x` is the cube of the fader's place
/// from 0 to 1, so the top is +12 dB and unity sits at 716.2 of 1000.
const FADER_K: f64 = 1.990_535_852_767_486;

/// The gain at a place on REAPER's fader, from 0 to 1000.
pub(crate) fn fader_gain(pos: f64) -> f64 {
    let x = (pos.max(0.0) / 1000.0).powi(3);
    FADER_K * x * (1.0 + x)
}

/// Where on REAPER's fader a gain sits, from 0 to 1000.
pub(crate) fn fader_pos(gain: f64) -> f64 {
    let x = ((1.0 + 4.0 * gain.max(0.0) / FADER_K).sqrt() - 1.0) / 2.0;
    1000.0 * x.cbrt()
}

impl Point {
    pub fn new(at: f64, value: f64) -> Point {
        Point { at, value, shape: Shape::Linear, tension: 0.0 }
    }

    /// Evaluate the stretch in its authored scale. Values exposed to the lane stay in dB
    /// for volume, so editing, drawing and rendering all use the same endpoints.
    pub fn interpolate(self, next: Point, u: f64) -> f64 {
        let t = self.shape.ease(self.tension, u);
        if !matches!(self.shape, Shape::LinearGain | Shape::LinearFader) {
            return self.value + (next.value - self.value) * t;
        }
        if t == 0.0 || self.value == next.value { return self.value }
        if t == 1.0 { return next.value }
        let position = |db: f64| {
            let gain = if db <= crate::automation::VOLUME_MIN { 0.0 } else { 10f64.powf(db / 20.0) };
            if self.shape == Shape::LinearFader { fader_pos(gain) } else { gain }
        };
        let a = position(self.value);
        let pos = a + (position(next.value) - a) * t;
        let gain = if self.shape == Shape::LinearFader { fader_gain(pos) } else { pos };
        (20.0 * gain.log10()).max(crate::automation::VOLUME_MIN)
    }

    pub fn shaped(self, shape: Shape) -> Point {
        Point { shape, ..self }
    }
}

/// Points in order of `at`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Curve {
    pub points: Vec<Point>,
}

impl Curve {
    pub fn new(mut points: Vec<Point>) -> Curve {
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        Curve { points }
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The value at `at`: the first point's before it, the last point's after it, `None` with
    /// no points.
    pub fn value_at(&self, at: f64) -> Option<f64> {
        value_at(&self.points, at)
    }

    /// Put `p` in order and return its index.
    pub fn insert(&mut self, p: Point) -> usize {
        let i = self.points.partition_point(|q| q.at <= p.at);
        self.points.insert(i, p);
        i
    }

    /// Keep the points in order after their positions changed.
    pub fn sort(&mut self) {
        self.points.sort_by(|a, b| a.at.total_cmp(&b.at));
    }
}

/// The value of the line through `p` at `at`: the first point's before it, the last point's
/// after it, `None` with no points.
pub fn value_at(p: &[Point], at: f64) -> Option<f64> {
    let first = p.first()?;
    if at <= first.at {
        return Some(first.value);
    }
    let i = p.partition_point(|q| q.at <= at);
    let Some(b) = p.get(i) else { return p.last().map(|q| q.value) };
    let a = &p[i - 1];
    let span = b.at - a.at;
    if span <= 0.0 {
        return Some(b.value);
    }
    Some(a.interpolate(*b, (at - a.at) / span))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_run_from_0_to_1() {
        for s in Shape::ALL {
            for t in [-1.0, 0.0, 0.6] {
                assert_eq!(s.ease(t, 0.0), 0.0, "{s:?}");
                assert_eq!(s.ease(t, 1.0), 1.0, "{s:?}");
                let mid = s.ease(t, 0.5);
                assert!((0.0..=1.0).contains(&mid), "{s:?}");
            }
        }
        assert!(Shape::FastStart.ease(0.0, 0.25) > 0.25 && Shape::FastEnd.ease(0.0, 0.25) < 0.25);
        assert!(Shape::Bezier.ease(0.8, 0.5) < 0.5 && Shape::Bezier.ease(-0.8, 0.5) > 0.5);
        assert_eq!(Shape::Bezier.ease(0.0, 0.3), 0.3);
    }

    #[test]
    fn a_curve_holds_before_and_after_its_points_and_follows_each_shape_between() {
        let c = Curve::new(vec![Point::new(2.0, 10.0), Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(4.0, 0.0)]);
        assert_eq!(c.value_at(-1.0), Some(0.0));
        assert_eq!(c.value_at(1.9), Some(0.0));
        assert_eq!(c.value_at(2.0), Some(10.0));
        assert_eq!(c.value_at(3.0), Some(5.0));
        assert_eq!(c.value_at(9.0), Some(0.0));
        assert_eq!(Curve::default().value_at(1.0), None);
    }
}
