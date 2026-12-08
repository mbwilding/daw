use super::surface::dot;
use crate::theme::*;
use rune_ui::{El, row, text};

/// A segmented control: one option on at a time.
pub fn segmented<S: 'static, T: Copy + PartialEq + 'static>(items: &[(T, &str)], current: T, pick: fn(&mut S, T)) -> El {
    segments(items, current, pick, false)
}

/// A segmented control as wide as its parent, the options sharing the width, for a side panel.
pub fn segmented_fill<S: 'static, T: Copy + PartialEq + 'static>(items: &[(T, &str)], current: T, pick: fn(&mut S, T)) -> El {
    segments(items, current, pick, true).w_full()
}

fn segments<S: 'static, T: Copy + PartialEq + 'static>(items: &[(T, &str)], current: T, pick: fn(&mut S, T), fill: bool) -> El {
    row().gap(4.0).padding(3.0).radius(12.0).fill(fg(0.03)).border(1.0, fg(0.06)).role("tablist").children(items.iter().map(|&(value, name)| {
        let on = value == current;
        let seg = row().h(34.0).gap(8.0).center().radius(9.0).role("tab").focusable(true).label(name).on_press(move |s: &mut S| pick(s, value));
        let mut seg = if fill { seg.px(10.0).grow(1.0) } else { seg.px(16.0) };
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
