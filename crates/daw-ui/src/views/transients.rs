//! REAPER's transient detection settings and dynamic split dialogs. Both are this person's own,
//! kept between runs.

use crate::app::State;
use crate::kit::{self, Gesture, NumberRange, label};
use crate::theme::*;
use daw_core::settings::{DynamicSplit, Material, SplitAction, Transients};
use rune_ui::{El, col, row, text};

impl State {
    /// Change the detection settings while a control drags, saving once it lets go.
    fn transients_gesture(&mut self, g: Gesture, change: impl FnOnce(&mut Transients)) {
        let mut t = self.settings.transients;
        change(&mut t);
        match g {
            Gesture::Begin | Gesture::Update => self.settings.transients = t.clamped(),
            Gesture::Cancel => {}
            Gesture::Commit | Gesture::Step => self.set_transient_settings(t),
        }
    }

    fn split_gesture(&mut self, g: Gesture, change: impl FnOnce(&mut DynamicSplit)) {
        let mut d = self.settings.dynamic_split;
        change(&mut d);
        match g {
            Gesture::Begin | Gesture::Update => self.settings.dynamic_split = d.clamped(),
            Gesture::Cancel => {}
            Gesture::Commit | Gesture::Step => self.set_dynamic_split(d),
        }
    }

    /// Run dynamic split as the dialog is set, and close it once it has split.
    pub(crate) fn run_dynamic_split(&mut self) {
        match self.dynamic_split() {
            Ok(0) => {}
            Ok(n) => {
                self.notice = Some(format!("Dynamic split made {n} cut{}", if n == 1 { "" } else { "s" }));
                self.split_dialog = false;
            }
            Err(e) => self.notice = Some(e),
        }
    }
}

/// A value dragged up or down on a tile.
fn number(key: &str, name: &str, shown: String, value: f32, range: (f32, f32), reset: f32, per_point: f64, on: impl Fn(&mut State, f32, Gesture) + 'static) -> El {
    let r = NumberRange { per_point, min: range.0 as f64, max: range.1 as f64, reset: reset as f64 };
    kit::drag_number(key, value as f64, r, kit::value_tile(name, shown, 108.0), name, move |s: &mut State, v, g| on(s, v as f32, g))
}

const MATERIALS: [(Material, &str); 5] = [(Material::Auto, "Auto"), (Material::Drums, "Drums"), (Material::Guitar, "Guitar"), (Material::Bass, "Bass"), (Material::General, "General")];

/// What the detector made of the selected item, once its transients have been found.
fn chosen(s: &State) -> String {
    let found = s.item.and_then(|r| s.item(r)).and_then(|i| s.found_transients(i.id));
    match (found, s.settings.transients.material) {
        (Some(f), Material::Auto) => format!("Auto chose {} for the selected item: {} transients.", f.material.label().to_lowercase(), f.times.len()),
        (Some(f), _) => format!("{} transients in the selected item.", f.times.len()),
        (None, Material::Auto) => "Auto listens to each item and picks the drums, guitar, bass or general detector.".into(),
        (None, m) => format!("The {} detector looks at every item.", m.label().to_lowercase()),
    }
}

pub fn settings_view(s: &State) -> El {
    let t = s.settings.transients;
    let d = Transients::default();
    let sensitivity = number("transient-sensitivity", "Sensitivity", format!("{:.0}%", t.sensitivity), t.sensitivity, Transients::SENSITIVITY, d.sensitivity, 0.5, |s, v, g| s.transients_gesture(g, |t| t.sensitivity = v.round()));
    let threshold = number("transient-threshold", "Threshold", format!("{:.1} dB", t.threshold_db), t.threshold_db, Transients::THRESHOLD, d.threshold_db, 0.25, |s, v, g| s.transients_gesture(g, |t| t.threshold_db = v));
    let sound = kit::segmented(&MATERIALS, t.material, |s: &mut State, m| s.set_transient_settings(Transients { material: m, ..s.settings.transients }));
    let zero = kit::field::tick("transient-zero", t.zero_crossings, false, "Move transients to zero crossings", true, |s: &mut State| s.set_transient_settings(Transients { zero_crossings: !s.settings.transients.zero_crossings, ..s.settings.transients }));
    let card = kit::dialog::<State>("transient-settings", "Transient detection", 440.0, 18.0)
        .gap(14.0)
        .child(text("Transient detection").font(TITLE).color(TEXT()))
        .child(row().gap(10.0).child(sensitivity).child(threshold))
        .child(col().gap(8.0).child(label("Sound")).child(sound).child(text(chosen(s)).font(SMALL).color(GHOST()).wrap().max_w(404.0)))
        .child(zero)
        .child(text("Stretch markers at transients, Tab and Shift+Tab and dynamic split use these. Higher sensitivity finds softer hits; hits quieter than the threshold are left out.").font(SMALL).color(GHOST()).wrap().max_w(404.0))
        .child(kit::dialog_footer(
            [kit::text_button("transient-reset", "Reset", None).on_press(|s: &mut State| s.set_transient_settings(Transients::default()))],
            [kit::text_button("transient-close", "Close", Some(CYAN())).on_press(|s: &mut State| s.transient_dialog = false)],
        ));
    kit::scrim("transient-scrim", card, |s: &mut State| s.transient_dialog = false)
}

