//! EQ match: a track's sound before its EQ and a reference track's sound, or an audio file,
//! are rendered on a thread, and bells are added to the EQ so the first comes out shaped like
//! the second.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::fx::{Builtin, EQ_BANDS, Eq, EqBand};
use daw_core::{Project, TrackId};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// The most of each track listened to, from its first item.
const LISTEN_SECS: f64 = 90.0;
/// The most bands one match adds unless asked for more or fewer.
pub const MOST: usize = 8;
/// The band counts a match can be asked for, from the main shape to the smallest differences.
pub const DETAIL: [usize; 4] = [4, 8, 12, 16];

/// What an EQ match makes the sound like.
#[derive(Clone, Debug)]
pub enum MatchReference {
    Track(TrackId),
    File(PathBuf),
}

pub struct Matching {
    pub track: Option<TrackId>,
    revision: u64,
    slot: usize,
    reference: String,
    done: Receiver<Result<Vec<EqBand>, String>>,
}

impl State {
    /// Start matching the EQ in `slot` of track `id` to the sound of `reference`, adding up to
    /// `bands` bands ([`MOST`] when not given).
    pub fn eq_match(&mut self, id: Option<TrackId>, slot: usize, reference: MatchReference, bands: Option<usize>) -> Result<(), String> {
        if !self.fx_path(id).is_empty() {
            return Err("Match a top-level EQ outside the container".into());
        }
        if self.matching.is_some() {
            return Err("An EQ is already matching".into());
        }
        if matches!(reference, MatchReference::Track(r) if Some(r) == id) {
            return Err("Pick another track to match".into());
        }
        let Some(Builtin::Eq(eq)) = self.chain(id).get(slot).and_then(|f| f.builtin) else { return Err("That effect isn't an EQ".into()) };
        let free = eq.bands.iter().filter(|b| !b.used).count().min(bands.unwrap_or(MOST).max(1));
        if free == 0 {
            return Err(format!("The EQ has all {EQ_BANDS} bands in use"));
        }
        self.capture_plugins();
        let mine = if let Some(id) = id {
            crate::freeze::alone_upto(&self.project, id, slot)?
        } else {
            let mut mix = self.project.clone();
            mix.master.fx.truncate(slot);
            let fx = &mix.master.fx;
            mix.master.automation.retain(|l| matches!(l.target, daw_core::Target::Param { fx: id, .. } if fx.iter().any(|f| f.id == id)));
            mix.master.volume_db = 0.0;
            mix.master.pan = 0.0;
            mix.master.mute = false;
            let start = mix.tracks.iter().flat_map(|t| &t.items).map(|i| i.position).reduce(f64::min).ok_or("No audio to match")?;
            let end = mix.end();
            (mix, start, end)
        };
        let (theirs, name) = match &reference {
            MatchReference::Track(r) => (Some(daw_core::freeze::alone(&self.project, *r)?), self.project.track(*r).map_or(String::new(), |t| t.name.clone())),
            MatchReference::File(path) => (None, path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())),
        };
        let file = match reference {
            MatchReference::File(path) => Some(path),
            MatchReference::Track(_) => None,
        };
        let clips = self.clips_for(std::iter::once(&mine.0).chain(theirs.as_ref().map(|t| &t.0))).map_err(|p| format!("{} is still loading; match again once it's ready", p[0].display()))?;
        let (catalog, rate) = (self.catalog.clone(), self.media.rate());
        let done = self.on_thread("eq-match", move || {
            let freqs = daw_dsp::eq_match::freqs();
            let spectrum = |(p, start, end): &(Project, f64, f64)| {
                let out = daw_engine::render_range(p, rate, &catalog, |path| clips.get(path).cloned(), (*start, end.min(start + LISTEN_SECS)), 0.0, |_| {});
                daw_engine::average_spectrum(&out, rate, &freqs)
            };
            let from = spectrum(&mine);
            let to = match (&theirs, &file) {
                (Some(t), _) => spectrum(t),
                (None, Some(path)) => {
                    let clip = daw_media::decode(path, rate).map_err(|e| format!("can't read {}: {e}", path.display()))?;
                    let mut out = vec![0.0f32; 2 * clip.frames().min((LISTEN_SECS * rate as f64) as usize)];
                    clip.read(0, &mut out);
                    daw_engine::average_spectrum(&out, rate, &freqs)
                }
                (None, None) => return Err("Nothing to match".to_string()),
            };
            if [&from, &to].iter().any(|s| !s.iter().any(|v| v.is_finite() && *v >= -150.0)) {
                Err("There's no sound to match".to_string())
            } else {
                Ok(daw_dsp::eq_match::fit(&eq, &from, &to, rate as f32, free))
            }
        })?;
        self.matching = Some(Matching { track: id, revision: self.history.revision(), slot, reference: name, done });
        self.notice = Some("Matching the EQ…".into());
        Ok(())
    }

    /// Add bands to the EQ at `slot` of `owner`'s chain that follow `points`, (frequency, dB)
    /// pairs, in one undo step. Returns how many.
    pub fn eq_sketch_apply(&mut self, owner: Option<daw_core::TrackId>, slot: usize, points: &[[f32; 2]]) -> usize {
        let rate = self.media.rate() as f32;
        daw_gui::editors::eq::sketch(self, owner, slot, points, rate)
    }

    /// Put a finished match's bands into the EQ. Returns whether one finished.
    pub fn eq_match_poll(&mut self) -> bool {
        let Some(m) = &self.matching else { return false };
        let result = match m.done.try_recv() {
            Ok(_) if m.revision != self.history.revision() || !self.fx_path(m.track).is_empty() => Err("Project changed during analysis. Match again.".into()),
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("Analysis worker stopped".into()),
        };
        let (id, slot, reference) = (m.track, m.slot, m.reference.clone());
        self.matching = None;
        match result {
            Ok(bands) if bands.is_empty() => self.notice = Some(format!("Already sounds like {reference}")),
            Ok(bands) => {
                let n = bands.len();
                crate::views::fx_kit::change::<Eq>(self, id, slot, "EQ match", Gesture::Step, |e| {
                    for b in bands {
                        e.add(b);
                    }
                });
                self.notice = Some(format!("Matched to {reference} with {n} bands"));
            }
            Err(e) => self.notice = Some(format!("Couldn't match: {e}")),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_match_runs_offline_and_undo_preserves_the_chain() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.mastering_chain();
        let before = s.project.master.fx.clone();
        s.eq_match(None, 0, MatchReference::Track(s.project.tracks[1].id), Some(4)).unwrap();
        let start = std::time::Instant::now();
        while !s.eq_match_poll() {
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_ne!(s.project.master.fx, before, "{:?}", s.notice);
        s.undo();
        assert_eq!(s.project.master.fx, before);
    }

    #[test]
    fn matching_adds_bands_that_shape_one_track_like_another() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (bass, drums) = (s.project.tracks[1].id, s.project.tracks[0].id);
        s.add_fx(Some(bass), "EQ");
        assert!(s.eq_match(Some(bass), 0, MatchReference::Track(bass), None).is_err(), "not with itself");
        s.eq_match(Some(bass), 0, MatchReference::Track(drums), Some(4)).unwrap();
        assert!(s.eq_match(Some(bass), 0, MatchReference::Track(drums), None).is_err(), "one at a time");
        let started = std::time::Instant::now();
        while !s.eq_match_poll() {
            assert!(started.elapsed().as_secs() < 60, "the match finishes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let Some(Builtin::Eq(e)) = s.chain(Some(bass))[0].builtin else { panic!() };
        let used = e.bands.iter().filter(|b| b.used).count();
        assert!(used > 0 && used <= 4, "{used} bands, as many as asked at most, {:?}", s.notice);
        s.undo();
        let Some(Builtin::Eq(e)) = s.chain(Some(bass))[0].builtin else { panic!() };
        assert!(e.bands.iter().all(|b| !b.used), "a match undoes in one step");
    }
}
