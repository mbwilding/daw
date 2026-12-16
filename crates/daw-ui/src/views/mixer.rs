use super::{DragFrom, menus};
use crate::app::State;
use crate::kit::{self, Gesture, Meter, Palette, caption, icon, meter, scale};
use crate::theme::*;
use daw_core::{Chans, Edit, FxSlot, PluginFormat, SendId, Track, TrackId, TrackSend};
use rune_ui::{Color, Drag, DragPayload, El, LineCap, Path, PayloadDragOutcome, PayloadHover, Shape, Tx, canvas, col, el, row, text};

const GAP: f32 = 8.0;
pub const FADER_H: f32 = 196.0;
const DOCK_FADER_H: f32 = 110.0;
/// How tall the docked mixer must be to show the routing band, sends and every insert.
const ROOMY_H: f32 = 560.0;
/// Keep routing available below the editing toolbar, with fewer visible inserts.
const ROUTING_H: f32 = 472.0;
/// Below this a fader is too short for its dB scale to read.
const SCALE_MIN_H: f32 = 150.0;

/// How the strips are laid out: on the mixer screen, or docked under the arrange view, where
/// the same strips leave out what doesn't fit.
#[derive(Clone, Copy)]
pub struct Geo {
    pub w: f32,
    pub(super) viewport: f32,
    pub band_h: f32,
    pub fader_h: f32,
    pub from: DragFrom,
    /// Inserts shown before the list scrolls.
    pub inserts: usize,
    pub sends: bool,
    /// The height the mixer has, so strips fill it when they fit and scroll when they don't.
    pub height: f32,
    /// The master strip comes before the tracks.
    pub master_left: bool,
    /// The master strip shows.
    pub master: bool,
}

impl Geo {
    pub fn fit(size: Option<[f32; 2]>, fader_h: Option<f32>, tracks: usize) -> Self {
        let [width, height] = size.unwrap_or([1408.0, 780.0]);
        let n = tracks as f32;
        let avail = width - 32.0 - GAP * n;
        let w = (avail / (n + 1.0)).clamp(116.0, 132.0);
        Geo { w, viewport: width, band_h: (height * 0.16).clamp(124.0, 260.0), fader_h: fader_h.unwrap_or(FADER_H).max(40.0), from: DragFrom::Mixer, inserts: 4, sends: true, height, master_left: false, master: true }
    }

    /// Docked under the arrange view: laid out as in a window of its own when the panel is
    /// tall enough, and trimmed to the faders when it isn't.
    pub fn docked(size: Option<[f32; 2]>, fader_h: Option<f32>, tracks: usize) -> Self {
        if let Some([_, h]) = size && h >= ROUTING_H {
            return Geo { from: DragFrom::Dock, inserts: if h < ROOMY_H { 2 } else { 4 }, ..Geo::fit(size, fader_h, tracks) };
        }
        let tight = size.is_some_and(|[_, h]| h < 300.0);
        Geo { fader_h: fader_h.unwrap_or(DOCK_FADER_H).max(40.0), from: DragFrom::Dock, inserts: if tight { 0 } else { 2 }, sends: false, ..Geo::fit(size, None, tracks) }
    }

    fn docked_here(&self) -> bool {
        self.from == DragFrom::Dock
    }

    /// Keys for this layout, so the screen and the dock never share one.
    fn key(&self, k: &str) -> String {
        if self.docked_here() { format!("dock-{k}") } else { k.to_string() }
    }

    /// `key` for a part of a strip, as `what-strip`.
    fn part(&self, what: &str, strip: &str) -> String {
        if self.docked_here() { format!("dock-{what}-{strip}") } else { format!("{what}-{strip}") }
    }

    fn width(&self, n: usize) -> f32 {
        n as f32 * (self.w + GAP) + if self.master { self.w } else { 0.0 }
    }

    fn center(&self, i: Option<usize>, n: usize) -> f32 {
        match i {
            Some(i) => self.center_at(i as f32),
            None if !self.master => n as f32 * (self.w + GAP),
            None if self.master_left => self.w / 2.0,
            None => n as f32 * (self.w + GAP) + self.w / 2.0,
        }
    }

    /// Where the first track strip starts.
    fn lead(&self) -> f32 {
        if self.master_left && self.master { self.w + GAP } else { 0.0 }
    }

    /// The middle of a strip at a slot that may be between two while it moves.
    fn center_at(&self, slot: f32) -> f32 {
        self.lead() + slot * (self.w + GAP) + self.w / 2.0
    }

    // Set the leading inset explicitly. Centering an overflowing scroll container
    // can otherwise put the first strip outside the reachable scroll range.
    fn inset(self, s: &State, tracks: &[&Track], empty_hint: bool) -> f32 {
        if !s.settings.mixer_center { return 16.; }
        let spacers = tracks.iter().filter_map(|t| t.spacer).map(|w| w.min(MAX_MIXER_SPACER)).sum::<f32>();
        let hint = if empty_hint && tracks.is_empty() { GAP + 360. } else { 0. };
        let count = tracks.len() + usize::from(self.master);
        let content = count as f32 * self.w + count.saturating_sub(1) as f32 * GAP + spacers + hint;
        ((self.viewport - content) / 2.).max(16.)
    }

    fn arranged(self, s: &State) -> Self {
        Geo { master_left: s.settings.master_left(), master: !s.project.master.hide_in_mixer, ..self }
    }
}

pub fn format_color(f: PluginFormat) -> Color {
    match f {
        PluginFormat::Builtin => TEAL(),
        PluginFormat::Clap => CYAN(),
        PluginFormat::Vst3 => VIOLET(),
        PluginFormat::Au => AMBER(),
        PluginFormat::Vst2 => ORANGE(),
        PluginFormat::Js => JS(),
    }
}

fn subtitle(s: &State, t: &Track) -> String {
    let to = s.output_summary(t);
    match s.project.children(t.id).count() {
        0 => format!("→ {to}"),
        n => format!("Folder · {n} → {to}"),
    }
}

/// Keep the count outside the truncated text so even long names show extra routes.
pub(super) fn master_output_label(s: &State, font: rune_ui::TextStyle) -> El {
    let (name, extra) = s.master_summary();
    let outputs = &s.project.master.outputs;
    let help = if outputs.is_empty() {
        "No output".into()
    } else {
        outputs.iter().map(|o| s.pair_detail(o.pair)).collect::<Vec<_>>().join("\n")
    };
    row().center_y().gap(3.).min_w(0.)
        .child(text(format!("→ {name}")).font(font).color(FAINT()).truncate().min_w(0.))
        .children((extra > 0).then(|| text(format!("+{extra}")).font(font).color(DIM())))
        .help(help)
}

/// The strip's subtitle, saying where it plays: click it to choose.
fn output_line(sub: El, id: Option<TrackId>, name: &str, key: String) -> El {
    let face = sub.key(key.as_str()).role("button").label(format!("{name} output")).hover_fill(fg(0.08)).radius(4.0);
    let menu = move |s: &State| match id {
        Some(id) => s.project.track(id).map_or_else(rune_ui::PopupMenu::new, |t| s.output_menu(t)),
        None => s.master_output_menu(),
    };
    kit::on_menu(face, key, menu, move |s: &mut State, p| match id {
        Some(id) => s.pick_output(id, p),
        None => s.pick_master_output(p),
    })
}

/// Which cable is being dragged: a new send, one of the track's sends, or its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteWire {
    New,
    Send(SendId),
    Output,
}

/// A routing cable carried by the pointer, from track `from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteDrag {
    pub from: TrackId,
    pub wire: RouteWire,
}

impl State {
    /// Plug cable `d` into track `to`, or the master when `None`.
    pub fn route_to(&mut self, d: RouteDrag, to: Option<TrackId>) {
        let Some(t) = self.project.track(d.from) else { return };
        if to == Some(d.from) {
            return;
        }
        let parent = t.parent;
        let result = match (d.wire, to) {
            (RouteWire::Output, None) if parent.is_some() => Ok(("Play into the master", Edit::Parent { id: d.from, parent: None })),
            (RouteWire::Output, None) => return,
            (RouteWire::Output, Some(f)) if parent == Some(f) => return,
            (RouteWire::Output, Some(f)) if !self.project.is_folder(f) => Err("Only a folder or the master takes a track's output. Drag from I/O to send to it instead"),
            (RouteWire::Output, Some(f)) if self.project.feeds(f, d.from) || self.project.is_ancestor(d.from, f) => Err("That would feed the track back into itself"),
            (RouteWire::Output, Some(f)) => Ok(("Play into folder", Edit::Parent { id: d.from, parent: Some(f) })),
            (_, None) => Err("Sends go to tracks. Every track already reaches the master"),
            (_, Some(x)) if self.project.feeds(x, d.from) => Err("That would feed the track back into itself"),
            (RouteWire::Send(k), Some(x)) if t.send(k).is_some_and(|s| s.to == x) => return,
            (RouteWire::New, Some(x)) => Ok(("Add send", Edit::PutSend { id: d.from, index: None, send: Box::new(TrackSend::new(x)) })),
            (RouteWire::Send(k), Some(x)) => match self.send_edit(d.from, k, |s| s.to = x) {
                Some(e) => Ok(("Move send", e)),
                None => return,
            },
        };
        match result {
            Ok((label, e)) => self.edit(label, e),
            Err(why) => self.notice = Some(why.into()),
        }
    }

    /// A cable let go away from every strip: a send pulled out is removed.
    fn route_dropped(&mut self, d: RouteDrag, outcome: PayloadDragOutcome) {
        self.route_drag = None;
        self.route_hover = None;
        if let (RouteWire::Send(k), PayloadDragOutcome::Cancelled | PayloadDragOutcome::ReleasedOutside { .. }) = (d.wire, outcome)
        {
            self.remove_send(d.from, k);
        }
    }

