//! Ripple editing from the window: the mode and its options, and edits that shift what comes
//! after them as one undo step.

use crate::app::State;
use daw_core::ripple::{Gap, Mode, Ripple};
use daw_core::{Edit, ItemId, TrackId};

/// A ripple option a menu item or command names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opt {
    Markers,
    Tempo,
    Envelopes,
    Edges,
    Lanes,
    EdgePoints,
}

impl Opt {
    pub const ALL: [Opt; 6] = [Opt::Markers, Opt::Tempo, Opt::Envelopes, Opt::Edges, Opt::Lanes, Opt::EdgePoints];

    pub fn key(self) -> &'static str {
        match self {
            Opt::Markers => "markers",
            Opt::Tempo => "tempo",
            Opt::Envelopes => "envelopes",
            Opt::Edges => "edges",
            Opt::Lanes => "lanes",
            Opt::EdgePoints => "edge-points",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Opt::Markers => "Ripple edit all affects regions and markers",
            Opt::Tempo => "Ripple edit all affects the tempo map",
            Opt::Envelopes => "Ripple edit all affects envelopes on all tracks",
            Opt::Edges => "Ripple edit when editing media item edges",
            Opt::Lanes => "Ripple per track affects each track lane separately",
            Opt::EdgePoints => "Add envelope edge points when ripple editing",
        }
    }

    pub fn parse(key: &str) -> Option<Opt> {
        Opt::ALL.into_iter().find(|o| o.key() == key)
    }

    pub fn get(self, mut r: Ripple) -> bool {
        *self.field(&mut r)
    }

    fn field(self, r: &mut Ripple) -> &mut bool {
        match self {
            Opt::Markers => &mut r.markers,
            Opt::Tempo => &mut r.tempo,
            Opt::Envelopes => &mut r.envelopes,
            Opt::Edges => &mut r.edges,
            Opt::Lanes => &mut r.lanes,
            Opt::EdgePoints => &mut r.edge_points,
        }
    }
}

impl State {
    /// Set the ripple editing mode, or step to the next with `None` as REAPER's Alt+P does.
    pub fn set_ripple(&mut self, mode: Option<Mode>) {
        let mode = mode.unwrap_or(self.project.ripple.mode.next());
        let ripple = Ripple { mode, ..self.project.ripple };
        self.edit(mode.label(), Edit::Ripple { ripple });
    }

    pub fn toggle_ripple_option(&mut self, opt: Opt) {
        let mut ripple = self.project.ripple;
        let on = opt.field(&mut ripple);
        *on = !*on;
        self.edit(opt.label(), Edit::Ripple { ripple });
    }

