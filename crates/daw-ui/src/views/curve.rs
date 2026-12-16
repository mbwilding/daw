//! A line of points across the timeline, edited in place: the tempo track, and automation.
//! Click to add a point, drag to move one, double click to remove it, right click for the
//! shape of the stretch after it. A bezier stretch has a handle in its middle to bend it.

use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::{AutoItem, Edit, Owner, Point, Shape as Ease, Tempo, TrackId};
use rune_ui::{Color, Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, canvas, el, row, text};
use std::borrow::Cow;

/// Which line a lane edits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaneId {
    Tempo,
    /// A track's automation lane, or the master's with `None`, by its place among its lanes.
    Auto(Owner, usize),
    /// One of an item's playing take's envelopes.
    Take(TrackId, daw_core::ItemId, daw_core::TakeEnv),
    /// An automation item's pattern: the track or the master, its lane and the item, by place.
    AutoItem(Owner, usize, usize),
}

/// An automation item being moved, or resized from its end.
#[derive(Clone, Copy, Debug)]
pub struct ItemGrab {
    lane: LaneId,
    resize: bool,
    position: f64,
    length: f64,
}

/// What a lane's points measure along the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    Qn,
    Secs,
}

/// How a lane shows its values.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub min: f64,
    pub max: f64,
    pub axis: Axis,
    /// The first point stays at the start and can't be removed.
    pub fixed_first: bool,
    pub color: Color,
    /// Only off or on, as 0 or 1, jumping between them.
    pub toggle: bool,
    /// The value with no points, drawn faintly.
    pub rest: Option<f64>,
}

/// The points picked on one lane, while the item and track picked when they were stay so.
#[derive(Clone, Debug)]
pub struct Picked {
    lane: LaneId,
    points: Vec<usize>,
    item: Option<crate::media::ItemRef>,
    track: Option<TrackId>,
    /// A box being dragged out to pick points, in the lane's points, and whether it toggles
    /// the points in it rather than adding them.
    marquee: Option<([f32; 4], bool)>,
}

#[derive(Clone, Debug)]
pub struct CurveDrag {
    lane: LaneId,
    index: usize,
    /// Every point moving with the one grabbed.
    group: Vec<usize>,
    tension: bool,
    base: Vec<Point>,
    added: bool,
    moved: bool,
    /// The scale as the drag began, kept so the lane doesn't rescale under the pointer.
    spec: Spec,
    /// What the drag does, from the mouse modifiers: a point's, a segment's or the lane's.
    act: crate::mouse::Act,
    /// The points drawn so far, for a freehand drag.
    drawn: Vec<Point>,
}

impl CurveDrag {
    fn new(lane: LaneId, index: usize, group: Vec<usize>, base: Vec<Point>, spec: Spec, act: crate::mouse::Act) -> CurveDrag {
        CurveDrag { lane, index, group, tension: false, base, added: false, moved: false, spec, act, drawn: Vec::new() }
    }
}

const PAD: f32 = 7.0;
const HIT: f32 = 8.0;
const SIGNATURES: [(u32, u32); 9] = [(2, 4), (3, 4), (4, 4), (5, 4), (7, 4), (6, 8), (7, 8), (9, 8), (12, 8)];

impl State {
    fn picked(&self) -> Option<&Picked> {
        self.points.as_ref().filter(|p| p.item == self.item && p.track == self.selected)
    }

    /// The lane points are picked on, and which.
    pub fn picked_lane(&self) -> Option<(LaneId, &[usize])> {
        self.picked().map(|p| (p.lane, &p.points[..]))
    }

    /// The points picked on `lane`.
    pub fn picked_points(&self, lane: LaneId) -> &[usize] {
        self.picked().filter(|p| p.lane == lane).map_or(&[], |p| &p.points)
    }

    pub fn pick_points(&mut self, lane: LaneId, points: Vec<usize>) {
        self.points = Some(Picked { lane, points, item: self.item, track: self.selected, marquee: None });
    }

    /// An empty selection after a cut still targets the same envelope for paste.
    pub fn automation_focus(&self) -> Option<LaneId> {
        let lane = self.picked()?.lane;
        self.envelope_bounds(lane).map(|_| lane)
    }

    fn envelope_bounds(&self, lane: LaneId) -> Option<(f64, f64)> {
        match lane {
            LaneId::Tempo => None,
            LaneId::Auto(id, i) => self.project.lanes(id)?.get(i).map(|_| (0.0, f64::INFINITY)),
            LaneId::AutoItem(id, i, k) => {
                let item = self.auto_item(id, i, k)?;
                Some((item.position, item.position + item.span))
            }
            LaneId::Take(id, item, kind) => {
                let it = self.project.track(id)?.items.iter().find(|it| it.id == item)?;
                it.envelope(kind)?;
                Some((it.position, it.end()))
            }
        }
    }

    pub fn copy_points(&mut self, cut: bool) {
        let Some(lane) = self.automation_focus() else { return };
        let base = self.lane_points(lane);
        let mut points: Vec<_> = self.picked_points(lane).iter().filter_map(|&i| base.get(i).copied()).collect();
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        let Some(start) = points.first().map(|p| p.at) else { return };
        for p in &mut points { p.at -= start; }
        self.clipboard.publish(crate::clipboard::AUTOMATION, &points, &mut self.notice);
        self.clipboard.automation = points;
        if cut {
            self.delete_points();
            self.pick_points(lane, Vec::new());
        }
    }

    pub fn can_paste_points(&self) -> bool {
        !self.clipboard.automation.is_empty() || self.clipboard.has(crate::clipboard::AUTOMATION)
    }

    pub fn paste_points(&mut self, lane: LaneId, at: f64) {
        let Some((from, to)) = self.envelope_bounds(lane) else { return };
        let mut pasted: Vec<Point> = match self.clipboard.read(crate::clipboard::AUTOMATION) {
            Ok(Some(points)) => points,
            Ok(None) => self.clipboard.automation.clone(),
            Err(e) => { self.notice = Some(format!("Couldn't paste automation: {e}")); return }
        };
        let spec = self.lane_spec(lane);
        for p in &mut pasted {
            p.at += at;
            if !p.at.is_finite() || !p.value.is_finite() || !p.tension.is_finite() || !(from..=to).contains(&p.at) {
                self.notice = Some("The automation points don't fit in this envelope".into());
                return;
            }
            p.value = p.value.clamp(spec.min, spec.max);
            if spec.toggle {
                p.value = p.value.round();
                p.shape = Ease::Square;
            }
        }
        pasted.sort_by(|a, b| a.at.total_cmp(&b.at));
        let Some((a, b)) = pasted.first().zip(pasted.last()) else { return };
        // Replace just the pasted span, including points coincident with its ends.
        let mut pts = self.lane_points(lane).into_owned();
        let first = pts.partition_point(|p| p.at < a.at - 1e-9);
        let end = pts.partition_point(|p| p.at <= b.at + 1e-9);
        let picked = (first..first + pasted.len()).collect();
        pts.splice(first..end, pasted);
        self.lane_set(lane, pts, Gesture::Step);
        self.pick_points(lane, picked);
    }

    /// Remove the picked points, all but a first one that has to stay. Returns whether any were.
    pub fn delete_points(&mut self) -> bool {
        let Some(p) = self.picked().filter(|p| !p.points.is_empty()) else { return false };
        let (lane, gone) = (p.lane, p.points.clone());
        let fixed = self.lane_spec(lane).fixed_first;
        let pts: Vec<Point> = self.lane_points(lane).iter().enumerate().filter(|&(i, _)| !gone.contains(&i) || (fixed && i == 0)).map(|(_, p)| *p).collect();
        self.points = None;
        self.lane_set(lane, pts, Gesture::Step);
        true
    }

    pub fn auto_item(&self, id: impl Into<Owner>, lane: usize, k: usize) -> Option<&AutoItem> {
        self.project.lanes(id.into())?.get(lane)?.items.get(k)
    }

    /// Change automation item `k` on lane `i` of a track or the master with `f`, and every item
    /// pooled with it when `pooled`.
    fn auto_items_edit(&self, id: Owner, i: usize, k: usize, pooled: bool, f: impl Fn(&mut AutoItem)) -> Edit {
        let pool = self.auto_item(id, i, k).and_then(|it| it.pool).filter(|_| pooled);
        let mut edits = Vec::new();
        for (owner, lanes) in self.project.all_lanes() {
            let mine = owner == id;
            if !mine && (pool.is_none() || !lanes.iter().any(|l| l.items.iter().any(|it| it.pool == pool))) {
                continue;
            }
            let mut lanes = lanes.to_vec();
            let mut changed = false;
            for (li, l) in lanes.iter_mut().enumerate() {
                for (ki, it) in l.items.iter_mut().enumerate() {
                    if (mine && li == i && ki == k) || (pool.is_some() && it.pool == pool) {
                        f(it);
                        changed = true;
                    }
                }
            }
            if changed {
                edits.push(Edit::lanes(owner, lanes));
            }
        }
        Edit::Batch(edits)
    }

