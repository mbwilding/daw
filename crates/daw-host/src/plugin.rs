//! A loaded plugin on the main thread, the same whatever its format.

use crate::audio::Processor;
use crate::editor::{Embed, Place, Window};
use crate::queue::{self, MainEnd};
use crate::{Driver, Format, ParamInfo, PluginInfo, Result, err, threads};
use daw_core::plugin::{Blob, Params, PluginRef, param_names};
use std::collections::HashMap;

pub struct Plugin {
    info: PluginInfo,
    window: Option<Window>,
    /// Its editor inside the app's own window, and the size it draws at in pixels.
    embed: Option<(Embed, (u32, u32))>,
    queue: Option<MainEnd>,
    parameters: Parameters,
    dirty: bool,
    driver: Box<dyn Driver>,
    opened: Option<std::time::Instant>,
    pictured: bool,
    keyed: bool,
    extra_pairs: usize,
    /// The channels it was last started for and how many its main bus took.
    channels: usize,
    width: usize,
    /// The sample rate it was last started at.
    rate: f64,
    /// It was told it's rendering offline.
    offline: bool,
    /// Alive while its processor is, which must be gone before it stops.
    running: std::sync::Weak<()>,
    /// The names it gives its notes, as it last said, and whether they changed since asked.
    note_names: Vec<daw_core::note_names::NoteName>,
    names_changed: bool,
    last_latency: Option<u32>,
    latency_changed: bool,
}

/// How long an editor gets to draw itself before its picture is taken.
pub const PICTURE_AFTER: std::time::Duration = std::time::Duration::from_millis(1500);

/// Load a plugin, ready to restore and activate. Call on the main thread.
pub fn load(info: &PluginInfo) -> Result<Plugin> {
    if crate::worker::requires_legacy_layout(info.format, &info.path) {
        return load_sandboxed(info);
    }
    load_local(info)
}

/// Only for a picture worker already launched with the required memory layout.
pub fn load_local(info: &PluginInfo) -> Result<Plugin> {
    if crate::worker::needs_bridge(info.format, &info.path) {
        return load_sandboxed(info);
    }
    threads::mark_main();
    Ok(Plugin::new(info, driver(info)?))
}

/// [`load`] in a process of its own, so a crash there leaves the rest running. A JS effect
/// can't crash, so it always runs here.
pub fn load_sandboxed(info: &PluginInfo) -> Result<Plugin> {
    if info.format == Format::Js {
        return load(info);
    }
    threads::mark_main();
    Ok(Plugin::new(info, Box::new(crate::sandbox::Remote::open(info)?)))
}

fn load_state(driver: &mut dyn Driver, info: &PluginInfo, r: &PluginRef) -> Result<()> {
    if let Some(channel) = crate::zilla::missing_ir(info.format, &info.id, r) {
        return err(crate::zilla::problem(channel));
    }
    let parts: Vec<_> = r.state.iter().filter(|(k, _)| k.as_str() != "reaper-raw")
        .map(|(k, b)| (k.clone(), b.as_bytes().to_vec())).collect();
    if !parts.is_empty() { driver.load(&parts)?; }
    Ok(())
}

/// Metadata and pre-activation edits have no thread-affine handles. Use the
/// same reconciliation logic during interactive and synchronous restores.
#[derive(Default)]
struct Parameters {
    /// Changes made before the plugin ran, for its audio half once it does.
    pending: Vec<(u32, f64)>,
    params: Vec<ParamInfo>,
    names: Vec<String>,
    /// Where each parameter is in `params`, by its id and by its name.
    by_id: HashMap<u32, usize>,
    by_name: HashMap<String, usize>,
    values: Vec<f64>,
    /// The values the project last held, to tell what someone else changed.
    known: Params,
}

impl Parameters {
    fn refresh(&mut self, driver: &mut dyn Driver) {
        self.params = driver.params();
        self.names = param_names(self.params.iter().map(|p| (p.id, p.name.as_str())));
        self.by_id = self.params.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        self.by_name = self.names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        self.values = driver.values(&self.params);
    }

