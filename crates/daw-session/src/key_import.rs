//! Only explicit keyboard assignments in the Main section. Never
//! execute scripts or guess an action from its translated description.
pub fn read_profile(text: &str) -> Vec<(&'static str, String)> {
    let mut keys = std::collections::BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("KEY") { continue }
        let (Some(flags), Some(code), Some(action), Some("0")) = (fields.next(), fields.next(), fields.next(), fields.next()) else { continue };
        let (Ok(flags), Ok(code)) = (flags.parse::<u16>(), code.parse::<u16>()) else { continue };
        let Some(key) = chord(flags, code) else { continue };
        let command = match action {
            "1068" => "loop", "1155" => "ripple-cycle", "40001" => "add-track",
            "40009" => "item-properties", "40016" => "preferences", "40022" => "save-as",
            "40023" => "new", "40025" => "open", "40026" => "save",
            "40029" => "undo", "40030" => "redo", "40032" => "item-group",
            "40033" => "item-ungroup", "40042" => "go-start", "40043" => "go-end",
            "40044" => "play-stop", "1013" => "record", "40058" => "item-paste",
            "40057" => "item-copy", "40155" => "zoom-peaks-in",
            "40175" => "item-mute", "40279" => "toggle-dock", "40295" => "zoom-fit",
            "40605" => "actions", "40638" => "item-take-fx", "40687" => "item-lock",
            "40759" => "split",
            "40111" => "zoom-taller", "40112" => "zoom-shorter",
            "40157" => "add-marker", "40174" => "add-region",
            "40222" => "loop-set-start", "40223" => "loop-set-end",
            "40161" => "goto-marker-1", "40162" => "goto-marker-2",
            "40163" => "goto-marker-3", "40164" => "goto-marker-4",
            "40165" => "goto-marker-5", "40166" => "goto-marker-6",
            "40167" => "goto-marker-7", "40168" => "goto-marker-8",
            _ => { keys.remove(&key); continue }
        };
        keys.insert(key, command);
    }
    keys.into_iter().map(|(key, command)| (command, key)).collect()
}

fn chord(flags: u16, code: u16) -> Option<String> {
    if flags & !29 != 0 || flags & 1 == 0 { return None }
    let mut key = String::new();
    for (bit, name) in [(8,"mod+"),(16,"alt+"),(4,"shift+")] {
        if flags & bit != 0 { key.push_str(name); }
    }
    let name = match code {
        48..=57 | 65..=90 => char::from_u32(code.into())?.to_ascii_lowercase().to_string(),
        96..=105 if flags & 4 == 0 => format!("num{}", code - 96),
        107 if flags & 4 == 0 => "num+".into(),
        109 if flags & 4 == 0 => "num-".into(),
        189 => "minus".into(),
        112..=123 => format!("f{}", code - 111),
        8 => "backspace".into(), 9 => "tab".into(), 13 => "enter".into(), 32 => "space".into(),
        32801 => "pageup".into(), 32802 => "pagedown".into(), 32803 => "end".into(), 32804 => "home".into(),
        32805 => "left".into(), 32806 => "up".into(), 32807 => "right".into(), 32808 => "down".into(),
        32813 => "insert".into(), 32814 => "delete".into(), 188 => "comma".into(),
        _ => return None,
    };
    key.push_str(&name);
    Some(key)
}

#[test]
fn imports_main_pad_shortcuts_and_respects_unassignments() {
    let keys = read_profile("KEY 1 100 40175 0\nKEY 1 100 40029 32060\nKEY 9 107 40295 0\nKEY 5 100 40605 0\nKEY 1 70 40687 0\nKEY 1 70 0 0");
    assert_eq!(keys, [("zoom-fit", "mod+num+".to_string()), ("item-mute", "num4".to_string())]);
}
