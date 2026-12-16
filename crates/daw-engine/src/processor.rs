use crate::graph::{Graph, MAX_BLOCK};
use daw_core::SendMode;
use crate::midi_out::OutMidi;
use crate::record::{Anchor, MAX_INPUTS};
use crate::stretch::Span;
use daw_media::{Clip, PAGE};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

/// Manual transport and master play rate automation share the same range.
pub const MIN_RATE: f32 = daw_core::automation::RATE_MIN as f32;
pub const MAX_RATE: f32 = daw_core::automation::RATE_MAX as f32;

/// How many device output pairs the graph plays to: past the last the master or a track uses.
fn out_used(g: &crate::graph::Graph) -> usize {
    let master = g.master_outs.iter().rposition(Option::is_some).map_or(0, |k| k + 1);
    g.nodes.iter().flat_map(|n| &n.hw).map(|h| h.0 + 1).fold(master, usize::max)
}

pub enum Command {
    Graph(Box<Graph>, bool),
    /// A plugin started again for its track's channels, for the stage of the running graph
    /// it was taken from. The box goes back empty, to be freed off the audio thread.
    Install(u64, Box<Option<daw_host::Processor>>),
    Mix(Box<crate::graph::Mix>),
    Chain(Box<crate::graph::ChainPatch>, bool),
    Strip { generation: u64, node: usize, stage: daw_core::strip::Stage, gain: daw_core::strip::Gains },
    ItemGain { generation: u64, node: usize, region: usize, gain: f32 },
    Play(Lead),
    Pause,
    Stop,
    Seek(i64),
    Preview(Option<Arc<Clip>>),
    Reamp(Box<crate::reamp::Out>),
    /// Stretchers for the running graph's tracks, as a play rate keeping the pitch needs.
    Voices(Box<crate::stretch::TopUp>),
}

/// What plays before the transport rolls from where it is, in frames: the project from
/// earlier, then the click alone, as the pre-roll and count-in do. Stopping comes back
/// to where it was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lead {
    pub pre_roll: i64,
    pub count_in: i64,
}

/// A MIDI message for live tracks, or for one track when `track` isn't zero.
#[derive(Clone, Copy, Debug)]
pub struct LiveMidi {
    pub wide_cents: i16,
    /// Physical member pitch range. Zero selects ordinary MIDI.
    pub range: u8,
    pub track: u64,
    /// The input port it came in on, as [`daw_core::midi_port_key`], or 0 from the app.
    pub port: u32,
    pub message: [u8; 3],
}

/// A note message captured for a track, at the stream's clock; `live` when it came from a MIDI
/// input rather than the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Captured {
    pub clock: i64,
    pub live: bool,
    pub message: [u8; 3],
    /// The song's position then, in quarter notes, and whether it was playing.
    pub beats: f64,
    pub playing: bool,
}

/// Anything the audio thread lets go of, sent back to be dropped elsewhere.
pub enum Garbage {
    Graph(Box<Graph>),
    Plugin(#[allow(dead_code)] Box<Option<daw_host::Processor>>),
    Chain(#[allow(dead_code)] Box<crate::graph::ChainPatch>),
    Mix(#[allow(dead_code)] Box<crate::graph::Mix>),
    Clip(#[allow(dead_code)] Arc<Clip>),
    Reamp(#[allow(dead_code)] Box<crate::reamp::Out>),
    Voices(Box<crate::stretch::TopUp>),
}

/// The most channels the master carries.
pub const MASTER_CHANNELS: usize = daw_core::chans::MAX_CHANNELS as usize;

/// What the audio thread reports to the UI. Peaks are the maximum since the UI last read.
#[derive(Clone, Debug)]
pub struct Feed {
    pub generation: u64,
    pub pos: i64,
    /// Presentation clock for display only. Recording and automation use the transport.
    pub presentation: Option<Presentation>,
    /// How many seeks `pos` has taken in, to tell one from before the latest.
    pub seeks: u64,
    pub playing: bool,
    pub tracks: Vec<[f32; 2]>,
    pub master: [f32; 2],
    /// The master's peak on each of its channels, as many as `master_channels`.
    pub master_wide: [f32; MASTER_CHANNELS],
    pub master_channels: usize,
    pub load: f32,
    pub dsp_frames: usize,
    pub threads: usize,
    pub underruns: u64,
    pub previewing: bool,
    /// Missing stream reads and buffered playback underruns since the engine started.
    pub misses: u64,
    /// Each track's peaks before its fader, pan and polarity.
    pub pre: Vec<[f32; 2]>,
    /// Each track's sums of squares since the UI last read, after the fader then before it:
    /// left, right, pre-fader left, pre-fader right. Divided by `frames` they're mean squares.
    pub power: Vec<[f32; 4]>,
    pub frames: u32,
}

impl Default for Feed {
    fn default() -> Self {
        Self { generation: 0, pos: 0, presentation: None, seeks: 0, playing: false, tracks: Vec::new(), master: [0.0; 2], master_wide: [0.0; MASTER_CHANNELS], master_channels: 2, load: 0.0, dsp_frames: 0, threads: 0, underruns: 0, previewing: false, misses: 0, pre: Vec::new(), power: Vec::new(), frames: 0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Presentation {
    at: Instant,
    frame: f64,
    speed: f64,
    limit: usize,
}

impl Presentation {
    fn position(self, elapsed_frames: f64) -> f64 {
        self.frame + self.speed * elapsed_frames.min(self.limit as f64)
    }
}

/// Map device frames back to source frames across loops and play-rate changes.
/// Storage is reserved before audio starts. A steady transport needs just one entry.
struct Playhead(std::collections::VecDeque<(i64, f64, f64)>);

impl Playhead {
    fn new() -> Self {
        Self(std::collections::VecDeque::with_capacity(4096))
    }

    fn note(&mut self, clock: i64, span: Span<'_>) {
        let pos = span.time(0);
        let speed = span.rate();
        if let Some(&(from, start, pace)) = self.0.back()
            && pace == speed && (start + (clock - from) as f64 * pace - pos).abs() < 1e-6 {
            return;
        }
        if self.0.len() == self.0.capacity() {
            self.0.pop_front();
        }
        self.0.push_back((clock, pos, speed));
    }

    fn at(&self, clock: i64, at: Instant, frames: usize) -> Option<Presentation> {
        let next = self.0.partition_point(|&(from, _, _)| from <= clock);
        let &(from, pos, speed) = self.0.get(next.saturating_sub(1))?;
        let limit = self.0.get(next).map_or(frames, |&(end, _, _)| frames.min((end - clock) as usize));
        Some(Presentation { at, frame: pos + (clock - from).max(0) as f64 * speed, speed: if clock < from { 0.0 } else { speed }, limit })
    }
}

impl Feed {
    /// Timeline seconds reaching the speakers, interpolated only within the current buffer.
    pub fn audible_secs(&self, rate: f64) -> f64 {
        self.presentation.map_or(self.pos as f64, |p| p.position(p.at.elapsed().as_secs_f64() * rate)) / rate
    }

    /// Current audible timeline speed, including play-rate automation and pre-roll.
    pub fn audible_speed(&self) -> Option<f64> {
        self.presentation.map(|p| p.speed)
    }

    /// A feed with room for `tracks` tracks' levels.
    pub(crate) fn with_room(tracks: usize) -> Self {
        let mut feed = Self::default();
        Levels::new(tracks).swap(&mut feed);
        feed
    }

    /// Track `i`'s mean squares since the UI last read, after its fader or before it.
    pub fn mean_square(&self, i: usize, pre_fader: bool) -> [f32; 2] {
        let Some(p) = self.power.get(i) else { return [0.0; 2] };
        let k = if pre_fader { 2 } else { 0 };
        let n = self.frames.max(1) as f32;
        [p[k] / n, p[k + 1] / n]
    }
}

/// Each track's levels by slot, as [`Feed`] carries them: peaks after the fader and before
/// it, and sums of squares.
#[derive(Clone, Debug, Default)]
pub struct Levels {
    pub tracks: Vec<[f32; 2]>,
    pub pre: Vec<[f32; 2]>,
    pub power: Vec<[f32; 4]>,
}

impl Levels {
    pub fn new(n: usize) -> Self {
        Self { tracks: vec![[0.0; 2]; n], pre: vec![[0.0; 2]; n], power: vec![[0.0; 4]; n] }
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    fn clear(&mut self) {
        self.tracks.fill([0.0; 2]);
        self.pre.fill([0.0; 2]);
        self.power.fill([0.0; 4]);
    }

    /// Trade storage with `feed`, without allocating.
    fn swap(&mut self, feed: &mut Feed) {
        std::mem::swap(&mut self.tracks, &mut feed.tracks);
        std::mem::swap(&mut self.pre, &mut feed.pre);
        std::mem::swap(&mut self.power, &mut feed.power);
    }

    /// Take slot `from` of `old` into slot `to`.
    fn carry(&mut self, to: usize, old: &Levels, from: usize) {
        if let (Some(t), Some(&f)) = (self.tracks.get_mut(to), old.tracks.get(from)) {
            *t = f;
            self.pre[to] = old.pre[from];
            self.power[to] = old.power[from];
        }
    }
}

pub(crate) struct Shared {
    pub fresh: AtomicBool,
    pub stop: AtomicBool,
    pub awake: AtomicBool,
    pub reset_analysis: AtomicBool,
    /// Frames the device asks for per callback.
    pub frames: AtomicU32,
    pub pos: AtomicI64,
    /// The longest block since the engine last asked, as a share of its time, in `f32` bits.
    pub worst: AtomicU32,
    pub preview_at: AtomicUsize,
    /// Counts finished process calls, so the disk thread knows when evicted pages are unused.
    pub cycles: AtomicU64,
    pub anchor: Anchor,
    pub in_channels: AtomicU32,
    /// Input peaks as f32 bits, the maximum since the UI last read.
    pub input_peaks: [AtomicU32; MAX_INPUTS],
    pub tuner: crate::tuner::Tap,
    pub monitoring: AtomicBool,
    /// Some track is armed, so input levels are worth waking the UI for.
    pub metering: AtomicBool,
    pub recording: AtomicBool,
    /// How fast the project plays, as f32 bits, as the play rate: 1 is as written.
    pub rate: AtomicU32,
    /// Playing faster or slower keeps the pitch rather than shifting it as tape would.
    pub keep_pitch: AtomicBool,
    /// How fast the timeline is moving now, as f32 bits: the rate, or the play rate lane's
    /// value at the playhead while rolling, so input lands where it was heard.
    pub moving: AtomicU32,
    pub capturing: AtomicBool,
    pub rec_start: AtomicI64,
    /// The frame of the monitoring ring the recording's first input frame came in at.
    pub rec_mix_start: AtomicI64,
    /// A recording wants what input FX give, so the processor hands it to the writer.
    pub printing: AtomicBool,
    pub overruns: AtomicU64,
    /// Input and output device xruns since opening the engine.
    pub dropouts: AtomicU64,
    /// Input xruns during the current recording.
    pub recording_dropouts: AtomicU64,
    pub input_errors: AtomicU64,
    pub output_errors: AtomicU64,
    /// The device asked to be opened again, as ASIO drivers do after their settings change.
    pub reopen: AtomicBool,
    /// Callbacks that found the audio worked out ahead had run dry.
    pub starved: AtomicU64,
    /// Keep live MIDI played while rolling, for recording.
    pub midi_recording: AtomicBool,
    /// The track whose note messages are captured with the stream's clock, live ones and its
    /// own, or 0 for none.
    pub capture_track: AtomicU64,
    pub epoch: Instant,
    /// The output clock against `epoch`: frames processed, and when the first of the latest
    /// buffer plays, in nanoseconds.
    pub out_anchor: Anchor,
    /// The output frame a loop through gear started playing at, or `i64::MIN` before it has.
    pub reamp_clock: AtomicI64,
    /// The effect whose output the UI follows: [`watch_code`], or 0 for none.
    pub watch: AtomicU64,
    /// The watched effect's gain changes in dB as f32 bits, and how many it has.
    pub changes: [AtomicU32; daw_dsp::METERS],
    pub change_count: AtomicU32,
    /// The loudest peak going into the watched effect's detector since the UI last looked,
    /// as f32 bits: its key when keyed, else its input.
    pub watch_in: AtomicU32,
    /// The loudest peak out of the watched effect on each channel since the UI last looked.
    pub watch_out: [AtomicU32; 2],
    /// The watched chain's input peak and each of its slots' output peaks, for its graph.
    pub flow_in: FlowTap,
    pub flow_out: Box<[FlowTap]>,
    pub flow_routes: crate::flow::Routes,
    /// The watched effect's modulation sources' outputs as f32 bits, two to a source.
    pub mod_out: [AtomicU32; 2 * daw_core::modulation::SOURCES],
    /// Start the watched effect's loudness readings again, now, or whenever playback starts;
    /// or hold them where they are.
    pub reset_watch: AtomicBool,
    pub auto_reset_watch: AtomicBool,
    pub pause_watch: AtomicBool,
    /// Packed analyzer settings: which of the watched effect's signals to send and how the
    /// analyzer measures them.
    pub analyzer: AtomicU32,
    /// A second signal the UI compares the watched effect's with: [`watch_code`] of an effect,
    /// or with [`OUT`] for a track's output after its chain, or 0 for none.
    pub other: AtomicU64,
    /// The loudest peak of each of the watched Synthesizer's mixer channels on each side since
    /// the UI last looked.
    pub synth_meters: [AtomicU32; 2 * daw_core::synthesizer::STRIPS],
    /// The watched synthesizer's mixer channels' squares summed over the frames since the UI
    /// last read them, and those frames, for RMS readings.
    pub synth_power: [AtomicU32; 2 * daw_core::synthesizer::STRIPS],
    pub synth_frames: AtomicU32,
    /// Where a scrub or jog of a short looped segment is heading, in timeline frames as f64
    /// bits, or NaN when nothing scrubs; and which of [`ScrubMode`] it is.
    pub scrub_to: AtomicU64,
    pub scrub_mode: AtomicU32,
}

/// The slot of a [`watch_code`] meaning the end of the chain rather than one effect.
pub(crate) const OUT: usize = u32::MAX as usize;

/// Packs a watched effect: the track's position (`None` for the master) and the chain slot.
/// How many of a chain's slots report their level to its graph.
pub const FLOW_SLOTS: usize = 64;

/// The signed peak in each of 32 intervals of the most recent stereo
/// block. Both channels contribute, including out-of-phase stereo. This
/// replaces the meter scan, with no queue, lock or allocation in process().
#[derive(Default)]
pub(crate) struct FlowTap {
    peak: AtomicU32,
    samples: [AtomicU32; 32],
}

impl FlowTap {
    fn publish(&self, buf: &[f32]) {
        let frames = buf.len() / 2;
        if frames == 0 { return; }
        self.publish_wave(std::array::from_fn(|i| {
            let start = frames * i / 32;
            let end = (frames * (i + 1) / 32).max(start + 1);
            buf[2 * start..2 * end].iter().copied()
                .fold(0.0_f32, |v, x| if x.abs() > v.abs() && x.is_finite() { x } else { v })
        }));
    }

    pub(crate) fn publish_wave(&self, wave: [f32; 32]) {
        let mut peak = 0.0_f32;
        for (cell, sample) in self.samples.iter().zip(wave) {
            if sample.abs() > peak.abs() { peak = sample; }
            cell.store(sample.to_bits(), Ordering::Relaxed);
        }
        self.publish_peak(peak);
    }

    pub(crate) fn publish_peak(&self, peak: f32) {
        // Move the sign to the low bit so unsigned max orders finite samples
        // by magnitude and keeps the polarity of a transient between UI ticks.
        self.peak.fetch_max(peak.to_bits().rotate_left(1), Ordering::Release);
    }

    pub(crate) fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Acquire).rotate_right(1))
    }

    pub(crate) fn waveform(&self) -> [f32; 32] {
        std::array::from_fn(|i| f32::from_bits(self.samples[i].load(Ordering::Relaxed)))
    }
}

#[test]
fn cable_waveforms_preserve_sign_and_short_stereo_transients() {
    let tap = FlowTap::default();
    let mut samples = [0.0; 254];
    samples[0] = -0.5;
    samples[1] = 0.5;
    samples[253] = 0.75;
    tap.publish(&samples);
    assert_eq!(tap.take_peak(), 0.75);
    assert_eq!(tap.take_peak(), 0.0);
    assert_eq!(tap.waveform()[0], -0.5);
    assert_eq!(tap.waveform()[31], 0.75);
    tap.publish(&[0.0, -0.25]);
    assert_eq!(tap.waveform(), [-0.25; 32]);
    assert_no_alloc::assert_no_alloc(|| {
        tap.publish(&[0.0, -1.25]);
        tap.publish(&[1.0, 0.0]);
    });
    assert_eq!(tap.take_peak(), -1.25);
    tap.publish(&[0.0; 128]);
    assert_eq!(tap.waveform(), [0.0; 32]);
}

pub(crate) fn watch_code(track: Option<usize>, slot: usize) -> u64 {
    let node = track.map_or(1, |t| t as u64 + 2);
    (node << 32) | slot as u64
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            fresh: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            awake: AtomicBool::new(false),
            reset_analysis: AtomicBool::new(false),
            frames: AtomicU32::new(0),
            pos: AtomicI64::new(0),
            worst: AtomicU32::new(0),
            preview_at: AtomicUsize::new(0),
            cycles: AtomicU64::new(0),
            anchor: Anchor::default(),
            in_channels: AtomicU32::new(0),
            input_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            tuner: Default::default(),
            monitoring: AtomicBool::new(false),
            metering: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            rate: AtomicU32::new(1.0f32.to_bits()),
            keep_pitch: AtomicBool::new(true),
            moving: AtomicU32::new(1.0f32.to_bits()),
            capturing: AtomicBool::new(false),
            rec_start: AtomicI64::new(i64::MIN),
            rec_mix_start: AtomicI64::new(0),
            printing: AtomicBool::new(false),
            overruns: AtomicU64::new(0),
            dropouts: AtomicU64::new(0),
            recording_dropouts: AtomicU64::new(0),
            input_errors: AtomicU64::new(0),
            output_errors: AtomicU64::new(0),
            reopen: AtomicBool::new(false),
            starved: AtomicU64::new(0),
            midi_recording: AtomicBool::new(false),
            capture_track: AtomicU64::new(0),
            epoch: Instant::now(),
            out_anchor: Anchor::default(),
            reamp_clock: AtomicI64::new(i64::MIN),
            watch: AtomicU64::new(0),
            changes: Default::default(),
            change_count: AtomicU32::new(0),
            watch_in: AtomicU32::new(0),
            watch_out: Default::default(),
            flow_in: FlowTap::default(),
            flow_routes: Default::default(),
            flow_out: (0..FLOW_SLOTS).map(|_| FlowTap::default()).collect(),
            mod_out: Default::default(),
            reset_watch: AtomicBool::new(false),
            auto_reset_watch: AtomicBool::new(false),
            pause_watch: AtomicBool::new(false),
            analyzer: AtomicU32::new(crate::analyzer::packed_default()),
            other: AtomicU64::new(0),
            synth_meters: Default::default(),
            synth_power: Default::default(),
            synth_frames: AtomicU32::new(0),
            scrub_to: AtomicU64::new(f64::NAN.to_bits()),
            scrub_mode: AtomicU32::new(0),
        })
    }
}

pub(crate) const PREVIEW_GAIN: f32 = 0.7;

/// Lifts the sustain pedal and stops every note.
const RELEASE: [[u8; 3]; 2] = [[0xB0, 64, 0], [0xB0, 123, 0]];

/// The fade at `frames` into a fade `over` frames long, or none.
#[inline]
fn edge(frames: f64, over: f32, shape: daw_core::Fade) -> f32 {
    if over > 0.0 && (frames as f32) < over { shape.gain(frames as f32 / over) } else { 1.0 }
}

/// The metronome sounding: which voice and how far into it.
struct Click {
    // Output-frame timestamps before plugin delay. The device queue delays
    // music and click together, so only the graph latency belongs here.
    pending: std::collections::VecDeque<(i64, u8)>,
    at: usize,
    voice: usize,
    sample_rate: f32,
}

impl Click {
    /// Start sound `sound` of the metronome's pattern: A is the accent, the others the beat.
    fn trigger(&mut self, sound: u8, spec: &crate::graph::ClickSpec) {
        self.at = 0;
        self.voice = if sound == 0 && spec.accent { 0 } else { 1 };
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.at = usize::MAX;
    }

    fn schedule(&mut self, frame: i64, sound: u8) {
        if self.pending.len() < self.pending.capacity() {
            self.pending.push_back((frame, sound));
        }
    }

    /// Keep the monitor click outside the master FX, but on the same output
    /// frame as the music. Recheck latency each block after live FX edits.
    fn add(&mut self, spec: &crate::graph::ClickSpec, first: i64, out: &mut [f32]) {
        let mut read = None;
        let mut next = self.pending.front().map_or(i64::MAX, |e| e.0);
        if self.at == usize::MAX && next >= first + (out.len() / 2) as i64 {
            return;
        }
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let now = first + i as i64;
            while next <= now {
                if let Some((at, sound)) = self.pending.pop_front() && at == now {
                    self.trigger(sound, spec);
                    read = None;
                }
                next = self.pending.front().map_or(i64::MAX, |e| e.0);
            }
            let [l, r] = self.next(spec, &mut read);
            frame[0] += l;
            frame[1] += r;
        }
    }

    fn next<'a>(&mut self, spec: &'a crate::graph::ClickSpec, read: &mut Option<crate::instrument::Reader<'a>>) -> [f32; 2] {
        let v = &spec.voices[self.voice];
        if let Some(c) = &v.sample {
            if self.at >= c.frames() {
                return [0.0; 2];
            }
            let at = self.at;
            self.at += 1;
            return read.get_or_insert_with(|| crate::instrument::Reader::new(c)).frame(at).map_or([0.0; 2], |[l, r]| [l * spec.gain, r * spec.gain]);
        }
        if self.at >= spec.len {
            return [0.0; 2];
        }
        let t = self.at as f32;
        self.at += 1;
        let phase = (t * v.freq / self.sample_rate).fract();
        let wave = match spec.wave {
            daw_core::Wave::Sine => (phase * std::f32::consts::TAU).sin(),
            daw_core::Wave::Square => if phase < 0.5 { 1.0 } else { -1.0 },
            daw_core::Wave::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
            daw_core::Wave::Saw => 2.0 * phase - 1.0,
        } * v.trim;
        let decay = (-t / (spec.len as f32 / 4.4)).exp();
        let tail = ((spec.len as f32 - t) / (0.002 * self.sample_rate)).min(1.0);
        let s = wave * decay * tail * spec.gain;
        [s, s]
    }
}

fn instrument(s: &mut crate::graph::Stage) -> Option<&mut crate::instrument::Voices> {
    match s {
        crate::graph::Stage::Instrument(v) => Some(v),
        _ => None,
    }
}

/// The most MIDI events a plugin that passes MIDI along (a JS effect) hands the rest of its
/// chain in one block.
const PASSED_MIDI: usize = 512;

/// A chain's keys, every keyed track's taps by slot, and the chain's own slot with its pairs
/// past 1/2, which plugins with a main bus wider than stereo work on too.
type Keys<'a> = (&'a mut [crate::graph::Key], &'a [Option<Box<[crate::graph::Buffer]>>], (usize, &'a mut [crate::graph::Buffer]));

