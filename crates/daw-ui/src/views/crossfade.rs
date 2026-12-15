//! Crossfades, as REAPER's: where an item's fade out crosses the fade in of the next item on
//! its lane. Fade edits made there change both fades, and the crossfade editor (a double click
//! on a fade or the fade intersection, or Edit > Crossfade editor) sets the shape, length and
//! curve of each, linked or apart. Every change is an item edit as it happens.

use crate::app::State;
use crate::kit::{self, Gesture};
use crate::media::ItemRef;
use crate::theme::*;
use crate::views::item_props::{number, param};
use daw_core::fx::Unit;
use daw_core::{Edit, FadeShape, Item, ItemId};
use rune_ui::{El, PopupMenu, Shape, canvas, col, row, text};

/// Two items whose fades cross: `left`'s fade out over `right`'s fade in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xfade {
    pub left: ItemRef,
    pub right: ItemRef,
}

/// The open crossfade editor: the items either side, one of which can be missing for a fade
/// that crosses nothing, and whether an edit to one fade is made to the other too.
pub struct XfadeEditor {
    pub left: Option<ItemId>,
    pub right: Option<ItemId>,
    pub link: bool,
    /// The undo history's depth when it opened, so OK keeps its changes as one step and
    /// Cancel takes them back.
    pub depth: usize,
}

/// The fade length "Reset to default crossfade" gives items that don't overlap.
const DEFAULT_FADE: f64 = 0.01;

impl State {
    /// The item crossing item `r`'s fade out (or its fade in).
    pub fn crossfade_partner(&self, r: ItemRef, out: bool) -> Option<ItemRef> {
        let k = self.project.track(r.track)?.crossfade_partner(r.index, out)?;
        Some(ItemRef { track: r.track, index: k })
    }

    /// The crossfade item `r`'s fade out (or its fade in) is part of.
    pub fn crossfade_of(&self, r: ItemRef, out: bool) -> Option<Xfade> {
        let p = self.crossfade_partner(r, out)?;
        Some(if out { Xfade { left: r, right: p } } else { Xfade { left: p, right: r } })
    }

    /// Item `r`'s fade out (or fade in) and, on a crossfade, the fade of the other item it
    /// crosses, each with whether it's a fade out.
    fn fade_sides(&self, r: ItemRef, out: bool) -> Vec<(ItemRef, bool)> {
        std::iter::once((r, out)).chain(self.crossfade_partner(r, out).map(|p| (p, !out))).collect()
    }

    /// Change each fade of [`State::fade_sides`] with `f`, as one undo step.
    fn change_fades(&mut self, label: &str, r: ItemRef, out: bool, f: impl Fn(&mut Item, bool)) {
        let list: Vec<(ItemRef, Item)> = self
            .fade_sides(r, out)
            .into_iter()
            .filter_map(|(r, out)| {
                let mut item = self.item(r)?.clone();
                f(&mut item, out);
                Some((r, item))
            })
            .collect();
        self.set_items(label, list);
    }

    /// Give a fade, or both fades of its crossfade, `shape`.
    pub fn set_fades_shape(&mut self, r: ItemRef, out: bool, shape: FadeShape) {
        self.change_fades("Fade shape", r, out, |i, out| if out { i.fade_out_shape = shape } else { i.fade_in_shape = shape });
    }

    /// The next shape (or the one before, `back`) for a fade, or both fades of its crossfade.
    pub fn step_fades_shape(&mut self, r: ItemRef, out: bool, back: bool) {
        let Some(i) = self.item(r) else { return };
        let now = if out { i.fade_out_shape } else { i.fade_in_shape };
        let k = FadeShape::ALL.iter().position(|&f| f == now).unwrap_or(0);
        let n = FadeShape::ALL.len();
        self.set_fades_shape(r, out, FadeShape::ALL[if back { (k + n - 1) % n } else { (k + 1) % n }]);
    }

