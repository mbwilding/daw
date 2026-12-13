//! The EQ editor: bands as nodes over the live spectrum. Double-click to add a band, or drag
//! the curve to pull one out of it, drag a band to move it (Shift for fine), scroll to change its Q, right-click for its shape, slope and
//! stereo placement.

pub use daw_gui::editors::eq::*;
use crate::app::State;
use daw_core::TrackId;
use rune_ui::{El, PopupItem, PopupMenu, Tx};

/// Pick a track to shape this one like: its sound and this track's before the EQ are compared
/// and bands added to make up the difference.
pub fn match_button(id: Option<TrackId>, slot: usize, busy: bool) -> El {
    match_action(id, slot, busy, "eq-match", "Match…")
}

pub(super) fn match_action(id: Option<TrackId>, slot: usize, busy: bool, key: &'static str, label: &'static str) -> El {
    use crate::eq_match::{DETAIL, MatchReference};
    daw_gui::fx_kit::action(key, if busy { "Matching…" } else { label }, "Match another track's sound or an audio file's", 96.0).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        if busy {
            return;
        }
        let bands = s.eq_match_bands;
        let detail = DETAIL.iter().fold(PopupMenu::new(), |m, &n| m.item(PopupItem::new(format!("detail:{n}"), format!("{n} bands")).checked(bands == n)));
        let menu = s.project.tracks.iter().filter(|t| Some(t.id) != id && !t.items.is_empty()).fold(PopupMenu::new(), |m, t| m.item(PopupItem::new(format!("track:{}", t.id.0), t.name.clone())));
        let menu = menu.separator().item(PopupItem::new("file", "Audio file…")).submenu("Detail", detail);
        tx.popup_menu(crate::keys::hint(&s.settings, menu), key, move |s: &mut State, picked, tx| {
            let Some((what, n)) = picked.map(|p| p.split_once(':').unwrap_or((p, ""))) else { return };
            let reference = match what {
                "detail" => {
                    s.eq_match_bands = n.parse().unwrap_or(crate::eq_match::MOST);
                    return;
                }
                "file" => {
                    let options = s.audio_file_options("Match an audio file");
                    tx.open_file(options, move |s: &mut State, r, _| {
                        if let Some(path) = s.chosen(r)
                            && let Err(e) = s.eq_match(id, slot, MatchReference::File(path), Some(s.eq_match_bands))
                        {
                            s.notice = Some(e);
                        }
                    });
                    return;
                }
                _ => match n.parse() {
                    Ok(t) => MatchReference::Track(TrackId(t)),
                    Err(_) => return,
                },
            };
            if let Err(e) = s.eq_match(id, slot, reference, Some(s.eq_match_bands)) {
                s.notice = Some(e);
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::Gesture;
    use crate::views::fx_kit::{change, freq_x, listen, read, unlisten};
    use daw_core::fx::{Builtin, Eq, EqBand, FilterShape};
    use rune_ui::{Key, KeyEvent, Mods};

    fn press(s: &mut State, owner: Option<TrackId>, key: Key, mods: Mods) -> bool {
        super::key(s, &KeyEvent { key, mods }, owner, 0)
    }

    fn setup() -> (State, Option<TrackId>) {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "EQ");
        change::<Eq>(&mut s, id, 0, "Bands", Gesture::Step, |e| {
            e.add(EqBand::at(100.0, 3.0));
            e.add(EqBand::at(1000.0, -2.0));
        });
        (s, id)
    }

    #[test]
    fn double_clicking_a_band_again_toggles_it_again() {
        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let range = s.fx_ui.eq_range;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let band = EqBand::at(100.0, 3.0);
        let (x, y) = (r[0] + freq_x(band.freq, r[2]), r[1] + node_y(&band, r[3], range));
        let mut t = 0.0;
        let mut toggles = |rt: &mut rune_ui::Runtime<State>, presses: usize| {
            let mut was = None;
            rt.update(|s, _| was = read::<Eq>(s, id, 0).map(|e| e.bands[0].on));
            for _ in 0..presses {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            t += 1.0;
            rt.frame(t);
            let mut now = None;
            rt.update(|s, _| now = read::<Eq>(s, id, 0).map(|e| e.bands[0].on));
            was.unwrap() != now.unwrap()
        };
        assert!(toggles(&mut rt, 2), "a double-click toggles the band");
        assert!(!toggles(&mut rt, 4), "a second double-click straight after toggles it back");
        assert!(toggles(&mut rt, 2), "and later ones keep toggling");
    }

    #[test]
    fn dragging_the_curve_pulls_a_band_out_of_it() {
        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        let range = s.fx_ui.eq_range;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let used = |rt: &mut rune_ui::Runtime<State>| {
            let mut n = 0;
            rt.update(|s, _| n = read::<Eq>(s, id, 0).map_or(0, |e| e.bands.iter().filter(|b| b.used).count()));
            n
        };
        let x = freq_x(5000.0, r[2]);
        let mut curve = 0.0;
        rt.update(|s, _| curve = read::<Eq>(s, id, 0).map_or(0.0, |e| daw_dsp::eq_response(&e, daw_gui::fx_kit::RATE, &[5000.0], |_| true)[0]));
        let y = r[3] / 2.0 - curve / range * (r[3] / 2.0);
        let (x, y) = (r[0] + x, r[1] + y + 4.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0);
        assert_eq!(used(&mut rt), 2, "a click on the curve adds nothing");
        rt.frame(2.0);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 40.0);
        rt.pointer_up(x, y - 40.0);
        rt.frame(3.0);
        assert_eq!(used(&mut rt), 3, "a drag from it adds a band");
        let mut added = None;
        rt.update(|s, _| added = read::<Eq>(s, id, 0).map(|e| e.bands[2]));
        let b = added.unwrap();
        assert!((b.freq - 5000.0).abs() < 100.0 && b.gain_db > 1.0, "{b:?}");
        rt.pointer_down(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.9);
        rt.pointer_move(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.8);
        rt.pointer_up(r[0] + freq_x(300.0, r[2]), r[1] + r[3] * 0.8);
        rt.frame(4.0);
        assert_eq!(used(&mut rt), 3, "a drag away from the curve adds nothing");
    }

    #[test]
    fn keys_pick_move_solo_and_delete_bands() {
        let (mut s, id) = setup();
        let none = Mods::default();
        assert!(!press(&mut s, id, Key::Left, none), "nothing selected, nothing moves");
        assert!(press(&mut s, id, Key::Tab, none));
        let first = s.fx_ui.eq_band.unwrap();
        assert!(press(&mut s, id, Key::Tab, none));
        assert_ne!(s.fx_ui.eq_band, Some(first));
        assert!(press(&mut s, id, Key::Tab, Mods { shift: true, ..none }));
        assert_eq!(s.fx_ui.eq_band, Some(first));
        let before = read::<Eq>(&s, id, 0).unwrap().bands[first];
        press(&mut s, id, Key::Right, none);
        press(&mut s, id, Key::Up, none);
        press(&mut s, id, Key::Text("s".into()), none);
        let after = read::<Eq>(&s, id, 0).unwrap().bands[first];
        assert!((after.freq / before.freq - 2f32.powf(1.0 / 12.0)).abs() < 1e-3);
        assert!((after.gain_db - before.gain_db - 0.5).abs() < 1e-4);
        assert!(after.solo);
        press(&mut s, id, Key::Delete, none);
        assert!(!read::<Eq>(&s, id, 0).unwrap().bands[first].used);
        assert_eq!(s.fx_ui.eq_band, None);
    }

    #[test]
    fn a_frozen_spectrum_peak_is_grabbed_into_a_band() {
        let n = daw_engine::WATCH_BANDS;
        let at = |f: f32| ((f / daw_engine::WATCH_LOW).log2() / (daw_engine::WATCH_HIGH / daw_engine::WATCH_LOW).log2() * n as f32) as usize;
        let mut spectrum = vec![0.3f32; n];
        for (k, v) in [(-2, 0.4), (-1, 0.5), (0, 0.6), (1, 0.5), (2, 0.4)] {
            spectrum[(at(2000.0) as i32 + k) as usize] = v;
        }
        let found = peaks(&spectrum);
        assert_eq!(found.len(), 1, "{found:?}");
        let [f, v, q] = found[0];
        assert!((f / 2000.0 - 1.0).abs() < 0.05 && v == 0.6 && q > 1.0, "{found:?}");

        let (mut s, id) = setup();
        s.selected = id;
        s.dock = crate::app::Dock::Fx;
        s.fx_focus = Some(0);
        s.fx_ui.grab_peaks = found;
        let mut rt = crate::cursor::window(s);
        let r = crate::cursor::rect(&rt, "fx-display");
        let (x, y) = (r[0] + freq_x(f, r[2]), r[1] + r[3] * (1.0 - v));
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 40.0);
        rt.pointer_up(x, y + 40.0);
        rt.frame(1.0);
        let mut added = None;
        rt.update(|s, _| added = read::<Eq>(s, id, 0).map(|e| e.bands[2]));
        let b = added.unwrap();
        assert!(b.used && (b.freq / f - 1.0).abs() < 0.02 && b.gain_db < -1.0 && (b.q - q).abs() < 1e-3, "dragging a peak down cuts it: {b:?}");
    }

    #[test]
    fn adaptive_is_per_band_and_undoable() {
        let (mut s, id) = setup();
        for action in ["dynamic", "spectral", "adaptive"] {
            act(&mut s, id, 0, 1, action);
        }
        let e = read::<Eq>(&s, id, 0).unwrap();
        assert!(e.bands[1].is_spectral() && e.bands[1].adaptive);
        assert!(!e.bands[0].adaptive);
        s.undo();
        let b = read::<Eq>(&s, id, 0).unwrap().bands[1];
        assert!(b.is_spectral() && !b.adaptive);
    }

    #[test]
    fn bands_copy_paste_and_keep_a_slope_their_shape_can_take() {
        let (mut s, id) = setup();
        act(&mut s, id, 0, 1, "copy");
        act(&mut s, id, 0, 0, "paste");
        let e = read::<Eq>(&s, id, 0).unwrap();
        assert_eq!(e.bands[0].freq, e.bands[1].freq, "pasted over the first");
        act(&mut s, id, 0, 0, "shape:0");
        act(&mut s, id, 0, 0, "slope:6");
        let k = FilterShape::ALL.iter().position(|x| *x == FilterShape::Bell).unwrap();
        act(&mut s, id, 0, 0, &format!("shape:{k}"));
        let b = read::<Eq>(&s, id, 0).unwrap().bands[0];
        assert_eq!((b.shape, b.slope_db()), (FilterShape::Bell, 12.0), "a bell is never gentler than 12 dB/oct");
        act(&mut s, id, 0, 0, "slope:48");
        assert_eq!(read::<Eq>(&s, id, 0).unwrap().bands[0].slope, 48, "and can be steeper");
    }

    #[test]
    fn a_sketch_adds_bands_in_one_step() {
        let (mut s, id) = setup();
        let before = read::<Eq>(&s, id, 0).unwrap().bands.iter().filter(|b| b.used).count();
        let added = s.eq_sketch_apply(id, 0, &[[2000.0, 0.0], [4000.0, -8.0], [8000.0, 0.0]]);
        assert!(added > 0);
        assert_eq!(read::<Eq>(&s, id, 0).unwrap().bands.iter().filter(|b| b.used).count(), before + added);
        assert_eq!(s.history.undo_label(), Some("Sketch"));
    }

    #[test]
    fn spectral_delta_is_momentary_inside_a_container() {
        let mut s = State::new();
        let eq = daw_core::FxSlot::builtin(Builtin::Eq(Eq::tame_resonances()));
        s.project.master.fx = vec![daw_core::FxSlot::container(vec![eq]), daw_core::FxSlot::builtin(Builtin::Utility(Default::default()))];
        daw_core::FxSlot::number(&mut s.project.master.fx);
        s.show_fx(None, 0);
        s.fx_inside = Some((None, vec![s.project.master.fx[0].id]));
        s.fx_full = true;
        let before = s.project.clone();
        let revision = s.history.revision();
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);
        let (x, y) = crate::cursor::middle(&rt, "eq-spectral-delta");
        rt.pointer_down(x, y);
        rt.frame(0.2);
        assert_eq!(rt.state.project.master.fx.len(), 2);
        assert!(read::<Eq>(&rt.state, None, 0).unwrap().spectral_delta);
        rt.pointer_up(x, y + 100.0);
        rt.frame(0.3);
        assert_eq!(rt.state.project, before);
        assert_eq!(rt.state.history.revision(), revision);
    }

    #[test]
    fn listening_leaves_no_trace() {
        let (mut s, id) = setup();
        let label = s.history.undo_label().map(str::to_string);
        let before = read::<Eq>(&s, id, 0).unwrap();
        listen(&mut s, id, 0, |b| {
            if let Builtin::Eq(e) = b {
                e.bands[0].solo = true;
            }
        });
        listen(&mut s, id, 0, |b| {
            if let Builtin::Eq(e) = b {
                e.bands[0].freq = 5000.0;
            }
        });
        assert!(read::<Eq>(&s, id, 0).unwrap().bands[0].solo);
        unlisten(&mut s);
        let after = read::<Eq>(&s, id, 0).unwrap();
        assert_eq!(after.bands[0].freq, before.bands[0].freq);
        assert!(!after.bands[0].solo);
        assert_eq!(s.history.undo_label().map(str::to_string), label);
    }
}
