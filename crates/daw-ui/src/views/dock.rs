use super::mixer;
use crate::app::{Dock, State};
use crate::kit::{self, icon, meter, stat, well};
use crate::theme::*;
use rune_ui::{Color, El, PopupItem, PopupMenu, Tx, col, el, row, text};

const MASTER_H: f32 = 170.0;

pub(crate) use crate::theme::hsl;

const SPECTRUM_DB: [f32; 7] = [0.0, -12.0, -24.0, -36.0, -48.0, -60.0, -72.0];
const SPECTRUM_HZ: [(f32, &str); 10] = [(20.0, "20"), (50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10_000.0, "10k"), (20_000.0, "20k")];
const AXIS_W: f32 = 30.0;

pub(crate) const WAVE_COLUMNS: usize = 1024;
pub(super) const WAVE_DEFAULT: u8 = 3;

pub(crate) fn wave_mono(s: &State) -> bool {
    s.settings.master_wave_mono || s.project.master.mono != daw_core::strip::MonoMode::Stereo
}

pub(super) const WAVE_WINDOWS: [u8; 5] = [1, 3, 5, 10, 20];

pub(crate) fn wave_seconds(choice: Option<u8>) -> u8 {
    choice.filter(|v| WAVE_WINDOWS.contains(v)).unwrap_or(WAVE_DEFAULT)
}

pub(super) fn color_toggle(s: &State, wave: bool) -> El {
    let plain = if wave { s.settings.plain_waveform } else { s.settings.plain_stereo_image };
    row().key(if wave { "wave-color" } else { "image-color" }).size(26.0, 24.0).radius(6.0).center().gap(2.0)
        .fill(fg(if plain { 0.04 } else { 0.09 })).hover_fill(fg(0.14))
        .role("button").label("Frequency colors").focusable(true)
        .children([hex(0xFF9B42), hex(0x24E4D9), hex(0xB27EFF)].into_iter().map(|c| el().size(4.0, 12.0).radius(2.0).fill(if plain { DIM() } else { accent_text(c) })))
        .help("Toggle frequency colors. Orange shows lows, teal mids and violet highs.")
        .on_press(move |s: &mut State| {
            let value = if wave { &mut s.settings.plain_waveform } else { &mut s.settings.plain_stereo_image };
            *value = !*value;
            s.save_settings();
        })
}

