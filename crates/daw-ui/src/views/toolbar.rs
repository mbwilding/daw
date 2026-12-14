use super::menus;
use crate::app::State;
use crate::kit::{self, icon, icon_button, pill, vrule};
use crate::theme::*;
use daw_core::tempo;
use rune_ui::{El, PopupMenu, Tx, col, el, row, text};

pub(crate) const READOUT_H: f32 = 56.0;
fn button_side(compact: bool) -> f32 {
    if compact { 36.0 } else { 42.0 }
}

fn logo(compact: bool) -> El {
    row().size(button_side(compact), button_side(compact)).center().gap(2.0).radius(11.0).gradient(hex(0x1A2030), hex(0x0E1118)).border(1.0, fg(0.1)).children(
        [(CYAN(), 10.0), (VIOLET(), 18.0), (TEAL(), 13.0), (hex(0xFF5C8A), 7.0)].into_iter().map(|(c, h)| el().size(3.0, h).radius(1.5).fill(c).box_shadow(glow(c, 6.0, 0.8))),
    )
}

fn menu_bar(full: bool) -> El {
    if !full {
        return row()
            .key("menu-all")
            .size(34.0, 34.0)
            .center()
            .radius(8.0)
            .hover_fill(fg(0.06))
            .role("button")
            .label("Menu")
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.refresh_menu_sources();
                let menu = menus::MENUS.iter().fold(PopupMenu::new(), |m, name| m.submenu(*name, menus::build(s, name)));
                tx.popup_menu(crate::keys::hint(&s.settings, menu), "menu-all", |s: &mut State, picked, tx| {
                    if let Some(id) = picked {
                        menus::pick(s, id, tx);
                    }
                });
            })
            .child(icon::MENU.el(16.0, MENU()));
    }
    row().children(menus::MENUS.iter().map(|&name| {
        let key = format!("menu-{name}");
        let anchor = key.clone();
        row()
            .key(key)
            .px(7.0)
            .py(6.0)
            .radius(6.0)
            .hover_fill(fg(0.06))
            .role("button")
            .label(name)
            .on_press(move |s: &mut State, tx: &mut Tx| menus::open(s, name, anchor.clone(), tx))
            .on_hover_change(move |s: &mut State, inside, tx| {
                // With a menu bar menu open, pointing at another title opens that one instead.
                if inside {
                    s.refresh_menu_sources();
                    if crate::popup::anchor(s).is_some_and(|a| a != "menu-all" && a.strip_prefix("menu-").is_some_and(|current| current != name)) {
                        menus::open(s, name, format!("menu-{name}"), tx);
                        return;
                    }
                }
                tx.live_only();
            })
            .child(text(name).font(BODY).color(MENU()))
    }))
}

fn transport(s: &State, compact: bool) -> El {
    let size = [button_side(compact); 2];
    let playing = s.playing;
    row()
        .gap(6.0)
        .child(icon_button("to-start", icon::TO_START, size, None, "Go to start").on_press(|s: &mut State| s.seek(0.0)).on_secondary_press(transport_context))
        .child(icon_button("stop", icon::STOP, size, None, "Stop").on_press(|s: &mut State| s.stop()).on_secondary_press(transport_context))
        .child(icon_button("play", if playing { icon::PAUSE } else { icon::PLAY }, size, playing.then_some(CYAN()), if playing { "Pause" } else { "Play" }).on_press(|s: &mut State| s.play_pause()).on_secondary_press(transport_context))
        .child(icon_button("record", icon::RECORD, size, s.is_recording().then_some(REC()), if s.is_recording() { "Stop recording (Ctrl+R)" } else { "Record (Ctrl+R)" }).on_press(|s: &mut State| s.toggle_record()).on_secondary_press(transport_context))
        .child(icon_button("loop", icon::LOOP, size, s.project.looping.then_some(AMBER()), "Loop").on_press(|s: &mut State| s.toggle_loop()).on_secondary_press(transport_context))
        .child(ripple_button(s, size))
        .child(icon_button("metronome", icon::METRONOME, size, s.project.metronome.then_some(VIOLET()), "Metronome").help("Metronome: right click for its sound").on_press(|s: &mut State| s.toggle_metronome()).on_secondary_press(|s: &mut State, _, _| s.metronome_open = !s.metronome_open))
}

