//! Ripple editing, as REAPER's: taking items out, moving, trimming or putting them in shifts
//! what comes after on the same track, or on every track along with the markers, regions,
//! tempo map and automation. The ripple is added to the edit that caused it, so the whole
//! change is one undo step and collaborators get it as edits.

use crate::automation::Lane;
use crate::curve::{Curve, Point};
use crate::edit::Edit;
use crate::project::{Item, ItemId, Project, TrackId};
use serde::{Deserialize, Serialize};

/// Whether edits ripple, and how far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Off,
    /// Later items on the edited track move.
    PerTrack,
    /// Everything later moves: items on every track, and markers, regions, tempo changes and
    /// automation as the options say.
    AllTracks,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::PerTrack, Mode::AllTracks];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Off => "Ripple editing off",
            Mode::PerTrack => "Ripple editing per track",
            Mode::AllTracks => "Ripple editing all tracks",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::PerTrack => "per-track",
            Mode::AllTracks => "all",
        }
    }

    /// The mode after this one, as REAPER's toolbar button and Alt+P cycle them.
    pub fn next(self) -> Mode {
        match self {
            Mode::Off => Mode::PerTrack,
            Mode::PerTrack => Mode::AllTracks,
            Mode::AllTracks => Mode::Off,
        }
    }
}

/// Ripple editing's mode and what it moves, as REAPER's Options > Ripple editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Ripple {
    #[serde(default)]
    pub mode: Mode,
    /// Rippling all tracks moves markers and regions.
    #[serde(default = "crate::serde_util::yes")]
    pub markers: bool,
    /// Rippling all tracks moves the tempo map's changes and time signatures.
    #[serde(default)]
    pub tempo: bool,
    /// Rippling all tracks moves the automation of every track and the master; off, only the
    /// edited tracks' automation moves.
    #[serde(default = "crate::serde_util::yes")]
    pub envelopes: bool,
    /// Trimming an item's edges ripples what comes after it.
    #[serde(default)]
    pub edges: bool,
    /// Rippling per track moves only the items in the edited item's fixed lane.
    #[serde(default)]
    pub lanes: bool,
    /// Automation gets points at a ripple's edges, so a line keeps its value up to the edit.
    #[serde(default = "crate::serde_util::yes")]
    pub edge_points: bool,
}

impl Default for Ripple {
    fn default() -> Self {
        Ripple { mode: Mode::Off, markers: true, tempo: false, envelopes: true, edges: false, lanes: false, edge_points: true }
    }
}

impl Ripple {
    pub fn is_on(&self) -> bool {
        self.mode != Mode::Off
    }
}

/// What an edit did to time on a track, for the ripple to follow.
#[derive(Clone, Debug, PartialEq)]
pub enum Gap {
    /// These stretches of time were taken out: what comes after closes up.
    Cut(Vec<(f64, f64)>),
    /// Time from `at` on moved by `by` seconds: later above 0, earlier below.
    Shift { at: f64, by: f64 },
}

/// Changes closer than this land together.
const EPS: f64 = 1e-9;

impl Gap {
    /// Where time `x` goes.
    pub fn map(&self, x: f64) -> f64 {
        match self {
            Gap::Cut(spans) => x - spans.iter().map(|&(a, b)| (x - a).clamp(0.0, b - a)).sum::<f64>(),
            Gap::Shift { at, by } if x >= at - EPS => (x + by).max(0.0),
            Gap::Shift { .. } => x,
        }
    }

    /// Whether something at `x` is taken away rather than moved: inside a cut, or overrun by
    /// a shift earlier.
    fn swallows(&self, x: f64) -> bool {
        match self {
            Gap::Cut(spans) => spans.iter().any(|&(a, b)| x > a + EPS && x < b - EPS),
            Gap::Shift { at, by } => *by < 0.0 && x >= at + by + EPS && x < at - EPS,
        }
    }

