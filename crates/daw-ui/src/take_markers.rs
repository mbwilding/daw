//! Take markers, as REAPER's: marks inside a take, at moments of its source, so they move with
//! its sound. Added at the edit cursor (or play position) on the selected items, dragged along
//! the item, renamed with a double click and deleted from their right click menu.

use crate::app::State;
use crate::media::ItemRef;
use daw_core::project::TakeMarker;

impl State {
    /// Add a take marker at the play position or edit cursor to the playing take of each
    /// selected item it falls in, as REAPER's "Take markers: Add take marker at play position
    /// or edit cursor".
    pub fn add_take_marker(&mut self) {
        let at = self.now();
        let refs: Vec<ItemRef> = self.selected_items().into_iter().filter(|&r| self.item(r).is_some_and(|i| i.position <= at && at < i.end() && i.take().is_some())).collect();
        if refs.is_empty() {
            self.notice = Some("Put the edit cursor over a selected item to add a take marker".into());
            return;
        }
        self.change_items("Add take marker", &refs, |i| {
            let src = i.time_to_source(at);
            if let Some(t) = i.takes.get_mut(i.active_take) {
                let k = t.markers.partition_point(|m| m.at <= src);
                t.markers.insert(k, TakeMarker { at: src, name: String::new(), color: None });
            }
        });
    }

    /// Take every marker off the selected items' playing takes.
    pub fn delete_take_markers(&mut self) {
        let refs = self.selected_items();
        self.change_items("Delete take markers", &refs, |i| {
            if let Some(t) = i.takes.get_mut(i.active_take) {
                t.markers.clear();
            }
        });
    }

    /// Take marker `k` off item `r`'s playing take.
    pub fn delete_take_marker(&mut self, r: ItemRef, k: usize) {
        self.change_item("Delete take marker", r, |i| {
            if let Some(t) = i.takes.get_mut(i.active_take).filter(|t| k < t.markers.len()) {
                t.markers.remove(k);
            }
        });
    }

    /// Edit take marker `k`'s name on item `r`, in place.
    pub fn start_take_marker_rename(&mut self, r: ItemRef, k: usize, tx: &mut rune_ui::Tx) {
        let Some(name) = self.item(r).and_then(|i| i.take()).and_then(|t| t.markers.get(k)).map(|m| m.name.clone()) else { return };
        self.item = Some(r);
        self.rename = rune_ui::TextEdit::new(name);
        self.renaming_take_marker = Some((r, k));
        tx.focus("rename-take-marker", false);
    }

    pub fn finish_take_marker_rename(&mut self) {
        let Some((r, k)) = self.renaming_take_marker.take() else { return };
        let name = self.rename.text.trim().to_string();
        self.rename_take_marker(r, k, name);
    }

    pub fn rename_take_marker(&mut self, r: ItemRef, k: usize, name: String) {
        if self.item(r).and_then(|i| i.take()).and_then(|t| t.markers.get(k)).is_some_and(|m| m.name != name) {
            self.change_item("Rename take marker", r, |i| {
                if let Some(m) = i.takes.get_mut(i.active_take).and_then(|t| t.markers.get_mut(k)) {
                    m.name = name;
                }
            });
        }
    }
}

/// Item `item` with its playing take's marker `k` moved to `to` on the timeline, kept in order.
pub fn moved(item: &daw_core::Item, k: usize, to: f64) -> daw_core::Item {
    let mut next = item.clone();
    let src = item.time_to_source(to.clamp(item.position, item.end()));
    if let Some(t) = next.takes.get_mut(next.active_take)
        && k < t.markers.len()
    {
        let mut m = t.markers.remove(k);
        m.at = src;
        let j = t.markers.partition_point(|x| x.at <= src);
        t.markers.insert(j, m);
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{self, Cmd};

    #[test]
    fn take_markers_add_at_the_cursor_move_rename_and_delete() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let mut item = daw_core::Item::audio("take.wav", 2.0, 4.0);
        item.offset = 1.0;
        s.edit("Item", daw_core::Edit::SetItems { track: id, items: vec![item] });
        let r = ItemRef { track: id, index: 0 };
        s.item = Some(r);
        s.cursor = 3.0;
        assert_eq!(menus::run(&mut s, Cmd::parse("take-marker-add").unwrap()), menus::Ran::Done);
        let markers = |s: &State| s.item(r).unwrap().take().unwrap().markers.clone();
        assert_eq!(markers(&s).len(), 1);
        assert!((markers(&s)[0].at - 2.0).abs() < 1e-9, "a second into the item, its offset a second into the source");
        s.cursor = 5.0;
        s.add_take_marker();
        let next = moved(s.item(r).unwrap(), 1, 2.5);
        assert!((next.take().unwrap().markers[0].at - 1.5).abs() < 1e-9, "moved before the other, it's first");
        s.set_item("Move take marker", r, next);
        s.rename_take_marker(r, 1, "hit".into());
        assert_eq!(markers(&s)[1].name, "hit");
        assert!((s.item(r).unwrap().source_to_time(markers(&s)[1].at) - 3.0).abs() < 1e-9);
        s.delete_take_marker(r, 0);
        assert_eq!(markers(&s).len(), 1);
        assert_eq!(menus::run(&mut s, Cmd::parse("take-markers-delete").unwrap()), menus::Ran::Done);
        assert!(markers(&s).is_empty());
        s.undo();
        assert_eq!(markers(&s).len(), 1, "each is an undo step");
    }

    #[test]
    fn a_take_marker_drags_along_its_item_and_double_click_renames_it() {
        let mut s = State::new();
        s.add_track();
        s.snap = false;
        let id = s.project.tracks[0].id;
        let mut item = daw_core::Item::audio("take.wav", 0.0, 8.0);
        item.takes[0].markers.push(TakeMarker { at: 2.0, name: "verse".into(), color: None });
        s.edit("Item", daw_core::Edit::SetItems { track: id, items: vec![item] });
        let key = format!("take-marker-{}-0", s.project.tracks[0].items[0].id.0);
        let mut rt = crate::cursor::window(s);
        let b = crate::cursor::rect(&rt, &key);
        let (x, y) = (b[0] + 3.0, b[1] + b[3] / 2.0);
        rt.pointer_down(x, y);
        for k in 1..=8 {
            rt.pointer_move(x + k as f32 * 5.0, y);
            rt.frame(k as f64 * 0.016);
        }
        rt.pointer_up(x + 40.0, y);
        rt.frame(1.0);
        let mut at = 0.0;
        rt.update(|s, _| at = s.project.tracks[0].items[0].takes[0].markers[0].at);
        assert!(at > 2.0, "dragged right: {at}");
        let b = crate::cursor::rect(&rt, &key);
        let (x, y) = (b[0] + 3.0, b[1] + b[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(2.0);
        let mut renaming = None;
        rt.update(|s, _| renaming = s.renaming_take_marker);
        assert_eq!(renaming.map(|r| r.1), Some(0), "a double click renames it");
    }
}
