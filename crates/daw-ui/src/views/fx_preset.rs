//! One preset control for the current chain slot. External presets transfer
//! sound settings only. DAW owns routing, bypass, the binary path and isolation.
use super::fx_chrome::{self, At};
use super::fx_kit::action;
use crate::{app::State, kit::{self, Gesture}, presets::Naming, theme::*};
use daw_core::{Builtin, FxSlot, PluginRef, TrackId, preset::{Part, Store}};
use rune_ui::{El, PopupItem, PopupMenu, Tx, el, row, text};

fn store(s: &State) -> Result<&Store, String> {
    s.fx_chrome.store.as_ref().ok_or_else(|| "No presets folder available".into())
}

fn bank(f: &FxSlot) -> Option<String> {
    if let Some(b) = f.builtin { return Some(b.kind().into()); }
    let plugin = f.plugin.as_ref()?;
    // Same-named shell entries can have different IDs. Avoid using paths as bank names.
    let hash = plugin.id.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    Some(format!("{} {hash:016x}", f.format.label()))
}

fn current(s: &State, at: At) -> Result<&FxSlot, String> {
    s.chain(at.owner).get(at.slot).ok_or_else(|| "The plugin has been removed".into())
}

fn save_external(s: &mut State, at: At, name: &str) -> Result<(), String> {
    s.capture_plugins();
    let f = current(s, at)?;
    let folder = bank(f).ok_or("No plugin")?;
    let format = f.format;
    let mut r = f.plugin.clone().ok_or("No plugin")?;
    if let Some(p) = s.engine.as_mut().and_then(|e| e.plugin(r.instance)) {
        if p.crashed() { return Err("Restart this plugin before saving a preset".into()); }
        p.capture(&mut r).map_err(|e| e.to_string())?;
    }
    if r.state.is_empty() && r.params.is_empty() { return Err("This plugin has no saved settings".into()); }
    r.path = None;
    store(s)?.save_plugin(&folder, name, format, &r)?;
    set_name(s, at, name);
    Ok(())
}

fn set_name(s: &mut State, at: At, name: &str) {
    s.change_chain(at.owner, "Preset name", Gesture::Step, |fx| fx[at.slot].preset = name.into());
}

fn load(s: &mut State, at: At, name: Option<&str>) -> Result<(), String> {
    let (owner, slot) = (at.owner, at.slot);
    if let Some(b) = current(s, at)?.builtin {
        if let Some(n) = name { return s.load_preset(owner, slot, Part::Whole, 0, n); }
        let defaults = s.fx_chrome.store.as_ref().and_then(|st| st.default_for(b.kind()));
        let fx = Builtin::new(b.kind()).ok_or("No default settings")?;
        let key = s.slot_key(owner, slot).ok_or("No effect")?;
        s.change_chain(owner, "Reset preset", Gesture::Step, |chain| {
            let f = &mut chain[slot];
            f.builtin = Some(defaults.as_ref().map_or(fx, |d| d.fx));
            f.modulation = defaults.map(|d| d.modulation).unwrap_or_default();
            f.preset.clear();
        });
        s.fx_chrome.loaded.retain(|(k, _, _), _| *k != key);
        return Ok(());
    }
    s.capture_plugins();
    let f = current(s, at)?;
    let r = f.plugin.as_ref().ok_or("No plugin")?;
    #[cfg(windows)]
    let old = r.instance;
    // The engine keys running plugins by instance. A fresh one restores the
    // opaque data, including state that has no matching exposed parameter.
    let mut next = PluginRef::new(&r.id, &r.vendor, r.path.clone());
    next.instrument = r.instrument;
    next.sandboxed = r.sandboxed;
    if let Some(n) = name {
        let (format, saved) = store(s)?.load_plugin(&bank(f).ok_or("No plugin")?, n)?;
        if format != f.format || saved.id != r.id { return Err("This preset belongs to another plugin".into()); }
        next.params = saved.params;
        next.state = saved.state;
    }
    s.change_chain(owner, "Load preset", Gesture::Step, |fx| {
        fx[slot].plugin = Some(next);
        fx[slot].preset = name.unwrap_or_default().into();
    });
    #[cfg(windows)]
    if let Some(next) = current(s, at)?.plugin.as_ref().map(|r| r.instance) {
        crate::popout::follow_preset(s, old, next);
    }
    Ok(())
}

fn shown<'a>(s: &'a State, f: &'a FxSlot, at: At) -> &'a str {
    s.preset_shown(at.owner, at.slot, Part::Whole, 0).map_or(&f.preset, |(l, _)| l.name.as_str())
}

