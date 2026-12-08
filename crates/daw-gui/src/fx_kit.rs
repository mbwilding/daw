//! The State-free parts every effect editor is built from: typed access to a built-in's
//! settings, the frequency display's geometry and drawing, cards, bars, switches, bands and
//! the sizes they share.

use crate::fx_host::FxHost;
use crate::kit::{Gesture, NumberRange};
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{self, Builtin, DynBand, EqBand, Param, Placement, WATCH_HIGH, WATCH_LOW};
use rune_ui::{Color, Cursor, Drag, El, Mods, Phase, Tx, WheelEvent, PopupItem, PopupMenu, Shape, col, el, row, text};

/// The gain change meters' full scale, in dB.
pub const CHANGE_DB: f32 = 24.0;

/// How tall the editors' displays are before the editor has been laid out.
pub const H: f32 = 196.0;
/// The least a display shrinks to before the editor scrolls instead.
pub const MIN_H: f32 = 110.0;
/// The title row, with the editor's modes beside its name.
pub const HEAD_H: f32 = 34.0;
/// The row of cards under the display.
pub const CARDS_H: f32 = 140.0;
pub const GAP: f32 = 8.0;

/// Widths every editor shares, so controls line up from card to card and editor to editor.
pub const DIAL_W: f32 = 60.0;
pub const PICK_W: f32 = 132.0;
pub const SWITCH_W: f32 = 92.0;
/// The height of a card's contents: three pickers stacked, or a row of dials.
pub const CARD_H: f32 = 100.0;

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

/// Which handle a press at a point in an area of a size picks up.
pub type Hit = fn(&Builtin, [f32; 2], [f32; 2]) -> Option<u8>;
/// Set a built-in, as it was when the drag began, for a handle moved by an offset within an
/// area of a size, from where it was picked up, finely with Shift.
pub type Apply = fn(&mut Builtin, u8, [f32; 2], [f32; 2], [f32; 2], bool);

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
pub const EDGE: f32 = 5.0;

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

/// The y of a gain change on a display `h` tall showing ±[`CHANGE_DB`].
pub fn change_y(db: f32, h: f32) -> f32 {
    change_y_in(db, h, CHANGE_DB)
}

/// The y of a gain change on a display `h` tall showing ±`range` dB.
pub fn change_y_in(db: f32, h: f32, range: f32) -> f32 {
    h / 2.0 - db.clamp(-range, range) / range * (h / 2.0)
}

