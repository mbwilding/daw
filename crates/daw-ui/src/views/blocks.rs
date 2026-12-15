//! Top-to-bottom signal flow. Parallel paths occupy neighboring lanes.
//! The rack and the detailed routing view share one signal graph.
mod layout;
mod placement;
use placement::*;
use layout::*;
pub(super) use layout::{MIN_PANE, full_grid, max_pane, panel_grid};

use super::fx_chain::FxCmd;
use crate::app::State;
use crate::kit::Gesture;
use crate::lives::CableTap;
use crate::theme::*;
use daw_core::flow::{self, From};
use daw_core::fx::{Builtin, Oversampling};
use daw_core::{FxSlot, TrackId};
use rune_ui::{Color, DragPayload, El, ElementShader, LineCap, Path, PopupItem, PopupMenu, ShaderSpec, Shape, Tx, canvas, col, el, row, text};

thread_local! {
    static FLOW: ShaderSpec = ShaderSpec::new(include_str!("blockflow.wgsl"));
}

/// Where a new block goes: on the cable from one place into a block (the output with `None`),
/// or on a path of its own beside the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Wire(From, Option<usize>),
    After(From),
    Before(Option<usize>),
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
        s.notice = Some("Cannot connect here. Check for feedback or an existing connection.".into());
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
        Some(Place::Before(to)) => flow::insert_before(fx, to, slot),
        Some(Place::After(from)) => flow::insert_after(fx, from, slot),
        Some(Place::Wire(from, to)) => flow::insert(fx, from, to, slot),
        Some(Place::Branch(from)) => flow::branch(fx, from, slot),
        Some(Place::Beside(k)) if k < fx.len() => flow::beside(fx, k, slot),
        _ => flow::append_effect(fx, slot),
    }
}

impl State {
    /// Add `slot` to the chain where [`State::fx_place`] says, or at the end, and show it.
    pub fn add_slot(&mut self, owner: Option<TrackId>, label: &str, mut slot: FxSlot) {
        if let Some(k) = self.fx_replace.take().filter(|&k| k < self.chain(owner).len()) {
            self.fx_place = None;
            self.change_chain(owner, &label.replacen("Add", "Replace with", 1), Gesture::Step, |fx| replace(&mut fx[k], slot));
            self.fx_focus = Some(k);
            return;
        }
        // IDs belong to the whole bus, including the enclosing containers.
        if !self.fx_path(owner).is_empty() {
            slot.id = daw_core::container::walk(self.project.chain_of(owner).unwrap_or(&[]))
                .map(|x| x.id).max().unwrap_or(0) + 1;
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
    old.out_gain_db = keep.out_gain_db;
    old.sidechain = keep.sidechain;
    old.key_pair = keep.key_pair;
    (old.id, old.inputs, old.out, old.out_chans, old.bypass, old.pins, old.wet) = (keep.id, keep.inputs, keep.out, keep.out_chans, keep.bypass, keep.pins, keep.wet);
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
            out.push((From::Slot(k), None, chain[k].out_gain_db, chain[k].out_chans.is_some()));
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

fn subtitle(s: &State, f: &FxSlot) -> (String, bool) {
    let issue = |reason: &str| (format!(" · {reason}"), true);
    if f.offline { return issue("Offline"); }
    if let Some(c) = f.container.as_deref() {
        return (format!(" · Container · {} FX", c.fx.len()), false);
    }
    if s.plugin_problem(f).is_some() {
        return issue(if s.plugin_crashed(f) { "Crashed" } else { "Not loaded" });
    }
    let file = |p: &std::path::Path| p.file_stem().map(|n| format!(" · {}", n.to_string_lossy()));
    let detail = match &f.builtin {
        Some(Builtin::Amp(_)) if f.model.as_deref().is_some_and(daw_core::builtin::is_builtin) => return issue("Missing model"),
        Some(Builtin::Cab(_)) if f.impulse.as_deref().is_some_and(daw_core::builtin::is_builtin) => return issue("Missing IR"),
        Some(Builtin::Cab(c)) if f.impulse.is_none() && !c.synthetic => return issue("No IR"),
        Some(Builtin::Amp(_)) => match f.model.as_deref().and_then(file) {
            Some(name) => name,
            None => return issue("No model"),
        },
        Some(Builtin::Cab(c)) => f.impulse.as_deref().and_then(file)
            .unwrap_or_else(|| format!(" · {} · {}", c.speaker.name(), c.mic.name())),
        _ if f.plugin.is_some() => format!(" · {}", f.format.label()),
        _ => String::new(),
    };
    (detail, false)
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
        copy.out_gain_db = 0.;
        (copy.inputs, copy.out, copy.out_chans) = (Vec::new(), false, None);
        let mut fresh = Vec::new();
        flow::insert_chain(&mut fresh, None, vec![copy], reserved)?;
        Some(put(fx, fresh.pop()?, Some(place)))
    });
}

/// Each visible insertion target also accepts moving or copying an existing effect.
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
                Place::After(from) => flow::shift_after(fx, k, from),
                Place::Before(to) => flow::shift_before(fx, k, to),
                Place::Wire(from, to) => flow::shift(fx, k, from, to),
                Place::Beside(j) => flow::shift_parallel(fx, k, From::Slot(j), true),
                Place::Branch(from) => flow::shift_parallel(fx, k, from, false),
            });
        }
    }
    tx.instant();
    if let Some(k) = s.fx_focus { tx.scroll_into_view(format!("block-{k}")); }
}

