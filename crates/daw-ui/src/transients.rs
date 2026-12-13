//! Transients in audio items, as REAPER's transient detection settings and the kind of sound
//! say: found at once for a short item and on a thread for a long one, kept by source span and
//! settings, and used by stretch markers, Tab to transient and dynamic split.

use crate::app::State;
use crate::media::ItemRef;
use daw_core::settings::{DynamicSplit, Material, SplitAction, Transients as Detection};
use daw_core::{Edit, Item, ItemId, TrackId};
use daw_dsp::onset::{Features, Params};
use daw_media::Clip;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Items whose span of source is longer than this, in seconds, are looked through on a thread.
const LONG_SECS: f64 = 15.0;
/// How many items' transients are kept.
const KEEP: usize = 16;

/// Where an item's transients are, in seconds of its source, and the detector that found them.
#[derive(Debug)]
pub struct Found {
    pub times: Vec<f64>,
    pub material: Material,
    pub features: Features,
}

/// How long from a slice's start its velocity is measured over, in seconds.
const ATTACK: f64 = 0.05;

/// What a search started on a thread goes on to do once it's done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Nothing,
    Stretch(ItemId),
    Tighten(crate::tighten::Request),
    Tab(bool),
    Split,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    path: PathBuf,
    from: usize,
    to: usize,
    settings: Detection,
    bpm: u64,
    mapping: Option<(ItemId, u64)>,
    channels: daw_core::ChannelMode,
}

struct Running {
    key: Key,
    rx: Receiver<Found>,
    then: Vec<Then>,
}

#[derive(Default)]
pub struct Transients {
    found: VecDeque<(Key, Arc<Found>)>,
    running: Vec<Running>,
    /// Goes up whenever transients are found.
    generation: u64,
}

/// Where dynamic split cuts an item and where its gate is open, on the timeline.
struct Planned {
    r: ItemRef,
    at: Vec<f64>,
    spans: Vec<(f64, f64)>,
}

/// A piece dynamic split made, as a chromatic MIDI item and a sampler use it.
struct Slice {
    position: f64,
    length: f64,
    path: Option<PathBuf>,
    /// Where it starts in its source, in seconds.
    from: f64,
    peak: f32,
}

/// What a dynamic split made: how many cuts or marks, the track it put the slices' MIDI item
/// on and whether that track got a sampler.
#[derive(Debug, Default)]
pub struct SplitDone {
    pub cuts: usize,
    pub track: Option<TrackId>,
    pub sampler: bool,
}

type PreviewKey = (DynamicSplit, Detection, u64, u64, Vec<ItemRef>);

/// The cuts dynamic split would make while its dialog is open, and what they were worked out for.
#[allow(clippy::type_complexity)]
pub struct SplitPreview {
    key: PreviewKey,
    items: Vec<(ItemId, Vec<f64>, Vec<(f64, f64)>)>,
}

impl SplitPreview {
    pub fn items(&self) -> usize {
        self.items.len()
    }

    pub fn cuts(&self) -> usize {
        self.items.iter().map(|(_, at, _)| at.len()).sum()
    }
}

/// A note's velocity for a slice whose attack peaks at `peak`: 1 at -48 dB, 127 at full scale.
fn velocity(peak: f32) -> u8 {
    let db = 20.0 * peak.max(1e-6).log10();
    (((db + 48.0) / 48.0).clamp(0.0, 1.0) * 126.0 + 1.0).round() as u8
}

/// A Synthesiser playing `path` cut at `starts` (0 to 1 through it), each slice on its own key
/// from `root` up, at its own speed and once through.
fn slice_synth(path: PathBuf, starts: Vec<f32>, root: u8) -> daw_core::Synthesiser {
    use daw_core::synthesiser::{LoopMode, Osc, OscMode, SliceMode, SlicePlay};
    let mut s = daw_core::Synthesiser::default();
    s.filters[0].on = false;
    s.oscs[0] = Osc { on: true, mode: OscMode::Sample, loop_mode: LoopMode::Off, position: 0.0, random_phase: 0.0, slice_mode: SliceMode::Manual, slice_play: SlicePlay::Single, slice_root: root, ..s.oscs[0] };
    s.oscs.audio[0] = Some(path);
    s.oscs.slices[0] = starts;
    s
}

