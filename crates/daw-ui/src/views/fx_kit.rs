//! The parts every effect editor is built from, so they look and behave alike: typed access
//! to a slot's settings, the frequency display, the mode bar and cards under it, dials,
//! pickers, toggles, band cards and band menus, the sidechain picker, holding to listen and
//! stepping values from the wheel and keys.

pub use daw_gui::fx_kit::*;
use crate::app::State;
use crate::theme::*;
use daw_core::TrackId;
use rune_ui::{El, PopupMenu, Tx, col, row, text};

/// Shared oscillator and insert indicator. The whole surrounding control takes the click.
pub(super) fn power_light(on: bool, c: rune_ui::Color) -> El {
    rune_ui::el().size(8.0, 8.0).radius(4.0).fill(if on { c } else { fg(0.14) })
        .box_shadow(glow(c, if on { 6.0 } else { 0.0 }, if on { 0.8 } else { 0.0 }))
}

pub fn full_screen_button(on: bool) -> El {
    let (icon, aria) = if on { (crate::kit::icon::EXIT_FULL_SCREEN, "Leave full screen (Escape)") } else { (crate::kit::icon::FULL_SCREEN, "Fill the screen with this editor") };
    crate::kit::ghost_button("fx-full", icon, 28.0, aria).on_press(|s: &mut State, tx: &mut Tx| super::menus::pick(s, "fx-full", tx))
}

/// The app's editor around an effect: its name, presets and A/B, the modulation tabs and
/// flow, the project's other instances, and full screen.
pub fn frame(s: &State, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El {
    let (name, bypass) = s.chain(owner).get(slot).map_or((String::new(), false), |f| (f.name.clone(), f.bypass));
    let [width, height] = s.chain_editor(owner).fx_lives.room.get();
    let narrow = width > 0.0 && width < 820.0;
    let presets = super::fx_chrome::head(s, owner, slot);
    let head = row()
        .w_full()
        .h(HEAD_H)
        .gap(10.0)
        .center_y()
        .children(s.chain(owner).get(slot).filter(|_| s.chain_full(owner)).map(|f| super::blocks::power_switch("fx-editor-bypass".into(), f, 22.0)
            .on_press(move |s: &mut State| super::blocks::toggle_bypass(s, owner, slot))))
        .child(text(name).font(NAME).max_w(135.0).truncate().color(if bypass { FAINT() } else { TEXT() }))
        .child(if narrow { crate::kit::scroll_bar_x(row().key("fx-presets-scroll").grow(1.0).min_w(0.0).pb(10.0).scroll_x().child(presets)) } else { presets });
    let full = full_screen_button(s.chain_full(owner));
    let head = if narrow {
        col().w_full().child(head.child(full)).child(row().w_full().h(HEAD_H).center_y().child(bar))
    } else {
        head.child(bar).child(full)
    };
    let m = super::modulation::modulation(s, owner, slot);
    let cards = match super::modulation::selected(s, m) {
        _ if s.fx_chrome.instances => super::instances::panel(s, (owner, slot)),
        Some(i) => super::modulation_flow::panels(s, owner, slot, i),
        None => cards,
    };
    let flow = super::modulation_flow::overlay(s, owner, slot);
    let focused = s.chain_editor(owner).graph_focus;
    let graph = crate::kit::text_button("fx-graph-focus", if focused { "Show controls" } else { "Expand graph" }, focused.then_some(CYAN()))
        .help("Toggle the full-height graph")
        .on_press(|s: &mut State| s.fx_ui.graph_focus = !s.fx_ui.graph_focus);
    let nav = row().key("fx-navigation").w_full().h(TABS_H).center_y().gap(8.0)
        .child(graph)
        .child(crate::kit::scroll_bar_x(row().key("fx-sources").min_w(0.0).grow(1.0).scroll_x().scroll_edge_fade(14.0)
            .child(super::modulation::tabs(s, owner, slot))))
        .children((width >= 640.0).then(|| {
            let live = &s.chain_editor(owner).fx_lives;
            row().center_y().gap(7.0)
                .child(text("IN").font(TINY).color(FAINT()))
                .child(crate::kit::meter::horizontal(&live.input_level, 60.0, 5.0, CYAN()))
                .child(text("OUT").font(TINY).color(FAINT()))
                .child(crate::kit::meter::horizontal(&live.out.mono, 60.0, 5.0, TEAL()))
                .child(text("−∞").w(46.0).font(MONO).color(TEXT_2()).live_text(&live.out.readout))
        }));
    // A short editor cannot fit a graph, source tabs and controls together.
    // Keep the dials and their inline text fields in reach on the first
    // unmeasured frame too. Expand graph can give the display the whole area.
    let compact = if height > 0.0 {
        height < 340.0 + if narrow { HEAD_H } else { 0.0 }
    } else {
        !s.chain_full(owner) && !s.fx_expanded && !s.is_floating(crate::app::Dock::Fx)
    };
    let body = col().key(super::modulation_flow::HOST).grow(1.0).min_w(0.0).gap(editor_gap(height)).child(head.key("fx-editor-heading"));
    let cards = (!focused).then_some(cards);
    // The EQ graph is also its band selection and editing surface.
    let edits_graph = matches!(s.chain(owner).get(slot).and_then(|f| f.builtin.as_ref()), Some(daw_core::Builtin::Eq(_)));
    if compact && !edits_graph {
        body.child(nav).children(cards).child(display).children(flow)
    } else {
        body.child(display).child(nav).children(cards).children(flow)
    }
}

pub fn key_button(s: &State, id: TrackId, slot: usize) -> El {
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
