//! The amp sim's editors. The amp shows the capture it plays and its tone stack's curve: drag
//! up and down to drive it. The cab shows its response with the mic over it: drag the mic
//! across the speaker and back from it.

use super::fx_kit::{self, ModDrops, bar, change, controls, editor, grab, knob_group, picker, read, toggle, well};
use crate::app::State;
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::fx::{Amp, Builtin, Cab, Mic, Speaker};
use daw_core::{Edit, TrackId};
use daw_engine::models::About;
use rune_ui::{Cursor, Drag, El, LineCap, Path, Shape, Tx, canvas, col, el, memo, text};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};

const LOW: f32 = 20.0;
const HIGH: f32 = 20_000.0;
const POINTS: usize = 160;

thread_local! {
    static ABOUT: RefCell<HashMap<PathBuf, Result<About, String>>> = RefCell::new(HashMap::new());
}

/// What a model file says about itself, read once.
pub fn about(path: &FsPath) -> Result<About, String> {
    ABOUT.with(|a| a.borrow_mut().entry(path.to_path_buf()).or_insert_with(|| daw_engine::models::about(path)).clone())
}

/// Read `path` again next time, after it's been written.
pub fn forget(path: &FsPath) {
    daw_engine::models::forget(path);
    ABOUT.with(|a| a.borrow_mut().remove(path));
}

/// The first of the Amp's parameters that are its capture's knobs.
pub const KNOB_PARAM: usize = 9;

/// The capture's knob behind parameter `param` of the Amp in `slot`.
pub fn capture_knob(slot: &daw_core::FxSlot, param: usize) -> Option<daw_engine::models::KnobAbout> {
    if !matches!(slot.builtin, Some(Builtin::Amp(_))) {
        return None;
    }
    let k = param.checked_sub(KNOB_PARAM)?;
    about(slot.model.as_deref()?).ok()?.knobs.into_iter().nth(k)
}

/// What model the amp in `slot` plays says about itself.
pub fn about_slot(s: &State, owner: Option<TrackId>, slot: usize) -> Option<About> {
    s.chain(owner).get(slot)?.model.as_deref().and_then(|p| about(p).ok())
}

fn freq_at(t: f32) -> f32 {
    LOW * (HIGH / LOW).powf(t)
}

fn file_name(p: &FsPath) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A curve of `db(f)` across the display, ±`range` dB about the middle.
fn curve(db: impl Fn(f32) -> f32, [w, h]: [f32; 2], range: f32, color: rune_ui::Color) -> Shape {
    let points: Vec<[f32; 2]> = (0..POINTS).map(|i| {
        let t = i as f32 / (POINTS - 1) as f32;
        [t * w, h / 2.0 - db(freq_at(t)).clamp(-range, range) / range * (h / 2.0 - 8.0)]
    }).collect();
    let mut fill = points.clone();
    fill.extend([[w, h], [0.0, h]]);
    let path = points.iter().skip(1).fold(Path::new().move_to(points[0]), |p, q| p.line_to(*q));
    let mut sh = Shape::new().view_box(w, h).rect([0.0, h / 2.0, w, 1.0], fg(0.08));
    for hz in [100.0f32, 1000.0, 10_000.0] {
        let x = (hz / LOW).ln() / (HIGH / LOW).ln() * w;
        sh = sh.rect([x, 0.0, 1.0, h], fg(0.05));
    }
    sh.fill(fill, color.alpha(0.08)).stroke_path(&path, 2.0, LineCap::Round, color)
}

impl State {
    /// Play the capture in `path` through the amp in `slot`, its knobs where the file says
    /// they start. One undo step.
    pub fn set_amp_model(&mut self, owner: Option<TrackId>, slot: usize, path: &FsPath) -> Result<(), String> {
        self.put_amp_model(owner, slot, path, true)?;
        self.notice = Some(format!("Playing {}", file_name(path)));
        Ok(())
    }

