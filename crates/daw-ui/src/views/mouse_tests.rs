//! The arranger's mouse modifiers against REAPER 7's defaults, context by context.

use crate::app::State;
use crate::cursor::{click_with, double_with, drag_with, mods, rect, window};
use crate::media::ItemRef;
use daw_core::{Edit, Item, TrackId};
use rune_ui::{Mods, Runtime};

fn none() -> Mods {
    Mods::default()
}

/// Two tracks, the first with items from 2 to 4 and 6 to 7 seconds (fades of a quarter second
/// on the first), eight bars across without snapping.
fn setup() -> (Runtime<State>, TrackId, TrackId) {
    let mut s = State::new();
    s.add_track();
    s.add_track();
    let (id, below) = (s.project.tracks[0].id, s.project.tracks[1].id);
    let mut a = Item::audio("a.wav", 2.0, 2.0);
    (a.fade_in, a.fade_out) = (0.25, 0.25);
    s.edit("Items", Edit::SetItems { track: id, items: vec![a, Item::audio("b.wav", 6.0, 1.0)] });
    (s.snap, s.view, s.bars) = (false, 0.0, 8.0);
    (window(s), id, below)
}

fn key(rt: &Runtime<State>, r: ItemRef) -> String {
    format!("item-{}", rt.state.item(r).unwrap().id.0)
}

/// Where `secs` sits across track `id`'s lane, in window points, at the lane's middle.
fn lane_at(rt: &Runtime<State>, id: TrackId, secs: f64) -> (f32, f32) {
    let r = rect(rt, &format!("lane-{}", id.0));
    let s = &rt.state;
    (r[0] + ((s.project.tempo.to_bars(secs) - s.view) as f32 / s.bars) * s.lives.lane_width.get(), r[1] + r[3] / 2.0)
}

/// A point in a track's lane at a time, found when the test points there.
struct Lane(TrackId, f64);

impl crate::cursor::Spot for Lane {
    fn spot(&self, rt: &Runtime<State>) -> (f32, f32) {
        lane_at(rt, self.0, self.1)
    }
}

fn second(rt: &Runtime<State>, id: TrackId) -> f32 {
    lane_at(rt, id, 1.0).0 - lane_at(rt, id, 0.0).0
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

fn settle(rt: &mut Runtime<State>, clock: &mut f64) {
    *clock += 0.1;
    rt.frame(*clock);
}

#[test]
fn item_clicks_select_and_move_the_cursor_and_alt_drags_slip_and_shift_alt_bends_pitch() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let (a, b) = (ItemRef { track: id, index: 0 }, ItemRef { track: id, index: 1 });
    let at = (lane_at(&rt, id, 3.0).0, crate::cursor::middle(&rt, &key(&rt, a)).1);
    click_with(&mut rt, at, none(), &mut clock);
    assert_eq!(rt.state.item, Some(a));
    assert!(near(rt.state.cursor, 3.0), "a click selects it and moves the edit cursor there: {}", rt.state.cursor);
    let kb = key(&rt, b);
    click_with(&mut rt, kb.as_str(), mods(false, false, true), &mut clock);
    assert_eq!(rt.state.selected_items().len(), 2, "Shift click adds");
    click_with(&mut rt, kb.as_str(), mods(true, false, false), &mut clock);
    assert_eq!(rt.state.selected_items(), [a], "Ctrl click toggles");
    let ka = key(&rt, a);
    let by = second(&rt, id) / 2.0;
    drag_with(&mut rt, ka.as_str(), (by, 0.0), mods(false, true, false), &mut clock);
    let i = rt.state.item(a).unwrap();
    assert!(i.position == 2.0 && near(i.offset, 0.0), "Alt drag moves the contents, not the item: {}", i.offset);
    drag_with(&mut rt, ka.as_str(), (-by, 0.0), mods(false, true, false), &mut clock);
    let i = rt.state.item(a).unwrap();
    assert!(i.position == 2.0 && near(i.offset, 0.5), "{}", i.offset);
    drag_with(&mut rt, ka.as_str(), (0.0, -50.0), mods(false, true, true), &mut clock);
    let i = rt.state.item(a).unwrap();
    assert!(i.pitch > 0.4 && i.pitch < 0.6 && i.position == 2.0, "Shift Alt drag bends the pitch finely: {}", i.pitch);
    double_with(&mut rt, ka.as_str(), mods(false, false, true), &mut clock);
    assert_eq!(rt.state.selection, Some((2.0, 4.0)), "Shift double click makes a time selection of it");
    crate::mouse::set(&mut rt.state.settings, "item-click", "none", crate::mouse::Act::Pick);
    let at = (lane_at(&rt, id, 3.5).0, crate::cursor::middle(&rt, &ka).1);
    click_with(&mut rt, at, none(), &mut clock);
    assert!(near(rt.state.cursor, 3.0), "and each is a setting");
}

