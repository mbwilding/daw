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
    /// Imported dB points interpolated in fader position.
    LinearFader,
    SlowGain,
    SlowFader,
    FastStartGain,
    FastStartFader,
    FastEndGain,
    FastEndFader,
    BezierGain,
    BezierFader,
    /// Imported parameter or pan curve with time handles and neighboring tangents.
    #[serde(alias = "reaper_bezier")]
    ImportedBezier,
}

impl Shape {
    // Only offer shapes that also make sense for tempo, MIDI and arbitrary parameters.
    pub const ALL: [Shape; 6] = [Shape::Linear, Shape::Square, Shape::Slow, Shape::FastStart, Shape::FastEnd, Shape::Bezier];

    pub(crate) fn volume(self, fader: bool) -> Self {
        use Shape::*;
        match self {
            Linear => if fader { LinearFader } else { LinearGain },
            Slow => if fader { SlowFader } else { SlowGain },
            FastStart => if fader { FastStartFader } else { FastStartGain },
            FastEnd => if fader { FastEndFader } else { FastEndGain },
            Bezier => if fader { BezierFader } else { BezierGain },
            other => other,
        }
    }

    /// The editor offers the same six shapes in each interpolation domain.
    pub fn base(self) -> Self {
        use Shape::*;
        match self {
            LinearGain | LinearFader => Linear,
            SlowGain | SlowFader => Slow,
            FastStartGain | FastStartFader => FastStart,
            FastEndGain | FastEndFader => FastEnd,
            BezierGain | BezierFader | ImportedBezier => Bezier,
            other => other,
        }
    }

    fn fader(self) -> bool {
        use Shape::*;
        matches!(self, LinearFader | SlowFader | FastStartFader | FastEndFader | BezierFader)
    }

    pub fn reshape(self, shape: Self) -> Self {
        if self == Self::ImportedBezier && shape == Self::Bezier { return self }
        if self == self.base() || self == Self::ImportedBezier { shape } else { shape.volume(self.fader()) }
    }

    /// A straight ramp in multiplier space needs no intermediate gain evaluations.
    pub fn curved_gain(self) -> bool {
        use Shape::*;
        matches!(self, LinearFader | SlowGain | SlowFader | FastStartGain | FastStartFader | FastEndGain | FastEndFader | BezierGain | BezierFader)
    }

    /// Maximum interval for approximating a moving parameter in gain space.
    pub fn gain_interval(self, frames: f64) -> usize {
        if self == Self::Square { return usize::MAX }
        ((frames / 4096.0) as usize).max(1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Shape::Linear => "Linear",
            Shape::Square => "Square",
            Shape::Slow | Shape::SlowGain | Shape::SlowFader => "Slow start/end",
            Shape::FastStart | Shape::FastStartGain | Shape::FastStartFader => "Fast start",
            Shape::FastEnd | Shape::FastEndGain | Shape::FastEndFader => "Fast end",
            Shape::Bezier | Shape::BezierGain | Shape::BezierFader | Shape::ImportedBezier => "Bezier",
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
            Shape::Slow | Shape::SlowGain | Shape::SlowFader => u * u * (3.0 - 2.0 * u),
            Shape::FastStart | Shape::FastStartGain | Shape::FastStartFader => 1.0 - (1.0 - u).powi(3),
            Shape::FastEnd | Shape::FastEndGain | Shape::FastEndFader => u.powi(3),
            Shape::Bezier | Shape::BezierGain | Shape::BezierFader | Shape::ImportedBezier => {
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

/// Fader gain is `FADER_K * x * (1 + x)` where `x` is the cube of the fader's place
/// from 0 to 1, so the top is +12 dB and unity sits at 716.2 of 1000.
const FADER_K: f64 = 1.990_535_852_767_486;

/// Gain at a fader position from 0 to 1000.
pub(crate) fn fader_gain(pos: f64) -> f64 {
    let x = (pos.max(0.0) / 1000.0).powi(3);
    FADER_K * x * (1.0 + x)
}

/// Fader position from 0 to 1000 for a given gain.
pub(crate) fn fader_pos(gain: f64) -> f64 {
    let x = ((1.0 + 4.0 * gain.max(0.0) / FADER_K).sqrt() - 1.0) / 2.0;
    1000.0 * x.cbrt()
}

fn cubic(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let s = 1.0 - t;
    s * s * (s * a + 3.0 * t * b) + t * t * (3.0 * s * c + t * d)
}

/// Invert the time coordinate with bracketed Newton steps, including flat handles.
fn bezier_time(u: f64, x: f64, y: f64) -> f64 {
    let (mut lo, mut hi, mut t) = (0.0, 1.0, u);
    for _ in 0..24 {
        let delta = cubic(0.0, x, y, 1.0, t) - u;
        if delta.abs() < 1e-12 { break }
        if delta < 0.0 { lo = t } else { hi = t }
        let s = 1.0 - t;
        let slope = 3.0 * (s * s * x + 2.0 * s * t * (y - x) + t * t * (1.0 - y));
        let next = t - delta / slope;
        t = if lo < next && next < hi { next } else { (lo + hi) * 0.5 };
    }
    t
}

impl Point {
    pub fn new(at: f64, value: f64) -> Point {
        Point { at, value, shape: Shape::Linear, tension: 0.0 }
    }

    /// Both the editor and engine use neighboring points for Bézier tangents.
    pub fn interpolate(points: &[Point], i: usize, u: f64) -> f64 {
        use Shape::*;
        let (p, q) = (points[i], points[i + 1]);
        let plain = p.shape == ImportedBezier;
        if !plain && p.shape != LinearGain && !p.shape.curved_gain() {
            return p.value + (q.value - p.value) * p.shape.ease(p.tension, u);
        }
        if u <= 0.0 || p.value == q.value { return p.value }
        if u >= 1.0 { return q.value }
        let fader = p.shape.fader();
        let position = |db: f64| {
            if plain { return db }
            let gain = if db <= crate::automation::VOLUME_MIN { 0.0 } else { 10f64.powf(db / 20.0) };
            if fader { fader_pos(gain) } else { gain }
        };
        let (a, b) = (position(p.value), position(q.value));
        let pos = if matches!(p.shape, BezierGain | BezierFader | ImportedBezier) {
            let span = q.at - p.at;
            let slope = |l: Point, r: Point| {
                if r.at <= l.at { return 0.0 }
                (position(r.value) - position(l.value)) * (0.25 * span / (r.at - l.at))
            };
            let (mut c, mut d) = (a + (b - a) * 0.25, b - (b - a) * 0.25);
            if i > 0 {
                c = a + slope(points[i - 1], q);
                if let Some(&next) = points.get(i + 2) { d = b - slope(p, next); }
            }
            let tension = p.tension.clamp(-1.0, 1.0);
            let k = tension.abs();
            let pull = if tension < 0.0 { b } else { a };
            let shift = tension.max(0.0);
            let t = bezier_time(u, 0.25 * (1.0 - k) + shift, 0.75 * (1.0 - k) + shift);
            cubic(a, c + k * (pull - c), d + k * (pull - d), b, t)
        } else {
            a + (b - a) * p.shape.ease(p.tension, u)
        };
        if plain { return pos }
        let gain = if fader { fader_gain(pos) } else { pos.max(0.0) };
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
    Some(Point::interpolate(p, i - 1, (at - a.at) / span))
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