fn menu(s: &State, at: At, manage: bool) -> PopupMenu {
    let mut m = PopupMenu::new();
    let Ok(f) = current(s, at) else { return m };
    let Some(folder) = bank(f) else { return m };
    if manage && f.builtin.is_some() {
        m = fx_chrome::manage(s, at, m);
    } else {
        let names = s.preset_entries(&folder);
        let selected = shown(s, f, at);
        if manage {
            m = m.item(PopupItem::new("save", "Save as…").enabled(store(s).is_ok()));
            if names.iter().any(|n| n == selected) {
                m = m.item(PopupItem::new("rename", format!("Rename “{selected}”…")))
                     .item(PopupItem::new("delete", format!("Delete “{selected}”")));
            }
        } else {
            if names.is_empty() { m = m.item(PopupItem::new("-none", "None saved yet").enabled(false)); }
            for name in names {
                m = m.item(PopupItem::new(format!("u|{name}"), name.as_str()).checked(selected == name));
            }
        }
    }
    m.separator().item(PopupItem::new("reset", "Reset to default"))
}

fn pick(s: &mut State, at: At, id: &str, tx: &mut Tx) -> Result<(), String> {
    if id == "reset" { return load(s, at, None); }
    if let Some(n) = id.strip_prefix("u|") { return load(s, at, Some(n)); }
    let f = current(s, at)?;
    if f.builtin.is_some() {
        fx_chrome::pick(s, at, id, tx);
    } else if id == "delete" {
        store(s)?.delete(&bank(f).ok_or("No plugin")?, &f.preset)?;
        set_name(s, at, "");
    } else if matches!(id, "save" | "rename") {
        let rename = (id == "rename").then(|| f.preset.clone());
        s.start_naming(Naming { owner: at.owner, slot: at.slot, part: Part::Whole, index: 0, rename });
        tx.focus("fx-preset-name", true);
    }
    Ok(())
}

fn finish(s: &mut State, at: At) {
    if s.fx_chrome.naming.as_ref().is_none_or(|n| n.part != Part::Whole)
        || s.slot_key(at.owner, at.slot) != s.fx_chrome.naming_key { return; }
    if let Some(n) = &mut s.fx_chrome.naming { n.slot = at.slot; }
    if current(s, at).is_ok_and(|f| f.builtin.is_some()) { return s.finish_naming(); }
    let Some(n) = s.fx_chrome.naming.take() else { return };
    let name = s.fx_chrome.name.text.trim().to_string();
    if name.is_empty() { return; }
    let result = if let Some(from) = n.rename {
        current(s, at).and_then(|f| store(s)?.rename(&bank(f).ok_or("No plugin")?, &from, &name)).map(|_| set_name(s, at, &name))
    } else {
        save_external(s, at, &name)
    };
    if let Err(e) = result { s.notice = Some(e); }
}

