use super::icon::Icon;
use crate::theme::*;
use rune_ui::{Color, El, row, text};

/// A square transport-style button. `accent` lights it up in that colour.
pub fn icon_button(key: &str, icon: Icon, size: [f32; 2], accent: Option<Color>, aria: &str) -> El {
    let tint = accent.map(|c| c.mix(TEXT, 0.4)).unwrap_or(TEXT_2);
    base(key, size, accent).label(aria).help(aria).child(icon.el(16.0, tint))
}

/// A text button. `accent` fills it with a soft tint of that colour.
pub fn text_button(key: &str, label: &str, accent: Option<Color>) -> El {
    let ink = accent.map(|c| c.mix(TEXT, 0.5)).unwrap_or(TEXT_2);
    row()
        .key(key)
        .h(30.0)
        .px(12.0)
        .gap(6.0)
        .center()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .fill(accent.map(|c| c.alpha(0.16)).unwrap_or(white(0.04)))
        .border(1.0, accent.map(|c| c.alpha(0.5)).unwrap_or(white(0.08)))
        .hover_fill(accent.map(|c| c.alpha(0.24)).unwrap_or(white(0.09)))
        .label(label)
        .child(text(label).font(SMALL).color(ink))
}

/// A quiet icon button for headers and toolbars.
pub fn ghost_button(key: &str, icon: Icon, size: f32, aria: &str) -> El {
    row()
        .key(key)
        .size(size, size)
        .center()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .fill(white(0.04))
        .border(1.0, white(0.08))
        .hover_fill(white(0.09))
        .label(aria)
        .help(aria)
        .child(icon.el(size * 0.5, TEXT_2))
}

/// A small latching toggle such as record arm, mute or solo.
pub fn chip(key: &str, label: &str, on: bool, color: Color, aria: &str, w: f32) -> El {
    row()
        .key(key)
        .size(w, 24.0)
        .center()
        .radius(6.0)
        .role("switch")
        .focusable(true)
        .fill(if on { color } else { white(0.03) })
        .border(1.0, if on { color } else { white(0.1) })
        .hover_fill(if on { color.mix(TEXT, 0.15) } else { white(0.08) })
        .box_shadow(glow(color, if on { 10.0 } else { 0.0 }, if on { 0.45 } else { 0.0 }))
        .label(aria)
        .help(aria)
        .child(text(label).font(MONO).color(if on { INK } else { DIM }))
}

fn base(key: &str, [w, h]: [f32; 2], accent: Option<Color>) -> El {
    let b = row().key(key).size(w, h).center().radius(9.0).role("button").focusable(true);
    match accent {
        Some(c) => b.fill(c.alpha(0.16)).border(1.0, c.alpha(0.65)).box_shadow(glow(c, 22.0, 0.35)).hover_fill(c.alpha(0.22)),
        None => b.fill(white(0.04)).border(1.0, white(0.08)).hover_fill(white(0.09)),
    }
}

/// A disabled look for controls whose feature has not landed yet.
pub fn unavailable(e: El, why: &str) -> El {
    e.opacity(0.38).disabled(true).help(why)
}
