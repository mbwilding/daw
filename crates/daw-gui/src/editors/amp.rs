//! The amp sim's editors. The amp shows the capture it plays and its tone stack's curve: drag
//! up and down to drive it. The cab shows its response with the mic over it: drag the mic
//! across the speaker and back from it.

use super::convolution::file_name;
use crate::fx_host::{CaptureTools, FxHost};
use crate::fx_kit::{self, ModDrops, bar, change, controls, editor, grab, knob_group, picker, read, toggle, well};
use crate::kit::Gesture;
use crate::theme::*;
use daw_core::TrackId;
use daw_core::fx::{Amp, Builtin, Cab, Mic, Speaker};
use rune_ui::{Cursor, Drag, El, LineCap, Path, Shape, Tx, canvas, col, el, text};

const LOW: f32 = 20.0;
const HIGH: f32 = 20_000.0;
const POINTS: usize = 160;

/// The first of the Amp's parameters that are its capture's knobs.
pub const KNOB_PARAM: usize = 9;

fn freq_at(t: f32) -> f32 {
    LOW * (HIGH / LOW).powf(t)
}

/// A curve of `db(f)` across the display, ±`range` dB about the middle.
fn curve(db: impl Fn(f32) -> f32, [w, h]: [f32; 2], range: f32, color: rune_ui::Color) -> Shape {
    let color = graph_accent(color);
    let points: Vec<[f32; 2]> = (0..POINTS)
        .map(|i| {
            let t = i as f32 / (POINTS - 1) as f32;
            [t * w, h / 2.0 - db(freq_at(t)).clamp(-range, range) / range * (h / 2.0 - 8.0)]
        })
        .collect();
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

fn hit_amp(_: &Builtin, _: [f32; 2], _: [f32; 2]) -> Option<u8> {
    Some(0)
}

fn drive(b: &mut Builtin, _: u8, from: [f32; 2], by: [f32; 2], [_, h]: [f32; 2], _: bool) {
    let Builtin::Amp(a) = b else { return };
    let t = (1.0 - (from[1] + by[1]) / h.max(1.0)).clamp(0.0, 1.0);
    a.input_db = (-24.0 + 48.0 * t).round();
}

const AMP_HINT: &str = "Drag up and down to drive the capture · load any NAM model (.nam) of an amp or pedal";

pub fn amp_view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, a: &Amp) -> El {
    let [w, _] = s.ui().fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let path = s.fx_file(owner, slot);
    let info = path.map(|p| s.about_capture(p));
    let shape = memo("amp-curve", (w as i32, h as i32, a.depth_db.to_bits(), a.bass_db.to_bits(), a.mid_db.to_bits(), a.treble_db.to_bits(), a.presence_db.to_bits()), || canvas(curve(|f| daw_dsp::amp_tone(a, f), [w, h], 15.0, AMBER())).absolute(0.0, 0.0).size(w, h));
    let tools = s.capture_tools(owner, slot, h);
    let lines: Vec<(String, rune_ui::Color)> = match (path, &info) {
        (None, _) if tools.is_some() || s.opens_files() => vec![("No capture loaded".into(), TEXT_2()), ("Load a NAM model of an amp or pedal".into(), FAINT())],
        (None, _) => vec![("No capture loaded".into(), TEXT_2()), ("This host cannot open model files".into(), FAINT())],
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
    let face = col().absolute(16.0, 14.0).gap(3.0).children(lines.into_iter().enumerate().map(|(k, (t, c))| text(t).font(if k == 0 { NAME } else { SMALL }).color(accent_text(c))));
    let drive_tag = fx_kit::tag(format!("Drive {:+.0} dB", a.input_db), AMBER_TEXT(), w - 120.0, 8.0);
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .child(shape)
        .child(face)
        .child(drive_tag)
        .help(AMP_HINT)
        .cursor(if s.ui().fx_grab.is_some() { Cursor::Grabbing } else { Cursor::ResizeNs })
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| grab(s, d, tx, owner, slot, "Drive", hit_amp, drive))
        .mod_drops::<S>(owner, slot, |b, _, _| fx_kit::param_named(b, "Input"));
    let norm = toggle(&format!("amp-norm-{slot}"), "Normalize", a.normalize, AMBER(), "Bring the capture to a common loudness, from what its file says it plays at", move |s: &mut S| change::<Amp>(s, owner, slot, "Normalize", Gesture::Step, |a| a.normalize = !a.normalize));
    let b = Builtin::Amp(*a);
    let ok = info.as_ref().and_then(|i| i.as_ref().ok());
    let slim = ok.is_some_and(|i| i.slimmable);
    let mut cards = vec![knob_group::<S>("Drive", owner, slot, &b, [0, 7]), knob_group::<S>("Tone", owner, slot, &b, [6, 2, 3, 4, 5])];
    if let Some(i) = ok.filter(|i| !i.knobs.is_empty()) {
        let dials = i.knobs.iter().take(daw_core::fx::AMP_KNOBS).enumerate().map(|(k, knob)| fx_kit::shown_dial::<S>(owner, slot, &b, KNOB_PARAM + k, TEAL(), fx_kit::intern(&knob.name), Some(&|v| knob.text(v))));
        cards.push(fx_kit::group("Capture", dials.collect::<Vec<_>>()));
    }
    if slim {
        cards.push(knob_group::<S>("Model", owner, slot, &b, [8]));
    }
    cards.push(knob_group::<S>("Output", owner, slot, &b, [1]));
    // Keep the same command and focus key when its position changes.
    let center_load = path.is_none() && h >= 170. && w >= 320.;
    let (shown, left): (El, Vec<El>) = match tools {
        Some(CaptureTools { library: None, browse, load, more }) if center_load => {
            let display = well("fx-display", h).grow(1.).min_w(0.).center().child(col().gap(10.).center()
                .child(text("Load an amp or pedal capture").font(NAME).color(TEXT()))
                .child(text("Choose a NAM file or browse your library").font(SMALL).color(TEXT_2()))
                .child(load));
            (display, [browse, norm].into_iter().chain(more).collect())
        }
        Some(CaptureTools { library, browse, load, more }) => (library.unwrap_or(shown), [browse, load, norm].into_iter().chain(more).collect()),
        None if s.opens_files() => {
            let load = fx_kit::action(&format!("amp-load-{slot}"), "Load capture…", "Choose a NAM model (.nam) to play", 120.0)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    s.pick_fx_file(tx, "Neural capture", "NAM model", &["nam"], move |s, path| s.set_fx_file(owner, slot, Some(path)));
                });
            (shown, vec![load, norm])
        }
        None => (shown, vec![norm]),
    };
    editor(s, owner, slot, shown, bar(left, []), controls(cards))
}

