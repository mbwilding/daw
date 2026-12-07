//! Typing a value into a dial: Enter on a focused dial, or a digit, opens a field in place of
//! its value that reads the value with [`daw_core::fx::Param::parse`], so a frequency also
//! takes a note name such as `A4`.

use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::fx::Param;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, text, text_input};
use std::cell::RefCell;
use std::rc::Rc;

/// The field's key: one dial is typed into at a time.
const FIELD: &str = "dial-typing";

const FIELD_W: f32 = 64.0;

/// A dial being typed into: its key, the text so far, its parameter and what a value does.
pub struct Typing {
    pub key: String,
    pub edit: TextEdit,
    param: Param,
    #[allow(clippy::type_complexity)]
    set: Rc<dyn Fn(&mut State, f32, Gesture)>,
}

thread_local! {
    /// The dial being typed into and its text, for the views being built.
    static SHOWN: RefCell<Option<(String, TextEdit)>> = const { RefCell::new(None) };
}

/// Note which dial is being typed into, before a window's views are built.
pub fn mirror(t: Option<&Typing>) {
    SHOWN.with(|s| *s.borrow_mut() = t.map(|t| (t.key.clone(), t.edit.clone())));
}

/// A dial's value line: `shown`, or the field while dial `key` is typed into.
pub fn value(key: &str, shown: String) -> El {
    SHOWN.with(|s| match s.borrow().as_ref().filter(|(k, _)| k == key) {
        Some((_, edit)) => {
            let field = text_input(edit, MONO).key(FIELD).single_line().w(FIELD_W).color(TEXT()).px(3.0).radius(4.0).fill(WELL()).border(1.0, CYAN().alpha(0.6)).label("Type a value").on_edit(|s: &mut State| s.typed_edit());
            crate::kit::field::rename(field, |s: &mut State| s.finish_typing(), |s: &mut State| s.typing = None)
        }
        None => text(shown).font(MONO).color(TEXT()),
    })
}

/// Let dial `key`, for `p` now at `value`, take a typed value: Enter opens its field with the
/// value selected, and a digit, point or minus opens it with that typed.
pub fn typable(dial: El, key: &str, p: Param, value: f32, set: impl Fn(&mut State, f32, Gesture) + 'static) -> El {
    let key = key.to_string();
    #[allow(clippy::type_complexity)]
    let set: Rc<dyn Fn(&mut State, f32, Gesture)> = Rc::new(set);
    dial.on_key(move |s: &mut State, k: &KeyEvent, tx: &mut Tx| {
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
        s.typing = Some(Typing { key: key.clone(), edit, param: p, set: set.clone() });
        tx.focus(FIELD, false);
        true
    })
}

impl State {
    /// The text being typed into a dial, or a spare while none is.
    pub fn typed_edit(&mut self) -> &mut TextEdit {
        match self.typing.as_mut() {
            Some(t) => &mut t.edit,
            None => &mut self.spare_edit,
        }
    }

    /// Set the dial being typed into to what was typed, or say why it can't be read.
    pub fn finish_typing(&mut self) {
        let Some(t) = self.typing.take() else { return };
        match t.param.parse(&t.edit.text) {
            Some(v) => (t.set)(self, v, Gesture::Step),
            None => self.notice = Some(format!("Couldn't read \u{201C}{}\u{201D} as {}", t.edit.text.trim(), t.param.name.to_lowercase())),
        }
    }
}

#[cfg(test)]
mod tests {
    use daw_core::Builtin;

    #[test]
    fn a_frequency_dial_takes_a_note_name_and_other_dials_their_units() {
        let mut s = crate::app::State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Phaser");
        let Some(Builtin::Phaser(p)) = s.chain(id)[0].builtin else { panic!("a phaser") };
        let params = Builtin::Phaser(p).params();
        let freq = params.iter().position(|p| p.name == "Freq").unwrap();
        let mix = params.iter().position(|p| p.name == "Mix").unwrap();
        let open = |s: &mut crate::app::State, index: usize, typed: &str| {
            let p = params[index];
            let set = move |s: &mut crate::app::State, v: f32, g| s.change_builtin(id, 0, p.name, g, |b| b.set(index, v));
            s.typing = Some(super::Typing { key: format!("fx-{index}"), edit: rune_ui::TextEdit::new(typed), param: p, set: std::rc::Rc::new(set) });
            s.finish_typing();
        };
        open(&mut s, freq, "A4");
        let value = |s: &crate::app::State, i| s.chain(id)[0].builtin.unwrap().get(i).unwrap();
        assert!((value(&s, freq) - 440.0).abs() < 1e-3, "{}", value(&s, freq));
        open(&mut s, freq, "C#5+50");
        assert!((value(&s, freq) - 570.61).abs() < 0.05, "{}", value(&s, freq));
        open(&mut s, mix, "25%");
        assert!((value(&s, mix) - 0.25).abs() < 1e-6);
        open(&mut s, freq, "loud");
        assert!(s.notice.as_deref().is_some_and(|n| n.contains("loud")), "{:?}", s.notice);
        assert!((value(&s, freq) - 570.61).abs() < 0.05, "a value it can't read changes nothing");
        assert!(s.typing.is_none());
    }

    #[test]
    fn enter_on_a_focused_dial_opens_its_field_and_enter_again_sets_what_was_typed() {
        use rune_ui::{Key, KeyEvent, Mods};
        let mut s = crate::app::State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[1].id;
        let id = Some(track);
        s.add_fx(id, "Phaser");
        let freq = Builtin::Phaser(Default::default()).params().iter().position(|p| p.name == "Freq").unwrap();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, &format!("fx-{}-0-{freq}", track.0));
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        let key = |rt: &mut rune_ui::Runtime<crate::app::State>, key: Key, t: f64| {
            rt.key(KeyEvent { key, mods: Mods::default() });
            rt.frame(t);
        };
        key(&mut rt, Key::Enter, 0.2);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some(super::FIELD));
        key(&mut rt, Key::Text("A3".into()), 0.3);
        key(&mut rt, Key::Enter, 0.4);
        let mut got = None;
        rt.update(|s, _| got = s.chain(id)[0].builtin.and_then(|b| b.get(freq)));
        assert!((got.unwrap() - 220.0).abs() < 1e-3, "{got:?}");
        rt.update(|s, _| assert!(s.typing.is_none()));
    }
}
