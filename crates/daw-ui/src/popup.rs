//! The main window's menus, drawn in it (`daw_gui::popup`). Panels in windows of their own keep
//! native menus: rune has no in-window hook for them. Hovering another menu bar title switches to
//! that menu, and Left and Right step through the bar.

use crate::app::State;
use daw_gui::popup::Popups;
use rune_ui::{El, PopupMenuRequest, Tx};

impl Popups for State {
    fn popup(&self) -> Option<&PopupMenuRequest> {
        self.popup.as_ref()
    }

    fn set_popup(&mut self, request: Option<PopupMenuRequest>) {
        self.popup = request;
        self.place_embedded();
    }

    /// Left and Right move to the menu bar's next menu while one of its menus is open, as
    /// Windows does, once the open menu hasn't used the key for a submenu.
    fn popup_key(&mut self, e: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
        use crate::views::menus::{self, MENUS};
        let by = match e.key {
            rune_ui::Key::Left => MENUS.len() - 1,
            rune_ui::Key::Right => 1,
            _ => return false,
        };
        let Some(i) = anchor(self).and_then(|a| a.strip_prefix("menu-")).and_then(|name| MENUS.iter().position(|m| *m == name)) else { return false };
        let next = MENUS[(i + by) % MENUS.len()];
        menus::open(self, next, format!("menu-{next}"), tx);
        true
    }
}

pub fn open(s: &mut State, request: PopupMenuRequest, tx: &mut Tx) {
    daw_gui::popup::open(s, request, tx);
}

pub fn anchor(s: &State) -> Option<&str> {
    daw_gui::popup::anchor(s)
}

