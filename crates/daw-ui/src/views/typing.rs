//! Typing a value into a dial: `daw_gui::typing`.

pub use daw_gui::typing::*;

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
            s.fx_ui.typing = Some(daw_gui::typing::Typing::new(format!("fx-{index}"), rune_ui::TextEdit::new(typed), p, std::rc::Rc::new(set)));
            daw_gui::typing::finish_typing(s);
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
        assert!(s.fx_ui.typing.is_none());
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
        assert_eq!(rt.presented_focus_key(), Some(daw_gui::typing::FIELD));
        key(&mut rt, Key::Text("A3".into()), 0.3);
        key(&mut rt, Key::Enter, 0.4);
        let mut got = None;
        rt.update(|s, _| got = s.chain(id)[0].builtin.and_then(|b| b.get(freq)));
        assert!((got.unwrap() - 220.0).abs() < 1e-3, "{got:?}");
        rt.update(|s, _| assert!(s.fx_ui.typing.is_none()));
    }
}
