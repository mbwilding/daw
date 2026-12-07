//! REAPER's quantise dialog for notes: the grid, strength and which ends of the notes move,
//! heard in place while it's open.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::media::ItemRef;
use crate::theme::*;
use daw_core::{Edit, Item};
use rune_ui::{El, Key, KeyEvent, row, text};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    /// The grid in quarter notes.
    pub grid: f64,
    /// From 0 to 1.
    pub strength: f64,
    pub starts: bool,
    pub ends: bool,
    /// How far every second grid line moves late, from 0 to 1 of half a step.
    pub swing: f64,
    /// Lengths snap to whole grid steps, the starts staying put.
    pub lengths: bool,
}

pub struct Quantise {
    item: ItemRef,
    original: Item,
    anchor: f64,
    /// The notes it moves, as they were picked when it opened.
    which: Vec<usize>,
    pub options: Options,
}

const GRIDS: [(f64, &str); 7] = [(4.0, "1"), (2.0, "1/2"), (1.0, "1/4"), (0.5, "1/8"), (1.0 / 3.0, "1/8T"), (0.25, "1/16"), (0.125, "1/32")];

impl Quantise {
    fn quantised(&self) -> Item {
        let mut item = self.original.clone();
        let o = self.options;
        let anchor = self.anchor;
        let Some((notes, expr)) = item.expression_mut() else { return self.original.clone() };
        let snapped = |beat: f64| {
            let t = anchor + beat;
            let pair = (t / (2.0 * o.grid)).floor() * 2.0 * o.grid;
            let late = pair + o.grid * (1.0 + o.swing / 2.0);
            [pair, late, pair + 2.0 * o.grid].into_iter().min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t) - anchor
        };
        for &i in &self.which {
            let Some(n) = notes.get_mut(i) else { continue };
            let end = n.start + n.length;
            if o.starts {
                n.start = (n.start + (snapped(n.start) - n.start) * o.strength).max(0.0);
            }
            if o.lengths {
                let to = (n.length / o.grid).round().max(1.0) * o.grid;
                n.length += (to - n.length) * o.strength;
            }
            if o.ends && !o.lengths {
                let to = end + (snapped(end) - end) * o.strength;
                n.length = (to - n.start).max(o.grid / 8.0);
            }
        }
        daw_midi::sort(notes);
        daw_core::expression::tidy(notes, expr);
        item
    }
}

impl State {
    pub fn open_quantise(&mut self) {
        let Some((r, item)) = super::piano::target(self) else { return };
        let count = item.notes().map_or(0, <[_]>::len);
        let which = if self.piano.selected.is_empty() { (0..count).collect() } else { self.piano.selected.clone() };
        let options = self.quantise_options.unwrap_or(Options { grid: self.grid.qn(), strength: 1.0, starts: true, ends: false, swing: 0.0, lengths: false });
        let anchor = self.project.tempo.qn_at(item.position - item.offset);
        let q = Quantise { item: r, original: item.clone(), anchor, which, options };
        if let Some(edit) = Edit::set_item(&self.project, r.track, r.index, q.quantised()) {
            self.gesture("Quantise notes", edit, Gesture::Begin);
            self.quantise = Some(q);
        }
    }

    fn quantise_apply(&mut self, g: Gesture) {
        let Some(q) = &self.quantise else { return };
        if let Some(edit) = Edit::set_item(&self.project, q.item.track, q.item.index, q.quantised()) {
            self.gesture("Quantise notes", edit, g);
        }
    }

    fn change_quantise(&mut self, f: impl FnOnce(&mut Options)) {
        if let Some(q) = self.quantise.as_mut() {
            f(&mut q.options);
            self.quantise_options = Some(q.options);
            self.quantise_apply(Gesture::Update);
        }
    }

    /// Close the dialog, keeping what it shows or putting the notes back.
    pub fn close_quantise(&mut self, keep: bool) {
        self.quantise_apply(if keep { Gesture::Commit } else { Gesture::Cancel });
        self.quantise = None;
        self.piano.selected.clear();
    }

    /// Enter keeps it and Escape puts the notes back. Returns whether the key was taken.
    pub fn quantise_key(&mut self, e: &KeyEvent) -> bool {
        if self.quantise.is_none() {
            return false;
        }
        match e.key {
            Key::Enter => self.close_quantise(true),
            Key::Escape => self.close_quantise(false),
            _ => return false,
        }
        true
    }
}

