//! Add FX: every effect and plugin the chain can take, searched as you type, as REAPER's FX
//! browser opens with its filter ready.

use super::devices::{self, Device, Kind};
use crate::app::State;
use crate::kit;
use crate::theme::*;
use daw_core::{PluginFormat, TrackId};
use daw_engine::daw_host;
use rune_ui::{El, Key, KeyEvent, TextEdit, Tx, col, row, text};

#[derive(Default)]
pub struct FxPicker {
    pub owner: Option<TrackId>,
    pub query: TextEdit,
    pub at: usize,
    replace: Option<usize>,
    place: Option<super::blocks::Place>,
    // Playback can dirty plug-in state without changing an insertion destination.
    routing: Vec<(u32, bool, Vec<u32>)>,
    path: Vec<u32>,
    /// The window that asked, by its key, so the list opens over it.
    pub window: Option<String>,
}

fn matching(s: &State, p: &FxPicker) -> Vec<Device> {
    let words = super::browser::words(&p.query.text);
    devices::all(s)
        .iter()
        .filter(|d| (p.owner.is_some() || !d.instrument) && daw_host::supports(d.format) && d.matches(&words))
        .cloned()
        .collect()
}

fn routing(chain: &[daw_core::FxSlot]) -> Vec<(u32, bool, Vec<u32>)> {
    chain.iter().map(|slot| (slot.id, slot.out, slot.inputs.iter().map(|link| link.from).collect())).collect()
}

impl State {
    pub(super) fn open_track_chain(&mut self, id: TrackId) {
        self.selected = Some(id);
        self.fx_master = false;
        self.fx_extra = None;
        self.fx_inside = None;
        self.fx_replace = None;
        self.fx_place = None;
        self.show_dock(crate::app::Dock::Fx);
    }

    pub fn open_fx_picker(&mut self, owner: Option<TrackId>, tx: &mut Tx) {
        self.fx_picker = Some(FxPicker {
            owner, window: tx.window_key().map(str::to_string),
            replace: self.fx_replace.take(), place: self.fx_place.take(),
            routing: routing(self.chain(owner)), path: self.fx_path(owner).to_vec(),
            ..FxPicker::default()
        });
        tx.focus("fx-picker-search", false);
    }

    fn close_fx_picker(&mut self) {
        self.fx_picker = None;
    }

    fn pick_fx(&mut self, kind: &Kind, tx: &mut Tx) {
        let Some(picker) = self.fx_picker.take() else { return };
        let owner = picker.owner;
        if picker.path != self.fx_path(owner) || ((picker.replace.is_some() || picker.place.is_some()) && picker.routing != routing(self.chain(owner))) {
            self.notice = Some("FX chain changed. Choose the destination again.".into());
            return;
        }
        self.fx_replace = picker.replace;
        self.fx_place = picker.place;
        let before = self.chain(owner).len();
        match (kind, owner) {
            (Kind::Effect(k), _) => self.add_fx(owner, k),
            (Kind::Plugin { format, id }, _) => self.add_plugin(owner, *format, id),
            (Kind::Instrument(k), Some(id)) => self.add_instrument(id, k),
            (Kind::Instrument(_), None) => {}
        }
        self.fx_replace = None;
        self.fx_place = None;
        if self.chain(owner).len() > before && let Some(slot) = self.fx_focus {
            if picker.path.is_empty() {
                self.show_inserted(owner, slot);
            }
            tx.scroll_into_view(format!("block-{slot}"));
        }
    }

