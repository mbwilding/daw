use super::mixer;
use crate::app::{Dock, State};
use crate::kit::{self, empty_state, icon, meter, stat, tab_bar, well};
use crate::theme::*;
use daw_engine::BANDS;
use rune_ui::{Color, El, col, el, row, text};

const SPECTRUM_H: f32 = 150.0;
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

fn analyser(s: &State) -> El {
    let lives = &s.lives;
    let bars = row().h(SPECTRUM_H).gap(3.0).items_end().children((0..BANDS).map(|i| {
        let f = i as f32 / (BANDS - 1) as f32;
        meter::column(&lives.spectrum[i], SPECTRUM_H, hsl((20.0 - f * 190.0 + 360.0) % 360.0, 0.92, 0.62))
    }));
    let spectrum = well()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .py(12.0)
        .px(14.0)
        .child(row().justify_between().child(text("Master · Spectrum").font(SMALL).color(TEXT_2())).child(text("4096 pt · Hann").font(MONO).color(FAINT())))
        .child(bars)
        .child(row().justify_between().children(["20", "100", "500", "1k", "5k", "10k", "20k"].into_iter().map(|f| text(f).font(MONO).color(GHOST()))));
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
    row().grow(1.0).min_h(0.0).gap(16.0).padding(16.0).pt(14.0).child(spectrum).child(loudness)
}

fn routing(s: &State) -> El {
    let Some(t) = s.selected.and_then(|id| s.project.track(id)) else {
        return empty_state(icon::ROUTE, "No track selected", "Select a track to see where its signal goes.");
    };
    let out = t.parent.and_then(|p| s.project.track(p)).map(|p| p.name.clone()).unwrap_or_else(|| "Master".into());
    let line = |from: &str, to: String, c: Color| row().gap(10.0).center_y().child(kit::dot(c, 7.0)).child(text(from.to_string()).font(BODY).color(TEXT_2())).child(text("→").font(BODY).color(GHOST())).child(text(to).font(BODY).color(TEXT()));
    let color = rgb(t.color);
    col()
        .grow(1.0)
        .gap(10.0)
        .padding(18.0)
        .child(kit::caption("Output"))
        .child(line(&t.name, out, color))
        .child(kit::caption("Sends"))
        .children(t.sends.iter().map(|snd| line(&t.name, format!("{} at {:.1} dB", s.project.track(snd.to).map(|x| x.name.as_str()).unwrap_or("?"), snd.level_db), color)))
        .children(t.sends.is_empty().then(|| text("No sends").font(SMALL).color(FAINT())))
}

const TABS: [(Dock, &str); 6] = [(Dock::Mixer, "Mixer"), (Dock::Midi, "MIDI Editor"), (Dock::Fx, "FX Chain"), (Dock::Routing, "Routing"), (Dock::Analyser, "Analyser"), (Dock::Console, "Console")];

pub fn view(s: &State, mixer_geo: mixer::Geo) -> El {
    let tabs = row()
        .px(12.0)
        .pt(6.0)
        .center_y()
        .child(tab_bar(TABS[..if cfg!(debug_assertions) { TABS.len() } else { TABS.len() - 1 }].as_ref(), if s.settings.hide_dock { None } else { Some(s.dock) }, |s: &mut State, d| {
            if s.dock == d && !s.settings.hide_dock { s.toggle_dock() } else { s.show_dock(d) }
        }))
        .child(el().grow(1.0))
        .child(
            kit::ghost_button("dock-toggle", icon::PANEL_BOTTOM, 28.0, if s.settings.hide_dock { "Show the bottom panel (Ctrl+J)" } else { "Hide the bottom panel (Ctrl+J)" })
                .on_press(|s: &mut State| s.toggle_dock()),
        );
    if s.settings.hide_dock {
        return col().key("docker").w_full().fill(SIDE().alpha(0.84)).backdrop_blur(20.0).child(kit::hairline()).child(tabs.pb(6.0));
    }
    let body = match s.dock {
        Dock::Mixer => mixer::compact(s, mixer_geo),
        Dock::Analyser => analyser(s),
        Dock::Midi => super::piano::view(s),
        Dock::Fx => super::fx::panel(s),
        Dock::Routing => routing(s),
        Dock::Console => console(s),
    };
    col()
        .key("docker")
        .w_full()
        .h(match s.dock {
            Dock::Midi => 360.0,
            Dock::Fx => 410.0,
            Dock::Mixer => 440.0,
            _ => 280.0,
        })
        .fill(SIDE().alpha(0.84))
        .backdrop_blur(20.0)
        .shadow(-18.0, 40.0, SHADOW())
        .child(kit::hairline())
        .child(tabs)
        .child(kit::hairline())
        .child(body)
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
        .child(fact("Graph", format!("generation {}", c.generation)));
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