    fn automate(&mut self, driver: &mut dyn Driver, queue: Option<&mut MainEnd>, index: usize, value: f64) {
        let Some(p) = self.params.get(index) else { return };
        let v = value.clamp(p.min.min(p.max), p.max.max(p.min));
        let id = p.id;
        self.values[index] = v;
        let Some(audio) = driver.set_value(id, v, queue.is_some()) else { return };
        match queue {
            Some(q) => q.send(id, audio),
            None => {
                self.pending.retain(|&(i, _)| i != id);
                self.pending.push((id, audio));
            }
        }
    }

    /// Where a parameter saved under `name` is: by its name, or for `#n`, a name the plugin
    /// doesn't use, by its id `n`, as values saved from another host by index are named.
    fn index_of(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied().or_else(|| self.by_id.get(&name.strip_prefix('#')?.parse().ok()?).copied())
    }

    fn apply(&mut self, driver: &mut dyn Driver, mut queue: Option<&mut MainEnd>, r: &PluginRef) {
        for (name, v) in &r.params.0 {
            let Some(i) = self.index_of(name) else { continue };
            let span = (self.params[i].max - self.params[i].min).abs().max(1e-9);
            if (self.values[i] - v).abs() > span * 1e-5 {
                self.automate(driver, queue.as_deref_mut(), i, *v);
            }
        }
        self.known = r.params.clone();
    }
}

fn read_note_names(driver: &mut dyn Driver) -> Vec<daw_core::note_names::NoteName> {
    let mut names = driver.note_names();
    daw_core::note_names::tidy(&mut names);
    names
}

struct RemoteReady {
    driver: crate::sandbox::Remote,
    parameters: Parameters,
    note_names: Vec<daw_core::note_names::NoteName>,
}

impl RemoteReady {
    fn open(info: &PluginInfo, r: &PluginRef) -> Result<Self> {
        let mut driver = crate::sandbox::Remote::open(info)?;
        load_state(&mut driver, info, r)?;
        let mut parameters = Parameters::default();
        parameters.refresh(&mut driver);
        let note_names = read_note_names(&mut driver);
        parameters.apply(&mut driver, None, r);
        if driver.crashed() { return err("Plugin process stopped while restoring parameters") }
        Ok(Self { driver, parameters, note_names })
    }
}

/// Interactive opens keep native calls on the UI thread. For protected
/// plugins the startup worker only moves the pipe handle and owned data.
pub struct ProjectLoad {
    info: PluginInfo,
    remote: Option<std::sync::mpsc::Receiver<Result<RemoteReady>>>,
    local: Option<Box<dyn Driver>>,
    protection: crate::protection::Startup,
}

impl ProjectLoad {
    pub fn begin(info: PluginInfo, r: &PluginRef) -> Result<Self> {
        threads::mark_main();
        let protection = crate::protection::begin(&info, r.sandboxed);
        let mut load = Self { info, remote: None, local: None, protection };
        if load.protection.isolated || crate::worker::requires_legacy_layout(load.info.format, &load.info.path) {
            let (tx, rx) = std::sync::mpsc::channel();
            let info = load.info.clone();
            let saved = r.clone();
            std::thread::Builder::new().name("plugin-start".into()).spawn(move || {
                let _ = tx.send(RemoteReady::open(&info, &saved));
            }).map_err(|e| crate::Error(e.to_string()))?;
            load.remote = Some(rx);
        } else {
            load.local = Some(driver(&load.info)?);
        }
        Ok(load)
    }

