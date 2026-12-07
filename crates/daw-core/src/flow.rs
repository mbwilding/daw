//! A chain as a graph of blocks, as on an amp modeller's grid: each slot hears other slots by
//! id, so paths split and merge, and every slot no later slot hears plays at the output, as does
//! one marked `out`. A slot with no links hears the one before it, so a plain chain is a
//! straight line. A link can say which channels of what it hears feed which of the slot's,
//! and a slot's pin connector which channels its pins take and play to.

use crate::chans::ChanMap;
use crate::project::FxSlot;
use serde::{Deserialize, Serialize};

/// Where a link starts when it takes the chain's own input.
pub const INPUT: u32 = 0;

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

/// Put a copy of `chain` after the slots of `to`, as Reaper does when an FX chain is dragged onto
/// another track: its slots take ids `to` hasn't used, keeping their links to each other, and
/// what heard the chain's input hears the end of `to` instead.
pub fn append(to: &mut Vec<FxSlot>, chain: &[FxSlot]) {
    let mut chain = chain.to_vec();
    FxSlot::number(&mut chain);
    let base = to.iter().map(|s| s.id).max().unwrap_or(0);
    let last = to.last().map_or(INPUT, |s| s.id);
    for s in &mut chain {
        s.id += base;
        for l in &mut s.inputs {
            l.from = if l.from == INPUT { last } else { l.from + base };
        }
    }
    to.extend(chain);
}

/// Where a slot hears from: the chain's input or an earlier slot, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum From {
    Input,
    Slot(usize),
}

