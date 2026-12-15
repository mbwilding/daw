//! Top-to-bottom signal flow. Parallel paths occupy neighboring lanes.
//! Drop on a cable to move an effect in series or pull from an output to add a send.

use super::fx_chain::FxCmd;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::flow::{self, From};
use daw_core::fx::{Builtin, Oversampling};
use daw_core::{FxSlot, TrackId};
use rune_ui::{Color, DragPayload, El, ElementShader, LineCap, Path, PopupItem, PopupMenu, ShaderSpec, Shape, Tx, canvas, col, el, row, text};

const MIN_LANE: f32 = 118.0;
const AUTO_LANE: f32 = 148.0;
pub(super) const MIN_PANE: f32 = MIN_LANE + 2. * PAD + 14.;

pub(super) fn max_pane(width: f32) -> f32 {
    (width - 360.).min(width * 0.72).max(MIN_PANE)
}
const LANE_GAP: f32 = 12.0;
const PAD: f32 = 6.0;
const IO: f32 = 18.0;
const DETOUR: f32 = 52.0;

thread_local! {
    static FLOW: ShaderSpec = ShaderSpec::new(include_str!("blockflow.wgsl"));
}

/// Where a new block goes: on the cable from one place into a block (the output with `None`),
/// or on a path of its own beside the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Wire(From, Option<usize>),
    After(From),
    Branch(From),
    Beside(usize),
}

// A slot number is only meaningful inside its original chain. Rune forwards
// drags across windows, including to a different chain with the same slots.
struct ChainDrag<T> {
    owner: Option<TrackId>,
    path: Vec<u32>,
    payload: T,
}

fn chain_drag<T: Copy + Send + Sync + 'static>(owner: Option<TrackId>, payload: T) -> impl Fn(&State) -> Option<DragPayload> {
    move |s| Some(DragPayload::new(ChainDrag { owner, path: s.fx_path(owner).to_vec(), payload }))
}

fn local<T: Copy + Send + Sync + 'static>(s: &State, owner: Option<TrackId>, p: &DragPayload) -> Option<T> {
    let d = p.downcast_ref::<ChainDrag<T>>()?;
    (d.owner == owner && d.path == s.fx_path(owner)).then_some(d.payload)
}

/// A block being dragged onto a cable.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BlockDrag(usize);

/// A cable being pulled from a block's output, or the input's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WireDrag(From);

/// Dragging an existing receiver moves just that cable. Dragging a source always adds.
#[derive(Clone, Copy, Debug)]
struct MoveCable(From, Option<usize>);

fn move_cable(s: &mut State, owner: Option<TrackId>, MoveCable(from, old): MoveCable, to: Option<usize>) {
    if old == to { return; }
    let mut next = s.chain(owner).to_vec();
    if !flow::reroute(&mut next, from, old, to) {
        s.notice = Some(if to.is_none() {
            "Set cable level to 0 dB before moving it to Output."
        } else {
            "Cannot connect here. Check for feedback or an existing connection."
        }.into());
        return;
    }
    let focus = s.fx_focus.and_then(|k| s.chain(owner).get(k)).map(|f| f.id);
    s.rewire(owner, "Move cable", |fx| {
        *fx = next;
        fx.iter().position(|f| Some(f.id) == focus)
    });
}

fn preview(s: &mut State, owner: Option<TrackId>, place: Place, hover: &rune_ui::PayloadHover) {
    if hover.over() {
        s.fx_drop = Some((owner, place));
    } else if s.fx_drop == Some((owner, place)) {
        s.fx_drop = None;
    }
}

/// Put `slot` into `fx` where `place` says, at the end with `None`. Returns its index.
pub fn put(fx: &mut Vec<FxSlot>, slot: FxSlot, place: Option<Place>) -> usize {
    match place {
        Some(Place::After(from)) => flow::insert_after(fx, from, slot),
        Some(Place::Wire(from, to)) => flow::insert(fx, from, to, slot),
        Some(Place::Branch(from)) => flow::branch(fx, from, slot),
        Some(Place::Beside(k)) if k < fx.len() => flow::beside(fx, k, slot),
        _ => flow::append_effect(fx, slot),
    }
}

impl State {
    /// Add `slot` to the chain where [`State::fx_place`] says, or at the end, and show it.
    pub fn add_slot(&mut self, owner: Option<TrackId>, label: &str, slot: FxSlot) {
        if let Some(k) = self.fx_replace.take().filter(|&k| k < self.chain(owner).len()) {
            self.fx_place = None;
            self.change_chain(owner, &label.replacen("Add", "Replace with", 1), Gesture::Step, |fx| replace(&mut fx[k], slot));
            self.fx_focus = Some(k);
            return;
        }
        let place = self.fx_place.take();
        let at = std::cell::Cell::new(0);
        self.change_chain(owner, label, Gesture::Step, |fx| at.set(put(fx, slot, place)));
        self.fx_focus = Some(at.get());
    }

    fn rewire(&mut self, owner: Option<TrackId>, label: &str, f: impl FnOnce(&mut Vec<FxSlot>) -> Option<usize>) {
        let focus = std::cell::Cell::new(None);
        self.change_chain(owner, label, Gesture::Step, |fx| focus.set(f(fx)));
        if let Some(k) = focus.get() {
            self.fx_focus = Some(k);
        }
    }
}

/// Replace `old` with `new`, keeping the slot's ID, where it sits
/// in the chain, its bypass, pins and wet.
pub fn replace(old: &mut FxSlot, new: FxSlot) {
    let keep = std::mem::replace(old, new);
    old.sidechain = keep.sidechain;
    old.key_pair = keep.key_pair;
    (old.id, old.inputs, old.out, old.out_chans, old.bypass, old.pins, old.wet) = (keep.id, keep.inputs, keep.out, keep.out_chans, keep.bypass, keep.pins, keep.wet);
}

/// Each slot has a depth and a lane. A cable skipping a block can use a
/// narrow gutter on the right without displacing the other lanes.
pub struct Grid {
    at: Vec<(usize, usize)>,
    depth: usize,
    lanes: usize,
    detours: usize,
    tall: bool,
    bh: f32,
    bw: f32,
    gap: f32,
    viewport: f32,
    center: f32,
    offsets: Vec<f32>,
    incoming: Vec<usize>,
    wires: Vec<Wire>,
}

