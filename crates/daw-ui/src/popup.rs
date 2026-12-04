//! Pop-up and context menus drawn in the main window. A native Windows menu runs its own
//! message loop, which leaves the window drawing only on a coarse timer while it's open.
//! Panels in windows of their own keep native menus: rune has no in-window hook for them.

use crate::app::State;
use crate::theme::{CYAN, PANEL, TEXT};
use rune_ui::{El, PopupMenuRequest, Tx};

pub fn open(s: &mut State, request: PopupMenuRequest, _: &mut Tx) {
    s.popup = Some(request);
}

/// The open menu's layers, to go last in the main window's root.
pub fn layers(s: &State) -> Vec<El> {
    let mut layer = Vec::new();
    let Some(request) = &s.popup else { return layer };
    let kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: PANEL(), fg: TEXT(), accent: CYAN() });
    let _ = rune_kit::Menu::from_popup_menu("popup", request, |s: &mut State, picked, tx: &mut Tx| {
        s.popup = None;
        tx.resolve_popup_menu(picked);
    })
    .build(&kit, &mut layer);
    layer
}
