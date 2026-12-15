//! The remote's one screen: the transport above one track's strip, drawn as the app draws them.

use crate::icon::{self, Icon};
use crate::protocol::{self, MIN_DB};
use crate::theme::*;
use crate::State;
use rune::{Color, Cursor, Cx, Drag, El, Phase, col, el, row, text};

/// (dB, distance from the top as a fraction of the travel), as the app's fader scale.
const MARKS: [(f32, f32); 7] = [(6.0, 0.0), (0.0, 0.15), (-6.0, 0.30), (-12.0, 0.45), (-24.0, 0.65), (-40.0, 0.82), (-60.0, 1.0)];
const MARK_LABELS: [&str; 7] = ["+6", "0", "-6", "-12", "-24", "-40", "−∞"];
const MAX_DB: f32 = 12.0;

pub fn db_to_top(db: f32) -> f32 {
    if !db.is_finite() || db <= MARKS[6].0 {
        return 1.0;
    }
    if db >= MARKS[0].0 {
        return 0.0;
    }
    for w in MARKS.windows(2) {
        let ((d0, t0), (d1, t1)) = (w[0], w[1]);
        if db <= d0 && db >= d1 {
            return t0 + (t1 - t0) * (d0 - db) / (d0 - d1);
        }
    }
    1.0
}

pub fn top_to_db(top: f32) -> f32 {
    if top >= 0.999 {
        return MIN_DB;
    }
    let top = top.max(0.0);
    for w in MARKS.windows(2) {
        let ((d0, t0), (d1, t1)) = (w[0], w[1]);
        if top >= t0 && top <= t1 {
            return (d0 + (d1 - d0) * (top - t0) / (t1 - t0)).min(MAX_DB);
        }
    }
    MIN_DB
}

fn db_text(db: f32) -> String {
    if !db.is_finite() || db <= -100.0 { "−∞".into() } else if db.abs() < 0.05 { "0.0".into() } else { format!("{db:+.1}").replace('-', "−") }
}

fn clock(secs: f64) -> String {
    let secs = secs.max(0.0);
    let m = (secs / 60.0).floor();
    format!("{:02}:{:06.3}", m as u64, secs - m * 60.0)
}

fn button(key: &str, icon: Icon, w: f32, accent: Option<Color>, label: &'static str) -> El {
    let b = row().key(key).size(w, 44.0).center().radius(9.0).role("button").label_static(label);
    let b = match accent {
        Some(c) => b.fill(c.alpha(0.16)).border(1.0, c.alpha(0.65)).box_shadow(glow(c, 22.0, 0.35)).hover_fill(c.alpha(0.22)),
        None => b.fill(fg(0.04)).border(1.0, fg(0.08)).hover_fill(fg(0.09)),
    };
    b.child(icon.el(16.0, accent.map_or(TEXT_2, |c| c.mix(TEXT, 0.4))))
}

fn chip(key: &str, label: &str, on: bool, color: Color) -> El {
    row()
        .key(key)
        .h(32.0)
        .grow(1.0)
        .center()
        .radius(6.0)
        .role("switch")
        .label(label)
        .fill(if on { color } else { fg(0.03) })
        .border(1.0, if on { color } else { fg(0.1) })
        .hover_fill(if on { color.mix(TEXT, 0.15) } else { fg(0.08) })
        .box_shadow(glow(color, if on { 10.0 } else { 0.0 }, if on { 0.45 } else { 0.0 }))
        .child(text(label).font(MONO).color(if on { INK } else { DIM }))
}

fn transport(s: &State) -> El {
    let t = &s.session.transport;
    let buttons = row()
        .gap(6.0)
        .child(button("to-start", icon::TO_START, 44.0, None, "Go to start").on_press(|s: &mut State| s.send(protocol::TO_START.into())))
        .child(button("stop", icon::STOP, 44.0, None, "Stop").on_press(|s: &mut State| s.send(protocol::STOP.into())))
        .child(if t.playing {
            button("play", icon::PAUSE, 58.0, Some(CYAN), "Pause").on_press(|s: &mut State| s.send(protocol::PAUSE.into()))
        } else {
            button("play", icon::PLAY, 58.0, None, "Play").on_press(|s: &mut State| s.send(protocol::PLAY.into()))
        })
        .child(button("record", icon::RECORD, 44.0, t.recording.then_some(REC), "Record").on_press(|s: &mut State| s.send(protocol::RECORD.into())))
        .child(button("loop", icon::LOOP, 44.0, t.looping.then_some(AMBER), "Loop").on_press(|s: &mut State| s.send(protocol::LOOP.into())));
    let beats = if t.beats.is_empty() { "1.1.000" } else { t.beats.as_str() };
    let status = row().gap(6.0).center_y().child(el().size(7.0, 7.0).radius(3.5).fill(if s.online { TEAL } else { REC })).child(text(if s.online { "LIVE" } else { "OFFLINE" }).font(TINY).color(FAINT));
    let time = row()
        .w_full()
        .justify_between()
        .center_y()
        .py(7.0)
        .px(16.0)
        .radius(11.0)
        .fill(WELL)
        .border(1.0, fg(0.07))
        .child(col().gap(4.0).child(text(beats.to_string()).key("bbt").font(MONO_BIG).color(CYAN_TEXT)).child(text(clock(t.secs)).key("clock").font(MONO).color(FAINT)))
        .child(status);
    card(col().gap(12.0).items_center().child(buttons).child(time), false)
}

fn card(e: El, master: bool) -> El {
    e.w_full().padding(12.0).radius(14.0).fill(if master { STRIP_MASTER.alpha(0.82) } else { STRIP.alpha(0.74) }).border(1.0, fg(0.07)).shadow(10.0, 30.0, SHADOW)
}

