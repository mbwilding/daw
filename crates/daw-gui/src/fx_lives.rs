//! The effect editors' values that change every frame: spectra, meters and dynamics history.
//! Views bind them once; whoever runs the effect feeds them.

use crate::kit::{Level, Meter};
use daw_core::fx::{DisplayMode, MeterScale};
use rune_ui::{Color, Live, LiveText};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt::Write;

/// How many points the effect spectrum's curve passes through.
pub const CURVE: usize = 64;

/// Ease `held` towards the part `span` of `spectrum` resampled to [`CURVE`] points, and show it
/// in `lives`.
pub fn follow_curve(held: &mut [f32; CURVE], spectrum: &[f32], lives: &[Live<[f32; 4]>; CURVE / 4], [lo, hi]: [f32; 2]) {
    let n = spectrum.len() as f32;
    for (k, h) in held.iter_mut().enumerate() {
        let at = (lo + k as f32 / (CURVE - 1) as f32 * (hi - lo)) * n - 0.5;
        let (mut sum, mut weight) = (0.0, 0.0);
        for j in (at - 2.5).ceil() as i32..=(at + 2.5).floor() as i32 {
            let w = (-((j as f32 - at) / 1.4).powi(2)).exp();
            sum += spectrum.get(j.min(n as i32 - 1).max(0) as usize).copied().unwrap_or(0.0) * w;
            weight += w;
        }
        let v = if weight > 0.0 { sum / weight } else { 0.0 };
        *h += (v - *h) * if v > *h { 0.55 } else { 0.14 };
    }
    for (slot, live) in lives.iter().enumerate() {
        live.set(std::array::from_fn(|i| held[slot * 4 + i]));
    }
}

/// Points in a dynamics editor's history of each of input level and gain reduction.
pub const HISTORY: usize = 64;
/// The decibels a history shows, from 0 down.
pub const HISTORY_DB: f32 = 60.0;
/// The gain reduction a history's full height shows.
pub const REDUCTION_DB: f32 = 24.0;
/// UI frames each history point covers.
const HISTORY_FRAMES: u32 = 3;
/// How many reduction peaks a limiter's history labels at once.
pub const LABELS: usize = 4;
/// The least reduction, in dB, a peak needs to be labelled.
const LABEL_DB: f32 = 1.0;
/// How near, in points, two labelled peaks may be.
const LABEL_GAP: usize = 6;
/// A reduction label's width, to centre it on its peak.
pub const LABEL_W: f32 = 32.0;

/// The biggest peaks in a history's reductions, no two nearer than [`LABEL_GAP`], as (point,
/// depth 0 to 1), biggest first.
pub fn label_peaks(reduction: &VecDeque<f32>) -> [Option<(usize, f32)>; LABELS] {
    let least = LABEL_DB / REDUCTION_DB;
    let mut out = [None; LABELS];
    for k in 0..LABELS {
        let taken = |i: usize| out[..k].iter().flatten().any(|&(j, _): &(usize, f32)| i.abs_diff(j) < LABEL_GAP);
        let peak = |i: usize| {
            let v = reduction[i];
            v >= least && (i == 0 || reduction[i - 1] <= v) && reduction.get(i + 1).is_none_or(|&n| n < v)
        };
        let Some(best) = (0..reduction.len()).filter(|&i| peak(i) && !taken(i)).max_by(|&a, &b| reduction[a].total_cmp(&reduction[b])) else { break };
        out[k] = Some((best, reduction[best]));
    }
    out
}

#[derive(Default)]
struct History {
    input: VecDeque<f32>,
    reduction: VecDeque<f32>,
    output: VecDeque<f32>,
    frames: u32,
    /// UI frames each point covers, the points written so far when it fills from the left,
    /// and the scrolling it was set up for.
    per: u32,
    filled: usize,
    mode: Option<DisplayMode>,
    loudest: f32,
    deepest: f32,
    /// The loudest output since the last point, in dB.
    loudest_out: f32,
    smoothed: f32,
}

