//! A chain as blocks on a grid, as on an amp modeller: the input on the left, the output on the
//! right, and cables between, with dots running along them while sound flows. Paths split and
//! merge: press a cable's plus to put a block on it, drag a block onto one to move it there,
//! and drag from a block's output to another block to send it there too.

use super::fx_chain::FxCmd;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::flow::{self, From};
use daw_core::fx::{Builtin, Oversampling};
use daw_core::{FxSlot, TrackId};
use rune_ui::{Color, DragPayload, El, ElementShader, LineCap, Path, PopupItem, PopupMenu, ShaderSpec, Shape, Tx, canvas, col, el, row, text};

/// The narrowest and widest a block gets: each is as wide as its name, up to the widest.
const BW_MIN: f32 = 58.0;
const BW_MAX: f32 = 200.0;
const GX: f32 = 44.0;
const PAD: f32 = 6.0;
const IO: f32 = 44.0;

thread_local! {
    static FLOW: ShaderSpec = ShaderSpec::new(include_str!("blockflow.wgsl"));
}

/// Where a new block goes: on the cable from one place into a block (the output with `None`),
/// or on a path of its own beside the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Wire(From, Option<usize>),
    Branch(From),
    Beside(usize),
}

/// A block being dragged onto a cable.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BlockDrag(usize);

/// A cable being pulled from a block's output, or the input's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WireDrag(From);

