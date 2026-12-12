//! Control surfaces: hardware that drives the app and shows what it's doing, set up as REAPER's
//! Preferences > Control/OSC/web sets them up, and kept in this machine's settings.
//!
//! Each surface's MIDI ports run on a thread of their own ([`midi_port`]), so a busy or missing
//! port is a notice, never a hang. What a device sends becomes [`Act`]s, which run as the menu
//! commands and project edits the mouse and MCP use, so they undo and reach collaborators. What
//! a device shows comes from one [`Model`] of the project built each frame; each surface
//! compares it with what it sent before and sends only what changed.
//!
//! A kind of surface implements [`Surface`]: it answers the device's messages with acts and
//! turns a [`View`] (the model through its bank of tracks) into messages. To add one, add it
//! to `daw_core::control_surface::SurfaceKind`, give it a file here and make it in [`make`].

pub mod ext_state;
pub mod generic_midi;
pub mod http_port;
pub mod hui;
pub mod komplete_kontrol;
pub mod mackie;
pub mod midi_port;
pub mod model;
pub mod osc;
pub mod udp_port;
pub mod web;
pub mod web_remote;

use crate::app::State;
use crate::views::prefs::Row;
use daw_core::control_surface::{ControlMode, ControlSurface, ControlTarget, Mapping, SurfaceControl, SurfaceKind, SurfaceTracks};
use daw_core::{Edit, TrackId};
pub use midi_port::{Event, Out, Port};
pub use model::{FxView, Model, View};
use rune_ui::{PopupItem, PopupMenu};

/// A kind of surface's half of the conversation with its device.
pub trait Surface {
    /// Start talking to the device, as a handshake does.
    fn open(&mut self, out: &mut Out);
    /// A message from the device: what it asks of the app, and any reply.
    fn receive(&mut self, message: &[u8], view: &View, acts: &mut Vec<Act>, out: &mut Out);
    /// Bring the device up to date with `view`, sending only what changed since last time.
    fn show(&mut self, view: &View, out: &mut Out);
    /// Leave the device as it was found, as a goodbye does.
    fn close(&mut self, out: &mut Out);
    /// Its knobs reach the focused effect's parameters, so its view needs them.
    fn wants_fx(&self) -> bool {
        false
    }
    /// How it's getting on beyond its ports being open, such as waiting for the device.
    fn status(&self) -> Option<String> {
        None
    }
    /// Take up its settings, when it starts and whenever they change.
    fn configure(&mut self, _config: &ControlSurface) {}
    /// Time passing, in seconds, before the frame's messages: for what repeats, blinks or
    /// waits, such as a held arrow or a double press.
    fn tick(&mut self, _t: f64, _acts: &mut Vec<Act>) {}
    /// What it shares with the surfaces it banks with.
    fn link(&mut self, _link: &Link) {}
    /// It lists the menu commands, so the model needs them.
    fn wants_actions(&self) -> bool {
        false
    }
    /// It reaches effects by number on the selected and banked tracks, so its view needs their
    /// chains.
    fn wants_chains(&self) -> bool {
        false
    }
}

/// What surfaces that bank together share, as REAPER's Mackie units share one bank and flip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Link {
    /// Where the shared bank starts; each surface adds its own offset.
    pub start: usize,
    /// Faders move pans and V-pots move volumes.
    pub flip: bool,
    /// The selected track the bank last moved to.
    followed: Option<TrackId>,
}

/// Make the surface for a kind.
pub fn make(kind: SurfaceKind) -> Box<dyn Surface> {
    match kind {
        SurfaceKind::KompleteKontrol => Box::new(komplete_kontrol::KompleteKontrol::default()),
        SurfaceKind::MackieControl => Box::new(mackie::Mackie::new(false)),
        SurfaceKind::MackieExtender => Box::new(mackie::Mackie::new(true)),
        SurfaceKind::Hui => Box::new(hui::Hui::default()),
        SurfaceKind::GenericMidi => Box::new(generic_midi::GenericMidi::default()),
        SurfaceKind::Osc => Box::new(osc::Osc::new(&ControlSurface::new(0, kind))),
        SurfaceKind::Web => Box::new(web::Web::new(&ControlSurface::new(0, kind))),
    }
}

/// Make the surface for a surface's settings, for kinds that need more than their kind.
pub fn make_for(c: &ControlSurface) -> Box<dyn Surface> {
    match c.kind {
        SurfaceKind::Osc => Box::new(osc::Osc::new(c)),
        SurfaceKind::Web => Box::new(web::Web::new(c)),
        kind => make(kind),
    }
}

/// Open the transport a surface talks over: its MIDI ports, its UDP socket or its HTTP server.
#[cfg_attr(test, allow(dead_code))]
fn open_port(c: &ControlSurface, wake: Option<rune_ui::Waker>) -> Port {
    match c.kind {
        SurfaceKind::Osc => udp_port::open(c.listen(), c.net.host.clone(), c.send(), wake),
        SurfaceKind::Web => http_port::open(c.listen(), c.net.lan, c.net.login.clone(), wake),
        _ => Port::open(c.input.clone(), c.output.clone(), wake),
    }
}

/// What a surface asks of the app. Slots count from 0 in its bank of tracks or its page of
/// parameters; `None` for a track is the selected one.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Run a menu command by its id, as the menus and MCP's command tool do.
    Command(&'static str),
    /// Move the bank this many banks along.
    Bank(i32),
    /// Select the track this many along from the selected one.
    Track(i32),
    /// Select the track in a slot, alone.
    Select(usize),
    Mute(Option<usize>),
    Solo(Option<usize>),
    Arm(Option<usize>),
    /// Move a fader by this much of its travel.
    Volume(Option<usize>, f32),
    /// Move a pan by this much, 2 being from hard left to hard right.
    Pan(Option<usize>, f32),
    /// Move the parameter in a slot of the page by this much of its range.
    Param(usize, f32),
    /// Show the page of parameters this many along.
    Page(i32),
    /// Focus the effect this many along the selected track's chain.
    FxStep(i32),
    /// Focus the effect at this place in the selected track's chain.
    Fx(usize),
    Tempo(f64),
    /// Put the parameter in a slot of the page at this much of its range.
    SetParam(usize, f32),
    /// A fader is held, or let go: what it moves while held is one undo step, written as a
    /// touch writes automation.
    Touch(Option<usize>, bool),
    TouchMaster(bool),
    /// Move the master fader by this much of its travel.
    MoveMaster(f32),
    /// Move a track's send, by its place among the track's sends, by this much of its travel.
    Send(Option<usize>, usize, f32),
    /// Add the track in a slot to the selection, or take it out.
    SelectToggle(usize),
    /// Move the bank this many tracks along.
    Channel(i32),
    /// Swap what faders and V-pots move, for the surfaces this one banks with.
    Flip,
    /// Step through the tracks the mixer shows, or back to those the track list shows, as a
    /// Mackie's Global View.
    GlobalView,
    /// Move the edit cursor this many steps of a jog wheel, scrubbing the sound when asked.
    Jog(i32, bool),
    /// Focus the first effect in the selected track's chain whose name holds this, any case.
    FxNamed(&'static str),
    /// Set a fader to this many dB.
    SetVolume(Option<usize>, f32),
    /// Set a pan, from -1 to 1.
    SetPan(Option<usize>, f32),
    /// Set the master's fader to this many dB.
    MasterVolume(f32),
    MasterPan(f32),
    /// Turn the master's mute over.
    MasterMute,
    /// Move the edit cursor, and playback with it, to this many seconds.
    Seek(f64),
    /// Go to the marker at this place in the project's list.
    Marker(usize),
    /// Go to the start of the region at this place in the project's list.
    Region(usize),
    /// Run any menu command by its id.
    Run(String),
    /// Change a send or receive of a track, or of the master.
    Route(Whose, Route, RouteChange),
    /// Move parameter `param` (from 0, among those a surface reaches) of effect `fx` (from 0)
    /// in a track's chain.
    FxParam(Whose, usize, usize, Move),
    Rename(Option<usize>, String),
    /// Start an undo block: what's done until it ends is one undo step.
    UndoBegin,
    /// End an undo block, naming its step.
    UndoEnd(String),
    /// Keep a value for a page by section and key, as REAPER's `SetExtState`, across restarts
    /// when `persist`.
    ExtState { section: String, key: String, value: String, persist: bool },
}

/// Whose sends, receives or effects an act means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Whose {
    Slot(usize),
    Selected,
    Master,
}

