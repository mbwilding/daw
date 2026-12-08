//! What an effect editor needs of whoever shows it: the app, with every track's chain, or a
//! plugin, with its one effect. Effects are addressed as the app has them, by the track whose
//! chain holds them (the master's with `None`) and their slot in it.

use crate::fx_ui::FxUi;
use crate::kit::Gesture;
use daw_core::TrackId;
use daw_core::fx::Builtin;
use daw_core::modulation::ModTarget;
use daw_core::preset::Part;
use rune_ui::{El, PointerEvent, PopupMenu, TextEdit, Tx, WheelEvent};
use std::path::Path;

pub trait FxHost: Sized + 'static {
    /// What the editors keep while shown.
    fn ui(&self) -> &FxUi<Self>;
    fn ui_mut(&mut self) -> &mut FxUi<Self>;
    /// The built-in effect in slot `slot` of `owner`'s chain.
    fn builtin(&self, owner: Option<TrackId>, slot: usize) -> Option<&Builtin>;
    /// The effect whose editor is open.
    fn open_fx(&self) -> Option<(Option<TrackId>, usize)>;
    /// The effect's id in its chain, which outlives moving it.
    fn fx_id(&self, owner: Option<TrackId>, slot: usize) -> Option<u32>;
    /// Change it as part of gesture `g`, named `label` for undo.
    fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin));
    /// Change it for as long as the mouse is held, to hear part of its sound, out of the undo
    /// history and the automation; [`FxHost::unlisten`] puts it back.
    fn listen(&mut self, owner: Option<TrackId>, slot: usize, f: impl FnOnce(&mut Builtin));
    fn listening(&self) -> bool;
    fn unlisten(&mut self);
    /// An edit for the typing field to work on while no dial is typed into.
    fn spare_edit(&mut self) -> &mut TextEdit;
    /// Tell the user something went wrong.
    fn notice(&mut self, text: String);
    /// Start the watched effect's loudness and peak readings again.
    fn reset_loudness(&mut self) {}
    /// Hold the watched effect's loudness readings where they are, or let them go.
    fn pause_loudness(&mut self, on: bool) {
        let _ = on;
    }
    /// The tempo the effect plays at, in beats a minute.
    fn bpm(&self) -> f32 {
        120.0
    }
    /// Whether [`FxHost::pick_audio`] can ask for files here.
    fn opens_files(&self) -> bool {
        false
    }
    /// Ask for an audio file titled `title`, then hand its path to `then`, telling the user
    /// what went wrong if that fails.
    fn pick_audio(&mut self, tx: &mut Tx, title: &str, then: impl FnOnce(&mut Self, &Path) -> Result<(), String> + 'static) {
        let _ = (tx, title, then);
    }
    /// The first `secs` of the audio in `path` at `rate`, as interleaved stereo frames.
    fn decode(&self, path: &Path, rate: u32, secs: f32) -> Result<Vec<f32>, String> {
        let _ = (rate, secs);
        Err(format!("Couldn't read {}: files can't be opened here", path.display()))
    }
    /// The editor around an effect's display, its bar and its cards.
    fn frame(&self, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El;
    /// A menu with the keys that reach its items shown beside them.
    fn hint(&self, menu: PopupMenu) -> PopupMenu {
        menu
    }
    /// The wheel notches `e` turns a control in `place` by, or `None` when the keys held do
    /// nothing there.
    fn wheel_notches(&self, place: &str, e: &WheelEvent) -> Option<f32> {
        let _ = place;
        let along = if e.dy != 0.0 { e.dy } else { e.dx };
        Some(e.ticks.unwrap_or(along / 40.0) * if e.mods.ctrl || e.mods.cmd { 0.1 } else { 1.0 })
    }
    /// Whether another track drives the effect's side chain.
    fn keyed(&self, owner: Option<TrackId>, slot: usize) -> bool {
        let _ = (owner, slot);
        false
    }
    /// The picker for which track drives the effect's side chain, where the host has them.
    fn key_picker(&self, id: TrackId, slot: usize) -> Option<El> {
        let _ = (id, slot);
        None
    }
    /// What else a dial for `target` of the effect does: the app learns MIDI controllers and
    /// takes modulation sources dropped on it.
    fn dial_hooks(dial: El, owner: Option<TrackId>, slot: usize, target: ModTarget) -> El {
        let _ = (owner, slot, target);
        dial
    }
    /// Let modulation sources dropped on a display connect to the parameter `pick` finds where
    /// they land.
    fn param_drops(el: El, owner: Option<TrackId>, slot: usize, pick: impl Fn(&mut Self, &PointerEvent) -> Option<usize> + 'static) -> El {
        let _ = (owner, slot, pick);
        el
    }
    /// Other effects' curves laid over the open one's display, `v` of the frequencies showing
    /// ±`range` dB over `w` by `h`.
    fn overlays(&self, open: (Option<TrackId>, usize), v: crate::fx_kit::FreqView, w: f32, h: f32, range: f32) -> Option<El> {
        let _ = (open, v, w, h, range);
        None
    }
    /// A button opening the presets of one part of the effect, such as a band.
    fn part_button(owner: Option<TrackId>, slot: usize, part: Part, index: usize) -> Option<El> {
        let _ = (owner, slot, part, index);
        None
    }
}
