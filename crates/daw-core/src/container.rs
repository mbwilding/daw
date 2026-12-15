//! An FX container is a slot holding a chain of its own, with its own channel count,
//! input and output pins, wet level, bypass and per-chain options.
//! The engine plays a chain with containers as one routed graph, [`playable`] working it out:
//! what's inside hears the container's input through its input pins, and what it plays goes
//! back through its output pins, mixed with what it heard by its wet.

use crate::chans::{ChanMap, Pins};
use crate::flow::{INPUT, Link, sources};
use crate::project::FxSlot;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// How deep containers nest.
pub const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Container {
    /// Its effects, heard as a chain is: a slot with no links hears the one before it, the
    /// first the container's input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxSlot>,
    /// How many channels it runs on, 0 for as many as the chain around it.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub channels: u8,
}

/// A chain's plugin delay compensation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PdcMode {
    /// Compensate for the whole chain's latency at once (default).
    #[default]
    PerChain,
    /// Classic mode compensates for each effect's latency in turn. It sounds the same
    /// here, since latency is never rounded up to the block.
    PerFx,
    /// The chain's latency isn't made up for: it plays that much late.
    Ignore,
    /// The master's latency is left out of what the project makes up for, so playing and
    /// monitoring through tracks' own hardware outputs isn't held back by it.
    HardwareOutputs,
}

impl PdcMode {
    pub const ALL: [PdcMode; 4] = [PdcMode::PerChain, PdcMode::PerFx, PdcMode::Ignore, PdcMode::HardwareOutputs];

    pub fn label(self) -> &'static str {
        match self {
            PdcMode::PerChain => "Per-chain compensation",
            PdcMode::PerFx => "Per-FX compensation (legacy)",
            PdcMode::Ignore => "Ignore plug-in delay",
            PdcMode::HardwareOutputs => "Hardware output compensation (master track only)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PdcMode::PerChain => "chain",
            PdcMode::PerFx => "fx",
            PdcMode::Ignore => "ignore",
            PdcMode::HardwareOutputs => "hardware",
        }
    }

    /// The `PDC_OPTIONS` number: 0 classic, 1 per chain, 2 ignore, 3 hardware outputs.
    pub fn rpp_code(self) -> i64 {
        match self {
            PdcMode::PerFx => 0,
            PdcMode::PerChain => 1,
            PdcMode::Ignore => 2,
            PdcMode::HardwareOutputs => 3,
        }
    }

    pub fn from_rpp(n: i64) -> PdcMode {
        match n {
            0 => PdcMode::PerFx,
            2 => PdcMode::Ignore,
            3 => PdcMode::HardwareOutputs,
            _ => PdcMode::PerChain,
        }
    }

    /// Whether the chain's latency counts toward compensation. `master` says it's the master's.
    pub fn compensates(self, master: bool) -> bool {
        !matches!(self, PdcMode::Ignore) && !(master && self == PdcMode::HardwareOutputs)
    }
}

impl FxSlot {
    /// An empty container.
    pub fn container(fx: Vec<FxSlot>) -> FxSlot {
        let mut s = FxSlot::empty_named("Container");
        s.container = Some(Box::new(Container { fx, channels: 0 }));
        s
    }

    /// A copy whose plugins, here and inside, run as instances of their own.
    pub fn duplicate(&self) -> FxSlot {
        let mut s = self.clone();
        visit_mut(std::slice::from_mut(&mut s), &mut |x| {
            if let Some(p) = x.plugin.as_mut() {
                *p = p.duplicate();
            }
        });
        s
    }
}

/// Every slot of `chain` and of the containers in it, each container before what it holds.
pub fn walk(chain: &[FxSlot]) -> Walk<'_> {
    Walk { remaining: chain, parents: [&[]; MAX_DEPTH], depth: 0 }
}

pub struct Walk<'a> {
    remaining: &'a [FxSlot],
    parents: [&'a [FxSlot]; MAX_DEPTH],
    depth: usize,
}

