//! What an effect editor needs of whoever shows it: the app, with every track's chain, or a
//! plugin, with its one effect. Effects are addressed as the app has them, by the track whose
//! chain holds them (the master's with `None`) and their slot in it.

use crate::kit::Gesture;
use crate::typing::Typing;
use daw_core::TrackId;
use daw_core::fx::Builtin;
use daw_core::modulation::ModTarget;
use rune_ui::{El, TextEdit, WheelEvent};

pub trait FxHost: Sized + 'static {
    /// The built-in effect in slot `slot` of `owner`'s chain.
    fn builtin(&self, owner: Option<TrackId>, slot: usize) -> Option<Builtin>;
    /// Change it as part of gesture `g`, named `label` for undo.
    fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin));
    /// The handle being dragged on an effect's display, and the effect as the drag began.
    fn fx_grab(&mut self) -> &mut Option<(u8, Builtin)>;
    /// The dial being typed into.
    fn typing(&mut self) -> &mut Option<Typing<Self>>;
    /// An edit for the typing field to work on while no dial is typed into.
    fn spare_edit(&mut self) -> &mut TextEdit;
    /// Tell the user something went wrong.
    fn notice(&mut self, text: String);
    /// The wheel notches `e` turns a control in `place` by, or `None` when the keys held do
    /// nothing there.
    fn wheel_notches(&self, place: &str, e: &WheelEvent) -> Option<f32> {
        let _ = place;
        let along = if e.dy != 0.0 { e.dy } else { e.dx };
        Some(e.ticks.unwrap_or(along / 40.0) * if e.mods.ctrl || e.mods.cmd { 0.1 } else { 1.0 })
    }
    /// What else a dial for `target` of the effect does: the app learns MIDI controllers and
    /// takes modulation sources dropped on it.
    fn dial_hooks(dial: El, owner: Option<TrackId>, slot: usize, target: ModTarget) -> El {
        let _ = (owner, slot, target);
        dial
    }
}
