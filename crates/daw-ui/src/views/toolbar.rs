use super::menus;
use crate::app::State;
use crate::kit::{self, icon, icon_button, pill, vrule};
use crate::theme::*;
use daw_core::tempo;
use rune_ui::{El, PopupMenu, Tx, col, el, row, text};

fn logo() -> El {
    row().size(38.0, 38.0).center().gap(2.0).radius(11.0).gradient(hex(0x1A2030), hex(0x0E1118)).border(1.0, fg(0.1)).children(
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
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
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
            .on_press_tx(move |s: &mut State, tx: &mut Tx| menus::open(s, name, anchor.clone(), tx))
            .on_hover_change(move |s: &mut State, inside, tx| {
                // With a menu bar menu open, pointing at another title opens that one instead.
                let key = format!("menu-{name}");
                if inside && crate::popup::anchor(s).is_some_and(|a| a.starts_with("menu-") && a != "menu-all" && a != key) {
                    menus::open(s, name, key, tx);
                }
            })
            .child(text(name).font(BODY).color(MENU()))
    }))
}

fn transport(s: &State) -> El {
    let playing = s.playing;
    row()
        .gap(6.0)
        .child(icon_button("to-start", icon::TO_START, [40.0, 40.0], None, "Go to start").on_press(|s: &mut State| s.seek(0.0)).on_secondary_press(transport_context))
        .child(icon_button("stop", icon::STOP, [40.0, 40.0], None, "Stop").on_press(|s: &mut State| s.stop()).on_secondary_press(transport_context))
        .child(icon_button("play", if playing { icon::PAUSE } else { icon::PLAY }, [52.0, 40.0], playing.then_some(CYAN()), if playing { "Pause" } else { "Play" }).on_press(|s: &mut State| s.play_pause()).on_secondary_press(transport_context))
        .child(icon_button("record", icon::RECORD, [40.0, 40.0], s.is_recording().then_some(REC()), if s.is_recording() { "Stop recording (R)" } else { "Record (R)" }).on_press(|s: &mut State| s.toggle_record()).on_secondary_press(transport_context))
        .child(icon_button("loop", icon::LOOP, [40.0, 40.0], s.project.looping.then_some(AMBER()), "Loop").on_press(|s: &mut State| s.toggle_loop()).on_secondary_press(transport_context))
        .child(ripple_button(s))
        .child(icon_button("metronome", icon::METRONOME, [40.0, 40.0], s.project.metronome.then_some(VIOLET()), "Metronome").help("Metronome: right click for its sound").on_press(|s: &mut State| s.toggle_metronome()).on_secondary_press(|s: &mut State, _, _| s.metronome_open = !s.metronome_open))
}

/// The transport buttons' right click menu, as REAPER's: the Transport menu.
fn transport_context(s: &mut State, at: rune_ui::PointerPress, tx: &mut Tx) {
    menus::show(s, menus::transport_menu(s), at, tx);
}

/// Ripple editing, as REAPER's toolbar button: click to step off, per track and all tracks
/// (Alt+P), right click for what it moves.
fn ripple_button(s: &State) -> El {
    use daw_core::ripple::Mode;
    let mode = s.project.ripple.mode;
    let (face, tint) = match mode {
        Mode::Off => (icon::RIPPLE_ONE, None),
        Mode::PerTrack => (icon::RIPPLE_ONE, Some(TEAL())),
        Mode::AllTracks => (icon::RIPPLE_ALL, Some(TEAL())),
    };
    icon_button("ripple", face, [40.0, 40.0], tint, mode.label())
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

fn time(s: &State) -> El {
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
    let (num, den) = t.signature(t.to_bars(s.cursor).floor());
    let tempo_face = col().gap(4.0).child(text(format!("{:.2}", t.bpm_at(s.cursor))).font(MONO_MID).color(TEXT())).child(text(format!("BPM · {num}/{den}")).font(TINY).color(FAINT()));
    let bpm = t.points().nth(index).map_or(t.bpm, |p| p.value);
    row()
        .gap(16.0)
        .py(7.0)
        .px(16.0)
        .radius(11.0)
        .fill(WELL())
        .border(1.0, fg(0.07))
        .center_y()
        .child(col().gap(4.0).w(128.0).child(text("1.1.000").key("bbt").font(MONO_BIG).color(CYAN_TEXT()).live_text(&s.lives.bbt)).child(clock(s)))
        .child(vrule(34.0))
        .child(kit::drag_number("tempo", bpm, kit::NumberRange { per_point: 0.25, min: tempo::MIN_BPM, max: tempo::MAX_BPM, reset: 120.0 }, tempo_face, "Tempo", move |s: &mut State, bpm, g| {
            let edit = s.tempo_here(bpm);
            s.gesture("Tempo", edit, g)
        }))
        .child(tap)
        .child(vrule(34.0))
        .child(rate(s))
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
                if let Some(cmd) = picked.as_deref().and_then(menus::Cmd::parse) {
                    menus::run(s, cmd);
                }
            });
        })
}

