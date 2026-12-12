//! The parts every effect editor is built from, so they look and behave alike: typed access
//! to a slot's settings, the frequency display, the mode bar and cards under it, dials,
//! pickers, toggles, band cards and band menus, the sidechain picker, holding to listen and
//! stepping values from the wheel and keys.

pub use daw_gui::fx_kit::*;
use crate::app::State;
use crate::theme::*;
use daw_core::TrackId;
use rune_ui::{El, PopupMenu, Tx, col, row, text};

pub fn full_screen_button(on: bool) -> El {
    let (icon, aria) = if on { (crate::kit::icon::EXIT_FULL_SCREEN, "Leave full screen (Escape)") } else { (crate::kit::icon::FULL_SCREEN, "Fill the screen with this editor") };
    crate::kit::ghost_button("fx-full", icon, 28.0, aria).on_press_tx(|s: &mut State, tx: &mut Tx| super::menus::pick(s, "fx-full", tx))
}

/// The app's editor around an effect: its name, presets and A/B, the modulation tabs and
/// flow, the project's other instances, and full screen.
pub fn frame(s: &State, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El {
    let (name, bypass) = s.chain(owner).get(slot).map_or((String::new(), false), |f| (f.name.clone(), f.bypass));
    let width = s.fx_ui.fx_lives.room.get()[0];
    let narrow = width > 0.0 && width < 820.0;
    let presets = super::fx_chrome::head(s, owner, slot);
    let head = row()
        .w_full()
        .h(HEAD_H)
        .gap(10.0)
        .center_y()
        .child(crate::kit::text_button("fx-editor-bypass", if bypass { "Bypassed" } else { "On" }, Some(if bypass { AMBER() } else { TEAL() }))
            .help(if bypass { "Enable this effect" } else { "Bypass this effect" })
            .on_press(move |s: &mut State| super::blocks::toggle_bypass(s, owner, slot)))
        .child(text(name).font(NAME).max_w(135.0).truncate().color(if bypass { FAINT() } else { TEXT() }))
        .child(if narrow { row().key("fx-presets-scroll").grow(1.0).min_w(0.0).scroll_x().child(presets) } else { presets });
    let full = full_screen_button(s.fx_full);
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
    col().key(super::modulation_flow::HOST).grow(1.0).min_w(0.0).gap(GAP).child(head).child(display).child(super::modulation::tabs(s, owner, slot)).child(cards).children(flow)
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
