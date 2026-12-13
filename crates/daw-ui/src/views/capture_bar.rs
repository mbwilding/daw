//! The bar over the effect editor while a capture is set up or running: what to capture it as,
//! the knobs to sweep, then its progress.

use super::fx_kit::{self, picker, toggle};
use crate::app::State;
use crate::capture::{Gear, Setup, Size, Sweep};
use crate::theme::*;
use daw_core::TrackId;
use rune_ui::{El, PopupItem, PopupMenu, Tx, el, row, text};

const LENGTHS: [f32; 3] = [60.0, 120.0, 180.0];
const STEPS: usize = 5;
const LEVELS: [f32; 5] = [0.0, -6.0, -12.0, -18.0, -24.0];
const LEVEL_NAMES: [&str; 5] = ["Send 0 dB", "Send -6 dB", "Send -12 dB", "Send -18 dB", "Send -24 dB"];

impl State {
    /// Start setting up a capture of the block in `slot`.
    pub fn setup_capture(&mut self, owner: Option<TrackId>, slot: usize) {
        let Some(f) = self.chain(owner).get(slot) else { return };
        self.capture_setup = Some(Setup::new(owner, f.id, format!("{} capture", f.name)));
    }

    /// Start setting up a capture of real gear on a loop through the audio device, to play in
    /// the Amp in `slot`.
    pub fn setup_gear_capture(&mut self, owner: Option<TrackId>, slot: usize) {
        let Some(f) = self.chain(owner).get(slot) else { return };
        self.capture_setup = Some(Setup { hardware: Some(Default::default()), ..Setup::new(owner, f.id, "Gear capture".into()) });
    }
}

/// A knob of a built-in swept from its lowest to its highest in even steps.
pub fn sweep_of(b: &daw_core::Builtin, param: usize) -> Option<Sweep> {
    let p = b.params().get(param)?;
    let values = (0..STEPS).map(|i| p.denormalize(i as f32 / (STEPS - 1) as f32) as f64).collect();
    let start = (b.get(param).unwrap_or(p.default) - p.min) / (p.max - p.min).max(1e-9);
    use daw_core::fx::Unit;
    let (unit, k) = match p.unit {
        Unit::Db | Unit::DbTp => (Some("dB"), 1.0),
        Unit::Hz => (Some("Hz"), 1.0),
        Unit::Ms => (Some("ms"), 1.0),
        Unit::Secs => (Some("s"), 1.0),
        Unit::Percent => (Some("%"), 100.0),
        Unit::Ratio => (Some(":1"), 1.0),
        Unit::Semitones => (Some("st"), 1.0),
        Unit::Cents => (Some("ct"), 1.0),
        Unit::Times => (Some("×"), 1.0),
        Unit::Plain | Unit::Beats | Unit::Switch | Unit::Count => (None, 1.0),
    };
    let display = vec![(0.0, p.min * k), (1.0, p.max * k)];
    Some(Sweep { param: param as u32, name: p.name.to_string(), values, range: (p.min as f64, p.max as f64), start: start.clamp(0.0, 1.0), unit: unit.map(Into::into), display })
}