impl History {
    /// When a history that fills from the left is full: jump back half way, or for the
    /// infinite display, pack everything into the left half at half the detail.
    fn make_room(&mut self) {
        const HALF: usize = HISTORY / 2;
        if self.mode == Some(DisplayMode::Infinite) {
            for q in [&mut self.input, &mut self.reduction, &mut self.output] {
                for k in 0..HALF {
                    q[k] = q[2 * k].max(q[2 * k + 1]);
                }
            }
            self.per = self.per.saturating_mul(2);
        } else {
            self.input.rotate_left(HALF);
            self.reduction.rotate_left(HALF);
            self.output.rotate_left(HALF);
        }
        for q in [&mut self.input, &mut self.reduction, &mut self.output] {
            q.range_mut(HALF..).for_each(|v| *v = 0.0);
        }
        self.filled = HALF;
    }
}

/// `v` in decibels to one place, signed with `minus`, or `inf` when it isn't finite.
pub fn write_db(out: &mut String, v: f32, minus: &str, inf: &str) {
    if !v.is_finite() {
        return out.push_str(inf);
    }
    if v.is_sign_negative() {
        out.push_str(minus);
    }
    let _ = write!(out, "{:.1}", v.abs());
}

pub fn db_text(v: f32, minus: &str, inf: &str) -> String {
    let mut out = String::new();
    write_db(&mut out, v, minus, inf);
    out
}

pub fn write_lufs(out: &mut String, v: f32) {
    write_db(out, v, "−", "−∞");
}

/// What the watched limiter's meters span.
#[derive(Clone, Copy)]
pub struct FxMeters {
    /// The loudness at the top of the loudness meter, and the LU down to its bottom.
    pub top: f32,
    pub span: f32,
    /// What loudness readings are read against: the target in relative mode, else 0.
    pub zero: f32,
    pub scale: MeterScale,
    /// The loudness target, if any, and the ceiling, that the readings are coloured against.
    pub target: Option<f32>,
    pub ceiling: f32,
}

/// How a reading stands against what it aims at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Plain,
    Good,
    Over,
    Hot,
}

impl Tone {
    /// A loudness reading against the target: on it within the 1 LU a standard allows, over, or
    /// well over, by more than 3 LU.
    pub fn loudness(v: f32, target: Option<f32>) -> Tone {
        match target {
            Some(t) if v.is_finite() && v > t + 3.0 => Tone::Hot,
            Some(t) if v.is_finite() && v > t + 1.0 => Tone::Over,
            Some(t) if v.is_finite() && v >= t - 1.0 => Tone::Good,
            _ => Tone::Plain,
        }
    }

    /// A true peak against the ceiling, and over 0 dBTP.
    pub fn peak(v: f32, ceiling: f32) -> Tone {
        match v {
            v if !v.is_finite() => Tone::Plain,
            v if v > 0.0 => Tone::Hot,
            v if v > ceiling + 0.05 => Tone::Over,
            _ => Tone::Good,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Tone::Plain => crate::theme::TEXT(),
            Tone::Good => crate::theme::TEAL(),
            Tone::Over => crate::theme::ORANGE(),
            Tone::Hot => crate::theme::REC(),
        }
    }
}


