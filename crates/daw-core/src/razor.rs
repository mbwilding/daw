//! Razor edits, as REAPER's: areas of time on tracks, or on some of a track's fixed lanes,
//! whose items and automation move, copy, delete or split together. The areas are each
//! person's own; what's done to what's under them is an ordinary shared edit.

use crate::automation::{Lane, Target};
use crate::curve::{Curve, Point};
use crate::edit::Edit;
use crate::project::{Item, ItemId, Project, TrackId};
use serde::{Deserialize, Serialize};

/// A stretch of time on one track, or on one of the master's envelope lanes with the track
/// [`TrackId::MASTER`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Area {
    pub track: TrackId,
    /// Seconds.
    pub start: f64,
    pub end: f64,
    /// The first and last fixed lanes it covers, or the whole track (its automation too) when
    /// left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes: Option<(u16, u16)>,
    /// The one automation lane it sits on, as REAPER's razor area on an envelope lane: it
    /// holds that lane's points and none of the track's items or other lanes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<Target>,
}

impl Area {
    pub fn new(track: TrackId, a: f64, b: f64) -> Area {
        Area { track, start: a.min(b).max(0.0), end: a.max(b).max(0.0), lanes: None, envelope: None }
    }

    /// Whether it holds part of `item`'s lane.
    pub fn covers_lane(&self, item: &Item) -> bool {
        self.envelope.is_none() && self.lanes.is_none_or(|(a, b)| (a.min(b)..=a.max(b)).contains(&item.lane))
    }

    /// Whether it holds the points of automation lane `l`: every lane of its track when it
    /// covers the whole track, or the one lane it sits on.
    pub fn takes(&self, l: &Lane) -> bool {
        match self.envelope {
            Some(t) => t == l.target,
            None => self.lanes.is_none(),
        }
    }

    fn crosses(&self, item: &Item) -> bool {
        self.covers_lane(item) && item.position < self.end && item.end() > self.start
    }
}

/// The areas, and the same times on every track a track with an area leads in media and razor
/// edits, as REAPER's track media/razor edit grouping.
pub fn linked(p: &Project, areas: &[Area]) -> Vec<Area> {
    let mut out: Vec<Area> = areas.to_vec();
    for a in areas {
        for t in crate::group::media_tracks(p, a.track) {
            let copy = Area { track: t, lanes: None, ..*a };
            if !out.iter().any(|o| o.track == t && o.start == a.start && o.end == a.end) {
                out.push(copy);
            }
        }
    }
    out
}

/// A track's items and automation as an edit works on them.
struct Work {
    track: TrackId,
    items: Vec<Item>,
    lanes: Vec<Lane>,
    changed_items: bool,
    changed_lanes: bool,
}

struct Tracks<'p> {
    p: &'p Project,
    work: Vec<Work>,
}

impl<'p> Tracks<'p> {
    fn new(p: &'p Project) -> Self {
        Tracks { p, work: Vec::new() }
    }

    fn get(&mut self, track: TrackId) -> Option<&mut Work> {
        if let Some(k) = self.work.iter().position(|w| w.track == track) {
            return self.work.get_mut(k);
        }
        let (items, lanes) = match track {
            TrackId::MASTER => (Vec::new(), self.p.master.automation.clone()),
            _ => self.p.track(track).map(|t| (t.items.clone(), t.automation.clone()))?,
        };
        self.work.push(Work { track, items, lanes, changed_items: false, changed_lanes: false });
        self.work.last_mut()
    }

