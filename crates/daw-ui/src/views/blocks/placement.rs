//! Normal rack mode. Clicking and dropping use identical insertion points.
use super::*;
use crate::kit::{self, NumberRange};

#[derive(Clone, Copy)]
pub(super) struct JoinDrag(pub usize);

pub(super) fn insert_target(s: &State, owner: Option<TrackId>, key: String, place: Place, width: f32) -> El {
    let side = matches!(place, Place::Beside(_));
    let active = s.fx_drop == Some((owner, place));
    let (color, label) = match place {
        Place::Beside(_) => (VIOLET(), "Add a parallel lane"),
        Place::Before(_) => (CYAN(), "Insert after the lanes join"),
        Place::After(_) => (CYAN(), "Insert before the lanes split"),
        _ => (CYAN(), "Insert in series"),
    };
    let shown = s.fx_dragging || active || s.chain(owner).is_empty();
    let title = if active && width >= 76. { "+ Insert" } else { "+" };
    let mut target = row().key(key.clone()).size(width, 22.).center().role("button")
        .label(label).help(label).focusable(true).press_on_return()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.fx_place = Some(place);
            s.open_fx_picker(owner, tx);
        })
        .accepts_payload(move |s: &State, p: &DragPayload| accepts_block(s, owner, p))
        .on_payload_hover(move |s: &mut State, h: &rune_ui::PayloadHover, _| preview(s, owner, place, h))
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, tx: &mut Tx| drop_block(s, owner, p, place, tx));
    let focus = if let Place::Beside(k) = place {
        format!("block-{k}")
    } else {
        target = target.hover_group();
        key
    };
    let mut face = row().size(if active { width } else { 20. }, 20.).radius(7.).center()
        .fill(PANEL()).border(1., color.alpha(if active { 1. } else { 0.6 }))
        .child(text(title).font(BODY).color(accent_text(color)));
    if !shown { face = face.group_opacity(0., 1.).group_focus_within(focus); }
    if shown && !side { target = target.radius(6.).fill(color.alpha(if active { 0.16 } else { 0.06 })); }
    target.child(face)
}

pub(super) fn is_join_target(s: &State, owner: Option<TrackId>, to: Option<usize>) -> bool {
    s.chains.joining.as_ref().is_some_and(|(o, targets)| *o == owner && targets.contains(&to))
}

pub(super) fn move_join(s: &mut State, owner: Option<TrackId>, end: usize, to: Option<usize>) {
    let focus = s.fx_focus.and_then(|k| s.chain(owner).get(k)).map(|f| f.id);
    s.chains.joining = None;
    s.routing = None;
    s.rewire(owner, "Move lane join", |fx| {
        if !flow::move_join(fx, end, to) { return None; }
        fx.iter().position(|f| Some(f.id) == focus)
    });
}

fn join_menu(s: &mut State, owner: Option<TrackId>, end: usize, tx: &mut Tx) {
    let chain = s.chain(owner);
    let mut menu = PopupMenu::new();
    let choices = flow::join_targets(chain, end);
    if choices.is_empty() {
        menu = menu.item(PopupItem::new("none", "No other join points").enabled(false));
    }
    for &target in &choices {
        let label = target.map_or_else(|| "Output".to_owned(), |k| format!("Before {} · {}", k + 1, chain[k].name));
        let key = target.map_or_else(|| "output".to_owned(), |k| k.to_string());
        menu = menu.item(PopupItem::new(key, label));
    }
    tx.popup_menu(menu, format!("join-{end}"), move |s: &mut State, picked, _| {
        match picked {
            Some("output") => move_join(s, owner, end, None),
            Some(id) => if let Ok(k) = id.parse() { move_join(s, owner, end, Some(k)); },
            None => {}
        }
    });
}

fn lane_return(owner: Option<TrackId>, end: usize, wire: &Wire) -> El {
    let Wire { from, to, gain, .. } = *wire;
    let label = if gain == 0. { "0 dB".into() } else { format!("{gain:+.1} dB") };
    let face = row().size(64., 22.).center().radius(6.).hover_fill(fg(0.08))
        .child(text(label).font(TINY).color(if gain == 0. { TEXT_2() } else { AMBER_TEXT() }));
    let range = NumberRange { per_point: 0.1, min: -90., max: 12., reset: 0. };
    let level = kit::drag_number(&format!("lane-gain-{end}"), gain.into(), range, face, "Lane gain",
        move |s: &mut State, v, gesture| {
            s.change_chain(owner, "Lane gain", gesture, |fx| {
                flow::set_cable_gain(fx, from, to, v as f32);
            });
        });
    let join = row().key(format!("join-{end}")).size(46., 22.).center().radius(6.)
        .role("button").focusable(true).press_on_return().hover_fill(CYAN().alpha(0.15))
        .label("Move lane join").help("Drag to an effect or Output, or click to choose where this lane rejoins")
        .child(text("≡ Join").font(TINY).color(CYAN_TEXT()))
        .on_press(move |s: &mut State, tx: &mut Tx| join_menu(s, owner, end, tx))
        .draggable(chain_drag(owner, JoinDrag(end))).drag_preview_label("Join before…")
        .on_payload_drag_start(move |s: &mut State, _, _| {
            s.chains.joining = Some((owner, flow::join_targets(s.chain(owner), end)));
        })
        .on_payload_drag_end(|s: &mut State, _, _| {
            s.chains.joining = None;
            s.fx_drop = None;
        });
    row().key(format!("lane-return-{end}")).size(112., 24.).center().radius(7.).fill(PANEL()).border(1., fg(0.14))
        .child(level).child(el().size(1., 12.).fill(fg(0.12))).child(join)
}

pub(super) fn placements(s: &State, owner: Option<TrackId>, g: &Grid, mut board: El) -> El {
    for (n, wire) in g.wires.iter().enumerate() {
        let Wire { from, to, .. } = *wire;
        let (a, b) = (out_of(g, from), into(g, to));
        let returns = g.joins.contains(&to);
        let (x, y, width) = if returns {
            if let From::Slot(k) = from {
                board = board.child(lane_return(owner, k, wire).absolute(a[0] - 56., join_y(g, to) - RETURN - 12.));
            }
            (a[0], a[1] + 14., g.bw)
        } else if g.splits.contains(&from) {
            (b[0], b[1] - 14., g.bw)
        } else if wire.curves.len() == 3 {
            let [start, _, _, end] = wire.curves[1];
            (start[0], (start[1] + end[1]) * 0.5, DETOUR - 4.)
        } else {
            let width = if a[0] == b[0] { g.bw } else { g.bw * 0.45 };
            ((a[0] + b[0]) * 0.5, ((a[1] + b[1]) * 0.5).min(a[1] + 20.), width)
        };
        board = board.child(insert_target(s, owner, format!("block-wire-{n}"), Place::Wire(from, to), width)
            .absolute(x - width * 0.5, y - 11.));
    }
    for (n, &from) in g.splits.iter().enumerate() {
        let [x, y] = out_of(g, from);
        board = board.child(insert_target(s, owner, format!("split-before-{n}"), Place::After(from), g.bw)
            .absolute(x - g.bw * 0.5, y + 1.));
    }
    for (n, &to) in g.joins.iter().enumerate() {
        board = board.child(insert_target(s, owner, format!("after-join-{n}"), Place::Before(to), g.bw)
            .absolute(into(g, to)[0] - g.bw * 0.5, join_y(g, to) - 23.));
    }
    board
}
