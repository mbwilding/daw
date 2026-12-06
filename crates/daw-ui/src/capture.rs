//! Capturing a block as a neural model: play a test signal through it offline (with up to two
//! knobs swept for a conditioned model), train a NAM WaveNet on what comes back, keep the
//! `.nam` with this person's captures, and put an Amp playing it beside the block. All of it
//! runs on a thread of its own that talks to the UI thread over a channel.

use crate::app::State;
use crate::kit::Gesture;
use daw_core::flow::{self, From};
use daw_core::fx::Builtin;
use daw_core::{FxSlot, TrackId};
use daw_dsp::nam::train;
use daw_engine::capture::{Knob, Recording};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// How big a model to train: bigger sounds closer and costs more to train and play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Nano,
    #[default]
    Feather,
    Lite,
    Standard,
}

impl Size {
    pub const ALL: [Size; 4] = [Size::Nano, Size::Feather, Size::Lite, Size::Standard];

    pub fn name(self) -> &'static str {
        match self {
            Size::Nano => "Nano",
            Size::Feather => "Feather",
            Size::Lite => "Lite",
            Size::Standard => "Standard",
        }
    }

    fn train(self) -> train::Size {
        match self {
            Size::Nano => train::Size::Nano,
            Size::Feather => train::Size::Feather,
            Size::Lite => train::Size::Lite,
            Size::Standard => train::Size::Standard,
        }
    }
}

/// What the captured gear is, in NAM's words for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Gear {
    #[default]
    Amp,
    Pedal,
    PedalAmp,
    AmpCab,
    AmpPedalCab,
    Preamp,
    Studio,
}

impl Gear {
    pub const ALL: [Gear; 7] = [Gear::Amp, Gear::Pedal, Gear::PedalAmp, Gear::AmpCab, Gear::AmpPedalCab, Gear::Preamp, Gear::Studio];

    pub fn name(self) -> &'static str {
        match self {
            Gear::Amp => "Amp",
            Gear::Pedal => "Pedal",
            Gear::PedalAmp => "Pedal into amp",
            Gear::AmpCab => "Amp and cab",
            Gear::AmpPedalCab => "Pedal, amp and cab",
            Gear::Preamp => "Preamp",
            Gear::Studio => "Studio gear",
        }
    }

    /// Whether the gear takes in a cab, so the model needs none after it.
    pub fn has_cab(self) -> bool {
        matches!(self, Gear::AmpCab | Gear::AmpPedalCab)
    }

    /// The `gear_type` NAM's files use.
    pub fn nam(self) -> &'static str {
        match self {
            Gear::Amp => "amp",
            Gear::Pedal => "pedal",
            Gear::PedalAmp => "pedal_amp",
            Gear::AmpCab => "amp_cab",
            Gear::AmpPedalCab => "amp_pedal_cab",
            Gear::Preamp => "preamp",
            Gear::Studio => "studio",
        }
    }
}

/// A knob swept through a capture: a parameter of the block, the settings it takes, the name
/// and range the model's file gives it, and where it starts, 0 to 1 across the range. `unit`
/// and `display` are what the knob read on the block, kept in the model so its knob reads the
/// same: (0 to 1 across the range, reading) at points along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub param: u32,
    pub name: String,
    pub values: Vec<f64>,
    pub range: (f64, f64),
    pub start: f32,
    pub unit: Option<String>,
    pub display: Vec<(f32, f32)>,
}

/// A reading as a plugin shows it, such as "-6.0 dB" or "1.2 kHz": the number and its unit,
/// kilohertz brought to hertz so readings across a knob agree.
pub fn reading(text: &str) -> Option<(f32, String)> {
    let t = text.trim().replace('\u{2212}', "-");
    let end = t.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0))).map_or(t.len(), |(i, _)| i);
    let v: f32 = t[..end].parse().ok()?;
    let unit = t[end..].trim();
    Some(match unit {
        "kHz" | "khz" | "KHz" => (v * 1000.0, "Hz".into()),
        "s" | "sec" => (v * 1000.0, "ms".into()),
        u => (v, u.to_string()),
    })
}