pub struct FxLives {
    pub size: Cell<[f32; 2]>,
    /// The room the effect editor has, so its display can take what the controls leave.
    pub room: Cell<[f32; 2]>,
    /// The watched effect's output spectrum as [`CURVE`] heights, four to a slot, and its gain
    /// changes down and up.
    pub curve: [Live<[f32; 4]>; CURVE / 4],
    held: RefCell<[f32; CURVE]>,
    /// The watched effect's input and side chain key spectra, as `curve` is.
    pub pre: [Live<[f32; 4]>; CURVE / 4],
    pre_held: RefCell<[f32; CURVE]>,
    pub key: [Live<[f32; 4]>; CURVE / 4],
    key_held: RefCell<[f32; CURVE]>,
    /// The spectrum compared with the watched effect's, and where the two collide.
    pub other: [Live<[f32; 4]>; CURVE / 4],
    other_held: RefCell<[f32; CURVE]>,
    pub collide: [Live<[f32; 4]>; CURVE / 4],
    collide_held: RefCell<[f32; CURVE]>,
    /// The part of the frequency range the effect's display shows, 0 to 1 at each end, which
    /// the spectra's curves span.
    pub span: Cell<[f32; 2]>,
    pub down: Vec<Level>,
    pub up: Vec<Level>,
    /// The watched effect's output loudness: momentary, short-term, integrated and true peak.
    pub loudness: [LiveText; 4],
    /// Since the watched limiter's readings were reset: the loudest momentary and short-term
    /// loudness, the loudness range and the peak to loudness ratio.
    pub stats: [LiveText; 4],
    /// The watched limiter's momentary, short-term and integrated loudness on its loudness
    /// meter, and its true peak on its output meter, 0 to 1.
    pub bars: [Level; 4],
    pub meters: Cell<FxMeters>,
    /// The watched limiter's loudness readings are held.
    pub paused: Cell<bool>,
    /// How a dynamics history scrolls: `None` for the steady pace the compressor and gate use.
    pub scroll: Cell<Option<DisplayMode>>,
    /// The watched dynamics' recent past, oldest first, four to a slot: input levels, 0 to 1
    /// over [`HISTORY_DB`], and gain reductions, 0 to 1 over [`REDUCTION_DB`].
    pub history: [Live<[f32; 4]>; HISTORY / 4],
    pub reduction: [Live<[f32; 4]>; HISTORY / 4],
    /// The watched limiter's output levels over its history, as `history`.
    pub output: [Live<[f32; 4]>; HISTORY / 4],
    /// What a limiter's output history is lifted by: its gain while unity gain turns it back down.
    pub lift: Cell<f32>,
    /// Where the limiter history's reduction peak labels sit and what they read, off the display
    /// while unused.
    pub labels: [(Live<[f32; 2]>, LiveText); LABELS],
    /// The history display's width and height, to place its labels.
    history_size: Cell<[f32; 2]>,
    hist: RefCell<History>,
    /// The watched effect's output level on each channel.
    pub out: Meter,
    pub input_level: Level,
    /// The watched limiter's loudest true peak since its readings were reset.
    pub peak: LiveText,
    /// The colours of the watched limiter's momentary, short-term, integrated, loudest momentary
    /// and loudest short-term readings against its target, and its loudest peak against its ceiling.
    pub tones: [Live<Color>; 6],
    /// Where the input sits on a dynamics editor's transfer curve, as an offset, and what the
    /// editor last drew: its side, lowest dB and the gain before its detector.
    pub dot: Live<[f32; 2]>,
    pub graph: Cell<[f32; 3]>,
    shown: Shown,
}

/// The texts as last set, to set them again only when they change.
#[derive(Default)]
struct Shown {
    loudness: [RefCell<String>; 4],
    stats: [RefCell<String>; 4],
    labels: [RefCell<String>; LABELS],
    most_peak: RefCell<String>,
    next: RefCell<String>,
}

