//! The convolution editor: the impulse response's shape over time after the predelay, the file
//! it comes from, and its mix, predelay, cuts and width. Drag across for predelay, up and down
//! for mix.

use crate::fx_host::FxHost;
use crate::fx_kit::{self, ModDrops, bar, change, controls, editor, grab, knob_group, picker, toggle, well};
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Convolution, Impulse};
use rune_ui::{Cursor, Drag, El, Shape, Tx, canvas, col, text};
use std::path::Path;

/// Seconds the display spans at least.
const SHORTEST: f32 = 1.0;

fn hit(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn apply(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let Builtin::Convolution(c) = b else { return };
    let along = ((from[0] + by[0]) / w.max(1.0)).clamp(0.0, 1.0);
    c.predelay_ms = (along * 500.0).round();
    c.mix = (1.0 - (from[1] + by[1]) / h.max(1.0)).clamp(0.0, 1.0);
}

/// The response's outline, left above the middle and right below, after the predelay.
fn shape<S: FxHost>(s: &S, path: &Path, c: &Convolution, [w, h]: [f32; 2]) -> Shape {
    let mut sh = Shape::new().rect([0.0, h / 2.0, w, 1.0], fg(0.08));
    let Some(secs) = s.audio_secs(path) else { return sh };
    let secs = secs.min(daw_dsp::LONGEST_SECS);
    let span = (secs + c.predelay_ms * 0.001).max(SHORTEST);
    let x0 = c.predelay_ms * 0.001 / span * w;
    let cols = ((secs / span * w) as usize).max(1);
    let tone = CYAN().alpha(0.25 + 0.6 * c.mix);
    for (k, [lo, hi]) in s.audio_peaks(path, secs, cols).into_iter().enumerate() {
        let level = lo.abs().max(hi.abs()).sqrt().min(1.0);
        let len = level * (h / 2.0 - 6.0);
        sh = sh.rect([x0 + k as f32, h / 2.0 - len, 1.0, 2.0 * len], tone);
    }
    if x0 > 0.0 {
        sh = sh.rect([0.0, h / 2.0 - 1.0, x0, 2.0], AMBER().alpha(0.6));
    }
    sh
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn pick<S: FxHost>(s: &mut S, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    s.pick_audio(tx, "Impulse response", move |s: &mut S, path| s.set_fx_file(owner, slot, Some(path)));
}

const HINT: &str = "Drag across for predelay, up and down for mix · load an impulse response, a recording of a space's echo, or pick a built-in one to play the sound through it";

pub fn view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, c: &Convolution) -> El {
    let [w, _] = s.ui().fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let path = s.fx_file(owner, slot);
    let caption = match path {
        Some(p) if s.audio_secs(p).is_some() => file_name(p),
        Some(p) => format!("Loading {}…", file_name(p)),
        None => String::new(),
    };
    let empty = path.is_none().then(|| {
        col()
            .absolute(0.0, 0.0)
            .size(w, h)
            .center()
            .gap(4.0)
            .child(text(format!("Built-in {}", c.impulse.name().to_lowercase())).font(NAME).color(TEXT_2()))
            .children(s.opens_files().then(|| text("Load a recording of a space's echo to play the sound through that instead").font(SMALL).color(FAINT())))
    });
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .children(path.map(|p| canvas(shape(s, p, c, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h)))
        .children((!caption.is_empty()).then(|| fx_kit::tag(caption, TEXT_2(), 6.0, 5.0)))
        .children(empty)
        .help(HINT)
        .cursor(if s.ui().fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Crosshair })
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drag", hit, apply))
        .mod_drops::<S>(owner, slot, |b, _, _| fx_kit::param_named(b, "Mix"));
    let load = s.opens_files().then(|| fx_kit::action(&format!("conv-load-{slot}"), "Load IR…", "Choose an impulse response file to play the sound through", 96.0).on_press_tx(move |s: &mut S, tx: &mut Tx| pick(s, tx, owner, slot)));
    let builtin = picker(&format!("conv-impulse-{slot}"), &Impulse::ALL, Impulse::name, c.impulse, Some(CYAN()), move |s: &mut S, v| s.use_builtin_impulse(owner, slot, v));
    let sync = toggle(&format!("conv-sync-{slot}"), "Sync", c.predelay_sync, CYAN(), "Predelay follows the tempo", move |s: &mut S| change::<Convolution>(s, owner, slot, "Predelay sync", Gesture::Step, |c| c.predelay_sync = !c.predelay_sync));
    let min = toggle(&format!("conv-min-{slot}"), "Minimum phase", c.min_phase, CYAN(), "Move the response's energy to its start, keeping its tone, for a tighter attack", move |s: &mut S| {
        change::<Convolution>(s, owner, slot, "Minimum phase", Gesture::Step, |c| c.min_phase = !c.min_phase)
    });
    let b = Builtin::Convolution(*c);
    let cards = controls([
        knob_group::<S>("Space", owner, slot, &b, [0, if c.predelay_sync { 7 } else { 1 }, 4]),
        knob_group::<S>("Shape", owner, slot, &b, [8, 10, 11, 12]),
        knob_group::<S>("Tone", owner, slot, &b, [9, 2, 3]),
        knob_group::<S>("Gain", owner, slot, &b, [13, 6, 5]),
    ]);
    editor(s, owner, slot, shown, bar(load.into_iter().chain([builtin, sync, min]), []), cards)
}
