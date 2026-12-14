//! REAPER's clipboard and the item actions beside it: copy, cut and paste items or tracks, select all, split at the time selection, set the loop's ends and mute by focus.

use crate::app::State;
use crate::media::ItemRef;
use daw_core::ripple::Gap;
use daw_core::{Edit, Item, ItemId, Source, Track, TrackId};

/// A copied item: how many tracks below the first it was, how long after the earliest it
/// started, and the item.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Copied {
    row: usize,
    after: f64,
    item: Item,
}

impl State {
    fn publish_selection(&mut self) {
        self.clipboard.publish(crate::clipboard::ARRANGE, (&self.item_clipboard, &self.track_clipboard), &mut self.notice);
    }

    /// REAPER's copy, cut and paste: items while any are selected, the selected tracks while
    /// none are.
    pub fn copy_focused(&mut self) {
        if self.automation_focus().is_some() {
            return self.copy_points(false);
        }
        if self.item.is_some() {
            self.copy_items();
            return;
        }
        let ids = self.selected_tracks();
        self.capture_plugins();
        let tracks: Vec<Track> = self.project.tracks.iter().filter(|t| ids.contains(&t.id)).cloned().collect();
        if !tracks.is_empty() {
            self.track_clipboard = tracks;
            self.item_clipboard.clear();
            self.publish_selection();
        }
    }

    pub fn cut_focused(&mut self) {
        if self.automation_focus().is_some() {
            return self.copy_points(true);
        }
        if self.item.is_some() {
            return self.cut_items();
        }
        let ids = self.selected_tracks();
        self.copy_focused();
        let depth = self.history.depth();
        for &id in &ids {
            self.delete_track(id);
        }
        self.history.squash(depth, if ids.len() > 1 { "Cut tracks" } else { "Cut track" });
    }

    pub fn paste_focused(&mut self) {
        if let Some(lane) = self.automation_focus() {
            return self.paste_points(lane, self.cursor);
        }
        match self.clipboard.read::<(Vec<Copied>, Vec<Track>)>(crate::clipboard::ARRANGE) {
            Ok(Some((items, tracks))) => {
                if items.iter().any(|c| c.row > 65535 || !c.after.is_finite()) {
                    self.notice = Some("Invalid clipboard layout".into());
                    return;
                }
                self.item_clipboard = items;
                self.track_clipboard = tracks;
                self.clipboard.foreign_tracks = true;
            }
            Err(e) => { self.notice = Some(format!("Couldn't paste: {e}")); return }
            Ok(None) => {}
        }
        if self.track_clipboard.is_empty() {
            return self.paste_items();
        }
        let index = self.selected.and_then(|id| self.project.index_of(id)).map_or(self.project.tracks.len(), |i| i + 1);
        let picked: Vec<&Track> = self.track_clipboard.iter().collect();
        let (edit, copies) = Edit::paste_tracks(&self.project, &picked, index, self.clipboard.foreign_tracks);
        self.edit(if copies.len() > 1 { "Paste tracks" } else { "Paste track" }, edit);
        self.select_tracks(&copies);
    }

    pub fn copy_items(&mut self) -> bool {
        let ids: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        let ids = self.grouped_items(&ids);
        let found: Vec<(usize, &Item)> = self.project.tracks.iter().enumerate().flat_map(|(k, t)| t.items.iter().filter(|i| ids.contains(&i.id)).map(move |i| (k, i))).collect();
        let (Some(top), Some(start)) = (found.iter().map(|f| f.0).min(), found.iter().map(|f| f.1.position).reduce(f64::min)) else { return false };
        self.item_clipboard = found.into_iter().map(|(k, i)| Copied { row: k - top, after: i.position - start, item: i.clone() }).collect();
        self.track_clipboard.clear();
        self.publish_selection();
        true
    }

    pub fn cut_items(&mut self) {
        if self.copy_items() {
            self.delete_items();
        }
    }