    pub fn lane_points(&self, lane: LaneId) -> Cow<'_, [Point]> {
        match lane {
            LaneId::Tempo => Cow::Owned(self.project.tempo.points().collect()),
            LaneId::Auto(id, i) => self.project.lanes(id).and_then(|l| l.get(i)).map_or(Cow::Borrowed(&[][..]), |l| Cow::Borrowed(&l.curve.points[..])),
            LaneId::Take(id, item, kind) => Cow::Owned(self.project.track(id).and_then(|t| t.items.iter().find(|i| i.id == item)).and_then(|i| i.envelope(kind)).map(|c| c.points).unwrap_or_default()),
            LaneId::AutoItem(id, i, k) => Cow::Owned(self.auto_item(id, i, k).map(|it| it.pattern.points.iter().map(|p| Point { at: it.position + p.at, ..*p }).collect()).unwrap_or_default()),
        }
    }

    pub fn lane_spec(&self, lane: LaneId) -> Spec {
        if let Some(c) = self.curve_drag.as_ref().filter(|c| c.lane == lane) {
            return c.spec;
        }
        match lane {
            LaneId::Tempo => {
                let (lo, hi) = self.project.tempo.points().fold((60.0, 180.0), |(lo, hi): (f64, f64), p| (lo.min(p.value), hi.max(p.value)));
                Spec { min: (lo / 20.0).floor() * 20.0, max: (hi / 20.0).ceil() * 20.0, axis: Axis::Qn, fixed_first: true, color: VIOLET(), toggle: false, rest: None }
            }
            LaneId::Auto(id, i) | LaneId::AutoItem(id, i, _) => self.auto_spec(id, i),
            LaneId::Take(id, item, kind) => {
                let t = self.project.track(id);
                let color = t.and_then(|t| t.items.iter().find(|i| i.id == item).map(|i| track_rgb(i.shown_color(t.color)))).unwrap_or(VIOLET());
                let (min, max, rest) = kind.range();
                Spec { min, max, axis: Axis::Secs, fixed_first: false, color, toggle: kind == daw_core::TakeEnv::Mute, rest: Some(rest) }
            }
        }
    }

    fn lane_edit(&self, lane: LaneId, points: Vec<Point>) -> (&'static str, Edit) {
        match lane {
            LaneId::Tempo => {
                let mut t = self.project.tempo.clone();
                t.set_points(points);
                ("Edit tempo", self.tempo_edit(t, self.tempo_before()))
            }
            LaneId::Auto(id, i) => {
                let mut lanes = self.project.lanes(id).map(<[_]>::to_vec).unwrap_or_default();
                if let Some(l) = lanes.get_mut(i) {
                    l.curve.points = points;
                }
                ("Edit automation", Edit::lanes(id, lanes))
            }
            LaneId::Take(id, item, kind) => {
                let found = self.project.track(id).and_then(|t| t.items.iter().position(|i| i.id == item).map(|k| (k, t.items[k].clone())));
                let Some((index, mut it)) = found else { return ("Edit take envelope", Edit::Batch(Vec::new())) };
                let (a, b) = (it.position, it.end());
                let points = points.into_iter().map(|p| Point { at: p.at.clamp(a, b), ..p }).collect();
                it.set_envelope(kind, Some(&daw_core::Curve::new(points)));
                ("Edit take envelope", Edit::SetItem { track: id, index, item: Box::new(it) })
            }
            LaneId::AutoItem(id, i, k) => {
                let Some(pos) = self.auto_item(id, i, k).map(|it| it.position) else { return ("Edit automation item", Edit::Batch(Vec::new())) };
                let pattern = daw_core::Curve::new(points.into_iter().map(|p| Point { at: (p.at - pos).max(0.0), ..p }).collect());
                ("Edit automation item", self.auto_items_edit(id, i, k, true, |it| it.pattern = pattern.clone()))
            }
        }
    }

    pub(crate) fn lane_set(&mut self, lane: LaneId, points: Vec<Point>, g: Gesture) {
        let (label, edit) = self.lane_edit(lane, points);
        self.gesture(label, edit, g);
    }

    /// Set the time signature from `at` quarter notes on, the first bar's at 0, or take away the
    /// change there with `None`. Part way through a bar it cuts that bar short.
    pub fn set_signature(&mut self, at: f64, sig: Option<(u32, u32)>) {
        let mut t = self.project.tempo.clone();
        t.set_signature(at, sig);
        let edit = self.tempo_edit(t, &self.project.tempo);
        self.edit("Time signature", edit);
    }
}

fn bar_of(t: &Tempo, axis: Axis, at: f64) -> f64 {
    match axis {
        Axis::Qn => t.bar_at_qn(at),
        Axis::Secs => t.to_bars(at),
    }
}

/// The position for a bar, off the grid.
fn at_free(s: &State, axis: Axis, bar: f64) -> f64 {
    let t = &s.project.tempo;
    let qn = t.qn_at_bar(bar).max(0.0);
    match axis {
        Axis::Qn => qn,
        Axis::Secs => t.secs_at(qn),
    }
}

/// The position for a bar, on the grid when snapping is on.
fn at_of(s: &State, axis: Axis, bar: f64) -> f64 {
    let t = &s.project.tempo;
    let mut qn = t.qn_at_bar(bar).max(0.0);
    if s.snap {
        let step = super::arrange::step_of(&s.project, s.grid, s.lives.lane_width.get(), s.bars, s.view);
        qn = t.snap_qn(qn, step).max(0.0);
    }
    match axis {
        Axis::Qn => qn,
        Axis::Secs => t.secs_at(qn),
    }
}

/// How a lane maps positions and values to points: `w` is the width the view's bars span, and
/// `shown` the part drawn, starting `x0` in.
struct Frame {
    w: f32,
    h: f32,
    view: f64,
    bars: f64,
    spec: Spec,
    x0: f32,
    shown: f32,
}

impl Frame {
    fn new(s: &State, spec: Spec, w: f32, h: f32) -> Frame {
        Frame { w, h, view: s.view, bars: s.bars.max(0.01) as f64, spec, x0: 0.0, shown: w }
    }

    fn x(&self, t: &Tempo, at: f64) -> f32 {
        ((bar_of(t, self.spec.axis, at) - self.view) / self.bars) as f32 * self.w - self.x0
    }

    fn bar(&self, x: f32) -> f64 {
        self.view + ((x + self.x0) / self.w.max(1.0)) as f64 * self.bars
    }

    fn y(&self, v: f64) -> f32 {
        let n = ((v - self.spec.min) / (self.spec.max - self.spec.min).max(1e-9)).clamp(0.0, 1.0) as f32;
        PAD + (1.0 - n) * (self.h - 2.0 * PAD).max(1.0)
    }

    fn value(&self, y: f32) -> f64 {
        let n = (1.0 - (y - PAD) / (self.h - 2.0 * PAD).max(1.0)).clamp(0.0, 1.0) as f64;
        self.spec.min + n * (self.spec.max - self.spec.min)
    }

    /// Where the handle that bends stretch `i` sits.
    fn handle(&self, t: &Tempo, pts: &[Point], i: usize) -> Option<[f32; 2]> {
        let (a, b) = (pts.get(i)?, pts.get(i + 1)?);
        (a.shape.base() == Ease::Bezier).then(|| {
            let at = (a.at + b.at) / 2.0;
            [self.x(t, at), self.y(Point::interpolate(pts, i, 0.5))]
        })
    }

