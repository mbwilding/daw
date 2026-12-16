mod overview;

use super::menus;
use crate::app::State;
use super::devices::{DeviceDrag, Target};
use crate::grid::Grid;
use daw_core::settings::Clicked;
use daw_core::tempo::{Line, Step};
use crate::media::{DragMode, ItemDrag, ItemRef, MediaDrag};
use crate::razor::RazorDrag;
use crate::mouse::{self, Act};
use crate::kit::{self, Gesture, chip, ghost_button, icon};
use crate::theme::*;
use daw_core::{Edit, Item, Project, Track, TrackId, mix};
use daw_core::project::CompArea;
use daw_media::Status;
use std::collections::HashMap;
use std::rc::Rc;
use rune_ui::{Color, Cursor, Drag, Spring, WheelEvent, MagnifyEvent, El, LineCap, Path, PayloadHover, PayloadHoverPhase, Phase, PointerEvent, PopupItem, PopupMenu, Shape, Tx, canvas, col, el, row, text};

pub const PANEL_W: f32 = 272.0;
const HEADER_H: f32 = 87.0;
/// Ruler lanes show regions, markers, then tempo and time signature markers
/// above the timeline, each this tall.
pub(super) const RULER_LANE: f32 = 16.0;
/// One of the 48 ruler lanes is reserved for regions.
pub(super) const MARKER_LANES: u16 = 47;
const MARKER_Y: f32 = RULER_LANE;
const TEMPO_Y: f32 = 2.0 * RULER_LANE;
const TIMELINE_Y: f32 = 3.0 * RULER_LANE;
pub const ROW_H: f32 = 76.0;
const ACROSS_H: f32 = 14.0;
const SCROLL_REVEAL: f32 = 20.;
/// How tall a track header's volume fader is.
pub(super) const FADER_ROW_H: f32 = 12.0;
pub(super) const READOUT_W: f32 = 36.0;
/// The least of the arrange view the dock leaves: its header and a track.
pub const LEAST_H: f32 = HEADER_H + ROW_H;
/// The arrange's narrowest when the browser is dragged wide: its track panel and some lanes.
pub const LEAST_W: f32 = PANEL_W + 160.0;

impl State {
    fn header_limit(&self) -> f32 {
        (self.lives.arrange_width.get() - 160.).clamp(PANEL_W, 960.)
    }

    pub(crate) fn track_panel_width(&self) -> f32 {
        self.settings.sizes.track_headers.unwrap_or(PANEL_W).clamp(PANEL_W, self.header_limit())
    }

    pub(super) fn set_track_panel_width(&mut self, width: Option<f32>) {
        self.settings.sizes.track_headers = width.map(|w| w.clamp(PANEL_W, 960.));
        self.lives.timeline.invalidate();
        self.save_settings();
    }
}

fn header_divider(s: &State) -> El {
    el().key("track-header-divider").absolute(s.track_panel_width() - 4., 0.).w(4.).h_full()
        .cursor(Cursor::ResizeEw).role("separator").label("Resize track headers")
        .help("Drag to resize track headers. Double-click to reset.")
        .hover_fill(CYAN().alpha(0.35))
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    d.data = s.track_panel_width();
                    s.resize_from = Some(d.data);
                    d.set_data_xy([s.settings.sizes.track_headers.unwrap_or(0.), 0.]);
                }
                Phase::Move => {
                    s.settings.sizes.track_headers = Some((d.data + d.dx).round().clamp(PANEL_W, s.header_limit()));
                    s.lives.timeline.invalidate();
                }
                Phase::Up => {
                    s.resize_from = None;
                    if d.cancelled() {
                        let old = d.data_xy()[0];
                        s.settings.sizes.track_headers = (old > 0.).then_some(old);
                        s.lives.timeline.invalidate();
                    } else if kit::double(d.clicks) && d.dx.abs() < 3. {
                        s.set_track_panel_width(None);
                    } else if d.dx != 0. {
                        s.set_track_panel_width(Some((d.data + d.dx).round().min(s.header_limit())));
                    }
                }
            }
        })
}
/// Each take's lane under a track that shows its takes.
const TAKE_H: f32 = 30.0;
/// The least a fixed item lane is tall.
const FIXED_H: f32 = 40.0;
const TEMPO_H: f32 = 64.0;

/// How a track's row is laid out, worked out once per row of the view.
#[derive(Clone, Copy)]
struct RowLayout {
    /// How tall its items draw their waveforms.
    wave_h: f32,
    /// How many take lanes it shows: none unless it shows take lanes and has takes to comp.
    takes: usize,
    /// Each take lane's height: the waveform area shared evenly between them, never under `TAKE_H`.
    lane_h: f32,
    /// Its height in the arrange view, taller when its take lanes or an inline editor need
    /// more room than its waveforms have.
    row_h: f32,
    /// Its whole height: its items, then any automation lanes.
    track_h: f32,
    /// How many fixed item lanes it has, or none.
    fixed: usize,
    /// Each fixed lane's height.
    fixed_h: f32,
}

impl RowLayout {
    fn of(s: &State, t: &Track) -> Self {
        if let Some(f) = &t.fixed_lanes {
            let fixed = f.lanes.len().max(1);
            let fixed_h = if f.big { (base_h(t) - 10.0).max(FIXED_H) } else { ((base_h(t) - 10.0) / fixed as f32).max(FIXED_H) };
            let row_h = base_h(t).max(fixed as f32 * fixed_h + 10.0);
            return Self { wave_h: fixed_h - 4.0 - 18.0, takes: 0, lane_h: 0.0, row_h, track_h: spacer_h(t) + row_h + super::automation::height(t), fixed, fixed_h };
        }
        let wave_h = base_h(t) - 10.0 - 18.0;
        let most = t.items.iter().map(|i| i.takes.len()).max().unwrap_or(0);
        let takes = if t.lanes && most > 1 { most } else { 0 };
        let lane_h = if takes == 0 { 0.0 } else { (wave_h / takes as f32).max(TAKE_H) };
        let lanes_extra = (takes as f32 * lane_h - wave_h).max(0.0);
        let open = s.piano.inline.is_some_and(|id| t.items.iter().any(|i| i.id == id && i.notes().is_some()));
        let inline_extra = if open { (super::piano::INLINE_BODY_H - wave_h).max(0.0) } else { 0.0 };
        let row_h = base_h(t) + lanes_extra.max(inline_extra);
        Self { wave_h, takes, lane_h, row_h, track_h: spacer_h(t) + row_h + super::automation::height(t), fixed: 0, fixed_h: 0.0 }
    }
}

/// How tall the gap above a track is, when it has a spacer.
fn spacer_h(t: &Track) -> f32 {
    t.spacer.unwrap_or(0.0)
}

/// The track's own row height, without take lanes or an open piano roll.
fn base_h(t: &Track) -> f32 {
    t.height.unwrap_or(ROW_H)
}

/// Every row's whole height, for finding the row under a drag.
fn heights(s: &State, rows: &[TrackId]) -> Vec<f32> {
    rows.iter().map(|&id| s.project.track(id).map_or(ROW_H, |t| RowLayout::of(s, t).track_h)).collect()
}

/// The floating panel follows the pointer in pixels. Count the midpoint of
/// each remaining row it passes, skipping the folder subtree moving with it.
pub(super) fn drag_place(s: &State, r: &daw_core::Routing, rows: &[TrackId], id: TrackId, dy: f32) -> (f32, f32) {
    let height = |id| r.track(id).map_or(ROW_H, |t| RowLayout::of(s, t).track_h);
    let start: f32 = rows.iter().copied().take_while(|&t| t != id).map(height).sum();
    let mut y = (start + dy).max(0.0);
    let mut place = 0.0;
    for &other in rows.iter().filter(|t| !super::carried(r, id)(t)) {
        let h = height(other).max(1.0);
        if y < h {
            place += y / h;
            break;
        }
        place += 1.0;
        y -= h;
    }
    (start + dy + r.track(id).map_or(0.0, spacer_h), place)
}

/// The row under a point `dy` below the middle of row `from`, among rows `heights` tall.
fn row_at(heights: &[f32], from: usize, dy: f32) -> usize {
    let top: f32 = heights[..from.min(heights.len())].iter().sum();
    let y = top + heights.get(from).copied().unwrap_or(ROW_H) / 2.0 + dy;
    let mut edge = 0.0;
    for (k, h) in heights.iter().enumerate() {
        edge += h;
        if y < edge {
            return k;
        }
    }
    heights.len().saturating_sub(1)
}

/// The item being dragged and what the drag would make of it, worked out once per view, with
/// the other picked items moving along with it: each one, the track it lands on, and as moved.
struct Dragged {
    drag: ItemDrag,
    to: TrackId,
    next: Item,
    others: Vec<(ItemRef, TrackId, Item)>,
}

impl Dragged {
    /// Every item the drag moves: where it is, the track it lands on, and as moved.
    fn all(&self) -> impl Iterator<Item = (ItemRef, TrackId, &Item)> {
        std::iter::once((self.drag.item, self.to, &self.next)).chain(self.others.iter().map(|(r, to, i)| (*r, *to, i)))
    }

    /// The track item `r` lands on and the item as moved, if the drag moves it.
    fn of(&self, r: ItemRef) -> Option<(TrackId, &Item)> {
        self.all().find(|m| m.0 == r).map(|m| (m.1, m.2))
    }
}

/// Live followers of the pointer or playhead land at once instead of easing.
fn exact(e: El) -> El {
    e.motion(Spring::NONE)
}

fn wheel(s: &mut State, e: WheelEvent, tx: &mut Tx, ruler: bool) -> bool {
    use crate::app::Wheel;
    // Windows reports a precision touchpad as fractional wheel steps rather than points.
    let trackpad = e.precise || (cfg!(windows) && !e.notch && !e.touch);
    let ctrl = e.mods.ctrl || e.mods.cmd;
    // Shift can cause the platform to put vertical wheel notches on X.
    let dy = e.unrouted_dy.unwrap_or(e.dy);
    let gesture = if !ctrl && e.mods.alt && e.mods.shift && !trackpad && dy != 0.0 {
        Wheel::Down(-dy.signum() * s.lives.rows_h.get())
    } else {
        Wheel::timeline(&e, trackpad, ruler, s.settings.wheel_scrolls_tracks)
    };
    let handled = apply_wheel(s, e.x, gesture, e.mods, tx);
    if handled {
        tx.instant();
    }
    handled
}

// Windows can deliver Ctrl+wheel as magnification. Both paths must respect
// the selected-track modifier without changing the piano roll's bindings.
fn apply_wheel(s: &mut State, x: f32, gesture: crate::app::Wheel, mods: rune_ui::Mods, tx: &mut Tx) -> bool {
    if let crate::app::Wheel::Taller(by) = gesture && mods.shift && !mods.alt {
        use daw_core::project::{MAX_TRACK_H, MIN_TRACK_H};
        if s.selected.is_none() { return true; }
        s.note_zoom();
        for i in 0..s.project.tracks.len() {
            if !s.track_selected(s.project.tracks[i].id) { continue; }
            let height = &mut s.project.tracks[i].height;
            let h = (height.unwrap_or(ROW_H) * by).clamp(MIN_TRACK_H, MAX_TRACK_H);
            *height = ((h - ROW_H).abs() > 0.5).then_some(h);
        }
        s.changes += 1;
        return true;
    }
    s.wheel(x, gesture, tx)
}

/// A pinch zooms across. Ctrl with a wheel or a trackpad swipe arrives here too, and does what
/// Ctrl and the wheel do; Windows sends a touchpad pinch as Ctrl and a wheel without Ctrl
/// held, so that still zooms.
fn magnify(s: &mut State, e: MagnifyEvent, tx: &mut Tx) -> bool {
    let mods = tx.mods();
    let held = mods.ctrl || mods.cmd;
    match crate::app::Wheel::of_ctrl_magnify(e.delta, mods).filter(|_| e.wheel && held) {
        Some(w) => {
            apply_wheel(s, e.x, w, mods, tx);
        }
        None => s.zoom(1.0 / (1.0 + e.delta).max(0.1), e.x),
    }
    tx.instant();
    true
}

/// Windows may deliver a physical Ctrl+wheel as a magnify event.
fn panel_magnify(s: &mut State, mut e: MagnifyEvent, tx: &mut Tx) -> bool {
    let mods = tx.mods();
    if let Some(resize) = crate::app::Wheel::panel_magnify(&e, mods) {
        tx.instant();
        return apply_wheel(s, 0.0, resize, mods, tx);
    }
    e.x = 0.0;
    magnify(s, e, tx)
}

/// Over track controls the wheel scrolls the list and Ctrl resizes tracks.
fn panel_wheel(s: &mut State, mut e: WheelEvent, tx: &mut Tx) -> bool {
    if let Some(resize) = crate::app::Wheel::panel_resize(&e) {
        tx.instant();
        return apply_wheel(s, 0.0, resize, e.mods, tx);
    }
    if !e.mods.ctrl && !e.mods.cmd && !e.mods.shift && !e.mods.alt && e.dy.abs() >= e.dx.abs() {
        tx.instant();
        return s.wheel(0.0, crate::app::Wheel::Down(-e.dy), tx);
    }
    e.x = 0.0;
    wheel(s, e, tx, false)
}

/// The pinned master is outside the rows scroller. Map the pointer into
/// timeline coordinates and forward vertical swipes to the track list.
pub(super) fn pinned_navigation(panel: El) -> El {
    panel.on_wheel(|s: &mut State, mut e: WheelEvent, tx: &mut Tx| {
        if e.x < s.track_panel_width() { return panel_wheel(s, e, tx); }
        e.x -= s.track_panel_width();
        let dy = e.dy;
        wheel(s, e, tx, false) || s.wheel(0., crate::app::Wheel::Down(-dy), tx)
    })
    .on_magnify(|s: &mut State, mut e: MagnifyEvent, tx: &mut Tx| {
        if e.x < s.track_panel_width() { return panel_magnify(s, e, tx); }
        e.x -= s.track_panel_width();
        magnify(s, e, tx)
    })
    .on_smart_magnify(|s: &mut State, _, _, tx: &mut Tx| fit(s, tx))
}

pub(super) fn master_navigation(lane: El) -> El {
    lane.pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Middle])
        .on_secondary_press(|s: &mut State, at, tx| {
            s.select_master();
            super::menus::master_context(s, at, tx)
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if tx.button() == rune_ui::PointerButton::Primary {
                if d.phase == Phase::Down {
                    s.select_master();
                    s.razor.clear();
                }
                // The overview is empty track space for navigation, even over
                // a waveform or note. Never enter item draw or insertion modes.
                return select_time(s, d, d.x, tx.mods(), Clicked::Tracks);
            }
            if tx.button() != rune_ui::PointerButton::Middle { return; }
            let rows = super::shown(&s.project);
            if let Some(&id) = rows.first() {
                button_drag(s, id, &rows, d, tx);
            }
        })
}

fn fit(s: &mut State, tx: &mut Tx) -> bool {
    s.zoom_to_fit();
    tx.instant();
    true
}

/// Points across the lane for a bar number, after scrolling.
fn bar_x(s: &State, bar: f64) -> f32 {
    ((bar - s.view) / s.bars as f64) as f32 * s.lives.lane_width.get()
}

/// Points across the lane for a time on the timeline.
fn pos_x(s: &State, secs: f64) -> f32 {
    bar_x(s, s.project.tempo.to_bars(secs))
}

/// How many marker lanes the ruler shows: down to the last one holding a marker, and a spare
/// one under those while a drag moves markers between lanes, to move them into.
pub fn marker_lanes(s: &State) -> usize {
    let now = s.project.markers.iter().map(|m| m.lane as usize + 1).max().unwrap_or(1);
    let spare = s.mark_drag.as_ref().and_then(super::marks::MarkDrag::lanes_held).map_or(0, |n| n + 1);
    now.max(spare).min(MARKER_LANES as usize)
}

/// How much taller the ruler is for its marker lanes past the first.
fn lanes_extra(s: &State) -> f32 {
    (marker_lanes(s) - 1) as f32 * RULER_LANE
}

fn header_h(s: &State) -> f32 {
    HEADER_H + lanes_extra(s)
}

pub(super) fn minimum_height(s: &State) -> f32 {
    let master = if s.project.master.hide_in_arrange { 0.0 } else { super::master_row::height(s, ROW_H) };
    let tempo = if s.settings.show_tempo { TEMPO_H + 1.0 } else { 0.0 };
    header_h(s) + 1.0 + master + tempo + ROW_H + ACROSS_H
}

fn tempo_y(s: &State) -> f32 {
    TEMPO_Y + lanes_extra(s)
}

fn timeline_y(s: &State) -> f32 {
    TIMELINE_Y + lanes_extra(s)
}

fn loop_y(s: &State) -> f32 {
    LOOP_Y + lanes_extra(s)
}

/// The marker lane at `y` points down the ruler.
fn marker_lane_at(s: &State, y: f32) -> u16 {
    (((y - MARKER_Y) / RULER_LANE).floor().max(0.0) as usize).min(marker_lanes(s) - 1) as u16
}

/// Measure both endpoints on the ruler. Seconds per bar can change inside the span.
fn span_w(s: &State, start: f64, end: f64) -> f32 {
    let tempo = &s.project.tempo;
    ((tempo.to_bars(end) - tempo.to_bars(start)) / s.bars as f64) as f32 * s.lives.lane_width.get()
}



fn marker_flag(s: &State, index: usize) -> El {
    use super::marks::Mark;
    let name = &s.project.markers[index].name;
    let label = if name.is_empty() { (index + 1).to_string() } else { format!("{} {name}", index + 1) };
    let held = s.mark_drag.as_ref().is_some_and(|d| d.moved && d.mark == Mark::Marker(index));
    let picked = s.mark_picked(Mark::Marker(index));
    let tone = s.project.markers[index].color.map_or_else(REC, rgb);
    row()
        .key(format!("marker-{index}"))
        .motion(Spring::NONE)
        .absolute(pos_x(s, s.project.markers[index].position), MARKER_Y + s.project.markers[index].lane as f32 * RULER_LANE + 1.0)
        .h(RULER_LANE - 2.0)
        .px(5.0)
        .center_y()
        .radius(4.0)
        .fill(tone.alpha(if held || picked { 1.0 } else { 0.85 }))
        .border(if picked { 1.5 } else { 0.0 }, fg(0.9))
        .hover_fill(tone)
        .role("button")
        .label(format!("Marker {}: click to select and go there, double click to rename, drag to move (Ctrl copies), Alt click removes, right click for options", index + 1))
        .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
        .child(text(label).font(TINY).color(INK()))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::marks::drag(s, Mark::Marker(index), None, d, tx))
        .on_secondary_press(move |s: &mut State, at, tx| {
            let menu = marker_menu(s);
            tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, tx| match picked {
                Some("go") => s.goto_marker(index),
                Some("edit") => s.edit_mark(Mark::Marker(index), Some(tx)),
                Some("mark-color") => s.open_color_picker(crate::color::Target::Marker(index), Some(format!("marker-{index}"))),
                Some("mark-color-default") => s.set_color(&crate::color::Target::Marker(index), None),
                Some("delete") => {
                    if !(s.mark_picked(Mark::Marker(index)) && s.delete_picked_marks()) {
                        s.delete_marker(index);
                    }
                }
                Some(id) => run_id(s, id),
                None => {}
            });
        })
}

/// The tempo and time signature markers the ruler shows: every tempo point after the first
/// and every time signature change, one marker where both fall together.
pub fn tempo_marks(t: &daw_core::Tempo) -> Vec<(super::marks::Mark, f64, String)> {
    use super::marks::Mark;
    let mut out: Vec<(Mark, f64, String)> = t.points().enumerate().skip(1).map(|(i, p)| (Mark::Tempo(i), p.at, super::marks::trim(p.value))).collect();
    for (i, g) in t.signatures.iter().enumerate() {
        match out.iter_mut().find(|(_, at, _)| (at - g.at).abs() < 1e-9) {
            Some((_, _, text)) => text.push_str(&format!(" {}/{}", g.num, g.den)),
            None => out.push((Mark::Signature(i), g.at, format!("{}/{}", g.num, g.den))),
        }
    }
    out
}

/// A tempo or time signature marker: a tag ending at its line, left of the bar numbers.
fn tempo_flag(s: &State, mark: super::marks::Mark, qn: f64, label: String) -> El {
    use super::marks::Mark;
    let t = &s.project.tempo;
    let x = bar_x(s, t.bar_at_qn(qn));
    let w = label.len() as f32 * 6.0 + 10.0;
    let held = s.mark_drag.as_ref().is_some_and(|d| d.moved && d.mark == mark);
    let key = match mark {
        Mark::Signature(i) => format!("signature-mark-{i}"),
        Mark::Tempo(i) | Mark::Marker(i) | Mark::Region(i) => format!("tempo-mark-{i}"),
    };
    row()
        .key(key)
        .motion(Spring::NONE)
        .absolute(x - w, tempo_y(s) + 1.0)
        .size(w + 2.0, RULER_LANE - 2.0)
        .pl(4.0)
        .center_y()
        .radius(3.0)
        .fill(VIOLET().alpha(if held { 0.5 } else { 0.22 }))
        .hover_fill(VIOLET().alpha(0.4))
        .role("button")
        .label(format!("Tempo marker {label}: double click to edit, drag to move (Ctrl changes the tempo before it), right click for options"))
        .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
        .child(text(label).font(TINY).color(TEXT()))
        .child(el().absolute(w, -9.0).size(2.0, 23.0).fill(VIOLET()))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::marks::drag(s, mark, None, d, tx))
        .on_secondary_press(move |_: &mut State, at, tx| {
            let menu = PopupMenu::new().item(PopupItem::new("edit", "Edit tempo marker…")).item(PopupItem::new("delete", "Remove tempo marker"));
            tx.popup_menu(menu, at, move |s: &mut State, picked, tx| match picked {
                Some("edit") => s.edit_mark(mark, Some(tx)),
                Some("delete") => s.remove_mark(mark),
                _ => {}
            });
        })
}

/// A marker's right click menu: going to it and removing it, then what keeps its time.
pub fn marker_menu(s: &State) -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("go", "Go to marker"))
        .item(PopupItem::new("edit", "Edit marker…"))
        .item(PopupItem::new("delete", "Remove marker"))
        .separator()
        .item(PopupItem::new("mark-color", "Set marker color…"))
        .item(PopupItem::new("mark-color-default", "Set marker to default color"))
        .separator()
        .submenu("Marker timebase", super::menus::anchor_menu(s, "marker", s.project.marker_timebase))
}

/// Anchor both rulers' labels to bar zero so they stay in phase during playback.
pub(super) fn ruler_spacing(per: f32, unit: daw_core::timecode::TimeUnit) -> (usize, usize) {
    let step = [1usize, 2, 4, 8, 16, 32, 64].into_iter().find(|k| per * *k as f32 >= 28.0).unwrap_or(128);
    let label_width = if unit == daw_core::timecode::TimeUnit::Hmsf { 110.0 } else { 88.0 };
    let mut secondary = step;
    while per > 0.0 && per * (secondary as f32) < label_width && secondary < 65536 {
        secondary *= 2;
    }
    (step, secondary)
}

/// The ruler's right click menu: the loop points, the time selection, then
/// inserting markers and regions.
pub fn ruler_menu(s: &State) -> PopupMenu {
    let has = s.project.has_loop();
    let range = s.selection.is_some_and(|(a, b)| b > a);
    PopupMenu::new()
        .item(PopupItem::new("loop", "Repeat").checked(s.project.looping))
        .item(PopupItem::new("clear", "Remove loop points").enabled(has))
        .item(PopupItem::new("select", "Set time selection to loop points").enabled(has))
        .item(PopupItem::new("loop-to-selection", "Set loop points to time selection").enabled(range))
        .item(PopupItem::new("clear-selection", "Remove time selection").enabled(s.selection.is_some()))
        .separator()
        .item(PopupItem::new("add-marker", "Insert marker"))
        .item(PopupItem::new("add-region", "Insert region from time selection").enabled(range || has))
        .item(PopupItem::new("ruler-tempo", "Set tempo here…"))
        .item(PopupItem::new("ruler-signature", "Set time signature here…"))
        .separator()
        .submenu("Secondary time unit", super::menus::clock_menu(s))
}

/// The time selection's left and right edges in lane points, clipped to the lane.
fn selection_x(s: &State) -> Option<(f32, f32)> {
    let (a, b) = s.selection?;
    let lane = s.lives.lane_width.get();
    let (x0, x1) = (pos_x(s, a).max(0.0), pos_x(s, b).min(lane + s.lives.follow_pad.get()));
    (x1 > x0).then_some((x0, x1))
}

fn ruler(s: &State, lane: f32) -> El {
    let p = &s.project;
    let bars = s.bars;
    let ruler = el().key("ruler").grow(1.0).h(header_h(s)).clip_rounded(0.0).fill(SIDE().alpha(0.6)).role("slider").label("Timeline: right click to set tempo or time signature (Shift ignores snap), click to move the cursor, drag to set loop points, drag the loop's edges or bar to change it, wheel or pinch to zoom, Ctrl-wheel to scroll vertically, Alt-wheel to scroll across, Ctrl-Alt-wheel to resize tracks. Above it, the region and marker lanes: drag to scroll, Shift adds a marker, Alt draws a region");
    let mut r = exact(el().absolute(0., 0.).size(lane + s.lives.follow_pad.get(), header_h(s)).live_offset(&s.lives.follow_offset));
    for k in 1..(3 + marker_lanes(s)) {
        r = r.child(el().absolute(0.0, k as f32 * RULER_LANE - 0.5).w_full().h(1.0).fill(fg(0.05)));
    }
    if let Some(ButtonDrag::Region { from, to, .. }) = s.button_drag {
        let (x0, x1) = (pos_x(s, from.min(to)), pos_x(s, from.max(to)));
        r = r.child(exact(el().key("region-drawn").absolute(x0, 1.0).size((x1 - x0).max(2.0), RULER_LANE - 2.0).radius(5.0).fill(CYAN().alpha(0.2)).border(1.5, CYAN().alpha(0.8))));
    }
    if let Some((x0, x1)) = selection_x(s) {
        r = r.child(exact(el().key("ruler-selection").absolute(x0, 0.0).size(x1 - x0, header_h(s)).fill(CYAN().alpha(0.08))));
    }
    for (k, g) in p.regions.iter().enumerate() {
        use super::marks::Mark;
        let (x, w) = (pos_x(s, g.start) + 2.0, span_w(s, g.start, g.end) - 4.0);
        let c = g.color.map_or_else(REGION, rgb);
        let picked = s.mark_picked(Mark::Region(k));
        let w = w.max(8.0);
        let edge = |end: bool| {
            el().key(format!("region-{k}-{}", if end { "end" } else { "start" })).motion(Spring::NONE)
                .absolute(if end { w - EDGE / 2.0 } else { -EDGE / 2.0 }, 0.0)
                .size(EDGE, RULER_LANE - 2.0)
                .cursor(Cursor::ResizeEw)
                .role("slider")
                .label(if end { "Region end: drag to move" } else { "Region start: drag to move" })
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::marks::drag(s, Mark::Region(k), Some(end), d, tx))
        };
        r = r.child(
            row()
                .key(format!("region-{k}")).motion(Spring::NONE)
                .role("button")
                .label(format!("Region {}: click to select, double click to loop it, drag to move it and its contents (Alt the region alone, Ctrl copies), Alt click removes, right click for more", g.name))
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::marks::drag(s, Mark::Region(k), None, d, tx))
                .on_secondary_press(move |s: &mut State, at, tx| region_menu(s, k, at, tx))
                .absolute(x, 1.0)
                .size(w, RULER_LANE - 2.0)
                .px(8.0)
                .center_y()
                .radius(5.0)
                .fill(c.alpha(if picked { 0.35 } else { 0.15 }))
                .border(if picked { 1.5 } else { 0.0 }, c)
                .child(el().absolute(0.0, 0.0).size(w, 2.0).radius(1.0).fill(c))
                .help(g.name.clone())
                .children((w >= 36.).then(|| text(g.name.clone()).font(TINY).color(c.mix(fg(1.0), 0.55)).w(w - 16.).truncate()))
                .child(edge(false))
                .child(edge(true)),
        );
    }
    if p.has_loop() {
        let (a, b) = (pos_x(s, p.loop_range.0), pos_x(s, p.loop_range.1));
        let tone = if p.looping { AMBER() } else { AMBER().alpha(0.6) };
        let loop_bar = el().absolute(0.0, 6.0).size((b - a).max(2.0), LOOP_H).radius(2.0);
        let loop_bar = if p.looping { loop_bar.fill(AMBER()).box_shadow(glow(AMBER(), 12.0, 0.7)) } else { loop_bar.fill(AMBER().alpha(0.45)) };
        let held = |x0: f32, y0: f32| move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            d.x += x0 + s.lives.follow_offset.get()[0];
            d.y += y0;
            d.w = s.lives.lane_width.get();
            ruler_drag(s, d, tx);
        };
        let grabbing = matches!(s.loop_drag, Some(LoopDrag::Move { .. }));
        r = r.child(
            el().key("loop-bar").motion(Spring::NONE)
                .absolute(a, loop_y(s) - 6.0)
                .size((b - a).max(2.0), LOOP_H + 12.0)
                .cursor(if grabbing { Cursor::Grabbing } else { Cursor::Grab })
                .role("slider")
                .label("Loop: drag to move")
                .child(loop_bar)
                .on_drag(held(a, loop_y(s) - 6.0)),
        );
        for (k, x) in [a, b].into_iter().enumerate() {
            r = r.child(
                el().key(format!("loop-edge-{k}")).motion(Spring::NONE)
                    .absolute(x - EDGE, timeline_y(s))
                    .size(2.0 * EDGE, header_h(s) - timeline_y(s))
                    .cursor(Cursor::ResizeEw)
                    .role("slider")
                    .label(if k == 0 { "Loop start: drag to move" } else { "Loop end: drag to move" })
                    .child(el().absolute(EDGE - 1.0, loop_y(s) - timeline_y(s) - 5.0).size(2.0, LOOP_H + 10.0).radius(1.0).fill(tone))
                    .on_drag(held(x - EDGE, timeline_y(s))),
            );
        }
    }
    let per = lane / bars;
    let (unit, rate, sample_rate) = s.clock_shown();
    let (step, secondary) = ruler_spacing(per, unit);
    let first = (s.view.floor() as usize / secondary) * secondary;
    let last = padded_end(s).ceil() as usize;
    for bar in (first..=last).step_by(step) {
        let major = bar % (step * 4) == 0;
        if bar % secondary == 0 {
            let time = unit.format(p.tempo.bar_start(bar as f64), rate, sample_rate);
            r = r.child(text(time).key(format!("ruler-time-{bar}")).motion(Spring::NONE)
                .absolute(bar_x(s, bar as f64) + 5.0, timeline_y(s) + 23.0)
                .font(MONO).color(DIM()));
        }
        r = r.child(
            row()
                .key(format!("ruler-bar-{bar}")).motion(Spring::NONE)
                .absolute(bar_x(s, bar as f64), timeline_y(s) + 8.0)
                .h(14.0)
                .gap(4.0)
                .child(el().w(1.0).h_full().fill(fg(if major { 0.25 } else { 0.08 })))
                .child(text((bar + 1).to_string()).font(MONO).color(if major { TEXT_2() } else { GHOST() })),
        );
    }
    if per >= 120.0 {
        let t = &p.tempo;
        for bar in first..=last {
            let (start, end) = (t.qn_at_bar(bar as f64), t.qn_at_bar(bar as f64 + 1.0));
            let beat = 4.0 / t.signature(bar as f64).1.max(1) as f64;
            for k in 1..64 {
                let qn = start + k as f64 * beat;
                if qn >= end - 1e-9 {
                    break;
                }
                r = r.child(el().motion(Spring::NONE).absolute(bar_x(s, t.bar_at_qn(qn)), timeline_y(s) + 16.0).size(1.0, 6.0).fill(fg(0.08)));
            }
        }
    }
    let (first, last) = (p.tempo.bar_start(s.view), p.tempo.bar_start(padded_end(s)));
    for (mark, qn, label) in tempo_marks(&p.tempo) {
        let at = p.tempo.secs_at(qn);
        if (first..=last + 1.0).contains(&at) {
            r = r.child(tempo_flag(s, mark, qn, label));
        }
    }
    for (index, m) in p.markers.iter().enumerate() {
        if (first..=last).contains(&m.position) {
            r = r.child(marker_flag(s, index));
        }
    }
    ruler.child(r).on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| ruler_drag(s, d, tx))
        .on_secondary_press_local(|s: &mut State, at: PointerEvent, tx: &mut Tx| {
            use super::midi_extras::AskFor;
            let secs = if tx.mods().shift { secs_free(s, at.x) } else { secs_at(s, at.x) };
            let qn = s.project.tempo.qn_at(secs);
            tx.popup_menu(crate::keys::hint(&s.settings, ruler_menu(s)), at.window(), move |s: &mut State, picked, tx| match picked {
                Some("ruler-tempo") => {
                    let bpm = s.project.tempo.bpm_at_qn(qn);
                    s.ask("Tempo (BPM)", &super::marks::trim(bpm), AskFor::RulerTempo(qn), Some(tx));
                }
                Some("ruler-signature") => {
                    let (_, _, num, den) = s.project.tempo.signature_run(qn);
                    s.ask("Time signature (for example 7/8)", &format!("{num}/{den}"), AskFor::RulerSignature(qn), Some(tx));
                }
                Some("clear") => s.set_loop(None),
                Some("select") => s.selection = Some(s.project.loop_range),
                Some(id) => super::menus::pick(s, id, tx),
                None => {}
            });
        })
        .on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| wheel(s, e, tx, true))
        .on_magnify(magnify)
        .on_smart_magnify(|s: &mut State, _, _, tx: &mut Tx| fit(s, tx))
}

const LOOP_Y: f32 = TIMELINE_Y + 2.0;
const LOOP_H: f32 = 5.0;

/// Drag a loop point in the ruler to edit it. Drag elsewhere to set new
/// loop points or move them together. The loop's edges and bar drag too.
#[derive(Clone, Copy, Debug)]
pub enum LoopDrag {
    Create { from: f64, free: bool },
    /// An edge, held against the other one.
    Edge { fixed: f64, free: bool },
    Move { range: (f64, f64), free: bool },
}

/// A region's right click menu: its time as the selection or the loop, rendering
/// it and removing it, then what keeps its time.
pub fn region_context_menu(s: &State, name: &str) -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("name", name).enabled(false))
        .separator()
        .item(PopupItem::new("select", "Set time selection to region"))
        .item(PopupItem::new("loop", "Set loop points to region"))
        .item(PopupItem::new("render", "Render region…"))
        .item(PopupItem::new("remove", "Remove region"))
        .separator()
        .item(PopupItem::new("mark-color", "Set region color…"))
        .item(PopupItem::new("mark-color-default", "Set region to default color"))
        .separator()
        .submenu("Region timebase", super::menus::anchor_menu(s, "region", s.project.region_timebase))
}

fn region_menu(s: &mut State, k: usize, at: rune_ui::PointerPress, tx: &mut Tx) {
    let Some(g) = s.project.regions.get(k).cloned() else { return };
    let menu = region_context_menu(s, &g.name);
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, tx| match picked {
        Some("select") => s.selection = Some((g.start, g.end)),
        Some("loop") => s.set_loop(Some((g.start, g.end))),
        Some("render") => {
            s.selection = Some((g.start, g.end));
            s.render_spec.bounds = daw_core::render::Bounds::Range { start: g.start, end: g.end };
            s.render(tx);
        }
        Some("remove") => s.remove_region(k),
        Some("mark-color") => s.open_color_picker(crate::color::Target::Region(k), Some(format!("region-{k}"))),
        Some("mark-color-default") => s.set_color(&crate::color::Target::Region(k), None),
        Some(id) => run_id(s, id),
        None => {}
    });
}

