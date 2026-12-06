//! Keeping copies of one project the same across a shared session. Each person's changes are
//! found by comparing the project with how it last was, as edits that name tracks, items and
//! effects by id, so they land on the right thing whatever else has changed meanwhile.
//! Personal and machine state (solo, arming, inputs, folding, heights) never takes part.
//!
//! Ids made by different people never collide: person `n` hands out ids from `n << PEER_SHIFT`.

use crate::edit::Edit;
use crate::project::{FxSlot, Item, Project, Track, TrackId, TrackSend};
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
        let Track { solo, listen_mute, armed, lanes, midi_out, monitor, input, collapsed, show_automation, height, output, solo_plain, solo_defeat, hide_in_mixer, hide_in_arrange, mixer_collapsed, meter, .. } = self;
        *solo = false;
        *solo_plain = false;
        *solo_defeat = false;
        *hide_in_mixer = false;
        *hide_in_arrange = false;
        *mixer_collapsed = false;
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
        *meter = Default::default();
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
        self.solo_plain = from.solo_plain;
        self.solo_defeat = from.solo_defeat;
        self.hide_in_mixer = from.hide_in_mixer;
        self.hide_in_arrange = from.hide_in_arrange;
        self.mixer_collapsed = from.mixer_collapsed;
        self.meter = from.meter;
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
        self.solo_cuts_parent = from.solo_cuts_parent;
        self.ripple = from.ripple;
        self.next_id = from.next_id;
        self.master.outputs = from.master.outputs.clone();
        self.master.mono = from.master.mono;
        self.master.show_automation = from.master.show_automation;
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
        let ids = self.tracks.iter().map(|t| t.id.0).chain(self.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id.0).chain(t.sends.iter().map(|s| s.id.0)))).chain(self.groups.iter().map(|g| g.id.0));
        let start = (peer << PEER_SHIFT).max(1);
        ids.filter(|&id| peer_of(id) == peer).map(|id| id + 1).max().unwrap_or(start).max(start)
    }
}

