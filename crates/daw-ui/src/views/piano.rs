//! The piano roll for the selected MIDI item: click to add a note and drag to stretch it, drag
//! notes to move them, drag their right edge to resize, right click to delete. The strip
//! underneath sets velocities.

use crate::app::{Dock, State};
use crate::kit::{empty_state, icon, text_button};
use crate::media::ItemRef;
use crate::theme::*;
use daw_core::{Item, Note, note_name};
use rune_ui::{Drag, El, Phase, Shape, WheelEvent, canvas, col, el, row, text};

pub const KEYS_W: f32 = 52.0;
pub const ROW: f32 = 11.0;
pub const VEL_H: f32 = 46.0;
const EDGE: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteMode {
    Move,
    Resize,
    Velocity,
}

#[derive(Clone, Debug)]
pub struct NoteDrag {
    pub item: ItemRef,
    pub index: usize,
    pub mode: NoteMode,
    pub original: Note,
    pub notes: Vec<Note>,
    pub sounding: Option<u8>,
    pub label: &'static str,
}

#[derive(Clone, Debug)]
pub struct Piano {
    /// The lowest pitch in view.
    pub low: u8,
    pub drag: Option<NoteDrag>,
    pub velocity: u8,
    /// A key on the keyboard held down to audition.
    pub key: Option<u8>,
    /// The item the view was last fitted to.
    pub fitted: Option<daw_core::ItemId>,
}

impl Default for Piano {
    fn default() -> Self {
        Piano { low: 48, drag: None, velocity: 100, key: None, fitted: None }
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
    top: u8,
    rows: usize,
    /// Timeline beats at the source's start, for snapping to the arrange grid.
    anchor: f64,
}

fn frame(s: &State, item: &Item, [w, h]: [f32; 2]) -> Frame {
    let beat = s.project.tempo.beat_secs();
    let beats = (item.length / beat).max(1e-6);
    let rows = ((h / ROW).floor() as usize).max(1);
    let top = (s.piano.low as usize + rows - 1).min(127) as u8;
    Frame { origin: item.offset / beat, beats, per_beat: w / beats as f32, top, rows, anchor: (item.position - item.offset) / beat }
}

impl Frame {
    fn x(&self, beat: f64) -> f32 {
        ((beat - self.origin) as f32) * self.per_beat
    }

    fn y(&self, pitch: u8) -> f32 {
        (self.top as f32 - pitch as f32) * ROW
    }

    fn beat_at(&self, x: f32) -> f64 {
        self.origin + (x / self.per_beat) as f64
    }

