//! REAPER's OSC surface: an app such as TouchOSC sends OSC messages over UDP and is sent back
//! what changed. Which address does what is a pattern ([`pattern`]), our own YAML, with the
//! built-in one following REAPER's default addresses so layouts made for REAPER work.

pub mod packet;
pub mod pattern;

use super::model::{FX_COUNT, RouteView, Strip, write_volume};
use super::{Act, Move, Out, Route, RouteChange, Surface, View, Whose};
use daw_core::control_surface::ControlSurface;
use packet::Arg;
use pattern::{Ats, Binding, Control, Kind, Role};
use std::collections::HashMap;

/// How far one step of a relative control moves a fader, pan or parameter.
const STEP: f32 = 1.0 / 127.0;
/// Meters are sent in steps this fine, so a still level sends nothing.
const VU_STEP: f32 = 1.0 / 200.0;
/// How many sends and receives of each track are sent, as REAPER's `DEVICE_SEND_COUNT`.
const SENDS: usize = 4;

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
    /// Some address names an effect by number, so the view needs the tracks' chains.
    chains: bool,
    /// The value a rotary address sends for no change.
    center: f32,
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
        let (pattern, error) = match pattern::load(c.net.pattern.as_deref()) {
            Ok(p) => (p, None),
            Err(e) => (pattern::Pattern::parse(pattern::DEFAULT).unwrap_or_default(), Some(e)),
        };
        let bindings = pattern.bindings();
        let to = match &c.net.host {
            Some(h) => format!("{h}:{}", c.send()),
            None => format!("the device that last sent, on port {}", c.send()),
        };
        let mut status = format!("Listening on UDP port {}, feedback to {to}", c.listen());
        if let Some(e) = error {
            status = format!("{status}. {e}: using the built-in pattern");
        }
        let fx = bindings.iter().any(|b| matches!(b.control, Control::FxName | Control::FxParamName | Control::FxParamValue | Control::FxNext | Control::FxPrev | Control::FxPageNext | Control::FxPagePrev));
        let chains = bindings.iter().any(|b| matches!(b.control, Control::FxName | Control::FxParamName | Control::FxParamValue) && b.has(Role::Fx));
        Osc { bindings, status, fx, chains, center: pattern.rotary_center, sent: Sent::default(), text: String::new() }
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

/// A place in an address, counted from 1, from 0; an error when it isn't a number from 1.
fn place(at: Option<&str>) -> Result<Option<usize>, ()> {
    match at {
        None => Ok(None),
        Some(a) => a.parse::<usize>().ok().filter(|&n| n >= 1).map(|n| Some(n - 1)).ok_or(()),
    }
}

/// How far a rotary message `v` turns, as REAPER reads one: up when above the pattern's center
/// and down when below, by how far from a center of 0 (so a device can send several steps at
/// once), or one step from a center of 0.5. At the center, or with no value, it doesn't turn.
pub fn turn(v: Option<f32>, center: f32) -> Option<f32> {
    let d = v? - center;
    (d != 0.0 && d.is_finite()).then(|| if center == 0.0 { d } else { d.signum() })
}

