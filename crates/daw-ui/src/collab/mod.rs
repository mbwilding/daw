//! Collaborate: others join the session on this computer, or this one joins theirs, with no
//! server between. The host's project is the truth. Each person's changes to the song and mix
//! are found by comparing their project with how it last was (`daw_core::sync::diff`) and
//! sent to the host, which applies everyone's in the order they arrive and passes them on.
//! A guest keeps the host's confirmed project and lays its own unconfirmed changes on top.
//! Solo, arming, inputs and the like stay with each person. Files go to whoever lacks them.

pub mod net;
pub mod proto;
mod proxy;

pub use proxy::engine_view;
#[cfg(test)]
use proxy::upto as proxy_upto;

use crate::app::State;
use daw_core::paths::{edit_files_mut, files_mut};
use daw_core::sync::diff;
use daw_core::{Edit, Project, TrackId};
use net::{Conn, Event, Invite, Sink};
use proto::{Hello, Msg, Person, Presence};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

/// How often changes and whereabouts go out, at most.
const DIFF_SECS: f64 = 1.0 / 30.0;
/// How often the project is compared even when nothing said it changed.
const RECHECK_SECS: f64 = 1.0;
const PRESENCE_SECS: f64 = 0.1;
/// How long a finished recording's level is kept to draw while its file arrives.
const LIVE_KEEP_SECS: f64 = 120.0;
/// File parts sent at a time.
const PART: usize = 256 * 1024;
/// How often plugins' own changes are taken into the project to share, at most.
const PLUGIN_SECS: f64 = 0.5;
/// How often the MIDI being recorded goes to the others.
const NOTES_SECS: f64 = 0.1;

struct Guest {
    peer: u16,
    conn: Conn,
    hello: Hello,
    /// Files this guest sent, by the path they have them at, to where they're kept here.
    uploads: HashMap<String, PathBuf>,
}

/// Changes sent to the host (or waiting on files to reach it first) and not yet confirmed.
struct Batch {
    sent: bool,
    edits: Vec<Edit>,
}

enum Role {
    Host { listener: net::Listener, guests: Vec<Guest>, invite: Invite, mapped: Option<Result<std::net::IpAddr, String>> },
    Guest { conn: Option<Conn>, base: Option<Box<Project>>, pending: VecDeque<Batch> },
}

/// A recording someone else is making, as its level comes in.
#[derive(Clone, Debug)]
pub struct RemoteLive {
    pub by: u16,
    pub track: TrackId,
    pub start: f64,
    pub per: f64,
    pub peaks: Vec<[f32; 2]>,
    pub notes: Vec<crate::recording::LiveNote>,
    /// When it stopped, by the frame clock.
    pub done: Option<f64>,
}

pub struct Collab {
    role: Role,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    pub me: u16,
    pub people: Vec<Person>,
    pub presence: HashMap<u16, Presence>,
    /// The song and mix as everyone else was last told.
    seen: Project,
    /// The project's change count and revision when it was last compared with `seen`.
    diffed: Option<(u64, u64)>,
    last_diff: f64,
    last_check: f64,
    last_capture: f64,
    last_presence: f64,
    sent_presence: Option<Presence>,
    /// Play along with the host.
    pub follow: bool,
    pub password: String,
    /// Where files from the host are kept, and the paths both ways.
    cache: PathBuf,
    local_of: HashMap<PathBuf, PathBuf>,
    host_of: HashMap<PathBuf, PathBuf>,
    asked: HashSet<PathBuf>,
    uploading: HashSet<PathBuf>,
    /// Takes being sent to the host as they record, each told when its file is finished.
    streams: HashMap<PathBuf, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub live: Vec<RemoteLive>,
    live_sent: HashMap<TrackId, usize>,
    notes_sent: f64,
    pub status: String,
    proxy: proxy::Proxies,
    now: f64,
}

