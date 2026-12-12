//! The tempo map: tempo over time as a curve, and time signature changes, in quarter notes.

use crate::click::{ClickPattern, ClickSpeed};
use crate::curve::{Point, Shape};
use serde::{Deserialize, Serialize};

pub const MIN_BPM: f64 = 20.0;
pub const MAX_BPM: f64 = 400.0;

/// Pieces a shaped stretch of tempo is cut into, each treated as a straight ramp.
const PIECES: usize = 32;

fn square() -> Shape {
    Shape::Square
}

fn is_square(s: &Shape) -> bool {
    *s == Shape::Square
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Signature {
    /// Where it starts, in quarter notes. A new bar starts here: one it lands part way through
    /// is cut short, as REAPER's partial measures.
    pub at: f64,
    pub num: u32,
    pub den: u32,
    /// The metronome's click pattern from here on, when this change sets one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<ClickPattern>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tempo {
    /// Quarter notes a minute at the start.
    pub bpm: f64,
    pub num: u32,
    pub den: u32,
    /// The shape of the tempo from the start to the first change.
    #[serde(default = "square", skip_serializing_if = "is_square")]
    pub shape: Shape,
    /// Tempo changes after the start: `at` in quarter notes, `value` in quarter notes a minute,
    /// each with the shape of the tempo on to the next.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<Point>,
    /// Time signature changes after the start, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<Signature>,
    /// The metronome's click pattern from the start, as REAPER's; with none it clicks A on
    /// each bar's first beat and B on the rest. Click sources following the project follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<ClickPattern>,
    /// How many clicks the metronome gives a beat.
    #[serde(default, skip_serializing_if = "is_one")]
    pub click_speed: ClickSpeed,
}

fn is_one(s: &ClickSpeed) -> bool {
    *s == ClickSpeed::One
}

impl Default for Tempo {
    fn default() -> Self {
        Self::new(120.0, 4, 4)
    }
}

/// A grid step: part of a bar, in quarter notes, or a number of whole bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Qn(f64),
    Bars(u32),
}

/// A run of bars with one signature: the first bar, the quarter note it starts at, how long a
/// whole bar is, and the signature.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    bar: f64,
    qn: f64,
    len: f64,
    num: u32,
    den: u32,
}

/// What a grid line marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Bar,
    Beat,
    Sub,
}

/// Seconds to go `x` quarter notes into a piece whose tempo runs straight from `c0` to `c1`
/// over `len` quarter notes.
fn piece_secs(len: f64, c0: f64, c1: f64, x: f64) -> f64 {
    let k = (c1 - c0) / len.max(1e-12);
    if k.abs() < 1e-9 { 60.0 * x / c0 } else { 60.0 / k * (1.0 + k * x / c0).ln() }
}

/// Quarter notes into such a piece after `t` seconds.
fn piece_qn(len: f64, c0: f64, c1: f64, t: f64) -> f64 {
    let k = (c1 - c0) / len.max(1e-12);
    if k.abs() < 1e-9 { t * c0 / 60.0 } else { c0 / k * ((t * k / 60.0).exp() - 1.0) }
}

/// Seconds and quarter notes on a timeline, from a tempo or a map laid out from one.
pub trait Timing {
    fn secs_at(&self, qn: f64) -> f64;
    fn qn_at(&self, secs: f64) -> f64;
}

impl Timing for Tempo {
    fn secs_at(&self, qn: f64) -> f64 {
        Tempo::secs_at(self, qn)
    }

    fn qn_at(&self, secs: f64) -> f64 {
        Tempo::qn_at(self, secs)
    }
}

/// One straight ramp of a laid out tempo, with the seconds at each end.
#[derive(Clone, Copy, Debug)]
struct Piece {
    x0: f64,
    x1: f64,
    c0: f64,
    c1: f64,
    s0: f64,
    s1: f64,
}

/// A tempo with its ramps laid out once, so each lookup is a binary search and one piece
/// rather than a walk over all of them. Build it where a tempo is read many times; it reads
/// as the tempo it was built from.
#[derive(Clone, Debug, Default)]
pub struct TempoMap {
    tempo: Tempo,
    pieces: Box<[Piece]>,
    bars: Box<[Span]>,
}

