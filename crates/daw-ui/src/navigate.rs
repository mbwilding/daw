//! Moving around the arranger from the keyboard, as REAPER 7's stock arrow keys do: Ctrl+Alt
//! Up and Down go to the track above or below, keeping it in view; Left and Right move the edit
//! cursor a pixel, with Shift making a time selection as they go, with Ctrl a little further and
//! with Ctrl+Shift to the next grid line; Alt and an arrow scrolls; Up and Down zoom across,
//! Ctrl+Up and Down nudge the track's volume and Ctrl+Shift+Up and Down zoom up and down.

use crate::app::State;
use crate::views::menus::{Ran, Ui};
use daw_core::{Edit, TrackId};

/// One of the arranger's keyboard moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nav {
    /// To the next track down (or up), selecting it alone, or added to those selected.
    Track { down: bool, add: bool },
    /// The edit cursor along, by `by`; `select` makes a time selection on the way.
    Cursor { right: bool, by: By, select: bool },
    /// The view, a step that way.
    Scroll(Side),
    /// The selected tracks' volume, a decibel up or down.
    Volume(bool),
    /// Every track taller (or shorter).
    Taller(bool),
    /// Waveforms drawn taller (or shorter), as REAPER's peaks display zoom.
    Peaks(bool),
    /// The selected track as tall as the view, scrolled to.
    ZoomTrack,
    /// Back (or forward) through the zoom history, with the scroll too.
    Zoom { back: bool, scroll: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    Pixel,
    /// A twentieth of the view, as REAPER's rewind and fast forward a little bit.
    Little,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// Every move's command id and title, in the order the menu lists them.
pub const ALL: &[(&str, &str)] = &[
    ("track-next", "Go to next track"),
    ("track-prev", "Go to previous track"),
    ("track-next-add", "Go to next track, leaving other tracks selected"),
    ("track-prev-add", "Go to previous track, leaving other tracks selected"),
    ("cursor-right", "Move edit cursor right one pixel"),
    ("cursor-left", "Move edit cursor left one pixel"),
    ("cursor-right-select", "Move edit cursor right, making a time selection"),
    ("cursor-left-select", "Move edit cursor left, making a time selection"),
    ("forward", "Fast forward a little"),
    ("rewind", "Rewind a little"),
    ("cursor-right-grid", "Move edit cursor to next grid line"),
    ("cursor-left-grid", "Move edit cursor to previous grid line"),
    ("scroll-left", "Scroll view left"),
    ("scroll-right", "Scroll view right"),
    ("scroll-up", "Scroll view up"),
    ("scroll-down", "Scroll view down"),
    ("track-volume-up", "Nudge track volume up"),
    ("track-volume-down", "Nudge track volume down"),
    ("zoom-taller", "Zoom in vertically"),
    ("zoom-shorter", "Zoom out vertically"),
    ("zoom-peaks-in", "Increase peaks display zoom"),
    ("zoom-peaks-out", "Decrease peaks display zoom"),
    ("zoom-track", "Zoom view to selected track"),
    ("zoom-prev", "Restore previous zoom level"),
    ("zoom-next", "Restore next zoom level"),
    ("zoom-scroll-prev", "Restore previous zoom/scroll position"),
    ("zoom-scroll-next", "Restore next zoom/scroll position"),
];

impl Nav {
    pub fn parse(id: &str) -> Option<Nav> {
        let cursor = |right, by, select| Some(Nav::Cursor { right, by, select });
        match id {
            "track-next" => Some(Nav::Track { down: true, add: false }),
            "track-prev" => Some(Nav::Track { down: false, add: false }),
            "track-next-add" => Some(Nav::Track { down: true, add: true }),
            "track-prev-add" => Some(Nav::Track { down: false, add: true }),
            "cursor-right" => cursor(true, By::Pixel, false),
            "cursor-left" => cursor(false, By::Pixel, false),
            "cursor-right-select" => cursor(true, By::Pixel, true),
            "cursor-left-select" => cursor(false, By::Pixel, true),
            "forward" => cursor(true, By::Little, false),
            "rewind" => cursor(false, By::Little, false),
            "cursor-right-grid" => cursor(true, By::Grid, false),
            "cursor-left-grid" => cursor(false, By::Grid, false),
            "scroll-left" => Some(Nav::Scroll(Side::Left)),
            "scroll-right" => Some(Nav::Scroll(Side::Right)),
            "scroll-up" => Some(Nav::Scroll(Side::Up)),
            "scroll-down" => Some(Nav::Scroll(Side::Down)),
            "track-volume-up" => Some(Nav::Volume(true)),
            "track-volume-down" => Some(Nav::Volume(false)),
            "zoom-taller" => Some(Nav::Taller(true)),
            "zoom-shorter" => Some(Nav::Taller(false)),
            "zoom-peaks-in" => Some(Nav::Peaks(true)),
            "zoom-peaks-out" => Some(Nav::Peaks(false)),
            "zoom-track" => Some(Nav::ZoomTrack),
            "zoom-prev" => Some(Nav::Zoom { back: true, scroll: false }),
            "zoom-next" => Some(Nav::Zoom { back: false, scroll: false }),
            "zoom-scroll-prev" => Some(Nav::Zoom { back: true, scroll: true }),
            "zoom-scroll-next" => Some(Nav::Zoom { back: false, scroll: true }),
            _ => None,
        }
    }
}

/// How far the view scrolls up or down a step, in points.
const SCROLL_STEP: f32 = 60.0;

/// How much taller a step of peaks display zoom draws waveforms, and the most it goes to.
const PEAKS_STEP: f32 = std::f32::consts::SQRT_2;
const MAX_PEAKS_ZOOM: f32 = 64.0;

impl State {
    pub fn navigate(&mut self, nav: Nav) -> Ran {
        match nav {
            Nav::Track { down, add } => return self.step_track(down, add),
            Nav::Cursor { right, by, select } => {
                let to = self.cursor_step(right, by);
                if select {
                    let from = self.cursor;
                    let (a, b) = match self.selection {
                        Some((a, b)) if (a - from).abs() < 1e-9 => (to, b),
                        Some((a, b)) if (b - from).abs() < 1e-9 => (a, to),
                        _ => (from, to),
                    };
                    self.set_selection(Some((a.min(b), a.max(b))).filter(|(a, b)| b - a > 1e-9));
                }
                self.seek(to);
            }
            Nav::Scroll(Side::Left) => self.scroll(-self.lives.lane_width.get() / 8.0),
            Nav::Scroll(Side::Right) => self.scroll(self.lives.lane_width.get() / 8.0),
            Nav::Scroll(Side::Up) => return Ran::Ui(Ui::ScrollDown(-SCROLL_STEP)),
            Nav::Scroll(Side::Down) => return Ran::Ui(Ui::ScrollDown(SCROLL_STEP)),
            Nav::Taller(up) => self.zoom_tracks(if up { 1.25 } else { 0.8 }),
            Nav::Peaks(up) => self.peaks_zoom = (self.peaks_zoom * if up { PEAKS_STEP } else { 1.0 / PEAKS_STEP }).clamp(1.0, MAX_PEAKS_ZOOM),
            Nav::Zoom { back, scroll } => return self.restore_zoom(back, scroll),
            Nav::ZoomTrack => {
                return match self.selected {
                    Some(id) => self.zoom_to_track(id),
                    None => Ran::NoTrack,
                };
            }
            Nav::Volume(up) => {
                let ids = self.selected_tracks();
                if ids.is_empty() {
                    return Ran::NoTrack;
                }
                let by = if up { 1.0 } else { -1.0 };
                let edits = ids.iter().filter_map(|&id| self.project.track(id)).map(|t| Edit::Volume { id: t.id, db: (t.volume_db + by).clamp(-150.0, 12.0) }).collect();
                self.edit(if up { "Nudge track volume up" } else { "Nudge track volume down" }, Edit::Batch(edits));
            }
        }
        Ran::Done
    }

    /// Make track `id` as tall as the arrange view shows and scroll to it, as REAPER's "Zoom
    /// view to track" from a double click on its mixer strip.
    pub fn zoom_to_track(&mut self, id: TrackId) -> Ran {
        self.note_zoom();
        let height = (self.lives.rows_h.get() - 8.0).max(crate::views::arrange::ROW_H);
        if (Edit::Height { id, height: Some(height) }).apply(&mut self.project).is_ok() {
            self.sync();
        }
        Ran::Ui(Ui::Reveal(id))
    }

    /// Where the edit cursor goes a step `by` right (or left).
    fn cursor_step(&self, right: bool, by: By) -> f64 {
        let sign = if right { 1.0 } else { -1.0 };
        let t = &self.project.tempo;
        let lane = self.lives.lane_width.get().max(1.0);
        let along = |points: f32| t.bar_start(t.to_bars(self.cursor) + sign * (points / lane * self.bars) as f64);
        match by {
            By::Pixel => along(1.0),
            By::Little => along(lane / 20.0),
            By::Grid => crate::views::arrange::grid_next(self, self.cursor, right),
        }
        .max(0.0)
    }

    /// Select the track below (or above) the selected one among those shown, alone or added to
    /// the others selected, and keep it in view. From the master, down goes to the first track
    /// and up stays, as REAPER 7.86's "Go to previous track" never goes back up to the master.
    fn step_track(&mut self, down: bool, add: bool) -> Ran {
        let rows = crate::views::shown(&self.project);
        let Some(&first) = rows.first() else { return Ran::Done };
        if self.master_selected() && !down {
            return Ran::Done;
        }
        let next = match self.selected.and_then(|id| rows.iter().position(|&r| r == id)) {
            Some(k) if down => rows.get(k + 1).copied().unwrap_or(rows[k]),
            Some(k) => rows[k.saturating_sub(1)],
            None => first,
        };
        if add {
            let mut now: Vec<TrackId> = self.selected_tracks();
            now.retain(|&r| r != next);
            now.push(next);
            self.select_tracks(&now);
        } else {
            self.select_tracks(&[next]);
        }
        Ran::Ui(Ui::Reveal(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::{Key, KeyEvent, Mods};

    /// A window that hears keys as the app's does.
    fn window(s: State) -> rune_ui::Runtime<State> {
        let mut rt = crate::cursor::window(s);
        rt.on_key = Some(crate::app::on_key);
        rt
    }

    fn press(rt: &mut rune_ui::Runtime<State>, key: Key, mods: Mods, clock: &mut f64) {
        rt.key(KeyEvent { key, mods });
        *clock += 0.1;
        rt.frame(*clock);
    }

    #[test]
    fn ctrl_alt_arrows_walk_the_tracks_keeping_the_selected_one_in_view() {
        let mut s = State::new();
        for _ in 0..30 {
            s.add_track();
        }
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&[ids[0]]);
        let mut rt = window(s);
        let mut clock = 1.0;
        let ctrl_alt = Mods { cmd: true, ctrl: true, alt: true, ..Default::default() };
        let view = crate::cursor::rect(&rt, "rows-scroll-area");
        for _ in 0..20 {
            press(&mut rt, Key::Down, ctrl_alt, &mut clock);
        }
        for _ in 0..30 {
            clock += 0.05;
            rt.frame(clock);
        }
        assert_eq!(rt.state.selected, Some(ids[20]));
        assert!(rt.state.picked.is_empty(), "alone");
        let lane = crate::cursor::rect(&rt, &format!("lane-{}", ids[20].0));
        assert!(lane[1] >= view[1] - 1.0 && lane[1] + lane[3] <= view[1] + view[3] + 1.0, "scrolled into view: {lane:?} in {view:?}");
        assert!(lane[1] + lane[3] > view[1] + view[3] - lane[3] - 2.0, "just enough, so it sits at the bottom: {lane:?} in {view:?}");
        press(&mut rt, Key::Up, Mods { shift: true, ..ctrl_alt }, &mut clock);
        assert_eq!((rt.state.selected, rt.state.selected_tracks().len()), (Some(ids[19]), 2), "Shift leaves the others selected");
        press(&mut rt, Key::Up, ctrl_alt, &mut clock);
        assert_eq!((rt.state.selected, rt.state.selected_tracks().len()), (Some(ids[18]), 1));
    }

    #[test]
    fn plain_arrows_zoom_and_move_the_cursor_as_reapers_do() {
        let mut s = State::new();
        s.add_track();
        (s.snap, s.view, s.bars) = (false, 0.0, 8.0);
        s.seek(4.0);
        let mut rt = window(s);
        let mut clock = 1.0;
        let bars = rt.state.bars;
        press(&mut rt, Key::Up, Mods::default(), &mut clock);
        assert!(rt.state.bars < bars, "Up zooms in");
        press(&mut rt, Key::Down, Mods::default(), &mut clock);
        assert!((rt.state.bars - bars).abs() < 1e-3, "Down zooms out");
        let was = rt.state.cursor;
        press(&mut rt, Key::Right, Mods::default(), &mut clock);
        let pixel = rt.state.cursor - was;
        assert!(pixel > 0.0 && pixel < 0.05, "Right moves the edit cursor a pixel: {pixel}");
        press(&mut rt, Key::Right, Mods { shift: true, ..Default::default() }, &mut clock);
        press(&mut rt, Key::Right, Mods { shift: true, ..Default::default() }, &mut clock);
        let (a, b) = rt.state.selection.unwrap();
        assert!((a - was - pixel).abs() < 1e-6 && (b - rt.state.cursor).abs() < 1e-9, "Shift+Right makes a time selection as it goes");
        let ctrl_shift = Mods { cmd: true, ctrl: true, shift: true, ..Default::default() };
        press(&mut rt, Key::Right, ctrl_shift, &mut clock);
        let on = crate::views::arrange::grid_snap(&rt.state, rt.state.cursor);
        assert!((on - rt.state.cursor).abs() < 1e-9 && rt.state.cursor > b && rt.state.cursor - b < 1.0, "Ctrl+Shift+Right goes to the next grid line: {}", rt.state.cursor);
        let id = rt.state.project.tracks[0].id;
        rt.update(|s, _| s.select_tracks(&[id]));
        press(&mut rt, Key::Up, Mods { cmd: true, ctrl: true, ..Default::default() }, &mut clock);
        assert_eq!(rt.state.project.tracks[0].volume_db, 1.0, "Ctrl+Up nudges the track's volume");
    }

    #[test]
    fn arrows_go_to_a_focused_text_field_first() {
        let mut s = State::new();
        s.add_track();
        s.seek(4.0);
        let id = s.project.tracks[0].id;
        let mut rt = window(s);
        let mut clock = 1.0;
        rt.update(|s, tx| s.start_rename(id, tx));
        clock += 0.1;
        rt.frame(clock);
        press(&mut rt, Key::Left, Mods::default(), &mut clock);
        press(&mut rt, Key::Up, Mods::default(), &mut clock);
        assert_eq!(rt.state.cursor, 4.0, "the name being typed takes Left");
        let bars = crate::cursor::window(State::new()).state.bars;
        assert_eq!(rt.state.bars, bars, "and Up");
        rt.update(|s, _| s.renaming = None);
        rt.update(|_, tx| tx.focus(format!("hfader-{}", id.0), true));
        clock += 0.1;
        rt.frame(clock);
        press(&mut rt, Key::Up, Mods::default(), &mut clock);
        assert_eq!(rt.state.bars, bars, "a focused fader takes Up");
        assert_eq!(rt.state.project.tracks[0].volume_db, 0.5, "to step itself");
    }
}