/// Run the menu bar command a pop-up menu item shares its id with.
fn run_id(s: &mut State, id: &str) {
    if let Some(cmd) = super::menus::Cmd::parse(id) {
        super::menus::run(s, cmd);
    }
}

fn ruler_drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    let x = d.x.clamp(0.0, d.w);
    let at = |s: &State, free: bool| if free { secs_free(s, x) } else { secs_at(s, x) };
    if d.phase != Phase::Down && s.button_drag.is_some() {
        return ruler_lanes_drag(s, d, tx);
    }
    match d.phase {
        Phase::Down => {
            s.loop_drag = None;
            s.button_drag = None;
            if crate::kit::double(d.clicks) {
                if mouse::act_for(&s.settings, "ruler-double", tx.mods()) == Act::LoopRegion
                    && let Some(span) = s.region_at(secs_free(s, x))
                {
                    s.set_loop(Some(span));
                }
                return;
            }
            if d.y < tempo_y(s) {
                return ruler_lanes_drag(s, d, tx);
            }
            let act = mouse::act_for(&s.settings, "ruler", tx.mods());
            let free = act.free();
            let (a, b) = s.project.loop_range;
            let (ax, bx) = (pos_x(s, a), pos_x(s, b));
            let on_bar = (loop_y(s) - 8.0..=loop_y(s) + LOOP_H + 8.0).contains(&d.y) && x > ax && x < bx;
            let from = at(s, free);
            s.loop_drag = match act {
                Act::None => None,
                _ if !s.project.has_loop() => Some(LoopDrag::Create { from, free }),
                Act::LoopMove | Act::LoopMoveFree => Some(LoopDrag::Move { range: (a, b), free }),
                _ if (x - bx).abs() <= EDGE => Some(LoopDrag::Edge { fixed: a, free }),
                _ if (x - ax).abs() <= EDGE => Some(LoopDrag::Edge { fixed: b, free }),
                _ if on_bar => Some(LoopDrag::Move { range: (a, b), free }),
                _ => Some(LoopDrag::Create { from, free }),
            };
        }
        Phase::Move if d.dx.abs() > 3.0 => {
            let next = match s.loop_drag {
                Some(LoopDrag::Create { from: fixed, free } | LoopDrag::Edge { fixed, free }) => {
                    let to = at(s, free);
                    (fixed.min(to), fixed.max(to))
                }
                Some(LoopDrag::Move { range, free }) => {
                    let start = range.0 + secs_free(s, x) - secs_free(s, x - d.dx);
                    let start = if free { start } else { snap(s, start) };
                    let shift = (start - range.0).max(-range.0);
                    (range.0 + shift, range.1 + shift)
                }
                None => return,
            };
            s.project.loop_range = next;
            s.selection = Some(next).filter(|(a, b)| b - a > 1e-6);
        }
        Phase::Move => {}
        Phase::Up => {
            let drag = s.loop_drag.take();
            if d.cancelled() {
                return;
            }
            if d.dx.abs() <= 3.0 {
                if !crate::kit::double(d.clicks) {
                    ruler_click(s, x, mouse::act_for(&s.settings, "ruler-click", tx.mods()));
                }
                return;
            }
            let Some(drag) = drag else { return };
            let range = s.project.loop_range;
            s.project.loop_range = (0.0, 0.0);
            s.set_loop(Some(range).filter(|(a, b)| b - a > 1e-6));
            if matches!(drag, LoopDrag::Create { .. }) {
                s.click_seek(range.0, Clicked::Ruler);
            }
        }
    }
}

/// A left drag in the ruler's region and marker lanes:
/// scroll the view, zoom it, add a marker or draw a region. A click there is a ruler click.
fn ruler_lanes_drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    let x = d.x.clamp(0.0, d.w);
    let moved = d.dx.abs() > 3.0 || d.dy.abs() > 3.0;
    match (d.phase, s.button_drag) {
        (Phase::Down, _) => {
            let act = mouse::act_for(&s.settings, "ruler-lanes", tx.mods());
            s.button_drag = Some(ButtonDrag::Pressed { act, view: s.view, bars: s.bars, rows_y: s.lives.rows_y.get(), middle: false });
        }
        (Phase::Move, Some(ButtonDrag::Pressed { act, view, bars, rows_y, .. })) if moved => {
            s.button_drag = Some(match act {
                Act::DrawRegion | Act::DrawRegionFree => {
                    let free = act.free();
                    let from = if free { secs_free(s, x - d.dx) } else { secs_at(s, x - d.dx) };
                    ButtonDrag::Region { from, to: from, free }
                }
                Act::HandScroll | Act::HandScrollZoom => ButtonDrag::Hand { view, bars, rows_y, zoom: act == Act::HandScrollZoom, vertical: false },
                _ => return,
            });
            ruler_lanes_drag(s, d, tx);
        }
        (Phase::Move, Some(ButtonDrag::Region { from, free, .. })) => {
            let to = if free { secs_free(s, x) } else { secs_at(s, x) };
            s.button_drag = Some(ButtonDrag::Region { from, to, free });
        }
        (Phase::Move, Some(ButtonDrag::Hand { .. })) => hand_scroll(s, d, tx),
        (Phase::Up, drag) => {
            s.button_drag = None;
            if d.cancelled() {
                return;
            }
            match drag {
                Some(ButtonDrag::Region { from, to, .. }) if (to - from).abs() > 1e-6 => s.add_region_at(from.min(to), from.max(to)),
                Some(ButtonDrag::Pressed { act: Act::AddMarker, .. }) => {
                    let at = secs_at(s, x);
                    let lane = marker_lane_at(s, d.y);
                    s.add_marker_in(at, lane);
                }
                Some(ButtonDrag::Pressed { .. }) if !moved => ruler_click(s, x, mouse::act_for(&s.settings, "ruler-click", tx.mods())),
                _ => {}
            }
        }
        _ => {}
    }
}

/// A right or middle button drag in the arrange, or a drag in the ruler's marker and region
/// lanes, according to the configured mouse modifiers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ButtonDrag {
    /// Not yet past the click slop: what it will do, the view when it began, and whether the
    /// middle button pressed it.
    Pressed { act: Act, view: f64, bars: f32, rows_y: f32, middle: bool },
    /// Scrolling the view with the pointer from where it was, zooming across as it moves up
    /// and down with `zoom`, scrolling the tracks with `vertical`.
    Hand { view: f64, bars: f32, rows_y: f32, zoom: bool, vertical: bool },
    /// A box from one track and time to another, picking the items in it or zooming to it.
    Marquee { act: Act, from: (TrackId, f64), to: (TrackId, f64) },
    /// A region being drawn over this time.
    Region { from: f64, to: f64, free: bool },
    /// A comp area being drawn on a fixed lane, as `lane_swipe` holds it.
    Comp { free: bool },
    /// Selecting time, drawing a razor area, or jogging or scrubbing, each as its left drag does.
    Time,
    Razor,
    Heard,
}

/// Scroll the view as the pointer moves from where a hand scroll began, or zoom across
/// around where it began as it moves up and down.
fn hand_scroll(s: &mut State, d: &Drag, tx: &mut Tx) {
    let Some(ButtonDrag::Hand { view, bars, rows_y, zoom, vertical }) = s.button_drag else { return };
    let lane = s.lives.lane_width.get().max(1.0);
    let x0 = d.x - d.dx;
    let shown = if zoom { (bars * 2f32.powf(d.dy / 120.0)).clamp(crate::grid::MIN_BARS, 1024.0) } else { bars };
    let anchor = view + (x0 / lane * bars) as f64;
    s.show_bars(anchor - (d.x / lane * shown) as f64, shown as f64);
    let y = (rows_y - d.dy).max(0.0);
    if vertical && !zoom && (y - s.lives.rows_y.get()).abs() > 0.5 {
        tx.scroll_to_y("rows", y);
    }
}

/// Run the left-click action `act` at offset `x` in the ruler.
fn ruler_click(s: &mut State, x: f32, act: Act) {
    let at = if act.free() { secs_free(s, x) } else { secs_at(s, x) };
    ruler_click_at(s, at, act);
}

pub(super) fn ruler_click_at(s: &mut State, at: f64, act: Act) {
    match act {
        Act::Cursor | Act::CursorFree => s.click_seek(at, Clicked::Ruler),
        Act::LoopExtend | Act::LoopExtendFree => {
            let (a, b) = if s.project.has_loop() { s.project.loop_range } else { (s.cursor, s.cursor) };
            s.set_loop(Some((a.min(at), b.max(at))));
        }
        Act::Seek => s.seek_playback(at),
        Act::ClearLoop => s.set_loop(None),
        _ => {}
    }
}

/// The closest grid lines may sit, in points.
const MIN_STEP: f32 = 12.0;

/// The snap step: the grid, coarsened until its lines are at least [`MIN_STEP`] apart, so
/// snapping follows the lines on screen.
pub fn step_of(p: &Project, grid: Grid, lane: f32, bars: f32, view: f64) -> Step {
    grid.step(&p.tempo, view, (lane / bars.max(0.01)) as f64, MIN_STEP as f64)
}

/// `secs` on the nearest line of the grid as shown, when snapping is on.
pub fn snap(s: &State, secs: f64) -> f64 {
    if !s.snap {
        return secs.max(0.0);
    }
    grid_snap(s, secs)
}

/// The nearest grid line to `secs`, whether or not snapping is on.
pub fn grid_snap(s: &State, secs: f64) -> f64 {
    let t = &s.project.tempo;
    let step = step_of(&s.project, s.grid, s.lives.lane_width.get(), s.bars, s.view);
    t.secs_at(t.snap_qn(t.qn_at(secs), step)).max(0.0)
}

/// The grid line as shown after `secs` (or before it when not `right`).
pub fn grid_next(s: &State, secs: f64, right: bool) -> f64 {
    let t = &s.project.tempo;
    let step = step_of(&s.project, s.grid, s.lives.lane_width.get(), s.bars, s.view);
    let pick = |at: f64, size: f64| {
        let k = at / size;
        if right { (k + 1e-6).floor() + 1.0 } else { (k - 1e-6).ceil() - 1.0 }.max(0.0) * size
    };
    match step {
        Step::Qn(q) => t.secs_at(pick(t.qn_at(secs), q)),
        Step::Bars(n) => t.bar_start(pick(t.to_bars(secs), n as f64)),
    }
}

fn step_key(step: Step) -> u64 {
    match step {
        Step::Qn(q) => q.to_bits(),
        Step::Bars(n) => n as u64,
    }
}

fn grid(p: &Project, lane: f32, height: f32, view: f64, bars: f32, step: Step) -> Shape {
    let mut s = Shape::new();
    let t = &p.tempo;
    let (from, to) = (t.qn_at_bar(view), t.qn_at_bar(view + bars as f64));
    t.lines(from, to, step, |qn, kind| {
        let bar = t.bar_at_qn(qn);
        let x = ((bar - view) / bars as f64) as f32 * lane;
        let a = match kind {
            Line::Bar if (bar.round() as i64).rem_euclid(4) == 0 => 0.075,
            Line::Bar => 0.05,
            Line::Beat => 0.03,
            Line::Sub => 0.016,
        };
        s = std::mem::take(&mut s).line([x, 0.0], [x, height], 1.0, LineCap::Butt, fg(a));
    });
    s.view_box(lane, height)
}

/// Shows the track's automation, and says how it writes: A reads, T, L and W touch, latch and
/// write. A right click picks the mode.
/// The automation chip of a track, or of the master with `None`.
pub(super) fn auto_chip_for(s: &State, owner: daw_core::Owner, name: &str, mode: daw_core::Mode, shown: bool) -> El {
    use daw_core::Mode;
    let mode = s.autorec.override_mode.unwrap_or(mode);
    let (label, color) = match mode {
        Mode::TrimRead => ("TR", VIOLET()),
        Mode::LatchPreview => ("LP", AMBER()),
        Mode::Read => ("A", VIOLET()),
        Mode::Touch => ("T", AMBER()),
        Mode::Latch => ("L", ORANGE()),
        Mode::Write => ("W", REC()),
    };
    let writes = mode.writes();
    let aria = if s.autorec.override_mode.is_some() {
        format!("Show {name} automation, global {} override. Right click to turn it off", mode.label().to_lowercase())
    } else {
        format!("Show {name} automation, {} mode. Right click to change", mode.label().to_lowercase())
    };
    let c = chip(&format!("auto-{}", super::automation::owner_key(owner)), label, shown, color, aria, 24.0);
    let c = if writes && !shown { c.border(1.0, color).color(color) } else { c };
    c.on_press(move |s: &mut State| s.toggle_automation(owner)).on_secondary_press(move |s: &mut State, at, tx| {
        if let Some(mode) = s.autorec.override_mode {
            let menu = PopupMenu::new().item(rune_ui::PopupItem::new("auto-override-off", format!("Turn off global {} override", mode.label())));
            return super::menus::show(s, menu, at, tx);
        }
        let Some(mode) = s.project.auto_mode(owner) else { return };
        let menu = PopupMenu::picker(Mode::ALL.map(|m| (m.label().to_string(), m.label().to_string())), mode.label());
        tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
            if let Some(m) = picked.and_then(|p| Mode::ALL.into_iter().find(|m| m.label() == p)) {
                s.set_owner_auto_mode(owner, m);
            }
        });
    })
}

/// Where a track's row sits in the routing, worked out once for every row of the view.
#[derive(Clone, Copy)]
struct RowInfo {
    depth: usize,
    audible: bool,
    folder: bool,
    /// Its place among the shown tracks.
    shown: usize,
    /// Its place in the project's tracks.
    index: usize,
    layout: RowLayout,
}

/// The track's color down its panel's edge: click it to color the track, or every selected
/// track when it's one of them.
fn color_bar(id: TrackId, name: &str, color: Color, audible: bool, selected: bool) -> El {
    let key = format!("track-color-{}", id.0);
    let anchor = key.clone();
    el().key(key)
        .w(6.0)
        .grow(1.0)
        .radius(3.0)
        .fill(color)
        .opacity(if audible { 1.0 } else { 0.35 })
        .box_shadow(glow(color, if selected { 8.0 } else { 4.0 }, 0.5))
        .hover_fill(color.mix(fg(1.0), 0.3))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(format!("{name} color"))
        .help("Click to color this track, or every selected track when it's one of them; Ctrl or Shift click selects")
        .on_press(move |s: &mut State, tx: &mut Tx| s.color_bar_press(id, anchor.clone(), tx.mods()))
}

// Share the available gutter across all levels. Reserve the compact control
// strip even when the drag preview is one level deeper than the current tree.
fn folder_indent(width: f32, depth: usize, deepest: usize) -> f32 {
    let available = (width - 206.).max(0.);
    let step = (available / deepest.max(depth).max(1) as f32).min(super::NEST_W);
    (depth as f32 * step).round().min(available)
}

fn header(s: &State, t: &Track, info: RowInfo, indent: f32) -> El {
    let id = t.id;
    let color = track_rgb(t.color);
    let RowInfo { depth, audible, folder, .. } = info;
    let selected = s.track_selected(id);
    let meter = s.lives.track(id);

    let name: El = if s.renaming == Some(id) {
        kit::field::rename(kit::field::inline("rename", &s.rename, |s: &mut State| &mut s.rename), |s: &mut State| s.finish_rename(), |s: &mut State| s.renaming = None)
    } else {
        let label = s.settings.tint.track_label && t.color.is_some();
        text(t.name.clone())
            .key(format!("track-name-{}", id.0))
            .font(NAME)
            .color(if label { INK() } else if audible { TEXT() } else { DIM() })
            .fill(if label { color.alpha(if audible { 0.9 } else { 0.45 }) } else { Color::TRANSPARENT })
            .px(if label { 6.0 } else { 0.0 })
            .radius(5.0)
            .truncate()
            .grow(1.0)
            .min_w(0.0)
            .cursor(Cursor::Grab)
            .help("Drag up or down to move. Drag right to nest under the track above or left to move out. Double click to rename.")
            .label(format!("{}: drag to move, double click to rename", t.name))
            .on_hover_change(move |s: &mut State, inside, _| s.name_hover = if inside { Some(id) } else { s.name_hover.filter(|&h| h != id) })
    };

    let panel = s.track_panel_width() - indent;
    let gap = if depth == 0 { 2.5 } else { 2. };
    let button = ((panel - 22. - 8. * gap - 16. - 24. - 26.) / 6.).min(24.);
    let toggles = row()
        .gap(gap)
        .child(
            chip(&format!("arm-{}", id.0), "R", t.armed, REC(), format!("Arm {} for recording ({}); right click for inputs", t.name, s.input_label(&t.input)), button)
                .on_press(move |s: &mut State| toggle(s, id, "Arm"))
                .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| input_menu(s, id, at, tx)),
        )
        .child(chip(&format!("mon-{}", id.0), "I", t.monitor, AMBER(), format!("Hear the input through {} while armed", t.name), button).on_press(move |s: &mut State| toggle(s, id, "Monitor")))
        .child(super::mute_chip(s, &format!("mute-{}", id.0), t, button))
        .child(super::solo_chip(&format!("solo-{}", id.0), t, button))
        .child(super::strip::polarity_chip(&format!("polarity-{}", id.0), t, button))
        .child(auto_chip_for(s, Some(t.id), &t.name, t.auto_mode, t.show_automation).w(button))
        .child(super::fx_chain::strip_power(Some(id), t.fx_bypass, t.fx.is_empty()).w(if depth == 0 { 20. } else { 16. }))
        .child(
            super::fx_chain::fx_button(&format!("fx-{}", id.0), &t.fx, t.fx_bypass, format!("{} FX: open the chain or add the first effect, right click for the chain, Ctrl click to bypass it, Alt click to clear it, drag onto another track to copy it (Shift to move)", t.name), if depth == 0 { 30. } else { 24. })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let m = tx.mods();
                    if m.alt {
                        s.clear_chain(id);
                    } else if m.cmd {
                        s.toggle_chain_bypass(id);
                    } else {
                        s.open_chain_button(Some(id), true, tx);
                    }
                })
                .on_secondary_press(move |s: &mut State, _, tx| s.open_chain_button(Some(id), false, tx))
                .drag_payload(ChainDrag(id))
                .drag_preview_label(format!("{} FX", t.name))
                .accepts_payload(move |_: &State, p: &rune_ui::DragPayload| p.downcast_ref::<ChainDrag>().is_some_and(|c| c.0 != id))
                .on_payload_drop(move |s: &mut State, p: &rune_ui::DragPayload, _, tx: &mut Tx| {
                    if let Some(&ChainDrag(from)) = p.downcast_ref::<ChainDrag>() {
                        s.copy_chain(from, id, tx.mods().shift);
                    }
                }),
        )
        .child(
            chip(&format!("io-{}", id.0), "I/O", !t.sends.is_empty() || !t.output.pairs.is_empty(), TEAL(), format!("{} routing; right click to add a send, receive or output", t.name), if depth == 0 { 34. } else { 26. })
                .on_press(move |s: &mut State| s.io_window = Some(Some(id)))
                .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| super::track_io::add_menu(s, Some(id), at, tx)),
        );

    let lead: El = if folder {
        let collapsed = t.collapsed;
        row()
            .size(18.0, 18.0)
            .center()
            .radius(5.0)
            .hover_fill(fg(0.08))
            .role("button")
            .help(if collapsed { "Expand folder" } else { "Collapse folder" })
            .label(if collapsed { "Expand folder" } else { "Collapse folder" })
            .on_press(move |s: &mut State| s.edit("Fold", Edit::Collapse { id, on: !collapsed }))
            .child(if collapsed { icon::CHEVRON_RIGHT } else { icon::CHEVRON_DOWN }.el(13.0, color))
    } else {
        el().w(18.0)
    };
    let frozen = t.frozen.is_some().then(|| {
        row()
            .key(format!("frozen-{}", id.0))
            .h(18.0)
            .px(6.0)
            .center_y()
            .radius(5.0)
            .fill(CYAN().alpha(0.14))
            .border(1.0, CYAN().alpha(0.45))
            .role("button")
            .label(format!("{} is frozen: click to unfreeze", t.name))
            .child(text("Frozen").font(SMALL).color(CYAN_TEXT()))
            .on_press(move |s: &mut State| s.toggle_freeze(id))
    });
    let freezing = (s.freezing.as_ref().map(|f| f.track) == Some(id)).then(|| text("Freezing…").font(SMALL).color(DIM()));
    let rendered = s.collab.as_ref().filter(|c| c.rendered(id)).map(|c| {
        let host = c.person(0).map_or("the host".to_string(), |p| p.name.clone());
        row()
            .key(format!("rendered-{}", id.0))
            .h(18.0)
            .px(6.0)
            .center_y()
            .radius(5.0)
            .fill(VIOLET().alpha(0.14))
            .border(1.0, VIOLET().alpha(0.45))
            .help(format!("You don't have a plugin on {}, so you hear {host}'s render of it. Its fader, pan, sends and later effects still work, and it's rendered again when it changes.", t.name))
            .child(text("Render").font(SMALL).color(VIOLET()))
    });
    let tall = base_h(t) >= 72.0;
    // Reserve the track name and pan controls before making room for the input.
    let input_width = panel - if tall { 184. } else { 138. };
    let input = (input_width >= 58. && s.renaming != Some(id) && frozen.is_none() && rendered.is_none())
        .then(|| input_selector(s, t, format!("track-input-{}", id.0), input_width.min((s.track_panel_width() - 196.).clamp(60., 124.)), if tall { 21. } else { 18. }));
    let title = row().gap(6.0).center_y()
        .child(lead).child(name).children(input).children(super::plugin_status::warning(s, Some(id))).children(super::groups::marks(s, t)).children(frozen).children(freezing).children(rendered).child(crate::tighten::track_button(s, t).h(if tall { 24.0 } else { 18.0 }));
    let body = if tall {
        let readout = text("−∞")
            .key(format!("db-{}", id.0))
            .font(SCALE)
            .color(FAINT())
            .w(READOUT_W)
            .live_text(&meter.readout)
            .role("button")
            .label(format!("{} peak: click to reset, right click for the meter's modes", t.name))
            .on_press(move |s: &mut State| s.lives.track(id).reset())
            .on_secondary_press(move |s: &mut State, at, tx| super::strip::meter_menu(s, id, at, tx));
        let width = panel - 6.0 - 6.0 - 10.0 - 24.0 - 6.0 - READOUT_W;
        let fader = kit::hfader(&format!("hfader-{}", id.0), s.autorec.audible(Some(id), daw_core::Target::Volume, t.volume_db), FADER_ROW_H, color, &format!("{} volume", t.name), move |s: &mut State, db, g| s.mix_gesture(id, false, db, g))
            .on_wheel(move |s: &mut State, e: WheelEvent, _| super::strip::fader_wheel(s, "fader-wheel-tcp", Some(id), &e));
        let level = row()
            .w(width)
            .h(FADER_ROW_H)
            .child(kit::meter::horizontal(&meter.mono, width, 3.0, color).absolute(0.0, FADER_ROW_H - 3.0).on_secondary_press(move |s: &mut State, at, tx| super::strip::meter_menu(s, id, at, tx)))
            .child(super::strip::clip_light(format!("clip-{}", id.0), &meter, 6.0, Some(id)).absolute(width - 6.0, 0.0))
            .child(fader);
        col()
            .gap(5.0)
            .child(title.children(super::strip::pan_knobs(s, t, &format!("hpan-{}", id.0), 18.0, "fader-wheel-tcp")))
            .child(row().center_y().child(toggles))
            .child(row().pl(24.0).gap(6.0).center_y().child(level).child(readout))
            .children({
                let room = base_h(t) - ROW_H - 5.0;
                let controls = super::fx_param::track_controls(s, t, room);
                let left = room - if controls.is_some() { 45.0 } else { 0.0 };
                controls.into_iter().chain(embedded(t, left, panel - 6.0 - 6.0 - 10.0 - 24.0))
            })
    } else {
        col().gap(2.0).child(title.h(18.0)).child(toggles)
    };

    row()
        .w(s.track_panel_width())
        .h_full()
        .pl(indent)
        .fill(SIDE())
        .on_wheel(panel_wheel)
        .on_magnify(panel_magnify)
        .child(row().key(format!("track-panel-{}", id.0)).w(panel).h_full()
        .fill(if selected { PANEL().mix(color, 0.14) } else if s.settings.tint.track_panel && t.color.is_some() { PANEL().mix(color, 0.035) } else { PANEL().alpha(0.55) })
        .children(selected.then(|| el().key(format!("track-picked-{}", id.0)).absolute(0.0, 0.0).w(panel).h_full().border(1.0, color.alpha(0.55))))
        .child(col().w(6.0).h_full().py(3.0).child(color_bar(id, &t.name, color, audible, selected)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .pl(6.0)
                .pr(10.0)
                .py(if tall { 6.0 } else { 0.0 })
                .justify_center()
                .child(body),
        ))
}

fn toggle(s: &mut State, id: daw_core::TrackId, what: &str) {
    s.toggle_track(id, what);
}

/// The effects on track `t` set to show their embedded UI in the track panel, side by side in
/// the `h` by `w` points left under the controls when the
/// track is tall enough: the built-in EQ's curve, which edits it as the mixer's does. None
/// when there's no room.
fn embedded(t: &Track, h: f32, w: f32) -> Option<El> {
    let shown: Vec<(usize, &daw_core::fx::Eq, Color)> = t
        .fx
        .iter()
        .enumerate()
        .filter_map(|(k, f)| match (&f.builtin, f.embed_tcp) {
            (Some(daw_core::fx::Builtin::Eq(e)), true) => Some((k, e, super::mixer::format_color(f.format))),
            _ => None,
        })
        .collect();
    if shown.is_empty() || h < 24.0 {
        return None;
    }
    let gap = 4.0;
    let each = ((w - gap * (shown.len() - 1) as f32) / shown.len() as f32).max(24.0);
    let id = t.id;
    Some(row().key(format!("tcp-embedded-{}", id.0)).pl(24.0).gap(gap).children(shown.into_iter().map(|(k, e, c)| super::eq_thumb::thumb(Some(id), k, e, [each, h.min(120.0)], c).key(format!("tcp-eq-{}-{k}", id.0)))))
}

/// Choose which input channels a track records, and whether to hear them.
/// the record modes in menu order.
const RECORD_MODES: [(daw_core::RecordMode, &str); 6] = [
    (daw_core::RecordMode::Input, "Record: input (audio or MIDI)"),
    (daw_core::RecordMode::MidiOverdub, "Record: MIDI overdub"),
    (daw_core::RecordMode::MidiReplace, "Record: MIDI replace"),
    (daw_core::RecordMode::MidiTouchReplace, "Record: MIDI touch-replace"),
    (daw_core::RecordMode::MidiLatchReplace, "Record: MIDI latch-replace"),
    (daw_core::RecordMode::Disabled, "Record: disable (input monitoring only)"),
];

/// All recording surfaces open the same menu, built only on demand.
pub(super) fn input_selector(s: &State, t: &Track, key: String, width: f32, height: f32) -> El {
    let id = t.id;
    let full = s.input_label(&t.input);
    let tint = if t.armed { REC() } else { TEXT_2() };
    let value = if height >= 26. { full.clone() } else { s.compact_input_label(&t.input) };
    row().key(key.as_str()).size(width, height).px(5.).gap(3.).center_y().radius(5.)
        .fill(if t.armed { REC().alpha(0.11) } else { fg(0.04) }).border(1., tint.alpha(0.18)).hover_fill(tint.alpha(0.14))
        .role("button").focusable(true).cursor(Cursor::Pointer)
        .label(format!("{} recording input: {full}", t.name)).help(format!("Recording input: {full}. Click to change input, recording mode or monitoring."))
        .child(text(value).font(if height >= 26. { BODY } else { SMALL }).color(tint).truncate().min_w(0.).grow(1.))
        .child(icon::CHEVRON_DOWN.el(10., tint))
        .on_press(move |s: &mut State, tx: &mut Tx| input_menu(s, id, key.clone(), tx))
}

/// The record arm button's menu: the input (none, a mono or stereo device input,
/// or MIDI from every port or one, on every channel or one), the record mode and monitoring.
fn input_menu(s: &mut State, id: daw_core::TrackId, at: impl Into<rune_ui::PopupAnchor>, tx: &mut Tx) {
    use daw_core::Input;
    let Some((armed, monitor, input, mode)) = s.project.track(id).map(|t| (t.armed, t.monitor, t.input.clone(), t.record_mode)) else { return };
    let channels = s.in_channels();
    let mono = (0..channels).map(|c| Input::Audio { channel: c as u16, stereo: false });
    let stereo = (0..channels.saturating_sub(1)).step_by(2).map(|c| Input::Audio { channel: c as u16, stereo: true });
    let mut devices: Vec<Option<String>> = std::iter::once(None).chain(s.engine.as_ref().map_or(&[][..], |e| e.midi_inputs()).iter().cloned().map(Some)).collect();
    if let Input::Midi { device: Some(d), .. } = &input
        && !devices.iter().flatten().any(|n| n == d)
    {
        devices.push(Some(d.clone()));
    }
    let midi = devices.iter().flat_map(|d| (0..=16).map(move |channel| Input::Midi { device: d.clone(), channel }));
    let inputs: Vec<Input> = std::iter::once(Input::None).chain(mono).chain(stereo).chain(midi).collect();
    let key = |k: usize| format!("in-{k}");
    let pick = |i: &Input| PopupItem::new(key(inputs.iter().position(|x| x == i).unwrap_or(0)), s.input_label(i)).checked(*i == input);
    let audio = |stereo: bool| inputs.iter().filter(|i| matches!(i, Input::Audio { stereo: s, .. } if *s == stereo)).fold(PopupMenu::new(), |m, i| m.item(pick(i)));
    let channel = |i: &Input| match i {
        Input::Midi { channel: 0, .. } => "All channels".to_string(),
        Input::Midi { channel, .. } => format!("Channel {channel}"),
        _ => String::new(),
    };
    let midi = devices.iter().fold(PopupMenu::new(), |m, d| {
        let per = inputs.iter().filter(|i| matches!(i, Input::Midi { device, .. } if device == d));
        let menu = per.fold(PopupMenu::new(), |m, i| m.item(PopupItem::new(key(inputs.iter().position(|x| x == i).unwrap_or(0)), channel(i)).checked(*i == input)));
        m.submenu(d.clone().unwrap_or_else(|| "All MIDI inputs".into()), menu)
    });
    let name = s.engine.as_ref().and_then(|e| e.info().input.as_ref().map(|i| i.name.clone())).unwrap_or_else(|| "No input device".into());
    let modes = RECORD_MODES.iter().map(|(r, label)| PopupItem::new(format!("rec-{}", *r as u8), *label).checked(*r == mode));
    let menu = PopupMenu::new()
        .item(PopupItem::new("device", name).enabled(false))
        .separator()
        .item(PopupItem::new("arm", "Armed").checked(armed))
        .separator()
        .item(PopupItem::new(key(0), "Input: None").checked(input == Input::None))
        .submenu_enabled("Input: Mono", audio(false), channels > 0)
        .submenu_enabled("Input: Stereo", audio(true), channels > 1)
        .submenu("Input: MIDI", midi)
        .separator()
        .items(modes)
        .separator()
        .item(PopupItem::new("monitor", "Monitor input").checked(monitor));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| match picked {
        Some("arm") => toggle(s, id, "Arm"),
        Some("monitor") => toggle(s, id, "Monitor"),
        Some(p) if p.starts_with("rec-") => {
            if let Some((mode, _)) = RECORD_MODES.iter().find(|(r, _)| p == format!("rec-{}", *r as u8)) {
                s.edit("Record mode", Edit::SetRecordMode { id, mode: *mode });
            }
        }
        Some(p) => {
            if let Some(input) = p.strip_prefix("in-").and_then(|k| k.parse::<usize>().ok()).and_then(|k| inputs.get(k)) {
                s.edit("Input", Edit::SetInput { id, input: input.clone() });
            }
        }
        None => {}
    });
}

/// A drag in empty space selecting time, `x` points into the lane: a click moves the cursor and
/// clears the selection.
fn select_time(s: &mut State, d: &Drag, x: f32, mods: rune_ui::Mods, on: Clicked) {
    match d.phase {
        Phase::Down => {
            let at = secs_at(s, x);
            let shift = (mouse::act_for(&s.settings, "empty", mods) == Act::MoveSelection).then_some(s.selection).flatten();
            if shift.is_none() {
                s.item = None;
                s.click_seek(at, on);
            }
            s.time_drag = Some(crate::app::TimeDrag { anchor: at, x, moved: false, last: None, shift });
        }
        Phase::Move if d.dx.abs() > 3.0 => {
            if let Some(t) = &mut s.time_drag {
                t.x = x;
                t.moved = true;
            }
            stretch_selection(s);
        }
        Phase::Move => {}
        Phase::Up if d.dx.abs() > 3.0 && !d.cancelled() => {
            s.time_drag = None;
            let range = s.selection;
            s.set_selection(range);
            if let Some((a, _)) = s.selection {
                s.click_seek(a, on);
            }
        }
        Phase::Up => {
            let was = s.time_drag.take();
            if let Some((a, b)) = was.and_then(|t| t.shift) {
                s.selection = Some((a, b));
            }
            if d.dx.abs() <= 3.0 && !d.cancelled() {
                empty_click(s, x, mouse::act_for(&s.settings, "empty-click", mods), on);
            }
        }
    }
}

/// Run the left-click action `act` at offset `x` in empty track space.
fn empty_click(s: &mut State, x: f32, act: Act, on: Clicked) {
    let at = if act.free() { secs_free(s, x) } else { secs_at(s, x) };
    match act {
        Act::CursorDeselect | Act::CursorDeselectFree => {
            s.deselect_items();
            s.click_seek(at, on);
        }
        Act::ExtendSelection | Act::ExtendSelectionFree => {
            let (a, b) = s.selection.unwrap_or((s.cursor, s.cursor));
            s.set_selection(Some((a.min(at), b.max(at))));
        }
        Act::Deselect => s.deselect_items(),
        Act::ClearSelection => s.set_selection(None),
        _ => {}
    }
}

/// Copies of `source` laid end to end over `a` to `b` on track `id`, at least one, pooled
/// with it when `pooled`.
pub fn draw_copies(s: &mut State, id: TrackId, source: ItemRef, a: f64, b: f64, pooled: bool) {
    let Some(mut original) = s.item(source).cloned() else { return };
    let Some(t) = s.project.track(id) else { return };
    let len = original.length.max(1e-3);
    let mut edits = Vec::new();
    if pooled && original.notes().is_some() && original.pool().is_none() {
        let pool = original.id.0;
        if let Some(daw_core::Source::Midi { pool: p, .. }) = original.takes.get_mut(original.active_take).map(|t| &mut t.source) {
            *p = Some(pool);
        }
        edits.push(Edit::SetItem { track: source.track, index: source.index, item: Box::new(original.clone()) });
    }
    let mut positions = t.items.iter().map(|i| i.position).collect::<Vec<_>>();
    let mut at = a;
    loop {
        let mut copy = original.clone();
        copy.id = daw_core::ItemId(0);
        copy.position = at;
        if !pooled && let Some(daw_core::Source::Midi { pool, .. }) = copy.takes.get_mut(copy.active_take).map(|t| &mut t.source) {
            *pool = None;
        }
        let index = positions.partition_point(|&p| p <= at);
        positions.insert(index, at);
        edits.push(Edit::InsertItem { track: id, index, item: Box::new(copy) });
        at += len;
        if at >= b - 1e-6 {
            break;
        }
    }
    s.edit(if pooled { "Draw pooled copies of item" } else { "Draw copies of item" }, Edit::Batch(edits));
}

