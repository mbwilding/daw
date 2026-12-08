//! The transient shaper's editor, as XLN's DS-10 lays its controls out but drawn as our other
//! dynamics are: the input with the output over it scrolling past, the attacks it lifts rising
//! above the input and the tails it cuts hanging from the top.

use crate::fx_kit::{bar, change, controls, editor, group, knobs, knob_group, picker};
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Transient, TransientAlgo, TransientMode};
use rune_ui::{El, text};

pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, b: &Builtin, t: &Transient) -> El {
    let display = super::dynamics::history_in(s, b, owner, slot, "fx-display", s.ui().fx_lives.size.get()[0].max(120.0));
    let mode = picker("transient-mode", &TransientMode::ALL, TransientMode::name, t.mode, Some(CYAN()), move |s: &mut S, v| change::<Transient>(s, owner, slot, "Mode", Gesture::Step, |t| t.mode = v));
    let algorithm = picker("transient-algorithm", &TransientAlgo::ALL, TransientAlgo::name, t.algorithm, None, move |s: &mut S, v| change::<Transient>(s, owner, slot, "Algorithm", Gesture::Step, |t| t.algorithm = v));
    let mojo = group(&format!("Mojo · {}", t.mode.mojo()), knobs::<S>(owner, slot, b, [2]).into_iter().chain([text(mojo_help(t.mode)).font(SMALL).color(FAINT()).max_w(180.0).wrap()]));
    let cards = controls([knob_group::<S>("Shape", owner, slot, b, [0, 1]), mojo, knob_group::<S>("Output", owner, slot, b, [3, 4])]);
    editor(s, owner, slot, display, bar([mode, algorithm], []), cards)
}

pub fn mojo_help(mode: TransientMode) -> &'static str {
    match mode {
        TransientMode::Kick => "Up tightens the low end, down lets it ring",
        TransientMode::Snare => "Up adds punch to the body, down softens it",
        TransientMode::Bus => "Up brings out the presence, down smooths it",
    }
}
