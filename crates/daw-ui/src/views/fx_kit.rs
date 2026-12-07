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
pub const GAP: f32 = 8.0;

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

settings!(Eq, Multiband, Compressor, Gate, Limiter, Clipper, Transient, Saturation, Delay, Reverb, Convolution, DeEsser, Chorus, Flanger, Phaser, Shifter, Dimension, Utility, Amp, Cab);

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
    choice_dropdown(key, all, name, current, color, PICK_W, pick)
}

/// A [`picker`] `w` points wide, its choice cut short to fit, for tight rows.
pub fn picker_w<T: Copy + PartialEq + 'static>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, w: f32, pick: impl Fn(&mut State, T) + 'static) -> El {
    choice_dropdown(key, all, name, current, color, w, pick).w(w)
}

fn choice_dropdown<T: Copy + PartialEq + 'static>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, w: f32, pick: impl Fn(&mut State, T) + 'static) -> El {
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    dropdown_w(key, w, all.get(at).map_or("", |v| name(*v)), color, move |_| PopupMenu::picker(all.iter().enumerate().map(|(i, v)| (i.to_string(), name(*v))), &at.to_string()), move |s, p| {
        if let Some(v) = p.parse::<usize>().ok().and_then(|i| all.get(i)) {
            pick(s, *v);
        }
    })
}

/// A display range in words, as "±12 dB".
pub fn range_name(r: f32) -> &'static str {
    match r as u32 {
        3 => "±3 dB",
        6 => "±6 dB",
        12 => "±12 dB",
        18 => "±18 dB",
        24 => "±24 dB",
        30 => "±30 dB",
        36 => "±36 dB",
        _ => "±48 dB",
    }
}

