//! The clipper's controls. Its display is the limiter's: the shape over its ceiling to drag,
//! and the level, what's clipped and the output scrolling past.

use crate::fx_kit::{bar, change, controls, knob_group, picker, toggle};
use crate::fx_host::FxHost;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, ClipShape, Clipper, Oversampling};
use rune_ui::El;

pub fn editor_controls<S: FxHost>(_: &S, b: &Builtin, c: &Clipper, owner: Option<TrackId>, slot: usize) -> (El, El) {
    let set = move |label: &'static str, f: fn(&mut Clipper)| move |s: &mut S| change::<Clipper>(s, owner, slot, label, Gesture::Step, f);
    let shape = picker("clip-shape", &ClipShape::ALL, ClipShape::name, c.shape, Some(CYAN()), move |s: &mut S, v| change::<Clipper>(s, owner, slot, "Shape", Gesture::Step, |c| c.shape = v));
    let oversampling = picker("clip-oversampling", &Oversampling::ALL, Oversampling::name, c.oversampling, None, move |s: &mut S, v| change::<Clipper>(s, owner, slot, "Oversampling", Gesture::Step, |c| c.oversampling = v));
    let unity = toggle("clip-unity", "Unity gain", c.unity, CYAN(), "Turn the output back down by the input gain, to hear the clipping at the same level", set("Unity gain", |c| c.unity = !c.unity));
    let delta = toggle("clip-delta", "Delta", c.delta, AMBER(), "Play only what it takes away", set("Delta", |c| c.delta = !c.delta));
    let top = bar([shape, oversampling, unity, delta], []);
    let cards = controls([
        knob_group::<S>("Level", owner, slot, b, [0, 1]),
        knob_group::<S>("Shape", owner, slot, b, [2, 3]),
        knob_group::<S>("Output", owner, slot, b, [4, 5]),
    ]);
    (top, cards)
}
