//! The audio engine: a controller on the caller's thread, a real-time processor on the audio
//! thread, and an analyzer thread for the master bus.

#[cfg(all(test, debug_assertions))]
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod analyzer;
mod waveform;
mod tuner;
mod driver;
pub mod finish;
pub mod capture;
mod flow;
mod graph;
mod instrument;
mod midi_out;
mod over;
pub mod models;
mod perf;
mod plugin_auto;
mod pool;
mod processor;
mod reamp;
mod record;
mod render;
mod stream;
pub mod stretch;
mod windowed;
#[cfg(test)]
mod click_tests;
#[cfg(test)]
mod strip_tests;

pub use analyzer::{AnalyzerSettings, Analysis, BANDS, average_spectrum, collisions, FLOOR_DB as SPECTRUM_FLOOR_DB, WATCH_BANDS, WATCH_HIGH, WATCH_LOW};
pub use driver::{DeviceInfo, HostDevices, InputInfo, OutputDevice, devices, imported_devices};
pub use graph::{MAX_BLOCK, OUT_PAIRS};
pub use processor::{FLOW_SLOTS, MASTER_CHANNELS, MAX_RATE, MIN_RATE};
pub use instrument::source_audio;
pub use perf::{FxCost, Performance, TrackCost};
pub use processor::{Captured, Feed, Lead, LiveMidi, Processor, SCRUB_SEGMENT, ScrubMode};
pub use record::{LIVE_FRAMES, Live, LiveTake, MAX_INPUTS, RecordPlan, RecordTarget, Recording, Speed};
pub use render::{Chunk, Keep, TAIL_SECS, clips, interleaved_clip, needs_render, render, render_interruptible, render_master, render_range, render_stems, subproject};
pub use daw_host;

use daw_core::{Project, TrackId};
use daw_media::Clip;
use processor::{Command, Garbage, Shared};
use std::path::Path;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

const FALLBACK_RATE: u32 = 48_000;

pub struct Engine {
    metronome: daw_core::settings::Metronome,
    /// Seeks sent, for [`Engine::seeking`].
    seeks: u64,
    commands: rtrb::Producer<Command>,
    queued: VecDeque<Command>,
    garbage: rtrb::Consumer<Garbage>,
    feed: triple_buffer::Output<Feed>,
    analysis: triple_buffer::Output<Analysis>,
    waveform: Option<Arc<Mutex<waveform::History>>>,
    shared: Arc<Shared>,
    info: DeviceInfo,
    generation: u64,
    driver: Option<driver::Driver>,
    streamer: Option<stream::Streamer>,
    threads: Vec<std::thread::JoinHandle<()>>,
    input: Option<cpal::Stream>,
    capture: Option<record::Capture>,
    reamp: reamp::Rings,
    tap: record::Tap,
    wet: record::WetTap,
    session: Option<record::Session>,
    live: record::Live,
    midi_in: Arc<Mutex<rtrb::Producer<LiveMidi>>>,
    /// Presses of MIDI notes and controllers, for actions bound to them.
    controls: Arc<Mutex<Vec<[u8; 3]>>>,
    /// Every controller, pitch bend and channel pressure message, for parameters mapped to them.
    controllers: Arc<Mutex<rtrb::Producer<[u8; 3]>>>,
    controllers_out: rtrb::Consumer<[u8; 3]>,
    midi_rec: rtrb::Consumer<(i64, u32, [u8; 3])>,
    live_rec: rtrb::Consumer<processor::Captured>,
    midi_taken: Vec<(i64, u32, [u8; 3])>,
    midi_ports: Vec<midir::MidiInputConnection<()>>,
    midi_names: Vec<String>,
    mpe: daw_core::settings::MpePorts,
    input_ranges: Vec<Arc<std::sync::atomic::AtomicU8>>,
    /// Inputs control surfaces hold, which tracks don't hear.
    midi_skip: Vec<String>,
    midi_out: Option<midi_out::Sender>,
    midi_out_ring: Option<rtrb::Consumer<midi_out::OutMidi>>,
    catalog: daw_host::Catalog,
    /// Hosted plugins by their slot's instance key, each running in the graph.
    plugins: HashMap<u64, daw_host::Plugin>,
    opening: Option<Opening>,
    /// Why a plugin slot couldn't start, by instance key, until the catalog changes.
    failed: HashMap<u64, String>,
    stopped_plugins: Vec<u64>,
    latency: usize,
    /// Frames of plugin latency from each track's sources to its output.
    track_latency: HashMap<TrackId, usize>,
    costs: perf::Costs,
    /// Latencies with a primed dry path in the last live graph.
    live_delays: std::collections::HashMap<u64, usize>,
    /// What the running graph was built from, so a change to the mix alone can skip building
    /// it again: the project, the clips it found and the metronome.
    built: Option<Built>,
    clip_ids: Vec<usize>,
    builds: u64,
    /// Where the graph last sent put each track and plugin.
    places: graph::Places,
    /// Plugins changed since their settings were last written to the project.
    stale: HashSet<u64>,
    /// Plugins whose track's channels or oversampling changed, by the channels and the
    /// multiple of the rate to start them again at once their old processor has been dropped.
    renegotiate: HashMap<u64, (usize, usize)>,
    plugins_changed: bool,
    monitor_changed: bool,
    monitor_plugins: HashSet<u64>,
    latency_changed: bool,
    editor_moves: Vec<(u64, u32, f64)>,
    /// Some plugin's note names changed since the last look.
    names_changed: bool,
    /// Each modulated plugin parameter's audio follower, by instance and parameter: its value
    /// and when it was last moved.
    followers: HashMap<(u64, u32), (f64, f64)>,
    /// The linked parameters the audio thread's modulators read, kept up from here.
    links: Vec<plugin_auto::Link>,
    /// Stretchers back from retired graphs, for the next graph's stretched items.
    spares: stretch::Spares,
    /// Stretchers each track of the running graph lacks for a play rate keeping the pitch.
    short: Vec<usize>,
    /// The running graph has a play rate lane.
    lane: bool,
    /// How many tracks' levels the feed has room for, once the graphs sent so far are in.
    room: usize,
}

struct Built {
    project: Project,
    staged: graph::Staged,
    found: Vec<usize>,
    metronome: daw_core::settings::Metronome,
}

impl Built {
    /// Try one scalar change. Verify the entire candidate before keeping it, so combined
    /// edits, changed routing and future fields always take the normal sync path.
    fn scalar(&mut self, next: &Project, places: &graph::Places, generation: u64) -> Option<Command> {
        let before = &mut self.project;
        let k = before.tracks.iter().zip(&next.tracks).position(|(x, y)| x != y)?;
        let t = &next.tracks[k];
        let node = places.node(t.id)?;
        if next.tracks.iter().filter(|x| x.id == t.id).nth(1).is_some() {
            return None;
        }
        let old = &mut before.tracks[k];
        if (old.volume_db, old.pan) != (t.volume_db, t.pan) {
            if daw_core::group::any_vca(&next.tracks, &next.groups) {
                return None;
            }
            let previous = (old.volume_db, old.pan);
            (old.volume_db, old.pan) = (t.volume_db, t.pan);
            if before == next {
                let stage = t.stage(next.pan_law);
                return Some(Command::Strip { generation, node, stage, gain: stage.gains() });
            }
            (before.tracks[k].volume_db, before.tracks[k].pan) = previous;
        } else if t.fixed_lanes.is_none() {
            let j = old.items.iter().zip(&t.items).position(|(a, b)| a.gain_db != b.gain_db)?;
            let item = &t.items[j];
            item.audio_path()?;
            // Unnumbered items are only unambiguous on a single-item track. Skip
            // unavailable clips and comp lanes, which can split one item into regions.
            if t.items.iter().filter(|i| i.id == item.id).nth(1).is_some() {
                return None;
            }
            let region = self.staged.region(k, item.id)?;
            let previous = std::mem::replace(&mut old.items[j].gain_db, item.gain_db);
            if before == next {
                return Some(Command::ItemGain { generation, node, region, gain: item.play_gain() });
            }
            before.tracks[k].items[j].gain_db = previous;
        }
        None
    }
}

/// Which clip each item, impulse, sampler zone, click source sound and metronome sound found, by
/// address, to tell when one arrives or changes.
fn found(project: &Project, metronome: &daw_core::settings::Metronome, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>, ids: &mut Vec<usize>) {
    let at = |p: &Path| clips(p).map_or(0, |c| Arc::as_ptr(&c) as usize);
    let items = project.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.source_key()).map(|k| at(&k));
    let chains = std::iter::once(project.master.fx.as_slice()).chain(project.tracks.iter().flat_map(|t| {
        [t.fx.as_slice(), t.input_fx.as_slice()].into_iter().chain(t.items.iter().flat_map(|i| &i.takes).map(|take| take.fx.as_slice()))
    }));
    let clicks = project.tracks.iter().flat_map(|t| &t.items).filter_map(daw_core::Item::click_source).flat_map(daw_core::click::ClickSource::samples).map(at);
    ids.clear();
    ids.extend(items);
    for slot in chains.chain(project.monitor_fx.iter().map(|m| m.fx.as_slice())).flat_map(daw_core::container::walk) {
        if let Some(ir) = &slot.impulse {
            ids.push(at(ir));
        }
        if let Some(inst) = &slot.instrument {
            ids.extend(inst.files().map(at));
        }
    }
    ids.extend(clicks.chain(metronome.samples().map(at)));
}

/// Call `f` on every effect chain of the project: each track's, its input effects' and its
/// takes', then the master and monitor chains.
fn each_chain(project: &mut Project, f: &mut dyn FnMut(&mut [daw_core::FxSlot])) {
    for t in &mut project.tracks {
        let daw_core::Track { fx, input_fx, items, .. } = t;
        f(fx);
        f(input_fx);
        for k in items.iter_mut().flat_map(|i| i.takes.iter_mut()) {
            f(&mut k.fx);
        }
    }
    f(&mut project.master.fx);
    for m in &mut project.monitor_fx { f(&mut m.fx); }
}

/// A monitor pair's analyzer slot, outside the track and master slots.
pub fn monitor_slot(pair: usize) -> usize {
    (1 << 30) + pair
}

const CRASHED: &str = "It stopped in its own process; its sound is passed by until it starts again.";

/// Load a slot's plugin, bring back its saved settings and start it for a track of `channels`,
/// at `factor` times `rate`, as the slot and its chain oversample.
// Host lifecycle calls stay on the owning thread. Collect exact channel/rate requirements
// from compilation, then prepare instances between frames without rebuilding per instance.
#[derive(Default)]
struct Opening {
    queue: VecDeque<Startup>,
    pending: Option<Preparing>,
    ready: HashMap<u64, (Startup, daw_host::Plugin, daw_host::Processor)>,
}

struct Preparing {
    spec: Startup,
    loading: daw_host::ProjectLoad,
    restored: Option<daw_host::Plugin>,
}

#[derive(PartialEq)]
struct Startup {
    slot: daw_core::FxSlot,
    channels: usize,
    factor: usize,
}

fn profile_startup(spec: &Startup, stage: &str, start: std::time::Instant) {
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_millis(8) {
        log::debug!("{stage} {} took {elapsed:?}", spec.slot.name);
        if (cfg!(test) || cfg!(debug_assertions)) && std::env::var_os("DAW_QA_LOAD_PROFILE").is_some() {
            eprintln!("{stage} {}: {elapsed:?}", spec.slot.name);
        }
    }
}

fn start_plugin(catalog: &daw_host::Catalog, slot: &daw_core::FxSlot, (rate, channels, factor): (f64, usize, usize), offline: bool) -> Result<(daw_host::Plugin, daw_host::Processor), String> {
    let r = slot.plugin.as_ref().ok_or("not a plugin")?;
    if !daw_host::supports(slot.format) {
        return Err(format!("{} plugins can't be hosted here", slot.format.label()));
    }
    let info = catalog.resolve(slot.format, r).ok_or_else(|| format!("{} isn't installed", slot.name))?;
    let startup = daw_host::protection::begin(&info, r.sandboxed);
    let mut p = if startup.isolated { daw_host::load_sandboxed(&info) } else { daw_host::load(&info) }.map_err(|e| e.0)?;
    p.restore(r).map_err(|e| e.0)?;
    let run = restart(&mut p, (rate, channels, factor), offline)?;
    Ok((p, run))
}

/// Start a loaded plugin for a track of `channels`, at `factor` times `rate` with blocks as
/// many times longer.
fn restart(p: &mut daw_host::Plugin, (rate, channels, factor): (f64, usize, usize), offline: bool) -> Result<daw_host::Processor, String> {
    p.set_offline(offline);
    let mut run = p.activate(rate * factor as f64, (graph::MAX_BLOCK * factor) as u32, channels).map_err(|e| e.0)?;
    if offline {
        run.set_patience(std::time::Duration::from_secs(30));
    }
    Ok(run)
}

struct Parts {
    engine: Engine,
    processor: Processor,
    taps: rtrb::Consumer<f32>,
    watch_taps: rtrb::Consumer<f32>,
    other_taps: rtrb::Consumer<f32>,
    analysis_in: triple_buffer::Input<Analysis>,
}

fn parts(project: &Project, info: DeviceInfo) -> Parts {
    let shared = Shared::new();
    let (commands, rx) = rtrb::RingBuffer::new(256);
    let (gc_tx, garbage) = rtrb::RingBuffer::new(64);
    let graph = Box::new(graph::compile(project, info.sample_rate as f64, 1, &|_| None, &mut |_, _, _| None));
    let room = graph.meters.len();
    let (feed_in, feed) = triple_buffer::triple_buffer(&Feed::with_room(room));
    let (taps_tx, taps) = rtrb::RingBuffer::new(info.sample_rate as usize);
    let (watch_tx, watch_taps) = rtrb::RingBuffer::new(info.sample_rate as usize);
    let (other_tx, other_taps) = rtrb::RingBuffer::new(info.sample_rate as usize);
    let (analysis_in, analysis) = triple_buffer::triple_buffer(&Analysis::default());
    // The output starts before input discovery. Size for typical duplex ports,
    // with room for large asymmetric devices without reserving 128 channels for every engine.
    let ring = info.sample_rate as usize * (info.channels as usize).clamp(8, MAX_INPUTS);
    let block = if info.host == "Offline" { 0 } else { 8192 * MAX_INPUTS };
    let (disk_tx, disk_rx) = rtrb::RingBuffer::new(2 * ring.max(block));
    let (mix_tx, mix_rx) = rtrb::RingBuffer::new((ring / 4).max(block));
    let places = graph::Places::of(&graph);
    let (midi_tx, midi_in) = rtrb::RingBuffer::new(1024);
    let (rec_tx, midi_rec) = rtrb::RingBuffer::new(8192);
    let (live_tx, live_rec) = rtrb::RingBuffer::new(2048);
    let (out_tx, out_rx) = rtrb::RingBuffer::new(16384);
    let (cc_tx, cc_rx) = rtrb::RingBuffer::new(1024);
    let (wet_tx, wet_rx) = rtrb::RingBuffer::new(info.sample_rate as usize * 4 / record::WET_FRAMES);
    let ports = processor::Ports { commands: rx, garbage: gc_tx, feed: feed_in, taps: taps_tx, watch_taps: watch_tx, other_taps: other_tx, input: mix_rx, midi_in, midi_rec: rec_tx, live_rec: live_tx, midi_out: out_tx, printed: wet_tx };
    let processor = Processor::new(graph, ports, shared.clone(), info.sample_rate as f32, if info.host == "Offline" { 0 } else { info.channels as usize });
    let (reamp, ends) = reamp::rings();
    let capture = Some(record::Capture::new(shared.clone(), disk_tx, mix_tx, ends));
    let engine = Engine {
        metronome: Default::default(),
        commands,
        queued: VecDeque::new(),
        garbage,
        feed,
        analysis,
        waveform: None,
        shared,
        info,
        generation: 1,
        driver: None,
        streamer: None,
        seeks: 0,
        threads: Vec::new(),
        input: None,
        capture,
        reamp,
        tap: Arc::new(Mutex::new(disk_rx)),
        wet: Arc::new(Mutex::new(wet_rx)),
        session: None,
        live: Default::default(),
        midi_in: Arc::new(Mutex::new(midi_tx)),
        controls: Arc::new(Mutex::new(Vec::new())),
        controllers: Arc::new(Mutex::new(cc_tx)),
        controllers_out: cc_rx,
        midi_rec,
        live_rec,
        midi_taken: Vec::new(),
        midi_ports: Vec::new(),
        midi_names: Vec::new(),
        mpe: Default::default(),
        input_ranges: Vec::new(),
        midi_skip: Vec::new(),
        midi_out: None,
        midi_out_ring: Some(out_rx),
        catalog: daw_host::Catalog::default(),
        plugins: HashMap::new(),
        opening: None,
        failed: HashMap::new(),
        stopped_plugins: Vec::new(),
        latency: 0,
        track_latency: HashMap::new(),
        costs: perf::Costs::default(),
        live_delays: Default::default(),
        built: None,
        clip_ids: Vec::new(),
        builds: 0,
        places,
        stale: HashSet::new(),
        renegotiate: HashMap::new(),
        plugins_changed: false,
        monitor_changed: false,
        monitor_plugins: HashSet::new(),
        latency_changed: false,
        editor_moves: Vec::new(),
        names_changed: false,
        followers: HashMap::new(),
        links: Vec::new(),
        spares: stretch::Spares::default(),
        short: Vec::new(),
        lane: false,
        room,
    };
    Parts { engine, processor, taps, watch_taps, other_taps, analysis_in }
}

impl Engine {
    /// Open the output device `audio` names, falling back to the default, or run on a timer
    /// if there is none. `wake` is called from a background thread whenever new meters or
    /// analysis are ready.
    pub fn start(project: &Project, audio: &daw_core::AudioSettings, wake: Wake) -> Engine {
        Self::start_configured(project, audio, None, wake)
    }

    pub fn start_with_settings(project: &Project, settings: &daw_core::Settings, wake: Wake) -> Engine {
        Self::start_configured(project, &settings.audio, Some(settings), wake)
    }

