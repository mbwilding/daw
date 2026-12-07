//! Key bindings: each action's keys by its command id, the defaults below with the user's own
//! in the settings on top, as chords such as "mod+shift+s" (`mod` is ⌘ on macOS, Ctrl
//! elsewhere).

use daw_core::Settings;
use rune_ui::{Chord, Key, KeyEvent, PhysicalKeyCode, PopupEntry, PopupMenu, Tx};

pub const DEFAULTS: &[(&str, &[&str])] = &[
    ("new", &["mod+n"]),
    ("open", &["mod+o"]),
    ("save", &["mod+s"]),
    ("save-as", &["mod+alt+s"]),
    ("render", &["mod+alt+r"]),
    ("undo", &["mod+z"]),
    ("redo", &["mod+shift+z"]),
    ("split", &["s"]),
    ("item-copy", &["mod+c"]),
    ("item-cut", &["mod+x"]),
    ("item-paste", &["mod+v"]),
    ("items-select-all", &["mod+a"]),
    ("split-selection", &["shift+s"]),
    ("loop-set-start", &["{"]),
    ("loop-set-end", &["}"]),
    ("stretch-cursor", &["shift+w"]),
    ("transient-next", &["tab"]),
    ("transient-prev", &["shift+tab"]),
    ("edit-inline", &["e"]),
    ("toggle-browser", &["mod+alt+x"]),
    ("toggle-master-track", &["mod+alt+m"]),
    ("toggle-dock", &["alt+d"]),
    ("zoom-in", &["=", "plus", "up"]),
    ("zoom-out", &["minus", "down"]),
    ("zoom-taller", &["mod+shift+up", "pageup"]),
    ("zoom-shorter", &["mod+shift+down", "pagedown"]),
    ("zoom-peaks-in", &["shift+up"]),
    ("zoom-peaks-out", &["shift+down"]),
    ("track-next", &["mod+alt+down"]),
    ("track-prev", &["mod+alt+up"]),
    ("track-next-add", &["mod+alt+shift+down"]),
    ("track-prev-add", &["mod+alt+shift+up"]),
    ("cursor-right", &["right"]),
    ("cursor-left", &["left"]),
    ("cursor-right-select", &["shift+right"]),
    ("cursor-left-select", &["shift+left"]),
    ("forward", &["mod+right"]),
    ("rewind", &["mod+left"]),
    ("cursor-right-grid", &["mod+shift+right"]),
    ("cursor-left-grid", &["mod+shift+left"]),
    ("scroll-left", &["alt+left"]),
    ("scroll-right", &["alt+right"]),
    ("scroll-up", &["alt+up"]),
    ("scroll-down", &["alt+down"]),
    ("track-volume-up", &["mod+up"]),
    ("track-volume-down", &["mod+down"]),
    ("zoom-fit", &["mod+pagedown"]),
    ("add-track", &["mod+t"]),
    ("insert-media", &["insert"]),
    ("add-marker", &["m"]),
    ("add-region", &["shift+r"]),
    ("audio-settings", &["mod+comma"]),
    ("preferences", &["mod+p"]),
    ("project-settings", &["alt+enter"]),
    ("snap", &["alt+s"]),
    ("ripple-cycle", &["alt+p"]),
    ("loop", &["r"]),
    ("record", &["mod+r"]),
    ("actions", &["mod+shift+p", "?"]),
    ("play-stop", &["space"]),
    ("play-pause", &["enter", "mod+space"]),
    ("go-start", &["home", "w"]),
    ("go-end", &["end"]),
    ("delete-selected", &["delete", "backspace"]),
    ("item-duplicate", &["mod+d"]),
    ("item-properties", &["f2"]),
    ("item-pitch-up", &["shift+0"]),
    ("item-pitch-down", &["shift+9"]),
    ("item-pitch-up-cent", &["shift+8"]),
    ("item-pitch-down-cent", &["shift+7"]),
    ("item-group", &["g"]),
    ("item-ungroup", &["u"]),
    ("goto-marker-1", &["1"]),
    ("goto-marker-2", &["2"]),
    ("goto-marker-3", &["3"]),
    ("goto-marker-4", &["4"]),
    ("goto-marker-5", &["5"]),
    ("goto-marker-6", &["6"]),
    ("goto-marker-7", &["7"]),
    ("goto-marker-8", &["8"]),
    ("goto-marker-9", &["9"]),
    ("item-group-select", &["mod+g"]),
    ("item-grouping", &["alt+shift+g"]),
    ("goto-marker-10", &["0"]),
    ("marker-prev", &["["]),
    ("marker-next", &["]"]),
    ("loop-shift-left", &["<"]),
    ("loop-shift-right", &[">"]),
    ("auto-crossfade", &["alt+x"]),
    ("item-glue", &["mod+shift+g"]),
    ("item-mute", &["alt+m"]),
    ("item-take-fx", &["shift+e"]),
    ("item-external-editor", &["mod+alt+e"]),
    ("dynamic-split", &["d"]),
    ("transient-settings", &["mod+alt+shift+t"]),
    ("dock-mixer", &["mod+m"]),
    ("dock-video", &["mod+shift+v"]),
    ("dock-matrix", &["alt+r"]),
    ("toggle-tempo", &["alt+t"]),
    ("about", &["mod+f1"]),
    ("quit", &["mod+q"]),
];