pub(super) fn waveform(s: &State, width: f32) -> El {
    use rune_ui::{ElementShader, ShaderSpec, ShaderUniforms};
    thread_local! {
        static WAVE: ShaderSpec = ShaderSpec::new(concat!("const MONO: bool = false;\n", include_str!("master_wave.wgsl")));
        static SUM: ShaderSpec = ShaderSpec::new(concat!("const MONO: bool = true;\n", include_str!("master_wave.wgsl")));
    }
    let seconds = wave_seconds(s.settings.master_wave_seconds);
    let mono = wave_mono(s);
    let shader = if mono { SUM.with(Clone::clone) } else { WAVE.with(Clone::clone) };
    let tiles = s.lives.master_wave.as_chunks::<8>().0.iter().zip(s.lives.wave_colors.as_chunks::<8>().0).map(|(chunk, colors)| {
        let mut uniforms = chunk.iter().fold(ShaderUniforms::new(), |u, live| u.live_vec4(live));
        for color in colors {
            uniforms = if s.settings.plain_waveform { uniforms.vec4([-1.0; 4]) } else { uniforms.live_vec4(color) };
        }
        el().grow(1.0).h_full().fill(fg(0.001)).shader(ElementShader::new(shader.clone()).uniforms(uniforms))
    });
    let labels = if mono { col().w(16.0).center().child(text("M").font(MONO).color(accent_text(CYAN()))) } else { col().w(16.0).children([("L", CYAN()), ("R", VIOLET())].map(|(name, color)| {
        el().grow(1.0).center().child(text(name).font(MONO).color(accent_text(color)))
    })) };
    let plot = row().key("master-wave").grow(1.0).min_h(50.0).child(labels)
        .child(row().grow(1.0).min_w(0.0).items_stretch().radius(5.0).fill(fg(0.025)).children(tiles));
    let hold = kit::text_button("wave-hold", if s.wave_hold { "Resume" } else { "Hold" }, s.wave_hold.then(CYAN))
        .help("Freeze the waveform while the master meters keep following the output")
        .on_press(|s: &mut State| s.wave_hold = !s.wave_hold);
    let mode = kit::text_button("wave-mode", if s.settings.master_wave_mono { "Mono" } else { "Auto" }, s.settings.master_wave_mono.then(CYAN))
        .help("Auto follows the master. Mono displays (L + R) / 2 without changing playback.")
        .on_press(|s: &mut State| {
            s.settings.master_wave_mono = !s.settings.master_wave_mono;
            s.wave_hold = false;
            s.save_settings();
        });
    let times = row().gap(4.0).children(WAVE_WINDOWS.map(|n| {
        let selected = seconds == n;
        el().key(format!("wave-{n}")).role("button").label(format!("{n} seconds")).focusable(true)
            .grow(1.0).h(24.0).center().radius(6.0).fill(if selected { CYAN().alpha(0.14) } else { fg(0.04) })
            .hover_fill(fg(0.1)).child(text(format!("{n} s")).font(MONO).color(if selected { accent_text(CYAN()) } else { DIM() }))
            .on_press(move |s: &mut State| {
                s.settings.master_wave_seconds = (n != WAVE_DEFAULT).then_some(n);
                s.wave_hold = false;
                s.save_settings();
            })
    }));
    well().w(width).gap(8.0).py(10.0).px(12.0)
        .child(row().center_y().gap(4.0).child(text(if width < 320.0 { "Waveform" } else { "Master · Waveform" }).font(SMALL).color(TEXT_2()).grow(1.0).min_w(0.0).truncate()).child(color_toggle(s, true)).child(mode).child(hold))
        .child(plot)
        .child(row().ml(16.0).justify_between().child(text(format!("−{seconds} s")).font(MONO).color(FAINT()))
            .child(text("0 dBFS").font(MONO).color(FAINT()))
            .child(text(if s.wave_hold { "Held" } else { "Now" }).font(MONO).color(FAINT())))
        .child(times)
}

fn analyzer(s: &State) -> El {
    let [width, height] = s.lives.analyzer_size.get();
    horizontal_analyzer(s, width, height)
}

pub(super) fn horizontal_analyzer(s: &State, width: f32, height: f32) -> El {
    let lives = &s.lives;
    let width = width.max(920.0);
    let height = height.max(228.0);
    let extra = width - 920.0;
    let wave_width = 250.0 + (extra * 0.36).floor();
    let image_width = (180.0 + (extra * 0.24).floor()).min(height.max(244.0));
    let meter_width = (216.0 + extra * 0.25).min(340.0);
    let spectrum_width = width - wave_width - image_width - meter_width - 60.0;
    let pop = |view: El, panel: crate::popout::Panel, title: &'static str| {
        view.on_press(move |s: &mut State, tx: &mut Tx| crate::popout::launch(s, panel.clone(), title.into(), tx))
    };
    use crate::popout::Panel;
    kit::scroll_bars_xy(row().key("analyzer-scroll").grow(1.0).min_h(0.0).min_w(0.0).scroll_xy()
        .child(row().size(width, height).gap(12.0).padding(12.0).items_stretch()
            .child(pop(waveform(s, wave_width), Panel::Wave, "Master waveform"))
            .child(pop(spectrum(s, spectrum_width, lives.spectrum_size.get()), Panel::Spectrum, "Master spectrum"))
            .child(pop(lives.stereo.view(image_width, height, &lives.correlation, false, color_toggle(s, false)), Panel::Image, "Stereo image"))
            .child(pop(loudness(s, meter_width, height).key("master-loudness"), Panel::Levels, "Master loudness"))))
}

