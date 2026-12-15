use super::surface::dot;
use crate::theme::*;
use rune_ui::{El, row, text};

// Paint the marker in the left padding. Selection must never push a label
// or a neighboring tab away from the pointer.
fn tab_face(name: &str, on: bool) -> El {
    row().h(34.).px(17.).center().radius(9.).role("tab").checked(on).focusable(true).press_on_return().label(name)
        .child(dot(CYAN(), 7.).absolute(6., 13.5).opacity(if on { 1. } else { 0. }))
}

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
        let seg = tab_face(name, on).on_press(move |s: &mut S| pick(s, value));
        let seg = if fill { seg.grow(1.) } else { seg };
        let seg = if on {
            seg.fill(CYAN().alpha(0.12)).border(1.0, CYAN().alpha(0.45))
        } else {
            seg.hover_fill(fg(0.05))
        };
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
    let tab = tab_face(name, on).hover_fill(fg(0.04));
    let tab = if on { tab.fill(fg(0.06)) } else { tab };
    tab.child(text(name).font(SMALL).color(if on { TEXT() } else { DIM() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_keeps_the_tab_and_label_bounds_stable() {
        let mut rt = rune_ui::Runtime::new(false, |on, _| {
            let items = [(false, "Mixer"), (true, "FX Chain")];
            rune_ui::col()
                .child(tab_bar(&items, *on, |s: &mut bool, v| *s = v))
                .child(segmented(&items, *on, |s: &mut bool, v| *s = v))
                .child(segmented_fill(&items, *on, |s: &mut bool, v| *s = v))
        }, (360., 240.), rune_ui::Env::new(true, 1.));
        let bounds = |rt: &rune_ui::Runtime<bool>| rt.elements().into_iter()
            .filter(|e| e.role == "tab" || e.text.is_some()).map(|e| e.rect).collect::<Vec<_>>();
        rt.frame(0.);
        let before = bounds(&rt);
        assert_eq!(before.len(), 12);
        rt.update(|s, _| *s = true);
        rt.frame(0.6);
        assert_eq!(before, bounds(&rt));
    }
}
