//! EQ match: a track's sound before its EQ and a reference track's sound are rendered on a
//! thread, and bells are added to the EQ so the first comes out shaped like the second.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::fx::{Builtin, EQ_BANDS, Eq, EqBand};
use daw_core::{Project, TrackId};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Receiver;

/// The most of each track listened to, from its first item.
const LISTEN_SECS: f64 = 90.0;
/// The most bands one match adds.
const MOST: usize = 8;

pub struct Matching {
    pub track: TrackId,
    slot: usize,
    reference: String,
    done: Receiver<Result<Vec<EqBand>, String>>,
}

impl State {
    /// Start matching the EQ in `slot` of track `id` to the sound of track `reference`.
    pub fn eq_match(&mut self, id: TrackId, slot: usize, reference: TrackId) -> Result<(), String> {
        if self.matching.is_some() {
            return Err("An EQ is already matching".into());
        }
        if id == reference {
            return Err("Pick another track to match".into());
        }
        let Some(Builtin::Eq(eq)) = self.chain(Some(id)).get(slot).and_then(|f| f.builtin) else { return Err("That effect isn't an EQ".into()) };
        let free = eq.bands.iter().filter(|b| !b.used).count().min(MOST);
        if free == 0 {
            return Err(format!("The EQ has all {EQ_BANDS} bands in use"));
        }
        self.capture_plugins();
        let mut before = self.project.clone();
        if let Some(t) = before.track_mut(id) {
            t.fx.truncate(slot);
            t.automation.retain(|l| !matches!(l.target, daw_core::automation::Target::Param { fx, .. } if fx as usize >= slot));
        }
        let mine = daw_core::freeze::alone(&before, id)?;
        let theirs = daw_core::freeze::alone(&self.project, reference)?;
        let name = self.project.track(reference).map_or(String::new(), |t| t.name.clone());
        let mut clips = HashMap::new();
        for p in [&mine.0, &theirs.0] {
            let keys = p.tracks.iter().flat_map(|t| &t.items).filter_map(daw_core::Item::audio_key);
            for path in p.media().map(Path::to_path_buf).chain(keys) {
                let c = self.media.get(&path).ok_or_else(|| format!("{} is still loading; match again once it's ready", path.display()))?;
                clips.insert(path, c);
            }
        }
        let (catalog, rate, wake) = (self.catalog.clone(), self.media.rate(), self.waker.clone());
        let (tx, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("eq-match".into())
            .spawn(move || {
                let freqs = daw_dsp::eqmatch::freqs();
                let spectrum = |(p, start, end): &(Project, f64, f64)| {
                    let out = daw_engine::render_range(p, rate, &catalog, |path| clips.get(path).cloned(), (*start, end.min(start + LISTEN_SECS)), 0.0, |_| {});
                    daw_engine::average_spectrum(&out, rate, &freqs)
                };
                let (from, to) = (spectrum(&mine), spectrum(&theirs));
                let result = if from.iter().chain(&to).all(|v| *v < -150.0) {
                    Err("There's no sound to match".to_string())
                } else {
                    Ok(daw_dsp::eqmatch::fit(&eq, &from, &to, rate as f32, free))
                };
                let _ = tx.send(result);
                if let Some(w) = wake {
                    w();
                }
            })
            .map_err(|e| e.to_string())?;
        self.matching = Some(Matching { track: id, slot, reference: name, done });
        self.notice = Some("Matching the EQ…".into());
        Ok(())
    }

    /// Add bands to the EQ at `slot` of `owner`'s chain that follow `points`, (frequency, dB)
    /// pairs, in one undo step. Returns how many.
    pub fn eq_sketch_apply(&mut self, owner: Option<daw_core::TrackId>, slot: usize, points: &[[f32; 2]]) -> usize {
        let Some(eq) = crate::views::fxkit::read::<Eq>(self, owner, slot) else { return 0 };
        let free = eq.bands.iter().filter(|b| !b.used).count();
        let bands = daw_dsp::eqmatch::fit_curve(&eq, points, self.media.rate() as f32, free.min(8));
        let n = bands.len();
        if n > 0 {
            crate::views::fxkit::change::<Eq>(self, owner, slot, "Sketch", Gesture::Step, |e| {
                for b in bands {
                    e.add(b);
                }
            });
        }
        n
    }

    /// Put a finished match's bands into the EQ. Returns whether one finished.
    pub fn eq_match_poll(&mut self) -> bool {
        let Some(m) = &self.matching else { return false };
        let Ok(result) = m.done.try_recv() else { return false };
        let (id, slot, reference) = (m.track, m.slot, m.reference.clone());
        self.matching = None;
        match result {
            Ok(bands) if bands.is_empty() => self.notice = Some(format!("Already sounds like {reference}")),
            Ok(bands) => {
                let n = bands.len();
                crate::views::fxkit::change::<Eq>(self, Some(id), slot, "EQ match", Gesture::Step, |e| {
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
    fn matching_adds_bands_that_shape_one_track_like_another() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (bass, drums) = (s.project.tracks[1].id, s.project.tracks[0].id);
        s.add_fx(Some(bass), "EQ");
        assert!(s.eq_match(bass, 0, bass).is_err(), "not with itself");
        s.eq_match(bass, 0, drums).unwrap();
        assert!(s.eq_match(bass, 0, drums).is_err(), "one at a time");
        let started = std::time::Instant::now();
        while !s.eq_match_poll() {
            assert!(started.elapsed().as_secs() < 60, "the match finishes");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let Some(Builtin::Eq(e)) = s.chain(Some(bass))[0].builtin else { panic!() };
        let used = e.bands.iter().filter(|b| b.used).count();
        assert!(used > 0 && used <= MOST, "{used} bands, {:?}", s.notice);
        s.undo();
        let Some(Builtin::Eq(e)) = s.chain(Some(bass))[0].builtin else { panic!() };
        assert!(e.bands.iter().all(|b| !b.used), "a match undoes in one step");
    }
}
