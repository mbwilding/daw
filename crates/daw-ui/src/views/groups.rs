//! The groups panel: make, name and color track groups, and set how each track takes part,
//! as Reaper's grouping matrix does, one group at a time.

use crate::app::State;
use crate::kit::{self, empty_state, icon};
use crate::theme::*;
use daw_core::group::{Group, GroupId, Membership, Param, Role, Vca};
use daw_core::{Edit, PALETTE, Track, TrackId};
use rune_ui::{El, Tx, col, el, row, text};

/// The next role a click on a grouping cell gives, round as Reaper's matrix does.
pub fn next_role(r: Option<Role>) -> Option<Role> {
    match r {
        None => Some(Role::Both),
        Some(Role::Both) => Some(Role::Lead),
        Some(Role::Lead) => Some(Role::Follow),
        Some(Role::Follow) => None,
    }
}

pub fn next_vca(v: Option<Vca>) -> Option<Vca> {
    match v {
        None => Some(Vca::Lead),
        Some(Vca::Lead) => Some(Vca::Follow),
        Some(Vca::Follow) => None,
    }
}

impl State {
    /// A new group taking in the selected tracks with every control linked, shown in the panel.
    pub fn new_group(&mut self) {
        let n = self.project.groups.len();
        let id = GroupId(self.project.alloc_id().0);
        let group = Group { id, name: format!("Group {}", n + 1), color: PALETTE[n % PALETTE.len()], on: true };
        let mut steps = vec![Edit::PutGroup { index: n, group }];
        steps.extend(self.selected_tracks().into_iter().map(|t| Edit::SetMembership { id: t, membership: Membership::all(id) }));
        self.edit("New group", Edit::Batch(steps));
        self.group_shown = Some(id);
    }

    /// Change group `id` by `f`, as one step.
    pub fn change_group(&mut self, id: GroupId, label: &str, f: impl FnOnce(&mut Group)) {
        let Some(index) = self.project.groups.iter().position(|g| g.id == id) else { return };
        let mut group = self.project.groups[index].clone();
        f(&mut group);
        self.edit(label, Edit::PutGroup { index, group });
    }

    /// Change how track `id` takes part in `group` by `f`.
    pub fn change_membership(&mut self, id: TrackId, group: GroupId, f: impl FnOnce(&mut Membership)) {
        let Some(t) = self.project.track(id) else { return };
        let mut m = t.membership(group).cloned().unwrap_or_else(|| Membership::new(group));
        f(&mut m);
        self.edit("Group membership", Edit::SetMembership { id, membership: m });
    }

    pub fn start_group_rename(&mut self, id: GroupId, tx: &mut Tx) {
        if let Some(g) = self.project.groups.iter().find(|g| g.id == id) {
            self.rename = rune_ui::TextEdit::new(g.name.clone());
            self.group_renaming = Some(id);
            tx.focus("group-rename", false);
        }
    }

    pub fn finish_group_rename(&mut self) {
        let Some(id) = self.group_renaming.take() else { return };
        let name = self.rename.text.trim().to_string();
        if !name.is_empty() && self.project.groups.iter().any(|g| g.id == id && g.name != name) {
            self.change_group(id, "Rename group", |g| g.name = name);
        }
    }

    /// The group the panel shows: the one picked, or the first.
    pub fn shown_group(&self) -> Option<&Group> {
        let g = &self.project.groups;
        self.group_shown.and_then(|id| g.iter().find(|x| x.id == id)).or_else(|| g.first())
    }
}

/// Colored marks for the groups a track is in, for its strip and header.
pub fn marks(s: &State, t: &Track) -> Option<El> {
    if t.groups.is_empty() {
        return None;
    }
    let groups = &s.project.groups;
    let marks = t.groups.iter().filter_map(|m| {
        let g = groups.iter().find(|g| g.id == m.group)?;
        let c = rgb(g.color);
        let linked: Vec<&str> = Param::ALL.iter().filter(|&&p| m.role(p).is_some()).map(|p| p.label()).collect();
        let vca = match m.vca {
            Some(Vca::Lead) => ", VCA lead",
            Some(Vca::Follow) => ", VCA follower",
            None => "",
        };
        let help = format!("In {}{}: {}{vca}", g.name, if g.on { "" } else { " (off)" }, if linked.is_empty() { "nothing linked".to_string() } else { linked.join(", ").to_lowercase() });
        let mark = match m.vca {
            Some(v) => row().h(12.0).px(3.0).center().radius(3.0).fill(c.alpha(0.2)).border(1.0, c).child(text(if v == Vca::Lead { "V" } else { "v" }).font(SCALE).color(accent_text(c))),
            None => el().size(6.0, 12.0).radius(2.0).fill(c),
        };
        Some(mark.opacity(if g.on { 1.0 } else { 0.4 }).help(help))
    });
    Some(row().gap(2.0).center_y().children(marks.collect::<Vec<_>>()))
}

