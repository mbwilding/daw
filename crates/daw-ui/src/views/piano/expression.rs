//! Per-note expression tools. Edits stay local until pointer-up.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Points,
    Draw,
    Curve,
}

#[derive(Clone, Debug)]
struct Pattern {
    length: f64,
    curves: Vec<NoteExpression>,
}

#[derive(Clone, Debug)]
struct Motion {
    item: ItemRef,
    note: usize,
    original: Note,
    kind: Option<Expr>,
    index: usize,
    origin: f64,
    tension: f32,
    velocity: u8,
    tool: Tool,
    sounding: bool,
    direct: bool,
    initial: f32,
    first_row: usize,
    original_at: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Editor {
    pub(crate) open: bool,
    pub(crate) direct: bool,
    pub(crate) room: std::cell::Cell<f32>,
    tool: Tool,
    visible: [bool; 4],
    heights: [f32; 4],
    resize: f32,
    clipboard: Option<Pattern>,
    motion: Option<Motion>,
    listen: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            open: false,
            direct: false,
            room: std::cell::Cell::new(480.),
            tool: Tool::Points,
            visible: [true, true, false, false],
            heights: [64., 64., 52., 52.],
            resize: 0.,
            clipboard: None,
            motion: None,
            listen: true,
        }
    }
}

const LABELS: [&str; 4] = ["Pressure", "Timbre", "Velocity", "Release"];
const KINDS: [Option<Expr>; 4] = [Some(Expr::Pressure), Some(Expr::Timbre), None, None];

fn selected(s: &State) -> Option<(ItemRef, usize, Note)> {
    let (r, item) = target(s)?;
    let i = *s.piano.selected.first()?;
    Some((r, i, *item.notes()?.get(i)?))
}

fn copy(s: &mut State) {
    let Some((r, _, n)) = selected(s) else {
        s.notice = Some("Select a note to copy its expression".into());
        return;
    };
    let curves: Vec<_> = s
        .item(r)
        .unwrap()
        .expression()
        .iter()
        .filter(|e| n.id != 0 && e.note == n.id)
        .cloned()
        .collect();
    if curves.is_empty() {
        s.notice = Some("This note has no expression curves".into());
        return;
    }
    s.piano.expression.clipboard = Some(Pattern { length: n.length, curves });
}

fn apply(s: &mut State, cents: Option<f32>) {
    let Some((r, _, _)) = selected(s) else {
        s.notice = Some("Select a note first".into());
        return;
    };
    let Some(mut item) = s.item(r).cloned() else { return };
    let Some((notes, curves)) = item.expression_mut() else { return };
    for &i in &s.piano.selected {
        let Some(n) = notes.get(i).copied() else { continue };
        if let Some(cents) = cents {
            daw_core::expression::tune(notes, curves, i, cents);
        } else if let Some(pattern) = &s.piano.expression.clipboard {
            for source in &pattern.curves {
                let mut points = source.points.clone();
                for p in &mut points {
                    p.at *= n.length / pattern.length.max(1e-9);
                }
                daw_core::expression::set_curve(notes, curves, i, source.kind, points);
            }
        } else {
            s.notice = Some("Copy expression from a note first".into());
            return;
        }
    }
    s.set_item(if cents.is_some() { "Tune notes" } else { "Paste expression" }, r, item);
}

pub(crate) fn tune(s: &mut State, answer: &str) {
    match answer.trim().parse::<f32>() {
        Ok(c) if (-12700.0..=12700.0).contains(&c) => apply(s, Some(c)),
        _ => s.notice = Some("Enter a pitch between -12700 and +12700 cents".into()),
    }
}

pub(super) fn pitch_tools(s: &State) -> El {
    let editor = &s.piano.expression;
    let note = selected(s);
    let value = note
        .map(|(r, _, n)| {
            let cents = curve(s.item(r).unwrap(), &n, Expr::Pitch).map_or(0., |e| e.value_at(0.) * 100.);
            let cents = cents.round() as i32;
            format!("{}  {cents:+} ct", note_name(n.pitch))
        })
        .unwrap_or_else(|| "Tune note".into());
    row().center_y().gap(5.)
        .child(
            text_button("expr-tune", &value, None)
                .help("Set the starting pitch in cents for selected notes, preserving bends")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some((r, _, n)) = selected(s) {
                        let cents = curve(s.item(r).unwrap(), &n, Expr::Pitch).map_or(0., |e| e.value_at(0.) * 100.);
                        s.ask(
                            "Starting pitch in cents",
                            &format!("{:.2}", cents + 0.),
                            crate::views::midi_extras::AskFor::TuneNotes,
                            Some(tx),
                        );
                    } else {
                        s.notice = Some("Select a note to tune".into());
                    }
                }),
        )
        .child(
            text_button("expr-listen", "Listen", editor.listen.then(TEAL))
                .help("Hear pitch edits when stopped")
                .on_press(|s: &mut State| s.piano.expression.listen ^= true),
        )
}