impl Default for FxLives {
    fn default() -> Self {
        Self {
            size: Cell::new([1000.0, 196.0]),
            room: Cell::new([0.0; 2]),
            curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            held: RefCell::new([0.0; CURVE]),
            pre: std::array::from_fn(|_| Live::new([0.0; 4])),
            pre_held: RefCell::new([0.0; CURVE]),
            key: std::array::from_fn(|_| Live::new([0.0; 4])),
            key_held: RefCell::new([0.0; CURVE]),
            other: std::array::from_fn(|_| Live::new([0.0; 4])),
            other_held: RefCell::new([0.0; CURVE]),
            collide: std::array::from_fn(|_| Live::new([0.0; 4])),
            collide_held: RefCell::new([0.0; CURVE]),
            span: Cell::new([0.0, 1.0]),
            down: (0..daw_core::fx::EQ_BANDS).map(|_| Level::default()).collect(),
            up: (0..daw_core::fx::EQ_BANDS).map(|_| Level::default()).collect(),
            loudness: std::array::from_fn(|_| LiveText::new("−∞".to_string())),
            history: std::array::from_fn(|_| Live::new([0.0; 4])),
            reduction: std::array::from_fn(|_| Live::new([0.0; 4])),
            output: std::array::from_fn(|_| Live::new([0.0; 4])),
            lift: Cell::new(0.0),
            labels: std::array::from_fn(|_| (Live::new([-1000.0; 2]), LiveText::new(String::new()))),
            history_size: Cell::new([0.0; 2]),
            hist: RefCell::new(History {
                input: VecDeque::from(vec![0.0; HISTORY]),
                reduction: VecDeque::from(vec![0.0; HISTORY]),
                output: VecDeque::from(vec![0.0; HISTORY]),
                smoothed: -200.0,
                loudest_out: -200.0,
                per: HISTORY_FRAMES,
                ..History::default()
            }),
            out: Meter::default(),
            input_level: Level::default(),
            peak: LiveText::new("−∞".to_string()),
            tones: std::array::from_fn(|_| Live::new(crate::theme::TEXT())),
            stats: std::array::from_fn(|_| LiveText::new("−∞".to_string())),
            bars: Default::default(),
            meters: Cell::new(FxMeters { top: 0.0, span: 27.0, zero: 0.0, scale: MeterScale::Db32, target: None, ceiling: 0.0 }),
            paused: Cell::new(false),
            scroll: Cell::new(None),
            dot: Live::new([-100.0, -100.0]),
            graph: Cell::new([0.0, -60.0, 0.0]),
            shown: Shown::default(),
        }
    }
}

impl FxLives {
    /// Set `live` to what `write` gives, when that isn't what `shown` says it already shows.
    fn show(&self, live: &LiveText, shown: &RefCell<String>, write: impl FnOnce(&mut String)) {
        let mut next = self.shown.next.borrow_mut();
        next.clear();
        write(&mut next);
        let mut shown = shown.borrow_mut();
        if *shown != *next {
            std::mem::swap(&mut *shown, &mut *next);
            live.set(shown.as_str());
        }
    }

    /// Show the watched limiter's loudness, `[momentary, short-term, integrated, true peak]`,
    /// and `stats`, `[loudest momentary, loudest short-term, range, loudest peak]`.
    pub fn apply_loudness(&self, [mo, st, int, tp]: [f32; 4], [most_m, most_s, range, most_peak]: [f32; 4]) {
        let m = self.meters.get();
        for ((live, shown), v) in self.loudness.iter().zip(&self.shown.loudness).zip([mo - m.zero, st - m.zero, int - m.zero, tp]) {
            self.show(live, shown, |o| write_lufs(o, v));
        }
        for ((live, shown), v) in self.stats.iter().zip(&self.shown.stats).zip([most_m - m.zero, most_s - m.zero, range, most_peak - int]) {
            self.show(live, shown, |o| write_db(o, v, "−", "–"));
        }
        self.show(&self.peak, &self.shown.most_peak, |o| write_db(o, most_peak, "−", "−∞"));
        for (tone, v) in self.tones.iter().zip([mo, st, int, most_m, most_s]) {
            tone.set(Tone::loudness(v, m.target).color());
        }
        self.tones[5].set(Tone::peak(most_peak, m.ceiling).color());
        for (bar, v) in self.bars.iter().zip([mo, st, int]) {
            bar.set(1.0 - (m.top - v) / m.span);
        }
        self.bars[3].set(1.0 - m.scale.place(tp));
    }

    pub fn apply_watch(&self, watch: Option<(&[f32], &[f32], f32)>) {
        let (spectrum, changes, input) = watch.unwrap_or((&[], &[], 0.0));
        self.input_level.set(crate::kit::scale::fill(daw_core::mix::gain_to_db(input)));
        self.follow_dynamics(input, changes.first().copied().unwrap_or(0.0));
        follow_curve(&mut self.held.borrow_mut(), spectrum, &self.curve, self.span.get());
        let full = crate::fx_kit::CHANGE_DB;
        for (k, (down, up)) in self.down.iter().zip(&self.up).enumerate() {
            let c = changes.get(k).copied().unwrap_or(0.0);
            down.set((-c).max(0.0) / full);
            up.set(c.max(0.0) / full);
        }
    }