    /// Paste at the edit cursor from the selected track down, adding tracks where they run
    /// out, and leave the cursor after them.
    pub fn paste_items(&mut self) {
        if self.item_clipboard.is_empty() {
            return;
        }
        let first = self.selected.and_then(|id| self.project.index_of(id)).unwrap_or(0);
        let at = self.cursor;
        let span = self.item_clipboard.iter().map(|c| c.after + c.item.length).fold(0.0, f64::max);
        let newest = self.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.group)).max().unwrap_or(0);
        let mut groups = Vec::new();
        let rows = first + self.item_clipboard.iter().map(|c| c.row).max().unwrap_or(0) + 1;
        let mut edits = Vec::new();
        let mut ids: Vec<TrackId> = self.project.tracks.iter().map(|t| t.id).collect();
        for (k, index) in (ids.len()..rows).enumerate() {
            let mut track = self.fresh_track(k);
            track.id = TrackId(self.project.next_id + k as u64);
            ids.push(track.id);
            edits.push(Edit::InsertTrack { index, track: Box::new(track) });
        }
        let added = edits.len();
        let mut gaps: Vec<(TrackId, Option<u16>, Gap)> = Vec::new();
        let mut placed: Vec<TrackId> = Vec::new();
        for c in &self.item_clipboard {
            let id = ids[first + c.row];
            let there: &[Item] = self.project.track(id).map_or(&[], |t| &t.items);
            let mut item = c.item.clone();
            item.id = ItemId(0);
            item.position = at + c.after;
            for take in &mut item.takes {
                if let Source::Midi { pool, .. } = &mut take.source { *pool = None; }
                daw_core::container::visit_mut(&mut take.fx, &mut |fx| {
                    if self.clipboard.foreign_tracks { fx.sidechain = None; }
                    if let Some(p) = &mut fx.plugin { *p = p.duplicate(); }
                });
            }
            if item.group != 0 {
                let k = groups.iter().position(|&g| g == item.group).unwrap_or_else(|| {
                    groups.push(item.group);
                    groups.len() - 1
                });
                item.group = newest + 1 + k as u64;
            }
            let before = placed.iter().filter(|&&p| p == id).count();
            let index = there.partition_point(|i| i.position <= item.position) + before;
            placed.push(id);
            if self.project.track(id).is_some() && !gaps.iter().any(|g| g.0 == id) {
                gaps.push((id, None, Gap::Shift { at, by: span }));
            }
            edits.push(Edit::InsertItem { track: id, index, item: Box::new(item) });
        }
        let before = self.project.next_id;
        self.ripple_edit(if edits.len() - added > 1 { "Paste items" } else { "Paste item" }, Edit::Batch(edits), &gaps, &[]);
        let copies: Vec<ItemId> = self.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).filter(|id| id.0 >= before).collect();
        self.pick_only(copies);
        self.seek_edit_cursor(at + span);
    }

    pub fn select_all_items(&mut self) {
        let all = self.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).collect();
        self.pick_only(all);
    }

    fn pick_only(&mut self, ids: Vec<ItemId>) {
        self.item = ids.last().and_then(|&id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
        self.picked_items = if ids.len() > 1 { ids } else { Vec::new() };
    }

    /// Move the edit cursor, leaving playback where it is.
    fn seek_edit_cursor(&mut self, secs: f64) {
        if self.playing {
            (self.cursor, self.cursor_apart) = (secs, true);
        } else {
            self.seek(secs);
        }
    }

    /// REAPER's "Split items at time selection": the selected items, or every item when none
    /// is selected.
    pub fn split_at_selection(&mut self) {
        let Some((a, b)) = self.selection else {
            self.notice = Some("Make a time selection to split at".into());
            return;
        };
        let picked: Vec<ItemId> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        let picked = self.grouped_items(&picked);
        let mut edits = Vec::new();
        for t in &self.project.tracks {
            let mut items = Vec::with_capacity(t.items.len());
            for i in &t.items {
                if !picked.is_empty() && !picked.contains(&i.id) {
                    items.push(i.clone());
                    continue;
                }
                let mut rest = i.clone();
                for at in [a, b] {
                    if let Some((left, right)) = rest.split(at) {
                        items.push(left);
                        rest = right;
                    }
                }
                items.push(rest);
            }
            if items.len() > t.items.len() {
                edits.push(Edit::SetItems { track: t.id, items });
            }
        }
        if edits.is_empty() {
            self.notice = Some("No items cross the selection's edges".into());
            return;
        }
        self.edit("Split at selection", Edit::Batch(edits));
        self.item = None;
        self.picked_items.clear();
    }

    /// REAPER's "Loop points: Set start point" and "Set end point", at the playhead while
    /// playing and the edit cursor otherwise. With no other end yet, the loop is a bar long.
    pub fn set_loop_end(&mut self, end: bool) {
        let at = match self.engine.as_mut().filter(|_| self.playing) {
            Some(e) => e.secs(),
            None => self.cursor,
        };
        let (a, b) = self.project.loop_range;
        let bar = self.project.tempo.bar_start(self.project.tempo.to_bars(at) + 1.0) - self.project.tempo.bar_start(self.project.tempo.to_bars(at));
        let range = match end {
            false => (at, if b > at { b } else { at + bar }),
            true => (if a < at && b > a { a } else { (at - bar).max(0.0) }, at),
        };
        self.set_loop(Some(range));
    }

    /// REAPER's "Toggle items/tracks mute (depending on focus)".
    pub fn mute_focused(&mut self) {
        let items = self.selected_items();
        if let Some(muted) = items.first().and_then(|&r| self.item(r)).map(|i| !i.muted) {
            self.change_items(if muted { "Mute items" } else { "Unmute items" }, &items, |i| i.muted = muted);
        } else if let Some(id) = self.selected {
            self.toggle_track(id, "Mute");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(s: &State) -> usize {
        s.project.tracks.iter().map(|t| t.items.len()).sum()
    }

    #[test]
    fn items_copy_paste_and_cut_at_the_edit_cursor() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.select_all_items();
        let n = count(&s);
        assert_eq!(s.selected_items().len(), n);
        assert!(s.copy_items());
        s.selected = Some(s.project.tracks[0].id);
        s.seek(100.0);
        s.paste_items();
        assert_eq!(count(&s), 2 * n);
        assert!(s.cursor > 100.0, "the cursor ends up after them");
        s.cut_items();
        assert_eq!(count(&s), n, "cut takes the pasted ones back out");
        s.paste_items();
        assert_eq!(count(&s), 2 * n, "and keeps them to paste");
    }

    #[test]
    fn pasting_below_the_last_track_adds_tracks_and_tracks_copy_too() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let tracks = s.project.tracks.len();
        s.select_all_items();
        s.copy_focused();
        s.selected = Some(s.project.tracks[tracks - 1].id);
        let n = count(&s);
        s.paste_focused();
        assert!(s.project.tracks.len() > tracks);
        assert_eq!(count(&s), 2 * n);
        s.undo();
        assert_eq!((s.project.tracks.len(), count(&s)), (tracks, n), "one step");
        s.click_track(s.project.tracks[0].id, Default::default());
        s.copy_focused();
        s.paste_focused();
        assert_eq!(s.project.tracks.len(), tracks + 1);
        assert_eq!(s.project.tracks[1].name, s.project.tracks[0].name);
        s.cut_focused();
        assert_eq!(s.project.tracks.len(), tracks);
        let two = [s.project.tracks[0].id, s.project.tracks[1].id];
        s.select_tracks(&two);
        s.cut_focused();
        s.undo();
        assert_eq!(s.project.tracks.len(), tracks, "cutting several is one step");
    }

    #[test]
    fn splitting_at_the_selection_cuts_both_edges_and_loop_points_follow_the_cursor() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let n = count(&s);
        let first = s.project.tracks[0].items[0].clone();
        s.set_selection(Some((first.position + 1.0, first.position + 2.0)));
        (s.item, s.picked_items) = (Some(ItemRef { track: s.project.tracks[0].id, index: 0 }), Vec::new());
        s.split_at_selection();
        assert_eq!(count(&s), n + 2);
        s.set_loop(None);
        s.seek(4.0);
        s.set_loop_end(false);
        s.seek(5.0);
        s.set_loop_end(true);
        assert_eq!(s.project.loop_range, (4.0, 5.0));
    }
}
