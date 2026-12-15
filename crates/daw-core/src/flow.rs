//! A chain as a graph of blocks, as on an amp modeller's grid: each slot hears other slots by
//! id, so paths split and merge, and every slot no later slot hears plays at the output, as does
//! one marked `out`. A slot with no links hears the one before it, so a plain chain is a
//! straight line. A link can say which channels of what it hears feed which of the slot's,
//! and a slot's pin connector which channels its pins take and play to.

use crate::chans::ChanMap;
use crate::project::FxSlot;
use serde::{Deserialize, Serialize};

mod groups;
pub use groups::{Group, groups, join_targets, move_join};

/// Where a link starts when it takes the chain's own input.
pub const INPUT: u32 = 0;

// An empty input list means "follow the previous slot". Keep this explicit
// disconnected marker through later edits so a muted route stays silent.
const DISCONNECTED: u32 = u32::MAX;

fn keep_disconnected(links: &mut Vec<Link>) {
    if links.is_empty() { links.push(Link::new(DISCONNECTED)); }
}

fn attach(links: &mut Vec<Link>, link: Link) {
    links.retain(|l| l.from != DISCONNECTED);
    links.push(link);
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Link {
    /// The slot heard, by id, or 0 for the chain's input.
    pub from: u32,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub gain_db: f32,
    /// For each of this slot's channels, the channels of what it hears that feed it. With none
    /// each channel feeds its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chans: Option<ChanMap>,
}

impl Link {
    pub fn new(from: u32) -> Link {
        Link { from, gain_db: 0.0, chans: None }
    }
}

/// Put a copy of `chain` after the slots of `to`, as when dragging a chain onto
/// another track: its slots take ids `to` hasn't used, keeping their links to each other, and
/// what heard the chain's input hears the end of `to` instead.
pub fn append(to: &mut Vec<FxSlot>, chain: &[FxSlot]) {
    let last = to.len().checked_sub(1);
    insert_chain(to, last, chain.iter().map(FxSlot::duplicate).collect(), 0);
}

/// Where a slot hears from: the chain's input or an earlier slot, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum From {
    Input,
    Slot(usize),
}

/// Whether every slot hears all of the one before it, and the last plays all its channels.
pub fn is_plain(chain: &[FxSlot]) -> bool {
    chain.iter().all(|s| s.inputs.is_empty() && !s.out && s.out_gain_db == 0. && s.out_chans.is_none())
}

/// What slot `k` hears, with each link's gain and channels. Links to a slot that isn't earlier
/// in the chain are left out.
pub fn sources(chain: &[FxSlot], k: usize) -> impl Iterator<Item = (From, Link)> + '_ {
    let plain = chain[k].inputs.is_empty().then(|| if k == 0 { (From::Input, Link::new(INPUT)) } else { (From::Slot(k - 1), Link::new(chain[k - 1].id)) });
    let linked = chain[k].inputs.iter().filter_map(move |l| match l.from {
        INPUT => Some((From::Input, l.clone())),
        id => chain[..k].iter().position(|s| s.id == id).map(|j| (From::Slot(j), l.clone())),
    });
    plain.into_iter().chain(linked)
}

/// For each slot, whether it plays at the output: no later slot hears it, or it's marked to.
pub fn outputs(chain: &[FxSlot]) -> Vec<bool> {
    let mut out = vec![true; chain.len()];
    for k in 0..chain.len() {
        for (f, _) in sources(chain, k) {
            if let From::Slot(j) = f {
                out[j] = chain[j].out;
            }
        }
    }
    out
}

/// Whether some later slot hears slot `k`.
fn heard(chain: &[FxSlot], k: usize) -> bool {
    (k + 1..chain.len()).any(|j| sources(chain, j).any(|(f, _)| f == From::Slot(k)))
}

/// Send slot `k` to the output as well as into the slots that hear it.
pub fn to_output(chain: &mut [FxSlot], k: usize) -> bool {
    if k >= chain.len() || outputs(chain)[k] {
        return false;
    }
    chain[k].out = true;
    true
}

/// Stop slot `k` playing at the output. Refused when nothing else hears it, as it would then
/// go nowhere.
pub fn cut_output(chain: &mut [FxSlot], k: usize) -> bool {
    if k >= chain.len() || !chain[k].out || !heard(chain, k) {
        return false;
    }
    chain[k].out = false;
    chain[k].out_gain_db = 0.;
    chain[k].out_chans = None;
    true
}

/// How far along the graph each slot sits: one past the furthest slot it hears.
pub fn columns(chain: &[FxSlot]) -> Vec<usize> {
    let mut col = vec![0usize; chain.len()];
    for k in 0..chain.len() {
        col[k] = sources(chain, k).map(|(f, _)| if let From::Slot(j) = f { col[j] + 1 } else { 0 }).max().unwrap_or(0);
    }
    col
}

/// Every slot's links spelled out, so the chain can be reordered without changing what it hears.
pub(crate) fn spell(chain: &mut [FxSlot]) {
    FxSlot::number(chain);
    let links: Vec<Vec<Link>> = (0..chain.len()).map(|k| sources(chain, k).map(|(f, l)| Link { from: id_of(chain, f), ..l }).collect()).collect();
    for (s, l) in chain.iter_mut().zip(links) {
        s.inputs = l;
        keep_disconnected(&mut s.inputs);
    }
}

fn id_of(chain: &[FxSlot], f: From) -> u32 {
    match f {
        From::Input => INPUT,
        From::Slot(j) => chain[j].id,
    }
}

/// Put every slot after the slots it hears, keeping the order otherwise, then drop links that
/// say only what the order already does.
pub(crate) fn settle(chain: &mut Vec<FxSlot>) {
    let mut left: Vec<FxSlot> = std::mem::take(chain);
    while !left.is_empty() {
        let k = {
            let waiting = |id: u32| id != INPUT && left.iter().any(|o| o.id == id);
            left.iter().position(|s| s.inputs.iter().all(|l| !waiting(l.from))).unwrap_or(0)
        };
        chain.push(left.remove(k));
    }
    for k in 0..chain.len() {
        if chain[k].out && !heard(chain, k) {
            chain[k].out = false;
        }
    }
    for k in 0..chain.len() {
        compact_input(chain, k);
    }
}

fn compact_input(chain: &mut [FxSlot], k: usize) {
    let before = if k == 0 { INPUT } else { chain[k - 1].id };
    if let [l] = &chain[k].inputs[..]
        && l.from == before
        && l.gain_db == 0.0
        && l.chans.is_none()
    {
        chain[k].inputs.clear();
    }
}

/// Whether slot `to` hears slot `from`, through any path.
pub fn reaches(chain: &[FxSlot], from: usize, to: usize) -> bool {
    let mut hit = vec![false; chain.len()];
    hit[from] = true;
    for k in from + 1..chain.len() {
        hit[k] = sources(chain, k).any(|(f, _)| matches!(f, From::Slot(j) if hit[j]));
    }
    hit.get(to).copied().unwrap_or(false)
}

