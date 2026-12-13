//! Pop-up and context menus drawn in the window that asked for them. A native Windows menu runs
//! its own message loop, which leaves the window drawing only on a coarse timer while it's open,
//! and a plugin's editor has no window of its own to open one from.
//!
//! The open menu doesn't block the window: a press elsewhere closes it and still lands where it
//! was aimed.

use std::cell::RefCell;
use std::rc::Rc;

use crate::theme::{CYAN, PANEL, TEXT};
use rune_kit::{Menu, MenuEntry, MenuItem};
use rune_ui::{El, KeyEvent, PopupAnchor, PopupEntry, PopupMenuRequest, Tx, el};

const LAYER: &str = "popup-layer";

/// A window's state that keeps its open menu.
pub trait Popups: Sized + 'static {
    fn popup(&self) -> Option<&PopupMenuRequest>;
    fn set_popup(&mut self, request: Option<PopupMenuRequest>);
    /// A key the open menu didn't use, said back when the window takes it.
    fn popup_key(&mut self, _: &KeyEvent, _: &mut Tx) -> bool {
        false
    }
}

/// The `on_popup_menu` hook.
pub fn open<S: Popups>(s: &mut S, request: PopupMenuRequest, tx: &mut Tx) {
    // The trigger of the open menu pressed again closes it, as a menu bar title does.
    if let (Some(open), PopupAnchor::Key(key)) = (s.popup(), request.anchor())
        && matches!(open.anchor(), PopupAnchor::Key(k) if k == key)
    {
        close(s, tx);
        return;
    }
    s.set_popup(Some(request));
    tx.focus_when_shown("popup-menu", false);
}

fn close<S: Popups>(s: &mut S, tx: &mut Tx) {
    s.set_popup(None);
    tx.resolve_popup_menu(None);
}

/// The key of the element the open menu dropped from, if it dropped from one.
pub fn anchor<S: Popups>(s: &S) -> Option<&str> {
    match s.popup()?.anchor() {
        PopupAnchor::Key(k) => Some(k),
        _ => None,
    }
}

/// The open menu's layer, to go last in the window's root.
pub fn layer<S: Popups>(s: &S) -> Option<El> {
    let request = s.popup()?;
    let kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed { bg: PANEL(), fg: TEXT(), accent: CYAN() });
    let mut inner = Vec::new();
    let _ = menu::<S>(request).build(&kit, &mut inner);
    let trigger = anchor(s).map(str::to_owned);
    Some(
        el().key(LAYER)
            .role("none")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .children(inner.into_iter().map(|e| e.hit().on_press(rune_ui::TxHandler::any(|tx| tx.live_only())).preserve_focus_on_press(true)))
            .on_escape(close::<S>)
            .on_key(S::popup_key)
            .on_any_press(move |_: &mut S, _, p, tx| {
                let trigger = trigger.clone();
                tx.elements_at(p.window_x, p.window_y, move |s: &mut S, stack: Vec<rune_ui::Picked>, tx| {
                    let inside = stack.iter().any(|e| e.key() != Some(LAYER) && e.path().split('/').any(|seg| seg == LAYER));
                    let on_trigger = trigger.is_some_and(|t| stack.iter().any(|e| e.key() == Some(t.as_str())));
                    if !inside && !on_trigger && s.popup().is_some() {
                        close(s, tx);
                    }
                });
            }),
    )
}

fn menu<S: Popups>(req: &PopupMenuRequest) -> Menu {
    let open_path = req.submenu_open_path();
    let current = open_path.borrow().clone();
    let mut menu = Menu::new("popup").label(rune_ui::labels::label(rune_ui::Label::ContextMenu)).min_width(req.min_width().max(160.0)).open(true);
    menu = match req.anchor_rect() {
        Some([x, y, _, _]) if req.positioned().is_some() => menu.at(x, y),
        Some([x, y, _, h]) => menu.at(x, y + h + 4.0),
        None => menu.at(req.point().x, req.point().y),
    };
    for entry in entries::<S>(req.menu().entries(), &[], &current, &open_path, matches!(req.anchor(), PopupAnchor::Key(key) if key == "menu-all")) {
        menu = match entry {
            MenuEntry::Item(i) => menu.item(*i),
            MenuEntry::Separator => menu.separator(),
            MenuEntry::Label(l) => menu.group_label(l),
            MenuEntry::Custom(e) => menu.custom(e),
        };
    }
    menu
}

fn entries<S: Popups>(list: &[PopupEntry], prefix: &[usize], current: &[usize], open_path: &Rc<RefCell<Vec<usize>>>, compact_root: bool) -> Vec<MenuEntry> {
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
                MenuEntry::item(row.on_select_tx(move |s: &mut S, tx: &mut Tx| {
                    s.set_popup(None);
                    tx.resolve_popup_menu(Some(&id));
                }))
            }
            PopupEntry::Submenu { title, menu, enabled } => {
                let mut path = prefix.to_vec();
                path.push(idx);
                let open = *enabled && current.starts_with(&path);
                let sub = if open { entries::<S>(menu.entries(), &path, current, open_path, false) } else { Vec::new() };
                let key = format!("popup-sub-{}", path.iter().map(usize::to_string).collect::<Vec<_>>().join("-"));
                let (hover, click) = (Rc::clone(open_path), Rc::clone(open_path));
                let (hover_path, click_path) = (path.clone(), path);
                MenuEntry::item(
                    MenuItem::new(title)
                        .key(key)
                        .disabled(!*enabled)
                        .submenu(sub, open)
                        .on_submenu(move |_: &mut S, open: bool| {
                            let mut cur = hover.borrow_mut();
                            if open {
                                *cur = hover_path.clone();
                            } else if cur.starts_with(&hover_path) {
                                cur.truncate(hover_path.len() - 1);
                            }
                        })
                        .on_select(move |_: &mut S| {
                            let mut cur = click.borrow_mut();
                            if !compact_root && cur.starts_with(&click_path) {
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