impl TempoMap {
    pub fn new(tempo: Tempo) -> TempoMap {
        let mut s = 0.0;
        let pieces = tempo
            .pieces()
            .map(|(x0, x1, c0, c1)| {
                let s0 = s;
                s += piece_secs(x1 - x0, c0, c1, x1 - x0);
                Piece { x0, x1, c0, c1, s0, s1: s }
            })
            .collect();
        let bars = tempo.spans().skip(1).collect();
        TempoMap { tempo, pieces, bars }
    }

    /// Zero-based bar, its starting quarter note and the active time signature.
    /// Signature changes start new bars, including at partial measures.
    pub fn measure_at(&self, qn: f64) -> (i32, f64, u32, u32) {
        let n = self.bars.partition_point(|s| s.qn <= qn);
        let s = self.bars[..n].last().copied().unwrap_or_else(|| Span {
            len: Tempo::bar_len(self.num, self.den), num: self.num, den: self.den, ..Span::default()
        });
        let whole = ((qn - s.qn) / s.len).floor();
        ((s.bar + whole) as i32, s.qn + whole * s.len, s.num, s.den)
    }

    pub fn tempo(&self) -> &Tempo {
        &self.tempo
    }

    /// Seconds from the start to `qn` quarter notes.
    pub fn secs_at(&self, qn: f64) -> f64 {
        if qn <= 0.0 {
            return qn * 60.0 / self.tempo.bpm;
        }
        let i = self.pieces.partition_point(|p| p.x1 < qn);
        if let Some(p) = self.pieces.get(i) {
            return p.s0 + piece_secs(p.x1 - p.x0, p.c0, p.c1, qn - p.x0);
        }
        let last = self.tempo.last();
        self.pieces.last().map_or(0.0, |p| p.s1) + (qn - last.at) * 60.0 / last.value
    }

    /// Quarter notes from the start to `secs`.
    pub fn qn_at(&self, secs: f64) -> f64 {
        if secs <= 0.0 {
            return secs * self.tempo.bpm / 60.0;
        }
        let i = self.pieces.partition_point(|p| p.s1 < secs);
        if let Some(p) = self.pieces.get(i) {
            return p.x0 + piece_qn(p.x1 - p.x0, p.c0, p.c1, secs - p.s0);
        }
        let last = self.tempo.last();
        last.at + (secs - self.pieces.last().map_or(0.0, |p| p.s1)) * last.value / 60.0
    }

    pub fn bpm_at(&self, secs: f64) -> f64 {
        self.tempo.bpm_at_qn(self.qn_at(secs))
    }
}

impl Timing for TempoMap {
    fn secs_at(&self, qn: f64) -> f64 {
        TempoMap::secs_at(self, qn)
    }

    fn qn_at(&self, secs: f64) -> f64 {
        TempoMap::qn_at(self, secs)
    }
}

impl std::ops::Deref for TempoMap {
    type Target = Tempo;

    fn deref(&self) -> &Tempo {
        &self.tempo
    }
}

impl Tempo {
    pub fn new(bpm: f64, num: u32, den: u32) -> Tempo {
        Tempo { bpm, num, den, shape: Shape::Square, changes: Vec::new(), signatures: Vec::new(), pattern: None, click_speed: ClickSpeed::One }
    }

    /// Whether the tempo and time signature never change.
    pub fn is_steady(&self) -> bool {
        self.changes.is_empty() && self.signatures.is_empty()
    }

