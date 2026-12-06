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

#[cfg(test)]
mod tests {
    use crate::app::State;

    fn press(rt: &mut rune_ui::Runtime<State>, key: &str, t: &mut f64) {
        let r = crate::cursor::rect(rt, key);
        rt.pointer_move(r[0] + 20.0, r[1] + 10.0);
        rt.pointer_down(r[0] + 20.0, r[1] + 10.0);
        rt.pointer_up(r[0] + 20.0, r[1] + 10.0);
        for _ in 0..4 {
            *t += 1.0 / 60.0;
            rt.frame(*t);
        }
    }

    #[test]
    fn every_menu_lines_titles_up_on_the_left_and_keys_on_the_right() {
        let spec = rune_ui::AppSpec::new("daw", (1600.0, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(super::open).headless_runtime((1600.0, 960.0), rune_ui::Env::new(true, 1.0));
        let mut t = 0.0;
        rt.frame(t);
        let mut keyed = 0;
        for (i, name) in crate::views::menus::MENUS.iter().enumerate() {
            press(&mut rt, "menu-all", &mut t);
            press(&mut rt, &format!("popup-sub-{i}"), &mut t);
            let prefix = format!("popup-sub-{i}-sub-");
            let menu = crate::cursor::rect(&rt, &format!("{prefix}menu"));
            let els = rt.elements();
            let inside = |r: [f32; 4]| r[0] >= menu[0] && r[0] + r[2] <= menu[0] + menu[2] + 0.5 && r[1] >= menu[1] && r[1] < menu[1] + menu[3];
            let rows: Vec<[f32; 4]> = els.iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("popup-item-")) && inside(e.rect)).map(|e| e.rect).collect();
            let of = |k: &str| -> Vec<[f32; 4]> { els.iter().filter(|e| e.key.as_deref() == Some(k) && inside(e.rect)).map(|e| e.rect).collect() };
            let (labels, keys) = (of("label"), of("shortcut"));
            assert!(!rows.is_empty(), "{name} opened");
            assert!(rows.iter().all(|r| (r[2] - rows[0][2]).abs() < 0.5), "{name}: every row as wide as the widest");
            assert!(labels.iter().all(|r| (r[0] - labels[0][0]).abs() < 0.5), "{name}: titles start together");
            if let Some(first) = keys.first() {
                let right = first[0] + first[2];
                assert!(keys.iter().all(|r| (r[0] + r[2] - right).abs() < 0.5), "{name}: keys end together");
                let widest = labels.iter().map(|r| r[0] + r[2]).fold(0.0, f32::max);
                assert!(right > widest, "{name}: keys sit right of every title");
                keyed += 1;
            }
            press(&mut rt, "popup-scrim", &mut t);
        }
        assert!(keyed >= 5, "most menus show keys: {keyed}");
    }
}