/// The play rate, as Reaper's: drag it, double click for 1.0, right click to keep the pitch or not.
fn rate(s: &State) -> El {
    let r = s.play_rate;
    let lane = s.project.rate_lane().is_some();
    let shown = if lane { s.rate_at(s.cursor) as f32 } else { r };
    let off = (shown - 1.0).abs() > 1e-3;
    let keep = s.project.preserve_pitch;
    let face = col()
        .gap(4.0)
        .w(46.0)
        .child(text(format!("{shown:.2}x")).font(MONO_MID).color(if lane { VIOLET() } else if off { AMBER_TEXT() } else { TEXT() }))
        .child(text(match (lane, keep) {
            (true, _) => "LANE",
            (false, true) => "RATE",
            (false, false) => "TAPE",
        }).font(TINY).color(FAINT()));
    kit::drag_number("play-rate", r as f64, kit::NumberRange { per_point: 0.01, min: daw_engine::MIN_RATE as f64, max: daw_engine::MAX_RATE as f64, reset: 1.0 }, face, "Play rate", |s: &mut State, v, _| s.set_play_rate(v as f32))
        .help(match (lane, keep) {
            (true, _) => "Play rate: the master's play rate lane sets it while it plays; right click to keep the pitch or not",
            (false, true) => "Play rate: drag, double click for 1.0, right click to let the pitch follow",
            (false, false) => "Play rate: drag, double click for 1.0, right click to keep the pitch",
        })
        .on_secondary_press(|s: &mut State, _, _| s.toggle_preserve_pitch())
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

fn status(s: &State, summarise: bool) -> El {
    let (summary, ok) = s.device_summary();
    let cpu = row()
        .key("cpu-meter")
        .gap(6.0)
        .center_y()
        .role("button")
        .label("Performance")
        .help("Where the audio engine's time goes, track by track")
        .on_press(|s: &mut State| s.show_dock(crate::app::Dock::Performance))
        .child(text("CPU").font(MONO).color(DIM()))
        .child(kit::meter::horizontal(&s.lives.cpu_bar, 44.0, 5.0, TEAL()))
        .child(text("0%").key("cpu").font(MONO).color(DIM()).w(32.0).live_text(&s.lives.cpu));
    let mut p = pill().key("status").role("button").label("Audio device settings").hover_fill(fg(0.06)).on_press(|s: &mut State| s.open_audio_settings());
    if summarise || !ok {
        p = p.child(text(summary).font(MONO).color(if ok { DIM() } else { AMBER_TEXT() }));
    }
    p.child(cpu)
}

pub fn view(s: &State, width: f32) -> El {
    let (full, summarise) = fits(s, width);
    let dirty = if s.history.dirty() { " •" } else { "" };
    row()
        .key("toolbar")
        .w_full()
        .px(16.0)
        .py(9.0)
        .gap(12.0)
        .center_y()
        .fill(PANEL().alpha(0.78))
        .backdrop_blur(crate::theme::blur(18.0))
        .child(row().gap(10.0).center_y().child(logo()).child(text("daw").font(TITLE).color(TEXT())).child(text("/").font(BODY).color(SUBTLE())).child(text(format!("{}{dirty}", s.project.name)).font(BODY).color(TEXT_2()).max_w(200.0).truncate()))
        .child(menu_bar(full))
        .child(el().grow(1.0))
        .child(transport(s))
        .child(time(s))
        .child(el().grow(1.0))
        .children(crate::views::collab::pill(s))
        .child(status(s, summarise))
}
