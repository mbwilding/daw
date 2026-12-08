//! The chorus's, flanger's and phaser's editors. Each shows what its sweep does now and moves
//! with it: the chorus's voices across delay and the stereo field, the flanger's comb and the
//! phaser's notches over the spectrum, and under each the LFO's coming turns. Dragging sets
//! what's drawn: the delays, depth and width; the comb's place and feedback; the notches'
//! centre, range and feedback; and the LFO's rate and depth.

pub use daw_gui::editors::sweep::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fx_kit::{self};
    use crate::views::motion::{sync, synced};
    use crate::app::State;
    use daw_gui::editors::sweep::{BODY, STRIP};
    use daw_core::fx::{Builtin, Chorus, Phaser};

    fn dials(b: &Builtin) -> Vec<usize> {
        let rate = synced(b, 0);
        let mut v: Vec<usize> = match b {
            Builtin::Chorus(_) => vec![ch::VOICES, ch::DELAY, ch::DELAY2, ch::WIDTH, rate, ch::DEPTH, ch::SPREAD, ch::DETUNE, ch::FEEDBACK, ch::LOW_CUT, ch::HIGH_CUT, ch::MIX, ch::LEVEL],
            Builtin::Flanger(_) => vec![fl::MANUAL, rate, fl::DEPTH, fl::SPREAD, fl::DELAY, fl::FEEDBACK, fl::ENV, fl::ENV + 1, fl::ENV + 2, fl::MIX, fl::LEVEL],
            _ => vec![ph::FREQ, rate, ph::DEPTH, ph::SPREAD, ph::STAGES, ph::DEPTH2, ph::FEEDBACK, ph::ENV, ph::ENV + 1, ph::ENV + 2, ph::MIX, ph::LEVEL],
        };
        v.extend(sync(b).map(|(_, _, beats)| beats));
        v.sort_unstable();
        v.dedup();
        v
    }

    #[test]
    fn every_dial_has_a_card_and_the_names_match_their_places() {
        for kind in ["Chorus", "Flanger", "Phaser"] {
            let b = Builtin::new(kind).unwrap();
            assert_eq!(dials(&b), (0..b.params().len()).collect::<Vec<_>>(), "{kind} shows every dial");
        }
        let c = Builtin::new("Chorus").unwrap();
        assert_eq!([ch::VOICES, ch::DELAY2, ch::DETUNE, ch::WIDTH].map(|i| c.params()[i].name), ["Voices", "Delay 2", "Detune", "Width"]);
        let f = Builtin::new("Flanger").unwrap();
        assert_eq!([fl::MANUAL, fl::ENV, fl::FEEDBACK].map(|i| f.params()[i].name), ["Manual", "Env amount", "Feedback"]);
        let p = Builtin::new("Phaser").unwrap();
        assert_eq!([ph::FREQ, ph::STAGES, ph::DEPTH2, ph::ENV].map(|i| p.params()[i].name), ["Freq", "Stages", "Depth 2", "Env amount"]);
    }

    #[test]
    fn dragging_the_display_sets_what_it_draws() {
        let size = [900.0, 200.0];
        let mut c = Builtin::new("Chorus").unwrap();
        let Builtin::Chorus(start) = c else { panic!() };
        let at = [chorus_x(start.delay_ms, size[0]), 100.0];
        assert_eq!(hit(&c, at, size), Some(DELAY));
        apply(&mut c, DELAY, at, [100.0, 0.0], size, false);
        let Builtin::Chorus(moved) = c else { panic!() };
        assert!(moved.delay_ms > start.delay_ms + 5.0);
        let mut c = Builtin::Chorus(Chorus { width: 0.5, ..start });
        apply(&mut c, BODY, [600.0, 100.0], [30.0, -40.0], size, false);
        let Builtin::Chorus(moved) = c else { panic!() };
        assert!(moved.depth_ms > start.depth_ms && moved.width > 0.5, "across deepens, up widens");

        let mut f = Builtin::new("Flanger").unwrap();
        let Builtin::Flanger(start) = f else { panic!() };
        apply(&mut f, BODY, [400.0, 100.0], [80.0, 30.0], size, false);
        let Builtin::Flanger(moved) = f else { panic!() };
        assert!(comb_hz(&moved, moved.manual) > comb_hz(&start, start.manual) * 1.2, "right moves the comb up");
        assert!(moved.feedback < start.feedback, "down lowers the feedback");

        let mut p = Builtin::new("Phaser").unwrap();
        let Builtin::Phaser(start) = p else { panic!() };
        let (_, hi) = phaser_range(&start);
        assert_eq!(hit(&p, [fx_kit::freq_x(hi, size[0]), 100.0], size), Some(HIGH));
        apply(&mut p, HIGH, [0.0; 2], [50.0, 0.0], size, false);
        let Builtin::Phaser(wider) = p else { panic!() };
        assert!(wider.depth > start.depth + 0.3);
        let mut p = Builtin::new("Phaser").unwrap();
        apply(&mut p, BODY, [0.0; 2], [-60.0, 0.0], size, false);
        assert!(matches!(p, Builtin::Phaser(x) if x.freq < start.freq * 0.8));

        let mut synced_rate = Builtin::Phaser(Phaser { sync: true, ..start });
        strip_apply(&mut synced_rate, LFO, [0.0; 2], [90.0, -30.0], [900.0, STRIP], false);
        let Builtin::Phaser(x) = synced_rate else { panic!() };
        assert!(x.rate_beats < start.rate_beats && x.depth > start.depth, "right speeds a synced LFO up, up deepens it");
    }

    #[test]
    fn the_lfo_strip_and_notches_follow_the_sweep() {
        let p = Phaser { stages: 8.0, ..Phaser::default() };
        let b = Builtin::Phaser(p);
        let mut n = now(&State::new(), &b);
        assert!(n.at[0] == 0.0 && n.at[1] > 0.5, "at rest the right side runs ahead by the stereo offset");
        n.at = [1.0, 1.0];
        let up = daw_dsp::phaser_notches(&p, n.at[0], crate::views::eq::RATE);
        let rest = daw_dsp::phaser_notches(&p, 0.0, crate::views::eq::RATE);
        assert_eq!(up.len(), 4);
        assert!(up[0] > rest[0] * 1.9, "an octave up moves the notches up an octave");
        let curves = lfo_curves(&Builtin::Chorus(Chorus { voices: 6.0, ..Chorus::default() }), &now(&State::new(), &Builtin::new("Chorus").unwrap()));
        assert_eq!(curves.len(), 6);
        assert!(curves.iter().flat_map(|(c, _)| c).all(|v| (0.0..=1.0).contains(v)));
    }
}
