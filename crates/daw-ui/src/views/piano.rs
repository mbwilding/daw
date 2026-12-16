//! The piano roll for the selected MIDI item. Click to add a note (or a chord) and drag to
//! stretch it; drag notes to move them and their right edge to resize; Shift clicks add to the
//! selection and Shift drags on empty space select a box; double or right click deletes. Below the grid
//! a lane edits velocities or a controller.

pub(crate) mod expression;
mod ruler;
pub(crate) use ruler::sync_transport;

use crate::app::{Dock, State};
use crate::kit::{chip, empty_state, icon, text_button};
use crate::media::ItemRef;
use crate::theme::*;
use crate::kit::Gesture;
use daw_core::{Cc, Edit, Expr, ExprPoint, Item, Note, NoteExpression, note_name};
use daw_midi::{Chord, Key as MusicKey, Scale};
use rune_ui::{Cursor, Drag, El, Key, KeyEvent, Phase, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};
use std::borrow::Cow;

pub const KEYS_W: f32 = 52.0;
pub const ROW: f32 = 11.0;
pub const LANE_H: f32 = 64.0;
const EDGE: f32 = 6.0;
/// A row's height when an item's notes are edited in the arrange view.
pub const INLINE_ROW: f32 = 8.0;
/// How tall the inline editor's grid is.
pub const INLINE_BODY_H: f32 = 200.0;

/// Where notes are edited: the MIDI editor panel, or inside the item in the arrange view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roll {
    Dock,
    Inline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Velocity,
    Cc(u8),
    /// One kind of per-note expression, drawn over each note.
    Note(Expr),
    /// Text, lyric, marker and other text events.
    Text,
}

/// The lanes under the piano roll, with their names and commands.
pub const LANES: [(Lane, &str, &str); 9] = [
    (Lane::Velocity, "Velocity", "midi-lane-velocity"),
    (Lane::Cc(Cc::MOD), "Mod wheel", "midi-lane-mod"),
    (Lane::Cc(Cc::EXPRESSION), "Expression", "midi-lane-expression"),
    (Lane::Cc(Cc::VOLUME), "Volume", "midi-lane-volume"),
    (Lane::Cc(Cc::SUSTAIN), "Sustain", "midi-lane-sustain"),
    (Lane::Cc(Cc::PITCH_BEND), "Pitch bend", "midi-lane-pitch-bend"),
    (Lane::Note(Expr::Pressure), "Note pressure", "midi-lane-pressure"),
    (Lane::Note(Expr::Timbre), "Note timbre", "midi-lane-timbre"),
    (Lane::Text, "Text events", "midi-lane-text"),
];

impl Lane {
    fn name(self) -> &'static str {
        LANES.iter().find(|(l, ..)| *l == self).map_or("CC", |(_, n, _)| n)
    }
}

/// The lane's name on `track`: a controller's own name there, as Rename lane gives it.
fn lane_label(s: &State, track: daw_core::TrackId) -> String {
    let own = match s.piano.lane {
        Lane::Cc(n) if n < 128 => s.project.track(track).and_then(|t| daw_core::note_names::cc_name_of(&t.note_names, s.piano.channel, n)),
        _ => None,
    };
    own.unwrap_or(s.piano.lane.name()).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteMode {
    Move,
    Resize,
    Velocity,
}

#[derive(Clone, Debug)]
pub struct NoteDrag {
    pub item: ItemRef,
    /// The note under the pointer, which the others follow.
    pub lead: usize,
    pub group: Vec<usize>,
    pub mode: NoteMode,
    pub original: Vec<Note>,
    pub notes: Vec<Note>,
    pub sounding: Vec<u8>,
    pub label: &'static str,
    /// What the drag does, from the mouse modifiers.
    pub act: crate::mouse::Act,
    /// The note's click, to run when it's let go without moving.
    pub click: Option<crate::mouse::Act>,
}

/// A note's expression curve being drawn.
#[derive(Clone, Debug)]
pub struct ExprDrag {
    pub item: ItemRef,
    pub note: usize,
    pub points: Vec<ExprPoint>,
    pub last: Option<(f64, f32)>,
    /// Drawn on the note in the roll rather than in the lane under it.
    pub inline: bool,
}

/// What a drag in a CC lane does, from the CC mouse modifiers.
#[derive(Clone, Debug)]
pub enum CcMode {
    /// Values painted along the drag, a point each grid step, or each quarter step when free.
    Paint { free: bool },
    /// The picked points moved, or copied, with `lead` under the pointer, from where they were.
    Move { original: Vec<Cc>, lead: usize, act: crate::mouse::Act },
    /// The points the drag passes over taken away.
    Erase,
    /// A straight line from where the drag began: new points along it, or the picked points'
    /// values set on it.
    Ramp { original: Vec<Cc>, from: (f64, u8), picked: bool },
    /// The values of the points the drag passes over set to it, nothing added; only the picked
    /// ones when `picked`.
    Edit { picked: bool },
    /// Points moved up and down together: a segment's ends, or every point in the time selection.
    Segment { original: Vec<Cc>, points: Vec<usize> },
    /// The curvature of the segment that starts at point `index`.
    Curve { original: Vec<Cc>, index: usize },
}

#[derive(Clone, Debug)]
pub struct CcDrag {
    pub item: ItemRef,
    pub cc: Vec<Cc>,
    /// Where the drag last was, as a beat and a value.
    pub last: Option<(f64, u8)>,
    pub mode: CcMode,
}

/// How a box dragged out picks what's inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    Replace,
    Add,
    Toggle,
}

/// A right button press in the MIDI editor, waiting to become a drag.
#[derive(Clone, Copy, Debug)]
pub struct RightPress {
    pub act: crate::mouse::Act,
    pub at: [f32; 2],
    /// In the CC lane showing this controller, rather than the notes.
    pub lane: Option<u8>,
    pub roll: Roll,
}

/// Notes being painted along a drag, one a step from where it began.
#[derive(Clone, Debug)]
pub struct Paint {
    pub act: crate::mouse::Act,
    /// The beat the first step starts at, and how long each step and note is.
    pub origin: f64,
    pub length: f64,
    /// Where among the view's rows the drag began.
    pub row: usize,
    /// The step and row the drag was last at.
    pub last: (i64, usize),
    /// Each note painted, as its step and pitch.
    pub cells: Vec<(i64, u8)>,
}

/// Which note rows the MIDI editor shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowView {
    #[default]
    All,
    /// Only rows with notes in the open item.
    Used,
    /// Rows with notes or names.
    Named,
    /// The track's custom note order, or the rows with notes or names when it has none.
    Custom,
}

impl RowView {
    pub const ALL: [(RowView, &'static str, &'static str); 4] = [
        (RowView::All, "rows-all", "Show all note rows"),
        (RowView::Used, "rows-used", "Hide unused note rows"),
        (RowView::Named, "rows-named", "Hide unused and unnamed note rows"),
        (RowView::Custom, "rows-custom", "Show custom note row view"),
    ];

    pub fn id(self) -> &'static str {
        RowView::ALL.iter().find(|v| v.0 == self).map_or("rows-all", |v| v.1)
    }
}

/// MIDI event filter: notes outside it are shown faded and left alone.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NoteFilter {
    pub on: bool,
    pub low: u8,
    pub high: u8,
    pub vel_low: u8,
    pub vel_high: u8,
    pub channel: Option<u8>,
}

impl Default for NoteFilter {
    fn default() -> Self {
        NoteFilter { on: false, low: 0, high: 127, vel_low: 1, vel_high: 127, channel: None }
    }
}

impl NoteFilter {
    pub fn passes(&self, n: &Note) -> bool {
        !self.on || (self.low..=self.high).contains(&n.pitch) && (self.vel_low..=self.vel_high).contains(&n.velocity) && self.channel.is_none_or(|c| c == n.channel)
    }
}

/// The note display mode in the MIDI editor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MidiMode {
    #[default]
    PianoRoll,
    EventList,
}

#[derive(Clone, Debug)]
pub struct Piano {
    pub(crate) expression: expression::Editor,
    ruler_drag: Option<(f64, f64)>,
    pub filter: NoteFilter,
    pub filter_open: bool,
    pub mode: MidiMode,
    /// How tall each note row is, zoomed vertically.
    pub row_h: f32,
    row_remainder: f32,
    scroll_grab: Option<f32>,
    /// Where the pointer is over the lane under the notes, for its readout.
    pub lane_at: Option<[f32; 2]>,
    /// How far the roll is zoomed in along time, 1 showing the whole item, and the beat at its
    /// left past the item's start.
    pub zoom: f64,
    pub scroll: f64,
    /// Pitch cursor for notes inserted with the keyboard.
    pub pitch_cursor: u8,
    /// The lowest pitch in view.
    pub low: u8,
    pub drag: Option<NoteDrag>,
    pub cc_drag: Option<CcDrag>,
    pub expr_drag: Option<ExprDrag>,
    /// A box being dragged out to select notes: grid points `[x0, y0, x1, y1]`.
    pub marquee: Option<[f32; 4]>,
    pub marquee_roll: Roll,
    /// How the box picks notes, and whether it sets the time selection too (ignoring snap).
    pub marquee_pick: Pick,
    pub marquee_time: Option<bool>,
    /// The notes the drag has touched, picking them or with `true` turning their pick over.
    pub touching: Option<(bool, Vec<usize>)>,
    pub paint: Option<Paint>,
    pub right: Option<RightPress>,
    /// The MIDI item whose notes are edited in the arrange view, and its lowest pitch shown.
    pub inline: Option<daw_core::ItemId>,
    pub inline_low: u8,
    pub selected: Vec<usize>,
    /// The velocity and length of the note last clicked or edited, which new notes take.
    pub velocity: u8,
    pub length: Option<f64>,
    /// A key on the keyboard held down to audition.
    pub key: Option<u8>,
    /// The item the view was last fitted to.
    pub fitted: Option<daw_core::ItemId>,
    pub chord: Chord,
    /// The note the last click added, so a double click there keeps it.
    pub added: Option<Note>,
    /// Alt is held over the notes, taking away each one the pointer passes.
    pub erasing: bool,
    pub ghosts: bool,
    pub lane: Lane,
    /// The shape new controller points take, and its tension for a bezier.
    pub cc_shape: (daw_core::Shape, f32),
    /// Which note rows show, and the first in view when that isn't every row.
    pub rows: RowView,
    pub first: usize,
    /// The channel for new notes and displayed note names.
    /// Clicking a note selects its channel.
    pub channel: u8,
    /// The controller points picked in the CC lane, by their index among the item's controllers.
    pub cc_selected: Vec<usize>,
    /// A box being dragged out in the CC lane to pick points, and how it picks them.
    pub cc_marquee: Option<([f32; 4], Pick)>,
    /// The note of a row being dragged to a new place in the custom note order.
    pub row_drag: Option<u8>,
    /// The length a looped item's source is being dragged to by its loop end marker.
    pub loop_drag: Option<(ItemRef, f64)>,
}

impl Default for Piano {
    fn default() -> Self {
        Piano { ruler_drag: None, expression: Default::default(), filter: NoteFilter::default(), filter_open: false, mode: MidiMode::PianoRoll, row_h: ROW, row_remainder: 0.0, scroll_grab: None, lane_at: None, zoom: 1.0, scroll: 0.0, pitch_cursor: 60, low: 48, drag: None, cc_drag: None, expr_drag: None, marquee: None, marquee_roll: Roll::Dock, marquee_pick: Pick::Add, marquee_time: None, touching: None, paint: None, right: None, inline: None, inline_low: 48, selected: Vec::new(), velocity: 100, length: None, key: None, fitted: None, added: None, erasing: false, chord: Chord::Single, ghosts: true, lane: Lane::Velocity, cc_shape: (daw_core::Shape::Square, 0.0), rows: RowView::All, first: 0, channel: 0, cc_selected: Vec::new(), cc_marquee: None, row_drag: None, loop_drag: None }
    }
}

fn black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// How an item's beats map onto the roll.
#[derive(Clone, Copy)]
struct Frame {
    /// The source beat at the item's left edge.
    origin: f64,
    beats: f64,
    per_beat: f32,
    /// The note of every row the view has, top down, how many there are, and the first in view.
    order: [u8; 128],
    count: usize,
    first: usize,
    /// It shows every row, as a keyboard.
    all: bool,
    rows: usize,
    /// Timeline beats at the source's start, for snapping to the arrange grid.
    anchor: f64,
    row: f32,
    /// The beats a pass of a looped source lasts: the roll shows every pass, each edits it.
    period: Option<f64>,
    filter: NoteFilter,
}

fn frame(s: &State, item: &Item, size: [f32; 2]) -> Frame {
    frame_in(s, item, size, Roll::Dock)
}

fn frame_in(s: &State, item: &Item, [w, h]: [f32; 2], roll: Roll) -> Frame {
    let t = &s.project.tempo;
    let clock = item.note_clock(t);
    let mut origin = clock.qn(item.position);
    let mut beats = (clock.qn(item.end()) - origin).max(1e-6);
    if roll == Roll::Dock {
        let shown = beats / s.piano.zoom.max(1.0);
        origin += s.piano.scroll.clamp(0.0, beats - shown);
        beats = shown;
    }
    let (row, low) = match roll {
        Roll::Dock => (s.piano.row_h, s.piano.low),
        Roll::Inline => (INLINE_ROW, s.piano.inline_low),
    };
    let rows = ((h / row).floor() as usize).max(1);
    let mut order = [0u8; 128];
    let view = if roll == Roll::Dock { s.piano.rows } else { RowView::All };
    let listed = if view == RowView::All { 0 } else { row_list(s, item, view, &mut order) };
    let (count, first) = if listed == 0 {
        for (k, o) in order.iter_mut().enumerate() {
            *o = 127 - k as u8;
        }
        (128, 127 - (low as usize + rows - 1).min(127))
    } else {
        (listed, s.piano.first.min(listed.saturating_sub(rows)))
    };
    let period = match &s.piano.loop_drag {
        Some((r, len)) if s.item(*r).is_some_and(|i| i.id == item.id) => Some(*len),
        _ => item.midi_loop(),
    };
    Frame { origin, beats, per_beat: w / beats as f32, order, count, first, all: listed == 0, rows, anchor: t.qn_at(item.position - item.offset), row, period, filter: s.piano.filter }
}

/// The rows a note row view shows, top down, written into `out`: how many. None means every row,
/// as when nothing is used or named.
fn row_list(s: &State, item: &Item, view: RowView, out: &mut [u8; 128]) -> usize {
    let track = target(s).map(|(r, _)| r.track);
    let custom = track.and_then(|t| s.project.track(t)).map_or(&[][..], |t| t.note_order.as_slice());
    if view == RowView::Custom && !custom.is_empty() {
        for (o, &p) in out.iter_mut().zip(custom.iter().rev()) {
            *o = p;
        }
        return custom.len().min(128);
    }
    let mut on = [false; 128];
    for n in item.notes().unwrap_or(&[]) {
        on[n.pitch as usize & 0x7F] = true;
    }
    if view != RowView::Used {
        for n in track.map_or(&[][..], |t| s.shown_note_names(t)).iter().filter(|n| !n.cc) {
            on[n.number as usize & 0x7F] = true;
        }
    }
    let mut n = 0;
    for p in (0..128u8).rev().filter(|&p| on[p as usize]) {
        out[n] = p;
        n += 1;
    }
    n
}

impl Frame {
    fn x(&self, beat: f64) -> f32 {
        ((beat - self.origin) as f32) * self.per_beat
    }

    /// Where among all the view's rows a note's row is.
    fn index_of(&self, pitch: u8) -> Option<usize> {
        self.order[..self.count].iter().position(|&p| p == pitch)
    }

    /// The row in view a note is on, when it is.
    fn row_of(&self, pitch: u8) -> Option<usize> {
        self.index_of(pitch)?.checked_sub(self.first).filter(|&k| k < self.rows)
    }

    fn y(&self, pitch: u8) -> f32 {
        self.row_of(pitch).map_or(-1e4, |k| k as f32 * self.row)
    }

    // A bend may enter the viewport while its source key is off screen.
    fn note_y(&self, pitch:u8) -> f32 {
        if self.all { (127. - pitch as f32 - self.first as f32) * self.row } else { self.y(pitch) }
    }

    fn beat_at(&self, x: f32) -> f64 {
        self.origin + (x / self.per_beat) as f64
    }

    /// The pass of a looped source in view at `beat` and how far along it's moved, first to
    /// last; one pass, unmoved, when it doesn't loop.
    fn shifts(&self) -> impl Iterator<Item = (i64, f64)> + use<> {
        let (ks, len) = match self.period {
            Some(len) => {
                let k0 = (self.origin / len + 1e-9).floor() as i64;
                (k0..((self.origin + self.beats) / len - 1e-9).ceil().max(k0 as f64 + 1.0).min(k0 as f64 + 4096.0) as i64, len)
            }
            None => (0..1, 0.0),
        };
        ks.map(move |k| (k, k as f64 * len))
    }

    /// Where note `n` sounds in each pass, from its start to its end, cut at the pass's end;
    /// none when it starts outside the source a looped item plays.
    fn span(&self, n: &Note) -> Option<(f64, f64)> {
        match self.period {
            Some(len) if !(0.0..len).contains(&n.start) => None,
            Some(len) => Some((n.start, (n.start + n.length).min(len))),
            None => Some((n.start, n.start + n.length)),
        }
    }

    /// A beat in view as a beat of the source, folded back into its first pass when it loops.
    fn fold(&self, beat: f64) -> f64 {
        self.period.map_or(beat, |len| beat - (beat / len + 1e-9).floor() * len)
    }

    /// The place among all the view's rows of the one at `y`, the nearest end past either.
    fn index_at(&self, y: f32) -> usize {
        (self.first as i64 + (y / self.row).floor() as i64).clamp(0, self.count as i64 - 1) as usize
    }

    fn pitch_at(&self, y: f32) -> u8 {
        self.order[self.index_at(y)]
    }

    /// Each row in view, top down, and its note.
    fn shown(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        self.order[self.first..self.count].iter().take(self.rows).copied().enumerate()
    }
}

fn step(s: &State) -> f64 {
    s.grid.qn()
}

fn snap(s: &State, f: &Frame, beat: f64) -> f64 {
    if !s.snap {
        return beat;
    }
    s.project.tempo.snap_qn(f.anchor + beat, daw_core::tempo::Step::Qn(step(s))) - f.anchor
}

fn snap_down(s: &State, f: &Frame, beat: f64) -> f64 {
    if !s.snap {
        return beat;
    }
    let t = &s.project.tempo;
    let at = f.anchor + beat;
    let start = t.qn_at_bar(t.bar_at_qn(at).floor());
    start + ((at - start) / step(s)).floor() * step(s) - f.anchor
}

/// The MIDI item the roll shows: the selected item, if it is MIDI.
pub fn target(s: &State) -> Option<(ItemRef, &Item)> {
    let r = s.item?;
    let item = s.item(r)?;
    item.notes().map(|_| (r, item))
}

fn notes<'a>(s: &'a State, r: ItemRef, item: &'a Item) -> &'a [Note] {
    match &s.piano.drag {
        Some(d) if d.item == r => &d.notes,
        _ => item.notes().unwrap_or(&[]),
    }
}

/// The very same notes we commit on release. Keep the sources where they are while copying.
fn copied_notes(d: &NoteDrag) -> Vec<Note> {
    let mut notes = d.original.clone();
    notes.extend(d.group.iter().map(|&i| d.notes[i]));
    notes
}

fn preview<'a>(s: &'a State, r: ItemRef, item: &'a Item) -> (std::borrow::Cow<'a, [Note]>, Vec<bool>) {
    if let Some(d) = &s.piano.drag && d.item == r && d.act.copies() && d.notes != d.original {
        let notes = copied_notes(d);
        let mut picked = vec![false; notes.len()];
        picked[d.original.len()..].fill(true);
        return (notes.into(), picked);
    }
    let shown = notes(s, r, item);
    let picked = if s.item == Some(r) { marks(&s.piano.selected, shown.len()) } else { Vec::new() };
    (shown.into(), picked)
}

/// `pitch`, moved to the nearest note of the key when notes snap to it.
fn in_key(s: &State, pitch: u8) -> u8 {
    match s.project.key {
        Some(k) if s.project.key_snap => k.nearest(pitch),
        _ => pitch,
    }
}

// Sample the same centerline for painting and picking, even on steep glides.
fn bend_samples(left: f32, right: f32, center: impl Fn(f32) -> f32) -> impl Iterator<Item = [f32; 2]> {
    let steps = ((right - left) * 0.5).ceil().max(1.) as usize;
    (0..=steps).map(move |k| {
        let x = left + (right - left) * (k as f32 / steps as f32);
        [x, center(x)]
    })
}

// Keep round caps inside the note's time span. Only ease the last diameter
// at each end inward, leaving the pitch and timing of interior points intact.
fn bend_outline(x0: f32, x1: f32, row: f32) -> (f32, impl Fn([f32; 2]) -> [f32; 2]) {
    let span = x1 - x0;
    let width = (row - 2.).min((span - 1.5).max(1.));
    let inset = ((width + 1.) * 0.5).min(span * 0.45);
    let reach = (inset * 2.).min(span * 0.5).max(f32::EPSILON);
    (width, move |[x, y]| {
        let start = (1. - (x - x0) / reach).max(0.);
        let end = (1. - (x1 - x) / reach).max(0.);
        [x + inset * (start - end), y]
    })
}

fn touches_bend([x, y]: [f32; 2], radius: f32, mut path: impl Iterator<Item = [f32; 2]>) -> bool {
    let Some([mut ax, mut ay]) = path.next() else { return false };
    for [bx, by] in path {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(f32::EPSILON)).clamp(0., 1.);
        if (x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2) <= radius * radius {
            return true;
        }
        (ax, ay) = (bx, by);
    }
    false
}

/// The note under `x` and `y` in whichever pass of a looped source it falls, and whether it's
/// at the note's end.
fn hit(f: &Frame, item: &Item, notes: &[Note], x: f32, y: f32) -> Option<(usize, bool)> {
    f.shifts().find_map(|(_, shift)| {
        notes.iter().enumerate().rev().filter(|(_, n)| f.filter.passes(n)).find_map(|(i, n)| {
            let (a, b) = f.span(n)?;
            let (x0, x1) = (f.x(a + shift), f.x(b + shift));
            if x < x0 || x > x1.max(x0 + 3.) || (!f.all && f.row_of(n.pitch).is_none()) { return None; }
            let radius = f.row * 0.5;
            let base = f.note_y(n.pitch) + radius;
            let inside = if let Some(bend) = curve(item, n, Expr::Pitch).filter(|e| !e.points.is_empty()) {
                let center = |px| base - f.row * bend.value_at(f.beat_at(px) - shift - a);
                let (_, inset) = bend_outline(x0, x1, f.row);
                // Include the inset of the round ends in the pick region.
                touches_bend([x, y], radius, bend_samples((x - f.row).max(x0), (x + f.row).min(x1), center).map(inset))
            } else {
                (y - base).abs() <= radius
            };
            inside.then_some((i, x >= x1 - EDGE.min((x1 - x0) / 3.0)))
        })
    })
}

/// Arrows over a note's end, a hand over the rest of it, and a crosshair where a click adds one.
fn note_cursor(s: &State, r: ItemRef, item: &Item, p: &rune_ui::PointerEvent, roll: Roll) -> Cursor {
    let f = frame_in(s, item, [p.w, p.h], roll);
    if roll == Roll::Dock && s.piano.expression.direct { return Cursor::Crosshair; }
    match hit(&f, item, notes(s, r, item), p.x, p.y) {
        Some((_, true)) => Cursor::ResizeEw,
        Some(_) => Cursor::Grab,
        None => Cursor::Crosshair,
    }
}

/// The shape while notes of `r` are dragged or a box is dragged out to select them.
fn drag_cursor(s: &State, r: ItemRef) -> Option<Cursor> {
    let held = s.piano.drag.as_ref().filter(|d| d.item == r).map(|d| match d.mode {
        NoteMode::Move => Cursor::Grabbing,
        NoteMode::Resize => Cursor::ResizeEw,
        NoteMode::Velocity => Cursor::ResizeNs,
    });
    held.or(s.piano.marquee.map(|_| Cursor::Crosshair))
}

fn sound(s: &State, r: ItemRef, pitch: u8, velocity: u8) {
    if let Some(e) = s.engine.as_ref() {
        e.send_midi(r.track, if velocity > 0 { [0x90, pitch, velocity] } else { [0x80, pitch, 0] });
    }
}

fn sound_all(s: &State, r: ItemRef, pitches: &[u8], velocity: u8) {
    for &p in pitches {
        sound(s, r, p, velocity);
    }
}

fn grid_drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    if s.piano.expression.direct {
        if tx.button() != rune_ui::PointerButton::Secondary {
            expression::drag(s, d, 0, tx.mods(), true);
        }
    } else {
        grid_drag_in(s, d, tx, Roll::Dock);
    }
}

