//! What an effect editor needs of whoever shows it: the app, with every track's chain, or a
//! plugin, with its one effect. Effects are addressed as the app has them, by the track whose
//! chain holds them (the master's with `None`) and their slot in it.

use crate::fx_ui::FxUi;
use crate::kit::Gesture;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Impulse};
use daw_core::modulation::ModTarget;
use daw_dsp::nam::About;
use daw_core::preset::Part;
use rune_ui::{El, PointerEvent, PopupMenu, TextEdit, Tx, WheelEvent};
use std::path::Path;

/// Amp capture controls and the optional library that replaces the display while open.
pub struct CaptureTools {
    pub library: Option<El>,
    pub browse: El,
    pub load: El,
    pub more: Vec<El>,
}

pub trait FxHost: Sized + 'static {
    /// What the editors keep while shown.
    /// Standalone plug-in windows omit the dock navigation and modulation tabs.
    const DOCKED: bool = false;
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
        self.pick_fx_file(tx, title, "Audio", &["wav", "aif", "aiff", "flac"], then);
    }
    fn pick_fx_file(&mut self, tx: &mut Tx, title: &str, kind: &str, extensions: &[&str], then: impl FnOnce(&mut Self, &Path) -> Result<(), String> + 'static) {
        let options = rune_ui::FileDialogOptions { title: title.into(), ..Default::default() }.filter(kind, extensions);
        tx.open_file(options, move |s: &mut Self, result, _| match result {
            Ok(Some(path)) => if let Err(err) = then(s, &path) { s.notice(err); },
            Ok(None) => (),
            Err(err) => s.notice(format!("Couldn't show the file dialog: {err}")),
        });
    }
    /// The first `secs` of the audio in `path` at `rate`, as interleaved stereo frames.
    fn decode(&self, path: &Path, rate: u32, secs: f32) -> Result<Vec<f32>, String> {
        let _ = (rate, secs);
        Err(format!("Couldn't read {}: files can't be opened here", path.display()))
    }
    /// The file the effect plays: an amp's capture or a cab's or convolution's impulse
    /// response.
    fn fx_file(&self, owner: Option<TrackId>, slot: usize) -> Option<&Path> {
        let _ = (owner, slot);
        None
    }
    /// Play the file at `path` in the effect, or with `None` the sound it makes itself, as one
    /// step.
    fn set_fx_file(&mut self, owner: Option<TrackId>, slot: usize, path: Option<&Path>) -> Result<(), String> {
        let _ = (owner, slot, path);
        Err("files can't be played here".into())
    }
    /// Play a convolution through its built-in response `kind`, dropping any file, as one step.
    fn use_builtin_impulse(&mut self, owner: Option<TrackId>, slot: usize, kind: Impulse) {
        self.change_builtin(owner, slot, "Built-in impulse", Gesture::Step, |b| {
            if let Builtin::Convolution(c) = b {
                c.impulse = kind;
            }
        });
    }
    /// What the capture at `path` says about itself.
    fn about_capture(&self, path: &Path) -> Result<About, String> {
        Err(format!("Couldn't read {}", path.display()))
    }
    /// How long the audio file at `path` is, in seconds, once it's loaded.
    fn audio_secs(&self, path: &Path) -> Option<f32> {
        let _ = path;
        None
    }
    /// The lowest and highest sample in each of `cols` columns across the first `secs` of the
    /// audio file at `path`.
    fn audio_peaks(&self, path: &Path, secs: f32, cols: usize) -> Vec<[f32; 2]> {
        let _ = (path, secs, cols);
        Vec::new()
    }
    /// The amp's capture tools, where the host has them, its
    /// library `h` tall.
    fn capture_tools(&self, owner: Option<TrackId>, slot: usize, h: f32) -> Option<CaptureTools> {
        let _ = (owner, slot, h);
        None
    }
    /// A button matching the EQ to another track's sound or an audio file, where the host has
    /// them.
    fn match_button(&self, id: Option<TrackId>, slot: usize) -> Option<El> {
        let _ = (id, slot);
        None
    }
    /// The button for the EQ's comparisons with other sounds and kept spectra, where the host
    /// has them.
    fn compare_button(&self) -> Option<El> {
        None
    }
    /// What the EQ compares its sound with, behind its curve, `v` of the frequencies showing
    /// over `size`.
    fn compare_layers(&self, v: crate::fx_kit::FreqView, size: [f32; 2]) -> Vec<El> {
        let _ = (v, size);
        Vec::new()
    }
    /// The editor around an effect's display, its bar and its cards.
    fn frame(&self, owner: Option<TrackId>, slot: usize, display: El, bar: El, cards: El) -> El;
    /// A menu with the keys that reach its items shown beside them.
    fn hint(&self, menu: PopupMenu) -> PopupMenu {
        menu
    }
    /// Editors embedded in another host retain that host's wheel behavior.
    fn wheel_adjusts(&self) -> bool { true }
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