    fn start_configured(project: &Project, audio: &daw_core::AudioSettings, settings: Option<&daw_core::Settings>, wake: Wake) -> Engine {
        let (mut probe, error) = match driver::probe(audio) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e)),
        };
        if let (Some(p), Some(s)) = (&mut probe, settings)
            && let Some(ports) = s.output_ports.get(&format!("{}/{}", p.info.host, p.info.name))
        {
            p.outputs = ports.range(p.info.channels as usize);
        }
        let fallback = probe.as_ref().and_then(|p| p.fallback.clone());
        let info = probe.as_ref().map(|p| p.info.clone()).unwrap_or(DeviceInfo {
            host: "None".into(),
            name: "No audio device".into(),
            sample_rate: FALLBACK_RATE,
            channels: 2,
            error,
            note: None,
            input: None,
            input_error: None,
        });
        let Parts { mut engine, processor, taps, watch_taps, other_taps, analysis_in } = parts(project, info);
        let slot = driver::processor_slot(processor);
        let opened = probe.as_ref().map(|p| driver::open(p, &slot, engine.shared.clone(), audio.ahead_ms));
        engine.driver = match opened {
            Some(Ok(d)) => Some(d),
            other => {
                if let Some(Err(e)) = other {
                    engine.info.error = Some(e);
                    engine.info.name = "No audio device".into();
                }
                slot.take().map(|p| driver::null(*p, engine.info.sample_rate, engine.shared.clone()))
            }
        };
        engine.info.note = fallback;
        if let (Some(p), Some(driver::Driver::Device(..))) = (probe.as_ref(), engine.driver.as_ref()) {
            let capture = engine.capture.take().expect("capture is unused before the input opens");
            match driver::open_input(p, audio, settings, capture, engine.shared.clone()) {
                Ok((stream, info)) => {
                    engine.input = Some(stream);
                    engine.info.input = Some(info);
                }
                Err(e) => engine.info.input_error = Some(e),
            }
        }
        engine.open_midi();
        let rate = engine.info.sample_rate as f64;
        if let Some(ring) = engine.midi_out_ring.take() {
            let (sender, handle) = midi_out::Sender::spawn(engine.shared.clone(), rate, ring);
            engine.midi_out = Some(sender);
            engine.threads.push(handle);
        }
        engine.streamer = Some(stream::Streamer::spawn(engine.shared.clone(), rate));
        let wave = Arc::new(Mutex::new(waveform::History::new(engine.info.sample_rate)));
        engine.waveform = Some(wave.clone());
        engine.threads.push(analyzer::spawn(rate, taps, (watch_taps, other_taps), analysis_in, engine.shared.clone(), wave));
        let shared = engine.shared.clone();
        engine.threads.push(
            std::thread::Builder::new()
                .name("engine-notify".into())
                .spawn(move || {
                    while !shared.stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(8));
                        if shared.fresh.swap(false, Ordering::Acquire) || shared.awake.load(Ordering::Relaxed) {
                            wake();
                        }
                    }
                })
                .expect("spawn notifier thread"),
        );
        engine
    }

    /// An engine with no driver: the caller runs the processor, as tests and offline renders do.
    pub fn offline(project: &Project, sample_rate: u32) -> (Engine, Processor) {
        let info = DeviceInfo { host: "Offline".into(), name: "Offline".into(), sample_rate, channels: 2, error: None, note: None, input: None, input_error: None };
        let Parts { engine, processor, .. } = parts(project, info);
        (engine, processor)
    }

    /// As [`Engine::offline`] for a render, which syncs its project straight after: building
    /// its effects for a first graph too would be thrown away.
    pub(crate) fn offline_to_sync(sample_rate: u32) -> (Engine, Processor) {
        Engine::offline(&Project::default(), sample_rate)
    }

    /// As [`Engine::offline`], keeping what the compared sound is tapped into.
    #[cfg(test)]
    fn offline_compared(project: &Project, sample_rate: u32) -> (Engine, Processor, rtrb::Consumer<f32>) {
        let info = DeviceInfo { host: "Offline".into(), name: "Offline".into(), sample_rate, channels: 2, error: None, note: None, input: None, input_error: None };
        let Parts { engine, processor, other_taps, .. } = parts(project, info);
        (engine, processor, other_taps)
    }

    /// Start the disk thread for an offline engine, so streamed clips load as the caller's
    /// processor plays them, as a live engine's would.
    pub fn stream_from_disk(&mut self) {
        if self.streamer.is_none() {
            self.streamer = Some(stream::Streamer::spawn(self.shared.clone(), self.sample_rate()));
        }
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    pub fn sample_rate(&self) -> f64 {
        self.info.sample_rate as f64
    }

    /// Frames per callback as the device actually delivers them, once audio has started.
    pub fn buffer_frames(&self) -> Option<u32> {
        Some(self.shared.frames.load(Ordering::Relaxed)).filter(|&f| f > 0)
    }

    /// Keep waking the UI even with nothing new, while it still has meters falling.
    pub fn keep_awake(&self, on: bool) {
        self.shared.awake.store(on, Ordering::Relaxed);
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How many times a sync has built the graph, rather than only changing its mix.
    pub fn builds(&self) -> u64 {
        self.builds
    }

    /// Frames of plugin latency on the longest path to the output, as of the last sync.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Frames of plugin latency from a track's sources to its output, as of the last sync.
    pub fn track_latency(&self, id: TrackId) -> usize {
        self.track_latency.get(&id).copied().unwrap_or(0)
    }

    /// Recompile the render graph from the project and hand it to the audio thread. `clips`
    /// gives the decoded audio for a path; items whose audio isn't ready stay silent.
    pub fn sync(&mut self, project: &Project, clips: impl Fn(&Path) -> Option<Arc<Clip>>) {
        self.sync_until(project, clips, &|| false);
    }

    // A canceled offline engine is discarded. Never abort a live graph replacement.
    fn sync_until(&mut self, project: &Project, clips: impl Fn(&Path) -> Option<Arc<Clip>>, stopped: &dyn Fn() -> bool) {
        let offline = self.info.host == "Offline";
        let mut playable = daw_core::play::playable(project);
        if offline && !playable.monitor_fx.is_empty() {
            playable.to_mut().monitor_fx.clear();
        }
        let project: &Project = &playable;
        self.generation += 1;
        found(project, &self.metronome, &clips, &mut self.clip_ids);
        let rate = self.sample_rate();
        let mut smooth = false;
        if let Some(b) = &mut self.built {
            let same_monitors = b.project.monitor_fx == project.monitor_fx &&
                b.project.monitor_fx.iter().zip(&project.monitor_fx).all(|(a, b)| {
                    let instance = |s: &daw_core::FxSlot| s.plugin.as_ref().map(|p| p.instance);
                    daw_core::container::walk(&a.fx).map(instance).eq(daw_core::container::walk(&b.fx).map(instance))
                });
            let same_media = b.found == self.clip_ids && b.metronome == self.metronome;
            if same_media {
                if same_monitors && let Some(command) = b.scalar(project, &self.places, self.generation) {
                    self.send(command);
                    return;
                }
                if graph::mix_only(&b.project, project) {
                    let m = graph::Mix::new(project, &b.project, self.generation, rate as f32, &b.staged);
                    graph::copy_mix(&mut b.project, project);
                    self.send(Command::Mix(Box::new(m)));
                    return;
                }
            }
            if self.info.host != "Offline" {
                let changed = |a: &[daw_core::FxSlot], b: &[daw_core::FxSlot]| {
                    let identity = |s: &daw_core::FxSlot| (s.id, s.bypass, s.plugin.as_ref().map(|p| p.instance));
                    daw_core::container::walk(a).map(identity).ne(daw_core::container::walk(b).map(identity))
                };
                let old = &b.project;
                smooth = old.master.fx_bypass != project.master.fx_bypass || changed(&old.master.fx, &project.master.fx)
                    || old.tracks.iter().zip(&project.tracks).any(|(x, y)| x.id == y.id && (x.fx_bypass != y.fx_bypass || changed(&x.fx, &y.fx)));
            }
            if same_media && same_monitors && let Some(patch) = graph::ChainPatch::prepare(&mut b.project, project, &mut self.places, &mut b.staged, &mut self.costs, self.generation, rate) {
                self.send(Command::Chain(patch, smooth));
                return;
            }
        }
        self.builds += 1;
        let (hosted, failed, catalog, stale, renegotiate) = (&mut self.plugins, &mut self.failed, &self.catalog, &self.stale, &mut self.renegotiate);
        let mut seen = HashSet::new();
        let opening = &mut self.opening;
        if let Some(o) = opening { o.queue.clear(); }
        let mut prepare = |slot: &daw_core::FxSlot, channels: usize, factor: usize| {
            let key = slot.plugin.as_ref()?.instance;
            if !seen.insert(key) || failed.contains_key(&key) {
                return None;
            }
            if let Some(p) = hosted.get_mut(&key) {
                if !stale.contains(&key)
                    && let Some(r) = &slot.plugin
                {
                    p.follow(r);
                }
                let want = (channels, factor);
                let running = (p.channels(), (p.rate() / rate).round() as usize);
                if renegotiate.get(&key).copied().unwrap_or(running) != want {
                    renegotiate.insert(key, want);
                }
                return Some(None);
            }
            if let Some(o) = opening {
                if let Some((spec, plugin, run)) = o.ready.remove(&key)
                    && spec.channels == channels && spec.factor == factor && &spec.slot == slot
                {
                    hosted.insert(key, plugin);
                    return Some(Some(run));
                }
                o.queue.push_back(Startup { slot: slot.clone(), channels, factor });
                return None;
            }
            if offline && stopped() { return None }
            match start_plugin(catalog, slot, (rate, channels, factor), offline) {
                Ok((plugin, run)) => {
                    hosted.insert(key, plugin);
                    Some(Some(run))
                }
                Err(e) => {
                    failed.insert(key, e);
                    None
                }
            }
        };
        let mut g = graph::compile(project, rate, self.generation, &clips, &mut prepare);
        if !offline {
            g.build_monitors(project, (self.info.channels as usize / 2).max(1), &clips, &mut prepare);
        }
        self.monitor_plugins.clear();
        self.monitor_plugins.extend(project.monitor_fx.iter().flat_map(|m| daw_core::container::walk(&m.fx))
            .filter_map(|s| s.plugin.as_ref().map(|p| p.instance)));
        if let Some(o) = opening {
            if let Some(p) = &o.pending {
                // Project equality ignores runtime instance IDs. The same preset can
                // occupy the same slot number on several independent tracks.
                let instance = p.spec.slot.plugin.as_ref().unwrap().instance;
                if let Some(i) = o.queue.iter().position(|spec| {
                    spec.slot.plugin.as_ref().is_some_and(|r| r.instance == instance) && spec == &p.spec
                }) {
                    o.queue.remove(i);
                } else {
                    o.pending = None;
                }
            }
            o.ready.clear();
            if o.queue.is_empty() && o.pending.is_none() { *opening = None; }
        }
        if offline && stopped() { return }
        g.click = graph::ClickSpec::new(&self.metronome, rate, &clips);
        graph::extra_outs(&mut g, &|key| hosted.get(&key).map_or(0, |p| p.extra_pairs()));
        // A live bypass must not resize the delay lines on parallel tracks. Keep the
        // previous latency only for a running, previously primed native-rate insert.
        let rolling = !offline && self.feed.read().playing;
        let mut delays = std::collections::HashMap::new();
        let mut plugin_latency = std::collections::HashMap::new();
        let chains = g.nodes.iter_mut().map(|n| (&n.fx, &mut n.over, 1 + g.extra[n.slot].len()))
            .chain(std::iter::once((&g.master_fx, &mut g.master_over, g.master_sum.len())))
            .chain(g.monitors.iter_mut().map(|m| (&m.fx, &mut m.over, 1)));
        for (fx, over, pairs) in chains {
            for (i, (_, stage)) in fx.iter().enumerate() {
                let graph::Stage::Plugin { key, bypass, run, .. } = stage else { continue };
                let Some(plugin) = hosted.get_mut(key) else { continue };
                let frames = if !bypass {
                    plugin.latency() as usize
                } else if rolling && run.is_none() {
                    self.live_delays.get(key).copied().unwrap_or(0)
                } else { 0 };
                plugin_latency.insert(*key, frames);
                if !offline && frames > 0 && plugin.rate() == rate && over.each[i].is_none()
                    && !over.spans.iter().any(|span| (span.first..=span.last).contains(&i))
                {
                    delays.insert(*key, frames);
                    over.prepare_bypass(i, pairs, *bypass);
                }
            }
        }
        self.live_delays = delays;
        let mut latency = |stage: &graph::Stage| match stage {
            graph::Stage::Builtin(fx) => fx.latency(),
            graph::Stage::Plugin { key, .. } => plugin_latency.get(key).copied().unwrap_or(0),
            graph::Stage::Instrument(v) => v.latency(),
        };
        graph::compensate(&mut g, &mut latency);
        self.costs = perf::Costs::of(&g, &mut latency);
        self.links = plugin_auto::fill(&mut g, project, rate, hosted);
        smooth |= !offline && self.latency != g.latency;
        self.latency = g.latency;
        self.track_latency = g.nodes.iter().map(|n| (n.track, n.latency)).collect();
        hosted.retain(|k, _| seen.contains(k));
        failed.retain(|k, _| seen.contains(k));
        self.stale.retain(|k| seen.contains(k));
        self.renegotiate.retain(|k, _| seen.contains(k));
        if let Some(sender) = self.midi_out.as_mut() {
            for node in &mut g.nodes {
                node.out = project.tracks.get(node.slot).and_then(|t| t.midi_out.as_ref()).and_then(|o| Some((sender.port(&o.port)?, o.channel)));
                if node.out.is_some() && node.fx.iter().any(|(_, s)| matches!(s, graph::Stage::Plugin { .. })) {
                    node.sent = Vec::with_capacity(graph::EVENTS);
                    node.sent_sysex = Vec::with_capacity(daw_host::SYSEX);
                }
            }
        }
        self.shared.monitoring.store(g.monitoring, Ordering::Relaxed);
        self.shared.metering.store(g.armed, Ordering::Relaxed);
        if let Some(s) = &self.streamer {
            s.graph(&g);
        }
        self.places.link(&mut g);
        self.lane = g.rate.is_some();
        self.short = self.spares.fill(&mut g, self.every_item_stretches());
        g.leave_behind(|key| self.renegotiate.contains_key(&key));
        self.places = graph::Places::of(&g);
        if g.meters.len() > self.room {
            self.room = g.meters.len();
            g.room = (0..3).map(|_| processor::Levels::new(self.room)).collect();
        }
        let staged = graph::Staged::of(&g, playable.tracks.len());
        let spare = self.built.take().map(|b| b.found).unwrap_or_default();
        let found = std::mem::replace(&mut self.clip_ids, spare);
        self.built = Some(Built { project: playable.into_owned(), staged, found, metronome: self.metronome.clone() });
        self.send(Command::Graph(Box::new(g), smooth));
    }

    /// Only interactive project opens opt in. Normal edits and offline renders remain synchronous.
    pub fn stage_project_plugins(&mut self, enabled: bool) {
        self.opening = enabled.then(Opening::default);
        self.built = None;
    }

    pub fn plugins_left(&self) -> usize {
        self.opening.as_ref().map_or(0, |o| o.queue.len() + usize::from(o.pending.is_some()))
    }

    /// Return true when the caller should publish the prepared processors with a fresh sync.
    pub fn prepare_project_plugins(&mut self) -> bool {
        let rate = self.sample_rate();
        let Some(o) = self.opening.as_mut() else { return false };
        let offline = self.info.host == "Offline";
        let start = std::time::Instant::now();
        // Yield between opening, restoring and activating. In-process vendor
        // calls cannot safely be preempted or moved away from their UI thread.
        while start.elapsed() < Duration::from_millis(2) {
            if o.pending.is_none() {
                let Some(spec) = o.queue.pop_front() else { break };
                let r = spec.slot.plugin.as_ref().unwrap();
                if !daw_host::supports(spec.slot.format) {
                    self.failed.insert(r.instance, format!("{} plugins can't be hosted here", spec.slot.format.label()));
                    continue;
                }
                let info = self.catalog.resolve(spec.slot.format, r);
                let Some(info) = info else {
                    self.failed.insert(r.instance, format!("{} isn't installed", spec.slot.name));
                    continue;
                };
                let step = std::time::Instant::now();
                let loading = daw_host::ProjectLoad::begin(info, r);
                profile_startup(&spec, "Open", step);
                match loading {
                    Ok(loading) => o.pending = Some(Preparing { spec, loading, restored: None }),
                    Err(error) => { self.failed.insert(r.instance, error.0); }
                }
                continue;
            }
            let pending = o.pending.as_mut().unwrap();
            let spec = &pending.spec;
            let r = spec.slot.plugin.as_ref().unwrap();
            let key = r.instance;
            let step = std::time::Instant::now();
            if let Some(mut plugin) = pending.restored.take() {
                let run = restart(&mut plugin, (rate, spec.channels, spec.factor), offline);
                profile_startup(spec, "Activate", step);
                let spec = o.pending.take().unwrap().spec;
                match run {
                    Ok(run) => { o.ready.insert(key, (spec, plugin, run)); }
                    Err(e) => { self.failed.insert(key, e); }
                }
            } else {
                let result = pending.loading.poll(r);
                profile_startup(spec, "Restore", step);
                match result {
                    Ok(None) => return false,
                    Ok(Some(p)) => pending.restored = Some(p),
                    Err(error) => {
                        self.failed.insert(key, error.0);
                        o.pending = None;
                    }
                }
            }
        }
        if o.pending.is_some() || !o.queue.is_empty() { return false; }
        self.built = None;
        true
    }

    /// How the metronome sounds from the next `sync` on.
    pub fn set_metronome(&mut self, m: &daw_core::settings::Metronome) {
        self.metronome = m.clone();
    }

    /// Audition a clip straight to the output, past the master fader, or stop with `None`.
    pub fn preview(&mut self, clip: Option<Arc<Clip>>) {
        if let Some(s) = &self.streamer {
            s.preview(clip.clone());
        }
        self.send(Command::Preview(clip));
    }

    pub fn play(&mut self) {
        self.send(Command::Play(Lead::default()));
    }

    /// Play after a pre-roll, a count-in or both. Stopping comes back to where it starts.
    pub fn play_lead(&mut self, lead: Lead) {
        self.send(Command::Play(lead));
    }

    pub fn pause(&mut self) {
        self.send(Command::Pause);
    }

    pub fn stop(&mut self) {
        self.send(Command::Stop);
    }

    pub fn seek(&mut self, secs: f64) {
        let pos = (secs.max(0.0) * self.sample_rate()).round() as i64;
        if let Some(s) = &self.streamer {
            s.seek(pos);
        }
        self.send(Command::Seek(pos));
        self.seeks += 1;
    }

    /// Whether `feed`'s position is from before the latest seek, which the audio thread has
    /// yet to take in.
    pub fn seeking(&self, feed: &Feed) -> bool {
        feed.seeks < self.seeks
    }

    /// Follow the mouse to `secs` with the stopped transport as `mode` says: at the mouse's
    /// speed and either way, as the scrub, or round a short segment there, as its looped
    /// jog and scrub. `None` stops following it, leaving the transport where it got to.
    pub fn scrub(&mut self, to: Option<(f64, ScrubMode)>) {
        let Some((secs, mode)) = to else {
            self.shared.scrub_to.store(f64::NAN.to_bits(), Ordering::Relaxed);
            return;
        };
        let pos = secs.max(0.0) * self.sample_rate();
        if let Some(s) = &self.streamer {
            s.seek(pos as i64);
        }
        self.shared.scrub_mode.store(mode.code(), Ordering::Relaxed);
        self.shared.scrub_to.store(pos.to_bits(), Ordering::Relaxed);
    }

    fn send(&mut self, command: Command) {
        self.queued.push_back(command);
        self.flush();
    }

    fn flush(&mut self) {
        while let Some(c) = self.queued.pop_front() {
            if let Err(rtrb::PushError::Full(c)) = self.commands.push(c) {
                self.queued.push_front(c);
                break;
            }
        }
        while let Ok(g) = self.garbage.pop() {
            match g {
                Garbage::Graph(mut g) => self.spares.reclaim(&mut g),
                Garbage::Voices(mut v) => self.spares.keep(&mut v.lists),
                _ => {}
            }
        }
    }

    /// Drop retired graphs, resend anything the queue refused and run hosted plugins' main
    /// thread work. Returns whether new data is waiting in the feed or analysis.
    pub fn poll(&mut self) -> bool {
        self.flush();
        self.drain_midi();
        // Driver error callbacks can run on the real-time thread.
        for (direction, errors) in [("input", &self.shared.input_errors), ("output", &self.shared.output_errors)] {
            if errors.load(Ordering::Relaxed) != 0 {
                log::warn!("{} audio {direction} stream errors", errors.swap(0, Ordering::Relaxed));
            }
        }
        self.renegotiated();
        self.editor_moves.clear();
        for (&key, p) in self.plugins.iter_mut() {
            p.idle_with(|id, value| self.editor_moves.push((key, id, value)));
            if p.take_latency_changed() {
                // Force full compensation on the next sync, retaining hosted instances.
                self.built = None;
                self.latency_changed = true;
            }
            if p.crashed() && !self.failed.contains_key(&key) {
                log::warn!("{} stopped in its own process", p.info().name);
                self.failed.insert(key, CRASHED.into());
                self.stopped_plugins.push(key);
            }
            if p.take_dirty() {
                self.stale.insert(key);
                if self.monitor_plugins.contains(&key) { self.monitor_changed = true; } else { self.plugins_changed = true; }
            }
            self.names_changed |= p.take_names_changed();
        }
        self.feed.updated() || self.analysis.updated()
    }

    /// Start again, as wide as their track now is, the plugins whose old processor has been
    /// let go, and send each to the audio thread for its stage.
    fn renegotiated(&mut self) {
        let (rate, offline) = (self.sample_rate(), self.info.host == "Offline");
        let ready: Vec<(u64, (usize, usize))> = self.renegotiate.iter().filter(|(k, _)| self.plugins.get(k).is_none_or(|p| !p.running())).map(|(&k, &c)| (k, c)).collect();
        for (key, (channels, factor)) in ready {
            self.renegotiate.remove(&key);
            let Some(p) = self.plugins.get_mut(&key) else { continue };
            match p.deactivate().map_err(|e| e.0).and_then(|_| restart(p, (rate, channels, factor), offline)) {
                Ok(run) => self.send(Command::Install(key, Box::new(Some(run)))),
                Err(e) => {
                    log::warn!("{} couldn't start again for {channels} channels: {e}", p.info().name);
                    self.failed.insert(key, e);
                }
            }
        }
    }

    /// The plugins that can be hosted, as last scanned.
    pub fn catalog(&self) -> &daw_host::Catalog {
        &self.catalog
    }

    /// Use a new list of installed plugins. Slots that failed to load try again on the next sync.
    pub fn set_catalog(&mut self, catalog: daw_host::Catalog) {
        self.catalog = catalog;
        self.failed.retain(|_, reason| reason == CRASHED);
        self.built = None;
    }

    /// The running plugin in a slot, by its instance key.
    pub fn plugin_ref(&self, key: u64) -> Option<&daw_host::Plugin> {
        self.plugins.get(&key)
    }

    pub fn plugin(&mut self, key: u64) -> Option<&mut daw_host::Plugin> {
        self.plugins.get_mut(&key)
    }

    /// Show plugin parameters where their automation and modulation have them at `secs`, and
    /// keep up the linked parameters modulation reads. The audio thread moves them itself,
    /// stamped to the frame.
    pub fn automate_plugins(&mut self, project: &daw_core::Project, secs: f64) {
        let tracks = project.tracks.iter().map(|t| (&t.fx, &t.automation));
        for (chain, lanes) in tracks.chain(std::iter::once((&project.master.fx, &project.master.automation))) {
            for l in lanes {
                let daw_core::Target::Param { fx, param } = l.target else { continue };
                let Some(key) = daw_core::container::find(chain, fx).and_then(|s| s.plugin.as_ref()).map(|r| r.instance) else { continue };
                let Some(p) = self.plugins.get_mut(&key) else { continue };
                if l.normalized {
                    if let Some(v) = l.value_at(secs) { p.show_normalized(param as usize, v); }
                } else if let Some(info) = p.param_by_id(param)
                    && let Some(v) = l.value_in(secs, (info.min, info.max))
                {
                    p.show_id(param, v);
                }
            }
        }
        for (key, param, cell) in &self.links {
            let v = self.plugins.get(key).and_then(|p| p.normalized(*param)).unwrap_or(f64::NAN);
            cell.store(v.to_bits(), Ordering::Relaxed);
        }
        self.modulate_plugins(project, secs);
    }

    /// Move plugin parameters that have modulation to where it puts them at `secs`. The audio
    /// control signal follows the level of the track's sound after its effects, as last fed.
    fn modulate_plugins(&mut self, project: &daw_core::Project, secs: f64) {
        let chains = project.tracks.iter().enumerate().map(|(k, t)| (Some(k), &t.fx)).chain(std::iter::once((None, &project.master.fx)));
        if !project.tracks.iter().flat_map(|t| daw_core::container::walk(&t.fx)).chain(daw_core::container::walk(&project.master.fx)).any(|s| !s.mods.is_empty()) {
            return;
        }
        let qn = daw_core::tempo::Timing::qn_at(&project.tempo, secs);
        let feed = self.feed.read();
        let levels: Vec<f32> = feed.pre.iter().map(|p| p[0].max(p[1])).collect();
        let master = feed.master[0].max(feed.master[1]);
        for (track, chain) in chains {
            let level = track.map_or(Some(master), |k| levels.get(k).copied()).unwrap_or(0.0);
            let db = daw_core::mix::gain_to_db(level) as f64;
            for slot in daw_core::container::walk(chain).filter(|s| !s.mods.is_empty()) {
                let Some(key) = slot.plugin.as_ref().map(|r| r.instance) else { continue };
                for m in slot.mods.iter().filter(|m| m.on) {
                    let linked = m.link.and_then(|l| daw_core::container::find(chain, l.fx)?.plugin.as_ref()).and_then(|r| self.plugins.get(&r.instance)?.normalized(m.link?.param as usize));
                    let signal = m.audio.map_or(0.0, |a| {
                        let f = self.followers.entry((key, m.param)).or_insert((0.0, secs));
                        let dt = (secs - f.1).clamp(0.0, 1.0);
                        *f = (a.follow(f.0, a.signal(db), dt), secs);
                        f.0
                    });
                    if let Some(p) = self.plugins.get_mut(&key) {
                        p.show_normalized(m.param as usize, m.value(secs, qn, signal, linked));
                    }
                }
            }
        }
    }

    /// Wait until every plugin change made so far reaches the next block.
    pub fn settle_plugins(&mut self) {
        self.plugins.values_mut().for_each(daw_host::Plugin::settle);
    }

    /// Whether any plugin has its own window open, so the caller keeps polling for it.
    pub fn editors_open(&self) -> bool {
        self.plugins.values().any(|p| p.editor_open())
    }

    /// Pictures of plugin windows that have been open long enough to have drawn themselves,
    /// by instance key.
    pub fn take_pictures(&mut self) -> Vec<(u64, daw_host::Picture)> {
        self.plugins.iter_mut().filter(|(_, p)| p.editor_open()).filter_map(|(&k, p)| p.take_picture().map(|pic| (k, pic))).collect()
    }

    /// Why a plugin slot isn't running, if it tried and failed.
    /// Whether the plugin's own process stopped, so its sound is passed by.
    pub fn plugin_crashed(&self, key: u64) -> bool {
        self.failed.get(&key).is_some_and(|e| e == CRASHED)
    }

    /// Newly stopped workers, reported once on the control thread.
    pub fn take_stopped_plugins(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.stopped_plugins)
    }

    /// Instances that failed to load or stopped responding in the current graph.
    pub fn failed_plugin_count(&self) -> usize {
        self.failed.len()
    }

    pub fn plugin_error(&self, key: u64) -> Option<&str> {
        self.failed.get(&key).map(String::as_str)
    }

    /// Whether any plugin's settings changed since the last call, from its own window or
    /// automation, so the project has unsaved changes.
    /// Some plugin has changes the project hasn't taken yet.
    pub fn unsaved_plugins(&self) -> bool {
        self.stale.iter().any(|key| !self.monitor_plugins.contains(key))
    }

    /// Save monitor plugin edits to app preferences without dirtying the song.
    pub fn take_monitor_changed(&mut self) -> bool {
        std::mem::take(&mut self.monitor_changed)
    }

    pub fn take_latency_changed(&mut self) -> bool {
        std::mem::take(&mut self.latency_changed)
    }

    pub fn editor_moves(&self) -> &[(u64, u32, f64)] {
        &self.editor_moves
    }

    pub fn plugins_changed(&mut self) -> bool {
        std::mem::take(&mut self.plugins_changed)
    }

    /// Whether any plugin's note names changed since the last call, or a plugin with names
    /// loaded.
    pub fn note_names_changed(&mut self) -> bool {
        std::mem::take(&mut self.names_changed)
    }

    /// The names the first plugin on `chain` that names its notes gives them, as an instrument
    /// or a MIDI effect would.
    pub fn plugin_note_names(&self, chain: &[daw_core::FxSlot]) -> Option<&[daw_core::note_names::NoteName]> {
        chain.iter().filter(|s| !s.bypass).filter_map(|s| self.plugins.get(&s.plugin.as_ref()?.instance)).map(|p| p.note_names()).find(|n| !n.is_empty())
    }

    /// Capture every modified plugin into its slot. Only song changes make
    /// the project dirty. Monitor edits use `take_monitor_changed` instead.
    pub fn capture(&mut self, project: &mut Project) -> bool {
        let mut any = false;
        each_chain(project, &mut |chain| {
            daw_core::container::visit_mut(chain, &mut |s| {
                let Some(r) = s.plugin.as_mut() else { return };
                let Some(p) = self.plugins.get_mut(&r.instance) else { return };
                if p.crashed() || !(self.stale.contains(&r.instance) | p.take_dirty()) { return }
                if p.capture(r).is_ok() {
                    self.stale.remove(&r.instance);
                    if self.monitor_plugins.contains(&r.instance) { self.monitor_changed = true; } else { any = true; }
                } else {
                    self.stale.insert(r.instance);
                }
            })
        });
        any
    }

    /// Load the plugins in the slots keyed `keys` again from their files on the next sync,
    /// keeping their settings: what each one has is written into the project first. The
    /// running ones play on until their replacements reach the audio thread.
    pub fn reload_plugins(&mut self, project: &mut Project, keys: &[u64]) {
        each_chain(project, &mut |chain| {
            daw_core::container::visit_mut(chain, &mut |s| {
                let Some(r) = s.plugin.as_mut().filter(|r| keys.contains(&r.instance)) else { return };
                if let Some(mut p) = self.plugins.remove(&r.instance) && !p.crashed() {
                    let _ = p.capture(r);
                }
                self.stale.remove(&r.instance);
                self.failed.remove(&r.instance);
                self.renegotiate.remove(&r.instance);
            })
        });
        self.built = None;
    }

    pub fn feed(&mut self) -> &Feed {
        self.feed.read()
    }

    pub fn analysis(&mut self) -> &Analysis {
        self.analysis.read()
    }

    /// Discard the previous project’s metering history on the analysis worker.
    pub fn reset_master_analysis(&self) {
        self.shared.reset_analysis.store(true, Ordering::Relaxed);
    }

    /// The analyzer worker's latest master L/R samples. Never block a frame.
    pub fn stereo_trace(&self, out: &mut [[f32; 4]; 4096]) -> bool {
        let Some(history) = self.waveform.as_ref().and_then(|wave| wave.try_lock().ok()) else { return false };
        history.stereo(out);
        true
    }

    /// Read stereo extrema (left min/max, right min/max), newest on the right.
    /// Skip a UI frame if the analyzer is still consuming audio.
    pub fn master_waveform(&self, seconds: u8, mono: bool, out: &mut [[f32; 4]], colors: Option<&mut [[f32; 4]]>) -> bool {
        let Some(history) = self.waveform.as_ref().and_then(|wave| wave.try_lock().ok()) else { return false };
        history.read(seconds, mono, out, colors);
        true
    }

    /// Follow one effect's output for [`Analysis::watch`] and [`Engine::changes`]: the
    /// track's position (`None` for the master) and the effect's slot in its chain.
    pub fn watch(&self, target: Option<(Option<usize>, usize)>) {
        let code = target.map_or(0, |(track, slot)| processor::watch_code(track, slot));
        if self.shared.watch.swap(code, Ordering::Relaxed) != code {
            self.shared.change_count.store(0, Ordering::Relaxed);
        }
    }

    /// Measure a second signal beside the watched effect's, for [`Analysis::watch_other`] and
    /// [`Analysis::watch_collide`]: a track's position (`None` for the master) and an effect's
    /// slot in its chain, or `None` for the track's output after its chain.
    pub fn watch_other(&self, target: Option<(Option<usize>, Option<usize>)>) {
        let code = target.map_or(0, |(track, slot)| processor::watch_code(track, slot.unwrap_or(processor::OUT)));
        self.shared.other.store(code, Ordering::Relaxed);
    }

    /// Start the watched effect's loudness readings again.
    pub fn reset_watch_loudness(&self) {
        self.shared.reset_watch.store(true, Ordering::Relaxed);
    }

    /// Hold the watched effect's loudness readings where they are, or carry on.
    pub fn pause_watch_loudness(&self, paused: bool) {
        self.shared.pause_watch.store(paused, Ordering::Relaxed);
    }

    /// Whether the watched effect's loudness readings start again when playback does.
    pub fn auto_reset_watch_loudness(&self, on: bool) {
        self.shared.auto_reset_watch.store(on, Ordering::Relaxed);
    }

    /// Measure and show the watched effect's spectrum as `s` asks.
    pub fn set_analyzer(&self, s: AnalyzerSettings) {
        self.shared.analyzer.store(analyzer::pack(s), Ordering::Relaxed);
    }

    /// The loudest peak into the watched effect's detector since this was last asked, linear.
    pub fn watched_input(&self) -> f32 {
        f32::from_bits(self.shared.watch_in.swap(0, Ordering::Relaxed))
    }

    /// The loudest peak out of the watched effect on each channel since this was last asked,
    /// linear.
    pub fn watched_output(&self) -> [f32; 2] {
        self.shared.watch_out.each_ref().map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }

    /// The watched chain's input peak and each of its slots' output peaks since this was last
    /// asked, linear, for drawing its graph.
    pub fn flow_levels(&self) -> (f32, [f32; FLOW_SLOTS]) {
        let (input, outputs) = self.flow_signed_peaks();
        (input.abs(), outputs.map(f32::abs))
    }

    /// Like flow_levels, retaining the sign of the strongest sample for each waveform.
    pub fn flow_signed_peaks(&self) -> (f32, [f32; FLOW_SLOTS]) {
        (self.shared.flow_in.take_peak(), std::array::from_fn(|k| self.shared.flow_out[k].take_peak()))
    }

    /// Signed peak after channel mapping and delay compensation, before cable gain.
    pub fn routed_signed_peak(&self, from: usize, to: usize) -> Option<f32> {
        self.shared.flow_routes.tap(from, to).map(|tap| tap.take_peak())
    }

    /// Post-gain, post-compensation mix at a watched join. Zero denotes Output.
    pub fn joined_signed_peak(&self, to: usize) -> Option<f32> {
        self.shared.flow_routes.joined_peak(to)
    }

    /// Post-delay, channel-mapped cable signal, when it differs from its source.
    pub fn routed_waveform(&self, from: usize, to: usize) -> Option<(f32, [f32; 32])> {
        self.shared.flow_routes.tap(from, to).map(|tap| (tap.take_peak().abs(), tap.waveform()))
    }

    /// Latest signed audio samples for a watched cable. The input is index
    /// zero, followed by the outputs in engine order.
    pub fn flow_waveform(&self, index: usize) -> [f32; 32] {
        if index == 0 { return self.shared.flow_in.waveform(); }
        self.shared.flow_out.get(index - 1).map_or([0.; 32], |tap| tap.waveform())
    }

    /// The watched Synthesizer's mixer channels' loudest peaks on each side since this was last
    /// asked, linear.
    pub fn synth_meters(&self) -> [[f32; 2]; daw_core::synthesizer::STRIPS] {
        std::array::from_fn(|k| std::array::from_fn(|c| f32::from_bits(self.shared.synth_meters[2 * k + c].swap(0, Ordering::Relaxed))))
    }

    /// The watched synthesizer's mixer channels' mean squares on each side since this was last
    /// asked, for RMS readings.
    pub fn synth_power(&self) -> [[f32; 2]; daw_core::synthesizer::STRIPS] {
        let frames = self.shared.synth_frames.swap(0, Ordering::Relaxed).max(1) as f32;
        std::array::from_fn(|k| std::array::from_fn(|c| f32::from_bits(self.shared.synth_power[2 * k + c].swap(0, Ordering::Relaxed)) / frames))
    }

    /// The watched effect's modulation sources' outputs, two to a source.
    pub fn mod_outputs(&self) -> [f32; 2 * daw_core::modulation::SOURCES] {
        std::array::from_fn(|i| f32::from_bits(self.shared.mod_out[i].load(Ordering::Relaxed)))
    }

    /// The watched effect's gain changes in dB: one per multiband band, one for the other
    /// dynamics, none for the rest.
    pub fn changes(&self) -> ([f32; daw_dsp::METERS], usize) {
        let n = (self.shared.change_count.load(Ordering::Relaxed) as usize).min(daw_dsp::METERS);
        (std::array::from_fn(|i| f32::from_bits(self.shared.changes[i].load(Ordering::Relaxed))), n)
    }

    /// Start writing input to the plan's tracks. The transport must be rolling for audio to
    /// arrive; call `play` alongside.
    pub fn record(&mut self, plan: RecordPlan) -> Result<(), String> {
        if self.session.is_some() {
            return Err("already recording".into());
        }
        if plan.targets.is_empty() {
            return Err("no armed tracks".into());
        }
        self.shared.overruns.store(0, Ordering::Relaxed);
        self.shared.recording_dropouts.store(0, Ordering::Relaxed);
        self.session = Some(record::Session::start(self.shared.clone(), (self.tap.clone(), self.wet.clone()), plan, self.info.sample_rate, self.live.clone()));
        Ok(())
    }

    /// The audio coming in while recording, kept after it stops until the next recording, so
    /// it can stand in for the files while they load.
    pub fn live(&self) -> record::Live {
        self.live.clone()
    }

    /// Stop writing. The files arrive from `recordings` shortly after.
    pub fn stop_recording(&mut self) {
        self.shared.recording.store(false, Ordering::Release);
        if let Some(s) = &self.session {
            s.stop();
        }
    }

    pub fn is_recording(&self) -> bool {
        self.session.is_some()
    }

    /// Where the audio being recorded starts on the timeline, in frames, once it has started.
    pub fn record_start(&self) -> Option<i64> {
        let at = self.shared.rec_start.load(Ordering::Acquire);
        (self.session.is_some() && at != i64::MIN).then_some(at)
    }

    /// Take a block of input on an engine from [`Engine::offline`], as the input device would:
    /// `start` is the timeline frame its first frame was played against while the transport
    /// rolls. For tests that record without a device. Says whether a recording is taking it.
    #[doc(hidden)]
    pub fn offline_input(&mut self, data: &[f32], channels: usize, start: Option<i64>) -> bool {
        if let Some(c) = self.capture.as_mut() {
            c.input_at(data, channels, || start, || None);
        }
        self.shared.recording.load(Ordering::Acquire)
    }

    /// Finished recordings, once, after `stop_recording`.
    pub fn recordings(&mut self) -> Option<Result<Vec<Recording>, String>> {
        let done = self.session.as_mut()?.finished()?;
        self.session = None;
        Some(done)
    }

    /// Whether the device has settings of its own to open, as ASIO drivers do.
    pub fn has_driver_panel(&self) -> bool {
        self.info.host == "ASIO" && matches!(self.driver, Some(driver::Driver::Device(..)))
    }

    /// Open the device's own settings window.
    pub fn driver_panel(&self) -> Result<(), String> {
        if !self.has_driver_panel() {
            return Err("the audio device has no settings of its own".into());
        }
        driver::asio_panel()
    }

    /// The device asked to be opened again, as ASIO drivers do after their settings change.
    pub fn wants_reopen(&self) -> bool {
        self.shared.reopen.load(Ordering::Relaxed)
    }

    /// Blocks of input dropped because the disk fell behind, during this recording.
    /// Where the audio thread's time has gone since the last call, and the latency each
    /// track and effect adds.
    pub fn performance(&mut self) -> Performance {
        let worst = f32::from_bits(self.shared.worst.swap(0, Ordering::Relaxed));
        let (load, late, threads, dsp_frames) = {
            let f = self.feed.read();
            (f.load, f.misses.saturating_sub(f.underruns), f.threads, f.dsp_frames)
        };
        Performance {
            load,
            worst,
            threads,
            dsp_frames,
            underruns: self.shared.starved.load(Ordering::Relaxed),
            sample_rate: self.sample_rate(),
            buffer: self.buffer_frames(),
            latency: self.latency,
            dropouts: self.dropouts(),
            late,
            tracks: self.costs.read(),
        }
    }

    /// Input xruns during this take, independent of output and previous takes.
    pub fn recording_dropouts(&self) -> u64 {
        self.shared.recording_dropouts.load(Ordering::Relaxed)
    }

    pub fn total_dropouts(&self) -> u64 {
        self.dropouts().saturating_add(self.shared.starved.load(Ordering::Relaxed))
    }

    /// Device xruns since this engine opened.
    pub fn dropouts(&self) -> u64 {
        self.shared.dropouts.load(Ordering::Relaxed)
    }

    pub fn overruns(&self) -> u64 {
        self.shared.overruns.load(Ordering::Relaxed)
    }

    /// Input peaks per channel since the last call.
    pub fn input_peaks(&self) -> [f32; MAX_INPUTS] {
        let mut peaks = [0.0; MAX_INPUTS];
        for (peak, source) in peaks.iter_mut().take(self.input_channels()).zip(&self.shared.input_peaks) {
            *peak = f32::from_bits(source.swap(0, Ordering::Relaxed));
        }
        peaks
    }

    /// Listen to every MIDI input port not already heard or held by a control surface.
    fn open_midi(&mut self) {
        let Ok(probe) = midir::MidiInput::new("daw") else { return };
        let ports = probe.ports();
        for port in ports {
            let name = probe.port_name(&port).unwrap_or_else(|_| "MIDI input".into());
            if self.midi_names.contains(&name) || self.midi_skip.contains(&name) {
                continue;
            }
            let Ok(input) = midir::MidiInput::new("daw") else { continue };
            let ring = self.midi_in.clone();
            let controls = self.controls.clone();
            let controllers = self.controllers.clone();
            let shared = self.shared.clone();
            let port_key = daw_core::midi_port_key(&name);
            let range = Arc::new(std::sync::atomic::AtomicU8::new(self.mpe.input_range(&name)));
            let input_range = range.clone();
            let connected = input.connect(
                &port,
                "daw-in",
                move |_, bytes, _| {
                    if let [status, a, b, ..] = *bytes
                        && ((status & 0xF0 == 0x90 && b > 0) || (status & 0xF0 == 0xB0 && b >= 64))
                        && let Ok(mut c) = controls.lock()
                        && c.len() < 64
                    {
                        c.push([status, a, b]);
                    }
                    let message = match *bytes {
                        [status, a, b, ..] => Some([status, a, b]),
                        [status, a] => Some([status, a, 0]),
                        _ => None,
                    };
                    if let Some(m) = message.filter(|m| matches!(m[0] & 0xF0, 0xB0 | 0xD0 | 0xE0))
                        && let Ok(mut c) = controllers.lock()
                    {
                        let _ = c.push(m);
                    }
                    // Channel pressure has only one data byte.
                    if let Some(message) = message.filter(|m| bytes.len() >= 3 || m[0] & 0xF0 == 0xD0)
                        && let Ok(mut r) = ring.lock()
                    {
                        let _ = r.push(LiveMidi { wide_cents: 0, range: input_range.load(Ordering::Relaxed), track: 0, port: port_key, message });
                        shared.fresh.store(true, Ordering::Release);
                    }
                },
                (),
            );
            if let Ok(c) = connected {
                self.midi_ports.push(c);
                self.midi_names.push(name);
                self.input_ranges.push(range);
            }
        }
    }

    /// Update already-open ports without reconnecting devices.
    pub fn set_mpe_ports(&mut self, ports: &daw_core::settings::MpePorts) {
        self.mpe.clone_from(ports);
        for (name, range) in self.midi_names.iter().zip(&self.input_ranges) {
            range.store(ports.input_range(name), Ordering::Relaxed);
        }
        if let Some(sender) = self.midi_out.as_mut() { sender.configure(ports); }
    }

    /// MIDI output ports a track can send to.
    pub fn midi_outputs() -> Vec<String> {
        midi_out::available()
    }

    /// Every MIDI input port there is, whether it's listened to or not.
    pub fn midi_input_ports() -> Vec<String> {
        let Ok(probe) = midir::MidiInput::new("daw") else { return Vec::new() };
        probe.ports().iter().filter_map(|p| probe.port_name(p).ok()).collect()
    }

    /// Leave the inputs in `skip` to control surfaces: stop listening to them, so tracks
    /// neither record nor play from them, and listen again to any no longer skipped.
    pub fn skip_midi_inputs(&mut self, skip: &[String]) {
        if self.midi_skip == skip {
            return;
        }
        let mut k = 0;
        while k < self.midi_names.len() {
            if skip.contains(&self.midi_names[k]) {
                self.midi_names.remove(k);
                self.input_ranges.remove(k);
                self.midi_ports.remove(k);
            } else {
                k += 1;
            }
        }
        self.midi_skip = skip.to_vec();
        self.open_midi();
    }

    /// Whether output `name` is open, after a sync that uses it.
    pub fn midi_output_open(&self, name: &str) -> bool {
        self.midi_out.as_ref().is_some_and(|s| s.is_open(name))
    }

    /// The MIDI notes and controllers pressed since the last call, for actions bound to them.
    pub fn take_controls(&self) -> Vec<[u8; 3]> {
        self.controls.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
    }

    /// Every controller, pitch bend and channel pressure message since the last call, oldest
    /// first, for parameters mapped to them.
    pub fn take_controllers(&mut self, mut f: impl FnMut([u8; 3])) {
        while let Ok(m) = self.controllers_out.pop() {
            f(m);
        }
    }

    /// The MIDI input ports being listened to.
    pub fn midi_inputs(&self) -> &[String] {
        &self.midi_names
    }

    /// Play a MIDI message on one track's instrument, as the piano roll's keys do.
    pub fn send_midi(&self, track: daw_core::TrackId, message: [u8; 3]) {
        self.send_expression(track, message, 0);
    }

    pub fn send_expression(&self, track: daw_core::TrackId, message: [u8; 3], wide_cents: i16) {
        if let Ok(mut r) = self.midi_in.lock() {
            let _ = r.push(LiveMidi { wide_cents, range: 48, track: track.0, port: 0, message });
        }
    }

    /// Keep live MIDI played while the transport rolls, until `take_midi`.
    pub fn record_midi(&mut self, on: bool) {
        self.shared.midi_recording.store(on, Ordering::Relaxed);
        if on {
            self.midi_taken.clear();
            while self.midi_rec.pop().is_ok() {}
        }
    }

    /// Capture `track`'s note messages, from MIDI inputs and from the app, with the stream's
    /// clock, until `None`.
    pub fn capture_notes(&mut self, track: Option<daw_core::TrackId>) {
        while self.live_rec.pop().is_ok() {}
        self.shared.capture_track.store(track.map_or(0, |t| t.0), Ordering::Relaxed);
    }

    /// About where the stream's clock is now, or `None` before it has started.
    pub fn clock_now(&self) -> Option<i64> {
        let (clock, nanos) = self.shared.out_anchor.get()?;
        let now = self.shared.epoch.elapsed().as_nanos() as i64;
        Some(clock + ((now - nanos as i64) as f64 * self.sample_rate() / 1e9) as i64)
    }

    /// The note messages captured since the last call, oldest first, added to `into`.
    pub fn take_captured(&mut self, into: &mut Vec<processor::Captured>) {
        while let Ok(c) = self.live_rec.pop() {
            into.push(c);
        }
    }

    /// The note ons and offs played since `record_midi(true)`, with their timeline frames.
    /// The MIDI recorded since `record_midi`: each message's position, the port it came in on
    /// (as [`daw_core::midi_port_key`]) and its bytes.
    pub fn take_midi(&mut self) -> Vec<(i64, u32, [u8; 3])> {
        self.drain_midi();
        std::mem::take(&mut self.midi_taken)
    }

    fn drain_midi(&mut self) {
        while let Ok(e) = self.midi_rec.pop() {
            self.midi_taken.push(e);
        }
    }

    /// Input channels the device delivers, once it has started.
    pub fn input_channels(&self) -> usize {
        self.shared.in_channels.load(Ordering::Relaxed) as usize
    }

    /// Play the project `rate` times as fast, keeping its pitch or letting it follow as tape
    /// does, as the play rate. The master's play rate lane takes over from `rate` while
    /// it plays. Only media follows the rate: the effects, routing and live input run in real
    /// time. Keeping the pitch, every item needs a stretcher, which the running graph is given
    /// the first time.
    pub fn set_rate(&mut self, rate: f32, keep_pitch: bool) {
        self.shared.rate.store(rate.clamp(MIN_RATE, MAX_RATE).to_bits(), Ordering::Relaxed);
        self.shared.keep_pitch.store(keep_pitch, Ordering::Relaxed);
        if self.every_item_stretches() && self.short.iter().any(|&k| k > 0) {
            let lists = self.spares.make(&self.short, self.sample_rate() as u32);
            self.short.fill(0);
            self.send(Command::Voices(Box::new(stretch::TopUp { generation: self.generation, lists })));
        }
    }

    /// Whether the play rate, as it's set, stretches every item: it keeps the pitch and isn't
    /// 1, or the master's play rate lane may move it.
    fn every_item_stretches(&self) -> bool {
        let rate = f32::from_bits(self.shared.rate.load(Ordering::Relaxed));
        self.shared.keep_pitch.load(Ordering::Relaxed) && ((rate - 1.0).abs() > 1e-4 || self.lane)
    }

    pub fn secs(&mut self) -> f64 {
        let rate = self.sample_rate();
        self.feed.read().pos as f64 / rate
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.stop_recording();
        self.input = None;
        self.midi_ports.clear();
        self.session = None;
        match self.driver.take() {
            Some(driver::Driver::Null(Some(h))) => {
                let _ = h.join();
            }
            Some(driver::Driver::Device(stream, ahead)) => {
                drop(stream);
                if let Some(h) = ahead {
                    h.thread().unpark();
                    let _ = h.join();
                }
            }
            other => drop(other),
        }
        if let Some(mut s) = self.streamer.take() {
            s.stop();
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Edit;

    pub(super) fn run(p: &mut Processor, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        p.process(&mut out, 2);
        out
    }

    #[test]
    fn a_play_rate_moves_the_timeline_that_much_faster_and_still_sounds() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("tone.wav", 0.0, 10.0));
        p.tracks.push(t);
        let wave: Vec<f32> = (0..480_000).map(|i| (i as f32 * std::f32::consts::TAU * 220.0 / 48_000.0).sin() * 0.5).collect();
        let clip = Arc::new(Clip::from_planes("tone.wav", 48_000, [wave.clone(), wave]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.set_rate(2.0, true);
        engine.play();
        let out = run(&mut proc, 48_000);
        assert!((engine.secs() - 2.0).abs() < 0.01, "{}", engine.secs());
        assert!(peak(&out[24_000..]) > 0.2, "the stretched sound comes out");
        engine.set_rate(9.0, false);
        run(&mut proc, 4_800);
        assert!((engine.secs() - 2.4).abs() < 0.01, "held to 4x: {}", engine.secs());
        engine.set_rate(1.0, true);
        run(&mut proc, 4_800);
        assert!((engine.secs() - 2.5).abs() < 0.01, "{}", engine.secs());
        for (keep, expected_hz) in [(true, 220), (false, 22)] {
            let start = engine.secs();
            engine.set_rate(0.01, keep);
            let out = run(&mut proc, 96_000);
            assert!((engine.secs() - start - 0.2).abs() < 0.001, "held to 0.10x: {}", engine.secs());
            let tail = &out[out.len() - 96_000..];
            assert!(peak(tail) > 0.1);
            let cycles = tail.windows(3).step_by(2).filter(|w| w[0] <= 0.0 && w[2] > 0.0).count();
            assert!(cycles.abs_diff(expected_hz) <= 4, "keep pitch {keep}: {cycles} Hz");
        }
    }

    #[test]
    fn a_scrub_follows_the_mouse_either_way_and_a_looped_jog_repeats_where_it_is() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("tone.wav", 0.0, 10.0));
        p.tracks.push(t);
        let wave: Vec<f32> = (0..480_000).map(|i| (i as f32 * std::f32::consts::TAU * 220.0 / 48_000.0).sin() * 0.5).collect();
        let clip = Arc::new(Clip::from_planes("tone.wav", 48_000, [wave.clone(), wave]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.seek(5.0);
        engine.scrub(Some((5.0, ScrubMode::Scrub)));
        let out = run(&mut proc, 4_800);
        assert!(peak(&out) < 1e-3 && (engine.secs() - 5.0).abs() < 1e-3, "a still mouse is silent: {} at {}", peak(&out), engine.secs());
        engine.scrub(Some((4.0, ScrubMode::Scrub)));
        let out = run(&mut proc, 4_800);
        assert!(engine.secs() < 4.95 && peak(&out) > 0.2, "dragged back, it plays backwards: {} s, peak {}", engine.secs(), peak(&out));
        let out = run(&mut proc, 48_000);
        assert!((engine.secs() - 4.0).abs() < 0.01, "and comes to rest where the mouse stops: {}", engine.secs());
        assert!(peak(&out[40_000 * 2..]) < 1e-3, "silent again once it has");
        engine.scrub(Some((4.5, ScrubMode::Scrub)));
        run(&mut proc, 2_400);
        assert!(engine.secs() > 4.05, "dragged on, it plays forwards: {}", engine.secs());
        engine.scrub(Some((3.0, ScrubMode::JogLooped)));
        let mut seen = (f64::MAX, f64::MIN);
        for _ in 0..40 {
            let out = run(&mut proc, 1_200);
            assert!(peak(&out) < 0.6);
            seen = (seen.0.min(engine.secs()), seen.1.max(engine.secs()));
        }
        assert!(seen.0 >= 3.0 - 1e-6 && seen.1 <= 3.0 + SCRUB_SEGMENT + 0.03, "a looped jog keeps to a short segment at the mouse: {seen:?}");
        engine.scrub(Some((3.0, ScrubMode::ScrubLooped)));
        engine.scrub(Some((2.0, ScrubMode::ScrubLooped)));
        let mut low = f64::MAX;
        for _ in 0..20 {
            run(&mut proc, 1_200);
            low = low.min(engine.secs());
        }
        assert!((2.0 - SCRUB_SEGMENT - 0.03..2.0).contains(&low), "a looped scrub plays its segment the way the mouse moved: {low}");
        engine.scrub(None);
        let at = engine.secs();
        run(&mut proc, 4_800);
        assert!((engine.secs() - at).abs() < 1e-6, "let go, the transport stays put");
    }

    pub(super) fn rate_lane(points: &[(f64, f64)]) -> daw_core::Lane {
        let mut lane = daw_core::Lane::new(daw_core::Target::PlayRate);
        lane.curve = daw_core::Curve::new(points.iter().map(|&(at, v)| daw_core::Point::new(at, v)).collect());
        lane
    }

    /// Times the signal crosses zero going up, for its pitch.
    fn rises(buf: &[f32]) -> usize {
        buf.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    pub(super) fn tone_project(secs: f64) -> (Project, Arc<Clip>) {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("tone.wav", 0.0, secs));
        p.tracks.push(t);
        let wave: Vec<f32> = (0..(secs * 48_000.0) as usize).map(|i| (i as f32 * std::f32::consts::TAU * 220.0 / 48_000.0).sin() * 0.5).collect();
        (p, Arc::new(Clip::from_planes("tone.wav", 48_000, [wave.clone(), wave])))
    }

    #[test]
    fn the_masters_play_rate_lane_moves_the_playhead_and_sets_the_pitch_unless_it_is_kept() {
        let (mut p, clip) = tone_project(20.0);
        p.master.automation.push(rate_lane(&[(0.0, 2.0)]));
        for keep in [false, true] {
            p.preserve_pitch = keep;
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.sync(&p, |_| Some(clip.clone()));
            engine.set_rate(1.0, keep);
            engine.play();
            let out = run(&mut proc, 48_000);
            assert!((engine.secs() - 2.0).abs() < 0.01, "a lane at 2 plays twice as fast: {}", engine.secs());
            let hz = rises(&out[9_600..]) as f64 / 0.9;
            let want = if keep { 220.0 } else { 440.0 };
            assert!((hz - want).abs() < 6.0, "keep pitch {keep}: {hz} Hz");
        }

        p.master.automation[0] = rate_lane(&[(0.0, 1.0), (4.0, 3.0)]);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.play();
        for _ in 0..20 {
            run(&mut proc, 4_800);
        }
        let heard = p.played_secs(0.0, engine.secs());
        assert!((heard - 2.0).abs() < 0.01, "a ramp moves the playhead as its integral: {} s of timeline in {heard} s", engine.secs());

        p.master.automation[0].off = true;
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.set_rate(1.0, true);
        engine.play();
        run(&mut proc, 48_000);
        assert!((engine.secs() - 1.0).abs() < 0.01, "a lane that's off leaves the transport's rate");
    }

    #[test]
    fn a_render_follows_the_play_rate_lane_as_playback_does() {
        let (mut p, clip) = tone_project(4.0);
        p.master.automation.push(rate_lane(&[(0.0, 2.0)]));
        p.preserve_pitch = false;
        let catalog = daw_host::Catalog::default();
        let out = crate::render::render_range(&p, 48_000, &catalog, |_| Some(clip.clone()), (0.0, 4.0), 0.0, |_| {});
        assert_eq!(out.len(), 2 * 96_000, "four seconds of timeline at twice the speed take two");
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.set_rate(1.0, false);
        engine.play();
        let live = run(&mut proc, 96_000);
        let lead = engine.latency() * 2;
        let worst = out[..out.len() - lead].iter().zip(&live[lead..]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-3, "the render is what plays: {worst}");
        assert!((rises(&out[9_600..86_400]) as f64 / 0.8 - 440.0).abs() < 6.0, "at tape pitch");
    }

    #[test]
    fn stems_follow_the_play_rate_lane_as_the_master_render_does() {
        for keep in [false, true] {
            let (mut p, clip) = tone_project(4.0);
            p.master.automation.push(rate_lane(&[(0.0, 2.0), (2.0, 0.5), (4.0, 1.5)]));
            p.preserve_pitch = keep;
            let id = p.tracks[0].id;
            let catalog = daw_host::Catalog::default();
            let master = crate::render::render_range(&p, 48_000, &catalog, |_| Some(clip.clone()), (0.0, 4.0), 0.0, |_| {});
            let stems = crate::render::render_stems(&p, 48_000, &catalog, |_| Some(clip.clone()), (0.0, 4.0), 0.0, &[id], |_| {});
            assert_eq!(stems[0].len(), master.len(), "keep pitch {keep}: the stem runs as long as the master");
            let worst = master.iter().zip(&stems[0]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < if keep { 1e-2 } else { 1e-3 }, "keep pitch {keep}: the stem is the master's sound, frame for frame: {worst}");
            assert!(peak(&stems[0]) > 0.3);
        }
    }

    #[test]
    fn a_render_slower_than_half_speed_keeping_the_pitch_comes_out_the_same_every_time() {
        let (mut p, clip) = tone_project(4.0);
        p.master.automation.push(rate_lane(&[(0.0, 0.25), (4.0, 0.3)]));
        p.preserve_pitch = true;
        let catalog = daw_host::Catalog::default();
        let render = || crate::render::render_range(&p, 48_000, &catalog, |_| Some(clip.clone()), (0.0, 1.0), 0.0, |_| {});
        let first = render();
        assert!(peak(&first) > 0.3);
        for _ in 0..3 {
            assert!(render() == first, "past a 2x stretch the stretcher's random phases start from the same seed");
        }
    }

    pub(super) fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn items_pick_their_channels_and_a_mono_track_pans_one_channel() {
        use daw_core::ChannelMode;
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("lr.wav", 0.0, 10.0));
        p.tracks.push(t);
        let lr = Arc::new(Clip::from_planes("lr.wav", 48_000, [vec![0.4; 480_000], vec![0.1; 480_000]]));
        let frame = |p: &Project| {
            let (mut engine, mut proc) = Engine::offline(p, 48_000);
            engine.sync(p, |_| Some(lr.clone()));
            engine.play();
            let out = run(&mut proc, 4_800);
            [out[9_000], out[9_001]]
        };
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
        for (mode, want) in [(ChannelMode::Normal, [0.4, 0.1]), (ChannelMode::Reverse, [0.1, 0.4]), (ChannelMode::Mono, [0.25, 0.25]), (ChannelMode::Left, [0.4, 0.4]), (ChannelMode::Right, [0.1, 0.1])] {
            p.tracks[0].items[0].channels = mode;
            let got = frame(&p);
            assert!(near(got, want), "{mode:?}: {got:?}");
        }
        p.tracks[0].items[0].channels = ChannelMode::Normal;
        p.tracks[0].mono = true;
        assert!(near(frame(&p), [0.25, 0.25]), "a mono track mixes its items to one channel");
        p.tracks[0].pan = 1.0;
        assert!(near(frame(&p), [0.0, 0.25]), "flat balance keeps the near channel at unity");
        p.pan_law = daw_core::strip::PanLaw::Minus3Compensated;
        let right = frame(&p);
        assert!(right[0].abs() < 1e-4 && (right[1] - 0.25 * std::f32::consts::SQRT_2).abs() < 1e-3, "and pan places it: {right:?}");
    }

    #[test]
    fn take_effects_wet_shares_playback_offsets_and_crossfades_shape_what_plays() {
        let utility = |db: f32, wet: f32| {
            let mut b = daw_core::Builtin::new("Utility").unwrap();
            b.set(0, db);
            daw_core::FxSlot { wet, ..daw_core::FxSlot::builtin(b) }
        };
        let flat = Arc::new(Clip::from_planes("a.wav", 48_000, [vec![0.5; 480_000], vec![0.5; 480_000]]));
        let at = |p: &Project, frame: usize| {
            let (mut engine, mut proc) = Engine::offline(p, 48_000);
            engine.sync(p, |_| Some(flat.clone()));
            engine.play();
            run(&mut proc, 48_000)[frame * 2]
        };
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("a.wav", 0.0, 10.0));
        p.tracks.push(t);
        p.tracks[0].items[0].takes[0].fx.push(utility(-6.0206, 1.0));
        assert!((at(&p, 9_000) - 0.25).abs() < 1e-3, "the take's effect halves it");
        p.tracks[0].fx.push(utility(-6.0206, 1.0));
        assert!((at(&p, 9_000) - 0.125).abs() < 1e-3, "then the track's halves it again");
        p.tracks[0].fx[0].wet = 0.5;
        assert!((at(&p, 9_000) - 0.25 * 0.75).abs() < 1e-3, "half wet is half each");
        p.tracks[0].fx.clear();
        p.tracks[0].items[0].takes[0].fx.clear();
        p.tracks[0].items[0].position = 0.25;
        p.tracks[0].play_offset = -0.125;
        assert!(at(&p, 200 * 48).abs() > 0.4 && at(&p, 100 * 48).abs() < 1e-4, "it starts an eighth of a second early");
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("a.wav", 0.0, 0.5));
        t.items.push(daw_core::Item::audio("a.wav", 0.25, 0.5));
        p.tracks.push(t);
        assert!((at(&p, 18_000) - 0.5 * std::f32::consts::SQRT_2).abs() < 0.02, "crossfaded, equal power across the overlap");
        p.auto_crossfade = false;
        assert!((at(&p, 18_000) - 1.0).abs() < 0.02, "without, the two play over each other");
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        let mut a = daw_core::Item::audio("a.wav", 0.0, 1.0);
        a.takes[0].fx.push(utility(-6.0206, 1.0));
        let mut b = daw_core::Item::audio("a.wav", 0.4, 0.2);
        b.lane = 1;
        t.items = vec![a, b];
        t.fixed_lanes = Some(daw_core::project::FixedLanes { mask: true, ..daw_core::project::FixedLanes::new(2) });
        p.tracks.push(t);
        p.assign_item_ids();
        assert!((at(&p, 9_600) - 0.25).abs() < 1e-3 && (at(&p, 24_000) - 0.5).abs() < 1e-3, "a masked item's take effects play only where it's heard");
        let i = &mut p.tracks[0].items[0];
        i.preserve_pitch = false;
        i.set_rate(0.5);
        assert!((at(&p, 9_600) - 0.25).abs() < 0.01, "and through the live stretcher");
    }

    #[test]
    fn stems_in_one_pass_are_each_track_as_it_leaves_and_line_up() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut folder = p.new_track();
        folder.volume_db = -12.0;
        let mut a = p.new_track();
        a.parent = Some(folder.id);
        a.volume_db = -6.0;
        a.items.push(daw_core::Item::audio("dc.wav", 0.25, 1.0));
        let mut b = p.new_track();
        b.items.push(daw_core::Item::audio("click.wav", 0.0, 1.0));
        b.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        let ids = [folder.id, a.id, b.id];
        p.tracks.extend([folder, a, b]);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 48_000], vec![0.25; 48_000]]));
        let mut click = vec![0.0; 48_000];
        click[24_000] = 0.1;
        let click = Arc::new(Clip::from_planes("click.wav", 48_000, [click.clone(), click]));
        let clips = |path: &Path| Some(if path == Path::new("dc.wav") { dc.clone() } else { click.clone() });
        let stems = render_stems(&p, 48_000, &daw_host::Catalog::default(), clips, (0.0, 1.0), 0.0, &ids, |_| {});
        assert_eq!(stems.len(), 3);
        assert!(stems.iter().all(|s| s.len() == 96_000));
        let g = |db: f32| daw_core::mix::db_to_gain(db) * 0.25;
        assert!(stems[1][2 * 11_990].abs() < 1e-6 && stems[1][2 * 12_010] > 0.0 && (stems[1][2 * 30_000] - g(-6.0)).abs() < 1e-4, "a track leaves at its own fader, before its folder's");
        assert!((stems[0][2 * 30_000] - g(-18.0)).abs() < 1e-4, "a folder carries its children through its own fader");
        let peak = (0..48_000).max_by(|&x, &y| stems[2][2 * x].abs().total_cmp(&stems[2][2 * y].abs())).unwrap();
        assert_eq!(peak, 24_000, "a plugin's latency is taken off its stem");
        assert!(stems[0][2 * 24_000].abs() < 0.3, "no other track leaks in");
    }

    #[test]
    fn cab_impulse_arriving_during_playback_reaches_the_running_chain() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Saturation").unwrap()));
        p.tracks.push(t);
        check_late_cab(p, None);
    }

    #[test]
    #[ignore = "requires Hiron and the local VST catalog"]
    fn hiron_live_pro_q() {
        let path = std::env::var_os("DAW_QA_RPP").unwrap();
        let mut p = daw_core::file::open(Path::new(&path)).unwrap();
        let bus = p.tracks.iter().position(|t| t.name.trim() == "GUT -8.70").unwrap();
        p.metronome = false;
        p.looping = false;
        for t in &mut p.tracks {
            t.items.clear();
        }
        p.tracks[bus].items.push(daw_core::Item::audio("probe.wav", 0.0, 10.0));
        let tone: Vec<_> = (0..480_000).map(|i| 0.05 * ((i % 48) as f32 * std::f32::consts::TAU / 48.0).sin()).collect();
        let clip = Arc::new(Clip::from_planes("probe.wav", 48_000, [tone.clone(), tone]));
        let source = |path: &Path| (path == Path::new("probe.wav")).then(|| clip.clone());
        let (mut engine, mut proc) = live_test_engine(&p);
        let catalog = std::env::var_os("DAW_QA_CATALOG").unwrap();
        engine.set_catalog(daw_host::Catalog::load(Path::new(&catalog)));
        engine.sync(&p, source);
        engine.play();
        let mut audio = [0.0; 256];
        for _ in 0..375 { proc.process(&mut audio, 2); engine.poll(); }
        let mut worst = 1.0f32;
        let mut tested = 0;
        for k in [0, 4, 5] {
            let key = p.tracks[bus].fx[k].plugin.as_ref().unwrap().instance;
            eprintln!("GUT slot {k}: {:?} error {:?}", engine.plugin(key).map(|p| p.latency()), engine.plugin_error(key));
            if engine.plugin_ref(key).is_none() { continue; }
            tested += 1;
            for bypass in [true, false] {
                let peak = |a: &[f32]| a.iter().map(|x| x.abs()).fold(0.0, f32::max);
                let before = peak(&audio);
                p.tracks[bus].fx[k].bypass = bypass;
                engine.sync(&p, source);
                let mut min = before;
                let mut first = None;
                let mut quiet = 0;
                for n in 0..150 {
                    assert_no_alloc::assert_no_alloc(|| proc.process(&mut audio, 2));
                    engine.poll();
                    min = min.min(peak(&audio));
                    if peak(&audio) < before * 0.05 {
                        first.get_or_insert(n);
                        quiet += 1;
                    }
                }
                let after = peak(&audio);
                eprintln!("slot {k} bypass {bypass}: latency {}, before {before}, min {min}, after {after}, quiet {quiet} blocks from {first:?}", engine.latency());
                assert!(before.min(after) > 0.00001);
                worst = worst.min(min / before.min(after));
            }
        }
        assert!(tested >= 2);
        assert!(worst > 0.1, "quietest relative peak {worst}");
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP and DAW_QA_CATALOG"]
    fn hiron_cab_during_playback() {
        let path = std::env::var_os("DAW_QA_RPP").unwrap();
        let mut p = daw_core::file::open(std::path::Path::new(&path)).unwrap();
        let bus = p.tracks.iter().find(|t| t.name.trim() == "GUT -8.70").unwrap().id;
        p.tracks.retain(|t| t.id == bus || t.parent == Some(bus));
        assert_eq!(p.tracks.len(), 3);
        assert_eq!(p.tracks[0].fx.len(), 7);
        p.tracks[0].parent = None;
        p.master = Default::default();
        let catalog = std::env::var_os("DAW_QA_CATALOG").unwrap();
        check_late_cab(p, Some(daw_host::Catalog::load(std::path::Path::new(&catalog))));
    }

    fn check_late_cab(mut p: Project, catalog: Option<daw_host::Catalog>) {
        p.metronome = false;
        // Repeat the same second on both sides of the impulse change.
        let first = usize::from(p.tracks.len() > 1);
        let tone: Vec<_> = if catalog.is_some() {
            let item = &p.tracks[first].items[0];
            let source = daw_media::decode(item.audio_path().unwrap(), 48_000).unwrap();
            let start = (item.offset * 48_000.0) as usize;
            (0..480_000).map(|i| source.frame(start + i % 48_000).unwrap()[0]).collect()
        } else {
            (0..480_000).map(|i| 0.1 * ((i % 48) as f32 * std::f32::consts::TAU / 48.0).sin()).collect()
        };
        for t in &mut p.tracks[first..] {
            t.items = vec![daw_core::Item::audio("probe.wav", 0.0, 10.0)];
        }
        let clip = Arc::new(Clip::from_planes("probe.wav", 48_000, [tone.clone(), tone]));
        let dry = |path: &std::path::Path| (path == std::path::Path::new("probe.wav")).then(|| clip.clone());
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        if let Some(c) = catalog {
            engine.set_catalog(c);
        }
        engine.sync(&p, dry);
        eprintln!("Unavailable plug-ins: {}", engine.failed_plugin_count());
        engine.play();
        run(&mut proc, 48_000);
        let mut cab = daw_core::FxSlot::builtin(daw_core::Builtin::new("Cab").unwrap());
        let path = std::path::Path::new("test-cab.wav");
        cab.impulse = Some(path.to_path_buf());
        p.tracks[0].fx.push(cab);
        engine.sync(&p, dry);
        let before = run(&mut proc, 48_000);
        let builds = engine.builds();
        let taps = vec![0.75, 0.25, -0.5];
        let ir = Arc::new(Clip::from_planes(path, 48_000, [taps.clone(), taps]));
        let loaded = |key: &std::path::Path| dry(key).or_else(|| (key == path).then(|| ir.clone()));
        engine.sync(&p, loaded);
        let after = run(&mut proc, 48_000);
        engine.sync(&p, loaded);
        assert_eq!(engine.builds(), builds + 1);
        assert!(proc.transport().0);
        assert!(after[90000..].iter().any(|x| x.abs() > 1e-5));
        assert!(after[90000..].iter().zip(&before[90000..]).any(|(a, b)| (a - b).abs() > 1e-5));
        engine.pause();
        let mut out = [1.0; 512];
        for _ in 0..562 {
            proc.process(&mut out, 2);
        }
        engine.performance();
        out.fill(1.0);
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        assert!(out.iter().all(|&v| v == 0.0));
        assert!(engine.performance().tracks.iter().all(|t| t.cpu == 0.0));
        engine.play();
        assert!(run(&mut proc, 48_000)[90000..].iter().any(|x| x.abs() > 1e-5));
    }

    #[test]
    fn a_mix_change_reaches_the_running_graph_without_building_it_again() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Saturation").unwrap()));
        p.tracks.push(t);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let level = |proc: &mut Processor| run(proc, 4_800)[9_000];
        let full = level(&mut proc);
        p.tracks[0].volume_db = -6.0;
        engine.sync(&p, |_| Some(dc.clone()));
        let quieter = level(&mut proc);
        assert!((quieter / full - daw_core::mix::db_to_gain(-6.0)).abs() < 1e-3, "{quieter} against {full}");
        if let Some(daw_core::Builtin::Saturation(s)) = p.tracks[0].fx[0].builtin.as_mut() {
            s.output_db = -6.0;
        }
        engine.sync(&p, |_| Some(dc.clone()));
        let both = level(&mut proc);
        assert!((both / quieter - daw_core::mix::db_to_gain(-6.0)).abs() < 1e-3, "{both} against {quieter}");
        p.tracks[0].solo = true;
        p.tracks[0].mute = true;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(level(&mut proc), 0.0);
        assert_eq!(engine.builds(), 1, "only the first sync built the graph");
        p.tracks[0].items[0].gain_db = -3.0;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(engine.builds(), 1, "item gain changes in place");
        p.tracks[0].items[0].position = 0.25;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(engine.builds(), 2, "moving an item rebuilds the graph");
        engine.sync(&p, |_| None);
        assert_eq!(engine.builds(), 3, "so does a clip going missing");
    }

    #[test]
    #[ignore = "subprocess for profile_live_project"]
    fn profile_plugin_worker() {
        if std::env::args().any(|a| a == "tests::profile_plugin_worker") {
            std::process::exit(daw_host::sandbox::serve());
        }
    }

    fn use_test_plugin_worker() {
        daw_host::sandbox::set_launcher(|| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["tests::profile_plugin_worker", "--exact", "--ignored", "--nocapture", "--test-threads=1"]);
            child
        });
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP, DAW_QA_CATALOG and installed plugins"]
    fn stop_render_during_plugin_startup_and_restart() {
        use_test_plugin_worker();
        let p = daw_core::file::open(Path::new(&std::env::var_os("DAW_QA_RPP").unwrap())).unwrap();
        let catalog = daw_host::Catalog::load(Path::new(&std::env::var_os("DAW_QA_CATALOG").unwrap()));
        let mut clips = std::collections::HashMap::new();
        let rate = 44_100;
        for file in p.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.source_key()) {
            clips.entry(file.clone()).or_insert_with(|| daw_media::decode(&file, rate).ok().map(Arc::new));
        }
        let source = |path: &Path| clips.get(path).cloned().flatten();
        let checks = std::cell::Cell::new(0);
        let early = render_interruptible(&p, rate, &catalog, source, (0., p.end()), 0., (&[], false), || {
            checks.set(checks.get() + 1);
            checks.get() >= 12
        }, |_| -> bool { panic!("Reached audio processing despite canceling during startup") });
        assert!(early.is_none());
        eprintln!("Stopped during startup after {} checks", checks.get());
        let mut progress = 0.;
        let partial = render_interruptible(&p, rate, &catalog, source, (60., 62.), 0., (&[], false), || false, |c| {
            progress = c.done;
            c.done < 0.5
        });
        assert!(partial.is_none() && progress >= 0.5);
        eprintln!("Stopped during processing at {progress}");
        let audio = render_range(&p, rate, &catalog, source, (60., 61.), 0., |_| {});
        assert_eq!(audio.len(), 88200);
        assert!(peak(&audio) > 0.0001);
        #[cfg(windows)]
        daw_host::shutdown_vst3();
    }

    #[test]
    #[ignore = "requires DAW_QA_RPP, DAW_QA_CATALOG and installed plugins"]
    fn profile_live_project() {
        use std::time::{Duration, Instant};
        use_test_plugin_worker();
        let mut p = daw_core::file::open(Path::new(&std::env::var_os("DAW_QA_RPP").unwrap())).unwrap();
        p.looping = false;
        let monitor = std::env::var("DAW_QA_MONITOR").ok();
        let mut bypassed = Vec::new();
        if let Ok(names) = std::env::var("DAW_QA_BYPASS_FX") {
            for name in names.split('|').map(str::trim) {
                if name.eq_ignore_ascii_case("master") {
                    p.master.fx_bypass = true;
                    bypassed.push(None);
                } else {
                    let mut matches = p.tracks.iter_mut().filter(|t| t.name.trim() == name);
                    let track = matches.next().expect("unknown bypass track");
                    assert!(matches.next().is_none(), "ambiguous bypass track {name}");
                    track.fx_bypass = true;
                    bypassed.push(Some(track.id));
                }
                eprintln!("Benchmark bypass: {name}");
            }
        }
        if let Some(name) = &monitor {
            let track = p.tracks.iter_mut().find(|t| t.name.trim() == name).expect("unknown monitoring track");
            track.armed = true;
            track.monitor = true;
            track.input = daw_core::Input::Audio { channel: 0, stereo: false };
            eprintln!("Simulating instrument input on {name}");
        }
        let rate = 44_100;
        let info = DeviceInfo { host: "Live test".into(), name: String::new(), sample_rate: rate, channels: 2, error: None, note: None, input: None, input_error: None };
        let Parts { mut engine, mut processor, .. } = parts(&p, info);
        let catalog = std::env::var_os("DAW_QA_CATALOG").unwrap();
        engine.set_catalog(daw_host::Catalog::load(Path::new(&catalog)));
        let mut clips = std::collections::HashMap::new();
        for file in p.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.source_key()) {
            clips.entry(file.clone()).or_insert_with(|| {
                let c = daw_media::decode(&file, rate).map_err(|err| eprintln!("Media {file:?}: {err:?}")).ok()?;
                c.ensure(0..c.frames()).unwrap();
                Some(Arc::new(c))
            });
        }
        eprintln!("{} media sources, {} tracks", clips.len(), p.tracks.len());
        let opened = Instant::now();
        engine.stage_project_plugins(true);
        engine.sync(&p, |path| clips.get(path).cloned().flatten());
        let mut longest = Duration::ZERO;
        let mut calls = 0;
        while engine.plugins_left() > 0 {
            let before = Instant::now();
            if engine.prepare_project_plugins() {
                engine.sync(&p, |path| clips.get(path).cloned().flatten());
            }
            longest = longest.max(before.elapsed());
            calls += 1;
            processor.process(&mut [0.; 256], 2);
            std::thread::sleep(Duration::from_millis(8));
        }
        eprintln!("Plugin startup {:?}, {calls} polls, longest {longest:?}",opened.elapsed());
        for _ in 0..250 {
            engine.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("{} loaded, {} failed, latency {} frames", engine.plugins.len(), engine.failed_plugin_count(), engine.latency());
        for slot in p.tracks.iter().flat_map(|t| &t.fx).chain(&p.master.fx) {
            if let Some(key) = slot.plugin.as_ref().map(|x| x.instance)
                && let Some(err) = engine.plugin_error(key) { eprintln!("{}: {err}", slot.name); }
        }
        let start = std::env::var("DAW_QA_START").ok().and_then(|s| s.parse().ok()).unwrap_or(238.8849);
        engine.play();
        let compare = monitor.is_some() && std::env::var_os("DAW_QA_EARLY").is_some();
        let plan = if compare { processor.profile_early(None) } else { None };
        let sizes = [128, 256, 512, 1024];
        let repeats = if compare { 4 } else { 1 };
        for (trial, frames) in sizes.into_iter().flat_map(|n| std::iter::repeat_n(n, repeats)).enumerate() {
            if compare {
                let enabled = matches!(trial % 4, 1 | 2);
                let selected = plan.expect("no early folder");
                processor.profile_early(enabled.then_some(selected));
                eprintln!("Early inserts {enabled}: {selected:?}");
            }
            engine.seek(start);
            let input: Vec<f32> = (0..frames).map(|i| (std::f32::consts::TAU * i as f32 / frames as f32).sin() * 0.02).collect();
            if monitor.is_some() { assert!(!processor.can_anticipate()); }
            let mut audio = vec![0.0; 2 * frames];
            let budget = frames as f64 / rate as f64;
            let mut times = Vec::new();
            let mut loud = 0.0f32;
            let mut next = Instant::now();
            let warm = rate as usize / frames;
            for i in 0..warm*6 {
                if monitor.is_some() { engine.offline_input(&input, 1, None); }
                let before = Instant::now();
                processor.process(&mut audio, 2);
                let elapsed = before.elapsed().as_secs_f64();
                if i >= warm {
                    times.push(elapsed / budget);
                    loud = loud.max(peak(&audio));
                }
                if i == warm - 1 { engine.performance(); }
                if i % 8 == 0 { engine.poll(); }
                next += Duration::from_secs_f64(budget);
                if next > Instant::now() { std::thread::sleep(next.saturating_duration_since(Instant::now())); }
            }
            times.sort_by(f64::total_cmp);
            let mut perf = engine.performance();
            for &id in &bypassed {
                let t = perf.tracks.iter().find(|t| t.track == id).expect("missing benchmark track");
                assert!(t.fx.iter().all(|fx| fx.cpu == 0.0), "bypassed inserts ran on {id:?}");
            }
            if !bypassed.is_empty() && let Some(name) = &monitor {
                let id = p.tracks.iter().find(|t| t.name.trim() == name).unwrap().id;
                let t = perf.tracks.iter().find(|t| t.track == Some(id)).unwrap();
                assert!(t.fx.iter().any(|fx| fx.cpu > 0.0), "monitoring chain inactive");
            }
            eprintln!("frames {frames}, threads {}, peak {loud:.3}, budget {:.2}ms, p50 {:.1}%, p95 {:.1}%, p99 {:.1}%, over {}/{}", perf.threads, budget*1000.0, times[times.len()/2]*100.0, times[times.len()*95/100]*100.0, times[times.len()*99/100]*100.0, times.iter().filter(|&&t| t > 1.0).count(), times.len());
            if monitor.is_some() {
                assert!(loud.is_finite() && loud > 1e-5);
            }
            perf.tracks.sort_by(|a,b| b.cpu.total_cmp(&a.cpu));
            for t in perf.tracks.iter().take(12) {
                let name = t.track.and_then(|id| p.track(id)).map_or("Master", |t| t.name.as_str());
                let chain = p.chain_of(t.track).unwrap_or_default();
                let fx: Vec<_> = t.fx.iter().filter_map(|f| Some(format!("{} {:.1}%",chain.get(f.slot)?.name,f.cpu*100.0))).collect();
                eprintln!("{name}: {:.1}% {fx:?}", t.cpu*100.0);
            }
        }
        if monitor.is_some() {
            assert_eq!(engine.input_channels(), 1);
            if compare { processor.profile_early(plan); }
            processor.log_routing_levels(&p);
            // Let inactive chains sleep while monitoring stays live. Measure
            // the first scheduling window separately from steady playback.
            let mut audio = [0.0; 1024];
            let input: [f32; 512] = std::array::from_fn(|i| (std::f32::consts::TAU * i as f32 / 512.0).sin() * 0.02);
            let budget = Duration::from_secs_f64(512.0 / rate as f64);
            for trial in 1..=3 {
                engine.pause();
                let mut next = Instant::now();
                for i in 0..896 {
                    engine.offline_input(&input, 1, None);
                    processor.process(&mut audio, 2);
                    if i % 8 == 0 { engine.poll(); }
                    next += budget;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
                engine.play();
                let mut times = [Duration::ZERO; 64];
                for elapsed in &mut times {
                    engine.offline_input(&input, 1, None);
                    let before = Instant::now();
                    processor.process(&mut audio, 2);
                    *elapsed = before.elapsed();
                    assert!(audio.iter().all(|v| v.is_finite()));
                    next += budget;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
                times.sort_unstable();
                eprintln!("Resume {trial} at 512 frames, p50 {:?}, p95 {:?}, over {}/64", times[32], times[60], times.iter().filter(|&&t| t > budget).count());
            }
            engine.pause();
            drop(processor);
            drop(engine);
            #[cfg(windows)]
            daw_host::shutdown_vst3();
            return;
        }
        let mut block = [0.0; 1024];
        for phase in ["playing", "tail", "settled", "resumed"] {
            match phase {
                "tail" => engine.pause(),
                "resumed" => engine.play(),
                _ => {}
            }
            engine.performance();
            let mut high = 0.0_f32;
            let mut spent = Duration::ZERO;
            let deadline = Instant::now();
            let seconds = if phase == "tail" { 8 } else { 2 };
            let count = seconds * rate as usize / 512;
            for i in 0..count {
                let before = Instant::now();
                processor.process(&mut block, 2);
                spent += before.elapsed();
                assert!(block.iter().all(|x| x.is_finite()));
                high = high.max(peak(&block));
                if i % 8 == 0 { engine.poll(); }
                let until = deadline + Duration::from_secs_f64(((i+1)*512) as f64 / rate as f64);
                std::thread::sleep(until.saturating_duration_since(Instant::now()));
            }
            let perf = engine.performance();
            let active = perf.tracks.iter().filter(|t| t.track.is_some() && t.fx.iter().any(|f| f.cpu > 0.)).count();
            eprintln!("{phase}: {:.2}% DSP budget, {active} tracks with active FX, peak {high:.6}, {} late reads", spent.as_secs_f64()*100./seconds as f64,perf.late);
            if phase == "settled" {
                for t in &perf.tracks {
                    if let Some(track) = t.track.and_then(|id| p.track(id)) && t.fx.iter().any(|f| f.cpu > 0.) {
                        eprintln!("Still active: {} {:.2}%",track.name,t.cpu*100.);
                    }
                }
            }
            if matches!(phase,"playing"|"resumed") { assert!(high > 1e-5); }
        }
        engine.pause();
        processor.process(&mut [0.0; 256], 2);
        let slot = driver::processor_slot(processor);
        let lead = (rate as usize / 20).next_multiple_of(256);
        let (reader, thread) = driver::ahead(&slot, &engine.shared, 2, rate, lead, true).unwrap();
        let mut feeder = driver::Feeder::new(slot, engine.shared.clone(), 2, rate, Some(reader));
        let mut callback = [0.0f32; 256];
        feeder.fill(&mut callback, 0, 0);
        std::thread::sleep(Duration::from_millis(100));
        engine.seek(start);
        engine.play();
        let tick = Duration::from_secs_f64(128.0 / rate as f64);
        let began = Instant::now();
        let mut late = 0;
        let mut loud = 0.0f32;
        for i in 0..4000 {
            std::thread::sleep((began + tick * i).saturating_duration_since(Instant::now()));
            feeder.fill(&mut callback, 0, 0);
            if i == 344 { late = engine.shared.starved.load(Ordering::Relaxed); }
            loud = loud.max(peak(&callback));
            if i % 8 == 0 { engine.poll(); }
        }
        eprintln!("128 frame callback: direct {}, peak {loud:.3}, startup underruns {late}, sustained underruns {}", feeder.direct(), engine.shared.starved.load(Ordering::Relaxed) - late);
        engine.shared.stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        drop(feeder);
        drop(engine);
        #[cfg(windows)]
        daw_host::shutdown_vst3();
    }

    fn live_test_engine(p: &Project) -> (Engine, Processor) {
        let info = DeviceInfo { host: "Live test".into(), name: String::new(), sample_rate: 48_000, channels: 2, error: None, note: None, input: None, input_error: None };
        let Parts { engine, processor, .. } = parts(p, info);
        (engine, processor)
    }

    #[test]
    #[ignore = "requires DAW_QA_CATALOG with a licensed Pro-L 2 VST3"]
    fn live_edits_with_hosted_limiter() {
        let path = std::env::var_os("DAW_QA_CATALOG").unwrap();
        let catalog = daw_host::Catalog::load(Path::new(&path));
        let info = catalog.plugins.iter().find(|p| p.format == daw_host::Format::Vst3 && p.name == "Pro-L 2").unwrap();
        let limiter = daw_core::FxSlot::plugin(&info.name, info.format, info.reference());
        let mut p = with_item(0.0, 0.0, 4.0);
        let (mut engine, mut proc) = live_test_engine(&p);
        engine.set_catalog(catalog);
        let tone: Vec<_> = (0..192_000).map(|i| 0.05 * ((i % 48) as f32 * std::f32::consts::TAU / 48.0).sin()).collect();
        let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [tone.clone(), tone]));
        engine.sync(&p, |_| Some(source.clone()));
        engine.play();
        run(&mut proc, 24_000);
        for op in ["insert", "prepend", "bypass", "enable", "remove"] {
            let chain = &mut p.tracks[0].fx;
            match op {
                "insert" => chain.push(limiter.clone()),
                "prepend" => chain.insert(0, utility(0.0)),
                "remove" => { chain.pop(); }
                _ => chain[1].bypass = op == "bypass",
            }
            daw_core::FxSlot::number(chain);
            engine.sync(&p, |_| Some(source.clone()));
            assert_eq!(engine.failed_plugin_count(), 0);
            if op == "insert" { assert!(engine.latency() > 0); }
            let mut quietest = f32::INFINITY;
            for _ in 0..256 {
                let mut audio = [0.0; 128];
                assert_no_alloc::assert_no_alloc(|| proc.process(&mut audio, 2));
                assert!(audio.iter().all(|x| x.is_finite()));
                quietest = quietest.min(audio.iter().map(|x| x.abs()).fold(0.0, f32::max));
                engine.poll();
            }
            eprintln!("{op}: latency {} frames, quietest block peak {quietest}", engine.latency());
            assert!(quietest > 0.01, "{op}");
        }
    }

    #[test]
    fn live_edits_keep_delayed_audio_on_the_edited_and_parallel_tracks() {
        for parallel in [false, true] {
            let mut p = with_item(0.0, 0.0, 1.0);
            let mut look = daw_core::Builtin::new("Limiter").unwrap();
            if let daw_core::Builtin::Limiter(l) = &mut look { l.lookahead_ms = 8.0; }
            if parallel {
                let silent = p.new_track();
                p.tracks.push(silent);
            }
            let k = usize::from(parallel);
            p.tracks[k].fx.push(daw_core::FxSlot::builtin(look));
            daw_core::FxSlot::number(&mut p.tracks[k].fx);
            let source = clip(48_000, 0.1);
            let (mut engine, mut proc) = live_test_engine(&p);
            engine.sync(&p, |_| Some(source.clone()));
            assert!(engine.latency() > 128);
            engine.play();
            let before = *run(&mut proc, 4096).last().unwrap();
            assert!(before > 0.01);
            for op in ["insert", "bypass", "enable", "remove", "bypass limiter", "enable limiter"] {
                let chain = &mut p.tracks[k].fx;
                match op {
                    "insert" => chain.insert(0, utility(0.0)),
                    "remove" => { chain.remove(0); }
                    _ => chain[0].bypass = op.starts_with("bypass"),
                }
                daw_core::FxSlot::number(chain);
                engine.sync(&p, |_| Some(source.clone()));
                let mut audio = [0.0; 2048];
                for block in audio.chunks_mut(64) {
                    assert_no_alloc::assert_no_alloc(|| proc.process(block, 2));
                }
                let min = audio.iter().copied().fold(f32::INFINITY, f32::min);
                assert!(min > before * 0.85, "{op}, parallel={parallel}: {min} vs {before}");
            }
        }
    }

    #[test]
    fn native_inserts_moves_and_removals_keep_the_running_graph() {
        let mut p = Project::default();
        let t = p.new_track();
        p.tracks.push(t);
        let (mut engine, mut processor) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        for step in 0..5 {
            let chain = &mut p.tracks[0].fx;
            match step {
                0 | 1 => chain.push(daw_core::FxSlot::builtin(daw_core::Builtin::new(if step == 0 { "EQ" } else { "Compressor" }).unwrap())),
                2 => chain.swap(0, 1),
                _ => { chain.pop(); }
            }
            daw_core::FxSlot::number(chain);
            engine.sync(&p, |_| None);
            assert_no_alloc::assert_no_alloc(|| processor.process(&mut [0.0; 128], 2));
            assert_eq!(engine.performance().tracks[0].fx.len(), p.tracks[0].fx.len());
            assert_eq!(engine.builds(), 1);
        }
    }

    #[test]
    fn traversing_nested_chains_needs_no_heap_stack() {
        let eq = || daw_core::FxSlot::builtin(daw_core::Builtin::new("EQ").unwrap());
        let fx = [daw_core::FxSlot::container(vec![eq(), daw_core::FxSlot::container(vec![eq()])]), eq()];
        assert_no_alloc::assert_no_alloc(|| {
            assert_eq!(daw_core::container::walk(&fx).count(), 5);
        });
    }

    #[test]
    fn isolated_gain_updates_the_correct_region_and_combined_edits_rebuild() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 2.0, 1.0));
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 1.0));
        p.tracks.push(t);
        p.assign_item_ids();
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 48_000], vec![0.25; 48_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let before = run(&mut proc, 4800)[9000];
        p.tracks[0].items[1].gain_db = -6.0;
        engine.sync(&p, |_| Some(dc.clone()));
        let mut audio = [0.0; 9600];
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut audio, 2));
        assert!((audio[9000] / before - daw_core::mix::db_to_gain(-6.0)).abs() < 1e-4);
        assert_eq!(engine.builds(), 1);
        p.tracks[0].items[1].gain_db = -3.0;
        p.tracks[0].items[1].position = 0.8;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(engine.builds(), 2);
        assert_eq!(run(&mut proc, 4800)[9000], 0.0);
    }

    #[test]
    fn a_takes_volume_pan_and_polarity_play_on_top_of_the_items() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        p.tracks.push(t);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.play();
        let mut level = |p: &Project| {
            engine.sync(p, |_| Some(dc.clone()));
            let out = run(&mut proc, 4_800);
            [out[9_000], out[9_001]]
        };
        let full = level(&p);
        fn take(p: &mut Project) -> &mut daw_core::Take {
            &mut p.tracks[0].items[0].takes[0]
        }
        take(&mut p).gain_db = -6.0;
        take(&mut p).polarity = true;
        let flipped = level(&p);
        assert!((flipped[0] / full[0] + daw_core::mix::db_to_gain(-6.0)).abs() < 1e-3, "{flipped:?} against {full:?}");
        take(&mut p).polarity = false;
        take(&mut p).gain_db = 0.0;
        take(&mut p).balance = -1.0;
        let left = level(&p);
        assert!(left[1].abs() < 1e-4 && left[0] > full[0], "panned hard left: {left:?}");
    }

    #[test]
    fn a_soloed_bus_hears_what_sends_to_it_and_not_the_senders_themselves() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut a = p.new_track();
        let bus = p.new_track();
        a.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        a.sends.push(daw_core::TrackSend::new(bus.id));
        p.tracks.extend([a, bus]);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let level = |proc: &mut Processor| run(proc, 4_800)[9_000];
        assert!((level(&mut proc) - 0.5).abs() < 1e-4, "dry and through the bus");
        p.tracks[1].solo = true;
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) - 0.25).abs() < 1e-4, "only through the bus");
        p.tracks[1].solo_plain = true;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(level(&mut proc), 0.0, "plain solo leaves out what sends to it");
        p.tracks[1].solo_plain = false;
        p.tracks[1].solo = false;
        p.tracks[0].solo = true;
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) - 0.5).abs() < 1e-4, "soloing the sender keeps where it sends");
        assert_eq!(engine.builds(), 1, "solo stays on the light path");
    }

    #[test]
    fn a_vca_lead_scales_its_followers_without_moving_their_faders() {
        use daw_core::group::{Group, GroupId, Membership, Vca};
        let mut p = Project { metronome: false, ..Default::default() };
        let mut lead = p.new_track();
        let mut follower = p.new_track();
        let g = GroupId(p.alloc_id().0);
        p.groups.push(Group { id: g, name: "VCA".into(), color: daw_core::Rgb(0), on: true });
        lead.groups.push(Membership { vca: Some(Vca::Lead), ..Membership::new(g) });
        lead.volume_db = -6.0;
        follower.groups.push(Membership { vca: Some(Vca::Follow), ..Membership::new(g) });
        follower.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        p.tracks.extend([lead, follower]);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let level = |proc: &mut Processor| run(proc, 4_800)[9_000];
        let g6 = daw_core::mix::db_to_gain(-6.0) * 0.25;
        assert!((level(&mut proc) - g6).abs() < 1e-4);
        p.tracks[0].volume_db = -12.0;
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) - daw_core::mix::db_to_gain(-12.0) * 0.25).abs() < 1e-4);
        assert_eq!(engine.builds(), 1, "the lead's fader moves on the light path");
        assert_eq!(p.tracks[1].volume_db, 0.0);
        p.tracks[0].mute = true;
        engine.sync(&p, |_| Some(dc.clone()));
        assert_eq!(level(&mut proc), 0.0, "muting the lead mutes its followers");
        p.tracks[0].mute = false;
        p.tracks[0].automation.push(daw_core::Lane { target: daw_core::Target::Volume, curve: daw_core::Curve::new(vec![daw_core::Point::new(0.0, -20.0)]), off: false, items: Vec::new(), trim: false, normalized: false });
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) - daw_core::mix::db_to_gain(-20.0) * 0.25).abs() < 1e-4, "the lead's volume lane reaches its followers");
        p.groups[0].on = false;
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) - 0.25).abs() < 1e-4, "an off group scales nothing");
        p.groups[0].on = true;
        p.tracks[0].automation.clear();
        p.tracks[0].volume_db = -6.0;
        p.tracks[1].polarity = true;
        p.tracks[1].pan_mode = daw_core::strip::PanMode::Stereo;
        p.tracks[1].width = 0.0;
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) + g6).abs() < 1e-4, "a lead scales a follower's own pan mode and flipped polarity");
        p.tracks[1].automation.push(daw_core::Lane { target: daw_core::Target::Width, curve: daw_core::Curve::new(vec![daw_core::Point::new(0.0, 1.0)]), off: false, items: Vec::new(), trim: false, normalized: false });
        engine.sync(&p, |_| Some(dc.clone()));
        assert!((level(&mut proc) + g6).abs() < 1e-4, "and while the follower's lanes move it");
    }

    #[test]
    fn coloring_a_compressor_builds_the_graph_again_and_compensates_it() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
        p.tracks.push(t);
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        assert_eq!(engine.latency(), 0);
        if let Some(daw_core::Builtin::Compressor(c)) = p.tracks[0].fx[0].builtin.as_mut() {
            c.character = daw_core::fx::CompCharacter::Tube;
            c.oversampling = daw_core::fx::Oversampling::X4;
        }
        engine.sync(&p, |_| None);
        assert_eq!(engine.builds(), 2, "the oversampler isn't built on the audio thread");
        assert!(engine.latency() > 0, "and its delay is made up for");
    }

    #[test]
    fn a_synth_running_at_a_higher_quality_has_its_delay_made_up_for() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        p.tracks.push(t);
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        assert_eq!(engine.latency(), 0, "drafts run at the output rate");
        if let Some(daw_core::Instrument::Synthesizer(s)) = p.tracks[0].fx[0].instrument.as_mut() {
            s.quality = daw_core::synthesizer::Quality::High;
        }
        engine.sync(&p, |_| None);
        assert!(engine.latency() > 0, "going up and back down takes time, and it's made up for");
        assert_eq!(engine.builds(), 2, "a new quality builds the graph again");
    }

    #[test]
    fn an_oversampled_built_in_keeps_the_level_and_lines_up_with_the_timeline() {
        let rate = 48_000usize;
        let mut wave: Vec<f32> = (0..rate).map(|i| if i < rate / 2 { 0.25 * (i as f32 * 3000.0 * std::f32::consts::TAU / rate as f32).sin() } else { 0.0 }).collect();
        wave[rate * 3 / 4] = 0.8;
        let clip = Arc::new(Clip::from_planes("tone.wav", rate as u32, [wave.clone(), wave.clone()]));
        let mut gain = daw_core::Builtin::new("Utility").unwrap();
        if let daw_core::Builtin::Utility(u) = &mut gain {
            u.gain_db = -6.0;
        }
        for os in [daw_core::fx::Oversampling::Off, daw_core::fx::Oversampling::X2, daw_core::fx::Oversampling::X16] {
            let mut p = Project { metronome: false, ..Default::default() };
            let mut t = p.new_track();
            t.items.push(daw_core::Item::audio("tone.wav", 0.0, 1.0));
            t.fx.push(daw_core::FxSlot { oversample: os, ..daw_core::FxSlot::builtin(gain) });
            p.tracks.push(t);
            let (mut engine, mut proc) = Engine::offline(&p, rate as u32);
            engine.sync(&p, |_| Some(clip.clone()));
            let filters = if os.factor() > 1 { daw_dsp::oversample::Oversampler::new(os.factor()).latency() } else { 0 };
            assert_eq!(engine.latency(), filters, "{os:?}");
            engine.play();
            let mut out = vec![0.0f32; 512];
            for _ in 0..4 {
                assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
            }
            let left: Vec<f32> = render_range(&p, rate as u32, &Default::default(), |_| Some(clip.clone()), (0.0, 1.0), 0.0, |_| {}).into_iter().step_by(2).collect();
            let peak = (rate * 5 / 8..rate * 7 / 8).max_by(|&a, &b| left[a].abs().total_cmp(&left[b].abs())).unwrap();
            assert_eq!(peak, rate * 3 / 4, "{os:?}");
            let level = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
            let db = 20.0 * (level(&left[rate / 8..rate * 3 / 8]) / level(&wave[rate / 8..rate * 3 / 8])).log10();
            assert!((db + 6.0).abs() < 0.05, "{os:?}: {db}");
        }
    }

    /// A tone for half a second, then a click at three quarters, as both channels of a clip.
    fn tone_and_click(rate: usize) -> (Vec<f32>, Arc<Clip>) {
        let mut wave: Vec<f32> = (0..rate).map(|i| if i < rate / 2 { 0.25 * (i as f32 * 3000.0 * std::f32::consts::TAU / rate as f32).sin() } else { 0.0 }).collect();
        wave[rate * 3 / 4] = 0.8;
        let clip = Arc::new(Clip::from_planes("tone.wav", rate as u32, [wave.clone(), wave.clone()]));
        (wave, clip)
    }

    /// `p`'s delay, where its click lands, and the tone's level against the clip's in dB, the
    /// audio thread run first to see it doesn't allocate.
    fn heard(p: &Project, rate: usize) -> (usize, usize, f32) {
        let (wave, clip) = tone_and_click(rate);
        let (mut engine, mut proc) = Engine::offline(p, rate as u32);
        engine.sync(p, |_| Some(clip.clone()));
        engine.play();
        let mut out = vec![0.0f32; 512];
        for _ in 0..4 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        }
        let left: Vec<f32> = render_range(p, rate as u32, &Default::default(), |_| Some(clip.clone()), (0.0, 1.0), 0.0, |_| {}).into_iter().step_by(2).collect();
        let peak = (rate * 5 / 8..rate * 7 / 8).max_by(|&a, &b| left[a].abs().total_cmp(&left[b].abs())).unwrap();
        let level = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
        (engine.latency(), peak, 20.0 * (level(&left[rate / 8..rate * 3 / 8]) / level(&wave[rate / 8..rate * 3 / 8])).log10())
    }

    fn utility(db: f32) -> daw_core::FxSlot {
        let mut b = daw_core::Builtin::new("Utility").unwrap();
        b.set(0, db);
        daw_core::FxSlot::builtin(b)
    }

    #[test]
    fn a_whole_chain_or_container_goes_up_once_and_down_once_around_its_effects() {
        use daw_core::fx::Oversampling::{Off, X2, X4, X8};
        let rate = 48_000;
        let filters = |f: usize| daw_dsp::oversample::Oversampler::new(f).latency();
        let project = |chain: daw_core::fx::Oversampling, each: [(daw_core::fx::Oversampling, daw_core::fx::Oversampling); 3]| {
            let mut p = Project { metronome: false, ..Default::default() };
            let mut t = p.new_track();
            t.items.push(daw_core::Item::audio("tone.wav", 0.0, 1.0));
            t.fx = each.iter().map(|&(own, container)| daw_core::FxSlot { oversample: own, container_oversample: container, ..utility(-2.0) }).collect();
            t.fx_oversample = chain;
            p.tracks.push(t);
            p
        };
        let once = heard(&project(X4, [(Off, Off); 3]), rate);
        assert_eq!(once, (filters(4), rate * 3 / 4, once.2), "the chain goes up and down once, its delay made up for");
        assert!((once.2 + 6.0).abs() < 0.05, "every effect in it runs: {}", once.2);
        let contained = heard(&project(Off, [(Off, X4); 3]), rate);
        assert_eq!((contained.0, contained.1), (filters(4), rate * 3 / 4), "a container's the same");
        assert!((contained.2 + 6.0).abs() < 0.05);
        let each = heard(&project(Off, [(X4, Off); 3]), rate);
        assert_eq!((each.0, each.1), (3 * filters(4), rate * 3 / 4), "each effect on its own goes up and down three times");
        assert!((each.2 + 6.0).abs() < 0.05);
        let deeper = heard(&project(X2, [(Off, Off), (X8, Off), (Off, Off)]), rate);
        assert!(deeper.0 > filters(2) && deeper.0 < filters(2) + filters(8), "an effect asking more goes the rest of the way inside: {}", deeper.0);
        assert_eq!(deeper.1, rate * 3 / 4, "and its delay is still made up for");
        assert!((deeper.2 + 6.0).abs() < 0.05, "{}", deeper.2);
    }

    #[test]
    fn the_dry_part_of_a_mix_waits_for_a_latent_or_oversampled_stage() {
        use daw_core::fx::Oversampling::{Off, X4};
        let rate = 48_000;
        let mut look = daw_core::Builtin::new("Limiter").unwrap();
        if let daw_core::Builtin::Limiter(l) = &mut look {
            (l.ceiling_db, l.lookahead_ms) = (0.0, 2.1);
        }
        for (chain, own) in [(Off, Off), (Off, X4), (X4, Off)] {
            let project = |wet: f32| {
                let mut p = Project { metronome: false, ..Default::default() };
                let mut t = p.new_track();
                t.items.push(daw_core::Item::audio("tone.wav", 0.0, 1.0));
                t.fx = vec![daw_core::FxSlot { wet, oversample: own, ..daw_core::FxSlot::builtin(look) }, utility(0.0)];
                t.fx_oversample = chain;
                p.tracks.push(t);
                p
            };
            let (latency, _, full) = heard(&project(1.0), rate);
            assert!(latency > 50, "the limiter looks ahead: {latency}");
            let (_, peak, half) = heard(&project(0.5), rate);
            assert!((half - full).abs() < 0.1, "{chain:?} {own:?}: half wet keeps the level, not comb filtered: {half} against {full}");
            assert_eq!(peak, rate * 3 / 4, "{chain:?} {own:?}: dry and wet land together on the timeline");
        }
    }

    #[test]
    fn the_compared_track_or_effect_is_tapped_for_the_eq_and_nothing_else() {
        let note = daw_core::Note { start: 0.0, length: 8.0, pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut p = Project { metronome: false, ..Default::default() };
        for playing in [true, false] {
            let mut t = p.new_track();
            t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
            t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("EQ").unwrap()));
            if playing {
                t.items.push(daw_core::Item::midi(0.0, 8.0, vec![note]));
            }
            p.tracks.push(t);
        }
        let (mut engine, mut proc, mut other) = Engine::offline_compared(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        let mut tapped = |engine: &Engine, target| {
            engine.watch_other(target);
            while other.pop().is_ok() {}
            let out = run(&mut proc, 4_800);
            let got: Vec<f32> = std::iter::from_fn(|| other.pop().ok()).collect();
            (got, out)
        };
        let (got, _) = tapped(&engine, None);
        assert!(got.is_empty(), "nothing is compared");
        let (got, out) = tapped(&engine, Some((Some(0), None)));
        assert_eq!(got.len(), out.len(), "a block of the track's output");
        assert!((peak(&got) - peak(&out)).abs() < 1e-4 && peak(&got) > 0.05, "and it's that track's sound: {} against {}", peak(&got), peak(&out));
        let (got, _) = tapped(&engine, Some((Some(0), Some(1))));
        assert!(!got.is_empty() && peak(&got) > 0.05, "an effect's output");
        let (got, _) = tapped(&engine, Some((Some(1), None)));
        assert!(!got.is_empty() && peak(&got) == 0.0, "a silent track taps silence");
    }

    #[test]
    fn turning_a_synth_dial_changes_the_running_engine_without_building_the_graph() {
        let note = daw_core::Note { start: 0.0, length: 8.0, pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        t.items.push(daw_core::Item::midi(0.0, 8.0, vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        run(&mut proc, 4_800);
        let loud = peak(&run(&mut proc, 4_800));
        if let Some(daw_core::Instrument::Synthesizer(s)) = p.tracks[0].fx[0].instrument.as_mut() {
            s.gain_db -= 20.0;
        }
        engine.sync(&p, |_| None);
        assert_eq!(engine.builds(), 1, "only a value changed");
        run(&mut proc, 4_800);
        let quiet = peak(&run(&mut proc, 4_800));
        assert!(loud > 0.05 && (quiet / loud - 0.1).abs() < 0.03, "the running synth took the new gain: {loud} then {quiet}");
    }

    #[test]
    fn a_gate_keyed_from_a_muted_track_opens_on_its_sound() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut bass = p.new_track();
        bass.items.push(daw_core::Item::audio("bass.wav", 0.0, 10.0));
        p.tracks.push(bass);
        let mut kick = p.new_track();
        kick.items.push(daw_core::Item::audio("kick.wav", 0.0, 10.0));
        kick.mute = true;
        let kick_id = kick.id;
        p.tracks.push(kick);
        let mut gate = daw_core::FxSlot::builtin(daw_core::Builtin::new("Gate").unwrap());
        gate.sidechain = Some(kick_id);
        p.tracks[0].fx.push(gate);
        assert_eq!(p.process_order(), vec![1, 0], "the key is worked out first");
        let level = |kick: f32| {
            let bass = Arc::new(Clip::from_planes("bass.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
            let kick = Arc::new(Clip::from_planes("kick.wav", 48_000, [vec![kick; 480_000], vec![kick; 480_000]]));
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.sync(&p, |path| Some(if path.ends_with("kick.wav") { kick.clone() } else { bass.clone() }));
            engine.play();
            run(&mut proc, 9_600)[19_000]
        };
        assert!(level(0.0) < 1e-3, "a silent key keeps it shut");
        assert!(level(0.5) > 0.1, "the muted kick still opens it");
        let mut q = p.clone();
        daw_core::Edit::remove_track(&p, kick_id).apply(&mut q).unwrap();
        assert_eq!(q.tracks[0].fx[0].sidechain, None, "removing the key's track lets go of it");
    }

    #[test]
    fn a_follower_in_any_effect_hears_and_auditions_the_side_chain() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut bass = p.new_track();
        bass.items.push(daw_core::Item::audio("bass.wav", 0.0, 10.0));
        p.tracks.push(bass);
        let mut kick = p.new_track();
        kick.items.push(daw_core::Item::audio("kick.wav", 0.0, 10.0));
        kick.mute = true;
        let kick_id = kick.id;
        p.tracks.push(kick);
        let mut delay = daw_core::FxSlot::builtin(daw_core::Builtin::new("Delay").unwrap());
        delay.sidechain = Some(kick_id);
        delay.modulation.add(daw_core::modulation::SourceKind::Follower(daw_core::modulation::Follower { listen: daw_core::modulation::Listen::Key, audition: true, ..Default::default() }));
        p.tracks[0].fx.push(delay);
        let bass = Arc::new(Clip::from_planes("bass.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let kick = Arc::new(Clip::from_planes("kick.wav", 48_000, [vec![0.5; 480_000], vec![0.5; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |path| Some(if path.ends_with("kick.wav") { kick.clone() } else { bass.clone() }));
        engine.play();
        let out = run(&mut proc, 9_600)[19_000];
        assert!((out - 0.5).abs() < 0.05, "a delay plays the muted kick its follower listens to: {out}");
    }

    #[test]
    fn monitor_plugin_survives_graph_replacement_without_dirtying_the_project() {
        let dir = daw_core::scratch::path("monitor-plugin");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("monitor");
        std::fs::write(&path, "desc:Monitor test\n@sample\nspl0 = 0.25; spl1 = 0.125;\n").unwrap();
        let info = daw_host::describe(daw_host::Format::Js, &path).unwrap().remove(0);
        let slot = daw_core::FxSlot::plugin(&info.name, daw_core::PluginFormat::Js, info.reference());
        let key = slot.plugin.as_ref().unwrap().instance;
        let mut p = Project { metronome: false, ..Default::default() };
        p.monitor_fx.push(daw_core::MonitorFx { fx: vec![slot], ..Default::default() });
        let device = DeviceInfo { host: "Live test".into(), name: String::new(), sample_rate: 48_000, channels: 2,
            error: None, note: None, input: None, input_error: None };
        let Parts { mut engine, mut processor, .. } = parts(&p, device);
        engine.set_catalog(daw_host::Catalog { plugins: vec![info], ..Default::default() });
        engine.sync(&p, |_| None);
        engine.play();
        assert_eq!(&run(&mut processor, 4096)[8190..], &[0.25, 0.125]);
        let track = p.new_track();
        p.tracks.push(track);
        engine.sync(&p, |_| None);
        assert_eq!(&run(&mut processor, 4096)[8190..], &[0.25, 0.125]);
        engine.stale.insert(key);
        assert!(!engine.unsaved_plugins());
        assert!(!engine.capture(&mut p));
        assert!(engine.take_monitor_changed());
        assert!(!engine.stale.contains(&key));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn monitor_inserts_are_after_routing_and_leave_taps_and_offline_audio_clean() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 1.0));
        t.output = daw_core::Output { pairs: vec![daw_core::HwOut::new(1)] };
        p.tracks.push(t);
        p.master.outputs.push(daw_core::HwOut::new(1));
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 48_000], vec![0.25; 48_000]]));
        let clips = |_: &Path| Some(dc.clone());
        let info = DeviceInfo { host: "Live test".into(), name: String::new(), sample_rate: 48_000, channels: 4,
            error: None, note: None, input: None, input_error: None };
        let Parts { mut engine, mut processor, mut taps, .. } = parts(&p, info);
        let listen = |proc: &mut Processor| {
            let mut out = [0.0; 4 * 257];
            for _ in 0..12 {
                assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 4));
            }
            <[f32; 4]>::try_from(&out[out.len()-4..]).unwrap()
        };
        engine.sync(&p, clips);
        engine.play();
        let dry = listen(&mut processor);
        assert!(dry[0] > 0.01 && dry[2] > dry[0]);
        let utility = |gain_db| daw_core::FxSlot::builtin(daw_core::Builtin::Utility(daw_core::fx::Utility { gain_db, ..Default::default() }));
        p.monitor_fx = vec![daw_core::MonitorFx::default(); 2];
        p.monitor_fx[0].fx.push(utility(-6.0));
        p.monitor_fx[1].fx.extend([utility(-6.0), utility(-6.0)]);
        engine.sync(&p, clips);
        let wet = listen(&mut processor);
        for i in 0..4 {
            let gain = daw_core::mix::db_to_gain(if i < 2 { -6.0 } else { -12.0 });
            assert!((wet[i] - dry[i] * gain).abs() < 1e-5, "{dry:?} -> {wet:?}");
        }
        let mut last = 0.0;
        while let Ok(v) = taps.pop() { last = v; }
        assert_eq!(last, dry[1]);
        let builds = engine.builds;
        if let Some(daw_core::Builtin::Utility(u)) = &mut p.monitor_fx[0].fx[0].builtin {
            u.gain_db = -12.0;
        }
        engine.sync(&p, clips);
        let adjusted = listen(&mut processor);
        assert_eq!(engine.builds, builds);
        assert!((adjusted[0] - dry[0] * daw_core::mix::db_to_gain(-12.0)).abs() < 1e-5);
        assert_eq!(&adjusted[2..], &wet[2..]);
        p.monitor_fx[1].fx_bypass = true;
        engine.sync(&p, clips);
        let bypassed = listen(&mut processor);
        assert_eq!(bypassed, [adjusted[0], adjusted[1], dry[2], dry[3]]);
        p.monitor_fx[0].fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        engine.sync(&p, clips);
        assert_eq!(engine.latency(), 0);
        let (mut offline, mut proc) = Engine::offline(&p, 48_000);
        offline.sync(&p, clips);
        offline.play();
        assert_eq!(listen(&mut proc), dry);
    }

    #[test]
    fn a_track_sent_only_to_outputs_three_and_four_skips_its_folder_and_the_master() {
        let mut p = Project { metronome: false, ..Default::default() };
        let folder = p.new_track();
        let folder_id = folder.id;
        p.tracks.push(folder);
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        t.parent = Some(folder_id);
        t.output = daw_core::Output { pairs: vec![daw_core::HwOut::new(1)] };
        t.parent_send = false;
        p.tracks.push(t);
        p.master.volume_db = -60.0;
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let mut out = vec![0.0f32; 4 * 4_800];
        for _ in 0..3 {
            proc.process(&mut out, 4);
        }
        let frame = &out[4 * 4_000..4 * 4_001];
        assert_eq!(&frame[..2], &[0.0, 0.0], "nothing through the master");
        assert!((frame[2] - 0.25 * daw_core::mix::pan_gains(0.0)[0]).abs() < 1e-4, "{frame:?}");
        let mut stereo = vec![0.0f32; 2 * 4_800];
        proc.process(&mut stereo, 2);
        assert_eq!(peak(&stereo), 0.0, "a stereo device has no outputs 3 and 4");
    }

    #[test]
    fn a_take_envelope_shapes_its_item_and_stays_with_the_source() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        let mut item = daw_core::Item::audio("dc.wav", 1.0, 4.0);
        item.offset = 1.0;
        item.set_volume_envelope(Some(&daw_core::Curve::new(vec![daw_core::Point::new(1.0, 0.0), daw_core::Point::new(2.0, 0.0), daw_core::Point::new(2.0 + 1e-6, -6.0)])));
        assert_eq!(item.takes[0].volume.as_ref().unwrap().points[1].at, 2.0, "kept by seconds of the source");
        t.items.push(item);
        p.tracks.push(t);
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let out = run(&mut proc, 48_000 * 3);
        let at = |secs: f64| out[(secs * 48_000.0) as usize * 2];
        let pan = daw_core::mix::pan_gains(0.0)[0];
        assert!((at(1.5) - 0.25 * pan).abs() < 1e-3, "{}", at(1.5));
        assert!((at(2.5) / at(1.5) - daw_core::mix::db_to_gain(-6.0)).abs() < 1e-3, "{} {}", at(2.5), at(1.5));
    }

    #[test]
    fn the_master_plays_to_the_pairs_it_names_and_a_track_can_also_play_straight_out() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 10.0));
        t.output = daw_core::Output { pairs: vec![daw_core::HwOut::new(0)] };
        p.tracks.push(t);
        p.master.outputs = vec![daw_core::HwOut::new(1)];
        let dc = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 480_000], vec![0.25; 480_000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        let mut out = vec![0.0f32; 4 * 4_800];
        for _ in 0..3 {
            proc.process(&mut out, 4);
        }
        let frame = &out[4 * 4_000..4 * 4_001];
        let pan = daw_core::mix::pan_gains(0.0)[0];
        assert!((frame[0] - 0.25 * pan).abs() < 1e-4, "the track goes straight to outputs 1 and 2: {frame:?}");
        assert!((frame[2] - 0.25 * pan).abs() < 1e-4, "and through the master to 3 and 4: {frame:?}");
    }

    #[test]
    fn helper_threads_change_nothing_in_the_sound() {
        let mut p = Project { metronome: false, ..Default::default() };
        let bus = p.new_track();
        let (bus_id, mut ids) = (bus.id, Vec::new());
        p.tracks.push(bus);
        for k in 0..12 {
            let mut t = p.new_track();
            t.items.push(daw_core::Item::audio("tone.wav", 0.01 * k as f64, 5.0));
            t.pan = (k as f32 / 6.0) - 1.0;
            t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new(if k % 2 == 0 { "Saturation" } else { "Compressor" }).unwrap()));
            if k % 3 == 0 {
                t.parent = Some(bus_id);
            }
            if k == 4 {
                t.sends.push(daw_core::TrackSend { level_db: -3.0, mode: if k % 2 == 0 { daw_core::SendMode::PreFader } else { daw_core::SendMode::PostFader }, ..daw_core::TrackSend::new(ids[1]) });
            }
            if k == 7 {
                let mut gate = daw_core::FxSlot::builtin(daw_core::Builtin::new("Gate").unwrap());
                gate.sidechain = Some(ids[2]);
                t.fx.push(gate);
            }
            ids.push(t.id);
            p.tracks.push(t);
        }
        let tone: Vec<f32> = (0..240_000).map(|i| (i as f32 * 0.031).sin() * 0.6).collect();
        let tone = Arc::new(Clip::from_planes("tone.wav", 48_000, [tone.clone(), tone]));
        let sound = |workers: usize| {
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            proc.set_workers(workers);
            engine.sync(&p, |_| Some(tone.clone()));
            engine.play();
            run(&mut proc, 48_000)
        };
        let one = sound(0);
        assert!(peak(&one) > 0.1);
        assert!(one == sound(3), "the same to the bit");
    }

    #[test]
    fn metronome_clicks_only_while_playing() {
        let project = Project::default();
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        assert_eq!(peak(&run(&mut p, 2048)), 0.0);
        engine.play();
        let out = run(&mut p, 2048);
        assert!(peak(&out[..200]) > 0.05);
        assert_eq!(engine.feed().pos, 2048);
        assert!(engine.feed().playing);
    }

    #[test]
    fn seeking_onto_a_beat_while_playing_stays_quiet() {
        let project = Project::default();
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.play();
        run(&mut p, 4800);
        engine.seek(0.0);
        assert_eq!(peak(&run(&mut p, 2048)), 0.0);
        engine.pause();
        engine.seek(0.0);
        engine.play();
        assert!(peak(&run(&mut p, 2048)[..200]) > 0.05);
    }

    #[test]
    fn stop_returns_to_where_play_started() {
        let project = Project::default();
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.seek(1.0);
        engine.play();
        run(&mut p, 4800);
        assert_eq!(engine.feed().pos, 48_000 + 4800);
        engine.stop();
        run(&mut p, 64);
        assert_eq!(engine.feed().pos, 48_000);
    }

    #[test]
    fn loop_wraps_the_playhead() {
        let project = Project { loop_range: (0.0, 0.01), looping: true, metronome: false, ..Default::default() };
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.play();
        run(&mut p, 700);
        assert_eq!(engine.feed().pos, 700 - 480);
    }

    #[test]
    fn repeat_without_loop_points_wraps_at_the_end_of_the_project() {
        let mut project = Project { looping: true, metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 0.01));
        project.tracks.push(t);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.play();
        run(&mut p, 480);
        run(&mut p, 100);
        assert_eq!(engine.feed().pos, 100, "a loop end on a block boundary still wraps");
        project.looping = false;
        engine.sync(&project, |_| None);
        run(&mut p, 1000);
        assert_eq!(engine.feed().pos, 1100);
    }

    #[test]
    fn a_pre_roll_starts_earlier_and_a_count_in_clicks_alone_before_rolling() {
        let project = Project { metronome: false, ..Default::default() };
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        let bar = 96_000;
        engine.seek(4.0);
        engine.play_lead(Lead { pre_roll: bar, count_in: bar });
        assert!(peak(&run(&mut p, 1000)) > 0.05, "the count-in clicks with the metronome off");
        assert_eq!((engine.feed().pos, engine.feed().playing), (1000, true), "its clock runs from a bar before the pre-roll");
        run(&mut p, bar as usize - 1000 + 500);
        assert_eq!(engine.feed().pos, bar + 500, "then the project plays from the pre-roll");
        assert_eq!(peak(&run(&mut p, 20_000)), 0.0, "without the click");
        engine.stop();
        run(&mut p, 10);
        assert_eq!(engine.feed().pos, 2 * bar, "stopping comes back to where it started");
    }

    #[test]
    fn the_click_skips_the_master_and_follows_its_settings() {
        let mut project = Project::default();
        Edit::MasterVolume { db: -150.0 }.apply(&mut project).unwrap();
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.play();
        let loud = peak(&run(&mut p, 2048));
        assert!(loud > 0.05, "the master fader doesn't touch the click");
        assert_eq!(engine.feed().master, [0.0; 2], "nor does the master meter see it");
        let quiet = daw_core::settings::Metronome { volume_db: -30.0, ..Default::default() };
        engine.set_metronome(&quiet);
        engine.sync(&project, |_| None);
        engine.seek(0.49);
        let soft = peak(&run(&mut p, 2048));
        assert!(soft > 0.0 && soft < loud / 10.0, "{soft} vs {loud}");
        engine.set_metronome(&daw_core::settings::Metronome { during_playback: false, ..Default::default() });
        engine.sync(&project, |_| None);
        engine.seek(0.49);
        assert_eq!(peak(&run(&mut p, 2048)), 0.0, "off during playback");
    }

    #[test]
    fn containers_play_their_effects_through_their_wet_and_bypass_and_offline_passes_by() {
        let utility = |db: f32| {
            let mut b = daw_core::Builtin::new("Utility").unwrap();
            b.set(0, db);
            daw_core::FxSlot::builtin(b)
        };
        let flat = Arc::new(Clip::from_planes("a.wav", 48_000, [vec![0.5; 480_000], vec![0.5; 480_000]]));
        let at = |p: &Project| {
            let (mut engine, mut proc) = Engine::offline(p, 48_000);
            engine.sync(p, |_| Some(flat.clone()));
            engine.play();
            run(&mut proc, 12_000)[9_000 * 2]
        };
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("a.wav", 0.0, 10.0));
        t.fx = vec![daw_core::FxSlot::container(vec![utility(-6.0206), utility(-6.0206)]), utility(0.0)];
        daw_core::FxSlot::number(&mut t.fx);
        p.tracks.push(t);
        assert!((at(&p) - 0.125).abs() < 1e-3, "both inside halve it: {}", at(&p));
        p.tracks[0].fx[0].wet = 0.5;
        assert!((at(&p) - (0.5 * 0.125 + 0.5 * 0.5)).abs() < 1e-3, "half wet hears half of what it heard: {}", at(&p));
        p.tracks[0].fx[0].wet = 1.0;
        p.tracks[0].fx[0].bypass = true;
        assert!((at(&p) - 0.5).abs() < 1e-3, "a bypassed container passes it by");
        p.tracks[0].fx[0].bypass = false;
        p.tracks[0].fx[0].container.as_mut().unwrap().fx[1].offline = true;
        assert!((at(&p) - 0.25).abs() < 1e-3, "an offline effect passes it by");
        p.tracks[0].fx.remove(1);
        assert!((at(&p) - 0.25).abs() < 1e-3, "a container at the end plays at the output");
        p.tracks[0].fx[0].container.as_mut().unwrap().fx.push(daw_core::FxSlot::container(vec![utility(-6.0206)]));
        daw_core::FxSlot::number(&mut p.tracks[0].fx);
        assert!((at(&p) - 0.125).abs() < 1e-3, "containers nest");
    }

    #[test]
    fn mute_and_solo_rest_eligible_chains_and_wake_in_the_first_block() {
        for solo in [false, true] {
            let mut p = with_item(0.0, 0.0, 5.0);
            p.metronome = false;
            p.tracks[0].fx.push(daw_core::FxSlot { auto_bypass: true, ..daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()) });
            let other = p.new_track();
            p.tracks.push(other);
            let source = clip(240_000, 0.5);
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.sync(&p, |_| Some(source.clone()));
            engine.play();
            assert!(peak(&run(&mut proc, 4096)) > 0.1);
            p.tracks[0].mute = !solo;
            p.tracks[1].solo = solo;
            engine.sync(&p, |_| Some(source.clone()));
            run(&mut proc, 96_000);
            engine.performance();
            assert_eq!(peak(&run(&mut proc, 4096)), 0.0);
            assert_eq!(engine.performance().tracks[0].fx[0].cpu, 0.0);
            p.tracks[0].mute = false;
            p.tracks[1].solo = false;
            engine.sync(&p, |_| Some(source.clone()));
            assert!(peak(&run(&mut proc, 128)) > 0.1);
        }
    }

    #[test]
    fn auto_bypass_rests_an_effect_through_silence_and_wakes_it_for_sound() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 0.25));
        t.items.push(daw_core::Item::audio("dc.wav", 2.5, 0.25));
        t.fx.push(daw_core::FxSlot { auto_bypass: true, ..daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()) });
        p.tracks.push(t);
        let source = clip(48_000, 0.5);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(source.clone()));
        engine.play();
        run(&mut proc, 12_000);
        assert!(engine.performance().tracks[0].fx[0].cpu > 0.0, "it runs while it hears sound");
        run(&mut proc, 48_000 * 2);
        let tail = engine.performance();
        run(&mut proc, 12_000);
        assert_eq!(engine.performance().tracks[0].fx[0].cpu, 0.0, "after a second of silence in and out it rests: {:?}", tail.tracks[0].fx[0]);
        let back = run(&mut proc, 24_000);
        assert!(peak(&back) > 0.1, "the next sound wakes it");
        assert!(engine.performance().tracks[0].fx[0].cpu > 0.0);
    }

    #[test]
    fn a_chain_set_to_ignore_plugin_delay_isnt_made_up_for() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        let id = t.id;
        p.tracks.push(t);
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        let delay = engine.track_latency(id);
        assert!(delay > 0, "the limiter looks ahead");
        p.tracks[0].fx_pdc = daw_core::container::PdcMode::Ignore;
        engine.sync(&p, |_| None);
        assert_eq!(engine.track_latency(id), 0);
        p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        engine.sync(&p, |_| None);
        assert!(engine.latency() > 0);
        p.master.fx_pdc = daw_core::container::PdcMode::HardwareOutputs;
        engine.sync(&p, |_| None);
        assert_eq!(engine.latency(), 0, "the master's is left to its hardware outputs");
    }

    #[test]
    fn performance_reports_actual_dsp_capacity_and_parallel_chain_latency() {
        let mut p = Project::default();
        let track = p.new_track();
        p.tracks.push(track);
        let limiter = || daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap());
        for fx in [&mut p.tracks[0].fx, &mut p.master.fx] {
            fx.push(limiter());
            daw_core::FxSlot::number(fx);
            daw_core::flow::beside(fx, 0, limiter());
        }
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        proc.set_workers(0);
        engine.shared.frames.store(128, Ordering::Relaxed);
        engine.shared.starved.store(3, Ordering::Relaxed);
        engine.shared.dropouts.store(5, Ordering::Relaxed);
        engine.shared.recording_dropouts.store(1, Ordering::Relaxed);
        assert_eq!(engine.total_dropouts(), 8);
        assert_eq!(engine.recording_dropouts(), 1);
        proc.process(&mut [0.; 512], 2);
        let p = engine.performance();
        assert_eq!(p.buffer, Some(128));
        assert_eq!(p.dsp_frames, 256);
        assert_eq!(p.threads, 1);
        assert_eq!((p.late, p.underruns), (0, 3));
        assert_eq!(p.tracks.len(), 2);
        for row in &p.tracks {
            assert_eq!(row.fx.len(), 2);
            assert!(row.fx[0].latency > 0);
            assert_eq!(row.latency, row.fx[0].latency.max(row.fx[1].latency));
        }
        assert_eq!(p.latency, p.tracks[0].latency + p.tracks[1].latency);
    }

    #[test]
    fn performance_shows_each_track_and_effect_with_its_latency() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 1.0));
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Reverb").unwrap()));
        let id = t.id;
        p.tracks.push(t);
        p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        let source = clip(48_000, 0.5);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(source.clone()));
        engine.play();
        run(&mut proc, 12_000);
        let perf = engine.performance();
        assert_eq!(perf.tracks.iter().map(|t| t.track).collect::<Vec<_>>(), [Some(id), None], "the tracks, then the master");
        let (track, master) = (&perf.tracks[0], &perf.tracks[1]);
        assert!(track.fx[0].cpu > 0.0 && track.cpu >= track.fx[0].cpu, "{track:?}");
        assert!(master.fx[0].cpu > 0.0, "{master:?}");
        assert_eq!(master.latency, master.fx[0].latency);
        assert_eq!(perf.latency, master.latency + track.latency);
        assert!(perf.worst > 0.0 && engine.performance().worst == 0.0, "the longest block is since the last reading");
    }

    #[test]
    fn built_in_fx_run_on_tracks_and_the_master_and_keep_their_tails_across_edits() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 0.01));
        let mut delay = daw_core::Builtin::new("Delay").unwrap();
        delay.set(1, 0.0);
        delay.set(3, 0.5);
        t.fx.push(daw_core::FxSlot::builtin(delay));
        p.tracks.push(t);
        let mut limiter = daw_core::Builtin::new("Limiter").unwrap();
        limiter.set(1, -12.0);
        p.master.fx.push(daw_core::FxSlot::builtin(limiter));
        let source = clip(480, 1.0);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(source.clone()));
        engine.play();
        let first = run(&mut proc, 12_000);
        let ceiling = daw_core::mix::db_to_gain(-12.0);
        assert!(peak(&first) <= ceiling + 1e-4 && peak(&first) > ceiling * 0.9, "{}", peak(&first));
        delay.set(3, 0.6);
        p.tracks[0].fx[0] = daw_core::FxSlot::builtin(delay);
        engine.sync(&p, |_| Some(source.clone()));
        let echo = run(&mut proc, 24_000);
        assert!(peak(&echo[..2 * 18_000]) > 0.1, "the echo of the first hit survives the edit");
    }

    #[test]
    fn a_watched_effect_reports_its_gain_changes() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 1.0));
        let mut m = daw_core::fx::Multiband::default();
        m.add(10.0);
        m.bands[0].low = 10.0;
        m.bands[0].high = 30_000.0;
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::Multiband(m)));
        p.tracks.push(t);
        let source = clip(48_000, 0.5);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(source.clone()));
        assert_eq!(engine.changes().1, 0);
        engine.watch(Some((Some(0), 0)));
        engine.play();
        run(&mut proc, 4800);
        let (changes, n) = engine.changes();
        assert_eq!(n, daw_core::fx::MB_BANDS);
        assert!(changes[0] < -3.0, "{changes:?}");
        engine.watch(None);
        assert_eq!(engine.changes().1, 0);
    }

    #[test]
    fn a_tone_generator_on_an_empty_track_is_heard_stopped_and_playing() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::Tone(daw_core::fx::Tone { level_db: -6.0, ..Default::default() })));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        run(&mut proc, 4800);
        assert!(peak(&run(&mut proc, 4800)) > 0.2, "stopped, as a test tone runs");
        engine.play();
        run(&mut proc, 4800);
        assert!(peak(&run(&mut proc, 4800)) > 0.2, "and playing");
    }

    #[test]
    fn a_watched_effect_reports_its_output_level() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio("dc.wav", 0.0, 1.0));
        let utility = daw_core::fx::Utility { gain_db: -6.0, ..Default::default() };
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::Utility(utility)));
        p.tracks.push(t);
        let source = clip(48_000, 0.5);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| Some(source.clone()));
        engine.watch(Some((Some(0), 0)));
        engine.play();
        run(&mut proc, 4800);
        let [l, r] = engine.watched_output();
        assert!((l - 0.25).abs() < 0.02 && (r - 0.25).abs() < 0.02, "{l} {r}");
        assert!((engine.watched_input() - 0.5).abs() < 1e-3);
        assert_eq!(engine.watched_output(), [0.0; 2], "reading takes the peaks");
    }

    #[test]
    fn a_watched_synth_reports_its_mixer_meters() {
        use daw_core::synthesizer::{BUS_STRIP, MUTE, strip_switch};
        let note = daw_core::Note { start: 0.0, length: 8.0, pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        t.items.push(daw_core::Item::midi(0.0, 8.0, vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        run(&mut proc, 4800);
        assert_eq!(engine.synth_meters()[0], [0.0; 2], "nothing's watched");
        engine.watch(Some((Some(0), 0)));
        run(&mut proc, 4800);
        let m = engine.synth_meters();
        assert!(m[0][0] > 0.01 && m[BUS_STRIP + 2][0] > 0.01 && m[1] == [0.0; 2], "{m:?}");
        assert_eq!(engine.synth_meters()[0], [0.0; 2], "reading takes the peaks");
        let rms = engine.synth_power().map(|s| s.map(f32::sqrt));
        assert!(rms[0][0] > 0.005 && rms[0][0] < m[0][0] && rms[BUS_STRIP + 2][0] < m[BUS_STRIP + 2][0] && rms[1] == [0.0; 2], "RMS readings sit under the peaks: {rms:?}");
        assert_eq!(engine.synth_power()[0], [0.0; 2], "and reading takes them too");
        if let Some(daw_core::Instrument::Synthesizer(s)) = p.tracks[0].fx[0].instrument.as_mut() {
            s.set(strip_switch(0, MUTE), 1.0);
        }
        engine.sync(&p, |_| None);
        assert_eq!(engine.builds(), 1, "a switch changes the running engine in place");
        run(&mut proc, 4800);
        engine.synth_meters();
        let out = run(&mut proc, 4800);
        assert!(peak(&out) < 1e-6, "muted");
        assert_eq!(engine.synth_meters()[BUS_STRIP + 2], [0.0; 2]);
    }

    #[test]
    fn oscillators_come_and_go_while_a_note_plays_without_the_audio_thread_allocating() {
        let note = daw_core::Note { start: 0.0, length: 8.0, pitch: 57, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        let mut syn = daw_core::Synthesizer::default();
        while syn.add_osc().is_some() {}
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Box::new(syn))));
        t.items.push(daw_core::Item::midi(0.0, 8.0, vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        engine.watch(Some((Some(0), 0)));
        let mut out = vec![0.0f32; 512];
        for _ in 0..20 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        }
        assert!(engine.synth_meters()[7][0] > 0.01, "Osc H plays");
        for o in [7, 3, 0] {
            if let Some(daw_core::Instrument::Synthesizer(s)) = p.tracks[0].fx[0].instrument.as_mut() {
                assert!(s.remove_osc(o));
            }
            engine.sync(&p, |_| None);
            for _ in 0..20 {
                assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
            }
            let m = engine.synth_meters();
            assert!(m[o] == [0.0; 2] && m[1][0] > 0.01, "slot {o} is gone and the rest play on: {m:?}");
            assert!(out.iter().all(|x| x.is_finite()));
        }
    }

    fn clip(frames: usize, value: f32) -> Arc<Clip> {
        Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![value; frames], vec![value; frames]]))
    }

    fn with_item(position: f64, offset: f64, length: f64) -> Project {
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        let mut item = daw_core::Item::audio("dc.wav", position, length);
        item.offset = offset;
        t.items.push(item);
        project.tracks.push(t);
        project
    }

    #[test]
    fn items_play_where_they_sit() {
        let project = with_item(0.01, 0.0, 0.01);
        let c = clip(48_000, 0.5);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.sync(&project, |_| Some(c.clone()));
        engine.play();
        let out = run(&mut p, 1200);
        assert_eq!(peak(&out[..960]), 0.0);
        let center = 0.5 * daw_core::mix::pan_gains(0.0)[0];
        assert!((out[720 * 2] - center).abs() < 1e-4, "{}", out[720 * 2]);
        assert_eq!(peak(&out[960 * 2..]), 0.0);
        assert!(out[480 * 2] < center && out[480 * 2] >= 0.0, "fades in");
        assert!(engine.feed().tracks[0][0] > 0.3);
    }

    #[test]
    fn fades_shape_the_item() {
        let mut project = with_item(0.0, 0.0, 0.02);
        project.tracks[0].items[0].fade_in = 0.01;
        let c = clip(48_000, 0.5);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.sync(&project, |_| Some(c.clone()));
        engine.play();
        let out = run(&mut p, 960);
        let full = 0.5 * daw_core::mix::pan_gains(0.0)[0];
        let half = out[240 * 2] / full;
        assert!((half - (std::f32::consts::FRAC_PI_4).sin()).abs() < 0.01, "{half}");
        assert!((out[700 * 2] - full).abs() < 1e-4);
    }

    #[test]
    fn offset_reads_past_the_clip_end_as_silence() {
        let project = with_item(0.0, 0.99, 1.0);
        let c = clip(48_000, 0.5);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.sync(&project, |_| Some(c.clone()));
        engine.play();
        let out = run(&mut p, 1024);
        assert!(peak(&out[..400]) > 0.3);
        assert_eq!(peak(&out[480 * 2..]), 0.0);
    }

    #[test]
    fn folder_items_pass_through_the_folder_fader() {
        let mut project = with_item(0.0, 0.0, 1.0);
        let child = project.tracks[0].id;
        let mut folder = project.new_track();
        folder.volume_db = -150.0;
        let folder_id = folder.id;
        project.tracks.insert(0, folder);
        project.track_mut(child).unwrap().parent = Some(folder_id);
        let c = clip(48_000, 0.5);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.sync(&project, |_| Some(c.clone()));
        engine.play();
        assert_eq!(peak(&run(&mut p, 1024)), 0.0);
        project.track_mut(folder_id).unwrap().volume_db = 0.0;
        project.track_mut(child).unwrap().items[0].muted = true;
        engine.sync(&project, |_| Some(c.clone()));
        assert_eq!(peak(&run(&mut p, 1024)), 0.0);
    }

    #[test]
    fn preview_plays_while_stopped_and_ends() {
        let project = Project::default();
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        engine.preview(Some(clip(300, 0.5)));
        let out = run(&mut p, 512);
        assert!((out[0] - 0.5 * processor::PREVIEW_GAIN).abs() < 1e-6);
        assert_eq!(peak(&out[300 * 2..]), 0.0);
        assert!(!engine.feed().previewing);
        assert_eq!(engine.feed().pos, 0);
    }

    #[test]
    fn render_covers_the_project_and_its_tail() {
        let project = with_item(0.5, 0.0, 0.5);
        let c = clip(48_000, 0.5);
        let mut last = 0.0;
        let out = render(&project, 48_000, &Default::default(), |_| Some(c.clone()), |p| last = p.done);
        assert_eq!(out.len(), ((1.0 + TAIL_SECS) * 48_000.0) as usize * 2);
        assert_eq!(last, 1.0);
        assert_eq!(peak(&out[..24_000 * 2]), 0.0, "no metronome");
        assert!(peak(&out[30_000 * 2..40_000 * 2]) > 0.3);
    }

    /// What a render's watcher sees, chunk by chunk, is the render itself, lined up past plugin
    /// latency; and it can stop the render.
    #[test]
    fn a_renders_watcher_sees_it_as_it_is_made_and_can_stop_it() {
        let mut project = with_item(0.5, 0.0, 0.5);
        project.tracks[0].fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        let c = clip(48_000, 0.5);
        let mut seen = Vec::new();
        let out = render(&project, 48_000, &Default::default(), |_| Some(c.clone()), |p| {
            assert_eq!((p.at * 2, p.frames * 2, p.channels), (seen.len(), ((1.0 + TAIL_SECS) * 48_000.0) as usize * 2, 2));
            seen.extend_from_slice(p.audio);
        });
        let (mut engine, _p) = Engine::offline(&project, 48_000);
        engine.sync(&project, |_| Some(c.clone()));
        assert!(engine.latency() > 0, "the limiter looks ahead");
        assert!(out == seen, "the chunks are the render");
        let mut chunks = 0;
        render(&project, 48_000, &Default::default(), |_| Some(c.clone()), |_| {
            chunks += 1;
            chunks < 2
        });
        assert_eq!(chunks, 2, "it stops when told");
    }

    #[test]
    fn track_peaks_reach_the_feed() {
        let mut project = Project::default();
        let t = project.new_track();
        project.tracks.push(t);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        run(&mut p, 256);
        let feed = engine.feed().clone();
        assert_eq!(feed.tracks[0], [0.0, 0.0]);
        assert!(feed.load >= 0.0);
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use super::tests::{peak, run, tone_project};

    #[test]
    fn missing_pages_play_silence_and_count_as_misses() {
        let frames = daw_media::PAGE * 2;
        let path = daw_core::scratch::path("daw-miss.pcm");
        std::fs::write(&path, (0..frames * 2).flat_map(|_| 0.5f32.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        let clip = Arc::new(Clip::from_cache("x.wav", 48_000, frames, daw_media::Peaks::default(), &path).unwrap());
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(daw_core::Item::audio("x.wav", 0.0, clip.secs()));
        project.tracks.push(t);
        let (mut engine, mut p) = Engine::offline(&project, 48_000);
        let c = clip.clone();
        engine.sync(&project, move |_| Some(c.clone()));
        engine.play();
        let mut out = vec![0.0; 512];
        p.process(&mut out, 2);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(engine.feed().misses > 0);
        clip.ensure(0..frames).unwrap();
        p.process(&mut out, 2);
        assert!(out[200] > 0.3);
        drop((engine, p, clip));
        let _ = std::fs::remove_file(path);
    }

    fn recording(engine: &mut Engine) -> Vec<Recording> {
        let started = std::time::Instant::now();
        loop {
            if let Some(r) = engine.recordings() {
                return r.unwrap();
            }
            assert!(started.elapsed().as_secs() < 5, "recording never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn armed(engine: &Engine) {
        let started = std::time::Instant::now();
        while !engine.shared.recording.load(Ordering::Acquire) {
            assert!(started.elapsed().as_secs() < 5);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn read_wav(path: &Path) -> Vec<f32> {
        hound::WavReader::open(path).unwrap().into_samples::<f32>().map(Result::unwrap).collect()
    }

    fn target(dir: &Path, track: daw_core::TrackId, stereo: bool) -> RecordTarget {
        RecordTarget { track, left: 0, right: stereo.then_some(1), dir: dir.to_path_buf(), name: "Vox".into(), printed: false }
    }

    #[test]
    fn disabled_click_stays_silent_while_recording_with_tuner() {
        let dir = daw_core::scratch::path("silent-tuner");
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        let id = t.id;
        t.armed = true;
        t.monitor = false;
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 44_100);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[0.0; 2], 2, || None);
        engine.sync(&p, |_| None);
        let from = engine.tune_input(Some(1));
        let mut input = target(&dir, id, false);
        input.left = 1;
        engine.record(RecordPlan { targets: vec![input], from: 0, looping: None, speed: None }).unwrap();
        armed(&engine);
        engine.play();
        let mut out = [0.0; 882];
        let samples: Vec<_> = (0..30 * 44100).map(|i| 0.1 * (i as f32 * 0.003).sin()).collect();
        for (i, chunk) in samples.chunks(441).enumerate() {
            let mut data = [0.; 882];
            for (frame, v) in data.as_chunks_mut::<2>().0.iter_mut().zip(chunk) { frame[1] = *v; }
            if i == 1500 { engine.sync(&p, |_| None); }
            if i % 4 == 0 { engine.tuner_samples(from); }
            assert_no_alloc::assert_no_alloc(|| {
                capture.input(&data, 2, || Some((i * 441) as i64));
                proc.process(&mut out, 2);
            });
            assert!(out.iter().all(|&v| v == 0.0), "output at block {i}");
            if i % 64 == 0 { std::thread::sleep(Duration::from_millis(1)); }
        }
        engine.stop_recording();
        capture.input(&[], 2, || None);
        let rec = recording(&mut engine);
        assert!(read_wav(&rec[0].files[0]) == samples);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn playback_recording_edits_and_snapshots() {
        exercise_transport(1);
    }

    #[test]
    #[ignore = "ten minutes of simulated playback and recording"]
    fn sustained_recording_and_edits() {
        exercise_transport(600);
    }

    fn exercise_transport(seconds: usize) {
        let dir = daw_core::scratch::path("transport-soak");
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        let id = t.id;
        t.items.push(daw_core::Item::audio("tone.wav", 0.0, seconds as f64));
        p.tracks.push(t);
        let clip = Arc::new(daw_media::Clip::from_planes("tone.wav", 48_000, [vec![0.1; 48000], vec![0.2; 48000]]));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[0.0; 2], 2, || None);
        engine.sync(&p, |_| Some(clip.clone()));
        engine.record(RecordPlan { targets: vec![target(&dir, id, false)], from: 0, looping: None, speed: None }).unwrap();
        armed(&engine);
        engine.play();
        let mut frame = 0;
        let mut blocks = 0;
        let mut out = [0.0; 256];
        let mut saver = None;
        while frame < seconds * 48000 {
            let n = [32, 64, 128][blocks % 3].min(seconds * 48000 - frame);
            if blocks % 128 == 0 {
                p.tracks[0].volume_db = -((blocks / 128 % 12) as f32);
                engine.sync(&p, |_| Some(clip.clone()));
                engine.poll();
            }
            if blocks % 512 == 0 {
                let fx = &mut p.tracks[0].fx;
                if fx.is_empty() { fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("EQ").unwrap())); } else { fx.clear(); }
                engine.sync(&p, |_| Some(clip.clone()));
                engine.seek(0.0);
            }
            if blocks % 4096 == 0 {
                if let Some(thread) = saver.take() { std::thread::JoinHandle::join(thread).unwrap(); }
                let snapshot = p.clone();
                let file = dir.join("snapshot.daw");
                saver = Some(std::thread::spawn(move || daw_core::file::save_snapshot(snapshot, &file).unwrap()));
            }
            assert_no_alloc::assert_no_alloc(|| {
                capture.input(&[0.25; 256][..2*n], 2, || Some(frame as i64));
                proc.process(&mut out[..2*n], 2);
            });
            assert!(out[..2*n].iter().all(|x| x.is_finite()));
            frame += n;
            blocks += 1;
            if blocks % 256 == 0 { std::thread::sleep(Duration::from_millis(1)); }
        }
        engine.stop_recording();
        capture.input(&[], 2, || None);
        let r = recording(&mut engine);
        saver.unwrap().join().unwrap();
        assert_eq!(r[0].length, frame as i64);
        assert_eq!(hound::WavReader::open(&r[0].files[0]).unwrap().duration() as usize, frame);
        assert_eq!(daw_core::file::load(&dir.join("snapshot.daw")).unwrap().tracks.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_last_stereo_pair_of_a_twelve_input_interface_reaches_disk_and_meters() {
        let dir = daw_core::scratch::path("daw-rec-wide");
        let mut project = Project::default();
        let track = project.new_track();
        let mut pair = target(&dir, track.id, true);
        pair.left = 10;
        pair.right = Some(11);
        project.tracks.push(track);
        let (mut engine, _proc) = Engine::offline(&project, 44100);
        let mut capture = engine.capture.take().unwrap();
        let mut frame = [0.0; 12];
        frame[10..].copy_from_slice(&[0.25, -0.5]);
        capture.input(&frame, 12, || None);
        assert_eq!(engine.input_channels(), 12);
        assert_eq!(&engine.input_peaks()[10..12], &[0.25, 0.5]);
        engine.record(RecordPlan { targets: vec![pair], from: 0, looping: None, speed: None }).unwrap();
        armed(&engine);
        let block = frame.repeat(1024);
        assert_no_alloc::assert_no_alloc(|| capture.input(&block, 12, || Some(0)));
        engine.stop_recording();
        capture.input(&[], 12, || None);
        let takes = recording(&mut engine);
        assert_eq!(read_wav(&takes[0].files[0]), [0.25, -0.5].repeat(1024));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recorded_audio_lands_where_the_capture_started() {
        let dir = daw_core::scratch::path("daw-rec");
        let mut p = Project::default();
        let t = p.new_track();
        let id = t.id;
        p.tracks.push(t);
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        let mut capture = engine.capture.take().unwrap();
        let ramp: Vec<f32> = (0..4800).flat_map(|i| [i as f32 / 4800.0, -1.0]).collect();
        capture.input(&ramp[..2], 2, || None);
        engine.record(RecordPlan { targets: vec![target(&dir, id, false)], from: 1000, looping: None, speed: None }).unwrap();
        armed(&engine);
        capture.input(&ramp[..200], 2, || None);
        for block in ramp[200..].chunks(512) {
            capture.input(block, 2, || Some(900));
        }
        engine.stop_recording();
        capture.input(&[], 2, || None);
        let r = recording(&mut engine);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].track, r[0].position), (id, 1000));
        let got = read_wav(&r[0].files[0]);
        assert_eq!(got.len() as i64, r[0].length);
        assert_eq!(got.len(), 4800 - 100 - 100);
        assert!((got[0] - 200.0 / 4800.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn loop_recording_makes_a_file_per_pass_aligned_to_the_loop() {
        let dir = daw_core::scratch::path("daw-loop");
        let mut p = Project::default();
        let t = p.new_track();
        let id = t.id;
        p.tracks.push(t);
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[0.0, 0.0], 2, || None);
        engine.record(RecordPlan { targets: vec![target(&dir, id, true)], from: 0, looping: Some((0, 4800)), speed: None }).unwrap();
        armed(&engine);
        let ramp: Vec<f32> = (0..12_000).flat_map(|i| [i as f32, 0.5]).collect();
        for block in ramp.chunks(1024) {
            assert_no_alloc::assert_no_alloc(|| capture.input(block, 2, || Some(2400)));
        }
        engine.stop_recording();
        capture.input(&[], 2, || None);
        let r = recording(&mut engine);
        assert_eq!((r[0].position, r[0].length, r[0].files.len()), (0, 4800, 3));
        let first = read_wav(&r[0].files[0]);
        assert_eq!((first[0], first[2400 * 2], first.len()), (0.0, 0.0, 4800 * 2));
        assert_eq!(read_wav(&r[0].files[1])[0], 2400.0);
        assert_eq!(read_wav(&r[0].files[2])[2], 7201.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A track with input FX records what they give as it records, unheard while it doesn't
    /// monitor, each frame where its input would have gone, and a knob turned half way through
    /// is in the file from there on. A track beside it records the same input dry.
    #[test]
    fn input_fx_are_recorded_as_they_play_with_knobs_turned_during_the_take() {
        let dir = daw_core::scratch::path("daw-rec-input-fx");
        let mut p = Project { metronome: false, ..Default::default() };
        let gain = |db: f32| {
            let mut b = daw_core::Builtin::new("Utility").unwrap();
            b.set(0, db);
            daw_core::FxSlot::builtin(b)
        };
        let mut t = p.new_track();
        (t.armed, t.input) = (true, daw_core::Input::Audio { channel: 0, stereo: false });
        t.input_fx.push(gain(-6.0206));
        let wet = t.id;
        p.tracks.push(t);
        let mut t = p.new_track();
        (t.armed, t.input) = (true, daw_core::Input::Audio { channel: 0, stereo: false });
        let dry = t.id;
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[0.0, 0.0], 2, || None);
        run(&mut proc, 64);
        let targets = vec![RecordTarget { printed: true, ..target(&dir, wet, false) }, target(&dir, dry, false)];
        engine.record(RecordPlan { targets, from: 0, looping: None, speed: None }).unwrap();
        armed(&engine);
        let signal = |i: usize| 0.1 + (i % 97) as f32 / 97.0 * 0.5;
        let (blocks, block) = (200, 480);
        let mut heard = 0.0f32;
        for b in 0..blocks {
            if b == blocks / 2 {
                p.tracks[0].input_fx[0] = daw_core::FxSlot { id: p.tracks[0].input_fx[0].id, ..gain(-20.0) };
                engine.sync(&p, |_| None);
            }
            let input: Vec<f32> = (b * block..(b + 1) * block).flat_map(|i| [signal(i), 0.0]).collect();
            let mut out = vec![0.0; block * 2];
            assert_no_alloc::assert_no_alloc(|| {
                capture.input(&input, 2, || Some((b * block) as i64));
                proc.process(&mut out, 2);
            });
            heard = heard.max(peak(&out));
        }
        assert_eq!(heard, 0.0, "not monitoring, the input FX aren't heard");
        engine.stop_recording();
        capture.input(&[], 2, || None);
        for _ in 0..20 {
            run(&mut proc, block);
        }
        let r = recording(&mut engine);
        let file = |id| read_wav(&r.iter().find(|r| r.track == id).unwrap().files[0]);
        let (w, d) = (file(wet), file(dry));
        assert_eq!(w.len(), d.len());
        let half = blocks * block / 2;
        let off = |range: std::ops::Range<usize>, g: f32| range.map(|k| (w[k] - d[k] * g).abs()).fold(0.0f32, f32::max);
        assert!(off(4_800..half - 4_800, 0.5) < 1e-4, "the input FX are in the file, frame for frame: {}", off(4_800..half - 4_800, 0.5));
        assert!(off(half + 4_800..w.len() - 4_800, 0.1) < 1e-4, "and the knob turned half way: {}", off(half + 4_800..w.len() - 4_800, 0.1));
        assert!((d[10_000] - signal(10_000)).abs() < 1e-6, "the plain track records dry");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn monitored_input_plays_through_an_armed_track() {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.armed = true;
        t.monitor = true;
        t.input = daw_core::Input::Audio { channel: 1, stereo: false };
        p.tracks.push(t);
        p.metronome = false;
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[0.0, 0.0], 2, || None);
        assert!(run(&mut proc, 64).iter().all(|&s| s == 0.0));
        let input: Vec<f32> = (0..512).flat_map(|_| [0.0, 0.5]).collect();
        capture.input(&input, 2, || None);
        let out = run(&mut proc, 256);
        assert!(peak(&out) > 0.3, "{}", peak(&out));
        assert!(engine.input_peaks()[1] == 0.5);
    }

    /// How strong `hz` is in the left channel of `buf`.
    fn strength(buf: &[f32], hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / 48_000.0;
        let c = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for f in buf.chunks(2) {
            let s = f[0] as f64 + c * s1 - s2;
            (s2, s1) = (s1, s);
        }
        (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() / (buf.len() / 2) as f64
    }

    #[test]
    fn monitored_input_is_heard_as_played_while_the_rest_plays_at_a_rate() {
        for keep in [true, false] {
            let (mut p, clip) = tone_project(10.0);
            p.preserve_pitch = keep;
            let mut t = p.new_track();
            t.armed = true;
            t.monitor = true;
            t.input = daw_core::Input::Audio { channel: 0, stereo: false };
            p.tracks.push(t);
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.sync(&p, |_| Some(clip.clone()));
            let mut capture = engine.capture.take().unwrap();
            capture.input(&[], 2, || None);
            engine.set_rate(0.5, keep);
            engine.play();
            let mut out = Vec::new();
            let mut at = 0usize;
            for _ in 0..100 {
                let block: Vec<f32> = (at..at + 480).flat_map(|i| [(i as f32 * std::f32::consts::TAU * 1_000.0 / 48_000.0).sin() * 0.25, 0.0]).collect();
                at += 480;
                capture.input(&block, 2, || None);
                out.extend(run(&mut proc, 480));
            }
            let settled = &out[24_000 * 2..];
            let (played, rated) = (strength(settled, 1_000.0), strength(settled, if keep { 2_000.0 } else { 500.0 }));
            assert!(played > 0.05 && rated < played / 20.0, "keep pitch {keep}: the input keeps its own pitch, {played} at 1 kHz against {rated}");
            let backing = strength(settled, if keep { 220.0 } else { 110.0 });
            assert!(backing > 0.05, "keep pitch {keep}: the backing plays at the rate, {backing}");

            for _ in 0..20 {
                capture.input(&[0.0; 960], 2, || None);
                run(&mut proc, 480);
            }
            let mut click = vec![0.0; 960];
            click[100 * 2] = 1.0;
            capture.input(&click, 2, || None);
            let heard = run(&mut proc, 480);
            let loudest = heard.chunks(2).enumerate().max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs())).unwrap().0;
            assert_eq!(loudest, 100, "keep pitch {keep}: the input is heard straight away, not after the stretcher");
        }
    }

    /// What comes out of a monitored input heard through its track's effects, a send to a
    /// reverb bus, a folder with effects and the master's effects, played along at `rate`.
    fn monitored_through_the_mix(rate: f32, keep: bool) -> Vec<f32> {
        let mut p = Project { metronome: false, preserve_pitch: keep, ..Default::default() };
        let mut folder = p.new_track();
        folder.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
        let mut bus = p.new_track();
        bus.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Reverb").unwrap()));
        let mut t = p.new_track();
        t.parent = Some(folder.id);
        t.armed = true;
        t.monitor = true;
        t.input = daw_core::Input::Audio { channel: 0, stereo: false };
        t.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("EQ").unwrap()));
        t.sends.push(daw_core::TrackSend::new(bus.id));
        p.tracks.extend([folder, t, bus]);
        p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        let mut capture = engine.capture.take().unwrap();
        capture.input(&[], 2, || None);
        engine.set_rate(rate, keep);
        engine.play();
        let played = |i: usize| {
            let t = i as f32 / 48_000.0;
            let notes = (t * std::f32::consts::TAU * 330.0).sin() * 0.3 + (t * std::f32::consts::TAU * 1_250.0).sin() * 0.1;
            if i < 48_000 && i % 9_600 < 2_400 { notes } else { 0.0 }
        };
        let mut out = Vec::new();
        for k in 0..200 {
            let block: Vec<f32> = (k * 480..(k + 1) * 480).flat_map(|i| [played(i), 0.0]).collect();
            capture.input(&block, 2, || None);
            out.extend(run(&mut proc, 480));
        }
        out
    }

    #[test]
    fn monitored_input_through_sends_folders_and_the_master_sounds_at_a_rate_as_at_1x() {
        for keep in [true, false] {
            let at_1 = monitored_through_the_mix(1.0, keep);
            let slow = monitored_through_the_mix(0.5, keep);
            assert!(peak(&at_1) > 0.1, "keep pitch {keep}: the input is heard");
            assert!(peak(&at_1[60_000 * 2..]) > 1e-3, "keep pitch {keep}: the reverb bus rings on after it");
            let worst = at_1.iter().zip(&slow).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert_eq!(worst, 0.0, "keep pitch {keep}: at 0.5x it's the same, sample for sample");
        }
    }

    /// A note played live into an armed synthesizer while the project plays at `rate`.
    fn live_note(rate: f32) -> Vec<f32> {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        (t.armed, t.input) = (true, daw_core::Input::Midi { device: None, channel: 0 });
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.set_rate(rate, true);
        engine.play();
        run(&mut proc, 480);
        assert!(peak(&run(&mut proc, 480)) == 0.0);
        engine.midi_in.lock().unwrap().push(LiveMidi { wide_cents: 0, range: 48, track: 0, port: 0, message: [0x90, 69, 100] }).unwrap();
        run(&mut proc, 9_600)
    }

    #[test]
    fn a_live_note_to_an_armed_synth_at_a_rate_plays_at_its_own_pitch_when_it_is_played() {
        let (at_1, slow) = (live_note(1.0), live_note(0.5));
        assert_eq!(at_1, slow, "at 0.5x it's the same as at 1x, sample for sample");
        let first = slow.chunks(2).position(|f| f[0] != 0.0).unwrap();
        assert!(first < 4, "it sounds on the frame it was played: {first}");
        let (own, rated) = (strength(&slow[4_800..], 440.0), strength(&slow[4_800..], 220.0));
        assert!(own > rated * 4.0, "at its own pitch: {own} at 440 Hz against {rated} at 220 Hz");
    }

    /// The middle of the energy in the left of interleaved stereo `buf` from `a` to `b`
    /// seconds, in seconds.
    fn center(buf: &[f32], (a, b): (f64, f64)) -> f64 {
        let (i, j) = ((a.max(0.0) * 48_000.0) as usize, ((b * 48_000.0) as usize).min(buf.len() / 2));
        let (mut sum, mut moment) = (0.0f64, 0.0f64);
        for (k, f) in buf[i * 2..j * 2].chunks(2).enumerate() {
            let e = (f[0] as f64).powi(2);
            sum += e;
            moment += e * (i + k) as f64;
        }
        moment / sum.max(1e-30) / 48_000.0
    }

    /// A clip of 3 kHz bursts every `every` frames for `secs`.
    fn bursts(name: &str, every: usize, secs: usize) -> Arc<Clip> {
        let mut wave = vec![0.0f32; secs * 48_000];
        for (i, s) in wave.iter_mut().enumerate() {
            let k = i % every;
            if k < 720 {
                *s = (k as f32 * std::f32::consts::TAU * 3_000.0 / 48_000.0).sin() * 0.5;
            }
        }
        Arc::new(Clip::from_planes(name, 48_000, [wave.clone(), wave]))
    }

    #[test]
    fn items_stay_lined_up_with_each_other_and_the_playhead_at_any_rate() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut plain = p.new_track();
        plain.items.push(daw_core::Item::audio("plain.wav", 0.0, 8.0));
        let mut kept = p.new_track();
        let mut item = daw_core::Item::audio("kept.wav", 0.0, 8.0);
        item.pitch = 12.0;
        item.preserve_pitch = true;
        kept.items.push(item);
        let mut tape = p.new_track();
        let mut item = daw_core::Item::audio("tape.wav", 0.0, 10.0);
        item.set_rate(1.25);
        item.preserve_pitch = false;
        tape.items.push(item);
        let mut synth = p.new_track();
        synth.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        let notes = (0..8).map(|k| daw_core::Note { start: k as f64, length: 0.2, pitch: 81, velocity: 127, release_velocity: 0, id: k, muted: false, channel: 0 }).collect();
        synth.items.push(daw_core::Item::midi(0.0, 8.0, notes));
        let ids = [plain.id, kept.id, tape.id, synth.id];
        p.tracks.extend([plain, kept, tape, synth]);
        let clips = [("plain.wav", bursts("plain.wav", 6_000, 8)), ("kept.wav", bursts("kept.wav", 6_000, 8)), ("tape.wav", bursts("tape.wav", 7_500, 10))];
        let clip = |path: &Path| clips.iter().find(|(name, _)| path.ends_with(name)).map(|(_, c)| c.clone());
        let heard = |p: &Project, rate: f32, keep: bool| {
            let (mut engine, mut proc) = Engine::offline(p, 48_000);
            engine.sync(p, clip);
            engine.set_rate(rate, keep);
            proc.capture(ids.to_vec());
            engine.play();
            for _ in 0..300 {
                run(&mut proc, 480);
            }
            proc.captured()
        };
        let sounds = |stem: &[f32], at: f64| {
            let level = peak(stem) * 0.4;
            let from = ((at - 0.02) * 48_000.0) as usize;
            stem.chunks(2).skip(from).take(4_800).position(|f| f[0].abs() > level).map(|i| (from + i) as f64 / 48_000.0)
        };
        let synth_delay = sounds(&heard(&p, 1.0, true)[3], 0.5).unwrap() - 0.5;
        let lane = super::tests::rate_lane(&[(0.0, 0.5), (4.0, 2.0)]);
        for (rate, lane) in [(0.5, None), (2.0, None), (1.0, Some(lane))] {
            let mut p = p.clone();
            p.master.automation.extend(lane.clone());
            let out_secs = |t: f64| if lane.is_some() { p.played_secs(0.0, t) } else { t / rate as f64 };
            for keep in [true, false] {
                let stems = heard(&p, rate, keep);
                let what = format!("rate {rate}, lane {}, keep pitch {keep}", lane.is_some());
                let secs = stems[0].len() as f64 / 96_000.0;
                for (k, stem) in stems[..3].iter().enumerate() {
                    let half = [720.0, 720.0, 576.0][k] / 96_000.0;
                    let slack = if keep || k == 1 { 0.004 } else { 0.0002 };
                    let mut worst = 0.0f64;
                    for j in (1..64).take_while(|&j| out_secs((j as f64 + 0.5) * 0.125) < secs) {
                        let t = j as f64 * 0.125;
                        let (want, got) = (out_secs(t + half), center(stem, (out_secs(t - 0.0625), out_secs(t + 0.0625))));
                        worst = worst.max((got - want).abs());
                    }
                    assert!(worst < slack, "{what}, track {k}: each burst is heard where the playhead puts it, {worst} s out at worst");
                }
                let notes: Vec<f64> = (1..8).map(|j| out_secs(j as f64 * 0.5)).take_while(|&at| at + 0.1 < secs).collect();
                assert!(notes.len() >= 2, "{what}");
                for want in notes {
                    let got = sounds(&stems[3], want).map(|at| at - synth_delay);
                    assert!(got.is_some_and(|at| (at - want).abs() < 0.001), "{what}: the note due at {want} s by the playhead is heard at {got:?}");
                }
            }
        }
    }

    #[test]
    fn seeking_into_a_midi_note_waits_for_play_and_retriggers_without_allocating() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        let note = daw_core::Note { start: 1., length: 1., pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        t.items.push(daw_core::Item::midi(0., 4., vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.seek(0.75);
        assert_eq!(peak(&run(&mut proc, 128)), 0.);
        engine.play();
        let mut audio = [0.; 4096];
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut audio, 2));
        assert!(peak(&audio) > 0.05);
        run(&mut proc, 48_000);
        assert!(peak(&run(&mut proc, 256)) < 1e-5);
        engine.seek(0.65);
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut audio, 2));
        assert!(peak(&audio) > 0.05);
    }

    #[test]
    fn held_note_restarts_after_pause_and_at_a_loop_block_boundary() {
        let mut p = Project { metronome: false, looping: true, loop_range: (0.5, 0.51), ..Default::default() };
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "Synth".into(), channel: 0 });
        let note = daw_core::Note { start: 0., length: 3., pitch: 64, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 };
        t.items.push(daw_core::Item::midi(0., 4., vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.midi_out = Some(midi_out::Sender::fake(vec!["Synth".into()]));
        let mut ring = engine.midi_out_ring.take().unwrap();
        engine.sync(&p, |_| None);
        engine.seek(0.5);
        engine.play();
        run(&mut proc, 480);
        run(&mut proc, 64);
        engine.pause();
        run(&mut proc, 64);
        engine.play();
        run(&mut proc, 64);
        let starts: Vec<_> = std::iter::from_fn(|| ring.pop().ok()).filter(|e| e.message == [0x90, 64, 90]).map(|e| e.clock).collect();
        assert_eq!(starts, [0, 480, 608]);
    }

    #[test]
    fn midi_output_chases_once_and_keeps_the_scheduled_release() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "Synth".into(), channel: 2 });
        let note = daw_core::Note { start: 1., length: 1., pitch: 60, velocity: 97, release_velocity: 31, id: 0, muted: false, channel: 0 };
        t.items.push(daw_core::Item::midi(0., 4., vec![note, daw_core::Note { pitch: 67, muted: true, ..note }]));
        p.tracks.push(t);
        for (from, expected) in [(0.5, 24_000), (0.75, 12_000), (1., 0)] {
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.midi_out = Some(midi_out::Sender::fake(vec!["Synth".into()]));
            let mut ring = engine.midi_out_ring.take().unwrap();
            engine.sync(&p, |_| None);
            engine.seek(from);
            engine.play();
            run(&mut proc, 25_000);
            let events: Vec<_> = std::iter::from_fn(|| ring.pop().ok()).filter(|e| e.message[0] & 0xf0 != 0xb0).map(|e| (e.clock, e.message)).collect();
            let mut wanted = vec![(expected, [0x82, 60, 31])];
            if from < 1. { wanted.insert(0, (0, [0x92, 60, 97])); }
            assert_eq!(events, wanted, "start at {from}");
        }
    }

    #[test]
    fn midi_items_play_through_the_track_instrument_and_stop_cleanly() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        let note = daw_core::Note { start: 1.0, length: 1.0, pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        t.items.push(daw_core::Item::midi(0.0, 4.0, vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        assert_eq!(peak(&run(&mut proc, 24_000)), 0.0, "silent before the note at beat 1");
        assert!(peak(&run(&mut proc, 4_800)) > 0.05);
        engine.stop();
        run(&mut proc, 48_000);
        assert!(peak(&run(&mut proc, 256)) < 1e-5, "released on stop");
    }

    #[test]
    fn instruments_are_effects_that_add_to_what_reaches_them() {
        let note = daw_core::Note { start: 0.0, length: 2.0, pitch: 69, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        let level = |count: usize, bypass_first: bool| {
            let mut p = Project { metronome: false, ..Default::default() };
            let mut t = p.new_track();
            for k in 0..count {
                let mut slot = daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default()));
                slot.bypass = bypass_first && k == 0;
                t.fx.push(slot);
            }
            t.items.push(daw_core::Item::midi(0.0, 4.0, vec![note]));
            p.tracks.push(t);
            let (mut engine, mut proc) = Engine::offline(&p, 48_000);
            engine.sync(&p, |_| None);
            engine.play();
            run(&mut proc, 4_800);
            peak(&run(&mut proc, 4_800))
        };
        let (none, one, two, bypassed) = (level(0, false), level(1, false), level(2, false), level(2, true));
        assert_eq!(none, 0.0);
        assert!(one > 0.05);
        assert!((two / one - 2.0).abs() < 0.05, "a second synthesizer adds its sound: {one} then {two}");
        assert!((bypassed - one).abs() < 1e-4, "a bypassed one is left out");
    }

    #[test]
    fn midi_out_is_stamped_on_the_audio_clock_and_silenced_on_stop() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "Synth".into(), channel: 2 });
        let note = daw_core::Note { start: 1.0, length: 1.0, pitch: 60, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        t.items.push(daw_core::Item::midi(0.0, 4.0, vec![note]));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.midi_out = Some(midi_out::Sender::fake(vec!["Other".into(), "Synth".into()]));
        let mut ring = engine.midi_out_ring.take().unwrap();
        engine.sync(&p, |_| None);
        run(&mut proc, 1000);
        engine.play();
        run(&mut proc, 48_000);
        engine.stop();
        run(&mut proc, 64);
        let sent: Vec<_> = std::iter::from_fn(|| ring.pop().ok()).collect();
        let at = |clock: i64, message: [u8; 3]| midi_out::OutMidi { port: 1, clock, message, member_bend: false };
        assert_eq!(sent, vec![at(1000 + 24_000, [0x92, 60, 100]), at(1000 + 48_000, [0xB2, 123, 0]), at(1000 + 48_000, [0xB2, 64, 0])]);
    }

    #[test]
    fn a_pending_plugin_survives_track_reordering_without_consuming_an_identical_sibling() {
        let dir = daw_core::scratch::path("staged-twins");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gain");
        std::fs::write(&path, "desc:Gain\n@sample\nspl0 *= 0.5; spl1 *= 0.5;\n").unwrap();
        let info = daw_host::describe(daw_host::Format::Js, &path).unwrap().remove(0);
        let mut p = Project::default();
        for _ in 0..2 {
            let mut t = p.new_track();
            t.fx.push(daw_core::FxSlot::plugin(&info.name, daw_core::PluginFormat::Js, info.reference()));
            p.tracks.push(t);
        }
        assert_eq!(p.tracks[0].fx, p.tracks[1].fx);
        let key = |slot: &daw_core::FxSlot| slot.plugin.as_ref().unwrap().instance;
        let (mut engine, _proc) = Engine::offline(&p, 48_000);
        engine.set_catalog(daw_host::Catalog { plugins: vec![info.clone()], ..Default::default() });
        engine.stage_project_plugins(true);
        engine.sync(&p, |_| None);
        // Hold the launch between phases independent of the per-frame time budget.
        let opening = engine.opening.as_mut().unwrap();
        let spec = opening.queue.pop_front().unwrap();
        let first = key(&spec.slot);
        let other = key(&opening.queue.front().unwrap().slot);
        assert_ne!(first, other);
        let loading = daw_host::ProjectLoad::begin(info, spec.slot.plugin.as_ref().unwrap()).unwrap();
        opening.pending = Some(Preparing { spec, loading, restored: None });
        p.tracks.swap(0, 1);
        engine.sync(&p, |_| None);
        let opening = engine.opening.as_ref().unwrap();
        assert_eq!(key(&opening.pending.as_ref().unwrap().spec.slot), first);
        assert_eq!(key(&opening.queue.front().unwrap().slot), other);
        p.tracks.retain(|t| key(&t.fx[0]) == other);
        engine.sync(&p, |_| None);
        let opening = engine.opening.as_ref().unwrap();
        assert!(opening.pending.is_none());
        assert_eq!(key(&opening.queue.front().unwrap().slot), other);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn midi_out_plays_what_a_js_effect_sends_sysex_included() {
        let dir = daw_core::scratch::path("daw-engine-tests-js-out");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("syx");
        std::fs::write(&path, "desc:SysEx\n@block\nwhile (midirecv(o, a, b, c)) (midisend(o, a, b, c); (a & 0xF0) == 0x90 ? (100[0] = 0x43; 100[1] = b; midisend_buf(o, 100, 2)));\n").unwrap();
        let info = daw_host::describe(daw_host::Format::Js, &path).unwrap().remove(0);
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.midi_out = Some(daw_core::MidiOut { port: "Synth".into(), channel: 0 });
        t.items.push(daw_core::Item::midi(0.0, 4.0, vec![daw_core::Note { start: 0.5, length: 1.0, pitch: 60, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 }]));
        t.fx.push(daw_core::FxSlot::plugin(&info.name, daw_core::PluginFormat::Js, info.reference()));
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.set_catalog(daw_host::Catalog { plugins: vec![info], ..Default::default() });
        engine.midi_out = Some(midi_out::Sender::fake(vec!["Synth".into()]));
        let mut ring = engine.midi_out_ring.take().unwrap();
        engine.stage_project_plugins(true);
        engine.sync(&p, |_| None);
        assert_eq!(engine.plugins_left(), 1);
        while !engine.prepare_project_plugins() {
            assert_eq!(engine.plugins_left(), 1);
        }
        engine.sync(&p, |_| None);
        assert_eq!(engine.plugins_left(), 0);
        engine.play();
        run(&mut proc, 48_000);
        let sent: Vec<_> = std::iter::from_fn(|| ring.pop().ok()).collect();
        let on = sent.iter().position(|e| e.message == [0x90, 60, 100]).expect("the note passes through the effect");
        assert_eq!(sent[on + 1].message, [0xF0, 4, 0], "then a SysEx head with its length");
        assert_eq!((sent[on + 2].message, sent[on + 3].message[0]), ([0xF0, 0x43, 60], 0xF7), "and its bytes, F0 and F7 added");
        assert!(sent.iter().all(|e| e.clock == sent[on].clock || e.message[0] != 0x90), "sent once, not again from the notes");
    }

    #[test]
    fn live_midi_reaches_armed_instrument_tracks_and_is_kept_while_recording() {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        (t.armed, t.input) = (true, daw_core::Input::Midi { device: None, channel: 0 });
        p.tracks.push(t);
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.record_midi(true);
        engine.seek(1.0);
        engine.play();
        run(&mut proc, 480);
        engine.midi_in.lock().unwrap().push(LiveMidi { wide_cents: 0, range: 48, track: 0, port: 0, message: [0x90, 60, 100] }).unwrap();
        assert!(peak(&run(&mut proc, 4800)) > 0.05);
        engine.midi_in.lock().unwrap().push(LiveMidi { wide_cents: 0, range: 48, track: 0, port: 0, message: [0x80, 60, 0] }).unwrap();
        run(&mut proc, 64);
        engine.poll();
        assert_eq!(engine.take_midi(), vec![(48_480, 0, [0x90, 60, 100]), (48_000 + 480 + 4800, 0, [0x80, 60, 0])]);
    }

    #[test]
    fn live_midi_reaches_only_tracks_whose_input_hears_its_port_and_channel() {
        let mut p = Project { metronome: false, ..Default::default() };
        for input in [daw_core::Input::Midi { device: Some("Keys".into()), channel: 2 }, daw_core::Input::Audio { channel: 0, stereo: false }] {
            let mut t = p.new_track();
            t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
            (t.armed, t.input) = (true, input);
            p.tracks.push(t);
        }
        let (mut engine, mut proc) = Engine::offline(&p, 48_000);
        engine.sync(&p, |_| None);
        engine.play();
        run(&mut proc, 480);
        let keys = daw_core::midi_port_key("Keys");
        let mut heard = |port: u32, status: u8| {
            engine.midi_in.lock().unwrap().push(LiveMidi { wide_cents: 0, range: 48, track: 0, port, message: [status, 60, 100] }).unwrap();
            let loud = peak(&run(&mut proc, 4800)) > 0.05;
            engine.midi_in.lock().unwrap().push(LiveMidi { wide_cents: 0, range: 48, track: 0, port, message: [status - 0x10, 60, 0] }).unwrap();
            run(&mut proc, 24_000);
            loud
        };
        assert!(!heard(daw_core::midi_port_key("Pads"), 0x91), "another port isn't heard");
        assert!(!heard(keys, 0x90), "nor another channel");
        assert!(heard(keys, 0x91), "its port on its channel is");
        assert!(heard(0, 0x91), "and the app's own MIDI");
    }
}
