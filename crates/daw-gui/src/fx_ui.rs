//! What the effect editors keep while they're shown, none of it in the project: the app keeps
//! one for every editor it shows, a plugin one for its own.

use crate::fx_lives::FxLives;
use crate::typing::Typing;
use crate::fx_view::FxView;
use daw_core::fx::{AnalyserSettings, Builtin};

pub struct FxUi<S> {
    pub fx_lives: FxLives,
    /// The handle being dragged on an effect's display, and the effect as the drag began.
    pub fx_grab: Option<(u8, Builtin)>,
    /// The dial being typed into.
    pub typing: Option<Typing<S>>,
    pub fx_view: FxView,
    /// How this person has the analyser measure and show the watched effect.
    pub analyser: AnalyserSettings,
}

impl<S> Default for FxUi<S> {
    fn default() -> Self {
        FxUi { fx_lives: FxLives::default(), fx_grab: None, typing: None, fx_view: FxView::default(), analyser: AnalyserSettings::default() }
    }
}
