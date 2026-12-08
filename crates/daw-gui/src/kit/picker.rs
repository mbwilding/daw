use super::icon;
use crate::theme::*;
use rune_ui::{El, PopupMenu, Tx, row, text};
use std::rc::Rc;

/// Opens a menu from `e` when pressed. The menu is built only then, from the state at the
/// time, so a view that rebuilds every frame pays nothing for its options.
pub fn on_menu<S: 'static>(e: El, anchor: impl Into<String>, menu: impl Fn(&S) -> PopupMenu + 'static, pick: impl Fn(&mut S, &str) + 'static) -> El {
    let anchor: Rc<str> = anchor.into().into();
    let pick = Rc::new(pick);
    e.on_press_tx(move |s: &mut S, tx: &mut Tx| {
        let pick = pick.clone();
        tx.popup_menu(menu(s), anchor.to_string(), move |s: &mut S, picked, _| {
            if let Some(id) = picked {
                pick(s, id);
            }
        });
    })
}

/// The face of a dropdown `w` points wide naming the current choice, with a chevron.
pub fn face(key: &str, value: &str, w: f32) -> El {
    row()
        .key(key)
        .w(w)
        .h(32.0)
        .px(10.0)
        .center_y()
        .justify_between()
        .radius(8.0)
        .fill(fg(0.04))
        .border(1.0, fg(0.1))
        .hover_fill(fg(0.08))
        .role("button")
        .focusable(true)
        .label(value)
        .child(text(value).font(BODY).color(TEXT()).truncate())
        .child(icon::CHEVRON_DOWN.el(12.0, DIM()))
}

/// A dropdown naming the current choice that opens a menu of them all, built when it opens.
pub fn picker<S: 'static>(key: &str, value: &str, w: f32, menu: impl Fn(&S) -> PopupMenu + 'static, pick: impl Fn(&mut S, &str) + 'static) -> El {
    on_menu(face(key, value, w), key, menu, pick)
}
