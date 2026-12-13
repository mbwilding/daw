//! The Scripts panel: the controls each script's `panel()` lays out.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, chip, empty_state, icon, text_button};
use crate::scripts::{Control, Panel};
use crate::theme::*;
use rune_ui::{El, Tx, col, el, row, text};

pub fn view(s: &State) -> El {
    if s.panels.is_empty() {
        return col()
            .grow(1.0)
            .w_full()
            .center()
            .gap(4.0)
            .child(empty_state(icon::LINES, "No script panels", "A script with fn panel() lays out buttons, sliders and toggles here, each running part of the script.").grow(0.0))
            .child(text_button("panels-new", "New panel script", Some(TEAL())).on_press_tx(|s: &mut State, tx: &mut Tx| super::menus::pick(s, "script-panel-new", tx)));
    }
    let panels = s.panels.iter().map(|p| panel(s, p));
    crate::kit::scroll_bar(col().key("script-panels").grow(1.0).min_h(0.0).padding(18.0).gap(22.0).scroll(rune_ui::ScrollSpec::default()).children(panels))
}

fn panel(s: &State, p: &Panel) -> El {
    let head = kit::caption(&p.script);
    let body = match &p.error {
        Some(e) => text(format!("panel(): {e}")).font(SMALL).color(AMBER_TEXT()).wrap(),
        None => col().gap(10.0).children(p.controls.iter().enumerate().map(|(k, c)| control(s, &p.script, k, c))),
    };
    col().gap(10.0).max_w(460.0).child(head).child(body)
}

fn used(s: &mut State, script: &str, k: usize, v: f64, g: Gesture, tx: Option<&mut Tx>) {
    match s.panel_use(script, k, v, g) {
        Ok(steps) => {
            if let Some(tx) = tx {
                for step in steps.iter().filter(|c| !c.starts_with("script:") && !c.starts_with("macro")) {
                    super::menus::pick(s, step, tx);
                }
            }
        }
        Err(e) => s.notice = Some(format!("{script}: {e}")),
    }
}

fn control(s: &State, script: &str, k: usize, c: &Control) -> El {
    let key = format!("panel-{script}-{k}");
    let name = script.to_string();
    match c {
        Control::Text { text: t } => text(t.clone()).font(BODY).color(TEXT_2()).wrap(),
        Control::Button { label, .. } => row().child(text_button(&key, label, None).on_press_tx(move |s: &mut State, tx: &mut Tx| used(s, &name, k, 0.0, Gesture::Step, Some(tx)))),
        Control::Toggle { label, on, .. } => row()
            .gap(10.0)
            .center_y()
            .child(chip(&key, if *on { "On" } else { "Off" }, *on, TEAL(), label.clone(), 44.0).on_press_tx(move |s: &mut State, tx: &mut Tx| used(s, &name, k, 0.0, Gesture::Step, Some(tx))))
            .child(text(label.clone()).font(BODY).color(TEXT_2())),
        Control::Slider { label, min, max, value, .. } => {
            let v = s.panel_drag.as_ref().filter(|d| d.script == script && d.control == k).map_or(*value, |d| d.value);
            let u = ((v - min) / (max - min)).clamp(0.0, 1.0) as f32;
            let bar = row().w_full().h(4.0).radius(2.0).fill(fg(0.08)).child(el().grow(u).h(4.0).radius(2.0).fill(TEAL())).child(el().grow(1.0 - u));
            let face = col()
                .w_full()
                .gap(6.0)
                .padding(8.0)
                .radius(8.0)
                .fill(fg(0.035))
                .border(1.0, fg(0.07))
                .hover_fill(fg(0.07))
                .child(row().gap(8.0).child(text(label.clone()).font(SMALL).color(DIM()).grow(1.0).truncate()).child(text(number(v)).font(MONO).color(TEXT())))
                .child(bar);
            let range = NumberRange { per_point: (max - min) / 300.0, min: *min, max: *max, reset: *value };
            kit::drag_number(&key, v, range, face, label, move |s: &mut State, v, g| used(s, &name, k, v, g, None))
        }
    }
}

fn number(v: f64) -> String {
    if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") }
}