    /// Send `k` of track `id` changed by `f`, as an edit.
    pub fn send_edit(&self, id: TrackId, k: SendId, f: impl FnOnce(&mut TrackSend)) -> Option<Edit> {
        let saved = self.project.track(id)?.send(k)?;
        let mut send = self.autorec.send(id, saved).into_owned();
        f(&mut send);
        // A routing edit must never commit a latched preview.
        let mut routing = send.clone();
        routing.level_db = saved.level_db;
        routing.pan = saved.pan;
        routing.mute = saved.mute;
        if routing != *saved { send = routing; }
        Some(Edit::PutSend { id, index: None, send: Box::new(send) })
    }

    /// Take away send `k` of track `id`.
    pub fn remove_send(&mut self, id: TrackId, k: SendId) {
        if self.project.track(id).and_then(|t| t.send(k)).is_some() {
            self.edit("Remove send", Edit::DropSend { id, send: k });
        }
    }

    /// Send track `id` to `to` as well.
    pub fn add_send(&mut self, id: TrackId, to: TrackId) {
        self.edit("Add send", Edit::PutSend { id, index: None, send: Box::new(TrackSend::new(to)) });
    }
}

/// Makes `e` carry cable `d` when dragged.
fn cable(e: El, d: RouteDrag, label: String) -> El {
    e.drag_payload(d)
        .drag_preview_label(label)
        .on_payload_drag_start(move |s: &mut State, _: &DragPayload, _: &mut Tx| s.route_drag = Some(d))
        .on_payload_drag_end(move |s: &mut State, outcome, _: &mut Tx| s.route_dropped(d, outcome))
}

/// Makes `e` take cables plugged into track `to` (the master when `None`) and devices.
fn socket(e: El, to: Option<TrackId>) -> El {
    let target = to.map_or(super::devices::Target::Master, super::devices::Target::Track);
    e.accepts_payload(|_: &State, p: &DragPayload| p.is::<RouteDrag>() || p.is::<super::devices::DeviceDrag>())
        .on_payload_drop(move |s: &mut State, p: &DragPayload, _, _| {
            if let Some(d) = p.downcast_ref::<RouteDrag>() {
                s.route_hover = None;
                s.route_to(*d, to);
            } else if let Some(d) = p.downcast_ref::<super::devices::DeviceDrag>() {
                s.device_hover = None;
                s.drop_device(target, &d.0);
            }
        })
        .on_payload_hover(move |s: &mut State, h: &PayloadHover, _| {
            if h.payload().is::<RouteDrag>() {
                if h.over() {
                    s.route_hover = Some(to);
                } else if s.route_hover == Some(to) {
                    s.route_hover = None;
                }
            } else {
                super::devices::hover(s, target, h);
            }
        })
}

/// Whether the track is mono or stereo, and the switch between them.
fn mono_switch(t: &Track, name: &str, key: String) -> El {
    let (id, mono) = (t.id, t.mono);
    row()
        .key(key)
        .w(38.0)
        .h(18.0)
        .center()
        .radius(5.0)
        .fill(if mono { CYAN().alpha(0.16) } else { fg(0.05) })
        .border(1.0, if mono { CYAN().alpha(0.6) } else { fg(0.1) })
        .hover_fill(fg(0.12))
        .role("switch")
        .label(format!("{name} mono"))
        .help(if mono { "Mono: the items and input are mixed to one channel, and pan places them. Click for stereo" } else { "Stereo: pan balances the two sides. Click to make the track mono" })
        .child(text(if mono { "MONO" } else { "ST" }).font(SCALE).color(if mono { accent_text(CYAN()) } else { DIM() }))
        .on_press(move |s: &mut State| s.toggle_track(id, "Mono"))
}

/// The handle a strip's cables are pulled from: drag it onto another strip to send there,
/// click it for the strip's routing, or right click it to add a send, receive or output. The
/// master's only opens its outputs.
fn io_handle(id: Option<TrackId>, name: &str, key: String) -> El {
    let face = row()
        .key(key.clone())
        .h(18.0)
        .px(6.0)
        .center()
        .radius(5.0)
        .fill(fg(0.05))
        .border(1.0, fg(0.1))
        .hover_fill(fg(0.12))
        .role("button")
        .label(format!("{name} routing"))
        .help(if id.is_some() { "Click for routing, right click to add a send, receive or output, or drag onto another strip to send there" } else { "Click for the master's outputs, right click to add one" })
        .child(text("I/O").font(SCALE).color(DIM()))
        .on_press(move |s: &mut State| s.io_window = Some(id))
        .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| super::track_io::add_menu(s, id, at, tx));
    match id {
        Some(id) => cable(face, RouteDrag { from: id, wire: RouteWire::New }, format!("Send from {name}")),
        None => face,
    }
}

/// What a routing cable carries, which sets how it's drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    /// The track playing into its folder or the master: thick and solid.
    Output,
    /// A send: thin and solid.
    Send,
    /// The track keying effect `fx` of the receiving chain: dashed.
    Key(usize),
    /// A plugin's extra output played on another track: a double line.
    Tap,
}

/// A routing link: from a strip to its folder or the master, a send, a side chain key or a
/// plugin output played elsewhere. A track playing straight to a device output has no output
/// wire. Cables landing anywhere but the strip's main input carry a `land` label there.
struct Wire {
    from: usize,
    to: Option<usize>,
    kind: Kind,
    /// The cable's plug carries this when dragged; keys and taps change in their effect.
    drag: Option<RouteWire>,
    color: Color,
    land: Option<String>,
    route: String,
    /// How many cables like it between the same strips come before it, so their plugs sit
    /// apart.
    nth: usize,
    plug: super::chans::Plug,
}

fn wires(s: &State, shown: &[&Track]) -> Vec<Wire> {
    let slots: std::collections::HashMap<TrackId, usize> = shown.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let slot = |id: TrackId| slots.get(&id).copied();
    let name = |to: Option<usize>| to.map_or("Master", |i| shown[i].name.as_str());
    let mut out = Vec::new();
    for (i, t) in shown.iter().enumerate() {
        let c = track_rgb(t.color);
        if t.parent_send {
            let to = t.parent.and_then(slot);
            let land = super::chans::landing(to.map(|j| shown[j]), Chans { to: if to.is_some() { t.parent_chans.to } else { 0 }, ..t.parent_chans });
            let route = match &land {
                Some(l) => format!("{} → {}, {l}", t.name, name(to)),
                None => format!("{} → {}", t.name, name(to)),
            };
            out.push(Wire { from: i, to, kind: Kind::Output, drag: Some(RouteWire::Output), color: c, land, route, nth: 0, plug: super::chans::Plug::Output(t.id) });
        }
        for (k, x) in t.sends.iter().enumerate() {
            if let Some(to) = slot(x.to) {
                let pairs = super::chans::landing(Some(shown[to]), x.chans);
                let tags: Vec<String> = x.tags().map(str::to_string).chain(pairs.clone()).collect();
                let land = (!tags.is_empty()).then(|| tags.join(" "));
                let nth = t.sends[..k].iter().filter(|y| y.to == x.to && y.tags().eq(x.tags()) && y.chans == x.chans).count();
                let route = match &pairs {
                    Some(p) => format!("{} → {}, {}, {p}", t.name, name(Some(to)), send_text(x)),
                    None => format!("{} → {}, {}", t.name, name(Some(to)), send_text(x)),
                };
                out.push(Wire { from: i, to: Some(to), kind: Kind::Send, drag: Some(RouteWire::Send(x.id)), color: c, land, route, nth, plug: super::chans::Plug::Send(t.id, x.id) });
            }
        }
    }
    let chains = shown.iter().enumerate().map(|(i, t)| (Some(i), t.fx.as_slice())).chain([(None, s.project.master.fx.as_slice())]);
    for (to, chain) in chains {
        for (k, f) in chain.iter().enumerate() {
            if let Some(from) = f.sidechain.and_then(slot) {
                let t = shown[from];
                let key = if f.key_pair > 0 { format!("Key {}", daw_core::chans::pair_label(f.key_pair)) } else { "Key".to_string() };
                let plug = super::chans::Plug::Key(to.map(|j| shown[j].id), k);
                out.push(Wire { from, to, kind: Kind::Key(k), drag: None, color: track_rgb(t.color), land: Some(format!("{key} · {}", f.name)), route: format!("{} → {}, {}keying {}", t.name, name(to), if f.key_pair > 0 { format!("channels {} ", daw_core::chans::pair_label(f.key_pair)) } else { String::new() }, f.name), nth: 0, plug });
            }
        }
    }
    for (to, t) in shown.iter().enumerate() {
        let Some(o) = t.plugin_out else { continue };
        let Some(from) = slot(o.track) else { continue };
        let src = shown[from];
        let plugin = src.fx.iter().find(|f| f.id == o.fx).map_or("a plugin", |f| f.name.as_str());
        let pair = format!("{}/{}", o.pair * 2 + 1, o.pair * 2 + 2);
        out.push(Wire { from, to: Some(to), kind: Kind::Tap, drag: None, color: track_rgb(src.color), land: Some(format!("Out {pair}")), route: format!("{} → {}, {plugin} outputs {pair}", src.name, t.name), nth: 0, plug: super::chans::Plug::Tap(t.id) });
    }
    out
}

/// What a send is, in words: "send", then what's unusual about it.
pub fn send_text(x: &TrackSend) -> String {
    let audio = x.signal.audio();
    let mode = match x.mode {
        daw_core::SendMode::PostFader => None,
        daw_core::SendMode::PreFader => Some("before the fader"),
        daw_core::SendMode::PreFx => Some("before the effects"),
    };
    let signal = match x.signal {
        daw_core::SendSignal::Audio => None,
        daw_core::SendSignal::Midi => Some("MIDI only"),
        daw_core::SendSignal::Both => Some("with MIDI"),
    };
    let parts = [mode.filter(|_| audio), (x.polarity && audio).then_some("polarity flipped"), (x.mono && audio).then_some("in mono"), signal, x.mute.then_some("muted")];
    parts.into_iter().flatten().fold("send".to_string(), |s, p| format!("{s}, {p}"))
}

/// Where a cable's pill starts: right of its socket at `x`, or left of it when it would run past
/// the band's edge.
fn pill_x(label: &str, x: f32, width: f32) -> f32 {
    let w = label.chars().count() as f32 * 6.6 + 8.0;
    if x + 6.0 + w > width - 8.0 { x - 6.0 - w } else { x + 6.0 }
}