/// Whether every slot hears all of the one before it, and the last plays all its channels.
pub fn is_plain(chain: &[FxSlot]) -> bool {
    chain.iter().all(|s| s.inputs.is_empty() && !s.out && s.out_chans.is_none())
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
        let before = if k == 0 { INPUT } else { chain[k - 1].id };
        if let [l] = &chain[k].inputs[..]
            && l.from == before
            && l.gain_db == 0.0
            && l.chans.is_none()
        {
            chain[k].inputs.clear();
        }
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

/// Let `to` hear `from` as well. Refused when it would feed `to` back into itself.
pub fn connect(chain: &mut Vec<FxSlot>, from: From, to: usize) -> bool {
    if let From::Slot(j) = from
        && (j == to || reaches(chain, to, j))
    {
        return false;
    }
    spell(chain);
    let id = id_of(chain, from);
    if chain[to].inputs.iter().any(|l| l.from == id) {
        return false;
    }
    chain[to].inputs.push(Link::new(id));
    settle(chain);
    true
}

/// Stop `to` hearing `from`. A slot left hearing nothing hears silence.
pub fn disconnect(chain: &mut Vec<FxSlot>, from: From, to: usize) {
    spell(chain);
    let id = id_of(chain, from);
    chain[to].inputs.retain(|l| l.from != id);
    if chain[to].inputs.is_empty() {
        chain[to].inputs.push(Link::new(u32::MAX));
    }
    settle(chain);
}

/// Set the level of the link from `from` into `to`.
pub fn set_gain(chain: &mut Vec<FxSlot>, from: From, to: usize, gain_db: f32) {
    spell(chain);
    let id = id_of(chain, from);
    if let Some(l) = chain[to].inputs.iter_mut().find(|l| l.from == id) {
        l.gain_db = gain_db;
    }
    settle(chain);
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

/// Put `slot` on the wire from `from` into `to` (the output with `None`), and return its index.
pub fn insert(chain: &mut Vec<FxSlot>, from: From, to: Option<usize>, mut slot: FxSlot) -> usize {
    spell(chain);
    let id = chain.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let was = id_of(chain, from);
    slot.id = id;
    slot.inputs = vec![Link::new(was)];
    match (to, from) {
        (Some(t), _) => {
            for l in chain[t].inputs.iter_mut().filter(|l| l.from == was) {
                l.from = id;
            }
        }
        (None, From::Slot(j)) => chain[j].out = false,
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
    let id = chain.iter().map(|s| s.id).max().unwrap_or(0) + 1;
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
pub fn beside(chain: &mut Vec<FxSlot>, k: usize, slot: FxSlot) -> usize {
    spell(chain);
    let of = chain[k].id;
    let at = |chain: &[FxSlot], id: u32| chain.iter().position(|s| s.id == id);
    let from: Vec<Option<u32>> = sources(chain, k).map(|(f, _)| match f {
        From::Input => None,
        From::Slot(j) => Some(chain[j].id),
    }).collect();
    let into: Vec<u32> = (0..chain.len()).filter(|&j| sources(chain, j).any(|(f, _)| f == From::Slot(k))).map(|j| chain[j].id).collect();
    let heard = outputs(chain)[k];
    let from_of = |chain: &[FxSlot], id: Option<u32>| id.and_then(|id| at(chain, id)).map_or(From::Input, From::Slot);
    let first = from_of(chain, from.first().copied().flatten());
    let n = branch(chain, first, slot);
    let new = chain[n].id;
    for &id in from.iter().skip(1) {
        let (f, to) = (from_of(chain, id), at(chain, new));
        if let Some(to) = to {
            connect(chain, f, to);
        }
    }
    for id in into {
        if let (Some(n), Some(to)) = (at(chain, new), at(chain, id)) {
            connect(chain, From::Slot(n), to);
        }
    }
    if let (true, Some(n), Some(k)) = (heard, at(chain, new), at(chain, of))
        && outputs(chain)[k]
    {
        to_output(chain, n);
    }
    at(chain, new).unwrap_or(0)
}

/// Take slot `k` out, the slots that heard it hearing what it heard instead.
pub fn remove(chain: &mut Vec<FxSlot>, k: usize) -> Option<FxSlot> {
    if k >= chain.len() {
        return None;
    }
    spell(chain);
    let was_out = outputs(chain)[k];
    let gone = chain.remove(k);
    if was_out {
        for l in &gone.inputs {
            if let Some(s) = chain.iter_mut().find(|s| s.id == l.from) {
                s.out = true;
                s.out_chans = ChanMap::after(gone.out_chans.as_ref(), l.chans.as_ref());
            }
        }
    }
    for s in chain.iter_mut() {
        if let Some(i) = s.inputs.iter().position(|l| l.from == gone.id) {
            let was = s.inputs.remove(i);
            let mut at = i;
            for l in &gone.inputs {
                if !s.inputs.iter().any(|m| m.from == l.from) {
                    s.inputs.insert(at, Link { from: l.from, gain_db: l.gain_db + was.gain_db, chans: ChanMap::after(was.chans.as_ref(), l.chans.as_ref()) });
                    at += 1;
                }
            }
        }
    }
    settle(chain);
    Some(gone)
}

/// Move slot `k` onto the wire from `from` into `to`, closing the gap it leaves.
pub fn shift(chain: &mut Vec<FxSlot>, k: usize, from: From, to: Option<usize>) -> Option<usize> {
    let id = chain.get(k)?.id;
    let (from_id, to_id) = {
        FxSlot::number(chain);
        (id_of(chain, from), to.map(|t| chain[t].id))
    };
    if from_id == id || to_id == Some(id) {
        return None;
    }
    let slot = remove(chain, k)?;
    let find = |chain: &[FxSlot], id: u32| if id == INPUT { Some(From::Input) } else { chain.iter().position(|s| s.id == id).map(From::Slot) };
    let from = find(chain, from_id)?;
    let to = match to_id {
        Some(t) => Some(chain.iter().position(|s| s.id == t)?),
        None => None,
    };
    let at = insert(chain, from, to, FxSlot { inputs: Vec::new(), out: false, out_chans: None, ..slot });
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
    fn an_appended_split_chain_keeps_its_links_and_hears_the_end_of_the_chain_before() {
        let slot = |id: u32, inputs: Vec<Link>| FxSlot { id, inputs, ..FxSlot::builtin(crate::fx::Builtin::Utility(Default::default())) };
        let mut to = vec![slot(1, vec![]), slot(2, vec![])];
        let split = [slot(1, vec![Link::new(INPUT)]), slot(2, vec![Link::new(INPUT)]), slot(3, vec![Link::new(1), Link::new(2)])];
        append(&mut to, &split);
        let ids: Vec<u32> = to.iter().map(|s| s.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        assert_eq!(to[2].inputs[0].from, 2, "what heard the input hears the end of the chain before");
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
    fn removing_a_slot_hands_what_it_heard_to_what_heard_it() {
        let mut chain = vec![slot("Gate"), slot("Saturation"), slot("EQ")];
        branch(&mut chain, From::Slot(0), slot("Delay"));
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        let delay = chain.iter().position(|s| s.name == "Delay").unwrap();
        connect(&mut chain, From::Slot(delay), eq);
        let sat = chain.iter().position(|s| s.name == "Saturation").unwrap();
        remove(&mut chain, sat);
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        assert_eq!(heard(&chain, eq), ["Gate", "Delay"]);
        let gate = chain.iter().position(|s| s.name == "Gate").unwrap();
        remove(&mut chain, gate);
        assert_eq!(heard(&chain, 0), ["in"]);
        let eq = chain.iter().position(|s| s.name == "EQ").unwrap();
        assert_eq!(heard(&chain, eq), ["in", "Delay"]);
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
    fn links_survive_a_save() {
        let mut chain = vec![slot("Gate"), slot("EQ")];
        branch(&mut chain, From::Input, slot("Delay"));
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