/// Where a chain leaves the MIDI its plugins sent on, with the SysEx bytes it points into, for
/// the track's MIDI output.
type Sent<'a> = Option<(&'a mut Vec<daw_host::Event>, &'a mut Vec<u8>)>;

/// Run a chain in place, sending the watched effect's output and gain changes to the UI.
/// Returns whether a plugin in it passed MIDI on, which `sent` then holds.
#[allow(clippy::too_many_arguments)]
/// Whether a chain's sound is silent on every channel for auto-bypass.
fn silent(buf: &[f32], own: &[crate::graph::Buffer], frames: usize) -> bool {
    let quiet = |b: &[f32]| b.iter().all(|s| s.abs() < crate::graph::QUIET_LEVEL);
    quiet(buf) && own.iter().all(|b| quiet(&b[..(frames * 2).min(b.len())]))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_chain((chain, wet, overs, quiet): (&mut [(usize, crate::graph::Stage)], &[f32], &mut crate::over::Overs, &mut [crate::graph::Quiet]), mut flow: Option<&mut crate::flow::Flow>, buf: &mut [f32], (keys, keyed, (slot, own)): Keys, (events, tempo, transport, clock, inputs): (&[daw_host::Event], &daw_core::TempoMap, &daw_host::Transport, GainClock, &[usize]), watch: u64, node: u64, (mut taps, mut other): (Option<&mut rtrb::Producer<f32>>, Option<&mut rtrb::Producer<f32>>), shared: &Shared, spent: Option<&[AtomicU64]>, sent: Sent, stages: std::ops::Range<usize>) -> bool {
    let compared = if other.is_some() { shared.other.load(Ordering::Relaxed) } else { 0 };
    let flowing = watch >> 32 == node >> 32;
    let mut routes = flowing.then(|| shared.flow_routes.writer());
    let complete = stages.end >= chain.len();
    if stages.start == 0 && let Some(f) = flow.as_deref_mut() {
        f.start(buf, own);
    }
    let crate::over::Overs { each, spans, dry, .. } = overs;
    let mut passed = [daw_host::Event { wide_cents: 0, frame: 0, data: [0; 3] }; PASSED_MIDI];
    let mut passed_len = None;
    let mut sysex: &[u8] = &[];
    if flowing {
        shared.flow_in.publish(buf);
    }
    let frames = buf.len() / 2;
    let mut owed = None;
    for (i, (((k, stage), over), dry)) in chain.iter_mut().zip(each.iter_mut()).zip(dry.iter_mut()).enumerate().take(stages.end).skip(stages.start) {
        let span = spans.iter().position(|s| (s.first..=s.last).contains(&i));
        let first = span.is_none_or(|j| spans[j].first == i);
        if first && let Some(f) = flow.as_deref_mut() {
            f.gather_watched(Some(i), buf, own, routes.as_mut());
        }
        let mut peak = None;
        'stage: {
        let events = passed_len.map_or(events, |n| &passed[..n]);
        let runs = matches!(stage, crate::graph::Stage::Builtin(_) | crate::graph::Stage::Instrument(_) | crate::graph::Stage::Plugin { bypass: false, run: Some(_), .. });
        let pinned = runs && flow.as_deref().is_some_and(|f| f.has_pins(i));
        if pinned && let Some(f) = flow.as_deref_mut() {
            f.pins_in(i, buf, own);
        }
        let held = flow.as_deref().filter(|_| pinned);
        let mut copy = [0.0f32; crate::graph::MAX_BLOCK * 2];
        let mut from = None;
        let mut key = None;
        if let Some(route) = keys.iter_mut().find(|key| key.stage == *k) {
            if route.from == slot && held.is_none() {
                let pair = route.pair.wrapping_sub(1);
                from = Some(daw_host::Key::Pair(pair));
                if let Some(input) = own.get(pair) {
                    copy[..buf.len()].copy_from_slice(&input[..buf.len()]);
                    key = Some(&copy[..buf.len()]);
                }
            } else {
                let tap = if route.from == slot {
                    held.and_then(|f| f.held(route.pair, buf.len()))
                } else {
                    keyed.get(route.from).and_then(Option::as_deref).and_then(|pairs| pairs.get(route.pair)).map(|b| &b[..buf.len()])
                };
                if let Some(input) = tap {
                    let aligned = if let Some(delay) = &mut route.delay {
                        copy[..buf.len()].copy_from_slice(input);
                        delay.run(&mut copy[..buf.len()]);
                        &copy[..buf.len()]
                    } else { input };
                    key = Some(aligned);
                    from = Some(daw_host::Key::Stereo(aligned));
                }
            }
        }
        if watch == node | *k as u64 {
            let peak = key.unwrap_or(buf).iter().fold(0.0f32, |m, s| m.max(s.abs()));
            shared.watch_in.fetch_max(peak.to_bits(), Ordering::Relaxed);
            let (pre, keyed) = crate::analyzer::wants(shared.analyzer.load(Ordering::Relaxed));
            if let Some(taps) = taps.as_mut() {
                if pre {
                    tap(taps, crate::analyzer::PRE, buf);
                }
                if let Some(key) = key.filter(|_| keyed) {
                    tap(taps, crate::analyzer::KEY, key);
                }
            }
        }
        if let Some(j) = span.filter(|_| first) {
            spans[j].up(buf, own);
        }
        let still = quiet.get(i).filter(|q| q.hold > 0).map(|_| silent(buf, own, frames));
        let resting = still == Some(true) && quiet.get(i).is_some_and(|q| q.heard >= q.hold
            && q.heard as usize >= echo_gap(stage, clock.rate));
        if !runs || resting {
            if let Some(d) = dry.as_deref_mut().filter(|d| d.live) {
                d.bypass(buf, own);
            }
            if let crate::graph::Stage::Plugin { auto: Some(a), .. } = stage {
                a.forget();
            }
            break 'stage;
        }
        // Only the live performance display consumes per-effect timings.
        // Track totals still drive the worker scheduler in both modes.
        let began = spent.map(|cells| (&cells[i], Instant::now()));
        let meters;
        let power;
        let share = wet.get(i).copied().unwrap_or(1.0);
        let over = over.as_deref_mut();
        let factor = over.as_ref().map_or(1, |o| o.factor());
        // The initial graph has no compensation until the first engine sync.
        let delay = inputs.get(i).copied().unwrap_or_default();
        let input = clock.delayed(delay);
        let lead = over.as_ref().map_or(0.0, |o| o.lead());
        let time = StageClock { input, tempo, factor, lead, state: transport };
        let first = if delay == 0 && lead == 0.0 { *transport } else { time.at(0) };
        let ctx = daw_dsp::modulate::Ctx { bpm: first.tempo as f32, beats: first.beats, playing: first.playing };
        let at_frame = |i| if i == 0 { first } else { time.at(i) };
        if let crate::graph::Stage::Plugin { run: Some(p), auto: Some(a), .. } = stage {
            let at = crate::plugin_auto::At { secs: time.origin(), qn: first.beats, frames, reads: input.span.at };
            a.run(p, at, factor, |pair| crate::plugin_auto::pair_db(buf, own, pair));
        }
        let mut dry = dry.as_deref_mut().filter(|d| d.live || share < 1.0);
        match (span, over) {
            (Some(j), Some(o)) => {
                let (hb, hp) = spans[j].high(frames);
                if let Some(d) = dry.as_deref_mut() {
                    d.keep(hb, hp);
                }
                let h = o.up_inside(hb, hp, key, events);
                let from = h.key.map_or(daw_host::Key::None, daw_host::Key::Stereo);
                (meters, power) = play(stage, (h.buf, h.pairs), (h.key, from), (h.events, sysex), (ctx, &at_frame));
                let (hb, hp) = spans[j].high(frames);
                o.down(hb, hp);
                lower_extras(stage, o, frames);
                if let Some(d) = dry {
                    d.mix(share, hb, hp);
                }
                peak = Some(hb.iter().fold(0.0f32, |m, s| m.max(s.abs())));
            }
            (_, Some(o)) => {
                if let Some(d) = dry.as_deref_mut() {
                    d.keep(buf, own);
                }
                let h = o.up(buf, own, key, events);
                let from = h.key.map_or(daw_host::Key::None, daw_host::Key::Stereo);
                (meters, power) = play(stage, (h.buf, h.pairs), (h.key, from), (h.events, sysex), (ctx, &at_frame));
                o.down(buf, own);
                lower_extras(stage, o, frames);
                if let Some(d) = dry {
                    d.mix(share, buf, own);
                }
            }
            (_, None) => {
                if let Some(d) = dry.as_deref_mut() {
                    d.keep(buf, own);
                }
                let plugin = matches!(stage, crate::graph::Stage::Plugin { .. });
                (meters, power) = match plugin {
                    true => play(stage, (buf, own), (None, from.unwrap_or(daw_host::Key::None)), (events, sysex), (ctx, &at_frame)),
                    false => play(stage, (buf, own), (key, daw_host::Key::None), (events, sysex), (ctx, &at_frame)),
                };
                if let Some(d) = dry {
                    d.mix(share, buf, own);
                }
            }
        }
        let fx = match stage {
            crate::graph::Stage::Builtin(fx) => Some(fx),
            crate::graph::Stage::Plugin { run: Some(p), .. } => {
                let p: &daw_host::Processor = p;
                if let Some(out) = p.midi_out() {
                    let m = out.len().min(PASSED_MIDI);
                    for (d, e) in passed[..m].iter_mut().zip(out) {
                        *d = daw_host::Event { wide_cents: e.wide_cents, frame: e.frame / factor as u32, data: e.data };
                    }
                    passed_len = Some(m);
                    sysex = p.sysex_out();
                }
                None
            }
            _ => None,
        };
        if pinned && let Some(f) = flow.as_deref_mut() {
            f.pins_out(i, buf, own);
        }
        if let (Some(heard), Some(q)) = (still, quiet.get_mut(i)) {
            q.heard = if heard && silent(buf, own, frames) { q.heard.saturating_add(frames as u32) } else { 0 };
        }
        if let Some((cell, start)) = began {
            cell.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
        let last = span.is_none_or(|j| spans[j].last == i);
        if last {
            heard_out(buf, (compared == node | *k as u64, other.as_deref_mut()), (watch == node | *k as u64, taps.as_deref_mut()));
        } else if compared == node | *k as u64 || watch == node | *k as u64 {
            owed = Some(*k);
        }
        if watch != node | *k as u64 {
            break 'stage;
        }
        let top = peak.unwrap_or_else(|| buf.iter().fold(0.0f32, |m, s| m.max(s.abs())));
        let peaks = match peak {
            Some(_) => [top; 2],
            None => buf.as_chunks::<2>().0.iter().fold([0.0f32; 2], |[l, r], &[a, b]| [l.max(a.abs()), r.max(b.abs())]),
        };
        for (slot, v) in shared.watch_out.iter().zip(peaks) {
            slot.fetch_max(v.to_bits(), Ordering::Relaxed);
        }
        for (slot, v) in shared.synth_meters.iter().zip(meters.iter().flatten().flatten()) {
            slot.fetch_max(v.to_bits(), Ordering::Relaxed);
        }
        if let Some(power) = power {
            let frames = buf.len() as f32 / 2.0;
            for (slot, v) in shared.synth_power.iter().zip(power.iter().flatten()) {
                let _ = slot.try_update(Ordering::Relaxed, Ordering::Relaxed, |b| Some((f32::from_bits(b) + v * frames).to_bits()));
            }
            shared.synth_frames.fetch_add(frames as u32, Ordering::Relaxed);
        }
        if let Some(out) = fx.as_ref().and_then(|f| f.mod_outputs()) {
            for (slot, v) in shared.mod_out.iter().zip(out.iter().flatten()) {
                slot.store(v.to_bits(), Ordering::Relaxed);
            }
        }
        let (changes, count) = fx.map_or(([0.0; daw_dsp::METERS], 0), |f| f.changes());
        for (slot, v) in shared.changes.iter().zip(changes) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        shared.change_count.store(count as u32, Ordering::Relaxed);
    }
        if let Some(j) = span.filter(|&j| spans[j].last == i) {
            spans[j].down(buf, own);
            if let Some(k) = owed.take() {
                heard_out(buf, (compared == node | k as u64, other.as_deref_mut()), (watch == node | k as u64, taps.as_deref_mut()));
            }
        }
        let last = span.is_none_or(|j| spans[j].last == i);
        if last && let Some(f) = flow.as_deref_mut() {
            f.keep(i, buf, own);
        }
        if flowing && let Some(cell) = shared.flow_out.get(*k) {
            match span {
                Some(j) if !last => cell.publish(spans[j].high(frames).0),
                _ => cell.publish(buf),
            }
        }
    }
    if complete && let Some(f) = flow {
        f.gather_watched(None, buf, own, routes.as_mut());
    }
    if let Some(writer) = routes { writer.finish(); }
    if compared == node | OUT as u64
        && let Some(o) = other.as_mut()
    {
        crate::record::push(o, buf.len(), buf.iter().copied());
    }
    let (Some(n), Some((events, bytes))) = (passed_len, sent) else { return passed_len.is_some() };
    events.clear();
    events.extend_from_slice(&passed[..n.min(events.capacity())]);
    bytes.clear();
    bytes.extend_from_slice(&sysex[..sysex.len().min(bytes.capacity())]);
    true
}

/// Send what a stage gave, at the project's rate, to the comparison and the analyzer when
/// they follow it.
fn heard_out(buf: &[f32], (compared, other): (bool, Option<&mut rtrb::Producer<f32>>), (watched, taps): (bool, Option<&mut rtrb::Producer<f32>>)) {
    if compared && let Some(o) = other {
        crate::record::push(o, buf.len(), buf.iter().copied());
    }
    if watched && let Some(t) = taps {
        tap(t, crate::analyzer::POST, buf);
    }
}

/// Bring a plugin's extra output pairs down from the rate it ran at.
fn lower_extras(stage: &crate::graph::Stage, o: &mut crate::over::Over, frames: usize) {
    if let crate::graph::Stage::Plugin { run: Some(p), .. } = stage {
        for e in 0..p.extra_pairs() {
            if let Some(src) = p.extra(e) {
                o.lower_extra(e, src, frames);
            }
        }
    }
}

/// What an instrument measured over a block: its mixer's meters and power.
type Measures = (Option<[[f32; 2]; daw_core::synthesizer::STRIPS]>, Option<[[f32; 2]; daw_core::synthesizer::STRIPS]>);

/// Run one stage over a block in place: pair 1/2 in `buf` and the pairs past it in `pairs`,
/// the key as a slice for a built-in and as a plugin takes it, and the block's MIDI.
fn play<P: AsMut<[f32]> + AsRef<[f32]>>(stage: &mut crate::graph::Stage, (buf, pairs): (&mut [f32], &mut [P]), (key, from): (Option<&[f32]>, daw_host::Key), (events, sysex): (&[daw_host::Event], &[u8]), (ctx, at_frame): (daw_dsp::modulate::Ctx, &dyn Fn(usize) -> daw_host::Transport)) -> Measures {
    match stage {
        crate::graph::Stage::Builtin(fx) => {
            fx.run_wide(buf, pairs, key, events.iter().map(|e| (e.frame, e.data)), ctx);
            (None, None)
        }
        crate::graph::Stage::Plugin { bypass: false, run: Some(p), .. } => {
            p.process_timed(buf, pairs, events, sysex, from, Some(at_frame));
            (None, None)
        }
        crate::graph::Stage::Instrument(v) => {
            v.set_transport(ctx);
            let mut at = 0;
            for e in events {
                let k = (e.frame as usize * 2).min(buf.len());
                if k > at {
                    v.render(&mut buf[at..k]);
                    at = k;
                }
                v.expression(e.data, e.wide_cents);
            }
            v.render(&mut buf[at..]);
            (v.take_meters(), v.take_power())
        }
        crate::graph::Stage::Plugin { .. } => (None, None),
    }
}

/// Send a block of the watched effect's signal to the analyzer, tagged with what it is.
fn tap(taps: &mut rtrb::Producer<f32>, tag: f32, buf: &[f32]) {
    daw_dsp::analysis::tap(taps, tag, buf);
}

/// The first half of the inserts can run at an earlier barrier. With two
/// barriers we can also run the next quarter before the normal dispatch.
/// Leave the fader, event clearing, meters and all sends at the original level.
#[derive(Clone, Copy)]
struct FolderWork {
    plan: crate::graph::Early,
    lead: usize,
    split: usize,
}

impl FolderWork {
    fn new(plan: crate::graph::Early, node: &crate::graph::Node, watch: u64, compared: u64) -> Option<Self> {
        // The active editor and live insert patches can change between blocks.
        let code = watch_code(Some(node.slot), 0) >> 32;
        if code == watch >> 32 || code == compared >> 32 || node.fx.len() < 6
            || !node.auto.is_empty() || !node.keys.is_empty() || node.out.is_some() || !node.vca.is_empty()
        {
            return None;
        }
        let lead = node.fx.len() / 2;
        let split = if plan.first.is_some() { lead + node.fx.len() / 4 } else { lead };
        // Oversampling spans and forwarded MIDI/SysEx must stay in one call.
        if node.over.spans.iter().any(|s| [lead, split].iter().any(|&i| s.first < i && s.last >= i))
            || node.fx[..split].iter().any(|(_, s)| matches!(s, crate::graph::Stage::Plugin { run: Some(p), .. } if p.sends_midi()))
        {
            return None;
        }
        Some(Self { plan, lead, split })
    }

    fn prefix(self, level: usize) -> Option<(usize, std::ops::Range<usize>)> {
        if self.plan.first == Some(level) {
            Some((self.plan.index, 0..self.lead))
        } else if self.plan.level == level {
            let start = if self.plan.first.is_some() { self.lead } else { 0 };
            Some((self.plan.index, start..self.split))
        } else {
            None
        }
    }
}

/// A slice handed to the pool's threads, each taking different elements.
struct Shards<T> {
    ptr: *mut T,
    len: usize,
}

// SAFETY: the pool gives each index to one thread at a time.
unsafe impl<T: Send> Sync for Shards<T> {}

impl<T> Shards<T> {
    fn new(s: &mut [T]) -> Self {
        Shards { ptr: s.as_mut_ptr(), len: s.len() }
    }

    /// # Safety
    /// No two threads may hold the same index at once.
    #[allow(clippy::mut_from_ref)]
    unsafe fn get(&self, i: usize) -> &mut T {
        assert!(i < self.len);
        unsafe { &mut *self.ptr.add(i) }
    }
}

struct Shard<T>(*mut T);

// SAFETY: only one thread dereferences it in a block.
unsafe impl<T: Send> Sync for Shard<T> {}

impl<T> Shard<T> {
    /// # Safety
    /// Only one thread may hold it at once.
    #[allow(clippy::mut_from_ref)]
    unsafe fn get(&self) -> &mut T {
        unsafe { &mut *self.0 }
    }
}

/// Maximum interpolation span within one take segment. Never bridge a step.
const ENVELOPE_STEP: usize = 32;

/// Output frames `i` to `i + run` of item `r` added into the block, read from `src` from frame
/// `j`, with its gain, fades and take envelopes where `span` reads the timeline. `fade` is the
/// shortest edge fade.
fn add_item(r: &crate::graph::Edges, buf: &mut [f32], span: &Span, fade: f32, (i, run): (usize, usize), src: &[f32], j: usize) {
    let floor = if r.declick { fade } else { 0.0 };
    let (fi, fo) = (r.fade_in.max(floor), r.fade_out.max(floor));
    let enveloped = r.enveloped();
    let step = if enveloped { ENVELOPE_STEP } else { run };
    let start = r.start as f64;
    let [fade_start, last] = r.fade_bounds;
    let mut done = 0;
    while done < run {
        let mut n = step.min(run - done);
        let o = i + done;
        let (ga, gb) = if enveloped {
            let now = span.time(o);
            if span.backward() { n = 1; }
            for curve in [r.volume, r.pan, r.mute].into_iter().flatten() {
                let index = curve.points.partition_point(|p| p.at <= now - start);
                if let Some(p) = curve.points.get(index) {
                    if index > 0 && curve.points[index - 1].shape.curved_gain() {
                        n = n.min((((p.at - curve.points[index - 1].at) / 4096.0) as usize).max(1));
                    }
                    while n > 1 && span.time(o + n - 1) - start >= p.at { n -= 1; }
                }
            }
            let first = r.envelope_gains(now);
            (first, if n > 1 { r.envelope_gains(span.time(o + n - 1)) } else { first })
        } else { ([1.0; 2], [1.0; 2]) };
        let distance = (n - 1).max(1) as f32;
        let dg = [(gb[0] - ga[0]) / distance, (gb[1] - ga[1]) / distance];
        for k in 0..n {
            let tk = span.time(o + k);
            let gain = r.gain * edge(tk - fade_start, fi, r.shapes[0]) * edge(last - tk, fo, r.shapes[1]);
            let (b, s) = ((o + k) * 2, (j + done + k) * 2);
            let [l, rr] = r.channels.apply([src[s], src[s + 1]]);
            buf[b] += l * gain * r.balance[0] * (ga[0] + dg[0] * k as f32);
            buf[b + 1] += rr * gain * r.balance[1] * (ga[1] + dg[1] * k as f32);
        }
        done += n;
    }
}

/// A track's own sound for the block: its items read where `span` puts the timeline, and its
/// input as it comes, held back by its source delay, and its MIDI for the chain. Returns how
/// many pages weren't ready.
fn sources(node: &mut crate::graph::Node, buf: &mut [f32], playing: bool, span: &Span, fade: f32, input: Option<(&[f32], usize)>) -> u64 {
    let mut misses = 0;
    let n = span.frames();
    let back = span.backward();
    let (pos, end) = if back { (span.time(n).floor() as i64, span.pos + 1) } else { (span.pos, span.time(n).ceil() as i64) };
    if playing {
        let crate::graph::Node { items, voices, .. } = node;
        for r in items.iter_mut() {
            if r.end <= pos || r.start - r.lead() >= end {
                r.live.idle(voices);
                continue;
            }
            if span.unit && r.live.plain() {
                let frames = r.clip.frames();
                let (mut t, stop) = (r.start.max(pos), r.end.min(end));
                if t < stop {
                    r.live.mark(end as f64);
                }
                while t < stop {
                    let at = r.offset + t - r.start;
                    let src = if r.looped && frames > 0 {
                        at.rem_euclid(frames as i64) as usize
                    } else if at < 0 {
                        t += (-at).min(stop - t);
                        continue;
                    } else if at as usize >= frames {
                        break;
                    } else {
                        at as usize
                    };
                    let at = src % PAGE;
                    let run = ((PAGE - at).min(frames - src) as i64).min(stop - t);
                    match r.clip.page(src / PAGE) {
                        Some(page) => add_item(&r.edges(), buf, span, fade, ((t - pos) as usize, run as usize), &page.0, at),
                        None => misses += 1,
                    }
                    t += run;
                }
                continue;
            }
            let mut got = [0.0f32; MAX_BLOCK * 2];
            let (a, b) = r.live.play(&r.clip, (r.start, r.end, r.offset), span, voices, &mut got);
            if a < b {
                add_item(&r.edges(), buf, span, fade, (a, b - a), &got, a);
            }
        }
        for c in node.clicks.iter().filter(|_| !back) {
            if c.end <= pos || c.start >= end {
                continue;
            }
            let mut got = [0.0f32; MAX_BLOCK * 2];
            let (a, b) = c.render(span, &mut got);
            if a < b {
                add_item(&c.edges(), buf, span, fade, (a, b - a), &got, a);
            }
        }
        let last = n.saturating_sub(1);
        for e in crate::graph::window(&node.midi, pos, pos + span.moved()).iter().filter(|_| !back) {
            if node.events.len() < node.events.capacity() {
                node.events.push(daw_host::Event { wide_cents: e.wide_cents, frame: span.frame(e.frame as f64).min(last) as u32, data: e.message });
            }
        }
    }
    if let (Some((samples, ch)), Some((l, r))) = (input, node.input) {
        let r = r.unwrap_or(l);
        if l < ch && r < ch {
            for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                f[0] += samples[i * ch + l];
                f[1] += samples[i * ch + r];
            }
        }
    }
    if node.mono {
        daw_dsp::mono(buf);
    }
    if let Some(d) = node.source_delay.as_mut() {
        d.run(buf);
    }
    misses
}