fn tools(s: &State) -> El {
    let editor = &s.piano.expression;
    let bar = row()
        .key("expression-tools")
        .w_full()
        .h(36.)
        .scroll_x()
        .px(6.)
        .center_y()
        .gap(5.)
        .children(
            [
                (
                    Tool::Points,
                    "Points",
                    "Click to add a point, drag to move it, right-click for curve shapes or removal",
                ),
                (Tool::Draw, "Draw", "Draw a continuous gesture"),
                (Tool::Curve, "Curve", "Drag a segment up or down to bend it"),
            ]
            .into_iter()
            .map(|(tool, label, help)| {
                text_button(&format!("expr-{label}"), label, (editor.tool == tool).then(CYAN))
                    .help(help)
                    .on_press(move |s: &mut State| s.piano.expression.tool = tool)
            }),
        )
        .child(
            text_button("expr-copy", "Copy", None)
                .help("Copy pitch, pressure and timbre from the first selected note")
                .on_press(copy),
        )
        .child(
            text_button("expr-paste", "Paste", None)
                .help("Fit copied curves to the selected notes")
                .on_press(|s: &mut State| apply(s, None)),
        )
        .child(crate::kit::vrule(18.))
        .children(LABELS.into_iter().enumerate().map(|(i, label)| {
            text_button(&format!("expr-show-{i}"), label, editor.visible[i].then(VIOLET))
                .on_press(move |s: &mut State| s.piano.expression.visible[i] ^= true)
        }));
    crate::kit::scroll_bar_x(bar)
}

pub(super) fn pitch_value(s: &State, n: Note, value: f32, whole: bool) -> f32 {
    if s.project.key_snap
        && let Some(key) = s.project.key
    {
        // Compare the actual pointer pitch. Rounding before finding a scale
        // degree makes one side of every black key harder to reach.
        let pitch = (n.pitch as f32 + value).clamp(0., 127.);
        let target = (0..=127u8)
            .filter(|&p| key.contains(p))
            .min_by(|&a, &b| (a as f32 - pitch).abs().total_cmp(&(b as f32 - pitch).abs()))
            .unwrap_or(n.pitch);
        return target as f32 - n.pitch as f32;
    }
    if whole { value.round() } else { (value * 100.).round() / 100. }
}

fn pitch_message(value: f32) -> [u8; 3] {
    let bend = (8192. + value * 8192. / daw_core::expression::PITCH_RANGE)
        .round()
        .clamp(0., 16383.) as u16;
    [0xef, (bend & 127) as u8, (bend >> 7) as u8]
}

pub(crate) fn stop(s: &mut State) {
    if let Some(m) = &mut s.piano.expression.motion
        && m.sounding
    {
        if let Some(engine) = &s.engine {
            engine.send_midi(m.item.track, [0x8f, m.original.pitch, 0]);
            engine.send_midi(m.item.track, pitch_message(0.));
        }
        m.sounding = false;
    }
}

const UNIT: (f32, f32) = (0., 1.);

fn hit(s: &State, notes: &[Note], f: &Frame, x: f32) -> Option<usize> {
    let beat = f.fold(f.beat_at(x));
    s.piano
        .selected
        .iter()
        .copied()
        .find(|&i| {
            notes
                .get(i)
                .is_some_and(|n| f.filter.passes(n) && beat >= n.start && f.x(beat) <= f.x(n.start + n.length) + 5.)
        })
        .or_else(|| note_at(s, notes, f, x))
}

fn time_at(s: &State, f: &Frame, x: f32, origin: f64, free: bool) -> f64 {
    let beat = f.beat_at(x);
    let grid = snap(s, f, beat);
    let beat = if !free && (f.x(grid) - x).abs() <= 6. { grid } else { beat };
    (beat - origin).max(0.)
}

