use super::mixer;
use crate::app::{Dock, State};
use crate::kit::{self, empty_state, icon, meter, stat, well};
use crate::theme::*;
use daw_engine::BANDS;
use daw_core::Edit;
use rune_ui::{Color, El, PopupItem, PopupMenu, Tx, col, el, row, text};

const MASTER_H: f32 = 170.0;

pub(crate) fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color { r: decode(r + m), g: decode(g + m), b: decode(b + m), a: 1.0 }
}

const SPECTRUM_DB: [f32; 7] = [0.0, -12.0, -24.0, -36.0, -48.0, -60.0, -72.0];
const SPECTRUM_HZ: [(f32, &str); 10] = [(20.0, "20"), (50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10_000.0, "10k"), (20_000.0, "20k")];
const AXIS_W: f32 = 30.0;

fn analyser(s: &State) -> El {
    let lives = &s.lives;
    let [w, h] = lives.spectrum_size.get();
    let h = h.max(40.0);
    let floor = daw_engine::SPECTRUM_FLOOR_DB;
    let y_of = |db: f32| (db / floor).clamp(0.0, 1.0) * h;
    let grid = SPECTRUM_DB.iter().map(|&db| el().absolute(0.0, y_of(db).min(h - 1.0)).w_full().h(1.0).fill(fg(if db == 0.0 { 0.08 } else { 0.04 })));
    let bars = row().absolute(0.0, 0.0).w_full().h(h).gap(3.0).items_end().children((0..BANDS).map(|i| {
        let f = i as f32 / (BANDS - 1) as f32;
        meter::column(&lives.spectrum[i], h, hsl((20.0 - f * 190.0 + 360.0) % 360.0, 0.92, 0.62))
    }));
    let area = el().key("spectrum-area").grow(1.0).min_w(0.0).min_h(0.0).clip_rounded(3.0).children(grid).child(bars);
    let db_axis = el().w(AXIS_W).h_full().children(SPECTRUM_DB.iter().map(|&db| {
        let label = if db == 0.0 { "0".to_string() } else { format!("{db:.0}") };
        text(label).font(MONO).color(GHOST()).absolute(0.0, (y_of(db) - 7.0).clamp(-2.0, h - 12.0)).w(AXIS_W - 6.0).align(rune_ui::Align::End)
    }));
    let hz_axis = el().h(14.0).ml(AXIS_W + 8.0).children(SPECTRUM_HZ.iter().map(|&(hz, name)| {
        let x = (hz / 20.0).log10() / 3.0 * w;
        text(name).font(MONO).color(GHOST()).absolute((x - 14.0).clamp(0.0, (w - 28.0).max(0.0)), 0.0).w(28.0).align(rune_ui::Align::Center)
    }));
    let spectrum = well()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .py(12.0)
        .px(14.0)
        .child(row().justify_between().child(text("Master · Spectrum").font(SMALL).color(TEXT_2())).child(text("dB · 4096 pt · Hann").font(MONO).color(FAINT())))
        .child(row().grow(1.0).min_h(0.0).gap(8.0).child(db_axis).child(area))
        .child(hz_axis);
    let loudness = row()
        .w(340.0)
        .gap(14.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL())
        .border(1.0, fg(0.06))
        .child(
            col()
                .grow(1.0)
                .gap(12.0)
                .child(stat("Short-term", row().gap(6.0).items_end().child(text("−∞").key("lufs").font(MONO_HUGE).color(TEXT()).w(120.0).live_text(&lives.short_term)).child(text("LUFS").font(SMALL).color(FAINT()))))
                .child(
                    row()
                        .gap(12.0)
                        .child(stat("Integrated", text("−∞").key("lufs-i").font(MONO_MID).color(TEXT()).w(130.0).live_text(&lives.integrated)).grow(1.0))
                        .child(stat("Peak", text("−∞").key("peak").font(MONO_MID).color(TEXT()).w(90.0).live_text(&lives.peak)).grow(1.0)),
                )
                .child(
                    row()
                        .gap(12.0)
                        .child(stat("Momentary", text("−∞").key("lufs-m").font(MONO_MID).color(TEXT()).w(90.0).live_text(&lives.momentary)).grow(1.0))
                        .child(stat("Phase", text("+0.00").key("phase").font(MONO_MID).color(TEAL()).w(90.0).live_text(&lives.correlation)).grow(1.0)),
                ),
        )
        .child(meter::stereo_labelled(&lives.master, MASTER_H, 12.0, &kit::Palette::master()));
    row().grow(1.0).min_h(0.0).gap(16.0).padding(16.0).pt(14.0).items_stretch().child(spectrum).child(loudness)
}