impl Transients {
    fn cached(&self, key: &Key) -> Option<Arc<Found>> {
        self.found.iter().find(|(k, _)| k == key).map(|(_, f)| f.clone())
    }

    fn keep(&mut self, key: Key, found: Arc<Found>) {
        if self.found.len() >= KEEP {
            self.found.pop_front();
        }
        self.found.push_back((key, found));
        self.generation += 1;
    }

    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }
}

fn params(key: &Key) -> Params {
    let s = key.settings;
    Params { material: s.material, sensitivity: s.sensitivity / 100.0, threshold_db: s.threshold_db, zero_crossings: s.zero_crossings, bpm: f64::from_bits(key.bpm) }
}

pub(crate) struct Spacing {
    map: daw_core::tempo::TempoMap,
    warp: daw_core::Warp,
    start: f64,
}

impl Spacing {
    pub(crate) fn new(item: &Item, tempo: &daw_core::Tempo) -> Self {
        Self { map: daw_core::tempo::TempoMap::new(tempo.clone()), warp: daw_core::Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch), start: item.position - item.offset }
    }

    pub(crate) fn gap(&self, source: f64) -> f32 {
        let qn = self.map.qn_at(self.start + self.warp.pos_at(source));
        let next = self.map.secs_at(qn + 0.9 / 8.0);
        (self.warp.source_at(next - self.start) - source) as f32
    }
}

fn search(clip: &Arc<Clip>, key: &Key, spacing: Option<Spacing>) -> Found {
    let x = clip.analysis_samples(key.from..key.to, key.channels);
    let rate = clip.rate as f64;
    let from = key.from as f64 / rate;
    let o = if let Some(spacing) = spacing {
        daw_dsp::onset::detect_with_gap(&x, rate as f32, &params(key), &|t| spacing.gap(from + t))
    } else {
        daw_dsp::onset::detect(&x, rate as f32, &params(key))
    };
    Found { times: o.times.iter().map(|t| t + from).collect(), material: o.material, features: o.features }
}

/// The source seconds `item` plays, from its first to its last.
fn source_span(item: &Item) -> (f64, f64) {
    let w = daw_core::Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch);
    (w.source_at(item.offset), w.source_at(item.offset + item.length))
}

/// Where along `item`'s take each of `times`, in source seconds, falls, for those inside it.
pub fn take_positions(item: &Item, times: &[f64]) -> Vec<f64> {
    let w = daw_core::Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch);
    let (a, b) = source_span(item);
    let lo = times.partition_point(|&t| t <= a);
    let hi = times.partition_point(|&t| t < b);
    times[lo..hi].iter().map(|&t| w.pos_at(t)).collect()
}

/// Where on the timeline each of `times`, in source seconds, falls, for those inside `item`.
pub fn timeline(item: &Item, times: &[f64]) -> Vec<f64> {
    take_positions(item, times).into_iter().map(|p| item.take_to_time(p)).collect()
}

/// Where the cuts between pieces go on `item`, from transients on the timeline and gate spans:
/// sorted, inside it, and no closer than the least length to each other or its ends.
fn cuts(item: &Item, hits: &[f64], spans: &[(f64, f64)], ds: &DynamicSplit) -> Vec<f64> {
    let mut at: Vec<f64> = hits.to_vec();
    for &(a, b) in spans {
        if ds.gate_opens || ds.remove_silence {
            at.push(a);
        }
        if ds.gate_closes || ds.remove_silence {
            at.push(b);
        }
    }
    at.sort_by(f64::total_cmp);
    let least = (ds.min_length_ms as f64 / 1000.0).max(0.001);
    let mut out: Vec<f64> = Vec::with_capacity(at.len());
    let mut last = item.position;
    for t in at {
        if t - last >= least && item.end() - t >= least {
            out.push(t);
            last = t;
        }
    }
    out
}