    /// Point the amp in `slot` at `path`, and with `fresh` take its name and knob starts, and
    /// bypass the cabs after it when the capture has its cab in it.
    pub fn put_amp_model(&mut self, owner: Option<TrackId>, slot: usize, path: &FsPath, fresh: bool) -> Result<(), String> {
        if read::<Amp>(self, owner, slot).is_none() {
            return Err("that slot isn't an amp".into());
        }
        let info = daw_engine::models::about(path)?;
        ABOUT.with(|a| a.borrow_mut().insert(path.to_path_buf(), Ok(info.clone())));
        let mut fx = self.chain(owner).to_vec();
        fx[slot].model = Some(path.to_path_buf());
        if fresh {
            if let Some(name) = info.name.clone().filter(|n| !n.trim().is_empty()) {
                fx[slot].name = name;
            }
            if let Some(Builtin::Amp(a)) = &mut fx[slot].builtin {
                for (k, knob) in a.knobs.iter_mut().zip(&info.knobs) {
                    *k = knob.start;
                }
            }
            if info.cab {
                for f in fx[slot + 1..].iter_mut().filter(|f| matches!(f.builtin, Some(Builtin::Cab(_)))) {
                    f.bypass = true;
                }
            }
        }
        self.try_edit("Load capture", Edit::SetFx { owner, fx }).map_err(|e| e.to_string())
    }

    /// Play the cab in `slot` through the impulse response in `path`, or make its own with `None`.
    pub fn set_cab_impulse(&mut self, owner: Option<TrackId>, slot: usize, path: Option<&FsPath>) -> Result<(), String> {
        if read::<Cab>(self, owner, slot).is_none() {
            return Err("that slot isn't a cab".into());
        }
        if let Some(p) = path.filter(|p| !p.is_file() && daw_media::impulses::name(p).is_none()) {
            return Err(format!("{} isn't a file", p.display()));
        }
        let mut fx = self.chain(owner).to_vec();
        fx[slot].impulse = path.map(FsPath::to_path_buf);
        self.try_edit(if path.is_some() { "Load cab IR" } else { "Built-in cab" }, Edit::SetFx { owner, fx }).map_err(|e| e.to_string())
    }
}

/// A menu of files built into the app, showing `label`, ticking `chosen` and playing the one picked.
fn built_ins(key: &str, label: &'static str, chosen: Option<&'static str>, color: rune_ui::Color, names: fn() -> Vec<&'static str>, play: impl Fn(&mut State, &str) -> Result<(), String> + 'static) -> El {
    fx_kit::dropdown(key, label, Some(color), move |_| rune_ui::PopupMenu::picker(names().into_iter().map(|n| (n.to_string(), n.to_string())), chosen.unwrap_or("")), move |s: &mut State, name| {
        if let Err(e) = play(s, name) {
            s.notice = Some(e);
        }
    })
}

fn pick_model(s: &mut State, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let options = rune_ui::FileDialogOptions { title: "Neural capture".into(), directory: s.browser.dir.clone(), ..Default::default() }.filter("NAM model", &["nam"]);
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = s.set_amp_model(owner, slot, &path)
        {
            s.notice = Some(e);
        }
    });
}

fn pick_ir(s: &mut State, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    let options = s.audio_file_options("Cab impulse response");
    tx.open_file(options, move |s: &mut State, r, _| {
        if let Some(path) = s.chosen(r)
            && let Err(e) = s.set_cab_impulse(owner, slot, Some(&path))
        {
            s.notice = Some(e);
        }
    });
}

