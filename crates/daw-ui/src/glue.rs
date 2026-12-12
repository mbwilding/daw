//! Gluing picked items, as Reaper's "Glue items": MIDI merges at once, audio renders to new
//! files on a thread, then every glued item goes in as one step.

use crate::app::State;
use daw_core::glue::{self, Group};
use daw_core::{Edit, Item, ItemId};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Where a single item rendered to a new file goes: a new take on it, or a copy of it on a
/// track at a position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RenderTo {
    Take,
    Copy(daw_core::TrackId, f64),
}

pub struct Gluing {
    /// The groups that are rendering, each with the file it renders to.
    audio: Vec<(Group, PathBuf)>,
    /// A lone item rendering to a new file, put in as this says rather than glued.
    to: Option<RenderTo>,
    /// Merged MIDI, put in along with the audio.
    midi: Vec<(Group, Item)>,
    /// Every glued item as it was, to tell whether it changed meanwhile.
    before: Vec<Item>,
    done: Receiver<Result<(), String>>,
}

impl State {
    /// Glue the picked items that touch or overlap on each track.
    pub fn glue_items(&mut self) {
        if let Err(e) = self.try_glue() {
            self.notice = Some(e);
        }
    }

    /// Render item `r` to a new file as it sounds, without its track's effects or fader, as
    /// REAPER's "Render item to new file", then put it where `to` says.
    pub fn render_item(&mut self, r: crate::media::ItemRef, to: RenderTo) {
        let Some(item) = self.item(r) else { return };
        if item.audio_path().is_none() && item.click_source().is_none() {
            self.notice = Some("Render item to new file works on audio items".into());
            return;
        }
        let group = Group { track: r.track, items: vec![item.id], start: item.position, end: item.end(), midi: false };
        if let Err(e) = self.render_groups(vec![group], Vec::new(), Some(to), "rendered") {
            self.notice = Some(e);
        }
    }

    fn try_glue(&mut self) -> Result<(), String> {
        if self.gluing.is_some() {
            return Err("Items are already gluing".into());
        }
        let groups = glue::groups(&self.project, &self.picked_items);
        if groups.is_empty() {
            return Err("Pick two or more items that touch or overlap on a track to glue them".into());
        }
        let (midi, audio): (Vec<Group>, Vec<Group>) = groups.into_iter().partition(|g| g.midi);
        let midi: Vec<(Group, Item)> = midi.into_iter().filter_map(|g| glue::merge_midi(&self.project, &g).map(|i| (g, i))).collect();
        if audio.is_empty() {
            self.put_glued(midi);
            return Ok(());
        }
        self.render_groups(audio, midi, None, "glued")
    }

    /// Render each of `audio` to a new file on a thread, named `what`, to go in with `midi`.
    fn render_groups(&mut self, audio: Vec<Group>, midi: Vec<(Group, Item)>, to: Option<RenderTo>, what: &str) -> Result<(), String> {
        if self.gluing.is_some() {
            return Err("Items are already rendering".into());
        }
        let dir = self.record_dir();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let mut jobs = Vec::new();
        let mut renders = Vec::new();
        for (k, g) in audio.into_iter().enumerate() {
            let mut source = glue::audio_source(&self.project, &g).ok_or("No such track")?;
            if to == Some(RenderTo::Take) {
                for i in source.tracks.iter_mut().flat_map(|t| t.items.iter_mut()) {
                    (i.fade_in, i.fade_out, i.gain_db) = (0.0, 0.0, 0.0);
                }
            }
            let name = crate::freeze::file_name(self.project.track(g.track).map_or("", |t| t.name.as_str()));
            let path = dir.join(format!("{name} {what} {stamp}-{k}.wav"));
            renders.push((source, (g.start, g.end), path.clone()));
            jobs.push((g, path));
        }
        let clips = self.clips_for(renders.iter().map(|r| &r.0)).map_err(|p| format!("{} is still loading; try again once it's ready", p[0].display()))?;
        let (catalog, rate) = (self.catalog.clone(), self.media.rate());
        let done = self.on_thread("glue", move || {
            for (project, span, path) in renders {
                let out = daw_engine::render_range(&project, rate, &catalog, |p| clips.get(p).cloned(), span, 0.0, |_| {});
                let frames = (((span.1 - span.0) * rate as f64).round() as usize).min(out.len() / 2);
                path.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| e.to_string())?;
                daw_media::write_wav(&path, rate, &out[..frames * 2], daw_media::WavFormat::Float32).map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
        let ids: Vec<ItemId> = jobs.iter().map(|j| &j.0).chain(midi.iter().map(|m| &m.0)).flat_map(|g| g.items.iter().copied()).collect();
        let before = ids.iter().filter_map(|&id| self.project.find_item(id)).filter_map(|(t, k)| self.project.track(t)?.items.get(k).cloned()).collect();
        self.gluing = Some(Gluing { audio: jobs, midi, before, done, to });
        self.notice = Some(if to.is_some() { "Rendering…" } else { "Gluing…" }.into());
        Ok(())
    }

    /// Put the glued items in place of what they were made of, and pick them.
    fn put_glued(&mut self, mut glued: Vec<(Group, Item)>) {
        for (_, item) in &mut glued {
            item.set_looped(self.settings.loop_defaults.glued, &self.project.tempo);
        }
        let first = self.project.next_id;
        let Some(edit) = Edit::glue(&self.project, glued) else { return };
        self.edit("Glue items", edit);
        let made: Vec<ItemId> = self.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id)).filter(|id| id.0 >= first && daw_core::sync::peer_of(id.0) == daw_core::sync::peer_of(first)).collect();
        self.item = made.last().and_then(|&id| self.project.find_item(id)).map(|(track, index)| crate::media::ItemRef { track, index });
        self.picked_items = if made.len() > 1 { made } else { Vec::new() };
    }