/// `item` split at `cuts`, with a fade at each new edge and, when `spans` is given, only the
/// pieces the gate is open in, trimmed to it.
fn pieces(item: &Item, cuts: &[f64], spans: Option<&[(f64, f64)]>, fade: f64) -> Vec<Item> {
    let mut out = vec![item.clone()];
    for &c in cuts {
        let Some(last) = out.pop() else { break };
        match last.split(c) {
            Some((mut l, mut r)) => {
                l.fade_out = fade.min(l.length / 2.0);
                r.fade_in = fade.min(r.length / 2.0);
                out.extend([l, r]);
            }
            None => out.push(last),
        }
    }
    if let Some(spans) = spans {
        out = out
            .into_iter()
            .filter_map(|p| {
                let inside: Vec<&(f64, f64)> = spans.iter().filter(|(a, b)| *a < p.end() && *b > p.position).collect();
                let (a, b) = (inside.first()?.0.max(p.position), inside.last()?.1.min(p.end()));
                let mut kept = if a > p.position || b < p.end() { p.cut(a, b).1? } else { p };
                kept.fade_in = kept.fade_in.max(fade.min(kept.length / 2.0));
                kept.fade_out = kept.fade_out.max(fade.min(kept.length / 2.0));
                Some(kept)
            })
            .collect();
    }
    for (k, p) in out.iter_mut().enumerate() {
        p.id = if k == 0 { item.id } else { ItemId(0) };
    }
    out
}

impl State {
    /// The detection settings this person keeps.
    pub fn transient_settings(&self) -> Detection {
        self.settings.transients
    }

    /// Use `t` for finding transients from now on.
    pub fn set_transient_settings(&mut self, t: Detection) {
        let t = t.clamped();
        if t != self.settings.transients {
            self.settings.transients = t;
            self.save_settings();
        }
    }

    /// Use `d` for dynamic split from now on.
    pub fn set_dynamic_split(&mut self, d: DynamicSplit) {
        let d = d.clamped();
        if d != self.settings.dynamic_split {
            self.settings.dynamic_split = d;
            self.save_settings();
        }
    }

    fn transient_key(&self, item: &Item, settings: Detection) -> Result<(Key, Arc<Clip>), String> {
        let path = item.source_key().ok_or("not an audio item")?.into_owned();
        let clip = self.media.get(&path).ok_or("its audio is still loading")?;
        let rate = clip.rate as f64;
        let (a, b) = source_span(item);
        let from = ((a - 0.05).max(0.0) * rate) as usize;
        let to = ((b * rate).ceil() as usize).min(clip.frames());
        let bpm = self.project.tempo.bpm_at(item.position);
        let mapping = (!self.project.tempo.changes.is_empty() || item.rate != 1.0 || !item.stretch.is_empty())
            .then_some((item.id, self.history.revision()));
        Ok((Key { path, from, to, mapping, channels: item.channels, settings: settings.clamped(), bpm: bpm.to_bits() }, clip))
    }

    /// Item `id`'s transients as the kept settings found them, if they have been.
    pub fn found_transients(&self, id: ItemId) -> Option<Arc<Found>> {
        let (t, k) = self.project.find_item(id)?;
        let item = self.project.track(t)?.items.get(k)?;
        self.transients.cached(&self.transient_key(item, self.settings.transients).ok()?.0)
    }

