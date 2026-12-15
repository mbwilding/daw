//! Lay out the graph once for measurement, painting and hit testing.
use super::{cables, flow, From, FxSlot, Oversampling};

pub(in crate::views) const MIN_PANE: f32 = 184.;
pub(super) const AUTO_LANE: f32 = 150.;
const MIN_LANE: f32 = 118.;
const LANE_GAP: f32 = 26.;
const PAD: f32 = 24.;
pub(super) const IO_PAD: f32 = 6.;
pub(super) const IO: f32 = 20.;
pub(super) const DETOUR: f32 = 52.;
// The fork and return use the same mirrored bend. Keep the level
// control on the straight section so neither curve passes under it.
const STEM: f32 = 19.;
const BEND: f32 = 35.;
const FORK: f32 = STEM + BEND;
pub(super) const RETURN: f32 = FORK + 23.;

pub(in crate::views) fn max_pane(width: f32) -> f32 {
    (width - 360.).min(width * 0.72).max(MIN_PANE)
}

pub(crate) struct Grid {
    pub(super) at: Vec<(usize, f32)>,
    pub(super) lanes: usize,
    pub(super) detours: usize,
    pub(super) wiring: bool,
    pub(super) bh: f32,
    pub(super) bw: f32,
    pub(super) center: f32,
    pub(super) incoming: Vec<usize>,
    pub(super) wires: Vec<Wire>,
    pub(super) bands: Vec<Band>,
    pub(super) splits: Vec<From>,
    pub(super) joins: Vec<Option<usize>>,
    pub(super) rows: Vec<f32>,
    viewport: f32,
}

pub(super) struct Band {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) tint: usize,
}

/// Widen the path as branches appear, leaving the editor useful space.
/// A deeper graph scrolls inside the same full-height viewport.
pub(in crate::views) fn panel_grid(chain: &[FxSlot], width: f32, room: f32, saved: Option<f32>, native: Option<f32>, wiring: bool) -> (f32, Grid, f32) {
    // Use a common lane width so controls and ports do not jump from row to row.
    let preferred = chain.iter().map(|slot| {
        let badge = if slot.oversample.max(slot.container_oversample) == Oversampling::Off { 0.0 } else { 32.0 };
        let label = slot.name.chars().take(48).map(|ch| match ch {
            'i' | 'l' | 'I' | ' ' | '.' => 4.,
            'M' | 'W' | 'm' | 'w' => 11.,
            _ if ch.is_ascii() => 7.5,
            _ => 13.,
        }).sum::<f32>();
        (74.0 + badge + label).ceil()
    }).fold(AUTO_LANE, f32::max).min(234.);
    let preferred_pane = |lanes: usize| {
        if let Some(w) = saved.filter(|w| w.is_finite()) {
            return w.max(MIN_PANE);
        }
        // A native editor dictates the new window size. Basing the lane width
        // on the old window would make it grow again after the fit, stealing
        // space from the editor and bringing back the horizontal scrollbar.
        if let Some(editor) = native {
            let needed = (preferred + LANE_GAP) * lanes as f32 - LANE_GAP + 2. * PAD + 14.;
            return needed.min((editor * 0.75).max(preferred + 2. * PAD + 14.));
        }
        let lane = preferred.min((width * 0.24).max(AUTO_LANE));
        let needed = (lane + LANE_GAP) * lanes as f32 - LANE_GAP + 2. * PAD + 14.;
        needed.min((width - 520.).min(width * 0.6).max(AUTO_LANE + 2. * PAD + 14.))
    };
    let pane = |lanes| {
        let w = preferred_pane(lanes);
        if native.is_some() || saved.is_some() { w.min(max_pane(width)) } else { w }
    };
    let grid = layout(chain, |lanes| pane(lanes) - 14., room - 24.0 - 2.0 * (IO_PAD + IO), wiring);
    let actual = pane(grid.lanes);
    let shortfall = preferred_pane(grid.lanes) - actual;
    (actual, grid, shortfall)
}

pub(in crate::views) fn full_grid(chain: &[FxSlot], width: f32, room: f32, wiring: bool) -> (f32, Grid, f32) {
    let pane = (width - 24.).max(MIN_PANE);
    let grid = layout(chain, |_| pane - 14., room - 24. - 2. * (IO_PAD + IO), wiring);
    (pane, grid, 0.)
}

