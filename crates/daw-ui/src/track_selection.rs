//! Selecting several tracks, as REAPER does: Ctrl (⌘ on macOS) adds or removes one, Shift
//! takes the run from the last one clicked. Muting, soloing, arming or monitoring one of them
//! does all of them, and moving one's fader or pan moves the rest by as much. Track groups
//! reach further: what one lead does, its followers do too.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::group::Param;
use daw_core::{Edit, TrackId};
use rune_ui::Mods;

fn one_or_batch(mut edits: Vec<Edit>) -> Edit {
    if edits.len() == 1 { edits.pop().expect("one") } else { Edit::Batch(edits) }
}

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

    /// The tracks a change to `param` on `id` reaches: the selection it's in, and every track
    /// their groups link, each with whether it moves the other way.
    pub fn reach(&self, id: TrackId, param: Option<Param>) -> Vec<(TrackId, bool)> {
        let mut out: Vec<(TrackId, bool)> = Vec::new();
        for t in self.group_of(id) {
            let links = match param {
                Some(p) => daw_core::group::linked(&self.project, t, p),
                None => vec![(t, false)],
            };
            for (x, flip) in links {
                if !out.iter().any(|(y, _)| *y == x) {
                    out.push((x, flip));
                }
            }
        }
        out
    }

    /// Set the automation mode of `id` and every track that follows it.
    pub fn set_auto_mode(&mut self, id: TrackId, mode: daw_core::Mode) {
        let edits: Vec<Edit> = self.reach(id, Some(Param::AutoMode)).into_iter().map(|(id, _)| Edit::AutoMode { id, mode }).collect();
        self.edit("Automation mode", one_or_batch(edits));
    }

    /// REAPER's track buttons use Ctrl to clear, Ctrl+Alt for exclusive,
    /// and Shift to bypass the selection and linked tracks.
    pub fn mute_click(&mut self, id: TrackId, mods: Mods) {
        let ctrl = mods.cmd || mods.ctrl;
        if ctrl && mods.shift {
            return;
        }
        if mods.alt || ctrl {
            let selected = if mods.alt { self.group_of(id) } else { Vec::new() };
            let edits: Vec<_> = self.project.tracks.iter().filter_map(|t| {
                let on = if !mods.alt { false } else if ctrl { selected.contains(&t.id) } else { !selected.contains(&t.id) };
                (self.autorec.muted(Some(t.id), t.mute) != on).then_some(Edit::Mute { id: t.id, on })
            }).collect();
            if !edits.is_empty() {
                let label = if !mods.alt { "Clear mutes" } else if ctrl { "Mute exclusive" } else { "Mute other tracks" };
                self.group_controls(label, edits, Gesture::Step);
            }
        } else {
            self.toggle_track_scope(id, "Mute", mods.shift);
        }
    }

    pub fn solo_click(&mut self, id: TrackId, mods: Mods) {
        let ctrl = mods.cmd || mods.ctrl;
        if ctrl && mods.shift {
            self.toggle_solo_defeat(id);
        } else if ctrl && mods.alt {
            self.solo_exclusive(id);
        } else if ctrl {
            self.clear_solos();
        } else if mods.alt {
            self.toggle_solo_plain(id);
        } else {
            self.toggle_track_scope(id, "Solo", mods.shift);
        }
    }

    /// Solo `id`, its selection and what follows it, and unsolo every other track.
    pub fn solo_exclusive(&mut self, id: TrackId) {
        let on: Vec<TrackId> = self.reach(id, Some(Param::Solo)).into_iter().map(|(t, _)| t).collect();
        let edits = self.project.tracks.iter().filter(|t| t.solo != on.contains(&t.id)).map(|t| Edit::Solo { id: t.id, on: !t.solo }).collect();
        self.edit("Solo exclusive", Edit::Batch(edits));
    }

    /// Solo `id` and what follows it alone, without sends; soloed already, turn it between
    /// plain and in place.
    pub fn toggle_solo_plain(&mut self, id: TrackId) {
        let Some(t) = self.project.track(id) else { return };
        let plain = !(t.solo && t.solo_plain);
        let edits = self.reach(id, Some(Param::Solo)).into_iter().flat_map(|(id, _)| [Edit::Solo { id, on: true }, Edit::SoloPlain { id, on: plain }]).collect();
        self.edit("Solo", Edit::Batch(edits));
    }

    pub fn toggle_solo_defeat(&mut self, id: TrackId) {
        let Some(t) = self.project.track(id) else { return };
        let on = !t.solo_defeat;
        let edits = self.group_of(id).into_iter().map(|id| Edit::SoloDefeat { id, on }).collect();
        self.edit("Solo defeat", one_or_batch(edits));
    }

    pub fn clear_solos(&mut self) {
        let edits: Vec<Edit> = self.project.tracks.iter().filter(|t| t.solo).map(|t| Edit::Solo { id: t.id, on: false }).collect();
        if !edits.is_empty() {
            self.edit("Clear solos", Edit::Batch(edits));
        }
    }

    /// Select the master alone, as clicking its row in the track panel does.
    pub fn select_master(&mut self) {
        self.selected = None;
        self.picked.clear();
        self.item = None;
        self.master_picked = true;
    }

    /// Whether the master is selected: clicked last, with no track selected since.
    pub fn master_selected(&self) -> bool {
        self.master_picked && self.selected.is_none()
    }

    /// Select tracks exactly, the last of them taking the keys and menus.
    pub fn select_tracks(&mut self, ids: &[TrackId]) {
        self.master_picked = false;
        let kept: Vec<TrackId> = ids.iter().copied().filter(|&id| self.project.track(id).is_some()).collect();
        self.selected = kept.last().copied();
        self.picked.clear();
        if kept.len() >= 2 {
            self.picked.extend(kept);
        }
        self.item = None;
    }

    /// A click on track `id` with `mods` held.
    pub fn click_track(&mut self, id: TrackId, mods: Mods) {
        self.points = None;
        self.item = None;
        self.master_picked = false;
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
            self.picked = run.into_iter().collect();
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
            self.picked = now.into_iter().chain(last).collect();
            self.selected = last;
            if self.picked.len() < 2 {
                self.picked.clear();
            }
            return;
        }
        self.picked.clear();
        self.selected = Some(id);
    }

    /// Copy track `from`'s FX chain onto the end of `to`'s, or move it there, as dragging the FX
    /// button onto another track does in Reaper.
    pub fn copy_chain(&mut self, from: TrackId, to: TrackId, moving: bool) {
        let (Some(a), Some(b)) = (self.project.track(from), self.project.track(to)) else { return };
        if from == to || a.fx.is_empty() {
            return;
        }
        let mut fx = b.fx.clone();
        daw_core::flow::append(&mut fx, &a.fx);
        let mut edits = vec![Edit::SetFx { owner: Some(to), fx }];
        if moving {
            edits.push(Edit::SetFx { owner: Some(from), fx: Vec::new() });
        }
        self.edit(if moving { "Move FX chain" } else { "Copy FX chain" }, one_or_batch(edits));
    }

    /// Take every effect off `id`, and off every selected track with it.
    pub fn clear_chain(&mut self, id: TrackId) {
        let edits: Vec<Edit> = self.group_of(id).into_iter().filter(|&t| self.project.track(t).is_some_and(|t| !t.fx.is_empty())).map(|t| Edit::SetFx { owner: Some(t), fx: Vec::new() }).collect();
        if !edits.is_empty() {
            self.edit("Remove all FX", one_or_batch(edits));
        }
    }

    /// Oversample the chain of `owner` as a whole, as REAPER 7's chain oversampling; for a
    /// track, every selected track with it too.
    pub fn set_chain_oversample(&mut self, owner: Option<TrackId>, oversample: daw_core::fx::Oversampling) {
        let owners: Vec<Option<TrackId>> = match owner.filter(|&id| self.project.track(id).is_some()) {
            Some(id) => self.group_of(id).into_iter().map(Some).collect(),
            None => vec![owner],
        };
        let edits: Vec<Edit> = owners.into_iter().filter(|&o| self.project.chain_oversample(o).is_some_and(|now| now != oversample)).map(|owner| Edit::ChainOversample { owner, oversample }).collect();
        if !edits.is_empty() {
            self.edit(if oversample == daw_core::fx::Oversampling::Off { "Chain oversampling off" } else { "Oversample chain" }, one_or_batch(edits));
        }
    }

    /// Preserve individual insert states while comparing the dry and processed mix.
    pub fn toggle_chain_bypass(&mut self, id: TrackId) {
        self.toggle_track_chains(id, false);
    }

    pub fn toggle_track_chains(&mut self, id: TrackId, all: bool) {
        let Some(t) = self.project.track(id) else { return };
        let bypass = !t.fx_bypass;
        let ids = if all { self.project.tracks.iter().map(|t| t.id).collect() } else { self.group_of(id) };
        let edits: Vec<Edit> = ids.into_iter().filter_map(|id| self.project.track(id))
            .filter(|t| !t.fx.is_empty() && t.fx_bypass != bypass)
            .map(|t| Edit::ChainBypass { owner: Some(t.id), bypass }).collect();
        if !edits.is_empty() {
            self.edit(if bypass { "Bypass FX chains" } else { "Enable FX chains" }, one_or_batch(edits));
        }
    }

    /// Turn mute, solo, arm or monitoring of `id` over, and every selected track with it to
    /// the same state, as one step.
    pub fn toggle_track(&mut self, id: TrackId, what: &str) {
        self.toggle_track_scope(id, what, false);
    }

    fn toggle_track_scope(&mut self, id: TrackId, what: &str, only: bool) {
        let Some(t) = self.project.track(id) else { return };
        let on = !match what {
            "Arm" => t.armed,
            "Mute" => self.autorec.muted(Some(t.id), t.mute),
            "Listen" => t.listen_mute,
            "Monitor" => t.monitor,
            "Mono" => t.mono,
            "Polarity" => t.polarity,
            "Parent" => t.parent_send,
            _ => t.solo,
        };
        let param = match what {
            "Arm" => Some(Param::Arm),
            "Mute" => Some(Param::Mute),
            "Solo" => Some(Param::Solo),
            "Polarity" => Some(Param::Polarity),
            _ => None,
        };
        let targets = if only { vec![(id, false)] } else { self.reach(id, param) };
        let edits: Vec<Edit> = targets
            .into_iter()
            .map(|(id, _)| match what {
                "Arm" => Edit::Arm { id, on },
                "Mute" => Edit::Mute { id, on },
                "Listen" => Edit::ListenMute { id, on },
                "Monitor" => Edit::Monitor { id, on },
                "Mono" => Edit::Mono { id, on },
                "Polarity" => Edit::Polarity { id, on },
                "Parent" => Edit::ParentSend { id, on },
                _ => Edit::Solo { id, on },
            })
            .collect();
        let mut edits = edits;
        if what == "Solo" && on {
            let plain: Vec<Edit> = edits.iter().filter_map(|e| if let Edit::Solo { id, .. } = e { Some(*id) } else { None }).filter(|&id| self.project.track(id).is_some_and(|t| t.solo_plain)).map(|id| Edit::SoloPlain { id, on: false }).collect();
            edits.extend(plain);
        }
        self.group_controls(what, edits, Gesture::Step);
    }

    /// A selection can span tracks in different automation modes.
    fn group_controls(&mut self, label: &str, edits: Vec<Edit>, g: Gesture) {
        if !self.playing {
            return self.gesture(label, one_or_batch(edits), g);
        }
        let (preview, saved): (Vec<_>, Vec<_>) = edits.into_iter().partition(|e| match e {
            Edit::Volume { id, .. } | Edit::Pan { id, .. } | Edit::Width { id, .. } | Edit::Mute { id, .. } =>
                self.autorec.override_mode.or_else(|| self.project.auto_mode(Some(*id))) == Some(daw_core::Mode::LatchPreview),
            _ => false,
        });
        if !preview.is_empty() {
            self.autorec.preview(&self.project, &one_or_batch(preview), g);
            self.sync();
        }
        if !saved.is_empty() {
            self.gesture(label, one_or_batch(saved), g);
        }
    }

    /// Move `id`'s fader to `db`, or its pan to `value`, and every selected or grouped track's
    /// by as much, the other way for those reversed.
    pub fn mix_gesture(&mut self, id: TrackId, pan: bool, value: f32, g: Gesture) {
        self.control_gesture(id, if pan { Control::Pan } else { Control::Volume }, value, g);
    }

    /// Move one of `id`'s strip controls to `value`, and every selected track's by as much.
    pub fn control_gesture(&mut self, id: TrackId, c: Control, value: f32, g: Gesture) {
        let group = if crate::kit::control::alone() && g != Gesture::Step { vec![(id, false)] } else { self.reach(id, Some(c.param())) };
        if group.len() == 1 {
            let Some(e) = self.project.track(id).map(|t| c.edit(t, value)) else { return };
            return self.gesture(c.label(), e, g);
        }
        if g == Gesture::Begin || self.mix_from.is_empty() {
            self.mix_from = group.iter().filter_map(|&(t, flip)| Some((t, c.audible(self, self.project.track(t)?), flip))).collect();
        }
        let Some(&(_, start, _)) = self.mix_from.iter().find(|(t, _, _)| *t == id) else { return };
        let (by, (lo, hi)) = (value - start, c.range());
        let edits = self.mix_from.iter().filter_map(|&(t, from, flip)| Some(c.edit(self.project.track(t)?, (if flip { from - by } else { from + by }).clamp(lo, hi)))).collect();
        self.group_controls(c.label(), edits, g);
        if matches!(g, Gesture::Commit | Gesture::Cancel | Gesture::Step) {
            self.mix_from.clear();
        }
    }
}

