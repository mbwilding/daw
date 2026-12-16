//! The master occupies a fixed row at the top of the arrange view:
//! a header with what applies to the master, then its automation lanes. It stays put above
//! the tracks as they scroll. Clicking it selects it, and
//! media dropped on it goes on a new track, as nothing but envelopes can go on the master.

use super::arrange::{FADER_ROW_H, READOUT_W};
use super::automation::{master_color, master_height, master_rows};
use super::devices::Target;
use crate::app::State;
use crate::kit::{self, Bipolar, chip};
use crate::theme::*;
use daw_core::Edit;
use rune_ui::{El, col, el, row, text};

/// The line under the master's lanes, setting it apart from the tracks.
const SEP_H: f32 = 3.0;

/// How tall the master's row and its lanes are, the row `row_h` tall.
pub fn height(s: &State, row_h: f32) -> f32 {
    row_h + master_height(&s.project.master) + SEP_H
}

/// The master's row `row_h` tall with its lanes under it, `width` across the timeline.
pub fn view(s: &State, row_h: f32, width: f32, overview: El) -> El {
    let hovered = s.device_hover == Some(Target::Master);
    let head = row()
        .key("master-row")
        .w_full()
        .h(row_h)
        .on_press(|s: &mut State| s.select_master())
        .on_secondary_press(|s: &mut State, at, tx| {
            s.select_master();
            super::menus::master_context(s, at, tx)
        })
        .child(header(s))
        .child(super::arrange::new_track_drops(super::arrange::master_navigation(el().key("master-lane").grow(1.0).h_full().clip_rounded(0.).fill(fg(0.015)).child(overview)), Target::Master))
        .child(el().absolute(0.0, row_h - 1.0).w_full().h(1.0).fill(fg(0.05)))
        .children(hovered.then(|| el().absolute(0.0, 0.0).w_full().h(row_h).fill(CYAN().alpha(0.06)).border(1.5, CYAN().alpha(0.6)).motion(rune_ui::Spring::NONE)));
    super::arrange::pinned_navigation(col()
        .key("master-box")
        .w_full()
        .child(super::devices::target(head, Target::Master))
        .children(master_rows(s, s.track_panel_width(), width))
        .child(el().w_full().h(SEP_H).fill(fg(0.08))))
}

