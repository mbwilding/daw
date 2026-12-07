//! REAPER's number pad item editing: move items, their edges or their contents by its nudge
//! amount (10 ms unless set in its nudge dialog), whether snapping is on or not.

use crate::app::State;
use daw_core::Item;

use crate::theme::*;
use rune_ui::{El, row, text};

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
        let amount = self.settings.nudge();
        let by = if right { amount } else { -amount };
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

/// REAPER's nudge dialog (N): how far the number pad moves items, and buttons to move them.
pub fn view(s: &State) -> El {
    let ms = s.settings.nudge() * 1000.0;
    let step = |key: &str, label: &str, by: f64| crate::kit::text_button(key, label, None).on_press(move |s: &mut State| {
        s.settings.nudge = Some((s.settings.nudge() * 1000.0 + by).max(1.0) / 1000.0);
        s.save_settings();
    });
    let amount = row().gap(4.0).center_y().child(step("nudge-less-10", "−10", -10.0)).child(step("nudge-less", "−1", -1.0)).child(text(format!("{ms:.0} ms")).font(BODY).color(TEXT()).w(80.0)).child(step("nudge-more", "+1", 1.0)).child(step("nudge-more-10", "+10", 10.0));
    let go = |key: &str, label: &str, how: Nudge| crate::kit::text_button(key, label, Some(CYAN())).on_press(move |s: &mut State| s.nudge_items(how));
    let card = crate::kit::dialog::<State>("nudge", "Nudge items", 420.0, 16.0)
        .gap(12.0)
        .child(row().gap(12.0).center_y().child(text("By").font(SMALL).color(DIM()).w(40.0)).child(amount))
        .child(row().gap(6.0).child(go("nudge-go-left", "◀ Nudge left", Nudge::Left)).child(go("nudge-go-right", "Nudge right ▶", Nudge::Right)))
        .child(crate::kit::dialog_actions([crate::kit::text_button("nudge-close", "Close", None).on_press(|s: &mut State| s.nudge_open = false)]));
    crate::kit::scrim("nudge-scrim", card, |s: &mut State| s.nudge_open = false)
}

impl State {
    /// Escape or Enter closes the nudge or note filter dialog. Returns whether it took the key.
    pub fn dialog_key(&mut self, e: &rune_ui::KeyEvent) -> bool {
        let close = matches!(e.key, rune_ui::Key::Escape | rune_ui::Key::Enter);
        if close && (self.nudge_open || self.piano.filter_open) {
            (self.nudge_open, self.piano.filter_open) = (false, false);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ItemRef;

    #[test]
    fn items_move_and_trim_by_reapers_nudge() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.snap = true;
        s.item = Some(ItemRef { track: s.project.tracks[0].id, index: 0 });
        let get = |s: &State| s.item(s.item.unwrap()).unwrap().clone();
        let was = get(&s);
        s.nudge_items(Nudge::Right);
        let step = get(&s).position - was.position;
        assert!((step - 0.010).abs() < 1e-9, "10 ms, snapping or not");
        s.settings.nudge = Some(0.1);
        let at = get(&s).position;
        s.nudge_items(Nudge::Right);
        assert!((get(&s).position - at - 0.1).abs() < 1e-9, "as far as the nudge dialog says");
        s.settings.nudge = None;
        s.nudge_items(Nudge::RightShrink);
        assert!(get(&s).length < was.length);
        s.nudge_items(Nudge::LeftShrink);
        assert!(get(&s).position > was.position + step - 1e-9 && get(&s).offset > was.offset);
        let before = get(&s);
        s.nudge_items(Nudge::ContentsLeft);
        assert!(get(&s).offset > before.offset && get(&s).position == before.position);
    }
}