/// The audio thread's ends of the queues to and from the rest of the engine.
pub(crate) struct Ports {
    pub commands: rtrb::Consumer<Command>,
    pub garbage: rtrb::Producer<Garbage>,
    pub feed: triple_buffer::Input<Feed>,
    pub taps: rtrb::Producer<f32>,
    pub watch_taps: rtrb::Producer<f32>,
    pub other_taps: rtrb::Producer<f32>,
    pub input: rtrb::Consumer<f32>,
    pub midi_in: rtrb::Consumer<LiveMidi>,
    pub midi_rec: rtrb::Producer<(i64, u32, [u8; 3])>,
    pub live_rec: rtrb::Producer<Captured>,
    pub midi_out: rtrb::Producer<OutMidi>,
    pub printed: rtrb::Producer<crate::record::Wet>,
}

/// Offline only: tracks whose output is kept, by id with their place in the order asked for,
/// and what each has sent so far.
struct Capture {
    tracks: Vec<(daw_core::TrackId, usize)>,
    outs: Vec<Vec<f32>>,
}

/// The audio thread's half of the engine. Never allocates, locks or blocks.
pub struct Processor {
    graph: Box<Graph>,
    spare: Option<Garbage>,
    commands: rtrb::Consumer<Command>,
    garbage: rtrb::Producer<Garbage>,
    feed: triple_buffer::Input<Feed>,
    taps: rtrb::Producer<f32>,
    watch_taps: rtrb::Producer<f32>,
    other_taps: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    sample_rate: f32,
    playing: bool,
    chase_notes: bool,
    pos: i64,
    start_pos: i64,
    playhead: Playhead,
    /// Where the click is while it counts in, the transport waiting at `pos`.
    count_in: Option<i64>,
    click: Click,
    /// A beat landed on by a seek while playing, which stays silent so scrubbing doesn't click.
    quiet_beat: Option<i64>,
    mix: [f32; MAX_BLOCK * 2],
    power_frames: u32,
    master_peak: [f32; 2],
    /// The master's peak on every channel it carries.
    master_wide: [f32; MASTER_CHANNELS],
    /// The master's pairs past 1/2 through the block, after its fader.
    wide: Box<[[f32; MAX_BLOCK * 2]; MASTER_CHANNELS / 2 - 1]>,
    load: f32,
    was_active: bool,
    idle: Idle,
    fade: f32,
    preview: Option<Arc<Clip>>,
    preview_at: usize,
    misses: u64,
    input: rtrb::Consumer<f32>,
    /// Frames taken off the monitoring ring so far, read or skipped.
    taken: i64,
    /// What input FX give while a recording wants it.
    printed: rtrb::Producer<crate::record::Wet>,
    in_buf: Box<[f32]>,
    in_ch: usize,
    primed: bool,
    rendered_from: i64,
    midi_in: rtrb::Consumer<LiveMidi>,
    midi_rec: rtrb::Producer<(i64, u32, [u8; 3])>,
    live_rec: rtrb::Producer<Captured>,
    midi_out: rtrb::Producer<OutMidi>,
    /// Frames processed since the stream started.
    clock: i64,
    /// How long after the callback its audio plays, in nanoseconds.
    out_delay: u64,
    /// Counts transport moves, so audio worked out ahead can be thrown away.
    jumps: u64,
    seeks: u64,
    /// Frames worked out ahead of what's playing, taken off the position the UI sees.
    lead: i64,
    pool: crate::pool::Pool,
    /// What tracks play straight to each device output pair in the block.
    direct: Box<[[f32; MAX_BLOCK * 2]; crate::graph::OUT_PAIRS]>,
    /// Highest output pair addressed by the graph. Recalculate only on routing changes.
    direct_used: usize,
    transition: Transition,
    history: OutputHistory,
    /// Set only for file exports, never for the live driver or meter consumers.
    exporting: bool,
    /// Offline only: tracks whose output, after their fader and pan, is kept, and what was.
    capture: Option<Box<Capture>>,
    /// A signal playing out of one channel into gear on a loop.
    reamp: Option<Box<crate::reamp::Out>>,
    /// The part of a timeline frame owed to the next block at a rate other than 1.
    rate_carry: f64,
    /// The transport move `rate_carry` follows on from.
    carried: u64,
    /// Where each output frame of a block reads the timeline, in frames past the playhead, and
    /// one more for where the next block starts. The graph runs in real time at any rate; only
    /// media, MIDI, automation and the tempo follow this.
    reads: [f64; MAX_BLOCK + 1],
    /// The stopped transport following the mouse, as the scrub and looped jog.
    scrub: Scrub,
}

/// How the stopped transport follows a scrub: at the mouse's speed, either way, or round a
/// short segment where the mouse is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScrubMode {
    #[default]
    Scrub,
    /// Plays a short segment at the mouse forwards, over and over.
    JogLooped,
    /// As [`ScrubMode::JogLooped`], the way the mouse last moved.
    ScrubLooped,
}

impl ScrubMode {
    pub(crate) fn of(code: u32) -> ScrubMode {
        match code {
            1 => ScrubMode::JogLooped,
            2 => ScrubMode::ScrubLooped,
            _ => ScrubMode::Scrub,
        }
    }

    pub(crate) fn code(self) -> u32 {
        self as u32
    }
}

/// How far behind the mouse a scrub runs, in seconds: the speed it plays at is the distance
/// over this, so it keeps up with the mouse and comes to rest where it stops.
const SCRUB_LAG: f64 = 0.06;
/// How long the scrub's speed takes to follow a change, in seconds.
const SCRUB_EASE: f64 = 0.02;
/// The fastest a scrub plays, either way.
const SCRUB_MAX: f64 = 4.0;
/// Below this speed a scrub fades out, so a still mouse is silent.
const SCRUB_QUIET: f64 = 0.04;
/// A looped segment's length and the fade at each end, in seconds.
pub const SCRUB_SEGMENT: f64 = 0.1;
const SCRUB_FADE: f64 = 0.008;

#[derive(Clone, Copy, Debug, Default)]
struct Scrub {
    on: bool,
    /// Timeline frames per output frame now, negative going back.
    speed: f64,
    /// The gain at the start and end of the block being made.
    gains: (f32, f32),
    /// The looped segment playing, start then end, read backwards when `end` is earlier.
    segment: Option<(f64, f64)>,
    /// The target the last block followed, and which way it last moved.
    last: f64,
    back: bool,
}

impl Processor {
    pub(crate) fn new(graph: Box<Graph>, ports: Ports, shared: Arc<Shared>, sample_rate: f32, live_channels: usize) -> Self {
        let Ports { commands, garbage, feed, taps, watch_taps, other_taps, input, midi_in, midi_rec, live_rec, midi_out, printed } = ports;
        let direct_used = out_used(&graph);
        Self {
            graph,
            spare: None,
            commands,
            garbage,
            feed,
            taps,
            watch_taps,
            other_taps,
            shared,
            sample_rate,
            playing: false,
            chase_notes: false,
            pos: 0,
            start_pos: 0,
            playhead: Playhead::new(),
            count_in: None,
            click: Click { pending: std::collections::VecDeque::with_capacity(1024), at: usize::MAX, voice: 1, sample_rate },
            quiet_beat: None,
            mix: [0.0; MAX_BLOCK * 2],
            power_frames: 0,
            master_peak: [0.0; 2],
            master_wide: [0.0; MASTER_CHANNELS],
            wide: Box::new([[0.0; MAX_BLOCK * 2]; MASTER_CHANNELS / 2 - 1]),
            load: 0.0,
            was_active: true,
            idle: Idle::default(),
            fade: (0.003 * sample_rate).max(1.0),
            preview: None,
            preview_at: 0,
            misses: 0,
            input,
            taken: 0,
            printed,
            in_buf: vec![0.0; MAX_BLOCK * MAX_INPUTS].into_boxed_slice(),
            in_ch: 0,
            primed: false,
            rendered_from: 0,
            midi_in,
            midi_rec,
            live_rec,
            midi_out,
            clock: 0,
            out_delay: 0,
            jumps: 0,
            seeks: 0,
            lead: 0,
            pool: crate::pool::Pool::new(crate::pool::workers()),
            direct: Box::new([[0.0; MAX_BLOCK * 2]; crate::graph::OUT_PAIRS]),
            direct_used,
            transition: Transition::default(),
            history: OutputHistory::new(sample_rate, live_channels),
            exporting: false,
            capture: None,
            reamp: None,
            rate_carry: 0.0,
            carried: 0,
            reads: [0.0; MAX_BLOCK + 1],
            scrub: Scrub::default(),
        }
    }

