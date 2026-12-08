//! The filter's editor: up to four filters over the live spectrum, their sum as routed and each
//! channel's when they differ, the curve modulation makes, and cards for the routing, the
//! selected filter and the output; or the compact view of one or two filters with big dials.

use super::fx_kit::{self, FreqView, ModDrops, change, circle, controls, display_h, display_in, editor, group, knobs_in, picker, read, ring, toggle, under};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, FILTER_FX_FILTERS as FILTERS, FILTER_QUALITIES, FilterBand, FilterFx, FilterFxShape, FilterMode, FilterRouting, FilterStyle, Param, filter_band as k, filter_param as param, filter_quality_name as quality_name, slope_name};
use daw_core::modulation::ModTarget;
use daw_core::synthesiser::FilterKind;
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

/// How far either side of 0 dB the display can show, and how far it does at first.
pub const RANGES: [f32; 5] = [6.0, 12.0, 24.0, 36.0, 48.0];
pub const RANGE: f32 = 24.0;
const HIT: f32 = 12.0;
/// The most a bell or shelf lifts or cuts.
const GAIN: f32 = 24.0;
const RATE: f32 = super::eq::RATE;
const N: usize = 200;

/// What a drag on the display holds.
#[derive(Clone, Copy, Debug)]
pub struct FilterGrab {
    band: usize,
    start: FilterFx,
    /// Ctrl dragging, across for the pan; a Ctrl-click that doesn't move picks the filter too.
    second: bool,
}

fn bit(i: usize) -> u8 {
    1 << i
}

/// Where the display draws: its size, the frequencies it shows and how far either side of
/// 0 dB it reaches.
#[derive(Clone, Copy, Debug)]
struct Area {
    w: f32,
    h: f32,
    v: FreqView,
    db: f32,
}

impl Area {
    fn of(s: &State, owner: Option<TrackId>, slot: usize, [w, h]: [f32; 2]) -> Area {
        Area { w, h, v: super::fx_view::view_at(s, owner, slot), db: s.filter_range }
    }

    fn x(self, f: f32) -> f32 {
        self.v.x(f, self.w)
    }

    fn freq(self, x: f32) -> f32 {
        self.v.f(x, self.w)
    }

    fn y(self, g: f32) -> f32 {
        self.h / 2.0 - g / self.db * (self.h / 2.0)
    }

    fn gain(self, y: f32) -> f32 {
        (self.h / 2.0 - y) / (self.h / 2.0) * self.db
    }
}

/// Where a filter's dot sits: its gain for a bell or shelf, its peak for the rest, from the
/// middle to the top.
fn dot(b: &FilterBand, a: Area) -> [f32; 2] {
    let y = if b.shape.has_gain() { b.gain_db } else { b.peak * a.db };
    [a.x(b.freq), a.y(y)]
}