/// The readings at `points`, each 0 to 1 along a knob with the text shown there, and their unit, when
/// every one reads as a number in the same unit.
pub fn readings(points: impl Iterator<Item = (f32, Option<String>)>) -> Option<(Option<String>, Vec<(f32, f32)>)> {
    let mut unit: Option<String> = None;
    let mut out = Vec::new();
    for (t, text) in points {
        let (v, u) = reading(text.as_deref()?)?;
        if unit.as_ref().is_some_and(|w| *w != u) {
            return None;
        }
        unit = Some(u);
        out.push((t, v));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    (out.len() >= 2).then(|| (unit.filter(|u| !u.is_empty()), out))
}

/// What to capture and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub owner: Option<TrackId>,
    /// The block, by id.
    pub fx: u32,
    pub name: String,
    pub gear: Gear,
    pub bass: bool,
    pub size: Size,
    /// Seconds of signal per knob setting.
    pub secs: f32,
    pub epochs: usize,
    pub knobs: Vec<Sweep>,
    /// The most knob settings to play, each a whole pass of the signal.
    pub passes: usize,
    /// Recordings of real playing, dry from the instrument, played in place of the strings made
    /// here: a stretch of them each pass, and their end held out to judge the model by.
    pub di: Vec<PathBuf>,
    /// Capture the chain from its start through the block as one, as a full rig is: pedals,
    /// amp and cab in one model.
    pub chain: bool,
    /// Capture gear patched between the audio device's output and input instead of a block;
    /// the model plays in the Amp `fx` names, or a new one at the end of the chain.
    pub hardware: Option<crate::reamp::Loop>,
}

impl Setup {
    /// Capturing the block `fx` in the chain of `owner` as `name`, the rest as a first capture
    /// usually goes.
    pub fn new(owner: Option<TrackId>, fx: u32, name: String) -> Setup {
        Setup { owner, fx, name, gear: Gear::Amp, bass: false, size: Size::Feather, secs: 120.0, epochs: 40, knobs: Vec::new(), passes: daw_engine::capture::MOST_PASSES, di: Vec::new(), chain: false, hardware: None }
    }
}

pub enum Status {
    Recording(f32),
    /// Playing a test tone through gear on a loop, to check its level.
    Checking,
    /// Timing the loop's round trip.
    Timing,
    /// Playing the signal through the loop, this far through.
    Playing(f32),
    Training { epoch: usize, of: usize, esr: f32 },
}

pub(crate) enum Msg {
    Status(Status),
    Signal(daw_dsp::capture::Signal),
    Done(Result<(PathBuf, f32), String>),
}

pub struct Job {
    pub setup: Setup,
    pub status: Status,
    pub(crate) rx: Receiver<Msg>,
    pub(crate) cancel: Arc<AtomicBool>,
    /// How far a capture through the loop has got before it trains.
    pub(crate) legs: Option<crate::reamp::Legs>,
    /// Kept for the training thread a capture through the loop starts later.
    pub(crate) tx: Option<Sender<Msg>>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// How far along it is, 0 to 1, and what it's doing.
    pub fn progress(&self) -> (f32, String) {
        match self.status {
            Status::Recording(p) => (0.1 * p, format!("Recording {}", self.setup.name)),
            Status::Checking => (0.0, format!("Checking the level for {}", self.setup.name)),
            Status::Timing => (0.01, format!("Timing the loop for {}", self.setup.name)),
            Status::Playing(p) => (0.02 + 0.08 * p, format!("Playing the signal through {}", self.setup.name)),
            Status::Training { epoch, of, esr } => (0.1 + 0.9 * epoch as f32 / of.max(1) as f32, format!("Training {} · epoch {epoch} of {of} · error {:.4}", self.setup.name, esr)),
        }
    }
}