/// A strip control that selected tracks move together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Volume,
    Pan,
    Width,
    /// The left side's pan in the dual pan mode.
    PanLeft,
    PanRight,
}

impl Control {
    /// The group parameter that links it.
    fn param(self) -> Param {
        match self {
            Control::Volume => Param::Volume,
            Control::Pan | Control::PanLeft | Control::PanRight => Param::Pan,
            Control::Width => Param::Width,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Control::Volume => "Volume",
            Control::Pan | Control::PanLeft | Control::PanRight => "Pan",
            Control::Width => "Width",
        }
    }

    pub fn audible(self, s: &State, t: &daw_core::Track) -> f32 {
        let target = match self {
            Control::Volume => daw_core::Target::Volume,
            Control::Pan => daw_core::Target::Pan,
            Control::Width => daw_core::Target::Width,
            _ => return self.get(t),
        };
        s.autorec.audible(Some(t.id), target, self.get(t))
    }

    pub fn get(self, t: &daw_core::Track) -> f32 {
        match self {
            Control::Volume => t.volume_db,
            Control::Pan => t.pan,
            Control::Width => t.width,
            Control::PanLeft => t.dual_pan[0],
            Control::PanRight => t.dual_pan[1],
        }
    }

    fn range(self) -> (f32, f32) {
        match self {
            Control::Volume => (daw_core::mix::MIN_DB, daw_core::mix::MAX_DB),
            _ => (-1.0, 1.0),
        }
    }

