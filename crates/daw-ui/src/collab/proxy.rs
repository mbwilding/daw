//! Playing what a guest can't run: when a track uses a plugin a guest doesn't have, the host
//! renders the track's sound up to that plugin and sends the file. The guest plays it in place
//! of the items and those effects, with the rest of the chain, fader, pan, mute and sends live,
//! and the host renders again a moment after the track changes.

use super::proto::{Control, Msg, Proxy};
use super::Role;
use crate::app::State;
use daw_core::{Project, TrackId};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// Seconds a track must stay the same before it's rendered again.
const SETTLE: f64 = 2.0;
/// How often the host looks for tracks to render.
const LOOK: f64 = 0.5;
const TAIL: f64 = 4.0;

type Key = [u8; 32];

struct Render {
    track: TrackId,
    key: Key,
    done: Receiver<Result<Proxy, String>>,
    controls: Vec<(u32, Vec<Control>)>,
}

#[derive(Default)]
pub struct Proxies {
    /// Host: the latest render of each track, and what it was made from.
    made: HashMap<TrackId, (Key, Proxy)>,
    /// Host: what each track has been since when, waiting to settle.
    changed: HashMap<TrackId, (Key, f64)>,
    running: Option<Render>,
    /// Host: what each guest was last sent for each track.
    given: HashMap<(u16, TrackId), Option<Key>>,
    /// Host: what each track would render from and to, while the project stays as it was.
    keys: HashMap<TrackId, (u32, Key)>,
    keyed: Option<(u64, u64)>,
    last: f64,
    /// Guest: the renders to play, at this computer's paths.
    pub have: HashMap<TrackId, Proxy>,
    /// Guest: the tracks whose render has arrived.
    pub ready: HashSet<TrackId>,
}

impl Proxies {
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.made.values().map(|(_, p)| p.path.as_path())
    }

    pub fn json(&self) -> serde_json::Value {
        let host: Vec<_> = self.made.iter().map(|(t, (_, p))| serde_json::json!({ "track": t.0, "upto": p.upto, "seconds": p.length })).collect();
        let guest: Vec<_> = self.have.iter().map(|(t, p)| serde_json::json!({ "track": t.0, "upto": p.upto, "ready": self.ready.contains(t) })).collect();
        serde_json::json!({ "rendered": host, "playing": guest, "rendering": self.running.as_ref().map(|r| r.track.0) })
    }

    /// A file reached this guest at `path`: any render kept there can play.
    pub(super) fn arrived(&mut self, path: &Path) {
        if !path.exists() {
            return;
        }
        self.ready.extend(self.have.iter().filter(|(_, x)| x.path == path).map(|(t, _)| *t));
    }
}

/// The effect a track's render must reach for someone with only `plugins`: the last one they
/// lack, by slot id.
pub(super) fn upto(t: &daw_core::Track, plugins: &[String]) -> Option<u32> {
    t.fx.iter().rev().find(|s| s.plugin.as_ref().is_some_and(|p| !plugins.contains(&p.id))).map(|s| s.id)
}

/// The track alone up to effect `upto`, to render, and the stretch it covers.
fn source(p: &Project, id: TrackId, upto: u32) -> Option<(Project, f64, f64)> {
    let keep = p.track(id)?.fx.iter().position(|s| s.id == upto)? + 1;
    crate::freeze::alone_upto(p, id, keep).ok()
}

fn key(alone: &Project, upto: u32) -> Key {
    let mut h = blake3::Hasher::new();
    h.update(&serde_json::to_vec(alone).unwrap_or_default());
    h.update(&upto.to_le_bytes());
    *h.finalize().as_bytes()
}

/// `p` as a guest plays it: each track with a render that has arrived plays it in place of its
/// items and the effects up to the one the render reaches.
pub fn overlay<'a>(p: &'a Project, have: &HashMap<TrackId, Proxy>, ready: &HashSet<TrackId>) -> Cow<'a, Project> {
    let usable = |t: &daw_core::Track| ready.contains(&t.id).then(|| have.get(&t.id)).flatten();
    if !p.tracks.iter().any(|t| usable(t).is_some_and(|x| t.fx.iter().any(|s| s.id == x.upto))) {
        return Cow::Borrowed(p);
    }
    let mut q = p.clone();
    for t in &mut q.tracks {
        let Some(x) = usable(t) else { continue };
        let Some(k) = t.fx.iter().position(|s| s.id == x.upto) else { continue };
        let gone: Vec<u32> = t.fx.drain(..=k).map(|s| s.id).collect();
        t.items = vec![daw_core::Item::audio(x.path.clone(), x.start, x.length)];
        t.automation.retain(|l| !matches!(l.target, daw_core::automation::Target::Param { fx, .. } if gone.contains(&fx)));
    }
    Cow::Owned(q)
}

/// The project as the engine should play it here: with the renders a guest plays in place of
/// plugins it lacks. The engine keeps tracks muted for this person alone silent itself.
pub fn engine_view<'a>(p: &'a Project, c: Option<&super::Collab>) -> Cow<'a, Project> {
    match c {
        Some(c) if c.is_guest() && !c.proxy.ready.is_empty() => overlay(p, &c.proxy.have, &c.proxy.ready),
        _ => Cow::Borrowed(p),
    }
}

impl State {
    /// A guest was sent a render for a track, or told to stop using one.
    pub(super) fn take_proxy(&mut self, track: TrackId, proxy: Option<Proxy>) {
        let Some(c) = self.collab.as_mut() else { return };
        match proxy {
            Some(mut p) => {
                p.path = c.local_path(&p.path);
                if p.path.exists() {
                    c.proxy.ready.insert(track);
                } else {
                    c.proxy.ready.remove(&track);
                }
                c.proxy.have.insert(track, p);
            }
            None => {
                c.proxy.have.remove(&track);
                c.proxy.ready.remove(&track);
            }
        }
        self.sync();
    }

