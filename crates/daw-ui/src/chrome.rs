use crate::engine::SPECTRUM_BINS;
use crate::lives::{Lives, MASTER_METER_H, SPECTRUM_H};
use crate::theme::*;
use crate::{Dock, Screen, State, mixer, waves};
use rune_ui::{Color, El, canvas, col, el, memo, row, text};
use std::f32::consts::PI;

pub fn button(key: &str, w: f32, h: f32, active: Option<Color>) -> El {
    let b = row().key(key).size(w, h).center().radius(9.0).role("button").focusable(true);
    match active {
        Some(c) => b.fill(c.alpha(0.16)).border(1.0, c.alpha(0.65)).box_shadow(glow(c, 22.0, 0.35)).hover_fill(c.alpha(0.22)),
        None => b.fill(white(0.04)).border(1.0, white(0.08)).hover_fill(white(0.09)),
    }
}

fn logo() -> El {
    el().size(28.0, 28.0)
        .radius(8.0)
        .fill(hex(0x12161F))
        .border(1.0, white(0.12))
        .child(el().absolute(7.0, 11.0).size(3.0, 7.0).radius(1.5).fill(hex(0xFF8A4C)))
        .child(el().absolute(12.5, 6.5).size(3.0, 15.0).radius(1.5).fill(CYAN))
        .child(el().absolute(18.0, 9.0).size(3.0, 10.0).radius(1.5).fill(hex(0xB07CFF)))
}

fn screen_tab(label: &'static str, screen: Screen, current: Screen) -> El {
    let on = screen == current;
    let mut t = row()
        .h(32.0)
        .px(14.0)
        .gap(7.0)
        .center_y()
        .radius(9.0)
        .role("tab")
        .focusable(true)
        .hover_fill(white(0.06))
        .on_press(move |s: &mut State| s.screen = screen);
    if on {
        t = t.fill(white(0.08)).border(1.0, CYAN.alpha(0.35)).child(el().size(7.0, 7.0).radius(3.5).fill(CYAN).box_shadow(glow(CYAN, 8.0, 1.0)));
    }
    t.child(text(label).font(SMALL).color(if on { TEXT } else { DIM }))
}