/// Look up an actual cable, including an implicit serial link or output.
fn cable(chain: &[FxSlot], from: From, to: Option<usize>) -> Option<Link> {
    match to {
        Some(k) if k < chain.len() => sources(chain, k).find(|(source, _)| *source == from).map(|(_, l)| l),
        None => {
            let From::Slot(k) = from else { return None };
            let slot = chain.get(k)?;
            outputs(chain)[k].then(|| Link { from: slot.id, gain_db: slot.out_gain_db, chans: slot.out_chans.clone() })
        }
        _ => None,
    }
}

/// Includes implicit links between neighbors and returns to Output.
pub fn has_cable(chain: &[FxSlot], from: From, to: Option<usize>) -> bool {
    cable(chain, from, to).is_some()
}

pub fn can_connect(chain: &[FxSlot], from: From, to: usize) -> bool {
    to < chain.len() && !has_cable(chain, from, Some(to)) && match from {
        From::Input => true,
        From::Slot(k) => k < chain.len() && k != to && !reaches(chain, to, k),
    }
}

/// Let a slot hear another source as well, without creating feedback.
pub fn connect(chain: &mut Vec<FxSlot>, from: From, to: usize) -> bool {
    if !can_connect(chain, from, to) { return false; }
    // The first downstream listener replaces an implicit output. Carry
    // that lane's return level and channel map into the new join.
    if let From::Slot(k) = from && !heard(chain, k) {
        return reroute(chain, from, None, Some(to));
    }
    spell(chain);
    let id = id_of(chain, from);
    attach(&mut chain[to].inputs, Link::new(id));
    settle(chain);
    true
}

fn unplug(links: &mut Vec<Link>, id: u32) {
    links.retain(|l| l.from != id);
    keep_disconnected(links);
}

/// Stop a slot hearing a cable. A slot left hearing nothing hears silence.
pub fn disconnect(chain: &mut Vec<FxSlot>, from: From, to: usize) {
    let Some(link) = cable(chain, from, Some(to)) else { return };
    spell(chain);
    let id = id_of(chain, from);
    unplug(&mut chain[to].inputs, id);
    if let From::Slot(k) = from && !chain[k].out && !heard(chain, k) {
        chain[k].out_gain_db = link.gain_db;
        chain[k].out_chans = link.chans;
    }
    settle(chain);
}

/// Drag only the receiving end of a cable, preserving its gain and
/// channel map. Validate before numbering or spelling
/// the graph so a refused drop cannot create an edit.
pub fn reroute(chain: &mut Vec<FxSlot>, from: From, old: Option<usize>, new: Option<usize>) -> bool {
    if old == new { return false; }
    let Some(mut link) = cable(chain, from, old) else { return false };
    match new {
        Some(k) if !can_connect(chain, from, k) => return false,
        None if from == From::Input => return false,
        None if cable(chain, from, None).is_some() => {
            // The output already exists. Drop just the redundant send, keeping
            // the output's own channel mapping and every other destination.
            disconnect(chain, from, old.unwrap());
            return true;
        }
        _ => {}
    }
    spell(chain);
    link.from = id_of(chain, from);
    if let Some(k) = old {
        unplug(&mut chain[k].inputs, link.from);
    } else if let From::Slot(k) = from {
        chain[k].out = false;
        chain[k].out_gain_db = 0.;
        chain[k].out_chans = None;
    }
    if let Some(k) = new {
        attach(&mut chain[k].inputs, link);
    } else if let From::Slot(k) = from {
        chain[k].out = true;
        chain[k].out_gain_db = link.gain_db;
        chain[k].out_chans = link.chans;
    }
    settle(chain);
    true
}

/// Set the level of the link from `from` into `to`.
pub fn set_gain(chain: &mut [FxSlot], from: From, to: usize, gain_db: f32) {
    set_cable_gain(chain, from, Some(to), gain_db);
}

/// Set the level of an existing cable, including a lane returning to Output.
pub fn set_cable_gain(chain: &mut [FxSlot], from: From, to: Option<usize>, gain_db: f32) -> bool {
    if !gain_db.is_finite() { return false; }
    let Some(to) = to else {
        let From::Slot(k) = from else { return false };
        if k >= chain.len() || (!chain[k].out && heard(chain, k)) { return false; }
        chain[k].out_gain_db = gain_db;
        return true;
    };
    // A slider move cannot alter topology. Materialize only this cable on
    // the first adjustment, then edit it in place for the rest of the drag.
    if to >= chain.len() || matches!(from, From::Slot(k) if k >= to) { return false; }
    if chain[to].inputs.is_empty() {
        let previous = to.checked_sub(1).map_or(From::Input, From::Slot);
        if from != previous { return false; }
        if gain_db == 0. { return true; }
        FxSlot::number(chain);
        let id = id_of(chain, from);
        chain[to].inputs.push(Link { from: id, gain_db, chans: None });
    } else {
        let id = id_of(chain, from);
        if id == INPUT && from != From::Input { return false; }
        let Some(link) = chain[to].inputs.iter_mut().find(|l| l.from == id) else { return false };
        link.gain_db = gain_db;
        if gain_db == 0. { compact_input(chain, to); }
    }
    true
}

/// Set which channels of `from` feed which of `to`'s, each its own with `None`.
pub fn set_chans(chain: &mut Vec<FxSlot>, from: From, to: usize, chans: Option<ChanMap>) {
    spell(chain);
    let id = id_of(chain, from);
    if let Some(l) = chain[to].inputs.iter_mut().find(|l| l.from == id) {
        l.chans = chans;
    }
    settle(chain);
}

/// Insert a whole saved graph on the first outgoing wire of the focus.
/// Reserve IDs across the owner's full tree, including sibling containers.
/// Return the new focus. All edits here happen on the control thread.
pub fn insert_chain(chain: &mut Vec<FxSlot>, focus: Option<usize>, mut incoming: Vec<FxSlot>, reserved: u32) -> Option<usize> {
    use crate::container::{visit_mut, walk};
    if incoming.is_empty() { return None }
    spell(chain);
    spell(&mut incoming);
    let base = reserved.max(walk(chain).map(|s| s.id).max().unwrap_or(0));
    let ids: std::collections::HashMap<_, _> = walk(&incoming).enumerate().map(|(i, s)| (s.id, base + i as u32 + 1)).collect();
    visit_mut(&mut incoming, &mut |s| {
        s.id = ids[&s.id];
        for link in &mut s.inputs {
            if let Some(&id) = ids.get(&link.from) { link.from = id; }
        }
        for m in &mut s.mods {
            if let Some(link) = &mut m.link {
                if let Some(&id) = ids.get(&link.fx) { link.fx = id; }
                else { m.link = None; }
            }
        }
    });
    let last = incoming.last()?.id;
    let focus = focus.filter(|&i| i < chain.len());
    let from = focus.map_or(INPUT, |i| chain[i].id);
    let ends = outputs(&incoming);
    if let Some(next) = chain.iter_mut().find(|s| s.inputs.iter().any(|l| l.from == from)) {
        for wire in std::mem::take(&mut next.inputs) {
            if wire.from != from {
                next.inputs.push(wire);
                continue;
            }
            for (s, &output) in incoming.iter().zip(&ends) {
                if output {
                    next.inputs.push(Link { from: s.id, gain_db: wire.gain_db + s.out_gain_db,
                        chans: ChanMap::after(wire.chans.as_ref(), s.out_chans.as_ref()) });
                }
            }
        }
        for s in &mut incoming {
            s.out = false;
            s.out_gain_db = 0.;
            s.out_chans = None;
        }
    } else if let Some(i) = focus {
        chain[i].out = false;
        let gain = std::mem::take(&mut chain[i].out_gain_db);
        let chans = chain[i].out_chans.take();
        for (s, &output) in incoming.iter_mut().zip(&ends) {
            if output {
                s.out_gain_db += gain;
                s.out_chans = ChanMap::after(chans.as_ref(), s.out_chans.as_ref());
            }
        }
    }
    for s in &mut incoming {
        for l in &mut s.inputs {
            if l.from == INPUT { l.from = from; }
        }
    }
    let at = focus.map_or(0, |i| i + 1);
    chain.splice(at..at, incoming);
    settle(chain);
    chain.iter().position(|s| s.id == last)
}

