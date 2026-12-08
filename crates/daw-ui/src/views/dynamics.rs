//! Graphical editors for the compressor, gate, limiter and saturation: a transfer curve to
//! drag, a scrolling history of level and gain reduction (or the shaped wave), and knobs.

pub use daw_gui::editors::dynamics::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lives::HISTORY_DB;
    use daw_core::fx::{Builtin, GateStyle};

    #[test]
    fn sources_dropped_on_the_graphs_move_the_level() {
        let name = |kind: &str| {
            let b = Builtin::new(kind).unwrap();
            level_target(&b, [0.0; 2], [1.0; 2]).map(|i| b.params()[i].name)
        };
        assert_eq!(name("Compressor"), Some("Threshold"));
        assert_eq!(name("Gate"), Some("Threshold"));
        assert_eq!(name("Limiter"), Some("Gain"));
        let mut m = daw_core::fx::Multiband::default();
        m.bands[0] = daw_core::fx::DynBand { used: true, low: 10.0, high: 1000.0, ..m.bands[0] };
        m.bands[1] = daw_core::fx::DynBand { used: true, low: 1000.0, high: 30_000.0, ..m.bands[1] };
        let b = Builtin::Multiband(m);
        let at = |v| super::super::multiband::threshold_target(&b, v, [10.0, 0.0], [1000.0, 300.0]).map(|i| b.params()[i].name);
        assert_eq!(at(crate::views::fx_kit::FreqView::FULL), Some("Band 1 Threshold"));
        assert_eq!(at(crate::views::fx_kit::FreqView { lo: 2000.0, hi: 20_000.0 }), Some("Band 2 Threshold"), "a zoomed display finds the band under the drop");
    }
    use crate::views::fx_kit::H;

    #[test]
    fn dragging_a_side_chain_band_moves_its_frequency_and_gain() {
        let mut b = Builtin::new("Compressor").unwrap();
        let k = b.side_mut().unwrap().add_at(1000.0, 0.0).unwrap();
        let size = [600.0, H];
        let at = side_dot(&b.side().unwrap().eq[k], size);
        assert_eq!(side_hit(&b, at, size), Some(k as u8));
        assert_eq!(side_hit(&b, [at[0] + 40.0, at[1]], size), None);
        side_apply(&mut b, k as u8, at, [60.0, -H / 4.0], size, false);
        let band = b.side().unwrap().eq[k];
        assert!(band.freq > 1000.0 && (band.gain_db - SIDE_DB / 2.0).abs() < 1e-3, "{band:?}");
        let mut g = Builtin::new("Gate").unwrap();
        if let Builtin::Gate(gate) = &mut g {
            gate.style = GateStyle::Upward;
        }
        assert_eq!(level_target(&g, [0.0; 2], [1.0; 2]).map(|i| g.params()[i].name), Some("Up threshold"));
        assert_eq!(corner(&g), -20.0, "the upward style bends at its own threshold");
    }

    #[test]
    fn dragging_the_curve_moves_threshold_and_ratio_within_range() {
        let mut b = Builtin::new("Compressor").unwrap();
        transfer_apply(&mut b, 0, [0.0; 2], [H / 6.0, 50.0], [H, H], false);
        let Builtin::Compressor(c) = b else { panic!() };
        assert!((c.threshold_db - -8.0).abs() < 1e-3, "{}", c.threshold_db);
        assert!(c.ratio > 4.0);
        transfer_apply(&mut b, 0, [0.0; 2], [H * 10.0, -1e4], [H, H], false);
        let Builtin::Compressor(c) = b else { panic!() };
        assert_eq!((c.threshold_db, c.ratio), (0.0, 1.0));
        let mut l = Builtin::new("Limiter").unwrap();
        transfer_apply(&mut l, 0, [0.0; 2], [-H / 8.0, 0.0], [H, H], false);
        let Builtin::Limiter(l) = l else { panic!() };
        assert!((l.gain_db - 6.0).abs() < 1e-3, "moving the corner left lifts the gain: {}", l.gain_db);
    }

    #[test]
    fn alt_dragging_the_limiter_history_links_the_ceiling() {
        let start = Builtin::new("Limiter").unwrap();
        let mut b = start;
        history_apply_linked(&mut b, 1, [0.0; 2], [0.0, H / 10.0], [H, H], false);
        let (Builtin::Limiter(l), Builtin::Limiter(was)) = (b, start) else { panic!() };
        assert!((l.gain_db - was.gain_db - HISTORY_DB / 10.0).abs() < 1e-3, "{}", l.gain_db);
        assert!((l.ceiling_db - (was.ceiling_db - HISTORY_DB / 10.0)).abs() < 1e-3, "{}", l.ceiling_db);
    }
}
