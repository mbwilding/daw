//! Recover the lane view from the actual signal paths. No layout information
//! is saved, so loading a chain and undoing an edit always give the same view.

use super::{From, FxSlot, reroute, sources};
use std::collections::{BTreeMap, BTreeSet};

/// A split and its matching join (None means Output). Each lane lists all
/// its slots in chain order, including any nested groups, without the two
/// boundary slots. Parents precede children when a split is shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub from: From,
    pub to: Option<usize>,
    pub lanes: Vec<Vec<usize>>,
}

// Use two virtual slot numbers for Input and Output. The same reduction can
// then validate a proposed join without cloning plugins or changing slot IDs.
struct Routes {
    input: usize,
    output: usize,
    edges: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Node {
    // One entry per upstream neighbor, one path per parallel lane. An empty
    // path is a direct cable, not a lane that can be moved independently.
    incoming: BTreeMap<usize, Vec<Vec<usize>>>,
    outgoing: BTreeSet<usize>,
}

impl Routes {
    fn new(chain: &[FxSlot]) -> Self {
        let (input, output) = (chain.len(), chain.len() + 1);
        let mut edges = Vec::with_capacity(chain.len() + 1);
        let mut ends = vec![true; chain.len()];
        for k in 0..chain.len() {
            for (from, _) in sources(chain, k) {
                let source = match from {
                    From::Input => input,
                    From::Slot(j) => {
                        ends[j] = chain[j].out;
                        j
                    }
                };
                edges.push((source, k));
            }
        }
        for (k, end) in ends.into_iter().enumerate() {
            if end { edges.push((k, output)); }
        }
        Self { input, output, edges }
    }

    fn segment(&self, from: usize, to: usize, mut paths: Vec<Vec<usize>>, groups: &mut Vec<Group>) -> Option<Vec<usize>> {
        if paths.len() == 1 { return paths.pop(); }
        // A dry send or duplicate cable cannot be expressed as an FX lane.
        if paths.iter().any(Vec::is_empty) { return None; }
        for path in &mut paths { path.sort_unstable(); }
        paths.sort_unstable_by_key(|lane| lane[0]);
        let members = paths.iter().flatten().copied().collect();
        groups.push(Group {
            from: if from == self.input { From::Input } else { From::Slot(from) },
            to: (to != self.output).then_some(to),
            lanes: paths,
        });
        Some(members)
    }

    // Contract a slot only when it has a single neighbor on each side.
    // Paths with identical endpoints can then collapse into a parallel
    // group. Delaying that step until a boundary is consumed keeps three
    // siblings side by side instead of nesting the first two arbitrarily.
    fn reduce(&self) -> Option<Vec<Group>> {
        let mut nodes: Vec<_> = (0..=self.output).map(|_| Node::default()).collect();
        for &(from, to) in &self.edges {
            nodes[from].outgoing.insert(to);
            nodes[to].incoming.entry(from).or_default().push(Vec::new());
        }
        let mut groups = Vec::new();
        let mut pending: Vec<_> = (0..self.input).rev().collect();
        while let Some(k) = pending.pop() {
            if nodes[k].incoming.len() != 1 || nodes[k].outgoing.len() != 1 { continue; }
            let (from, before) = nodes[k].incoming.pop_first()?;
            let to = nodes[k].outgoing.pop_first()?;
            if from == to { return None; }
            nodes[from].outgoing.remove(&k);
            let after = nodes[to].incoming.remove(&k)?;
            let mut path = self.segment(from, k, before, &mut groups)?;
            path.push(k);
            path.extend(self.segment(k, to, after, &mut groups)?);
            nodes[from].outgoing.insert(to);
            nodes[to].incoming.entry(from).or_default().push(path);
            pending.extend([from, to]);
        }
        let paths = nodes[self.output].incoming.remove(&self.input)?;
        // Reject partial matches on disconnected, crossed or cyclic graphs.
        if self.segment(self.input, self.output, paths, &mut groups)?.len() != self.input { return None; }
        groups.sort_unstable_by_key(|g| (
            match g.from { From::Input => 0, From::Slot(k) => k + 1 },
            g.lanes[0][0],
            std::cmp::Reverse(g.to.unwrap_or(self.output)),
        ));
        Some(groups)
    }
}

struct Join {
    routes: Routes,
    edge: usize,
    from: From,
    current: Option<usize>,
    lane: Vec<usize>,
}

impl Join {
    fn at(chain: &[FxSlot], end: usize) -> Option<Self> {
        if end >= chain.len() { return None; }
        let routes = Routes::new(chain);
        let edge = routes.edges.iter().position(|&(from, _)| from == end)?;
        // The innermost group owns the return when nested groups share a join.
        for group in routes.reduce()?.into_iter().rev() {
            if let Some(lane) = group.lanes.into_iter().find(|l| l.last() == Some(&end)) {
                return Some(Self { routes, edge, from: group.from, current: group.to, lane });
            }
        }
        None
    }

    fn accepts(&mut self, to: Option<usize>) -> bool {
        if to == self.current { return false; }
        if let Some(k) = to {
            if k >= self.routes.input || self.lane.contains(&k) { return false; }
            if matches!(self.from, From::Slot(split) if k <= split) { return false; }
        }
        self.routes.edges[self.edge].1 = to.unwrap_or(self.routes.output);
        self.routes.reduce().is_some_and(|next| {
            next.iter().any(|g| g.from == self.from && g.to == to && g.lanes.contains(&self.lane))
        })
    }
}

/// Closed parallel groups in display order. Custom graphs that cannot be
/// represented exactly by serial slots and parallel lanes have no lane view.
pub fn groups(chain: &[FxSlot]) -> Vec<Group> {
    if chain.iter().all(|s| s.inputs.is_empty()) { return Vec::new(); }
    Routes::new(chain).reduce().unwrap_or_default()
}

/// Valid alternate destinations for the end of a lane, in chain order,
/// with Output last. A move may form nested groups, but cannot split the
/// moved lane or leave a custom graph that the lane view cannot display.
pub fn join_targets(chain: &[FxSlot], lane_end: usize) -> Vec<Option<usize>> {
    let Some(mut join) = Join::at(chain, lane_end) else { return Vec::new() };
    (0..chain.len()).map(Some).chain([None]).filter(|&to| join.accepts(to)).collect()
}

/// Redirect a single lane return. The canonical edit moves its existing
/// cable, including gain and channel mapping, and restores topological order.
pub fn move_join(chain: &mut Vec<FxSlot>, lane_end: usize, to: Option<usize>) -> bool {
    let Some(mut join) = Join::at(chain, lane_end) else { return false };
    join.accepts(to) && reroute(chain, From::Slot(lane_end), join.current, to)
}
