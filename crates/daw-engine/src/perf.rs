//! Where the audio thread's time goes: each track and effect, read from the cells the audio
//! thread adds its nanoseconds to, with the latency each effect adds.

use crate::graph::{Graph, Stage};
use daw_core::TrackId;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// One effect's share of the time and the latency it adds.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct FxCost {
    /// Its place in the chain.
    pub slot: usize,
    /// Stable identity in the original chain, including nested effects.
    pub id: u32,
    /// Share of one core it took since the last reading.
    pub cpu: f32,
    /// Frames of latency it reports.
    pub latency: usize,
}

/// A track's share of the time, its effects included, or the master's when `track` is `None`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct TrackCost {
    pub track: Option<TrackId>,
    pub cpu: f32,
    /// Frames of latency its effects add.
    pub latency: usize,
    /// Frames it's held back to line up with plugin latency elsewhere.
    pub compensation: usize,
    pub fx: Vec<FxCost>,
}

/// What the engine costs, as of one reading.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Performance {
    /// Share of each audio callback's time spent working it out, smoothed.
    pub load: f32,
    /// The longest callback since the last reading, as a share of its time.
    pub worst: f32,
    /// Threads that work out a block.
    pub threads: usize,
    pub sample_rate: f64,
    /// Frames the device asks for per callback, once known.
    pub buffer: Option<u32>,
    /// Frames of plugin latency on the longest path to the output.
    pub latency: usize,
    /// Callbacks the device had to fill without us, since the engine started.
    pub dropouts: u64,
    /// Blocks where streamed audio wasn't loaded in time, since the engine started.
    pub late: u64,
    /// Tracks in the order they're worked out, then the master.
    pub tracks: Vec<TrackCost>,
}

struct Row {
    track: Option<TrackId>,
    cell: usize,
    latency: usize,
    compensation: usize,
    fx: Vec<(usize, usize, u32)>,
}

/// The cells of the running graph and what each one is, kept by the engine.
pub(crate) struct Costs {
    cells: Arc<[AtomicU64]>,
    rows: Vec<Row>,
    seen: Vec<u64>,
    at: Instant,
}

impl Default for Costs {
    fn default() -> Self {
        Costs { cells: Arc::new([]), rows: Vec::new(), seen: Vec::new(), at: Instant::now() }
    }
}

impl Costs {
    /// Lay out the cells of a graph about to be sent, each effect with its latency.
    pub fn of(g: &Graph, latency: &mut dyn FnMut(&Stage) -> usize) -> Costs {
        let mut fx = |chain: &[(usize, Stage)], over: &crate::graph::Overs| {
            let raw: Vec<usize> = chain.iter().map(|(_, s)| latency(s)).collect();
            chain.iter().zip(over.reported(&raw)).zip(over.ids.iter()).map(|(((slot, _), latency), &id)| (*slot, latency, id)).collect::<Vec<_>>()
        };
        let mut rows: Vec<Row> = g.nodes.iter().map(|n| Row { track: Some(n.track), cell: n.cost, latency: 0, compensation: n.compensation, fx: fx(&n.fx, &n.over) }).collect();
        rows.push(Row { track: None, cell: g.master_cost, latency: 0, compensation: 0, fx: fx(&g.master_fx, &g.master_over) });
        for r in &mut rows {
            r.latency = r.fx.iter().map(|f| f.1).sum();
        }
        Costs { cells: g.costs.clone(), seen: vec![0; g.costs.len()], rows, at: Instant::now() }
    }

    pub fn patch(&mut self, node: usize, fx: &[(usize, Stage)], ids: &[u32]) -> bool {
        let row = &mut self.rows[node];
        if row.latency != 0 { return false }
        row.fx.clear();
        for (i, (slot, _)) in fx.iter().enumerate() {
            let cell = row.cell + 1 + i;
            self.seen[cell] = self.cells[cell].load(Ordering::Relaxed);
            row.fx.push((*slot, 0, ids[i]));
        }
        true
    }

    /// Each track's and effect's share of a core since the last reading.
    pub fn read(&mut self) -> Vec<TrackCost> {
        let now = Instant::now();
        let wall = now.duration_since(self.at).as_nanos().max(1) as f64;
        self.at = now;
        let mut share = |cell: usize| {
            let total = self.cells[cell].load(Ordering::Relaxed);
            let spent = total.saturating_sub(std::mem::replace(&mut self.seen[cell], total));
            (spent as f64 / wall) as f32
        };
        self.rows
            .iter()
            .map(|r| TrackCost {
                track: r.track,
                cpu: share(r.cell),
                latency: r.latency,
                compensation: r.compensation,
                fx: r.fx.iter().enumerate().map(|(i, &(slot, latency, id))| FxCost { slot, id, cpu: share(r.cell + 1 + i), latency }).collect(),
            })
            .collect()
    }
}