#[test]
fn fade_handles_drag_unsnapped_ctrl_click_the_shape_and_alt_click_remove() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let a = ItemRef { track: id, index: 0 };
    rt.state.snap = true;
    settle(&mut rt, &mut clock);
    let shape = |rt: &Runtime<State>| rt.state.item(a).unwrap().fade_in_shape;
    let was = shape(&rt);
    click_with(&mut rt, "fade-in", mods(true, false, false), &mut clock);
    assert_ne!(shape(&rt), was, "Ctrl click gives the next shape");
    click_with(&mut rt, "fade-in", mods(true, false, true), &mut clock);
    assert_eq!(shape(&rt), was, "Ctrl Shift click the one before");
    let by = second(&rt, id) * 0.13;
    drag_with(&mut rt, "fade-in", (by, 0.0), none(), &mut clock);
    let f = rt.state.item(a).unwrap().fade_in;
    assert!(f > 0.3 && f < 0.45, "a drag ignores snap: {f}");
    click_with(&mut rt, "fade-out", mods(false, true, false), &mut clock);
    assert_eq!(rt.state.item(a).unwrap().fade_out, 0.0, "Alt click removes it");
    double_with(&mut rt, "fade-in", none(), &mut clock);
    assert!(rt.state.xfade_editor.is_some(), "a double click opens the crossfade editor");
}

/// The first track's items from 2 to 4 and 3.5 to 6 seconds, crossfading over half a second.
fn crossfaded() -> (Runtime<State>, TrackId, String) {
    let (mut rt, id, _) = setup();
    rt.update(|s, _| {
        let mut a = Item::audio("a.wav", 2.0, 2.0);
        let mut b = Item::audio("b.wav", 3.5, 2.5);
        (a.fade_out, b.fade_in) = (0.5, 0.5);
        s.edit("Items", Edit::SetItems { track: id, items: vec![a, b] });
    });
    let key = format!("xfade-{}", rt.state.project.track(id).unwrap().items[1].id.0);
    (rt, id, key)
}