pub(super) type Curve = [[f32; 2]; 4];

pub(super) struct Wire {
    pub(super) from: From,
    pub(super) to: Option<usize>,
    pub(super) gain: f32,
    pub(super) mapped: bool,
    pub(super) curves: Vec<Curve>,
}

fn handles(a: [f32; 2], b: [f32; 2]) -> Curve {
    let mid = (a[1] + b[1]) * 0.5;
    [a, [a[0], mid], [b[0], mid], b]
}


// Measure inside out so nested branches reserve their full width even above
// or below the split. Place outside in, centered in the enclosing lane.
fn assign_lanes(groups: &[flow::Group], at: &mut [(usize, f32)]) -> usize {
    let mut spans = vec![1usize; at.len()];
    let mut sizes = Vec::with_capacity(groups.len());
    let mut lanes = 1;
    for group in groups.iter().rev() {
        let widths: Vec<_> = group.lanes.iter().map(|lane| lane.iter().map(|&k| spans[k]).max().unwrap_or(1)).collect();
        let total = widths.iter().sum::<usize>();
        for &k in group.lanes.iter().flatten() { spans[k] = total; }
        lanes = lanes.max(total);
        sizes.push((total, widths));
    }
    for pos in at.iter_mut() { pos.1 = (lanes - 1) as f32 * 0.5; }
    for (group, (total, widths)) in groups.iter().zip(sizes.into_iter().rev()) {
        let mut left = at[group.lanes[0][0]].1 - (total - 1) as f32 * 0.5;
        for (lane, width) in group.lanes.iter().zip(widths) {
            for &k in lane { at[k].1 = left + (width - 1) as f32 * 0.5; }
            left += width as f32;
        }
    }
    lanes
}

// Crossed sends, disconnected inserts and explicit dry paths can have no
// unique lane decomposition. Keep all their edges and reserve bypass gutters.
fn custom_lanes(at: &mut [(usize, f32)], depth: usize) -> usize {
    let mut counts = vec![0usize; depth];
    for (row, lane) in at.iter_mut() {
        *lane = counts[*row] as f32;
        counts[*row] += 1;
    }
    let lanes = counts.iter().copied().max().unwrap_or(1);
    for (row, lane) in at { *lane += (lanes - counts[*row]) as f32 * 0.5; }
    lanes
}

