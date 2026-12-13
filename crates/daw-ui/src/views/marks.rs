//! Markers, regions and tempo markers in the ruler, with REAPER's mouse modifiers: a click
//! selects (Shift adds, Ctrl toggles, Alt deletes), a double click sets the loop to a region
//! or edits a marker, and a drag moves (Shift ignoring snap, Ctrl copies). A region drags its
//! contents with it, and a tempo marker drag can instead change the tempo before it.

use crate::app::State;
use crate::kit::Gesture;
use crate::mouse::{self, Act};
use crate::views::curve::LaneId;
use daw_core::project::Region;
use daw_core::{Edit, Marker, Point};
use rune_ui::{Drag, Phase, Tx};

/// A marker, region or tempo marker, by its place in the project's list. A tempo marker is a
/// tempo point after the first, or a time signature change with no tempo point of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Marker(usize),
    Region(usize),
    Tempo(usize),
    Signature(usize),
}

/// A marker, region or tempo marker held by the pointer.
#[derive(Clone, Debug)]
pub struct MarkDrag {
    pub mark: Mark,
    /// The region edge held: its end when true.
    pub edge: Option<bool>,
    pub act: Act,
    /// Whether it has moved far enough to count as a drag.
    pub moved: bool,
    markers: Vec<Marker>,
    regions: Vec<Region>,
    tempo: daw_core::Tempo,
    /// The markers or regions moving with the one held.
    group: Vec<usize>,
}

impl MarkDrag {
    /// How many marker lanes the markers held a drag that moves them between lanes, once it
    /// has moved.
    pub fn lanes_held(&self) -> Option<usize> {
        (self.moved && matches!(self.mark, Mark::Marker(_)) && !self.act.keeps_lane()).then(|| self.markers.iter().map(|m| m.lane as usize + 1).max().unwrap_or(1))
    }
}

/// How far a drag must go before it moves anything, in points.
const SLOP: f32 = 3.0;

impl State {
    /// Whether `m` is among the picked markers and regions.
    pub fn mark_picked(&self, m: Mark) -> bool {
        self.marks_picked.contains(&m)
    }

    /// Pick `m` as a click on it with `act` does.
    fn pick_mark(&mut self, m: Mark, act: Act) {
        match act {
            Act::Pick => self.marks_picked = vec![m],
            Act::PickAdd if !self.marks_picked.contains(&m) => self.marks_picked.push(m),
            Act::PickToggle => match self.marks_picked.iter().position(|&x| x == m) {
                Some(k) => {
                    self.marks_picked.remove(k);
                }
                None => self.marks_picked.push(m),
            },
            _ => {}
        }
    }

    /// Remove the picked markers and regions, as one step. Returns whether there were any.
    pub fn delete_picked_marks(&mut self) -> bool {
        if self.marks_picked.is_empty() {
            return false;
        }
        let picked = std::mem::take(&mut self.marks_picked);
        let markers: Vec<Marker> = self.project.markers.iter().enumerate().filter(|(i, _)| !picked.contains(&Mark::Marker(*i))).map(|(_, m)| m.clone()).collect();
        let regions: Vec<Region> = self.project.regions.iter().enumerate().filter(|(i, _)| !picked.contains(&Mark::Region(*i))).map(|(_, r)| r.clone()).collect();
        self.edit("Remove markers and regions", Edit::Batch(vec![Edit::SetMarkers { markers }, Edit::SetRegions { regions }]));
        true
    }

    /// Remove `m`, or every picked marker and region when it is one of several picked.
    pub fn remove_mark(&mut self, m: Mark) {
        if self.marks_picked.contains(&m) && self.marks_picked.len() > 1 {
            self.delete_picked_marks();
            return;
        }
        self.marks_picked.retain(|&x| x != m);
        match m {
            Mark::Marker(i) => self.delete_marker(i),
            Mark::Region(i) => self.remove_region(i),
            Mark::Tempo(i) => self.remove_tempo_point(i),
            Mark::Signature(i) => {
                let Some(at) = self.project.tempo.signatures.get(i).map(|g| g.at) else { return };
                self.set_signature(at, None);
            }
        }
        self.marks_picked.clear();
    }

    fn remove_tempo_point(&mut self, i: usize) {
        let mut pts: Vec<Point> = self.project.tempo.points().collect();
        if i == 0 || i >= pts.len() {
            return;
        }
        pts.remove(i);
        self.lane_set(LaneId::Tempo, pts, Gesture::Step);
    }

    /// Seek the playback alone, leaving the edit cursor, as REAPER's Alt click in the ruler.
    pub fn seek_playback(&mut self, secs: f64) {
        if !self.playing {
            return;
        }
        if let Some(e) = self.engine.as_mut() {
            e.seek(secs.max(0.0));
        }
        self.lives.place_playhead(&self.project, self.clock_shown(), secs.max(0.0), self.bars);
    }

    /// The span a double click at `secs` in the ruler means: the last region holding it.
    pub fn region_at(&self, secs: f64) -> Option<(f64, f64)> {
        self.project.regions.iter().rev().find(|g| (g.start..=g.end).contains(&secs)).map(|g| (g.start, g.end))
    }