    fn hit(&self, t: &Tempo, pts: &[Point], x: f32, y: f32) -> Option<usize> {
        pts.iter()
            .enumerate()
            .map(|(i, p)| (i, (self.x(t, p.at) - x).hypot(self.y(p.value) - y)))
            .filter(|&(_, d)| d <= HIT)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

/// The frame for `lane` drawn `w` wide: an automation item's starts at the item.
fn frame(s: &State, lane: LaneId, spec: Spec, w: f32, h: f32) -> Frame {
    let mut f = Frame::new(s, spec, w, h);
    if let LaneId::AutoItem(id, i, k) = lane
        && let Some(it) = s.auto_item(id, i, k)
    {
        f.w = s.lives.lane_width.get().max(1.0);
        f.x0 = f.x(&s.project.tempo, it.position);
    }
    f
}

/// The stretch a position falls in: the index of the point before it.
fn stretch(pts: &[Point], at: f64) -> Option<usize> {
    pts.partition_point(|p| p.at <= at).checked_sub(1)
}

/// The line through `pts`, with handles on the first `dots` of them.
fn draw(s: &State, f: &Frame, pts: &[Point], dots: usize, picked: &[usize]) -> Shape {
    let t = &s.project.tempo;
    let c = f.spec.color;
    let mut line: Vec<[f32; 2]> = Vec::new();
    if let Some(first) = pts.first() {
        line.push([0.0_f32.min(f.x(t, first.at)), f.y(first.value)]);
    }
    for (i, a) in pts.iter().enumerate() {
        let (xa, ya) = (f.x(t, a.at), f.y(a.value));
        line.push([xa, ya]);
        let Some(b) = pts.get(i + 1) else { continue };
        let xb = f.x(t, b.at);
        if xb < 0.0 || xa > f.shown {
            continue;
        }
        match a.shape {
            Ease::Square => line.push([xb, ya]),
            _ => {
                let n = ((xb - xa).abs() / 3.0).clamp(1.0, 64.0) as usize;
                for k in 1..n {
                    let u = k as f64 / n as f64;
                    let at = a.at + (b.at - a.at) * u;
                    line.push([f.x(t, at), f.y(Point::interpolate(pts, i, u))]);
                }
            }
        }
    }
    if let Some(last) = pts.last() {
        line.push([f.shown.max(f.x(t, last.at)), f.y(last.value)]);
    }
    let mut sh = Shape::new();
    if let (true, Some(v)) = (pts.is_empty(), f.spec.rest) {
        let y = f.y(v).round() + 0.5;
        sh = sh.line([0.0, y], [f.shown, y], 1.0, rune_ui::LineCap::Butt, c.alpha(0.35));
    }
    if line.len() > 1 {
        let mut area = line.clone();
        area.push([line[line.len() - 1][0], f.h]);
        area.push([line[0][0], f.h]);
        sh = sh.fill(area, c.alpha(0.1)).stroke(line, 1.5, c.alpha(0.9));
    }
    for (i, p) in pts.iter().enumerate().take(dots) {
        let at = [f.x(t, p.at), f.y(p.value)];
        if at[0] < -HIT || at[0] > f.shown + HIT {
            continue;
        }
        sh = point_dot(sh, at, c, picked.contains(&i));
        if let Some(h) = f.handle(t, pts, i) {
            sh = sh.fill(circle(h, 4.0), c.alpha(0.9)).fill(circle(h, 2.5), BG());
        }
    }
    sh.view_box(f.shown, f.h)
}

/// A key that changes whenever a frame would place anything differently.
fn frame_key(f: &Frame) -> [u64; 12] {
    let Spec { min, max, axis, fixed_first: _, color, toggle, rest } = f.spec;
    let bits = |v: f32| v.to_bits() as u64;
    [bits(f.w), bits(f.h), f.view.to_bits(), f.bars.to_bits(), bits(f.x0), bits(f.shown), min.to_bits(), max.to_bits(), (axis == Axis::Qn) as u64 | (toggle as u64) << 1, rest.map_or(u64::MAX, f64::to_bits), bits(color.r) << 32 | bits(color.g), bits(color.b) << 32 | bits(color.a)]
}

fn points_key(pts: &[Point]) -> u64 {
    pts.iter().fold(pts.len() as u64, |h, p| h.rotate_left(7) ^ p.at.to_bits() ^ p.value.to_bits().rotate_left(17) ^ p.tension.to_bits().rotate_left(31) ^ p.shape as u64)
}

pub(super) fn point_dot(sh: Shape, at: [f32; 2], c: rune_ui::Color, picked: bool) -> Shape {
    scaled_point_dot(sh, at, c, picked, 1.)
}

pub(super) fn scaled_point_dot(sh: Shape, at: [f32; 2], c: rune_ui::Color, picked: bool, scale: f32) -> Shape {
    if picked {
        sh.fill(circle(at, 7.5 * scale), c.alpha(0.35)).fill(circle(at, 6.0 * scale), TEXT()).fill(circle(at, 4.5 * scale), c)
    } else {
        sh.fill(circle(at, 5.5 * scale), BG().alpha(0.9)).fill(circle(at, 4.0 * scale), c)
    }
}

fn circle([x, y]: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    (0..16).map(|k| k as f32 / 16.0 * std::f32::consts::TAU).map(|a| [x + r * a.cos(), y + r * a.sin()]).collect()
}

/// Whether `x`, `y` in a lane `w` by `h` is on one of its points, their curve handles or a
/// segment, where the envelope's own modifiers win over a razor drag.
fn on_curve(s: &State, lane: LaneId, x: f32, y: f32, w: f32, h: f32) -> bool {
    let spec = s.lane_spec(lane);
    let f = frame(s, lane, spec, w, h);
    let (pts, t) = (s.lane_points(lane), &s.project.tempo);
    if f.hit(t, &pts, x, y).is_some() || (0..pts.len()).any(|i| f.handle(t, &pts, i).is_some_and(|[hx, hy]| (hx - x).hypot(hy - y) <= HIT)) {
        return true;
    }
    let free = at_free(s, spec.axis, f.bar(x));
    stretch(&pts, free).is_some_and(|i| i + 1 < pts.len() && daw_core::curve::value_at(&pts, free).is_some_and(|v| (f.y(v) - y).abs() <= HIT))
}

fn drag(s: &mut State, lane: LaneId, d: &mut Drag, tx: &mut Tx) {
    use crate::mouse::{Act, act_for};
    let spec = s.lane_spec(lane);
    let f = frame(s, lane, spec, d.w, d.h);
    let gap = match spec.axis {
        Axis::Qn => 1.0 / 64.0,
        Axis::Secs => 0.001,
    };
    match d.phase {
        Phase::Down => {
            let base = s.lane_points(lane).into_owned();
            let t = &s.project.tempo;
            let mods = tx.mods();
            let double = crate::kit::double(d.clicks);
            let handle = (0..base.len()).find(|&i| f.handle(t, &base, i).is_some_and(|[x, y]| (x - d.x).hypot(y - d.y) <= HIT));
            if let (Some(index), false) = (handle, double) {
                s.curve_drag = Some(CurveDrag { tension: true, ..CurveDrag::new(lane, index, vec![index], base.clone(), spec, Act::Curve) });
                s.lane_set(lane, base, Gesture::Begin);
                return;
            }
            let fixed = |i: usize| spec.fixed_first && i == 0;
            if let Some(index) = f.hit(t, &base, d.x, d.y) {
                let act = act_for(&s.settings, if double { "env-point-double" } else { "env-point" }, mods);
                match act {
                    Act::Reset if double && lane == LaneId::Tempo && index > 0 => s.edit_mark(super::marks::Mark::Tempo(index), Some(tx)),
                    Act::Reset => {
                        let mut pts = base;
                        pts[index].value = spec.rest.unwrap_or(pts[index].value);
                        s.lane_set(lane, pts, Gesture::Step);
                    }
                    Act::Delete if !fixed(index) => {
                        let mut pts = base;
                        pts.remove(index);
                        s.points = None;
                        s.lane_set(lane, pts, Gesture::Step);
                    }
                    Act::PointEditor if double => s.open_point_editor(lane, index),
                    _ if double => {}
                    Act::CopyFree => {
                        let mut pts = base;
                        let copy = pts[index];
                        pts.insert(index + 1, copy);
                        s.pick_points(lane, vec![index + 1]);
                        s.curve_drag = Some(CurveDrag { added: true, ..CurveDrag::new(lane, index + 1, vec![index + 1], pts.clone(), spec, act) });
                        s.lane_set(lane, pts, Gesture::Begin);
                    }
                    Act::Delete => {}
                    _ => {
                        let mut picked = s.picked_points(lane).to_vec();
                        let go = if matches!(act, Act::Move | Act::MoveFree | Act::Freehand) {
                            crate::kit::pick(&mut picked, index, mods, |a, b| (a.min(b)..=a.max(b)).collect())
                        } else {
                            if !picked.contains(&index) {
                                picked = vec![index];
                            }
                            true
                        };
                        s.pick_points(lane, picked.clone());
                        if go {
                            s.curve_drag = Some(CurveDrag::new(lane, index, picked, base.clone(), spec, act));
                            s.lane_set(lane, base, Gesture::Begin);
                        }
                    }
                }
                return;
            }
            let at = at_of(s, spec.axis, f.bar(d.x));
            let free = at_free(s, spec.axis, f.bar(d.x));
            let seg = stretch(&base, free).filter(|&i| i + 1 < base.len() && daw_core::curve::value_at(&base, free).is_some_and(|v| (f.y(v) - d.y).abs() <= HIT));
            let act = match (seg, double) {
                (Some(_), true) => act_for(&s.settings, "env-segment-double", mods),
                (Some(_), false) => act_for(&s.settings, "env-segment", mods),
                (None, true) => Act::Insert,
                (None, false) => act_for(&s.settings, "env-lane", mods),
            };
            match act {
                Act::ResetCurve => {
                    if let Some(i) = seg {
                        let mut pts = base;
                        pts[i].tension = 0.0;
                        s.lane_set(lane, pts, Gesture::Step);
                    }
                }
                Act::Marquee | Act::MarqueeAdd => {
                    let kept = if act == Act::MarqueeAdd { s.picked_points(lane).to_vec() } else { Vec::new() };
                    s.pick_points(lane, kept);
                    if let Some(p) = s.points.as_mut() {
                        p.marquee = Some(([d.x, d.y, d.x, d.y], false));
                    }
                }
                Act::MoveSegmentKeepEdges if lane != LaneId::Tempo => {
                    let Some(i) = seg else { return };
                    let mut pts = base;
                    let (a, b) = (pts[i], pts[i + 1]);
                    pts.insert(i + 2, b);
                    pts.insert(i, a);
                    s.pick_points(lane, vec![i + 1, i + 2]);
                    s.curve_drag = Some(CurveDrag::new(lane, i + 1, vec![i + 1, i + 2], pts.clone(), spec, act));
                    s.lane_set(lane, pts, Gesture::Begin);
                }
                Act::MoveSegment | Act::MoveSegmentKeepEdges | Act::MoveSegmentFine | Act::Curve => {
                    let Some(i) = seg else { return };
                    s.pick_points(lane, vec![i, i + 1]);
                    s.curve_drag = Some(CurveDrag::new(lane, i, vec![i, i + 1], base.clone(), spec, act));
                    s.lane_set(lane, base, Gesture::Begin);
                }
                Act::Freehand => {
                    let value = f.value(d.y);
                    let mut cd = CurveDrag { added: true, ..CurveDrag::new(lane, 0, Vec::new(), base.clone(), spec, act) };
                    cd.drawn.push(Point { at: free, value: if spec.toggle { value.round() } else { value }, shape: Ease::Linear, tension: 0.0 });
                    s.curve_drag = Some(cd);
                    s.lane_set(lane, base, Gesture::Begin);
                }
                Act::Insert if !(spec.fixed_first && at <= 0.0) => {
                    let shape = stretch(&base, at).and_then(|i| base.get(i)).map_or(Ease::Linear, |p| p.shape);
                    let mut pts = base.clone();
                    let index = pts.partition_point(|p| p.at <= at);
                    let (value, shape) = if spec.toggle { (f.value(d.y).round(), Ease::Square) } else { (f.value(d.y), shape) };
                    pts.insert(index, Point { at, value, shape, tension: 0.0 });
                    s.pick_points(lane, vec![index]);
                    s.curve_drag = Some(CurveDrag { added: true, ..CurveDrag::new(lane, index, vec![index], pts.clone(), spec, Act::Move) });
                    s.lane_set(lane, pts, if double { Gesture::Step } else { Gesture::Begin });
                    if double {
                        s.curve_drag = None;
                    }
                }
                _ => {}
            }
        }
        Phase::Move => {
            if let Some((m, _)) = s.points.as_mut().filter(|p| p.lane == lane).and_then(|p| p.marquee.as_mut()) {
                m[2] = d.x;
                m[3] = d.y;
                return;
            }
            let Some(cd) = s.curve_drag.as_mut().filter(|c| c.lane == lane) else { return };
            cd.moved |= d.dx.abs() > 2.0 || d.dy.abs() > 2.0;
            if !cd.moved {
                return;
            }
            let t = s.project.tempo.clone();
            let toggle = |v: f64| if spec.toggle { v.round() } else { v };
            if cd.act == Act::Freehand {
                let free = at_free(s, spec.axis, f.bar(d.x)).max(0.0);
                let value = toggle(f.value(d.y));
                let cd = s.curve_drag.as_mut().expect("held");
                if cd.drawn.last().is_none_or(|p| (p.at - free).abs() >= gap) {
                    cd.drawn.push(Point { at: free, value, shape: Ease::Linear, tension: 0.0 });
                }
                let (lo, hi) = cd.drawn.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.at), hi.max(p.at)));
                let mut drawn = cd.drawn.clone();
                drawn.sort_by(|a, b| a.at.total_cmp(&b.at));
                drawn.dedup_by(|a, b| (a.at - b.at).abs() < gap);
                let mut pts: Vec<Point> = cd.base.iter().enumerate().filter(|&(i, p)| (spec.fixed_first && i == 0) || p.at < lo - gap || p.at > hi + gap).map(|(_, p)| *p).collect();
                if spec.fixed_first && drawn.first().is_some_and(|p| p.at <= gap) {
                    drawn.remove(0);
                }
                for p in drawn {
                    let k = pts.partition_point(|q| q.at <= p.at);
                    pts.insert(k, p);
                }
                s.lane_set(lane, pts, Gesture::Update);
                return;
            }
            let (index, tension, mut pts, group, act) = (cd.index, cd.tension, cd.base.clone(), cd.group.clone(), cd.act);
            let (mut dx, mut dy) = (d.dx, d.dy);
            match act {
                Act::OneAxis if dx.abs() > dy.abs() => dy = 0.0,
                Act::OneAxis => dx = 0.0,
                Act::Fine | Act::MoveSegmentFine => (dx, dy) = (0.0, dy * 0.1),
                Act::MoveSegment | Act::MoveSegmentKeepEdges => dx = 0.0,
                _ => {}
            }
            let at_x = |s: &State, x: f32| if act.free() || act == Act::CopyFree { at_free(s, spec.axis, f.bar(x)) } else { at_of(s, spec.axis, f.bar(x)) };
            if act == Act::Curve && !tension {
                let (a, b) = (pts[index], pts[index + 1]);
                let sign = if b.value >= a.value { 1.0 } else { -1.0 };
                pts[index].shape = a.shape.reshape(Ease::Bezier);
                pts[index].tension = (a.tension + sign * d.dy as f64 / 60.0).clamp(-1.0, 1.0);
                s.lane_set(lane, pts, Gesture::Update);
                return;
            }
            if !tension && group.len() > 1 {
                let held = |i: usize| group.contains(&i) && !(spec.fixed_first && i == 0);
                let lead = pts[index];
                let want = if dx == 0.0 { 0.0 } else { at_x(s, f.x(&t, lead.at) + dx) - lead.at };
                let (mut lo, mut hi) = (f64::MIN, f64::MAX);
                for i in (0..pts.len()).filter(|&i| held(i)) {
                    lo = lo.max(-pts[i].at);
                    if let Some(j) = (0..i).rev().find(|&j| !held(j)) {
                        lo = lo.max(pts[j].at + gap - pts[i].at);
                    }
                    if let Some(j) = (i + 1..pts.len()).find(|&j| !held(j)) {
                        hi = hi.min(pts[j].at - gap - pts[i].at);
                    }
                }
                let by = if want != 0.0 && group.iter().any(|&i| held(i)) { want.clamp(lo, hi.max(lo)) } else { 0.0 };
                for &i in &group {
                    let p = pts[i];
                    pts[i] = Point { at: if held(i) { p.at + by } else { p.at }, value: toggle(f.value(f.y(p.value) + dy)), ..p };
                }
                s.lane_set(lane, pts, Gesture::Update);
                return;
            }
            if tension {
                let (a, b) = (pts[index], pts[index + 1]);
                let sign = if b.value >= a.value { 1.0 } else { -1.0 };
                pts[index].tension = (a.tension + sign * d.dy as f64 / 60.0).clamp(-1.0, 1.0);
            } else {
                let p = pts[index];
                let lo = if index == 0 { 0.0 } else { pts[index - 1].at + gap };
                let hi = pts.get(index + 1).map_or(f64::MAX, |n| n.at - gap);
                let at = if (spec.fixed_first && index == 0) || dx == 0.0 { p.at } else { at_x(s, f.x(&t, p.at) + dx).clamp(lo, hi.max(lo)) };
                pts[index] = Point { at, value: toggle(f.value(f.y(p.value) + dy)), ..p };
            }
            s.lane_set(lane, pts, Gesture::Update);
        }
        Phase::Up => {
            if let Some(([x0, y0, x1, y1], toggle)) = s.points.as_mut().filter(|p| p.lane == lane).and_then(|p| p.marquee.take()) {
                let pts = s.lane_points(lane);
                let t = &s.project.tempo;
                let (xa, xb, ya, yb) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
                let boxed: Vec<usize> = pts.iter().enumerate().filter(|(_, p)| (xa..=xb).contains(&f.x(t, p.at)) && (ya..=yb).contains(&f.y(p.value))).map(|(i, _)| i).collect();
                if let Some(p) = s.points.as_mut() {
                    for i in boxed {
                        match p.points.iter().position(|&j| j == i) {
                            Some(k) if toggle => {
                                p.points.remove(k);
                            }
                            Some(_) => {}
                            None => p.points.push(i),
                        }
                    }
                }
                return;
            }
            let Some(cd) = s.curve_drag.take() else { return };
            let pts = s.lane_points(lane).into_owned();
            let keep = cd.moved || (cd.added && cd.act != Act::Freehand && cd.act != Act::CopyFree);
            s.lane_set(lane, pts, if keep { Gesture::Commit } else { Gesture::Cancel });
        }
    }
}

