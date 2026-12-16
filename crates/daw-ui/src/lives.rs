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

#[derive(Clone, Copy, PartialEq)]
struct CableId {
    owner: Option<TrackId>,
    from: Option<u32>,
    to: Option<u32>,
    mapping: u64,
}

/// One-based displayed slots, with zero for Input or Output.
#[derive(Clone, Copy, PartialEq)]
pub enum CableTap {
    Wire(usize, usize),
    Split(usize),
    Join(usize),
}

pub struct Cable {
    endpoints: Cell<CableTap>,
    identity: Cell<Option<CableId>>,
    gain: Cell<f32>,
    pub phase: Live<[f32; 4]>,
    history: RefCell<CableHistory>,
    pub level: Live<f32>,
    pub samples: [Live<[f32; 4]>; 8],
}

/// The newest signed peak enters at the source. The remaining bins travel
/// toward the destination at 60 bins/s. The shader shows a shorter slice
/// on narrow gaps to keep peaks far enough apart to distinguish.
#[derive(Default)]
struct CableHistory {
    bins: [f32; 32],
    fraction: f32,
    clip_left: f32,
}

impl CableHistory {
    fn advance(&mut self, peak: f32, dt: f32) {
        let dt = dt.clamp(0., 1.);
        self.clip_left = if peak.abs() >= 1. { 0.45 } else { (self.clip_left - dt).max(0.) };
        self.fraction += dt * 60.;
        let steps = self.fraction.floor() as usize;
        self.fraction -= steps as f32;
        if peak.abs() > self.bins[0].abs() { self.bins[0] = peak; }
        if steps != 0 {
            // A slow frame may span several bins. Interpolate between known
            // peaks instead of inserting artificial gaps in a sustained tone.
            let n = steps.min(31);
            let previous = self.bins[1];
            self.bins.copy_within(1..32 - n, 1 + n);
            self.bins[1] = self.bins[0];
            self.bins[0] = 0.;
            if n > 1 {
                let newest = self.bins[1];
                for i in 1..n {
                    let t = i as f32 / n as f32;
                    self.bins[i + 1] = newest * (1. - t) + previous * t;
                }
            }
        }
    }
}

impl Cable {
    pub fn bind(&self, owner: Option<TrackId>, tap: CableTap, chain: &[daw_core::FxSlot], gain: f32) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let slot = |i: usize| i.checked_sub(1).and_then(|k| chain.get(k));
        let (from, to) = match tap {
            CableTap::Wire(from, to) => (Some(from), Some(to)),
            CableTap::Split(from) => (Some(from), None),
            CableTap::Join(to) => (None, Some(to)),
        };
        let source = from.and_then(slot).map(|f| f.id);
        let destination = to.and_then(slot);
        let map = match (tap, destination) {
            (CableTap::Wire(_, _), Some(f)) => f.inputs.iter().find(|l| l.from == source.unwrap_or(daw_core::flow::INPUT)).and_then(|l| l.chans.as_ref()),
            (CableTap::Wire(k, 0), _) => slot(k).and_then(|f| f.out_chans.as_ref()),
            _ => None,
        };
        let mapping = map.map_or(0, |channels| {
            let mut hash = DefaultHasher::new();
            channels.hash(&mut hash);
            hash.finish()
        });
        let key = CableId { owner, from: source, to: destination.map(|f| f.id), mapping };
        let moved = self.endpoints.replace(tap) != tap;
        let adjusted = self.gain.replace(gain) != gain;
        if self.identity.replace(Some(key)) != Some(key) || moved || adjusted {
            self.clear();
        }
    }

    fn clear(&self) {
        *self.history.borrow_mut() = CableHistory::default();
        self.level.set(0.);
        self.phase.set([0.; 4]);
        for group in &self.samples { group.set([0.; 4]); }
    }

    fn advance(&self, signed_peak: f32, dt: f32) {
        let peak = signed_peak * self.gain.get();
        let now = self.level.get();
        if peak.abs() <= 0.001 && now == 0. { return; }
        let mut history = self.history.borrow_mut();
        history.advance(peak, dt);
        let target = ((peak_db(peak.abs()) + 60.) / 60.).clamp(0., 1.);
        // Keep brief clips legible even on the shortest cables, then fade
        // smoothly down to silence. Stop updating uniforms once silent.
        let clip = (history.clip_left / 0.25).min(1.);
        let level = target.max(clip * 0.8).max(now * (-dt / 0.20).exp());
        if level < 0.01 {
            drop(history);
            self.clear();
            return;
        }
        if level != now { self.level.set(level); }
        let phase = [history.fraction, clip, 0., 0.];
        if self.phase.get() != phase { self.phase.set(phase); }
        for (group, values) in self.samples.iter().zip(history.bins.as_chunks::<4>().0) {
            if group.get() != *values { group.set(*values); }
        }
    }
}

