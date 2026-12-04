//! Keeping copies of one project the same across a shared session. Each person's changes are
//! found by comparing the project with how it last was, as edits that name tracks, items and
//! effects by id, so they land on the right thing whatever else has changed meanwhile.
//! Personal and machine state (solo, arming, inputs, folding, heights) never takes part.
//!
//! Ids made by different people never collide: person `n` hands out ids from `n << PEER_SHIFT`.

use crate::edit::Edit;
use crate::project::{FxSlot, Item, Project, Track, TrackId};

/// The bits below a person's number in an id.
pub const PEER_SHIFT: u32 = 40;

/// The person whose range `id` is in: 0 for the host.
pub fn peer_of(id: u64) -> u64 {
    id >> PEER_SHIFT
}

impl Track {
    /// Clear what belongs to one person or machine, for a track arriving from someone else.
    pub fn reset_personal(&mut self) {
        let Track { solo, listen_mute, armed, lanes, midi_out, monitor, input, collapsed, show_automation, height, output, .. } = self;
        *solo = false;
        *listen_mute = false;
        *armed = false;
        *lanes = false;
        *midi_out = None;
        *monitor = false;
        *input = Default::default();
        *collapsed = false;
        *show_automation = false;
        *height = None;
        *output = Default::default();
    }

    /// Take what belongs to one person or machine from `from`.
    pub fn keep_personal(&mut self, from: &Track) {
        self.solo = from.solo;
        self.listen_mute = from.listen_mute;
        self.armed = from.armed;
        self.lanes = from.lanes;
        self.midi_out = from.midi_out.clone();
        self.monitor = from.monitor;
        self.input = from.input;
        self.collapsed = from.collapsed;
        self.show_automation = from.show_automation;
        self.height = from.height;
        self.output = from.output.clone();
    }
}

impl Project {
    /// Take each track's personal state from `from`, and the project's own: its name, looping,
    /// the metronome and where new ids come from.
    pub fn keep_personal(&mut self, from: &Project) {
        for t in &mut self.tracks {
            if let Some(f) = from.track(t.id) {
                t.keep_personal(f);
            } else {
                t.reset_personal();
            }
        }
        self.name = from.name.clone();
        self.looping = from.looping;
        self.metronome = from.metronome;
        self.next_id = from.next_id;
        self.master.outputs = from.master.outputs.clone();
    }

    /// Note an id in use, so ids handed out later from the same person's range come after it.
    pub fn note_id(&mut self, id: u64) {
        if peer_of(id) == peer_of(self.next_id) {
            self.next_id = self.next_id.max(id + 1);
        }
    }

    /// Where person `peer`'s new ids start: after every id of theirs already in the project.
    pub fn first_id(&self, peer: u64) -> u64 {
        let ids = self.tracks.iter().map(|t| t.id.0).chain(self.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id.0)));
        let start = (peer << PEER_SHIFT).max(1);
        ids.filter(|&id| peer_of(id) == peer).map(|id| id + 1).max().unwrap_or(start).max(start)
    }
}

/// The edits that turn `a` into `b`, leaving personal state alone. Applied to `a` in order,
/// they give `b`'s song and mix.
pub fn diff(a: &Project, b: &Project) -> Vec<Edit> {
    let Project { name: _, tempo, tracks, master, regions, markers, loop_range, looping: _, metronome: _, key, key_snap, next_id: _ } = b;
    let mut out = Vec::new();
    for t in &a.tracks {
        if b.track(t.id).is_none() {
            out.push(Edit::RemoveTrack { id: t.id });
        }
    }
    for t in tracks {
        let Some(old) = a.track(t.id) else { continue };
        for i in &old.items {
            if !t.items.iter().any(|x| x.id == i.id) {
                out.push(Edit::DropItem { track: t.id, id: i.id });
            }
        }
        for s in &old.fx {
            if !t.fx.iter().any(|x| x.id == s.id) {
                out.push(Edit::DropSlot { owner: Some(t.id), id: s.id });
            }
        }
    }
    for s in &a.master.fx {
        if !master.fx.iter().any(|x| x.id == s.id) {
            out.push(Edit::DropSlot { owner: None, id: s.id });
        }
    }
    let mut order: Vec<TrackId> = a.tracks.iter().map(|t| t.id).filter(|&id| b.track(id).is_some()).collect();
    for (k, t) in tracks.iter().enumerate() {
        if order.get(k) == Some(&t.id) {
            continue;
        }
        if let Some(from) = order.iter().position(|&id| id == t.id) {
            order.remove(from);
            out.push(Edit::MoveTrack { id: t.id, index: k });
        } else {
            let mut fresh = t.clone();
            fresh.reset_personal();
            out.push(Edit::InsertTrack { index: k, track: Box::new(fresh) });
        }
        order.insert(k.min(order.len()), t.id);
    }
    for t in tracks {
        if let Some(old) = a.track(t.id) {
            track(old, t, &mut out);
        }
    }
    if a.master.volume_db != master.volume_db {
        out.push(Edit::MasterVolume { db: master.volume_db });
    }
    if a.master.pan != master.pan {
        out.push(Edit::MasterPan { pan: master.pan });
    }
    slots(None, &a.master.fx, &master.fx, &mut out);
    if &a.tempo != tempo {
        out.push(Edit::SetTempo { tempo: Box::new(tempo.clone()) });
    }
    if &a.markers != markers {
        out.push(Edit::SetMarkers { markers: markers.clone() });
    }
    if &a.regions != regions {
        out.push(Edit::SetRegions { regions: regions.clone() });
    }
    if a.loop_range != *loop_range {
        out.push(Edit::SetLoop { range: *loop_range });
    }
    if (a.key, a.key_snap) != (*key, *key_snap) {
        out.push(Edit::SetKey { key: *key, snap: *key_snap });
    }
    out
}