/// Answer one message to binding `b`, with `at` in its `@`s.
fn act(b: &Binding, at: Ats, arg: Option<Arg>, view: &View, center: f32, acts: &mut Vec<Act>) {
    let v = arg.and_then(|a| a.number());
    let text = match arg {
        Some(Arg::Str(s)) => Some(s),
        _ => None,
    };
    let pressed = v.is_none_or(|v| v > 0.0);
    let item = at.get(Role::Item).filter(|_| b.control != Control::Action);
    let (Ok(track), Ok(fx), Ok(item)) = (place(at.get(Role::Track)), place(at.get(Role::Fx)), place(item)) else { return };
    let index = item.or(track);
    let whose = track.map_or(Whose::Selected, Whose::Slot);
    let step = match b.kind {
        Kind::Step => match turn(v, center) {
            Some(s) => s,
            None => return,
        },
        _ => 1.0,
    };
    let ticks = (step.abs().round().max(1.0) * step.signum()) as i32;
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
        Scrub => {
            if b.kind == Kind::Step {
                acts.push(Act::Jog(ticks, true));
            }
        }
        Action => {
            let id = at.get(Role::Item).or(text);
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
                ticks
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
        TrackName => {
            if let (Kind::Text, Some(name)) = (b.kind, text) {
                acts.push(Act::Rename(index, name.to_string()));
            }
        }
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
        TrackSendVolume | TrackSendPan | TrackRecvVolume | TrackRecvPan | MasterSendVolume | MasterSendPan => {
            let Some(n) = item else { return };
            let (whose, route) = match b.control {
                MasterSendVolume | MasterSendPan => (Whose::Master, Route::Send(n)),
                TrackRecvVolume | TrackRecvPan => (whose, Route::Receive(n)),
                _ => (whose, Route::Send(n)),
            };
            let volume = matches!(b.control, TrackSendVolume | TrackRecvVolume | MasterSendVolume);
            let to = match (b.kind, v) {
                (Kind::Norm, Some(v)) if volume => Move::To(norm_db(v)),
                (Kind::Norm, Some(v)) => Move::To(v.clamp(0.0, 1.0) * 2.0 - 1.0),
                (Kind::Value, Some(v)) => Move::To(v),
                (Kind::Step, _) => Move::By(if volume { step * STEP } else { 2.0 * step * STEP }),
                _ => return,
            };
            acts.push(Act::Route(whose, route, if volume { RouteChange::Level(to) } else { RouteChange::Pan(to) }));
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
                ticks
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
            let Some(k) = item else { return };
            match fx {
                Some(fx) => {
                    let to = match (b.kind, v) {
                        (Kind::Norm | Kind::Value, Some(v)) => Move::To(v.clamp(0.0, 1.0)),
                        (Kind::Step, _) => Move::By(step * STEP),
                        _ => return,
                    };
                    acts.push(Act::FxParam(whose, fx, k, to));
                }
                None if track.is_some() => {}
                None => match (b.kind, v) {
                    (Kind::Norm | Kind::Value, Some(v)) => {
                        let now = view.fx.and_then(|f| f.params.get(k)).map_or(0.0, |p| p.norm);
                        acts.push(Act::Param(k, v.clamp(0.0, 1.0) - now));
                    }
                    (Kind::Step, _) => acts.push(Act::Param(k, step * STEP)),
                    _ => {}
                },
            }
        }
        TrackNumber | TrackVu | MasterVu | FxName | FxParamName | TrackSendName | TrackRecvName | MasterSendName => {}
    }
}

/// A level (`volume`) or a pan in the form of `kind`, from its dB and pan, or for nothing there.
fn fader_arg(kind: Kind, volume: bool, at: Option<(f32, f32)>, text: &mut String) -> Option<Arg<'_>> {
    text.clear();
    Some(match (kind, volume) {
        (Kind::Norm, true) => Arg::Float(at.map_or(0.0, |(db, _)| norm(db))),
        (Kind::Value, true) => Arg::Float(at.map_or(daw_core::mix::MIN_DB, |(db, _)| db)),
        (Kind::Norm, false) => Arg::Float(at.map_or(0.5, |(_, pan)| (pan + 1.0) / 2.0)),
        (Kind::Value, false) => Arg::Float(at.map_or(0.0, |(_, pan)| pan)),
        (Kind::Text, _) => {
            match at {
                Some((db, _)) if volume => write_volume(text, db),
                Some((_, pan)) => crate::kit::control::write_pan(text, pan),
                None => {}
            }
            Arg::Str(text)
        }
        _ => return None,
    })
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
        (Control::TrackVolume | Control::MasterVolume, k) => fader_arg(k, true, s.map(|s| (s.db, s.pan)), text),
        (Control::TrackPan | Control::MasterPan, k) => fader_arg(k, false, s.map(|s| (s.db, s.pan)), text),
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

/// What binding `b` shows of a send or receive.
fn route_arg<'a>(b: &Binding, r: Option<&RouteView>, text: &'a mut String) -> Option<Arg<'a>> {
    use Control::*;
    let at = r.map(|r| (r.db, r.pan));
    match b.control {
        TrackSendName | TrackRecvName | MasterSendName if b.kind == Kind::Text => {
            text.clear();
            text.push_str(r.map_or("", |r| &r.name));
            Some(Arg::Str(text))
        }
        TrackSendVolume | TrackRecvVolume | MasterSendVolume => fader_arg(b.kind, true, at, text),
        TrackSendPan | TrackRecvPan | MasterSendPan => fader_arg(b.kind, false, at, text),
        _ => None,
    }
}

impl Surface for Osc {
    fn open(&mut self, _out: &mut Out) {
        self.sent.last.clear();
    }