pub(super) fn drag(s: &mut State, d: &mut Drag, lane: usize, tx: &mut Tx, direct: bool) {
    // Keep the gesture with its original tool when it crosses another note.
    if direct && d.phase != Phase::Down && s.piano.expression.motion.is_none() {
        return grid_drag_in(s, d, tx, Roll::Dock);
    }
    let mods = tx.mods();
    if d.phase == Phase::Up {
        stop(s);
        let Some(m) = s.piano.expression.motion.take() else { return };
        let valid = !d.cancelled() && s.item == Some(m.item) && s.item(m.item).and_then(|it| it.notes()?.get(m.note)) == Some(&m.original);
        if let Some(kind) = m.kind {
            expr_commit(s, m.item, kind, !valid);
        } else if valid && let Some(mut item) = s.item(m.item).cloned() {
            let n = &mut item.expression_mut().unwrap().0[m.note];
            if lane == 3 {
                n.release_velocity = m.velocity;
            } else {
                n.velocity = m.velocity.max(1);
            }
            s.set_item(if lane == 3 { "Release velocity" } else { "Velocity" }, m.item, item);
        }
        return;
    }
    if d.phase == Phase::Down {
        stop(s);
        s.piano.expression.motion = None;
    }
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [d.w, d.h]);
    let clock = item.note_clock(&s.project.tempo);
    let (clip_start, clip_end) = (clock.qn(item.position), clock.qn(item.end()));
    let (x, y) = if d.phase == Phase::Down {
        (d.start_x, d.start_y)
    } else {
        (d.x, d.y)
    };
    let fine = mods.ctrl || mods.cmd;
    let mut existing = None;
    if d.phase == Phase::Down {
        let notes = item.notes().unwrap_or_default();
        let kind = if direct { Some(Expr::Pitch) } else { KINDS[lane] };
        let grabbed = kind.and_then(|kind| nearest_point(s, item, &f, kind, (!direct).then_some(UNIT), [x, y, d.h]));
        let index = if let Some((i, _, _)) = grabbed {
            Some(i)
        } else if direct {
            super::hit(&f, item, notes, x, y).map(|(i, _)| i)
        } else {
            hit(s, notes, &f, x)
        };
        let Some(i) = index else {
            if direct {
                grid_drag_in(s, d, tx, Roll::Dock);
            }
            return;
        };
        let n = notes[i];
        let origin = grabbed.map_or_else(|| n.start + f.beat_at(x) - f.fold(f.beat_at(x)), |(_, _, origin)| origin);
        let at = time_at(s, &f, x, origin, fine || direct && mods.shift).min(n.length);
        // The visible caps sit inside the note. A press there means the exact boundary.
        let at = if direct && !mods.alt {
            let px = (n.length as f32 * f.per_beat * 0.45).min(f.row * 0.5);
            if x <= f.x(origin) + px { 0. } else if x >= f.x(origin + n.length) - px { n.length } else { at }
        } else { at };
        let initial = curve(item, &n, Expr::Pitch).map_or(0., |e| e.value_at(at));
        let mut points = kind.and_then(|k| curve(item, &n, k)).map(|e| e.points.clone()).unwrap_or_default();
        let tool = if mods.alt {
            Tool::Curve
        } else if direct {
            Tool::Points
        } else {
            s.piano.expression.tool
        };
        if direct && points.is_empty() && at * f.per_beat as f64 > 9. {
            points.push(ExprPoint {
                shape: Default::default(),
                at: 0.,
                value: 0.,
                tension: 0.,
            });
        }
        let mut index = points.partition_point(|p| p.at < at);
        if kind.is_some() {
            match tool {
                Tool::Curve => {
                    if index == 0 || index == points.len() {
                        s.notice = Some("Drag between two points to bend the segment".into());
                        return;
                    }
                    index -= 1;
                }
                Tool::Points => {
                    if let Some((hit, _)) = grabbed.map(|(_, index, _)| (index, &points[index])).or_else(|| {
                        points
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| (f.x(origin + p.at) - x).abs() <= 8.)
                            .min_by(|(_, a), (_, b)| (a.at - at).abs().total_cmp(&(b.at - at).abs()))
                    }) {
                        index = hit;
                        existing = Some(points[hit].value);
                    } else {
                        points.insert(
                            index,
                            ExprPoint {
                                shape: Default::default(),
                                at,
                                value: 0.,
                                tension: 0.,
                            },
                        );
                    }
                }
                Tool::Draw => {}
            }
        }
        if kind.is_none() {
            index = lane;
        }
        let tension = points.get(index).map_or(0., |p| p.tension);
        let sounding = direct && s.piano.expression.listen && !s.playing && s.engine.is_some();
        s.piano.selected = vec![i];
        s.piano.expression.motion = Some(Motion {
            item: r,
            note: i,
            original: n,
            kind,
            index,
            origin,
            tension,
            velocity: 0,
            tool,
            sounding,
            direct,
            initial: existing.unwrap_or(initial),
            first_row: f.first,
            original_at: points.get(index).map_or(at, |p| p.at),
        });
        if let Some(k) = kind {
            s.piano.expr_drag = Some(ExprDrag {
                item: r,
                note: i,
                points,
                length: None,
                last: None,
                inline: k == Expr::Pitch,
            });
        }
    }
    let Some(m) = s
        .piano
        .expression
        .motion
        .as_ref()
        .filter(|m| m.item == r && m.direct == direct && (direct || m.kind == KINDS[lane]))
        .cloned()
    else {
        return;
    };
    let mut value = expr_value(UNIT, y, d.h);
    if m.kind.is_none() {
        s.piano.expression.motion.as_mut().unwrap().velocity = (value * 127.).round() as u8;
        return;
    }
    if direct {
        // Relative motion avoids a jump when grabbing a note near its edge.
        if !fine && f.all && d.phase == Phase::Move {
            let max = f.count.saturating_sub(f.rows);
            if y < 3. {
                set_top(s, true, max, f.first.saturating_sub(1));
            } else if y > d.h - 3. {
                set_top(s, true, max, (f.first + 1).min(max));
            }
        }
        let scroll = m.first_row as f32 - f.first as f32;
        value = m.initial + scroll - d.dy / f.row * if fine { 0.1 } else { 1. };
        value = value.clamp(-(m.original.pitch as f32), 127. - m.original.pitch as f32);
        value = if fine {
            (value * 100.).round() / 100.
        } else if d.phase == Phase::Down {
            m.initial
        } else {
            pitch_value(s, m.original, value, true)
        };
    }
    let moving = direct && m.tool == Tool::Points;
    let px = if moving { f.x(m.origin + m.original_at) + d.dx } else { x };
    let at = time_at(s, &f, px, m.origin, fine);
    let max_length = (clip_end - m.origin).min(f.period.map_or(f64::INFINITY, |len| len - m.original.start));
    let min_at = (clip_start - m.origin).max(0.);
    let at = at.min(if moving { max_length } else { m.original.length });
    let Some(active) = s.piano.expr_drag.as_mut() else { return };
    match m.tool {
        Tool::Draw => expr_paint(s, &f, m.original, f.x(m.origin + at.min((m.original.length - 1e-9).max(0.))), value),
        Tool::Points => {
            let left = m.index.checked_sub(1).map_or(0., |i| active.points[i].at + 1e-7);
            let last = direct && m.index + 1 == active.points.len();
            let resize = last && (m.original_at - m.original.length).abs() * f.per_beat as f64 <= 1.;
            let right = active.points.get(m.index + 1).map_or(if last { max_length } else { m.original.length }, |p| p.at - 1e-7);
            let point = &mut active.points[m.index];
            if d.phase == Phase::Move {
                let lower = if direct { left.max(min_at) } else { left };
                let lower = if resize { lower.max(1. / 960.) } else { lower };
                point.at = if d.dx.abs() > 2. && !(direct && mods.shift) && lower <= right {
                    at.clamp(lower, right)
                } else {
                    m.original_at
                };
                active.length = (last && point.at != m.original_at && (resize || point.at > m.original.length)).then_some(point.at);
                if direct && d.dy.abs() < 1. {
                    value = m.initial;
                }
            }
            // A click selects an existing point without rounding its time or pitch.
            value = existing.unwrap_or(value);
            point.value = value;
            active.last = Some((point.at, value));
        }
        Tool::Curve => {
            let next = active.points[m.index + 1];
            let point = &mut active.points[m.index];
            if d.phase == Phase::Move {
                point.shape = daw_core::Shape::Bezier;
            }
            point.tension = (m.tension + (next.value - point.value).signum() * d.dy / 60.).clamp(-1., 1.);
            value = daw_core::expression::segment_value(point, &next, at);
            active.last = Some((at, value));
        }
    }
    if m.sounding
        && let Some(engine) = &s.engine
    {
        engine.send_expression(r.track, pitch_message(value), daw_core::expression::wide_cents(value));
        if d.phase == Phase::Down {
            engine.send_midi(r.track, [0x9f, m.original.pitch, m.original.velocity.max(1)]);
        }
    }
}

