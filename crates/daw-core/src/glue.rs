//! Gluing items, as Reaper's "Glue items": picked items on one track that touch or overlap
//! become one item spanning them. MIDI merges into one MIDI item here; audio is rendered to a
//! new file by the caller, from the project [`audio_source`] gives it.

use crate::edit::Edit;
use crate::project::{Item, ItemId, Master, Project, Source, Track, TrackId};
use crate::{Note, NoteExpression, TempoMap};
use std::collections::HashMap;

/// Items closer than this count as touching.
const TOUCH: f64 = 1e-6;

/// Items on one track that glue into one, and the span they cover in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub track: TrackId,
    /// In time order.
    pub items: Vec<ItemId>,
    pub start: f64,
    pub end: f64,
    pub midi: bool,
}

/// The groups picked items `ids` glue into: on each track, runs of audio items, or of MIDI
/// items, that touch or overlap, two or more to a run. Click sources glue with audio, rendered
/// as they sound. Pictures don't glue.
pub fn groups(p: &Project, ids: &[ItemId]) -> Vec<Group> {
    let mut out = Vec::new();
    for t in &p.tracks {
        for midi in [false, true] {
            let mut picked: Vec<&Item> = t.items.iter().filter(|i| ids.contains(&i.id) && kind(i) == Some(midi)).collect();
            picked.sort_by(|a, b| a.position.total_cmp(&b.position));
            let mut run: Option<Group> = None;
            for i in picked {
                match &mut run {
                    Some(g) if i.position <= g.end + TOUCH => {
                        g.items.push(i.id);
                        g.end = g.end.max(i.end());
                    }
                    _ => {
                        out.extend(run.take().filter(|g| g.items.len() > 1));
                        run = Some(Group { track: t.id, items: vec![i.id], start: i.position, end: i.end(), midi });
                    }
                }
            }
            out.extend(run.filter(|g| g.items.len() > 1));
        }
    }
    out
}

/// Whether an item is MIDI, audio, or neither.
fn kind(i: &Item) -> Option<bool> {
    match &i.take()?.source {
        Source::Midi { .. } => Some(true),
        Source::Audio { .. } | Source::Click(_) => Some(false),
        Source::Image { .. } => None,
    }
}

/// The group's items in time order.
fn members<'a>(p: &'a Project, g: &'a Group) -> impl Iterator<Item = &'a Item> + 'a {
    let t = p.track(g.track);
    g.items.iter().filter_map(move |&id| t?.items.iter().find(|i| i.id == id))
}

/// One MIDI item with every note and controller the group's MIDI items play, where they play
/// them: what their edges hide is left out, notes are cut at an item's end, muted items add
/// nothing, and each note keeps its expression.
pub fn merge_midi(p: &Project, g: &Group) -> Option<Item> {
    let map = TempoMap::new(p.tempo.clone());
    let base = map.qn_at(g.start);
    let first = members(p, g).next()?;
    let mut notes = Vec::new();
    let mut cc = Vec::new();
    let mut expression = Vec::new();
    let mut text = Vec::new();
    let mut next_id = 1;
    for i in members(p, g).filter(|i| !i.muted) {
        let clock = i.note_clock(&map);
        let qn = |b: f64| map.qn_at(clock.secs(b));
        let (from, to) = (map.qn_at(i.position), map.qn_at(i.end()));
        let mut ids = HashMap::new();
        for n in i.played_notes(&map).iter() {
            let at = qn(n.start);
            let Some(channel) = i.midi_channel.map(n.channel) else { continue };
            if at < from - TOUCH || at >= to {
                continue;
            }
            let id = if n.id == 0 {
                0
            } else {
                *ids.entry(n.id).or_insert_with(|| {
                    next_id += 1;
                    next_id - 1
                })
            };
            notes.push(Note { start: at - base, length: (qn(n.start + n.length) - at).min(to - at), id, channel, ..*n });
        }
        cc.extend(i.played_cc(&map).iter().filter(|c| (from - TOUCH..to).contains(&qn(c.beat))).filter_map(|c| Some(crate::Cc { beat: qn(c.beat) - base, channel: i.midi_channel.map(c.channel)?, ..*c })));
        expression.extend(i.expression().iter().filter_map(|e| Some(NoteExpression { note: *ids.get(&e.note)?, ..e.clone() })));
        text.extend(i.played_text(&map).iter().filter(|t| (from - TOUCH..to).contains(&qn(t.beat))).map(|t| crate::midi_text::TextEvent { beat: qn(t.beat) - base, ..t.clone() }));
    }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    cc.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    crate::midi_text::sort(&mut text);
    let mut item = Item::midi(g.start, g.end - g.start, notes);
    item.color = first.color;
    item.timebase = first.timebase;
    if let Some(take) = item.takes.first_mut() {
        take.name = first.take().map_or_else(|| take.name.clone(), |t| t.name.clone());
        if let Source::Midi { cc: c, expression: e, text: w, .. } = &mut take.source {
            (*c, *e, *w) = (cc, expression, text);
        }
    }
    Some(item)
}