/// With a right or middle drag on an envelope lane,
/// marquees pick the lane's points in a box (Shift adds, a toggle flips them), a razor area is
/// drawn on the lane alone, and the rest (time selection, marquee zoom, hand scroll, jog and
/// scrub) does what it does over the track. A right click without moving still opens the menu.
fn button_drag(s: &mut State, lane: LaneId, d: &mut Drag, tx: &mut Tx) {
    use super::arrange::ButtonDrag;
    use crate::mouse::Act;
    let track = match lane {
        LaneId::Auto(Some(id), _) => Some(id),
        _ => s.selected,
    };
    let rows = crate::views::shown(&s.project);
    let x0 = d.x - d.dx;
    let marquee = |act: Act| matches!(act, Act::MarqueeItems | Act::MarqueeItemsAdd | Act::MarqueeToggle | Act::MarqueeTime | Act::MarqueeTimeFree);
    match (d.phase, s.button_drag) {
        (Phase::Down, _) => {
            let middle = tx.button() == rune_ui::PointerButton::Middle;
            let act = crate::mouse::act_for(&s.settings, if middle { "arrange-middle" } else { "arrange-right" }, tx.mods());
            s.button_drag = Some(ButtonDrag::Pressed { act, view: s.view, bars: s.bars, rows_y: s.lives.rows_y.get(), middle });
        }
        (Phase::Move, Some(ButtonDrag::Pressed { act, middle: false, .. })) if (d.dx.abs() > 3.0 || d.dy.abs() > 3.0) && (marquee(act) || matches!(act, Act::Razor | Act::RazorAdd)) => {
            s.button_drag = None;
            if marquee(act) {
                let kept = if matches!(act, Act::MarqueeItemsAdd | Act::MarqueeToggle) { s.picked_points(lane).to_vec() } else { Vec::new() };
                s.pick_points(lane, kept);
                if let Some(p) = s.points.as_mut() {
                    p.marquee = Some(([x0, d.y - d.dy, d.x, d.y], act == Act::MarqueeToggle));
                }
            } else if let LaneId::Auto(Some(id), i) = lane
                && let Some(target) = s.project.track(id).and_then(|t| t.automation.get(i)).map(|l| l.target)
            {
                let at = super::arrange::secs_at(s, x0);
                s.razor_envelope_start(id, target, at, act == Act::RazorAdd);
                s.razor_envelope_to(super::arrange::secs_at(s, d.x));
            }
        }
        _ if s.points.as_ref().is_some_and(|p| p.lane == lane && p.marquee.is_some()) => drag(s, lane, d, tx),
        _ if matches!(s.razor_drag, Some(crate::razor::RazorDrag::Envelope { .. })) => {
            super::arrange::razor_on_lane(s, lane, d, tx);
        }
        _ => {
            if let Some(id) = track.or_else(|| rows.first().copied()) {
                super::arrange::button_drag(s, id, &rows, d, tx);
            }
        }
    }
}