    /// The transients in item `id`, in seconds of its source, as `settings` say. They're found
    /// at once for a short item or when `wait` is set; for a long one they're found on a
    /// thread, this gives none meanwhile, and `then` runs once they're in.
    pub fn item_transients(&mut self, id: ItemId, settings: Detection, wait: bool, then: Then) -> Result<Option<Arc<Found>>, String> {
        let (t, k) = self.project.find_item(id).ok_or("no such item")?;
        let item = self.project.track(t).and_then(|tr| tr.items.get(k)).ok_or("no such item")?;
        let (key, clip) = self.transient_key(item, settings)?;
        if let Some(f) = self.transients.cached(&key) {
            return Ok(Some(f));
        }
        let spacing = || key.mapping.map(|_| Spacing::new(item, &self.project.tempo));
        let long = key.to.saturating_sub(key.from) as f64 / clip.rate as f64 > LONG_SECS;
        if let Some(r) = self.transients.running.iter_mut().find(|r| r.key == key) {
            if !wait {
                if !r.then.contains(&then) {
                    r.then.push(then);
                }
                return Ok(None);
            }
        } else if (long || matches!(then, Then::Tighten(_))) && !wait {
            let job = key.clone();
            let spacing = spacing();
            let rx = self.on_thread("transients", move || search(&clip, &job, spacing))?;
            self.transients.running.push(Running { key, rx, then: vec![then] });
            self.notice = Some("Finding transients…".into());
            return Ok(None);
        }
        let found = Arc::new(search(&clip, &key, spacing()));
        self.transients.keep(key, found.clone());
        Ok(Some(found))
    }

    /// Take in transients found on threads and carry on with what asked for them. Returns
    /// whether any came in.
    pub fn transients_poll(&mut self) -> bool {
        if self.transients.running.is_empty() {
            return false;
        }
        let mut next = Vec::new();
        let mut came = false;
        let running = std::mem::take(&mut self.transients.running);
        for r in running {
            match r.rx.try_recv() {
                Ok(found) => {
                    let found = Arc::new(found);
                    self.transients.keep(r.key, found.clone());
                    next.extend(r.then.into_iter().map(|then| (then, found.clone())));
                    came = true;
                }
                Err(TryRecvError::Empty) => self.transients.running.push(r),
                Err(TryRecvError::Disconnected) => came = true,
            }
        }
        if came && self.notice.as_deref() == Some("Finding transients…") {
            self.notice = None;
        }
        for (then, found) in next {
            match then {
                Then::Nothing => {}
                Then::Stretch(id) => {
                    if let Some((track, index)) = self.project.find_item(id) {
                        let _ = self.stretch_at_transients(ItemRef { track, index }, false);
                    }
                }
                Then::Tighten(req) => {
                    if let Err(e) = self.finish_tightening(req, &found) { self.notice = Some(e); }
                }
                Then::Tab(forward) => self.tab_transient(forward),
                Then::Split => self.run_dynamic_split(),
            }
        }
        came
    }

    /// The audio items transient commands act on: the picked ones, or those on the selected
    /// track.
    fn transient_items(&self) -> Vec<ItemId> {
        let picked: Vec<ItemId> = self.selected_items().into_iter().filter_map(|r| self.item(r)).filter(|i| i.audio_path().is_some()).map(|i| i.id).collect();
        if !picked.is_empty() {
            return picked;
        }
        self.selected.and_then(|t| self.project.track(t)).map_or_else(Vec::new, |t| t.items.iter().filter(|i| i.audio_path().is_some()).map(|i| i.id).collect())
    }

    /// Move the edit cursor to the next transient in the items, or the one before, as REAPER's
    /// Tab and Shift+Tab do.
    pub fn tab_transient(&mut self, forward: bool) {
        let ids = self.transient_items();
        if ids.is_empty() {
            self.notice = Some("Select an audio item to move through its transients".into());
            return;
        }
        let settings = self.settings.transients;
        let mut times = Vec::new();
        for id in ids {
            match self.item_transients(id, settings, false, Then::Tab(forward)) {
                Ok(Some(found)) => {
                    if let Some((t, k)) = self.project.find_item(id)
                        && let Some(item) = self.project.track(t).and_then(|tr| tr.items.get(k))
                    {
                        times.extend(timeline(item, &found.times));
                    }
                }
                Ok(None) => return,
                Err(_) => {}
            }
        }
        let at = self.cursor;
        let next = if forward { times.into_iter().filter(|&t| t > at + 1e-4).min_by(f64::total_cmp) } else { times.into_iter().filter(|&t| t < at - 1e-4).max_by(f64::total_cmp) };
        match next {
            Some(t) => self.seek(t),
            None => self.notice = Some(if forward { "No transient after the edit cursor" } else { "No transient before the edit cursor" }.into()),
        }
    }

