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
    ("save-new-version", &["mod+alt+shift+s"]),
    ("render", &["mod+alt+r"]),
    ("undo", &["mod+z"]),
    ("redo", &["mod+shift+z"]),
    ("split", &["s"]),
    ("nudge-dialog", &["n"]),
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
    ("zoom-in", &["=", "plus", "up", "num+"]),
    ("zoom-out", &["minus", "down", "num-"]),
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
    ("settings-search", &["mod+shift+comma"]),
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
    ("item-rate-up", &["shift+6"]),
    ("item-rate-down", &["shift+5"]),
    ("item-rate-up-fine", &["shift+4"]),
    ("item-rate-down-fine", &["shift+3"]),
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
    // The number pad, by its own keys, as REAPER binds it.
    ("item-nudge-up", &["num8"]),
    ("item-nudge-down", &["num2"]),
    ("item-nudge-left", &["num4"]),
    ("item-nudge-right", &["num6"]),
    ("item-edges-left", &["num7"]),
    ("item-edges-right", &["num9"]),
    ("item-contents-left", &["num1"]),
    ("item-contents-right", &["num3"]),
    ("item-left-grow", &["mod+num4"]),
    ("item-left-shrink", &["mod+num6"]),
    ("item-right-shrink", &["alt+num4"]),
    ("item-right-grow", &["alt+num6"]),
    ("midi-zoom-in", &["num+"]),
    ("midi-zoom-out", &["num-"]),
    ("notes-up", &["num8"]),
    ("notes-down", &["num2"]),
    ("notes-octave-up", &["alt+num8"]),
    ("notes-octave-down", &["alt+num2"]),
    ("notes-left", &["num4"]),
    ("notes-right", &["num6"]),
    ("notes-left-pixel", &["alt+num4"]),
    ("notes-right-pixel", &["alt+num6"]),
    ("midi-cursor-left", &["mod+num4"]),
    ("midi-cursor-right", &["mod+num6"]),
    ("midi-cursor-left-pixel", &["mod+alt+num4"]),
    ("midi-cursor-right-pixel", &["mod+alt+num6"]),
    ("pitch-cursor-up", &["mod+num8"]),
    ("pitch-cursor-down", &["mod+num2"]),
    ("notes-insert", &["mod+num5"]),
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
    bound(settings, id).into_iter().filter_map(|k| if is_pad(k) { Some(pad_label(k)) } else { k.parse::<Chord>().ok().map(|c| c.label()) }).collect()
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

fn with_bindings<R>(settings: &Settings, read: impl FnOnce(&[(String, Vec<Chord>)]) -> R) -> R {
    PARSED.with_borrow_mut(|parsed| {
        if parsed.as_ref().is_none_or(|(keys, _)| *keys != settings.keys) {
            let all = ids(settings).map(|id| (id.to_string(), chords(settings, id))).collect();
            *parsed = Some((settings.keys.clone(), all));
        }
        read(&parsed.as_ref().expect("bindings populated above").1)
    })
}

/// The MIDI editor's actions take priority in its own section.
pub fn find(settings: &Settings, e: &KeyEvent, tx: &Tx, midi: bool) -> Option<String> {
    with_bindings(settings, |all| {
        let mut hits = all.iter().filter(|(_, chords)| chords.iter().any(|c| c.matches_tx(e, tx))).map(|(id, _)| id);
        let first = hits.next()?;
        Some(std::iter::once(first).chain(hits).find(|id| midi_section(id) == midi).unwrap_or(first).clone())
    })
}

/// Whether `id` belongs to the MIDI editor, whose keys REAPER keeps apart from the arrange's.
pub fn midi_section(id: &str) -> bool {
    id.starts_with("notes-") || id.starts_with("midi-") || id.starts_with("pitch-cursor")
}

fn pad_name(code: PhysicalKeyCode) -> Option<&'static str> {
    use PhysicalKeyCode as K;
    Some(match code {
        K::Numpad0 => "num0",
        K::Numpad1 => "num1",
        K::Numpad2 => "num2",
        K::Numpad3 => "num3",
        K::Numpad4 => "num4",
        K::Numpad5 => "num5",
        K::Numpad6 => "num6",
        K::Numpad7 => "num7",
        K::Numpad8 => "num8",
        K::Numpad9 => "num9",
        K::NumpadAdd => "num+",
        K::NumpadSubtract => "num-",
        K::NumpadMultiply => "num*",
        K::NumpadDivide => "num/",
        _ => return None,
    })
}