    fn receive(&mut self, message: &[u8], view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        let Osc { bindings, center, .. } = self;
        packet::each(message, &mut |m| {
            for b in bindings.iter() {
                let Some(at) = b.matches(m.address) else { continue };
                if !at.0.iter().flatten().any(|p| p.contains(',')) {
                    act(b, at, m.first(), view, *center, acts);
                    continue;
                }
                // REAPER's lists: `/fx/1,2/fxparam/6,7/value 0.25 0.5` sets two at once.
                'args: for (k, arg) in m.args().enumerate() {
                    let mut one = Ats::default();
                    for (o, p) in one.0.iter_mut().zip(at.0) {
                        *o = match p {
                            Some(p) if p.contains(',') => match p.split(',').nth(k) {
                                Some(x) => Some(x),
                                None => break 'args,
                            },
                            p => p,
                        };
                    }
                    act(b, one, Some(arg), view, *center, acts);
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
                            b.write([k + 1; 3], &mut sent.address);
                            if let Some(arg) = track_arg(b, view.strip(k), number_at(view, Some(k)), text) {
                                sent.send(out, arg);
                            }
                        }
                    } else {
                        b.write([0; 3], &mut sent.address);
                        if let Some(arg) = track_arg(b, strip_at(view, None), number_at(view, None), text) {
                            sent.send(out, arg);
                        }
                    }
                    continue;
                }
                Control::TrackSendName | Control::TrackSendVolume | Control::TrackSendPan | Control::TrackRecvName | Control::TrackRecvVolume | Control::TrackRecvPan | Control::MasterSendName | Control::MasterSendVolume | Control::MasterSendPan => {
                    if !b.has(Role::Item) {
                        continue;
                    }
                    let recv = matches!(b.control, Control::TrackRecvName | Control::TrackRecvVolume | Control::TrackRecvPan);
                    let master = matches!(b.control, Control::MasterSendName | Control::MasterSendVolume | Control::MasterSendPan);
                    let slots = if b.has(Role::Track) && !master { view.size } else { 1 };
                    for k in 0..slots {
                        let s = if master {
                            Some(&view.model.master)
                        } else {
                            strip_at(view, b.has(Role::Track).then_some(k))
                        };
                        let routes = s.map_or(&[][..], |s| if recv { &s.receives[..] } else { &s.sends[..] });
                        for n in 0..SENDS {
                            b.write([k + 1, 0, n + 1], &mut sent.address);
                            if let Some(arg) = route_arg(b, routes.get(n), text) {
                                sent.send(out, arg);
                            }
                        }
                    }
                    continue;
                }
                Control::FxName | Control::FxParamName | Control::FxParamValue if b.has(Role::Fx) => {
                    let chains = view.fx.map_or(&[][..], |f| &f.chains[..]);
                    let slots = if b.has(Role::Track) { view.size } else { 1 };
                    for k in 0..slots {
                        let chain = chains.get(if b.has(Role::Track) { k + 1 } else { 0 });
                        let fx = chain.map_or(&[][..], |c| &c.fx[..]);
                        if b.control == Control::FxName {
                            if b.kind != Kind::Text {
                                continue;
                            }
                            for n in 0..FX_COUNT {
                                b.write([k + 1, n + 1, 0], &mut sent.address);
                                text.clear();
                                text.push_str(fx.get(n).map_or("", |e| &e.name));
                                sent.send(out, Arg::Str(text));
                            }
                            continue;
                        }
                        if !b.has(Role::Item) {
                            continue;
                        }
                        for (n, e) in fx.iter().enumerate() {
                            for (p, v) in e.params.iter().enumerate() {
                                b.write([k + 1, n + 1, p + 1], &mut sent.address);
                                text.clear();
                                let arg = match (b.control, b.kind) {
                                    (Control::FxParamName, Kind::Text) => {
                                        text.push_str(&v.name);
                                        Arg::Str(text)
                                    }
                                    (Control::FxParamValue, Kind::Text) => {
                                        text.push_str(&v.text);
                                        Arg::Str(text)
                                    }
                                    (Control::FxParamValue, Kind::Norm | Kind::Value) => Arg::Float(v.norm),
                                    _ => continue,
                                };
                                sent.send(out, arg);
                            }
                        }
                    }
                    continue;
                }
                Control::FxParamName | Control::FxParamValue => {
                    if !b.indexed() || b.has(Role::Track) {
                        continue;
                    }
                    for k in 0..view.size {
                        b.write([k + 1; 3], &mut sent.address);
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
            b.write([0; 3], &mut sent.address);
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

    fn wants_chains(&self) -> bool {
        self.chains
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
