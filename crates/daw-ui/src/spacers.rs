//! Visual spacers between tracks, as REAPER 7's: put in before or after the selected tracks,
//! taken out the same way, each kept on the track below it so it moves with that track.

use crate::app::State;
use daw_core::project::SPACER_H;
use daw_core::{Edit, TrackId};

/// What a spacer command does around the selected tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spacers {
    Before,
    After,
    Both,
    RemoveBefore,
    RemoveAfter,
    /// Take out every spacer in the project.
    Clear,
}

impl Spacers {
    pub fn parse(id: &str) -> Option<Spacers> {
        Some(match id {
            "spacer-before" => Spacers::Before,
            "spacer-after" => Spacers::After,
            "spacer-both" => Spacers::Both,
            "spacer-remove-before" => Spacers::RemoveBefore,
            "spacer-remove-after" => Spacers::RemoveAfter,
            "spacers-clear" => Spacers::Clear,
            _ => return None,
        })
    }
}

impl State {
    /// The first selected track, and the one shown after the last selected track, which hold
    /// the spacers before and after the selection.
    fn spacer_tracks(&self) -> (Option<TrackId>, Option<TrackId>) {
        let picked = self.selected_tracks();
        let shown = crate::views::shown(&self.project);
        let first = shown.iter().copied().find(|t| picked.contains(t));
        let after = shown.iter().rposition(|t| picked.contains(t)).and_then(|k| shown.get(k + 1).copied());
        (first, after)
    }

    /// The track after the selection when a spacer sits above it.
    pub fn spacer_after(&self) -> Option<TrackId> {
        self.spacer_tracks().1.filter(|&id| self.project.track(id).is_some_and(|t| t.spacer.is_some()))
    }

    pub fn spacers(&mut self, what: Spacers) {
        let (first, after) = self.spacer_tracks();
        let put = |id: Option<TrackId>, height: Option<f32>| id.map(|id| Edit::Spacer { id, height });
        let edits: Vec<Edit> = match what {
            Spacers::Before => put(first, Some(SPACER_H)).into_iter().collect(),
            Spacers::After => put(after, Some(SPACER_H)).into_iter().collect(),
            Spacers::Both => put(first, Some(SPACER_H)).into_iter().chain(put(after, Some(SPACER_H))).collect(),
            Spacers::RemoveBefore => put(first, None).into_iter().collect(),
            Spacers::RemoveAfter => put(after, None).into_iter().collect(),
            Spacers::Clear => self.project.tracks.iter().filter(|t| t.spacer.is_some()).map(|t| Edit::Spacer { id: t.id, height: None }).collect(),
        };
        let edits: Vec<Edit> = edits.into_iter().filter(|e| matches!(e, Edit::Spacer { id, height } if self.project.track(*id).is_some_and(|t| t.spacer.is_some() != height.is_some()))).collect();
        if edits.is_empty() {
            self.notice = Some(match what {
                Spacers::After => "A spacer goes above a track, and nothing follows the selection".into(),
                Spacers::Before | Spacers::Both if first.is_none() => "Select a track for the spacer".into(),
                _ => "No spacer to change there".into(),
            });
            return;
        }
        let label = if matches!(what, Spacers::Before | Spacers::After | Spacers::Both) { "Insert spacer" } else { "Remove spacer" };
        self.edit(label, Edit::Batch(edits));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{Cmd, run};

    #[test]
    fn spacers_go_in_and_out_around_the_selection_and_move_with_their_track() {
        let mut rt = crate::cursor::window(State::new());
        let s = &mut rt.state;
        for _ in 0..3 {
            s.add_track();
        }
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.selected = Some(ids[1]);
        run(s, Cmd::parse("spacer-both").unwrap());
        assert_eq!(s.project.tracks.iter().map(|t| t.spacer).collect::<Vec<_>>(), [None, Some(SPACER_H), Some(SPACER_H)], "before and after the selected track");
        s.undo();
        assert!(s.project.tracks.iter().all(|t| t.spacer.is_none()), "one undo step");
        rt.update(|s, _| {
            run(s, Cmd::parse("spacer-before").unwrap());
        });
        rt.frame(0.1);
        let gap = crate::cursor::rect(&rt, &format!("spacer-{}", ids[1].0));
        assert!((gap[3] - SPACER_H).abs() < 0.5, "the gap is drawn above its track: {gap:?}");
        let above = crate::cursor::rect(&rt, &format!("row-{}", ids[0].0));
        let below = crate::cursor::rect(&rt, &format!("track-{}", ids[1].0));
        assert!((below[1] - (above[1] + above[3]) - SPACER_H).abs() < 1.0, "the track sits under the gap");

        let (x, y) = (gap[0] + 400.0, gap[1] + gap[3] - 1.0);
        rt.pointer_move(x, y);
        rt.frame(0.2);
        rt.pointer_down(x, y);
        rt.frame(0.25);
        rt.pointer_move(x, y + 20.0);
        rt.frame(0.3);
        rt.pointer_up(x, y + 20.0);
        rt.frame(0.4);
        let h = rt.state.project.tracks[1].spacer.unwrap();
        assert!((h - (SPACER_H + 20.0)).abs() < 1.0, "dragging its edge makes it taller: {h}");

        let s = &mut rt.state;
        let moved = s.project.tracks[1].id;
        s.edit("Move", Edit::MoveTrack { id: moved, index: 2 });
        assert_eq!(s.project.tracks[2].spacer, Some(h), "it moves with the track below it");
        s.selected = Some(moved);
        run(s, Cmd::parse("spacer-remove-before").unwrap());
        assert!(s.project.tracks.iter().all(|t| t.spacer.is_none()));
        run(s, Cmd::parse("spacer-both").unwrap());
        run(s, Cmd::parse("spacers-clear").unwrap());
        assert!(s.project.tracks.iter().all(|t| t.spacer.is_none()));
        let edit: daw_core::Edit = serde_json::from_value(serde_json::json!({ "Spacer": { "id": moved.0, "height": 30.0 } })).unwrap();
        s.edit("MCP", edit);
        assert_eq!(s.project.track(moved).unwrap().spacer, Some(30.0), "MCP's edit tool reaches it");
    }
}
