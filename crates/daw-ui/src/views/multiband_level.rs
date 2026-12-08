//! The multiband's display range, and its bands' output level dial, which with Alt held keeps
//! the side where it is while the level moves the mid.

pub use daw_gui::editors::multiband_level::*;

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::fx::Placement;

    #[test]
    fn alt_keeps_a_stereo_bands_side_as_its_level_moves_the_mid() {
        let pan = keep_side(Placement::Stereo, 0.0, 0.0, 6.0);
        let side = db(6.0) * (1.0 + pan).min(1.0);
        assert!((side - 1.0).abs() < 1e-4 && (pan + 0.4988).abs() < 1e-3, "{pan}");
        let back = keep_side(Placement::Stereo, 6.0, pan, 0.0);
        assert!(back.abs() < 1e-4, "dragged back the pan returns to the middle: {back}");
        assert_eq!(keep_side(Placement::Stereo, 0.0, 0.0, -6.0), 0.0, "a side the level lowers can't be raised by the pan");
        assert_eq!(keep_side(Placement::Mid, 0.0, -0.2, 6.0), -0.2, "a mid band's level leaves the side be already");
    }
}