fn routing(s: &State) -> El {
    let Some(t) = s.selected.and_then(|id| s.project.track(id)) else {
        return empty_state(icon::ROUTE, "No track selected", "Select a track to see where its signal goes.");
    };
    let out = match t.output {
        Some(k) => super::menus::out_name(k),
        None => t.parent.and_then(|p| s.project.track(p)).map(|p| p.name.clone()).unwrap_or_else(|| "Master".into()),
    };
    let current = t.output.map_or("output-master".to_string(), |k| format!("output-{k}"));
    let picker = kit::text_button("routing-output", &out, None).label(format!("{} plays to {out}; choose where", t.name)).on_press_tx(move |s: &mut State, tx: &mut Tx| {
        let options = super::menus::outputs(s);
        tx.popup_menu(PopupMenu::picker(options, &current), "routing-output", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                super::menus::pick(s, id, tx);
            }
        });
    });
    let line = |from: &str, c: Color| row().gap(10.0).center_y().child(kit::dot(c, 7.0)).child(text(from.to_string()).font(BODY).color(TEXT_2())).child(text("→").font(BODY).color(GHOST())).child(picker);
    let color = rgb(t.color);
    col()
        .grow(1.0)
        .gap(10.0)
        .padding(18.0)
        .child(kit::caption("Output"))
        .child(line(&t.name, color))
        .child(kit::caption("Sends"))
        .children((0..t.sends.len()).map(|k| send_row(s, t, k)))
        .children(t.sends.is_empty().then(|| text("No sends").font(SMALL).color(FAINT())))
        .child(row().child(kit::text_button("add-send", "Add send…", None).on_press_tx({
            let id = t.id;
            move |s: &mut State, tx: &mut Tx| add_send_menu(s, id, "add-send", tx)
        })))
        .children(receives(s, t.id))
        .children(plugin_out(s, t))
}

/// The plugin output pair `t` plays, with a way to stop.
fn plugin_out(s: &State, t: &daw_core::Track) -> Option<El> {
    let o = t.plugin_out?;
    let from = s.project.track(o.track);
    let fx = from.and_then(|f| f.fx.iter().find(|x| x.id == o.fx)).map_or("a missing plugin".to_string(), |x| x.name.clone());
    let name = format!("{fx} on {}, outputs {} and {}", from.map_or("?", |f| f.name.as_str()), o.pair * 2 + 1, o.pair * 2 + 2);
    let id = t.id;
    let stop = kit::text_button("routing-plugin-out-stop", "✕", None).label("Stop playing this plugin output").on_press(move |s: &mut State| s.edit("Plugin output", Edit::PluginOut { id, out: None }));
    Some(col().gap(8.0).child(kit::caption("Plugin output")).child(row().gap(10.0).center_y().children(from.map(|f| kit::dot(rgb(f.color), 7.0))).child(text(name).font(BODY).color(TEXT_2())).child(stop)))
}

