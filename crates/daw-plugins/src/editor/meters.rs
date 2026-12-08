//! An open editor's meters and spectra: what the audio thread sends while it's watched, read
//! through the same analysers the app runs, into the editor's displays.

use crate::effect::{SHOWING, Watch};
use daw_core::fx::{AnalyserSettings, WATCH_BANDS};
use daw_dsp::analysis::{Loudness, Spectrum, blocks};
use daw_gui::fx_lives::FxLives;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub(crate) struct Meters {
    taps: Option<rtrb::Consumer<f32>>,
    rate: f64,
    resolution: u8,
    /// The effect's output, input and sidechain key.
    spectra: [Spectrum; 3],
    shown: [[f32; WATCH_BANDS]; 3],
    loudness: Loudness,
    readings: [f32; 4],
    stats: [f32; 4],
    paused: bool,
    last: Instant,
}

const QUIET: [f32; 4] = [f32::NEG_INFINITY; 4];
const NO_STATS: [f32; 4] = [f32::NEG_INFINITY, f32::NEG_INFINITY, 0.0, f32::NEG_INFINITY];

fn spectra(rate: f64, resolution: u8) -> [Spectrum; 3] {
    std::array::from_fn(|_| Spectrum::points(rate, AnalyserSettings::RESOLUTIONS[resolution as usize]))
}

impl Meters {
    pub(crate) fn new(rate: f64, settings: AnalyserSettings) -> Meters {
        Meters { taps: None, rate, resolution: settings.resolution, spectra: spectra(rate, settings.resolution), shown: [[0.0; WATCH_BANDS]; 3], loudness: Loudness::new(rate), readings: QUIET, stats: NO_STATS, paused: false, last: Instant::now() }
    }

    pub(crate) fn reset_loudness(&mut self) {
        self.loudness = Loudness::new(self.rate);
        (self.readings, self.stats) = (QUIET, NO_STATS);
    }

    pub(crate) fn pause_loudness(&mut self, on: bool) {
        self.paused = on;
    }

    /// Read what the audio thread sent since the last frame into `lives`, at `rate` with the
    /// analyser set as `settings`. Returns whether anything shown is still moving.
    pub(crate) fn follow(&mut self, w: &Watch, settings: AnalyserSettings, rate: f64, lives: &FxLives) -> bool {
        w.asked.store(settings.pack() | SHOWING, Ordering::Relaxed);
        if rate != self.rate || settings.resolution != self.resolution {
            (self.rate, self.resolution) = (rate, settings.resolution);
            self.spectra = spectra(rate, settings.resolution);
            self.reset_loudness();
        }
        self.spectra.iter_mut().for_each(|s| s.follow(settings));
        if self.taps.as_ref().is_none_or(rtrb::Consumer::is_abandoned) {
            self.taps = w.taps.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
        let (spectra, loudness, paused) = (&mut self.spectra, &mut self.loudness, self.paused);
        let (readings, stats) = (&mut self.readings, &mut self.stats);
        let heard = self.taps.as_mut().map_or([false; 3], |t| {
            blocks(t, |tag, l, r| {
                if tag == daw_dsp::analysis::POST && !paused && loudness.push(l, r) {
                    *readings = loudness.readings();
                    *stats = loudness.stats();
                }
                if let Some(s) = spectra.get_mut(tag as usize) {
                    s.push(0.5 * (l + r));
                }
            })
        });
        let mut moving = heard.iter().any(|&h| h);
        for ((sp, shown), (got, wanted)) in self.spectra.iter_mut().zip(&mut self.shown).zip(heard.into_iter().zip([true, settings.pre, settings.key])) {
            if got && wanted {
                sp.run(shown);
            } else if !wanted {
                shown.fill(0.0);
            } else {
                moving |= sp.fade(shown);
            }
        }
        let bits = |a: &std::sync::atomic::AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        let (input, output) = (bits(&w.input), w.output.each_ref().map(bits));
        let n = (w.count.load(Ordering::Relaxed) as usize).min(daw_dsp::METERS);
        let changes: [f32; daw_dsp::METERS] = std::array::from_fn(|i| f32::from_bits(w.changes[i].load(Ordering::Relaxed)));
        let now = Instant::now();
        let dt = now.duration_since(std::mem::replace(&mut self.last, now)).as_secs_f32().min(0.25);
        lives.apply_output(output, dt);
        lives.apply_watch(Some((&self.shown[0], &changes[..n], input)));
        lives.apply_watch_more(&self.shown[1], &self.shown[2]);
        lives.apply_loudness(self.readings, self.stats);
        moving || output.iter().any(|&p| p > 0.0)
    }

    /// The effect's output spectrum as last shown, 0 to 1 a band.
    pub(crate) fn output(&self) -> &[f32] {
        &self.shown[0]
    }

    /// Stop the audio thread sending, and leave the blocks for the next editor.
    pub(crate) fn close(&mut self, w: &Watch) {
        w.asked.store(0, Ordering::Relaxed);
        let mut slot = w.taps.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = self.taps.take().filter(|t| !t.is_abandoned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::{Runner, Shared, kind_by_id};

    #[test]
    fn an_open_editor_sees_the_effects_sound_and_a_closed_one_costs_nothing() {
        let shared = Shared::new(kind_by_id("rs.daw.compressor").unwrap());
        let mut runner = Runner::new(shared.clone(), 48_000.0);
        let settings = AnalyserSettings { pre: true, ..AnalyserSettings::default() };
        let mut meters = Meters::new(48_000.0, settings);
        let lives = FxLives::default();
        let sine: Vec<f32> = (0..4096).map(|i| (i as f32 / 48_000.0 * 1000.0 * std::f32::consts::TAU).sin() * 0.5).collect();
        let run = |runner: &mut Runner| {
            let mut out = [vec![0.0; sine.len()], vec![0.0; sine.len()]];
            let [l, r] = &mut out;
            runner.process(&[&sine, &sine], &mut [l, r], None, None);
        };
        run(&mut runner);
        assert_eq!(shared.watch.heard.load(Ordering::Relaxed), 0, "nothing is sent until an editor shows");
        meters.follow(&shared.watch, settings, 48_000.0, &lives);
        run(&mut runner);
        assert!(meters.follow(&shared.watch, settings, 48_000.0, &lives));
        let top = |s: &[f32; WATCH_BANDS]| s.iter().copied().fold(0.0f32, f32::max);
        assert!(top(&meters.shown[0]) > 0.5 && top(&meters.shown[1]) > 0.5, "the output and input spectra show the tone");
        meters.close(&shared.watch);
        assert!(shared.watch.taps.lock().unwrap().is_some(), "the next editor gets the blocks");
        let heard = shared.watch.heard.load(Ordering::Relaxed);
        run(&mut runner);
        assert_eq!(shared.watch.heard.load(Ordering::Relaxed), heard);
    }
}
