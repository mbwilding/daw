use super::icon;
use crate::theme::*;
use rune_ui::{El, TextEdit, row, text_input};

/// A single line search box.
pub fn search<S: 'static>(key: &str, edit: &TextEdit, placeholder: &str, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    row()
        .h(36.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(10.0)
        .fill(WELL())
        .border(1.0, fg(0.08))
        .child(icon::SEARCH.el(15.0, FAINT()))
        .child(text_input(edit, BODY).key(key).single_line().grow(1.0).min_w(0.0).color(TEXT()).placeholder(placeholder, GHOST()).label(placeholder).on_edit(access))
}

/// A single line field in a form, called `label` for screen readers.
pub fn plain<S: 'static>(key: &str, edit: &TextEdit, label: &str, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, BODY).key(key).single_line().w_full().px(10.0).py(7.0).radius(8.0).fill(WELL()).border(1.0, fg(0.12)).color(TEXT()).label(label).on_edit(access)
}

/// An inline single line editor, used for renaming in place.
pub fn inline<S: 'static>(key: &str, edit: &TextEdit, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, NAME).key(key).single_line().grow(1.0).min_w(0.0).color(TEXT()).px(6.0).py(3.0).radius(6.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).on_edit(access)
}

/// `inline` small enough for an item's title bar.
pub fn inline_small<S: 'static>(key: &str, edit: &TextEdit, access: for<'a> fn(&'a mut S) -> &'a mut TextEdit) -> El {
    text_input(edit, TINY).key(key).single_line().grow(1.0).min_w(0.0).h(16.0).color(TEXT()).px(4.0).radius(4.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).on_edit(access)
}
