//! Values that change every frame. Views bind them once; `apply` moves them from the engine.

use crate::kit::{Level, Meter};
use daw_core::{Project, TrackId, clock};
use daw_engine::{Analysis, BANDS, Feed};
use rune_ui::{Live, LiveText};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::rc::Rc;

pub struct Lives {
    pub playhead: Live<[f32; 2]>,
    pub bbt: LiveText,
    pub clock: LiveText,
    pub cpu: LiveText,
    pub cpu_bar: Level,
    pub master: Meter,
    pub spectrum: Vec<Level>,
    pub momentary: LiveText,
    pub short_term: LiveText,
    pub integrated: LiveText,
    pub peak: LiveText,
    pub correlation: LiveText,
    pub lane_width: Cell<f32>,
    /// The height the arrange view and the dock share.
    pub work_h: Cell<f32>,
    pub piano_size: Cell<[f32; 2]>,
    /// The analyser's spectrum area, so its bars fill it.
    pub spectrum_size: Cell<[f32; 2]>,
    pub fx_size: Cell<[f32; 2]>,
    /// The room the effect editor has, so its display can take what the controls leave.
    pub fx_room: Cell<[f32; 2]>,
    /// The watched effect's output spectrum as [`CURVE`] heights, four to a slot, and its gain
    /// changes down and up.
    pub fx_curve: [Live<[f32; 4]>; CURVE / 4],
    fx_held: RefCell<[f32; CURVE]>,
    pub fx_down: Vec<Level>,
    pub fx_up: Vec<Level>,
    /// The watched effect's output loudness: momentary, short-term, integrated and true peak.
    pub fx_loudness: [LiveText; 4],
    /// The watched dynamics' recent past, oldest first, four to a slot: input levels, 0 to 1
    /// over [`HISTORY_DB`], and gain reductions, 0 to 1 over [`REDUCTION_DB`].
    pub fx_history: [Live<[f32; 4]>; HISTORY / 4],
    pub fx_reduction: [Live<[f32; 4]>; HISTORY / 4],
    history: RefCell<History>,
    /// Where the input sits on a dynamics editor's transfer curve, as an offset, and what the
    /// editor last drew: its side, lowest dB and the gain before its detector.
    pub fx_dot: Live<[f32; 2]>,
    pub fx_graph: Cell<[f32; 3]>,
    pub view: Cell<f64>,
    /// For background shaders: the master level, its balance, the position in beats and 1
    /// while playing.
    pub pulse: Live<[f32; 4]>,
    tracks: RefCell<HashMap<TrackId, Rc<Meter>>>,
    shown: Shown,
}

/// The texts as last set, to set them again only when they change.
#[derive(Default)]
struct Shown {
    cpu: RefCell<String>,
    momentary: RefCell<String>,
    short_term: RefCell<String>,
    integrated: RefCell<String>,
    peak: RefCell<String>,
    correlation: RefCell<String>,
    loudness: [RefCell<String>; 4],
    next: RefCell<String>,
    /// Where the playhead was last placed, in seconds as bits, and the tempo it was read in.
    placed: RefCell<Option<(u64, daw_core::Tempo)>>,
}

/// How many points the effect spectrum's curve passes through.
pub const CURVE: usize = 64;

/// Points in a dynamics editor's history of each of input level and gain reduction.
pub const HISTORY: usize = 64;
/// The decibels a history shows, from 0 down.
pub const HISTORY_DB: f32 = 60.0;
/// The gain reduction a history's full height shows.
pub const REDUCTION_DB: f32 = 24.0;
/// UI frames each history point covers.
const HISTORY_FRAMES: u32 = 3;

#[derive(Default)]
struct History {
    input: VecDeque<f32>,
    reduction: VecDeque<f32>,
    frames: u32,
    loudest: f32,
    deepest: f32,
    smoothed: f32,
}