impl Collab {
    fn new(me: u16, role: Role, password: String, seen: Project) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            role,
            tx,
            rx,
            me,
            people: Vec::new(),
            presence: HashMap::new(),
            seen,
            diffed: None,
            last_diff: 0.0,
            last_check: 0.0,
            last_capture: 0.0,
            last_presence: 0.0,
            sent_presence: None,
            follow: false,
            password,
            cache: folder("cache"),
            local_of: HashMap::new(),
            host_of: HashMap::new(),
            asked: HashSet::new(),
            uploading: HashSet::new(),
            streams: HashMap::new(),
            live: Vec::new(),
            live_sent: HashMap::new(),
            notes_sent: 0.0,
            status: String::new(),
            proxy: proxy::Proxies::default(),
            now: 0.0,
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self.role, Role::Host { .. })
    }

    pub fn is_guest(&self) -> bool {
        !self.is_host()
    }

    /// Joined and holding the host's project.
    pub fn ready(&self) -> bool {
        match &self.role {
            Role::Host { .. } => true,
            Role::Guest { base, .. } => base.is_some(),
        }
    }

    pub fn invite(&self) -> Option<String> {
        match &self.role {
            Role::Host { invite, .. } => Some(invite.code()),
            Role::Guest { .. } => None,
        }
    }

    pub fn person(&self, peer: u16) -> Option<&Person> {
        self.people.iter().find(|p| p.peer == peer)
    }

    /// The controls of a plugin this guest lacks, sent with the host's render of its track.
    pub fn controls(&self, track: TrackId, slot: u32) -> Option<&[proto::Control]> {
        self.proxy.have.get(&track)?.controls.iter().find(|(s, _)| *s == slot).map(|(_, c)| c.as_slice())
    }

    /// This guest hears the host's render of `track`, for a plugin it lacks.
    pub fn rendered(&self, track: TrackId) -> bool {
        self.proxy.have.contains_key(&track) && self.proxy.ready.contains(&track)
    }

    /// Changes this guest has made that the host hasn't confirmed.
    pub fn unconfirmed(&self) -> usize {
        match &self.role {
            Role::Guest { pending, .. } => pending.len(),
            Role::Host { .. } => 0,
        }
    }

    /// Addresses the session can be reached at, for the host.
    pub fn addresses(&self) -> Vec<std::net::SocketAddr> {
        match &self.role {
            Role::Host { invite, .. } => invite.addrs.clone(),
            Role::Guest { .. } => Vec::new(),
        }
    }

    /// What the router said about opening the port, for the host.
    pub fn router(&self) -> Option<Result<std::net::IpAddr, String>> {
        match &self.role {
            Role::Host { mapped, .. } => mapped.clone(),
            Role::Guest { .. } => None,
        }
    }

    fn conns(&self) -> impl Iterator<Item = &Conn> {
        let (guests, host) = match &self.role {
            Role::Host { guests, .. } => (guests.as_slice(), None),
            Role::Guest { conn, .. } => (&[][..], conn.as_ref()),
        };
        guests.iter().map(|g| &g.conn).chain(host)
    }

    /// To everyone else: from the host to every guest, from a guest to the host.
    fn broadcast(&self, msg: &Msg) {
        for c in self.conns() {
            c.send(msg.clone());
        }
    }

    fn to_guests_except(&self, except: u16, msg: &Msg) {
        if let Role::Host { guests, .. } = &self.role {
            for g in guests.iter().filter(|g| g.peer != except) {
                g.conn.send(msg.clone());
            }
        }
    }

    /// Where this computer keeps the host's file `host`, asking for it the first time.
    fn local_path(&mut self, host: &Path) -> PathBuf {
        if let Some(l) = self.local_of.get(host) {
            return l.clone();
        }
        let name = host.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let local = net::place(&self.cache, &host.to_string_lossy(), &name);
        self.local_of.insert(host.to_path_buf(), local.clone());
        self.host_of.insert(local.clone(), host.to_path_buf());
        if !local.exists() && self.asked.insert(host.to_path_buf()) {
            self.broadcast(&Msg::Need { paths: vec![host.to_path_buf()] });
        }
        local
    }

    /// Point the host's paths in `e` at this computer's copies.
    fn localise(&mut self, e: &mut Edit) {
        let mut found = Vec::new();
        edit_files_mut(e, &mut |p| found.push(p.clone()));
        let map: HashMap<PathBuf, PathBuf> = found.into_iter().map(|p| (p.clone(), self.local_path(&p))).collect();
        edit_files_mut(e, &mut |p| {
            if let Some(l) = map.get(p) {
                *p = l.clone();
            }
        });
    }

    fn info(&self) -> serde_json::Value {
        serde_json::json!({
            "role": if self.is_host() { "host" } else { "guest" },
            "me": self.me,
            "ready": self.ready(),
            "people": self.people,
            "presence": self.presence.values().collect::<Vec<_>>(),
            "follow": self.follow,
            "invite": self.invite(),
            "password": self.is_host().then_some(&self.password),
            "addresses": self.addresses().iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            "router": self.router().map(|r| r.map(|ip| ip.to_string())),
            "unconfirmed": self.unconfirmed(),
            "waiting_for_files": self.asked.iter().filter(|p| self.local_of.get(*p).is_some_and(|l| !l.exists())).count(),
            "proxies": self.proxy.json(),
            "status": self.status,
        })
    }
}

/// A folder of the app's own for sessions.
pub(crate) fn folder(name: &str) -> PathBuf {
    crate::dirs::data().unwrap_or_else(|| std::env::temp_dir().join(format!("daw-{}", std::process::id()))).join("collab").join(name)
}

fn colour(peer: u16) -> daw_core::project::Rgb {
    let p = daw_core::project::PALETTE;
    p[(peer as usize * 3 + 1) % p.len()]
}

