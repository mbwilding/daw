//! Audio files in the project: loading, placing, previewing, and item edits.

use crate::app::State;
use daw_core::ripple::Gap;
use daw_core::{Edit, Item, Rgb, Take, TrackId};
use daw_media::{Status, is_audio, is_image};
use daw_midi::smf::is_midi;
use std::path::{Path, PathBuf};

/// Decoded audio by the path or key the engine asks for it under.
pub(crate) type Clips = std::collections::HashMap<PathBuf, std::sync::Arc<daw_media::Clip>>;

/// Files being dragged from the browser.
#[derive(Clone, Debug)]
pub struct MediaDrag(pub Vec<PathBuf>);

/// How long an image is when it's dropped on the timeline, in seconds.
pub const IMAGE_SECS: f64 = 5.0;

/// Whether a file can go on the timeline.
pub fn placeable(path: &Path) -> bool {
    is_audio(path) || is_image(path) || is_midi(path)
}

/// Whether a file dropped on the arrange view does something: media goes on the timeline and
/// a project opens.
pub fn droppable(path: &Path) -> bool {
    placeable(path) || daw_core::file::is_project(path)
}

/// Where the render of the sub-project `proxy` stands for is cached: named for the project's
/// path and when it last changed, so an edited sub-project renders again.
fn subproject_cache(proxy: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let rpp = daw_core::rpp::proxy_of(proxy)?;
    let changed = std::fs::metadata(&rpp).and_then(|m| m.modified()).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&rpp, changed).hash(&mut h);
    Some(crate::dirs::cache()?.join("subprojects").join(format!("{:016x}.wav", h.finish())))
}