impl State {
    /// Start capturing the block `setup` names. Refused while another capture runs.
    pub fn start_capture(&mut self, setup: Setup) -> Result<(), String> {
        if self.capture.is_some() {
            return Err("a capture is already running".into());
        }
        if setup.hardware.is_some() {
            return self.start_loop_capture(setup);
        }
        self.capture_plugins();
        let chain = self.chain(setup.owner).to_vec();
        let k = chain.iter().position(|f| f.id == setup.fx).ok_or("that block isn't in the chain")?;
        let blocks: Vec<FxSlot> = if setup.chain {
            let mut c = chain[..=k].to_vec();
            c[k].bypass = false;
            c
        } else {
            vec![FxSlot { bypass: false, inputs: Vec::new(), out: false, ..chain[k].clone() }]
        };
        if blocks.iter().any(|f| f.plays_notes() && !f.bypass) {
            return Err("an instrument can't be captured; capture the effects after it".into());
        }
        if setup.knobs.len() > daw_core::fx::AMP_KNOBS {
            return Err(format!("sweep at most {} knobs", daw_core::fx::AMP_KNOBS));
        }
        let mut setup = setup;
        if setup.chain && !setup.gear.has_cab() && blocks.iter().any(|f| !f.bypass && matches!(f.builtin, Some(Builtin::Cab(_)))) {
            setup.gear = if blocks.iter().filter(|f| !f.bypass).count() > 2 { Gear::AmpPedalCab } else { Gear::AmpCab };
        }
        let dir = crate::views::amp_model::library().ok_or("there's nowhere to keep captures")?;
        let rate = self.engine.as_ref().map_or(48_000, |e| e.info().sample_rate).clamp(44_100, 48_000);
        let catalog = self.catalog.clone();
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let run = setup.clone();
        std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || {
                let done = capture(&run, &blocks, rate, &catalog, &dir, &tx, &stop);
                let _ = tx.send(Msg::Done(done));
            })
            .map_err(|e| e.to_string())?;
        self.capture = Some(Job { setup, status: Status::Recording(0.0), rx, cancel, legs: None, tx: None });
        Ok(())
    }

    /// Take news from a running capture, and on finishing put its model beside the block.
    /// Returns whether anything changed.
    pub fn capture_poll(&mut self) -> bool {
        let Some(job) = self.capture.as_mut() else {
            if let Some(e) = self.engine.as_mut().filter(|e| e.reamping()) {
                e.reamped();
            }
            return false;
        };
        let mut changed = false;
        while let Ok(msg) = job.rx.try_recv() {
            changed = true;
            match msg {
                Msg::Status(st) => job.status = st,
                Msg::Signal(signal) => {
                    if let Some(l) = job.legs.as_mut() {
                        l.signal = Some(signal);
                    }
                }
                Msg::Done(result) => {
                    let setup = self.capture.take().map(|j| j.setup);
                    if let Some(setup) = setup {
                        match result {
                            Ok((path, esr)) => self.place_capture(&setup, &path, esr),
                            Err(e) => self.notice = Some(format!("The capture of {} didn't finish: {e}", setup.name)),
                        }
                    }
                    return true;
                }
            }
        }
        changed | self.loop_poll()
    }

    /// Put an Amp playing `path` straight after the captured block, and bypass the block, so
    /// switching between them compares the two. One undo step.
    fn place_capture(&mut self, setup: &Setup, path: &std::path::Path, esr: f32) {
        if setup.hardware.is_some() {
            let amp = self.chain(setup.owner).iter().position(|f| f.id == setup.fx && matches!(f.builtin, Some(Builtin::Amp(_))));
            let k = amp.unwrap_or_else(|| {
                self.add_fx(setup.owner, "Amp");
                self.chain(setup.owner).len().saturating_sub(1)
            });
            if let Err(e) = self.set_amp_model(setup.owner, k, path) {
                self.notice = Some(format!("Kept the capture at {}, but couldn't play it: {e}", path.display()));
                return;
            }
            self.fx_focus = Some(k);
            self.notice = Some(format!("Captured {} (error {esr:.4})", setup.name));
            return;
        }
        let Some(k) = self.chain(setup.owner).iter().position(|f| f.id == setup.fx) else {
            self.notice = Some(format!("Kept the capture at {}, but its block has gone", path.display()));
            return;
        };
        let mut amp = FxSlot::builtin(Builtin::new("Amp").unwrap_or(Builtin::Amp(Default::default())));
        amp.name = setup.name.clone();
        amp.model = Some(path.to_path_buf());
        let at = std::cell::Cell::new(None);
        self.change_chain(setup.owner, &format!("Capture {}", setup.name), Gesture::Step, |fx| {
            let to = (k + 1..fx.len()).find(|&j| flow::sources(fx, j).any(|(f, _)| f == From::Slot(k)));
            let i = flow::insert(fx, From::Slot(k), to, amp);
            let captured = if setup.chain { 0..k + 1 } else { k..k + 1 };
            for b in &mut fx[captured] {
                b.bypass = true;
            }
            at.set(Some(i));
        });
        self.fx_focus = at.get();
        let what = if setup.chain { "the chain it stands for is" } else { "the original is" };
        self.notice = Some(format!("Captured {} (error {esr:.4}); {what} bypassed beside it", setup.name));
    }
}

