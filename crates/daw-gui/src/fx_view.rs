//! What each person sees of the effect editors' frequency displays, none of it in the project:
//! how far each display is zoomed, the EQ bands picked together, the spectrum compared with the
//! open effect's and where the two collide, saved reference spectra, Spectrum Grab after
//! hovering, and the multiband's display range.

use crate::fx_host::FxHost;
use crate::fx_kit::FreqView;
use daw_core::TrackId;
use daw_core::fx::{AnalyzerSettings, Eq, WATCH_BANDS, WATCH_HIGH, WATCH_LOW};
use rune_ui::TextEdit;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The multiband display's ranges either side of 0 dB.
pub const MB_RANGES: [f32; 4] = [3.0, 6.0, 12.0, 30.0];
/// How long the pointer rests over the EQ's spectrum before it freezes for grabbing, in seconds.
pub const GRAB_AFTER: f32 = 1.0;
/// How far the pointer may drift and still count as resting.
pub const STILL: f32 = 4.0;

/// Another sound to show behind an EQ's curve and find collisions with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum External {
    /// A track's sound after its effects.
    Track(TrackId),
    /// An effect's output: its track (none for the master) and its id in the chain.
    Fx(Option<TrackId>, u32),
}

/// A spectrum kept to compare with later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub name: String,
    /// Each band's level in dB, with `tilt` dB per octave about 1 kHz added.
    pub db: Vec<f32>,
    pub tilt: f32,
    #[serde(default)]
    pub shown: bool,
}

impl Reference {
    /// The spectrum the analyzer shows now, `levels` 0 to 1 over its range, kept as `name`.
    pub fn take(name: String, levels: &[f32], a: AnalyzerSettings) -> Reference {
        let floor = -AnalyzerSettings::RANGES[a.range as usize];
        Reference { name, db: levels.iter().map(|v| floor - v * floor).collect(), tilt: AnalyzerSettings::TILTS[a.tilt as usize], shown: true }
    }

    /// Each band's center and height 0 to 1 as the analyzer set as `a` would show it.
    pub fn levels(&self, a: AnalyzerSettings) -> impl Iterator<Item = (f32, f32)> + '_ {
        let floor = -AnalyzerSettings::RANGES[a.range as usize];
        let tilt = AnalyzerSettings::TILTS[a.tilt as usize] - self.tilt;
        let n = self.db.len().max(1) as f32;
        self.db.iter().enumerate().map(move |(i, db)| {
            let f = WATCH_LOW * (WATCH_HIGH / WATCH_LOW).powf((i as f32 + 0.5) / n);
            (f, ((db + tilt * (f / 1000.0).log2() - floor) / -floor).clamp(0.0, 1.0))
        })
    }
}

pub struct FxView {
    /// How far each display is zoomed, by its effect's chain and id; the whole range when
    /// missing.
    pub zoom: HashMap<(Option<TrackId>, u32), FreqView>,
    pub zoom_from: Option<FreqView>,
    /// EQ bands picked along with the selected one, a bit each.
    pub eq_picked: u32,
    /// The EQ as it was when a drag of several bands began.
    pub eq_from: Option<Eq>,
    /// The rectangle being dragged out over the EQ to pick bands: where it began and is now.
    pub eq_rect: Option<[f32; 4]>,
    pub external: Option<External>,
    /// Show where the EQ's sound and the external one collide.
    pub collide: bool,
    pub refs: Vec<Reference>,
    pub refs_loaded: bool,
    /// The name a spectrum is being saved under, while asking for it.
    pub naming: Option<TextEdit>,
    /// The open EQ's output spectrum as last measured, to keep as a reference.
    pub last: [f32; WATCH_BANDS],
    pub grab_on_hover: bool,
    /// Where the pointer is over the EQ's display, and where and how long it has rested.
    pub pointer: Option<[f32; 2]>,
    pub rest: Option<([f32; 2], f32)>,
    /// The spectrum froze for grabbing after the pointer rested over it.
    pub hover_grab: bool,
    pub mb_range: f32,
    /// A multiband band's output level and pan as an Alt drag of its level began.
    pub mb_level_from: Option<(f32, f32)>,
}

impl Default for FxView {
    fn default() -> Self {
        FxView {
            zoom: HashMap::new(),
            zoom_from: None,
            eq_picked: 0,
            eq_from: None,
            eq_rect: None,
            external: None,
            collide: true,
            refs: Vec::new(),
            refs_loaded: false,
            naming: None,
            last: [0.0; WATCH_BANDS],
            grab_on_hover: true,
            pointer: None,
            rest: None,
            hover_grab: false,
            mb_range: 30.0,
            mb_level_from: None,
        }
    }
}