/// Widen the path as branches appear, leaving the editor useful space.
/// A deeper graph scrolls inside the same full-height viewport.
pub(super) fn panel_grid(chain: &[FxSlot], width: f32, room: f32, saved: Option<f32>, native: Option<f32>, mixing: bool) -> (f32, Grid, f32) {
    // Use a common lane width so controls and ports do not jump from row to row.
    let preferred = chain.iter().map(|slot| {
        let badge = if slot.oversample.max(slot.container_oversample) == Oversampling::Off { 0.0 } else { 32.0 };
        let label = slot.name.chars().take(48).map(|ch| match ch {
            'i' | 'l' | 'I' | ' ' | '.' => 4.,
            'M' | 'W' | 'm' | 'w' => 11.,
            _ if ch.is_ascii() => 7.5,
            _ => 13.,
        }).sum::<f32>();
        (96.0 + badge + label).ceil()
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
    let grid = layout(chain, |lanes| pane(lanes) - 14., room - 24.0 - 2.0 * (PAD + IO), mixing);
    let actual = pane(grid.lanes);
    let shortfall = preferred_pane(grid.lanes) - actual;
    (actual, grid, shortfall)
}

fn layout(chain: &[FxSlot], width: impl FnOnce(usize) -> f32, height: f32, mixing: bool) -> Grid {
    let cols = flow::columns(chain);
    let outs = flow::outputs(chain);
    let mut heir: std::collections::HashMap<From, usize> = std::collections::HashMap::new();
    for k in 0..chain.len() {
        for (f, _) in flow::sources(chain, k) {
            let carries_on = match f {
                From::Slot(j) => !outs[j],
                From::Input => true,
            };
            if carries_on {
                heir.entry(f).or_insert(k);
            }
        }
    }
    let mut taken = std::collections::HashSet::new();
    let mut at: Vec<(usize, usize)> = Vec::with_capacity(chain.len());
    for (k, &col) in cols.iter().enumerate() {
        let row_of = |f: From| match f {
            From::Input => 0,
            From::Slot(j) => at.get(j).map_or(0, |&(_, r)| r),
        };
        let first = flow::sources(chain, k).next().map(|(f, _)| f);
        let want = match flow::sources(chain, k).map(|(f, _)| f).find(|f| heir.get(f) == Some(&k)) {
            Some(f) => row_of(f),
            None => first.map_or(0, |f| row_of(f) + 1),
        };
        let mut r = want;
        while !taken.insert((col, r)) {
            r += 1;
        }
        at.push((col, r));
    }
    let depth = cols.iter().max().map_or(0, |c| c + 1);
    let lanes = at.iter().map(|a| a.1 + 1).max().unwrap_or(1);
    let mixed = mixing || chain.iter().any(|f| f.wet < 1.);
    let tall = height >= 220.0 || mixed;
    let detail = mixed || chain.iter().any(|f| f.offline || f.container.is_some() || f.plugin.is_some()
        || matches!(f.builtin, Some(Builtin::Amp(_) | Builtin::Cab(_))));
    let bh = if !tall { 26.0 } else if detail { 44.0 } else { 36.0 };
    let available = width(lanes);
    let bw = ((available - PAD * 2.0 + LANE_GAP) / lanes as f32 - LANE_GAP).max(MIN_LANE);
    // Keep cable drop targets clear of the output jacks. Only the final run
    // stretches to meet the fixed output strip in a short chain.
    let gap = if tall { 30.0 } else { 26.0 };
    let center = available * 0.5;
    let mut spans = vec![(usize::MAX, 0); depth];
    for &(row, lane) in &at {
        spans[row].0 = spans[row].0.min(lane);
        spans[row].1 = spans[row].1.max(lane);
    }
    // A short branch that runs directly to Output still occupies its lane
    // beside later effects. Keep its cable clear until the paths really join.
    let mut pass = vec![(usize::MAX, 0); depth];
    for (&(row, lane), &out) in at.iter().zip(&outs) {
        if out {
            pass[row].0 = pass[row].0.min(lane);
            pass[row].1 = pass[row].1.max(lane);
        }
    }
    let mut through = (usize::MAX, 0);
    let offsets = spans.into_iter().zip(pass).map(|((first, last), (lo, hi))| {
        through = (through.0.min(lo), through.1.max(hi));
        let (first, last) = (first.min(through.0), last.max(through.1));
        if first == usize::MAX { return 0.; }
        ((lanes - 1) as f32 - first as f32 - last as f32) * (bw + LANE_GAP) * 0.5
    }).collect();
    let mut g = Grid { depth, lanes, detours: 0, at, tall, bh, bw, gap, viewport: height,
        center, offsets, incoming: vec![0; chain.len()], wires: Vec::new() };
    let connections = cables(chain);
    // Reserve room for explicit bypass wires instead of pushing them off
    // the edge. Keep minimum node widths on narrow, scrollable panels.
    let detours = connections.iter().filter(|(from, to, _, _)| {
        blocked(&g, out_of(&g, *from), into(&g, *to))
    }).count();
    if detours > 0 {
        let old = g.bw;
        g.bw = (old - detours as f32 * DETOUR / lanes as f32).max(MIN_LANE);
        for offset in &mut g.offsets {
            *offset *= (g.bw + LANE_GAP) / (old + LANE_GAP);
        }
    }
    for (from, to, gain, mapped) in connections {
        let a = out_of(&g, from);
        let b = into(&g, to);
        if let Some(k) = to { g.incoming[k] += 1; }
        let curves = route(&mut g, a, b);
        g.wires.push(Wire { from, to, gain, mapped, curves });
    }
    g
}

fn block_xy(g: &Grid, (depth, lane): (usize, usize)) -> [f32; 2] {
    [PAD + g.offsets[depth] + lane as f32 * (g.bw + LANE_GAP), g.gap + depth as f32 * (g.bh + g.gap)]
}

fn size(g: &Grid) -> [f32; 2] {
    [PAD * 2.0 + g.lanes as f32 * (g.bw + LANE_GAP) - LANE_GAP + g.detours as f32 * DETOUR,
     g.viewport.max(g.gap + g.depth as f32 * (g.bh + g.gap))]
}

fn out_of(g: &Grid, f: From) -> [f32; 2] {
    match f {
        From::Input => [g.center, 0.0],
        From::Slot(j) => {
            let [x, y] = block_xy(g, g.at[j]);
            [x + g.bw / 2.0, y + g.bh]
        }
    }
}

fn into(g: &Grid, to: Option<usize>) -> [f32; 2] {
    match to {
        Some(k) => {
            let [x, y] = block_xy(g, g.at[k]);
            [x + g.bw / 2.0, y]
        }
        None => [g.center, size(g)[1]],
    }
}

type Curve = [[f32; 2]; 4];

struct Wire {
    from: From,
    to: Option<usize>,
    gain: f32,
    mapped: bool,
    curves: Vec<Curve>,
}

fn blocked(g: &Grid, a: [f32; 2], b: [f32; 2]) -> bool {
    g.at.iter().any(|&pos| {
        let [x, y] = block_xy(g, pos);
        y > a[1] && y < b[1] && x < a[0].max(b[0]) && x + g.bw > a[0].min(b[0])
    })
}

fn route(g: &mut Grid, a: [f32; 2], b: [f32; 2]) -> Vec<Curve> {
    if !blocked(g, a, b) {
        return vec![handles(a, b)];
    }
    let x = size(g)[0] - PAD + DETOUR / 2.0;
    g.detours += 1;
    let top = [x, a[1] + g.gap];
    let bottom = [x, b[1] - g.gap];
    vec![handles(a, top), handles(top, bottom), handles(bottom, b)]
}

fn handles(a: [f32; 2], b: [f32; 2]) -> Curve {
    let mid = (a[1] + b[1]) * 0.5;
    [a, [a[0], mid], [b[0], mid], b]
}

// Measure each segment the same way the shader does to keep samples continuous through bends.
fn curve_length([a, b, c, d]: Curve) -> f32 {
    if a[0] == d[0] { return d[1] - a[1]; }
    let mut prev = a;
    let mut length = 0.0;
    for i in 1..=16 {
        let t = i as f32 / 16.0;
        let u = 1.0 - t;
        let p = [0, 1].map(|j| u*u*u*a[j] + 3.0*u*u*t*b[j] + 3.0*u*t*t*c[j] + t*t*t*d[j]);
        length += (p[0] - prev[0]).hypot(p[1] - prev[1]);
        prev = p;
    }
    length
}

/// Every cable: where it comes from, the block it goes into (the output with `None`), the
/// link's gain, and whether it carries channels other than each to its own.
fn cables(chain: &[FxSlot]) -> Vec<(From, Option<usize>, f32, bool)> {
    let mut out: Vec<_> = (0..chain.len()).flat_map(|k| flow::sources(chain, k).map(move |(f, l)| (f, Some(k), l.gain_db, l.chans.is_some()))).collect();
    for (k, o) in flow::outputs(chain).into_iter().enumerate() {
        if o {
            out.push((From::Slot(k), None, 0.0, chain[k].out_chans.is_some()));
        }
    }
    if chain.is_empty() {
        out.push((From::Input, None, 0.0, false));
    }
    out
}

/// What a block is, by color: amps and drive warm, cabs teal, time and motion violet, plugins
/// by format.
fn tint(f: &FxSlot) -> Color {
    match &f.builtin {
        Some(Builtin::Amp(_) | Builtin::Saturation(_)) => AMBER(),
        Some(Builtin::Cab(_) | Builtin::Convolution(_)) => TEAL(),
        Some(Builtin::Delay(_) | Builtin::Reverb(_) | Builtin::Chorus(_) | Builtin::Flanger(_) | Builtin::Phaser(_) | Builtin::Shifter(_) | Builtin::Dimension(_)) => VIOLET(),
        Some(Builtin::Compressor(_) | Builtin::Gate(_) | Builtin::Limiter(_) | Builtin::Clipper(_) | Builtin::Transient(_) | Builtin::Multiband(_) | Builtin::DeEsser(_)) => CYAN(),
        Some(_) => ORANGE(),
        None if f.plays_notes() => VIOLET(),
        None => super::mixer::format_color(f.format),
    }
}

fn subtitle(s: &State, f: &FxSlot) -> Option<String> {
    if f.offline {
        return Some("Offline".into());
    }
    if let Some(c) = f.container.as_deref() {
        return Some(match c.fx.len() {
            1 => "Container · 1 FX".into(),
            n => format!("Container · {n} FX"),
        });
    }
    if s.plugin_problem(f).is_some() {
        return Some(if s.plugin_crashed(f) { "Crashed" } else { "Not loaded" }.into());
    }
    let stem = |p: &std::path::Path| p.file_stem().map(|n| n.to_string_lossy().into_owned());
    match &f.builtin {
        Some(Builtin::Amp(_)) if f.model.as_deref().is_some_and(daw_core::builtin::is_builtin) => Some("Missing model".into()),
        Some(Builtin::Cab(_)) if f.impulse.as_deref().is_some_and(daw_core::builtin::is_builtin) => Some("Missing IR".into()),
        Some(Builtin::Cab(c)) if f.impulse.is_none() && !c.synthetic => Some("No IR".into()),
        Some(Builtin::Amp(_)) => Some(f.model.as_deref().and_then(stem).unwrap_or_else(|| "No model".into())),
        Some(Builtin::Cab(c)) => Some(f.impulse.as_deref().and_then(stem).unwrap_or_else(|| format!("{} · {}", c.speaker.name(), c.mic.name()))),
        _ if f.plugin.is_some() => Some(f.format.label().into()),
        _ => None,
    }
}

fn level(s: &State, f: From) -> &rune_ui::Live<f32> {
    match f {
        From::Input => &s.lives.flow_in,
        From::Slot(k) => s.lives.flow.get(k).unwrap_or(&s.lives.flow_in),
    }
}

pub(crate) fn toggle_bypass(s: &mut State, owner: Option<TrackId>, k: usize) {
    s.change_chain(owner, "Bypass", Gesture::Step, |fx| {
        if let Some(x) = fx.get_mut(k) { x.bypass = !x.bypass; }
    })
}

/// The same on/bypass switch on the chain and each mixer insert.
pub(crate) fn power_switch(key: String, f: &FxSlot, size: f32) -> El {
    let (state, action) = if f.bypass { ("bypassed", "Enable") } else { ("on", "Bypass") };
    el().key(key).size(size, size).center().radius(6.0).hover_fill(fg(0.08))
        .child(super::fx_kit::power_light(!f.bypass, TEAL()))
        .role("switch").focusable(true)
        .label(format!("{} {state}", f.name))
        .help(format!("{action} {} without removing it", f.name))
}

fn copy_block(s: &mut State, owner: Option<TrackId>, k: usize, place: Place) {
    s.capture_plugins();
    let reserved = daw_core::container::walk(s.project.chain_of(owner).unwrap_or(&[])).map(|x| x.id).max().unwrap_or(0);
    s.rewire(owner, "Copy block", |fx| {
        let mut copy = fx.get(k)?.duplicate();
        (copy.inputs, copy.out, copy.out_chans) = (Vec::new(), false, None);
        let mut fresh = Vec::new();
        flow::insert_chain(&mut fresh, None, vec![copy], reserved)?;
        Some(put(fx, fresh.pop()?, Some(place)))
    });
}

/// A cable means series, a block means parallel, and the violet plus
/// creates a path straight to Out. Ctrl copies to the same destinations.
fn drop_block(s: &mut State, owner: Option<TrackId>, p: &DragPayload, place: Place, tx: &mut Tx) {
    if let Some(d) = p.downcast_ref::<super::devices::DeviceDrag>() {
        s.fx_place = Some(place);
        s.device_hover = None;
        s.drop_device(owner.map_or(super::devices::Target::Master, super::devices::Target::Track), &d.0);
        s.fx_place = None;
    } else if let Some(BlockDrag(k)) = local::<BlockDrag>(s, owner, p) {
        if tx.mods().ctrl || tx.mods().cmd {
            copy_block(s, owner, k, place);
        } else {
            s.rewire(owner, "Move block", |fx| match place {
                Place::After(_) => None, // Picker only. Drop targets identify a specific cable.
                Place::Wire(from, to) => flow::shift(fx, k, from, to),
                Place::Beside(j) => flow::shift_parallel(fx, k, From::Slot(j), true),
                Place::Branch(from) => flow::shift_parallel(fx, k, from, false),
            });
        }
    }
    if let Some(k) = s.fx_focus { tx.scroll_into_view(format!("block-{k}")); }
}

fn accepts_block(s: &State, owner: Option<TrackId>, p: &DragPayload) -> bool {
    local::<BlockDrag>(s, owner, p).is_some() || p.downcast_ref::<super::devices::DeviceDrag>().is_some()
}

fn block(s: &State, g: &Grid, owner: Option<TrackId>, k: usize, f: &FxSlot, focused: bool) -> El {
    let color = tint(f);
    let on = !f.bypass;
    let power = power_switch(format!("block-on-{k}"), f, if g.tall { 20.0 } else { 16.0 })
        .on_press(move |s: &mut State| toggle_bypass(s, owner, k));
    let bw = g.bw;
    let detail = g.tall.then(|| subtitle(s, f)).flatten();
    let mixed = f.wet < 1. || s.chains.node_mix == Some((owner, k));
    let top = if !g.tall { 5.0 } else if detail.is_some() || mixed { 2.0 } else { (g.bh - 20.0) / 2.0 };
    let meter = el().absolute(8.0, g.bh - 6.0).h(2.0).w(bw - 16.0).radius(1.5).fill(fg(0.06)).child(el().h_full().w_full().radius(1.5).fill(color.alpha(if on { 0.9 } else { 0.25 })).live_w_frac(level(s, From::Slot(k))));
    let hovered = s.fx_drop == Some((owner, Place::Beside(k)));
    let face = col().hover_group()
        .key(format!("block-{k}"))
        .size(bw, g.bh)
        .pl(if g.tall { 8.0 } else { 7.0 }).pr(12.0).pt(top)
        .gap(0.0)
        .radius(8.0)
        .fill(if focused { color.alpha(0.16) } else { fg(0.035) })
        .border(if focused { 1.5 } else { 1.0 }, if focused { color.alpha(0.8) } else { color.alpha(if on { 0.35 } else { 0.12 }) })
        .hover_fill(color.alpha(0.1))
        .role("button")
        .label(f.name.clone())
        .help(format!("{} · Click to edit, double-click to open. Drag onto a block for parallel or a cable for series. Ctrl-drag to copy.", f.name))
        .child(row().gap(4.0).center_y().child(power)
            .child(text(f.name.clone()).font(BODY).color(if on { TEXT() } else { FAINT() }).truncate().grow(1.0).min_w(0.0))
            .children(oversample_badge(f))
            .child(row().key(format!("parallel-{k}")).size(20.0, 18.0).center().radius(5.0)
                .group_opacity(0., 1.).group_focus_within(format!("block-{k}"))
                .role("button").label("Add parallel effect").help("Add parallel effect · Both lanes rejoin at the same destination.")
                .focusable(true).press_on_return().hover_fill(VIOLET().alpha(0.18))
                .child(crate::kit::icon::PARALLEL.el(15.0, TEXT_2()))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.fx_place = Some(Place::Beside(k));
                    s.open_fx_picker(owner, tx);
                }))
            .child(row().key(format!("block-remove-{k}")).size(18., 18.).center().radius(5.)
                .group_opacity(0., 1.).group_focus_within(format!("block-{k}"))
                .role("button").label(format!("Remove {}", f.name)).help("Remove effect")
                .focusable(true).press_on_return().hover_fill(hex(0xD43C45).alpha(0.9))
                .child(crate::kit::icon::CLOSE.el(12., TEXT_2()))
                .on_press(move |s: &mut State| remove(s, owner, k))))
        .children((mixed || detail.is_some()).then(|| row().gap(4.).center_y()
            .children(mixed.then(|| super::fx_strip::node_mix(owner, k, f.wet)))
            .children(detail.map(|t| text(t).font(TINY).color(if on { TEXT_2() } else { GHOST() }).truncate().min_w(0.0)))))
        .children((g.tall && s.inactive_chain(owner).is_none()).then_some(meter))
        .on_press(move |s: &mut State| { s.routing = None; s.fx_focus = Some(k); })
        .focusable(true)
        // Delete removes the selected block and leaves arranger items alone.
        .on_key(move |s: &mut State, e: &rune_ui::KeyEvent, tx: &mut Tx| {
            let plain = !e.mods.cmd && !e.mods.alt && !e.mods.ctrl && !e.mods.shift;
            if plain && matches!(e.key, rune_ui::Key::Delete | rune_ui::Key::Backspace) {
                remove(s, owner, k);
                return true;
            }
            if plain && e.key == rune_ui::Key::Enter {
                s.open_fx_window(owner, k, tx);
                return true;
            }
            let Some(c) = FxCmd::keyed(e, tx) else { return false };
            s.fx_focus = Some(k);
            if let Some(ui) = s.fx_command(c) {
                super::fx_chain::finish(s, ui, tx);
            }
            true
        })
        .on_double_press(move |s: &mut State, tx: &mut Tx| s.open_fx_window(owner, k, tx))
        .on_secondary_press(move |s: &mut State, _, tx: &mut Tx| block_menu(s, owner, k, tx))
        .children(hovered.then(|| row().absolute(0., 0.).size(bw, g.bh).center().radius(8.)
            .fill(PANEL()).border(1.5, VIOLET())
            .child(text(if s.fx_dragging { "In parallel" } else { "Connect here" }).font(SMALL).color(TEXT()))))
        .draggable(chain_drag(owner, BlockDrag(k)))
        .on_payload_drag_start(|s: &mut State, _, _| s.fx_dragging = true)
        .on_payload_drag_end(|s: &mut State, _, _| {
            s.fx_dragging = false;
            s.fx_drop = None;
        })
        .on_payload_hover(move |s: &mut State, h: &rune_ui::PayloadHover, _| preview(s, owner, Place::Beside(k), h))
        .drag_preview_label(f.name.clone())
        .accepts_payload(move |s: &State, p: &DragPayload| accepts_block(s, owner, p) || local::<MoveCable>(s, owner, p).is_some() || local::<WireDrag>(s, owner, p).is_some_and(|w| w.0 != From::Slot(k)))
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, tx: &mut Tx| {
            s.fx_drop = None;
            if let Some(cable) = local::<MoveCable>(s, owner, p) {
                move_cable(s, owner, cable, Some(k));
            } else if let Some(w) = local::<WireDrag>(s, owner, p) {
                let from = w.0;
                let mut refused = false;
                s.rewire(owner, "Connect blocks", |fx| {
                    refused = !flow::connect(fx, from, k);
                    None
                });
                if refused {
                    s.notice = Some("That would feed the block back into itself".into());
                }
            } else {
                drop_block(s, owner, p, Place::Beside(k), tx);
            }
        });
    let port = port(&format!("block-port-{k}"), color, From::Slot(k), owner);
    el().size(bw, g.bh + 7.0).child(face.absolute(0.0, 0.0)).child(port.absolute(bw / 2.0 - 7.0, g.bh - 7.0))
}

