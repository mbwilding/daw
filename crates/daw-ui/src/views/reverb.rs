//! The reverb's editor: the tail's decay time across the spectrum, shaped by the decay EQ, and
//! the EQ after it, over the live spectrum, with cards for the space, character and dynamics.

pub use daw_gui::editors::reverb::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::FreqView;
    use crate::views::fx_kit::{change, read};
    use crate::app::State;
    use crate::kit::Gesture;
    use daw_core::fx::{DecayShape, FilterShape, REVERB_DECAY_START, Reverb, ReverbStyle};
    use rune_ui::{Key, KeyEvent, Phase};
    use std::time::Instant;

    #[test]
    fn every_style_shows_each_of_its_dials_once() {
        for style in ReverbStyle::ALL {
            let (a, b, c) = style_cards(style);
            let mut all: Vec<usize> = a.iter().chain(b).chain(c).copied().collect();
            let n = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), n, "{style:?}");
            assert!(all.iter().all(|&i| i < REVERB_DECAY_START), "{style:?}");
        }
    }

    #[test]
    fn a_decay_band_dot_sits_on_its_decay_and_dragging_it_sets_the_ratio() {
        let mut r = Reverb::default();
        let i = r.add_decay(DecayShape::Bell, 500.0).unwrap();
        r.decay[i].ratio = 2.0;
        let (_, [_, y]) = dots(&r, FreqView::FULL, false, [800.0, 200.0], DB)[0];
        assert!((y_secs(y, 200.0) - r.decay_secs() * 2.0).abs() < 1e-2);
        assert!((y_gain(gain_y(6.0, 200.0, 18.0), 200.0, 18.0) - 6.0).abs() < 1e-3);
    }

    #[test]
    fn holding_freeze_freezes_only_while_held_and_a_click_latches_it() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Reverb");
        let undo = s.history.undo_label().map(str::to_string);
        let frozen = |s: &State| read::<Reverb>(s, id, 0).unwrap().freeze;
        freeze_drag(&mut s, Phase::Down, false, id, 0);
        assert!(frozen(&s), "frozen as soon as it's pressed");
        s.fx_ui.reverb_freeze_held = Some((Instant::now() - std::time::Duration::from_secs(1), false));
        freeze_drag(&mut s, Phase::Up, false, id, 0);
        assert!(!frozen(&s), "letting go of a hold lets go of the tail");
        assert!(!freeze_latches(s.fx_ui.reverb_freeze_held.take(), Instant::now()), "the press after a hold doesn't latch");
        assert_eq!(s.history.undo_label().map(str::to_string), undo, "holding leaves no undo step");
        freeze_drag(&mut s, Phase::Down, false, id, 0);
        freeze_drag(&mut s, Phase::Up, false, id, 0);
        assert!(freeze_latches(s.fx_ui.reverb_freeze_held.take(), Instant::now()), "a click latches");
        assert!(freeze_latches(None, Instant::now()), "so does a key");
        let long_ago = Instant::now() - std::time::Duration::from_secs(5);
        assert!(freeze_latches(Some((long_ago, true)), Instant::now()), "a hold long gone doesn't swallow the next press");
    }

    #[test]
    fn bands_are_added_in_the_layer_shown_and_deleted_with_the_key() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Reverb");
        s.fx_ui.reverb_post = true;
        change::<Reverb>(&mut s, id, 0, "Add", Gesture::Step, |r| {
            r.add_post(FilterShape::HighCut, 8000.0);
        });
        s.fx_ui.reverb_band = Some(0);
        assert!(key(&mut s, &KeyEvent { key: Key::Delete, mods: rune_ui::Mods::default() }, id, 0));
        assert!(read::<Reverb>(&s, id, 0).unwrap().post.iter().all(|b| !b.used));
    }

    #[test]
    fn matching_an_impulse_response_file_takes_its_decay_in_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Reverb");
        let source = Reverb { space: 4.0, mix: 1.0, ..Reverb::default() };
        let mut fx = daw_dsp::Fx::new(&daw_core::fx::Builtin::Reverb(source), RATE, 120.0);
        let mut ir = vec![0.0; (6.0 * RATE) as usize * 2];
        ir[0] = 1.0;
        ir[1] = 1.0;
        fx.process(&mut ir);
        let path = daw_core::scratch::path("daw-ir-test.wav");
        daw_media::write_wav(&path, RATE as u32, &ir, daw_media::WavFormat::Float32).unwrap();
        match_impulse(&mut s, id, 0, &path).unwrap();
        let _ = std::fs::remove_file(&path);
        let r = read::<Reverb>(&s, id, 0).unwrap();
        assert!((r.decay_secs() / 4.0 - 1.0).abs() < 0.3, "{}", r.decay_secs());
        assert!((r.mix - 0.25).abs() < 1e-6, "the mix stays");
        s.undo();
        assert_eq!(read::<Reverb>(&s, id, 0).unwrap().space, Reverb::default().space);
        assert!(match_impulse(&mut s, id, 0, std::path::Path::new("no such file.wav")).is_err());
    }
}