/// How far right of a strip's main input a cable with a label lands, so the usual case stays
/// clean and only the unusual ones stand apart.
const LAND: f32 = 18.0;

fn lift(x0: f32, x1: f32, g: Geo) -> f32 {
    (26.0 + (x1 - x0).abs() * 0.09).min(g.band_h - 40.0)
}

/// The point a fraction `f` along a cable from `x0` to `x1`.
fn along(x0: f32, x1: f32, f: f32, g: Geo) -> [f32; 2] {
    let u = 1.0 - f;
    let x = x0 * (u * u * u + 3.0 * u * u * f) + x1 * (3.0 * u * f * f + f * f * f);
    [x, g.band_h - 12.0 - lift(x0, x1, g) * 3.0 * u * f]
}

fn wire_shape(kind: Kind, color: Color, x0: f32, x1: f32, g: Geo, n: usize) -> Shape {
    let h = lift(x0, x1, g);
    let y = g.band_h - 12.0;
    let path = Path::new().move_to([x0, y]).cubic_to([x0, y - h], [x1, y - h], [x1, y]);
    let sh = Shape::new().view_box(g.width(n), g.band_h);
    match kind {
        Kind::Output | Kind::Send => {
            let wide = if kind == Kind::Send { 1.5 } else { 2.2 };
            sh.stroke_path(&path, wide * 4.0, LineCap::Round, color.alpha(0.12)).stroke_path(&path, wide, LineCap::Round, color)
        }
        Kind::Key(_) => {
            let points: Vec<[f32; 2]> = (0..=96).map(|i| along(x0, x1, i as f32 / 96.0, g)).collect();
            dashes(&points, 6.0, 4.0).fold(sh.stroke_path(&path, 6.0, LineCap::Round, color.alpha(0.08)), |sh, d| sh.stroke(d, 1.6, color))
        }
        Kind::Tap => {
            let points: Vec<[f32; 2]> = (0..=96).map(|i| along(x0, x1, i as f32 / 96.0, g)).collect();
            sh.stroke_path(&path, 7.0, LineCap::Round, color.alpha(0.1)).stroke(offset(&points, 2.4), 1.2, color).stroke(offset(&points, -2.4), 1.2, color)
        }
    }
}

/// A ring of radius `r` around `[x, y]`, closed.
fn circle(x: f32, y: f32, r: f32) -> Vec<[f32; 2]> {
    (0..=24)
        .map(|k| {
            let a = k as f32 * std::f32::consts::TAU / 24.0;
            [x + a.cos() * r, y + a.sin() * r]
        })
        .collect()
}

/// The glow under a lit cable from `x0` to `x1`, and rings around both its ends.
fn lit_shape(color: Color, x0: f32, x1: f32, g: Geo, n: usize) -> Shape {
    let (h, y) = (lift(x0, x1, g), g.band_h - 12.0);
    let path = Path::new().move_to([x0, y]).cubic_to([x0, y - h], [x1, y - h], [x1, y]);
    let ring = |sh: Shape, x: f32| sh.fill(circle(x, y, 10.0), color.alpha(0.22)).stroke(circle(x, y, 10.0), 2.0, color);
    let sh = Shape::new().view_box(g.width(n), g.band_h).stroke_path(&path, 12.0, LineCap::Round, color.alpha(0.2));
    ring(ring(sh, x0), x1)
}

/// `points` cut into dashes `on` long with `off` between, along their length.
fn dashes(points: &[[f32; 2]], on: f32, off: f32) -> impl Iterator<Item = Vec<[f32; 2]>> + '_ {
    let mut run = 0.0;
    let mut dash: Vec<[f32; 2]> = Vec::new();
    let mut done = Vec::new();
    for w in points.windows(2) {
        let [a, b] = [w[0], w[1]];
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if run < on {
            if dash.is_empty() {
                dash.push(a);
            }
            dash.push(b);
        } else if dash.len() > 1 {
            done.push(std::mem::take(&mut dash));
        }
        run = (run + len) % (on + off);
    }
    if dash.len() > 1 {
        done.push(dash);
    }
    done.into_iter()
}

/// `points` moved `d` to their left, for one side of a double line.
fn offset(points: &[[f32; 2]], d: f32) -> Vec<[f32; 2]> {
    (0..points.len())
        .map(|i| {
            let (a, b) = (points[i.saturating_sub(1)], points[(i + 1).min(points.len() - 1)]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dy * dy).sqrt().max(1e-3);
            [points[i][0] - dy / len * d, points[i][1] + dx / len * d]
        })
        .collect()
}

fn routing(s: &State, shown: &[&Track], g: Geo) -> El {
    let n = shown.len();
    let (width, band_h) = (g.width(n), g.band_h);
    let mut band = el().key("routing").w(width).h(band_h).radius(16.0).clip_rounded(16.0).fill(SIDE().alpha(0.72)).border(1.0, fg(0.06));
    let last = n.saturating_sub(1) as f32;
    let center = |slot: Option<usize>| match slot {
        Some(i) => g.center_at(s.slots.get(&shown[i].id).map_or(i as f32, |x| x.clamp(0.0, last))),
        None => g.center(None, n),
    };
    let pitch = g.w + GAP;
    for i in 0..n + usize::from(g.master) {
        let (to, x) = match shown.get(i) {
            Some(t) => (Some(t.id), center(Some(i))),
            None => (None, center(None)),
        };
        let w = if i < n { pitch } else { g.w };
        let lit = s.route_drag.is_some() && s.route_hover == Some(to);
        band = band.child(socket(el().key(format!("routing-socket-{i}")).absolute(x - w / 2.0, 0.0).size(w, band_h).fill(if lit { CYAN().alpha(0.08) } else { Color::TRANSPARENT }), to));
    }
    let slot_of = |id: TrackId| shown.iter().position(|t| t.id == id);
    let moving = s.route_drag.filter(|d| d.wire != RouteWire::New);
    let all = wires(s, shown);
    let mut landed: std::collections::HashMap<Option<usize>, usize> = std::collections::HashMap::new();
    let stack: Vec<usize> = all
        .iter()
        .map(|w| match w.land {
            Some(_) => {
                let n = landed.entry(w.to).or_default();
                *n += 1;
                *n
            }
            None => 0,
        })
        .collect();
    let ends = |k: usize, w: &Wire| (center(Some(w.from)), center(w.to) + LAND * stack[k] as f32);
    for (k, w) in all.iter().enumerate() {
        let from = shown[w.from].id;
        if w.drag.is_some_and(|wire| moving == Some(RouteDrag { from, wire })) {
            continue;
        }
        let (x0, x1) = ends(k, w);
        let key = (width as i32, band_h as i32, x0 as i32, x1 as i32, w.kind, shown[w.from].color.map_or(u32::MAX, |c| c.0));
        let meter = s.lives.track(from);
        band = band.child(memo(format!("wire-{k}"), key, || canvas(wire_shape(w.kind, w.color, x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h)).live_opacity(&meter.activity));
    }
    if let Some(k) = s.route_lit.and_then(|p| all.iter().position(|w| w.plug == p)) {
        let w = &all[k];
        let (x0, x1) = ends(k, w);
        band = band.child(canvas(lit_shape(w.color, x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h)).child(canvas(wire_shape(w.kind, w.color, x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h));
    }
    if let Some(d) = s.route_drag
        && let (Some(i), Some(to)) = (slot_of(d.from), s.route_hover)
        && to != Some(d.from)
    {
        let (x0, x1) = (center(Some(i)), center(to.and_then(slot_of)));
        let kind = if d.wire == RouteWire::Output { Kind::Output } else { Kind::Send };
        band = band.child(canvas(wire_shape(kind, CYAN(), x0, x1, g, n)).absolute(0.0, 0.0).size(width, band_h));
    }
    for (k, w) in all.iter().enumerate() {
        let t = shown[w.from];
        let (x0, x1) = ends(k, w);
        let at = match w.kind {
            Kind::Output => 0.5,
            Kind::Send => 0.62,
            Kind::Key(_) | Kind::Tap => 0.74,
        } - 0.1 * w.nth.min(3) as f32;
        let [x, y] = along(x0, x1, at, g);
        let to = w.to.map(|i| shown[i].id);
        let (key, label, what) = match (w.kind, w.drag) {
            (Kind::Send, Some(RouteWire::Send(k))) => (format!("routing-plug-{}-{}", t.id.0, k.0), format!("Send from {}", t.name), "Drag to another strip to move this send, or off the strips to remove it"),
            (Kind::Key(k), _) => (format!("routing-key-{}-{}-{k}", t.id.0, to.map_or(0, |x| x.0)), w.route.clone(), "Click to open the effect it keys"),
            (Kind::Tap, _) => (format!("routing-tap-{}-{}", t.id.0, to.map_or(0, |x| x.0)), w.route.clone(), "Click to open the track playing it"),
            _ => (format!("routing-plug-{}", t.id.0), format!("{} output", t.name), "Drag to a folder or the master to play into it"),
        };
        let id = w.plug;
        let lit = s.route_lit == Some(id);
        let tap = w.kind == Kind::Tap;
        let help = if tap { format!("{} · {what}", w.route) } else { format!("{} · {what}, or right click to change its channels", w.route) };
        let plug = el()
            .key(key)
            .absolute(x - 6.0, y - 6.0)
            .size(12.0, 12.0)
            .radius(6.0)
            .fill(if lit { w.color } else { BG() })
            .border(2.0, w.color)
            .hover_fill(w.color)
            .role("button")
            .label(label.clone())
            .help(help)
            .on_hover_change(move |s: &mut State, inside, _| {
                if inside {
                    s.route_lit = Some(id);
                } else if s.route_lit == Some(id) {
                    s.route_lit = None;
                }
            });
        let plug = if tap {
            plug
        } else {
            plug.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
                tx.popup_menu(crate::keys::hint(&s.settings, super::chans::route_menu(s, id)), at, move |s: &mut State, picked, _| {
                    if let Some(p) = picked {
                        super::chans::pick_route(s, id, p);
                    }
                });
            })
        };
        band = band.child(match (w.drag, w.kind) {
            (Some(wire), _) => cable(plug, RouteDrag { from: t.id, wire }, label),
            (None, Kind::Key(k)) => plug.on_press(move |s: &mut State| s.show_fx(to, k)),
            (None, _) => plug.on_press(move |s: &mut State| s.selected = to),
        });
        if let Some(land) = &w.land {
            let y = band_h - 12.0;
            let up = 20.0 * stack[k].saturating_sub(1) as f32;
            band = band.child(el().absolute(x1 - 4.0, y - 4.0).size(8.0, 8.0).radius(4.0).fill(BG()).border(1.5, w.color)).child(super::fx_kit::tag(land.clone(), w.color, pill_x(land, x1, width), y - 26.0 - up));
        }
    }
    let node_key = shown.iter().enumerate().fold((width.to_bits(), band_h.to_bits(), center(None).to_bits(), 0u64), |(w, h, m, k), (i, t)| (w, h, m, k.rotate_left(7) ^ (center(Some(i)).to_bits() as u64) << 24 ^ t.color.map_or(u32::MAX, |c| c.0) as u64));
    let nodes = memo("routing-nodes", node_key, || {
        let sh = (0..=n).fold(Shape::new(), |sh, i| {
            let (slot, color) = if i < n { (Some(i), track_rgb(shown[i].color)) } else { (None, TEXT()) };
            let (x, y) = (center(slot), band_h - 12.0);
            let mut ring: Vec<[f32; 2]> = Vec::with_capacity(25);
            ring.extend((0..24).map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                [x + a.cos() * 5.0, y + a.sin() * 5.0]
            }));
            let fill = ring.clone();
            ring.push([x + 5.0, y]);
            sh.fill(fill, BG()).stroke(ring, 2.0, color)
        });
        canvas(sh.view_box(width, band_h)).absolute(0.0, 0.0).size(width, band_h)
    });
    let legend = |name: &str, c: Color| row().gap(6.0).center_y().child(kit::dot(c, 6.0)).child(text(name.to_string()).font(SMALL).color(DIM()));
    let starts = shown.iter().enumerate().map(|(i, t)| {
        let x = center(Some(i));
        let node = el().key(format!("routing-node-{}", t.id.0)).absolute(x - 8.0, band_h - 20.0).size(16.0, 16.0).radius(8.0).hover_fill(track_rgb(t.color).alpha(0.4)).role("button").label(format!("New send from {}", t.name)).help("Drag onto another strip to send there");
        cable(node, RouteDrag { from: t.id, wire: RouteWire::New }, format!("Send from {}", t.name))
    });
    band.child(nodes)
        .children(starts.collect::<Vec<_>>())
        .child(
            row()
                .pin(None, Some(12.0), Some(16.0), None)
                .gap(14.0)
                .child(row().gap(6.0).center_y().child(el().size(18.0, 2.0).fill(TEXT_2())).child(text("Output").font(SMALL).color(DIM())))
                .child(row().gap(6.0).center_y().child(el().size(18.0, 1.0).fill(DIM())).child(text("Send").font(SMALL).color(DIM())))
                .child(row().gap(6.0).center_y().child(row().gap(3.0).children((0..3).map(|_| el().size(4.0, 1.5).fill(DIM())))).child(text("Key").font(SMALL).color(DIM())))
                .child(row().gap(6.0).center_y().child(col().gap(2.0).child(el().size(18.0, 1.0).fill(DIM())).child(el().size(18.0, 1.0).fill(DIM()))).child(text("Plugin out").font(SMALL).color(DIM())))
                .child(el().w(8.0))
                .children(PluginFormat::ALL.into_iter().filter(|&f| daw_engine::daw_host::supports(f)).map(|f| legend(f.label(), format_color(f)))),
        )
}