    fn edit(self) -> Option<Edit> {
        let order = |id: TrackId| self.p.index_of(id).unwrap_or(usize::MAX);
        let mut work = self.work;
        work.sort_by_key(|w| order(w.track));
        let mut edits = Vec::new();
        for w in work {
            if w.changed_items {
                edits.push(Edit::SetItems { track: w.track, items: w.items });
            }
            if w.changed_lanes {
                edits.push(match w.track {
                    TrackId::MASTER => Edit::MasterAutomation { lanes: w.lanes },
                    id => Edit::SetAutomation { id, lanes: w.lanes },
                });
            }
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }
}

/// `curve` without its points inside `a..b`, holding its values at the edges with a point at
/// each, and the points taken out with those edges, as they were.
fn cut_curve(curve: &Curve, a: f64, b: f64) -> (Curve, Vec<Point>) {
    let Some((va, vb)) = curve.value_at(a).zip(curve.value_at(b)) else { return (curve.clone(), Vec::new()) };
    let p = &curve.points;
    let (i, j) = (p.partition_point(|q| q.at < a), p.partition_point(|q| q.at <= b));
    let mut kept = Vec::with_capacity(p.len() + 2);
    kept.extend_from_slice(&p[..i]);
    kept.push(Point::new(a, va));
    kept.push(Point::new(b, vb));
    kept.extend_from_slice(&p[j..]);
    let mut taken = Vec::with_capacity(j - i + 2);
    taken.push(Point::new(a, va));
    taken.extend(p[i..j].iter().filter(|q| q.at > a && q.at < b).copied());
    taken.push(Point::new(b, vb));
    (Curve { points: kept }, taken)
}

/// `curve` with `points` (spanning `a..b`) laid over what it has there, stepping between them
/// at the edges.
fn paste_curve(curve: &Curve, points: &[Point], a: f64, b: f64) -> Curve {
    if curve.is_empty() {
        return Curve::new(points.to_vec());
    }
    let (kept, _) = cut_curve(curve, a, b);
    let p = &kept.points;
    let i = p.partition_point(|q| q.at <= a);
    let mut out = Vec::with_capacity(p.len() + points.len());
    out.extend_from_slice(&p[..i]);
    out.extend_from_slice(points);
    out.extend_from_slice(&p[i..]);
    Curve { points: out }
}

/// Delete what the areas hold: the items cut at their edges and the parts inside taken away,
/// and the automation points inside, the lines holding their values at the edges.
pub fn delete(p: &Project, areas: &[Area]) -> Option<Edit> {
    let mut tracks = Tracks::new(p);
    for a in areas.iter().filter(|a| a.end > a.start) {
        let Some(w) = tracks.get(a.track) else { continue };
        if w.items.iter().any(|i| a.crosses(i)) {
            let mut out = Vec::with_capacity(w.items.len() + 2);
            for i in w.items.drain(..) {
                if a.crosses(&i) {
                    out.extend(i.cut(a.start, a.end).0);
                } else {
                    out.push(i);
                }
            }
            w.items = out;
            w.changed_items = true;
        }
        for l in w.lanes.iter_mut().filter(|l| a.takes(l)) {
            if l.curve.points.iter().any(|q| q.at > a.start && q.at < a.end) {
                l.curve = cut_curve(&l.curve, a.start, a.end).0;
                w.changed_lanes = true;
            }
        }
    }
    tracks.edit()
}

/// Split the items the areas cross at the areas' edges.
pub fn split(p: &Project, areas: &[Area]) -> Option<Edit> {
    let mut tracks = Tracks::new(p);
    for a in areas.iter().filter(|a| a.end > a.start) {
        let Some(w) = tracks.get(a.track) else { continue };
        let mut out = Vec::with_capacity(w.items.len() + 2);
        for i in w.items.drain(..) {
            if !a.crosses(&i) {
                out.push(i);
                continue;
            }
            let (outside, inside) = i.cut(a.start, a.end);
            if outside.is_empty() {
                out.push(i);
                continue;
            }
            w.changed_items = true;
            let mut pieces: Vec<Item> = outside.into_iter().chain(inside).collect();
            pieces.sort_by(|x, y| x.position.total_cmp(&y.position));
            let mut first = true;
            for mut piece in pieces {
                piece.id = if first { i.id } else { ItemId(0) };
                first = false;
                out.push(piece);
            }
        }
        out.sort_by(|x, y| x.position.total_cmp(&y.position));
        w.items = out;
    }
    tracks.edit()
}

/// Move, or copy, what the areas hold by `secs` along the timeline and `rows` down the tracks
/// of `list`, as dragging razor areas does: the pieces of items inside land on the track as
/// many rows down, over what's there, and automation inside replaces the line where it lands
/// (on the lane of the same kind, made when the track has none; a plugin's or send's only on
/// its own track). Returns the edit and the areas where they land.
pub fn shift(p: &Project, areas: &[Area], secs: f64, rows: isize, list: &[TrackId], copy: bool) -> Option<(Edit, Vec<Area>)> {
    let secs = areas.iter().map(|a| a.start).fold(secs, |s, start| s.max(-start));
    let land = |t: TrackId| -> Option<TrackId> {
        if t == TrackId::MASTER {
            return Some(t);
        }
        let row = list.iter().position(|&x| x == t)? as isize;
        Some(list[(row + rows).clamp(0, list.len() as isize - 1) as usize])
    };
    struct Taken {
        to: TrackId,
        from: TrackId,
        area: Area,
        items: Vec<Item>,
        points: Vec<(Target, Vec<Point>)>,
    }
    let mut taken = Vec::new();
    for a in areas.iter().filter(|a| a.end > a.start) {
        let Some(to) = land(a.track) else { continue };
        let (items, lanes): (&[Item], &[Lane]) = match a.track {
            TrackId::MASTER => (&[], &p.master.automation),
            id => match p.track(id) {
                Some(t) => (&t.items, &t.automation),
                None => continue,
            },
        };
        let items = items.iter().filter(|i| a.crosses(i)).filter_map(|i| i.cut(a.start, a.end).1).collect();
        let points = lanes.iter().filter(|l| !l.curve.is_empty() && a.takes(l)).map(|l| (l.target, cut_curve(&l.curve, a.start, a.end).1)).collect();
        taken.push(Taken { to, from: a.track, area: *a, items, points });
    }
    if taken.is_empty() {
        return None;
    }
    let mut tracks = Tracks::new(p);
    if !copy {
        let gone: Vec<Area> = taken.iter().map(|x| x.area).collect();
        for a in &gone {
            let Some(w) = tracks.get(a.track) else { continue };
            if w.items.iter().any(|i| a.crosses(i)) {
                let mut out = Vec::with_capacity(w.items.len() + 2);
                for i in w.items.drain(..) {
                    if a.crosses(&i) {
                        out.extend(i.cut(a.start, a.end).0);
                    } else {
                        out.push(i);
                    }
                }
                w.items = out;
                w.changed_items = true;
            }
        }
    }
    let mut moved = Vec::with_capacity(taken.len());
    for x in taken {
        let lanes = p.track(x.to).and_then(|t| t.fixed_lanes.as_ref()).map_or(1, |f| f.lanes.len().max(1)) as u16;
        let Some(w) = tracks.get(x.to) else { continue };
        for mut i in x.items {
            i.id = ItemId(0);
            i.position += secs;
            i.lane = i.lane.min(lanes - 1);
            if copy {
                i.group = 0;
            }
            w.items.push(i);
            w.changed_items = true;
        }
        w.items.sort_by(|a, b| a.position.total_cmp(&b.position));
        let (a, b) = (x.area.start + secs, x.area.end + secs);
        for (target, points) in x.points {
            let own = matches!(target, Target::Param { .. } | Target::SendVolume { .. } | Target::SendPan { .. } | Target::SendMute { .. });
            if own && x.to != x.from {
                continue;
            }
            let shifted: Vec<Point> = points.iter().map(|q| Point { at: q.at + secs, ..*q }).collect();
            let k = match w.lanes.iter().position(|l| l.target == target) {
                Some(k) => k,
                None => {
                    w.lanes.push(Lane::new(target));
                    w.lanes.len() - 1
                }
            };
            w.lanes[k].curve = paste_curve(&w.lanes[k].curve, &shifted, a, b);
            w.changed_lanes = true;
        }
        if !copy && x.to != x.from {
            if let Some(w) = tracks.get(x.from) {
                for l in w.lanes.iter_mut().filter(|l| x.area.takes(l)) {
                    if l.curve.points.iter().any(|q| q.at > x.area.start && q.at < x.area.end) {
                        l.curve = cut_curve(&l.curve, x.area.start, x.area.end).0;
                        w.changed_lanes = true;
                    }
                }
            }
        }
        moved.push(Area { track: x.to, start: a, end: b, lanes: x.area.lanes.map(|(l0, l1)| (l0.min(lanes - 1), l1.min(lanes - 1))), envelope: x.area.envelope });
    }
    Some((tracks.edit()?, moved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Lane;
    use crate::group::{Group, GroupId, Membership, Role};

    fn project() -> (Project, Vec<TrackId>) {
        let mut p = Project::default();
        for _ in 0..3 {
            let t = p.new_track();
            p.tracks.push(t);
        }
        p.tracks[0].items = vec![Item::audio("a.wav", 0.0, 4.0), Item::audio("b.wav", 5.0, 2.0)];
        let mut vol = Lane::new(Target::Volume);
        vol.curve = Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, -12.0), Point::new(4.0, 0.0)]);
        p.tracks[0].automation = vec![vol];
        p.assign_item_ids();
        let ids = p.tracks.iter().map(|t| t.id).collect();
        (p, ids)
    }

