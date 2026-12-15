//! The routing matrix, as Reaper's: every track down the side sending to every track across the
//! top, then its folder or the master and the device outputs. A click adds or takes away a send,
//! the parent send or an output.

use crate::app::State;
use crate::kit::{self, empty_state, icon};
use crate::theme::*;
use daw_core::{Track, TrackId};
use rune_ui::{Color, El, col, el, row, text};

const NAME_W: f32 = 180.0;
/// The width of each column, its heading and its cells alike.
const COL: f32 = 76.0;
const CELL: f32 = 38.0;
const HEAD_H: f32 = 30.0;
const GAP: f32 = 2.0;

/// Where a cell of the matrix sends: another track, the folder or master, or a device pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Track(TrackId),
    Parent,
    Pair(u16),
}

/// What a cell shows: whether it's on, and whether it can be turned on at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    On { pre: bool },
    Off,
    /// The track itself, or a send that would feed back.
    Closed,
}

impl State {
    pub fn matrix_cell(&self, routing: &daw_core::Routing, from: &Track, to: Column) -> Cell {
        match to {
            Column::Track(x) if x == from.id => Cell::Closed,
            Column::Track(x) => match from.sends.iter().find(|s| s.to == x) {
                Some(s) => Cell::On { pre: s.mode != daw_core::SendMode::PostFader },
                None if routing.feeds(x, from.id) => Cell::Closed,
                None => Cell::Off,
            },
            Column::Parent if from.parent_send => Cell::On { pre: false },
            Column::Parent => Cell::Off,
            Column::Pair(k) if from.output.pairs.iter().any(|o| o.pair == k) => Cell::On { pre: false },
            Column::Pair(_) => Cell::Off,
        }
    }

    /// A click on the cell where track `from` meets `to`.
    pub fn matrix_press(&mut self, from: TrackId, to: Column) {
        let Some(t) = self.project.track(from) else { return };
        match to {
            Column::Track(x) => match t.sends.iter().find(|s| s.to == x).map(|s| s.id) {
                Some(k) => self.remove_send(from, k),
                None if x != from && !self.project.feeds(x, from) => self.add_send(from, x),
                None => self.notice = Some("That would feed the track back into itself".into()),
            },
            Column::Parent => self.toggle_output(from, None),
            Column::Pair(k) => self.toggle_output(from, Some(k)),
        }
    }
}

fn head(name: String, color: Color, help: String) -> El {
    col().w(COL).h(HEAD_H).justify_end().items_center().gap(4.0).help(help).child(text(name).font(SCALE).color(DIM()).w(COL - 4.0).truncate().align(rune_ui::Align::Center)).child(el().size(CELL - 6.0, 3.0).radius(1.5).fill(color))
}

fn face(key: String, cell: Cell, color: Color, label: String) -> El {
    let base = row().key(key).size(CELL - 4.0, CELL - 4.0).center().radius(6.0).label(label);
    let face = match cell {
        Cell::On { pre } => base.role("switch").checked(true).fill(color.alpha(0.85)).border(1.0, color).hover_fill(color).box_shadow(glow(color, 8.0, 0.4)).children(pre.then(|| text("pre").font(SCALE).color(on_accent(color)))),
        Cell::Off => base.role("switch").checked(false).fill(fg(0.03)).border(1.0, fg(0.08)).hover_fill(fg(0.1)),
        Cell::Closed => base.fill(fg(0.015)).border(1.0, fg(0.03)),
    };
    row().w(COL).h(CELL).center().child(face)
}