    /// One gap standing for several: cuts together, or the earliest shift.
    fn merge<'a>(gaps: impl IntoIterator<Item = &'a Gap>) -> Option<Gap> {
        let mut cuts = Vec::new();
        let mut shift: Option<(f64, f64)> = None;
        for g in gaps {
            match g {
                Gap::Cut(s) => cuts.extend_from_slice(s),
                &Gap::Shift { at, by } => shift = Some(shift.map_or((at, by), |(a, b)| if at < a { (at, by) } else { (a, b) })),
            }
        }
        if let Some((at, by)) = shift {
            return Some(Gap::Shift { at, by });
        }
        cuts.retain(|(a, b)| b > a);
        if cuts.is_empty() {
            return None;
        }
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = Vec::with_capacity(cuts.len());
        for (a, b) in cuts {
            match merged.last_mut() {
                Some(last) if a <= last.1 + EPS => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Some(Gap::Cut(merged))
    }

    /// Points `curve` would have after the gap, with points at its edges when `edges`.
    fn curve(&self, curve: &Curve, edges: bool) -> Curve {
        let mut src = curve.clone();
        if edges && !curve.is_empty() {
            let mut add = |x: f64, from: f64| {
                if let Some(v) = curve.value_at(from) {
                    src.insert(Point::new(x.max(0.0), v));
                }
            };
            match self {
                Gap::Cut(spans) => {
                    for &(a, b) in spans {
                        add(a, a);
                        add(b, b);
                    }
                }
                &Gap::Shift { at, by } if by > 0.0 => {
                    add(at - 1e-6, at);
                    add(at, at);
                }
                &Gap::Shift { at, by } => {
                    add(at + by, at + by);
                    add(at, at);
                }
            }
        }
        Curve { points: src.points.into_iter().filter(|p| !self.swallows(p.at)).map(|p| Point { at: self.map(p.at), ..p }).collect() }
    }

    fn lanes(&self, lanes: &[Lane], edges: bool) -> Vec<Lane> {
        lanes
            .iter()
            .map(|l| {
                let mut l = l.clone();
                l.curve = self.curve(&l.curve, edges);
                l.items.retain(|i| !self.swallows(i.position));
                for i in &mut l.items {
                    i.position = self.map(i.position);
                }
                l
            })
            .collect()
    }
}

/// The stretches of time items `ids` take up on each track (and lane when `lanes`), as gaps to
/// close when they're taken out.
pub fn cuts(p: &Project, ids: &[ItemId]) -> Vec<(TrackId, Option<u16>, Gap)> {
    let mut out: Vec<(TrackId, Option<u16>, Gap)> = Vec::new();
    for &id in ids {
        let Some((track, index)) = p.find_item(id) else { continue };
        let Some(i) = p.track(track).and_then(|t| t.items.get(index)) else { continue };
        let span = (i.position, i.end());
        match out.iter_mut().find(|(t, l, _)| *t == track && *l == Some(i.lane)) {
            Some((_, _, Gap::Cut(s))) => s.push(span),
            _ => out.push((track, Some(i.lane), Gap::Cut(vec![span]))),
        }
    }
    out
}

/// A trim of `old` into `new` on `track` as ripple editing makes it, when it follows item
/// edges: a trimmed start keeps the item where it was, its sound sliding under it, and what
/// follows the old end moves by as much as the item got longer or shorter, as REAPER's.
/// Returns the gap for [`ripple`], if anything moves.
pub fn trim(r: &Ripple, track: TrackId, old: &Item, new: &mut Item) -> Option<(TrackId, Option<u16>, Gap)> {
    if !r.is_on() || !r.edges {
        return None;
    }
    new.position = old.position;
    let by = new.end() - old.end();
    (by.abs() > EPS).then_some((track, Some(old.lane), Gap::Shift { at: old.end(), by }))
}

/// `base` with the ripple `r` adds to it: what follows each of `changes` on its track (or
/// every track) moves as the gap says. `placed` are items the edit put where they are, which
/// stay, as do items it made. Returns `base` alone when ripple is off or there's nothing to
/// move.
pub fn ripple(p: &Project, r: &Ripple, base: Edit, changes: &[(TrackId, Option<u16>, Gap)], placed: &[ItemId]) -> Edit {
    if !r.is_on() || changes.is_empty() {
        return base;
    }
    let mut after = p.clone();
    if base.clone().apply(&mut after).is_err() {
        return base;
    }
    let mut steps = match base {
        Edit::Batch(s) => s,
        e => vec![e],
    };
    let edited: Vec<TrackId> = changes.iter().map(|c| c.0).collect();
    let before: std::collections::HashSet<ItemId> = p.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).collect();
    let all = r.mode == Mode::AllTracks;
    let everywhere = if all { Gap::merge(changes.iter().map(|c| &c.2)) } else { None };
    for t in &after.tracks {
        let mine: Vec<&(TrackId, Option<u16>, Gap)> = changes.iter().filter(|c| c.0 == t.id).collect();
        let (gap, lane) = match &everywhere {
            Some(g) => (Some(g.clone()), None),
            None => {
                let lane = if r.lanes && mine.len() == 1 { mine[0].1 } else { None };
                (Gap::merge(mine.iter().map(|c| &c.2)), lane)
            }
        };
        let Some(gap) = gap else { continue };
        let mut items = t.items.clone();
        let mut moved = false;
        for i in &mut items {
            if placed.contains(&i.id) || !before.contains(&i.id) || i.locked || lane.is_some_and(|l| l != i.lane) {
                continue;
            }
            let to = gap.map(i.position);
            if (to - i.position).abs() > EPS {
                i.position = to;
                moved = true;
            }
        }
        if moved {
            steps.push(Edit::SetItems { track: t.id, items });
        }
        if !t.automation.is_empty() && (!all || r.envelopes || edited.contains(&t.id)) {
            let lanes = gap.lanes(&t.automation, r.edge_points);
            if lanes != t.automation {
                steps.push(Edit::SetAutomation { id: t.id, lanes });
            }
        }
    }
    if let Some(gap) = &everywhere {
        if r.envelopes && !after.master.automation.is_empty() {
            let lanes = gap.lanes(&after.master.automation, r.edge_points);
            if lanes != after.master.automation {
                steps.push(Edit::MasterAutomation { lanes });
            }
        }
        if r.markers {
            let markers: Vec<crate::project::Marker> = after.markers.iter().filter(|m| !gap.swallows(m.position)).map(|m| crate::project::Marker { position: gap.map(m.position), ..m.clone() }).collect();
            if markers != after.markers {
                steps.push(Edit::SetMarkers { markers });
            }
            let regions: Vec<crate::project::Region> = after.regions.iter().map(|g| crate::project::Region { start: gap.map(g.start), end: gap.map(g.end), ..g.clone() }).filter(|g| g.end > g.start + EPS).collect();
            if regions != after.regions {
                steps.push(Edit::SetRegions { regions });
            }
        }
        if r.tempo {
            let tempo = tempo(&after.tempo, gap);
            if tempo != after.tempo {
                steps.push(Edit::SetTempo { tempo: Box::new(tempo), retime: false });
            }
        }
    }
    Edit::Batch(steps)
}