fn fader(n: usize, db: f32, h: f32, color: Color) -> El {
    let top = db_to_top(db);
    let y = top * h;
    el().key("fader")
        .grow(1.0)
        .h(h)
        .role("slider")
        .label(format!("Volume {}", db_text(db)))
        .cursor(Cursor::ResizeNs)
        .touch_drags_at_once()
        .child(el().absolute(0.0, 0.0).w_full().h(h).center().child(el().w(4.0).h_full().radius(2.0).fill(fg(0.08))))
        .child(el().absolute(0.0, y).w_full().h(h - y).center().child(el().w(4.0).h_full().radius(2.0).fill(color.alpha(0.55))))
        .child(
            el().absolute(0.0, y - 11.0).w_full().h(22.0).center().child(
                row().size(44.0, 22.0).radius(5.0).gradient(THUMB_TOP, KNOB).border(1.0, fg(0.25)).shadow(4.0, 10.0, SHADOW).center().child(el().w(28.0).h(2.0).fill(color).box_shadow(glow(color, 6.0, 1.0))),
            ),
        )
        .on_double_press(move |s: &mut State| s.send(protocol::volume(n, 0.0)))
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            let to = top_to_db((d.data + d.dy / d.h.max(1.0)).clamp(0.0, 1.0));
            match d.phase {
                Phase::Down => {
                    d.data = top;
                    s.held = Some(db);
                }
                Phase::Move => {
                    let db = to;
                    s.held = Some(db);
                    s.send(protocol::volume(n, db));
                }
                Phase::Up => {
                    let db = if d.cancelled() { db } else { to };
                    s.held = None;
                    s.send(protocol::volume(n, db));
                }
            }
        })
}

fn meter(peak: f32, h: f32, color: Color) -> El {
    let bar = || {
        el().w(7.0).h(h).radius(4.0 / 1.5).clip_rounded(4.0 / 1.5).fill(fg(0.05)).child(
            el().absolute(0.0, h * db_to_top(peak))
                .size(7.0, h)
                .linear_gradient(0.0, [(0.0, color), (0.7, color.mix(TEXT, 0.35)), (0.88, AMBER), (1.0, REC)]),
        )
    };
    row().gap(3.0).child(bar()).child(bar())
}

fn scale(h: f32) -> El {
    MARKS.iter().zip(MARK_LABELS).fold(el().w(22.0).h(h), |c, ((_, at), txt)| c.child(text(txt).font(SCALE).color(GHOST).absolute(0.0, at * h - 5.0)))
}

fn strip(s: &State, h: f32) -> El {
    let n = s.shown();
    let count = s.session.tracks.len();
    let Some(t) = s.session.tracks.get(n) else {
        return card(col().center().h(h).child(text(if s.online { "No tracks" } else { "Waiting for daw" }).font(NAME).color(FAINT)), false);
    };
    let master = n == 0;
    let color = packed_color(t.color).unwrap_or(if master { CYAN } else { GHOST });
    let db = s.held.unwrap_or(t.db);
    let step = |key: &str, icon: Icon, to: Option<usize>, label: &'static str| {
        let b = row().key(key).size(36.0, 36.0).center().radius(8.0).role("button").label_static(label).fill(fg(0.04)).border(1.0, fg(0.08)).hover_fill(fg(0.09)).child(icon.el(16.0, TEXT_2));
        match to {
            Some(to) => b.on_press(move |s: &mut State| s.shown = to),
            None => b.opacity(0.38).disabled(true),
        }
    };
    let head = row()
        .gap(8.0)
        .center_y()
        .child(step("prev", icon::LEFT, n.checked_sub(1), "Previous track"))
        .child(col().gap(2.0).grow(1.0).min_w(0.0).items_center().child(text(if master { "MASTER".to_string() } else { t.name.clone() }).key("name").font(NAME).color(TEXT).truncate().min_w(0.0)).child(text(if master { "Master".to_string() } else { format!("Track {n}") }).font(TINY).color(FAINT)))
        .child(step("next", icon::RIGHT, (n + 1 < count).then_some(n + 1), "Next track"));
    let well = el()
        .w_full()
        .h(h + 16.0)
        .radius(10.0)
        .fill(WELL)
        .border(1.0, fg(0.05))
        .child(row().pin(Some(8.0), Some(8.0), Some(8.0), Some(8.0)).gap(6.0).child(scale(h)).child(fader(n, db, h, color)).child(meter(t.peak, h, if master { TEAL } else { color })));
    let readout = row().justify_between().child(text(db_text(db)).key("db").font(READOUT).color(TEXT)).child(text(db_text(t.peak)).font(MONO).color(FAINT));
    let mute = chip("mute", "M", t.mute, MUTE).on_press(move |s: &mut State| s.send(protocol::toggle(n, "MUTE")));
    let buttons = if master { row().child(mute) } else { row().gap(6.0).child(mute).child(chip("solo", "S", t.solo, TEAL).on_press(move |s: &mut State| s.send(protocol::toggle(n, "SOLO")))) };
    card(col().gap(12.0).child(el().w_full().h(4.0).radius(2.0).fill(color).box_shadow(glow(color, 14.0, 0.9))).child(head).child(well).child(readout).child(buttons.w_full()), master)
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let [top, right, bottom, left] = cx.safe_area();
    let (_, window_h) = cx.window_size();
    let travel = (window_h - top - bottom - 400.0).clamp(120.0, 520.0);
    col()
        .key("root")
        .w_full()
        .h_full()
        .fill(BG)
        .pt(16.0 + top)
        .pr(16.0 + right)
        .pb(16.0 + bottom)
        .pl(16.0 + left)
        .gap(14.0)
        .items_center()
        .child(col().w_full().max_w(420.0).gap(14.0).child(transport(s)).child(strip(s, travel)))
}