/// The tracks sending to `id`.
fn receives(s: &State, id: daw_core::TrackId) -> Option<El> {
    let from: Vec<&daw_core::Track> = s.project.tracks.iter().filter(|t| t.sends.iter().any(|x| x.to == id)).collect();
    (!from.is_empty()).then(|| {
        col().gap(8.0).child(kit::caption("Receives")).children(from.into_iter().map(|t| {
            let snd = t.sends.iter().find(|x| x.to == id).expect("filtered");
            row().gap(10.0).center_y().child(kit::dot(rgb(t.color), 7.0)).child(text(t.name.clone()).font(BODY).color(TEXT_2())).child(text(format!("{} {}", kit::scale::db_text(snd.level_db), if snd.pre_fader { "pre" } else { "post" })).font(MONO).color(DIM()))
        }))
    })
}

/// Send `k` of track `t`: where it goes, its level and pan, pre or post fader, mute, remove.
fn send_row(s: &State, t: &daw_core::Track, k: usize) -> El {
    let (id, snd) = (t.id, t.sends[k].clone());
    let to = s.project.track(snd.to);
    let name = to.map(|x| x.name.clone()).unwrap_or_else(|| "?".into());
    let set = move |s: &State, f: &dyn Fn(&mut daw_core::TrackSend)| {
        let mut sends = s.project.track(id).map(|t| t.sends.clone()).unwrap_or_default();
        if let Some(x) = sends.get_mut(k) {
            f(x);
        }
        Edit::SetSends { id, sends }
    };
    let key = format!("send-{}-{}", id.0, snd.to.0);
    let level = kit::drag_number(
        &format!("{key}-level"),
        snd.level_db as f64,
        kit::NumberRange { per_point: 0.25, min: daw_core::mix::MIN_DB.max(-80.0) as f64, max: daw_core::mix::MAX_DB as f64, reset: 0.0 },
        row().w(76.0).h(26.0).px(8.0).center_y().radius(6.0).fill(fg(0.04)).border(1.0, fg(0.08)).child(text(kit::scale::db_text(snd.level_db)).font(MONO).color(TEXT())),
        &format!("Send to {name} level"),
        move |s: &mut State, v, g| {
            let e = set(s, &|x| x.level_db = if v <= -80.0 { daw_core::mix::MIN_DB } else { v as f32 });
            s.gesture("Send level", e, g)
        },
    );
    let pan = kit::pan_knob(&format!("{key}-pan"), snd.pan, rgb(t.color), &format!("Send to {name} pan"), move |s: &mut State, v, g| {
        let e = set(s, &|x| x.pan = v);
        s.gesture("Send pan", e, g)
    });
    let pre = kit::chip(&format!("{key}-pre"), "Pre", snd.pre_fader, AMBER(), "Pre-fader send", 40.0).on_press(move |s: &mut State| {
        let e = set(s, &|x| x.pre_fader = !x.pre_fader);
        s.edit("Send pre-fader", e)
    });
    let mute = kit::chip(&format!("{key}-mute"), "M", snd.mute, REC(), "Mute send", 28.0).on_press(move |s: &mut State| {
        let e = set(s, &|x| x.mute = !x.mute);
        s.edit("Mute send", e)
    });
    let remove = kit::ghost_button(&format!("{key}-remove"), icon::CLOSE, 26.0, &format!("Remove send to {name}")).on_press(move |s: &mut State| {
        let sends = s.project.track(id).map(|t| t.sends.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, x)| x.clone()).collect()).unwrap_or_default();
        s.edit("Remove send", Edit::SetSends { id, sends })
    });
    row()
        .gap(10.0)
        .center_y()
        .child(kit::dot(to.map(|x| rgb(x.color)).unwrap_or(FAINT()), 7.0))
        .child(text(name).font(BODY).color(TEXT()).w(140.0).truncate())
        .child(level)
        .child(pan)
        .child(pre)
        .child(mute)
        .child(remove)
}

