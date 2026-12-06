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
use std::path::PathBuf;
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

/// What a search started on a thread goes on to do once it's done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Nothing,
    Stretch(ItemId),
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
    }

    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }
}

fn params(key: &Key) -> Params {
    let s = key.settings;
    Params { material: s.material, sensitivity: s.sensitivity / 100.0, threshold_db: s.threshold_db, zero_crossings: s.zero_crossings, bpm: f64::from_bits(key.bpm) }
}

fn search(clip: &Arc<Clip>, key: &Key) -> Found {
    let x = clip.mono(key.from..key.to);
    let rate = clip.rate as f64;
    let o = daw_dsp::onset::detect(&x, rate as f32, &params(key));
    let from = key.from as f64 / rate;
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
        Ok((Key { path, from, to, settings: settings.clamped(), bpm: bpm.to_bits() }, clip))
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
        let long = key.to.saturating_sub(key.from) as f64 / clip.rate as f64 > LONG_SECS;
        if let Some(r) = self.transients.running.iter_mut().find(|r| r.key == key) {
            if !wait {
                if !r.then.contains(&then) {
                    r.then.push(then);
                }
                return Ok(None);
            }
        } else if long && !wait {
            let job = key.clone();
            let rx = self.on_thread("transients", move || search(&clip, &job))?;
            self.transients.running.push(Running { key, rx, then: vec![then] });
            self.notice = Some("Finding transients…".into());
            return Ok(None);
        }
        let found = Arc::new(search(&clip, &key));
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
                    self.transients.keep(r.key, Arc::new(found));
                    next.extend(r.then);
                    came = true;
                }
                Err(TryRecvError::Empty) => self.transients.running.push(r),
                Err(TryRecvError::Disconnected) => came = true,
            }
        }
        if came && self.notice.as_deref() == Some("Finding transients…") {
            self.notice = None;
        }
        for then in next {
            match then {
                Then::Nothing => {}
                Then::Stretch(id) => {
                    if let Some((track, index)) = self.project.find_item(id) {
                        let _ = self.stretch_at_transients(ItemRef { track, index }, false);
                    }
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

    /// Split the picked audio items, or pin them with stretch markers, at their transients and
    /// where a gate opens and closes, as REAPER's dynamic split does. Returns how many cuts it
    /// made, or none while transients are still being found.
    pub fn dynamic_split(&mut self) -> Result<usize, String> {
        let ds = self.settings.dynamic_split;
        if !ds.at_transients && !ds.gated() {
            return Err("Choose transients or the gate to split at".into());
        }
        let ids: Vec<ItemId> = self.selected_items().into_iter().filter_map(|r| self.item(r)).filter(|i| i.audio_path().is_some()).map(|i| i.id).collect();
        if ids.is_empty() {
            return Err("Select audio items to split".into());
        }
        let settings = self.settings.transients;
        let mut found = Vec::with_capacity(ids.len());
        for &id in &ids {
            if ds.at_transients {
                match self.item_transients(id, settings, false, Then::Split)? {
                    Some(f) => found.push(Some(f)),
                    None => return Ok(0),
                }
            } else {
                found.push(None);
            }
        }
        let mut by_track: Vec<(TrackId, Vec<(ItemId, Vec<Item>)>)> = Vec::new();
        let mut stretched: Vec<(ItemRef, Vec<f64>)> = Vec::new();
        let mut count = 0;
        let fade = ds.fade_ms as f64 / 1000.0;
        for (id, found) in ids.into_iter().zip(found) {
            let Some((track, index)) = self.project.find_item(id) else { continue };
            let Some(item) = self.item(ItemRef { track, index }) else { continue };
            let hits = found.as_deref().map_or_else(Vec::new, |f| timeline(item, &f.times));
            let spans = if ds.gated() { self.gate_spans(item, &ds)? } else { Vec::new() };
            let at = cuts(item, &hits, &spans, &ds);
            match ds.action {
                SplitAction::StretchMarkers => {
                    count += at.len();
                    stretched.push((ItemRef { track, index }, at.iter().map(|&t| item.time_to_take(t)).collect()));
                }
                SplitAction::Split => {
                    let made = pieces(item, &at, ds.remove_silence.then_some(spans.as_slice()), fade);
                    if made.len() == 1 && made[0] == *item {
                        continue;
                    }
                    count += at.len();
                    match by_track.iter_mut().find(|(t, _)| *t == track) {
                        Some((_, v)) => v.push((id, made)),
                        None => by_track.push((track, vec![(id, made)])),
                    }
                }
            }
        }
        if ds.action == SplitAction::StretchMarkers {
            let edits: Vec<Edit> = stretched
                .into_iter()
                .filter_map(|(r, at)| {
                    let mut item = self.item(r)?.clone();
                    let before = item.stretch.len();
                    for p in at {
                        item.add_stretch_marker(p);
                    }
                    (item.stretch.len() != before).then(|| Edit::set_item(&self.project, r.track, r.index, item)).flatten()
                })
                .collect();
            if edits.is_empty() {
                return Err("Dynamic split found nothing to mark".into());
            }
            self.edit("Dynamic split stretch markers", Edit::Batch(edits));
            return Ok(count);
        }
        if by_track.is_empty() {
            return Err("Dynamic split found nothing to split at".into());
        }
        let mut edits = Vec::with_capacity(by_track.len());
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
        self.edit("Dynamic split", Edit::Batch(edits));
        self.item = None;
        self.picked_items.clear();
        Ok(count)
    }

    /// Where the gate is open over `item`, on the timeline.
    fn gate_spans(&self, item: &Item, ds: &DynamicSplit) -> Result<Vec<(f64, f64)>, String> {
        let path = item.source_key().ok_or("not an audio item")?;
        let clip = self.media.get(&path).ok_or("its audio is still loading")?;
        let rate = clip.rate as f64;
        let (a, b) = source_span(item);
        let from = (a.max(0.0) * rate) as usize;
        let x = clip.mono(from..((b * rate).ceil() as usize).min(clip.frames()));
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
