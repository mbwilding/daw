//! Rigs: whole chains, graph and all, kept by name and loaded onto any track or the master in
//! one step. There are no starter rigs: a person's own sit beside their presets.

use super::fx_kit;
use crate::app::State;
use crate::kit::Gesture;
use daw_core::preset::RIGS;
use daw_core::{FxSlot, TrackId};
use rune_ui::{El, PopupItem, PopupMenu, TextEdit, Tx, row};

impl State {
    /// The rigs this person has kept.
    pub fn rig_names(&self) -> Vec<String> {
        self.fx_chrome.store.as_ref().map(|st| st.list(RIGS)).unwrap_or_default()
    }

    /// Put the rig called `name` in place of `owner`'s chain. One undo step.
    pub fn load_rig(&mut self, owner: Option<TrackId>, name: &str) -> Result<(), String> {
        let slots = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep rigs")?.load_rig(name)?;
        let slots: Vec<FxSlot> = slots.into_iter().map(|s| FxSlot { plugin: s.plugin.as_ref().map(|p| p.duplicate()), ..s }).collect();
        if let Some(f) = slots.iter().find_map(|s| s.model.as_deref().filter(|p| !p.is_file())) {
            self.notice = Some(format!("{} isn't here, so its amp plays no capture", f.display()));
        }
        self.change_chain(owner, &format!("Load rig {name}"), Gesture::Step, |fx| *fx = slots);
        self.fx_focus = (!self.chain(owner).is_empty()).then_some(0);
        Ok(())
    }

    /// Keep `owner`'s chain as a rig called `name`.
    pub fn save_rig(&mut self, owner: Option<TrackId>, name: &str) -> Result<(), String> {
        let name = name.trim();
        if self.chain(owner).is_empty() {
            return Err("there's nothing in the chain to keep".into());
        }
        let store = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep rigs")?;
        store.save_rig(name, self.chain(owner))?;
        self.notice = Some(format!("Kept the chain as {name}"));
        Ok(())
    }
}

/// The rig menu: this person's rigs, and keeping the chain as one.
pub fn menu(s: &State, owner: Option<TrackId>, anchor: &str, tx: &mut Tx) {
    let own = s.rig_names();
    let mut menu = if own.is_empty() { PopupMenu::new().item(PopupItem::new("-none", "No rigs kept yet").enabled(false)) } else { PopupMenu::new().items(own.iter().map(|n| PopupItem::new(format!("o|{n}"), n.clone()))) };
    menu = menu.separator().item(PopupItem::new("save", "Keep this chain as a rig…").enabled(!s.chain(owner).is_empty()));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor, move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        if picked == "save" {
            let name = owner.and_then(|id| s.project.track(id)).map_or("Master".to_string(), |t| t.name.clone());
            s.rig_naming = Some((owner, TextEdit::new(&name)));
            return;
        }
        let done = match picked.split_once('|') {
            Some(("o", n)) => s.load_rig(owner, n),
            _ => Ok(()),
        };
        if let Err(e) = done {
            s.notice = Some(e);
        }
    });
}

/// The field naming a rig being kept, with buttons to keep it or not.
pub fn naming(s: &State) -> Option<El> {
    let (_, name) = s.rig_naming.as_ref()?;
    let field = crate::kit::field::plain("rig-name", name, "Rig name", |s: &mut State| &mut s.rig_naming.get_or_insert_with(|| (None, TextEdit::new(""))).1).on_submit(|s: &mut State, _| confirm(s)).on_escape(|s: &mut State, _| s.rig_naming = None).w(180.0);
    Some(row().gap(6.0).center_y().child(field).child(fx_kit::action("rig-keep", "Keep", "Keep the chain as a rig under this name", 56.0).on_press(confirm)).child(fx_kit::action("rig-cancel", "✕", "Don't keep it", 30.0).on_press(|s: &mut State| s.rig_naming = None)))
}

fn confirm(s: &mut State) {
    let Some((owner, name)) = s.rig_naming.take() else { return };
    if let Err(e) = s.save_rig(owner, &name.text) {
        s.notice = Some(format!("Couldn't keep the rig: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::flow;

    #[test]
    fn a_rig_loads_in_one_step_and_comes_back_as_it_was_kept() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let dir = daw_core::scratch::path("daw-rigs");
        let _ = std::fs::remove_dir_all(&dir);
        s.fx_chrome.store = Some(daw_core::preset::Store::new(&dir));
        let id = Some(s.project.tracks[0].id);
        assert!(s.rig_names().is_empty(), "no starter rigs");
        assert!(s.save_rig(id, "Empty").is_err(), "nothing to keep");
        s.add_fx(id, "Amp");
        s.add_fx(id, "Delay");
        s.add_fx(id, "Reverb");
        s.change_chain(id, "Split", Gesture::Step, |fx| fx[2].inputs = vec![flow::Link::new(fx[0].id)]);
        assert!(!flow::is_plain(s.chain(id)), "the reverb hears the amp beside the delay");
        let lead = s.chain(id).to_vec();
        s.save_rig(id, "Mine").unwrap();
        s.add_fx(id, "EQ");
        s.load_rig(id, "Mine").unwrap();
        assert_eq!(s.chain(id), &lead[..]);
        s.undo();
        assert_eq!(s.chain(id).len(), lead.len() + 1, "loading is one step");
        assert_eq!(s.rig_names(), ["Mine"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