/// The time selection from where its drag began to the pointer, kept to the lane.
fn stretch_selection(s: &mut State) {
    let Some(t) = s.time_drag else { return };
    let b = secs_at(s, t.x.clamp(0.0, s.lives.lane_width.get()));
    s.selection = Some(match t.shift {
        Some((x, y)) => {
            let by = (b - t.anchor).max(-x);
            (x + by, y + by)
        }
        None => (t.anchor.min(b), t.anchor.max(b)),
    });
}

/// While a time selection is dragged past the lane's edge, scroll after it, faster the
/// further past. Returns whether it scrolled.
pub fn follow_selection(s: &mut State, now: f64) -> bool {
    let Some(t) = s.time_drag.filter(|t| t.moved) else { return false };
    let lane = s.lives.lane_width.get();
    let past = if t.x < 0.0 { t.x } else { (t.x - lane).max(0.0) };
    let dt = t.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.05)) as f32;
    s.time_drag = Some(crate::app::TimeDrag { last: Some(now), ..t });
    if past == 0.0 || (past < 0.0 && s.view <= 0.0) {
        return false;
    }
    s.scroll((past * 12.0).clamp(-4000.0, 4000.0) * dt);
    stretch_selection(s);
    true
}

/// The grid-snapped time under `x` points into the lane.
pub(crate) fn secs_at(s: &State, x: f32) -> f64 {
    snap(s, secs_free(s, x))
}

/// The time under `x` points into the lane.
fn secs_free(s: &State, x: f32) -> f64 {
    let lane = s.lives.lane_width.get().max(1.0);
    s.project.tempo.bar_start(s.view + (x / lane * s.bars) as f64).max(0.0)
}

/// How far into the lane `secs` sits, in points.
fn x_of(s: &State, secs: f64) -> f32 {
    ((s.project.tempo.to_bars(secs) - s.view) as f32 / s.bars.max(0.01)) * s.lives.lane_width.get()
}

pub use crate::kit::strip;

/// The waveform for the part of `item` between `from` and `to`, as fractions of its length.
/// What each lane of an item's waveform draws, top to bottom: a stereo file's
/// left over its right, one lane for a mono file or an item playing one channel.
fn wave_lanes(mode: daw_core::ChannelMode, channels: usize) -> Vec<fn(&daw_media::Column) -> [f32; 2]> {
    use daw_core::ChannelMode as M;
    let left: fn(&daw_media::Column) -> [f32; 2] = |c| c.sides[0];
    let right: fn(&daw_media::Column) -> [f32; 2] = |c| c.sides[1];
    let both: fn(&daw_media::Column) -> [f32; 2] = |c| [c.lo, c.hi];
    match mode {
        _ if channels < 2 => vec![both],
        M::Normal | M::Pair(_) => vec![left, right],
        M::Reverse => vec![right, left],
        M::Mono => vec![both],
        M::Left | M::Channel(_) => vec![left],
        M::Right => vec![right],
    }
}

/// Most clips have a constant seconds-per-bar ratio. Only remap individual
/// peak columns if the clip crosses a tempo or meter change or lies on a ramp.
fn wave_clock(tempo: &daw_core::Tempo, start: f64, end: f64) -> Option<impl Fn(f64) -> f64 + '_> {
    if tempo.changes.is_empty() && tempo.signatures.is_empty() {
        return None;
    }
    let (a, b) = (tempo.qn_at(start), tempo.qn_at(end));
    let k = tempo.changes.partition_point(|p| p.at <= a);
    let shape = if k == 0 { tempo.shape } else { tempo.changes[k - 1].shape };
    let varying = tempo.changes.get(k).is_some_and(|p| p.at < b || shape != daw_core::Shape::Square);
    if !varying && !tempo.signatures.iter().any(|p| a < p.at && p.at < b) {
        return None;
    }
    let first = tempo.bar_at_qn(a);
    let bars = tempo.bar_at_qn(b) - first;
    let map = daw_core::TempoMap::new(tempo.clone());
    Some(move |fraction: f64| map.secs_at(tempo.qn_at_bar(first + fraction * bars)) - start)
}

