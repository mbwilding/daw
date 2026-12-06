//! Fixed item lanes at work: which parts of a track's items are heard when later lanes mask
//! earlier ones, where a recording lands, and the comp lane's areas.

use crate::project::{CompArea, FixedLane, FixedLanes, Item, LaneRecord, Track, MAX_FIXED_LANES, fit_fades};
use std::borrow::Cow;

/// A piece of an item as it plays: which item, the piece heard (the whole item unless lanes
/// mask part of it) and the fades it plays with.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard<'a> {
    pub index: usize,
    pub item: Cow<'a, Item>,
    pub fades: (f64, f64),
}

impl Track {
    /// Whether items on later lanes silence earlier lanes under them.
    pub fn masks(&self) -> bool {
        self.fixed_lanes.as_ref().is_some_and(|f| f.mask)
    }

    /// Every item that plays, as it's heard: whole, with its fades (crossfaded with its neighbours
    /// when `crossfade`), or with masking on, in the pieces later lanes leave it, fading out as a
    /// masking item fades in and back in as it fades out.
    pub fn heard(&self, crossfade: bool) -> Vec<Heard<'_>> {
        let fades = self.fades_with(crossfade);
        let mut out = Vec::with_capacity(self.items.len());
        let masking = self.masks();
        for (k, i) in self.items.iter().enumerate() {
            if !self.plays(i) || i.length <= 0.0 {
                continue;
            }
            if !masking {
                out.push(Heard { index: k, item: Cow::Borrowed(i), fades: fades[k] });
                continue;
            }
            let pieces = self.unmasked(k, &fades);
            if pieces.len() == 1 && pieces[0].0 <= i.position && pieces[0].1 >= i.end() {
                out.push(Heard { index: k, item: Cow::Borrowed(i), fades: fades[k] });
                continue;
            }
            for (a, b, fi, fo) in pieces {
                let Some(piece) = i.cut(a, b).1 else { continue };
                let fi = if a <= i.position { fades[k].0 } else { fi };
                let fo = if b >= i.end() { fades[k].1 } else { fo };
                let f = fit_fades(piece.length, (fi, fo));
                out.push(Heard { index: k, item: Cow::Owned(piece), fades: f });
            }
        }
        out
    }

    /// The spans of item `k` no later lane masks, each with the fade in and out its masked
    /// edges take from the items masking it.
    fn unmasked(&self, k: usize, fades: &[(f64, f64)]) -> Vec<(f64, f64, f64, f64)> {
        let i = &self.items[k];
        let (start, end) = (i.position, i.end());
        let mut full: Vec<(f64, f64, f64, f64)> = self
            .items
            .iter()
            .enumerate()
            .filter(|&(j, m)| j != k && m.lane > i.lane && self.plays(m) && m.position < end && m.end() > start)
            .map(|(j, m)| {
                let (fi, fo) = fades[j];
                let (a, b) = (m.position + fi, m.end() - fo);
                let (a, b) = if a <= b { (a, b) } else { ((a + b) / 2.0, (a + b) / 2.0) };
                (a, b, fi, fo)
            })
            .collect();
        full.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut out = Vec::new();
        let (mut at, mut fade_in) = (start, 0.0);
        let mut k = 0;
        while k < full.len() {
            let (a, mut b, fi, mut fo) = full[k];
            k += 1;
            while k < full.len() && full[k].0 <= b {
                if full[k].1 > b {
                    (b, fo) = (full[k].1, full[k].3);
                }
                k += 1;
            }
            if a > at {
                out.push((at, a.min(end), fade_in, fi));
            }
            if b > at {
                (at, fade_in) = (b, fo);
            }
        }
        if at < end {
            out.push((at, end, fade_in, 0.0));
        }
        out.retain(|p| p.1 - p.0 > 1e-9);
        out
    }

    /// Track's items and lanes once `recorded` lands, as REAPER records onto fixed lanes: each
    /// take of it (a pass of a loop) becomes an item of its own, in the lane `record_into`
    /// names, or when it would sound over items already playing, in the first lane with room
    /// (or a new one at the bottom), which then plays alone or with the others as `record`
    /// says. A recording over nothing that plays goes in the first lane that plays. Whatever it
    /// covers in its own lane is cut away.
    pub fn record_lanes(&self, recorded: Item) -> (Vec<Item>, FixedLanes) {
        let mut items = self.items.clone();
        let mut f = self.fixed_lanes.clone().unwrap_or_else(|| FixedLanes::new(1));
        let passes: Vec<Item> = if recorded.takes.len() <= 1 {
            vec![recorded]
        } else {
            recorded.takes.iter().map(|t| Item { takes: vec![t.clone()], active_take: 0, ..recorded.clone() }).collect()
        };
        for pass in passes {
            place_recording(&mut items, &mut f, pass);
        }
        (items, f)
    }
}