/// Keep the button anchored to the mixer viewport, independent of the centered strips.
fn routing_toggle(open: bool) -> El {
    let label = if open { "Routing ▾" } else { "Routing ▸" };
    kit::text_button("mixer-routing", label, None).w(98.0).absolute(16.0, 16.0)
        .help("Show or hide the routing cables")
        .on_press(|s: &mut State, tx: &mut rune_ui::Tx| super::menus::pick(s, "mixer-routing", tx))
}

/// Mixer inserts always address the outer chain, even with a container open in the FX tab.
fn toggle_insert(s: &mut State, owner: Option<TrackId>, k: usize, slot: u32) {
    let Some(chain) = s.project.chain_of(owner) else { return };
    if chain.get(k).is_none_or(|f| f.id != slot) { return }
    let mut fx = chain.to_vec();
    fx[k].bypass = !fx[k].bypass;
    s.edit("Toggle FX bypass", Edit::SetFx { owner, fx });
}

fn insert_list(s: &State, fx: &[FxSlot], owner: &str, id: Option<TrackId>, g: Geo) -> El {
    let slots = fx.iter().enumerate().map(|(k, f)| {
        let slot = f.id;
        let power = super::blocks::power_switch(g.key(&format!("insert-on-{}-{k}", id.map_or(0, |t| t.0))), f, 20.0)
            .on_press(move |s: &mut State| toggle_insert(s, id, k, slot));
        row()
            .key(g.key(&format!("insert-{}-{k}", id.map_or(0, |t| t.0))))
            .h(24.0)
            .role("button")
            .label(format!("{} on {owner}", f.name))
            .hover_fill(fg(0.06))
            .on_press(move |s: &mut State| s.show_fx(id, k))
            .on_double_press(move |s: &mut State, tx: &mut Tx| s.open_fx_window(id, k, tx))
            .px(2.0)
            .gap(4.0)
            .center_y()
            .radius(6.0)
            .fill(fg(0.035))
            .border(1.0, fg(0.07))
            .child(power)
            .child(text(f.name.clone()).font(SMALL).color(if f.bypass || s.plugin_problem(f).is_some() { FAINT() } else { TEXT_2() }).truncate().grow(1.0).min_w(0.0))
            .children(super::blocks::oversample_badge(f))
            .children(f.offline.then(|| text("off").font(TINY).color(GHOST()).help("Offline: its plugin is unloaded")))
    });
    let slots = slots.zip(fx).enumerate().map(|(k, (r, f))| match (&f.builtin, f.embed_mcp) {
        (Some(daw_core::fx::Builtin::Eq(e)), true) => col().gap(2.0).child(r).child(super::eq_thumb::thumb(id, k, e, [(g.w - 30.0).max(60.0), 40.0], format_color(f.format))),
        _ => r,
    });
    let add_key = g.key(&format!("insert-add-{}", id.map_or(0, |t| t.0)));
    let add = row()
            .key(add_key.clone())
            .h(24.0)
            .center()
            .radius(6.0)
            .border(1.0, fg(0.07))
            .hover_fill(fg(0.05))
            .role("button")
            .label(format!("Add insert to {owner}"))
            .child(text("+").font(SMALL).color(GHOST()))
            .on_press(move |s: &mut State, tx: &mut rune_ui::Tx| s.open_fx_picker(id, tx));
    let list = crate::kit::scroll_bar(col().key(g.key(&format!("inserts-{}", id.map_or(0, |t| t.0)))).gap(4.0).grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::default()).children(slots).child(add));
    let power = super::fx_chain::chain_switch(s, id, &g.key(&format!("inserts-power-{}", id.map_or(0, |t| t.0))));
    let title = row().h(22.0).center_y().justify_between().child(caption("Inserts")).children(power);
    col().gap(4.0).h(g.inserts as f32 * 28.0 + 22.0).child(title).child(list)
}

/// The strip's sends: drag one for its level, right click it for the rest, + for another.
fn send_list(s: &State, t: Option<&Track>, color: Color, base: &str) -> El {
    let p = &s.project;
    let sends = t.map(|t| t.sends.as_slice()).unwrap_or(&[]);
    const SHOWN: usize = 2;
    let add = t.map(|t| {
        let (id, anchor) = (t.id, format!("{base}-add"));
        row()
            .key(anchor.clone())
            .w(18.0)
            .h(14.0)
            .center()
            .radius(4.0)
            .hover_fill(fg(0.1))
            .role("button")
            .label(format!("Add a send from {}", t.name))
            .child(text("+").font(SMALL).color(DIM()))
            .on_press(move |s: &mut State, tx: &mut Tx| super::dock::add_send_menu(s, id, &anchor, tx))
    });
    let list = sends.iter().take(SHOWN).map(|snd| {
        let id = t.map(|t| t.id).unwrap_or(TrackId(0));
        let snd = s.autorec.send(id, snd);
        let frac = scale::fill(snd.level_db);
        let name = p.track(snd.to).map(|t| t.name.clone()).unwrap_or_else(|| "?".into());
        let ink = if snd.mute { fg(0.25) } else { color };
        let tag = snd.tags().fold(scale::db_text(snd.level_db), |t, x| format!("{t} {x}"));
        let k = snd.id;
        let face = col()
            .w_full()
            .gap(3.0)
            .child(row().justify_between().gap(4.0).child(text(name.clone()).font(MONO).color(DIM()).truncate().min_w(0.0)).child(text(tag).font(MONO).color(if snd.mute { GHOST() } else { DIM() })))
            .child(el().w_full().h(4.0).radius(2.0).fill(fg(0.06)).child(el().w_frac(frac.max(0.03)).h_full().radius(2.0).fill(ink).box_shadow(glow(ink, 6.0, if snd.mute { 0.0 } else { 0.8 }))));
        let range = kit::NumberRange { per_point: 0.004, min: 0.0, max: 1.0, reset: scale::fill(0.0) as f64 };
        kit::drag_number(&format!("{base}-{}", k.0), frac as f64, range, face, &format!("Send to {name} level"), move |s: &mut State, v, g| {
            let db = scale::top_to_db(1.0 - v as f32);
            if let Some(e) = s.send_edit(id, k, |x| x.level_db = db) {
                s.gesture("Send level", e, g);
            }
        })
        .on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| super::track_io::send_level_wheel(s, id, k, &e))
        .on_secondary_press(move |s: &mut State, at, tx| send_menu(s, id, k, at, tx))
    });
    let more = (sends.len() > SHOWN).then(|| text(format!("{} more in Routing", sends.len() - SHOWN)).font(SCALE).color(GHOST()));
    col().gap(4.0).h(62.0).child(row().justify_between().center_y().child(caption("Sends")).children(add)).children(list).children(more)
}

