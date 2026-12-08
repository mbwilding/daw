//! The de-esser editor: the band it listens to over the live spectrum, how far it may turn down,
//! and its gain change as it happens. Drag the band to move it and set the range, or its edges to
//! resize it; scroll to widen it; hold Alt to hear what it takes out.

use super::fx_kit::{self, CHANGE_DB, Part, bar, change, change_bars, change_y, controls, display, editor, freq_x, grab, knob_group, listen, listening, picker, read, region_drag, region_hit, region_shape, second, toggle, unlisten};
use super::fx_kit::ModDrops;
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, Channels, DeEssBand, DeEssMode, DeEsser, Oversampling};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, Shape, Tx, WheelEvent, canvas};

fn hit(b: &Builtin, [x, _]: [f32; 2], [w, _]: [f32; 2]) -> Option<u8> {
    let Builtin::DeEsser(d) = b else { return None };
    let part = region_hit(d.low_hz, d.high_hz, x, w)?;
    Part::ALL.iter().position(|p| *p == part).map(|k| k as u8)
}

/// The band slides or resizes across; dragging its body down lets it turn down further.
fn apply(b: &mut Builtin, h: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, height]: [f32; 2], _: bool) {
    let Builtin::DeEsser(d) = b else { return };
    let part = Part::ALL[(h as usize).min(2)];
    let (lo, hi) = region_drag(part, d.low_hz, d.high_hz, dx, w);
    d.low_hz = lo.clamp(1000.0, 20_000.0);
    d.high_hz = hi.clamp(1000.0, 30_000.0).max(d.low_hz * 1.05);
    if part == Part::Body {
        d.range_db = (d.range_db + dy / (height / 2.0) * CHANGE_DB).clamp(0.0, 24.0);
    }
}

fn deess_bar(s: &State, owner: Option<TrackId>, slot: usize, d: &DeEsser) -> El {
    let mode = picker("deess-mode", &DeEssMode::ALL, DeEssMode::name, d.mode, Some(AMBER()), move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "De-esser mode", Gesture::Step, |d| d.mode = v));
    let band = picker("deess-band", &DeEssBand::ALL, DeEssBand::name, d.band, None, move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "De-esser band", Gesture::Step, |d| d.band = v));
    let listen = toggle("deess-listen", "Listen", d.listen, AMBER(), "Hear only what it takes out (L), or hold Alt on the display", move |s: &mut State| {
        change::<DeEsser>(s, owner, slot, "Listen", Gesture::Step, |d| d.listen = !d.listen)
    });
    let place = picker("deess-place", &Channels::ALL, Channels::name, d.placement, None, move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "Placement", Gesture::Step, |d| d.placement = v));
    let oversampling = picker("deess-oversampling", &Oversampling::ALL, Oversampling::name, d.oversampling, None, move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "Oversampling", Gesture::Step, |d| d.oversampling = v));
    let audition = toggle("deess-audition", "Audition", d.audition, AMBER(), "Hear what the detector hears", move |s: &mut State| change::<DeEsser>(s, owner, slot, "Audition", Gesture::Step, |d| d.audition = !d.audition));
    bar([mode, band, place, oversampling, listen, audition], super::dynamics::key_bar(s, owner, slot))
}

fn controls_for(owner: Option<TrackId>, slot: usize, d: &DeEsser) -> El {
    let b = Builtin::DeEsser(*d);
    controls([knob_group("Detection", owner, slot, &b, [0, 1, 2, 3]), knob_group("Timing", owner, slot, &b, [4, 6, 5]), knob_group("Gain", owner, slot, &b, [7, 9, 8, 10])])
}

const HINT: &str = "Drag the band to move it, down to let it turn down further, its edges to resize · scroll to widen, Ctrl for threshold, Alt for range · hold Alt to hear what it takes out · arrows move it";

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    match d.phase {
        Phase::Down if tx.mods().alt => listen(s, owner, slot, |b| {
            if let Builtin::DeEsser(d) = b {
                d.listen = true;
            }
        }),
        Phase::Move if listening(s) => {}
        Phase::Up if listening(s) => unlisten(s),
        _ => grab(s, d, tx, owner, slot, "De-esser band", hit, apply),
    }
}

fn wheel(s: &mut State, e: &WheelEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let k = if e.mods.shift { 0.01 } else { 0.05 };
    if second(e.mods) {
        change::<DeEsser>(s, owner, slot, "Threshold", Gesture::Step, |d| d.threshold_db = (d.threshold_db + e.dy * k).clamp(-60.0, 0.0));
    } else if e.mods.alt {
        change::<DeEsser>(s, owner, slot, "Range", Gesture::Step, |d| d.range_db = (d.range_db + e.dy * k).clamp(0.0, 24.0));
    } else {
        change::<DeEsser>(s, owner, slot, "De-esser band", Gesture::Step, |d| {
            let (lo, hi) = fx_kit::widen(d.low_hz, d.high_hz, e.dy, e.mods.shift);
            d.low_hz = lo.clamp(1000.0, 20_000.0);
            d.high_hz = hi.clamp(1000.0, 30_000.0).max(d.low_hz * 1.05);
        });
    }
    true
}