    /// The span from marker `i` to the next one, or to the end of the project.
    fn marker_span(&self, i: usize) -> Option<(f64, f64)> {
        let at = self.project.markers.get(i)?.position;
        let end = self.project.markers.get(i + 1).map(|m| m.position).unwrap_or_else(|| self.project.end().max(at + 1.0));
        Some((at, end))
    }

    /// Ask for a marker or region's new name, or a tempo marker's tempo and time signature.
    pub fn edit_mark(&mut self, m: Mark, tx: Option<&mut Tx>) {
        use super::midi_extras::AskFor;
        match m {
            Mark::Marker(i) => {
                let Some(name) = self.project.markers.get(i).map(|m| m.name.clone()) else { return };
                self.ask(&format!("Marker {}", i + 1), &name, AskFor::Marker(i), tx);
            }
            Mark::Region(i) => {
                let Some(name) = self.project.regions.get(i).map(|g| g.name.clone()) else { return };
                self.ask("Region name", &name, AskFor::Region(i), tx);
            }
            Mark::Tempo(_) | Mark::Signature(_) => {
                let Some(qn) = self.mark_qn(m) else { return };
                let t = &self.project.tempo;
                let bar = t.bar_at_qn(qn);
                let (num, den) = t.signature(bar.floor());
                let bpm = t.bpm_at(t.secs_at(qn));
                let shape = t.points().find(|p| (p.at - qn).abs() < 1e-9).map(|p| p.shape);
                let gradual = if shape.is_some_and(|s| s != daw_core::Shape::Square) { " gradual" } else { "" };
                let pattern = marker_pattern(t, qn).map(|p| format!(" {}", p.as_str())).unwrap_or_default();
                self.ask("Tempo, time signature and metronome pattern (as 120 4/4 ABBB, A to D and . for a rest; add \"gradual\" to ramp)", &format!("{} {num}/{den}{pattern}{gradual}", trim(bpm)), AskFor::Tempo(qn), tx);
            }
        }
    }

    /// Where tempo marker `m` sits, in quarter notes.
    fn mark_qn(&self, m: Mark) -> Option<f64> {
        let t = &self.project.tempo;
        match m {
            Mark::Tempo(i) => t.points().nth(i).map(|p| p.at),
            Mark::Signature(i) => t.signatures.get(i).map(|g| g.at),
            _ => None,
        }
    }

    /// Rename marker `i`.
    pub fn rename_marker(&mut self, i: usize, name: &str) {
        let mut markers = self.project.markers.clone();
        let Some(m) = markers.get_mut(i).filter(|m| m.name != name) else { return };
        m.name = name.to_string();
        self.edit("Rename marker", Edit::SetMarkers { markers });
    }

    /// Rename region `i`.
    pub fn rename_region(&mut self, i: usize, name: &str) {
        let mut regions = self.project.regions.clone();
        let Some(g) = regions.get_mut(i).filter(|g| g.name != name) else { return };
        g.name = name.to_string();
        self.edit("Rename region", Edit::SetRegions { regions });
    }

    /// Set the tempo marker at `qn` from text such as "140 3/4 ABC gradual": its tempo, the time
    /// signature from its bar, the metronome pattern from there on (as REAPER's tempo marker
    /// dialog sets one with its time signature: given a signature and no pattern, it has none),
    /// and whether the tempo ramps to the next marker.
    pub fn set_tempo_marker(&mut self, qn: f64, text: &str) {
        let mut t = self.project.tempo.clone();
        let mut pts: Vec<Point> = t.points().collect();
        let mut changed = false;
        let (mut signed, mut pattern) = (false, None);
        let gradual = text.split_whitespace().any(|w| w.eq_ignore_ascii_case("gradual"));
        for word in text.split_whitespace() {
            if let Some((Ok(num), Ok(den))) = word.split_once('/').map(|(n, d)| (n.parse::<u32>(), d.parse::<u32>())) {
                if num > 0 && den > 0 {
                    t.set_signature(qn, Some((num, den)));
                    (changed, signed) = (true, true);
                }
            } else if word.bytes().all(|c| matches!(c, b'A'..=b'D' | b'.')) {
                pattern = Some(daw_core::click::ClickPattern::new(word));
                changed = true;
            } else if let Ok(bpm) = word.parse::<f64>() {
                let shape = if gradual { daw_core::Shape::Linear } else { daw_core::Shape::Square };
                match pts.iter_mut().find(|p| (p.at - qn).abs() < 1e-9) {
                    Some(p) => {
                        p.value = bpm;
                        p.shape = shape;
                    }
                    None => {
                        let k = pts.partition_point(|p| p.at < qn);
                        pts.insert(k, Point { at: qn, value: bpm, shape, tension: 0.0 });
                    }
                }
                changed = true;
            }
        }
        if !changed {
            return;
        }
        if signed || pattern.is_some() {
            set_marker_pattern(&mut t, qn, pattern);
        }
        t.set_points(pts);
        let edit = self.tempo_edit(t, &self.project.tempo);
        self.edit("Edit tempo marker", edit);
    }