fn hit(f: &FilterFx, at: [f32; 2], a: Area) -> Option<usize> {
    f.used().map(|(i, b)| (i, dot(b, a))).map(|(i, p)| (i, (p[0] - at[0]).hypot(p[1] - at[1]))).filter(|(_, d)| *d <= HIT * 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

fn freqs(a: Area) -> Vec<f32> {
    (0..=N).map(|i| a.freq(i as f32 / N as f32 * a.w)).collect()
}

fn line(gains: &[f32], freqs: &[f32], a: Area) -> Vec<[f32; 2]> {
    gains.iter().zip(freqs).map(|(g, &f)| [a.x(f), a.y(g.clamp(-a.db * 1.5, a.db * 1.2))]).collect()
}

/// The whole effect's response, the two channels averaged.
fn overall(f: &FilterFx, freqs: &[f32]) -> Vec<f32> {
    let (a, b) = (daw_dsp::filter_fx_response(f, RATE, freqs, 0), daw_dsp::filter_fx_response(f, RATE, freqs, 1));
    a.iter().zip(&b).map(|(x, y)| 0.5 * (x + y)).collect()
}

/// Whether the channels hear the filters differently, so each gets its own curve.
fn split(f: &FilterFx) -> bool {
    f.mode.split() || f.used().any(|(_, b)| b.on && b.pan.abs() > 1e-3) || f.input_pan.abs() > 1e-3 || f.output_pan.abs() > 1e-3
}

/// `f` as the modulation moves it now, when anything does.
fn modulated(f: &FilterFx, owner: Option<TrackId>, slot: usize) -> Option<FilterFx> {
    let mut b = Builtin::Filter(*f);
    let params: &[Param] = b.params();
    let mut moved = false;
    for (i, p) in params.iter().enumerate() {
        let by: f32 = fx_kit::rings(owner, slot, ModTarget::Param(i as u16)).iter().map(|r| r.2).sum();
        if by != 0.0
            && let Some(v) = b.get(i)
        {
            b.set(i, p.denormalise(p.normalise(v) + by));
            moved = true;
        }
    }
    match b {
        Builtin::Filter(m) if moved => Some(m),
        _ => None,
    }
}

fn shape(f: &FilterFx, live: Option<&FilterFx>, picked: u8, piano: bool, a: Area) -> Shape {
    let freqs = freqs(a);
    let mut sh = Shape::new();
    for (i, b) in f.used().filter(|(_, b)| b.on) {
        let c = fx_kit::band_color(i);
        let ch = if f.mode.split() { FilterFx::channel(i) } else { 0 };
        let pts = line(&daw_dsp::filter_fx_band_response(f, i, RATE, &freqs, ch), &freqs, a);
        if picked & bit(i) != 0 {
            sh = under(sh, &pts, a.h / 2.0, c.alpha(0.12));
        }
        sh = sh.stroke(pts, 1.0, c.alpha(if b.on { 0.55 } else { 0.25 }));
    }
    if split(f) {
        let colors = if f.mode == FilterMode::MidSide { [TEAL(), AMBER()] } else { [CYAN(), VIOLET()] };
        for (c, color) in colors.into_iter().enumerate() {
            sh = sh.stroke(line(&daw_dsp::filter_fx_response(f, RATE, &freqs, c), &freqs, a), 1.0, color.alpha(0.8));
        }
    }
    let all = line(&overall(f, &freqs), &freqs, a);
    sh = sh.stroke(all, 2.0, TEXT());
    if let Some(m) = live {
        sh = sh.stroke(line(&overall(m, &freqs), &freqs, a), 1.0, AMBER().alpha(0.9));
    }
    if piano {
        sh = fx_kit::piano(sh, a.v, [a.w, a.h]);
    }
    for (i, b) in f.used() {
        let p = dot(b, a);
        sh = circle(sh, p, 6.0, if b.on { fx_kit::band_color(i) } else { fg(0.3) });
        if picked & bit(i) != 0 {
            sh = ring(sh, p, 9.5, 2.0, TEXT().alpha(0.9));
        }
    }
    sh
}

/// How far modulation can take each filter's frequency: a bar across its dot and where it is now.
fn reach(f: &FilterFx, owner: Option<TrackId>, slot: usize, a: Area) -> Shape {
    let mut sh = Shape::new();
    let p = Builtin::Filter(*f).params()[param(0, k::FREQ)];
    for (i, b) in f.used() {
        let y = dot(b, a)[1];
        let norm = p.normalise(b.freq);
        for (j, (c, amount, live, bipolar)) in fx_kit::rings(owner, slot, ModTarget::Param(param(i, k::FREQ) as u16)).into_iter().enumerate() {
            let at = |n: f32| a.x(p.denormalise(n));
            let (lo, hi) = if bipolar { (norm - amount.abs(), norm + amount.abs()) } else { (norm.min(norm + amount), norm.max(norm + amount)) };
            let yy = y + 12.0 + 6.0 * j as f32;
            sh = sh.rect([at(lo), yy - 1.5, (at(hi) - at(lo)).max(1.0), 3.0], c.alpha(0.45));
            sh = circle(sh, [at(norm + live), yy], 3.5, c);
        }
    }
    sh
}

/// The selected filter's readout beside its dot.
fn readout(f: &FilterFx, i: usize, a: Area) -> El {
    let (w, h) = (a.w, a.h);
    let b = &f.filters[i];
    let [x, y] = dot(b, a);
    let what = if b.shape == FilterFxShape::Synth { b.kind.name() } else { b.shape.name() };
    let mut s = format!("{} {} · {}", i + 1, what, Builtin::Filter(*f).params()[param(i, k::FREQ)].format(b.freq));
    if b.shape.has_gain() {
        s.push_str(&format!(" · {:+.1} dB", b.gain_db));
    }
    s.push_str(&format!(" · peak {:.0}%", b.peak * 100.0));
    if b.shape != FilterFxShape::Synth {
        s.push_str(&format!(" · {} · {}", b.style.name(), slope_name(b.shape.slope(b.slope))));
    }
    let left = if x > w * 0.6 { (x - 16.0 - s.len() as f32 * 6.0).max(4.0) } else { x + 14.0 };
    let top = if y < h / 2.0 { y + 22.0 } else { y - 26.0 };
    fx_kit::tag(s, fx_kit::band_color(i), left, top.clamp(4.0, h - 24.0))
}

/// The shape a filter added at `at` takes: a notch low down, a high pass on the left, a low
/// pass on the right and a bell between.
fn shape_at(at: [f32; 2], Area { w, h, .. }: Area) -> FilterFxShape {
    if at[1] > h * 0.82 {
        FilterFxShape::Notch
    } else if at[0] < w / 3.0 {
        FilterFxShape::HighPass
    } else if at[0] > w * 2.0 / 3.0 {
        FilterFxShape::LowPass
    } else {
        FilterFxShape::Bell
    }
}

/// Add a filter where the pointer is, select it, and return it.
fn add_at(s: &mut State, owner: Option<TrackId>, slot: usize, at: [f32; 2], a: Area) -> Option<usize> {
    let mut next = read::<FilterFx>(s, owner, slot)?;
    let shape = shape_at(at, a);
    let freq = fx_kit::snap(a.freq(at[0]), s.fx_ui.filter_piano);
    let i = next.add(shape, freq)?;
    if shape == FilterFxShape::Bell {
        next.filters[i].gain_db = a.gain(at[1]).clamp(-GAIN, GAIN);
        if next.mode.split() {
            next.filters[i ^ 1].gain_db = next.filters[i].gain_db;
        }
    }
    change::<FilterFx>(s, owner, slot, "Add filter", Gesture::Step, |f| *f = next);
    s.filter_sel = Some(i);
    s.filter_picked = bit(i);
    Some(i)
}

/// Whether `at` is on the whole effect's curve.
fn on_curve(f: &FilterFx, at: [f32; 2], a: Area) -> bool {
    let g = overall(f, &[a.freq(at[0])])[0];
    (a.y(g.clamp(-a.db * 1.5, a.db * 1.2)) - at[1]).abs() < 6.0
}

/// Every filter picked with `i`, or `i` alone when it isn't one of them.
fn group_of(s: &State, i: usize) -> u8 {
    if s.filter_picked & bit(i) != 0 { s.filter_picked } else { bit(i) }
}

fn next_slope(b: &FilterBand, by: i32) -> u8 {
    let all = b.shape.slopes();
    if all.is_empty() {
        return b.slope;
    }
    let at = all.iter().position(|s| *s == b.shape.slope(b.slope)).unwrap_or(0) as i32;
    all[(at + by).clamp(0, all.len() as i32 - 1) as usize]
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let Some(f) = read::<FilterFx>(s, owner, slot) else { return };
    let size = Area::of(s, owner, slot, [d.w, d.h]);
    let m = tx.mods();
    match d.phase {
        Phase::Move if s.filter_rect.is_some() => {
            if let Some(r) = s.filter_rect.as_mut() {
                (r[2], r[3]) = (d.x.clamp(0.0, d.w), d.y.clamp(0.0, d.h));
            }
        }
        Phase::Up if s.filter_rect.is_some() => {
            let Some([x0, y0, x1, y1]) = s.filter_rect.take() else { return };
            if d.cancelled() {
                return;
            }
            let (l, r, t, b) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
            let mask = f.used().filter(|(_, b_)| {
                let [x, y] = dot(b_, size);
                (l..=r).contains(&x) && (t..=b).contains(&y)
            });
            s.filter_picked = mask.fold(0, |m, (i, _)| m | bit(i));
            s.filter_sel = (0..FILTERS).find(|&i| s.filter_picked & bit(i) != 0);
        }
        Phase::Down => {
            s.filter_grab = None;
            let at = [d.x, d.y];
            match hit(&f, at, size) {
                Some(i) if m.alt && fx_kit::second(m) => act(s, owner, slot, i, "next-shape"),
                Some(i) if m.alt && m.shift => act(s, owner, slot, i, "next-slope"),
                Some(i) if m.alt => act(s, owner, slot, i, "toggle"),
                Some(i) if m.shift => {
                    let from = s.filter_sel.unwrap_or(i);
                    let (a, b) = (from.min(i), from.max(i));
                    s.filter_picked = (a..=b).filter(|&k| f.filters[k].used).fold(0, |m, k| m | bit(k));
                    s.filter_sel = Some(i);
                }
                Some(i) if fx_kit::second(m) => {
                    s.filter_grab = Some(FilterGrab { band: i, start: f, second: true });
                    change::<FilterFx>(s, owner, slot, "Filter slope and pan", Gesture::Begin, |_| {});
                }
                Some(i) => {
                    if s.filter_picked & bit(i) == 0 {
                        s.filter_picked = bit(i);
                    }
                    s.filter_sel = Some(i);
                    s.filter_grab = Some(FilterGrab { band: i, start: f, second: false });
                    change::<FilterFx>(s, owner, slot, "Move filter", Gesture::Begin, |_| {});
                }
                None if crate::kit::double(d.clicks) => {
                    add_at(s, owner, slot, at, size);
                }
                None if on_curve(&f, at, size) => {
                    if let Some(i) = add_at(s, owner, slot, at, size)
                        && let Some(f) = read::<FilterFx>(s, owner, slot)
                    {
                        s.filter_grab = Some(FilterGrab { band: i, start: f, second: false });
                        change::<FilterFx>(s, owner, slot, "Move filter", Gesture::Begin, |_| {});
                    }
                }
                None => {
                    s.filter_sel = None;
                    s.filter_picked = 0;
                    s.filter_rect = Some([d.x, d.y, d.x, d.y]);
                }
            }
        }
        Phase::Move => {
            let Some(g) = s.filter_grab else { return };
            let fine = if m.shift { 0.15 } else { 1.0 };
            let (dx, dy) = (d.dx * fine, d.dy * fine);
            let group = group_of(s, g.band) | bit(g.band);
            let (start, piano, Area { w, h, v, db }) = (g.start, s.fx_ui.filter_piano, size);
            let lead = start.filters[g.band];
            change::<FilterFx>(s, owner, slot, if g.second { "Filter pan" } else { "Move filter" }, Gesture::Update, |f| {
                *f = start;
                let ratio = fx_kit::snap(v.shift(lead.freq, dx, w), piano) / lead.freq.max(1.0);
                let by = -dy / (h / 2.0);
                for (i, b) in f.filters.iter_mut().enumerate().filter(|(i, b)| group & bit(*i) != 0 && b.used) {
                    let from = start.filters[i];
                    if g.second {
                        b.pan = (from.pan + dx / 150.0).clamp(-1.0, 1.0);
                    } else if b.shape.has_gain() {
                        (b.freq, b.gain_db) = ((from.freq * ratio).clamp(20.0, 20_000.0), (from.gain_db + by * db).clamp(-GAIN, GAIN));
                    } else {
                        (b.freq, b.peak) = ((from.freq * ratio).clamp(20.0, 20_000.0), (from.peak + by).clamp(0.0, 1.0));
                    }
                }
            });
        }
        Phase::Up => {
            let Some(g) = s.filter_grab.take() else { return };
            let still = d.dx.abs().max(d.dy.abs()) < 3.0;
            let gesture = if d.cancelled() || (g.second && still) { Gesture::Cancel } else { Gesture::Commit };
            change::<FilterFx>(s, owner, slot, if g.second { "Filter pan" } else { "Move filter" }, gesture, |_| {});
            if g.second && still && !d.cancelled() {
                s.filter_picked = (s.filter_picked | s.filter_sel.map_or(0, bit)) ^ bit(g.band);
                s.filter_sel = if s.filter_picked & bit(g.band) != 0 { Some(g.band) } else { (0..FILTERS).find(|&k| s.filter_picked & bit(k) != 0) };
            }
        }
    }
}

fn wheel(s: &mut State, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(f) = read::<FilterFx>(s, owner, slot) else { return false };
    let size = Area::of(s, owner, slot, [s.fx_ui.fx_lives.size.get()[0], display_h(s)]);
    let Some(i) = hit(&f, [e.x, e.y], size).or(s.filter_sel.filter(|&i| f.filters[i].used)) else { return false };
    let group = group_of(s, i);
    s.filter_sel = Some(i);
    s.filter_picked = group;
    if fx_kit::second(e.mods) {
        let by = e.dy * if e.mods.shift { 0.0005 } else { 0.003 };
        change::<FilterFx>(s, owner, slot, "Filter peak", Gesture::Step, |f| {
            for k in (0..FILTERS).filter(|&k| group & bit(k) != 0) {
                f.filters[k].peak = (f.filters[k].peak + by).clamp(0.0, 1.0);
            }
        });
    } else {
        let step = if e.dy > 0.0 { 1 } else if e.dy < 0.0 { -1 } else { 0 };
        change::<FilterFx>(s, owner, slot, "Filter slope", Gesture::Step, |f| {
            for k in (0..FILTERS).filter(|&k| group & bit(k) != 0) {
                let slope = next_slope(&f.filters[k], step);
                f.filters[k].slope = slope;
            }
        });
    }
    true
}

fn key(s: &mut State, e: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let Some(f) = read::<FilterFx>(s, owner, slot) else { return false };
    match e.key {
        Key::Delete | Key::Backspace => {
            let Some(i) = s.filter_sel else { return false };
            act(s, owner, slot, i, "delete");
            true
        }
        Key::Tab => {
            let used: Vec<usize> = f.used().map(|(i, _)| i).collect();
            if used.is_empty() {
                return false;
            }
            let at = s.filter_sel.and_then(|i| used.iter().position(|&k| k == i));
            let next = match (at, e.mods.shift) {
                (Some(a), false) => used[(a + 1) % used.len()],
                (Some(a), true) => used[(a + used.len() - 1) % used.len()],
                (None, _) => used[0],
            };
            s.filter_sel = Some(next);
            s.filter_picked = bit(next);
            true
        }
        _ => false,
    }
}

/// Do `id` to filter `i`, and the filters picked with it for the ones that act on several.
fn act(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, id: &str) {
    let group = group_of(s, i);
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let n: usize = n.parse().unwrap_or(0);
    let each = |f: &mut FilterFx, op: &dyn Fn(&mut FilterBand)| {
        for (k, b) in f.filters.iter_mut().enumerate() {
            if group & bit(k) != 0 && b.used {
                op(b);
            }
        }
    };
    match what {
        "shape" => change::<FilterFx>(s, owner, slot, "Filter shape", Gesture::Step, |f| {
            let shape = FilterFxShape::ALL[n.min(FilterFxShape::ALL.len() - 1)];
            each(f, &|b| (b.shape, b.slope) = (shape, shape.slope(b.slope)));
        }),
        "next-shape" => change::<FilterFx>(s, owner, slot, "Filter shape", Gesture::Step, |f| {
            each(f, &|b| {
                let at = FilterFxShape::ALL.iter().position(|x| *x == b.shape).unwrap_or(0);
                b.shape = FilterFxShape::ALL[(at + 1) % FilterFxShape::ALL.len()];
                b.slope = b.shape.slope(b.slope);
            })
        }),
        "style" => change::<FilterFx>(s, owner, slot, "Filter style", Gesture::Step, |f| each(f, &|b| b.style = FilterStyle::ALL[n.min(FilterStyle::ALL.len() - 1)])),
        "slope" => change::<FilterFx>(s, owner, slot, "Filter slope", Gesture::Step, |f| each(f, &|b| b.slope = b.shape.slope(n as u8))),
        "next-slope" => change::<FilterFx>(s, owner, slot, "Filter slope", Gesture::Step, |f| {
            each(f, &|b| {
                let all = b.shape.slopes();
                let at = all.iter().position(|x| *x == b.shape.slope(b.slope)).unwrap_or(0);
                if !all.is_empty() {
                    b.slope = all[(at + 1) % all.len()];
                }
            })
        }),
        "kind" => change::<FilterFx>(s, owner, slot, "Filter type", Gesture::Step, |f| each(f, &|b| b.kind = FilterKind::ALL[n.min(FilterKind::ALL.len() - 1)])),
        "toggle" => {
            let on = !read::<FilterFx>(s, owner, slot).is_some_and(|f| f.filters[i].on);
            change::<FilterFx>(s, owner, slot, "Filter on", Gesture::Step, |f| each(f, &|b| b.on = on));
        }
        "delete" => {
            change::<FilterFx>(s, owner, slot, "Delete filter", Gesture::Step, |f| {
                for k in (0..FILTERS).filter(|&k| group & bit(k) != 0) {
                    f.remove(k);
                }
            });
            s.filter_sel = None;
            s.filter_picked = 0;
        }
        _ => {}
    }
}

fn menu_items<T: Copy + PartialEq>(all: &[T], what: &str, name: fn(T) -> &'static str, current: T) -> PopupMenu {
    all.iter().enumerate().fold(PopupMenu::new(), |m, (n, v)| m.item(PopupItem::new(format!("{what}:{n}"), name(*v)).checked(*v == current)))
}

fn menu_at(s: &mut State, tx: &mut Tx, at: rune_ui::PointerPress, owner: Option<TrackId>, slot: usize, i: usize) {
    let Some(f) = read::<FilterFx>(s, owner, slot) else { return };
    let b = f.filters[i];
    let slopes = b.shape.slopes().iter().fold(PopupMenu::new(), |m, sl| m.item(PopupItem::new(format!("slope:{sl}"), slope_name(*sl)).checked(b.shape.slope(b.slope) == *sl)));
    let mut menu = PopupMenu::new().submenu("Shape", menu_items(&FilterFxShape::ALL, "shape", FilterFxShape::name, b.shape));
    if b.shape == FilterFxShape::Synth {
        menu = menu.submenu("Type", menu_items(&FilterKind::ALL, "kind", FilterKind::name, b.kind));
    } else {
        menu = menu.submenu("Style", menu_items(&FilterStyle::ALL, "style", FilterStyle::name, b.style)).submenu("Slope", slopes);
    }
    let menu = menu.separator().item(PopupItem::new("toggle", if b.on { "Disable filter" } else { "Enable filter" })).item(PopupItem::new("delete", "Delete filter"));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            act(s, owner, slot, i, id);
        }
    });
}