impl<'a> Iterator for Walk<'a> {
    type Item = &'a FxSlot;
    fn next(&mut self) -> Option<&'a FxSlot> {
        loop {
            if let Some((slot, rest)) = self.remaining.split_first() {
                self.remaining = rest;
                if self.depth < MAX_DEPTH && let Some(c) = &slot.container {
                    self.parents[self.depth] = rest;
                    self.depth += 1;
                    self.remaining = &c.fx;
                }
                return Some(slot);
            }
            self.depth = self.depth.checked_sub(1)?;
            self.remaining = self.parents[self.depth];
        }
    }
}

/// Call `f` on every slot of `chain` and of the containers in it.
pub fn visit_mut(chain: &mut [FxSlot], f: &mut impl FnMut(&mut FxSlot)) {
    fn go(chain: &mut [FxSlot], f: &mut impl FnMut(&mut FxSlot), depth: usize) {
        for s in chain {
            f(s);
            if depth < MAX_DEPTH
                && let Some(c) = s.container.as_mut()
            {
                go(&mut c.fx, f, depth + 1);
            }
        }
    }
    go(chain, f, 0)
}

/// The slot with id `id`, here or in a container.
pub fn find(chain: &[FxSlot], id: u32) -> Option<&FxSlot> {
    walk(chain).find(|s| s.id == id)
}

pub fn find_mut(chain: &mut [FxSlot], id: u32) -> Option<&mut FxSlot> {
    for s in chain {
        if s.id == id {
            return Some(s);
        }
        if let Some(found) = s.container.as_mut().and_then(|c| find_mut(&mut c.fx, id)) {
            return Some(found);
        }
    }
    None
}

/// The chain inside the containers `path` names by id, in turn from `chain`.
pub fn inner<'a>(chain: &'a [FxSlot], path: &[u32]) -> Option<&'a [FxSlot]> {
    path.iter().try_fold(chain, |c, id| c.iter().find(|s| s.id == *id)?.container.as_deref().map(|c| c.fx.as_slice()))
}

pub fn inner_mut<'a>(chain: &'a mut Vec<FxSlot>, path: &[u32]) -> Option<&'a mut Vec<FxSlot>> {
    let mut at = chain;
    for id in path {
        at = &mut at.iter_mut().find(|s| s.id == *id)?.container.as_mut()?.fx;
    }
    Some(at)
}

/// Whether `chain` needs working out before it plays: it has a container or an offline slot.
pub fn needs_play(chain: &[FxSlot]) -> bool {
    chain.iter().any(|s| s.container.is_some() || s.offline)
}

/// `chain` as the engine plays it on `width` channels: containers opened up into one routed
/// graph and offline slots passing their sound by, unloaded. Every slot keeps its id. A
/// container is left out, what heard it hearing what comes out of it, unless it plays at the
/// chain's output, where a slot by its id with nothing to run takes what comes out of it.
pub fn playable(chain: &[FxSlot], width: usize) -> Cow<'_, [FxSlot]> {
    if !needs_play(chain) {
        return Cow::Borrowed(chain);
    }
    let mut out = Vec::with_capacity(chain.len() * 2);
    let mut alias = Vec::new();
    open(chain, &[Link::new(INPUT)], Around::default(), width.max(1), 0, &mut out, &mut alias);
    for s in &mut out {
        let links = std::mem::take(&mut s.inputs);
        s.inputs = links.into_iter().flat_map(|l| resolve(&alias, l)).collect();
    }
    for k in 0..out.len() {
        let before = if k == 0 { INPUT } else { out[k - 1].id };
        if matches!(&out[k].inputs[..], [l] if l.from == before && l.gain_db == 0.0 && l.chans.is_none()) {
            out[k].inputs.clear();
        }
    }
    Cow::Owned(out)
}

/// Follow a route through a container boundary, applying each gain and
/// channel map once, in signal order.
fn through_link(first: &Link, next: &Link) -> Link {
    Link { from: first.from, gain_db: first.gain_db + next.gain_db, chans: ChanMap::after(next.chans.as_ref(), first.chans.as_ref()) }
}