    /// Where dynamic split would cut each picked audio item as `ds` says, with where its gate is
    /// open, and whether any item's transients are still being found on a thread.
    fn split_plan(&mut self, ds: &DynamicSplit, then: Then) -> Result<(Vec<Planned>, bool), String> {
        let ids: Vec<ItemId> = self.selected_items().into_iter().filter_map(|r| self.item(r)).filter(|i| i.audio_path().is_some()).map(|i| i.id).collect();
        if ids.is_empty() {
            return Err("Select audio items to split".into());
        }
        let settings = self.settings.transients;
        let mut out = Vec::with_capacity(ids.len());
        let mut waiting = false;
        for id in ids {
            let found = match ds.at_transients {
                true => match self.item_transients(id, settings, false, then)? {
                    Some(f) => Some(f),
                    None => {
                        waiting = true;
                        continue;
                    }
                },
                false => None,
            };
            let Some((track, index)) = self.project.find_item(id) else { continue };
            let r = ItemRef { track, index };
            let Some(item) = self.item(r) else { continue };
            let hits = found.as_deref().map_or_else(Vec::new, |f| timeline(item, &f.times));
            let spans = if ds.gated() { self.gate_spans(item, ds)? } else { Vec::new() };
            out.push(Planned { at: cuts(item, &hits, &spans, ds), spans, r });
        }
        Ok((out, waiting))
    }

