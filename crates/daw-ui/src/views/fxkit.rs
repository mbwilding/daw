//! The parts every effect editor is built from, so they look and behave alike: typed access
//! to a slot's settings, the frequency display, the mode bar and cards under it, dials,
//! pickers, toggles, band cards and band menus, the sidechain picker, holding to listen and
//! stepping values from the wheel and keys.

use crate::app::State;
use crate::kit::{Gesture, NumberRange};
use crate::theme::*;
use daw_core::fx::{self, Builtin, DynBand, EqBand, Param, Placement};
use daw_core::{Edit, TrackId};
use daw_engine::{WATCH_HIGH, WATCH_LOW};
use rune_ui::{Color, Cursor, Drag, El, ElementShader, Mods, Phase, PopupItem, PopupMenu, Shape, ShaderSpec, ShaderUniforms, Tx, WheelEvent, canvas, col, el, row, text};

/// The gain change meters' full scale, in dB.
pub const CHANGE_DB: f32 = 24.0;

/// How tall the editors' displays are before the editor has been laid out.
pub const H: f32 = 196.0;
/// The least a display shrinks to before the editor scrolls instead.
const MIN_H: f32 = 110.0;
/// The title row, with the editor's modes beside its name.
const HEAD_H: f32 = 34.0;
/// The row of cards under the display.
const CARDS_H: f32 = 140.0;
const GAP: f32 = 8.0;

/// Widths every editor shares, so controls line up from card to card and editor to editor.
const DIAL_W: f32 = 60.0;
const PICK_W: f32 = 132.0;
const SWITCH_W: f32 = 92.0;
/// The height of a card's contents: three pickers stacked, or a row of dials.
pub const CARD_H: f32 = 100.0;

/// How tall the display is: whatever the title and the cards leave of the editor's room, the
/// way a plugin's window gives its spare height to its graph.
pub fn display_h(s: &State) -> f32 {
    match s.lives.fx_room.get()[1] {
        room if room > 0.0 => (room - HEAD_H - CARDS_H - super::modulation::TABS_H - 3.0 * GAP).max(MIN_H).floor(),
        _ => H,
    }
}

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

settings!(Eq, Multiband, Compressor, Gate, Limiter, Saturation, Delay, Reverb, Convolution, DeEsser, Chorus, Flanger, Phaser, Shifter, Dimension, Utility);

impl Settings for fx::FilterFx {
    fn of(b: &Builtin) -> Option<Self> {
        match b {
            Builtin::Filter(x) => Some(*x),
            _ => None,
        }
    }

    fn of_mut(b: &mut Builtin) -> Option<&mut Self> {
        match b {
            Builtin::Filter(x) => Some(x),
            _ => None,
        }
    }
}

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
pub fn picker<T: Copy + PartialEq + 'static>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, pick: impl Fn(&mut State, T) + 'static) -> El {
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    dropdown(key, all.get(at).map_or("", |v| name(*v)), color, move |_| PopupMenu::picker(all.iter().enumerate().map(|(i, v)| (i.to_string(), name(*v))), &at.to_string()), move |s, p| {
        if let Some(v) = p.parse::<usize>().ok().and_then(|i| all.get(i)) {
            pick(s, *v);
        }
    })
}

/// A dropdown over `options` by name, `at` being chosen; `pick` gets the index chosen.
pub fn choices(key: &str, options: &'static [&'static str], at: usize, color: Option<Color>, pick: impl Fn(&mut State, usize) + 'static) -> El {
    dropdown(key, options.get(at).copied().unwrap_or(""), color, move |_| PopupMenu::picker(options.iter().enumerate().map(|(i, v)| (i.to_string(), *v)), &at.to_string()), move |s, p| {
        if let Ok(i) = p.parse::<usize>() {
            pick(s, i);
        }
    })
}