/// A caller adding inside a container can reserve an ID above the entire
/// owner's tree. Keep it so local wiring won't collide with an outer slot
/// and be renumbered independently of its cables on commit.
fn insertion_id(chain: &[FxSlot], slot: &FxSlot) -> u32 {
    slot.id.max(crate::container::walk(chain).map(|s| s.id).max().unwrap_or(0) + 1)
}

/// Insert before the signal splits. Keep every existing destination and
/// its gain and channel map downstream of the new effect.
pub fn insert_after(chain: &mut Vec<FxSlot>, from: From, mut slot: FxSlot) -> usize {
    spell(chain);
    let source = id_of(chain, from);
    let id = insertion_id(chain, &slot);
    slot.id = id;
    slot.inputs = vec![Link::new(source)];
    slot.out = false;
    let at = match from {
        From::Input => 0,
        From::Slot(k) => {
            slot.out = std::mem::take(&mut chain[k].out);
            slot.out_gain_db = std::mem::take(&mut chain[k].out_gain_db);
            slot.out_chans = chain[k].out_chans.take();
            k + 1
        }
    };
    for dest in &mut chain[at..] {
        for link in dest.inputs.iter_mut().filter(|l| l.from == source) {
            link.from = id;
        }
    }
    chain.insert(at, slot);
    settle(chain);
    at
}

/// Insert after all the signals entering a slot have mixed. With no slot,
/// the mix is the chain's output. Preserve the mix's levels and pin maps.
pub fn insert_before(chain: &mut Vec<FxSlot>, to: Option<usize>, mut slot: FxSlot) -> usize {
    let Some(k) = to else { return append_effect(chain, slot) };
    spell(chain);
    slot.id = insertion_id(chain, &slot);
    slot.inputs = std::mem::replace(&mut chain[k].inputs, vec![Link::new(slot.id)]);
    slot.out = false;
    slot.out_gain_db = 0.;
    slot.out_chans = None;
    chain.insert(k, slot);
    settle(chain);
    k
}

/// Place an effect after the complete mix, including all parallel outputs.
pub fn append_effect(chain: &mut Vec<FxSlot>, mut slot: FxSlot) -> usize {
    let at = chain.len();
    if !is_plain(chain) {
        spell(chain);
        slot.inputs.clear();
        for (end, s) in outputs(chain).into_iter().zip(chain.iter_mut()) {
            if end {
                slot.inputs.push(Link { from: s.id, gain_db: std::mem::take(&mut s.out_gain_db), chans: s.out_chans.take() });
                s.out = false;
            }
        }
    }
    chain.push(slot);
    if !is_plain(chain) { settle(chain); }
    at
}

/// Put `slot` on the wire from `from` into `to` (the output with `None`), and return its index.
pub fn insert(chain: &mut Vec<FxSlot>, from: From, to: Option<usize>, mut slot: FxSlot) -> usize {
    spell(chain);
    let id = insertion_id(chain, &slot);
    let was = id_of(chain, from);
    slot.id = id;
    slot.inputs = vec![Link::new(was)];
    match (to, from) {
        (Some(t), _) => {
            for l in chain[t].inputs.iter_mut().filter(|l| l.from == was) {
                l.from = id;
            }
        }
        (None, From::Slot(j)) => {
            chain[j].out = false;
            slot.out_gain_db = std::mem::take(&mut chain[j].out_gain_db);
            slot.out_chans = chain[j].out_chans.take();
        }
        (None, From::Input) => {}
    }
    slot.out = false;
    let at = match from {
        From::Input => 0,
        From::Slot(j) => j + 1,
    };
    chain.insert(at, slot);
    settle(chain);
    chain.iter().position(|s| s.id == id).unwrap_or(0)
}

/// Add `slot` as a path of its own beside the others: hearing `from` and playing at the output.
pub fn branch(chain: &mut Vec<FxSlot>, from: From, mut slot: FxSlot) -> usize {
    spell(chain);
    let id = insertion_id(chain, &slot);
    slot.id = id;
    slot.inputs = vec![Link::new(id_of(chain, from))];
    slot.out = false;
    if let From::Slot(j) = from
        && outputs(chain)[j]
    {
        chain[j].out = true;
    }
    chain.push(slot);
    settle(chain);
    chain.iter().position(|s| s.id == id).unwrap_or(0)
}

/// Put `slot` in parallel with slot `k`: hearing what it hears and rejoining where it goes.
pub fn beside(chain: &mut Vec<FxSlot>, k: usize, mut slot: FxSlot) -> usize {
    spell(chain);
    let of = chain[k].id;
    let id = insertion_id(chain, &slot);
    slot.id = id;
    slot.inputs.clone_from(&chain[k].inputs);
    slot.out = chain[k].out;
    slot.out_gain_db = chain[k].out_gain_db;
    slot.out_chans.clone_from(&chain[k].out_chans);
    for next in chain.iter_mut().skip(k + 1) {
        if let Some(link) = next.inputs.iter().find(|l| l.from == of) {
            next.inputs.push(Link { from: id, ..link.clone() });
        }
    }
    chain.insert(k + 1, slot);
    settle(chain);
    chain.iter().position(|s| s.id == id).unwrap_or(0)
}

