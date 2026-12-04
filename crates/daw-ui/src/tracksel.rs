//! Selecting several tracks, as REAPER does: Ctrl (⌘ on macOS) adds or removes one, Shift
//! takes the run from the last one clicked. Muting, soloing, arming or monitoring one of them
//! does all of them, and moving one's fader or pan moves the rest by as much.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::{Edit, TrackId};
use rune_ui::Mods;

impl State {
    /// Every selected track, in project order: the last one clicked and any picked with it.
    pub fn selected_tracks(&self) -> Vec<TrackId> {
        let Some(sel) = self.selected else { return Vec::new() };
        if !self.picked.contains(&sel) {
            return vec![sel];
        }
        self.project.tracks.iter().map(|t| t.id).filter(|id| self.picked.contains(id)).collect()
    }

    pub fn track_selected(&self, id: TrackId) -> bool {
        self.selected == Some(id) || (self.selected.is_some_and(|s| self.picked.contains(&s)) && self.picked.contains(&id))
    }

    /// The tracks a change to `id` reaches: every selected track when `id` is one of them.
    pub fn group_of(&self, id: TrackId) -> Vec<TrackId> {
        let sel = self.selected_tracks();
        if sel.len() > 1 && sel.contains(&id) { sel } else { vec![id] }
    }

    /// Select tracks exactly, the last of them taking the keys and menus.
    pub fn select_tracks(&mut self, ids: &[TrackId]) {
        self.picked = ids.iter().copied().filter(|&id| self.project.track(id).is_some()).collect();
        self.selected = self.picked.last().copied();
        if self.picked.len() < 2 {
            self.picked.clear();
        }
        self.item = None;
    }

    /// A click on track `id` with `mods` held.
    pub fn click_track(&mut self, id: TrackId, mods: Mods) {
        self.item = None;
        if mods.shift
            && let Some(from) = self.selected
        {
            let rows = crate::views::shown(&self.project);
            let (Some(a), Some(b)) = (rows.iter().position(|&r| r == from), rows.iter().position(|&r| r == id)) else { return self.select_tracks(&[id]) };
            let mut run: Vec<TrackId> = rows[a.min(b)..=a.max(b)].to_vec();
            if mods.cmd {
                run.retain(|r| !self.selected_tracks().contains(r));
                run.splice(0..0, self.selected_tracks());
            }
            run.retain(|&r| r != id);
            run.push(id);
            self.picked = run;
            self.selected = Some(id);
            return;
        }
        if mods.cmd {
            let mut now = self.selected_tracks();
            if let Some(k) = now.iter().position(|&r| r == id) {
                now.remove(k);
            } else {
                now.push(id);
            }
            let last = if now.contains(&id) { Some(id) } else { now.last().copied() };
            self.picked = now;
            self.selected = last;
            if let Some(l) = last {
                self.picked.retain(|&r| r != l);
                self.picked.push(l);
            }
            if self.picked.len() < 2 {
                self.picked.clear();
            }
            return;
        }
        self.picked.clear();
        self.selected = Some(id);
    }

    /// Turn mute, solo, arm or monitoring of `id` over, and every selected track with it to
    /// the same state, as one step.
    pub fn toggle_track(&mut self, id: TrackId, what: &str) {
        let Some(t) = self.project.track(id) else { return };
        let on = !match what {
            "Arm" => t.armed,
            "Mute" => t.mute,
            "Listen" => t.listen_mute,
            "Monitor" => t.monitor,
            "Mono" => t.mono,
            _ => t.solo,
        };
        let edits: Vec<Edit> = self
            .group_of(id)
            .into_iter()
            .map(|id| match what {
                "Arm" => Edit::Arm { id, on },
                "Mute" => Edit::Mute { id, on },
                "Listen" => Edit::ListenMute { id, on },
                "Monitor" => Edit::Monitor { id, on },
                "Mono" => Edit::Mono { id, on },
                _ => Edit::Solo { id, on },
            })
            .collect();
        let edit = if edits.len() == 1 { edits.into_iter().next().expect("one") } else { Edit::Batch(edits) };
        self.edit(what, edit);
    }

    /// Move `id`'s fader to `db`, or its pan to `value`, and every selected track's by as much.
    pub fn mix_gesture(&mut self, id: TrackId, pan: bool, value: f32, g: Gesture) {
        let label = if pan { "Pan" } else { "Volume" };
        let one = |id, v| if pan { Edit::Pan { id, pan: v } } else { Edit::Volume { id, db: v } };
        let group = self.group_of(id);
        if group.len() == 1 {
            return self.gesture(label, one(id, value), g);
        }
        let now = |s: &State, t: TrackId| s.project.track(t).map(|t| if pan { t.pan } else { t.volume_db });
        if g == Gesture::Begin || self.mix_from.is_empty() {
            self.mix_from = group.iter().filter_map(|&t| Some((t, now(self, t)?))).collect();
        }
        let Some(&(_, start)) = self.mix_from.iter().find(|(t, _)| *t == id) else { return };
        let by = value - start;
        let edits = self.mix_from.iter().map(|&(t, from)| one(t, if pan { (from + by).clamp(-1.0, 1.0) } else { (from + by).clamp(daw_core::mix::MIN_DB, daw_core::mix::MAX_DB) })).collect();
        self.gesture(label, Edit::Batch(edits), g);
        if matches!(g, Gesture::Commit | Gesture::Cancel | Gesture::Step) {
            self.mix_from.clear();
        }
    }
}

/// The mute button's description: shared, or for this person only.
pub fn mute_label(t: &daw_core::Track) -> String {
    if t.listen_mute && !t.mute {
        format!("{} is muted for you only; right click to hear it again", t.name)
    } else {
        format!("Mute {} for everyone; right click to mute it for you only", t.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_tracks_mute_together_and_their_faders_move_by_as_much() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let ctrl = Mods { cmd: true, ..Mods::default() };
        let shift = Mods { shift: true, ..Mods::default() };
        s.click_track(ids[0], Mods::default());
        s.click_track(ids[2], ctrl);
        assert_eq!(s.selected_tracks(), [ids[0], ids[2]]);
        s.click_track(ids[0], ctrl);
        assert_eq!(s.selected_tracks(), [ids[2]]);
        s.click_track(ids[0], shift);
        assert_eq!(s.selected_tracks(), ids[..3]);
        s.toggle_track(ids[1], "Solo");
        assert!(s.project.tracks[..3].iter().all(|t| t.solo) && !s.project.tracks[3].solo);
        s.undo();
        assert!(s.project.tracks.iter().all(|t| !t.solo), "one step");
        s.toggle_track(ids[3], "Mute");
        assert_eq!(s.project.tracks.iter().filter(|t| t.mute).count(), 1, "an unselected track goes alone");
        s.edit("Volume", Edit::Volume { id: ids[2], db: -10.0 });
        s.mix_gesture(ids[0], false, -1.0, Gesture::Begin);
        s.mix_gesture(ids[0], false, -4.0, Gesture::Commit);
        let db: Vec<f32> = s.project.tracks.iter().map(|t| t.volume_db).collect();
        assert_eq!(db, [-4.0, -4.0, -14.0, 0.0]);
        s.mix_gesture(ids[1], true, 0.5, Gesture::Step);
        assert!(s.project.tracks[..3].iter().all(|t| t.pan == 0.5));
        s.click_track(ids[3], Mods::default());
        assert_eq!(s.selected_tracks(), [ids[3]]);
    }
}