pub fn view(q: &Quantise) -> El {
    let o = q.options;
    let grids = row().gap(3.0).children(GRIDS.iter().map(|&(qn, name)| {
        kit::chip(&format!("quantise-grid-{name}"), name, (o.grid - qn).abs() < 1e-9, VIOLET(), format!("Quantise to {name}"), 46.0).on_press(move |s: &mut State| s.change_quantise(|o| o.grid = qn))
    }));
    let strength = row().gap(3.0).children([25, 50, 75, 100].map(|p| {
        kit::chip(&format!("quantise-strength-{p}"), &format!("{p}%"), (o.strength * 100.0 - p as f64).abs() < 0.5, VIOLET(), format!("Move notes {p}% of the way"), 54.0).on_press(move |s: &mut State| s.change_quantise(|o| o.strength = p as f64 / 100.0))
    }));
    let ends = row()
        .gap(3.0)
        .child(kit::chip("quantise-starts", "Starts", o.starts, CYAN(), "Move where notes start", 70.0).on_press(|s: &mut State| s.change_quantise(|o| o.starts = !o.starts)))
        .child(kit::chip("quantise-ends", "Ends", o.ends, CYAN(), "Move where notes end", 70.0).on_press(|s: &mut State| s.change_quantise(|o| o.ends = !o.ends)))
        .child(kit::chip("quantise-lengths", "Lengths", o.lengths, CYAN(), "Make lengths whole grid steps", 76.0).on_press(|s: &mut State| s.change_quantise(|o| o.lengths = !o.lengths)));
    let swing = row().gap(3.0).children([0, 25, 50, 75, 100].map(|p| {
        kit::chip(&format!("quantise-swing-{p}"), &format!("{p}%"), (o.swing * 100.0 - p as f64).abs() < 0.5, AMBER(), format!("Swing every second step {p}% late"), 54.0).on_press(move |s: &mut State| s.change_quantise(|o| o.swing = p as f64 / 100.0))
    }));
    let line = |name: &str, body: El| row().gap(12.0).center_y().child(text(name.to_string()).font(SMALL).color(DIM()).w(70.0)).child(body);
    let card = kit::dialog::<State>("quantise", "Quantise notes", 460.0, 16.0)
        .gap(12.0)
        .child(line("Grid", grids))
        .child(line("Strength", strength))
        .child(line("Swing", swing))
        .child(line("Quantise", ends))
        .child(kit::dialog_actions([
            kit::text_button("quantise-cancel", "Cancel", None).on_press(|s: &mut State| s.close_quantise(false)),
            kit::text_button("quantise-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.close_quantise(true)),
        ]));
    kit::scrim("quantise-scrim", card, |s: &mut State| s.close_quantise(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_previews_and_cancel_puts_the_notes_back() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        s.seek(super::super::piano::target(&s).unwrap().1.position + 0.13);
        s.insert_note();
        let start = |s: &State| super::super::piano::target(s).unwrap().1.notes().unwrap()[0].start;
        let was = start(&s);
        s.quantise_options = Some(Options { grid: 1.0, strength: 1.0, starts: true, ends: false, swing: 0.0, lengths: false });
        s.open_quantise();
        assert!(start(&s) != was, "heard at once");
        s.close_quantise(false);
        assert_eq!(start(&s), was);
        s.open_quantise();
        s.change_quantise(|o| o.strength = 0.5);
        s.close_quantise(true);
        assert!((start(&s) - was / 2.0).abs() < 1e-6);
        s.undo();
        assert_eq!(start(&s), was, "one step");
        s.seek(super::super::piano::target(&s).unwrap().1.position + 0.35);
        s.insert_note();
        s.piano.selected = vec![1];
        s.quantise_options = Some(Options { grid: 0.5, strength: 1.0, starts: true, ends: false, swing: 1.0, lengths: false });
        s.open_quantise();
        s.close_quantise(true);
        let notes = super::super::piano::target(&s).unwrap().1.notes().unwrap().to_vec();
        assert!(notes.iter().any(|n| (n.start - 0.75).abs() < 1e-9), "the second step swings late: {notes:?}");
    }
}
