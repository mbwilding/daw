use super::icon::Icon;
use crate::theme::*;
use rune_ui::{El, col, el, row, text};

pub fn label(s: &str) -> El {
    text(s.to_uppercase()).font(LABEL).color(FAINT)
}

pub fn caption(s: &str) -> El {
    text(s.to_uppercase()).font(TINY).color(GHOST)
}

pub fn hairline() -> El {
    el().w_full().h(1.0).fill(white(0.06))
}

pub fn vrule(h: f32) -> El {
    el().w(1.0).h(h).fill(white(0.08))
}

/// A raised glass panel.
pub fn card() -> El {
    col().radius(14.0).fill(STRIP.alpha(0.74)).backdrop_blur(14.0).border(1.0, white(0.07))
}

/// A recessed dark well for meters, spectra and readouts.
pub fn well() -> El {
    col().radius(14.0).fill(WELL).border(1.0, white(0.06))
}

/// A small rounded capsule for status and settings.
pub fn pill() -> El {
    row().h(34.0).px(12.0).gap(10.0).center_y().radius(9.0).fill(white(0.03)).border(1.0, white(0.07))
}

pub fn dot(color: rune_ui::Color, size: f32) -> El {
    el().size(size, size).radius(size / 2.0).fill(color).box_shadow(glow(color, size, 1.0))
}

pub fn stat(name: &str, value: El) -> El {
    col().gap(4.0).child(text(name.to_uppercase()).font(TINY).color(FAINT)).child(value)
}

/// What a panel shows when it has nothing yet: what is missing and how to add it.
pub fn empty_state(icon: Icon, title: &str, body: &str) -> El {
    col()
        .grow(1.0)
        .w_full()
        .center()
        .gap(10.0)
        .padding(20.0)
        .child(row().size(44.0, 44.0).center().radius(12.0).fill(white(0.04)).border(1.0, white(0.08)).child(icon.el(20.0, DIM)))
        .child(text(title).font(NAME).color(TEXT_2))
        .child(text(body).font(SMALL).color(FAINT).wrap().align(rune_ui::Align::Center).max_w(320.0))
}
