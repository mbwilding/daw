//! Track groups, as Reaper's: each track leads, follows or both in a group for each control, so
//! moving one moves the others; and VCA groups, where a lead's fader scales its followers' gain
//! without moving their faders.

use crate::project::{Item, ItemId, Project, Rgb, Track, TrackId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GroupId(pub u64);

/// A named, coloured group of tracks. Membership is on each track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Group {
    /// 0 for a new group: it gets an id when added.
    #[serde(default)]
    pub id: GroupId,
    pub name: String,
    pub color: Rgb,
    /// An off group links nothing, and its VCA leads scale nothing.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub on: bool,
}

/// How a track takes part in a group for one control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Moves the others and is moved by them.
    #[default]
    Both,
    /// Moves the others; nothing in the group moves it.
    Lead,
    /// Is moved; moving it moves nothing else.
    Follow,
}

impl Role {
    pub fn leads(self) -> bool {
        self != Role::Follow
    }

    pub fn follows(self) -> bool {
        self != Role::Lead
    }

    pub const ALL: [Role; 3] = [Role::Both, Role::Lead, Role::Follow];

    pub fn label(self) -> &'static str {
        match self {
            Role::Both => "Lead and follow",
            Role::Lead => "Lead",
            Role::Follow => "Follow",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vca {
    /// Its fader scales the followers' gain; its pan, mute and volume automation reach them too.
    Lead,
    Follow,
}

/// The controls a group links.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Param {
    Volume,
    Pan,
    Mute,
    Solo,
    Arm,
    AutoMode,
    Width,
    Polarity,
    /// Item edits and razor edits: a lead's items carry their edits to the followers' items
    /// that line up with them.
    MediaEdit,
}

impl Param {
    pub const ALL: [Param; 9] = [Param::Volume, Param::Pan, Param::Width, Param::Mute, Param::Solo, Param::Polarity, Param::Arm, Param::AutoMode, Param::MediaEdit];

    pub fn label(self) -> &'static str {
        match self {
            Param::Volume => "Volume",
            Param::Pan => "Pan",
            Param::Mute => "Mute",
            Param::Solo => "Solo",
            Param::Arm => "Record arm",
            Param::AutoMode => "Automation mode",
            Param::Width => "Width",
            Param::Polarity => "Polarity",
            Param::MediaEdit => "Media and razor edits",
        }
    }
}

/// How a track belongs to one group: its role for each linked control, its VCA role, and
/// whether its volume or pan moves the other way.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Membership {
    pub group: GroupId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_mode: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<Vca>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse_volume: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse_pan: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse_width: bool,
    /// Moved by this group, it doesn't go on to lead this group's other tracks, as REAPER's
    /// "do not lead when following".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_lead_when_following: bool,
    /// As a VCA follower, its leads scale its sound before its effects rather than at its fader.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vca_pre_fx: bool,
}

impl Membership {
    pub fn new(group: GroupId) -> Self {
        Membership { group, ..Membership::default() }
    }

    /// Lead and follow every control.
    pub fn all(group: GroupId) -> Self {
        let mut m = Membership::new(group);
        for p in Param::ALL {
            *m.role_mut(p) = Some(Role::Both);
        }
        m
    }

    pub fn role(&self, p: Param) -> Option<Role> {
        match p {
            Param::Volume => self.volume,
            Param::Pan => self.pan,
            Param::Mute => self.mute,
            Param::Solo => self.solo,
            Param::Arm => self.arm,
            Param::AutoMode => self.auto_mode,
            Param::Width => self.width,
            Param::Polarity => self.polarity,
            Param::MediaEdit => self.media,
        }
    }

    pub fn role_mut(&mut self, p: Param) -> &mut Option<Role> {
        match p {
            Param::Volume => &mut self.volume,
            Param::Pan => &mut self.pan,
            Param::Mute => &mut self.mute,
            Param::Solo => &mut self.solo,
            Param::Arm => &mut self.arm,
            Param::AutoMode => &mut self.auto_mode,
            Param::Width => &mut self.width,
            Param::Polarity => &mut self.polarity,
            Param::MediaEdit => &mut self.media,
        }
    }