/// The open menu's layer, to go last in the main window's root.
pub fn layers(s: &State) -> Option<El> {
    // Keep both painting and hit testing above raised previews and sticky mixer strips.
    let layer = daw_gui::popup::layer(s)?.raise();
    if anchor(s) != Some("menu-all") { return Some(layer) }
    // In compact mode only the first column represents menu bar titles.
    // Switch those immediately, retaining the usual grace period deeper in the tree.
    Some(layer.on_pointer_move_local(|_: &mut State, p, tx| {
        tx.live_only();
        tx.elements_at(p.window_x, p.window_y, |s: &mut State, stack, tx| {
            let index = stack.iter().find_map(|e| e.key()?.strip_prefix("popup-sub-")?.parse::<usize>().ok());
            if let Some(i) = index && anchor(s) == Some("menu-all") && let Some(popup) = s.popup.as_ref() {
                let path = popup.submenu_open_path();
                let mut path = path.borrow_mut();
                if path.first() != Some(&i) {
                    path.clear();
                    path.push(i);
                    return;
                }
            }
            tx.live_only();
        });
    }))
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
        let spec = rune_ui::AppSpec::new("daw", (1280.0, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(super::open).headless_runtime((1280.0, 960.0), rune_ui::Env::new(true, 1.0));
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
            press(&mut rt, "menu-all", &mut t);
            assert!(rt.state.popup.is_none(), "{name}: pressing the menu button again closes it");
        }
        assert!(keyed >= 5, "most menus show keys: {keyed}");
    }

    fn runtime(width: f32) -> rune_ui::Runtime<State> {
        let spec = rune_ui::AppSpec::new("daw", (width, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(super::open).headless_runtime((width, 960.0), rune_ui::Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    fn settle(rt: &mut rune_ui::Runtime<State>, t: &mut f64) {
        for _ in 0..4 {
            *t += 1.0 / 60.0;
            rt.frame(*t);
        }
    }

    #[test]
    fn a_press_outside_an_open_menu_closes_it_and_still_does_what_it_was_aimed_at() {
        let mut rt = runtime(2400.0);
        let mut t = 0.0;
        press(&mut rt, "menu-File", &mut t);
        assert_eq!(super::anchor(&rt.state), Some("menu-File"));
        let before = rt.state.project.metronome;
        let (x, y) = crate::cursor::middle(&rt, "metronome");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt, &mut t);
        assert!(rt.state.popup.is_none(), "the menu closed");
        assert_ne!(rt.state.project.metronome, before, "and the metronome button took the click");
    }

    #[test]
    fn left_and_right_move_between_the_menu_bars_menus() {
        let mut rt = runtime(2400.0);
        let mut t = 0.0;
        press(&mut rt, "menu-File", &mut t);
        let key = |rt: &mut rune_ui::Runtime<State>, key: rune_ui::Key, t: &mut f64| {
            rt.key(rune_ui::KeyEvent { key, mods: rune_ui::Mods::default() });
            settle(rt, t);
        };
        key(&mut rt, rune_ui::Key::Right, &mut t);
        assert_eq!(super::anchor(&rt.state), Some("menu-Edit"), "Right opens the next menu");
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("popup-item-undo")), "Edit's items show");
        key(&mut rt, rune_ui::Key::Left, &mut t);
        key(&mut rt, rune_ui::Key::Left, &mut t);
        assert_eq!(super::anchor(&rt.state), Some("menu-Help"), "Left goes back, round from the first to the last");
    }

    #[test]
    fn compact_menu_titles_also_switch_on_the_next_frame() {
        let mut rt = runtime(1280.0);
        let mut t = 0.0;
        press(&mut rt, "menu-all", &mut t);
        for i in [0, 1, 5, 3, 6] {
            let (x,y) = crate::cursor::middle(&rt, &format!("popup-sub-{i}"));
            rt.pointer_move(x,y);
            t += 1.0 / 120.0;
            rt.frame(t);
            assert_eq!(&*rt.state.popup.as_ref().unwrap().submenu_open_path().borrow(), &[i]);
            let key = format!("popup-sub-{i}-sub-menu");
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some(&key)), "{key}");
        }
    }

    #[test]
    fn sweeping_the_menu_bar_switches_on_the_next_frame() {
        let mut rt = runtime(2400.0);
        let mut t = 0.0;
        press(&mut rt, "menu-Help", &mut t);
        for name in crate::views::menus::MENUS {
            let key = format!("menu-{name}");
            let (x,y) = crate::cursor::middle(&rt, &key);
            rt.pointer_move(x,y);
            t += 1.0 / 120.0;
            rt.frame(t);
            assert_eq!(super::anchor(&rt.state), Some(key.as_str()));
            assert!((crate::cursor::rect(&rt, "popup-menu")[0] - crate::cursor::rect(&rt, &key)[0]).abs() < 2.0, "{name}");
        }
    }

    #[test]
    fn hovering_another_menu_bar_title_switches_menus_and_its_own_title_closes_it() {
        let mut rt = runtime(2400.0);
        let mut t = 0.0;
        press(&mut rt, "menu-File", &mut t);
        let (x, y) = crate::cursor::middle(&rt, "menu-Edit");
        rt.pointer_move(x, y);
        settle(&mut rt, &mut t);
        assert_eq!(super::anchor(&rt.state), Some("menu-Edit"), "hovering Edit opened its menu");
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("popup-item-undo")), "Edit's items show");
        press(&mut rt, "menu-Edit", &mut t);
        assert!(rt.state.popup.is_none(), "pressing the open title closes it");
        let (x, y) = crate::cursor::middle(&rt, "menu-View");
        rt.pointer_move(x, y);
        settle(&mut rt, &mut t);
        assert!(rt.state.popup.is_none(), "hovering a title with no menu open opens nothing");
    }

    #[test]
    fn a_dropdown_in_preferences_takes_hover_and_the_pick() {
        let mut rt = runtime(2400.0);
        let mut t = 0.0;
        rt.update(|s, _| s.open_prefs(crate::views::prefs::Window::Preferences, Some("Appearance")));
        settle(&mut rt, &mut t);
        let theme = rt.elements().iter().find(|e| e.label.as_deref().is_some_and(|l| l.starts_with("Theme: "))).and_then(|e| e.key.clone()).expect("the theme dropdown");
        press(&mut rt, &theme, &mut t);
        assert!(rt.state.popup.is_some(), "the dropdown opened");
        let (x, y) = crate::cursor::middle(&rt, "popup-item-theme-light");
        rt.pointer_move(x, y);
        settle(&mut rt, &mut t);
        assert!(rt.state.popup.is_some(), "hovering keeps it open");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt, &mut t);
        assert!(rt.state.popup.is_none(), "picking closes it");
        assert_eq!(rt.state.settings.theme, daw_core::settings::Theme::Light, "and the pick lands");
    }
}
