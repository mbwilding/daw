//! Freezing a track: its render is made on a thread, then plays in its place.

use crate::app::State;
use daw_core::freeze::Frozen;
use daw_core::{Edit, Project, TrackId};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Seconds rendered past a frozen track's last item, for reverb and delay tails.
const TAIL: f64 = 4.0;

pub struct Freezing {
    pub track: TrackId,
    revision: u64,
    done: Receiver<Result<Frozen, String>>,
}

impl State {
    pub fn toggle_freeze(&mut self, id: TrackId) {
        match self.project.track(id).map(|t| t.frozen.is_some()) {
            Some(true) => self.edit("Unfreeze", Edit::Freeze { id, frozen: None }),
            Some(false) => {
                if let Err(e) = self.freeze(id) {
                    self.notice = Some(e);
                }
            }
            None => {}
        }
    }

    /// Start rendering track `id` to freeze it.
    pub fn freeze(&mut self, id: TrackId) -> Result<(), String> {
        if self.freezing.is_some() {
            return Err("A track is already freezing".into());
        }
        self.capture_plugins();
        let (alone, start, end) = daw_core::freeze::source(&self.project, id)?;
        let clips = self.clips_for([&alone]).map_err(|p| format!("{} is still loading; freeze again once it's ready", p[0].display()))?;
        let path = self.frozen_path(id).ok_or("There's nowhere to keep the render")?;
        let (catalog, rate) = (self.catalog.clone(), self.media.rate());
        let done = self.on_thread("freeze", move || {
            let out = daw_engine::render_range(&alone, rate, &catalog, |p| clips.get(p).cloned(), (start, end), TAIL, |_| {});
            let quiet = out.as_chunks::<2>().0.iter().rposition(|f| f[0].abs().max(f[1].abs()) > 1e-5).map_or(0, |i| i + 1);
            let keep = quiet.max(((end - start) * rate as f64) as usize).min(out.len() / 2);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|e| e.to_string())
                .and_then(|()| daw_media::write_wav(&path, rate, &out[..keep * 2], daw_media::WavFormat::Float32).map_err(|e| e.to_string()))
                .map(|()| Frozen { path, start, length: keep as f64 / rate as f64 })
        })?;
        self.freezing = Some(Freezing { track: id, revision: self.history.revision(), done });
        self.notice = Some("Freezing…".into());
        Ok(())
    }

    /// Run `work` on a thread called `name`, and wake the window once its result is sent.
    pub(crate) fn on_thread<T: Send + 'static>(&self, name: &str, work: impl FnOnce() -> T + Send + 'static) -> Result<Receiver<T>, String> {
        let wake = self.waker.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = tx.send(work());
                if let Some(w) = wake {
                    w();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }

    /// Where a track's render goes: a Frozen folder beside the project, or the data folder
    /// before it's saved.
    fn frozen_path(&self, id: TrackId) -> Option<PathBuf> {
        let name = file_name(&self.project.track(id)?.name);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = match self.path.as_ref().and_then(|p| p.parent()) {
            Some(d) => d.join("Frozen"),
            None => crate::dirs::data()?.join("frozen"),
        };
        Some(dir.join(format!("{name} {}-{stamp}.wav", id.0)))
    }

    /// Put a finished render in place. Returns whether one finished.
    pub fn freeze_poll(&mut self) -> bool {
        let Some(f) = &self.freezing else { return false };
        let result = match f.done.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("Render worker stopped".into()),
        };
        let stale = f.revision != self.history.revision();
        let id = f.track;
        self.freezing = None;
        match result {
            Ok(frozen) if stale => {
                self.notice = Some(format!("Project changed during freeze. Kept the render at {}", frozen.path.display()));
            }
            Ok(frozen) => {
                self.edit("Freeze", Edit::Freeze { id, frozen: Some(frozen) });
                let name = self.project.track(id).map_or(String::new(), |t| t.name.clone());
                self.notice = Some(format!("Froze {name}"));
            }
            Err(e) => self.notice = Some(format!("Couldn't freeze: {e}")),
        }
        true
    }
}

