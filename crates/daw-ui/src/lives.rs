//! Values that change every frame. Views bind them once; `apply` moves them from the engine.

use crate::kit::{Level, Meter};
use daw_core::{Project, TrackId, clock};
use daw_engine::{Analysis, BANDS, Feed};
use rune_ui::{Live, LiveText};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
    pub piano_size: Cell<[f32; 2]>,
    /// The analyser's spectrum area, so its bars fill it.
    pub spectrum_size: Cell<[f32; 2]>,
    pub fx_size: Cell<[f32; 2]>,
    /// The watched effect's output spectrum as [`CURVE`] heights, four to a slot, and its gain
    /// changes down and up.
    pub fx_curve: [Live<[f32; 4]>; CURVE / 4],
    fx_held: RefCell<[f32; CURVE]>,
    pub fx_down: Vec<Level>,
    pub fx_up: Vec<Level>,
    pub view: Cell<f64>,
    /// For background shaders: the master level, its balance, the position in beats and 1
    /// while playing.
    pub pulse: Live<[f32; 4]>,
    tracks: RefCell<HashMap<TrackId, Rc<Meter>>>,
}

/// How many points the effect spectrum's curve passes through.
pub const CURVE: usize = 64;

fn lufs_text(v: f32) -> String {
    if v.is_finite() { format!("{v:.1}").replace('-', "−") } else { "−∞".into() }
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
            piano_size: Cell::new([900.0, 160.0]),
            spectrum_size: Cell::new([900.0, 150.0]),
            fx_size: Cell::new([1000.0, 196.0]),
            fx_curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_held: RefCell::new([0.0; CURVE]),
            fx_down: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_up: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            view: Cell::new(0.0),
            pulse: Live::new([0.0; 4]),
            tracks: RefCell::new(HashMap::new()),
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
        if let Some(f) = feed {
            self.cpu.set(format!("{:.0}%", (f.load * 100.0).min(999.0)));
            self.cpu_bar.set(f.load);
        }
        if let Some(a) = analysis {
            for (level, v) in self.spectrum.iter().zip(a.spectrum) {
                level.set(v);
            }
            self.momentary.set(lufs_text(a.momentary));
            self.short_term.set(lufs_text(a.short_term));
            self.integrated.set(format!("{} LUFS", lufs_text(a.integrated)));
            self.peak.set(if a.peak_db.is_finite() { format!("{} dB", lufs_text(a.peak_db)) } else { "−∞".into() });
            self.correlation.set(format!("{:+.2}", a.correlation));
        }
        moving
    }

    /// Show the watched effect's spectrum and gain changes, or clear them.
    pub fn apply_watch(&self, watch: Option<(&[f32], &[f32])>) {
        let (spectrum, changes) = watch.unwrap_or((&[], &[]));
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
        let full = crate::views::fx::CHANGE_DB;
        for (k, (down, up)) in self.fx_down.iter().zip(&self.fx_up).enumerate() {
            let c = changes.get(k).copied().unwrap_or(0.0);
            down.set((-c).max(0.0) / full);
            up.set(c.max(0.0) / full);
        }
    }
}
