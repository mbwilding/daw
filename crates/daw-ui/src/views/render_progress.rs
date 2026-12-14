//! The render window: the file's wave drawn as it renders, red where it goes over 0 dB, with
//! how long it has taken and has left, its speed and peak, and Pause, Stop and Hide; once done,
//! each file's levels. REAPER's render progress window, drawn as the rest of the app is.

use crate::app::State;
use crate::kit;
use crate::render_watch::{BINS, Watch};
use crate::theme::*;
use rune_ui::{El, Shape, Tx, canvas, col, el, memo, row, text};
use std::time::Duration;

const W: f32 = 640.0;
const WAVE_W: f32 = W - 48.0;
const WAVE_H: f32 = 132.0;

pub fn view(s: &State, w: &Watch) -> El {
    let running = s.rendering.is_some() && w.took.is_none();
    let title = match (running, w.paused(), w.stopped) {
        (true, _, _) if w.stopping() => "Stopping render…",
        (true, true, _) => "Render paused",
        (true, false, _) => "Rendering",
        (false, _, true) => "Render stopped",
        (false, _, false) => "Rendered",
    };
    let file = (w.files > 1).then(|| text(format!("File {} of {}", w.file + 1, w.files)).font(SMALL).color(DIM()));
    let header = row().w_full().center_y().justify_between().child(text(title).font(TITLE).color(TEXT())).children(file);
    let name = text(w.name.clone()).key("render-progress-name").font(MONO).color(TEXT_2()).truncate();
    let card = kit::dialog::<State>("render-progress", "Render progress", W, 24.0)
        .gap(14.0)
        .child(col().w_full().gap(4.0).child(header).child(name))
        .child(wave(w, running))
        .child(progress_bar(w.done, w.paused()))
        .child(readouts(w))
        .children((!running).then(|| super::render::stats(s)).flatten())
        .child(footer(s, w, running));
    kit::scrim("render-progress-scrim", card, State::close_render_window)
}

/// The wave across the whole file, a lane for each channel it writes, each mirrored about its
/// middle, as far as it has got.
fn wave(w: &Watch, running: bool) -> El {
    let lanes = w.wave.lanes.max(1);
    let h = wave_height(lanes);
    let filled = &w.wave.peaks[..(w.filled * lanes).min(w.wave.peaks.len())];
    let key = (w.file, w.filled, lanes, w.overs, running, filled.iter().fold(0u32, |h, v| h.wrapping_mul(31).wrapping_add(v.to_bits())));
    let lane_h = h / lanes as f32;
    let gutter = if lanes > 1 && lane_h >= 12.0 { 22.0 } else { 0.0 };
    let ww = WAVE_W - gutter;
    let picture = memo("render-progress-wave", key, || canvas(wave_shape(w, running, (ww, h)).view_box(ww, h)).absolute(gutter, 0.0).size(ww, h));
    let names = (gutter > 0.0).then(|| (0..lanes).map(move |l| el().absolute(0.0, l as f32 * lane_h).size(gutter, lane_h).center().child(text(lane_name(l, lanes)).font(TINY).color(DIM()))));
    el().key("render-progress-wave").size(WAVE_W, h).radius(10.0).fill(WELL()).border(1.0, fg(0.06)).child(picture).children(names.into_iter().flatten())
}

/// Stereo's lanes are L and R; wider files number theirs.
fn lane_name(lane: usize, lanes: usize) -> String {
    match (lanes, lane) {
        (2, 0) => "L".into(),
        (2, 1) => "R".into(),
        _ => (lane + 1).to_string(),
    }
}

/// Taller for more lanes, up to a limit past which they share it.
fn wave_height(lanes: usize) -> f32 {
    (lanes as f32 * 30.0).clamp(WAVE_H, 3.0 * WAVE_H)
}

