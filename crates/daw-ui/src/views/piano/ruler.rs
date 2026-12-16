//! The roll uses the same compensated clock as the arranger, but its own viewport.
//! Keep the playhead in source beats without folding it into the first loop.
use super::*;
use crate::{
    mouse::{self, Act},
    views::arrange,
};
use daw_core::layout::Panel;
use rune_ui::Spring;

const HEIGHT: f32 = 34.;

pub(crate) fn sync_transport(s: &mut State, secs: f64, playing: bool) -> bool {
    if s.piano.mode != MidiMode::PianoRoll || s.item.is_none() || !s.panel_shown(Panel::Midi) {
        return false;
    }
    let Some((_, item)) = target(s) else { return false };
    let clock = item.note_clock(&s.project.tempo);
    let start = clock.qn(item.position);
    let at = clock.qn(secs) - start;
    let length = (clock.qn(item.end()) - start).max(1e-6);
    let shown = length / s.piano.zoom.max(1.);
    let mut left = s.piano.scroll.clamp(0., length - shown);
    let before = left;
    if playing
        && shown < length
        && (0.0..=length).contains(&at)
        && s.piano.ruler_drag.is_none()
        && s.scrub.is_none()
        && s.piano.scroll_grab.is_none()
        && s.piano.drag.is_none()
        && s.piano.cc_drag.is_none()
        && s.piano.expr_drag.is_none()
        && s.piano.marquee.is_none()
        && s.piano.loop_drag.is_none()
        && s.piano.paint.is_none()
    {
        if s.settings.center_playhead {
            left = at - shown * 0.5;
        } else if at < left || at > left + shown * 0.98 {
            left = at - shown * 0.02;
        }
        left = left.clamp(0., length - shown);
    }
    let w = s.lives.piano_size.get()[0];
    place(s, (at - left) as f32 * (w / shown as f32), w);
    if before == left {
        return false;
    }
    s.piano.scroll = left;
    true
}

fn place(s: &State, x: f32, w: f32) {
    s.lives.midi_playhead.set([if (0.0..=w).contains(&x) { x } else { -100. }, 0.]);
}

pub(super) fn line(s: &State, item: &Item, f: &Frame) -> El {
    let cursor = f.x(item.note_qn(&s.project.tempo, s.cursor));
    el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .children((s.playing || s.cursor_apart).then(|| {
            el().pin(Some(cursor), Some(0.), None, Some(0.))
                .w(1.)
                .fill(fg(0.30))
                .motion(Spring::NONE)
        }))
        .child(
            el().pin(Some(-1.), Some(0.), None, Some(0.))
                .w(2.)
                .live_offset(&s.lives.midi_playhead)
                .fill(CYAN())
                .motion(Spring::NONE),
        )
}

fn handle(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    let act = mouse::act_for(&s.settings, "cursor-handle", tx.mods());
    match d.phase {
        Phase::Down if act != Act::None => {
            s.scrub = Some(s.lives.midi_playhead.get()[0]);
            let at = s.display_position();
            arrange::heard_drag(s, act, Phase::Down, at);
        }
        Phase::Move => {
            let (Some(start), Some((_, item))) = (s.scrub, target(s)) else {
                return;
            };
            let size = s.lives.piano_size.get();
            let f = frame(s, item, size);
            let beat = f.beat_at((start + d.dx).clamp(0., size[0]));
            let beat = if s.jog.is_some_and(|j| j.scrub.is_some()) {
                beat
            } else {
                snap(s, &f, beat)
            };
            let secs = item.note_clock(&s.project.tempo).secs(beat).clamp(item.position, item.end());
            arrange::heard_drag(s, act, Phase::Move, secs);
        }
        Phase::Up if s.scrub.take().is_some() => arrange::heard_drag(s, act, Phase::Up, s.cursor),
        _ => {}
    }
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    if d.cancelled() {
        s.piano.ruler_drag = None;
        return;
    }
    let Some((_, item)) = target(s) else { return };
    let f = frame(s, item, [d.w, d.h]);
    let click = d.phase == Phase::Up && d.dx.abs() <= 3.;
    let act = mouse::act_for(&s.settings, if click { "ruler-click" } else { "ruler" }, tx.mods());
    let time = |x: f32| {
        let beat = f.beat_at(x.clamp(0., d.w));
        let beat = if act.free() { beat } else { snap(s, &f, beat) };
        item.note_clock(&s.project.tempo).secs(beat).clamp(item.position, item.end())
    };
    let (a, b) = (time(d.start_x), time(d.x));
    if d.phase == Phase::Up {
        s.piano.ruler_drag = None;
        if click {
            arrange::ruler_click_at(s, b, act);
        } else if act != Act::None && (b - a).abs() > 1e-6 {
            s.set_loop(Some((a, b)));
            s.click_seek(a.min(b), daw_core::settings::Clicked::Ruler);
        }
    } else if act != Act::None {
        s.piano.ruler_drag = Some((a, b));
    }
}

