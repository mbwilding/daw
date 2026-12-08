//! What each person sees of the effect editors' frequency displays, none of it in the project:
//! how far each display is zoomed, the EQ bands picked together, the spectrum compared with the
//! open effect's and where the two collide, saved reference spectra, Spectrum Grab after
//! hovering, and the multiband's display range.

use super::fx_kit::FreqView;
use crate::app::State;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Eq, Trigger};
use daw_engine::{AnalyserSettings, Analysis, WATCH_BANDS, WATCH_HIGH, WATCH_LOW};
use rune_ui::TextEdit;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The multiband display's ranges either side of 0 dB.
pub const MB_RANGES: [f32; 4] = [3.0, 6.0, 12.0, 30.0];
/// How long the pointer rests over the EQ's spectrum before it freezes for grabbing, in seconds.
pub const GRAB_AFTER: f32 = 1.0;
/// How far the pointer may drift and still count as resting.
const STILL: f32 = 4.0;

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
    /// The spectrum the analyser shows now, `levels` 0 to 1 over its range, kept as `name`.
    pub fn take(name: String, levels: &[f32], a: AnalyserSettings) -> Reference {
        let floor = -AnalyserSettings::RANGES[a.range as usize];
        Reference { name, db: levels.iter().map(|v| floor - v * floor).collect(), tilt: AnalyserSettings::TILTS[a.tilt as usize], shown: true }
    }

    /// Each band's centre and height 0 to 1 as the analyser set as `a` would show it.
    pub fn levels(&self, a: AnalyserSettings) -> impl Iterator<Item = (f32, f32)> + '_ {
        let floor = -AnalyserSettings::RANGES[a.range as usize];
        let tilt = AnalyserSettings::TILTS[a.tilt as usize] - self.tilt;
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
    refs_loaded: bool,
    /// The name a spectrum is being saved under, while asking for it.
    pub naming: Option<TextEdit>,
    /// The open EQ's output spectrum as last measured, to keep as a reference.
    pub last: [f32; WATCH_BANDS],
    pub grab_on_hover: bool,
    /// Where the pointer is over the EQ's display, and where and how long it has rested.
    pub pointer: Option<[f32; 2]>,
    rest: Option<([f32; 2], f32)>,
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

    /// The reference spectra kept on disk, read the first time they're wanted.
    pub fn load_refs(&mut self, may_read: bool) {
        if self.refs_loaded || !may_read {
            return;
        }
        self.refs_loaded = true;
        if let Some(text) = refs_path().and_then(|p| std::fs::read_to_string(p).ok()) {
            self.refs = serde_json::from_str(&text).unwrap_or_default();
        }
    }

    /// Keep the reference spectra on disk, when this app may write its own files.
    pub fn save_refs(&self, may_write: bool) {
        let Some(path) = refs_path().filter(|_| may_write) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.refs) {
            let _ = std::fs::write(path, text);
        }
    }
}

fn refs_path() -> Option<std::path::PathBuf> {
    crate::dirs::data().map(|d| d.join("spectra.json"))
}

/// The part of the frequencies the display of the effect in `owner`'s chain at `slot` shows.
pub fn view_at(s: &State, owner: Option<TrackId>, slot: usize) -> FreqView {
    s.chain(owner).get(slot).map_or(FreqView::FULL, |f| s.fx_view.view(owner, f.id))
}

/// The built-in in the effect editor, with its chain and slot.
pub fn focused(s: &State) -> Option<(Option<TrackId>, usize, Builtin)> {
    let owner = s.fx_owner()?;
    let slot = s.focused_fx(owner)?;
    Some((owner, slot, s.chain(owner).get(slot)?.builtin?))
}

/// Whether the effect editor shows an EQ, so its comparisons are wanted.
fn eq_open(s: &State) -> bool {
    s.dock == crate::app::Dock::Fx && matches!(focused(s), Some((_, _, Builtin::Eq(_))))
}

/// What the analyser should measure: as this person set it, frozen while grabbing after a
/// hover, and with what drives the detector while a side chain EQ is shown.
pub fn analyser_wanted(s: &State) -> AnalyserSettings {
    let mut a = s.analyser;
    if s.fx_view.hover_grab {
        a.freeze = true;
    }
    if s.dock == crate::app::Dock::Fx
        && let Some((_, _, b)) = focused(s)
        && b.side().is_some_and(|side| side.trigger == Trigger::Sound && side.eq.iter().any(|band| band.used))
    {
        a.pre = true;
        a.key = true;
    }
    a
}

/// Where the external spectrum comes from, for the engine: a track's position (none for the
/// master) and an effect's slot (none for the track's output), while an EQ is open and it
/// isn't that EQ.
pub fn other_target(s: &State) -> Option<(Option<usize>, Option<usize>)> {
    if !eq_open(s) {
        return None;
    }
    let (owner, slot, _) = focused(s)?;
    let index = |id: Option<TrackId>| -> Option<Option<usize>> {
        match id {
            Some(id) => s.project.index_of(id).map(Some),
            None => Some(None),
        }
    };
    match s.fx_view.external? {
        External::Track(id) if Some(id) != owner => Some((index(Some(id))?, None)),
        External::Fx(o, fx) => {
            let at = s.chain(o).iter().position(|f| f.id == fx)?;
            ((o, at) != (owner, slot)).then_some(())?;
            Some((index(o)?, Some(at)))
        }
        _ => None,
    }
}

