use crate::engine::audible_mask;
use crate::lives::{Lives, TRACK_METER_W};
use crate::session::{BARS, EDIT_BAR, Kind, LOOP, REGIONS, TRACKS, VOX_ENVELOPE};
use crate::theme::*;
use crate::{State, toggle_bit, waves};
use rune_ui::{Color, El, LineCap, Shape, canvas, col, el, memo, row, text};
use std::f32::consts::PI;

pub const PANEL_W: f32 = 272.0;
const HEADER_H: f32 = 48.0;

fn bar_x(bar: f32, lane: f32) -> f32 {
    bar / BARS as f32 * lane
}

fn small_toggle(label: &'static str, on: bool, on_color: Color, aria: String, width: f32) -> El {
    row()
        .size(width, 22.0)
        .center()
        .radius(6.0)
        .fill(if on { on_color } else { white(0.03) })
        .border(1.0, if on { on_color } else { white(0.1) })
        .hover_fill(if on { on_color } else { white(0.07) })
        .role("button")
        .focusable(true)
        .label(aria)
        .child(text(label).font(MONO).color(if on { INK } else { DIM }))
}

fn ruler(lane: f32, looping: bool) -> El {
    let mut r = el().key("ruler").grow(1.0).h(HEADER_H).fill(hex(0x0A0C11).alpha(0.6));
    for g in &REGIONS {
        let x = bar_x(g.start, lane) + 2.0;
        let w = bar_x(g.end - g.start, lane) - 4.0;
        r = r.child(
            row()
                .absolute(x, 4.0)
                .size(w, 18.0)
                .px(8.0)
                .center_y()
                .radius(5.0)
                .fill(g.color.alpha(0.15))
                .child(el().absolute(0.0, 0.0).size(w, 2.0).radius(1.0).fill(g.color))
                .child(text(g.name).font(TINY).color(g.color.mix(white(1.0), 0.55))),
        );
    }
    if looping {
        let (a, b) = (bar_x(LOOP.0 as f32, lane), bar_x(LOOP.1 as f32, lane));
        r = r.child(el().absolute(a, 25.0).size(b - a, 4.0).radius(2.0).fill(AMBER).box_shadow(glow(AMBER, 12.0, 0.7)));
    }
    for b in 0..BARS as usize {
        let major = b % 4 == 0;
        r = r.child(
            row()
                .absolute(bar_x(b as f32, lane), 30.0)
                .h(14.0)
                .gap(4.0)
                .child(el().w(1.0).h_full().fill(white(if major { 0.25 } else { 0.08 })))
                .child(text((b + 1).to_string()).font(MONO).color(if major { TEXT_2 } else { GHOST })),
        );
    }
    r
}

fn grid(lane: f32, height: f32) -> Shape {
    let mut s = Shape::new();
    for beat in 0..(BARS as usize * 4) {
        let x = bar_x(beat as f32 / 4.0, lane).round() + 0.5;
        let a = if beat % 16 == 0 { 0.07 } else if beat % 4 == 0 { 0.045 } else { 0.018 };
        s = s.line([x, 0.0], [x, height], 1.0, LineCap::Butt, white(a));
    }
    s.view_box(lane, height)
}