    /// Take a fade away, or both fades of its crossfade.
    pub fn delete_fades(&mut self, r: ItemRef, out: bool) {
        self.change_fades("Remove fade", r, out, |i, out| if out { i.fade_out = 0.0 } else { i.fade_in = 0.0 });
    }

    /// A fade `secs` long, or on a crossfade both fades, the items overlapping that far around
    /// where they crossed.
    pub fn set_fade_length(&mut self, r: ItemRef, out: bool, secs: f64) {
        let Some(x) = self.crossfade_of(r, out) else {
            return self.change_item("Fade length", r, |i| fit_fade(i, out, secs));
        };
        let (Some(l), Some(rt)) = (self.item(x.left), self.item(x.right)) else { return };
        let c = (l.end() + rt.position) / 2.0;
        let half = (secs / 2.0).min(c - l.position - 0.001).min(rt.end() - c - 0.001).max(0.0);
        let mut nl = super::arrange::edge_moved(self, crate::mouse::Act::TrimFree, false, l, c + half);
        let mut nr = super::arrange::edge_moved(self, crate::mouse::Act::TrimFree, true, rt, c - half);
        let len = (nl.end() - nr.position).max(0.0);
        fit_fade(&mut nl, true, len);
        fit_fade(&mut nr, false, len);
        self.set_items("Crossfade length", vec![(x.left, nl), (x.right, nr)]);
    }

    /// REAPER's default crossfade: both fades equal power, unbent, as long as the items
    /// overlap (or a short fade where they don't).
    pub fn reset_crossfade(&mut self, r: ItemRef, out: bool) {
        let overlap = self.crossfade_of(r, out).and_then(|x| Some(self.item(x.left)?.end() - self.item(x.right)?.position)).unwrap_or(DEFAULT_FADE);
        self.change_fades("Reset crossfade", r, out, |i, out| {
            if out {
                (i.fade_out_shape, i.fade_out_curve) = (FadeShape::default(), 0.0);
            } else {
                (i.fade_in_shape, i.fade_in_curve) = (FadeShape::default(), 0.0);
            }
            fit_fade(i, out, overlap);
        });
    }

    /// Open the crossfade editor on item `r`'s fade out (or fade in) and what it crosses.
    pub fn open_crossfade_editor(&mut self, r: ItemRef, out: bool) {
        let Some(id) = self.item(r).map(|i| i.id) else { return };
        let other = self.crossfade_partner(r, out).and_then(|p| self.item(p)).map(|i| i.id);
        let (left, right) = if out { (Some(id), other) } else { (other, Some(id)) };
        self.item = Some(r);
        self.selected = Some(r.track);
        self.xfade_editor = Some(XfadeEditor { left, right, link: true, depth: self.history.depth() });
    }

    /// Edit > Crossfade editor: the selected item's crossfade, after it if it has one, or its
    /// fade out.
    pub fn open_crossfade_editor_selected(&mut self) {
        let Some(r) = self.item.filter(|&r| self.item(r).is_some()) else {
            self.notice = Some("Select an item to edit its crossfade".into());
            return;
        };
        let out = self.crossfade_partner(r, true).is_some() || self.crossfade_partner(r, false).is_none();
        self.open_crossfade_editor(r, out);
    }

    pub fn crossfade_editor_ok(&mut self) {
        if let Some(e) = self.xfade_editor.take() {
            self.history.squash(e.depth, "Crossfade editor");
        }
    }

    pub fn crossfade_editor_cancel(&mut self) {
        let Some(e) = self.xfade_editor.take() else { return };
        if self.history.depth() > e.depth {
            self.history.squash(e.depth, "Crossfade editor");
            self.undo();
            self.notice = None;
        }
    }

    /// The items the crossfade editor shows, left and right, where they are now.
    pub fn crossfade_editor_items(&self) -> Option<(Option<ItemRef>, Option<ItemRef>)> {
        let e = self.xfade_editor.as_ref()?;
        let find = |id: Option<ItemId>| id.and_then(|id| self.project.find_item(id)).map(|(track, index)| ItemRef { track, index });
        Some((find(e.left), find(e.right)))
    }