fn send_menu(s: &mut State, id: TrackId, k: SendId, at: rune_ui::PointerPress, tx: &mut Tx) {
    let Some(menu) = s.project.track(id).and_then(|t| t.send(k)).map(super::track_io::send_menu) else { return };
    tx.popup_menu(crate::keys::hint(&s.settings, menu), at, move |s: &mut State, picked, _| super::track_io::pick_send(s, id, k, picked));
}

/// A folder strip's switch to fold its tracks away in the mixer only.
fn fold_in_mixer(s: &State, t: &Track, key: &str) -> Option<El> {
    s.project.children(t.id).next()?;
    let (id, folded) = (t.id, t.mixer_collapsed);
    Some(
        row()
            .key(key)
            .size(18.0, 18.0)
            .center()
            .radius(5.0)
            .hover_fill(fg(0.08))
            .role("button")
            .label(if folded { format!("Show the tracks in {} in the mixer", t.name) } else { format!("Fold the tracks in {} away in the mixer", t.name) })
            .on_press(move |s: &mut State| s.edit("Fold in mixer", Edit::CollapseInMixer { id, on: !folded }))
            .child(if folded { icon::CHEVRON_RIGHT } else { icon::CHEVRON_DOWN }.el(13.0, track_rgb(t.color))),
    )
}

/// What the fader scale writes at each of [`scale::MARKS`].
const MARK_LABELS: [&str; scale::MARKS.len()] = ["+6", "0", "-6", "-12", "-24", "-40", "−∞"];

fn fader_scale(key: String, h: f32) -> El {
    memo(key, h.to_bits(), || scale::MARKS.iter().zip(MARK_LABELS).fold(el().w(22.0).h(h), |c, ((_, at), txt)| c.child(text(txt).font(SCALE).color(GHOST()).absolute(0.0, at * h - 5.0))))
}

struct StripSpec<'a> {
    key: String,
    id: Option<TrackId>,
    name: String,
    sub: El,
    color: Color,
    db: f32,
    pan: f32,
    meter: &'a Meter,
    palette: Palette,
    fx: &'a [FxSlot],
    track: Option<&'a Track>,
    /// Its place among the shown tracks, for dragging it to another.
    index: usize,
}

fn volume_edit(id: Option<TrackId>, db: f32) -> Edit {
    match id {
        Some(id) => Edit::Volume { id, db },
        None => Edit::MasterVolume { db },
    }
}

fn pan_edit(id: Option<TrackId>, pan: f32) -> Edit {
    match id {
        Some(id) => Edit::Pan { id, pan },
        None => Edit::MasterPan { pan },
    }
}

/// The mouse modifier place for the wheel over the mixer's faders and knobs.
const MCP_WHEEL: &str = "fader-wheel-mcp";

fn strip(s: &State, spec: StripSpec, g: Geo) -> El {
    let width = g.w;
    let StripSpec { key, id, name, sub, color, db, pan, meter: m, palette, fx, track, index } = spec;
    let db = s.autorec.audible(id, daw_core::Target::Volume, db);
    let pan = s.autorec.audible(id, daw_core::Target::Pan, pan);
    let master = id.is_none();
    let selected = id.is_some_and(|i| s.track_selected(i));
    let target = id.map_or(super::devices::Target::Master, super::devices::Target::Track);
    let h = g.fader_h;
    let docked = g.docked_here() || !g.sends;
    let fader_key = g.part("fader", &key);
    let fader = kit::fader(&fader_key, db, h, color, &format!("{name} volume"), move |s: &mut State, db, gst: Gesture| match id {
        Some(t) => s.mix_gesture(t, false, db, gst),
        None => s.gesture("Volume", volume_edit(id, db), gst),
    })
    .on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| super::strip::fader_wheel(s, MCP_WHEEL, id, &e));
    let pan_row = match track {
        Some(t) if t.pan_mode != daw_core::strip::PanMode::Balance => row().gap(4.0).center().children(super::strip::pan_knobs(s, t, &g.part("pan", &key), ((width - 68.) / 2.).min(30.), MCP_WHEEL)),
        Some(t) => row().gap(4.0).center().children(super::strip::pan_knobs(s, t, &g.part("pan", &key), (width - 98.).clamp(24., 32.), MCP_WHEEL)).children((width >= 124.).then(|| text(kit::pan_text(pan)).font(MONO).color(TEXT_2()).w(30.0))),
        None => row()
            .gap(4.0)
            .center()
            .child(kit::pan_knob(&g.part("pan", &key), pan, color, &format!("{name} pan"), move |s: &mut State, pan, gst| s.gesture("Pan", pan_edit(id, pan), gst)).on_wheel(move |s: &mut State, e: rune_ui::WheelEvent, _| super::strip::knob_wheel(s, MCP_WHEEL, None, crate::track_selection::Control::Pan, &e)))
            .children((width >= 128.).then(|| text(kit::pan_text(pan)).font(MONO).color(TEXT_2()).w(30.0)))
            .child(super::fx_chain::fx_button(&g.key("master-fx"), fx, s.project.master.fx_bypass, "Open master FX or add the first effect", 28.)
                .on_press(|s: &mut State, tx: &mut Tx| s.open_chain_button(None, true, tx))
                .on_secondary_press(|s: &mut State, _, tx| s.open_chain_button(None, false, tx))),
    };
    let wide = if master { s.project.master.pairs() as usize } else { 1 };
    let meter_w = if wide > 1 { (20.0 / wide as f32 - 2.).max(3.0) } else { 7.0 };
    let bars = row().gap(3.0).child(meter::stereo(m, h, meter_w, if wide > 1 { 1.0 } else { 3.0 }, &palette))
        .children(s.lives.master_pairs.iter().take(wide - 1).map(|m| meter::stereo(m, h, meter_w, 1.0, &palette)));
    let bars = if wide <= 4 { bars } else {
        kit::scroll_bar_x(el().key(g.key("master-meter-pairs")).w(38.).h(h).scroll_x().child(bars))
    };
    let meters = el()
        .child(bars)
        .child(super::strip::clip_light(g.part("clip", &key), m, meter_w * 2.0 + 3.0, id).absolute(0.0, -7.0))
        .on_secondary_press(move |s: &mut State, at, tx| {
            if let Some(id) = id {
                super::strip::meter_menu(s, id, at, tx);
            }
        });
    let fader_area = el()
        .key(if master { g.key("fader-well") } else { g.part("fader-well", &key) })
        .grow(1.0)
        .min_h(if docked { 56.0 } else { 96.0 })
        .radius(10.0)
        .fill(WELL())
        .border(1.0, fg(0.05))
        .child(row().pin(Some(4.0), Some(8.0), Some(4.0), Some(8.0)).gap(6.0).children((h >= SCALE_MIN_H && wide == 1).then(|| fader_scale(g.part("fader-scale", &key), h))).child(fader).child(meters));
    let readout = row()
        .justify_between()
        .child(text(scale::db_text(db)).font(READOUT).color(TEXT()))
        .child(
            text("−∞")
                .key(g.part("peak", &key))
                .font(MONO)
                .color(FAINT())
                .w(40.0)
                .live_text(&m.readout)
                .role("button")
                .label(format!("{name} peak: click to reset, right click for the meter's modes"))
                .on_press(move |s: &mut State| match id {
                    Some(id) => s.lives.track(id).reset(),
                    None => s.lives.master.reset(),
                })
                .on_secondary_press(move |s: &mut State, at, tx| {
                    if let Some(id) = id {
                        super::strip::meter_menu(s, id, at, tx);
                    }
                }),
        );
    let tight = g.inserts == 0;
    let short = tight && g.height < 248.;
    let third = if tight { (width - 60.0) / 3.0 } else { (width - 28.0) / 3.0 };
    let buttons: El = match track {
        Some(t) => {
            let tid = t.id;
            row().gap(4.0).child(super::mute_chip(s, &g.part("strip-mute", &key), t, third)).child(super::solo_chip(&g.part("strip-solo", &key), t, third)).child(super::strip::polarity_chip(&g.part("strip-polarity", &key), t, third))
            .children(tight.then(|| super::fx_chain::fx_button(&g.part("strip-fx", &key), fx, t.fx_bypass, "Open FX, Ctrl click to bypass, Alt click to clear", 28.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if tx.mods().alt { s.clear_chain(tid); }
                    else if tx.mods().cmd { s.toggle_chain_bypass(tid); }
                    else { s.open_chain_button(id, true, tx); }
                })
                .on_secondary_press(move |s: &mut State, _, tx| s.open_chain_button(id, false, tx))))
        },
        None => super::strip::master_buttons(s, &|k| g.key(k), width - 20.0),
    };
    // Measure the same header on every strip. The master's fader well sets
    // the meter height for the whole mixer, including tracks with inputs.
    let show_input = g.height >= 270.;
    let output = output_line(sub, id, &name, g.part("output", &key));
    let (subtitle, selector) = match (show_input, track) {
        (true, Some(t)) => (output, Some(super::arrange::input_selector(s, t, g.part("strip-input", &key), width - if docked { 16. } else { 20. }, 20.))),
        (true, None) => (text(format!("{} ch", s.project.master.channels)).font(SUB).color(FAINT()),
            Some(output.h(20.).px(5.).radius(5.).fill(fg(0.04)).border(1., fg(0.13)).child(el().grow(1.)).child(icon::CHEVRON_DOWN.el(10., TEXT_2())))),
        _ => (output, None),
    };
    let mut card = col()
        .key(g.part("strip", &key))
        .w(width)
        .gap(if short { 3.0 } else if docked { 6.0 } else { 12.0 })
        .padding(if docked { 8.0 } else { 10.0 })
        .radius(14.0)
        .fill(if master { STRIP_MASTER().alpha(0.82) } else { STRIP().alpha(0.74) })
        .backdrop_blur(if docked { 0. } else { crate::theme::blur(14.0) })
        .border(1.0, if s.device_hover == Some(target) || (s.route_drag.is_some_and(|d| Some(d.from) != id) && s.route_hover == Some(id)) { CYAN().alpha(0.8) } else if selected { color.alpha(0.66) } else { fg(0.07) })
        .child(match id {
            Some(tid) => {
                let key = g.part("strip-color", &key);
                let anchor = key.clone();
                el().key(key).w_full().h(6.0).radius(3.0).fill(color).box_shadow(glow(color, 14.0, 0.9)).hover_fill(color.mix(fg(1.0), 0.3)).cursor(rune_ui::Cursor::Pointer).role("button").label(format!("{name} color")).help("Click to color this track, or every selected track when it's one of them; Ctrl or Shift click selects").on_press(move |s: &mut State, tx: &mut Tx| s.color_bar_press(tid, anchor.clone(), tx.mods()))
            }
            None => el().w_full().h(6.0).radius(3.0).fill(color).box_shadow(glow(color, 14.0, 0.9)),
        })
        .child(
            row()
                .gap(6.0)
                .children(track.and_then(|t| fold_in_mixer(s, t, &g.part("mixer-fold", &key))))
                .child(col().gap(2.0).grow(1.0).min_w(0.0).child(row().gap(6.0).center_y().child(text(name.clone()).font(NAME).color(TEXT()).truncate().min_w(0.0)).children(track.and_then(|t| super::groups::marks(s, t)))).child(subtitle))
                .children(master.then(|| kit::icon_button(&g.key("pin-master"), icon::PIN, [18.; 2], (!s.settings.scroll_master).then_some(CYAN()),
                    if s.settings.scroll_master { "Pin master while scrolling" } else { "Unpin master while scrolling" })
                    .on_press(|s: &mut State| { menus::run(s, menus::Cmd::MasterPin); })))
                .child(io_handle(id, &name, g.part("io", &key))),
        )
        .children(selector)
        .children((g.inserts > 0).then(|| insert_list(s, fx, &name, id, g)))
        .children(g.sends.then(|| send_list(s, track, color, &g.part("sends", &key))))
        .child(pan_row.h(if short { 34. } else { 40. }).children(track.map(|t| mono_switch(t, &name, g.part("mono", &key)))))
        .child(fader_area)
        .child(readout)
        .child(buttons);
    card = socket(card, id);
    if let Some(tid) = id {
        card = card
            .on_secondary_press(move |s: &mut State, at, tx| menus::mixer_context(s, tid, at, tx))
            .on_double_press(move |s: &mut State, tx: &mut Tx| {
                if crate::mouse::act_for(&s.settings, "mcp-double", tx.mods()) == crate::mouse::Act::ZoomTrack {
                    s.select_tracks(&[tid]);
                    if let menus::Ran::Ui(ui) = s.zoom_to_track(tid) {
                        menus::finish(s, ui, tx);
                    }
                }
            })
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| super::reorder(s, d, tx, tid, index, width + GAP, g.from));
    } else {
        card = card.on_secondary_press(|s: &mut State, at, tx: &mut Tx| menus::show(s, menus::master_context_menu(s, true), at, tx));
    }
    if selected { card.box_shadow(glow(color, 30.0, 0.19)) } else { card.shadow(10.0, 30.0, SHADOW()) }
}

