//! REAPER's OSC surface: an app such as TouchOSC sends OSC messages over UDP and is sent back
//! what changed. Which address does what is a pattern ([`pattern`]), our own YAML, with the
//! built-in one following REAPER's default addresses so layouts made for REAPER work.

pub mod packet;
pub mod pattern;

use super::model::{Strip, write_volume};
use super::{Act, Out, Surface, View};
use daw_core::control_surface::ControlSurface;
use packet::Arg;
use pattern::{Binding, Control, Kind};
use std::collections::HashMap;

/// How far one step of a relative control moves a fader, pan or parameter.
const STEP: f32 = 1.0 / 127.0;
/// Meters are sent in steps this fine, so a still level sends nothing.
const VU_STEP: f32 = 1.0 / 200.0;

/// What was last sent to each address, and the buffers to write the next into.
#[derive(Default)]
struct Sent {
    last: HashMap<String, Vec<u8>>,
    address: String,
    buf: Vec<u8>,
}

impl Sent {
    /// Send `arg` to the address written into `self.address` unless it's what went last.
    fn send(&mut self, out: &mut Out, arg: Arg) {
        packet::write(&mut self.buf, &self.address, Some(arg));
        match self.last.get_mut(self.address.as_str()) {
            Some(v) if *v == self.buf => {}
            Some(v) => {
                v.clone_from(&self.buf);
                out.push(&self.buf);
            }
            None => {
                self.last.insert(self.address.clone(), self.buf.clone());
                out.push(&self.buf);
            }
        }
    }
}

/// An OSC device's half of the conversation.
pub struct Osc {
    bindings: Vec<Binding>,
    status: String,
    fx: bool,
    sent: Sent,
    text: String,
}

/// A fader's travel, 0 to 1, for a level, on the app's own fader scale.
fn norm(db: f32) -> f32 {
    crate::kit::scale::fill(db)
}

fn norm_db(n: f32) -> f32 {
    crate::kit::scale::top_to_db(1.0 - n.clamp(0.0, 1.0))
}

fn flag(on: bool) -> Arg<'static> {
    Arg::Float(on as u8 as f32)
}

impl Osc {
    pub fn new(c: &ControlSurface) -> Osc {
        let (bindings, error) = match pattern::load(c.net.pattern.as_deref()) {
            Ok(p) => (p.bindings(), None),
            Err(e) => (pattern::Pattern::parse(pattern::DEFAULT).map(|p| p.bindings()).unwrap_or_default(), Some(e)),
        };
        let to = match &c.net.host {
            Some(h) => format!("{h}:{}", c.send()),
            None => format!("the device that last sent, on port {}", c.send()),
        };
        let mut status = format!("Listening on UDP port {}, feedback to {to}", c.listen());
        if let Some(e) = error {
            status = format!("{status}. {e}: using the built-in pattern");
        }
        let fx = bindings.iter().any(|b| matches!(b.control, Control::FxName | Control::FxParamName | Control::FxParamValue | Control::FxNext | Control::FxPrev | Control::FxPageNext | Control::FxPagePrev));
        Osc { bindings, status, fx, sent: Sent::default(), text: String::new() }
    }
}

/// The track a binding means: slot `k` of the bank, or the selected one with none.
fn strip_at<'a>(view: &'a View, k: Option<usize>) -> Option<&'a Strip> {
    match k {
        Some(k) => view.strip(k),
        None => view.selected(),
    }
}

/// A track's number in the project, from 1.
fn number_at(view: &View, k: Option<usize>) -> Option<usize> {
    match k {
        Some(k) => (k < view.size).then(|| view.order.get(view.start + k)).flatten().map(|i| i + 1),
        None => view.model.selected.map(|i| i + 1),
    }
}

