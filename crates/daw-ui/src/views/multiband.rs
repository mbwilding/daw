//! The multiband editor: bands as regions over the live spectrum, each showing its range and
//! its gain change as it happens. Double-click to add a band, drag it to move it and set its
//! range, drag its edges to resize, right-click to compress or expand, scroll to widen it, and
//! hold Alt to listen to it.

pub use daw_gui::editors::multiband::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::{change, read};
    use crate::app::State;
    use crate::kit::Gesture;
    use daw_core::fx::{DynBand, Multiband};

    #[test]
    fn snapped_edges_move_together_and_split_and_unsnap() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Multiband");
        change::<Multiband>(&mut s, id, 0, "Bands", Gesture::Step, |m| {
            m.bands[0] = DynBand { used: true, low: 100.0, high: 1000.0, ..DynBand::default() };
            m.bands[1] = DynBand { used: true, low: 1000.0, high: 8000.0, ..DynBand::default() };
        });
        change::<Multiband>(&mut s, id, 0, "Move band", Gesture::Step, |m| m.move_edge(0, true, 2000.0));
        let m = read::<Multiband>(&s, id, 0).unwrap();
        assert_eq!((m.bands[0].high, m.bands[1].low), (2000.0, 2000.0), "the neighbour follows");
        act(&mut s, id, 0, 0, "split");
        let m = read::<Multiband>(&s, id, 0).unwrap();
        assert_eq!(m.bands.iter().filter(|b| b.used).count(), 3);
        let k = s.fx_ui.mb_band.unwrap();
        assert!(m.bands[k].low > m.bands[0].low && m.bands[k].high < m.bands[1].high);
        act(&mut s, id, 0, 0, "unsnap");
        let m = read::<Multiband>(&s, id, 0).unwrap();
        assert!(m.snapped(0, true).is_none(), "a gap is left");
        act(&mut s, id, 0, 1, "mute");
        assert!(read::<Multiband>(&s, id, 0).unwrap().bands[1].mute);
    }
}