/// A number pad key with `m` held, written as its bindings are, such as "mod+num4". Read from
/// the physical key, so Num Lock doesn't matter. Shift is left out, as it turns the pad's keys
/// into others.
pub fn pad_chord(code: PhysicalKeyCode, m: rune_ui::Mods) -> Option<String> {
    let name = pad_name(code)?;
    if m.shift {
        return None;
    }
    let mut parts = Vec::new();
    if m.cmd {
        parts.push("mod");
    }
    if m.ctrl && (cfg!(target_os = "macos") || !m.cmd) {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    parts.push(name);
    Some(parts.join("+"))
}

/// Whether `k` is a key as bindings write them: a chord, or a number pad key like "alt+num6".
pub fn is_key(k: &str) -> bool {
    is_pad(k) || k.parse::<Chord>().is_ok()
}

/// A number pad key's modifiers and its pad name, such as (["alt"], "num+").
fn pad_parts(mut k: &str) -> (Vec<&str>, &str) {
    let mut mods = Vec::new();
    while let Some((m, rest)) = ["mod", "ctrl", "alt"].iter().find_map(|m| k.strip_prefix(m).and_then(|r| r.strip_prefix('+')).map(|r| (*m, r))) {
        mods.push(m);
        k = rest;
    }
    (mods, k)
}

fn is_pad(k: &str) -> bool {
    let (_, name) = pad_parts(k);
    name.len() == 4 && name.starts_with("num")
}

/// The action a number pad key runs, the MIDI editor's own first while `midi`, falling back to
/// the arrange's as REAPER passes unbound keys on.
pub fn find_pad(settings: &Settings, key: &str, midi: bool) -> Option<String> {
    let hits: Vec<&str> = ids(settings).filter(|id| bound(settings, id).contains(&key)).collect();
    hits.iter().find(|id| midi_section(id) == midi).or(hits.first()).map(|id| id.to_string())
}

/// A number pad key as people write it, such as "Ctrl+Num 4".
fn pad_label(k: &str) -> String {
    let (mods, name) = pad_parts(k);
    let mac = cfg!(target_os = "macos");
    mods.into_iter()
        .map(|m| match m {
            "mod" if mac => "⌘",
            "alt" if mac => "⌥",
            "alt" => "Alt",
            _ => "Ctrl",
        })
        .map(str::to_string)
        .chain([format!("Num {}", &name[3..])])
        .collect::<Vec<_>>()
        .join("+")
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
    bind_key(settings, id, chord.map(|c| c.to_string()))
}

/// [`bind`] for any key as written, number pad keys among them. Only actions in the same
/// section as `id` lose it, as REAPER keeps the MIDI editor's keys apart.
pub fn bind_key(settings: &mut Settings, id: &str, key: Option<String>) -> Vec<String> {
    assign(settings, id, key, false)
}

pub fn import_key(settings: &mut Settings, id: &str, key: &str) -> Vec<String> {
    assign(settings, id, Some(key.into()), true)
}

pub fn conflicts(settings: &Settings, id: &str, key: &str) -> Vec<String> {
    if is_pad(key) {
        return ids(settings).filter(|other| *other != id && midi_section(other) == midi_section(id)
            && bound(settings, other).contains(&key)).map(str::to_string).collect();
    }
    let Ok(chord) = key.parse::<Chord>() else { return Vec::new() };
    with_bindings(settings, |all| all.iter()
        .filter(|(other, keys)| other != id && midi_section(other) == midi_section(id) && keys.contains(&chord))
        .map(|(other, _)| other.clone()).collect())
}

#[test]
fn pad_conflicts_stay_in_the_active_section() {
    assert_eq!(conflicts(&Settings::default(), "item-mute", "num4"), ["item-nudge-left"]);
}

fn assign(settings: &mut Settings, id: &str, key: Option<String>, append: bool) -> Vec<String> {
    let same = |a: &str, b: &str| if is_pad(a) || is_pad(b) { a == b } else { a.parse::<Chord>().ok().is_some_and(|x| b.parse::<Chord>().ok() == Some(x)) };
    let mut taken = Vec::new();
    if let Some(k) = &key {
        let others: Vec<String> = ids(settings).filter(|o| *o != id && midi_section(o) == midi_section(id)).map(str::to_string).collect();
        for other in others {
            let keys = bound(settings, &other);
            let kept: Vec<String> = keys.iter().filter(|x| !same(x, k)).map(|x| x.to_string()).collect();
            if kept.len() != keys.len() {
                settings.keys.insert(other.clone(), kept);
                taken.push(other);
            }
        }
    }
    let mut keys: Vec<String> = if append { bound(settings, id).into_iter().map(str::to_string).collect() } else { Vec::new() };
    if let Some(k) = key && !keys.iter().any(|s| same(s, &k)) { keys.push(k); }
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
            for k in keys.iter().filter(|k| !is_pad(k)) {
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
    fn the_number_pad_follows_reaper_rebinds_and_keeps_its_sections_apart() {
        use PhysicalKeyCode as K;
        let mut s = Settings::default();
        let none = Mods::default();
        let key = |code, m| pad_chord(code, m).unwrap();
        assert_eq!(find_pad(&s, &key(K::Numpad8, none), false).as_deref(), Some("item-nudge-up"));
        assert_eq!(find_pad(&s, &key(K::Numpad8, none), true).as_deref(), Some("notes-up"));
        assert_eq!(find_pad(&s, &key(K::NumpadAdd, none), false).as_deref(), Some("zoom-in"));
        assert_eq!(pad_chord(K::Digit8, none), None);
        let taken = bind_key(&mut s, "item-nudge-left", Some("num8".into()));
        assert_eq!(taken, vec!["item-nudge-up".to_string()], "the MIDI editor keeps its own");
        assert_eq!(find_pad(&s, "num8", true).as_deref(), Some("notes-up"));
        assert_eq!(labels(&s, "item-nudge-left"), vec!["Num 8"]);
        assert_eq!(find_pad(&s, "num5", true).as_deref(), None);
        assert_eq!(find_pad(&s, "mod+num5", false).as_deref(), Some("notes-insert"), "unbound in the arrange, the MIDI editor's runs");
    }

    #[test]
    fn numbered_save_has_its_own_shortcut() {
        let mods = Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), alt: true, shift: true, ..Default::default() };
        let e = press(Key::Command('s'), mods);
        assert_eq!(find(&Settings::default(), &e, &Tx::default(), false).as_deref(), Some("save-new-version"));
    }

    #[test]
    fn presses_make_chords() {
        let shift_r = chord(&press(Key::Text("R".into()), Mods { shift: true, ..Default::default() })).unwrap();
        assert_eq!(shift_r.to_string(), "shift+r");
        assert_eq!(chord(&press(Key::Function(5), Mods::default())).unwrap().to_string(), "f5");
        assert_eq!(chord(&press(Key::Text("-".into()), Mods::default())).unwrap(), "minus".parse::<Chord>().unwrap());
    }
}
