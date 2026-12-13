//! REAPER's zoom history: each zoom keeps the view it left, so "Restore previous zoom level"
//! (also Ctrl middle click) and "Restore next zoom level" step back and forth through them,
//! and the zoom/scroll versions bring the scroll back too. Zooms close together, as a wheel's
//! notches or a pinch are, count as one.

use crate::app::State;
use crate::views::menus::{Ran, Ui};
use daw_core::{Edit, TrackId};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many views back the history keeps.
const KEPT: usize = 64;

/// Zooms closer together than this are one step.
const TOGETHER: Duration = Duration::from_millis(600);

/// A view as the history keeps it: where it starts, how many bars it shows, how far down the
/// tracks are scrolled and each track's height.
#[derive(Clone, Debug, PartialEq)]
pub struct Zoom {
    pub view: f64,
    pub bars: f32,
    pub rows_y: f32,
    pub heights: Vec<(TrackId, Option<f32>)>,
}

#[derive(Default)]
pub struct Zooms {
    back: VecDeque<Zoom>,
    ahead: Vec<Zoom>,
    last: Option<Instant>,
}

impl Zooms {
    /// Forget every view, as a new project does.
    pub fn clear(&mut self) {
        *self = Zooms::default();
    }

    /// Start the next zoom as a step of its own, however soon it comes.
    pub fn part(&mut self) {
        self.last = None;
    }

    pub fn can_go(&self, back: bool) -> bool {
        if back { !self.back.is_empty() } else { !self.ahead.is_empty() }
    }
}

impl State {
    fn zoom_now(&self) -> Zoom {
        Zoom { view: self.view, bars: self.bars, rows_y: self.lives.rows_y.get(), heights: self.project.tracks.iter().map(|t| (t.id, t.height)).collect() }
    }

    /// Keep the view as it is before a zoom changes it.
    pub fn note_zoom(&mut self) {
        let now = Instant::now();
        let together = self.zooms.last.is_some_and(|t| now.duration_since(t) < TOGETHER);
        self.zooms.last = Some(now);
        if together {
            return;
        }
        let z = self.zoom_now();
        if self.zooms.back.back() == Some(&z) {
            return;
        }
        if self.zooms.back.len() == KEPT {
            self.zooms.back.pop_front();
        }
        self.zooms.back.push_back(z);
        self.zooms.ahead.clear();
    }

    /// Go back (or forward) a zoom, as REAPER's "Restore previous/next zoom level", keeping the
    /// middle of the view where it is; with `scroll`, as its "zoom/scroll position", where the
    /// view was too.
    pub fn restore_zoom(&mut self, back: bool, scroll: bool) -> Ran {
        let z = if back { self.zooms.back.pop_back() } else { self.zooms.ahead.pop() };
        let Some(z) = z else {
            self.notice = Some(if back { "No earlier zoom to go back to".into() } else { "No later zoom to go forward to".into() });
            return Ran::Done;
        };
        let now = self.zoom_now();
        if back {
            self.zooms.ahead.push(now);
        } else {
            self.zooms.back.push_back(now);
        }
        self.zooms.last = None;
        let changed: Vec<Edit> = z.heights.iter().filter(|(id, h)| self.project.track(*id).is_some_and(|t| t.height != *h)).map(|&(id, height)| Edit::Height { id, height }).collect();
        if !changed.is_empty() && Edit::Batch(changed).apply(&mut self.project).is_ok() {
            self.sync();
        }
        let from = if scroll { z.view } else { self.view + (self.bars - z.bars) as f64 / 2.0 };
        self.bars = z.bars.clamp(crate::grid::MIN_BARS, 1024.0);
        self.view = from.max(0.0);
        self.after_view();
        if scroll { Ran::Ui(Ui::ScrollTo(z.rows_y)) } else { Ran::Ui(Ui::Instant) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_and_next_zoom_step_through_the_views_zoomed_away_from() {
        let mut s = State::new();
        s.add_track();
        (s.view, s.bars) = (4.0, 16.0);
        s.zoom(0.5, 0.0);
        s.zooms.part();
        s.zoom_tracks(2.0);
        s.zooms.part();
        let tall = s.project.tracks[0].height;
        s.show_bars(10.0, 2.0);
        assert_eq!(s.bars, 2.0);
        s.restore_zoom(true, false);
        assert_eq!(s.bars, 8.0, "back to the zoom before");
        assert_eq!(s.view, 7.0, "around the same middle");
        s.restore_zoom(true, false);
        assert_eq!(s.project.tracks[0].height, None, "the tracks' heights too");
        s.restore_zoom(true, true);
        assert_eq!((s.view, s.bars), (4.0, 16.0), "with the scroll as it was");
        assert!(!s.zooms.can_go(true));
        s.restore_zoom(false, true);
        assert_eq!((s.project.tracks[0].height, s.bars), (None, 8.0));
        s.restore_zoom(false, false);
        assert_eq!(s.project.tracks[0].height, tall);
        s.zoom(0.5, 0.0);
        assert!(!s.zooms.can_go(false), "a new zoom forgets the ones ahead");
    }

    #[test]
    fn a_wheels_notches_close_together_are_one_step() {
        let mut s = State::new();
        s.bars = 16.0;
        for _ in 0..5 {
            s.zoom(0.8, 0.0);
        }
        s.restore_zoom(true, false);
        assert_eq!(s.bars, 16.0);
    }

    #[test]
    fn zooming_tracks_brings_every_track_to_one_height_and_new_tracks_take_it() {
        let mut s = State::new();
        for _ in 0..3 {
            s.add_track();
        }
        let ids: Vec<_> = s.project.tracks.iter().map(|t| t.id).collect();
        Edit::Height { id: ids[2], height: Some(300.0) }.apply(&mut s.project).unwrap();
        s.zoom_tracks(1.25);
        let heights: Vec<_> = s.project.tracks.iter().map(|t| t.height).collect();
        assert!(heights.iter().all(|&h| h == heights[0]), "one height for all: {heights:?}");
        let h = heights[0].expect("taller than the default");
        assert!((h - crate::views::arrange::ROW_H * 1.25).abs() < 0.5, "from the height most shared, not the tall one: {h}");
        s.add_track();
        assert_eq!(s.project.tracks.last().unwrap().height, Some(h), "a new track comes in at the zoom");
    }
}