    /// Split the picked audio items at their transients and where a gate opens and closes, or
    /// mark them there with stretch markers or transient guides, as REAPER's dynamic split does,
    /// and make a chromatic MIDI item of the slices, with a sampler playing them, when asked.
    /// Makes nothing while transients are still being found.
    pub fn dynamic_split(&mut self) -> Result<SplitDone, String> {
        let ds = self.settings.dynamic_split;
        if !ds.at_transients && !ds.gated() {
            return Err("Choose transients or the gate to split at".into());
        }
        let (plan, waiting) = self.split_plan(&ds, Then::Split)?;
        if waiting {
            return Ok(SplitDone::default());
        }
        let fade = ds.fade_ms as f64 / 1000.0;
        let mut edits = Vec::new();
        let mut slices = Vec::new();
        #[allow(clippy::type_complexity)]
        let mut by_track: Vec<(TrackId, Vec<(ItemId, Vec<Item>)>)> = Vec::new();
        let mut count = 0;
        for Planned { r, at, spans } in &plan {
            let Some(item) = self.item(*r) else { continue };
            let made = (ds.action == SplitAction::Split || ds.chromatic_midi).then(|| pieces(item, at, ds.remove_silence.then_some(spans.as_slice()), fade));
            if ds.chromatic_midi {
                slices.extend(made.iter().flatten().map(|p| self.slice(p)));
            }
            let before = count;
            count += at.len();
            match ds.action {
                SplitAction::StretchMarkers => {
                    let mut next = item.clone();
                    let had = next.stretch.len();
                    for &t in at {
                        next.add_stretch_marker(item.time_to_take(t));
                    }
                    if next.stretch.len() != had {
                        edits.extend(Edit::set_item(&self.project, r.track, r.index, next));
                    }
                }
                SplitAction::TransientGuides => {
                    let mut next = item.clone();
                    let k = next.active_take;
                    let Some(take) = next.takes.get_mut(k) else { continue };
                    let had = take.guides.clone();
                    take.guides.extend(at.iter().map(|&t| item.time_to_source(t)));
                    take.guides.sort_by(f64::total_cmp);
                    take.guides.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
                    if take.guides != had {
                        edits.extend(Edit::set_item(&self.project, r.track, r.index, next));
                    }
                }
                SplitAction::Split => match made {
                    Some(made) if !(made.len() == 1 && made[0] == *item) => match by_track.iter_mut().find(|(t, _)| *t == r.track) {
                        Some((_, v)) => v.push((item.id, made)),
                        None => by_track.push((r.track, vec![(item.id, made)])),
                    },
                    _ => count = before,
                },
            }
        }
        for (track, changed) in by_track {
            let Some(t) = self.project.track(track) else { continue };
            let mut items = Vec::with_capacity(t.items.len() + count);
            for i in &t.items {
                match changed.iter().find(|(id, _)| *id == i.id) {
                    Some((_, made)) => items.extend(made.iter().cloned()),
                    None => items.push(i.clone()),
                }
            }
            edits.push(Edit::SetItems { track, items });
        }
        let below = plan.iter().filter_map(|p| self.project.index_of(p.r.track)).max().map(|i| self.project.tracks[i].id);
        let mut done = SplitDone { cuts: count, ..SplitDone::default() };
        if let Some(below) = below.filter(|_| ds.chromatic_midi) {
            let (made, track, sampler) = self.slice_track(slices, below, ds.slice_sampler);
            edits.extend(made);
            (done.track, done.sampler) = (track, sampler);
        }
        if edits.is_empty() {
            return Err(match ds.action {
                SplitAction::Split => "Dynamic split found nothing to split at",
                SplitAction::StretchMarkers => "Dynamic split found nothing to mark",
                SplitAction::TransientGuides => "Dynamic split found no new transient guides",
            }
            .into());
        }
        let label = match ds.action {
            SplitAction::Split => "Dynamic split",
            SplitAction::StretchMarkers => "Dynamic split stretch markers",
            SplitAction::TransientGuides => "Dynamic split transient guides",
        };
        self.edit(label, Edit::Batch(edits));
        if ds.action == SplitAction::Split {
            self.item = None;
            self.picked_items.clear();
        }
        Ok(done)
    }

    /// Where piece `p` sits, what it plays and how loud its attack is, for a chromatic MIDI item
    /// and a sampler.
    fn slice(&self, p: &Item) -> Slice {
        let from = p.time_to_source(p.position);
        let to = p.time_to_source(p.end());
        let peak = p.source_key().and_then(|k| self.media.get(&k)).map_or(1.0, |c| {
            let rate = c.rate as f64;
            let lo = from.min(to).max(0.0);
            let b = (((lo + ATTACK).min(from.max(to)) * rate).ceil() as usize).min(c.frames());
            let a = ((lo * rate) as usize).min(b);
            c.analysis_samples(a..b, p.channels).iter().fold(0.0f32, |m, x| m.max(x.abs()))
        });
        Slice { position: p.position, length: p.length, path: p.audio_path().map(Path::to_path_buf), from, peak: peak * p.play_gain().abs() }
    }