#[test]
fn the_crossfade_handle_moves_both_fades_ctrl_sizes_them_and_alt_bends_them() {
    let (mut rt, id, key) = crossfaded();
    let mut clock = 1.0;
    settle(&mut rt, &mut clock);
    let (a, b) = (ItemRef { track: id, index: 0 }, ItemRef { track: id, index: 1 });
    let by = second(&rt, id) * 0.5;
    drag_with(&mut rt, key.as_str(), (by, 0.0), none(), &mut clock);
    let (ia, ib) = (rt.state.item(a).unwrap().clone(), rt.state.item(b).unwrap().clone());
    assert!(near(ia.end(), 4.5) && near(ib.position, 4.0), "a drag moves the crossfade, both edges with it: {} {}", ia.end(), ib.position);
    assert!(near(ia.fade_out, 0.5) && near(ib.fade_in, 0.5), "keeping its length");
    rt.update(|s, _| s.undo());
    settle(&mut rt, &mut clock);
    drag_with(&mut rt, key.as_str(), (by * 0.5, 0.0), mods(true, false, false), &mut clock);
    let (ia, ib) = (rt.state.item(a).unwrap().clone(), rt.state.item(b).unwrap().clone());
    assert!(ia.fade_out > 0.6 && near(ia.fade_out, ib.fade_in), "Ctrl drag makes both fades longer: {} {}", ia.fade_out, ib.fade_in);
    assert!(near(ia.end() - ia.fade_out / 2.0, 3.75) && near(ib.position + ib.fade_in / 2.0, 3.75), "around the same middle");
    rt.update(|s, _| s.undo());
    settle(&mut rt, &mut clock);
    drag_with(&mut rt, key.as_str(), (0.0, -30.0), mods(false, true, false), &mut clock);
    let (ia, ib) = (rt.state.item(a).unwrap().clone(), rt.state.item(b).unwrap().clone());
    assert!(ia.fade_out_curve != 0.0 && ib.fade_in_curve != 0.0 && near(ia.end(), 4.0), "Alt drag bends both curves: {} {}", ia.fade_out_curve, ib.fade_in_curve);
    let was = rt.state.item(b).unwrap().fade_in_shape;
    click_with(&mut rt, key.as_str(), mods(true, false, false), &mut clock);
    let (ia, ib) = (rt.state.item(a).unwrap().clone(), rt.state.item(b).unwrap().clone());
    assert!(ib.fade_in_shape != was && ia.fade_out_shape == ib.fade_in_shape, "Ctrl click steps both shapes");
    double_with(&mut rt, key.as_str(), none(), &mut clock);
    let e = rt.state.xfade_editor.as_ref().expect("a double click opens the crossfade editor");
    assert_eq!((e.left, e.right), (Some(ia.id), Some(ib.id)));
    rt.update(|s, _| s.crossfade_editor_cancel());
    settle(&mut rt, &mut clock);
    click_with(&mut rt, key.as_str(), mods(false, true, false), &mut clock);
    let (ia, ib) = (rt.state.item(a).unwrap().clone(), rt.state.item(b).unwrap().clone());
    assert!(ia.fade_out == 0.0 && ib.fade_in == 0.0, "Alt click removes both fades: {} {} {:?} {:?}", ia.fade_out, ib.fade_in, rt.state.xfade_editor.is_some(), rt.state.history.undo_label());
}

#[test]
fn item_double_clicks_open_the_take_and_comp_lists_and_ctrl_alt_drag_renders_a_copy() {
    let (mut rt, id, below) = setup();
    let mut clock = 1.0;
    let a = ItemRef { track: id, index: 0 };
    rt.update(|s, _| s.change_item("Takes", a, |i| i.takes.push(daw_core::Take::audio("c.wav"))));
    settle(&mut rt, &mut clock);
    let ka = key(&rt, a);
    double_with(&mut rt, ka.as_str(), mods(false, true, true), &mut clock);
    let takes = rt.popup_menu().map(|m| m.entries().len());
    assert_eq!(takes, Some(2), "Shift Alt double click lists the takes");
    rt.resolve_popup(Some("take-1")).unwrap();
    settle(&mut rt, &mut clock);
    assert_eq!(rt.state.item(a).unwrap().active_take, 1, "picking one plays it");
    double_with(&mut rt, ka.as_str(), mods(true, true, false), &mut clock);
    assert!(rt.state.notice.as_deref().is_some_and(|n| n.contains("comp")), "Ctrl Alt double click lists comps, or says there are none: {:?}", rt.state.notice);
    let by = second(&rt, id);
    let to = rect(&rt, &format!("lane-{}", below.0));
    let from = (lane_at(&rt, id, 2.6).0, crate::cursor::middle(&rt, &ka).1);
    drag_with(&mut rt, from, (by, to[1] + to[3] / 2.0 - from.1), mods(true, true, false), &mut clock);
    assert_eq!(rt.state.project.track(id).unwrap().items[0].position, 2.0, "Ctrl Alt drag leaves the item where it was");
    assert!(rt.state.notice.as_deref().is_some_and(|n| n.contains("still loading")), "and renders it to a new file once its audio is in: {:?}", rt.state.notice);
}