impl Track {
    /// Its items and lanes once the span `a..b` of lane `from` is comped onto the comp lane
    /// (the top one unless it has another), over what was there, which then plays alone: how
    /// a swipe across a lane's media comps it, as REAPER 7's. `None` when `from` is the comp
    /// lane or the span is empty.
    pub fn comp_area(&self, from: u16, (a, b): (f64, f64)) -> Option<(Vec<Item>, FixedLanes)> {
        let f = self.fixed_lanes.as_ref()?;
        let onto = f.comp_on();
        if from == onto || b - a <= 1e-9 || from as usize >= f.lanes.len() {
            return None;
        }
        let mut items = self.comped(from, onto, (a, b));
        items.sort_by(|x, y| x.position.total_cmp(&y.position));
        let mut lanes = f.clone();
        lanes.comp_lane = Some(onto);
        lanes.add_comp((a, b), from);
        lanes.solo(onto as usize);
        Some((items, lanes))
    }

    /// Its items and lanes once comp area `k` becomes `to`: the comp lane gives up what the area
    /// gave it and takes `to`'s span from `to`'s lane instead, over any other area there, as
    /// dragging a comp area or its edges in REAPER 7 recomps. A span too short to hold anything
    /// takes the area away.
    pub fn recomp(&self, k: usize, to: CompArea) -> Option<(Vec<Item>, FixedLanes)> {
        let f = self.fixed_lanes.as_ref()?;
        let onto = f.comp_lane?;
        let old = *f.comp.get(k)?;
        let mut items = Vec::with_capacity(self.items.len() + 2);
        for i in &self.items {
            if i.lane == onto {
                items.extend(i.cut(old.start, old.end).0);
            } else {
                items.push(i.clone());
            }
        }
        let mut lanes = f.clone();
        lanes.comp.remove(k);
        if to.end - to.start > 1e-6 && to.lane != onto && (to.lane as usize) < f.lanes.len() {
            items = crate::project::comped(&items, to.lane, onto, (to.start.max(0.0), to.end));
            lanes.add_comp((to.start.max(0.0), to.end), to.lane);
        }
        items.sort_by(|x, y| x.position.total_cmp(&y.position));
        Some((items, lanes))
    }
}

fn place_recording(items: &mut Vec<Item>, f: &mut FixedLanes, mut new: Item) {
    let (s, e) = (new.position, new.end());
    let over = |i: &Item| i.position < e && i.end() > s;
    let first_playing = |f: &FixedLanes| f.lanes.iter().position(|l| l.plays).unwrap_or(0);
    let lane = match f.record_into.filter(|&k| (k as usize) < f.lanes.len()) {
        Some(k) => {
            f.lanes[k as usize].plays = true;
            k as usize
        }
        None => {
            let sounds_over = items.iter().any(|i| !i.muted && f.plays(i.lane) && over(i));
            let comping = f.auto_comp && f.comp_lane.is_some();
            if f.record == LaneRecord::Keep || !(sounds_over || comping) {
                first_playing(f)
            } else {
                let free = (!f.at_bottom).then(|| (0..f.lanes.len()).find(|&k| f.comp_lane != Some(k as u16) && !items.iter().any(|i| i.lane as usize == k && over(i)))).flatten();
                let k = free.unwrap_or_else(|| {
                    if f.lanes.len() < MAX_FIXED_LANES {
                        f.lanes.push(FixedLane::default());
                    }
                    f.lanes.len() - 1
                });
                if f.record == LaneRecord::Lanes {
                    f.solo(k);
                } else {
                    f.lanes[k].plays = true;
                }
                k
            }
        }
    };
    let mut kept = Vec::with_capacity(items.len() + 2);
    for i in items.drain(..) {
        if i.lane as usize == lane {
            kept.extend(i.cut(s, e).0);
        } else {
            kept.push(i);
        }
    }
    new.lane = lane as u16;
    kept.push(new);
    kept.sort_by(|a, b| a.position.total_cmp(&b.position));
    *items = kept;
    if let Some(c) = f.comp_lane.filter(|&c| f.auto_comp && c as usize != lane && (c as usize) < f.lanes.len()) {
        *items = crate::project::comped(items, lane as u16, c, (s, e));
        items.sort_by(|a, b| a.position.total_cmp(&b.position));
        f.add_comp((s, e), lane as u16);
        f.solo(c as usize);
    }
}