fn hit_amp(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn drive(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [_, h]: [f32; 2], _: bool) {
    let Builtin::Amp(a) = b else { return };
    let t = (1.0 - (from[1] + by[1]) / h.max(1.0)).clamp(0.0, 1.0);
    a.input_db = (-24.0 + 48.0 * t).round();
}

const AMP_HINT: &str = "Drag up and down to drive the capture · load any NAM model (.nam) of an amp or pedal";

pub fn amp_view(s: &State, owner: Option<TrackId>, slot: usize, a: &Amp) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = fx_kit::display_h(s);
    let path = s.chain(owner).get(slot).and_then(|f| f.model.clone());
    let info = path.as_deref().map(about);
    let shape = memo("amp-curve", (w as i32, h as i32, a.depth_db.to_bits(), a.bass_db.to_bits(), a.mid_db.to_bits(), a.treble_db.to_bits(), a.presence_db.to_bits()), || canvas(curve(|f| daw_dsp::amp_tone(a, f), [w, h], 15.0, AMBER())).absolute(0.0, 0.0).size(w, h));
    let lines: Vec<(String, rune_ui::Color)> = match (&path, &info) {
        (None, _) => vec![("No capture loaded".into(), TEXT_2()), ("Load a NAM model of an amp or pedal: your own captures, or any from the NAM community".into(), FAINT())],
        (Some(p), Some(Err(e))) => vec![(file_name(p), TEXT_2()), (e.clone(), AMBER_TEXT())],
        (Some(p), Some(Ok(i))) => {
            let mut v = vec![(i.name.clone().unwrap_or_else(|| file_name(p)), TEXT())];
            let gear = [i.kind.clone().unwrap_or_default(), i.gear.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
            if !gear.is_empty() {
                v.push((gear, TEXT_2()));
            }
            let mut facts = Vec::new();
            if let Some(by) = &i.by {
                facts.push(format!("by {by}"));
            }
            if let Some(r) = i.rate {
                facts.push(format!("{:.1} kHz", r / 1000.0));
            }
            if !i.knobs.is_empty() {
                facts.push(format!("{} knobs", i.knobs.len()));
            }
            if i.slimmable {
                facts.push("slimmable".into());
            }
            if i.cab {
                facts.push("cab included".into());
            }
            v.push((facts.join(" · "), FAINT()));
            v
        }
        (Some(p), None) => vec![(file_name(p), TEXT_2())],
    };
    let face = col().absolute(16.0, 14.0).gap(3.0).children(lines.into_iter().enumerate().map(|(k, (t, c))| text(t).font(if k == 0 { NAME } else { SMALL }).color(c)));
    let drive_tag = fx_kit::tag(format!("Drive {:+.0} dB", a.input_db), AMBER_TEXT(), w - 120.0, 8.0);
    let library = super::model_library::view(s, owner, slot, h);
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .child(shape)
        .child(face)
        .child(drive_tag)
        .help(AMP_HINT)
        .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::ResizeNs })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drive", hit_amp, drive))
        .mod_drops(owner, slot, |b, _, _| fx_kit::param_named(b, "Input"));
    let shown = library.unwrap_or(shown);
    let open = s.models.open == Some((owner, slot));
    let browse = toggle(&format!("amp-library-{slot}"), "Library", open, AMBER(), "Browse the captures built in, your own and the NAM files in your folders, by gear, with search", move |s: &mut State| s.toggle_library(owner, slot));
    let load = fx_kit::action(&format!("amp-load-{slot}"), "Load capture…", "Choose a NAM model (.nam) to play", 120.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_model(s, tx, owner, slot));
    let norm = toggle(&format!("amp-norm-{slot}"), "Normalise", a.normalise, AMBER(), "Bring the capture to a common loudness, from what its file says it plays at", move |s: &mut State| change::<Amp>(s, owner, slot, "Normalise", Gesture::Step, |a| a.normalise = !a.normalise));
    let b = Builtin::Amp(*a);
    let ok = info.as_ref().and_then(|i| i.as_ref().ok());
    let slim = ok.is_some_and(|i| i.slimmable);
    let mut cards = vec![knob_group("Drive", owner, slot, &b, [0, 7]), knob_group("Tone", owner, slot, &b, [6, 2, 3, 4, 5])];
    if let Some(i) = ok.filter(|i| !i.knobs.is_empty()) {
        let dials = i.knobs.iter().take(daw_core::fx::AMP_KNOBS).enumerate().map(|(k, knob)| fx_kit::shown_dial(owner, slot, &b, KNOB_PARAM + k, TEAL(), fx_kit::intern(&knob.name), Some(&|v| knob.text(v))));
        cards.push(fx_kit::group("Capture", dials.collect::<Vec<_>>()));
    }
    if slim {
        cards.push(knob_group("Model", owner, slot, &b, [8]));
    }
    cards.push(knob_group("Output", owner, slot, &b, [1]));
    let name = path.is_some().then(|| {
        let key = format!("amp-name-{slot}");
        let anchor = key.clone();
        fx_kit::action(&key, "Name…", "Name the model or its knobs, kept in its file (a copy in your library if it came from elsewhere)", 70.0).on_press_tx(move |s: &mut State, tx: &mut Tx| super::amp_model::naming_menu(s, owner, slot, &anchor, tx))
    });
    let chosen = path.as_deref().and_then(daw_media::models::name);
    let label = chosen.unwrap_or(if path.is_some() { "Your capture" } else { "Built-in captures" });
    let models = built_ins(&format!("amp-model-{slot}"), label, chosen, AMBER(), || daw_media::models::names().collect(), move |s, name| s.set_amp_model(owner, slot, &daw_media::models::key(name))).help("Play one of the captures built into the app");
    let capture = fx_kit::action(&format!("amp-gear-{slot}"), "Capture gear…", "Capture real gear patched between an output and an input of the audio device, to play here", 120.0).on_press(move |s: &mut State| s.setup_gear_capture(owner, slot));
    let left = [models, browse, load, norm].into_iter().chain(name).chain(super::amp_model::naming(s, owner, slot)).chain([capture]);
    editor(s, owner, slot, shown, bar(left, []), controls(cards))
}

