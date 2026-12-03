//! A line of points across the timeline, edited in place: the tempo track, and automation.
//! Click to add a point, drag to move one, double click to remove it, right click for the
//! shape of the stretch after it. A bezier stretch has a handle in its middle to bend it.

use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::{Edit, Point, Shape as Ease, Tempo, TrackId};
use rune_ui::{Color, Cursor, Drag, El, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, canvas, el, text};

/// Which line a lane edits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaneId {
    Tempo,
    /// A track's automation lane by its place among the track's lanes.
    Auto(TrackId, usize),
    /// An item's playing take's volume envelope.
    Take(TrackId, daw_core::ItemId),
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

#[derive(Clone, Debug)]
pub struct CurveDrag {
    lane: LaneId,
    index: usize,
    tension: bool,
    base: Vec<Point>,
    added: bool,
    moved: bool,
    /// The scale as the drag began, kept so the lane doesn't rescale under the pointer.
    spec: Spec,
}

const PAD: f32 = 7.0;
const HIT: f32 = 8.0;
const SIGNATURES: [(u32, u32); 9] = [(2, 4), (3, 4), (4, 4), (5, 4), (7, 4), (6, 8), (7, 8), (9, 8), (12, 8)];

impl State {
    pub fn lane_points(&self, lane: LaneId) -> Vec<Point> {
        match lane {
            LaneId::Tempo => self.project.tempo.points(),
            LaneId::Auto(id, i) => self.project.track(id).and_then(|t| t.automation.get(i)).map(|l| l.curve.points.clone()).unwrap_or_default(),
            LaneId::Take(id, item) => self.project.track(id).and_then(|t| t.items.iter().find(|i| i.id == item)).and_then(|i| i.volume_envelope()).map(|c| c.points).unwrap_or_default(),
        }
    }

    pub fn lane_spec(&self, lane: LaneId) -> Spec {
        if let Some(c) = self.curve_drag.as_ref().filter(|c| c.lane == lane) {
            return c.spec;
        }
        match lane {
            LaneId::Tempo => {
                let pts = self.project.tempo.points();
                let lo = pts.iter().map(|p| p.value).fold(60.0, f64::min);
                let hi = pts.iter().map(|p| p.value).fold(180.0, f64::max);
                Spec { min: (lo / 20.0).floor() * 20.0, max: (hi / 20.0).ceil() * 20.0, axis: Axis::Qn, fixed_first: true, color: VIOLET(), toggle: false, rest: None }
            }
            LaneId::Auto(id, i) => self.auto_spec(id, i),
            LaneId::Take(id, item) => {
                let t = self.project.track(id);
                let color = t.and_then(|t| t.items.iter().find(|i| i.id == item).map(|i| rgb(i.color.unwrap_or(t.color)))).unwrap_or(VIOLET());
                Spec { min: daw_core::automation::VOLUME_MIN, max: daw_core::mix::MAX_DB as f64, axis: Axis::Secs, fixed_first: false, color, toggle: false, rest: Some(0.0) }
            }
        }
    }

    fn lane_edit(&self, lane: LaneId, points: Vec<Point>) -> (&'static str, Edit) {
        match lane {
            LaneId::Tempo => {
                let mut t = self.project.tempo.clone();
                t.set_points(points);
                ("Edit tempo", Edit::SetTempo { tempo: Box::new(t) })
            }
            LaneId::Auto(id, i) => {
                let mut lanes = self.project.track(id).map(|t| t.automation.clone()).unwrap_or_default();
                if let Some(l) = lanes.get_mut(i) {
                    l.curve.points = points;
                }
                ("Edit automation", Edit::SetAutomation { id, lanes })
            }
            LaneId::Take(id, item) => {
                let found = self.project.track(id).and_then(|t| t.items.iter().position(|i| i.id == item).map(|k| (k, t.items[k].clone())));
                let Some((index, mut it)) = found else { return ("Edit take volume", Edit::Batch(Vec::new())) };
                let (a, b) = (it.position, it.end());
                let points = points.into_iter().map(|p| Point { at: p.at.clamp(a, b), ..p }).collect();
                it.set_volume_envelope(Some(&daw_core::Curve::new(points)));
                ("Edit take volume", Edit::SetItem { track: id, index, item: Box::new(it) })
            }
        }
    }

    pub(crate) fn lane_set(&mut self, lane: LaneId, points: Vec<Point>, g: Gesture) {
        let (label, edit) = self.lane_edit(lane, points);
        self.gesture(label, edit, g);
    }