fn track(a: &Track, b: &Track, out: &mut Vec<Edit>) {
    let Track {
        id,
        name,
        color,
        volume_db,
        pan,
        mono,
        mute,
        listen_mute: _,
        solo: _,
        armed: _,
        lanes: _,
        midi_out: _,
        monitor: _,
        input: _,
        parent,
        collapsed: _,
        items,
        fx,
        sends,
        automation,
        show_automation: _,
        height: _,
        output: _,
        plugin_out,
        auto_mode,
        frozen,
    } = b;
    let id = *id;
    if &a.name != name {
        out.push(Edit::Rename { id, name: name.clone() });
    }
    if &a.color != color {
        out.push(Edit::Color { id, color: *color });
    }
    if &a.volume_db != volume_db {
        out.push(Edit::Volume { id, db: *volume_db });
    }
    if &a.pan != pan {
        out.push(Edit::Pan { id, pan: *pan });
    }
    if &a.mute != mute {
        out.push(Edit::Mute { id, on: *mute });
    }
    if &a.mono != mono {
        out.push(Edit::Mono { id, on: *mono });
    }
    if &a.parent != parent {
        out.push(Edit::Parent { id, parent: *parent });
    }
    if &a.sends != sends {
        out.push(Edit::SetSends { id, sends: sends.clone() });
    }
    if &a.automation != automation {
        out.push(Edit::SetAutomation { id, lanes: automation.clone() });
    }
    if &a.plugin_out != plugin_out {
        out.push(Edit::PluginOut { id, out: *plugin_out });
    }
    if &a.auto_mode != auto_mode {
        out.push(Edit::AutoMode { id, mode: *auto_mode });
    }
    if &a.frozen != frozen {
        out.push(Edit::Freeze { id, frozen: frozen.clone() });
    }
    let mut now: Vec<&Item> = a.items.iter().filter(|i| items.iter().any(|x| x.id == i.id)).collect();
    for (k, item) in items.iter().enumerate() {
        if now.get(k).is_some_and(|i| *i == item) {
            continue;
        }
        if let Some(from) = now.iter().position(|i| i.id == item.id) {
            now.remove(from);
        }
        now.insert(k.min(now.len()), item);
        out.push(Edit::PutItem { track: id, index: k, item: Box::new(item.clone()) });
    }
    slots(Some(id), &a.fx, fx, out);
}

fn slots(owner: Option<TrackId>, a: &[FxSlot], b: &[FxSlot], out: &mut Vec<Edit>) {
    let mut now: Vec<&FxSlot> = a.iter().filter(|s| b.iter().any(|x| x.id == s.id)).collect();
    for (k, slot) in b.iter().enumerate() {
        if now.get(k).is_some_and(|s| *s == slot) {
            continue;
        }
        if let Some(from) = now.iter().position(|s| s.id == slot.id) {
            now.remove(from);
        }
        now.insert(k.min(now.len()), slot);
        out.push(Edit::PutSlot { owner, index: k, slot: Box::new(slot.clone()) });
    }
}

/// Every media file an item plays, to rewrite where it is.
pub fn item_paths(i: &mut Item, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    for take in &mut i.takes {
        if let crate::project::Source::Audio { path } | crate::project::Source::Image { path } = &mut take.source {
            f(path);
        }
    }
}