    /// Change the editor's fade out (`out`, the left item's) or fade in with `f`, and with
    /// the editor's link on, the other fade the same way, as part of gesture `g`.
    pub fn crossfade_editor_change(&mut self, label: &str, g: Gesture, out: bool, f: impl Fn(&mut Item, bool)) {
        let Some((left, right)) = self.crossfade_editor_items() else { return };
        let link = self.xfade_editor.as_ref().is_some_and(|e| e.link);
        let sides = [(left, true), (right, false)];
        let edits: Vec<Edit> = sides
            .into_iter()
            .filter(|&(_, side)| side == out || link)
            .filter_map(|(r, side)| {
                let r = r?;
                let mut item = self.item(r)?.clone();
                f(&mut item, side);
                (g != Gesture::Step || self.item(r) != Some(&item)).then(|| Edit::set_item(&self.project, r.track, r.index, item)).flatten()
            })
            .collect();
        if !edits.is_empty() || g != Gesture::Step {
            self.gesture(label, Edit::Batch(edits), g);
        }
    }
}

/// Item `i`'s fade out (or fade in) `secs` long, within the item and its other fade.
fn fit_fade(i: &mut Item, out: bool, secs: f64) {
    if out {
        i.fade_out = secs.clamp(0.0, (i.length - i.fade_in).max(0.0));
    } else {
        i.fade_in = secs.clamp(0.0, (i.length - i.fade_out).max(0.0));
    }
}

const PICTURE_W: f32 = 520.0;
const PICTURE_H: f32 = 150.0;

/// Both fades over the time they span, as the crossfade editor draws them: the left item's
/// level falling and the right item's rising, each with its shape and curve.
fn picture(left: Option<&Item>, right: Option<&Item>, fades: [f64; 2]) -> El {
    let [fo, fi] = fades;
    let starts = [left.map(|l| l.end() - fo), right.map(|r| r.position)];
    let ends = [left.map(|l| l.end()), right.map(|r| r.position + fi)];
    let a = starts.iter().flatten().copied().fold(f64::MAX, f64::min);
    let b = ends.iter().flatten().copied().fold(f64::MIN, f64::max);
    let span = (b - a).max(0.01);
    let (a, b) = (a - span * 0.15, b + span * 0.15);
    let x = |t: f64| ((t - a) / (b - a)) as f32 * PICTURE_W;
    let y = |g: f32| 8.0 + (1.0 - g) * (PICTURE_H - 16.0);
    let mut sh = Shape::new();
    for k in 1..4 {
        let gy = PICTURE_H * k as f32 / 4.0;
        sh = sh.line([0.0, gy], [PICTURE_W, gy], 1.0, rune_ui::LineCap::Butt, fg(0.06));
    }
    let steps = 64;
    if let Some(l) = left {
        let f = l.fade_shapes()[1];
        let start = l.end() - fo;
        let mut line = vec![[0.0, y(1.0)]];
        line.extend((0..=steps).map(|n| {
            let t = start + fo * n as f64 / steps as f64;
            [x(t), y(if fo > 0.0 { f.gain(((l.end() - t) / fo) as f32) } else { 1.0 })]
        }));
        line.push([x(l.end()), y(0.0)]);
        sh = sh.stroke(line, 2.0, CYAN());
    }
    if let Some(r) = right {
        let f = r.fade_shapes()[0];
        let mut line = vec![[x(r.position), y(0.0)]];
        line.extend((0..=steps).map(|n| {
            let t = r.position + fi * n as f64 / steps as f64;
            [x(t), y(if fi > 0.0 { f.gain(((t - r.position) / fi) as f32) } else { 1.0 })]
        }));
        line.push([PICTURE_W, y(1.0)]);
        sh = sh.stroke(line, 2.0, VIOLET());
    }
    canvas(sh.view_box(PICTURE_W, PICTURE_H)).key("xfade-picture").size(PICTURE_W, PICTURE_H).radius(8.0).fill(WELL())
}