/// The frequency parameter of the filter nearest across to where a modulation source was
/// dropped.
fn drop_target(b: &Builtin, v: FreqView, at: [f32; 2], [w, _]: [f32; 2]) -> Option<usize> {
    let Builtin::Filter(f) = b else { return None };
    let i = f.used().map(|(i, b)| (i, (v.x(b.freq, w) - at[0]).abs())).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)?;
    Some(param(i, k::FREQ))
}

/// Boxes for the filters as the routing joins them, numbered and in their colours.
fn diagram(f: &FilterFx) -> El {
    const BW: f32 = 18.0;
    const BH: f32 = 13.0;
    const GAP: f32 = 7.0;
    let (w, h) = (150.0, 64.0);
    let mut sh = Shape::new();
    let mut labels = Vec::new();
    let lanes: &[usize] = if f.mode.split() { &[0, 1] } else { &[0] };
    let lane_h = h / lanes.len() as f32;
    for &c in lanes {
        let (order, n) = f.chain(c);
        let (groups, k, series) = f.running_routing().groups(n);
        let top = lane_h * c as f32;
        let mid = top + lane_h / 2.0;
        sh = sh.rect([4.0, mid - 0.5, w - 8.0, 1.0], fg(0.18));
        let mut at = 0;
        let place = |col: usize, row: usize, rows: usize, cols: usize| {
            let x = w / 2.0 + (col as f32 - (cols as f32 - 1.0) / 2.0) * (BW + GAP);
            let y = mid + (row as f32 - (rows as f32 - 1.0) / 2.0) * (BH + 4.0).min(lane_h / rows.max(1) as f32);
            [x, y]
        };
        let most = groups[..k].iter().copied().max().unwrap_or(1);
        for (j, &size) in groups[..k].iter().enumerate() {
            for (r, &i) in order[at..at + size].iter().enumerate() {
                let [x, y] = if series { place(j, r, size, k) } else { place(r, j, k, most) };
                let color = if f.filters[i].on { fx_kit::band_color(i) } else { fg(0.3) };
                sh = sh.rounded_rect([x - BW / 2.0, y - BH / 2.0, BW, BH], 3.0, color.alpha(0.85));
                labels.push(text(format!("{}", i + 1)).font(TINY).color(WELL()).absolute(x - 3.0, y - 7.0));
            }
            at += size;
        }
        if f.mode.split() {
            let name = match (f.mode, c) {
                (FilterMode::MidSide, 0) => "M",
                (FilterMode::MidSide, _) => "S",
                (_, 0) => "L",
                _ => "R",
            };
            labels.push(text(name).font(TINY).color(GHOST()).absolute(2.0, mid - 7.0));
        }
    }
    el().w(w).h(h).radius(6.0).fill(WELL().alpha(0.6)).child(canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h)).children(labels)
}