/// Pick a track for `id` to send to, leaving out ones that would feed back.
pub(crate) fn add_send_menu(s: &State, id: daw_core::TrackId, anchor: &str, tx: &mut Tx) {
    let Some(t) = s.project.track(id) else { return };
    let open: Vec<&daw_core::Track> = s.project.tracks.iter().filter(|x| x.id != id && !s.project.feeds(x.id, id) && !t.sends.iter().any(|snd| snd.to == x.id)).collect();
    let menu = if open.is_empty() {
        PopupMenu::new().item(PopupItem::new("none", "No other tracks").enabled(false))
    } else {
        open.iter().fold(PopupMenu::new(), |m, x| m.item(PopupItem::new(format!("{}", x.id.0), x.name.clone())))
    };
    tx.popup_menu(menu, anchor.to_string(), move |s: &mut State, picked, _| {
        let Some(to) = picked.and_then(|p| p.parse().ok()).map(daw_core::TrackId) else { return };
        let mut sends = s.project.track(id).map(|t| t.sends.clone()).unwrap_or_default();
        sends.push(daw_core::TrackSend::new(to));
        s.edit("Add send", Edit::SetSends { id, sends });
    });
}

/// The dock's tabs: one per docked panel. Dragging a tab up out of the bar gives its panel a
/// window of its own.
fn tabs(s: &State) -> El {
    let current = (!s.settings.hide_dock).then_some(s.dock);
    row().gap(2.0).role("tablist").children(s.docked_panels().into_iter().map(|p| {
        let on = Some(p) == current;
        let mut tab = row()
            .key(format!("dock-tab-{}", p.id()))
            .h(34.0)
            .px(14.0)
            .gap(7.0)
            .center_y()
            .radius(9.0)
            .role("tab")
            .focusable(true)
            .label(p.name())
            .hover_fill(fg(0.04))
            .on_press(move |s: &mut State| if s.dock == p && !s.settings.hide_dock { s.toggle_dock() } else { s.show_dock(p) })
            .on_drag(move |s: &mut State, d: &mut rune_ui::Drag, tx: &mut Tx| {
                if d.phase == rune_ui::Phase::Up && d.dy < -TEAR {
                    s.float_panel(p, Some(tx));
                }
            })
            .on_secondary_press_local(move |_: &mut State, e: rune_ui::PointerEvent, tx: &mut Tx| {
                let menu = PopupMenu::new().item(PopupItem::new("float", "Open in a window"));
                tx.popup_menu(menu, e.window(), move |s: &mut State, id: Option<&str>, tx: &mut Tx| {
                    if id == Some("float") {
                        s.float_panel(p, Some(tx));
                    }
                });
            });
        if on {
            tab = tab.fill(fg(0.06)).child(kit::dot(CYAN(), 7.0));
        }
        tab.child(text(p.name()).font(SMALL).color(if on { TEXT() } else { DIM() }))
    }))
}

/// The dock's top edge: drag it to make the panel taller or shorter.
fn edge(p: Dock) -> El {
    el().key("dock-edge")
        .w_full()
        .h(1.0)
        .fill(fg(0.06))
        .child(
            el().absolute(0.0, -3.0)
                .w_full()
                .h(7.0)
                .cursor(rune_ui::Cursor::ResizeNs)
                .role("separator")
                .label("Drag to resize the bottom panel")
                .raise()
                .on_drag(move |s: &mut State, d: &mut rune_ui::Drag, tx: &mut Tx| {
                    tx.instant();
                    match d.phase {
                        rune_ui::Phase::Down => s.resize_from = Some(s.settings.sizes.dock(p)),
                        rune_ui::Phase::Move => {
                            if let Some(from) = s.resize_from {
                                s.settings.sizes.dock.insert(p, (from - d.dy).clamp(daw_core::layout::DOCK_MIN, 900.0));
                            }
                        }
                        _ => {
                            s.resize_from = None;
                            s.save_settings();
                        }
                    }
                }),
        )
}

/// How far up a tab has to be dragged to tear it off.
const TEAR: f32 = 40.0;