/// A send or receive by its place, from 0. Sends count the hardware outputs first, then the
/// sends to tracks, as REAPER does; the master's are its outputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Send(usize),
    Receive(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteChange {
    Level(Move),
    Pan(Move),
    /// Mute it, unmute it, or turn it over with none.
    Mute(Option<bool>),
}

/// Whether a surface's ports are open.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Opening,
    Open,
    Failed(String),
}

/// A surface that's on: its device's ports, its half of the conversation and where it is.
struct Running {
    config: ControlSurface,
    port: Port,
    status: Status,
    driver: Box<dyn Surface>,
    /// Where its bank starts, in the tracks it steps through.
    start: usize,
    page: usize,
    /// The selected track its bank last moved to.
    followed: Option<TrackId>,
    fx: FxView,
    /// When its ports were last opened, to try again a while after they fail.
    opened: f64,
    /// What it shares with itself when it banks on its own.
    own: Link,
    /// How deep the undo history was when its undo block began.
    undo_from: Option<usize>,
}

/// What a surface's fader or knob moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Knob {
    Volume(TrackId),
    Pan(TrackId),
    Send(TrackId, daw_core::project::SendId),
    SendPan(TrackId, daw_core::project::SendId),
    /// A hardware output pair's level, of a track or the master with none.
    Out(Option<TrackId>, u16),
    OutPan(Option<TrackId>, u16),
    MasterVolume,
    MasterPan,
}

/// Where a send or receive leads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum RouteAt {
    Send(TrackId, daw_core::project::SendId),
    Out(Option<TrackId>, u16),
}

/// A fader or pan a surface is turning: how it was, for undo, and when it last moved.
struct Turn {
    knob: Knob,
    before: Edit,
    last: f64,
    /// Its fader is held, so it doesn't rest until it's let go.
    held: bool,
}

/// How long a knob rests before its turn is one undo step, as MIDI learn's movements.
const REST: f64 = 0.4;
/// How long after its ports fail a surface tries them again.
const RETRY: f64 = 5.0;
/// How long the list of MIDI ports is kept before it's looked up again.
const PORTS_FOR: f64 = 2.0;

/// The MIDI inputs and outputs there are, by name.
#[derive(Clone, Default)]
pub struct Ports {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// The surfaces that are on, and the model they all read.
#[derive(Default)]
pub struct Surfaces {
    running: Vec<Running>,
    /// Ports closing on their threads, and the input each held until it's done.
    closing: Vec<(Option<String>, std::thread::JoinHandle<()>)>,
    model: Model,
    turns: Vec<Turn>,
    /// Open every surface afresh on the next frame.
    refresh: bool,
    /// The MIDI inputs and outputs there are, looked up at most every [`PORTS_FOR`] seconds
    /// since views ask on every rebuild.
    ports: std::cell::RefCell<Option<(std::time::Instant, Ports)>>,
    /// The fake devices behind tests' surfaces, by surface id.
    #[cfg(test)]
    pub devices: Vec<(u32, midi_port::Device)>,
    /// What each family of surfaces that bank together shares.
    links: Vec<(u8, Link)>,
    /// The faders held: tracks, or the master for none.
    touched: Vec<Option<TrackId>>,
    /// A surface learning which control does what: its id and what the next control moved
    /// will do.
    pub learning: Option<(u32, ControlTarget)>,
    /// When a jog wheel last scrubbed, to let the sound go once it rests.
    scrubbed: Option<f64>,
}

impl Surfaces {
    /// A knob is turning, so frames must keep coming until it rests.
    pub fn busy(&self) -> bool {
        !self.turns.is_empty() || !self.closing.is_empty() || self.running.iter().any(|r| r.status == Status::Opening)
    }

    /// The MIDI ports there are, as of a moment ago.
    pub fn ports(&self) -> std::cell::Ref<'_, Ports> {
        let stale = self.ports.borrow().as_ref().is_none_or(|(at, _)| at.elapsed().as_secs_f64() > PORTS_FOR);
        if stale {
            let ports = Ports { inputs: daw_engine::Engine::midi_input_ports(), outputs: daw_engine::Engine::midi_outputs() };
            *self.ports.borrow_mut() = Some((std::time::Instant::now(), ports));
        }
        std::cell::Ref::map(self.ports.borrow(), |p| &p.as_ref().expect("just looked up").1)
    }

    /// How surface `id` is getting on, in words.
    pub fn status(&self, c: &ControlSurface) -> String {
        if c.off {
            return "Off".into();
        }
        let Some(r) = self.running.iter().find(|r| r.config.id == c.id) else { return "Starting".into() };
        match &r.status {
            Status::Opening => "Opening its ports".into(),
            Status::Failed(why) => why.clone(),
            Status::Open => match r.driver.status() {
                Some(s) if c.kind.network() => s,
                Some(s) => format!("Connected: {s}"),
                None => "Connected".into(),
            },
        }
    }

    /// The MIDI inputs surfaces hold or are letting go of, which tracks don't hear.
    fn held(&self, wanted: &[ControlSurface]) -> Vec<String> {
        let mut held: Vec<String> = wanted.iter().filter_map(|c| c.held_input()).chain(self.closing.iter().filter_map(|(p, _)| p.as_deref())).map(str::to_string).collect();
        held.sort();
        held.dedup();
        held
    }
}

impl Running {
    fn start(config: ControlSurface, t: f64, surfaces: &mut Surfaces, wake: Option<rune_ui::Waker>) -> Running {
        #[cfg(test)]
        let port = {
            let _ = wake;
            let (port, device) = Port::fake();
            surfaces.devices.retain(|(id, _)| *id != config.id);
            surfaces.devices.push((config.id, device));
            port
        };
        #[cfg(not(test))]
        let port = {
            let _ = &surfaces;
            open_port(&config, wake)
        };
        let mut driver = make_for(&config);
        driver.configure(&config);
        Running { start: config.offset as usize, driver, config, port, status: Status::Opening, page: 0, followed: None, fx: FxView::default(), opened: t, own: Link::default(), undo_from: None }
    }

    /// The family of surfaces it banks with, if it banks with others.
    fn family(&self) -> Option<u8> {
        (self.config.kind.links() && !self.config.own_bank).then_some(if self.config.kind == SurfaceKind::Hui { 1 } else { 0 })
    }

    /// Say goodbye if it got as far as hello, and close its ports.
    fn stop(mut self) -> Option<(Option<String>, std::thread::JoinHandle<()>)> {
        if self.status == Status::Open {
            let mut out = Out::default();
            self.driver.close(&mut out);
            self.port.send(out);
        }
        let input = self.config.input.clone();
        self.port.close().map(|h| (input, h))
    }

    /// Move the bank to show the selected track when it's a different one than before.
    fn follow(&mut self, model: &Model) {
        let order = model.order(self.config.tracks);
        let size = self.config.bank();
        let selected = model.selected.and_then(|i| model.tracks.get(i)).map(|s| s.id);
        if self.config.follow && selected != self.followed {
            self.followed = selected;
            if let Some(at) = order.iter().position(|&i| Some(i) == model.selected)
                && !(self.start..self.start + size).contains(&at)
            {
                self.start = at - at % size;
            }
        }
        self.start = self.start.min(order.len().saturating_sub(1));
    }
}