fn routing_card(owner: Option<TrackId>, slot: usize, f: &FilterFx) -> El {
    let choices = FilterRouting::choices(f.count(), f.mode.split());
    let current = if choices.contains(&f.routing) { f.routing } else { FilterRouting::Serial };
    let routing = fx_kit::choices(&format!("filter-routing-{slot}"), routing_names(choices), choices.iter().position(|r| *r == current).unwrap_or(0), None, move |s: &mut State, n| {
        let Some(f) = read::<FilterFx>(s, owner, slot) else { return };
        let choices = FilterRouting::choices(f.count(), f.mode.split());
        if let Some(&r) = choices.get(n) {
            change::<FilterFx>(s, owner, slot, "Filter routing", Gesture::Step, |f| f.routing = r);
        }
    });
    let mode = picker(&format!("filter-mode-{slot}"), &FilterMode::ALL, FilterMode::name, f.mode, None, move |s: &mut State, v| change::<FilterFx>(s, owner, slot, "Filter mode", Gesture::Step, |f| f.mode = v));
    group("Routing", [diagram(f), col().gap(5.0).child(routing).child(mode)])
}

/// The names of `choices`, as the routing picker lists them.
fn routing_names(choices: &[FilterRouting]) -> &'static [&'static str] {
    const ALL: [&str; 6] = [FilterRouting::ALL[0].name(), FilterRouting::ALL[1].name(), FilterRouting::ALL[2].name(), FilterRouting::ALL[3].name(), FilterRouting::ALL[4].name(), FilterRouting::ALL[5].name()];
    &ALL[..choices.len()]
}

