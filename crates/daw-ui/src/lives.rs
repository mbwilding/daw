//! Values that change every frame. Views bind them once; `apply` moves them from the engine.

use crate::kit::{Level, Meter};
pub use daw_gui::fx_lives::*;
use daw_core::{Project, TrackId, clock};
use daw_engine::{Analysis, Feed};
use rune_ui::{Live, LiveText};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

/// Pair each displayed peak with its tap in the engine's flattened chain.
pub type FlowLevels = ((f32, usize), [(f32, usize); daw_engine::FLOW_SLOTS]);

pub struct Cable {
    /// One-based displayed slot, or zero at the edge of the graph.
    endpoints: Cell<(usize, usize)>,
    identity: Cell<(Option<TrackId>, Option<u32>, Option<u32>)>,
    gain: Cell<f32>,
    pub phase: Live<[f32; 4]>,
    history: RefCell<CableHistory>,
    pub level: Live<f32>,
    pub samples: [Live<[f32; 4]>; 8],
}

/// The newest signed peak enters at the source. The remaining bins travel
/// toward the destination in half a second, independent of display refresh.
#[derive(Default)]
struct CableHistory {
    bins: [f32; 32],
    fraction: f32,
}

impl CableHistory {
    fn advance(&mut self, peak: f32, dt: f32) {
        self.fraction += dt.clamp(0., 1.) * 60.;
        let steps = self.fraction.floor() as usize;
        self.fraction -= steps as f32;
        if peak.abs() > self.bins[0].abs() { self.bins[0] = peak; }
        if steps != 0 {
            // Keep a late tick's strongest sample near the source, leaving
            // the skipped bins blank instead of repeating a transient.
            let n = steps.min(31);
            self.bins.copy_within(1..32 - n, 1 + n);
            self.bins[1] = self.bins[0];
            self.bins[0] = 0.;
            self.bins[2..n + 1].fill(0.);
        }
    }
}

impl Cable {
    pub fn bind(&self, owner: Option<TrackId>, from: usize, to: usize, chain: &[daw_core::FxSlot], gain: f32) {
        let id = |i: usize| i.checked_sub(1).and_then(|k| chain.get(k)).map(|slot| slot.id);
        let key = (owner, id(from), id(to));
        self.endpoints.set((from, to));
        self.gain.set(gain);
        if self.identity.replace(key) != key {
            *self.history.borrow_mut() = CableHistory::default();
            self.level.set(0.);
            for group in &self.samples { group.set([0.; 4]); }
        }
    }
}