/// `warp` is how the item's audio take plays, as `Item::warp` gives it.
#[allow(clippy::too_many_arguments)]
fn wave_columns(tempo: &daw_core::Tempo, start: f64, peaks: &daw_media::Peaks, rate: u32, (offset, length): (f64, f64), warp: Option<&daw_core::Warp>, (from, to): (f64, f64), cols: usize, period: Option<f64>) -> Vec<daw_media::Column> {
    let rate = rate as f64;
    match (warp, period, wave_clock(tempo, start, start + length)) {
        (None, None, None) => peaks.detail((offset + length * from) * rate, length * (to - from) * rate, cols),
        (warp, _, clock) => {
            let wrap = |pos: f64| period.map_or(pos, |p| pos.rem_euclid(p));
            let source = |pos: f64| warp.map_or(pos, |w| w.source_at(pos));
            let at = |c: usize| {
                let fraction = from + (to - from) * c as f64 / cols as f64;
                source(wrap(offset + clock.as_ref().map_or(length * fraction, |time| time(fraction)))) * rate
            };
            let mut prev = at(0);
            (0..cols)
                .map(|c| {
                    let next = at(c + 1);
                    let column = if next >= prev { peaks.column(prev, next - prev) } else { peaks.column(next, 1.0) };
                    prev = next;
                    column
                })
                .collect()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn waveform(tempo: &daw_core::Tempo, start: f64, peaks: &daw_media::Peaks, rate: u32, channels: usize, (offset, length, mode): (f64, f64, daw_core::ChannelMode), warp: Option<&daw_core::Warp>, (from, to): (f64, f64), (w, h): (f32, f32), color: Color, period: Option<f64>, zoom: f32) -> Shape {
    let cols = (w.round() as usize).clamp(2, 4096);
    let peaks = wave_columns(tempo, start, peaks, rate, (offset, length), warp, (from, to), cols, period);
    let lanes = wave_lanes(mode, channels);
    let lane_h = h / lanes.len() as f32;
    let step = w / (cols - 1) as f32;
    let mut shape = Shape::new();
    for (n, pick) in lanes.iter().enumerate() {
        let (mid, half) = (lane_h * (n as f32 + 0.5), lane_h / 2.0 - 1.0);
        let y = |v: f32| mid - (v * zoom).clamp(-1.0, 1.0) * half;
        shape = shape.triangles(strip(peaks.iter().enumerate().map(|(i, p)| {
            let [lo, hi] = pick(p);
            (i as f32 * step, y(hi).min(y(lo) - 0.6), y(lo))
        })), [color]);
        // Highs tint toward white, column by column, over the silhouette.
        let mut run_start = 0;
        let level = |b: f32| ((b - 0.35).max(0.0) / 0.65 * 4.0).round() as u8;
        for i in 1..=peaks.len() {
            let same = i < peaks.len() && level(peaks[i].bright) == level(peaks[run_start].bright);
            if same {
                continue;
            }
            let k = level(peaks[run_start].bright);
            if k > 0 {
                let span = &peaks[run_start..i];
                let x0 = run_start as f32 * step;
                let column = |j: usize, p: &daw_media::Column| {
                    let [lo, hi] = pick(p);
                    (x0 + j as f32 * step, y(hi * 0.92), y(lo * 0.92))
                };
                let band = match span {
                    [p] => strip([column(0, p), column(1, p)]),
                    _ => strip(span.iter().enumerate().map(|(j, p)| column(j, p))),
                };
                shape = shape.triangles(band, [fg(0.2 * k as f32)]);
            }
            run_start = i;
        }
    }
    shape.view_box(w, h)
}

/// The audio coming in for a track as it records, clipped to the lane, placed for a parent at
/// `x0`. With `within`, only a take starting inside that span in seconds, as for the item a
/// recording became while its file loads.
fn live_wave(s: &State, track: TrackId, within: Option<(f64, f64)>, x0: f32, h: f32, color: Color) -> Option<El> {
    let rate = s.media.rate() as f64;
    let live = s.live.lock().ok()?;
    if let Some(take) = live.iter().find(|t| t.track == track && !t.peaks.is_empty()) {
        let start = take.start as f64 / rate;
        if within.is_some_and(|(a, b)| !(a - 0.001..b).contains(&start)) {
            return None;
        }
        return peaks_wave(s, start, daw_engine::LIVE_FRAMES as f64 / rate, &take.peaks, x0, h, color);
    }
    drop(live);
    let c = s.collab.as_ref()?;
    let (a, b) = within?;
    let take = c.live.iter().rev().find(|l| l.track == track && !l.peaks.is_empty() && (a - 0.001..b).contains(&l.start))?;
    peaks_wave(s, take.start, take.per, &take.peaks, x0, h, color)
}

/// Peaks `per` seconds apart from `start`, drawn across the lane for a parent at `x0`.
fn peaks_wave(s: &State, start: f64, per: f64, peaks: &[[f32; 2]], x0: f32, h: f32, color: Color) -> Option<El> {
    let end = start + peaks.len() as f64 * per;
    let total = span_w(s, start, end);
    let clock = wave_clock(&s.project.tempo, start, end);
    let start = pos_x(s, start);
    let lane = s.lives.lane_width.get();
    let (a, b) = ((-start).max(0.0), (lane - start).min(total));
    if b - a < 1.0 {
        return None;
    }
    let cols = ((b - a).round() as usize).clamp(2, 4096);
    let step = (b - a) / cols as f32;
    let index = |c: usize| {
        let fraction = ((a + c as f32 * step) / total) as f64;
        clock.as_ref().map_or(fraction * peaks.len() as f64, |time| time(fraction) / per) as usize
    };
    let peaks: Vec<[f32; 2]> = (0..cols)
        .map(|c| {
            let i0 = index(c);
            let i1 = index(c + 1).max(i0 + 1).min(peaks.len());
            peaks[i0.min(peaks.len() - 1)..i1].iter().fold([0.0f32; 2], |m, p| [m[0].min(p[0]), m[1].max(p[1])])
        })
        .collect();
    let w = b - a;
    let (mid, half) = (h / 2.0, h / 2.0 - 1.0);
    let y = |v: f32| mid - v.clamp(-1.0, 1.0) * half;
    let x = |i: usize| i as f32 * w / (cols - 1) as f32;
    let shape = Shape::new().triangles(strip(peaks.iter().enumerate().map(|(i, p)| (x(i), y(p[1]).min(y(p[0]) - 0.6), y(p[0])))), [color]).view_box(w, h);
    Some(exact(canvas(shape).absolute(start + a - x0, 0.0).size(w, h)))
}

/// A video or image item's pictures, tiled along the part of it between `a` and `b` points in.
fn thumbnails(strip: &crate::video::Strip, item: &Item, w: f32, (a, b): (f32, f32), h: f32, alpha: f32) -> El {
    let tile = (h * strip.info.aspect()).max(8.0);
    let first = (a / tile).floor() as i32;
    let last = ((b / tile).ceil() as i32).min(first + 400);
    el().key("thumbs").absolute(0.0, 0.0).w_full().h(h).opacity(alpha).children((first..last).filter_map(|k| {
        let x = k as f32 * tile;
        let secs = item.offset + ((x + tile * 0.5) / w) as f64 * item.length;
        Some(el().absolute(x, 0.0).size(tile, h).pixels(strip.at(secs)?))
    }))
}

// A centered follow scrolls the existing scene, then rebuilds it at a new
// origin. Keep labels in clip coordinates across both paths. Manual scrolling
// and inline renaming still keep text in reach on long clips.
fn clip_label_offset(s: &State, x: f32, w: f32, renaming: bool) -> f32 {
    if s.playing && s.settings.center_playhead && !renaming {
        0.0
    } else {
        (-x).clamp(0.0, (w - 54.0).max(0.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn item_el(s: &State, t: &Track, index: usize, info: &RowInfo, rows: &Rc<[TrackId]>, fades_now: (f64, f64), dragged: Option<&Dragged>) -> El {
    let item = &t.items[index];
    let id = item.id.0;
    let r = ItemRef { track: t.id, index };
    let tints = s.settings.tint;
    let color = track_rgb(item.tinted(t.color, tints.backgrounds));
    let tint = item.tinted(t.color, tints.peaks);
    let peak_tone = track_rgb(tint);
    let tint = tint.map_or(u32::MAX, |c| c.0);
    let selected = s.item_selected(r);
    let dragging = dragged.filter(|d| d.drag.item == r).map(|d| d.drag);
    let moved = dragged.and_then(|d| d.of(r));
    let (leaving, item) = match moved {
        Some((to, next)) => (to != t.id, next),
        None => (false, item),
    };
    let audible = info.audible;
    let layout = info.layout;
    // A virtual row can first appear midway through a live scroll.
    // Its clips must use the same origin as the rows already on screen.
    let x = pos_x(s, item.position) - s.lives.follow_offset.get()[0];
    let w = span_w(s, item.position, item.end()).max(6.0);
    let (y, h) = if layout.fixed > 0 { (5.0 + item.lane.min(layout.fixed as u16 - 1) as f32 * layout.fixed_h, layout.fixed_h - 4.0) } else { (5.0, layout.row_h - 10.0) };
    let name = item.take().map(|t| t.name.clone()).unwrap_or_default();
    let name = if item.takes.len() > 1 { format!("{name} · take {}/{}", item.active_take + 1, item.takes.len()) } else { name };
    let name = if item.audio_path().is_some() && item.rate != 1.0 { format!("{name} · {}", rate_text(item.rate)) } else { name };
    let name = if item.audio_path().is_some() && item.pitch != 0.0 { format!("{name} · {:+} st", item.pitch) } else { name };
    let live = audible && t.plays(item);
    let status = item.source_key().and_then(|path| s.media.status(&path));
    let wave_h = layout.wave_h;
    let inline = s.piano.inline == Some(item.id);
    let lane = s.lives.lane_width.get();
    let visible = ((-x).clamp(0.0, w), (lane + s.lives.follow_pad.get() - x).clamp(0.0, w));
    let body: El = if inline && item.notes().is_some() {
        super::piano::inline_view(s, r, item, w, super::piano::INLINE_BODY_H, color)
    } else if let Some(path) = item.image_path() {
        match s.thumbs.get(path) {
            Some(strip) => el().w_full().h(wave_h).child(thumbnails(&strip, item, w, visible, wave_h, if live { 1.0 } else { 0.4 })),
            None => row().grow(1.0).px(8.0).center_y().child(text("Loading…").font(TINY).color(TEXT_2())),
        }
    } else if let Some(c) = item.click_source() {
        let tone = if live { peak_tone.mix(fg(1.0), 0.35) } else { peak_tone.alpha(0.5) };
        let (a, b) = visible;
        let vw = (b - a).max(1.0);
        let key = (vw as i32, a as i32, w.to_bits(), wave_h as i32, item.position.to_bits(), item.offset.to_bits(), item.length.to_bits(), item.looped, tint, live, crate::clicks::key(c), tempo_key(&s.project.tempo));
        el().w_full().h(wave_h).child(memo(format!("clicks-{id}"), key, || canvas(crate::clicks::ticks(item, c, &s.project.tempo, (w, wave_h), (a, b), tone)).absolute(0.0, 0.0).size(w, wave_h)))
    } else if let Some(notes) = item.notes() {
        let tone = if live { peak_tone.mix(fg(1.0), 0.35) } else { peak_tone.alpha(0.5) };
        let key = (w.to_bits(), wave_h.to_bits(), item.offset.to_bits(), item.length.to_bits(), tint, live, (item.looped, item.midi_length().map(f64::to_bits)), notes.len(), notes.iter().map(|n| n.start.to_bits() ^ (n.pitch as u64) << 3 ^ n.length.to_bits() ^ u64::from(n.muted)).fold(0u64, |a, b| a.rotate_left(5) ^ b));
        let tempo = &s.project.tempo;
        // A MIDI take can span an entire song. Keep the canvas near the
        // viewport and reuse its note geometry until we cross a tile edge.
        let a = (visible.0 / 512.).floor() * 512.;
        let b = ((visible.1 / 512.).ceil() * 512.).min(w);
        let key = (key, tempo_key(tempo), item.position.to_bits(), item.source_tempo().map(|t| t.bpm.to_bits()), a.to_bits(), b.to_bits());
        el().w_full().h(wave_h).child(memo(format!("notes-{id}"), key, || {
            exact(canvas(mini_roll(item, tempo, w, wave_h, tone, (a, b))).absolute(a, 0.0).size((b - a).max(1.), wave_h))
        })).children(lyrics(item, tempo, w, wave_h, visible))
    } else {
        match status {
        Some(Status::Ready(clip)) => {
            // Cache clip-local columns across frames instead of resampling every
            // visible waveform at a new fractional offset on each scroll tick.
            let (a, b) = if s.playing && s.settings.center_playhead {
                const TILE: f32 = 128.0;
                ((visible.0 / TILE).floor() * TILE, ((visible.1 / TILE).ceil() * TILE).min(w))
            } else { visible };
            let span = (a as f64 / w as f64, b as f64 / w as f64);
            let vw = (b - a).max(1.0);
            let warp = item.warp();
            let period = item.loop_period(clip.secs());
            let zoom = s.peaks_zoom;
            let key = ((vw.to_bits(), wave_h.to_bits(), item.offset.to_bits(), item.length.to_bits(), span.0.to_bits(), span.1.to_bits(), tint, live, clip.frames(), warp.as_ref().map_or(0, |w| w.key())), item.channels.label(), clip.source_channels, period.map(f64::to_bits), zoom.to_bits());
            let tone = if live { peak_tone.mix(fg(1.0), 0.2) } else { peak_tone.alpha(0.5) };
            let thumbs = item.audio_path().filter(|p| daw_media::is_video(p)).and_then(|p| s.thumbs.get(p)).map(|strip| thumbnails(&strip, item, w, (a, b), wave_h, if live { 0.55 } else { 0.25 }));
            el().w_full().h(wave_h).children(thumbs).child(memo(format!("wave-{id}"), (key, item.position.to_bits(), tempo_key(&s.project.tempo)), || canvas(waveform(&s.project.tempo, item.position, &clip.peaks, clip.rate, clip.source_channels, (item.offset, item.length, item.channels), warp.as_ref(), span, (vw, wave_h), tone, period, zoom)).motion(Spring::NONE).absolute(a, 0.0).size(vw, wave_h)))
        }
        Some(Status::Failed(e)) => row().grow(1.0).px(8.0).center_y().child(text(format!("Missing: {e}")).font(TINY).color(REC()).truncate()),
        _ => match live_wave(s, t.id, Some((item.position, item.end())), x, wave_h, if live { peak_tone.mix(fg(1.0), 0.2) } else { peak_tone.alpha(0.5) }) {
            Some(wave) => el().w_full().h(wave_h).child(wave),
            None => {
                let path = item.source_key();
                let path = path.as_deref();
                let pct = path.and_then(|p| s.media.progress(p));
                let (a, b) = visible;
                let wave = path.and_then(|p| s.media.partial(p)).filter(|_| b - a >= 1.0).map(|(peaks, rate)| {
                    let span = (a as f64 / w as f64, b as f64 / w as f64);
                    canvas(waveform(&s.project.tempo, item.position, &peaks, rate, 1, (item.offset, item.length, item.channels), item.warp().as_ref(), span, (b - a, wave_h), if live { peak_tone.mix(fg(1.0), 0.2) } else { peak_tone.alpha(0.5) }, None, s.peaks_zoom)).absolute(a, 0.0).size(b - a, wave_h)
                });
                el().w_full().h(wave_h).children(wave).child(loading_badge(pct, a))
            }
        },
        }
    };
    let is_midi = item.notes().is_some();
    let lanes = (layout.takes > 0 && !inline).then(|| take_lanes(s, r, item, x, w, layout.lane_h, color, live));
    let body_h = if lanes.is_some() { layout.takes as f32 * layout.lane_h } else { wave_h };
    let body = lanes.unwrap_or(body);
    let fade_h = (h - BAR_H).max(1.0);
    let (fi, fo) = if dragging.is_some() { (item.fade_in, item.fade_out) } else { fades_now };
    let fi = span_w(s, item.position, item.position + fi).min(w);
    let fo = span_w(s, item.end() - fo, item.end()).min(w);
    // Viewport culling mounts and unmounts clips during zoom. Entry and exit
    // transitions here would briefly hide incoming clips and retain stale ones.
    let card = if s.playing && (32. ..=2048.).contains(&w) { col().cache_key(w.to_bits().into()) } else { col() };
    card.key(format!("item-{id}"))
        .live_offset(&s.lives.follow_offset)
        .motion(Spring::NONE)
        .absolute(x, y)
        .size(w, h)
        .radius(7.0)
        .clip_rounded(7.0)
        .fill(color.alpha(if live { 0.22 } else { 0.08 }))
        .border(if selected { 1.5 } else { 1.0 }, if selected { fg(0.9) } else { color.alpha(if live { 0.6 } else { 0.3 }) })
        .opacity(if leaving { 0.3 } else if moved.is_some() { 0.85 } else { 1.0 })
        .cursor(if dragging.is_some_and(|d| d.mode == DragMode::Move) { Cursor::Grabbing } else { Cursor::Default })
        .role("button")
        .hover_group_pointer()
        .label(format!("{name}: drag to move, right click for options"))
        .child(
            row()
                .w_full()
                .h(BAR_H)
                .pl(if w < 54. && s.renaming_item != Some(r) { 5. } else { 14. + clip_label_offset(s, x, w, s.renaming_item == Some(r)) })
                .pr(8.0)
                .gap(6.0)
                .center_y()
                .fill(color.alpha(if live { 0.85 } else { 0.35 }))
                .child(if s.renaming_item == Some(r) {
                    kit::field::rename(kit::field::inline_small("rename-item", &s.rename, |s: &mut State| &mut s.rename), |s: &mut State| s.finish_item_rename(), |s: &mut State| s.renaming_item = None)
                } else if w < 32. || (w < 54. && name.chars().count() > 4) {
                    el()
                } else {
                    text(name).font(TINY).color(INK()).truncate()
                })
                .children(item.muted.then(|| text("M").font(TINY).color(INK()))),
        )
        .children(s.settings.clip_shine.filter(|&n| n > 0).map(|n| {
            let alpha = n.min(100) as f32 * if live { 0.0024 } else { 0.0009 };
            el().absolute(0.0, BAR_H).size(w, fade_h * 0.48).gradient(Color::WHITE.alpha(alpha), Color::WHITE.alpha(alpha * 0.12))
        }))
        .child(body)
        .children(loop_notches(s, item, w, h))
        .children(crate::correction::labels(s, r, item, x, body_h, BAR_H, |at| span_w(s, item.position, at)))
        .children(stretch_rates(s, item, w))
        .children(stretch_markers(s, r, item, w, body_h, rows))
        .children(take_markers(s, r, item, w, h, rows))
        .children(snap_offset_mark(s, item, w, h))
        .children(transient_marks(s, item, w, h))
        .children(s.timing_handles(item, x, w, BAR_H, body_h))
        .child(fades(item, (fi, fo), w, fade_h, color))
        .child(edge(r, DragMode::TrimStart, 0.0, h, rows))
        .child(edge(r, DragMode::TrimEnd, (w - EDGE).max(0.0), h, rows))
        .children((w >= 30.0).then(|| fade_handle(r, DragMode::FadeIn, item.fade_shapes()[0], fi, w, fade_h, dragging.is_some_and(|d| d.mode == DragMode::FadeIn), rows)).into_iter().flatten())
        .children((w >= 30.0).then(|| fade_handle(r, DragMode::FadeOut, item.fade_shapes()[1], w - fo, w, fade_h, dragging.is_some_and(|d| d.mode == DragMode::FadeOut), rows)).into_iter().flatten())
        .children((w >= 30.0).then(|| xfade_handle(s, t, index, item, dragged, fade_h, rows)).flatten())
        .on_drag(drag_handler(r, DragMode::Move, rows.clone()))
        .on_double_press(move |s: &mut State, tx: &mut Tx| match mouse::act_for(&s.settings, "item-double", tx.mods()) {
            Act::Open => {
                s.item = Some(r);
                if is_midi {
                    s.show_dock(crate::app::Dock::Midi);
                } else {
                    s.open_item_props(r);
                }
            }
            Act::SelectionToItem => {
                if let Some(i) = s.item(r) {
                    let span = (i.position, i.end());
                    s.set_selection(Some(span));
                }
            }
            Act::OpenExternal => s.open_external(r, tx),
            Act::TakeList => take_list(s, r, tx),
            Act::CompList => comp_list(s, r, tx),
            _ => {}
        })
        .on_secondary_press(move |s: &mut State, at, tx| item_menu(s, r, at, tx))
}

/// Every take of an item in an even lane of its own in place of its waveform, the playing one
/// lit. Pressing a lane plays that take for this piece; dragging across lanes plays the take
/// for that stretch of the track, splitting items at its edges.
#[allow(clippy::too_many_arguments)]
fn take_lanes(s: &State, r: ItemRef, item: &Item, x: f32, w: f32, lane_h: f32, color: Color, live: bool) -> El {
    let lane = s.lives.lane_width.get();
    let (a, b) = ((-x).clamp(0.0, w), (lane - x).clamp(0.0, w));
    let vw = (b - a).max(1.0);
    let span = (a as f64 / w as f64, b as f64 / w as f64);
    col().w_full().children(item.takes.iter().enumerate().map(|(k, take)| {
        let active = k == item.active_take;
        let tone = if active && live { color.mix(fg(1.0), 0.25) } else { color.alpha(0.3) };
        let mut strip = el().w_full().h(lane_h).fill(if active { color.alpha(0.2) } else { INK().alpha(0.25) }).border(1.0, if active { color.alpha(0.7) } else { fg(0.04) });
        if let daw_core::Source::Audio { path, .. } = &take.source
            && let Some(Status::Ready(clip)) = s.media.status(path)
            && lane_h >= 6.0
        {
            let (offset, mode, warp) = item.take_view(k);
            let period = item.looped.then(|| warp.as_ref().map_or(clip.secs(), |w| w.pos_at(clip.secs()))).filter(|p| *p > 1e-6);
            let zoom = s.peaks_zoom;
            let key = ((vw.to_bits(), lane_h.to_bits(), offset.to_bits(), item.length.to_bits(), span.0.to_bits(), span.1.to_bits(), active, live, clip.frames(), warp.as_ref().map_or(0, |w| w.key())), mode.label(), clip.source_channels, period.map(f64::to_bits), zoom.to_bits());
            strip = strip.child(memo(format!("lane-{}-{k}", item.id.0), (key, item.position.to_bits(), tempo_key(&s.project.tempo)), || canvas(waveform(&s.project.tempo, item.position, &clip.peaks, clip.rate, clip.source_channels, (offset, item.length, mode), warp.as_ref(), span, (vw, lane_h), tone, period, zoom)).motion(Spring::NONE).absolute(a, 0.0).size(vw, lane_h)));
        }
        if let Some(moves) = s.timing_moves(item, k) {
            let mut marks = Shape::new();
            for (from, to, held) in moves {
                let start = span_w(s, item.position, from) - a;
                let goal = span_w(s, item.position, to) - a;
                if start.max(goal) < 0.0 || start.min(goal) > vw { continue }
                marks = marks.rect([start, 0.0, 1.0, lane_h], AMBER())
                    .rect([goal, 0.0, 1.5, lane_h], if held { AMBER() } else { TEAL() });
            }
            strip = strip.child(canvas(marks.view_box(vw, lane_h)).motion(Spring::NONE).absolute(a, 0.0).size(vw, lane_h));
        }
        strip = strip.child(text(format!("{}", k + 1)).font(TINY).color(if active { TEXT() } else { FAINT() }).absolute(clip_label_offset(s, x, w, false) + 4.0, 0.0));
        strip
            .role("button")
            .label(format!("Take {}: {}, drag across to comp", k + 1, take.name))
            .cursor(Cursor::Crosshair)
            .on_drag(move |s: &mut State, d: &mut Drag, _| swipe(s, r, k, x, d))
    }))
}


/// Swiping across take `take`'s lane from an item at `x` in the lane.
fn swipe(s: &mut State, r: ItemRef, take: usize, x: f32, d: &mut Drag) {
    let (from, to) = (secs_at(s, x + d.x - d.dx), secs_at(s, x + d.x));
    match d.phase {
        Phase::Down => {
            s.item = Some(r);
            s.selected = Some(r.track);
        }
        Phase::Move if d.dx.abs() > 3.0 => s.swipe = Some(crate::app::Swipe { track: r.track, take, span: (from.min(to), from.max(to)) }),
        Phase::Move => {}
        Phase::Up => {
            let swept = s.swipe.take();
            if d.cancelled() {
                return;
            }
            match swept {
                Some(w) if w.span.1 > w.span.0 => {
                    if let Some(e) = Edit::comp_span(&s.project, r.track, take, w.span) {
                        s.edit("Comp", e);
                    }
                }
                _ => {
                    if let Some(e) = Edit::comp(&s.project, r.track, r.index, take, (0.0, 0.0)) {
                        s.edit("Comp", e);
                    }
                }
            }
        }
    }
}

/// A MIDI item's notes squeezed into its body, spread over the pitches it uses.
/// A key that changes whenever the tempo map does, for memoized drawing.
pub fn tempo_key(t: &daw_core::Tempo) -> u64 {
    let mut h = t.bpm.to_bits() ^ (t.num as u64) << 40 ^ (t.den as u64) << 48 ^ t.shape as u64;
    for p in &t.changes {
        h = h.rotate_left(7) ^ p.at.to_bits() ^ p.value.to_bits().rotate_left(3) ^ p.shape as u64 ^ p.tension.to_bits();
    }
    for s in &t.signatures {
        h = h.rotate_left(5) ^ s.at.to_bits() ^ (s.num as u64) << 8 ^ s.den as u64;
    }
    h
}

/// A MIDI item's lyrics along its bottom, each where it's sung, those in view.
fn lyrics(item: &Item, tempo: &daw_core::Tempo, w: f32, h: f32, (a, b): (f32, f32)) -> Vec<El> {
    let lyric = |e: &daw_core::midi_text::TextEvent| e.kind == daw_core::midi_text::TextKind::Lyric;
    if h < 24.0 || !item.text().iter().any(lyric) {
        return Vec::new();
    }
    let (b0, b1) = (tempo.to_bars(item.position), tempo.to_bars(item.end()));
    let clock = item.note_clock(tempo);
    let x = |qn: f64| ((tempo.to_bars(clock.secs(qn)) - b0) / (b1 - b0).max(1e-9) * w as f64) as f32;
    let played = item.played_text(tempo);
    played
        .iter()
        .enumerate()
        .filter(|(_, e)| lyric(e))
        .map(|(k, e)| (k, x(e.beat), e))
        .filter(|(_, x, _)| *x >= a - 60.0 && *x < b)
        .map(|(k, x, e)| text(e.text.trim_start_matches('/').to_string()).key(format!("lyric-{k}")).font(TINY).color(TEXT()).absolute(x.max(0.0), h - 13.0))
        .collect()
}

fn mini_roll(item: &Item, tempo: &daw_core::Tempo, w: f32, h: f32, color: Color, (left, right): (f32, f32)) -> Shape {
    let width = (right - left).max(1.);
    let played = item.played_notes(tempo);
    let notes = played.as_ref();
    let mut sh = Shape::new();
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
    if notes.is_empty() {
        return sh.view_box(width, h);
    }
    let span = (hi.saturating_sub(lo) as f32 + 1.0).max(12.0);
    let row = ((h - 6.0).max(0.) / span).min(6.0);
    let mid = (lo as f32 + hi as f32) / 2.0;
    let (b0, b1) = (tempo.to_bars(item.position), tempo.to_bars(item.end()));
    let clock = item.note_clock(tempo);
    let x = |qn: f64| ((tempo.to_bars(clock.secs(qn)) - b0) / (b1 - b0).max(1e-9) * w as f64 - left as f64) as f32;
    for n in notes {
        let (x0, x1) = (x(n.start), x(n.start + n.length));
        if x1 <= 0.0 || x0 >= width {
            continue;
        }
        let y = h / 2.0 - (n.pitch as f32 - mid) * row - row / 2.0;
        sh = sh.rect([x0.max(0.0), y, (x1.min(width) - x0.max(0.0)).max(1.5), (row - 0.5).max(1.0)], if n.muted { color.alpha(0.3) } else { color });
    }
    sh.view_box(width, h)
}

/// Where in an item `w` wide its looped source starts over, in view: the loop notches.
pub fn notch_xs(s: &State, item: &Item, w: f32) -> Vec<f32> {
    if !item.looped {
        return Vec::new();
    }
    let secs = item.source_key().and_then(|p| s.media.get(&p)).map(|c| c.secs());
    let (x0, lane) = (pos_x(s, item.position), s.lives.lane_width.get());
    let span = item.length.max(1e-9);
    item.loop_points(&s.project.tempo, secs).into_iter().map(|t| ((t - item.position) / span) as f32 * w).filter(|x| x0 + x >= -2.0 && x0 + x <= lane + 2.0).collect()
}

/// Mark the top and bottom of the item wherever its looped source starts over.
fn loop_notches(s: &State, item: &Item, w: f32, h: f32) -> Option<El> {
    let xs = notch_xs(s, item, w);
    if xs.is_empty() {
        return None;
    }
    let mut sh = Shape::new();
    for x in xs {
        sh = sh.fill_path(&rune_ui::Path::new().polygon(vec![[x - 4.0, BAR_H], [x + 4.0, BAR_H], [x, BAR_H + 5.0]]).close(), fg(0.75));
        sh = sh.fill_path(&rune_ui::Path::new().polygon(vec![[x - 4.0, h], [x + 4.0, h], [x, h - 5.0]]).close(), fg(0.75));
        sh = sh.rect([x - 0.5, BAR_H, 1.0, h - BAR_H], fg(0.12));
    }
    Some(canvas(sh.view_box(w, h)).key("loop-notches").absolute(0.0, 0.0).size(w, h))
}

const EDGE: f32 = 6.0;

/// Height of an item's name bar, above its waveform.
const BAR_H: f32 = 18.0;

/// Points along a fade's curve over an item `h` tall, from its silent end at the item's edge
/// `from` to full level `len` points in, `dir` the way in.
fn fade_curve(shape: daw_core::Fade, from: f32, dir: f32, len: f32, h: f32, steps: usize) -> impl Iterator<Item = [f32; 2]> {
    (0..=steps).map(move |k| {
        let t = k as f32 / steps as f32;
        [from + dir * len * t, h * (1.0 - shape.gain(t))]
    })
}

/// Draw and hit-test fades in waveform coordinates below the item title.
fn fades(item: &Item, (fi, fo): (f32, f32), w: f32, h: f32, color: Color) -> El {
    let shade = INK().alpha(0.45);
    let line = color.mix(fg(1.0), 0.6);
    let mut shape = Shape::new();
    let [fade_in_shape, fade_out_shape] = item.fade_shapes();
    for (len, from, dir, s) in [(fi, 0.0, 1.0, fade_in_shape), (fo, w, -1.0, fade_out_shape)] {
        if len <= 1.0 {
            continue;
        }
        let edge: Vec<[f32; 2]> = fade_curve(s, from, dir, len, h, 32).collect();
        let mut area = edge.clone();
        area.push([from, 0.0]);
        shape = shape.fill_path(&Path::new().polygon(area).close(), shade).stroke(edge, 1.5, line);
    }
    canvas(shape.view_box(w.max(1.0), h)).key("fades").absolute(0.0, BAR_H).size(w.max(1.0), h)
}

/// Fade hit zones include the handle at the waveform's top where
/// the fade meets full level (its top corner when there's no fade), shown while the item is
/// hovered or the fade is dragged, and the fade's curve itself. Drag either to change the fade,
/// right click for its shape.
#[allow(clippy::too_many_arguments)]
fn fade_handle(r: ItemRef, mode: DragMode, shape: daw_core::Fade, at: f32, w: f32, h: f32, shown: bool, rows: &Rc<[TrackId]>) -> Vec<El> {
    const HIT: f32 = 12.0;
    const DOT: f32 = 7.0;
    const STEP: f32 = 8.0;
    let out = mode == DragMode::FadeOut;
    let name = if out { "out" } else { "in" };
    let grab = move |e: El, rows: &Rc<[TrackId]>| {
        e.cursor(Cursor::ResizeEw)
            .on_drag(drag_handler(r, mode, rows.clone()))
            .on_double_press(move |s: &mut State, tx: &mut Tx| match mouse::act_for(&s.settings, "fade-double", tx.mods()) {
                Act::FadeProps => s.open_item_props(r),
                Act::XfadeEditor => s.open_crossfade_editor(r, out),
                _ => {}
            })
            .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| fade_menu(s, r, out, at, tx))
    };
    let x = at.clamp(HIT / 2.0, (w - HIT / 2.0).max(HIT / 2.0));
    let dot = el().absolute((HIT - DOT) / 2.0, 1.0).size(DOT, DOT).radius(2.0).fill(fg(0.9)).border(1.0, INK().alpha(0.6));
    let dot = if shown { dot } else { dot.group_opacity(0.0, 1.0) };
    let handle = el()
        .key(format!("fade-{name}"))
        .absolute(x - HIT / 2.0, BAR_H)
        .size(HIT, HIT.min(h))
        .role("slider")
        .label(if out { "Fade out: drag to change, double click for the crossfade editor, right click for its shape and length" } else { "Fade in: drag to change, double click for the crossfade editor, right click for its shape and length" })
        .child(dot);
    let len = if out { w - at } else { at };
    let (from, dir) = if out { (w, -1.0) } else { (0.0, 1.0) };
    let steps = (len / STEP).floor().clamp(0.0, 48.0) as usize;
    let curve = fade_curve(shape, from, dir, len, h, steps.max(1))
        .enumerate()
        .filter(|(_, [px, py])| steps > 1 && (px - from).abs() > EDGE + 2.0 && ((px - at).abs() > HIT / 2.0 || *py > HIT))
        .map(|(k, [px, py])| grab(el().key(format!("fade-{name}-curve-{k}")).absolute(px - STEP / 2.0, BAR_H + (py - STEP / 2.0).clamp(0.0, (h - STEP).max(0.0))).size(STEP, STEP.min(h)), rows));
    curve.chain(std::iter::once(grab(handle, rows))).collect()
}

/// The edit cursor handle being dragged to jog or scrub.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jog {
    /// How the stopped transport follows the mouse, for a scrub or a looped jog.
    pub scrub: Option<daw_engine::ScrubMode>,
}

/// Start, follow or end what a drag moving the edit cursor to `at` does with `act`, as
/// Jog and scrub behavior. During playback a jog moves playback to the drag position. Stopped or
/// paused, a jog or scrub plays at the mouse's speed, either way, and stays put when the mouse
/// does, and a looped jog or scrub repeats a short segment where the mouse is. Anything else
/// just moves the cursor.
pub(super) fn heard_drag(s: &mut State, act: Act, phase: Phase, at: f64) {
    use daw_engine::ScrubMode;
    match phase {
        Phase::Down => {
            let scrub = match act {
                _ if s.playing => None,
                Act::Jog | Act::Scrub => Some(ScrubMode::Scrub),
                Act::JogLooped => Some(ScrubMode::JogLooped),
                Act::ScrubLooped => Some(ScrubMode::ScrubLooped),
                _ => None,
            };
            s.jog = matches!(act, Act::Jog | Act::Scrub | Act::JogLooped | Act::ScrubLooped).then_some(Jog { scrub });
            heard_drag(s, act, Phase::Move, at);
        }
        Phase::Move => match s.jog.and_then(|j| j.scrub) {
            Some(mode) => s.scrub_to(Some((at, mode))),
            None => s.seek(at),
        },
        Phase::Up => {
            if s.jog.take().is_some_and(|j| j.scrub.is_some()) {
                s.scrub_to(None);
            }
        }
    }
}

/// Drag the edit cursor handle using the modifiers in [`heard_drag`].
fn cursor_handle_drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    let act = mouse::act_for(&s.settings, "cursor-handle", tx.mods());
    match d.phase {
        Phase::Down => {
            s.scrub = Some(s.lives.playhead.get()[0]);
            let at = s.cursor;
            heard_drag(s, act, Phase::Down, at);
        }
        Phase::Move => {
            if let Some(x0) = s.scrub {
                let lane = s.lives.lane_width.get();
                let x = (x0 + d.dx).clamp(0.0, lane);
                let at = if s.jog.is_some_and(|j| j.scrub.is_some()) { secs_free(s, x) } else { secs_at(s, x) };
                heard_drag(s, act, Phase::Move, at);
            }
        }
        Phase::Up => {
            s.scrub = None;
            heard_drag(s, act, Phase::Up, s.cursor);
        }
    }
}

/// A right or middle button drag in track `id`'s lane uses the configured
/// mouse modifiers for a selection or zoom marquee, a time selection, a razor area, a
/// hand scroll, or a jog or scrub. A middle click moves the edit cursor; a right click still
/// opens the lane's menu.
pub(crate) fn button_drag(s: &mut State, id: TrackId, rows: &[TrackId], d: &Drag, tx: &mut Tx) {
    let middle = tx.button() == rune_ui::PointerButton::Middle;
    let moved = d.dx.abs() > 3.0 || d.dy.abs() > 3.0;
    let x0 = d.x - d.dx;
    match (d.phase, s.button_drag) {
        (Phase::Down, _) => {
            let act = mouse::act_for(&s.settings, if middle { "arrange-middle" } else { "arrange-right" }, tx.mods());
            s.button_drag = Some(ButtonDrag::Pressed { act, view: s.view, bars: s.bars, rows_y: s.lives.rows_y.get(), middle });
        }
        (Phase::Move, Some(ButtonDrag::Pressed { act, view, bars, rows_y, .. })) if moved => {
            s.button_drag = Some(match act {
                Act::MarqueeItems | Act::MarqueeItemsAdd | Act::MarqueeToggle | Act::MarqueeTime | Act::MarqueeTimeFree | Act::MarqueeZoom => {
                    let from = (id, secs_free(s, x0));
                    ButtonDrag::Marquee { act, from, to: from }
                }
                Act::SelectTime => {
                    let anchor = secs_at(s, x0);
                    s.time_drag = Some(crate::app::TimeDrag { anchor, x: x0, moved: true, last: None, shift: None });
                    ButtonDrag::Time
                }
                Act::Razor | Act::RazorAdd => {
                    razor_start(s, id, x0, d.start_y, act == Act::RazorAdd);
                    ButtonDrag::Razor
                }
                Act::HandScroll => ButtonDrag::Hand { view, bars, rows_y, zoom: false, vertical: true },
                Act::CompArea | Act::CompAreaFree => {
                    let Some(lane) = lane_under(s, id, d.start_y) else {
                        s.notice = Some("Comp areas are made on a track's fixed lanes: Track > Lanes".into());
                        s.button_drag = None;
                        return;
                    };
                    let at = if act.free() { secs_free(s, x0) } else { secs_at(s, x0) };
                    s.lane_swipe = Some((id, lane, (at, at)));
                    ButtonDrag::Comp { free: act.free() }
                }
                Act::Jog | Act::Scrub | Act::JogLooped | Act::ScrubLooped | Act::CursorOnly => {
                    let at = if act == Act::Jog { secs_at(s, x0) } else { secs_free(s, x0) };
                    heard_drag(s, act, Phase::Down, at);
                    ButtonDrag::Heard
                }
                _ => return,
            });
            button_drag(s, id, rows, d, tx);
        }
        (Phase::Move, Some(ButtonDrag::Marquee { act, from, .. })) => {
            let (track, _) = track_at(s, rows, id, d.start_y + d.dy);
            s.button_drag = Some(ButtonDrag::Marquee { act, from, to: (track, secs_free(s, d.x)) });
        }
        (Phase::Move, Some(ButtonDrag::Time)) => {
            if let Some(t) = &mut s.time_drag {
                t.x = d.x;
            }
            stretch_selection(s);
        }
        (Phase::Move, Some(ButtonDrag::Comp { free })) => {
            let (a, b) = (if free { secs_free(s, x0) } else { secs_at(s, x0) }, if free { secs_free(s, d.x) } else { secs_at(s, d.x) });
            if let Some(w) = s.lane_swipe.as_mut() {
                w.2 = (a.min(b), a.max(b));
            }
        }
        (Phase::Move, Some(ButtonDrag::Razor)) => {
            let (to, y) = track_at(s, rows, id, d.start_y + d.dy);
            razor_to(s, to, d.x, y);
        }
        (Phase::Move, Some(ButtonDrag::Hand { .. })) => hand_scroll(s, d, tx),
        (Phase::Move, Some(ButtonDrag::Heard)) => {
            let at = if s.jog.is_some_and(|j| j.scrub.is_some()) { secs_free(s, d.x) } else { secs_at(s, d.x) };
            heard_drag(s, Act::None, Phase::Move, at);
        }
        (Phase::Up, drag) => {
            s.button_drag = None;
            match drag {
                Some(ButtonDrag::Marquee { act, from, to }) if !d.cancelled() => marquee(s, act, from, to, tx),
                Some(ButtonDrag::Time) => {
                    s.time_drag = None;
                    let range = s.selection;
                    s.set_selection(range);
                }
                Some(ButtonDrag::Razor) => s.razor_drag = None,
                Some(ButtonDrag::Comp { .. }) => {
                    if let Some((track, lane, span)) = s.lane_swipe.take().filter(|_| !d.cancelled()) {
                        if s.project.track(track).and_then(|t| t.comp_area(lane, span)).is_none() {
                            s.notice = Some("Drag across a source lane, not the comp lane, to make a comp area".into());
                        }
                        s.comp_swipe(track, lane, span);
                    }
                }
                Some(ButtonDrag::Heard) => heard_drag(s, Act::None, Phase::Up, s.cursor),
                Some(ButtonDrag::Pressed { middle: true, .. }) if !moved && !d.cancelled() => match mouse::act_for(&s.settings, "arrange-middle-click", tx.mods()) {
                    Act::CursorFree => s.click_seek(secs_free(s, d.x), Clicked::Tracks),
                    Act::Cursor => s.click_seek(secs_at(s, d.x), Clicked::Tracks),
                    Act::ZoomPrev => {
                        s.restore_zoom(true, false);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        _ => {}
    }
}

/// Fit tracks `a` through `b` in the arrange view for a marquee zoom.
/// Return the resulting vertical offset of the first track.
fn fit_rows(s: &mut State, a: TrackId, b: TrackId) -> Option<f32> {
    let rows = crate::views::shown(&s.project);
    let (i, j) = (rows.iter().position(|&t| t == a)?, rows.iter().position(|&t| t == b)?);
    let (i, j) = (i.min(j), i.max(j));
    let n = (j - i + 1) as f32;
    let room = s.lives.rows_h.get();
    if room <= 1.0 {
        return None;
    }
    let extra: f32 = rows[i..=j].iter().filter_map(|&t| s.project.track(t)).map(|t| RowLayout::of(s, t).track_h - base_h(t)).sum();
    let each = ((room - extra) / n).clamp(daw_core::project::MIN_TRACK_H, daw_core::project::MAX_TRACK_H);
    let steps: Vec<Edit> = rows[i..=j].iter().map(|&id| Edit::Height { id, height: Some(each) }).collect();
    if Edit::Batch(steps).apply(&mut s.project).is_ok() {
        s.sync();
    }
    Some(heights(s, &rows)[..i].iter().sum())
}

/// The items a marquee from `from` to `to` covers: on the shown tracks between, overlapping
/// its time.
fn marquee_items(s: &State, from: (TrackId, f64), to: (TrackId, f64)) -> Vec<daw_core::ItemId> {
    let rows = crate::views::shown(&s.project);
    let (Some(i), Some(j)) = (rows.iter().position(|&t| t == from.0), rows.iter().position(|&t| t == to.0)) else { return Vec::new() };
    let (a, b) = (from.1.min(to.1), from.1.max(to.1));
    rows[i.min(j)..=i.max(j)].iter().filter_map(|&t| s.project.track(t)).flat_map(|t| t.items.iter().filter(|it| it.position < b && it.end() > a).map(|it| it.id)).collect()
}

/// Finish a marquee as `act` says: pick the items in it, add them, toggle them, pick them and
/// select its time, or zoom to its box.
fn marquee(s: &mut State, act: Act, from: (TrackId, f64), to: (TrackId, f64), tx: &mut Tx) {
    let (a, b) = (from.1.min(to.1), from.1.max(to.1));
    if act == Act::MarqueeZoom {
        if b - a > 1e-6 {
            s.note_zoom();
            s.zooms.part();
            let t = &s.project.tempo;
            let (x, y) = (t.to_bars(a), t.to_bars(b));
            s.show_bars(x, y - x);
            s.zooms.part();
            if let Some(y) = fit_rows(s, from.0, to.0) {
                tx.scroll_to_y("rows", y);
            }
        }
        return;
    }
    let hit = marquee_items(s, from, to);
    let had: Vec<daw_core::ItemId> = s.selected_items().into_iter().filter_map(|r| s.item(r).map(|i| i.id)).collect();
    let ids: Vec<daw_core::ItemId> = match act {
        Act::MarqueeItemsAdd => had.iter().copied().chain(hit.iter().copied().filter(|id| !had.contains(id))).collect(),
        Act::MarqueeToggle => had.iter().copied().filter(|id| !hit.contains(id)).chain(hit.iter().copied().filter(|id| !had.contains(id))).collect(),
        _ => hit,
    };
    if ids.is_empty() {
        s.deselect_items();
    } else {
        s.pick_items(&ids);
    }
    if matches!(act, Act::MarqueeTime | Act::MarqueeTimeFree) && b - a > 1e-6 {
        let range = if act.free() { (a, b) } else { (snap(s, a), snap(s, b)) };
        s.set_selection(Some(range));
    }
}

/// Double-click to list the item's takes and select
/// which plays. The current take has a check mark.
fn take_list(s: &mut State, r: ItemRef, tx: &mut Tx) {
    let Some(item) = s.item(r) else { return };
    let menu = PopupMenu::picker(item.takes.iter().enumerate().map(|(k, t)| (format!("take-{k}"), format!("{} {}", k + 1, t.name))), &format!("take-{}", item.active_take));
    let at = tx.press_point().map_or_else(|| rune_ui::PopupAnchor::from(format!("item-{}", item.id.0)), |p| p.window().into());
    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
        if let Some(k) = picked.and_then(|p| p.strip_prefix("take-")).and_then(|k| k.parse().ok()) {
            s.set_take(r, k);
        }
    });
}

/// Ctrl+Alt double-click to choose a single lane to play.
/// The list marks the comp lane and checks currently playing lanes.
fn comp_list(s: &mut State, r: ItemRef, tx: &mut Tx) {
    let Some(lanes) = s.project.track(r.track).and_then(|t| t.fixed_lanes.as_ref()) else {
        s.notice = Some("The track has no comps: turn on fixed item lanes to comp takes".into());
        return;
    };
    let comp = lanes.comp_lane;
    let menu = lanes.lanes.iter().enumerate().fold(PopupMenu::new(), |m, (k, l)| {
        let name = if l.name.is_empty() { format!("Lane {}", k + 1) } else { l.name.clone() };
        let name = if comp == Some(k as u16) { format!("{name} (comp)") } else { name };
        m.item(PopupItem::new(format!("comp-{k}"), name).checked(l.plays))
    });
    let at = tx.press_point().map_or_else(|| rune_ui::PopupAnchor::from(format!("item-{}", s.item(r).map_or(0, |i| i.id.0))), |p| p.window().into());
    tx.popup_menu(menu, at, move |s: &mut State, picked, _| {
        if let Some(k) = picked.and_then(|p| p.strip_prefix("comp-")).and_then(|k| k.parse().ok()) {
            s.play_fixed_lane(r.track, k, false);
        }
    });
}

/// Fade lengths the fade menu offers, in milliseconds.
const FADE_PRESETS: [u32; 6] = [10, 50, 100, 250, 500, 1000];

/// A fade's right click menu: its shape, then lengths, the crossfade editor and
/// removing it. On a crossfade each choice changes both fades.
pub fn fade_menu_for(s: &State, r: ItemRef, out: bool) -> PopupMenu {
    let Some(item) = s.item(r) else { return PopupMenu::new() };
    let (current, len) = if out { (item.fade_out_shape, item.fade_out) } else { (item.fade_in_shape, item.fade_in) };
    let paired = s.crossfade_partner(r, out).is_some();
    let lengths = FADE_PRESETS.into_iter().fold(PopupMenu::new(), |m, ms| m.item(PopupItem::new(format!("fade-len-{ms}"), if ms >= 1000 { format!("{} s", ms / 1000) } else { format!("{ms} ms") }).checked((len * 1000.0 - ms as f64).abs() < 0.5)));
    PopupMenu::picker(daw_core::FadeShape::ALL.map(|f| (f.id().to_string(), f.label().to_string())), current.id())
        .separator()
        .submenu(if paired { "Crossfade length" } else { "Fade length" }, lengths)
        .item(PopupItem::new("fade-editor", "Crossfade editor…"))
        .item(PopupItem::new("fade-reset", "Reset to default crossfade").enabled(paired))
        .separator()
        .item(PopupItem::new("fade-delete", if paired { "Remove crossfade" } else { "Remove fade" }).enabled(len > 0.0 || paired))
}

/// Do what was picked from [`fade_menu_for`].
pub fn fade_menu_pick(s: &mut State, r: ItemRef, out: bool, picked: &str) {
    match picked {
        "fade-editor" => s.open_crossfade_editor(r, out),
        "fade-reset" => s.reset_crossfade(r, out),
        "fade-delete" => s.delete_fades(r, out),
        p => {
            if let Some(ms) = p.strip_prefix("fade-len-").and_then(|m| m.parse::<f64>().ok()) {
                s.set_fade_length(r, out, ms / 1000.0);
            } else if let Some(shape) = daw_core::FadeShape::ALL.into_iter().find(|f| f.id() == p) {
                s.set_fades_shape(r, out, shape);
            }
        }
    }
}

fn fade_menu(s: &mut State, r: ItemRef, out: bool, at: rune_ui::PointerPress, tx: &mut Tx) {
    let menu = fade_menu_for(s, r, out);
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| {
        if let Some(p) = picked {
            fade_menu_pick(s, r, out, p);
        }
    });
}

/// The diamond where item `index`'s fade in crosses the fade out of the item before it, at
/// the curves' intersection. Drag to move both fades (Ctrl to resize them
/// around it, Alt to bend them), click with Ctrl for the next shape, double click for the
/// crossfade editor.
#[allow(clippy::too_many_arguments)]
fn xfade_handle(s: &State, t: &Track, index: usize, right: &Item, dragged: Option<&Dragged>, h: f32, rows: &Rc<[TrackId]>) -> Option<El> {
    const D: f32 = 12.0;
    let k = t.crossfade_partner(index, false)?;
    let r = ItemRef { track: t.id, index };
    let left = dragged.and_then(|d| d.of(ItemRef { track: t.id, index: k })).map_or(&t.items[k], |m| m.1);
    let (a, b) = (right.position, left.end());
    if b <= a {
        return None;
    }
    let auto = s.project.auto_crossfade;
    let heard = |own: f64| if auto { own.max(b - a) } else { own };
    let (fi, fo) = (heard(right.fade_in), heard(left.fade_out));
    let (fin, fout) = (right.fade_shapes()[0], left.fade_shapes()[1]);
    let level = |f: daw_core::Fade, x: f64, over: f64| if over > 0.0 && x < over { f.gain((x / over) as f32) } else { 1.0 };
    let gap = |x: f64| (level(fin, x - a, fi) - level(fout, b - x, fo)).abs();
    let at = (0..=32).map(|n| a + (b - a) * n as f64 / 32.0).min_by(|&p, &q| gap(p).total_cmp(&gap(q)))?;
    let x = pos_x(s, at) - pos_x(s, right.position);
    let y = h * (1.0 - level(fin, at - a, fi));
    let held = s.item_drag.is_some_and(|d| d.item == r && d.mode == DragMode::Xfade);
    let corners = [[D / 2.0, 1.0], [D - 1.0, D / 2.0], [D / 2.0, D - 1.0], [1.0, D / 2.0]];
    let diamond = Shape::new().fill(corners.to_vec(), fg(0.9)).stroke(corners.iter().chain(&corners[..1]).copied().collect::<Vec<_>>(), 1.0, INK().alpha(0.6));
    let face = canvas(diamond.view_box(D, D)).absolute(0.0, 0.0).size(D, D);
    Some(
        el().key(format!("xfade-{}", right.id.0))
            .absolute(x - D / 2.0, BAR_H + (y - D / 2.0).clamp(0.0, (h - D).max(0.0)))
            .size(D, D)
            .role("slider")
            .label("Crossfade: drag to move both fades, Ctrl drag to resize them, Alt drag to bend them, double click for the crossfade editor, right click for its shape")
            .cursor(Cursor::ResizeEw)
            .child(if held { face } else { face.group_opacity(0.0, 1.0) })
            .on_drag(drag_handler(r, DragMode::Xfade, rows.clone()))
            .on_double_press(move |s: &mut State, tx: &mut Tx| match mouse::act_for(&s.settings, "xfade-double", tx.mods()) {
                Act::XfadeEditor => s.open_crossfade_editor(r, false),
                Act::ResetXfade => s.reset_crossfade(r, false),
                Act::FadeProps => s.open_item_props(r),
                _ => {}
            })
            .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| fade_menu(s, r, false, at, tx)),
    )
}

/// What a drag on a crossfade makes of its two items, left then right: both edges moved
/// together (trimming or stretching the items), both fades resized around their
/// intersection, or both curves bent. `None` when the drag isn't on a crossfade.
fn crossfade_drag(s: &State, d: ItemDrag) -> Option<[(ItemRef, Item); 2]> {
    let out = match d.mode {
        DragMode::Xfade => false,
        DragMode::FadeIn if d.act.crossfades() || d.act == Act::FadeStretchFree => false,
        DragMode::FadeOut if d.act.crossfades() || d.act == Act::FadeStretchFree => true,
        _ => return None,
    };
    let x = s.crossfade_of(d.item, out)?;
    let (l, r) = (s.item(x.left)?, s.item(x.right)?);
    let lane = s.lives.lane_width.get().max(1.0);
    let t = &s.project.tempo;
    let moved = (d.dx / lane * s.bars) as f64;
    let shift = |secs: f64| t.bar_start(t.to_bars(secs) + moved);
    let snapped = |secs: f64| if d.act.free() { secs } else { snap(s, secs) };
    let min = t.qn_secs(l.position, 1.0) / 16.0;
    let (mut nl, mut nr) = (l.clone(), r.clone());
    match d.act {
        Act::XfadeCurves => {
            let by = -d.dy / 100.0;
            nl.fade_out_curve = (l.fade_out_curve + by).clamp(-1.0, 1.0);
            nr.fade_in_curve = (r.fade_in_curve + by).clamp(-1.0, 1.0);
        }
        Act::XfadeLengths | Act::XfadeLengthsFree => {
            let c = (l.end() + r.position) / 2.0;
            let most = (c - l.position - min).min(r.end() - c - min).max(0.0005);
            let half = (snapped(shift(l.end())) - c).clamp(0.0005, most);
            nl = edge_moved(s, Act::Trim, false, l, c + half);
            nr = edge_moved(s, Act::Trim, true, r, c - half);
            let len = (nl.end() - nr.position).max(0.0);
            nl.fade_out = len.min(nl.length - nl.fade_in).max(0.0);
            nr.fade_in = len.min(nr.length - nr.fade_out).max(0.0);
        }
        Act::FadeStretchFree if out => {
            let f = (l.end() - snapped(shift(l.end() - l.fade_out))).clamp(0.0005, (l.length - l.fade_in).min(r.end() - l.end() + l.fade_out - min).max(0.0005));
            nr = edge_moved(s, Act::StretchFree, true, r, l.end() - f);
            nl.fade_out = f;
            nr.fade_in = f.min(nr.length - nr.fade_out).max(0.0);
        }
        Act::FadeStretchFree => {
            let f = (snapped(shift(r.position + r.fade_in)) - r.position).clamp(0.0005, (r.length - r.fade_out).min(r.position + r.fade_in - l.position - min).max(0.0005));
            nl = edge_moved(s, Act::StretchFree, false, l, r.position + f);
            nr.fade_in = f;
            nl.fade_out = f.min(nl.length - nl.fade_in).max(0.0);
        }
        _ => {
            let (lo, hi) = (l.position + min - r.position, r.end() - min - l.end());
            let by = (snapped(shift(l.end())) - l.end()).clamp(lo, hi.max(lo));
            nl = edge_moved(s, d.act, false, l, l.end() + by);
            nr = edge_moved(s, d.act, true, r, r.position + by);
        }
    }
    Some([(x.left, nl), (x.right, nr)])
}

/// Playback rate with up to three decimal places followed by the multiplication sign.
fn rate_text(rate: f64) -> String {
    let t = format!("{rate:.3}");
    format!("{}×", t.trim_end_matches('0').trim_end_matches('.'))
}

/// How far a rate is from the source's own speed before it counts as stretched.
const UNSTRETCHED: f64 = 0.0005;

/// Stretch color for `speed` is red for faster playback, blue for slower,
/// or none when the item plays as recorded.
fn speed_color(speed: f64) -> Option<rune_ui::Color> {
    if (speed - 1.0).abs() < UNSTRETCHED {
        None
    } else if speed > 1.0 {
        Some(STRETCH_FAST())
    } else {
        Some(STRETCH_SLOW())
    }
}

/// Height of the band at a stretch marker's top that drags its rate.
const RATE_GRIP: f32 = 14.0;

/// Each stretch between markers that plays faster or slower than the source: a line along its
/// top in red or blue and its rate beside the marker that starts it, where there's room.
fn stretch_rates(s: &State, item: &Item, w: f32) -> Vec<El> {
    if item.audio_path().is_none() || item.stretch.len() < 2 {
        return Vec::new();
    }
    let (a, b) = (item.offset, item.offset + item.length);
    item.stretch
        .windows(2)
        .enumerate()
        .filter_map(|(k, pair)| {
            let [m, n] = [pair[0], pair[1]];
            let speed = (n.source - m.source) / (n.pos - m.pos);
            let (p0, p1) = (m.pos.max(a), n.pos.min(b));
            let (x0, x1) = (span_w(s, item.position, item.position + (p0 - a)), span_w(s, item.position, item.position + (p1 - a)).min(w));
            let tone = speed_color(speed)?;
            if p1 <= p0 || x1 - x0 < 3.0 {
                return None;
            }
            let label = (x1 - x0 >= 46.0).then(|| row().absolute(6.0, 3.0).h(14.0).px(4.0).center_y().radius(4.0).fill(PANEL().alpha(0.75)).child(text(rate_text(speed)).font(TINY).color(tone)));
            Some(el().key(format!("stretch-rate-{}-{k}", item.id.0)).absolute(x0, 18.0).size(x1 - x0, 20.0).child(el().absolute(0.0, 0.0).size(x1 - x0, 2.0).fill(tone.alpha(0.9))).children(label))
        })
        .collect()
}

/// Each stretch marker is a line through the waveform with a tab at
/// its top, red or blue for the stretches beside it. Drag the line to move it and the top to
/// change the rate before it, each as Preferences > Mouse modifiers sets for the keys held;
/// Alt+click removes one and a double click plays the stretch before it at the source's speed
/// again. Markers closer than a tab's width to the last one shown wait for a closer zoom.
fn stretch_markers(s: &State, r: ItemRef, item: &Item, w: f32, h: f32, rows: &Rc<[TrackId]>) -> Vec<El> {
    if item.audio_path().is_none() {
        return Vec::new();
    }
    let gap = daw_core::stretch::MIN_GAP;
    let held = |k: usize| s.item_drag.filter(|d| d.item == r).map(|d| d.mode).filter(|m| matches!(m, DragMode::Marker(j) | DragMode::Rate(j) if *j == k));
    let mut last = f32::MIN;
    let speed = |j: usize| daw_core::stretch::rate_before(&item.stretch, j).unwrap_or(1.0);
    item.stretch
        .iter()
        .enumerate()
        .filter(|(_, m)| m.pos > item.offset + gap && m.pos < item.offset + item.length - gap)
        .filter(|(k, m)| {
            let x = span_w(s, item.position, item.position + (m.pos - item.offset));
            let show = held(*k).is_some() || x - last >= 12.0;
            if show {
                last = x;
            }
            show
        })
        .map(|(k, m)| {
            let x = span_w(s, item.position, item.position + (m.pos - item.offset));
            let held = held(k);
            let (before, after) = (speed(k), speed(k + 1));
            let most = if (before.ln()).abs() >= (after.ln()).abs() { before } else { after };
            let tone = if held.is_some() { fg(0.95) } else { speed_color(most).unwrap_or(fg(0.7)) };
            let left = (x - 5.0).clamp(0.0, (w - 11.0).max(0.0));
            let tab = Shape::new().triangles([[0.0, 0.0], [11.0, 0.0], [5.5, 8.0]], [tone]);
            let rate = el()
                .absolute(0.0, 0.0)
                .size(11.0, RATE_GRIP)
                .cursor(Cursor::ResizeNs)
                .role("slider")
                .label("Stretch marker rate: drag up for faster, down for slower")
                .child(canvas(tab.view_box(11.0, 8.0)).absolute(0.0, 0.0).size(11.0, 8.0))
                .on_drag(drag_handler(r, DragMode::Rate(k), rows.clone()));
            let line = el()
                .absolute(0.0, RATE_GRIP)
                .size(11.0, (h - RATE_GRIP).max(0.0))
                .cursor(if held == Some(DragMode::Marker(k)) { Cursor::Grabbing } else { Cursor::ResizeEw })
                .role("slider")
                .label("Stretch marker: drag to move, Alt+click to remove, double click to reset its rate")
                .on_drag(drag_handler(r, DragMode::Marker(k), rows.clone()));
            el().key(format!("stretch-{}-{k}", item.id.0))
                .absolute(left, 18.0)
                .size(11.0, h)
                .child(el().absolute(x - left - 0.5, 0.0).size(1.5, h).fill(tone))
                .child(rate)
                .child(line)
                .on_double_press(move |s: &mut State| s.reset_stretch_rate(r, k))
        })
        .collect()
}

/// Each marker of the playing take is a line through the item with its name in
/// a tab at the top. Drag one to move it, double click to rename it, right click for its menu.
fn take_markers(s: &State, r: ItemRef, item: &Item, w: f32, h: f32, rows: &Rc<[TrackId]>) -> Vec<El> {
    let Some(take) = item.take().filter(|t| !t.markers.is_empty()) else { return Vec::new() };
    let held = s.item_drag.filter(|d| d.item == r).and_then(|d| match d.mode {
        DragMode::TakeMarker(k) => Some(k),
        _ => None,
    });
    take.markers
        .iter()
        .enumerate()
        .filter_map(|(k, m)| {
            let x = span_w(s, item.position, item.source_to_time(m.at));
            if !(0.0..=w).contains(&x) {
                return None;
            }
            let tone = m.color.map_or(AMBER(), rgb);
            let renaming = s.renaming_take_marker == Some((r, k));
            let label: El = if renaming {
                kit::field::rename(kit::field::inline_small("rename-take-marker", &s.rename, |s: &mut State| &mut s.rename), |s: &mut State| s.finish_take_marker_rename(), |s: &mut State| s.renaming_take_marker = None)
            } else {
                text(if m.name.is_empty() { format!("{}", k + 1) } else { m.name.clone() }).font(TINY).color(INK()).truncate()
            };
            let name = if m.name.is_empty() { format!("Take marker {}", k + 1) } else { format!("Take marker {}", m.name) };
            Some(
                el().key(format!("take-marker-{}-{k}", item.id.0))
                    .absolute(x - 3.0, 18.0)
                    .size(if renaming { 120.0 } else { (w - x + 3.0).clamp(6.0, 90.0) }, h - 18.0)
                    .child(el().absolute(2.5, 0.0).size(1.0, h - 18.0).fill(tone.alpha(if held == Some(k) { 1.0 } else { 0.8 })))
                    .child(row().absolute(3.0, 0.0).h(13.0).px(3.0).max_w(86.0).radius(3.0).center_y().fill(tone.alpha(0.85)).child(label))
                    .cursor(if held == Some(k) { Cursor::Grabbing } else { Cursor::ResizeEw })
                    .role("slider")
                    .label(format!("{name}: drag to move, double click to rename, right click for options"))
                    .on_drag(drag_handler(r, DragMode::TakeMarker(k), rows.clone()))
                    .on_double_press(move |s: &mut State, tx: &mut Tx| s.start_take_marker_rename(r, k, tx))
                    .on_secondary_press(move |s: &mut State, at, tx| take_marker_menu(s, r, k, at, tx)),
            )
        })
        .collect()
}

fn take_marker_menu(_: &mut State, r: ItemRef, k: usize, at: rune_ui::PointerPress, tx: &mut Tx) {
    let menu = PopupMenu::new().item(PopupItem::new("rename", "Rename take marker…")).item(PopupItem::new("delete", "Delete take marker"));
    tx.popup_menu(menu, at, move |s: &mut State, picked, tx| match picked {
        Some("rename") => s.start_take_marker_rename(r, k, tx),
        Some("delete") => s.delete_take_marker(r, k),
        _ => {}
    });
}

/// Draw transient guides as broken lines, and while the dynamic split
/// dialog is open, where it would cut, with the closed gate dimmed when it removes silence.
fn transient_marks(s: &State, item: &Item, w: f32, h: f32) -> Option<El> {
    let guides = item.take().map_or(&[][..], |t| t.guides.as_slice());
    let preview = s.split_preview(item.id);
    let moves = s.timing_moves(item, item.active_take);
    if guides.is_empty() && preview.is_none() && moves.is_none() {
        return None;
    }
    let x = |t: f64| span_w(s, item.position, t);
    let mut sh = Shape::new();
    if let Some(moves) = moves {
        for (a, b, held) in moves {
            let (a,b) = (x(a), x(b));
            if held {
                sh = sh.rect([a - 1.0, BAR_H, 2.0, h - BAR_H], AMBER());
                continue;
            }
            sh = sh.rect([a.min(b), BAR_H, (a-b).abs().max(1.0), 3.0], TEAL())
                .rect([a, BAR_H, 1.0, h - BAR_H], AMBER())
                .rect([b, BAR_H, 1.5, h - BAR_H], TEAL());
        }
    }
    for t in crate::transients::timeline(item, guides) {
        let x = x(t);
        let mut y = BAR_H;
        while y < h {
            sh = sh.rect([x - 0.5, y, 1.0, (h - y).min(4.0)], fg(0.55));
            y += 7.0;
        }
    }
    if let Some((cuts, spans)) = preview {
        if !spans.is_empty() {
            let mut from = item.position;
            for &(a, b) in spans.iter().chain([&(item.end(), item.end())]) {
                if a > from {
                    sh = sh.rect([x(from), BAR_H, x(a) - x(from), h - BAR_H], SHADOW());
                }
                from = from.max(b);
            }
        }
        for &t in cuts {
            sh = sh.rect([x(t) - 1.0, BAR_H, 2.0, h - BAR_H], AMBER().alpha(0.9));
        }
    }
    Some(canvas(sh.view_box(w, h)).absolute(0.0, 0.0).size(w, h).key(format!("transient-marks-{}", item.id.0)))
}

/// The item's snap offset, the point that lands on the grid when it moves, as a faint line.
fn snap_offset_mark(s: &State, item: &Item, w: f32, h: f32) -> Option<El> {
    let x = span_w(s, item.position, item.position + item.snap_offset);
    (item.snap_offset > 0.0 && x < w).then(|| el().key("snap-offset").absolute(x, 18.0).size(1.0, h - 18.0).fill(fg(0.35)).label("Snap offset"))
}

fn edge(r: ItemRef, mode: DragMode, x: f32, h: f32, rows: &Rc<[TrackId]>) -> El {
    el().key(if mode == DragMode::TrimStart { "edge-start" } else { "edge-end" }).absolute(x, 0.0).size(EDGE, h).cursor(Cursor::ResizeEw).role("slider").label(if mode == DragMode::TrimStart { "Trim start" } else { "Trim end" }).on_drag(drag_handler(r, mode, rows.clone()))
}

/// The lane item `r` sits in when its track comps from it: it has a comp lane and `r` isn't on it.
fn comp_source(s: &State, r: ItemRef) -> Option<u16> {
    let f = s.project.track(r.track)?.fixed_lanes.as_ref()?;
    let lane = s.item(r)?.lane;
    f.comp_lane.filter(|&c| c != lane).map(|_| lane)
}

/// A drag across a fixed lane's media while its track comps: the span swept is comped onto the
/// comp lane. A click still selects the item.
fn lane_swipe(s: &mut State, r: ItemRef, lane: u16, d: &Drag, tx: &mut Tx) {
    let x0 = s.item(r).map_or(0.0, |i| pos_x(s, i.position));
    let span = |s: &State| {
        let (a, b) = (secs_at(s, x0 + d.x - d.dx), secs_at(s, x0 + d.x));
        (a.min(b), a.max(b))
    };
    match d.phase {
        Phase::Down => {
            s.razor.clear();
            s.item_fresh = !s.item_selected(r);
            if s.item_fresh && !crate::kit::double(d.clicks) {
                item_pick(s, r, mouse::act_for(&s.settings, "item-click", tx.mods()), true);
            }
            s.item = Some(r);
            s.selected = Some(r.track);
            s.lane_swipe = Some((r.track, lane, span(s)));
        }
        Phase::Move => {
            let span = span(s);
            if let Some(w) = s.lane_swipe.as_mut() {
                w.2 = span;
            }
        }
        Phase::Up => {
            let Some((track, lane, span)) = s.lane_swipe.take() else { return };
            if d.cancelled() {
                return;
            }
            if d.dx.abs() < 3.0 {
                if !crate::kit::double(d.clicks) {
                    let fresh = s.item_fresh;
                    item_click(s, r, x0 + d.x, mouse::act_for(&s.settings, "item-click", tx.mods()), fresh);
                }
                return;
            }
            s.comp_swipe(track, lane, span);
        }
    }
}

fn drag_handler(r: ItemRef, mode: DragMode, rows: Rc<[TrackId]>) -> impl Fn(&mut State, &mut Drag, &mut Tx) + 'static {
    move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
        use crate::mouse;
        if mode == DragMode::Move
            && (s.lane_swipe.is_some() || d.phase == Phase::Down && mouse::act(&s.settings, "item", mouse::combo(tx.mods())) == Act::Move)
            && let Some(lane) = comp_source(s, r)
        {
            return lane_swipe(s, r, lane, d, tx);
        }
        let place = match mode {
            DragMode::Move => Some("item"),
            DragMode::TrimStart | DragMode::TrimEnd => Some("edge"),
            DragMode::Marker(_) => Some("stretch"),
            DragMode::Rate(_) => Some("stretch-rate"),
            DragMode::TakeMarker(_) => None,
            DragMode::FadeIn | DragMode::FadeOut => Some("fade"),
            DragMode::Xfade => Some("xfade"),
        };
        let act = place.map_or(Act::Trim, |p| mouse::act(&s.settings, p, mouse::combo(tx.mods())));
        let fade = matches!(mode, DragMode::FadeIn | DragMode::FadeOut);
        match d.phase {
            Phase::Down => {
                s.razor.clear();
                s.item_fresh = !s.item_selected(r);
                if s.item_fresh && !crate::kit::double(d.clicks) {
                    item_pick(s, r, mouse::act_for(&s.settings, "item-click", tx.mods()), true);
                }
                s.item = Some(r);
                s.selected = Some(r.track);
                if act != Act::Copy && s.item(r).is_some_and(|i| i.locked) {
                    s.notice = Some("The item is locked".into());
                    return;
                }
                s.item_drag = Some(ItemDrag { item: r, mode, act, dx: 0.0, dy: 0.0 });
            }
            Phase::Move if s.item_drag.is_none() => {}
            Phase::Move => {
                let rate = matches!(mode, DragMode::Rate(_));
                let dx = if matches!(act, Act::TrackOnly | Act::Pitch) || rate { 0.0 } else { d.dx };
                let bend = matches!(act, Act::XfadeCurves | Act::FadeCurve);
                let dy = if (mode == DragMode::Move && !matches!(act, Act::TimeOnly | Act::Slip)) || rate || bend { d.dy } else { 0.0 };
                let dx = if bend { 0.0 } else { dx };
                s.item_drag = Some(ItemDrag { item: r, mode, act, dx, dy });
            }
            Phase::Up => {
                let Some(drag) = s.item_drag.take() else { return };
                if d.cancelled() {
                    return;
                }
                if !past_drag_threshold(drag) {
                    if let (DragMode::Marker(k) | DragMode::Rate(k), true) = (mode, tx.mods().alt) {
                        s.remove_stretch_marker(r, k);
                    }
                    if mode == DragMode::Move && !crate::kit::double(d.clicks) {
                        let fresh = s.item_fresh;
                        let x = s.item(r).map_or(0.0, |i| pos_x(s, i.position)) + d.x;
                        item_click(s, r, x, mouse::act_for(&s.settings, "item-click", tx.mods()), fresh);
                    }
                    if fade || mode == DragMode::Xfade {
                        let out = mode == DragMode::FadeOut;
                        match mouse::act_for(&s.settings, if fade { "fade-click" } else { "xfade-click" }, tx.mods()) {
                            Act::NextShape => s.step_fades_shape(r, out, false),
                            Act::PrevShape => s.step_fades_shape(r, out, true),
                            Act::DeleteFade => s.delete_fades(r, out),
                            _ => {}
                        }
                    }
                    return;
                }
                if let Some(pair) = crossfade_drag(s, drag) {
                    let label = match drag.act {
                        Act::XfadeCurves => "Crossfade curves",
                        Act::XfadeLengths | Act::XfadeLengthsFree => "Crossfade length",
                        _ => "Move crossfade",
                    };
                    return s.set_items(label, pair.into());
                }
                if mode == DragMode::Xfade {
                    return;
                }
                if drag.act == Act::Render && mode == DragMode::Move {
                    let Some(item) = s.item(r) else { return };
                    let (to, next) = drag_result(s, drag, item, &rows, &heights(s, &rows));
                    return s.render_item(r, crate::glue::RenderTo::Copy(to, next.position));
                }
                let Some(item) = s.item(r) else { return };
                let (to, next) = drag_result(s, drag, item, &rows, &heights(s, &rows));
                let lanes = next.lane as i32 - item.lane as i32;
                match drag.act {
                    Act::Slip if mode == DragMode::Move => return s.set_item("Move item contents", r, next),
                    Act::Pitch if mode == DragMode::Move => return s.set_item("Item pitch", r, next),
                    _ => {}
                }
                if mode == DragMode::Move && (s.selected_items().len() > 1 || lanes != 0) {
                    s.move_items(next.position - item.position, rows_moved(&rows, r.track, to), lanes, drag.act.copies(), &rows);
                    return;
                }
                match mode {
                    DragMode::Move if drag.act.copies() => s.copy_item_to(r, to, next.position),
                    DragMode::Move => s.move_item(r, to, next.position),
                    DragMode::FadeIn | DragMode::FadeOut if drag.act == Act::FadeRelativeFree => {
                        let mut all = s.fade_companions(r, mode == DragMode::FadeOut, &next);
                        all.insert(0, (r, next));
                        s.set_items("Fade items", all);
                    }
                    DragMode::FadeIn | DragMode::FadeOut => s.set_item("Fade item", r, next),
                    DragMode::Marker(k) if !matches!(drag.act, Act::Contents | Act::Pair | Act::PairFree) => s.move_vocal_marker(r, k, next),
                    DragMode::Marker(_) => s.set_item("Move stretch marker", r, next),
                    DragMode::Rate(_) => s.set_item("Stretch marker rate", r, next),
                    DragMode::TakeMarker(_) => s.set_item("Move take marker", r, next),
                    _ => s.trim_items(r, drag.act, mode == DragMode::TrimStart, next),
                }
            }
        }
    }
}

/// Select item `r` using the left-click action `act`. On the press of a drag
/// (`fresh`) as well as a click.
fn item_pick(s: &mut State, r: ItemRef, act: Act, fresh: bool) {
    let plain = rune_ui::Mods::default();
    match act {
        Act::PickAdd if !fresh => {}
        Act::PickAdd | Act::PickToggle => s.click_item(r, rune_ui::Mods { cmd: true, ctrl: true, ..plain }),
        Act::PickRange => s.click_item(r, rune_ui::Mods { shift: true, ..plain }),
        Act::SelectAlone => {
            s.marks_picked.clear();
            s.picked_items.clear();
            s.item = Some(r);
            s.selected = Some(r.track);
        }
        _ => s.click_item(r, plain),
    }
}

/// Apply left-click action `act` to item `r` at offset `x` in the lane:
/// `fresh` when the press already picked it.
fn item_click(s: &mut State, r: ItemRef, x: f32, act: Act, fresh: bool) {
    if !fresh {
        item_pick(s, r, act, false);
    }
    let at = if act.free() { secs_free(s, x) } else { secs_at(s, x) };
    match act {
        Act::SelectCursor | Act::SelectCursorFree => s.click_seek(at, Clicked::Items),
        Act::PickAdd if !fresh => {
            if let Some(i) = s.item(r) {
                let (a, b) = s.selection.unwrap_or((i.position, i.end()));
                s.set_selection(Some((a.min(i.position), b.max(i.end()))));
            }
        }
        Act::RazorItem => {
            if let Some(i) = s.item(r) {
                s.razor = vec![daw_core::razor::Area::new(r.track, i.position, i.end())];
            }
        }
        Act::AddStretchMarker => s.stretch_marker_at(r, secs_free(s, x)),
        _ => {}
    }
}

/// How many of `rows` it is down from track `from` to track `to`.
fn rows_moved(rows: &[TrackId], from: TrackId, to: TrackId) -> isize {
    let row = |t: TrackId| rows.iter().position(|&x| x == t).unwrap_or(0) as isize;
    row(to) - row(from)
}

/// What drag `d` would do: to the item it holds and, moving several picked items, to each of
/// them, by as far along the timeline and as many rows of `rows`.
fn past_drag_threshold(d: ItemDrag) -> bool {
    d.dx.abs() >= 3.0 || d.dy.abs() >= 3.0
}

fn dragging(s: &State, d: ItemDrag, rows: &[TrackId], heights: &[f32]) -> Option<Dragged> {
    // A press selects immediately, but snapping the preview before the drag
    // threshold would move off-grid items until the button is released.
    if !past_drag_threshold(d) {
        return None;
    }
    if let Some([a, b]) = crossfade_drag(s, d) {
        let ((_, next), other) = if a.0 == d.item { (a, b) } else { (b, a) };
        return Some(Dragged { drag: d, to: d.item.track, next, others: vec![(other.0, other.0.track, other.1)] });
    }
    let item = s.item(d.item)?;
    let (to, next) = drag_result(s, d, item, rows, heights);
    let others = if d.mode == DragMode::Move && s.selected_items().len() > 1 {
        let moves = s.item_moves(next.position - item.position, rows_moved(rows, d.item.track, to), rows);
        let step = next.lane as i32 - item.lane as i32;
        let lanes = |t: TrackId| s.project.track(t).and_then(|t| t.fixed_lanes.as_ref()).map_or(1, |f| f.lanes.len().max(1)) as i32;
        moves
            .into_iter()
            .filter(|m| m.0 != d.item)
            .filter_map(|(r, to, at)| {
                let i = s.item(r)?;
                Some((r, to, Item { position: at, lane: (i.lane as i32 + step).clamp(0, lanes(to) - 1) as u16, ..i.clone() }))
            })
            .collect()
    } else if matches!(d.mode, DragMode::TrimStart | DragMode::TrimEnd) {
        s.edge_companions(d.item, d.act, d.mode == DragMode::TrimStart, &next).into_iter().map(|(r, i)| (r, r.track, i)).collect()
    } else if matches!(d.mode, DragMode::FadeIn | DragMode::FadeOut) && d.act == Act::FadeRelativeFree {
        s.fade_companions(d.item, d.mode == DragMode::FadeOut, &next).into_iter().map(|(r, i)| (r, r.track, i)).collect()
    } else {
        Vec::new()
    };
    Some(Dragged { drag: d, to, next, others })
}

/// What a drag would make of an item: the track under the pointer and the moved or trimmed item.
fn drag_result(s: &State, d: ItemDrag, item: &Item, rows: &[TrackId], heights: &[f32]) -> (TrackId, Item) {
    let lane = s.lives.lane_width.get().max(1.0);
    let t = &s.project.tempo;
    let moved = (d.dx / lane * s.bars) as f64;
    let shift = |secs: f64| t.bar_start(t.to_bars(secs) + moved);
    let snap = |secs: f64| if d.act.free() { secs } else { snap(s, secs) };
    let mut next = item.clone();
    match d.mode {
        DragMode::Move if d.act == Act::Slip => {
            let by = shift(item.position) - item.position;
            next.offset = if item.looped { item.offset - by } else { (item.offset - by).max(0.0) };
            return (d.item.track, next);
        }
        DragMode::Move if d.act == Act::Pitch => {
            next.pitch = ((item.pitch - d.dy as f64 * 0.01) * 100.0).round() / 100.0;
            return (d.item.track, next);
        }
        DragMode::Move => next.position = (snap(shift(item.position + item.snap_offset)) - item.snap_offset).max(0.0),
        DragMode::TrimStart => next = edge_moved(s, d.act, true, item, snap(shift(item.position))),
        DragMode::TrimEnd => next = edge_moved(s, d.act, false, item, snap(shift(item.end()))),
        DragMode::FadeIn if d.act == Act::FadeCurve => next.fade_in_curve = (item.fade_in_curve - d.dy / 100.0).clamp(-1.0, 1.0),
        DragMode::FadeOut if d.act == Act::FadeCurve => next.fade_out_curve = (item.fade_out_curve - d.dy / 100.0).clamp(-1.0, 1.0),
        DragMode::FadeIn => next.fade_in = (snap(shift(item.position + item.fade_in)) - item.position).clamp(0.0, item.length - item.fade_out),
        DragMode::FadeOut => next.fade_out = (item.end() - snap(shift(item.end() - item.fade_out))).clamp(0.0, item.length - item.fade_in),
        DragMode::Xfade => {}
        DragMode::Marker(k) => {
            if let Some(m) = item.stretch.get(k) {
                use daw_core::stretch::{move_contents, move_pair};
                let to = item.time_to_take(snap(shift(item.take_to_time(m.pos))));
                match d.act {
                    Act::Contents => {
                        let by = item.time_to_take(shift(item.take_to_time(m.pos))) - m.pos;
                        next.stretch = move_contents(&item.stretch, k, by, item.rate).unwrap_or_else(|| item.stretch.clone());
                    }
                    Act::Pair | Act::PairFree => next.stretch = move_pair(&item.stretch, k, to).unwrap_or_else(|| item.stretch.clone()),
                    _ => {
                        let gap = daw_core::stretch::MIN_GAP;
                        let lo = k.checked_sub(1).map_or(f64::MIN, |j| item.stretch[j].pos + gap);
                        let hi = item.stretch.get(k + 1).map_or(f64::MAX, |n| n.pos - gap);
                        next.stretch[k].pos = to.clamp(lo, hi);
                    }
                }
            }
        }
        DragMode::TakeMarker(k) => {
            if let Some(m) = item.take().and_then(|t| t.markers.get(k)) {
                next = crate::take_markers::moved(item, k, snap(shift(item.source_to_time(m.at))));
            }
        }
        DragMode::Rate(k) => {
            let factor = (-d.dy as f64 * 0.006).exp();
            if let Some((markers, moved)) = daw_core::stretch::edit_rate_within(&item.stretch, k, factor, d.act.rate_edit()) {
                next.stretch = markers;
                next.length = (item.length + moved).max(t.qn_secs(item.position, 1.0) / 16.0);
            }
        }
    }
    next.fade_in = next.fade_in.min(next.length);
    next.fade_out = next.fade_out.min(next.length - next.fade_in);
    let from = rows.iter().position(|&id| id == d.item.track).unwrap_or(0);
    let layout = s.project.track(d.item.track).map(|t| RowLayout::of(s, t)).filter(|l| l.fixed > 0);
    let Some(layout) = layout.filter(|_| d.mode == DragMode::Move) else {
        let to = row_at(heights, from, d.dy);
        return (rows.get(to).copied().unwrap_or(d.item.track), next);
    };
    let held = 5.0 + (item.lane as f32 + 0.5) * layout.fixed_h - heights.get(from).copied().unwrap_or(ROW_H) / 2.0;
    let to = row_at(heights, from, held + d.dy);
    if to == from {
        next.lane = (item.lane as i32 + (d.dy / layout.fixed_h).round() as i32).clamp(0, layout.fixed as i32 - 1) as u16;
    }
    (rows.get(to).copied().unwrap_or(d.item.track), next)
}

/// Item `item` with its start or end dragged to `to`: trimmed,
/// looping or growing its source as it does, or stretched to fit by its rate. With "Limit
/// item edge edits" on, an unlooped item stops at its source's start and end.
pub fn edge_moved(s: &State, act: Act, start: bool, item: &Item, to: f64) -> Item {
    let t = &s.project.tempo;
    let min = t.qn_secs(item.position, 1.0) / 16.0;
    let secs = item.source_key().and_then(|p| s.media.get(&p)).map(|c| c.secs());
    let limit = (s.settings.limit_edges && !item.looped && !act.stretches()).then(|| item.source_span(t, secs)).flatten();
    let mut next = item.clone();
    if start {
        let to = limit.map_or(to, |(a, _)| to.max(a)).clamp(0.0, (item.end() - min).max(0.0));
        if act.stretches() && item.notes().is_some() {
            next.stretch_midi_to(true, to, t);
        } else if act.stretches() {
            next.stretch_to(true, to);
        } else {
            next.trim_start(to, t, secs);
        }
    } else {
        let to = limit.map_or(to, |(_, b)| to.min(b)).max(item.position + min);
        if act.stretches() && item.notes().is_some() {
            next.stretch_midi_to(false, to, t);
        } else if act.stretches() {
            next.stretch_to(false, to);
        } else {
            next.trim_end(to, t);
        }
    }
    next
}

/// Stretching an audio item: markers, then its rate and pitch.
pub fn stretch_menu(s: &State, item: &Item) -> PopupMenu {
    let audio = item.audio_path().is_some();
    let markers = audio && !item.stretch.is_empty();
    let inside = item.position < s.cursor && s.cursor < item.end();
    let rates = PopupMenu::picker([0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 4.0].map(|r: f64| (format!("stretch-rate-{r}"), format!("{r}×"))), &format!("stretch-rate-{}", item.rate));
    let pitches = PopupMenu::picker([-12, -7, -5, -2, -1, 0, 1, 2, 5, 7, 12].map(|p: i32| (format!("stretch-pitch-{p}"), if p > 0 { format!("+{p} semitones") } else { format!("{p} semitones") })), &format!("stretch-pitch-{}", item.pitch));
    PopupMenu::new()
        .item(PopupItem::new("stretch-cursor", "Add stretch marker at edit cursor").enabled(audio && inside))
        .item(PopupItem::new("stretch-transients", "Add stretch markers at transients").enabled(audio))
        .submenu_enabled("Align attacks to grid", crate::tighten::menu(), audio)
        .item(PopupItem::new("stretch-quantize", "Quantize stretch markers to grid").enabled(markers))
        .item(PopupItem::new("stretch-clear", "Remove stretch markers").enabled(markers))
        .item(PopupItem::new("stretch-guides", "Calculate transient guides").enabled(audio))
        .item(PopupItem::new("stretch-clear-guides", "Clear transient guides").enabled(item.take().is_some_and(|t| !t.guides.is_empty())))
        .separator()
        .submenu(format!("Rate ({}×)", item.rate), rates)
        .submenu(format!("Pitch ({:+} st)", item.pitch), pitches)
        .submenu_enabled("Nudge pitch", super::menus::pitch_menu(), audio)
        .submenu_enabled("Nudge rate", super::menus::rate_menu(), audio)
}

/// An item's context menu includes settings and properties, takes, color,
/// processing and stretch markers, then duplicating and gluing, then splitting and removing.
pub fn item_context_menu(s: &State, r: ItemRef, item: &Item) -> PopupMenu {
    let audio = item.audio_path().is_some();
    let browsed = s.browser.selected.as_ref().filter(|p| daw_media::is_audio(p));
    let takes = item
        .takes
        .iter()
        .enumerate()
        .fold(PopupMenu::new(), |m, (k, t)| m.item(PopupItem::new(format!("take-{k}"), format!("{} {}", k + 1, t.name)).checked(k == item.active_take)))
        .separator()
        .item(PopupItem::new("add-take", browsed.and_then(|p| p.file_name()).map_or("Add take from the browser".to_string(), |n| format!("Add {} as a take", n.to_string_lossy()))).enabled(browsed.is_some()))
        .item(PopupItem::new("delete-take", "Delete active take").enabled(item.takes.len() > 1))
        .separator()
        .submenu_enabled("Take envelopes", super::menus::take_envelopes_menu(Some(item)), audio)
        .item(PopupItem::new("item-take-fx", format!("Take FX… ({})", item.take().map_or(0, |t| t.fx.len()))));
    let settings = PopupMenu::new()
        .item(PopupItem::new("mute", "Mute").checked(item.muted))
        .item(PopupItem::new("loop-source", "Loop item source").checked(item.looped).enabled(audio || item.notes().is_some() || item.click_source().is_some()))
        .item(PopupItem::new("item-lock", "Lock item").checked(item.locked))
        .separator()
        .item(PopupItem::new("loop-section", "Loop section of item source").checked(item.section().is_some()).enabled(audio))
        .item(PopupItem::new("stretch-preserve", "Preserve pitch when changing play rate").checked(item.preserve_pitch).enabled(audio))
        .item(PopupItem::new("item-reverse", "Reverse item").checked(item.reversed.is_some()).enabled(audio))
        .separator()
        .submenu_enabled(format!("Channels ({})", item.channels.label()), PopupMenu::picker(daw_core::ChannelMode::for_source(s.source_channels(r)).map(|m| (format!("channels-{m:?}"), m.label())), &format!("channels-{:?}", item.channels)), audio)
        .submenu("Item timebase", super::menus::item_timebase_menu(s));
    let processing = PopupMenu::new()
        .item(PopupItem::new("dynamic-split", "Dynamic split items…").enabled(audio))
        .item(PopupItem::new("transient-settings", "Transient detection settings…"))
        .separator()
        .item(PopupItem::new("explode", "Explode multichannel audio to new one-channel items").enabled(s.source_channels(r) > 1));
    PopupMenu::new()
        .submenu("Item settings", settings)
        .item(PopupItem::new("item-properties", "Item properties…"))
        .item(PopupItem::new("rename", "Rename item…"))
        .item(PopupItem::new("edit-inline", "Edit MIDI notes in place").checked(s.piano.inline == Some(item.id)).enabled(item.notes().is_some()))
        .separator()
        .submenu(format!("Take ({})", item.takes.len()), takes)
        .submenu("Item and take colors", super::menus::item_color_menu())
        .submenu("Item processing", processing)
        .submenu_enabled("Stretch markers, rate and pitch", stretch_menu(s, item), audio)
        .separator()
        .item(PopupItem::new("duplicate", "Duplicate item"))
        .item(PopupItem::new("duplicate-pooled", if item.pool().is_some() { "Duplicate item, pooled (linked)" } else { "Duplicate item, pooled" }).enabled(item.notes().is_some()))
        .item(PopupItem::new("item-glue", "Glue items").enabled(s.gluing.is_none() && !daw_core::glue::groups(&s.project, &s.picked_items).is_empty()))
        .separator()
        .item(PopupItem::new("split", "Split item at edit cursor"))
        .item(PopupItem::new("delete", "Remove item"))
}

fn item_menu(s: &mut State, r: ItemRef, at: rune_ui::PointerPress, tx: &mut Tx) {
    s.item = Some(r);
    s.selected = Some(r.track);
    let Some(item) = s.item(r) else { return };
    let menu = item_context_menu(s, r, item);
    let browsed = s.browser.selected.clone().filter(|p| daw_media::is_audio(p));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, ptx| match picked {
        Some("edit-inline") => {
            s.item = Some(r);
            s.toggle_inline();
        }
        Some("split") => s.split_at_cursor(),
        Some("rename") => s.start_item_rename(r, ptx),
        Some(id @ ("take-envelope" | "take-pan-envelope" | "take-mute-envelope" | "take-pitch-envelope")) => {
            s.item = Some(r);
            if let Some(super::menus::Cmd::TakeEnvelope(kind)) = super::menus::Cmd::parse(id) {
                s.toggle_take_envelope(kind);
            }
        }
        Some("mute") => s.toggle_item_mute(r),
        Some("loop-source") => s.toggle_item_loop(r),
        Some("loop-section") => {
            s.item = Some(r);
            s.loop_item_sections();
        }
        Some("explode") => s.explode_or_say(r),
        Some("duplicate") => s.duplicate_item(r, false),
        Some("duplicate-pooled") => s.duplicate_item(r, true),
        Some("delete") => s.delete_item(r),
        Some("add-take") => {
            if let Some(p) = browsed.clone() {
                s.add_take(r, p);
            }
        }
        Some("delete-take") => s.delete_take(r),
        Some(id) if id.starts_with("stretch-") => s.stretch_command(r, &id[8..]),
        Some(id) if id.starts_with("item-") => run_id(s, id),
        Some(id) if id.starts_with("channels-") => {
            if let Some(m) = daw_core::ChannelMode::for_source(s.source_channels(r)).find(|m| format!("{m:?}") == id[9..]) {
                s.change_item("Item channels", r, |i| i.channels = m);
            }
        }
        Some(id) if id.starts_with("take-") => {
            if let Ok(k) = id[5..].parse() {
                s.set_take(r, k);
            }
        }
        Some(id) => run_id(s, id),
        None => {}
    });
}

/// What `e`, spanning the timeline from the track panel's edge, does with media and devices
/// dropped on it: media goes on a new track at the drop's time, as below the last track or on
/// the master's lane, and devices go to `device`.
pub(crate) fn new_track_drops(e: El, device: Target) -> El {
    // The master drop area starts at its lane. The empty rows below tracks include the header.
    let offset = move |s: &State| if device == Target::Master { 0. } else { s.track_panel_width() };
    e.on_payload_drop(move |s: &mut State, p: &rune_ui::DragPayload, pt: PointerEvent, _| {
        s.drop_hover = None;
        s.device_hover = None;
        if let Some(m) = p.downcast_ref::<MediaDrag>() {
            let at = secs_at(s, pt.x - offset(s));
            s.add_media(&m.0, None, at);
        } else if let Some(d) = p.downcast_ref::<DeviceDrag>() {
            s.drop_device(device, &d.0);
        }
    })
    .on_payload_hover(move |s: &mut State, h: &PayloadHover, _| {
        if h.downcast_ref::<DeviceDrag>().is_some() {
            super::devices::hover(s, device, h);
        } else {
            drop_hover(s, None, h, offset(s));
        }
    })
    .on_drop_files(move |s: &mut State, files, tx| {
        let at = tx.drop_point().map_or(s.cursor, |pt| secs_at(s, pt.x - offset(s)));
        s.drop_files(files, None, at);
    })
    .accepts_files(crate::media::droppable)
}

pub(crate) fn drop_hover(s: &mut State, track: Option<TrackId>, h: &PayloadHover, x_offset: f32) {
    s.drop_hover = match (h.phase(), h.point()) {
        (PayloadHoverPhase::Leave, _) | (_, None) => None,
        (_, Some(pt)) => Some((track, secs_at(s, pt.x - x_offset))),
    };
    s.drop_file = s.drop_hover.and(h.downcast_ref::<MediaDrag>()).and_then(|m| m.0.first().cloned());
    if let Some(path) = &s.drop_file
        && daw_media::is_audio(path)
    {
        s.media.request(path);
    }
}

/// "Loading" and how far it has got, with a bar along the bottom, for a file still loading.
fn loading_badge(pct: Option<f32>, x: f32) -> El {
    badge("Loading…", pct, x)
}

/// What's under way and how far it has got, with a bar along the bottom.
/// MIDI being recorded, as notes across a box starting at `x0` that is `w` wide.
fn live_notes(s: &State, notes: &[crate::recording::LiveNote], x0: f32, w: f32, h: f32, color: Color) -> El {
    let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(60).saturating_sub(1);
    let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(60).saturating_add(1).max(lo + 8);
    let row = (h / (hi - lo + 1) as f32).min(8.0);
    let top = (h - row * (hi - lo + 1) as f32) / 2.0;
    let w = w.max(1.0);
    let sh = notes.iter().fold(Shape::new(), |sh, n| {
        let (a, b) = ((pos_x(s, n.start) - x0).clamp(0.0, w), (pos_x(s, n.end) - x0).clamp(0.0, w));
        let y = top + (hi - n.pitch) as f32 * row;
        sh.rounded_rect([a, y + 0.5, (b - a).max(2.0), (row - 1.0).max(1.0)], 1.5, color)
    });
    canvas(sh.view_box(w, h)).absolute(0.0, 20.0).size(w, h)
}

fn badge(what: &str, pct: Option<f32>, x: f32) -> El {
    let label = match pct.filter(|p| *p > 0.0) {
        Some(p) => format!("{what} {:.0}%", p * 100.0),
        None => what.into(),
    };
    el().absolute(0.0, 0.0).w_full().h_full()
        .child(row().absolute(x + 6.0, 2.0).raise().h(16.0).px(6.0).center_y().radius(5.0).fill(PANEL().alpha(0.75)).child(text(label).font(TINY).color(TEXT_2())))
        .child(el().pin(Some(0.0), None, None, Some(0.0)).h(2.0).w_frac(pct.unwrap_or(0.0)).fill(CYAN().alpha(0.8)))
}

/// A file dragged from the browser, or dropped and still loading, as it would land at `at`: an
/// item with its waveform (as much as has loaded), video thumbnails or picture.
fn drop_ghost(s: &State, key: &str, path: &std::path::Path, at: f64, x_offset: f32, y: f32, row_h: f32) -> El {
    let wave_h = row_h - 10.0 - 18.0;
    let image = daw_media::is_image(path);
    let audio = daw_media::is_audio(path);
    let known = if image { Some(crate::media::IMAGE_SECS) } else { s.media.length(path) };
    let length = known.unwrap_or(2.0);
    let clip = if audio { s.media.get(path) } else { None };
    let loading = audio && clip.is_none();
    let item = if image { Item::image(path, at, length) } else { Item::audio(path, at, length) };
    let (x, w) = (pos_x(s, at), span_w(s, at, at + length).max(if known.is_some() { 6.0 } else { 120.0 }));
    let lane = s.lives.lane_width.get();
    let (a, b) = ((-x).clamp(0.0, w), (lane - x).clamp(0.0, w));
    let thumbs = (image || daw_media::is_video(path)).then(|| s.thumbs.get(path)).flatten().map(|strip| thumbnails(&strip, &item, w, (a, b), wave_h, if image { 0.9 } else { 0.5 }));
    let channels = clip.as_ref().map_or(1, |c| c.source_channels);
    let partial = if !audio || clip.is_some() { None } else { s.media.partial(path) };
    let peaks = clip.as_ref().map(|c| (&c.peaks, c.rate)).or(partial.as_ref().map(|(p, rate)| (&**p, *rate))).filter(|_| !image && b - a >= 1.0);
    let wave = peaks.map(|(peaks, rate)| {
        let span = (a as f64 / w as f64, b as f64 / w as f64);
        canvas(waveform(&s.project.tempo, item.position, peaks, rate, channels, (item.offset, item.length, item.channels), None, span, (b - a, wave_h), CYAN().alpha(0.8), None, 1.0)).absolute(a, 0.0).size(b - a, wave_h)
    });
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    exact(
        col()
            .key(key)
            .absolute(x + x_offset, y)
            .size(w, row_h - 10.0)
            .radius(7.0)
            .clip_rounded(7.0)
            .fill(PANEL().mix(CYAN(), 0.16).alpha(0.94))
            .border(1.0, CYAN().alpha(0.7))
            .child(row().h(18.0).px(6.0).center_y().fill(CYAN().alpha(0.22)).child(text(name).font(TINY).color(TEXT()).truncate()))
            .child(el().w_full().h(wave_h).children(thumbs).children(wave).children(loading.then(|| loading_badge(s.media.progress(path), a)))),
    )
}

/// Geometry that depends on edits, not the viewport. Keep this on the
/// UI thread and compute fades only for tracks the virtual list mounts.
#[derive(Default)]
pub(crate) struct ArrangeCache {
    revision: Option<(u64, bool)>,
    fades: HashMap<TrackId, Rc<[(f64, f64)]>>,
    folders: Option<Rc<HashMap<TrackId, Vec<usize>>>>,
    end: Option<f64>,
}

impl State {
    fn timeline_cache(&self) -> std::cell::RefMut<'_, ArrangeCache> {
        let mut cache = self.lives.arrange_cache.borrow_mut();
        let revision = Some((self.changes, self.project.auto_crossfade));
        if cache.revision != revision {
            *cache = ArrangeCache { revision, ..Default::default() };
        }
        cache
    }
}