/// The pickers and switches for filter `i`.
fn band_controls(owner: Option<TrackId>, slot: usize, i: usize, b: &FilterBand) -> El {
    let c = fx_kit::band_color(i);
    let pick = move |what: &'static str| move |s: &mut State, n: usize| act_one(s, owner, slot, i, what, n);
    let shape = fx_kit::choices(&format!("filter-shape-{slot}-{i}"), &SHAPE_NAMES, FilterFxShape::ALL.iter().position(|x| *x == b.shape).unwrap_or(0), Some(c), pick("shape"));
    let mut pickers = col().gap(5.0).child(shape);
    if b.shape == FilterFxShape::Synth {
        pickers = pickers.child(picker(&format!("filter-kind-{slot}-{i}"), &FilterKind::ALL, FilterKind::name, b.kind, Some(c), move |s: &mut State, v| change::<FilterFx>(s, owner, slot, "Filter type", Gesture::Step, |f| f.filters[i].kind = v)));
    } else {
        pickers = pickers.child(picker(&format!("filter-style-{slot}-{i}"), &FilterStyle::ALL, FilterStyle::name, b.style, Some(c), move |s: &mut State, v| change::<FilterFx>(s, owner, slot, "Filter style", Gesture::Step, |f| f.filters[i].style = v)));
        let slopes = b.shape.slopes();
        let at = slopes.iter().position(|x| *x == b.shape.slope(b.slope)).unwrap_or(0);
        pickers = pickers.child(fx_kit::choices(&format!("filter-slope-{slot}-{i}"), &SLOPE_NAMES[4 - slopes.len()..], at, None, move |s: &mut State, n| {
            change::<FilterFx>(s, owner, slot, "Filter slope", Gesture::Step, |f| {
                let all = f.filters[i].shape.slopes();
                if let Some(&sl) = all.get(n) {
                    f.filters[i].slope = sl;
                }
            })
        }));
    }
    pickers
}