/// Put `slot` into `fx` where `place` says, at the end with `None`. Returns its index.
pub fn put(fx: &mut Vec<FxSlot>, slot: FxSlot, place: Option<Place>) -> usize {
    match place {
        Some(Place::Wire(from, to)) => flow::insert(fx, from, to, slot),
        Some(Place::Branch(from)) => flow::branch(fx, from, slot),
        Some(Place::Beside(k)) if k < fx.len() => flow::beside(fx, k, slot),
        _ => {
            fx.push(slot);
            fx.len() - 1
        }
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

/// Put `new` in `old`'s place, as REAPER's "Replace FX": it keeps the slot's id, where it sits
/// in the chain, its bypass, pins and wet.
pub fn replace(old: &mut FxSlot, new: FxSlot) {
    let keep = std::mem::replace(old, new);
    old.sidechain = keep.sidechain;
    old.key_pair = keep.key_pair;
    (old.id, old.inputs, old.out, old.out_chans, old.bypass, old.pins, old.wet) = (keep.id, keep.inputs, keep.out, keep.out_chans, keep.bypass, keep.pins, keep.wet);
}

/// Each slot's column and row, how many of each there are, and how tall a block is: full
/// blocks show what they play and their level, short ones only their name.
pub struct Grid {
    pub at: Vec<(usize, usize)>,
    pub rows: usize,
    pub tall: bool,
    bh: f32,
    gy: f32,
    /// Each column's left edge from the first column's and its width, the widest of its blocks.
    cols_x: Vec<(f32, f32)>,
    wires: Vec<Wire>,
}

/// How wide a block needs to be for `f`'s name beside its power switch, roughly.
fn block_w(f: &FxSlot) -> f32 {
    (f.name.chars().count() as f32 * 7.6 + 48.0).clamp(BW_MIN, BW_MAX)
}

/// How tall the board is with full blocks, so a panel can tell whether they fit.
pub fn tall_height(chain: &[FxSlot]) -> f32 {
    let g = grid(chain, true);
    size(&g)[1]
}

pub fn grid(chain: &[FxSlot], tall: bool) -> Grid {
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
    let (bh, gy) = if tall { (52.0, 12.0) } else { (30.0, 8.0) };
    let n = cols.iter().max().map_or(0, |c| c + 1);
    let mut widths = vec![BW_MIN; n];
    for (f, &c) in chain.iter().zip(&cols) {
        widths[c] = widths[c].max(block_w(f));
    }
    let cols_x = widths.iter().scan(0.0, |x, &w| {
        let at = *x;
        *x += w + GX;
        Some((at, w))
    }).collect();
    let mut g = Grid { rows: at.iter().map(|a| a.1 + 1).max().unwrap_or(1), at, tall, bh, gy, cols_x, wires: Vec::new() };
    for (from, to, gain, mapped) in cables(chain) {
        let a = out_of(&g, from);
        let b = into(&g, from, to, size(&g)[0]);
        let curves = route(&mut g, a, b);
        g.wires.push(Wire { from, to, gain, mapped, curves });
    }
    g
}

fn block_xy(g: &Grid, (c, r): (usize, usize)) -> [f32; 2] {
    [PAD + IO + GX + g.cols_x[c].0, PAD + r as f32 * (g.bh + g.gy)]
}

fn block_wide(g: &Grid, k: usize) -> f32 {
    g.cols_x[g.at[k].0].1
}

fn size(g: &Grid) -> [f32; 2] {
    let across = g.cols_x.last().map_or(0.0, |&(x, w)| x + w + GX);
    [PAD * 2.0 + IO * 2.0 + GX + across, PAD * 2.0 + g.rows as f32 * (g.bh + g.gy) - g.gy]
}

fn out_of(g: &Grid, f: From) -> [f32; 2] {
    match f {
        From::Input => [PAD + IO, PAD + g.bh / 2.0],
        From::Slot(j) => {
            let [x, y] = block_xy(g, g.at[j]);
            [x + block_wide(g, j), y + g.bh / 2.0]
        }
    }
}

/// Where a cable from `from` ends: at block `to`, or level with `from` at the output, which
/// spans every row so each path runs straight into it.
fn into(g: &Grid, from: From, to: Option<usize>, w: f32) -> [f32; 2] {
    match to {
        Some(k) => {
            let [x, y] = block_xy(g, g.at[k]);
            [x, y + g.bh / 2.0]
        }
        None => [w - PAD - IO, out_of(g, from)[1]],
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

// A removed effect can leave a dry path spanning several columns. Turn in the
// gaps between columns and keep the plus and the moving dots on the same path.
fn route(g: &mut Grid, a: [f32; 2], b: [f32; 2]) -> Vec<Curve> {
    let blocked = g.at.iter().any(|&pos| {
        let [x, y] = block_xy(g, pos);
        x > a[0] && x < b[0] && y < a[1].max(b[1]) && y + g.bh > a[1].min(b[1])
    });
    if !blocked {
        return vec![handles(a, b)];
    }
    let y = PAD + g.rows as f32 * (g.bh + g.gy) + g.bh / 2.0;
    g.rows += 1;
    let left = [a[0] + GX, y];
    let right = [b[0] - GX, y];
    vec![handles(a, left), handles(left, right), handles(right, b)]
}

fn handles(a: [f32; 2], b: [f32; 2]) -> Curve {
    let bend = ((b[0] - a[0]).abs() * 0.5).max(30.0);
    [a, [a[0] + bend, a[1]], [b[0] - bend, b[1]], b]
}

// Match the shader's arc length so dots keep their phase through bends.
fn curve_length([a, b, c, d]: Curve) -> f32 {
    if a[1] == d[1] { return d[0] - a[0]; }
    let mut prev = a;
    let mut length = 0.0;
    for i in 1..=40 {
        let t = i as f32 / 40.0;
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

pub(super) fn toggle_bypass(s: &mut State, owner: Option<TrackId>, k: usize) {
    s.change_chain(owner, "Bypass", Gesture::Step, |fx| {
        if let Some(x) = fx.get_mut(k) { x.bypass = !x.bypass; }
    })
}

/// The same on/bypass switch on the chain and each mixer insert.
pub(super) fn power_switch(key: String, f: &FxSlot, size: f32) -> El {
    let (ink, state, action) = if f.bypass {
        (AMBER_TEXT(), "bypassed", "Enable")
    } else {
        (TEAL(), "on", "Bypass")
    };
    el().key(key).size(size, size).center().radius(5.0)
        .fill(ink.alpha(0.12)).border(1.0, ink.alpha(0.38)).hover_fill(ink.alpha(0.26))
        .child(crate::kit::icon::POWER.el(13.0, ink))
        .role("switch")
        .label(format!("{} {state}", f.name))
        .help(format!("{action} {} without removing it", f.name))
}

fn block(s: &State, g: &Grid, owner: Option<TrackId>, k: usize, f: &FxSlot, focused: bool) -> El {
    let color = tint(f);
    let on = !f.bypass;
    let power = power_switch(format!("block-on-{k}"), f, if g.tall { 20.0 } else { 16.0 })
        .on_press(move |s: &mut State| toggle_bypass(s, owner, k));
    let bw = block_wide(g, k);
    let detail = g.tall.then(|| subtitle(s, f)).flatten();
    let top = if !g.tall { 7.0 } else if detail.is_some() { 5.0 } else { (g.bh - 20.0) / 2.0 };
    let meter = el().absolute(8.0, g.bh - 7.0).h(3.0).w(bw - 16.0).radius(1.5).fill(fg(0.06)).child(el().h_full().w_full().radius(1.5).fill(color.alpha(if on { 0.9 } else { 0.25 })).live_w_frac(level(s, From::Slot(k))));
    let face = col()
        .key(format!("block-{k}"))
        .size(bw, g.bh)
        .pl(if g.tall { 8.0 } else { 7.0 }).pr(12.0).pt(top)
        .gap(2.0)
        .radius(12.0)
        .fill(if focused { color.alpha(0.16) } else { fg(0.035) })
        .border(if focused { 1.5 } else { 1.0 }, if focused { color.alpha(0.8) } else { color.alpha(if on { 0.35 } else { 0.12 }) })
        .hover_fill(color.alpha(0.1))
        .role("button")
        .label(f.name.clone())
        .help("Click to edit, drag onto a cable to move it there, right click for more")
        .child(row().gap(6.0).center_y().child(power).child(text(f.name.clone()).font(BODY).color(if on { TEXT() } else { FAINT() }).truncate().grow(1.0).min_w(0.0)).children(oversample_badge(f)))
        .children(detail.map(|t| text(t).font(TINY).color(if on { TEXT_2() } else { GHOST() }).truncate().min_w(0.0)))
        .children(g.tall.then_some(meter))
        .on_press(move |s: &mut State| s.fx_focus = Some(k))
        .focusable(true)
        // Delete on a picked block removes it, as in REAPER's FX chain, not the arrange's items.
        .on_key(move |s: &mut State, e: &rune_ui::KeyEvent, tx: &mut Tx| {
            let plain = !e.mods.cmd && !e.mods.alt && !e.mods.ctrl && !e.mods.shift;
            if plain && matches!(e.key, rune_ui::Key::Delete | rune_ui::Key::Backspace) {
                remove(s, owner, k);
                return true;
            }
            if plain && e.key == rune_ui::Key::Enter && s.chain(owner).get(k).is_some_and(FxSlot::is_container) {
                s.fx_focus = Some(k);
                s.fx_command(FxCmd::Open);
                return true;
            }
            let Some(c) = FxCmd::keyed(e, tx) else { return false };
            s.fx_focus = Some(k);
            if let Some(ui) = s.fx_command(c) {
                super::fx_chain::finish(s, ui, tx);
            }
            true
        })
        .on_double_press(move |s: &mut State| {
            if s.chain(owner).get(k).is_some_and(FxSlot::is_container) {
                s.fx_focus = Some(k);
                s.fx_command(FxCmd::Open);
            }
        })
        .on_secondary_press(move |s: &mut State, _, tx: &mut Tx| block_menu(s, owner, k, tx))
        .drag_payload(BlockDrag(k))
        .drag_preview_label(f.name.clone())
        .accepts_payload(move |_: &State, p: &DragPayload| p.downcast_ref::<WireDrag>().is_some_and(|w| w.0 != From::Slot(k)))
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
            if let Some(w) = p.downcast_ref::<WireDrag>() {
                let from = w.0;
                let mut refused = false;
                s.rewire(owner, "Connect blocks", |fx| {
                    refused = !flow::connect(fx, from, k);
                    None
                });
                if refused {
                    s.notice = Some("That would feed the block back into itself".into());
                }
            }
        });
    let port = port(&format!("block-port-{k}"), color, From::Slot(k), owner);
    el().size(bw + 8.0, g.bh).child(face.absolute(0.0, 0.0)).child(port.absolute(bw - 6.0, g.bh / 2.0 - 7.0))
}

/// A block's output: drag it onto another block to send there too, or press it to start a new
/// path from here.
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
        .label("Output")
        .help("Press to send this to a new parallel path, or drag onto a block to feed it too")
        .drag_payload(WireDrag(from))
        .drag_preview_label("Send to…")
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.fx_place = Some(Place::Branch(from));
            s.open_fx_picker(owner, tx);
        })
}

/// A block's right click menu, in the order of REAPER 7.86's FX chain menu, with what only a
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
    let menu = super::fx_chain::menu(s, owner, Some(k), true, |m| m.item(PopupItem::new("duplicate", "Duplicate beside")).item(PopupItem::new("parallel", "Add FX in parallel with this…")).item(PopupItem::new("split-off", "Send this to a new parallel path…")).children_if(merges, |m| m.item(PopupItem::new("unmerge", "Hear only the first cable"))))
        .submenu(format!("Chain oversampling ({})", chain_os.short()), oversample_menu("os-all", Some(chain_os)))
        .submenu(format!("FX instance oversampling ({})", oversample.short()), oversample_menu("os", Some(oversample)));
    let menu = super::fx_chain::menu_tail(s, owner, Some(k), menu)
        .separator()
        .item(PopupItem::new("pins", if pins { "Pin connector… (routed)" } else { "Pin connector…" }))
        .item(PopupItem::new("capture", "Capture as a model…").enabled(!notes));
    let anchor = format!("block-{k}");
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor.clone(), move |s: &mut State, picked, tx| match picked {
        Some("add") => {
            let chain = s.chain(owner);
            let to = (0..chain.len()).find(|&j| flow::sources(chain, j).any(|(f, _)| f == From::Slot(k)));
            s.fx_place = Some(Place::Wire(From::Slot(k), to));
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
        Some("duplicate") => s.rewire(owner, "Duplicate block", |fx| {
            let copy = fx.get(k)?.duplicate();
            let from = flow::sources(fx, k).next().map_or(From::Input, |(f, _)| f);
            Some(flow::branch(fx, from, copy))
        }),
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

/// Hover a cable to insert in series or branch to Out. The inline plus also
/// takes drops and opens the cable menu on right click.
fn plug(owner: Option<TrackId>, n: usize, wire: &Wire) -> El {
    let Wire { from, to, gain, mapped, .. } = *wire;
    let [a, _, _, b] = wire.curves[wire.curves.len() / 2];
    let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let width = if a[1] == b[1] { b[0] - a[0] } else { GX };
    let x = width * 0.5;
    let key = format!("block-wire-{n}");
    let menu_anchor = key.clone();
    let fork = from != From::Input || to.is_some();
    let insert = el()
        .key(key)
        .absolute(if fork { x - 15.0 } else { x - 9.0 }, 1.0)
        .focusable(true).press_on_return()
        .size(18.0, 18.0)
        .radius(9.0)
        .center()
        .fill(PANEL())
        .border(1.0, fg(0.18))
        .hover_fill(CYAN().alpha(0.3))
        .group_opacity(if gain != 0.0 || mapped { 1.0 } else { 0.0 }, 1.0)
        .role("button")
        .label("Insert FX in series")
        .help("Press to put a block here, drop a block to move it here, right click for the cable's level and channels")
        .child(text(if gain != 0.0 { format!("{gain:+.0}") } else if mapped { "ch".into() } else { "+".into() }).font(TINY).color(if gain != 0.0 || mapped { AMBER_TEXT() } else { DIM() }))
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.fx_place = Some(Place::Wire(from, to));
            s.open_fx_picker(owner, tx);
        })
        .on_secondary_press(move |_: &mut State, _, tx: &mut Tx| {
            let Some(to) = to else {
                let From::Slot(k) = from else { return };
                let menu = PopupMenu::new().item(PopupItem::new("chans", "Channels…")).item(PopupItem::new("cut", "Remove cable"));
                tx.popup_menu(menu, &menu_anchor, move |s: &mut State, picked, _| {
                    if picked == Some("chans") {
                        s.routing = Some(super::pins::Routing::Cable(from, None));
                    } else if picked == Some("cut") {
                        let mut refused = false;
                        s.rewire(owner, "Remove cable", |fx| {
                            refused = !flow::cut_output(fx, k);
                            None
                        });
                        if refused {
                            s.notice = Some("Its only way out: it would go nowhere".into());
                        }
                    }
                });
                return;
            };
            let menu = [-12.0, -6.0, -3.0, 0.0, 3.0, 6.0].into_iter().fold(PopupMenu::new(), |m, db: f32| m.item(PopupItem::new(format!("{db}"), if db == 0.0 { "Level 0 dB".to_string() } else { format!("Level {db:+} dB") }))).separator().item(PopupItem::new("chans", "Channels…")).item(PopupItem::new("cut", "Remove cable"));
            tx.popup_menu(menu, &menu_anchor, move |s: &mut State, picked, _| match picked {
                Some("chans") => s.routing = Some(super::pins::Routing::Cable(from, Some(to))),
                Some("cut") => s.rewire(owner, "Remove cable", |fx| {
                    flow::disconnect(fx, from, to);
                    None
                }),
                Some(v) => {
                    if let Ok(db) = v.parse::<f32>() {
                        s.rewire(owner, "Cable level", |fx| {
                            flow::set_gain(fx, from, to, db);
                            None
                        });
                    }
                }
                None => {}
            });
        })
        .accepts_payload(|_: &State, p: &DragPayload| p.downcast_ref::<BlockDrag>().is_some())
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, tx: &mut Tx| {
            if let Some(&BlockDrag(k)) = p.downcast_ref::<BlockDrag>() {
                if tx.mods().ctrl || tx.mods().cmd {
                    s.capture_plugins();
                    s.rewire(owner, "Copy block", |fx| {
                        let mut copy = fx.get(k)?.duplicate();
                        daw_core::container::visit_mut(std::slice::from_mut(&mut copy), &mut |x| x.id = 0);
                        (copy.inputs, copy.out, copy.out_chans) = (Vec::new(), false, None);
                        Some(flow::insert(fx, from, to, copy))
                    });
                } else {
                    s.rewire(owner, "Move block", |fx| flow::shift(fx, k, from, to));
                }
            }
        });
    let controls = el().absolute(mid[0] - x, mid[1] - 10.0).size(width, 29.0).hover_group();
    if !fork {
        return controls.child(insert);
    }
    let stem = Path::new().move_to([9.0, 10.0]).cubic_to([16.0, 10.0], [14.0, 19.0], [24.0, 19.0]);
    let shape = Shape::new().view_box(36.0, 29.0).stroke_path(&stem, 1.6, LineCap::Round, VIOLET());
    controls.child(canvas(shape).absolute(x - 15.0, 0.0).size(36.0, 29.0).group_opacity(0.0, 1.0))
        .child(insert)
        .child(el().key(format!("block-branch-{n}")).absolute(x + 3.0, 10.0).size(18.0, 18.0)
            .radius(9.0).center().fill(PANEL()).border(1.0, VIOLET()).hover_fill(VIOLET().alpha(0.4))
            .group_opacity(0.0, 1.0).role("button").focusable(true).press_on_return()
            .label("Add parallel FX to Out").help("Split here and send a new effect directly to Out. Keep the existing path.")
            .child(text("+").font(NAME).color(VIOLET()))
            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                s.fx_place = Some(Place::Branch(from));
                s.open_fx_picker(owner, tx);
            }))
}

