//! Audio files in the project: loading, placing, previewing, and item edits.

use crate::app::State;
use daw_core::{Edit, Item, Rgb, Take, TrackId};
use daw_media::{Status, is_audio, is_image};
use std::path::{Path, PathBuf};

/// An audio file being dragged from the browser.
#[derive(Clone, Debug)]
pub struct MediaDrag(pub PathBuf);

/// How readily transients count, from 0 (only the clearest) to 1.
pub const TRANSIENT_SENSITIVITY: f32 = 0.5;

/// How long an image is when it's dropped on the timeline, in seconds.
pub const IMAGE_SECS: f64 = 5.0;

/// Whether a file can go on the timeline.
pub fn placeable(path: &Path) -> bool {
    is_audio(path) || is_image(path)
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
}

/// An item being dragged, with pointer travel in points.
#[derive(Clone, Copy, Debug)]
pub struct ItemDrag {
    pub item: ItemRef,
    pub mode: DragMode,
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

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

impl State {
    /// Place audio, video and image files at `position`: the first on `track` if given, the
    /// rest on new tracks. Images go straight on; the others once their length is known, from
    /// the file's header when it has one.
    pub fn add_media(&mut self, paths: &[PathBuf], track: Option<TrackId>, position: f64) {
        let mut first = true;
        for path in paths {
            if !placeable(path) {
                self.notice = Some(format!("{} isn't an audio, video or image file", path.display()));
                continue;
            }
            let p = Pending { path: path.clone(), track: if first { track } else { None }, position: position.max(0.0) };
            first = false;
            if is_image(path) {
                self.place(p, IMAGE_SECS);
                continue;
            }
            self.media.request(path);
            self.pending.push(p);
        }
        self.resolve_pending();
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
        let item = if is_image(&p.path) { Item::image(&p.path, p.position, length) } else { Item::audio(&p.path, p.position, length) };
        let mut steps = Vec::new();
        let track = match p.track.filter(|&id| self.project.track(id).is_some()) {
            Some(id) => id,
            None => {
                let mut t = self.project.new_track();
                t.name = stem(&p.path);
                let index = self.selected.and_then(|id| self.project.index_of(id)).map_or(self.project.tracks.len(), |i| i + 1);
                let id = t.id;
                steps.push(Edit::InsertTrack { index, track: Box::new(t) });
                id
            }
        };
        let index = self.project.track(track).map_or(0, |t| t.items.len());
        steps.push(Edit::InsertItem { track, index, item: Box::new(item) });
        self.edit("Add media", Edit::Batch(steps));
        self.selected = Some(track);
        self.item = Some(ItemRef { track, index });
    }

    pub fn item(&self, r: ItemRef) -> Option<&Item> {
        self.project.track(r.track)?.items.get(r.index)
    }

    /// Copy the item to right after itself; a pooled copy of MIDI stays linked to the original.
    pub fn duplicate_item(&mut self, r: ItemRef, pooled: bool) {
        if let Some(edit) = Edit::duplicate(&self.project, r.track, r.index, pooled) {
            let end = self.item(r).map_or(0.0, |i| i.end());
            self.edit(if pooled { "Duplicate pooled" } else { "Duplicate item" }, edit);
            self.item = self.project.track(r.track).and_then(|t| t.items.iter().position(|i| (i.position - end).abs() < 1e-9)).map(|index| ItemRef { track: r.track, index });
        }
    }

    pub fn delete_item(&mut self, r: ItemRef) {
        if self.item(r).is_some() {
            self.edit("Delete item", Edit::RemoveItem { track: r.track, index: r.index });
            self.item = None;
        }
    }

    pub fn toggle_item_mute(&mut self, r: ItemRef) {
        if let Some(mut item) = self.item(r).cloned() {
            item.muted = !item.muted;
            self.edit(if item.muted { "Mute item" } else { "Unmute item" }, Edit::SetItem { track: r.track, index: r.index, item: Box::new(item) });
        }
    }

