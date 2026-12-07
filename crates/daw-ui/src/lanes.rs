//! Fixed item lanes: a track's items kept on lanes one above another, of which the lanes chosen
//! play, and comping between them.

use crate::app::State;
use crate::media::ItemRef;
use daw_core::project::{FixedLanes, LaneRecord};
use daw_core::{Edit, TrackId};

/// One of a fixed lane track's switches from REAPER's lane settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneOption {
    AutoRemove,
    AutoComp,
    Big,
    HideButtons,
}

impl LaneOption {
    pub const ALL: [LaneOption; 4] = [LaneOption::AutoRemove, LaneOption::AutoComp, LaneOption::Big, LaneOption::HideButtons];

    pub fn key(self) -> &'static str {
        match self {
            LaneOption::AutoRemove => "auto-remove",
            LaneOption::AutoComp => "auto-comp",
            LaneOption::Big => "big",
            LaneOption::HideButtons => "hide-buttons",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LaneOption::AutoRemove => "Automatically remove empty lanes at bottom",
            LaneOption::AutoComp => "Automatically comp new recording",
            LaneOption::Big => "Big lanes",
            LaneOption::HideButtons => "Hide lane buttons",
        }
    }

    pub fn flag(self, f: &mut FixedLanes) -> &mut bool {
        match self {
            LaneOption::AutoRemove => &mut f.auto_remove,
            LaneOption::AutoComp => &mut f.auto_comp,
            LaneOption::Big => &mut f.big,
            LaneOption::HideButtons => &mut f.hide_buttons,
        }
    }

    pub fn get(self, f: &FixedLanes) -> bool {
        match self {
            LaneOption::AutoRemove => f.auto_remove,
            LaneOption::AutoComp => f.auto_comp,
            LaneOption::Big => f.big,
            LaneOption::HideButtons => f.hide_buttons,
        }
    }
}

impl State {
    /// Keep track `id`'s items on fixed lanes, or stop.
    pub fn toggle_fixed_lanes(&mut self, id: TrackId) {
        let Some(t) = self.project.track(id) else { return };
        let lanes = match t.fixed_lanes {
            Some(_) => None,
            None => Some(FixedLanes::new(t.items.iter().map(|i| i.lane as usize + 1).max().unwrap_or(1))),
        };
        let label = if lanes.is_some() { "Fixed item lanes" } else { "No fixed item lanes" };
        self.edit(label, Edit::FixedLanes { id, lanes });
    }

    /// Change track `id`'s fixed lanes with `f`.
    pub(crate) fn change_lanes(&mut self, label: &str, id: TrackId, f: impl FnOnce(&mut FixedLanes)) {
        let Some(mut lanes) = self.project.track(id).and_then(|t| t.fixed_lanes.clone()) else { return };
        f(&mut lanes);
        self.edit(label, Edit::FixedLanes { id, lanes: Some(lanes) });
    }

    /// Give track `id` another fixed lane at the bottom.
    pub fn add_fixed_lane(&mut self, id: TrackId) {
        self.change_lanes("Add item lane", id, |f| {
            if f.lanes.len() < daw_core::project::MAX_FIXED_LANES {
                f.lanes.push(Default::default());
            }
        });
    }

    /// Play lane `k` of track `id` alone, or with `add`, play it as well or stop playing it.
    pub fn play_fixed_lane(&mut self, id: TrackId, k: usize, add: bool) {
        self.change_lanes("Play item lane", id, |f| {
            if add {
                if let Some(l) = f.lanes.get_mut(k) {
                    l.plays = !l.plays;
                }
            } else {
                f.solo(k);
            }
        });
    }

    /// Mask earlier lanes with later ones on track `id`, or stop.
    pub fn toggle_lane_mask(&mut self, id: TrackId) {
        self.change_lanes("Lanes mask lanes above", id, |f| f.mask = !f.mask);
    }

    /// Turn lane option `o` of track `id` on or off.
    pub fn toggle_lane_option(&mut self, id: TrackId, o: LaneOption) {
        self.change_lanes(o.label(), id, |f| {
            let on = o.flag(f);
            *on = !*on;
        });
    }

    /// How far down its lanes each track that removes empty lanes has items, to compare with
    /// after an edit.
    pub(crate) fn lanes_filled(&self) -> Vec<(TrackId, usize)> {
        self.project.tracks.iter().filter(|t| t.fixed_lanes.as_ref().is_some_and(|f| f.auto_remove)).map(|t| (t.id, FixedLanes::filled(&t.items))).collect()
    }