/// A click inserts before any split. A drag adds a send to an explicit destination.
fn port(key: &str, color: Color, from: From, owner: Option<TrackId>) -> El {
    let key = key.to_string();
    el()
        .key(key)
        .size(14.0, 14.0)
        .radius(7.0)
        .fill(PANEL())
        .border(2.0, color)
        .hover_fill(color.alpha(0.4))
        .role("button")
        .label("Insert effect after this output")
        .help("Click to insert in series before any split. Drag to another effect to add a connection.")
        .draggable(chain_drag(owner, WireDrag(from)))
        .on_payload_drag_end(|s: &mut State, _, _| s.fx_drop = None)
        .drag_preview_label("Send to…")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.fx_place = Some(Place::After(from));
            s.open_fx_picker(owner, tx);
        })
}

/// A block's right click menu, in the order of the FX chain menu, with what only a
/// graph of blocks has beside it.
fn block_menu(s: &mut State, owner: Option<TrackId>, k: usize, tx: &mut Tx) {
    if k >= s.chain(owner).len() {
        return;
    }
    s.fx_focus = Some(k);
    let f = &s.chain(owner)[k];
    let merges = flow::sources(s.chain(owner), k).count() > 1;
    let chain_os = s.project.chain_oversample(owner).unwrap_or_default();
    let (oversample, pins, notes) = (f.oversample, f.pins.is_some(), f.plays_notes());
    let menu = super::fx_chain::menu(s, owner, Some(k), true, |m| m.item(PopupItem::new("duplicate", "Duplicate in parallel")).item(PopupItem::new("parallel", "Add parallel effect…")).item(PopupItem::new("split-off", "Send through new FX to output…")).children_if(merges, |m| m.item(PopupItem::new("unmerge", "Keep only the first input"))))
        .submenu(format!("Chain oversampling ({})", chain_os.short()), oversample_menu("os-all", Some(chain_os)))
        .submenu(format!("FX instance oversampling ({})", oversample.short()), oversample_menu("os", Some(oversample)));
    let menu = super::fx_chain::menu_tail(s, owner, Some(k), menu)
        .separator()
        .item(PopupItem::new("pins", if pins { "Pin connector… (routed)" } else { "Pin connector…" }));
    let menu = if owner.and_then(TrackId::monitor_pair).is_some() { menu } else {
        menu.item(PopupItem::new("capture", "Capture as a model…").enabled(!notes))
    };
    let anchor = format!("block-{k}");
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor.clone(), move |s: &mut State, picked, tx| match picked {
        Some("add") => {
            s.fx_place = Some(Place::After(From::Slot(k)));
            s.open_fx_picker(owner, tx);
        }
        Some("parallel") => {
            s.fx_place = Some(Place::Beside(k));
            s.open_fx_picker(owner, tx);
        }
        Some("split-off") => {
            s.fx_place = Some(Place::Branch(From::Slot(k)));
            s.open_fx_picker(owner, tx);
        }
        Some("duplicate") => copy_block(s, owner, k, Place::Beside(k)),
        Some("capture") => s.setup_capture(owner, k),
        Some(v) if v.starts_with("os") => {
            let Some((all, os)) = picked_oversample(v) else { return };
            if all {
                return s.set_chain_oversample(owner, os);
            }
            s.change_chain(owner, "Oversampling", Gesture::Step, |fx| {
                if let Some(x) = fx.get_mut(k) {
                    x.oversample = os;
                }
            })
        }
        Some("pins") => s.routing = Some(super::pins::Routing::Pins(k)),
        Some("unmerge") => s.rewire(owner, "Unmerge", |fx| {
            let extra: Vec<From> = flow::sources(fx, k).skip(1).map(|(f, _)| f).collect();
            for f in extra {
                flow::disconnect(fx, f, k);
            }
            None
        }),
        Some(id) => {
            if let Some(c) = FxCmd::parse(id) {
                s.fx_focus = Some(k);
                if let Some(ui) = s.fx_command(c) {
                    super::fx_chain::finish(s, ui, tx);
                }
            }
        }
        None => {}
    });
}

