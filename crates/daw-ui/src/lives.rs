//! Values that change every frame. Views bind them once; `apply` moves them from the engine.

use crate::kit::{Level, Meter};
use daw_core::fx::{DisplayMode, MeterScale};
use daw_core::{Project, TrackId, clock};
use daw_engine::{Analysis, Feed};
use rune_ui::{Color, Live, LiveText};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::rc::Rc;

pub struct Lives {
    /// How loud the shown chain's input and each of its blocks are, 0 to 1, for its graph.
    pub flow_in: Live<f32>,
    pub flow: [Live<f32>; daw_engine::FLOW_SLOTS],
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
    pub master_curve: [Live<[f32; 4]>; CURVE / 4],
    master_held: RefCell<[f32; CURVE]>,
    pub momentary: LiveText,
    pub short_term: LiveText,
    pub integrated: LiveText,
    pub peak: LiveText,
    pub correlation: LiveText,
    pub lane_width: Cell<f32>,
    /// The height the arrange view and the dock share.
    pub work_h: Cell<f32>,
    pub screen_w: Cell<f32>,
    /// The height of the arrange view's track rows as shown.
    pub rows_h: Cell<f32>,
    pub piano_size: Cell<[f32; 2]>,
    /// The analyser's spectrum area, so its bars fill it.
    pub spectrum_size: Cell<[f32; 2]>,
    pub fx_size: Cell<[f32; 2]>,
    /// The room the effect editor has, so its display can take what the controls leave.
    pub fx_room: Cell<[f32; 2]>,
    /// The size of the docked FX panel, which says whether its blocks can be shown full height.
    pub fx_panel: Cell<[f32; 2]>,
    /// The watched effect's output spectrum as [`CURVE`] heights, four to a slot, and its gain
    /// changes down and up.
    pub fx_curve: [Live<[f32; 4]>; CURVE / 4],
    fx_held: RefCell<[f32; CURVE]>,
    /// The watched effect's input and side chain key spectra, as `fx_curve` is.
    pub fx_pre: [Live<[f32; 4]>; CURVE / 4],
    fx_pre_held: RefCell<[f32; CURVE]>,
    pub fx_key: [Live<[f32; 4]>; CURVE / 4],
    fx_key_held: RefCell<[f32; CURVE]>,
    /// The spectrum compared with the watched effect's, and where the two collide.
    pub fx_other: [Live<[f32; 4]>; CURVE / 4],
    fx_other_held: RefCell<[f32; CURVE]>,
    pub fx_collide: [Live<[f32; 4]>; CURVE / 4],
    fx_collide_held: RefCell<[f32; CURVE]>,
    /// The part of the frequency range the effect's display shows, 0 to 1 at each end, which
    /// the spectra's curves span.
    pub fx_span: Cell<[f32; 2]>,
    pub fx_down: Vec<Level>,
    pub fx_up: Vec<Level>,
    /// The watched effect's output loudness: momentary, short-term, integrated and true peak.
    pub fx_loudness: [LiveText; 4],
    /// Since the watched limiter's readings were reset: the loudest momentary and short-term
    /// loudness, the loudness range and the peak to loudness ratio.
    pub fx_stats: [LiveText; 4],
    /// The watched limiter's momentary, short-term and integrated loudness on its loudness
    /// meter, and its true peak on its output meter, 0 to 1.
    pub fx_bars: [Level; 4],
    pub fx_meters: Cell<FxMeters>,
    /// The watched limiter's loudness readings are held.
    pub fx_paused: Cell<bool>,
    /// How a dynamics history scrolls: `None` for the steady pace the compressor and gate use.
    pub fx_scroll: Cell<Option<DisplayMode>>,
    /// The watched dynamics' recent past, oldest first, four to a slot: input levels, 0 to 1
    /// over [`HISTORY_DB`], and gain reductions, 0 to 1 over [`REDUCTION_DB`].
    pub fx_history: [Live<[f32; 4]>; HISTORY / 4],
    pub fx_reduction: [Live<[f32; 4]>; HISTORY / 4],
    /// The watched limiter's output levels over its history, as `fx_history`.
    pub fx_output: [Live<[f32; 4]>; HISTORY / 4],
    /// What a limiter's output history is lifted by: its gain while unity gain turns it back down.
    pub fx_lift: Cell<f32>,
    /// Where the limiter history's reduction peak labels sit and what they read, off the display
    /// while unused.
    pub fx_labels: [(Live<[f32; 2]>, LiveText); LABELS],
    /// The history display's width and height, to place its labels.
    fx_history_size: Cell<[f32; 2]>,
    history: RefCell<History>,
    /// The watched effect's output level on each channel.
    pub fx_out: Meter,
    /// The watched limiter's loudest true peak since its readings were reset.
    pub fx_peak: LiveText,
    /// The colours of the watched limiter's momentary, short-term, integrated, loudest momentary
    /// and loudest short-term readings against its target, and its loudest peak against its ceiling.
    pub fx_tones: [Live<Color>; 6],
    /// Where the input sits on a dynamics editor's transfer curve, as an offset, and what the
    /// editor last drew: its side, lowest dB and the gain before its detector.
    pub fx_dot: Live<[f32; 2]>,
    pub fx_graph: Cell<[f32; 3]>,
    pub view: Cell<f64>,
    /// How far the track list is scrolled down, in points.
    pub rows_y: Live<f32>,
    /// For background shaders: the master level, its balance, the position in beats and 1
    /// while playing.
    pub pulse: Live<[f32; 4]>,
    tracks: RefCell<HashMap<TrackId, Rc<Meter>>>,
    shown: Shown,
    /// The watched Synthesiser's mixer channels' levels, and their RMS levels.
    pub syn_meters: [Meter; daw_core::synthesiser::STRIPS],
    pub syn_rms: [Meter; daw_core::synthesiser::STRIPS],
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
    stats: [RefCell<String>; 4],
    labels: [RefCell<String>; LABELS],
    most_peak: RefCell<String>,
    next: RefCell<String>,
    /// Where the playhead was last placed, in seconds as bits, the tempo it was read in and
    /// how its clock was shown.
    placed: RefCell<Option<(u64, daw_core::Tempo, Clock)>>,
}