pub fn toolbar(s: &State, lives: &Lives, width: f32) -> El {
    let full_menu = width >= 1600.0;
    let menu = if !full_menu {
        row().size(34.0, 34.0).center().radius(8.0).hover_fill(white(0.06)).role("button").label("Menu").child(icon(&paths::LINES, 16.0, hex(0xAEB6C6)))
    } else {
        row().gap(0.0).children(["File", "Edit", "View", "Insert", "Item", "Track", "Options", "Actions"].into_iter().map(|m| {
        row().px(7.0).py(6.0).radius(6.0).hover_fill(white(0.06)).role("button").child(text(m).font(BODY).color(hex(0xAEB6C6)))
        }))
    };
    let transport = row()
        .gap(6.0)
        .child(button("to-start", 40.0, 40.0, None).label("Go to start").on_press(|s: &mut State| s.seek(0.0)).child(icon(&paths::TO_START, 16.0, TEXT_2)))
        .child(button("stop", 40.0, 40.0, None).label("Stop").on_press(|s: &mut State| s.stop()).child(icon_fill(&paths::STOP, 14.0, TEXT_2)))
        .child(
            button("play", 52.0, 40.0, s.playing.then_some(CYAN))
                .label(if s.playing { "Pause" } else { "Play" })
                .on_press(|s: &mut State| s.set_playing(!s.playing))
                .child(if s.playing { icon_fill(&paths::PAUSE, 16.0, CYAN_TEXT) } else { icon_fill(&paths::PLAY, 16.0, TEXT_2) }),
        )
        .child(
            button("record", 40.0, 40.0, s.recording.then_some(REC))
                .label("Record")
                .on_press(|s: &mut State| {
                    s.recording = !s.recording;
                    if s.recording {
                        s.set_playing(true);
                    }
                })
                .child(icon_fill(&paths::RECORD, 14.0, REC)),
        )
        .child(
            button("loop", 40.0, 40.0, s.looping.then_some(AMBER))
                .label("Loop")
                .on_press(|s: &mut State| {
                    s.looping = !s.looping;
                    s.control.looping.store(s.looping, std::sync::atomic::Ordering::Relaxed);
                })
                .child(icon(&paths::LOOP, 16.0, if s.looping { AMBER_TEXT } else { TEXT_2 })),
        );
    let time_color = if s.recording { hex(0xFF8A96) } else { CYAN_TEXT };
    let time = row()
        .gap(16.0)
        .py(7.0)
        .px(16.0)
        .radius(11.0)
        .fill(WELL)
        .border(1.0, white(0.07))
        .center_y()
        .child(
            col()
                .gap(4.0)
                .w(128.0)
                .child(text("17.1.000").key("bbt").font(MONO_BIG).color(time_color).live_text(&lives.bbt))
                .child(text("00:31.215").key("clock").font(MONO).color(FAINT).live_text(&lives.clock)),
        )
        .child(el().w(1.0).h(34.0).fill(white(0.08)))
        .child(col().gap(4.0).child(text("124.00").font(MONO_MID).color(TEXT)).child(text("BPM · 4/4").font(TINY).color(FAINT)));
    let cpu = row()
        .gap(6.0)
        .center_y()
        .child(text("CPU").font(MONO).color(DIM))
        .child(el().size(44.0, 5.0).radius(3.0).clip_rounded(3.0).fill(white(0.08)).child(el().absolute(0.0, 0.0).size(44.0, 5.0).fill(TEAL).live_offset(&lives.cpu_bar)))
        .child(text("3%").key("cpu").font(MONO).color(DIM).w(28.0).live_text(&lives.cpu));
    let mut status = row().h(34.0).px(12.0).gap(10.0).center_y().radius(9.0).fill(white(0.03)).border(1.0, white(0.07));
    if width >= 1240.0 {
        status = status.child(text("48 kHz · 128 · 5.3 ms").font(MONO).color(DIM));
    }
    let status = status.child(cpu);
    row()
        .key("toolbar")
        .w_full()
        .px(16.0)
        .py(9.0)
        .gap(12.0)
        .center_y()
        .fill(PANEL.alpha(0.78))
        .backdrop_blur(18.0)
        .child(row().gap(10.0).center_y().child(logo()).child(text("daw").font(TITLE).color(TEXT)).child(text("/").font(BODY).color(hex(0x4A5263))).child(text("Night Drive").font(BODY).color(TEXT_2)))
        .child(menu)
        .child(el().grow(1.0))
        .child(row().gap(4.0).p_tabs().child(screen_tab("Arrange", Screen::Arrange, s.screen)).child(screen_tab("Mixer", Screen::Mixer, s.screen)))
        .child(transport)
        .child(time)
        .child(el().grow(1.0))
        .child(status)
}

trait Tabs {
    fn p_tabs(self) -> Self;
}

impl Tabs for El {
    fn p_tabs(self) -> Self {
        self.padding(3.0).radius(12.0).fill(white(0.03)).border(1.0, white(0.06))
    }
}

const FILES: [(&str, &str, f32); 6] = [
    ("kick_sub_punch.wav", "0.8 s · 48k", 5.0),
    ("kick_tight_02.wav", "0.5 s · 48k", 9.0),
    ("kick_round_warm.wav", "0.9 s · 44.1k", 4.0),
    ("kick_long_tail.wav", "1.6 s · 48k", 2.5),
    ("kick_click_top.wav", "0.4 s · 48k", 12.0),
    ("kick_layered_03.wav", "0.7 s · 48k", 6.0),
];