    /// Keep what each of `tracks` sends on after its fader and pan, as interleaved stereo. For
    /// offline rendering: keeping it allocates.
    pub fn capture(&mut self, tracks: Vec<daw_core::TrackId>) {
        self.capture_sized(tracks, 0);
    }

    pub(crate) fn capture_sized(&mut self, tracks: Vec<daw_core::TrackId>, frames: usize) {
        let n = tracks.len();
        let mut tracks: Vec<_> = tracks.into_iter().enumerate().map(|(k, t)| (t, k)).collect();
        tracks.sort_unstable();
        self.capture = Some(Box::new(Capture { tracks, outs: (0..n).map(|_| Vec::with_capacity(frames * 2)).collect() }));
    }

    /// What [`Processor::capture`] has kept, in its order of tracks.
    pub fn captured(&mut self) -> Vec<Vec<f32>> {
        self.capture.take().map_or_else(Vec::new, |c| c.outs)
    }

    /// Set how far behind the callback its audio plays, so MIDI out lines up with it.
    pub fn set_output_delay(&mut self, nanos: u64) {
        self.out_delay = nanos;
    }

    fn send_out(&mut self, (port, channel): (u8, u8), at: usize, message: [u8; 3]) {
        let status = if message[0] >= 0xF0 { message[0] } else { (message[0] & 0xF0) | (channel & 0x0F) };
        let _ = self.midi_out.push(OutMidi::routed(port, self.clock + at as i64, message, status));
    }

    /// Dry capture goes directly from the input callback to disk. Keep any path
    /// carrying live sound, MIDI or printed effects on the device thread. A buffered
    /// recording anchor assumes one timeline frame per device frame within a block.
    pub fn can_anticipate(&self) -> bool {
        let g = &self.graph;
        let linear_capture = g.dry_capture && !g.looping && g.rate.is_none()
            && f32::from_bits(self.shared.rate.load(Ordering::Relaxed)) == 1.0
            && !self.shared.midi_recording.load(Ordering::Relaxed);
        (!g.armed || linear_capture) && !g.monitoring && !self.shared.monitoring.load(Ordering::Relaxed)
            && self.reamp.is_none()
            && f64::from_bits(self.shared.scrub_to.load(Ordering::Relaxed)).is_nan()
    }

    /// Reserve automatic buffering for dense, high-latency mixes. Leave small
    /// sessions and low-latency playing on the direct callback.
    pub(crate) fn needs_headroom(&self) -> bool {
        self.graph.latency >= (self.graph.sample_rate * 0.05) as usize
            && self.graph.master_fx.len() + self.graph.nodes.iter().map(|n| n.fx.len()).sum::<usize>() >= 32
    }

    /// Counts the transport moves `process` has applied.
    pub fn jumps(&self) -> u64 {
        self.jumps
    }

    /// Set how many frames ahead of what's heard the processor is running.
    pub fn set_lead(&mut self, frames: usize) {
        self.lead = frames as i64;
    }

    /// Where the timeline is, in frames.
    pub fn position(&self) -> i64 {
        self.pos
    }

    /// Whether the transport is rolling, and where the last `process` call started rendering,
    /// after any seek it applied.
    pub fn transport(&self) -> (bool, i64) {
        (self.playing || self.count_in.is_some(), self.rendered_from)
    }

    fn roll(&mut self) {
        self.playhead.0.clear();
        if !self.playing {
            self.graph.resume_workers();
        }
        self.playing = true;
        self.chase();
        self.shared.reset_analysis.store(true, Ordering::Relaxed);
    }

    /// Keep the monitoring ring a callback or two deep, so input and output clocks drifting
    /// apart costs an occasional skip rather than growing latency.
    fn input_backlog(&mut self, frames: usize) {
        let ch = (self.shared.in_channels.load(Ordering::Relaxed) as usize).min(MAX_INPUTS);
        self.in_ch = ch;
        let have = self.input.slots();
        let wanted = if self.graph.monitoring && ch > 0 { frames * ch * 4 } else { 0 };
        if have > wanted {
            let skip = if wanted == 0 { have } else { have - frames * ch * 2 };
            let skip = skip - skip % ch.max(1);
            if let Ok(c) = self.input.read_chunk(skip) {
                c.commit_all();
                self.taken += (skip / ch.max(1)) as i64;
            }
        }
        if wanted == 0 {
            self.primed = false;
        } else if !self.primed && self.input.slots() >= frames * ch {
            self.primed = true;
        }
    }

    /// Stop every sounding note, `at` frames into the current block.
    fn release_all(&mut self, at: usize) {
        for v in self.graph.nodes.iter_mut().flat_map(|n| n.fx.iter_mut()).filter_map(|(_, s)| instrument(s)) {
            v.release_all();
        }
        for node in self.graph.nodes.iter_mut().filter(|n| n.events.capacity() >= RELEASE.len()) {
            node.events.truncate(node.events.capacity() - RELEASE.len());
            node.events.extend(RELEASE.map(|data| daw_host::Event { wide_cents: 0, frame: 0, data }));
        }
        for i in 0..self.graph.nodes.len() {
            if let Some(out) = self.graph.nodes[i].out {
                for m in RELEASE.into_iter().rev() {
                    self.send_out(out, at, m);
                }
            }
        }
    }

    /// Set each instrument's controllers to their values at the playhead, so a jump into the
    /// middle of a bend or a held pedal plays as it would from the start.
    fn chase(&mut self) {
        // Defer note-ons until the next nonempty playing segment. This also
        // coalesces seeks and handles a loop wrap exactly at a block boundary.
        self.chase_notes = self.playing;
        let pos = self.pos;
        for node in self.graph.nodes.iter_mut() {
            let before = &node.controllers[..node.controllers.partition_point(|e| e.frame < pos)];
            for v in node.fx.iter_mut().filter_map(|(_, s)| instrument(s)) {
                v.reset_controllers();
                for e in before {
                    v.expression(e.message, e.wide_cents);
                }
            }
        }
    }

    fn live_midi(&mut self) {
        let record = self.playing && self.shared.midi_recording.load(Ordering::Relaxed);
        let capture = self.shared.capture_track.load(Ordering::Relaxed);
        while let Ok(m) = self.midi_in.pop() {
            let kind = m.message[0] & 0xF0;
            if capture != 0 && (m.track == 0 || m.track == capture) && matches!(kind, 0x80 | 0x90) {
                let _ = self.live_rec.push(Captured { clock: self.clock, live: m.track == 0, message: m.message, beats: self.graph.tempo.qn_at(self.pos as f64 / self.graph.sample_rate), playing: self.playing });
            }
            if record && m.track == 0 && matches!(kind, 0x80 | 0x90 | 0xB0 | 0xD0 | 0xE0) {
                let _ = self.midi_rec.push((self.pos, m.port, m.message));
            }
            let message = daw_core::expression::device_input(m.message, m.range);
            for i in 0..self.graph.nodes.len() {
                let node = &mut self.graph.nodes[i];
                if !(if m.track == 0 { node.live.is_some_and(|f| daw_core::project::hears(f, m.port, m.message[0])) } else { node.track.0 == m.track }) {
                    continue;
                }
                if node.events.len() < node.events.capacity() {
                    self.idle = Idle::default();
                    node.events.push(daw_host::Event { wide_cents: m.wide_cents, frame: 0, data: message });
                }
                if let Some(out) = node.out {
                    let channel = if m.range > 0 && message[0] & 15 != 0 { message[0] & 15 } else { out.1 };
                    self.send_out((out.0, channel), 0, message);
                }
            }
        }
    }

    /// Take `n` frames of input for monitoring, or silence when the ring runs short. Gives the
    /// frame of the ring the first came in at, when they came.
    fn read_input(&mut self, n: usize) -> Option<i64> {
        let want = n * self.in_ch;
        let buf = &mut self.in_buf[..want];
        if self.primed
            && self.input.slots() >= want
            && let Ok(c) = self.input.read_chunk(want)
        {
            let (a, b) = c.as_slices();
            buf[..a.len()].copy_from_slice(a);
            buf[a.len()..].copy_from_slice(b);
            c.commit_all();
            self.taken += n as i64;
            return Some(self.taken - n as i64);
        }
        self.primed = false;
        buf.fill(0.0);
        None
    }

    /// What the graph plays from disk, once the commands sent so far are in: where each item
    /// reads its clip, and the samples its clicks play.
    pub(crate) fn prepare_export(&mut self) -> (Vec<crate::stream::Span>, Vec<Arc<daw_media::Clip>>) {
        self.exporting = true;
        self.commands();
        let nodes = &self.graph.nodes;
        let spans = nodes.iter().flat_map(|n| &n.items).filter(|r| r.clip.is_streamed()).map(crate::stream::Span::of).collect();
        let samples = nodes.iter().flat_map(|n| &n.clicks).flat_map(|c| &c.sounds).filter_map(|s| s.sample.as_ref()).filter(|s| s.is_streamed()).cloned().collect();
        (spans, samples)
    }

    #[cfg(test)]
    pub(crate) fn profile_early(&mut self, early: Option<crate::graph::Early>) -> Option<crate::graph::Early> {
        std::mem::replace(&mut self.graph.early, early)
    }

    #[cfg(test)]
    pub(crate) fn log_routing_levels(&self, project: &daw_core::Project) {
        let mut from = 0;
        eprintln!("Early folder {:?}", self.graph.early);
        for (level, &end) in self.graph.levels.iter().enumerate() {
            let tracks: Vec<_> = self.graph.nodes[from..end].iter()
                .filter(|n| !n.fx.is_empty())
                .filter_map(|n| project.track(n.track).map(|t| t.name.trim()))
                .collect();
            if !tracks.is_empty() {
                eprintln!("Routing level {level}: {tracks:?}");
            }
            from = end;
        }
    }

    /// Have `n` threads help this one.
    pub(crate) fn set_workers(&mut self, n: usize) {
        if n != self.pool.workers() {
            self.pool = crate::pool::Pool::new(n);
        }
    }

    /// How many threads work out a block: the audio thread and its helpers.
    pub fn threads(&self) -> usize {
        self.pool.workers() + 1
    }

    fn may_rest(&self) -> bool {
        !self.playing && self.count_in.is_none() && !self.exporting && !self.scrub.on && self.preview.is_none()
            && self.reamp.is_none() && !self.shared.recording.load(Ordering::Relaxed)
    }

