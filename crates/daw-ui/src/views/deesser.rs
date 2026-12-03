//! The de-esser editor: the band it listens to over the live spectrum, how far it may turn down,
//! and its gain change as it happens. Drag the band to move it and set the range, or its edges to
//! resize it.

use super::fxkit::{CHANGE_DB, H, Part, change, change_bars, change_y, controls, display, freq_x, grab, group, hint, knob_group, picker, read, region_drag, region_hit, region_shape, toggle};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Builtin, DeEssBand, DeEssMode, DeEsser};
use rune_ui::{Cursor, Drag, El, Shape, Tx, canvas, col};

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

fn controls_for(owner: Option<TrackId>, slot: usize, d: &DeEsser) -> El {
    let b = Builtin::DeEsser(*d);
    let mode = picker("deess-mode", &DeEssMode::ALL, DeEssMode::name, d.mode, Some(AMBER()), move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "De-esser mode", Gesture::Step, |d| d.mode = v));
    let band = picker("deess-band", &DeEssBand::ALL, DeEssBand::name, d.band, None, move |s: &mut State, v| change::<DeEsser>(s, owner, slot, "De-esser band", Gesture::Step, |d| d.band = v));
    let listen = toggle("deess-listen", "Listen", d.listen, AMBER(), "Hear only what it takes out", move |s: &mut State| change::<DeEsser>(s, owner, slot, "Listen", Gesture::Step, |d| d.listen = !d.listen));
    controls([
        group("Mode", [col().gap(5.0).child(mode).child(band).child(listen)]),
        knob_group("Detection", owner, slot, &b, [0, 1, 2, 3]),
        knob_group("Timing", owner, slot, &b, [4, 6, 5]),
        hint("Drag the band to move it, down to let it turn down further · drag its edges to resize"),
    ])
}

pub fn view(s: &State, owner: Option<TrackId>, slot: usize, d: &DeEsser) -> El {
    let [w, _] = s.lives.fx_size.get();
    let (lo, hi) = (freq_x(d.low_hz, w), freq_x(d.high_hz, w));
    let mut layers: Vec<El> = change_bars(s, 0, lo, hi, H, AMBER()).into();
    let region = region_shape(Shape::new(), d.low_hz, d.high_hz, change_y(-d.range_db, H), AMBER(), true, [w, H]);
    layers.push(canvas(region.view_box(w, H)).absolute(0.0, 0.0).size(w, H));
    let shown = display(s, "fx-display", [w, H], CHANGE_DB, 6.0, layers)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "De-esser band", hit, apply))
        .cursor(s.fx_grab.map(|(h, _)| Part::ALL[(h as usize).min(2)].cursor(true)).or(s.hovered("deesser")).unwrap_or(Cursor::Default));
    let shown = crate::cursor::hover(shown, "deesser", move |s, p| {
        read::<DeEsser>(s, owner, slot).and_then(|d| region_hit(d.low_hz, d.high_hz, p.x, p.w)).map_or(Cursor::Default, |part| part.cursor(false))
    });
    col().grow(1.0).min_w(0.0).gap(10.0).child(shown).child(controls_for(owner, slot, d))
}

#[cfg(test)]
mod tests {
    use super::*;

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
