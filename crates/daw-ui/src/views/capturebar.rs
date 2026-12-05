//! The bar over the effect editor while a capture is set up or running: what to capture it as,
//! the knobs to sweep, then its progress.

use super::fxkit::{self, picker, toggle};
use crate::app::State;
use crate::capture::{Gear, Setup, Size, Sweep};
use crate::theme::*;
use daw_core::TrackId;
use rune_ui::{El, PopupItem, PopupMenu, Tx, el, row, text};

const LENGTHS: [f32; 3] = [60.0, 120.0, 180.0];
const STEPS: usize = 5;

impl State {
    /// Start setting up a capture of the block in `slot`.
    pub fn setup_capture(&mut self, owner: Option<TrackId>, slot: usize) {
        let Some(f) = self.chain(owner).get(slot) else { return };
        self.capture_setup = Some(Setup { owner, fx: f.id, name: format!("{} capture", f.name), gear: Gear::Amp, bass: false, size: Size::Feather, secs: 120.0, epochs: 40, knobs: Vec::new(), passes: daw_engine::capture::MOST_PASSES, di: Vec::new() });
    }
}

/// A knob of a built-in swept from its lowest to its highest in even steps.
pub fn sweep_of(b: &daw_core::Builtin, param: usize) -> Option<Sweep> {
    let p = b.params().get(param)?;
    let values = (0..STEPS).map(|i| p.denormalise(i as f32 / (STEPS - 1) as f32) as f64).collect();
    let start = (b.get(param).unwrap_or(p.default) - p.min) / (p.max - p.min).max(1e-9);
    Some(Sweep { param: param as u32, name: p.name.to_string(), values, range: (p.min as f64, p.max as f64), start: start.clamp(0.0, 1.0) })
}

fn knob_menu(s: &mut State, i: usize, anchor: String, tx: &mut Tx) {
    let Some(setup) = &s.capture_setup else { return };
    let Some(b) = s.chain(setup.owner).iter().find(|f| f.id == setup.fx).and_then(|f| f.builtin) else {
        s.notice = Some("Sweep a plugin's knobs over MCP with the capture tool".into());
        return;
    };
    let menu = b.params().iter().enumerate().fold(PopupMenu::new().item(PopupItem::new("none", "No knob")).separator(), |m, (k, p)| m.item(PopupItem::new(k.to_string(), p.name)));
    tx.popup_menu(menu, &anchor, move |s: &mut State, picked, _| {
        let Some(picked) = picked else { return };
        let Some(setup) = s.capture_setup.as_mut() else { return };
        let sweep = picked.parse::<usize>().ok().and_then(|k| sweep_of(&b, k));
        match (sweep, i < setup.knobs.len()) {
            (Some(w), true) => setup.knobs[i] = w,
            (Some(w), false) => setup.knobs.push(w),
            (None, true) => {
                setup.knobs.remove(i);
            }
            (None, false) => {}
        }
    });
}

fn pick_di(s: &mut State, tx: &mut Tx) {
    tx.open_file(s.audio_file_options("Playing to capture with"), |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r) {
            edit(s, |c| c.di.push(path));
        }
    });
}

fn edit(s: &mut State, f: impl FnOnce(&mut Setup)) {
    if let Some(setup) = s.capture_setup.as_mut() {
        f(setup);
    }
}

/// The bar, when a capture is set up or running.
pub fn bar(s: &State) -> Option<El> {
    if let Some(job) = &s.capture {
        let (done, what) = job.progress();
        let track = el().h(4.0).w(240.0).radius(2.0).fill(fg(0.08)).child(el().h_full().w(240.0 * done.clamp(0.0, 1.0)).radius(2.0).fill(AMBER()));
        let cancel = fxkit::action("capture-cancel", "Cancel", "Stop the capture", 70.0).on_press(|s: &mut State| {
            if let Some(j) = &s.capture {
                j.cancel();
            }
        });
        return Some(row().gap(10.0).center_y().child(text(what).font(SMALL).color(TEXT_2())).child(track).child(el().grow(1.0)).child(cancel));
    }
    let setup = s.capture_setup.as_ref()?;
    let bass = toggle("capture-bass", if setup.bass { "Bass" } else { "Guitar" }, setup.bass, VIOLET(), "Play bass strings through it rather than guitar", |s: &mut State| edit(s, |c| c.bass = !c.bass));
    let size = picker("capture-size", &Size::ALL, Size::name, setup.size, Some(AMBER()), |s: &mut State, v| edit(s, |c| c.size = v));
    let length = LENGTHS.iter().position(|&l| l == setup.secs).unwrap_or(1);
    let length = fxkit::choices("capture-length", &["1 minute", "2 minutes", "3 minutes"], length, None, |s: &mut State, i| edit(s, |c| c.secs = LENGTHS[i]));
    let di_label = match setup.di.len() {
        0 => "+ DI".to_string(),
        1 => "1 DI".to_string(),
        n => format!("{n} DIs"),
    };
    let di = fxkit::action("capture-di", &di_label, "Add a recording of real playing, dry from the instrument, to play in place of the strings made here", 60.0).on_press_tx(|s: &mut State, tx: &mut Tx| pick_di(s, tx));
    let di_clear = (!setup.di.is_empty()).then(|| fxkit::action("capture-di-clear", "✕", "Play strings made here instead", 30.0).on_press(|s: &mut State| edit(s, |c| c.di.clear())));
    let gear = picker("capture-gear", &Gear::ALL, Gear::name, setup.gear, None, |s: &mut State, v| edit(s, |c| c.gear = v));
    let knobs = (0..(setup.knobs.len() + 1).min(daw_core::fx::AMP_KNOBS)).map(|i| {
        let key = format!("capture-knob-{i}");
        let label = setup.knobs.get(i).map_or("+ Knob to sweep".to_string(), |k| format!("Sweep {}", k.name));
        let anchor = key.clone();
        fxkit::action(&key, &label, "A knob the model learns to turn, captured at five settings", 130.0).on_press_tx(move |s: &mut State, tx: &mut Tx| knob_menu(s, i, anchor.clone(), tx))
    });
    let start = fxkit::action("capture-start", "Capture", "Play the signal through the block and train a model of it", 80.0).fill(AMBER().alpha(0.18)).on_press(|s: &mut State| {
        let Some(setup) = s.capture_setup.take() else { return };
        if let Err(e) = s.start_capture(setup) {
            s.notice = Some(e);
        }
    });
    let close = fxkit::action("capture-close", "✕", "Don't capture", 30.0).on_press(|s: &mut State| s.capture_setup = None);
    let runs = setup.knobs.iter().map(|k| k.values.len().max(1)).product::<usize>().min(setup.passes.max(1));
    let total = (runs > 1).then(|| text(format!("{runs} settings · {:.0} min", runs as f32 * setup.secs / 60.0)).font(SMALL).color(FAINT()));
    Some(row().gap(8.0).center_y().scroll_x().scroll_edge_fade(24.0).child(text(format!("Capture {} as", setup.name.trim_end_matches(" capture"))).font(SMALL).color(TEXT_2())).child(gear).child(bass).child(size).child(length).child(di).children(di_clear).children(knobs).children(total).child(el().grow(1.0)).child(start).child(close))
}