/// The transport buttons' right click menu, as REAPER's: the Transport menu.
fn transport_context(s: &mut State, at: rune_ui::PointerPress, tx: &mut Tx) {
    menus::show(s, menus::transport_menu(s), at, tx);
}

/// Ripple editing, as REAPER's toolbar button: click to step off, per track and all tracks
/// (Alt+P), right click for what it moves.
fn ripple_button(s: &State, size: [f32; 2]) -> El {
    use daw_core::ripple::Mode;
    let mode = s.project.ripple.mode;
    let (face, tint) = match mode {
        Mode::Off => (icon::RIPPLE_ONE, None),
        Mode::PerTrack => (icon::RIPPLE_ONE, Some(TEAL())),
        Mode::AllTracks => (icon::RIPPLE_ALL, Some(TEAL())),
    };
    icon_button("ripple", face, size, tint, mode.label())
        .help(format!("{}: click to change (Alt+P), right click for options", mode.label()))
        .on_press(|s: &mut State| s.set_ripple(None))
        .on_secondary_press(|s: &mut State, at, tx: &mut Tx| {
            tx.popup_menu(crate::keys::hint(&s.settings, menus::ripple_menu(s)), at, |s: &mut State, picked, tx| {
                if let Some(id) = picked {
                    menus::pick(s, id, tx);
                }
            });
        })
}

fn time(s: &State, compact: bool) -> El {
    let t = &s.project.tempo;
    let qn = t.qn_at(s.cursor);
    let index = t.points().take_while(|p| p.at <= qn).count().saturating_sub(1);
    let tap = row()
        .key("tap-tempo")
        .px(8.0)
        .py(4.0)
        .radius(6.0)
        .hover_fill(fg(0.08))
        .role("button")
        .label("Tap tempo")
        .help("Tap in time to set the tempo")
        .on_press(|s: &mut State| s.tap_tempo())
        .child(text("TAP").font(TINY).color(FAINT()));
    let bpm = t.points().nth(index).map_or(t.bpm, |p| p.value);
    row()
        .key("time-panel")
        .h(READOUT_H)
        .gap(if compact { 7.0 } else { 16.0 })
        .py(7.0)
        .px(if compact { 8.0 } else { 16.0 })
        .radius(11.0)
        .fill(WELL())
        .border(1.0, fg(0.07))
        .center_y()
        .child(col().gap(4.0).w(128.0).child(text("1.1.000").key("bbt").font(MONO_BIG).color(CYAN_TEXT()).live_text(&s.lives.bbt)).child(clock(s)))
        .child(vrule(34.0))
        .child(tempo_control(s, bpm))
        .child(tap)
        .child(vrule(34.0))
        .child(rate(s))
}

pub(crate) struct TempoInput {
    edit: rune_ui::TextEdit,
    signature_at: Option<f64>,
}

fn start_input(s: &mut State, tx: &mut Tx, value: String, signature_at: Option<f64>) {
    let mut edit = rune_ui::TextEdit::new(value);
    edit.anchor = 0;
    edit.focused = true;
    s.tempo_input = Some(TempoInput { edit, signature_at });
    tx.focus("tempo-input", false);
}

fn submit_input(s: &mut State) {
    let Some(input) = s.tempo_input.take() else { return };
    let value = input.edit.text.trim();
    if let Some(at) = input.signature_at {
        s.enter_signature(value, at);
    } else {
        s.enter_bpm(value, None);
    }
}

