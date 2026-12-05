//! Keeping copies of one project the same across a shared session. Each person's changes are
//! found by comparing the project with how it last was, as edits that name tracks, items and
//! effects by id, so they land on the right thing whatever else has changed meanwhile.
//! Personal and machine state (solo, arming, inputs, folding, heights) never takes part.
//!
//! Ids made by different people never collide: person `n` hands out ids from `n << PEER_SHIFT`.

use crate::edit::Edit;
use crate::project::{FxSlot, Item, Project, Track, TrackId};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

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
    /// the metronome, where new ids come from and this machine's MIDI mappings.
    pub fn keep_personal(&mut self, from: &Project) {
        let by_id = by_id(&from.tracks);
        for t in &mut self.tracks {
            if let Some(f) = by_id.get(&t.id) {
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
        self.midi_maps.clone_from(&from.midi_maps);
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
    let Project { name: _, tempo, tracks, master, regions, markers, loop_range, looping: _, metronome: _, key, key_snap, next_id: _, midi_maps: _ } = b;
    let mut out = Vec::new();
    let was = by_id(&a.tracks);
    out.extend(dropped(&a.tracks, tracks, |t| t.id).map(|id| Edit::RemoveTrack { id }));
    for t in tracks {
        let Some(old) = was.get(&t.id) else { continue };
        out.extend(dropped(&old.items, &t.items, |i| i.id).map(|id| Edit::DropItem { track: t.id, id }));
        out.extend(dropped(&old.fx, &t.fx, |s| s.id).map(|id| Edit::DropSlot { owner: Some(t.id), id }));
    }
    out.extend(dropped(&a.master.fx, &master.fx, |s| s.id).map(|id| Edit::DropSlot { owner: None, id }));
    reorder(&a.tracks, tracks, |t| t.id, |x, y| x.id == y.id, |index, t, moved| {
        out.push(if moved {
            Edit::MoveTrack { id: t.id, index }
        } else {
            let mut fresh = t.clone();
            fresh.reset_personal();
            Edit::InsertTrack { index, track: Box::new(fresh) }
        })
    });
    for t in tracks {
        if let Some(old) = was.get(&t.id) {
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
    reorder(&a.items, items, |i| i.id, Item::eq, |index, item, _| out.push(Edit::PutItem { track: id, index, item: Box::new(item.clone()) }));
    slots(Some(id), &a.fx, fx, out);
}

fn slots(owner: Option<TrackId>, a: &[FxSlot], b: &[FxSlot], out: &mut Vec<Edit>) {
    reorder(a, b, |s| s.id, FxSlot::eq, |index, slot, _| out.push(Edit::PutSlot { owner, index, slot: Box::new(slot.clone()) }));
}

/// Tracks by id; the first of any sharing one, as [`Project::track`] finds.
fn by_id(tracks: &[Track]) -> HashMap<TrackId, &Track> {
    let mut map = HashMap::with_capacity(tracks.len());
    for t in tracks {
        map.entry(t.id).or_insert(t);
    }
    map
}

/// The ids of what's in `a` but not `b`, in `a`'s order.
fn dropped<'x, T, K: Eq + Hash + 'x>(a: &'x [T], b: &[T], id: impl Fn(&T) -> K + 'x) -> impl Iterator<Item = K> + 'x {
    let kept: HashSet<K> = b.iter().map(&id).collect();
    a.iter().map(id).filter(move |k| !kept.contains(k))
}

/// Walk `b` in order against what `a` has of it, calling `put` with each index where what's
/// there isn't `same` as `b`'s, and whether `a` had it somewhere else. Applied in turn, those
/// puts turn the one order into the other.
fn reorder<'x, T, K: Eq + Hash>(a: &'x [T], b: &'x [T], id: impl Fn(&T) -> K, same: impl Fn(&T, &T) -> bool, mut put: impl FnMut(usize, &'x T, bool)) {
    let kept: HashSet<K> = b.iter().map(&id).collect();
    let mut now: Vec<&T> = a.iter().filter(|x| kept.contains(&id(x))).collect();
    for (k, x) in b.iter().enumerate() {
        if now.get(k).is_some_and(|n| same(n, x)) {
            continue;
        }
        let from = now.iter().position(|n| id(n) == id(x));
        if let Some(from) = from {
            now.remove(from);
        }
        now.insert(k.min(now.len()), x);
        put(k, x, from.is_some());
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