fn remove(s: &mut State, owner: Option<TrackId>, k: usize) {
    s.routing = None;
    s.rewire(owner, "Remove effect", |fx| {
        flow::remove(fx, k);
        k.checked_sub(1)
    });
    if s.chain(owner).is_empty() {
        s.fx_focus = None;
    }
}

/// The factor an effect runs at, on its slot, when it or its container is oversampled.
pub fn oversample_badge(f: &FxSlot) -> Option<El> {
    let os = f.oversample.max(f.container_oversample);
    let help = if f.container_oversample > f.oversample { format!("Runs at {} the rate with the effects beside it in its container", os.short()) } else { format!("Runs at {} the rate", os.short()) };
    (os != Oversampling::Off).then(|| text(os.short()).font(TINY).color(AMBER_TEXT()).px(4.0).radius(4.0).border(1.0, AMBER().alpha(0.4)).help(help))
}

/// The track menu's choice of how a whole chain is oversampled, `on` ticked: items keyed
/// `fx-oversample-off`, `fx-oversample-2x` and so on.
pub fn chain_oversample_menu(on: Oversampling) -> PopupMenu {
    PopupMenu::picker(Oversampling::ALL[..=4].iter().map(|o| (format!("fx-oversample-{}", o.short().to_lowercase()), if *o == Oversampling::Off { "Off".to_string() } else { o.short().to_string() })), &format!("fx-oversample-{}", on.short().to_lowercase()))
}