    fn change_item(&mut self, label: &str, r: ItemRef, f: impl FnOnce(&mut Item)) {
        if let Some(mut item) = self.item(r).cloned() {
            f(&mut item);
            self.set_item(label, r, item);
        }
    }

    pub fn set_item_color(&mut self, r: ItemRef, color: Option<Rgb>) {
        self.change_item("Item colour", r, |i| i.color = color);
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
        self.change_item("Switch take", r, |i| i.active_take = take.min(i.takes.len().saturating_sub(1)));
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
                i.takes.remove(i.active_take);
                i.active_take = i.active_take.min(i.takes.len() - 1);
            }
        });
    }

    /// Run a stretch command on an item: `cursor`, `transients`, `quantise`, `clear`,
    /// `preserve`, `rate-<rate>` or `pitch-<semitones>`.
    pub fn stretch_command(&mut self, r: ItemRef, what: &str) {
        if self.item(r).and_then(Item::audio_path).is_none() {
            self.notice = Some("Select an audio item to stretch".into());
            return;
        }
        match what {
            "cursor" => self.stretch_marker_at_cursor(r),
            "transients" => {
                let _ = self.stretch_at_transients(r, TRANSIENT_SENSITIVITY);
            }
            "quantise" => self.quantise_stretch(r),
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
        let at = self.cursor;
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

    /// Find the hits in an item's audio and pin each with a stretch marker. Returns where they
    /// are on the timeline.
    pub fn stretch_at_transients(&mut self, r: ItemRef, sensitivity: f32) -> Result<Vec<f64>, String> {
        let item = self.item(r).ok_or("no item there")?.clone();
        let path = item.audio_path().ok_or("not an audio item")?;
        let clip = self.media.get(path).ok_or("its audio is still loading")?;
        let warp = daw_core::Warp::new(&item.stretch, item.rate, item.pitch, item.preserve_pitch);
        let (a, b) = (warp.source_at(item.offset), warp.source_at(item.offset + item.length));
        let hits: Vec<f64> = daw_media::transients(&clip, sensitivity, 0.05).into_iter().filter(|&t| t > a && t < b).map(|t| warp.pos_at(t)).collect();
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
    fn quantise_stretch(&mut self, r: ItemRef) {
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
        let markers = daw_core::stretch::quantise(&item.stretch, snap);
        if markers.len() == item.stretch.len() && markers.iter().zip(&item.stretch).all(|(x, y)| x == y) {
            self.notice = Some("The stretch markers are on the grid already".into());
            return;
        }
        self.change_item("Quantise stretch markers", r, |i| i.stretch = markers);
    }

    /// Replace an item after a trim, keeping it where it is.
    pub fn set_item(&mut self, label: &str, r: ItemRef, item: Item) {
        if self.item(r).is_some_and(|old| *old != item)
            && let Some(edit) = Edit::set_item(&self.project, r.track, r.index, item)
        {
            self.edit(label, edit);
        }
    }

    pub fn move_item(&mut self, r: ItemRef, to: TrackId, position: f64) {
        if let Some(edit) = Edit::move_item(&self.project, r.track, r.index, to, position) {
            let index = if r.track == to { r.index } else { self.project.track(to).map_or(0, |t| t.items.len()) };
            self.edit("Move item", edit);
            self.item = Some(ItemRef { track: to, index });
            self.selected = Some(to);
        }
    }

    /// Split the selected track's items at the time selection's edges, or else the selected
    /// item, or the selected track's item, under the edit cursor.
    pub fn split_at_cursor(&mut self) {
        if let (Some((a, b)), Some(id)) = (self.selection, self.selected) {
            match Edit::split_items(&self.project, id, &[a, b]) {
                Some(e) => {
                    self.edit("Split at selection", e);
                    self.item = None;
                }
                None => self.notice = Some("No items on this track cross the selection's edges".into()),
            }
            return;
        }
        let at = self.cursor;
        let inside = |i: &Item| i.position < at && at < i.end();
        let target = self.item.filter(|&r| self.item(r).is_some_and(inside)).or_else(|| {
            let id = self.selected?;
            let index = self.project.track(id)?.items.iter().position(inside)?;
            Some(ItemRef { track: id, index })
        });
        let Some(r) = target else {
            self.notice = Some("Put the edit cursor inside an item to split it".into());
            return;
        };
        let Some((left, right)) = self.item(r).and_then(|i| i.split(at)) else { return };
        self.edit(
            "Split item",
            Edit::Batch(vec![Edit::SetItem { track: r.track, index: r.index, item: Box::new(left) }, Edit::InsertItem { track: r.track, index: r.index + 1, item: Box::new(right) }]),
        );
        self.item = Some(ItemRef { track: r.track, index: r.index + 1 });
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
        self.sync();
        self.resolve_pending();
        self.start_preview();
        true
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
    pub fn render(&mut self, tx: &mut rune_ui::Tx) {
        if self.project.end() <= 0.0 {
            self.notice = Some("Nothing to render yet: add some audio first".into());
            return;
        }
        let options = rune_ui::FileDialogOptions {
            title: "Render".into(),
            directory: self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(crate::views::browser::documents),
            file_name: Some(format!("{}.wav", self.project.name)),
            filters: vec![("WAV audio".into(), vec!["wav".into()]), ("Video".into(), daw_media::RENDER_EXTENSIONS.iter().map(|e| e.to_string()).collect())],
            ..Default::default()
        };
        tx.save_file(options, |s: &mut State, r, _| {
            if let Some(mut path) = s.chosen(r) {
                if path.extension().is_none() {
                    path.set_extension("wav");
                }
                s.render_to(path);
            }
        });
    }

    pub fn render_to(&mut self, path: PathBuf) {
        if self.rendering.is_some() {
            self.notice = Some("A render is already running".into());
            return;
        }
        self.capture_plugins();
        let project = self.project.clone();
        let catalog = self.catalog.clone();
        let rate = self.media.rate();
        let mut clips = std::collections::HashMap::new();
        let mut waiting = 0;
        let keys = project.tracks.iter().flat_map(|t| &t.items).filter_map(Item::audio_key);
        for p in project.media().map(Path::to_path_buf).chain(keys) {
            match self.media.get(&p) {
                Some(c) => {
                    clips.insert(p, c);
                }
                None => waiting += 1,
            }
        }
        if waiting > 0 {
            self.notice = Some(format!("{waiting} file(s) are still loading or missing; render again once they're ready"));
            return;
        }
        let (done, rx) = std::sync::mpsc::channel();
        let wake = self.waker.clone();
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || {
                let out = daw_engine::render(&project, rate, &catalog, |p| clips.get(p).cloned(), |_| {});
                let written = if crate::video::renders_video(&path) {
                    crate::video::render(&project, rate, &out, &path, |_| {})
                } else {
                    daw_media::write_wav(&path, rate, &out, daw_media::WavFormat::Int24).map_err(|e| e.to_string())
                };
                let result = written.map(|_| (path, out.len() as f64 / 2.0 / rate as f64));
                let _ = done.send(result);
                if let Some(w) = wake {
                    w();
                }
            })
            .expect("spawn render thread");
        self.rendering = Some(rx);
        self.notice = Some("Rendering…".into());
    }

    /// Report a finished render. Returns whether one finished.
    pub fn render_poll(&mut self) -> bool {
        let Some(rx) = &self.rendering else { return false };
        let Ok(result) = rx.try_recv() else { return false };
        self.rendering = None;
        self.notice = Some(match result {
            Ok((path, secs)) => format!("Rendered {secs:.1} s to {}", path.display()),
            Err(e) => format!("Render failed: {e}"),
        });
        true
    }
}