/// The speaker's front as the mic sees it: the mic moves from the dust cap (0) to the cone's
/// edge (1) across it, and back from the grille as it's dragged down.
fn speaker_face(c: &Cab, side: f32) -> Shape {
    let (cx, cy, r) = (side / 2.0, side / 2.0, side / 2.0 - 14.0);
    let ring = |k: f32| {
        Path::new()
            .polygon(
                (0..72)
                    .map(|i| {
                        let a = i as f32 / 72.0 * std::f32::consts::TAU;
                        [cx + k * r * a.cos(), cy + k * r * a.sin()]
                    })
                    .collect::<Vec<_>>(),
            )
            .close()
    };
    let mut sh = Shape::new().view_box(side, side).fill_path(&ring(1.0), fg(0.05)).stroke_path(&ring(1.0), 2.0, LineCap::Round, fg(0.18)).stroke_path(&ring(0.86), 1.0, LineCap::Round, fg(0.12));
    for k in [0.6, 0.42] {
        sh = sh.stroke_path(&ring(k), 1.0, LineCap::Round, fg(0.06));
    }
    sh = sh.fill_path(&ring(0.2), fg(0.1)).stroke_path(&ring(0.2), 1.0, LineCap::Round, fg(0.2));
    let x = cx + c.position * r;
    let back = (c.distance / 30.0).clamp(0.0, 1.0);
    let dot = 9.0 - 4.0 * back;
    let tilt = c.angle.to_radians();
    sh.line([x, cy], [x + tilt.sin() * 24.0, cy + tilt.cos() * 24.0], 3.0, LineCap::Round, TEAL().alpha(0.5)).fill_path(
        &Path::new()
            .polygon(
                (0..24)
                    .map(|i| {
                        let a = i as f32 / 24.0 * std::f32::consts::TAU;
                        [x + dot * a.cos(), cy + dot * a.sin()]
                    })
                    .collect::<Vec<_>>(),
            )
            .close(),
        TEAL().alpha(0.35 + 0.5 * (1.0 - back)),
    )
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

fn pick_ir<S: FxHost>(s: &mut S, tx: &mut Tx, owner: Option<TrackId>, slot: usize) {
    s.pick_audio(tx, "Cab impulse response", move |s: &mut S, path| s.set_fx_file(owner, slot, Some(path)));
}

pub fn cab_view<S: FxHost>(s: &S, owner: Option<TrackId>, slot: usize, c: &Cab) -> El {
    let [w, _] = s.ui().fx_lives.size.get();
    let h = fx_kit::display_h(s);
    let file = s.fx_file(owner, slot);
    let made = file.is_none() && c.synthetic;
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
            .cursor(if s.ui().fx_grab.is_some() { Cursor::Grabbing } else { Cursor::Grab })
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                if read::<Cab>(s, owner, slot).is_some() {
                    grab(s, d, tx, owner, slot, "Move mic", hit_mic, move_mic)
                }
            })
    });
    let caption = match file {
        Some(p) if daw_core::builtin::is_builtin(p) => format!("Missing IR · {}", file_name(p)),
        Some(p) => file_name(p),
        None if !made => "No IR loaded · Load an IR or enable Synthetic".into(),
        None => format!("{} · {} · {} back", c.speaker.name(), c.mic.name(), if c.closed { "closed" } else { "open" }),
    };
    let shown = well("fx-display", h)
        .grow(1.0)
        .min_w(0.0)
        .children(shape)
        .children(face)
        .child(fx_kit::tag(caption, TEXT_2(), if made { side + 6.0 } else { 6.0 }, 5.0))
        .mod_drops::<S>(owner, slot, |b, _, _| fx_kit::param_named(b, "Position"));
    let speaker = picker(&format!("cab-speaker-{slot}"), &Speaker::ALL, Speaker::name, c.speaker, Some(TEAL()), move |s: &mut S, v| change::<Cab>(s, owner, slot, "Speaker", Gesture::Step, |c| c.speaker = v));
    let mic_pick = picker(&format!("cab-mic-{slot}"), &Mic::ALL, Mic::name, c.mic, None, move |s: &mut S, v| change::<Cab>(s, owner, slot, "Mic", Gesture::Step, |c| c.mic = v));
    let closed = toggle(&format!("cab-closed-{slot}"), "Closed back", c.closed, TEAL(), "A closed back: tighter lows with a thump; open, looser and airier", move |s: &mut S| change::<Cab>(s, owner, slot, "Closed back", Gesture::Step, |c| c.closed = !c.closed));
    let load = s.opens_files().then(|| fx_kit::action(&format!("cab-load-{slot}"), "Load IR…", "Play an impulse response file in place of the cab made here", 96.0).on_press(move |s: &mut S, tx: &mut Tx| pick_ir(s, tx, owner, slot)));
    let synthetic = toggle(&format!("cab-synthetic-{slot}"), "Synthetic", made, TEAL(), "Generate a cabinet response from speaker and microphone settings", move |s: &mut S| {
        change::<Cab>(s, owner, slot, "Synthetic cab", Gesture::Step, |c| c.synthetic = !c.synthetic)
    });
    let clear = file.is_some().then(|| {
        fx_kit::action(&format!("cab-clear-{slot}"), "Clear IR", "Remove the impulse response file", 110.0).on_press(move |s: &mut S| {
            if let Err(e) = s.set_fx_file(owner, slot, None) {
                s.notice(e);
            }
        })
    });
    let b = Builtin::Cab(*c);
    let cards = if made {
        controls([knob_group::<S>("Mic", owner, slot, &b, [0, 1, 2]), knob_group::<S>("Cab", owner, slot, &b, [4, 3]), knob_group::<S>("Cuts", owner, slot, &b, [5, 6]), knob_group::<S>("Output", owner, slot, &b, [7, 8])])
    } else if file.is_some() {
        controls([knob_group::<S>("Cuts", owner, slot, &b, [5, 6]), knob_group::<S>("Output", owner, slot, &b, [7, 8])])
    } else {
        el()
    };
    if file.is_none() && !made && h >= 140. && w >= 290. {
        let options = rune_ui::row().center_y().gap(10.).children(load).child(synthetic);
        let prompt = if s.opens_files() { "Load an impulse response or generate a cab" } else { "Generate a cabinet response" };
        let display = well("fx-display", h).min_w(0.).grow(1.).center().child(col().gap(10.).center()
            .child(text("No IR loaded").font(NAME).color(TEXT()))
            .child(text(prompt).font(SMALL).color(TEXT_2()))
            .child(options));
        return editor(s, owner, slot, display, bar([], []), cards);
    }
    let mut left: Vec<_> = load.into_iter().chain(clear).collect();
    if file.is_none() { left.push(synthetic); }
    if made { left.extend([speaker, mic_pick, closed]); }
    editor(s, owner, slot, shown, bar(left, []), cards)
}
