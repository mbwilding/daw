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
    pub fx_size: Cell<[f32; 2]>,
    /// The watched effect's output spectrum, and its gain changes down and up.
    pub fx_spectrum: Vec<Level>,
    pub fx_down: Vec<Level>,
    pub fx_up: Vec<Level>,
    pub view: Cell<f64>,
    tracks: RefCell<HashMap<TrackId, Rc<Meter>>>,
}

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
            fx_size: Cell::new([1000.0, 196.0]),
            fx_spectrum: (0..daw_engine::WATCH_BANDS).map(|_| Level::default()).collect(),
            fx_down: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_up: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            view: Cell::new(0.0),
            tracks: RefCell::new(HashMap::new()),
        }
    }

    pub fn track(&self, id: TrackId) -> Rc<Meter> {
        self.tracks.borrow_mut().entry(id).or_default().clone()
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
        for (k, level) in self.fx_spectrum.iter().enumerate() {
            level.set(spectrum.get(k).copied().unwrap_or(0.0));
        }
        let full = crate::views::fx::CHANGE_DB;
        for (k, (down, up)) in self.fx_down.iter().zip(&self.fx_up).enumerate() {
            let c = changes.get(k).copied().unwrap_or(0.0);
            down.set((-c).max(0.0) / full);
            up.set(c.max(0.0) / full);
        }
    }
}