    /// Up, Down, Enter and Escape in the list. Returns whether the key was the list's.
    pub fn fx_picker_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(p) = &self.fx_picker else { return false };
        match e.key {
            Key::Escape => self.close_fx_picker(),
            Key::Down | Key::Up => {
                let Some(last) = matching(self, p).len().checked_sub(1) else { return true };
                let at = if e.key == Key::Down { p.at + 1 } else { p.at.saturating_sub(1) };
                if let Some(p) = self.fx_picker.as_mut() {
                    p.at = at.min(last);
                    tx.scroll_into_view_in("fx-picker-list", format!("fx-pick-{}", p.at));
                }
            }
            Key::Enter => {
                if let Some(d) = matching(self, p).into_iter().nth(p.at) {
                    self.pick_fx(&d.kind, tx);
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn view(s: &State, p: &FxPicker) -> El {
    let list = matching(s, p);
    let at = p.at.min(list.len().saturating_sub(1));
    let rows = list.iter().enumerate().map(|(k, d)| {
        let kind = d.kind.clone();
        let sub = match d.format {
            PluginFormat::Builtin if d.instrument => "Built-in instrument".into(),
            PluginFormat::Builtin => "Built-in effect".into(),
            f if d.vendor.is_empty() => f.label().to_string(),
            f => format!("{} · {}", d.vendor, f.label()),
        };
        row()
            .key(format!("fx-pick-{k}"))
            .w_full()
            .h(30.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .fill(if k == at { CYAN().alpha(0.1) } else { fg(0.0) })
            .hover_fill(fg(0.06))
            .role("button")
            .label(d.name.clone())
            .child(text(d.name.clone()).font(BODY).color(TEXT()).truncate().grow(1.0).min_w(0.0))
            .child(text(sub).font(SUB).color(FAINT()))
            .on_press(move |s: &mut State, tx: &mut Tx| s.pick_fx(&kind, tx))
    });
    let empty = list.is_empty().then(|| text("Nothing matches").font(SMALL).color(DIM()).py(10.0));
    let replacing = p.replace.and_then(|k| s.chain(p.owner).get(k)).map(|f| format!("Replace {}", f.name));
    let card = kit::dialog::<State>("fx-picker", replacing.as_deref().unwrap_or("Add FX"), 560.0, 16.0)
        .children(replacing.map(|label| text(label).font(BODY).color(AMBER_TEXT()).max_w(510.0).truncate()))
        .max_h(580.0)
        .gap(10.0)
        .child(kit::field::search_with("fx-picker-search", &p.query, "Search effects and plugins",
            |s: &mut State| &mut s.fx_picker.get_or_insert_with(Default::default).query,
            |input| input.on_input_change(|s: &mut State, tx: &mut Tx| {
                if let Some(p) = &mut s.fx_picker { p.at = 0; }
                tx.scroll_to("fx-picker-list", 0.0, 0.0);
            })))
        .child(crate::kit::scroll_bar(col().key("fx-picker-list").w_full().max_h(420.0).gap(2.0).scroll(rune_ui::ScrollSpec::default()).children(rows).children(empty)))
        .child(row().gap(6.0).child(super::prefs::paths_button("picker-paths")).child(kit::text_button("fx-picker-rescan", s.rescan_label(), None).on_press(|s: &mut State| s.rescan_plugins())).children(super::prefs::retry_button(s, "fx-picker-retry")));
    kit::scrim("fx-picker-scrim", card, |s: &mut State| s.close_fx_picker())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_fx_click_targets_the_clicked_track() {
        let mut s = State::new();
        s.add_track();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.fx_master = true;
        s.fx_place = Some(super::super::blocks::Place::Beside(0));
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, format!("fx-{}", id.0).as_str(), Default::default(), &mut clock);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.owner, Some(id));
        assert!(picker.place.is_none());
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("Cab"), tx));
        assert_eq!(rt.state.project.tracks[0].fx.len(), 1);
        assert!(rt.state.project.tracks[1].fx.is_empty());
    }

    #[test]
    fn the_branch_plus_splits_at_the_cable_and_plays_to_out() {
        use daw_core::flow::{self, From};
        let mut s = State::new();
        s.add_track();
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Gate");
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        s.show_fx(id, 0);
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        crate::cursor::click_with(&mut rt, "block-branch-1", Default::default(), &mut clock);
        assert!(rt.state.fx_picker.is_some());
        rt.update(|s, tx| s.pick_fx(&Kind::Effect("Delay"), tx));
        let chain = rt.state.chain(id);
        let delay = chain.iter().position(|f| f.name == "Delay").unwrap();
        assert_eq!(flow::sources(chain, delay).next().unwrap().0, From::Slot(0));
        assert_eq!(flow::outputs(chain), [false, false, true, true]);
    }

    #[test]
    fn cab_on_a_live_wire_survives_unrelated_plugin_updates() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        for _ in 0..7 { s.add_fx(owner, "EQ"); }
        check_live_cab(s, owner);
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP"]
    fn hiron_live_cab_picker() {
        let mut s = State::new();
        let path = std::env::var_os("DAW_QA_RPP").unwrap();
        s.project = daw_core::file::open(std::path::Path::new(&path)).unwrap();
        let owner = Some(s.project.tracks.iter().find(|t| t.name.trim() == "GUT -8.70").unwrap().id);
        check_live_cab(s, owner);
    }

    fn check_live_cab(mut s: State, owner: Option<TrackId>) {
        s.playing = true;
        s.show_fx(owner, 0);
        let mut rt = crate::cursor::window(s);
        let mut clock = 0.5;
        rt.frame(clock);
        for (button, at) in [("block-wire-0", 0), ("fx-add", 8)] {
            crate::cursor::click_with(&mut rt, button, Default::default(), &mut clock);
            rt.update(|s, _| {
                s.fx_picker.as_mut().expect("FX picker").query = TextEdit::new("Cab");
                // A plug-in reports a change while playback continues.
                s.history.touch();
            });
            clock += 0.1;
            rt.frame(clock);
            crate::cursor::click_with(&mut rt, "fx-pick-0", Default::default(), &mut clock);
            for _ in 0..20 { clock += 0.02; rt.frame(clock); }
            assert_eq!(rt.state.chain(owner)[at].name, "Cab", "{:?}", rt.state.notice);
            assert_eq!(rt.state.focused_fx(owner), Some(at));
            let [x, _, w, _] = crate::cursor::rect(&rt, "fx-blocks");
            let [left, _, width, _] = crate::cursor::rect(&rt, &format!("block-{at}"));
            assert!(left >= x - 1.0 && left + width <= x + w + 1.0, "{left} + {width} outside {x} + {w}");
        }
    }

    #[test]
    fn a_changed_destination_still_cancels_a_pending_insert() {
        let mut s = State::new();
        s.add_fx(None, "EQ");
        s.fx_place = Some(super::super::blocks::Place::Beside(0));
        s.open_fx_picker(None, &mut Tx::default());
        s.add_fx(None, "Gate");
        s.pick_fx(&Kind::Effect("Cab"), &mut Tx::default());
        assert_eq!(s.chain(None).len(), 2);
        assert!(s.notice.as_deref().unwrap().contains("FX chain changed"));
    }

    #[test]
    fn canceling_replace_never_replaces_the_next_effect_added() {
        let mut s = State::new();
        s.add_fx(None, "EQ");
        s.fx_replace = Some(0);
        s.open_fx_picker(None, &mut Tx::default());
        assert!(s.fx_picker_key(&KeyEvent { key: Key::Escape, mods: Default::default() }, &mut Tx::default()));
        s.add_fx(None, "Delay");
        assert_eq!(s.chain(None)[0].name, "EQ");
        assert_eq!(s.chain(None)[1].name, "Delay");
    }

    #[test]
    fn arrows_keep_the_highlight_visible_until_the_query_changes() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        let mut rt = crate::cursor::window(s);
        rt.update(|s, tx| s.open_fx_picker(Some(id), tx));
        rt.frame(0.1);
        rt.frame(0.2);
        let key = |key| KeyEvent { key, mods: Default::default() };
        for i in 1..=16 {
            rt.update(|s, tx| assert!(crate::app::on_key_capture(s, &key(Key::Down), tx)));
            rt.frame(0.2 + i as f64 * 0.1);
            assert_eq!(rt.state.fx_picker.as_ref().unwrap().at, i);
        }
        rt.frame(2.0);
        assert!(rt.scroll_offset_f64("fx-picker-list").unwrap().1 > 0.0);
        rt.update(|s, tx| assert!(crate::app::on_key_capture(s, &key(Key::Up), tx)));
        rt.frame(2.1);
        rt.key(key(Key::Left));
        rt.frame(2.2);
        assert_eq!(rt.state.fx_picker.as_ref().unwrap().at, 15);
        rt.paste("delay");
        rt.frame(2.3);
        rt.frame(2.5);
        let picker = rt.state.fx_picker.as_ref().unwrap();
        assert_eq!(picker.query.text, "delay");
        assert_eq!(picker.at, 0);
        assert_eq!(rt.scroll_offset_f64("fx-picker-list").unwrap().1, 0.0);
    }

    #[test]
    fn typing_narrows_the_list_and_enter_adds_the_highlighted_effect() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.fx_picker = Some(FxPicker { owner: Some(id), query: TextEdit::new("delay"), ..Default::default() });
        let before = s.chain(Some(id)).len();
        assert!(s.fx_picker_key(&KeyEvent { key: Key::Enter, mods: Default::default() }, &mut Tx::default()));
        assert!(s.fx_picker.is_none());
        assert_eq!(s.chain(Some(id)).len(), before + 1);
        assert_eq!(s.chain(Some(id))[before].name, "Delay");
    }
}