/// A switch the size and type of a picker, with a light that glows in `color` while on.
pub fn switch(key: &str, label: &str, on: bool, color: Color, help: &str, w: f32) -> El {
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

/// The index of `b`'s parameter called `name`.
pub fn param_named(b: &Builtin, name: &str) -> Option<usize> {
    b.params().iter().position(|p| p.name == name)
}

/// A label laid over a graph, on a backing so the trace under it doesn't hide it.
pub fn tag(label: impl Into<String>, color: Color, x: f32, y: f32) -> El {
    row().absolute(x, y).px(4.0).py(1.0).radius(4.0).fill(WELL().alpha(0.82)).child(text(label.into()).font(SCALE).color(color))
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

pub fn triangles_to(line: &[[f32; 2]], base: f32) -> Vec<[f32; 2]> {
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

pub fn hz_label(f: f32) -> String {
    if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }
}

/// How tall the strip along a display's bottom that zooms its frequency axis is.
pub const ZOOM_H: f32 = 14.0;

/// The lines of a display's grid: each frequency, and every `step` dB up to `db` either side.
pub fn grid(v: FreqView, w: f32, h: f32, db: f32, step: f32) -> Shape {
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
pub fn scale(view: FreqView, w: f32, h: f32, db: f32, step: f32) -> Vec<El> {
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
pub fn arc_in(norm: f32, bipolar: bool, color: Color, r: f32) -> Shape {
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

/// A modulation ring outside a dial's arc: how far the slot can move it, and where it is now.
pub fn mod_ring(sh: Shape, norm: f32, amount: f32, live: f32, bipolar: bool, r: f32, color: Color) -> Shape {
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

/// Whether the keys held ask for the second thing a wheel does, the Ctrl or Cmd one.
pub fn second(m: Mods) -> bool {
    m.ctrl || m.cmd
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

/// The settings of the built-in in a chain's slot, when it is that kind.
pub fn read<T: Settings>(s: &impl FxHost, owner: Option<TrackId>, slot: usize) -> Option<T> {
    T::of(&s.builtin(owner, slot)?)
}

/// Change the settings of the built-in in a chain's slot, when it is that kind.
pub fn change<T: Settings>(s: &mut impl FxHost, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut T)) {
    s.change_builtin(owner, slot, label, g, |b| {
        if let Some(x) = T::of_mut(b) {
            f(x);
        }
    });
}

/// A button naming the current choice that opens a menu of them all.
pub fn picker<T: Copy + PartialEq + 'static, S: FxHost>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, pick: impl Fn(&mut S, T) + 'static) -> El {
    choice_dropdown(key, all, name, current, color, PICK_W, pick)
}

/// A [`picker`] `w` points wide, its choice cut short to fit, for tight rows.
pub fn picker_w<T: Copy + PartialEq + 'static, S: FxHost>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, w: f32, pick: impl Fn(&mut S, T) + 'static) -> El {
    choice_dropdown(key, all, name, current, color, w, pick).w(w)
}

pub fn choice_dropdown<T: Copy + PartialEq + 'static, S: FxHost>(key: &str, all: &'static [T], name: fn(T) -> &'static str, current: T, color: Option<Color>, w: f32, pick: impl Fn(&mut S, T) + 'static) -> El {
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    dropdown_w(key, w, all.get(at).map_or("", |v| name(*v)), color, move |_| PopupMenu::picker(all.iter().enumerate().map(|(i, v)| (i.to_string(), name(*v))), &at.to_string()), move |s, p| {
        if let Some(v) = p.parse::<usize>().ok().and_then(|i| all.get(i)) {
            pick(s, *v);
        }
    })
}

/// Picks how far either side of 0 dB a display shows, from `ranges`.
pub fn range_picker<S: FxHost>(key: &str, ranges: &'static [f32], current: f32, pick: impl Fn(&mut S, f32) + 'static) -> El {
    picker(key, ranges, range_name, current, None, pick).help("How far the display shows either side of 0 dB")
}

/// A dropdown over `options` by name, `at` being chosen; `pick` gets the index chosen.
pub fn choices<S: FxHost>(key: &str, options: &'static [&'static str], at: usize, color: Option<Color>, pick: impl Fn(&mut S, usize) + 'static) -> El {
    dropdown(key, options.get(at).copied().unwrap_or(""), color, move |_| PopupMenu::picker(options.iter().enumerate().map(|(i, v)| (i.to_string(), *v)), &at.to_string()), move |s, p| {
        if let Ok(i) = p.parse::<usize>() {
            pick(s, i);
        }
    })
}

/// The face every effect picker shares, naming `current`, opening `menu` when pressed.
pub fn dropdown<S: FxHost>(key: &str, current: &'static str, color: Option<Color>, menu: impl Fn(&S) -> PopupMenu + 'static, pick: impl Fn(&mut S, &str) + 'static) -> El {
    dropdown_w(key, PICK_W, current, color, menu, pick)
}

/// A [`dropdown`] at least `w` points wide, its name cut short to fit.
pub fn dropdown_w<S: FxHost>(key: &str, w: f32, current: &'static str, color: Option<Color>, menu: impl Fn(&S) -> PopupMenu + 'static, pick: impl Fn(&mut S, &str) + 'static) -> El {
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

/// Drag a handle of a built-in's display: one undo step per drag.
#[allow(clippy::too_many_arguments)]
pub fn grab(s: &mut impl FxHost, d: &Drag, tx: &Tx, owner: Option<TrackId>, slot: usize, label: &'static str, hit: Hit, apply: Apply) {
    match d.phase {
        Phase::Down => {
            let Some(b) = s.builtin(owner, slot) else { return };
            let Some(h) = hit(&b, [d.start_x, d.start_y], [d.w, d.h]) else { return };
            *s.fx_grab() = Some((h, b));
            s.change_builtin(owner, slot, label, Gesture::Begin, |_| {});
        }
        Phase::Move => {
            let Some((h, start)) = *s.fx_grab() else { return };
            let fine = tx.mods().shift;
            let k = if fine { 0.15 } else { 1.0 };
            let (from, by, size) = ([d.start_x, d.start_y], [d.dx * k, d.dy * k], [d.w, d.h]);
            s.change_builtin(owner, slot, label, Gesture::Update, |b| {
                *b = start;
                apply(b, h, from, by, size, fine);
            });
        }
        Phase::Up => {
            if s.fx_grab().take().is_some() {
                s.change_builtin(owner, slot, label, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit }, |_| {});
            }
        }
    }
}

/// A switch, lit in `color` while on. Switches share a width so a column of them lines up.
pub fn toggle<S: FxHost>(key: &str, label: &str, on: bool, color: Color, help: &str, press: impl Fn(&mut S) + 'static) -> El {
    switch(key, label, on, color, help, SWITCH_W.max(36.0 + 7.0 * label.chars().count() as f32)).on_press(press)
}

/// The phase mode picker, and the filter length picker beside it while the mode is linear phase.
pub fn phase_pickers<T: Copy + PartialEq + 'static, S: FxHost>(
    prefix: &str,
    all: &'static [T],
    name: fn(T) -> &'static str,
    phase: T,
    resolution: Option<fx::Resolution>,
    pick: impl Fn(&mut S, T) + Clone + 'static,
    pick_resolution: impl Fn(&mut S, fx::Resolution) + Clone + 'static,
) -> Vec<El> {
    let length = resolution.map(|r| picker(&format!("{prefix}-resolution"), &fx::Resolution::ALL, fx::Resolution::name, r, None, pick_resolution));
    std::iter::once(picker(&format!("{prefix}-phase"), all, name, phase, Some(TEAL()), pick)).chain(length).collect()
}

/// Where the wheel turns effect knobs, plugin sliders and send controls, and how far a notch
/// turns a knob from 0 to 1 there.
pub const KNOB_WHEEL: &str = "knob-wheel";
pub const KNOB_NOTCH: f64 = 0.04;

/// The colour a kind of modulation source draws in.
pub fn mod_color(kind: &daw_core::modulation::SourceKind) -> Color {
    use daw_core::modulation::SourceKind;
    match kind {
        SourceKind::Lfo(_) => TEAL(),
        SourceKind::Envelope(_) => AMBER(),
        SourceKind::Follower(_) => CYAN(),
        SourceKind::Midi(_) => VIOLET(),
        SourceKind::Xy(_) => ORANGE(),
    }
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
pub fn drawn() -> Option<(Option<TrackId>, usize)> {
    MODS.with(|v| v.borrow().as_ref().map(|v| (v.owner, v.slot)))
}


/// Where each slot moving `target` takes it, as (colour, amount, live offset) in normalised units.
pub fn rings(owner: Option<TrackId>, slot: usize, target: daw_core::modulation::ModTarget) -> Vec<(Color, f32, f32, bool)> {
    MODS.with(|v| {
        let v = v.borrow();
        let Some(v) = v.as_ref().filter(|v| v.owner == owner && v.slot == slot) else { return Vec::new() };
        v.m.slots
            .iter()
            .filter(|sl| sl.on && sl.target == target)
            .filter_map(|sl| {
                let src = v.m.sources.get(sl.source as usize)?;
                let live = v.live.get(sl.source as usize * 2 + (sl.output as usize & 1)).copied().unwrap_or(0.0);
                Some((mod_color(&src.kind), sl.amount, sl.amount * live, src.kind.bipolar()))
            })
            .collect()
    })
}


pub fn note_drawn(owner: Option<TrackId>, slot: usize, t: daw_core::modulation::ModTarget, key: &str) {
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
pub fn midi_badge(owner: Option<TrackId>, slot: usize, param: u16) -> Option<El> {
    MODS.with(|v| {
        let v = v.borrow();
        let v = v.as_ref().filter(|v| v.owner == owner && v.slot == slot)?;
        let mapped = v.midi.iter().find(|(p, _)| *p == param).map(|(_, c)| c.label());
        let learning = v.learning == Some(param);
        midi_dot(learning, mapped, DIAL_W)
    })
}


/// Dials for a built-in's parameters, by index.
pub fn knobs<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> Vec<El> {
    knobs_in::<S>(owner, slot, b, indices, TEAL())
}


/// Dials lit in `color`, for a band's own parameters.
pub fn knobs_in<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>, color: Color) -> Vec<El> {
    indices.into_iter().filter(|&i| i < b.params().len()).map(|i| dial::<S>(owner, slot, b, i, color)).collect()
}


/// A card of dials.
pub fn knob_group<S: FxHost>(title: &str, owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> El {
    group(title, knobs::<S>(owner, slot, b, indices))
}


/// A dial for one of a built-in's parameters, lit in `color`: drag up and down, scroll, or step
/// with the arrow keys, Shift for fine; double click to reset. Drop a modulation source on it
/// to modulate it.
pub fn dial<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color) -> El {
    let p: Param = b.params()[index];
    let numbered = |prefix: &str| p.name.strip_prefix(prefix).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    let words = if p.name.starts_with("Band ") || numbered("Filter ") || numbered("Tap ") { 2 } else if p.name.starts_with("Side band ") { 3 } else { 0 };
    let name = if words > 0 { p.name.splitn(words + 1, ' ').last().unwrap_or(p.name) } else { p.name };
    named_dial::<S>(owner, slot, b, index, color, name)
}


/// The dial for parameter `index`, labelled `name`.
pub fn named_dial<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color, name: &'static str) -> El {
    shown_dial::<S>(owner, slot, b, index, color, name, None)
}


/// As [`named_dial`], reading `shown` of its value when given, as a capture's knob reads in the
/// units it was captured in.
pub fn shown_dial<S: FxHost>(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color, name: &'static str, shown: Option<&dyn Fn(f32) -> String>) -> El {
    let p: Param = b.params()[index];
    let value = b.get(index).unwrap_or(p.default);
    let key = format!("fx-{}-{slot}-{index}", owner.map_or(0, |t| t.0));
    let target = daw_core::modulation::ModTarget::Param(index as u16);
    let text = shown.map(|f| f(value));
    dial_reading(key, p, value, short_label(name), color, Some((owner, slot, target)), text, move |s: &mut S, v, g| s.change_builtin(owner, slot, name, g, |b| b.set(index, v)))
}


/// A dial for any value with a [`Param`]'s range, `set` taking the new value. With a target it
/// shows the modulation moving it and takes modulation sources dropped on it.
pub fn mod_dial<S: FxHost>(key: String, p: Param, value: f32, label: &'static str, color: Color, target: Option<(Option<TrackId>, usize, daw_core::modulation::ModTarget)>, set: impl Fn(&mut S, f32, Gesture) + Clone + 'static) -> El {
    dial_reading(key, p, value, label, color, target, None, set)
}

#[allow(clippy::too_many_arguments)]
pub fn dial_reading<S: FxHost>(key: String, p: Param, value: f32, label: &'static str, color: Color, target: Option<(Option<TrackId>, usize, daw_core::modulation::ModTarget)>, text: Option<String>, set: impl Fn(&mut S, f32, Gesture) + Clone + 'static) -> El {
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
        move |s: &mut S, v: f64, g: Gesture| set(s, p.denormalise(v as f32), g)
    };
    let param = target.and_then(|(o, sl, t)| match t {
        daw_core::modulation::ModTarget::Param(i) => Some((o, sl, i)),
        _ => None,
    });
    let badge = param.and_then(|(o, sl, i)| midi_badge(o, sl, i));
    let face = crate::kit::dial_face_with(name, sh, crate::typing::value::<S>(&key, text.unwrap_or_else(|| p.format(value)))).w(DIAL_W).children(badge);
    let wheel = set_norm.clone();
    let dial = crate::kit::drag_number(&key, norm as f64, range, face, name, set_norm).on_wheel(move |s: &mut S, e: WheelEvent, _| {
        let Some(to) = s.wheel_notches(KNOB_WHEEL, &e).map(|n| (norm as f64 + n as f64 * KNOB_NOTCH).clamp(0.0, 1.0)) else { return false };
        wheel(s, to, Gesture::Step);
        true
    });
    let dial = crate::typing::typable(dial, &key, p, value, set);
    match target {
        Some((owner, slot, t)) => S::dial_hooks(dial, owner, slot, t),
        None => dial,
    }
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