fn tempo_control(s: &State, bpm: f64) -> El {
    let number = text("120.00").key("bpm").font(MONO_MID).color(TEXT()).live_text(&s.lives.bpm);
    let unit = text("BPM · 4/4").font(TINY).color(FAINT()).live_text(&s.lives.bpm_unit);
    if let Some(input) = &s.tempo_input {
        let signature = input.signature_at.is_some();
        let field = rune_ui::text_input(&input.edit, MONO).key("tempo-input").single_line().w(64.0).px(3.0)
            .radius(4.0).border(1.0, CYAN()).color(TEXT()).label(if signature { "Time signature" } else { "Tempo in BPM" })
            .on_edit(|s: &mut State| s.tempo_input.as_mut().map_or(&mut s.spare_edit, |input| &mut input.edit));
        let field = kit::field::rename(field, submit_input, |s: &mut State| s.tempo_input = None);
        return if signature { col().gap(2.0).child(number).child(field) } else { col().gap(2.0).child(field).child(unit) };
    }
    let speed = kit::drag_number("tempo", bpm, kit::NumberRange { per_point: 0.25, min: tempo::MIN_BPM, max: tempo::MAX_BPM, reset: 120.0 }, col().child(number), "Tempo", |s: &mut State, bpm, g| {
        s.gesture("Tempo", s.tempo_here(bpm), g)
    }).help("Drag to adjust tempo, double click to type BPM, Alt+click to reset to 120")
        .on_double_press(move |s: &mut State, tx: &mut Tx| start_input(s, tx, format!("{bpm:.2}"), None))
        .on_press(|s: &mut State, tx: &mut Tx| {
            if tx.mods().alt {
                s.edit("Reset tempo", s.tempo_here(120.0));
            }
        });
    let t = &s.project.tempo;
    let (at, _, num, den) = t.signature_run(t.qn_at(s.cursor));
    let meter = row().key("time-signature").h(18.0).center_y().radius(4.0).hover_fill(fg(0.1)).child(unit)
        .role("button").focusable(true).label("Time signature")
        .help("Double click to type the time signature at the edit cursor, Alt+click to reset to 4/4")
        .on_double_press(move |s: &mut State, tx: &mut Tx| start_input(s, tx, format!("{num}/{den}"), Some(at)))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.mods().alt {
                s.set_signature(at, Some((4, 4)));
            }
        });
    col().gap(1.0).child(speed).child(meter)
}

/// The transport's second clock, in the unit chosen by right clicking it, as REAPER's time
/// display.
fn clock(s: &State) -> El {
    text("00:00.000")
        .key("clock")
        .font(MONO)
        .color(FAINT())
        .live_text(&s.lives.clock)
        .role("button")
        .label("Time display")
        .help("Right click to show minutes and seconds, seconds, samples, timecode or frames")
        .on_secondary_press(|s: &mut State, at, tx: &mut Tx| {
            tx.popup_menu(crate::keys::hint(&s.settings, menus::clock_menu(s)), at, |s: &mut State, picked, _| {
                if let Some(cmd) = picked.and_then(menus::Cmd::parse) {
                    menus::run(s, cmd);
                }
            });
        })
}

/// Drag the number to change speed. The label below chooses how audio pitch follows it.
fn rate(s: &State) -> El {
    let r = s.play_rate;
    let lane = s.project.rate_lane().is_some();
    let shown = if lane { s.rate_at(s.cursor) as f32 } else { r };
    let off = (shown - 1.0).abs() > 1e-3;
    let keep = s.project.preserve_pitch;
    let face = col().w(46.0).child(text(format!("{shown:.2}x")).font(MONO_MID)
        .color(if lane { VIOLET() } else if off { AMBER_TEXT() } else { TEXT() }));
    let number = kit::drag_number("play-rate", r as f64, kit::NumberRange { per_point: 0.01, min: daw_engine::MIN_RATE as f64, max: daw_engine::MAX_RATE as f64, reset: 1.0 }, face, "Play rate", |s: &mut State, v, _| s.set_play_rate(v as f32))
        .help(if lane { "The master play rate lane controls playback speed" } else { "Drag for 0.10x to 4.00x, double click for 1.00x, right click to switch pitch mode" })
        .on_secondary_press(|s: &mut State, _, _| s.toggle_preserve_pitch());
    let mode = row().key("rate-mode").size(46.0, 18.0).center_y().gap(3.0).radius(4.0).hover_fill(fg(0.1))
        .role("button").focusable(true).label(if keep { "Rate: preserve pitch" } else { "Tape: pitch follows speed" })
        .help("Choose whether playback speed changes audio pitch")
        .child(text(if lane { "LANE" } else if keep { "RATE" } else { "TAPE" }).font(TINY).color(if keep { FAINT() } else { AMBER_TEXT() }))
        .child(kit::icon::CHEVRON_DOWN.el(11.0, FAINT()))
        .on_secondary_press(|s: &mut State, _, _| s.toggle_preserve_pitch());
    col().gap(1.0).child(number).child(kit::on_menu(mode, "rate-mode", |s: &State| {
        PopupMenu::picker([("pitch-keep", "Rate - preserve pitch"), ("pitch-tape", "Tape - pitch follows speed")], if s.project.preserve_pitch { "pitch-keep" } else { "pitch-tape" })
    }, |s: &mut State, id| {
        if matches!(id, "pitch-keep" | "pitch-tape") && (id == "pitch-keep") != s.project.preserve_pitch {
            s.toggle_preserve_pitch();
        }
    }))
}