impl FixedLanes {
    /// How many lanes down `items` reach.
    pub fn filled(items: &[Item]) -> usize {
        items.iter().map(|i| i.lane as usize + 1).max().unwrap_or(0)
    }

    /// How many lanes are left once those at the bottom that items filled down to `was` and
    /// `after` leaves empty go, with auto removing on, or `None` when none go. The comp lane
    /// and the lane recording goes into stay, and so does the first; empty lanes added below
    /// what was filled stay too, so only lanes emptied by an edit go.
    pub fn emptied(&self, was: usize, after: &[Item]) -> Option<usize> {
        let now = Self::filled(after);
        if !self.auto_remove || was != self.lanes.len() || now >= was {
            return None;
        }
        let keep = [self.comp_lane, self.record_into].into_iter().flatten().map(|k| k as usize + 1).fold(now.max(1), usize::max);
        (keep < self.lanes.len()).then_some(keep)
    }

    /// The lane comps are made on: its own, or the top one.
    pub fn comp_on(&self) -> u16 {
        self.comp_lane.unwrap_or(0)
    }

    /// Note that the comp lane's span `a..b` now comes from `lane`, over any area there.
    pub fn add_comp(&mut self, (a, b): (f64, f64), lane: u16) {
        let mut out = Vec::with_capacity(self.comp.len() + 2);
        for c in self.comp.drain(..) {
            if c.end <= a || c.start >= b {
                out.push(c);
                continue;
            }
            if c.start < a {
                out.push(CompArea { end: a, ..c });
            }
            if c.end > b {
                out.push(CompArea { start: b, ..c });
            }
        }
        out.push(CompArea { start: a, end: b, lane });
        out.sort_by(|x, y| x.start.total_cmp(&y.start));
        self.comp = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Item, TrackId};

    fn track(items: &[(u16, f64, f64)]) -> Track {
        let mut t = Track::new(TrackId(1), "t", crate::project::Rgb(0));
        t.fixed_lanes = Some(FixedLanes::new(3));
        t.items = items.iter().map(|&(lane, at, len)| Item { lane, ..Item::audio("a.wav", at, len) }).collect();
        t
    }

    fn spans(t: &Track) -> Vec<(usize, f64, f64, f64, f64)> {
        t.heard(true).iter().map(|h| (h.index, h.item.position, h.item.end(), h.fades.0, h.fades.1)).collect()
    }

    #[test]
    fn later_lanes_mask_earlier_ones_through_their_fades() {
        let mut t = track(&[(0, 0.0, 10.0), (1, 2.0, 2.0), (2, 6.0, 2.0)]);
        assert_eq!(spans(&t).len(), 3, "without masking every lane plays whole");
        t.fixed_lanes.as_mut().unwrap().mask = true;
        assert_eq!(spans(&t), [(0, 0.0, 2.0, 0.0, 0.0), (0, 4.0, 6.0, 0.0, 0.0), (0, 8.0, 10.0, 0.0, 0.0), (1, 2.0, 4.0, 0.0, 0.0), (2, 6.0, 8.0, 0.0, 0.0)]);
        t.items[1].fade_in = 0.5;
        t.items[1].fade_out = 0.25;
        let got = spans(&t);
        assert_eq!(got[0], (0, 0.0, 2.5, 0.0, 0.5), "the masked item fades out as the masking one fades in");
        assert_eq!(got[1], (0, 3.75, 6.0, 0.25, 0.0), "and back in as it fades out");
        t.fixed_lanes.as_mut().unwrap().lanes[2].plays = false;
        assert_eq!(spans(&t).iter().filter(|s| s.0 == 0).count(), 2, "a lane that doesn't play masks nothing");
    }