/// The name this computer goes by, from the settings or the account.
fn my_name(s: &State) -> String {
    let n = s.settings.collab.name.trim();
    if !n.is_empty() {
        return n.to_string();
    }
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into())
}

impl State {
    pub fn collab_info(&self) -> serde_json::Value {
        self.collab.as_ref().map_or(serde_json::Value::Null, Collab::info)
    }

    /// Open a session on this computer for others to join, and give the invite.
    pub fn host_session(&mut self, password: Option<String>) -> Result<String, String> {
        if self.collab.is_some() {
            return Err("already in a session; leave it first".into());
        }
        self.project.assign_item_ids();
        let wake = self.waker.clone().unwrap_or_else(|| std::sync::Arc::new(|| {}));
        let password = password.filter(|p| !p.trim().is_empty()).unwrap_or_else(net::password);
        let sink = Sink { dir: self.upload_dir(), named: true };
        let mut c = Collab::new(0, Role::Guest { conn: None, base: None, pending: VecDeque::new() }, password.clone(), self.project.clone());
        let listener = net::host(self.settings.collab.port, &password, sink, c.tx.clone(), wake.clone()).map_err(|e| format!("can't listen for others: {e}"))?;
        let port = listener.port;
        let mut addrs: Vec<std::net::SocketAddr> = if net::LOOPBACK_ONLY { Vec::new() } else { net::lan_ip().map(|ip| (ip, port).into()).into_iter().collect() };
        if addrs.is_empty() {
            addrs.push((std::net::Ipv4Addr::LOCALHOST, port).into());
        }
        if !net::LOOPBACK_ONLY {
            net::map_port(port, c.tx.clone(), wake);
        }
        c.role = Role::Host { listener, guests: Vec::new(), invite: Invite { addrs, password }, mapped: None };
        c.people = vec![Person { peer: 0, name: my_name(self), colour: colour(0) }];
        c.status = format!("Hosting on port {port}");
        let code = c.invite().unwrap_or_default();
        self.collab = Some(c);
        Ok(code)
    }

    /// Join the session an invite code, or a host name or address, leads to.
    pub fn join_session(&mut self, target: &str, password: Option<&str>) -> Result<(), String> {
        if self.collab.is_some() {
            return Err("already in a session; leave it first".into());
        }
        if self.history.dirty() {
            return Err("save or close your project first: joining replaces it with the host's".into());
        }
        let (addrs, password) = match Invite::parse(target) {
            Some(i) => (i.addrs, password.map(str::to_string).filter(|p| !p.is_empty()).unwrap_or(i.password)),
            None => (net::resolve(target, self.settings.collab.port)?, password.map(str::to_string).filter(|p| !p.is_empty()).ok_or("give the session's password")?),
        };
        let wake = self.waker.clone().unwrap_or_else(|| std::sync::Arc::new(|| {}));
        let mut c = Collab::new(u16::MAX, Role::Guest { conn: None, base: None, pending: VecDeque::new() }, password.clone(), Project::default());
        let hello = Hello { name: my_name(self), version: proto::VERSION, plugins: self.catalog.plugins.iter().map(|p| p.id.clone()).collect() };
        net::join(addrs, &password, hello, Sink { dir: c.cache.clone(), named: false }, c.tx.clone(), wake);
        c.status = "Connecting…".into();
        self.collab = Some(c);
        Ok(())
    }

    pub fn leave_session(&mut self) {
        let Some(c) = self.collab.take() else { return };
        c.broadcast(&Msg::Bye);
        for conn in c.conns() {
            conn.close();
        }
        if let Role::Host { listener, .. } = &c.role {
            if !net::LOOPBACK_ONLY {
                net::unmap_port(listener.port);
            }
        } else {
            self.left_as_guest();
        }
        self.sync();
        self.notice = Some("Left the session".into());
    }

    /// The host's project stays open here as a new, unsaved one.
    fn left_as_guest(&mut self) {
        self.path = None;
        self.history.touch();
    }

    /// Where files guests send are kept: beside the project, or in the app's folder.
    fn upload_dir(&self) -> PathBuf {
        match self.path.as_ref().and_then(|p| p.parent()) {
            Some(dir) => dir.join(daw_core::gather::MEDIA_DIR),
            None => folder("received"),
        }
    }

    /// Everyone plays from `at`.
    pub fn play_for_everyone(&mut self, at: f64) {
        if let Some(c) = &self.collab {
            c.broadcast(&Msg::PlayAll { at });
        }
        self.seek(at);
        self.set_playing(true);
    }