pub fn slot_paths(s: &mut FxSlot, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    if let Some(p) = s.impulse.as_mut() {
        f(p);
    }
    if let Some(i) = s.instrument.as_mut() {
        for p in i.files_mut() {
            f(p);
        }
    }
}

pub fn track_paths(t: &mut Track, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    for i in &mut t.items {
        item_paths(i, f);
    }
    for s in &mut t.fx {
        slot_paths(s, f);
    }
    if let Some(z) = t.frozen.as_mut() {
        f(&mut z.path);
    }
}

/// Every media file the project uses.
pub fn project_paths(p: &mut Project, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    for t in &mut p.tracks {
        track_paths(t, f);
    }
    for s in &mut p.master.fx {
        slot_paths(s, f);
    }
}

/// Every media file an edit names.
pub fn edit_paths(e: &mut Edit, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    match e {
        Edit::InsertTrack { track, .. } => track_paths(track, f),
        Edit::SetItems { items, .. } => items.iter_mut().for_each(|i| item_paths(i, f)),
        Edit::InsertItem { item, .. } | Edit::SetItem { item, .. } | Edit::PutItem { item, .. } => item_paths(item, f),
        Edit::SetFx { fx, .. } => fx.iter_mut().for_each(|s| slot_paths(s, f)),
        Edit::PutSlot { slot, .. } => slot_paths(slot, f),
        Edit::Freeze { frozen: Some(z), .. } => f(&mut z.path),
        Edit::Batch(steps) => steps.iter_mut().for_each(|s| edit_paths(s, f)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Marker;

    fn shared(mut p: Project, personal: &Project) -> Project {
        p.keep_personal(personal);
        p
    }

    #[test]
    fn the_difference_applied_makes_the_same_song_and_mix() {
        let a = crate::example::song();
        let mut b = a.clone();
        let (t0, t1) = (b.tracks[0].id, b.tracks[1].id);
        b.tracks[0].volume_db = -7.5;
        b.tracks[1].mute = true;
        b.tracks[1].solo = true;
        b.tracks[2].armed = true;
        b.tracks[2].height = Some(140.0);
        let moved = b.tracks[0].items.remove(0);
        b.tracks[1].items.insert(0, moved);
        b.tracks[1].items.swap(0, 1);
        if let Some(i) = b.tracks[1].items.last_mut() {
            i.gain_db = 3.0;
        }
        let mut fresh = b.new_track();
        fresh.name = "Keys".into();
        fresh.solo = true;
        b.tracks.insert(1, fresh);
        let last = b.tracks.pop().unwrap();
        b.tracks.insert(0, last);
        b.tracks.retain(|t| t.id != t1);
        b.tracks.iter_mut().find(|t| t.id == t0).unwrap().fx.push(FxSlot::builtin(crate::fx::Builtin::new("EQ").unwrap()));
        crate::FxSlot::number(&mut b.tracks.iter_mut().find(|t| t.id == t0).unwrap().fx);
        b.master.fx.reverse();
        b.markers.push(Marker { position: 9.0, name: "Bridge".into() });
        b.markers.sort_by(|x, y| x.position.total_cmp(&y.position));
        b.loop_range = (2.0, 6.0);
        b.looping = !a.looping;
        b.tempo.bpm = 97.0;
        let edits = diff(&a, &b);
        let mut c = a.clone();
        for e in edits {
            e.apply(&mut c).unwrap();
        }
        let got = shared(c.clone(), &b);
        assert_eq!(got, b, "everything shared matches");
        assert!(!c.tracks.iter().any(|t| t.solo || t.armed || t.height.is_some()), "nothing personal travelled");
        assert_eq!(c.looping, a.looping);
        assert!(diff(&shared(c, &b), &b).is_empty());
    }

    #[test]
    fn personal_changes_make_no_edits_and_ids_keep_to_their_ranges() {
        let a = crate::example::song();
        let mut b = a.clone();
        for t in &mut b.tracks {
            t.solo = true;
            t.armed = true;
            t.collapsed = true;
            t.input.channel = 3;
        }
        b.metronome = !a.metronome;
        assert!(diff(&a, &b).is_empty());
        let mut p = a.clone();
        let guest = p.first_id(3);
        assert_eq!(peer_of(guest), 3);
        p.note_id(guest + 10);
        assert!(peer_of(p.next_id) == 0, "a guest's ids don't move the host's on");
        p.next_id = guest;
        let t = p.new_track();
        assert_eq!(peer_of(t.id.0), 3);
        p.tracks.push(t);
        assert!(p.first_id(3) > guest);
    }
}
