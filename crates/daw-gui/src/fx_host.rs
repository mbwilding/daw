//! What an effect editor needs of whoever shows it: the app, with every track's chain, or a
//! plugin, with its one effect. Effects are addressed as the app has them, by the track whose
//! chain holds them (the master's with `None`) and their slot in it.

use crate::kit::Gesture;
use daw_core::TrackId;
use daw_core::fx::Builtin;

pub trait FxHost: 'static {
    /// The built-in effect in slot `slot` of `owner`'s chain.
    fn builtin(&self, owner: Option<TrackId>, slot: usize) -> Option<Builtin>;
    /// Change it as part of gesture `g`, named `label` for undo.
    fn change_builtin(&mut self, owner: Option<TrackId>, slot: usize, label: &str, g: Gesture, f: impl FnOnce(&mut Builtin));
    /// The handle being dragged on an effect's display, and the effect as the drag began.
    fn fx_grab(&mut self) -> &mut Option<(u8, Builtin)>;
}