    /// Send and take changes. Returns whether the window should redraw.
    pub(crate) fn collab_tick(&mut self, t: f64) -> bool {
        let Some(c) = self.collab.as_mut() else { return false };
        c.now = t;
        let events: Vec<Event> = c.rx.try_iter().collect();
        let mut redraw = !events.is_empty();
        let edits_in = events.iter().any(|e| matches!(e, Event::Msg { msg: Msg::Edits { .. }, .. }));
        if edits_in || t - c.last_diff >= DIFF_SECS {
            self.send_changes(t, edits_in);
        }
        let mut rebuild = false;
        for e in events {
            rebuild |= self.collab_event(e);
            if self.collab.is_none() {
                return true;
            }
        }
        if rebuild {
            self.rebuild_from_host();
        }
        self.flush_outbox();
        redraw |= self.send_presence(t);
        self.send_live();
        redraw |= self.follow_host();
        self.proxy_tick();
        if let Some(c) = self.collab.as_mut() {
            let before = c.live.len();
            c.live.retain(|l| l.done.is_none_or(|d| t - d < LIVE_KEEP_SECS));
            redraw |= before != c.live.len();
        }
        redraw
    }

    /// Send what changed in the song and mix since last time. Compares the project only when
    /// something changed it, unless `force`, or a while has passed.
    fn send_changes(&mut self, t: f64, force: bool) {
        let Some(c) = self.collab.as_mut() else { return };
        c.last_diff = t;
        if !c.ready() {
            return;
        }
        if t - c.last_capture >= PLUGIN_SECS && self.engine.as_ref().is_some_and(daw_engine::Engine::unsaved_plugins) {
            c.last_capture = t;
            self.capture_plugins();
        }
        let stamp = (self.changes, self.history.revision());
        let Some(c) = self.collab.as_mut() else { return };
        if !force && c.diffed == Some(stamp) && t - c.last_check < RECHECK_SECS {
            return;
        }
        c.diffed = Some(stamp);
        c.last_check = t;
        self.project.assign_item_ids();
        let edits = diff(&c.seen, &self.project);
        if edits.is_empty() {
            return;
        }
        if !edits.iter().all(|e| e.clone().apply(&mut c.seen).is_ok()) {
            c.seen.clone_from(&self.project);
        }
        match &mut c.role {
            Role::Host { .. } => c.broadcast(&Msg::Edits { by: 0, edits, whole: true }),
            Role::Guest { pending, .. } => pending.push_back(Batch { sent: false, edits }),
        }
    }

    /// Send a guest's waiting changes in order, once every file they name has reached the host.
    fn flush_outbox(&mut self) {
        let Some(c) = self.collab.as_mut() else { return };
        let me = c.me;
        let Role::Guest { conn: Some(conn), pending, .. } = &mut c.role else { return };
        let conn = conn.clone();
        let mut uploads = Vec::new();
        for b in pending.iter_mut().filter(|b| !b.sent) {
            let mut paths = Vec::new();
            for e in &mut b.edits {
                edit_files_mut(e, &mut |p| paths.push(p.clone()));
            }
            let unknown: Vec<PathBuf> = paths.into_iter().filter(|p| !c.host_of.contains_key(p)).collect();
            if !unknown.is_empty() {
                for p in unknown {
                    if let Some(done) = c.streams.get(&p) {
                        done.store(true, std::sync::atomic::Ordering::Relaxed);
                    } else if p.is_file() && c.uploading.insert(p.clone()) {
                        uploads.push(p);
                    } else if !p.is_file() {
                        c.host_of.insert(p.clone(), p.clone());
                    }
                }
                break;
            }
            let mut edits = b.edits.clone();
            for e in &mut edits {
                edit_files_mut(e, &mut |p| {
                    if let Some(h) = c.host_of.get(p) {
                        *p = h.clone();
                    }
                });
            }
            conn.send(Msg::Edits { by: me, edits, whole: true });
            b.sent = true;
        }
        for p in uploads {
            send_file(conn.clone(), p.clone(), p.to_string_lossy().into_owned());
        }
    }

    /// Lay this guest's unconfirmed changes over the host's project again.
    fn rebuild_from_host(&mut self) {
        let Some(c) = self.collab.as_mut() else { return };
        let Role::Guest { base: Some(base), pending, .. } = &c.role else { return };
        let mut p = Project::clone(base);
        for b in pending {
            for e in &b.edits {
                let _ = e.clone().apply(&mut p);
            }
        }
        p.keep_personal(&self.project);
        c.seen.clone_from(&p);
        let item = self.item.and_then(|r| self.item(r)).map(|i| i.id);
        self.project = p;
        self.refresh_refs(item);
        self.history.touch();
        self.sync();
    }

    /// Point the selection at the same things after the project changed under it.
    fn refresh_refs(&mut self, item: Option<daw_core::ItemId>) {
        self.item = item.and_then(|id| self.project.find_item(id)).map(|(track, index)| crate::media::ItemRef { track, index });
        if self.item.is_none() {
            self.item_drag = None;
            self.piano.drag = None;
            self.piano.cc_drag = None;
            self.piano.expr_drag = None;
        }
        if self.selected.is_some_and(|id| self.project.track(id).is_none()) {
            self.selected = self.project.tracks.first().map(|t| t.id);
        }
        let project = &self.project;
        self.picked.retain(|id| project.track(*id).is_some());
    }

