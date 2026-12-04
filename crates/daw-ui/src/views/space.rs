//! Graphical editors for the delay and reverb: the echoes or the decay laid out in time, with
//! handles to drag.

use super::fxkit::{bar, circle, display_h, editor, grab, knob_row, ring, under};
use crate::app::State;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::Builtin;
use rune_ui::{Cursor, Drag, El, Shape, Tx, canvas, el, text};

const PAD: f32 = 14.0;
const TOP: f32 = 24.0;
const BOTTOM: f32 = 18.0;
/// Beats the delay display spans.
const SPAN: f32 = 8.0;
const DELAY_FLOOR: f32 = -48.0;
/// Seconds the reverb display spans, along a square root scale so the start has room.
const SECS: f32 = 8.0;
const REVERB_FLOOR: f32 = -60.0;
const HIT: f32 = 14.0;

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-6).log10()
}

fn level_y(v: f32, floor: f32, h: f32) -> f32 {
    TOP + (v / floor).clamp(0.0, 1.0) * (h - TOP - BOTTOM)
}

fn y_level(y: f32, floor: f32, h: f32) -> f32 {
    ((y - TOP) / (h - TOP - BOTTOM)).clamp(0.0, 1.0) * floor
}

fn inner(w: f32) -> f32 {
    (w - 2.0 * PAD).max(1.0)
}

fn beat_x(beat: f32, w: f32) -> f32 {
    PAD + beat / SPAN * inner(w)
}

fn x_beat(x: f32, w: f32) -> f32 {
    (x - PAD) / inner(w) * SPAN
}

fn secs_x(t: f32, w: f32) -> f32 {
    PAD + (t / SECS).clamp(0.0, 1.0).sqrt() * inner(w)
}

fn x_secs(x: f32, w: f32) -> f32 {
    ((x - PAD) / inner(w)).clamp(0.0, 1.0).powi(2) * SECS
}

fn nearest(points: &[[f32; 2]], at: [f32; 2]) -> Option<u8> {
    points.iter().enumerate().map(|(i, p)| (i, (p[0] - at[0]).hypot(p[1] - at[1]))).filter(|(_, d)| *d <= HIT * 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i as u8)
}

fn delay_handles(b: &Builtin, [w, h]: [f32; 2]) -> Vec<[f32; 2]> {
    let Builtin::Delay(d) = b else { return Vec::new() };
    vec![[beat_x(d.beats, w), level_y(db(d.mix), DELAY_FLOOR, h)], [beat_x(2.0 * d.beats, w), level_y(db(d.mix * d.feedback), DELAY_FLOOR, h)]]
}

fn delay_hit(b: &Builtin, at: [f32; 2], size: [f32; 2]) -> Option<u8> {
    nearest(&delay_handles(b, size), at)
}

/// The first echo sets the time (snapped to 32nd notes, free with Shift) and the mix; the
/// second, how much each echo feeds the next.
fn delay_apply(b: &mut Builtin, handle: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, h]: [f32; 2], fine: bool) {
    let Some(&[x, y]) = delay_handles(b, [w, h]).get(handle as usize) else { return };
    let Builtin::Delay(d) = b else { return };
    let level = 10f32.powf(y_level(y + dy, DELAY_FLOOR, h) / 20.0);
    if handle == 0 {
        let beat = x_beat(x + dx, w);
        let beat = if fine { beat } else { (beat / 0.125).round() * 0.125 };
        d.beats = beat.clamp(0.0625, 4.0);
        d.mix = level.clamp(0.0, 1.0);
    } else if d.mix > 0.0 {
        d.feedback = (level / d.mix).clamp(0.0, 0.95);
    }
}

fn delay_shape(b: &Builtin, [w, h]: [f32; 2]) -> Shape {
    let Builtin::Delay(d) = b else { return Shape::new() };
    let base = h - BOTTOM;
    let mut sh = Shape::new();
    for k in 0..=(SPAN * 4.0) as usize {
        let beat = k as f32 / 4.0;
        sh = sh.rect([beat_x(beat, w), TOP - 6.0, 1.0, base - TOP + 6.0], fg(if k % 4 == 0 { 0.07 } else { 0.025 }));
    }
    for v in [-12.0, -24.0, -36.0] {
        sh = sh.rect([PAD, level_y(v, DELAY_FLOOR, h), inner(w), 1.0], fg(0.03));
    }
    sh = sh.rect([PAD, base, inner(w), 1.0], fg(0.1));
    let bar = |sh: Shape, beat: f32, v: f32, c: rune_ui::Color| {
        let top = level_y(db(v), DELAY_FLOOR, h);
        sh.rounded_rect([beat_x(beat, w) - 3.0, top, 6.0, (base - top).max(1.0)], 3.0, c)
    };
    sh = bar(sh, 0.0, 1.0 - d.mix, fg(0.35));
    let mut n = 1;
    while n as f32 * d.beats <= SPAN && n < 512 {
        let v = d.mix * d.feedback.powi(n - 1);
        if db(v) < DELAY_FLOOR {
            break;
        }
        let right = d.ping_pong > 0.5 && n % 2 == 0;
        let fade = 1.0 - (n as f32 * 0.04).min(0.5);
        sh = bar(sh, n as f32 * d.beats, v, if right { VIOLET() } else { CYAN() }.alpha(fade));
        n += 1;
    }
    for (i, p) in delay_handles(b, [w, h]).into_iter().enumerate() {
        sh = circle(sh, p, 6.0, if i == 0 { CYAN() } else { TEXT() });
        sh = ring(sh, p, 9.0, 1.5, TEXT().alpha(0.6));
    }
    sh
}

