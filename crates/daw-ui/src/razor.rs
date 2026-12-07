//! Razor edits in the arrange view, as REAPER's: Alt drag (or Alt right drag) draws areas over
//! tracks or some of a track's fixed lanes, and what's under them moves, copies, deletes or
//! splits as one step. The areas are this person's own; a group's media lead carries them to
//! its followers.

use crate::app::State;
use daw_core::TrackId;
use daw_core::razor::{self, Area};

/// A razor drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub enum RazorDrag {
    /// Drawing from `start` on track `track` (on fixed lane `lane`, if it has them), with the
    /// areas there were before kept when adding.
    Draw { base: Vec<Area>, track: TrackId, start: f64, lane: Option<u16> },
    /// Moving or copying the areas, by points across and down.
    Move { dx: f32, dy: f32, copy: bool },
    /// Drawing from `start` on one of track `track`'s automation lanes, the one moving `target`.
    Envelope { base: Vec<Area>, track: TrackId, target: daw_core::Target, start: f64 },
}

impl State {
    /// The areas razor edits act on: those drawn, and with grouping on, the same times on the
    /// tracks their tracks lead in media edits.
    pub fn razor_areas(&self) -> Vec<Area> {
        if self.settings.no_item_grouping { self.razor.clone() } else { razor::linked(&self.project, &self.razor) }
    }

    /// The areas from `a` on track `from` to `b` on track `to`, over the shown tracks between
    /// and, on one track with fixed lanes, the lanes from `lanes.0` to `lanes.1`.
    pub fn razor_span(&self, from: TrackId, to: TrackId, a: f64, b: f64, lanes: Option<(u16, u16)>) -> Vec<Area> {
        let rows = crate::views::shown(&self.project);
        let (Some(i), Some(j)) = (rows.iter().position(|&t| t == from), rows.iter().position(|&t| t == to)) else { return Vec::new() };
        let one = i == j;
        rows[i.min(j)..=i.max(j)]
            .iter()
            .map(|&t| {
                let lanes = lanes.filter(|_| one && self.project.track(t).is_some_and(|t| t.fixed_lanes.is_some())).map(|(x, y)| (x.min(y), x.max(y)));
                Area { lanes, ..Area::new(t, a, b) }
            })
            .collect()
    }

    /// Set the razor areas to `base` with `new` laid over it, dropping any too short to hold
    /// anything.
    pub fn set_razor(&mut self, base: &[Area], new: Vec<Area>) {
        let mut out: Vec<Area> = base.iter().filter(|o| !new.iter().any(|n| n.track == o.track && n.start < o.end && n.end > o.start)).copied().collect();
        out.extend(new.into_iter().filter(|a| a.end - a.start > 1e-6));
        self.razor = out;
    }

    /// Start drawing a razor area at `at` on track `track`'s automation lane for `target` (the
    /// master's with [`TrackId::MASTER`]), over the areas there are with `add`, or in place of
    /// them.
    pub fn razor_envelope_start(&mut self, track: TrackId, target: daw_core::Target, at: f64, add: bool) {
        let base = if add { std::mem::take(&mut self.razor) } else { Vec::new() };
        self.razor.clone_from(&base);
        self.razor_drag = Some(RazorDrag::Envelope { base, track, target, start: at });
        if track == TrackId::MASTER {
            self.select_master();
        } else {
            self.selected = Some(track);
        }
        self.item = None;
        self.picked_items.clear();
    }

    /// Stretch the area being drawn on an automation lane to `at`.
    pub fn razor_envelope_to(&mut self, at: f64) {
        let Some(RazorDrag::Envelope { base, track, target, start }) = self.razor_drag.take() else { return };
        let area = Area { envelope: Some(target), ..Area::new(track, start, at) };
        let mut out: Vec<Area> = base.iter().filter(|o| !(o.track == track && o.envelope == Some(target) && o.start < area.end && o.end > area.start)).copied().collect();
        if area.end - area.start > 1e-6 {
            out.push(area);
        }
        self.razor = out;
        self.razor_drag = Some(RazorDrag::Envelope { base, track, target, start });
    }