#[test]
fn the_wheel_over_a_fader_or_knob_adjusts_it_and_ctrl_finely() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let wheel = |rt: &mut Runtime<State>, key: &str, m: Mods, clock: &mut f64| {
        let (x, y) = crate::cursor::middle(rt, key);
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, 80.0).at(x, y).mods(m).ticks(Some(2.0)));
        settle(rt, clock);
    };
    let db = |rt: &Runtime<State>| rt.state.project.track(id).unwrap().volume_db;
    let fader = format!("hfader-{}", id.0);
    wheel(&mut rt, &fader, none(), &mut clock);
    assert!((db(&rt) - 1.0).abs() < 1e-4, "two notches up add a decibel: {}", db(&rt));
    wheel(&mut rt, &fader, mods(true, false, false), &mut clock);
    assert!((db(&rt) - 1.1).abs() < 1e-4, "Ctrl a tenth as much: {}", db(&rt));
    let knob = rt.elements().iter().filter_map(|e| e.key.clone()).find(|k| k.starts_with(&format!("hpan-{}", id.0))).expect("a pan knob");
    wheel(&mut rt, &knob, none(), &mut clock);
    assert!((rt.state.project.track(id).unwrap().pan - 0.1).abs() < 1e-4, "the pan knob turns: {}", rt.state.project.track(id).unwrap().pan);
}

#[test]
fn the_wheel_turns_effect_knobs_and_sends_with_ctrl_and_shift_fine() {
    let (mut rt, id, below) = setup();
    let mut clock = 1.0;
    rt.update(|s, _| {
        s.add_send(id, below);
        s.add_fx(Some(id), "Compressor");
        s.selected = Some(id);
        s.show_dock(crate::app::Dock::Routing);
    });
    settle(&mut rt, &mut clock);
    let k = rt.state.project.track(id).unwrap().sends[0].id;
    let wheel = |rt: &mut Runtime<State>, key: &str, m: Mods, clock: &mut f64| {
        let (x, y) = crate::cursor::middle(rt, key);
        rt.wheel_event(rune_ui::WheelEvent::new(0.0, 80.0).at(x, y).mods(m).ticks(Some(2.0)));
        settle(rt, clock);
    };
    let send = |rt: &Runtime<State>| rt.state.project.track(id).unwrap().sends[0].clone();
    let was = send(&rt).level_db;
    wheel(&mut rt, &format!("routing-send-{}-level", k.0), none(), &mut clock);
    assert!((send(&rt).level_db - was - 1.0).abs() < 1e-4, "two notches up a send's level add a decibel: {}", send(&rt).level_db);
    wheel(&mut rt, &format!("routing-send-{}-pan", k.0), mods(true, false, false), &mut clock);
    assert!((send(&rt).pan - 0.008).abs() < 1e-4, "Ctrl turns its pan a tenth as far: {}", send(&rt).pan);
    rt.update(|s, _| {
        s.show_dock(crate::app::Dock::Fx);
        s.fx_focus = Some(0);
    });
    settle(&mut rt, &mut clock);
    let norm = |rt: &Runtime<State>| {
        let b = rt.state.chain(Some(id))[0].builtin.unwrap();
        b.params()[0].normalise(b.get(0).unwrap())
    };
    let before = norm(&rt);
    let dial = format!("fx-{}-0-0", id.0);
    wheel(&mut rt, &dial, none(), &mut clock);
    assert!((norm(&rt) - before - 0.08).abs() < 1e-3, "two notches turn an effect knob: {} from {before}", norm(&rt));
    wheel(&mut rt, &dial, mods(false, false, true), &mut clock);
    assert!((norm(&rt) - before - 0.088).abs() < 1e-3, "Shift a tenth as far: {}", norm(&rt));
}