/// The face every effect picker shares, naming `current`, opening `menu` when pressed.
fn dropdown(key: &str, current: &'static str, color: Option<Color>, menu: impl Fn(&State) -> PopupMenu + 'static, pick: impl Fn(&mut State, &str) + 'static) -> El {
    let ink = color.map(|c| c.mix(TEXT(), 0.5)).unwrap_or(TEXT_2());
    let face = row()
        .key(key)
        .min_w(PICK_W)
        .h(30.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .label_static(current)
        .fill(color.map(|c| c.alpha(0.14)).unwrap_or(fg(0.04)))
        .border(1.0, color.map(|c| c.alpha(0.45)).unwrap_or(fg(0.08)))
        .hover_fill(color.map(|c| c.alpha(0.22)).unwrap_or(fg(0.09)))
        .child(text(current).font(SMALL).color(ink).grow(1.0))
        .child(text("▾").font(SMALL).color(FAINT()));
    crate::kit::on_menu(face, key, menu, pick)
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

/// A switch, lit in `color` while on. Switches share a width so a column of them lines up.
pub fn toggle(key: &str, label: &str, on: bool, color: Color, help: &str, press: impl Fn(&mut State) + 'static) -> El {
    switch(key, label, on, color, help, SWITCH_W.max(36.0 + 7.0 * label.chars().count() as f32)).on_press(press)
}

/// A switch the size and type of a picker, with a light that glows in `color` while on.
fn switch(key: &str, label: &str, on: bool, color: Color, help: &str, w: f32) -> El {
    let light = el().size(6.0, 6.0).radius(3.0).fill(if on { color } else { fg(0.14) }).box_shadow(glow(color, if on { 6.0 } else { 0.0 }, if on { 0.8 } else { 0.0 }));
    row()
        .key(key)
        .w(w)
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .role("switch")
        .focusable(true)
        .label(help)
        .help(help)
        .fill(if on { color.alpha(0.14) } else { fg(0.04) })
        .border(1.0, if on { color.alpha(0.45) } else { fg(0.08) })
        .hover_fill(if on { color.alpha(0.22) } else { fg(0.09) })
        .child(light)
        .child(text(label.to_string()).font(SMALL).color(if on { color.mix(TEXT(), 0.6) } else { TEXT_2() }))
}

/// A plain button the size and type of a picker.
pub fn action(key: &str, label: &str, help: &str, w: f32) -> El {
    row()
        .key(key)
        .w(w)
        .h(30.0)
        .center()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .label(help)
        .help(help)
        .fill(fg(0.04))
        .border(1.0, fg(0.08))
        .hover_fill(fg(0.09))
        .child(text(label.to_string()).font(SMALL).color(TEXT_2()))
}

/// The phase mode picker, and the filter length picker beside it while the mode is linear phase.
pub fn phase_pickers<T: Copy + PartialEq + 'static>(
    prefix: &str,
    all: &'static [T],
    name: fn(T) -> &'static str,
    phase: T,
    resolution: Option<fx::Resolution>,
    pick: impl Fn(&mut State, T) + Clone + 'static,
    pick_resolution: impl Fn(&mut State, fx::Resolution) + Clone + 'static,
) -> Vec<El> {
    let length = resolution.map(|r| picker(&format!("{prefix}-resolution"), &fx::Resolution::ALL, fx::Resolution::name, r, None, pick_resolution));
    std::iter::once(picker(&format!("{prefix}-phase"), all, name, phase, Some(TEAL()), pick)).chain(length).collect()
}

/// The bar under a display: how the effect works on the left, its sidechain key on the right.
pub fn bar(left: impl IntoIterator<Item = El>, right: impl IntoIterator<Item = El>) -> El {
    let inner = row().w_full().gap(6.0).center_y().children(left).child(el().grow(1.0)).children(right);
    row().key("fx-bar").grow(1.0).min_w(0.0).h(HEAD_H).center_y().scroll_x().scroll_edge_fade(24.0).child(inner)
}

/// A card of controls, titled.
pub fn group(title: &str, children: impl IntoIterator<Item = El>) -> El {
    card(text(title.to_uppercase()).font(TINY).color(FAINT()), children)
}

/// A card of controls under any title, for titles that do something.
pub fn card(title: El, children: impl IntoIterator<Item = El>) -> El {
    col()
        .grow(1.0)
        .h(CARDS_H)
        .gap(6.0)
        .px(8.0)
        .py(8.0)
        .radius(10.0)
        .fill(fg(0.025))
        .border(1.0, fg(0.06))
        .child(row().w_full().h(18.0).center_y().child(title))
        .child(row().gap(2.0).h(CARD_H).items_start().justify_center().children(children))
}

/// The cards under an editor's display, on one row that scrolls sideways when too narrow.
pub fn controls(groups: impl IntoIterator<Item = El>) -> El {
    row().key("fx-cards").w_full().h(CARDS_H).scroll_x().scroll_edge_fade(28.0).child(row().w_full().h(CARDS_H).gap(GAP).children(groups))
}

/// Let modulation sources dropped on `el` connect to the parameter `target` picks for the
/// effect, from where they landed and the display's size.
pub trait ModDrops {
    fn mod_drops(self, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, [f32; 2], [f32; 2]) -> Option<usize>) -> Self;
}