/// Roughly how wide text in the toolbar's faces is.
fn text_w(t: &str, per: f32) -> f32 {
    t.chars().count() as f32 * per
}

/// What fits beside the transport: the menus in full, and the device's name in the status.
fn fits(s: &State, width: f32) -> (bool, bool) {
    let name = text_w(&format!("{} •", s.project.name), 8.0).min(200.0) + 110.0;
    let fixed = 32.0 + 12.0 * 7.0 + name + 786.0 + if s.collab.is_some() { 80.0 } else { 0.0 };
    let menus: f32 = menus::MENUS.iter().map(|m| text_w(m, 7.4) + 14.0).sum();
    let (text, ok) = s.device_summary();
    let summary = text_w(&text, 8.4) + 12.0;
    let full = width >= fixed + menus + if ok { 0.0 } else { summary };
    let room = if full { fixed + menus } else { fixed + 34.0 };
    (full, width >= room + summary)
}

fn status(s: &State, summarize: bool, compact: bool) -> El {
    let (summary, ok) = s.device_summary();
    let cpu = row()
        .key("cpu-meter")
        .gap(6.0)
        .center_y()
        .role("button")
        .label("Performance")
        .help("Click for Performance · Right-click for Audio Settings")
        .on_secondary_press(|s: &mut State, _, _| s.open_audio_settings())
        .on_press(|s: &mut State| s.show_dock(crate::app::Dock::Performance))
        .child(text("CPU").font(MONO).color(DIM()))
        .children((!compact).then(|| kit::meter::horizontal(&s.lives.cpu_bar, 44.0, 5.0, TEAL())))
        .child(text("0%").key("cpu").font(MONO).color(DIM()).w(32.0).live_text(&s.lives.cpu));
    let mut p = pill().key("status").h(button_side(compact)).radius(9.0).role("button").label("Audio device settings").hover_fill(fg(0.06))
        .help(format!("{summary} · Click for Audio Settings"))
        .on_press(|s: &mut State| s.open_audio_settings())
        .on_secondary_press(|s: &mut State, _, _| s.open_audio_settings());
    if compact || !summarize {
        p = p.child(crate::kit::dot(if ok { TEAL() } else { AMBER() }, 8.0));
    } else {
        p = p.child(text(summary).font(MONO).color(if ok { DIM() } else { AMBER_TEXT() }));
    }
    p.child(cpu)
}

fn snap_button(s: &State) -> El {
    let grid = s.grid;
    let on = s.snap;
    let toggle = row()
        .key("snap-toggle")
        .size(38.0, 26.0)
        .center()
        .radius(7.0)
        .fill(if on { AMBER().alpha(0.16) } else { fg(0.0) })
        .hover_fill(fg(0.08))
        .role("switch")
        .label(if on { "Snapping to the grid is on (Alt+S)" } else { "Snapping to the grid is off (Alt+S)" })
        .on_press(|s: &mut State| { menus::run(s, menus::Cmd::Snap); })
        .child(text("Snap").font(SMALL).color(if on { AMBER_TEXT() } else { FAINT() }));
    let pick = row()
        .key("snap")
        .size(62.0, 26.0)
        .center()
        .radius(7.0)
        .hover_fill(fg(0.08))
        .role("button")
        .label("Grid")
        .on_press(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(crate::grid::menu(grid), "snap", |s: &mut State, picked, tx| {
                if let Some(id) = picked {
                    menus::pick(s, id, tx);
                }
            });
        })
        .child(text(grid.label()).font(MONO).color(if on { AMBER_TEXT() } else { FAINT() }));
    row().h(28.0).padding(1.0).gap(1.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(toggle).child(pick)
}