    /// Every tempo point, the start included.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        std::iter::once(self.start()).chain(self.changes.iter().copied())
    }

    /// Replace the tempo points. The first becomes the start, whatever its position.
    pub fn set_points(&mut self, mut points: Vec<Point>) {
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut it = points.into_iter();
        if let Some(first) = it.next() {
            self.bpm = first.value.clamp(MIN_BPM, MAX_BPM);
            self.shape = first.shape;
        }
        self.changes = it.filter(|p| p.at > 0.0).map(|p| Point { value: p.value.clamp(MIN_BPM, MAX_BPM), ..p }).collect();
    }

    fn start(&self) -> Point {
        Point { at: 0.0, value: self.bpm, shape: self.shape, tension: 0.0 }
    }

    /// Straight ramps that make up the tempo between its points: (from, to, bpm at each).
    fn pieces(&self) -> impl Iterator<Item = (f64, f64, f64, f64)> + '_ {
        let starts = std::iter::once(self.start()).chain(self.changes.iter().copied());
        starts.zip(self.changes.iter().copied()).flat_map(|(a, b)| {
            let n = match a.shape {
                Shape::Square | Shape::Linear => 1,
                _ => PIECES,
            };
            let span = (b.at - a.at).max(0.0);
            (0..n).map(move |i| {
                let (u0, u1) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
                let v = |u: f64| match a.shape {
                    Shape::Square => a.value,
                    s => a.value + (b.value - a.value) * s.ease(a.tension, u),
                };
                (a.at + span * u0, a.at + span * u1, v(u0), v(u1))
            })
        })
    }

    fn last(&self) -> Point {
        self.changes.last().copied().unwrap_or_else(|| self.start())
    }

    /// Seconds from the start to `qn` quarter notes.
    pub fn secs_at(&self, qn: f64) -> f64 {
        if qn <= 0.0 {
            return qn * 60.0 / self.bpm;
        }
        let mut secs = 0.0;
        for (x0, x1, c0, c1) in self.pieces() {
            if qn <= x1 {
                return secs + piece_secs(x1 - x0, c0, c1, qn - x0);
            }
            secs += piece_secs(x1 - x0, c0, c1, x1 - x0);
        }
        let last = self.last();
        secs + (qn - last.at) * 60.0 / last.value
    }

    /// Quarter notes from the start to `secs`.
    pub fn qn_at(&self, secs: f64) -> f64 {
        if secs <= 0.0 {
            return secs * self.bpm / 60.0;
        }
        let mut t = 0.0;
        for (x0, x1, c0, c1) in self.pieces() {
            let d = piece_secs(x1 - x0, c0, c1, x1 - x0);
            if secs <= t + d {
                return x0 + piece_qn(x1 - x0, c0, c1, secs - t);
            }
            t += d;
        }
        let last = self.last();
        last.at + (secs - t) * last.value / 60.0
    }

    /// The tempo at `qn` quarter notes.
    pub fn bpm_at_qn(&self, qn: f64) -> f64 {
        let start = self.start();
        if qn <= start.at {
            return start.value;
        }
        let i = self.changes.partition_point(|q| q.at <= qn);
        let a = i.checked_sub(1).map_or(start, |k| self.changes[k]);
        let Some(b) = self.changes.get(i) else { return a.value };
        let span = b.at - a.at;
        if span <= 0.0 {
            return b.value;
        }
        a.value + (b.value - a.value) * a.shape.ease(a.tension, (qn - a.at) / span)
    }

    pub fn bpm_at(&self, secs: f64) -> f64 {
        self.bpm_at_qn(self.qn_at(secs))
    }

    /// The time signature of bar `bar`, counted from 0.
    pub fn signature(&self, bar: f64) -> (u32, u32) {
        let s = self.span(|s| s.bar <= bar.floor()).0;
        (s.num, s.den)
    }

    fn bar_len(num: u32, den: u32) -> f64 {
        num.max(1) as f64 * 4.0 / den.max(1) as f64
    }

    /// Runs of bars with one signature, each starting at a signature change: a bar the next
    /// change cuts short still counts.
    fn spans(&self) -> impl Iterator<Item = Span> + '_ {
        let first = Span { bar: 0.0, qn: 0.0, len: Self::bar_len(self.num, self.den), num: self.num, den: self.den };
        let mut prev = first;
        std::iter::once(first).chain(self.signatures.iter().map(move |s| {
            let bars = ((s.at - prev.qn) / prev.len - 1e-9).ceil().max(0.0);
            prev = Span { bar: prev.bar + bars, qn: s.at.max(prev.qn), len: Self::bar_len(s.num, s.den), num: s.num, den: s.den };
            prev
        }))
    }

    /// The last span `hit` takes, the first always, and the quarter note the next one starts at.
    fn span(&self, hit: impl Fn(&Span) -> bool) -> (Span, f64) {
        let mut spans = self.spans();
        let mut at = spans.next().unwrap_or_default();
        for s in spans {
            if !hit(&s) {
                return (at, s.qn);
            }
            at = s;
        }
        (at, f64::INFINITY)
    }

    /// The quarter note bar `bar` starts at; fractions go part way through it, through a bar
    /// cut short too.
    pub fn qn_at_bar(&self, bar: f64) -> f64 {
        let b = bar.floor();
        let (s, next) = self.span(|s| s.bar <= b);
        let start = s.qn + (b - s.bar) * s.len;
        start + (bar - b) * (next - start).min(s.len)
    }

    /// The bar, with a fraction, at `qn` quarter notes.
    pub fn bar_at_qn(&self, qn: f64) -> f64 {
        let (s, next) = self.span(|s| s.qn <= qn);
        let k = ((qn - s.qn) / s.len).floor();
        let start = s.qn + k * s.len;
        s.bar + k + (qn - start) / (next - start).min(s.len)
    }

    /// How many quarter notes bar `bar` lasts: its signature's, or fewer when the next change
    /// cuts it short.
    pub fn bar_qn(&self, bar: f64) -> f64 {
        let b = bar.floor();
        self.qn_at_bar(b + 1.0) - self.qn_at_bar(b)
    }

    /// Start time signature `sig` at `at` quarter notes (the first bar's at 0), or take away the
    /// change there with `None`. A change part way through a bar cuts that bar short.
    pub fn set_signature(&mut self, at: f64, sig: Option<(u32, u32)>) {
        if at <= 1e-9 {
            if let Some((num, den)) = sig {
                (self.num, self.den) = (num, den);
            }
            return;
        }
        let kept = self.signatures.iter().find(|s| (s.at - at).abs() <= 1e-9).and_then(|s| s.pattern);
        self.signatures.retain(|s| (s.at - at).abs() > 1e-9);
        if let Some((num, den)) = sig {
            self.signatures.push(Signature { at, num, den, pattern: kept });
            self.signatures.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
    }

    /// The run of one signature `qn` is in: where it starts, where the next change starts (or
    /// infinity) and the signature.
    pub fn signature_run(&self, qn: f64) -> (f64, f64, u32, u32) {
        let (s, next) = self.span(|s| s.qn <= qn);
        (s.qn, next, s.num, s.den)
    }

    /// The metronome's click pattern at `qn`: the last change at or before it that sets one,
    /// or the one from the start.
    pub fn click_pattern_at(&self, qn: f64) -> Option<&ClickPattern> {
        let k = self.signatures.partition_point(|s| s.at <= qn + 1e-9);
        self.signatures[..k].iter().rev().find_map(|s| s.pattern.as_ref()).or(self.pattern.as_ref())
    }

    /// The signature change that starts bar `bar`, if one does.
    pub fn change_at_bar(&self, bar: f64) -> Option<&Signature> {
        let at = self.qn_at_bar(bar.floor());
        self.signatures.iter().find(|s| (s.at - at).abs() < 1e-9)
    }

    /// Bars, with a fraction, from the start to `secs`.
    pub fn to_bars(&self, secs: f64) -> f64 {
        self.bar_at_qn(self.qn_at(secs))
    }

    /// Seconds from the start to bar `bar`, counted from 0, fractions included.
    pub fn bar_start(&self, bar: f64) -> f64 {
        self.secs_at(self.qn_at_bar(bar))
    }

    /// Seconds from `secs` to `qn` quarter notes later.
    pub fn qn_secs(&self, secs: f64, qn: f64) -> f64 {
        self.secs_at(self.qn_at(secs) + qn) - secs
    }

    pub fn bbt(&self, secs: f64) -> String {
        let qn = self.qn_at(secs.max(0.0));
        let bar = self.bar_at_qn(qn).floor().max(0.0);
        let (_, den) = self.signature(bar);
        let beat_len = 4.0 / den.max(1) as f64;
        let into = ((qn - self.qn_at_bar(bar)) / beat_len).max(0.0);
        let ticks = (into.fract() * 1000.0).floor().min(999.0);
        format!("{}.{}.{:03}", bar as u64 + 1, into.floor() as u64 + 1, ticks as u64)
    }

    /// The first beat at or after `qn` quarter notes, and whether it starts a bar.
    pub fn next_beat(&self, qn: f64) -> (f64, bool) {
        let bar = self.bar_at_qn(qn).floor();
        let start = self.qn_at_bar(bar);
        let beat = 4.0 / self.signature(bar).1.max(1) as f64;
        let k = ((qn - start) / beat - 1e-9).ceil().max(0.0);
        let at = start + k * beat;
        let end = self.qn_at_bar(bar + 1.0);
        if at >= end - 1e-9 { (end, true) } else { (at, k == 0.0) }
    }

    /// `qn` moved to the nearest line of a grid of `step`, lines starting again at each bar.
    pub fn snap_qn(&self, qn: f64, step: Step) -> f64 {
        let bar = self.bar_at_qn(qn).floor();
        match step {
            Step::Bars(n) => {
                let n = n.max(1) as f64;
                self.qn_at_bar((self.bar_at_qn(qn) / n).round() * n)
            }
            Step::Qn(s) => {
                let (start, end) = (self.qn_at_bar(bar), self.qn_at_bar(bar + 1.0));
                let last = start + ((end - start) / s.max(1e-9) - 1e-9).floor() * s;
                let line = (start + ((qn - start) / s.max(1e-9)).round() * s).min(last.max(start));
                if (end - qn).abs() < (qn - line).abs() { end } else { line }
            }
        }
    }

    /// Call `f` with each grid line from `from` to `to` quarter notes, and what it marks.
    pub fn lines(&self, from: f64, to: f64, step: Step, mut f: impl FnMut(f64, Line)) {
        let mut bar = self.bar_at_qn(from).floor() - 1.0;
        loop {
            let start = self.qn_at_bar(bar);
            if start > to {
                break;
            }
            let end = self.qn_at_bar(bar + 1.0);
            match step {
                Step::Bars(n) => {
                    if (bar as i64).rem_euclid(n.max(1) as i64) == 0 && start >= from {
                        f(start, Line::Bar);
                    }
                }
                Step::Qn(s) => {
                    let beat = 4.0 / self.signature(bar).1.max(1) as f64;
                    let mut k = 0.0;
                    loop {
                        let at = start + k * s.max(1e-6);
                        if at >= end - 1e-9 || at > to {
                            break;
                        }
                        if at >= from {
                            let into = at - start;
                            let kind = if k == 0.0 {
                                Line::Bar
                            } else if ((into / beat).round() * beat - into).abs() < 1e-6 {
                                Line::Beat
                            } else {
                                Line::Sub
                            };
                            f(at, kind);
                        }
                        k += 1.0;
                    }
                }
            }
            bar += 1.0;
        }
    }
}