/// Shape, edit and delete actions for an envelope point.
pub fn shape_menu(current: Option<Point>, can_delete: bool, count: usize) -> PopupMenu {
    let shapes = Ease::ALL.into_iter().fold(PopupMenu::new(), |m, shape| m.item(PopupItem::new(format!("shape-{shape:?}"), shape.label()).checked(current.is_some_and(|p| p.shape.base() == shape))));
    PopupMenu::new()
        .submenu_enabled("Point shape", shapes, current.is_some())
        .item(PopupItem::new("edit-point", "Edit point…").enabled(can_delete || count > 0))
        .item(PopupItem::new("delete", if count > 1 { format!("Remove {count} points") } else { "Remove point".into() }).enabled(can_delete))
}

fn context(s: &mut State, lane: LaneId, e: PointerEvent, tx: &mut Tx) {
    let spec = s.lane_spec(lane);
    let f = frame(s, lane, spec, e.w, e.h);
    let pts = s.lane_points(lane);
    let t = &s.project.tempo;
    let point = f.hit(t, &pts, e.x, e.y);
    let at = at_of(s, spec.axis, f.bar(e.x));
    let index = point.or_else(|| stretch(&pts, at));
    let current = index.and_then(|i| pts.get(i).copied()).filter(|_| index.is_some_and(|i| i + 1 < pts.len()) || point.is_some());
    let mut picked = s.picked_points(lane).to_vec();
    if let Some(i) = point.filter(|i| !picked.contains(i)) {
        picked = vec![i];
    }
    let picked: Vec<usize> = if point.is_some() { picked } else { index.into_iter().collect() };
    let removable: Vec<usize> = picked.iter().copied().filter(|&i| point.is_some() && !(spec.fixed_first && i == 0)).collect();
    drop(pts);
    if point.is_some() {
        s.pick_points(lane, picked.clone());
    }
    let t = &s.project.tempo;
    let mut menu = shape_menu(current, !removable.is_empty(), removable.len());
    if lane != LaneId::Tempo {
        menu = menu.separator()
            .item(PopupItem::new("item-copy", "Copy automation points").enabled(!s.picked_points(lane).is_empty()))
            .item(PopupItem::new("item-cut", "Cut automation points").enabled(!s.picked_points(lane).is_empty()))
            .item(PopupItem::new("item-paste", "Paste automation points here").enabled(s.can_paste_points()));
    }
    let bar = f.bar(e.x).floor().max(0.0);
    let bar_qn = t.qn_at_bar(bar);
    let here_qn = match spec.axis {
        Axis::Qn => at,
        Axis::Secs => t.qn_at(at),
    };
    if lane == LaneId::Tempo {
        let here = t.signature(bar);
        let picker = |prefix: &str| SIGNATURES.into_iter().fold(PopupMenu::new(), |m, (num, den)| m.item(PopupItem::new(format!("{prefix}{num}/{den}"), format!("{num}/{den}")).checked(here == (num, den))));
        let own = t.change_at_bar(bar).is_some();
        let sig = picker("sig-").separator().item(PopupItem::new("sig-remove", "Remove change").enabled(own));
        menu = menu.separator().submenu(format!("Time signature from bar {}", bar as u64 + 1), sig);
        if (here_qn - bar_qn).abs() > 1e-6 {
            menu = menu.submenu("Time signature here (partial measure)", picker("sig-here-"));
        }
    }
    if let LaneId::Auto(id, i) = lane
        && let Some(l) = s.project.lanes(id).and_then(|l| l.get(i))
    {
        menu = super::menus::append(menu.separator(), &super::automation::lane_menu(l, false, s.selection.is_some_and(|(a, b)| b > a)));
    }
    let shaped = picked;
    tx.popup_menu(crate::keys::hint(&s.settings, menu), e.window(), move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        let mut pts = s.lane_points(lane).into_owned();
        if picked == "item-copy" || picked == "item-cut" {
            s.copy_points(picked == "item-cut");
        } else if picked == "item-paste" {
            s.paste_points(lane, at);
        } else if picked == "edit-point" {
            if let Some(&i) = shaped.first() {
                s.open_point_editor(lane, i);
            }
        } else if picked == "delete" {
            let kept: Vec<Point> = pts.iter().enumerate().filter(|(i, _)| !removable.contains(i)).map(|(_, p)| *p).collect();
            s.points = None;
            s.lane_set(lane, kept, Gesture::Step);
        } else if let Some(name) = picked.strip_prefix("shape-") {
            let Some(shape) = Ease::ALL.into_iter().find(|v| format!("{v:?}") == name) else { return };
            for &i in &shaped {
                if let Some(p) = pts.get_mut(i) {
                    p.shape = p.shape.reshape(shape);
                }
            }
            s.lane_set(lane, pts, Gesture::Step);
        } else if picked == "auto-item-insert" || picked.starts_with("lane-") {
            if let LaneId::Auto(id, i) = lane {
                s.lane_option(id, i, picked, at);
            }
        } else if picked == "sig-remove" {
            s.set_signature(bar_qn, None);
        } else if let Some(v) = picked.strip_prefix("sig-") {
            let (at, v) = v.strip_prefix("here-").map_or((bar_qn, v), |v| (here_qn, v));
            if let Some((Ok(num), Ok(den))) = v.split_once('/').map(|(n, d)| (n.parse(), d.parse())) {
                s.set_signature(at, Some((num, den)));
            }
        }
    });
}

/// Delete takes away the picked points and Escape lets them go.
pub fn on_key(s: &mut State, e: &rune_ui::KeyEvent) -> bool {
    if s.picked().is_none() {
        return false;
    }
    match e.key {
        rune_ui::Key::Delete | rune_ui::Key::Backspace => s.delete_points(),
        rune_ui::Key::Escape => {
            s.points = None;
            true
        }
        _ => false,
    }
}

/// The name the pointer's shape over `lane` is kept under.
fn key_surface(lane: LaneId) -> &'static str {
    match lane {
        LaneId::Tempo => "lane-tempo",
        _ => "lane-auto",
    }
}

