//! REAPER's quantise, humanise and transpose dialogs for notes, heard in place while open:
//! Enter or OK keeps the change as one step, Escape or Cancel puts the notes back.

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

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Humanise {
    /// How far notes may move, as a share of half a grid step.
    pub timing: f64,
    /// How far velocities may move, as a share of half their range.
    pub velocity: f64,
    pub seed: u32,
}

impl Default for Humanise {
    fn default() -> Self {
        Humanise { timing: 0.1, velocity: 0.1, seed: 1 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Quantise(Options),
    Humanise(Humanise),
    /// Semitones.
    Transpose(i32),
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Tool::Quantise(_) => "Quantise notes",
            Tool::Humanise(_) => "Humanise notes",
            Tool::Transpose(_) => "Transpose notes",
        }
    }
}

pub struct NoteTool {
    item: ItemRef,
    original: Item,
    anchor: f64,
    grid: f64,
    /// The notes it changes, as they were picked when it opened.
    which: Vec<usize>,
    pub tool: Tool,
}

const GRIDS: [(f64, &str); 7] = [(4.0, "1"), (2.0, "1/2"), (1.0, "1/4"), (0.5, "1/8"), (1.0 / 3.0, "1/8T"), (0.25, "1/16"), (0.125, "1/32")];

/// A number from -1 to 1 for `seed` and `k`, the same each time.
fn jitter(seed: u32, k: u32) -> f64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B) ^ 0x2545_F491;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x as f64 / u32::MAX as f64 * 2.0 - 1.0
}

impl NoteTool {
    fn result(&self) -> Item {
        let mut item = self.original.clone();
        let anchor = self.anchor;
        let Some((notes, expr)) = item.expression_mut() else { return self.original.clone() };
        match self.tool {
            Tool::Quantise(o) => {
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
            }
            Tool::Humanise(h) => {
                for &i in &self.which {
                    let Some(n) = notes.get_mut(i) else { continue };
                    let k = i as u32 * 2;
                    n.start = (n.start + jitter(h.seed, k) * h.timing * self.grid / 2.0).max(0.0);
                    n.velocity = (n.velocity as f64 + jitter(h.seed, k + 1) * h.velocity * 63.0).round().clamp(1.0, 127.0) as u8;
                }
            }
            Tool::Transpose(by) => {
                if !daw_midi::transpose(notes, &self.which, by, None) {
                    return self.original.clone();
                }
            }
        }
        daw_midi::sort(notes);
        daw_core::expression::tidy(notes, expr);
        item
    }
}

impl State {
    fn open_note_tool(&mut self, tool: Tool) {
        let Some((r, item)) = super::piano::target(self) else { return };
        let count = item.notes().map_or(0, <[_]>::len);
        let which = if self.piano.selected.is_empty() { (0..count).collect() } else { self.piano.selected.clone() };
        let anchor = self.project.tempo.qn_at(item.position - item.offset);
        let t = NoteTool { item: r, original: item.clone(), anchor, grid: self.grid.qn(), which, tool };
        let edit = Edit::set_item(&self.project, r.track, r.index, t.result());
        match edit {
            Some(edit) => self.gesture(tool.label(), edit, Gesture::Begin),
            None => self.gesture(tool.label(), Edit::Batch(Vec::new()), Gesture::Begin),
        }
        self.note_tool = Some(t);
    }

    pub fn open_quantise(&mut self) {
        let o = self.quantise_options.unwrap_or(Options { grid: self.grid.qn(), strength: 1.0, starts: true, ends: false, swing: 0.0, lengths: false });
        self.open_note_tool(Tool::Quantise(o));
    }

    pub fn open_humanise(&mut self) {
        self.open_note_tool(Tool::Humanise(self.humanise_options.unwrap_or_default()));
    }

    pub fn open_transpose(&mut self) {
        self.open_note_tool(Tool::Transpose(0));
    }

    fn note_tool_apply(&mut self, g: Gesture) {
        let Some(t) = &self.note_tool else { return };
        let label = t.tool.label();
        let edit = Edit::set_item(&self.project, t.item.track, t.item.index, t.result()).unwrap_or(Edit::Batch(Vec::new()));
        self.gesture(label, edit, g);
    }