pub struct Lives {
    /// How loud the shown chain's input and each of its blocks are, 0 to 1, for its graph.
    pub flow_in: Live<f32>,
    pub flow: [Live<f32>; daw_engine::FLOW_SLOTS],
    pub flow_waves: Box<[Cable]>,
    pub cable_count: Cell<usize>,
    pub playhead: Live<[f32; 2]>,
    pub bbt: LiveText,
    pub clock: LiveText,
    /// The tempo and time signature where the playhead is, playing or not.
    pub bpm: LiveText,
    pub bpm_unit: LiveText,
    pub tempo_line: LiveText,
    pub cpu: LiveText,
    pub cpu_bar: Level,
    pub master: Meter,
    /// The master's pairs past 1/2, when it carries more.
    pub master_pairs: [Meter; daw_engine::MASTER_CHANNELS / 2 - 1],
    /// The master's spectrum, drawn as the effect editors draw theirs.
    pub(crate) stereo: crate::stereo::Scope,
    pub wave_colors: Vec<Live<[f32; 4]>>,
    pub master_wave: Vec<Live<[f32; 4]>>,
    pub master_curve: [Live<[f32; 4]>; CURVE / 4],
    master_held: RefCell<[f32; CURVE]>,
    pub momentary: LiveText,
    pub short_term: LiveText,
    pub integrated: LiveText,
    pub peak: LiveText,
    pub correlation: LiveText,
    pub lane_width: Cell<f32>,
    pub(crate) follow_origin: Cell<f64>,
    pub(crate) follow_pad: Cell<f32>,
    pub(crate) follow_thumb: Live<[f32; 2]>,
    pub(crate) follow_offset: Live<[f32; 2]>,
    pub(crate) timeline: rune_ui::RetainedRegion,
    pub(crate) arrange_cache: RefCell<crate::views::arrange::ArrangeCache>,
    /// The height the arrange view and the dock share.
    pub work_h: Cell<f32>,
    pub arrange_width: Cell<f32>,
    pub toolbar_height: Cell<f32>,
    pub dock_bounds: Cell<[f32; 4]>,
    pub screen_w: Cell<f32>,
    /// The height of the arrange view's track rows as shown.
    pub rows_h: Cell<f32>,
    pub piano_size: Cell<[f32; 2]>,
    /// The analyzer's spectrum area, so its bars fill it.
    pub code_size: Cell<[f32; 2]>,
    pub analyzer_size: Cell<[f32; 2]>,
    pub spectrum_size: Cell<[f32; 2]>,
    /// The size of the docked FX panel, which says whether its blocks can be shown full height.
    pub fx_panel: Cell<[f32; 2]>,
    pub view: Cell<f64>,
    /// How far the track list is scrolled down, in points.
    pub rows_y: Live<f32>,
    pub across_visibility: Live<f32>,
    /// For background shaders: the master level, its balance, the position in beats and 1
    /// while playing.
    pub pulse: Live<[f32; 4]>,
    tracks: RefCell<HashMap<TrackId, Rc<Meter>>>,
    shown: Shown,
    /// The watched Synthesizer's mixer channels' levels, and their RMS levels.
    pub syn_meters: [Meter; daw_core::synthesizer::STRIPS],
    pub syn_rms: [Meter; daw_core::synthesizer::STRIPS],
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
    next: RefCell<String>,
    /// Where the playhead was last placed, in seconds as bits, the tempo it was read in and
    /// how its clock was shown.
    placed: RefCell<Option<(u64, daw_core::Tempo, Clock)>>,
}

/// How the transport's second clock reads: its unit, the project frame rate and the sample
/// rate.
pub type Clock = (daw_core::timecode::TimeUnit, daw_core::FrameRate, u32);