    /// Take one event from the network. Returns whether a guest must rebuild its project.
    fn collab_event(&mut self, e: Event) -> bool {
        match e {
            Event::Joined { peer, hello, conn } => self.guest_joined(peer, hello, conn),
            Event::Connected { conn } => {
                if let Some(c) = self.collab.as_mut()
                    && let Role::Guest { conn: slot, .. } = &mut c.role
                {
                    *slot = Some(conn);
                    c.status = "Joining…".into();
                }
            }
            Event::Failed(why) => {
                self.collab = None;
                self.notice = Some(format!("Couldn't join: {why}"));
            }
            Event::Mapped(r) => {
                if let Some(c) = self.collab.as_mut()
                    && let Role::Host { mapped, invite, listener, .. } = &mut c.role
                {
                    if let Ok(ip) = &r {
                        let a = std::net::SocketAddr::new(*ip, listener.port);
                        if !invite.addrs.contains(&a) {
                            invite.addrs.push(a);
                        }
                    }
                    *mapped = Some(r);
                }
            }
            Event::Stored { peer, key, path } => self.stored(peer, key, path),
            Event::Gone { peer, why } => self.gone(peer, why),
            Event::Msg { peer, msg } => return self.collab_msg(peer, msg),
        }
        false
    }

    fn guest_joined(&mut self, peer: u16, hello: Hello, conn: Conn) {
        if hello.version != proto::VERSION {
            conn.send(Msg::Refused { why: "a different version of daw".into() });
            return conn.close();
        }
        self.send_changes(self.collab.as_ref().map_or(0.0, |c| c.now), true);
        let Some(c) = self.collab.as_mut() else { return };
        c.seen.name.clone_from(&self.project.name);
        let name = hello.name.clone();
        c.people.push(Person { peer, name: name.clone(), colour: colour(peer) });
        let project = Box::new(Project { midi_maps: Vec::new(), ..c.seen.clone() });
        conn.send(Msg::Welcome { peer, next_id: self.project.first_id(peer as u64), project, people: c.people.clone() });
        if let Role::Host { guests, .. } = &mut c.role {
            guests.push(Guest { peer, conn, hello, uploads: HashMap::new() });
        }
        c.broadcast(&Msg::People { people: c.people.clone() });
        self.notice = Some(format!("{name} joined"));
    }

    fn gone(&mut self, peer: u16, why: String) {
        let Some(c) = self.collab.as_mut() else { return };
        if c.is_guest() {
            self.collab = None;
            self.left_as_guest();
            self.notice = Some(format!("The session ended ({why}). The project stays open here, unsaved"));
            return;
        }
        let name = c.person(peer).map(|p| p.name.clone()).unwrap_or_default();
        if let Role::Host { guests, .. } = &mut c.role {
            guests.retain(|g| g.peer != peer);
        }
        c.people.retain(|p| p.peer != peer);
        c.presence.remove(&peer);
        c.live.retain(|l| l.by != peer);
        c.broadcast(&Msg::People { people: c.people.clone() });
        self.notice = Some(format!("{name} left"));
    }

    /// A file sent in parts arrived: a guest's upload at the host, or the host's file at a guest.
    fn stored(&mut self, peer: u16, key: String, path: PathBuf) {
        let Some(c) = self.collab.as_mut() else { return };
        match &mut c.role {
            Role::Host { guests, .. } => {
                if let Some(g) = guests.iter_mut().find(|g| g.peer == peer) {
                    g.uploads.insert(key.clone(), path.clone());
                    g.conn.send(Msg::Stored { key, path });
                }
            }
            Role::Guest { .. } => {
                let host = PathBuf::from(&key);
                let local = c.local_path(&host);
                if path != local {
                    let _ = std::fs::rename(&path, &local);
                }
                c.proxy.arrived(&local);
                self.media.retry(&local);
                self.sync();
            }
        }
    }