/// The keys bound to `id`, as written.
pub fn bound<'a>(settings: &'a Settings, id: &str) -> Vec<&'a str> {
    let id = if id == "track-add" { "add-track" } else { id };
    match settings.keys.get(id) {
        Some(own) => own.iter().map(String::as_str).collect(),
        None => DEFAULTS.iter().find(|(d, _)| *d == id).map_or(Vec::new(), |(_, k)| k.to_vec()),
    }
}

fn chords(settings: &Settings, id: &str) -> Vec<Chord> {
    bound(settings, id).into_iter().filter_map(|k| k.parse().ok()).collect()
}

/// The first key bound to `id`, as a menu shows it.
pub fn shortcut(settings: &Settings, id: &str) -> Option<rune_ui::Shortcut> {
    bound(settings, id).into_iter().find_map(|k| k.parse().ok())
}

/// `menu` with each command's first key beside it, as REAPER's menus show them, read from the
/// bindings as they are now so remapped keys show their new chord.
pub fn hint(settings: &Settings, menu: PopupMenu) -> PopupMenu {
    let mut out = menu.entries().iter().fold(PopupMenu::new(), |out, e| match e {
        PopupEntry::Item(i) if i.key_equivalent_shortcut().is_none() && crate::views::menus::Cmd::parse(i.id()).is_some() => match shortcut(settings, i.id()) {
            Some(k) => out.item(i.clone().key_equivalent(k)),
            None => out.item(i.clone()),
        },
        PopupEntry::Item(i) => out.item(i.clone()),
        PopupEntry::Separator => out.separator(),
        PopupEntry::Submenu { title, menu, enabled } => out.submenu_enabled(title.clone(), hint(settings, menu.clone()), *enabled),
        _ => out,
    });
    if let Some(id) = menu.selected_id() {
        out = out.selected(id);
    }
    if let Some(style) = menu.menu_style() {
        out = out.style(style.clone());
    }
    out
}

/// The keys bound to `id` as the platform writes them, such as "Ctrl+Shift+S".
pub fn labels(settings: &Settings, id: &str) -> Vec<String> {
    chords(settings, id).iter().map(Chord::label).collect()
}

/// Every action with keys of its own or by default.
fn ids(settings: &Settings) -> impl Iterator<Item = &str> {
    DEFAULTS.iter().map(|(id, _)| *id).chain(settings.keys.keys().map(String::as_str).filter(|id| !DEFAULTS.iter().any(|(d, _)| d == id)))
}

/// Every action's chords, read from the user's keys that are kept with them.
type Parsed = (std::collections::BTreeMap<String, Vec<String>>, Vec<(String, Vec<Chord>)>);

thread_local! {
    static PARSED: std::cell::RefCell<Option<Parsed>> = const { std::cell::RefCell::new(None) };
}

/// The action a key press runs.
pub fn find(settings: &Settings, e: &KeyEvent, tx: &Tx) -> Option<String> {
    PARSED.with_borrow_mut(|parsed| {
        if parsed.as_ref().is_none_or(|(keys, _)| *keys != settings.keys) {
            let all = ids(settings).map(|id| (id.to_string(), chords(settings, id))).collect();
            *parsed = Some((settings.keys.clone(), all));
        }
        let (_, all) = parsed.as_ref()?;
        all.iter().find(|(_, chords)| chords.iter().any(|c| c.matches_tx(e, tx))).map(|(id, _)| id.clone())
    })
}