    fn change_tool(&mut self, f: impl FnOnce(&mut Tool)) {
        let Some(t) = self.note_tool.as_mut() else { return };
        f(&mut t.tool);
        match t.tool {
            Tool::Quantise(o) => self.quantise_options = Some(o),
            Tool::Humanise(h) => self.humanise_options = Some(h),
            Tool::Transpose(_) => {}
        }
        self.note_tool_apply(Gesture::Update);
    }

    fn change_quantise(&mut self, f: impl FnOnce(&mut Options)) {
        self.change_tool(|t| {
            if let Tool::Quantise(o) = t {
                f(o);
            }
        });
    }

    fn change_humanise(&mut self, f: impl FnOnce(&mut Humanise)) {
        self.change_tool(|t| {
            if let Tool::Humanise(h) = t {
                f(h);
            }
        });
    }

    /// Close the dialog, keeping what it shows or putting the notes back.
    pub fn close_note_tool(&mut self, keep: bool) {
        self.note_tool_apply(if keep { Gesture::Commit } else { Gesture::Cancel });
        self.note_tool = None;
    }

    /// Enter keeps it and Escape puts the notes back. Returns whether the key was taken.
    pub fn note_tool_key(&mut self, e: &KeyEvent) -> bool {
        if self.note_tool.is_none() {
            return false;
        }
        match e.key {
            Key::Enter => self.close_note_tool(true),
            Key::Escape => self.close_note_tool(false),
            _ => return false,
        }
        true
    }
}

fn line(name: &str, body: El) -> El {
    row().gap(12.0).center_y().child(text(name.to_string()).font(SMALL).color(DIM()).w(70.0)).child(body)
}

fn percents(key: &str, at: f64, steps: &[u32], color: rune_ui::Color, help: &str, set: fn(&mut State, f64)) -> El {
    row().gap(3.0).children(steps.iter().map(|&p| {
        kit::chip(&format!("{key}-{p}"), &format!("{p}%"), (at * 100.0 - p as f64).abs() < 0.5, color, format!("{help} {p}%"), 54.0).on_press(move |s: &mut State| set(s, p as f64 / 100.0))
    }))
}

