//! The parts every effect editor is built from, so they look and behave alike: typed access
//! to a slot's settings, the frequency display, the mode bar and cards under it, dials,
//! pickers, toggles, band cards and band menus, the sidechain picker, holding to listen and
//! stepping values from the wheel and keys.

pub use daw_gui::fx_kit::*;
use crate::app::State;
use crate::theme::*;
use daw_core::fx::Builtin;
use daw_core::TrackId;
use rune_ui::{Color, El, PopupMenu, Tx, col, row, text};

pub fn full_screen_button(on: bool) -> El {
    let (icon, aria) = if on { (crate::kit::icon::EXIT_FULL_SCREEN, "Leave full screen (Escape)") } else { (crate::kit::icon::FULL_SCREEN, "Fill the screen with this editor") };
    crate::kit::ghost_button("fx-full", icon, 28.0, aria).on_press_tx(|s: &mut State, tx: &mut Tx| super::menus::pick(s, "fx-full", tx))
}

/// The dials, typed for the app until the editors move to daw-gui.
pub fn knobs(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> Vec<El> {
    daw_gui::fx_kit::knobs::<State>(owner, slot, b, indices)
}
pub fn knobs_in(owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>, color: Color) -> Vec<El> {
    daw_gui::fx_kit::knobs_in::<State>(owner, slot, b, indices, color)
}
pub fn knob_group(title: &str, owner: Option<TrackId>, slot: usize, b: &Builtin, indices: impl IntoIterator<Item = usize>) -> El {
    daw_gui::fx_kit::knob_group::<State>(title, owner, slot, b, indices)
}
pub fn dial(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color) -> El {
    daw_gui::fx_kit::dial::<State>(owner, slot, b, index, color)
}
pub fn shown_dial(owner: Option<TrackId>, slot: usize, b: &Builtin, index: usize, color: Color, name: &'static str, shown: Option<&dyn Fn(f32) -> String>) -> El {
    daw_gui::fx_kit::shown_dial::<State>(owner, slot, b, index, color, name, shown)
}

/// The app's editor around an effect: its name, presets and A/B, the modulation tabs and
/// flow, the project's other instances, and full screen.
pub fn frame(s: &State, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El {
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