    /// A new track below `below` with a MIDI item holding a note for each of `slices`, going up
    /// the chromatic scale as REAPER's "Create chromatic MIDI item from slices" does, and, when
    /// `sampler` is set and they all play one file, a Synthesiser slicing that file so each note
    /// plays its slice. Gives the edits, the new track and whether it got the sampler.
    fn slice_track(&mut self, mut slices: Vec<Slice>, below: TrackId, sampler: bool) -> (Vec<Edit>, Option<TrackId>, bool) {
        if slices.is_empty() {
            return (Vec::new(), None, false);
        }
        slices.sort_by(|a, b| a.position.total_cmp(&b.position));
        let n = slices.len();
        let root: u8 = if n <= 92 { 36 } else { 0 };
        let file = sampler.then(|| slices[0].path.clone()).flatten().filter(|p| slices.iter().all(|s| s.path.as_ref() == Some(p)));
        let secs = file.as_ref().and_then(|p| self.media.get(p)).map(|c| c.secs()).filter(|s| *s > 0.0);
        let mut order: Vec<usize> = (0..n).collect();
        if secs.is_some() {
            order.sort_by(|&a, &b| slices[a].from.total_cmp(&slices[b].from));
        }
        let mut keys = vec![0u8; n];
        for (rank, &k) in order.iter().enumerate() {
            keys[k] = (root as usize + rank).min(127) as u8;
        }
        let start = slices[0].position;
        let end = slices.iter().map(|s| s.position + s.length).fold(start, f64::max);
        let mut item = Item::midi(start, end - start, Vec::new());
        let notes: Vec<daw_core::Note> = {
            let clock = item.note_clock(&self.project.tempo);
            slices
                .iter()
                .zip(&keys)
                .map(|(s, &pitch)| {
                    let a = clock.qn(s.position);
                    daw_core::Note { start: a, length: (clock.qn(s.position + s.length) - a).max(1e-3), pitch, velocity: velocity(s.peak), id: 0, muted: false, channel: 0 }
                })
                .collect()
        };
        if let Some(take) = item.takes.first_mut() {
            take.name = "Slices".into();
            if let daw_core::Source::Midi { notes: n, .. } = &mut take.source {
                *n = notes;
            }
        }
        let mut track = self.fresh_track(0);
        track.name = "Slices".into();
        track.parent = self.project.track(below).and_then(|t| t.parent);
        let with_sampler = match (file, secs) {
            (Some(path), Some(secs)) => {
                let starts = order.iter().map(|&k| (slices[k].from / secs).clamp(0.0, 1.0) as f32).collect();
                track.fx.push(daw_core::FxSlot::instrument(daw_core::instrument::Instrument::Synthesiser(Box::new(slice_synth(path, starts, root)))));
                true
            }
            _ => false,
        };
        let index = self.project.index_of(below).map_or(self.project.tracks.len(), |i| i + 1);
        let id = track.id;
        (vec![Edit::InsertTrack { index, track: Box::new(track) }, Edit::InsertItem { track: id, index: 0, item: Box::new(item) }], Some(id), with_sampler)
    }

    /// Where dynamic split would cut the picked items as the dialog is now set, worked out again
    /// only when the settings, the project or the picked items change.
    pub fn split_preview_tick(&mut self) -> bool {
        if !self.split_dialog {
            return std::mem::take(&mut self.split_preview).is_some();
        }
        let key = (self.settings.dynamic_split, self.settings.transients, self.history.revision(), self.transients.generation, self.selected_items());
        if self.split_preview.as_ref().is_some_and(|p| p.key == key) {
            return false;
        }
        let ds = self.settings.dynamic_split;
        let (plan, waiting) = if ds.at_transients || ds.gated() { self.split_plan(&ds, Then::Nothing).unwrap_or_default() } else { Default::default() };
        let items = plan.into_iter().filter_map(|p| Some((self.item(p.r)?.id, p.at, if ds.remove_silence { p.spans } else { Vec::new() }))).collect();
        let _ = waiting;
        self.split_preview = Some(SplitPreview { key, items });
        true
    }

    /// The cuts dynamic split would make in item `id` and where its gate is open, while the
    /// dialog is open.
    #[allow(clippy::type_complexity)]
    pub fn split_preview(&self, id: ItemId) -> Option<(&[f64], &[(f64, f64)])> {
        self.split_preview.as_ref()?.items.iter().find(|(i, _, _)| *i == id).map(|(_, at, spans)| (at.as_slice(), spans.as_slice()))
    }

