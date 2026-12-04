use super::surface::dot;
use crate::theme::*;
use rune_ui::{El, row, text};

/// A segmented control: one option on at a time.
pub fn segmented<S: 'static, T: Copy + PartialEq + 'static>(items: &[(T, &str)], current: T, pick: fn(&mut S, T)) -> El {
    row().gap(4.0).padding(3.0).radius(12.0).fill(fg(0.03)).border(1.0, fg(0.06)).role("tablist").children(items.iter().map(|&(value, name)| {
        let on = value == current;
        let mut seg = row().h(34.0).px(16.0).gap(8.0).center().radius(9.0).role("tab").focusable(true).label(name).on_press(move |s: &mut S| pick(s, value));
        if on {
            seg = seg.fill(CYAN().alpha(0.12)).border(1.0, CYAN().alpha(0.45)).child(dot(CYAN(), 7.0));
        } else {
            seg = seg.hover_fill(fg(0.05));
        }
        seg.child(text(name).font(BODY).color(if on { TEXT() } else { DIM() }))
    }))
}

/// A row of panel tabs with a trailing slot.
pub fn tab_bar<S: 'static, T: Copy + PartialEq + 'static>(items: &[(T, &str)], current: impl Into<Option<T>>, pick: fn(&mut S, T)) -> El {
    let current = current.into();
    row().gap(2.0).role("tablist").children(items.iter().map(|&(value, name)| tab(name, Some(value) == current).on_press(move |s: &mut S| pick(s, value))))
}

/// One panel tab, lit while `on`, for a caller to give its handlers.
pub fn tab(name: &str, on: bool) -> El {
    let tab = row().h(34.0).px(14.0).gap(7.0).center_y().radius(9.0).role("tab").focusable(true).label(name).hover_fill(fg(0.04));
    let tab = if on { tab.fill(fg(0.06)).child(dot(CYAN(), 7.0)) } else { tab };
    tab.child(text(name).font(SMALL).color(if on { TEXT() } else { DIM() }))
}
