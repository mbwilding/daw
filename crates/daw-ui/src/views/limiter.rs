//! The limiter's controls, and its loudness and output meters.

pub use daw_gui::editors::limiter::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::State;
    use daw_core::fx::{Builtin, Limiter};

    fn limiter(b: Builtin) -> Limiter {
        let Builtin::Limiter(l) = b else { panic!() };
        l
    }

    #[test]
    fn alt_dragging_the_gain_moves_the_ceiling_the_other_way() {
        let start = Builtin::new("Limiter").unwrap();
        let was = limiter(start);
        let mut b = start;
        gain_apply(&mut b, 0, [0.0; 2], [0.0, -50.0], [60.0; 2], false);
        let plain = limiter(b);
        assert!((plain.gain_db - was.gain_db - 4.8).abs() < 1e-3, "{}", plain.gain_db);
        assert_eq!(plain.ceiling_db, was.ceiling_db);
        let mut b = start;
        gain_apply_linked(&mut b, 0, [0.0; 2], [0.0, -50.0], [60.0; 2], false);
        let linked = limiter(b);
        assert_eq!(linked.gain_db, plain.gain_db);
        assert!((linked.ceiling_db - (was.ceiling_db - 4.8)).abs() < 1e-3, "{}", linked.ceiling_db);
        let mut b = start;
        gain_apply_linked(&mut b, 0, [0.0; 2], [0.0, -1e4], [60.0; 2], false);
        assert_eq!((limiter(b).gain_db, limiter(b).ceiling_db), (24.0, -24.0), "both stop at the ends of their ranges");
    }

    #[test]
    fn the_compact_view_is_the_viewers_own_and_leaves_the_project_alone() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Limiter");
        let before = s.history.undo_label().map(str::to_string);
        super::super::menus::run(&mut s, super::super::menus::Cmd::LimiterCompact);
        assert!(s.fx_ui.limiter_compact);
        assert_eq!(s.history.undo_label().map(str::to_string), before);
    }
}