    /// Host: render tracks for guests who lack their plugins, once they've settled, and send them.
    pub(super) fn proxy_tick(&mut self) {
        self.proxy_finished();
        let Some(c) = self.collab.as_mut() else { return };
        let Role::Host { guests, .. } = &c.role else { return };
        if c.now - c.proxy.last < LOOK {
            return;
        }
        c.proxy.last = c.now;
        let now = c.now;
        let mut wanted: HashMap<TrackId, (u32, Vec<u16>)> = HashMap::new();
        for g in guests {
            for t in &self.project.tracks {
                if let Some(u) = upto(t, &g.hello.plugins) {
                    let e = wanted.entry(t.id).or_insert((u, Vec::new()));
                    let at = |id| t.fx.iter().position(|s| s.id == id);
                    if at(u) > at(e.0) {
                        e.0 = u;
                    }
                    e.1.push(g.peer);
                }
            }
        }
        let stamp = (self.changes, self.history.revision());
        if c.proxy.keyed != Some(stamp) {
            c.proxy.keys.clear();
            c.proxy.keyed = Some(stamp);
        }
        let mut start = None;
        for (&track, (u, _)) in &wanted {
            let k = match c.proxy.keys.get(&track) {
                Some(&(at, k)) if at == *u => k,
                _ => {
                    let Some((alone, ..)) = source(&self.project, track, *u) else { continue };
                    let k = key(&alone, *u);
                    c.proxy.keys.insert(track, (*u, k));
                    k
                }
            };
            if c.proxy.made.get(&track).is_some_and(|(m, _)| *m == k) {
                continue;
            }
            let since = c.proxy.changed.entry(track).or_insert((k, now));
            if since.0 != k {
                *since = (k, now);
            }
            if now - since.1 >= SETTLE && start.is_none() && c.proxy.running.is_none() {
                start = Some((track, *u, k));
            }
        }
        for g in guests {
            let tracks: Vec<TrackId> = wanted.keys().copied().chain(c.proxy.given.keys().filter(|(p, _)| *p == g.peer).map(|(_, t)| *t)).collect();
            for track in tracks {
                let wants = wanted.get(&track).is_some_and(|(_, who)| who.contains(&g.peer));
                let now_key = wants.then(|| c.proxy.made.get(&track).map(|(k, _)| *k)).flatten();
                let before = c.proxy.given.get(&(g.peer, track)).copied().flatten();
                if now_key != before {
                    let proxy = now_key.and_then(|_| c.proxy.made.get(&track)).map(|(_, p)| p.clone());
                    if proxy.is_some() || before.is_some() {
                        g.conn.send(Msg::Proxy { track, proxy });
                    }
                    c.proxy.given.insert((g.peer, track), now_key);
                }
            }
        }
        if let Some((track, u, k)) = start {
            self.render_proxy(track, u, k);
        }
    }

    /// The controls of each running plugin in the one track of `alone`.
    fn controls(&self, alone: &Project) -> Vec<(u32, Vec<Control>)> {
        let Some(e) = self.engine.as_ref() else { return Vec::new() };
        let slots = alone.tracks.iter().flat_map(|t| &t.fx).filter_map(|s| Some((s.id, s.plugin.as_ref()?)));
        slots
            .filter_map(|(id, r)| {
                let p = e.plugin_ref(r.instance)?;
                let list = p.params().iter().zip(p.names()).filter(|(i, _)| !i.hidden).map(|(i, n)| Control { name: n.clone(), min: i.min, max: i.max, default: i.default, steps: i.steps }).collect();
                Some((id, list))
            })
            .collect()
    }

    fn render_proxy(&mut self, track: TrackId, upto: u32, key: Key) {
        let Some((alone, start, end)) = source(&self.project, track, upto) else { return };
        let Ok(clips) = self.clips_for([&alone]) else { return };
        let dir = super::folder("renders");
        let hex: String = key[..6].iter().map(|b| format!("{b:02x}")).collect();
        let path: PathBuf = dir.join(format!("track {}-{hex}.wav", track.0));
        let controls = self.controls(&alone);
        let (catalog, rate) = (self.catalog.clone(), self.media.rate());
        let spawned = self.on_thread("collab-render", move || {
            let out = daw_engine::render_range(&alone, rate, &catalog, |p| clips.get(p).cloned(), (start, end), TAIL, |_| {});
            let frames = out.len() / 2;
            std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| daw_media::write_wav(&path, rate, &out, daw_media::WavFormat::Float32).map_err(|e| e.to_string()))
                .map(|()| Proxy { path, start, length: frames as f64 / rate as f64, upto, controls: Vec::new() })
        });
        if let Ok(done) = spawned
            && let Some(c) = self.collab.as_mut()
        {
            c.proxy.running = Some(Render { track, key, done, controls });
        }
    }

    fn proxy_finished(&mut self) {
        let Some(c) = self.collab.as_mut() else { return };
        let Some(r) = &c.proxy.running else { return };
        let Ok(result) = r.done.try_recv() else { return };
        let (track, key, controls) = (r.track, r.key, r.controls.clone());
        c.proxy.running = None;
        match result {
            Ok(mut p) => {
                p.controls = controls;
                if let Some((_, old)) = c.proxy.made.insert(track, (key, p)) {
                    let _ = std::fs::remove_file(old.path);
                }
                c.proxy.last = 0.0;
            }
            Err(e) => self.notice = Some(format!("Couldn't render a track for a guest: {e}")),
        }
    }
}