/// The speaker's front as the mic sees it: the mic moves from the dust cap (0) to the cone's
/// edge (1) across it, and back from the grille as it's dragged down.
fn speaker_face(c: &Cab, side: f32) -> Shape {
    let (cx, cy, r) = (side / 2.0, side / 2.0, side / 2.0 - 14.0);
    let ring = |k: f32| Path::new().polygon((0..72).map(|i| {
        let a = i as f32 / 72.0 * std::f32::consts::TAU;
        [cx + k * r * a.cos(), cy + k * r * a.sin()]
    }).collect::<Vec<_>>()).close();
    let mut sh = Shape::new().view_box(side, side).fill_path(&ring(1.0), fg(0.05)).stroke_path(&ring(1.0), 2.0, LineCap::Round, fg(0.18)).stroke_path(&ring(0.86), 1.0, LineCap::Round, fg(0.12));
    for k in [0.6, 0.42] {
        sh = sh.stroke_path(&ring(k), 1.0, LineCap::Round, fg(0.06));
    }
    sh = sh.fill_path(&ring(0.2), fg(0.1)).stroke_path(&ring(0.2), 1.0, LineCap::Round, fg(0.2));
    let x = cx + c.position * r;
    let back = (c.distance / 30.0).clamp(0.0, 1.0);
    let dot = 9.0 - 4.0 * back;
    let tilt = c.angle.to_radians();
    sh.line([x, cy], [x + tilt.sin() * 24.0, cy + tilt.cos() * 24.0], 3.0, LineCap::Round, TEAL().alpha(0.5)).fill_path(&Path::new().polygon((0..24).map(|i| {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        [x + dot * a.cos(), cy + dot * a.sin()]
    }).collect::<Vec<_>>()).close(), TEAL().alpha(0.35 + 0.5 * (1.0 - back)))
}