/// The factor a [`chain_oversample_menu`] item names.
pub fn parse_chain_oversample(id: &str) -> Option<Oversampling> {
    let k = id.strip_prefix("fx-oversample-")?;
    Oversampling::ALL[..=4].iter().copied().find(|o| o.short().to_lowercase() == k)
}

/// The factors an effect can run at, each item keyed `{prefix}|{shift}`, with `on` ticked.
pub fn oversample_menu(prefix: &str, on: Option<Oversampling>) -> PopupMenu {
    Oversampling::ALL[..=4].iter().enumerate().fold(PopupMenu::new(), |m, (k, o)| m.item(PopupItem::new(format!("{prefix}|{k}"), if *o == Oversampling::Off { "Off" } else { o.short() }).checked(on == Some(*o))))
}

/// What an [`oversample_menu`] item picked: whether it was for the whole chain, and the factor.
pub fn picked_oversample(v: &str) -> Option<(bool, Oversampling)> {
    let (prefix, shift) = v.split_once('|')?;
    Some((prefix == "os-all", Oversampling::from_shift(shift.parse().ok()?)))
}

trait ChildrenIf {
    fn children_if(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self
    where
        Self: Sized;
}

impl ChildrenIf for PopupMenu {
    fn children_if(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if on { f(self) } else { self }
    }
}

/// The menu and pointer gestures share the same connection checks and undo step.
fn destinations(chain: &[FxSlot], from: From, old: Option<usize>, gain: f32) -> PopupMenu {
    let mut menu = PopupMenu::new();
    for (i, slot) in chain.iter().enumerate() {
        let current = old == Some(i);
        let valid = !current && flow::can_connect(chain, from, i);
        menu = menu.item(PopupItem::new(format!("dest-{i}"), format!("{} · {}", i + 1, slot.name))
            .checked(current).enabled(valid));
    }
    let allow_output = old.is_some() && matches!(from, From::Slot(i) if gain == 0. || flow::outputs(chain)[i]);
    menu.item(PopupItem::new("dest-output", "Output").checked(old.is_none()).enabled(allow_output))
}

fn pick_destination(s: &mut State, owner: Option<TrackId>, cable: MoveCable, picked: &str) {
    if let Some(target) = picked.strip_prefix("dest-") {
        if target == "output" {
            move_cable(s, owner, cable, None);
        } else if let Ok(k) = target.parse() {
            move_cable(s, owner, cable, Some(k));
        }
    }
}

/// One insert point per cable. Drag it to change the destination.
fn plug(owner: Option<TrackId>, n: usize, wire: &Wire, playing: bool, removable: bool, board_width: f32) -> El {
    let Wire { from, to, gain, mapped, .. } = *wire;
    let [a, _, _, b] = wire.curves[wire.curves.len() / 2];
    let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let left = mid[0] + 32. > board_width;
    let width = if removable { 46. } else { 30. };
    let x = if left { width - 15. } else { 15. };
    let group = format!("wire-actions-{n}");
    let key = format!("block-wire-{n}");
    let menu_anchor = key.clone();
    let insert = el()
        .key(key)
        .absolute(x - 9.0, 1.0)
        .focusable(true).press_on_return()
        .size(18.0, 18.0)
        .radius(9.0)
        .center()
        .fill(PANEL())
        .border(1.0, fg(0.18))
        .hover_fill(CYAN().alpha(0.3))
        .group_opacity(if gain != 0.0 || mapped { 1.0 } else if playing { 0.0 } else { 0.82 }, 1.0)
        .group_focus_within(group.clone())
        .role("button")
        .label("Insert FX in series")
        .draggable(chain_drag(owner, MoveCable(from, to)))
        .drag_preview_label("Move cable")
        .on_payload_drag_end(|s: &mut State, _, _| s.fx_drop = None)
        .help("Click to insert, drag to move this cable, right-click for destination, level and channels")
        .child(text(if gain != 0.0 { format!("{gain:+.0}") } else if mapped { "ch".into() } else { "+".into() }).font(TINY).color(if gain != 0.0 || mapped { AMBER_TEXT() } else { DIM() }))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.fx_place = Some(Place::Wire(from, to));
            s.open_fx_picker(owner, tx);
        })
        .on_secondary_press(move |s: &mut State, _, tx: &mut Tx| {
            let cable = MoveCable(from, to);
            if from == From::Input && to.is_none() { return; }
            let mut menu = PopupMenu::new()
                .submenu("Move connection to", destinations(s.chain(owner), from, to, gain))
                .item(PopupItem::new("cut", "Disconnect cable").enabled(removable))
                .item(PopupItem::new("chans", "Channels…"));
            if to.is_some() {
                menu = [-12.0, -6.0, -3.0, 0.0, 3.0, 6.0].into_iter().fold(menu.separator(), |m, db: f32| {
                    m.item(PopupItem::new(format!("{db}"), if db == 0.0 { "Level 0 dB".to_string() } else { format!("Level {db:+} dB") }))
                });
            }
            tx.popup_menu(menu, &menu_anchor, move |s: &mut State, picked, _| match picked {
                Some(id) if id.starts_with("dest-") => pick_destination(s, owner, cable, id),
                Some("chans") => s.routing = Some(super::pins::Routing::Cable(from, to)),
                Some("cut") if removable => disconnect(s, owner, from, to),
                Some(v) => {
                    if let (Some(to), Ok(db)) = (to, v.parse::<f32>()) {
                        s.rewire(owner, "Cable level", |fx| {
                            flow::set_gain(fx, from, to, db);
                            None
                        });
                    }
                }
                None => {}
            });
        })
        .accepts_payload(move |s: &State, p: &DragPayload| accepts_block(s, owner, p))
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, tx: &mut Tx| drop_block(s, owner, p, Place::Wire(from, to), tx));
    el().key(group.clone()).absolute(mid[0] - x, mid[1] - 10.0).size(width, 20.0).hover_group().child(insert)
        .children(removable.then(|| row().key(format!("wire-disconnect-{n}"))
            .absolute(if left { x - 29. } else { x + 11. }, 1.).size(18., 18.).center().radius(9.)
            .group_opacity(0., 1.).group_focus_within(group)
            .fill(PANEL()).hover_fill(hex(0xD43C45).alpha(0.9))
            .role("button").label("Disconnect cable").help("Disconnect this cable and keep both effects")
            .focusable(true).press_on_return()
            .child(crate::kit::icon::CLOSE.el(12., TEXT_2()))
            .on_press(move |s: &mut State| disconnect(s, owner, from, to))))
}

fn disconnect(s: &mut State, owner: Option<TrackId>, from: From, to: Option<usize>) {
    s.routing = None;
    s.rewire(owner, "Disconnect cable", |fx| {
        match (from, to) {
            (_, Some(k)) => flow::disconnect(fx, from, k),
            (From::Slot(k), None) => { flow::cut_output(fx, k); }
            (From::Input, None) => {}
        }
        None
    });
}

fn io_node(key: &str, label: &str, x: f32, y: f32, w: f32) -> El {
    row().key(key).absolute(x, y).size(w, IO).hover_fill(fg(0.06)).pl(10.0).center_y().radius(10.0).fill(fg(0.03)).border(1.0, fg(0.08)).child(text(label).font(TINY).color(DIM()))
}