/// Answer one message to binding `b`, with `at` in its `@`.
fn act(b: &Binding, at: Option<&str>, arg: Option<Arg>, view: &View, acts: &mut Vec<Act>) {
    let v = arg.and_then(|a| a.number());
    let text = match arg {
        Some(Arg::Str(s)) => Some(s),
        _ => None,
    };
    let pressed = v.is_none_or(|v| v > 0.0);
    let index = at.and_then(|a| a.parse::<usize>().ok()).filter(|&n| n >= 1).map(|n| n - 1);
    if at.is_some() && index.is_none() && b.control != Control::Action {
        return;
    }
    let step = v.map_or(1.0, f32::signum);
    let t = view.transport();
    let press = |id: &'static str| pressed.then_some(Act::Command(id));
    // A switch sets the state, so it turns over only when it differs; a press always does.
    let flips = |state: bool| match b.kind {
        Kind::Switch | Kind::Norm | Kind::Value => v.is_some_and(|v| (v > 0.0) != state),
        _ => pressed,
    };
    let number = || index.map(|k| k + 1).or(v.filter(|_| b.kind == Kind::Number).map(|v| v.round().max(0.0) as usize));
    use Control::*;
    match b.control {
        Play => {
            if pressed && !t.playing {
                acts.push(Act::Command("play-pause"));
            }
        }
        Stop => acts.extend(press("stop")),
        Pause => acts.extend(press("play-pause")),
        Record => acts.extend(press("record")),
        Repeat => {
            if flips(t.looping) {
                acts.push(Act::Command("loop"));
            }
        }
        Metronome => {
            if flips(t.metronome) {
                acts.push(Act::Command("metronome"));
            }
        }
        Rewind => acts.extend(press("cursor-left-grid")),
        Forward => acts.extend(press("cursor-right-grid")),
        Undo => acts.extend(press("undo")),
        Redo => acts.extend(press("redo")),
        GoStart => acts.extend(press("go-start")),
        GoEnd => acts.extend(press("go-end")),
        MarkerNext => acts.extend(press("marker-next")),
        MarkerPrev => acts.extend(press("marker-prev")),
        Time => {
            if let (Kind::Value | Kind::Number, Some(v)) = (b.kind, v) {
                acts.push(Act::Seek(v.max(0.0) as f64));
            }
        }
        Beat => {}
        Tempo => {
            use daw_core::tempo::{MAX_BPM, MIN_BPM};
            match (b.kind, v) {
                (Kind::Norm, Some(v)) => acts.push(Act::Tempo(MIN_BPM + v.clamp(0.0, 1.0) as f64 * (MAX_BPM - MIN_BPM))),
                (Kind::Value | Kind::Number, Some(v)) => acts.push(Act::Tempo(v as f64)),
                (Kind::Step, _) => acts.push(Act::Tempo(t.bpm + step as f64)),
                _ => {}
            }
        }
        Action => {
            let id = at.or(text);
            match id {
                Some(id) if pressed || text.is_some() => match id.parse::<u32>() {
                    Ok(n) => super::web::reaper_action(n, view, acts),
                    Err(_) => acts.push(Act::Run(id.to_string())),
                },
                None if b.kind == Kind::Number => {
                    if let Some(n) = v.filter(|v| *v >= 0.0) {
                        super::web::reaper_action(n as u32, view, acts);
                    }
                }
                _ => {}
            }
        }
        Marker | Region => {
            if let Some(n) = number().filter(|&n| n >= 1 && (pressed || b.kind == Kind::Number)) {
                acts.push(if b.control == Marker { Act::Marker(n - 1) } else { Act::Region(n - 1) });
            }
        }
        Bank => {
            if let Some(n) = number().filter(|&n| n >= 1 && (pressed || b.kind == Kind::Number)) {
                let now = view.start / view.size.max(1);
                acts.push(Act::Bank(n as i32 - 1 - now as i32));
            }
        }
        BankNext | BankPrev | TrackNext | TrackPrev => {
            let by = if b.kind == Kind::Step {
                step as i32
            } else if pressed {
                1
            } else {
                return;
            };
            acts.push(match b.control {
                BankNext => Act::Bank(by),
                BankPrev => Act::Bank(-by),
                TrackNext => Act::Track(by),
                _ => Act::Track(-by),
            });
        }
        TrackSelect => match (index, b.kind) {
            (None, Kind::Number) => {
                if let Some(n) = number().filter(|&n| n >= 1) {
                    acts.push(Act::Select(n - 1));
                }
            }
            (Some(k), _) if pressed => acts.push(Act::Select(k)),
            _ => {}
        },
        TrackVolume => match (b.kind, v) {
            (Kind::Norm, Some(v)) => acts.push(Act::SetVolume(index, norm_db(v))),
            (Kind::Value, Some(v)) => acts.push(Act::SetVolume(index, v)),
            (Kind::Step, _) => acts.push(Act::Volume(index, step * STEP)),
            _ => {}
        },
        TrackPan => match (b.kind, v) {
            (Kind::Norm, Some(v)) => acts.push(Act::SetPan(index, v.clamp(0.0, 1.0) * 2.0 - 1.0)),
            (Kind::Value, Some(v)) => acts.push(Act::SetPan(index, v)),
            (Kind::Step, _) => acts.push(Act::Pan(index, 2.0 * step * STEP)),
            _ => {}
        },
        TrackMute | TrackSolo | TrackArm => {
            let Some(s) = strip_at(view, index) else { return };
            let state = match b.control {
                TrackMute => s.mute,
                TrackSolo => s.solo,
                _ => s.armed,
            };
            if flips(state) {
                acts.push(match b.control {
                    TrackMute => Act::Mute(index),
                    TrackSolo => Act::Solo(index),
                    _ => Act::Arm(index),
                });
            }
        }
        MasterVolume => match (b.kind, v) {
            (Kind::Norm, Some(v)) => acts.push(Act::MasterVolume(norm_db(v))),
            (Kind::Value, Some(v)) => acts.push(Act::MasterVolume(v)),
            (Kind::Step, _) => acts.push(Act::MasterVolume(norm_db(norm(view.model.master.db) + step * STEP))),
            _ => {}
        },
        MasterPan => match (b.kind, v) {
            (Kind::Norm, Some(v)) => acts.push(Act::MasterPan(v.clamp(0.0, 1.0) * 2.0 - 1.0)),
            (Kind::Value, Some(v)) => acts.push(Act::MasterPan(v)),
            (Kind::Step, _) => acts.push(Act::MasterPan(view.model.master.pan + 2.0 * step * STEP)),
            _ => {}
        },
        MasterMute => {
            if flips(view.model.master.mute) {
                acts.push(Act::MasterMute);
            }
        }
        FxNext | FxPrev | FxPageNext | FxPagePrev => {
            let by = if b.kind == Kind::Step {
                step as i32
            } else if pressed {
                1
            } else {
                return;
            };
            acts.push(match b.control {
                FxNext => Act::FxStep(by),
                FxPrev => Act::FxStep(-by),
                FxPageNext => Act::Page(by),
                _ => Act::Page(-by),
            });
        }
        FxParamValue => {
            let Some(k) = index else { return };
            match (b.kind, v) {
                (Kind::Norm | Kind::Value, Some(v)) => {
                    let now = view.fx.and_then(|f| f.params.get(k)).map_or(0.0, |p| p.norm);
                    acts.push(Act::Param(k, v.clamp(0.0, 1.0) - now));
                }
                (Kind::Step, _) => acts.push(Act::Param(k, step * STEP)),
                _ => {}
            }
        }
        TrackName | TrackNumber | TrackVu | MasterVu | FxName | FxParamName => {}
    }
}