pub struct Lives {
    /// How loud the shown chain's input and each of its blocks are, 0 to 1, for its graph.
    pub flow_in: Live<f32>,
    pub flow: [Live<f32>; daw_engine::FLOW_SLOTS],
    pub flow_waves: Box<[Cable]>,
    pub cable_count: Cell<usize>,
    active_cables: Cell<usize>,
    pub midi_playhead: Live<[f32; 2]>,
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
            active_cables: Cell::new(0),
            flow_waves: (0..daw_engine::FLOW_SLOTS * 2).map(|_| Cable {
                endpoints: Cell::new(CableTap::Wire(0, 0)),
                gain: Cell::new(1.),
                identity: Cell::new(None),
                phase: Live::new([0.; 4]),
                history: RefCell::default(),
                level: Live::new(0.),
                samples: std::array::from_fn(|_| Live::new([0.; 4])),
            }).collect(),
            midi_playhead: Live::new([0., 0.]),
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
        let active = if engine.is_some() { self.cable_count.get().min(self.flow_waves.len()) } else { 0 };
        let previous = self.active_cables.replace(active);
        for wave in &self.flow_waves[active.min(previous)..previous] { wave.clear(); }
        let Some(engine) = engine else { return };
        let at = |i: usize| if i == 0 { input } else { outs.get(i - 1).copied().unwrap_or_default() };
        for wave in &self.flow_waves[..active] {
            let peak = match wave.endpoints.get() {
                CableTap::Split(from) => at(from).0,
                CableTap::Join(to) => {
                    let target = if to == 0 { 0 } else { at(to).1 };
                    if to != 0 && target == 0 { 0. } else { engine.joined_signed_peak(target).unwrap_or_default() }
                }
                CableTap::Wire(from, to) => {
                    let (peak, source) = at(from);
                    let target = if to == 0 { 0 } else { at(to).1 };
                    engine.routed_signed_peak(source, target).unwrap_or(peak)
                }
            };
            wave.advance(peak, dt);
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
    use super::CableTap;

    #[test]
    fn cable_clips_follow_gain_and_clear_when_rerouted_or_unwatched() {
        let lives = super::Lives::new();
        let cable = &lives.flow_waves[0];
        let owner = Some(daw_core::TrackId(1));
        cable.bind(owner, CableTap::Wire(0, 0), &[], 2.);
        cable.advance(-0.5, 1. / 60.);
        assert_eq!(cable.phase.get()[1], 1.);
        cable.advance(0., 0.15);
        assert_eq!(cable.phase.get()[1], 1.);
        cable.bind(owner, CableTap::Wire(0, 0), &[], 0.5);
        assert_eq!(cable.phase.get(), [0.; 4]);
        assert_eq!(cable.level.get(), 0.);
        cable.advance(-1.25, 1. / 60.);
        assert_eq!(cable.phase.get()[1], 0.);
        assert!(cable.level.get() > 0.);
        cable.bind(None, CableTap::Wire(0, 0), &[], 0.5);
        assert!(cable.samples.iter().all(|v| v.get() == [0.; 4]));
        cable.advance(0.5, 1. / 60.);
        lives.active_cables.set(1);
        lives.apply_flow(((0., 0), [(0., 0); daw_engine::FLOW_SLOTS]), None, 0.01);
        assert_eq!(cable.level.get(), 0.);
    }

    #[test]
    fn reusing_the_same_output_keeps_the_history_until_its_channels_change() {
        let lives = super::Lives::new();
        let cable = &lives.flow_waves[0];
        let mut chain = [daw_core::FxSlot::builtin(daw_core::fx::Builtin::Tuner)];
        cable.bind(None, CableTap::Wire(1, 0), &chain, 1.);
        cable.advance(-1.1, 1. / 60.);
        cable.bind(None, CableTap::Wire(1, 0), &chain, 1.);
        assert_eq!(cable.samples[0].get()[1], -1.1);
        let mut channels = daw_core::chans::ChanMap::default();
        channels.put(0, 2);
        chain[0].out_chans = Some(channels);
        cable.bind(None, CableTap::Wire(1, 0), &chain, 1.);
        assert_eq!(cable.level.get(), 0.);
        assert_eq!(cable.phase.get(), [0.; 4]);
        assert_eq!(cable.samples[0].get(), [0.; 4]);
    }

    #[test]
    fn cable_history_preserves_sustained_signals_at_low_refresh_and_fades_after_silence() {
        let lives = super::Lives::new();
        let cable = &lives.flow_waves[0];
        for _ in 0..20 { cable.advance(0.25, 1. / 30.); }
        assert_eq!(cable.history.borrow().bins[1..], [0.25; 31]);
        let loud = cable.level.get();
        cable.advance(0., 0.1);
        assert!(cable.level.get() > 0. && cable.level.get() < loud);
        for _ in 0..12 { cable.advance(0., 0.1); }
        assert_eq!(cable.level.get(), 0.);
        assert!(cable.samples.iter().all(|v| v.get() == [0.; 4]));
    }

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