fn wave_shape(w: &Watch, running: bool, (ww, h): (f32, f32)) -> Shape {
    let lanes = w.wave.lanes.max(1);
    let lane_h = h / lanes as f32;
    let step = ww / BINS as f32;
    let x = |k: usize| k as f32 * step;
    let n = w.filled.min(BINS);
    let mut sh = Shape::new();
    for l in 0..lanes {
        let mid = lane_h * (l as f32 + 0.5);
        let reach = (lane_h / 2.0 - lane_h.min(132.0) * 0.05).max(1.0);
        sh = sh.rect([0.0, mid - 0.5, ww, 1.0], fg(0.08));
        if l > 0 {
            sh = sh.rect([0.0, lane_h * l as f32 - 0.5, ww, 1.0], fg(0.1));
        }
        let overs = (0..n).filter(|&k| w.wave.at(l, k).1);
        for k in overs.clone() {
            sh = sh.rect([x(k), mid - lane_h / 2.0, step.max(1.0), lane_h], REC().alpha(0.22));
        }
        if n > 0 {
            let v = |k: usize| w.wave.at(l, k).0.min(1.0) * reach;
            for side in [-1.0f32, 1.0] {
                let edge = (0..n).map(|k| [x(k) + step * 0.5, mid + side * v(k)]);
                let half: Vec<[f32; 2]> = std::iter::once([0.0, mid]).chain(edge).chain(std::iter::once([x(n), mid])).collect();
                sh = sh.fill(half, CYAN().alpha(0.75));
            }
            for k in overs {
                sh = sh.rect([x(k), mid - reach, step.max(1.0), 2.0 * reach], REC());
            }
        }
    }
    if running && n > 0 {
        sh = sh.rect([x(n) - 1.0, 0.0, 2.0, h], TEXT().alpha(0.8));
    }
    sh
}

fn progress_bar(done: f32, paused: bool) -> El {
    let track = WAVE_W - 56.0;
    let fill = el().w(track).h(6.0).radius(3.0).fill(fg(0.08)).child(el().absolute(0.0, 0.0).w(track * done.clamp(0.0, 1.0)).h(6.0).radius(3.0).fill(if paused { AMBER() } else { CYAN() }));
    row().w_full().gap(12.0).center_y().child(fill).child(text(format!("{:.0}%", done * 100.0)).key("render-progress-percent").font(MONO).color(TEXT_2()).w(44.0))
}

fn readouts(w: &Watch) -> El {
    let cell = |key: &str, name: &str, value: String, color: rune_ui::Color| col().key(key).gap(2.0).grow(1.0).child(text(name.to_string()).font(TINY).color(DIM())).child(text(value).font(MONO).color(color));
    let peak = if w.peak > 0.0 { 20.0 * w.peak.log10() } else { f32::NEG_INFINITY };
    let over = w.overs > 0;
    row()
        .w_full()
        .gap(12.0)
        .child(cell("render-progress-elapsed", "Elapsed", clock(w.elapsed()), TEXT()))
        .child(cell("render-progress-remaining", "Remaining", w.remaining().map_or("–".into(), clock), TEXT()))
        .child(cell("render-progress-speed", "Speed", if w.done > 0.0 { format!("{:.1}×", w.speed()) } else { "–".into() }, TEXT()))
        .child(cell("render-progress-peak", "Peak", if peak.is_finite() { format!("{peak:+.1} dB") } else { "−∞ dB".into() }, if peak > 0.0 { REC() } else { TEXT() }))
        .child(cell("render-progress-overs", "Over 0 dB", if over { format!("{} samples", w.overs) } else { "None".into() }, if over { REC() } else { TEXT() }))
}

fn footer(s: &State, w: &Watch, running: bool) -> El {
    let close = kit::field::check("render-progress-auto-close", "Close when finished", s.settings.close_render_window).on_press(|s: &mut State| {
        s.settings.close_render_window = !s.settings.close_render_window;
        s.save_settings();
    });
    let buttons: Vec<El> = if running && w.stopping() {
        vec![kit::text_button("render-progress-hide", "Hide", None).on_press(State::close_render_window)]
    } else if running {
        vec![
            kit::text_button("render-progress-hide", "Hide", None).help("Keep rendering out of sight; File > Show render progress brings it back").on_press(State::close_render_window),
            kit::text_button("render-progress-stop", "Stop", None).on_press(State::stop_render),
            kit::text_button("render-progress-pause", if w.paused() { "Resume" } else { "Pause" }, Some(CYAN())).on_press(State::pause_render),
        ]
    } else {
        let folder = s.render_stats.first().and_then(|r| r.path.parent()).filter(|d| d.exists()).map(|d| d.to_path_buf());
        folder
            .map(|dir| kit::text_button("render-progress-folder", "Open folder", None).on_press(move |_: &mut State, tx: &mut Tx| {
                let _ = tx.open_path(dir.clone());
            }))
            .into_iter()
            .chain(std::iter::once(kit::text_button("render-progress-close", "Close", Some(CYAN())).on_press(State::close_render_window)))
            .collect()
    };
    row().w_full().center_y().justify_between().child(close).child(row().gap(10.0).children(buttons))
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn clock(d: Duration) -> String {
    let t = d.as_secs();
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}
