//! The parts every effect editor is built from, so they look and behave alike: typed access
//! to a slot's settings, the frequency display, wells, knobs and knob groups, pickers, toggles,
//! band headers and band menus, and the sidechain picker.

use super::instrument::knob;
use crate::app::State;
use crate::kit::{Gesture, NumberRange, chip, text_button};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{self, Builtin, DynBand, EqBand, Param, Placement};
use daw_engine::{WATCH_HIGH, WATCH_LOW};
use rune_ui::{Color, Cursor, Drag, El, ElementShader, Phase, PopupItem, PopupMenu, Shape, ShaderSpec, ShaderUniforms, Tx, canvas, col, el, row, text};

/// The gain change meters' full scale, in dB.
pub const CHANGE_DB: f32 = 24.0;

/// How tall the editors' displays are.
pub const H: f32 = 196.0;

/// One kind of built-in's settings, read from and written to a [`Builtin`].
pub trait Settings: Copy + 'static {
    fn of(b: &Builtin) -> Option<Self>;
    fn of_mut(b: &mut Builtin) -> Option<&mut Self>;
}

macro_rules! settings {
    ($($variant:ident),*) => {$(
        impl Settings for fx::$variant {
            fn of(b: &Builtin) -> Option<Self> {
                match b {
                    Builtin::$variant(x) => Some(*x),
                    _ => None,
                }
            }

            fn of_mut(b: &mut Builtin) -> Option<&mut Self> {
                match b {
                    Builtin::$variant(x) => Some(x),
                    _ => None,
                }
            }
        }
    )*};
}

settings!(Eq, Multiband, Compressor, Gate, Limiter, Saturation, Delay, Reverb, DeEsser);

/// The settings of the built-in in a chain's slot, when it is that kind.
pub fn read<T: Settings>(s: &State, owner: Option<TrackId>, slot: usize) -> Option<T> {
    T::of(s.chain(owner).get(slot)?.builtin.as_ref()?)
}

/// Change the settings of the built-in in a chain's slot, when it is that kind.
pub fn change<T: Settings>(s: &mut State, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut T)) {
    s.change_builtin(owner, slot, label, g, |b| {
        if let Some(x) = T::of_mut(b) {
            f(x);
        }
    });
}

/// A button naming the current choice that opens a menu of them all.
pub fn picker<T: Copy + PartialEq + 'static>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, pick: impl Fn(&mut State, T) + Clone + 'static) -> El {
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    let anchor = key.to_string();
    text_button(key, name(current), color).on_press_tx(move |_: &mut State, tx: &mut Tx| {
        let menu = PopupMenu::picker(all.iter().enumerate().map(|(i, v)| (i.to_string(), name(*v))), &at.to_string());
        let pick = pick.clone();
        tx.popup_menu(menu, anchor.clone(), move |s: &mut State, picked, _| {
            if let Some(v) = picked.and_then(|p| p.parse::<usize>().ok()).and_then(|i| all.get(i)) {
                pick(s, *v);
            }
        });
    })
}

/// Which handle a press at a point in an area of a size picks up.
pub type Hit = fn(&Builtin, [f32; 2], [f32; 2]) -> Option<u8>;
/// Set a built-in, as it was when the drag began, for a handle moved by an offset within an
/// area of a size, from where it was picked up, finely with Shift.
pub type Apply = fn(&mut Builtin, u8, [f32; 2], [f32; 2], [f32; 2], bool);