fn send(tx: &Sender<Msg>, st: Status) {
    let _ = tx.send(Msg::Status(st));
}

fn capture(setup: &Setup, blocks: &[FxSlot], rate: u32, catalog: &daw_engine::daw_host::Catalog, dir: &std::path::Path, tx: &Sender<Msg>, stop: &AtomicBool) -> Result<(PathBuf, f32), String> {
    let low = if setup.bass { 41.2 } else { 82.4 };
    let di = playing(&setup.di, rate)?;
    let signal = |pass| daw_dsp::capture::signal(rate as f32, setup.secs, low, &di, pass);
    let knobs: Vec<Knob> = setup.knobs.iter().map(|k| Knob { fx: setup.fx, param: k.param, values: k.values.clone() }).collect();
    let recording = daw_engine::capture::record(blocks, signal, rate, catalog, &knobs, setup.passes, |p| send(tx, Status::Recording(p)))?;
    if stop.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let json = learn(setup, signal, &recording, rate, tx, stop)?;
    keep(dir, &setup.name, json)
}

/// Write a trained model's text into `dir` under `name`, answering where it went and its error.
pub(crate) fn keep(dir: &std::path::Path, name: &str, (text, esr): (String, f32)) -> Result<(PathBuf, f32), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = crate::views::amp_model::unused(dir, name);
    std::fs::write(&path, text).map_err(|e| format!("can't write {}: {e}", path.display()))?;
    Ok((path, esr))
}

/// The DI recordings at `rate`, mono, one after another with a breath between.
pub(crate) fn playing(paths: &[PathBuf], rate: u32) -> Result<Vec<f32>, String> {
    let mut out = Vec::new();
    for path in paths {
        let clip = daw_media::decode(path, rate).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        let mut frames = vec![0.0f32; clip.frames() * 2];
        clip.read(0, &mut frames);
        out.extend(frames.as_chunks::<2>().0.iter().map(|f| 0.5 * (f[0] + f[1])));
        out.resize(out.len() + rate as usize / 4, 0.0);
    }
    Ok(out)
}