/// REAPER's number pad defaults, read from the physical key so Num Lock doesn't matter and
/// the digits don't go to markers: the MIDI editor's while `midi`, else the arrange's.
pub fn numpad(code: PhysicalKeyCode, m: rune_ui::Mods, midi: bool) -> Option<&'static str> {
    use PhysicalKeyCode as K;
    if m.shift {
        return None;
    }
    let (ctrl, alt) = (m.cmd || m.ctrl, m.alt);
    Some(match (midi, code, ctrl, alt) {
        (false, K::NumpadAdd, false, false) => "zoom-in",
        (false, K::NumpadSubtract, false, false) => "zoom-out",
        (false, K::Numpad8, false, false) => "item-nudge-up",
        (false, K::Numpad2, false, false) => "item-nudge-down",
        (false, K::Numpad4, false, false) => "item-nudge-left",
        (false, K::Numpad6, false, false) => "item-nudge-right",
        (false, K::Numpad7, false, false) => "item-edges-left",
        (false, K::Numpad9, false, false) => "item-edges-right",
        (false, K::Numpad1, false, false) => "item-contents-left",
        (false, K::Numpad3, false, false) => "item-contents-right",
        (false, K::Numpad4, true, false) => "item-left-grow",
        (false, K::Numpad6, true, false) => "item-left-shrink",
        (false, K::Numpad4, false, true) => "item-right-shrink",
        (false, K::Numpad6, false, true) => "item-right-grow",
        (true, K::NumpadAdd, false, false) => "midi-zoom-in",
        (true, K::NumpadSubtract, false, false) => "midi-zoom-out",
        (true, K::Numpad8, false, false) => "notes-up",
        (true, K::Numpad2, false, false) => "notes-down",
        (true, K::Numpad8, false, true) => "notes-octave-up",
        (true, K::Numpad2, false, true) => "notes-octave-down",
        (true, K::Numpad4, false, false) => "notes-left",
        (true, K::Numpad6, false, false) => "notes-right",
        (true, K::Numpad4, false, true) => "notes-left-pixel",
        (true, K::Numpad6, false, true) => "notes-right-pixel",
        (true, K::Numpad4, true, false) => "midi-cursor-left",
        (true, K::Numpad6, true, false) => "midi-cursor-right",
        (true, K::Numpad4, true, true) => "midi-cursor-left-pixel",
        (true, K::Numpad6, true, true) => "midi-cursor-right-pixel",
        (true, K::Numpad8, true, false) => "pitch-cursor-up",
        (true, K::Numpad2, true, false) => "pitch-cursor-down",
        (true, K::Numpad5, true, false) => "notes-insert",
        _ => return None,
    })
}