impl FxView {
    /// The part of the frequencies the display of effect `id` in `owner`'s chain shows.
    pub fn view(&self, owner: Option<TrackId>, id: u32) -> FreqView {
        self.zoom.get(&(owner, id)).copied().unwrap_or(FreqView::FULL)
    }

    pub fn set_view(&mut self, key: (Option<TrackId>, u32), v: FreqView) {
        if v.is_full() {
            self.zoom.remove(&key);
        } else {
            self.zoom.insert(key, v);
        }
    }

    /// Follow the pointer over the EQ's spectrum, `over` while it's there: once it has rested
    /// [`GRAB_AFTER`] the spectrum freezes for grabbing until it leaves or a peak is grabbed.
    /// Returns whether that changed.
    pub fn follow_hover(&mut self, over: bool, dt: f32) -> bool {
        let Some(p) = self.pointer.filter(|_| over) else {
            self.pointer = None;
            self.rest = None;
            return std::mem::take(&mut self.hover_grab);
        };
        match &mut self.rest {
            Some((at, held)) if (at[0] - p[0]).hypot(at[1] - p[1]) <= STILL => *held += dt,
            rest => *rest = Some((p, 0.0)),
        }
        let ready = self.grab_on_hover && self.rest.is_some_and(|(_, held)| held >= GRAB_AFTER);
        if ready && !self.hover_grab {
            self.hover_grab = true;
            return true;
        }
        false
    }

    /// A peak was grabbed: let the spectrum go until the pointer rests again somewhere else.
    pub fn grabbed(&mut self) {
        self.hover_grab = false;
        self.rest = self.pointer.map(|p| (p, f32::NEG_INFINITY));
    }
}

/// The part of the frequencies the display of the effect in `owner`'s chain at `slot` shows.
pub fn view_at<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize) -> FreqView {
    s.fx_id(owner, slot).map_or(FreqView::FULL, |id| s.ui().fx_view.view(owner, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_over_the_spectrum_freezes_it_until_a_peak_is_grabbed_or_the_pointer_leaves() {
        let mut v = FxView { pointer: Some([100.0, 50.0]), ..FxView::default() };
        assert!(!v.follow_hover(true, 0.0), "the rest begins");
        assert!(!v.follow_hover(true, 0.5));
        assert!(!v.follow_hover(true, 0.4) && !v.hover_grab, "not yet");
        assert!(v.follow_hover(true, 0.2) && v.hover_grab, "after resting a second it freezes");
        v.pointer = Some([180.0, 40.0]);
        assert!(!v.follow_hover(true, 0.1) && v.hover_grab, "moving to a peak keeps it frozen");
        v.grabbed();
        assert!(!v.hover_grab);
        assert!(!v.follow_hover(true, 5.0) && !v.hover_grab, "it waits for the pointer to move and rest again");
        v.pointer = Some([300.0, 40.0]);
        v.follow_hover(true, 0.0);
        assert!(v.follow_hover(true, 1.1));
        assert!(v.follow_hover(false, 0.1) && !v.hover_grab && v.pointer.is_none(), "leaving lets it go");
        let mut off = FxView { pointer: Some([1.0, 1.0]), grab_on_hover: false, ..FxView::default() };
        off.follow_hover(true, 0.0);
        assert!(!off.follow_hover(true, 3.0), "turned off, resting does nothing");
    }

    #[test]
    fn a_reference_keeps_its_levels_across_analyzer_ranges_and_tilts() {
        let a = AnalyzerSettings::default();
        let levels: Vec<f32> = (0..WATCH_BANDS).map(|i| i as f32 / WATCH_BANDS as f32).collect();
        let r = Reference::take("Vocal".into(), &levels, a);
        let back: Vec<f32> = r.levels(a).map(|(_, v)| v).collect();
        assert!(back.iter().zip(&levels).all(|(x, y)| (x - y).abs() < 1e-4), "read back as taken");
        let wide = AnalyzerSettings { range: 2, ..a };
        let (_, mid) = r.levels(wide).nth(WATCH_BANDS / 2).unwrap();
        assert!(mid > levels[WATCH_BANDS / 2], "a deeper range draws the same level higher");
        let flat = AnalyzerSettings { tilt: 0, ..a };
        let (f, top) = r.levels(flat).last().unwrap();
        assert!(f > 10_000.0 && top < levels[WATCH_BANDS - 1], "less tilt draws the highs lower");
        let json = serde_json::to_string(&vec![r.clone()]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Reference>>(&json).unwrap(), vec![r]);
    }
}