    /// What a double click with `act` on `m` does.
    fn double_mark(&mut self, m: Mark, act: Act, tx: &mut Tx) {
        let span = match m {
            Mark::Region(i) => self.project.regions.get(i).map(|g| (g.start, g.end)),
            Mark::Marker(i) => self.marker_span(i),
            _ => None,
        };
        match (act, m) {
            (Act::LoopOrEdit, Mark::Region(_)) | (Act::LoopRegion, _) => {
                if let Some(span) = span {
                    self.set_loop(Some(span));
                }
            }
            (Act::LoopOrEdit | Act::EditMark, _) => self.edit_mark(m, Some(tx)),
            _ => {}
        }
    }

    /// What a click with `act` on `m` does. A marker click also takes the edit cursor there,
    /// as REAPER's does.
    fn click_mark(&mut self, m: Mark, act: Act) {
        match act {
            Act::Delete => self.remove_mark(m),
            Act::None => {}
            act => {
                self.pick_mark(m, act);
                if let (Mark::Marker(i), Act::Pick) = (m, act) {
                    self.goto_marker(i);
                }
            }
        }
    }

    /// The edit a drag of `dx` points across and `dy` down makes.
    fn mark_drag_edit(&self, md: &MarkDrag, dx: f32, dy: f32) -> Option<(&'static str, Edit)> {
        let t = &md.tempo;
        let bars = (dx / self.lives.lane_width.get().max(1.0) * self.bars) as f64;
        let to = |secs: f64| {
            let at = t.bar_start(t.to_bars(secs) + bars);
            if md.act.free() { at.max(0.0) } else { super::arrange::snap(self, at) }
        };
        match md.mark {
            Mark::Marker(i) => {
                let from = md.markers.get(i)?.position;
                let by = if md.act.lanes_only() { 0.0 } else { to(from) - from };
                let lanes = if md.act.keeps_lane() { 0 } else { (dy / super::arrange::RULER_LANE).round() as i32 };
                let low = md.group.iter().map(|&k| md.markers[k].lane as i32).min().unwrap_or(0);
                let high = md.group.iter().map(|&k| md.markers[k].lane as i32).max().unwrap_or(0);
                let lanes = lanes.clamp(-low, (super::arrange::MARKER_LANES as i32 - 1 - high).max(0));
                let mut markers = md.markers.clone();
                for &k in &md.group {
                    let m = &md.markers[k];
                    let moved = Marker { position: (m.position + by).max(0.0), lane: (m.lane as i32 + lanes) as u16, ..m.clone() };
                    if md.act.copies() { markers.push(moved) } else { markers[k] = moved }
                }
                Some((if md.act.copies() { "Copy marker" } else { "Move marker" }, Edit::SetMarkers { markers }))
            }
            Mark::Region(i) => {
                let g = md.regions.get(i)?;
                let mut regions = md.regions.clone();
                match md.edge {
                    Some(end) => {
                        let min = 1e-3;
                        if end {
                            regions[i].end = to(g.end).max(g.start + min);
                        } else {
                            regions[i].start = to(g.start).min(g.end - min);
                        }
                        Some(("Move region edge", Edit::SetRegions { regions }))
                    }
                    None => {
                        let by = (to(g.start) - g.start).max(-md.group.iter().map(|&k| md.regions[k].start).fold(f64::MAX, f64::min));
                        for &k in &md.group {
                            let r = &md.regions[k];
                            let moved = Region { start: r.start + by, end: r.end + by, ..r.clone() };
                            if md.act.copies() { regions.push(moved) } else { regions[k] = moved }
                        }
                        Some((if md.act.copies() { "Copy region" } else { "Move region" }, Edit::SetRegions { regions }))
                    }
                }
            }
            Mark::Tempo(i) => {
                let pts: Vec<Point> = t.points().collect();
                let p = *pts.get(i)?;
                let target = to(t.secs_at(p.at));
                let next = tempo_dragged(t, &pts, i, target, md.act)?;
                let mut n = t.clone();
                n.set_points(next);
                Some(("Move tempo marker", self.tempo_edit(n, t)))
            }
            Mark::Signature(i) => {
                let g = *t.signatures.get(i)?;
                let bar = t.to_bars(to(t.secs_at(g.at))).round().max(1.0);
                let mut n = t.clone();
                n.set_signature(g.at, None);
                let at = n.qn_at_bar(bar);
                n.set_signature(at, Some((g.num, g.den)));
                Some(("Move time signature", self.tempo_edit(n, t)))
            }
        }
    }

    /// Move the contents of the regions a drag moved by `by` seconds, copying them with the
    /// region when it copies, as one step with the regions' own edit.
    fn region_contents(&mut self, md: &MarkDrag, regions_edit: Edit, label: &str) {
        let Mark::Region(i) = md.mark else { return };
        let (Some(was), Some(now)) = (md.regions.get(i), regions_of(&regions_edit).and_then(|r| r.get(if md.act.copies() { md.regions.len() } else { i }))) else { return };
        let by = now.start - was.start;
        let rows = crate::views::shown(&self.project);
        let areas: Vec<daw_core::razor::Area> = md.group.iter().flat_map(|&k| rows.iter().map(move |&t| daw_core::razor::Area::new(t, md.regions[k].start, md.regions[k].end))).collect();
        let mut edits = vec![regions_edit];
        if by.abs() > 1e-9
            && let Some((e, _)) = daw_core::razor::shift(&self.project, &areas, by, 0, &rows, md.act.copies())
        {
            edits.insert(0, e);
        }
        self.edit(label, Edit::Batch(edits));
    }
}