/// The chord a key press makes, to bind it. Modifiers alone make none.
pub fn chord(e: &KeyEvent) -> Option<Chord> {
    let key = match &e.key {
        Key::Text(t) => match t.as_str() {
            " " => "space".to_string(),
            "+" => "plus".to_string(),
            "-" => "minus".to_string(),
            "," => "comma".to_string(),
            t if t.chars().count() == 1 => t.to_lowercase(),
            _ => return None,
        },
        Key::Command(c) => match c {
            ' ' => "space".into(),
            '+' => "plus".into(),
            '-' => "minus".into(),
            ',' => "comma".into(),
            c => c.to_lowercase().to_string(),
        },
        Key::Enter => "enter".into(),
        Key::Tab => "tab".into(),
        Key::Backspace => "backspace".into(),
        Key::Delete => "delete".into(),
        Key::Insert => "insert".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        Key::PageUp => "pageup".into(),
        Key::PageDown => "pagedown".into(),
        Key::Left => "left".into(),
        Key::Right => "right".into(),
        Key::Up => "up".into(),
        Key::Down => "down".into(),
        Key::Function(n) => format!("f{n}"),
        _ => return None,
    };
    let m = e.mods;
    let mac = cfg!(target_os = "macos");
    let mut parts = Vec::new();
    if m.cmd {
        parts.push("mod");
    }
    if m.ctrl && (mac || !m.cmd) {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    let shifted_char = matches!(&e.key, Key::Text(t) if t.chars().count() == 1 && !t.chars().all(|c| c.is_alphanumeric()));
    if m.shift && !shifted_char {
        parts.push("shift");
    }
    parts.push(&key);
    parts.join("+").parse().ok()
}

/// Bind `chord` to `id` alone, or clear its keys with `None`. Returns the actions the chord
/// was taken from.
pub fn bind(settings: &mut Settings, id: &str, chord: Option<Chord>) -> Vec<String> {
    let mut taken = Vec::new();
    if let Some(c) = chord {
        let others: Vec<String> = ids(settings).filter(|o| *o != id).map(str::to_string).collect();
        for other in others {
            let keys = bound(settings, &other);
            let kept: Vec<String> = keys.iter().filter(|k| k.parse::<Chord>().ok() != Some(c)).map(|k| k.to_string()).collect();
            if kept.len() != keys.len() {
                settings.keys.insert(other.clone(), kept);
                taken.push(other);
            }
        }
    }
    let keys = chord.map_or(Vec::new(), |c| vec![c.to_string()]);
    if DEFAULTS.iter().any(|(d, k)| *d == id && k.iter().copied().eq(keys.iter().map(String::as_str))) {
        settings.keys.remove(id);
    } else {
        settings.keys.insert(id.to_string(), keys);
    }
    taken
}

/// Put every action's keys back to the defaults.
pub fn reset(settings: &mut Settings) {
    settings.keys.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::Mods;

    fn press(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    fn shown(menu: &PopupMenu, id: &str) -> Option<String> {
        menu.entries().iter().find_map(|e| match e {
            PopupEntry::Item(i) if i.id() == id => Some(i.key_equivalent_shortcut().map(|k| k.to_string()).unwrap_or_default()),
            PopupEntry::Submenu { menu, .. } => shown(menu, id),
            _ => None,
        })
    }

    #[test]
    fn menus_show_each_commands_key_as_bound_now() {
        let mut s = crate::app::State::new();
        let menu = |s: &crate::app::State| crate::views::menus::MENUS.iter().fold(PopupMenu::new(), |m, n| m.submenu(*n, hint(&s.settings, crate::views::menus::build(s, n))));
        let all = menu(&s);
        let mut checked = 0;
        for (id, keys) in DEFAULTS {
            if let Some(k) = shown(&all, id) {
                let first = keys.iter().find_map(|k| k.parse::<rune_ui::Shortcut>().ok()).map(|k| k.to_string()).unwrap_or_default();
                assert_eq!(k, first, "{id} shows its first default key");
                checked += 1;
            }
        }
        assert!(checked > 40, "most bound commands are in a menu: {checked}");
        let ctrl_u = "mod+u".parse::<Chord>().unwrap();
        bind(&mut s.settings, "undo", Some(ctrl_u));
        assert_eq!(shown(&menu(&s), "undo").unwrap(), "mod+u".parse::<rune_ui::Shortcut>().unwrap().to_string(), "a remapped key shows its new chord");
        s.settings.keys.insert("undo".into(), Vec::new());
        assert_eq!(shown(&menu(&s), "undo").unwrap(), "", "an action with no key shows none");
    }

    #[test]
    fn every_default_parses_and_names_a_command() {
        for (id, keys) in DEFAULTS {
            assert!(crate::views::menus::Cmd::parse(id).is_some(), "{id} isn't a command");
            for k in *keys {
                assert!(k.parse::<Chord>().is_ok(), "{k} for {id} isn't a chord");
            }
        }
    }

    #[test]
    fn a_new_binding_moves_the_key_and_resets_to_the_default() {
        let mut s = Settings::default();
        let ctrl_t = chord(&press(Key::Command('t'), Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), ..Default::default() })).unwrap();
        assert_eq!(ctrl_t.to_string(), "mod+t");
        let taken = bind(&mut s, "loop", Some(ctrl_t));
        assert_eq!(taken, vec!["add-track".to_string()]);
        assert_eq!(bound(&s, "loop"), vec!["mod+t"]);
        assert!(bound(&s, "add-track").is_empty());
        bind(&mut s, "loop", Some("r".parse().unwrap()));
        assert!(!s.keys.contains_key("loop"), "back to its default, so nothing is kept");
        bind(&mut s, "split", None);
        assert!(bound(&s, "split").is_empty());
        reset(&mut s);
        assert_eq!(bound(&s, "split"), vec!["s"]);
    }

    #[test]
    fn the_number_pad_edits_items_or_notes_and_names_commands() {
        use PhysicalKeyCode as K;
        let none = Mods::default();
        assert_eq!(numpad(K::Numpad8, none, false), Some("item-nudge-up"));
        assert_eq!(numpad(K::Numpad8, none, true), Some("notes-up"));
        assert_eq!(numpad(K::Digit8, none, false), None);
        let held = [Mods::default(), Mods { cmd: true, ..none }, Mods { alt: true, ..none }, Mods { cmd: true, alt: true, ..none }];
        for code in [K::Numpad1, K::Numpad2, K::Numpad3, K::Numpad4, K::Numpad5, K::Numpad6, K::Numpad7, K::Numpad8, K::Numpad9, K::NumpadAdd, K::NumpadSubtract] {
            for (m, midi) in held.iter().flat_map(|&m| [(m, false), (m, true)]) {
                if let Some(id) = numpad(code, m, midi) {
                    assert!(crate::views::menus::Cmd::parse(id).is_some(), "{id} isn't a command");
                }
            }
        }
    }

    #[test]
    fn presses_make_chords() {
        let shift_r = chord(&press(Key::Text("R".into()), Mods { shift: true, ..Default::default() })).unwrap();
        assert_eq!(shift_r.to_string(), "shift+r");
        assert_eq!(chord(&press(Key::Function(5), Mods::default())).unwrap().to_string(), "f5");
        assert_eq!(chord(&press(Key::Text("-".into()), Mods::default())).unwrap(), "minus".parse::<Chord>().unwrap());
    }
}