    #[test]
    fn masking_never_silences_later_lanes_and_overlapping_maskers_merge() {
        let mut t = track(&[(2, 0.0, 4.0), (1, 1.0, 2.0), (0, 0.0, 8.0), (1, 3.0, 2.0)]);
        t.fixed_lanes.as_mut().unwrap().mask = true;
        let got = spans(&t);
        assert!(got.contains(&(0, 0.0, 4.0, 0.0, 0.0)), "the last lane plays whole: {got:?}");
        assert!(got.contains(&(3, 4.0, 5.0, 0.0, 0.0)), "the middle lane only where the last is silent: {got:?}");
        assert!(!got.iter().any(|s| s.0 == 1), "wholly under a later lane, it's silent: {got:?}");
        assert_eq!(got.iter().filter(|s| s.0 == 2).map(|s| (s.1, s.2)).collect::<Vec<_>>(), [(5.0, 8.0)]);
    }

    #[test]
    fn recording_over_playing_items_takes_a_new_lane_that_plays_alone() {
        let mut t = track(&[(0, 0.0, 4.0)]);
        t.fixed_lanes = Some(FixedLanes::new(1));
        let (items, f) = t.record_lanes(Item::audio("b.wav", 1.0, 2.0));
        assert_eq!(items.iter().map(|i| (i.lane, i.position)).collect::<Vec<_>>(), [(0, 0.0), (1, 1.0)]);
        assert_eq!(f.lanes.iter().map(|l| l.plays).collect::<Vec<_>>(), [false, true]);
        t.items = items;
        t.fixed_lanes = Some(f);
        let (items, f) = t.record_lanes(Item::audio("c.wav", 6.0, 1.0));
        assert_eq!(items.last().map(|i| i.lane), Some(1), "over nothing it goes in the lane that plays");
        assert_eq!(f.lanes.len(), 2);
    }

    #[test]
    fn loop_passes_each_take_a_lane_and_the_last_plays() {
        let mut t = track(&[]);
        t.fixed_lanes = Some(FixedLanes::new(1));
        let mut rec = Item::audio("p0.wav", 1.0, 2.0);
        rec.takes.push(crate::project::Take::audio("p1.wav"));
        rec.takes.push(crate::project::Take::audio("p2.wav"));
        let (items, f) = t.record_lanes(rec);
        assert_eq!(items.iter().map(|i| (i.lane, i.takes.len(), i.take().unwrap().name.as_str())).collect::<Vec<_>>(), [(0, 1, "p0"), (1, 1, "p1"), (2, 1, "p2")]);
        assert_eq!(f.lanes.iter().map(|l| l.plays).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn layers_first_free_lanes_and_a_chosen_lane() {
        let mut t = track(&[(0, 0.0, 4.0), (1, 5.0, 1.0)]);
        t.fixed_lanes.as_mut().unwrap().record = LaneRecord::Layers;
        let (items, f) = t.record_lanes(Item::audio("x.wav", 1.0, 1.0));
        assert_eq!(items.iter().find(|i| i.position == 1.0).map(|i| i.lane), Some(1), "lane 1 has room at 1 s");
        assert!(f.lanes.iter().all(|l| l.plays), "layers play together");
        t.fixed_lanes.as_mut().unwrap().at_bottom = true;
        let (_, f) = t.record_lanes(Item::audio("x.wav", 1.0, 1.0));
        assert_eq!(f.lanes.len(), 4, "at the bottom takes a new lane");
        t.fixed_lanes.as_mut().unwrap().record_into = Some(0);
        let (items, f) = t.record_lanes(Item::audio("y.wav", 1.0, 1.0));
        let lane0: Vec<(f64, f64)> = items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end())).collect();
        assert_eq!(lane0, [(0.0, 1.0), (1.0, 2.0), (2.0, 4.0)], "into lane 0, cutting what it covers");
        assert_eq!(f.lanes.len(), 3);
        t.fixed_lanes.as_mut().unwrap().record_into = None;
        t.fixed_lanes.as_mut().unwrap().record = LaneRecord::Keep;
        let (items, f) = t.record_lanes(Item::audio("z.wav", 1.0, 1.0));
        assert_eq!((items.iter().find(|i| i.take().unwrap().name == "z").unwrap().lane, f.lanes.len()), (0, 3));
    }