    fn collab_msg(&mut self, peer: u16, msg: Msg) -> bool {
        let Some(c) = self.collab.as_mut() else { return false };
        match msg {
            Msg::Hello(_) | Msg::Part { .. } | Msg::Bye => {}
            Msg::Welcome { peer: me, next_id, project, people } => self.welcome(me, next_id, *project, people),
            Msg::Refused { why } => {
                self.collab = None;
                self.notice = Some(format!("The host turned you away: {why}"));
            }
            Msg::People { people } => c.people = people,
            Msg::Presence(p) => {
                if c.is_host() {
                    c.to_guests_except(peer, &Msg::Presence(p.clone()));
                }
                c.presence.insert(p.peer, p);
            }
            Msg::PlayAll { at } => {
                if c.is_host() {
                    c.to_guests_except(peer, &Msg::PlayAll { at });
                }
                self.seek(at);
                self.set_playing(true);
            }
            Msg::Need { paths } => self.send_needed(peer, paths),
            Msg::Stored { key, path } => {
                let local = PathBuf::from(key);
                c.uploading.remove(&local);
                c.host_of.insert(local.clone(), path.clone());
                c.local_of.insert(path, local);
            }
            Msg::Edits { by, edits, whole } => return self.take_edits(peer, by, edits, whole),
            Msg::Proxy { track, proxy } => self.take_proxy(track, proxy),
            Msg::Live { by, track, start, per, from, peaks } => {
                if c.is_host() {
                    c.to_guests_except(peer, &Msg::Live { by, track, start, per, from, peaks: peaks.clone() });
                }
                let l = match c.live.iter_mut().find(|l| l.by == by && l.track == track && l.done.is_none()) {
                    Some(l) => l,
                    None => {
                        c.live.push(RemoteLive { by, track, start, per, peaks: Vec::new(), notes: Vec::new(), done: None });
                        c.live.last_mut().expect("pushed")
                    }
                };
                l.peaks.truncate(from);
                l.peaks.extend(peaks);
            }
            Msg::LiveNotes { by, track, start, notes } => {
                if c.is_host() {
                    c.to_guests_except(peer, &Msg::LiveNotes { by, track, start, notes: notes.clone() });
                }
                match c.live.iter_mut().find(|l| l.by == by && l.track == track && l.done.is_none()) {
                    Some(l) => l.notes = notes,
                    None => c.live.push(RemoteLive { by, track, start, per: 0.0, peaks: Vec::new(), notes, done: None }),
                }
            }
            Msg::LiveDone { by } => {
                if c.is_host() {
                    c.to_guests_except(peer, &Msg::LiveDone { by });
                }
                let now = c.now;
                for l in c.live.iter_mut().filter(|l| l.by == by && l.done.is_none()) {
                    l.done = Some(now);
                }
            }
        }
        false
    }

    fn welcome(&mut self, me: u16, next_id: u64, mut project: Project, people: Vec<Person>) {
        let Some(c) = self.collab.as_mut() else { return };
        c.me = me;
        c.people = people;
        let mut found = Vec::new();
        files_mut(&mut project, &mut |p| found.push(p.clone()));
        let map: HashMap<PathBuf, PathBuf> = found.into_iter().map(|p| (p.clone(), c.local_path(&p))).collect();
        files_mut(&mut project, &mut |p| {
            if let Some(l) = map.get(p) {
                *p = l.clone();
            }
        });
        let mut mine = Project { next_id, ..Project::default() };
        mine.name = project.name.clone();
        mine.metronome = self.project.metronome;
        project.keep_personal(&mine);
        c.seen.clone_from(&project);
        c.status = format!("In {}'s session", c.person(0).map_or("the host", |p| p.name.as_str()));
        if let Role::Guest { base, .. } = &mut c.role {
            *base = Some(Box::new(project.clone()));
        }
        let c = self.collab.take();
        self.replace(project, None);
        self.collab = c;
        self.notice = Some("Joined the session".into());
    }

    /// Changes from someone, in the host's order. The host applies a guest's and passes them on;
    /// a guest applies them to the host's project it keeps.
    fn take_edits(&mut self, from: u16, by: u16, mut edits: Vec<Edit>, whole: bool) -> bool {
        let Some(c) = self.collab.as_mut() else { return false };
        match &mut c.role {
            Role::Host { guests, .. } => {
                let Some(g) = guests.iter().find(|g| g.peer == from) else { return false };
                for e in &mut edits {
                    edit_files_mut(e, &mut |p| {
                        if let Some(h) = g.uploads.get(&*p.to_string_lossy()) {
                            *p = h.clone();
                        }
                    });
                }
                let item = self.item.and_then(|r| self.item(r)).map(|i| i.id);
                let Some(c) = self.collab.as_mut() else { return false };
                let sent = edits.len();
                let mut applied = Vec::new();
                for e in edits {
                    if e.clone().apply(&mut self.project).is_ok() {
                        let _ = e.clone().apply(&mut c.seen);
                        applied.push(e);
                    }
                }
                let whole = whole && applied.len() == sent;
                c.broadcast(&Msg::Edits { by: from, edits: applied, whole });
                self.refresh_refs(item);
                self.history.touch();
                self.sync();
                false
            }
            Role::Guest { .. } => {
                for e in &mut edits {
                    c.localise(e);
                }
                let me = c.me;
                let Role::Guest { base: Some(base), pending, .. } = &mut c.role else { return false };
                for e in edits {
                    let _ = e.apply(base);
                }
                if by == me {
                    if pending.front().is_some_and(|b| b.sent) {
                        pending.pop_front();
                    }
                    !whole
                } else {
                    true
                }
            }
        }
    }