/// The group's audio items alone on a plain track at unity, without the track's effects,
/// fader, pan or automation, to render from the group's start to its end: what they play is
/// what the glued item plays.
pub fn audio_source(p: &Project, g: &Group) -> Option<Project> {
    let t = p.track(g.track)?;
    let track = Track { items: members(p, g).cloned().collect(), pan_law: Some(crate::strip::PanLaw::Flat), ..Track::new(t.id, t.name.clone(), t.color) };
    Some(p.with(vec![track], Master::default()))
}

/// The item a rendered group plays: the file at `path`, from the group's start to its end.
pub fn rendered(p: &Project, g: &Group, path: impl Into<std::path::PathBuf>) -> Item {
    let mut item = Item::audio(path, g.start, g.end - g.start);
    if let Some(first) = members(p, g).next() {
        item.color = first.color;
        item.timebase = first.timebase;
    }
    item
}

impl Edit {
    /// Put each glued item in place of its group's items, in one step.
    pub fn glue(p: &Project, glued: Vec<(Group, Item)>) -> Option<Edit> {
        let mut edits: Vec<Edit> = glued.iter().flat_map(|(g, _)| g.items.iter().map(|&id| Edit::DropItem { track: g.track, id })).collect();
        let mut lens: HashMap<TrackId, usize> = HashMap::new();
        for (g, item) in glued {
            let len = lens.entry(g.track).or_insert_with(|| p.track(g.track).map_or(0, |t| t.items.iter().filter(|i| !edits.iter().any(|e| matches!(e, Edit::DropItem { id, .. } if *id == i.id))).count()));
            edits.push(Edit::InsertItem { track: g.track, index: *len, item: Box::new(item) });
            *len += 1;
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items = vec![Item::audio("a.wav", 0.0, 2.0), Item::audio("b.wav", 2.0, 1.0), Item::audio("c.wav", 5.0, 1.0), Item::midi(1.0, 2.0, Vec::new())];
        p.tracks.push(t);
        let mut u = p.new_track();
        u.items = vec![Item::audio("d.wav", 0.5, 4.0)];
        p.tracks.push(u);
        p.assign_item_ids();
        p
    }

    fn ids(p: &Project) -> Vec<ItemId> {
        p.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).collect()
    }

    #[test]
    fn touching_items_of_one_kind_on_one_track_glue_and_the_rest_stay() {
        let p = project();
        let g = groups(&p, &ids(&p));
        assert_eq!(g.len(), 1, "{g:?}");
        let (a, b) = (p.tracks[0].items[0].id, p.tracks[0].items[1].id);
        assert_eq!(g[0], Group { track: p.tracks[0].id, items: vec![a, b], start: 0.0, end: 3.0, midi: false });

        let alone = audio_source(&p, &g[0]).unwrap();
        assert_eq!(alone.tracks.len(), 1);
        assert_eq!(alone.tracks[0].items.len(), 2);
        assert!(alone.tracks[0].fx.is_empty() && alone.tracks[0].automation.is_empty());

        let mut q = p.clone();
        let edit = Edit::glue(&p, vec![(g[0].clone(), rendered(&p, &g[0], "glued.wav"))]).unwrap();
        let undo = edit.apply(&mut q).unwrap();
        let t = &q.tracks[0];
        assert_eq!(t.items.len(), 3);
        let glued = t.items.iter().find(|i| i.audio_path() == Some(std::path::Path::new("glued.wav"))).unwrap();
        assert_eq!((glued.position, glued.length), (0.0, 3.0));
        assert!(glued.id.0 != 0);
        undo.apply(&mut q).unwrap();
        assert_eq!(ids(&q).len(), ids(&p).len());
        assert!(q.tracks[0].items.iter().all(|i| p.tracks[0].items.contains(i)));
    }

    #[test]
    fn midi_merges_where_it_plays() {
        let mut p = Project::default();
        let mut t = p.new_track();
        let note = |start, pitch, id| Note { start, length: 1.0, pitch, velocity: 100, id, muted: false, channel: 0 };
        let mut left = Item::midi(0.0, 1.0, vec![note(0.0, 60, 1), note(2.5, 61, 0)]);
        left.midi_mut().unwrap().1.push(crate::Cc::new(0.5, 1, 64));
        if let Some((_, e)) = left.expression_mut() {
            e.push(NoteExpression { note: 1, kind: crate::Expr::Pressure, points: Vec::new() });
        }
        let mut right = Item::midi(1.0, 1.0, vec![note(0.0, 62, 1), note(1.75, 63, 0)]);
        right.offset = 0.5;
        t.items = vec![left, right];
        p.tracks.push(t);
        p.assign_item_ids();
        let g = groups(&p, &ids(&p));
        assert_eq!(g.len(), 1);
        let m = merge_midi(&p, &g[0]).unwrap();
        assert_eq!((m.position, m.length), (0.0, 2.0));
        let got: Vec<(f64, u8, f64)> = m.notes().unwrap().iter().map(|n| (n.start, n.pitch, n.length)).collect();
        assert_eq!(got, [(0.0, 60, 1.0), (2.75, 63, 1.0)], "notes the edges hid stay out; the right item's source starts a beat early");
        assert_eq!(m.cc().len(), 1);
        assert_eq!(m.expression().len(), 1);
        assert_eq!(m.expression()[0].note, m.notes().unwrap()[0].id);
    }
}
