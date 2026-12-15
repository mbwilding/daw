//! The parts of a built-in effect's editor that aren't its settings: presets, whole or partial,
//! A/B compare and the instance list. What they remember is this person's own: the A/B states
//! and the names of the presets last loaded never go into the project, so a session shares only
//! the `SetFx` edits loading and switching make.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::preset::{self, Content, Part, Store, Whole};
use daw_core::{FxSlot, TrackId};
use std::collections::HashMap;

/// An effect slot by its chain and its id, which stays as the chain changes.
pub type SlotKey = (Option<TrackId>, u32);

/// The preset last loaded or saved into part of a slot, and what that left there, so its name
/// dims once something changes.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub bank: &'static str,
    pub name: String,
    pub content: Content,
}

/// The state an effect isn't showing, and whether it's showing B.
#[derive(Clone, Debug)]
pub struct Ab {
    pub b: bool,
    pub other: Whole,
}

/// A preset being named in the editor's header: saved as new, or an own preset renamed.
#[derive(Clone, Debug, PartialEq)]
pub struct Naming {
    pub owner: Option<TrackId>,
    pub slot: usize,
    pub part: Part,
    pub index: usize,
    pub rename: Option<String>,
}

pub struct Chrome {
    /// Where this person's presets are kept. None runs without (tests, snapshots).
    pub store: Option<Store>,
    pub loaded: HashMap<(SlotKey, Part, usize), Loaded>,
    pub ab: HashMap<SlotKey, Ab>,
    pub naming: Option<Naming>,
    pub naming_key: Option<SlotKey>,
    pub name: rune_ui::TextEdit,
    /// The editor shows the project's other effects of its kind in place of its cards.
    pub instances: bool,
    /// Other effects whose curves are laid over the open one's.
    pub overlay: Vec<SlotKey>,
}

impl Default for Chrome {
    fn default() -> Self {
        Chrome { store: None, loaded: HashMap::new(), ab: HashMap::new(), naming: None, naming_key: None, name: rune_ui::TextEdit::new(""), instances: false, overlay: Vec::new() }
    }
}

impl Chrome {
    /// This person's presets folder.
    pub fn find_store() -> Option<Store> {
        crate::dirs::data().map(|d| Store::new(d.join("presets")))
    }
}

impl State {
    fn fx_slot(&self, owner: Option<TrackId>, slot: usize) -> Result<&FxSlot, String> {
        let f = self.chain(owner).get(slot).ok_or(format!("no effect in slot {slot}"))?;
        if f.builtin.is_none() {
            return Err(format!("{} isn't a built-in effect, so it has no presets here", f.name));
        }
        Ok(f)
    }

    pub fn slot_key(&self, owner: Option<TrackId>, slot: usize) -> Option<SlotKey> {
        self.chain(owner).get(slot).map(|f| (owner, f.id))
    }