    pub fn razor_delete(&mut self) {
        let areas = self.razor_areas();
        match razor::delete(&self.project, &areas) {
            Some(e) => {
                let gaps: Vec<_> = areas.iter().filter(|a| a.end > a.start && a.envelope.is_none()).map(|a| (a.track, a.lanes.filter(|l| l.0 == l.1).map(|l| l.0), daw_core::ripple::Gap::Cut(vec![(a.start, a.end)]))).collect();
                self.ripple_edit("Delete razor edit contents", e, &gaps, &[]);
                self.razor.clear();
                self.item = None;
                self.picked_items.clear();
            }
            None => self.notice = Some("Nothing under the razor edit areas".into()),
        }
    }

    pub fn razor_split(&mut self) {
        match razor::split(&self.project, &self.razor_areas()) {
            Some(e) => {
                self.edit("Split at razor edit areas", e);
                self.item = None;
                self.picked_items.clear();
            }
            None => self.notice = Some("No items cross the razor edit areas".into()),
        }
    }

    /// Move, or copy, what the areas hold by `secs` and `rows` down the shown tracks; the areas
    /// follow.
    pub fn razor_move(&mut self, secs: f64, rows: isize, copy: bool) {
        let list = crate::views::shown(&self.project);
        let areas = self.razor_areas();
        if let Some((e, moved)) = razor::shift(&self.project, &areas, secs, rows, &list, copy) {
            self.edit(if copy { "Copy razor edit contents" } else { "Move razor edit contents" }, e);
            let drawn = self.razor.len();
            self.razor = moved.into_iter().take(drawn).collect();
            self.item = None;
            self.picked_items.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Item;

    fn state() -> State {
        let mut s = State::new();
        s.project = daw_core::Project::default();
        for _ in 0..3 {
            let t = s.project.new_track();
            s.project.tracks.push(t);
        }
        s.project.tracks[0].items.push(Item::audio("a.wav", 0.0, 4.0));
        s.project.tracks[1].items.push(Item::audio("b.wav", 0.0, 4.0));
        s.project.assign_item_ids();
        s
    }

    #[test]
    fn areas_span_tracks_and_delete_split_and_move_what_they_hold() {
        let mut s = state();
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let span = s.razor_span(ids[0], ids[1], 1.0, 2.0, Some((0, 0)));
        assert_eq!(span.len(), 2);
        assert!(span.iter().all(|a| a.lanes.is_none()), "lanes only hold on one track that has them");
        s.set_razor(&[], span);
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::Split);
        assert_eq!(s.project.tracks[0].items.len(), 3, "Split cuts at the areas while there are some");
        s.undo();
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::DeleteSelected);
        let spans = |s: &State, k: usize| s.project.tracks[k].items.iter().map(|i| (i.position, i.end())).collect::<Vec<_>>();
        assert_eq!((spans(&s, 0), spans(&s, 1)), (vec![(0.0, 1.0), (2.0, 4.0)], vec![(0.0, 1.0), (2.0, 4.0)]));
        assert!(s.razor.is_empty(), "deleting clears the areas");
        s.undo();
        s.set_razor(&[], s.razor_span(ids[0], ids[0], 0.0, 1.0, None));
        s.razor_move(5.0, 2, true);
        assert_eq!(spans(&s, 2), [(5.0, 6.0)]);
        assert_eq!(s.razor, [Area::new(ids[2], 5.0, 6.0)], "the area goes with what it held");
    }

    #[test]
    fn an_area_drawn_on_an_automation_lane_holds_only_that_lane() {
        let mut s = state();
        let id = s.project.tracks[0].id;
        let mut vol = daw_core::Lane::new(daw_core::Target::Volume);
        vol.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.0), daw_core::Point::new(2.0, -12.0), daw_core::Point::new(4.0, 0.0)]);
        s.project.tracks[0].automation = vec![vol];
        s.razor_envelope_start(id, daw_core::Target::Volume, 1.0, false);
        s.razor_envelope_to(3.0);
        s.razor_drag = None;
        assert_eq!(s.razor.len(), 1);
        assert_eq!(s.razor[0].envelope, Some(daw_core::Target::Volume));
        s.razor_delete();
        assert_eq!(s.project.tracks[0].items.iter().map(|i| (i.position, i.end())).collect::<Vec<_>>(), [(0.0, 4.0)], "the item is left whole");
        assert!(!s.project.tracks[0].automation[0].curve.points.iter().any(|p| p.at == 2.0), "the point inside goes");
    }
}