impl Drop for Surfaces {
    fn drop(&mut self) {
        let mut threads: Vec<_> = std::mem::take(&mut self.running).into_iter().filter_map(Running::stop).map(|(_, h)| h).collect();
        threads.extend(self.closing.drain(..).map(|(_, h)| h));
        let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while threads.iter().any(|h| !h.is_finished()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

impl State {
    /// A frame's work for the control surfaces: start and stop them as the settings ask, act on
    /// what their devices sent and send each what changed. Returns whether the window changed.
    pub fn surfaces_tick(&mut self, t: f64, dt: f32) -> bool {
        if self.settings.surfaces.is_empty() && self.surfaces.running.is_empty() && self.surfaces.closing.is_empty() {
            return false;
        }
        let mut sf = std::mem::take(&mut self.surfaces);
        let mut changed = self.reconcile_surfaces(&mut sf, t);
        sf.model.wants_actions = sf.running.iter().any(|r| r.driver.wants_actions());
        sf.model.build(self, dt);
        let mut acts = Vec::new();
        let mut asked = Vec::new();
        let mut learned = Vec::new();
        {
            let Surfaces { running, model, learning, .. } = &mut sf;
            for (k, r) in running.iter_mut().enumerate() {
                let mut out = Out::default();
                if r.status == Status::Open {
                    r.driver.tick(t, &mut asked);
                    acts.extend(asked.drain(..).map(|a| (k, a)));
                }
                while let Some(e) = r.port.take() {
                    match e {
                        Event::Opened => {
                            r.status = Status::Open;
                            r.driver.open(&mut out);
                        }
                        Event::Failed(why) => {
                            if r.status != Status::Failed(why.clone()) {
                                self.notice = Some(format!("{}: {why}", r.config.kind.label()));
                            }
                            r.status = Status::Failed(why);
                            r.opened = t;
                        }
                        Event::Message(m) if learning.as_ref().is_some_and(|(id, _)| *id == r.config.id) => {
                            if let Some((control, _)) = SurfaceControl::read(&m).filter(|(c, v)| !matches!(c, SurfaceControl::Note { .. }) || *v > 0)
                                && let Some((id, target)) = learning.take()
                            {
                                learned.push((id, Mapping::new(control, target)));
                            }
                        }
                        Event::Message(m) => {
                            let view = View { model, order: model.order(r.config.tracks), start: r.start, size: r.config.bank(), fx: Some(&r.fx) };
                            r.driver.receive(&m, &view, &mut asked, &mut out);
                            acts.extend(asked.drain(..).map(|a| (k, a)));
                        }
                    }
                    changed = true;
                }
                r.port.send(out);
            }
        }
        for (id, map) in learned {
            self.notice = Some(format!("{} does {}", map.control.label(), target_label(&map.target)));
            self.change_surface(id, |c| daw_core::control_surface::mapped(&mut c.mappings, map));
            changed = true;
        }
        if !acts.is_empty() {
            for (k, a) in acts {
                self.surface_act(&mut sf, k, a, t);
            }
            sf.model.build(self, 0.0);
        }
        if sf.scrubbed.is_some_and(|at| t - at >= REST) {
            sf.scrubbed = None;
            self.scrub_to(None);
        }
        let Surfaces { running, model, turns, links, .. } = &mut sf;
        follow_links(running, links, model);
        for r in running.iter_mut() {
            match r.family() {
                Some(f) => {
                    if let Some((_, link)) = links.iter().find(|(g, _)| *g == f) {
                        r.driver.link(link);
                    }
                }
                None => {
                    r.follow(model);
                    r.driver.link(&r.own);
                }
            }
            if r.status != Status::Open {
                continue;
            }
            if r.driver.wants_fx() {
                r.fx.update(self, r.page, r.config.bank());
                r.page = r.fx.page;
            }
            if r.driver.wants_chains() {
                let (order, start) = (model.order(r.config.tracks), r.start);
                let id = |i: Option<&usize>| i.and_then(|&i| model.tracks.get(i)).map(|s| s.id);
                let ids = std::iter::once(id(model.selected.as_ref())).chain((0..r.config.bank()).map(|k| id(order.get(start + k))));
                r.fx.update_chains(self, ids, r.config.bank());
            }
            let view = View { model, order: model.order(r.config.tracks), start: r.start, size: r.config.bank(), fx: r.driver.wants_fx().then_some(&r.fx) };
            let mut out = Out::default();
            r.driver.show(&view, &mut out);
            r.port.send(out);
        }
        changed |= self.settle_turns(turns, t);
        self.surfaces = sf;
        changed
    }

    /// Start, stop and change surfaces to match the settings, keeping their inputs from tracks.
    fn reconcile_surfaces(&mut self, sf: &mut Surfaces, t: f64) -> bool {
        let mut changed = false;
        let refresh = std::mem::take(&mut sf.refresh);
        let mut k = 0;
        while k < sf.running.len() {
            let r = &sf.running[k];
            let wanted = self.settings.surfaces.iter().find(|c| c.id == r.config.id && !c.off);
            let retry = matches!(r.status, Status::Failed(_)) && t - r.opened >= RETRY;
            match wanted {
                Some(c) if !refresh && !retry && (c.kind, &c.input, &c.output, &c.net) == (r.config.kind, &r.config.input, &r.config.output, &r.config.net) => {
                    if *c != r.config {
                        let r = &mut sf.running[k];
                        if c.offset != r.config.offset || c.tracks != r.config.tracks {
                            r.start = c.offset as usize;
                        }
                        r.config = c.clone();
                        r.driver.configure(c);
                        changed = true;
                    }
                    k += 1;
                }
                _ => {
                    let r = sf.running.remove(k);
                    sf.closing.extend(r.stop());
                    changed = true;
                }
            }
        }
        sf.closing.retain(|(_, h)| !h.is_finished());
        let held = sf.held(&self.settings.surfaces);
        if let Some(e) = self.engine.as_mut() {
            e.skip_midi_inputs(&held);
        }
        let busy: Vec<String> = sf.closing.iter().filter_map(|(p, _)| p.clone()).collect();
        for c in self.settings.surfaces.iter().filter(|c| !c.off) {
            if sf.running.iter().any(|r| r.config.id == c.id) || c.input.as_ref().is_some_and(|p| busy.contains(p)) {
                continue;
            }
            let r = Running::start(c.clone(), t, sf, self.waker.clone());
            sf.running.push(r);
            changed = true;
        }
        changed
    }

    /// Do what a surface asked.
    fn surface_act(&mut self, sf: &mut Surfaces, k: usize, act: Act, t: f64) {
        let Surfaces { running, model, turns, links, touched, scrubbed, .. } = sf;
        let family = running.get(k).and_then(Running::family);
        let reach = family.map(|f| running.iter().filter(|r| r.family() == Some(f)).map(|r| r.config.offset as usize + r.config.bank()).max().unwrap_or(8));
        let members: Vec<u32> = match family {
            Some(f) => running.iter().filter(|r| r.family() == Some(f)).map(|r| r.config.id).collect(),
            None => running.get(k).map(|r| r.config.id).into_iter().collect(),
        };
        let Some(r) = running.get_mut(k) else { return };
        let order = model.order(r.config.tracks);
        let size = r.config.bank();
        let start = r.start;
        let track = |slot: Option<usize>| match slot {
            Some(k) => order.get(start + k).and_then(|&i| model.tracks.get(i)).map(|s| s.id),
            None => model.selected.and_then(|i| model.tracks.get(i)).map(|s| s.id),
        };
        match act {
            Act::Command(id) => self.surface_command(id),
            Act::Run(id) => self.surface_command(&id),
            Act::Bank(n) => match family.zip(reach) {
                Some((f, reach)) => {
                    let link = link_of(links, f);
                    if n < 0 || link.start + reach < order.len() {
                        link.start = (link.start as i64 + n as i64 * 8).clamp(0, order.len().saturating_sub(1) as i64) as usize;
                    }
                }
                None => {
                    let to = r.start as i64 + n as i64 * size as i64;
                    if to >= 0 && (to as usize) < order.len() {
                        r.start = to as usize;
                    }
                }
            },
            Act::Channel(n) => {
                let at = match family {
                    Some(f) => &mut link_of(links, f).start,
                    None => &mut r.start,
                };
                *at = (*at as i64 + n as i64).clamp(0, order.len().saturating_sub(1) as i64) as usize;
            }
            Act::Track(n) => {
                let at = order.iter().position(|&i| Some(i) == model.selected);
                let to = match at {
                    Some(at) => (at as i64 + n as i64).clamp(0, order.len() as i64 - 1) as usize,
                    None => 0,
                };
                if let Some(id) = order.get(to).and_then(|&i| model.tracks.get(i)).map(|s| s.id) {
                    self.select_tracks(&[id]);
                }
            }
            Act::Select(slot) => {
                if let Some(id) = track(Some(slot)) {
                    self.select_tracks(&[id]);
                }
            }
            Act::SelectToggle(slot) => {
                if let Some(id) = track(Some(slot)) {
                    self.click_track(id, rune_ui::Mods { cmd: true, ..Default::default() });
                }
            }
            Act::Mute(slot) | Act::Solo(slot) | Act::Arm(slot) => {
                let what = match act {
                    Act::Mute(_) => "Mute",
                    Act::Solo(_) => "Solo",
                    _ => "Arm",
                };
                if let Some(id) = track(slot) {
                    self.toggle_track(id, what);
                }
            }
            Act::Volume(slot, by) => {
                if let Some(id) = track(slot) {
                    self.surface_move(turns, touched, Knob::Volume(id), Move::By(by), t);
                }
            }
            Act::Pan(slot, by) => {
                if let Some(id) = track(slot) {
                    self.surface_move(turns, touched, Knob::Pan(id), Move::By(by), t);
                }
            }
            Act::SetVolume(slot, at) => {
                if let Some(id) = track(slot) {
                    self.surface_move(turns, touched, Knob::Volume(id), Move::To(at), t);
                }
            }
            Act::SetPan(slot, at) => {
                if let Some(id) = track(slot) {
                    self.surface_move(turns, touched, Knob::Pan(id), Move::To(at), t);
                }
            }
            Act::MasterVolume(db) => self.surface_move(turns, touched, Knob::MasterVolume, Move::To(db), t),
            Act::MoveMaster(by) => self.surface_move(turns, touched, Knob::MasterVolume, Move::By(by), t),
            Act::Send(slot, n, by) => {
                if let Some(id) = track(slot)
                    && let Some(send) = self.project.track(id).and_then(|tr| tr.sends.get(n)).map(|x| x.id)
                {
                    self.surface_move(turns, touched, Knob::Send(id, send), Move::By(by), t);
                }
            }
            Act::Touch(slot, on) => {
                if let Some(id) = track(slot) {
                    surface_touch(turns, touched, Some(id), on);
                }
            }
            Act::TouchMaster(on) => surface_touch(turns, touched, None, on),
            Act::Param(slot, by) | Act::SetParam(slot, by) => {
                let (Some(owner), Some(focus)) = (r.fx.track, r.fx.focus) else { return };
                let Some(fx) = self.project.chain_of(Some(owner)).and_then(|c| c.get(focus)).map(|f| f.id) else { return };
                let Some(p) = r.fx.params.get_mut(slot) else { return };
                let norm = match act {
                    Act::SetParam(..) if p.switch => (by >= 0.5) as u8 as f32,
                    Act::SetParam(..) => by.clamp(0.0, 1.0),
                    _ if p.switch => (by > 0.0) as u8 as f32,
                    _ => (p.norm + by).clamp(0.0, 1.0),
                };
                p.norm = norm;
                let target = daw_core::midi_map::MidiTarget { owner: Some(owner), fx, param: p.index as u16 };
                if self.move_param(target, norm, t) {
                    self.sync();
                }
            }
            Act::Page(n) => r.page = (r.page as i64 + n as i64).clamp(0, r.fx.pages.saturating_sub(1) as i64) as usize,
            Act::FxStep(n) => {
                let count = r.fx.names.len() as i64;
                if count > 0 {
                    let at = r.fx.focus.map_or(0, |f| f as i64 + n as i64).clamp(0, count - 1);
                    self.fx_focus = Some(at as usize);
                    r.page = 0;
                }
            }
            Act::Fx(at) => {
                if at < r.fx.names.len() {
                    self.fx_focus = Some(at);
                    r.page = 0;
                }
            }
            Act::FxNamed(name) => {
                let chain = self.selected.and_then(|id| self.project.chain_of(Some(id))).unwrap_or(&[]);
                if let Some(at) = chain.iter().position(|f| f.name.to_lowercase().contains(&name.to_lowercase())) {
                    self.fx_focus = Some(at);
                    r.page = 0;
                }
            }
            Act::Tempo(bpm) => {
                let e = self.tempo_here(bpm.clamp(daw_core::tempo::MIN_BPM, daw_core::tempo::MAX_BPM));
                self.edit("Tempo", e);
            }
            Act::Flip => {
                let link = match family {
                    Some(f) => link_of(links, f),
                    None => &mut r.own,
                };
                link.flip = !link.flip;
            }
            Act::GlobalView => {
                let tracks = if r.config.tracks == SurfaceTracks::Mixer { SurfaceTracks::Arrange } else { SurfaceTracks::Mixer };
                for c in self.settings.surfaces.iter_mut().filter(|c| members.contains(&c.id)) {
                    c.tracks = tracks;
                }
                self.save_settings();
            }
            Act::Jog(n, scrub) => {
                let id = if n > 0 { "cursor-right" } else { "cursor-left" };
                if let Some(cmd) = crate::views::menus::Cmd::parse(id) {
                    for _ in 0..n.unsigned_abs().min(64) {
                        let _ = crate::views::menus::run(self, cmd.clone());
                    }
                }
                if scrub {
                    self.scrub_to(Some((self.cursor, daw_engine::ScrubMode::Scrub)));
                    *scrubbed = Some(t);
                }
            }
            Act::MasterPan(to) => self.surface_move(turns, touched, Knob::MasterPan, Move::To(to), t),
            Act::MasterMute => {
                let on = !self.project.master.mute;
                self.edit("Mute", Edit::MasterMute { on });
            }
            Act::Seek(secs) => self.seek(secs),
            Act::Route(whose, route, change) => {
                let owner = match whose {
                    Whose::Slot(k) => track(Some(k)).map(Some),
                    Whose::Selected => track(None).map(Some),
                    Whose::Master => Some(None),
                };
                let Some(at) = owner.and_then(|o| self.route_at(o, route)) else { return };
                match (change, at) {
                    (RouteChange::Level(to), RouteAt::Send(id, x)) => self.surface_move(turns, touched, Knob::Send(id, x), to, t),
                    (RouteChange::Pan(to), RouteAt::Send(id, x)) => self.surface_move(turns, touched, Knob::SendPan(id, x), to, t),
                    (RouteChange::Level(to), RouteAt::Out(o, pair)) => self.surface_move(turns, touched, Knob::Out(o, pair), to, t),
                    (RouteChange::Pan(to), RouteAt::Out(o, pair)) => self.surface_move(turns, touched, Knob::OutPan(o, pair), to, t),
                    (RouteChange::Mute(on), RouteAt::Send(id, x)) => {
                        let Some(mut send) = self.project.track(id).and_then(|tr| tr.sends.iter().find(|s| s.id == x)).cloned() else { return };
                        send.mute = on.unwrap_or(!send.mute);
                        self.edit("Send mute", Edit::PutSend { id, index: None, send: Box::new(send) });
                    }
                    (RouteChange::Mute(on), RouteAt::Out(o, pair)) => {
                        if let Some(e) = self.hw_edit(o, pair, |h| h.mute = on.unwrap_or(!h.mute)) {
                            self.edit("Output mute", e);
                        }
                    }
                }
            }
            Act::FxParam(whose, fx, k, to) => {
                let owner = match whose {
                    Whose::Slot(k) => track(Some(k)).map(Some),
                    Whose::Selected => track(None).map(Some),
                    Whose::Master => Some(None),
                };
                let Some(owner) = owner else { return };
                let Some(slot) = self.project.chain_of(owner).and_then(|c| c.get(fx)) else { return };
                let Some((index, now)) = model::reached_param(self, slot, k) else { return };
                let norm = match to {
                    Move::To(v) => v,
                    Move::By(by) => now + by,
                };
                let target = daw_core::midi_map::MidiTarget { owner, fx: slot.id, param: index as u16 };
                if self.move_param(target, norm.clamp(0.0, 1.0), t) {
                    self.sync();
                }
            }
            Act::Rename(slot, name) => {
                if let Some(id) = track(slot) {
                    self.edit("Rename", Edit::Rename { id, name });
                }
            }
            Act::UndoBegin => {
                self.rest_turns(turns, t);
                r.undo_from.get_or_insert(self.history.depth());
            }
            Act::UndoEnd(label) => {
                self.rest_turns(turns, t);
                if let Some(depth) = r.undo_from.take() {
                    self.history.squash(depth, if label.is_empty() { "Web interface".to_string() } else { label });
                }
            }
            Act::ExtState { section, key, value, persist } => model.ext.set(section, key, value, persist),
            Act::Marker(k) => self.goto_marker(k),
            Act::Region(k) => {
                if let Some(at) = self.project.regions.get(k).map(|g| g.start) {
                    self.seek(at);
                }
            }
        }
    }

    /// Run a menu command a surface asked for. Saving goes ahead when the project has a file;
    /// what needs the window, such as a file dialog, is left.
    fn surface_command(&mut self, id: &str) {
        use crate::views::menus::{Ran, Ui};
        let Some(cmd) = crate::views::menus::Cmd::parse(id) else { return };
        if let Ran::Ui(Ui::Save) = crate::views::menus::run(self, cmd)
            && let Some(path) = self.path.clone()
            && let Err(e) = self.try_save(&path)
        {
            self.notice = Some(e);
        }
    }

    /// Move a fader, pan or send from a surface, as a drag does: in place, recording automation
    /// that's writing, and one undo step once it rests or its fader is let go.
    fn surface_move(&mut self, turns: &mut Vec<Turn>, touched: &[Option<TrackId>], knob: Knob, to: Move, t: f64) {
        use crate::kit::scale::{db_to_top, top_to_db};
        use daw_core::Target;
        let level = |db: f32| match to {
            Move::By(by) => top_to_db((db_to_top(db) - by).clamp(0.0, 1.0)),
            Move::To(db) => db.clamp(daw_core::mix::MIN_DB, daw_core::mix::MAX_DB),
        };
        let pan = |now: f32| {
            match to {
                Move::By(by) => now + by,
                Move::To(at) => at,
            }
            .clamp(-1.0, 1.0)
        };
        let edit = match knob {
            Knob::Volume(id) => {
                let Some(tr) = self.project.track(id) else { return };
                Edit::Volume { id, db: level(self.autorec.audible(Some(id), Target::Volume, tr.volume_db)) }
            }
            Knob::Pan(id) => {
                let Some(tr) = self.project.track(id) else { return };
                Edit::Pan { id, pan: pan(self.autorec.audible(Some(id), Target::Pan, tr.pan)) }
            }
            Knob::Send(id, send) | Knob::SendPan(id, send) => {
                let Some(x) = self.project.track(id).and_then(|tr| tr.sends.iter().find(|x| x.id == send)) else { return };
                let mut x = self.autorec.send(id, x).into_owned();
                if matches!(knob, Knob::Send(..)) {
                    x.level_db = level(x.level_db);
                } else {
                    x.pan = pan(x.pan);
                }
                Edit::PutSend { id, index: None, send: Box::new(x) }
            }
            Knob::Out(owner, pair) => {
                let Some(e) = self.hw_edit(owner, pair, |o| o.level_db = level(o.level_db)) else { return };
                e
            }
            Knob::OutPan(owner, pair) => {
                let Some(e) = self.hw_edit(owner, pair, |o| o.pan = pan(o.pan)) else { return };
                e
            }
            Knob::MasterVolume => Edit::MasterVolume { db: level(self.autorec.audible(None, Target::Volume, self.project.master.volume_db)) },
            Knob::MasterPan => Edit::MasterPan { pan: pan(self.autorec.audible(None, Target::Pan, self.project.master.pan)) },
        };
        if self.playing && self.autorec.preview(&self.project, &edit, crate::kit::Gesture::Step) {
            self.sync();
            return;
        }
        self.automate(&edit, true);
        let Ok(before) = edit.apply(&mut self.project) else { return };
        let held = touched.contains(&knob.track());
        match turns.iter_mut().find(|x| x.knob == knob) {
            Some(x) => x.last = t,
            None => turns.push(Turn { knob, before, last: t, held }),
        }
        self.sync();
    }

    /// Make each knob turn that has rested by `t`, or whose fader was let go, one undo step.
    fn settle_turns(&mut self, turns: &mut Vec<Turn>, t: f64) -> bool {
        let mut done = false;
        let mut k = 0;
        while k < turns.len() {
            if turns[k].held || t - turns[k].last < REST {
                k += 1;
                continue;
            }
            let x = turns.swap_remove(k);
            let now = match x.knob {
                Knob::Volume(id) => self.project.track(id).map(|tr| Edit::Volume { id, db: tr.volume_db }),
                Knob::Pan(id) => self.project.track(id).map(|tr| Edit::Pan { id, pan: tr.pan }),
                Knob::MasterVolume => Some(Edit::MasterVolume { db: self.project.master.volume_db }),
                Knob::MasterPan => Some(Edit::MasterPan { pan: self.project.master.pan }),
                Knob::Send(..) | Knob::SendPan(..) | Knob::Out(..) | Knob::OutPan(..) => None,
            };
            if let Some(now) = now {
                self.automate(&now, false);
            }
            let label = match x.knob {
                Knob::Volume(_) => "Volume",
                Knob::Pan(_) => "Pan",
                Knob::Send(..) => "Send volume",
                Knob::SendPan(..) => "Send pan",
                Knob::Out(..) => "Output volume",
                Knob::OutPan(..) => "Output pan",
                Knob::MasterVolume => "Master volume",
                Knob::MasterPan => "Master pan",
            };
            self.history.record(label, x.before);
            done = true;
        }
        done
    }

    /// Let every knob turning rest now, each one undo step, as an undo block's edge does.
    fn rest_turns(&mut self, turns: &mut Vec<Turn>, t: f64) {
        for x in turns.iter_mut() {
            x.held = false;
            x.last = f64::NEG_INFINITY;
        }
        self.settle_turns(turns, t);
    }

    /// Where send or receive `route` of track `owner`, or of the master with none, leads.
    fn route_at(&self, owner: Option<TrackId>, route: Route) -> Option<RouteAt> {
        let p = &self.project;
        match (owner, route) {
            (None, Route::Send(n)) => p.master.outputs.get(n).map(|o| RouteAt::Out(None, o.pair)),
            (None, Route::Receive(_)) => None,
            (Some(id), Route::Send(n)) => {
                let tr = p.track(id)?;
                let hw = &tr.output.pairs;
                match hw.get(n) {
                    Some(o) => Some(RouteAt::Out(owner, o.pair)),
                    None => tr.sends.get(n - hw.len()).map(|x| RouteAt::Send(id, x.id)),
                }
            }
            (Some(id), Route::Receive(n)) => p.tracks.iter().flat_map(|tr| tr.sends.iter().filter(move |x| x.to == id).map(|x| RouteAt::Send(tr.id, x.id))).nth(n),
        }
    }

    /// Add a surface of `kind`, on the first ports that look like its device's.
    pub fn add_surface(&mut self, kind: SurfaceKind) -> u32 {
        let id = daw_core::control_surface::next_id(&self.settings.surfaces);
        let mut c = ControlSurface::new(id, kind);
        *self.surfaces.ports.borrow_mut() = None;
        let ports = self.surfaces.ports();
        c.input = ports.inputs.iter().find(|p| kind.matches_port(p)).cloned();
        c.output = ports.outputs.iter().find(|p| kind.matches_port(p)).cloned();
        drop(ports);
        self.settings.surfaces.push(c);
        self.save_settings();
        id
    }

    /// Change surface `id`'s settings, keeping them.
    pub fn change_surface(&mut self, id: u32, f: impl FnOnce(&mut ControlSurface)) -> bool {
        let Some(c) = self.settings.surfaces.iter_mut().find(|c| c.id == id) else { return false };
        f(c);
        self.save_settings();
        true
    }

    pub fn remove_surface(&mut self, id: u32) -> bool {
        let before = self.settings.surfaces.len();
        self.settings.surfaces.retain(|c| c.id != id);
        self.save_settings();
        self.settings.surfaces.len() != before
    }

    /// REAPER's "Control surface: refresh all surfaces": open each again and send it everything.
    pub fn refresh_surfaces(&mut self) {
        self.surfaces.refresh = true;
        *self.surfaces.ports.borrow_mut() = None;
    }
}

/// How far a surface moves a fader, pan or parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    /// By this much: of a fader's travel, or of a pan's range from -1 to 1.
    By(f32),
    /// To here: a fader's level in dB, or a pan from -1 to 1.
    To(f32),
}

/// The level of a fader this far along its travel, 0 at the bottom and 1 at the top.
pub fn fader_db(travel: f32) -> f32 {
    crate::kit::scale::top_to_db((1.0 - travel).clamp(0.0, 1.0))
}

impl Knob {
    /// The fader it's on: its track's, or the master's for none.
    fn track(self) -> Option<TrackId> {
        match self {
            Knob::Volume(id) | Knob::Pan(id) | Knob::Send(id, _) | Knob::SendPan(id, _) => Some(id),
            Knob::Out(owner, _) | Knob::OutPan(owner, _) => owner,
            Knob::MasterVolume | Knob::MasterPan => None,
        }
    }
}

/// A fader held or let go: while it's held what it moves doesn't rest, and once it's let go
/// it rests at once.
fn surface_touch(turns: &mut [Turn], touched: &mut Vec<Option<TrackId>>, fader: Option<TrackId>, on: bool) {
    touched.retain(|f| *f != fader);
    if on {
        touched.push(fader);
    }
    for x in turns.iter_mut().filter(|x| x.knob.track() == fader) {
        x.held = on;
        if !on {
            x.last = f64::NEG_INFINITY;
        }
    }
}

/// The link a family of surfaces shares, made when it's first needed.
fn link_of(links: &mut Vec<(u8, Link)>, family: u8) -> &mut Link {
    let k = match links.iter().position(|(f, _)| *f == family) {
        Some(k) => k,
        None => {
            links.push((family, Link::default()));
            links.len() - 1
        }
    };
    &mut links[k].1
}

/// Move each family's shared bank to show the selected track, as REAPER's Mackie units do
/// together, and start each surface in the family that far along, past its own offset.
fn follow_links(running: &mut [Running], links: &mut Vec<(u8, Link)>, model: &Model) {
    for family in [0u8, 1] {
        let mut members = running.iter().filter(|r| r.family() == Some(family));
        let Some(first) = members.next() else { continue };
        let tracks = first.config.tracks;
        let mut follow = first.config.follow;
        let mut reach = first.config.offset as usize + first.config.bank();
        for r in members {
            follow |= r.config.follow;
            reach = reach.max(r.config.offset as usize + r.config.bank());
        }
        let order = model.order(tracks);
        let link = link_of(links, family);
        let selected = model.selected.and_then(|i| model.tracks.get(i)).map(|s| s.id);
        if follow && selected != link.followed {
            link.followed = selected;
            if let Some(at) = order.iter().position(|&i| Some(i) == model.selected)
                && !(link.start..link.start + reach).contains(&at)
            {
                link.start = at - at % reach;
            }
        }
        link.start = link.start.min(order.len().saturating_sub(1));
        for r in running.iter_mut().filter(|r| r.family() == Some(family)) {
            r.start = link.start + r.config.offset as usize;
        }
    }
}

/// Menu commands a control can be learnt for from the Preferences page, with their titles.
/// The surfaces tool maps any command.
pub const COMMANDS: &[(&str, &str)] = &[
    ("play-pause", "Play/pause"),
    ("play-stop", "Play/stop"),
    ("stop", "Stop"),
    ("record", "Record"),
    ("loop", "Repeat"),
    ("metronome", "Metronome"),
    ("count-in", "Count-in before recording"),
    ("go-start", "Go to start of project"),
    ("go-end", "Go to end of project"),
    ("rewind", "Rewind a little"),
    ("forward", "Fast forward a little"),
    ("marker-prev", "Go to previous marker or project start"),
    ("marker-next", "Go to next marker or project end"),
    ("add-marker", "Insert marker"),
    ("tap-tempo", "Tap tempo"),
    ("undo", "Undo"),
    ("redo", "Redo"),
    ("save", "Save project"),
    ("track-prev", "Go to previous track"),
    ("track-next", "Go to next track"),
    ("zoom-in", "Zoom in"),
    ("zoom-out", "Zoom out"),
    ("clear-solos", "Unsolo all tracks"),
];

/// A target as the Preferences page names it.
pub fn target_label(t: &ControlTarget) -> String {
    t.label(|id| COMMANDS.iter().find(|(c, _)| *c == id).map(|(_, title)| title.to_string()))
}

/// A Control/OSC/web page command, parsed from its id.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceCmd {
    Add(SurfaceKind),
    Refresh,
    Remove(u32),
    Input(u32, Option<String>),
    Output(u32, Option<String>),
    Follow(u32),
    Off(u32),
    Offset(u32, u16),
    Size(u32, u16),
    Tracks(u32, SurfaceTracks),
    TouchOnly(u32),
    MarkerKeys(u32),
    OwnBank(u32),
    /// Map the next control moved to this, or stop learning with none.
    Learn(u32, Option<ControlTarget>),
    MapMode(u32, usize, ControlMode),
    MapFeedback(u32, usize),
    MapRemove(u32, usize),
    /// The port a network surface listens on.
    Listen(u32, u16),
    /// The OSC device's address feedback goes to, or none for whoever last sent.
    Host(u32, Option<String>),
    /// The OSC device's port feedback goes to.
    Send(u32, u16),
    /// The OSC pattern, by name, or none for the built-in one.
    Pattern(u32, Option<String>),
    /// Ask for a REAPER `.ReaperOSC` file to read into a pattern of ours for this surface.
    Import(u32),
    /// Open the folder of OSC patterns.
    PatternFolder,
    /// Let the web interface answer other machines on the network.
    Lan(u32),
    /// The web interface's `user:password`, or none.
    Login(u32, Option<String>),
    /// The web interface's login's username, keeping its password.
    User(u32, String),
    /// The web interface's login's password, keeping its username.
    Password(u32, String),
}

/// A `user:password` login's two halves, empty for none.
fn login_parts(login: Option<&str>) -> (&str, &str) {
    login.map_or(("", ""), |l| l.split_once(':').unwrap_or((l, "")))
}

/// A login from its two halves, none when both are empty.
fn login_of(user: &str, password: &str) -> Option<String> {
    (!user.is_empty() || !password.is_empty()).then(|| format!("{user}:{password}"))
}

/// The offsets and bank sizes the page offers.
const OFFSETS: [u16; 9] = [0, 8, 16, 24, 32, 48, 64, 96, 128];
const SIZES: [u16; 6] = [1, 4, 8, 16, 24, 32];

impl SurfaceCmd {
    pub fn parse(id: &str) -> Option<SurfaceCmd> {
        if id == "surfaces-refresh" {
            return Some(SurfaceCmd::Refresh);
        }
        if id == "surfaces-osc-folder" {
            return Some(SurfaceCmd::PatternFolder);
        }
        let rest = id.strip_prefix("surface-")?;
        if let Some(kind) = rest.strip_prefix("add-") {
            return SurfaceKind::parse(kind).map(SurfaceCmd::Add);
        }
        let (n, what) = rest.split_once('-')?;
        let n: u32 = n.parse().ok()?;
        Some(match what {
            "remove" => SurfaceCmd::Remove(n),
            "follow" => SurfaceCmd::Follow(n),
            "off" => SurfaceCmd::Off(n),
            "touch-only" => SurfaceCmd::TouchOnly(n),
            "marker-keys" => SurfaceCmd::MarkerKeys(n),
            "own-bank" => SurfaceCmd::OwnBank(n),
            "learn-cancel" => SurfaceCmd::Learn(n, None),
            w if w.starts_with("learn-") => SurfaceCmd::Learn(n, Some(ControlTarget::parse(&w[6..])?)),
            w if w.starts_with("map-") => {
                let (k, what) = w[4..].split_once('-')?;
                let k: usize = k.parse().ok()?;
                match what {
                    "feedback" => SurfaceCmd::MapFeedback(n, k),
                    "remove" => SurfaceCmd::MapRemove(n, k),
                    m => SurfaceCmd::MapMode(n, k, ControlMode::parse(m.strip_prefix("mode-")?)?),
                }
            }
            "in-none" => SurfaceCmd::Input(n, None),
            "out-none" => SurfaceCmd::Output(n, None),
            w if w.starts_with("in:") => SurfaceCmd::Input(n, Some(w[3..].to_string())),
            w if w.starts_with("out:") => SurfaceCmd::Output(n, Some(w[4..].to_string())),
            w if w.starts_with("offset-") => SurfaceCmd::Offset(n, w[7..].parse().ok()?),
            w if w.starts_with("size-") => SurfaceCmd::Size(n, w[5..].parse().ok().filter(|s| *s > 0)?),
            w if w.starts_with("tracks-") => SurfaceCmd::Tracks(n, SurfaceTracks::parse(&w[7..])?),
            "lan" => SurfaceCmd::Lan(n),
            "import" => SurfaceCmd::Import(n),
            "pattern-default" => SurfaceCmd::Pattern(n, None),
            w if w.starts_with("pattern:") => SurfaceCmd::Pattern(n, Some(w[8..].to_string())),
            w if w.starts_with("listen:") => SurfaceCmd::Listen(n, w[7..].trim().parse().ok().filter(|p| *p > 0)?),
            w if w.starts_with("send:") => SurfaceCmd::Send(n, w[5..].trim().parse().ok().filter(|p| *p > 0)?),
            w if w.starts_with("host:") => SurfaceCmd::Host(n, Some(w[5..].trim()).filter(|h| !h.is_empty()).map(str::to_string)),
            w if w.starts_with("login:") => SurfaceCmd::Login(n, Some(&w[6..]).filter(|l| !l.is_empty()).map(str::to_string)),
            w if w.starts_with("user:") => SurfaceCmd::User(n, w[5..].to_string()),
            w if w.starts_with("password:") => SurfaceCmd::Password(n, w[9..].to_string()),
            _ => return None,
        })
    }