fn point_y((lo, hi): (f32, f32), value: f32, h: f32) -> f32 {
    h - 4. - (value.clamp(lo, hi) - lo) / (hi - lo) * (h - 8.)
}

/// Prefer the selected voice at coincident dots, but allow a visible point
/// from another voice to be targeted by its actual vertical position.
fn nearest_point(
    s: &State,
    item: &Item,
    f: &Frame,
    kind: Expr,
    limits: Option<(f32, f32)>,
    [x0, y0, h]: [f32; 3],
) -> Option<(usize, usize, f64)> {
    let notes = item.notes().unwrap_or_default();
    let mut best = None;
    let mut distance = 8.;
    let picked = marks(&s.piano.selected, notes.len());
    for (i, n) in notes.iter().enumerate() {
        if n.id == 0 || !f.filter.passes(n) {
            continue;
        }
        let Some((start, end)) = f.span(n) else { continue };
        for (_, shift) in f.shifts() {
            if x0 < f.x(start + shift) - 8. || x0 > f.x(end + shift) + 8. {
                continue;
            }
            let Some(c) = curve(item, n, kind) else { continue };
            let (_, inset) = bend_outline(f.x(start + shift), f.x(end + shift), f.row);
            for (index, point) in c.points.iter().enumerate() {
                if start + point.at > end { continue; }
                let x = f.x(start + shift + point.at);
                let x = if limits.is_none() { inset([x, 0.])[0] } else { x };
                let y = limits.map_or_else(
                    || f.note_y(n.pitch) + (0.5 - point.value) * f.row,
                    |range| point_y(range, point.value, h),
                );
                let d = (x - x0).hypot(y - y0);
                if d < distance || (d == distance && picked[i]) {
                    best = Some((i, index, start + shift));
                    distance = d;
                }
            }
        }
    }
    best
}

pub(super) fn point_menu(s: &mut State, kind: Expr, limits: Option<(f32, f32)>, p: rune_ui::PointerEvent, tx: &mut Tx) {
    let Some((r, item)) = target(s) else { return };
    let f = frame(s, item, [p.w, p.h]);
    let Some((i, index, _)) = nearest_point(s, item, &f, kind, limits, [p.x, p.y, p.h]) else {
        return;
    };
    let Some(c) = item.notes().and_then(|notes| curve(item, &notes[i], kind)) else {
        return;
    };
    // The last point controls the incoming segment because it has no outgoing segment.
    let segment = index.min(c.points.len().saturating_sub(2));
    let mut menu = PopupMenu::new();
    if c.points.len() > 1 {
        for shape in daw_core::Shape::ALL {
            menu = menu.item(PopupItem::new(format!("expr-{shape:?}"), shape.label()).checked(c.points[segment].interpolation() == shape));
        }
        menu = menu.separator();
    }
    menu = menu.item(PopupItem::new("expr-remove", "Remove point"));
    let original = c.clone();
    s.piano.selected = vec![i];
    tx.popup_menu(menu, p.window(), move |s: &mut State, choice, _| {
        let Some(choice) = choice else { return };
        let Some(item) = s.item(r) else { return };
        if s.item != Some(r) || item.notes().and_then(|notes| notes.get(i)).and_then(|n| curve(item, n, kind)) != Some(&original) {
            return;
        }
        let mut points = original.points.clone();
        let label = if choice == "expr-remove" {
            points.remove(index);
            "Remove expression point"
        } else {
            let Some(shape) = daw_core::Shape::ALL.into_iter().find(|shape| format!("expr-{shape:?}") == choice) else {
                return;
            };
            let point = &mut points[segment];
            if point.interpolation() == shape {
                return;
            }
            point.shape = shape;
            point.tension = if shape == daw_core::Shape::Bezier { 0.5 } else { 0. };
            "Change expression shape"
        };
        s.edit(
            label,
            Edit::NoteExpression {
                track: r.track,
                index: r.index,
                note: i,
                kind,
                points,
            },
        );
    });
}

