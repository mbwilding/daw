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

/// The wave across the whole file, mirrored about its middle, as far as it has got.
fn wave(w: &Watch, running: bool) -> El {
    let key = (w.file, w.filled, w.overs, running, w.bins.iter().take(w.filled).fold(0u32, |h, v| h.wrapping_mul(31).wrapping_add(v.to_bits())));
    let picture = memo("render-progress-wave", key, || canvas(wave_shape(&w.bins[..w.filled], &w.over[..w.filled], running).view_box(WAVE_W, WAVE_H)).absolute(0.0, 0.0).size(WAVE_W, WAVE_H));
    el().key("render-progress-wave").size(WAVE_W, WAVE_H).radius(10.0).fill(WELL()).border(1.0, fg(0.06)).child(picture)
}

fn wave_shape(bins: &[f32], over: &[bool], running: bool) -> Shape {
    let mid = WAVE_H / 2.0;
    let reach = mid - 6.0;
    let step = WAVE_W / BINS as f32;
    let x = |k: usize| k as f32 * step;
    let mut sh = Shape::new().rect([0.0, mid - 0.5, WAVE_W, 1.0], fg(0.08));
    for y in [mid - reach, mid + reach] {
        sh = sh.rect([0.0, y - 0.5, WAVE_W, 1.0], fg(0.05));
    }
    for (k, _) in over.iter().enumerate().filter(|(_, o)| **o) {
        sh = sh.rect([x(k), 0.0, step.max(1.0), WAVE_H], REC().alpha(0.22));
    }
    if !bins.is_empty() {
        let top = bins.iter().enumerate().map(|(k, v)| [x(k) + step * 0.5, mid - v.min(1.0) * reach]);
        let bottom = bins.iter().enumerate().rev().map(|(k, v)| [x(k) + step * 0.5, mid + v.min(1.0) * reach]);
        let outline: Vec<[f32; 2]> = std::iter::once([0.0, mid]).chain(top).chain(std::iter::once([x(bins.len()), mid])).chain(bottom).collect();
        sh = sh.fill(outline, CYAN().alpha(0.75));
        for (k, _) in over.iter().enumerate().filter(|(_, o)| **o) {
            sh = sh.rect([x(k), mid - reach, step.max(1.0), 2.0 * reach], REC());
        }
        if running {
            sh = sh.rect([x(bins.len()) - 1.0, 0.0, 2.0, WAVE_H], TEXT().alpha(0.8));
        }
    }
    sh
}

fn progress_bar(done: f32, paused: bool) -> El {
    let track = WAVE_W - 56.0;
    let fill = el().w(track).h(6.0).radius(3.0).fill(fg(0.08)).child(el().absolute(0.0, 0.0).w(track * done.clamp(0.0, 1.0)).h(6.0).radius(3.0).fill(if paused { AMBER() } else { CYAN() }));
    row().w_full().gap(12.0).center_y().child(fill).child(text(format!("{:.0}%", done * 100.0)).key("render-progress-percent").font(MONO).color(TEXT_2()).w(44.0))
}

fn readouts(w: &Watch) -> El {
    let cell = |key: &str, name: &str, value: String, colour: rune_ui::Color| col().key(key).gap(2.0).grow(1.0).child(text(name.to_string()).font(TINY).color(DIM())).child(text(value).font(MONO).color(colour));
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
    let buttons: Vec<El> = if running {
        vec![
            kit::text_button("render-progress-hide", "Hide", None).help("Keep rendering out of sight; File > Show render progress brings it back").on_press(State::close_render_window),
            kit::text_button("render-progress-stop", "Stop", None).on_press(State::stop_render),
            kit::text_button("render-progress-pause", if w.paused() { "Resume" } else { "Pause" }, Some(CYAN())).on_press(State::pause_render),
        ]
    } else {
        let folder = s.render_stats.first().and_then(|r| r.path.parent()).filter(|d| d.exists()).map(|d| d.to_path_buf());
        folder
            .map(|dir| kit::text_button("render-progress-folder", "Open folder", None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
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