    /// Fill an interleaved output buffer with `channels` channels.
    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        let started = Instant::now();
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let (latency, jumps) = (self.graph.latency, self.jumps);
        self.commands();
        if jumps != self.jumps || !self.playing {
            self.history.clear();
        } else if self.graph.latency != latency {
            self.history.retime(latency, self.graph.latency);
        }
        self.rendered_from = self.count_in.unwrap_or(self.pos);
        self.shared.out_anchor.set(self.clock, self.shared.epoch.elapsed().as_nanos() as u64 + self.out_delay);
        self.input_backlog(frames);
        self.live_midi();
        if self.feed.consumed() {
            self.graph.meters.clear();
            self.power_frames = 0;
            self.master_peak = [0.0; 2];
            self.master_wide = [0.0; MASTER_CHANNELS];
        } else if self.power_frames > POWER_SPAN {
            self.graph.meters.power.iter_mut().flatten().for_each(|p| *p *= 0.5);
            self.power_frames /= 2;
        }
        let pairs = (channels / 2).clamp(1, crate::graph::OUT_PAIRS);
        let direct_used = self.direct_used.max(pairs);
        let rate = f32::from_bits(self.shared.rate.load(Ordering::Relaxed)).clamp(MIN_RATE, MAX_RATE) as f64;
        let enveloped = self.graph.rate.is_some() && self.playing;
        let scrubbing = self.scrub_follow();
        let varied = scrubbing || (((rate - 1.0).abs() > 1e-4 || enveloped) && (self.playing || self.count_in.is_some()));
        if !varied || self.carried != self.jumps {
            self.rate_carry = 0.0;
            self.carried = self.jumps;
        }
        let moving = if varied && !scrubbing { self.rate_at(self.pos as f64, rate) } else { 1.0 };
        self.shared.moving.store((moving as f32).to_bits(), Ordering::Relaxed);
        // Commands, MIDI, input clocks and meter publication keep running while the
        // graph rests. Never gate a render, a monitored input or an active transport.
        let idle = self.may_rest() && !self.graph.monitoring;
        let hold = self.sample_rate as usize;
        if !idle {
            self.idle = Idle::default();
        }
        let resting = idle && self.idle.asleep;
        let mut done = 0;
        if resting {
            out.fill(0.0);
            self.clock += frames as i64;
            done = frames;
        }
        while done < frames {
            let n = (frames - done).min(MAX_BLOCK);
            // Stereo exports map the master straight to the file with no hardware sends.
            let direct_master = self.exporting && channels == 2 && self.graph.master_outs[0] == Some(([1.0, 1.0], 0));
            for d in self.direct.iter_mut().take(if direct_master { 0 } else { direct_used }) {
                d[..n * 2].fill(0.0);
            }
            if scrubbing {
                self.plan_scrub(n);
            } else {
                self.plan(n, varied.then_some(rate));
            }
            self.block(n, !varied);
            if varied {
                let end = self.reads[n];
                self.rate_carry = end - end.floor();
            }
            self.clock += n as i64;
            let dst = &mut out[done * channels..(done + n) * channels];
            if direct_master {
                dst.copy_from_slice(&self.mix[..n * 2]);
                done += n;
                continue;
            }
            let outs = &self.graph.master_outs;
            for (i, frame) in dst.chunks_exact_mut(channels).enumerate() {
                let pair = |k: usize| {
                    let d = &self.direct[k];
                    let src = |p: usize| if p == 0 { &self.mix } else { &self.wide[p - 1] };
                    if !self.exporting && self.graph.monitors.get(k).is_some_and(|m| !m.fx.is_empty()) {
                        return [d[i * 2], d[i * 2 + 1]];
                    }
                    match outs[k] {
                        Some((g, from)) => {
                            let m = src(from);
                            [m[i * 2] * g[0] + d[i * 2], m[i * 2 + 1] * g[1] + d[i * 2 + 1]]
                        }
                        None => [d[i * 2], d[i * 2 + 1]],
                    }
                };
                if channels == 1 {
                    let [l, r] = pair(0);
                    frame[0] = 0.5 * (l + r);
                } else {
                    frame.fill(0.0);
                    for k in 0..pairs {
                        [frame[2 * k], frame[2 * k + 1]] = pair(k);
                    }
                }
            }
            if self.lead == 0
                && let Some(r) = self.reamp.as_deref_mut()
                && r.play(dst, channels, self.clock - n as i64, &self.shared)
                && let Some(r) = self.reamp.take()
            {
                self.discard(Garbage::Reamp(r));
            }
            done += n;
        }
        let covered = self.history.cover(out, channels);
        if covered > 0 {
            self.transition.apply(&mut out[..covered], channels, self.sample_rate);
            self.transition.pending = self.history.left == 0;
        }
        self.transition.apply(&mut out[covered..], channels, self.sample_rate);
        if self.playing { self.history.remember(out, channels); }
        if idle && !resting {
            self.idle.observe(out, frames);
            if self.idle.settled(hold, self.graph.latency, || graph_echo_gap(&self.graph)) {
                self.transition.pending = true;
                self.was_active = true;
            }
        }
        let budget = frames as f32 / self.sample_rate;
        if budget > 0.0 {
            let used = started.elapsed().as_secs_f32() / budget;
            self.load = self.load * 0.9 + 0.1 * used;
            self.shared.worst.fetch_max(used.to_bits(), Ordering::Relaxed);
        }
        self.publish(started, frames);
        self.shared.cycles.fetch_add(1, Ordering::SeqCst);
    }

    /// How fast the timeline runs at frame `at` (fractional): the master's play rate lane
    /// where it has one, otherwise the transport's `rate`.
    fn rate_at(&self, at: f64, rate: f64) -> f64 {
        let Some(lane) = self.graph.rate.as_deref() else { return rate };
        let (a, b) = self.graph.loop_range;
        let at = if self.graph.looping && self.pos < b && at >= b as f64 && b > a { a as f64 + (at - b as f64) } else { at };
        lane.value_at(at / self.graph.sample_rate).map_or(rate, |r| r.clamp(daw_core::automation::RATE_MIN, MAX_RATE as f64))
    }

    /// Where each of the next `n` output frames reads the timeline: a frame each at 1, or as
    /// fast as the transport's `rate` or the master's play rate lane says frame by frame.
    fn plan(&mut self, n: usize, rate: Option<f64>) {
        let Some(rate) = rate else {
            for (i, x) in self.reads[..=n].iter_mut().enumerate() {
                *x = i as f64;
            }
            return;
        };
        let start = self.pos as f64;
        let mut x = self.rate_carry;
        for i in 0..n {
            self.reads[i] = x;
            x += self.rate_at(start + x, rate);
        }
        self.reads[n] = x;
    }

    /// Whether the stopped transport follows a scrub now, starting or ending one as it's asked.
    fn scrub_follow(&mut self) -> bool {
        let target = f64::from_bits(self.shared.scrub_to.load(Ordering::Relaxed));
        let on = !target.is_nan() && !self.playing && self.count_in.is_none();
        if on != self.scrub.on {
            self.jumps += 1;
            self.release_all(0);
            self.scrub = Scrub { on, last: target, ..Scrub::default() };
        }
        on
    }

    /// Where each of the next `n` output frames reads the timeline while scrubbing: at a speed
    /// following the mouse, which fades out as it comes to rest, or round a short segment from
    /// the mouse, faded in and out at its ends.
    fn plan_scrub(&mut self, n: usize) {
        let target = f64::from_bits(self.shared.scrub_to.load(Ordering::Relaxed)).max(0.0);
        let mode = ScrubMode::of(self.shared.scrub_mode.load(Ordering::Relaxed));
        let rate = self.sample_rate as f64;
        let sc = &mut self.scrub;
        if (target - sc.last).abs() > 0.5 {
            sc.back = target < sc.last;
            sc.last = target;
        }
        let x0 = self.rate_carry;
        let at = self.pos as f64 + x0;
        let step = if mode == ScrubMode::Scrub {
            let want = ((target - at) / (SCRUB_LAG * rate)).clamp(-SCRUB_MAX, SCRUB_MAX);
            let speed = sc.speed + (want - sc.speed) * (1.0 - (-(n as f64) / (SCRUB_EASE * rate)).exp());
            sc.gains = (sc.gains.1, (speed.abs() / SCRUB_QUIET).min(1.0) as f32);
            sc.segment = None;
            speed
        } else {
            let step = if mode == ScrubMode::ScrubLooped && sc.back { -1.0 } else { 1.0 };
            let over = match sc.segment {
                Some((a, b)) if b >= a => at + n as f64 > b,
                Some((_, b)) => at - (n as f64) < b,
                None => true,
            };
            let (a, b) = if over {
                let span = (target, (target + step * SCRUB_SEGMENT * rate).max(0.0));
                sc.segment = Some(span);
                self.pos = target.floor() as i64;
                self.rate_carry = target - target.floor();
                span
            } else {
                sc.segment.unwrap_or((at, at))
            };
            let fade = SCRUB_FADE * rate;
            let edge = |t: f64| ((t - a).abs().min((b - t).abs()) / fade).min(1.0) as f32;
            let t0 = self.pos as f64 + self.rate_carry;
            sc.gains = (edge(t0), edge(t0 + step * n as f64));
            step
        };
        sc.speed = step;
        let x0 = self.rate_carry;
        for (i, x) in self.reads[..=n].iter_mut().enumerate() {
            *x = x0 + step * i as f64;
        }
    }

    /// The first of the block's `n` output frames reading `j` timeline frames past its start
    /// or later, or `n` for none.
    fn reads_past(&self, j: i64, n: usize, unit: bool) -> usize {
        Span { pos: 0, at: &self.reads[..=n], unit, keep: false }.frame_past(j as f64)
    }

    /// Count the output frames from `from` to the block's end, `n`, from `by` timeline frames
    /// further on, where the timeline jumps or starts rolling.
    fn shift(&mut self, from: usize, n: usize, by: i64) {
        for x in &mut self.reads[from..=n] {
            *x -= by as f64;
        }
    }

    fn commands(&mut self) {
        if let Some(old) = self.spare.take()
            && let Err(rtrb::PushError::Full(old)) = self.garbage.push(old)
        {
            self.spare = Some(old);
        }
        let mut wake_tracks = !self.playing;
        while let Ok(command) = self.commands.peek() {
            if self.spare.is_some() && !matches!(command, Command::Play(_) | Command::Pause | Command::Stop | Command::Seek(_) | Command::Strip { .. } | Command::ItemGain { .. }) {
                break;
            }
            // A stopped mix or graph edit can make a previously silent effect audible.
            if wake_tracks {
                for node in &mut self.graph.nodes {
                    node.idle = Idle::default();
                }
                wake_tracks = false;
            }
            self.idle = Idle::default();
            match self.commands.pop() {
                Ok(Command::Graph(mut graph, smooth)) => {
                    self.transition.pending |= smooth;
                    let (new, was) = (&mut *graph, &mut *self.graph);
                    let same_slots = new.nodes.len() == was.nodes.len() && new.nodes.iter().all(|n| {
                        n.prev.and_then(|k| was.nodes.get(k)).is_some_and(|o| o.track == n.track && o.slot == n.slot)
                    });
                    for node in new.nodes.iter_mut() {
                        let Some(old) = node.prev.and_then(|k| was.nodes.get_mut(k)).filter(|o| o.track == node.track) else { continue };
                        node.carry_delays(old, same_slots);
                        if node.over.ids == old.over.ids && let (Some(flow), Some(prev)) = (&mut node.flow, &mut old.flow) {
                            flow.carry_delays(prev);
                        }
                        crate::graph::adopt_chain((&mut node.fx, &mut node.over), (&mut old.fx, &mut old.over));
                        crate::stretch::adopt(&mut node.items, &mut old.items);
                        new.meters.carry(node.slot, &was.meters, old.slot);
                    }
                    // A rebuild can retain a lookahead processor and its buffered
                    // audio. Preserve the positions that audio was read from too.
                    if new.timeline.delay == was.timeline.delay {
                        std::mem::swap(&mut new.timeline, &mut was.timeline);
                    }
                    if new.room.is_empty() {
                        std::mem::swap(&mut new.room, &mut was.room);
                    }
                    if new.master_over.ids == was.master_over.ids && let (Some(flow), Some(prev)) = (&mut new.master_flow, &mut was.master_flow) {
                        flow.carry_delays(prev);
                    }
                    for (m, prev) in new.monitors.iter_mut().zip(&mut was.monitors) {
                        if m.over.ids == prev.over.ids && let (Some(flow), Some(old)) = (&mut m.flow, &mut prev.flow) {
                            flow.carry_delays(old);
                        }
                        crate::graph::adopt_chain((&mut m.fx, &mut m.over), (&mut prev.fx, &mut prev.over));
                    }
                    crate::graph::adopt_chain((&mut graph.master_fx, &mut graph.master_over), (&mut self.graph.master_fx, &mut self.graph.master_over));
                    graph.adopt_plugins(&mut self.graph);
                    self.direct_used = out_used(&graph);
                    let old = std::mem::replace(&mut self.graph, graph);
                    self.discard(Garbage::Graph(old));
                }
                Ok(Command::Strip { generation, node, stage, gain }) => {
                    self.graph.generation = generation;
                    let n = &mut self.graph.nodes[node];
                    n.stage = stage;
                    n.gain = gain;
                }
                Ok(Command::ItemGain { generation, node, region, gain }) => {
                    self.graph.generation = generation;
                    self.graph.nodes[node].items[region].gain = gain;
                }
                Ok(Command::Chain(mut patch, smooth)) => {
                    self.transition.pending |= smooth;
                    patch.apply(&mut self.graph);
                    self.discard(Garbage::Chain(patch));
                }
                Ok(Command::Mix(mut m)) => {
                    m.apply(&mut self.graph);
                    self.direct_used = out_used(&self.graph);
                    self.discard(Garbage::Mix(m));
                }
                Ok(Command::Install(key, mut p)) => {
                    self.graph.install(key, &mut p);
                    self.discard(Garbage::Plugin(p));
                }
                Ok(Command::Preview(clip)) => {
                    self.jumps += 1;
                    self.preview_at = 0;
                    if let Some(old) = std::mem::replace(&mut self.preview, clip) {
                        self.discard(Garbage::Clip(old));
                    }
                }
                Ok(Command::Reamp(out)) => {
                    if let Some(old) = self.reamp.replace(out) {
                        self.discard(Garbage::Reamp(old));
                    }
                }
                Ok(Command::Voices(mut v)) => {
                    if v.generation == self.graph.generation {
                        for (node, list) in self.graph.nodes.iter_mut().zip(v.lists.iter_mut()) {
                            while node.voices.len() < node.voices.capacity()
                                && let Some(voice) = list.pop()
                            {
                                node.voices.push(voice);
                            }
                        }
                    }
                    self.discard(Garbage::Voices(v));
                }
                Ok(Command::Play(lead)) => {
                    if !self.playing && self.count_in.is_none() {
                        self.jumps += 1;
                        self.quiet_beat = None;
                        self.start_pos = self.pos;
                        self.pos = (self.pos - lead.pre_roll.max(0)).max(0);
                        if lead.count_in > 0 {
                            self.count_in = Some(self.pos - lead.count_in);
                            self.click.reset();
                        } else {
                            self.roll();
                        }
                    }
                }
                Ok(Command::Pause) => {
                    self.jumps += 1;
                    self.playing = false;
                    self.click.reset();
                    self.count_in = None;
                    self.release_all(0);
                }
                Ok(Command::Stop) => {
                    self.jumps += 1;
                    self.playing = false;
                    self.click.reset();
                    self.count_in = None;
                    self.pos = self.start_pos;
                    self.release_all(0);
                }
                Ok(Command::Seek(pos)) => {
                    self.jumps += 1;
                    self.playhead.0.clear();
                    self.seeks += 1;
                    self.release_all(0);
                    self.pos = pos.max(0);
                    self.start_pos = self.pos;
                    self.count_in = None;
                    self.chase();
                    self.click.reset();
                    self.quiet_beat = self.playing.then_some(self.pos);
                }
                Err(_) => break,
            }
            self.was_active = true;
        }
    }

    fn discard(&mut self, g: Garbage) {
        if let Err(rtrb::PushError::Full(g)) = self.garbage.push(g) {
            self.spare = Some(g);
        }
    }

    /// `n` output frames, `unit` when each reads a timeline frame of its own.
    fn block(&mut self, n: usize, unit: bool) {
        if let Some(clock) = self.count_in {
            let j = self.pos - clock;
            let left = self.reads_past(j, n, unit);
            self.segment(0, left, unit);
            if left == n {
                return;
            }
            self.count_in = None;
            self.roll();
            self.shift(left, n, j);
            return self.segment(left, n - left, unit);
        }
        let (looping, (a, b)) = (self.graph.looping, self.graph.loop_range);
        let looping = looping && !(self.graph.loop_whole && self.shared.recording.load(Ordering::Relaxed));
        if self.playing && looping && self.pos < b && self.pos as f64 + self.reads[n] >= b as f64 {
            let to_end = b - self.pos;
            let first = self.reads_past(to_end, n, unit);
            self.segment(0, first, unit);
            self.release_all(first);
            self.pos = a;
            self.chase();
            self.shift(first, n, to_end);
            self.segment(first, n - first, unit);
        } else {
            self.segment(0, n, unit);
        }
    }

    /// Output frames `offset` to `offset + n` of the block, through the whole graph in real
    /// time, with media, MIDI, automation and the tempo where `reads` puts the timeline.
    fn segment(&mut self, offset: usize, n: usize, unit: bool) {
        let mut reads = [0.0f64; MAX_BLOCK + 1];
        reads[..=n].copy_from_slice(&self.reads[offset..=offset + n]);
        let span = Span { pos: self.pos, at: &reads[..=n], unit, keep: self.shared.keep_pitch.load(Ordering::Relaxed) };
        let moved = span.moved();
        if n == 0 {
            if self.scrub.on {
                self.pos = (self.pos + moved).max(0);
            } else if self.playing {
                self.pos += moved;
            }
            if let Some(c) = self.count_in.as_mut() {
                *c += moved;
            }
            return;
        }
        if self.playing && !self.exporting {
            self.playhead.note(self.clock + offset as i64, span);
        }
        let g = &mut *self.graph;
        for buf in g.buffers.iter_mut().chain(g.extra.iter_mut().flat_map(|e| e.iter_mut())) {
            buf[..n * 2].fill(0.0);
        }
        let came = if g.monitoring && self.in_ch > 0 { self.read_input(n) } else { None };
        let may_rest = self.may_rest();
        let hold = self.sample_rate as usize;
        let printing = came.filter(|_| self.shared.printing.load(Ordering::Relaxed));
        let g = &mut *self.graph;
        let mix = &mut self.mix[offset * 2..(offset + n) * 2];
        for sum in &mut g.master_sum { sum[..n * 2].fill(0.0); }
        let (pos, end, fade, playing) = (self.pos, self.pos + moved, self.fade, self.playing);
        let chase = playing && std::mem::take(&mut self.chase_notes);
        let heard = playing || self.scrub.on;
        {
            let input = (g.monitoring && self.in_ch > 0).then_some((&self.in_buf[..n * self.in_ch], self.in_ch));
            let span = &span;
            let misses = AtomicU64::new(0);
            let taps = &g.taps;
            let nodes = Shards::new(&mut g.nodes);
            let buffers = Shards::new(&mut g.buffers);
            self.pool.run(nodes.len, g.source_helpers, &|index| {
                let i = g.source_order[index];
                let began = Instant::now();
                // SAFETY: each index is one node, and each node has a buffer of its own.
                let node = unsafe { nodes.get(i) };
                let buf = unsafe { &mut buffers.get(node.slot)[..n * 2] };
                // A stopped source has no clip or MIDI work. Drain its delay before
                // sleeping and continue to read live inputs on every callback.
                if !heard && node.input.is_none() && (node.source_delay.is_none() || node.idle.asleep) {
                    node.took.0 = 0;
                    return;
                }
                if !node.audible && node.can_rest_source && span.unit && taps[node.slot].is_none()
                    && node.input.is_none() && node.live.is_none() && node.out.is_none() && node.outs.is_empty()
                    && node.source_delay.is_none() && node.latency == 0 && node.keys.is_empty() && node.events.is_empty()
                    && node.quiet.iter().all(|q| q.hold != 0)
                {
                    node.took.0 = 0;
                    return;
                }
                if chase && let Some(index) = &node.chase && node.events.capacity() != 0 {
                    // Reserve room for the real events in this block, especially note-offs.
                    let limit = node.events.capacity().saturating_sub(crate::graph::window(&node.midi, pos, end).len());
                    index.emit(&node.midi, pos, |e| {
                        if node.events.len() < limit {
                            node.events.push(daw_host::Event { frame: 0, data: e.message, wide_cents: e.wide_cents });
                        }
                    });
                }
                let missed = sources(node, buf, heard, span, fade, input);
                if missed > 0 {
                    misses.fetch_add(missed, Ordering::Relaxed);
                }
                node.took.0 = began.elapsed().as_nanos() as u64;
            });
            self.misses += misses.into_inner();
        }
        g.reorder();
        let clock = GainClock { span, history: g.timeline.push(span), rate: g.sample_rate, meter: !self.exporting };
        if g.midi_sends {
            send_midi(&mut g.nodes, clock);
        }
        let watch = self.shared.watch.load(Ordering::Relaxed);
        let compared = self.shared.other.load(Ordering::Relaxed);
        let tempo = &g.tempo;
        let recording = self.shared.recording.load(Ordering::Relaxed);
        let cycle = (g.looping && !(g.loop_whole && recording)).then(|| {
            let (a, b) = g.loop_range;
            let seconds = [a as f64 / g.sample_rate, b as f64 / g.sample_rate];
            daw_host::TransportLoop { seconds, beats: seconds.map(|s| tempo.qn_at(s)) }
        });
        let state = daw_host::Transport { playing, recording: playing && recording, cycle, ..Default::default() };
        let transport = &StageClock { input: clock, tempo, factor: 1, lead: 0.0, state: &state }.at(0);
        // Monitored blocks have limited time to run a long final chain.
        // Dispatch only within this block, keeping the same clock and PDC.
        let early = g.early.filter(|_| playing && !self.exporting && self.pool.workers() >= 3)
            .and_then(|plan| FolderWork::new(plan, &g.nodes[plan.index], watch, compared));
        let mut from = 0;
        for (level, &to) in g.levels.iter().enumerate() {
            for node in &mut g.nodes[from..to] {
                if node.auto.iter().any(|a| a.lane.target.pre_fx()) {
                    let input = clock.delayed(node.input_latency);
                    let lanes = node.auto.iter().map(|a| &a.lane).filter(|l| l.target.pre_fx());
                    let gain = |t| {
                        use daw_core::{Target, strip::{PanLaw, PanMode, Stage}};
                        let mode = if node.stage.mode == PanMode::StereoPan { PanMode::StereoPan } else { PanMode::ModernBalance };
                        let mut strip = Stage { mode, law: PanLaw::Flat, ..Stage::default() };
                        for lane in lanes.clone() {
                            let Some(v) = lane.value_at(t) else { continue };
                            match lane.target {
                                Target::PreFxVolume => strip.db = lane.level(0.0, v),
                                Target::PreFxPan => strip.pan = v as f32,
                                Target::PreFxWidth => strip.width = v as f32,
                                _ => {}
                            }
                        }
                        strip.gains()
                    };
                    automated_gain(&mut g.buffers[node.slot][..2*n], &mut g.extra[node.slot], GainClock { meter: false, ..input }, lanes.clone(), gain);
                }
                send_audio((&mut g.buffers, &mut g.extra), node, SendMode::PreFx, clock);
            }
            {
                let prefix = early.and_then(|work| work.prefix(level));
                let nodes = Shards::new(&mut g.nodes);
                let buffers = Shards::new(&mut g.buffers);
                let extra = Shards::new(&mut g.extra);
                let watched = Shard(&mut self.watch_taps as *mut rtrb::Producer<f32>);
                let compare = Shard(&mut self.other_taps as *mut rtrb::Producer<f32>);
                let (taps, shared, costs, order) = (&g.taps, &*self.shared, &*g.costs, &g.order[from..to]);
                let added = usize::from(prefix.is_some());
                self.pool.run(order.len() + added, g.helpers[level].saturating_add(added), &|k| {
                    let began = Instant::now();
                    let (index, stages) = if let Some((index, stages)) = &prefix && k == 0 {
                        assert!(*index >= to);
                        (*index, stages.clone())
                    } else {
                        let index = order[k - added];
                        let start = early.filter(|work| work.plan.index == index).map_or(0, |work| work.split);
                        (index, start..usize::MAX)
                    };
                    // SAFETY: order covers this level once and the optional prefix
                    // belongs to a later level with its own buffer and no keys.
                    let node = unsafe { nodes.get(index) };
                    let slot = node.slot;
                    let buf = unsafe { &mut buffers.get(slot)[..n * 2] };
                    // SAFETY: as the buffers; each node has its own slot.
                    let own = unsafe { &mut extra.get(slot)[..] };
                    // Check after upstream sends, before automation and the FX chain.
                    // Keep routing zeros below so output delays drain and meters clear.
                    let settling = may_rest && node.input.is_none() && node.live.is_none() && node.out.is_none()
                        && node.events.is_empty() && silent(buf, own, n)
                        && node.keys.iter().all(|key| key.from == slot || taps.get(key.from).and_then(Option::as_deref)
                            .and_then(|t| t.get(key.pair)).is_none_or(|b| silent(&b[..n * 2], &[], n)));
                    if !settling {
                        node.idle = Idle::default();
                    } else if node.idle.settled(hold, node.latency, || chain_echo_gap(&node.fx, clock.rate)) {
                        buf.fill(0.0);
                        for b in &mut *own { b[..n * 2].fill(0.0); }
                        node.took.1 = 0;
                        return;
                    }
                    if !node.auto.is_empty() {
                        crate::graph::automate_chain(&node.auto, &mut node.fx, |i| clock.delayed(node.stage_inputs.get(i).copied().unwrap_or(node.input_latency)).secs(0));
                    }
                    let input = clock.delayed(node.input_latency);
                    if let (Some(a), Some(b)) = (node.pre_fx_gain(input.secs(0)), node.pre_fx_gain(input.secs(n))) {
                        let step = (b - a) / n as f32;
                        for (k, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                            let g = a + step * k as f32;
                            f[0] *= g;
                            f[1] *= g;
                        }
                    }
                    let code = watch_code(Some(slot), 0);
                    let out = (watch >> 32 == code >> 32).then(|| unsafe { watched.get() });
                    // SAFETY: as above; only the compared node's chain reaches the other taps.
                    let other = (compared >> 32 == code >> 32).then(|| unsafe { compare.get() });
                    let cells = &costs[node.cost..=node.cost + node.fx.len()];
                    let sent = node.out.is_some().then_some((&mut node.sent, &mut node.sent_sysex));
                    node.passes_midi = run_chain((&mut node.fx, &node.wet, &mut node.over, &mut node.quiet), node.flow.as_deref_mut(), buf, (&mut node.keys, taps, (slot, own)), (&node.events, tempo, transport, clock, &node.stage_inputs), watch, code, (out, other), shared, clock.meter.then_some(&cells[1..]), sent, stages.clone());
                    if stages.end != usize::MAX {
                        node.took.1 += began.elapsed().as_nanos() as u64;
                        return;
                    }
                    node.events.clear();
                    if settling {
                        let peak = own.iter().fold(Idle::peak(buf), |p, b| p.max(Idle::peak(&b[..n * 2])));
                        node.idle.observe_peak(peak, n);
                    }
                    let alone = taps[slot].is_none() && !node.sends.iter().any(|s| s.audio && s.mode == SendMode::PreFader) && !(printing.is_some() && node.track.input_track().is_some());
                    if alone {
                        node.faded = Some(fader(node, buf, own, clock));
                    }
                    node.took.1 += began.elapsed().as_nanos() as u64;
                });
            }
            for k in from..to {
                let node = &mut g.nodes[k];
                let (source, chain) = std::mem::take(&mut node.took);
                g.costs[node.cost].fetch_add(source + chain, Ordering::Relaxed);
                g.source_ns += source;
                g.source_cost[k] += source;
                g.level_ns[level] += chain;
                let (slot, parent) = (node.slot, node.parent);
                if let Some(tap) = g.taps[slot].as_mut() {
                    for (t, b) in tap.iter_mut().zip(std::iter::once(&g.buffers[slot]).chain(g.extra[slot].iter())) {
                        t[..n * 2].copy_from_slice(&b[..n * 2]);
                    }
                }
                if let Some(came) = printing
                    && let Some(track) = node.track.input_track()
                {
                    crate::record::print(&mut self.printed, track, came - node.latency as i64, &g.buffers[slot][..n * 2]);
                }
                for o in &node.outs {
                    // A sleeping plugin's auxiliary buffers still hold its last block.
                    if node.idle.asleep { break; }
                    let Some(at) = node.fx.iter().position(|(k, _)| *k == o.stage) else { continue };
                    let (_, crate::graph::Stage::Plugin { bypass: false, run: Some(p), .. }) = &node.fx[at] else { continue };
                    let lowered = node.over.each.get(at).and_then(|v| v.as_deref());
                    let Some(src) = (match lowered {
                        Some(v) => v.extra(o.pair),
                        None => p.extra(o.pair),
                    }) else {
                        continue;
                    };
                    if may_rest && !silent(&src[..src.len().min(n * 2)], &[], n) {
                        node.idle = Idle::default();
                    }
                    add_into(&mut g.buffers[o.to][..n * 2], src);
                }
                let m = match node.faded.take() {
                    Some(m) => m,
                    None => {
                        send_audio((&mut g.buffers, &mut g.extra), node, SendMode::PreFader, clock);
                        fader(node, &mut g.buffers[slot], &mut g.extra[slot], clock)
                    }
                };
                if clock.meter {
                    let held = &mut g.meters.tracks[slot];
                    *held = [held[0].max(m.post[0]), held[1].max(m.post[1])];
                    let pre = &mut g.meters.pre[slot];
                    *pre = [pre[0].max(m.pre[0]), pre[1].max(m.pre[1])];
                    for (sum, add) in g.meters.power[slot].iter_mut().zip(m.power) {
                        *sum += add;
                    }
                }
                if let Some(c) = self.capture.as_mut()
                    && let Ok(at) = c.tracks.binary_search_by_key(&g.nodes[k].track, |t| t.0)
                {
                    c.outs[c.tracks[at].1].extend_from_slice(&g.buffers[slot][..n * 2]);
                }
                let node = &mut g.nodes[k];
                send_audio((&mut g.buffers, &mut g.extra), node, SendMode::PostFader, clock);
                let parent = parent.filter(|&p| p != slot && node.feeding.is_none_or(|f| f));
                let outward = node.feeding.is_none();
                if parent.is_none() && !(outward && (node.to_master || !node.hw.is_empty())) {
                    continue;
                }
                let (up, into) = node.parent_chans;
                if let Some(d) = node.out_delay.as_mut()
                    && let Some(b) = chan_mut((&mut g.buffers, &mut g.extra), slot, up)
                {
                    d.run(&mut b[..n * 2]);
                }
                if let Some(p) = parent
                    && let Some((src, dst)) = route((&mut g.buffers, &mut g.extra), (slot, up), (p, into))
                {
                    add_into(&mut dst[..n * 2], &src[..n * 2]);
                }
                if !outward {
                    continue;
                }
                if node.to_master
                    && let Some(src) = chan((&g.buffers, &g.extra), slot, up)
                    && let Some(sum) = g.master_sum.get_mut(into)
                {
                    for (d, &x) in sum[..n * 2].iter_mut().zip(src) { *d += f64::from(x); }
                }
                for &(k, gain, from) in &node.hw {
                    let Some(src) = chan((&g.buffers, &g.extra), slot, from) else { continue };
                    for (d, s) in self.direct[k][offset * 2..(offset + n) * 2].as_chunks_mut::<2>().0.iter_mut().zip(src[..n * 2].as_chunks::<2>().0) {
                        d[0] += s[0] * gain[0];
                        d[1] += s[1] * gain[1];
                    }
                }
            }
            from = to;
        }

        let began = (!self.exporting).then(Instant::now);
        let outputs = std::iter::once(&mut *mix).chain(g.master_extra.iter_mut().map(|b| &mut b[..n * 2]));
        for (out, sum) in outputs.zip(&g.master_sum) {
            for (d, &x) in out.iter_mut().zip(sum) { *d = x as f32; }
        }
        let cells = &g.costs[g.master_cost..=g.master_cost + g.master_fx.len()];
        crate::graph::automate_chain(&g.master_params, &mut g.master_fx, |i| clock.delayed(g.master_inputs[i]).secs(0));
        run_chain((&mut g.master_fx, &g.master_wet, &mut g.master_over, &mut g.master_quiet), g.master_flow.as_deref_mut(), &mut mix[..n * 2], (&mut [], &[], (usize::MAX, &mut g.master_extra)), (&[], tempo, transport, clock, &g.master_inputs), watch, watch_code(None, 0), (Some(&mut self.watch_taps), Some(&mut self.other_taps)), &self.shared, (!self.exporting).then_some(&cells[1..]), None, 0..usize::MAX);
        if let Some(start) = began {
            cells[0].fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
        let monitor_clock = clock;
        let gain_clock = clock.delayed(g.latency);
        let clock = self.clock + offset as i64;
        for node in &g.nodes {
            let Some((port, channel)) = node.out else { continue };
            let status = |s: u8| if s >= 0xF0 || s & 0x0F != 0 { s } else { (s & 0xF0) | (channel & 0x0F) };
            if node.passes_midi {
                for e in &node.sent {
                    match e.sysex_start() {
                        Some(at) => crate::midi_out::push_sysex(&mut self.midi_out, port, clock + e.frame as i64, daw_host::sysex_at(&node.sent_sysex, at)),
                        None => {
                            let _ = self.midi_out.push(OutMidi::routed(port, clock + e.frame as i64, e.data, status(e.data[0])));
                        }
                    }
                }
            } else if playing {
                if chase && let Some(index) = &node.chase {
                    index.emit(&node.midi, pos, |e| {
                        let _ = self.midi_out.push(OutMidi::routed(port, clock, e.message, status(e.message[0])));
                    });
                }
                for e in crate::graph::window(&node.midi, pos, end) {
                    let at = span.frame(e.frame as f64).min(n - 1) as i64;
                    let _ = self.midi_out.push(OutMidi::routed(port, clock + at, e.message, status(e.message[0])));
                }
            }
        }
        let output_frame = self.clock + offset as i64;
        let rolling = if self.shared.recording.load(Ordering::Relaxed) { g.click.record } else { g.click.playback };
        let clock = self.count_in.unwrap_or(self.pos);
        if ((self.playing && g.metronome && rolling) || self.count_in.is_some()) && g.sample_rate > 0.0 {
            let rate = g.sample_rate;
            let (qa, qb) = (g.tempo.qn_at((clock as f64 - 0.5) / rate), g.tempo.qn_at((clock + moved) as f64 / rate));
            let quiet = self.quiet_beat.take();
            daw_core::click::metronome(&g.tempo, qa, qb, |q, sound| {
                let beat_pos = (g.tempo.secs_at(q) * rate).round() as i64;
                let at = beat_pos - clock;
                if (0..moved).contains(&at) && quiet != Some(beat_pos) {
                    self.click.schedule(output_frame + span.frame_past(at as f64).min(n - 1) as i64, sound);
                }
            });
        } else {
            self.click.reset();
        }
        self.power_frames += n as u32;
        let master = |buf: &mut [f32]| {
            if g.master_auto.is_empty() { return through(buf, &g.master, &g.master, gain_clock.meter) }
            automated_gain(buf, &mut [], gain_clock, g.master_auto.iter(), |t| {
                let mut fade = 1.0;
                let lanes = g.master_auto.iter().filter(|l| crate::graph::include_lane(l, t, gain_clock.rate, &mut fade));
                let gains = g.master_stage.gains_at(lanes, t);
                daw_core::strip::scaled(&gains, fade)
            })
        };
        master(mix);
        if self.scrub.on {
            let (g0, g1) = self.scrub.gains;
            let step = (g1 - g0) / n as f32;
            for (k, f) in mix.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let g = g0 + step * k as f32;
                f[0] *= g;
                f[1] *= g;
            }
        }
        for (p, e) in g.master_extra.iter_mut().enumerate() {
            let m = master(&mut e[..n * 2]);
            let peaks = &mut self.master_wide[2 * p + 2..2 * p + 4];
            peaks[0] = peaks[0].max(m.post[0]);
            peaks[1] = peaks[1].max(m.post[1]);
            if let Some(w) = self.wide.get_mut(p) {
                w[offset * 2..(offset + n) * 2].copy_from_slice(&e[..n * 2]);
            }
        }
        let at = self.preview_at;
        let audition = self.preview.as_ref().map_or(0, |c| n.min(c.frames().saturating_sub(at)));
        let mut page = None;
        for (i, frame) in mix.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            if i < audition
                && let Some(c) = &self.preview
            {
                let src = at + i;
                if i == 0 || src.is_multiple_of(PAGE) {
                    page = c.page(src / PAGE);
                    if page.is_none() {
                        self.misses += 1;
                    }
                }
                if let Some(p) = page {
                    let j = (src % PAGE) * 2;
                    frame[0] += p.0[j] * PREVIEW_GAIN;
                    frame[1] += p.0[j + 1] * PREVIEW_GAIN;
                }
            }
            self.master_peak[0] = self.master_peak[0].max(frame[0].abs());
            self.master_peak[1] = self.master_peak[1].max(frame[1].abs());
        }
        self.master_wide[..2].copy_from_slice(&self.master_peak);
        crate::record::push(&mut self.taps, mix.len() & !1, mix.iter().copied());
        self.click.add(&g.click, output_frame - g.latency as i64, mix);
        // Combine the hardware send with its routed master pair exactly once.
        // All recording, analysis and metering taps are upstream. The reamp
        // test signal is injected later so calibration remains unprocessed.
        if !self.exporting {
            for (pair, m) in g.monitors.iter_mut().enumerate() {
                if m.fx.is_empty() { continue; }
                let dst = &mut self.direct[pair][offset * 2..(offset + n) * 2];
                if let Some((gain, from)) = g.master_outs[pair] {
                    let src = if from == 0 { &*mix } else { &self.wide[from - 1][offset * 2..(offset + n) * 2] };
                    for (d, s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src.as_chunks::<2>().0) {
                        d[0] += s[0] * gain[0];
                        d[1] += s[1] * gain[1];
                    }
                }
                let slot = crate::monitor_slot(pair);
                run_chain((&mut m.fx, &m.wet, &mut m.over, &mut m.quiet), m.flow.as_deref_mut(), dst,
                    (&mut [], &[], (slot, &mut [])), (&[], tempo, transport, monitor_clock, &m.inputs),
                    watch, watch_code(Some(slot), 0), (Some(&mut self.watch_taps), Some(&mut self.other_taps)),
                    &self.shared, None, None, 0..usize::MAX);
            }
        }
        if self.scrub.on {
            self.pos = (self.pos + moved).max(0);
        } else if self.playing {
            self.pos += moved;
        }
        if let Some(c) = self.count_in.as_mut() {
            *c += moved;
        }
        if let Some(c) = &self.preview {
            self.preview_at += audition;
            if self.preview_at >= c.frames() && self.spare.is_none() {
                let done = self.preview.take().map(Garbage::Clip);
                if let Some(g) = done {
                    self.discard(g);
                }
            }
        }
    }

    fn publish(&mut self, started: Instant, frames: usize) {
        let levels = &self.graph.meters;
        let active = self.playing || self.preview.is_some() || self.master_peak.iter().any(|&p| p > 1e-5) || levels.tracks.iter().chain(&levels.pre).any(|p| p[0] > 1e-5 || p[1] > 1e-5);
        let feed = self.feed.input_buffer_mut();
        if feed.tracks.len() < levels.len()
            && let Some(room) = self.graph.room.iter_mut().find(|r| r.len() >= levels.len())
        {
            room.swap(feed);
        }
        let levels = &self.graph.meters;
        let count = levels.len().min(feed.tracks.len());
        feed.generation = self.graph.generation;
        feed.seeks = self.seeks;
        feed.pos = match self.count_in {
            Some(clock) => clock - self.lead,
            None if self.playing => (self.pos - self.lead).max(self.start_pos.min(self.pos)),
            None => self.pos,
        };
        feed.playing = self.playing || self.count_in.is_some();
        feed.presentation = if self.playing && !self.exporting {
            // out_delay already includes the render-ahead queue. Start from the
            // first frame of this callback, not the transport at the end of it.
            let queued = (self.out_delay as f64 * self.sample_rate as f64 / 1e9).round() as i64;
            let heard = self.clock - frames as i64 - self.graph.latency as i64 - queued;
            self.playhead.at(heard, started, frames)
        } else {
            None
        };
        feed.tracks[..count].copy_from_slice(&levels.tracks[..count]);
        feed.pre[..count].copy_from_slice(&levels.pre[..count]);
        feed.power[..count].copy_from_slice(&levels.power[..count]);
        feed.frames = self.power_frames;
        feed.master = self.master_peak;
        feed.master_wide = self.master_wide;
        feed.master_channels = 2 + 2 * self.graph.master_extra.len();
        feed.load = self.load;
        feed.previewing = self.preview.is_some();
        feed.dsp_frames = frames;
        feed.threads = self.pool.workers() + 1;
        feed.underruns = self.shared.starved.load(Ordering::Relaxed);
        feed.misses = self.misses + feed.underruns;
        self.feed.publish();
        self.shared.pos.store(self.pos, Ordering::Relaxed);
        self.shared.preview_at.store(self.preview_at, Ordering::Relaxed);
        if active || self.was_active {
            self.shared.fresh.store(true, Ordering::Release);
        }
        self.was_active = active;
    }
}