/// The name an external source goes by.
pub fn external_name(s: &State, e: External) -> String {
    let track = |id: Option<TrackId>| id.and_then(|id| s.project.track(id)).map_or("Master", |t| t.name.as_str());
    match e {
        External::Track(id) => track(Some(id)).to_string(),
        External::Fx(o, fx) => {
            let at = s.chain(o).iter().position(|f| f.id == fx);
            let name = at.and_then(|k| s.chain(o).get(k)).map_or("Effect", |f| f.name.as_str());
            format!("{} · {name} {}", track(o), at.map_or(0, |k| k + 1))
        }
    }
}

/// Every other sound an EQ can compare with: each track's, and each other EQ's output.
pub fn externals(s: &State) -> Vec<External> {
    let open = focused(s).map(|(o, slot, _)| (o, s.chain(o).get(slot).map(|f| f.id)));
    let tracks = s.project.tracks.iter().filter(|t| open.is_none_or(|(o, _)| o != Some(t.id))).map(|t| External::Track(t.id));
    let fx = super::instances::instances(s, "EQ").filter_map(|(o, _, _, f)| (open != Some((o, Some(f.id)))).then_some(External::Fx(o, f.id)));
    tracks.chain(fx).collect()
}

/// A frame's share of the analysis for these displays: the external spectrum and collisions,
/// a spectrum kept as a reference, and Spectrum Grab after hovering. Returns whether the view
/// should be built again.
pub fn tick(s: &mut State, analysis: &Analysis, comparing: bool, dt: f32) -> bool {
    match comparing {
        true => s.fx_lives.apply_other(&analysis.watch_other, if s.fx_view.collide { &analysis.watch_collide[..] } else { &[] }),
        false => s.fx_lives.apply_other(&[], &[]),
    }
    let open = eq_open(s);
    if open {
        s.fx_view.last = analysis.watch;
    }
    let over = open && s.analyser.post && s.hovered("eq").is_some() && s.eq_grab.is_none();
    s.fx_view.follow_hover(over, dt)
}

/// Keep the open EQ's spectrum as the reference spectrum `name`, replacing one by that name,
/// on disk.
pub fn keep_reference(s: &mut State, name: String) {
    s.fx_view.load_refs(s.settings_loaded);
    let r = Reference::take(name, &s.fx_view.last, s.analyser);
    match s.fx_view.refs.iter_mut().find(|x| x.name == r.name) {
        Some(x) => *x = r,
        None => s.fx_view.refs.push(r),
    }
    s.fx_view.save_refs(s.settings_loaded);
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
    fn a_reference_keeps_its_levels_across_analyser_ranges_and_tilts() {
        let a = AnalyserSettings::default();
        let levels: Vec<f32> = (0..WATCH_BANDS).map(|i| i as f32 / WATCH_BANDS as f32).collect();
        let r = Reference::take("Vocal".into(), &levels, a);
        let back: Vec<f32> = r.levels(a).map(|(_, v)| v).collect();
        assert!(back.iter().zip(&levels).all(|(x, y)| (x - y).abs() < 1e-4), "read back as taken");
        let wide = AnalyserSettings { range: 2, ..a };
        let (_, mid) = r.levels(wide).nth(WATCH_BANDS / 2).unwrap();
        assert!(mid > levels[WATCH_BANDS / 2], "a deeper range draws the same level higher");
        let flat = AnalyserSettings { tilt: 0, ..a };
        let (f, top) = r.levels(flat).last().unwrap();
        assert!(f > 10_000.0 && top < levels[WATCH_BANDS - 1], "less tilt draws the highs lower");
        let json = serde_json::to_string(&vec![r.clone()]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Reference>>(&json).unwrap(), vec![r]);
    }

    #[test]
    fn the_external_spectrum_follows_its_source_and_never_the_open_eq() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.add_fx(Some(a), "EQ");
        s.add_fx(Some(b), "EQ");
        s.selected = Some(a);
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        assert_eq!(other_target(&s), None, "nothing chosen");
        s.fx_view.external = Some(External::Track(b));
        assert_eq!(other_target(&s), Some((Some(1), None)));
        let other = s.chain(Some(b))[0].id;
        s.fx_view.external = Some(External::Fx(Some(b), other));
        assert_eq!(other_target(&s), Some((Some(1), Some(0))));
        let own = s.chain(Some(a))[0].id;
        s.fx_view.external = Some(External::Fx(Some(a), own));
        assert_eq!(other_target(&s), None, "not itself");
        assert!(externals(&s).contains(&External::Fx(Some(b), other)) && !externals(&s).contains(&External::Fx(Some(a), own)));
        s.dock = crate::app::Dock::Mixer;
        s.fx_view.external = Some(External::Track(b));
        assert_eq!(other_target(&s), None, "only while the EQ is open");
    }
}