impl Lives {
    pub fn new() -> Self {
        Self {
            flow_in: Live::new(0.0),
            flow: std::array::from_fn(|_| Live::new(0.0)),
            cable_count: Cell::new(0),
            flow_waves: (0..daw_engine::FLOW_SLOTS * 2).map(|_| Cable {
                endpoints: Cell::new((0, 0)),
                gain: Cell::new(1.),
                identity: Cell::new((None, None, None)),
                phase: Live::new([0.; 4]),
                history: RefCell::default(),
                level: Live::new(0.),
                samples: std::array::from_fn(|_| Live::new([0.; 4])),
            }).collect(),
            playhead: Live::new([0.0, 0.0]),
            bbt: LiveText::new("1.1.000".to_string()),
            clock: LiveText::new(clock(0.0)),
            bpm: LiveText::new("120.00".to_string()),
            bpm_unit: LiveText::new("BPM · 4/4".to_string()),
            tempo_line: LiveText::new("120.00 BPM · 4/4".to_string()),
            cpu: LiveText::new("0%".to_string()),
            cpu_bar: Level::default(),
            master: Meter::default(),
            master_pairs: std::array::from_fn(|_| Meter::default()),
            stereo: crate::stereo::Scope::new(),
            wave_colors: (0..crate::views::dock::WAVE_COLUMNS).map(|_| Live::new([0.0; 4])).collect(),
            master_wave: (0..crate::views::dock::WAVE_COLUMNS).map(|_| Live::new([0.0; 4])).collect(),
            master_curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            master_held: RefCell::new([0.0; CURVE]),
            momentary: LiveText::new("−∞".to_string()),
            short_term: LiveText::new("−∞".to_string()),
            integrated: LiveText::new("−∞".to_string()),
            peak: LiveText::new("−∞".to_string()),
            correlation: LiveText::new("+0.00".to_string()),
            lane_width: Cell::new(920.0),
            follow_origin: Cell::new(0.),
            follow_pad: Cell::new(0.),
            follow_thumb: Live::new([0., 0.]),
            follow_offset: Live::new([0., 0.]),
            timeline: rune_ui::RetainedRegion::new(),
            arrange_cache: Default::default(),
            rows_y: Live::new(0.0),
            across_visibility: Live::new(0.),
            work_h: Cell::new(f32::MAX),
            arrange_width: Cell::new(f32::MAX),
            toolbar_height: Cell::default(),
            dock_bounds: Cell::default(),
            screen_w: Cell::new(f32::MAX),
            rows_h: Cell::new(400.0),
            piano_size: Cell::new([900.0, 160.0]),
            code_size: Cell::new([0.0; 2]),
            analyzer_size: Cell::new([960.0, 260.0]),
            spectrum_size: Cell::new([900.0, 150.0]),
            fx_panel: Cell::new([0.0; 2]),
            view: Cell::new(0.0),
            pulse: Live::new([0.0; 4]),
            tracks: RefCell::new(HashMap::new()),
            shown: Shown::default(),
            syn_meters: Default::default(),
            syn_rms: Default::default(),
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

    /// The latency-compensated position actually displayed, including centered follow.
    pub fn displayed_secs(&self) -> Option<f64> {
        self.shown.placed.borrow().as_ref().map(|(bits, _, _)| f64::from_bits(*bits))
    }

    pub fn place_playhead(&self, project: &Project, shown: Clock, secs: f64, bars: f32) {
        let x = ((project.tempo.to_bars(secs) - self.view.get()) as f32 / bars) * self.lane_width.get();
        let x = if x < -1.0 { -10_000.0 } else { x };
        self.playhead.set([x, 0.0]);
        let mut placed = self.shown.placed.borrow_mut();
        if placed.as_ref().is_some_and(|(at, tempo, was)| *at == secs.to_bits() && *tempo == project.tempo && *was == shown) {
            return;
        }
        match placed.as_mut() {
            Some((at, tempo, was)) => {
                *at = secs.to_bits();
                tempo.clone_from(&project.tempo);
                *was = shown;
            }
            None => *placed = Some((secs.to_bits(), project.tempo.clone(), shown)),
        }
        self.bbt.set(project.tempo.bbt(secs));
        let t = &project.tempo;
        let (bpm, (num, den)) = (t.bpm_at(secs), t.signature(t.to_bars(secs).floor()));
        self.bpm.set(format!("{bpm:.2}"));
        self.bpm_unit.set(format!("BPM · {num}/{den}"));
        self.tempo_line.set(format!("{bpm:.2} BPM · {num}/{den}"));
        let (unit, rate, sample_rate) = shown;
        self.clock.set(unit.format(secs, rate, sample_rate));
    }

    /// Returns whether any meter is still moving, so the caller keeps frames coming.
    pub fn apply(&self, project: &Project, feed: Option<&Feed>, analysis: Option<&Analysis>, current: bool, dt: f32) -> bool {
        let silent = [0.0; 2];
        let mut moving = false;
        let now = feed.filter(|_| current);
        for (i, t) in project.tracks.iter().enumerate() {
            let pre = t.meter.pre_fader;
            let peaks = now.and_then(|f| if pre { f.pre.get(i) } else { f.tracks.get(i) }.copied()).unwrap_or(silent);
            let m = self.track(t.id);
            if t.meter.rms {
                m.apply_rms(now.map_or(silent, |f| f.mean_square(i, pre)), peaks, dt);
            } else {
                m.apply(peaks, dt);
            }
            moving |= m.active();
        }
        self.master.apply(feed.map(|f| f.master).unwrap_or(silent), dt);
        moving |= self.master.active();
        for (k, m) in self.master_pairs.iter().enumerate() {
            let c = 2 * k + 2;
            let peaks = feed.filter(|f| c < f.master_channels).map_or(silent, |f| [f.master_wide[c], f.master_wide[c + 1]]);
            if peaks != silent || m.active() {
                m.apply(peaks, dt);
                moving |= m.active();
            }
        }
        let s = &self.shown;
        if let Some(f) = feed {
            self.show(&self.cpu, &s.cpu, |o| {
                let _ = write!(o, "{:.0}%", (f.load * 100.0).min(999.0));
            });
            self.cpu_bar.set(f.load);
        }
        if let Some(a) = analysis {
            self.show_spectrum(&a.spectrum);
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
        }
        moving
    }

    /// Follow the shown chain's levels, falling back slowly so flow fades rather than blinks.
    pub fn apply_flow(&self, (input, outs): FlowLevels, engine: Option<&daw_engine::Engine>, dt: f32) {
        let fall = (-dt / 0.25).exp();
        let follow = |live: &Live<f32>, peak: f32| {
            let v = ((peak_db(peak) + 60.0) / 60.0).clamp(0.0, 1.0);
            let now = live.get();
            let next = if v > now { v } else { now * fall };
            if (next - now).abs() > 1e-3 || (next == 0.0) != (now == 0.0) {
                live.set(if next < 0.01 { 0.0 } else { next });
            }
        };
        follow(&self.flow_in, input.0.abs());
        for (live, (peak, _)) in self.flow.iter().zip(outs) {
            follow(live, peak.abs());
        }
        let Some(engine) = engine else { return };
        for wave in self.flow_waves.iter().take(self.cable_count.get()) {
            let (from, to) = wave.endpoints.get();
            let (peak, source) = if from == 0 { input } else { outs.get(from - 1).copied().unwrap_or_default() };
            let target = to.checked_sub(1).and_then(|k| outs.get(k)).map_or(0, |v| v.1);
            let peak = engine.routed_signed_peak(source, target).unwrap_or(peak) * wave.gain.get();
            if peak == 0. && wave.level.get() == 0. { continue; }
            follow(&wave.level, peak.abs());
            let mut history = wave.history.borrow_mut();
            if wave.level.get() == 0. {
                *history = CableHistory::default();
            } else {
                history.advance(peak, dt);
            }
            wave.phase.set([history.fraction, 0., 0., 0.]);
            for (group, values) in wave.samples.iter().zip(history.bins.as_chunks::<4>().0) {
                if group.get() != *values { group.set(*values); }
            }
        }
    }

    pub fn show_spectrum(&self, spectrum: &[f32]) {
        follow_curve(&mut self.master_held.borrow_mut(), spectrum, &self.master_curve, [0.0, 1.0]);
    }

}

fn peak_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

#[cfg(test)]
mod tests {
    #[test]
    fn clipped_transients_travel_toward_the_receiver_at_the_same_speed_on_fast_displays() {
        for subdivisions in [1, 2, 4] {
            let mut history = super::CableHistory::default();
            let dt = 1. / (60. * subdivisions as f32);
            history.advance(-1.25, dt);
            for _ in 1..15 * subdivisions { history.advance(0., dt); }
            assert_eq!(history.bins[15], -1.25);
            for _ in 0..17 * subdivisions { history.advance(0., dt); }
            assert_eq!(history.bins, [0.; 32]);
        }
    }

    #[test]
    fn the_tempo_shown_follows_the_playhead_along_a_ramp() {
        use daw_core::{Point, Shape};
        let mut s = crate::app::State::new();
        let mut t = s.project.tempo.clone();
        t.set_points(vec![Point::new(0.0, 120.0).shaped(Shape::Linear), Point::new(16.0, 180.0)]);
        s.project.tempo = t;
        s.cursor = 0.0;
        s.lives.place_playhead(&s.project, s.clock_shown(), 3.0, s.bars);
        let bpm: f64 = s.lives.bpm.get().parse().unwrap();
        assert!(bpm > 125.0 && bpm < 175.0, "partway up the ramp, not at the cursor: {bpm}");
        assert!(s.lives.tempo_line.get().starts_with(&*s.lives.bpm.get()), "the tempo track's head says the same");
    }
}