/// What binding `b` shows of track `s`, numbered `number`, in `text`.
fn track_arg<'a>(b: &Binding, s: Option<&Strip>, number: Option<usize>, text: &'a mut String) -> Option<Arg<'a>> {
    use std::fmt::Write as _;
    text.clear();
    let on = |f: fn(&Strip) -> bool| Some(flag(s.is_some_and(f)));
    match (b.control, b.kind) {
        (Control::TrackName, Kind::Text) => {
            if let Some(s) = s {
                text.push_str(&s.name);
            }
            Some(Arg::Str(text))
        }
        (Control::TrackNumber, Kind::Text) => {
            if let Some(n) = number.filter(|_| s.is_some()) {
                let _ = write!(text, "{n}");
            }
            Some(Arg::Str(text))
        }
        (Control::TrackVolume | Control::MasterVolume, Kind::Norm) => Some(Arg::Float(s.map_or(0.0, |s| norm(s.db)))),
        (Control::TrackVolume | Control::MasterVolume, Kind::Value) => Some(Arg::Float(s.map_or(daw_core::mix::MIN_DB, |s| s.db))),
        (Control::TrackVolume | Control::MasterVolume, Kind::Text) => {
            if let Some(s) = s {
                write_volume(text, s.db);
            }
            Some(Arg::Str(text))
        }
        (Control::TrackPan | Control::MasterPan, Kind::Norm) => Some(Arg::Float(s.map_or(0.5, |s| (s.pan + 1.0) / 2.0))),
        (Control::TrackPan | Control::MasterPan, Kind::Value) => Some(Arg::Float(s.map_or(0.0, |s| s.pan))),
        (Control::TrackPan | Control::MasterPan, Kind::Text) => {
            if let Some(s) = s {
                crate::kit::control::write_pan(text, s.pan);
            }
            Some(Arg::Str(text))
        }
        (Control::TrackMute | Control::MasterMute, Kind::Switch | Kind::Press) => on(|s| s.mute),
        (Control::TrackSolo, Kind::Switch | Kind::Press) => on(|s| s.solo),
        (Control::TrackArm, Kind::Switch | Kind::Press) => on(|s| s.armed),
        (Control::TrackSelect, Kind::Switch | Kind::Press) => on(|s| s.selected),
        (Control::TrackVu | Control::MasterVu, Kind::Norm | Kind::Value) => {
            let peak = s.map_or(0.0, |s| s.meter[0].max(s.meter[1]));
            let n = if peak > 0.0 { norm(daw_core::mix::gain_to_db(peak)) } else { 0.0 };
            Some(Arg::Float((n / VU_STEP).round() * VU_STEP))
        }
        _ => None,
    }
}

