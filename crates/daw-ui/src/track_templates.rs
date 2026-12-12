//! Reusable mixer setups. Project media, timeline automation and physical
//! outputs stay in the source project. Internal routing follows the copies.
use crate::app::State;
use daw_core::{Edit, Track, preset::TRACK_TEMPLATES};
use rune_ui::{PopupItem, PopupMenu};

pub fn menu(s: &State) -> PopupMenu {
    let store = s.fx_chrome.store.as_ref();
    let menu = PopupMenu::new().item(PopupItem::new("template-save", "Save selected tracks as template").enabled(store.is_some() && s.selected.is_some()));
    let names = store.map_or_else(Vec::new, |bank| bank.list(TRACK_TEMPLATES));
    if names.is_empty() { return menu }
    menu.separator().items(names.into_iter().map(|n| PopupItem::new(format!("template-insert:{n}"), n)))
}

fn isolate(tracks: &mut [Track]) {
    let ids: std::collections::HashSet<_> = tracks.iter().map(|t| t.id).collect();
    for t in tracks {
        t.items.clear();
        t.automation.clear();
        t.frozen = None;
        t.fixed_lanes = None;
        t.groups.clear();
        t.armed = false;
        t.monitor = false;
        t.solo = false;
        t.listen_mute = false;
        t.midi_out = None;
        t.output = Default::default();
        t.parent = t.parent.filter(|p| ids.contains(p));
        t.sends.retain(|s| ids.contains(&s.to));
        t.plugin_out = t.plugin_out.take().filter(|o| ids.contains(&o.track));
        for chain in [&mut t.fx, &mut t.input_fx] {
            daw_core::container::visit_mut(chain, &mut |f| f.sidechain = f.sidechain.filter(|id| ids.contains(id)));
        }
    }
}

impl State {
    pub fn save_template(&mut self) -> Result<String, String> {
        self.capture_plugins();
        let mut tracks: Vec<_> = self.project.tracks.iter().filter(|t| self.track_selected(t.id))
            .map(|t| Track { fx: t.fx.clone(), ..t.shell() }).collect();
        isolate(&mut tracks);
        let name = self.fx_chrome.store.as_ref().ok_or("No preset folder")?.save_tracks(&tracks)?;
        Ok(format!("Saved track template {name}"))
    }

    pub fn insert_template(&mut self, name: &str) -> Result<(), String> {
        let mut tracks = self.fx_chrome.store.as_ref().ok_or("No preset folder")?.load_tracks(name)?;
        if tracks.is_empty() { return Err("Empty track template".into()) }
        isolate(&mut tracks);
        let picked: Vec<_> = tracks.iter().collect();
        let (edit, ids) = Edit::insert_copies(&self.project, &picked, self.project.tracks.len());
        self.edit("Insert track template", edit);
        self.select_tracks(&ids);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_relinks_only_its_own_channels_and_undo_removes_it() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let path = daw_core::scratch::path("templates");
        s.fx_chrome.store = Some(daw_core::preset::Store::new(&path));
        let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&ids[..2]);
        let first = &mut s.project.tracks[0];
        first.armed = true;
        first.sends = vec![daw_core::project::TrackSend::new(ids[1]), daw_core::project::TrackSend::new(ids[2])];
        let mut slot = daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap());
        slot.sidechain = Some(ids[0]);
        s.project.tracks[1].fx = vec![slot];
        s.save_template().unwrap();
        s.save_template().unwrap();
        let names = s.fx_chrome.store.as_ref().unwrap().list(TRACK_TEMPLATES);
        assert_eq!(names.len(), 2);
        s.insert_template(&names[0]).unwrap();
        let copies = &s.project.tracks[ids.len()..];
        assert_eq!(copies.len(), 2);
        assert!(copies[0].items.is_empty() && !copies[0].armed);
        assert_eq!(copies[0].sends.len(), 1);
        assert_eq!(copies[0].sends[0].to, copies[1].id);
        assert_eq!(copies[1].fx[0].sidechain, Some(copies[0].id));
        s.undo();
        assert_eq!(s.project.tracks.len(), ids.len());
    }
}