/// The lane itself, `w` by `h`, across the timeline as the arrange view shows it.
pub fn lane(s: &State, lane: LaneId, key: &str, w: f32, h: f32) -> El {
    let spec = s.lane_spec(lane);
    let f = frame(s, lane, spec, w, h);
    let pts = s.lane_points(lane);
    let selected = s.curve_drag.as_ref().filter(|c| c.lane == lane).map(|c| c.index);
    let picked = s.picked_points(lane);
    let drawn: Cow<[Point]> = match lane {
        LaneId::AutoItem(id, i, k) => Cow::Owned(s.auto_item(id, i, k).map_or_else(Vec::new, |it| {
            let mut p: Vec<Point> = it.points().collect();
            if let Some(v) = it.value_at(it.end() - 1e-6).filter(|_| p.last().is_some_and(|l| l.at < it.end() - 1e-6)) {
                p.push(Point::new(it.end(), v));
            }
            p
        })),
        _ => Cow::Borrowed(&pts),
    };
    let line_key = (frame_key(&f), super::arrange::tempo_key(&s.project.tempo), points_key(&drawn), pts.len(), selected, picked.to_vec());
    let e = el()
        .key(key.to_string())
        .size(w, h)
        .clip_rounded(0.0)
        .role("slider")
        .label("Click to add a point, drag to move the picked ones, Ctrl or Shift to pick more, double click to remove one, right click for its shape")
        .child(memo(format!("{key}-line"), line_key, || canvas(draw(s, &f, &drawn, pts.len(), picked)).absolute(0.0, 0.0).size(w, h)))
        .pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Secondary, rune_ui::PointerButton::Middle])
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if tx.button() != rune_ui::PointerButton::Primary {
                button_drag(s, lane, d, tx)
            } else if (d.phase == Phase::Down && on_curve(s, lane, d.x, d.y, d.w, d.h)) || !super::arrange::razor_on_lane(s, lane, d, tx) {
                drag(s, lane, d, tx)
            }
        })
        .on_secondary_press_local(move |s: &mut State, e: PointerEvent, tx: &mut Tx| context(s, lane, e, tx))
        .cursor(match s.curve_drag.as_ref().filter(|c| c.lane == lane) {
            Some(c) if c.tension => Cursor::ResizeNs,
            Some(_) => Cursor::Grabbing,
            None => s.fx_ui.hovered(key_surface(lane)).unwrap_or(Cursor::Crosshair),
        });
    let mut e = crate::cursor::hover::<State>(e, key_surface(lane), move |s, p| {
        let (spec, pts) = (s.lane_spec(lane), s.lane_points(lane));
        let (f, t) = (frame(s, lane, spec, p.w, p.h), &s.project.tempo);
        if (0..pts.len()).any(|i| f.handle(t, &pts, i).is_some_and(|[x, y]| (x - p.x).hypot(y - p.y) <= HIT)) {
            Cursor::ResizeNs
        } else if f.hit(t, &pts, p.x, p.y).is_some() {
            Cursor::Grab
        } else {
            Cursor::Crosshair
        }
    });
    if let LaneId::Take(id, item, _) = lane
        && let Some(i) = s.project.track(id).and_then(|t| t.items.iter().find(|i| i.id == item))
    {
        let t = &s.project.tempo;
        let (a, b) = (f.x(t, i.position).clamp(0.0, w), f.x(t, i.end()).clamp(0.0, w));
        e = e.child(el().absolute(0.0, 0.0).size(a, h).fill(BG().alpha(0.72))).child(el().absolute(b, 0.0).size(w - b, h).fill(BG().alpha(0.72)));
    }
    e = e.children(super::arrange::lane_razors(s, lane, h));
    if let LaneId::Auto(id, i) = lane {
        let count = s.project.lanes(id).and_then(|l| l.get(i)).map_or(0, |l| l.items.len());
        e = e.children((0..count).filter_map(|k| item_box(s, id, i, k, w, h)));
    }
    if let Some(([x0, y0, x1, y1], _)) = s.points.as_ref().filter(|p| p.lane == lane).and_then(|p| p.marquee) {
        let c = spec.color;
        e = e.child(el().absolute(x0.min(x1), y0.min(y1)).size((x1 - x0).abs(), (y1 - y0).abs()).fill(c.alpha(0.12)).border(1.0, c.alpha(0.6)));
    }
    if let (LaneId::Auto(..) | LaneId::Take(..) | LaneId::AutoItem(..), Some(p)) = (lane, selected.and_then(|i| pts.get(i))) {
        let x = f.x(&s.project.tempo, p.at);
        e = e.child(text(s.auto_text(lane, p.value)).font(TINY).color(TEXT()).absolute((x + 8.0).min(w - 70.0), (f.y(p.value) - 18.0).clamp(1.0, h - 14.0)));
    }
    if lane == LaneId::Tempo {
        let t = &s.project.tempo;
        let marks = std::iter::once((0.0, t.num, t.den)).chain(t.signatures.iter().map(|g| (t.bar_at_qn(g.at), g.num, g.den)));
        for (bar, num, den) in marks {
            let x = ((bar - f.view) / f.bars) as f32 * w;
            if (-40.0..w).contains(&x) {
                e = e.child(el().absolute(x, 0.0).size(1.0, h).fill(fg(0.14))).child(text(format!("{num}/{den}")).font(TINY).color(DIM()).absolute(x + 4.0, 2.0));
            }
        }
        for (i, p) in pts.iter().enumerate() {
            let x = if i == 0 { f.x(t, p.at).max(0.0) } else { f.x(t, p.at) };
            if (0.0..w - 30.0).contains(&x) {
                e = e.child(text(format!("{:.0}", p.value)).font(TINY).color(FAINT()).absolute(x + 5.0, (f.y(p.value) - 16.0).max(1.0)));
            }
        }
    }
    e
}

const TAB_H: f32 = 13.0;

/// Automation item `k` of lane `i` over the lane: its pattern to edit, a tab to move it and
/// open its menu, and an end to drag longer, repeating the pattern.
fn item_box(s: &State, id: Owner, i: usize, k: usize, w: f32, h: f32) -> Option<El> {
    let it = s.auto_item(id, i, k)?;
    let spec = s.lane_spec(LaneId::Auto(id, i));
    let f = Frame::new(s, spec, w, h);
    let t = &s.project.tempo;
    let (a, b) = (f.x(t, it.position), f.x(t, it.end()));
    if b < 0.0 || a > w {
        return None;
    }
    let iw = (b - a).max(6.0);
    let me = LaneId::AutoItem(id, i, k);
    let key = format!("auto-item-{}-{i}-{k}", super::automation::owner_key(id));
    let grabbed = s.item_grab.is_some_and(|g| g.lane == me);
    let mut body = el()
        .key(key.clone())
        .absolute(a, 0.0)
        .size(iw, h)
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(BG().alpha(0.92))
        .border(if grabbed { 1.5 } else { 1.0 }, spec.color.alpha(if grabbed { 1.0 } else { 0.6 }))
        .child(lane(s, me, &format!("{key}-curve"), iw, h).absolute(0.0, 0.0));
    let mut start = it.position + it.span;
    while it.span > 0.0 && start < it.end() - 1e-6 {
        body = body.child(el().absolute(f.x(t, start) - a, TAB_H).size(1.0, h - TAB_H).fill(spec.color.alpha(0.3)));
        start += it.span;
    }
    let name = it.pool.map_or_else(|| "Automation item".to_string(), |p| format!("Pool {p}"));
    body = body
        .child(
            row()
                .key(format!("{key}-tab"))
                .absolute(0.0, 0.0)
                .h(TAB_H)
                .max_w(iw)
                .px(5.0)
                .center_y()
                .fill(spec.color.alpha(0.8))
                .radius(3.0)
                .cursor(if grabbed { Cursor::Grabbing } else { Cursor::Grab })
                .role("button")
                .label("Drag to move this automation item, right click for its options")
                .child(text(name).font(TINY).color(on_accent(spec.color.mix(BG(), 0.2))).truncate())
                .on_drag(move |s: &mut State, d: &mut Drag, _| grab(s, me, false, d))
                .on_secondary_press(move |s: &mut State, at, tx| item_menu(s, me, at, tx)),
        )
        .child(el().absolute(iw - 5.0, 0.0).size(5.0, h).cursor(Cursor::ResizeEw).role("slider").label("Drag to make the item longer, repeating its pattern").on_drag(move |s: &mut State, d: &mut Drag, _| grab(s, me, true, d)));
    Some(body)
}

fn grab(s: &mut State, lane: LaneId, resize: bool, d: &mut Drag) {
    let LaneId::AutoItem(id, i, k) = lane else { return };
    let label = if resize { "Resize automation item" } else { "Move automation item" };
    match d.phase {
        Phase::Down => {
            let Some(it) = s.auto_item(id, i, k) else { return };
            s.item_grab = Some(ItemGrab { lane, resize, position: it.position, length: it.length });
            let edit = s.auto_items_edit(id, i, k, false, |_| {});
            s.gesture(label, edit, Gesture::Begin);
        }
        Phase::Move => {
            let Some(g) = s.item_grab.filter(|g| g.lane == lane) else { return };
            let t = &s.project.tempo;
            let moved = (d.dx / s.lives.lane_width.get().max(1.0) * s.bars) as f64;
            let edit = if g.resize {
                let end = at_of(s, Axis::Secs, t.to_bars(g.position + g.length) + moved);
                s.auto_items_edit(id, i, k, false, |it| it.length = (end - g.position).max(0.01))
            } else {
                let at = at_of(s, Axis::Secs, t.to_bars(g.position) + moved);
                s.auto_items_edit(id, i, k, false, |it| it.position = at)
            };
            s.gesture(label, edit, Gesture::Update);
        }
        Phase::Up => {
            s.item_grab = None;
            let edit = s.auto_items_edit(id, i, k, false, |_| {});
            let moved = d.dx.abs() > 2.0 && !d.cancelled();
            s.gesture(label, edit, if moved { Gesture::Commit } else { Gesture::Cancel });
        }
    }
}