impl Surface for Osc {
    fn open(&mut self, _out: &mut Out) {
        self.sent.last.clear();
    }

    fn receive(&mut self, message: &[u8], view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        let bindings = &self.bindings;
        packet::each(message, &mut |m| {
            for b in bindings {
                if let Some(at) = b.matches(m.address) {
                    act(b, at, m.first(), view, acts);
                }
            }
        });
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        use std::fmt::Write as _;
        let Osc { bindings, sent, text, .. } = self;
        let t = view.transport();
        let pos = view.model.position;
        for b in bindings.iter() {
            if matches!(b.kind, Kind::Step) {
                continue;
            }
            match b.control {
                Control::TrackName | Control::TrackNumber | Control::TrackVolume | Control::TrackPan | Control::TrackMute | Control::TrackSolo | Control::TrackArm | Control::TrackSelect | Control::TrackVu => {
                    if b.indexed() {
                        for k in 0..view.size {
                            b.write(k + 1, &mut sent.address);
                            if let Some(arg) = track_arg(b, view.strip(k), number_at(view, Some(k)), text) {
                                sent.send(out, arg);
                            }
                        }
                    } else {
                        b.write(0, &mut sent.address);
                        if let Some(arg) = track_arg(b, strip_at(view, None), number_at(view, None), text) {
                            sent.send(out, arg);
                        }
                    }
                    continue;
                }
                Control::FxParamName | Control::FxParamValue => {
                    if !b.indexed() {
                        continue;
                    }
                    for k in 0..view.size {
                        b.write(k + 1, &mut sent.address);
                        let p = view.fx.and_then(|f| f.params.get(k));
                        text.clear();
                        let arg = match (b.control, b.kind) {
                            (Control::FxParamName, Kind::Text) => {
                                text.push_str(p.map_or("", |p| &p.name));
                                Arg::Str(text)
                            }
                            (Control::FxParamValue, Kind::Text) => {
                                text.push_str(p.map_or("", |p| &p.text));
                                Arg::Str(text)
                            }
                            (Control::FxParamValue, Kind::Norm | Kind::Value) => Arg::Float(p.map_or(0.0, |p| p.norm)),
                            _ => continue,
                        };
                        sent.send(out, arg);
                    }
                    continue;
                }
                _ => {}
            }
            if b.indexed() {
                continue;
            }
            b.write(0, &mut sent.address);
            text.clear();
            let arg = match (b.control, b.kind) {
                (Control::Play, Kind::Switch | Kind::Press) => flag(t.playing),
                (Control::Stop, Kind::Switch | Kind::Press) => flag(!t.playing && !t.recording),
                (Control::Record, Kind::Switch | Kind::Press) => flag(t.recording),
                (Control::Repeat, Kind::Switch | Kind::Press) => flag(t.looping),
                (Control::Metronome, Kind::Switch | Kind::Press) => flag(t.metronome),
                (Control::Time, Kind::Value) => Arg::Float(pos.secs as f32),
                (Control::Time, Kind::Text) => {
                    let secs = pos.secs.max(0.0);
                    let m = (secs / 60.0).floor();
                    let _ = write!(text, "{:02}:{:06.3}", m as u64, secs - m * 60.0);
                    Arg::Str(text)
                }
                (Control::Beat, Kind::Value) => Arg::Float(pos.qn as f32),
                (Control::Beat, Kind::Text) => {
                    write_beats(text, &pos);
                    Arg::Str(text)
                }
                (Control::Tempo, Kind::Norm) => Arg::Float(((t.bpm - daw_core::tempo::MIN_BPM) / (daw_core::tempo::MAX_BPM - daw_core::tempo::MIN_BPM)) as f32),
                (Control::Tempo, Kind::Value) => Arg::Float(t.bpm as f32),
                (Control::Tempo, Kind::Text) => {
                    let _ = write!(text, "{:.2}", t.bpm);
                    Arg::Str(text)
                }
                (Control::Bank, Kind::Number) => Arg::Int((view.start / view.size.max(1)) as i32 + 1),
                (Control::MasterVolume | Control::MasterPan | Control::MasterMute | Control::MasterVu, _) => {
                    let Some(arg) = track_arg(b, Some(&view.model.master), None, text) else { continue };
                    sent.send(out, arg);
                    continue;
                }
                (Control::FxName, Kind::Text) => {
                    if let Some(name) = view.fx.and_then(|f| f.names.get(f.focus?)) {
                        text.push_str(name);
                    }
                    Arg::Str(text)
                }
                _ => continue,
            };
            sent.send(out, arg);
        }
    }

    fn close(&mut self, _out: &mut Out) {}

    fn wants_fx(&self) -> bool {
        self.fx
    }

    fn status(&self) -> Option<String> {
        Some(self.status.clone())
    }
}

/// Where the playhead is in bars, beats and thousandths of a beat, as "5.2.250".
pub fn write_beats(text: &mut String, pos: &super::model::Position) {
    use std::fmt::Write as _;
    let ticks = (pos.beat.fract() * 1000.0).floor().min(999.0);
    let _ = write!(text, "{}.{}.{:03}", pos.bar as u64 + 1, pos.beat.floor() as u64 + 1, ticks as u64);
}

#[cfg(test)]
mod tests;
