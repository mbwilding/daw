//! The filter's editor: up to four filters over the live spectrum, their sum as routed and each
//! channel's when they differ, the curve modulation makes, and cards for the routing, the
//! selected filter and the output; or the compact view of one or two filters with big dials.

pub use daw_gui::editors::filter::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::{FreqView, read};
    use crate::app::State;
    use daw_core::TrackId;
    use daw_core::fx::{Builtin, FilterBand, FilterFx, FilterFxShape, FilterStyle, filter_band as k, filter_param as param, filter_quality_name as quality_name};
    use rune_ui::{Key, KeyEvent};

    fn scene() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Filter");
        (s, id)
    }

    #[test]
    fn filters_are_added_by_where_they_land_shaped_and_removed() {
        let (mut s, id) = scene();
        let size = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        assert_eq!(shape_at([50.0, 80.0], size), FilterFxShape::HighPass);
        assert_eq!(shape_at([850.0, 80.0], size), FilterFxShape::LowPass);
        assert_eq!(shape_at([450.0, 190.0], size), FilterFxShape::Notch);
        let i = add_at(&mut s, id, 0, [450.0, 40.0], size).unwrap();
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        assert_eq!((f.count(), f.filters[i].shape), (2, FilterFxShape::Bell));
        assert!(f.filters[i].gain_db > 6.0, "a bell added high up lifts");
        act(&mut s, id, 0, i, "shape:6");
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().filters[i].shape, FilterFxShape::Notch);
        act(&mut s, id, 0, i, "next-slope");
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().filters[i].slope, 24);
        let del = KeyEvent { key: Key::Delete, mods: rune_ui::Mods::default() };
        assert!(key(&mut s, &del, id, 0));
        assert_eq!(read::<FilterFx>(&s, id, 0).unwrap().count(), 1);
    }

    #[test]
    fn the_range_and_zoom_move_the_dots_and_the_rate_is_a_setting() {
        let (mut s, id) = scene();
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        let b = FilterBand { shape: FilterFxShape::Bell, gain_db: 12.0, freq: 1000.0, ..f.filters[0] };
        let full = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        assert_eq!(dot(&b, full)[1], 50.0);
        assert_eq!(dot(&b, Area { db: 12.0, ..full })[1], 0.0, "a narrower range puts 12 dB at the top");
        let near = Area { v: FreqView::around(1000.0, 0.5, 2.0), ..full };
        assert!((dot(&b, near)[0] - 450.0).abs() < 1.0, "zoomed in around 1 kHz, it sits in the middle");
        assert_eq!(hit(&f, dot(&f.filters[0], near), near), Some(0));
        s.fx_ui.filter_range = 48.0;
        assert_eq!(Area::of(&s, id, 0, [900.0, 200.0]).db, 48.0);
        let mut b = Builtin::Filter(f);
        let k = b.settings().iter().position(|x| x.name == "Quality").unwrap();
        b.set_setting(k, 3);
        let Builtin::Filter(f) = b else { unreachable!() };
        assert_eq!(f.quality, daw_core::fx::Oversampling::X16);
        assert_eq!(quality_name(f.quality), "16x");
    }

    #[test]
    fn picked_filters_change_together() {
        let (mut s, id) = scene();
        let size = Area { w: 900.0, h: 200.0, v: FreqView::FULL, db: RANGE };
        add_at(&mut s, id, 0, [100.0, 80.0], size);
        s.fx_ui.filter_picked = 0b11;
        act(&mut s, id, 0, 0, "style:0");
        let f = read::<FilterFx>(&s, id, 0).unwrap();
        assert!(f.filters[0].style == FilterStyle::Clean && f.filters[1].style == FilterStyle::Clean);
        let dials = band_dials(&f, 0);
        assert!(dials.contains(&param(0, k::PAN)) && !dials.contains(&param(0, k::GAIN)));
        assert!(drop_target(&Builtin::Filter(f), size.v, dot(&f.filters[1], size), [size.w, size.h]) == Some(param(1, k::FREQ)));
    }
}