/// The recording laid out for training: every pass's trained part, then every pass's held out
/// part, so one range holds out all of them. Each knob plays 0 to 1 across its range, as the
/// Amp's knobs do.
fn dataset(setup: &Setup, signal: impl Fn(usize) -> daw_dsp::capture::Signal, rec: &Recording) -> (Vec<f32>, Vec<f32>, Vec<Vec<f32>>, std::ops::Range<usize>) {
    let first = signal(0);
    let len = first.audio.len();
    let (held, _) = first.validation;
    let parts = || rec.passes.iter().enumerate().map(move |(i, p)| (i, p, 0..held)).chain(rec.passes.iter().enumerate().map(move |(i, p)| (i, p, held..len)));
    let mut input = Vec::with_capacity(rec.output.len());
    let mut target = Vec::with_capacity(rec.output.len());
    let mut knobs = vec![Vec::with_capacity(rec.output.len()); setup.knobs.len()];
    for (i, pass, span) in parts() {
        let at = i * len;
        input.extend_from_slice(&signal(i).audio[span.clone()]);
        target.extend_from_slice(&rec.output[at + span.start..at + span.end]);
        for ((row, k), &v) in knobs.iter_mut().zip(&setup.knobs).zip(pass) {
            let (lo, hi) = k.range;
            let x = ((k.values[v] - lo) / (hi - lo).max(1e-12)).clamp(0.0, 1.0) as f32;
            row.resize(row.len() + span.len(), x);
        }
    }
    let validation = held * rec.passes.len()..input.len();
    (input, target, knobs, validation)
}