pub(super) fn view(s: &State, item: &Item, f: &Frame, w: f32) -> El {
    let tempo = &s.project.tempo;
    let clock = item.note_clock(tempo);
    let x = |secs| f.x(clock.qn(secs));
    place(s, x(s.display_position()), w);
    let first = tempo.to_bars(clock.secs(f.origin)).floor();
    let last = tempo.to_bars(clock.secs(f.origin + f.beats)).ceil();
    let (unit, rate, sample_rate) = s.clock_shown();
    let span = tempo.to_bars(clock.secs(f.origin + f.beats)) - tempo.to_bars(clock.secs(f.origin));
    let (step, secondary) = arrange::ruler_spacing(w / span.max(1e-9) as f32, unit);
    let stride = (step as f64).max((span / w as f64 * 10.).floor());
    let mut bar = (first / stride).floor() * stride;
    let mut next_time = -1.;
    let mut ruler = el().key("midi-ruler").grow(1.).min_w(0.).h_full().fill(fg(0.035)).clip_rounded(0.);
    let mut ticks = Shape::new();
    let mut next_label = -1.;
    while bar <= last {
        let at = x(tempo.bar_start(bar));
        if at >= next_time && at < w && (bar as usize).is_multiple_of(secondary) {
            ruler = ruler.child(
                text(unit.format(tempo.bar_start(bar), rate, sample_rate))
                    .key(format!("midi-time-{}", bar as i64))
                    .font(MONO)
                    .color(DIM())
                    .absolute(at + 4., 15.)
                    .motion(Spring::NONE),
            );
            next_time = at + 76.;
        }
        if at >= next_label && at < w {
            ruler = ruler.child(
                text(format!("{}", bar as i64 + 1))
                    .key(format!("midi-bar-{}", bar as i64))
                    .font(MONO)
                    .color(TEXT_2())
                    .absolute(at + 4., 2.)
                    .motion(Spring::NONE),
            );
            ticks = ticks.rect([at, 1., 1., HEIGHT - 1.], fg(0.25));
            next_label = at + 27.;
        }
        let (num, den) = tempo.signature(bar);
        if stride == 1. && num <= 64 && x(tempo.bar_start(bar + 1.)) - at > 8. * num as f32 {
            for i in 1..num {
                let qn = tempo.qn_at_bar(bar) + i as f64 * 4. / den as f64;
                if qn >= tempo.qn_at_bar(bar + 1.) {
                    break;
                }
                ticks = ticks.rect([x(tempo.secs_at(qn)), HEIGHT - 6., 1., 6.], fg(0.22));
            }
        }
        bar += stride;
    }
    let (a, b) = s.piano.ruler_drag.unwrap_or(s.project.loop_range);
    let (a, b) = (x(a.min(b)).clamp(0., w), x(a.max(b)).clamp(0., w));
    if b > a {
        ticks = ticks.rect([a, HEIGHT - 4., b - a, 4.], AMBER());
    }
    let triangle = Shape::new().fill(vec![[0., 0.], [14., 0.], [7., 12.]], CYAN()).view_box(14., 12.);
    let head = el()
        .key("midi-cursor-handle")
        .absolute(-10., HEIGHT - 19.)
        .size(20., 19.)
        .motion(Spring::NONE)
        .live_offset(&s.lives.midi_playhead)
        .role("slider")
        .label("MIDI playhead")
        .cursor(Cursor::Grab)
        .child(canvas(triangle).absolute(3., 7.).size(14., 12.))
        .on_drag(handle);
    row()
        .h(HEIGHT)
        .child(el().w(KEYS_W))
        .child(
            ruler
                .child(canvas(ticks.view_box(w, HEIGHT)).absolute(0., 0.).size(w, HEIGHT))
                .child(head)
                .on_drag(drag)
                .on_secondary_press(|s: &mut State, at, tx: &mut Tx| {
                    let menu = PopupMenu::new()
                        .item(PopupItem::new("loop", "Repeat").checked(s.project.looping))
                        .item(PopupItem::new("clear", "Remove loop points").enabled(s.project.has_loop()))
                        .submenu("Secondary time unit", crate::views::menus::clock_menu(s));
                    tx.popup_menu(menu, at, |s: &mut State, picked, tx| match picked {
                        Some("clear") => s.set_loop(None),
                        Some(id) => crate::views::menus::pick(s, id, tx),
                        None => {}
                    });
                })
                .on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| {
                    let at = (e.x / s.lives.piano_size.get()[0].max(1.)) as f64;
                    wheel(s, e, Some(at), tx)
                }),
        )
        .child(el().w(BAR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{click_with, drag_with, rect, window};

    #[test]
    fn ruler_seeks_and_drags_the_playhead_without_moving_notes() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.snap = false;
        let item = target(&s).unwrap().1.clone();
        let mut rt = window(s);
        rt.frame(0.1);
        let [x, y, w, _] = rect(&rt, "midi-ruler");
        assert!(rect(&rt, "midi-time-0")[2] > 0.);
        let mut t = 1.;
        click_with(&mut rt, (x + w * 0.25, y + 8.), Default::default(), &mut t);
        assert!((rt.state.cursor - item.length * 0.25).abs() < 0.01);
        drag_with(&mut rt, (x + w * 0.25, y + 29.), (w * 0.25, 0.), Default::default(), &mut t);
        assert!((rt.state.cursor - item.length * 0.5).abs() < 0.01);
        assert_eq!(target(&rt.state).unwrap().1.notes(), item.notes());
        assert!(rt.state.jog.is_none() && rt.state.scrub.is_none());
    }

    #[test]
    fn clock_tracks_the_visible_pass_and_scrolls_only_when_needed() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.zoom = 4.;
        s.settings.center_playhead = false;
        s.lives.piano_size.set([800., 200.]);
        let item = target(&s).unwrap().1.clone();
        assert!(!sync_transport(&mut s, item.length * 0.125, true));
        assert!((s.lives.midi_playhead.get()[0] - 400.).abs() < 0.1);
        assert!(sync_transport(&mut s, item.length * 0.5, true));
        assert!((s.lives.midi_playhead.get()[0] - 16.).abs() < 0.1);
        s.settings.center_playhead = true;
        assert!(sync_transport(&mut s, item.length * 0.5, true));
        assert!((s.lives.midi_playhead.get()[0] - 400.).abs() < 0.1);
        assert!(!sync_transport(&mut s, item.end() + 1., true));
        assert!(s.lives.midi_playhead.get()[0] < 0.);
    }
}