    pub fn reversed(&self, p: Param) -> bool {
        match p {
            Param::Volume => self.reverse_volume,
            Param::Pan => self.reverse_pan,
            Param::Width => self.reverse_width,
            _ => false,
        }
    }

    /// Takes part in nothing, so it's left off the track.
    pub fn is_empty(&self) -> bool {
        Param::ALL.iter().all(|&p| self.role(p).is_none()) && self.vca.is_none()
    }
}

impl Track {
    pub fn membership(&self, group: GroupId) -> Option<&Membership> {
        self.groups.iter().find(|m| m.group == group)
    }
}

/// The groups that are on.
fn live(groups: &[Group]) -> impl Fn(GroupId) -> bool + '_ {
    move |id| groups.iter().any(|g| g.id == id && g.on)
}

/// The tracks a change to `param` on `id` reaches through its groups, each with whether it
/// moves the other way, `id` first. A track that follows and also leads in another group
/// passes the change on, as in Reaper.
pub fn linked(p: &Project, id: TrackId, param: Param) -> Vec<(TrackId, bool)> {
    let on = live(&p.groups);
    let mut out = vec![(id, false)];
    let mut k = 0;
    while let Some(&(at, flip)) = out.get(k) {
        let following = k > 0;
        k += 1;
        let Some(t) = p.track(at) else { continue };
        for m in t.groups.iter().filter(|m| on(m.group) && m.role(param).is_some_and(Role::leads) && !(following && m.no_lead_when_following)) {
            for other in &p.tracks {
                if out.iter().any(|(x, _)| *x == other.id) {
                    continue;
                }
                if let Some(f) = other.membership(m.group).filter(|f| f.role(param).is_some_and(Role::follows)) {
                    out.push((other.id, flip ^ (m.reversed(param) != f.reversed(param))));
                }
            }
        }
    }
    out
}

/// Which of a following track's items a lead's item edit reaches, as REAPER's options for
/// track media and razor edit grouping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaMatch {
    /// Items that start and end where the edited item does.
    #[default]
    StartAndEnd,
    /// Items that start or end where the edited item does.
    StartOrEnd,
    /// Items the edited item encloses.
    Enclosed,
}

/// How near two edges are to count as lined up.
pub const MEDIA_SLACK: f64 = 1e-3;

impl MediaMatch {
    pub const ALL: [MediaMatch; 3] = [MediaMatch::StartAndEnd, MediaMatch::StartOrEnd, MediaMatch::Enclosed];

    pub fn label(self) -> &'static str {
        match self {
            MediaMatch::StartAndEnd => "Items that start and end at the same time",
            MediaMatch::StartOrEnd => "Items that start or end at the same time",
            MediaMatch::Enclosed => "Items the edited item encloses",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            MediaMatch::StartAndEnd => "same",
            MediaMatch::StartOrEnd => "edge",
            MediaMatch::Enclosed => "enclosed",
        }
    }

    pub fn parse(key: &str) -> Option<MediaMatch> {
        MediaMatch::ALL.into_iter().find(|m| m.key() == key)
    }

    /// Whether an edit to `edited` reaches `other` on a following track.
    pub fn matches(self, edited: &Item, other: &Item) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= MEDIA_SLACK;
        let (start, end) = (near(edited.position, other.position), near(edited.end(), other.end()));
        match self {
            MediaMatch::StartAndEnd => start && end,
            MediaMatch::StartOrEnd => start || end,
            MediaMatch::Enclosed => other.position >= edited.position - MEDIA_SLACK && other.end() <= edited.end() + MEDIA_SLACK,
        }
    }
}

/// The tracks a media or razor edit on track `id` reaches through its groups, without `id`.
pub fn media_tracks(p: &Project, id: TrackId) -> Vec<TrackId> {
    linked(p, id, Param::MediaEdit).into_iter().skip(1).map(|x| x.0).collect()
}