impl ModDrops for El {
    fn mod_drops(self, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, [f32; 2], [f32; 2]) -> Option<usize>) -> El {
        mod_drops(self, owner, slot, target)
    }
}

fn mod_drops(el: El, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, [f32; 2], [f32; 2]) -> Option<usize>) -> El {
    el.on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: rune_ui::PointerEvent, _: &mut Tx| {
        let Some(b) = s.chain(owner).get(slot).and_then(|f| f.builtin) else { return };
        if let Some(i) = target(&b, [p.x, p.y], [p.w, p.h]) {
            super::modulation::connect(s, owner, slot, *d, daw_core::modulation::ModTarget::Param(i as u16));
        }
    })
}

/// The index of `b`'s parameter called `name`.
pub fn param_named(b: &Builtin, name: &str) -> Option<usize> {
    b.params().iter().position(|p| p.name == name)
}

/// A label laid over a graph, on a backing so the trace under it doesn't hide it.
pub fn tag(label: impl Into<String>, color: Color, x: f32, y: f32) -> El {
    row().absolute(x, y).px(4.0).py(1.0).radius(4.0).fill(WELL().alpha(0.82)).child(text(label.into()).font(SCALE).color(color))
}

pub fn full_screen_button(on: bool) -> El {
    let (icon, aria) = if on { (crate::kit::icon::EXIT_FULL_SCREEN, "Leave full screen (Escape)") } else { (crate::kit::icon::FULL_SCREEN, "Fill the screen with this editor") };
    crate::kit::ghost_button("fx-full", icon, 28.0, aria).on_press_tx(|s: &mut State, tx: &mut Tx| super::menus::pick(s, "fx-full", tx))
}

/// An editor: its name with its modes beside it, the display taking the spare height, and its
/// cards along the bottom.
pub fn editor(s: &State, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El {
    let (name, bypass) = s.chain(owner).get(slot).map_or((String::new(), false), |f| (f.name.clone(), f.bypass));
    let head = row()
        .h(HEAD_H)
        .gap(16.0)
        .center_y()
        .child(text(name).font(NAME).color(if bypass { FAINT() } else { TEXT() }))
        .children(bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT())))
        .child(bar)
        .child(full_screen_button(s.fx_full));
    let m = super::modulation::modulation(s, owner, slot);
    let cards = match super::modulation::selected(s, m) {
        Some(i) => super::modulation::panel(s, owner, slot, i),
        None => cards,
    };
    col().grow(1.0).min_w(0.0).gap(GAP).child(head).child(display).child(super::modulation::tabs(s, owner, slot)).child(cards)
}

/// The modulation of the effect being drawn, so its dials can show what moves them.
pub struct ModView {
    pub owner: Option<TrackId>,
    pub slot: usize,
    pub m: daw_core::modulation::Modulation,
    pub live: [f32; 2 * daw_core::modulation::SOURCES],
}

thread_local! {
    static MODS: std::cell::RefCell<Option<ModView>> = const { std::cell::RefCell::new(None) };
}

/// Draw `f` with `view` as the modulation its dials show.
pub fn with_modulation<T>(view: ModView, f: impl FnOnce() -> T) -> T {
    MODS.with(|m| *m.borrow_mut() = Some(view));
    let out = f();
    MODS.with(|m| *m.borrow_mut() = None);
    out
}

/// Where each slot moving `target` takes it, as (colour, amount, live offset) in normalised units.
pub(crate) fn rings(owner: Option<TrackId>, slot: usize, target: daw_core::modulation::ModTarget) -> Vec<(Color, f32, f32, bool)> {
    MODS.with(|v| {
        let v = v.borrow();
        let Some(v) = v.as_ref().filter(|v| v.owner == owner && v.slot == slot) else { return Vec::new() };
        v.m.slots
            .iter()
            .filter(|sl| sl.on && sl.target == target)
            .filter_map(|sl| {
                let src = v.m.sources.get(sl.source as usize)?;
                let live = v.live.get(sl.source as usize * 2 + (sl.output as usize & 1)).copied().unwrap_or(0.0);
                Some((super::modulation::color(&src.kind), sl.amount, sl.amount * live, src.kind.bipolar()))
            })
            .collect()
    })
}