pub(crate) fn inspector(s: &State, panel: &crate::popout::Panel, width: f32, height: f32, measured: Option<[f32; 2]>) -> El {
    use crate::popout::Panel;
    match panel {
        Panel::Wave => waveform(s, width),
        Panel::Spectrum => spectrum(s, width, measured.unwrap_or([width - 66., height - 74.])),
        Panel::Image => s.lives.stereo.view(width, height + 24., &s.lives.correlation, true, color_toggle(s, false)),
        Panel::Levels => loudness(s, width, height + 24.),
        #[cfg(windows)]
        Panel::Plugin { .. } => unreachable!(),
        Panel::Effect { .. } => unreachable!(),
    }
}

pub(super) fn spectrum(s: &State, spectrum_width: f32, [w, h]: [f32; 2]) -> El {
    let lives = &s.lives;
    let h = h.max(40.0);
    let floor = daw_engine::SPECTRUM_FLOOR_DB;
    let y_of = |db: f32| (db / floor).clamp(0.0, 1.0) * h;
    let grid = SPECTRUM_DB.iter().map(|&db| el().absolute(0.0, y_of(db).min(h - 1.0)).w_full().h(1.0).fill(fg(if db == 0.0 { 0.08 } else { 0.04 })));
    let lines = [10.0f32, 100.0, 1000.0, 10_000.0].into_iter().flat_map(|decade| (1..10).map(move |m| (decade * m as f32, m))).filter(|(hz, _)| (20.0..=20_000.0).contains(hz)).map(|(hz, m)| el().absolute((hz / 20.0).log10() / 3.0 * w, 0.0).w(1.0).h(h).fill(fg(if m == 1 { 0.07 } else { 0.03 })));
    let curve = super::fx_kit::spectrum_curve(&lives.master_curve, [w, h]);
    let area = el().key("spectrum-area").grow(1.0).min_w(0.0).min_h(0.0).clip_rounded(3.0).children(lines).children(grid).child(curve);
    let db_axis = el().w(AXIS_W).h_full().clip_rounded(0.0).children(SPECTRUM_DB.iter().map(|&db| {
        let label = if db == 0.0 { "0".to_string() } else { format!("{db:.0}") };
        text(label).font(MONO).color(GHOST()).absolute(0.0, (y_of(db) - 7.0).clamp(-2.0, h - 12.0)).w(AXIS_W - 6.0).align(rune_ui::Align::End)
    }));
    let hz_axis = el().h(14.0).ml(AXIS_W + 8.0).children(SPECTRUM_HZ.iter().filter(|&&(hz, _)| {
        w >= 410.0 || matches!(hz as u32, 20 | 100 | 1000 | 20000) || (w >= 245.0 && matches!(hz as u32, 500 | 5000))
    }).map(|&(hz, name)| {
        let x = (hz / 20.0).log10() / 3.0 * w;
        text(name).font(MONO).color(GHOST()).absolute((x - 14.0).clamp(0.0, (w - 28.0).max(0.0)), 0.0).w(28.0).align(rune_ui::Align::Center)
    }));
    well()
        .w(spectrum_width)
        .min_h(0.0)
        .gap(8.0)
        .py(12.0)
        .px(14.0)
        .child(row().justify_between().child(text("Master · Spectrum").font(SMALL).color(TEXT_2())).child(text(if spectrum_width < 290.0 { "dB" } else { "dB · 8192 pt · Hann" }).font(MONO).color(FAINT())))
        .child(row().grow(1.0).min_h(0.0).gap(8.0).child(db_axis).child(area))
        .child(hz_axis)
}

