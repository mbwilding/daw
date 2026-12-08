//! Typing a value into a dial: Enter on a focused dial, or a digit, opens a field in place of
//! its value that reads the value with [`daw_core::fx::Param::parse`], so a frequency also
//! takes a note name such as `A4`.

use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::fx::Param;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, text, text_input};
use std::cell::RefCell;
use std::rc::Rc;

/// The field's key: one dial is typed into at a time.
pub const FIELD: &str = "dial-typing";

const FIELD_W: f32 = 64.0;

/// What a typed value does to its dial's parameter.
pub type SetValue<S> = Rc<dyn Fn(&mut S, f32, Gesture)>;

/// A dial being typed into: its key, the text so far, its parameter and what a value does.
pub struct Typing<S> {
    pub key: String,
    pub edit: TextEdit,
    param: Param,
    set: SetValue<S>,
}

thread_local! {
    /// The dial being typed into and its text, for the views being built.
    static SHOWN: RefCell<Option<(String, TextEdit)>> = const { RefCell::new(None) };
}

/// Note which dial is being typed into, before a window's views are built.
pub fn mirror<S>(t: Option<&Typing<S>>) {
    SHOWN.with(|s| *s.borrow_mut() = t.map(|t| (t.key.clone(), t.edit.clone())));
}

/// A dial's value line: `shown`, or the field while dial `key` is typed into.
pub fn value<S: FxHost>(key: &str, shown: String) -> El {
    SHOWN.with(|s| match s.borrow().as_ref().filter(|(k, _)| k == key) {
        Some((_, edit)) => {
            let field = text_input(edit, MONO).key(FIELD).single_line().w(FIELD_W).color(TEXT()).px(3.0).radius(4.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).label("Type a value").on_edit(|s: &mut S| typed_edit(s));
            crate::kit::field::rename(field, |s: &mut S| finish_typing(s), |s: &mut S| s.ui_mut().typing = None)
        }
        None => text(shown).font(MONO).color(TEXT()),
    })
}

/// Let dial `key`, for `p` now at `value`, take a typed value: Enter opens its field with the
/// value selected, and a digit, point or minus opens it with that typed.
pub fn typable<S: FxHost>(dial: El, key: &str, p: Param, value: f32, set: impl Fn(&mut S, f32, Gesture) + 'static) -> El {
    let key = key.to_string();
    let set: SetValue<S> = Rc::new(set);
    dial.on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| {
        let start = match &k.key {
            Key::Enter => p.format(value),
            Key::Text(t) if !k.mods.ctrl && !k.mods.cmd && !k.mods.alt && t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') && !t.is_empty() => t.clone(),
            _ => return false,
        };
        let mut edit = TextEdit::new(start);
        if matches!(k.key, Key::Enter) {
            edit.anchor = 0;
        }
        edit.focused = true;
        s.ui_mut().typing = Some(Typing { key: key.clone(), edit, param: p, set: set.clone() });
        tx.focus(FIELD, false);
        true
    })
}

/// The text being typed into a dial, or a spare while none is.
pub fn typed_edit<S: FxHost>(s: &mut S) -> &mut TextEdit {
    if s.ui_mut().typing.is_some() {
        return &mut s.ui_mut().typing.as_mut().expect("typing").edit;
    }
    s.spare_edit()
}

/// Set the dial being typed into to what was typed, or say why it can't be read.
pub fn finish_typing<S: FxHost>(s: &mut S) {
    let Some(t) = s.ui_mut().typing.take() else { return };
    match t.param.parse(&t.edit.text) {
        Some(v) => (t.set)(s, v, Gesture::Step),
        None => s.notice(format!("Couldn't read \u{201C}{}\u{201D} as {}", t.edit.text.trim(), t.param.name.to_lowercase())),
    }
}

impl<S> Typing<S> {
    pub fn new(key: String, edit: TextEdit, param: Param, set: SetValue<S>) -> Typing<S> {
        Typing { key, edit, param, set }
    }
}
