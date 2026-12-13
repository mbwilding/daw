//! Reusable mixer setups. Project media, timeline automation and physical
//! outputs stay in the source project. Internal routing follows the copies.
use crate::app::State;
use daw_core::{Edit, Track, preset::TRACK_TEMPLATES};
use rune_ui::{PopupItem, PopupMenu};

pub fn menu(s: &State) -> PopupMenu {
    let store = s.fx_chrome.store.as_ref();
    let menu = PopupMenu::new().item(PopupItem::new("template-guitar", "Guitar DI + amp (arm mono input 1)")).separator().item(PopupItem::new("template-save", "Save selected tracks as template").enabled(store.is_some() && s.selected.is_some()));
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

    pub fn guitar_template(&mut self) {
        if self.is_recording() {
            self.notice = Some("Finish recording before arming a new input".into());
            return;
        }
        let mut di = self.project.new_track();
        let mut amp = self.project.new_track();
        di.name = "Guitar DI".into();
        di.armed = true;
        di.monitor = false;
        di.parent_send = false;
        di.input = daw_core::project::Input::Audio { channel: 0, stereo: false };
        di.sends.push(daw_core::project::TrackSend::new(amp.id));
        amp.name = "Guitar amp".into();
        let mut capture = daw_core::FxSlot::builtin(daw_core::Builtin::new("Amp").unwrap());
        capture.id = 1;
        capture.model = Some("daw:model/Granophyre.nam".into());
        let mut cab = daw_core::FxSlot::builtin(daw_core::Builtin::new("Cab").unwrap());
        cab.id = 2;
        amp.fx = vec![capture, cab];
        let id = di.id;
        let index = self.project.tracks.len();
        self.edit("Insert guitar DI and amp", Edit::Batch(vec![
            Edit::InsertTrack { index, track: Box::new(di) },
            Edit::InsertTrack { index: index + 1, track: Box::new(amp) },
        ]));
        self.select_tracks(&[id]);
        self.notice = Some("DI armed on input 1. Check input and level before enabling monitoring. Auto Edit uses your recording settings.".into());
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
    fn guitar_template_routes_dry_audio_once() {
        let mut s = State::new();
        let n = s.project.tracks.len();
        s.guitar_template();
        let di = &s.project.tracks[n];
        let amp = &s.project.tracks[n+1];
        assert!(di.armed && !di.monitor && !di.parent_send && di.fx.is_empty());
        assert_eq!(di.sends.len(), 1);
        assert_eq!(di.sends[0].to, amp.id);
        assert!(!di.sends[0].mute && di.sends[0].level_db == 0.0);
        assert!(amp.parent_send && !amp.armed && amp.fx.len() == 2);
        s.undo();
        assert_eq!(s.project.tracks.len(), n);
    }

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