    /// Put an item rendered alone where `to` says: a new take, playing, or a copy.
    fn put_rendered(&mut self, group: &Group, path: PathBuf, to: RenderTo) {
        let Some((track, index)) = group.items.first().and_then(|&id| self.project.find_item(id)) else { return };
        let r = crate::media::ItemRef { track, index };
        self.media.request(&path);
        match to {
            RenderTo::Take => {
                self.change_item("Render item to new take", r, |i| {
                    i.takes.push(daw_core::Take::audio(path));
                    i.active_take = i.takes.len() - 1;
                    (i.offset, i.rate, i.pitch, i.stretch, i.reversed, i.looped) = (0.0, 1.0, 0.0, Vec::new(), None, false);
                    i.channels = daw_core::ChannelMode::Normal;
                });
                self.notice = Some("Rendered the item to a new take".into());
            }
            RenderTo::Copy(to, at) => {
                let mut item = glue::rendered(&self.project, group, path);
                item.position = at.max(0.0);
                if let Some(old) = self.item(r) {
                    (item.fade_in, item.fade_out, item.fade_in_shape, item.fade_out_shape, item.lane) = (0.0, 0.0, old.fade_in_shape, old.fade_out_shape, old.lane);
                }
                let Some(t) = self.project.track(to) else { return };
                let index = t.items.iter().position(|i| i.position > item.position).unwrap_or(t.items.len());
                self.edit("Render item to new file", Edit::InsertItem { track: to, index, item: Box::new(item) });
                self.item = Some(crate::media::ItemRef { track: to, index });
                self.selected = Some(to);
                self.notice = Some("Rendered the item to a new file".into());
            }
        }
    }

    /// Put finished glue renders in place. Returns whether they finished.
    pub fn glue_poll(&mut self) -> bool {
        let Some(g) = &self.gluing else { return false };
        let result = match g.done.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("Render worker stopped".into()),
        };
        let Some(g) = self.gluing.take() else { return false };
        if let Err(e) = result {
            self.notice = Some(format!("Couldn't glue: {e}"));
            return true;
        }
        let same = g.before.iter().all(|was| self.project.find_item(was.id).and_then(|(t, k)| self.project.track(t)?.items.get(k)) == Some(was));
        if !same {
            self.notice = Some("The items changed while they were gluing; glue them again".into());
            return true;
        }
        if let (Some(to), Some((group, path))) = (g.to, g.audio.first()) {
            self.put_rendered(group, path.clone(), to);
            return true;
        }
        let mut glued: Vec<(Group, Item)> = g.audio.into_iter().map(|(group, path)| {
            let item = glue::rendered(&self.project, &group, path);
            (group, item)
        }).collect();
        glued.extend(g.midi);
        self.put_glued(glued);
        self.notice = Some("Glued items".into());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ItemRef;

    #[test]
    fn picked_audio_glues_to_a_render_of_itself_and_undoes() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.path = Some(daw_core::scratch::path("daw-glue").join("Song.daw"));
        let track = s.project.tracks[0].id;
        let path = s.project.tracks[0].items[0].audio_path().unwrap().to_path_buf();
        let mut a = Item::audio(&path, 0.0, 1.0);
        a.gain_db = -6.0;
        let mut b = Item::audio(&path, 1.0, 1.0);
        b.offset = 0.5;
        let lone = Item::audio(&path, 4.0, 1.0);
        s.edit("Items", Edit::SetItems { track, items: vec![a, b, lone] });
        let rate = s.media.rate();
        let (mut pair, _, _) = daw_core::freeze::alone(&s.project, track).unwrap();
        pair.tracks[0].items.truncate(2);
        pair.tracks[0].fx.clear();
        let heard = daw_engine::render_range(&pair, rate, &s.catalog, |p| s.media.get(p), (0.0, 2.0), 0.0, |_| {});

