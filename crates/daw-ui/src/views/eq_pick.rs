//! Several EQ bands worked on together: picked with Ctrl-click or by dragging a rectangle round
//! their dots, then moved, their gains scaled or deleted as one step.

pub use daw_gui::editors::eq_pick::*;

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::fx::{Eq, EqBand};
    use crate::views::fx_kit::FreqView;

    fn eq() -> Eq {
        let mut e = Eq::default();
        e.add(EqBand::at(100.0, 6.0));
        e.add(EqBand::at(1000.0, -3.0));
        e.add(EqBand::at(8000.0, 2.0));
        e
    }

    #[test]
    fn bands_boxed_on_the_display_move_together_as_one_step() {
        use super::super::fx_kit::{change, read};
        use crate::app::State;
        use crate::kit::Gesture;
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "EQ");
        change::<Eq>(&mut s, id, 0, "Bands", Gesture::Step, |e| *e = eq());
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let range = s.fx_ui.eq_range;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let v = FreqView::FULL;
        let at = |f: f32, y: f32| (r[0] + v.x(f, r[2]), r[1] + y);
        let (x0, y0) = at(500.0, r[3] * 0.8);
        let (x1, y1) = at(12_000.0, r[3] * 0.05);
        rt.pointer_down(x0, y0);
        rt.pointer_move((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        rt.pointer_move(x1, y1);
        rt.pointer_up(x1, y1);
        rt.frame(1.0);
        let mut picked_now = 0;
        rt.update(|s, _| picked_now = read::<Eq>(s, id, 0).map_or(0, |e| picked(&e, s.fx_ui.eq_band, s.fx_ui.fx_view.eq_picked)));
        assert_eq!(picked_now, bit(1) | bit(2), "the box picks the two dots inside it");
        let [x, y] = dot(&eq().bands[1], v, [r[2], r[3]], range);
        let (x, y) = (r[0] + x, r[1] + y);
        let up = r[3] / 2.0 * 3.0 / range;
        rt.frame(2.0);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 5.0, y + up / 2.0);
        rt.pointer_move(x + 10.0, y + up);
        rt.pointer_up(x + 10.0, y + up);
        rt.frame(3.0);
        let mut got = None;
        rt.update(|s, _| got = Some((read::<Eq>(s, id, 0).unwrap(), s.history.undo_label().map(str::to_string))));
        let (after, label) = got.unwrap();
        let before = eq();
        assert!(after.bands[1].freq > before.bands[1].freq && after.bands[2].freq > before.bands[2].freq, "both slide");
        assert!((after.bands[1].gain_db + 6.0).abs() < 0.2, "the lead goes down 3 dB: {:?}", after.bands[1]);
        assert!((after.bands[2].gain_db - 4.0).abs() < 0.3, "the other's gain doubles with it: {:?}", after.bands[2]);
        assert_eq!(after.bands[0], before.bands[0]);
        assert_eq!(label.as_deref(), Some("Move bands"));
        let mut undone = None;
        rt.update(|s, _| {
            s.undo();
            undone = read::<Eq>(s, id, 0);
        });
        assert_eq!(undone.unwrap().bands, before.bands, "one undo puts both back");
    }
}
