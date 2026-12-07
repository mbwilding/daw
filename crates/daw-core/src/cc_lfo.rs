//! REAPER's CC lane LFO: a wave drawn as controller points across the time selection or the
//! whole item, with REAPER's controls (shape, baseline, amplitude, phase, frequency, pulse
//! width, and skews of the frequency, the amplitude and the baseline).

use crate::Cc;
use crate::curve::Shape;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LfoShape {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
}

impl LfoShape {
    pub const ALL: [LfoShape; 4] = [LfoShape::Sine, LfoShape::Triangle, LfoShape::Saw, LfoShape::Square];

    pub fn label(self) -> &'static str {
        match self {
            LfoShape::Sine => "Sine",
            LfoShape::Triangle => "Triangle",
            LfoShape::Saw => "Saw",
            LfoShape::Square => "Square",
        }
    }
}

/// The wave and how it moves across the stretch it fills. Values are fractions of the lane's
/// range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Lfo {
    pub shape: LfoShape,
    /// The middle of the wave, 0 to 1.
    pub baseline: f64,
    /// How far it swings either side of the baseline, 0 to 1.
    pub amplitude: f64,
    /// Where in its cycle it starts, 0 to 1.
    pub phase: f64,
    /// Cycles across the stretch.
    pub cycles: f64,
    /// Of each cycle, how long the square stays high or the triangle rises, 0 to 1.
    pub pulse_width: f64,
    /// -1 to 1: cycles crowd towards the end above 0, towards the start below.
    pub freq_skew: f64,
    /// -1 to 1: the swing grows towards the end above 0, shrinks below.
    pub amp_skew: f64,
    /// -1 to 1: the baseline rises across the stretch above 0, falls below.
    pub tilt: f64,
}

impl Default for Lfo {
    fn default() -> Self {
        Lfo { shape: LfoShape::Sine, baseline: 0.5, amplitude: 0.5, phase: 0.0, cycles: 4.0, pulse_width: 0.5, freq_skew: 0.0, amp_skew: 0.0, tilt: 0.0 }
    }
}

/// The most cycles a stretch takes.
pub const MAX_CYCLES: f64 = 256.0;
/// Points a partial sine segment is drawn with per cycle.
const SINE_STEPS: f64 = 32.0;

impl Lfo {
    fn exponent(&self) -> f64 {
        4f64.powf(self.freq_skew.clamp(-1.0, 1.0))
    }

    fn cycles(&self) -> f64 {
        self.cycles.clamp(0.0, MAX_CYCLES)
    }

    /// Where in its cycles the wave is `t` of the way across.
    fn at(&self, t: f64) -> f64 {
        self.cycles() * t.clamp(0.0, 1.0).powf(self.exponent()) + self.phase
    }

    /// How far across the wave reaches cycle position `u`.
    fn time_of(&self, u: f64) -> f64 {
        let c = self.cycles();
        if c <= 0.0 {
            return 0.0;
        }
        ((u - self.phase) / c).clamp(0.0, 1.0).powf(1.0 / self.exponent())
    }

    fn width(&self) -> f64 {
        self.pulse_width.clamp(0.01, 0.99)
    }

    /// The wave from -1 to 1 at cycle position `u`, approaching it from below when `before`.
    fn wave(&self, u: f64, before: bool) -> f64 {
        let mut f = u.rem_euclid(1.0);
        if before && f < 1e-12 {
            f = 1.0;
        }
        let w = self.width();
        match self.shape {
            LfoShape::Sine => (std::f64::consts::TAU * f).sin(),
            LfoShape::Triangle if f < w => -1.0 + 2.0 * f / w,
            LfoShape::Triangle => 1.0 - 2.0 * (f - w) / (1.0 - w),
            LfoShape::Saw => -1.0 + 2.0 * f,
            LfoShape::Square if f < w || (before && f <= w) => 1.0,
            LfoShape::Square => -1.0,
        }
    }

