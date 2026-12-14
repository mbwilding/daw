//! The action list: every command by name, searched as you type, run with Enter or a click, and
//! each one's keys changed by clicking them and pressing new ones, or a mouse button or MIDI
//! control learned for it. Custom actions run several actions as one, and can undo as one.

use crate::app::State;
use daw_core::Settings;
use crate::kit;
use crate::theme::*;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, col, row, text};

#[derive(Default)]
pub struct Actions {
    pub query: TextEdit,
    pub settings: bool,
    pub fields: Vec<(String, TextEdit)>,
    pub at: usize,
    /// The action waiting for a key press to bind.
    pub capturing: Option<String>,
    /// The action waiting for a mouse button or MIDI control to bind.
    pub learning: Option<String>,
}

/// A custom action being made or changed.
#[derive(Default)]
pub struct Custom {
    /// The name it had, when changing one.
    pub was: Option<String>,
    pub name: TextEdit,
    pub steps: Vec<String>,
    pub one_undo: bool,
    pub query: TextEdit,
}

/// The mouse buttons and MIDI controls bound to action `id`.
pub fn triggers_of(s: &State, id: &str) -> Vec<String> {
    s.settings.triggers.iter().filter(|(_, v)| *v == id).map(|(k, _)| k.clone()).collect()
}

/// A trigger as people say it: "Shift+Middle mouse", "MIDI note 36 (ch 10)".
pub fn trigger_label(t: &str) -> String {
    if let Some(rest) = t.strip_prefix("midi:") {
        let parts: Vec<&str> = rest.split(':').collect();
        if let [kind, ch, n] = parts[..] {
            let ch = ch.parse::<u8>().map_or(0, |c| c + 1);
            return format!("MIDI {} {n} (ch {ch})", if kind == "note" { "note" } else { "CC" });
        }
        return t.to_string();
    }
    let Some((mods, button)) = t.split_once(':') else { return t.to_string() };
    let mut out: Vec<String> = mods
        .split('+')
        .filter(|m| *m != "mouse")
        .map(|m| match m {
            "mod" if cfg!(target_os = "macos") => "⌘".to_string(),
            "mod" => "Ctrl".to_string(),
            "alt" if cfg!(target_os = "macos") => "⌥".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            m => m.to_string(),
        })
        .collect();
    let mut b = button.to_string();
    if let Some(c) = b.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out.push(format!("{b} mouse"));
    out.join("+")
}

/// Whether `t` names a trigger: a mouse button with keys held, or a MIDI note or controller.
pub fn valid_trigger(t: &str) -> bool {
    if let Some(rest) = t.strip_prefix("midi:") {
        let p: Vec<&str> = rest.split(':').collect();
        return matches!(p[..], [k, ch, n] if (k == "note" || k == "cc") && ch.parse::<u8>().is_ok_and(|c| c < 16) && n.parse::<u8>().is_ok_and(|n| n < 128));
    }
    let Some((mods, button)) = t.split_once(':') else { return false };
    let mods: Vec<&str> = mods.split('+').collect();
    mods.last() == Some(&"mouse") && mods[..mods.len() - 1].iter().all(|m| matches!(*m, "mod" | "alt" | "shift")) && matches!(button, "middle" | "back" | "forward")
}