/// The tempo map with its changes and signatures moved as `gap` moves their times.
fn tempo(t: &crate::Tempo, gap: &Gap) -> crate::Tempo {
    let mut new = crate::Tempo { changes: Vec::with_capacity(t.changes.len()), signatures: Vec::new(), ..t.clone() };
    for c in &t.changes {
        let secs = t.secs_at(c.at);
        if gap.swallows(secs) {
            continue;
        }
        let qn = new.qn_at(gap.map(secs));
        new.changes.retain(|x| x.at < qn - EPS);
        if qn > EPS {
            new.changes.push(Point { at: qn, ..*c });
        }
    }
    for sg in &t.signatures {
        let secs = t.secs_at(sg.at);
        if gap.swallows(secs) {
            continue;
        }
        let at = new.qn_at(gap.map(secs));
        new.signatures.retain(|x| (x.at - at).abs() > EPS);
        if at > EPS {
            new.signatures.push(crate::tempo::Signature { at, ..*sg });
        }
    }
    new.signatures.sort_by(|a, b| a.at.total_cmp(&b.at));
    new
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Target;
    use crate::project::{Item, Marker, Region, Rgb, Track};

    fn project() -> Project {
        let mut p = Project::default();
        for k in 0..2 {
            let mut t = Track::new(TrackId(10 + k), format!("T{k}"), Rgb(0));
            for (n, at) in [0.0, 4.0, 8.0].into_iter().enumerate() {
                let mut i = Item::audio("a.wav", at, 2.0);
                i.id = ItemId(100 + k * 10 + n as u64);
                t.items.push(i);
            }
            let mut lane = Lane::new(Target::Volume);
            lane.curve = Curve::new(vec![Point::new(0.0, -6.0), Point::new(5.0, 0.0), Point::new(9.0, -3.0)]);
            t.automation.push(lane);
            p.tracks.push(t);
        }
        p.markers = vec![Marker { position: 5.0, name: "A".into() }, Marker { position: 9.0, name: "B".into() }];
        p.regions = vec![Region { name: "R".into(), start: 4.0, end: 10.0, color: Rgb(0), matrix: Default::default() }];
        p.tempo.changes = vec![Point::new(20.0, 140.0)];
        p.next_id = 1000;
        p
    }

    fn positions(p: &Project, k: usize) -> Vec<f64> {
        p.tracks[k].items.iter().map(|i| i.position).collect()
    }

    /// Applies `e`, checks undoing it gives back `p`, and returns what it made.
    fn run(p: &Project, e: Edit) -> Project {
        let mut q = p.clone();
        let undo = e.apply(&mut q).unwrap();
        let mut back = q.clone();
        undo.apply(&mut back).unwrap();
        assert_eq!(&back, p, "one undo step brings it all back");
        q
    }

    fn delete(p: &Project, r: &Ripple, ids: &[ItemId]) -> Project {
        let base = Edit::remove_items(p, ids).unwrap();
        run(p, ripple(p, r, base, &cuts(p, ids), &[]))
    }

    #[test]
    fn off_leaves_a_gap() {
        let p = project();
        let q = delete(&p, &Ripple::default(), &[ItemId(101)]);
        assert_eq!(positions(&q, 0), [0.0, 8.0]);
    }

    #[test]
    fn per_track_closes_the_gap_on_its_track_and_moves_its_automation() {
        let p = project();
        let r = Ripple { mode: Mode::PerTrack, edge_points: false, ..Ripple::default() };
        let q = delete(&p, &r, &[ItemId(101)]);
        assert_eq!(positions(&q, 0), [0.0, 6.0]);
        assert_eq!(positions(&q, 1), [0.0, 4.0, 8.0], "other tracks stay");
        let at: Vec<f64> = q.tracks[0].automation[0].curve.points.iter().map(|p| p.at).collect();
        assert_eq!(at, [0.0, 7.0], "the point inside the cut goes, later ones close up");
        assert_eq!(q.tracks[1].automation, p.tracks[1].automation);
        assert_eq!(q.markers, p.markers, "markers stay unless rippling all tracks");
    }

    #[test]
    fn all_tracks_moves_everything_later_as_its_options_say() {
        let p = project();
        let r = Ripple { mode: Mode::AllTracks, tempo: true, edge_points: false, ..Ripple::default() };
        let q = delete(&p, &r, &[ItemId(101)]);
        assert_eq!(positions(&q, 0), [0.0, 6.0]);
        assert_eq!(positions(&q, 1), [0.0, 4.0, 6.0], "the item at the cut's start stays; later ones close up");
        assert_eq!(q.markers, [Marker { position: 7.0, name: "B".into() }], "a marker inside the cut goes with it, later ones close up");
        assert_eq!((q.regions[0].start, q.regions[0].end), (4.0, 8.0));
        let secs = q.tempo.secs_at(q.tempo.changes[0].at);
        assert!((secs - (p.tempo.secs_at(20.0) - 2.0)).abs() < 1e-6, "the tempo change keeps its place in the music: {secs}");
        assert_eq!(q.tracks[1].automation[0].curve.points.iter().map(|p| p.at).collect::<Vec<_>>(), [0.0, 7.0]);

        let r = Ripple { markers: false, envelopes: false, ..r };
        let q = delete(&p, &Ripple { tempo: false, ..r }, &[ItemId(101)]);
        assert_eq!(q.markers, p.markers);
        assert_eq!(q.regions, p.regions);
        assert_eq!(q.tempo, p.tempo);
        assert_eq!(q.tracks[1].automation, p.tracks[1].automation, "without envelopes only the edited track's automation moves");
        assert_ne!(q.tracks[0].automation, p.tracks[0].automation);
    }

    #[test]
    fn moving_an_item_carries_what_follows_it() {
        let p = project();
        let r = Ripple { mode: Mode::PerTrack, ..Ripple::default() };
        let base = Edit::move_items(&p, &[(ItemId(101), TrackId(10), 5.0)], false).unwrap();
        let q = run(&p, ripple(&p, &r, base, &[(TrackId(10), Some(0), Gap::Shift { at: 4.0, by: 1.0 })], &[ItemId(101)]));
        let mut at = positions(&q, 0);
        at.sort_by(f64::total_cmp);
        assert_eq!(at, [0.0, 5.0, 9.0]);
    }

    #[test]
    fn locked_items_and_other_lanes_stay() {
        let mut p = project();
        p.tracks[0].items[2].locked = true;
        let r = Ripple { mode: Mode::PerTrack, ..Ripple::default() };
        assert_eq!(positions(&delete(&p, &r, &[ItemId(100)]), 0), [2.0, 8.0]);
        let mut p = project();
        p.tracks[0].items[2].lane = 1;
        let r = Ripple { lanes: true, ..r };
        assert_eq!(positions(&delete(&p, &r, &[ItemId(100)]), 0), [2.0, 8.0], "only the edited item's lane ripples");
    }

    #[test]
    fn inserting_pushes_later_items_and_edge_points_hold_the_line() {
        let p = project();
        let r = Ripple { mode: Mode::AllTracks, edge_points: true, ..Ripple::default() };
        let mut item = Item::audio("b.wav", 4.0, 3.0);
        item.id = ItemId(500);
        let base = Edit::InsertItem { track: TrackId(10), index: 1, item: Box::new(item) };
        let q = run(&p, ripple(&p, &r, base, &[(TrackId(10), None, Gap::Shift { at: 4.0, by: 3.0 })], &[ItemId(500)]));
        assert_eq!(positions(&q, 0), [0.0, 4.0, 7.0, 11.0]);
        assert_eq!(positions(&q, 1), [0.0, 7.0, 11.0]);
        let c = &q.tracks[1].automation[0].curve;
        let v = p.tracks[1].automation[0].curve.value_at(4.0).unwrap();
        assert!((c.value_at(5.5).unwrap() - v).abs() < 1e-6, "the line holds its value across the new time");
        assert_eq!(q.markers[0].position, 8.0);
        assert_eq!(q.markers[1].position, 12.0);
    }

    #[test]
    fn trimming_the_start_keeps_the_item_in_place_and_closes_up_after_it() {
        let p = project();
        let old = p.tracks[0].items[1].clone();
        let mut new = old.clone();
        new.position += 0.5;
        new.length -= 0.5;
        new.offset += 0.5;
        assert_eq!(trim(&Ripple::default(), TrackId(10), &old, &mut new.clone()), None, "off, nothing ripples");
        let r = Ripple { mode: Mode::PerTrack, edges: true, ..Ripple::default() };
        let gap = trim(&r, TrackId(10), &old, &mut new).unwrap();
        assert_eq!((new.position, new.length), (4.0, 1.5), "the start stays put and the sound slides under it");
        let base = Edit::set_item(&p, TrackId(10), 1, new).unwrap();
        let q = run(&p, ripple(&p, &r, base, &[gap], &[ItemId(101)]));
        assert_eq!(positions(&q, 0), [0.0, 4.0, 7.5], "what follows moves by the change");
        assert_eq!(q.tracks[0].items[1].offset, 0.5);
        assert_eq!(positions(&q, 1), positions(&p, 1));
    }

    #[test]
    fn modes_cycle_as_reapers_button() {
        assert_eq!(Mode::Off.next().next().next(), Mode::Off);
        assert_eq!(Mode::Off.next(), Mode::PerTrack);
    }
}