/// Draw the same board that the panel measured for its scroll viewport.
pub fn view(s: &State, owner: Option<TrackId>, focus: Option<usize>, pane: f32, g: Grid) -> El {
    let chain = s.chain(owner);
    let [w, h] = size(&g);

    let mut sh = Shape::new().view_box(w, h);
    for wire in &g.wires {
        let path = wire.curves.iter().fold(Path::new().move_to(wire.curves[0][0]), |p, &[_, b, c, d]| p.cubic_to(b, c, d));
        let (f, gain) = (wire.from, wire.gain);
        let tone = match f {
            From::Slot(j) => tint(&chain[j]),
            From::Input => CYAN(),
        };
        sh = sh.stroke_path(&path, 6.0, LineCap::Round, tone.alpha(0.07)).stroke_path(&path, 1.8, LineCap::Round, tone.alpha(if gain != 0.0 { 0.9 } else { 0.5 }));
    }
    let mut board = el().key("blocks").size(w, h).min_w(w).min_h(h).child(canvas(sh).absolute(0.0, 0.0).size(w, h));
    // The engine publishes a single watched chain. Inactive windows must
    // neither consume its waveforms nor overwrite the watched cable mapping.
    let watching = s.inactive_chain(owner).is_none();
    if watching { s.lives.cable_count.set(g.wires.len()); }
    for (n, (wire, wave)) in g.wires.iter().zip(&s.lives.flow_waves).take(if watching { g.wires.len() } else { 0 }).enumerate() {
        let f = wire.from;
        let mut offset = 0.0;
        let tap = match f { From::Input => 0, From::Slot(i) => i + 1 };
        let length = wire.curves.iter().copied().map(curve_length).sum::<f32>();
        let gain = 10.0f32.powf(wire.gain / 20.);
        wave.bind(owner, tap, wire.to.map_or(0, |k| k + 1), chain, gain);
        for (segment, &[a, b, c, d]) in wire.curves.iter().enumerate() {
            let (lo, hi) = ([a[0].min(d[0]) - 22., a[1].min(d[1]) - 22.], [a[0].max(d[0]) + 22., a[1].max(d[1]) + 22.]);
            let (bw, bh) = (hi[0] - lo[0], hi[1] - lo[1]);
            let local = |p: [f32; 2]| [(p[0] - lo[0]) / bw, (p[1] - lo[1]) / bh];
            let color = match f {
                From::Slot(j) => tint(&chain[j]),
                From::Input => CYAN(),
            };
            let mut shader = FLOW.with(|sp| ElementShader::new(sp.clone())).uniform_color(color)
                .uniform_vec4([local(a)[0], local(a)[1], local(b)[0], local(b)[1]])
                .uniform_vec4([local(c)[0], local(c)[1], local(d)[0], local(d)[1]])
                .uniform_vec4([bh, offset, length, 0.]);
            for v in &wave.samples { shader = shader.live_vec4(v); }
            shader = shader.live_vec4(&wave.phase).uniform_color(REC());
            board = board.child(el().key(format!("wire-wave-{n}-{segment}")).absolute(lo[0], lo[1]).size(hi[0] - lo[0], hi[1] - lo[1]).fill(fg(0.0).alpha(0.001)).shader(shader).live_opacity(&wave.level));
            offset += curve_length([a, b, c, d]);
        }
    }
    let strip = pane - 2.0 * PAD - 14.0;
    let input = el().w_full().h(PAD + IO)
        .child(io_node("blocks-in", "Input", PAD, PAD, strip))
        .child(port("blocks-in-port", CYAN(), From::Input, owner).absolute(g.center - 7.0, PAD + IO - 7.0));
    let output = el().w_full().h(PAD + IO).child(
        io_node("blocks-out", "Output", PAD, 0.0, strip)
            .child(el().key("blocks-out-port").absolute(strip * 0.5 - 7., -7.).size(14., 14.)
                .radius(7.).fill(PANEL()).border(2., CYAN()))
            .help("Drag a cable here to move it to Output. Drag a block pin here to add a send.")
            .accepts_payload(move |s: &State, p: &DragPayload| local::<MoveCable>(s, owner, p).is_some() || matches!(local::<WireDrag>(s, owner, p), Some(WireDrag(From::Slot(_)))))
            .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
                if let Some(cable) = local::<MoveCable>(s, owner, p) {
                    move_cable(s, owner, cable, None);
                } else if let Some(WireDrag(From::Slot(k))) = local::<WireDrag>(s, owner, p) {
                    s.rewire(owner, "Connect to the output", |fx| {
                        flow::to_output(fx, k);
                        None
                    });
                }
            }),
    );
    for (k, f) in chain.iter().enumerate() {
        let [x, y] = block_xy(&g, g.at[k]);
        board = board.child(block(s, &g, owner, k, f, focus == Some(k)).absolute(x, y));
        if g.incoming[k] > 1 {
            board = board.child(el().key(format!("merge-{k}")).absolute(x + g.bw * 0.5 - 5., y - 5.)
                .size(10., 10.).radius(5.).fill(PANEL()).border(1.5, TEAL())
                .help("Shared input. Drag the + on a cable to change its destination."));
        }
    }
    for (n, wire) in g.wires.iter().enumerate() {
        let Wire { from, to, .. } = *wire;
        let [a, _, _, b] = wire.curves[wire.curves.len() / 2];
        if s.fx_dragging {
            // Give each cable a lane-sized drop zone. At splits, keep targets
            // narrow enough that adjacent paths remain individually reachable.
            let width = if wire.curves.len() > 1 { DETOUR - 4. }
                else if a[0] == b[0] { g.bw - 8. } else { g.bw * 0.48 };
            let place = Place::Wire(from, to);
            let active = s.fx_drop == Some((owner, place));
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            let height = (b[1] - a[1] - 4.).clamp(18., 48.);
            board = board.child(row().key(format!("insert-{n}"))
                .absolute(mid[0] - width * 0.5, mid[1] - height * 0.5).size(width, height)
                .radius(6.).center().fill(if active { PANEL() } else { CYAN().alpha(0.08) })
                .border(1., CYAN().alpha(if active { 1. } else { 0.3 }))
                .child(text(if active && width >= 68. { "In series" } else { "+" }).font(SMALL).color(CYAN_TEXT()))
                .accepts_payload(move |s: &State, p: &DragPayload| accepts_block(s, owner, p))
                .on_payload_hover(move |s: &mut State, h: &rune_ui::PayloadHover, _| preview(s, owner, place, h))
                .on_payload_drop(move |s: &mut State, p: &DragPayload, _, tx: &mut Tx| drop_block(s, owner, p, place, tx)));
        } else {
            let removable = to.is_some() || matches!(from, From::Slot(k) if chain[k].out);
            board = board.child(plug(owner, n, wire, s.playing || s.is_recording(), removable, w));
            if let Some(k) = to && g.incoming[k] == 1 {
                let [x, y] = wire.curves.last().unwrap()[3];
                board = board.child(row().key(format!("receiver-{n}")).absolute(x - 7., y - 7.).size(14., 14.).center()
                    .radius(7.).hover_fill(TEAL().alpha(0.4))
                    .child(el().size(8., 8.).radius(4.).fill(PANEL()).border(1.5, TEAL()))
                    .help("Drag this input to another effect to move just this cable")
                    .draggable(chain_drag(owner, MoveCable(from, Some(k)))).drag_preview_label("Move cable")
                    .on_payload_drag_end(|s: &mut State, _, _| s.fx_drop = None));
            }
        }
    }
    col().w(pane).min_w(pane).min_h(0.0)
        .child(input)
        .child(crate::kit::scroll_bars_xy(col().key("fx-flow").w_full().grow(1.0).min_h(0.0).scroll_xy().child(board)))
        .child(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(kind: &str) -> FxSlot {
        FxSlot::builtin(Builtin::new(kind).unwrap())
    }

    #[test]
    fn the_cable_shader_compiles() {
        crate::shaders::check(include_str!("blockflow.wgsl")).unwrap();
    }

    #[test]
    fn block_and_cable_drags_are_local_to_their_source_chain_and_container() {
        let mut s = State::new();
        let track = Some(s.project.new_track().id);
        let block = chain_drag(track, BlockDrag(1))(&s).unwrap();
        let wire = chain_drag(track, WireDrag(From::Slot(1)))(&s).unwrap();
        let cable = chain_drag(track, MoveCable(From::Input, Some(1)))(&s).unwrap();
        let check = |s: &State, owner, accepted| {
            assert_eq!(accepts_block(s, owner, &block), accepted);
            assert_eq!(local::<WireDrag>(s, owner, &wire).is_some(), accepted);
            assert_eq!(local::<MoveCable>(s, owner, &cable).is_some(), accepted);
        };
        check(&s, track, true);
        check(&s, None, false);
        s.fx_inside = Some((track, vec![7]));
        check(&s, track, false);
        let insert = DragPayload::new(super::super::devices::DeviceDrag(super::super::devices::Kind::Effect("EQ")));
        assert!(accepts_block(&s, track, &insert));
    }

    #[test]
    fn closing_a_lane_recenters_the_serial_graph_without_a_detour() {
        let mut chain = vec![slot("EQ"), slot("Gate")];
        let added = flow::beside(&mut chain, 0, slot("Delay"));
        assert_eq!(layout(&chain, |_| 560., 420., false).lanes, 2);
        flow::remove(&mut chain, added);
        let g = layout(&chain, |_| 560., 420., false);
        assert_eq!((g.lanes, g.detours, g.wires.len()), (1, 0, 3));
        for wire in &g.wires {
            assert!(wire.curves.iter().flatten().all(|p| p[0] == 280.));
        }
    }

    #[test]
    fn an_explicit_dry_cable_routes_around_the_block() {
        let mut fx = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        assert!(flow::connect(&mut fx, From::Slot(0), 2));
        for tall in [true, false] {
            let g = layout(&fx, |_| 240., if tall { 512. } else { 240. }, false);
            let dry = g.wires.iter().find(|w| w.from == From::Slot(0) && w.to == Some(2)).unwrap();
            assert_eq!(dry.curves.len(), 3);
            let [a, _, _, b] = dry.curves[1];
            let [x, y] = block_xy(&g, g.at[1]);
            assert!(a[0] > x + g.bw && b[0] == a[0]);
            assert!(a[1] <= y + 0.01 && b[1] >= y + g.bh - 0.01);
            assert!(a[0] + 18.0 <= size(&g)[0]);
            assert!(size(&g)[0] <= 240.);
        }
    }

    #[test]
    fn an_effect_added_in_parallel_hears_the_same_and_rejoins() {
        let mut fx = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        put(&mut fx, slot("Delay"), Some(Place::Beside(1)));
        let at = |n: &str| fx.iter().position(|f| f.name == n).unwrap();
        let hears = |n: &str| flow::sources(&fx, at(n)).map(|(f, _)| f).collect::<Vec<_>>();
        assert_eq!(hears("Delay"), [From::Slot(at("Gate"))]);
        assert_eq!(hears("Cab").len(), 2, "both paths mix back before the cab");
        assert!(!flow::outputs(&fx)[at("Delay")]);
        let last = fx.len() - 1;
        put(&mut fx, slot("Reverb"), Some(Place::Beside(last)));
        assert_eq!(flow::outputs(&fx).iter().filter(|o| **o).count(), 2, "beside the last, both play out");
    }

    #[test]
    fn split_and_join_share_a_centerline_with_one_receiver() {
        let mut chain = vec![slot("EQ"), slot("Gate"), slot("Compressor")];
        flow::beside(&mut chain, 1, slot("Delay"));
        let g = layout(&chain, |_| 400., 480., false);
        assert_eq!(out_of(&g, From::Input)[0], 200.);
        assert_eq!(out_of(&g, From::Slot(0))[0], 200.);
        assert_eq!(g.incoming[3], 2);
        for wire in g.wires.iter().filter(|w| w.to == Some(3)) {
            assert_eq!(wire.curves.last().unwrap()[3][0], 200.);
        }
        assert_eq!(out_of(&g, From::Slot(3))[0], 200.);
        assert_eq!(into(&g, None)[0], 200.);
    }

    #[test]
    fn parallel_paths_take_lanes_of_their_own() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        flow::branch(&mut chain, From::Slot(0), slot("Delay"));
        let g = layout(&chain, |_| 500., 700., false);
        assert_eq!(size(&g), [500., 700.]);
        assert_eq!(block_xy(&g, (2, 0))[0], block_xy(&g, (1, 0))[0]);
        let taller = layout(&chain, |_| 500., 1200., false);
        assert_eq!(block_xy(&g, (2, 0)), block_xy(&taller, (2, 0)));
        assert_eq!(into(&taller, None)[1], 1200.);
        let (pane, wide, _) = panel_grid(&chain, 1800., 740., None, None, false);
        assert_eq!(size(&wide)[0], pane - 14.);
        assert_eq!(wide.bw, AUTO_LANE);
        let mut named = chain.clone();
        named[0].name = "A very long external plugin title".into();
        assert!(panel_grid(&named, 1800., 740., None, None, false).0 > pane);
        let (before, _, extra) = panel_grid(&named, 450., 200., None, Some(980.), false);
        let (after, _, _) = panel_grid(&named, 1400., 740., None, Some(980.), false);
        assert_eq!(before + extra, after);
        let (pane, small, _) = panel_grid(&chain, 650., 200., None, None, false);
        assert!(size(&small)[0] > pane);
        let delay = chain.iter().position(|s| s.name == "Delay").unwrap();
        assert_eq!((g.depth, g.lanes), (3, 2));
        assert_eq!(g.at[delay], (1, 1), "beside the amp");
        assert_eq!(cables(&chain).iter().filter(|c| c.1.is_none()).count(), 2, "both paths reach the output");
    }

    #[test]
    fn a_block_put_on_a_cable_lands_between_its_ends_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        s.fx_place = Some(Place::Wire(From::Input, Some(0)));
        s.add_fx(id, "Gate");
        let names: Vec<_> = s.chain(id).iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Gate", "Amp", "Cab"]);
        assert_eq!(s.focused_fx(id), Some(0));
        s.fx_place = Some(Place::Branch(From::Slot(0)));
        s.add_fx(id, "Delay");
        assert!(!flow::is_plain(s.chain(id)));
        s.undo();
        assert_eq!(s.chain(id).len(), 3, "each is one step");
    }

    #[test]
    fn moving_between_lanes_and_back_to_series_uses_the_visible_target() {
        let mut s = State::new();
        s.add_track();
        let owner = Some(s.project.tracks[0].id);
        for name in ["Gate", "Amp", "Cab"] { s.add_fx(owner, name); }
        s.fx_place = Some(Place::Beside(1));
        s.add_fx(owner, "Delay");
        s.show_fx(owner, 2);
        s.fx_expanded = true;
        let mut rt = crate::cursor::window(s);
        for i in 1..5 { rt.frame(i as f64 / 60.); }
        let mut time = 1.;
        let id = rt.state.chain(owner)[2].id;
        for (source, target) in [(2, 1), (1, 2)] {
            let key = format!("block-{source}");
            let (x, y) = crate::cursor::middle(&rt, &key);
            let (a, b) = crate::cursor::middle(&rt, &format!("block-{target}"));
            rt.pointer_move(x, y);
            crate::cursor::drag_with(&mut rt, key.as_str(), (a-x, b-y), Default::default(), &mut time);
            assert_eq!(rt.state.chain(owner)[target].id, id);
            assert!(rt.state.fx_drop.is_none() && !rt.state.fx_dragging);
        }
        let (x, y) = crate::cursor::middle(&rt, "block-2");
        let (a, b) = crate::cursor::middle(&rt, "block-wire-1");
        rt.pointer_move(x, y);
        // Deliberately outside the old 18-point cable button.
        crate::cursor::drag_with(&mut rt, "block-2", (a - x - 32., b-y), Default::default(), &mut time);
        assert_eq!(rt.state.chain(owner)[1].id, id);
        assert!(flow::is_plain(rt.state.chain(owner)));
        rt.state.undo();
        assert_eq!(flow::columns(rt.state.chain(owner)), [0, 1, 1, 2]);
    }

    #[test]
    fn disconnecting_the_saturation_send_keeps_its_direct_output_and_undo_restores_it() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for name in ["EQ", "Multiband", "EQ", "Transient"] { s.add_fx(owner, name); }
        s.fx_place = Some(Place::Beside(1));
        s.add_fx(owner, "Saturation");
        s.rewire(owner, "Direct output", |chain| {
            assert!(flow::to_output(chain, 2));
            None
        });
        s.show_fx(owner, 2);
        s.fx_expanded = true;
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        let original = rt.state.chain(owner).to_vec();
        let wire = cables(&original).iter().position(|w| (w.0, w.1) == (From::Slot(2), Some(3))).unwrap();
        let check = |s: &State| {
            let chain = s.chain(owner);
            assert_eq!(chain.len(), 5);
            assert_eq!(flow::sources(chain, 3).map(|v| v.0).collect::<Vec<_>>(), [From::Slot(1)]);
            assert_eq!(flow::outputs(chain), [false, false, true, false, true]);
        };
        let key = format!("block-wire-{wire}");
        let (x, y) = crate::cursor::middle(&rt, &key);
        rt.pointer_move(x, y);
        clock += 0.1;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, format!("wire-disconnect-{wire}").as_str(), Default::default(), &mut clock);
        check(&rt.state);
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.chain(owner), original);
        clock += 0.1;
        rt.frame(clock);
        let (x, y) = crate::cursor::middle(&rt, &key);
        let (a, b) = crate::cursor::middle(&rt, "blocks-out");
        rt.pointer_move(x, y);
        crate::cursor::drag_with(&mut rt, key.as_str(), (a-x, b-y), Default::default(), &mut clock);
        check(&rt.state);
    }

    #[test]
    fn dragging_an_input_pin_moves_one_connection_and_undo_restores_it() {
        let mut s = State::new();
        s.add_track();
        let owner = Some(s.project.tracks[0].id);
        for name in ["Gate", "Amp", "Cab"] { s.add_fx(owner, name); }
        s.show_fx(owner, 0);
        s.fx_expanded = true;
        let mut rt = crate::cursor::window(s);
        for i in 1..5 { rt.frame(i as f64 / 60.); }
        let (x, y) = crate::cursor::middle(&rt, "receiver-1");
        let (a, b) = crate::cursor::middle(&rt, "block-2");
        rt.pointer_move(x, y);
        crate::cursor::drag_with(&mut rt, "receiver-1", (a-x, b-y), Default::default(), &mut 1.);
        let chain = rt.state.chain(owner);
        assert_eq!(flow::sources(chain, 2).count(), 2);
        assert_eq!(flow::sources(chain, 1).count(), 0);
        assert!(rt.state.fx_drop.is_none());
        rt.state.undo();
        assert!(flow::is_plain(rt.state.chain(owner)));
    }

    #[test]
    fn dragging_onto_a_block_moves_it_in_parallel_and_ctrl_drag_copies() {
        for ctrl in [false, true] {
            let mut s = State::new();
            s.add_track();
            let owner = Some(s.project.tracks[0].id);
            s.add_fx(owner, "Amp");
            s.add_fx(owner, "Cab");
            s.show_fx(owner, 1);
            let mut rt = crate::cursor::window(s);
            let (x, y) = crate::cursor::middle(&rt, "block-1");
            let (a, b) = crate::cursor::middle(&rt, "block-0");
            rt.pointer_move(x, y);
            let mut clock = 1.;
            crate::cursor::drag_with(&mut rt, "block-1", (a-x, b-y), rune_ui::Mods { ctrl, ..Default::default() }, &mut clock);
            let fx = rt.state.chain(owner);
            assert_eq!(flow::columns(fx), if ctrl { vec![0, 0, 1] } else { vec![0, 0] });
            assert_ne!(fx[1].id, fx[0].id);
            rt.state.undo();
            assert!(flow::is_plain(rt.state.chain(owner)));
            assert_eq!(rt.state.chain(owner).len(), 2);
        }
    }

    #[test]
    fn delete_on_a_picked_block_removes_the_effect_and_leaves_the_items_alone() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.selected = Some(id);
        s.add_fx(Some(id), "Amp");
        s.add_fx(Some(id), "Cab");
        let items: usize = s.project.tracks.iter().map(|t| t.items.len()).sum();
        s.item = Some(crate::media::ItemRef { track: id, index: 0 });
        s.show_dock(crate::app::Dock::Fx);
        let mut rt = crate::cursor::window(s);
        rt.on_key = Some(crate::app::on_key);
        let (x, y) = crate::cursor::middle(&rt, "block-1");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Delete, mods: rune_ui::Mods::default() });
        rt.frame(0.2);
        let names: Vec<_> = rt.state.chain(Some(id)).iter().map(|f| f.name.clone()).collect();
        assert_eq!(names, ["Amp"], "the picked block went");
        assert_eq!(rt.state.project.tracks.iter().map(|t| t.items.len()).sum::<usize>(), items, "no item went with it");
    }

    fn right_click_cab() -> (rune_ui::Runtime<State>, TrackId) {
        let spec = rune_ui::AppSpec::new("daw", (1600.0, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open).headless_runtime((1600.0, 960.0), rune_ui::Env::new(true, 1.0));
        rt.state.add_track();
        let id = rt.state.project.tracks[0].id;
        rt.state.selected = Some(id);
        rt.state.add_fx(Some(id), "Amp");
        rt.state.add_fx(Some(id), "Cab");
        rt.state.show_dock(crate::app::Dock::Fx);
        rt.frame(0.0);
        let (x, y) = crate::cursor::middle(&rt, "block-1");
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        for k in 1..5 {
            rt.frame(k as f64 / 60.0);
        }
        (rt, id)
    }

    #[test]
    fn a_blocks_right_click_menu_follows_rpp_fx_chain_menu_and_renames_it() {
        let (mut rt, id) = right_click_cab();
        let items: Vec<String> = rt.elements().iter().filter_map(|e| e.key.as_deref()?.strip_prefix("popup-item-").map(str::to_owned)).collect();
        assert_eq!(items[..5], ["add", "fx-replace", "fx-add-container", "fx-move-to-container", "duplicate"], "the order: {items:?}");
        let at = |id: &str| items.iter().position(|i| i == id).unwrap();
        assert!(at("fx-copy") < at("fx-paste") && at("fx-paste") < at("fx-remove") && at("fx-bypass") < at("fx-offline") && at("fx-offline") < at("fx-rename"));
        let (x, y) = crate::cursor::middle(&rt, "popup-item-fx-rename");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for k in 5..9 {
            rt.frame(k as f64 / 60.0);
        }
        let a = rt.state.ask.as_mut().expect("it asks for the name");
        a.edit = rune_ui::TextEdit::new("Room");
        rt.state.confirm_ask();
        assert_eq!(rt.state.chain(Some(id))[1].name, "Room");
    }

    #[test]
    fn right_click_replace_searches_and_changes_only_the_clicked_node() {
        let (mut rt, id) = right_click_cab();
        let slot = rt.state.chain(Some(id))[1].id;
        let (x, y) = crate::cursor::middle(&rt, "popup-item-fx-replace");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for k in 5..9 {
            rt.frame(k as f64 / 60.);
        }
        rt.update(|s, _| s.fx_picker.as_mut().unwrap().query = rune_ui::TextEdit::new("Gate"));
        rt.frame(0.3);
        rt.frame(0.4);
        let mut clock = 0.5;
        crate::cursor::click_with(&mut rt, "fx-pick-0", Default::default(), &mut clock);
        let chain = rt.state.chain(Some(id));
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].name, "Amp");
        assert_eq!(chain[1].id, slot);
        assert_eq!(chain[1].name, "Gate");
    }

    #[test]
    fn levels_inside_and_past_a_container_follow_the_effects_the_engine_plays() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.selected = Some(id);
        s.add_fx(Some(id), "Gate");
        s.add_fx(Some(id), "Amp");
        s.add_fx(Some(id), "Cab");
        s.add_fx(Some(id), "Delay");
        s.change_chain(Some(id), "Wrap", crate::kit::Gesture::Step, |fx| {
            daw_core::container::wrap(fx, &[1, 2]);
        });
        assert_eq!(s.chain(Some(id)).len(), 3, "gate, the container, delay");
        let mut outs = [0.0; daw_engine::FLOW_SLOTS];
        outs[..4].copy_from_slice(&[0.1, 0.2, 0.3, 0.4]);
        let (input, levels) = s.shown_flow((0.05, outs));
        assert_eq!((input, &levels[..3]), ((0.05, 0), &[(0.1, 1), (0.3, 3), (0.4, 4)][..]), "the container reads as its last effect, the delay as itself");
        s.show_fx(Some(id), 1);
        assert_eq!(s.watch_target(), Some((Some(0), 2)));
        s.fx_command(super::super::fx_chain::FxCmd::Open);
        let (input, levels) = s.shown_flow((0.05, outs));
        assert_eq!((input, &levels[..2]), ((0.1, 1), &[(0.2, 2), (0.3, 3)][..]), "inside, the amp and cab, hearing the gate");
    }
}