fn lane(s: &State, t: &Track, info: &RowInfo, rows: &Rc<[TrackId]>, dragged: Option<&Dragged>, children: &[usize]) -> El {
    let id = t.id;
    let color = track_rgb(t.color);
    let landing = || dragged.into_iter().flat_map(Dragged::all).filter(move |m| m.0.track != id && m.1 == id);
    let target = landing().next().is_some();
    let tint = if target { color.alpha(0.08) } else if s.track_selected(id) { color.alpha(0.05) } else { fg(0.0) };
    let mut l = el().key(format!("lane-{}", id.0)).grow(1.0).h_full().clip_rounded(0.0).fill(tint);
    if info.folder && !children.is_empty() {
        l = l.child(overview::tiles(s, base_h(t), overview::Source::Folder(t.id, children)));
    }
    let (first, last) = (s.project.tempo.bar_start(s.view), s.project.tempo.bar_start(padded_end(s)));
    if let Some((_, a, b)) = s.midi_draw.filter(|d| d.0 == id) {
        let (x0, x1) = (x_of(s, a.min(b)), x_of(s, a.max(b)));
        l = l.child(
            el().key(format!("midi-draw-{}", id.0))
                .absolute(x0, 2.0)
                .size((x1 - x0).max(2.0), base_h(t) - 4.0)
                .radius(6.0)
                .fill(VIOLET().alpha(0.18))
                .border(1.5, VIOLET().alpha(0.8)),
        );
    }
    let fades = if s.playing {
        let mut cache = s.timeline_cache();
        let entry = cache.fades.entry(id).or_default();
        if entry.len() != t.items.len() { *entry = t.fades_with(s.project.auto_crossfade).into(); }
        entry.clone()
    } else {
        t.fades_with(s.project.auto_crossfade).into()
    };
    if let Some(f) = &t.fixed_lanes {
        for k in 1..f.lanes.len() {
            l = l.child(el().absolute(0.0, 5.0 + k as f32 * info.layout.fixed_h - 2.0).w_full().h(1.0).fill(fg(0.06)));
        }
    }
    for (index, item) in t.items.iter().enumerate() {
        if item.end() >= first && item.position <= last || dragged.is_some_and(|d| d.of(ItemRef { track: id, index }).is_some()) {
            l = l.child(item_el(s, t, index, info, rows, fades[index], dragged));
        }
    }
    if let Some(f) = t.fixed_lanes.as_ref().filter(|f| !f.hide_buttons) {
        for (k, lane) in f.lanes.iter().enumerate() {
            let name = f.name(k);
            l = l.child(
                row()
                    .key(format!("fixed-lane-{}-{k}", id.0))
                    .absolute(4.0, 5.0 + k as f32 * info.layout.fixed_h + 2.0)
                    .h(16.0)
                    .px(6.0)
                    .center_y()
                    .radius(5.0)
                    .role("switch")
                    .fill(if lane.plays { color.alpha(0.55) } else { PANEL().alpha(0.85) })
                    .border(1.0, if lane.plays { color } else { fg(0.12) })
                    .hover_fill(if lane.plays { color.alpha(0.7) } else { fg(0.1) })
                    .label(format!("Lane {name}: click to play it alone, Ctrl click to play it as well or not"))
                    .child(text(name.into_owned()).font(TINY).color(if lane.plays { TEXT() } else { DIM() }))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        let add = tx.mods().ctrl || tx.mods().cmd;
                        s.play_fixed_lane(id, k, add);
                    }),
            );
        }
    }
    if let Some(f) = &t.fixed_lanes {
        l = lane_marks(s, t, f, info, l, first, last);
    }
    if !s.razor.is_empty() {
        l = razor_areas(s, t, info, rows, l);
    }
    let lead = dragged.map(|d| d.drag.item);
    let key = |what: &str, r: ItemRef, item: &Item| if lead == Some(r) { what.to_string() } else { format!("{what}-{}", item.id.0) };
    for (from, _, next) in landing() {
        let src = s.project.track(from.track);
        let tint = track_rgb(next.shown_color(src.map_or(t.color, |f| f.color)));
        l = l.child(exact(el().key(key("drop-landing", from, next)).absolute(pos_x(s, next.position), 5.0).size(span_w(s, next.position, next.end()).max(6.0), base_h(t) - 10.0).radius(7.0).fill(tint.alpha(0.3)).border(1.5, fg(0.85))));
    }
    if let Some(d) = dragged.filter(|d| d.drag.act.copies()) {
        for (r, _, _) in d.all().filter(|m| m.0.track == id) {
            let Some(i) = s.item(r) else { continue };
            l = l.child(exact(el().key(key("copy-source", r, i)).absolute(pos_x(s, i.position), 5.0).size(span_w(s, i.position, i.end()).max(6.0), info.layout.row_h - 10.0).radius(6.0).fill(color.alpha(0.14)).border(1.0, color.alpha(0.5))));
        }
    }
    if let Some((Some(over), at)) = s.drop_hover
        && over == id
    {
        l = l.child(match &s.drop_file {
            Some(path) => drop_ghost(s, "drop-ghost", path, at, 0.0, 5.0, base_h(t)),
            None => exact(el().absolute(pos_x(s, at), 2.0).size(2.0, base_h(t) - 4.0).fill(CYAN()).box_shadow(glow(CYAN(), 10.0, 0.8))),
        });
    }
    for (k, p) in s.pending.iter().enumerate().filter(|(_, p)| p.track == Some(id)) {
        l = l.child(drop_ghost(s, &format!("pending-{k}"), &p.path, p.position, 0.0, 5.0, base_h(t)));
    }
    if let Some((_, lane, (a, b))) = s.lane_swipe.filter(|w| w.0 == id && info.layout.fixed > 0) {
        let (x0, x1) = (pos_x(s, a), pos_x(s, b));
        l = l.child(exact(
            el().key(format!("lane-swipe-{}", id.0))
                .motion(Spring::NONE)
                .absolute(x0, 5.0 + lane as f32 * info.layout.fixed_h)
                .size((x1 - x0).max(2.0), info.layout.fixed_h - 4.0)
                .radius(4.0)
                .fill(CYAN().alpha(0.16))
                .border(1.5, CYAN().alpha(0.9)),
        ));
    }
    if let Some(w) = s.swipe.filter(|w| w.track == id) {
        let (x0, x1) = (pos_x(s, w.span.0), pos_x(s, w.span.1));
        l = l.child(exact(
            el().key(format!("swipe-{}", id.0))
                .motion(Spring::NONE)
                .absolute(x0, 5.0 + 18.0 + w.take as f32 * info.layout.lane_h)
                .size((x1 - x0).max(2.0), info.layout.lane_h)
                .radius(4.0)
                .fill(fg(0.16))
                .border(1.5, fg(0.8)),
        ));
    }
    if let (Some((a, b)), Some(rec)) = (s.rec_span, s.recording.as_ref())
        && rec.tracks.contains(&id)
    {
        let (x0, x1) = (pos_x(s, a), pos_x(s, b));
        let label = format!("{} · {}", if rec.looping.is_some() { "Recording takes" } else { "Recording" }, t.name);
        let wave_h = base_h(t) - 4.0 - 24.0;
        l = l.child(exact(
            el()
                .key(format!("rec-{}", id.0))
                .absolute(x0, 2.0)
                .size((x1 - x0).max(2.0), base_h(t) - 4.0)
                .radius(6.0)
                .clip_rounded(6.0)
                .fill(PANEL().mix(REC(), 0.22).alpha(0.88))
                .border(1.0, REC().alpha(0.7))
                .opacity(1.0)
                .box_shadow(glow(REC(), 14.0, 0.5))
                .child(row().absolute(0.0, 0.0).w_full().h(20.0).px(8.0).gap(6.0).center_y().fill(REC().alpha(0.3)).child(kit::dot(REC(), 7.0)).child(text(label).font(SMALL).color(TEXT()).truncate()))
                .children(live_wave(s, id, None, x0, wave_h, REC().mix(fg(1.0), 0.45)).map(|w| el().absolute(0.0, 20.0).w_full().h(wave_h).child(w)))
                .children(rec.midi.contains(&id).then(|| live_notes(s, &rec.notes, x0, x1 - x0, wave_h, REC().mix(fg(1.0), 0.55)))),
        ));
    }
    if let Some(c) = &s.collab {
        for r in c.live.iter().filter(|r| r.track == id && r.done.is_none()) {
            let who = c.person(r.by);
            let color = who.map_or(VIOLET(), |p| rgb(p.color));
            let end = r.notes.iter().map(|n| n.end).fold(r.start + r.per * r.peaks.len() as f64, f64::max);
            let (x0, x1) = (pos_x(s, r.start), pos_x(s, end));
            let wave_h = base_h(t) - 4.0 - 24.0;
            l = l.child(exact(
                el().key(format!("rec-{}-{}", r.by, id.0))
                    .absolute(x0, 2.0)
                    .size((x1 - x0).max(2.0), base_h(t) - 4.0)
                    .radius(6.0)
                    .clip_rounded(6.0)
                    .fill(PANEL().mix(color, 0.22).alpha(0.88))
                    .border(1.0, color.alpha(0.7))
                    .label(format!("{} recording", who.map_or("Someone", |p| p.name.as_str())))
                    .child(row().gap(5.0).center_y().absolute(8.0, 4.0).child(kit::dot(REC(), 6.0)).child(text(who.map_or("Someone", |p| p.name.as_str()).to_string()).font(SMALL).color(color).truncate()))
                    .children(peaks_wave(s, r.start, r.per, &r.peaks, x0, wave_h, color.mix(fg(1.0), 0.45)).map(|w| el().absolute(0.0, 20.0).w_full().h(wave_h).child(w)))
                    .children((!r.notes.is_empty()).then(|| live_notes(s, &r.notes, x0, x1 - x0, wave_h, color.mix(fg(1.0), 0.45)))),
            ));
        }
    }
    if let Some(ButtonDrag::Marquee { act, from, to }) = s.button_drag
        && let (Some(i), Some(j), Some(k)) = (rows.iter().position(|&r| r == from.0), rows.iter().position(|&r| r == to.0), rows.iter().position(|&r| r == id))
        && (i.min(j)..=i.max(j)).contains(&k)
    {
        let (x0, x1) = (x_of(s, from.1.min(to.1)), x_of(s, from.1.max(to.1)));
        let tone = if act == Act::MarqueeZoom { AMBER() } else { CYAN() };
        l = l.child(exact(el().key("marquee").motion(Spring::NONE).absolute(x0, 1.0).size((x1 - x0).max(1.0), base_h(t) - 2.0).fill(tone.alpha(0.12)).border(1.0, tone.alpha(0.8))));
    }
    let rows_for_razor = rows.clone();
    l.on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| wheel(s, e, tx, false))
    .on_magnify(magnify)
    .on_smart_magnify(|s: &mut State, _, _, tx: &mut Tx| fit(s, tx))
    .pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Secondary, rune_ui::PointerButton::Middle])
    .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
        _ if tx.button() != rune_ui::PointerButton::Primary => button_drag(s, id, &rows_for_razor, d, tx),
        Phase::Down if crate::kit::double(d.clicks) => {
            let t = &s.project.tempo;
            let bar = t.to_bars(secs_free(s, d.x)).floor();
            let (a, b) = (t.bar_start(bar), t.bar_start(bar + 1.0));
            s.insert_midi_item(id, a, b);
        }
        Phase::Down if matches!(mouse::act(&s.settings, "empty", mouse::combo(tx.mods())), Act::Razor | Act::RazorAdd) => {
            let add = mouse::act(&s.settings, "empty", mouse::combo(tx.mods())) == Act::RazorAdd;
            razor_start(s, id, d.x, d.y, add);
        }
        Phase::Move if matches!(s.razor_drag, Some(RazorDrag::Draw { .. })) => {
            let (to, y) = track_at(s, &rows_for_razor, id, d.start_y + d.dy);
            razor_to(s, to, d.x, y);
        }
        Phase::Up if matches!(s.razor_drag, Some(RazorDrag::Draw { .. })) => s.razor_drag = None,
        Phase::Down if mouse::act_for(&s.settings, "empty", tx.mods()).draws() => {
            let act = mouse::act_for(&s.settings, "empty", tx.mods());
            let source = s.item.filter(|_| !matches!(act, Act::DrawMidi | Act::DrawMidiFree));
            s.draw_copy = source.map(|r| (r, matches!(act, Act::DrawCopyPooled | Act::DrawCopyPooledFree)));
            s.selected = Some(id);
            let at = if act.free() { secs_free(s, d.x) } else { secs_at(s, d.x) };
            s.midi_draw = Some((id, at, at));
        }
        Phase::Move if s.midi_draw.is_some() => {
            let free = mouse::act_for(&s.settings, "empty", tx.mods()).free();
            let at = if free { secs_free(s, d.x) } else { secs_at(s, d.x) };
            if let Some((_, _, to)) = s.midi_draw.as_mut() {
                *to = at;
            }
        }
        Phase::Up if s.midi_draw.is_some() => {
            let Some((track, a, b)) = s.midi_draw.take() else { return };
            let copy = s.draw_copy.take();
            let (a, b) = (a.min(b), a.max(b));
            if d.cancelled() {
                return;
            }
            if d.dx.abs() <= 3.0 {
                empty_click(s, d.x, mouse::act_for(&s.settings, "empty-click", tx.mods()), Clicked::Tracks);
                return;
            }
            if let Some((source, pooled)) = copy {
                draw_copies(s, track, source, a, b, pooled);
            } else if b - a > 1e-6 {
                s.item = None;
                s.insert_midi_item(track, a, b);
            }
        }
        _ => {
            if d.phase == Phase::Down {
                s.selected = Some(id);
                s.razor.clear();
            }
            select_time(s, d, d.x, tx.mods(), Clicked::Tracks);
        }
    })
    .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
        let at = secs_free(s, p.x);
        menus::lane_context(s, id, Some(at), p.window(), tx);
    })
    .on_payload_drop_as(move |s: &mut State, m: &MediaDrag, pt: PointerEvent, _| {
        s.drop_hover = None;
        let at = secs_at(s, pt.x);
        s.add_media(&m.0, Some(id), at);
    })
    .on_payload_hover(move |s: &mut State, h: &PayloadHover, _| drop_hover(s, Some(id), h, 0.0))
    .on_drop_files(move |s: &mut State, files, tx| {
        let at = tx.drop_point().map_or(s.cursor, |pt| secs_at(s, pt.x));
        s.drop_files(files, Some(id), at);
    })
    .accepts_files(crate::media::droppable)
}