    #[test]
    fn a_recording_is_comped_onto_the_comp_lane_unless_auto_comping_is_off() {
        let mut t = track(&[(0, 0.0, 8.0), (1, 0.0, 8.0)]);
        let f = t.fixed_lanes.as_mut().unwrap();
        f.comp_lane = Some(0);
        f.solo(0);
        let (items, f) = t.record_lanes(Item::audio("new.wav", 2.0, 2.0));
        let new = items.iter().find(|i| i.take().unwrap().name == "new").unwrap().lane;
        assert_eq!(new, 2, "it records into a lane with room, not the comp lane");
        let comp: Vec<(f64, f64, &str)> = items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end(), i.take().unwrap().name.as_str())).collect();
        assert_eq!(comp, [(0.0, 2.0, "a"), (2.0, 4.0, "new"), (4.0, 8.0, "a")], "and is comped onto the comp lane");
        assert_eq!(f.comp.iter().map(|c| (c.start, c.end, c.lane)).collect::<Vec<_>>(), [(2.0, 4.0, 2)]);
        assert_eq!(f.lanes.iter().map(|l| l.plays).collect::<Vec<_>>(), [true, false, false], "the comp lane plays");
        t.fixed_lanes.as_mut().unwrap().auto_comp = false;
        let (items, f) = t.record_lanes(Item::audio("new.wav", 2.0, 2.0));
        assert_eq!(items.iter().filter(|i| i.lane == 0).count(), 1, "not comped");
        assert!(f.comp.is_empty());
    }

    #[test]
    fn lanes_an_edit_empties_at_the_bottom_go() {
        let t = track(&[(0, 0.0, 1.0), (2, 0.0, 1.0)]);
        let f = t.fixed_lanes.as_ref().unwrap();
        let was = FixedLanes::filled(&t.items);
        assert_eq!(f.emptied(was, &t.items[..1]), Some(1));
        assert_eq!(f.emptied(1, &t.items[..1]), None, "only lanes an edit empties");
        assert_eq!(FixedLanes { auto_remove: false, ..f.clone() }.emptied(was, &t.items[..1]), None);
        assert_eq!(FixedLanes { comp_lane: Some(1), ..f.clone() }.emptied(was, &t.items[..1]), Some(2), "the comp lane stays");
        assert_eq!(f.emptied(was, &[]), Some(1), "one lane stays");
    }

    #[test]
    fn swiping_comps_a_span_and_dragging_an_area_recomps() {
        let mut t = track(&[(1, 0.0, 8.0), (2, 0.0, 8.0)]);
        t.items[0].takes[0].name = "one".into();
        t.items[1].takes[0].name = "two".into();
        assert!(t.comp_area(0, (1.0, 2.0)).is_none(), "the comp lane doesn't comp onto itself");
        let (items, f) = t.comp_area(1, (2.0, 4.0)).unwrap();
        t.items = items;
        t.fixed_lanes = Some(f);
        let comp = |t: &Track| t.items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end(), i.take().unwrap().name.clone())).collect::<Vec<_>>();
        assert_eq!(comp(&t), [(2.0, 4.0, "one".to_string())]);
        assert!(t.plays(t.items.iter().find(|i| i.lane == 0).unwrap()), "the comp lane plays");
        let (items, f) = t.comp_area(2, (3.0, 6.0)).unwrap();
        t.items = items;
        t.fixed_lanes = Some(f);
        assert_eq!(comp(&t), [(2.0, 3.0, "one".to_string()), (3.0, 6.0, "two".to_string())], "a later swipe takes over");
        let (items, f) = t.recomp(1, CompArea { start: 4.0, end: 7.0, lane: 1 }).unwrap();
        t.items = items;
        t.fixed_lanes = Some(f);
        assert_eq!(comp(&t), [(2.0, 3.0, "one".to_string()), (4.0, 7.0, "one".to_string())], "moved and to another lane, the area recomps");
        let f = t.fixed_lanes.as_ref().unwrap();
        assert_eq!(f.comp.iter().map(|c| (c.start, c.end, c.lane)).collect::<Vec<_>>(), [(2.0, 3.0, 1), (4.0, 7.0, 1)]);
        let (items, f) = t.recomp(0, CompArea { start: 2.0, end: 2.0, lane: 1 }).unwrap();
        assert_eq!((items.iter().filter(|i| i.lane == 0).count(), f.comp.len()), (1, 1), "an empty area goes");
    }

    #[test]
    fn comp_areas_replace_what_they_cover() {
        let mut f = FixedLanes::new(3);
        f.add_comp((1.0, 3.0), 1);
        f.add_comp((2.0, 4.0), 2);
        f.add_comp((0.0, 1.5), 2);
        let got: Vec<(f64, f64, u16)> = f.comp.iter().map(|c| (c.start, c.end, c.lane)).collect();
        assert_eq!(got, [(0.0, 1.5, 2), (1.5, 2.0, 1), (2.0, 4.0, 2)]);
    }
}