    fn show_history(&self, h: &History) {
        for (lives, q) in [(&self.history, &h.input), (&self.reduction, &h.reduction)] {
            for (slot, live) in lives.iter().enumerate() {
                live.set(std::array::from_fn(|i| q[slot * 4 + i]));
            }
        }
        if h.mode.is_some() {
            for (slot, live) in self.output.iter().enumerate() {
                live.set(std::array::from_fn(|i| h.output[slot * 4 + i]));
            }
            self.show_labels(h);
        }
    }

    /// Put a label on each of the history's biggest reduction peaks, and the rest away.
    fn show_labels(&self, h: &History) {
        let [w, ht] = self.history_size.get();
        let peaks = label_peaks(&h.reduction);
        for (((at, text), shown), peak) in self.labels.iter().zip(&self.shown.labels).zip(peaks) {
            match peak {
                Some((i, v)) if w > LABEL_W => {
                    let x = (i as f32 / (HISTORY - 1) as f32 * w - LABEL_W / 2.0).clamp(2.0, w - LABEL_W - 2.0);
                    at.set([x, (v * ht + 3.0).min(ht - 18.0)]);
                    self.show(text, shown, |o| write_db(o, -v * REDUCTION_DB, "−", ""));
                }
                _ => {
                    at.set([-1000.0; 2]);
                }
            }
        }
    }

    /// Say how big the history display is drawn, placing its labels again when that changes.
    pub fn set_history_size(&self, size: [f32; 2]) {
        if self.history_size.replace(size) != size {
            let h = self.hist.borrow();
            if h.mode.is_some() {
                self.show_labels(&h);
            }
        }
    }

    /// Meter the watched effect's output, and keep its loudest for the history's next point.
    pub fn apply_output(&self, peaks: [f32; 2], dt: f32) {
        self.out.apply(peaks, dt);
        let mut h = self.hist.borrow_mut();
        h.loudest_out = h.loudest_out.max(daw_core::mix::gain_to_db(peaks[0].max(peaks[1])).max(-200.0));
    }

    /// Show the watched effect's input and key spectra, empty when not shown.
    pub fn apply_watch_more(&self, pre: &[f32], key: &[f32]) {
        let span = self.span.get();
        follow_curve(&mut self.pre_held.borrow_mut(), pre, &self.pre, span);
        follow_curve(&mut self.key_held.borrow_mut(), key, &self.key, span);
    }

    /// Show the spectrum compared with the watched effect's and where they collide, empty
    /// when not shown.
    pub fn apply_other(&self, other: &[f32], collide: &[f32]) {
        let span = self.span.get();
        follow_curve(&mut self.other_held.borrow_mut(), other, &self.other, span);
        follow_curve(&mut self.collide_held.borrow_mut(), collide, &self.collide, span);
    }