fn grid_drag_in(s: &mut State, d: &mut Drag, tx: &mut Tx, roll: Roll) {
    let Some((r, item)) = target(s) else { return };
    let f = frame_in(s, item, [d.w, d.h], roll);
    match d.phase {
        Phase::Down => {
            use crate::mouse::{Act, act_for};
            let list = item.notes().unwrap_or(&[]).to_vec();
            let (x, y) = (d.start_x, d.start_y);
            let mods = tx.mods();
            let under = hit(&f, item, &list, x, y);
            s.piano.erasing = false;
            s.piano.paint = None;
            if tx.button() == rune_ui::PointerButton::Secondary {
                s.piano.right = Some(RightPress { act: act_for(&s.settings, "midi-right", mods), at: [x, y], lane: None, roll });
                return;
            }
            if crate::kit::double(d.clicks) {
                match under {
                    Some((index, _)) => {
                        if act_for(&s.settings, "midi-note-double", mods) == Act::Delete && s.piano.added.take() != Some(list[index]) {
                            let kept = list.iter().enumerate().filter(|&(i, _)| i != index).map(|(_, n)| *n).collect();
                            store(s, r, "Delete note", kept, Vec::new());
                        }
                    }
                    None => {
                        let act = act_for(&s.settings, "midi-roll-double", mods);
                        if matches!(act, Act::InsertNote | Act::InsertNoteFree) {
                            let drag = insert_drag(s, &f, r, list, x, y, act.free());
                            s.piano.drag = Some(drag);
                            finish(s, false);
                        }
                    }
                }
                return;
            }
            s.piano.added = None;
            let drag = match under {
                Some((index, edge)) => {
                    let act = act_for(&s.settings, if edge { "midi-note-edge" } else { "midi-note" }, mods);
                    if act == Act::NotePitch && !edge {
                        let n = list[index];
                        let points = s.item(r).and_then(|it| curve(it, &n, Expr::Pitch)).map(|e| e.points.clone()).unwrap_or_default();
                        s.piano.expr_drag = Some(ExprDrag { item: r, note: index, points, last: None, inline: true });
                        expr_paint(s, &f, n, x, bend_at(s, &f, &n, y, mods.shift));
                        return;
                    }
                    let click = act_for(&s.settings, "midi-note-click", mods);
                    if !s.piano.selected.contains(&index) {
                        note_pick(s, &list, index, click, mods);
                    }
                    s.piano.channel = list[index].channel;
                    let alone = matches!(act, Act::TrimAlone | Act::TrimAloneFree);
                    let group = if alone { vec![index] } else { s.piano.selected.clone() };
                    let mode = match act {
                        _ if edge => NoteMode::Resize,
                        Act::Velocity => NoteMode::Velocity,
                        _ => NoteMode::Move,
                    };
                    let label = match act {
                        _ if edge && act.stretches() => "Stretch notes",
                        _ if edge => "Resize notes",
                        Act::Copy | Act::CopyFree => "Copy notes",
                        Act::Velocity => "Velocity",
                        _ => "Move notes",
                    };
                    NoteDrag { item: r, lead: index, group, mode, original: list.clone(), notes: list, sounding: Vec::new(), label, act, click: Some(click) }
                }
                None => match act_for(&s.settings, "midi-roll", mods) {
                    Act::Marquee => {
                        s.piano.marquee = Some([x, y, x, y]);
                        s.piano.marquee_roll = roll;
                        (s.piano.marquee_pick, s.piano.marquee_time) = (Pick::Replace, None);
                        return;
                    }
                    act @ (Act::PaintNotes | Act::PaintNotesFree | Act::PaintLine | Act::PaintLineFree | Act::PaintChords | Act::PaintRow | Act::PaintStack) => {
                        return paint_start(s, &f, r, list, act, x, y);
                    }
                    act @ (Act::Touch | Act::TouchToggle) => {
                        s.piano.touching = Some((act == Act::TouchToggle, Vec::new()));
                        return touch_at(s, &list, &f, x, y);
                    }
                    Act::Erase => {
                        s.piano.erasing = true;
                        erase_at(s, &f, r, x, y, "Erase notes", Gesture::Begin);
                        return;
                    }
                    Act::CopySelected if !s.piano.selected.is_empty() => {
                        let at = snap(s, &f, f.beat_at(x)).max(0.0);
                        let pitch = f.pitch_at(y);
                        let picked: Vec<Note> = s.piano.selected.iter().filter_map(|&i| list.get(i).copied()).collect();
                        let (first, lead) = picked.iter().enumerate().min_by(|a, b| a.1.start.total_cmp(&b.1.start)).map(|(k, n)| (n.start, k)).unwrap_or((0.0, 0));
                        let lead_pitch = picked.get(lead).map_or(pitch, |n| n.pitch);
                        let mut notes = list.clone();
                        let from = notes.len();
                        notes.extend(picked.iter().map(|n| Note { start: n.start - first + at, pitch: (n.pitch as i32 + pitch as i32 - lead_pitch as i32).clamp(0, 127) as u8, id: 0, ..*n }));
                        let group: Vec<usize> = (from..notes.len()).collect();
                        s.piano.selected = group.clone();
                        NoteDrag { item: r, lead: from + lead, group, mode: NoteMode::Move, original: notes.clone(), notes, sounding: Vec::new(), label: "Copy notes", act: Act::Move, click: None }
                    }
                    Act::InsertNote | Act::InsertNoteFree => insert_drag(s, &f, r, list, x, y, act_for(&s.settings, "midi-roll", mods).free()),
                    _ => {
                        let click = act_for(&s.settings, "midi-roll-click", mods);
                        roll_click(s, &f, r, list, x, y, click);
                        return;
                    }
                },
            };
            if let Some(n) = drag.notes.get(drag.lead) {
                s.piano.pitch_cursor = n.pitch;
            }
            let created = drag.label.starts_with("Add");
            let sounding: Vec<u8> = if created || drag.mode == NoteMode::Move { drag.group.iter().filter_map(|&i| drag.notes.get(i).map(|n| n.pitch)).collect() } else { Vec::new() };
            sound_all(s, r, &sounding, s.piano.velocity);
            s.piano.drag = Some(NoteDrag { sounding, ..drag });
        }
        Phase::Move => {
            use crate::mouse::Act;
            if s.piano.right.is_some() || s.piano.touching.is_some() {
                return right_drag(s, d, roll);
            }
            if s.piano.paint.is_some() {
                return paint_at(s, &f, d.x, d.y);
            }
            if let Some(n) = s.piano.expr_drag.as_ref().filter(|e| e.inline).and_then(|e| item.notes()?.get(e.note).copied()) {
                expr_paint(s, &f, n, d.x, bend_at(s, &f, &n, d.y, tx.mods().shift));
                return;
            }
            if let Some(m) = s.piano.marquee.as_mut() {
                m[2] = d.x;
                m[3] = d.y;
                return;
            }
            if s.piano.erasing {
                erase_at(s, &f, r, d.x, d.y, "Erase notes", Gesture::Update);
                return;
            }
            let step = step(s);
            let Some(mut drag) = s.piano.drag.take() else { return };
            let lead = drag.original[drag.lead];
            let (mut dx, mut dy) = (d.dx, d.dy);
            if drag.act == Act::OneAxis {
                if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 }
            }
            let moved = (dx / f.per_beat) as f64;
            let snap = |s: &State, f: &Frame, beat: f64| if drag.act.free() { beat } else { snap(s, f, beat) };
            match drag.mode {
                NoteMode::Velocity => {
                    for &i in &drag.group {
                        drag.notes[i].velocity = (drag.original[i].velocity as f32 - dy * 0.5).round().clamp(1.0, 127.0) as u8;
                    }
                }
                NoteMode::Resize if drag.act.stretches() => {
                    let first = drag.group.iter().map(|&i| drag.original[i].start).fold(f64::MAX, f64::min);
                    let end = lead.start + lead.length;
                    let to = snap(s, &f, end + moved).max(first + step);
                    let k = (to - first) / (end - first).max(1e-9);
                    for &i in &drag.group {
                        let o = drag.original[i];
                        drag.notes[i].start = first + (o.start - first) * k;
                        drag.notes[i].length = (o.length * k).max(step / 4.0);
                    }
                }
                NoteMode::Move => {
                    let shift = snap(s, &f, lead.start + moved).max(0.0) - lead.start;
                    let earliest = drag.group.iter().map(|&i| drag.original[i].start).fold(f64::MAX, f64::min);
                    let shift = shift.max(-earliest);
                    let latest = drag.group.iter().map(|&i| drag.original[i].start).fold(f64::MIN, f64::max);
                    let shift = f.period.map_or(shift, |len| shift.min(len - 1e-6 - latest));
                    let places = drag.group.iter().filter_map(|&i| f.index_of(drag.original[i].pitch));
                    let (top, bottom) = places.fold((f.count as i64, 0i64), |(t, b), k| (t.min(k as i64), b.max(k as i64)));
                    let rows = (-(dy / f.row).round() as i64).clamp(bottom - (f.count as i64 - 1), top.max(0));
                    for &i in &drag.group {
                        let o = drag.original[i];
                        drag.notes[i].start = o.start + shift;
                        let Some(k) = f.index_of(o.pitch) else { continue };
                        let pitch = f.order[(k as i64 - rows) as usize];
                        drag.notes[i].pitch = if rows == 0 || !f.all { pitch } else { in_key(s, pitch) };
                    }
                }
                NoteMode::Resize => {
                    let stretch = (snap(s, &f, lead.start + lead.length + moved) - lead.start).max(step) - lead.length;
                    for &i in &drag.group {
                        drag.notes[i].length = (drag.original[i].length + stretch).max(step);
                    }
                }
            }
            let now: Vec<u8> = if drag.sounding.is_empty() { Vec::new() } else { drag.group.iter().map(|&i| drag.notes[i].pitch).collect() };
            if now != drag.sounding {
                sound_all(s, r, &drag.sounding, 0);
                sound_all(s, r, &now, drag.notes[drag.lead].velocity);
                drag.sounding = now;
            }
            s.piano.drag = Some(drag);
        }
        Phase::Up => {
            if s.piano.right.is_some() || s.piano.touching.is_some() {
                return right_drag(s, d, roll);
            }
            if s.piano.paint.is_some() {
                s.piano.paint = None;
                return finish(s, d.cancelled());
            }
            if s.piano.expr_drag.as_ref().is_some_and(|e| e.inline) {
                return expr_commit(s, r, Expr::Pitch, d.cancelled());
            }
            if s.piano.erasing {
                let still = d.dx.abs() < 3.0 && d.dy.abs() < 3.0;
                let (list, item) = (item.notes().unwrap_or(&[]).to_vec(), Box::new(item.clone()));
                s.piano.erasing = false;
                s.gesture("Erase notes", Edit::SetItem { track: r.track, index: r.index, item }, if d.cancelled() || still { Gesture::Cancel } else { Gesture::Commit });
                if still && !d.cancelled() {
                    let click = crate::mouse::act_for(&s.settings, "midi-roll-click", tx.mods());
                    roll_click(s, &f, r, list, d.x, d.y, click);
                }
                return;
            }
            if d.dx.abs() < 3.0 && d.dy.abs() < 3.0 && !d.cancelled()
                && let Some(drag) = s.piano.drag.as_ref().filter(|g| g.notes == g.original)
                && let Some(click) = drag.click
            {
                let (lead, list) = (drag.lead, drag.original.clone());
                finish(s, false);
                note_click(s, &f, r, &list, lead, click, tx.mods());
                return;
            }
            let Some([x0, y0, x1, y1]) = s.piano.marquee else { return finish(s, d.cancelled()) };
            let (a, b) = (f.beat_at(x0.min(x1)), f.beat_at(x0.max(x1)));
            let rows = f.index_at(y0.min(y1))..=f.index_at(y0.max(y1));
            let notes = item.notes().unwrap_or(&[]);
            let inside = |n: &Note| f.span(n).is_some_and(|(x, y)| f.shifts().any(|(_, k)| x + k < b && y + k > a));
            let boxed: Vec<usize> = notes.iter().enumerate().filter(|(_, n)| f.filter.passes(n) && inside(n) && f.index_of(n.pitch).is_some_and(|k| rows.contains(&k))).map(|(i, _)| i).collect();
            s.piano.marquee = None;
            pick_boxed(&mut s.piano.selected, boxed, s.piano.marquee_pick);
            if let Some(free) = s.piano.marquee_time.take() {
                let at = |s: &State, beat: f64| {
                    let beat = if free { beat } else { snap(s, &f, beat) };
                    s.project.tempo.secs_at(f.anchor + beat.max(0.0))
                };
                let range = (at(s, a), at(s, b));
                s.set_selection(Some(range));
            }
        }
    }
}

/// Save notes edited by a drag or a command, keeping the selection on the same notes.
fn store(s: &mut State, r: ItemRef, label: &str, mut notes: Vec<Note>, selected: Vec<usize>) {
    let Some(mut item) = s.item(r).cloned() else { return };
    let moved = daw_midi::sort(&mut notes);
    s.piano.selected = selected.into_iter().filter_map(|i| moved.get(i).copied()).collect();
    if let Some((list, expr)) = item.expression_mut() {
        *list = notes;
        daw_core::expression::tidy(list, expr);
    }
    s.set_item(label, r, item);
}

/// A note added where a press in empty space at `x`, `y` lands, ready to drag longer or to
/// another pitch: on the grid unless `free`.
fn insert_drag(s: &mut State, f: &Frame, r: ItemRef, list: Vec<Note>, x: f32, y: f32, free: bool) -> NoteDrag {
    let beat = f.beat_at(x);
    let down = |s: &State, b: f64| if free { b } else { snap_down(s, f, b) };
    let start = match f.period {
        Some(len) => (down(s, beat) - (beat / len).floor() * len).clamp(0.0, (len - 1e-6).max(0.0)),
        None => down(s, beat).max(0.0),
    };
    let pitches = daw_midi::chord(in_key(s, f.pitch_at(y)), s.piano.chord, s.project.key);
    let mut notes = list;
    let first = notes.len();
    let length = s.piano.length.unwrap_or_else(|| step(s));
    notes.extend(pitches.iter().map(|&pitch| Note { start, length, pitch, velocity: s.piano.velocity, release_velocity: 0, id: 0, muted: false, channel: s.piano.channel }));
    let group: Vec<usize> = (first..notes.len()).collect();
    s.piano.selected = group.clone();
    let act = if free { crate::mouse::Act::MoveFree } else { crate::mouse::Act::Move };
    NoteDrag { item: r, lead: first, group, mode: NoteMode::Move, original: notes.clone(), notes, sounding: Vec::new(), label: if pitches.len() > 1 { "Add chord" } else { "Add note" }, act, click: None }
}

/// Paint notes from a press in empty space at `x`, `y`.
fn paint_start(s: &mut State, f: &Frame, r: ItemRef, list: Vec<Note>, act: crate::mouse::Act, x: f32, y: f32) {
    let length = s.piano.length.unwrap_or_else(|| step(s));
    let beat = f.beat_at(x);
    let origin = if act.free() { beat } else { snap_down(s, f, beat) };
    let row = f.index_at(y);
    s.piano.selected.clear();
    let lead = list.len();
    s.piano.drag = Some(NoteDrag { item: r, lead, group: Vec::new(), mode: NoteMode::Move, original: list.clone(), notes: list, sounding: Vec::new(), label: "Paint notes", act: crate::mouse::Act::Move, click: None });
    s.piano.paint = Some(Paint { act, origin, length, row, last: (0, row), cells: Vec::new() });
    paint_at(s, f, x, y);
}

/// A paint drag going on to `x`, `y`.
fn paint_at(s: &mut State, f: &Frame, x: f32, y: f32) {
    use crate::mouse::Act;
    let (Some(mut p), Some(mut drag)) = (s.piano.paint.take(), s.piano.drag.take()) else { return };
    let k = ((f.beat_at(x) - p.origin) / p.length).floor() as i64;
    let row = f.index_at(y);
    let pitch = |s: &State, row: usize| in_key(s, f.order[row.min(f.count.saturating_sub(1))]);
    let first = p.cells.is_empty();
    match p.act {
        Act::PaintLine | Act::PaintLineFree => {
            p.cells = (0..=k.abs())
                .map(|i| {
                    let t = if k == 0 { 0.0 } else { i as f64 / k.abs() as f64 };
                    let at = (p.row as f64 + (row as f64 - p.row as f64) * t).round() as usize;
                    (i * k.signum(), pitch(s, at))
                })
                .collect();
        }
        Act::PaintRow => p.cells = (0..=k.abs()).map(|i| (i * k.signum(), pitch(s, p.row))).collect(),
        Act::PaintStack => p.cells = (p.row.min(row)..=p.row.max(row)).map(|at| (0, pitch(s, at))).collect(),
        _ => {
            let (from, _) = p.last;
            let steps: Vec<i64> = if first || from == k { vec![k] } else if k > from { (from + 1..=k).collect() } else { (k..from).rev().collect() };
            let note = pitch(s, row);
            for at in steps {
                if p.act != Act::PaintChords || at != from || first {
                    p.cells.retain(|c| c.0 != at);
                }
                if !p.cells.contains(&(at, note)) {
                    p.cells.push((at, note));
                }
            }
        }
    }
    p.last = (k, row);
    let shape = |&(at, pitch): &(i64, u8)| {
        let start = p.origin + at as f64 * p.length;
        (start >= 0.0).then_some(Note { start, length: p.length, pitch, velocity: s.piano.velocity, release_velocity: 0, id: 0, muted: false, channel: s.piano.channel })
    };
    drag.notes.clone_from(&drag.original);
    drag.notes.extend(p.cells.iter().filter_map(shape));
    drag.group = (drag.original.len()..drag.notes.len()).collect();
    s.piano.selected.clone_from(&drag.group);
    s.piano.drag = Some(drag);
    s.piano.paint = Some(p);
}

/// Select note `index` of `list` with left-click action `act`.
fn note_pick(s: &mut State, list: &[Note], index: usize, act: crate::mouse::Act, mods: rune_ui::Mods) {
    use crate::mouse::Act;
    let plain = rune_ui::Mods::default();
    let m = match act {
        Act::PickRange => rune_ui::Mods { shift: true, ..plain },
        Act::PickToggle => rune_ui::Mods { cmd: true, ctrl: true, ..plain },
        _ => plain,
    };
    let _ = mods;
    pick_note(&mut s.piano.selected, list, index, m);
}

/// A left click on note `lead` of `list` without dragging.
fn note_click(s: &mut State, f: &Frame, r: ItemRef, list: &[Note], lead: usize, act: crate::mouse::Act, mods: rune_ui::Mods) {
    use crate::mouse::Act;
    let Some(n) = list.get(lead).copied() else { return };
    match act {
        Act::PickToggle => {
            pick_note(&mut s.piano.selected, list, lead, rune_ui::Mods { cmd: true, ctrl: true, ..Default::default() });
        }
        Act::PickRange => {}
        Act::SelectMeasure => {
            let t = &s.project.tempo;
            let bar = t.bar_at_qn(f.anchor + n.start).floor();
            let (a, b) = (t.qn_at_bar(bar) - f.anchor, t.qn_at_bar(bar + 1.0) - f.anchor);
            s.piano.selected = list.iter().enumerate().filter(|(_, m)| m.start >= a - 1e-9 && m.start < b - 1e-9).map(|(i, _)| i).collect();
        }
        Act::SelectLater => s.piano.selected = list.iter().enumerate().filter(|(_, m)| m.start >= n.start - 1e-9).map(|(i, _)| i).collect(),
        _ => note_pick(s, list, lead, act, mods),
    }
    if matches!(act, Act::SelectCursor | Act::SelectCursorFree) {
        let at = s.project.tempo.secs_at(f.anchor + n.start);
        s.seek(at);
    }
    let _ = r;
}

/// A left click in empty space at `x`, `y` without dragging.
fn roll_click(s: &mut State, f: &Frame, r: ItemRef, list: Vec<Note>, x: f32, y: f32, act: crate::mouse::Act) {
    use crate::mouse::Act;
    match act {
        Act::CursorDeselect | Act::CursorDeselectFree => {
            s.piano.selected.clear();
            let beat = if act.free() { f.beat_at(x) } else { snap(s, f, f.beat_at(x)) };
            let at = s.project.tempo.secs_at(f.anchor + beat.max(0.0));
            s.seek(at);
        }
        Act::Deselect => s.piano.selected.clear(),
        Act::InsertNote | Act::InsertNoteFree => {
            let drag = insert_drag(s, f, r, list, x, y, act.free());
            s.piano.drag = Some(drag);
            finish(s, false);
        }
        _ => {}
    }
}

/// Take away the notes under `x`, `y`, as a drag erasing them goes.
fn erase_at(s: &mut State, f: &Frame, r: ItemRef, x: f32, y: f32, label: &str, g: Gesture) {
    let Some(mut item) = s.item(r).cloned() else { return };
    let Some((index, _)) = item.notes().and_then(|n| hit(f, &item, n, x, y)) else {
        if g == Gesture::Begin {
            s.gesture(label, Edit::SetItem { track: r.track, index: r.index, item: Box::new(item) }, g);
        }
        return;
    };
    if let Some((list, expr)) = item.expression_mut() {
        list.remove(index);
        daw_core::expression::tidy(list, expr);
    }
    s.piano.selected.clear();
    s.gesture(label, Edit::SetItem { track: r.track, index: r.index, item: Box::new(item) }, g);
}

fn finish(s: &mut State, canceled: bool) {
    let Some(drag) = s.piano.drag.take() else { return };
    sound_all(s, drag.item, &drag.sounding, 0);
    if canceled {
        return;
    }
    if let Some(n) = drag.notes.get(drag.lead) {
        s.piano.velocity = n.velocity;
        s.piano.length = Some(n.length);
        s.piano.added = drag.label.starts_with("Add").then_some(*n);
    }
    if drag.notes == drag.original && !drag.label.starts_with("Add") {
        return;
    }
    let selected = s.piano.selected.clone();
    if drag.act.copies() {
        let notes = copied_notes(&drag);
        let from = drag.original.len();
        return store(s, drag.item, drag.label, notes, (from..from + drag.group.len()).collect());
    }
    store(s, drag.item, drag.label, drag.notes, selected);
}

/// A right click in a CC lane: the point under it is picked, unless it already is, and the CC
/// lane's menu opens.
fn cc_menu_at(s: &mut State, at: rune_ui::PointerEvent, controller: u8, tx: &mut Tx) {
    let Some((_, item)) = target(s) else { return };
    let f = frame(s, item, [at.w, 1.0]);
    if let Some(i) = cc_hit(&f, item.cc(), controller, [at.x, at.y, at.h])
        && !s.piano.cc_selected.contains(&i)
    {
        s.piano.cc_selected = vec![i];
    }
    super::menus::cc_context(s, at.window(), tx);
}

/// A right click in the notes: the note under it is selected, unless it already is, and the
/// notes menu opens.
fn note_menu_at(s: &mut State, at: rune_ui::PointerEvent, roll: Roll, tx: &mut Tx) {
    let Some((_, item)) = target(s) else { return };
    let f = frame_in(s, item, [at.w, at.h], roll);
    let notes = item.notes().unwrap_or(&[]);
    if let Some((index, _)) = hit(&f, item, notes, at.x, at.y)
        && !s.piano.selected.contains(&index)
    {
        s.piano.selected = vec![index];
    }
    super::menus::notes_context(s, at.window(), tx);
}

/// A click on note `index` with `m` held, as tracks take one: Ctrl adds it or takes it away,
/// Shift takes every note between it and the last one clicked, in time and pitch, and Ctrl
/// Shift adds those. Returns false when it took the note away, so nothing drags.
pub fn pick_note(selected: &mut Vec<usize>, notes: &[Note], index: usize, m: rune_ui::Mods) -> bool {
    crate::kit::pick(selected, index, m, |a, b| {
        let (Some(from), Some(to)) = (notes.get(a), notes.get(b)) else { return Vec::new() };
        let (t0, t1) = (from.start.min(to.start), from.start.max(to.start));
        let (p0, p1) = (from.pitch.min(to.pitch), from.pitch.max(to.pitch));
        notes.iter().enumerate().filter(|(_, n)| n.start >= t0 - 1e-9 && n.start <= t1 + 1e-9 && (p0..=p1).contains(&n.pitch)).map(|(i, _)| i).collect()
    })
}

/// Which of `count` notes are among `selected`, to look up by index.
fn marks(selected: &[usize], count: usize) -> Vec<bool> {
    let mut on = vec![false; count];
    for &i in selected {
        if let Some(m) = on.get_mut(i) {
            *m = true;
        }
    }
    on
}

/// The selected notes, or every note when none are.
fn chosen(s: &State, count: usize) -> Vec<usize> {
    let notes = target(s).and_then(|(_, i)| i.notes()).unwrap_or(&[]);
    let passes = |i: usize| notes.get(i).is_some_and(|n| s.piano.filter.passes(n));
    if s.piano.selected.is_empty() { (0..count).filter(|&i| passes(i)).collect() } else { s.piano.selected.iter().copied().filter(|&i| i < count).collect() }
}

impl State {
    fn edit_notes(&mut self, label: &str, f: impl FnOnce(&mut Vec<Note>, &[usize], &Frame) -> bool) {
        let Some((r, item)) = target(self) else { return };
        let f2 = frame(self, item, self.lives.piano_size.get());
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let which = chosen(self, notes.len());
        if which.is_empty() || !f(&mut notes, &which, &f2) {
            return;
        }
        let selected = self.piano.selected.clone();
        store(self, r, label, notes, selected);
    }

    pub fn legato_notes(&mut self) {
        self.edit_notes("Legato", |n, w, _| {
            daw_midi::legato(n, w);
            true
        });
    }

    /// Mute the chosen notes, or play them again when they all are muted.
    pub fn mute_notes(&mut self) {
        self.edit_notes("Mute notes", |n, w, _| {
            let on = !w.iter().all(|&i| n[i].muted);
            for &i in w {
                n[i].muted = on;
            }
            true
        });
    }

    /// The edit cursor in the open item's beats.
    fn cursor_beat(&self, f: &Frame) -> f64 {
        let beat = self.project.tempo.qn_at(self.cursor) - f.anchor;
        f.period.map_or(beat, |len| beat.rem_euclid(len))
    }

    /// "Split notes": the chosen notes under the edit cursor, in two. False when
    /// there are none.
    pub fn split_notes(&mut self) -> bool {
        let Some((r, item)) = target(self) else { return false };
        let at = self.cursor_beat(&frame(self, item, self.lives.piano_size.get()));
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let crossing: Vec<usize> = chosen(self, notes.len()).into_iter().filter(|&i| notes[i].start + 1e-9 < at && at < notes[i].start + notes[i].length - 1e-9).collect();
        if crossing.is_empty() {
            return false;
        }
        let mut selected = self.piano.selected.clone();
        for i in crossing {
            let n = notes[i];
            notes[i].length = at - n.start;
            selected.push(notes.len());
            notes.push(Note { start: at, length: n.start + n.length - at, id: 0, ..n });
        }
        store(self, r, "Split notes", notes, selected);
        true
    }

    /// "Join notes": the chosen notes of each pitch and channel become one, from the
    /// first one's start to the last one's end. False when none of them share a pitch.
    pub fn join_notes(&mut self) -> bool {
        let Some((r, item)) = target(self) else { return false };
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let mut which = chosen(self, notes.len());
        which.sort_by(|&a, &b| (notes[a].pitch, notes[a].channel).cmp(&(notes[b].pitch, notes[b].channel)).then(notes[a].start.total_cmp(&notes[b].start)));
        let mut gone = vec![false; notes.len()];
        let mut into: Option<usize> = None;
        for i in which {
            match into.filter(|&k| (notes[k].pitch, notes[k].channel) == (notes[i].pitch, notes[i].channel)) {
                Some(k) => {
                    notes[k].length = notes[k].length.max(notes[i].start + notes[i].length - notes[k].start);
                    gone[i] = true;
                }
                None => into = Some(i),
            }
        }
        if !gone.contains(&true) {
            return false;
        }
        let was = marks(&self.piano.selected, notes.len());
        let kept: Vec<(Note, bool)> = notes.into_iter().zip(gone).zip(was).filter(|((_, gone), _)| !gone).map(|((n, _), on)| (n, on)).collect();
        let selected = kept.iter().enumerate().filter(|(_, (_, on))| *on).map(|(i, _)| i).collect();
        store(self, r, "Join notes", kept.into_iter().map(|(n, _)| n).collect(), selected);
        true
    }

    /// "Insert note at edit cursor": one grid step or the last length long, at the
    /// pitch cursor, and the cursor moves to its end.
    pub fn insert_note(&mut self) {
        let Some((r, item)) = target(self) else { return };
        let f = frame(self, item, self.lives.piano_size.get());
        let start = self.cursor_beat(&f).max(0.0);
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let pitch = self.piano.pitch_cursor;
        let length = self.piano.length.unwrap_or_else(|| step(self));
        let end = self.project.tempo.secs_at(self.project.tempo.qn_at(self.cursor) + length);
        notes.push(Note { start, length, pitch, velocity: self.piano.velocity, release_velocity: 0, id: 0, muted: false, channel: self.piano.channel });
        let new = notes.len() - 1;
        store(self, r, "Add note", notes, vec![new]);
        self.seek(end);
    }

    /// Whether the MIDI editor, docked or inside its item, is where keys go.
    pub fn midi_focused(&self) -> bool {
        self.midi_focus && target(self).is_some_and(|(_, i)| self.panel_shown(Dock::Midi) || self.piano.inline == Some(i.id))
    }

    pub fn move_pitch_cursor(&mut self, by: i32) {
        self.piano.pitch_cursor = (self.piano.pitch_cursor as i32 + by).clamp(0, 127) as u8;
    }