pub fn view(s: &State) -> El {
    let p = &s.project;
    if p.tracks.is_empty() {
        return empty_state(icon::ROUTE, "No tracks yet", "Each track's sends, parent send and outputs show here as a grid.");
    }
    let routing = p.routing();
    let pairs = s.out_pairs().max(p.tracks.iter().flat_map(|t| t.output.pairs.iter()).map(|o| o.pair as usize + 1).max().unwrap_or(0)) as u16;
    let columns: Vec<Column> = p.tracks.iter().map(|t| Column::Track(t.id)).chain([Column::Parent]).chain((0..pairs).map(Column::Pair)).collect();
    let heads = columns.iter().map(|&c| match c {
        Column::Track(id) => {
            let t = routing.track(id).expect("a track column");
            head(t.name.clone(), track_rgb(t.color), format!("Send to {}", t.name))
        }
        Column::Parent => head("Master".into(), TEXT(), "The parent send: play through the track's folder, or the master when it has none".into()),
        Column::Pair(k) => head(format!("{}/{}", 2 * k + 1, 2 * k + 2), FAINT(), s.pair_name(k)),
    });
    let top = row().gap(GAP).child(el().w(NAME_W)).children(heads.collect::<Vec<_>>());
    let rows = p.tracks.iter().map(|t| {
        let (from, c) = (t.id, track_rgb(t.color));
        let parent = t.parent.and_then(|f| routing.track(f)).map_or("the master", |f| f.name.as_str());
        let cells = columns.iter().map(|&to| {
            let cell = s.matrix_cell(&routing, t, to);
            let (key, what) = match to {
                Column::Track(x) => (format!("matrix-{}-{}", from.0, x.0), format!("{} to {}", t.name, routing.track(x).map_or("?", |x| x.name.as_str()))),
                Column::Parent => (format!("matrix-{}-parent", from.0), format!("{} to {parent}", t.name)),
                Column::Pair(k) => (format!("matrix-{}-out-{k}", from.0), format!("{} to outputs {} and {}", t.name, 2 * k + 1, 2 * k + 2)),
            };
            let pressable = cell != Cell::Closed;
            let f = face(key, cell, c, what);
            if pressable { f.on_press(move |s: &mut State| s.matrix_press(from, to)) } else { f }
        });
        row()
            .key(format!("matrix-row-{}", from.0))
            .gap(GAP)
            .h(CELL)
            .center_y()
            .child(row().w(NAME_W).gap(8.0).center_y().pl(4.0 + routing.depth(from).min(3) as f32 * 10.0).child(kit::dot(c, 7.0)).child(text(t.name.clone()).font(BODY).color(TEXT_2()).truncate().min_w(0.0)))
            .children(cells.collect::<Vec<_>>())
    });
    let master = columns.iter().map(|&to| match to {
        Column::Pair(k) => {
            let on = p.master.outputs.iter().any(|o| o.pair == k);
            face(format!("matrix-master-out-{k}"), if on { Cell::On { pre: false } } else { Cell::Off }, TEXT(), format!("Master to outputs {} and {}", 2 * k + 1, 2 * k + 2)).on_press(move |s: &mut State| s.toggle_master_output(k))
        }
        Column::Track(x) => face(format!("matrix-master-{}", x.0), Cell::Closed, TEXT(), String::new()),
        Column::Parent => face("matrix-master-parent".into(), Cell::Closed, TEXT(), String::new()),
    });
    let master = row().key("matrix-row-master").gap(GAP).h(CELL).center_y().child(row().w(NAME_W).gap(8.0).center_y().pl(4.0).child(kit::dot(TEXT(), 7.0)).child(text("Master").font(NAME).color(TEXT()))).children(master.collect::<Vec<_>>());
    let grid = col().gap(2.0).child(top).children(rows.collect::<Vec<_>>()).child(master);
    col()
        .key("matrix")
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .padding(16.0)
        .child(row().justify_between().center_y().gap(8.).child(kit::caption("Routing matrix"))
            .child(text("Click a cell to add or remove a send").font(SMALL).color(FAINT()).min_w(0.).truncate()
                .help("Rows send to columns. Click a cell to add or remove a send.")))
        .child(crate::kit::scroll_bars_xy(col().key("matrix-scroll").grow(1.0).min_h(0.0).scroll_xy().child(grid)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_add_and_remove_sends_the_parent_send_and_outputs() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let (a, b) = (ids[0], ids[1]);
        let cell = |s: &State, from: TrackId, to| s.matrix_cell(&s.project.routing(), s.project.track(from).unwrap(), to);
        assert_eq!(cell(&s, a, Column::Track(a)), Cell::Closed);
        let had = s.project.track(a).unwrap().sends.iter().any(|x| x.to == b);
        s.matrix_press(a, Column::Track(b));
        assert_eq!(s.project.track(a).unwrap().sends.iter().any(|x| x.to == b), !had);
        if !had {
            assert_eq!(cell(&s, b, Column::Track(a)), Cell::Closed, "a send back would feed back");
            assert!(matches!(cell(&s, a, Column::Track(b)), Cell::On { .. }));
        }
        s.matrix_press(a, Column::Track(b));
        assert_eq!(s.project.track(a).unwrap().sends.iter().any(|x| x.to == b), had);
        s.matrix_press(a, Column::Parent);
        assert!(!s.project.track(a).unwrap().parent_send);
        s.matrix_press(a, Column::Pair(1));
        assert_eq!(s.project.track(a).unwrap().output.pairs, vec![daw_core::HwOut::new(1)]);
        assert_eq!(cell(&s, a, Column::Pair(1)), Cell::On { pre: false });
    }
}