fn accepts_block(s: &State, owner: Option<TrackId>, p: &DragPayload) -> bool {
    local::<BlockDrag>(s, owner, p).is_some() || p.downcast_ref::<super::devices::DeviceDrag>().is_some()
}

fn block(s: &State, g: &Grid, owner: Option<TrackId>, k: usize, f: &FxSlot, focused: bool, bypassed: bool) -> El {
    // Dim the signal path independently of each insert's stored power state.
    let color = if bypassed { tint(f).mix(BG(), 0.60) } else { tint(f) };
    let on = !f.bypass;
    let power = power_switch(format!("block-on-{k}"), f, 20.)
        .on_press(move |s: &mut State| toggle_bypass(s, owner, k));
    let bw = g.bw;
    let (detail, issue) = subtitle(s, f);
    let top = (g.bh - 20.) / 2.;
    let meter = (on && !bypassed && s.inactive_chain(owner).is_none()).then(|| {
        el().key(format!("block-meter-{k}")).absolute(8., g.bh - 4.).h(2.).w(bw - 16.).radius(1.5)
            .fill(fg(0.06)).child(el().h_full().w_full().radius(1.5).fill(color.alpha(0.9))
                .live_w_frac(level(s, From::Slot(k))))
    });
    let ink = if !on { FAINT() } else if bypassed { DIM() } else { TEXT() };
    let hovered = s.fx_drop == Some((owner, Place::Beside(k)));
    let join_target = is_join_target(s, owner, Some(k));
    let accepting = g.wiring || join_target;
    let hint = if g.wiring { "Drag from a pin to add a connection." } else { "Insert between effects or add a lane beside one. Ctrl-drag to copy." };
    let face = col()
        .key(format!("block-{k}"))
        .size(bw, g.bh)
        .pl(6.).pr(6.).pt(top)
        .gap(0.0)
        .radius(8.0)
        .fill(if focused { color.alpha(0.16) } else { fg(0.055) })
        .border(if focused { 1.5 } else { 1.0 }, if focused { color.alpha(0.8) } else { color.alpha(if on { 0.35 } else { 0.12 }) })
        .hover_fill(color.alpha(0.1))
        .role("button")
        .label(f.name.clone())
        .help(format!("{}{detail} · Click to edit, double-click to open. {hint}", f.name))
        .child(row().gap(4.0).center_y().child(power)
            .children(issue.then(|| text("!").font(BODY).color(AMBER_TEXT())))
            .child(text(f.name.clone()).font(BODY).color(ink).truncate().grow(1.0).min_w(0.0))
            .children(oversample_badge(f))
            .child(row().key(format!("block-remove-{k}")).size(18., 18.).center().radius(5.)
                .group_opacity(0., 1.).group_focus_within(format!("block-{k}"))
                .role("button").label(format!("Remove {}", f.name)).help("Remove effect")
                .focusable(true).press_on_return().hover_fill(hex(0xD43C45).alpha(0.9))
                .child(crate::kit::icon::CLOSE.el(12., TEXT_2()))
                .on_press(move |s: &mut State| remove(s, owner, k))))
        .children(meter)
        .on_press(move |s: &mut State| { s.routing = None; s.fx_focus = Some(k); s.chains.compact_graph.remove(&owner); })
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
        .children((hovered || join_target).then(|| row().absolute(0., 0.).size(bw, g.bh).center().radius(8.)
            .fill(PANEL()).border(1.5, VIOLET())
            .child(text(if join_target { "Join here" } else if s.fx_dragging { "In parallel" } else { "Connect here" }).font(SMALL).color(TEXT()))))
        .draggable(chain_drag(owner, BlockDrag(k)))
        .on_payload_drag_start(|s: &mut State, _, _| s.fx_dragging = true)
        .on_payload_drag_end(|s: &mut State, _, _| {
            s.fx_dragging = false;
            s.fx_drop = None;
        })
        .on_payload_hover(move |s: &mut State, h: &rune_ui::PayloadHover, _| preview(s, owner, Place::Beside(k), h))
        .drag_preview_label(f.name.clone())
        .accepts_payload(move |s: &State, p: &DragPayload| accepting && (local::<MoveCable>(s, owner, p).is_some()
            || local::<WireDrag>(s, owner, p).is_some_and(|w| w.0 != From::Slot(k))
            || (join_target && local::<JoinDrag>(s, owner, p).is_some())))
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
            s.fx_drop = None;
            if let Some(JoinDrag(end)) = local::<JoinDrag>(s, owner, p) {
                move_join(s, owner, end, Some(k));
            } else if let Some(cable) = local::<MoveCable>(s, owner, p) {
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
            }
        });
    let mut wrap = el().key(format!("fx-slot-{}", f.id)).size(bw + 23., g.bh).hover_group().child(face.absolute(0., 0.));
    if g.wiring {
        wrap = wrap.child(port(&format!("block-port-{k}"), color, From::Slot(k), owner)
            .absolute(bw / 2. - 7., g.bh - 7.));
    } else {
        wrap = wrap.child(insert_target(s, owner, format!("beside-{k}"), Place::Beside(k), 22.)
            .absolute(bw + 1., (g.bh - 22.) * 0.5));
    }
    wrap
}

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
        .label("Add connection")
        .help("Drag to an effect or Output to add a connection.")
        .draggable(chain_drag(owner, WireDrag(from)))
        .on_payload_drag_end(|s: &mut State, _, _| s.fx_drop = None)
        .drag_preview_label("Send to…")
}