    pub fn copy_notes(&mut self) {
        let Some((_, item)) = target(self) else { return };
        let notes = item.notes().unwrap_or(&[]);
        let mut picked: Vec<Note> = self.piano.selected.iter().filter_map(|&i| notes.get(i).copied()).collect();
        let Some(first) = picked.iter().map(|n| n.start).reduce(f64::min) else { return };
        let at = self.project.tempo.qn_at(item.position - item.offset) + first;
        picked.iter_mut().for_each(|n| n.start -= first);
        (self.note_clipboard, self.note_clip_at) = (picked, at);
        self.clipboard.publish(crate::clipboard::NOTES, (&self.note_clipboard, at), &mut self.notice);
    }

    pub fn cut_notes(&mut self) {
        if !self.piano.selected.is_empty() {
            self.copy_notes();
            self.delete_notes();
        }
    }

    /// Paste at the edit cursor, pick what was pasted and move the cursor after it.
    pub fn paste_notes(&mut self) {
        self.paste_notes_how(false);
    }

    /// "Paste preserving position in measure": into the edit cursor's bar, each note
    /// where it was in its own bar.
    pub fn paste_notes_in_place(&mut self) {
        self.paste_notes_how(true);
    }

    fn paste_notes_how(&mut self, in_place: bool) {
        match self.clipboard.read(crate::clipboard::NOTES) {
            Ok(Some(data)) => (self.note_clipboard, self.note_clip_at) = data,
            Ok(None) => {}
            Err(e) => { self.notice = Some(format!("Couldn't paste notes: {e}")); return }
        }
        let Some((r, item)) = target(self) else { return };
        let span = self.note_clipboard.iter().map(|n| n.start + n.length).fold(0.0, f64::max);
        if self.note_clipboard.is_empty() {
            return;
        }
        let f = frame(self, item, self.lives.piano_size.get());
        let at = if in_place {
            let t = &self.project.tempo;
            let into = |qn: f64| qn - t.qn_at_bar(t.bar_at_qn(qn).floor());
            let bar = t.qn_at_bar(t.bar_at_qn(t.qn_at(self.cursor)).floor());
            (bar + into(self.note_clip_at) - f.anchor).max(0.0)
        } else {
            self.cursor_beat(&f).max(0.0)
        };
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let from = notes.len();
        notes.extend(self.note_clipboard.iter().map(|n| Note { start: at + n.start, id: 0, ..*n }));
        let end = self.project.tempo.secs_at(f.anchor + at + span);
        let selected = (from..notes.len()).collect();
        store(self, r, "Paste notes", notes, selected);
        self.seek(end);
    }

    /// "Double length of MIDI (repeating contents)": the item twice as long, a looped
    /// one repeating, otherwise its notes copied into the new half.
    pub fn double_midi_length(&mut self) {
        let Some((r, item)) = target(self).map(|(r, i)| (r, i.clone())) else { return };
        let mut next = item.clone();
        let tempo = self.project.tempo.clone();
        let clock = item.note_clock(&tempo);
        let (from, beats) = (clock.qn(item.position), clock.qn(item.end()) - clock.qn(item.position));
        next.trim_end(item.end() + item.length, &tempo);
        if !next.looped
            && let Some((notes, _)) = next.midi_mut()
        {
            let copies: Vec<Note> = notes.iter().filter(|n| n.start >= from && n.start < from + beats).map(|n| Note { start: n.start + beats, id: 0, ..*n }).collect();
            notes.extend(copies);
            daw_midi::sort(notes);
        }
        self.set_item("Double length of MIDI", r, next);
    }

    /// "Activate next visible MIDI item", or the previous one: the next MIDI item in
    /// time, across the tracks.
    pub fn activate_midi_item(&mut self, forward: bool) {
        let mut all: Vec<(f64, usize, ItemRef)> = self.project.tracks.iter().enumerate().flat_map(|(k, t)| t.items.iter().enumerate().filter(|(_, i)| i.notes().is_some()).map(move |(index, i)| (i.position, k, ItemRef { track: t.id, index }))).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let at = self.item.and_then(|r| all.iter().position(|x| x.2 == r));
        let next = match (at, forward) {
            (Some(k), true) => all.get(k + 1),
            (Some(k), false) => k.checked_sub(1).and_then(|k| all.get(k)),
            (None, _) => all.first(),
        };
        if let Some(&(_, _, r)) = next {
            (self.item, self.selected) = (Some(r), Some(r.track));
            self.picked_items.clear();
            self.piano.selected.clear();
            (self.piano.zoom, self.piano.scroll) = (1.0, 0.0);
        }
    }

    pub fn set_midi_mode(&mut self, mode: MidiMode) {
        self.piano.mode = mode;
    }

    fn set_note_velocity(&mut self, i: usize, v: u8, g: Gesture) {
        let Some((r, item)) = target(self) else { return };
        let mut next = item.clone();
        if let Some((notes, _)) = next.midi_mut()
            && let Some(n) = notes.get_mut(i)
        {
            n.velocity = v.clamp(1, 127);
        }
        if let Some(edit) = Edit::set_item(&self.project, r.track, r.index, next) {
            self.gesture("Velocity", edit, g);
        }
    }

    /// Duplicate the selected notes immediately after the originals.
    pub fn duplicate_notes(&mut self) {
        let Some((r, item)) = target(self) else { return };
        let mut notes = item.notes().unwrap_or(&[]).to_vec();
        let which = chosen(self, notes.len());
        let Some(first) = which.iter().map(|&i| notes[i].start).reduce(f64::min) else { return };
        let end = which.iter().map(|&i| notes[i].start + notes[i].length).fold(first, f64::max);
        let from = notes.len();
        for i in which {
            notes.push(Note { start: notes[i].start + end - first, id: 0, ..notes[i] });
        }
        let selected = (from..notes.len()).collect();
        store(self, r, "Duplicate notes", notes, selected);
    }

    pub fn invert_note_selection(&mut self) {
        let count = target(self).and_then(|(_, i)| i.notes()).map_or(0, <[Note]>::len);
        let on = marks(&self.piano.selected, count);
        self.piano.selected = (0..count).filter(|&i| !on[i]).collect();
    }

    /// Take the bends off the selected notes, or every note when none are, as one step.
    pub fn clear_note_pitch(&mut self) {
        let Some((r, item)) = target(self) else { return };
        let mut item = item.clone();
        let which = chosen(self, item.notes().map_or(0, <[Note]>::len));
        let Some((notes, expr)) = item.expression_mut() else { return };
        let before = expr.len();
        for i in which {
            daw_core::expression::set_curve(notes, expr, i, Expr::Pitch, Vec::new());
        }
        if expr.len() != before {
            self.set_item("Clear note pitch", r, item);
        }
    }

    pub fn transpose_notes(&mut self, semitones: i32) {
        let key = self.project.key.filter(|_| self.project.key_snap);
        self.edit_notes("Transpose", |n, w, _| daw_midi::transpose(n, w, semitones, key));
    }

    pub fn nudge_notes(&mut self, steps: f64) {
        self.shift_notes(step(self) * steps);
    }

    fn shift_notes(&mut self, by: f64) {
        self.edit_notes("Nudge", |n, w, _| {
            if w.iter().any(|&i| n[i].start + by < 0.0) {
                return false;
            }
            for &i in w {
                n[i].start += by;
            }
            true
        });
    }

    /// The open item's length in quarter notes.
    fn item_beats(&self) -> Option<(f64, f64)> {
        let (_, item) = target(self)?;
        let clock = item.note_clock(&self.project.tempo);
        let from = clock.qn(item.position);
        Some((from, (clock.qn(item.end()) - from).max(1e-6)))
    }

    /// Zoom the roll along time by `by`, keeping the edit cursor in place when it's in view.
    pub fn zoom_notes(&mut self, by: f64) {
        self.zoom_notes_at(by, None);
    }

    /// [`State::zoom_notes`] keeping the beat `at` of the way across in place, as the arrange
    /// zooms around the pointer.
    pub fn zoom_notes_at(&mut self, by: f64, at: Option<f64>) {
        let Some((from, beats)) = self.item_beats() else { return };
        let was = beats / self.piano.zoom.max(1.0);
        let left = self.piano.scroll.clamp(0.0, beats - was);
        let cursor = self.project.tempo.qn_at(self.cursor) - from;
        let keep = match at {
            Some(k) => left + was * k.clamp(0.0, 1.0),
            None if (left..=left + was).contains(&cursor) => cursor,
            None => left + was / 2.0,
        };
        self.piano.zoom = (self.piano.zoom * by).clamp(1.0, 256.0);
        let now = beats / self.piano.zoom;
        self.piano.scroll = (keep - (keep - left) * now / was).clamp(0.0, beats - now);
    }

    /// Make the rows `by` times taller, keeping the middle row in place.
    pub fn zoom_rows(&mut self, by: f32) {
        let h = self.lives.piano_size.get()[1].max(ROW);
        let before = (h / self.piano.row_h).floor().max(1.0);
        self.piano.row_h = (self.piano.row_h * by).clamp(4.0, 40.0);
        let after = (h / self.piano.row_h).floor().max(1.0);
        let shift = ((before - after) / 2.0).round();
        self.piano.low = (self.piano.low as f32 + shift).clamp(0.0, (128.0 - after).max(0.0)) as u8;
        self.piano.first = (self.piano.first as f32 + shift).max(0.0) as usize;
        self.piano.row_remainder = 0.0;
    }

    /// Shift+wheel adjusts selected note velocities by one step per notch.
    fn wheel_velocity(&mut self, notches: f32) {
        if self.piano.selected.is_empty() {
            return;
        }
        let by = notches.round() as i32;
        self.edit_notes("Velocity", |n, w, _| {
            for &i in w {
                n[i].velocity = (n[i].velocity as i32 + by).clamp(1, 127) as u8;
            }
            by != 0
        });
    }

    pub fn toggle_midi_view(&mut self, what: &str) {
        let v = &mut self.settings.midi_view;
        let on = match what {
            "velocity-handles" => &mut v.velocity_handles,
            "note-names" => &mut v.note_names,
            "velocity-numbers" => &mut v.velocity_numbers,
            "key-names" => &mut v.key_names,
            _ => return,
        };
        *on = !*on;
        self.save_settings();
    }

    /// Slide the zoomed roll by `by` of what it shows.
    pub fn scroll_notes(&mut self, by: f64) {
        let Some((_, beats)) = self.item_beats() else { return };
        let shown = beats / self.piano.zoom.max(1.0);
        self.piano.scroll = (self.piano.scroll + by * shown).clamp(0.0, beats - shown);
    }

    /// Slide the roll so the edit cursor stays in view.
    fn follow_cursor(&mut self) {
        let Some((from, beats)) = self.item_beats() else { return };
        let shown = beats / self.piano.zoom.max(1.0);
        let at = self.project.tempo.qn_at(self.cursor) - from;
        self.piano.scroll = self.piano.scroll.clamp((at - shown).max(0.0), at.max(0.0)).clamp(0.0, beats - shown);
    }

    /// How many beats a pixel of the roll spans.
    fn pixel_beats(&self) -> Option<f64> {
        let (_, item) = target(self)?;
        Some(1.0 / frame(self, item, self.lives.piano_size.get()).per_beat.max(1e-3) as f64)
    }

    pub fn cursor_by_pixel(&mut self, pixels: f64) {
        let Some(beats) = self.pixel_beats() else { return };
        self.cursor_to_qn(self.project.tempo.qn_at(self.cursor) + beats * pixels);
    }

    pub fn nudge_notes_pixel(&mut self, pixels: f64) {
        if let Some(beats) = self.pixel_beats() {
            self.shift_notes(beats * pixels);
        }
    }

    fn cursor_to_qn(&mut self, qn: f64) {
        self.seek(self.project.tempo.secs_at(qn.max(0.0)));
        self.follow_cursor();
    }

    /// Move the edit cursor `steps` grid steps using the MIDI editor arrows.
    pub fn cursor_by_grid(&mut self, steps: f64) {
        self.cursor_to_qn(self.project.tempo.qn_at(self.cursor) + step(self) * steps);
    }

    pub fn select_all_notes(&mut self) {
        let filter = self.piano.filter;
        self.piano.selected = target(self).and_then(|(_, i)| i.notes()).map_or(Vec::new(), |n| n.iter().enumerate().filter(|(_, n)| filter.passes(n)).map(|(i, _)| i).collect());
    }

    pub fn delete_notes(&mut self) {
        let Some((r, item)) = target(self) else { return };
        let notes = item.notes().unwrap_or(&[]);
        let doomed = marks(&self.piano.selected, notes.len());
        let kept = notes.iter().zip(doomed).filter(|(_, gone)| !gone).map(|(n, _)| *n).collect();
        self.piano.selected.clear();
        store(self, r, "Delete notes", kept, Vec::new());
    }
}

fn toggle_pitch(s: &mut State) {
    expression::stop(s);
    s.piano.expression.direct = !s.piano.expression.direct || s.piano.mode != MidiMode::PianoRoll;
    s.piano.mode = MidiMode::PianoRoll;
}

/// Keys the MIDI editor takes while it has focus: they act on notes even when
/// there's nothing for them to do, so the arrange's items are left alone.
pub fn on_key(s: &mut State, e: &KeyEvent, repeat: bool) -> bool {
    let Some(open) = target(s).map(|(_, i)| i.id) else { return false };
    let inline = s.piano.inline == Some(open);
    if !s.midi_focused() {
        return false;
    }
    let m = e.mods;
    let any = !s.piano.selected.is_empty();
    let points = !s.piano.cc_selected.is_empty() && matches!(s.piano.lane, Lane::Cc(_));
    let plain = !m.cmd && !m.ctrl && !m.alt && !m.shift;
    let command = m.cmd && !m.shift && !m.alt;
    let letter = |c: &str| matches!(&e.key, Key::Text(t) if t.eq_ignore_ascii_case(c));
    match &e.key {
        Key::Delete | Key::Backspace if points => s.delete_cc(),
        Key::Escape if points => s.piano.cc_selected.clear(),
        Key::Escape if inline && !any => s.piano.inline = None,
        Key::Delete | Key::Backspace if any => s.delete_notes(),
        Key::Delete | Key::Backspace => {}
        Key::Up if command => s.transpose_notes(1),
        Key::Down if command => s.transpose_notes(-1),
        Key::Up if m.shift && !m.cmd => s.move_pitch_cursor(if m.alt { 12 } else { 1 }),
        Key::Down if m.shift && !m.cmd => s.move_pitch_cursor(if m.alt { -12 } else { -1 }),
        Key::Left if points && command => s.nudge_cc(-step(s)),
        Key::Right if points && command => s.nudge_cc(step(s)),
        Key::Left if command => s.nudge_notes(-1.0),
        Key::Right if command => s.nudge_notes(1.0),
        Key::Left if m.cmd && m.shift => s.nudge_notes_pixel(-1.0),
        Key::Right if m.cmd && m.shift => s.nudge_notes_pixel(1.0),
        Key::Left if plain => s.cursor_by_grid(-1.0),
        Key::Right if plain => s.cursor_by_grid(1.0),
        Key::Left if m.shift && !m.cmd && !m.alt => s.cursor_by_pixel(-1.0),
        Key::Right if m.shift && !m.cmd && !m.alt => s.cursor_by_pixel(1.0),
        Key::Left if m.alt && !m.cmd => s.scroll_notes(-0.25),
        Key::Right if m.alt && !m.cmd => s.scroll_notes(0.25),
        Key::PageUp => s.zoom_rows(1.25),
        Key::PageDown => s.zoom_rows(0.8),
        Key::Up if m.cmd && m.shift && !m.alt => s.zoom_rows(1.25),
        Key::Down if m.cmd && m.shift && !m.alt => s.zoom_rows(0.8),
        _ if m.alt && !m.cmd && !m.shift && letter("9") => s.toggle_midi_view("velocity-handles"),
        _ if m.alt && !m.cmd && !m.shift && letter("0") => s.toggle_midi_view("note-names"),
        Key::Up if plain => s.zoom_notes(1.25),
        Key::Down if plain => s.zoom_notes(0.8),
        Key::Text(t) if (t == "=" || t == "+") && !m.cmd && !m.alt => s.zoom_notes(1.25),
        Key::Text(t) if t == "-" && !m.cmd && !m.alt => s.zoom_notes(0.8),
        Key::Escape if any => s.piano.selected.clear(),
        _ if e.is_command('a') => s.select_all_notes(),
        _ if e.is_command('c') => s.copy_notes(),
        _ if e.is_command('x') => s.cut_notes(),
        _ if e.is_command('v') => s.paste_notes(),
        _ if e.is_command('d') => s.duplicate_notes(),
        _ if e.is_command('i') => s.invert_note_selection(),
        _ if letter("m") && m.alt && !m.cmd => s.mute_notes(),
        _ if letter("p") && plain && !inline && s.piano.mode == MidiMode::PianoRoll => {
            if !repeat {
                toggle_pitch(s);
            }
        }
        _ if letter("q") && plain => s.open_quantize(),
        _ if letter("h") && plain => s.open_humanize(),
        _ if letter("t") && plain => s.open_transpose(),
        _ if letter("f") && plain => s.piano.filter_open = true,
        _ if letter("v") && m.cmd && m.shift && !m.alt => s.paste_notes_in_place(),
        _ if letter("2") && m.cmd && m.alt => s.double_midi_length(),
        _ if letter("n") && m.alt && !m.cmd => s.activate_midi_item(!m.shift),
        _ if letter("1") && m.alt && !m.cmd && !m.shift => s.set_midi_mode(MidiMode::PianoRoll),
        _ if letter("3") && m.alt && !m.cmd && !m.shift => s.set_midi_mode(MidiMode::EventList),
        _ if letter("s") && plain => {
            s.split_notes();
        }
        _ if letter("j") && plain => {
            if any {
                s.join_notes();
            }
        }
        _ if letter("i") && !m.cmd && !m.ctrl && !m.alt => s.insert_note(),
        _ => return false,
    }
    true
}

fn velocity_drag(s: &mut State, d: &mut Drag) {
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [d.w, 1.0]);
    let level = |y: f32| ((1.0 - (y - 4.0) / (d.h - 8.0)).clamp(0.0, 1.0) * 126.0 + 1.0).round() as u8;
    match d.phase {
        Phase::Down => {
            let list = item.notes().unwrap_or(&[]).to_vec();
            let x = d.start_x;
            let shown = f.shifts().flat_map(|(_, k)| list.iter().enumerate().filter(|(_, n)| f.span(n).is_some()).map(move |(i, n)| (i, n.start + k)));
            let Some(index) = shown.filter(|(_, b)| f.x(*b) <= x + 4.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i) else { return };
            let group = if s.piano.selected.contains(&index) { s.piano.selected.clone() } else { vec![index] };
            let mut notes = list.clone();
            for &i in &group {
                notes[i].velocity = level(d.start_y);
            }
            s.piano.lane_at = Some([x, d.start_y]);
            s.piano.drag = Some(NoteDrag { item: r, lead: index, group, mode: NoteMode::Velocity, original: list, notes, sounding: Vec::new(), label: "Velocity", act: crate::mouse::Act::Velocity, click: None });
        }
        Phase::Move => {
            if let Some(drag) = s.piano.drag.as_mut() {
                for &i in &drag.group {
                    drag.notes[i].velocity = level(d.y);
                }
            }
        }
        Phase::Up => finish(s, d.cancelled()),
    }
}

fn cc_value(y: f32, h: f32) -> u8 {
    ((1.0 - (y - 4.0) / (h - 8.0)).clamp(0.0, 1.0) * 127.0).round() as u8
}

/// How high in a CC lane `h` tall a value is drawn.
fn cc_y(v: u8, h: f32) -> f32 {
    h - 4.0 - (h - 8.0) * v as f32 / 127.0
}

/// How near a point a press must be to pick it.
const CC_REACH: f32 = 6.0;

/// The point of controller `number` nearest `x, y` and within reach, by its index among `cc`.
fn cc_hit(f: &Frame, cc: &[Cc], number: u8, [x, y, h]: [f32; 3]) -> Option<usize> {
    let near = cc.iter().enumerate().filter(|(_, c)| c.controller == number).map(|(i, c)| (i, (f.x(c.beat) - x).hypot(cc_y(c.value, h) - y)));
    near.filter(|(_, d)| *d <= CC_REACH).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// The value drawn between point `c` and the next, `next`, at `beat`, along `c`'s shape.
fn cc_line(c: &Cc, next: Option<&Cc>, beat: f64) -> f64 {
    match next.filter(|_| c.shape != daw_core::Shape::Square) {
        Some(n) => {
            let u = ((beat - c.beat) / (n.beat - c.beat).max(1e-9)).clamp(0.0, 1.0);
            c.value as f64 + (n.value as f64 - c.value as f64) * c.shape.ease(c.tension as f64, u)
        }
        None => c.value as f64,
    }
}

/// The segment of controller `number` drawn within reach of `x, y`: the index of the point it
/// starts at and of the next, if one follows.
fn cc_segment(f: &Frame, cc: &[Cc], number: u8, [x, y, h]: [f32; 3]) -> Option<(usize, Option<usize>)> {
    let beat = f.beat_at(x);
    let points: Vec<usize> = cc.iter().enumerate().filter(|(_, c)| c.controller == number).map(|(i, _)| i).collect();
    let k = points.partition_point(|&i| cc[i].beat <= beat).checked_sub(1)?;
    let (a, b) = (points[k], points.get(k + 1).copied());
    let v = cc_line(&cc[a], b.map(|i| &cc[i]), beat);
    let drawn = h - 4.0 - (h - 8.0) * v as f32 / 127.0;
    ((drawn - y).abs() <= CC_REACH).then_some((a, b))
}

/// The value a CC lane's points reset to: the middle for pitch bend and pan, else nothing.
fn cc_default(controller: u8) -> u8 {
    if controller == Cc::PITCH_BEND || controller == 10 { 64 } else { 0 }
}

/// Controllers back in time order, with `picked` following the points they named.
fn sort_cc(cc: Vec<Cc>, picked: &mut [usize]) -> Vec<Cc> {
    let mut order: Vec<usize> = (0..cc.len()).collect();
    order.sort_by(|&a, &b| cc[a].beat.total_cmp(&cc[b].beat).then(cc[a].controller.cmp(&cc[b].controller)));
    let mut place = vec![0; cc.len()];
    for (to, &from) in order.iter().enumerate() {
        place[from] = to;
    }
    for p in picked.iter_mut() {
        *p = place.get(*p).copied().unwrap_or(*p);
    }
    order.into_iter().map(|i| cc[i]).collect()
}

/// A drag in a CC lane uses mouse modifiers for a point (`midi-cc`), the
/// line between two (`midi-cc-segment`) or on empty space (`midi-cc-lane`), a double click on
/// each, and a right drag (`midi-right`) to pick points with a box.
fn cc_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, controller: u8) {
    use crate::mouse::{Act, act_for};
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [d.w, 1.0]);
    let (x, y) = if d.phase == Phase::Down { (d.start_x, d.start_y) } else { (d.x, d.y) };
    if d.phase == Phase::Down {
        let mods = d.press_mods();
        let cc = item.cc().to_vec();
        s.piano.cc_drag = None;
        if tx.button() == rune_ui::PointerButton::Secondary {
            s.piano.right = Some(RightPress { act: act_for(&s.settings, "midi-right", mods), at: [x, y], lane: Some(controller), roll: Roll::Dock });
            return;
        }
        let point = cc_hit(&f, &cc, controller, [x, y, d.h]);
        let segment = if point.is_none() { cc_segment(&f, &cc, controller, [x, y, d.h]) } else { None };
        let place = match (point, segment) {
            (Some(_), _) => "midi-cc",
            (None, Some(_)) => "midi-cc-segment",
            _ => "midi-cc-lane",
        };
        if crate::kit::double(d.clicks) {
            let act = act_for(&s.settings, &format!("{place}-double"), mods);
            return cc_double(s, r, &f, cc, controller, act, (point, segment), [x, y, d.h]);
        }
        let act = act_for(&s.settings, place, mods);
        return cc_start(s, r, &f, cc, controller, act, (point, segment), [x, y, d.h]);
    }
    if s.piano.right.is_some() || s.piano.touching.is_some() {
        return right_drag(s, d, Roll::Dock);
    }
    if s.piano.cc_marquee.is_some() {
        if d.phase == Phase::Move {
            if let Some((m, _)) = s.piano.cc_marquee.as_mut() {
                (m[2], m[3]) = (x, y);
            }
            return;
        }
        let cc = item.cc().to_vec();
        return cc_marquee_up(s, &f, &cc, controller, d.h, d.cancelled());
    }
    if d.phase == Phase::Up {
        let same = s.piano.cc_drag.as_ref().is_none_or(|g| g.cc.as_slice() == item.cc());
        let Some(mut drag) = s.piano.cc_drag.take() else { return };
        if d.cancelled() || same {
            return;
        }
        if let CcMode::Move { original, act: Act::Copy | Act::CopyFree, .. } = &drag.mode {
            s.piano.cc_selected = (original.len()..drag.cc.len()).collect();
        }
        let label = match &drag.mode {
            CcMode::Paint { .. } => "Draw controller",
            CcMode::Move { act: Act::Copy | Act::CopyFree, .. } => "Copy CC points",
            CcMode::Move { .. } => "Move CC points",
            CcMode::Erase => "Delete CC points",
            CcMode::Ramp { .. } => "Linear ramp CC points",
            CcMode::Edit { .. } => "Edit CC points",
            CcMode::Segment { .. } => "Move CC segment",
            CcMode::Curve { .. } => "CC segment curvature",
        };
        let cc = sort_cc(std::mem::take(&mut drag.cc), &mut s.piano.cc_selected);
        return s.set_cc(drag.item, label, cc);
    }
    let Some(mut drag) = s.piano.cc_drag.take() else { return };
    cc_move(s, &f, controller, &mut drag, [x, y, d.h], d.dx, d.dy);
    s.piano.cc_drag = Some(drag);
}