#[test]
fn shift_up_and_down_zoom_the_peaks_and_the_cursor_handle_jogs() {
    let (mut rt, _, _) = setup();
    rt.on_key = Some(crate::app::on_key);
    let mut clock = 1.0;
    rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Up, mods: mods(false, false, true) });
    settle(&mut rt, &mut clock);
    assert!(rt.state.peaks_zoom > 1.0, "Shift+Up draws waveforms taller: {}", rt.state.peaks_zoom);
    rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Down, mods: mods(false, false, true) });
    settle(&mut rt, &mut clock);
    assert!((rt.state.peaks_zoom - 1.0).abs() < 1e-4, "Shift+Down back again: {}", rt.state.peaks_zoom);
    let (x, y) = crate::cursor::middle(&rt, "playhead-handle");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    settle(&mut rt, &mut clock);
    rt.pointer_move(x + 60.0, y);
    settle(&mut rt, &mut clock);
    assert!(rt.state.playing && rt.state.jog.is_some(), "dragging the cursor handle plays from where it's dragged");
    rt.pointer_up(x + 60.0, y);
    settle(&mut rt, &mut clock);
    assert!(!rt.state.playing && rt.state.cursor > 0.0, "and stops where it was let go: {}", rt.state.cursor);
}

#[test]
fn a_double_click_on_a_mixer_strip_zooms_the_view_to_its_track() {
    let (mut rt, _, below) = setup();
    let mut clock = 1.0;
    rt.update(|s, _| s.dock = crate::app::Dock::Mixer);
    settle(&mut rt, &mut clock);
    let r = rect(&rt, &format!("strip-{}", below.0));
    double_with(&mut rt, (r[0] + r[2] / 2.0, r[1] + 22.0), none(), &mut clock);
    assert_eq!(rt.state.selected, Some(below), "it selects the track");
    let h = rt.state.project.track(below).unwrap().height.unwrap_or(0.0);
    assert!(h > crate::views::arrange::ROW_H, "and makes it as tall as the view: {h}");
}

#[test]
fn a_fade_takes_the_mouse_along_its_curve_as_well_as_at_its_handle() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let a = ItemRef { track: id, index: 0 };
    rt.update(|s, _| {
        let items = vec![Item { fade_in: 1.2, ..s.item(a).unwrap().clone() }, Item::audio("b.wav", 6.0, 1.0)];
        s.edit("Fade", Edit::SetItems { track: id, items });
    });
    settle(&mut rt, &mut clock);
    let curve: Vec<String> = rt.elements().iter().filter_map(|e| e.key.clone()).filter(|k| k.starts_with("fade-in-curve-")).collect();
    assert!(curve.len() >= 3, "a long fade can be taken along its curve: {curve:?}");
    let by = second(&rt, id) * 0.3;
    drag_with(&mut rt, curve[curve.len() / 2].as_str(), (by, 0.0), none(), &mut clock);
    let f = rt.state.item(a).unwrap().fade_in;
    assert!(f > 1.4 && f < 1.6, "dragging the curve moves the fade: {f}");
}

