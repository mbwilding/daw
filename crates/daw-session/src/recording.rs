//! Placement shared by audio and MIDI recordings.
use daw_core::{Edit, Item, Project, TrackId};

/// With punch on and no loop, only what falls inside the time selection.
pub fn punched(mut item: Item, selection: Option<(f64, f64)>) -> Option<Item> {
    let Some((a, b)) = selection else { return Some(item) };
    let (start, end) = (item.position.max(a), item.end().min(b));
    if end <= start {
        return None;
    }
    item.offset += start - item.position;
    item.position = start;
    item.length = end - start;
    Some(item)
}

/// The track's items with `item` recorded over them: added as takes to an item it matches
/// exactly, as repeated loop recording does, otherwise replacing what it overlaps.
pub fn layered(project: &Project, track: TrackId, mut item: Item) -> Option<Edit> {
    let t = project.track(track)?;
    if t.fixed_lanes.is_some() {
        let (items, lanes) = t.record_lanes(item);
        return Some(Edit::Batch(vec![Edit::SetItems { track, items }, Edit::FixedLanes { id: track, lanes: Some(lanes) }]));
    }
    let mut items = Vec::with_capacity(t.items.len() + 1);
    let mut merged = false;
    for existing in &t.items {
        let same_kind = existing.notes().is_some() == item.notes().is_some();
        if !merged && same_kind && (existing.position - item.position).abs() < 1e-3 && (existing.length - item.length).abs() < 1e-3 && (existing.offset - item.offset).abs() < 1e-3 {
            let mut e = existing.clone();
            if item.audio_path().is_some() {
                // A new loop pass must not inherit the previous performance's warp.
                e.separate_take_playback();
                item.separate_take_playback();
                let trim = e.offset - e.take()?.playback.as_ref()?.origin;
                for t in &mut item.takes {
                    t.playback.as_mut()?.origin = item.offset - trim;
                }
                e.takes.append(&mut item.takes);
                e.select_take(e.takes.len() - 1);
            } else {
                e.takes.append(&mut item.takes);
                e.active_take = e.takes.len() - 1;
            }
            items.push(e);
            merged = true;
            continue;
        }
        let (start, end) = (item.position, item.end());
        if existing.end() <= start || existing.position >= end {
            items.push(existing.clone());
            continue;
        }
        if existing.position < start
            && let Some((left, _)) = existing.split(start)
        {
            items.push(left);
        }
        if existing.end() > end
            && let Some((_, right)) = existing.split(end)
        {
            items.push(right);
        }
    }
    if !merged {
        items.push(item);
    }
    items.sort_by(|a, b| a.position.total_cmp(&b.position));
    Some(Edit::SetItems { track, items })
}