    /// The edits that take away the lanes at the bottom of each track that items filled down to
    /// where `before` says and the project now leaves empty, where the track removes empty lanes.
    pub(crate) fn emptied_lanes(&self, before: &[(TrackId, usize)]) -> Vec<Edit> {
        before
            .iter()
            .filter_map(|&(id, was)| {
                let t = self.project.track(id)?;
                let f = t.fixed_lanes.as_ref()?;
                let keep = f.emptied(was, &t.items)?;
                let mut lanes = f.clone();
                lanes.lanes.truncate(keep);
                lanes.comp.retain(|c| (c.lane as usize) < keep);
                if !lanes.lanes.iter().any(|l| l.plays) {
                    lanes.lanes[0].plays = true;
                }
                Some(Edit::FixedLanes { id, lanes: Some(lanes) })
            })
            .collect()
    }

    /// Record new lanes at the bottom of track `id`, or in the first lane with room.
    pub fn toggle_lanes_at_bottom(&mut self, id: TrackId) {
        self.change_lanes("Record new lanes at the bottom", id, |f| f.at_bottom = !f.at_bottom);
    }

    /// What recording over items that play does on track `id`.
    pub fn set_lane_record(&mut self, id: TrackId, mode: LaneRecord) {
        self.change_lanes("Lane recording", id, |f| f.record = mode);
    }

    /// Record into lane `k` of track `id` whatever it overlaps, or with `None`, as `record` says.
    pub fn record_into_lane(&mut self, id: TrackId, k: Option<u16>) {
        self.change_lanes("Record into lane", id, |f| f.record_into = k.filter(|&k| (k as usize) < f.lanes.len()));
    }

    /// Move item `r` to the fixed lane `by` above (negative) or below its own.
    pub fn move_item_lane(&mut self, r: ItemRef, by: i32) {
        let Some(n) = self.project.track(r.track).and_then(|t| t.fixed_lanes.as_ref()).map(|f| f.lanes.len()) else { return };
        self.change_item("Move item to lane", r, |i| i.lane = (i.lane as i32 + by).clamp(0, n as i32 - 1) as u16);
    }

    /// Copy what item `r`'s lane holds in the time selection onto the track's comp lane (the
    /// top one unless it has another), over what was there, note the comp area, and play the
    /// comp lane alone.
    pub fn comp_from_lane(&mut self, r: ItemRef) {
        let Some((a, b)) = self.selection.filter(|(a, b)| b > a) else {
            self.notice = Some("Select a time range on an item's lane to comp it".into());
            return;
        };
        if let Some(from) = self.item(r).map(|i| i.lane) {
            self.comp_swipe(r.track, from, (a, b));
        }
    }

    /// Comp the span `a..b` of lane `from` onto track `id`'s comp lane, as a swipe across the
    /// lane's media does.
    pub fn comp_swipe(&mut self, id: TrackId, from: u16, span: (f64, f64)) {
        if let Some((items, lanes)) = self.project.track(id).and_then(|t| t.comp_area(from, span)) {
            self.edit("Comp from lane", Edit::Batch(vec![Edit::SetItems { track: id, items }, Edit::FixedLanes { id, lanes: Some(lanes) }]));
        }
    }