fn header(s: &State) -> El {
    let m = &s.project.master;
    let color = master_color();
    let selected = s.master_selected();
    let meter = &s.lives.master;
    let pan = m.pan;
    let title = row()
        .gap(6.0)
        .center_y()
        .child(super::plugin_status::warning(s, None).unwrap_or_else(|| el().w(18.0)))
        .child(text("MASTER").font(NAME).color(if m.mute { DIM() } else { TEXT() }).truncate().grow(1.0).min_w(0.0))
        .child(super::mixer::master_output_label(s, SMALL).max_w(90.0))
        .child(kit::knob("hpan-master", Bipolar { value: pan, reset: 0.0, size: 18.0 }, color, "Master pan", &kit::pan_text(pan), |s: &mut State, pan, g| s.gesture("Pan", Edit::MasterPan { pan }, g))
            .on_wheel(|s: &mut State, e: rune_ui::WheelEvent, _| super::strip::knob_wheel(s, "fader-wheel-tcp", None, crate::track_selection::Control::Pan, &e)));
    let toggles = row()
        .gap(3.0)
        .child(super::strip::master_buttons(s, &|k| format!("arrange-{k}"), 86.0))
        .child(super::arrange::auto_chip_for(s, None, "master", m.auto_mode, m.show_automation))
        .child(super::fx_chain::strip_power(None, m.fx_bypass, m.fx.is_empty()))
        .child(super::fx_chain::fx_button("fx-master-row", &m.fx, m.fx_bypass, "Open master FX or add the first effect", 28.0)
            .on_press(|s: &mut State, tx: &mut rune_ui::Tx| s.open_chain_button(None, true, tx))
            .on_secondary_press(|s: &mut State, _, tx| s.open_chain_button(None, false, tx)))
        .child(
            chip("io-master-row", "I/O", !m.outputs.is_empty(), TEAL(), "Master outputs; right click to add one", 30.0)
                .on_press(|s: &mut State| s.io_window = Some(None))
                .on_secondary_press(|s: &mut State, at, tx| super::track_io::add_menu(s, None, at, tx)),
        );
    let readout = text("−∞")
        .key("db-master")
        .font(SCALE)
        .color(FAINT())
        .w(READOUT_W)
        .live_text(&meter.readout)
        .role("button")
        .label("Master peak: click to reset")
        .on_press(|s: &mut State| s.lives.master.reset());
    let width = s.track_panel_width() - 4.0 - 6.0 - 10.0 - 24.0 - 6.0 - READOUT_W;
    let fader = kit::hfader("hfader-master", m.volume_db, FADER_ROW_H, color, "Master volume", |s: &mut State, db, g| s.gesture("Volume", Edit::MasterVolume { db }, g))
        .on_wheel(|s: &mut State, e: rune_ui::WheelEvent, _| super::strip::fader_wheel(s, "fader-wheel-tcp", None, &e));
    let level = row()
        .w(width)
        .h(FADER_ROW_H)
        .child(kit::meter::horizontal(&meter.mono, width, 3.0, color).absolute(0.0, FADER_ROW_H - 3.0))
        .child(super::strip::clip_light("clip-master-row".into(), meter, 6.0, None).absolute(width - 6.0, 0.0))
        .child(fader);
    let body = col()
        .gap(5.0)
        .child(title)
        .child(row().center_y().child(toggles))
        .child(row().pl(24.0).gap(6.0).center_y().child(level).child(readout));
    row()
        .w(s.track_panel_width())
        .h_full()
        .fill(if selected { STRIP_MASTER().mix(color, 0.14) } else { STRIP_MASTER().alpha(0.55) })
        .children(selected.then(|| el().key("master-picked").absolute(0.0, 0.0).w(s.track_panel_width()).h_full().border(1.0, color.alpha(0.55))))
        .child(el().w(4.0).h_full().fill(color).opacity(if m.mute { 0.35 } else { 1.0 }).box_shadow(glow(color, if selected { 18.0 } else { 10.0 }, 0.8)))
        .child(col().grow(1.0).min_w(0.0).pl(6.0).pr(10.0).py(6.0).justify_center().child(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::Gesture;
    use crate::views::curve::LaneId;
    use crate::views::menus::{Cmd, run};
    use daw_core::{Mode, Point, Target};

    fn master_points(s: &State, i: usize) -> Vec<(f64, f64)> {
        s.project.master.automation[i].curve.points.iter().map(|p| (p.at, p.value)).collect()
    }

    fn click(rt: &mut rune_ui::Runtime<State>, [x, y]: [f32; 2], t: f64) {
        rt.pointer_move(x, y);
        rt.frame(t);
        rt.pointer_down(x, y);
        rt.frame(t + 0.02);
        rt.pointer_up(x, y);
        rt.frame(t + 0.2);
    }

    #[test]
    fn strip_switches_bypass_only_their_own_chain() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.add_fx(Some(id), "EQ");
        s.add_fx(None, "Compressor");
        s.add_track();
        let empty = format!("fx-{}", s.project.tracks[1].id.0);
        let mut rt = crate::cursor::window(s);
        let button = |rt: &rune_ui::Runtime<State>, key: &str| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap()
        };
        for (k, suffix) in [0, id.0].into_iter().enumerate() {
            let key = format!("strip-fx-power-{suffix}");
            let fx = if k == 0 { "fx-master-row".to_string() } else { format!("fx-{suffix}") };
            let dot = crate::cursor::rect(&rt, &key);
            let active = button(&rt, &fx);
            assert!(dot[0] + dot[2] <= active.rect[0]);
            let (x, y) = crate::cursor::middle(&rt, &key);
            click(&mut rt, [x, y], 1.0 + k as f64);
            assert!(rt.state.project.master.fx_bypass);
            assert_eq!(rt.state.project.tracks[0].fx_bypass, k == 1);
            rt.frame(0.6);
            let bypassed = button(&rt, &fx);
            assert_eq!(dot, crate::cursor::rect(&rt, &key));
            assert_eq!(active.rect, bypassed.rect);
            assert_ne!(active.fill, bypassed.fill);
            assert_ne!(button(&rt, &empty).border_color, bypassed.border_color);
            assert_eq!(bypassed.label.as_deref(), Some("Open bypassed FX chain"));
        }
    }

    #[test]
    fn master_navigation_keeps_the_anchor_and_forwards_vertical_swipes() {
        use rune_ui::{WheelEvent, MagnifyEvent};
        let mut s = State::new();
        for _ in 0..20 { s.add_track(); }
        let mut rt = crate::cursor::window(s);
        let (x, y) = crate::cursor::middle(&rt, "master-lane");
        let before = rt.state.bars;
        rt.wheel_event(WheelEvent::new(0., -120.).at(x, y).mods(crate::cursor::mods(true, false, false)).notch(true));
        rt.frame(0.05);
        assert!(rt.state.lives.rows_y.get() > 0.);
        assert_eq!(rt.state.bars, before);
        rt.wheel_event(WheelEvent::new(0., 120.).at(x, y).mods(crate::cursor::mods(true, false, false)).notch(true));
        rt.frame(0.1);
        assert!(rt.state.lives.rows_y.get() < 1.);
        let anchor = rt.state.view + before as f64 * 0.5;
        rt.wheel_event(WheelEvent::new(0., 120.).at(x, y).notch(true));
        rt.frame(0.2);
        assert!(rt.state.bars < before);
        assert!((rt.state.view + rt.state.bars as f64 * 0.5 - anchor).abs() < 0.05);
        let zoom = rt.state.bars;
        rt.magnify_event(MagnifyEvent::new(0.25).at(x, y));
        rt.frame(0.3);
        assert!(rt.state.bars < zoom);
        let left = rt.state.view;
        rt.wheel_xy(x, y, -80., 0.);
        rt.frame(0.4);
        assert!(rt.state.view > left);
        let mut swipe = WheelEvent::new(0., -80.).at(x, y);
        swipe.precise = true;
        rt.wheel_event(swipe);
        rt.frame(0.6);
        rt.frame(0.9);
        assert!(rt.state.lives.rows_y.get() > 0.);
        let (x, y) = crate::cursor::middle(&rt, "hfader-master");
        rt.wheel_event(WheelEvent::new(0., 120.).at(x, y).mods(crate::cursor::mods(true, false, false)).notch(true));
        rt.frame(1.);
        assert!(rt.state.zoom_height().is_some_and(|h| h > super::super::arrange::ROW_H));
        assert_eq!(rt.state.project.master.volume_db, 0.);
    }

    #[test]
    fn the_lane_code_edits_the_masters_lanes_and_one_undo_takes_each_back() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        assert!(!s.project.master.hide_in_arrange, "shown at the top of the track panel by default");
        s.add_lane(None, Target::Volume);
        s.add_lane(None, Target::Width);
        s.add_lane(None, Target::Pan);
        let m = &s.project.master;
        assert!(m.show_automation, "adding a lane shows them");
        assert_eq!(m.automation.iter().map(|l| l.target).collect::<Vec<_>>(), vec![Target::Volume, Target::Pan], "the master has no width");
        assert!(s.project.tracks.iter().all(|t| t.automation.is_empty()));
        s.lane_set(LaneId::Auto(None, 0), vec![Point::new(0.0, -12.0), Point::new(4.0, 0.0)], Gesture::Step);
        assert_eq!(master_points(&s, 0), vec![(0.0, -12.0), (4.0, 0.0)]);
        assert_eq!(s.auto_text(LaneId::Auto(None, 1), 0.0), "Center");
        s.selection = Some((1.0, 2.0));
        s.insert_auto_item(None, 0, 0.0);
        assert_eq!(s.auto_item(None, 0, 0).map(|it| (it.position, it.length)), Some((1.0, 1.0)));
        s.lane_set(LaneId::AutoItem(None, 0, 0), vec![Point::new(1.0, -30.0)], Gesture::Step);
        assert_eq!(s.project.master.automation[0].value_at(1.5), Some(-30.0), "the item plays in place of the line");
        s.undo();
        s.undo();
        assert!(s.project.master.automation[0].items.is_empty());
        run(&mut s, Cmd::parse("master-auto-mode-touch").unwrap());
        assert_eq!(s.project.master.auto_mode, Mode::Touch);
        run(&mut s, Cmd::parse("master-automation").unwrap());
        assert!(!s.project.master.show_automation);
        assert_eq!(s.history.undo_label(), Some("Hide automation"));
    }

    #[test]
    fn the_masters_row_draws_its_lanes_takes_points_and_moves_its_fader() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.add_lane(None, Target::Volume);
        let mut rt = crate::cursor::window(s);
        for key in ["hpan-master", "arrange-master-mute", "arrange-master-mono", "auto-master", "fx-master-row", "io-master-row", "auto-add-master"] {
            crate::cursor::rect(&rt, key);
        }
        let r = crate::cursor::rect(&rt, "auto-lane-master-0");
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods { shift: true, ..Default::default() }));
        click(&mut rt, [r[0] + r[2] * 0.3, r[1] + r[3] / 2.0], 0.1);
        rt.physical_input(rune_ui::PhysicalInput::Modifiers(rune_ui::Mods::default()));
        let r = crate::cursor::rect(&rt, "hfader-master");
        let at = [r[0] + r[2] * (1.0 - crate::kit::scale::db_to_top(0.0)), r[1] + r[3] / 2.0];
        rt.pointer_move(at[0], at[1]);
        rt.frame(0.5);
        rt.pointer_down(at[0], at[1]);
        rt.frame(0.52);
        for k in 1..=8 {
            rt.pointer_move(at[0] - 6.0 * k as f32, at[1]);
            rt.frame(0.52 + k as f64 / 60.0);
        }
        rt.pointer_up(at[0] - 48.0, at[1]);
        rt.frame(1.0);
        let r = crate::cursor::rect(&rt, "auto-master");
        click(&mut rt, [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], 1.1);
        rt.update(|s, _| {
            let m = &s.project.master;
            assert_eq!(m.automation[0].curve.points.len(), 1, "a Shift click on the lane adds a point");
            assert!(m.volume_db < -1.0, "{}", m.volume_db);
            assert!(!m.show_automation, "the chip hides the lanes");
        });
    }

    fn keyed(s: State) -> rune_ui::Runtime<State> {
        let mut rt = crate::cursor::window(s);
        rt.on_key = Some(crate::app::on_key);
        rt
    }

    fn has(rt: &rune_ui::Runtime<State>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn press(rt: &mut rune_ui::Runtime<State>, key: rune_ui::Key, mods: rune_ui::Mods, clock: &mut f64) {
        rt.key(rune_ui::KeyEvent { key, mods });
        settle(rt, clock);
    }

    fn settle(rt: &mut rune_ui::Runtime<State>, clock: &mut f64) {
        for _ in 0..30 {
            *clock += 0.05;
            rt.frame(*clock);
        }
    }

    #[test]
    fn the_master_shows_in_the_track_panel_and_mixer_until_each_toggle_hides_it_for_this_person() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let first = s.project.tracks[0].id;
        let mut rt = keyed(s);
        let mut clock = 0.1;
        assert!(has(&rt, "master-row") && has(&rt, "dock-strip-master"), "both shown by default");
        let ctrl_alt = rune_ui::Mods { cmd: true, ctrl: true, alt: true, ..Default::default() };
        press(&mut rt, rune_ui::Key::Command('m'), ctrl_alt, &mut clock);
        assert!(rt.state.project.master.hide_in_arrange, "Ctrl+Alt+M, as the View > Master track");
        assert_eq!(rt.state.history.undo_label(), Some("Hide master track"));
        assert!(!has(&rt, "master-row") && has(&rt, "dock-strip-master"));
        rt.update(|s, _| {
            run(s, Cmd::parse("toggle-master-mixer").unwrap());
        });
        settle(&mut rt, &mut clock);
        assert!(!has(&rt, "dock-strip-master") && has(&rt, &format!("dock-strip-mute-{}", first.0)), "the tracks' strips stay");
        let personal = [daw_core::Edit::MasterShowInArrange { on: true }, daw_core::Edit::MasterShowInMixer { on: true }];
        assert!(personal.iter().all(|e| e.scope() == daw_core::Scope::Personal), "never sent to collaborators");
        rt.update(|s, _| {
            s.undo();
            s.undo();
        });
        settle(&mut rt, &mut clock);
        assert!(has(&rt, "master-row") && has(&rt, "dock-strip-master"));
        rt.update(|s, _| {
            run(s, Cmd::parse("toggle-master-track").unwrap());
            run(s, Cmd::parse("master-automation").unwrap());
        });
        assert!(!rt.state.project.master.hide_in_arrange && rt.state.project.master.show_automation, "showing its lanes brings the row back");
    }

    #[test]
    fn master_preview_seeks_and_selects_time_without_inserting_items() {
        use daw_core::settings::Clicked;
        use super::super::arrange::secs_at;
        let mut s = State::new();
        crate::demo::midi(&mut s);
        let mut rt = crate::cursor::window(s);
        let [x, y, w, h] = crate::cursor::rect(&rt, "master-lane");
        let (a, b, y) = (w * 0.043, w * 0.18, y + h / 2.);
        let (start, end) = (secs_at(&rt.state, a), secs_at(&rt.state, b));
        let counts = |s: &State| s.project.tracks.iter().map(|t| t.items.len()).collect::<Vec<_>>();
        let before = counts(&rt.state);
        click(&mut rt, [x + a, y], 0.1);
        assert_eq!(rt.state.cursor, start);
        assert!(rt.state.master_selected());
        click(&mut rt, [x + a, y], 0.32);
        assert_eq!(counts(&rt.state), before);
        rt.pointer_down(x + b, y);
        rt.frame(0.8);
        rt.pointer_move(x + a, y);
        rt.frame(0.9);
        rt.pointer_up(x + a, y);
        rt.frame(1.);
        assert_eq!(rt.state.selection, Some((start, end)));
        assert_eq!(rt.state.cursor, start);
        assert_eq!(counts(&rt.state), before);
        rt.state.playing = true;
        for (time, seek) in [(1.5, false), (2., true)] {
            *rt.state.settings.seek_on_click.on(Clicked::Tracks) = seek;
            click(&mut rt, [x + b, y], time);
            assert_eq!(rt.state.cursor, end);
            assert_eq!(rt.state.cursor_apart, !seek);
        }
    }

    #[test]
    fn clicking_the_master_selects_it_and_the_next_track_key_goes_down_to_track_one() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let ids: Vec<daw_core::TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        s.select_tracks(&[ids[1]]);
        let mut rt = keyed(s);
        let mut clock = 0.1;
        let lane = crate::cursor::rect(&rt, "master-lane");
        click(&mut rt, [lane[0] + lane[2] / 2.0, lane[1] + lane[3] / 2.0], clock);
        clock += 0.3;
        assert!(rt.state.master_selected() && rt.state.selected_tracks().is_empty(), "the master alone");
        assert!(has(&rt, "master-picked"));
        let ctrl_alt = rune_ui::Mods { cmd: true, ctrl: true, alt: true, ..Default::default() };
        press(&mut rt, rune_ui::Key::Up, ctrl_alt, &mut clock);
        assert!(rt.state.master_selected(), "nothing above the master");
        press(&mut rt, rune_ui::Key::Down, ctrl_alt, &mut clock);
        assert_eq!((rt.state.selected, rt.state.master_selected()), (Some(ids[0]), false));
        assert!(!has(&rt, "master-picked"));
        press(&mut rt, rune_ui::Key::Up, ctrl_alt, &mut clock);
        assert_eq!(rt.state.selected, Some(ids[0]), "the previous track stays on track 1");
    }

    #[test]
    fn media_dropped_on_the_master_goes_on_a_new_track_and_a_track_dragged_onto_it_lands_first_at_the_top_level() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let n = s.project.tracks.len();
        let last = s.project.tracks[1].id;
        let mut rt = keyed(s);
        let mut clock = 0.1;
        let lane = crate::cursor::rect(&rt, "master-lane");
        rt.drop_files(vec![std::path::PathBuf::from("cover.png")], Some((lane[0] + 200.0, lane[1] + lane[3] / 2.0)));
        settle(&mut rt, &mut clock);
        let p = &rt.state.project;
        assert_eq!(p.tracks.len(), n + 1, "a new track, as dropping below the tracks makes");
        assert_eq!(p.tracks[n].items.len(), 1);
        assert!(p.tracks[..n].iter().all(|t| t.items.iter().all(|i| i.take().is_none_or(|k| k.name != "cover.png"))));
        let head = crate::cursor::rect(&rt, &format!("row-{}", last.0));
        let row = crate::cursor::rect(&rt, "master-row");
        crate::cursor::drag_with(&mut rt, (head[0] + 60.0, head[1] + 10.0), (0.0, row[1] + row[3] / 2.0 - head[1] - 10.0), rune_ui::Mods::default(), &mut clock);
        let p = &rt.state.project;
        assert_eq!(p.tracks[0].id, last, "above track one is as high as a track goes");
        assert_eq!(p.routing().depth(last), 0, "never inside the master");
    }
}