/// The grid menu always exposes every division and feel, including dotted.
fn editing_tools(s: &State, width: f32, pad: f32) -> El {
    use crate::grid::{Feel, Grid};
    let colors = !s.settings.hide_track_colors;
    let divisions = crate::grid::DIVS.into_iter().map(|div| {
        let pair = [Feel::Straight, Feel::Triplet].map(|feel| {
            let grid = Grid { div, feel };
            let on = s.grid == grid;
            let title = format!("1/{div} {}", feel.name());
            row().key(format!("grid-{}", grid.id())).size(if feel == Feel::Straight { 42.0 } else { 26.0 }, 26.0)
                .center().radius(5.0).fill(if on { AMBER().alpha(0.20) } else { fg(0.0) }).hover_fill(fg(0.12))
                .role("button").label(title.clone()).help(title).focusable(true).press_on_return()
                .on_press(move |s: &mut State| { menus::run(s, menus::Cmd::Grid(grid)); })
                .child(text(if feel == Feel::Straight { grid.label() } else { "T".into() })
                    .font(SMALL).color(if on { AMBER_TEXT() } else if feel == Feel::Straight { TEXT_2() } else { DIM() }))
        });
        row().padding(1.0).gap(1.0).radius(6.0).fill(fg(0.045)).children(pair)
    });
    let detached = s.separate_panels();
    let room = width - 120.0 - 2.0 * pad - if detached { 96.0 } else { 0.0 };
    let grid_w = if colors { (room * 0.55).min(room - 150.0) } else { room };
    let buttons = kit::scroll_bar_x(row().key("grid-presets").w(grid_w.clamp(44.0, 603.0)).h_full()
        .scroll_x().scroll_edge_fade(8.0).center_y().gap(4.0).pb(6.0).children(divisions));
    row().key("editing-tools").w_full().px(pad).h(40.0).gap(8.0).center_y()
        .child(row().pb(6.0).child(snap_button(s))).child(buttons)
        .children(colors.then(|| super::track_colors::view(s).cache()))
        .children(detached.then(|| row().pb(6.0).child(kit::text_button("panels-menu", "Panels ▾", None)
            .help("Open a tool or bring its window forward")
            .on_press(|s: &mut State, tx: &mut rune_ui::Tx| {
                use crate::app::Dock;
                let menu = Dock::ALL.into_iter().filter(|p| s.panel_offered(*p))
                    .fold(rune_ui::PopupMenu::new(), |m, p| m.item(rune_ui::PopupItem::new(p.id(), p.name()).checked(s.panel_shown(p))));
                tx.popup_menu(menu, "panels-menu", |s: &mut State, id: Option<&str>, _| {
                    if let Some(panel) = id.and_then(Dock::parse) { s.show_dock(panel); }
                });
            }))))
}