const NAME_W: f32 = 170.0;
const CELL_W: f32 = 56.0;

fn role_text(r: Option<Role>) -> &'static str {
    match r {
        None => "",
        Some(Role::Both) => "Both",
        Some(Role::Lead) => "Lead",
        Some(Role::Follow) => "Follow",
    }
}

fn group_row(s: &State, g: &Group, shown: bool) -> El {
    let (id, c) = (g.id, rgb(g.color));
    let count = s.project.tracks.iter().filter(|t| t.membership(id).is_some()).count();
    let swatch_key = format!("group-color-{}", id.0);
    let swatch = kit::dot(c, 12.0)
        .key(swatch_key.as_str())
        .role("button")
        .focusable(true)
        .press_on_return()
        .label(format!("{} color", g.name))
        .help("Set group color…")
        .on_press(move |s: &mut State| s.open_color_picker(crate::color::Target::Group(id), Some(swatch_key.clone())));
    let name: El = if s.group_renaming == Some(id) {
        kit::field::rename(kit::field::inline("group-rename", &s.rename, |s: &mut State| &mut s.rename), |s: &mut State| s.finish_group_rename(), |s: &mut State| s.group_renaming = None)
    } else {
        text(g.name.clone()).font(NAME).color(if g.on { TEXT() } else { DIM() }).truncate().grow(1.0).min_w(0.0).role("button").label(format!("{}: double click to rename", g.name)).on_double_press(move |s: &mut State, tx: &mut Tx| s.start_group_rename(id, tx))
    };
    let on = kit::chip(&format!("group-on-{}", id.0), "On", g.on, c, format!("{} links its tracks", g.name), 34.0).on_press(move |s: &mut State| s.change_group(id, "Group on", |g| g.on = !g.on));
    let remove = kit::ghost_button(&format!("group-remove-{}", id.0), icon::CLOSE, 24.0, format!("Remove {}", g.name)).on_press(move |s: &mut State| {
        s.edit("Remove group", Edit::DropGroup { id });
    });
    row()
        .key(format!("group-{}", id.0))
        .gap(8.0)
        .px(8.0)
        .h(34.0)
        .center_y()
        .radius(8.0)
        .fill(if shown { c.alpha(0.12) } else { fg(0.02) })
        .border(1.0, if shown { c.alpha(0.5) } else { fg(0.06) })
        .hover_fill(fg(0.06))
        .role("button")
        .on_press(move |s: &mut State| s.group_shown = Some(id))
        .child(swatch)
        .child(name)
        .child(text(count.to_string()).font(MONO).color(FAINT()))
        .child(on)
        .child(remove)
}

/// One cell of the grid: a control's role, the VCA role or a reverse switch.
fn cell(key: String, label: &str, on: bool, color: rune_ui::Color, aria: String) -> El {
    kit::chip(&key, label, on, color, aria, CELL_W - 6.0)
}