/// A press in a CC lane starting what `act` does there.
#[allow(clippy::too_many_arguments)]
fn cc_start(s: &mut State, r: ItemRef, f: &Frame, mut cc: Vec<Cc>, controller: u8, act: crate::mouse::Act, (point, segment): (Option<usize>, Option<(usize, Option<usize>)>), [x, y, h]: [f32; 3]) {
    use crate::mouse::Act;
    let beat = f.beat_at(x).clamp(f.origin.max(0.0), f.origin + f.beats);
    let value = cc_value(y, h);
    let mode = match act {
        Act::Move | Act::MoveFree | Act::OneAxis | Act::Copy | Act::CopyFree | Act::PickToggle | Act::PickRange if point.is_some() => {
            let i = point.unwrap_or(0);
            let plain = rune_ui::Mods::default();
            let m = match act {
                Act::PickToggle => rune_ui::Mods { cmd: true, ctrl: true, ..plain },
                Act::PickRange => rune_ui::Mods { shift: true, ..plain },
                _ => plain,
            };
            let between = |a: usize, b: usize| {
                let (Some(p), Some(q)) = (cc.get(a), cc.get(b)) else { return Vec::new() };
                let (t0, t1) = (p.beat.min(q.beat), p.beat.max(q.beat));
                cc.iter().enumerate().filter(|(_, c)| c.controller == controller && c.beat >= t0 - 1e-9 && c.beat <= t1 + 1e-9).map(|(k, _)| k).collect()
            };
            let toggles = matches!(act, Act::PickToggle | Act::PickRange);
            if (toggles || !s.piano.cc_selected.contains(&i)) && !crate::kit::pick(&mut s.piano.cc_selected, i, m, between) {
                return;
            }
            let act = if toggles { Act::Move } else { act };
            CcMode::Move { original: cc.clone(), lead: i, act }
        }
        Act::InsertCc | Act::InsertCcFree => {
            let at = if act.free() { beat } else { snap(s, f, beat).clamp(f.origin.max(0.0), f.origin + f.beats) };
            cc.retain(|c| c.controller != controller || (c.beat - at).abs() > 1e-9);
            cc.push(Cc { shape: s.piano.cc_shape.0, tension: s.piano.cc_shape.1, ..Cc::new(at, controller, value) });
            s.piano.cc_selected.clear();
            let mut picked = vec![cc.len() - 1];
            cc = sort_cc(cc, &mut picked);
            s.piano.cc_selected = picked.clone();
            let mv = if act.free() { Act::MoveFree } else { Act::Move };
            CcMode::Move { original: cc.clone(), lead: picked[0], act: mv }
        }
        Act::DrawSelected if !s.piano.cc_selected.is_empty() => CcMode::Edit { picked: true },
        Act::DrawSelected | Act::DrawAlone | Act::DrawAloneFree => {
            s.piano.cc_selected.clear();
            CcMode::Paint { free: act == Act::DrawAloneFree }
        }
        Act::Delete => {
            if let Some(i) = point {
                cc.remove(i);
            }
            s.piano.cc_selected.clear();
            CcMode::Erase
        }
        Act::Ramp | Act::RampAlone => CcMode::Ramp { original: cc.clone(), from: (snap(s, f, beat), value), picked: act == Act::Ramp && !s.piano.cc_selected.is_empty() },
        Act::EditCc | Act::EditCcAlone => CcMode::Edit { picked: act == Act::EditCc && !s.piano.cc_selected.is_empty() },
        Act::Marquee | Act::MarqueeAdd | Act::MarqueeToggle => {
            s.piano.cc_marquee = Some(([x, y, x, y], marquee_pick(act)));
            return;
        }
        Act::Deselect => {
            s.piano.cc_selected.clear();
            return;
        }
        Act::MoveSegment | Act::MoveSegmentAlone if segment.is_some() => {
            let (a, b) = segment.unwrap_or((0, None));
            let mut points: Vec<usize> = std::iter::once(a).chain(b).collect();
            if act == Act::MoveSegment
                && let Some((t0, t1)) = s.selection
            {
                let clock = s.item(r).map(|i| i.note_clock(&s.project.tempo));
                let inside = |c: &Cc| clock.as_ref().is_some_and(|k| (t0..=t1).contains(&k.secs(c.beat)));
                if points.iter().all(|&i| inside(&cc[i])) {
                    points = cc.iter().enumerate().filter(|(_, c)| c.controller == controller && inside(c)).map(|(i, _)| i).collect();
                }
            }
            CcMode::Segment { original: cc.clone(), points }
        }
        Act::Curve if segment.is_some_and(|(_, b)| b.is_some()) => CcMode::Curve { original: cc.clone(), index: segment.map_or(0, |(a, _)| a) },
        _ => return,
    };
    let mut drag = CcDrag { item: r, cc, last: None, mode };
    cc_move(s, f, controller, &mut drag, [x, y, h], 0.0, 0.0);
    s.piano.cc_drag = Some(drag);
}

/// How a box picks, by the action that dragged it out.
fn marquee_pick(act: crate::mouse::Act) -> Pick {
    use crate::mouse::Act;
    match act {
        Act::MarqueeAdd => Pick::Add,
        Act::MarqueeToggle => Pick::Toggle,
        _ => Pick::Replace,
    }
}

/// `picked` with `boxed` picked as `how` says.
fn pick_boxed(picked: &mut Vec<usize>, boxed: impl IntoIterator<Item = usize>, how: Pick) {
    if how == Pick::Replace {
        picked.clear();
    }
    for i in boxed {
        match picked.iter().position(|&p| p == i) {
            Some(k) if how == Pick::Toggle => {
                picked.remove(k);
            }
            Some(_) => {}
            None => picked.push(i),
        }
    }
}

fn cc_marquee_up(s: &mut State, f: &Frame, cc: &[Cc], controller: u8, h: f32, canceled: bool) {
    let Some(([x0, y0, x1, y1], how)) = s.piano.cc_marquee.take() else { return };
    if canceled {
        return;
    }
    let (xs, ys) = (x0.min(x1)..=x0.max(x1), y0.min(y1)..=y0.max(y1));
    let boxed = cc.iter().enumerate().filter(|(_, c)| c.controller == controller && xs.contains(&f.x(c.beat)) && ys.contains(&cc_y(c.value, h))).map(|(i, _)| i);
    pick_boxed(&mut s.piano.cc_selected, boxed, how);
}

/// A drag in a CC lane going on to `x, y`, the pointer having moved `dx, dy` since the press.
#[allow(clippy::too_many_arguments)]
fn cc_move(s: &State, f: &Frame, controller: u8, drag: &mut CcDrag, [x, y, h]: [f32; 3], dx: f32, dy: f32) {
    use crate::mouse::Act;
    let step = step(s);
    let shape = s.piano.cc_shape;
    let (lo_beat, hi_beat) = (f.origin.max(0.0), f.origin + f.beats);
    let value = cc_value(y, h);
    let raw = f.beat_at(x).clamp(lo_beat, hi_beat);
    let picked = s.piano.cc_selected.clone();
    match &mut drag.mode {
        CcMode::Paint { free } => {
            let (beat, gap) = if *free { (raw, step / 4.0) } else { (snap_down(s, f, raw).clamp(lo_beat, hi_beat), step) };
            let (from, from_value) = drag.last.unwrap_or((beat, value));
            let count = ((beat - from).abs() / gap).round() as i64;
            for k in 0..=count {
                let t = if count == 0 { 1.0 } else { k as f64 / count as f64 };
                let b = from + (beat - from) * t;
                let v = (from_value as f64 + (value as f64 - from_value as f64) * t).round() as u8;
                drag.cc.retain(|c| c.controller != controller || (c.beat - b).abs() > gap * 0.5 - 1e-9);
                drag.cc.push(Cc { shape: shape.0, tension: shape.1, ..Cc::new(b, controller, v) });
            }
            drag.last = Some((beat, value));
        }
        CcMode::Move { original, lead, act } => {
            let (mut dx, mut dy) = (dx, dy);
            if *act == Act::OneAxis {
                if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 }
            }
            let Some(l) = original.get(*lead) else { return };
            let chosen = || picked.iter().filter_map(|&i| original.get(i));
            let (earliest, latest) = chosen().fold((f64::MAX, f64::MIN), |(a, b), c| (a.min(c.beat), b.max(c.beat)));
            let (lo, hi) = chosen().fold((127i32, 0i32), |(a, b), c| (a.min(c.value as i32), b.max(c.value as i32)));
            let to = l.beat + (dx / f.per_beat) as f64;
            let to = if act.free() || *act == Act::CopyFree { to } else { snap(s, f, to) };
            let by = (to - l.beat).clamp(lo_beat - earliest, hi_beat - latest);
            let up = (((-dy / (h - 8.0)) * 127.0).round() as i32).clamp(-lo, 127 - hi);
            drag.cc.clone_from(original);
            let copies = matches!(act, Act::Copy | Act::CopyFree);
            for &i in &picked {
                let Some(o) = original.get(i).copied() else { continue };
                let moved = Cc { beat: o.beat + by, value: (o.value as i32 + up) as u8, ..o };
                if copies {
                    if by != 0.0 || up != 0 {
                        drag.cc.push(moved);
                    }
                } else if let Some(c) = drag.cc.get_mut(i) {
                    *c = moved;
                }
            }
        }
        CcMode::Erase => {
            let from = drag.last.map_or(x, |(b, _)| f.x(b));
            let (a, b) = (from.min(x) - 3.0, from.max(x) + 3.0);
            drag.cc.retain(|c| c.controller != controller || !(a..=b).contains(&f.x(c.beat)));
            drag.last = Some((raw, value));
        }
        CcMode::Ramp { original, from, picked: only_picked } => {
            let (b0, v0) = *from;
            let b1 = snap(s, f, raw).clamp(lo_beat, hi_beat);
            let (a, b) = (b0.min(b1), b0.max(b1));
            let at = |beat: f64| {
                let t = if (b1 - b0).abs() < 1e-9 { 1.0 } else { (beat - b0) / (b1 - b0) };
                (v0 as f64 + (value as f64 - v0 as f64) * t).round().clamp(0.0, 127.0) as u8
            };
            drag.cc.clone_from(original);
            if *only_picked {
                for &i in &picked {
                    if let Some(c) = drag.cc.get_mut(i).filter(|c| c.beat >= a - 1e-9 && c.beat <= b + 1e-9) {
                        c.value = at(c.beat);
                    }
                }
            } else {
                drag.cc.retain(|c| c.controller != controller || c.beat < a - 1e-9 || c.beat > b + 1e-9);
                let n = ((b - a) / step).round().max(0.0) as i64;
                for k in 0..=n {
                    let beat = if n == 0 { b1 } else { a + (b - a) * k as f64 / n as f64 };
                    drag.cc.push(Cc { shape: daw_core::Shape::Linear, ..Cc::new(beat, controller, at(beat)) });
                }
            }
        }
        CcMode::Edit { picked: only_picked } => {
            let (from, from_value) = drag.last.unwrap_or((raw, value));
            let (a, b) = (from.min(raw), from.max(raw));
            let reach = (CC_REACH / f.per_beat) as f64;
            for (i, c) in drag.cc.iter_mut().enumerate() {
                if c.controller != controller || c.beat < a - reach || c.beat > b + reach || (*only_picked && !picked.contains(&i)) {
                    continue;
                }
                let t = if (raw - from).abs() < 1e-9 { 1.0 } else { ((c.beat - from) / (raw - from)).clamp(0.0, 1.0) };
                c.value = (from_value as f64 + (value as f64 - from_value as f64) * t).round().clamp(0.0, 127.0) as u8;
            }
            drag.last = Some((raw, value));
        }
        CcMode::Segment { original, points } => {
            let (lo, hi) = points.iter().filter_map(|&i| original.get(i)).fold((127i32, 0i32), |(a, b), c| (a.min(c.value as i32), b.max(c.value as i32)));
            let up = (((-dy / (h - 8.0)) * 127.0).round() as i32).clamp(-lo, 127 - hi);
            drag.cc.clone_from(original);
            for &i in points.iter() {
                if let Some(c) = drag.cc.get_mut(i) {
                    c.value = (original[i].value as i32 + up) as u8;
                }
            }
        }
        CcMode::Curve { original, index } => {
            drag.cc.clone_from(original);
            if dy == 0.0 {
                return;
            }
            let next = original.iter().enumerate().skip(*index + 1).find(|(_, c)| c.controller == controller).map(|(_, c)| *c);
            if let (Some(c), Some(n)) = (drag.cc.get_mut(*index), next) {
                let sign = if n.value >= c.value { 1.0 } else { -1.0 };
                let tension = if c.shape == daw_core::Shape::Bezier { c.tension } else { 0.0 };
                c.shape = daw_core::Shape::Bezier;
                c.tension = (tension + sign * dy / 60.0).clamp(-1.0, 1.0);
            }
        }
    }
}

/// A double click in a CC lane: on a point it goes back to its default or asks for
/// its value, on a segment its curvature resets, on empty space a point goes in.
#[allow(clippy::too_many_arguments)]
fn cc_double(s: &mut State, r: ItemRef, f: &Frame, mut cc: Vec<Cc>, controller: u8, act: crate::mouse::Act, (point, segment): (Option<usize>, Option<(usize, Option<usize>)>), [x, y, h]: [f32; 3]) {
    use crate::mouse::Act;
    match act {
        Act::Reset => {
            let Some(i) = point else { return };
            cc[i].value = cc_default(controller);
            s.set_cc(r, "Reset CC point", cc);
        }
        Act::Properties => {
            let Some(i) = point else { return };
            s.piano.cc_selected = vec![i];
            s.ask_cc_properties();
        }
        Act::ResetCurve => {
            let Some((i, _)) = segment else { return };
            cc[i].tension = 0.0;
            if cc[i].shape == daw_core::Shape::Bezier {
                cc[i].shape = daw_core::Shape::Linear;
            }
            s.set_cc(r, "Reset CC segment curvature", cc);
        }
        Act::InsertCc | Act::InsertCcFree => {
            let beat = f.beat_at(x).clamp(f.origin.max(0.0), f.origin + f.beats);
            let at = if act.free() { beat } else { snap(s, f, beat) };
            cc.retain(|c| c.controller != controller || (c.beat - at).abs() > 1e-9);
            cc.push(Cc { shape: s.piano.cc_shape.0, tension: s.piano.cc_shape.1, ..Cc::new(at, controller, cc_value(y, h)) });
            let mut picked = vec![cc.len() - 1];
            let cc = sort_cc(cc, &mut picked);
            s.piano.cc_selected = picked;
            s.set_cc(r, "Insert CC point", cc);
        }
        _ => {}
    }
}

impl State {
    /// Replace an item's controllers.
    fn set_cc(&mut self, r: ItemRef, label: &str, list: Vec<Cc>) {
        let Some(mut item) = self.item(r).cloned() else { return };
        if let Some((_, cc)) = item.midi_mut() {
            *cc = list;
        }
        self.set_item(label, r, item);
    }

    /// Set the value of an item's controller point, as its properties do.
    pub fn set_cc_value(&mut self, r: ItemRef, index: usize, value: u8) {
        let Some(mut cc) = self.item(r).map(|i| i.cc().to_vec()) else { return };
        let Some(c) = cc.get_mut(index) else { return };
        c.value = value.min(127);
        self.set_cc(r, "CC point value", cc);
    }

    /// Edit the value of the selected CC point.
    pub fn ask_cc_properties(&mut self) {
        let (Some((r, item)), &[index]) = (target(self), self.piano.cc_selected.as_slice()) else { return };
        let Some(value) = item.cc().get(index).map(|c| c.value) else { return };
        self.ask("CC point value, 0 to 127", &value.to_string(), super::midi_extras::AskFor::CcValue { item: r, index }, None);
    }

    /// Pick every point in the CC lane shown.
    pub fn select_all_cc(&mut self) {
        let (Some((_, item)), Lane::Cc(n)) = (target(self), self.piano.lane) else { return };
        self.piano.cc_selected = item.cc().iter().enumerate().filter(|(_, c)| c.controller == n).map(|(i, _)| i).collect();
    }

    /// Delete the picked CC points.
    pub fn delete_cc(&mut self) {
        let Some((r, item)) = target(self) else { return };
        if self.piano.cc_selected.is_empty() {
            return;
        }
        let gone = marks(&self.piano.cc_selected, item.cc().len());
        let kept = item.cc().iter().zip(gone).filter(|(_, g)| !g).map(|(c, _)| *c).collect();
        self.piano.cc_selected.clear();
        self.set_cc(r, "Delete CC points", kept);
    }

    /// Nudge selected CC points by `by` beats, keeping them selected. None
    /// move when one would go before the item's source starts.
    pub fn nudge_cc(&mut self, by: f64) {
        let Some((r, item)) = target(self) else { return };
        if self.piano.cc_selected.is_empty() || by == 0.0 {
            return;
        }
        let mut cc = item.cc().to_vec();
        if self.piano.cc_selected.iter().any(|&i| cc.get(i).is_some_and(|c| c.beat + by < 0.0)) {
            return;
        }
        for &i in &self.piano.cc_selected {
            if let Some(c) = cc.get_mut(i) {
                c.beat += by;
            }
        }
        let mut picked = std::mem::take(&mut self.piano.cc_selected);
        let cc = sort_cc(cc, &mut picked);
        self.piano.cc_selected = picked;
        self.set_cc(r, "Nudge CC events", cc);
    }

    /// Raise or lower the selected CC values by `by`.
    pub fn nudge_cc_values(&mut self, by: i16) {
        let Some((r, item)) = target(self) else { return };
        if self.piano.cc_selected.is_empty() {
            return;
        }
        let mut cc = item.cc().to_vec();
        for &i in &self.piano.cc_selected {
            if let Some(c) = cc.get_mut(i) {
                c.value = (c.value as i16 + by).clamp(0, 127) as u8;
            }
        }
        self.set_cc(r, "CC event values", cc);
    }

    /// How many beats a pixel of the MIDI editor spans at its zoom.
    pub fn piano_pixel(&self) -> f64 {
        let Some((_, item)) = target(self) else { return 0.0 };
        let f = frame(self, item, self.lives.piano_size.get());
        (f.beat_at(1.0) - f.beat_at(0.0)).abs()
    }

    /// Ask for a controller name for the visible CC lane across all track channels.
    pub fn ask_cc_lane_name(&mut self, tx: Option<&mut Tx>) {
        let (Some(track), Lane::Cc(number)) = (self.note_names_track(), self.piano.lane) else { return };
        if number >= 128 {
            return;
        }
        let current = self.project.track(track).and_then(|t| daw_core::note_names::cc_name_of(&t.note_names, self.piano.channel, number)).unwrap_or("").to_string();
        self.ask(&format!("Name CC {number} (empty for its usual name)"), &current, super::midi_extras::AskFor::CcName { track, number }, tx);
    }

    /// Show this lane under the piano roll.
    pub fn set_piano_lane(&mut self, lane: Lane) {
        if self.piano.lane != lane {
            self.piano.lane = lane;
            self.piano.cc_selected.clear();
        }
    }

    /// The shape new controller points take, given to the picked points, or those in the time
    /// selection, or all of them in the lane shown.
    pub fn set_piano_cc_shape(&mut self, shape: daw_core::Shape) {
        let tension = if shape == daw_core::Shape::Bezier { 0.5 } else { 0.0 };
        self.piano.cc_shape = (shape, tension);
        if let (Some((r, _)), Lane::Cc(n)) = (target(self), self.piano.lane) {
            self.set_cc_shape(r, n, shape, tension);
        }
    }
}

/// A right drag in the MIDI editor going on, once it's moved far enough from its press to be one.
fn right_drag(s: &mut State, d: &mut Drag, roll: Roll) {
    use crate::mouse::Act;
    let Some((r, item)) = target(s) else { return };
    let (x, y) = (d.x, d.y);
    let pending = s.piano.right;
    let roll = pending.map_or(roll, |p| p.roll);
    let f = frame_in(s, item, [d.w, d.h], roll);
    let lane = frame(s, item, [d.w, 1.0]);
    let touches = s.piano.touching.is_some() || pending.is_some_and(|p| p.lane.is_none() && matches!(p.act, Act::Touch | Act::TouchToggle));
    let notes = if touches { item.notes().unwrap_or(&[]).to_vec() } else { Vec::new() };
    let cc = if pending.is_some_and(|p| p.lane.is_some() && p.act == Act::Erase) { item.cc().to_vec() } else { Vec::new() };
    let Some(p) = pending else {
        if d.phase == Phase::Up {
            s.piano.touching = None;
        } else {
            touch_at(s, &notes, &f, x, y);
        }
        return;
    };
    if d.phase == Phase::Up || d.cancelled() {
        s.piano.right = None;
        return;
    }
    if (x - p.at[0]).hypot(y - p.at[1]) < 4.0 {
        return;
    }
    s.piano.right = None;
    let [x0, y0] = p.at;
    let marquee = matches!(p.act, Act::Marquee | Act::MarqueeAdd | Act::MarqueeToggle | Act::MarqueeTime | Act::MarqueeTimeFree);
    match (p.lane, p.act) {
        (Some(_), _) if marquee => s.piano.cc_marquee = Some(([x0, y0, x, y], marquee_pick(p.act))),
        (Some(n), Act::Erase) => {
            s.piano.cc_selected.clear();
            let mut drag = CcDrag { item: r, cc, last: Some((lane.beat_at(x0), 0)), mode: CcMode::Erase };
            cc_move(s, &lane, n, &mut drag, [x, y, d.h], 0.0, 0.0);
            s.piano.cc_drag = Some(drag);
        }
        (None, _) if marquee => {
            s.piano.marquee = Some([x0, y0, x, y]);
            s.piano.marquee_roll = p.roll;
            s.piano.marquee_pick = marquee_pick(p.act);
            s.piano.marquee_time = matches!(p.act, Act::MarqueeTime | Act::MarqueeTimeFree).then_some(p.act.free());
        }
        (None, Act::Erase) => {
            s.piano.erasing = true;
            erase_at(s, &f, r, x0, y0, "Erase notes", Gesture::Begin);
            erase_at(s, &f, r, x, y, "Erase notes", Gesture::Update);
        }
        (None, Act::Touch | Act::TouchToggle) => {
            s.piano.touching = Some((p.act == Act::TouchToggle, Vec::new()));
            touch_at(s, &notes, &f, x0, y0);
            touch_at(s, &notes, &f, x, y);
        }
        _ => {}
    }
}

/// Pick the note under `x, y` the first time a touching drag passes it, or turn its pick over.
fn touch_at(s: &mut State, notes: &[Note], f: &Frame, x: f32, y: f32) {
    let Some((index, _)) = target(s).and_then(|(_, item)| hit(f, item, notes, x, y)) else { return };
    let Some((toggle, seen)) = s.piano.touching.as_mut() else { return };
    if seen.contains(&index) {
        return;
    }
    seen.push(index);
    let toggle = *toggle;
    pick_boxed(&mut s.piano.selected, [index], if toggle { Pick::Toggle } else { Pick::Add });
}

/// The values an expression lane shows top to bottom. For pitch, the chosen bend range, or
/// the next one up that fits the item's curves.
fn shown_range(kind: Expr) -> (f32, f32) {
    kind.range()
}

fn expr_y((lo, hi): (f32, f32), v: f32) -> f32 {
    LANE_H - 4.0 - (LANE_H - 8.0) * ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn expr_value((lo, hi): (f32, f32), y: f32, h: f32) -> f32 {
    lo + (hi - lo) * (1.0 - (y - 4.0) / (h - 8.0)).clamp(0.0, 1.0)
}

/// The note sounding at `x`: a selected one first, then the latest to start.
fn note_at(s: &State, notes: &[Note], f: &Frame, x: f32) -> Option<usize> {
    let b = f.fold(f.beat_at(x));
    let under = |i: &usize| notes[*i].start <= b && b < notes[*i].start + notes[*i].length;
    s.piano.selected.iter().copied().filter(|&i| i < notes.len()).find(under).or_else(|| (0..notes.len()).filter(under).max_by(|a, b| notes[*a].start.total_cmp(&notes[*b].start)))
}

fn curve<'a>(item: &'a Item, n: &Note, kind: Expr) -> Option<&'a NoteExpression> {
    item.expression().iter().find(|e| n.id != 0 && e.note == n.id && e.kind == kind)
}

/// Draw a note's expression along the drag, a point every quarter grid step, filling the
/// steps a fast drag skips over.
fn expr_paint(s: &mut State, f: &Frame, n: Note, x: f32, value: f32) {
    let fine = step(s) / 4.0;
    let at = ((f.fold(f.beat_at(x)) - n.start).clamp(0.0, n.length) / fine).round() * fine;
    let at = at.min(n.length);
    let Some(drag) = s.piano.expr_drag.as_mut() else { return };
    let (from, from_value) = drag.last.unwrap_or((at, value));
    let count = ((at - from).abs() / fine).round() as i64;
    for k in 0..=count {
        let t = if count == 0 { 1.0 } else { k as f64 / count as f64 };
        let b = from + (at - from) * t;
        drag.points.retain(|p| (p.at - b).abs() > fine * 0.5 - 1e-9);
        drag.points.push(ExprPoint { shape: Default::default(), tension: 0., at: b, value: from_value + (value - from_value) * t as f32 });
    }
    drag.points.sort_by(|a, b| a.at.total_cmp(&b.at));
    drag.last = Some((at, value));
}

fn expr_drag(s: &mut State, d: &mut Drag, kind: Expr) {
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [d.w, 1.0]);
    let notes = item.notes().unwrap_or(&[]);
    let range = shown_range(kind);
    match d.phase {
        Phase::Down => {
            let Some(index) = note_at(s, notes, &f, d.start_x) else { return };
            let n = notes[index];
            let points = curve(item, &n, kind).map(|e| e.points.clone()).unwrap_or_default();
            s.piano.expr_drag = Some(ExprDrag { item: r, note: index, points, last: None, inline: false });
            expr_paint(s, &f, n, d.start_x, expr_value(range, d.start_y, d.h));
        }
        Phase::Move => {
            if let Some(n) = s.piano.expr_drag.as_ref().and_then(|e| notes.get(e.note).copied()) {
                expr_paint(s, &f, n, d.x, expr_value(range, d.y, d.h));
            }
        }
        Phase::Up => expr_commit(s, r, kind, d.cancelled()),
    }
}

/// Keep the curve a drag drew on its note, as one undo step.
fn expr_commit(s: &mut State, r: ItemRef, kind: Expr, canceled: bool) {
    let Some(drag) = s.piano.expr_drag.take() else { return };
    if canceled {
        return;
    }
    let Some(mut item) = s.item(r).cloned() else { return };
    if let Some((notes, expr)) = item.expression_mut() {
        daw_core::expression::set_curve(notes, expr, drag.note, kind, drag.points);
    }
    s.set_item(&format!("Draw {}", kind.label().to_lowercase()), r, item);
}

/// The bend in semitones a point `y` in the roll gives note `n`: a row a semitone, measured
/// from the middle of the note's own row, to whole semitones with Shift.
fn bend_at(s: &State, f: &Frame, n: &Note, y: f32, whole: bool) -> f32 {
    let v = (f.note_y(n.pitch) + f.row * 0.5 - y) / f.row;
    expression::pitch_value(s, *n, v.clamp(-127.0, 127.0), whole)
}

/// A bend as people read one: semitones and cents, signed.
pub fn bend_text(v: f32) -> String {
    let cents = (v * 100.0).round() as i32;
    let sign = if cents < 0 { "−" } else { "+" };
    let (st, c) = (cents.abs() / 100, cents.abs() % 100);
    match (st, c) {
        (0, c) => format!("{sign}{c} c"),
        (st, 0) => format!("{sign}{st} st"),
        (st, c) => format!("{sign}{st} st {c} c"),
    }
}