pub fn browser(s: &State) -> El {
    let search = row()
        .h(36.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(10.0)
        .fill(WELL)
        .border(1.0, white(0.08))
        .child(icon(&paths::SEARCH, 15.0, GHOST))
        .child(text("Search samples, plugins").font(BODY).color(GHOST));
    let seg = row().padding(3.0).gap(2.0).radius(10.0).fill(white(0.03)).border(1.0, white(0.05)).children(["Media", "Plugins", "Chains", "Projects"].into_iter().enumerate().map(|(i, t)| {
        let on = i == 0;
        row().grow(1.0).py(6.0).center().radius(7.0).fill(if on { white(0.08) } else { white(0.0) }).hover_fill(white(0.06)).role("tab").child(text(t).font(SMALL).color(if on { TEXT } else { DIM }))
    }));
    let folders = col().gap(2.0).child(label("Favourites").pl(8.0).pb(4.0)).children(
        [("Drums", hex(0xFF8A4C)), ("Vocals", TEAL), ("Synths", hex(0xB07CFF)), ("Field Recordings", hex(0x5B8CFF))].into_iter().map(|(n, c)| {
            row().px(8.0).py(6.0).gap(10.0).center_y().radius(9.0).hover_fill(white(0.05)).role("button").child(icon(&paths::FOLDER, 16.0, c)).child(text(n).font(BODY).color(TEXT_2))
        }),
    );
    let files = col().gap(2.0).child(label("Drums / Kicks").pl(8.0).pb(6.0)).children(FILES.iter().enumerate().map(|(i, (name, meta, decay))| {
        let sel = s.file == i;
        let (decay, c) = (*decay, if sel { hex(0xFF8A4C) } else { GHOST });
        row()
            .key(format!("file-{i}"))
            .px(8.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .radius(9.0)
            .fill(if sel { CYAN.alpha(0.09) } else { white(0.0) })
            .border(1.0, if sel { CYAN.alpha(0.35) } else { white(0.0) })
            .hover_fill(if sel { CYAN.alpha(0.12) } else { white(0.05) })
            .role("button")
            .on_press(move |s: &mut State| s.file = i)
            .child(memo(format!("mini-{i}-{sel}"), (), move || canvas(waves::one_shot(decay, 40, c)).size(34.0, 18.0)))
            .child(col().gap(2.0).grow(1.0).shrink().child(text(*name).font(SMALL).color(if sel { TEXT } else { TEXT_2 }).truncate()).child(text(*meta).font(MONO).color(FAINT)))
    }));
    let (name, meta, decay) = FILES[s.file];
    let preview = col()
        .gap(10.0)
        .padding(12.0)
        .radius(12.0)
        .fill(white(0.035))
        .border(1.0, white(0.07))
        .child(row().justify_between().child(text(name).font(SMALL).color(TEXT).truncate().shrink()).child(text(meta).font(MONO).color(FAINT)))
        .child(
            el().w_full()
                .h(44.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(WELL)
                .child(memo(format!("preview-{}", s.file), (), move || canvas(waves::one_shot(decay, 120, hex(0xFF8A4C).alpha(0.85))).absolute(0.0, 0.0).w_full().h(44.0)))
                .child(el().absolute(0.0, 0.0).w_frac(0.34).h(44.0).fill(CYAN.alpha(0.12)))
                .child(el().absolute(0.0, 0.0).w_frac(0.34).h(44.0).justify_end().child(el().w(2.0).h_full().fill(CYAN).box_shadow(glow(CYAN, 14.0, 0.5)))),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button("preview-play", 34.0, 34.0, None).label("Preview sample").child(icon_fill(&paths::PLAY, 13.0, TEXT_2)))
                .child(text("Sync to tempo").font(SMALL).color(DIM).grow(1.0))
                .child(el().size(34.0, 20.0).radius(10.0).fill(CYAN).box_shadow(glow(CYAN, 12.0, 0.4)).child(el().absolute(16.0, 2.0).size(16.0, 16.0).radius(8.0).fill(hex(0x061A20)))),
        );
    col()
        .key("browser")
        .w(248.0)
        .h_full()
        .padding(12.0)
        .pt(14.0)
        .gap(14.0)
        .fill(SIDE.alpha(0.72))
        .child(search)
        .child(seg)
        .child(folders)
        .child(files)
        .child(el().grow(1.0))
        .child(preview)
}

fn stat(name: &str, value: El) -> El {
    col().gap(3.0).child(text(name.to_uppercase()).font(TINY).color(FAINT)).child(value)
}

pub fn docker(s: &State, lives: &Lives) -> El {
    let tabs = row().gap(2.0).px(12.0).pt(6.0).center_y().children(["Mixer", "MIDI Editor", "FX Chain", "Routing", "Analyser"].into_iter().map(|t| {
        let dock = match t {
            "Mixer" => Some(Dock::Mixer),
            "Analyser" => Some(Dock::Analyser),
            _ => None,
        };
        let on = dock == Some(s.dock);
        let mut tab = row().h(34.0).px(14.0).gap(7.0).center_y().radius(9.0).role("tab").hover_fill(white(0.04));
        if on {
            tab = tab.fill(white(0.06)).child(el().size(7.0, 7.0).radius(3.5).fill(CYAN).box_shadow(glow(CYAN, 8.0, 1.0)));
        }
        if let Some(d) = dock {
            tab = tab.on_press(move |s: &mut State| s.dock = d);
        }
        tab.child(text(t).font(SMALL).color(if on { TEXT } else { DIM }))
    }));
    let bars = row().h(SPECTRUM_H).gap(3.0).items_end().children((0..SPECTRUM_BINS).map(|i| {
        let f = i as f32 / (SPECTRUM_BINS - 1) as f32;
        let hue = (20.0 - f * 190.0 + 360.0) % 360.0;
        let c = hsl(hue, 0.92, 0.62);
        el().grow(1.0).h(SPECTRUM_H).radius(3.0).clip_rounded(3.0).child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h(SPECTRUM_H)
                .radius(3.0)
                .linear_gradient(PI, [(0.0, c), (1.0, c.alpha(0.2))])
                .live_offset(&lives.spectrum[i]),
        )
    }));
    let spectrum = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL)
        .border(1.0, white(0.06))
        .child(row().justify_between().child(text("Master · Spectrum").font(SMALL).color(TEXT_2)).child(text("1/3 oct · slow").font(MONO).color(FAINT)))
        .child(bars)
        .child(row().justify_between().children(["20", "100", "500", "1k", "5k", "10k", "20k"].into_iter().map(|f| text(f).font(MONO).color(GHOST))));
    let meters = row().gap(6.0).children((0..2).map(|k| {
        col().gap(6.0).items_center().child(
            el().size(12.0, MASTER_METER_H)
                .radius(4.0)
                .clip_rounded(4.0)
                .fill(white(0.06))
                .child(el().absolute(0.0, 0.0).size(12.0, MASTER_METER_H).linear_gradient(0.0, [(0.0, TEAL), (0.6, CYAN), (0.88, AMBER), (1.0, REC)]).live_offset(&lives.master[k]))
                .child(el().absolute(0.0, 0.0).size(12.0, 2.0).fill(TEXT).live_offset(&lives.master_peak[k])),
        )
        .child(text(if k == 0 { "L" } else { "R" }).font(MONO).color(FAINT))
    }));
    let loudness = row()
        .w(340.0)
        .gap(14.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL)
        .border(1.0, white(0.06))
        .child(
            col()
                .grow(1.0)
                .gap(12.0)
                .child(stat("Short-term", row().gap(6.0).items_end().child(text("−∞").key("lufs").font(MONO_HUGE).color(TEXT).w(120.0).live_text(&lives.lufs)).child(text("LUFS").font(SMALL).color(FAINT))))
                .child(
                    row()
                        .gap(12.0)
                        .child(stat("Integrated", text("-9.8 LUFS").font(MONO_MID).color(TEXT)).grow(1.0))
                        .child(stat("True peak", text("−∞").key("tp").font(MONO_MID).color(TEXT).w(90.0).live_text(&lives.true_peak)).grow(1.0)),
                )
                .child(row().gap(12.0).child(stat("Range", text("6.4 LU").font(MONO_MID).color(TEXT)).grow(1.0)).child(stat("Phase", text("+0.82").font(MONO_MID).color(hex(0x7EEBD4))).grow(1.0))),
        )
        .child(meters);
    col()
        .key("docker")
        .w_full()
        .h(280.0)
        .fill(SIDE.alpha(0.84))
        .backdrop_blur(20.0)
        .shadow(-18.0, 40.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.35 })
        .child(hairline())
        .child(tabs)
        .child(hairline())
        .child(match s.dock {
            Dock::Mixer => mixer::compact(s, lives),
            Dock::Analyser => row().grow(1.0).min_h(0.0).gap(16.0).padding(16.0).pt(14.0).child(spectrum).child(loudness),
        })
}

fn hsl(h: f32, s: f32, l: f32) -> Color {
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
