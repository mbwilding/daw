//! Markers and the time selection.

use crate::app::State;
use daw_core::{Edit, Marker};

impl State {
    /// The playhead while playing, otherwise the edit cursor.
    pub fn now(&mut self) -> f64 {
        match self.engine.as_mut() {
            Some(e) if self.playing => e.secs(),
            _ => self.cursor,
        }
    }

    pub fn add_marker(&mut self) {
        let at = self.now();
        self.add_marker_at(at);
    }

    pub fn add_marker_at(&mut self, at: f64) {
        self.add_marker_in(at, 0);
    }

    /// Add a marker at `at` seconds in marker lane `lane`.
    pub fn add_marker_in(&mut self, at: f64, lane: u16) {
        if self.project.markers.iter().any(|m| m.lane == lane && (m.position - at).abs() < 1e-6) {
            return;
        }
        let index = self.project.marker_index(at);
        self.edit("Add marker", Edit::InsertMarker { index, marker: Marker { lane, ..Marker::new(at, String::new()) } });
        self.notice = Some(format!("Added marker {}", index + 1));
    }

    /// A region over the time selection, or the loop points when there is none.
    pub fn add_region(&mut self) {
        let span = self.selection.filter(|(a, b)| b > a).or_else(|| self.project.has_loop().then_some(self.project.loop_range));
        let Some((start, end)) = span else {
            self.notice = Some("Select some time or set loop points to make a region".into());
            return;
        };
        self.add_region_at(start, end);
    }

    pub fn add_region_at(&mut self, start: f64, end: f64) {
        let mut regions = self.project.regions.clone();
        let n = regions.len() + 1;
        let color = daw_core::PALETTE[(n - 1) % daw_core::PALETTE.len()];
        regions.push(daw_core::project::Region { name: format!("Region {n}"), start, end, color, matrix: Default::default() });
        self.edit("Add region", Edit::SetRegions { regions });
        self.notice = Some(format!("Added region {n}"));
    }

    pub fn remove_region(&mut self, index: usize) {
        let mut regions = self.project.regions.clone();
        if index < regions.len() {
            regions.remove(index);
            self.edit("Remove region", Edit::SetRegions { regions });
        }
    }

    pub fn delete_marker(&mut self, index: usize) {
        if index < self.project.markers.len() {
            self.edit("Delete marker", Edit::RemoveMarker { index });
        }
    }

    pub fn move_marker(&mut self, index: usize, position: f64) {
        if self.project.markers.get(index).is_some_and(|m| m.position != position)
            && let Some(e) = Edit::move_marker(&self.project, index, position)
        {
            self.edit("Move marker", e);
        }
    }

    pub fn goto_marker(&mut self, index: usize) {
        if let Some(at) = self.project.markers.get(index).map(|m| m.position) {
            self.seek(at);
        }
    }

    /// REAPER's "Markers: Go to next marker/project end", or with false its previous marker or
    /// the project's start.
    pub fn step_marker(&mut self, next: bool) {
        let at = self.cursor;
        let marks = self.project.markers.iter().map(|m| m.position);
        let to = if next { marks.filter(|&p| p > at + 1e-9).reduce(f64::min).unwrap_or_else(|| self.project.end()) } else { marks.filter(|&p| p < at - 1e-9).reduce(f64::max).unwrap_or(0.0) };
        self.seek(to);
    }

    /// Move the loop points a grid line right, or left with false, keeping their length.
    pub fn shift_loop(&mut self, right: bool) {
        let (a, b) = self.project.loop_range;
        if b <= a {
            return;
        }
        let by = (crate::views::arrange::grid_next(self, a, right) - a).max(-a);
        self.set_loop(Some((a + by, b + by)));
    }

    /// Set the loop points, and the time selection with them, as in Reaper.
    pub fn set_loop(&mut self, range: Option<(f64, f64)>) {
        let range = range.map(|(a, b)| (a.min(b).max(0.0), a.max(b).max(0.0))).filter(|(a, b)| b - a > 1e-6);
        self.selection = range;
        let next = range.unwrap_or((0.0, 0.0));
        if self.project.loop_range != next {
            self.project.loop_range = next;
            self.touch();
        }
    }

    /// Set the time selection. The loop follows it, as in Reaper.
    pub fn set_selection(&mut self, range: Option<(f64, f64)>) {
        self.selection = range.filter(|(a, b)| b - a > 1e-6);
        if let Some(r) = self.selection
            && self.project.loop_range != r
        {
            self.project.loop_range = r;
            self.touch();
        }
    }
}