fn shape_picker(key: &str, shape: FadeShape, out: bool) -> El {
    kit::picker(key, shape.label(), 120.0, move |_: &State| PopupMenu::picker(FadeShape::ALL.map(|f| (f.id().to_string(), f.label().to_string())), shape.id()), move |s: &mut State, id| {
        if let Some(f) = FadeShape::ALL.into_iter().find(|f| f.id() == id) {
            s.crossfade_editor_change("Fade shape", Gesture::Step, out, |i, side| if side { i.fade_out_shape = f } else { i.fade_in_shape = f });
        }
    })
}

/// One fade's row: its length, shape and curve.
fn fade_row(item: &Item, out: bool) -> El {
    let (len, shape, curve) = if out { (item.fade_out, item.fade_out_shape, item.fade_out_curve) } else { (item.fade_in, item.fade_in_shape, item.fade_in_curve) };
    let side = if out { "out" } else { "in" };
    let length = number(&format!("xfade-{side}-length"), "Length", len * 1000.0, param("Length", 0.0, 1e7, Unit::Ms), (1.0, 10.0), move |s, v, g| {
        let secs = v.max(0.0) / 1000.0;
        s.crossfade_editor_change("Fade length", g, out, |i, side| fit_fade(i, side, secs));
    });
    let bend = number(&format!("xfade-{side}-curve"), "Curve", curve as f64 * 100.0, param("Curve", -100.0, 100.0, Unit::Percent), (0.5, 0.0), move |s, v, g| {
        let c = (v as f32 / 100.0).clamp(-1.0, 1.0);
        s.crossfade_editor_change("Fade curve", g, out, |i, side| if side { i.fade_out_curve = c } else { i.fade_in_curve = c });
    });
    let name = item.take().map_or("", |t| t.name.as_str()).to_string();
    col()
        .gap(6.0)
        .child(row().gap(8.0).center_y().child(text(if out { "Fade out" } else { "Fade in" }).font(BODY).color(accent_text(if out { CYAN() } else { VIOLET() }))).child(text(name).font(SMALL).color(DIM()).truncate().max_w(300.0)))
        .child(row().gap(8.0).center_y().child(length).child(shape_picker(&format!("xfade-{side}-shape"), shape, out)).child(bend))
}

pub fn view(s: &State, e: &XfadeEditor) -> El {
    let close = |s: &mut State| s.crossfade_editor_cancel();
    let Some((lr, rr)) = s.crossfade_editor_items() else { return kit::clear_scrim("xfade-editor-scrim", rune_ui::el(), close) };
    let (left, right) = (lr.and_then(|r| s.item(r)), rr.and_then(|r| s.item(r)));
    if left.is_none() && right.is_none() {
        return kit::clear_scrim("xfade-editor-scrim", rune_ui::el(), close);
    }
    let heard = |r: Option<ItemRef>, out: bool| {
        r.and_then(|r| {
            let t = s.project.track(r.track)?;
            let f = t.fades_with(s.project.auto_crossfade).get(r.index).copied()?;
            Some(if out { f.1 } else { f.0 })
        })
        .unwrap_or(0.0)
    };
    let fades = [heard(lr, true), heard(rr, false)];
    let link = e.link;
    let reset = kit::text_button("xfade-reset", "Reset to default crossfade", None).on_press(move |s: &mut State| {
        if let Some((l, r)) = s.crossfade_editor_items() {
            match (l, r) {
                (Some(l), _) => s.reset_crossfade(l, true),
                (None, Some(r)) => s.reset_crossfade(r, false),
                _ => {}
            }
        }
    });
    let card = kit::dialog::<State>("xfade-editor", "Crossfade editor", 560.0, 18.0)
        .gap(14.0)
        .child(text("Crossfade editor").font(TITLE).color(TEXT()))
        .child(picture(left, right, fades))
        .children(left.map(|l| fade_row(l, true)))
        .children(right.map(|r| fade_row(r, false)))
        .child(kit::field::tick("xfade-link", link, false, "Link fade-in/fade-out edits", left.is_some() && right.is_some(), |s: &mut State| {
            if let Some(e) = s.xfade_editor.as_mut() {
                e.link = !e.link;
            }
        }))
        .child(kit::dialog_footer([reset], [kit::cancel("xfade-cancel", close), kit::text_button("xfade-ok", "OK", Some(CYAN())).on_press(|s: &mut State| s.crossfade_editor_ok())]));
    kit::clear_scrim("xfade-editor-scrim", card, close).center()
}