pub(super) fn loudness(s: &State, meter_width: f32, height: f32) -> El {
    let lives = &s.lives;
    let readings = if meter_width < 320.0 {
        col().grow(1.0).justify_between()
            .child(stat("Short-term LUFS", text("--").key("lufs").font(MONO_HUGE).color(TEXT()).live_text(&lives.short_term)))
            .child(stat("Integrated", text("--").key("lufs-i").font(MONO_MID).color(TEXT()).live_text(&lives.integrated)))
            .child(stat("Momentary", text("--").key("lufs-m").font(MONO_MID).color(TEXT()).live_text(&lives.momentary)))
            .child(stat("Peak", text("--").key("peak").font(MONO_MID).color(TEXT()).live_text(&lives.peak)))
    } else {
        col().grow(1.0).justify_between()
            .child(stat("Short-term LUFS", text("--").key("lufs").font(MONO_HUGE).color(TEXT()).live_text(&lives.short_term)))
            .child(stat("Integrated", text("--").key("lufs-i").font(MONO_MID).color(TEXT()).live_text(&lives.integrated)))
            .child(row().gap(12.0)
                .child(stat("Momentary", text("--").key("lufs-m").font(MONO_MID).color(TEXT()).live_text(&lives.momentary)).grow(1.0))
                .child(stat("Peak", text("--").key("peak").font(MONO_MID).color(TEXT()).live_text(&lives.peak)).grow(1.0)))
    };
    row()
        .w(meter_width)
        .gap(14.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL())
        .border(1.0, fg(0.06))
        .child(readings)
        .child(meter::stereo_labeled(&lives.master, (height - 74.0).max(MASTER_H - 16.0), 12.0, &kit::Palette::master()))
}

/// Pick a track for `id` to send to, leaving out ones that would feed back.
pub(crate) fn add_send_menu(s: &State, id: daw_core::TrackId, anchor: &str, tx: &mut Tx) {
    if s.project.track(id).is_none() {
        return;
    }
    let routing = s.project.routing();
    let open: Vec<&daw_core::Track> = s.project.tracks.iter().filter(|x| x.id != id && !routing.feeds(x.id, id)).collect();
    let menu = if open.is_empty() {
        PopupMenu::new().item(PopupItem::new("none", "No other tracks").enabled(false))
    } else {
        open.iter().fold(PopupMenu::new(), |m, x| m.item(PopupItem::new(format!("{}", x.id.0), x.name.clone())))
    };
    tx.popup_menu(crate::keys::hint(&s.settings, menu), anchor.to_string(), move |s: &mut State, picked, _| {
        if let Some(to) = picked.and_then(|p| p.parse().ok()).map(daw_core::TrackId) {
            s.add_send(id, to);
        }
    });
}

fn height_option(s: &State) -> PopupItem {
    PopupItem::new("height-per-tab", "Remember height per tab").checked(s.settings.sizes.per_tab)
}

pub(super) fn toggle_heights(s: &mut State) {
    let height = s.dock_h();
    let panel = s.bottom_panel();
    let sizes = &mut s.settings.sizes;
    sizes.per_tab = !sizes.per_tab;
    if sizes.per_tab {
        sizes.docks.entry(panel).or_insert(height);
    } else {
        sizes.dock = Some(height);
    }
    s.save_settings();
}

/// The dock's tabs: one per docked panel. Dragging a tab up out of the bar gives its panel a
/// window of its own.
fn tabs(s: &State) -> El {
    let current = (!s.settings.hide_dock).then_some(s.bottom_panel());
    row().gap(4.0).role("tablist").children(s.docked_panels().into_iter().map(|p| {
        kit::tab(p.name(), Some(p) == current)
            .key(format!("dock-tab-{}", p.id()))
            .on_press(move |s: &mut State| if s.bottom_panel() == p && !s.settings.hide_dock { s.toggle_dock() } else { s.show_dock(p) })
            .on_drag(move |s: &mut State, d: &mut rune_ui::Drag, tx: &mut Tx| {
                if d.phase == rune_ui::Phase::Up && d.dy < -TEAR {
                    s.float_panel(p, Some(tx));
                }
            })
            .on_secondary_press_local(move |s: &mut State, e: rune_ui::PointerEvent, tx: &mut Tx| {
                let menu = PopupMenu::new().item(PopupItem::new("float", "Open in a window")).item(height_option(s));
                let menu = if p.core() { menu } else { menu.item(PopupItem::new("close", "Close tab")) };
                tx.popup_menu(menu, e.window(), move |s: &mut State, id: Option<&str>, tx: &mut Tx| match id {
                    Some("height-per-tab") => toggle_heights(s),
                    Some("float") => s.float_panel(p, Some(tx)),
                    Some("close") => s.close_tab(p),
                    _ => {}
                });
            })
    }))
}