/// The furthest each visible note bends, written beside its curve; while one is being drawn,
/// where the pointer has it.
/// Each note's name or velocity, or both, as the View options draw them on notes wide and
/// tall enough to hold them.
fn note_labels(s: &State, item: &Item, notes: &[Note], selected: &[bool], [w, h]: [f32; 2]) -> Vec<El> {
    let v = s.settings.midi_view;
    if !v.note_names && !v.velocity_numbers {
        return Vec::new();
    }
    let f = frame(s, item, [w, h]);
    if f.row < 9.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (pass, shift) in f.shifts() {
        for (i, n) in notes.iter().enumerate().filter(|(_, n)| f.row_of(n.pitch).is_some()) {
            let Some((a, b)) = f.span(n) else { continue };
            let (x0, x1) = (f.x(a + shift).max(0.0), f.x(b + shift).min(w));
            let label = match (v.note_names, v.velocity_numbers) {
                (true, true) => format!("{} {}", note_name(n.pitch), n.velocity),
                (true, false) => note_name(n.pitch),
                _ => n.velocity.to_string(),
            };
            if x1 - x0 < label.len() as f32 * 5.5 + 6.0 {
                continue;
            }
            let picked = selected.get(i).copied().unwrap_or(false);
            let ink = if picked {
                on_accent(note_body(n, true))
            } else if n.muted || pass != 0 || !f.filter.passes(n) {
                TEXT()
            } else {
                on_accent(note_body(n, false).mix(WELL(), 0.1))
            };
            let offset = curve(item, n, Expr::Pitch).map_or(0., |e| e.value_at(f.beat_at(x0) - shift - n.start));
            out.push(text(label).font(TINY).color(ink).absolute(x0 + 5.0, f.note_y(n.pitch) - f.row*offset + (f.row - 11.0) / 2.0));
            if out.len() >= 256 {
                return out;
            }
        }
    }
    out
}

/// What the lane under the notes reads under the pointer: the nearest event's value, or the
/// value a press there would set.
fn lane_readout(s: &State, item: &Item, notes: &[Note], w: f32) -> Option<El> {
    let f = frame(s, item, [w, LANE_H]);
    let (x, label) = match s.piano.lane {
        Lane::Velocity => {
            let drag = s.piano.drag.as_ref().filter(|d| d.mode == NoteMode::Velocity)?;
            let n = notes.get(drag.lead)?;
            let x = s.piano.lane_at.map_or_else(|| f.x(n.start), |p| p[0]);
            (x, format!("Velocity {}", n.velocity))
        }
        Lane::Cc(number) => {
            let [x, y] = s.piano.lane_at?;
            let from_y = cc_value(y, LANE_H);
            let near = item.cc().iter().filter(|c| c.controller == number).map(|c| (c.value, (f.x(c.beat) - x).abs())).filter(|(_, d)| *d < CC_REACH).min_by(|a, b| a.1.total_cmp(&b.1));
            let v = near.map_or(from_y, |(v, _)| v);
            (x, if number == Cc::PITCH_BEND { format!("Pitch {:+}", v as i32 - 64) } else { format!("CC{number} {v}") })
        }
        _ => return None,
    };
    Some(row().absolute((x + 10.0).min(w - 90.0).max(0.0), 2.0).h(16.0).px(5.0).center_y().radius(4.0).fill(PANEL().alpha(0.9)).child(text(label).font(TINY).color(TEXT())))
}

fn bend_labels(s: &State, r: ItemRef, item: &Item, notes: &[Note], [w, h]: [f32; 2], view: Roll) -> Vec<El> {
    let f = frame_in(s, item, [w, h], view);
    let live = s.piano.expr_drag.as_ref().filter(|d| d.inline && d.item == r);
    let mut out = Vec::new();
    for (i, n) in notes.iter().enumerate().filter(|(_, n)| f.row_of(n.pitch).is_some()) {
        let Some((a, _)) = f.span(n) else { continue };
        let at = match live.filter(|d| d.note == i) {
            Some(d) => d.last,
            None => curve(item, n, Expr::Pitch).and_then(|e| e.points.iter().max_by(|p, q| p.value.abs().total_cmp(&q.value.abs())).map(|p| (p.at, p.value))),
        };
        let Some((t, v)) = at.filter(|(_, v)| v.abs() >= 0.005) else { continue };
        let (x, y) = (f.x(a + t), f.note_y(n.pitch) + f.row * 0.5 - v * f.row);
        if !(-40.0..=w).contains(&x) || !(0.0..=h + 16.0).contains(&y) {
            continue;
        }
        out.push(row().absolute((x + 4.0).min(w - 56.0).max(0.0), (y - 17.0).max(0.0)).h(14.0).px(4.0).center_y().radius(4.0).fill(PANEL().alpha(0.85)).child(text(bend_text(v)).font(TINY).color(TEXT())));
        if out.len() >= 64 {
            break;
        }
    }
    out
}

/// Each note's expression of one kind, drawn over the note's length from its neutral line.
fn expressions(s: &State, item: &Item, notes: &[Note], selected: &[bool], kind: Expr, color: rune_ui::Color, w: f32) -> Shape {
    let f = frame(s, item, [w, 1.0]);
    let mut sh = Shape::new().rect([0.0, 0.0, w, 1.0], fg(0.06));
    let range = shown_range(kind);
    let base = expr_y(range, kind.neutral());
    let drag = s.piano.expr_drag.as_ref().filter(|d| target(s).is_some_and(|(r, _)| d.item == r));
    for (i, n) in notes.iter().enumerate() {
        let (x0, x1) = (f.x(n.start), f.x(n.start + n.length));
        if x1 < 0.0 || x0 > w {
            continue;
        }
        let sel = selected.get(i).copied().unwrap_or(false);
        sh = sh.rect([x0, base, (x1 - x0).max(1.0), 1.0], fg(if sel { 0.35 } else { 0.15 }));
        let line = match drag {
            Some(d) if d.note == i => Cow::Owned(NoteExpression { note: 0, kind, points: d.points.clone() }),
            _ => match curve(item, n, kind) {
                Some(e) => Cow::Borrowed(e),
                None => continue,
            },
        };
        if line.points.is_empty() {
            continue;
        }
        let tone = if sel { color.mix(fg(1.0), 0.45) } else { color };
        let (a, b) = (x0.max(0.0), x1.min(w));
        let mut xs: Vec<f32> = (0..=((b - a) / 2.0) as usize).map(|k| a + k as f32 * 2.0).collect();
        xs.push(b);
        let path: Vec<[f32; 2]> = xs.iter().map(|&x| [x, expr_y(range, line.value_at(f.beat_at(x) - n.start))]).collect();
        sh = super::fx_kit::under(sh, &path, base, tone.alpha(0.18)).stroke(path, 1.5, tone);
        let spaced = line.points.windows(2).all(|w| f.x(w[1].at) - f.x(w[0].at) >= 10.0);
        for p in line.points.iter().filter(|_| spaced) {
            let x = f.x(n.start + p.at);
            if (a..=b).contains(&x) {
                sh = super::curve::point_dot(sh, [x, expr_y(range, p.value)], tone, sel);
            }
        }
    }
    sh.view_box(w, LANE_H)
}

fn keys_drag(s: &mut State, d: &mut Drag) {
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [1.0, d.h]);
    if s.piano.rows == RowView::Custom && !f.all {
        match d.phase {
            Phase::Down => s.piano.row_drag = Some(f.pitch_at(d.start_y)),
            Phase::Move => {}
            Phase::Up => {
                if let Some(pitch) = s.piano.row_drag.take().filter(|_| !d.cancelled()) {
                    let to = f.index_at(d.y);
                    s.move_note_row(r.track, &f.order[..f.count], pitch, to);
                }
            }
        }
    }
    match d.phase {
        Phase::Down | Phase::Move => {
            let pitch = f.pitch_at(d.y);
            if s.piano.key != Some(pitch) {
                let pitches = daw_midi::chord(pitch, s.piano.chord, s.project.key);
                if let Some(old) = s.piano.key {
                    for p in daw_midi::chord(old, s.piano.chord, s.project.key) {
                        sound(s, r, p, 0);
                    }
                }
                sound_all(s, r, &pitches, s.piano.velocity);
                s.piano.key = Some(pitch);
                s.piano.pitch_cursor = pitch;
            }
        }
        Phase::Up => {
            if let Some(key) = s.piano.key.take() {
                for p in daw_midi::chord(key, s.piano.chord, s.project.key) {
                    sound(s, r, p, 0);
                }
            }
        }
    }
}

/// Share timeline navigation with the arranger. Only the plain-wheel zoom
/// layout leaves Shift available for selected-note velocity edits.
fn wheel(s: &mut State, e: WheelEvent, at: Option<f64>, tx: &mut Tx) -> bool {
    use crate::app::Wheel;
    let trackpad = e.precise || (cfg!(windows) && !e.notch && !e.touch);
    if !s.settings.wheel_scrolls_tracks && e.mods.shift && !e.mods.ctrl && !e.mods.cmd && !e.mods.alt && !trackpad && !s.piano.selected.is_empty() {
        s.wheel_velocity(e.ticks.unwrap_or(e.unrouted_dy.unwrap_or(e.dy) / 40.0));
    } else {
        match Wheel::timeline(&e, trackpad, false, s.settings.wheel_scrolls_tracks) {
            Wheel::List => {
                scroll_rows(s, e.dy);
            }
            w => piano_wheel(s, w, at),
        }
    }
    tx.instant();
    true
}

fn piano_wheel(s: &mut State, w: crate::app::Wheel, at: Option<f64>) {
    use crate::app::Wheel;
    let width = s.lives.piano_size.get()[0].max(1.0) as f64;
    match w {
        Wheel::ZoomAcross(f) => s.zoom_notes_at(1.0 / f.max(1e-3) as f64, at),
        Wheel::Across(points) => s.scroll_notes(points as f64 / width),
        Wheel::Down(points) => {
            scroll_rows(s, -points);
        }
        Wheel::Taller(f) => s.zoom_rows(f),
        Wheel::List => {}
    }
}

/// A pinch zooms along time, as over the arrange. Ctrl and a wheel, which some systems send
/// as a pinch, does what it does over the arrange.
fn magnify(s: &mut State, e: rune_ui::MagnifyEvent, at: Option<f64>, tx: &mut Tx) -> bool {
    let mods = tx.mods();
    let held = mods.ctrl || mods.cmd;
    match crate::app::Wheel::of_ctrl_magnify(e.delta, mods).filter(|_| e.wheel && held) {
        Some(w) => piano_wheel(s, w, at),
        None => s.zoom_notes_at((1.0 + e.delta).max(0.1) as f64, at),
    }
    tx.instant();
    true
}

fn set_top(s: &mut State, all: bool, max: usize, first: usize) {
    if all {
        s.piano.low = max.saturating_sub(first) as u8;
    } else {
        s.piano.first = first.min(max);
    }
}

fn scroll_rows(s: &mut State, dy: f32) {
    let Some((_, item)) = target(s) else { return };
    let f = frame(s, item, s.lives.piano_size.get());
    let max = f.count.saturating_sub(f.rows);
    // Round the absolute position so reversing a fractional scroll returns to the same pitch.
    let position = (f.first as f32 + s.piano.row_remainder - dy / f.row).clamp(0.0, max as f32);
    let first = position.round() as usize;
    s.piano.row_remainder = position - first as f32;
    set_top(s, f.all, max, first);
}

const BAR: f32 = 14.0;

fn roll_bar(s: &State, f: &Frame, length: f32, vertical: bool) -> El {
    let max = f.count.saturating_sub(f.rows);
    let all = f.all;
    let time = (s.item_beats().unwrap().1 - f.beats).max(0.0);
    let (key, label, fraction, pos) = if vertical {
        ("piano-down", "Scroll pitches", f.rows as f32 / f.count as f32, f.first as f32 / max.max(1) as f32)
    } else {
        ("piano-across", "Scroll MIDI time", 1.0 / s.piano.zoom as f32, (s.piano.scroll / time.max(1e-9)) as f32)
    };
    let thumb = (length * fraction).max(24.0).min(length);
    let travel = length - thumb;
    let start = pos.clamp(0.0, 1.0) * travel;
    let track = if vertical { el().w(BAR).h_full() } else { el().h(BAR).grow(1.0) };
    let track = track.key(key).role("scrollbar").label(label);
    if travel <= 0.0 {
        return track;
    }
    let handle = if vertical { el().absolute(2.0, start).size(BAR - 4.0, thumb) } else { el().absolute(start, 2.0).size(thumb, BAR - 4.0) };
    track.fill(WELL()).group_opacity(if s.piano.scroll_grab.is_some() { 1.0 } else { 0.0 }, 1.0)
        .child(handle.radius(5.0).fill(fg(0.42)).hover_fill(fg(0.7)))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let point = if vertical { d.y } else { d.x };
            if d.phase == Phase::Down {
                s.piano.scroll_grab = Some(if (start..=start + thumb).contains(&point) { point - start } else { thumb / 2.0 });
            }
            if let Some(grab) = s.piano.scroll_grab {
                let pos = ((point - grab) / travel).clamp(0.0, 1.0);
                if vertical {
                    s.piano.row_remainder = 0.0;
                    set_top(s, all, max, (pos * max as f32).round() as usize);
                } else {
                    s.piano.scroll = pos as f64 * time;
                }
            }
            if d.phase == Phase::Up { s.piano.scroll_grab = None; }
            tx.instant();
        })
}

fn key_magnify(s: &mut State, e: rune_ui::MagnifyEvent, tx: &mut Tx) -> bool {
    if let Some(resize) = crate::app::Wheel::panel_magnify(&e, tx.mods()) {
        piano_wheel(s, resize, None);
        tx.instant();
        return true;
    }
    magnify(s, e, None, tx)
}

fn key_wheel(s: &mut State, e: WheelEvent, tx: &mut Tx) -> bool {
    if let Some(resize) = crate::app::Wheel::panel_resize(&e) {
        piano_wheel(s, resize, None);
        tx.instant();
        return true;
    }
    if e.mods.ctrl || e.mods.cmd || e.mods.alt || e.mods.shift || e.dx.abs() > e.dy.abs() {
        return wheel(s, e, None, tx);
    }
    scroll_rows(s, e.dy);
    tx.instant();
    true
}

/// Notes of the track's other MIDI items, at the same timeline positions.
fn ghosts(s: &State, r: ItemRef, item: &Item, f: &Frame) -> Vec<Note> {
    let tempo = &s.project.tempo;
    let Some(t) = s.project.track(r.track) else { return Vec::new() };
    let (lo, hi) = (f.origin, f.origin + f.beats);
    t.items
        .iter()
        .enumerate()
        .filter(|(k, other)| *k != r.index && other.id != item.id && !other.muted)
        .flat_map(|(_, other)| {
            let shift = tempo.qn_at(other.position - other.offset) - f.anchor;
            let clock = other.note_clock(tempo);
            let (a, b) = (clock.qn(other.position), clock.qn(other.end()));
            let played: Vec<Note> = other.played_notes(tempo).iter().filter(|n| n.start < b && n.start + n.length > a).map(|n| {
                let start = n.start.max(a);
                let end = (n.start + n.length).min(b);
                Note { start: start + shift, length: end - start, ..*n }
            }).collect();
            played
        })
        .filter(|n| n.start < hi && n.start + n.length > lo)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn roll(s: &State, item: &Item, notes: &[Note], ghosts: &[Note], selected: &[bool], color: rune_ui::Color, [w, h]: [f32; 2], view: Roll, live: Option<&ExprDrag>) -> Shape {
    let f = frame_in(s, item, [w, h], view);
    let row = f.row;
    let mut sh = Shape::new();
    for (k, p) in f.shown() {
        let y = k as f32 * row;
        if !f.all {
            sh = sh.rect([0.0, y + row - 1.0, w, 1.0], fg(0.04));
        }
        match s.project.key {
            Some(key) if (p + 12 - key.root % 12).is_multiple_of(12) => sh = sh.rect([0.0, y, w, row], color.alpha(0.09)),
            Some(key) if key.contains(p) => sh = sh.rect([0.0, y, w, row], fg(0.03)),
            Some(_) => {}
            None if black(p) => sh = sh.rect([0.0, y, w, row], fg(0.018)),
            None => {}
        }
        if p.is_multiple_of(12) {
            sh = sh.rect([0.0, y + row - 1.0, w, 1.0], fg(0.07));
        }
    }
    let step = step(s);
    let fine = step as f32 * f.per_beat >= 6.0;
    s.project.tempo.lines(f.anchor + f.origin, f.anchor + f.origin + f.beats, daw_core::tempo::Step::Qn(step), |qn, kind| {
        use daw_core::tempo::Line;
        if kind == Line::Sub && !fine {
            return;
        }
        let x = f.x(qn - f.anchor).round() + 0.5;
        let a = match kind {
            Line::Bar => 0.1,
            Line::Beat => 0.05,
            Line::Sub => 0.022,
        };
        sh = std::mem::take(&mut sh).rect([x, 0.0, 1.0, h], fg(a));
    });
    let visible = |n: &Note| f.row_of(n.pitch).is_some();
    for n in ghosts.iter().filter(|n| visible(n)) {
        let (x0, x1) = (f.x(n.start), f.x(n.start + n.length));
        sh = sh.rounded_rect([x0 + 0.5, f.note_y(n.pitch) + 1.0, (x1 - x0 - 1.0).max(2.0), row - 2.0], 3.0, fg(0.07));
    }
    if let Some(len) = f.period {
        for (k, shift) in f.shifts() {
            let x = f.x(shift).round();
            sh = sh.rect([x - 0.5, 0.0, 1.0, h], if k == 0 { CYAN().alpha(0.5) } else { fg(0.16) });
            sh = sh.rect([f.x(shift + len).round() - 0.5, 0.0, 1.0, h], fg(0.16));
        }
    }
    for (pass, shift) in f.shifts() {
    let ghost = if pass == 0 { 1.0 } else { 0.45 };
    for (i, n) in notes.iter().enumerate().filter(|(i, n)| visible(n) || (f.all && (n.id != 0 || live.is_some_and(|d| d.note == *i)))) {
        let Some((a, b)) = f.span(n) else { continue };
        let (x0, x1) = (f.x(a + shift), f.x(b + shift));
        if x1 < 0.0 || x0 > w {
            continue;
        }
        let y = f.note_y(n.pitch);
        let picked = selected.get(i).copied().unwrap_or(false);
        let a = ghost * if n.muted { 0.2 } else { 0.9 } * if f.filter.passes(n) { 1.0 } else { 0.25 };
        let drawn = live.filter(|d| d.note == i).map(|d| NoteExpression { note: 0, kind: Expr::Pitch, points: d.points.clone() });
        let bend = drawn.as_ref().or_else(|| curve(item, n, Expr::Pitch)).filter(|e| !e.points.is_empty());
        if let Some(bend) = bend {
            let left = x0.max(-row);
            let right = x1.min(w + row);
            if right > left {
                let origin = shift + n.start;
                let center = |x| y + row * (0.5 - bend.value_at(f.beat_at(x) - origin));
                let (width, inset) = bend_outline(x0, x1, row);
                let path: Vec<_> = bend_samples(left, right, center).map(inset).collect();
                let mut highlight = Vec::new();
                if s.settings.midi_view.velocity_handles && view == Roll::Dock && width >= 4. && !s.piano.expression.direct {
                    let end = x0 + (x1 - x0) * n.velocity as f32 / 127.;
                    for (k, &[x, v]) in path.iter().enumerate().take_while(|(_, p)| p[0] <= end) {
                        let [ax, ay] = path[k.saturating_sub(1)];
                        let [bx, by] = path[(k + 1).min(path.len() - 1)];
                        let scale = (width * 0.5 - 1.5) / (bx - ax).hypot(by - ay).max(f32::EPSILON);
                        highlight.push([x + (by - ay) * scale, v - (bx - ax) * scale]);
                    }
                }
                if picked {
                    sh = sh.stroke(path.clone(), width + 2., fg(0.9));
                }
                let body = note_body(n, picked);
                sh = sh.stroke(path, width, if picked { body } else { body.alpha(a) });
                if highlight.len() >= 2 {
                    sh = sh.stroke(highlight, 1.5, fg(0.55));
                }
                continue;
            }
        }
        let rect = [x0 + 0.5, y + 1.0, (x1 - x0 - 1.0).max(2.0), row - 2.0];
        let radius = rect[2].min(rect[3]) * 0.5;
        if picked {
            sh = sh.rounded_rect([rect[0] - 1.0, rect[1] - 1.0, rect[2] + 2.0, rect[3] + 2.0], radius + 1., fg(0.9));
        }
        let body = note_body(n, picked);
        sh = sh.rounded_rect(rect, radius, if picked { body } else { body.alpha(a) });
        let usable = rect[2] - 2. * radius;
        if s.settings.midi_view.velocity_handles && view == Roll::Dock && row >= 6.0 && usable >= 1. {
            sh = sh.rounded_rect([rect[0] + radius, y + 1.75, (usable * n.velocity as f32 / 127.).max(1.), 1.5], 0.75, fg(if n.muted { 0.2 } else { 0.55 }));
        }
    }
    }
    if view == Roll::Dock && s.piano.expression.direct {
        sh = expression::roll_points(sh, item, &f, notes, selected, live, w);
    }
    if let Some([x0, y0, x1, y1]) = s.piano.marquee.filter(|_| s.piano.marquee_roll == view) {
        let rect = [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()];
        sh = sh.rect(rect, CYAN().alpha(0.12));
        sh = sh.rect([rect[0], rect[1], rect[2], 1.0], CYAN().alpha(0.7)).rect([rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0], CYAN().alpha(0.7));
        sh = sh.rect([rect[0], rect[1], 1.0, rect[3]], CYAN().alpha(0.7)).rect([rect[0] + rect[2] - 1.0, rect[1], 1.0, rect[3]], CYAN().alpha(0.7));
    }
    sh.view_box(w, h)
}

/// The roll drawn `w` by `h`, built again only when something it shows changes.
#[allow(clippy::too_many_arguments)]
fn roll_canvas(s: &State, id: String, r: ItemRef, item: &Item, notes: &[Note], selected: &[bool], color: rune_ui::Color, [w, h]: [f32; 2], view: Roll) -> El {
    use std::hash::{Hash, Hasher};
    let f = frame_in(s, item, [w, h], view);
    let ghosts = if s.piano.ghosts { ghosts(s, r, item, &f) } else { Vec::new() };
    let mut k = std::collections::hash_map::DefaultHasher::new();
    let note = |n: &Note, k: &mut std::collections::hash_map::DefaultHasher| (n.start.to_bits(), n.length.to_bits(), n.pitch, n.velocity, n.id, n.muted).hash(k);
    notes.iter().for_each(|n| note(n, &mut k));
    ghosts.iter().for_each(|n| note(n, &mut k));
    for e in item.expression().iter().filter(|e| e.kind == Expr::Pitch) {
        e.note.hash(&mut k);
        e.points.iter().for_each(|p| (p.at.to_bits(), p.value.to_bits(), p.shape as u8, p.tension.to_bits()).hash(&mut k));
    }
    (notes.len(), ghosts.len(), selected, [w, h, color.r, color.g, color.b, color.a].map(f32::to_bits)).hash(&mut k);
    (s.settings.midi_view, format!("{:?}", f.filter), f.origin.to_bits(), f.beats.to_bits(), f.anchor.to_bits(), &f.order[f.first..f.count], f.rows, f.row.to_bits(), step(s).to_bits(), s.project.key, view == Roll::Dock, f.period.map(f64::to_bits)).hash(&mut k);
    s.piano.expression.direct.hash(&mut k);
    super::arrange::tempo_key(&s.project.tempo).hash(&mut k);
    s.piano.marquee.filter(|_| s.piano.marquee_roll == view).map(|m| m.map(f32::to_bits)).hash(&mut k);
    let live = s.piano.expr_drag.as_ref().filter(|d| d.inline && d.item == r);
    live.map(|d| (d.note, d.points.iter().map(|p| (p.at.to_bits(), p.value.to_bits(), p.shape as u8, p.tension.to_bits())).collect::<Vec<_>>())).hash(&mut k);
    memo(id, k.finish(), || canvas(roll(s, item, notes, &ghosts, selected, color, [w, h], view, live)).absolute(0.0, 0.0).size(w, h))
}

fn note_body(n: &Note, picked: bool) -> rune_ui::Color {
    let body = if n.muted { fg(0.35) } else { velocity_tone(n.velocity) };
    if picked { body.mix(fg(1.0), 0.45) } else { body }
}

/// Note colors range from cool for low velocities to warm for high velocities.
pub fn velocity_tone(v: u8) -> rune_ui::Color {
    const STOPS: [(f32, u32); 5] = [(1.0, 0x3b6fd8), (48.0, 0x2fb8a8), (80.0, 0x8cc63f), (104.0, 0xf2b134), (127.0, 0xe8483b)];
    let v = v as f32;
    let k = STOPS.partition_point(|&(at, _)| at < v).clamp(1, STOPS.len() - 1);
    let ((a, ca), (b, cb)) = (STOPS[k - 1], STOPS[k]);
    hex(ca).mix(hex(cb), ((v - a) / (b - a)).clamp(0.0, 1.0))
}

fn velocities(s: &State, item: &Item, notes: &[Note], selected: &[bool], w: f32) -> Shape {
    let f = frame(s, item, [w, 1.0]);
    let mut sh = Shape::new().rect([0.0, 0.0, w, 1.0], fg(0.06));
    for (pass, shift) in f.shifts() {
    for (i, n) in notes.iter().enumerate().filter(|(_, n)| f.span(n).is_some()) {
        let x = f.x(n.start + shift);
        if !(-8.0..=w + 8.0).contains(&x) {
            continue;
        }
        let hgt = (LANE_H - 8.0) * n.velocity as f32 / 127.0;
        let ghost = if pass == 0 { 0.85 } else { 0.4 };
        let tone = velocity_tone(n.velocity);
        let tone = if selected.get(i).copied().unwrap_or(false) { tone.mix(fg(1.0), 0.45) } else { tone.alpha(ghost) };
        sh = sh.rect([x, LANE_H - 4.0 - hgt, 3.0, hgt], tone);
        sh = sh.rect([x - 2.0, LANE_H - 4.0 - hgt, 7.0, 2.0], fg(0.7));
    }
    }
    sh.view_box(w, LANE_H)
}

/// A controller drawn along its points' shapes: a square one holds until the next. Picked
/// points stand out, and a box being dragged to pick them shows.
fn controller(s: &State, item: &Item, cc: &[Cc], number: u8, color: rune_ui::Color, w: f32) -> Shape {
    let f = frame(s, item, [w, 1.0]);
    let y = |v: u8| cc_y(v, LANE_H);
    let mut sh = Shape::new().rect([0.0, 0.0, w, 1.0], fg(0.06));
    if number == Cc::PITCH_BEND {
        sh = sh.rect([0.0, y(64), w, 1.0], fg(0.12));
    }
    let picked = marks(&s.piano.cc_selected, cc.len());
    let (points, index): (Vec<&Cc>, Vec<usize>) = cc.iter().enumerate().filter(|(_, c)| c.controller == number).map(|(i, c)| (c, i)).unzip();
    for (k, c) in points.iter().enumerate() {
        let x0 = f.x(c.beat).max(0.0);
        let x1 = points.get(k + 1).map_or(w, |n| f.x(n.beat)).min(w);
        if x1 <= 0.0 || x0 >= w {
            continue;
        }
        let top = y(c.value);
        match points.get(k + 1).filter(|_| c.shape != daw_core::Shape::Square) {
            Some(next) => {
                let (a, b) = (f.x(c.beat), f.x(next.beat));
                let at = |x: f32| {
                    let u = c.shape.ease(c.tension as f64, ((x - a) / (b - a).max(1e-3)).clamp(0.0, 1.0) as f64);
                    y((c.value as f64 + (next.value as f64 - c.value as f64) * u).round() as u8)
                };
                let line: Vec<[f32; 2]> = (0..=((x1 - x0) / 3.0).ceil() as usize).map(|i| (x0 + i as f32 * 3.0).min(x1)).map(|x| [x, at(x)]).collect();
                let mut area = line.clone();
                area.extend([[x1, LANE_H - 4.0], [x0, LANE_H - 4.0]]);
                sh = sh.fill_path(&rune_ui::Path::new().polygon(area).close(), color.alpha(0.22)).stroke(line, 2.0, color.mix(fg(1.0), 0.3));
            }
            None => {
                sh = sh.rect([x0, top, (x1 - x0).max(1.0), LANE_H - 4.0 - top], color.alpha(0.22));
                sh = sh.rect([x0, top - 1.0, (x1 - x0).max(1.0), 2.0], color.mix(fg(1.0), 0.3));
            }
        }
        if picked[index[k]] {
            sh = sh.rounded_rect([x0 - 4.0, top - 4.0, 8.0, 8.0], 4.0, CYAN()).rounded_rect([x0 - 2.0, top - 2.0, 4.0, 4.0], 2.0, fg(1.0));
        } else {
            sh = sh.rounded_rect([x0 - 2.5, top - 2.5, 5.0, 5.0], 2.5, fg(0.85));
        }
    }
    if let Some(([x0, y0, x1, y1], _)) = s.piano.cc_marquee {
        let rect = [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()];
        sh = sh.rect(rect, CYAN().alpha(0.12)).rect([rect[0], rect[1], rect[2], 1.0], CYAN().alpha(0.7)).rect([rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0], CYAN().alpha(0.7));
    }
    sh.view_box(w, LANE_H)
}

fn keyboard(f: &Frame, h: f32, held: Option<u8>, key: Option<MusicKey>, names: &[(usize, String)], key_names: bool) -> El {
    if !f.all {
        return row_keys(f, h, held, names);
    }
    let mut sh = Shape::new().rect([0.0, 0.0, KEYS_W, h], hex(0xC9CCD4));
    let mut labels = Vec::new();
    for (k, p) in f.shown() {
        let y = k as f32 * f.row;
        if black(p) {
            continue;
        }
        if held == Some(p) {
            sh = sh.rect([0.0, y, KEYS_W, f.row], CYAN());
        }
        if matches!(p % 12, 0 | 5) {
            sh = sh.rect([0.0, y + f.row - 0.5, KEYS_W, 1.0], hex(0x8A8F9C));
        }
    }
    for (k, p) in f.shown() {
        let y = k as f32 * f.row;
        if black(p) {
            sh = sh.rounded_rect_corners([0.0, y + 0.5, KEYS_W * 0.6, f.row - 1.0], [0.0, 2.5, 2.5, 0.0], if held == Some(p) { CYAN() } else { hex(0x16181E) });
        }
        if key.is_some_and(|k| k.contains(p)) {
            sh = sh.rounded_rect([KEYS_W - 6.0, y + f.row / 2.0 - 2.0, 4.0, 4.0], 2.0, VIOLET());
        }
        match names.iter().find(|(row, _)| *row == k) {
            Some((_, name)) => {
                let ink = if held == Some(p) { on_accent(CYAN()) } else if black(p) { white(0.95) } else { INK() };
                let width = if black(p) { KEYS_W * 0.6 } else { KEYS_W };
                labels.push(text(name.clone()).font(TINY).color(ink).truncate().max_w(width - 4.0).absolute(2.0, y - 1.0));
            }
            None if key_names && p.is_multiple_of(12) && f.row >= 8.0 => labels.push(text(note_name(p)).font(TINY).color(INK()).absolute(KEYS_W - 28.0, y - 1.0)),
            None => {}
        }
    }
    el().size(KEYS_W, h).child(canvas(sh.view_box(KEYS_W, h)).absolute(0.0, 0.0).size(KEYS_W, h)).children(labels)
}

/// The keys as a list of the rows a note row view shows, each with its name, or its note's
/// name where it has none.
fn row_keys(f: &Frame, h: f32, held: Option<u8>, names: &[(usize, String)]) -> El {
    let mut sh = Shape::new().rect([0.0, 0.0, KEYS_W, h], hex(0xC9CCD4));
    let mut labels = Vec::new();
    for (k, p) in f.shown() {
        let y = k as f32 * f.row;
        let tone = if held == Some(p) { CYAN() } else if black(p) { hex(0xA9ADB8) } else { hex(0xC9CCD4) };
        sh = sh.rect([0.0, y, KEYS_W, f.row], tone).rect([0.0, y + f.row - 0.5, KEYS_W, 0.5], hex(0x8A8F9C));
        let name = names.iter().find(|(row, _)| *row == k).map_or_else(|| note_name(p), |(_, n)| n.clone());
        labels.push(text(name).font(TINY).color(INK()).truncate().max_w(KEYS_W - 4.0).absolute(2.0, y - 1.0));
    }
    el().size(KEYS_W, h).child(canvas(sh.view_box(KEYS_W, h)).absolute(0.0, 0.0).size(KEYS_W, h)).children(labels)
}

impl State {
    /// Set the song's key and whether notes snap to it, as one undo step.
    pub fn set_key(&mut self, key: Option<MusicKey>, snap: bool) {
        if key != self.project.key || snap != self.project.key_snap {
            self.edit("Key", daw_core::Edit::SetKey { key, snap });
        }
    }
}

fn root_menu(s: &mut State, tx: &mut Tx) {
    let current = s.project.key.map(|k| k.root % 12);
    let menu = (0..12u8).fold(PopupMenu::new(), |m, root| m.item(PopupItem::new(root.to_string(), daw_midi::PITCH_CLASSES[root as usize]).checked(current == Some(root))));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), "piano-root", |s: &mut State, picked, _| {
        let Some(root) = picked.and_then(|id| id.parse::<u8>().ok()) else { return };
        let scale = s.project.key.map_or(Scale::Major, |k| k.scale);
        s.set_key(Some(MusicKey { root, scale }), s.project.key_snap);
    });
}