    /// Send a guest the files it asked for, from a thread, if the project uses them.
    fn send_needed(&mut self, peer: u16, paths: Vec<PathBuf>) {
        let Some(c) = self.collab.as_ref() else { return };
        let Role::Host { guests, .. } = &c.role else { return };
        let Some(g) = guests.iter().find(|g| g.peer == peer) else { return };
        let used: HashSet<&Path> = self.project.media().chain(c.proxy.paths()).collect();
        for p in paths.into_iter().filter(|p| used.contains(p.as_path())) {
            send_file(g.conn.clone(), p.clone(), p.to_string_lossy().into_owned());
        }
    }

    /// Tell the others where this person is, when it changes.
    fn send_presence(&mut self, t: f64) -> bool {
        let playhead = if self.playing { self.engine.as_mut().map_or(self.cursor, |e| e.secs()) } else { self.cursor };
        let (playing, recording, track) = (self.playing, self.is_recording(), self.selected);
        let Some(c) = self.collab.as_mut() else { return false };
        if !c.ready() || t - c.last_presence < PRESENCE_SECS {
            return false;
        }
        c.last_presence = t;
        let p = Presence { peer: c.me, playhead, playing, recording, track };
        if c.sent_presence.as_ref() == Some(&p) {
            return false;
        }
        c.sent_presence = Some(p.clone());
        c.broadcast(&Msg::Presence(p));
        !c.presence.is_empty()
    }

    /// Send the level of anything recording here as it comes in.
    fn send_live(&mut self) {
        let recording = self.is_recording();
        let rate = self.media.rate().max(1) as f64;
        let Some(c) = self.collab.as_mut() else { return };
        if !c.ready() {
            return;
        }
        if !recording {
            if !c.live_sent.is_empty() {
                c.live_sent.clear();
                c.broadcast(&Msg::LiveDone { by: c.me });
            }
            return;
        }
        let Ok(live) = self.live.lock() else { return };
        if let Role::Guest { conn: Some(conn), .. } = &c.role {
            for path in live.iter().filter_map(|t| t.path.as_ref()) {
                if !c.streams.contains_key(path) && c.uploading.insert(path.clone()) {
                    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    c.streams.insert(path.clone(), done.clone());
                    stream_file(conn.clone(), path.clone(), done);
                }
            }
        }
        for take in live.iter() {
            let sent = c.live_sent.entry(take.track).or_insert(0);
            if take.peaks.len() <= *sent {
                continue;
            }
            let from = *sent;
            *sent = take.peaks.len();
            c.broadcast(&Msg::Live { by: c.me, track: take.track, start: take.start as f64 / rate, per: daw_engine::LIVE_FRAMES as f64 / rate, from, peaks: take.peaks[from..].to_vec() });
        }
        drop(live);
        if c.now - c.notes_sent >= NOTES_SECS
            && let Some(r) = self.recording.as_ref().filter(|r| !r.stopping && !r.midi.is_empty())
        {
            c.notes_sent = c.now;
            for &track in &r.midi {
                c.live_sent.entry(track).or_insert(0);
                c.broadcast(&Msg::LiveNotes { by: c.me, track, start: r.from, notes: r.notes.clone() });
            }
        }
    }

    /// Keep up with the host's playback while following it.
    fn follow_host(&mut self) -> bool {
        let Some(c) = self.collab.as_ref() else { return false };
        if !c.follow || c.is_host() {
            return false;
        }
        let Some(h) = c.presence.get(&0).cloned() else { return false };
        if h.playing && !self.playing {
            self.seek(h.playhead);
            self.set_playing(true);
            return true;
        }
        if !h.playing && self.playing {
            self.set_playing(false);
            self.seek(h.playhead);
            return true;
        }
        if h.playing {
            let here = self.engine.as_mut().map_or(self.cursor, |e| e.secs());
            if (here - h.playhead).abs() > 0.3 {
                self.seek(h.playhead);
                return true;
            }
        }
        false
    }
}

/// Send a file in parts from a thread.
fn send_file(conn: Conn, path: PathBuf, key: String) {
    let _ = std::thread::Builder::new().name("collab-send".into()).spawn(move || {
        use std::io::Read;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        let mut buf = vec![0u8; PART];
        loop {
            let n: usize = f.read(&mut buf).unwrap_or_default();
            if !conn.send_bulk(Msg::Part { key: key.clone(), name: name.clone(), done: n == 0, at: None }, buf[..n].to_vec()) || n == 0 {
                return;
            }
        }
    });
}