    /// Make track `id`'s comp area `k` cover `to` instead, recomping what it gives the comp lane.
    pub fn move_comp_area(&mut self, id: TrackId, k: usize, to: daw_core::project::CompArea) {
        if let Some((items, lanes)) = self.project.track(id).and_then(|t| t.recomp(k, to)) {
            self.edit("Move comp area", Edit::Batch(vec![Edit::SetItems { track: id, items }, Edit::FixedLanes { id, lanes: Some(lanes) }]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{self, Cmd};

    #[test]
    fn fixed_lanes_choose_what_plays_and_comp_onto_the_comp_lane() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.project.tracks[0].items.push(daw_core::Item::audio("take.wav", 1.0, 4.0));
        s.project.assign_item_ids();
        s.selected = Some(id);
        menus::run(&mut s, Cmd::FixedLanes);
        assert_eq!(s.project.tracks[0].fixed_lanes.as_ref().map(|f| f.lanes.len()), Some(1));
        menus::run(&mut s, Cmd::LaneAdd);
        let r = ItemRef { track: id, index: 0 };
        s.item = Some(r);
        menus::run(&mut s, Cmd::ItemLane(1));
        assert_eq!(s.project.tracks[0].items[0].lane, 1);
        menus::run(&mut s, Cmd::ItemLane(1));
        assert_eq!(s.project.tracks[0].items[0].lane, 1, "there's no lane below the last");
        s.selection = Some((2.0, 3.0));
        menus::run(&mut s, Cmd::CompLane);
        let t = &s.project.tracks[0];
        let comp: Vec<(u16, f64, f64)> = t.items.iter().map(|i| (i.lane, i.position, i.length)).collect();
        assert_eq!(comp, [(1, 1.0, 4.0), (0, 2.0, 1.0)]);
        assert!(t.plays(&t.items[1]) && !t.plays(&t.items[0]), "the comp lane plays alone");
        let f = t.fixed_lanes.as_ref().unwrap();
        assert_eq!((f.comp_lane, f.comp.iter().map(|c| (c.start, c.end, c.lane)).collect::<Vec<_>>()), (Some(0), vec![(2.0, 3.0, 1)]), "the comp area is kept");
        assert_ne!(t.items[1].id, t.items[0].id);
        s.play_fixed_lane(id, 1, true);
        assert!(s.project.tracks[0].fixed_lanes.as_ref().unwrap().lanes.iter().all(|l| l.plays));
        s.play_fixed_lane(id, 1, false);
        assert_eq!(s.project.tracks[0].fixed_lanes.as_ref().unwrap().lanes.iter().map(|l| l.plays).collect::<Vec<_>>(), [false, true]);
        s.undo();
        s.undo();
        s.undo();
        assert_eq!(s.project.tracks[0].items.len(), 1, "the comp is one step");
        menus::run(&mut s, Cmd::FixedLanes);
        assert!(s.project.tracks[0].fixed_lanes.is_none());
    }

    #[test]
    fn lanes_emptied_at_the_bottom_go_in_the_same_step_and_options_toggle() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.edit("Lanes", Edit::FixedLanes { id, lanes: Some(FixedLanes::new(3)) });
        s.edit("Items", Edit::SetItems { track: id, items: vec![daw_core::Item::audio("a.wav", 0.0, 1.0), daw_core::Item { lane: 2, ..daw_core::Item::audio("b.wav", 2.0, 1.0) }] });
        s.selected = Some(id);
        let r = ItemRef { track: id, index: 1 };
        let lanes = |s: &State| s.project.tracks[0].fixed_lanes.as_ref().unwrap().lanes.len();
        s.move_item_lane(r, -1);
        assert_eq!(lanes(&s), 2, "the emptied bottom lane goes");
        s.undo();
        assert_eq!((lanes(&s), s.project.tracks[0].items[1].lane), (3, 2), "one undo step brings both back");
        menus::run(&mut s, Cmd::parse("lane-option-auto-remove").unwrap());
        s.move_item_lane(r, -1);
        assert_eq!(lanes(&s), 3, "with auto removing off the lane stays");
        menus::run(&mut s, Cmd::LaneAdd);
        assert_eq!(lanes(&s), 4, "an empty lane added stays");
        for o in ["big", "hide-buttons", "auto-comp"] {
            menus::run(&mut s, Cmd::parse(&format!("lane-option-{o}")).unwrap());
        }
        let f = s.project.tracks[0].fixed_lanes.as_ref().unwrap();
        assert!(!f.big && f.hide_buttons && !f.auto_comp && !f.auto_remove);
    }

    #[test]
    fn dropping_a_reaper_project_opens_it() {
        let dir = daw_core::scratch::path("daw-drop");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.rpp");
        std::fs::write(&path, "<REAPER_PROJECT 0.1 \"7.0/win64\" 0\n<TRACK\nNAME Dropped\n>\n>\n").unwrap();
        let mut s = State::new();
        assert!(crate::media::droppable(&path) && crate::media::droppable(std::path::Path::new("a.daw")) && crate::media::droppable(std::path::Path::new("a.wav")));
        s.drop_files(std::slice::from_ref(&path), None, 0.0);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.project.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Dropped"]);
        assert!(s.path.is_none(), "it opens as a new project");
    }
}