/// Frames summed into the meters' power before it's halved, when the UI isn't reading it.
const POWER_SPAN: u32 = 1 << 20;

/// What a block measured on its way through a gain stage.
#[derive(Default)]
pub(crate) struct Measured {
    pre: [f32; 2],
    post: [f32; 2],
    /// Sums of squares: after, then before.
    power: [f32; 4],
}

/// Split gain ramps at envelope points and item boundaries. Only the mixer
/// splits here, so hosted effects still process their usual blocks.
/// Mirrored circular buffer of timeline positions. Each compensated stage can
/// borrow its input's exact read positions, including across rate changes.
#[derive(Default)]
pub struct Timeline {
    data: Vec<f64>,
    cursor: usize,
    delay: usize,
}

impl Timeline {
    pub fn new(delay: usize) -> Self {
        if delay == 0 { return Self::default() }
        Self { data: vec![0.0; 2 * (delay + MAX_BLOCK + 1)], cursor: delay, delay }
    }

    fn push(&mut self, span: Span<'_>) -> &[f64] {
        if self.delay == 0 { return &[] }
        let len = self.data.len() / 2;
        let start = (self.cursor + len - self.delay) % len;
        let (a, b) = self.data.split_at_mut(len);
        let mut i = self.cursor;
        for j in 0..=span.frames() {
            let t = span.time(j);
            a[i] = t;
            b[i] = t;
            if j < span.frames() {
                i += 1;
                if i == len { i = 0; }
            }
        }
        self.cursor = i;
        &self.data[start..=start + self.delay + span.frames()]
    }
}

#[test]
fn delayed_automation_keeps_timeline_reads_across_block_and_rate_changes() {
    let mut history = Timeline::new(13);
    let mut pos = 0i64;
    let mut expected = std::collections::VecDeque::from([0.0; 13]);
    for k in 0..MAX_BLOCK {
        let at = if k % 2 == 0 { [0.0, 0.25, 1.0, 2.0] } else { [0.0, 2.0, 3.5, 4.0] };
        let span = Span { pos, at: &at, unit: false, keep: false };
        expected.extend(at.map(|v| pos as f64 + v));
        assert_no_alloc::assert_no_alloc(|| {
            let clock = GainClock { span, history: history.push(span), rate: 1.0, meter: true };
            for delay in [0, 1, 7, 13] {
                for i in 0..=3 { assert_eq!(clock.delayed(delay).secs(i), expected[13 - delay + i]); }
            }
        });
        expected.pop_back();
        expected.drain(..3);
        pos += span.moved();
    }
}

#[derive(Clone, Copy)]
struct GainClock<'a> {
    span: Span<'a>,
    history: &'a [f64],
    rate: f64,
    meter: bool,
}

/// Resolve the position heard at this insert, including fractional play rate,
/// upstream delay compensation and the upsampling filter's group delay.
#[derive(Clone, Copy)]
struct StageClock<'a> {
    input: GainClock<'a>,
    tempo: &'a daw_core::TempoMap,
    factor: usize,
    lead: f64,
    state: &'a daw_host::Transport,
}

