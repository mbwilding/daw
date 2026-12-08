//! The de-esser editor: the band it listens to over the live spectrum, how far it may turn down,
//! and its gain change as it happens. Drag the band to move it and set the range, or its edges to
//! resize it; scroll to widen it; hold Alt to hear what it takes out.

pub use daw_gui::editors::de_esser::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::{CHANGE_DB, Part, freq_x};
    use daw_core::fx::Builtin;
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