/// Send a file as it's written, then, once `done` says it's finished, the rest and its start
/// again, where a WAV file's header is completed last. Gives up if the file goes or stops
/// growing for long without finishing, as a take thrown away does.
fn stream_file(conn: Conn, path: PathBuf, done: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let _ = std::thread::Builder::new().name("collab-stream".into()).spawn(move || {
        use std::io::{Read, Seek, SeekFrom};
        let key = path.to_string_lossy().into_owned();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "take.wav".into());
        let part = |bin: Vec<u8>, done: bool, at: Option<u64>| conn.send_bulk(Msg::Part { key: key.clone(), name: name.clone(), done, at }, bin);
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        let mut buf = vec![0u8; PART];
        let mut idle = std::time::Instant::now();
        loop {
            let finishing = done.load(std::sync::atomic::Ordering::Relaxed);
            let n: usize = f.read(&mut buf).unwrap_or_default();
            if n > 0 {
                idle = std::time::Instant::now();
                if !part(buf[..n].to_vec(), false, None) {
                    return;
                }
                continue;
            }
            if finishing {
                let mut head = vec![0u8; 4096];
                let k = f.seek(SeekFrom::Start(0)).and_then(|_| f.read(&mut head)).unwrap_or_default();
                head.truncate(k);
                let _ = part(head, false, Some(0)) && part(Vec::new(), true, None);
                return;
            }
            if !path.is_file() || idle.elapsed() > std::time::Duration::from_secs(300) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    });
}

#[cfg(test)]
mod tests;

/// The same as hosted here, to see how it looks.
pub fn hosting_scene(s: &mut State) {
    scene(s);
    let Some(c) = s.collab.as_mut() else { return };
    c.me = 0;
    c.password = "K7QD-M2XA-9TFR-W4HN".into();
    let addrs = vec![std::net::SocketAddr::from(([192, 168, 1, 20], 47800)), std::net::SocketAddr::from(([203, 0, 113, 7], 47800))];
    c.role = Role::Host { listener: net::Listener::idle(47800), guests: Vec::new(), invite: Invite { addrs, password: c.password.clone() }, mapped: Some(Ok(std::net::IpAddr::from([203, 0, 113, 7]))) };
    c.presence.remove(&0);
    c.presence.insert(1, Presence { peer: 1, playhead: 12.0, playing: false, recording: false, track: s.project.tracks.get(1).map(|t| t.id) });
    s.settings.collab.name = "Sam".into();
}

/// A session with others in it, to see how it looks.
pub fn scene(s: &mut State) {
    let mut c = Collab::new(1, Role::Guest { conn: None, base: Some(Box::new(s.project.clone())), pending: VecDeque::new() }, String::new(), s.project.clone());
    c.people = ["Sam", "Alex", "Jo"].iter().enumerate().map(|(k, n)| Person { peer: k as u16, name: n.to_string(), colour: colour(k as u16) }).collect();
    s.settings.collab.name = "Alex".into();
    let tracks: Vec<TrackId> = s.project.tracks.iter().map(|t| t.id).collect();
    let bar = s.project.tempo.bar_start(1.0);
    c.presence.insert(0, Presence { peer: 0, playhead: bar * 3.5, playing: true, recording: false, track: tracks.first().copied() });
    c.presence.insert(2, Presence { peer: 2, playhead: bar * 6.0, playing: false, recording: true, track: tracks.get(2).copied() });
    let peaks: Vec<[f32; 2]> = (0..600).map(|i| {
        let v = ((i as f32 * 0.05).sin().abs() * 0.6 + 0.2) * (1.0 + (i as f32 * 0.31).sin()) * 0.5;
        [-v, v]
    }).collect();
    if let Some(&t) = tracks.get(2) {
        c.live.push(RemoteLive { by: 2, track: t, start: bar * 4.0, per: bar * 2.0 / 600.0, peaks, notes: Vec::new(), done: None });
    }
    if let (Some(&t), Ok(path)) = (tracks.get(3), std::env::current_exe()) {
        let mut r = daw_core::PluginRef::new("com.example.tape", "Example Audio", None);
        r.params = daw_core::plugin::Params(vec![("Drive".into(), 6.5), ("Wow".into(), 0.2), ("Flutter".into(), 0.35), ("Hiss".into(), -48.0), ("Speed".into(), 1.0), ("Mix".into(), 0.8)]);
        let mut slot = daw_core::FxSlot::plugin("Tape Deck", daw_core::PluginFormat::Clap, r);
        slot.id = 7;
        let control = |name: &str, min: f64, max: f64, default: f64, steps: u32| proto::Control { name: name.into(), min, max, default, steps };
        let controls = vec![(7, vec![control("Drive", 0.0, 24.0, 0.0, 0), control("Wow", 0.0, 1.0, 0.0, 0), control("Flutter", 0.0, 1.0, 0.0, 0), control("Hiss", -96.0, 0.0, -96.0, 0), control("Speed", 0.0, 2.0, 1.0, 2), control("Mix", 0.0, 1.0, 1.0, 0)])];
        if let Some(track) = s.project.tracks.get_mut(3) {
            track.fx.push(slot);
        }
        c.proxy.have.insert(t, proto::Proxy { path, start: 0.0, length: 1.0, upto: 7, controls });
        c.proxy.ready.insert(t);
    }
    c.follow = true;
    s.collab = Some(c);
    s.cursor = bar * 2.0;
}