fn scale_menu(s: &mut State, tx: &mut Tx) {
    let current = s.project.key.map(|k| k.scale);
    let item = |sc: Scale| PopupItem::new(sc.name(), sc.name()).checked(current == Some(sc));
    let mut menu = PopupMenu::new().item(PopupItem::new("none", "No key").checked(current.is_none())).separator();
    for (group, scales) in Scale::GROUPS {
        if *group == "common" {
            menu = scales.iter().fold(menu, |m, &sc| m.item(item(sc))).separator();
        } else {
            menu = menu.submenu(*group, scales.iter().fold(PopupMenu::new(), |m, &sc| m.item(item(sc))));
        }
    }
    tx.popup_menu(crate::keys::hint(&s.settings, menu), "piano-scale", |s: &mut State, picked, _| {
        let Some(id) = picked else { return };
        let key = Scale::ALL.iter().find(|sc| sc.name() == id).map(|&scale| MusicKey { root: s.project.key.map_or(0, |k| k.root), scale });
        s.set_key(key, s.project.key_snap);
    });
}

fn lane_menu(s: &mut State, tx: &mut Tx) {
    super::menus::drop_down(s, super::menus::piano_lane_menu(s), "piano-lane", tx);
}

/// A menu of commands under the toolbar button `anchor`.
fn popup(tx: &mut Tx, menu: PopupMenu, anchor: &str) {
    tx.popup_menu(menu, anchor, |s: &mut State, picked, tx| {
        if let Some(id) = picked {
            super::menus::pick(s, id, tx);
        }
    });
}

fn toolbar(s: &State, item: &Item, count: usize) -> El {
    let key = s.project.key;
    let root_label = key.map_or("C", |k| daw_midi::PITCH_CLASSES[(k.root % 12) as usize]);
    let scale_label = key.map_or("No key", |k| k.scale.name());
    let snap = s.project.key_snap && key.is_some();
    let chords = row().gap(3.0).children(Chord::ALL.iter().map(|&c| chip(&format!("chord-{}", c.name()), c.name(), s.piano.chord == c, VIOLET(), format!("Place {}", c.name()), 46.0).on_press(move |s: &mut State| s.piano.chord = c)));
    let selected = s.piano.selected.len();
    let what = if selected > 0 { format!("{selected} of {count} selected") } else { format!("{count} notes") };
    let pooled = if item.pool().is_some() { " · pooled" } else { "" };
    let rows = match s.piano.rows {
        RowView::All => "All rows",
        RowView::Used => "Used rows",
        RowView::Named => "Named rows",
        RowView::Custom => "Custom rows",
    };
    row()
        .h(44.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .child(text_button("piano-pitch", "Pitch", (s.piano.expression.direct && s.piano.mode == MidiMode::PianoRoll).then(CYAN))
            .help("P toggles pitch editing. Drag notes to bend, Shift locks time, Ctrl fine-tunes, Alt curves a segment. Right-click a dot for shapes.")
            .on_press(toggle_pitch))
        .child(text_button("piano-expression", "Expression", (s.piano.expression.open && s.piano.mode == MidiMode::PianoRoll).then(CYAN))
            .help("Edit pressure, timbre and velocity on individual notes")
            .on_press(|s: &mut State| {
                expression::stop(s);
                s.piano.expression.open = !s.piano.expression.open || s.piano.mode != MidiMode::PianoRoll;
                s.piano.mode = MidiMode::PianoRoll;
            }))
        .children((s.piano.expression.direct && s.piano.mode == MidiMode::PianoRoll).then(|| expression::pitch_tools(s)))
        .child(text(format!("{} · {what}{pooled}", item.take().map(|t| t.name.as_str()).unwrap_or("MIDI"))).font(SMALL).color(TEXT_2()).min_w(150.0))
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(text_button("piano-root", root_label, key.map(|_| VIOLET())).help("The key's root note").on_press(|s: &mut State, tx: &mut Tx| root_menu(s, tx)))
                .child(text_button("piano-scale", scale_label, key.map(|_| VIOLET())).help("The key's scale").on_press(|s: &mut State, tx: &mut Tx| scale_menu(s, tx)))
                .child(
                    chip("piano-key-snap", "Snap", snap, VIOLET(), "Snap notes and pitch points to the key", 50.0).on_press(|s: &mut State| match s.project.key {
                        Some(k) => s.set_key(Some(k), !s.project.key_snap),
                        None => s.notice = Some("Pick a scale first to snap notes to it".into()),
                    }),
                ),
        )
        .child(chords)
        .child(text_button("piano-rows", rows, (s.piano.rows != RowView::All).then(CYAN)).help("Which note rows show").on_press(|s: &mut State, tx: &mut Tx| popup(tx, super::menus::rows_menu(s), "piano-rows")))
        .child(text_button("piano-channel", &format!("Ch {}", s.piano.channel + 1), None).help("The channel new notes take and names show for").on_press(|s: &mut State, tx: &mut Tx| popup(tx, super::menus::channel_menu(s), "piano-channel")))
        .child(text_button("midi-notes-menu", "Notes ▾", None).help("Quantize, humanize, transpose and the rest, on the picked notes or all of them").on_press(|s: &mut State, tx: &mut Tx| {
            let menu = crate::keys::hint(&s.settings, super::menus::notes_menu(s));
            tx.popup_menu(menu, "midi-notes-menu", |s: &mut State, picked, tx| {
                if let Some(id) = picked {
                    super::menus::pick(s, id, tx);
                }
            });
        }))
        .child(chip("midi-filter", "Filter", s.piano.filter.on, AMBER(), "Show and edit only some notes (F)", 54.0).on_press(|s: &mut State| s.piano.filter_open = true))
        .child(chip("midi-list", "List", s.piano.mode == MidiMode::EventList, CYAN(), "Show the notes as a list (Alt+3), or the piano roll (Alt+1)", 46.0).on_press(|s: &mut State| s.piano.mode = if s.piano.mode == MidiMode::EventList { MidiMode::PianoRoll } else { MidiMode::EventList }))
        .child(chip("ghosts", "Ghosts", s.piano.ghosts, CYAN(), "Show the track's other MIDI items", 58.0).on_press(|s: &mut State| s.piano.ghosts = !s.piano.ghosts))
}

pub fn view(s: &State) -> El {
    let Some((r, item)) = target(s) else {
        let hint = if s.item.is_some() { "The selected item is audio. Select a MIDI item, or make one." } else { "Select a MIDI item, or make one at the edit cursor." };
        return empty_state(icon::PIANO, "No MIDI item open", hint).child(text_button("new-midi", "New MIDI item", Some(VIOLET())).on_press(|s: &mut State| s.new_midi_item()));
    };
    let [w, h] = s.lives.piano_size.get();
    let (w, h) = (w.max(10.0), h.max(ROW));
    let color = track_rgb(item.shown_color(s.project.track(r.track).and_then(|t| t.color)));
    let (shown, selected) = preview(s, r, item);
    let shown = shown.as_ref();
    let selected = &selected[..];
    let f = frame(s, item, [w, h]);
    let track = s.project.track(r.track);
    let mut through: Vec<String> = track.map(|t| t.fx.iter().filter(|f| !f.bypass && f.plays_notes()).map(|f| f.name.clone()).collect()).unwrap_or_default();
    through.extend(track.and_then(|t| t.midi_out.as_ref()).map(|o| format!("{} ch {}", o.port, o.channel + 1)));
    let routing = if through.is_empty() { "No instrument or MIDI output: add one in the Track menu or the FX chain".to_string() } else { format!("Plays through {}", through.join(" and ")) };
    let header = toolbar(s, item, shown.len()).child(el().grow(1.0)).child(text(routing).font(TINY).color(FAINT()).truncate().min_w(0.0));
    let grid = el()
        .key("piano-grid")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .clip_rounded(0.0)
        .cursor(drag_cursor(s, r).or(s.fx_ui.hovered("piano-grid")).unwrap_or(Cursor::Crosshair))
        .child(roll_canvas(s, "piano-roll".into(), r, item, shown, selected, color, [w, h], Roll::Dock))
        .children(bend_labels(s, r, item, shown, [w, h], Roll::Dock))
        .children(note_labels(s, item, shown, selected, [w, h]))
        .children(loop_marker(&f))
        .child(ruler::line(s, item, &f).key("midi-playhead"))
        .children(expression::readout(s, &f, 0, w, h, true))
        .pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Secondary])
        .on_drag(grid_drag)
        .on_secondary_press_local(|s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| {
            if s.piano.expression.direct {
                expression::point_menu(s, Expr::Pitch, None, at, tx);
            } else { note_menu_at(s, at, Roll::Dock, tx); }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| {
            let at = (e.x / s.lives.piano_size.get()[0].max(1.0)) as f64;
            wheel(s, e, Some(at), tx)
        })
        .on_magnify(|s: &mut State, e: rune_ui::MagnifyEvent, tx: &mut Tx| {
            let at = (e.x / s.lives.piano_size.get()[0].max(1.0)) as f64;
            magnify(s, e, Some(at), tx)
        });
    let grid = crate::cursor::hover(grid, "piano-grid", |s, p| target(s).map_or(Cursor::Default, |(r, item)| note_cursor(s, r, item, p, Roll::Dock)));
    let lane = row()
        .grow(1.0)
        .min_h(0.0)
        .child(keyboard(&f, h, s.piano.key, s.project.key, &super::midi_extras::row_names(s, r.track, f.shown()), s.settings.midi_view.key_names).children(f.shown().find(|&(_, p)| p == s.piano.pitch_cursor).map(|(k, _)| el().key("pitch-cursor").absolute(0.0, k as f32 * f.row).size(4.0, f.row).fill(AMBER()))).cursor(Cursor::Pointer).on_drag(|s: &mut State, d: &mut Drag, _| keys_drag(s, d)).on_wheel(key_wheel).on_magnify(key_magnify))
        .child(grid)
        .child(roll_bar(s, &f, h, true).on_wheel(key_wheel).on_magnify(key_magnify));
    let strip = match s.piano.lane {
        Lane::Velocity => el().key("piano-vel").grow(1.0).h_full().min_w(0.0).cursor(Cursor::ResizeNs).child(canvas(velocities(s, item, shown, selected, w)).absolute(0.0, 0.0).size(w, LANE_H)).on_drag(|s: &mut State, d: &mut Drag, _| velocity_drag(s, d)),
        Lane::Cc(n) => {
            let cc = match &s.piano.cc_drag {
                Some(d) if d.item == r => d.cc.as_slice(),
                _ => item.cc(),
            };
            el().key("piano-cc")
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .cursor(Cursor::Crosshair)
                .child(canvas(controller(s, item, cc, n, color, w)).absolute(0.0, 0.0).size(w, LANE_H))
                .pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Secondary])
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| cc_drag(s, d, tx, n))
                .on_secondary_press_local(move |s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| cc_menu_at(s, at, n, tx))
        }
        Lane::Note(kind) => el()
            .key("piano-expr")
            .grow(1.0)
            .h_full()
            .min_w(0.0)
            .cursor(Cursor::Crosshair)
            .child(canvas(expressions(s, item, shown, selected, kind, color, w)).absolute(0.0, 0.0).size(w, LANE_H))
            .on_drag(move |s: &mut State, d: &mut Drag, _| expr_drag(s, d, kind))
            .on_secondary_press_local(move |s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| expression::point_menu(s, kind, Some(shown_range(kind)), at, tx)),
        Lane::Text => super::midi_extras::text_lane(r, item, w, |b| f.x(b)).help("Double click to add a text event at the edit cursor; click one to edit it, right click to delete it").on_double_press(|s: &mut State, tx: &mut Tx| s.ask_text_event(daw_core::midi_text::TextKind::Text, Some(tx))),
    };
    let picker = col()
        .key("piano-lane")
        .w(KEYS_W)
        .h_full()
        .center()
        .role("button")
        .label("Choose the lane")
        .hover_fill(fg(0.05))
        .child(text(lane_label(s, r.track)).font(TINY).color(TEXT_2()).wrap().align(rune_ui::Align::Center).max_w(KEYS_W - 8.0))
        .on_press(|s: &mut State, tx: &mut Tx| lane_menu(s, tx));
    let strip = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(0.0)
        .child(strip)
        .children(lane_readout(s, item, shown, w))
        .child(ruler::line(s, item, &f))
        .on_pointer_move_local(|s: &mut State, p: rune_ui::PointerEvent, _: &mut Tx| {
            if matches!(s.piano.lane, Lane::Cc(_)) && s.piano.lane_at != Some([p.x, p.y]) {
                s.piano.lane_at = Some([p.x, p.y]);
            }
        })
        .on_hover_change(|s: &mut State, inside, _| {
            if !inside {
                s.piano.lane_at = None;
            }
        });
    let vel = row().h(LANE_H).child(picker).child(strip.on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| {
        let at = (e.x / s.lives.piano_size.get()[0].max(1.0)) as f64;
        wheel(s, e, Some(at), tx)
    })).child(el().w(BAR));
    let across = row().h(BAR).child(el().w(KEYS_W)).child(roll_bar(s, &f, w, false)).child(el().w(BAR));
    let body = match s.piano.mode {
        MidiMode::PianoRoll => col().key("piano-body").hover_group_pointer().grow(1.0).min_h(0.0).child(ruler::view(s, item, &f, w)).child(lane)
            .child(if s.piano.expression.open { expression::view(s, item, &f, w) } else { vel }).child(across),
        MidiMode::EventList => crate::kit::scroll_bar_x(row().key("event-list-across").grow(1.).min_h(0.).w_full().scroll_x()
            .child(event_list(s, item, f.anchor).min_w(490.))),
    };
    col()
        .grow(1.0)
        .min_h(0.0)
        .on_any_press(|s: &mut State, _, p: rune_ui::PointerEvent, _| s.midi_focus = (0.0..=p.w).contains(&p.x) && (0.0..=p.h).contains(&p.y))
        .child(crate::kit::scroll_bar_x(header.key("piano-tools").w_full().scroll_x()))
        .child(body)
}

/// Event list: every note that passes the filter as a row, picked with a click
/// (Ctrl adds), its velocity dragged.
fn event_list(s: &State, item: &Item, anchor: f64) -> El {
    let t = &s.project.tempo;
    let notes = item.notes().unwrap_or(&[]);
    let at = |qn: f64| {
        let bar = t.bar_at_qn(qn).floor();
        let beat = qn - t.qn_at_bar(bar);
        format!("{}.{}.{:02}", bar as i64 + 1, beat.floor() as i64 + 1, ((beat.fract()) * 100.0).round() as i64 % 100)
    };
    let cell = |w: f32, s: String| text(s).font(MONO).color(TEXT_2()).w(w);
    let head = row().h(24.0).px(10.0).gap(12.0).center_y().children(["Position", "Length", "Note", "Velocity", "Channel"].iter().zip([110.0, 80.0, 70.0, 90.0, 70.0]).map(|(n, w)| text(n.to_string()).font(SMALL).color(DIM()).w(w)));
    let rows = notes.iter().enumerate().filter(|(_, n)| s.piano.filter.passes(n)).map(|(i, n)| {
        let on = s.piano.selected.contains(&i);
        let vel = crate::kit::drag_number(&format!("event-vel-{i}"), n.velocity as f64, crate::kit::NumberRange { per_point: 0.5, min: 1.0, max: 127.0, reset: 100.0 }, text(n.velocity.to_string()).font(MONO).color(TEXT()).w(90.0), "Velocity", move |s: &mut State, v, g| s.set_note_velocity(i, v.round() as u8, g));
        row()
            .key(format!("event-{i}"))
            .h(24.0)
            .px(10.0)
            .gap(12.0)
            .center_y()
            .radius(6.0)
            .fill(if on { CYAN().alpha(0.12) } else { fg(0.0) })
            .hover_fill(fg(0.05))
            .role("button")
            .label(format!("{} at {}", note_name(n.pitch), at(anchor + n.start)))
            .child(cell(110.0, at(anchor + n.start)))
            .child(cell(80.0, format!("{:.3}", n.length)))
            .child(cell(70.0, note_name(n.pitch)))
            .child(vel)
            .child(cell(70.0, (n.channel + 1).to_string()))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if tx.mods().cmd || tx.mods().ctrl {
                    match s.piano.selected.iter().position(|&k| k == i) {
                        Some(k) => {
                            s.piano.selected.remove(k);
                        }
                        None => s.piano.selected.push(i),
                    }
                } else {
                    s.piano.selected = vec![i];
                }
            })
    });
    col().key("event-list").grow(1.0).min_h(0.0).child(head).child(crate::kit::scroll_bar(col().grow(1.0).min_h(0.0).gap(1.0).scroll(rune_ui::ScrollSpec::default()).children(rows)))
}

/// MIDI filter window (F): which notes show and can be edited.
pub fn filter_view(s: &State) -> El {
    let f = s.piano.filter;
    let set = |key: &str, label: &str, change: fn(&mut NoteFilter)| crate::kit::text_button(key, label, None).on_press(move |s: &mut State| {
        change(&mut s.piano.filter);
        s.piano.filter.on = true;
    });
    let line = |name: &str, body: El| row().gap(12.0).center_y().child(text(name.to_string()).font(SMALL).color(DIM()).w(80.0)).child(body);
    let pair = |lo: String, hi: String, steps: [El; 4]| {
        let [a, b, c, d] = steps;
        row().gap(4.0).center_y().child(a).child(text(lo).font(MONO).color(TEXT()).w(48.0)).child(b).child(text("to").font(SMALL).color(DIM())).child(c).child(text(hi).font(MONO).color(TEXT()).w(48.0)).child(d)
    };
    let pitch = pair(note_name(f.low), note_name(f.high), [
        set("filter-low-down", "−", |f| f.low = f.low.saturating_sub(1)),
        set("filter-low-up", "+", |f| f.low = (f.low + 1).min(f.high)),
        set("filter-high-down", "−", |f| f.high = f.high.saturating_sub(1).max(f.low)),
        set("filter-high-up", "+", |f| f.high = (f.high + 1).min(127)),
    ]);
    let velocity = pair(f.vel_low.to_string(), f.vel_high.to_string(), [
        set("filter-vel-low-down", "−", |f| f.vel_low = f.vel_low.saturating_sub(8).max(1)),
        set("filter-vel-low-up", "+", |f| f.vel_low = (f.vel_low + 8).min(f.vel_high)),
        set("filter-vel-high-down", "−", |f| f.vel_high = f.vel_high.saturating_sub(8).max(f.vel_low)),
        set("filter-vel-high-up", "+", |f| f.vel_high = (f.vel_high + 8).min(127)),
    ]);
    let channel = crate::kit::text_button("filter-channel", &f.channel.map_or("Any".to_string(), |c| (c + 1).to_string()), None).help("Click for the next channel").on_press(|s: &mut State| {
        let f = &mut s.piano.filter;
        f.channel = match f.channel {
            None => Some(0),
            Some(15) => None,
            Some(c) => Some(c + 1),
        };
        f.on = true;
    });
    let card = crate::kit::dialog::<State>("midi-filter", "Filter notes", 460.0, 16.0)
        .gap(12.0)
        .child(line("Filter", chip("filter-on", if f.on { "On" } else { "Off" }, f.on, AMBER(), "Notes outside the filter are faded and left alone", 54.0).on_press(|s: &mut State| s.piano.filter.on = !s.piano.filter.on)))
        .child(line("Pitch", pitch))
        .child(line("Velocity", velocity))
        .child(line("Channel", channel))
        .child(crate::kit::dialog_actions([
            crate::kit::text_button("filter-reset", "Reset", None).on_press(|s: &mut State| s.piano.filter = NoteFilter::default()),
            crate::kit::text_button("filter-close", "Close", Some(CYAN())).on_press(|s: &mut State| s.piano.filter_open = false),
        ]));
    crate::kit::scrim("midi-filter-scrim", card, |s: &mut State| s.piano.filter_open = false)
}

/// MIDI source loop end marker: a handle at the end of the first pass of a looped
/// source in view, dragged to change how long the source is.
fn loop_marker(f: &Frame) -> Option<El> {
    let len = f.period?;
    let (k, shift) = f.shifts().next()?;
    let x = f.x(shift + len);
    Some(
        el().key("midi-loop-end")
            .absolute(x - 5.0, 0.0)
            .size(10.0, 14.0)
            .radius(3.0)
            .fill(CYAN().alpha(0.8))
            .cursor(Cursor::ResizeEw)
            .role("slider")
            .label("MIDI source loop end: drag to change how long the looped source is")
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| loop_drag(s, d, tx, (k + 1) as f64)),
    )
}

/// Dragging the loop end marker of the first pass in view, which ends `passes` lengths into the
/// source. Drag to edit its length (snapping unless disabled)
/// or stretches the source's events to fill it.
fn loop_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, passes: f64) {
    use crate::mouse::{self, Act};
    let Some((r, item)) = target(s).map(|(r, i)| (r, i.clone())) else { return };
    let Some(len) = item.midi_loop() else { return };
    let act = mouse::act(&s.settings, "midi-loop", mouse::combo(tx.mods()));
    let f = frame_in(s, &Item { looped: false, ..item.clone() }, [d.w, d.h], Roll::Dock);
    let end = f.beat_at(f.x(passes * len) + d.dx);
    let end = if act.free() { end } else { snap(s, &f, end) };
    let to = (end / passes).max(1.0 / 64.0);
    match d.phase {
        Phase::Down => s.piano.loop_drag = Some((r, len)),
        Phase::Move => s.piano.loop_drag = Some((r, to)),
        Phase::Up => {
            s.piano.loop_drag = None;
            if d.cancelled() || (to - len).abs() < 1e-9 {
                return;
            }
            let mut next = item.clone();
            if matches!(act, Act::StretchLoop | Act::StretchLoopFree) {
                let k = to / len;
                if let Some((notes, cc)) = next.midi_mut() {
                    notes.iter_mut().for_each(|n| (n.start, n.length) = (n.start * k, n.length * k));
                    cc.iter_mut().for_each(|c| c.beat *= k);
                }
                if let Some(text) = next.text_mut() {
                    text.iter_mut().for_each(|e| e.beat *= k);
                }
            }
            next.set_midi_length(to);
            s.set_item(if matches!(act, Act::StretchLoop | Act::StretchLoopFree) { "Stretch MIDI source loop length" } else { "Edit MIDI source loop length" }, r, next);
        }
    }
}