fn block_menu(s: &mut State, owner: Option<TrackId>, k: usize, tx: &mut Tx) {
    if k >= s.chain(owner).len() {
        return;
    }
    s.fx_focus = Some(k);
    let f = &s.chain(owner)[k];
    let chain_os = s.project.chain_oversample(owner).unwrap_or_default();
    let (oversample, pins, notes) = (f.oversample, f.pins.is_some(), f.plays_notes());
    let menu = super::fx_chain::menu(s, owner, Some(k))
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

/// The menu and pointer gestures share the same connection checks and undo step.
fn destinations(chain: &[FxSlot], from: From, old: Option<usize>) -> PopupMenu {
    let mut menu = PopupMenu::new();
    for (i, slot) in chain.iter().enumerate() {
        let current = old == Some(i);
        let valid = !current && flow::can_connect(chain, from, i);
        menu = menu.item(PopupItem::new(format!("dest-{i}"), format!("{} · {}", i + 1, slot.name))
            .checked(current).enabled(valid));
    }
    let allow_output = old.is_some() && matches!(from, From::Slot(_));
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

/// Routing mode exposes cable moves and channel maps.
fn plug(owner: Option<TrackId>, n: usize, wire: &Wire, removable: bool, board_width: f32) -> El {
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
        .role("button")
        .label("Edit connection")
        .draggable(chain_drag(owner, MoveCable(from, to)))
        .drag_preview_label("Move cable")
        .on_payload_drag_end(|s: &mut State, _, _| s.fx_drop = None)
        .help("Drag to move this cable. Click for destination, level and channels.")
        .child(text(if gain != 0.0 { format!("{gain:+.0}") } else if mapped { "ch".into() } else { "•••".into() }).font(TINY).color(if gain != 0.0 || mapped { AMBER_TEXT() } else { DIM() }))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let cable = MoveCable(from, to);
            if from == From::Input && to.is_none() { return; }
            let menu = PopupMenu::new()
                .submenu("Move connection to", destinations(s.chain(owner), from, to))
                .item(PopupItem::new("cut", "Disconnect cable").enabled(removable))
                .item(PopupItem::new("chans", "Channels…"));
            let menu = [-12.0, -6.0, -3.0, 0.0, 3.0, 6.0].into_iter().fold(menu.separator(), |m, db: f32| {
                let label = if db == 0. { "Level 0 dB".to_string() } else { format!("Level {db:+} dB") };
                m.item(PopupItem::new(format!("{db}"), label).checked(db == gain))
            });
            tx.popup_menu(menu, &menu_anchor, move |s: &mut State, picked, _| match picked {
                Some(id) if id.starts_with("dest-") => pick_destination(s, owner, cable, id),
                Some("chans") => s.routing = Some(super::pins::Routing::Cable(from, to)),
                Some("cut") if removable => disconnect(s, owner, from, to),
                Some(v) => {
                    if let Ok(db) = v.parse::<f32>() {
                        s.rewire(owner, "Cable level", |fx| {
                            flow::set_cable_gain(fx, from, to, db);
                            None
                        });
                    }
                }
                None => {}
            });
        });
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

/// Keep the input and routing pin at the same height when the chain is
/// bypassed. The whole row is a target so Enable is easy to reach.
fn bypassed_input(owner: Option<TrackId>, width: f32) -> El {
    let compact = width < 220.;
    row().key("blocks-in").absolute(IO_PAD, IO_PAD).size(width, IO)
        .gap(if compact { 4. } else { 8. }).center_y().pl(if compact { 7. } else { 10. }).pr(4.).radius(7.)
        .fill(AMBER().alpha(0.085)).border(1., AMBER().alpha(0.28)).hover_fill(AMBER().alpha(0.16))
        .role("button").focusable(true).press_on_return().label("Enable bypassed FX chain")
        .help("Enable the entire FX chain and keep the individual plugin switches")
        .child(text("Input").font(TINY).color(AMBER_TEXT()))
        .child(el().size(1., 11.).fill(AMBER().alpha(0.34)))
        .child(text(if compact { "Bypassed" } else { "FX chain bypassed" })
            .font(if compact { TINY } else { SMALL }).color(AMBER_TEXT()).grow(1.).min_w(0.).truncate())
        .child(row().key("fx-chain-enable").px(if compact { 6. } else { 8. }).h(16.).center()
            .fill(AMBER().alpha(0.14)).radius(5.).child(text("Enable").font(TINY).color(AMBER_TEXT())))
        .on_press(move |s: &mut State| super::fx_chain::toggle_chain(s, owner))
}

/// Draw the same board that the panel measured for its scroll viewport.
pub fn view(s: &State, owner: Option<TrackId>, focus: Option<usize>, pane: f32, g: Grid) -> El {
    let chain = s.chain(owner);
    let bypassed = super::fx_chain::chain_bypass(s, owner) == Some(true);
    let [w, h] = size(&g);

    let tone = |f| match f {
        From::Slot(j) => tint(&chain[j]),
        From::Input => CYAN(),
    };
    let neutral = CYAN().mix(TEXT_2(), 0.65);
    let index = |f| match f { From::Input => 0, From::Slot(i) => i + 1 };
    let mut stems = Vec::with_capacity(g.splits.len() + g.joins.len());
    for &from in &g.splits {
        stems.push((CableTap::Split(index(from)), tone(from), fork_stem(&g, from)));
    }
    for &to in &g.joins {
        stems.push((CableTap::Join(to.map_or(0, |k| k + 1)), neutral, join_stem(&g, to)));
    }
    let signals = g.wires.iter().map(|wire| {
        let tap = CableTap::Wire(index(wire.from), wire.to.map_or(0, |k| k + 1));
        (tap, wire.gain, tone(wire.from), wire.curves.as_slice())
    }).chain(stems.iter().map(|(tap, tone, curve)| (*tap, 0., *tone, std::slice::from_ref(curve))));
    let mut sh = Shape::new().view_box(w, h);
    for (_, _, tone, curves) in signals.clone() {
        let path = curves.iter().fold(Path::new().move_to(curves[0][0]), |p, &[_, b, c, d]| p.cubic_to(b, c, d));
        sh = sh.stroke_path(&path, 6.0, LineCap::Round, tone.alpha(0.07))
            .stroke_path(&path, 1.8, LineCap::Round, tone.alpha(0.55));
    }
    let mut board = el().key("blocks").size(w, h).min_w(w).min_h(h);
    for (i, band) in g.bands.iter().enumerate() {
        let color = tint(&chain[band.tint]);
        let color = if bypassed { color.mix(BG(), 0.65) } else { color };
        board = board.child(el().key(format!("lane-band-{i}")).absolute(band.x, band.y).size(band.width, band.height)
            .radius(10.).fill(color.alpha(0.035)).border(1., color.alpha(0.11)));
    }
    board = board.child(canvas(sh).key("fx-cables").opacity(if bypassed { 0.42 } else { 1. }).absolute(0.0, 0.0).size(w, h));
    // The engine publishes a single watched chain. Inactive windows must
    // neither consume its waveforms nor overwrite the watched cable mapping.
    let active = s.inactive_chain(owner).is_none();
    let watching = active && !bypassed;
    // A container has no independent output probe after flattening. Do
    // not show the entire bus's mix on that container's return.
    let nested = !s.fx_path(owner).is_empty();
    let signals = signals.filter(|(tap, ..)| watching && (!nested || *tap != CableTap::Join(0)));
    let mut count = 0;
    for (n, ((tap, db, color, curves), wave)) in signals.zip(&s.lives.flow_waves).enumerate() {
        count += 1;
        let mut offset = 0.0;
        let length = curves.iter().copied().map(curve_length).sum::<f32>();
        let gain = 10.0f32.powf(db / 20.);
        wave.bind(owner, tap, chain, gain);
        for (segment, &[a, b, c, d]) in curves.iter().enumerate() {
            let (lo, hi) = ([a[0].min(d[0]) - 22., a[1].min(d[1]) - 22.], [a[0].max(d[0]) + 22., a[1].max(d[1]) + 22.]);
            let (bw, bh) = (hi[0] - lo[0], hi[1] - lo[1]);
            let local = |p: [f32; 2]| [(p[0] - lo[0]) / bw, (p[1] - lo[1]) / bh];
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
    if active { s.lives.cable_count.set(count); }
    let strip = pane - 2. * IO_PAD - 14.;
    let input = el().w_full().h(IO_PAD + IO)
        .child(if bypassed { bypassed_input(owner, strip) } else { io_node("blocks-in", "Input", IO_PAD, IO_PAD, strip) })
        .children(g.wiring.then(|| port("blocks-in-port", CYAN(), From::Input, owner).absolute(strip * 0.5 + IO_PAD - 7., IO_PAD + IO - 7.)));
    let join = is_join_target(s, owner, None);
    let output = el().w_full().h(IO_PAD + IO).child(
        io_node("blocks-out", if join { "Join at Output" } else { "Output" }, IO_PAD, 0., strip)
            .children(g.wiring.then(|| el().key("blocks-out-port").absolute(strip * 0.5 - 7., -7.).size(14., 14.)
                .radius(7.).fill(PANEL()).border(2., CYAN())))
            .children(join.then(|| el().absolute(0., 0.).size(strip, IO).radius(10.).border(1.5, VIOLET()).fill(VIOLET().alpha(0.18))))
            .help("Drag a lane join here to send it directly to Output")
            .accepts_payload(move |s: &State, p: &DragPayload| (join && local::<JoinDrag>(s, owner, p).is_some())
                || local::<MoveCable>(s, owner, p).is_some() || matches!(local::<WireDrag>(s, owner, p), Some(WireDrag(From::Slot(_)))))
            .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
                if let Some(JoinDrag(k)) = local::<JoinDrag>(s, owner, p) {
                    move_join(s, owner, k, None);
                } else if let Some(cable) = local::<MoveCable>(s, owner, p) {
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
        board = board.child(block(s, &g, owner, k, f, focus == Some(k), bypassed).absolute(x, y));
        if g.wiring && g.incoming[k] > 1 {
            board = board.child(el().key(format!("merge-{k}")).absolute(x + g.bw * 0.5 - 5., y - 5.)
                .size(10., 10.).radius(5.).fill(PANEL()).border(1.5, TEAL())
                .help("Shared input. Drag the handle on a cable to change its destination."));
        }
    }
    if !g.wiring || s.fx_dragging {
        board = placements(s, owner, &g, board);
    } else if !chain.is_empty() {
        for (n, wire) in g.wires.iter().enumerate() {
            let Wire { from, to, .. } = *wire;
            let removable = to.is_some() || matches!(from, From::Slot(k) if chain[k].out);
            board = board.child(plug(owner, n, wire, removable, w));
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
    fn shared_stems_and_bends_mirror_each_other_even_at_output() {
        for output in [true, false] {
            let mut chain = vec![slot("EQ"), slot("Gate")];
            if !output { chain.push(slot("Compressor")); }
            flow::beside(&mut chain, 1, slot("Delay"));
            let to = (!output).then_some(3);
            for wiring in [false, true] {
                let g = layout(&chain, |_| 420., 680., wiring);
                let fork = fork_stem(&g, From::Slot(0));
                let join = join_stem(&g, to);
                assert_eq!(g.joins, [to]);
                assert_eq!(join[3], into(&g, to));
                for k in [1, 2] {
                    let entering = g.wires.iter().find(|w| w.to == Some(k)).unwrap().curves[0];
                    let leaving = *g.wires.iter().find(|w| w.from == From::Slot(k)).unwrap().curves.last().unwrap();
                    assert_eq!(entering[0], fork[3]);
                    assert_eq!(leaving[3], join[0]);
                    for (a, b) in entering.into_iter().zip(leaving.into_iter().rev()) {
                        assert_eq!(a[0], b[0]);
                        assert_eq!(a[1] - fork[3][1], join[0][1] - b[1]);
                    }
                }
            }
        }
    }

    #[test]
    fn parallel_paths_take_lanes_of_their_own() {
        let mut chain = vec![slot("Gate"), slot("Amp"), slot("Cab")];
        flow::branch(&mut chain, From::Slot(0), slot("Delay"));
        let g = layout(&chain, |_| 500., 700., false);
        assert_eq!(size(&g), [500., 700.]);
        assert_eq!(block_xy(&g, (2, 0.))[0], block_xy(&g, (1, 0.))[0]);
        let taller = layout(&chain, |_| 500., 1200., false);
        assert_eq!(block_xy(&g, (2, 0.)), block_xy(&taller, (2, 0.)));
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
        assert_eq!((g.rows.len() - 1, g.lanes), (3, 2));
        assert_eq!(g.at[delay], (1, 1.), "beside the amp");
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
    fn nested_paths_keep_their_width_until_their_own_join() {
        let mut chain = vec![slot("EQ"), slot("Gate"), slot("Cab"), slot("Transient")];
        flow::branch(&mut chain, From::Slot(0), slot("Delay"));
        flow::beside(&mut chain, 2, slot("Chorus"));
        let g = layout(&chain, |_| 660., 620., false);
        assert_eq!((g.lanes, g.detours, g.bands.len()), (3, 0, 4));
        let x = |k| out_of(&g, From::Slot(k))[0];
        assert!((x(1) - (x(2) + x(3)) * 0.5).abs() < 0.001);
        assert_eq!(x(4), x(1));
        assert!(x(5) > x(3) + g.bw);
        assert!((x(0) - g.center).abs() < 0.001);
        let delay = g.wires.iter().find(|w| w.from == From::Slot(5)).unwrap();
        assert_eq!(delay.curves[0][3][0], x(5));
        assert!(delay.curves[0][3][1] > out_of(&g, From::Slot(4))[1]);
    }

    #[test]
    fn a_drop_on_an_effect_body_does_not_accidentally_create_a_lane() {
        use crate::cursor::{drag_with, middle};
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for kind in ["EQ", "Gate", "Delay"] { s.add_fx(owner, kind); }
        s.show_fx(owner, 1);
        let chain = s.chain(owner).to_vec();
        let mut rt = crate::cursor::window(s);
        let (x, y) = middle(&rt, "block-1");
        let (a, b) = middle(&rt, "block-0");
        rt.pointer_move(x, y);
        drag_with(&mut rt, "block-1", (a-x, b-y), Default::default(), &mut 1.);
        assert_eq!(rt.state.chain(owner), chain);
        assert!(!rt.state.fx_dragging && rt.state.fx_drop.is_none());
    }

    #[test]
    fn lane_level_and_drag_to_output_only_change_the_saturation_return() {
        use crate::cursor::{click_with, drag_with, middle};
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for kind in ["EQ", "Multiband", "EQ", "Transient"] { s.add_fx(owner, kind); }
        s.fx_place = Some(Place::Beside(1));
        s.add_fx(owner, "Saturation");
        s.show_fx(owner, 2);
        s.fx_expanded = true;
        let original = s.chain(owner).to_vec();
        let mut rt = crate::cursor::window(s);
        let mut t = 0.5;
        rt.frame(t);
        let has = |rt: &rune_ui::Runtime<State>, key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
        assert!(has(&rt, "join-2") && !has(&rt, "block-port-0"));
        drag_with(&mut rt, "lane-gain-2", (0., 60.), Default::default(), &mut t);
        let trimmed = rt.state.chain(owner).to_vec();
        let gain = flow::sources(&trimmed, 3).find(|(from, _)| *from == From::Slot(2)).unwrap().1.gain_db;
        assert!(gain < -5.9 && gain > -6.1, "gain {gain}");
        let (x, y) = middle(&rt, "join-2");
        let (a, b) = middle(&rt, "blocks-out");
        rt.pointer_move(x, y);
        drag_with(&mut rt, "join-2", (a-x, b-y), Default::default(), &mut t);
        let chain = rt.state.chain(owner);
        assert_eq!(flow::outputs(chain), [false, false, true, false, true]);
        assert_eq!(chain[2].out_gain_db, gain);
        assert_eq!(flow::sources(chain, 3).count(), 1);
        assert_eq!(chain[2].id, original[2].id);
        assert!(rt.state.chains.joining.is_none());
        assert!(has(&rt, "join-2") && has(&rt, "join-4"));
        click_with(&mut rt, "fx-routing", Default::default(), &mut t);
        assert!(has(&rt, "block-port-0") && !has(&rt, "join-2"));
        click_with(&mut rt, "fx-routing", Default::default(), &mut t);
        assert!(has(&rt, "join-2"));
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.chain(owner), trimmed);
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.chain(owner), original);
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
            let (a, b) = crate::cursor::middle(&rt, &format!("beside-{target}"));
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
        s.chains.wiring.insert(owner);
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
        s.chains.wiring.insert(owner);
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
    fn dragging_beside_a_block_moves_it_in_parallel_and_ctrl_drag_copies() {
        for ctrl in [false, true] {
            let mut s = State::new();
            s.add_track();
            let owner = Some(s.project.tracks[0].id);
            s.add_fx(owner, "Amp");
            s.add_fx(owner, "Cab");
            s.show_fx(owner, 1);
            let mut rt = crate::cursor::window(s);
            let (x, y) = crate::cursor::middle(&rt, "block-1");
            let (a, b) = crate::cursor::middle(&rt, "beside-0");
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
    fn the_context_menu_keeps_secondary_actions_and_renames_a_block() {
        let (mut rt, id) = right_click_cab();
        let items: Vec<String> = rt.elements().iter().filter_map(|e| e.key.as_deref()?.strip_prefix("popup-item-").map(str::to_owned)).collect();
        assert_eq!(items[..3], ["fx-replace", "fx-add-container", "fx-move-to-container"], "the order: {items:?}");
        assert!(!items.iter().any(|k| matches!(k.as_str(), "duplicate" | "parallel" | "split-off" | "unmerge")));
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