/// Every item an edit to items `seeds` reaches, `seeds` first: the others in their item
/// groups, and the items lined up with them on tracks they lead in media edits, and so on
/// from those.
pub fn linked_items(p: &Project, seeds: &[ItemId], rule: MediaMatch) -> Vec<ItemId> {
    let mut out: Vec<ItemId> = Vec::with_capacity(seeds.len());
    for &id in seeds {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    let mut k = 0;
    while let Some(&id) = out.get(k) {
        k += 1;
        let Some((track, index)) = p.find_item(id) else { continue };
        let Some(item) = p.track(track).and_then(|t| t.items.get(index)) else { continue };
        if item.group != 0 {
            for other in p.tracks.iter().flat_map(|t| &t.items).filter(|i| i.group == item.group) {
                if !out.contains(&other.id) {
                    out.push(other.id);
                }
            }
        }
        for t in media_tracks(p, track).into_iter().filter_map(|t| p.track(t)) {
            for other in t.items.iter().filter(|i| rule.matches(item, i)) {
                if !out.contains(&other.id) {
                    out.push(other.id);
                }
            }
        }
    }
    out
}

/// `other` with the change from `old` to `new` made to it as well: the same moves of its start,
/// end and offset, the same lane step when it has `lanes` to step through, and the same value
/// of anything else that changed (fades, gain, mute, colour, rate and the rest). Its takes
/// stay its own.
pub fn mirror(old: &Item, new: &Item, other: &Item, lanes: Option<usize>) -> Item {
    let mut o = other.clone();
    let start = new.position - old.position;
    let end = new.end() - old.end();
    if start != 0.0 || end != 0.0 {
        let (a, b) = ((other.position + start).max(0.0), other.end() + end);
        if b - a > 1e-9 {
            o.position = a;
            o.length = b - a;
            o.offset = other.offset + (new.offset - old.offset);
        }
    }
    macro_rules! same {
        ($($f:ident),*) => {$( if new.$f != old.$f { o.$f = new.$f.clone(); } )*};
    }
    same!(fade_in, fade_out, fade_in_shape, fade_out_shape, fade_in_curve, fade_out_curve, gain_db, muted, color, timebase, looped);
    if new.active_take == old.active_take { same!(rate, pitch, preserve_pitch, channels); }
    if new.active_take != old.active_take && new.active_take < other.takes.len() {
        o.select_take(new.active_take);
    }
    if let Some(n) = lanes.filter(|_| new.lane != old.lane) {
        o.lane = (other.lane as i32 + new.lane as i32 - old.lane as i32).clamp(0, n.saturating_sub(1) as i32) as u16;
    }
    o.fade_in = o.fade_in.min(o.length);
    o.fade_out = o.fade_out.min(o.length - o.fade_in);
    o
}

/// The tracks, by index, that are VCA leads of track `k`: of every on group it follows in,
/// and their leads in turn, never `k` itself.
pub fn vca_leads(tracks: &[Track], groups: &[Group], k: usize) -> Vec<usize> {
    let on = live(groups);
    let leads_of = |g: GroupId| tracks.iter().enumerate().filter(move |(_, t)| t.membership(g).is_some_and(|m| m.vca == Some(Vca::Lead))).map(|(j, _)| j);
    let mut out: Vec<usize> = Vec::new();
    let mut todo = vec![k];
    while let Some(at) = todo.pop() {
        for m in tracks[at].groups.iter().filter(|m| m.vca == Some(Vca::Follow) && on(m.group)) {
            for j in leads_of(m.group) {
                if j != k && !out.contains(&j) {
                    out.push(j);
                    todo.push(j);
                }
            }
        }
    }
    out
}

/// Whether track `k` hears VCA lead `lead` before its effects: it follows the lead pre-FX in
/// an on group the lead leads.
pub fn vca_pre_fx(tracks: &[Track], groups: &[Group], k: usize, lead: usize) -> bool {
    let on = live(groups);
    let (Some(t), Some(l)) = (tracks.get(k), tracks.get(lead)) else { return false };
    t.groups.iter().any(|m| m.vca == Some(Vca::Follow) && m.vca_pre_fx && on(m.group) && l.membership(m.group).is_some_and(|x| x.vca == Some(Vca::Lead)))
}

/// Whether any on group has a VCA in it, to skip looking for leads when none does.
pub fn any_vca(tracks: &[Track], groups: &[Group]) -> bool {
    let on = live(groups);
    tracks.iter().any(|t| t.groups.iter().any(|m| m.vca.is_some() && on(m.group)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(n: usize) -> (Project, Vec<TrackId>) {
        let mut p = Project::default();
        for _ in 0..n {
            let t = p.new_track();
            p.tracks.push(t);
        }
        let ids = p.tracks.iter().map(|t| t.id).collect();
        (p, ids)
    }

    fn group(p: &mut Project) -> GroupId {
        let id = GroupId(p.alloc_id().0);
        p.groups.push(Group { id, name: "Drums".into(), color: Rgb(0xFF8A4C), on: true });
        id
    }

    #[test]
    fn leads_move_followers_and_followers_move_nothing() {
        let (mut p, ids) = project(4);
        let g = group(&mut p);
        p.tracks[0].groups.push(Membership { volume: Some(Role::Lead), ..Membership::new(g) });
        p.tracks[1].groups.push(Membership { volume: Some(Role::Follow), ..Membership::new(g) });
        p.tracks[2].groups.push(Membership { volume: Some(Role::Both), reverse_volume: true, ..Membership::new(g) });
        assert_eq!(linked(&p, ids[0], Param::Volume), vec![(ids[0], false), (ids[1], false), (ids[2], true)]);
        assert_eq!(linked(&p, ids[1], Param::Volume), vec![(ids[1], false)], "a follower leads nothing");
        assert_eq!(linked(&p, ids[2], Param::Volume), vec![(ids[2], false), (ids[1], true)], "a lead only track isn't moved");
        assert_eq!(linked(&p, ids[0], Param::Pan), vec![(ids[0], false)], "pan isn't linked");
        p.groups[0].on = false;
        assert_eq!(linked(&p, ids[0], Param::Volume).len(), 1, "an off group links nothing");
    }

    #[test]
    fn a_follower_that_leads_elsewhere_passes_it_on() {
        let (mut p, ids) = project(3);
        let (a, b) = (group(&mut p), group(&mut p));
        p.tracks[0].groups.push(Membership { mute: Some(Role::Both), ..Membership::new(a) });
        p.tracks[1].groups.push(Membership { mute: Some(Role::Both), ..Membership::new(a) });
        p.tracks[1].groups.push(Membership { mute: Some(Role::Lead), ..Membership::new(b) });
        p.tracks[2].groups.push(Membership { mute: Some(Role::Follow), ..Membership::new(b) });
        let got: Vec<TrackId> = linked(&p, ids[0], Param::Mute).into_iter().map(|x| x.0).collect();
        assert_eq!(got, ids);
    }

    #[test]
    fn vca_leads_chain_and_skip_off_groups() {
        let (mut p, _) = project(4);
        let (a, b) = (group(&mut p), group(&mut p));
        p.tracks[0].groups.push(Membership { vca: Some(Vca::Lead), ..Membership::new(a) });
        p.tracks[1].groups.push(Membership { vca: Some(Vca::Follow), ..Membership::new(a) });
        p.tracks[2].groups.push(Membership { vca: Some(Vca::Lead), ..Membership::new(b) });
        p.tracks[0].groups.push(Membership { vca: Some(Vca::Follow), ..Membership::new(b) });
        assert_eq!(vca_leads(&p.tracks, &p.groups, 1), vec![0, 2], "the lead's own lead reaches it");
        assert_eq!(vca_leads(&p.tracks, &p.groups, 0), vec![2]);
        assert!(vca_leads(&p.tracks, &p.groups, 3).is_empty());
        p.groups[1].on = false;
        assert_eq!(vca_leads(&p.tracks, &p.groups, 1), vec![0]);
        assert!(any_vca(&p.tracks, &p.groups));
    }
}