pub(super) fn layout(chain: &[FxSlot], width: impl FnOnce(usize) -> f32, height: f32, wiring: bool) -> Grid {
    let mut at: Vec<_> = flow::columns(chain).into_iter().map(|row| (row, 0.)).collect();
    let depth = at.iter().map(|p| p.0 + 1).max().unwrap_or(0);
    let groups = flow::groups(chain);
    let custom = groups.is_empty() && !flow::is_plain(chain);
    let lanes = if custom { custom_lanes(&mut at, depth) } else { assign_lanes(&groups, &mut at) };
    let available = width(lanes);
    let bh = if height < 220. { 28. } else { 34. };
    // In the smallest dock leave space below the first insert while still
    // fitting the 22-point add target between adjacent nodes.
    let gap = if wiring { 38. } else if height < 72. { 24. } else { 30. };
    let mut extra = vec![0_f32; depth + 1];
    let (mut splits, mut joins) = (Vec::new(), Vec::new());
    for group in &groups {
        if !splits.contains(&group.from) {
            let row = match group.from { From::Input => 0, From::Slot(k) => at[k].0 + 1 };
            extra[row] = extra[row].max(FORK - gap);
            splits.push(group.from);
        }
        if !joins.contains(&group.to) {
            let row = group.to.map_or(depth, |k| at[k].0);
            let room = if wiring { FORK + 13. } else { RETURN + 40. };
            extra[row] = extra[row].max(room - gap);
            joins.push(group.to);
        }
    }
    let mut top = 0.;
    let rows = extra.into_iter().map(|extra| {
        top += gap + extra;
        let y = top;
        top += bh;
        y
    }).collect();
    let mut g = Grid { at, lanes, wiring, detours: 0, bh, bw: 0., center: 0.,
        viewport: height, rows, splits, joins, bands: Vec::new(), incoming: vec![0; chain.len()], wires: Vec::new() };
    let fit = |g: &mut Grid| {
        let room = available - g.detours as f32 * DETOUR;
        g.bw = ((room - PAD * 2. + LANE_GAP) / lanes as f32 - LANE_GAP).max(MIN_LANE);
        g.center = (size(g)[0] - g.detours as f32 * DETOUR) * 0.5;
    };
    fit(&mut g);
    let connections = cables(chain);
    if custom {
        g.detours = connections.iter().filter(|(from, to, _, _)| blocked(&g, out_of(&g, *from), into(&g, *to))).count();
        fit(&mut g);
    }
    let mut gutter = size(&g)[0] - g.detours as f32 * DETOUR - PAD + DETOUR * 0.5;
    for (from, to, gain, mapped) in connections {
        if let Some(k) = to { g.incoming[k] += 1; }
        let a = out_of(&g, from);
        let b = into(&g, to);
        let curves = if custom && blocked(&g, a, b) {
            let top = [gutter, a[1] + gap];
            let bottom = [gutter, b[1] - gap];
            gutter += DETOUR;
            vec![handles(a, top), handles(top, bottom), handles(bottom, b)]
        } else if g.joins.contains(&to) {
            // Keep the short side vertical until both branches finish.
            let y = join_y(&g, to);
            let bend = [a[0], y - FORK];
            let merge = [b[0], y - STEM];
            vec![handles(a, bend), handles(bend, merge)]
        } else if g.splits.contains(&from) {
            let fork = [a[0], a[1] + STEM];
            let bend = [b[0], a[1] + FORK];
            if b[1] > bend[1] { vec![handles(fork, bend), handles(bend, b)] }
            else { vec![handles(fork, b)] }
        } else {
            vec![handles(a, b)]
        };
        g.wires.push(Wire { from, to, gain, mapped, curves });
    }
    for group in &groups {
        let y = out_of(&g, group.from)[1] + STEM + 5.;
        let height = join_y(&g, group.to) - FORK - 5. - y;
        for lane in &group.lanes {
            let (mut left, mut right) = (f32::MAX, 0f32);
            for &k in lane {
                let x = block_xy(&g, g.at[k])[0];
                left = left.min(x);
                right = right.max(x + g.bw);
            }
            g.bands.push(Band { x: left - 6., y, width: right - left + 12., height, tint: lane[0] });
        }
    }
    g
}

/// Paint each shared segment once, independently of lane order and color.
pub(super) fn fork_stem(g: &Grid, from: From) -> Curve {
    let a = out_of(g, from);
    handles(a, [a[0], a[1] + STEM])
}

pub(super) fn join_stem(g: &Grid, to: Option<usize>) -> Curve {
    let b = into(g, to);
    handles([b[0], join_y(g, to) - STEM], b)
}

pub(super) fn block_xy(g: &Grid, (depth, lane): (usize, f32)) -> [f32; 2] {
    [PAD + lane * (g.bw + LANE_GAP), g.rows[depth]]
}

pub(super) fn size(g: &Grid) -> [f32; 2] {
    [PAD * 2. + g.lanes as f32 * (g.bw + LANE_GAP) - LANE_GAP + g.detours as f32 * DETOUR,
     g.viewport.max(*g.rows.last().unwrap())]
}

pub(super) fn out_of(g: &Grid, f: From) -> [f32; 2] {
    match f {
        From::Input => [g.center, 0.],
        From::Slot(j) => {
            let [x, y] = block_xy(g, g.at[j]);
            [x + g.bw / 2., y + g.bh]
        }
    }
}

pub(super) fn join_y(g: &Grid, to: Option<usize>) -> f32 {
    to.map_or_else(|| *g.rows.last().unwrap(), |k| g.rows[g.at[k].0])
}

pub(super) fn into(g: &Grid, to: Option<usize>) -> [f32; 2] {
    match to {
        Some(k) => {
            let [x, y] = block_xy(g, g.at[k]);
            [x + g.bw / 2., y]
        }
        None => [g.center, size(g)[1]],
    }
}

fn blocked(g: &Grid, a: [f32; 2], b: [f32; 2]) -> bool {
    g.at.iter().any(|&pos| {
        let [x, y] = block_xy(g, pos);
        y > a[1] && y < b[1] && x < a[0].max(b[0]) && x + g.bw > a[0].min(b[0])
    })
}