pub(crate) fn button(s: &State, owner: Option<TrackId>, slot: usize) -> El {
    let at = At { owner, slot, part: Part::Whole, index: 0 };
    let Ok(f) = current(s, at) else { return el() };
    if f.builtin.is_none() && f.plugin.is_none() { return el(); }
    let bar = row().h(28.).w(200.).min_w(100.).center_y().gap(3.);
    let key = (owner, f.id);
    if s.fx_chrome.naming_key == Some(key) && s.fx_chrome.naming.as_ref().is_some_and(|n| n.part == Part::Whole) {
        let field = kit::field::inline("fx-preset-name", &s.fx_chrome.name, |s: &mut State| &mut s.fx_chrome.name);
        return bar.child(kit::field::rename(field.h(28.).min_w(0.).grow(1.), move |s| finish(s, at), |s: &mut State| s.fx_chrome.naming = None))
            .child(action("fx-preset-name-ok", "Save", "Save preset", 44.).h(28.).on_press(move |s: &mut State| finish(s, at)));
    }
    let open = move |anchor: &'static str, face: El, manage| face.key(anchor).on_press(move |s: &mut State, tx: &mut Tx| {
        tx.popup_menu(menu(s, at, manage), anchor, move |s: &mut State, id, tx| {
            let Some(slot) = s.chain(owner).iter().position(|f| f.id == key.1) else { return };
            if let Some(id) = id && let Err(e) = pick(s, At { slot, ..at }, id, tx) { s.notice = Some(e); }
        });
    });
    let step = move |key: &str, label: &str, help: &str, by: isize| action(key, label, help, 20.).h(28.).on_press(move |s: &mut State| {
        let Ok(f) = current(s, at) else { return };
        let Some(folder) = bank(f) else { return };
        let names = s.preset_entries(&folder);
        if names.is_empty() { s.notice = Some("Use + to save your first preset".into()); return; }
        let index = names.iter().position(|n| n == shown(s, f, at)).map_or(if by > 0 { -1 } else { 0 }, |i| i as isize);
        let next = (index + by).rem_euclid(names.len() as isize) as usize;
        if let Err(e) = load(s, at, Some(&names[next])) { s.notice = Some(e); }
    });
    let name = shown(s, f, at);
    let changed = s.preset_shown(owner, slot, Part::Whole, 0).is_some_and(|(_, changed)| changed);
    let face = row().grow(1.).min_w(0.).h(28.).px(7.).gap(3.).center_y().radius(6.).label("Presets").role("button").focusable(true)
        .help(if name.is_empty() { "Load preset" } else { name }.to_string()).fill(fg(0.04)).border(1., fg(0.08)).hover_fill(fg(0.09))
        .child(text(if name.is_empty() { "Presets" } else { name }.to_string()).font(SMALL).color(if changed { FAINT() } else { TEXT() }).grow(1.).truncate().min_w(0.))
        .child(kit::icon::CHEVRON_DOWN.el(10., DIM()));
    bar.child(step("fx-preset-prev", "‹", "Previous preset", -1))
       .child(open("fx-preset", face, false))
       .child(step("fx-preset-next", "›", "Next preset", 1))
       .child(open("fx-preset-manage", action("fx-preset-manage", "+", "Save, manage or reset presets", 28.).h(28.), true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{Blob, PluginFormat};

    const MASTER: At = At { owner: None, slot: 0, part: Part::Whole, index: 0 };

    #[test]
    fn plugin_preset_restores_sound_and_preserves_slot_routing_and_binary() {
        let mut s = State::new();
        let dir = daw_core::scratch::path("external-preset-sound");
        s.fx_chrome.store = Some(Store::new(&dir));
        let mut r = PluginRef::new("shell:123", "maker", Some("first.vst3".into()));
        r.state.insert("component".into(), Blob::from_bytes(&[2, 4, 8]));
        r.params.0.push(("Cutoff".into(), 0.3));
        s.project.master.fx.push(FxSlot::plugin("Filter", PluginFormat::Vst3, r));
        save_external(&mut s, MASTER, "Warm").unwrap();
        let f = &mut s.project.master.fx[0];
        f.bypass = true;
        f.wet = 0.4;
        let r = f.plugin.as_mut().unwrap();
        r.path = Some("second.vst3".into());
        r.sandboxed = true;
        let old = r.instance;
        load(&mut s, MASTER, None).unwrap();
        assert!(current(&s, MASTER).unwrap().plugin.as_ref().unwrap().state.is_empty());
        load(&mut s, MASTER, Some("Warm")).unwrap();
        let f = current(&s, MASTER).unwrap();
        let r = f.plugin.as_ref().unwrap();
        assert_ne!(old, r.instance);
        assert!(f.bypass && r.sandboxed);
        assert_eq!(f.wet, 0.4);
        assert_eq!(r.path, Some("second.vst3".into()));
        assert_eq!(r.params.get("Cutoff"), Some(0.3));
        assert_eq!(r.state["component"].as_bytes(), &[2, 4, 8]);
        let wrong = PluginRef::new("shell:987", "maker", None);
        store(&s).unwrap().save_plugin(&bank(f).unwrap(), "Other", f.format, &wrong).unwrap();
        assert!(load(&mut s, MASTER, Some("Other")).is_err());
        assert_eq!(current(&s, MASTER).unwrap().preset, "Warm");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reset_preserves_bypass_and_returns_to_custom_builtin_default() {
        let mut s = State::new();
        let dir = daw_core::scratch::path("reset-preset-default");
        s.fx_chrome.store = Some(Store::new(&dir));
        let mut f = FxSlot::builtin(Builtin::new("EQ").unwrap());
        let Some(Builtin::Eq(eq)) = f.builtin.as_mut() else { panic!() };
        eq.bands[0].used = true;
        eq.bands[0].gain_db = 4.;
        let saved = f.builtin;
        s.project.master.fx.push(f);
        s.set_default_preset(None, 0, false).unwrap();
        s.project.master.fx[0].builtin = Builtin::new("EQ");
        s.project.master.fx[0].bypass = true;
        load(&mut s, MASTER, None).unwrap();
        assert_eq!(current(&s, MASTER).unwrap().builtin, saved);
        assert!(current(&s, MASTER).unwrap().bypass);
        let _ = std::fs::remove_dir_all(dir);
    }
}