/// Close a serial gap, but never add a second, dry copy of a signal
/// that already reaches the same destination through a surviving lane.
pub fn remove(chain: &mut Vec<FxSlot>, k: usize) -> Option<FxSlot> {
    if k >= chain.len() { return None; }
    spell(chain);
    let was_out = outputs(chain)[k];
    let gone = chain.remove(k);
    // Inputs are explicit and topologically ordered here. Follow remaining
    // paths before reconnecting any children of the deleted slot.
    let mut alternate = std::collections::HashSet::new();
    for input in &gone.inputs {
        for s in chain.iter() {
            if s.inputs.iter().any(|l| l.from == input.from || alternate.contains(&(input.from, l.from))) {
                alternate.insert((input.from, s.id));
            }
        }
    }
    if was_out {
        for l in &gone.inputs {
            if alternate.iter().any(|&(src, _)| src == l.from) { continue; }
            if let Some(s) = chain.iter_mut().find(|s| s.id == l.from && !s.out) {
                s.out = true;
                s.out_gain_db = l.gain_db + gone.out_gain_db;
                s.out_chans = ChanMap::after(gone.out_chans.as_ref(), l.chans.as_ref());
            }
        }
    }
    for s in chain.iter_mut() {
        if let Some(i) = s.inputs.iter().position(|l| l.from == gone.id) {
            let was = s.inputs.remove(i);
            let mut at = i;
            for l in &gone.inputs {
                if !alternate.contains(&(l.from, s.id)) && !s.inputs.iter().any(|m| m.from == l.from) {
                    s.inputs.insert(at, Link { from: l.from, gain_db: l.gain_db + was.gain_db, chans: ChanMap::after(was.chans.as_ref(), l.chans.as_ref()) });
                    at += 1;
                }
            }
        }
    }
    settle(chain);
    Some(gone)
}

fn siblings(chain: &[FxSlot], a: usize, b: usize) -> bool {
    let parents = |k| sources(chain, k).map(|(f, _)| f).collect::<std::collections::HashSet<_>>();
    let out = outputs(chain);
    let feeds = |k, child| sources(chain, child).any(|(f, _)| f == From::Slot(k));
    out[a] == out[b] && parents(a) == parents(b) && (0..chain.len()).all(|child| feeds(a, child) == feeds(b, child))
}

/// Move a block beside a sibling (rejoining) or from a split directly to Out.
pub fn shift_parallel(chain: &mut Vec<FxSlot>, k: usize, target: From, rejoin: bool) -> Option<usize> {
    if k >= chain.len() || target == From::Slot(k) || (rejoin && target == From::Input) { return None; }
    if let From::Slot(j) = target {
        if j >= chain.len() { return None; }
        // Reordering siblings with identical endpoints should not replace
        // one lane's gain and channel routing with its neighbor's.
        if rejoin && siblings(chain, k, j) {
            spell(chain);
            let slot = chain.remove(k);
            let at = j;
            chain.insert(at, slot);
            settle(chain);
            return Some(at);
        }
    }
    FxSlot::number(chain);
    let target_id = match target {
        From::Input => None,
        From::Slot(j) => Some(chain.get(j)?.id),
    };
    let slot = remove(chain, k)?;
    let id = slot.id;
    let from = target_id.unwrap_or(INPUT);
    let old_link = slot.inputs.iter().find(|l| l.from == from).cloned();
    let slot = FxSlot { inputs: Vec::new(), out: false, out_gain_db: 0., out_chans: None, ..slot };
    let target = target_id.and_then(|i| chain.iter().position(|s| s.id == i));
    let at = match target {
        Some(j) if rejoin => beside(chain, j, slot),
        _ => {
            let at = branch(chain, target.map_or(From::Input, From::Slot), slot);
            if let Some(link) = old_link.filter(|l| l.gain_db != 0.0 || l.chans.is_some()) {
                chain[at].inputs = vec![link];
            }
            at
        }
    };
    restore_id(chain, at, id)
}

/// Remove a block for a move. The gain and mapping of each wire belong to
/// the gap it occupied, not to the plugin instance being moved.
fn detach(chain: &mut Vec<FxSlot>, k: usize) -> Option<FxSlot> {
    let slot = remove(chain, k)?;
    Some(FxSlot { inputs: Vec::new(), out: false, out_gain_db: 0., out_chans: None, ..slot })
}

/// Move an effect after a slot (or Input), before the signal splits.
pub fn shift_after(chain: &mut Vec<FxSlot>, k: usize, from: From) -> Option<usize> {
    if k >= chain.len() || matches!(from, From::Slot(j) if j == k || j >= chain.len()) { return None; }
    FxSlot::number(chain);
    let source = id_of(chain, from);
    let slot = detach(chain, k)?;
    let id = slot.id;
    let from = if source == INPUT { From::Input } else { From::Slot(chain.iter().position(|s| s.id == source)?) };
    let at = insert_after(chain, from, slot);
    restore_id(chain, at, id)
}

/// Move an effect before a slot (or Output), after all its inputs mix.
pub fn shift_before(chain: &mut Vec<FxSlot>, k: usize, to: Option<usize>) -> Option<usize> {
    if k >= chain.len() || to.is_some_and(|j| j == k || j >= chain.len()) { return None; }
    FxSlot::number(chain);
    let target = to.map(|j| chain[j].id);
    let slot = detach(chain, k)?;
    let id = slot.id;
    let to = target.and_then(|target| chain.iter().position(|s| s.id == target));
    let at = insert_before(chain, to, slot);
    restore_id(chain, at, id)
}

/// Move slot `k` onto the wire from `from` into `to`, closing the gap it leaves.
pub fn shift(chain: &mut Vec<FxSlot>, k: usize, from: From, to: Option<usize>) -> Option<usize> {
    if k >= chain.len() || from == From::Slot(k) || to == Some(k) { return None; }
    cable(chain, from, to)?;
    FxSlot::number(chain);
    let id = chain[k].id;
    let (from_id, to_id) = (id_of(chain, from), to.map(|t| chain[t].id));
    let slot = detach(chain, k)?;
    let find = |chain: &[FxSlot], id: u32| if id == INPUT { Some(From::Input) } else { chain.iter().position(|s| s.id == id).map(From::Slot) };
    let from = find(chain, from_id)?;
    let to = match to_id {
        Some(t) => Some(chain.iter().position(|s| s.id == t)?),
        None => None,
    };
    let at = insert(chain, from, to, slot);
    restore_id(chain, at, id)
}