const SHAPE_NAMES: [&str; 9] = ["Low pass", "High pass", "Band pass", "Bell", "Low shelf", "High shelf", "Notch", "All pass", "Synth type"];
const SLOPE_NAMES: [&str; 4] = ["6 dB/oct", "12 dB/oct", "24 dB/oct", "48 dB/oct"];

fn act_one(s: &mut State, owner: Option<TrackId>, slot: usize, i: usize, what: &str, n: usize) {
    s.filter_sel = Some(i);
    s.filter_picked = bit(i);
    act(s, owner, slot, i, &format!("{what}:{n}"));
}

/// The dials for filter `i`, by what its shape and the mode use.
fn band_dials(f: &FilterFx, i: usize) -> Vec<usize> {
    let b = &f.filters[i];
    let mut out = vec![param(i, k::FREQ), param(i, k::PEAK)];
    if b.shape.has_gain() {
        out.push(param(i, k::GAIN));
    }
    if b.shape == FilterFxShape::Synth {
        out.push(param(i, k::VAR));
    }
    out.push(param(i, k::DRIVE));
    if !f.mode.split() {
        out.push(param(i, k::PAN));
    }
    out.extend([param(i, k::DELAY), param(i, k::LEVEL)]);
    if !f.mode.split() {
        out.push(param(i, k::OUT_PAN));
    }
    out
}

fn band_card(owner: Option<TrackId>, slot: usize, b: &Builtin, f: &FilterFx, i: usize) -> El {
    let band = f.filters[i];
    let c = fx_kit::band_color(i);
    let on = toggle(&format!("filter-on-{slot}"), "On", band.on, c, "Turn this filter on or off (Alt-click its dot)", move |s: &mut State| act_one(s, owner, slot, i, "toggle", 0));
    let step = |by: i32, label: &str, help: &str| {
        let used: Vec<usize> = f.used().map(|(k, _)| k).collect();
        let at = used.iter().position(|&k| k == i).unwrap_or(0) as i32;
        let to = used[(at + by).rem_euclid(used.len() as i32) as usize];
        fx_kit::action(&format!("filter-step-{by}-{slot}"), label, help, 44.0).on_press(move |s: &mut State| {
            s.filter_sel = Some(to);
            s.filter_picked = bit(to);
        })
    };
    let remove = fx_kit::action(&format!("filter-remove-{slot}"), "Remove", "Remove this filter (Delete)", 92.0).on_press(move |s: &mut State| act_one(s, owner, slot, i, "delete", 0));
    let nav = col().gap(5.0).child(on).child(row().gap(4.0).child(step(-1, "‹", "The filter before")).child(step(1, "›", "The next filter"))).child(remove);
    group(&format!("Filter {}", i + 1), [band_controls(owner, slot, i, &band), nav].into_iter().chain(knobs_in(owner, slot, b, band_dials(f, i), c)))
}

fn output_card(owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    group("Output", knobs_in(owner, slot, b, [1, 2, 3, 4, 0, 5], TEAL()))
}

