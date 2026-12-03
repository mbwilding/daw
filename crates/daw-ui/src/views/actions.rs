//! The action list: every command by name, searched as you type, run with Enter or a click, and
//! each one's keys changed by clicking them and pressing new ones.

use crate::app::State;
use crate::kit;
use crate::theme::*;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text};

#[derive(Default)]
pub struct Actions {
    pub query: TextEdit,
    pub at: usize,
    /// The action waiting for a key press to bind.
    pub capturing: Option<String>,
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
    let unlisted = crate::keys::UNLISTED.iter().map(|(id, name)| Entry { id: id.to_string(), name: name.to_string(), enabled: true });
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    menus
        .chain(unlisted)
        .filter(|e| seen.insert(e.id.clone()))
        .filter(|e| {
            let hay = format!("{} {}", e.name.to_lowercase(), crate::keys::labels(&s.settings, &e.id).join(" ").to_lowercase());
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

impl State {
    /// The steps of the macro called `name`.
    pub fn macro_of(&self, name: &str) -> Vec<String> {
        self.settings.macros.iter().find(|m| m.name == name).map(|m| m.steps.clone()).unwrap_or_default()
    }

    /// Note an action run while a macro records.
    pub fn record_step(&mut self, id: &str) {
        if let Some(steps) = self.macro_steps.as_mut().filter(|_| !id.starts_with("macro")) {
            steps.push(id.to_string());
        }
    }

    /// Start recording the actions run into a macro, or stop and keep them.
    pub fn toggle_macro_recording(&mut self) {
        let Some(steps) = self.macro_steps.take() else {
            self.macro_steps = Some(Vec::new());
            self.notice = Some("Recording a macro: the actions you run from menus, keys and the action list go into it".into());
            return;
        };
        if steps.is_empty() {
            self.notice = Some("Nothing was recorded".into());
            return;
        }
        let name = (1..).map(|k| format!("Macro {k}")).find(|n| !self.settings.macros.iter().any(|m| &m.name == n)).unwrap_or_default();
        self.notice = Some(format!("Kept {name} with {} {}; give it keys in Actions and keys", steps.len(), if steps.len() == 1 { "step" } else { "steps" }));
        self.settings.macros.push(daw_core::settings::Macro { name, steps });
        self.save_settings();
    }

    pub fn open_actions(&mut self, tx: &mut Tx) {
        self.actions = Some(Actions::default());
        tx.focus("actions-search", false);
    }

    fn run_action(&mut self, id: &str, tx: &mut Tx) {
        self.actions = None;
        crate::views::menus::pick(self, id, tx);
    }

    /// Bind the press to the action waiting for one. Escape gives up, Backspace or Delete
    /// clears its keys.
    pub fn capture_key(&mut self, e: &KeyEvent) -> bool {
        let Some(id) = self.actions.as_mut().and_then(|a| a.capturing.take()) else { return false };
        let chord = match e.key {
            Key::Escape => return true,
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
        let taken = crate::keys::bind(&mut self.settings, &id, chord);
        self.save_settings();
        let names: Vec<String> = entries(self, "").into_iter().filter(|e| taken.contains(&e.id)).map(|e| e.name).collect();
        self.notice = match (chord, names.is_empty()) {
            (Some(c), false) => Some(format!("{} moved from {}", c.label(), names.join(", "))),
            (None, _) => Some("Keys cleared".into()),
            _ => None,
        };
        true
    }

    /// Up, Down and Enter in the list. Returns whether the key was the list's.
    pub fn actions_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(a) = &self.actions else { return false };
        let shown = entries(self, &a.query.text).len();
        match e.key {
            Key::Escape => self.actions = None,
            Key::Down => {
                if let Some(a) = self.actions.as_mut() {
                    a.at = (a.at + 1).min(shown.saturating_sub(1));
                }
            }
            Key::Up => {
                if let Some(a) = self.actions.as_mut() {
                    a.at = a.at.saturating_sub(1);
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
    let list = entries(s, &a.query.text);
    let at = a.at.min(list.len().saturating_sub(1));
    let rows = list.iter().enumerate().take(200).map(|(k, e)| {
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
            .child(keys)
            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                if enabled {
                    s.run_action(&id, tx);
                }
            })
    });
    let empty = list.is_empty().then(|| text("No action matches").font(SMALL).color(DIM()).py(10.0));
    let card = col()
        .key("actions")
        .w(620.0)
        .max_h(560.0)
        .padding(16.0)
        .gap(10.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Actions and keys")
        .on_press(|_: &mut State| {})
        .child(kit::field::search("actions-search", &a.query, "Search actions", |s: &mut State| &mut s.actions.get_or_insert_with(Default::default).query))
        .child(col().key("actions-list").w_full().max_h(420.0).gap(2.0).scroll(rune_ui::ScrollSpec::default()).children(rows).children(empty))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text("Enter runs the highlighted action. Click its keys to change them; Backspace clears them.").font(SMALL).color(DIM()).grow(1.0).wrap())
                .child(kit::text_button("actions-reset", "Reset all keys", None).on_press(|s: &mut State| {
                    crate::keys::reset(&mut s.settings);
                    s.save_settings();
                    s.notice = Some("Every action has its default keys again".into());
                })),
        );
    el().key("actions-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.actions = None).child(card)
}
