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
    /// The pointer shape picked for the surface it's over, inside one element.
    pub hover_cursor: Option<(&'static str, rune_ui::Cursor)>,
    /// The limiter editor leaves out its scrolling display.
    pub limiter_compact: bool,
    pub sat_band: Option<usize>,
    pub sat_grab: Option<crate::editors::saturation::SatGrab>,
    /// Which of the X-shaper's two curves the saturation editor draws.
    pub sat_curve: usize,
    pub mb_band: Option<usize>,
    pub mb_grab: Option<crate::editors::multiband::MbGrab>,
    /// Where the watched chorus, flanger or phaser's sweep is, for its display to move with it.
    pub sweep_live: [f32; daw_dsp::SWEEP_READINGS],
    pub filter_piano: bool,
}

impl<S> Default for FxUi<S> {
    fn default() -> Self {
        FxUi { fx_lives: FxLives::default(), fx_grab: None, typing: None, fx_view: FxView::default(), analyser: AnalyserSettings::default(), hover_cursor: None, limiter_compact: false, sat_band: None, sat_grab: None, sat_curve: 0, mb_band: None, mb_grab: None, sweep_live: [0.0; daw_dsp::SWEEP_READINGS], filter_piano: false }
    }
}

impl<S> FxUi<S> {
    /// The shape picked for the pointer over `surface`, while it is there.
    pub fn hovered(&self, surface: &str) -> Option<rune_ui::Cursor> {
        self.hover_cursor.filter(|(k, _)| *k == surface).map(|(_, c)| c)
    }
}