    pub fn run(self, s: &mut State) {
        match self {
            SurfaceCmd::Add(kind) => {
                s.add_surface(kind);
            }
            SurfaceCmd::Refresh => s.refresh_surfaces(),
            SurfaceCmd::Remove(n) => {
                s.remove_surface(n);
            }
            SurfaceCmd::Input(n, port) => {
                s.change_surface(n, |c| c.input = port);
            }
            SurfaceCmd::Output(n, port) => {
                s.change_surface(n, |c| c.output = port);
            }
            SurfaceCmd::Follow(n) => {
                s.change_surface(n, |c| c.follow = !c.follow);
            }
            SurfaceCmd::Off(n) => {
                s.change_surface(n, |c| c.off = !c.off);
            }
            SurfaceCmd::Offset(n, offset) => {
                s.change_surface(n, |c| c.offset = offset);
            }
            SurfaceCmd::Size(n, size) => {
                s.change_surface(n, |c| c.size = Some(size));
            }
            SurfaceCmd::Tracks(n, tracks) => {
                s.change_surface(n, |c| c.tracks = tracks);
            }
            SurfaceCmd::TouchOnly(n) => {
                s.change_surface(n, |c| c.touch_only = !c.touch_only);
            }
            SurfaceCmd::MarkerKeys(n) => {
                s.change_surface(n, |c| c.marker_keys = !c.marker_keys);
            }
            SurfaceCmd::OwnBank(n) => {
                s.change_surface(n, |c| c.own_bank = !c.own_bank);
            }
            SurfaceCmd::Learn(n, target) => s.surfaces.learning = target.filter(|_| s.settings.surfaces.iter().any(|c| c.id == n)).map(|t| (n, t)),
            SurfaceCmd::MapMode(n, k, mode) => {
                s.change_surface(n, |c| c.mappings.get_mut(k).into_iter().for_each(|m| m.mode = mode));
            }
            SurfaceCmd::MapFeedback(n, k) => {
                s.change_surface(n, |c| c.mappings.get_mut(k).into_iter().for_each(|m| m.feedback = !m.feedback));
            }
            SurfaceCmd::MapRemove(n, k) => {
                s.change_surface(n, |c| {
                    if k < c.mappings.len() {
                        c.mappings.remove(k);
                    }
                });
            }
            SurfaceCmd::Listen(n, port) => {
                s.change_surface(n, |c| c.net.listen = Some(port).filter(|&p| p != c.kind.default_listen()));
            }
            SurfaceCmd::Host(n, host) => {
                s.change_surface(n, |c| c.net.host = host);
            }
            SurfaceCmd::Send(n, port) => {
                s.change_surface(n, |c| c.net.send = Some(port).filter(|&p| p != daw_core::control_surface::OSC_SEND));
            }
            SurfaceCmd::Pattern(n, name) => {
                s.change_surface(n, |c| c.net.pattern = name);
            }
            SurfaceCmd::Lan(n) => {
                s.change_surface(n, |c| c.net.lan = !c.net.lan);
            }
            SurfaceCmd::Login(n, login) => {
                s.change_surface(n, |c| c.net.login = login);
            }
            SurfaceCmd::User(n, user) => {
                s.change_surface(n, |c| c.net.login = login_of(&user, login_parts(c.net.login.as_deref()).1));
            }
            SurfaceCmd::Password(n, password) => {
                s.change_surface(n, |c| c.net.login = login_of(login_parts(c.net.login.as_deref()).0, &password));
            }
            SurfaceCmd::Import(_) | SurfaceCmd::PatternFolder => {}
        }
    }
}

/// A port picker: none, then each port there is, with the one in use kept even when it's gone.
fn ports_menu(prefix: &str, ports: &[String], current: Option<&str>) -> PopupMenu {
    let gone = current.filter(|c| !ports.iter().any(|p| p == c));
    let options = std::iter::once((format!("{prefix}-none"), "None".to_string())).chain(ports.iter().map(String::as_str).chain(gone).map(|p| (format!("{prefix}:{p}"), p.to_string())));
    PopupMenu::picker(options, &current.map_or(format!("{prefix}-none"), |p| format!("{prefix}:{p}")))
}

/// The Control/OSC/web page of Preferences: adding surfaces, then each one's settings.
pub fn rows(s: &State) -> Vec<Row> {
    let kinds = SurfaceKind::ALL.into_iter().fold(PopupMenu::new(), |m, k| m.item(PopupItem::new(format!("surface-add-{}", k.key()), k.label())));
    let mut rows = vec![
        Row::Group("Control surfaces"),
        Row::Choice { title: "Add".into(), menu: kinds, enabled: true },
        Row::Button { id: "surfaces-refresh".into(), title: "Refresh all surfaces".into(), enabled: !s.settings.surfaces.is_empty() },
        Row::Note("A surface's MIDI input is kept from tracks: they don't record or play from it."),
    ];
    if s.settings.surfaces.is_empty() {
        return rows;
    }
    let ports = s.surfaces.ports();
    let (inputs, outputs) = (&ports.inputs, &ports.outputs);
    for c in &s.settings.surfaces {
        if c.kind.network() {
            net_rows(s, c, &mut rows);
            continue;
        }
        let id = c.id;
        let pick = |what: &str, k: &str| format!("surface-{id}-{what}-{k}");
        let mut offsets: Vec<u16> = OFFSETS.to_vec();
        if !offsets.contains(&c.offset) {
            offsets.push(c.offset);
            offsets.sort_unstable();
        }
        let offsets = PopupMenu::picker(offsets.into_iter().map(|o| (pick("offset", &o.to_string()), if o == 0 { "None".to_string() } else { format!("{o} tracks") })), &pick("offset", &c.offset.to_string()));
        let bank = c.bank() as u16;
        let sizes = PopupMenu::picker(SIZES.into_iter().chain((!SIZES.contains(&bank)).then_some(bank)).map(|n| (pick("size", &n.to_string()), format!("{n} tracks"))), &pick("size", &bank.to_string()));
        let tracks = PopupMenu::picker(SurfaceTracks::ALL.map(|t| (pick("tracks", t.key()), t.label().to_string())), &pick("tracks", c.tracks.key()));
        rows.extend([
            Row::Group(c.kind.label()),
            Row::Text(format!("Surface {id}: {}", s.surfaces.status(c))),
            Row::Choice { title: "MIDI input".into(), menu: ports_menu(&format!("surface-{id}-in"), inputs, c.input.as_deref()), enabled: true },
            Row::Choice { title: "MIDI output".into(), menu: ports_menu(&format!("surface-{id}-out"), outputs, c.output.as_deref()), enabled: true },
            Row::Choice { title: "Tracks".into(), menu: tracks, enabled: true },
            Row::Choice { title: "Surface offset".into(), menu: offsets, enabled: true },
            Row::Choice { title: "Tracks at once".into(), menu: sizes, enabled: c.kind.fixed_bank().is_none() },
            Row::Toggle { id: format!("surface-{id}-follow"), title: "Follow the selected track".into(), on: c.follow, enabled: true },
            Row::Toggle { id: format!("surface-{id}-off"), title: "Turned off".into(), on: c.off, enabled: true },
        ]);
        kind_rows(s, c, &mut rows);
        rows.push(Row::Button { id: format!("surface-{id}-remove"), title: "Remove".into(), enabled: true });
    }
    rows
}

/// The rows a kind of surface has of its own: Mackie's options, and the mappings a generic
/// controller works by (which a Mackie's buttons can have too).
fn kind_rows(s: &State, c: &ControlSurface, rows: &mut Vec<Row>) {
    let id = c.id;
    let toggle = |what: &str, title: &str, on: bool| Row::Toggle { id: format!("surface-{id}-{what}"), title: title.into(), on, enabled: true };
    let mackie = matches!(c.kind, SurfaceKind::MackieControl | SurfaceKind::MackieExtender);
    if mackie {
        rows.push(toggle("touch-only", "Faders move only while touched", c.touch_only));
        rows.push(toggle("marker-keys", "F1 to F8 go to markers", c.marker_keys));
    }
    if c.kind.links() {
        rows.push(toggle("own-bank", "Bank on its own, not with the others", c.own_bank));
    }
    if !mackie && c.kind != SurfaceKind::GenericMidi {
        return;
    }
    if mackie {
        rows.push(Row::Note("A button mapped below does what it's mapped to rather than its own job."));
    }
    for (k, m) in c.mappings.iter().enumerate() {
        let key = |what: &str| format!("surface-{id}-map-{k}-{what}");
        let menu = PopupMenu::picker(ControlMode::ALL.map(|mode| (key(&format!("mode-{}", mode.key())), mode.label().to_string())), &key(&format!("mode-{}", m.mode.key())))
            .separator()
            .item(PopupItem::new(key("feedback"), "Send values back").checked(m.feedback))
            .item(PopupItem::new(key("remove"), "Remove"));
        rows.push(Row::Choice { title: format!("{}: {}", m.control.label(), target_label(&m.target)), menu, enabled: true });
    }
    match &s.surfaces.learning {
        Some((n, target)) if *n == id => {
            rows.push(Row::Text(format!("Move a control on the device to map it to {}", target_label(target))));
            rows.push(Row::Button { id: format!("surface-{id}-learn-cancel"), title: "Stop learning".into(), enabled: true });
        }
        _ => rows.push(Row::Choice { title: "Learn a control".into(), menu: learn_menu(id, c.bank()), enabled: true }),
    }
}

/// What a control can be learnt for, each item starting to learn it.
fn learn_menu(id: u32, bank: usize) -> PopupMenu {
    let item = |t: ControlTarget| PopupItem::new(format!("surface-{id}-learn-{}", t.key()), target_label(&t));
    let slots = |f: fn(Option<u16>) -> ControlTarget| (0..bank as u16).fold(PopupMenu::new().item(item(f(None))).separator(), |m, k| m.item(item(f(Some(k)))));
    let numbered = |f: fn(u16) -> ControlTarget| (0..bank as u16).fold(PopupMenu::new(), |m, k| m.item(item(f(k))));
    let navigate = [ControlTarget::Bank { by: -1 }, ControlTarget::Bank { by: 1 }, ControlTarget::Track { by: -1 }, ControlTarget::Track { by: 1 }, ControlTarget::Page { by: -1 }, ControlTarget::Page { by: 1 }, ControlTarget::Fx { by: -1 }, ControlTarget::Fx { by: 1 }];
    let commands = COMMANDS.iter().fold(PopupMenu::new(), |m, (c, _)| m.item(item(ControlTarget::Command { id: c.to_string() })));
    PopupMenu::new()
        .submenu("Volume", slots(|slot| ControlTarget::Volume { slot }))
        .submenu("Pan", slots(|slot| ControlTarget::Pan { slot }))
        .submenu("Mute", slots(|slot| ControlTarget::Mute { slot }))
        .submenu("Solo", slots(|slot| ControlTarget::Solo { slot }))
        .submenu("Record arm", slots(|slot| ControlTarget::Arm { slot }))
        .submenu("Select track", numbered(|slot| ControlTarget::Select { slot }))
        .item(item(ControlTarget::MasterVolume))
        .submenu("Effect parameter", numbered(|slot| ControlTarget::Param { slot }))
        .submenu("Navigate", navigate.into_iter().fold(PopupMenu::new(), |m, t| m.item(item(t))))
        .submenu("Command", commands)
}

/// An OSC or web surface's rows: its ports, its device or login, and for OSC its pattern and
/// bank.
fn net_rows(s: &State, c: &ControlSurface, rows: &mut Vec<Row>) {
    let id = c.id;
    let field = |what: &str, title: &str, value: String| Row::Field { id: format!("surface-{id}-{what}"), title: title.into(), value, secret: false };
    rows.extend([Row::Group(c.kind.label()), Row::Text(format!("Surface {id}: {}", s.surfaces.status(c)))]);
    match c.kind {
        SurfaceKind::Web => {
            let (user, password) = login_parts(c.net.login.as_deref());
            rows.extend([
                field("listen", "Port", c.listen().to_string()),
                Row::Toggle { id: format!("surface-{id}-lan"), title: "Allow other machines on the network".into(), on: c.net.lan, enabled: true },
                field("user", "Username (empty with no password for no login)", user.to_string()),
                Row::Field { id: format!("surface-{id}-password"), title: "Password".into(), value: password.to_string(), secret: true },
            ]);
        }
        _ => {
            let pick = |what: &str, k: &str| format!("surface-{id}-{what}-{k}");
            let names = osc::pattern::names();
            let options = std::iter::once((format!("surface-{id}-pattern-default"), "Default (built in)".to_string())).chain(names.iter().chain(c.net.pattern.as_ref().filter(|p| !names.contains(p))).map(|n| (format!("surface-{id}-pattern:{n}"), n.clone())));
            let patterns = PopupMenu::picker(options, &c.net.pattern.as_ref().map_or(format!("surface-{id}-pattern-default"), |n| format!("surface-{id}-pattern:{n}")));
            let bank = c.bank() as u16;
            let sizes = PopupMenu::picker(SIZES.into_iter().chain((!SIZES.contains(&bank)).then_some(bank)).map(|n| (pick("size", &n.to_string()), format!("{n} tracks"))), &pick("size", &bank.to_string()));
            let tracks = PopupMenu::picker(SurfaceTracks::ALL.map(|t| (pick("tracks", t.key()), t.label().to_string())), &pick("tracks", c.tracks.key()));
            rows.extend([
                field("listen", "Local listen port", c.listen().to_string()),
                field("host", "Device address (empty: whoever last sent)", c.net.host.clone().unwrap_or_default()),
                field("send", "Device port", c.send().to_string()),
                Row::Choice { title: "Pattern".into(), menu: patterns, enabled: true },
                Row::Button { id: format!("surface-{id}-import"), title: "Import a REAPER pattern (.ReaperOSC)…".into(), enabled: true },
                Row::Button { id: "surfaces-osc-folder".into(), title: "Open the OSC patterns folder".into(), enabled: true },
                Row::Choice { title: "Tracks".into(), menu: tracks, enabled: true },
                Row::Choice { title: "Tracks and parameters at once".into(), menu: sizes, enabled: true },
                Row::Toggle { id: format!("surface-{id}-follow"), title: "Follow the selected track".into(), on: c.follow, enabled: true },
            ]);
        }
    }
    rows.extend([
        Row::Toggle { id: format!("surface-{id}-off"), title: "Turned off".into(), on: c.off, enabled: true },
        Row::Button { id: format!("surface-{id}-remove"), title: "Remove".into(), enabled: true },
    ]);
}

impl State {
    /// Ask for a REAPER `.ReaperOSC` file and use it, read into a pattern of ours, on surface
    /// `id`.
    pub fn pick_osc_pattern(&mut self, id: u32, tx: &mut rune_ui::Tx) {
        let options = rune_ui::FileDialogOptions { title: "Import a REAPER OSC pattern".into(), filters: vec![("REAPER OSC pattern".into(), vec!["ReaperOSC".into()])], ..rune_ui::FileDialogOptions::default() };
        tx.open_file(options, move |s: &mut State, r, _| {
            if let Some(p) = s.chosen(r) {
                s.import_osc_pattern(id, &p);
            }
        });
    }

    /// Read a REAPER `.ReaperOSC` file into a pattern of ours and use it on surface `id`.
    pub fn import_osc_pattern(&mut self, id: u32, path: &std::path::Path) -> Option<String> {
        match osc::pattern::import_reaper(path) {
            Ok(name) => {
                self.change_surface(id, |c| c.net.pattern = Some(name.clone()));
                self.notice = Some(format!("Read {} into the OSC pattern {name}", path.display()));
                Some(name)
            }
            Err(e) => {
                self.notice = Some(e);
                None
            }
        }
    }
}

/// The OSC patterns folder, made with the built-in pattern in it to copy from.
pub fn pattern_folder() -> Option<std::path::PathBuf> {
    let dir = osc::pattern::folder()?;
    std::fs::create_dir_all(&dir).ok()?;
    let default = dir.join("Default.yaml");
    if !default.exists() {
        let _ = std::fs::write(default, osc::pattern::DEFAULT);
    }
    Some(dir)
}

#[cfg(test)]
mod tests;
