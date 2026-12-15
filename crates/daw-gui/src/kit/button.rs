use super::icon::Icon;
use crate::theme::*;
use rune_ui::{Color, El, row, text};
use std::borrow::Cow;

/// Names a control for screen readers and its tooltip, copying nothing for a literal.
fn named(e: El, aria: impl Into<Cow<'static, str>>) -> El {
    match aria.into() {
        Cow::Borrowed(a) => e.label_static(a).help(a),
        Cow::Owned(a) => e.help(a.clone()).label(a),
    }
}

/// A square transport-style button. `accent` lights it up in that color.
pub fn icon_button(key: &str, icon: Icon, size: [f32; 2], accent: Option<Color>, aria: impl Into<Cow<'static, str>>) -> El {
    let tint = accent.map(|c| accent_text(c.mix(TEXT(), 0.4))).unwrap_or(TEXT_2());
    named(base(key, size, accent), aria).child(icon.el(16.0, tint))
}

/// A text button. `accent` fills it with a soft tint of that color.
pub fn text_button(key: &str, label: &str, accent: Option<Color>) -> El {
    let ink = accent.map(|c| accent_text(c.mix(TEXT(), 0.5))).unwrap_or(TEXT_2());
    row()
        .key(key)
        .h(30.0)
        .px(12.0)
        .gap(6.0)
        .center()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .press_on_return()
        .fill(accent.map(|c| c.alpha(0.16)).unwrap_or(fg(0.04)))
        .border(1.0, accent.map(|c| c.alpha(0.5)).unwrap_or(fg(0.08)))
        .hover_fill(accent.map(|c| c.alpha(0.24)).unwrap_or(fg(0.09)))
        .label(label)
        .child(text(label).font(SMALL).color(ink))
}

/// A quiet icon button for headers and toolbars.
pub fn ghost_button(key: &str, icon: Icon, size: f32, aria: impl Into<Cow<'static, str>>) -> El {
    let b = row()
        .key(key)
        .size(size, size)
        .center()
        .radius(8.0)
        .role("button")
        .focusable(true)
        .press_on_return()
        .fill(fg(0.04))
        .border(1.0, fg(0.08))
        .hover_fill(fg(0.09))
        .child(icon.el(size * 0.5, TEXT_2()));
    named(b, aria)
}

/// A small latching toggle such as record arm, mute or solo.
pub fn chip(key: &str, label: &str, on: bool, color: Color, aria: impl Into<Cow<'static, str>>, w: f32) -> El {
    let c = chip_face(key, on, color, w).child(text(label).font(MONO).color(if on { on_accent(color) } else { DIM() }));
    named(c, aria)
}

/// A latching icon using the same interaction and color states as a text chip.
/// The title remains available to screen readers even in the icon-only layout.
pub fn icon_chip(key: &str, icon: Icon, label: Option<&str>, on: bool, color: Color, aria: impl Into<Cow<'static, str>>, w: f32) -> El {
    let ink = if on { on_accent(color) } else { TEXT_2() };
    let c = chip_face(key, on, color, w).gap(5.)
        .child(icon.el(19., ink))
        .children(label.map(|title| text(title).font(SMALL).color(ink)));
    named(c, aria)
}

fn chip_face(key: &str, on: bool, color: Color, w: f32) -> El {
    // Move the fill away from its label on hover so the label stays legible.
    let hover = if on {
        let toward = if on_accent(color) == INK() { white(1.) } else { INK() };
        color.mix(toward, 0.15)
    } else { fg(0.08) };
    row()
        .key(key)
        .size(w, 24.0)
        .center()
        .radius(6.0)
        .role("switch")
        .checked(on)
        .press_on_return()
        .focusable(true)
        .fill(if on { color } else { fg(0.03) })
        .border(1.0, if on { color } else { fg(0.1) })
        .hover_fill(hover)
        .box_shadow(glow(color, if on { 10.0 } else { 0.0 }, if on { 0.45 } else { 0.0 }))
}

fn base(key: &str, [w, h]: [f32; 2], accent: Option<Color>) -> El {
    let b = row().key(key).size(w, h).center().radius(9.0).role("button").focusable(true).press_on_return();
    match accent {
        Some(c) => b.fill(c.alpha(0.16)).border(1.0, c.alpha(0.65)).box_shadow(glow(c, 22.0, 0.35)).hover_fill(c.alpha(0.22)),
        None => b.fill(fg(0.04)).border(1.0, fg(0.08)).hover_fill(fg(0.09)),
    }
}

/// A disabled look for controls whose feature has not landed yet.
pub fn unavailable(e: El, why: &str) -> El {
    e.opacity(0.38).disabled(true).help(why)
}