#[test]
fn empty_space_clicks_keep_the_time_selection_shift_moves_it_and_ctrl_draws_copies() {
    let (mut rt, id, below) = setup();
    let mut clock = 1.0;
    let a = ItemRef { track: id, index: 0 };
    rt.update(|s, _| {
        s.set_selection(Some((1.0, 2.0)));
        s.click_item(a, Mods::default());
    });
    settle(&mut rt, &mut clock);
    click_with(&mut rt, Lane(below, 5.0), none(), &mut clock);
    assert!(near(rt.state.cursor, 5.0) && rt.state.item.is_none(), "a click moves the edit cursor and deselects items");
    assert_eq!(rt.state.selection, Some((1.0, 2.0)), "and keeps the time selection");
    click_with(&mut rt, Lane(below, 3.0), mods(false, false, true), &mut clock);
    assert_eq!(rt.state.selection, Some((1.0, 3.0)), "Shift click extends it");
    let by = second(&rt, below);
    drag_with(&mut rt, Lane(below, 2.0), (by, 0.0), mods(false, false, true), &mut clock);
    let (x, y) = rt.state.selection.unwrap();
    assert!(near(x, 2.0) && near(y, 4.0), "Shift drag moves it: {:?}", (x, y));
    click_with(&mut rt, Lane(below, 6.0), mods(true, true, false), &mut clock);
    assert_eq!(rt.state.selection, None, "Ctrl Alt click clears it");
    rt.update(|s, _| s.click_item(a, Mods::default()));
    settle(&mut rt, &mut clock);
    drag_with(&mut rt, Lane(below, 1.0), (by * 3.0, 0.0), mods(true, false, false), &mut clock);
    let items = &rt.state.project.track(below).unwrap().items;
    assert_eq!(items.iter().map(|i| i.position).collect::<Vec<_>>(), [1.0, 3.0], "Ctrl drag draws copies of the selected item end to end");
    assert_eq!(rt.state.project.track(id).unwrap().items.len(), 2, "leaving it where it was");
    rt.update(|s, _| s.deselect_items());
    settle(&mut rt, &mut clock);
    drag_with(&mut rt, Lane(below, 5.0), (by, 0.0), mods(true, false, false), &mut clock);
    let items = &rt.state.project.track(below).unwrap().items;
    assert!(items.len() == 3 && items[2].notes().is_some(), "with none selected it draws a new MIDI item");
}

#[test]
fn ctrl_drags_a_fader_finely_and_a_double_click_resets_it() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let key = format!("hfader-{}", id.0);
    let r = rect(&rt, &key);
    let at = (r[0] + r[2] * (1.0 - crate::kit::scale::db_to_top(0.0)), r[1] + r[3] / 2.0);
    let db = |rt: &Runtime<State>| rt.state.project.track(id).unwrap().volume_db;
    drag_with(&mut rt, at, (-30.0, 0.0), none(), &mut clock);
    let coarse = db(&rt);
    rt.update(|s, _| s.undo());
    settle(&mut rt, &mut clock);
    drag_with(&mut rt, at, (-30.0, 0.0), mods(true, false, false), &mut clock);
    let fine = db(&rt);
    assert!(coarse < -1.0 && fine < 0.0 && fine > coarse / 5.0, "Ctrl moves it a tenth as far: {coarse} {fine}");
    double_with(&mut rt, key.as_str(), none(), &mut clock);
    assert_eq!(db(&rt), 0.0, "a double click resets it");
}

#[test]
fn a_double_click_on_a_track_panel_selects_its_items_and_on_its_name_renames_it() {
    let (mut rt, id, _) = setup();
    let mut clock = 1.0;
    let r = rect(&rt, &format!("lane-{}", id.0));
    let blank = (r[0] - 5.0, r[1] + r[3] - 14.0);
    double_with(&mut rt, blank, none(), &mut clock);
    assert_eq!(rt.state.selected_items().len(), 2, "a double click picks every item on it");
    assert_eq!(rt.state.renaming, None);
    let name = format!("track-name-{}", id.0);
    let (x, y) = crate::cursor::middle(&rt, &name);
    rt.pointer_move(x, y);
    settle(&mut rt, &mut clock);
    double_with(&mut rt, (x, y), none(), &mut clock);
    assert_eq!(rt.state.renaming, Some(id), "on its name it renames it");
}