/// The edits that turn `a` into `b`, leaving personal state alone. Applied to `a` in order,
/// they give `b`'s song and mix.
pub fn diff(a: &Project, b: &Project) -> Vec<Edit> {
    let Project { name: _, tempo, tracks, master, regions, markers, loop_range, looping: _, metronome: _, key, key_snap, next_id: _, midi_maps: _, groups, pan_law, solo_cuts_parent: _, timebase, tempo_timebase, marker_timebase, region_timebase, follow_tempo, notes, sample_rate, auto_crossfade, preserve_pitch, frame_rate, video, whole_matrix, ripple: _, opened: _ } = b;
    let mut out = Vec::new();
    let was = by_id(&a.tracks);
    out.extend(dropped(&a.tracks, tracks, |t| t.id).map(|id| Edit::RemoveTrack { id }));
    for t in tracks {
        let Some(old) = was.get(&t.id) else { continue };
        out.extend(dropped(&old.items, &t.items, |i| i.id).map(|id| Edit::DropItem { track: t.id, id }));
        out.extend(dropped(&old.fx, &t.fx, |s| s.id).map(|id| Edit::DropSlot { owner: Some(t.id), id }));
        out.extend(dropped(&old.sends, &t.sends, |s| s.id).map(|send| Edit::DropSend { id: t.id, send }));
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
    out.extend(dropped(&a.groups, groups, |g| g.id).map(|id| Edit::DropGroup { id }));
    reorder(&a.groups, groups, |g| g.id, crate::group::Group::eq, |index, g, _| out.push(Edit::PutGroup { index, group: g.clone() }));
    let mut counts = Vec::new();
    for t in tracks {
        if let Some(old) = was.get(&t.id) {
            track(old, t, &mut out, &mut counts);
        }
    }
    out.extend(counts);
    if a.master.volume_db != master.volume_db {
        out.push(Edit::MasterVolume { db: master.volume_db });
    }
    if a.master.pan != master.pan {
        out.push(Edit::MasterPan { pan: master.pan });
    }
    if a.master.mute != master.mute {
        out.push(Edit::MasterMute { on: master.mute });
    }
    if a.master.polarity != master.polarity {
        out.push(Edit::MasterPolarity { on: master.polarity });
    }
    if a.master.automation != master.automation {
        out.push(Edit::MasterAutomation { lanes: master.automation.clone() });
    }
    if a.master.auto_mode != master.auto_mode {
        out.push(Edit::MasterAutoMode { mode: master.auto_mode });
    }
    if a.master.channels != master.channels {
        out.push(Edit::MasterChannels { channels: master.channels });
    }
    if a.master.fx_oversample != master.fx_oversample {
        out.push(Edit::ChainOversample { owner: None, oversample: master.fx_oversample });
    }
    if a.pan_law != *pan_law {
        out.push(Edit::ProjectPanLaw { law: *pan_law });
    }
    slots(None, &a.master.fx, &master.fx, &mut out);
    if &a.tempo != tempo {
        out.push(Edit::SetTempo { tempo: Box::new(tempo.clone()), retime: false });
    }
    if &a.markers != markers {
        out.push(Edit::SetMarkers { markers: markers.clone() });
    }
    if &a.regions != regions {
        out.push(Edit::SetRegions { regions: regions.clone() });
    }
    if a.timebase != *timebase {
        out.push(Edit::ProjectTimebase { timebase: *timebase });
    }
    if a.tempo_timebase != *tempo_timebase {
        out.push(Edit::TempoTimebase { timebase: *tempo_timebase });
    }
    if a.marker_timebase != *marker_timebase {
        out.push(Edit::MarkerTimebase { timebase: *marker_timebase });
    }
    if a.region_timebase != *region_timebase {
        out.push(Edit::RegionTimebase { timebase: *region_timebase });
    }
    if a.follow_tempo != *follow_tempo {
        out.push(Edit::FollowTempo { on: *follow_tempo });
    }
    if a.loop_range != *loop_range {
        out.push(Edit::SetLoop { range: *loop_range });
    }
    if (a.key, a.key_snap) != (*key, *key_snap) {
        out.push(Edit::SetKey { key: *key, snap: *key_snap });
    }
    if &a.notes != notes {
        out.push(Edit::ProjectNotes { notes: notes.clone() });
    }
    if a.sample_rate != *sample_rate {
        out.push(Edit::ProjectRate { rate: *sample_rate });
    }
    if a.auto_crossfade != *auto_crossfade {
        out.push(Edit::AutoCrossfade { on: *auto_crossfade });
    }
    if a.preserve_pitch != *preserve_pitch {
        out.push(Edit::PreservePitch { on: *preserve_pitch });
    }
    if a.frame_rate != *frame_rate {
        out.push(Edit::FrameRate { rate: *frame_rate });
    }
    if a.video != *video {
        out.push(Edit::ProjectVideo { video: *video });
    }
    if &a.whole_matrix != whole_matrix {
        out.push(Edit::WholeMatrix { row: whole_matrix.clone() });
    }
    out
}

/// The edits that bring track `a` to `b`. Channel counts go to `counts`, to follow every route
/// that would raise them.
fn track(a: &Track, b: &Track, out: &mut Vec<Edit>, counts: &mut Vec<Edit>) {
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
        groups,
        solo_plain: _,
        solo_defeat: _,
        hide_in_mixer: _,
        hide_in_arrange: _,
        mixer_collapsed: _,
        polarity,
        pan_mode,
        width,
        dual_pan,
        pan_law,
        parent_send,
        meter: _,
        channels,
        parent_chans,
        timebase,
        fixed_lanes,
        play_offset,
        notes,
        input_fx,
        fx_oversample,
        input_fx_oversample,
        spacer,
        note_names,
        note_order,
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
    reorder(&a.sends, sends, |s| s.id, TrackSend::eq, |index, send, _| out.push(Edit::PutSend { id, index: Some(index), send: Box::new(send.clone()) }));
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
    for m in groups.iter().filter(|m| a.membership(m.group) != Some(m)) {
        out.push(Edit::SetMembership { id, membership: m.clone() });
    }
    for m in a.groups.iter().filter(|m| b.membership(m.group).is_none()) {
        out.push(Edit::SetMembership { id, membership: crate::group::Membership::new(m.group) });
    }
    if &a.polarity != polarity {
        out.push(Edit::Polarity { id, on: *polarity });
    }
    if &a.pan_mode != pan_mode {
        out.push(Edit::PanMode { id, mode: *pan_mode });
    }
    if &a.width != width {
        out.push(Edit::Width { id, width: *width });
    }
    if &a.dual_pan != dual_pan {
        out.push(Edit::DualPan { id, pan: *dual_pan });
    }
    if &a.pan_law != pan_law {
        out.push(Edit::PanLaw { id, law: *pan_law });
    }
    if &a.parent_send != parent_send {
        out.push(Edit::ParentSend { id, on: *parent_send });
    }
    if &a.channels != channels {
        counts.push(Edit::Channels { id, channels: *channels });
    }
    if &a.parent_chans != parent_chans {
        out.push(Edit::ParentChannels { id, chans: *parent_chans });
    }
    if &a.timebase != timebase {
        out.push(Edit::TrackTimebase { id, timebase: *timebase });
    }
    if &a.fixed_lanes != fixed_lanes {
        out.push(Edit::FixedLanes { id, lanes: fixed_lanes.clone() });
    }
    if &a.play_offset != play_offset {
        out.push(Edit::PlayOffset { id, secs: *play_offset });
    }
    if &a.notes != notes {
        out.push(Edit::TrackNotes { id, notes: notes.clone() });
    }
    if &a.spacer != spacer {
        out.push(Edit::Spacer { id, height: *spacer });
    }
    if &a.note_names != note_names {
        out.push(Edit::NoteNames { id, names: note_names.clone() });
    }
    if &a.note_order != note_order {
        out.push(Edit::NoteOrder { id, order: note_order.clone() });
    }
    reorder(&a.items, items, |i| i.id, Item::eq, |index, item, _| out.push(Edit::PutItem { track: id, index, item: Box::new(item.clone()) }));
    slots(Some(id), &a.fx, fx, out);
    if &a.fx_oversample != fx_oversample {
        out.push(Edit::ChainOversample { owner: Some(id), oversample: *fx_oversample });
    }
    if &a.input_fx_oversample != input_fx_oversample {
        out.push(Edit::ChainOversample { owner: Some(id.input_chain()), oversample: *input_fx_oversample });
    }
    if &a.input_fx != input_fx {
        out.push(Edit::SetFx { owner: Some(id.input_chain()), fx: input_fx.clone() });
    }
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
        match &mut take.source {
            crate::project::Source::Audio { path, .. } | crate::project::Source::Image { path } => f(path),
            crate::project::Source::Click(c) => c.samples_mut().for_each(&mut *f),
            crate::project::Source::Midi { .. } => {}
        }
    }
}