fn hit_mic(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn move_mic(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [w, _]: [f32; 2], fine: bool) {
    let Builtin::Cab(c) = b else { return };
    let r = w / 2.0 - 14.0;
    c.position = ((from[0] + by[0] - w / 2.0) / r.max(1.0)).clamp(0.0, 1.0);
    c.distance = (c.distance + by[1] * if fine { 0.05 } else { 0.25 }).clamp(0.0, 100.0);
}

const CAB_HINT: &str = "Drag the mic from the dust cap to the cone's edge, and down to move it back from the grille · or load an impulse response file";

pub fn cab_view(s: &State, owner: Option<TrackId>, slot: usize, c: &Cab) -> El {
    let [w, _] = s.lives.fx_size.get();
    let h = fx_kit::display_h(s);
    let file = s.chain(owner).get(slot).and_then(|f| f.impulse.clone());
    let made = file.is_none();
    let side = h;
    let plot = (w - side).max(1.0);
    let shape = made.then(|| {
        let cab = *c;
        memo("cab-curve", (plot as i32, h as i32, c.shaping()), move || canvas(curve(|f| daw_dsp::cab_response(&cab, f) - daw_dsp::cab_response(&cab, 1000.0), [plot, h], 30.0, TEAL())).absolute(side, 0.0).size(plot, h))
    });
    let face = made.then(|| {
        let cab = *c;
        let face = memo("cab-face", (side as i32, cab.position.to_bits(), cab.distance.to_bits(), cab.angle.to_bits()), move || canvas(speaker_face(&cab, side)).absolute(0.0, 0.0).size(side, side));
        el().key("cab-speaker")
            .absolute(0.0, 0.0)
            .size(side, side)
            .child(face)
            .child(fx_kit::tag(format!("{:.0} cm · {:.0}°", c.distance, c.angle), TEAL(), 6.0, side - 22.0))
            .help(CAB_HINT)
            .cursor(if s.fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if read::<Cab>(s, owner, slot).is_some() {
                    grab(s, d, tx, owner, slot, "Move mic", hit_mic, move_mic)
                }
            })
    });
    let caption = match &file {
        Some(p) => daw_media::impulses::name(p).map_or_else(|| file_name(p), str::to_string),
        None => format!("{} · {} · {} back", c.speaker.name(), c.mic.name(), if c.closed { "closed" } else { "open" }),
    };
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .children(shape)
        .children(face)
        .child(fx_kit::tag(caption, TEXT_2(), if made { side + 6.0 } else { 6.0 }, 5.0))
        .mod_drops(owner, slot, |b, _, _| fx_kit::param_named(b, "Position"));
    let speaker = picker(&format!("cab-speaker-{slot}"), &Speaker::ALL, Speaker::name, c.speaker, Some(TEAL()), move |s: &mut State, v| change::<Cab>(s, owner, slot, "Speaker", Gesture::Step, |c| c.speaker = v));
    let mic_pick = picker(&format!("cab-mic-{slot}"), &Mic::ALL, Mic::name, c.mic, None, move |s: &mut State, v| change::<Cab>(s, owner, slot, "Mic", Gesture::Step, |c| c.mic = v));
    let closed = toggle(&format!("cab-closed-{slot}"), "Closed back", c.closed, TEAL(), "A closed back: tighter lows with a thump; open, looser and airier", move |s: &mut State| change::<Cab>(s, owner, slot, "Closed back", Gesture::Step, |c| c.closed = !c.closed));
    let load = fx_kit::action(&format!("cab-load-{slot}"), "Load IR…", "Play an impulse response file in place of the cab made here", 96.0).on_press_tx(move |s: &mut State, tx: &mut Tx| pick_ir(s, tx, owner, slot));
    let ir = file.as_deref().and_then(daw_media::impulses::name);
    let label = ir.unwrap_or(if file.is_some() { "Your IR" } else { "Built-in IRs" });
    let irs = built_ins(&format!("cab-ir-{slot}"), label, ir, TEAL(), || daw_media::impulses::names().collect(), move |s, name| s.set_cab_impulse(owner, slot, Some(&daw_media::impulses::key(name)))).help("Play one of the impulse responses built into the app");
    let built_in = (!made).then(|| {
        fx_kit::action(&format!("cab-made-{slot}"), "Make it here", "Drop the file and make the cab from its speaker, back and mic", 110.0).on_press(move |s: &mut State| {
            if let Err(e) = s.set_cab_impulse(owner, slot, None) {
                s.notice = Some(e);
            }
        })
    });
    let b = Builtin::Cab(*c);
    let cards = if made {
        controls([knob_group("Mic", owner, slot, &b, [0, 1, 2]), knob_group("Cab", owner, slot, &b, [4, 3]), knob_group("Cuts", owner, slot, &b, [5, 6]), knob_group("Output", owner, slot, &b, [7, 8])])
    } else {
        controls([knob_group("Cuts", owner, slot, &b, [5, 6]), knob_group("Output", owner, slot, &b, [7, 8])])
    };
    let left: Vec<El> = if made { vec![speaker, mic_pick, closed, irs, load] } else { [irs, load].into_iter().chain(built_in).collect() };
    editor(s, owner, slot, shown, bar(left, []), cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amp_without_a_model_says_so_and_a_cab_loads_and_drops_its_file_in_single_steps() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        assert!(s.set_amp_model(id, 1, FsPath::new("nope.nam")).is_err(), "only an amp takes a model");
        let ir = std::env::temp_dir().join(format!("daw-cab-{}.wav", std::process::id()));
        daw_media::write_wav(&ir, 48_000, &[1.0, 1.0, 0.5, 0.5, 0.25, 0.25], daw_media::WavFormat::Float32).unwrap();
        s.set_cab_impulse(id, 1, Some(&ir)).unwrap();
        assert_eq!(s.chain(id)[1].impulse.as_deref(), Some(ir.as_path()));
        s.set_cab_impulse(id, 1, None).unwrap();
        assert!(s.chain(id)[1].impulse.is_none());
        s.undo();
        assert!(s.chain(id)[1].impulse.is_some());
        let _ = std::fs::remove_file(ir);
    }

    #[test]
    fn a_full_rig_capture_bypasses_the_cab_after_its_amp() {
        let dir = std::env::temp_dir().join(format!("daw-rig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = daw_engine::models::read(&daw_media::models::key("Plumes"), None).unwrap();
        let rig = dir.join("Rig.nam");
        std::fs::write(&rig, daw_dsp::nam::rewrite_metadata(&text, |m| m.gear_type = Some("amp_cab".into())).unwrap()).unwrap();
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        s.add_fx(id, "Cab");
        s.set_amp_model(id, 0, &daw_media::models::key("Plumes")).unwrap();
        assert!(!s.chain(id)[1].bypass, "a pedal's capture leaves the cab playing");
        s.set_amp_model(id, 0, &rig).unwrap();
        assert!(about_slot(&s, id, 0).unwrap().cab);
        assert!(s.chain(id)[1].bypass, "the cab is baked in, so the one after it is bypassed");
        s.undo();
        assert!(!s.chain(id)[1].bypass, "in the same undo step");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_capture_knob_reads_in_its_units_in_the_amp_and_its_automation() {
        let dir = std::env::temp_dir().join(format!("daw-units-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = daw_engine::models::read(&daw_media::models::key("Plumes"), None).unwrap();
        let path = dir.join("Units.nam");
        std::fs::write(&path, daw_dsp::nam::rewrite_metadata(&text, |m| {
            m.knobs[0].unit = Some("dB".into());
            m.knobs[0].display = vec![(0.0, -12.0), (1.0, 24.0)];
        }).unwrap()).unwrap();
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id;
        s.add_fx(Some(id), "Amp");
        s.set_amp_model(Some(id), 0, &path).unwrap();
        let slot = s.chain(Some(id))[0].clone();
        let knob = capture_knob(&slot, KNOB_PARAM).unwrap();
        assert_eq!(knob.text(0.5), "+6.0 dB");
        assert!(capture_knob(&slot, 2).is_none(), "the tone stack keeps its own readings");
        let lane = daw_core::automation::Lane { target: daw_core::automation::Target::Param { fx: slot.id, param: KNOB_PARAM as u32 }, curve: daw_core::curve::Curve::new(Vec::new()), off: false, items: Vec::new(), normalised: false };
        let mut lanes = s.project.track(id).unwrap().automation.clone();
        lanes.push(lane);
        let i = lanes.len() - 1;
        s.set_automation(id, lanes);
        assert_eq!(s.auto_text(crate::views::curve::LaneId::Auto(Some(id), i), 0.25), "-3.0 dB");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_built_in_capture_plays_with_its_knobs_and_is_never_sent_as_a_file() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Amp");
        let key = daw_media::models::key("Granophyre");
        s.set_amp_model(id, 0, &key).unwrap();
        let info = about_slot(&s, id, 0).unwrap();
        assert_eq!(info.knobs.len(), 8);
        assert_eq!(s.chain(id)[0].name, "Granophyre");
        assert!(daw_engine::models::load(&key).is_some());
        let mut slot = s.chain(id)[0].clone();
        let mut seen = 0;
        daw_core::paths::slot_files_mut(&mut slot, &mut |_| seen += 1);
        assert_eq!(seen, 0, "every copy of the app has it");
    }
}