/// The delay: each echo as a bar, the dry sound at the start, over two bars of 4/4.
pub fn delay(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    s.lives.fx_graph.set([0.0, -60.0, 0.0]);
    let Builtin::Delay(d) = b else { return el() };
    let w = s.lives.fx_size.get()[0].max(200.0);
    let h = display_h(s);
    let mut labels: Vec<El> = (1..=SPAN as usize).map(|k| text(format!("{k}")).font(SCALE).color(GHOST()).absolute(beat_x(k as f32, w) + 3.0, h - 14.0)).collect();
    let time = b.params()[0].format(d.beats);
    let sides = if d.ping_pong > 0.5 { " · left and right in turn" } else { "" };
    labels.push(text(format!("Echo every {time} · feedback {:.0}%{sides}", d.feedback * 100.0)).font(SCALE).color(TEXT_2()).absolute(PAD, 6.0));
    let shown = display(h)
        .child(canvas(delay_shape(b, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .children(labels)
        .help("Drag the first echo for time and mix, Shift to leave the grid; the second for feedback")
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Delay", delay_hit, delay_apply));
    editor(s, owner, slot, shown, bar([], []), knob_row(s, b, owner, slot))
}

fn display(h: f32) -> El {
    el().key("fx-display").w_full().h(h).radius(10.0).clip_rounded(10.0).fill(WELL().alpha(0.9)).border(1.0, fg(0.06)).min_w(0.0)
}

/// Where the reverb's tail starts, and its lows' and highs' decay times.
fn tail(b: &Builtin) -> Option<(f32, f32, f32, f32)> {
    let Builtin::Reverb(r) = b else { return None };
    let (low, high) = daw_dsp::reverb_decay(r.size, r.damping);
    Some((r.predelay_ms / 1000.0, db(r.mix), low, high))
}

fn reverb_handles(b: &Builtin, [w, h]: [f32; 2]) -> Vec<[f32; 2]> {
    let Some((pre, wet, low, high)) = tail(b) else { return Vec::new() };
    vec![[secs_x(pre, w), level_y(wet, REVERB_FLOOR, h)], [secs_x(pre + low / 2.0, w), level_y(wet - 30.0, REVERB_FLOOR, h)], [secs_x(pre + high / 2.0, w), level_y(wet - 30.0, REVERB_FLOOR, h)]]
}

fn reverb_hit(b: &Builtin, at: [f32; 2], size: [f32; 2]) -> Option<u8> {
    nearest(&reverb_handles(b, size), at)
}

/// The tail's start sets the predelay and mix, the lows' line the size, the highs' line the
/// damping.
fn reverb_apply(b: &mut Builtin, handle: u8, _: [f32; 2], [dx, dy]: [f32; 2], [w, h]: [f32; 2], _: bool) {
    let Some(&[x, y]) = reverb_handles(b, [w, h]).get(handle as usize) else { return };
    let Some((pre, _, low, _)) = tail(b) else { return };
    let Builtin::Reverb(r) = b else { return };
    let t = x_secs(x + dx, w);
    match handle {
        0 => {
            r.predelay_ms = (t * 1000.0).clamp(0.0, 200.0);
            r.mix = 10f32.powf(y_level(y + dy, REVERB_FLOOR, h) / 20.0).clamp(0.0, 1.0);
        }
        1 => r.size = daw_dsp::reverb_size(2.0 * (t - pre).max(0.01)),
        _ => r.damping = daw_dsp::reverb_damping(r.size, (2.0 * (t - pre)).clamp(0.01, low)),
    }
}

fn reverb_shape(b: &Builtin, [w, h]: [f32; 2]) -> Shape {
    let Some((pre, wet, low, high)) = tail(b) else { return Shape::new() };
    let Builtin::Reverb(r) = b else { return Shape::new() };
    let base = h - BOTTOM;
    let mut sh = Shape::new();
    for t in [0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0] {
        sh = sh.rect([secs_x(t, w), TOP - 6.0, 1.0, base - TOP + 6.0], fg(if t >= 1.0 { 0.07 } else { 0.035 }));
    }
    for v in [-20.0, -40.0] {
        sh = sh.rect([PAD, level_y(v, REVERB_FLOOR, h), inner(w), 1.0], fg(0.03));
    }
    sh = sh.rect([PAD, base, inner(w), 1.0], fg(0.1));
    let dry = level_y(db(1.0 - r.mix), REVERB_FLOOR, h);
    sh = sh.rounded_rect([secs_x(0.0, w) - 3.0, dry, 6.0, (base - dry).max(1.0)], 3.0, fg(0.35));
    let decay = |rt: f32| -> Vec<[f32; 2]> {
        let n = 120;
        let end = (pre + rt * (wet - REVERB_FLOOR) / 60.0).min(SECS);
        (0..=n).map(|i| pre + (end - pre) * i as f32 / n as f32).map(|t| [secs_x(t, w), level_y(wet - 60.0 * (t - pre) / rt.max(1e-3), REVERB_FLOOR, h)]).collect()
    };
    for (rt, c) in [(low, VIOLET()), (high, CYAN())] {
        let line = decay(rt);
        sh = under(sh, &line, base, c.alpha(0.13)).stroke(line, 2.0, c);
    }
    for (k, (ms, down)) in [(7.0, 3.0), (13.0, 5.0), (19.0, 4.0), (27.0, 7.0), (34.0, 8.0), (45.0, 10.0)].into_iter().enumerate() {
        let x = secs_x(pre + ms / 1000.0, w);
        let top = level_y(wet - down, REVERB_FLOOR, h);
        sh = sh.rect([x, top, 1.5, (base - top).max(1.0)], fg(0.3 + 0.05 * k as f32));
    }
    for (i, p) in reverb_handles(b, [w, h]).into_iter().enumerate() {
        sh = circle(sh, p, 6.0, [TEXT(), VIOLET(), CYAN()][i]);
        sh = ring(sh, p, 9.0, 1.5, TEXT().alpha(0.6));
    }
    sh
}

fn secs_label(t: f32) -> String {
    if t < 1.0 { format!("{:.0} ms", t * 1000.0) } else { format!("{t:.0} s") }
}

/// The reverb: its decay in dB over time, lows and highs, after the predelay.
pub fn reverb(s: &State, owner: Option<TrackId>, slot: usize, b: &Builtin) -> El {
    s.lives.fx_graph.set([0.0, -60.0, 0.0]);
    let Some((_, _, low, high)) = tail(b) else { return el() };
    let w = s.lives.fx_size.get()[0].max(200.0);
    let h = display_h(s);
    let mut labels: Vec<El> = [0.01, 0.1, 0.5, 1.0, 2.0, 4.0].iter().map(|&t| text(secs_label(t)).font(SCALE).color(GHOST()).absolute(secs_x(t, w) + 3.0, h - 14.0)).collect();
    labels.push(text(format!("Decay {low:.1} s · highs {high:.1} s")).font(SCALE).color(TEXT_2()).absolute(PAD, 6.0));
    let shown = display(h)
        .child(canvas(reverb_shape(b, [w, h]).view_box(w, h)).absolute(0.0, 0.0).size(w, h))
        .children(labels)
        .help("Drag the start for predelay and mix, the violet line for size, the cyan line for damping")
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Reverb", reverb_hit, reverb_apply));
    editor(s, owner, slot, shown, bar([], []), knob_row(s, b, owner, slot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::fxkit::H;

    #[test]
    fn the_first_echo_snaps_to_the_grid_and_the_second_sets_feedback() {
        let w = 800.0;
        let mut b = Builtin::new("Delay").unwrap();
        let [x, _] = delay_handles(&b, [w, H])[0];
        assert_eq!(delay_hit(&b, [x, 100.0], [w, H]), None, "too far below");
        let at = delay_handles(&b, [w, H]);
        assert_eq!(delay_hit(&b, at[1], [w, H]), Some(1));
        delay_apply(&mut b, 0, at[0], [beat_x(1.01, w) - x, 0.0], [w, H], false);
        let Builtin::Delay(d) = b else { panic!() };
        assert_eq!(d.beats, 1.0);
        let before = d.mix;
        delay_apply(&mut b, 1, at[1], [0.0, -10.0], [w, H], false);
        let Builtin::Delay(d) = b else { panic!() };
        assert!(d.feedback > 0.35 && d.mix == before);
    }

    #[test]
    fn dragging_the_reverb_lines_round_trips_through_size_and_damping() {
        let (low, high) = daw_dsp::reverb_decay(0.7, 0.5);
        assert!(high < low);
        assert!((daw_dsp::reverb_size(low) - 0.7).abs() < 1e-3);
        assert!((daw_dsp::reverb_damping(0.7, high) - 0.5).abs() < 1e-3);
        let w = 800.0;
        let mut b = Builtin::new("Reverb").unwrap();
        let h = reverb_handles(&b, [w, H]);
        reverb_apply(&mut b, 1, h[1], [40.0, 0.0], [w, H], false);
        let Builtin::Reverb(r) = b else { panic!() };
        assert!(r.size > 0.7, "further right is a longer tail: {}", r.size);
    }
}
