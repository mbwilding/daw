//! Rigs: whole chains, graph and all, kept by name and loaded onto any track or the master in
//! one step. There are no starter rigs: a person's own sit beside their presets.

use super::fx_kit;
use crate::app::State;
use crate::kit::Gesture;
use daw_core::preset::RIGS;
use daw_core::{FxSlot, TrackId};
use rune_ui::{El, PopupItem, PopupMenu, TextEdit, Tx, row};

impl State {
    /// Put a transparent starting chain after existing serial master effects.
    pub fn mastering_chain(&mut self) {
        use daw_core::fx::{Builtin, Compressor, Limiter, Oversampling};
        let master = &self.project.master.fx;
        if !daw_core::flow::is_plain(master) {
            self.notice = Some("Master has parallel outputs. Choose the final routing before adding a limiter.".into());
            return;
        }
        if let Some(i) = master.iter().position(|f| matches!(f.builtin, Some(Builtin::Limiter(_)))) {
            self.show_fx(None, i);
            self.notice = Some("Opened the existing master limiter".into());
            return;
        }
        let start = master.len();
        let mut fx = master.clone();
        let chain = [
            Builtin::Eq(Default::default()),
            Builtin::Compressor(Compressor { threshold_db: -14.0, ratio: 1.5, attack_ms: 30.0, auto_release: true, range_db: 2.0, ..Default::default() }),
            Builtin::Limiter(Limiter { true_peak: true, ceiling_db: -1.0, oversampling: Oversampling::X2, ..Default::default() }),
        ].map(FxSlot::builtin);
        daw_core::flow::append(&mut fx, &chain);
        self.edit("Add mastering chain", daw_core::Edit::SetFx { owner: None, fx });
        self.show_fx(None, start);
    }

    /// The rigs this person has kept.
    pub fn rig_names(&self) -> Vec<String> {
        self.fx_chrome.store.as_ref().map(|st| st.list(RIGS)).unwrap_or_default()
    }

    /// Put the rig called `name` in place of `owner`'s chain. One undo step.
    pub fn load_rig(&mut self, owner: Option<TrackId>, name: &str) -> Result<(), String> {
        let slots = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep rigs")?.load_rig(name)?;
        let slots: Vec<FxSlot> = slots.iter().map(FxSlot::duplicate).collect();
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

/// Build the saved-chain menu on demand. Keep paths out of command IDs
/// and load no plug-in state until the user chooses a file.
fn saved(dir: &std::path::Path, paths: &mut Vec<std::path::PathBuf>, depth: usize) -> Option<PopupMenu> {
    if depth > 32 || dir.is_symlink() { return None }
    let mut entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    entries.sort_by_cached_key(|e| e.file_name().to_string_lossy().to_lowercase());
    let start = paths.len();
    let mut menu = PopupMenu::new();
    for entry in entries {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            if let Some(sub) = saved(&path, paths, depth + 1) {
                menu = menu.submenu(entry.file_name().to_string_lossy().into_owned(), sub);
            }
        } else if kind.is_file() && daw_core::fx_chain_file::is_fx_chain(&path) {
            let name = entry.file_name().to_string_lossy().into_owned();
            menu = menu.item(PopupItem::new(format!("insert|{}", paths.len()), name));
            paths.push(path);
        }
    }
    (paths.len() > start).then_some(menu)
}

/// Saved chain files insert at the focus. A rig replaces the whole chain.
pub fn menu(s: &State, owner: Option<TrackId>, anchor: &str, tx: &mut Tx) {
    let own = s.rig_names();
    let mut menu = if own.is_empty() { PopupMenu::new().item(PopupItem::new("-none", "No rigs kept yet").enabled(false)) } else { PopupMenu::new().items(own.iter().map(|n| PopupItem::new(format!("o|{n}"), n.clone()))) };
    let mut paths = Vec::new();
    menu = menu.separator();
    if let Some(files) = super::fx_chain::folder().and_then(|dir| saved(&dir, &mut paths, 0)) {
        menu = menu.submenu("Insert saved chain", files);
    }
    menu = menu.item(PopupItem::new("browse", "Load FX chain from file..."));
    menu = menu.item(PopupItem::new("save", "Keep this chain as a rig…").enabled(!s.chain(owner).is_empty()));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor, move |s: &mut State, picked, tx| {
        let Some(picked) = picked else { return };
        if picked == "browse" {
            super::fx_chain::finish(s, super::fx_chain::FxChainUi::Load(owner), tx);
            return;
        }
        if picked == "save" {
            let name = owner.and_then(TrackId::monitor_pair).map_or_else(
                || owner.and_then(|id| s.project.track(id)).map_or("Master".to_string(), |t| t.name.clone()),
                |pair| s.monitor_pair_name(pair),
            );
            s.rig_naming = Some((owner, TextEdit::new(&name)));
            return;
        }
        let done = match picked.split_once('|') {
            Some(("o", n)) => s.load_rig(owner, n),
            Some(("insert", n)) => match n.parse::<usize>().ok().and_then(|i| paths.get(i)) {
                Some(path) => s.load_fx_chain(owner, path).map(|_| ()),
                None => Err("Saved chain unavailable".into()),
            },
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
    fn saved_chains_list_native_and_imported_files_without_opening_them() {
        let root = daw_core::scratch::path("saved-menu");
        let sub = root.join("Imported/Vocals");
        std::fs::create_dir_all(&sub).unwrap();
        let first = root.join("Bass.dawchain");
        let second = sub.join("Lead.rFXChain");
        for p in [&first, &second, &sub.join("ignore.txt")] {
            std::fs::write(p, "not yet parsed").unwrap();
        }
        let mut paths = Vec::new();
        assert!(saved(&root, &mut paths, 0).is_some());
        assert_eq!(paths, [first, second]);
    }

    #[test]
    fn mastering_keeps_existing_effects_and_only_adds_one_limiter() {
        let mut s = State::new();
        s.add_fx(None, "Utility");
        let before = s.project.master.fx.clone();
        s.mastering_chain();
        s.mastering_chain();
        assert_eq!(s.project.master.fx.len(), before.len()+3);
        assert!(matches!(s.project.master.fx.last().unwrap().builtin, Some(daw_core::Builtin::Limiter(l)) if l.true_peak && l.ceiling_db == -1.0));
        s.undo();
        assert_eq!(s.project.master.fx, before);
    }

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