fn panel(s: &State, lives: &Lives, i: usize, audible: bool) -> El {
    let t = &TRACKS[i];
    let bit = 1u32 << i;
    let stripe = el().w(4.0).h_full().fill(t.color).opacity(if audible { 1.0 } else { 0.35 }).box_shadow(glow(t.color, 14.0, 0.8));
    let name = text(t.name)
        .font(NAME)
        .color(TEXT)
        .truncate()
        .role("button")
        .on_press(move |s: &mut State| s.selected = i);
    let mute = small_toggle("M", s.mute & bit != 0, MUTE, format!("Mute {}", t.name), 24.0)
        .on_press(move |s: &mut State| toggle_bit(&mut s.mute, i, &s.control.mute));
    let solo = small_toggle("S", s.solo & bit != 0, CYAN, format!("Solo {}", t.name), 24.0)
        .on_press(move |s: &mut State| toggle_bit(&mut s.solo, i, &s.control.solo));

    let body = match t.kind {
        Kind::Folder => row()
            .grow(1.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .child(icon(&paths::CHEVRON, 14.0, DIM))
            .child(icon(&paths::FOLDER, 15.0, t.color))
            .child(name.grow(1.0))
            .child(text("3 tracks").font(MONO).color(FAINT))
            .child(mute)
            .child(solo),
        Kind::Envelope => row()
            .grow(1.0)
            .pl(28.0)
            .pr(10.0)
            .gap(8.0)
            .center_y()
            .child(icon(&paths::ENVELOPE, 14.0, t.color))
            .child(text("Volume").font(SMALL).color(TEXT_2).grow(1.0))
            .child(el().px(7.0).py(2.0).radius(5.0).fill(TEAL.alpha(0.14)).child(text("READ").font(MONO).color(hex(0x7EEBD4))))
            .child(text("-2.4 dB").font(MONO).color(FAINT)),
        _ => {
            let armed = s.armed & bit != 0;
            let arm = small_toggle("R", armed, REC, format!("Arm {} for recording", t.name), 24.0)
                .on_press(move |s: &mut State| s.armed ^= 1 << i);
            let fx_lit = matches!(i, 1 | 4 | 6);
            let fx = row()
                .size(30.0, 22.0)
                .center()
                .radius(6.0)
                .fill(white(0.03))
                .border(1.0, white(0.1))
                .hover_fill(white(0.07))
                .role("button")
                .label(format!("{} FX chain", t.name))
                .child(text("FX").font(MONO).color(if fx_lit { CYAN_TEXT } else { DIM }));
            let meter = el()
                .size(TRACK_METER_W, 6.0)
                .radius(3.0)
                .clip_rounded(3.0)
                .fill(white(0.06))
                .child(
                    el().absolute(0.0, 0.0)
                        .size(TRACK_METER_W, 6.0)
                        .radius(3.0)
                        .linear_gradient(PI / 2.0, [(0.0, t.color.alpha(0.4)), (0.7, t.color), (1.0, t.color.mix(white(1.0), 0.6))])
                        .live_offset(&lives.meters[i]),
                );
            col()
                .grow(1.0)
                .min_w(0.0)
                .pl(if t.child { 26.0 } else { 12.0 })
                .pr(10.0)
                .gap(7.0)
                .justify_center()
                .child(row().gap(5.0).center_y().child(name.grow(1.0).shrink()).child(arm).child(mute).child(solo).child(fx))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(meter)
                        .child(text("−∞").key(format!("db-{i}")).font(MONO).color(FAINT).w(44.0).live_text(&lives.dbs[i])),
                )
        }
    };
    row().w(PANEL_W).h_full().fill(if s.selected == i { white(0.03) } else { SIDE.alpha(0.55) }).hover_fill(white(0.045)).child(stripe).child(body)
}

fn track_lane(lives: &Lives, i: usize, lane: f32, audible: bool) -> El {
    let t = &TRACKS[i];
    let mut l = el().key(format!("lane-{i}")).grow(1.0).h_full().opacity(if audible { 1.0 } else { 0.32 });
    match t.kind {
        Kind::Folder => {
            for (k, child) in [1usize, 2, 3].iter().enumerate() {
                let c = &TRACKS[*child];
                for it in c.items {
                    l = l.child(
                        el().absolute(bar_x(it.start, lane) + 1.0, 8.0 + k as f32 * 9.0)
                            .size(bar_x(it.len, lane) - 2.0, 6.0)
                            .radius(3.0)
                            .fill(c.color.alpha(0.75)),
                    );
                }
            }
        }
        Kind::Envelope => {
            let pts: Vec<[f32; 2]> = VOX_ENVELOPE.iter().map(|(b, v)| [bar_x(*b, lane), (1.0 - v) * 34.0 + 3.0]).collect();
            let mut area = pts.clone();
            area.extend([[lane, 40.0], [0.0, 40.0]]);
            let shape = Shape::new().fill(area, t.color.alpha(0.12)).stroke(pts.clone(), 2.0, t.color).view_box(lane, 40.0);
            l = l.child(canvas(shape).absolute(0.0, 0.0).size(lane, 40.0));
            for p in &pts[1..pts.len() - 1] {
                l = l.child(el().absolute(p[0] - 4.0, p[1] - 4.0).size(8.0, 8.0).radius(4.0).fill(BG).border(2.0, t.color));
            }
        }
        _ => {
            let h = t.height - 8.0;
            for (k, it) in t.items.iter().enumerate() {
                let x = bar_x(it.start, lane) + 1.0;
                let w = bar_x(it.len, lane) - 2.0;
                let (kind, color, start, len) = (t.kind, t.color, it.start, it.len);
                let body = if kind == Kind::Midi {
                    memo(format!("notes-{i}-{k}"), (), move || canvas(waves::midi(start as u32, len as u32, color)))
                } else {
                    memo(format!("wave-{i}-{k}"), (), move || canvas(waves::audio(kind, len, (i * 31 + k * 7 + 3) as u32, color)))
                };
                l = l
                    .child(
                        el().absolute(x, 4.0)
                            .size(w, h)
                            .radius(7.0)
                            .box_shadow(glow(color, 26.0, 0.42))
                            .border(1.5, color)
                            .live_opacity(&lives.glows[i][k]),
                    )
                    .child(
                        el().key(format!("item-{i}-{k}"))
                            .absolute(x, 4.0)
                            .size(w, h)
                            .radius(7.0)
                            .clip_rounded(7.0)
                            .fill(color.alpha(0.11))
                            .border(1.0, color.alpha(0.45))
                            .child(el().absolute(0.0, 0.0).size(w, h).fill(color.alpha(0.1)).live_opacity(&lives.glows[i][k]))
                            .child(body.absolute(0.0, if kind == Kind::Midi { 18.0 } else { 16.0 }).size(w, h - if kind == Kind::Midi { 21.0 } else { 16.0 }))
                            .child(
                                row()
                                    .absolute(0.0, 0.0)
                                    .size(w, 16.0)
                                    .px(7.0)
                                    .center_y()
                                    .fill(color.alpha(0.85))
                                    .child(text(it.name).font(TINY).color(INK).truncate()),
                            ),
                    );
            }
        }
    }
    l
}