fn filter_bar(s: &State, owner: Option<TrackId>, slot: usize, f: &FilterFx) -> El {
    let flip = |key: &str, label: &'static str, on: bool, help: &str, op: fn(&mut FilterFx)| toggle(&format!("filter-{key}-{slot}"), label, on, TEAL(), help, move |s: &mut State| change::<FilterFx>(s, owner, slot, label, Gesture::Step, op));
    let piano = toggle(&format!("filter-piano-{slot}"), "Piano", s.fx_ui.filter_piano, TEAL(), "Show a keyboard along the display, and move filters from note to note", |s: &mut State| s.fx_ui.filter_piano = !s.fx_ui.filter_piano);
    let quality = f.high_quality.then(|| {
        picker(&format!("filter-quality-{slot}"), &FILTER_QUALITIES, quality_name, f.quality, None, move |s: &mut State, q| change::<FilterFx>(s, owner, slot, "Quality", Gesture::Step, |f| f.quality = q))
            .help("How many times the rate high quality runs the filters at: more is cleaner when driven hard, and costs more and delays the sound longer")
    });
    let range = fx_kit::range_picker("filter-range", &RANGES, s.filter_range, |s: &mut State, r| s.filter_range = r);
    fx_kit::bar(
        [
            flip("compact", "Compact", f.compact, "One or two filters with big dials", |f| f.set_compact(!f.compact)),
            flip("hq", "High quality", f.high_quality, "Run the filters at a higher rate, for less aliasing as they're driven", |f| f.high_quality = !f.high_quality),
        ]
        .into_iter()
        .chain(quality)
        .chain([flip("mute", "Auto mute", f.auto_mute, "Quieten filters singing by themselves once the input has been silent a moment", |f| f.auto_mute = !f.auto_mute), range, piano]),
        [fx_kit::analyser_menu(s, false)],
    )
}

/// The compact view's card for filter `i`, or a button adding the second filter.
fn compact_card(owner: Option<TrackId>, slot: usize, b: &Builtin, f: &FilterFx, i: Option<usize>) -> El {
    let Some(i) = i else {
        let add = fx_kit::action(&format!("filter-add-{slot}"), "Add a filter", "A second filter, after the first or beside it", 120.0).on_press(move |s: &mut State| {
            let Some(mut f) = read::<FilterFx>(s, owner, slot) else { return };
            if let Some(i) = f.add(FilterFxShape::HighPass, 120.0) {
                change::<FilterFx>(s, owner, slot, "Add filter", Gesture::Step, |x| *x = f);
                s.filter_sel = Some(i);
                s.filter_picked = bit(i);
            }
        });
        return group("Filter 2", [add]);
    };
    let band = f.filters[i];
    let c = fx_kit::band_color(i);
    let on = toggle(&format!("filter-on-{slot}-{i}"), "On", band.on, c, "Turn this filter on or off", move |s: &mut State| act_one(s, owner, slot, i, "toggle", 0));
    let mut side = col().gap(5.0).child(on);
    if f.count() > 1 {
        side = side.child(fx_kit::action(&format!("filter-remove-{slot}-{i}"), "Remove", "Remove this filter", 92.0).on_press(move |s: &mut State| act_one(s, owner, slot, i, "delete", 0)));
    }
    let mut dials = vec![param(i, k::FREQ), param(i, k::PEAK)];
    if band.shape.has_gain() {
        dials.push(param(i, k::GAIN));
    }
    dials.extend([param(i, k::DRIVE), param(i, k::PAN)]);
    group(&format!("Filter {}", i + 1), [band_controls(owner, slot, i, &band), side].into_iter().chain(knobs_in(owner, slot, b, dials, c)))
}

fn compact_cards(owner: Option<TrackId>, slot: usize, b: &Builtin, f: &FilterFx) -> El {
    let used: Vec<usize> = f.used().map(|(i, _)| i).collect();
    let mut cards = vec![compact_card(owner, slot, b, f, used.first().copied())];
    cards.push(compact_card(owner, slot, b, f, used.get(1).copied()));
    if used.len() > 1 {
        let serial = f.routing != FilterRouting::Parallel;
        let pick = crate::kit::segmented(&[(true, "Serial"), (false, "Parallel")], serial, |s: &mut State, serial| {
            if let Some((owner, slot, _)) = super::fx_view::focused(s) {
                change::<FilterFx>(s, owner, slot, "Filter routing", Gesture::Step, |f| f.routing = if serial { FilterRouting::Serial } else { FilterRouting::Parallel });
            }
        });
        cards.push(group("Routing", [pick]));
    }
    cards.push(group("Output", knobs_in(owner, slot, b, [0, 3], TEAL())));
    controls(cards)
}