pub struct Entry {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// Every action, with its menu path for a name, the ones matching `query` first word by word.
pub fn entries(s: &State, query: &str) -> Vec<Entry> {
    let mut seen = std::collections::HashSet::new();
    let menus = crate::views::menus::all(s).into_iter().map(|(path, i)| Entry { id: i.id().to_string(), name: format!("{path} > {}", i.title()), enabled: i.is_enabled() });
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    menus
        .filter(|e| seen.insert(e.id.clone()))
        .filter(|e| {
            if words.is_empty() { return true; }
            let bound = crate::keys::labels(&s.settings, &e.id).into_iter().chain(triggers_of(s, &e.id).into_iter().map(|t| trigger_label(&t)));
            let hay = format!("{} {} {}", e.id.to_lowercase(), e.name.to_lowercase(), bound.collect::<Vec<_>>().join(" ").to_lowercase());
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

impl State {
    /// The steps of the macro called `name`.
    pub fn macro_of(&self, name: &str) -> Vec<String> {
        self.settings.macros.iter().find(|m| m.name == name).map(|m| m.steps.clone()).unwrap_or_default()
    }

    /// Note an action run while a custom action records.
    pub fn record_step(&mut self, id: &str) {
        if self.macro_depth > 0 || id.starts_with("macro-") || id == "custom-new" {
            return;
        }
        if let Some(steps) = self.macro_steps.as_mut() {
            steps.push(id.to_string());
        }
    }

    /// Whether custom action `name` undoes as one step.
    pub fn macro_one_undo(&self, name: &str) -> bool {
        self.settings.macros.iter().find(|m| m.name == name).is_some_and(|m| m.one_undo)
    }

    /// Open the editor for a new custom action, or for the one called `name`.
    pub fn edit_custom(&mut self, name: Option<&str>) {
        self.actions = None;
        let found = name.and_then(|n| self.settings.macros.iter().find(|m| m.name == n)).cloned();
        let fresh = (1..).map(|k| format!("Custom action {k}")).find(|n| !self.settings.macros.iter().any(|m| &m.name == n)).unwrap_or_default();
        self.custom = Some(match found {
            Some(m) => Custom { was: Some(m.name.clone()), name: TextEdit::new(&m.name), steps: m.steps, one_undo: m.one_undo, query: TextEdit::default() },
            None => Custom { was: None, name: TextEdit::new(&fresh), steps: Vec::new(), one_undo: true, query: TextEdit::default() },
        });
    }

    /// Keep custom action `name` running `steps`, in place of the one called `was` if given,
    /// carrying its keys and triggers to the new name.
    pub fn save_custom(&mut self, was: Option<&str>, name: &str, steps: Vec<String>, one_undo: bool) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.contains(':') {
            return Err("give it a name without a colon".into());
        }
        if steps.is_empty() {
            return Err("add at least one action".into());
        }
        if was != Some(name) && self.settings.macros.iter().any(|m| m.name == name) {
            return Err(format!("there's already a custom action called {name}"));
        }
        for step in &steps {
            if crate::views::menus::Cmd::parse(step).is_none() {
                return Err(format!("{step} isn't an action"));
            }
        }
        let m = daw_core::settings::Macro { name: name.to_string(), steps, one_undo };
        match was.and_then(|w| self.settings.macros.iter().position(|x| x.name == w)) {
            Some(k) => {
                let old = std::mem::replace(&mut self.settings.macros[k], m);
                if old.name != name {
                    let (from, to) = (format!("macro:{}", old.name), format!("macro:{name}"));
                    if let Some(keys) = self.settings.keys.remove(&from) {
                        self.settings.keys.insert(to.clone(), keys);
                    }
                    for v in self.settings.triggers.values_mut().filter(|v| **v == from) {
                        *v = to.clone();
                    }
                }
            }
            None => self.settings.macros.push(m),
        }
        self.save_settings();
        Ok(())
    }

    /// Run the actions bound to a mouse button, or learn it for the action waiting for one.
    pub fn mouse_trigger(&mut self, button: rune_ui::PointerButton, mods: rune_ui::Mods, tx: &mut Tx) -> bool {
        let name = match button {
            rune_ui::PointerButton::Middle => "middle",
            rune_ui::PointerButton::Back => "back",
            rune_ui::PointerButton::Forward => "forward",
            _ => return false,
        };
        let mut parts = Vec::new();
        if mods.cmd {
            parts.push("mod");
        }
        if mods.alt {
            parts.push("alt");
        }
        if mods.shift {
            parts.push("shift");
        }
        parts.push("mouse");
        self.trigger(format!("{}:{name}", parts.join("+")), tx)
    }

    /// Run what's bound to each MIDI note or controller pressed since the last frame.
    pub fn midi_triggers(&mut self, tx: &mut Tx) {
        let pressed = self.engine.as_ref().map(|e| e.take_controls()).unwrap_or_default();
        for [status, a, _] in pressed {
            let kind = if status & 0xF0 == 0x90 { "note" } else { "cc" };
            self.trigger(format!("midi:{kind}:{}:{a}", status & 0x0F), tx);
        }
    }

    /// Learn `trigger` for the action waiting for one, or run the action bound to it.
    fn trigger(&mut self, trigger: String, tx: &mut Tx) -> bool {
        if let Some(id) = self.actions.as_mut().and_then(|a| a.learning.take()) {
            self.settings.triggers.insert(trigger.clone(), id);
            self.save_settings();
            self.notice = Some(format!("{} runs it now", trigger_label(&trigger)));
            return true;
        }
        if self.actions.is_some() || self.custom.is_some() {
            return false;
        }
        let Some(id) = self.settings.triggers.get(&trigger).cloned() else { return false };
        crate::views::menus::pick(self, &id, tx);
        true
    }

    /// Start recording the actions run into a macro, or stop and keep them.
    pub fn toggle_macro_recording(&mut self) {
        let Some(steps) = self.macro_steps.take() else {
            self.macro_steps = Some(Vec::new());
            self.notice = Some("Recording a custom action: the actions you run from menus, keys and the action list go into it".into());
            return;
        };
        if steps.is_empty() {
            self.notice = Some("Nothing was recorded".into());
            return;
        }
        let name = (1..).map(|k| format!("Custom action {k}")).find(|n| !self.settings.macros.iter().any(|m| &m.name == n)).unwrap_or_default();
        self.notice = Some(format!("Kept {name} with {} {}; rename or change it in Actions > Change custom action", steps.len(), if steps.len() == 1 { "step" } else { "steps" }));
        self.settings.macros.push(daw_core::settings::Macro { name, steps, one_undo: true });
        self.save_settings();
    }

    pub fn open_actions(&mut self, tx: &mut Tx) {
        self.actions = Some(Actions::default());
        tx.focus("actions-search", false);
    }

    pub fn run_action(&mut self, id: &str, tx: &mut Tx) {
        self.actions = None;
        crate::views::menus::pick(self, id, tx);
    }

    /// Bind the press to the action waiting for one. Escape gives up, Backspace or Delete
    /// clears its keys.
    pub fn capture_key(&mut self, e: &KeyEvent, pad: Option<String>) -> bool {
        if let Some(id) = self.actions.as_ref().and_then(|a| a.learning.clone()) {
            match e.key {
                Key::Escape => {}
                Key::Backspace | Key::Delete => {
                    self.settings.triggers.retain(|_, v| *v != id);
                    self.save_settings();
                    self.notice = Some("Mouse and MIDI triggers cleared".into());
                }
                _ => return true,
            }
            if let Some(a) = self.actions.as_mut() {
                a.learning = None;
            }
            return true;
        }
        let Some(id) = self.actions.as_mut().and_then(|a| a.capturing.take()) else { return false };
        let chord = match e.key {
            Key::Escape => return true,
            _ if pad.is_some() => None,
            Key::Backspace | Key::Delete if !e.mods.cmd && !e.mods.alt => None,
            _ => match crate::keys::chord(e) {
                Some(c) => Some(c),
                None => {
                    if let Some(a) = self.actions.as_mut() {
                        a.capturing = Some(id);
                    }
                    return true;
                }
            },
        };
        let key = pad.clone().or_else(|| chord.map(|c| c.to_string()));
        let shown = crate::keys::labels(&Settings { keys: [(id.clone(), key.iter().cloned().collect())].into(), ..Default::default() }, &id).pop();
        let taken = crate::keys::bind_key(&mut self.settings, &id, key);
        self.save_settings();
        let names: Vec<String> = entries(self, "").into_iter().filter(|e| taken.contains(&e.id)).map(|e| e.name).collect();
        self.notice = match (shown, names.is_empty()) {
            (Some(k), false) => Some(format!("{k} moved from {}", names.join(", "))),
            (None, _) => Some("Keys cleared".into()),
            _ => None,
        };
        true
    }

    /// Escape closes the custom action editor.
    pub fn custom_key(&mut self, e: &KeyEvent) -> bool {
        if self.custom.is_none() || e.key != Key::Escape {
            return false;
        }
        self.custom = None;
        true
    }

    /// Keep the custom action being edited, and close the editor.
    fn save_editing(&mut self) {
        let Some(c) = self.custom.take() else { return };
        match self.save_custom(c.was.as_deref(), &c.name.text, c.steps.clone(), c.one_undo) {
            Ok(()) => self.notice = Some(format!("Kept {}", c.name.text.trim())),
            Err(e) => {
                self.notice = Some(format!("Can't keep it: {e}"));
                self.custom = Some(c);
            }
        }
    }

    fn custom_mut(&mut self, f: impl FnOnce(&mut Custom)) {
        if let Some(c) = self.custom.as_mut() {
            f(c);
        }
    }

    /// Up, Down and Enter in the list. Returns whether the key was the list's.
    pub fn actions_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(a) = &self.actions else { return false };
        if a.settings && e.key != Key::Escape { return false; }
        let shown = entries(self, &a.query.text).len();
        match e.key {
            Key::Escape => self.actions = None,
            Key::Down => {
                if let Some(a) = self.actions.as_mut() {
                    a.at = (a.at + 1).min(shown.saturating_sub(1));
                    tx.scroll_to("actions-list", 0.0, a.at.saturating_sub(5) as f32 * 36.0);
                }
            }
            Key::Up => {
                if let Some(a) = self.actions.as_mut() {
                    a.at = a.at.saturating_sub(1);
                    tx.scroll_to("actions-list", 0.0, a.at.saturating_sub(5) as f32 * 36.0);
                }
            }
            Key::Enter => {
                let at = a.at;
                if let Some(entry) = entries(self, &a.query.text).into_iter().nth(at).filter(|e| e.enabled) {
                    self.run_action(&entry.id, tx);
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn view(s: &State, a: &Actions) -> El {
    let list = if a.settings { Vec::new() } else { entries(s, &a.query.text) };
    let at = a.at.min(list.len().saturating_sub(1));
    let len = list.len();
    let list = std::rc::Rc::new(list);
    let keys = list.clone();
    let rows = col().key("action-rows").w_full().gap(2.0).growth(rune_ui::GrowthSpec::default()).virtual_rows(len, 34.0,
        move |_: &State, i| format!("action-{}", keys[i].id).into(),
        move |s: &State, k| {
            let Some(a) = &s.actions else { return rune_ui::el() };
            let e = &list[k];
            let id = e.id.clone();
            let capturing = a.capturing.as_deref() == Some(e.id.as_str());
            let labels = crate::keys::labels(&s.settings, &e.id);
            let keys_text = if capturing { "Press keys…".to_string() } else if labels.is_empty() { "Add keys".to_string() } else { labels.join("  ") };
            let bind_id = e.id.clone();
            let keys = row()
                .key(format!("action-keys-{}", e.id))
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(if capturing { CYAN().alpha(0.16) } else { fg(0.04) })
                .border(1.0, if capturing { CYAN().alpha(0.7) } else { fg(0.08) })
                .hover_fill(fg(0.1))
                .role("button")
                .label(format!("Keys for {}: {keys_text}. Click and press new keys", e.name))
                .child(text(keys_text).font(MONO).color(if labels.is_empty() && !capturing { GHOST() } else { TEXT_2() }))
                .on_press(move |s: &mut State| {
                    if let Some(a) = s.actions.as_mut() {
                        a.capturing = Some(bind_id.clone());
                    }
                });
            let learning = a.learning.as_deref() == Some(e.id.as_str());
            let bound: Vec<String> = triggers_of(s, &e.id).into_iter().map(|t| trigger_label(&t)).collect();
            let learn_text = if learning { "Press a button or control…".to_string() } else if bound.is_empty() { "Mouse/MIDI".to_string() } else { bound.join("  ") };
            let learn_id = e.id.clone();
            let learn = row()
                .key(format!("action-learn-{}", e.id))
                .h(24.0)
                .px(8.0)
                .center_y()
                .max_w(200.0)
                .radius(6.0)
                .fill(if learning { VIOLET().alpha(0.16) } else { fg(0.04) })
                .border(1.0, if learning { VIOLET().alpha(0.7) } else { fg(0.08) })
                .hover_fill(fg(0.1))
                .role("button")
                .label(format!("Mouse and MIDI for {}: {learn_text}. Click, then press a mouse button or MIDI control", e.name))
                .child(text(learn_text).font(SMALL).color(if bound.is_empty() && !learning { GHOST() } else { TEXT_2() }).truncate())
                .on_press(move |s: &mut State| {
                    if let Some(a) = s.actions.as_mut() {
                        a.capturing = None;
                        a.learning = Some(learn_id.clone());
                    }
                });
            let enabled = e.enabled;
            row()
                .key(format!("action-{}", e.id))
                .w_full()
                .h(34.0)
                .px(10.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(if k == at { CYAN().alpha(0.1) } else { fg(0.0) })
                .hover_fill(fg(0.06))
                .role("button")
                .label(e.name.clone())
                .child(text(e.name.clone()).font(BODY).color(if enabled { TEXT() } else { GHOST() }).truncate().grow(1.0).min_w(0.0))
                .child(learn)
                .child(keys)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if enabled {
                        s.run_action(&id, tx);
                    }
                })
        },
    );
    let rows = if a.settings { super::prefs::inline_results(s, a) } else { rows };
    let empty = (!a.settings && len == 0).then(|| text("No action matches").font(SMALL).color(DIM()).py(10.0));
    let card = kit::dialog::<State>("actions", if a.settings { "Search settings" } else { "Actions and keys" }, 760.0, 16.0)
        .max_h(580.0)
        .gap(10.0)
        .child(row().gap(8.).center_y().children([(false, "Actions"), (true, "Settings")].map(|(settings, title)| {
            kit::text_button(if settings { "actions-settings" } else { "actions-commands" }, title, (settings == a.settings).then(CYAN))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(a) = &mut s.actions {
                        a.settings = settings;
                        a.at = 0;
                        a.capturing = None;
                        a.learning = None;
                    }
                    tx.scroll_to("actions-list", 0., 0.);
                    tx.focus("actions-search", false);
                })
        })))
        .child(kit::field::search_with("actions-search", &a.query, if a.settings { "Search settings" } else { "Search actions" }, |s: &mut State| &mut s.actions.get_or_insert_with(Default::default).query, |input| input
            .on_input_change(|s: &mut State, tx: &mut Tx| {
                if let Some(a) = &mut s.actions { a.at = 0; }
                tx.scroll_to("actions-list", 0.0, 0.0);
            })))
        .child(crate::kit::scroll_bar(col().key("actions-list").w_full().h(420.0).shrink().min_h(0.0).scroll(rune_ui::ScrollSpec::default()).child(rows).children(empty)))
        .child(if a.settings {
            text("Changes apply immediately. Preferences apply across projects.").font(SMALL).color(DIM())
        } else {
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text("Enter runs the highlighted action. Click its keys or Mouse/MIDI to bind new ones; Backspace clears them.").font(SMALL).color(DIM()).grow(1.0).wrap())
                .child(kit::text_button("actions-custom", "New custom action", Some(CYAN())).on_press(|s: &mut State| s.edit_custom(None)))
                .child(kit::text_button("actions-reset", "Reset all keys", None).on_press(|s: &mut State| {
                    crate::keys::reset(&mut s.settings);
                    s.save_settings();
                    s.notice = Some("Every action has its default keys again".into());
                }))
        });
    kit::scrim("actions-scrim", card, |s: &mut State| s.actions = None)
}

/// The custom action editor: its name, the actions it runs in order, whether it undoes as one
/// step, and every action to add to it.
pub fn custom_view(s: &State, c: &Custom) -> El {
    let names: std::collections::HashMap<String, String> = entries(s, "").into_iter().map(|e| (e.id, e.name)).collect();
    let last = c.steps.len().saturating_sub(1);
    let steps = c.steps.iter().enumerate().map(|(k, id)| {
        let name = names.get(id).cloned().unwrap_or_else(|| id.clone());
        let small = |key: String, label: &str, on: bool| {
            row().key(key).w(26.0).h(22.0).center().radius(5.0).hover_fill(fg(0.1)).role("button").label(label.to_string()).child(text(match label {
                "Move up" => "↑",
                "Move down" => "↓",
                _ => "×",
            }).font(SMALL).color(if on { TEXT_2() } else { GHOST() }))
        };
        row()
            .key(format!("custom-step-{k}"))
            .w_full()
            .h(30.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .fill(fg(0.04))
            .child(text(format!("{}", k + 1)).font(MONO).color(DIM()).w(18.0))
            .child(text(name).font(SMALL).color(TEXT()).truncate().grow(1.0).min_w(0.0))
            .child(small(format!("custom-up-{k}"), "Move up", k > 0).on_press(move |s: &mut State| s.custom_mut(|c| if k > 0 { c.steps.swap(k, k - 1) })))
            .child(small(format!("custom-down-{k}"), "Move down", k < last).on_press(move |s: &mut State| s.custom_mut(|c| if k + 1 < c.steps.len() { c.steps.swap(k, k + 1) })))
            .child(small(format!("custom-remove-{k}"), "Remove", true).on_press(move |s: &mut State| s.custom_mut(|c| {
                c.steps.remove(k);
            })))
    });
    let none = c.steps.is_empty().then(|| text("Click actions on the right to add them, in the order they run.").font(SMALL).color(DIM()).wrap().py(8.0));
    let own = c.was.as_ref().map(|w| format!("macro:{w}"));
    let choices: Vec<_> = entries(s, &c.query.text).into_iter().filter(|e| Some(&e.id) != own.as_ref() && !e.id.starts_with("macro-") && e.id != "custom-new").collect();
    let choices = std::rc::Rc::new(choices);
    let keys = choices.clone();
    let pick = col().key("custom-rows").w_full().gap(1.0).growth(rune_ui::GrowthSpec::default()).virtual_rows(choices.len(), 28.0,
        move |_: &State, i| format!("custom-add-{}", keys[i].id).into(),
        move |_: &State, i| {
            let e = &choices[i];
            let id = e.id.clone();
            row()
                .key(format!("custom-add-{}", e.id))
                .w_full()
                .h(28.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .hover_fill(fg(0.06))
                .role("button")
                .label(format!("Add {}", e.name))
                .child(text(e.name.clone()).font(SMALL).color(TEXT_2()).truncate().grow(1.0).min_w(0.0))
                .on_press(move |s: &mut State| s.custom_mut(|c| c.steps.push(id.clone())))
        },
    );
    let left = col()
        .w(330.0)
        .gap(10.0)
        .child(kit::label("Name"))
        .child(row().w_full().child(kit::field::plain("custom-name", &c.name, "Name", |s: &mut State| &mut s.custom.get_or_insert_with(Default::default).name)))
        .child(kit::field::check("custom-one-undo", "Undo everything it changes as one step", c.one_undo).on_press(|s: &mut State| s.custom_mut(|c| c.one_undo = !c.one_undo)))
        .child(kit::label("Runs, in order"))
        .child(crate::kit::scroll_bar(col().key("custom-steps").w_full().max_h(320.0).gap(3.0).scroll(rune_ui::ScrollSpec::default()).children(steps).children(none)));
    let right = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(kit::field::search_with("custom-search", &c.query, "Search actions to add", |s: &mut State| &mut s.custom.get_or_insert_with(Default::default).query, |input| input
            .on_input_change(|_: &mut State, tx: &mut Tx| tx.scroll_to("custom-pick", 0.0, 0.0))))
        .child(crate::kit::scroll_bar(col().key("custom-pick").w_full().h(380.0).scroll(rune_ui::ScrollSpec::default()).child(pick)));
    let remove = c.was.clone().map(|was| {
        kit::text_button("custom-delete", "Remove", Some(REC())).on_press(move |s: &mut State| {
            s.custom = None;
            crate::views::menus::run(s, crate::views::menus::Cmd::MacroRemove(was.clone()));
        })
    });
    let close = |s: &mut State| s.custom = None;
    let buttons = kit::dialog_actions(remove.into_iter().chain([kit::cancel("custom-cancel", close), kit::text_button("custom-save", "Keep", Some(CYAN())).on_press(|s: &mut State| s.save_editing())]));
    let card = kit::dialog::<State>("custom-action", "Custom action", 780.0, 18.0)
        .gap(14.0)
        .child(text(if c.was.is_some() { "Change custom action" } else { "New custom action" }).font(TITLE).color(TEXT()))
        .child(row().w_full().gap(18.0).child(left).child(right))
        .child(buttons);
    kit::scrim("custom-scrim", card, close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    #[test]
    fn a_custom_action_runs_its_steps_and_undoes_as_one() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let tracks = s.project.tracks.len();
        s.save_custom(None, "Two tracks", vec!["add-track".into(), "add-track".into(), "mute".into()], true).unwrap();
        run(&mut s, Cmd::Macro("Two tracks".into()));
        assert_eq!(s.project.tracks.len(), tracks + 2);
        assert_eq!(s.history.undo_label(), Some("Two tracks"));
        s.undo();
        assert_eq!(s.project.tracks.len(), tracks, "one undo takes back every step");
        s.save_custom(Some("Two tracks"), "Steps", vec!["add-track".into(), "add-track".into()], false).unwrap();
        run(&mut s, Cmd::Macro("Steps".into()));
        s.undo();
        assert_eq!(s.project.tracks.len(), tracks + 1, "without one_undo each step undoes alone");
    }

    #[test]
    fn renaming_keeps_bindings_and_a_custom_action_that_runs_itself_stops() {
        let mut s = State::new();
        s.save_custom(None, "Loop", vec!["add-track".into(), "macro:Loop".into()], true).unwrap();
        s.settings.keys.insert("macro:Loop".into(), vec!["mod+k".into()]);
        s.settings.triggers.insert("mouse:middle".into(), "macro:Loop".into());
        let before = s.project.tracks.len();
        run(&mut s, Cmd::Macro("Loop".into()));
        assert_eq!(s.project.tracks.len(), before + 8, "it runs as deep as it may, then stops");
        s.save_custom(Some("Loop"), "Again", vec!["add-track".into()], true).unwrap();
        assert_eq!(crate::keys::bound(&s.settings, "macro:Again"), ["mod+k"]);
        assert_eq!(s.settings.triggers.get("mouse:middle").map(String::as_str), Some("macro:Again"));
        assert!(s.save_custom(None, "Again", vec!["add-track".into()], true).is_err(), "names are unique");
        assert!(s.save_custom(None, "Nothing", vec![], true).is_err());
        assert!(s.save_custom(None, "Bad", vec!["no-such-thing".into()], true).is_err());
        run(&mut s, Cmd::MacroRemove("Again".into()));
        assert!(s.settings.triggers.is_empty() && !s.settings.keys.contains_key("macro:Again"));
    }

    #[test]
    fn settings_search_opens_directly_and_edits_parent_colors() {
        let mut s = State::new();
        super::super::menus::pick(&mut s, "settings-search", &mut Tx::default());
        let a = s.actions.as_mut().unwrap();
        assert!(a.settings);
        a.query = TextEdit::new("inherit folder colors");
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        crate::cursor::click_with(&mut rt, "pref-parent-colors", Default::default(), &mut t);
        assert!(!rt.state.settings.parent_colors());
        assert!(rt.state.actions.is_some() && !rt.state.history.dirty());
    }

    #[test]
    fn settings_search_changes_preview_without_closing_or_editing_the_project() {
        let mut s = State::new();
        s.actions = Some(Actions { query: TextEdit::new("midi parent"), ..Default::default() });
        let mut rt = crate::cursor::window(s);
        let mut t = 0.1;
        for key in ["actions-settings", "pref-toggle-parent-midi-preview"] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
        }
        assert!(rt.state.settings.hide_parent_midi_preview);
        assert!(!rt.state.settings.hide_master_midi_preview);
        assert!(!rt.state.history.dirty());
        assert_eq!(rt.state.actions.as_ref().unwrap().query.text, "midi parent");
        assert!(rt.state.prefs.is_none());
        rt.state.new_project();
        assert!(rt.state.settings.hide_parent_midi_preview);
    }

    #[test]
    fn both_action_lists_scroll_past_the_first_two_hundred() {
        let mut s = State::new();
        s.actions = Some(Default::default());
        let list = entries(&s, "");
        let last = format!("action-{}", list.last().unwrap().id);
        let custom = format!("custom-add-{}", list.iter().rev().find(|e| !e.id.starts_with("macro-") && e.id != "custom-new").unwrap().id);
        let mut rt = crate::cursor::window(s);
        for (i, (key, expected)) in [("actions-list", last), ("custom-pick", custom)].into_iter().enumerate() {
            let t = i as f64 * 10.0 + 1.0;
            if i == 1 { rt.update(|s, _| s.edit_custom(None)); }
            for n in 0..3 { rt.frame(t + n as f64); }
            rt.update(|_, tx| tx.scroll_to(key, 0.0, 1_000_000.0));
            for n in 3..8 { rt.frame(t + n as f64); }
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some(&expected)), "{expected}");
        }
    }

    #[test]
    fn triggers_name_mouse_buttons_and_midi() {
        assert!(valid_trigger("mouse:middle") && valid_trigger("mod+shift+mouse:back") && valid_trigger("midi:note:9:36") && valid_trigger("midi:cc:0:64"));
        assert!(!valid_trigger("mouse:primary") && !valid_trigger("midi:note:16:1") && !valid_trigger("ctrl+mouse:back"));
        assert_eq!(trigger_label("shift+mouse:back"), "Shift+Back mouse");
        assert_eq!(trigger_label("midi:note:9:36"), "MIDI note 36 (ch 10)");
    }
}