/// Drag a handle of a built-in's display: one undo step per drag.
#[allow(clippy::too_many_arguments)]
pub fn grab(s: &mut State, d: &Drag, tx: &Tx, owner: Option<TrackId>, slot: usize, label: &'static str, hit: Hit, apply: Apply) {
    match d.phase {
        Phase::Down => {
            let Some(b) = s.chain(owner).get(slot).and_then(|x| x.builtin) else { return };
            let Some(h) = hit(&b, [d.start_x, d.start_y], [d.w, d.h]) else { return };
            s.fx_grab = Some((h, b));
            s.change_builtin(owner, slot, label, Gesture::Begin, |_| {});
        }
        Phase::Move => {
            let Some((h, start)) = s.fx_grab else { return };
            let fine = tx.mods().shift;
            let k = if fine { 0.15 } else { 1.0 };
            let (from, by, size) = ([d.start_x, d.start_y], [d.dx * k, d.dy * k], [d.w, d.h]);
            s.change_builtin(owner, slot, label, Gesture::Update, |b| {
                *b = start;
                apply(b, h, from, by, size, fine);
            });
        }
        Phase::Up => {
            if s.fx_grab.take().is_some() {
                s.change_builtin(owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

/// Which part of a band's region on a frequency display a point is over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Body,
    Low,
    High,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Body, Part::Low, Part::High];

    /// Arrows over a band's edges, a hand over its body.
    pub fn cursor(self, held: bool) -> Cursor {
        match self {
            Part::Low | Part::High => Cursor::ResizeEw,
            Part::Body if held => Cursor::Grabbing,
            Part::Body => Cursor::Grab,
        }
    }
}

/// How near an edge counts as on it.
const EDGE: f32 = 5.0;

/// The part of the region from `low` to `high` Hz under `x` on a display `w` wide.
pub fn region_hit(low: f32, high: f32, x: f32, w: f32) -> Option<Part> {
    let (lo, hi) = (freq_x(low, w), freq_x(high, w));
    if (x - lo).abs() <= EDGE {
        Some(Part::Low)
    } else if (x - hi).abs() <= EDGE {
        Some(Part::High)
    } else if x > lo && x < hi {
        Some(Part::Body)
    } else {
        None
    }
}

/// A band's region moved by a drag of `dx` from where it started: the body slides both edges,
/// an edge moves alone and stays clear of the other.
pub fn region_drag(part: Part, low: f32, high: f32, dx: f32, w: f32) -> (f32, f32) {
    let shift = |f: f32| x_freq(freq_x(f, w) + dx, w);
    match part {
        Part::Body => {
            let k = (shift(low) / low).clamp(10.0 / low, 30_000.0 / high);
            (low * k, high * k)
        }
        Part::Low => (shift(low).min(high / 1.05), high),
        Part::High => (low, shift(high).max(low * 1.05)),
    }
}

/// A band's region over a frequency display: a wash, its edges and a dashed line at `level`.
pub fn region_shape(sh: Shape, low: f32, high: f32, level: f32, color: Color, selected: bool, [w, h]: [f32; 2]) -> Shape {
    let (lo, hi) = (freq_x(low, w), freq_x(high, w));
    let mut sh = sh
        .rect([lo, 0.0, hi - lo, h], color.alpha(if selected { 0.13 } else { 0.06 }))
        .rect([lo - 1.0, 0.0, 2.0, h], color.alpha(if selected { 0.9 } else { 0.5 }))
        .rect([hi - 1.0, 0.0, 2.0, h], color.alpha(if selected { 0.9 } else { 0.5 }));
    let mut x = lo + 2.0;
    while x < hi - 2.0 {
        sh = sh.rect([x, level - 0.75, (hi - 2.0 - x).min(6.0), 1.5], color.alpha(0.85));
        x += 10.0;
    }
    circle(sh, [(lo + hi) / 2.0, level], if selected { 7.0 } else { 5.5 }, color)
}

/// Bars from a display's 0 dB line showing a gain change live, down or up, across a region.
pub fn change_bars(s: &State, meter: usize, lo: f32, hi: f32, h: f32, color: Color) -> [El; 2] {
    use crate::kit::Axis;
    let half = h / 2.0;
    let w = (hi - lo - 2.0).max(0.0);
    let bar = |axis: Axis, live: &crate::kit::Level, top: f32| el().absolute(lo + 1.0, top).size(w, half).clip_rounded(0.0).child(el().absolute(0.0, 0.0).size(w, half).fill(color.alpha(0.45)).live_offset(&live.bind(axis, half)));
    [bar(Axis::Down, &s.lives.fx_down[meter], half), bar(Axis::Vertical, &s.lives.fx_up[meter], 0.0)]
}

/// The y of a gain change on a display `h` tall showing ±[`CHANGE_DB`].
pub fn change_y(db: f32, h: f32) -> f32 {
    h / 2.0 - db.clamp(-CHANGE_DB, CHANGE_DB) / CHANGE_DB * (h / 2.0)
}

/// A switch, lit in `color` while on.
pub fn toggle(key: &str, label: &str, on: bool, color: Color, help: &str, press: impl Fn(&mut State) + 'static) -> El {
    chip(key, label, on, color, help, 18.0 + 7.5 * label.chars().count() as f32).on_press(press)
}

/// How an effect processes: its phase mode, with the filter length under it while the mode is
/// linear phase, then any further pickers.
#[allow(clippy::too_many_arguments)]
pub fn processing<T: Copy + PartialEq + 'static>(
    prefix: &str,
    all: &'static [T],
    name: fn(T) -> &'static str,
    phase: T,
    resolution: Option<fx::Resolution>,
    pick: impl Fn(&mut State, T) + Clone + 'static,
    pick_resolution: impl Fn(&mut State, fx::Resolution) + Clone + 'static,
    more: impl IntoIterator<Item = El>,
) -> El {
    let length = resolution.map(|r| picker(&format!("{prefix}-resolution"), &fx::Resolution::ALL, fx::Resolution::name, r, None, pick_resolution));
    group("Processing", [col().gap(5.0).child(picker(&format!("{prefix}-phase"), all, name, phase, Some(TEAL()), pick)).children(length).children(more)])
}

/// A titled group of controls.
pub fn group(title: &str, children: impl IntoIterator<Item = El>) -> El {
    col().gap(6.0).child(text(title.to_string()).font(TINY).color(FAINT())).child(row().gap(6.0).items_start().children(children))
}

/// The groups of controls under an editor's display, wrapping onto more rows when narrow.
pub fn controls(groups: impl IntoIterator<Item = El>) -> El {
    row().w_full().gap(18.0).items_start().flex_wrap().children(groups)
}

/// Quiet text saying what dragging and clicking does.
pub fn hint(what: &str) -> El {
    text(what.to_string()).font(SMALL).color(FAINT()).grow(1.0).wrap()
}

/// Knobs for a built-in's parameters, by index.
pub fn knobs(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> Vec<El> {
    indices.into_iter().filter(|&i| i < b.params().len()).map(|i| param_knob(owner, slot, b, i)).collect()
}

/// A titled group of knobs.
pub fn knob_group(title: &str, owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> El {
    group(title, knobs(owner, slot, b, indices))
}

/// Every knob of a simple effect, its sidechain picker if it takes one, and a hint.
pub fn knob_row(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize, hint_text: &str) -> El {
    let key = match owner {
        Some(id) if b.keyable() => Some(sidechain(s, id, slot)),
        _ => None,
    };
    row().gap(18.0).center_y().child(row().gap(6.0).children(knobs(owner, slot, b, 0..b.params().len()))).children(key).child(hint(hint_text))
}

/// A dark rounded panel for a display, keyed so its size can be measured.
pub fn well(key: &str) -> El {
    el().key(key).h(H).radius(10.0).clip_rounded(10.0).fill(WELL().alpha(0.9)).border(1.0, fg(0.06))
}

/// A band of an EQ or a multiband: the switches every band has.
pub trait Banded: Copy + Default {
    fn on(&mut self) -> &mut bool;
    fn solo(&mut self) -> &mut bool;
    fn placement(&mut self) -> &mut Placement;
}

impl Banded for EqBand {
    fn on(&mut self) -> &mut bool {
        &mut self.on
    }

    fn solo(&mut self) -> &mut bool {
        &mut self.solo
    }

    fn placement(&mut self) -> &mut Placement {
        &mut self.placement
    }
}

impl Banded for DynBand {
    fn on(&mut self) -> &mut bool {
        &mut self.on
    }

    fn solo(&mut self) -> &mut bool {
        &mut self.solo
    }

    fn placement(&mut self) -> &mut Placement {
        &mut self.placement
    }
}

/// The undo label for a shared band action, or `None` when `id` isn't one.
pub fn band_act_label(id: &str) -> Option<&'static str> {
    match id.split_once(':').map_or(id, |(a, _)| a) {
        "toggle" => Some("Toggle band"),
        "solo" => Some("Solo band"),
        "delete" => Some("Delete band"),
        "place" => Some("Band placement"),
        _ => None,
    }
}

/// Apply a shared band action: toggle, solo (one band at a time), delete, or `place:k`.
pub fn band_act<B: Banded>(bands: &mut [B], i: usize, id: &str) {
    match id.split_once(':') {
        Some(("place", k)) => *bands[i].placement() = Placement::ALL[k.parse::<usize>().unwrap_or(0).min(Placement::ALL.len() - 1)],
        _ => match id {
            "toggle" => {
                let on = bands[i].on();
                *on = !*on;
            }
            "solo" => {
                let was = *bands[i].solo();
                for b in bands.iter_mut() {
                    *b.solo() = false;
                }
                *bands[i].solo() = !was;
            }
            "delete" => bands[i] = B::default(),
            _ => {}
        },
    }
}

/// The selected band's colour and number, with switches to turn it on and off and solo it, a
/// button to delete it, and a picker for where in the stereo signal it works.
pub fn band_head<B: Banded>(prefix: &str, i: usize, band: B, act: impl Fn(&mut State, &str) + Clone + 'static) -> El {
    let mut band = band;
    let (on, solo, place) = (*band.on(), *band.solo(), *band.placement());
    let c = band_color(i);
    let (a, b, d, p) = (act.clone(), act.clone(), act.clone(), act);
    col()
        .gap(5.0)
        .child(row().gap(6.0).center_y().child(crate::kit::dot(if on { c } else { GHOST() }, 8.0)).child(text(format!("Band {}", i + 1)).font(NAME).color(TEXT())))
        .child(
            row()
                .gap(4.0)
                .child(chip(&format!("{prefix}-band-on"), if on { "On" } else { "Off" }, on, c, "Enable band", 38.0).on_press(move |s: &mut State| a(s, "toggle")))
                .child(chip(&format!("{prefix}-band-solo"), "S", solo, AMBER(), "Solo: hear only this band", 26.0).on_press(move |s: &mut State| b(s, "solo")))
                .child(text_button(&format!("{prefix}-band-del"), "✕", None).on_press(move |s: &mut State| d(s, "delete"))),
        )
        .child(picker(&format!("{prefix}-place"), &Placement::ALL, Placement::name, place, (place != Placement::Stereo).then_some(c), move |s: &mut State, v| {
            let k = Placement::ALL.iter().position(|x| *x == v).unwrap_or(0);
            p(s, &format!("place:{k}"))
        }))
}

/// The end of every band's right-click menu: placement, solo, on and off, and delete.
pub fn band_menu<B: Banded>(menu: PopupMenu, band: B) -> PopupMenu {
    let mut band = band;
    let (on, solo, place) = (*band.on(), *band.solo(), *band.placement());
    let places = Placement::ALL.iter().enumerate().fold(PopupMenu::new(), |m, (k, p)| m.item(PopupItem::new(format!("place:{k}"), p.name()).checked(place == *p)));
    menu.submenu("Placement", places)
        .separator()
        .item(PopupItem::new("solo", "Solo").checked(solo))
        .item(PopupItem::new("toggle", if on { "Disable band" } else { "Enable band" }))
        .item(PopupItem::new("delete", "Delete band"))
}

pub fn freq_x(f: f32, w: f32) -> f32 {
    (f / WATCH_LOW).ln() / (WATCH_HIGH / WATCH_LOW).ln() * w
}

pub fn x_freq(x: f32, w: f32) -> f32 {
    WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf((x / w.max(1.0)).clamp(0.0, 1.0))
}

pub fn band_color(i: usize) -> Color {
    super::dock::hsl(((i * 47) as f32 + 165.0) % 360.0, 0.85, 0.64)
}

/// Fill between a line and a level, as triangles, so a line that dips and rises fills cleanly.
pub fn under(sh: Shape, line: &[[f32; 2]], base: f32, color: Color) -> Shape {
    sh.triangles(super::arrange::strip(line.iter().map(|p| (p[0], p[1].min(base), p[1].max(base)))), [color])
}

pub fn circle(sh: Shape, c: [f32; 2], r: f32, color: Color) -> Shape {
    sh.fill((0..24).map(|i| {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        [c[0] + r * a.cos(), c[1] + r * a.sin()]
    }).collect::<Vec<_>>(), color)
}

pub fn ring(sh: Shape, c: [f32; 2], r: f32, width: f32, color: Color) -> Shape {
    sh.stroke((0..=24).map(|i| {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        [c[0] + r * a.cos(), c[1] + r * a.sin()]
    }).collect::<Vec<_>>(), width, color)
}

fn hz_label(f: f32) -> String {
    if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }
}

thread_local! {
    static SPECTRUM: ShaderSpec = ShaderSpec::new(include_str!("spectrum.wgsl"));
}

/// The frequency and gain grid, its labels, and the live spectrum of the effect's output.
pub fn display(s: &State, key: &str, size: [f32; 2], db: f32, step: f32, layers: Vec<El>) -> El {
    let [w, h] = size;
    let y = |v: f32| h / 2.0 - v / db * (h / 2.0);
    let mut grid = Shape::new();
    let mut labels = Vec::new();
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for m in 1..10 {
            let f = decade * m as f32;
            if !(WATCH_LOW..=WATCH_HIGH).contains(&f) {
                continue;
            }
            let x = freq_x(f, w);
            let major = matches!(m, 1 | 2 | 5);
            grid = grid.rect([x, 0.0, 1.0, h], fg(if m == 1 { 0.07 } else { 0.03 }));
            if major && f > WATCH_LOW {
                labels.push(text(hz_label(f)).font(SCALE).color(GHOST()).absolute(x + 3.0, h - 12.0));
            }
        }
    }
    let mut v = step;
    while v < db {
        for g in [v, -v] {
            grid = grid.rect([0.0, y(g), w, 1.0], fg(0.035));
        }
        labels.push(text(format!("{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 16.0, y(v) - 10.0));
        labels.push(text(format!("−{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 18.0, y(-v) + 2.0));
        v += step;
    }
    grid = grid.rect([0.0, h / 2.0, w, 1.0], fg(0.09));
    let uniforms = s.lives.fx_curve.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    let spectrum = el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(SPECTRUM.with(|s| s.clone())).uniforms(uniforms));
    el().key(key)
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(canvas(grid.view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .child(spectrum)
        .children(labels)
        .children(layers)
}

/// A knob for one of a built-in's parameters.
pub fn param_knob(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize) -> El {
    let p: Param = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    let name = p.name.rsplit_once(' ').filter(|_| p.name.starts_with("Band ")).map_or(p.name, |(_, n)| n);
    knob(key, name, p.format(value), p.normalise(value) as f64, range, move |s: &mut State, v, g| {
        s.change_builtin(owner, slot, name, g, |b| b.set(index, p.denormalise(v as f32)));
    })
}

/// Which track drives the effect in `slot`: its own sound, or another track's.
pub fn sidechain(s: &State, id: TrackId, slot: usize) -> El {
    let p = &s.project;
    let current = s.chain(Some(id)).get(slot).and_then(|x| x.sidechain);
    let name = current.and_then(|k| p.track(k)).map_or("Its own sound".to_string(), |t| t.name.clone());
    let options: Vec<(String, String)> = std::iter::once(("own".to_string(), "Its own sound".to_string()))
        .chain(p.tracks.iter().filter(|t| t.id != id && !p.feeds(id, t.id)).map(|t| (t.id.0.to_string(), t.name.clone())))
        .collect();
    let chosen = current.map_or("own".to_string(), |k| k.0.to_string());
    let anchor = format!("fx-key-{}-{slot}", id.0);
    col().gap(6.0).child(text("Key").font(TINY).color(FAINT())).child(
        row()
            .key(anchor.clone())
            .w(220.0)
            .h(28.0)
            .px(10.0)
            .center_y()
            .justify_between()
            .radius(7.0)
            .fill(fg(0.04))
            .border(1.0, if current.is_some() { CYAN().alpha(0.5) } else { fg(0.1) })
            .hover_fill(fg(0.08))
            .role("button")
            .label(format!("Sidechain key: {name}"))
            .child(text(name).font(SMALL).color(TEXT()).truncate())
            .child(crate::kit::icon::CHEVRON_DOWN.el(11.0, DIM()))
            .on_press_tx(move |_: &mut State, tx: &mut Tx| {
                tx.popup_menu(PopupMenu::picker(options.clone(), &chosen), anchor.clone(), move |s: &mut State, picked, _| {
                    let Some(picked) = picked else { return };
                    let key = picked.parse().ok().map(TrackId);
                    s.change_chain(Some(id), "Sidechain", Gesture::Step, |fx| {
                        if let Some(x) = fx.get_mut(slot) {
                            x.sidechain = key;
                        }
                    });
                });
            }),
    )
}

