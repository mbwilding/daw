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
        if self.project.markers.iter().any(|m| (m.position - at).abs() < 1e-6) {
            return;
        }
        let index = self.project.marker_index(at);
        self.edit("Add marker", Edit::InsertMarker { index, marker: Marker { position: at, name: String::new() } });
        self.notice = Some(format!("Added marker {}", index + 1));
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