/// What a link to a left out container comes to: the links its output is.
fn resolve(alias: &[(u32, Vec<Link>)], l: Link) -> Vec<Link> {
    if l.from == INPUT { return vec![l]; }
    match alias.iter().rev().find(|(id, _)| *id == l.from) {
        Some((_, to)) => to.iter().flat_map(|o| resolve(alias, through_link(o, &l))).collect(),
        None => vec![l],
    }
}

/// `links` with `map` after each one's own channels.
fn through(links: &[Link], map: Option<&ChanMap>) -> Vec<Link> {
    links.iter().map(|l| Link { chans: ChanMap::after(map, l.chans.as_ref()), ..l.clone() }).collect()
}

fn db(g: f32) -> f32 {
    20.0 * g.max(1e-9).log10()
}

/// Open `chain`, heard through `heard`, onto `out`, and return what its end plays: each slot
/// no later one hears, or marked to play there, through its output channels.
#[allow(clippy::too_many_arguments)]
fn open(chain: &[FxSlot], heard: &[Link], at: Around, width: usize, depth: usize, out: &mut Vec<FxSlot>, alias: &mut Vec<(u32, Vec<Link>)>) -> Vec<Link> {
    let ends = crate::flow::outputs(chain);
    let mut plays = Vec::new();
    for (k, s) in chain.iter().enumerate() {
        let mut links = Vec::new();
        for (_, l) in sources(chain, k) {
            match l.from {
                INPUT => links.extend(heard.iter().map(|h| through_link(h, &l))),
                _ => links.push(l),
            }
        }
        if links.is_empty() {
            links.push(Link::new(u32::MAX));
        }
        match s.container.as_deref().filter(|_| depth < MAX_DEPTH) {
            Some(c) => {
                let inside = Around { off: at.off || s.bypass, offline: at.offline || s.offline, os: at.os.max(s.oversample).min(crate::fx::Oversampling::X16) };
                let mut to = container(s, c, &links, inside, width, depth, out, alias);
                // At the outer output there is no downstream slot to resolve an
                // alias. Include any inner lane levels before deciding whether
                // the output needs a summing node.
                if depth == 0 && ends[k] && !alias.is_empty() {
                    to = to.into_iter().flat_map(|l| resolve(alias, l)).collect();
                }
                let plain = matches!(&to[..], [l] if l.gain_db == 0.0 && l.chans.is_none() && l.from != INPUT && l.from != u32::MAX);
                if depth == 0 && ends[k] && (s.out || s.out_chans.is_some() || s.out_gain_db != 0.0 || !plain) {
                    let mut node = FxSlot::empty_named(&s.name);
                    (node.id, node.inputs, node.out, node.out_chans) = (s.id, to, s.out, s.out_chans.clone());
                    node.out_gain_db = s.out_gain_db;
                    out.push(node);
                } else {
                    alias.push((s.id, to));
                }
            }
            None => {
                let mut x = s.clone();
                x.inputs = links;
                // Nested sends feed their own container's mix via `plays`.
                // They must not also feed the outer chain directly.
                if depth > 0 {
                    (x.out, x.out_chans, x.out_gain_db) = (false, None, 0.0);
                }
                x.bypass |= at.off;
                x.container_oversample = x.container_oversample.max(at.os);
                if at.offline || s.offline {
                    (x.plugin, x.builtin, x.instrument, x.container) = (None, None, None, None);
                }
                out.push(x);
            }
        }
        if ends[k] {
            plays.push(Link { from: s.id, gain_db: s.out_gain_db, chans: s.out_chans.clone() });
        }
    }
    plays
}

/// What the containers around a chain do to it: bypass it, take it offline, oversample it.
#[derive(Clone, Copy, Default)]
struct Around {
    off: bool,
    offline: bool,
    os: crate::fx::Oversampling,
}