/// The selected MIDI item's notes, edited inside the item in the arrange view with the MIDI
/// editor's own drawing and gestures.
pub fn inline_view(s: &State, r: ItemRef, item: &Item, w: f32, h: f32, color: rune_ui::Color) -> El {
    let (shown, selected) = preview(s, r, item);
    let shown = shown.as_ref();
    let f = frame_in(s, item, [w, h], Roll::Inline);
    let labels = f.shown().filter(|(_, p)| p.is_multiple_of(12)).map(|(k, p)| row().absolute(2.0, k as f32 * INLINE_ROW - 3.0).px(2.0).radius(3.0).fill(WELL().alpha(0.75)).child(text(note_name(p)).font(TINY).color(DIM())));
    let labels: Vec<El> = labels.collect();
    let surface: &'static str = if s.item == Some(r) { "piano-inline" } else { "piano-inline-other" };
    let e = el().key(format!("inline-{}", item.id.0))
        .w(w)
        .h(h)
        .fill(INK().alpha(0.35))
        .cursor(drag_cursor(s, r).or(s.fx_ui.hovered(surface)).unwrap_or(Cursor::Crosshair))
        .role("group")
        .label("Notes: click to add, drag to move or stretch, double or right click to delete, E or Escape to close")
        .child(roll_canvas(s, format!("inline-roll-{}", item.id.0), r, item, shown, &selected, color, [w, h], Roll::Inline))
        .children(bend_labels(s, r, item, shown, [w, h], Roll::Inline))
        .children(labels)
        .on_any_press(|s: &mut State, _, p: rune_ui::PointerEvent, _| s.midi_focus = (0.0..=p.w).contains(&p.x) && (0.0..=p.h).contains(&p.y))
        .pointer_buttons([rune_ui::PointerButton::Primary, rune_ui::PointerButton::Secondary])
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down && s.item != Some(r) {
                s.item = Some(r);
                s.selected = Some(r.track);
                s.piano.selected.clear();
            }
            grid_drag_in(s, d, tx, Roll::Inline);
        })
        .on_secondary_press_local(move |s: &mut State, at: rune_ui::PointerEvent, tx: &mut Tx| {
            s.item = Some(r);
            note_menu_at(s, at, Roll::Inline, tx);
        })
        .on_wheel(|s: &mut State, e: WheelEvent, _| {
            // Modified navigation belongs to the enclosing arranger lane.
            if e.mods != Default::default() || e.dx.abs() > e.dy.abs() { return false; }
            let rows = if e.dy.abs() >= INLINE_ROW { (e.dy / INLINE_ROW).round() as i32 } else { e.dy.signum() as i32 };
            s.piano.inline_low = (s.piano.inline_low as i32 + rows).clamp(0, 100) as u8;
            true
        });
    crate::cursor::hover::<State>(e, surface, move |s, p| s.item(r).map_or(Cursor::Default, |item| note_cursor(s, r, item, p, Roll::Inline)))
}

impl State {
    /// Toggle inline note editing for the selected MIDI item in the arranger.
    pub fn toggle_inline(&mut self) {
        let Some((_, item)) = target(self) else {
            if self.piano.inline.take().is_none() {
                self.notice = Some("Select a MIDI item to edit its notes in place".into());
            }
            return;
        };
        let id = item.id;
        if self.piano.inline == Some(id) {
            self.piano.inline = None;
            return;
        }
        let rows = (INLINE_BODY_H / INLINE_ROW).floor() as i32;
        let notes = item.notes().unwrap_or(&[]);
        let mid = if notes.is_empty() { 60 } else { notes.iter().map(|n| n.pitch as i32).sum::<i32>() / notes.len() as i32 };
        self.piano.inline_low = (mid - rows / 2).clamp(0, 127 - rows + 1).max(0) as u8;
        self.piano.inline = Some(id);
    }

    /// When a different MIDI item opens, scroll the roll so its notes are in view.
    pub fn fit_piano(&mut self) {
        let Some((_, item)) = target(self) else { return };
        if self.piano.fitted == Some(item.id) {
            return;
        }
        let id = item.id;
        let rows = ((self.lives.piano_size.get()[1] / self.piano.row_h).floor() as i32).max(1);
        let notes = item.notes().unwrap_or(&[]);
        let low = if notes.is_empty() {
            60 - rows / 2
        } else {
            let (lo, hi) = notes.iter().fold((127i32, 0i32), |(lo, hi), n| (lo.min(n.pitch as i32), hi.max(n.pitch as i32)));
            (lo + hi) / 2 - rows / 2
        };
        self.piano.low = low.clamp(0, (128 - rows).max(0)) as u8;
        self.piano.first = 0;
        if self.piano.fitted.replace(id).is_some() {
            self.piano.selected.clear();
            self.piano.cc_selected.clear();
        }
    }

    /// Make an empty MIDI item on the selected track and open it in the piano roll: filling the
    /// time selection when there is one, else two bars at the edit cursor.
    pub fn new_midi_item(&mut self) {
        if self.project.tracks.is_empty() {
            self.add_track();
        }
        let Some(id) = self.selected.or(self.project.tracks.first().map(|t| t.id)) else { return };
        let at = self.context_at.take();
        let (start, end) = match self.selection {
            Some((a, b)) if b > a => (a, b),
            _ => {
                let t = &self.project.tempo;
                let bar = t.to_bars(at.unwrap_or(self.cursor)).floor();
                (t.bar_start(bar), t.bar_start(bar + 2.0))
            }
        };
        self.insert_midi_item(id, start, end);
    }

    /// An empty MIDI item on track `id` from `start` to `end` in seconds, opened in the piano roll.
    pub fn insert_midi_item(&mut self, id: daw_core::TrackId, start: f64, end: f64) {
        let (at, length) = (start.max(0.0), end - start.max(0.0));
        if length <= 1e-6 || self.project.track(id).is_none() {
            return;
        }
        let index = self.project.track(id).map_or(0, |t| t.items.len());
        let gap = (id, None, daw_core::ripple::Gap::Shift { at, by: length });
        let mut item = Item::midi(at, length, Vec::new());
        let beats = item.midi_extent(&self.project.tempo);
        item.set_midi_length(beats);
        item.looped = self.settings.loop_defaults.midi;
        let name = self.midi_take_name(id);
        if let Some(t) = item.takes.first_mut() {
            t.name = name;
        }
        self.ripple_edit("New MIDI item", daw_core::Edit::InsertItem { track: id, index, item: Box::new(item) }, &[gap], &[]);
        self.selected = Some(id);
        self.item = Some(ItemRef { track: id, index });
        self.show_dock(Dock::Midi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{at, rect, window};

    #[test]
    fn the_filter_paste_in_place_double_length_and_next_item_work() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        s.seek(target(&s).unwrap().1.position);
        for _ in 0..4 {
            s.insert_note();
            s.move_pitch_cursor(5);
        }
        let len = |s: &State| target(s).and_then(|(_, i)| i.notes()).map_or(0, <[Note]>::len);
        s.piano.filter = NoteFilter { on: true, low: 0, high: 64, ..NoteFilter::default() };
        s.select_all_notes();
        assert_eq!(s.piano.selected.len(), 1, "only notes that pass are picked");
        s.piano.filter = NoteFilter::default();
        s.select_all_notes();
        s.copy_notes();
        let was = target(&s).unwrap().1.clone();
        s.seek(was.position + s.project.tempo.secs_at(4.0) + 0.05);
        s.paste_notes_in_place();
        let n = target(&s).unwrap().1.notes().unwrap().to_vec();
        assert_eq!(n.len(), 8);
        assert!(n.iter().any(|x| (x.start - (n[0].start + 4.0)).abs() < 1e-9), "a bar later, where it was in its bar: {n:?}");
        s.double_midi_length();
        let item = target(&s).unwrap().1.clone();
        assert!((item.length - 2.0 * was.length).abs() < 1e-9);
        assert!(item.looped || len(&s) == 16, "a looped item repeats; otherwise its notes are copied into the new half");
        let first = s.item;
        s.new_midi_item();
        let second = s.item;
        s.activate_midi_item(false);
        assert_ne!(s.item, second);
        s.item = first;
        s.activate_midi_item(true);
        assert!(s.item.is_some());
    }

    #[test]
    fn the_wheel_and_a_pinch_act_on_the_roll_as_on_the_arrange() {
        use crate::app::Wheel;
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        let shown = |s: &State| frame(s, target(s).unwrap().1, [1000.0, 200.0]).beats;
        s.lives.piano_size.set([1000., 200.]);
        s.insert_note();
        let velocity = |s: &State| target(s).unwrap().1.notes().unwrap()[0].velocity;
        let original = velocity(&s);
        let all = shown(&s);
        let mut tx = Tx::default();
        let notch = || WheelEvent::new(0., 120.).notch(true);
        s.settings.wheel_scrolls_tracks = true;
        wheel(&mut s, notch(), Some(0.75), &mut tx);
        assert_eq!(shown(&s), all);
        wheel(&mut s, notch().mods(crate::cursor::mods(false, false, true)), Some(0.75), &mut tx);
        assert!(shown(&s) < all, "Shift+wheel zooms even with notes selected");
        assert_eq!(velocity(&s), original);
        s.settings.wheel_scrolls_tracks = false;
        let zoomed = shown(&s);
        wheel(&mut s, notch(), Some(0.75), &mut tx);
        assert!(shown(&s) < zoomed);
        let rows = s.piano.row_h;
        let ctrl = crate::cursor::mods(true, false, false);
        s.piano.low = 50;
        wheel(&mut s, notch().mods(ctrl), Some(0.75), &mut tx);
        assert!(s.piano.low > 50);
        assert_eq!(s.piano.row_h, rows);
        key_wheel(&mut s, WheelEvent::new(0., -120.).notch(true), &mut tx);
        assert_eq!(s.piano.low, 50);
        key_wheel(&mut s, notch().mods(ctrl), &mut tx);
        assert!(s.piano.row_h > rows, "Ctrl over the keyboard makes the rows taller");
        assert!(matches!(Wheel::of(0.0, 30.0, Default::default(), true, false), Wheel::List), "a trackpad swipe scrolls");
    }

    #[test]
    fn the_midi_editors_keys_work_on_notes_only_while_it_has_focus() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        s.show_dock(Dock::Midi);
        let len = |s: &State| target(s).and_then(|(_, i)| i.notes()).map_or(0, <[Note]>::len);
        let press = |s: &mut State, key: Key, cmd: bool, shift: bool| on_key(s, &KeyEvent { key, mods: rune_ui::Mods { cmd, ctrl: cmd, shift, ..Default::default() } }, false);
        s.seek(target(&s).unwrap().1.position);
        for enabled in [true, false] {
            assert!(press(&mut s, Key::Text("p".into()), false, false));
            assert!(on_key(&mut s, &KeyEvent { key: Key::Text("p".into()), mods: Default::default() }, true));
            assert_eq!(s.piano.expression.direct, enabled);
            assert!(!s.piano.expression.open);
        }
        assert!(press(&mut s, Key::Up, false, true));
        assert!(press(&mut s, Key::Text("i".into()), false, false));
        assert_eq!((len(&s), target(&s).unwrap().1.notes().unwrap()[0].pitch), (1, 61), "inserted at the pitch cursor");
        assert!(press(&mut s, Key::Command('c'), true, false));
        assert!(press(&mut s, Key::Command('v'), true, false));
        assert_eq!(len(&s), 2);
        s.piano.selected.clear();
        assert!(press(&mut s, Key::Text("s".into()), false, false), "S stays with the notes, with nothing to split");
        s.midi_focus = false;
        assert!(!press(&mut s, Key::Text("s".into()), false, false), "and goes to the arrange once it has focus");
    }