    /// The edit that sets `t`'s control to `v`.
    pub fn edit(self, t: &daw_core::Track, v: f32) -> Edit {
        let id = t.id;
        match self {
            Control::Volume => Edit::Volume { id, db: v },
            Control::Pan => Edit::Pan { id, pan: v },
            Control::Width => Edit::Width { id, width: v },
            Control::PanLeft => Edit::DualPan { id, pan: [v, t.dual_pan[1]] },
            Control::PanRight => Edit::DualPan { id, pan: [t.dual_pan[0], v] },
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
    fn write_preview_at_cursor_is_one_undo_step_and_respects_trim() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let t = &mut s.project.tracks[0];
        let id = t.id;
        t.auto_mode = daw_core::Mode::LatchPreview;
        t.volume_db = -4.0;
        let mut lane = daw_core::Lane::new(daw_core::Target::Volume);
        lane.trim = true;
        t.automation.push(lane);
        s.project.master.auto_mode = daw_core::Mode::LatchPreview;
        let original = s.project.clone();
        s.playing = true;
        s.cursor = 2.0;
        s.edit("Preview", Edit::Volume { id, db: -9.0 });
        s.edit("Preview", Edit::MasterPan { pan: 0.5 });
        assert_eq!(s.project, original);
        s.apply_preview(true);
        assert!(!s.autorec.has_preview());
        let lane = &s.project.tracks[0].automation[0];
        assert_eq!(lane.value_at(1.0), Some(0.0));
        assert_eq!(lane.value_at(2.0), Some(-5.0));
        assert_eq!(s.project.master.automation[0].value_at(2.0), Some(0.5));
        s.playing = false;
        s.undo();
        assert_eq!(s.project, original);
    }

    #[test]
    fn grouped_preview_preserves_the_saved_mix_and_undo_scope() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let a = s.project.tracks[0].id;
        let b = s.project.tracks[1].id;
        s.project.tracks[0].auto_mode = daw_core::Mode::LatchPreview;
        s.click_track(a, Mods::default());
        s.click_track(b, Mods { shift: true, ..Mods::default() });
        s.playing = true;
        s.mix_gesture(a, true, 0.5, Gesture::Step);
        assert_eq!(s.project.tracks[0].pan, 0.0);
        assert_eq!(s.project.tracks[1].pan, 0.5);
        assert_eq!(Control::Pan.audible(&s, &s.project.tracks[0]), 0.5);
        s.playing = false;
        s.finish_automation();
        assert_eq!(Control::Pan.audible(&s, &s.project.tracks[0]), 0.0);
        s.undo();
        assert_eq!(s.project.tracks[1].pan, 0.0);
    }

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
        s.control_gesture(ids[1], Control::Width, 0.25, Gesture::Step);
        assert!(s.project.tracks[..3].iter().all(|t| t.width == 0.25) && s.project.tracks[3].width == 1.0, "width moves together too");
        s.control_gesture(ids[0], Control::PanRight, 0.5, Gesture::Step);
        assert!(s.project.tracks[..3].iter().all(|t| t.dual_pan == [-1.0, 0.5]));
        s.toggle_track(ids[2], "Polarity");
        assert!(s.project.tracks[..3].iter().all(|t| t.polarity) && !s.project.tracks[3].polarity, "polarity flips together");
        s.toggle_track(ids[2], "Parent");
        assert!(s.project.tracks[..3].iter().all(|t| !t.parent_send));
        s.click_track(ids[3], Mods::default());
        assert_eq!(s.selected_tracks(), [ids[3]]);
    }

    #[test]
    fn clicking_headers_with_ctrl_and_shift_selects_as_reaper_does() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let mut rt = crate::cursor::window(s);
        let click = |rt: &mut rune_ui::Runtime<State>, k: usize, mods: Mods, t: f64| {
            rt.physical_input(rune_ui::PhysicalInput::Modifiers(mods));
            let r = crate::cursor::rect(rt, &format!("{}-{}", if t > 3.0 { "strip" } else { "row" }, ids[k].0));
            let (x, y) = (r[0] + 60.0, r[1] + 24.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(t);
            rt.state.selected_tracks()
        };
        let ctrl = Mods { cmd: true, ctrl: true, ..Mods::default() };
        assert_eq!(click(&mut rt, 0, Mods::default(), 0.1), [ids[0]]);
        assert_eq!(click(&mut rt, 2, ctrl, 0.6), [ids[0], ids[2]], "Ctrl adds");
        assert_eq!(click(&mut rt, 0, ctrl, 1.2), [ids[2]], "Ctrl takes away");
        assert_eq!(click(&mut rt, 0, Mods { shift: true, ..Mods::default() }, 1.8), ids[..3], "Shift takes the run");
        assert_eq!(click(&mut rt, 3, Mods::default(), 2.4), [ids[3]]);
        assert_eq!(click(&mut rt, 1, Mods::default(), 3.1), [ids[1]], "and in the mixer");
        assert_eq!(click(&mut rt, 3, ctrl, 3.7), [ids[1], ids[3]]);
        assert_eq!(click(&mut rt, 1, ctrl, 4.3), [ids[3]]);
        assert_eq!(click(&mut rt, 0, Mods { shift: true, ..Mods::default() }, 4.9), ids);
    }

    #[test]
    fn ctrl_d_with_no_item_duplicates_the_selected_tracks_after_the_last() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.item = None;
        s.select_tracks(&[ids[0], ids[1]]);
        let names: Vec<String> = s.project.tracks.iter().map(|t| t.name.clone()).collect();
        let items = s.project.tracks[0].items.len();
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::DuplicateItem(false));
        let now: Vec<&str> = s.project.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(now, [&names[0], &names[1], &names[0], &names[1], &names[2], &names[3]]);
        let copies = [s.project.tracks[2].id, s.project.tracks[3].id];
        assert!(copies.iter().all(|c| !ids.contains(c)));
        assert_eq!(s.selected_tracks(), copies, "the copies are selected");
        assert_eq!(s.project.tracks[2].items.len(), items);
        let all: std::collections::HashSet<u64> = s.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id.0)).collect();
        assert_eq!(all.len(), s.project.tracks.iter().map(|t| t.items.len()).sum::<usize>(), "every item has an id of its own");
        s.undo();
        assert_eq!(s.project.tracks.len(), 4, "one step");
    }

    #[test]
    fn fx_chains_copy_move_bypass_and_clear_as_reapers_fx_button() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.add_fx(Some(ids[0]), "EQ");
        s.add_fx(Some(ids[0]), "Compressor");
        s.add_fx(Some(ids[1]), "Gate");
        s.copy_chain(ids[0], ids[1], false);
        let names = |s: &State, k: usize| s.project.tracks[k].fx.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s, 1).len(), 3, "added after what was there: {:?}", names(&s, 1));
        assert_eq!(names(&s, 0).len(), 2, "copying leaves the original");
        let fx = &s.project.tracks[1].fx;
        assert!(fx.iter().enumerate().all(|(k, f)| fx[..k].iter().all(|o| o.id != f.id)), "every slot keeps an id of its own");
        s.copy_chain(ids[0], ids[2], true);
        assert!(s.project.tracks[0].fx.is_empty() && s.project.tracks[2].fx.len() == 2, "Shift moves it");
        s.undo();
        assert_eq!(s.project.tracks[0].fx.len(), 2, "one step");
        s.project.tracks[1].fx[0].bypass = true;
        s.toggle_chain_bypass(ids[1]);
        assert!(s.project.tracks[1].fx_bypass);
        s.toggle_chain_bypass(ids[1]);
        assert!(!s.project.tracks[1].fx_bypass);
        assert!(s.project.tracks[1].fx[0].bypass);
        s.toggle_track_chains(ids[1], true);
        assert!(s.project.tracks.iter().filter(|t| !t.fx.is_empty()).all(|t| t.fx_bypass));
        s.undo();
        s.clear_chain(ids[1]);
        assert!(s.project.tracks[1].fx.is_empty());
    }

    #[test]
    fn files_dropped_together_fill_the_tracks_below_then_make_new_ones() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let paths: Vec<std::path::PathBuf> = (0..3).map(|k| daw_core::scratch::path(&format!("daw-drop-{k}.bmp"))).collect();
        for p in &paths {
            crate::demo::bmp(p, 4, 4, |_, _| [1, 2, 3]).unwrap();
        }
        let counts = |s: &State| s.project.tracks.iter().map(|t| t.items.len()).collect::<Vec<_>>();
        let before = counts(&s);
        s.add_media(&paths, Some(ids[2]), 30.0);
        let after = counts(&s);
        assert_eq!(after.len(), 5, "one new track past the last");
        assert_eq!(after[..2], before[..2], "nothing above the track dropped on");
        assert_eq!((after[2] - before[2], after[3] - before[3], after[4]), (1, 1, 1));
    }

    #[test]
    fn mute_and_solo_modifiers_work_from_track_buttons_without_changing_selection() {
        use crate::cursor::{click_with, mods};
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        let muted = |s: &State| s.project.tracks.iter().map(|t| t.mute).collect::<Vec<_>>();
        let mute = format!("mute-{}", ids[0].0);
        let solo = format!("solo-{}", ids[0].0);
        click_with(&mut rt, mute.as_str(), mods(false, true, false), &mut clock);
        assert_eq!(muted(&rt.state), [false, false, true, true]);
        click_with(&mut rt, mute.as_str(), mods(true, true, false), &mut clock);
        assert_eq!(muted(&rt.state), [true, true, false, false]);
        click_with(&mut rt, mute.as_str(), mods(false, false, true), &mut clock);
        assert_eq!(muted(&rt.state), [false, true, false, false]);
        click_with(&mut rt, mute.as_str(), mods(true, false, false), &mut clock);
        assert!(rt.state.project.tracks.iter().all(|t| !t.mute));
        click_with(&mut rt, solo.as_str(), Mods::default(), &mut clock);
        click_with(&mut rt, solo.as_str(), mods(false, false, true), &mut clock);
        assert!(!rt.state.project.tracks[0].solo && rt.state.project.tracks[1].solo);
        click_with(&mut rt, solo.as_str(), mods(true, false, false), &mut clock);
        assert!(rt.state.project.tracks.iter().all(|t| !t.solo));
        assert_eq!(rt.state.selected_tracks(), ids[..2]);
    }

    #[test]
    fn modifiers_on_solo_pick_plain_exclusive_and_defeat() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let t = |s: &State, k: usize| s.project.tracks[k].clone();
        s.solo_click(ids[0], Mods::default());
        s.solo_click(ids[1], Mods::default());
        s.solo_click(ids[2], Mods { cmd: true, ..Mods::default() });
        assert!(s.project.tracks.iter().all(|t| !t.solo));
        s.solo_click(ids[0], Mods::default());
        s.solo_click(ids[2], Mods { cmd: true, alt: true, ..Mods::default() });
        assert_eq!(s.project.tracks.iter().map(|t| t.solo).collect::<Vec<_>>(), [false, false, true, false], "Ctrl+Alt solos only it");
        s.solo_click(ids[2], Mods { alt: true, ..Mods::default() });
        assert!(t(&s, 2).solo && t(&s, 2).solo_plain, "Alt on a soloed track makes it plain");
        s.solo_click(ids[2], Mods { alt: true, ..Mods::default() });
        assert!(t(&s, 2).solo && !t(&s, 2).solo_plain, "and back in place");
        s.solo_click(ids[3], Mods { cmd: true, shift: true, ..Mods::default() });
        assert!(t(&s, 3).solo_defeat && !t(&s, 3).solo);
        assert!(daw_core::mix::audible(&s.project, ids[3]) && !daw_core::mix::audible(&s.project, ids[1]));
        s.solo_click(ids[1], Mods { alt: true, ..Mods::default() });
        s.solo_click(ids[1], Mods::default());
        s.solo_click(ids[1], Mods::default());
        assert!(t(&s, 1).solo && !t(&s, 1).solo_plain, "a plain click solos in place again");
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::ClearSolos);
        assert!(s.project.tracks.iter().all(|t| !t.solo));
    }

    #[test]
    fn tracks_hide_in_one_view_and_the_mixer_folds_and_shows_top_level_alone() {
        use crate::views::{DragFrom, listed, menus};
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.edit("Folder", Edit::Parent { id: ids[1], parent: Some(ids[0]) });
        let list = |s: &State, v| listed(s, &s.project.routing(), v);
        s.selected = Some(ids[2]);
        menus::run(&mut s, menus::Cmd::ShowInMixer);
        assert!(!list(&s, DragFrom::Mixer).contains(&ids[2]) && list(&s, DragFrom::Arrange).contains(&ids[2]));
        menus::run(&mut s, menus::Cmd::ShowInArrange);
        assert!(!list(&s, DragFrom::Arrange).contains(&ids[2]));
        s.selected = Some(ids[0]);
        menus::run(&mut s, menus::Cmd::MixerCollapse);
        assert_eq!(list(&s, DragFrom::Mixer), [ids[0], ids[3]], "the folder's tracks fold in the mixer only");
        assert!(list(&s, DragFrom::Arrange).contains(&ids[1]));
        menus::run(&mut s, menus::Cmd::ShowAllTracks);
        assert_eq!(list(&s, DragFrom::Mixer), ids);
        menus::run(&mut s, menus::Cmd::MixerTopLevel);
        assert_eq!(list(&s, DragFrom::Mixer), [ids[0], ids[2], ids[3]]);
        menus::run(&mut s, menus::Cmd::MixerTopLevel);
        assert!(!s.settings.mixer_top_level);
        assert_eq!(Edit::ShowInMixer { id: ids[0], on: false }.scope(), daw_core::Scope::Personal);
    }
}