fn split_tick(key: &str, on: bool, name: &str, flip: fn(&mut DynamicSplit)) -> El {
    kit::field::tick(key, on, false, name, true, move |s: &mut State| {
        let mut d = s.settings.dynamic_split;
        flip(&mut d);
        s.set_dynamic_split(d);
    })
}

fn ms(key: &str, name: &str, value: f32, reset: f32, set: fn(&mut DynamicSplit, f32)) -> El {
    number(key, name, format!("{value:.0} ms"), value, DynamicSplit::MS, reset, 1.0, move |s, v, g| s.split_gesture(g, |d| set(d, v.round())))
}

pub fn split_view(s: &State) -> El {
    let d = s.settings.dynamic_split;
    let z = DynamicSplit::default();
    let action = kit::segmented(&[(SplitAction::Split, "Split items"), (SplitAction::StretchMarkers, "Add stretch markers")], d.action, |s: &mut State, a| s.set_dynamic_split(DynamicSplit { action: a, ..s.settings.dynamic_split }));
    let gate = row()
        .gap(10.0)
        .flex_wrap()
        .child(number("split-threshold", "Gate threshold", format!("{:.1} dB", d.gate_threshold_db), d.gate_threshold_db, DynamicSplit::THRESHOLD, z.gate_threshold_db, 0.25, |s, v, g| s.split_gesture(g, |d| d.gate_threshold_db = v)))
        .child(number("split-hysteresis", "Hysteresis", format!("{:.1} dB", d.hysteresis_db), d.hysteresis_db, DynamicSplit::HYSTERESIS, z.hysteresis_db, 0.1, |s, v, g| s.split_gesture(g, |d| d.hysteresis_db = v)))
        .child(ms("split-silence", "Least silence", d.min_silence_ms, z.min_silence_ms, |d, v| d.min_silence_ms = v))
        .child(ms("split-pre", "Pre-open", d.pre_open_ms, z.pre_open_ms, |d, v| d.pre_open_ms = v))
        .child(ms("split-extend", "Extend", d.extend_ms, z.extend_ms, |d, v| d.extend_ms = v));
    let card = kit::dialog::<State>("dynamic-split", "Dynamic split", 520.0, 18.0)
        .gap(14.0)
        .child(text("Dynamic split").font(TITLE).color(TEXT()))
        .child(col().gap(8.0).child(label("Do")).child(action))
        .child(
            col()
                .gap(2.0)
                .child(label("At"))
                .child(split_tick("split-transients", d.at_transients, "Transients", |d| d.at_transients = !d.at_transients))
                .child(split_tick("split-opens", d.gate_opens, "Where the gate opens", |d| d.gate_opens = !d.gate_opens))
                .child(split_tick("split-closes", d.gate_closes, "Where the gate closes", |d| d.gate_closes = !d.gate_closes))
                .child(split_tick("split-remove", d.remove_silence, "Remove silent areas (split items only)", |d| d.remove_silence = !d.remove_silence)),
        )
        .child(col().gap(8.0).child(label("Gate")).child(gate))
        .child(row().gap(10.0).child(ms("split-length", "Least length", d.min_length_ms, z.min_length_ms, |d, v| d.min_length_ms = v)).child(ms("split-fade", "Fades", d.fade_ms, z.fade_ms, |d, v| d.fade_ms = v)))
        .child(kit::dialog_footer(
            [kit::text_button("split-transient-settings", "Transient settings…", None).on_press(|s: &mut State| {
                s.split_dialog = false;
                s.transient_dialog = true;
            })],
            [
                kit::cancel("split-close", |s: &mut State| s.split_dialog = false),
                kit::text_button("split-run", if s.transients.busy() { "Finding transients…" } else { "Split" }, Some(CYAN())).on_press(|s: &mut State| s.run_dynamic_split()),
            ],
        ));
    kit::scrim("split-scrim", card, |s: &mut State| s.split_dialog = false)
}