pub fn slot_paths(s: &mut FxSlot, f: &mut dyn FnMut(&mut std::path::PathBuf)) {
    if let Some(p) = s.impulse.as_mut().filter(|p| !crate::builtin::is_builtin(p)) {
        f(p);
    }
    if let Some(p) = s.model.as_mut().filter(|p| !crate::builtin::is_builtin(p)) {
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
        b.tracks[2].fixed_lanes = Some(crate::project::FixedLanes::new(3));
        b.tracks[2].items.iter_mut().for_each(|i| i.lane = 2);
        b.tracks[2].automation.push(crate::Lane { normalised: true, ..crate::Lane::new(crate::Target::Param { fx: 1, param: 4 }) });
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
        b.tempo_timebase = crate::Anchor::Time;
        b.marker_timebase = Some(crate::Anchor::Beats);
        b.region_timebase = Some(crate::Anchor::Time);
        b.follow_tempo = Some(false);
        b.video = crate::video::ProjectVideo { size: Some((1280, 720)), resize_output: true, ..Default::default() };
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
    fn groups_and_membership_travel_and_solo_modes_and_layout_stay() {
        use crate::group::{Group, GroupId, Membership, Vca};
        let a = crate::example::song();
        let mut b = a.clone();
        let g = GroupId(b.alloc_id().0);
        b.groups.push(Group { id: g, name: "Bus".into(), color: crate::project::Rgb(0x00FF00), on: true });
        b.tracks[0].groups.push(Membership { vca: Some(Vca::Lead), ..Membership::all(g) });
        b.tracks[1].groups.push(Membership { vca: Some(Vca::Follow), ..Membership::new(g) });
        b.tracks[2].solo_plain = true;
        b.tracks[2].solo_defeat = true;
        b.tracks[2].hide_in_mixer = true;
        b.tracks[2].hide_in_arrange = true;
        b.tracks[2].mixer_collapsed = true;
        let mut c = a.clone();
        for e in diff(&a, &b) {
            e.apply(&mut c).unwrap();
        }
        assert_eq!(c.groups, b.groups);
        assert_eq!(c.tracks[1].groups, b.tracks[1].groups);
        assert!(!c.tracks[2].solo_plain && !c.tracks[2].solo_defeat && !c.tracks[2].hide_in_mixer && !c.tracks[2].hide_in_arrange && !c.tracks[2].mixer_collapsed);
        assert_eq!(shared(c.clone(), &b), b);
        let mut d = b.clone();
        d.groups.clear();
        d.tracks.iter_mut().for_each(|t| t.groups.clear());
        for e in diff(&b, &d) {
            e.apply(&mut c).unwrap();
        }
        c.keep_personal(&d);
        assert_eq!(c, d, "a group dropped goes from every track");
    }

    #[test]
    fn sends_travel_one_by_one_by_id() {
        use crate::project::{SendMode, TrackSend};
        let mut a = crate::example::song();
        a.assign_item_ids();
        let mut b = a.clone();
        let (t0, t1, t2) = (b.tracks[0].id, b.tracks[1].id, b.tracks[2].id);
        let first = b.alloc_send();
        let second = b.alloc_send();
        b.tracks[0].sends.push(TrackSend { id: first, mode: SendMode::PreFx, polarity: true, ..TrackSend::new(t2) });
        b.tracks[0].sends.push(TrackSend { id: second, mono: true, ..TrackSend::new(t2) });
        let edits = diff(&a, &b);
        assert!(edits.iter().all(|e| matches!(e, Edit::PutSend { id, .. } if *id == t0)), "{edits:?}");
        let mut c = a.clone();
        for e in edits {
            e.apply(&mut c).unwrap();
        }
        assert_eq!(shared(c.clone(), &b), b);
        let mut d = b.clone();
        d.tracks[0].sends.retain(|s| s.id != first);
        d.tracks[0].sends[0].to = t1;
        let edits = diff(&b, &d);
        assert!(matches!(edits[0], Edit::DropSend { send, .. } if send == first), "{edits:?}");
        for e in edits {
            e.apply(&mut c).unwrap();
        }
        assert_eq!(shared(c, &d), d);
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

    #[test]
    fn polarity_pan_modes_and_the_parent_send_travel_and_meters_and_mono_stay_home() {
        use crate::strip::{Metering, MonoMode, PanLaw, PanMode};
        let a = crate::example::song();
        let mut b = a.clone();
        let t = &mut b.tracks[0];
        (t.polarity, t.pan_mode, t.width, t.dual_pan, t.pan_law, t.parent_send) = (true, PanMode::Stereo, 0.25, [-0.5, 0.5], Some(PanLaw::Minus6), false);
        t.meter = Metering { pre_fader: true, rms: true };
        b.master.mute = true;
        b.master.polarity = true;
        b.master.mono = MonoMode::Left;
        b.master.automation.push(crate::automation::Lane::new(crate::automation::Target::Volume));
        b.master.auto_mode = crate::automation::Mode::Touch;
        b.master.show_automation = true;
        b.pan_law = PanLaw::Flat;
        let edits = diff(&a, &b);
        assert!(edits.iter().all(|e| e.scope() == crate::Scope::Shared), "{edits:?}");
        let mut c = a.clone();
        for e in edits {
            e.apply(&mut c).unwrap();
        }
        assert_eq!(c.tracks[0].meter, Metering::default(), "the meter stays with its listener");
        assert_eq!(c.master.mono, MonoMode::Stereo);
        assert!(!c.master.show_automation, "showing the master's lanes stays with its viewer");
        assert_eq!(c.master.auto_mode, crate::automation::Mode::Touch);
        assert_eq!(shared(c, &b), b);
    }

    #[test]
    fn channel_counts_and_route_pairs_travel_and_output_pairs_stay_home() {
        use crate::chans::Chans;
        let a = crate::example::song();
        let mut b = a.clone();
        let (src, dst) = (b.tracks[0].id, b.tracks[1].id);
        b.tracks[1].channels = 6;
        let sid = crate::project::SendId(b.alloc_id().0);
        b.tracks[0].sends.push(crate::project::TrackSend { id: sid, chans: Chans { from: 0, to: 2 }, ..crate::project::TrackSend::new(dst) });
        b.tracks[0].channels = 4;
        b.tracks[0].parent_chans = Chans { from: 1, to: 0 };
        b.tracks[0].output.pairs = vec![crate::project::HwOut { from: 1, ..crate::project::HwOut::new(1) }];
        b.tracks[1].fx.push(FxSlot { key_pair: 2, oversample: crate::fx::Oversampling::X4, ..FxSlot::builtin(crate::fx::Builtin::new("Compressor").unwrap()) });
        crate::FxSlot::number(&mut b.tracks[1].fx);
        b.master.channels = 8;
        let edits = diff(&a, &b);
        assert!(edits.iter().all(|e| e.scope() == crate::Scope::Shared), "{edits:?}");
        let mut c = a.clone();
        for e in edits {
            e.apply(&mut c).unwrap();
        }
        assert!(c.track(src).unwrap().output.pairs.is_empty(), "outputs stay with their machine");
        assert_eq!(c.track(dst).unwrap().channels, 6);
        assert_eq!(shared(c, &b), b);
    }
}