/// A panel's content, docked or in a window of its own.
pub fn body(s: &State, panel: Dock, mixer_geo: mixer::Geo) -> El {
    match panel {
        Dock::Mixer => mixer::compact(s, mixer_geo),
        Dock::Analyser => analyser(s),
        Dock::Midi => super::piano::view(s),
        Dock::Fx => super::fx::panel(s),
        Dock::Routing => routing(s),
        Dock::Video => video(s),
        Dock::Scripts => super::panels::view(s),
        Dock::Console => console(s),
    }
}

fn video(s: &State) -> El {
    let picture = match &s.video.showing {
        Some(_) => el().w_full().h_full().pixels_fit(&s.video.pixels, rune_ui::SurfaceFit::Fit),
        None => col().w_full().h_full().center().child(text("No video at the playhead").font(SMALL).color(FAINT())),
    };
    well().grow(1.0).min_w(0.0).min_h(0.0).px(8.0).py(8.0).child(el().grow(1.0).w_full().min_h(0.0).radius(4.0).clip_rounded(4.0).fill(rune_ui::Color::BLACK).child(picture))
}

pub fn view(s: &State, mixer_geo: mixer::Geo) -> El {
    let docked = s.docked_panels();
    let shown = !s.settings.hide_dock && docked.contains(&s.dock);
    let floating = s.settings.floating.len();
    let tabs = row()
        .key("dock-tabs")
        .px(12.0)
        .py(6.0)
        .gap(6.0)
        .center_y()
        .child(tabs(s))
        .children((floating > 0).then(|| text(format!("{floating} in {}", if floating == 1 { "a window" } else { "windows" })).font(SMALL).color(FAINT()).px(8.0)))
        .child(el().grow(1.0))
        .children(shown.then(|| {
            let p = s.dock;
            kit::ghost_button("dock-float", icon::POP_OUT, 28.0, "Open this panel in a window of its own").on_press_tx(move |s: &mut State, tx: &mut Tx| s.float_panel(p, Some(tx)))
        }))
        .child(
            kit::ghost_button("dock-toggle", icon::PANEL_BOTTOM, 28.0, if s.settings.hide_dock { "Show the bottom panel (Ctrl+J)" } else { "Hide the bottom panel (Ctrl+J)" })
                .on_press(|s: &mut State| s.toggle_dock()),
        );
    if !shown {
        return col().key("docker").w_full().fill(SIDE().alpha(0.84)).backdrop_blur(crate::theme::blur(20.0)).child(kit::hairline()).child(tabs);
    }
    col()
        .key("docker")
        .w_full()
        .h(s.settings.sizes.dock(s.dock))
        .fill(SIDE().alpha(0.84))
        .backdrop_blur(crate::theme::blur(20.0))
        .shadow(-18.0, 40.0, SHADOW())
        .child(edge(s.dock))
        .child(tabs)
        .child(kit::hairline())
        .child(body(s, s.dock, mixer_geo))
}

const LEVELS: [(&str, Option<&str>); 3] = [("All", None), ("Warnings", Some("warn")), ("Errors", Some("error"))];

fn level_color(level: &str) -> Color {
    match level {
        "error" => REC(),
        "warn" => AMBER_TEXT(),
        "info" => TEXT_2(),
        _ => FAINT(),
    }
}