    /// The value, 0 to 1, `t` of the way across, at cycle position `u`.
    fn value(&self, t: f64, u: f64, before: bool) -> f64 {
        let base = self.baseline + self.tilt.clamp(-1.0, 1.0) * (t - 0.5);
        let amp = (self.amplitude * (1.0 + self.amp_skew.clamp(-1.0, 1.0) * (2.0 * t - 1.0))).max(0.0);
        (base + amp * self.wave(u, before)).clamp(0.0, 1.0)
    }

    /// The cycle positions where the wave turns, between `a` and `b`, and the shape it takes
    /// from each to the next.
    fn turns(&self, a: f64, b: f64) -> Vec<(f64, Shape)> {
        let w = self.width();
        let marks: &[(f64, Shape)] = match self.shape {
            LfoShape::Sine => &[(0.25, Shape::Slow), (0.75, Shape::Slow)],
            LfoShape::Triangle => &[(0.0, Shape::Linear), (w, Shape::Linear)],
            LfoShape::Saw => &[(0.0, Shape::Linear)],
            LfoShape::Square => &[(0.0, Shape::Square), (w, Shape::Square)],
        };
        let mut out = Vec::new();
        let mut k = a.floor();
        while k <= b {
            out.extend(marks.iter().map(|&(m, s)| (k + m, s)).filter(|&(u, _)| u > a + 1e-9 && u < b - 1e-9));
            k += 1.0;
        }
        out
    }
}

/// Controller `number`'s points on `channel` for the wave from beat `from` to `to`, values up
/// to `top`. A point ends the stretch, holding the value it reaches there.
pub fn generate(lfo: &Lfo, (from, to): (f64, f64), number: u8, channel: u8, top: u8) -> Vec<Cc> {
    if to <= from {
        return Vec::new();
    }
    let span = to - from;
    let (u0, u1) = (lfo.at(0.0), lfo.at(1.0));
    let mut out = Vec::new();
    let mut push = |u: f64, before: bool, shape: Shape| {
        let t = lfo.time_of(u);
        let value = (lfo.value(t, u, before) * top as f64).round().clamp(0.0, top as f64) as u8;
        out.push(Cc { beat: from + t * span, controller: number, value, channel, shape, tension: 0.0 });
    };
    let turns = lfo.turns(u0, u1);
    let sine = lfo.shape == LfoShape::Sine;
    let mut edges: Vec<(f64, Shape)> = Vec::with_capacity(turns.len() + 2);
    edges.push((u0, if sine { Shape::Linear } else { lfo.turns(u0 - 1.0, u0 + 1e-9).last().map_or(Shape::Linear, |&(_, s)| s) }));
    edges.extend(turns);
    for (i, &(u, shape)) in edges.iter().enumerate() {
        let next = edges.get(i + 1).map_or(u1, |e| e.0);
        let partial = sine && (i == 0 || i + 1 == edges.len());
        if lfo.shape == LfoShape::Saw && i > 0 {
            push(u - 1e-9, true, Shape::Square);
        }
        if partial {
            let steps = ((next - u) * SINE_STEPS).ceil().max(1.0) as usize;
            for s in 0..steps {
                push(u + (next - u) * s as f64 / steps as f64, false, Shape::Linear);
            }
        } else {
            push(u, false, shape);
        }
    }
    if lfo.shape == LfoShape::Saw && u1.rem_euclid(1.0) < 1e-9 && u1 > u0 {
        push(u1 - 1e-9, true, Shape::Square);
    }
    push(u1, true, Shape::Square);
    out.dedup_by(|b, a| (b.beat - a.beat).abs() < 1e-6 && b.value == a.value);
    out
}

