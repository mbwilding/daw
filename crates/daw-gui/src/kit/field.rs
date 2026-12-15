use super::icon;
use crate::theme::*;
use rune_ui::{El, TextEdit, el, row, text, text_input};

/// A single line search box.
pub fn search<S: 'static>(key: &str, edit: &TextEdit, placeholder: &str, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    search_with(key, edit, placeholder, access, |input| input)
}

pub fn search_with<S: 'static>(key: &str, edit: &TextEdit, placeholder: &str, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit, customize: impl FnOnce(El) -> El) -> El {
    row()
        .h(36.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(10.0)
        .fill(WELL())
        .border(1.0, fg(0.08))
        .child(icon::SEARCH.el(15.0, FAINT()))
        .child(customize(text_input(edit, BODY).key(key).single_line().grow(1.0).min_w(0.0).color(TEXT()).placeholder(placeholder, GHOST()).label(placeholder).on_edit(access)))
}

/// A single line field in a form, called `label` for screen readers.
pub fn plain<S: 'static>(key: &str, edit: &TextEdit, label: &str, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, BODY).key(key).single_line().w_full().px(10.0).py(7.0).radius(8.0).fill(WELL()).border(1.0, fg(0.12)).color(TEXT()).label(label).on_edit(access)
}

/// An inline single line editor, used for renaming in place.
pub fn inline<S: 'static>(key: &str, edit: &TextEdit, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, NAME).key(key).single_line().grow(1.0).min_w(0.0).color(TEXT()).px(6.0).py(3.0).radius(6.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).on_edit(access)
}

/// An inline rename `field`: Enter runs `keep`, and Escape or a click anywhere else runs `drop`,
/// leaving the old name.
pub fn rename<S: 'static>(field: El, keep: impl Fn(&mut S) + 'static, drop: impl Fn(&mut S) + 'static) -> El {
    let drop = std::rc::Rc::new(drop);
    let blur = drop.clone();
    field
        .on_submit(move |s: &mut S, _| keep(s))
        .on_escape(move |s: &mut S, _| drop(s))
        .on_focus_change(move |s: &mut S, focused, _| {
            if !focused {
                blur(s);
            }
        })
}

/// `inline` small enough for an item's title bar.
pub fn inline_small<S: 'static>(key: &str, edit: &TextEdit, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, TINY).key(key).single_line().grow(1.0).min_w(0.0).h(16.0).color(TEXT()).px(4.0).radius(4.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).on_edit(access)
}

/// A checkbox, or with `round` a radio button, named `name`. Dimmed and inert unless `enabled`.
pub fn tick<S: 'static>(key: &str, on: bool, round: bool, name: &str, enabled: bool, press: impl Fn(&mut S) + 'static) -> El {
    let r = tick_face(key, on, round, name, enabled);
    if enabled { r.on_press(press) } else { r }
}

/// [`tick`] without its press, for a caller to give it one.
pub fn tick_face(key: &str, on: bool, round: bool, name: &str, enabled: bool) -> El {
    let accent = if enabled { CYAN() } else { fg(0.2) };
    let mark = el().size(16.0, 16.0).radius(if round { 8.0 } else { 4.0 }).border(1.5, if on { accent } else { fg(0.3) }).center().children(on.then(|| el().size(8.0, 8.0).radius(if round { 4.0 } else { 2.0 }).fill(accent)));
    row().key(key).focusable(enabled).press_on_return().gap(10.0).py(3.0).center_y().role(if round { "radio" } else { "checkbox" }).checked(on).label(name).child(mark).child(text(name).font(BODY).color(if enabled { TEXT() } else { GHOST() }))
}

/// A small filled checkbox with a tick, for options under a form.
pub fn check(key: &str, label: &str, on: bool) -> El {
    row()
        .key(key)
        .gap(8.0)
        .py(4.0)
        .center_y()
        .role("checkbox")
        .focusable(true)
        .press_on_return()
        .checked(on)
        .label(label)
        .child(el().w(16.0).h(16.0).radius(4.0).center().fill(if on { CYAN() } else { fg(0.04) }).border(1.0, if on { CYAN() } else { fg(0.25) }).children(on.then(|| text("✓").font(SMALL).color(BG()))))
        .child(text(label).font(SMALL).color(TEXT_2()))
}

/// A form row: `name` on the left, `control` on the right, `gap` points apart at least.
pub fn labeled(name: &str, gap: f32, control: El) -> El {
    row().w_full().gap(gap).center_y().justify_between().child(text(name).font(BODY).color(TEXT_2()).truncate().min_w(0.0)).child(control)
}