pub fn view(t: &NoteTool) -> El {
    let body = match t.tool {
        Tool::Quantise(o) => {
            let grids = row().gap(3.0).children(GRIDS.iter().map(|&(qn, name)| {
                kit::chip(&format!("quantise-grid-{name}"), name, (o.grid - qn).abs() < 1e-9, VIOLET(), format!("Quantise to {name}"), 46.0).on_press(move |s: &mut State| s.change_quantise(|o| o.grid = qn))
            }));
            let ends = row()
                .gap(3.0)
                .child(kit::chip("quantise-starts", "Starts", o.starts, CYAN(), "Move where notes start", 70.0).on_press(|s: &mut State| s.change_quantise(|o| o.starts = !o.starts)))
                .child(kit::chip("quantise-ends", "Ends", o.ends, CYAN(), "Move where notes end", 70.0).on_press(|s: &mut State| s.change_quantise(|o| o.ends = !o.ends)))
                .child(kit::chip("quantise-lengths", "Lengths", o.lengths, CYAN(), "Make lengths whole grid steps", 76.0).on_press(|s: &mut State| s.change_quantise(|o| o.lengths = !o.lengths)));
            vec![
                line("Grid", grids),
                line("Strength", percents("quantise-strength", o.strength, &[25, 50, 75, 100], VIOLET(), "Move notes", |s, v| s.change_quantise(|o| o.strength = v))),
                line("Swing", percents("quantise-swing", o.swing, &[0, 25, 50, 75, 100], AMBER(), "Swing every second step late by", |s, v| s.change_quantise(|o| o.swing = v))),
                line("Quantise", ends),
            ]
        }
        Tool::Humanise(h) => vec![
            line("Timing", percents("humanise-timing", h.timing, &[0, 5, 10, 25, 50], VIOLET(), "Move notes up to", |s, v| s.change_humanise(|h| h.timing = v))),
            line("Velocity", percents("humanise-velocity", h.velocity, &[0, 5, 10, 25, 50], VIOLET(), "Change velocities up to", |s, v| s.change_humanise(|h| h.velocity = v))),
            line("", kit::text_button("humanise-again", "Again", None).help("Another random take on the same amounts").on_press(|s: &mut State| s.change_humanise(|h| h.seed = h.seed.wrapping_add(1)))),
        ],
        Tool::Transpose(by) => {
            let step = |key: &str, label: &str, d: i32| kit::text_button(key, label, None).on_press(move |s: &mut State| s.change_tool(|t| {
                if let Tool::Transpose(n) = t {
                    *n = (*n + d).clamp(-127, 127);
                }
            }));
            let amount = text(format!("{by:+} semitones")).font(BODY).color(TEXT()).w(120.0);
            vec![line("By", row().gap(4.0).center_y().child(step("transpose-octave-down", "−12", -12)).child(step("transpose-down", "−1", -1)).child(amount).child(step("transpose-up", "+1", 1)).child(step("transpose-octave-up", "+12", 12)))]
        }
    };
    let card = kit::dialog::<State>("note-tool", t.tool.label(), 480.0, 16.0)
        .gap(12.0)
        .children(body)
        .child(kit::dialog_actions([
            kit::text_button("note-tool-cancel", "Cancel", None).on_press(|s: &mut State| s.close_note_tool(false)),
            kit::text_button("note-tool-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.close_note_tool(true)),
        ]));
    kit::scrim("note-tool-scrim", card, |s: &mut State| s.close_note_tool(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::piano::target;

    fn notes(s: &State) -> Vec<daw_core::project::Note> {
        target(s).unwrap().1.notes().unwrap().to_vec()
    }

    #[test]
    fn quantise_previews_and_cancel_puts_the_notes_back() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        s.seek(target(&s).unwrap().1.position + 0.13);
        s.insert_note();
        let start = |s: &State| notes(s)[0].start;
        let was = start(&s);
        s.quantise_options = Some(Options { grid: 1.0, strength: 1.0, starts: true, ends: false, swing: 0.0, lengths: false });
        s.open_quantise();
        assert!(start(&s) != was, "heard at once");
        s.close_note_tool(false);
        assert_eq!(start(&s), was);
        s.open_quantise();
        s.change_quantise(|o| o.strength = 0.5);
        s.close_note_tool(true);
        assert!((start(&s) - was / 2.0).abs() < 1e-6);
        s.undo();
        assert_eq!(start(&s), was, "one step");
        s.seek(target(&s).unwrap().1.position + 0.35);
        s.insert_note();
        s.piano.selected = vec![1];
        s.quantise_options = Some(Options { grid: 0.5, strength: 1.0, starts: true, ends: false, swing: 1.0, lengths: false });
        s.open_quantise();
        s.close_note_tool(true);
        assert!(notes(&s).iter().any(|n| (n.start - 0.75).abs() < 1e-9), "the second step swings late");
    }

    #[test]
    fn humanise_and_transpose_change_the_notes_as_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        s.seek(target(&s).unwrap().1.position);
        for _ in 0..8 {
            s.insert_note();
        }
        let was = notes(&s);
        s.piano.selected.clear();
        s.humanise_options = Some(Humanise { timing: 0.5, velocity: 0.5, seed: 7 });
        s.open_humanise();
        s.close_note_tool(true);
        let after = notes(&s);
        assert!(after.iter().zip(&was).any(|(a, b)| a.velocity != b.velocity) && after.iter().zip(&was).any(|(a, b)| a.start != b.start));
        s.undo();
        assert_eq!(notes(&s), was);
        s.piano.selected.clear();
        s.open_transpose();
        s.change_tool(|t| *t = Tool::Transpose(12));
        s.close_note_tool(true);
        assert!(notes(&s).iter().zip(&was).all(|(a, b)| a.pitch == b.pitch + 12));
    }
}