pub fn view(s: &State, width: f32, chrome: rune_ui::ChromeInsets) -> El {
    let total = width;
    let width = width - chrome.leading - chrome.trailing;
    let width = width - if s.settings.hide_tuner { 0.0 } else { crate::tuner::WIDTH + 12.0 };
    let (full, summarize) = fits(s, width);
    let dirty = if s.history.dirty() { " •" } else { "" };
    let available = width - if s.collab.is_some() { 120.0 } else { 0.0 };
    let compact = available < 1300.0;
    let stacked = available < 860.0;
    let title = format!("{}{dirty}", s.project.name);
    let brand = if compact {
        row().gap(6.0).center_y().help(title.clone()).child(logo(compact))
            .children((available >= 920.0 || stacked).then(|| text(title).font(BODY).color(TEXT_2()).max_w((available - 870.0).clamp(70.0, 160.0)).truncate()))
            .children((available < 920.0 && !stacked && !dirty.is_empty()).then(|| crate::kit::dot(AMBER(), 6.0)))
    } else {
        row().gap(10.0).center_y().child(logo(compact)).child(text("daw").font(TITLE).color(TEXT())).child(text("/").font(BODY).color(SUBTLE())).child(text(title).font(BODY).color(TEXT_2()).max_w(200.0).truncate())
    };
    // Only the first row shares the system caption. Interactive children keep their presses.
    let pad = if compact { 8.0 } else { 16.0 };
    let head = row().key("toolbar-head").w_full().window_drag()
        .pl(pad + chrome.leading).pr(pad + chrome.trailing).py(if compact { 5.0 } else { 9.0 })
        .center_y().gap(if compact { 7.0 } else { 12.0 })
        .children(crate::windows::caption_tiles(chrome, total, [0.0; 2]))
        .child(brand.key("project-title")).child(menu_bar(full)).child(el().grow(1.0))
        .children((!stacked).then(|| transport(s, compact)))
        .children((!stacked).then(|| time(s, compact)))
        .children(crate::tuner::view(s))
        .child(el().grow(1.0)).children(crate::views::collab::pill(s)).child(status(s, summarize, compact));
    col().key("toolbar").w_full()
        .gap(4.0).fill(PANEL().alpha(0.78)).backdrop_blur(crate::theme::blur(18.0)).child(head)
        .children(stacked.then(|| crate::kit::scroll_bar_x(row().key("transport-row").w_full().px(pad).pb(5.0).center_y().gap(8.0).scroll_x()
            .child(transport(s, true)).child(el().grow(1.0)).child(time(s, true)))))
        .child(editing_tools(s, total, pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_click_types_decimal_tempo_and_alt_click_resets() {
        use crate::cursor::{click_with, double_with, mods};
        use rune_ui::{Key, KeyEvent};
        let mut rt = crate::cursor::window(State::new());
        let mut time = 1.0;
        double_with(&mut rt, "tempo", Default::default(), &mut time);
        assert!(rt.state.tempo_input.is_some());
        for key in [Key::Text("132.75".into()), Key::Enter] {
            rt.key(KeyEvent { key, mods: Default::default() });
            time += 0.1;
            rt.frame(time);
        }
        assert_eq!(rt.state.project.tempo.bpm, 132.75);
        double_with(&mut rt, "tempo", Default::default(), &mut time);
        rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
        time += 0.6;
        rt.frame(time);
        assert!(rt.state.tempo_input.is_none());
        assert_eq!(rt.state.project.tempo.bpm, 132.75);
        click_with(&mut rt, "tempo", mods(false, true, false), &mut time);
        assert_eq!(rt.state.project.tempo.bpm, 120.0);
    }

    #[test]
    fn signature_edits_only_the_current_run_and_rejects_zero() {
        use crate::cursor::{click_with, double_with, mods};
        use rune_ui::{Key, KeyEvent};
        let mut s = State::new();
        s.set_signature(8.0, Some((3, 4)));
        s.set_signature(20.0, Some((5, 4)));
        s.cursor = s.project.tempo.secs_at(10.0);
        let mut rt = crate::cursor::window(s);
        let mut time = 1.0;
        for value in ["7/8", "1/0"] {
            double_with(&mut rt, "time-signature", Default::default(), &mut time);
            for key in [Key::Text(value.into()), Key::Enter] {
                rt.key(KeyEvent { key, mods: Default::default() });
                time += 0.3;
                rt.frame(time);
            }
            assert_eq!(rt.state.project.tempo.signature_run(10.0), (8.0, 20.0, 7, 8));
        }
        click_with(&mut rt, "time-signature", mods(false, true, false), &mut time);
        assert_eq!(rt.state.project.tempo.signature_run(10.0), (8.0, 20.0, 4, 4));
        rt.update(|s, _| s.undo());
        assert_eq!(rt.state.project.tempo.signature_run(10.0), (8.0, 20.0, 7, 8));
    }

    #[test]
    fn rate_drags_to_one_tenth_and_pitch_mode_is_a_visible_choice() {
        use crate::cursor::{click_with, drag_with};
        let spec = rune_ui::AppSpec::new("daw", (1100.0, 720.0), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec).in_window_popup_menus(true).on_popup_menu(crate::popup::open)
            .headless_runtime((1100.0, 720.0), rune_ui::Env::new(true, 1.0));
        let mut time = 0.5;
        rt.frame(time);
        drag_with(&mut rt, "play-rate", (0.0, 120.0), Default::default(), &mut time);
        assert_eq!(rt.state.play_rate, 0.1);
        for (key, keep) in [("popup-item-pitch-tape", false), ("popup-item-pitch-keep", true)] {
            click_with(&mut rt, "rate-mode", Default::default(), &mut time);
            time += 0.1;
            rt.frame(time);
            click_with(&mut rt, key, Default::default(), &mut time);
            assert_eq!(rt.state.project.preserve_pitch, keep);
            assert_eq!(rt.state.play_rate, 0.1);
        }
    }

    #[test]
    fn title_drags_without_stealing_controls_or_covering_status() {
        for (width, leading, trailing) in [(1100.0, 0.0, 138.0), (1280.0, 78.0, 0.0), (2400.0, 0.0, 138.0)] {
            let mut rt = rune_ui::Runtime::new(State::new(), crate::app::view, (width, 720.0), rune_ui::Env::new(true, 1.0));
            let mut chrome = rune_ui::ChromeInsets::default();
            chrome.leading = leading;
            chrome.trailing = trailing;
            chrome.height = 66.0;
            rt.set_chrome_insets(chrome);
            rt.frame(0.0);
            rt.frame(0.016);
            let [x, _, w, _] = crate::cursor::rect(&rt, "status");
            assert!(x + w <= width - trailing + 1.0, "status at {x} + {w} for {width}");
            assert!(crate::cursor::rect(&rt, "project-title")[0] >= leading);
            for key in ["project-title", "play-rate", "status", "record"] {
                let (x, y) = crate::cursor::middle(&rt, key);
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_move(x + 10.0, y);
                assert_eq!(rt.take_titlebar_action(), (key == "project-title").then_some(rune_ui::TitlebarAction::Drag), "{key} at {width}");
                rt.pointer_up(x + 10.0, y);
            }
        }
    }

    #[test]
    fn right_click_anywhere_on_audio_status_opens_device_settings() {
        for width in [1280.0, 2400.0] {
            for cpu in [false, true] {
                let mut rt = rune_ui::Runtime::new(State::new(), crate::app::view, (width, 720.0), rune_ui::Env::new(true, 1.0));
                rt.frame(0.0);
                rt.frame(0.016);
                let [x,y,_,h] = crate::cursor::rect(&rt, "status");
                let (x,y) = if cpu { crate::cursor::middle(&rt, "cpu-meter") } else { (x+12.0, y+h/2.0) };
                rt.secondary_down(x,y);
                rt.secondary_up(x,y);
                rt.frame(0.032);
                assert!(rt.state.audio_dialog.is_some(), "width {width}, CPU {cpu}");
                assert!(rt.state.dock != crate::app::Dock::Performance);
            }
        }
    }

    #[test]
    fn transport_and_status_fit_laptop_windows() {
        for width in [720.0, 800.0, 900.0, 1024.0, 1100.0, 1180.0, 1280.0, 1366.0, 1600.0, 1920.0] {
            let mut s = State::new();
            crate::demo::items(&mut s);
            s.project.name = "A very long project name with a lot of detail".into();
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, (width, 720.0), rune_ui::Env::new(true, 1.0));
            for i in 0..3 { rt.frame(i as f64); }
            for key in ["status", "record", "play-rate", "tap-tempo", "tuner", "track-color-reset", "track-color-more", "track-swatch-0"] {
                let [x, _, w, _] = crate::cursor::rect(&rt, key);
                assert!(x >= 0.0 && x + w <= width + 1.0, "{key} outside {width} at {x} + {w}");
            }
            let side = crate::cursor::rect(&rt, "metronome")[3];
            for key in ["to-start", "stop", "play", "record", "loop", "ripple", "metronome"] {
                let [_, _, w, h] = crate::cursor::rect(&rt, key);
                assert_eq!((w, h), (side, side), "{key} at {width}");
            }
            assert_eq!(crate::cursor::rect(&rt, "status")[3], side);
            assert_eq!(crate::cursor::rect(&rt, "tuner")[3], crate::cursor::rect(&rt, "time-panel")[3]);
            assert!(crate::cursor::rect(&rt, "rows")[3] >= 70.0);
        }
    }
}