    fn spans(p: &Project, k: usize) -> Vec<(f64, f64)> {
        p.tracks[k].items.iter().map(|i| (i.position, i.end())).collect()
    }

    #[test]
    fn deleting_an_area_cuts_its_items_and_automation() {
        let (mut p, ids) = project();
        let e = delete(&p, &[Area::new(ids[0], 1.0, 3.0)]).unwrap();
        let undo = e.apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 1.0), (3.0, 4.0), (5.0, 7.0)]);
        assert_eq!(p.tracks[0].items[1].offset, 3.0, "the right piece plays on from where it was");
        let pts: Vec<(f64, f64)> = p.tracks[0].automation[0].curve.points.iter().map(|q| (q.at, q.value)).collect();
        assert_eq!(pts, [(0.0, 0.0), (1.0, -6.0), (3.0, -6.0), (4.0, 0.0)]);
        undo.apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 4.0), (5.0, 7.0)]);
    }

    #[test]
    fn splitting_cuts_at_both_edges_and_keeps_the_first_piece_id() {
        let (mut p, ids) = project();
        let first = p.tracks[0].items[0].id;
        split(&p, &[Area::new(ids[0], 1.0, 6.0)]).unwrap().apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 1.0), (1.0, 4.0), (5.0, 6.0), (6.0, 7.0)]);
        assert_eq!(p.tracks[0].items[0].id, first);
        assert!(p.tracks[0].items.iter().all(|i| i.id.0 != 0));
    }

    #[test]
    fn moving_an_area_to_another_track_takes_its_items_and_volume_line() {
        let (mut p, ids) = project();
        let (e, moved) = shift(&p, &[Area::new(ids[0], 1.0, 3.0)], 2.0, 1, &ids, false).unwrap();
        e.apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 1.0), (3.0, 4.0), (5.0, 7.0)]);
        assert_eq!(spans(&p, 1), [(3.0, 5.0)]);
        assert_eq!(p.tracks[1].items[0].offset, 1.0);
        assert_eq!(moved, [Area::new(ids[1], 3.0, 5.0)]);
        let line = &p.tracks[1].automation[0];
        assert_eq!(line.target, Target::Volume);
        assert_eq!(line.curve.points.iter().map(|q| (q.at, q.value)).collect::<Vec<_>>(), [(3.0, -6.0), (4.0, -12.0), (5.0, -6.0)]);
        assert_eq!(p.tracks[0].automation[0].curve.points.len(), 4, "the source line holds its edges");
    }

    #[test]
    fn copying_an_area_later_on_the_same_track_leaves_the_original() {
        let (mut p, ids) = project();
        let (e, _) = shift(&p, &[Area::new(ids[0], 0.0, 2.0)], 8.0, 0, &ids, true).unwrap();
        e.apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 4.0), (5.0, 7.0), (8.0, 10.0)]);
        let v = |at| p.tracks[0].automation[0].curve.value_at(at).unwrap();
        assert_eq!((v(2.0), v(9.0), v(10.5)), (-12.0, -6.0, 0.0), "the copy's line steps back to what was there after it");
    }

    #[test]
    fn areas_on_some_lanes_leave_the_others_and_the_automation() {
        let (mut p, ids) = project();
        p.tracks[0].fixed_lanes = Some(crate::project::FixedLanes::new(2));
        p.tracks[0].items[1].lane = 1;
        p.tracks[0].items[1].position = 0.0;
        let area = Area { lanes: Some((1, 1)), ..Area::new(ids[0], 0.5, 1.0) };
        delete(&p, &[area]).unwrap().apply(&mut p).unwrap();
        let lane0: Vec<(f64, f64)> = p.tracks[0].items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end())).collect();
        assert_eq!(lane0, [(0.0, 4.0)]);
        assert_eq!(p.tracks[0].items.iter().filter(|i| i.lane == 1).count(), 2);
        assert_eq!(p.tracks[0].automation[0].curve.points.len(), 3);
    }

    #[test]
    fn an_area_on_one_automation_lane_takes_only_its_points() {
        let (mut p, ids) = project();
        let mut pan = Lane::new(Target::Pan);
        pan.curve = Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, 1.0), Point::new(4.0, 0.0)]);
        p.tracks[0].automation.push(pan);
        let area = Area { envelope: Some(Target::Pan), ..Area::new(ids[0], 1.0, 3.0) };
        assert!(split(&p, &[area]).is_none(), "no items to split");
        delete(&p, &[area]).unwrap().apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 4.0), (5.0, 7.0)], "the items stay");
        assert_eq!(p.tracks[0].automation[0].curve.points.len(), 3, "and the volume line");
        assert!(!p.tracks[0].automation[1].curve.points.iter().any(|q| q.at == 2.0), "the pan point inside goes");
        let (e, moved) = shift(&p, &[Area { envelope: Some(Target::Volume), ..Area::new(ids[0], 1.0, 3.0) }], 4.0, 0, &ids, true).unwrap();
        e.apply(&mut p).unwrap();
        assert_eq!(spans(&p, 0), [(0.0, 4.0), (5.0, 7.0)], "copying the volume lane's area copies no items");
        assert_eq!(p.tracks[0].automation[0].curve.value_at(6.0), Some(-12.0));
        assert_eq!(moved[0].envelope, Some(Target::Volume));
    }

    #[test]
    fn an_area_on_a_master_envelope_takes_its_points_and_moves_only_along_the_master() {
        let (mut p, ids) = project();
        let mut vol = Lane::new(Target::Volume);
        vol.curve = Curve::new(vec![Point::new(0.0, 0.0), Point::new(2.0, -12.0), Point::new(4.0, 0.0)]);
        p.master.automation = vec![vol];
        let area = Area { envelope: Some(Target::Volume), ..Area::new(TrackId::MASTER, 1.0, 3.0) };
        assert!(linked(&p, &[area]).len() == 1 && split(&p, &[area]).is_none());
        let (e, moved) = shift(&p, &[area], 4.0, 2, &ids, true).unwrap();
        e.apply(&mut p).unwrap();
        assert_eq!(p.master.automation[0].curve.value_at(6.0), Some(-12.0), "copied later on the master");
        assert_eq!(moved[0].track, TrackId::MASTER, "rows don't take it onto a track");
        assert_eq!(p.tracks[2].automation, [], "nor its points");
        delete(&p, &[area]).unwrap().apply(&mut p).unwrap();
        assert!(!p.master.automation[0].curve.points.iter().any(|q| q.at == 2.0));
        assert_eq!(p.tracks[0].automation[0].curve.points.len(), 3, "a track's lane is left alone");
    }

    #[test]
    fn a_media_lead_spreads_its_areas_to_its_followers() {
        let (mut p, ids) = project();
        let g = GroupId(p.alloc_id().0);
        p.groups.push(Group { id: g, name: "Drums".into(), color: crate::project::Rgb(0), on: true });
        p.tracks[0].groups.push(Membership { media: Some(Role::Lead), ..Membership::new(g) });
        p.tracks[2].groups.push(Membership { media: Some(Role::Follow), ..Membership::new(g) });
        let got = linked(&p, &[Area::new(ids[0], 1.0, 2.0)]);
        assert_eq!(got, [Area::new(ids[0], 1.0, 2.0), Area::new(ids[2], 1.0, 2.0)]);
        assert_eq!(linked(&p, &[Area::new(ids[2], 1.0, 2.0)]).len(), 1, "a follower leads nothing");
    }
}