/// A track's name as it can go into a file name: letters, digits, spaces and hyphens.
pub(crate) fn file_name(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').collect::<String>().trim().to_string()
}

/// Track `id` alone, as [`daw_core::freeze::alone`] gives it, with only its first `keep`
/// effects and without the automation of those it drops.
pub(crate) fn alone_upto(p: &Project, id: TrackId, keep: usize) -> Result<(Project, f64, f64), String> {
    let (mut alone, start, end) = daw_core::freeze::alone(p, id)?;
    if let Some(t) = alone.tracks.first_mut() {
        t.fx.truncate(keep);
        let fx = &t.fx;
        t.automation.retain(|l| !matches!(l.target, daw_core::automation::Target::Param { fx: f, .. } if !fx.iter().any(|s| s.id == f)));
    }
    Ok((alone, start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn freeze_ignores_stale_results_and_releases_failed_workers() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        let (tx, done) = std::sync::mpsc::channel();
        s.freezing = Some(Freezing { track: id, revision: s.history.revision(), done });
        s.edit("Volume", Edit::Volume { id, db: -3.0 });
        tx.send(Ok(Frozen { path: "old.wav".into(), start: 0.0, length: 1.0 })).unwrap();
        assert!(s.freeze_poll());
        assert!(s.project.track(id).unwrap().frozen.is_none());
        let (_, done) = std::sync::mpsc::channel();
        s.freezing = Some(Freezing { track: id, revision: s.history.revision(), done });
        assert!(s.freeze_poll());
        assert!(s.freezing.is_none());
    }

    #[test]
    fn a_frozen_track_sounds_as_it_did_and_thaws() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[1].id;
        let fx = daw_core::FxSlot::builtin(daw_core::Builtin::new("Saturation").unwrap());
        s.edit("FX", Edit::SetFx { owner: Some(id), fx: vec![fx] });
        s.edit("Volume", Edit::Volume { id, db: -6.0 });
        s.project.tracks[1].polarity = true;
        s.project.tracks[1].pan_law = Some(daw_core::strip::PanLaw::Minus3);
        let solo = daw_core::render::soloed(&s.project, Some(id));
        let rate = s.media.rate();
        let clips = |p: &Path| s.media.get(p);
        let live = daw_engine::render_range(&solo, rate, &s.catalog, clips, (0.0, 8.0), 0.0, |_| {});

        s.path = Some(daw_core::scratch::path("daw-freeze").join("Song.daw"));
        s.freeze(id).unwrap();
        let started = std::time::Instant::now();
        while !s.freeze_poll() {
            assert!(started.elapsed().as_secs() < 30, "the freeze finishes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let frozen = s.project.track(id).unwrap().frozen.clone().expect("frozen");
        assert!(frozen.path.starts_with(s.path.as_ref().unwrap().parent().unwrap().join("Frozen")));
        let clip = std::sync::Arc::new(daw_media::load(&frozen.path, rate, None).expect("the render loads"));
        s.media.insert(clip);

        s.project.tracks[1].polarity = true;
        s.project.tracks[1].pan_law = Some(daw_core::strip::PanLaw::Minus3);
        let solo = daw_core::render::soloed(&s.project, Some(id));
        let clips = |p: &Path| s.media.get(p);
        let played = daw_engine::render_range(&solo, rate, &s.catalog, clips, (0.0, 8.0), 0.0, |_| {});
        let worst = live.iter().zip(&played).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst < 1e-4, "frozen plays as live did, off by {worst}");
        assert!(live.iter().any(|v| v.abs() > 0.01), "and isn't silence");

        s.toggle_freeze(id);
        assert!(s.project.track(id).unwrap().frozen.is_none());
        s.undo();
        assert!(s.project.track(id).unwrap().frozen.is_some(), "thawing undoes");
        let _ = std::fs::remove_dir_all(s.path.unwrap().parent().unwrap());
    }
}