/// The dock's top edge: drag it to make the panel taller or shorter.
pub(super) fn edge() -> El {
    el().key("dock-edge")
        .w_full()
        .h(5.0)
        .fill(fg(0.06))
        .child(
            el().absolute(0.0, -3.0)
                .w_full()
                .h(11.0)
                .hover_fill(fg(0.12))
                .cursor(rune_ui::Cursor::ResizeNs)
                .role("separator")
                .label("Drag to resize the bottom panel")
                .raise()
                .on_drag(move |s: &mut State, d: &mut rune_ui::Drag, tx: &mut Tx| {
                    tx.instant();
                    match d.phase {
                        rune_ui::Phase::Down => s.resize_from = Some(if s.settings.hide_dock { 44.0 } else { s.dock_h() }),
                        rune_ui::Phase::Move => {
                            if let Some(from) = s.resize_from {
                                if s.settings.hide_dock && d.dy >= -3.0 {
                                    return;
                                }
                                s.settings.hide_dock = false;
                                let h = (from - d.dy).clamp(daw_core::layout::DOCK_MIN, s.dock_most());
                                let panel = s.bottom_panel();
                                s.settings.sizes.resize_dock(panel, h);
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
        Dock::Media => super::browser::content(s, mixer_geo.height, false, mixer_geo.viewport),
        Dock::Analyzer => analyzer(s),
        Dock::Midi => super::piano::view(s),
        Dock::Fx => super::fx::panel(s),
        Dock::Video => video(s, false, false),
        Dock::Scripts => super::panels::view(s),
        Dock::Performance => super::performance::view(s),
        Dock::Console => console(s, false),
        Dock::Groups => super::groups::view(s),
        Dock::Matrix => super::matrix::view(s),
        Dock::Code => super::code::view(s),
    }
}

/// The Video panel: the picture at the playhead, keeping its aspect ratio or stretched as
/// REAPER's video window's options say, which its right click menu holds.
pub(crate) fn video(s: &State, floating: bool, full: bool) -> El {
    let picture = match &s.video.showing {
        Some(_) if s.settings.video_stretch => el().w_full().h_full().pixels(&s.video.pixels),
        Some(_) => el().w_full().h_full().pixels_fit(&s.video.pixels, rune_ui::SurfaceFit::Fit),
        None => col().w_full().h_full().center().child(text("No video at the playhead").font(SMALL).color(FAINT())),
    };
    let frame = if full { col().fill(rune_ui::Color::BLACK) } else { well().px(VIDEO_PAD).py(VIDEO_PAD) };
    let frame = if floating {
        frame.on_double_press(|_: &mut State, tx: &mut Tx| tx.toggle_full_screen())
    } else { frame };
    frame
        .key("video-panel")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(if full { picture } else { el().grow(1.0).w_full().min_h(0.0).radius(4.0).clip_rounded(4.0).fill(rune_ui::Color::BLACK).child(picture) })
        .on_secondary_press(|s: &mut State, at, tx: &mut Tx| super::menus::show(s, super::prefs::video_menu(s), at, tx))
}

/// The Video panel's padding around its picture.
pub const VIDEO_PAD: f32 = 8.0;

/// Reclaim the tabs and hairline when the mixer is the only docked tool.
pub(super) const SINGLE_TAB_H: f32 = 42.;

pub fn view(s: &State, mixer_geo: mixer::Geo) -> El {
    let docked = s.docked_panels();
    let panel = s.bottom_panel();
    let shown = !s.settings.hide_dock && docked.contains(&panel);
    let floating = s.settings.floating.len();
    let tabs = row()
        .key("dock-tabs")
        .px(12.0)
        .py(6.0)
        .gap(6.0)
        .center_y()
        .child(kit::scroll_bar_x(tabs(s).key("dock-tab-list").min_w(0.0).shrink().scroll_x()))
        .children((!s.separate_panels()).then(|| {
            kit::text_button("dock-more", "More ▾", None).help("Open another panel or change how tab heights are remembered").on_press(|s: &mut State, tx: &mut Tx| {
                let menu = s.more_panels().fold(PopupMenu::new(), |m, p| m.item(PopupItem::new(p.id(), p.name())));
                let menu = menu.separator().item(height_option(s));
                tx.popup_menu(menu, "dock-more", |s: &mut State, id: Option<&str>, _| {
                    if id == Some("height-per-tab") { toggle_heights(s); }
                    else if let Some(p) = id.and_then(crate::app::Dock::parse) {
                        s.show_dock(p);
                    }
                });
            })
        }))
        .children((!s.separate_panels() && floating > 0).then(|| text(format!("{floating} in {}", if floating == 1 { "a window" } else { "windows" })).font(SMALL).color(FAINT()).px(8.0)))
        .child(el().grow(1.0))
        .children(shown.then(|| {
            let p = panel;
            kit::ghost_button("dock-float", icon::POP_OUT, 28.0, "Open this panel in a window of its own").on_press(move |s: &mut State, tx: &mut Tx| s.float_panel(p, Some(tx)))
        }))
        .child(
            kit::ghost_button("dock-toggle", icon::PANEL_BOTTOM, 28.0, if s.settings.hide_dock { "Show the bottom panel (Alt+D)" } else { "Hide the bottom panel (Alt+D)" })
                .on_press(|s: &mut State| s.toggle_dock()),
        );
    if !shown || panel == Dock::Performance {
        return col().key("docker").w_full().fill(SIDE().alpha(0.84)).backdrop_blur(crate::theme::blur(20.0)).child(if panel == Dock::Performance || !docked.contains(&panel) { kit::hairline() } else { edge() }).child(tabs);
    }
    col()
        .key("docker")
        .w_full()
        .h(s.dock_h())
        .min_h(0.0)
        .shrink()
        .fill(SIDE().alpha(0.84))
        .backdrop_blur(crate::theme::blur(20.0))
        .shadow(-18.0, 40.0, SHADOW())
        .child(edge())
        .child(tabs)
        .child(kit::hairline())
        .children((!s.fx_expanded || panel != Dock::Fx).then(|| body(s, panel, mixer_geo)))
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
pub(super) fn console(s: &State, narrow: bool) -> El {
    let c = &s.console;
    let info = s.engine.as_ref().map(|e| e.info().clone());
    let device = info.as_ref().map_or("No audio".to_string(), |i| format!("{} · {}", i.host, i.name));
    let rate = info.as_ref().map_or("–".to_string(), |i| format!("{} Hz", i.sample_rate));
    let buffer = s.engine.as_ref().and_then(|e| e.buffer_frames()).map_or("–".to_string(), |b| format!("{b} frames"));
    let fact = |name: &str, value: String| col().gap(2.0).min_w(0.).child(text(name.to_string()).font(SMALL).color(FAINT())).child(text(value.clone()).font(MONO).color(TEXT_2()).truncate().help(value));
    let pair = |a: El, b: El| row().gap(12.0).child(a.w(108.0)).child(b);
    let facts = col()
        .w(260.0)
        .gap(10.0)
        .py(12.0)
        .px(14.0)
        .radius(14.0)
        .fill(WELL())
        .border(1.0, fg(0.06))
        .child(fact("Device", device))
        .child(pair(fact("Rate", rate), fact("Buffer", buffer)))
        .child(pair(fact("DSP load", format!("{:.0}%", c.load * 100.0)), fact("Frame", format!("{:.1} ms", c.frame_ms))))
        .child(pair(fact("Late blocks", c.misses.to_string()), fact("Dropouts", c.dropouts.to_string())))
        .child(pair(fact("Graph", format!("generation {}", c.generation)), fact("Compensation", s.engine.as_ref().map_or("–".to_string(), |e| format!("{:.1} ms", e.latency() as f64 * 1000.0 / e.sample_rate().max(1.0))))));
    let level = LEVELS[s.console_level.min(LEVELS.len() - 1)].1;
    let lines = crate::console::lines(400, level, &s.console_filter.text);
    let empty = lines.is_empty();
    let rows = col().gap(1.0).children(lines.into_iter().map(|l| {
        let meta = row().gap(8.)
            .child(text(format!("{:>8.2}", l.at)).font(MONO).color(GHOST()))
            .child(text(l.level).font(MONO).color(level_color(l.level)).w(44.0))
            .child(text(l.source).font(MONO).color(FAINT()).w(80.0).truncate());
        let message = text(l.text).font(MONO).color(level_color(l.level)).min_w(0.).wrap();
        if narrow {
            col().gap(2.).py(5.).child(meta).child(message.w_full())
        } else {
            row().gap(10.).px(8.).py(2.).child(meta).child(message.grow(1.))
        }
    }));
    let search = || kit::field::search("console-filter", &s.console_filter, "Filter the log", |s: &mut State| &mut s.console_filter);
    let bar = row()
        .gap(8.0)
        .center_y()
        .children((!narrow).then(|| search().w(260.0)))
        .child(row().gap(2.0).children(LEVELS.iter().enumerate().map(|(i, (name, _))| {
            let on = s.console_level == i;
            row()
                .key(format!("console-level-{name}"))
                .px(if narrow { 6.0 } else { 10.0 })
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
        .min_h(0.0)
        .gap(8.0)
        .py(10.0)
        .px(10.0)
        .children(narrow.then(|| search().w_full()))
        .child(bar)
        .child(if empty {
            el().grow(1.0).center().child(text("Nothing logged yet").font(SMALL).color(FAINT()))
        } else {
            crate::kit::scroll_bar(col().key("console-lines").grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::stick_bottom()).child(rows))
        });
    if narrow {
        col().grow(1.).min_h(0.).gap(8.).padding(8.).child(facts.w_full()).child(log)
    } else {
        row().grow(1.).min_h(0.).gap(12.).px(16.).pb(12.).child(facts).child(log)
    }
}

#[cfg(test)]
mod tests {
    use super::{Dock, toggle_heights};
    use crate::app::State;

    #[test]
    fn analyzer_fits_the_meter_next_to_both_plots_at_desktop_sizes() {
        for size in [(1280.0, 720.0), (1536.0, 864.0), (1920.0, 1080.0)] {
            let mut s = State::new();
            s.dock = Dock::Analyzer;
            let mut rt = rune_ui::Runtime::new(s, crate::app::view, size, rune_ui::Env::new(true, 1.0));
            for i in 0..8 { rt.frame(i as f64 / 60.0); }
            let [x, _, w, _] = crate::cursor::rect(&rt, "analyzer-scroll");
            let [mx, _, mw, _] = crate::cursor::rect(&rt, "master-loudness");
            let [sx, _, sw, _] = crate::cursor::rect(&rt, "master-image");
            let [px, _, pw, ph] = crate::cursor::rect(&rt, "stereo-scope");
            assert!((pw - ph).abs() < 1.0 && px >= sx && px + pw <= sx + sw);
            assert!(sx + sw + 10.0 <= mx);
            assert!((x + w - mx - mw - 12.0).abs() < 2.0, "{size:?}: {x} {w} {mx} {mw}");
        }
    }

    #[test]
    fn master_waveform_remembers_duration_but_hold_is_temporary() {
        let mut s = State::new();
        s.dock = Dock::Analyzer;
        assert_eq!(super::wave_seconds(None), 3);
        assert_eq!(super::wave_seconds(Some(255)), 3);
        let mut rt = crate::cursor::window(s);
        let mut t = 1.0;
        let mut press = |rt: &mut rune_ui::Runtime<State>, key: &str| {
            crate::cursor::click_with(rt, key, Default::default(), &mut t);
        };
        press(&mut rt, "wave-hold");
        assert!(rt.state.wave_hold);
        press(&mut rt, "wave-10");
        assert!(!rt.state.wave_hold);
        let path = daw_core::scratch::path("wave-settings.yaml");
        rt.state.settings.save(&path).unwrap();
        assert_eq!(daw_core::settings::Settings::load(&path).master_wave_seconds, Some(10));
        let _ = std::fs::remove_file(path);
        press(&mut rt, "wave-mode");
        assert!(super::wave_mono(&rt.state));
        press(&mut rt, "wave-mode");
        assert!(!super::wave_mono(&rt.state));
        rt.update(|s, _| s.project.master.mono = daw_core::strip::MonoMode::Mono);
        assert!(super::wave_mono(&rt.state));
        press(&mut rt, "wave-color");
        press(&mut rt, "image-color");
        assert!(rt.state.settings.plain_waveform && rt.state.settings.plain_stereo_image);
        assert!(rt.state.popouts.is_empty());
        press(&mut rt, "master-wave");
        assert!(crate::popout::open(&rt.state, &crate::popout::Panel::Wave));
        press(&mut rt, "wave-3");
        assert_eq!(rt.state.settings.master_wave_seconds, None);
    }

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

    fn drag(rt: &mut rune_ui::Runtime<State>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        for i in 1..=10 {
            let f = i as f32 / 10.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            rt.frame(f as f64);
        }
        rt.pointer_up(to.0, to.1);
        for i in 0..4 {
            rt.frame(1.0 + i as f64 / 60.0);
        }
    }

    #[test]
    fn shared_height_stays_put_and_independent_heights_survive_switching_modes() {
        let mut s = State::new();
        let initial = s.dock_h();
        for panel in Dock::ALL {
            s.dock = panel;
            assert_eq!(s.dock_h(), initial);
        }
        s.settings.sizes.resize_dock(Dock::Mixer, 350.0);
        s.dock = Dock::Fx;
        assert_eq!(s.dock_h(), 350.0);
        toggle_heights(&mut s);
        s.settings.sizes.resize_dock(Dock::Fx, 515.0);
        s.dock = Dock::Midi;
        assert_eq!(s.dock_h(), 350.0);
        toggle_heights(&mut s);
        s.dock = Dock::Fx;
        assert_eq!(s.dock_h(), 350.0);
        toggle_heights(&mut s);
        assert_eq!(s.dock_h(), 515.0);
    }

    #[test]
    fn fx_splitter_can_be_dragged_back_up_from_minimum_and_folded() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.show_dock(crate::app::Dock::Fx);
        let mut rt = crate::cursor::window(s);
        for hidden in [false, true] {
            rt.state.settings.hide_dock = hidden;
            rt.state.settings.sizes.resize_dock(crate::app::Dock::Fx, daw_core::layout::DOCK_MIN);
            rt.frame(1.0 + u8::from(hidden) as f64);
            let [x, y, w, _] = crate::cursor::rect(&rt, "dock-edge");
            drag(&mut rt, (x + w * 0.5, y + 2.0), (x + w * 0.5, y - 280.0));
            assert!(!rt.state.settings.hide_dock);
            assert!(rt.state.dock_h() > 250.0);
        }
    }

    #[test]
    fn the_bottom_panel_and_browser_drag_as_far_as_the_window_lets_them() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        s.dock = crate::app::Dock::Mixer;
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (2560.0, 1440.0), rune_ui::Env::new(true, 1.0));
        rt.frame(0.0);
        let edge = crate::cursor::rect(&rt, "dock-edge");
        drag(&mut rt, (800.0, edge[1]), (800.0, 0.0));
        let work = crate::cursor::rect(&rt, "work");
        let dock = rt.state.dock_h();
        assert!(dock > 1000.0 && (dock - (work[3] - super::super::arrange::minimum_height(&rt.state))).abs() < 1.0, "the panel went up until the arrange kept its ruler and a track: {dock} in {}", work[3]);
        let browser = crate::cursor::rect(&rt, "browser");
        drag(&mut rt, (browser[0] + browser[2], 400.0), (2560.0, 400.0));
        let shown = crate::cursor::rect(&rt, "browser")[2];
        assert!(shown > 1500.0, "the browser widened well past its old limit: {shown}");
        assert!(crate::cursor::rect(&rt, "arrange")[2] >= super::super::arrange::LEAST_W - 1.0, "the arrange kept its track panel and some lanes");
    }
}