fn item_menu(s: &mut State, lane: LaneId, at: rune_ui::PointerPress, tx: &mut Tx) {
    let LaneId::AutoItem(id, i, k) = lane else { return };
    let Some(it) = s.auto_item(id, i, k) else { return };
    let menu = PopupMenu::new()
        .item(PopupItem::new("dup-pooled", if it.pool.is_some() { "Create pooled duplicate (linked)" } else { "Create pooled duplicate" }))
        .item(PopupItem::new("dup", "Create unpooled duplicate"))
        .item(PopupItem::new("unpool", "Remove from pool").enabled(it.pool.is_some()))
        .separator()
        .item(PopupItem::new("fit", "Stop repeating the pattern").enabled(it.span < it.length - 1e-6))
        .item(PopupItem::new("glue", "Glue into the lane"))
        .separator()
        .item(PopupItem::new("remove", "Remove automation item"));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        let Some(mut lanes) = s.project.lanes(id).map(<[_]>::to_vec) else { return };
        let Some(l) = lanes.get_mut(i).filter(|l| k < l.items.len()) else { return };
        let label = match picked {
            "dup" | "dup-pooled" => {
                let mut copy = l.items[k].clone();
                if picked == "dup-pooled" {
                    let pool = copy.pool.unwrap_or_else(|| s.next_auto_pool());
                    l.items[k].pool = Some(pool);
                    copy.pool = Some(pool);
                } else {
                    copy.pool = None;
                }
                copy.position = l.items[k].end();
                l.items.push(copy);
                "Duplicate automation item"
            }
            "unpool" => {
                l.items[k].pool = None;
                "Unlink automation item"
            }
            "fit" => {
                l.items[k].length = l.items[k].span;
                "Stop repeating"
            }
            "glue" => {
                let spec = s.auto_spec(id, i);
                l.glue_in(k, (spec.min, spec.max));
                "Glue automation item"
            }
            "remove" => {
                l.items.remove(k);
                "Remove automation item"
            }
            _ => return,
        };
        s.edit(label, Edit::lanes(id, lanes));
    });
}

impl State {
    /// A pool number no automation item uses yet.
    fn next_auto_pool(&self) -> u32 {
        self.project.all_lanes().flat_map(|(_, lanes)| lanes.iter().flat_map(|l| l.items.iter().filter_map(|i| i.pool))).max().map_or(1, |p| p + 1)
    }