/// Picks how far either side of 0 dB a display shows, from `ranges`.
pub fn range_picker(key: &str, ranges: &'static [f32], current: f32, pick: impl Fn(&mut State, f32) + 'static) -> El {
    picker(key, ranges, range_name, current, None, pick).help("How far the display shows either side of 0 dB")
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
pub fn dropdown(key: &str, current: &'static str, color: Option<Color>, menu: impl Fn(&State) -> PopupMenu + 'static, pick: impl Fn(&mut State, &str) + 'static) -> El {
    dropdown_w(key, PICK_W, current, color, menu, pick)
}

/// A [`dropdown`] at least `w` points wide, its name cut short to fit.
pub fn dropdown_w(key: &str, w: f32, current: &'static str, color: Option<Color>, menu: impl Fn(&State) -> PopupMenu + 'static, pick: impl Fn(&mut State, &str) + 'static) -> El {
    let ink = color.map(|c| c.mix(TEXT(), 0.5)).unwrap_or(TEXT_2());
    let face = row()
        .key(key)
        .min_w(w)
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
        .child(text(current).font(SMALL).color(ink).grow(1.0).min_w(0.0).truncate())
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
    region_hit_in(FreqView::FULL, low, high, x, w)
}

/// [`region_hit`] on a display showing `v`.
pub fn region_hit_in(v: FreqView, low: f32, high: f32, x: f32, w: f32) -> Option<Part> {
    let (lo, hi) = (v.x(low, w), v.x(high, w));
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
    region_drag_in(FreqView::FULL, part, low, high, dx, w)
}

/// [`region_drag`] on a display showing `v`.
pub fn region_drag_in(v: FreqView, part: Part, low: f32, high: f32, dx: f32, w: f32) -> (f32, f32) {
    let shift = |f: f32| v.shift(f, dx, w);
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
pub fn region_shape(sh: Shape, low: f32, high: f32, level: f32, color: Color, selected: bool, size: [f32; 2]) -> Shape {
    region_shape_in(FreqView::FULL, sh, low, high, level, color, selected, size)
}

/// [`region_shape`] on a display showing `v`.
#[allow(clippy::too_many_arguments)]
pub fn region_shape_in(v: FreqView, sh: Shape, low: f32, high: f32, level: f32, color: Color, selected: bool, [w, h]: [f32; 2]) -> Shape {
    let (lo, hi) = (v.x(low, w), v.x(high, w));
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
    change_bars_in(s, meter, lo, hi, h, color, CHANGE_DB)
}

/// [`change_bars`] on a display showing ±`range` dB.
pub fn change_bars_in(s: &State, meter: usize, lo: f32, hi: f32, h: f32, color: Color, range: f32) -> [El; 2] {
    use crate::kit::Axis;
    let half = h / 2.0;
    let size = half * CHANGE_DB / range.max(0.1);
    let w = (hi - lo - 2.0).max(0.0);
    let bar = |axis: Axis, live: &crate::kit::Level, top: f32, inner: f32| el().absolute(lo + 1.0, top).size(w, half).clip_rounded(0.0).child(el().absolute(0.0, inner).size(w, size).fill(color.alpha(0.45)).live_offset(&live.bind(axis, size)));
    [bar(Axis::Down, &s.lives.fx_down[meter], half, 0.0), bar(Axis::Vertical, &s.lives.fx_up[meter], 0.0, half - size)]
}

/// The y of a gain change on a display `h` tall showing ±[`CHANGE_DB`].
pub fn change_y(db: f32, h: f32) -> f32 {
    change_y_in(db, h, CHANGE_DB)
}

/// The y of a gain change on a display `h` tall showing ±`range` dB.
pub fn change_y_in(db: f32, h: f32, range: f32) -> f32 {
    h / 2.0 - db.clamp(-range, range) / range * (h / 2.0)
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
    card(text(title.to_uppercase()).font(TINY).color(FAINT()), children).key(format!("fx-card-{}", title.to_lowercase().replace(' ', "-")))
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
    /// As [`ModDrops::mod_drops`], for a display that zooms: `target` also gets the part of the
    /// frequencies it shows.
    fn mod_drops_in(self, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, FreqView, [f32; 2], [f32; 2]) -> Option<usize>) -> Self;
}

impl ModDrops for El {
    fn mod_drops(self, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, [f32; 2], [f32; 2]) -> Option<usize>) -> El {
        mod_drops(self, owner, slot, target)
    }

    fn mod_drops_in(self, owner: Option<TrackId>, slot: usize, target: fn(&Builtin, FreqView, [f32; 2], [f32; 2]) -> Option<usize>) -> El {
        self.on_payload_drop_as(move |s: &mut State, d: &super::modulation::ModDrag, p: rune_ui::PointerEvent, _: &mut Tx| {
            let Some(b) = s.chain(owner).get(slot).and_then(|f| f.builtin) else { return };
            if let Some(i) = target(&b, super::fx_view::view_at(s, owner, slot), [p.x, p.y], [p.w, p.h]) {
                super::modulation::connect(s, owner, slot, *d, daw_core::modulation::ModTarget::Param(i as u16));
            }
        })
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
        .gap(10.0)
        .center_y()
        .child(text(name).font(NAME).color(if bypass { FAINT() } else { TEXT() }))
        .children(bypass.then(|| text("Bypassed").font(TINY).color(AMBER_TEXT())))
        .child(super::fx_chrome::head(s, owner, slot))
        .child(bar)
        .child(full_screen_button(s.fx_full));
    let m = super::modulation::modulation(s, owner, slot);
    let cards = match super::modulation::selected(s, m) {
        _ if s.fx_chrome.instances => super::instances::panel(s, (owner, slot)),
        Some(i) => super::modulation_flow::panels(s, owner, slot, i),
        None => cards,
    };
    let flow = super::modulation_flow::overlay(s, owner, slot);
    col().key(super::modulation_flow::HOST).grow(1.0).min_w(0.0).gap(GAP).child(head).child(display).child(super::modulation::tabs(s, owner, slot)).child(cards).children(flow)
}

/// The modulation of the effect being drawn, so its dials can show what moves them.
pub struct ModView {
    pub owner: Option<TrackId>,
    pub slot: usize,
    pub m: daw_core::modulation::Modulation,
    pub live: [f32; 2 * daw_core::modulation::SOURCES],
    /// The parameters MIDI controllers move, and the one waiting for a controller.
    pub midi: Vec<(u16, daw_core::midi_map::Control)>,
    pub learning: Option<u16>,
    /// Each modulation target drawn so far as a dial, and its dial's key.
    pub drawn: Vec<(daw_core::modulation::ModTarget, String)>,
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

/// The effect being drawn, while [`with_modulation`] draws it.
fn drawn() -> Option<(Option<TrackId>, usize)> {
    MODS.with(|v| v.borrow().as_ref().map(|v| (v.owner, v.slot)))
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

fn note_drawn(owner: Option<TrackId>, slot: usize, t: daw_core::modulation::ModTarget, key: &str) {
    MODS.with(|v| {
        if let Some(v) = v.borrow_mut().as_mut().filter(|v| v.owner == owner && v.slot == slot) {
            v.drawn.push((t, key.to_string()));
        }
    })
}

/// The key of the dial drawn for modulation target `t` of the effect being drawn.
pub fn drawn_key(t: daw_core::modulation::ModTarget) -> Option<String> {
    MODS.with(|v| v.borrow().as_ref()?.drawn.iter().find(|(d, _)| *d == t).map(|(_, k)| k.clone()))
}

/// A dot on a dial whose parameter a MIDI controller moves, or is waiting for one.
fn midi_badge(owner: Option<TrackId>, slot: usize, param: u16) -> Option<El> {
    MODS.with(|v| {
        let v = v.borrow();
        let v = v.as_ref().filter(|v| v.owner == owner && v.slot == slot)?;
        let mapped = v.midi.iter().find(|(p, _)| *p == param).map(|(_, c)| c.label());
        let learning = v.learning == Some(param);
        midi_dot(learning, mapped, DIAL_W)
    })
}

/// The dot in a dial `w` wide's corner saying a controller moves it, or that it's learning one.
pub fn midi_dot(learning: bool, mapped: Option<String>, w: f32) -> Option<El> {
    (learning || mapped.is_some()).then(|| {
        let help = if learning { "Waiting for a MIDI controller".to_string() } else { format!("MIDI: {}", mapped.unwrap_or_default()) };
        el().absolute(w - 12.0, 4.0).size(6.0, 6.0).radius(3.0).fill(if learning { AMBER() } else { VIOLET() }).help(help)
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
    /// The part a preset of one band holds.
    const PART: daw_core::preset::Part;
    fn on(&mut self) -> &mut bool;
    fn solo(&mut self) -> &mut bool;
    fn placement(&mut self) -> &mut Placement;
}

impl Banded for EqBand {
    const PART: daw_core::preset::Part = daw_core::preset::Part::EqBand;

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
    const PART: daw_core::preset::Part = daw_core::preset::Part::SaturationBand;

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
    const PART: daw_core::preset::Part = daw_core::preset::Part::MultibandBand;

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
        .children(drawn().map(|(owner, slot)| super::fx_chrome::part_button(owner, slot, B::PART, i)))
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

/// Fill between `line`, left to right, and the level `base`. Built from triangles, as a line
/// that crosses or runs along `base` makes a polygon that can't be filled.
pub fn fill_to(sh: rune_ui::Shape, line: &[[f32; 2]], base: f32, color: rune_ui::Color) -> rune_ui::Shape {
    sh.triangles(triangles_to(line, base), [color])
}

fn triangles_to(line: &[[f32; 2]], base: f32) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(line.len() * 6);
    for s in line.windows(2) {
        let (a, b) = (s[0], s[1]);
        let (da, db) = (a[1] - base, b[1] - base);
        let (foot_a, foot_b) = ([a[0], base], [b[0], base]);
        if da * db < 0.0 {
            let cross = [a[0] + (b[0] - a[0]) * da / (da - db), base];
            out.extend([foot_a, a, cross, cross, b, foot_b]);
            continue;
        }
        if db.abs() > 0.01 {
            out.extend([foot_a, b, foot_b]);
        }
        if da.abs() > 0.01 {
            out.extend([foot_a, a, b]);
        }
    }
    out
}

pub fn freq_x(f: f32, w: f32) -> f32 {
    FreqView::FULL.x(f, w)
}

pub fn x_freq(x: f32, w: f32) -> f32 {
    FreqView::FULL.f(x, w)
}

/// The stretch of the frequency axis a display shows: the whole range, or zoomed in on part
/// of it and panned along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreqView {
    pub lo: f32,
    pub hi: f32,
}

impl Default for FreqView {
    fn default() -> Self {
        FreqView::FULL
    }
}

impl FreqView {
    pub const FULL: FreqView = FreqView { lo: WATCH_LOW, hi: WATCH_HIGH };
    /// The narrowest it zooms to, in octaves.
    pub const MIN_OCTAVES: f32 = 1.0;

    /// Where `f` falls across a display `w` wide.
    pub fn x(self, f: f32, w: f32) -> f32 {
        (f / self.lo).ln() / (self.hi / self.lo).ln() * w
    }

    /// The frequency at `x` across a display `w` wide.
    pub fn f(self, x: f32, w: f32) -> f32 {
        self.lo * (self.hi / self.lo).powf((x / w.max(1.0)).clamp(0.0, 1.0))
    }

    /// `f` moved by `dx` across a display `w` wide.
    pub fn shift(self, f: f32, dx: f32, w: f32) -> f32 {
        self.f(self.x(f, w) + dx, w)
    }

    pub fn octaves(self) -> f32 {
        (self.hi / self.lo).log2()
    }

    pub fn is_full(self) -> bool {
        self == FreqView::FULL
    }

    /// The part of the whole range it shows, from 0 to 1 at each end.
    pub fn span(self) -> [f32; 2] {
        let full = FreqView::FULL;
        [full.x(self.lo, 1.0), full.x(self.hi, 1.0)]
    }

    /// `octaves` wide with `f` at `at` (0 to 1) across, kept within the whole range.
    pub fn around(f: f32, at: f32, octaves: f32) -> FreqView {
        let full = FreqView::FULL.octaves();
        let span = octaves.clamp(Self::MIN_OCTAVES, full);
        if span >= full - 1e-3 {
            return FreqView::FULL;
        }
        let lo = (f.clamp(WATCH_LOW, WATCH_HIGH).log2() - at.clamp(0.0, 1.0) * span).clamp(WATCH_LOW.log2(), WATCH_HIGH.log2() - span);
        FreqView { lo: lo.exp2().max(WATCH_LOW), hi: (lo + span).exp2().min(WATCH_HIGH) }
    }

    /// Zoomed in by `factor` (above 1) or out (below 1) about `x` across a display `w` wide,
    /// which keeps its frequency.
    pub fn zoomed(self, x: f32, w: f32, factor: f32) -> FreqView {
        let at = (x / w.max(1.0)).clamp(0.0, 1.0);
        FreqView::around(self.f(x, w), at, self.octaves() / factor.max(1e-3))
    }

    /// Slid by `dx` across a display `w` wide, kept within the whole range.
    pub fn panned(self, dx: f32, w: f32) -> FreqView {
        let octaves = self.octaves();
        FreqView::around(self.lo * (-dx / w.max(1.0) * octaves).exp2(), 0.0, octaves)
    }
}

/// How tall the keyboard along a display's bottom is.
pub const PIANO_H: f32 = 14.0;

/// `f` moved to the nearest semitone when `on`, as while the piano is shown.
pub fn snap(f: f32, on: bool) -> f32 {
    if !on {
        return f;
    }
    440.0 * ((12.0 * (f / 440.0).log2()).round() / 12.0).exp2()
}

/// A keyboard along the bottom of the display, a key per semitone from A0 to C8.
pub fn piano(mut sh: Shape, v: FreqView, [w, h]: [f32; 2]) -> Shape {
    let top = h - PIANO_H;
    sh = sh.rect([0.0, top, w, PIANO_H], fg(0.08));
    for note in 21..=108 {
        let f = |n: f32| 440.0 * ((n - 69.0) / 12.0).exp2();
        let (x0, x1) = (v.x(f(note as f32 - 0.5), w), v.x(f(note as f32 + 0.5), w));
        let black = matches!(note % 12, 1 | 3 | 6 | 8 | 10);
        sh = if black { sh.rect([x0, top, (x1 - x0).max(1.0), PIANO_H * 0.6], WELL()) } else { sh.rect([x1, top, 1.0, PIANO_H], fg(0.12)) };
        if note % 12 == 0 {
            sh = sh.rect([x0, top + PIANO_H - 3.0, (x1 - x0).max(1.0), 3.0], fg(0.3));
        }
    }
    sh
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
    display_in(s, key, size, FreqView::FULL, db, step, layers)
}

/// An output spectrum filling a display `size`.
pub fn spectrum_curve(lives: &[rune_ui::Live<[f32; 4]>], [w, h]: [f32; 2]) -> El {
    let uniforms = lives.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(SPECTRUM.with(|s| s.clone())).uniforms(uniforms))
}

/// [`display`] showing the part `v` of the frequency axis.
pub fn display_in(s: &State, key: &str, size: [f32; 2], v: FreqView, db: f32, step: f32, layers: Vec<El>) -> El {
    let [w, h] = size;
    s.lives.fx_span.set(v.span());
    let version = (w.to_bits(), h.to_bits(), db.to_bits(), step.to_bits(), v.lo.to_bits(), v.hi.to_bits());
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
        .child(memo(format!("{key}-grid"), version, || canvas(grid(v, w, h, db, step).view_box(w, h)).absolute(0.0, 0.0).size(w, h)))
        .children(pre.into_iter().chain(spectrum).chain(side))
        .child(memo(format!("{key}-scale"), version, || el().absolute(0.0, 0.0).size(w, h).children(scale(v, w, h, db, step))))
        .children(layers)
}

/// A display's grid and labels with only the spectrum of what drives the effect's detector
/// behind them: its side chain key when `keyed`, else its own input.
pub fn display_key(s: &State, key: &str, size: [f32; 2], db: f32, step: f32, keyed: bool, layers: Vec<El>) -> El {
    let [w, h] = size;
    let v = FreqView::FULL;
    s.lives.fx_span.set(v.span());
    let version = (w.to_bits(), h.to_bits(), db.to_bits(), step.to_bits(), v.lo.to_bits(), v.hi.to_bits());
    el().key(key)
        .w_full()
        .h(h)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(WELL().alpha(0.9))
        .border(1.0, fg(0.06))
        .child(memo(format!("{key}-grid"), version, || canvas(grid(v, w, h, db, step).view_box(w, h)).absolute(0.0, 0.0).size(w, h)))
        .child(spectrum_layer(if keyed { &s.lives.fx_key } else { &s.lives.fx_pre }, Tint::Key, size))
        .child(memo(format!("{key}-scale"), version, || el().absolute(0.0, 0.0).size(w, h).children(scale(v, w, h, db, step))))
        .children(layers)
}

/// The colours a spectrum is drawn in besides the effect's output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Key,
    /// Another track's or effect's sound, compared with this one's.
    Other,
    /// Where this one's and the other's crowd the same frequencies.
    Collide,
}

thread_local! {
    static SPECTRUM_OTHER: ShaderSpec = ShaderSpec::new(tinted([1.0, 0.62, 0.62], [1.0, 0.72, 0.70]));
    static SPECTRUM_COLLIDE: ShaderSpec = ShaderSpec::new(tinted([0.78, 0.08, 0.10], [0.92, 0.12, 0.14]));
}

/// A live spectrum filling a display `size`, in `tint`.
pub fn spectrum_layer(lives: &[rune_ui::Live<[f32; 4]>], tint: Tint, [w, h]: [f32; 2]) -> El {
    let spec = match tint {
        Tint::Key => SPECTRUM_KEY.with(|s| s.clone()),
        Tint::Other => SPECTRUM_OTHER.with(|s| s.clone()),
        Tint::Collide => SPECTRUM_COLLIDE.with(|s| s.clone()),
    };
    let uniforms = lives.iter().fold(ShaderUniforms::new(), |u, l| u.live_vec4(l));
    el().absolute(0.0, 0.0).size(w, h).fill(fg(0.0).alpha(0.001)).shader(ElementShader::new(spec).uniforms(uniforms))
}

/// How tall the strip along a display's bottom that zooms its frequency axis is.
pub const ZOOM_H: f32 = 14.0;

/// The strip along the bottom of a display, over its frequency labels, that zooms the axis:
/// drag up to zoom in on where it was pressed and down to zoom out, left and right to slide
/// along, and double click to see the whole range again. `top` is where the strip starts.
pub fn zoom_strip(owner: Option<TrackId>, slot: usize, [w, top]: [f32; 2]) -> El {
    el().key("fx-zoom")
        .absolute(0.0, top)
        .size(w, ZOOM_H)
        .cursor(Cursor::ResizeEw)
        .help("Drag up or down to zoom the frequencies, left or right to slide along · double click for all of them")
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| zoom_drag(s, d, owner, slot))
}

fn zoom_drag(s: &mut State, d: &Drag, owner: Option<TrackId>, slot: usize) {
    let Some(id) = s.chain(owner).get(slot).map(|f| f.id) else { return };
    match d.phase {
        Phase::Down if crate::kit::double(d.clicks) => {
            s.fx_view.set_view((owner, id), FreqView::FULL);
            s.fx_view.zoom_from = None;
        }
        Phase::Down => s.fx_view.zoom_from = Some(s.fx_view.view(owner, id)),
        Phase::Move => {
            let Some(from) = s.fx_view.zoom_from else { return };
            let v = from.zoomed(d.start_x, d.w, (-d.dy * 0.012).exp()).panned(d.dx, d.w);
            s.fx_view.set_view((owner, id), v);
        }
        Phase::Up => s.fx_view.zoom_from = None,
    }
}

/// The lines of a display's grid: each frequency, and every `step` dB up to `db` either side.
fn grid(v: FreqView, w: f32, h: f32, db: f32, step: f32) -> Shape {
    let y = |g: f32| h / 2.0 - g / db * (h / 2.0);
    let mut grid = Shape::new();
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for m in 1..10 {
            let f = decade * m as f32;
            if (v.lo..=v.hi).contains(&f) {
                grid = grid.rect([v.x(f, w), 0.0, 1.0, h], fg(if m == 1 { 0.07 } else { 0.03 }));
            }
        }
    }
    let mut g = step;
    while g < db {
        for g in [g, -g] {
            grid = grid.rect([0.0, y(g), w, 1.0], fg(0.035));
        }
        g += step;
    }
    if step.is_finite() {
        grid = grid.rect([0.0, h / 2.0, w, 1.0], fg(0.09));
    }
    grid
}