/// The fixed lane under `y` points into track `id`'s row, when it has fixed lanes.
fn lane_under(s: &State, id: TrackId, y: f32) -> Option<u16> {
    let t = s.project.track(id)?;
    let l = RowLayout::of(s, t);
    (l.fixed > 0).then(|| ((y - 5.0) / l.fixed_h).floor().clamp(0.0, l.fixed as f32 - 1.0) as u16)
}

/// The track `y` points below the top of track `from`'s row lands in, and how far into it.
fn track_at(s: &State, rows: &[TrackId], from: TrackId, y: f32) -> (TrackId, f32) {
    let hs = heights(s, rows);
    let gap = |id: TrackId| s.project.track(id).map_or(0.0, spacer_h);
    let Some(i) = rows.iter().position(|&t| t == from) else { return (from, y) };
    let mut top: f32 = -hs[..i].iter().sum::<f32>() - gap(from);
    for (k, h) in hs.iter().enumerate() {
        if y < top + h || k + 1 == hs.len() {
            return (rows[k], y - top - gap(rows[k]));
        }
        top += h;
    }
    (from, y)
}

/// Start drawing a razor area at `x`, `y` points into track `id`'s lane, over the areas there
/// are with `add`, or in place of them.
fn razor_start(s: &mut State, id: TrackId, x: f32, y: f32, add: bool) {
    let base = if add { std::mem::take(&mut s.razor) } else { Vec::new() };
    let start = secs_at(s, x);
    let lane = lane_under(s, id, y);
    s.razor.clone_from(&base);
    s.razor_drag = Some(RazorDrag::Draw { base, track: id, start, lane });
    s.selected = Some(id);
    s.item = None;
    s.picked_items.clear();
}

/// Stretch the razor area being drawn to `x` on track `to`, `y` points into its row.
fn razor_to(s: &mut State, to: TrackId, x: f32, y: f32) {
    let Some(RazorDrag::Draw { base, track, start, lane }) = s.razor_drag.take() else { return };
    let end = secs_at(s, x);
    let lanes = lane.zip(lane_under(s, to, y)).filter(|_| to == track);
    let new = s.razor_span(track, to, start, end, lanes);
    s.set_razor(&base, new);
    s.razor_drag = Some(RazorDrag::Draw { base, track, start, lane });
}

/// Track `t`'s razor areas, and those its media lead carries to it, over its lane: dragging
/// one moves, or copies, what all of them hold.
fn razor_areas(s: &State, t: &Track, info: &RowInfo, rows: &Rc<[TrackId]>, mut l: El) -> El {
    let id = t.id;
    let shift = match s.razor_drag {
        Some(RazorDrag::Move { dx, .. }) => dx,
        _ => 0.0,
    };
    let drawn = s.razor.len();
    for (k, a) in s.razor_areas().into_iter().enumerate().filter(|(_, a)| a.track == id) {
        let (x0, x1) = (pos_x(s, a.start) + shift, pos_x(s, a.end) + shift);
        let (y, h) = match a.lanes {
            Some((p, q)) if info.layout.fixed > 0 => (3.0 + p as f32 * info.layout.fixed_h, (q - p + 1) as f32 * info.layout.fixed_h),
            _ => (1.0, info.layout.row_h - 2.0),
        };
        let own = k < drawn;
        let rows = rows.clone();
        let start = a.start;
        l = l.child(exact(
            el().key(format!("razor-{}-{k}", id.0))
                .absolute(x0, y)
                .size((x1 - x0).max(2.0), h)
                .radius(3.0)
                .fill(fg(if own { 0.16 } else { 0.1 }))
                .border(1.0, fg(if own { 0.7 } else { 0.4 }))
                .label("Razor edit area: drag to move what it holds, Ctrl drag to copy")
                .cursor(Cursor::Grab)
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
                    Phase::Down => {
                        let act = mouse::act(&s.settings, "razor", mouse::combo(tx.mods()));
                        s.razor_drag = Some(RazorDrag::Move { dx: 0.0, dy: 0.0, copy: act.copies() });
                    }
                    Phase::Move => {
                        if let Some(RazorDrag::Move { dx, dy, .. }) = s.razor_drag.as_mut() {
                            (*dx, *dy) = (d.dx, d.dy);
                        }
                    }
                    Phase::Up => {
                        let Some(RazorDrag::Move { copy, .. }) = s.razor_drag.take() else { return };
                        if d.cancelled() || (d.dx.abs() < 3.0 && d.dy.abs() < 3.0) {
                            return;
                        }
                        let free = mouse::act(&s.settings, "razor", mouse::combo(tx.mods())).free();
                        let x = pos_x(s, start) + d.dx;
                        let to = if free { secs_free(s, x) } else { secs_at(s, x) };
                        let (land, _) = track_at(s, &rows, id, d.start_y + d.dy);
                        s.razor_move(to - start, rows_moved(&rows, id, land), copy);
                    }
                }),
        ));
    }
    l
}

/// The track a razor area on automation lane `lane` names, [`TrackId::MASTER`] for the
/// master's, and the target of the lane.
fn razor_lane(s: &State, lane: super::curve::LaneId) -> Option<(TrackId, daw_core::Target)> {
    let super::curve::LaneId::Auto(owner, i) = lane else { return None };
    let target = s.project.lanes(owner)?.get(i)?.target;
    Some((owner.unwrap_or(TrackId::MASTER), target))
}

/// Alt-drag on automation lane `lane` draws a razor area on that lane alone,
/// including on the master.
/// Return whether this handled the drag.
pub(crate) fn razor_on_lane(s: &mut State, lane: super::curve::LaneId, d: &Drag, tx: &mut Tx) -> bool {
    match d.phase {
        Phase::Down => {
            let act = mouse::act(&s.settings, "empty", mouse::combo(tx.mods()));
            let Some((id, target)) = razor_lane(s, lane).filter(|_| matches!(act, Act::Razor | Act::RazorAdd)) else { return false };
            let at = secs_at(s, d.x);
            s.razor_envelope_start(id, target, at, act == Act::RazorAdd);
            true
        }
        _ if !matches!(s.razor_drag, Some(RazorDrag::Envelope { .. })) => false,
        Phase::Move => {
            let at = secs_at(s, d.x);
            s.razor_envelope_to(at);
            true
        }
        Phase::Up => {
            s.razor_drag = None;
            true
        }
    }
}

/// The razor areas over automation lane `lane`: those drawn on it, and those over its whole
/// track. Dragging one drawn on it moves (or with Ctrl copies) its points along the timeline.
pub(crate) fn lane_razors(s: &State, lane: super::curve::LaneId, h: f32) -> Vec<El> {
    if s.razor.is_empty() {
        return Vec::new();
    }
    let Some((id, target)) = razor_lane(s, lane) else { return Vec::new() };
    let super::curve::LaneId::Auto(_, i) = lane else { return Vec::new() };
    let shift = match s.razor_drag {
        Some(RazorDrag::Move { dx, .. }) => dx,
        _ => 0.0,
    };
    s.razor_areas()
        .into_iter()
        .enumerate()
        .filter(|(_, a)| a.track == id && (a.envelope == Some(target) || a.envelope.is_none() && a.lanes.is_none()))
        .map(|(k, a)| {
            let (x0, x1) = (pos_x(s, a.start) + shift, pos_x(s, a.end) + shift);
            let start = a.start;
            el().key(format!("razor-env-{}-{i}-{k}", id.0))
                .absolute(x0, 1.0)
                .size((x1 - x0).max(2.0), h - 2.0)
                .radius(3.0)
                .fill(fg(0.16))
                .border(1.0, fg(0.7))
                .label("Razor edit area: drag to move what it holds, Ctrl drag to copy")
                .cursor(Cursor::Grab)
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
                    Phase::Down => {
                        let act = mouse::act(&s.settings, "razor", mouse::combo(tx.mods()));
                        s.razor_drag = Some(RazorDrag::Move { dx: 0.0, dy: 0.0, copy: act.copies() });
                    }
                    Phase::Move => {
                        if let Some(RazorDrag::Move { dx, .. }) = s.razor_drag.as_mut() {
                            *dx = d.dx;
                        }
                    }
                    Phase::Up => {
                        let Some(RazorDrag::Move { copy, .. }) = s.razor_drag.take() else { return };
                        if d.cancelled() || d.dx.abs() < 3.0 {
                            return;
                        }
                        let free = mouse::act(&s.settings, "razor", mouse::combo(tx.mods())).free();
                        let x = pos_x(s, start) + d.dx;
                        let to = if free { secs_free(s, x) } else { secs_at(s, x) };
                        s.razor_move(to - start, 0, copy);
                    }
                })
        })
        .collect()
}

/// What a fixed lane track's lanes show over its items: the parts later lanes mask, dimmed, and
/// the comp lane's areas, marked on the lanes they came from.
fn lane_marks(s: &State, t: &Track, f: &daw_core::project::FixedLanes, info: &RowInfo, mut l: El, first: f64, last: f64) -> El {
    let fh = info.layout.fixed_h;
    let lane_y = |k: u16| 5.0 + k.min(info.layout.fixed as u16 - 1) as f32 * fh;
    if f.mask {
        let heard = t.heard(s.project.auto_crossfade);
        for (k, item) in t.items.iter().enumerate().filter(|(_, i)| t.plays(i) && i.end() >= first && i.position <= last) {
            let gap = |a: f64, b: f64, n: usize, l: El| {
                if b - a <= 1e-6 {
                    return l;
                }
                let (x0, x1) = (pos_x(s, a), pos_x(s, b));
                l.child(el().key(format!("masked-{}-{n}", item.id.0)).absolute(x0, lane_y(item.lane)).size((x1 - x0).max(1.0), fh - 4.0).radius(4.0).fill(BG().alpha(0.55)).label("Masked by a later lane"))
            };
            let (mut at, mut n) = (item.position, 0);
            let from = heard.partition_point(|h| h.index < k);
            for h in heard[from..].iter().take_while(|h| h.index == k) {
                l = gap(at, h.item.position, n, l);
                n += 1;
                at = at.max(h.item.end());
            }
            l = gap(at, item.end(), n, l);
        }
    }
    let onto = f.comp_on();
    let id = t.id;
    let lanes = f.lanes.len();
    for (k, c) in f.comp.iter().enumerate() {
        let c = s.comp_drag.filter(|d| d.0 == id && d.1 == k).map_or(*c, |d| d.2);
        if c.end < first || c.start > last {
            continue;
        }
        let (x0, x1) = (pos_x(s, c.start), pos_x(s, c.end));
        let w = (x1 - x0).max(2.0);
        let held = *f.comp.get(k).unwrap_or(&c);
        let edge = |start: bool| {
            el().absolute(if start { 0.0 } else { (w - 5.0).max(0.0) }, 0.0)
                .size(5.0, fh - 4.0)
                .cursor(Cursor::ResizeEw)
                .role("slider")
                .label(if start { "Comp area start: drag to recomp" } else { "Comp area end: drag to recomp" })
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                    let free = mouse::act(&s.settings, "edge", mouse::combo(tx.mods())).free();
                    let x = pos_x(s, if start { held.start } else { held.end }) + d.dx;
                    let at = if free { secs_free(s, x) } else { secs_at(s, x) };
                    let to = if start { CompArea { start: at.min(held.end), ..held } } else { CompArea { end: at.max(held.start), ..held } };
                    comp_drag(s, id, k, to, d);
                })
        };
        l = l.child(
            el().key(format!("comp-area-{}-{k}", id.0))
                .absolute(x0, lane_y(c.lane))
                .size(w, fh - 4.0)
                .radius(4.0)
                .fill(CYAN().alpha(0.06))
                .border(1.5, CYAN().alpha(0.7))
                .cursor(Cursor::Grab)
                .role("button")
                .label(format!("Comp area: lane {} plays here on lane {}; drag to move it, drag its edges to resize it", f.name(c.lane as usize), f.name(onto as usize)))
                .child(edge(true))
                .child(edge(false))
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                    let free = mouse::act(&s.settings, "item", mouse::combo(tx.mods())).free();
                    let x = pos_x(s, held.start) + d.dx;
                    let at = if free { secs_free(s, x) } else { secs_at(s, x) };
                    let lane = (held.lane as i32 + (d.dy / fh).round() as i32).clamp(0, lanes as i32 - 1) as u16;
                    let lane = if lane == onto { held.lane } else { lane };
                    comp_drag(s, id, k, CompArea { start: at, end: at + (held.end - held.start), lane }, d);
                }),
        );
        l = l.child(el().key(format!("comp-mark-{}-{k}", id.0)).absolute(x0, lane_y(onto) + fh - 8.0).size(w, 3.0).radius(1.5).fill(CYAN().alpha(0.8)));
    }
    l
}

/// Drag `d` taking track `id`'s comp area `k` to `to`, recomping when it lets go.
fn comp_drag(s: &mut State, id: TrackId, k: usize, to: CompArea, d: &Drag) {
    match d.phase {
        Phase::Down => s.comp_drag = None,
        Phase::Move if d.dx.abs() >= 3.0 || d.dy.abs() >= 3.0 || s.comp_drag.is_some() => s.comp_drag = Some((id, k, to)),
        Phase::Move => {}
        Phase::Up => {
            let Some((id, k, to)) = s.comp_drag.take() else { return };
            if !d.cancelled() {
                s.move_comp_area(id, k, to);
            }
        }
    }
}

/// A track's FX chain being dragged by its FX button.
struct ChainDrag(TrackId);

fn track_row(s: &State, t: &Track, rows: &Rc<[TrackId]>, info: &RowInfo, dragged: Option<&Dragged>, children: &[usize], deepest: usize) -> El {
    let indent = folder_indent(s.track_panel_width(), info.depth, deepest);
    let id = t.id;
    let index = info.shown;
    let row_h = info.layout.row_h;
    // Curves and comp overlays are clipped to the current viewport.
    if t.show_automation || t.fixed_lanes.is_some() { s.lives.follow_pad.set(0.); }
    let row = row()
        .key(format!("track-{}", id.0))
        .w_full()
        .h(row_h)
        .on_press(move |s: &mut State, tx: &mut Tx| s.click_track(id, tx.mods()))
        .on_secondary_press(move |s: &mut State, at, tx| menus::track_context(s, id, at, tx))
        .child(header(s, t, *info, indent).on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down && crate::kit::double(d.clicks) {
                if s.name_hover == Some(id) {
                    s.start_rename(id, tx);
                } else {
                    let act = mouse::act_for(&s.settings, "tcp-double", tx.mods());
                    s.track_items_double(id, act);
                }
                return;
            }
            super::reorder(s, d, tx, id, index, ROW_H, super::DragFrom::Arrange)
        }))
        .child(if t.frozen.is_some() { lane(s, t, info, rows, dragged, children).opacity(0.55) } else { lane(s, t, info, rows, dragged, children) })
        .child(el().key("row-line").absolute(0.0, row_h - 1.0).w_full().h(1.0).fill(fg(0.05)))
        .child(resize_handle(s, t, row_h))
        .children(s.spacer_move.is_some_and(|(from, to)| to == Some(id) && from != id).then(|| el().key(format!("spacer-drop-{}", id.0)).absolute(0.0, 0.0).w_full().h(3.0).fill(CYAN())))
        .children((s.device_hover == Some(Target::Track(id))).then(|| exact(el().key("device-hover").absolute(0.0, 0.0).w_full().h(row_h).fill(CYAN().alpha(0.06)).border(1.5, CYAN().alpha(0.6)))));
    let row = super::devices::target(row, Target::Track(id));
    let autos = super::automation::rows(s, t, s.track_panel_width() - indent, s.lives.lane_width.get());
    let autos = if indent == 0. { autos } else { autos.into_iter().map(|lane| lane.pl(indent)).collect() };
    let row = if autos.is_empty() && t.spacer.is_none() { row } else { col().key(format!("track-box-{}", id.0)).w_full().children(t.spacer.map(|h| spacer(s, t, h, rows))).child(row).children(autos) };
    super::hide(s, row, id, super::DragFrom::Arrange)
}

/// Where a spacer dragged to `y` points below the top of track `from`'s spacer would land:
/// above the track whose upper half is under the pointer, or above the one after it.
fn spacer_target(s: &State, rows: &[TrackId], from: TrackId, y: f32) -> Option<TrackId> {
    let gap = s.project.track(from).map_or(0.0, spacer_h);
    let (t, into) = track_at(s, rows, from, y - gap);
    let k = rows.iter().position(|&r| r == t)?;
    let h = s.project.track(t).map_or(ROW_H, |t| RowLayout::of(s, t).row_h);
    if into < h / 2.0 { Some(t) } else { rows.get(k + 1).copied() }
}

/// The visual spacer above a track: drag it to move it between other tracks, drag its lower
/// edge to resize it, double click it for the default height, right click it to take it away.
fn spacer(s: &State, t: &Track, h: f32, rows: &Rc<[TrackId]>) -> El {
    let id = t.id;
    let rows = rows.clone();
    let moving = s.spacer_move.is_some_and(|(from, _)| from == id);
    let active = s.spacer_resize.is_some_and(|(r, _)| r == id);
    let handle = el()
        .key(format!("spacer-resize-{}", id.0))
        .absolute(0.0, h - 4.0)
        .w(s.track_panel_width())
        .h(7.0)
        .fill(if active { CYAN().alpha(0.5) } else { fg(0.0) })
        .hover_fill(fg(0.12))
        .cursor(Cursor::ResizeNs)
        .role("slider")
        .label(format!("Spacer above {}: drag to resize", t.name))
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            let Some(was) = s.project.track(id).and_then(|t| t.spacer) else { return };
            match d.phase {
                Phase::Down => {
                    s.spacer_resize = Some((id, was));
                    s.gesture("Spacer height", Edit::Spacer { id, height: Some(was) }, Gesture::Begin);
                }
                Phase::Move => {
                    let Some((_, from)) = s.spacer_resize else { return };
                    s.gesture("Spacer height", Edit::Spacer { id, height: Some(from + d.dy) }, Gesture::Update);
                }
                Phase::Up => {
                    s.spacer_resize = None;
                    s.gesture("Spacer height", Edit::Spacer { id, height: Some(was) }, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit });
                }
            }
        });
    el().key(format!("spacer-{}", id.0))
        .w_full()
        .h(h)
        .fill(if moving { CYAN().alpha(0.25) } else { fg(0.015) })
        .cursor(if moving { Cursor::Grabbing } else { Cursor::Grab })
        .role("separator")
        .label("Track spacer: drag it between other tracks to move it, drag its lower edge to resize, double click for the default height, right click to remove")
        .on_drag(move |s: &mut State, d: &mut Drag, _| match d.phase {
            Phase::Down => s.spacer_move = Some((id, None)),
            Phase::Move => s.spacer_move = Some((id, spacer_target(s, &rows, id, d.start_y + d.dy).filter(|&to| to != id))),
            Phase::Up => {
                let to = s.spacer_move.take().and_then(|(_, to)| to);
                if let (Some(to), false) = (to, d.cancelled()) {
                    s.move_spacer(id, to);
                }
            }
        })
        .on_double_press(move |s: &mut State| s.edit("Spacer height", Edit::Spacer { id, height: Some(daw_core::project::SPACER_H) }))
        .on_secondary_press(move |_: &mut State, at, tx| {
            let menu = PopupMenu::new().item(PopupItem::new("remove", "Remove spacer")).item(PopupItem::new("default", "Default height"));
            tx.popup_menu(menu, at, move |s: &mut State, picked, _| match picked {
                Some("remove") => s.edit("Remove spacer", Edit::Spacer { id, height: None }),
                Some("default") => s.edit("Spacer height", Edit::Spacer { id, height: Some(daw_core::project::SPACER_H) }),
                _ => {}
            });
        })
        .child(el().absolute(0.0, h - 1.0).w_full().h(1.0).fill(fg(0.05)))
        .child(handle)
}

/// The strip along a track's bottom edge: drag it to make the track taller or shorter, double
/// click it for the default height.
fn resize_handle(s: &State, t: &Track, bottom: f32) -> El {
    let id = t.id;
    let active = s.track_resize.is_some_and(|(r, _)| r == id);
    el().key(format!("track-resize-{}", id.0))
        .absolute(0.0, bottom - 2.0)
        .w(s.track_panel_width())
        .h(4.0)
        .fill(if active { CYAN().alpha(0.5) } else { fg(0.0) })
        .hover_fill(fg(0.12))
        .cursor(Cursor::ResizeNs)
        .role("slider")
        .label(format!("{} height: drag to resize, double click for the default", t.name))
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            let Some(t) = s.project.track(id) else { return };
            match d.phase {
                Phase::Down => {
                    s.track_resize = Some((id, base_h(t)));
                    s.gesture("Track height", Edit::Height { id, height: t.height }, Gesture::Begin);
                }
                Phase::Move => {
                    let Some((_, from)) = s.track_resize else { return };
                    s.gesture("Track height", Edit::Height { id, height: Some(from + d.dy) }, Gesture::Update);
                }
                Phase::Up => {
                    s.track_resize = None;
                    s.gesture("Track height", Edit::Height { id, height: t.height }, if d.cancelled() { Gesture::Cancel } else { Gesture::Commit });
                }
            }
        })
        .on_double_press(move |s: &mut State| s.edit("Track height", Edit::Height { id, height: None }))
}