/// The log and the engine's numbers, for working on the app. Only debug builds show it.
fn console(s: &State) -> El {
    let c = &s.console;
    let info = s.engine.as_ref().map(|e| e.info().clone());
    let device = info.as_ref().map_or("No audio".to_string(), |i| format!("{} · {}", i.host, i.name));
    let rate = info.as_ref().map_or("–".to_string(), |i| format!("{} Hz", i.sample_rate));
    let buffer = s.engine.as_ref().and_then(|e| e.buffer_frames()).map_or("–".to_string(), |b| format!("{b} frames"));
    let fact = |name: &str, value: String| col().gap(2.0).child(text(name.to_string()).font(SMALL).color(FAINT())).child(text(value).font(MONO).color(TEXT_2()));
    let facts = col()
        .w(260.0)
        .gap(10.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL())
        .border(1.0, fg(0.06))
        .child(fact("Device", device))
        .child(row().gap(18.0).child(fact("Rate", rate)).child(fact("Buffer", buffer)))
        .child(row().gap(18.0).child(fact("DSP load", format!("{:.0}%", c.load * 100.0))).child(fact("Frame", format!("{:.1} ms", c.frame_ms))))
        .child(row().gap(18.0).child(fact("Late blocks", c.misses.to_string())).child(fact("Dropouts", c.dropouts.to_string())))
        .child(row().gap(18.0).child(fact("Graph", format!("generation {}", c.generation))).child(fact("Compensation", s.engine.as_ref().map_or("–".to_string(), |e| format!("{:.1} ms", e.latency() as f64 * 1000.0 / e.sample_rate().max(1.0))))));
    let level = LEVELS[s.console_level.min(LEVELS.len() - 1)].1;
    let lines = crate::console::lines(400, level, &s.console_filter.text);
    let empty = lines.is_empty();
    let rows = col().gap(1.0).children(lines.into_iter().map(|l| {
        row()
            .gap(10.0)
            .px(8.0)
            .py(2.0)
            .child(text(format!("{:>8.2}", l.at)).font(MONO).color(GHOST()))
            .child(text(l.level).font(MONO).color(level_color(l.level)).w(44.0))
            .child(text(l.source).font(MONO).color(FAINT()).w(80.0).truncate())
            .child(text(l.text).font(MONO).color(level_color(l.level)).grow(1.0).min_w(0.0).wrap())
    }));
    let bar = row()
        .gap(8.0)
        .center_y()
        .child(kit::field::search("console-filter", &s.console_filter, "Filter the log", |s: &mut State| &mut s.console_filter).w(260.0))
        .child(row().gap(2.0).children(LEVELS.iter().enumerate().map(|(i, (name, _))| {
            let on = s.console_level == i;
            row()
                .key(format!("console-level-{name}"))
                .px(10.0)
                .py(5.0)
                .radius(7.0)
                .fill(if on { fg(0.08) } else { fg(0.0) })
                .hover_fill(fg(0.06))
                .role("radio")
                .label(*name)
                .on_press(move |s: &mut State| s.console_level = i)
                .child(text(*name).font(SMALL).color(if on { TEXT() } else { DIM() }))
        })))
        .child(el().grow(1.0))
        .child(kit::text_button("console-clear", "Clear", None).on_press(|_: &mut State| crate::console::clear()));
    let log = well()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .py(10.0)
        .px(10.0)
        .child(bar)
        .child(if empty {
            el().grow(1.0).center().child(text("Nothing logged yet").font(SMALL).color(FAINT()))
        } else {
            col().key("console-lines").grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::stick_bottom()).child(rows)
        });
    row().grow(1.0).min_h(0.0).gap(12.0).px(16.0).pb(12.0).child(facts).child(log)
}

#[cfg(test)]
mod tests {
    use crate::app::State;

    #[test]
    fn the_tabs_have_as_much_room_below_as_above_open_or_shut() {
        for hide in [false, true] {
            let mut s = State::new();
            crate::demo::items(&mut s);
            s.dock = crate::app::Dock::Fx;
            s.settings.hide_dock = hide;
            let rt = crate::cursor::window(s);
            let bar = crate::cursor::rect(&rt, "dock-tabs");
            let tab = crate::cursor::rect(&rt, "dock-tab-fx");
            let (above, below) = (tab[1] - bar[1], bar[1] + bar[3] - tab[1] - tab[3]);
            assert!((above - below).abs() < 0.5 && above >= 6.0, "hidden {hide}: {above} above, {below} below");
        }
    }
}