/// The sound of the sub-project `proxy` stands for: the render cached at `cached`, or a new
/// one, kept there.
fn subproject_clip(proxy: &Path, rate: u32, catalog: &daw_engine::daw_host::Catalog, cached: Option<&Path>) -> Result<std::sync::Arc<daw_media::Clip>, String> {
    if let Some(c) = cached.filter(|c| c.is_file())
        && let Ok(mut clip) = daw_media::decode(c, rate)
    {
        clip.path = proxy.to_path_buf();
        return Ok(std::sync::Arc::new(clip));
    }
    let audio = daw_engine::subproject(proxy, rate, catalog)?;
    if let Some(c) = cached {
        let kept = c.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| e.to_string()).and_then(|()| daw_media::write_wav(c, rate, &audio, daw_media::WavFormat::Float32).map_err(|e| e.to_string()));
        if let Err(e) = kept {
            log::warn!("{}: {e}", c.display());
        }
    }
    Ok(std::sync::Arc::new(daw_engine::interleaved_clip(proxy, rate, &audio)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ItemRef {
    pub track: TrackId,
    pub index: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragMode {
    Move,
    TrimStart,
    TrimEnd,
    FadeIn,
    FadeOut,
    /// A stretch marker, by its index.
    Marker(usize),
    /// The rate of the stretch before a stretch marker, dragged at the marker's top.
    Rate(usize),
    /// Where the item's fade in crosses the fade out of the item before it.
    Xfade,
    /// One of the playing take's markers, by its index.
    TakeMarker(usize),
}

/// An item being dragged, with pointer travel in points.
#[derive(Clone, Copy, Debug)]
pub struct ItemDrag {
    pub item: ItemRef,
    pub mode: DragMode,
    /// What the keys held make of it.
    pub act: crate::mouse::Act,
    pub dx: f32,
    pub dy: f32,
}

/// A file waiting to load before it goes on a track. `None` makes a new track.
#[derive(Clone, Debug)]
pub struct Pending {
    pub path: PathBuf,
    pub track: Option<TrackId>,
    pub position: f64,
}

/// MIDI import options presented when dropping a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct MidiOptions {
    /// Take the file's tempo map and time signatures from where it lands.
    pub tempo: bool,
    /// Add the file's markers as project markers.
    pub markers: bool,
    /// Put each of the file's tracks (and channels) on a track of its own, rather than all in one item.
    pub split: bool,
}

impl Default for MidiOptions {
    fn default() -> Self {
        Self { tempo: true, markers: true, split: true }
    }
}

/// A MIDI file read and waiting for the import dialog.
#[derive(Clone, Debug)]
pub struct MidiImport {
    pub pending: Pending,
    pub smf: daw_midi::smf::Smf,
    pub options: MidiOptions,
}

impl MidiImport {
    /// Whether there's anything to ask: a tempo map, markers or more than one track.
    pub fn asks(&self) -> bool {
        self.smf.tempo.is_some() || !self.smf.markers.is_empty() || self.smf.parts.len() > 1
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

impl State {
    /// Place audio, video, image and MIDI files at `position`: the first on `track` if given and
    /// each subsequent file on the next track, adding tracks as needed. Images and MIDI load immediately. Other files load once their length is
    /// known, from the file's header when it has one.
    /// Files dropped on the arrange view: a project among them opens, otherwise the media goes
    /// on `track` at `position`.
    pub fn drop_files(&mut self, paths: &[PathBuf], track: Option<TrackId>, position: f64) {
        match paths.iter().find(|p| daw_core::file::is_project(p)) {
            Some(project) => self.open_path(project),
            None => self.add_media(paths, track, position),
        }
    }

    pub fn add_media(&mut self, paths: &[PathBuf], track: Option<TrackId>, position: f64) {
        self.import_media(paths, track, position, None);
    }

    /// [`State::add_media`], with MIDI files brought in as `midi` says, or as the MIDI import
    /// dialog asks when it's `None` and the file has a tempo map, markers or several tracks.
    pub fn import_media(&mut self, paths: &[PathBuf], track: Option<TrackId>, position: f64, midi: Option<MidiOptions>) {
        let rows = crate::views::shown(&self.project);
        let mut below = track.and_then(|id| rows.iter().position(|&r| r == id)).map(|k| rows[k..].iter().copied());
        for path in paths {
            if !placeable(path) {
                self.notice = Some(format!("{} isn't an audio, video, image or MIDI file", path.display()));
                continue;
            }
            let on = below.as_mut().and_then(Iterator::next);
            let p = Pending { path: path.clone(), track: on, position: position.max(0.0) };
            if is_midi(path) {
                self.read_midi(p, midi);
                continue;
            }
            if is_image(path) {
                self.place(p, IMAGE_SECS);
                continue;
            }
            self.media.request(path);
            self.pending.push(p);
        }
        self.resolve_pending();
    }

    /// Choose files to insert at the edit cursor on the selected track.
    pub fn insert_media(&mut self, tx: &mut rune_ui::Tx) {
        let all = daw_media::AUDIO_EXTENSIONS.iter().chain(&daw_media::IMAGE_EXTENSIONS).chain(&daw_midi::smf::EXTENSIONS);
        let options = rune_ui::FileDialogOptions {
            title: "Insert media files".into(),
            directory: self.browser.dir.clone(),
            filters: vec![("Media".into(), all.map(|e| e.to_string()).collect())],
            ..rune_ui::FileDialogOptions::default()
        };
        tx.open_files(options, |s: &mut State, r, _| match r {
            Ok(Some(paths)) => s.add_media(&paths, s.selected, s.cursor),
            Ok(None) => {}
            Err(e) => s.notice = Some(format!("Couldn't show the file dialog: {e}")),
        });
    }

    /// Ask the media pool again for files waiting to be placed, after it was replaced.
    pub fn requeue_pending(&mut self) {
        for p in &self.pending {
            self.media.request(&p.path);
        }
    }

    pub fn resolve_pending(&mut self) {
        for p in std::mem::take(&mut self.pending) {
            match (self.media.status(&p.path), self.media.length(&p.path)) {
                (Some(Status::Failed(e)), _) => self.notice = Some(format!("Could not load {}: {e}", stem(&p.path))),
                (_, Some(length)) => self.place(p, length),
                _ => self.pending.push(p),
            }
        }
    }

    fn place(&mut self, p: Pending, length: f64) {
        let item = if is_image(&p.path) { Item::image(&p.path, p.position, length) } else { Item { looped: self.settings.loop_defaults.imported, ..Item::audio(&p.path, p.position, length) } };
        self.insert_items("Add media", p.track, vec![(stem(&p.path), Vec::new(), item)], Vec::new());
    }

    /// Read a MIDI file and bring it in as `options` say, or ask how when there's a choice.
    fn read_midi(&mut self, p: Pending, options: Option<MidiOptions>) {
        let read = std::fs::read(&p.path).map_err(|e| e.to_string()).and_then(|b| daw_midi::smf::read(&b, &stem(&p.path)));
        let smf = match read {
            Ok(smf) => smf,
            Err(e) => {
                self.notice = Some(format!("Could not load {}: {e}", stem(&p.path)));
                return;
            }
        };
        let import = MidiImport { pending: p, smf, options: options.unwrap_or_default() };
        if options.is_some() || !import.asks() {
            self.place_midi(import);
        } else {
            self.midi_imports.push_back(import);
        }
    }

    /// Bring in the MIDI file the import dialog shows, as it's set.
    pub fn confirm_midi_import(&mut self) {
        if let Some(import) = self.midi_imports.pop_front() {
            self.place_midi(import);
        }
    }

    /// A MIDI file's tracks as MIDI items, with its tempo map and markers if asked: the first
    /// item on the pending track if given, each other on a new track named after it.
    fn place_midi(&mut self, import: MidiImport) {
        let MidiImport { pending: p, smf, options } = import;
        let mut steps = Vec::new();
        let at = self.project.tempo.qn_at(p.position);
        let tempo = match smf.tempo.as_ref().filter(|_| options.tempo) {
            Some(file) => {
                let tempo = daw_midi::smf::splice_tempo(&self.project.tempo, at, file);
                steps.push(Edit::SetTempo { tempo: Box::new(tempo.clone()), retime: false });
                tempo
            }
            None => self.project.tempo.clone(),
        };
        let at = tempo.qn_at(p.position);
        let length = tempo.secs_at(at + smf.length) - p.position;
        if options.markers && !smf.markers.is_empty() {
            let mut markers = self.project.markers.clone();
            markers.extend(smf.markers.iter().map(|(qn, name)| daw_core::Marker::new(tempo.secs_at(at + qn), name.clone())));
            markers.sort_by(|a, b| a.position.total_cmp(&b.position));
            steps.push(Edit::SetMarkers { markers });
        }
        let mut parts = smf.parts;
        if !options.split && parts.len() > 1 {
            let mut all = parts.remove(0);
            for part in parts.drain(..) {
                all.notes.extend(part.notes);
                all.cc.extend(part.cc);
                all.text.extend(part.text);
                all.names.extend(part.names);
            }
            all.notes.sort_by(|a, b| a.start.total_cmp(&b.start));
            all.cc.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            daw_core::midi_text::sort(&mut all.text);
            daw_core::note_names::tidy(&mut all.names);
            all.name = stem(&p.path);
            parts.push(all);
        }
        let items = parts
            .into_iter()
            .map(|part| {
                let mut item = Item::midi(p.position, length, part.notes);
                if let Some(take) = item.takes.first_mut() {
                    take.name.clone_from(&part.name);
                    if let daw_core::Source::Midi { cc, text, .. } = &mut take.source {
                        *cc = part.cc;
                        *text = part.text;
                    }
                }
                item.set_looped(self.settings.loop_defaults.imported, &self.project.tempo);
                (part.name, part.names, item)
            })
            .collect();
        self.insert_items("Add MIDI file", p.track, items, steps);
    }

    /// Put `items` in as one undo step after `steps`: the first on `track` if it's there, each
    /// other on a new track with its name and note names, after the selected track. Selects
    /// the last.
    fn insert_items(&mut self, label: &str, track: Option<TrackId>, items: Vec<(String, Vec<daw_core::note_names::NoteName>, Item)>, mut steps: Vec<Edit>) {
        let mut at = self.selected.and_then(|id| self.project.index_of(id)).map_or(self.project.tracks.len(), |i| i + 1);
        let mut on = track.filter(|&id| self.project.track(id).is_some());
        let mut last = None;
        let mut added = 0;
        let mut gaps = Vec::new();
        for (name, names, item) in items {
            let (track, index) = match on.take() {
                Some(id) => {
                    gaps.push((id, Some(item.lane), Gap::Shift { at: item.position, by: item.length }));
                    if !names.is_empty() {
                        steps.push(Edit::NoteNames { id, names });
                    }
                    (id, self.project.track(id).map_or(0, |t| t.items.len()))
                }
                None => {
                    let mut t = self.fresh_track(added);
                    t.name = name;
                    t.note_names = names;
                    t.fx = self.default_track_fx();
                    let id = t.id;
                    steps.push(Edit::InsertTrack { index: at, track: Box::new(t) });
                    at += 1;
                    added += 1;
                    (id, 0)
                }
            };
            steps.push(Edit::InsertItem { track, index, item: Box::new(item) });
            last = Some(ItemRef { track, index });
        }
        let Some(last) = last else { return };
        self.ripple_edit(label, Edit::Batch(steps), &gaps, &[]);
        self.selected = Some(last.track);
        self.item = Some(last);
    }

    pub fn item(&self, r: ItemRef) -> Option<&Item> {
        self.project.track(r.track)?.items.get(r.index)
    }

    /// Copy the item to right after itself; a pooled copy of MIDI stays linked to the original.
    pub fn duplicate_item(&mut self, r: ItemRef, pooled: bool) {
        if let Some(edit) = Edit::duplicate(&self.project, r.track, r.index, pooled) {
            let Some((end, length, lane)) = self.item(r).map(|i| (i.end(), i.length, i.lane)) else { return };
            let uncolored = self.item(r).is_some_and(|i| i.notes().is_some() && i.color.is_none() && i.take().is_some_and(|t| t.color.is_none()));
            let depth = self.history.depth();
            self.ripple_edit(if pooled { "Duplicate pooled" } else { "Duplicate item" }, edit, &[(r.track, Some(lane), Gap::Shift { at: end, by: length })], &[]);
            self.item = self.project.track(r.track).and_then(|t| t.items.iter().position(|i| (i.position - end).abs() < 1e-9)).map(|index| ItemRef { track: r.track, index });
            // Give items sharing pooled MIDI the same color so they are easy to spot.
            if pooled && uncolored && self.settings.tint.pooled {
                let pool = self.item(r).and_then(|i| i.pool());
                let ids: Vec<daw_core::ItemId> = self.project.tracks.iter().flat_map(|t| t.items.iter()).filter(|i| pool.is_some() && i.pool() == pool).map(|i| i.id).collect();
                let c = self.random_color();
                self.set_color(&crate::color::Target::Items(ids), Some(c));
                self.history.squash(depth, "Duplicate pooled");
            }
        }
    }

    pub fn delete_item(&mut self, r: ItemRef) {
        let Some(id) = self.item(r).map(|i| i.id) else { return };
        let ids = self.grouped_items(&[id]);
        if let Some(edit) = Edit::remove_items(&self.project, &ids) {
            let gaps = daw_core::ripple::cuts(&self.project, &ids);
            self.ripple_edit("Delete item", edit, &gaps, &[]);
            self.item = None;
        }
    }

    pub fn toggle_item_mute(&mut self, r: ItemRef) {
        let Some(muted) = self.item(r).map(|i| !i.muted) else { return };
        self.change_item(if muted { "Mute item" } else { "Unmute item" }, r, |i| i.muted = muted);
    }

    /// Toggle source looping for all selected items if `r` is selected.
    /// Otherwise toggle only `r`.
    pub fn toggle_item_loop(&mut self, r: ItemRef) {
        let picked = self.selected_items();
        let refs = if picked.contains(&r) { picked } else { vec![r] };
        let tempo = self.project.tempo.clone();
        self.change_items("Loop item source", &refs, |i| i.set_looped(!i.looped, &tempo));
    }

    /// Use the audible section of each selected audio file as the loop source.
    /// Looping then repeats just that section.
    pub fn loop_item_sections(&mut self) {
        let refs: Vec<ItemRef> = self.selected_items().into_iter().filter(|&r| self.item(r).is_some_and(|i| i.audio_path().is_some())).collect();
        let secs: Vec<Option<f64>> = refs.iter().map(|&r| self.item(r).and_then(|i| i.source_key()).and_then(|k| self.media.get(&k)).map(|c| c.secs())).collect();
        let mut failed = 0;
        let mut edits = Vec::new();
        for (&r, secs) in refs.iter().zip(secs) {
            let Some(mut item) = self.item(r).cloned() else { continue };
            if secs.is_some_and(|s| item.loop_section(s)) {
                edits.extend(self.item_edit(r, item));
            } else {
                failed += 1;
            }
        }
        if !edits.is_empty() {
            self.edit("Loop section of item source", Edit::Batch(edits));
        }
        if failed > 0 {
            self.notice = Some(format!("Loop section failed for {failed} of {} items: it works on audio that isn't stretched, once it's loaded", refs.len()));
        }
    }

    /// Change each of `refs` with `f` as one undo step.
    pub fn change_items(&mut self, label: &str, refs: &[ItemRef], f: impl Fn(&mut Item)) {
        let list: Vec<(ItemRef, Item)> = refs
            .iter()
            .filter_map(|&r| {
                let before = self.item(r)?;
                let mut item = before.clone();
                f(&mut item);
                (item != *before).then_some((r, item))
            })
            .collect();
        self.set_items(label, list);
    }

    /// Set each item of `list` as one undo step, each edit made against the project as the ones
    /// before left it, so pooled MIDI among them stays in step.
    pub fn set_items(&mut self, label: &str, list: Vec<(ItemRef, Item)>) {
        let mut scratch = self.project.clone();
        let mut edits = Vec::new();
        for (r, item) in list {
            let Some(e) = Edit::set_item(&scratch, r.track, r.index, item) else { continue };
            if e.clone().apply(&mut scratch).is_ok() {
                edits.push(e);
            }
        }
        match edits.len() {
            0 => {}
            1 => self.edit(label, edits.remove(0)),
            _ => self.edit(label, Edit::Batch(edits)),
        }
    }

    /// Play item `r` backwards, or forwards again, over the same stretch of its source.
    pub fn reverse_item(&mut self, r: ItemRef) {
        let Some(item) = self.item(r) else { return };
        let Some(secs) = item.audio_path().and_then(|p| self.media.get(p)).map(|c| c.frames() as f64 / c.rate.max(1) as f64).or(item.reversed) else {
            self.notice = Some("The item's audio isn't loaded yet".into());
            return;
        };
        self.change_item("Reverse item", r, |i| i.reverse(secs));
    }

    /// Edit item `r`'s name, its playing take's, in its title bar.
    pub fn start_item_rename(&mut self, r: ItemRef, tx: &mut rune_ui::Tx) {
        if let Some(name) = self.item(r).and_then(|i| i.take()).map(|t| t.name.clone()) {
            self.item = Some(r);
            self.rename = rune_ui::TextEdit::new(name);
            self.renaming_item = Some(r);
            tx.focus("rename-item", false);
        }
    }

    pub fn finish_item_rename(&mut self) {
        if let Some(r) = self.renaming_item.take() {
            let name = self.rename.text.trim().to_string();
            if self.item(r).and_then(|i| i.take()).is_some_and(|t| t.name != name) {
                self.change_item("Rename item", r, |i| {
                    if let Some(t) = i.takes.get_mut(i.active_take) {
                        t.name = name;
                    }
                });
            }
        }
    }

    /// How many channels item `r`'s audio file has, or 0 while it loads or for MIDI.
    pub fn source_channels(&self, r: ItemRef) -> usize {
        self.item(r).and_then(Item::audio_path).and_then(|p| self.media.get(p)).map_or(0, |c| c.source_channels)
    }

    /// Split each audio channel of item `r` onto a separate mono track in
    /// a folder under its own, with the item itself muted. Returns the new tracks.
    pub fn explode_channels(&mut self, r: ItemRef) -> Result<Vec<daw_core::TrackId>, String> {
        let item = self.item(r).ok_or("no item there")?.clone();
        item.audio_path().ok_or("not an audio item")?;
        let channels = self.source_channels(r);
        if channels < 2 {
            return Err(if channels == 0 { "its audio is still loading".into() } else { "its audio has one channel".into() });
        }
        let at = self.project.index_of(r.track).ok_or("no track there")?;
        let name = self.project.tracks[at].name.clone();
        let color = self.project.tracks[at].color;
        let under = |p: &daw_core::Project, mut id: Option<daw_core::TrackId>| {
            let mut guard = 0;
            while let Some(t) = id.and_then(|i| p.track(i)) {
                if t.parent == Some(r.track) {
                    return true;
                }
                id = t.parent;
                guard += 1;
                if guard > p.tracks.len() {
                    break;
                }
            }
            false
        };
        let mut index = at + 1;
        while index < self.project.tracks.len() && under(&self.project, Some(self.project.tracks[index].id)) {
            index += 1;
        }
        let mut edits = Vec::new();
        let mut ids = Vec::new();
        for n in 0..channels {
            let mut track = self.fresh_track(n);
            track.name = format!("{name} ch {}", n + 1);
            track.color = color;
            track.parent = Some(r.track);
            track.mono = true;
            let mut one = item.clone();
            one.id = self.project.alloc_item();
            one.muted = false;
            one.channels = match n {
                0 => daw_core::ChannelMode::Left,
                1 => daw_core::ChannelMode::Right,
                n => daw_core::ChannelMode::Channel(n as u16),
            };
            track.items = vec![one];
            ids.push(track.id);
            edits.push(Edit::InsertTrack { index: index + n, track: Box::new(track) });
        }
        let mut muted = item;
        muted.muted = true;
        edits.push(Edit::SetItem { track: r.track, index: r.index, item: Box::new(muted) });
        self.edit("Explode multichannel audio", Edit::Batch(edits));
        Ok(ids)
    }

    pub fn explode_or_say(&mut self, r: ItemRef) {
        if let Err(e) = self.explode_channels(r) {
            self.notice = Some(format!("Can't explode: {e}"));
        }
    }

    pub fn change_item(&mut self, label: &str, r: ItemRef, f: impl FnOnce(&mut Item)) {
        if let Some(mut item) = self.item(r).cloned() {
            f(&mut item);
            self.set_item(label, r, item);
        }
    }

    /// Open item `r`'s audio in the external editor set in Preferences, or what the system
    /// opens the file with when none is set, as the "Open media item in external editor".
    pub fn open_external(&mut self, r: ItemRef, tx: &mut rune_ui::Tx) {
        let Some(path) = self.item(r).and_then(|i| i.audio_path()).map(std::path::Path::to_path_buf) else {
            self.notice = Some("Only audio items open in an external editor".into());
            return;
        };
        let opened = match self.settings.external_editor.clone() {
            Some(editor) => std::process::Command::new(&editor).arg(&path).spawn().map(drop).map_err(|e| format!("Couldn't start {}: {e}", editor.display())),
            None => tx.open_path(&path).map_err(|e| format!("Couldn't open {}: {e:?}", path.display())),
        };
        if let Err(e) = opened {
            self.notice = Some(e);
        }
    }

    /// Ask for the program audio items open in, as the external editor preference.
    pub fn pick_external_editor(&mut self, tx: &mut rune_ui::Tx) {
        let options = rune_ui::FileDialogOptions { title: "Choose an external editor".into(), ..rune_ui::FileDialogOptions::default() };
        tx.open_file(options, |s: &mut State, r, _| {
            if let Some(p) = s.chosen(r) {
                s.settings.external_editor = Some(p);
                s.save_settings();
            }
        });
    }

    /// The shape of item `r`'s fade out, or its fade in.
    pub fn set_fade_shape(&mut self, r: ItemRef, out: bool, shape: daw_core::FadeShape) {
        self.change_item("Fade shape", r, |i| if out { i.fade_out_shape = shape } else { i.fade_in_shape = shape });
    }

    /// Give item `r`'s fade the next shape in the list, or the one before it when `back`.
    pub fn step_fade_shape(&mut self, r: ItemRef, out: bool, back: bool) {
        use daw_core::FadeShape;
        let Some(i) = self.item(r) else { return };
        let now = if out { i.fade_out_shape } else { i.fade_in_shape };
        let k = FadeShape::ALL.iter().position(|&f| f == now).unwrap_or(0);
        let n = FadeShape::ALL.len();
        self.set_fade_shape(r, out, FadeShape::ALL[if back { (k + n - 1) % n } else { (k + 1) % n }]);
    }

    /// Take item `r`'s fade away.
    pub fn delete_fade(&mut self, r: ItemRef, out: bool) {
        self.change_item("Remove fade", r, |i| if out { i.fade_out = 0.0 } else { i.fade_in = 0.0 });
    }

    pub fn set_item_color(&mut self, r: ItemRef, color: Option<Rgb>) {
        self.change_item("Set item color", r, |i| i.color = color);
    }

    /// Play `take` for this item, or for the time selection's part of it.
    pub fn comp(&mut self, r: ItemRef, take: usize) {
        self.item = Some(r);
        let span = self.selection.unwrap_or((0.0, 0.0));
        if let Some(edit) = Edit::comp(&self.project, r.track, r.index, take, span) {
            self.edit("Comp", edit);
        }
    }

    pub fn set_take(&mut self, r: ItemRef, take: usize) {
        self.change_item("Switch take", r, |i| i.select_take(take.min(i.takes.len().saturating_sub(1))));
    }

    /// Add an audio file as a new take on an item and play it.
    pub fn add_take(&mut self, r: ItemRef, path: PathBuf) {
        self.media.request(&path);
        self.change_item("Add take", r, |i| {
            i.takes.push(Take::audio(path));
            i.active_take = i.takes.len() - 1;
        });
    }

    pub fn delete_take(&mut self, r: ItemRef) {
        self.change_item("Delete take", r, |i| {
            if i.takes.len() > 1 {
                let old = i.active_take;
                i.select_take(if old + 1 < i.takes.len() { old + 1 } else { old - 1 });
                i.takes.remove(old);
                i.active_take = old.min(i.takes.len() - 1);
            }
        });
    }

    /// Run a stretch command on an item: `cursor`, `transients`, `quantize`, `clear`,
    /// `preserve`, `rate-<rate>` or `pitch-<semitones>`.
    pub fn stretch_command(&mut self, r: ItemRef, what: &str) {
        if self.item(r).and_then(Item::audio_path).is_none() {
            self.notice = Some("Select an audio item to stretch".into());
            return;
        }
        match what {
            "cursor" => self.stretch_marker_at_cursor(r),
            "transients" => {
                if let Err(e) = self.stretch_at_transients(r, false) {
                    self.notice = Some(e);
                }
            }
            w if w.starts_with("tighten-") => {
                if let Err(e) = self.tighten(r, &w[8..]) { self.notice = Some(e); }
            }
            "quantize" => self.quantize_stretch(r),
            "guides" | "clear-guides" => {
                if let Err(e) = self.transient_guides(r, what == "guides") {
                    self.notice = Some(e);
                }
            }
            "clear" => self.change_item("Remove stretch markers", r, |i| i.stretch.clear()),
            "preserve" => self.change_item("Preserve pitch", r, |i| i.preserve_pitch = !i.preserve_pitch),
            w => {
                if let Some(rate) = w.strip_prefix("rate-").and_then(|v| v.parse::<f64>().ok()) {
                    self.change_item("Playback rate", r, |i| i.set_rate(rate));
                } else if let Some(semis) = w.strip_prefix("pitch-").and_then(|v| v.parse::<f64>().ok()) {
                    self.change_item("Pitch", r, |i| i.pitch = semis.clamp(-48.0, 48.0));
                }
            }
        }
    }

    fn stretch_marker_at_cursor(&mut self, r: ItemRef) {
        self.stretch_marker_at(r, self.cursor);
    }

    /// Pin item `r` with a stretch marker at `at` seconds on the timeline.
    pub fn stretch_marker_at(&mut self, r: ItemRef, at: f64) {
        let Some(item) = self.item(r) else { return };
        if !(item.position < at && at < item.end()) {
            self.notice = Some("Put the edit cursor inside the item to add a stretch marker".into());
            return;
        }
        let pos = item.time_to_take(at);
        self.change_item("Add stretch marker", r, |i| {
            i.add_stretch_marker(pos);
        });
    }

    /// Play the stretch before marker `k` at the source's own speed again, rippling the rest.
    pub fn reset_stretch_rate(&mut self, r: ItemRef, k: usize) {
        let Some(item) = self.item(r) else { return };
        let Some(rate) = daw_core::stretch::rate_before(&item.stretch, k) else { return };
        let how = daw_core::RateEdit { ripple: true, ..Default::default() };
        let Some((markers, moved)) = daw_core::stretch::edit_rate_within(&item.stretch, k, 1.0 / rate, how) else { return };
        self.change_item("Reset stretch rate", r, |i| {
            i.stretch = markers;
            i.length = (i.length + moved).max(0.001);
        });
    }

    pub fn remove_stretch_marker(&mut self, r: ItemRef, k: usize) {
        self.change_item("Remove stretch marker", r, |i| {
            if k < i.stretch.len() {
                i.stretch.remove(k);
            }
            let gap = daw_core::stretch::MIN_GAP;
            let (a, b) = (i.offset, i.offset + i.length);
            if i.stretch.iter().all(|m| m.pos <= a + gap || m.pos >= b - gap) {
                i.stretch.clear();
            }
        });
    }

    /// Find the hits in an item's audio, as the transient detection settings say, and pin each
    /// with a stretch marker. Returns where they are on the timeline; a long item's are found
    /// on a thread unless `wait` is set, and pinned once they're in.
    pub fn stretch_at_transients(&mut self, r: ItemRef, wait: bool) -> Result<Vec<f64>, String> {
        let id = self.item(r).ok_or("no item there")?.id;
        let settings = self.settings.transients;
        let Some(found) = self.item_transients(id, settings, wait, crate::transients::Then::Stretch(id))? else { return Ok(Vec::new()) };
        self.pin_transients(r, &found.times)
    }

    /// Pin an item with a stretch marker at each of `times`, in seconds of its source, that
    /// falls inside it. Returns where they are on the timeline.
    pub fn pin_transients(&mut self, r: ItemRef, times: &[f64]) -> Result<Vec<f64>, String> {
        let item = self.item(r).ok_or("no item there")?.clone();
        let hits = crate::transients::take_positions(&item, times);
        if hits.is_empty() {
            self.notice = Some("No transients found in this item".into());
            return Ok(Vec::new());
        }
        let times = hits.iter().map(|&p| item.take_to_time(p)).collect();
        self.change_item("Stretch markers at transients", r, |i| {
            for p in hits {
                i.add_stretch_marker(p);
            }
        });
        Ok(times)
    }

    /// Move an item's stretch markers inside it onto the grid, stretching the audio to fit.
    fn quantize_stretch(&mut self, r: ItemRef) {
        let Some(item) = self.item(r) else { return };
        let gap = daw_core::stretch::MIN_GAP;
        let (a, b) = (item.offset + gap, item.offset + item.length - gap);
        let snap = |pos: f64| {
            if pos <= a || pos >= b {
                return pos;
            }
            let to = item.time_to_take(crate::views::arrange::grid_snap(self, item.take_to_time(pos)));
            if to > a && to < b { to } else { pos }
        };
        let markers = daw_core::stretch::quantize(&item.stretch, snap);
        if markers.len() == item.stretch.len() && markers.iter().zip(&item.stretch).all(|(x, y)| x == y) {
            self.notice = Some("The stretch markers are on the grid already".into());
            return;
        }
        self.change_item("Quantize stretch markers", r, |i| i.stretch = markers);
    }

    /// Replace an item after a trim, keeping it where it is, and make the same change to the
    /// items grouped with it.
    pub fn set_item(&mut self, label: &str, r: ItemRef, item: Item) {
        if let Some(edit) = self.item_edit(r, item) {
            self.edit(label, edit);
        }
    }

    fn item_edit(&self, r: ItemRef, item: Item) -> Option<Edit> {
        let old = self.item(r).filter(|old| **old != item)?;
        let mut edits = self.mirrored(old, &item);
        let edit = Edit::set_item(&self.project, r.track, r.index, item)?;
        if edits.is_empty() {
            return Some(edit);
        }
        edits.insert(0, edit);
        Some(Edit::Batch(edits))
    }

    /// `set_item` for a trim: with ripple editing set to follow item edges, a trimmed start
    /// keeps the item in place and what comes after the old end moves as far as the end did.
    pub fn trim_item(&mut self, r: ItemRef, mut item: Item) {
        let Some(old) = self.item(r) else { return };
        let id = old.id;
        let gap = daw_core::ripple::trim(&self.project.ripple, r.track, old, &mut item);
        let Some(edit) = self.item_edit(r, item) else { return };
        self.ripple_edit("Trim item", edit, gap.as_slice(), &[id]);
    }

    /// Item `r` dragged by an edge to become `item`, as the relative edge edit: the other
    /// selected items with an edge where the dragged one was move it as far, unless `act` ignores
    /// selection and grouping, when only `r` changes.
    pub fn trim_items(&mut self, r: ItemRef, act: crate::mouse::Act, start: bool, item: Item) {
        let label = if act.stretches() { "Stretch item" } else { "Trim item" };
        if act.alone() {
            return self.set_items(label, vec![(r, item)]);
        }
        let others = self.edge_companions(r, act, start, &item);
        if others.is_empty() {
            return self.trim_item(r, item);
        }
        self.set_items(label, std::iter::once((r, item)).chain(others).collect());
    }

    /// The other selected items an edge drag of item `r` to become `item` moves, as moved: those
    /// with an edge where the dragged one's was, unless `act` ignores selection and grouping.
    pub fn edge_companions(&self, r: ItemRef, act: crate::mouse::Act, start: bool, item: &Item) -> Vec<(ItemRef, Item)> {
        let Some(old) = self.item(r) else { return Vec::new() };
        if act.alone() {
            return Vec::new();
        }
        let edge = |i: &Item| if start { i.position } else { i.end() };
        let (from, to) = (edge(old), edge(item));
        let picked = self.selected_items();
        picked
            .iter()
            .filter(|&&o| o != r && picked.contains(&r))
            .filter_map(|&o| self.item(o).filter(|i| !i.locked && (edge(i) - from).abs() < 1e-6).map(|i| (o, crate::views::arrange::edge_moved(self, act, start, i, to))))
            .collect()
    }

    /// The other picked items' fades on the same side as item `r`'s, each changed by as much as
    /// `item` changes `r`'s, as the relative edge edit of a fade.
    pub fn fade_companions(&self, r: ItemRef, out: bool, item: &Item) -> Vec<(ItemRef, Item)> {
        let Some(old) = self.item(r) else { return Vec::new() };
        let fade = |i: &Item| if out { i.fade_out } else { i.fade_in };
        let by = fade(item) - fade(old);
        let picked = self.selected_items();
        if !picked.contains(&r) {
            return Vec::new();
        }
        picked
            .iter()
            .filter(|&&o| o != r)
            .filter_map(|&o| {
                let i = self.item(o).filter(|i| !i.locked)?;
                let mut next = i.clone();
                if out {
                    next.fade_out = (i.fade_out + by).clamp(0.0, (i.length - i.fade_in).max(0.0));
                } else {
                    next.fade_in = (i.fade_in + by).clamp(0.0, (i.length - i.fade_out).max(0.0));
                }
                Some((o, next))
            })
            .collect()
    }

    /// Put a copy of the item on `to` at `position`, unlinked from any pool.
    pub fn copy_item_to(&mut self, r: ItemRef, to: TrackId, position: f64) {
        let Some(mut copy) = self.item(r).cloned() else { return };
        copy.id = daw_core::ItemId(0);
        copy.position = position;
        if let Some(daw_core::Source::Midi { pool, .. }) = copy.takes.get_mut(copy.active_take).map(|t| &mut t.source) {
            *pool = None;
        }
        let Some(t) = self.project.track(to) else { return };
        let index = t.items.iter().position(|i| i.position > position).unwrap_or(t.items.len());
        let gap = (to, Some(copy.lane), Gap::Shift { at: position, by: copy.length });
        self.ripple_edit("Copy item", Edit::InsertItem { track: to, index, item: Box::new(copy) }, &[gap], &[]);
        self.item = Some(ItemRef { track: to, index });
        self.selected = Some(to);
    }

    pub fn move_item(&mut self, r: ItemRef, to: TrackId, position: f64) {
        let Some((id, lane, from)) = self.item(r).map(|i| (i.id, i.lane, i.position)) else { return };
        if let Some(edit) = Edit::move_item(&self.project, r.track, r.index, to, position) {
            let index = if r.track == to { r.index } else { self.project.track(to).map_or(0, |t| t.items.len()) };
            let shift = Gap::Shift { at: from, by: position - from };
            let mut gaps = vec![(r.track, Some(lane), shift.clone())];
            if to != r.track {
                gaps.push((to, None, shift));
            }
            self.ripple_edit("Move item", edit, &gaps, &[id]);
            self.item = Some(ItemRef { track: to, index });
            self.selected = Some(to);
        }
    }

    /// Split across tracks in one undo step. An empty item selection covers all tracks.
    pub fn split_at_cursor(&mut self) {
        let at = self.cursor;
        let picked: Vec<_> = self.selected_items().iter().filter_map(|&r| self.item(r).map(|i| i.id)).collect();
        if self.item.is_some() && picked.is_empty() {
            return;
        }
        let targets: std::collections::HashSet<_> = self.grouped_items(&picked).into_iter().collect();
        let crosses = |i: &Item| i.position < at && at < i.end() && (picked.is_empty() || targets.contains(&i.id));
        let mut edits = Vec::new();
        let mut rights = std::collections::HashMap::new();
        for t in self.project.tracks.iter().filter(|t| t.items.iter().any(crosses)) {
            let mut items = Vec::with_capacity(t.items.len() + 1);
            for i in &t.items {
                if crosses(i) && let Some((left, right)) = i.split(at) {
                    items.push(left);
                    if !picked.is_empty() {
                        rights.insert(i.id, ItemRef { track: t.id, index: items.len() });
                    }
                    items.push(right);
                } else {
                    items.push(i.clone());
                }
            }
            edits.push(Edit::SetItems { track: t.id, items });
        }
        if edits.is_empty() {
            self.notice = Some("Put the edit cursor inside an item to split it".into());
            return;
        }
        self.edit("Split items", Edit::Batch(edits));
        // SetItems assigns new IDs. Follow each right half so another S continues the same edit.
        let next: Vec<_> = picked.into_iter().map(|id| {
            rights.get(&id).and_then(|&r| self.item(r)).map_or(id, |i| i.id)
        }).collect();
        self.pick_items(&next);
    }

    /// Audition a file, or stop with `None`. It starts once the file has loaded.
    pub fn preview(&mut self, path: Option<PathBuf>) {
        let path = path.filter(|p| !is_image(p));
        if let Some(p) = &path {
            self.media.request(p);
        }
        self.preview = path.map(|p| (p, false));
        if self.preview.is_none()
            && let Some(e) = self.engine.as_mut()
        {
            e.preview(None);
        }
        self.start_preview();
    }

    pub fn previewing(&self, path: &Path) -> bool {
        self.preview.as_ref().is_some_and(|(p, _)| p == path)
    }

    fn start_preview(&mut self) {
        let Some((path, started)) = &mut self.preview else { return };
        if *started {
            return;
        }
        match self.media.status(path) {
            Some(Status::Ready(clip)) => {
                *started = true;
                if let Some(e) = self.engine.as_mut() {
                    e.preview(Some(clip));
                }
            }
            Some(Status::Failed(e)) => {
                self.notice = Some(format!("Could not preview {}: {e}", stem(path)));
                self.preview = None;
            }
            _ => {}
        }
    }

    /// Pick up finished loads. Returns whether anything changed on screen.
    pub fn media_poll(&mut self) -> bool {
        let rev = self.media.revision();
        if rev == self.media_seen {
            return false;
        }
        self.media_seen = rev;
        let completed = self.media.completed();
        if completed != self.media_completed {
            self.media_completed = completed;
            // Drawing waveforms doesn't need a fresh audio graph for each file.
            if self.playing || !self.project_io.staging() { self.sync(); }
            self.start_preview();
            self.render_subprojects();
        }
        self.resolve_pending();
        true
    }

    /// Reuse cached subproject renders when available. Render missing ones
    /// on a background thread into the media cache.
    fn render_subprojects(&mut self) {
        let wanted: Vec<PathBuf> = self
            .project
            .media()
            .filter(|p| p.as_os_str().to_string_lossy().ends_with(daw_core::rpp::PROXY_SUFFIX) && !self.subprojects.contains_key(*p) && matches!(self.media.status(p), Some(Status::Failed(_))))
            .filter(|p| daw_engine::needs_render(p))
            .map(Path::to_path_buf)
            .collect();
        for path in wanted {
            let (catalog, rate) = (self.catalog.clone(), self.media.rate());
            let cached = subproject_cache(&path);
            let to = path.clone();
            match self.on_thread("subproject", move || subproject_clip(&to, rate, &catalog, cached.as_deref())) {
                Ok(rx) => {
                    self.subprojects.insert(path, rx);
                }
                Err(e) => log::warn!("{}: {e}", path.display()),
            }
        }
    }

    /// Put finished sub-project renders in the media pool. Returns whether one finished.
    pub fn subproject_poll(&mut self) -> bool {
        let mut done = Vec::new();
        for (path, rx) in &self.subprojects {
            if let Ok(r) = rx.try_recv() {
                done.push((path.clone(), r));
            }
        }
        for (path, r) in &done {
            match r {
                Ok(clip) => self.media.insert(clip.clone()),
                Err(e) => self.notice = Some(format!("Couldn't render the sub-project {}: {e}", crate::kit::shown(path))),
            }
        }
        !done.is_empty()
    }

    /// Track the engine's preview so the browser shows when it stops on its own.
    pub fn preview_feed(&mut self, playing: bool) -> bool {
        let was = std::mem::replace(&mut self.preview_playing, playing);
        if was && !playing && self.preview.as_ref().is_some_and(|(_, started)| *started) {
            self.preview = None;
            return true;
        }
        false
    }
}

impl State {
    /// Ask where to render the project to, then render it in the background.
    /// Open the render dialog.
    pub fn render(&mut self, tx: &mut rune_ui::Tx) {
        if self.project.end() <= 0.0 {
            self.notice = Some("Nothing to render yet: add some audio first".into());
            return;
        }
        self.open_render_dialog(tx);
    }

    /// Render the whole mix to `path`, in the format its extension names.
    pub fn render_to(&mut self, path: PathBuf) {
        let mut spec = self.render_spec.clone();
        spec.bounds = daw_core::render::Bounds::Project;
        spec.mix = true;
        spec.stems.clear();
        if let Some(f) = path.extension().and_then(|e| daw_core::render::RenderFormat::from_extension(&e.to_string_lossy(), spec.format)) {
            spec.format = f;
        }
        if let Err(e) = self.start_render(spec, path) {
            self.notice = Some(e);
        }
    }

    /// Start rendering the files `spec` makes, named from `base`, on a thread of their own, or
    /// queue it to follow the render already running. Returns where they will go.
    pub fn start_render(&mut self, spec: daw_core::render::RenderSpec, base: PathBuf) -> Result<Vec<PathBuf>, String> {
        self.render_project(None, spec, base)
    }

    /// [`State::start_render`] of `project`, such as a script's project as it was when it
    /// asked, in place of the open one when given.
    pub fn render_project(&mut self, project: Option<daw_core::Project>, spec: daw_core::render::RenderSpec, base: PathBuf) -> Result<Vec<PathBuf>, String> {
        self.render_approved(project, spec, base, None)
    }

    pub(crate) fn render_approved(&mut self, project: Option<daw_core::Project>, spec: daw_core::render::RenderSpec, base: PathBuf, approved: Option<Replacements>) -> Result<Vec<PathBuf>, String> {
        let rate = project.as_ref().unwrap_or(&self.project).sample_rate;
        let spec = daw_core::render::RenderSpec { rate: spec.rate.or(rate), ..spec };
        if self.rendering.is_some() {
            let paths = self.queue_render_of(project, spec, base, approved)?;
            self.render_queue_running = true;
            self.notice = Some(format!("Queued to render after the current one ({} waiting)", self.render_queue.len()));
            return Ok(paths);
        }
        self.capture_plugins();
        let project = project.unwrap_or_else(|| self.project.clone());
        let (jobs, clips) = self.render_ready(&project, &spec, &base)?;
        let paths = self.spawn_render(project, spec.clone(), jobs, clips, approved);
        self.render_spec = spec;
        Ok(paths)
    }

    /// Put a render in the queue with the project as it is now. Returns where it will go.
    pub fn queue_render(&mut self, spec: daw_core::render::RenderSpec, base: PathBuf) -> Result<Vec<PathBuf>, String> {
        self.queue_render_of(None, spec, base, None)
    }

    pub(crate) fn queue_render_of(&mut self, project: Option<daw_core::Project>, spec: daw_core::render::RenderSpec, base: PathBuf, approved: Option<Replacements>) -> Result<Vec<PathBuf>, String> {
        let jobs = self.render_plan(project.as_ref().unwrap_or(&self.project), &spec, &base)?;
        self.capture_plugins();
        let project = project.unwrap_or_else(|| self.project.clone());
        let name = base.file_stem().map_or_else(|| "Render".into(), |n| n.to_string_lossy().into_owned());
        let files = render_files(&jobs);
        self.render_queue.push_back(QueuedRender { name, approved, spec: spec.clone(), base, project, files: files.clone() });
        self.render_spec = spec;
        Ok(files)
    }

    /// Wait, up to a couple of minutes, for the files `project` (or the open project) plays to
    /// load, asking for any not asked for yet.
    pub fn settle_media(&mut self, project: Option<&daw_core::Project>) {
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(120) {
            self.media_poll();
            let Err(missing) = self.clips_for([project.unwrap_or(&self.project)]) else { return };
            let mut loading = false;
            for path in &missing {
                match self.media.status(path) {
                    Some(Status::Loading) => loading = true,
                    None => {
                        self.media.request(path);
                        loading = true;
                    }
                    _ => {}
                }
            }
            if !loading {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Wait for the render running and any queued after it to finish. Gives the failure when
    /// one fails.
    pub fn await_renders(&mut self) -> Result<(), String> {
        while self.rendering.is_some() || (self.render_queue_running && !self.render_queue.is_empty()) {
            if !self.render_poll() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
            }
            if let Some(n) = self.notice.as_deref().filter(|n| n.starts_with("Render failed") || n.starts_with("The render queue stopped")) {
                return Err(n.to_string());
            }
        }
        Ok(())
    }

    /// Render everything queued, one after another, after any render already running.
    pub fn run_render_queue(&mut self) {
        if self.render_queue.is_empty() {
            return;
        }
        self.render_queue_running = true;
        if self.rendering.is_none() {
            self.next_queued();
        }
    }

    pub fn clear_render_queue(&mut self) {
        self.render_queue.clear();
        self.render_queue_running = false;
    }

    /// Start the first queued render. A queued render that can't start stays first and stops
    /// the queue.
    fn next_queued(&mut self) {
        let Some(q) = self.render_queue.front() else {
            self.render_queue_running = false;
            return;
        };
        match self.render_ready(&q.project, &q.spec, &q.base) {
            Ok((jobs, clips)) => {
                let q = self.render_queue.pop_front().expect("the first is there");
                self.spawn_render(q.project, q.spec, jobs, clips, q.approved);
            }
            Err(e) => {
                self.render_queue_running = false;
                self.notice = Some(format!("The render queue stopped: {e}"));
            }
        }
    }

    /// The files `spec` makes of `project`, named from `base` with the wildcards this window
    /// knows: the project's file, the selected tracks and the transport's rate.
    pub fn render_plan(&self, project: &daw_core::Project, spec: &daw_core::render::RenderSpec, base: &Path) -> Result<Vec<daw_core::render::Job>, String> {
        let selected = self.selected_tracks();
        let cx = daw_core::render::Context { stamp: stamp(), file: self.path.as_deref(), selected: &selected, play_rate: self.play_rate as f64 };
        daw_core::render::plan_in(project, spec, base, &cx)
    }

    /// The decoded audio of every file `projects` play, by path, or each one not ready yet.
    pub(crate) fn clips_for<'a>(&self, projects: impl IntoIterator<Item = &'a daw_core::Project>) -> Result<Clips, Vec<PathBuf>> {
        let mut clips = Clips::new();
        let mut missing = Vec::new();
        for p in projects {
            let keys = p.tracks.iter().flat_map(|t| &t.items).filter_map(Item::source_key).map(std::borrow::Cow::into_owned);
            for path in p.media().map(Path::to_path_buf).chain(keys) {
                match self.media.get(&path) {
                    Some(c) => {
                        clips.insert(path, c);
                    }
                    None => missing.push(path),
                }
            }
        }
        if missing.is_empty() { Ok(clips) } else { Err(missing) }
    }

    /// The files `spec` makes of `project` and the audio they need, once it's all there.
    fn render_ready(&self, project: &daw_core::Project, spec: &daw_core::render::RenderSpec, base: &Path) -> Result<(Vec<daw_core::render::Job>, Clips), String> {
        let jobs = self.render_plan(project, spec, base)?;
        if let Some(dir) = base.parent().filter(|d| !d.as_os_str().is_empty()).filter(|_| !spec.dry_run) {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
        }
        let clips = self.clips_for([project]).map_err(|m| format!("{} file(s) are still loading or missing; render again once they're ready", m.len()))?;
        Ok((jobs, clips))
    }

    fn spawn_render(&mut self, project: daw_core::Project, spec: daw_core::render::RenderSpec, jobs: Vec<daw_core::render::Job>, clips: Clips, approved: Option<Replacements>) -> Vec<PathBuf> {
        let catalog = self.catalog.clone();
        let rate = self.media.rate();
        let paths = render_files(&jobs);
        let (done, rx) = std::sync::mpsc::channel();
        let wake = self.waker.clone();
        let secs = jobs.iter().map(|j| (project.played_secs(j.start.max(0.0), j.end) + spec.tail.max(0.0)) * j.tracks.len().max(1) as f64).sum();
        let watch = crate::render_watch::Watch::new(jobs.len(), secs);
        let control = watch.control.clone();
        self.render_watch = Some(watch);
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || {
                if spec.speed.idle() {
                    lower_priority();
                }
                let mut w = crate::render_watch::Watcher::new(done, wake, control, jobs.len());
                let validate = |path: &PathBuf| -> Result<(), String> {
                    if let Some(allowed) = &approved
                        && let Some(stamp) = destination_stamp(path)?
                        && allowed.get(path) != Some(&stamp)
                    {
                        return Err(format!("{} appeared or changed. Review the destination and render again.", path.display()));
                    }
                    Ok(())
                };
                if !spec.dry_run && let Err(e) = jobs.iter().flat_map(job_files).try_for_each(&validate) {
                    return w.tell(RenderMsg::Done(Err(e)));
                }
                let mut done_files = Vec::new();
                let mut together = None;
                use daw_core::render::StemSound;
                let channels_of = |i: &Item| i.audio_path().and_then(|p| clips.get(p)).map_or(2, |c| c.source_channels);
                let one_pass = |j: &daw_core::render::Job| j.item.is_none() && j.sound == StemSound::Track && j.solo.is_some() && j.tracks.is_empty();
                let mut finished = vec![false; jobs.len()];
                for (k, job) in jobs.iter().enumerate() {
                    if w.stopped() { return w.tell(RenderMsg::Stopped) }
                    if finished[k] {
                        continue;
                    }
                    let p = job.project(&project);
                    let span = (job.start, job.end);
                    let passes = if job.sound == StemSound::Track { 1 } else { job.tracks.len().max(1) };
                    w.pace = crate::render_watch::Pace::new(spec.speed.limit(), (project.played_secs(job.start.max(0.0), job.end) + spec.tail.max(0.0)) * passes as f64);
                    let want = spec.job_channels(job, &p);
                    let mono = want == 1 || (job.tracks.is_empty() && job.channels.is_none() && job.mono_media(&project, &spec, channels_of));
                    w.file(k, job.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), mono);
                    let fail = |e: String| RenderMsg::Done(Err(format!("{}: {e}", job.path.display())));
                    let mut written: Vec<(usize, Vec<f32>, u16, daw_engine::finish::Shaped)> = Vec::new();
                    let control = w.control.clone();
                    let mut render = |project: &daw_core::Project, tracks: &[daw_core::TrackId], wide: bool, pass: usize, total: usize| {
                        daw_engine::render_interruptible(project, rate, &catalog, |p| clips.get(p).cloned(), span, spec.tail, (tracks, wide),
                            || control.stopped.load(std::sync::atomic::Ordering::Relaxed),
                            |c| w.chunk(c, (pass as f32 + c.done) / total as f32 * 0.85))
                    };
                    if one_pass(job) {
                        let group: Vec<usize> = (k..jobs.len()).filter(|&j| !finished[j] && one_pass(&jobs[j]) && (jobs[j].start, jobs[j].end) == span).collect();
                        let ids: Vec<_> = group.iter().filter_map(|&j| jobs[j].solo).collect();
                        let Some((_, outs)) = render(&p, &ids, false, 0, 1) else { return w.tell(RenderMsg::Stopped) };
                        for (&j, mut out) in group.iter().zip(outs) {
                            if w.stopped() { return w.tell(RenderMsg::Stopped) }
                            let want = spec.job_channels(&jobs[j], &p);
                            let mono = want == 1 || (jobs[j].channels.is_none() && jobs[j].mono_media(&project, &spec, channels_of));
                            match finish_stem(&mut out, rate, &spec, mono, together) {
                                Ok(shaped) => {
                                    together.get_or_insert(shaped.gain);
                                    let (audio, ch) = fold(out, mono);
                                    let audio = if want > 2 { widen(&audio, 2, want) } else { audio };
                                    written.push((j, audio, if want > 2 { want as u16 } else { ch }, shaped));
                                }
                                Err(e) => return w.tell(fail(e)),
                            }
                        }
                    } else if !job.tracks.is_empty() {
                        let outs: Vec<Vec<f32>> = if job.sound == StemSound::Track {
                            let Some((_, outs)) = render(&p, &job.tracks, false, 0, 1) else { return w.tell(RenderMsg::Stopped) };
                            outs
                        } else {
                            let mut outs = Vec::with_capacity(job.tracks.len());
                            for (i, &t) in job.tracks.iter().enumerate() {
                                let one = daw_core::render::Job { solo: Some(t), tracks: Vec::new(), ..job.clone() };
                                let Some((out, _)) = render(&one.project(&project), &[], false, i, job.tracks.len()) else { return w.tell(RenderMsg::Stopped) };
                                outs.push(out);
                            }
                            outs
                        };
                        let mut lanes: Vec<Vec<f32>> = Vec::new();
                        let mut shaped = daw_engine::finish::Shaped { rate, gain: 0.0, shift: 0.0 };
                        let unshifted = daw_core::render::RenderSpec { trim_start: None, trim_end: None, pad_start: 0.0, pad_end: 0.0, ..spec.clone() };
                        for (&t, mut out) in job.tracks.iter().zip(outs) {
                            if w.stopped() { return w.tell(RenderMsg::Stopped) }
                            let mono = spec.mono || (spec.mono_media && daw_core::render::mono_media(&project, t, job.sound != StemSound::Raw, None, channels_of));
                            match finish_stem(&mut out, rate, &unshifted, mono, together) {
                                Ok(f) => shaped = f,
                                Err(e) => return w.tell(fail(e)),
                            }
                            together.get_or_insert(shaped.gain);
                            lanes.push(out.iter().step_by(2).copied().collect());
                            if !mono {
                                lanes.push(out.iter().skip(1).step_by(2).copied().collect());
                            }
                        }
                        let frames = lanes.iter().map(Vec::len).max().unwrap_or(0);
                        let mut audio: Vec<f32> = (0..frames).flat_map(|f| lanes.iter().map(move |l| l.get(f).copied().unwrap_or(0.0))).collect();
                        shaped.shift = daw_engine::finish::trim_and_pad(&mut audio, lanes.len(), shaped.rate, &spec);
                        written.push((k, audio, lanes.len() as u16, shaped));
                    } else if want > 2 {
                        let Some((out, _)) = render(&p, &[], true, 0, 1) else { return w.tell(RenderMsg::Stopped) };
                        let even = want.next_multiple_of(2);
                        let mut out = widen(&out, p.master.pairs() as usize * 2, even);
                        match daw_engine::finish::finish_wide(&mut out, even, rate, &spec, together) {
                            Ok(shaped) => {
                                together.get_or_insert(shaped.gain);
                                let out = if even != want { widen(&out, even, want) } else { out };
                                written.push((k, out, want as u16, shaped));
                            }
                            Err(e) => return w.tell(fail(e)),
                        }
                    } else {
                        let Some((mut out, _)) = render(&p, &[], false, 0, 1) else { return w.tell(RenderMsg::Stopped) };
                        let mono = want == 1 || (job.channels.is_none() && job.mono_media(&project, &spec, channels_of));
                        match finish_stem(&mut out, rate, &spec, mono, together) {
                            Ok(shaped) => {
                                together.get_or_insert(shaped.gain);
                                let (audio, ch) = if job.solo.is_none() && spec.format.is_video() { (out, 2) } else { fold(out, mono) };
                                written.push((k, audio, ch, shaped));
                            }
                            Err(e) => return w.tell(fail(e)),
                        }
                    }
                    w.flush();
                    if w.stopped() {
                        return w.tell(RenderMsg::Stopped);
                    }
                    for (j, audio, ch, shaped) in written {
                        if w.stopped() { return w.tell(RenderMsg::Stopped) }
                        finished[j] = true;
                        let job = &jobs[j];
                        let at = shaped.rate;
                        let stereo = to_stereo(&audio, ch);
                        let levels = daw_engine::finish::measure(&stereo, at);
                        let heard = if j == k || !write_needs_project(&spec) { std::borrow::Cow::Borrowed(&p) } else { std::borrow::Cow::Owned(job.project(&project)) };
                        if !spec.dry_run {
                            if let Err(e) = validate(&job.path) { return w.tell(RenderMsg::Done(Err(e))) }
                            let out = Out { path: &job.path, start: job.start, end: job.end, shift: shaped.shift };
                            if let Err(e) = write_render(&heard, &spec, at, &audio, ch, &out, |x| {
                                w.step(0.9 + x * 0.05);
                            }) {
                                return w.tell(RenderMsg::Done(Err(format!("{}: {e}", job.path.display()))));
                            }
                            if let (Some(path), Some(sec)) = (&job.second, spec.secondary) {
                                if w.stopped() { return w.tell(RenderMsg::Stopped) }
                                if let Err(e) = validate(path) { return w.tell(RenderMsg::Done(Err(e))) }
                                let second = sec.spec(&spec);
                                let (audio, ch, at) = match for_secondary(&audio, ch, at, &second) {
                                    Ok(x) => x,
                                    Err(e) => return w.tell(RenderMsg::Done(Err(format!("{}: {e}", path.display())))),
                                };
                                let out = Out { path, ..out };
                                if let Err(e) = write_render(&heard, &second, at, &audio, ch, &out, |x| {
                                    w.step(0.95 + x * 0.05);
                                }) {
                                    return w.tell(RenderMsg::Done(Err(format!("{}: {e}", path.display()))));
                                }
                            }
                        }
                        let secs = audio.len() as f64 / ch.max(1) as f64 / at as f64;
                        done_files.push(Rendered { path: job.path.clone(), start: job.start + shaped.shift, secs, levels, gain: shaped.gain });
                    }
                }
                if w.stopped() { return w.tell(RenderMsg::Stopped) }
                w.tell(RenderMsg::Done(Ok(Finished { files: done_files, dry_run: spec.dry_run, add: spec.add_to_project })));
            })
            .expect("spawn render thread");
        self.rendering = Some(rx);
        self.render_progress = 0.0;
        self.notice = Some("Rendering…".into());
        paths
    }

    /// Report a finished render. Returns whether one finished.
    pub fn render_poll(&mut self) -> bool {
        let Some(rx) = &self.rendering else { return false };
        let mut changed = false;
        loop {
            let m = match rx.try_recv() {
                Ok(m) => m,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => RenderMsg::Done(Err("The render worker stopped unexpectedly".into())),
            };
            changed = true;
            if let Some(w) = &mut self.render_watch {
                w.hear(&m);
            }
            match m {
                RenderMsg::Progress(p) => {
                    self.render_progress = p;
                    if !self.render_watch.as_ref().is_some_and(|w| w.stopping()) {
                        self.notice = Some(format!("Rendering… {:.0}%", p * 100.0));
                    }
                }
                RenderMsg::File { .. } | RenderMsg::Wave { .. } => {}
                RenderMsg::Stopped => {
                    self.rendering = None;
                    self.render_queue_running = false;
                    self.notice = Some("Render stopped".into());
                    break;
                }
                RenderMsg::Done(result) => {
                    self.rendering = None;
                    let failed = result.is_err();
                    self.notice = Some(match result {
                        Ok(f) => {
                            let said = f.summary();
                            if f.add && !f.dry_run {
                                for r in &f.files {
                                    self.add_media(std::slice::from_ref(&r.path), None, r.start);
                                }
                            }
                            self.render_stats = f.files;
                            if self.settings.close_render_window {
                                self.render_watch = None;
                            }
                            said
                        }
                        Err(e) => format!("Render failed: {e}"),
                    });
                    if self.render_queue_running {
                        if failed {
                            self.render_queue_running = false;
                        } else {
                            let done = self.notice.take();
                            self.next_queued();
                            if self.rendering.is_some() {
                                self.notice = done.map(|d| format!("{d}; {} more queued", self.render_queue.len() + 1));
                            }
                        }
                    }
                    break;
                }
            }
        }
        changed
    }
}

fn job_files(job: &daw_core::render::Job) -> impl Iterator<Item = &PathBuf> {
    std::iter::once(&job.path).chain(&job.second)
}

pub(crate) fn render_files(jobs: &[daw_core::render::Job]) -> Vec<PathBuf> {
    jobs.iter().flat_map(job_files).cloned().collect()
}

pub(crate) type Replacements = std::collections::BTreeMap<PathBuf, (std::time::SystemTime, u64)>;

pub(crate) fn destination_stamp(path: &Path) -> Result<Option<(std::time::SystemTime, u64)>, String> {
    let metadata = match path.symlink_metadata() {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Err(format!("{} is not a regular file", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    metadata.modified().map(|time| Some((time, metadata.len()))).map_err(|e| format!("{}: {e}", path.display()))
}

/// A render waiting its turn, with the project as it was when it was queued.
pub struct QueuedRender {
    pub(crate) approved: Option<Replacements>,
    pub name: String,
    pub spec: daw_core::render::RenderSpec,
    pub base: PathBuf,
    pub project: daw_core::Project,
    pub files: Vec<PathBuf>,
}

/// News from a render's thread.
pub enum RenderMsg {
    Progress(f32),
    /// It started on file `index`.
    File { index: usize, name: String },
    /// The wave's columns from `from` on, `lanes` to a column, each lane's loudest sample and
    /// whether it went over 0 dB, with the loudest yet and how many samples went over.
    Wave { from: usize, lanes: usize, peaks: Vec<f32>, over: Vec<bool>, peak: f32, overs: u64 },
    Done(Result<Finished, String>),
    /// It was stopped before it finished, and wrote nothing more.
    Stopped,
}

/// A finished render: each file, and whether it only measured or goes in the project.
pub struct Finished {
    pub files: Vec<Rendered>,
    pub dry_run: bool,
    pub add: bool,
}

/// One file a render made, or measured in a dry run.
#[derive(Clone, Debug)]
pub struct Rendered {
    pub path: PathBuf,
    /// Where in the project it starts.
    pub start: f64,
    pub secs: f64,
    pub levels: daw_engine::finish::Levels,
    /// The gain normalizing gave, in dB.
    pub gain: f32,
}

impl Rendered {
    /// Its peak, true peak and loudness, as a line.
    pub fn levels_line(&self) -> String {
        let l = &self.levels;
        let v = |x: f32| crate::lives::db_text(x, "-", "-inf");
        format!("peak {} dBFS, true peak {} dBTP, {} LUFS-I, short-term max {} LUFS, RMS {} dBFS", v(l.peak), v(l.true_peak), v(l.lufs), v(l.short_term), v(l.rms))
    }
}

impl Finished {
    pub fn summary(&self) -> String {
        let secs: f64 = self.files.iter().map(|r| r.secs).sum();
        let Some(first) = self.files.first() else { return "Nothing rendered".into() };
        match (self.dry_run, self.files.len()) {
            (true, 1) => format!("Measured {secs:.1} s: {}", first.levels_line()),
            (true, n) => format!("Measured {n} files, {secs:.1} s in all; the first: {}", first.levels_line()),
            (false, 1) => format!("Rendered {secs:.1} s to {}: {}", crate::kit::shown(&first.path), first.levels_line()),
            (false, n) => format!("Rendered {n} files, {secs:.1} s in all, to {}", first.path.parent().map_or(String::new(), crate::kit::shown)),
        }
    }
}

/// When a render starts, for the date and time wildcards, in local time.
pub fn stamp() -> daw_core::render::Stamp {
    local_now()
}

#[cfg(windows)]
fn local_now() -> daw_core::render::Stamp {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    daw_core::render::Stamp { year: t.wYear, month: t.wMonth as u8, day: t.wDay as u8, hour: t.wHour as u8, minute: t.wMinute as u8, second: t.wSecond as u8 }
}

#[cfg(unix)]
fn local_now() -> daw_core::render::Stamp {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    daw_core::render::Stamp { year: (tm.tm_year + 1900) as u16, month: (tm.tm_mon + 1) as u8, day: tm.tm_mday as u8, hour: tm.tm_hour as u8, minute: tm.tm_min as u8, second: tm.tm_sec as u8 }
}

/// The markers and regions inside `out`'s span, as cue points `rate` frames from where its
/// file starts.
fn cues(project: &daw_core::Project, out: &Out, rate: u32) -> Vec<daw_media::Cue> {
    let from = out.start + out.shift;
    let frame = |t: f64| ((t - from) * rate as f64).round().max(0.0) as u32;
    let inside = |t: f64| t >= from.max(out.start) && t < out.end;
    let markers = project.markers.iter().filter(|m| inside(m.position)).map(|m| daw_media::Cue { frame: frame(m.position), frames: None, name: m.name.clone() });
    let regions = project.regions.iter().filter(|r| r.end > from && r.start < out.end).map(|r| {
        let (a, b) = (r.start.max(from), r.end.min(out.end));
        daw_media::Cue { frame: frame(a), frames: Some(frame(b) - frame(a)), name: r.name.clone() }
    });
    let mut all: Vec<_> = markers.chain(regions).collect();
    all.sort_by_key(|c| c.frame);
    all
}

/// Finish a stereo render for `spec`, as mono when `mono`.
fn finish_stem(out: &mut Vec<f32>, rate: u32, spec: &daw_core::render::RenderSpec, mono: bool, together: Option<f32>) -> Result<daw_engine::finish::Shaped, String> {
    if mono == spec.mono {
        return daw_engine::finish::finish(out, rate, spec, together);
    }
    let spec = daw_core::render::RenderSpec { mono, ..spec.clone() };
    daw_engine::finish::finish(out, rate, &spec, together)
}

/// A finished stereo render as the channels it's written with: its left alone when `mono`.
fn fold(out: Vec<f32>, mono: bool) -> (Vec<f32>, u16) {
    if mono { (out.into_iter().step_by(2).collect(), 1) } else { (out, 2) }
}

/// `audio` interleaved with `from` channels as `to` channels: the first `to` of them, and
/// silence for any it lacks.
fn widen(audio: &[f32], from: usize, to: usize) -> Vec<f32> {
    let from = from.max(1);
    if from == to {
        return audio.to_vec();
    }
    audio.chunks_exact(from).flat_map(|f| (0..to).map(move |c| f.get(c).copied().unwrap_or(0.0))).collect()
}

/// `audio` with `channels` channels, mixed to stereo for measuring: each mono channel on both
/// sides, pairs as left and right.
fn to_stereo(audio: &[f32], channels: u16) -> std::borrow::Cow<'_, [f32]> {
    match channels {
        2 => audio.into(),
        1 => audio.iter().flat_map(|&s| [s, s]).collect(),
        n => audio.chunks(n as usize).flat_map(|f| [f.iter().step_by(2).sum::<f32>(), f.iter().skip(1).step_by(2).sum::<f32>()]).collect(),
    }
}

/// A finished file's sound as the secondary format `spec` takes it: at the rate it writes and
/// in the channels it holds (stereo when it can't hold more). Returns the sound, its channels
/// and its rate.
fn for_secondary(audio: &[f32], channels: u16, rate: u32, spec: &daw_core::render::RenderSpec) -> Result<(Vec<f32>, u16, u32), String> {
    let (audio, channels) = if channels > 2 && !spec.format.holds_many_channels() { (to_stereo(audio, channels).into_owned(), 2) } else { (audio.to_vec(), channels) };
    let to = spec.format.rate_for(spec.rate.unwrap_or(rate));
    if to == rate {
        return Ok((audio, channels, rate));
    }
    let n = channels.max(1) as usize;
    let mut pairs: Vec<Vec<f32>> = Vec::new();
    for p in (0..n).step_by(2) {
        let pair: Vec<f32> = audio.chunks_exact(n).flat_map(|f| [f[p], f.get(p + 1).copied().unwrap_or(f[p])]).collect();
        pairs.push(daw_media::resample_stereo_with(&pair, rate, to, spec.resample).map_err(|e| e.to_string())?);
    }
    let frames = pairs.iter().map(|p| p.len() / 2).min().unwrap_or(0);
    let out = (0..frames).flat_map(|i| (0..n).map({
        let pairs = &pairs;
        move |c| pairs[c / 2][i * 2 + c % 2]
    })).collect();
    Ok((out, channels, to))
}

/// Run this thread at a low priority, for the idle render speeds.
fn lower_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// Whether [`write_render`] reads the project the file hears: for cues or a video's pictures.
fn write_needs_project(spec: &daw_core::render::RenderSpec) -> bool {
    (spec.cues && spec.format.takes_cues()) || spec.format.is_video()
}

/// Where a file goes and the span it holds: from `start` (moved `shift` by trimming and
/// padding) to `end`.
#[derive(Clone, Copy)]
struct Out<'a> {
    path: &'a Path,
    start: f64,
    end: f64,
    shift: f64,
}

/// Write one rendered file as `spec` asks, `audio` being interleaved with `channels` channels
/// at `rate`, dithered to the format's bits when asked.
fn write_render(project: &daw_core::Project, spec: &daw_core::render::RenderSpec, rate: u32, audio: &[f32], channels: u16, out: &Out, progress: impl FnMut(f32)) -> Result<(), String> {
    use daw_core::render::RenderFormat as F;
    use daw_media::{Codec, WavFormat, write_audio, write_wav_with};
    let path = out.path;
    let title = path.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
    let tags = spec.metadata.tags(&title);
    let cues = if spec.cues && spec.format.takes_cues() { cues(project, out, rate) } else { Vec::new() };
    let kbps = spec.kbps();
    let audio = daw_engine::finish::for_format(audio, channels as usize, spec);
    let audio = &audio[..];
    let wav = |f: WavFormat| write_wav_with(path, rate, audio, channels, f, &tags, &cues).map_err(|e| e.to_string());
    let enc = |c: Codec, progress| write_audio(path, rate, audio, channels, c, &tags, progress).map_err(|e| e.to_string());
    match spec.format {
        F::Wav16 => wav(WavFormat::Int16),
        F::Wav24 => wav(WavFormat::Int24),
        F::Wav32 => wav(WavFormat::Float32),
        F::Flac16 => enc(Codec::Flac { bits: 16 }, progress),
        F::Flac24 => enc(Codec::Flac { bits: 24 }, progress),
        F::Aiff16 => enc(Codec::Aiff { bits: 16 }, progress),
        F::Aiff24 => enc(Codec::Aiff { bits: 24 }, progress),
        F::Mp3 => enc(Codec::Mp3 { kbps }, progress),
        F::Aac => enc(Codec::Aac { kbps }, progress),
        F::Ogg => enc(Codec::Vorbis { kbps }, progress),
        F::Opus => enc(Codec::Opus { kbps }, progress),
        F::Mp4 | F::Mov | F::Mkv | F::Avi | F::Webm | F::Mpg | F::Ts | F::Flv | F::Gif => crate::video::render(project, &spec.video, rate, &to_stereo(audio, channels), path, out.start + out.shift, progress),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_render_before_first_progress_and_restart() {
        use daw_core::render::{RenderSpec, RenderSpeed};
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let path = daw_core::scratch::path("stop-render.wav");
        let spec = RenderSpec { dry_run: true, speed: RenderSpeed::Limit1x, ..Default::default() };
        s.start_render(spec.clone(), path.clone()).unwrap();
        s.start_render(spec, path.clone()).unwrap();
        s.pause_render();
        s.stop_render();
        assert!(s.render_watch.as_ref().unwrap().stopping());
        s.await_renders().unwrap();
        assert!(s.render_watch.as_ref().unwrap().stopped);
        assert!(!s.render_queue_running);
        assert_eq!(s.render_queue.len(), 1);
        s.start_render(RenderSpec { dry_run: true, ..Default::default() }, path.clone()).unwrap();
        s.await_renders().unwrap();
        assert!(!s.render_watch.as_ref().is_some_and(|w| w.stopped));
        assert!(!s.render_stats.is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn a_lost_render_worker_cannot_leave_the_queue_running() {
        let mut s = State::new();
        s.rendering = Some(std::sync::mpsc::channel().1);
        s.render_queue_running = true;
        assert!(s.await_renders().is_err());
        assert!(s.rendering.is_none() && !s.render_queue_running);
    }

    /// A one track MIDI file at 200 BPM with a kick on its first beat.
    fn kick_at_200() -> Vec<u8> {
        let mut track = vec![0x00, 0xFF, 0x51, 0x03, 0x04, 0x93, 0xE0, 0x00, 0x90, 36, 100, 0x83, 0x60, 0x80, 36, 0];
        track.extend([0x00, 0xFF, 0x2F, 0x00]);
        let mut out = b"MThd".to_vec();
        out.extend([0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0]);
        out.extend(b"MTrk");
        out.extend((track.len() as u32).to_be_bytes());
        out.extend(track);
        out
    }

    #[test]
    fn a_midi_files_tempo_map_leaves_audio_already_there_where_it_was() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        t.items.push(Item::audio("kick.wav", 0.0, 60.0));
        t.items.push(Item::audio("kick.wav", 12.0, 2.0));
        let id = t.id;
        s.edit("Add", Edit::InsertTrack { index: 0, track: Box::new(t) });
        let path = daw_core::scratch::path("daw-kick-200.mid");
        std::fs::write(&path, kick_at_200()).unwrap();
        s.import_media(&[path], Some(id), 0.0, Some(MidiOptions::default()));
        assert_eq!(s.project.tempo.bpm, 200.0, "the file's tempo is taken");
        let items = &s.project.track(id).unwrap().items;
        let audio: Vec<(f64, f64, f64)> = items.iter().filter(|i| i.audio_path().is_some()).map(|i| (i.position, i.length, i.rate)).collect();
        assert_eq!(audio, [(0.0, 60.0, 1.0), (12.0, 2.0, 1.0)], "recorded to that tempo, so they keep their time");
    }
}