const HINT: &str = "Double-click to add a filter, or drag the curve · drag a dot for frequency and peak or gain, Shift for fine, Ctrl across for pan · scroll for slope, Ctrl for peak · Ctrl-click, Shift-click or drag a box to pick several · Alt-click turns one off, Ctrl+Alt-click changes its shape, Alt+Shift-click its slope · right-click for more · drop a modulation source on a dot to move its frequency · drag the frequency scale to zoom";

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, f: &FilterFx) -> El {
    let Some(b) = s.chain(owner).get(slot).and_then(|x| x.builtin) else { return el() };
    let [w, _] = s.fx_ui.fx_lives.size.get();
    let w = w.max(200.0);
    let h = display_h(s);
    let sel = s.filter_sel.filter(|&i| i < FILTERS && f.filters[i].used);
    let picked = s.filter_picked & f.used().fold(0, |m, (i, _)| m | bit(i)) | sel.map_or(0, bit);
    let live = modulated(f, owner, slot);
    let a = Area::of(s, owner, slot, [w, h]);
    let rect = s.filter_rect.map(|[x0, y0, x1, y1]| el().absolute(x0.min(x1), y0.min(y1)).size((x1 - x0).abs(), (y1 - y0).abs()).radius(3.0).fill(TEXT().alpha(0.06)).border(1.0, TEXT().alpha(0.4)));
    let mut layers = vec![
        canvas(shape(f, live.as_ref(), picked, s.fx_ui.filter_piano, a).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
        canvas(reach(f, owner, slot, a).view_box(w, h)).absolute(0.0, 0.0).size(w, h),
    ];
    layers.extend(sel.map(|i| readout(f, i, a)));
    layers.extend(rect);
    layers.push(fx_kit::zoom_strip::<State>(owner, slot, [w, h - fx_kit::ZOOM_H - if s.fx_ui.filter_piano { fx_kit::PIANO_H } else { 0.0 }]));
    let shown = display_in(s, "fx-display", [w, h], a.v, a.db, (a.db / 2.0).min(12.0), layers)
        .help(HINT)
        .focusable(true)
        .cursor(if s.filter_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair })
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| wheel(s, &e, owner, slot))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let Some(f) = read::<FilterFx>(s, owner, slot) else { return };
            if let Some(i) = hit(&f, [p.x, p.y], Area::of(s, owner, slot, [p.w, p.h])) {
                if s.filter_picked & bit(i) == 0 {
                    s.filter_picked = bit(i);
                }
                s.filter_sel = Some(i);
                menu_at(s, tx, p.window(), owner, slot, i);
            }
        })
        .mod_drops_in::<State>(owner, slot, drop_target);
    let cards = if f.compact {
        compact_cards(owner, slot, &b, f)
    } else {
        let band = match sel {
            Some(i) => band_card(owner, slot, &b, f, i),
            None => fx_kit::no_band("Double-click the display to add a filter, or click a dot to pick one"),
        };
        controls([routing_card(owner, slot, f), band, output_card(owner, slot, &b)])
    };
    editor(s, owner, slot, shown, filter_bar(s, owner, slot, f), cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Filter");
        (s, id)
    }

    #[test]
    fn filters_are_added_by_where_they_land_shaped_and_removed() {
        let (mut s, id) = scene();
        let size = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        assert_eq!(shape_at([50.0, 80.0], size), FilterFxShape::HighPass);
        assert_eq!(shape_at([850.0, 80.0], size), FilterFxShape::LowPass);
        assert_eq!(shape_at([450.0, 190.0], size), FilterFxShape::Notch);
        let i = add_at(&mut s, id, 0, [450.0, 40.0], size).unwrap();
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        assert_eq!((f.count(), f.filters[i].shape), (2, FilterFxShape::Bell));
        assert!(f.filters[i].gain_db > 6.0, "a bell added high up lifts");
        act(&mut s, id, 0, i, "shape:6");
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().filters[i].shape, FilterFxShape::Notch);
        act(&mut s, id, 0, i, "next-slope");
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().filters[i].slope, 24);
        let del = KeyEvent { key: Key::Delete, mods: rune_ui::Mods::default() };
        assert!(key(&mut s, &del, id, 0));
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().count(), 1);
    }

    #[test]
    fn the_range_and_zoom_move_the_dots_and_the_rate_is_a_setting() {
        let (mut s, id) = scene();
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        let b = FilterBand { shape: FilterFxShape::Bell, gain_db: 12.0, freq: 1000.0, ..f.filters[0] };
        let full = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        assert_eq!(dot(&b, full)[1], 50.0);
        assert_eq!(dot(&b, Area { db: 12.0, ..full })[1], 0.0, "a narrower range puts 12 dB at the top");
        let near = Area { v: FreqView::around(1000.0, 0.5, 2.0), ..full };
        assert!((dot(&b, near)[0] - 450.0).abs() < 1.0, "zoomed in around 1 kHz, it sits in the middle");
        assert_eq!(hit(&f, dot(&f.filters[0], near), near), Some(0));
        s.filter_range = 48.0;
        assert_eq!(Area::of(&s, id, 0, [900.0, 200.0]).db, 48.0);
        let mut b = Builtin::Filter(f);
        let k = b.settings().iter().position(|x| x.name == "Quality").unwrap();
        b.set_setting(k, 3);
        let Builtin::Filter(f) = b else { unreachable!() };
        assert_eq!(f.quality, daw_core::fx::Oversampling::X16);
        assert_eq!(quality_name(f.quality), "16x");
    }

    #[test]
    fn picked_filters_change_together() {
        let (mut s, id) = scene();
        let size = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        add_at(&mut s, id, 0, [100.0, 80.0], size);
        s.filter_picked = 0b11;
        act(&mut s, id, 0, 0, "style:0");
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        assert!(f.filters[0].style == FilterStyle::Clean && f.filters[1].style == FilterStyle::Clean);
        let dials = band_dials(&f, 0);
        assert!(dials.contains(&param(0, k::PAN)) && !dials.contains(&param(0, k::GAIN)));
        assert!(drop_target(&Builtin::Filter(f), size.v, dot(&f.filters[1], size), [size.w, size.h]) == Some(param(1, k::FREQ)));
    }
}