        let at = |k| ItemRef { track, index: k };
        s.click_item(at(0), rune_ui::Mods::default());
        s.click_item(at(1), rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        s.click_item(at(2), rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::GlueItems);
        let started = std::time::Instant::now();
        while !s.glue_poll() {
            assert!(started.elapsed().as_secs() < 30, "the glue finishes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let items = &s.project.track(track).unwrap().items;
        assert_eq!(items.len(), 2, "the touching pair is one item, the lone one stays: {items:?}");
        let glued = items.iter().find(|i| i.position == 0.0).unwrap();
        assert!((glued.length - 2.0).abs() < 1e-9);
        let file = glued.audio_path().unwrap().to_path_buf();
        assert!(file.starts_with(s.path.as_ref().unwrap().parent().unwrap().join("Audio")));
        assert_eq!(s.history.undo_label(), Some("Glue items"));
        let clip = daw_media::load(&file, rate, None).expect("the glued file loads");
        assert_eq!(clip.frames(), 2 * rate as usize);
        let worst = (0..clip.frames()).filter_map(|k| Some((k, clip.frame(k)?))).fold(0.0f32, |m, (k, f)| m.max((f[0] - heard[2 * k]).abs()).max((f[1] - heard[2 * k + 1]).abs()));
        assert!(worst < 1e-4, "the glued file sounds as the items did, off by {worst}");
        assert!(heard.iter().any(|v| v.abs() > 0.01));

        s.undo();
        assert_eq!(s.project.track(track).unwrap().items.len(), 3);
        let _ = std::fs::remove_dir_all(s.path.as_ref().unwrap().parent().unwrap());
    }

    #[test]
    fn an_item_renders_to_a_new_take_or_a_copy_elsewhere() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.path = Some(daw_core::scratch::path("daw-render-item").join("Song.daw"));
        let (track, other) = (s.project.tracks[0].id, s.project.tracks[1].id);
        let path = s.project.tracks[0].items[0].audio_path().unwrap().to_path_buf();
        let mut a = Item::audio(&path, 1.0, 1.0);
        a.offset = 0.25;
        s.edit("Items", Edit::SetItems { track, items: vec![a] });
        let r = ItemRef { track, index: 0 };
        let wait = |s: &mut State| {
            let started = std::time::Instant::now();
            while !s.glue_poll() {
                assert!(started.elapsed().as_secs() < 30, "the render finishes");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        s.item = Some(r);
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::parse("item-render").unwrap());
        wait(&mut s);
        let i = s.item(r).unwrap();
        assert_eq!((i.takes.len(), i.active_take, i.offset, i.position), (2, 1, 0.0, 1.0), "a new take, playing, from its start");
        let file = i.audio_path().unwrap().to_path_buf();
        assert_eq!(daw_media::load(&file, s.media.rate(), None).expect("the render loads").frames(), s.media.rate() as usize);
        assert_eq!(s.history.undo_label(), Some("Render item to new take"));
        s.undo();
        s.render_item(r, RenderTo::Copy(other, 3.0));
        wait(&mut s);
        assert_eq!(s.project.track(track).unwrap().items.len(), 1, "the item stays");
        let copy = s.project.track(other).unwrap().items.iter().find(|i| i.position == 3.0).expect("a copy where it was dropped");
        assert!(copy.audio_path().is_some_and(|p| p != path) && (copy.length - 1.0).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(s.path.as_ref().unwrap().parent().unwrap());
    }

    #[test]
    fn picked_midi_glues_at_once() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let track = s.project.tracks[0].id;
        let note = |start| daw_core::Note { start, length: 0.5, pitch: 60, velocity: 100, id: 0, muted: false, channel: 0 };
        s.edit("Items", Edit::SetItems { track, items: vec![Item::midi(0.0, 1.0, vec![note(0.0)]), Item::midi(0.5, 1.0, vec![note(0.0)])] });
        s.click_item(ItemRef { track, index: 0 }, rune_ui::Mods::default());
        s.click_item(ItemRef { track, index: 1 }, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::GlueItems);
        assert!(s.gluing.is_none());
        let items = &s.project.track(track).unwrap().items;
        assert_eq!(items.len(), 1);
        let starts: Vec<f64> = items[0].notes().unwrap().iter().map(|n| n.start).collect();
        assert_eq!(starts, [0.0, 1.0]);
        assert_eq!((items[0].position, items[0].length), (0.0, 1.5));
    }
}