/// The shown tracks in the order they are drawn, making room for one being dragged, each with
/// its index in the project and its place among the shown tracks.
struct Drawn<'a> {
    tracks: Vec<&'a Track>,
    at: std::rc::Rc<[(TrackId, usize, usize)]>,
}

fn drawn(s: &State) -> Drawn<'_> {
    let routing = s.project.routing();
    let shown: std::collections::HashMap<TrackId, usize> = super::listed(s, &routing, DragFrom::Mixer).into_iter().enumerate().map(|(k, id)| (id, k)).collect();
    let order = super::order_for(s, &routing, DragFrom::Mixer);
    let at: std::rc::Rc<[(TrackId, usize, usize)]> = order.iter().filter_map(|&id| Some((id, routing.index(id)?, shown.get(&id).copied().unwrap_or(0)))).collect();
    Drawn { tracks: at.iter().map(|&(_, k, _)| &s.project.tracks[k]).collect(), at }
}

fn master_spec<'a>(s: &'a State, key: &str) -> StripSpec<'a> {
    let p = &s.project;
    StripSpec {
        key: key.into(),
        id: None,
        name: "Master".into(),
        sub: master_output_label(s, SUB),
        color: TEXT(),
        db: p.master.volume_db,
        pan: p.master.pan,
        meter: &s.lives.master,
        palette: Palette::master(),
        fx: &p.master.fx,
        track: None,
        index: 0,
    }
}

pub fn view(s: &State, g: Geo) -> El {
    // Use the compact strip at small heights without changing window keys or drag ownership.
    if !g.docked_here() && g.height < 620. {
        return compact(s, Geo { sends: false, inserts: if g.height < 300. { 0 } else { 2 }, ..g });
    }
    let g = g.arranged(s);
    let Drawn { tracks, at } = drawn(s);
    let mut strip_row = row().gap(GAP).grow(1.0).min_h(0.0).items_stretch().children(strips(s, g, at.clone())).children(ghost(s, &at, g.lead(), 0.0, 0.0, g));
    if tracks.is_empty() {
        strip_row = strip_row.child(
            kit::empty_state(icon::ROUTE, "Only the master so far", "Tracks you add show up here as channel strips.").grow(0.0).w(360.0).child(kit::text_button("mixer-add", "Add track", Some(CYAN())).on_press(|s: &mut State| s.add_track())),
        );
    }
    let mixer = crate::kit::scroll_bar_x(col()
        .key(g.key("mixer"))
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0).pl(g.inset(s, &tracks, true))
        .gap(10.0)
        .scroll_x()
        .label("Mixer: double click empty space to add a track, right click for the mixer's options")
        .on_double_press(|s: &mut State| s.add_track())
        .on_secondary_press(|s: &mut State, at, tx: &mut Tx| menus::show(s, menus::mixer_empty_menu(s), at, tx))
        .child(col().gap(10.0).grow(1.0).min_h(0.0).items_start()
            .children((!tracks.is_empty()).then(|| if s.settings.mixer_routing { routing(s, &tracks, g) } else { el().h(30.0) }))
            .child(strip_row)));
    col().grow(1.0).min_h(0.0).w_full().child(mixer)
        .children((!tracks.is_empty()).then(|| routing_toggle(s.settings.mixer_routing)))
}

fn track_spec<'a>(t: &'a Track, meter: &'a Meter, key: String, sub: String, index: usize) -> StripSpec<'a> {
    StripSpec {
        key,
        id: Some(t.id),
        name: t.name.clone(),
        sub: text(sub).font(SUB).color(FAINT()).truncate().help("Click to choose where this track plays"),
        color: track_rgb(t.color),
        db: t.volume_db,
        pan: t.pan,
        meter,
        palette: Palette::of(track_rgb(t.color)),
        fx: &t.fx,
        track: Some(t),
        index,
    }
}

/// A see-through copy of the strip being dragged, following the pointer. `x0` and `y0` are
/// where the first strip starts.
fn ghost(s: &State, at: &[(TrackId, usize, usize)], x0: f32, y0: f32, bottom: f32, g: Geo) -> Option<El> {
    let f = s.float().filter(|f| f.from == g.from)?;
    let t = s.project.track(f.id)?;
    let meter = s.lives.track(f.id);
    let index = at.iter().find(|x| x.0 == f.id).map_or(0, |x| x.2);
    let card = strip(s, track_spec(t, &meter, format!("ghost-{}", f.id.0), subtitle(s, t), index), g);
    Some(
        row()
            .key(g.key("strip-ghost"))
            .motion(rune_ui::Spring::NONE)
            .pin(Some(x0 + (f.place * f.pitch).max(0.0)), Some(y0), None, Some(bottom))
            .w(f.size)
            .radius(14.0)
            .fill(PANEL())
            .opacity(0.96)
            .shadow(0.0, 30.0, SHADOW())
            .child(card.grow(1.0)),
    )
}

/// The widest gap a track's spacer leaves before its strip.
const MAX_MIXER_SPACER: f32 = 40.0;

/// The track strips and the master, as the screen and the dock both lay them out. Only the
/// strips in view are built, so a big session's mixer costs what a small one's does.
fn strips(s: &State, g: Geo, at: std::rc::Rc<[(TrackId, usize, usize)]>) -> Vec<El> {
    let (keys, version) = (at.clone(), at.clone());
    let tracks = row().key(g.key("track-strips")).gap(GAP).items_stretch().virtual_cols(
        at.len(),
        g.w + GAP,
        move |_: &State, i| format!("strip-{}", keys[i].0.0).into(),
        move |s: &State, i| {
            let (id, k, index) = at[i];
            match s.project.tracks.get(k).filter(|t| t.id == id).or_else(|| s.project.track(id)) {
                Some(t) => {
                    let m = s.lives.track(t.id);
                    let card = strip(s, track_spec(t, &m, t.id.0.to_string(), subtitle(s, t), index), g);
                    let card = match t.spacer {
                        Some(h) => row().items_stretch().child(el().key(g.key(&format!("mixer-spacer-{}", t.id.0))).w(h.min(MAX_MIXER_SPACER))).child(card),
                        None => card,
                    };
                    super::hide(s, card, t.id, g.from)
                }
                None => el(),
            }
        },
    ).virtual_rows_version(&version[..]);
    if !g.master {
        return vec![tracks];
    }
    let mut master = strip(s, master_spec(s, "master"), g);
    if !s.settings.scroll_master {
        master = master.fill(STRIP_MASTER()).raise();
        master = if g.master_left { master.sticky_left(8.) } else { master.sticky_right(8.) };
    }
    if g.master_left { vec![master, tracks] } else { vec![tracks, master] }
}