fn member_row(t: &Track, g: &Group) -> El {
    let (id, gid, c) = (t.id, g.id, rgb(g.color));
    let m = t.membership(gid).cloned().unwrap_or_else(|| Membership::new(gid));
    let roles = Param::ALL.into_iter().map(|p| {
        let r = m.role(p);
        cell(format!("grp-{}-{}-{p:?}", gid.0, id.0), role_text(r), r.is_some(), c, format!("{} {}: {}; click for the next", t.name, p.label().to_lowercase(), r.map_or("not linked", Role::label))).on_press(move |s: &mut State| s.change_membership(id, gid, |m| *m.role_mut(p) = next_role(m.role(p))))
    });
    let vca = cell(
        format!("grp-{}-{}-vca", gid.0, id.0),
        match m.vca {
            Some(Vca::Lead) => "Lead",
            Some(Vca::Follow) => "Follow",
            None => "",
        },
        m.vca.is_some(),
        c,
        format!("{} VCA: {}; click for the next", t.name, match m.vca {
            Some(Vca::Lead) => "lead, its fader scales the followers",
            Some(Vca::Follow) => "follows the VCA leads",
            None => "none",
        }),
    )
    .on_press(move |s: &mut State| s.change_membership(id, gid, |m| m.vca = next_vca(m.vca)));
    let switch = |what: &'static str, mark: &str, on: bool, aria: String, f: fn(&mut Membership)| cell(format!("grp-{}-{}-{what}", gid.0, id.0), if on { mark } else { "" }, on, c, aria).on_press(move |s: &mut State| s.change_membership(id, gid, f));
    let reverse = |what: &'static str, on: bool, f: fn(&mut Membership)| switch(what, "↔", on, format!("{} {what} moves the other way", t.name), f);
    row()
        .key(format!("grp-row-{}", id.0))
        .gap(6.0)
        .h(28.0)
        .center_y()
        .child(row().w(NAME_W).gap(8.0).center_y().child(kit::dot(track_rgb(t.color), 7.0)).child(text(t.name.clone()).font(BODY).color(TEXT_2()).truncate().min_w(0.0)))
        .children(roles)
        .child(vca)
        .child(reverse("volume", m.reverse_volume, |m| m.reverse_volume = !m.reverse_volume))
        .child(reverse("pan", m.reverse_pan, |m| m.reverse_pan = !m.reverse_pan))
        .child(reverse("width", m.reverse_width, |m| m.reverse_width = !m.reverse_width))
        .child(switch("vca-pre", "Pre", m.vca_pre_fx, format!("{} follows its VCA leads before its effects, by their volume and mute", t.name), |m| m.vca_pre_fx = !m.vca_pre_fx))
        .child(switch("no-lead", "×", m.no_lead_when_following, format!("{} doesn't lead while it follows another member", t.name), |m| m.no_lead_when_following = !m.no_lead_when_following))
}

const HEADS: [&str; 14] = ["Volume", "Pan", "Width", "Mute", "Solo", "Ø", "Arm", "Auto", "VCA", "Vol rev", "Pan rev", "Wid rev", "VCA pre", "No lead"];

pub fn view(s: &State) -> El {
    layout(s, false, 0.)
}