    fn pitch_at(&self, y: f32) -> u8 {
        (self.top as i32 - (y / ROW).floor() as i32).clamp(0, 127) as u8
    }
}

fn step(s: &State) -> f64 {
    4.0 / s.grid.max(1) as f64
}

fn snap(s: &State, f: &Frame, beat: f64) -> f64 {
    let step = step(s);
    ((f.anchor + beat) / step).round() * step - f.anchor
}

fn snap_down(s: &State, f: &Frame, beat: f64) -> f64 {
    let step = step(s);
    ((f.anchor + beat) / step).floor() * step - f.anchor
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

fn hit(f: &Frame, notes: &[Note], x: f32, y: f32) -> Option<(usize, bool)> {
    let pitch = f.pitch_at(y);
    notes.iter().enumerate().rev().find_map(|(i, n)| {
        let (x0, x1) = (f.x(n.start), f.x(n.start + n.length));
        (n.pitch == pitch && x >= x0 && x <= x1.max(x0 + 3.0)).then_some((i, x >= x1 - EDGE.min((x1 - x0) / 3.0)))
    })
}

fn sound(s: &State, r: ItemRef, pitch: Option<u8>, velocity: u8) {
    if let (Some(e), Some(p)) = (s.engine.as_ref(), pitch) {
        e.send_midi(r.track, if velocity > 0 { [0x90, p, velocity] } else { [0x80, p, 0] });
    }
}

fn grid_drag(s: &mut State, d: &mut Drag) {
    let Some((r, item)) = target(s).map(|(r, i)| (r, i.clone())) else { return };
    let f = frame(s, &item, [d.w, d.h]);
    match d.phase {
        Phase::Down => {
            let list = item.notes().unwrap_or(&[]).to_vec();
            let (x, y) = (d.start_x, d.start_y);
            let (drag, created) = match hit(&f, &list, x, y) {
                Some((index, edge)) => (NoteDrag { item: r, index, mode: if edge { NoteMode::Resize } else { NoteMode::Move }, original: list[index], notes: list, sounding: None, label: if edge { "Resize note" } else { "Move note" } }, false),
                None => {
                    let start = snap_down(s, &f, f.beat_at(x)).max(0.0);
                    let note = Note { start, length: step(s), pitch: f.pitch_at(y), velocity: s.piano.velocity };
                    let mut list = list;
                    list.push(note);
                    (NoteDrag { item: r, index: list.len() - 1, mode: NoteMode::Resize, original: note, notes: list, sounding: None, label: "Add note" }, true)
                }
            };
            let pitch = drag.notes[drag.index].pitch;
            let velocity = drag.notes[drag.index].velocity;
            if created || drag.mode == NoteMode::Move {
                sound(s, r, Some(pitch), velocity);
            }
            s.piano.drag = Some(NoteDrag { sounding: (created || drag.mode == NoteMode::Move).then_some(pitch), ..drag });
        }
        Phase::Move => {
            let step = step(s);
            let Some(mut drag) = s.piano.drag.take() else { return };
            let o = drag.original;
            let moved = (d.dx / f.per_beat) as f64;
            let mut note = o;
            match drag.mode {
                NoteMode::Move => {
                    note.start = snap(s, &f, o.start + moved).max(0.0);
                    note.pitch = (o.pitch as i32 - (d.dy / ROW).round() as i32).clamp(0, 127) as u8;
                }
                NoteMode::Resize => note.length = (snap(s, &f, o.start + o.length + moved) - o.start).max(step),
                NoteMode::Velocity => {}
            }
            if let Some(n) = drag.notes.get_mut(drag.index) {
                *n = note;
            }
            if drag.sounding.is_some_and(|p| p != note.pitch) {
                sound(s, r, drag.sounding, 0);
                sound(s, r, Some(note.pitch), note.velocity);
                drag.sounding = Some(note.pitch);
            }
            s.piano.drag = Some(drag);
        }
        Phase::Up => finish(s, d.cancelled()),
    }
}

fn finish(s: &mut State, cancelled: bool) {
    let Some(drag) = s.piano.drag.take() else { return };
    sound(s, drag.item, drag.sounding, 0);
    if cancelled {
        return;
    }
    if let Some(mut item) = s.item(drag.item).cloned() {
        if let Some(n) = drag.notes.get(drag.index) {
            s.piano.velocity = n.velocity;
        }
        if let Some(list) = item.notes_mut() {
            *list = drag.notes;
            list.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        }
        s.set_item(drag.label, drag.item, item);
    }
}

fn delete_at(s: &mut State, x: f32, y: f32, size: [f32; 2]) {
    let Some((r, item)) = target(s).map(|(r, i)| (r, i.clone())) else { return };
    let f = frame(s, &item, size);
    let Some((index, _)) = hit(&f, item.notes().unwrap_or(&[]), x, y) else { return };
    let mut item = item;
    if let Some(list) = item.notes_mut() {
        list.remove(index);
    }
    s.set_item("Delete note", r, item);
}

fn velocity_drag(s: &mut State, d: &mut Drag) {
    let Some((r, item)) = target(s).map(|(r, i)| (r, i.clone())) else { return };
    let f = frame(s, &item, [d.w, 1.0]);
    let level = |y: f32| ((1.0 - (y - 4.0) / (d.h - 8.0)).clamp(0.0, 1.0) * 126.0 + 1.0).round() as u8;
    match d.phase {
        Phase::Down => {
            let list = item.notes().unwrap_or(&[]).to_vec();
            let x = d.start_x;
            let Some(index) = list.iter().enumerate().filter(|(_, n)| f.x(n.start) <= x + 4.0).max_by(|a, b| a.1.start.total_cmp(&b.1.start)).map(|(i, _)| i) else { return };
            let mut notes = list.clone();
            notes[index].velocity = level(d.start_y);
            s.piano.drag = Some(NoteDrag { item: r, index, mode: NoteMode::Velocity, original: list[index], notes, sounding: None, label: "Velocity" });
        }
        Phase::Move => {
            if let Some(drag) = s.piano.drag.as_mut()
                && let Some(n) = drag.notes.get_mut(drag.index)
            {
                n.velocity = level(d.y);
            }
        }
        Phase::Up => finish(s, d.cancelled()),
    }
}

fn keys_drag(s: &mut State, d: &mut Drag) {
    let Some((r, item)) = target(s).map(|(r, i)| (r, i.clone())) else { return };
    let f = frame(s, &item, [1.0, d.h]);
    match d.phase {
        Phase::Down | Phase::Move => {
            let pitch = f.pitch_at(d.y);
            if s.piano.key != Some(pitch) {
                sound(s, r, s.piano.key, 0);
                sound(s, r, Some(pitch), s.piano.velocity);
                s.piano.key = Some(pitch);
            }
        }
        Phase::Up => {
            let key = s.piano.key.take();
            sound(s, r, key, 0);
        }
    }
}

fn scroll(s: &mut State, e: WheelEvent) -> bool {
    let rows = if e.dy.abs() > 0.0 { (e.dy / ROW).round() as i32 } else { 0 };
    let rows = if rows == 0 && e.dy != 0.0 { e.dy.signum() as i32 } else { rows };
    let low = (s.piano.low as i32 + rows).clamp(0, 100);
    s.piano.low = low as u8;
    true
}

fn roll(s: &State, item: &Item, notes: &[Note], color: rune_ui::Color, [w, h]: [f32; 2]) -> Shape {
    let f = frame(s, item, [w, h]);
    let mut sh = Shape::new();
    for k in 0..f.rows {
        let pitch = f.top as i32 - k as i32;
        if pitch < 0 {
            break;
        }
        let y = k as f32 * ROW;
        let p = pitch as u8;
        if black(p) {
            sh = sh.rect([0.0, y, w, ROW], white(0.018));
        }
        if p.is_multiple_of(12) {
            sh = sh.rect([0.0, y + ROW - 1.0, w, 1.0], white(0.07));
        }
    }
    let step = step(s);
    let per_bar = s.project.tempo.num.max(1) as f64;
    let mut b = ((f.anchor + f.origin) / step).ceil() * step - f.anchor;
    while b <= f.origin + f.beats {
        let x = f.x(b).round() + 0.5;
        let t = f.anchor + b;
        let bar = (t / per_bar - (t / per_bar).round()).abs() < 1e-6;
        let beat = (t - t.round()).abs() < 1e-6;
        if bar || beat || step as f32 * f.per_beat >= 6.0 {
            sh = sh.rect([x, 0.0, 1.0, h], white(if bar { 0.1 } else if beat { 0.05 } else { 0.022 }));
        }
        b += step;
    }
    for n in notes {
        if n.pitch > f.top || (n.pitch as i32) < f.top as i32 - f.rows as i32 + 1 {
            continue;
        }
        let (x0, x1) = (f.x(n.start), f.x(n.start + n.length));
        let y = f.y(n.pitch);
        let a = 0.45 + 0.55 * n.velocity as f32 / 127.0;
        sh = sh.rounded_rect([x0 + 0.5, y + 1.0, (x1 - x0 - 1.0).max(2.0), ROW - 2.0], 3.0, color.mix(white(1.0), 0.15).alpha(a));
        sh = sh.rect([x0 + 0.5, y + 1.0, 2.0, ROW - 2.0], white(0.6));
    }
    sh.view_box(w, h)
}

fn velocities(s: &State, item: &Item, notes: &[Note], color: rune_ui::Color, w: f32) -> Shape {
    let f = frame(s, item, [w, 1.0]);
    let mut sh = Shape::new().rect([0.0, 0.0, w, 1.0], white(0.06));
    for n in notes {
        let x = f.x(n.start);
        let hgt = (VEL_H - 8.0) * n.velocity as f32 / 127.0;
        sh = sh.rect([x, VEL_H - 4.0 - hgt, 3.0, hgt], color.alpha(0.85));
        sh = sh.rect([x - 2.0, VEL_H - 4.0 - hgt, 7.0, 2.0], white(0.7));
    }
    sh.view_box(w, VEL_H)
}

fn keyboard(f: &Frame, h: f32, held: Option<u8>) -> El {
    let mut sh = Shape::new().rect([0.0, 0.0, KEYS_W, h], hex(0xC9CCD4));
    let mut labels = Vec::new();
    for k in 0..f.rows {
        let pitch = f.top as i32 - k as i32;
        if pitch < 0 {
            break;
        }
        let p = pitch as u8;
        let y = k as f32 * ROW;
        if black(p) {
            continue;
        }
        if held == Some(p) {
            sh = sh.rect([0.0, y, KEYS_W, ROW], CYAN);
        }
        if matches!(p % 12, 0 | 5) {
            sh = sh.rect([0.0, y + ROW - 0.5, KEYS_W, 1.0], hex(0x8A8F9C));
        }
    }
    for k in 0..f.rows {
        let pitch = f.top as i32 - k as i32;
        if pitch < 0 {
            break;
        }
        let p = pitch as u8;
        let y = k as f32 * ROW;
        if black(p) {
            sh = sh.rounded_rect_corners([0.0, y + 0.5, KEYS_W * 0.6, ROW - 1.0], [0.0, 2.5, 2.5, 0.0], if held == Some(p) { CYAN } else { hex(0x16181E) });
        }
        if p.is_multiple_of(12) {
            labels.push(text(note_name(p)).font(TINY).color(INK).absolute(KEYS_W - 24.0, y - 1.0));
        }
    }
    el().size(KEYS_W, h).child(canvas(sh.view_box(KEYS_W, h)).absolute(0.0, 0.0).size(KEYS_W, h)).children(labels)
}

pub fn view(s: &State) -> El {
    let Some((r, item)) = target(s) else {
        let hint = if s.item.is_some() { "The selected item is audio. Select a MIDI item, or make one." } else { "Select a MIDI item, or make one at the edit cursor." };
        return col().grow(1.0).center().gap(12.0).child(empty_state(icon::PIANO, "No MIDI item open", hint)).child(text_button("new-midi", "New MIDI item", Some(VIOLET)).on_press(|s: &mut State| s.new_midi_item()));
    };
    let [w, h] = s.lives.piano_size.get();
    let (w, h) = (w.max(10.0), h.max(ROW));
    let color = rgb(item.color.or(s.project.track(r.track).map(|t| t.color)).unwrap_or(daw_core::PALETTE[0]));
    let shown = notes(s, r, item);
    let f = frame(s, item, [w, h]);
    let instrument = s.project.track(r.track).and_then(|t| t.instrument.as_ref()).map(|i| i.name());
    let header = row()
        .h(26.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .child(text(format!("{} · {} notes", item.take().map(|t| t.name.as_str()).unwrap_or("MIDI"), shown.len())).font(SMALL).color(TEXT_2))
        .child(el().grow(1.0))
        .child(text(instrument.map_or("No instrument: right click the track to add one".to_string(), |n| format!("Plays through {n}"))).font(TINY).color(FAINT));
    let grid = el()
        .key("piano-grid")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .child(canvas(roll(s, item, shown, color, [w, h])).absolute(0.0, 0.0).size(w, h))
        .on_drag(|s: &mut State, d: &mut Drag, _| grid_drag(s, d))
        .on_secondary_press_local(|s: &mut State, at: rune_ui::PointerEvent, _| delete_at(s, at.x, at.y, [at.w, at.h]))
        .on_wheel(|s: &mut State, e: WheelEvent, _| scroll(s, e));
    let lane = row()
        .grow(1.0)
        .min_h(0.0)
        .child(keyboard(&f, h, s.piano.key).on_drag(|s: &mut State, d: &mut Drag, _| keys_drag(s, d)).on_wheel(|s: &mut State, e: WheelEvent, _| scroll(s, e)))
        .child(grid);
    let vel = row()
        .h(VEL_H)
        .child(row().w(KEYS_W).h_full().center().child(text("Vel").font(TINY).color(FAINT)))
        .child(el().key("piano-vel").grow(1.0).h_full().min_w(0.0).child(canvas(velocities(s, item, shown, color, w)).absolute(0.0, 0.0).size(w, VEL_H)).on_drag(|s: &mut State, d: &mut Drag, _| velocity_drag(s, d)));
    col().grow(1.0).min_h(0.0).child(header).child(lane).child(vel)
}

impl State {
    /// When a different MIDI item opens, scroll the roll so its notes are in view.
    pub fn fit_piano(&mut self) {
        let Some((_, item)) = target(self) else { return };
        if self.piano.fitted == Some(item.id) {
            return;
        }
        let id = item.id;
        let rows = ((self.lives.piano_size.get()[1] / ROW).floor() as i32).max(1);
        let notes = item.notes().unwrap_or(&[]);
        let low = if notes.is_empty() {
            60 - rows / 2
        } else {
            let (lo, hi) = notes.iter().fold((127i32, 0i32), |(lo, hi), n| (lo.min(n.pitch as i32), hi.max(n.pitch as i32)));
            (lo + hi) / 2 - rows / 2
        };
        self.piano.low = low.clamp(0, 127 - rows + 1).max(0) as u8;
        self.piano.fitted = Some(id);
    }

    /// Make an empty two bar MIDI item at the edit cursor on the selected track, giving the
    /// track a synth if it has no instrument, and open it in the piano roll.
    pub fn new_midi_item(&mut self) {
        if self.project.tracks.is_empty() {
            self.add_track();
        }
        let Some(id) = self.selected.or(self.project.tracks.first().map(|t| t.id)) else { return };
        let t = self.project.tempo;
        let at = t.bar_start(t.to_bars(self.cursor).floor());
        let mut edits = Vec::new();
        if self.project.track(id).is_some_and(|t| t.instrument.is_none()) {
            edits.push(daw_core::Edit::SetInstrument { id, instrument: Some(Box::new(daw_core::Instrument::Synth(Default::default()))) });
        }
        let index = self.project.track(id).map_or(0, |t| t.items.len());
        edits.push(daw_core::Edit::InsertItem { track: id, index, item: Box::new(Item::midi(at, t.bar_secs() * 2.0, Vec::new())) });
        self.edit("New MIDI item", daw_core::Edit::Batch(edits));
        self.selected = Some(id);
        self.item = Some(ItemRef { track: id, index });
        self.dock = Dock::Midi;
    }
}