    /// Keep the startup marker alive through activation. Poll until ready,
    /// then take the plugin once.
    pub fn poll(&mut self, r: &PluginRef) -> Result<Option<Plugin>> {
        if let Some(rx) = &self.remote {
            let remote = match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => return err("Plugin startup worker disconnected"),
                Ok(result) => result?,
            };
            self.remote = None;
            let mut p = Plugin::unread(&self.info, Box::new(remote.driver));
            p.parameters = remote.parameters;
            p.names_changed = !remote.note_names.is_empty();
            p.note_names = remote.note_names;
            return Ok(Some(p));
        }
        let Some(driver) = self.local.take() else { return err("Plugin already loaded") };
        let mut p = Plugin::unread(&self.info, driver);
        p.restore(r)?;
        Ok(Some(p))
    }
}

pub(crate) fn driver(info: &PluginInfo) -> Result<Box<dyn Driver>> {
    Ok(match info.format {
        #[cfg(feature = "clap")]
        Format::Clap => Box::new(crate::clap::Driver::open(info)?),
        #[cfg(feature = "vst2")]
        Format::Vst2 => Box::new(crate::vst2::Driver::open(info)?),
        #[cfg(feature = "vst3")]
        Format::Vst3 => Box::new(crate::vst3::Driver::open(info)?),
        #[cfg(all(feature = "au", target_os = "macos"))]
        Format::Au => Box::new(crate::au::Driver::open(info)?),
        #[cfg(feature = "js")]
        Format::Js => Box::new(crate::js::Driver::open(info)?),
        f => return err(format!("{f:?} plugins can't be hosted in this build")),
    })
}