    /// Make `base` as one undo step, with the ripple editing adds to it for what it did to
    /// time on each track. `placed` are items it put where they are, which don't move again.
    pub fn ripple_edit(&mut self, label: &str, base: Edit, changes: &[(TrackId, Option<u16>, Gap)], placed: &[ItemId]) {
        let edit = daw_core::ripple::ripple(&self.project, &self.project.ripple, base, changes, placed);
        self.edit(label, edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ItemRef;
    use crate::views::menus::{Cmd, run};
    use daw_core::Item;

    fn two_tracks(s: &mut State) -> (TrackId, TrackId) {
        s.add_track();
        s.add_track();
        let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.edit("Items", Edit::SetItems { track: a, items: vec![Item::audio("a.wav", 0.0, 2.0), Item::audio("b.wav", 4.0, 2.0), Item::audio("c.wav", 8.0, 2.0)] });
        s.edit("Items", Edit::SetItems { track: b, items: vec![Item::audio("d.wav", 8.0, 2.0)] });
        s.project.assign_item_ids();
        (a, b)
    }

    fn click(rt: &mut rune_ui::Runtime<State>, key: &str, t: f64) {
        let r = crate::cursor::rect(rt, key);
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.frame(t);
        rt.pointer_down(x, y);
        rt.frame(t + 0.02);
        rt.pointer_up(x, y);
        rt.frame(t + 0.2);
    }

    fn starts(s: &State, t: TrackId) -> Vec<f64> {
        let mut v: Vec<f64> = s.project.track(t).unwrap().items.iter().map(|i| i.position).collect();
        v.sort_by(f64::total_cmp);
        v
    }

    #[test]
    fn the_toggle_cycles_like_reapers_and_each_mode_ripples_deletes_moves_and_trims() {
        let mut rt = crate::cursor::window(State::new());
        rt.frame(0.0);
        let (a, b) = two_tracks(&mut rt.state);
        assert_eq!(rt.state.project.ripple.mode, Mode::Off);
        click(&mut rt, "ripple", 0.5);
        assert_eq!(rt.state.project.ripple.mode, Mode::PerTrack, "the toolbar button steps to per track");
        click(&mut rt, "ripple", 1.0);
        assert_eq!(rt.state.project.ripple.mode, Mode::AllTracks);
        let alt_p = rune_ui::KeyEvent { key: rune_ui::Key::Text("p".into()), mods: rune_ui::Mods { alt: true, ..Default::default() } };
        assert!(crate::app::on_key(&mut rt.state, &alt_p, &mut rune_ui::Tx::default()));
        assert_eq!(rt.state.project.ripple.mode, Mode::Off, "Alt+P cycles, as REAPER's");
        let s = &mut rt.state;

        run(s, Cmd::parse("ripple-per-track").unwrap());
        s.delete_item(ItemRef { track: a, index: 1 });
        assert_eq!(starts(s, a), [0.0, 6.0], "per track closes the gap");
        assert_eq!(starts(s, b), [8.0], "and leaves other tracks");
        s.undo();
        assert_eq!(starts(s, a), [0.0, 4.0, 8.0], "one undo step");

        run(s, Cmd::parse("ripple-all").unwrap());
        s.project.markers.push(daw_core::Marker { position: 9.0, name: String::new() });
        s.delete_item(ItemRef { track: a, index: 1 });
        assert_eq!((starts(s, a), starts(s, b)), (vec![0.0, 6.0], vec![6.0]), "all tracks close up together");
        assert_eq!(s.project.markers[0].position, 7.0, "markers follow");
        s.undo();

        s.move_item(ItemRef { track: a, index: 0 }, a, 1.0);
        assert_eq!((starts(s, a), starts(s, b)), (vec![1.0, 5.0, 9.0], vec![9.0]), "moving carries what follows");
        s.undo();

        run(s, Cmd::parse("ripple-option-edges").unwrap());
        assert!(s.project.ripple.edges);
        let r = ItemRef { track: a, index: 0 };
        let mut shorter = s.item(r).unwrap().clone();
        shorter.length = 1.0;
        s.trim_item(r, shorter);
        assert_eq!(starts(s, a), [0.0, 3.0, 7.0], "trimming an edge ripples when the option is on");
        s.undo();
        let mut later = s.item(r).unwrap().clone();
        (later.position, later.length, later.offset) = (0.5, 1.5, 0.5);
        s.trim_item(r, later);
        let i = s.item(r).unwrap();
        assert_eq!((i.position, i.length, i.offset), (0.0, 1.5, 0.5), "trimming the start keeps the item in place");
        assert_eq!((starts(s, a), starts(s, b)), (vec![0.0, 3.5, 7.5], vec![7.5]), "and what follows moves by the change");
        s.undo();
        assert_eq!((starts(s, a), s.item(r).unwrap().offset), (vec![0.0, 4.0, 8.0], 0.0), "one undo step");

        run(s, Cmd::parse("ripple-off").unwrap());
        s.delete_item(ItemRef { track: a, index: 1 });
        assert_eq!(starts(s, a), [0.0, 8.0], "off leaves the gap");
    }
}
