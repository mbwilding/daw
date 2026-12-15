use super::menus;
use crate::app::State;
use crate::kit::{self, icon, icon_button, pill, vrule};
use crate::theme::*;
use daw_core::tempo;
use rune_ui::{El, PopupMenu, Tx, col, el, row, text};

pub(crate) const READOUT_H: f32 = 46.0;
use crate::windows::CONTROL;

fn logo() -> El {
    row().size(CONTROL, CONTROL).center().gap(2.0).radius(7.0).gradient(hex(0x1A2030), hex(0x0E1118)).border(1.0, fg(0.1)).children(
        [(CYAN(), 10.0), (VIOLET(), 18.0), (TEAL(), 13.0), (hex(0xFF5C8A), 7.0)].into_iter().map(|(c, h)| el().size(3.0, h).radius(1.5).fill(c).box_shadow(glow(c, 6.0, 0.8))),
    )
}

const MENU_PAD: f32 = 5.0;

fn menu_bar(full: bool, padding: f32) -> El {
    // Always measure at normal spacing so tighter padding can't cause oscillation.
    let measure = || row().key("menu-width").absolute(0.0, 0.0).h(0.0).clip_rounded(0.0)
        .children(menus::MENUS.map(|title| text(title).font(BODY).px(MENU_PAD)));
    if !full {
        return row()
            .key("menu-all")
            .child(measure())
            .size(CONTROL, CONTROL)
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
    let bar = if padding == MENU_PAD { row().key("menu-width") } else { row().child(measure()) };
    bar.children(menus::MENUS.iter().map(|&name| {
        let key = format!("menu-{name}");
        let anchor = key.clone();
        row()
            .key(key)
            .px(padding)
            .h(CONTROL).center_y()
            .radius(8.0)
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

fn transport(s: &State) -> El {
    let size = [CONTROL; 2];
    let playing = s.playing;
    let play_blocked = !playing && s.project_io.loading();
    let record_blocked = !s.is_recording() && s.project_io.loading();
    row()
        .gap(5.0)
        .child(icon_button("to-start", icon::TO_START, size, None, "Go to start").radius(6.0).on_press(|s: &mut State| s.seek(0.0)).on_secondary_press(transport_context))
        .child(icon_button("stop", icon::STOP, size, None, "Stop").radius(6.0).on_press(|s: &mut State| s.stop()).on_secondary_press(transport_context))
        .child(icon_button("play", if playing { icon::PAUSE } else { icon::PLAY }, size, playing.then_some(CYAN()), if playing { "Pause" } else if play_blocked { "Play available after project loading" } else { "Play" })
            .disabled(play_blocked).opacity(if play_blocked { 0.4 } else { 1. }).radius(6.0).on_press(|s: &mut State| s.play_pause()).on_secondary_press(transport_context))
        .child(icon_button("record", icon::RECORD, size, s.is_recording().then_some(REC()), if s.is_recording() { "Stop recording (Ctrl+R)" } else if record_blocked { "Record available after project loading" } else { "Record (Ctrl+R)" })
            .disabled(record_blocked).opacity(if record_blocked { 0.4 } else { 1. }).radius(6.0).on_press(|s: &mut State| s.toggle_record()).on_secondary_press(transport_context))
        .child(icon_button("loop", icon::LOOP, size, s.project.looping.then_some(AMBER()), "Loop").radius(6.0).on_press(|s: &mut State| s.toggle_loop()).on_secondary_press(transport_context))
        .child(ripple_button(s, size))
        .child(icon_button("metronome", icon::METRONOME, size, s.project.metronome.then_some(VIOLET()), "Metronome").help("Metronome: right click for its sound").radius(6.0).on_press(|s: &mut State| s.toggle_metronome()).on_secondary_press(|s: &mut State, _, _| s.metronome_open = !s.metronome_open))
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
    icon_button("ripple", face, size, tint, mode.label()).radius(6.0)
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
        .py(3.0)
        .px(if compact { 8.0 } else { 12.0 })
        .radius(7.0)
        .fill(WELL())
        .border(1.0, fg(0.07))
        .center_y()
        .child(col().gap(1.0).w(128.0).child(text("1.1.000").key("bbt").font(MONO_BIG).color(CYAN_TEXT()).live_text(&s.lives.bbt)).child(clock(s)))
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

/// Space left for the title and optional device summary. The two flexible
/// spacers and any absent controls still have to be counted in the row gaps.
fn spare(width: f32, compact: bool, stacked: bool, tuner: bool, collab: bool) -> f32 {
    let gap = if compact { 8.0 } else { 12.0 };
    let pads = if compact { 16.0 } else { 24.0 };
    let transport = 7.0 * CONTROL + 6.0 * 5.0;
    let time = if compact { 320.0 } else { 372.0 };
    let status = if compact { 100.0 } else { 150.0 };
    let mut room = width - pads - 5.0 * gap - status - super::monitor_fx::WIDTH;
    if !stacked { room -= transport + time + 2.0 * gap; }
    if tuner { room -= crate::tuner::WIDTH + gap; }
    if collab { room -= 120.0 + gap; }
    room
}

fn status(s: &State, summarize: bool, compact: bool) -> El {
    let (summary, ok) = s.device_summary();
    let cpu = row()
        .key("cpu-meter")
        .gap(6.0)
        .center_y()
        .role("button")
        .label("Performance")
        .help("DSP shows time used per audio block. Click for Performance and DAW CPU. Right-click for Audio Settings.")
        .on_secondary_press(|s: &mut State, _, _| s.open_audio_settings())
        .on_press(|s: &mut State| s.show_dock(crate::app::Dock::Performance))
        .child(text("DSP").font(MONO).color(DIM()))
        .children((!compact).then(|| kit::meter::horizontal(&s.lives.cpu_bar, 44.0, 5.0, TEAL())))
        .child(text("0%").key("cpu").font(MONO).color(DIM()).w(32.0).live_text(&s.lives.cpu));
    let mut p = pill().key("status").h(CONTROL).radius(6.0).role("button").label("Audio device settings").hover_fill(fg(0.06))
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
        .size(38.0, 22.0)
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
        .size(60.0, 22.0)
        .center()
        .radius(7.0)
        .hover_fill(fg(0.08))
        .role("button")
        .label("Grid")
        .on_press(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(crate::grid::divisions(grid), "snap", |s: &mut State, picked, tx| {
                if let Some(id) = picked {
                    menus::pick(s, id, tx);
                }
            });
        })
        .child(text(format!("1/{} ▾", grid.div)).font(MONO).color(if on { AMBER_TEXT() } else { FAINT() }));
    row().h(24.0).padding(1.0).gap(1.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(toggle).child(pick)
}

/// Changing the division keeps the selected straight, triplet or dotted feel.
fn editing_tools(s: &State, pad: f32) -> El {
    let colors = !s.settings.hide_track_colors;
    let detached = s.separate_panels();
    let feel = crate::grid::feel_selector(s.grid.feel, true, |s, feel| {
        menus::run(s, menus::Cmd::GridFeel(feel));
    });
    row().key("editing-tools").w_full().px(pad).h(34.0).gap(10.0).center_y()
        .child(row().pb(6.0).gap(6.0).center_y().child(snap_button(s))
            .child(row().padding(1.0).radius(8.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(feel))
            .child(crate::tighten::panel_button(s)))
        .children((!colors).then(|| el().grow(1.0)))
        .children(colors.then(|| super::track_colors::view(s).cache()))
        .children(detached.then(|| row().pb(6.0).child(kit::text_button("panels-menu", "Panels ▾", None).h(24.0)
            .help("Open a tool or bring its window forward")
            .on_press(|s: &mut State, tx: &mut rune_ui::Tx| {
                use crate::app::Dock;
                let menu = Dock::ALL.into_iter().filter(|p| s.panel_offered(*p))
                    .fold(rune_ui::PopupMenu::new(), |m, p| m.item(rune_ui::PopupItem::new(p.id(), p.name()).checked(s.panel_shown(p))));
                tx.popup_menu(menu, "panels-menu", |s: &mut State, id: Option<&str>, _| {
                    if let Some(panel) = id.and_then(Dock::parse) { menus::run(s, menus::Cmd::Dock(panel)); }
                });
            }))))
}

/// Keep the painted controls and pointer targets inside the same compact strip.
/// Rune retains window dragging and resizing, with its native buttons disabled.
fn caption(maximized: bool) -> El {
    let button = |key: &str, label: &'static str, glyph: El| {
        row().key(key).size(CONTROL, CONTROL).center().role("button").label(label).help(label)
            .focusable(true).press_on_return().hover_fill(fg(0.12)).child(glyph)
    };
    let stroke = TEXT_2();
    let square = || el().size(10., 10.).radius(1.5).border(1., stroke);
    let maximize = if maximized {
        el().size(13., 13.).child(square().absolute(3., 0.)).child(square().absolute(0., 3.).fill(PANEL()))
    } else { square() };
    let divider = || el().size(1., 14.).fill(fg(0.10));
    row().key("main-caption").center_y().radius(7.).clip_rounded(7.).fill(fg(0.05))
        .child(button("main-minimize", "Minimize", el().size(10., 1.).fill(stroke)).on_press(|_: &mut State, tx: &mut Tx| tx.minimize()))
        .child(divider())
        .child(button("main-maximize", if maximized { "Restore" } else { "Maximize" }, maximize).on_press(|_: &mut State, tx: &mut Tx| tx.toggle_maximized()))
        .child(divider())
        .child(button("main-close", "Close", crate::kit::icon::CLOSE.el(15., stroke)).hover_fill(hex(0xD43C45).alpha(0.85))
            .on_press(|s: &mut State, tx: &mut Tx| if s.request_exit() == rune_ui::CloseResponse::Close { tx.quit(); }))
}

pub fn view(s: &State, total: f32, chrome: rune_ui::ChromeInsets, menu_width: Option<f32>, maximized: Option<bool>) -> El {
    let width = total - chrome.leading - chrome.trailing - if maximized.is_some() { 3. * CONTROL + 2. + 12. } else { 0. };
    let tuner = !s.settings.hide_tuner;
    let collab = s.collab.is_some();
    let dirty = s.history.dirty();
    let mark = if dirty { " •" } else { "" };
    let title = format!("{}{mark}", s.project.name);
    let minimum = CONTROL + if dirty { 12.0 } else { 0.0 };
    let stacked = spare(width, true, false, tuner, collab) < minimum + CONTROL;
    let tuner_below = stacked && total >= 760.0 && tuner;
    let room = |compact| spare(width, compact, stacked, tuner && !tuner_below, collab);
    let labels = menu_width.unwrap_or(540.0).ceil();
    let padding = if room(true) >= minimum + labels { MENU_PAD } else { 3.0 };
    let fitted = labels - 2.0 * (MENU_PAD - padding) * menus::MENUS.len() as f32;
    let full = room(true) >= minimum + fitted;
    let menu = if full { fitted } else { CONTROL };
    // Prefer all menus over a long project title, branding and device details.
    let compact = stacked || !full || room(false) < menu + 180.0;
    let remaining = room(compact) - menu;
    let name = (remaining - if compact { CONTROL + 6.0 } else { 106.0 }).clamp(0.0, 200.0);
    let summarize = !compact && remaining >= 306.0 + s.device_summary().0.chars().count() as f32 * 6.5;
    let brand = row().gap(if compact { 6.0 } else { 10.0 }).center_y().help(title.clone()).child(logo())
        .children((!compact).then(|| text("daw").font(TITLE).color(TEXT())))
        .children((!compact).then(|| text("/").font(BODY).color(SUBTLE())))
        .children((name >= 48.0).then(|| text(title).font(BODY).color(TEXT_2()).max_w(name).truncate()))
        .children((name < 48.0 && dirty).then(|| crate::kit::dot(AMBER(), 6.0)));
    // Only the first row shares the system caption. Interactive children keep their presses.
    let pad = if compact { 8.0 } else { 12.0 };
    let head = row().key("toolbar-head").w_full().window_drag()
        .pl(pad + chrome.leading).pr(pad + chrome.trailing).py(5.0)
        .center_y().gap(if compact { 8.0 } else { 12.0 })
        .children(crate::windows::caption_strip(chrome, total, [0.0; 2]))
        .child(brand.key("project-title")).child(menu_bar(full, padding)).child(el().grow(1.0))
        .children((!stacked).then(|| transport(s)))
        .children((!stacked).then(|| time(s, compact)))
        .children((!tuner_below).then(|| crate::tuner::view(s)).flatten())
        .child(el().grow(1.0)).children(crate::views::collab::pill(s))
        .child(super::monitor_fx::button(s).h(CONTROL)).child(status(s, summarize, compact)).children(maximized.map(caption));
    col().key("toolbar").w_full()
        .gap(2.0).fill(PANEL().alpha(0.78)).backdrop_blur(crate::theme::blur(18.0)).child(head)
        .children(stacked.then(|| crate::kit::scroll_bar_x(row().key("transport-row").w_full().px(pad).pb(5.0).center_y().gap(8.0).scroll_x()
            .child(transport(s)).child(el().grow(1.0)).child(time(s, true))
            .children(tuner_below.then(|| crate::tuner::view(s)).flatten()))))
        .child(editing_tools(s, pad))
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
    fn menu_fits_before_device_details_and_folds_only_when_needed() {
        for (width, full) in [(980., true), (1280., false), (1600., true), (1920., true)] {
            let mut s = State::new();
            s.project.name = "Session with a deliberately long name".into();
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, (width, 760.), rune_ui::Env::new(true, 1.0));
            let mut chrome = rune_ui::ChromeInsets::default();
            chrome.trailing = 138.;
            chrome.height = 56.;
            rt.set_chrome_insets(chrome);
            for frame in 0..5 {
                rt.frame(frame as f64 / 60.);
                if frame == 0 { continue; }
                let labels = crate::cursor::rect(&rt, "menu-width")[2];
                assert!((440.0..600.0).contains(&labels), "{width}: measured {labels}");
                let [x, _, w, _] = crate::cursor::rect(&rt, if full { "menu-Help" } else { "menu-all" });
                let status = crate::cursor::rect(&rt, "status");
                assert!(x + w < status[0] && status[0] + status[2] <= width - 138., "{width}: {status:?}");
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn main_caption_buttons_match_the_logo_and_stay_inside_the_toolbar() {
        for width in [720., 1100., 1600., 2400.] {
            let mut rt = rune_ui::Runtime::new(State::new(), crate::app::view, (width, 720.), rune_ui::Env::new(true, 1.));
            let mut chrome = rune_ui::ChromeInsets::default();
            chrome.height = 56.;
            rt.set_chrome_insets(chrome);
            rt.frame(0.);
            rt.frame(0.016);
            let [left, y, w, h] = crate::cursor::rect(&rt, "main-caption");
            let margin = crate::cursor::rect(&rt, "project-title")[0];
            assert!((width - left - w - margin).abs() < 1.);
            let [x, _, status, _] = crate::cursor::rect(&rt, "status");
            assert!(x + status < left);
            assert_eq!((w, h), (CONTROL * 3. + 2., CONTROL));
            for (i, key) in ["main-minimize", "main-maximize", "main-close"].iter().enumerate() {
                assert_eq!(crate::cursor::rect(&rt, key), [left + i as f32 * (CONTROL + 1.), y, CONTROL, CONTROL]);
            }
        }
    }

    #[test]
    fn title_drags_without_stealing_controls_or_covering_status() {
        for (width, leading, trailing) in [(720.0, 0.0, 138.0), (1100.0, 0.0, 138.0), (1160.0, 0.0, 138.0), (1280.0, 78.0, 0.0), (1600.0, 0.0, 138.0), (2400.0, 0.0, 138.0)] {
            let mut rt = rune_ui::Runtime::new(State::new(), crate::app::view, (width, 720.0), rune_ui::Env::new(true, 1.0));
            let mut chrome = rune_ui::ChromeInsets::default();
            chrome.leading = leading;
            chrome.trailing = trailing;
            chrome.height = 56.0;
            rt.set_chrome_insets(chrome);
            rt.frame(0.0);
            rt.frame(0.016);
            let [x, _, w, _] = crate::cursor::rect(&rt, "status");
            assert!(x + w <= width - trailing + 1.0, "status at {x} + {w} for {width}");
            assert!(crate::cursor::rect(&rt, "project-title")[0] >= leading);
            if cfg!(windows) && trailing > 0.0 {
                let [left, _, width_of_buttons, height] = crate::cursor::rect(&rt, "caption-strip");
                assert_eq!(height, CONTROL);
                assert_eq!((left, width_of_buttons), (width - trailing, trailing));
                for (key, boundary) in [("caption-first", 1.0), ("caption-second", 2.0)] {
                    let [x, ..] = crate::cursor::rect(&rt, key);
                    assert!((x - left - boundary * trailing / 3.0).abs() < 1.0);
                }
            }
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
            for key in ["status", "record", "play-rate", "tap-tempo", "tuner", "auto-edit", "track-color-reset", "track-color-more", "track-swatch-0"] {
                let [x, _, w, _] = crate::cursor::rect(&rt, key);
                assert!(x >= 0.0 && x + w <= width + 1.0, "{key} outside {width} at {x} + {w}");
            }
            let side = crate::cursor::rect(&rt, "metronome")[3];
            for key in ["to-start", "stop", "play", "record", "loop", "ripple", "metronome"] {
                let [_, _, w, h] = crate::cursor::rect(&rt, key);
                assert_eq!((w, h), (side, side), "{key} at {width}");
            }
            assert_eq!(crate::cursor::rect(&rt, "status")[3], side);
            let [x, _, w, h] = crate::cursor::rect(&rt, "monitor-fx");
            assert!(x >= 0. && x + w < crate::cursor::rect(&rt, "status")[0] && h == side);
            assert_eq!(crate::cursor::rect(&rt, "tuner")[3], crate::cursor::rect(&rt, "time-panel")[3]);
            assert!(crate::cursor::rect(&rt, "rows")[3] >= 70.0);
        }
    }
}
