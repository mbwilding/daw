//! The envelope point editor, as REAPER's "Set Envelope Point Value": a point's position,
//! value, shape and bezier tension, typed or dragged. Ctrl double click on a point opens it, as
//! does "Edit point…" on its right click menu or Edit > Edit envelope point.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::theme::*;
use crate::views::curve::{Axis, LaneId};
use crate::views::item_props::{number, param};
use daw_core::fx::Unit;
use daw_core::{Point, Shape as Ease};
use rune_ui::{El, PopupMenu, row, text};

/// The open editor: the point, by its lane and place, and the undo depth it opened at.
pub struct PointEditor {
    pub lane: LaneId,
    pub index: usize,
    pub depth: usize,
}

impl State {
    pub fn open_point_editor(&mut self, lane: LaneId, index: usize) {
        if self.lane_points(lane).get(index).is_none() {
            return;
        }
        self.pick_points(lane, vec![index]);
        self.point_editor = Some(PointEditor { lane, index, depth: self.history.depth() });
    }

    /// Edit > Edit envelope point: the first picked point.
    pub fn open_point_editor_picked(&mut self) {
        match self.picked_lane().and_then(|(lane, picked)| Some((lane, *picked.iter().min()?))) {
            Some((lane, index)) => self.open_point_editor(lane, index),
            None => self.notice = Some("Pick an envelope point to edit it".into()),
        }
    }

    pub fn point_editor_ok(&mut self) {
        if let Some(e) = self.point_editor.take() {
            self.history.squash(e.depth, "Edit envelope point");
        }
    }

    pub fn point_editor_cancel(&mut self) {
        let Some(e) = self.point_editor.take() else { return };
        if self.history.depth() > e.depth {
            self.history.squash(e.depth, "Edit envelope point");
            self.undo();
            self.notice = None;
        }
    }

    /// Change the edited point with `f`, kept between its neighbours, as part of gesture `g`.
    pub fn point_change(&mut self, g: Gesture, f: impl FnOnce(&mut Point)) {
        let Some((lane, index)) = self.point_editor.as_ref().map(|e| (e.lane, e.index)) else { return };
        let mut pts = self.lane_points(lane).into_owned();
        let Some(was) = pts.get(index).copied() else { return };
        let spec = self.lane_spec(lane);
        let mut p = was;
        f(&mut p);
        let gap = match spec.axis {
            Axis::Qn => 1.0 / 64.0,
            Axis::Secs => 0.001,
        };
        let lo = index.checked_sub(1).map_or(0.0, |k| pts[k].at + gap);
        let hi = pts.get(index + 1).map_or(f64::MAX, |n| n.at - gap);
        p.at = if spec.fixed_first && index == 0 { was.at } else { p.at.clamp(lo, hi.max(lo)) };
        p.value = p.value.clamp(spec.min.min(spec.max), spec.max.max(spec.min));
        p.tension = p.tension.clamp(-1.0, 1.0);
        if g == Gesture::Step && p == was {
            return;
        }
        pts[index] = p;
        self.lane_set(lane, pts, g);
    }
}

pub fn view(s: &State, e: &PointEditor) -> El {
    let close = |s: &mut State| s.point_editor_cancel();
    let Some(p) = s.lane_points(e.lane).get(e.index).copied() else { return kit::clear_scrim("point-editor-scrim", rune_ui::el(), close) };
    let spec = s.lane_spec(e.lane);
    let tempo = s.project.tempo.clone();
    let secs = match spec.axis {
        Axis::Qn => tempo.secs_at(p.at),
        Axis::Secs => p.at,
    };
    let axis = spec.axis;
    let position = number("point-position", "Position", secs, param("Position", 0.0, 1e6, Unit::Secs), (0.01, secs), move |s, v, g| {
        let at = match axis {
            Axis::Qn => s.project.tempo.qn_at(v.max(0.0)),
            Axis::Secs => v.max(0.0),
        };
        s.point_change(g, |p| p.at = at);
    });
    let span = (spec.max - spec.min).abs().max(1e-9);
    let mut value_param = param("Value", spec.min, spec.max, Unit::Plain);
    value_param.default = spec.rest.unwrap_or(spec.min) as f32;
    let value = number("point-value", "Value", p.value, value_param, (span / 200.0, spec.rest.unwrap_or(p.value)), |s, v, g| s.point_change(g, |p| p.value = v));
    let shape = p.shape;
    let shape_pick = kit::picker("point-shape", shape.label(), 130.0, move |_: &State| PopupMenu::picker(Ease::ALL.map(|v| (format!("{v:?}"), v.label().to_string())), &format!("{shape:?}")), |s: &mut State, id| {
        if let Some(v) = Ease::ALL.into_iter().find(|v| format!("{v:?}") == id) {
            s.point_change(Gesture::Step, |p| p.shape = v);
        }
    });
    let tension = (p.shape == Ease::Bezier).then(|| number("point-tension", "Bezier tension", p.tension, param("Bezier tension", -1.0, 1.0, Unit::Plain), (0.01, 0.0), |s, v, g| s.point_change(g, |p| p.tension = v)));
    let shown = s.auto_text(e.lane, p.value);
    let card = kit::dialog::<State>("point-editor", "Set envelope point value", 380.0, 18.0)
        .gap(14.0)
        .child(row().w_full().center_y().justify_between().child(text("Envelope point").font(TITLE).color(TEXT())).child(text(shown).font(SMALL).color(DIM())))
        .child(row().gap(8.0).wrap().child(position).child(value))
        .child(row().gap(8.0).center_y().child(text("Shape").font(BODY).color(TEXT_2()).w(60.0)).child(shape_pick))
        .children(tension)
        .child(kit::dialog_actions([kit::cancel("point-cancel", close), kit::text_button("point-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.point_editor_ok())]));
    kit::clear_scrim("point-editor-scrim", card, close).center()
}

#[cfg(test)]
mod tests {
    use crate::app::State;
    use crate::views::curve::LaneId;
    use daw_core::{Point, Shape as Ease};

    #[test]
    fn the_point_editor_sets_position_value_shape_and_tension_as_one_step() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.add_lane(id, daw_core::Target::Volume);
        let lane = LaneId::Auto(Some(id), 0);
        let pts = vec![Point { at: 0.0, value: 0.0, shape: Ease::Linear, tension: 0.0 }, Point { at: 1.0, value: 0.0, shape: Ease::Linear, tension: 0.0 }, Point { at: 3.0, value: 0.0, shape: Ease::Linear, tension: 0.0 }];
        s.lane_set(lane, pts, crate::kit::Gesture::Step);
        s.pick_points(lane, vec![1]);
        let depth = s.history.depth();
        let c = crate::views::menus::Cmd::parse("envelope-point-edit").expect("a menu command");
        crate::views::menus::run(&mut s, c);
        assert!(s.point_editor.is_some());
        s.point_change(crate::kit::Gesture::Step, |p| p.at = 9.0);
        assert!((s.lane_points(lane)[1].at - 2.999).abs() < 1e-9, "it stays before the next point: {}", s.lane_points(lane)[1].at);
        s.point_change(crate::kit::Gesture::Step, |p| {
            p.at = 2.0;
            p.value = -6.0;
            p.shape = Ease::Bezier;
            p.tension = 0.5;
        });
        let p = s.lane_points(lane)[1];
        assert_eq!((p.at, p.value, p.shape, p.tension), (2.0, -6.0, Ease::Bezier, 0.5));
        s.point_editor_ok();
        assert_eq!(s.history.depth(), depth + 1, "one undo step");
        s.undo();
        assert_eq!(s.lane_points(lane)[1].at, 1.0);
    }
}