    #[test]
    fn the_roll_zooms_along_time_and_follows_the_cursor() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        let shown = |s: &State| {
            let f = frame(s, target(s).unwrap().1, [1000.0, 200.0]);
            (f.origin, f.beats)
        };
        let all = shown(&s);
        s.zoom_notes(2.0);
        assert!((shown(&s).1 - all.1 / 2.0).abs() < 1e-9);
        for _ in 0..64 {
            s.cursor_by_grid(1.0);
        }
        assert!(shown(&s).0 > all.0, "slid along with the cursor");
        s.zoom_notes(0.01);
        assert_eq!(shown(&s), all, "no further out than the item");
    }

    #[test]
    fn notes_split_at_the_cursor_join_again_and_insert() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.new_midi_item();
        let len = |s: &State| target(s).and_then(|(_, i)| i.notes()).map_or(0, <[Note]>::len);
        s.seek(target(&s).unwrap().1.position);
        s.insert_note();
        assert_eq!(len(&s), 1);
        let start = target(&s).unwrap().1.position;
        let end = s.cursor;
        s.seek((start + end) / 2.0);
        assert!(s.split_notes());
        assert_eq!(len(&s), 2);
        assert!(s.join_notes());
        assert_eq!(len(&s), 1);
        assert!(!s.join_notes(), "one note has nothing to join");
    }

    #[test]
    fn the_pointer_shows_what_dragging_a_note_or_an_item_would_do() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        let item = target(&s).map(|(_, i)| i.clone()).unwrap();
        s.piano.low = 48;
        s.piano.fitted = Some(item.id);
        let t = s.project.tempo.clone();
        let beats = item.note_qn(&t, item.end()) - item.note_qn(&t, item.position);
        let note = item.notes().unwrap()[2];
        let first = s.project.tracks[0].items[0].id;
        let mut rt = window(s);

        let g = rect(&rt, "piano-grid");
        let top = 48.0 + (g[3] / ROW).floor() - 1.0;
        let y = g[1] + (top - note.pitch as f32) * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / beats) as f32 * g[2];
        assert_eq!(at(&mut rt, x(note.start + note.length / 2.0), y), Cursor::Grab, "over a note");
        assert_eq!(at(&mut rt, x(note.start + note.length) - 2.0, y), Cursor::ResizeEw, "over a note's end");
        assert_eq!(at(&mut rt, x(note.start + note.length) + 12.0, y), Cursor::Crosshair, "where a click adds a note");
        assert_eq!(at(&mut rt, g[0] - 20.0, y), Cursor::Pointer, "over the keyboard");

        let i = rect(&rt, &format!("item-{}", first.0));
        let mid = i[1] + i[3] / 2.0;
        assert_eq!(at(&mut rt, i[0] + 2.0, mid), Cursor::ResizeEw, "over an item's start");
        assert_eq!(at(&mut rt, i[0] + i[2] - 2.0, mid), Cursor::ResizeEw, "over an item's end");
        assert_eq!(at(&mut rt, i[0] + i[2] / 2.0, mid), Cursor::Default, "over an item's body");
    }

    #[test]
    fn a_new_note_takes_the_length_and_velocity_of_the_note_last_clicked() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        let item = target(&s).map(|(_, i)| i.clone()).unwrap();
        s.piano.low = 48;
        s.piano.fitted = Some(item.id);
        let t = s.project.tempo.clone();
        let beats = item.note_qn(&t, item.end()) - item.note_qn(&t, item.position);
        let note = item.notes().unwrap()[0];
        assert_ne!(note.velocity, s.piano.velocity);
        let count = item.notes().unwrap().len();
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let top = 48.0 + (g[3] / ROW).floor() - 1.0;
        let y = |pitch: u8| g[1] + (top - pitch as f32) * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / beats) as f32 * g[2];
        let click = |rt: &mut rune_ui::Runtime<State>, px: f32, py: f32, at: f64| {
            rt.pointer_move(px, py);
            rt.frame(at);
            rt.pointer_down(px, py);
            rt.frame(at + 0.02);
            rt.pointer_up(px, py);
            rt.frame(at + 0.04);
        };
        click(&mut rt, x(note.start + note.length / 2.0), y(note.pitch), 0.1);
        click(&mut rt, x(7.5), y(note.pitch - 7), 1.0);
        let mut added = None;
        rt.update(|s, _| added = target(s).and_then(|(_, i)| i.notes().filter(|n| n.len() == count + 1).and_then(|n| n.iter().find(|n| n.pitch == note.pitch - 7 && n.start >= 7.0).copied())));
        let added = added.expect("a note was added");
        assert_eq!((added.length, added.velocity), (note.length, note.velocity));
    }

    #[test]
    fn ctrl_alt_drawing_on_a_note_bends_it_in_place_and_says_by_how_much() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        let item = target(&s).map(|(_, i)| i.clone()).unwrap();
        (s.piano.low, s.piano.fitted) = (48, Some(item.id));
        let t = s.project.tempo.clone();
        let beats = item.note_qn(&t, item.end()) - item.note_qn(&t, item.position);
        let (index, note) = item.notes().unwrap().iter().copied().enumerate().max_by(|a, b| a.1.length.total_cmp(&b.1.length)).unwrap();
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let top = 48.0 + (g[3] / ROW).floor() - 1.0;
        let y = g[1] + (top - note.pitch as f32) * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / beats) as f32 * g[2];
        let (from, to) = (x(note.start + note.length * 0.1), x(note.start + note.length * 0.9));
        let mut clock = 1.0;
        crate::cursor::drag_with(&mut rt, (from, y), (to - from, -2.0 * ROW), crate::cursor::mods(true, true, true), &mut clock);
        let item = target(&rt.state).map(|(_, i)| i.clone()).unwrap();
        let n = item.notes().unwrap()[index];
        assert_eq!((n.start, n.pitch), (note.start, note.pitch), "the note stays put");
        let bend = curve(&item, &n, Expr::Pitch).expect("the note has a pitch curve");
        let top = bend.points.iter().map(|p| p.value).fold(f32::MIN, f32::max);
        assert_eq!(top, 2.0, "two rows up with Shift is two whole semitones");
        assert_eq!(rt.state.history.undo_label(), Some("Draw note pitch"));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("+2 st")), "the bend is written beside it");
        rt.update(|s, _| s.piano.selected = vec![index]);
        rt.update(|s, _| crate::views::menus::pick(s, "notes-clear-pitch", &mut rune_ui::Tx::default()));
        let item = target(&rt.state).map(|(_, i)| i.clone()).unwrap();
        assert!(curve(&item, &item.notes().unwrap()[index], Expr::Pitch).is_none(), "and the note's menu clears it");
    }

    #[test]
    fn bends_read_in_semitones_and_cents_and_notes_warm_with_velocity() {
        assert_eq!(bend_text(2.0), "+2 st");
        assert_eq!(bend_text(-0.35), "−35 c");
        assert_eq!(bend_text(1.5), "+1 st 50 c");
        let warmth = |v: u8| velocity_tone(v).r - velocity_tone(v).b;
        assert!(warmth(1) < warmth(64) && warmth(64) < warmth(127), "quiet notes are cool and loud ones hot");
    }

    fn pitches(s: &State) -> Vec<(f64, u8)> {
        target(s).unwrap().1.notes().unwrap().iter().map(|n| (n.start, n.pitch)).collect()
    }

    #[test]
    fn commands_change_the_selected_notes_and_keep_them_selected() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let mut item = s.item(r).unwrap().clone();
        *item.notes_mut().unwrap() = vec![Note { start: 0.1, length: 1.0, pitch: 60, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }, Note { start: 1.0, length: 1.0, pitch: 64, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }, Note { start: 2.0, length: 1.0, pitch: 67, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }];
        s.set_item("Notes", r, item);
        s.piano.selected = vec![2, 0];
        s.set_key(Some(MusicKey { root: 0, scale: Scale::Major }), true);
        s.transpose_notes(1);
        assert_eq!(pitches(&s), vec![(0.1, 62), (1.0, 64), (2.0, 69)]);
        s.open_quantize();
        s.close_note_tool(true);
        s.select_all_notes();
        assert_eq!(pitches(&s)[0], (0.0, 62));
        s.nudge_notes(-1.0);
        assert_eq!(pitches(&s)[0], (0.0, 62), "nothing moves before the item start");
        s.piano.selected = vec![2];
        s.nudge_notes(-8.0);
        assert_eq!(pitches(&s), vec![(0.0, 62), (0.0, 69), (1.0, 64)]);
        assert_eq!(s.piano.selected, vec![1]);
        s.delete_notes();
        assert_eq!(pitches(&s), vec![(0.0, 62), (1.0, 64)]);
        s.undo();
        assert_eq!(pitches(&s).len(), 3);
    }

    #[test]
    fn muting_notes_keeps_them_and_unmutes_when_all_are_muted() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let mut item = s.item(r).unwrap().clone();
        *item.notes_mut().unwrap() = vec![Note { start: 0.0, length: 1.0, pitch: 60, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 }, Note { start: 1.0, length: 1.0, pitch: 64, velocity: 90, release_velocity: 0, id: 0, muted: true, channel: 0 }];
        s.set_item("Notes", r, item);
        let muted = |s: &State| target(s).unwrap().1.notes().unwrap().iter().map(|n| n.muted).collect::<Vec<_>>();
        s.piano.selected = vec![0, 1];
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::NotesMute);
        assert_eq!(muted(&s), [true, true]);
        s.mute_notes();
        assert_eq!(muted(&s), [false, false], "all muted, they play again");
        assert_eq!(pitches(&s).len(), 2);
    }

    #[test]
    fn the_key_is_saved_with_the_song_and_e_opens_the_selected_item_in_place() {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let key = MusicKey { root: 9, scale: Scale::HarmonicMinor };
        s.set_key(Some(key), true);
        assert_eq!((s.project.key, s.project.key_snap), (Some(key), true));
        assert_eq!(in_key(&s, 67), 68, "G lands on G# in A harmonic minor");
        s.undo();
        assert_eq!(s.project.key, None);
        s.toggle_inline();
        let id = target(&s).unwrap().1.id;
        assert_eq!(s.piano.inline, Some(id));
        s.toggle_inline();
        assert_eq!(s.piano.inline, None);
    }

    fn note(start: f64, pitch: u8, channel: u8) -> Note {
        Note { start, length: 1.0, pitch, velocity: 100, release_velocity: 0, id: 0, muted: false, channel }
    }

    /// A track with a two bar MIDI item holding `notes` and `cc`, open in the piano roll.
    fn with_item(notes: Vec<Note>, cc: Vec<Cc>) -> State {
        let mut s = State::new();
        s.add_track();
        s.new_midi_item();
        let r = s.item.unwrap();
        let mut item = s.item(r).unwrap().clone();
        if let Some((n, c)) = item.midi_mut() {
            (*n, *c) = (notes, cc);
        }
        s.set_item("Notes", r, item);
        s.piano.fitted = None;
        s.fit_piano();
        s
    }

    fn mods(cmd: bool, shift: bool) -> rune_ui::Mods {
        rune_ui::Mods { cmd, ctrl: cmd, shift, ..rune_ui::Mods::default() }
    }

    /// Press at `a`, move to `b` and let go, with `m` held.
    fn drag(rt: &mut rune_ui::Runtime<State>, [ax, ay]: [f32; 2], [bx, by]: [f32; 2], m: rune_ui::Mods, at: f64) {
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
        rt.pointer_move(ax, ay);
        rt.frame(at);
        rt.pointer_down(ax, ay);
        rt.frame(at + 0.02);
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            rt.pointer_move(ax + (bx - ax) * t, ay + (by - ay) * t);
            rt.frame(at + 0.02 + 0.02 * k as f64);
        }
        rt.pointer_up(bx, by);
        rt.frame(at + 0.2);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        rt.frame(at + 0.22);
    }

    fn click(rt: &mut rune_ui::Runtime<State>, p: [f32; 2], m: rune_ui::Mods, at: f64) {
        drag(rt, p, p, m, at);
    }

    fn read<T>(rt: &mut rune_ui::Runtime<State>, f: impl FnOnce(&State) -> T) -> T {
        let mut out = None;
        rt.update(|s, _| out = Some(f(s)));
        out.unwrap()
    }

    #[test]
    fn with_unused_rows_hidden_clicks_and_drags_go_by_the_rows_shown() {
        let mut s = with_item(vec![note(0.0, 60, 0), note(2.0, 64, 0), note(4.0, 67, 0)], Vec::new());
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::NoteRows(RowView::Used));
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let y = |row: usize| g[1] + row as f32 * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / 8.0) as f32 * g[2];

        click(&mut rt, [x(6.5), y(1)], mods(false, false), 0.1);
        let added = read(&mut rt, |s| pitches(s).iter().any(|&(start, p)| p == 64 && start >= 6.0));
        assert!(added, "the second row shown is 64, though 66 and 65 sit between it and the top: {:?}", read(&mut rt, pitches));

        drag(&mut rt, [x(0.5), y(2)], [x(0.5), y(0)], mods(false, false), 1.0);
        let moved = read(&mut rt, pitches);
        assert!(moved.contains(&(0.0, 67)) && !moved.iter().any(|&(_, p)| p == 60 || p == 61 || p == 62), "two rows up from 60 is 67: {moved:?}");

        rt.update(|s, _| s.set_note_rows(RowView::All));
        let g = rect(&rt, "piano-grid");
        let low = read(&mut rt, |s| s.piano.low);
        let top = low as f32 + (g[3] / ROW).floor() - 1.0;
        assert!(top >= 67.0 && (low as f32) <= 64.0, "every row shows again around the notes");
    }

    #[test]
    fn a_looped_items_passes_show_its_notes_and_editing_any_pass_edits_its_source() {
        let mut s = with_item(vec![note(0.0, 60, 0), note(1.0, 64, 0)], Vec::new());
        let r = s.item.unwrap();
        let mut item = s.item(r).unwrap().clone();
        assert!(item.looped, "a new MIDI item loops");
        item.set_midi_length(4.0);
        s.set_item("Loop", r, item);
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::NoteRows(RowView::Used));
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let y = |row: usize| g[1] + row as f32 * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / 8.0) as f32 * g[2];

        drag(&mut rt, [x(4.5), y(1)], [x(6.5), y(1)], mods(false, false), 0.1);
        assert_eq!(read(&mut rt, pitches), [(1.0, 64), (2.0, 60)], "the note dragged in the second pass moves in the source");

        click(&mut rt, [x(7.25), y(0)], mods(false, false), 1.0);
        let notes = read(&mut rt, pitches);
        assert!(notes.len() == 3 && notes.iter().any(|&(start, p)| p == 64 && (3.0..4.0).contains(&start)), "a note added in the second pass goes into the source: {notes:?}");
        assert_eq!(read(&mut rt, |s| target(s).unwrap().1.midi_length()), Some(4.0));
    }

    #[test]
    fn named_rows_show_the_names_and_dragging_a_key_reorders_the_custom_view() {
        let mut s = with_item(vec![note(0.0, 36, 0)], Vec::new());
        let id = s.project.tracks[0].id;
        s.rename_note(id, 38, "Snare");
        s.set_note_rows(RowView::Named);
        let f = frame(&s, target(&s).unwrap().1, [100.0, 200.0]);
        assert_eq!(&f.order[..f.count], &[38, 36], "used and named rows, top down");
        s.set_note_order(id, vec![36, 38, 42]);
        s.set_note_rows(RowView::Custom);
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let y = |row: usize| g[1] + row as f32 * ROW + ROW / 2.0;
        drag(&mut rt, [g[0] - 20.0, y(2)], [g[0] - 20.0, y(0)], mods(false, false), 0.1);
        assert_eq!(read(&mut rt, |s| s.project.tracks[0].note_order.clone()), vec![38, 42, 36], "36 dragged from the bottom to the top");
        rt.update(|s, _| s.undo());
        assert_eq!(read(&mut rt, |s| s.project.tracks[0].note_order.clone()), vec![36, 38, 42]);
    }

    #[test]
    fn a_note_renamed_on_its_channel_keeps_that_name_to_that_channel() {
        let mut s = with_item(vec![note(0.0, 38, 9), note(2.0, 40, 0)], Vec::new());
        s.piano.low = 30;
        let id = s.project.tracks[0].id;
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let low = read(&mut rt, |s| s.piano.low);
        let top = low as f32 + (g[3] / ROW).floor() - 1.0;
        click(&mut rt, [g[0] + g[2] / 16.0, g[1] + (top - 38.0) * ROW + ROW / 2.0], mods(false, false), 0.1);
        assert_eq!(read(&mut rt, |s| s.piano.channel), 9, "clicking a note takes its channel");
        let ask = |rt: &mut rune_ui::Runtime<State>, cmd, name: &str| {
            rt.update(|s, _| {
                crate::views::menus::run(s, cmd);
                s.ask.as_mut().unwrap().edit = rune_ui::TextEdit::new(name);
                s.confirm_ask();
            })
        };
        ask(&mut rt, crate::views::menus::Cmd::NoteRenameChannel, "Snare 10");
        let names = read(&mut rt, |s| s.project.tracks[0].note_names.clone());
        use daw_core::note_names::name_of;
        assert_eq!((name_of(&names, 9, 38), name_of(&names, 0, 38)), (Some("Snare 10"), None));
        ask(&mut rt, crate::views::menus::Cmd::NoteRename, "Snare");
        let shown = |rt: &mut rune_ui::Runtime<State>, ch: u8| {
            rt.update(|s, _| s.piano.channel = ch);
            read(rt, |s| super::super::midi_extras::row_names(s, id, [(0usize, 38u8)].into_iter()))
        };
        assert_eq!(shown(&mut rt, 9), vec![(0, "10:Snare 10".to_string())], "where a channel's name differs it says which channel");
        assert_eq!(shown(&mut rt, 0), vec![(0, "Snare".to_string())]);
    }

    fn right_button_drag(rt: &mut rune_ui::Runtime<State>, [ax, ay]: [f32; 2], [bx, by]: [f32; 2], m: rune_ui::Mods, at: f64) {
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(m));
        rt.pointer_move(ax, ay);
        rt.frame(at);
        rt.secondary_down(ax, ay);
        rt.frame(at + 0.02);
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            rt.pointer_move(ax + (bx - ax) * t, ay + (by - ay) * t);
            rt.frame(at + 0.02 + 0.02 * k as f64);
        }
        rt.secondary_up(bx, by);
        rt.frame(at + 0.2);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        rt.frame(at + 0.22);
    }
    fn double(rt: &mut rune_ui::Runtime<State>, [x, y]: [f32; 2], at: f64) {
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        rt.pointer_move(x, y);
        rt.frame(at);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(at + 0.1);
    }

    #[test]
    fn cc_lanes_take_rpp_mouse_modifiers() {
        use daw_core::curve::Shape as Curve;
        let point = |beat: f64, value: u8, shape: Curve| Cc { beat, controller: 1, value, shape, ..Cc::default() };
        let cc = vec![point(0.0, 20, Curve::Linear), point(2.0, 40, Curve::Square), point(4.0, 60, Curve::Slow), point(6.0, 80, Curve::FastEnd)];
        let mut s = with_item(vec![note(0.0, 60, 0)], cc);
        s.piano.lane = Lane::Cc(1);
        s.grid.div = 4;
        let mut rt = window(s);
        let c = rect(&rt, "piano-cc");
        let at = |beat: f64, value: u8| [c[0] + (beat / 8.0) as f32 * c[2], c[1] + cc_y(value, c[3])];
        let (top, bottom) = (c[1] + 2.0, c[1] + c[3] - 2.0);
        let picked = |rt: &mut rune_ui::Runtime<State>| {
            let mut p = read(rt, |s| s.piano.cc_selected.clone());
            p.sort();
            p
        };
        let points = |rt: &mut rune_ui::Runtime<State>| read(rt, |s| target(s).unwrap().1.cc().to_vec());
        let plain = rune_ui::Mods::default();
        let alt = rune_ui::Mods { alt: true, ..plain };

        click(&mut rt, at(2.0, 40), plain, 0.1);
        assert_eq!(picked(&mut rt), vec![1]);
        right_button_drag(&mut rt, [at(1.0, 0)[0], top], [at(5.0, 0)[0], bottom], plain, 0.5);
        assert_eq!(picked(&mut rt), vec![1, 2], "a right drag picks the points in its box");
        right_button_drag(&mut rt, [at(5.0, 0)[0], top], [at(7.0, 0)[0], bottom], mods(false, true), 1.0);
        assert_eq!(picked(&mut rt), vec![1, 2, 3], "Shift adds them");
        right_button_drag(&mut rt, [at(1.5, 0)[0], top], [at(2.5, 0)[0], bottom], mods(true, false), 1.5);
        assert_eq!(picked(&mut rt), vec![2, 3], "Ctrl turns them over");
        right_button_drag(&mut rt, [at(1.5, 0)[0], top], [at(2.5, 0)[0], bottom], mods(true, false), 2.0);
        assert_eq!(points(&mut rt).len(), 4, "picking draws nothing");

        let [x, y] = at(4.0, 60);
        let up = (c[3] - 8.0) * 10.0 / 127.0;
        drag(&mut rt, [x, y], [x + c[2] / 8.0, y - up], plain, 2.5);
        let moved: Vec<(f64, u8, Curve)> = points(&mut rt).iter().map(|c| (c.beat, c.value, c.shape)).collect();
        assert_eq!(moved, vec![(0.0, 20, Curve::Linear), (3.0, 50, Curve::Square), (5.0, 70, Curve::Slow), (7.0, 90, Curve::FastEnd)], "the picked points move a beat later and ten higher, shapes and all");
        assert_eq!(picked(&mut rt).len(), 3, "they stay picked");
        rt.update(|s, _| s.undo());

        rt.update(|s, _| {
            crate::views::menus::run(s, crate::views::menus::Cmd::CcDelete);
        });
        assert_eq!(points(&mut rt).iter().map(|c| c.beat).collect::<Vec<_>>(), vec![0.0]);
        rt.update(|s, _| s.undo());
        rt.update(|s, _| {
            crate::views::menus::run(s, crate::views::menus::Cmd::CcSelectAll);
        });
        assert_eq!(picked(&mut rt), vec![0, 1, 2, 3]);
        click(&mut rt, [at(7.5, 0)[0], top], plain, 3.0);
        assert_eq!(points(&mut rt).len(), 4, "a press on empty space edits the picked points rather than drawing");

        click(&mut rt, at(6.0, 80), alt, 3.5);
        assert_eq!(points(&mut rt).len(), 3, "Alt click deletes a point");
        rt.update(|s, _| s.undo());

        double(&mut rt, at(4.0, 60), 4.0);
        assert_eq!(points(&mut rt)[2].value, 0, "a double click resets a point");
        rt.update(|s, _| s.undo());

        click(&mut rt, at(5.0, 100), mods(false, true), 4.5);
        assert!(points(&mut rt).iter().any(|c| c.beat == 5.0 && c.value > 90), "Shift click inserts a point on the grid");
        rt.update(|s, _| s.undo());

        let [x, y] = at(1.0, 30);
        drag(&mut rt, [x, y], [x, y - up], plain, 5.0);
        let values: Vec<u8> = points(&mut rt).iter().map(|c| c.value).collect();
        assert_eq!(values, vec![30, 50, 60, 80], "dragging a segment moves both its ends");
        rt.update(|s, _| s.undo());

        let [x, y] = at(5.0, 70);
        drag(&mut rt, [x, y], [x, y + 20.0], alt, 5.5);
        let p = points(&mut rt)[2];
        assert!(p.shape == Curve::Bezier && p.tension != 0.0, "Alt drag on a segment bends it: {p:?}");
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(alt));
        rt.frame(6.2);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(6.3);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(plain));
        rt.frame(6.4);
        assert_eq!(points(&mut rt)[2].tension, 0.0, "Alt double click resets its curvature");
        rt.update(|s, _| {
            s.undo();
            s.undo();
        });

        drag(&mut rt, at(0.5, 100), at(3.5, 100), mods(true, false), 7.0);
        let drawn = points(&mut rt);
        assert!(picked(&mut rt).is_empty() && drawn.iter().any(|c| c.beat == 1.0 && c.value > 90), "Ctrl drag draws, ignoring the pick: {drawn:?}");
        rt.update(|s, _| s.undo());

        drag(&mut rt, at(1.0, 0), at(3.0, 127), mods(true, true), 7.5);
        let ramp: Vec<(f64, u8)> = points(&mut rt).iter().filter(|c| (1.0..=3.0).contains(&c.beat)).map(|c| (c.beat, c.value)).collect();
        assert!(ramp.len() == 3 && (55..=72).contains(&ramp[1].1), "Ctrl Shift drag ramps a line: {ramp:?}");
    }

    #[test]
    fn notes_paint_and_right_drags_take_rpp_mouse_modifiers() {
        let mut s = with_item(vec![note(0.0, 60, 0), note(2.0, 64, 0), note(4.0, 67, 0)], Vec::new());
        s.grid.div = 4;
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let p = |rt: &mut rune_ui::Runtime<State>, beat: f64, pitch: u8| {
            read(rt, |s| {
                let f = frame_in(s, target(s).unwrap().1, [g[2], g[3]], Roll::Dock);
                [g[0] + f.x(beat), g[1] + f.y(pitch) + f.row / 2.0]
            })
        };
        let all = |rt: &mut rune_ui::Runtime<State>| read(rt, |s| target(s).unwrap().1.notes().unwrap().iter().map(|n| (n.start, n.pitch)).collect::<Vec<_>>());
        let added = |rt: &mut rune_ui::Runtime<State>| {
            let mut n: Vec<(f64, u8)> = all(rt).into_iter().filter(|n| ![(0.0, 60), (2.0, 64), (4.0, 67)].contains(n)).collect();
            n.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            n
        };
        let plain = rune_ui::Mods::default();
        let ctrl_alt = rune_ui::Mods { alt: true, ..mods(true, false) };

        let (a, b) = (p(&mut rt, 0.5, 61), p(&mut rt, 3.5, 64));
        drag(&mut rt, a, b, ctrl_alt, 0.1);
        assert_eq!(added(&mut rt), vec![(0.0, 61), (1.0, 62), (2.0, 63), (3.0, 64)], "Ctrl Alt drag paints a straight line of notes");
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 4, "and selects them");
        rt.update(|s, _| s.undo());
        assert!(added(&mut rt).is_empty(), "in one step");

        let (a, b) = (p(&mut rt, 0.5, 66), p(&mut rt, 2.6, 66));
        drag(&mut rt, a, b, rune_ui::Mods { alt: true, shift: true, ..plain }, 0.5);
        assert_eq!(added(&mut rt), vec![(0.5, 66), (1.5, 66), (2.5, 66)], "Alt Shift paints from where it's pressed, ignoring snap");
        rt.update(|s, _| s.undo());

        let (a, b) = (p(&mut rt, 1.5, 62), p(&mut rt, 1.5, 65));
        drag(&mut rt, a, b, rune_ui::Mods { shift: true, ..ctrl_alt }, 1.0);
        let chord = added(&mut rt);
        assert!(chord.len() >= 2 && chord.iter().all(|n| n.0 == 1.0), "Ctrl Alt Shift paints chords: {chord:?}");
        rt.update(|s, _| s.undo());

        let a = p(&mut rt, 0.5, 60);
        click(&mut rt, a, plain, 1.5);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 1);
        let (a, b) = (p(&mut rt, 1.5, 68), p(&mut rt, 4.5, 63));
        right_button_drag(&mut rt, a, b, plain, 2.0);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 2, "a right drag selects the notes in its box instead");
        let (a, b) = (p(&mut rt, 0.2, 61), p(&mut rt, 0.8, 59));
        right_button_drag(&mut rt, a, b, mods(false, true), 2.5);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 3, "Shift adds to them");
        right_button_drag(&mut rt, a, b, mods(true, false), 3.0);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 2, "Ctrl turns them over");
        right_button_drag(&mut rt, a, b, rune_ui::Mods { alt: true, ..plain }, 3.5);
        assert!(read(&mut rt, |s| s.selection.is_some() && s.piano.selected.len() == 1), "Alt sets the time selection too");
        let (a, b) = (p(&mut rt, 2.5, 64), p(&mut rt, 4.5, 67));
        right_button_drag(&mut rt, a, b, ctrl_alt, 4.0);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 3, "Ctrl Alt selects the notes it touches");
        assert_eq!(all(&mut rt).len(), 3, "and none of it edits the notes");
    }

    #[test]
    fn the_lyrics_window_reads_and_writes_a_measure_a_line() {
        let s = with_item(vec![note(0.0, 60, 0), note(2.0, 62, 0), note(4.0, 64, 0), note(5.0, 64, 0)], Vec::new());
        let mut rt = window(s);
        rt.update(|s, _| {
            crate::views::menus::run(s, crate::views::menus::Cmd::LyricsEdit);
        });
        assert_eq!(read(&mut rt, |s| s.lyrics_editor.as_ref().map(|d| d.edit.text.clone())).as_deref(), Some("
"), "an empty line for each measure with notes");
        rt.update(|s, _| s.lyrics_editor.as_mut().unwrap().edit = rune_ui::TextEdit::new("Hel-lo
wide world"));
        rt.frame(0.1);
        let ok = rect(&rt, "lyrics-confirm");
        click(&mut rt, [ok[0] + ok[2] / 2.0, ok[1] + ok[3] / 2.0], mods(false, false), 0.2);
        assert!(read(&mut rt, |s| s.lyrics_editor.is_none()));
        let words: Vec<String> = read(&mut rt, |s| target(s).unwrap().1.text().iter().map(|e| e.text.clone()).collect());
        assert_eq!(words.len(), 4, "a syllable on each note: {words:?}");
        rt.update(|s, _| {
            crate::views::menus::run(s, crate::views::menus::Cmd::LyricsEdit);
        });
        assert_eq!(read(&mut rt, |s| s.lyrics_editor.as_ref().map(|d| d.edit.text.clone())).as_deref(), Some("Hel-lo
wide world"), "it reads back as it was written");
        rt.update(|s, _| {
            s.lyrics_editor = None;
            s.undo();
        });
        assert!(read(&mut rt, |s| target(s).unwrap().1.text().is_empty()), "one undo step takes them all away");
    }

    #[test]
    fn ctrl_drag_shows_the_source_and_the_copy_before_release() {
        for snap in [false, true] { check_copy_preview(snap); }
    }

    fn check_copy_preview(snap: bool) {
        let mut s = with_item(vec![note(2.0, 64, 0)], Vec::new());
        s.snap = snap;
        s.set_note_rows(RowView::Used);
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let y = g[1] + ROW / 2.0;
        let x = |beat: f32| g[0] + beat / 8.0 * g[2];
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(mods(true, false)));
        rt.pointer_move(x(2.5), y);
        rt.pointer_down(x(2.5), y);
        rt.frame(0.1);
        rt.pointer_move(x(5.56), y);
        rt.frame(0.2);
        let expected = read(&mut rt, |s| {
            let (r, item) = target(s).unwrap();
            let (shown, selected) = preview(s, r, item);
            assert_eq!(selected, [false, true]);
            assert_eq!(shown[0].start, 2.0);
            assert!((shown[1].start - if snap { 5.0 } else { 5.06 }).abs() < 0.01);
            shown[1].start
        });
        rt.pointer_up(x(5.56), y);
        rt.frame(0.3);
        assert_eq!(read(&mut rt, pitches), [(2.0, 64), (expected, 64)]);
    }

    #[test]
    fn rounded_bends_keep_their_pitch_and_leave_a_gap_between_notes() {
        for span in [3., 8., 64., 200.] {
            let (width, inset) = bend_outline(0., span, 11.);
            let [start, y0] = inset([0., 187.]);
            let [end, y1] = inset([span, 0.]);
            assert_eq!((y0, y1), (187., 0.));
            assert!(start < end && start >= width / 2. && end + width / 2. <= span);
            assert_eq!(inset([span / 2., 90.]), [span / 2., 90.]);
        }
    }

    #[test]
    fn steep_bends_keep_a_full_width_hit_target() {
        let center = |x: f32| 240. - x * 17.;
        let hit = |x| touches_bend([x, 70.], 6., bend_samples(0., 20., center));
        assert!(hit(15.));
        assert!(!hit(17.));
    }

    #[test]
    fn velocity_readout_only_appears_during_an_edit() {
        let mut rt = window(with_item(vec![note(0., 60, 0)], Vec::new()));
        let (x, y) = crate::cursor::middle(&rt, "piano-vel");
        let visible = |rt: &rune_ui::Runtime<State>| rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|s| s.starts_with("Velocity ")));
        rt.pointer_move(x, y);
        rt.frame(0.3);
        assert!(!visible(&rt));
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 8.);
        rt.frame(0.4);
        assert!(visible(&rt));
        rt.pointer_up(x, y + 8.);
        rt.frame(0.5);
        assert!(!visible(&rt));
    }

    #[test]
    fn reveal_both_piano_scrollbars_on_hover_and_keep_them_while_dragging_outside() {
        let mut s = with_item(Vec::new(), Vec::new());
        s.zoom_notes(2.0);
        let mut rt = window(s);
        let grid = rect(&rt, "piano-grid");
        let check = |rt: &rune_ui::Runtime<State>, shown: bool| {
            let elements = rt.elements();
            for key in ["piano-down", "piano-across"] {
                let bar = elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
                assert_eq!(bar.opacity > 0.5, shown, "{key} opacity {}", bar.opacity);
            }
            assert_eq!(rect(rt, "piano-grid"), grid);
        };
        check(&rt, false);
        rt.pointer_move(grid[0] + 20., grid[1] + 20.);
        rt.frame(0.1);
        rt.frame(0.6);
        check(&rt, true);
        let (x, y) = crate::cursor::middle(&rt, "piano-down");
        rt.pointer_down(x, y);
        rt.pointer_move(x, 10.);
        rt.frame(0.7);
        rt.frame(1.2);
        check(&rt, true);
        rt.pointer_up(x, 10.);
        rt.frame(1.3);
        rt.frame(1.8);
        check(&rt, false);
    }

    #[test]
    fn scroll_the_whole_keyboard_and_the_zoomed_roll() {
        let mut s = with_item(Vec::new(), Vec::new());
        s.zoom_notes(2.0);
        let mut rt = window(s);
        let [x, y, w, h] = rect(&rt, "piano-grid");
        let [a, b, c, d] = rect(&rt, "piano-down");
        assert!((a - x - w).abs() < 1.0 && (d - h).abs() < 1.0);
        let u = a + c / 2.0;
        drag(&mut rt, [u, b + 1.0], [u, b], mods(false, false), 0.1);
        assert_eq!(read(&mut rt, |s| s.piano.low as usize), 128 - (h / ROW).floor() as usize);
        rt.wheel_event(WheelEvent::new(0.0, -60.0).at(x - 5.0, y + 5.0).notch(true));
        rt.frame(0.6);
        assert!(read(&mut rt, |s| s.piano.low as usize) < 128 - (h / ROW).floor() as usize);
        drag(&mut rt, [u, b + d - 2.0], [u, b + d], mods(false, false), 1.0);
        assert_eq!(read(&mut rt, |s| s.piano.low), 0);
        let [a, b, c, d] = rect(&rt, "piano-across");
        let v = b + d / 2.0;
        drag(&mut rt, [a + c / 4.0, v], [a + 0.9 * c, v], mods(false, false), 2.0);
        assert_eq!(read(&mut rt, |s| s.piano.scroll), 4.0);
    }

    #[test]
    fn notes_and_the_roll_take_rpp_mouse_modifiers() {
        let mut s = with_item(vec![note(0.0, 60, 0), note(2.0, 64, 0), note(4.0, 67, 0)], Vec::new());
        s.snap = false;
        crate::views::menus::run(&mut s, crate::views::menus::Cmd::NoteRows(RowView::Used));
        let mut rt = window(s);
        let g = rect(&rt, "piano-grid");
        let y = |row: usize| g[1] + row as f32 * ROW + ROW / 2.0;
        let x = |beat: f64| g[0] + (beat / 8.0) as f32 * g[2];
        let all = |rt: &mut rune_ui::Runtime<State>| read(rt, |s| target(s).unwrap().1.notes().unwrap().to_vec());
        let ctrl = mods(true, false);
        let alt = rune_ui::Mods { alt: true, ..Default::default() };

        drag(&mut rt, [x(2.5), y(1)], [x(5.5), y(1)], ctrl, 0.1);
        let n = all(&mut rt);
        assert!(n.len() == 4 && n.iter().filter(|n| n.pitch == 64).count() == 2, "Ctrl drag copies a note: {n:?}");
        rt.update(|s, _| s.undo());

        drag(&mut rt, [x(2.5), y(1)], [x(2.5), y(1) - 40.0], alt, 1.0);
        let v = all(&mut rt).iter().find(|n| n.pitch == 64).unwrap().velocity;
        assert!(v > 100 && all(&mut rt).len() == 3, "Alt drag changes its velocity: {v}");

        click(&mut rt, [x(4.5), y(0)], alt, 2.0);
        assert!(read(&mut rt, |s| s.cursor) > 0.0, "Alt click selects it and moves the edit cursor");
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 1);

        click(&mut rt, [x(7.0), y(2)], alt, 3.0);
        assert!(read(&mut rt, |s| s.piano.selected.is_empty()) && all(&mut rt).len() == 3, "Alt click in empty space deselects and adds nothing");

        drag(&mut rt, [x(1.5), y(2)], [x(0.2), y(2)], alt, 4.0);
        assert!(!all(&mut rt).iter().any(|n| n.pitch == 60), "Alt drag erases what it passes");
        rt.update(|s, _| s.undo());
        assert!(all(&mut rt).iter().any(|n| n.pitch == 60), "in one step");

        drag(&mut rt, [x(1.5), y(0) - 4.0], [x(4.6), y(1) + 4.0], mods(true, true), 5.0);
        assert_eq!(read(&mut rt, |s| s.piano.selected.len()), 2, "Ctrl Shift drags a box to select");

        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        for _ in 0..2 {
            rt.pointer_down(x(4.5), y(0));
            rt.pointer_up(x(4.5), y(0));
        }
        rt.frame(6.0);
        assert!(!all(&mut rt).iter().any(|n| n.pitch == 67), "a double click erases a note");
    }

    #[test]
    fn the_cc_lane_menu_nudges_renames_and_draws_an_lfo() {
        use crate::views::menus::{Cmd, run};
        let point = |beat: f64, value: u8| Cc { beat, controller: 1, value, ..Cc::default() };
        let mut s = with_item(Vec::new(), vec![point(1.0, 20), point(2.0, 126), point(3.0, 60)]);
        s.piano.lane = Lane::Cc(1);
        s.grid.div = 4;
        let id = s.project.tracks[0].id;
        let mut rt = window(s);
        let points = |rt: &mut rune_ui::Runtime<State>| read(rt, |s| target(s).unwrap().1.cc().iter().map(|c| (c.beat, c.value)).collect::<Vec<_>>());
        rt.update(|s, _| s.piano.cc_selected = vec![0, 1]);

        rt.update(|s, _| {
            run(s, Cmd::CcMoveGrid(1));
        });
        assert_eq!(points(&mut rt), [(2.0, 20), (3.0, 126), (3.0, 60)], "moved a grid step, still in order");
        let picked = read(&mut rt, |s| s.piano.cc_selected.clone());
        rt.update(|s, _| {
            run(s, Cmd::CcValue(1));
            run(s, Cmd::CcValue(1));
        });
        let after: Vec<u8> = read(&mut rt, |s| picked.iter().map(|&i| target(s).unwrap().1.cc()[i].value).collect());
        assert_eq!(after, [22, 127], "a little bit is one step, stopping at the top");
        let pixel = read(&mut rt, |s| s.piano_pixel());
        assert!(pixel > 0.0 && pixel < 0.1, "{pixel}");
        rt.update(|s, _| {
            run(s, Cmd::CcNudge(-1));
        });
        assert!((points(&mut rt)[0].0 - (2.0 - pixel)).abs() < 1e-9, "a nudge is one pixel");
        rt.update(|s, _| {
            s.undo();
            s.undo();
            s.undo();
            s.undo();
        });
        assert_eq!(points(&mut rt), [(1.0, 20), (2.0, 126), (3.0, 60)], "each is an undo step");

        rt.update(|s, _| {
            run(s, Cmd::CcRenameLane);
            s.ask.as_mut().unwrap().edit = rune_ui::TextEdit::new("Vibrato");
            s.confirm_ask();
        });
        assert_eq!(read(&mut rt, |s| lane_label(s, id)), "Vibrato", "the lane shows the controller's name on the track");
        let names = read(&mut rt, |s| s.project.tracks[0].note_names.clone());
        assert_eq!(daw_core::note_names::cc_name_of(&names, 5, 1), Some("Vibrato"), "on every channel");

        rt.update(|s, _| {
            let (a, b) = { let i = target(s).unwrap().1; (i.position, i.end()) };
            s.selection = Some((a, a + (b - a) / 4.0));
            run(s, Cmd::CcLfo);
        });
        assert!(read(&mut rt, |s| s.cc_lfo.is_some()), "LFO… opens its window");
        rt.frame(1.0);
        let (from, to) = read(&mut rt, |s| s.cc_lfo_span(s.cc_lfo.as_ref().unwrap().item, false).unwrap());
        let drawn = points(&mut rt);
        assert!(drawn.iter().filter(|p| p.0 >= from && p.0 <= to).count() > 4 && drawn.contains(&(3.0, 60)), "it draws across the time selection, leaving the rest: {drawn:?}");
        rt.update(|s, _| s.change_cc_lfo(|l| l.shape = daw_core::cc_lfo::LfoShape::Square));
        let square = points(&mut rt);
        assert_ne!(square, drawn, "changing it draws again");
        let depth = read(&mut rt, |s| s.history.depth());
        rt.update(|s, _| s.cc_lfo_cancel());
        assert_eq!(points(&mut rt), [(1.0, 20), (2.0, 126), (3.0, 60)], "Cancel takes it back");
        rt.update(|s, _| {
            run(s, Cmd::CcLfo);
            s.cc_lfo_ok();
        });
        assert!(read(&mut rt, |s| s.history.depth()) < depth, "OK keeps it as one step");
        assert_ne!(points(&mut rt), [(1.0, 20), (2.0, 126), (3.0, 60)]);
        assert_eq!(read(&mut rt, |s| s.last_lfo.map(|l| l.shape)), Some(daw_core::cc_lfo::LfoShape::Square), "it opens with the wave last drawn");
    }
}