fn pitch_label(pitch: u8, value: f32) -> String {
    let cents = (value * 100.).round() as i32;
    let nearest = (cents as f32 / 100.).round() as i32;
    let target = i32::from(pitch) + nearest;
    let name = if (0..=127).contains(&target) {
        note_name(target as u8)
    } else {
        let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        format!("{}{}", names[target.rem_euclid(12) as usize], target.div_euclid(12) - 1)
    };
    let offset = cents - nearest * 100;
    if offset == 0 {
        name
    } else {
        format!("{name} {offset:+} ct")
    }
}

pub(super) fn readout(s: &State, f: &Frame, lane: usize, w: f32, h: f32, direct: bool) -> Option<El> {
    let m = s.piano.expression.motion.as_ref()?;
    if m.direct != direct || s.item != Some(m.item) || (!direct && m.kind != KINDS[lane]) {
        return None;
    }
    let kind = m.kind?;
    let (at, value) = s.piano.expr_drag.as_ref()?.last?;
    let (label, width) = if kind == Expr::Pitch {
        (pitch_label(m.original.pitch, value), 94_f32)
    } else {
        (format!("{:.1}%", value * 100.), 64.)
    };
    let width = width.min(w);
    let x = f.x(m.origin + at);
    let left = if x + width + 12. <= w { x + 10. } else { x - width - 10. };
    let y = if direct {
        f.note_y(m.original.pitch) + (0.5 - value) * f.row
    } else {
        point_y(UNIT, value, h)
    };
    Some(
        el().key("expr-readout")
            .absolute(left.clamp(0., (w - width).max(0.)), (y - 12.).clamp(0., (h - 24.).max(0.)))
            .w(width)
            .h(24.)
            .radius(5.)
            .fill(BG())
            .border(1., fg(0.3))
            .center()
            .child(text(label).font(SMALL).color(TEXT())),
    )
}

pub(super) fn roll_points(
    mut sh: Shape,
    item: &Item,
    f: &Frame,
    notes: &[Note],
    selected: &[bool],
    live: Option<&ExprDrag>,
    w: f32,
) -> Shape {
    let any_selected = selected.iter().any(|b| *b);
    for (_, shift) in f.shifts() {
        for (i, n) in notes.iter().enumerate() {
            if !f.filter.passes(n) || (!f.all && f.row_of(n.pitch).is_none()) || !selected.get(i).copied().unwrap_or(false) && any_selected
            {
                continue;
            }
            let Some((start, end)) = f.preview_span(i, n, live) else { continue };
            let Some(points) = live
                .filter(|d| d.note == i)
                .map(|d| &d.points)
                .or_else(|| curve(item, n, Expr::Pitch).map(|e| &e.points))
            else {
                continue;
            };
            let (width, inset) = bend_outline(f.x(start + shift), f.x(end + shift), f.row);
            let scale = (width / 15.).min(1.);
            let mut last = -20.;
            for p in points {
                let x = inset([f.x(start + shift + p.at), 0.])[0];
                if !(0.0..=w).contains(&x) || start + p.at > end {
                    continue;
                }
                let y = f.note_y(n.pitch) + (0.5 - p.value) * f.row;
                if x - last < 10. && points.last() != Some(p) {
                    continue;
                }
                sh = crate::views::curve::scaled_point_dot(sh, [x, y], CYAN(), selected.get(i).copied().unwrap_or(false), scale);
                last = x;
            }
        }
    }
    sh
}

fn lane_shape(s: &State, item: &Item, f: &Frame, lane: usize, w: f32, h: f32, tint: rune_ui::Color) -> Shape {
    let y = |value| point_y(UNIT, value, h);
    let kind = KINDS[lane];
    let mut sh = Shape::new().rect([0., y(kind.map_or(0., Expr::neutral)), w, 1.], fg(0.12));
    let notes = item.notes().unwrap_or_default();
    let motion = s
        .piano
        .expression
        .motion
        .as_ref()
        .filter(|m| m.kind == kind && m.item == s.item.unwrap() && (kind.is_some() || m.index == lane));
    let live = motion.and_then(|_| s.piano.expr_drag.as_ref()).and_then(|d| {
        Some((
            d.note,
            NoteExpression {
                note: 0,
                kind: kind?,
                points: d.points.clone(),
            },
        ))
    });
    // Index once per lane so drawing a dense clip never scans all curves per note.
    let curves: std::collections::HashMap<_, _> = item
        .expression()
        .iter()
        .filter(|e| Some(e.kind) == kind && e.note != 0)
        .map(|e| (e.note, e))
        .collect();
    // Selected notes sit above their quieter neighbors when pitches overlap.
    let picked = marks(&s.piano.selected, notes.len());
    for selected in [false, true] {
        for (_, shift) in f.shifts() {
            for (i, n) in notes.iter().enumerate() {
                if picked[i] != selected || !f.filter.passes(n) {
                    continue;
                }
                let Some((start, end)) = f.preview_span(i, n, s.piano.expr_drag.as_ref()) else { continue };
                let origin = start + shift;
                let x = f.x(origin);
                let a = x.max(0.);
                let b = f.x(end + shift).min(w);
                if b <= a {
                    continue;
                }
                let color = if selected {
                    tint
                } else {
                    tint.alpha(if s.piano.selected.is_empty() { 0.7 } else { 0.33 })
                };
                if selected {
                    sh = sh.rect([a, 0., b - a, h], tint.alpha(0.08));
                }
                sh = sh.rect([x, 0., 1., h], fg(0.08));
                let Some(kind) = kind else {
                    let value = motion
                        .filter(|m| m.note == i)
                        .map_or(if lane == 3 { n.release_velocity } else { n.velocity }, |m| m.velocity);
                    let top = y(value as f32 / 127.);
                    sh = sh
                        .rect([a, top, (b - a - 2.).max(1.), h - top], color.alpha(0.25))
                        .rect([a, top, (b - a - 2.).max(1.), 2.], color);
                    continue;
                };
                let c = live
                    .as_ref()
                    .filter(|(index, _)| *index == i)
                    .map(|(_, curve)| curve)
                    .or_else(|| curves.get(&n.id).copied());
                if let Some(c) = c {
                    let count = ((b - a) / 2.).ceil().max(1.) as usize;
                    let path = (0..=count)
                        .map(|k| {
                            let pos = a + (b - a) * k as f32 / count as f32;
                            [pos, y(c.value_at(f.beat_at(pos) - origin))]
                        })
                        .collect::<Vec<_>>();
                    sh = sh.stroke(path, if selected { 2. } else { 1.5 }, color);
                    let mut last = -20.;
                    for p in &c.points {
                        let pos = f.x(origin + p.at);
                        if (a..=b).contains(&pos) && (pos - last >= 10. || c.points.last() == Some(p)) {
                            last = pos;
                            sh = crate::views::curve::point_dot(sh, [pos, y(p.value)], color, selected);
                        }
                    }
                } else {
                    sh = sh.rect([a, y(kind.neutral()), (b - a - 1.).max(1.), 1.5], color);
                }
            }
        }
    }
    sh.view_box(w, h)
}