/// The tempo track under the ruler: its name and the tempo at the playhead, then its line.
fn tempo_track(s: &State, width: f32) -> El {
    let head = row()
        .w(s.track_panel_width())
        .h_full()
        .px(16.0)
        .center_y()
        .justify_between()
        .fill(SIDE().alpha(0.4))
        .child(col().gap(3.0).child(text("Tempo").font(NAME).color(TEXT())).child(text("120.00 BPM · 4/4").key("tempo-now").font(MONO).color(FAINT()).live_text(&s.lives.tempo_line)))
        .child(ghost_button("tempo-hide", icon::CLOSE, 24.0, "Hide the tempo track").on_press(|s: &mut State| s.toggle_tempo()));
    col()
        .key("tempo-track")
        .w_full()
        .child(row().w_full().h(TEMPO_H).child(head).child(super::curve::lane(s, super::curve::LaneId::Tempo, "tempo-lane", width, TEMPO_H)))
        .child(el().w_full().h(1.0).fill(fg(0.07)))
}

// Scroll the existing scene as one unit while the newly exposed part is
// still covered. At a boundary rebuild just the arranger at the new origin.
pub(crate) fn move_viewport(s: &State) -> bool {
    let dx = bar_x(s, s.lives.follow_origin.get());
    if dx <= 0. && -dx < s.lives.follow_pad.get() && s.lives.timeline.is_mounted() {
        s.lives.follow_offset.set([dx, 0.]);
        let width = across_width(s, s.lives.lane_width.get());
        let scale = ScrollScale::new(width, span_bars(s), s.bars);
        s.lives.follow_thumb.set([scale.x(s.view) - scale.x(s.lives.follow_origin.get()), 0.]);
        true
    } else {
        s.lives.timeline.invalidate()
    }
}

fn padded_end(s: &State) -> f64 {
    s.view + f64::from(s.bars) * (1. + f64::from(s.lives.follow_pad.get() / s.lives.lane_width.get().max(1.)))
}

pub fn view(s: &State, height: f32) -> El {
    s.lives.follow_origin.set(s.view);
    s.lives.follow_thumb.set([0., 0.]);
    s.lives.follow_offset.set([0., 0.]);
    let glide = s.playing && s.settings.center_playhead && !s.is_recording() && s.collab.is_none()
        && !s.settings.show_tempo && s.razor.is_empty() && !s.project.master.show_automation
        && s.piano.inline.is_none() && s.pending.is_empty() && s.drop_hover.is_none() && s.midi_draw.is_none();
    s.lives.follow_pad.set(if glide { (s.lives.lane_width.get() * 0.2).min(128.) } else { 0. });
    let p = &s.project;
    let width = s.lives.lane_width.get();
    let header_row = row()
        .w_full()
        .h(header_h(s))
        .child(
            row()
                .w(s.track_panel_width())
                .h_full()
                .px(6.0)
                .center_y()
                .justify_between()
                .child(row().pl(6.0).gap(8.0).center_y()
                    .child(crate::kit::caption("Tracks"))
                    .child(text(p.tracks.len().to_string()).font(SMALL).color(DIM())))
                .child(ghost_button("add-track", icon::PLUS, 28.0, "Add track (Ctrl+T)").on_press(|s: &mut State| s.add_track())),
        )
        .child(ruler(s, width));

    let routing = p.routing();
    let rows: Vec<TrackId> = super::order_in(s, &routing);
    let audible = mix::audible_all(&routing);
    let listed = s.track_drag.map(|_| super::listed(s, &routing, super::DragFrom::Arrange));
    let shown: HashMap<TrackId, usize> = listed.as_ref().unwrap_or(&rows).iter().copied().enumerate().map(|(k, id)| (id, k)).collect();
    let info = |id: TrackId| {
        let index = routing.index(id);
        RowInfo {
            depth: routing.depth(id),
            audible: index.is_some_and(|k| audible[k]),
            folder: routing.is_folder(id),
            shown: shown.get(&id).copied().unwrap_or(0),
            index: index.unwrap_or(usize::MAX),
            layout: routing.track(id).map_or(RowLayout { wave_h: ROW_H - 28.0, takes: 0, lane_h: 0.0, row_h: ROW_H, track_h: ROW_H, fixed: 0, fixed_h: 0.0 }, |t| RowLayout::of(s, t)),
        }
    };
    let folder_media = if s.settings.hide_parent_audio_preview && s.settings.hide_parent_midi_preview {
        Rc::default()
    } else {
        s.timeline_cache().folders.get_or_insert_with(|| {
            let mut folders: HashMap<TrackId, Vec<usize>> = HashMap::new();
            for (index, t) in p.tracks.iter().enumerate() {
                if t.parent.is_none() || t.items.is_empty() { continue; }
                for folder in routing.ancestors(t.id) {
                    folders.entry(folder).or_default().push(index);
                }
            }
            Rc::new(folders)
        }).clone()
    };
    let infos: Rc<[RowInfo]> = rows.iter().map(|&id| info(id)).collect();
    let deepest = infos.iter().map(|i| i.depth).max().unwrap_or(0);
    let heights: Vec<f32> = infos.iter().map(|i| i.layout.track_h).collect();
    let rows_h: f32 = heights.iter().sum();
    let dragged: Rc<Option<Dragged>> = Rc::new(s.item_drag.and_then(|d| dragging(s, d, &rows, &heights)));
    let tail = el()
        .key("arrange-empty")
        .w_full()
        .grow(1.0)
        .min_h((height - header_h(s) - ROW_H).max(ROW_H))
        .role("button")
        .label("Drag to select time, double click to add a track")
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down && crate::kit::double(d.clicks) {
                s.add_track();
                return;
            }
            if d.phase == Phase::Down {
                s.selected = None;
                s.master_picked = false;
            }
            if d.start_x >= s.track_panel_width() {
                select_time(s, d, d.x - s.track_panel_width(), tx.mods(), Clicked::Below);
            }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| {
            if e.x < s.track_panel_width() { return panel_wheel(s, e, tx); }
            let mut e = e;
            e.x -= s.track_panel_width();
            wheel(s, e, tx, false)
        })
        .on_magnify(|s: &mut State, e: MagnifyEvent, tx: &mut Tx| {
            if e.x < s.track_panel_width() { return panel_magnify(s, e, tx); }
            let mut e = e;
            e.x -= s.track_panel_width();
            magnify(s, e, tx)
        });
    let tail = new_track_drops(tail, Target::NewTrack);
    let new_track = matches!(s.drop_hover, Some((None, _)));
    let device_new = s.device_hover == Some(Target::NewTrack);
    let tail = if p.tracks.is_empty() {
        tail.child(
            row().w_full().h_full().child(el().w(s.track_panel_width())).child(
                kit::empty_state(icon::WAVE, "No tracks yet", "Double click here or press Ctrl+T to add one.").child(kit::text_button("first-track", "Add track", Some(CYAN())).on_press(|s: &mut State| s.add_track())),
            ),
        )
    } else {
        tail
    };
    let below = 12.0;
    let tail = tail
        .children(new_track.then(|| s.drop_hover.zip(s.drop_file.as_ref()).map(|((_, at), path)| drop_ghost(s, "drop-ghost", path, at, s.track_panel_width(), below, ROW_H))).flatten())
        .children(device_new.then(|| exact(el().key("device-new-track").absolute(s.track_panel_width(), below).w_full().h(ROW_H - 10.0).radius(7.0).fill(CYAN().alpha(0.08)).border(1.0, CYAN().alpha(0.5)))));
    let tail = tail.children(s.pending.iter().filter(|p| p.track.is_none()).enumerate().map(|(k, p)| drop_ghost(s, &format!("pending-new-{k}"), &p.path, p.position, s.track_panel_width(), below + k as f32 * ROW_H, ROW_H)));
    let ghost = s.float().filter(|f| f.from == super::DragFrom::Arrange).and_then(|f| {
        let t = routing.track(f.id)?;
        let info = info(f.id);
        let parent = s.track_drag.map_or(t.parent, |d| super::drop_folder(s, &routing, &d));
        let depth = parent.map_or(0, |id| routing.depth(id) + 1);
        let at = s.track_drag.map_or_else(|| {
            let k = (f.place.max(0.0) as usize).min(heights.len() - 1);
            heights[..k].iter().sum::<f32>() + heights[k] * f.place.fract() + spacer_h(t)
        }, |d| d.top).clamp(0.0, (rows_h - info.layout.row_h).max(0.0));
        let destination = s.track_drag.map(|_| {
            let label = parent.and_then(|id| routing.track(id)).map_or_else(|| "Top level".to_owned(), |p| format!("Inside {}", p.name));
            row().key("track-drop-folder").absolute(s.track_panel_width() + 6.0, 2.0).h(24.0).px(8.0).radius(5.0).center_y().fill(PANEL()).border(1.0, CYAN())
                .child(text(label).font(SMALL).color(CYAN()).truncate().max_w(240.0))
        });
        Some(exact(
            el().key("track-ghost")
                .absolute(0.0, at)
                .size(s.track_panel_width(), info.layout.row_h)
                .fill(PANEL())
                .border(1.0, CYAN().alpha(0.35))
                .shadow(0.0, 18.0, SHADOW())
                .opacity(0.96)
                .child(header(s, t, RowInfo { depth, ..info }, folder_indent(s.track_panel_width(), depth, deepest)))
                .children(destination),
        ))
    });
    let ids: Rc<[TrackId]> = rows.into();
    let keys = ids.clone();
    let version = ids.clone();
    let tracks = col().key("track-rows").w_full().growth(rune_ui::GrowthSpec::default()).virtual_rows(
        ids.len(),
        ROW_H,
        move |_: &State, i| format!("row-{}", keys[i].0).into(),
        move |s: &State, i| s.project.tracks.get(infos[i].index).filter(|t| t.id == ids[i]).map_or_else(el, |t| track_row(s, t, &ids, &infos[i], (*dragged).as_ref(), folder_media.get(&t.id).map_or(&[], Vec::as_slice), deepest)),
    ).virtual_rows_version(&version[..]);
    let rows_y = s.lives.rows_y.clone();
    let rows = col()
        .key("rows")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune_ui::ScrollSpec::default())
        .on_scroll_offset(move |at| {
            rows_y.set(at.offset[1]);
        })
        .children(ghost)
        .child(col().key("rows-body").w_full().grow(1.0).child(tracks).child(tail));
    let right = super::edges::scroll_inset(s, daw_core::layout::Edge::Right);
    let bottom = super::edges::scroll_inset(s, daw_core::layout::Edge::Bottom);
    let rows = kit::inset_scroll_bar(rows, right);

    let tempo_lane = s.settings.show_tempo.then(|| tempo_track(s, width));
    let tempo_h = if tempo_lane.is_some() { TEMPO_H + 1.0 } else { 0.0 };
    let master_row = (!p.master.hide_in_arrange).then(|| super::master_row::view(s, ROW_H, width, overview::tiles(s, ROW_H, overview::Source::Master(&routing, &audible))));
    let master_h = if master_row.is_some() { super::master_row::height(s, ROW_H) } else { 0.0 };
    let grid_h = (height - header_h(s) - 1.0).max(rows_h + tempo_h + master_h);
    let bars = s.bars;
    let step = step_of(p, s.grid, width, bars, s.view);
    // One extra quarter-screen covers grid quantization, another lets
    // the live offset advance without exposing the edge of the canvas.
    let quarter = f64::from(bars) / 4.;
    let origin = (s.view / quarter).floor() * quarter;
    let grid_x = bar_x(s, origin);
    let visible_h = (height - header_h(s)).max(1.);
    let grid_key = (width.to_bits(), visible_h.to_bits(), origin.to_bits(), bars.to_bits(), step_key(step), tempo_key(&p.tempo));
    let play_color = CYAN();
    let head = Shape::new().fill(vec![[0.0, 0.0], [14.0, 0.0], [7.0, 12.0]], play_color).view_box(14.0, 12.0);
    let playhead = el()
        .key("playhead")
        .pin(Some(s.track_panel_width() - 140.0), Some(0.0), None, Some(0.0))
        .w(154.0)
        .live_offset(&s.lives.playhead)
        .child(el().pin(Some(139.0), Some(30.0 + lanes_extra(s)), None, Some(0.0)).w(2.0).fill(play_color))
        .child(
            el().key("playhead-handle")
                .absolute(126.0, 26.0 + lanes_extra(s))
                .size(28.0, 20.0)
                .cursor(if s.scrub.is_some() { Cursor::Grabbing } else { Cursor::Grab })
                .role("slider")
                .label("Playhead: drag to jog")
                .child(canvas(head).absolute(7.0, 4.0).size(14.0, 12.0))
                .on_drag(cursor_handle_drag),
        );
    let cursor_x = pos_x(s, s.cursor);

    el().key("arrange")
        .on_pointer_move_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            let near = p.x >= s.track_panel_width() && p.x < p.w - right - 16. && p.h - p.y <= bottom + SCROLL_REVEAL;
            s.lives.across_visibility.set(if near { 1. } else { 0. });
            tx.live_only();
        })
        .on_hover_change(|s: &mut State, inside, tx| {
            if !inside { s.lives.across_visibility.set(0.); }
            tx.live_only();
        })
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(0.0)
        .children((s.settings.ambient && !crate::theme::low_effects()).then(|| {
            el().key("ambient").absolute(s.track_panel_width(), header_h(s)).size(width, grid_h).fill(fg(0.0)).shader(crate::shaders::background(&s.lives.pulse, [CYAN(), VIOLET()], s.playing))
        }))
        .child(exact(el().absolute(s.track_panel_width(), header_h(s)).size(width, visible_h).clip_rounded(0.))
            .child(exact(el().absolute(grid_x, 0.).live_offset(&s.lives.follow_offset).size(width * 1.5, visible_h))
                .child(memo("grid", grid_key, || exact(canvas(grid(p, width * 1.5, visible_h, origin, bars * 1.5, step)).cache().size(width * 1.5, visible_h))))))
        .child(exact(el().absolute(s.track_panel_width(), header_h(s)).size(width, visible_h).clip_rounded(0.))
        .children(selection_x(s).map(|(x0, x1)| {
            el().key("selection")
                .motion(Spring::NONE)
                .absolute(x0, 0.).live_offset(&s.lives.follow_offset)
                .size(x1 - x0, grid_h)
                .fill(CYAN().alpha(0.06))
                .child(el().absolute(0.0, 0.0).size(1.0, grid_h).fill(CYAN().alpha(0.5)))
                .child(el().absolute(x1 - x0 - 1.0, 0.0).size(1.0, grid_h).fill(CYAN().alpha(0.5)))
        })))
        .child(col().w_full().h_full().child(header_row).child(el().w_full().h(1.0).fill(fg(0.07))).children(tempo_lane).children(master_row).child(rows))
        .child(exact(el().absolute(s.track_panel_width(), header_h(s)).size(width, visible_h).clip_rounded(0.))
        .children((0..p.markers.len()).filter_map(|i| {
            let x = pos_x(s, p.markers[i].position);
            (0.0..=width + s.lives.follow_pad.get()).contains(&x).then(|| exact(el().key(format!("marker-line-{i}")).absolute(x, 0.).live_offset(&s.lives.follow_offset).size(1.0, grid_h).fill(REC().alpha(0.4))))
        }))
        .children((cursor_x >= 0.).then(|| exact(el().key("edit-cursor").absolute(cursor_x, 0.).live_offset(&s.lives.follow_offset).size(1.0, grid_h).fill(fg(0.22))))))
        .children(others(s, width, grid_h))
        .child(header_divider(s))
        .child(playhead)
        .child(across_bar(s, across_width(s, width)).pin(Some(s.track_panel_width()), None, Some(right + 16.), Some(bottom)))
}

/// Keep previously visited empty space reachable when scrolling back toward the project.
fn span_bars(s: &State) -> f64 {
    if let Some((_, span)) = s.across_drag { return span; }
    let mut cache = s.timeline_cache();
    let end = cache.end.get_or_insert_with(|| s.project.tempo.to_bars(s.project.end()) * 1.1 + 4.0);
    *end = end.max(s.view + f64::from(s.bars));
    *end
}

// Map the scrollable range to the thumb's actual travel, including its minimum width.
struct ScrollScale {
    thumb: f32,
    travel: f32,
    range: f64,
}

impl ScrollScale {
    fn new(width: f32, span: f64, visible: f32) -> Self {
        let thumb = ((f64::from(visible) / span) as f32 * width).max(24.).min(width);
        Self { thumb, travel: width - thumb, range: (span - f64::from(visible)).max(0.) }
    }
    fn x(&self, view: f64) -> f32 {
        if self.range == 0. { return 0.; }
        (view / self.range).clamp(0., 1.) as f32 * self.travel
    }
    fn shifted(&self, start: f64, dx: f32) -> f64 {
        if self.travel <= 0. { return start; }
        (start + f64::from(dx) / f64::from(self.travel) * self.range).clamp(0., self.range)
    }
}

/// The scroll bar along the bottom of the timeline: drag the thumb, or press beside it to jump.
fn across_width(s: &State, width: f32) -> f32 {
    // Leave the vertical thumb reachable even at the bottom of its travel.
    (width - super::edges::scroll_inset(s, daw_core::layout::Edge::Right) - 16.).max(0.)
}

fn across_bar(s: &State, width: f32) -> El {
    let width = width.max(0.0);
    let scale = ScrollScale::new(width, span_bars(s), s.bars);
    let w = scale.thumb;
    let x = scale.x(s.view);
    let held = s.across_drag.is_some();
    let bar = row().key("across-bar").h(ACROSS_H);
    let bar = if held { bar } else { bar.live_opacity(&s.lives.across_visibility) };
    bar.child(
        el().key("across-track")
            .w(width)
            .h_full()
            .role("scrollbar")
            .label("Scroll the timeline")
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                let span = span_bars(s);
                let scale = ScrollScale::new(width, span, s.bars);
                match d.phase {
                    Phase::Down => {
                        let thumb = scale.x(s.view);
                        if !(thumb..=thumb + scale.thumb).contains(&d.x) {
                            s.view = scale.shifted(0., d.x - scale.thumb / 2.);
                            s.scroll(0.0);
                        }
                        s.across_drag = Some((s.view, span));
                    }
                    Phase::Move => {
                        if let Some((from, _)) = s.across_drag {
                            s.view = scale.shifted(from, d.dx);
                            s.scroll(0.0);
                        }
                    }
                    Phase::Up => s.across_drag = None,
                }
                tx.instant();
            })
            .child(exact(el().key("across-thumb").live_offset(&s.lives.follow_thumb).absolute(x, 2.0).size(w, ACROSS_H - 4.0).radius(5.0).fill(fg(if held { 0.7 } else { 0.42 })).hover_fill(fg(0.7)))),
    )
}

/// Where everyone else in the session is playing, as a line in their color with their name.
fn others(s: &State, width: f32, grid_h: f32) -> Vec<El> {
    let Some(c) = &s.collab else { return Vec::new() };
    c.presence
        .iter()
        .filter(|(peer, _)| **peer != c.me)
        .filter_map(|(peer, x)| {
            let p = c.person(*peer)?;
            let at = pos_x(s, x.playhead);
            (0.0..=width).contains(&at).then(|| {
                let color = rgb(p.color);
                [
                    exact(el().key(format!("playhead-{peer}")).absolute(s.track_panel_width() + at, header_h(s)).size(1.5, grid_h).fill(color.alpha(if x.playing { 0.85 } else { 0.45 }))),
                    exact(
                        el().key(format!("playhead-name-{peer}"))
                            .absolute(s.track_panel_width() + at + 1.5, header_h(s))
                            .px(5.0)
                            .py(1.0)
                            .radius(3.0)
                            .fill(color.alpha(0.9))
                            .child(text(p.name.clone()).font(TINY).color(BG()).max_w(110.0).truncate()),
                    ),
                ]
            })
        })
        .flatten()
        .collect()
}

#[cfg(test)]
mod snap_tests {
    use super::*;

    #[test]
    fn a_stereo_item_draws_its_left_over_its_right() {
        use daw_core::ChannelMode as M;
        let c = daw_media::Column { lo: -0.8, hi: 0.8, sides: [[-0.8, 0.8], [-0.2, 0.2]], bright: 0.0 };
        let mut item = Item::audio("a.wav", 0.0, 1.0);
        let drawn = |item: &Item, channels| wave_lanes(item.channels, channels).iter().map(|f| f(&c)).collect::<Vec<_>>();
        assert_eq!(drawn(&item, 2), [[-0.8, 0.8], [-0.2, 0.2]]);
        assert_eq!(drawn(&item, 1), [[-0.8, 0.8]], "a mono file is one lane");
        item.channels = M::Reverse;
        assert_eq!(drawn(&item, 2), [[-0.2, 0.2], [-0.8, 0.8]]);
        item.channels = M::Right;
        assert_eq!(drawn(&item, 2), [[-0.2, 0.2]], "playing one channel draws that one");
        item.channels = M::Channel(3);
        assert_eq!(drawn(&item, 6).len(), 1);
        item.channels = M::Pair(2);
        assert_eq!(drawn(&item, 6).len(), 2);
    }

    #[test]
    fn the_snap_step_coarsens_to_what_the_grid_shows() {
        let mut p = Project::default();
        let at = |p: &Project, px: f32| step_of(p, Grid::default(), px, 1.0, 0.0);
        assert_eq!(at(&p, 400.0), Step::Qn(0.25));
        assert_eq!(at(&p, 60.0), Step::Qn(1.0), "beats");
        assert_eq!(at(&p, 20.0), Step::Bars(1), "bars");
        assert_eq!(at(&p, 4.0), Step::Bars(4));
        p.tempo.num = 3;
        assert_eq!(at(&p, 40.0), Step::Qn(1.0), "a beat of 3/4, never part way through a bar");
        assert_eq!(at(&p, 15.0), Step::Bars(1));
    }

