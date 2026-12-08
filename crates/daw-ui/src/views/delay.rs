//! The delay's editor: the echoes of both lines laid out in time with their taps, beside the
//! loop's filters over the spectrum, and cards for the time, feedback, loop effects and taps.

pub use daw_gui::editors::delay::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::read;
    use crate::app::State;
    use daw_core::TrackId;
    use daw_core::fx::{Delay, EchoShape};
    use rune_ui::{Key, KeyEvent};

    fn delay_scene() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Delay");
        (s, id)
    }

    #[test]
    fn taps_and_filters_are_added_shaped_and_removed() {
        let (mut s, id) = delay_scene();
        set_taps(&mut s, id, 0, "even");
        assert_eq!(read::<Delay>(&s, id, 0).unwrap().taps.iter().filter(|t| t.used).count(), 4);
        set_taps(&mut s, id, 0, "clear");
        assert!(read::<Delay>(&s, id, 0).unwrap().taps.iter().all(|t| !t.used));
        filter_act(&mut s, id, 0, 0, "shape:3");
        assert_eq!(read::<Delay>(&s, id, 0).unwrap().filters[0].shape, EchoShape::Bell);
        s.fx_ui.delay_filter = Some(0);
        let del = KeyEvent { key: Key::Delete, mods: rune_ui::Mods::default() };
        assert!(key(&mut s, &del, id, 0));
        assert!(read::<Delay>(&s, id, 0).unwrap().filters.iter().all(|f| !f.used));
    }

    #[test]
    fn the_first_echo_sits_on_the_delay_time() {
        let d = Delay::default();
        let list = handles(&d, 120.0, [600.0, 200.0]);
        let secs = d.seconds(120.0);
        let (_, p) = list[0];
        assert!((x_t(p[0], span(secs), 600.0) - secs[0]).abs() < 1e-3);
    }
}