/// `v` in decibels to one place, signed with `minus`, or `inf` when it isn't finite.
fn write_db(out: &mut String, v: f32, minus: &str, inf: &str) {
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

fn write_lufs(out: &mut String, v: f32) {
    write_db(out, v, "−", "−∞");
}

impl Lives {
    pub fn new() -> Self {
        Self {
            playhead: Live::new([0.0, 0.0]),
            bbt: LiveText::new("1.1.000".to_string()),
            clock: LiveText::new(clock(0.0)),
            cpu: LiveText::new("0%".to_string()),
            cpu_bar: Level::default(),
            master: Meter::default(),
            spectrum: (0..BANDS).map(|_| Level::default()).collect(),
            momentary: LiveText::new("−∞".to_string()),
            short_term: LiveText::new("−∞".to_string()),
            integrated: LiveText::new("−∞".to_string()),
            peak: LiveText::new("−∞".to_string()),
            correlation: LiveText::new("+0.00".to_string()),
            lane_width: Cell::new(920.0),
            work_h: Cell::new(f32::MAX),
            piano_size: Cell::new([900.0, 160.0]),
            spectrum_size: Cell::new([900.0, 150.0]),
            fx_size: Cell::new([1000.0, 196.0]),
            fx_room: Cell::new([0.0; 2]),
            fx_curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_held: RefCell::new([0.0; CURVE]),
            fx_down: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_up: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_loudness: std::array::from_fn(|_| LiveText::new("−∞".to_string())),
            fx_history: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_reduction: std::array::from_fn(|_| Live::new([0.0; 4])),
            history: RefCell::new(History { input: VecDeque::from(vec![0.0; HISTORY]), reduction: VecDeque::from(vec![0.0; HISTORY]), smoothed: -200.0, ..History::default() }),
            fx_dot: Live::new([-100.0, -100.0]),
            fx_graph: Cell::new([0.0, -60.0, 0.0]),
            view: Cell::new(0.0),
            pulse: Live::new([0.0; 4]),
            tracks: RefCell::new(HashMap::new()),
            shown: Shown::default(),
        }
    }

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

    pub fn track(&self, id: TrackId) -> Rc<Meter> {
        self.tracks.borrow_mut().entry(id).or_default().clone()
    }

    pub fn set_pulse(&self, project: &Project, secs: f64, playing: bool) {
        let [l, r] = [self.master.level[0].get(), self.master.level[1].get()];
        let balance = if l + r > 0.001 { (r - l) / (l + r) } else { 0.0 };
        let beats = (project.tempo.qn_at(secs) % 4096.0) as f32;
        let next = [l.max(r), balance, beats, if playing { 1.0 } else { 0.0 }];
        if self.pulse.get() != next {
            self.pulse.set(next);
        }
    }

    pub fn place_playhead(&self, project: &Project, secs: f64, bars: f32) {
        let x = ((project.tempo.to_bars(secs) - self.view.get()) as f32 / bars) * self.lane_width.get();
        let x = if x < -1.0 { -10_000.0 } else { x };
        self.playhead.set([x, 0.0]);
        let mut placed = self.shown.placed.borrow_mut();
        if placed.as_ref().is_some_and(|(at, tempo)| *at == secs.to_bits() && *tempo == project.tempo) {
            return;
        }
        match placed.as_mut() {
            Some((at, tempo)) => {
                *at = secs.to_bits();
                tempo.clone_from(&project.tempo);
            }
            None => *placed = Some((secs.to_bits(), project.tempo.clone())),
        }
        self.bbt.set(project.tempo.bbt(secs));
        self.clock.set(clock(secs));
    }

    /// Returns whether any meter is still moving, so the caller keeps frames coming.
    pub fn apply(&self, project: &Project, feed: Option<&Feed>, analysis: Option<&Analysis>, current: bool, dt: f32) -> bool {
        let silent = [0.0; 2];
        let mut moving = false;
        for (i, t) in project.tracks.iter().enumerate() {
            let peaks = feed.filter(|_| current).and_then(|f| f.tracks.get(i).copied()).unwrap_or(silent);
            let m = self.track(t.id);
            m.apply(peaks, dt);
            moving |= m.active();
        }
        self.master.apply(feed.map(|f| f.master).unwrap_or(silent), dt);
        moving |= self.master.active();
        let s = &self.shown;
        if let Some(f) = feed {
            self.show(&self.cpu, &s.cpu, |o| {
                let _ = write!(o, "{:.0}%", (f.load * 100.0).min(999.0));
            });
            self.cpu_bar.set(f.load);
        }
        if let Some(a) = analysis {
            for (level, v) in self.spectrum.iter().zip(a.spectrum) {
                level.set(v);
            }
            self.show(&self.momentary, &s.momentary, |o| write_lufs(o, a.momentary));
            self.show(&self.short_term, &s.short_term, |o| write_lufs(o, a.short_term));
            self.show(&self.integrated, &s.integrated, |o| {
                write_lufs(o, a.integrated);
                o.push_str(" LUFS");
            });
            self.show(&self.peak, &s.peak, |o| {
                write_lufs(o, a.peak_db);
                if a.peak_db.is_finite() {
                    o.push_str(" dB");
                }
            });
            self.show(&self.correlation, &s.correlation, |o| {
                let _ = write!(o, "{:+.2}", a.correlation);
            });
            for ((live, shown), v) in self.fx_loudness.iter().zip(&s.loudness).zip(a.watch_loudness) {
                self.show(live, shown, |o| write_lufs(o, v));
            }
        }
        moving
    }

    /// Show the watched effect's spectrum, gain changes and input peak, or clear them.
    pub fn apply_watch(&self, watch: Option<(&[f32], &[f32], f32)>) {
        let (spectrum, changes, input) = watch.unwrap_or((&[], &[], 0.0));
        self.follow_dynamics(input, changes.first().copied().unwrap_or(0.0));
        let mut held = self.fx_held.borrow_mut();
        let n = spectrum.len() as f32;
        for (k, h) in held.iter_mut().enumerate() {
            let at = k as f32 / (CURVE - 1) as f32 * n - 0.5;
            let (mut sum, mut weight) = (0.0, 0.0);
            for j in (at - 2.5).ceil() as i32..=(at + 2.5).floor() as i32 {
                let w = (-((j as f32 - at) / 1.4).powi(2)).exp();
                sum += spectrum.get(j.min(n as i32 - 1).max(0) as usize).copied().unwrap_or(0.0) * w;
                weight += w;
            }
            let v = if weight > 0.0 { sum / weight } else { 0.0 };
            *h += (v - *h) * if v > *h { 0.55 } else { 0.14 };
        }
        for (slot, live) in self.fx_curve.iter().enumerate() {
            live.set(std::array::from_fn(|i| held[slot * 4 + i]));
        }
        let full = crate::views::fxkit::CHANGE_DB;
        for (k, (down, up)) in self.fx_down.iter().zip(&self.fx_up).enumerate() {
            let c = changes.get(k).copied().unwrap_or(0.0);
            down.set((-c).max(0.0) / full);
            up.set(c.max(0.0) / full);
        }
    }

    /// Move the transfer curve's point and scroll the level and reduction history.
    fn follow_dynamics(&self, input: f32, change: f32) {
        let mut h = self.history.borrow_mut();
        let db = daw_core::mix::gain_to_db(input).max(-200.0);
        h.smoothed = if db > h.smoothed { db } else { h.smoothed + (db - h.smoothed) * 0.25 };
        h.loudest = h.loudest.max(db);
        h.deepest = h.deepest.min(change);
        h.frames += 1;
        if h.frames >= HISTORY_FRAMES {
            let (loudest, deepest) = (h.loudest, h.deepest);
            h.input.pop_front();
            h.input.push_back(((loudest + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0));
            h.reduction.pop_front();
            h.reduction.push_back((-deepest / REDUCTION_DB).clamp(0.0, 1.0));
            h.frames = 0;
            h.loudest = -200.0;
            h.deepest = 0.0;
            for (slot, live) in self.fx_history.iter().enumerate() {
                live.set(std::array::from_fn(|i| h.input[slot * 4 + i]));
            }
            for (slot, live) in self.fx_reduction.iter().enumerate() {
                live.set(std::array::from_fn(|i| h.reduction[slot * 4 + i]));
            }
        }
        let [side, lo, pre] = self.fx_graph.get();
        let at = h.smoothed + pre;
        if side <= 0.0 || at < lo {
            self.fx_dot.set([-100.0, -100.0]);
            return;
        }
        let x = |db: f32| ((db - lo) / -lo).clamp(0.0, 1.0) * side;
        self.fx_dot.set([x(at), side - x(at + change)]);
    }
}