pub fn view(s: &State, lives: &Lives, lane: f32, height: f32) -> El {
    let audible = audible_mask(s.mute, s.solo);
    let rows_h: f32 = TRACKS.iter().map(|t| t.height).sum();
    let grid_h = rows_h.max(height - HEADER_H - 1.0);
    let header = row()
        .w_full()
        .h(HEADER_H)
        .child(
            row()
                .w(PANEL_W)
                .h_full()
                .px(12.0)
                .center_y()
                .justify_between()
                .child(row().gap(10.0).center_y().child(label("Tracks")).child(
                    row().h(28.0).px(9.0).gap(6.0).center_y().radius(8.0).fill(white(0.04)).border(1.0, white(0.08)).hover_fill(white(0.09)).role("button").label("Snap to grid")
                        .child(text("Snap").font(SMALL).color(TEXT_2)).child(text("1/16").font(MONO).color(AMBER_TEXT)),
                ))
                .child(
                    row()
                        .gap(6.0)
                        .child(row().size(28.0, 28.0).center().radius(8.0).fill(white(0.04)).border(1.0, white(0.08)).hover_fill(white(0.09)).role("button").label("Add track").child(icon(&paths::PLUS, 14.0, TEXT_2)))
                        .child(row().size(28.0, 28.0).center().radius(8.0).fill(white(0.04)).border(1.0, white(0.08)).hover_fill(white(0.09)).role("button").label("Track view options").child(icon(&paths::LINES, 14.0, TEXT_2))),
                ),
        )
        .child(ruler(lane, s.looping));

    let rows = col().w_full().children(TRACKS.iter().enumerate().map(|(i, t)| {
        let on = audible & (1 << i) != 0;
        row()
            .key(format!("track-{i}"))
            .w_full()
            .h(t.height)
            .child(panel(s, lives, i, on))
            .child(track_lane(lives, i, lane, on))
            .child(el().absolute(0.0, t.height - 1.0).w_full().h(1.0).fill(white(0.05)))
    }));

    let play_color = if s.recording { REC } else { CYAN };
    let head = Shape::new().fill(vec![[0.0, 0.0], [14.0, 0.0], [7.0, 12.0]], play_color).view_box(14.0, 12.0);
    let playhead = el()
        .key("playhead")
        .pin(Some(PANEL_W - 140.0), Some(0.0), None, Some(0.0))
        .w(154.0)
        .live_offset(&lives.playhead)
        .child(
            el().pin(Some(0.0), Some(HEADER_H), None, Some(0.0))
                .w(140.0)
                .linear_gradient(PI / 2.0, [(0.0, play_color.alpha(0.0)), (1.0, play_color.alpha(0.09))])
                .opacity(if s.playing { 1.0 } else { 0.0 }),
        )
        .child(el().pin(Some(139.0), Some(30.0), None, Some(0.0)).w(2.0).fill(play_color).box_shadow(glow(play_color, 14.0, 0.9)).shadow(0.0, 36.0, play_color.alpha(0.45)))
        .child(canvas(head).absolute(133.0, 30.0).size(14.0, 12.0));

    let mut wrap = el().key("arrange").grow(1.0).w_full().min_h(0.0).clip_rounded(0.0);
    wrap = wrap
        .child(memo("grid", (lane as i32, grid_h as i32), || canvas(grid(lane, grid_h)).absolute(PANEL_W, HEADER_H).size(lane, grid_h)))
        .child(col().w_full().child(header).child(el().w_full().h(1.0).fill(white(0.07))).child(rows))
        .child(el().absolute(PANEL_W + bar_x(EDIT_BAR as f32, lane), HEADER_H).size(1.0, grid_h).fill(white(0.22)))
        .child(playhead);
    wrap
}