/// Keep automation and modulation targeting the moved instance.
fn restore_id(chain: &mut [FxSlot], at: usize, id: u32) -> Option<usize> {
    let new = chain[at].id;
    for s in chain.iter_mut() {
        for l in s.inputs.iter_mut().filter(|l| l.from == new) {
            l.from = id;
        }
    }
    chain[at].id = id;
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserting_a_parallel_chain_keeps_outputs_pins_and_parameter_links() {
        let mut chain = vec![slot("EQ"), slot("Delay")];
        spell(&mut chain);
        chain[1].inputs[0].gain_db = -3.0;
        let mut pair = vec![slot("Compressor"), slot("Reverb")];
        FxSlot::number(&mut pair);
        pair[1].inputs = vec![Link::new(INPUT)];
        let mut map = ChanMap::straight(2);
        map.put(0, 2);
        pair[1].out_chans = Some(map.clone());
        let first = pair[0].id;
        pair[1].mods.push(crate::param_mod::ParamMod { param: 0, on: true, base: 0.5, lfo: None, audio: None,
            link: Some(crate::param_mod::ModLink { fx: first, param: 1, offset: 0.0, scale: 1.0 }) });
        assert_eq!(insert_chain(&mut chain, Some(0), pair, 10), Some(2));
        assert_eq!(heard(&chain, 1), ["EQ"]);
        assert_eq!(heard(&chain, 2), ["EQ"]);
        assert_eq!(heard(&chain, 3), ["Compressor", "Reverb"]);
        assert_eq!(outputs(&chain), [false, false, false, true]);
        assert!(chain[3].inputs.iter().all(|l| l.gain_db == -3.0));
        assert_eq!(chain[3].inputs[1].chans, Some(map));
        assert_eq!(chain[2].mods[0].link.as_ref().unwrap().fx, chain[1].id);
        assert_eq!((chain[0].id, chain[1].id, chain[2].id, chain[3].id), (1, 11, 12, 2));
    }

    #[test]
    fn appending_gives_nested_plugins_fresh_instances_and_keeps_their_routes() {
        let plugin = crate::plugin::PluginRef::new("test", "vendor", None);
        let first = FxSlot::plugin("test", crate::PluginFormat::Vst3, plugin);
        let mut group = FxSlot::container(vec![first, slot("EQ"), slot("Utility")]);
        let mut dest = vec![slot("Gate")];
        FxSlot::number(std::slice::from_mut(&mut group));
        let child = &mut group.container.as_mut().unwrap().fx;
        child[1].inputs = vec![Link::new(INPUT)];
        child[2].inputs = vec![Link::new(child[0].id), Link::new(child[1].id)];
        let original = child[0].plugin.as_ref().unwrap().instance;
        append(&mut dest, &[group]);
        let copied = &dest[1].container.as_ref().unwrap().fx;
        assert_ne!(original, copied[0].plugin.as_ref().unwrap().instance);
        assert_eq!(heard(copied, 2), ["test", "EQ"]);
        assert_eq!(outputs(copied), [false, false, true]);
    }

    #[test]
    fn an_appended_split_chain_keeps_its_links_and_hears_the_end_of_the_chain_before() {
        let slot = |id: u32, inputs: Vec<Link>| FxSlot { id, inputs, ..FxSlot::builtin(crate::fx::Builtin::Utility(Default::default())) };
        let mut to = vec![slot(1, vec![]), slot(2, vec![])];
        let split = [slot(1, vec![Link::new(INPUT)]), slot(2, vec![Link::new(INPUT)]), slot(3, vec![Link::new(1), Link::new(2)])];
        append(&mut to, &split);
        let ids: Vec<u32> = to.iter().map(|s| s.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        // A link from the previous slot can be represented by an empty inputs list.
        assert_eq!(sources(&to, 2).map(|(_, l)| l.from).collect::<Vec<_>>(), [2]);
        assert_eq!(sources(&to, 3).map(|(_, l)| l.from).collect::<Vec<_>>(), [2]);
        assert_eq!(to[4].inputs.iter().map(|l| l.from).collect::<Vec<_>>(), [3, 4]);
    }
    use crate::fx::Builtin;

    fn slot(kind: &str) -> FxSlot {
        FxSlot::builtin(Builtin::new(kind).unwrap())
    }

    fn names(chain: &[FxSlot]) -> Vec<&str> {
        chain.iter().map(|s| s.name.as_str()).collect()
    }

    fn heard(chain: &[FxSlot], k: usize) -> Vec<String> {
        sources(chain, k).map(|(f, _)| match f {
            From::Input => "in".to_string(),
            From::Slot(j) => chain[j].name.clone(),
        }).collect()
    }

    #[test]
    fn a_plain_chain_is_a_line_with_its_last_slot_at_the_output() {
        let chain = vec![slot("EQ"), slot("Compressor"), slot("Reverb")];
        assert!(is_plain(&chain));
        assert_eq!(heard(&chain, 0), ["in"]);
        assert_eq!(heard(&chain, 2), ["Compressor"]);
        assert_eq!(outputs(&chain), [false, false, true]);
        assert_eq!(columns(&chain), [0, 1, 2]);
    }

    #[test]
    fn a_branch_plays_beside_the_line_and_both_reach_the_output() {
        let mut chain = vec![slot("Gate"), slot("Saturation"), slot("EQ")];
        let k = branch(&mut chain, From::Slot(0), slot("Delay"));
        assert_eq!(heard(&chain, k), ["Gate"]);
        assert_eq!(outputs(&chain), [false, false, true, true]);
        assert_eq!(columns(&chain), [0, 1, 2, 1]);
        let rev = insert(&mut chain, From::Slot(k), None, slot("Reverb"));
        assert_eq!(heard(&chain, rev), ["Delay"]);
        let merge = chain.iter().position(|s| s.name == "EQ").unwrap();
        assert!(connect(&mut chain, From::Slot(rev), merge));
        assert_eq!(heard(&chain, chain.iter().position(|s| s.name == "EQ").unwrap()), ["Saturation", "Reverb"]);
        assert_eq!(outputs(&chain).iter().filter(|o| **o).count(), 1, "the paths merge at the EQ");
        for k in 0..chain.len() {
            assert_eq!(sources(&chain, k).count(), chain[k].inputs.len().max(1), "every link points back up the chain");
        }
    }

    #[test]
    fn links_that_would_loop_are_refused() {
        let mut chain = vec![slot("EQ"), slot("Compressor")];
        assert!(!connect(&mut chain, From::Slot(1), 0));
        assert!(!connect(&mut chain, From::Slot(0), 0));
        assert!(is_plain(&chain));
    }

    #[test]
    fn removing_a_parallel_lane_preserves_only_the_surviving_path() {
        let mut chain = vec![slot("Gate"), slot("Saturation"), slot("EQ")];
        branch(&mut chain, From::Slot(0), slot("Delay"));
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        let delay = chain.iter().position(|s| s.name == "Delay").unwrap();
        connect(&mut chain, From::Slot(delay), eq);
        let sat = chain.iter().position(|s| s.name == "Saturation").unwrap();
        remove(&mut chain, sat);
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        assert_eq!(heard(&chain, eq), ["Delay"]);
        let gate = chain.iter().position(|s| s.name == "Gate").unwrap();
        remove(&mut chain, gate);
        assert_eq!(heard(&chain, 0), ["in"]);
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        assert_eq!(heard(&chain, eq), ["Delay"]);
    }

    #[test]
    fn deleting_either_parallel_lane_restores_the_serial_path() {
        for k in 0..3 {
            for remove_original in [false, true] {
                let mut chain = vec![slot("EQ"), slot("Gate"), slot("Delay")];
                let added = beside(&mut chain, k, slot("Reverb"));
                remove(&mut chain, if remove_original { k } else { added });
                assert!(is_plain(&chain), "parallel at {k}, remove original {remove_original}");
                assert_eq!(outputs(&chain), [false, false, true]);
            }
        }
    }

    #[test]
    fn moving_a_lane_to_output_and_back_preserves_its_level_and_map() {
        let mut chain = vec![slot("EQ"), slot("Multiband"), slot("EQ"), slot("Transient")];
        let sat = beside(&mut chain, 1, slot("Saturation"));
        let id = chain[sat].id;
        let map = ChanMap::straight(2);
        set_chans(&mut chain, From::Slot(sat), 3, Some(map.clone()));
        set_gain(&mut chain, From::Slot(sat), 3, -5.);
        let original = chain.clone();
        assert_eq!(join_targets(&chain, sat), [Some(4), None]);
        assert!(move_join(&mut chain, sat, None));
        assert_eq!(groups(&chain), [Group { from: From::Slot(0), to: None, lanes: vec![vec![1, 3, 4], vec![2]] }]);
        assert_eq!(chain[sat].id, id);
        assert_eq!(chain[sat].out_gain_db, -5.);
        assert_eq!(chain[sat].out_chans, Some(map));
        assert_eq!(heard(&chain, 3), ["Multiband"]);
        assert_eq!(outputs(&chain), [false, false, true, false, true]);
        assert_eq!(join_targets(&chain, sat), [Some(3), Some(4)]);
        assert!(move_join(&mut chain, sat, Some(3)));
        assert_eq!(chain, original);
    }

    #[test]
    fn nested_lanes_can_share_a_split_or_a_join() {
        let mut chain = vec![slot("Gate"), slot("EQ")];
        branch(&mut chain, From::Input, slot("Delay"));
        beside(&mut chain, 1, slot("Reverb"));
        assert_eq!(groups(&chain), [
            Group { from: From::Input, to: None, lanes: vec![vec![0, 1, 2], vec![3]] },
            Group { from: From::Slot(0), to: None, lanes: vec![vec![1], vec![2]] },
        ]);
        remove(&mut chain, 2);
        beside(&mut chain, 0, slot("Reverb"));
        assert_eq!(groups(&chain), [
            Group { from: From::Input, to: None, lanes: vec![vec![0, 1, 2], vec![3]] },
            Group { from: From::Input, to: Some(2), lanes: vec![vec![0], vec![1]] },
        ]);
        // Moving a return past a common join creates three equal peers.
        assert!(move_join(&mut chain, 1, None));
        assert_eq!(groups(&chain), [Group { from: From::Input, to: None, lanes: vec![vec![0, 2], vec![1], vec![3]] }]);
    }

    #[test]
    fn lane_moves_preserve_ids_when_the_join_must_be_reordered() {
        let mut chain = vec![slot("Gate"), slot("EQ"), slot("Cab")];
        let delay = branch(&mut chain, From::Input, slot("Delay"));
        let id = chain[delay].id;
        assert_eq!(join_targets(&chain, delay), [Some(1), Some(2)]);
        assert!(move_join(&mut chain, delay, Some(1)));
        assert_eq!(names(&chain), ["Gate", "Delay", "EQ", "Cab"]);
        assert_eq!(chain[1].id, id);
        assert_eq!(heard(&chain, 2), ["Gate", "Delay"]);
    }

    #[test]
    fn lane_view_rejects_custom_routes_and_invalid_moves_without_edits() {
        let mut chain = vec![slot("Gate"), slot("EQ"), slot("Cab")];
        let delay = beside(&mut chain, 1, slot("Delay"));
        let before = chain.clone();
        assert!(!move_join(&mut chain, delay, Some(0)));
        assert!(!move_join(&mut chain, delay, Some(1)));
        assert!(!move_join(&mut chain, delay, Some(delay)));
        assert!(!move_join(&mut chain, delay, Some(3)));
        assert!(!move_join(&mut chain, delay, Some(99)));
        assert!(!move_join(&mut chain, usize::MAX, None));
        assert!(!move_join(&mut chain, 0, None));
        assert_eq!(chain, before);
        assert!(to_output(&mut chain, delay));
        assert!(groups(&chain).is_empty());
        let custom = chain.clone();
        assert!(!move_join(&mut chain, delay, None));
        assert_eq!(chain, custom);
        disconnect(&mut chain, From::Slot(0), delay);
        assert!(groups(&chain).is_empty());
    }

    #[test]
    fn shared_inserts_and_moves_preserve_both_lanes_and_the_mix() {
        let mut chain = vec![slot("Gate"), slot("Cab"), slot("EQ")];
        beside(&mut chain, 1, slot("Delay"));
        set_gain(&mut chain, From::Slot(2), 3, -6.);
        let at = insert_before(&mut chain, Some(3), slot("Limiter"));
        let id = chain[at].id;
        assert_eq!(heard(&chain, at), ["Cab", "Delay"]);
        assert_eq!(heard(&chain, 4), ["Limiter"]);
        assert_eq!(cable(&chain, From::Slot(2), Some(at)).unwrap().gain_db, -6.);
        let at = shift_after(&mut chain, at, From::Slot(0)).unwrap();
        assert_eq!(chain[at].id, id);
        assert_eq!(heard(&chain, 2), ["Limiter"]);
        assert_eq!(heard(&chain, 3), ["Limiter"]);
        assert_eq!(heard(&chain, 4), ["Cab", "Delay"]);
        let at = shift_before(&mut chain, at, Some(4)).unwrap();
        assert_eq!(chain[at].id, id);
        assert_eq!(cable(&chain, From::Slot(2), Some(at)).unwrap().gain_db, -6.);
        assert_eq!(heard(&chain, at), ["Cab", "Delay"]);
        let at = shift_before(&mut chain, at, None).unwrap();
        assert_eq!(chain[at].id, id);
        assert_eq!(heard(&chain, at), ["EQ"]);
        let before = chain.clone();
        assert_eq!(shift_after(&mut chain, at, From::Slot(at)), None);
        assert_eq!(shift_before(&mut chain, at, Some(99)), None);
        assert_eq!(chain, before);
    }

    #[test]
    fn output_levels_follow_the_return_through_insert_remove_and_mix() {
        let mut chain = vec![slot("Gate")];
        assert!(!set_cable_gain(&mut chain, From::Input, None, -6.));
        assert!(!set_cable_gain(&mut chain, From::Slot(0), None, f32::NAN));
        assert!(set_cable_gain(&mut chain, From::Slot(0), None, -6.));
        assert!(!is_plain(&chain));
        let at = insert(&mut chain, From::Slot(0), None, slot("Cab"));
        assert_eq!(chain[0].out_gain_db, 0.);
        assert_eq!(chain[at].out_gain_db, -6.);
        assert!(!set_cable_gain(&mut chain, From::Slot(0), None, -3.));
        set_gain(&mut chain, From::Slot(0), at, -2.);
        remove(&mut chain, at);
        assert_eq!(chain[0].out_gain_db, -8.);
        let mut saved = vec![slot("EQ")];
        saved[0].out_gain_db = -1.;
        insert_chain(&mut chain, Some(0), saved, 0);
        assert_eq!(chain[1].out_gain_db, -9.);
        let k = beside(&mut chain, 1, slot("Delay"));
        assert_eq!(chain[k].out_gain_db, -9.);
        let mix = insert_before(&mut chain, None, slot("Limiter"));
        assert!(sources(&chain, mix).all(|(_, l)| l.gain_db == -9.));
        assert!(chain.iter().all(|s| s.out_gain_db == 0.));
    }

    #[test]
    fn reconnecting_an_implicit_return_preserves_the_lane_level() {
        let mut chain = vec![slot("Gate"), slot("EQ")];
        let delay = branch(&mut chain, From::Input, slot("Delay"));
        assert!(set_cable_gain(&mut chain, From::Slot(delay), None, -5.));
        assert!(connect(&mut chain, From::Slot(delay), 1));
        assert_eq!(names(&chain), ["Gate", "Delay", "EQ"]);
        assert_eq!(chain[1].out_gain_db, 0.);
        assert_eq!(cable(&chain, From::Slot(1), Some(2)).unwrap().gain_db, -5.);
        disconnect(&mut chain, From::Slot(1), 2);
        assert_eq!(chain[1].out_gain_db, -5.);
        assert_eq!(outputs(&chain), [false, true, true]);
    }

    #[test]
    fn inserting_before_a_split_and_after_a_mix_keeps_both_lanes() {
        let mut chain = vec![slot("EQ"), slot("Gate")];
        beside(&mut chain, 1, slot("Delay"));
        set_gain(&mut chain, From::Slot(0), 2, -6.);
        insert_after(&mut chain, From::Slot(0), slot("Amp"));
        assert_eq!(heard(&chain, 2), ["Amp"]);
        assert_eq!(heard(&chain, 3), ["Amp"]);
        assert_eq!(sources(&chain, 3).next().unwrap().1.gain_db, -6.);
        let end = append_effect(&mut chain, slot("Limiter"));
        assert_eq!(heard(&chain, end), ["Gate", "Delay"]);
        assert_eq!(outputs(&chain), [false, false, false, false, true]);
    }

    #[test]
    fn removing_a_slot_composes_the_channels_of_the_cables_through_it() {
        let mut chain = vec![slot("Gate"), slot("Saturation"), slot("EQ")];
        FxSlot::number(&mut chain);
        let mut swap = ChanMap::default();
        swap.set(0, 1, true);
        swap.set(1, 0, true);
        set_chans(&mut chain, From::Slot(0), 1, Some(swap.clone()));
        set_chans(&mut chain, From::Slot(1), 2, Some(swap));
        assert!(!is_plain(&chain), "a cable with a map needs links");
        remove(&mut chain, 1);
        assert_eq!(sources(&chain, 1).map(|(_, l)| l.chans).collect::<Vec<_>>(), [Some(ChanMap::straight(2))], "a swap through a swap");
        set_chans(&mut chain, From::Slot(0), 1, None);
        assert!(is_plain(&chain), "with no map the line needs no links");
    }

    #[test]
    fn a_slot_moves_onto_another_wire_and_keeps_its_id() {
        let mut chain = vec![slot("Gate"), slot("Saturation"), slot("EQ")];
        FxSlot::number(&mut chain);
        let id = chain[2].id;
        let at = shift(&mut chain, 2, From::Input, Some(0)).unwrap();
        assert_eq!(names(&chain), ["EQ", "Gate", "Saturation"]);
        assert_eq!((at, chain[at].id), (0, id));
        assert!(is_plain(&chain), "a line again needs no links");
    }

    #[test]
    fn dragging_in_and_out_of_parallel_keeps_identity_and_never_adds_a_dry_path() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Delay"), slot("Cab")];
        FxSlot::number(&mut chain);
        let id = chain[2].id;
        let k = shift_parallel(&mut chain, 2, From::Slot(1), true).unwrap();
        assert_eq!(chain[k].id, id);
        assert_eq!(heard(&chain, k), ["Gate"]);
        assert_eq!(heard(&chain, 3), ["Amp", "Delay"]);
        let k = shift(&mut chain, k, From::Slot(1), Some(3)).unwrap();
        assert_eq!(chain[k].id, id);
        assert!(is_plain(&chain));
        let k = shift_parallel(&mut chain, k, From::Slot(0), false).unwrap();
        assert_eq!(outputs(&chain), [false, false, true, true]);
        let k = shift(&mut chain, k, From::Input, Some(0)).unwrap();
        assert_eq!(chain[k].id, id);
        assert!(is_plain(&chain));
    }

    #[test]
    fn parallel_drop_preserves_gain_and_channel_routes() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab"), slot("EQ")];
        set_gain(&mut chain, From::Slot(0), 1, -3.);
        set_gain(&mut chain, From::Slot(1), 2, -6.);
        let mut swap = ChanMap::default();
        swap.set(0, 1, true);
        swap.set(1, 0, true);
        set_chans(&mut chain, From::Slot(1), 2, Some(swap.clone()));
        let moved = shift_parallel(&mut chain, 3, From::Slot(1), true).unwrap();
        assert_eq!(chain[moved].inputs, chain[1].inputs);
        let (_, link) = sources(&chain, 3).find(|(f, _)| *f == From::Slot(moved)).unwrap();
        assert_eq!(link.gain_db, -6.);
        assert_eq!(link.chans, Some(swap.clone()));
        chain[3].out_chans = Some(swap.clone());
        let k = shift(&mut chain, moved, From::Slot(3), None).unwrap();
        assert_eq!(chain[k].out_chans, Some(swap));
        assert_eq!(heard(&chain, 2), ["Amp"]);
    }

    #[test]
    fn moving_to_an_existing_output_keeps_its_map_and_the_other_lane() {
        let mut chain = vec![slot("EQ"), slot("Multiband"), slot("EQ"), slot("Transient")];
        let sat = beside(&mut chain, 1, slot("Saturation"));
        assert!(to_output(&mut chain, sat));
        let map = ChanMap::straight(2);
        chain[sat].out_chans = Some(map.clone());
        set_gain(&mut chain, From::Slot(sat), 3, -6.);
        assert!(reroute(&mut chain, From::Slot(sat), Some(3), None));
        assert_eq!(heard(&chain, 3), ["Multiband"]);
        assert_eq!(outputs(&chain), [false, false, true, false, true]);
        assert_eq!(chain[sat].out_chans, Some(map));
    }

    #[test]
    fn rerouting_moves_only_one_link_and_leaves_an_unplugged_input_silent() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        let mut map = ChanMap::default();
        map.set(0, 1, true);
        set_gain(&mut chain, From::Slot(0), 1, -5.);
        set_chans(&mut chain, From::Slot(0), 1, Some(map.clone()));
        let original = chain.clone();
        assert!(reroute(&mut chain, From::Slot(0), Some(1), Some(2)));
        assert!(heard(&chain, 1).is_empty());
        assert_eq!(heard(&chain, 2), ["Amp", "Gate"]);
        let moved = cable(&chain, From::Slot(0), Some(2)).unwrap();
        assert_eq!((moved.gain_db, moved.chans), (-5., Some(map)));
        // Spelling a later edit must not revive the implicit serial path.
        set_gain(&mut chain, From::Slot(1), 2, 0.);
        assert!(heard(&chain, 1).is_empty());
        assert!(reroute(&mut chain, From::Slot(0), Some(2), Some(1)));
        assert_eq!(chain, original);
    }

    #[test]
    fn rerouting_an_output_can_reorder_nodes_without_losing_the_channel_map() {
        let mut chain = vec![slot("Gate"), slot("Cab")];
        let k = branch(&mut chain, From::Input, slot("Delay"));
        let id = chain[k].id;
        let mut map = ChanMap::default();
        map.set(2, 0, true);
        chain[k].out_chans = Some(map.clone());
        assert!(reroute(&mut chain, From::Slot(k), None, Some(1)));
        assert_eq!(names(&chain), ["Gate", "Delay", "Cab"]);
        assert_eq!(chain[1].id, id);
        assert_eq!(chain[1].out_chans, None);
        assert_eq!(cable(&chain, From::Slot(1), Some(2)).unwrap().chans, Some(map.clone()));
        assert_eq!(outputs(&chain), [false, false, true]);
        assert!(reroute(&mut chain, From::Slot(1), Some(2), None));
        assert_eq!(chain[1].out_chans, Some(map));
        assert_eq!(outputs(&chain), [false, true, true]);
        assert_eq!(heard(&chain, 2), ["Gate"]);
    }

    #[test]
    fn invalid_or_lossy_drops_are_refused_before_mutating_the_chain() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        let plain = chain.clone();
        assert!(!reroute(&mut chain, From::Slot(1), Some(2), Some(0)));
        assert!(!reroute(&mut chain, From::Slot(0), Some(1), Some(0)));
        assert!(!reroute(&mut chain, From::Input, Some(0), None));
        assert!(!reroute(&mut chain, From::Input, Some(0), Some(99)));
        assert!(!reroute(&mut chain, From::Slot(99), None, Some(0)));
        assert!(!reroute(&mut chain, From::Slot(0), Some(2), Some(1)));
        assert!(!connect(&mut chain, From::Slot(0), 1));
        assert_eq!(shift(&mut chain, 2, From::Slot(99), Some(1)), None);
        assert_eq!(shift(&mut chain, 2, From::Input, Some(1)), None);
        assert_eq!(shift(&mut chain, 2, From::Slot(0), None), None);
        assert_eq!(shift_parallel(&mut chain, 0, From::Slot(99), true), None);
        assert_eq!(shift_parallel(&mut chain, 99, From::Slot(0), false), None);
        assert_eq!(chain, plain);
        assert!(connect(&mut chain, From::Slot(0), 2));
        set_gain(&mut chain, From::Slot(0), 1, -6.);
        let split = chain.clone();
        assert!(!reroute(&mut chain, From::Slot(0), Some(1), Some(2)));
        assert_eq!(chain, split);
        assert!(reroute(&mut chain, From::Slot(0), Some(1), None));
        assert_eq!(chain[0].out_gain_db, -6.);
    }

    #[test]
    fn reordering_parallel_lanes_keeps_each_lanes_gain_and_routing() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        beside(&mut chain, 1, slot("Delay"));
        let id = chain[1].id;
        set_gain(&mut chain, From::Slot(0), 1, -3.);
        set_gain(&mut chain, From::Slot(1), 3, -6.);
        let mut map = ChanMap::default();
        map.set(1, 0, true);
        set_chans(&mut chain, From::Slot(1), 3, Some(map.clone()));
        let at = shift_parallel(&mut chain, 1, From::Slot(2), true).unwrap();
        assert_eq!(names(&chain), ["Gate", "Delay", "Amp", "Cab"]);
        assert_eq!((at, chain[at].id), (2, id));
        assert_eq!(cable(&chain, From::Slot(0), Some(at)).unwrap().gain_db, -3.);
        let old = cable(&chain, From::Slot(at), Some(3)).unwrap();
        assert_eq!((old.gain_db, old.chans), (-6., Some(map)));
        assert_eq!(cable(&chain, From::Slot(1), Some(3)).unwrap().gain_db, 0.);
        assert_eq!(outputs(&chain), [false, false, false, true]);
        let at = shift_parallel(&mut chain, at, From::Slot(1), true).unwrap();
        assert_eq!(names(&chain), ["Gate", "Amp", "Delay", "Cab"]);
        assert_eq!(at, 1);
        let at = shift_parallel(&mut chain, at, From::Slot(0), false).unwrap();
        assert_eq!(cable(&chain, From::Slot(0), Some(at)).unwrap().gain_db, -3.);
        assert_eq!(outputs(&chain), [false, false, true, true]);
        assert_eq!(heard(&chain, 2), ["Delay"]);
    }

    #[test]
    fn moving_a_branch_onto_the_dry_output_keeps_the_dry_mapping() {
        let mut chain = vec![slot("Gate")];
        let k = branch(&mut chain, From::Slot(0), slot("Delay"));
        let id = chain[k].id;
        let mut map = ChanMap::default();
        map.set(3, 0, true);
        chain[0].out_chans = Some(map.clone());
        chain[k].out_chans = Some(ChanMap::straight(2));
        let moved = shift(&mut chain, k, From::Slot(0), None).unwrap();
        assert_eq!(chain[moved].id, id);
        assert_eq!(chain[moved].out_chans, Some(map));
        assert_eq!(outputs(&chain), [false, true]);
    }

    #[test]
    fn links_survive_a_save() {
        let mut chain = vec![slot("Gate"), slot("EQ")];
        let k = branch(&mut chain, From::Input, slot("Delay"));
        assert!(set_cable_gain(&mut chain, From::Slot(k), None, -6.));
        let text = crate::yaml::to_string(&chain).unwrap();
        let back: Vec<FxSlot> = serde_yaml_ng::from_str(&text).unwrap();
        assert_eq!(back, chain);
    }

    #[test]
    fn a_split_keeps_its_dry_path_and_can_lose_it_again() {
        let mut chain = vec![slot("Amp"), slot("Cab")];
        let delay = branch(&mut chain, From::Slot(1), slot("Delay"));
        assert_eq!(outputs(&chain), [false, true, true], "the cab still plays beside its delay");
        let reverb = insert(&mut chain, From::Slot(delay), None, slot("Reverb"));
        assert_eq!(heard(&chain, reverb).len(), 1);
        assert_eq!(outputs(&chain), [false, true, false, true]);
        assert!(cut_output(&mut chain, 1), "the cab can go only to the delay");
        assert_eq!(outputs(&chain), [false, false, false, true]);
        assert!(!cut_output(&mut chain, 3), "the last block can't go nowhere");
        assert!(to_output(&mut chain, 1));
        remove(&mut chain, reverb);
        assert_eq!(outputs(&chain), [false, true, true]);
        let d = chain.iter().position(|s| s.name == "Delay").unwrap();
        remove(&mut chain, d);
        assert_eq!(outputs(&chain), [false, true]);
        assert!(is_plain(&chain), "the out mark goes once nothing else hears it");
    }
}