pub(super) fn view(s: &State, item: &Item, f: &Frame, w: f32) -> El {
    let editor = &s.piano.expression;
    let colors = [VIOLET(), TEAL(), ORANGE(), AMBER()];
    let mut lanes = col()
        .key("expr-lanes")
        .w_full()
        .min_h(0.)
        .shrink()
        .scroll(rune_ui::ScrollSpec::default());
    for (i, label) in LABELS.into_iter().enumerate().filter(|(i, _)| editor.visible[*i]) {
        let h = editor.heights[i];
        let color = colors[i];
        let caption = if i >= 2 {
            "0–127".to_owned()
        } else {
            "0–100%".to_owned()
        };
        let grip = el()
            .key(format!("expr-grip-{i}"))
            .w_full()
            .h(5.)
            .fill(fg(0.05))
            .hover_fill(color.alpha(0.45))
            .cursor(Cursor::ResizeNs)
            .help("Drag to resize this lane")
            .on_drag(move |s: &mut State, d: &mut Drag, _| {
                let editor = &mut s.piano.expression;
                if d.phase == Phase::Down {
                    editor.resize = editor.heights[i];
                }
                editor.heights[i] = if d.cancelled() {
                    editor.resize
                } else {
                    (editor.resize - d.dy).clamp(40., 280.)
                };
            });
        let graph = el()
            .key(format!("expr-lane-{i}"))
            .grow(1.)
            .min_w(0.)
            .h(h)
            .clip_rounded(0.)
            .cursor(Cursor::Crosshair)
            .help(if i < 2 {
                "Select a note above to isolate it. Right-click a point to change the curve or remove it."
            } else {
                "Drag to set the selected note's velocity"
            })
            .child(canvas(lane_shape(s, item, f, i, w, h, color)).absolute(0., 0.).size(w, h))
            .child(ruler::line(s, item, f))
            .children(readout(s, f, i, w, h, false))
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, i, tx, false))
            .on_secondary_press_local(move |s: &mut State, p: rune_ui::PointerEvent, tx: &mut Tx| {
                if let Some(kind) = KINDS[i]
                {
                    point_menu(s, kind, Some(UNIT), p, tx);
                }
            });
        let title = col()
            .w(KEYS_W)
            .h(h)
            .center()
            .gap(3.)
            .child(text(label).font(TINY).color(color))
            .child(text(caption).font(TINY).color(DIM()));
        lanes = lanes.child(grip).child(row().h(h).child(title).child(graph).child(el().w(BAR)));
    }
    let max = (editor.room.get() * 0.52).max(72.);
    col()
        .w_full()
        .max_h(max)
        .min_h(0.)
        .shrink()
        .child(tools(s))
        .child(crate::kit::scroll_bar(lanes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{drag_with, rect, window};

    #[test]
    fn pitch_mode_places_notes_on_empty_rows_and_bends_existing_notes() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.expression.direct = true;
        s.piano.low = 56;
        s.piano.length = Some(1.);
        s.piano.fitted = Some(target(&s).unwrap().1.id);
        let mut rt = window(s);
        let [x, y, w, h] = rect(&rt, "piano-grid");
        let item = target(&rt.state).unwrap().1;
        let count = item.notes().unwrap().len();
        let f = frame(&rt.state, item, [w, h]);
        let at = (x + f.x(0.51), y + f.note_y(62) + f.row * 0.5);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(0.3);
        let item = target(&rt.state).unwrap().1;
        let notes = item.notes().unwrap();
        assert_eq!(notes.len(), count + 1);
        let n = notes.iter().find(|n| n.pitch == 62).unwrap();
        assert_eq!(n.length, 1.);
        assert!(item.expression().is_empty());
        let middle = (x + f.x(n.start + 0.5), at.1);
        drag_with(&mut rt, middle, (0., -f.row), Default::default(), &mut 0.7);
        let item = target(&rt.state).unwrap().1;
        assert_eq!(item.notes().unwrap().len(), count + 1);
        assert_eq!(item.expression().len(), 1);
        assert!(rt.state.piano.expression.direct);
    }

    #[test]
    fn one_note_can_bend_up_in_the_middle_and_back_down_at_the_end() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.expression.direct = true;
        // Keep both endpoints in view so dragging doesn't scroll the keys.
        s.piano.low = 56;
        s.piano.row_h = 8.;
        s.piano.fitted = Some(target(&s).unwrap().1.id);
        let mut rt = window(s);
        let [x, y, w, h] = rect(&rt, "piano-grid");
        let item = target(&rt.state).unwrap().1;
        let f = frame(&rt.state, item, [w, h]);
        let note = item.notes().unwrap()[1];
        let base = y + f.note_y(note.pitch) + f.row * 0.5;
        assert!(base - 7. * f.row > y + 3. && base + 2. * f.row < y + h - 3., "{base} {y} {h}");
        let mut time = 0.3;
        drag_with(&mut rt, (x + f.x(note.length / 2.), base), (0., -7. * f.row), Default::default(), &mut time);
        drag_with(&mut rt, (x + f.x(note.length) - 1., base - 7. * f.row), (0., 9. * f.row), Default::default(), &mut time);
        let item = target(&rt.state).unwrap().1;
        let edited = &item.notes().unwrap()[1];
        assert_eq!((edited.start, edited.length, edited.pitch), (note.start, note.length, note.pitch));
        let bend = curve(item, edited, Expr::Pitch).unwrap();
        assert_eq!(bend.points.iter().map(|p| p.value).collect::<Vec<_>>(), [0., 7., -2.]);
        assert_eq!(bend.value_at(note.length), -2.);
    }

    #[test]
    fn dragging_the_visible_pitch_cap_resizes_the_note_in_one_edit() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.expression.direct = true;
        s.piano.low = 56;
        s.piano.fitted = Some(target(&s).unwrap().1.id);
        s.snap = false;
        let mut rt = window(s);
        let [x, y, w, h] = rect(&rt, "piano-grid");
        let item = target(&rt.state).unwrap().1;
        let f = frame(&rt.state, item, [w, h]);
        let n = item.notes().unwrap()[1];
        let base = y + f.note_y(n.pitch) + f.row * 0.5;
        let end = |length: f64| x + f.x(length) - (f.row - 1.) * 0.5;
        let mut time = 0.3;
        drag_with(&mut rt, (end(n.length), base), (0., -2. * f.row), Default::default(), &mut time);
        let check = |s: &State, length: f64| {
            let item = target(s).unwrap().1;
            let edited = item.notes().unwrap()[1];
            let bend = curve(item, &edited, Expr::Pitch).unwrap();
            assert!((edited.length - length).abs() < 1e-5, "{edited:?}");
            assert_eq!(bend.points.len(), 2);
            assert_eq!(bend.points[0].at, 0.);
            assert_eq!(bend.points[1].at, edited.length);
            assert_eq!(bend.points[1].value, 2.);
        };
        check(&rt.state, n.length);
        let cap = (end(n.length), base - 2. * f.row);
        drag_with(&mut rt, cap, (f.per_beat, 0.), rune_ui::Mods { shift: true, ..Default::default() }, &mut time);
        check(&rt.state, n.length);
        drag_with(&mut rt, cap, (f.per_beat, 0.), Default::default(), &mut time);
        check(&rt.state, n.length + 1.);
        rt.state.undo();
        check(&rt.state, n.length);
        drag_with(&mut rt, cap, (-0.5 * f.per_beat, 0.), Default::default(), &mut time);
        check(&rt.state, n.length - 0.5);
        rt.state.undo();
        rt.state.snap = true;
        drag_with(&mut rt, cap, (f.per_beat * (2. - n.length as f32) + 3., 0.), Default::default(), &mut time);
        check(&rt.state, 2.);
        let boundary = f.period.unwrap_or(f.beats).min(f.beats);
        drag_with(&mut rt, (end(2.), cap.1), (w, 0.), Default::default(), &mut time);
        check(&rt.state, boundary);
    }

    #[test]
    fn direct_pitch_snaps_to_key_and_the_bent_body_remains_editable() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.project.key = Some(daw_midi::Key {
            root: 0,
            scale: daw_midi::Scale::Major,
        });
        s.project.key_snap = true;
        s.piano.low = 48;
        s.piano.fitted = Some(target(&s).unwrap().1.id);
        let mut rt = window(s);
        let mut time = 0.3;
        crate::cursor::click_with(&mut rt, "piano-pitch", Default::default(), &mut time);
        assert!(rt.state.piano.expression.direct && !rt.state.piano.expression.open);
        assert!(rect(&rt, "expr-tune")[2] > 0.);
        assert!(rect(&rt, "expr-listen")[2] > 0.);
        let [x, y, w, h] = rect(&rt, "piano-grid");
        let item = target(&rt.state).unwrap().1;
        let f = frame(&rt.state, item, [w, h]);
        let start = (x + f.x(0.75), y + f.note_y(60) + f.row * 0.5);
        drag_with(&mut rt, start, (0., -1.2 * f.row), Default::default(), &mut time);
        let item = target(&rt.state).unwrap().1;
        let notes = item.notes().unwrap();
        let curve = super::super::curve(item, &notes[1], Expr::Pitch).unwrap();
        assert_eq!(curve.value_at(0.), 0.);
        assert_eq!(curve.value_at(1.), 2., "C sharp plus twenty cents is closer to D than C");
        let here = f.note_y(62) + 0.5 * f.row;
        assert_eq!(super::super::hit(&f, item, notes, f.x(1.25), here), Some((1, false)));
        assert_eq!(super::super::hit(&f, item, notes, f.x(1.75) - 1., here), Some((1, true)));
        drag_with(
            &mut rt,
            (start.0, start.1 - 2. * f.row),
            (0., f.row),
            rune_ui::Mods {
                ctrl: true,
                ..Default::default()
            },
            &mut time,
        );
        let item = target(&rt.state).unwrap().1;
        assert!((item.expression()[0].value_at(1.) - 1.9).abs() < 0.001);
    }

    #[test]
    fn pressure_drag_targets_one_chord_voice_and_can_be_copied_and_undone() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.selected = vec![1];
        s.piano.expression.open = true;
        let mut rt = window(s);
        rt.frame(0.1);
        let [x, y, w, h] = rect(&rt, "expr-lane-0");
        assert!(w > 200. && h >= 40.);
        let grid = rect(&rt, "piano-grid");
        assert!((grid[0] - x).abs() < 1. && (grid[2] - w).abs() < 1.);
        drag_with(&mut rt, (x + 12., y + h / 2.), (10., -h * 0.25), Default::default(), &mut 1.);
        let s = &mut rt.state;
        let item = target(s).unwrap().1;
        let notes = item.notes().unwrap();
        assert!(curve(item, &notes[0], Expr::Pressure).is_none());
        let v = curve(item, &notes[1], Expr::Pressure).unwrap().value_at(0.);
        assert!(v > 0.5);
        copy(s);
        s.piano.selected = vec![0, 2];
        apply(s, None);
        let item = target(s).unwrap().1;
        for n in &item.notes().unwrap()[..3] {
            assert_eq!(curve(item, n, Expr::Pressure).unwrap().value_at(0.), v);
        }
        s.undo();
        assert_eq!(target(s).unwrap().1.expression().len(), 1);
    }

    #[test]
    fn shape_menu_edits_the_pressure_segment_and_readout_tracks_the_drag() {
        assert_eq!(pitch_label(60, 7.), "G4");
        assert_eq!(pitch_label(60, 1.75), "D4 -25 ct");
        assert_eq!(pitch_label(60, -1.75), "A#3 +25 ct");
        let spec = rune_ui::AppSpec::new("daw", (1600., 960.), State::new, crate::app::view);
        let mut rt = rune_ui::App::new(spec)
            .in_window_popup_menus(true)
            .on_popup_menu(crate::popup::open)
            .headless_runtime((1600., 960.), rune_ui::Env::new(true, 1.));
        crate::demo::midi(&mut rt.state);
        rt.state.piano.selected = vec![1];
        rt.state.piano.expression.open = true;
        rt.frame(0.);
        rt.frame(0.1);
        let [x, y, _, h] = rect(&rt, "expr-lane-0");
        let mid = y + h / 2.;
        rt.pointer_down(x + 14., mid);
        rt.pointer_move(x + 18., mid);
        rt.frame(0.2);
        assert!(rect(&rt, "expr-readout")[2] > 0.);
        rt.pointer_up(x + 18., mid);
        rt.frame(0.3);
        rt.pointer_down(x + 68., mid - 20.);
        rt.pointer_up(x + 68., mid - 20.);
        rt.frame(0.4);
        rt.secondary_down(x + 18., mid);
        rt.secondary_up(x + 18., mid);
        rt.frame(0.5);
        rt.frame(0.6);
        crate::cursor::click_with(&mut rt, "popup-item-expr-FastEnd", Default::default(), &mut 0.7);
        let current = |s: &State| target(s).unwrap().1.expression()[0].clone();
        let curve = current(&rt.state);
        assert_eq!(curve.points.len(), 2);
        assert_eq!(curve.points[0].shape, daw_core::Shape::FastEnd);
        let midpoint = (curve.points[0].at + curve.points[1].at) / 2.;
        assert!((curve.value_at(midpoint) - curve.points[0].value - (curve.points[1].value - curve.points[0].value) / 8.).abs() < 0.001);
        rt.state.undo();
        assert_eq!(current(&rt.state).points[0].shape, daw_core::Shape::Linear);
    }

    #[test]
    fn release_lane_preserves_attack_and_numeric_pitch_is_in_cents() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.piano.selected = vec![1];
        s.piano.expression.open = true;
        s.piano.expression.visible = [false, false, false, true];
        let mut rt = window(s);
        rt.frame(0.1);
        let [x, y, _, h] = rect(&rt, "expr-lane-3");
        let before = selected(&rt.state).unwrap().2;
        drag_with(&mut rt, (x + 16., y + h * 0.8), (0., -h * 0.55), Default::default(), &mut 1.);
        rt.state.piano.selected = vec![1];
        tune(&mut rt.state, "-25");
        let n = target(&rt.state).unwrap().1.notes().unwrap()[1];
        assert_eq!(before.velocity, n.velocity);
        assert!(n.release_velocity > 70);
        assert_eq!(curve(target(&rt.state).unwrap().1, &n, Expr::Pitch).unwrap().value_at(0.), -0.25);
    }
}