/// Keys while the display has focus: Left and Right slide the band (Shift for fine), Up and Down
/// set the threshold, and L listens.
fn key(s: &mut State, k: &KeyEvent, owner: Option<TrackId>, slot: usize) -> bool {
    let fine = k.mods.shift;
    match &k.key {
        Key::Left | Key::Right => {
            let steps = if k.key == Key::Left { -1.0 } else { 1.0 };
            change::<DeEsser>(s, owner, slot, "De-esser band", Gesture::Step, |d| {
                let (lo, hi) = fx_kit::slide(d.low_hz, d.high_hz, steps, fine);
                if lo >= 1000.0 && hi <= 30_000.0 {
                    (d.low_hz, d.high_hz) = (lo, hi);
                }
            });
        }
        Key::Up | Key::Down => {
            let by = if k.key == Key::Up { 1.0 } else { -1.0 } * if fine { 0.1 } else { 1.0 };
            change::<DeEsser>(s, owner, slot, "Threshold", Gesture::Step, |d| d.threshold_db = (d.threshold_db + by).clamp(-60.0, 0.0));
        }
        Key::Text(t) if t.eq_ignore_ascii_case("l") && !k.mods.cmd && !k.mods.ctrl => change::<DeEsser>(s, owner, slot, "Listen", Gesture::Step, |d| d.listen = !d.listen),
        _ => return false,
    }
    true
}

/// The gap between the band display and the history beside it.
const GAP: f32 = 8.0;

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, d: &DeEsser) -> El {
    let [full, _] = s.fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let hw = (h * 1.6).floor().min(full * 0.4);
    let w = (full - hw - GAP).max(120.0);
    let (lo, hi) = (freq_x(d.low_hz, w), freq_x(d.high_hz, w));
    let mut layers: Vec<El> = change_bars(s, 0, lo, hi, h, AMBER()).into();
    let region = region_shape(Shape::new(), d.low_hz, d.high_hz, change_y(-d.range_db, h), AMBER(), true, [w, h]);
    layers.push(canvas(region.view_box(w, h)).absolute(0.0, 0.0).size(w, h));
    let shown = display(s, "deess-band", [w, h], CHANGE_DB, 6.0, layers)
        .w(w)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, owner, slot))
        .mod_drops::<State>(owner, slot, |b, _, _| fx_kit::param_named(b, "Threshold"))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| wheel(s, &e, owner, slot))
        .focusable(true)
        .on_key(move |s: &mut State, k: &KeyEvent, _: &mut Tx| key(s, k, owner, slot))
        .help(HINT)
        .cursor(s.fx_grab.map(|(h, _)| Part::ALL[(h as usize).min(2)].cursor(true)).or(s.hovered("deesser")).unwrap_or(Cursor::Default));
    let shown = crate::cursor::hover(shown, "deesser", move |s, p| {
        read::<DeEsser>(s, owner, slot).and_then(|d| region_hit(d.low_hz, d.high_hz, p.x, p.w)).map_or(Cursor::Default, |part| part.cursor(false))
    });
    let history = super::dynamics::history_in(s, &Builtin::DeEsser(*d), owner, slot, "deess-history", hw).w(hw);
    let shown = rune_ui::row().key("fx-display").w_full().h(h).gap(GAP).child(shown).child(history);
    editor(s, owner, slot, shown, deess_bar(s, owner, slot, d), controls_for(owner, slot, d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::H;

    #[test]
    fn dragging_the_band_moves_it_and_sets_its_range() {
        let mut b = Builtin::new("De-esser").unwrap();
        let Builtin::DeEsser(d) = b else { panic!() };
        let w = 800.0;
        let mid = (freq_x(d.low_hz, w) + freq_x(d.high_hz, w)) / 2.0;
        let h = hit(&b, [mid, 0.0], [w, H]).unwrap();
        apply(&mut b, h, [mid, 0.0], [-40.0, H / 4.0], [w, H], false);
        let Builtin::DeEsser(moved) = b else { panic!() };
        assert!(moved.low_hz < d.low_hz && moved.high_hz < d.high_hz);
        assert!((moved.range_db - (d.range_db + CHANGE_DB / 2.0).min(24.0)).abs() < 1e-3);
        let edge = hit(&b, [freq_x(moved.high_hz, w), 0.0], [w, H]).unwrap();
        assert_eq!(Part::ALL[edge as usize], Part::High);
    }
}