    /// Set the time signature from bar `bar` on, the first bar's included.
    pub fn set_signature(&mut self, bar: u32, sig: Option<(u32, u32)>) {
        let mut t = self.project.tempo.clone();
        match (bar, sig) {
            (0, Some((num, den))) => (t.num, t.den) = (num, den),
            (0, None) => return,
            (bar, sig) => {
                t.signatures.retain(|s| s.bar != bar);
                if let Some((num, den)) = sig {
                    t.signatures.push(daw_core::Signature { bar, num, den });
                }
            }
        }
        self.edit("Time signature", Edit::SetTempo { tempo: Box::new(t) });
    }
}

fn bar_of(t: &Tempo, axis: Axis, at: f64) -> f64 {
    match axis {
        Axis::Qn => t.bar_at_qn(at),
        Axis::Secs => t.to_bars(at),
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

struct Frame {
    w: f32,
    h: f32,
    view: f64,
    bars: f64,
    spec: Spec,
}

impl Frame {
    fn new(s: &State, spec: Spec, w: f32, h: f32) -> Frame {
        Frame { w, h, view: s.view, bars: s.bars.max(0.01) as f64, spec }
    }

    fn x(&self, t: &Tempo, at: f64) -> f32 {
        ((bar_of(t, self.spec.axis, at) - self.view) / self.bars) as f32 * self.w
    }

    fn bar(&self, x: f32) -> f64 {
        self.view + (x / self.w.max(1.0)) as f64 * self.bars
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
        (a.shape == Ease::Bezier).then(|| {
            let at = (a.at + b.at) / 2.0;
            [self.x(t, at), self.y(a.value + (b.value - a.value) * a.shape.ease(a.tension, 0.5))]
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

/// The stretch a position falls in: the index of the point before it.
fn stretch(pts: &[Point], at: f64) -> Option<usize> {
    pts.partition_point(|p| p.at <= at).checked_sub(1)
}

fn draw(s: &State, f: &Frame, pts: &[Point], selected: Option<usize>) -> Shape {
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
        if xb < 0.0 || xa > f.w {
            continue;
        }
        match a.shape {
            Ease::Square => line.push([xb, ya]),
            shape => {
                let n = ((xb - xa).abs() / 3.0).clamp(1.0, 64.0) as usize;
                for k in 1..n {
                    let u = k as f64 / n as f64;
                    let at = a.at + (b.at - a.at) * u;
                    line.push([f.x(t, at), f.y(a.value + (b.value - a.value) * shape.ease(a.tension, u))]);
                }
            }
        }
    }
    if let Some(last) = pts.last() {
        line.push([f.w.max(f.x(t, last.at)), f.y(last.value)]);
    }
    let mut sh = Shape::new();
    if let (true, Some(v)) = (pts.is_empty(), f.spec.rest) {
        let y = f.y(v).round() + 0.5;
        sh = sh.line([0.0, y], [f.w, y], 1.0, rune_ui::LineCap::Butt, c.alpha(0.35));
    }
    if line.len() > 1 {
        let mut area = line.clone();
        area.push([line[line.len() - 1][0], f.h]);
        area.push([line[0][0], f.h]);
        sh = sh.fill(area, c.alpha(0.1)).stroke(line, 1.5, c.alpha(0.9));
    }
    for (i, p) in pts.iter().enumerate() {
        let at = [f.x(t, p.at), f.y(p.value)];
        if at[0] < -HIT || at[0] > f.w + HIT {
            continue;
        }
        let r = if selected == Some(i) { 5.0 } else { 4.0 };
        sh = sh.fill(circle(at, r + 1.5), BG().alpha(0.9)).fill(circle(at, r), c);
        if let Some(h) = f.handle(t, pts, i) {
            sh = sh.fill(circle(h, 4.0), c.alpha(0.9)).fill(circle(h, 2.5), BG());
        }
    }
    sh.view_box(f.w, f.h)
}

fn circle([x, y]: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    (0..16).map(|k| k as f32 / 16.0 * std::f32::consts::TAU).map(|a| [x + r * a.cos(), y + r * a.sin()]).collect()
}

fn drag(s: &mut State, lane: LaneId, d: &mut Drag) {
    let spec = s.lane_spec(lane);
    let f = Frame::new(s, spec, d.w, d.h);
    match d.phase {
        Phase::Down => {
            let base = s.lane_points(lane);
            let t = &s.project.tempo;
            let handle = (0..base.len()).find(|&i| f.handle(t, &base, i).is_some_and(|[x, y]| (x - d.x).hypot(y - d.y) <= HIT));
            if let Some(index) = handle {
                s.curve_drag = Some(CurveDrag { lane, index, tension: true, base: base.clone(), added: false, moved: false, spec });
                s.lane_set(lane, base, Gesture::Begin);
                return;
            }
            if let Some(index) = f.hit(t, &base, d.x, d.y) {
                if d.clicks >= 2 {
                    if !(spec.fixed_first && index == 0) {
                        let mut pts = base;
                        pts.remove(index);
                        s.lane_set(lane, pts, Gesture::Step);
                    }
                    return;
                }
                s.curve_drag = Some(CurveDrag { lane, index, tension: false, base: base.clone(), added: false, moved: false, spec });
                s.lane_set(lane, base, Gesture::Begin);
                return;
            }
            let at = at_of(s, spec.axis, f.bar(d.x));
            if spec.fixed_first && at <= 0.0 {
                return;
            }
            let shape = stretch(&base, at).and_then(|i| base.get(i)).map_or(Ease::Linear, |p| p.shape);
            let mut pts = base.clone();
            let index = pts.partition_point(|p| p.at <= at);
            let (value, shape) = if spec.toggle { (f.value(d.y).round(), Ease::Square) } else { (f.value(d.y), shape) };
            pts.insert(index, Point { at, value, shape, tension: 0.0 });
            s.curve_drag = Some(CurveDrag { lane, index, tension: false, base: pts.clone(), added: true, moved: false, spec });
            s.lane_set(lane, pts, Gesture::Begin);
        }
        Phase::Move => {
            let Some(cd) = s.curve_drag.as_mut().filter(|c| c.lane == lane) else { return };
            cd.moved |= d.dx.abs() > 2.0 || d.dy.abs() > 2.0;
            if !cd.moved {
                return;
            }
            let (index, tension, mut pts) = (cd.index, cd.tension, cd.base.clone());
            let t = s.project.tempo.clone();
            if tension {
                let (a, b) = (pts[index], pts[index + 1]);
                let sign = if b.value >= a.value { 1.0 } else { -1.0 };
                pts[index].tension = (a.tension + sign * d.dy as f64 / 60.0).clamp(-1.0, 1.0);
            } else {
                let p = pts[index];
                let gap = match spec.axis {
                    Axis::Qn => 1.0 / 64.0,
                    Axis::Secs => 0.001,
                };
                let lo = if index == 0 { 0.0 } else { pts[index - 1].at + gap };
                let hi = pts.get(index + 1).map_or(f64::MAX, |n| n.at - gap);
                let at = if spec.fixed_first && index == 0 {
                    0.0
                } else {
                    at_of(s, spec.axis, f.bar(f.x(&t, p.at) + d.dx)).clamp(lo, hi.max(lo))
                };
                let value = f.value(f.y(p.value) + d.dy);
                pts[index] = Point { at, value: if spec.toggle { value.round() } else { value }, ..p };
            }
            s.lane_set(lane, pts, Gesture::Update);
        }
        Phase::Up => {
            let Some(cd) = s.curve_drag.take() else { return };
            let pts = s.lane_points(lane);
            s.lane_set(lane, pts, if cd.added || cd.moved { Gesture::Commit } else { Gesture::Cancel });
        }
    }
}

fn shape_menu(current: Option<Point>, can_delete: bool) -> PopupMenu {
    let mut m = PopupMenu::new();
    for shape in Ease::ALL {
        m = m.item(PopupItem::new(format!("shape-{shape:?}"), shape.label()).checked(current.is_some_and(|p| p.shape == shape)).enabled(current.is_some()));
    }
    m.separator().item(PopupItem::new("delete", "Remove point").enabled(can_delete))
}

fn context(s: &mut State, lane: LaneId, e: PointerEvent, tx: &mut Tx) {
    let spec = s.lane_spec(lane);
    let f = Frame::new(s, spec, e.w, e.h);
    let pts = s.lane_points(lane);
    let t = &s.project.tempo;
    let point = f.hit(t, &pts, e.x, e.y);
    let at = at_of(s, spec.axis, f.bar(e.x));
    let index = point.or_else(|| stretch(&pts, at));
    let current = index.and_then(|i| pts.get(i).copied()).filter(|_| index.is_some_and(|i| i + 1 < pts.len()) || point.is_some());
    let mut menu = shape_menu(current, point.is_some_and(|i| !(spec.fixed_first && i == 0)));
    let bar = f.bar(e.x).floor().max(0.0) as u32;
    if lane == LaneId::Tempo {
        let here = t.signature(bar as f64);
        let mut sig = PopupMenu::new();
        for (num, den) in SIGNATURES {
            sig = sig.item(PopupItem::new(format!("sig-{num}/{den}"), format!("{num}/{den}")).checked(here == (num, den)));
        }
        let own = bar > 0 && t.signatures.iter().any(|s| s.bar == bar);
        sig = sig.separator().item(PopupItem::new("sig-remove", "Remove change").enabled(own));
        menu = menu.separator().submenu(format!("Time signature from bar {}", bar + 1), sig);
    }
    tx.popup_menu(menu, e.window(), move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        let mut pts = s.lane_points(lane);
        if picked == "delete" {
            if let Some(i) = point.filter(|&i| i < pts.len()) {
                pts.remove(i);
                s.lane_set(lane, pts, Gesture::Step);
            }
        } else if let Some(name) = picked.strip_prefix("shape-") {
            let Some(shape) = Ease::ALL.into_iter().find(|v| format!("{v:?}") == name) else { return };
            if let Some(p) = index.and_then(|i| pts.get_mut(i)) {
                p.shape = shape;
                s.lane_set(lane, pts, Gesture::Step);
            }
        } else if picked == "sig-remove" {
            s.set_signature(bar, None);
        } else if let Some((Ok(num), Ok(den))) = picked.strip_prefix("sig-").and_then(|v| v.split_once('/')).map(|(n, d)| (n.parse(), d.parse())) {
            s.set_signature(bar, Some((num, den)));
        }
    });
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
    let f = Frame::new(s, spec, w, h);
    let pts = s.lane_points(lane);
    let selected = s.curve_drag.as_ref().filter(|c| c.lane == lane).map(|c| c.index);
    let e = el()
        .key(key.to_string())
        .size(w, h)
        .clip_rounded(0.0)
        .role("slider")
        .label("Click to add a point, drag to move one, double click to remove it, right click for its shape")
        .child(canvas(draw(s, &f, &pts, selected)).absolute(0.0, 0.0).size(w, h))
        .on_drag(move |s: &mut State, d: &mut Drag, _| drag(s, lane, d))
        .on_secondary_press_local(move |s: &mut State, e: PointerEvent, tx: &mut Tx| context(s, lane, e, tx))
        .cursor(match s.curve_drag.as_ref().filter(|c| c.lane == lane) {
            Some(c) if c.tension => Cursor::ResizeNs,
            Some(_) => Cursor::Grabbing,
            None => s.hovered(key_surface(lane)).unwrap_or(Cursor::Crosshair),
        });
    let mut e = crate::cursor::hover(e, key_surface(lane), move |s, p| {
        let (spec, pts) = (s.lane_spec(lane), s.lane_points(lane));
        let (f, t) = (Frame::new(s, spec, p.w, p.h), &s.project.tempo);
        if (0..pts.len()).any(|i| f.handle(t, &pts, i).is_some_and(|[x, y]| (x - p.x).hypot(y - p.y) <= HIT)) {
            Cursor::ResizeNs
        } else if f.hit(t, &pts, p.x, p.y).is_some() {
            Cursor::Grab
        } else {
            Cursor::Crosshair
        }
    });
    if let LaneId::Take(id, item) = lane
        && let Some(i) = s.project.track(id).and_then(|t| t.items.iter().find(|i| i.id == item))
    {
        let t = &s.project.tempo;
        let (a, b) = (f.x(t, i.position).clamp(0.0, w), f.x(t, i.end()).clamp(0.0, w));
        e = e.child(el().absolute(0.0, 0.0).size(a, h).fill(BG().alpha(0.72))).child(el().absolute(b, 0.0).size(w - b, h).fill(BG().alpha(0.72)));
    }
    if let (LaneId::Auto(..) | LaneId::Take(..), Some(p)) = (lane, selected.and_then(|i| pts.get(i))) {
        let x = f.x(&s.project.tempo, p.at);
        e = e.child(text(s.auto_text(lane, p.value)).font(TINY).color(TEXT()).absolute((x + 8.0).min(w - 70.0), (f.y(p.value) - 18.0).clamp(1.0, h - 14.0)));
    }
    if lane == LaneId::Tempo {
        let t = &s.project.tempo;
        let marks = std::iter::once((0, t.num, t.den)).chain(t.signatures.iter().map(|g| (g.bar, g.num, g.den)));
        for (bar, num, den) in marks {
            let x = ((bar as f64 - f.view) / f.bars) as f32 * w;
            if (-40.0..w).contains(&x) {
                e = e.child(el().absolute(x, 0.0).size(1.0, h).fill(fg(0.14))).child(text(format!("{num}/{den}")).font(TINY).color(DIM()).absolute(x + 4.0, 2.0));
            }
        }
        for p in pts.iter().skip(1) {
            let x = f.x(t, p.at);
            if (0.0..w - 30.0).contains(&x) {
                e = e.child(text(format!("{:.0}", p.value)).font(TINY).color(FAINT()).absolute(x + 5.0, (f.y(p.value) - 16.0).max(1.0)));
            }
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_falls_in_the_stretch_before_it() {
        let pts = vec![Point::new(0.0, 1.0), Point::new(4.0, 2.0)];
        assert_eq!(stretch(&pts, 2.0), Some(0));
        assert_eq!(stretch(&pts, 5.0), Some(1));
        assert_eq!(stretch(&pts, -1.0), None);
    }
}
