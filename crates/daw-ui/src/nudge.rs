//! REAPER's number pad item editing: move items, their edges or their contents a step at a
//! time, the grid's while snapping is on and a pixel otherwise.

use crate::app::State;
use daw_core::Item;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nudge {
    Left,
    Right,
    Up,
    Down,
    EdgesLeft,
    EdgesRight,
    ContentsLeft,
    ContentsRight,
    LeftGrow,
    LeftShrink,
    RightShrink,
    RightGrow,
}

impl Nudge {
    pub const ALL: [(Nudge, &'static str, &'static str); 12] = [
        (Nudge::Left, "item-nudge-left", "Move items left"),
        (Nudge::Right, "item-nudge-right", "Move items right"),
        (Nudge::Up, "item-nudge-up", "Move items up a track"),
        (Nudge::Down, "item-nudge-down", "Move items down a track"),
        (Nudge::EdgesLeft, "item-edges-left", "Move items left, keeping their contents' timing"),
        (Nudge::EdgesRight, "item-edges-right", "Move items right, keeping their contents' timing"),
        (Nudge::ContentsLeft, "item-contents-left", "Move contents of items left"),
        (Nudge::ContentsRight, "item-contents-right", "Move contents of items right"),
        (Nudge::LeftGrow, "item-left-grow", "Grow left edge of items"),
        (Nudge::LeftShrink, "item-left-shrink", "Shrink left edge of items"),
        (Nudge::RightShrink, "item-right-shrink", "Shrink right edge of items"),
        (Nudge::RightGrow, "item-right-grow", "Grow right edge of items"),
    ];

    pub fn parse(id: &str) -> Option<Nudge> {
        Nudge::ALL.into_iter().find(|n| n.1 == id).map(|n| n.0)
    }
}

impl State {
    pub fn nudge_items(&mut self, how: Nudge) {
        let refs = self.selected_items();
        let Some(at) = refs.first().and_then(|&r| self.item(r)).map(|i| i.position) else { return };
        let right = !matches!(how, Nudge::Left | Nudge::EdgesLeft | Nudge::ContentsLeft | Nudge::LeftGrow | Nudge::RightShrink);
        let by = if self.snap {
            crate::views::arrange::grid_next(self, at, right) - at
        } else {
            let t = &self.project.tempo;
            let secs = t.bar_start(self.view + self.bars as f64) - t.bar_start(self.view);
            let pixel = secs / (self.lives.lane_width.get() as f64).max(1.0);
            if right { pixel } else { -pixel }
        };
        let tempo = self.project.tempo.clone();
        let edit = |s: &mut State, label: &str, f: &dyn Fn(&mut Item)| s.change_items(label, &refs, |i| f(i));
        match how {
            Nudge::Left | Nudge::Right => {
                let shown = crate::views::shown(&self.project);
                self.move_items(by.max(-at), 0, 0, false, &shown);
            }
            Nudge::Up | Nudge::Down => {
                let shown = crate::views::shown(&self.project);
                self.move_items(0.0, if how == Nudge::Up { -1 } else { 1 }, 0, false, &shown);
            }
            Nudge::EdgesLeft | Nudge::EdgesRight => edit(self, "Move item edges", &|i| {
                let by = by.max(-i.position);
                let end = i.end();
                i.trim_end(end + by, &tempo);
                i.trim_start(i.position + by, &tempo, None);
            }),
            Nudge::ContentsLeft | Nudge::ContentsRight => edit(self, "Move item contents", &|i| i.offset -= by),
            Nudge::LeftGrow | Nudge::LeftShrink => edit(self, "Trim item start", &|i| {
                let to = (i.position + by).clamp(0.0, i.end() - 0.001);
                i.trim_start(to, &tempo, None);
            }),
            Nudge::RightShrink | Nudge::RightGrow => edit(self, "Trim item end", &|i| {
                let to = (i.end() + by).max(i.position + 0.001);
                i.trim_end(to, &tempo);
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ItemRef;

    #[test]
    fn items_move_and_trim_a_grid_step_at_a_time() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.snap = true;
        s.item = Some(ItemRef { track: s.project.tracks[0].id, index: 0 });
        let get = |s: &State| s.item(s.item.unwrap()).unwrap().clone();
        let was = get(&s);
        s.nudge_items(Nudge::Right);
        let step = get(&s).position - was.position;
        assert!(step > 0.0);
        s.nudge_items(Nudge::RightShrink);
        assert!(get(&s).length < was.length);
        s.nudge_items(Nudge::LeftShrink);
        assert!(get(&s).position > was.position + step - 1e-9 && get(&s).offset > was.offset);
        let before = get(&s);
        s.nudge_items(Nudge::ContentsLeft);
        assert!(get(&s).offset > before.offset && get(&s).position == before.position);
    }
}