#[test]
fn delayed_insert_and_oversampled_steps_follow_the_same_musical_clock() {
    let mut map = daw_core::Tempo::new(120.0, 4, 4);
    map.set_signature(2.0, Some((7, 8)));
    let tempo = daw_core::TempoMap::new(map);
    let mut history = Timeline::new(2);
    let previous = Span { pos: 4, at: &[0.0, 1.0, 2.0, 3.0, 4.0], unit: true, keep: false };
    history.push(previous);
    let span = Span { pos: 8, at: &[0.0, 0.5, 1.0, 2.0, 3.0], unit: false, keep: false };
    let clock = GainClock { span, history: history.push(span), rate: 8.0, meter: false };
    let state = daw_host::Transport { playing: true, ..Default::default() };
    let time = StageClock { input: clock.delayed(2), tempo: &tempo, factor: 2, lead: 0.0, state: &state };
    assert_no_alloc::assert_no_alloc(|| {
        let before = time.at(0);
        assert_eq!((before.seconds, before.beats, before.tempo, before.ts_num), (0.75, 1.5, 120.0, 4.0));
        let change = time.at(4);
        assert_eq!((change.seconds, change.beats, change.tempo, change.ts_num, change.ts_denom), (1.0, 2.0, 60.0, 7.0, 8.0));
        assert_eq!((change.bar, change.bar_start), (1, 2.0));
        assert_eq!((before.bar, before.bar_start), (0, 0.0));
        assert_eq!(time.at(5).seconds, 1.03125);
        let up = StageClock { lead: 0.5, ..time };
        assert_eq!(up.at(1).seconds, before.seconds);
    });
}

impl StageClock<'_> {
    fn origin(self) -> f64 {
        let span = self.input.span;
        (span.pos as f64 - self.lead * self.pace(0)) / self.input.rate
    }

    fn pace(self, frame: usize) -> f64 {
        let span = self.input.span;
        if span.unit { return 1.0 }
        let delta = span.at[frame + 1] - span.at[frame];
        // A held position during preroll or a jump at a loop edge is not a tempo.
        if delta == 0.0 || delta.abs() > MAX_RATE as f64 + 1e-6 { 1.0 } else { delta }
    }

    fn at(self, offset: usize) -> daw_host::Transport {
        let frame = offset / self.factor;
        let fraction = (offset % self.factor) as f64 / self.factor as f64;
        let pace = self.pace(frame);
        let seconds = self.origin() + (self.input.span.at[frame] + fraction * pace) / self.input.rate;
        let beats = self.tempo.qn_at(seconds);
        let tempo = self.tempo.bpm_at_qn(beats) * pace.abs();
        let (bar, bar_start, num, den) = self.tempo.measure_at(beats);
        daw_host::Transport { tempo, seconds, beats, bar, bar_start, ts_num: num as f64, ts_denom: den as f64, ..*self.state }
    }
}

impl GainClock<'_> {
    fn delayed(self, frames: usize) -> Self {
        if frames == 0 { return self }
        let len = self.span.at.len();
        let start = self.history.len() - len - frames;
        let at = &self.history[start..start + len];
        Self { span: Span { pos: 0, at, unit: false, keep: self.span.keep }, ..self }
    }

    fn secs(self, i: usize) -> f64 { self.span.time(i) / self.rate }

    fn end<'a>(self, start: usize, lanes: impl Iterator<Item = &'a daw_core::Lane>) -> (usize, f64) {
        let n = self.span.frames();
        if self.span.backward() { return (start + 1, self.secs(start)) }
        let now = self.secs(start);
        let mut edge = f64::INFINITY;
        let mut limit = n;
        for lane in lanes {
            if lane.mute_transition(now, self.rate).is_some() { return (start + 1, now) }
            let points = &lane.curve.points;
            let i = points.partition_point(|p| p.at <= now);
            if let Some(p) = points.get(i) {
                edge = edge.min(p.at);
                // Curves and fader ramps are nonlinear in amplitude. Bound the length of each
                // gain chord relative to the ramp, down to one sample for fast moves.
                if i > 0 && points[i - 1].value != p.value {
                    let a = points[i - 1];
                    if a.shape.curved_gain() || matches!(lane.target, daw_core::Target::Pan | daw_core::Target::SendPan { .. } | daw_core::Target::Width | daw_core::Target::PreFxPan | daw_core::Target::PreFxWidth) {
                        limit = limit.min(start.saturating_add(a.shape.gain_interval((p.at - a.at) * self.rate)));
                    }
                }
            }
            for item in &lane.items {
                if let Some(t) = item.next_boundary(now) { edge = edge.min(t); }
                if let Some((shape, duration)) = item.segment(now) {
                    limit = limit.min(start.saturating_add(shape.gain_interval(duration * self.rate)));
                }
            }
        }
        if edge > self.secs(limit) { return (limit, self.secs(limit)) }
        let end = self.span.at[..n].partition_point(|x| (self.span.pos as f64 + x) / self.rate < edge).max(start + 1);
        // Approach a step from the left. The next slice starts with the new value.
        (end, edge.next_down().max(now))
    }
}

fn automated_gain<'a>(buf: &mut [f32], extra: &mut [crate::graph::Buffer], clock: GainClock,
    lanes: impl Iterator<Item = &'a daw_core::Lane> + Clone, gain: impl Fn(f64) -> daw_core::strip::Gains) -> Measured {
    let mut total = Measured { pre: [0.0; 2], post: [0.0; 2], power: [0.0; 4] };
    let mut a = 0;
    while a < clock.span.frames() {
        let (b, until) = clock.end(a, lanes.clone());
        let g0 = gain(clock.secs(a));
        let g1 = if b == a + 1 { g0 } else { gain(until) };
        for e in extra.iter_mut() { through(&mut e[2*a..2*b], &g0, &g1, false); }
        let m = through(&mut buf[2*a..2*b], &g0, &g1, clock.meter);
        if a == 0 && b == clock.span.frames() { return m }
        for i in 0..2 {
            total.pre[i] = total.pre[i].max(m.pre[i]);
            total.post[i] = total.post[i].max(m.post[i]);
        }
        for i in 0..4 { total.power[i] += m.power[i]; }
        a = b;
    }
    total
}

fn fader(node: &crate::graph::Node, buf: &mut [f32], extra: &mut [crate::graph::Buffer], clock: GainClock) -> Measured {
    if node.idle.asleep { return Measured::default(); }
    if node.automated() {
        let clock = clock.delayed(node.latency);
        let lanes = node.auto.iter().chain(node.vca.iter().filter(|v| !v.pre_fx).flat_map(|v| &v.auto))
            .filter(|a| a.param.is_none() && !a.lane.target.pre_fx()).map(|a| &a.lane);
        return automated_gain(buf, extra, clock, lanes, |t| node.gain_at(t, clock.rate))
    }
    let gain = if node.audible { node.gain } else { daw_core::strip::SILENT };
    let n = clock.span.frames();
    for e in extra.iter_mut() { through(&mut e[..n * 2], &gain, &gain, false); }
    through(&mut buf[..n * 2], &gain, &gain, clock.meter)
}

fn through(buf: &mut [f32], g0: &daw_core::strip::Gains, g1: &daw_core::strip::Gains, meter: bool) -> Measured {
    let mut m = Measured { pre: [0.0; 2], post: [0.0; 2], power: [0.0; 4] };
    let frames = buf.len() / 2;
    let step = 1.0 / frames.max(1) as f32;
    let still = g0 == g1;
    if !meter && still {
        if *g0 != daw_core::strip::UNITY {
            for frame in buf.as_chunks_mut::<2>().0 {
                *frame = daw_core::strip::apply(g0, *frame);
            }
        }
        return m;
    }
    for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let [l, r] = *frame;
        let g = if still { *g0 } else { daw_core::strip::lerp(g0, g1, i as f32 * step) };
        *frame = daw_core::strip::apply(&g, [l, r]);
        if !meter { continue }
        m.pre = [m.pre[0].max(l.abs()), m.pre[1].max(r.abs())];
        m.post = [m.post[0].max(frame[0].abs()), m.post[1].max(frame[1].abs())];
        m.power[0] += frame[0] * frame[0];
        m.power[1] += frame[1] * frame[1];
        m.power[2] += l * l;
        m.power[3] += r * r;
    }
    m
}

/// Every track's channels: each one's pair 1/2, and its pairs past that by slot.
type Chans<'a> = (&'a mut [crate::graph::Buffer], &'a mut [Box<[crate::graph::Buffer]>]);

/// Pair `p` of track `slot`, 0 being its main buffer.
fn chan<'a>((buffers, extra): (&'a [crate::graph::Buffer], &'a [Box<[crate::graph::Buffer]>]), slot: usize, p: usize) -> Option<&'a crate::graph::Buffer> {
    if p == 0 { buffers.get(slot) } else { extra.get(slot)?.get(p - 1) }
}

fn chan_mut<'a>((buffers, extra): Chans<'a>, slot: usize, p: usize) -> Option<&'a mut crate::graph::Buffer> {
    if p == 0 { buffers.get_mut(slot) } else { extra.get_mut(slot)?.get_mut(p - 1) }
}

/// Pair `pa` of track `a` to read and pair `pb` of track `b` to write, unless they're one.
fn route<'a>((buffers, extra): Chans<'a>, (a, pa): (usize, usize), (b, pb): (usize, usize)) -> Option<(&'a crate::graph::Buffer, &'a mut crate::graph::Buffer)> {
    match (pa, pb) {
        (0, 0) => pair(buffers, a, b),
        (0, _) => Some((buffers.get(a)?, extra.get_mut(b)?.get_mut(pb - 1)?)),
        (_, 0) => Some((extra.get(a)?.get(pa - 1)?, buffers.get_mut(b)?)),
        _ => {
            let (src, dst) = pair(extra, a, b)?;
            Some((src.get(pa - 1)?, dst.get_mut(pb - 1)?))
        }
    }
}

/// Mix `node`'s sends taken at `mode` into their tracks for the block from `t0` to `t1`.
fn send_audio((buffers, extra): Chans, node: &mut crate::graph::Node, mode: SendMode, clock: GainClock) {
    let (audible, slot) = (node.audible, node.slot);
    let clock = clock.delayed(if mode == SendMode::PreFx { node.input_latency } else { node.latency });
    for s in node.sends.iter_mut().filter(|s| s.audio && s.mode == mode && (audible || s.delay.is_some())) {
        let Some((src, dst)) = route((buffers, extra), (slot, s.chans.0), (s.slot, s.chans.1)) else { continue };
        let n = clock.span.frames();
        if !audible || s.auto.is_empty() {
            let gain = if audible { s.gain } else { [0.0; 2] };
            mix_into(&src[..2*n], &mut dst[..2*n], (gain, gain), s.mono, s.delay.as_mut());
            continue;
        }
        let mut a = 0;
        while a < n {
            let (b, until) = clock.end(a, s.auto.iter());
            let gains = (s.gain_at(clock.secs(a)), s.gain_at(until));
            mix_into(&src[2*a..2*b], &mut dst[2*a..2*b], gains, s.mono, s.delay.as_mut());
            a = b;
        }
    }
}

/// Copy each audible track's MIDI for the block into the tracks it sends it to, in time order.
/// Nodes come before the tracks they send to, so MIDI passed on carries on.
fn send_midi(nodes: &mut [crate::graph::Node], clock: GainClock) {
    for k in 0..nodes.len() {
        if !nodes[k].audible {
            continue;
        }
        for i in 0..nodes[k].sends.len() {
            let s = &nodes[k].sends[i];
            let j = s.node;
            if !s.midi || j <= k || j >= nodes.len() {
                continue;
            }
            let (lo, hi) = nodes.split_at_mut(j);
            let (src, dst) = (&lo[k].events, &mut hi[0].events);
            let send = &lo[k].sends[i];
            for e in src {
                if !send.auto.is_empty() && send.muted_at(clock.secs((e.frame as usize).min(clock.span.frames()))) { continue }
                if dst.len() == dst.capacity() {
                    break;
                }
                let at = dst.partition_point(|x| x.frame <= e.frame);
                dst.insert(at, *e);
            }
        }
    }
}

/// Add `src`'s first `n` frames into `dst`, mixed to mono first when `mono`, scaled by a gain
/// moving from `g0` to `g1` across them and through `delay` when there is one.
fn mix_into(src: &[f32], dst: &mut [f32], (g0, g1): ([f32; 2], [f32; 2]), mono: bool, delay: Option<&mut crate::graph::Delay>) {
    let n = src.len() / 2;
    let step = 1.0 / n.max(1) as f32;
    let gain = |i: usize, s: &[f32; 2]| {
        let u = i as f32 * step;
        let [l, r] = if mono { [(s[0] + s[1]) * 0.5; 2] } else { *s };
        [l * (g0[0] + (g1[0] - g0[0]) * u), r * (g0[1] + (g1[1] - g0[1]) * u)]
    };
    let pairs = dst[..n * 2].as_chunks_mut::<2>().0.iter_mut().zip(src[..n * 2].as_chunks::<2>().0).enumerate();
    match delay {
        Some(line) => {
            for (i, (d, s)) in pairs {
                let o = line.push(gain(i, s));
                d[0] += o[0];
                d[1] += o[1];
            }
        }
        None => {
            for (i, (d, s)) in pairs {
                let o = gain(i, s);
                d[0] += o[0];
                d[1] += o[1];
            }
        }
    }
}

/// `from`'s buffer to read and `to`'s to write, unless they're the same.
fn pair<T>(buffers: &mut [T], from: usize, to: usize) -> Option<(&T, &mut T)> {
    if from < to {
        let (lo, hi) = buffers.split_at_mut(to);
        Some((&lo[from], &mut hi[0]))
    } else if from > to {
        let (lo, hi) = buffers.split_at_mut(from);
        Some((&hi[0], &mut lo[to]))
    } else {
        None
    }
}

/// Add `src` into `dst`, as far as the shorter goes.
fn add_into(dst: &mut [f32], src: &[f32]) {
    for (d, s) in dst.iter_mut().zip(src) {
        *d += s;
    }
}

fn echo_gap(stage: &crate::graph::Stage, rate: f64) -> usize {
    let crate::graph::Stage::Builtin(fx) = stage else { return 0 };
    let seconds = fx.echo_gap_seconds();
    // Include the frame at the far end, even when it lands on a block edge.
    if seconds > 0. { (f64::from(seconds) * rate).ceil() as usize + 1 } else { 0 }
}

fn chain_echo_gap(fx: &[(usize, crate::graph::Stage)], rate: f64) -> usize {
    fx.iter().map(|(_, stage)| echo_gap(stage, rate)).sum()
}

fn graph_echo_gap(graph: &crate::graph::Graph) -> usize {
    // Parallel tracks cannot feed one another within a scheduling level.
    // Across levels, allow an upstream echo to enter another wet delay.
    let monitors = graph.monitors.iter().map(|m| chain_echo_gap(&m.fx, graph.sample_rate)).max().unwrap_or(0);
    let mut gap = chain_echo_gap(&graph.master_fx, graph.sample_rate) + monitors;
    let mut start = 0;
    for &end in &graph.levels {
        gap += graph.nodes[start..end].iter().map(|n| chain_echo_gap(&n.fx, graph.sample_rate)).max().unwrap_or(0);
        start = end;
    }
    gap
}

/// Analog emulations can generate a permanent noise floor. Allow a second
/// of silence, or two below -60 dBFS, before resting the stopped graph.
#[derive(Default)]
pub(crate) struct Idle {
    asleep: bool,
    hold: Option<usize>,
    quiet: usize,
    silent: usize,
}

impl Idle {
    fn peak(out: &[f32]) -> f32 {
        out.iter().fold(0.0f32, |a, v| a.max(v.abs()))
    }

    fn observe(&mut self, out: &[f32], frames: usize) {
        self.observe_peak(Self::peak(out), frames);
    }

    fn observe_peak(&mut self, peak: f32, frames: usize) {
        if peak >= 1e-3 { self.hold = None; }
        self.silent = if peak < 1e-5 { self.silent.saturating_add(frames) } else { 0 };
        self.quiet = if peak < 1e-3 { self.quiet.saturating_add(frames) } else { 0 };
    }

    fn resting(&self, rate: usize) -> bool {
        self.silent >= rate || self.quiet >= 2 * rate
    }

    fn settled(&mut self, rate: usize, latency: usize, gap: impl FnOnce() -> usize) -> bool {
        if self.asleep { return true; }
        if !self.resting(rate + latency) { return false; }
        // Scan only once when about to sleep. A finite interval, not a
        // permanent veto, lets even a muted or frozen delay eventually rest.
        let hold = *self.hold.get_or_insert_with(|| rate.max(gap()) + latency);
        self.asleep = self.resting(hold);
        self.asleep
    }
}

#[test]
fn playhead_follows_the_delayed_audio_without_changing_transport() {
    let mut p = daw_core::Project { metronome: false, ..Default::default() };
    let mut track = p.new_track();
    track.items.push(daw_core::Item::audio("pulse.wav", 0.0, 1.0));
    p.tracks.push(track);
    p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
    let mut signal = vec![0.0; 48_000];
    signal[4096] = 0.5;
    let clip = Arc::new(Clip::from_planes("pulse.wav", 48_000, [signal.clone(), signal]));
    let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(clip.clone()));
    assert!(engine.latency() > 0);
    proc.set_lead(64);
    proc.set_output_delay(4_000_000); // 192 frames including the 64 queued frames
    engine.play();
    let mut out = [0.0; 128];
    let mut pulse = None;
    let mut checked = false;
    for block in 0..100 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        let feed = engine.feed();
        let shown = feed.presentation.unwrap();
        assert_eq!(feed.pos, block * 64);
        if let Some(i) = out.as_chunks::<2>().0.iter().position(|f| f[0].abs() > 0.1) {
            pulse = Some((block + 3, i));
        }
        if let Some((when, offset)) = pulse && block == when {
            checked = true;
            assert!((shown.position(offset as f64) - 4096.0).abs() <= 1.0);
        }
    }
    assert!(checked, "the pulse reached the simulated output");
    engine.seek(5.0);
    proc.process(&mut out, 2);
    assert_eq!(engine.feed().audible_secs(48_000.0), 5.0);
    engine.pause();
    proc.process(&mut out, 2);
    assert!(engine.feed().presentation.is_none());
}

#[test]
fn playhead_keeps_loop_wraps_and_rate_changes_in_device_time() {
    let mut head = Playhead::new();
    head.note(0, Span { pos: 800, at: &[0.0, 1.0, 2.0], unit: true, keep: false });
    head.note(2, Span { pos: 100, at: &[0.0, 0.5, 1.0], unit: false, keep: false });
    assert_eq!(head.at(1, Instant::now(), 2).unwrap().position(0.0), 801.0);
    assert_eq!(head.at(2, Instant::now(), 2).unwrap().position(1.0), 100.5);
}