fn io_node(key: &str, label: &str, x: f32, y: f32, h: f32) -> El {
    col().key(key).absolute(x, y).size(IO, h).hover_fill(fg(0.06)).center().radius(10.0).fill(fg(0.03)).border(1.0, fg(0.08)).child(text(label).font(TINY).color(DIM()))
}

/// The chain as blocks, full height with `tall`.
pub fn view(s: &State, owner: Option<TrackId>, focus: Option<usize>, tall: bool) -> El {
    let chain = s.chain(owner);
    let g = grid(chain, tall);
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
    let mut board = el().key("blocks").size(w, h).child(canvas(sh).absolute(0.0, 0.0).size(w, h));
    for wire in &g.wires {
        let f = wire.from;
        let mut offset = 0.0;
        for (i, &[a, b, c, d]) in wire.curves.iter().enumerate() {
            let (lo, hi) = ([a[0].min(d[0]) - 6.0, a[1].min(d[1]) - 6.0], [a[0].max(d[0]) + 6.0, a[1].max(d[1]) + 6.0]);
            let (bw, bh) = (hi[0] - lo[0], hi[1] - lo[1]);
            let local = |p: [f32; 2]| [(p[0] - lo[0]) / bw, (p[1] - lo[1]) / bh];
            let color = match f {
                From::Slot(j) => tint(&chain[j]),
                From::Input => CYAN(),
            };
            let shader = FLOW.with(|sp| ElementShader::new(sp.clone())).uniform_color(color).uniform_vec4([local(a)[0], local(a)[1], local(b)[0], local(b)[1]]).uniform_vec4([local(c)[0], local(c)[1], local(d)[0], local(d)[1]]).uniform_vec4([bh, offset, (i == 0) as u8 as f32, (i + 1 == wire.curves.len()) as u8 as f32]).with_clock();
            board = board.child(el().absolute(lo[0], lo[1]).size(hi[0] - lo[0], hi[1] - lo[1]).fill(fg(0.0).alpha(0.001)).shader(shader).live_opacity(level(s, f)));
            if i + 1 < wire.curves.len() { offset += curve_length([a, b, c, d]); }
        }
    }
    board = board.child(io_node("blocks-in", "In", PAD, PAD, g.bh)).child(port("blocks-in-port", CYAN(), From::Input, owner).absolute(PAD + IO - 7.0, PAD + g.bh / 2.0 - 7.0)).child(
        io_node("blocks-out", "Out", w - PAD - IO, PAD, h - 2.0 * PAD)
            .help("Drop a block's output here to play it at the output too")
            .accepts_payload(|_: &State, p: &DragPayload| matches!(p.downcast_ref::<WireDrag>(), Some(WireDrag(From::Slot(_)))))
            .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
                if let Some(&WireDrag(From::Slot(k))) = p.downcast_ref::<WireDrag>() {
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
    }
    for (n, wire) in g.wires.iter().enumerate() {
        board = board.child(plug(owner, n, wire));
    }
    board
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
    fn removing_a_parallel_effect_routes_the_remaining_dry_cable_around_the_block() {
        let mut fx = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        let delay = flow::beside(&mut fx, 1, slot("Delay"));
        flow::remove(&mut fx, delay);
        for tall in [true, false] {
            let g = grid(&fx, tall);
            let dry = g.wires.iter().find(|w| w.from == From::Slot(0) && w.to == Some(2)).unwrap();
            assert_eq!(dry.curves.len(), 3);
            let [a, _, _, b] = dry.curves[1];
            let [x, y] = block_xy(&g, g.at[1]);
            assert!(a[1] > y + g.bh && b[1] == a[1]);
            assert!(a[0] <= x && b[0] >= x + block_wide(&g, 1) - 0.01);
            assert!(a[1] + 18.0 <= size(&g)[1]);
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
    fn parallel_paths_take_rows_of_their_own() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        flow::branch(&mut chain, From::Slot(0), slot("Delay"));
        let g = grid(&chain, true);
        let delay = chain.iter().position(|s| s.name == "Delay").unwrap();
        assert_eq!((g.cols_x.len(), g.rows), (3, 2));
        assert_eq!(g.at[delay], (1, 1), "beside the amp, under it");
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

    #[test]
    fn a_blocks_right_click_menu_follows_reapers_fx_chain_menu_and_renames_it() {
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
        let items: Vec<String> = rt.elements().iter().filter_map(|e| e.key.as_deref()?.strip_prefix("popup-item-").map(str::to_owned)).collect();
        assert_eq!(items[..5], ["add", "fx-replace", "fx-add-container", "fx-move-to-container", "duplicate"], "REAPER's order: {items:?}");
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
        assert_eq!((input, &levels[..3]), (0.05, &[0.1, 0.3, 0.4][..]), "the container reads as its last effect, the delay as itself");
        s.fx_focus = Some(1);
        s.fx_command(super::super::fx_chain::FxCmd::Open);
        let (input, levels) = s.shown_flow((0.05, outs));
        assert_eq!((input, &levels[..2]), (0.1, &[0.2, 0.3][..]), "inside, the amp and cab, hearing the gate");
    }
}