/// Train a model on the recording, answering its file's text and its error on the held out part.
pub(crate) fn learn(setup: &Setup, signal: impl Fn(usize) -> daw_dsp::capture::Signal, rec: &Recording, rate: u32, tx: &Sender<Msg>, stop: &AtomicBool) -> Result<(String, f32), String> {
    let (input, target, knobs, validation) = dataset(setup, signal, rec);
    let data = train::Dataset { input: &input, target: &target, knobs: knobs.iter().map(Vec::as_slice).collect(), validation };
    let meta = daw_dsp::nam::Metadata {
        name: Some(setup.name.clone()),
        modeled_by: Some("daw".into()),
        gear_type: Some(setup.gear.nam().into()),
        knobs: setup.knobs.iter().map(|k| daw_dsp::nam::Knob { default: Some(k.start), unit: k.unit.clone(), display: k.display.clone(), ..daw_dsp::nam::Knob::new(k.name.clone(), 0.0, 1.0) }).collect(),
        ..Default::default()
    };
    let cfg = train::TrainConfig { size: setup.size.train(), epochs: setup.epochs, sample_rate: rate as f64, esr: true, pre_weight: 1.0, ..Default::default() };
    let of = setup.epochs;
    let trained = train::train(&cfg, &data, &meta, |p| {
        if let Some(esr) = p.esr {
            send(tx, Status::Training { epoch: p.epoch + 1, of, esr });
        }
        !stop.load(Ordering::Relaxed)
    })?;
    if stop.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    Ok((trained.to_nam_json(), trained.esr()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugins_readings_give_a_knob_its_unit() {
        assert_eq!(reading("-6.0 dB"), Some((-6.0, "dB".into())));
        assert_eq!(reading("\u{2212}12 dB"), Some((-12.0, "dB".into())));
        assert_eq!(reading("1.5 kHz"), Some((1500.0, "Hz".into())));
        assert_eq!(reading("7.5"), Some((7.5, String::new())));
        assert_eq!(reading("Off"), None);
        let points = |texts: &[&str]| texts.iter().enumerate().map(|(i, t)| (i as f32 / (texts.len() - 1) as f32, Some(t.to_string()))).collect::<Vec<_>>().into_iter();
        assert_eq!(readings(points(&["200 Hz", "800 Hz", "3.2 kHz"])), Some((Some("Hz".into()), vec![(0.0, 200.0), (0.5, 800.0), (1.0, 3200.0)])));
        assert_eq!(readings(points(&["0", "5", "10"])), Some((None, vec![(0.0, 0.0), (0.5, 5.0), (1.0, 10.0)])), "numbers with no unit still read as the gear did");
        assert_eq!(readings(points(&["0 dB", "Off"])), None);
        assert_eq!(readings(points(&["0 dB", "5 ms"])), None, "readings that disagree say nothing");
        let drive = crate::views::capture_bar::sweep_of(&Builtin::new("Saturation").unwrap(), 0).unwrap();
        assert_eq!(drive.unit.as_deref(), Some("dB"), "a built-in's knob keeps its unit");
    }

    #[test]
    fn a_whole_chain_captures_as_one_model_and_its_blocks_are_bypassed_beside_it() {
        let dir = std::env::temp_dir().join(format!("daw-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[0].id);
        s.add_fx(id, "Saturation");
        s.add_fx(id, "Cab");
        let cab = s.chain(id)[1].id;
        s.start_capture(Setup { chain: true, ..Setup::new(id, cab, "Rig".into()) }).unwrap();
        let job = s.capture.take().unwrap();
        job.cancel();
        assert_eq!(job.setup.gear, Gear::AmpCab, "a chain with its cab is a full rig");
        let setup = Setup { size: Size::Nano, secs: 20.0, epochs: 1, ..job.setup.clone() };
        let blocks = s.chain(id).to_vec();
        let (path, esr) = capture(&setup, &blocks, 48_000, &Default::default(), &dir, &channel().0, &AtomicBool::new(false)).unwrap();
        assert!(esr.is_finite());
        assert!(daw_engine::models::about(&path).unwrap().cab, "the model says its cab is in it");
        s.place_capture(&setup, &path, esr);
        let chain = s.chain(id);
        assert_eq!(chain.len(), 3);
        assert!(chain[0].bypass && chain[1].bypass, "every block it stands for is bypassed");
        assert_eq!(chain[2].model.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_capture_records_a_block_trains_on_it_and_writes_a_model_that_loads() {
        let dir = std::env::temp_dir().join(format!("daw-capture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let block = FxSlot::builtin(Builtin::new("Saturation").unwrap());
        let b = block.builtin.unwrap();
        let drive = crate::views::capture_bar::sweep_of(&b, 0).map(|w| Sweep { values: vec![w.values[0], w.values[4]], ..w }).unwrap();
        let setup = Setup { gear: Gear::Pedal, size: Size::Nano, secs: 20.0, epochs: 2, knobs: vec![drive], ..Setup::new(None, 1, "Sat/test".into()) };
        let (tx, rx) = channel();
        let block = FxSlot { id: 1, ..block };
        let (path, esr) = capture(&setup, &[block], 48_000, &Default::default(), &dir, &tx, &AtomicBool::new(false)).unwrap();
        assert!(esr.is_finite() && esr < 1.5, "{esr}");
        assert_eq!(path.file_name().unwrap(), "Sat_test.nam");
        let statuses: Vec<_> = rx.try_iter().collect();
        assert!(statuses.iter().any(|m| matches!(m, Msg::Status(Status::Training { epoch: 2, of: 2, .. }))));
        let model = daw_dsp::nam::Model::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(model.inputs(), 2, "the drive knob is an input");
        assert_eq!(model.metadata().knobs[0].name, "Drive");
        assert_eq!(model.metadata().gear_type.as_deref(), Some("pedal"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "slow: run in release"]
    fn a_default_capture_of_a_saturator_sounds_close() {
        let dir = std::env::temp_dir().join(format!("daw-capture-q-{}", std::process::id()));
        let block = FxSlot { id: 1, ..FxSlot::builtin(Builtin::new("Saturation").unwrap()) };
        let setup = Setup { gear: Gear::Pedal, ..Setup::new(None, 1, "Sat".into()) };
        let started = std::time::Instant::now();
        let (_, esr) = capture(&setup, &[block], 48_000, &Default::default(), &dir, &channel().0, &AtomicBool::new(false)).unwrap();
        eprintln!("ESR {esr:.5} in {:.1} s", started.elapsed().as_secs_f32());
        let _ = std::fs::remove_dir_all(dir);
        assert!(esr < 0.02, "{esr}");
    }
}