    /// Mark item `r` with a transient guide at each of its transients, as REAPER's "Calculate
    /// transient guides" does, or clear them.
    pub fn transient_guides(&mut self, r: ItemRef, add: bool) -> Result<(), String> {
        let id = self.item(r).ok_or("no item there")?.id;
        let times = match add {
            true => match self.item_transients(id, self.settings.transients, true, Then::Nothing)? {
                Some(f) => f.times.clone(),
                None => return Ok(()),
            },
            false => Vec::new(),
        };
        let Some(item) = self.item(r) else { return Ok(()) };
        let (a, b) = source_span(item);
        let lo = times.partition_point(|&t| t <= a);
        let hi = times.partition_point(|&t| t < b);
        let guides = times[lo..hi].to_vec();
        if add && guides.is_empty() {
            return Err("No transients found in this item".into());
        }
        self.change_item(if add { "Calculate transient guides" } else { "Clear transient guides" }, r, |i| {
            if let Some(t) = i.takes.get_mut(i.active_take) {
                t.guides = guides;
            }
        });
        Ok(())
    }

    /// Where the gate is open over `item`, on the timeline.
    fn gate_spans(&self, item: &Item, ds: &DynamicSplit) -> Result<Vec<(f64, f64)>, String> {
        let path = item.source_key().ok_or("not an audio item")?;
        let clip = self.media.get(&path).ok_or("its audio is still loading")?;
        let rate = clip.rate as f64;
        let (a, b) = source_span(item);
        let from = (a.max(0.0) * rate) as usize;
        let x = clip.analysis_samples(from..((b * rate).ceil() as usize).min(clip.frames()), item.channels);
        let ms = |v: f32| v / 1000.0;
        let spans = daw_dsp::onset::gate(&x, rate as f32, ds.gate_threshold_db, ds.hysteresis_db, ms(ds.min_silence_ms), ms(ds.pre_open_ms), ms(ds.extend_ms));
        let w = daw_core::Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch);
        let start = from as f64 / rate;
        let place = |s: f64| item.take_to_time(w.pos_at(s + start)).clamp(item.position, item.end());
        Ok(spans.into_iter().map(|(s, e)| (place(s), place(e))).filter(|(s, e)| e > s).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_uses_only_the_channels_played_by_the_take() {
        use daw_core::ChannelMode;
        let clip = Arc::new(Clip::from_planes("di.wav", 48000, [vec![1.0, 0.0], vec![0.0, 1.0]]));
        assert_eq!(clip.analysis_samples(0..2, ChannelMode::Left), [1.0, 0.0]);
        assert_eq!(clip.analysis_samples(0..2, ChannelMode::Right), [0.0, 1.0]);
        assert_eq!(clip.mono(0..2), [0.5, 0.5]);
    }

    #[test]
    fn cuts_keep_the_least_length_from_each_other_and_the_ends() {
        let item = Item::audio("a.wav", 1.0, 2.0);
        let ds = DynamicSplit { min_length_ms: 100.0, ..DynamicSplit::default() };
        assert_eq!(cuts(&item, &[1.05, 1.5, 1.55, 2.0, 2.95], &[], &ds), [1.5, 2.0]);
    }

    #[test]
    fn removing_silence_keeps_only_the_open_gate_and_fades_each_piece() {
        let mut item = Item::audio("a.wav", 0.0, 4.0);
        item.id = ItemId(7);
        let spans = [(0.5, 1.5), (2.0, 3.0)];
        let ds = DynamicSplit { remove_silence: true, ..DynamicSplit::default() };
        let at = cuts(&item, &[], &spans, &ds);
        let made = pieces(&item, &at, Some(&spans), 0.01);
        assert_eq!(made.iter().map(|p| (p.position, p.end())).collect::<Vec<_>>(), [(0.5, 1.5), (2.0, 3.0)]);
        assert_eq!(made[0].id, ItemId(7));
        assert_eq!(made[1].id, ItemId(0));
        assert!(made.iter().all(|p| p.fade_in > 0.0 && p.fade_out > 0.0));
        assert!((made[1].offset - 2.0).abs() < 1e-9, "a trimmed piece plays the source from where it starts");
    }
}