pub fn clock(secs: f64) -> String {
    let secs = secs.max(0.0);
    let m = (secs / 60.0).floor();
    let s = secs - m * 60.0;
    format!("{:02}:{:06.3}", m as u64, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn plugin_measures_follow_signature_changes_and_partial_bars() {
        let mut tempo = Tempo::new(120.0, 4, 4);
        tempo.set_signature(6.0, Some((7, 8)));
        tempo.set_signature(12.0, Some((3, 4)));
        let map = TempoMap::new(tempo.clone());
        for qn in [0.0, 3.99, 4.0, 5.99, 6.0, 8.0, 9.5, 11.99, 12.0, 15.0, 12345.0] {
            let (bar, start, num, den) = map.measure_at(qn);
            let expected = tempo.bar_at_qn(qn).floor();
            assert_eq!(bar as f64, expected);
            assert_eq!(start, tempo.qn_at_bar(expected));
            assert_eq!((num, den), tempo.signature(expected));
        }
    }

    #[test]
    fn a_laid_out_map_reads_the_same_as_its_tempo() {
        let mut t = Tempo::new(90.0, 4, 4);
        t.shape = Shape::Linear;
        t.changes = vec![Point::new(4.0, 120.0).shaped(Shape::FastEnd), Point::new(8.0, 60.0).shaped(Shape::Square), Point::new(8.0, 70.0), Point::new(12.0, 100.0)];
        for tempo in [Tempo::default(), t] {
            let map = TempoMap::new(tempo.clone());
            for k in -8..400 {
                let x = k as f64 * 0.05;
                assert!(close(map.secs_at(x), tempo.secs_at(x)), "secs at {x}");
                assert!(close(map.qn_at(x), tempo.qn_at(x)), "qn at {x}");
                assert!(close(map.bpm_at(x), tempo.bpm_at(x)), "bpm at {x}");
            }
        }
    }

    #[test]
    fn bbt_formats_bars_beats_ticks() {
        let t = Tempo::default();
        assert_eq!(t.bbt(0.0), "1.1.000");
        assert_eq!(t.bbt(0.5), "1.2.000");
        assert_eq!(t.bbt(2.25), "2.1.500");
    }

    #[test]
    fn clock_formats_minutes_seconds() {
        assert_eq!(clock(0.0), "00:00.000");
        assert_eq!(clock(83.25), "01:23.250");
    }

    #[test]
    fn eighth_note_denominator_shortens_bars() {
        let t = Tempo::new(120.0, 6, 8);
        assert!(close(t.bar_start(1.0), 1.5));
        assert_eq!(t.bbt(0.25), "1.2.000");
    }

    #[test]
    fn a_tempo_jump_changes_how_long_later_beats_take() {
        let mut t = Tempo::default();
        t.changes.push(Point::new(4.0, 60.0).shaped(Shape::Square));
        assert!(close(t.secs_at(4.0), 2.0));
        assert!(close(t.secs_at(5.0), 3.0));
        assert!(close(t.qn_at(3.0), 5.0));
        assert!(close(t.bar_start(2.0), 6.0));
        assert_eq!(t.bpm_at(2.5), 60.0);
    }

    #[test]
    fn a_ramp_takes_the_time_its_average_pace_gives_and_round_trips() {
        let mut t = Tempo::new(60.0, 4, 4);
        t.shape = Shape::Linear;
        t.changes.push(Point::new(4.0, 120.0));
        let expected = 60.0 * 4.0 / 60.0 * (2.0f64).ln();
        assert!(close(t.secs_at(4.0), expected));
        assert!(close(t.bpm_at_qn(2.0), 90.0));
        for qn in [0.5, 2.0, 3.9, 7.0] {
            assert!(close(t.qn_at(t.secs_at(qn)), qn), "{qn}");
        }
        t.shape = Shape::FastEnd;
        for qn in [0.5, 2.0, 3.9, 7.0] {
            assert!((t.qn_at(t.secs_at(qn)) - qn).abs() < 1e-6, "{qn}");
        }
        assert!(t.secs_at(4.0) > expected);
    }

    #[test]
    fn the_tempo_at_a_beat_follows_the_points() {
        let mut t = Tempo::new(90.0, 4, 4);
        t.shape = Shape::Linear;
        t.changes = vec![Point::new(4.0, 120.0).shaped(Shape::FastEnd), Point::new(8.0, 60.0).shaped(Shape::Square), Point::new(8.0, 70.0), Point::new(12.0, 100.0)];
        let curve = crate::curve::Curve { points: t.points().collect() };
        for qn in [-1.0, 0.0, 1.5, 4.0, 6.3, 8.0, 9.0, 12.0, 20.0] {
            assert_eq!(t.bpm_at_qn(qn), curve.value_at(qn).unwrap(), "{qn}");
        }
    }

    #[test]
    fn signature_changes_move_later_bars() {
        let mut t = Tempo::default();
        t.signatures.push(Signature { at: 8.0, num: 3, den: 4, pattern: None });
        t.signatures.push(Signature { at: 11.0, num: 7, den: 8, pattern: None });
        assert!(close(t.qn_at_bar(2.0), 8.0));
        assert!(close(t.qn_at_bar(3.0), 11.0));
        assert!(close(t.qn_at_bar(4.0), 14.5));
        assert!(close(t.bar_at_qn(12.75), 3.5));
        assert_eq!(t.signature(3.2), (7, 8));
        let mut lines = Vec::new();
        t.lines(8.0, 11.0, Step::Qn(1.0), |q, k| lines.push((q, k)));
        assert_eq!(lines, [(8.0, Line::Bar), (9.0, Line::Beat), (10.0, Line::Beat), (11.0, Line::Bar)]);
    }

    #[test]
    fn snapping_restarts_the_grid_at_each_bar() {
        let mut t = Tempo::default();
        t.signatures.push(Signature { at: 4.0, num: 5, den: 8, pattern: None });
        assert!(close(t.snap_qn(5.4, Step::Qn(1.5)), 5.5));
        assert!(close(t.snap_qn(6.4, Step::Qn(1.5)), 6.5));
        assert!(close(t.snap_qn(1.7, Step::Qn(2.0 / 3.0)), 4.0 / 3.0 + 2.0 / 3.0));
        assert!(close(t.snap_qn(5.0, Step::Bars(1)), 4.0));
    }

    /// 4/4, then 3/4 from two and a half beats into bar 2.
    fn partial() -> Tempo {
        let mut t = Tempo::default();
        t.set_signature(6.5, Some((3, 4)));
        t
    }

    #[test]
    fn a_signature_part_way_through_a_bar_cuts_it_short_and_starts_the_next() {
        let t = partial();
        assert!(close(t.qn_at_bar(1.0), 4.0));
        assert!(close(t.qn_at_bar(2.0), 6.5), "bar 2 is two and a half beats long");
        assert!(close(t.qn_at_bar(3.0), 9.5));
        assert!(close(t.bar_qn(1.0), 2.5));
        assert!(close(t.bar_qn(2.0), 3.0));
        assert!(close(t.qn_at_bar(1.5), 5.25), "a fraction goes part way through the short bar");
        for qn in [0.0, 3.9, 4.0, 5.0, 6.49, 6.5, 7.0, 9.5, 20.25] {
            assert!(close(t.qn_at_bar(t.bar_at_qn(qn)), qn), "{qn}");
        }
        assert!(close(t.bar_at_qn(6.5), 2.0));
        assert_eq!(t.signature(1.9), (4, 4));
        assert_eq!(t.signature(2.0), (3, 4));
        assert_eq!(t.bbt(t.secs_at(6.0)), "2.3.000");
        assert_eq!(t.bbt(t.secs_at(6.5)), "3.1.000");
        assert_eq!(t.bbt(t.secs_at(7.5)), "3.2.000");
        assert!(close(t.to_bars(t.bar_start(2.0)), 2.0));
        assert!(t.change_at_bar(2.0).is_some() && t.change_at_bar(1.0).is_none());
    }

    #[test]
    fn the_grid_beats_and_snapping_restart_at_a_partial_measure() {
        let t = partial();
        let mut lines = Vec::new();
        t.lines(4.0, 8.5, Step::Qn(1.0), |q, k| lines.push((q, k)));
        assert_eq!(lines, [(4.0, Line::Bar), (5.0, Line::Beat), (6.0, Line::Beat), (6.5, Line::Bar), (7.5, Line::Beat), (8.5, Line::Beat)]);
        assert_eq!(t.next_beat(6.1), (6.5, true), "the short bar ends where the next starts");
        assert_eq!(t.next_beat(6.6), (7.5, false));
        assert!(close(t.snap_qn(6.3, Step::Qn(1.0)), 6.5), "the bar line is nearer than the last beat");
        assert!(close(t.snap_qn(6.1, Step::Qn(1.0)), 6.0));
        assert!(close(t.snap_qn(7.6, Step::Qn(1.0)), 7.5), "lines start again from the new bar");
        assert!(close(t.snap_qn(5.9, Step::Bars(1)), 6.5));
        let mut bars = Vec::new();
        t.lines(0.0, 12.5, Step::Bars(1), |q, _| bars.push(q));
        assert_eq!(bars, [0.0, 4.0, 6.5, 9.5, 12.5]);
    }

    #[test]
    fn setting_a_signature_replaces_one_at_the_same_place_and_removes_it() {
        let mut t = partial();
        t.set_signature(6.5, Some((7, 8)));
        assert_eq!(t.signatures, [Signature { at: 6.5, num: 7, den: 8, pattern: None }]);
        t.set_signature(4.0, Some((2, 4)));
        assert_eq!(t.signatures.iter().map(|s| s.at).collect::<Vec<_>>(), [4.0, 6.5]);
        t.set_signature(6.5, None);
        t.set_signature(0.0, Some((6, 8)));
        assert_eq!((t.num, t.den, t.signatures.len()), (6, 8, 1));
    }
}