/// The mixer under the arrange view, leaving out the inserts when it's short. When the panel is too short for the strips they keep
/// their height and the panel scrolls, rather than squashing.
pub fn compact(s: &State, g: Geo) -> El {
    if g.sends {
        return view(s, g);
    }
    let g = g.arranged(s);
    let Drawn { at, tracks } = drawn(s);
    let left = g.inset(s, &tracks, false);
    crate::kit::scroll_bars_xy(col().key(g.key("mixer")).w_full().grow(1.0).min_h(0.0).scroll_xy().scroll_edge_fade(24.0).label("Mixer: double click empty space to add a track").on_double_press(|s: &mut State| s.add_track()).child(
        row()
            .key(g.key("mixer-strips"))
            .min_h(g.height)
            .gap(GAP)
            .padding(16.0).pl(left)
            .pt(12.0)
            .items_stretch()
            .children(strips(s, g, at.clone()))
            .children(ghost(s, &at, left + g.lead(), 12.0, 16.0, g)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_floating_mixer_keeps_faders_and_fx() {
        let mut s = State::new();
        s.add_track();
        s.snap_window = Some(crate::app::Dock::Mixer);
        let id = s.project.tracks[0].id.0;
        let mut rt = rune_ui::Runtime::new(s, crate::app::view, (540., 320.), rune_ui::Env::new(true, 1.));
        for i in 1..6 { rt.frame(i as f64 / 60.); }
        for key in ["fader-master".into(), format!("fader-{id}"), format!("strip-fx-{id}")] {
            let [_, y, w, h] = crate::cursor::rect(&rt, &key);
            assert!(w > 0. && h > 0. && y + h <= 320., "{key} at {y} + {h}");
        }
    }

    #[test]
    fn pinned_master_stays_reachable_while_tracks_scroll() {
        for window in [false, true] {
            for left in [false, true] {
                let mut s = State::new();
                for _ in 0..24 { s.add_track(); }
                s.settings.panels_in_windows = Some(true);
                s.settings.master_left = Some(left);
                if window { s.snap_window = Some(crate::app::Dock::Mixer); }
                let mut rt = crate::cursor::window(s);
                for i in 1..5 { rt.frame(i as f64 / 60.); }
                let key = if window { "mixer" } else { "dock-mixer" };
                let master = if window { "strip-master" } else { "dock-strip-master" };
                let [x, _, w, _] = crate::cursor::rect(&rt, key);
                rt.update(|_, tx| tx.scroll_to_x(key, 540.));
                for i in 5..35 { rt.frame(i as f64 / 60.); }
                let [mx, _, mw, _] = crate::cursor::rect(&rt, master);
                assert!(mx >= x && mx + mw <= x + w + 1., "{left} {window} master {mx} in {x} {w}");
                let mut t = 1.;
                crate::cursor::click_with(&mut rt, if window { "pin-master" } else { "dock-pin-master" }, Default::default(), &mut t);
                assert!(rt.state.settings.scroll_master);
            }
        }
    }

    #[test]
    fn mixer_aligns_left_unless_centered_and_all_strips_fit() {
        for window in [false, true] {
            for n in [2, 20] {
                let mut s = State::new();
                for _ in 0..n { s.add_track(); }
                s.settings.panels_in_windows = Some(true);
                if window { s.snap_window = Some(crate::app::Dock::Mixer); }
                let mut rt = crate::cursor::window(s);
                let bounds = |rt: &rune_ui::Runtime<State>| {
                    let [x, _, w, _] = crate::cursor::rect(rt, if window { "mixer" } else { "dock-mixer" });
                    let [master, _, strip, _] = crate::cursor::rect(rt, if window { "strip-master" } else { "dock-strip-master" });
                    (master - x, (w - ((n + 1) as f32 * (strip + GAP) - GAP)) / 2.)
                };
                rt.frame(0.1);
                assert!((bounds(&rt).0 - 16.).abs() <= 1., "{window} {n} {:?}", bounds(&rt));
                rt.update(|s, _| s.settings.mixer_center = true);
                rt.frame(0.3);
                rt.frame(0.6);
                let (left, ideal) = bounds(&rt);
                assert!((left - ideal.max(16.)).abs() <= 1., "{window} {n} {left} {ideal}");
            }
        }
    }

    #[test]
    fn compact_strips_keep_routing_centered_on_either_side() {
        for n in [1, 4, 12, 64] {
            for mut g in [Geo::fit(Some([1536., 816.]), None, n), Geo::docked(Some([1632., 340.]), None, n)] {
                assert!((116.0..=132.0).contains(&g.w));
                let pitch = g.w + GAP;
                assert!((g.width(n) - ((n + 1) as f32 * pitch - GAP)).abs() < 0.01);
                assert!((g.center(None, n) - g.center(Some(n - 1), n) - pitch).abs() < 0.01);
                g.master_left = true;
                assert!((g.center(Some(0), n) - g.center(None, n) - pitch).abs() < 0.01);
            }
        }
    }

    #[test]
    fn mixer_bypass_stays_on_the_outer_chain_when_editing_a_container() {
        let mut s = State::new();
        let mut t = s.project.new_track();
        let id = t.id;
        t.fx.push(FxSlot::container(vec![FxSlot::builtin(daw_core::Builtin::new("Delay").unwrap())]));
        FxSlot::number(&mut t.fx);
        let slot = t.fx[0].id;
        s.project.tracks.push(t);
        s.fx_inside = Some((Some(id), vec![slot]));
        toggle_insert(&mut s, Some(id), 0, slot);
        assert!(s.project.track(id).unwrap().fx[0].bypass);
        assert!(!s.chain(Some(id))[0].bypass);
        toggle_insert(&mut s, Some(id), 0, slot);
        assert!(!s.project.track(id).unwrap().fx[0].bypass);
    }

    #[test]
    fn mixer_switches_follow_rpp_slots_without_opening_or_removing_them() {
        let mut s = State::new();
        s.project = daw_core::rpp::read(r#"<REAPER_PROJECT
<MASTERFXLIST
BYPASS 1 0 0
<JS utility/volume ""
-3
>
>
<TRACK
FX 1
<FXCHAIN
BYPASS 1 0 0
<JS utility/volume ""
-6
>
BYPASS 0 0 0
<JS utility/volume ""
-12
>
>
>
>"#, std::path::Path::new(".")).unwrap();
        let track = &s.project.tracks[0];
        let key = format!("dock-insert-on-{}-0", track.id.0);
        let original = track.fx.clone();
        assert!(original[0].bypass && !original[1].bypass && s.project.master.fx[0].bypass);
        s.big_mixer();
        let mut rt = crate::cursor::window(s);
        let mut time = 0.0;
        crate::cursor::click_with(&mut rt, key.as_str(), Default::default(), &mut time);
        let mut expected = original.clone();
        expected[0].bypass = false;
        assert_eq!(rt.state.project.tracks[0].fx, expected);
        assert!(rt.state.project.master.fx[0].bypass);
        crate::cursor::click_with(&mut rt, "dock-insert-on-0-0", Default::default(), &mut time);
        assert!(!rt.state.project.master.fx[0].bypass);
        rt.update(|s, _| { s.undo(); s.undo(); });
        assert_eq!(rt.state.project.tracks[0].fx, original);
        assert!(rt.state.project.master.fx[0].bypass);
        let chain_key = format!("dock-inserts-power-{}", rt.state.project.tracks[0].id.0);
        let power = |rt: &rune_ui::Runtime<State>| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(&chain_key)).unwrap()
        };
        let active = power(&rt);
        crate::cursor::click_with(&mut rt, chain_key.as_str(), Default::default(), &mut time);
        assert!(rt.state.project.tracks[0].fx_bypass);
        assert_eq!(rt.state.project.tracks[0].fx, original);
        let bypassed = power(&rt);
        assert_eq!(active.rect, bypassed.rect);
        assert_ne!(active.border_color, bypassed.border_color);
        crate::cursor::click_with(&mut rt, chain_key.as_str(), Default::default(), &mut time);
        assert!(!rt.state.project.tracks[0].fx_bypass);
        assert_eq!(rt.state.project.tracks[0].fx, original);
    }

    #[test]
    fn routing_toggle_stays_under_the_pointer() {
        for count in [1, 18] {
            let mut s = State::new();
            for _ in 0..count { s.add_track(); }
            s.settings.mixer_routing = false;
            s.big_mixer();
            let mut rt = crate::cursor::window(s);
            let mut clock = 0.5;
            rt.frame(clock);
            let anchor = crate::cursor::rect(&rt, "mixer-routing");
            let point = crate::cursor::middle(&rt, "mixer-routing");
            for open in [true, false] {
                crate::cursor::click_with(&mut rt, point, Default::default(), &mut clock);
                clock += 0.6;
                rt.frame(clock);
                assert_eq!(rt.state.settings.mixer_routing, open);
                assert_eq!(crate::cursor::rect(&rt, "mixer-routing"), anchor);
            }
        }
    }

    #[test]
    fn side_chain_keys_and_plugin_outputs_get_their_own_cables_labeled_where_they_land() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let (drums, bass) = (s.project.tracks[0].id, s.project.tracks[1].id);
        s.add_fx(Some(bass), "Compressor");
        s.change_chain(Some(bass), "Key", Gesture::Step, |fx| fx[0].sidechain = Some(drums));
        let r = daw_core::plugin::PluginRef::new("com.northside.drums", "Northside Audio", None);
        s.edit("Add", Edit::SetFx { owner: Some(drums), fx: vec![FxSlot::plugin("Kit Box", PluginFormat::Clap, r)] });
        s.plugin_out_tracks(drums, 0, 1);
        let shown: Vec<&Track> = s.project.tracks.iter().collect();
        let all = wires(&s, &shown);
        let at = |id: TrackId| shown.iter().position(|t| t.id == id);
        let key = all.iter().find(|w| matches!(w.kind, Kind::Key(0))).expect("a key cable");
        assert_eq!((Some(key.from), key.to, key.drag, key.land.as_deref()), (at(drums), at(bass), None, Some("Key · Compressor")));
        let tap = all.iter().find(|w| w.kind == Kind::Tap).expect("a plugin output cable");
        assert_eq!((Some(tap.from), tap.land.as_deref()), (at(drums), Some("Out 3/4")));
        assert!(all.iter().filter(|w| matches!(w.kind, Kind::Output | Kind::Send)).all(|w| w.drag.is_some()), "outputs and sends are draggable");
        let vox = s.project.tracks.iter().find(|t| t.name == "Vocal").expect("the vocal").id;
        let send = all.iter().find(|w| w.kind == Kind::Send && Some(w.from) == at(vox)).expect("the vocal's send");
        assert_eq!(send.land.as_deref(), Some("pre"), "a pre-fader send is labeled");
        assert!(send.route.contains("before the fader"), "{}", send.route);
        assert!(all.iter().filter(|w| w.kind == Kind::Output || (w.kind == Kind::Send && Some(w.from) != at(vox))).all(|w| w.land.is_none()), "the usual cables stay plain");
    }

    #[test]
    fn cables_landing_past_1_2_name_the_pair_and_their_menu_changes_it() {
        use super::super::chans::{Plug, pick_route};
        let mut s = State::new();
        crate::demo::channels(&mut s);
        let (drums, bass, pad, bus) = (s.project.tracks[0].id, s.project.tracks[1].id, s.project.tracks[2].id, s.project.tracks.last().unwrap().id);
        let land = |s: &State, plug: Plug| {
            let shown: Vec<&Track> = s.project.tracks.iter().collect();
            wires(s, &shown).into_iter().find(|w| w.plug == plug).and_then(|w| w.land)
        };
        let kick = s.project.track(drums).unwrap().sends.last().unwrap().id;
        assert_eq!(land(&s, Plug::Send(drums, kick)).as_deref(), Some("Key 3/4"), "a send onto the pair the compressor keys from");
        let k = s.project.track(pad).unwrap().sends[0].id;
        assert_eq!(land(&s, Plug::Send(pad, k)).as_deref(), Some("3/4"));
        assert_eq!(land(&s, Plug::Output(pad)), None, "1/2 into 1/2 stays plain");
        pick_route(&mut s, Plug::Send(pad, k), "from-1");
        pick_route(&mut s, Plug::Send(pad, k), "to-2");
        assert_eq!(s.project.track(pad).unwrap().sends[0].chans, Chans { from: 1, to: 2 });
        assert_eq!(s.project.track(pad).unwrap().channels, 4, "taking 3/4 gives the pad channels to take it from");
        assert_eq!(land(&s, Plug::Send(pad, k)).as_deref(), Some("3/4→5/6"));
        pick_route(&mut s, Plug::Output(bass), "from-1");
        assert_eq!(s.project.track(bass).unwrap().parent_chans, Chans { from: 1, to: 0 });
        assert_eq!(land(&s, Plug::Output(bass)).as_deref(), Some("3/4→1/2"));
        s.undo();
        s.change_chain(Some(bus), "Key", Gesture::Step, |fx| fx[0].sidechain = Some(drums));
        pick_route(&mut s, Plug::Key(Some(bus), 0), "from-1");
        assert_eq!(s.project.track(bus).unwrap().fx[0].key_pair, 0, "a key's pairs are the ones its track carries");
        s.route_lit = Some(Plug::Send(drums, kick));
        s.big_mixer();
        let rt = crate::cursor::window(s);
        assert!(crate::cursor::rect(&rt, &format!("routing-plug-{}-{}", drums.0, kick.0))[2] > 0.0, "the lit cable draws with its plug");
    }

    #[test]
    fn unusual_sends_say_what_they_are_on_their_pill() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let (drums, bus) = (s.project.tracks[0].id, s.project.tracks.last().unwrap().id);
        let odd = TrackSend { mode: daw_core::SendMode::PreFx, polarity: true, mono: true, signal: daw_core::SendSignal::Both, ..TrackSend::new(bus) };
        s.edit("Add", Edit::PutSend { id: drums, index: None, send: Box::new(odd) });
        s.edit("Add", Edit::PutSend { id: drums, index: None, send: Box::new(TrackSend { signal: daw_core::SendSignal::Midi, mode: daw_core::SendMode::PreFx, ..TrackSend::new(bus) }) });
        s.add_send(drums, bus);
        let shown: Vec<&Track> = s.project.tracks.iter().collect();
        let mine: Vec<_> = wires(&s, &shown).into_iter().filter(|w| w.kind == Kind::Send && w.from == 0).map(|w| (w.land, w.route)).collect();
        assert_eq!(mine[0].0.as_deref(), Some("pre-FX Ø mono +MIDI"));
        assert!(mine[0].1.ends_with("send, before the effects, polarity flipped, in mono, with MIDI"), "{}", mine[0].1);
        assert_eq!(mine[1].0.as_deref(), Some("MIDI"), "a MIDI send leaves out what only touches audio");
        assert_eq!(mine[2].0, None, "an ordinary send stays plain");
    }

    #[test]
    fn dashes_cut_a_line_into_runs_with_gaps() {
        let line: Vec<[f32; 2]> = (0..=40).map(|i| [i as f32, 0.0]).collect();
        let d: Vec<Vec<[f32; 2]>> = dashes(&line, 6.0, 4.0).collect();
        assert_eq!(d.len(), 4);
        assert!(d.iter().all(|x| x.len() >= 6 && x.len() <= 8), "{d:?}");
    }

    #[test]
    fn cables_plug_into_strips_move_and_pull_out() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let (drums, pad, bus) = (ids[0], ids[2], ids[ids.len() - 1]);
        let sends = |s: &State, id| s.project.track(id).unwrap().sends.iter().map(|x| x.to).collect::<Vec<_>>();
        s.route_to(RouteDrag { from: drums, wire: RouteWire::New }, Some(bus));
        assert_eq!(sends(&s, drums), vec![bus]);
        s.route_to(RouteDrag { from: drums, wire: RouteWire::New }, Some(bus));
        assert_eq!(sends(&s, drums), vec![bus, bus], "a second send to the same track");
        s.route_to(RouteDrag { from: bus, wire: RouteWire::New }, Some(drums));
        assert!(sends(&s, bus).is_empty(), "a send that would feed back is refused");
        let first = RouteWire::Send(s.project.track(pad).unwrap().sends[0].id);
        s.route_to(RouteDrag { from: pad, wire: first }, Some(drums));
        assert_eq!(sends(&s, pad), vec![drums]);
        s.route_dropped(RouteDrag { from: pad, wire: first }, PayloadDragOutcome::Escaped);
        assert_eq!(sends(&s, pad), vec![drums], "escape keeps it");
        s.route_dropped(RouteDrag { from: pad, wire: first }, PayloadDragOutcome::Cancelled);
        assert!(sends(&s, pad).is_empty(), "let go off the strips, it's pulled out");
        s.notice = None;
        s.route_to(RouteDrag { from: pad, wire: RouteWire::Output }, Some(drums));
        assert_eq!((s.project.track(pad).unwrap().parent, s.notice.is_some()), (None, true), "only folders take outputs");
        s.edit("Folder", Edit::Parent { id: ids[1], parent: Some(drums) });
        s.route_to(RouteDrag { from: pad, wire: RouteWire::Output }, Some(drums));
        assert_eq!(s.project.track(pad).unwrap().parent, Some(drums));
        s.route_to(RouteDrag { from: pad, wire: RouteWire::Output }, None);
        assert_eq!(s.project.track(pad).unwrap().parent, None);
    }

    #[test]
    fn the_fader_scale_names_each_mark() {
        for ((db, _), label) in scale::MARKS.iter().zip(MARK_LABELS) {
            let want = if *db <= -60.0 { "−∞".to_string() } else if *db > 0.0 { format!("+{db:.0}") } else { format!("{db:.0}") };
            assert_eq!(label, want);
        }
    }

    fn sends(rt: &mut rune_ui::Runtime<State>, id: TrackId) -> Vec<TrackId> {
        let mut out = Vec::new();
        rt.update(|s, _| out = s.project.track(id).unwrap().sends.iter().map(|x| x.to).collect());
        out
    }

    fn pull(rt: &mut rune_ui::Runtime<State>, from: [f32; 2], to: [f32; 2]) {
        rt.pointer_move(from[0], from[1]);
        rt.frame(0.1);
        rt.pointer_down(from[0], from[1]);
        rt.frame(0.12);
        for k in 1..=12 {
            let f = k as f32 / 12.0;
            rt.pointer_move(from[0] + (to[0] - from[0]) * f, from[1] + (to[1] - from[1]) * f);
            rt.frame(0.12 + k as f64 / 60.0);
        }
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.5);
        rt.frame(0.52);
    }

    #[test]
    fn dragging_io_onto_a_strip_sends_there_and_a_plug_pulled_off_unplugs() {
        let mut s = State::new();
        crate::demo::routing(&mut s);
        let ids: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
        let (drums, bass, pad) = (ids[0], ids[1], ids[2]);
        s.dock = crate::app::Dock::Mixer;
        let mut rt = crate::cursor::window(s);
        let center = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        let io = center(crate::cursor::rect(&rt, &format!("dock-io-{}", drums.0)));
        let strip = center(crate::cursor::rect(&rt, &format!("strip-{}", bass.0)));
        pull(&mut rt, io, strip);
        assert_eq!(sends(&mut rt, drums), vec![bass], "the docked mixer's I/O sends to the strip it's dropped on");

        rt.update(|s, _| s.big_mixer());
        rt.frame(1.0);
        rt.frame(1.02);
        let mut first = 0;
        rt.update(|s, _| first = s.project.track(pad).unwrap().sends[0].id.0);
        let plug = center(crate::cursor::rect(&rt, &format!("routing-plug-{}-{first}", pad.0)));
        let strip = center(crate::cursor::rect(&rt, &format!("strip-{}", drums.0)));
        pull(&mut rt, plug, strip);
        assert_eq!(sends(&mut rt, pad), vec![drums], "a send's plug moves it to another strip");
        let plug = center(crate::cursor::rect(&rt, &format!("routing-plug-{}-{first}", pad.0)));
        pull(&mut rt, plug, [plug[0], 60.0]);
        assert!(sends(&mut rt, pad).is_empty(), "dropped off the strips it's removed");
    }
}