pub(super) fn layout(s: &State, narrow: bool, height: f32) -> El {
    let shown = s.shown_group().map(|g| g.id);
    let list = col()
        .key("groups-list")
        .w(240.0)
        .gap(6.0)
        .child(row().justify_between().center_y().child(kit::caption("Groups")).child(kit::text_button("group-new", "New group", Some(CYAN())).label("New group from the selected tracks").on_press(|s: &mut State| s.new_group())))
        .children(s.project.groups.iter().map(|g| group_row(s, g, Some(g.id) == shown)))
        .children(s.project.groups.is_empty().then(|| text("Select tracks and make a group: moving one then moves them all.").font(SMALL).color(FAINT()).wrap()));
    let grid = match s.shown_group() {
        None => empty_state(icon::GRID, "No groups yet", "A group links its tracks' faders, pans, mutes, solos, arming and automation mode, or makes a VCA."),
        Some(g) => {
            let head = row().gap(6.0).h(22.0).center_y().child(text(g.name.clone()).font(NAME).color(accent_text(rgb(g.color))).w(NAME_W).truncate()).children(HEADS.iter().map(|h| text(*h).font(SMALL).color(DIM()).w(CELL_W - 6.0).align(rune_ui::Align::Center)));
            let rows = col().gap(2.0).children(s.project.tracks.iter().map(|t| member_row(t, g)));
            col()
                .key("groups-grid")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .gap(6.0)
                .child(crate::kit::scroll_bars_xy(col().key("groups-rows").grow(1.0).min_h(0.0).gap(6.0).scroll_xy().child(head).child(rows)))
                .child(text("Click a cell to step through Both (leads and follows), Lead and Follow. A VCA lead's fader scales its followers without moving theirs; VCA pre scales a follower before its effects. No lead keeps a member that follows from leading. Hold Shift as you take a control to move it alone.").font(SMALL).color(FAINT()).wrap())
        }
    };
    let (panel, list) = if narrow {
        (col().gap(8.).padding(10.), list.w_full().h((height * 0.3).clamp(78., 220.)))
    } else {
        (row().gap(18.).padding(16.), list)
    };
    panel.key("groups-panel").grow(1.).min_h(0.).items_stretch()
        .child(kit::scroll_bar(list.scroll(rune_ui::ScrollSpec::default()))).child(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::Gesture;

    #[test]
    fn a_group_moves_its_members_together_as_one_step_and_reverses() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        s.new_group();
        let g = s.project.groups[0].id;
        s.change_membership(ids[2], g, |m| {
            m.volume = Some(Role::Follow);
            m.reverse_volume = true;
            m.pan = Some(Role::Follow);
            m.reverse_pan = true;
        });
        s.select_tracks(&ids[3..4]);
        s.mix_gesture(ids[0], false, -1.0, Gesture::Begin);
        s.mix_gesture(ids[0], false, -6.0, Gesture::Commit);
        let db: Vec<f32> = s.project.tracks.iter().map(|t| t.volume_db).collect();
        assert_eq!(db[..3], [-6.0, -6.0, 6.0], "the follower moves the other way");
        assert_eq!(db[3], 0.0);
        s.undo();
        assert!(s.project.tracks.iter().all(|t| t.volume_db == 0.0), "one undo step");
        s.mix_gesture(ids[2], false, -3.0, Gesture::Step);
        assert_eq!(s.project.tracks[0].volume_db, 0.0, "a follower moves nothing");
        s.mix_gesture(ids[1], true, 0.5, Gesture::Step);
        assert_eq!(s.project.tracks.iter().map(|t| t.pan).collect::<Vec<_>>()[..3], [0.5, 0.5, -0.5]);
        s.toggle_track(ids[0], "Mute");
        assert!(s.project.tracks[0].mute && s.project.tracks[1].mute && !s.project.tracks[2].mute);
        s.set_auto_mode(ids[1], daw_core::Mode::Latch);
        assert!(s.project.tracks[..2].iter().all(|t| t.auto_mode == daw_core::Mode::Latch));
        s.toggle_track(ids[0], "Polarity");
        assert!(s.project.tracks[0].polarity && s.project.tracks[1].polarity && !s.project.tracks[2].polarity);
        s.control_gesture(ids[1], crate::track_selection::Control::Width, 0.4, Gesture::Step);
        let w: Vec<f32> = s.project.tracks.iter().map(|t| t.width).collect();
        assert!((w[0] - 0.4).abs() < 1e-5 && (w[1] - 0.4).abs() < 1e-5 && w[2] == 1.0, "{w:?}");
        crate::kit::control::hold_alone(true);
        s.mix_gesture(ids[0], false, -1.0, Gesture::Begin);
        s.mix_gesture(ids[0], false, -9.0, Gesture::Commit);
        crate::kit::control::hold_alone(false);
        assert_eq!((s.project.tracks[0].volume_db, s.project.tracks[1].volume_db), (-9.0, 0.0), "Shift moves one alone");
        s.change_group(g, "Off", |g| g.on = false);
        s.toggle_track(ids[0], "Solo");
        assert!(s.project.tracks[0].solo && !s.project.tracks[1].solo, "an off group links nothing");
    }

    #[test]
    fn cells_go_round_and_a_group_renames_and_goes() {
        assert_eq!(next_role(None), Some(Role::Both));
        assert_eq!(next_role(Some(Role::Follow)), None);
        assert_eq!(next_vca(Some(Vca::Lead)), Some(Vca::Follow));
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.selected = s.project.tracks.first().map(|t| t.id);
        s.new_group();
        let g = s.project.groups[0].id;
        s.group_renaming = Some(g);
        s.rename = rune_ui::TextEdit::new("Drums".to_string());
        s.finish_group_rename();
        assert_eq!(s.project.groups[0].name, "Drums");
        assert!(marks(&s, &s.project.tracks[0]).is_some());
        s.edit("Remove", Edit::DropGroup { id: g });
        assert!(s.project.groups.is_empty() && s.project.tracks.iter().all(|t| t.groups.is_empty()));
    }
}