#[allow(clippy::too_many_arguments)]
fn container(s: &FxSlot, c: &Container, heard: &[Link], at: Around, width: usize, depth: usize, out: &mut Vec<FxSlot>, alias: &mut Vec<(u32, Vec<Link>)>) -> Vec<Link> {
    let channels = if c.channels == 0 { width } else { (c.channels as usize).min(width) };
    let straight = ChanMap::straight(width);
    let pins = s.pins.clone().unwrap_or_else(|| Pins::straight(channels, channels));
    let into = (pins.ins != straight).then_some(pins.ins);
    let back = (pins.outs != straight).then(|| pins.outs.flipped());
    let start = out.len();
    let inside = through(heard, into.as_ref());
    let ends = open(&c.fx, &inside, at, width, depth + 1, out, alias);
    if out.len() == start {
        return heard.to_vec();
    }
    if at.off {
        let mut links = heard.to_vec();
        links.extend(out[start..].iter().map(|x| Link { from: x.id, gain_db: f32::NEG_INFINITY, chans: None }));
        return links;
    }
    let mut links = if back.is_none() && into.is_none() {
        ends
    } else {
        let covered = back.as_ref().map_or(u128::MAX, |b| (0..width).filter(|&t| b.get(t) != 0).fold(0, |m, t| m | (1 << t)));
        let mut pass = ChanMap::default();
        for t in (0..width).filter(|t| covered & (1 << t) == 0) {
            pass.set(t, t, true);
        }
        let mut links = through(&ends, back.as_ref());
        if pass != ChanMap::default() {
            links.extend(through(heard, Some(&pass)));
        }
        links
    };
    let wet = if s.wet.is_finite() { s.wet.clamp(0.0, 1.0) } else { 1.0 };
    if wet < 1.0 {
        for l in &mut links {
            l.gain_db += db(wet);
        }
        links.extend(heard.iter().map(|l| Link { gain_db: l.gain_db + db(1.0 - wet), ..l.clone() }));
        links.retain(|l| l.gain_db > -170.0);
    }
    links
}

/// Wrap the slots of `chain` at `picked` (indices, in order) in a new container where the
/// first of them was. Returns the container's index.
pub fn wrap(chain: &mut Vec<FxSlot>, picked: &[usize]) -> Option<usize> {
    let first = *picked.iter().min()?;
    if picked.iter().any(|&k| k >= chain.len()) {
        return None;
    }
    crate::flow::spell(chain);
    let ids: Vec<u32> = picked.iter().map(|&k| chain[k].id).collect();
    let mut taken: Vec<FxSlot> = Vec::with_capacity(ids.len());
    chain.retain(|s| {
        if ids.contains(&s.id) {
            taken.push(s.clone());
            false
        } else {
            true
        }
    });
    let mut outer: Vec<Link> = Vec::new();
    for l in taken.iter().flat_map(|s| s.inputs.iter()).filter(|l| !ids.contains(&l.from)) {
        if !outer.iter().any(|o| o.from == l.from) {
            outer.push(l.clone());
        }
    }
    // A common split point feeds the new container once. Each lane
    // keeps its own input level and channel map inside.
    let split = taken.len() > 1 && outer.len() == 1;
    if split {
        outer[0] = Link::new(outer[0].from);
    }
    for s in &mut taken {
        for l in &mut s.inputs {
            if !ids.contains(&l.from) {
                if split { l.from = INPUT; } else { *l = Link::new(INPUT); }
            }
        }
        s.inputs.dedup_by(|a, b| a.from == b.from && a.from == INPUT);
    }
    // When the selected lanes converge on one effect, the new container
    // sums their returns. Preserve the individual gains before the sum.
    if taken.len() > 1 && !taken.iter().any(|slot| slot.out) {
        let mut joins = chain.iter_mut().filter(|s| s.inputs.iter().any(|l| ids.contains(&l.from)));
        if let Some(join) = joins.next() && joins.next().is_none() {
            for l in &mut join.inputs {
                if let Some(slot) = taken.iter_mut().find(|slot| slot.id == l.from) {
                    slot.out = true;
                    slot.out_gain_db = std::mem::take(&mut l.gain_db);
                    slot.out_chans = l.chans.take();
                }
            }
        }
    }
    let mut c = FxSlot::container(taken);
    // Wrapping a single node leaves all sends (including a separate
    // output return) on the same cables outside the new container.
    if let Some([slot]) = c.container.as_mut().map(|c| c.fx.as_mut_slice()) {
        c.out = std::mem::take(&mut slot.out);
        c.out_gain_db = std::mem::take(&mut slot.out_gain_db);
        c.out_chans = slot.out_chans.take();
    }
    c.id = walk(chain).chain(c.container.iter().flat_map(|x| walk(&x.fx))).map(|s| s.id).max().unwrap_or(0) + 1;
    c.inputs = if outer.is_empty() { vec![Link::new(INPUT)] } else { outer };
    let cid = c.id;
    for s in chain.iter_mut() {
        for l in &mut s.inputs {
            if ids.contains(&l.from) {
                l.from = cid;
            }
        }
        s.inputs.dedup_by(|a, b| a.from == b.from);
    }
    let at = first.min(chain.len());
    chain.insert(at, c);
    crate::flow::settle(chain);
    if let Some(c) = chain.iter_mut().find(|s| s.id == cid).and_then(|s| s.container.as_mut()) {
        crate::flow::settle(&mut c.fx);
    }
    chain.iter().position(|s| s.id == cid)
}