    /// The bank a slot's part is kept in.
    pub fn preset_bank(&self, owner: Option<TrackId>, slot: usize, part: Part) -> Result<&'static str, String> {
        let b = self.fx_slot(owner, slot)?.builtin.unwrap_or_else(|| unreachable!());
        if !part.fits(&b) {
            return Err(format!("{} has no {}", b.kind(), part.bank(b.kind()).to_lowercase()));
        }
        Ok(part.bank(b.kind()))
    }

    /// This person's presets in a bank, sorted as people read them.
    pub fn preset_entries(&self, bank: &str) -> Vec<String> {
        self.fx_chrome.store.as_ref().map(|st| st.list(bank)).unwrap_or_default()
    }

    /// The preset last loaded into part of a slot, and whether the part has changed since.
    pub fn preset_shown(&self, owner: Option<TrackId>, slot: usize, part: Part, index: usize) -> Option<(&Loaded, bool)> {
        let f = self.chain(owner).get(slot)?;
        let l = self.fx_chrome.loaded.get(&((owner, f.id), part, index))?;
        Some((l, !preset::same(f, &l.content, index)))
    }

    /// Load a preset into part of a slot as one undoable edit, keeping what the locks keep.
    pub fn load_preset(&mut self, owner: Option<TrackId>, slot: usize, part: Part, index: usize, name: &str) -> Result<(), String> {
        let bank = self.preset_bank(owner, slot, part)?;
        let content = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep presets")?.load(bank, name)?;
        let mut f = self.fx_slot(owner, slot)?.clone();
        let locks = if part == Part::Whole { self.settings.fx_locks } else { Default::default() };
        preset::apply(&mut f, &content, index, locks)?;
        let left = preset::capture(&f, part, index).unwrap_or(content);
        let key = (owner, f.id);
        self.change_chain(owner, "Load preset", Gesture::Step, |fx| {
            if let Some(at) = fx.get_mut(slot) {
                *at = f;
            }
        });
        let name = self.preset_entries(bank).into_iter().find(|n| n.eq_ignore_ascii_case(name)).unwrap_or_else(|| name.to_string());
        self.fx_chrome.loaded.insert((key, part, index), Loaded { bank, name, content: left });
        Ok(())
    }

    /// Save part of a slot as one of this person's presets, replacing one of the same name.
    pub fn save_preset(&mut self, owner: Option<TrackId>, slot: usize, part: Part, index: usize, name: &str) -> Result<(), String> {
        let bank = self.preset_bank(owner, slot, part)?;
        let f = self.fx_slot(owner, slot)?;
        let content = preset::capture(f, part, index).ok_or_else(|| format!("there's no {} {} to save", part.bank(f.builtin.map_or("", |b| b.kind())).to_lowercase(), index + 1))?;
        let key = (owner, f.id);
        let store = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep presets")?;
        store.save(bank, name, &content)?;
        let name = store.list(bank).into_iter().find(|n| n.eq_ignore_ascii_case(name.trim())).unwrap_or_else(|| name.trim().to_string());
        self.fx_chrome.loaded.insert((key, part, index), Loaded { bank, name, content });
        Ok(())
    }

    /// Make what slot `slot` shows the way new effects of its kind start, or with `clear`, go
    /// back to them starting as made. Answers the kind.
    pub fn set_default_preset(&mut self, owner: Option<TrackId>, slot: usize, clear: bool) -> Result<&'static str, String> {
        let f = self.fx_slot(owner, slot)?;
        let w = Content::whole(f).ok_or("only a built-in effect has a default")?;
        let kind = w.fx.kind();
        let store = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep presets")?;
        if clear { store.clear_default(kind)? } else { store.save_default(&w)? }
        Ok(kind)
    }

    /// Whether new effects of `kind` start from this person's own default.
    pub fn has_default_preset(&self, kind: &str) -> bool {
        self.fx_chrome.store.as_ref().is_some_and(|st| st.default_for(kind).is_some())
    }

    pub fn rename_preset(&mut self, bank: &str, from: &str, to: &str) -> Result<(), String> {
        let store = self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep presets")?;
        store.rename(bank, from, to)?;
        let to = store.list(bank).into_iter().find(|n| n.eq_ignore_ascii_case(to.trim())).unwrap_or_else(|| to.trim().to_string());
        for l in self.fx_chrome.loaded.values_mut().filter(|l| l.bank == bank && l.name == from) {
            l.name.clone_from(&to);
        }
        Ok(())
    }

    pub fn delete_preset(&mut self, bank: &str, name: &str) -> Result<(), String> {
        self.fx_chrome.store.as_ref().ok_or("there's nowhere to keep presets")?.delete(bank, name)?;
        self.fx_chrome.loaded.retain(|_, l| l.bank != bank || l.name != name);
        Ok(())
    }

    /// Load the next preset in the bank's menu, or the one before, after the one shown.
    pub fn step_preset(&mut self, owner: Option<TrackId>, slot: usize, part: Part, index: usize, by: isize) -> Result<(), String> {
        let bank = self.preset_bank(owner, slot, part)?;
        let all = self.preset_entries(bank);
        if all.is_empty() {
            return Err(format!("there are no {bank} presets"));
        }
        let at = self.preset_shown(owner, slot, part, index).and_then(|(l, _)| all.iter().position(|n| *n == l.name));
        let n = all.len() as isize;
        let next = match at {
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        } as usize;
        self.load_preset(owner, slot, part, index, &all[next])
    }

    pub fn set_lock(&mut self, output: bool, on: bool) {
        let l = &mut self.settings.fx_locks;
        if output { l.output = on } else { l.mix = on }
        self.save_settings();
    }

    /// Whether a slot shows B, and whether its other state is the same as what it shows.
    pub fn ab_state(&self, owner: Option<TrackId>, slot: usize) -> (bool, bool) {
        let Some(f) = self.chain(owner).get(slot) else { return (false, true) };
        match self.fx_chrome.ab.get(&(owner, f.id)) {
            Some(ab) => (ab.b, f.builtin == Some(ab.other.fx) && f.modulation == ab.other.modulation),
            None => (false, true),
        }
    }

    fn ab_other(&self, owner: Option<TrackId>, slot: usize) -> Result<(SlotKey, Whole, Ab), String> {
        let f = self.fx_slot(owner, slot)?;
        let now = Content::whole(f).unwrap_or_else(|| unreachable!());
        let ab = self.fx_chrome.ab.get(&(owner, f.id)).filter(|ab| ab.other.fx.kind() == now.fx.kind()).cloned().unwrap_or(Ab { b: false, other: now.clone() });
        Ok(((owner, f.id), now, ab))
    }

    fn show_whole(&mut self, owner: Option<TrackId>, slot: usize, label: &str, w: Whole) {
        self.change_chain(owner, label, Gesture::Step, |fx| {
            if let Some(f) = fx.get_mut(slot) {
                f.builtin = Some(w.fx);
                f.modulation = w.modulation;
            }
        });
    }

    /// Switch a slot between its A and B states as one edit, keeping the one it leaves.
    /// Answers whether it now shows B.
    pub fn ab_switch(&mut self, owner: Option<TrackId>, slot: usize) -> Result<bool, String> {
        let (key, now, ab) = self.ab_other(owner, slot)?;
        let b = !ab.b;
        self.show_whole(owner, slot, if b { "Switch to B" } else { "Switch to A" }, ab.other);
        self.fx_chrome.ab.insert(key, Ab { b, other: now });
        Ok(b)
    }

    /// What each slot with an A/B state shows now, to compare after an undo or redo.
    pub(crate) fn ab_shown(&self) -> Vec<(SlotKey, Whole)> {
        self.fx_chrome.ab.keys().filter_map(|&(owner, id)| Some(((owner, id), Content::whole(self.chain(owner).iter().find(|f| f.id == id)?)?))).collect()
    }

    /// After undoing or redoing step `label`, flip the side shown where it brought the other
    /// state back, keeping what was shown before (`shown`) as the other.
    pub(crate) fn ab_follow(&mut self, label: &str, shown: Vec<(SlotKey, Whole)>) {
        if !matches!(label, "Switch to A" | "Switch to B") {
            return;
        }
        for (key, was) in shown {
            let Some(now) = self.chain(key.0).iter().find(|f| f.id == key.1).and_then(Content::whole) else { continue };
            if let Some(ab) = self.fx_chrome.ab.get_mut(&key)
                && now == ab.other
                && now != was
            {
                *ab = Ab { b: !ab.b, other: was };
            }
        }
    }

    /// Copy A over B, or B over A: the state shown is copied over the other, or the other is
    /// brought in over the one shown as one edit.
    pub fn ab_copy(&mut self, owner: Option<TrackId>, slot: usize, to_b: bool) -> Result<(), String> {
        let (key, now, ab) = self.ab_other(owner, slot)?;
        if ab.b != to_b {
            self.fx_chrome.ab.insert(key, Ab { b: ab.b, other: now });
        } else {
            self.show_whole(owner, slot, if to_b { "Copy A to B" } else { "Copy B to A" }, ab.other.clone());
            self.fx_chrome.ab.insert(key, ab);
        }
        Ok(())
    }

    /// Start naming a preset in the editor's header.
    pub fn start_naming(&mut self, naming: Naming) {
        self.fx_chrome.naming_key = self.slot_key(naming.owner, naming.slot);
        let text = naming.rename.clone().unwrap_or_default();
        self.fx_chrome.name = rune_ui::TextEdit::new(&text);
        self.fx_chrome.naming = Some(naming);
    }

    /// Save or rename with the name typed.
    pub fn finish_naming(&mut self) {
        let Some(n) = self.fx_chrome.naming.take() else { return };
        let name = self.fx_chrome.name.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let done = match &n.rename {
            Some(from) => self.preset_bank(n.owner, n.slot, n.part).and_then(|bank| self.rename_preset(bank, from, &name)),
            None => self.save_preset(n.owner, n.slot, n.part, n.index, &name),
        };
        if let Err(e) = done {
            self.notice = Some(format!("Couldn't save the preset: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Builtin;

    fn temp(s: &mut State, name: &str) -> std::path::PathBuf {
        let dir = daw_core::scratch::path(&format!("daw-ui-presets-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        s.fx_chrome.store = Some(Store::new(&dir));
        dir
    }

    #[test]
    fn new_effects_start_from_this_persons_default_until_it_goes() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let dir = temp(&mut s, "default");
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Reverb");
        let made = reverb(&s, id);
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 0.15);
        assert_eq!(s.set_default_preset(id, 0, false), Ok("Reverb"));
        assert!(s.has_default_preset("Reverb") && !s.has_default_preset("EQ"));
        assert!(s.preset_entries("Reverb").is_empty(), "a default isn't one of the presets");
        let other = Some(s.project.tracks[1].id);
        s.add_fx(other, "Reverb");
        assert_eq!(reverb(&s, other).mix, 0.15, "a new reverb starts from the default");
        s.set_default_preset(id, 0, true).unwrap();
        s.add_fx(other, "Reverb");
        assert_eq!(s.chain(other)[1].builtin, Some(Builtin::Reverb(made)), "and as made once it's gone");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn reverb(s: &State, id: Option<TrackId>) -> daw_core::fx::Reverb {
        match s.chain(id)[0].builtin {
            Some(Builtin::Reverb(r)) => r,
            _ => panic!("a reverb"),
        }
    }

    /// Save the reverb in slot 0 as `name` with its mix and space set so.
    fn keep_reverb(s: &mut State, id: Option<TrackId>, name: &str, mix: f32, space: f32) {
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(s, id, 0, "Set", Gesture::Step, |r| (r.mix, r.space) = (mix, space));
        s.save_preset(id, 0, Part::Whole, 0, name).unwrap();
    }

    #[test]
    fn loading_is_one_undoable_edit_and_the_name_dims_once_changed() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let dir = temp(&mut s, "load");
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Reverb");
        keep_reverb(&mut s, id, "Hall", 0.3, 6.0);
        keep_reverb(&mut s, id, "Plate", 0.2, 1.0);
        keep_reverb(&mut s, id, "Room", 0.1, 0.5);
        let before = reverb(&s, id).space;
        s.load_preset(id, 0, Part::Whole, 0, "hall").unwrap();
        assert_eq!(reverb(&s, id).space, 6.0);
        assert_eq!(s.history.undo_label(), Some("Load preset"));
        let (l, changed) = s.preset_shown(id, 0, Part::Whole, 0).unwrap();
        assert_eq!((l.name.as_str(), changed), ("Hall", false));
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 0.9);
        assert!(s.preset_shown(id, 0, Part::Whole, 0).unwrap().1, "dims once changed");
        s.step_preset(id, 0, Part::Whole, 0, 1).unwrap();
        assert_eq!(s.preset_shown(id, 0, Part::Whole, 0).unwrap().0.name, "Plate", "next in the menu");
        s.step_preset(id, 0, Part::Whole, 0, -2).unwrap();
        assert_eq!(s.preset_shown(id, 0, Part::Whole, 0).unwrap().0.name, "Room");
        s.undo();
        assert_eq!(reverb(&s, id).space, 1.0, "undo takes back one load");
        assert_ne!(before, 1.0);
        assert!(s.load_preset(id, 0, Part::EqBand, 0, "Hall").is_err(), "a reverb has no EQ bands");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn locks_keep_the_mix_while_loading() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let dir = temp(&mut s, "locks");
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Reverb");
        keep_reverb(&mut s, id, "Small", 0.2, 0.5);
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 1.0);
        s.settings.fx_locks.mix = true;
        s.load_preset(id, 0, Part::Whole, 0, "Small").unwrap();
        assert_eq!((reverb(&s, id).mix, reverb(&s, id).space), (1.0, 0.5));
        assert!(!s.preset_shown(id, 0, Part::Whole, 0).unwrap().1, "what the lock kept isn't a change");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn own_presets_save_rename_and_delete_whole_and_partial() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let dir = temp(&mut s, "own");
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "EQ");
        s.change_builtin(id, 0, "Band", Gesture::Step, |b| {
            if let Builtin::Eq(e) = b {
                e.bands[2] = daw_core::fx::EqBand { used: true, freq: 3500.0, gain_db: 3.0, ..e.bands[2] };
            }
        });
        s.save_preset(id, 0, Part::EqBand, 2, "My presence").unwrap();
        s.save_preset(id, 0, Part::Whole, 0, "My EQ").unwrap();
        assert!(s.save_preset(id, 0, Part::EqBand, 5, "Nothing").is_err(), "an unused band has nothing to save");
        assert_eq!(s.preset_entries("EQ band"), ["My presence"]);
        s.start_naming(Naming { owner: id, slot: 0, part: Part::EqBand, index: 2, rename: Some("My presence".into()) });
        s.fx_chrome.name = rune_ui::TextEdit::new("Bite");
        s.finish_naming();
        assert_eq!(s.preset_shown(id, 0, Part::EqBand, 2).unwrap().0.name, "Bite");
        s.change_builtin(id, 0, "Clear", Gesture::Step, |b| *b = Builtin::new("EQ").unwrap());
        s.load_preset(id, 0, Part::EqBand, 0, "Bite").unwrap();
        let Some(Builtin::Eq(e)) = s.chain(id)[0].builtin else { panic!() };
        assert!(e.bands[0].used && (e.bands[0].freq - 3500.0).abs() < 1.0);
        s.delete_preset("EQ band", "Bite").unwrap();
        assert!(s.preset_shown(id, 0, Part::EqBand, 0).is_none());
        assert!(s.load_preset(id, 0, Part::EqBand, 0, "Bite").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ab_switches_and_copies_with_one_edit_and_keeps_the_other_state_personal() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Reverb");
        let a = reverb(&s, id);
        assert!(s.ab_switch(id, 0).unwrap());
        assert_eq!(reverb(&s, id), a, "B starts as A");
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 0.8);
        assert_eq!(s.ab_state(id, 0), (true, false));
        assert!(!s.ab_switch(id, 0).unwrap());
        assert_eq!(reverb(&s, id), a);
        assert_eq!(s.history.undo_label(), Some("Switch to A"));
        let shared = s.project.clone();
        s.ab_copy(id, 0, true).unwrap();
        assert_eq!(s.ab_state(id, 0), (false, true), "A copied over B");
        assert!(s.project == shared && s.history.undo_label() == Some("Switch to A"), "the hidden state is this person's own");
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 0.3);
        assert!(s.ab_switch(id, 0).unwrap());
        let on_b = reverb(&s, id);
        s.undo();
        assert!(!s.ab_state(id, 0).0, "undoing a switch shows A again");
        assert_ne!(reverb(&s, id), on_b);
        s.redo();
        assert_eq!((s.ab_state(id, 0).0, reverb(&s, id)), (true, on_b), "and redoing it shows B");
        assert!(!s.ab_switch(id, 0).unwrap(), "the hidden state followed, so switching back works");
        crate::views::fx_kit::change::<daw_core::fx::Reverb>(&mut s, id, 0, "Mix", Gesture::Step, |r| r.mix = 0.1);
        s.ab_switch(id, 0).unwrap();
        assert_eq!(reverb(&s, id), a);
        s.ab_copy(id, 0, false).unwrap();
        assert_eq!(reverb(&s, id).mix, a.mix, "B over A while showing B leaves B");
        s.ab_switch(id, 0).unwrap();
        assert_eq!(reverb(&s, id), a, "A is now B's copy");
    }
}