#[test]
fn paused_long_echo_survives_silence_then_sleeps() {
    const RATE: usize = 16_000;
    for (monitor, master, auto_bypass) in [(true, false, false), (false, false, true), (false, true, false)] {
        let mut project = daw_core::Project { metronome: false, ..Default::default() };
        let mut track = project.new_track();
        track.items.push(daw_core::Item::audio("pulse.wav", 0., 1.));
        let mut echo = daw_core::FxSlot::builtin(daw_core::Builtin::Delay(daw_core::fx::Delay {
            sync: false, time_ms: 2000., mix: 1., feedback: 0., ..Default::default()
        }));
        echo.auto_bypass = auto_bypass;
        if master { project.master.fx.push(echo); } else { track.fx.push(echo); }
        let id = track.id;
        project.tracks.push(track);
        if monitor {
            let mut live = project.new_track();
            live.armed = true;
            live.monitor = true;
            live.input = daw_core::Input::Audio { channel: 0, stereo: false };
            project.tracks.push(live);
        }
        let mut samples = vec![0.; RATE];
        samples[256..272].fill(0.5);
        let clip = Arc::new(Clip::from_planes("pulse.wav", RATE as u32, [samples.clone(), samples]));
        let (mut engine, mut proc) = crate::Engine::offline(&project, RATE as u32);
        proc.set_workers(0);
        engine.sync(&project, |_| Some(clip.clone()));
        engine.play();
        let mut out = [0.; 1024];
        proc.process(&mut out, 2);
        engine.pause();
        let mut first = None;
        for block in 1..160 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
            if first.is_none() && let Some(i) = out.iter().position(|s| s.abs() > 0.01) {
                first = Some(block * 512 + i / 2);
            }
        }
        assert!(first.is_some_and(|frame| frame.abs_diff(2 * RATE + 256) <= 8),
            "expected the delayed pulse, got {first:?} (monitor {monitor}, master {master}, auto {auto_bypass})");
        assert_eq!(proc.idle.asleep, !monitor);
        if monitor {
            // Otherwise global sleep may win a block before the track checks its timer.
            assert!(proc.graph.nodes.iter().find(|n| n.track == id).unwrap().idle.asleep);
        }
    }
}

#[test]
fn paused_tracks_rest_independently_and_clear_their_performance_and_peak_meters() {
    let mut p = daw_core::Project { metronome: false, ..Default::default() };
    let mut dry = p.new_track();
    dry.items.push(daw_core::Item::audio("dc.wav", 0.0, 2.0));
    dry.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
    p.tracks.push(dry);
    let mut sounding = p.new_track();
    sounding.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Tone generator").unwrap()));
    p.tracks.push(sounding);
    let clip = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 96_000], vec![0.25; 96_000]]));
    let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
    proc.set_workers(0);
    engine.sync(&p, |_| Some(clip.clone()));
    let mut out = [0.0; 1024];
    engine.play();
    proc.process(&mut out, 2);
    assert!(engine.feed().tracks[0][0] > 0.0);
    engine.pause();
    for _ in 0..110 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    }
    engine.feed();
    engine.performance();
    for _ in 0..10 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    }
    let perf = engine.performance();
    assert_eq!(perf.tracks[0].cpu, 0.0);
    assert_eq!(perf.tracks[0].fx[0].cpu, 0.0);
    assert!(perf.tracks[1].fx[0].cpu > 0.0);
    let meters = engine.feed();
    assert_eq!(meters.tracks[0], [0.0; 2]);
    assert_eq!(meters.pre[0], [0.0; 2]);
    assert_eq!(meters.power[0], [0.0; 4]);
    assert!(meters.tracks[1][0] > 0.0);
    engine.play();
    assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    assert!(engine.feed().tracks[0][0] > 0.0);
    assert!(engine.performance().tracks[0].fx[0].cpu > 0.0);
}

#[test]
fn early_folder_matches_serial_through_resume_and_delay_compensation() {
    use daw_core::{Builtin, FxSlot, Input, Project};
    let mut p = Project { metronome: false, ..Default::default() };
    for (index, count) in [1, 4, 1, 4, 1, 0, 8, 0, 4, 4].into_iter().enumerate() {
        let mut t = p.new_track();
        for i in 0..count {
            let effect = if index == 6 && i == 1 { "Limiter" } else { "Compressor" };
            t.fx.push(FxSlot::builtin(Builtin::new(effect).unwrap()));
        }
        p.tracks.push(t);
    }
    for (child, parent) in [(0, 1), (1, 8), (8, 4), (2, 3), (3, 9), (9, 4), (5, 6), (7, 6)] {
        p.tracks[child].parent = Some(p.tracks[parent].id);
    }
    for i in [0, 5, 7] {
        let track = &mut p.tracks[i];
        track.armed = true;
        track.monitor = true;
        track.input = Input::Audio { channel: 0, stereo: false };
    }
    let mut lane = daw_core::Lane::new(daw_core::Target::Volume);
    lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, -12.0), daw_core::Point::new(0.5, 0.0)]);
    p.tracks[5].automation.push(lane);
    let render = |workers, frames: usize| {
        let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
        proc.set_workers(workers);
        engine.sync(&p, |_| None);
        engine.play();
        let mut out = vec![0.0; 256 * frames * 2];
        let mut input = vec![0.0; frames];
        for (k, audio) in out.chunks_exact_mut(frames * 2).enumerate() {
            if k == 96 { engine.pause(); }
            if k == 160 { engine.play(); }
            if k == 180 { engine.watch(Some((Some(6), 1))); }
            if k == 205 { engine.watch(None); }
            for (i, sample) in input.iter_mut().enumerate() {
                *sample = ((k * frames + i) as f32 * 0.05).sin() * 0.15;
            }
            engine.offline_input(&input, 1, None);
            assert_no_alloc::assert_no_alloc(|| proc.process(audio, 2));
        }
        let plan = proc.graph.early.unwrap();
        assert!(plan.first.is_some_and(|first| first < plan.level));
        let folder = &proc.graph.nodes[plan.index];
        assert!(FolderWork::new(plan, folder, 0, 0).is_some());
        assert!(FolderWork::new(plan, folder, watch_code(Some(6), 1), 0).is_none());
        assert!(FolderWork::new(plan, folder, 0, watch_code(Some(6), 1)).is_none());
        assert_eq!(proc.graph.nodes[plan.index].slot, 6);
        assert!(plan.index >= proc.graph.levels[plan.level]);
        assert!(proc.graph.latency > 0);
        out
    };
    for frames in [128, 256, 512, 1024] {
        let serial = render(0, frames);
        assert!(serial.iter().any(|x| x.abs() > 0.01));
        assert!(serial.iter().zip(render(4, frames)).all(|(a, b)| a.to_bits() == b.to_bits()));
    }
    let mut lane = daw_core::Lane::new(daw_core::Target::PreFxPan);
    lane.curve = daw_core::Curve::new(vec![daw_core::Point::new(0.0, 0.5)]);
    p.tracks[6].automation.push(lane);
    let (_, proc) = crate::Engine::offline(&p, 48_000);
    assert!(proc.graph.early.is_none());
}

#[test]
fn overlapping_folder_chains_preserve_the_monitored_mix() {
    use daw_core::{Builtin, FxSlot, Input, Project, SendMode, TrackSend};
    let mut p = Project { metronome: false, ..Default::default() };
    for count in [3, 1, 2, 3, 2, 0] {
        let mut t = p.new_track();
        for _ in 0..count {
            t.fx.push(FxSlot::builtin(Builtin::new("Compressor").unwrap()));
        }
        p.tracks.push(t);
    }
    for (child, parent) in [(0, 1), (1, 2), (3, 4)] {
        p.tracks[child].parent = Some(p.tracks[parent].id);
    }
    for i in [0, 3] {
        let track = &mut p.tracks[i];
        track.armed = true;
        track.monitor = true;
        track.input = Input::Audio { channel: 0, stereo: false };
    }
    // A silent pre-FX send pins the short branch to its original level.
    let send = TrackSend::new(p.tracks[4].id);
    p.tracks[5].sends.push(send);
    let render = |mut p: Project, mode| {
        p.tracks[5].sends[0].mode = mode;
        let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
        proc.set_workers(3);
        engine.sync(&p, |_| None);
        engine.play();
        let mut out = vec![0.0; 256 * 160];
        for (k, audio) in out.as_chunks_mut::<256>().0.iter_mut().enumerate() {
            let input: [f32; 128] = std::array::from_fn(|i| ((k * 128 + i) as f32 * 0.05).sin() * 0.15);
            engine.offline_input(&input, 1, None);
            assert_no_alloc::assert_no_alloc(|| proc.process(audio, 2));
        }
        let level = |slot| {
            let index = proc.graph.nodes.iter().position(|n| n.slot == slot).unwrap();
            proc.graph.levels.partition_point(|&end| end <= index)
        };
        let packed = mode == SendMode::PostFader && p.tracks[3].midi_out.is_none();
        assert_eq!(level(0) == level(3), packed);
        assert!(level(0) < level(1) && level(1) < level(2) && level(3) < level(4));
        out
    };
    let reference = render(p.clone(), SendMode::PreFx);
    let packed = render(p.clone(), SendMode::PostFader);
    p.tracks[3].midi_out = Some(daw_core::MidiOut { port: "out".into(), channel: 0 });
    let external = render(p, SendMode::PostFader);
    assert!(reference.iter().any(|x| x.abs() > 0.01));
    assert!(reference.iter().zip(packed).all(|(a, b)| a.to_bits() == b.to_bits()));
    assert!(reference.iter().zip(external).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn monitored_mix_matches_serial_across_pause_and_resume() {
    let mut p = daw_core::Project { metronome: false, ..Default::default() };
    let mut bus = p.new_track();
    let parent = bus.id;
    bus.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
    p.tracks.push(bus);
    for i in 0..6 {
        let mut track = p.new_track();
        track.parent = Some(parent);
        track.armed = i < 3;
        track.monitor = track.armed;
        track.input = daw_core::Input::Audio { channel: 0, stereo: false };
        track.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
        p.tracks.push(track);
    }
    let render = |workers| {
        let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
        proc.set_workers(workers);
        engine.sync(&p, |_| None);
        let mut out = vec![0.0; 256 * 800];
        for (block, audio) in out.as_chunks_mut::<256>().0.iter_mut().enumerate() {
            match block {
                0 | 640 => engine.play(),
                160 => engine.pause(),
                _ => {}
            }
            let input: [f32; 128] = std::array::from_fn(|i| ((block * 128 + i) as f32 * 0.03).sin() * 0.05);
            engine.offline_input(&input, 1, None);
            assert_no_alloc::assert_no_alloc(|| proc.process(audio, 2));
            if block == 640 {
                assert_eq!(proc.graph.source_helpers, usize::MAX);
                assert!(proc.graph.helpers.iter().all(|&n| n == usize::MAX));
            }
        }
        for range in [0..160, 160..640, 640..800] {
            assert!(out[range.start * 256..range.end * 256].iter().any(|v| v.abs() > 0.01));
        }
        out
    };
    let serial = render(0);
    let parallel = render(3);
    assert!(serial.iter().zip(parallel).all(|(&a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn paused_tracks_wake_on_midi_and_upstream_signal_without_disturbing_live_inputs() {
    let mut p = daw_core::Project { metronome: false, ..Default::default() };
    let mut parent = p.new_track();
    let folder = parent.id;
    parent.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
    p.tracks.push(parent);
    let mut synth = p.new_track();
    let instrument = synth.id;
    synth.parent = Some(folder);
    synth.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
    p.tracks.push(synth);
    let mut live = p.new_track();
    live.armed = true;
    live.monitor = true;
    live.input = daw_core::Input::Audio { channel: 0, stereo: false };
    live.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Compressor").unwrap()));
    p.tracks.push(live);
    let (mut engine, mut proc) = crate::Engine::offline(&p, 48_000);
    proc.set_workers(0);
    engine.sync(&p, |_| None);
    let mut out = [0.0; 1024];
    for _ in 0..120 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    }
    assert!(proc.graph.monitoring);
    for node in &proc.graph.nodes {
        assert_eq!(node.idle.asleep, node.input.is_none());
    }
    engine.send_midi(instrument, [0x90, 60, 100]);
    assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    assert!(engine.feed().tracks[0][0] > 0.0);
    assert!(proc.graph.nodes.iter().all(|n| !n.idle.asleep));
}

#[test]
fn a_tail_restarts_the_idle_timer_but_analog_noise_eventually_rests() {
    let mut idle = Idle::default();
    idle.observe(&[0.0003; 100], 100);
    assert!(!idle.resting(100));
    idle.observe(&[0.05], 1);
    idle.observe(&[0.0003; 199], 199);
    assert!(!idle.resting(100));
    idle.observe(&[0.0003], 1);
    assert!(idle.resting(100));
}

/// If a live edit increases total latency, the next output position moves
/// backward. Use the audio already heard at those positions until the new
/// processors have filled. Never read across transport changes or device layouts.
#[derive(Default)]
struct OutputHistory {
    samples: Box<[f32]>,
    channels: usize,
    write: usize,
    read: usize,
    valid: usize,
    left: usize,
}

impl OutputHistory {
    fn new(rate: f32, channels: usize) -> Self {
        let channels = channels.min(MASTER_CHANNELS);
        Self { samples: vec![0.0; (rate as usize / 2) * channels].into_boxed_slice(), channels, ..Self::default() }
    }

    fn clear(&mut self) {
        self.valid = 0;
        self.left = 0;
    }

    fn retime(&mut self, old: usize, new: usize) {
        let frames = (self.left + new).saturating_sub(old);
        // Don't loop a short fragment or play stale samples on a cold start.
        self.left = if frames <= self.valid { frames } else { 0 };
        if self.left > 0 {
            self.read = (self.write + self.samples.len() - self.left * self.channels) % self.samples.len();
        }
    }

    fn cover(&mut self, out: &mut [f32], channels: usize) -> usize {
        if self.left == 0 { return 0; }
        if self.channels != channels {
            self.clear();
            return 0;
        }
        let frames = self.left.min(out.len() / channels);
        let n = frames * channels;
        let start = self.read;
        self.read = (start + n) % self.samples.len();
        let first = n.min(self.samples.len() - start);
        out[..first].copy_from_slice(&self.samples[start..start + first]);
        out[first..n].copy_from_slice(&self.samples[..n - first]);
        self.left -= frames;
        n
    }

    fn remember(&mut self, out: &[f32], channels: usize) {
        if self.channels != channels || self.samples.is_empty() { return; }
        let n = (out.len() / channels * channels).min(self.samples.len());
        let end = out.len() / channels * channels;
        let data = &out[end - n..end];
        let first = n.min(self.samples.len() - self.write);
        self.samples[self.write..self.write + first].copy_from_slice(&data[..first]);
        self.samples[..n - first].copy_from_slice(&data[first..]);
        self.write = (self.write + n) % self.samples.len();
        self.valid = (self.valid + n / channels).min(self.samples.len() / channels);
    }
}

// A live bypass can remove a stateful or high-latency processor immediately.
// Decay the discontinuity over one millisecond without running a second graph.
struct Transition {
    pending: bool,
    left: usize,
    previous: [f32; MASTER_CHANNELS],
    step: [f32; MASTER_CHANNELS],
    valid: usize,
}

impl Default for Transition {
    fn default() -> Self {
        Self { pending: false, left: 0, previous: [0.0; MASTER_CHANNELS], step: [0.0; MASTER_CHANNELS], valid: 0 }
    }
}

impl Transition {
    fn apply(&mut self, out: &mut [f32], channels: usize, rate: f32) {
        let n = channels.min(MASTER_CHANNELS);
        let frames = out.len() / channels;
        if frames == 0 { return }
        if self.pending && self.valid == channels {
            self.left = (rate * 0.001).round().max(1.0) as usize;
            for (i, sample) in out[..n].iter().enumerate() {
                self.step[i] = (self.previous[i] - sample) / self.left as f32;
            }
        }
        self.pending = false;
        if self.valid != channels { self.left = 0; }
        for frame in out.chunks_exact_mut(channels).take(self.left) {
            for (sample, step) in frame[..n].iter_mut().zip(&self.step) {
                *sample += step * self.left as f32;
            }
            self.left -= 1;
        }
        let start = (frames - 1) * channels;
        self.previous[..n].copy_from_slice(&out[start..start + n]);
        self.valid = channels;
    }
}

#[cfg(test)]
mod retirement_tests {
    use super::*;

    #[test]
    fn latency_increase_reads_the_right_frames_across_callbacks_and_wraps() {
        let mut history = OutputHistory::new(16.0, 2);
        let mut samples = [0.0; 12];
        assert_no_alloc::assert_no_alloc(|| {
            history.remember(&[0., 0., 1., -1., 2., -2., 3., -3., 4., -4., 5., -5.], 2);
            history.remember(&[6., -6., 7., -7., 8., -8., 9., -9.], 2);
            history.retime(3, 8);
            for chunk in samples.chunks_mut(4) {
                history.cover(chunk, 2);
                history.remember(chunk, 2);
            }
            history.retime(0, 4);
            history.clear();
            history.retime(0, 4);
            assert_eq!(history.cover(&mut samples, 2), 0);
        });
        assert_eq!(samples, [5., -5., 6., -6., 7., -7., 8., -8., 9., -9., 0., 0.]);
    }

    #[test]
    fn bypass_declick_spans_short_callbacks_without_allocation() {
        let mut ramp = Transition::default();
        let mut buf = [0.0; 128];
        assert_no_alloc::assert_no_alloc(|| {
            ramp.apply(&mut [1.0; 32], 2, 48000.0);
            ramp.pending = true;
            for block in buf.chunks_mut(32) { ramp.apply(block, 2, 48000.0); }
        });
        assert_eq!(buf[0], 1.0);
        assert!(buf.windows(2).all(|w| (w[0] - w[1]).abs() < 0.022));
        assert_eq!(buf[96], 0.0);
    }

    #[test]
    fn plugin_installs_wait_while_retired_objects_have_nowhere_to_go() {
        let (mut engine, mut processor) = crate::Engine::offline(&Default::default(), 48_000);
        for _ in 0..processor.garbage.slots() + 2 {
            assert!(engine.commands.push(Command::Install(123, Box::new(None))).is_ok());
        }
        assert_no_alloc::assert_no_alloc(|| processor.commands());
        assert!(processor.spare.is_some());
        assert_eq!(processor.commands.slots(), 1);
        engine.poll();
        assert_no_alloc::assert_no_alloc(|| processor.commands());
        assert!(processor.spare.is_none());
        assert_eq!(processor.commands.slots(), 0);
    }
}