/// Take the effects out of the container at `k`, putting them where it was, as one plain
/// stretch of the chain when it was one.
pub fn unwrap(chain: &mut Vec<FxSlot>, k: usize) -> bool {
    if !chain.get(k).is_some_and(FxSlot::is_container) { return false; }
    crate::flow::spell(chain);
    let cid = chain[k].id;
    let to_output = crate::flow::outputs(chain)[k];
    let heard = chain[k].inputs.clone();
    let mut inner = chain[k].container.take().unwrap().fx;
    crate::flow::spell(&mut inner);
    let ends = crate::flow::outputs(&inner);
    let mut last = Vec::new();
    for (s, end) in inner.iter_mut().zip(ends) {
        if end {
            last.push(Link { from: s.id, gain_db: s.out_gain_db, chans: s.out_chans.clone() });
            s.out = to_output;
            if to_output {
                s.out_gain_db += chain[k].out_gain_db;
                s.out_chans = ChanMap::after(chain[k].out_chans.as_ref(), s.out_chans.as_ref());
            } else {
                s.out_gain_db = 0.0;
                s.out_chans = None;
            }
        }
    }
    if last.is_empty() {
        last.clone_from(&heard);
    }
    for s in &mut inner {
        let links = std::mem::take(&mut s.inputs);
        s.inputs = links.into_iter().flat_map(|l| if l.from == INPUT { heard.iter().map(|h| through_link(h, &l)).collect() } else { vec![l] }).collect();
    }
    chain.remove(k);
    for s in chain.iter_mut() {
        let links = std::mem::take(&mut s.inputs);
        s.inputs = links.into_iter().flat_map(|l| if l.from == cid { last.iter().map(|h| through_link(h, &l)).collect() } else { vec![l] }).collect();
    }
    chain.splice(k..k, inner);
    crate::flow::settle(chain);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(name: &str) -> FxSlot {
        FxSlot::plugin(name, crate::PluginFormat::Clap, crate::plugin::PluginRef::new(name, "", None))
    }

    fn heard(chain: &[FxSlot]) -> Vec<(String, Vec<u32>)> {
        (0..chain.len()).map(|k| (chain[k].name.clone(), sources(chain, k).map(|(_, l)| l.from).collect())).collect()
    }

    #[test]
    fn a_container_plays_as_its_effects_in_its_place() {
        let mut nested = vec![fx("A"), FxSlot::container(vec![fx("B"), fx("C")]), fx("D")];
        FxSlot::number(&mut nested);
        assert_eq!(walk(&nested).count(), 5, "ids reach inside");
        let flat = playable(&nested, 2);
        let names: Vec<&str> = flat.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C", "D"], "a plain container leaves no slot of its own");
        assert!(flat.iter().all(|s| s.inputs.is_empty()), "and plays as a plain chain");
        assert!(matches!(playable(&[fx("A")], 2), Cow::Borrowed(_)));
    }

    #[test]
    fn moving_effects_into_a_container_and_out_again_keeps_the_chain() {
        let mut chain = vec![fx("A"), fx("B"), fx("C"), fx("D")];
        FxSlot::number(&mut chain);
        let before = heard(&chain);
        let k = wrap(&mut chain, &[1, 2]).unwrap();
        assert_eq!((k, chain.len()), (1, 3));
        let c = chain[1].container.as_ref().unwrap();
        assert_eq!(c.fx.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["B", "C"]);
        assert!(chain.iter().all(|s| s.inputs.is_empty()), "still one plain line");
        assert_eq!(heard(&playable(&chain, 2)), before, "it sounds the same");
        assert!(unwrap(&mut chain, 1));
        assert_eq!(heard(&chain), before);
    }

    #[test]
    fn wrapping_a_split_keeps_the_return_level_separate_from_the_next_send() {
        let mut chain = vec![fx("A"), fx("B")];
        FxSlot::number(&mut chain);
        chain[0].out = true;
        chain[0].out_gain_db = -6.0;
        chain[0].inputs.push(Link { gain_db: -3.0, ..Link::new(INPUT) });
        let before = chain.clone();
        let at = wrap(&mut chain, &[0]).unwrap();
        let flat = playable(&chain, 2);
        assert_eq!(flat[0].inputs[0].gain_db, -3.0);
        assert_eq!(flat[1].out_gain_db, -6.0);
        assert_eq!(crate::flow::outputs(&flat), [false, true, true]);
        assert!(unwrap(&mut chain, at));
        assert_eq!(chain, before);
    }

    #[test]
    fn wrapping_parallel_effects_preserves_each_level_before_and_after_the_effect() {
        let mut chain = vec![fx("A"), fx("C")];
        crate::flow::beside(&mut chain, 0, fx("B"));
        for (k, db) in [(0, -2.0), (1, -4.0)] {
            crate::flow::set_gain(&mut chain, crate::flow::From::Input, k, db);
            crate::flow::set_gain(&mut chain, crate::flow::From::Slot(k), 2, db - 1.0);
        }
        let before = chain.clone();
        let at = wrap(&mut chain, &[0, 1]).unwrap();
        assert_eq!(playable(&chain, 2).as_ref(), before.as_slice());
        assert!(unwrap(&mut chain, at));
        assert_eq!(chain, before);
    }

    #[test]
    fn nested_returns_apply_once_and_do_not_leak_to_the_outer_output() {
        let mut a = fx("A");
        a.out = true;
        a.out_gain_db = -4.0;
        let mut inner = FxSlot::container(vec![a, fx("B")]);
        inner.out_gain_db = -3.0;
        let mut chain = vec![FxSlot::container(vec![inner])];
        FxSlot::number(&mut chain);
        let flat = playable(&chain, 2);
        assert_eq!(crate::flow::outputs(&flat), [false, false, true]);
        let levels = |slot: &FxSlot| slot.inputs.iter().map(|l| l.gain_db).collect::<Vec<_>>();
        assert_eq!(levels(&flat[2]), [-7.0, -3.0]);
        chain.push(fx("C"));
        FxSlot::number(&mut chain);
        let flat = playable(&chain, 2);
        assert_eq!(crate::flow::outputs(&flat), [false, false, true]);
        assert_eq!(flat[2].name, "C");
        assert_eq!(levels(&flat[2]), [-7.0, -3.0]);
        assert!(unwrap(&mut chain, 0));
        assert!(unwrap(&mut chain, 0));
        assert_eq!(levels(&chain[2]), [-7.0, -3.0]);
        assert_eq!(crate::flow::outputs(&chain), [false, false, true]);
    }

    #[test]
    fn copies_get_their_own_plugins_and_offline_effects_unload() {
        let mut chain = vec![FxSlot::container(vec![fx("A")])];
        let copy = chain[0].duplicate();
        let instance = |s: &FxSlot| s.container.as_ref().unwrap().fx[0].plugin.as_ref().unwrap().instance;
        assert_ne!(instance(&copy), instance(&chain[0]));
        chain[0].offline = true;
        assert!(playable(&chain, 2).iter().all(|s| s.plugin.is_none()), "nothing inside an offline container loads");
        chain[0].offline = false;
        chain[0].bypass = true;
        assert!(playable(&chain, 2).iter().all(|s| s.bypass || s.plugin.is_none()));
    }
}