    #[test]
    fn snapping_and_the_grid_restart_at_a_partial_measure() {
        let mut s = State::new();
        let mut t = s.project.tempo.clone();
        t.set_signature(6.5, Some((3, 4)));
        s.edit("Time signature", daw_core::Edit::SetTempo { tempo: Box::new(t), retime: true });
        s.snap = true;
        s.grid = Grid::parse("4").unwrap();
        s.bars = 4.0;
        s.view = 0.0;
        s.lives.lane_width.set(800.0);
        let t = &s.project.tempo;
        let near = |qn: f64| t.qn_at(grid_snap(&s, t.secs_at(qn)));
        assert!((near(6.3) - 6.5).abs() < 1e-9, "the short bar's end is a line");
        assert!((near(7.4) - 7.5).abs() < 1e-9, "beats count again from the new bar");
        assert!((bar_x(&s, 2.0) - pos_x(&s, t.secs_at(6.5))).abs() < 1e-3, "bar 3 is drawn where the 3/4 starts");
        assert_eq!(t.bbt(t.secs_at(6.5)), "3.1.000");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mouse::Act;

    fn dragged(s: &State, act: Act, dx: f32, dy: f32) -> (TrackId, Item) {
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        let rows: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let item = s.item(r).unwrap().clone();
        drag_result(s, ItemDrag { item: r, mode: DragMode::Move, act, dx, dy }, &item, &rows, &heights(s, &rows))
    }

    #[test]
    fn centered_follow_keeps_clip_labels_anchored_across_rebuilds() {
        let mut s = State::new();
        s.playing = true;
        s.settings.center_playhead = true;
        for x in [30., 0., -2., -128., -256.] {
            assert_eq!(clip_label_offset(&s, x, 300., false), 0.);
        }
        assert_eq!(clip_label_offset(&s, -128., 300., true), 128.);
        s.settings.center_playhead = false;
        assert_eq!(clip_label_offset(&s, -128., 300., false), 128.);
        s.settings.center_playhead = true;
        s.playing = false;
        assert_eq!(clip_label_offset(&s, -128., 300., false), 128.);
    }

    #[test]
    fn nested_panels_indent_controls_without_moving_the_timeline() {
        let mut s = State::new();
        s.settings.hide_dock = true;
        let mut ids = Vec::new();
        for _ in 0..13 {
            let mut track = s.project.new_track();
            track.parent = ids.last().copied();
            track.height = Some(50.);
            ids.push(track.id);
            s.project.tracks.push(track);
        }
        let rt = crate::cursor::window(s);
        let first = crate::cursor::rect(&rt, &format!("track-panel-{}", ids[0].0));
        for (i, id) in ids.iter().enumerate() {
            let panel = crate::cursor::rect(&rt, &format!("track-panel-{}", id.0));
            let arm = crate::cursor::rect(&rt, &format!("arm-{}", id.0));
            let io = crate::cursor::rect(&rt, &format!("io-{}", id.0));
            assert!((panel[0] - first[0] - folder_indent(PANEL_W, i, 12)).abs() < 1.);
            if i > 0 {
                let previous = crate::cursor::rect(&rt, &format!("track-panel-{}", ids[i-1].0));
                assert!(panel[0] >= previous[0] + 5.);
            }
            assert_eq!(folder_indent(480., i, 12), i as f32 * super::super::NEST_W);
            assert!((panel[0] + panel[2] - first[0] - PANEL_W).abs() < 1.);
            assert!(arm[0] > panel[0] && io[0] + io[2] <= panel[0] + panel[2], "{panel:?} {arm:?} {io:?}");
        }
    }

    #[test]
    fn clip_edges_and_peaks_follow_the_ruler_through_a_tempo_and_meter_change() {
        let mut s = State::new();
        let mut tempo = daw_core::Tempo::new(106.0, 4, 4);
        tempo.changes.push(daw_core::Point::new(144.0, 159.0));
        tempo.set_signature(144.0, Some((3, 4)));
        let change = tempo.bar_start(36.0);
        let start = tempo.bar_start(35.0);
        let end = tempo.bar_start(37.0);
        let clock = wave_clock(&tempo, start, end).unwrap();
        assert!((clock(0.5) - (change - start)).abs() < 1e-8);
        drop(clock);
        s.project.tempo = tempo;
        s.view = 35.0;
        s.bars = 4.0;
        s.lives.lane_width.set(800.0);
        assert!((span_w(&s, change, end) - 200.0).abs() < 0.01);
        assert!((span_w(&s, start, end) - 400.0).abs() < 0.01);
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP pointing at Hiron Mix Draft 2"]
    fn hiron_gut_clip_edges_match_the_ruler() {
        let mut s = State::new();
        let path = std::env::var_os("DAW_QA_RPP").unwrap();
        s.project = daw_core::rpp::load(std::path::Path::new(&path)).unwrap();
        let folder = s.project.tracks.iter().find(|t| t.name.trim() == "GUT -8.70").unwrap().id;
        s.bars = 2.0;
        s.lives.lane_width.set(1600.0);
        let mut count = 0;
        for t in s.project.tracks.iter().filter(|t| t.parent == Some(folder)) {
            for i in &t.items {
                s.view = s.project.tempo.to_bars(i.position);
                let edge = pos_x(&s, i.position) + span_w(&s, i.position, i.end());
                assert!((edge - x_of(&s, i.end())).abs() < 0.01);
                count += 1;
            }
        }
        assert_eq!(count, 541);
    }

    #[test]
    fn ctrl_wheel_over_clips_and_lanes_scrolls_tracks_and_the_ruler_still_zooms() {
        let mut s = State::new();
        for _ in 0..20 { s.add_track(); }
        let track = s.project.tracks[0].id;
        s.edit("Item", Edit::SetItems { track, items: vec![Item::audio("guitar.wav", 0., 2.)] });
        let clip = format!("item-{}", s.project.tracks[0].items[0].id.0);
        let mut rt = crate::cursor::window(s);
        let bars = rt.state.bars;
        let mut time = 0.1;
        for key in [clip, format!("lane-{}", track.0)] {
            let (x, y) = crate::cursor::middle(&rt, &key);
            for dy in [-120., 120.] {
                rt.wheel_event(WheelEvent::new(0., dy).at(x, y).mods(crate::cursor::mods(true, false, false)).notch(true));
                rt.frame(time);
                rt.frame(time + 0.25);
                time += 0.4;
                assert_eq!(rt.state.lives.rows_y.get() > 1., dy < 0., "{key}");
                assert_eq!(rt.state.bars, bars);
            }
        }
        let (x, y) = crate::cursor::middle(&rt, "ruler");
        rt.wheel_event(WheelEvent::new(0., 120.).at(x, y).notch(true));
        rt.frame(time);
        assert!(rt.state.bars < bars);
    }

    #[test]
    fn shift_wheel_zooms_at_the_pointer_even_when_windows_redirects_the_notch() {
        let mut s = State::new();
        s.settings.wheel_scrolls_tracks = true;
        s.add_track();
        let track = s.project.tracks[0].id;
        s.edit("Item", Edit::SetItems { track, items: vec![Item::audio("guitar.wav", 0., 2.)] });
        let clip = format!("item-{}", s.project.tracks[0].items[0].id.0);
        let mut rt = crate::cursor::window(s);
        let lane = crate::cursor::rect(&rt, &format!("lane-{}", track.0));
        let (x, y) = crate::cursor::middle(&rt, &clip);
        let pos = |s: &State| s.view + f64::from((x - lane[0]) / lane[2] * s.bars);
        let before = pos(&rt.state);
        let bars = rt.state.bars;
        let mut e = WheelEvent::new(120., 0.).at(x, y).mods(crate::cursor::mods(false, false, true)).notch(true);
        e.unrouted_dy = Some(120.);
        rt.wheel_event(e);
        rt.frame(0.1);
        assert!(rt.state.bars < bars);
        assert!((pos(&rt.state) - before).abs() < 0.01);
    }

    #[test]
    fn arranger_wheel_modifiers_page_zoom_and_resize_only_selected_tracks() {
        use crate::cursor::mods;
        let mut s = State::new();
        for _ in 0..40 { s.add_track(); }
        let first = s.project.tracks[0].id;
        s.selected = Some(first);
        s.picked = [first, s.project.tracks[2].id].into_iter().collect();
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, &format!("lane-{}", first.0));
        let at = |dx, dy, m| WheelEvent::new(dx, dy).at(x, y).mods(m).notch(true);
        rt.wheel_event(at(0., 120., mods(true, false, true)));
        rt.frame(0.1);
        for (i, t) in rt.state.project.tracks.iter().enumerate() {
            assert_eq!(t.height.is_some_and(|h| h > ROW_H), i == 0 || i == 2);
        }
        let bars = rt.state.bars;
        rt.wheel_event(at(120., 0., mods(false, true, false)));
        rt.frame(0.3);
        assert!(rt.state.bars < bars);
        let left = rt.state.view;
        rt.wheel_event(at(0., -120., mods(false, true, false)));
        rt.frame(0.5);
        assert!(rt.state.view > left);
        let height = rt.state.lives.rows_h.get();
        rt.wheel_event(at(0., -120., mods(false, true, true)));
        rt.frame(0.7);
        rt.frame(1.0);
        assert!((rt.state.lives.rows_y.get() - height).abs() < 1.);
        rt.wheel_event(at(0., 120., mods(true, false, false)));
        rt.frame(1.1);
        rt.frame(1.4);
        assert!(rt.state.lives.rows_y.get() < height);
    }

    #[test]
    fn wheel_over_the_track_controls_scrolls_without_changing_time_zoom() {
        let mut s = State::new();
        for _ in 0..20 { s.add_track(); }
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, &format!("track-name-{}", id.0));
        let bars = rt.state.bars;
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y).notch(true));
        rt.frame(0.1);
        rt.frame(0.4);
        assert!(rt.state.lives.rows_y.get() > 0.0);
        assert_eq!(rt.state.bars, bars);
        rt.wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).notch(true));
        rt.frame(0.5);
        rt.frame(0.8);
        assert!(rt.state.lives.rows_y.get() < 1.0);
    }

    #[test]
    fn ctrl_wheel_over_the_track_controls_resizes_the_tracks() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, &format!("track-name-{}", id.0));
        rt.wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).mods(crate::cursor::mods(true, false, false)).notch(true));
        rt.frame(0.1);
        assert!(rt.state.zoom_height().is_some_and(|h| h > ROW_H));
    }

    #[test]
    fn folder_drag_uses_real_heights_and_previews_the_new_parent() {
        let mut s = State::new();
        for _ in 0..3 { s.add_track(); }
        let ids = s.project.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        s.project.tracks[0].height = Some(180.0);
        let r = s.project.routing();
        assert!(drag_place(&s, &r, &ids, ids[1], -80.0).1 > 0.5);
        assert!(drag_place(&s, &r, &ids, ids[1], -100.0).1 < 0.5);
        drop(r);
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, &format!("track-name-{}", ids[1].0));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.1);
        rt.pointer_move(x + 30.0, y);
        rt.frame(0.2);
        assert_eq!(super::super::drop_folder(&rt.state, &rt.state.project.routing(), &rt.state.track_drag.unwrap()), Some(ids[0]));
        assert!(crate::cursor::rect(&rt, "track-drop-folder")[2] > 0.0);
        rt.pointer_up(x + 30.0, y);
        rt.frame(0.3);
        assert_eq!(rt.state.project.track(ids[1]).unwrap().parent, Some(ids[0]));
    }

    #[test]
    fn collapsed_audio_and_compact_track_controls() {
        for folded in [true, false] {
            let mut s = State::new();
            for _ in 0..3 { s.add_track(); }
            let parent = s.project.tracks[0].id;
            let child = s.project.tracks[1].id;
            let leaf = s.project.tracks[2].id;
            s.project.tracks[0].collapsed = folded;
            s.project.tracks[1].parent = Some(parent);
            s.project.tracks[2].parent = Some(child);
            s.project.tracks[2].items.push(Item::audio("guitar.wav", 0.0, 2.0));
            s.zoom_tracks(0.1);
            let mut rt = crate::cursor::window(s);
            rt.frame(0.5);
            rt.frame(0.6);
            let preview = |id: TrackId| rt.elements().iter().any(|e| e.key.as_deref() == Some(&format!("folder-mix-{}-position-0", id.0)));
            assert!(preview(parent));
            assert_eq!(preview(child), !folded);
            for id in if folded { vec![parent] } else { vec![parent, child, leaf] } {
                let rect = |name| crate::cursor::rect(&rt, &format!("{name}-{}", id.0));
                let (timing, arm) = (rect("track-timing"), rect("arm"));
                assert!(timing[1] + timing[3] <= arm[1], "{timing:?} {arm:?}");
                assert!(rect("track-resize")[2] <= PANEL_W);
            }
        }
    }

    #[test]
    fn each_fade_has_a_shape_of_its_own() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        s.set_fade_shape(r, true, daw_core::FadeShape::SCurve);
        let item = s.item(r).unwrap();
        assert_eq!((item.fade_in_shape, item.fade_out_shape), (daw_core::FadeShape::EqualPower, daw_core::FadeShape::SCurve));
        s.undo();
        assert_eq!(s.item(r).unwrap().fade_out_shape, daw_core::FadeShape::EqualPower);
        for f in daw_core::FadeShape::ALL {
            assert_eq!((f.gain(0.0), f.gain(1.0)), (0.0, 1.0), "{f:?} runs from silence to full");
            assert!(f.gain(0.25) < f.gain(0.75));
        }
        assert!(daw_core::FadeShape::Fast.gain(0.2) > daw_core::FadeShape::Linear.gain(0.2) && daw_core::FadeShape::Slow.gain(0.2) < daw_core::FadeShape::Linear.gain(0.2));
    }

    #[test]
    fn new_midi_items_come_from_drawing_or_a_menu_in_empty_space() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        assert_eq!(mouse::act(&s.settings, "empty", "mod+alt"), Act::DrawCopyPooled, "Ctrl+Alt drag draws a pooled copy");
        assert_eq!(mouse::act(&s.settings, "empty", "none"), Act::SelectTime);
        let id = s.project.tracks.last().unwrap().id;
        let before = s.project.track(id).unwrap().items.len();
        s.insert_midi_item(id, 2.0, 5.0);
        let t = s.project.track(id).unwrap();
        assert_eq!(t.items.len(), before + 1);
        let item = t.items.last().unwrap();
        assert!((item.position - 2.0).abs() < 1e-9 && (item.length - 3.0).abs() < 1e-9);
        assert!(!s.project.plays_midi(id), "no instrument is added for it");
        assert_eq!(s.history.undo_label(), Some("New MIDI item"));
        s.insert_midi_item(id, 4.0, 4.0);
        assert_eq!(s.project.track(id).unwrap().items.len(), before + 1, "nothing for no length");
        let t = &s.project.tempo;
        let at = t.bar_start(6.0) + 0.1;
        s.selected = Some(id);
        s.context_at = Some(at);
        s.new_midi_item();
        let item = s.project.track(id).unwrap().items.last().unwrap().clone();
        assert!((item.position - s.project.tempo.bar_start(6.0)).abs() < 1e-9, "the menu puts it in the bar right clicked");
        assert_eq!(s.context_at, None);
        s.selection = Some((20.0, 23.5));
        s.context_at = Some(at);
        s.new_midi_item();
        let item = s.project.track(id).unwrap().items.last().unwrap().clone();
        assert!((item.position - 20.0).abs() < 1e-9 && (item.length - 3.5).abs() < 1e-9, "a time selection sets where it starts and ends");
    }

    #[test]
    fn unarmed_input_pickers_share_the_recording_menu() {
        use crate::cursor::click_with;
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        rt.state.add_track();
        let id = rt.state.project.tracks[0].id;
        rt.state.selected = Some(id);
        let mut time = 0.5;
        rt.frame(time);
        rt.frame(0.6);
        time = 0.8;
        for key in [format!("track-input-{}", id.0), format!("dock-strip-input-{}", id.0), "io-input".to_owned()] {
            if key == "io-input" {
                menus::pick(&mut rt.state, "settings-search", &mut Tx::default());
                rt.state.settings_search.as_mut().unwrap().query = rune_ui::TextEdit::new("mono recording input");
                rt.frame(time);
                click_with(&mut rt, "pref-track-io", Default::default(), &mut time);
            }
            click_with(&mut rt, key.as_str(), Default::default(), &mut time);
            rt.frame(time + 0.05);
            let expected = if key == "io-input" {
                click_with(&mut rt, "popup-sub-5", Default::default(), &mut time);
                rt.frame(time + 0.05);
                click_with(&mut rt, "popup-item-in-2", Default::default(), &mut time);
                daw_core::Input::Audio { channel: 1, stereo: false }
            } else {
                click_with(&mut rt, "popup-item-in-0", Default::default(), &mut time);
                daw_core::Input::None
            };
            let track = rt.state.project.track(id).unwrap();
            assert_eq!(track.input, expected);
            assert!(!track.armed);
        }
    }

    #[test]
    fn snap_controls_keep_the_feel_when_changing_divisions() {
        use crate::cursor::{click_with, rect};
        let spec = rune_ui::AppSpec::new("daw", (1600.0, 960.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1600.0, 960.0), rune_ui::Env::new(true, 1.0));
        let mut time = 0.5;
        rt.frame(time);
        click_with(&mut rt, "snap-feel-Triplet", Default::default(), &mut time);
        click_with(&mut rt, "snap", Default::default(), &mut time);
        rt.frame(time + 0.1);
        click_with(&mut rt, "popup-item-grid-128T", Default::default(), &mut time);
        assert_eq!(rt.state.grid, Grid::parse("128T").unwrap());
        click_with(&mut rt, "snap-feel-Dotted", Default::default(), &mut time);
        assert_eq!(rt.state.grid, Grid::parse("128.").unwrap());
        click_with(&mut rt, "snap-feel-Straight", Default::default(), &mut time);
        assert_eq!(rt.state.grid, Grid::parse("128").unwrap());
        let mut end = 0.0;
        for key in ["snap-toggle", "snap", "snap-feel-Straight", "snap-feel-Triplet", "snap-feel-Dotted", "auto-edit", "track-color-reset"] {
            let [x, _, w, _] = rect(&rt, key);
            assert!(x >= end && w > 0.0, "{key} at {x} after {end}");
            end = x + w;
        }
    }

    #[test]
    fn pressing_an_off_grid_item_does_not_preview_a_snap() {
        let mut s = State::new();
        s.add_track();
        s.snap = true;
        s.bars = 4.0;
        let track = s.project.tracks[0].id;
        s.edit("Item", Edit::SetItems { track, items: vec![Item::audio("guitar.wav", 0.371, 2.0)] });
        let key = format!("item-{}", s.project.tracks[0].items[0].id.0);
        let mut rt = crate::cursor::window(s);
        rt.frame(0.5);
        let before = crate::cursor::rect(&rt, &key);
        let (x, y) = middle(&rt, &key);
        rt.pointer_down(x, y);
        rt.frame(0.6);
        assert!(rt.state.item_drag.is_some());
        rt.pointer_move(x + 2.0, y);
        rt.frame(0.8);
        assert_eq!(crate::cursor::rect(&rt, &key), before);
        rt.pointer_up(x + 2.0, y);
        rt.frame(1.0);
        assert_eq!(crate::cursor::rect(&rt, &key), before);
        assert_eq!(rt.state.project.tracks[0].items[0].position, 0.371);
    }

    #[test]
    fn picked_items_dragged_down_draw_where_each_lands_and_their_copy_sources() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let t: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let (lead, other) = (ItemRef { track: t[0], index: 0 }, ItemRef { track: t[1], index: 0 });
        let other_id = s.item(other).unwrap().id;
        s.click_item(lead, rune_ui::Mods::default());
        s.click_item(other, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        let rows: Vec<TrackId> = super::super::order_in(&s, &s.project.routing());
        let dy = heights(&s, &rows)[0];
        s.item_drag = Some(ItemDrag { item: lead, mode: DragMode::Move, act: Act::Move, dx: 0.0, dy });
        let mut rt = crate::cursor::window(s);
        rt.frame(1.0 / 60.0);
        let inside = |rt: &rune_ui::Runtime<State>, key: &str, lane: TrackId| {
            let (r, l) = (crate::cursor::rect(rt, key), crate::cursor::rect(rt, &format!("lane-{}", lane.0)));
            r[1] >= l[1] - 0.5 && r[1] + r[3] <= l[1] + l[3] + 0.5
        };
        assert!(inside(&rt, "drop-landing", t[1]), "the held item lands a row down");
        assert!(inside(&rt, &format!("drop-landing-{}", other_id.0), t[2]), "and the other picked one a row down from its own");
        assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some("copy-source")), "nothing is left behind when moving");

        rt.update(|s, _| {
            if let Some(d) = s.item_drag.as_mut() {
                d.act = Act::Copy;
            }
        });
        rt.frame(2.0 / 60.0);
        assert!(inside(&rt, "copy-source", t[0]) && inside(&rt, &format!("copy-source-{}", other_id.0), t[1]), "copying shows what stays");

        let s = &mut rt.state;
        s.item_drag = None;
        s.move_items(0.0, 1, 0, false, &rows);
        assert!(s.project.find_item(other_id).is_some_and(|(track, _)| track == t[2]), "it lands where it was drawn");
    }

    #[test]
    fn ignoring_snap_lands_between_grid_lines_and_a_copy_leaves_the_original() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.lives.lane_width.set(1000.0);
        s.snap = true;
        let start = s.project.tracks[0].items[0].position;
        let (_, snapped) = dragged(&s, Act::Move, 7.0, 0.0);
        let (_, free) = dragged(&s, Act::MoveFree, 7.0, 0.0);
        assert_eq!(snapped.position, snap(&s, snapped.position));
        assert!(free.position > start && free.position != snapped.position);
        let (to, at) = dragged(&s, Act::Copy, 300.0, 0.0);
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        let count = s.project.tracks[0].items.len();
        s.copy_item_to(r, to, at.position);
        assert_eq!(s.project.tracks[0].items.len(), count + 1);
        assert_eq!(s.project.tracks[0].items[0].position, start, "the original stays");
        let ids: std::collections::HashSet<_> = s.project.tracks[0].items.iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), count + 1);
    }

    #[test]
    fn stretch_markers_drag() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.lives.lane_width.set(1000.0);
        s.snap = false;
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        let rows: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let mut item = Item::audio("a.wav", 0.0, 8.0);
        item.id = s.project.tracks[0].items[0].id;
        item.add_stretch_marker(2.0);
        item.add_stretch_marker(4.0);
        s.project.tracks[0].items[0] = item.clone();
        let heights = heights(&s, &rows);
        let drag = |mode, act, dx, dy| drag_result(&s, ItemDrag { item: r, mode, act, dx, dy }, &item, &rows, &heights).1;
        let faster = drag(DragMode::Rate(1), Act::RateRipple, 0.0, -100.0);
        assert!(faster.stretch[1].pos < 2.0 && faster.length < 8.0, "a faster stretch pulls the rest of the item in");
        assert!((faster.stretch[2].pos - faster.stretch[1].pos - 2.0).abs() < 1e-9, "later stretches keep their length");
        let kept = drag(DragMode::Rate(1), Act::Rate, 0.0, -100.0);
        assert_eq!((kept.stretch[2], kept.length), (item.stretch[2], 8.0));
        let contents = drag(DragMode::Marker(1), Act::Contents, 50.0, 0.0);
        assert_eq!(contents.stretch[1].pos, 2.0);
        assert!(contents.stretch[1].source < 2.0, "the sound slides right under the marker");
        let pair = drag(DragMode::Marker(1), Act::PairFree, 50.0, 0.0);
        assert!(pair.stretch[1].pos > 2.0 && (pair.stretch[2].pos - pair.stretch[1].pos - 2.0).abs() < 1e-9);
        s.reset_stretch_rate(r, 1);
        s.project.tracks[0].items[0] = faster.clone();
        s.reset_stretch_rate(r, 1);
        let back = &s.project.tracks[0].items[0];
        assert!((daw_core::stretch::rate_before(&back.stretch, 1).unwrap() - 1.0).abs() < 1e-9);
        assert!((back.length - 8.0).abs() < 1e-9);
    }

    #[test]
    fn moving_an_item_snaps_its_snap_offset_to_the_grid() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.lives.lane_width.set(1000.0);
        s.snap = true;
        let r = ItemRef { track: s.project.tracks[0].id, index: 0 };
        let rows: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let heights = heights(&s, &rows);
        let mut item = s.project.tracks[0].items[0].clone();
        (item.position, item.snap_offset) = (0.3, 0.123);
        let next = drag_result(&s, ItemDrag { item: r, mode: DragMode::Move, act: Act::Move, dx: 37.0, dy: 0.0 }, &item, &rows, &heights).1;
        let point = next.position + item.snap_offset;
        assert!((snap(&s, point) - point).abs() < 1e-9, "the snap offset lands on the grid: {point}");
        assert!((snap(&s, next.position) - next.position).abs() > 1e-6, "not the item's start");
    }

    /// A window on two tracks, the first with three fixed lanes and two items on its top lane.
    fn lane_window() -> (rune_ui::Runtime<State>, TrackId, TrackId, [daw_core::ItemId; 2]) {
        let mut s = State::new();
        s.add_track();
        s.add_track();
        let (id, below) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.edit("Lanes", Edit::FixedLanes { id, lanes: Some(daw_core::project::FixedLanes::new(3)) });
        s.edit("Items", Edit::SetItems { track: id, items: vec![Item::audio("a.wav", 0.0, 1.0), Item::audio("b.wav", 2.0, 1.0)] });
        let items = [s.project.tracks[0].items[0].id, s.project.tracks[0].items[1].id];
        (crate::cursor::window(s), id, below, items)
    }

    fn drag(rt: &mut rune_ui::Runtime<State>, (x, y): (f32, f32), (dx, dy): (f32, f32), clock: &mut f64) {
        rt.pointer_down(x, y);
        for k in 1..=8 {
            rt.pointer_move(x + dx * k as f32 / 8.0, y + dy * k as f32 / 8.0);
            rt.frame(*clock + k as f64 * 0.016);
        }
        rt.pointer_up(x + dx, y + dy);
        *clock += 0.4;
        rt.frame(*clock);
    }

    fn middle(rt: &rune_ui::Runtime<State>, key: &str) -> (f32, f32) {
        let r = crate::cursor::rect(rt, key);
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    #[test]
    fn dragging_items_down_a_fixed_lane_track_moves_them_to_the_lane_under_the_pointer() {
        let (mut rt, id, below, items) = lane_window();
        let mut clock = 0.1;
        rt.update(|s, _| s.pick_items(&items));
        rt.frame(clock);
        let lane_h = crate::cursor::rect(&rt, &format!("item-{}", items[0].0))[3] + 4.0;
        let at = middle(&rt, &format!("item-{}", items[0].0));
        drag(&mut rt, at, (0.0, lane_h), &mut clock);
        let lanes = |s: &State| items.map(|id| s.project.find_item(id).and_then(|(t, k)| s.project.track(t)?.items.get(k)).map_or(9, |i| i.lane));
        assert_eq!(lanes(&rt.state), [1, 1], "both picked items step down a lane");
        assert!(rt.state.project.tracks[0].items.iter().all(|i| i.position == 0.0 || i.position == 2.0), "and stay where they were in time");
        rt.update(|s, _| s.pick_items(&items[..1]));
        rt.frame(clock);
        let at = middle(&rt, &format!("item-{}", items[0].0));
        drag(&mut rt, at, (0.0, lane_h), &mut clock);
        assert_eq!(lanes(&rt.state), [2, 1], "one item alone moves alone");
        let at = middle(&rt, &format!("item-{}", items[0].0));
        drag(&mut rt, at, (0.0, -2.0 * lane_h), &mut clock);
        assert_eq!(lanes(&rt.state), [0, 1], "and back up");
        let row = crate::cursor::rect(&rt, &format!("lane-{}", id.0))[3];
        let at = middle(&rt, &format!("item-{}", items[0].0));
        drag(&mut rt, at, (0.0, row + 10.0), &mut clock);
        let (track, _) = rt.state.project.find_item(items[0]).unwrap();
        assert_eq!(track, below, "past the track it goes to the next, as before");
        assert_eq!(rt.state.project.track(below).unwrap().items[0].lane, 0);
    }

    #[test]
    fn a_razor_drag_draws_an_area_over_tracks_and_dragging_the_area_moves_what_it_holds() {
        let (mut rt, id, below, _) = lane_window();
        let mut clock = 0.1;
        crate::mouse::set(&mut rt.state.settings, "empty", "none", Act::Razor);
        (rt.state.snap, rt.state.view, rt.state.bars) = (false, 0.0, 3.0);
        rt.state.edit("Item", Edit::SetItems { track: below, items: vec![Item::audio("c.wav", 0.0, 4.0)] });
        rt.frame(clock);
        let lane = crate::cursor::rect(&rt, &format!("lane-{}", below.0));
        let x = |s: &State, secs: f64| lane[0] + x_of(s, secs);
        let (x0, x1) = (x(&rt.state, 0.5), x(&rt.state, 1.5));
        drag(&mut rt, (x0, lane[1] + lane[3] / 2.0), (x1 - x0, 0.0), &mut clock);
        let areas: Vec<(TrackId, f64, f64)> = rt.state.razor.iter().map(|a| (a.track, a.start, a.end)).collect();
        assert_eq!(areas.len(), 1, "{areas:?}");
        let (start, end) = (areas[0].1, areas[0].2);
        assert!(areas[0].0 == below && start < end, "{areas:?}");
        assert!(crate::cursor::rect(&rt, &format!("razor-{}-0", below.0))[2] > 0.0, "the area shows");
        let top = crate::cursor::rect(&rt, &format!("lane-{}", id.0));
        let (a, b) = (x(&rt.state, 1.2), x(&rt.state, 1.8));
        drag(&mut rt, (a, top[1] + 8.0), (b - a, lane[1] - top[1] + 20.0), &mut clock);
        let tracks: Vec<TrackId> = rt.state.razor.iter().map(|a| a.track).collect();
        assert_eq!(tracks, [id, below], "a drag down across tracks covers both");
        rt.update(|s, _| s.set_razor(&[], s.razor_span(below, below, start, end, None)));
        clock += 0.1;
        rt.frame(clock);
        let (ax, ay) = middle(&rt, &format!("razor-{}-0", below.0));
        let shift = x(&rt.state, 3.0) - x(&rt.state, 2.0);
        drag(&mut rt, (ax, ay), (shift, 0.0), &mut clock);
        let spans: Vec<(f64, f64)> = rt.state.project.track(below).unwrap().items.iter().map(|i| (i.position, i.end())).collect();
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert!((spans[0].1 - start).abs() < 1e-6, "it leaves a gap where it was: {spans:?}");
        assert!(spans.iter().any(|s| (s.0 - start - 1.0).abs() < 1e-3 && (s.1 - end - 1.0).abs() < 1e-3), "the piece lands a second on: {spans:?}");
        assert_eq!(rt.state.razor.len(), 1, "the area goes with it");
    }

    #[test]
    fn a_razor_drag_on_an_automation_lane_draws_an_area_on_that_lane_alone() {
        let (mut rt, _, below, _) = lane_window();
        let mut clock = 0.1;
        crate::mouse::set(&mut rt.state.settings, "empty", "none", Act::Razor);
        rt.update(|s, _| {
            (s.snap, s.view, s.bars) = (false, 0.0, 3.0);
            let mut vol = daw_core::Lane::new(daw_core::Target::Volume);
            vol.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.0), daw_core::Point::new(4.0, 0.0)]);
            s.edit("Lane", Edit::SetAutomation { id: below, lanes: vec![vol] });
            s.edit("Room", Edit::MasterShowInArrange { on: false });
            s.edit("Show", Edit::ShowAutomation { id: below, on: true });
        });
        clock += 0.2;
        rt.frame(clock);
        let lane = crate::cursor::rect(&rt, &format!("auto-lane-{}-0", below.0));
        let x = |s: &State, secs: f64| lane[0] + x_of(s, secs);
        let (x0, x1) = (x(&rt.state, 0.5), x(&rt.state, 1.5));
        drag(&mut rt, (x0, lane[1] + lane[3] / 2.0), (x1 - x0, 0.0), &mut clock);
        let areas: Vec<_> = rt.state.razor.iter().map(|a| (a.track, a.envelope, (a.start * 1e3).round() / 1e3, (a.end * 1e3).round() / 1e3)).collect();
        assert_eq!(areas, [(below, Some(daw_core::Target::Volume), 0.5, 1.5)]);
        assert_eq!(rt.state.project.track(below).unwrap().automation[0].curve.points.len(), 2, "drawing adds no point");
        assert!(crate::cursor::rect(&rt, &format!("razor-env-{}-0-0", below.0))[2] > 0.0, "the area shows on the lane");
    }

    #[test]
    fn a_razor_drag_on_a_master_lane_draws_an_area_there_whose_points_delete_and_move() {
        let (mut rt, id, _, _) = lane_window();
        let mut clock = 0.1;
        crate::mouse::set(&mut rt.state.settings, "empty", "none", Act::Razor);
        rt.update(|s, _| {
            (s.snap, s.view, s.bars) = (false, 0.0, 3.0);
            let mut vol = daw_core::Lane::new(daw_core::Target::Volume);
            vol.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.0), daw_core::Point::new(1.0, -12.0), daw_core::Point::new(4.0, 0.0)]);
            s.set_automation(None, vec![vol]);
            s.toggle_automation(None);
        });
        clock += 0.2;
        rt.frame(clock);
        let lane = crate::cursor::rect(&rt, "auto-lane-master-0");
        let x = |s: &State, secs: f64| lane[0] + x_of(s, secs);
        let (x0, x1) = (x(&rt.state, 0.5), x(&rt.state, 1.5));
        drag(&mut rt, (x0, lane[1] + lane[3] / 2.0), (x1 - x0, 0.0), &mut clock);
        let areas: Vec<_> = rt.state.razor.iter().map(|a| (a.track, a.envelope, (a.start * 1e3).round() / 1e3, (a.end * 1e3).round() / 1e3)).collect();
        assert_eq!(areas, [(TrackId::MASTER, Some(daw_core::Target::Volume), 0.5, 1.5)]);
        assert!(rt.state.master_selected(), "drawing on the master's lane selects it");
        let key = format!("razor-env-{}-0-0", TrackId::MASTER.0);
        assert!(crate::cursor::rect(&rt, &key)[2] > 0.0, "the area shows on the lane");
        let (ax, ay) = middle(&rt, &key);
        let shift = x(&rt.state, 3.0) - x(&rt.state, 2.0);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(crate::cursor::mods(true, false, false)));
        drag(&mut rt, (ax, ay), (shift, 0.0), &mut clock);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        let vol = &rt.state.project.master.automation[0];
        assert!(vol.curve.value_at(2.0).is_some_and(|v| (v + 12.0).abs() < 0.5), "Ctrl drag copies the dip a second on: {:?}", vol.curve.points);
        rt.update(|s, _| s.razor_delete());
        assert_eq!(rt.state.history.undo_label(), Some("Delete razor edit contents"));
        assert!(rt.state.project.master.automation[0].curve.value_at(2.0).is_some_and(|v| v.abs() < 1e-6 || v > -11.0), "the copy's points go");
        assert!(rt.state.project.track(id).unwrap().automation.is_empty(), "no track was touched");
    }

    #[test]
    fn swiping_a_lanes_media_comps_it_and_dragging_a_comp_area_recomps() {
        let (mut rt, id, _, _) = lane_window();
        let mut clock = 0.1;
        (rt.state.snap, rt.state.view, rt.state.bars) = (false, 0.0, 3.0);
        let mut lanes = daw_core::project::FixedLanes::new(3);
        lanes.comp_lane = Some(0);
        rt.update(|s, _| {
            s.edit("Lanes", Edit::FixedLanes { id, lanes: Some(lanes) });
            s.edit("Items", Edit::SetItems { track: id, items: vec![Item { lane: 1, ..Item::audio("one.wav", 0.0, 6.0) }, Item { lane: 2, ..Item::audio("two.wav", 0.0, 6.0) }] });
        });
        clock += 0.2;
        rt.frame(clock);
        let one = rt.state.project.tracks[0].items[0].id;
        let item = crate::cursor::rect(&rt, &format!("item-{}", one.0));
        let lane = crate::cursor::rect(&rt, &format!("lane-{}", id.0));
        let x = |s: &State, secs: f64| lane[0] + x_of(s, secs);
        let (x0, x1) = (x(&rt.state, 1.0), x(&rt.state, 2.0));
        drag(&mut rt, (x0, item[1] + item[3] / 2.0), (x1 - x0, 0.0), &mut clock);
        let comp = |s: &State| s.project.tracks[0].items.iter().filter(|i| i.lane == 0).map(|i| (i.position, i.end(), i.take().unwrap().name.clone())).collect::<Vec<_>>();
        let got = comp(&rt.state);
        assert_eq!(got.len(), 1, "the swipe comps a piece onto the comp lane: {got:?}");
        assert!((got[0].0 - 1.0).abs() < 1e-3 && (got[0].1 - 2.0).abs() < 1e-3 && got[0].2 == "one", "{got:?}");
        assert_eq!(rt.state.project.tracks[0].items.iter().find(|i| i.id == one).map(|i| (i.position, i.length)), Some((0.0, 6.0)), "the source stays put");
        let (ax, ay) = middle(&rt, &format!("comp-area-{}-0", id.0));
        let fh = crate::cursor::rect(&rt, &format!("comp-area-{}-0", id.0))[3] + 4.0;
        let two = x(&rt.state, 3.0) - x(&rt.state, 1.0);
        drag(&mut rt, (ax, ay), (two, fh), &mut clock);
        let got = comp(&rt.state);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!((got[0].0 - 3.0).abs() < 1e-3 && (got[0].1 - 4.0).abs() < 1e-3 && got[0].2 == "two", "moved two seconds on and a lane down: {got:?}");
        let r = crate::cursor::rect(&rt, &format!("comp-area-{}-0", id.0));
        let one = x(&rt.state, 5.0) - x(&rt.state, 4.0);
        drag(&mut rt, (r[0] + r[2] - 2.0, r[1] + r[3] / 2.0), (one, 0.0), &mut clock);
        let got = comp(&rt.state);
        assert!((got[0].0 - 3.0).abs() < 1e-3 && (got[0].1 - 5.0).abs() < 1e-3, "its end drags out: {got:?}");
    }

    #[test]
    fn an_eq_shown_embedded_in_the_track_panel_draws_there_when_the_track_has_room_and_edits_it() {
        use daw_core::fx::{Eq, EqBand};
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.add_fx(Some(id), "EQ");
        crate::views::fx_kit::change::<Eq>(&mut s, Some(id), 0, "Bands", Gesture::Step, |e| {
            let _ = e.add(EqBand::at(1000.0, 0.0));
        });
        s.selected = Some(id);
        s.fx_focus = Some(0);
        s.fx_command(crate::views::fx_chain::FxCmd::EmbedTcp);
        assert!(s.project.tracks[0].fx[0].embed_tcp);
        let mut rt = crate::cursor::window(s);
        let key = format!("tcp-eq-{}-0", id.0);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some(key.as_str())), "a track of the usual height has no room for it");
        rt.update(|s, _| s.edit("Height", Edit::Height { id, height: Some(180.0) }));
        rt.frame(0.5);
        let r = crate::cursor::rect(&rt, &key);
        assert!(r[3] >= 60.0 && r[2] > 150.0, "a tall track shows it under its controls: {r:?}");
        let gain = |rt: &rune_ui::Runtime<State>| crate::views::fx_kit::read::<Eq>(&rt.state, Some(id), 0).unwrap().bands[0].gain_db;
        let y = r[1] + r[3] * 0.5;
        let was = gain(&rt);
        let mut clock = 1.0;
        let band = r[0] + crate::views::fx_kit::FreqView::FULL.x(1000.0, r[2]);
        drag(&mut rt, (band, y), (0.0, -r[3] / 4.0), &mut clock);
        assert!(gain(&rt) > was + 1.0, "dragging its band's dot raises it: {} from {was}", gain(&rt));
    }

    #[test]
    fn ctrl_shift_right_drag_draws_a_comp_area_on_the_lane_under_it() {
        let (mut rt, id, _, _) = lane_window();
        let mut clock = 0.1;
        (rt.state.snap, rt.state.view, rt.state.bars) = (false, 0.0, 3.0);
        let mut lanes = daw_core::project::FixedLanes::new(3);
        lanes.comp_lane = Some(0);
        rt.update(|s, _| {
            s.edit("Lanes", Edit::FixedLanes { id, lanes: Some(lanes) });
            s.edit("Items", Edit::SetItems { track: id, items: vec![Item { lane: 1, ..Item::audio("one.wav", 0.0, 6.0) }, Item { lane: 2, ..Item::audio("two.wav", 0.0, 6.0) }] });
        });
        clock += 0.2;
        rt.frame(clock);
        let two = rt.state.project.tracks[0].items[1].id;
        let item = crate::cursor::rect(&rt, &format!("item-{}", two.0));
        let lane = crate::cursor::rect(&rt, &format!("lane-{}", id.0));
        let x = |s: &State, secs: f64| lane[0] + x_of(s, secs);
        let (x0, x1) = (x(&rt.state, 2.0), x(&rt.state, 3.5));
        let y = item[1] + item[3] / 2.0;
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(crate::cursor::mods(true, false, true)));
        rt.pointer_move(x0, y);
        rt.frame(clock);
        rt.button_down(x0, y, rune_ui::PointerButton::Secondary);
        for k in 1..=6 {
            rt.pointer_move(x0 + (x1 - x0) * k as f32 / 6.0, y);
            rt.frame(clock + k as f64 * 0.016);
        }
        assert!(rt.state.lane_swipe.is_some_and(|w| w.1 == 2), "the area shows on the lane as it's drawn");
        rt.button_up(x1, y, rune_ui::PointerButton::Secondary);
        clock += 0.5;
        rt.frame(clock);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        let f = rt.state.project.tracks[0].fixed_lanes.as_ref().unwrap();
        assert_eq!(f.comp.len(), 1, "one comp area");
        let c = f.comp[0];
        assert!(c.lane == 2 && (c.start - 2.0).abs() < 1e-3 && (c.end - 3.5).abs() < 1e-3, "from lane 2 over the drag: {c:?}");
        let comped: Vec<_> = rt.state.project.tracks[0].items.iter().filter(|i| i.lane == 0).map(|i| i.take().unwrap().name.clone()).collect();
        assert_eq!(comped, ["two"], "comped onto the comp lane");
    }

    #[test]
    fn a_trimmed_item_trims_the_items_its_media_lead_reaches_and_a_click_picks_them() {
        use daw_core::group::{Group, GroupId, Membership, Role};
        let mut s = State::new();
        s.add_track();
        s.add_track();
        let (lead, follow) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.edit("Items", Edit::SetItems { track: lead, items: vec![Item::audio("kick.wav", 1.0, 2.0)] });
        s.edit("Items", Edit::SetItems { track: follow, items: vec![Item::audio("snare.wav", 1.0, 2.0), Item::audio("hat.wav", 5.0, 1.0)] });
        let g = GroupId(s.project.alloc_id().0);
        s.edit("Group", Edit::PutGroup { index: 0, group: Group { id: g, name: "Drums".into(), color: daw_core::Rgb(0), on: true } });
        s.edit("Lead", Edit::SetMembership { id: lead, membership: Membership { media: Some(Role::Lead), ..Membership::new(g) } });
        s.edit("Follow", Edit::SetMembership { id: follow, membership: Membership { media: Some(Role::Follow), ..Membership::new(g) } });
        let r = ItemRef { track: lead, index: 0 };
        s.click_item(r, rune_ui::Mods::default());
        assert_eq!(s.selected_items().len(), 2, "the lined up item on the follower comes with it");
        let mut trimmed = s.item(r).unwrap().clone();
        trimmed.length = 1.5;
        trimmed.fade_in = 0.1;
        s.set_item("Trim item", r, trimmed);
        let snare = &s.project.track(follow).unwrap().items[0];
        assert_eq!((snare.length, snare.fade_in), (1.5, 0.1));
        assert_eq!(s.project.track(follow).unwrap().items[1].length, 1.0, "items that don't line up stay");
        s.undo();
        assert_eq!(s.project.track(follow).unwrap().items[0].length, 2.0, "one undo step");
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::ItemGrouping);
        s.click_item(r, rune_ui::Mods::default());
        assert_eq!(s.selected_items().len(), 1, "with grouping off it's alone");
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::ItemGrouping);
        s.click_item(ItemRef { track: follow, index: 1 }, rune_ui::Mods::default());
        s.click_item(r, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::GroupItems);
        let hat = s.project.track(follow).unwrap().items[1].id;
        s.click_item(ItemRef { track: follow, index: 1 }, rune_ui::Mods::default());
        assert!(s.selected_items().len() >= 2 && s.picked_items.contains(&hat), "an item group picks together");
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::Split);
        assert!(s.project.track(lead).unwrap().items.len() == 1, "the cursor at 0 splits nothing");
    }

    #[test]
    fn dragging_the_header_divider_keeps_the_ruler_and_tracks_aligned_and_resets() {
        use crate::cursor::{double_with, drag_with, rect};
        let mut s = State::new();
        s.add_track();
        s.project.master.hide_in_arrange = false;
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        let mut time = 0.4;
        rt.frame(time);
        drag_with(&mut rt, "track-header-divider", (88., 0.), Default::default(), &mut time);
        rt.frame(time + 0.1);
        assert_eq!(rt.state.settings.sizes.track_headers, Some(PANEL_W + 88.));
        let [x,_,w,_] = rect(&rt, &format!("track-panel-{}", id.0));
        assert_eq!(w, PANEL_W + 88.);
        for key in ["ruler", "master-lane", "across-track"] {
            assert!((rect(&rt, key)[0] - x - w).abs() < 1., "{key}");
        }
        time += 1.;
        double_with(&mut rt, "track-header-divider", Default::default(), &mut time);
        assert_eq!(rt.state.settings.sizes.track_headers, None);
        assert_eq!(rect(&rt, &format!("track-panel-{}", id.0))[2], PANEL_W);
    }

    #[test]
    fn minimum_scroll_thumb_can_be_grabbed_at_the_far_right_without_jumping() {
        let mut s = State::new();
        s.view = 100_000.;
        s.bars = 4.;
        let mut rt = crate::cursor::window(s);
        rt.frame(0.2);
        rt.frame(0.4);
        let [x,y,w,h] = crate::cursor::rect(&rt, "across-thumb");
        let track = crate::cursor::rect(&rt, "across-track");
        assert_eq!(w, 24.);
        rt.pointer_move(x+2.,y+h/2.);
        rt.frame(0.5);
        rt.pointer_down(x+2.,y+h/2.);
        assert_eq!(rt.state.view, 100_000.);
        let dx = (track[2]-w)/2.;
        rt.pointer_move(x+2.-dx,y+h/2.);
        rt.frame(0.6);
        assert!((rt.state.view-50_000.).abs() < 1.);
        rt.pointer_up(x+2.-dx,y+h/2.);
        rt.frame(0.7);
        let after = crate::cursor::rect(&rt, "across-thumb");
        assert!((after[0] - x + dx).abs() < 1.);
    }

    #[test]
    fn the_track_list_reveals_only_the_nearby_scrollbar_without_changing_layout() {
        for n in [3usize, 40] {
            let mut s = State::new();
            for _ in 0..n {
                s.add_track();
            }
            let mut rt = crate::cursor::window(s);
            rt.frame(0.5);
            let arrange = crate::cursor::rect(&rt, "arrange");
            let rows = crate::cursor::rect(&rt, "rows");
            let opacity = |rt: &rune_ui::Runtime<State>, key: &str| rt.elements().into_iter().find(|e|
                e.key.as_deref() == Some(key) && (key == "across-thumb" || e.path.contains("rows-scroll-area"))).unwrap().opacity;
            assert_eq!(opacity(&rt, "scroll-bar"), 0.0);
            assert_eq!(opacity(&rt, "across-thumb"), 0.0);
            rt.pointer_move(rows[0] + rows[2] / 2., rows[1] + 12.);
            rt.frame(0.6);
            assert_eq!(opacity(&rt, "scroll-bar"), 0.0);
            assert_eq!(opacity(&rt, "across-thumb"), 0.0);
            rt.pointer_move(rows[0] + rows[2] - 17., rows[1] + 12.);
            rt.frame(0.7);
            rt.frame(1.1);
            assert_eq!(opacity(&rt, "scroll-bar"), 1.0);
            assert_eq!(opacity(&rt, "across-thumb"), 0.0);
            rt.pointer_move(rows[0] + rows[2] / 2., rows[1] + rows[3] - 17.);
            rt.frame(1.6);
            rt.frame(3.);
            assert_eq!(opacity(&rt, "scroll-bar"), 0.0);
            assert_eq!(opacity(&rt, "across-thumb"), 1.0);
            assert_eq!(crate::cursor::rect(&rt, "rows"), rows);
            let bar = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("scroll-bar")
                && e.path.contains("rows-scroll-area")).expect("arrange scrollbar").rect;
            assert!(bar[0] >= arrange[0] && bar[0] + bar[2] <= arrange[0] + arrange[2], "{n} tracks: the bar {bar:?} is inside the arranger {arrange:?}, not clipped off its edge");
            let below = crate::cursor::rect(&rt, "arrange-empty");
            assert!(below[3] >= rows[3] - ROW_H - 1.0, "{n} tracks: the list scrolls until its last track is at the top");
        }
    }
}
