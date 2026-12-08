//! The saturation editor: its bands side by side over the live spectrum, split by crossovers,
//! each with its drive as a handle to drag up and down, and the selected band's curve beside
//! them. Double-click to split a band, drag a crossover to move it, right-click for a style,
//! scroll for drive and hold Alt to listen to one band.

pub use daw_gui::editors::saturation::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::{change, read};
    use crate::app::State;
    use crate::kit::Gesture;
    use daw_core::fx::{Builtin, SAT_BANDS, Saturation};
    use rune_ui::{Key, KeyEvent};
    use rune_ui::Mods;

    #[test]
    fn keys_pick_drive_and_delete_bands() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Saturation");
        change::<Saturation>(&mut s, id, 0, "Split", Gesture::Step, |m| {
            m.add(500.0);
            m.add(4000.0);
        });
        let press = |s: &mut State, key: Key| super::key(s, &KeyEvent { key, mods: Mods::default() }, id, 0);
        assert!(press(&mut s, Key::Tab));
        assert_eq!(s.fx_ui.sat_band, Some(0), "the lowest band first");
        press(&mut s, Key::Tab);
        let i = s.fx_ui.sat_band.unwrap();
        let before = read::<Saturation>(&s, id, 0).unwrap().bands[i];
        press(&mut s, Key::Up);
        press(&mut s, Key::Right);
        let after = read::<Saturation>(&s, id, 0).unwrap().bands[i];
        assert_eq!(after.drive_db, before.drive_db + 1.0);
        assert!(after.low > before.low);
        press(&mut s, Key::Delete);
        let m = read::<Saturation>(&s, id, 0).unwrap();
        assert_eq!(m.spans().1, 2);
        assert_eq!(s.fx_ui.sat_band, None);
    }

    #[test]
    fn a_band_handle_modulates_that_band_drive() {
        let m = Saturation::default();
        for i in 0..SAT_BANDS {
            let daw_core::modulation::ModTarget::Param(k) = drive_target(i) else { panic!() };
            assert_eq!(Builtin::Saturation(m).params()[k as usize].name, format!("Band {} Drive", i + 1));
        }
    }
}