fn tidy(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

impl Plugin {
    fn new(info: &PluginInfo, driver: Box<dyn Driver>) -> Plugin {
        let mut p = Self::unread(info, driver);
        p.refresh();
        p.refresh_names();
        p
    }

    // When restoring a project, read parameter metadata only after applying
    // the saved state. Large instruments expose thousands of parameters.
    fn unread(info: &PluginInfo, driver: Box<dyn Driver>) -> Self {
        Plugin { info: info.clone(), window: None, embed: None, queue: None, parameters: Parameters::default(), dirty: false, driver, opened: None, pictured: false, keyed: false, extra_pairs: 0, channels: 2, width: 2, rate: 0.0, offline: false, running: std::sync::Weak::new(), note_names: Vec::new(), names_changed: false, last_latency: None, latency_changed: false }
    }

    /// The plugin's own process stopped, so it's passed over until loaded again.
    pub fn crashed(&self) -> bool {
        self.driver.crashed()
    }

    /// The process the plugin runs in, when it has one of its own.
    pub fn process_id(&self) -> Option<u32> {
        self.driver.process_id()
    }

    pub fn info(&self) -> &PluginInfo {
        &self.info
    }

    pub fn param_by_id(&self, id: u32) -> Option<&ParamInfo> {
        self.parameters.params.get(*self.parameters.by_id.get(&id)?)
    }

    pub fn params(&self) -> &[ParamInfo] {
        &self.parameters.params
    }

    /// Each parameter's name as the project saves it.
    pub fn names(&self) -> &[String] {
        &self.parameters.names
    }

    pub fn values(&self) -> &[f64] {
        &self.parameters.values
    }

    /// Read the parameter list and values from the plugin again.
    pub fn refresh(&mut self) {
        self.parameters.refresh(self.driver.as_mut());
    }

    /// The names the plugin gives its notes, as it last said.
    pub fn note_names(&self) -> &[daw_core::note_names::NoteName] {
        &self.note_names
    }

    /// Whether its note names changed since the last call.
    pub fn take_names_changed(&mut self) -> bool {
        std::mem::take(&mut self.names_changed)
    }

    fn refresh_names(&mut self) {
        let names = read_note_names(self.driver.as_mut());
        if names != self.note_names {
            self.note_names = names;
            self.names_changed = true;
        }
    }

    /// What the plugin shows for a parameter at `value`, when it says.
    pub fn text_at(&mut self, index: usize, value: f64) -> Option<String> {
        let id = self.parameters.params.get(index)?.id;
        self.driver.text(id, value).filter(|t| !t.trim().is_empty())
    }

    /// A parameter's value as the plugin shows it.
    pub fn text(&mut self, index: usize) -> String {
        let (Some(p), Some(&v)) = (self.parameters.params.get(index), self.parameters.values.get(index)) else { return String::new() };
        self.driver.text(p.id, v).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("{v:.2}"))
    }

    pub fn set(&mut self, index: usize, value: f64) {
        self.automate(index, value);
        self.dirty = true;
    }

    /// Wait until every change made so far will reach the next block, as an offline render
    /// needs. Live playback doesn't: a change a block late isn't heard.
    pub fn settle(&mut self) {
        self.driver.settle();
    }

    /// Set a parameter by its id as automation plays, without marking the plugin changed.
    /// Returns whether the plugin has that parameter.
    pub fn automate_id(&mut self, id: u32, value: f64) -> bool {
        let Some(&index) = self.parameters.by_id.get(&id) else { return false };
        if (self.parameters.values[index] - value).abs() > 1e-9 {
            self.automate(index, value);
        }
        true
    }

    /// Set a parameter by its place in the list to `t` of its range, from 0 to 1, as
    /// modulation moves it, without marking the plugin changed.
    pub fn modulate(&mut self, index: usize, t: f64) {
        let Some(v) = self.parameters.params.get(index).map(|p| p.denormalize(t)) else { return };
        if (self.parameters.values[index] - v).abs() > 1e-9 {
            self.automate(index, v);
        }
    }

    /// What the audio thread needs to move parameter `id` itself: its place in the list, its
    /// range and steps, and how its value becomes what the audio half takes.
    pub fn audio_target(&mut self, id: u32) -> Option<(usize, ParamInfo, crate::AudioValue)> {
        let index = *self.parameters.by_id.get(&id)?;
        let p = self.parameters.params[index].clone();
        Some((index, p, self.driver.audio_value(id)))
    }

    /// Show a value the audio thread gave parameter `id` itself, as automation and modulation
    /// move it, without passing it on or marking the plugin changed.
    pub fn show_id(&mut self, id: u32, value: f64) -> bool {
        let Some(&index) = self.parameters.by_id.get(&id) else { return false };
        let p = &self.parameters.params[index];
        let v = value.clamp(p.min.min(p.max), p.max.max(p.min));
        if (self.parameters.values[index] - v).abs() > 1e-9 {
            self.parameters.values[index] = v;
            self.driver.show_value(id, v);
        }
        true
    }

    /// [`Plugin::show_id`] by its place in the list, at `t` of its range.
    pub fn show_normalized(&mut self, index: usize, t: f64) {
        if let Some(p) = self.parameters.params.get(index) {
            let (id, v) = (p.id, p.denormalize(t));
            self.show_id(id, v);
        }
    }

    /// A parameter's value from 0 to 1 across its range, by its place in the list.
    pub fn normalized(&self, index: usize) -> Option<f64> {
        Some(self.parameters.params.get(index)?.normalize(*self.parameters.values.get(index)?))
    }

    fn automate(&mut self, index: usize, value: f64) {
        self.parameters.automate(self.driver.as_mut(), self.queue.as_mut(), index, value);
    }

    /// Bring back what the project saved: the plugin's own state first, then any parameter
    /// whose saved value differs from what that state gave, so edits to the file take effect.
    pub fn restore(&mut self, r: &PluginRef) -> Result<()> {
        load_state(self.driver.as_mut(), &self.info, r)?;
        self.refresh();
        self.refresh_names();
        self.parameters.apply(self.driver.as_mut(), self.queue.as_mut(), r);
        self.dirty = false;
        Ok(())
    }

    /// Take on the values in `r` that changed since the project last held them, as when someone
    /// else in a shared session turned them, unless this plugin has changes of its own to save.
    pub fn follow(&mut self, r: &PluginRef) {
        if self.dirty || r.params == self.parameters.known {
            return;
        }
        let old = std::mem::take(&mut self.parameters.known);
        let known: HashMap<&str, f64> = old.0.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        for (name, v) in &r.params.0 {
            if known.get(name.as_str()).is_some_and(|k| (k - v).abs() < 1e-9) {
                continue;
            }
            if let Some(i) = self.parameters.index_of(name) {
                self.automate(i, *v);
            }
        }
        self.parameters.known = r.params.clone();
    }

    /// Write the plugin's current state and parameter values into the project's reference.
    pub fn capture(&mut self, r: &mut PluginRef) -> Result<()> {
        let parts = self.driver.save()?;
        for (i, p) in self.parameters.params.iter().enumerate() {
            if let Some(v) = self.driver.value(p.id) {
                self.parameters.values[i] = v;
            }
        }
        let raw = r.state.remove("reaper-raw");
        r.state = parts.into_iter().map(|(k, b)| (k, Blob::from_bytes(&b))).collect();
        if let Some(raw) = raw { r.state.insert("reaper-raw".into(), raw); }
        r.params = Params(self.parameters.params.iter().zip(&self.parameters.names).zip(&self.parameters.values).filter(|((p, _), _)| !p.hidden).map(|((_, n), &v)| (n.clone(), tidy(v))).collect());
        self.parameters.known = r.params.clone();
        self.dirty = false;
        Ok(())
    }

    /// Start processing at a sample rate, for blocks of up to `max_frames`, with a main bus
    /// as wide as a track of `channels` where the plugin takes it, and narrower, down to
    /// stereo, where it doesn't. The channels it leaves pass through.
    /// Tell the plugin it's rendering offline rather than playing live, as REAPER does, so it
    /// waits for what it reads from disk. Takes effect when it next starts processing.
    pub fn set_offline(&mut self, on: bool) {
        if self.offline != on {
            self.offline = on;
            self.driver.set_offline(on);
        }
    }

    pub fn activate(&mut self, rate: f64, max_frames: u32, channels: usize) -> Result<Processor> {
        if self.queue.is_some() {
            return err("the plugin is already running");
        }
        let channels = channels.clamp(2, crate::MAX_WIDTH);
        let (mut main, audio) = queue::pair();
        let a = self.driver.activate(rate, max_frames.max(1), channels, audio)?;
        for (id, v) in self.parameters.pending.drain(..) {
            main.send(id, v);
        }
        self.queue = Some(main);
        let alive = std::sync::Arc::new(());
        self.running = std::sync::Arc::downgrade(&alive);
        let p = Processor::new(a, max_frames.max(1) as usize, rate, self.info.format == Format::Vst3, alive);
        self.keyed = p.keyed();
        self.extra_pairs = p.extra_pairs();
        (self.channels, self.width, self.rate) = (channels, p.width(), rate);
        Ok(p)
    }

    /// Stop processing so the plugin can start again, for a track whose channels changed.
    /// Its processor must have been dropped first.
    pub fn deactivate(&mut self) -> Result<()> {
        if self.running() {
            return err("the plugin's processor is still running");
        }
        if self.queue.take().is_some() {
            self.driver.deactivate();
        }
        Ok(())
    }

    /// Whether its processor is still alive.
    pub fn running(&self) -> bool {
        self.running.strong_count() > 0
    }

    /// The channels the plugin was last started for.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The sample rate it was last started at.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// How many of those channels its main bus took.
    pub fn width(&self) -> usize {
        self.width
    }

    /// How many stereo output pairs the running plugin has past its main one.
    pub fn extra_pairs(&self) -> usize {
        self.extra_pairs
    }

    /// Whether the running plugin has a sidechain input for a key.
    pub fn keyed(&self) -> bool {
        self.keyed
    }

    pub fn latency(&mut self) -> u32 {
        let frames = self.driver.latency();
        self.last_latency = Some(frames);
        frames
    }

    pub fn take_latency_changed(&mut self) -> bool {
        std::mem::take(&mut self.latency_changed)
    }

    /// Run the plugin's main thread work and pick up changes it made. Returns whether any
    /// parameter changed. Call often, from the main thread.
    pub fn idle(&mut self) -> bool {
        self.idle_with(|_, _| {})
    }

    /// Editor changes use plain parameter units. Host-scheduled automation
    /// and processor meter reports must not feed back into recorded lanes.
    pub fn idle_with(&mut self, mut edit: impl FnMut(u32, f64)) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        crate::editor::pump();
        crate::run_loop::run(std::time::Instant::now());
        let idle = self.driver.idle();
        if idle.latency_changed {
            let previous = self.last_latency;
            let frames = self.latency();
            self.latency_changed |= previous != Some(frames);
        }
        if idle.rescan {
            self.refresh();
        }
        if idle.names || idle.rescan {
            self.refresh_names();
        }
        let mut changed = idle.dirty || idle.rescan;
        for (id, v, audio) in idle.edits {
            if v.is_finite() && self.parameters.by_id.contains_key(&id) { edit(id, v); }
            changed |= self.note(id, v);
            if let Some(q) = self.queue.as_mut() {
                q.send(id, audio);
            }
        }
        let reported: Vec<_> = self.queue.as_mut().map(|q| q.received().collect()).unwrap_or_default();
        for (id, audio, live) in reported {
            let v = self.driver.plain(id, audio);
            if live && v.is_finite() && self.parameters.by_id.contains_key(&id) { edit(id, v); }
            changed |= self.note(id, v);
        }
        if self.window.as_ref().is_some_and(|w| w.closed()) {
            self.close_editor();
        } else if (self.window.is_some() || self.embed.is_some())
            && let Some((w, h)) = self.driver.editor().and_then(|e| e.requested_size())
        {
            if let Some(win) = &self.window {
                win.resize(w, h);
            }
            if let Some((embed, size)) = &mut self.embed {
                embed.resize(w, h);
                *size = (w, h);
            }
        }
        self.dirty |= changed;
        changed
    }

    fn note(&mut self, id: u32, v: f64) -> bool {
        match self.parameters.by_id.get(&id).copied() {
            Some(i) if self.parameters.values[i] != v => {
                self.parameters.values[i] = v;
                true
            }
            _ => false,
        }
    }

    /// Whether anything changed since the last capture.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// What it draws in the app's own window, when it draws.
    #[cfg(feature = "js")]
    pub fn gfx(&mut self) -> Option<&mut dyn crate::Gfx> {
        self.driver.gfx()
    }

    pub fn has_editor(&mut self) -> bool {
        self.driver.own_window().is_some() || self.driver.editor().is_some()
    }

    pub fn editor_open(&self) -> bool {
        self.driver.window_open().unwrap_or(self.window.is_some())
    }

    /// Whether its editor can sit in the app's own window: it draws one, in this process.
    pub fn can_embed(&mut self) -> bool {
        self.driver.editor().is_some()
    }

    /// Put its editor in the app's own window, hidden until placed, unless it shows in a window
    /// of its own. Answers the size it draws at, in pixels.
    pub fn embed_editor(&mut self) -> Result<(u32, u32)> {
        self.attach_embedded(Embed::new)
    }

    /// The caller owns the Rune host and must detach before closing it.
    #[cfg(windows)]
    pub fn embed_editor_in(&mut self, hwnd: isize) -> Result<(u32, u32)> {
        self.attach_embedded(|| Embed::in_window(hwnd))
    }

    fn attach_embedded(&mut self, create: impl FnOnce() -> Result<Embed>) -> Result<(u32, u32)> {
        if let Some((_, size)) = &self.embed {
            return Ok(*size);
        }
        if self.editor_open() {
            return err("it shows in a window of its own");
        }
        let Some(editor) = self.driver.editor() else { return err("this plugin has no window of its own") };
        let embed = create()?;
        let parent = embed.parent();
        let size = editor.attach(parent, parent.scale())?;
        embed.resize(size.0, size.1);
        self.embed = Some((embed, size));
        Ok(size)
    }

    /// The size its editor draws at in the app's window, in pixels, while it's there.
    pub fn embedded_size(&self) -> Option<(u32, u32)> {
        self.embed.as_ref().map(|(_, size)| *size)
    }

    /// Show its editor in the app's window at `at`, or hide it there.
    pub fn place_editor(&mut self, at: Option<Place>) {
        if let Some((embed, _)) = &self.embed {
            embed.place(at);
        }
    }

    /// Take its editor out of the app's window.
    pub fn unembed_editor(&mut self) {
        if let Some((embed, _)) = self.embed.take() {
            if let Some(e) = self.driver.editor() {
                e.detach();
            }
            // Only some platforms' embeds have a destructor.
            #[allow(clippy::drop_non_drop)]
            drop(embed);
        }
    }

    #[cfg(windows)]
    pub fn sync_editor_bypass(&mut self, bypass: bool) -> bool {
        if let Some(w) = self.driver.own_window() {
            return w.sync_bypass(bypass);
        }
        self.window.as_ref().is_some_and(|w| w.sync_bypass(bypass))
    }

    #[cfg(windows)]
    pub fn toggle_editor_pin(&mut self) -> Result<bool> {
        if let Some(w) = self.driver.own_window() {
            return w.toggle_pin();
        }
        let Some(window) = &self.window else { return err("editor is closed") };
        window.toggle_pin()
    }

    /// Show the plugin's own window, or bring it to the front. An editor in the app's window
    /// moves out into it.
    pub fn open_editor(&mut self, title: &str) -> Result<()> {
        self.unembed_editor();
        if let Some(w) = self.driver.own_window() {
            return w.open(title);
        }
        if let Some(w) = &self.window {
            w.focus();
            return Ok(());
        }
        let Some(editor) = self.driver.editor() else { return err("this plugin has no window of its own") };
        let window = Window::new(title)?;
        let (w, h) = editor.attach(window.parent(), window.parent().scale())?;
        #[cfg(windows)]
        window.controls();
        window.resize(w, h);
        window.show();
        self.window = Some(window);
        self.opened = Some(std::time::Instant::now());
        Ok(())
    }

    /// A picture of the plugin's window, once it has been open long enough to have drawn
    /// itself. Gives one per plugin.
    pub fn take_picture(&mut self) -> Option<crate::Picture> {
        if self.pictured || !self.opened.is_some_and(|t| t.elapsed() >= PICTURE_AFTER) {
            return None;
        }
        let picture = self.window.as_ref()?.capture()?;
        self.pictured = true;
        Some(picture)
    }

    /// Open the plugin's window where nobody sees it, let it draw for `wait`, and take its
    /// picture.
    pub fn picture_hidden(&mut self, wait: std::time::Duration) -> Result<crate::Picture> {
        #[cfg(feature = "js")]
        if let Some(g) = self.driver.gfx() {
            let (width, height) = g.size();
            let mut rgba = Vec::new();
            for _ in 0..4 {
                g.frame(width, height, &crate::GfxInput::default(), &mut rgba);
            }
            return Ok(crate::Picture { width, height, rgba });
        }
        self.unembed_editor();
        let Some(editor) = self.driver.editor() else { return err("this plugin has no window of its own") };
        let window = Window::new(&self.info.name)?;
        let (w, h) = editor.attach(window.parent(), window.parent().scale())?;
        window.resize(w, h);
        window.show_hidden();
        self.window = Some(window);
        let start = std::time::Instant::now();
        while start.elapsed() < wait {
            crate::editor::pump();
            self.idle();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let picture = self.window.as_ref().and_then(|w| w.capture());
        self.close_editor();
        picture.ok_or_else(|| crate::Error("the plugin's window stayed blank".into()))
    }

    pub fn close_editor(&mut self) {
        if self.driver.window_open() == Some(true)
            && let Some(w) = self.driver.own_window()
        {
            w.close();
        }
        if let Some(_window) = self.window.take()
            && let Some(e) = self.driver.editor()
        {
            e.detach();
        }
        self.unembed_editor();
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.close_editor();
    }
}