    /// Move the transfer curve's point and scroll the level and reduction history.
    fn follow_dynamics(&self, input: f32, change: f32) {
        let mut h = self.hist.borrow_mut();
        let db = daw_core::mix::gain_to_db(input).max(-200.0);
        h.smoothed = if db > h.smoothed { db } else { h.smoothed + (db - h.smoothed) * 0.25 };
        h.loudest = h.loudest.max(db);
        h.deepest = h.deepest.min(change);
        h.frames += 1;
        let mode = self.scroll.get();
        if mode != h.mode {
            h.mode = mode;
            h.per = mode.map_or(HISTORY_FRAMES, |m| m.frames().min(u32::MAX as usize) as u32);
            h.filled = 0;
            h.frames = 0;
            let h = &mut *h;
            h.input.iter_mut().chain(h.reduction.iter_mut()).chain(h.output.iter_mut()).for_each(|v| *v = 0.0);
            self.show_history(h);
        }
        if h.frames >= h.per {
            let (loudest, deepest) = (h.loudest, h.deepest);
            let (input, reduction) = (((loudest + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0), (-deepest / REDUCTION_DB).clamp(0.0, 1.0));
            let output = ((h.loudest_out + self.lift.get() + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0);
            if matches!(mode, Some(DisplayMode::SlowDown | DisplayMode::Infinite)) {
                if h.filled == HISTORY {
                    h.make_room();
                }
                let at = h.filled;
                h.input[at] = input;
                h.reduction[at] = reduction;
                h.output[at] = output;
                h.filled += 1;
            } else {
                h.input.pop_front();
                h.input.push_back(input);
                h.reduction.pop_front();
                h.reduction.push_back(reduction);
                h.output.pop_front();
                h.output.push_back(output);
            }
            h.frames = 0;
            h.loudest = -200.0;
            h.loudest_out = -200.0;
            h.deepest = 0.0;
            self.show_history(&h);
        }
        let [side, lo, pre] = self.graph.get();
        let at = h.smoothed + pre;
        if side <= 0.0 || at < lo {
            self.dot.set([-100.0, -100.0]);
            return;
        }
        let x = |db: f32| ((db - lo) / -lo).clamp(0.0, 1.0) * side;
        self.dot.set([x(at), side - x(at + change)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_biggest_reduction_peaks_are_labelled_apart() {
        let mut r = VecDeque::from(vec![0.0; HISTORY]);
        for (at, db) in [(10, 6.0), (12, 9.0), (30, 3.0), (50, 0.5), (63, 4.0)] {
            r[at] = db / REDUCTION_DB;
        }
        let peaks = label_peaks(&r).map(|p| p.map(|(i, v)| (i, (v * REDUCTION_DB).round())));
        assert_eq!(peaks, [Some((12, 9.0)), Some((63, 4.0)), Some((30, 3.0)), None], "the one beside a bigger peak and the one under 1 dB go unlabelled");
    }

    #[test]
    fn readings_are_coloured_against_the_target_and_the_ceiling() {
        let t = Some(-14.0);
        assert_eq!([-30.0, -14.5, -12.5, -10.0, f32::NEG_INFINITY].map(|v| Tone::loudness(v, t)), [Tone::Plain, Tone::Good, Tone::Over, Tone::Hot, Tone::Plain]);
        assert_eq!(Tone::loudness(-10.0, None), Tone::Plain);
        assert_eq!([-3.0, -0.5, 0.3, f32::NEG_INFINITY].map(|v| Tone::peak(v, -1.0)), [Tone::Good, Tone::Over, Tone::Hot, Tone::Plain]);
    }

    #[test]
    fn a_limiter_history_follows_its_output_and_labels_its_peaks() {
        let lives = FxLives::default();
        lives.scroll.set(Some(DisplayMode::Fast));
        lives.set_history_size([630.0, 200.0]);
        for k in 0..40 {
            let hit = k % 10 == 0;
            lives.apply_output([0.5, 0.25], 1.0 / 60.0);
            lives.apply_watch(Some((&[], &[if hit { -6.0 } else { 0.0 }], 1.0)));
        }
        let out = lives.output[HISTORY / 4 - 1].get()[3];
        let want = (daw_core::mix::gain_to_db(0.5) + HISTORY_DB) / HISTORY_DB;
        assert!((out - want).abs() < 1e-3, "{out} {want}");
        let shown: Vec<_> = lives.labels.iter().filter(|(at, _)| at.get()[0] >= 0.0).map(|(at, text)| (at.get(), text.get().to_string())).collect();
        assert!(!shown.is_empty() && shown.iter().all(|(_, t)| t == "−6.0"), "{shown:?}");
        assert!(shown.iter().all(|([x, y], _)| (0.0..630.0).contains(x) && (*y - (6.0 / REDUCTION_DB * 200.0 + 3.0)).abs() < 1e-3), "{shown:?}");
        lives.lift.set(6.0);
        for _ in 0..2 {
            lives.apply_output([0.5, 0.25], 1.0 / 60.0);
            lives.apply_watch(Some((&[], &[0.0], 1.0)));
        }
        assert!(lives.output[HISTORY / 4 - 1].get()[3] > want + 0.09, "unity gain lifts the output back up");
    }
}