#[cfg(test)]
mod tests {
    use crate::app::State;
    use crate::media::ItemRef;
    use daw_core::{Edit, FadeShape, Item};

    fn pair() -> (State, ItemRef, ItemRef) {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.edit("Items", Edit::SetItems { track: id, items: vec![Item::audio("a.wav", 0.0, 4.0), Item::audio("b.wav", 3.0, 4.0)] });
        (s, ItemRef { track: id, index: 0 }, ItemRef { track: id, index: 1 })
    }

    #[test]
    fn fade_edits_on_a_crossfade_change_both_fades() {
        let (mut s, a, b) = pair();
        assert_eq!(s.crossfade_of(b, false).map(|x| (x.left, x.right)), Some((a, b)));
        s.set_fades_shape(b, false, FadeShape::SCurve);
        assert_eq!((s.item(a).unwrap().fade_out_shape, s.item(b).unwrap().fade_in_shape), (FadeShape::SCurve, FadeShape::SCurve));
        assert_eq!(s.history.undo_label(), Some("Fade shape"));
        s.set_fade_length(a, true, 2.0);
        let (l, r) = (s.item(a).unwrap().clone(), s.item(b).unwrap().clone());
        assert!((l.end() - 4.5).abs() < 1e-9 && (r.position - 2.5).abs() < 1e-9, "a two second crossfade around where they crossed: {} {}", l.end(), r.position);
        assert!((l.fade_out - 2.0).abs() < 1e-9 && (r.fade_in - 2.0).abs() < 1e-9);
        s.reset_crossfade(a, true);
        assert_eq!((s.item(b).unwrap().fade_in_shape, s.item(b).unwrap().fade_in), (FadeShape::EqualPower, 2.0));
        s.delete_fades(b, false);
        assert_eq!((s.item(a).unwrap().fade_out, s.item(b).unwrap().fade_in), (0.0, 0.0));
    }

    #[test]
    fn the_crossfade_editor_links_both_fades_and_ok_is_one_step() {
        let (mut s, a, b) = pair();
        s.item = Some(a);
        let depth = s.history.depth();
        let c = crate::views::menus::Cmd::parse("crossfade-editor").expect("a menu command");
        crate::views::menus::run(&mut s, c);
        assert!(s.xfade_editor.is_some());
        s.crossfade_editor_change("Fade curve", crate::kit::Gesture::Step, true, |i, out| if out { i.fade_out_curve = 0.5 } else { i.fade_in_curve = 0.5 });
        assert_eq!((s.item(a).unwrap().fade_out_curve, s.item(b).unwrap().fade_in_curve), (0.5, 0.5), "linked, both bend");
        s.xfade_editor.as_mut().unwrap().link = false;
        s.crossfade_editor_change("Fade shape", crate::kit::Gesture::Step, false, |i, out| if out { i.fade_out_shape = FadeShape::Fast } else { i.fade_in_shape = FadeShape::Fast });
        assert_eq!((s.item(a).unwrap().fade_out_shape, s.item(b).unwrap().fade_in_shape), (FadeShape::EqualPower, FadeShape::Fast), "unlinked, only the fade in");
        assert!(s.dialog_enter(), "Enter presses OK");
        assert_eq!(s.history.depth(), depth + 1, "one undo step");
        s.undo();
        assert_eq!(s.item(b).unwrap().fade_in_curve, 0.0);
    }
}
