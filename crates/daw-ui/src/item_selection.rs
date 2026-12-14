//! Picking several items, as Reaper does: Ctrl click adds or takes one away, Shift click takes
//! every item between the last one clicked and this one, across the tracks between. The picked
//! items move, copy, delete and duplicate together. Item groups and the media edit leads of
//! track groups pick and edit their items together, unless grouping is off.

use crate::app::State;
use crate::media::ItemRef;
use daw_core::ripple::Gap;
use daw_core::{Edit, Item, ItemId, TrackId};
use rune_ui::Mods;

impl State {
    /// Every picked item: the one last clicked and any picked with it.
    pub fn selected_items(&self) -> Vec<ItemRef> {
        let Some(r) = self.item else { return Vec::new() };
        let lead = self.item(r).map(|i| i.id);
        if !lead.is_some_and(|id| self.picked_items.contains(&id)) {
            return vec![r];
        }
        self.picked_items.iter().filter_map(|&id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index }).collect()
    }

    pub fn item_selected(&self, r: ItemRef) -> bool {
        self.item == Some(r) || self.item(r).is_some_and(|i| self.picked_items.contains(&i.id)) && self.selected_items().len() > 1
    }

    /// The items an edit to `ids` reaches: `ids` first, then with grouping on, the rest of their
    /// item groups and the items lined up with them on the tracks they lead in media edits.
    pub fn grouped_items(&self, ids: &[ItemId]) -> Vec<ItemId> {
        if self.settings.no_item_grouping { ids.to_vec() } else { daw_core::group::linked_items(&self.project, ids, self.settings.media_match) }
    }

    /// The edits making the change from `old` to `new` to every other item it reaches, by
    /// [`daw_core::group::mirror`].
    pub fn mirrored(&self, old: &Item, new: &Item) -> Vec<Edit> {
        if self.settings.no_item_grouping {
            return Vec::new();
        }
        let ids = self.grouped_items(&[old.id]);
        ids.iter().skip(1).filter_map(|&id| {
            let (track, index) = self.project.find_item(id)?;
            let t = self.project.track(track)?;
            let other = t.items.get(index)?;
            let lanes = t.fixed_lanes.as_ref().map(|f| f.lanes.len());
            let next = daw_core::group::mirror(old, new, other, lanes);
            (next != *other).then(|| Edit::set_item(&self.project, track, index, next)).flatten()
        }).collect()
    }

    /// Put the picked items in an item group of their own.
    pub fn group_items(&mut self) {
        let ids: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        match Edit::group_items(&self.project, &ids) {
            Some(e) => self.edit("Group items", e),
            None => self.notice = Some("Pick two or more items to group them".into()),
        }
    }

    /// Take the picked items out of their item groups.
    pub fn ungroup_items(&mut self) {
        let ids: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r)).filter(|i| i.group != 0).map(|i| i.id).collect();
        if !ids.is_empty() {
            self.edit("Remove items from group", Edit::GroupItems { ids, group: 0 });
        }
    }

    /// Pick every item in the picked items' groups.
    pub fn select_item_groups(&mut self) {
        let ids: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        let groups: Vec<u64> = ids.iter().filter_map(|&id| self.project.find_item(id)).filter_map(|(t, k)| self.project.track(t)?.items.get(k)).map(|i| i.group).filter(|&g| g != 0).collect();
        let mut all = ids;
        all.extend(self.project.tracks.iter().flat_map(|t| &t.items).filter(|i| groups.contains(&i.group) && !all.contains(&i.id)).map(|i| i.id).collect::<Vec<_>>());
        let lead = self.item.and_then(|r| self.item(r)).map(|i| i.id);
        self.picked_items = if all.len() > 1 { all } else { Vec::new() };
        self.item = lead.and_then(|id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
    }

    /// A click on item `r` with `mods`, as tracks and notes take one.
    pub fn click_item(&mut self, r: ItemRef, mods: Mods) {
        self.points = None;
        let Some(id) = self.item(r).map(|i| i.id) else { return };
        self.marks_picked.clear();
        let mut now: Vec<ItemId> = self.selected_items().iter().filter_map(|&x| self.item(x).map(|i| i.id)).collect();
        if mods.shift
            && let Some(from) = self.item.and_then(|x| self.item(x).map(|i| (x.track, i.position, i.end())))
            && let Some(to) = self.item(r).map(|i| (r.track, i.position, i.end()))
        {
            let rows = crate::views::shown(&self.project);
            let (Some(a), Some(b)) = (rows.iter().position(|&t| t == from.0), rows.iter().position(|&t| t == to.0)) else { return };
            let (t0, t1) = (from.1.min(to.1), from.2.max(to.2));
            if !mods.cmd {
                now.clear();
            }
            for &track in &rows[a.min(b)..=a.max(b)] {
                let Some(t) = self.project.track(track) else { continue };
                now.extend(t.items.iter().filter(|i| i.position < t1 && i.end() > t0 && !now.contains(&i.id)).map(|i| i.id).collect::<Vec<_>>());
            }
            if !now.contains(&id) {
                now.push(id);
            }
        } else if mods.cmd {
            let with = self.grouped_items(&[id]);
            if now.contains(&id) {
                now.retain(|x| !with.contains(x));
            } else {
                now.extend(with.into_iter().filter(|x| !now.contains(x)).collect::<Vec<_>>());
            }
        } else {
            now = self.grouped_items(&[id]);
        }
        let lead = if now.contains(&id) { Some(id) } else { now.last().copied() };
        self.item = lead.and_then(|x| self.project.find_item(x)).map(|(track, index)| ItemRef { track, index });
        if let Some(r) = self.item {
            self.selected = Some(r.track);
        }
        self.picked_items = if now.len() > 1 { now } else { Vec::new() };
    }

    /// Select every item on track `id` as REAPER's track control panel double click `act`
    /// does: only them, adding them, or toggling them.
    pub fn track_items_double(&mut self, id: TrackId, act: crate::mouse::Act) {
        use crate::mouse::Act;
        let Some(t) = self.project.track(id) else { return };
        let on: Vec<ItemId> = t.items.iter().map(|i| i.id).collect();
        let mut now: Vec<ItemId> = self.selected_items().iter().filter_map(|&x| self.item(x).map(|i| i.id)).collect();
        match act {
            Act::TrackItems => now = on,
            Act::TrackItemsAdd => now.extend(on.into_iter().filter(|i| !now.contains(i)).collect::<Vec<_>>()),
            Act::TrackItemsToggle => {
                for i in on {
                    match now.iter().position(|&x| x == i) {
                        Some(k) => {
                            now.remove(k);
                        }
                        None => now.push(i),
                    }
                }
            }
            _ => return,
        }
        self.pick_items(&now);
        self.selected = Some(id);
    }

    /// Leave no item selected.
    pub fn deselect_items(&mut self) {
        self.item = None;
        self.picked_items.clear();
    }

    /// Pick items `ids`, as Ctrl-clicking each in turn does; the last leads.
    pub fn pick_items(&mut self, ids: &[ItemId]) {
        let found: Vec<ItemId> = ids.iter().copied().filter(|&id| self.project.find_item(id).is_some()).collect();
        self.item = found.last().and_then(|&id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
        if let Some(r) = self.item {
            self.selected = Some(r.track);
        }
        self.picked_items = if found.len() > 1 { found } else { Vec::new() };
    }

    /// Where each picked item goes when they all move by `secs` along the timeline and `rows`
    /// down the tracks of `list`, kept to its first and last: the item, its track and its start.
    pub fn item_moves(&self, secs: f64, rows: isize, list: &[TrackId]) -> Vec<(ItemRef, TrackId, f64)> {
        self.selected_items()
            .into_iter()
            .filter_map(|r| {
                let i = self.item(r)?;
                let row = list.iter().position(|&t| t == r.track)? as isize;
                let to = list[(row + rows).clamp(0, list.len() as isize - 1) as usize];
                Some((r, to, (i.position + secs).max(0.0)))
            })
            .collect()
    }

    /// Move, or copy when `copy`, every picked item by `secs` along the timeline, `rows` down
    /// the tracks of `list` and `lanes` down its track's fixed lanes, as one step.
    pub fn move_items(&mut self, secs: f64, rows: isize, lanes: i32, copy: bool, list: &[TrackId]) {
        let moves: Vec<(ItemId, TrackId, f64, i32)> = self.item_moves(secs, rows, list).into_iter().filter_map(|(r, to, at)| Some((self.item(r)?.id, to, at, lanes))).collect();
        let lead = self.item.and_then(|r| self.item(r)).map(|i| i.id);
        if let Some(edit) = Edit::move_items_lanes(&self.project, &moves, copy) {
            let mut shifts: Vec<(TrackId, f64, f64)> = Vec::new();
            for &(id, to, at, _) in &moves {
                let Some((track, index)) = self.project.find_item(id) else { continue };
                let Some(i) = self.project.track(track).and_then(|t| t.items.get(index)) else { continue };
                let shift = if copy { (to, at, i.length) } else { (track, i.position, at - i.position) };
                match shifts.iter_mut().find(|g| g.0 == shift.0) {
                    Some(g) if shift.1 < g.1 => *g = shift,
                    Some(_) => {}
                    None => shifts.push(shift),
                }
            }
            let gaps: Vec<(TrackId, Option<u16>, Gap)> = shifts.into_iter().map(|(t, at, by)| (t, None, Gap::Shift { at, by })).collect();
            let placed: Vec<ItemId> = if copy { Vec::new() } else { moves.iter().map(|m| m.0).collect() };
            self.ripple_edit(if copy { "Copy items" } else { "Move items" }, edit, &gaps, &placed);
            if !copy {
                self.item = lead.and_then(|id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
            }
        }
    }

    pub fn delete_items(&mut self) {
        let ids: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        let ids = self.grouped_items(&ids);
        if let Some(edit) = Edit::remove_items(&self.project, &ids) {
            let gaps = daw_core::ripple::cuts(&self.project, &ids);
            self.ripple_edit(if ids.len() > 1 { "Delete items" } else { "Delete item" }, edit, &gaps, &[]);
            self.item = None;
            self.picked_items.clear();
        }
    }

    /// Copy the picked items to right after the last of them ends, as a block, and pick the copies.
    pub fn duplicate_items(&mut self) {
        let picked = self.selected_items();
        let spans: Vec<(f64, f64)> = picked.iter().filter_map(|&r| self.item(r).map(|i| (i.position, i.end()))).collect();
        let (Some(start), Some(end)) = (spans.iter().map(|s| s.0).reduce(f64::min), spans.iter().map(|s| s.1).reduce(f64::max)) else { return };
        let moves: Vec<(ItemId, TrackId, f64)> = picked.iter().filter_map(|&r| self.item(r).map(|i| (i.id, r.track, i.position + end - start))).collect();
        let before = self.project.next_id;
        if let Some(edit) = Edit::move_items(&self.project, &moves, true) {
            let mut gaps: Vec<(TrackId, Option<u16>, Gap)> = Vec::new();
            for &(_, track, _) in &moves {
                if !gaps.iter().any(|g| g.0 == track) {
                    gaps.push((track, None, Gap::Shift { at: end, by: end - start }));
                }
            }
            self.ripple_edit("Duplicate items", edit, &gaps, &[]);
            let copies: Vec<ItemId> = self.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).filter(|id| id.0 >= before && daw_core::sync::peer_of(id.0) == daw_core::sync::peer_of(before)).collect();
            self.item = copies.last().and_then(|&id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
            self.picked_items = if copies.len() > 1 { copies } else { Vec::new() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_pick_with_ctrl_and_shift_then_move_duplicate_and_delete_together() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let at = |s: &State, k: usize| ItemRef { track: s.project.tracks[k].id, index: 0 };
        let ctrl = Mods { cmd: true, ctrl: true, ..Mods::default() };
        s.click_item(at(&s, 0), Mods::default());
        s.click_item(at(&s, 2), ctrl);
        assert_eq!(s.selected_items().len(), 2, "Ctrl adds");
        s.click_item(at(&s, 0), ctrl);
        assert_eq!(s.selected_items(), [at(&s, 2)], "Ctrl takes away");
        s.click_item(at(&s, 0), Mods { shift: true, ..Mods::default() });
        let run = s.selected_items();
        assert!(run.len() >= 3 && run.iter().any(|r| r.track == s.project.tracks[1].id), "Shift takes the tracks between: {run:?}");
        let before: Vec<(TrackId, f64)> = run.iter().map(|&r| (r.track, s.item(r).unwrap().position)).collect();
        s.move_items(1.0, 0, 0, false, &crate::views::shown(&s.project));
        let after: Vec<f64> = s.selected_items().iter().map(|&r| s.item(r).unwrap().position).collect();
        assert_eq!(after.len(), before.len());
        assert!(before.iter().zip(&after).all(|(b, a)| (a - b.1 - 1.0).abs() < 1e-9), "{before:?} {after:?}");
        s.undo();
        let count = |s: &State| s.project.tracks.iter().map(|t| t.items.len()).sum::<usize>();
        let n = count(&s);
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::DuplicateItem(false));
        assert_eq!(count(&s), n + run.len(), "Ctrl+D copies them all");
        assert_eq!(s.selected_items().len(), run.len(), "and picks the copies");
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::DeleteSelected);
        assert_eq!(count(&s), n, "Delete takes the copies away");
    }
}