/// A card standing in for the selected band's while none is, saying how to work the display.
pub fn no_band(what: &str) -> El {
    group("No band selected", [hint(what).max_w(380.0)])
}

/// Quiet text saying what dragging and clicking does.
pub fn hint(what: &str) -> El {
    text(what.to_string()).font(SMALL).color(FAINT()).grow(1.0).wrap()
}

/// Switches stacked in a card.
pub fn switches(children: impl IntoIterator<Item = El>) -> El {
    col().gap(5.0).children(children)
}

/// Dials for a built-in's parameters, by index.
pub fn knobs(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> Vec<El> {
    knobs_in(owner, slot, b, indices, TEAL())
}

/// Dials lit in `color`, for a band's own parameters.
pub fn knobs_in(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>, color: Color) -> Vec<El> {
    indices.into_iter().filter(|&i| i < b.params().len()).map(|i| dial(owner, slot, b, i, color)).collect()
}

/// A card of dials.
pub fn knob_group(title: &str, owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> El {
    group(title, knobs(owner, slot, b, indices))
}

/// Every dial of a simple effect in one card, its sidechain picker if it takes one, and a hint.
pub fn knob_row(s: &State, b: &Builtin, owner: Option<TrackId>, slot: usize) -> El {
    let key = match owner {
        Some(id) if b.keyable() => Some(group("Key", [key_button(s, id, slot)])),
        _ => None,
    };
    controls(std::iter::once(knob_group(b.kind(), owner, slot, b, 0..b.params().len())).chain(key))
}

/// A dark rounded panel for a display, keyed so its size can be measured.
pub fn well(key: &str, h: f32) -> El {
    el().key(key).h(h).radius(10.0).clip_rounded(10.0).fill(WELL().alpha(0.9)).border(1.0, fg(0.06))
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

impl Banded for fx::SatBand {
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

/// The selected band's card: its colour and number with switches to turn it on and off and solo
/// it and a button to delete it, then where in the stereo signal it works with `under` stacked
/// below and `beside` in columns to the right.
pub fn band_head<B: Banded>(prefix: &str, i: usize, band: B, act: impl Fn(&mut State, &str) + Clone + 'static, under: impl IntoIterator<Item = El>, beside: impl IntoIterator<Item = El>) -> El {
    let mut band = band;
    let (on, solo, place) = (*band.on(), *band.solo(), *band.placement());
    let c = band_color(i);
    let (a, b, d, p) = (act.clone(), act.clone(), act.clone(), act);
    let small = |e: El| e.h(22.0).px(7.0);
    let title = row()
        .w_full()
        .gap(4.0)
        .center_y()
        .child(crate::kit::dot(if on { c } else { GHOST() }, 7.0))
        .child(text(format!("BAND {}", i + 1)).font(TINY).color(if on { c } else { FAINT() }).px(2.0))
        .child(el().grow(1.0))
        .child(small(switch(&format!("{prefix}-band-on"), if on { "On" } else { "Off" }, on, c, "Enable band (E)", 50.0)).on_press(move |s: &mut State| a(s, "toggle")))
        .child(small(switch(&format!("{prefix}-band-solo"), "S", solo, AMBER(), "Solo: hear only this band (S)", 38.0)).on_press(move |s: &mut State| b(s, "solo")))
        .child(small(action(&format!("{prefix}-band-del"), "✕", "Delete band (Delete)", 24.0)).on_press(move |s: &mut State| d(s, "delete")));
    let place = picker(&format!("{prefix}-place"), &Placement::ALL, Placement::name, place, (place != Placement::Stereo).then_some(c), move |s: &mut State, v| {
        let k = Placement::ALL.iter().position(|x| *x == v).unwrap_or(0);
        p(s, &format!("place:{k}"))
    });
    card(title, std::iter::once(col().gap(6.0).child(place).children(under)).chain(beside))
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
    static SPECTRUM_PRE: ShaderSpec = ShaderSpec::new(tinted([0.55, 0.58, 0.66], [0.66, 0.68, 0.74]));
    static SPECTRUM_KEY: ShaderSpec = ShaderSpec::new(tinted([1.0, 0.42, 0.40], [1.0, 0.55, 0.50]));
}

/// The spectrum shader in other colours, low to high.
fn tinted(low: [f32; 3], high: [f32; 3]) -> String {
    let rgb = |c: [f32; 3]| format!("vec3<f32>({:.2}, {:.2}, {:.2})", c[0], c[1], c[2]);
    include_str!("spectrum.wgsl").replace("vec3<f32>(0.42, 0.50, 1.00)", &rgb(low)).replace("vec3<f32>(0.36, 0.92, 1.00)", &rgb(high))
}

const ANALYSER_RANGES: [&str; 3] = ["60 dB", "90 dB", "120 dB"];
const ANALYSER_RESOLUTIONS: [&str; 4] = ["Low", "Medium", "High", "Maximum"];
const ANALYSER_SPEEDS: [&str; 5] = ["Very slow", "Slow", "Medium", "Fast", "Very fast"];
const ANALYSER_TILTS: [&str; 5] = ["0 dB/oct", "1.5 dB/oct", "3 dB/oct", "4.5 dB/oct", "6 dB/oct"];

/// The analyser's settings, as a menu in an effect's bar: which signals it shows, its range,
/// resolution, speed and tilt, and freezing it.
pub fn analyser_menu(s: &State, keyed: bool) -> El {
    let a = s.analyser;
    let pick = |names: &'static [&'static str], what: &str, at: u8| PopupMenu::picker(names.iter().enumerate().map(|(i, v)| (format!("{what}:{i}"), *v)), &format!("{what}:{at}"));
    let label = if a.freeze { "Analyser (frozen)" } else { "Analyser" };
    let face = action("fx-analyser", label, "What the analyser shows and how", 96.0);
    crate::kit::on_menu(
        face,
        "fx-analyser",
        move |s: &State| {
            let a = s.analyser;
            PopupMenu::new()
                .item(PopupItem::new("pre", "Input").checked(a.pre))
                .item(PopupItem::new("post", "Output").checked(a.post))
                .item(PopupItem::new("key", "Side chain").checked(a.key).enabled(keyed))
                .separator()
                .submenu("Range", pick(&ANALYSER_RANGES, "range", a.range))
                .submenu("Resolution", pick(&ANALYSER_RESOLUTIONS, "resolution", a.resolution))
                .submenu("Speed", pick(&ANALYSER_SPEEDS, "speed", a.speed))
                .submenu("Tilt", pick(&ANALYSER_TILTS, "tilt", a.tilt))
                .separator()
                .item(PopupItem::new("freeze", "Freeze").checked(a.freeze))
        },
        |s: &mut State, id: &str| set_analyser(&mut s.analyser, id),
    )
}

/// Change one analyser setting by its menu id, such as `pre` or `speed:3`.
pub fn set_analyser(a: &mut daw_engine::AnalyserSettings, id: &str) {
    let (what, n) = id.split_once(':').unwrap_or((id, ""));
    let n: u8 = n.parse().unwrap_or(0);
    match what {
        "pre" => a.pre = !a.pre,
        "post" => a.post = !a.post,
        "key" => a.key = !a.key,
        "freeze" => a.freeze = !a.freeze,
        "range" => a.range = n.min(ANALYSER_RANGES.len() as u8 - 1),
        "resolution" => a.resolution = n.min(ANALYSER_RESOLUTIONS.len() as u8 - 1),
        "speed" => a.speed = n.min(ANALYSER_SPEEDS.len() as u8 - 1),
        "tilt" => a.tilt = n.min(ANALYSER_TILTS.len() as u8 - 1),
        _ => {}
    }
}

/// The frequency and gain grid, its labels, and the live spectrum of the effect's output.
pub fn display(s: &State, key: &str, size: [f32; 2], db: f32, step: f32, layers: Vec<El>) -> El {
    let [w, h] = size;
    let version = (w.to_bits(), h.to_bits(), db.to_bits(), step.to_bits());
    let curve = |lives: &[rune_ui::Live<[f32; 4]>], shader: &'static std::thread::LocalKey<ShaderSpec>| {
        let uniforms = lives.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
        el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(shader.with(|s| s.clone())).uniforms(uniforms))
    };
    let a = s.analyser;
    let pre = a.pre.then(|| curve(&s.lives.fx_pre, &SPECTRUM_PRE));
    let spectrum = a.post.then(|| curve(&s.lives.fx_curve, &SPECTRUM));
    let side = a.key.then(|| curve(&s.lives.fx_key, &SPECTRUM_KEY));
    el().key(key)
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(memo(format!("{key}-grid"), version, || canvas(grid(w, h, db, step).view_box(w, h)).absolute(0.0, 0.0).size(w, h)))
        .children(pre.into_iter().chain(spectrum).chain(side))
        .child(memo(format!("{key}-scale"), version, || el().absolute(0.0, 0.0).size(w, h).children(scale(w, h, db, step))))
        .children(layers)
}

/// The lines of a display's grid: each frequency, and every `step` dB up to `db` either side.
fn grid(w: f32, h: f32, db: f32, step: f32) -> Shape {
    let y = |v: f32| h / 2.0 - v / db * (h / 2.0);
    let mut grid = Shape::new();
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for m in 1..10 {
            let f = decade * m as f32;
            if (WATCH_LOW..=WATCH_HIGH).contains(&f) {
                grid = grid.rect([freq_x(f, w), 0.0, 1.0, h], fg(if m == 1 { 0.07 } else { 0.03 }));
            }
        }
    }
    let mut v = step;
    while v < db {
        for g in [v, -v] {
            grid = grid.rect([0.0, y(g), w, 1.0], fg(0.035));
        }
        v += step;
    }
    if step.is_finite() {
        grid = grid.rect([0.0, h / 2.0, w, 1.0], fg(0.09));
    }
    grid
}