fn knob_menu(s: &mut State, i: usize, anchor: String, tx: &mut Tx) {
    let Some(setup) = &s.capture_setup else { return };
    let Some(b) = s.chain(setup.owner).iter().find(|f| f.id == setup.fx).and_then(|f| f.builtin) else {
        s.notice = Some("Sweep a plugin's knobs over MCP with the capture tool".into());
        return;
    };
    let menu = b.params().iter().enumerate().fold(PopupMenu::new().item(PopupItem::new("none", "No knob")).separator(), |m, (k, p)| m.item(PopupItem::new(k.to_string(), p.name)));
    tx.popup_menu(crate::keys::hint(&s.settings, menu), &anchor, move |s: &mut State, picked, _| {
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

fn edit_loop(s: &mut State, f: impl FnOnce(&mut crate::reamp::Loop)) {
    if let Some(l) = s.capture_setup.as_mut().and_then(|c| c.hardware.as_mut()) {
        f(l);
    }
}

/// A dropdown of a device's channels, `count` of them named from `what`, `at` chosen.
fn channel_pick(key: &str, what: &'static str, count: usize, at: usize, pick: impl Fn(&mut State, usize) + 'static) -> El {
    let label = fx_kit::intern(&format!("{what} {}", at + 1));
    fx_kit::dropdown(key, label, Some(TEAL()), move |_| PopupMenu::picker((0..count.max(1)).map(|i| (i.to_string(), format!("{what} {}", i + 1))), &at.to_string()), move |s, p| {
        if let Ok(i) = p.parse::<usize>() {
            pick(s, i);
        }
    })
}

/// Start the capture, or with `only_level` just the level check.
fn begin(s: &mut State, only_level: bool) {
    let Some(mut setup) = s.capture_setup.clone() else { return };
    if let Some(l) = setup.hardware.as_mut() {
        l.only_level = only_level;
    }
    match s.start_capture(setup) {
        Ok(()) if !only_level => s.capture_setup = None,
        Ok(()) => {}
        Err(e) => s.notice = Some(e),
    }
}

/// The bar, when a capture is set up or running.
pub fn bar(s: &State) -> Option<El> {
    if let Some(job) = &s.capture {
        let (done, what) = job.progress();
        let track = el().h(4.0).w(240.0).radius(2.0).fill(fg(0.08)).child(el().h_full().w(240.0 * done.clamp(0.0, 1.0)).radius(2.0).fill(AMBER()));
        let cancel = fx_kit::action("capture-cancel", "Cancel", "Stop the capture", 70.0).on_press(|s: &mut State| {
            if let Some(j) = &s.capture {
                j.cancel();
            }
        });
        return Some(row().gap(10.0).center_y().child(text(what).font(SMALL).color(TEXT_2())).child(track).child(el().grow(1.0)).child(cancel));
    }
    let setup = s.capture_setup.as_ref()?;
    if let Some(l) = &setup.hardware {
        return Some(gear_bar(s, setup, l));
    }
    let bass = toggle("capture-bass", if setup.bass { "Bass" } else { "Guitar" }, setup.bass, VIOLET(), "Play bass strings through it rather than guitar", |s: &mut State| edit(s, |c| c.bass = !c.bass));
    let size = picker("capture-size", &Size::ALL, Size::name, setup.size, Some(AMBER()), |s: &mut State, v| edit(s, |c| c.size = v));
    let length = LENGTHS.iter().position(|&l| l == setup.secs).unwrap_or(1);
    let length = fx_kit::choices("capture-length", &["1 minute", "2 minutes", "3 minutes"], length, None, |s: &mut State, i| edit(s, |c| c.secs = LENGTHS[i]));
    let di_label = match setup.di.len() {
        0 => "+ DI".to_string(),
        1 => "1 DI".to_string(),
        n => format!("{n} DIs"),
    };
    let di = fx_kit::action("capture-di", &di_label, "Add a recording of real playing, dry from the instrument, to play in place of the strings made here", 60.0).on_press_tx(|s: &mut State, tx: &mut Tx| pick_di(s, tx));
    let di_clear = (!setup.di.is_empty()).then(|| fx_kit::action("capture-di-clear", "✕", "Play strings made here instead", 30.0).on_press(|s: &mut State| edit(s, |c| c.di.clear())));
    let gear = picker("capture-gear", &Gear::ALL, Gear::name, setup.gear, None, |s: &mut State, v| edit(s, |c| c.gear = v));
    let knobs = (0..(setup.knobs.len() + 1).min(daw_core::fx::AMP_KNOBS)).map(|i| {
        let key = format!("capture-knob-{i}");
        let label = setup.knobs.get(i).map_or("+ Knob to sweep".to_string(), |k| format!("Sweep {}", k.name));
        let anchor = key.clone();
        fx_kit::action(&key, &label, "A knob the model learns to turn, captured at five settings", 130.0).on_press_tx(move |s: &mut State, tx: &mut Tx| knob_menu(s, i, anchor.clone(), tx))
    });
    let chain = toggle("capture-chain", "Whole chain", setup.chain, AMBER(), "Capture the chain from its start through this block as one model, as a full rig: pedals, amp and cab", |s: &mut State| edit(s, |c| c.chain = !c.chain));
    let start = fx_kit::action("capture-start", "Capture", "Play the signal through the block and train a model of it", 80.0).fill(AMBER().alpha(0.18)).on_press(|s: &mut State| begin(s, false));
    let close = fx_kit::action("capture-close", "✕", "Don't capture", 30.0).on_press(|s: &mut State| s.capture_setup = None);
    let runs = setup.knobs.iter().map(|k| k.values.len().max(1)).product::<usize>().min(setup.passes.max(1));
    let total = (runs > 1).then(|| text(format!("{runs} settings · {:.0} min", runs as f32 * setup.secs / 60.0)).font(SMALL).color(FAINT()));
    Some(crate::kit::scroll_bar_x(row().gap(8.0).center_y().scroll_x().scroll_edge_fade(24.0).child(text(format!("Capture {} as", setup.name.trim_end_matches(" capture"))).font(SMALL).color(TEXT_2())).child(gear).child(chain).child(bass).child(size).child(length).child(di).children(di_clear).children(knobs).children(total).child(el().grow(1.0)).child(start).child(close)))
}

/// The bar setting up a capture of real gear on a loop: the channels it's patched between, the
/// level sent, a level check, and what to capture it as.
fn gear_bar(s: &State, setup: &Setup, l: &crate::reamp::Loop) -> El {
    let outs = s.engine.as_ref().map_or(2, |e| e.info().channels as usize);
    let ins = s.engine.as_ref().and_then(|e| e.info().input.as_ref()).map_or(2, |i| i.channels as usize);
    let output = channel_pick("capture-out", "Out", outs, l.output, |s, i| edit_loop(s, |l| l.output = i)).help("The output that feeds the gear, through a reamp box for an amp's input");
    let input = channel_pick("capture-in", "In", ins, l.input, |s, i| edit_loop(s, |l| l.input = i)).help("The input the gear's output comes back on");
    let at = LEVELS.iter().position(|&v| v == l.level_db).unwrap_or(0);
    let level = fx_kit::choices("capture-level", &LEVEL_NAMES, at, None, |s: &mut State, i| edit_loop(s, |l| l.level_db = LEVELS[i]));
    let check = fx_kit::action("capture-check", "Check level", "Play a test tone through the gear and show the level that comes back", 100.0).on_press(|s: &mut State| begin(s, true));
    let heard = s.capture_level.map(|l| text(crate::reamp::describe(&l)).font(SMALL).color(match l.verdict {
        daw_dsp::capture::Verdict::Good => TEXT_2(),
        _ => AMBER_TEXT(),
    }));
    let gear = picker("capture-gear", &Gear::ALL, Gear::name, setup.gear, None, |s: &mut State, v| edit(s, |c| c.gear = v));
    let size = picker("capture-size", &Size::ALL, Size::name, setup.size, Some(AMBER()), |s: &mut State, v| edit(s, |c| c.size = v));
    let start = fx_kit::action("capture-start", "Capture", "Check the level, time the loop, play the signal through the gear and train a model of it", 80.0).fill(AMBER().alpha(0.18)).on_press(|s: &mut State| begin(s, false));
    let close = fx_kit::action("capture-close", "\u{2715}", "Don't capture", 30.0).on_press(|s: &mut State| s.capture_setup = None);
    crate::kit::scroll_bar_x(row().gap(8.0).center_y().scroll_x().scroll_edge_fade(24.0).child(text("Capture gear on").font(SMALL).color(TEXT_2())).child(output).child(input).child(level).child(check).children(heard).child(gear).child(size).child(el().grow(1.0)).child(start).child(close))
}