/// How the transport's second clock reads: its unit, the project frame rate and the sample
/// rate.
pub type Clock = (daw_core::timecode::TimeUnit, daw_core::FrameRate, u32);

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

/// How many points the effect spectrum's curve passes through.
pub const CURVE: usize = 64;

/// Ease `held` towards the part `span` of `spectrum` resampled to [`CURVE`] points, and show it
/// in `lives`.
fn follow_curve(held: &mut [f32; CURVE], spectrum: &[f32], lives: &[Live<[f32; 4]>; CURVE / 4], [lo, hi]: [f32; 2]) {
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
fn label_peaks(reduction: &VecDeque<f32>) -> [Option<(usize, f32)>; LABELS] {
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
            flow_in: Live::new(0.0),
            flow: std::array::from_fn(|_| Live::new(0.0)),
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
            master_curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            master_held: RefCell::new([0.0; CURVE]),
            momentary: LiveText::new("−∞".to_string()),
            short_term: LiveText::new("−∞".to_string()),
            integrated: LiveText::new("−∞".to_string()),
            peak: LiveText::new("−∞".to_string()),
            correlation: LiveText::new("+0.00".to_string()),
            lane_width: Cell::new(920.0),
            rows_y: Live::new(0.0),
            work_h: Cell::new(f32::MAX),
            screen_w: Cell::new(f32::MAX),
            rows_h: Cell::new(400.0),
            piano_size: Cell::new([900.0, 160.0]),
            spectrum_size: Cell::new([900.0, 150.0]),
            fx_size: Cell::new([1000.0, 196.0]),
            fx_room: Cell::new([0.0; 2]),
            fx_panel: Cell::new([0.0; 2]),
            fx_curve: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_held: RefCell::new([0.0; CURVE]),
            fx_pre: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_pre_held: RefCell::new([0.0; CURVE]),
            fx_key: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_key_held: RefCell::new([0.0; CURVE]),
            fx_other: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_other_held: RefCell::new([0.0; CURVE]),
            fx_collide: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_collide_held: RefCell::new([0.0; CURVE]),
            fx_span: Cell::new([0.0, 1.0]),
            fx_down: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_up: (0..daw_dsp::METERS).map(|_| Level::default()).collect(),
            fx_loudness: std::array::from_fn(|_| LiveText::new("−∞".to_string())),
            fx_history: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_reduction: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_output: std::array::from_fn(|_| Live::new([0.0; 4])),
            fx_lift: Cell::new(0.0),
            fx_labels: std::array::from_fn(|_| (Live::new([-1000.0; 2]), LiveText::new(String::new()))),
            fx_history_size: Cell::new([0.0; 2]),
            history: RefCell::new(History {
                input: VecDeque::from(vec![0.0; HISTORY]),
                reduction: VecDeque::from(vec![0.0; HISTORY]),
                output: VecDeque::from(vec![0.0; HISTORY]),
                smoothed: -200.0,
                loudest_out: -200.0,
                per: HISTORY_FRAMES,
                ..History::default()
            }),
            fx_out: Meter::default(),
            fx_peak: LiveText::new("−∞".to_string()),
            fx_tones: std::array::from_fn(|_| Live::new(crate::theme::TEXT())),
            fx_stats: std::array::from_fn(|_| LiveText::new("−∞".to_string())),
            fx_bars: Default::default(),
            fx_meters: Cell::new(FxMeters { top: 0.0, span: 27.0, zero: 0.0, scale: MeterScale::Db32, target: None, ceiling: 0.0 }),
            fx_paused: Cell::new(false),
            fx_scroll: Cell::new(None),
            fx_dot: Live::new([-100.0, -100.0]),
            fx_graph: Cell::new([0.0, -60.0, 0.0]),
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
            let m = self.fx_meters.get();
            let [mo, st, int, tp] = a.watch_loudness;
            for ((live, shown), v) in self.fx_loudness.iter().zip(&s.loudness).zip([mo - m.zero, st - m.zero, int - m.zero, tp]) {
                self.show(live, shown, |o| write_lufs(o, v));
            }
            let [most_m, most_s, range, most_peak] = a.watch_stats;
            for ((live, shown), v) in self.fx_stats.iter().zip(&s.stats).zip([most_m - m.zero, most_s - m.zero, range, most_peak - int]) {
                self.show(live, shown, |o| write_db(o, v, "−", "–"));
            }
            self.show(&self.fx_peak, &s.most_peak, |o| write_db(o, most_peak, "−", "−∞"));
            for (tone, v) in self.fx_tones.iter().zip([mo, st, int, most_m, most_s]) {
                tone.set(Tone::loudness(v, m.target).color());
            }
            self.fx_tones[5].set(Tone::peak(most_peak, m.ceiling).color());
            for (bar, v) in self.fx_bars.iter().zip([mo, st, int]) {
                bar.set(1.0 - (m.top - v) / m.span);
            }
            self.fx_bars[3].set(1.0 - m.scale.place(tp));
        }
        moving
    }

    /// Show the watched effect's spectrum, gain changes and input peak, or clear them.
    /// Follow the shown chain's levels, falling back slowly so flow fades rather than blinks.
    pub fn apply_flow(&self, (input, outs): (f32, [f32; daw_engine::FLOW_SLOTS]), dt: f32) {
        let fall = (-dt / 0.25).exp();
        let follow = |live: &Live<f32>, peak: f32| {
            let v = ((peak_db(peak) + 60.0) / 60.0).clamp(0.0, 1.0);
            let now = live.get();
            let next = if v > now { v } else { now * fall };
            if (next - now).abs() > 1e-3 || (next == 0.0) != (now == 0.0) {
                live.set(if next < 0.01 { 0.0 } else { next });
            }
        };
        follow(&self.flow_in, input);
        for (live, peak) in self.flow.iter().zip(outs) {
            follow(live, peak);
        }
    }

    pub fn apply_watch(&self, watch: Option<(&[f32], &[f32], f32)>) {
        let (spectrum, changes, input) = watch.unwrap_or((&[], &[], 0.0));
        self.follow_dynamics(input, changes.first().copied().unwrap_or(0.0));
        follow_curve(&mut self.fx_held.borrow_mut(), spectrum, &self.fx_curve, self.fx_span.get());
        let full = crate::views::fx_kit::CHANGE_DB;
        for (k, (down, up)) in self.fx_down.iter().zip(&self.fx_up).enumerate() {
            let c = changes.get(k).copied().unwrap_or(0.0);
            down.set((-c).max(0.0) / full);
            up.set(c.max(0.0) / full);
        }
    }

    fn show_history(&self, h: &History) {
        for (lives, q) in [(&self.fx_history, &h.input), (&self.fx_reduction, &h.reduction)] {
            for (slot, live) in lives.iter().enumerate() {
                live.set(std::array::from_fn(|i| q[slot * 4 + i]));
            }
        }
        if h.mode.is_some() {
            for (slot, live) in self.fx_output.iter().enumerate() {
                live.set(std::array::from_fn(|i| h.output[slot * 4 + i]));
            }
            self.show_labels(h);
        }
    }

    /// Put a label on each of the history's biggest reduction peaks, and the rest away.
    fn show_labels(&self, h: &History) {
        let [w, ht] = self.fx_history_size.get();
        let peaks = label_peaks(&h.reduction);
        for (((at, text), shown), peak) in self.fx_labels.iter().zip(&self.shown.labels).zip(peaks) {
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
        if self.fx_history_size.replace(size) != size {
            let h = self.history.borrow();
            if h.mode.is_some() {
                self.show_labels(&h);
            }
        }
    }

    /// Meter the watched effect's output, and keep its loudest for the history's next point.
    pub fn apply_output(&self, peaks: [f32; 2], dt: f32) {
        self.fx_out.apply(peaks, dt);
        let mut h = self.history.borrow_mut();
        h.loudest_out = h.loudest_out.max(daw_core::mix::gain_to_db(peaks[0].max(peaks[1])).max(-200.0));
    }

    pub fn show_spectrum(&self, spectrum: &[f32]) {
        follow_curve(&mut self.master_held.borrow_mut(), spectrum, &self.master_curve, [0.0, 1.0]);
    }

    /// Show the watched effect's input and key spectra, empty when not shown.
    pub fn apply_watch_more(&self, pre: &[f32], key: &[f32]) {
        let span = self.fx_span.get();
        follow_curve(&mut self.fx_pre_held.borrow_mut(), pre, &self.fx_pre, span);
        follow_curve(&mut self.fx_key_held.borrow_mut(), key, &self.fx_key, span);
    }

    /// Show the spectrum compared with the watched effect's and where they collide, empty
    /// when not shown.
    pub fn apply_other(&self, other: &[f32], collide: &[f32]) {
        let span = self.fx_span.get();
        follow_curve(&mut self.fx_other_held.borrow_mut(), other, &self.fx_other, span);
        follow_curve(&mut self.fx_collide_held.borrow_mut(), collide, &self.fx_collide, span);
    }

    /// Move the transfer curve's point and scroll the level and reduction history.
    fn follow_dynamics(&self, input: f32, change: f32) {
        let mut h = self.history.borrow_mut();
        let db = daw_core::mix::gain_to_db(input).max(-200.0);
        h.smoothed = if db > h.smoothed { db } else { h.smoothed + (db - h.smoothed) * 0.25 };
        h.loudest = h.loudest.max(db);
        h.deepest = h.deepest.min(change);
        h.frames += 1;
        let mode = self.fx_scroll.get();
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
            let output = ((h.loudest_out + self.fx_lift.get() + HISTORY_DB) / HISTORY_DB).clamp(0.0, 1.0);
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

fn peak_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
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
        let lives = Lives::new();
        lives.fx_scroll.set(Some(DisplayMode::Fast));
        lives.set_history_size([630.0, 200.0]);
        for k in 0..40 {
            let hit = k % 10 == 0;
            lives.apply_output([0.5, 0.25], 1.0 / 60.0);
            lives.apply_watch(Some((&[], &[if hit { -6.0 } else { 0.0 }], 1.0)));
        }
        let out = lives.fx_output[HISTORY / 4 - 1].get()[3];
        let want = (daw_core::mix::gain_to_db(0.5) + HISTORY_DB) / HISTORY_DB;
        assert!((out - want).abs() < 1e-3, "{out} {want}");
        let shown: Vec<_> = lives.fx_labels.iter().filter(|(at, _)| at.get()[0] >= 0.0).map(|(at, text)| (at.get(), text.get().to_string())).collect();
        assert!(!shown.is_empty() && shown.iter().all(|(_, t)| t == "−6.0"), "{shown:?}");
        assert!(shown.iter().all(|([x, y], _)| (0.0..630.0).contains(x) && (*y - (6.0 / REDUCTION_DB * 200.0 + 3.0)).abs() < 1e-3), "{shown:?}");
        lives.fx_lift.set(6.0);
        for _ in 0..2 {
            lives.apply_output([0.5, 0.25], 1.0 / 60.0);
            lives.apply_watch(Some((&[], &[0.0], 1.0)));
        }
        assert!(lives.fx_output[HISTORY / 4 - 1].get()[3] > want + 0.09, "unity gain lifts the output back up");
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
