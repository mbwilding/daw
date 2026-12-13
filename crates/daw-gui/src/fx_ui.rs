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
    /// Expand the current effect's graph while keeping its toolbar in reach.
    pub graph_focus: bool,
    pub sat_band: Option<usize>,
    pub sat_grab: Option<crate::editors::saturation::SatGrab>,
    /// Which of the X-shaper's two curves the saturation editor draws.
    pub sat_curve: usize,
    pub mb_band: Option<usize>,
    pub mb_grab: Option<crate::editors::multiband::MbGrab>,
    /// Where the watched chorus, flanger or phaser's sweep is, for its display to move with it.
    pub sweep_live: [f32; daw_dsp::SWEEP_READINGS],
    pub filter_piano: bool,
    pub delay_tap: Option<usize>,
    pub delay_filter: Option<usize>,
    pub delay_grab: Option<crate::editors::delay::DelayGrab>,
    /// When the delay's tap button was last pressed, for tap tempo.
    pub delay_tapped: std::collections::VecDeque<std::time::Instant>,
    /// The filter effect's selected filter, every filter picked with it a bit each, a drag on
    /// its display, the rectangle being dragged out to pick filters, and its keyboard.
    pub filter_sel: Option<usize>,
    pub filter_picked: u8,
    pub filter_grab: Option<crate::editors::filter::FilterGrab>,
    pub filter_rect: Option<[f32; 4]>,
    /// How far either side of 0 dB the filter's display shows.
    pub filter_range: f32,
    pub reverb_band: Option<usize>,
    /// The reverb editor shows the EQ after it rather than the decay EQ.
    pub reverb_post: bool,
    pub reverb_grab: Option<crate::editors::reverb::ReverbGrab>,
    /// The reverb post EQ layer's range, by its place in `reverb::RANGES`.
    pub reverb_range: usize,
    /// The reverb display shows a keyboard and moves bands from note to note.
    pub reverb_piano: bool,
    /// When the reverb's freeze button was let go of, and whether it had been held down.
    pub reverb_freeze_held: Option<(std::time::Instant, bool)>,
    pub eq_band: Option<usize>,
    /// How far either side of 0 dB the EQ's display shows.
    pub eq_range: f32,
    pub eq_grab: Option<crate::editors::eq::EqGrab>,
    /// Where the EQ curve would take a new band, while the pointer is over it.
    pub eq_ghost: Option<[f32; 2]>,
    /// The curve being drawn on the EQ, while sketching.
    pub eq_sketch: Option<Vec<[f32; 2]>>,
    /// An EQ band copied to paste into another band or another EQ.
    pub eq_clipboard: Option<daw_core::fx::EqBand>,
    /// The EQ shows a piano along the bottom of its display.
    pub eq_piano: bool,
    /// The frozen spectrum's peaks to grab on the EQ: frequency, height and Q.
    pub grab_peaks: Vec<[f32; 3]>,
}

impl<S> Default for FxUi<S> {
    fn default() -> Self {
        FxUi { fx_lives: FxLives::default(), fx_grab: None, typing: None, fx_view: FxView::default(), analyser: AnalyserSettings::default(), hover_cursor: None, limiter_compact: false, graph_focus: false, sat_band: None, sat_grab: None, sat_curve: 0, mb_band: None, mb_grab: None, sweep_live: [0.0; daw_dsp::SWEEP_READINGS], filter_piano: false, delay_tap: None, delay_filter: None, delay_grab: None, delay_tapped: std::collections::VecDeque::new(), filter_sel: None, filter_picked: 0, filter_grab: None, filter_rect: None, filter_range: crate::editors::filter::RANGE, reverb_band: None, reverb_post: false, reverb_grab: None, reverb_range: 1, reverb_piano: false, reverb_freeze_held: None, eq_band: None, eq_range: 18.0, eq_grab: None, eq_ghost: None, eq_sketch: None, eq_clipboard: None, eq_piano: false, grab_peaks: Vec::new() }
    }
}

impl<S> FxUi<S> {
    /// The shape picked for the pointer over `surface`, while it is there.
    pub fn hovered(&self, surface: &str) -> Option<rune_ui::Cursor> {
        self.hover_cursor.filter(|(k, _)| *k == surface).map(|(_, c)| c)
    }
}
