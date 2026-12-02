//! Values that change every frame while playing. The view binds them once; `apply` moves
//! them from each engine snapshot without rebuilding the view.

use crate::engine::{SPECTRUM_BINS, Snapshot};
use crate::session::{self, BARS, TRACKS};
use crate::mixer::STRIPS;
use rune_ui::{Live, LiveText};
use std::cell::Cell;

pub const TRACK_METER_W: f32 = 150.0;
pub const SPECTRUM_H: f32 = 150.0;
pub const MASTER_METER_H: f32 = 170.0;
pub const STRIP_METER_H: f32 = 196.0;
pub const DOCK_METER_H: f32 = 94.0;

pub struct Lives {
    pub playhead: Live<[f32; 2]>,
    pub bbt: LiveText,
    pub clock: LiveText,
    pub cpu: LiveText,
    pub cpu_bar: Live<[f32; 2]>,
    pub meters: Vec<Live<[f32; 2]>>,
    pub dbs: Vec<LiveText>,
    pub glows: Vec<Vec<Live<f32>>>,
    pub spectrum: Vec<Live<[f32; 2]>>,
    pub master: [Live<[f32; 2]>; 2],
    pub master_peak: [Live<[f32; 2]>; 2],
    pub lufs: LiveText,
    pub true_peak: LiveText,
    pub strip_meters: Vec<[Live<[f32; 2]>; 2]>,
    pub strip_peaks: Vec<[Live<[f32; 2]>; 2]>,
    pub strip_peak_db: Vec<LiveText>,
    pub dock_meters: Vec<[Live<[f32; 2]>; 2]>,
    pub dock_peaks: Vec<[Live<[f32; 2]>; 2]>,
    pub wires: Vec<Live<f32>>,
    pub lane_width: Cell<f32>,
    pub strip_meter_h: Cell<f32>,
    holds: Vec<[f32; 2]>,
    master_hold: [f32; 2],
}

fn down(level: f32, height: f32) -> [f32; 2] {
    [0.0, height * (1.0 - level.clamp(0.0, 1.0))]
}

fn left(level: f32, width: f32) -> [f32; 2] {
    [-width * (1.0 - level.clamp(0.0, 1.0)), 0.0]
}

impl Lives {
    pub fn new(wire_count: usize) -> Self {
        Self {
            playhead: Live::new([0.0, 0.0]),
            bbt: LiveText::new(session::bbt(session::START_BAR)),
            clock: LiveText::new(session::clock(session::START_BAR)),
            cpu: LiveText::new("3%".to_string()),
            cpu_bar: Live::new(left(0.06, 44.0)),
            meters: TRACKS.iter().map(|_| Live::new(left(0.0, TRACK_METER_W))).collect(),
            dbs: TRACKS.iter().map(|_| LiveText::new("−∞".to_string())).collect(),
            glows: TRACKS.iter().map(|t| t.items.iter().map(|_| Live::new(0.0)).collect()).collect(),
            spectrum: (0..SPECTRUM_BINS).map(|_| Live::new(down(0.03, SPECTRUM_H))).collect(),
            master: std::array::from_fn(|_| Live::new(down(0.0, MASTER_METER_H))),
            master_peak: std::array::from_fn(|_| Live::new(down(0.0, MASTER_METER_H))),
            lufs: LiveText::new("−∞".to_string()),
            true_peak: LiveText::new("−∞".to_string()),
            strip_meters: STRIPS.iter().map(|_| std::array::from_fn(|_| Live::new(down(0.0, STRIP_METER_H)))).collect(),
            strip_peaks: STRIPS.iter().map(|_| std::array::from_fn(|_| Live::new(down(0.0, STRIP_METER_H)))).collect(),
            strip_peak_db: STRIPS.iter().map(|_| LiveText::new("−∞".to_string())).collect(),
            dock_meters: STRIPS.iter().map(|_| std::array::from_fn(|_| Live::new(down(0.0, DOCK_METER_H)))).collect(),
            dock_peaks: STRIPS.iter().map(|_| std::array::from_fn(|_| Live::new(down(0.0, DOCK_METER_H)))).collect(),
            wires: (0..wire_count).map(|_| Live::new(0.3)).collect(),
            lane_width: Cell::new(920.0),
            strip_meter_h: Cell::new(STRIP_METER_H),
            holds: vec![[0.0; 2]; STRIPS.len()],
            master_hold: [0.0; 2],
        }
    }

    pub fn apply(&mut self, s: &Snapshot) {
        let lane = self.lane_width.get();
        self.playhead.set([(s.pos / BARS) as f32 * lane, 0.0]);
        self.bbt.set(session::bbt(s.pos));
        self.clock.set(session::clock(s.pos));
        self.cpu.set(format!("{:.0}%", s.cpu));
        self.cpu_bar.set(left(s.cpu / 50.0, 44.0));

        for (i, t) in TRACKS.iter().enumerate() {
            let level = s.tracks[i];
            self.meters[i].set(left(level, TRACK_METER_W));
            self.dbs[i].set(session::db_text(level));
            let audible = s.audible & (1 << i) != 0;
            for (k, item) in t.items.iter().enumerate() {
                let p = s.pos as f32;
                let lit = s.playing && audible && p >= item.start && p < item.start + item.len;
                self.glows[i][k].set(if lit { 1.0 } else { 0.0 });
            }
        }

        for (live, h) in self.spectrum.iter().zip(&s.spectrum) {
            live.set(down(*h, SPECTRUM_H));
        }

        for k in 0..2 {
            self.master_hold[k] = s.master[k].max(self.master_hold[k] * 0.985);
            self.master[k].set(down(s.master[k], MASTER_METER_H));
            self.master_peak[k].set(down(self.master_hold[k], MASTER_METER_H));
        }
        let m = s.master[0].max(s.master[1]);
        self.lufs.set(if m > 0.02 { format!("{:.1}", -15.0 + m * 7.5) } else { "−∞".into() });
        let hold = self.master_hold[0].max(self.master_hold[1]);
        self.true_peak.set(if hold > 0.02 { format!("{:.1} dB", 20.0 * (hold * 0.89).log10()) } else { "−∞".into() });

        let levels = crate::mixer::strip_levels(s);
        let strip_h = self.strip_meter_h.get();
        for (i, strip) in STRIPS.iter().enumerate() {
            let lv = levels[i];
            let pan = strip.pan;
            let wobble = 0.97 + 0.03 * ((s.time as f32) * 13.0 + i as f32).sin();
            let l = lv * if pan > 0.0 { 1.0 - pan * 0.6 } else { 1.0 } * wobble;
            let r = lv * if pan < 0.0 { 1.0 + pan * 0.6 } else { 1.0 } * wobble;
            for (k, v) in [l, r].into_iter().enumerate() {
                self.holds[i][k] = v.max(self.holds[i][k] * 0.982);
                self.strip_meters[i][k].set(down(v, strip_h));
                self.strip_peaks[i][k].set(down(self.holds[i][k], strip_h));
                self.dock_meters[i][k].set(down(v, DOCK_METER_H));
                self.dock_peaks[i][k].set(down(self.holds[i][k], DOCK_METER_H));
            }
            self.strip_peak_db[i].set(session::db_text(self.holds[i][0].max(self.holds[i][1])));
        }

        for (live, level) in self.wires.iter().zip(crate::mixer::wire_levels(&levels)) {
            live.set(0.25 + level.min(1.0) * 0.75);
        }
    }
}