/// The labels of a display's grid lines.
fn scale(w: f32, h: f32, db: f32, step: f32) -> Vec<El> {
    let y = |v: f32| h / 2.0 - v / db * (h / 2.0);
    let mut labels = Vec::new();
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for m in [1, 2, 5] {
            let f = decade * m as f32;
            if f > WATCH_LOW && f <= WATCH_HIGH {
                labels.push(text(hz_label(f)).font(SCALE).color(GHOST()).absolute(freq_x(f, w) + 3.0, h - 12.0));
            }
        }
    }
    let mut v = step;
    while v < db {
        labels.push(text(format!("{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 16.0, y(v) - 10.0));
        labels.push(text(format!("−{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 18.0, y(-v) + 2.0));
        v += step;
    }
    labels
}

/// An arc from the bottom left round to the bottom right, lit from its rest to the value: from
/// the bottom for most, from the top for a value either side of zero.
pub(crate) fn arc_in(norm: f32, bipolar: bool, color: Color, r: f32) -> Shape {
    use std::f32::consts::PI;
    const C: f32 = 16.0;
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let points = |from: f32, to: f32| -> Vec<[f32; 2]> {
        let n = ((to - from).abs() / 0.1).ceil().max(1.0) as usize;
        (0..=n).map(|i| from + (to - from) * i as f32 / n as f32).map(|a| [C + r * a.cos(), C + r * a.sin()]).collect()
    };
    let at = start + sweep * norm;
    let rest = start + if bipolar { sweep * 0.5 } else { 0.0 };
    let mut sh = Shape::new().stroke(points(start, start + sweep), 3.0, fg(0.09));
    if (at - rest).abs() > 0.01 {
        sh = sh.stroke(points(rest.min(at), rest.max(at)), 3.0, color);
    }
    sh.stroke(vec![[C + r * 0.25 * at.cos(), C + r * 0.25 * at.sin()], [C + r * 0.75 * at.cos(), C + r * 0.75 * at.sin()]], 2.0, TEXT())
}

/// A dial for one of a built-in's parameters, lit in `color`: drag up and down, scroll, or step
/// with the arrow keys, Shift for fine; double click to reset. Drop a modulation source on it
/// to modulate it.
pub fn dial(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color) -> El {
    let p: Param = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let words = if p.name.starts_with("Band ") { 2 } else if p.name.starts_with("Side band ") { 3 } else { 0 };
    let name = if words > 0 { p.name.splitn(words + 1, ' ').last().unwrap_or(p.name) } else { p.name };
    let target = daw_core::modulation::ModTarget::Param(index as u16);
    mod_dial(key, p, value, short_label(name), color, Some((owner, slot, target)), move |s: &mut State, v, g| s.change_builtin(owner, slot, name, g, |b| b.set(index, v)))
}

/// A parameter's name, short enough to sit over its dial beside the others.
pub fn short_label(name: &'static str) -> &'static str {
    match name {
        "Key low cut" => "Low cut",
        "Key high cut" => "High cut",
        "Transient link" => "Transient",
        "Release link" => "Release",
        "Trigger low" => "Listen low",
        "Trigger freq" => "Listen",
        "Feedback freq" => "Freq",
        "Feedback pan" => "Pan",
        "Trigger Q" => "Listen Q",
        "Trigger high" => "Listen high",
        n => n,
    }
}

/// A dial for any value with a [`Param`]'s range, `set` taking the new value. With a target it
/// shows the modulation moving it and takes modulation sources dropped on it.
pub fn mod_dial(key: String, p: Param, value: f32, label: &'static str, color: Color, target: Option<(Option<TrackId>, usize, daw_core::modulation::ModTarget)>, set: impl Fn(&mut State, f32, Gesture) + Clone + 'static) -> El {
    let norm = p.normalise(value);
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    let rings = target.map(|(o, sl, t)| rings(o, sl, t)).unwrap_or_default();
    let mut sh = arc_in(norm, p.min < 0.0 && p.max > 0.0, color, if rings.is_empty() { 13.0 } else { 10.5 });
    for &(c, amount, live, bipolar) in &rings {
        sh = mod_ring(sh, norm, amount, live, bipolar, 14.6, c);
    }
    let name = label;
    let set_norm = {
        let set = set.clone();
        move |s: &mut State, v: f64, g: Gesture| set(s, p.denormalise(v as f32), g)
    };
    let face = crate::kit::dial_face(name, sh, p.format(value)).w(DIAL_W);
    let wheel = set_norm.clone();
    let dial = crate::kit::drag_number(&key, norm as f64, range, face, name, set_norm).on_wheel(move |s: &mut State, e: WheelEvent, _| {
        wheel(s, (norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }).clamp(0.0, 1.0) as f64, Gesture::Step);
        true
    });
    match target {
        Some((owner, slot, t)) => dial.on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, _, _| super::modulation::connect(s, owner, slot, *d, t)),
        None => dial,
    }
}

/// A modulation ring outside a dial's arc: how far the slot can move it, and where it is now.
pub(crate) fn mod_ring(sh: Shape, norm: f32, amount: f32, live: f32, bipolar: bool, r: f32, color: Color) -> Shape {
    use std::f32::consts::PI;
    const C: f32 = 16.0;
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let at = |n: f32| start + sweep * n.clamp(0.0, 1.0);
    let points = |from: f32, to: f32| -> Vec<[f32; 2]> {
        let n = ((to - from).abs() / 0.1).ceil().max(1.0) as usize;
        (0..=n).map(|i| from + (to - from) * i as f32 / n as f32).map(|a| [C + r * a.cos(), C + r * a.sin()]).collect()
    };
    let lo = if bipolar { norm - amount.abs() } else { norm.min(norm + amount) };
    let hi = if bipolar { norm + amount.abs() } else { norm.max(norm + amount) };
    let sh = sh.stroke(points(at(lo), at(hi)), 2.2, color.alpha(0.8));
    let a = at(norm + live);
    circle(sh, [C + r * a.cos(), C + r * a.sin()], 2.2, TEXT())
}

/// Move parameter `index` by a wheel's turn, as its dial would.
pub fn wheel_param(s: &mut State, owner: Option<TrackId>, slot: usize, index: usize, e: &WheelEvent) {
    let Some(b) = s.chain(owner).get(slot).and_then(|x| x.builtin) else { return };
    let Some(p) = b.params().get(index).copied() else { return };
    let norm = p.normalise(b.get(index).unwrap_or(p.default));
    let to = (norm + e.dy * if e.mods.shift { 0.0005 } else { 0.004 }).clamp(0.0, 1.0);
    let name = p.name.rsplit_once(' ').filter(|_| p.name.starts_with("Band ")).map_or(p.name, |(_, n)| n);
    s.change_builtin(owner, slot, name, Gesture::Step, |b| b.set(index, p.denormalise(to)));
}

/// Whether the keys held ask for the second thing a wheel does, the Ctrl or Cmd one.
pub fn second(m: Mods) -> bool {
    m.ctrl || m.cmd
}

/// Hear only part of the sound while the mouse is held: `f` changes the settings for now, and
/// [`unlisten`] puts them back. Nothing reaches the undo history or the automation.
pub fn listen(s: &mut State, owner: Option<TrackId>, slot: usize, f: impl FnOnce(&mut Builtin)) {
    let mut fx = s.chain(owner).to_vec();
    let Some(b) = fx.get_mut(slot).and_then(|x| x.builtin.as_mut()) else { return };
    f(b);
    if let Ok(inverse) = (Edit::SetFx { owner, fx }).apply(&mut s.project) {
        if s.fx_listen.is_none() {
            s.fx_listen = Some(inverse);
        }
        s.sync();
    }
}

pub fn listening(s: &State) -> bool {
    s.fx_listen.is_some()
}

/// Let go of what [`listen`] changed.
pub fn unlisten(s: &mut State) {
    if let Some(inverse) = s.fx_listen.take() {
        let _ = inverse.apply(&mut s.project);
        s.sync();
    }
}

/// A region widened by a wheel's turn about its middle, up to widen and down to narrow.
pub fn widen(lo: f32, hi: f32, dy: f32, fine: bool) -> (f32, f32) {
    let mid = (lo * hi).sqrt();
    let half = ((hi / lo).log2() / 2.0 * (dy * if fine { 0.002 } else { 0.01 }).exp()).clamp(0.05, 5.0);
    ((mid * (-half).exp2()).max(10.0), (mid * half.exp2()).min(30_000.0))
}

/// A region slid `steps` twelfths of an octave, or 48ths when fine.
pub fn slide(lo: f32, hi: f32, steps: f32, fine: bool) -> (f32, f32) {
    let k = (steps / if fine { 48.0 } else { 12.0 }).exp2();
    if lo * k < 10.0 || hi * k > 30_000.0 { (lo, hi) } else { (lo * k, hi * k) }
}

/// A frequency `steps` twelfths of an octave from `f`, or 48ths when fine.
pub fn nudge_freq(f: f32, steps: f32, fine: bool) -> f32 {
    (f * (steps / if fine { 48.0 } else { 12.0 }).exp2()).clamp(10.0, 30_000.0)
}

/// Which track drives the effect in `slot`: its own sound, or another track's.
pub fn sidechain(s: &State, id: TrackId, slot: usize) -> El {
    col().gap(6.0).child(text("Key").font(TINY).color(FAINT())).child(key_button(s, id, slot))
}

/// The sidechain picker on one line, for an editor's bar.
pub fn key_inline(s: &State, id: TrackId, slot: usize) -> El {
    row().gap(8.0).center_y().child(text("KEY").font(TINY).color(FAINT())).child(key_button(s, id, slot))
}

fn key_button(s: &State, id: TrackId, slot: usize) -> El {
    let p = &s.project;
    let current = s.chain(Some(id)).get(slot).and_then(|x| x.sidechain);
    let name = current.and_then(|k| p.track(k)).map_or("Its own sound", |t| t.name.as_str());
    let anchor = format!("fx-key-{}-{slot}", id.0);
    let face = row()
        .key(anchor.as_str())
        .w(220.0)
        .h(30.0)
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
        .child(crate::kit::icon::CHEVRON_DOWN.el(11.0, DIM()));
    let menu = move |s: &State| {
        let p = &s.project;
        let routing = p.routing();
        let options = std::iter::once(("own".to_string(), "Its own sound".to_string())).chain(p.tracks.iter().filter(|t| t.id != id && !routing.feeds(id, t.id)).map(|t| (t.id.0.to_string(), t.name.clone())));
        let chosen = s.chain(Some(id)).get(slot).and_then(|x| x.sidechain).map_or("own".to_string(), |k| k.0.to_string());
        PopupMenu::picker(options, &chosen)
    };
    crate::kit::on_menu(face, anchor, menu, move |s: &mut State, picked| {
        let key = picked.parse().ok().map(TrackId);
        s.change_chain(Some(id), "Sidechain", Gesture::Step, |fx| {
            if let Some(x) = fx.get_mut(slot) {
                x.sidechain = key;
            }
        });
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_widen_about_their_middle_and_slide_whole() {
        let (lo, hi) = widen(1000.0, 4000.0, 50.0, false);
        assert!(lo < 1000.0 && hi > 4000.0);
        assert!(((lo * hi).sqrt() - 2000.0).abs() < 1.0);
        let (lo, hi) = widen(1000.0, 4000.0, -50.0, false);
        assert!(lo > 1000.0 && hi < 4000.0);
        let (lo, hi) = slide(1000.0, 4000.0, 12.0, false);
        assert!((lo - 2000.0).abs() < 0.5 && (hi - 8000.0).abs() < 2.0);
        assert_eq!(slide(12.0, 100.0, -12.0, false), (12.0, 100.0), "stops at the edge");
        assert!((nudge_freq(1000.0, 48.0, true) - 2000.0).abs() < 0.5);
    }
}