    /// Put an automation item on lane `i` over the time selection, or else a bar from `at`,
    /// starting as a copy of the line there.
    pub fn insert_auto_item(&mut self, id: impl Into<Owner>, i: usize, at: f64) {
        let id = id.into();
        let t = &self.project.tempo;
        let (a, b) = self.selection.filter(|(a, b)| b > a).unwrap_or((at, t.bar_start(t.to_bars(at) + 1.0)));
        let rest = self.lane_spec(LaneId::Auto(id, i)).rest.unwrap_or(0.0);
        let Some(mut lanes) = self.project.lanes(id).map(<[_]>::to_vec) else { return };
        let Some(l) = lanes.get_mut(i) else { return };
        l.items.push(AutoItem::from_curve(&l.curve, a, b, rest));
        self.edit("Insert automation item", Edit::lanes(id, lanes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_points_pick_with_ctrl_and_shift_move_together_and_delete() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.settings.show_tempo = true;
        let mut t = s.project.tempo.clone();
        t.set_points(vec![Point::new(0.0, 120.0), Point::new(8.0, 120.0), Point::new(16.0, 140.0), Point::new(24.0, 100.0), Point::new(32.0, 120.0)]);
        s.edit("Tempo", Edit::SetTempo { tempo: Box::new(t), retime: false });
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "tempo-lane");
        let at = |rt: &rune_ui::Runtime<State>, i: usize| {
            let s = &rt.state;
            let f = frame(s, LaneId::Tempo, s.lane_spec(LaneId::Tempo), r[2], r[3]);
            let p = s.lane_points(LaneId::Tempo)[i];
            (r[0] + f.x(&s.project.tempo, p.at), r[1] + f.y(p.value))
        };
        let mut clock = 0.0;
        let mut click = |rt: &mut rune_ui::Runtime<State>, i: usize, mods: rune_ui::Mods| {
            rt.physical_input(rune_ui::PhysicalInput::Modifiers(mods));
            let (x, y) = at(rt, i);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            clock += 0.6;
            rt.frame(clock);
        };
        click(&mut rt, 1, rune_ui::Mods::default());
        click(&mut rt, 3, rune_ui::Mods { shift: true, ..Default::default() });
        assert_eq!(rt.state.picked_points(LaneId::Tempo), [1, 2, 3], "Shift picks the run");
        click(&mut rt, 2, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        assert_eq!(rt.state.picked_points(LaneId::Tempo), [1, 3], "Ctrl takes one away");
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        let before: Vec<f64> = rt.state.lane_points(LaneId::Tempo).iter().map(|p| p.at).collect();
        let (x, y) = at(&rt, 1);
        rt.pointer_down(x, y);
        for k in 1..=6 {
            rt.pointer_move(x + k as f32 * 4.0, y);
            rt.frame(clock + k as f64 * 0.016);
        }
        rt.pointer_up(x + 24.0, y);
        rt.frame(clock + 0.2);
        let after: Vec<f64> = rt.state.lane_points(LaneId::Tempo).iter().map(|p| p.at).collect();
        let moved = after[1] - before[1];
        assert!(moved > 0.0, "{before:?} {after:?}");
        assert!((after[3] - before[3] - moved).abs() < 1e-9 && after[2] == before[2] && after[0] == 0.0, "both picked points move by as much: {before:?} {after:?}");
        assert!(on_key(&mut rt.state, &rune_ui::KeyEvent { key: rune_ui::Key::Delete, mods: rune_ui::Mods::default() }));
        assert_eq!(rt.state.lane_points(LaneId::Tempo).len(), 3, "Delete takes away the picked points");
    }

    #[test]
    fn automation_shortcuts_preserve_shape_and_timing_and_cut_keeps_focus() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.add_lane(id, daw_core::Target::Volume);
        let lane = LaneId::Auto(Some(id), 0);
        let a = Point { shape: Ease::Square, tension: 0.4, ..Point::new(1.0, -12.0) };
        let b = Point::new(2.5, -6.0);
        s.lane_set(lane, vec![a, b, Point::new(4.0, -3.0), Point::new(6.0, -9.0)], Gesture::Step);
        s.pick_points(lane, vec![1, 0]);
        s.cursor = 4.0;
        let mut rt = crate::cursor::window(s);
        rt.on_key = Some(crate::app::on_key);
        let mut time = 0.0;
        let mut key = |rt: &mut rune_ui::Runtime<State>, ch| {
            rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Command(ch), mods: crate::cursor::mods(true, false, false) });
            time += 0.1;
            rt.frame(time);
        };
        key(&mut rt, 'c');
        key(&mut rt, 'v');
        assert_eq!(rt.state.lane_points(lane).as_ref(), &[a, b, Point { at: 4.0, ..a }, Point { at: 5.5, ..b }, Point::new(6.0, -9.0)]);
        assert_eq!(rt.state.picked_points(lane), &[2, 3]);
        key(&mut rt, 'x');
        assert_eq!(rt.state.lane_points(lane).len(), 3);
        rt.update(|s, _| s.cursor = 8.0);
        key(&mut rt, 'v');
        assert_eq!(rt.state.lane_points(lane)[3], Point { at: 8.0, ..a });
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.lane_points(lane).len(), 3);
        rt.update(|s, _| s.click_track(id, Default::default()));
        assert_eq!(rt.state.automation_focus(), None);
    }

    #[test]
    fn an_item_starts_as_the_line_and_its_pool_shares_each_edit() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.add_lane(id, daw_core::Target::Volume);
        let lane = LaneId::Auto(Some(id), 0);
        s.lane_set(lane, vec![Point::new(0.0, -12.0), Point::new(8.0, 0.0)], Gesture::Step);
        s.selection = Some((2.0, 4.0));
        s.insert_auto_item(id, 0, 0.0);
        let it = s.auto_item(id, 0, 0).unwrap().clone();
        assert_eq!((it.position, it.length), (2.0, 2.0));
        assert_eq!(it.value_at(2.0), Some(-9.0), "it starts as the line was");
        let mut lanes = s.project.track(id).unwrap().automation.clone();
        lanes[0].items[0].pool = Some(1);
        let copy = daw_core::AutoItem { position: 6.0, ..lanes[0].items[0].clone() };
        lanes[0].items.push(copy);
        s.set_automation(id, lanes);
        s.lane_set(LaneId::AutoItem(Some(id), 0, 0), vec![Point::new(2.0, -30.0), Point::new(3.0, 0.0)], Gesture::Step);
        let l = &s.project.track(id).unwrap().automation[0];
        assert_eq!(l.items[1].pattern, l.items[0].pattern, "the pooled copy follows");
        assert_eq!(l.value_at(6.0), Some(-30.0));
        assert_eq!(l.value_at(5.0), Some(-4.5), "the line between them");
    }

    #[test]
    fn a_point_falls_in_the_stretch_before_it() {
        let pts = vec![Point::new(0.0, 1.0), Point::new(4.0, 2.0)];
        assert_eq!(stretch(&pts, 2.0), Some(0));
        assert_eq!(stretch(&pts, 5.0), Some(1));
        assert_eq!(stretch(&pts, -1.0), None);
    }

    #[test]
    fn envelope_points_segments_and_lanes_take_rpp_mouse_modifiers() {
        use crate::cursor::{click_with, double_with, drag_with, mods};
        let mut s = State::new();
        s.add_lane(None, daw_core::Target::Volume);
        let lane = LaneId::Auto(None, 0);
        s.lane_set(lane, vec![Point::new(1.0, -12.0), Point::new(3.0, -12.0), Point::new(5.0, -6.0)], Gesture::Step);
        s.snap = false;
        let mut rt = crate::cursor::window(s);
        let mut clock = 1.0;
        let key = "auto-lane-master-0";
        let r = crate::cursor::rect(&rt, key);
        let f = |rt: &rune_ui::Runtime<State>| frame(&rt.state, lane, rt.state.lane_spec(lane), r[2], r[3]);
        let at = |rt: &rune_ui::Runtime<State>, i: usize| {
            let (f, p) = (f(rt), rt.state.lane_points(lane)[i]);
            (r[0] + f.x(&rt.state.project.tempo, p.at), r[1] + f.y(p.value))
        };
        let pts = |rt: &rune_ui::Runtime<State>| rt.state.lane_points(lane).into_owned();
        let low = (r[0] + r[2] * 0.02, r[1] + r[3] - 4.0);
        click_with(&mut rt, low, rune_ui::Mods::default(), &mut clock);
        assert_eq!(pts(&rt).len(), 3, "a click in the lane adds no point");
        click_with(&mut rt, low, mods(false, false, true), &mut clock);
        assert_eq!(pts(&rt).len(), 4, "Shift click does");
        let added = pts(&rt).iter().position(|p| p.value < -30.0).unwrap();
        let first = at(&rt, added);
        click_with(&mut rt, first, mods(false, true, false), &mut clock);
        assert_eq!(pts(&rt).len(), 3, "Alt click removes a point");
        let mid = {
            let (a, b) = (at(&rt, 0), at(&rt, 1));
            ((a.0 + b.0) / 2.0, a.1)
        };
        let was = pts(&rt);
        drag_with(&mut rt, mid, (0.0, -10.0), rune_ui::Mods::default(), &mut clock);
        let now = pts(&rt);
        assert!(now[0].value > was[0].value && (now[0].value - now[1].value).abs() < 1e-9 && now[0].at == was[0].at, "dragging a segment moves it up: {now:?}");
        let p = at(&rt, 2);
        let was = pts(&rt);
        drag_with(&mut rt, p, (20.0, 6.0), mods(true, false, true), &mut clock);
        let now = pts(&rt);
        assert!(now[2].at > was[2].at && now[2].value == was[2].value, "Ctrl Shift drag keeps to one axis: {now:?}");
        let p = at(&rt, 2);
        let was = pts(&rt);
        drag_with(&mut rt, p, (20.0, 20.0), mods(true, true, false), &mut clock);
        let now = pts(&rt);
        let coarse = f(&rt).value(f(&rt).y(was[2].value) + 20.0);
        assert!(now[2].at == was[2].at && now[2].value < was[2].value && now[2].value > coarse, "Ctrl Alt drag moves it up or down finely: {now:?}");
        let p = at(&rt, 2);
        double_with(&mut rt, p, rune_ui::Mods::default(), &mut clock);
        let rest = rt.state.lane_spec(lane).rest.unwrap();
        assert_eq!(pts(&rt)[2].value, rest, "a double click resets it");
    }

    #[test]
    fn a_right_drag_on_an_envelope_lane_marquees_its_points_and_shift_adds() {
        use rune_ui::PointerButton::Secondary;
        let mut s = State::new();
        s.add_track();
        s.add_lane(None, daw_core::Target::Volume);
        let lane = LaneId::Auto(None, 0);
        s.lane_set(lane, vec![Point::new(1.0, -12.0), Point::new(3.0, -12.0), Point::new(5.0, -6.0)], Gesture::Step);
        s.snap = false;
        let mut rt = crate::cursor::window(s);
        let mut clock = 1.0;
        let r = crate::cursor::rect(&rt, "auto-lane-master-0");
        let x = |rt: &rune_ui::Runtime<State>, secs: f64| r[0] + frame(&rt.state, lane, rt.state.lane_spec(lane), r[2], r[3]).x(&rt.state.project.tempo, secs);
        let mut right = |rt: &mut rune_ui::Runtime<State>, from: f32, to: f32, m: rune_ui::Mods| {
            rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
            let (y0, y1) = (r[1] + 2.0, r[1] + r[3] - 2.0);
            rt.pointer_move(from, y0);
            rt.frame(clock);
            rt.button_down(from, y0, Secondary);
            for k in 1..=6 {
                rt.pointer_move(from + (to - from) * k as f32 / 6.0, y0 + (y1 - y0) * k as f32 / 6.0);
                rt.frame(clock + k as f64 * 0.016);
            }
            rt.button_up(to, y1, Secondary);
            clock += 0.5;
            rt.frame(clock);
            rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        };
        let (a, b, c) = (x(&rt, 0.5), x(&rt, 3.5), x(&rt, 4.5));
        right(&mut rt, a, b, rune_ui::Mods::default());
        assert_eq!(rt.state.picked_points(lane), [0, 1], "a right drag picks the points in its box");
        assert!(rt.state.button_drag.is_none() && rt.state.selection.is_none(), "and nothing else");
        let end = x(&rt, 5.5);
        right(&mut rt, c, end, crate::cursor::mods(false, false, true));
        assert_eq!(rt.state.picked_points(lane), [0, 1, 2], "Shift adds to them");
        right(&mut rt, a, b, rune_ui::Mods::default());
        assert_eq!(rt.state.picked_points(lane), [0, 1], "a new box starts again");
        let (p, q) = (x(&rt, 2.0), x(&rt, 4.0));
        right(&mut rt, p, q, crate::cursor::mods(true, false, false));
        let sel = rt.state.selection.expect("Ctrl right drag selects time, as over a track");
        assert!((sel.0 - 2.0).abs() < 0.05 && (sel.1 - 4.0).abs() < 0.05, "{sel:?}");
    }

    #[test]
    fn shift_alt_moves_a_segment_keeping_its_edges_and_ctrl_double_click_edits_a_point() {
        use crate::cursor::{double_with, drag_with, mods};
        let mut s = State::new();
        s.add_lane(None, daw_core::Target::Volume);
        let lane = LaneId::Auto(None, 0);
        s.lane_set(lane, vec![Point::new(1.0, -12.0), Point::new(3.0, -12.0), Point::new(5.0, -6.0)], Gesture::Step);
        s.snap = false;
        let mut rt = crate::cursor::window(s);
        let mut clock = 1.0;
        let r = crate::cursor::rect(&rt, "auto-lane-master-0");
        let f = |rt: &rune_ui::Runtime<State>| frame(&rt.state, lane, rt.state.lane_spec(lane), r[2], r[3]);
        let at = |rt: &rune_ui::Runtime<State>, i: usize| {
            let (f, p) = (f(rt), rt.state.lane_points(lane)[i]);
            (r[0] + f.x(&rt.state.project.tempo, p.at), r[1] + f.y(p.value))
        };
        let pts = |rt: &rune_ui::Runtime<State>| rt.state.lane_points(lane).into_owned();
        let mid = {
            let (a, b) = (at(&rt, 0), at(&rt, 1));
            ((a.0 + b.0) / 2.0, a.1)
        };
        let depth = rt.state.history.depth();
        drag_with(&mut rt, mid, (0.0, -10.0), mods(false, true, true), &mut clock);
        let now = pts(&rt);
        assert_eq!(now.len(), 5, "the segment's ends stay where they were: {now:?}");
        assert!(now[0] == Point::new(1.0, -12.0) && now[3] == Point::new(3.0, -12.0), "{now:?}");
        assert!(now[1].at == 1.0 && now[2].at == 3.0 && now[1].value > -12.0 && now[1].value == now[2].value, "the copies inside move up: {now:?}");
        assert_eq!(rt.state.history.depth(), depth + 1, "as one undo step");
        let p = at(&rt, 4);
        double_with(&mut rt, p, mods(true, false, false), &mut clock);
        assert_eq!(rt.state.point_editor.as_ref().map(|e| e.index), Some(4), "Ctrl double click opens the point editor");
        rt.update(|s, _| s.point_change(Gesture::Step, |p| p.value = -3.0));
        rt.update(|s, _| s.point_editor_cancel());
        assert_eq!(pts(&rt)[4].value, -6.0, "Cancel puts it back");
    }
}