/// The labels of a display's grid lines.
fn scale(view: FreqView, w: f32, h: f32, db: f32, step: f32) -> Vec<El> {
    let y = |v: f32| h / 2.0 - v / db * (h / 2.0);
    let mut labels = Vec::new();
    let each: &[u32] = if view.octaves() < 4.0 { &[1, 2, 3, 4, 5, 6, 7, 8, 9] } else { &[1, 2, 5] };
    for decade in [10.0f32, 100.0, 1000.0, 10_000.0] {
        for &m in each {
            let f = decade * m as f32;
            if f > view.lo && f <= view.hi {
                labels.push(text(hz_label(f)).font(SCALE).color(GHOST()).absolute(view.x(f, w) + 3.0, h - 12.0));
            }
        }
    }
    let mut v = step;
    while v < db {
        labels.push(text(format!("{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 16.0, y(v) - 10.0));
        // The bottom corner is the frequency labels'.
        if y(-v) < h - 24.0 {
            labels.push(text(format!("−{v:.0}")).font(SCALE).color(GHOST()).absolute(w - 18.0, y(-v) + 2.0));
        }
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
    let numbered = |prefix: &str| p.name.strip_prefix(prefix).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    let words = if p.name.starts_with("Band ") || numbered("Filter ") || numbered("Tap ") { 2 } else if p.name.starts_with("Side band ") { 3 } else { 0 };
    let name = if words > 0 { p.name.splitn(words + 1, ' ').last().unwrap_or(p.name) } else { p.name };
    named_dial(owner, slot, b, index, color, name)
}

thread_local! {
    static NAMES: std::cell::RefCell<std::collections::HashSet<&'static str>> = Default::default();
}

/// `name` kept for the life of the program, once per distinct name, for labels that come from
/// files rather than code.
pub fn intern(name: &str) -> &'static str {
    NAMES.with(|n| {
        let mut n = n.borrow_mut();
        match n.get(name) {
            Some(&s) => s,
            None => {
                let s: &'static str = Box::leak(name.into());
                n.insert(s);
                s
            }
        }
    })
}

/// The dial for parameter `index`, labelled `name`.
pub fn named_dial(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color, name: &'static str) -> El {
    shown_dial(owner, slot, b, index, color, name, None)
}

/// As [`named_dial`], reading `shown` of its value when given, as a capture's knob reads in the
/// units it was captured in.
pub fn shown_dial(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color, name: &'static str, shown: Option<&dyn Fn(f32) -> String>) -> El {
    let p: Param = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let target = daw_core::modulation::ModTarget::Param(index as u16);
    let text = shown.map(|f| f(value));
    dial_reading(key, p, value, short_label(name), color, Some((owner, slot, target)), text, move |s: &mut State, v, g| s.change_builtin(owner, slot, name, g, |b| b.set(index, v)))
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
        "Depth 2" => "Spacing",
        "Env amount" => "Amount",
        "Env attack" => "Attack",
        "Env release" => "Release",
        n => n,
    }
}

/// A dial for any value with a [`Param`]'s range, `set` taking the new value. With a target it
/// shows the modulation moving it and takes modulation sources dropped on it.
pub fn mod_dial(key: String, p: Param, value: f32, label: &'static str, color: Color, target: Option<(Option<TrackId>, usize, daw_core::modulation::ModTarget)>, set: impl Fn(&mut State, f32, Gesture) + Clone + 'static) -> El {
    dial_reading(key, p, value, label, color, target, None, set)
}

#[allow(clippy::too_many_arguments)]
fn dial_reading(key: String, p: Param, value: f32, label: &'static str, color: Color, target: Option<(Option<TrackId>, usize, daw_core::modulation::ModTarget)>, text: Option<String>, set: impl Fn(&mut State, f32, Gesture) + Clone + 'static) -> El {
    let norm = p.normalise(value);
    let range = NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: p.normalise(p.default) as f64 };
    if let Some((o, sl, t)) = target {
        note_drawn(o, sl, t, &key);
    }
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
    let param = target.and_then(|(o, sl, t)| match t {
        daw_core::modulation::ModTarget::Param(i) => Some((o, sl, i)),
        _ => None,
    });
    let badge = param.and_then(|(o, sl, i)| midi_badge(o, sl, i));
    let face = crate::kit::dial_face_with(name, sh, super::typing::value(&key, text.unwrap_or_else(|| p.format(value)))).w(DIAL_W).children(badge);
    let wheel = set_norm.clone();
    let dial = crate::kit::drag_number(&key, norm as f64, range, face, name, set_norm).on_wheel(move |s: &mut State, e: WheelEvent, _| {
        let Some(to) = super::strip::wheel_value(s, super::strip::KNOB_WHEEL, &e, norm as f64, super::strip::KNOB_NOTCH, (0.0, 1.0)) else { return false };
        wheel(s, to, Gesture::Step);
        true
    });
    let dial = super::typing::typable(dial, &key, p, value, set);
    let dial = match param {
        Some((o, sl, i)) => crate::midi_learn::on_dial(dial, o, sl, i as usize),
        None => dial,
    };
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
    let current = s.chain(Some(id)).get(slot).is_some_and(|x| x.sidechain.is_some() || x.key_pair > 0);
    let name = super::chans::key_name(s, id, slot);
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
        .border(1.0, if current { CYAN().alpha(0.5) } else { fg(0.1) })
        .hover_fill(fg(0.08))
        .role("button")
        .label(format!("Sidechain key: {name}"))
        .child(text(name).font(SMALL).color(TEXT()).truncate())
        .child(crate::kit::icon::CHEVRON_DOWN.el(11.0, DIM()));
    let menu = move |s: &State| {
        let chosen = s.chain(Some(id)).get(slot).map_or("own".to_string(), super::chans::key_code);
        PopupMenu::picker(super::chans::key_options(s, id), &chosen)
    };
    crate::kit::on_menu(face, anchor, menu, move |s: &mut State, picked| super::chans::pick_key(s, id, slot, picked))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoomed_view_keeps_the_frequency_under_the_pointer_and_stays_in_range() {
        let w = 1000.0;
        let full = FreqView::FULL;
        assert!((full.f(full.x(1234.0, w), w) - 1234.0).abs() < 0.5);
        let at = full.x(1000.0, w);
        let v = full.zoomed(at, w, 4.0);
        assert!((v.octaves() - full.octaves() / 4.0).abs() < 1e-3);
        assert!((v.x(1000.0, w) - at).abs() < 0.5, "1 kHz stays under the pointer");
        assert!((v.x(v.f(321.0, w), w) - 321.0).abs() < 0.5, "x and f undo each other");
        let edge = full.zoomed(0.0, w, 4.0);
        assert!((edge.lo - full.lo).abs() < 1e-3, "zooming at the left edge keeps the bottom");
        let slid = v.panned(-w, w);
        assert!(slid.hi > v.hi && (slid.octaves() - v.octaves()).abs() < 1e-3, "dragging left slides up the range");
        assert!(slid.panned(-100.0 * w, w).hi <= WATCH_HIGH + 1e-2, "and stops at the top");
        assert_eq!(v.zoomed(at, w, 1e-6), FreqView::FULL, "zooming far out shows it all");
        assert!(full.zoomed(at, w, 1000.0).octaves() >= FreqView::MIN_OCTAVES - 1e-4);
        let [a, b] = v.span();
        assert!(a > 0.0 && b < 1.0 && b > a);
        assert!((region_drag_in(v, Part::Body, 500.0, 2000.0, 0.0, w).0 - 500.0).abs() < 0.5);
    }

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
