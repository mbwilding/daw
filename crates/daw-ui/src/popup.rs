//! Pop-up and context menus drawn in the main window. A native Windows menu runs its own
//! message loop, which leaves the window drawing only on a coarse timer while it's open.
//! Panels in windows of their own keep native menus: rune has no in-window hook for them.
//!
//! The open menu doesn't block the window: a press elsewhere closes it and still lands where it
//! was aimed, and hovering another menu bar title switches to that menu.

use std::cell::RefCell;
use std::rc::Rc;

use crate::app::State;
use crate::theme::{CYAN, PANEL, TEXT};
use rune_kit::{Menu, MenuEntry, MenuItem};
use rune_ui::{El, PopupAnchor, PopupEntry, PopupMenuRequest, Tx, el};

const LAYER: &str = "popup-layer";

pub fn open(s: &mut State, request: PopupMenuRequest, tx: &mut Tx) {
    // The trigger of the open menu pressed again closes it, as a menu bar title does.
    if let (Some(open), PopupAnchor::Key(key)) = (&s.popup, request.anchor())
        && matches!(open.anchor(), PopupAnchor::Key(k) if k == key)
    {
        close(s, tx);
        return;
    }
    s.popup = Some(request);
    s.place_embedded();
    tx.focus_when_shown("popup-menu", false);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.popup = None;
    s.place_embedded();
    tx.resolve_popup_menu(None);
}

/// The key of the element the open menu dropped from, if it dropped from one.
pub fn anchor(s: &State) -> Option<&str> {
    match s.popup.as_ref()?.anchor() {
        PopupAnchor::Key(k) => Some(k),
        _ => None,
    }
}

/// The open menu's layer, to go last in the main window's root.
pub fn layers(s: &State) -> Vec<El> {
    let Some(request) = &s.popup else { return Vec::new() };
    let kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: PANEL(), fg: TEXT(), accent: CYAN() });
    let mut inner = Vec::new();
    let _ = menu(request).build(&kit, &mut inner);
    let trigger = anchor(s).map(str::to_owned);
    vec![
        el().key(LAYER)
            .role("none")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .children(inner.into_iter().map(|e| e.hit().on_press_tx_any(|tx| tx.live_only()).preserve_focus_on_press(true)))
            .on_escape(close)
            .on_key(step_menu_bar)
            .on_any_press(move |_: &mut State, _, p, tx| {
                let trigger = trigger.clone();
                tx.elements_at(p.window_x, p.window_y, move |s: &mut State, stack: Vec<rune_ui::Picked>, tx| {
                    let inside = stack.iter().any(|e| e.key() != Some(LAYER) && e.path().split('/').any(|seg| seg == LAYER));
                    let on_trigger = trigger.is_some_and(|t| stack.iter().any(|e| e.key() == Some(t.as_str())));
                    if !inside && !on_trigger && s.popup.is_some() {
                        close(s, tx);
                    }
                });
            }),
    ]
}

/// Left and Right move to the menu bar's next menu while one of its menus is open, as Windows
/// does, once the open menu hasn't used the key for a submenu.
fn step_menu_bar(s: &mut State, e: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    use crate::views::menus::{self, MENUS};
    let by = match e.key {
        rune_ui::Key::Left => MENUS.len() - 1,
        rune_ui::Key::Right => 1,
        _ => return false,
    };
    let Some(i) = anchor(s).and_then(|a| a.strip_prefix("menu-")).and_then(|name| MENUS.iter().position(|m| *m == name)) else { return false };
    let next = MENUS[(i + by) % MENUS.len()];
    menus::open(s, next, format!("menu-{next}"), tx);
    true
}

fn menu(req: &PopupMenuRequest) -> Menu {
    let open_path = req.submenu_open_path();
    let current = open_path.borrow().clone();
    let mut menu = Menu::new("popup").label(rune_ui::labels::label(rune_ui::Label::ContextMenu)).min_width(req.min_width().max(160.0)).open(true);
    menu = match req.anchor_rect() {
        Some([x, y, _, _]) if req.positioned().is_some() => menu.at(x, y),
        Some([x, y, _, h]) => menu.at(x, y + h + 4.0),
        None => menu.at(req.point().x, req.point().y),
    };
    for entry in entries(req.menu().entries(), &[], &current, &open_path) {
        menu = match entry {
            MenuEntry::Item(i) => menu.item(*i),
            MenuEntry::Separator => menu.separator(),
            MenuEntry::Label(l) => menu.group_label(l),
            MenuEntry::Custom(e) => menu.custom(e),
        };
    }
    menu
}

fn entries(list: &[PopupEntry], prefix: &[usize], current: &[usize], open_path: &Rc<RefCell<Vec<usize>>>) -> Vec<MenuEntry> {
    list.iter()
        .enumerate()
        .map(|(idx, entry)| match entry {
            PopupEntry::Item(item) => {
                let id = item.id().to_owned();
                let mut row = MenuItem::new(item.title()).key(format!("popup-item-{id}")).disabled(!item.is_enabled());
                if item.is_checked() {
                    row = row.checked(true);
                }
                if let Some(keys) = item.key_equivalent_shortcut() {
                    row = row.shortcut(keys.menu_keycaps().join("+"));
                }
                MenuEntry::item(row.on_select_tx(move |s: &mut State, tx: &mut Tx| {
                    s.popup = None;
                    s.place_embedded();
                    tx.resolve_popup_menu(Some(&id));
                }))
            }
            PopupEntry::Submenu { title, menu, enabled } => {
                let mut path = prefix.to_vec();
                path.push(idx);
                let open = *enabled && current.starts_with(&path);
                let sub = entries(menu.entries(), &path, current, open_path);
                let key = format!("popup-sub-{}", path.iter().map(usize::to_string).collect::<Vec<_>>().join("-"));
                let (hover, click) = (Rc::clone(open_path), Rc::clone(open_path));
                let (hover_path, click_path) = (path.clone(), path);
                MenuEntry::item(
                    MenuItem::new(title)
                        .key(key)
                        .disabled(!*enabled)
                        .submenu(sub, open)
                        .on_submenu(move |_: &mut State, open: bool| {
                            let mut cur = hover.borrow_mut();
                            if open {
                                *cur = hover_path.clone();
                            } else if cur.starts_with(&hover_path) {
                                cur.truncate(hover_path.len() - 1);
                            }
                        })
                        .on_select(move |_: &mut State| {
                            let mut cur = click.borrow_mut();
                            if cur.starts_with(&click_path) {
                                cur.truncate(click_path.len() - 1);
                            } else {
                                *cur = click_path.clone();
                            }
                        }),
                )
            }
            _ => MenuEntry::Separator,
        })
        .collect()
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