fn regions_of(e: &Edit) -> Option<&[Region]> {
    match e {
        Edit::SetRegions { regions } => Some(regions),
        _ => None,
    }
}

/// A tempo as text without needless decimals.
pub(super) fn trim(bpm: f64) -> String {
    let s = format!("{bpm:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The metronome pattern a tempo marker at `qn` sets: its time signature change's, or the
/// project's at the start.
fn marker_pattern(t: &daw_core::Tempo, qn: f64) -> Option<daw_core::click::ClickPattern> {
    if qn <= 1e-9 {
        return t.pattern;
    }
    t.signatures.iter().find(|s| (s.at - qn).abs() <= 1e-9).and_then(|s| s.pattern)
}

/// Give the tempo marker at `qn` the metronome pattern `pattern`, or none, making its bar's
/// signature a change of its own when it wasn't one.
fn set_marker_pattern(t: &mut daw_core::Tempo, qn: f64, pattern: Option<daw_core::click::ClickPattern>) {
    if qn <= 1e-9 {
        t.pattern = pattern;
        return;
    }
    if !t.signatures.iter().any(|s| (s.at - qn).abs() <= 1e-9) {
        let sig = t.signature(t.bar_at_qn(qn).floor());
        t.set_signature(qn, Some(sig));
    }
    if let Some(s) = t.signatures.iter_mut().find(|s| (s.at - qn).abs() <= 1e-9) {
        s.pattern = pattern;
    }
}

/// The tempo points with point `i` dragged to land at `target` seconds: moved there keeping
/// every tempo, or kept at its beat with the tempo before it changed to land it there, and
/// with [`Act::TempoBoth`] its own tempo changed too so the marker after it keeps its time.
pub fn tempo_dragged(t: &daw_core::Tempo, pts: &[Point], i: usize, target: f64, act: Act) -> Option<Vec<Point>> {
    if i == 0 || i >= pts.len() {
        return None;
    }
    let mut out = pts.to_vec();
    let gap = 1.0 / 64.0;
    match act {
        Act::Move | Act::MoveFree => {
            let lo = pts[i - 1].at + gap;
            let hi = pts.get(i + 1).map_or(f64::MAX, |n| n.at - gap);
            out[i].at = t.qn_at(target).clamp(lo, hi.max(lo));
        }
        Act::TempoPrev | Act::TempoBoth => {
            let with = |pts: &[Point], k: usize, v: f64, qn: f64| {
                let mut p = pts.to_vec();
                p[k].value = v;
                let mut n = t.clone();
                n.set_points(p);
                n.secs_at(qn)
            };
            out[i - 1].value = solve(|v| with(&out, i - 1, v, pts[i].at), target.max(t.secs_at(pts[i - 1].at) + 1e-3))?;
            if act == Act::TempoBoth
                && let Some(next) = pts.get(i + 1)
            {
                let keep = t.secs_at(next.at);
                out[i].value = solve(|v| with(&out, i, v, next.at), keep)?;
            }
        }
        _ => return None,
    }
    Some(out)
}

/// The tempo at which `secs_of(bpm)`, falling as the tempo rises, reaches `want`.
fn solve(secs_of: impl Fn(f64) -> f64, want: f64) -> Option<f64> {
    let (mut lo, mut hi) = (daw_core::tempo::MIN_BPM, daw_core::tempo::MAX_BPM);
    if want > secs_of(lo) || want < secs_of(hi) {
        return None;
    }
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if secs_of(mid) > want { lo = mid } else { hi = mid }
    }
    Some((lo + hi) / 2.0)
}

/// A press or drag on a marker, region (or one of its edges, `edge`) or tempo marker.
pub fn drag(s: &mut State, mark: Mark, edge: Option<bool>, d: &mut Drag, tx: &mut Tx) {
    let place = match (mark, edge) {
        (Mark::Marker(_), _) => "marker",
        (Mark::Region(_), Some(_)) => "region-edge",
        (Mark::Region(_), None) => "region",
        (Mark::Tempo(_) | Mark::Signature(_), _) => "tempo",
    };
    match d.phase {
        Phase::Down => {
            s.mark_drag = None;
            if crate::kit::double(d.clicks) {
                match mark {
                    Mark::Tempo(_) | Mark::Signature(_) => s.edit_mark(mark, Some(tx)),
                    _ => {
                        let act = mouse::act_for(&s.settings, "mark-double", tx.mods());
                        s.double_mark(mark, act, tx);
                    }
                }
                return;
            }
            let act = mouse::act_for(&s.settings, place, tx.mods());
            let picked = |k: fn(usize) -> Mark, n: usize| -> Vec<usize> { (0..n).filter(|&j| s.marks_picked.contains(&k(j))).collect() };
            let group = match mark {
                Mark::Marker(_) if s.mark_picked(mark) => picked(Mark::Marker, s.project.markers.len()),
                Mark::Region(_) if s.mark_picked(mark) && edge.is_none() => picked(Mark::Region, s.project.regions.len()),
                Mark::Marker(i) | Mark::Region(i) => vec![i],
                _ => Vec::new(),
            };
            s.mark_drag = Some(MarkDrag { mark, edge, act, moved: false, markers: s.project.markers.clone(), regions: s.project.regions.clone(), tempo: s.project.tempo.clone(), group });
        }
        Phase::Move => {
            let Some(mut md) = s.mark_drag.take() else { return };
            let lanes = matches!(mark, Mark::Marker(_)) && !md.act.keeps_lane();
            if md.act == Act::None || (!md.moved && d.dx.abs() <= SLOP && !(lanes && d.dy.abs() > SLOP)) {
                s.mark_drag = Some(md);
                return;
            }
            let first = !md.moved;
            md.moved = true;
            if let Some((label, edit)) = s.mark_drag_edit(&md, d.dx, d.dy) {
                s.gesture(label, edit, if first { Gesture::Begin } else { Gesture::Update });
            }
            s.mark_drag = Some(md);
        }
        Phase::Up => {
            let Some(md) = s.mark_drag.take() else { return };
            if !md.moved {
                if !d.cancelled() {
                    match mark {
                        Mark::Tempo(_) | Mark::Signature(_) => {
                            if let Some(qn) = s.mark_qn(mark) {
                                let at = s.project.tempo.secs_at(qn);
                                s.seek(at);
                            }
                        }
                        _ => {
                            let act = mouse::act_for(&s.settings, "mark-click", tx.mods());
                            s.click_mark(mark, act);
                        }
                    }
                }
                return;
            }
            if d.cancelled() {
                s.gesture("", Edit::Batch(Vec::new()), Gesture::Cancel);
                return;
            }
            let Some((label, edit)) = s.mark_drag_edit(&md, d.dx, d.dy) else {
                s.gesture("", Edit::Batch(Vec::new()), Gesture::Cancel);
                return;
            };
            if matches!(md.act, Act::MoveContents | Act::MoveContentsFree | Act::CopyContents | Act::CopyContentsFree) && md.edge.is_none() {
                s.gesture("", Edit::Batch(Vec::new()), Gesture::Cancel);
                s.region_contents(&md, edit, if md.act.copies() { "Copy region and contents" } else { "Move region and contents" });
            } else {
                s.gesture(label, edit, Gesture::Commit);
            }
            if matches!(mark, Mark::Marker(_) | Mark::Region(_)) {
                s.marks_picked.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, double_with, drag_with, mods, rect, window};
    use daw_core::Item;

    fn none() -> rune_ui::Mods {
        rune_ui::Mods::default()
    }

    /// A window on a track with an item from 2 to 3 seconds, markers at 1, 3 and 5 seconds and
    /// a region from 2 to 4, eight bars across without snapping.
    fn setup() -> rune_ui::Runtime<State> {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.edit("Item", Edit::SetItems { track: id, items: vec![Item::audio("a.wav", 2.0, 1.0)] });
        let markers = [1.0, 3.0, 5.0].map(|position| Marker::new(position, String::new())).to_vec();
        s.edit("Markers", Edit::SetMarkers { markers });
        s.edit("Region", Edit::SetRegions { regions: vec![Region { name: "Verse".into(), start: 2.0, end: 4.0, color: Some(daw_core::Rgb(0x3366ff)), matrix: Default::default() }] });
        (s.snap, s.view, s.bars) = (false, 0.0, 8.0);
        window(s)
    }

    /// Where `secs` sits across the ruler, in window points.
    fn ruler_x(rt: &rune_ui::Runtime<State>, secs: f64) -> f32 {
        let r = rect(rt, "ruler");
        let s = &rt.state;
        r[0] + ((s.project.tempo.to_bars(secs) - s.view) as f32 / s.bars) * s.lives.lane_width.get()
    }

    fn positions(s: &State) -> Vec<f64> {
        s.project.markers.iter().map(|m| (m.position * 1000.0).round() / 1000.0).collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn markers_move_between_ruler_lanes_as_reapers_and_the_ruler_grows_to_hold_them() {
        let mut rt = setup();
        let mut clock = 1.0;
        let lane = super::super::arrange::RULER_LANE;
        let tall = rect(&rt, "ruler")[3];
        let lanes = |s: &State| s.project.markers.iter().map(|m| m.lane).collect::<Vec<_>>();
        drag_with(&mut rt, "marker-1", (0.0, lane), none(), &mut clock);
        assert_eq!((positions(&rt.state), lanes(&rt.state)), (vec![1.0, 3.0, 5.0], vec![0, 1, 0]), "a drag down a lane moves it into a new lane under the others");
        assert_eq!(rect(&rt, "ruler")[3], tall + lane, "the ruler grows a lane to show it");
        assert!(rect(&rt, "marker-1")[1] > rect(&rt, "marker-0")[1] + lane / 2.0, "drawn in its lane");
        let second = ruler_x(&rt, 2.0) - ruler_x(&rt, 1.0);
        drag_with(&mut rt, "marker-0", (second, lane), none(), &mut clock);
        assert_eq!((positions(&rt.state), lanes(&rt.state)), (vec![2.0, 3.0, 5.0], vec![1, 1, 0]), "a plain drag moves in time and between lanes together");
        drag_with(&mut rt, "marker-2", (second, lane), mods(false, true, false), &mut clock);
        assert_eq!((positions(&rt.state), lanes(&rt.state)), (vec![2.0, 3.0, 5.0], vec![1, 1, 1]), "Alt moves it between lanes only, keeping its time");
        assert_eq!(rect(&rt, "ruler")[3], tall + lane, "an emptied lane closes up");
        let (x, y) = (ruler_x(&rt, 7.0), rect(&rt, "marker-0")[1] + 2.0);
        drag_with(&mut rt, (x, y), (6.0, 0.0), mods(false, false, true), &mut clock);
        let added: Vec<(f64, u16)> = rt.state.project.markers.iter().filter(|m| m.position > 6.5).map(|m| (m.position, m.lane)).collect();
        assert!(added.len() == 1 && added[0].1 == 1, "Shift drag in a marker lane adds a marker in that lane: {added:?}");
        rt.update(|s, _| mouse::set(&mut s.settings, "marker", mouse::COMBOS[0], Act::NoLane));
        drag_with(&mut rt, "marker-1", (second, -lane), none(), &mut clock);
        assert_eq!(rt.state.project.markers[1].lane, 1, "no lane change keeps the lane while it moves in time");
        assert!(near(rt.state.project.markers[1].position, 4.0));
    }

    #[test]
    fn markers_pick_move_copy_rename_and_delete_with_reapers_modifiers() {
        let mut rt = setup();
        let mut clock = 1.0;
        click_with(&mut rt, "marker-1", none(), &mut clock);
        assert_eq!((rt.state.marks_picked.clone(), rt.state.cursor), (vec![Mark::Marker(1)], 3.0), "a click picks it and goes there");
        click_with(&mut rt, "marker-0", mods(false, false, true), &mut clock);
        assert_eq!(rt.state.marks_picked, [Mark::Marker(1), Mark::Marker(0)], "Shift adds");
        click_with(&mut rt, "marker-1", mods(true, false, false), &mut clock);
        assert_eq!(rt.state.marks_picked, [Mark::Marker(0)], "Ctrl toggles");
        let second = ruler_x(&rt, 2.0) - ruler_x(&rt, 1.0);
        drag_with(&mut rt, "marker-2", (second, 0.0), mods(true, false, false), &mut clock);
        assert_eq!(positions(&rt.state), [1.0, 3.0, 5.0, 6.0], "Ctrl drag copies");
        rt.update(|s, _| s.undo());
        clock += 0.1;
        rt.frame(clock);
        drag_with(&mut rt, "marker-2", (second, 0.0), mods(false, false, true), &mut clock);
        assert_eq!(positions(&rt.state), [1.0, 3.0, 6.0], "Shift drag moves, ignoring snap");
        double_with(&mut rt, "marker-2", none(), &mut clock);
        assert_eq!(rt.state.ask.as_ref().map(|a| a.what.clone()), Some(crate::views::midi_extras::AskFor::Marker(2)), "a double click edits it");
        rt.update(|s, _| {
            if let Some(a) = s.ask.as_mut() {
                a.edit = rune_ui::TextEdit::new("Chorus");
            }
            s.confirm_ask();
        });
        assert_eq!(rt.state.project.markers[2].name, "Chorus");
        clock += 0.1;
        rt.frame(clock);
        click_with(&mut rt, "marker-0", mods(false, true, false), &mut clock);
        assert_eq!(positions(&rt.state), [3.0, 6.0], "Alt click removes it");
        click_with(&mut rt, "marker-0", none(), &mut clock);
        click_with(&mut rt, "marker-1", mods(false, false, true), &mut clock);
        crate::views::menus::run(&mut rt.state, crate::views::menus::Cmd::DeleteSelected);
        assert!(rt.state.project.markers.is_empty(), "Delete removes the picked markers");
        assert_eq!(rt.state.project.tracks[0].items.len(), 1, "and leaves the items");
    }

    #[test]
    fn a_region_drags_its_contents_alt_drags_it_alone_and_its_edges_resize_it() {
        let mut rt = setup();
        let mut clock = 1.0;
        let second = ruler_x(&rt, 2.0) - ruler_x(&rt, 1.0);
        let item = |s: &State| s.project.tracks[0].items[0].position;
        let body = |rt: &rune_ui::Runtime<State>| {
            let r = rect(rt, "region-0");
            (r[0] + 12.0, r[1] + r[3] / 2.0)
        };
        let at = body(&rt);
        drag_with(&mut rt, at, (second, 0.0), none(), &mut clock);
        let g = &rt.state.project.regions[0];
        assert!(near(g.start, 3.0) && near(g.end, 5.0), "{:?}", (g.start, g.end));
        assert!(near(item(&rt.state), 3.0), "the item inside goes with it");
        rt.update(|s, _| s.undo());
        clock += 0.1;
        rt.frame(clock);
        assert_eq!((rt.state.project.regions[0].start, item(&rt.state)), (2.0, 2.0), "as one step");
        let at = body(&rt);
        drag_with(&mut rt, at, (second, 0.0), mods(false, true, false), &mut clock);
        assert!(near(rt.state.project.regions[0].start, 3.0) && item(&rt.state) == 2.0, "Alt moves the region alone");
        rt.update(|s, _| s.undo());
        clock += 0.1;
        rt.frame(clock);
        let at = body(&rt);
        drag_with(&mut rt, at, (second, 0.0), mods(true, false, false), &mut clock);
        assert_eq!(rt.state.project.regions.len(), 2, "Ctrl copies it");
        assert_eq!(rt.state.project.tracks[0].items.len(), 2, "with its contents");
        rt.update(|s, _| s.undo());
        clock += 0.1;
        rt.frame(clock);
        drag_with(&mut rt, "region-0-end", (second, 0.0), none(), &mut clock);
        assert!(near(rt.state.project.regions[0].end, 5.0), "its end drags: {}", rt.state.project.regions[0].end);
        let at = body(&rt);
        double_with(&mut rt, at, none(), &mut clock);
        assert_eq!(rt.state.project.loop_range, (2.0, rt.state.project.regions[0].end), "a double click loops it");
        let at = body(&rt);
        click_with(&mut rt, at, mods(false, true, false), &mut clock);
        assert!(rt.state.project.regions.is_empty(), "Alt click removes it");
    }

    #[test]
    fn ruler_menu_places_tempo_and_meter_at_the_click_without_seeking() {
        use rune_ui::PointerButton::Secondary;
        let spec = rune_ui::AppSpec::new("daw", (1600.0, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600.0, 960.0), rune_ui::Env::new(true, 1.0));
        let mut time = 0.5;
        rt.update(|s, _| (s.snap, s.bars, s.cursor) = (true, 8.0, 1.0));
        rt.frame(time);
        for (key, typed) in [("popup-item-ruler-tempo", "132.75"), ("popup-item-ruler-signature", "7/8")] {
            let (x, y) = (ruler_x(&rt, 4.01), rect(&rt, "ruler")[1] + 60.0);
            rt.button_down(x, y, Secondary);
            rt.button_up(x, y, Secondary);
            time += 0.2;
            rt.frame(time);
            click_with(&mut rt, key, Default::default(), &mut time);
            rt.update(|s, _| {
                s.ask.as_mut().unwrap().edit.text = typed.into();
                s.confirm_ask();
            });
            time += 0.5;
            rt.frame(time);
        }
        assert_eq!(rt.state.cursor, 1.0);
        let t = &rt.state.project.tempo;
        assert_eq!(t.bpm_at_qn(7.9), 120.0);
        assert_eq!(super::super::arrange::tempo_marks(t)[0].2, "132.75 7/8");
        assert_eq!(t.signature_run(8.0).0, 8.0);
        rt.update(|s, _| s.undo());
        assert!(rt.state.project.tempo.signatures.is_empty());
        assert_eq!(rt.state.project.tempo.bpm_at_qn(8.0), 132.75);
    }

    #[test]
    fn the_ruler_clicks_and_drags_as_reapers() {
        let mut rt = setup();
        let mut clock = 1.0;
        let y = rect(&rt, "ruler")[1] + 40.0;
        let at = (ruler_x(&rt, 6.5), y);
        click_with(&mut rt, at, none(), &mut clock);
        assert!(near(rt.state.cursor, 6.5), "a click moves the edit cursor: {}", rt.state.cursor);
        let at = (ruler_x(&rt, 6.0), y);
        let by = (ruler_x(&rt, 7.0) - ruler_x(&rt, 6.0), 0.0);
        drag_with(&mut rt, at, by, none(), &mut clock);
        let (a, b) = rt.state.project.loop_range;
        assert!(near(a, 6.0) && near(b, 7.0), "a drag makes loop points: {:?}", (a, b));
        let at = (ruler_x(&rt, 9.0), y);
        click_with(&mut rt, at, mods(false, false, true), &mut clock);
        assert!(near(rt.state.project.loop_range.1, 9.0) && near(rt.state.project.loop_range.0, 6.0), "Shift click extends them: {:?}", rt.state.project.loop_range);
        let at = (ruler_x(&rt, 7.0), y);
        let by = (ruler_x(&rt, 8.0) - ruler_x(&rt, 7.0), 0.0);
        drag_with(&mut rt, at, by, mods(false, false, true), &mut clock);
        assert!(near(rt.state.project.loop_range.0, 7.0), "Shift drag moves them: {:?}", rt.state.project.loop_range);
        let at = (ruler_x(&rt, 1.0), y);
        click_with(&mut rt, at, mods(true, true, false), &mut clock);
        assert!(!rt.state.project.has_loop(), "Ctrl Alt click clears them");
        let at = (ruler_x(&rt, 3.0), y);
        double_with(&mut rt, at, none(), &mut clock);
        assert_eq!(rt.state.project.loop_range, (2.0, 4.0), "a double click loops the region there");
        crate::mouse::set(&mut rt.state.settings, "ruler-click", "none", Act::None);
        let before = rt.state.cursor;
        let at = (ruler_x(&rt, 0.5), y);
        click_with(&mut rt, at, none(), &mut clock);
        assert_eq!(rt.state.cursor, before, "and each is a setting");
    }

    #[test]
    fn tempo_markers_show_in_the_ruler_move_and_change_the_tempo_before_them() {
        let mut s = State::new();
        let mut t = s.project.tempo.clone();
        t.set_points(vec![Point::new(0.0, 120.0), Point::new(8.0, 140.0)]);
        t.set_signature(16.0, Some((3, 4)));
        s.edit("Tempo", Edit::SetTempo { tempo: Box::new(t), retime: false });
        (s.snap, s.view, s.bars) = (false, 0.0, 8.0);
        let mut rt = window(s);
        let mut clock = 1.0;
        let grip = |rt: &rune_ui::Runtime<State>| {
            let tag = rect(rt, "tempo-mark-1");
            (tag[0] + tag[2] - 6.0, tag[1] + tag[3] / 2.0)
        };
        assert!(rect(&rt, "signature-mark-0")[2] > 0.0, "a signature change shows too");
        let was = rt.state.project.tempo.secs_at(8.0);
        let second = ruler_x(&rt, was + 1.0) - ruler_x(&rt, was);
        let at = grip(&rt);
        drag_with(&mut rt, at, (second, 0.0), mods(true, false, false), &mut clock);
        let t = &rt.state.project.tempo;
        let p: Vec<Point> = t.points().collect();
        assert_eq!(p[1].at, 8.0, "Ctrl keeps the marker on its beat");
        assert!(p[0].value < 120.0 && near(t.secs_at(8.0), was + 1.0), "and slows the tempo before it to land a second later: {p:?}");
        rt.update(|s, _| s.undo());
        clock += 0.1;
        rt.frame(clock);
        let at = grip(&rt);
        drag_with(&mut rt, at, (second, 0.0), none(), &mut clock);
        let p: Vec<Point> = rt.state.project.tempo.points().collect();
        assert!(p[1].at > 8.0 && p[0].value == 120.0 && p[1].value == 140.0, "a plain drag moves it, keeping both tempos: {p:?}");
        let at = grip(&rt);
        double_with(&mut rt, at, none(), &mut clock);
        assert!(matches!(rt.state.ask.as_ref().map(|a| &a.what), Some(crate::views::midi_extras::AskFor::Tempo(_))), "a double click edits it");
        let qn = rt.state.project.tempo.points().nth(1).unwrap().at;
        rt.update(|s, _| s.set_tempo_marker(qn, "90 6/8 gradual"));
        let t = &rt.state.project.tempo;
        let p = t.points().nth(1).unwrap();
        assert_eq!((p.value, p.shape), (90.0, daw_core::Shape::Linear));
        assert!(t.signatures.iter().any(|g| (g.at - qn).abs() < 1e-9 && (g.num, g.den) == (6, 8)));
    }

    /// A tempo marker's editor sets the metronome pattern from it on, as REAPER's tempo marker
    /// dialog does with its time signature, shows it when it's opened again, and clears it when
    /// the signature is given without one. At the start it's the project's.
    #[test]
    fn a_tempo_markers_editor_sets_its_metronome_pattern() {
        let mut s = State::new();
        let mut t = s.project.tempo.clone();
        t.set_points(vec![Point::new(0.0, 120.0), Point::new(8.0, 140.0)]);
        s.edit("Tempo", Edit::SetTempo { tempo: Box::new(t), retime: false });
        s.set_tempo_marker(8.0, "140 4/4 A.CB");
        let at = |s: &State| s.project.tempo.signatures.iter().find(|g| (g.at - 8.0).abs() < 1e-9).and_then(|g| g.pattern).map(|p| p.as_str().to_string());
        assert_eq!(at(&s).as_deref(), Some("A.CB"));
        assert_eq!(s.project.tempo.click_pattern_at(9.0).map(|p| p.as_str()), Some("A.CB"), "the metronome follows it from there");
        s.edit_mark(Mark::Tempo(1), None);
        assert_eq!(s.ask.as_ref().map(|a| a.edit.text.as_str()), Some("140 4/4 A.CB"), "it shows when opened again");
        s.set_tempo_marker(8.0, "DDDD");
        assert_eq!(at(&s).as_deref(), Some("DDDD"), "a pattern alone sets it");
        s.set_tempo_marker(8.0, "140 4/4");
        assert_eq!(at(&s), None, "a signature without one clears it");
        s.set_tempo_marker(0.0, "120 4/4 ABBB");
        assert_eq!(s.project.tempo.pattern.map(|p| p.as_str().to_string()).as_deref(), Some("ABBB"), "the first marker's is the project's");
    }
}