/// `existing` with controller `number`'s points on `channel` from `from` to `to` replaced by
/// `new`, in order.
pub fn replace(existing: &[Cc], new: Vec<Cc>, (from, to): (f64, f64), number: u8, channel: u8) -> Vec<Cc> {
    let mut out: Vec<Cc> = existing.iter().filter(|c| !(c.controller == number && c.channel == channel && c.beat >= from - 1e-9 && c.beat <= to + 1e-9)).copied().collect();
    out.extend(new);
    out.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(c: &[Cc]) -> Vec<(f64, u8)> {
        c.iter().map(|c| ((c.beat * 1000.0).round() / 1000.0, c.value)).collect()
    }

    #[test]
    fn a_square_wave_switches_at_its_pulse_width() {
        let lfo = Lfo { shape: LfoShape::Square, cycles: 2.0, pulse_width: 0.25, ..Lfo::default() };
        let c = generate(&lfo, (0.0, 4.0), 1, 0, 127);
        assert_eq!(values(&c), [(0.0, 127), (0.5, 0), (2.0, 127), (2.5, 0), (4.0, 0)]);
        assert!(c[..4].iter().all(|c| c.shape == Shape::Square));
    }

    #[test]
    fn a_sine_turns_at_its_peaks_with_slow_shapes() {
        let lfo = Lfo { cycles: 1.0, ..Lfo::default() };
        let c = generate(&lfo, (0.0, 4.0), 1, 0, 127);
        let peak = c.iter().find(|c| (c.beat - 1.0).abs() < 1e-9).unwrap();
        let trough = c.iter().find(|c| (c.beat - 3.0).abs() < 1e-9).unwrap();
        assert_eq!((peak.value, peak.shape, trough.value), (127, Shape::Slow, 0));
        assert_eq!(c[0].value, 64, "it starts on the baseline");
        assert!(c.windows(2).all(|w| w[1].beat > w[0].beat));
        let mid = c.iter().find(|c| (c.beat - 0.5).abs() < 1e-9).unwrap();
        assert_eq!(mid.value, ((0.5 + 0.5 * (std::f64::consts::FRAC_PI_4).sin()) * 127.0).round() as u8, "the partial first quarter is drawn point by point");
    }

    #[test]
    fn saw_triangle_tilt_and_skews() {
        let saw = Lfo { shape: LfoShape::Saw, cycles: 2.0, ..Lfo::default() };
        let c = generate(&saw, (0.0, 2.0), 1, 0, 127);
        assert_eq!(values(&c), [(0.0, 0), (1.0, 127), (1.0, 0), (2.0, 127)], "{c:?}");
        let tri = Lfo { shape: LfoShape::Triangle, cycles: 1.0, pulse_width: 0.5, amplitude: 0.25, ..Lfo::default() };
        assert_eq!(values(&generate(&tri, (0.0, 2.0), 1, 0, 127)), [(0.0, 32), (1.0, 95), (2.0, 32)]);
        let tilted = Lfo { amplitude: 0.0, tilt: 1.0, shape: LfoShape::Triangle, ..Lfo::default() };
        let c = generate(&tilted, (0.0, 1.0), 1, 0, 127);
        assert_eq!((c.first().unwrap().value, c.last().unwrap().value), (0, 127), "the baseline rises from 0 to 1");
        let crowded = Lfo { shape: LfoShape::Square, cycles: 4.0, freq_skew: 1.0, ..Lfo::default() };
        let c = generate(&crowded, (0.0, 1.0), 1, 0, 127);
        let gaps: Vec<f64> = c.windows(2).map(|w| w[1].beat - w[0].beat).collect();
        assert!(gaps[0] > gaps[gaps.len() - 2], "cycles crowd towards the end: {gaps:?}");
    }

    #[test]
    fn replacing_keeps_other_lanes_and_points_outside() {
        let old = [Cc::new(0.0, 1, 5), Cc::new(1.0, 1, 6), Cc::new(1.0, 7, 9), Cc::new(3.0, 1, 7)];
        let new = vec![Cc::new(0.5, 1, 100), Cc::new(2.0, 1, 50)];
        let out = replace(&old, new, (0.5, 2.0), 1, 0);
        assert_eq!(out.iter().map(|c| (c.beat, c.controller, c.value)).collect::<Vec<_>>(), [(0.0, 1, 5), (0.5, 1, 100), (1.0, 7, 9), (2.0, 1, 50), (3.0, 1, 7)]);
    }
}
