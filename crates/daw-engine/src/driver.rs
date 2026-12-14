use crate::processor::{Processor, Shared};
use crate::record::Capture;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::Arc;
use crossbeam_utils::atomic::AtomicCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const PREFERRED_FRAMES: u32 = 256;

/// `$build::<T>(..)` with `T` the sample type of `$format`, or an error naming `$what`.
macro_rules! by_format {
    ($format:expr, $what:literal, $build:ident($($arg:expr),* $(,)?)) => {
        match $format {
            SampleFormat::F32 => $build::<f32>($($arg),*),
            SampleFormat::I16 => $build::<i16>($($arg),*),
            SampleFormat::U16 => $build::<u16>($($arg),*),
            SampleFormat::I32 => $build::<i32>($($arg),*),
            SampleFormat::I24 => $build::<cpal::I24>($($arg),*),
            SampleFormat::F64 => $build::<f64>($($arg),*),
            f => Err(format!(concat!("unsupported ", $what, " {}"), f)),
        }
    };
}

/// Copy samples into another sample format.
#[inline]
fn convert<'a, S: Copy + 'a, D: FromSample<S>>(dst: &mut [D], src: impl IntoIterator<Item = &'a S>) {
    for (d, s) in dst.iter_mut().zip(src) {
        *d = D::from_sample_(*s);
    }
}
const NULL_FRAMES: usize = 256;

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub host: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub error: Option<String>,
    /// Why the device differs from the one asked for.
    pub note: Option<String>,
    pub input: Option<InputInfo>,
    pub input_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputInfo {
    pub name: String,
    pub channels: u16,
    /// Why the input differs from the one asked for.
    pub note: Option<String>,
}

/// An output device and what it can run at.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub rates: Vec<u32>,
    /// The smallest and largest frames per callback, when the backend says.
    pub buffer: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostDevices {
    pub id: String,
    pub default: bool,
    pub devices: Vec<OutputDevice>,
    pub inputs: Vec<OutputDevice>,
}

fn describe(d: &cpal::Device, default_id: Option<&cpal::DeviceId>, input: bool) -> Option<OutputDevice> {
    let id = d.id().ok()?;
    let name = d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| id.to_string());
    let configs: Vec<_> = if input { d.supported_input_configs().ok()?.collect() } else { d.supported_output_configs().ok()?.collect() };
    let rates = RATES.into_iter().filter(|r| configs.iter().any(|c| (c.min_sample_rate()..=c.max_sample_rate()).contains(r))).collect();
    let buffer = configs.iter().find_map(|c| match c.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        _ => None,
    });
    Some(OutputDevice { default: default_id == Some(&id), id: id.to_string(), name, rates, buffer })
}

const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

/// Every audio backend on this system and its output devices. Slow on some backends, so call
/// it when the user asks, not every frame.
pub fn devices() -> Vec<HostDevices> {
    let default_host = cpal::default_host().id();
    cpal::available_hosts()
        .into_iter()
        .filter_map(|id| {
            let host = cpal::host_from_id(id).ok()?;
            let default_id = host.default_output_device().and_then(|d| d.id().ok());
            let devices = host.output_devices().ok()?.filter_map(|d| describe(&d, default_id.as_ref(), false)).collect();
            let default_in = host.default_input_device().and_then(|d| d.id().ok());
            let inputs = host.input_devices().map(|ds| ds.filter_map(|d| describe(&d, default_in.as_ref(), true)).collect()).unwrap_or_default();
            Some(HostDevices { id: id.name().to_string(), default: id == default_host, devices, inputs })
        })
        .collect()
}

/// Resolve both endpoints together. Never use a device's position in another
/// host's enumeration, or silently substitute the default for a missing name.
pub fn imported_devices(host: &str, output: &str, input: &str) -> Option<(String, String)> {
    let id = cpal::available_hosts().into_iter().find(|id| id.name().eq_ignore_ascii_case(host))?;
    let backend = cpal::host_from_id(id).ok()?;
    let find = |name: &str, input: bool| {
        let devices = if input { backend.input_devices().ok()? } else { backend.output_devices().ok()? };
        let mut matches = devices.filter_map(|device| {
            let id = device.id().ok()?;
            let desc = device.description().ok()?;
            (desc.name() == name || id.id() == name).then(|| id.to_string())
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    };
    Some((find(output, false)?, find(input, true)?))
}

pub(crate) enum Driver {
    Device(cpal::Stream, Option<std::thread::JoinHandle<()>>),
    Null(Option<std::thread::JoinHandle<()>>),
}

/// Frames the render-ahead thread works out at a time.
const AHEAD_BLOCK: usize = 256;

/// Shared by the device callback and the thread that works the sound out ahead of it.
pub(crate) struct Ahead {
    /// The render-ahead thread holds the processor and fills the ring.
    on: AtomicBool,
    /// Frames written before the latest transport move: the callback skips anything earlier.
    flush_to: AtomicU64,
    /// How far behind the callback its audio plays, in nanoseconds.
    device_delay: AtomicU64,
    /// The transport was rolling in the latest frames worked out.
    rolling: AtomicBool,
    /// Timeline frame at each block boundary, published with the audio ring.
    /// A stopped block has no anchor. Never timestamp input from the worker's
    /// current position, which can lead the hardware by the whole queue.
    positions: Box<[AtomicI64]>,
    /// Frames to keep ready.
    lead: usize,
    automatic: bool,
}

/// Work the sound out ahead into `ring`, `lead` frames deep, while nothing needs it live. Hands
/// the processor back through `slot` once something does, after the frames it made already.
fn render_ahead(a: Arc<Ahead>, slot: Slot, mut ring: rtrb::Producer<f32>, channels: usize, rate: u32, shared: Arc<Shared>) {
    let mut held: Option<Box<Processor>> = None;
    let mut buf = vec![0.0f32; AHEAD_BLOCK * channels];
    let mut written = 0u64;
    let capacity = ring.buffer().capacity() / channels;
    let block_time = Duration::from_secs_f64(AHEAD_BLOCK as f64 / rate as f64);
    while !shared.stop.load(Ordering::Relaxed) {
        if !a.on.load(Ordering::Acquire) {
            std::thread::park_timeout(Duration::from_millis(50));
            continue;
        }
        if held.is_none() {
            held = slot.take();
        }
        let Some(p) = held.as_mut() else {
            std::thread::park_timeout(block_time);
            continue;
        };
        if !p.can_anticipate() || (a.automatic && !p.needs_headroom()) {
            p.set_lead(0);
            slot.store(held.take());
            a.on.store(false, Ordering::Release);
            continue;
        }
        let have = capacity - ring.slots() / channels;
        if have + AHEAD_BLOCK > a.lead {
            std::thread::park_timeout(block_time / 2);
            continue;
        }
        p.set_lead(have);
        p.set_output_delay(a.device_delay.load(Ordering::Relaxed) + (have as f64 * 1e9 / rate as f64) as u64);
        let jumps = p.jumps();
        assert_no_alloc::assert_no_alloc(|| p.process(&mut buf, channels));
        if p.jumps() != jumps {
            a.flush_to.store(written, Ordering::Release);
        }
        let (rolling, from) = p.transport();
        a.rolling.store(rolling, Ordering::Relaxed);
        if let Ok(chunk) = ring.write_chunk_uninit(buf.len()) {
            let slot = (written / AHEAD_BLOCK as u64) as usize % a.positions.len();
            a.positions[slot].store(if rolling { from } else { i64::MIN }, Ordering::Relaxed);
            chunk.fill_from_iter(buf.iter().copied());
            written += AHEAD_BLOCK as u64;
        }
    }
}

pub(crate) struct Probe {
    host: cpal::HostId,
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    buffer: Option<u32>,
    pub outputs: std::ops::Range<usize>,
    pub info: DeviceInfo,
    /// Set when the chosen device or rate wasn't available and a default stood in.
    pub fallback: Option<String>,
}

pub(crate) fn probe(want: &daw_core::AudioSettings) -> Result<Probe, String> {
    let mut fallback = None;
    let host = match want.host.as_deref().map(|h| h.parse::<cpal::HostId>().map_err(|_| h.to_string()).and_then(|id| cpal::host_from_id(id).map_err(|e| e.to_string()))) {
        Some(Ok(h)) => h,
        Some(Err(e)) => {
            fallback = Some(format!("audio system {e} isn't available, using the default"));
            cpal::default_host()
        }
        None => cpal::default_host(),
    };
    let chosen = want.device.as_deref().and_then(|id| id.parse::<cpal::DeviceId>().ok()).and_then(|id| host.device_by_id(&id));
    if want.device.is_some() && chosen.is_none() {
        fallback = Some("the chosen output device isn't connected, using the default".into());
    }
    let device = chosen.or_else(|| host.default_output_device()).ok_or("no audio output device")?;
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    let config = match want.sample_rate {
        Some(rate) if rate != default.sample_rate() => {
            let ranges: Vec<_> = device.supported_output_configs().map_err(|e| e.to_string())?.collect();
            let pick = ranges
                .iter()
                .filter(|c| c.channels() == default.channels() || c.channels() >= 2)
                .filter(|c| (c.min_sample_rate()..=c.max_sample_rate()).contains(&rate))
                .max_by_key(|c| (c.sample_format() == default.sample_format(), c.channels() == default.channels()));
            match pick {
                Some(c) => c.with_sample_rate(rate),
                None => {
                    fallback = Some(format!("the device can't run at {rate} Hz, using {} Hz", default.sample_rate()));
                    default
                }
            }
        }
        _ => default,
    };
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Default output".into());
    let info = DeviceInfo { host: host.id().name().to_string(), name, sample_rate: config.sample_rate(), channels: config.channels(), error: None, note: None, input: None, input_error: None };
    Ok(Probe { outputs: 0..info.channels as usize, host: host.id(), device, config, buffer: want.buffer.or_else(|| (host.id().name() != "ASIO").then_some(PREFERRED_FRAMES)), info, fallback })
}

/// Only the thread holding the single box may render. The callback and render-ahead
/// thread exchange one pointer, never a mutex or a freshly allocated processor.
pub(crate) type Slot = Arc<AtomicCell<Option<Box<Processor>>>>;
const _: () = assert!(AtomicCell::<Option<Box<Processor>>>::is_lock_free());

pub(crate) fn processor_slot(processor: Processor) -> Slot {
    Arc::new(AtomicCell::new(Some(Box::new(processor))))
}

/// Open the probed device. The processor waits in `slot` until the first callback takes it, so
/// on failure it is still there for the null driver.
/// Start a render-ahead thread keeping `lead` frames ready, when `lead` isn't 0.
pub(crate) fn ahead(slot: &Slot, shared: &Arc<Shared>, channels: usize, rate: u32, lead: usize, automatic: bool) -> Option<(AheadReader, std::thread::JoinHandle<()>)> {
    if lead == 0 {
        return None;
    }
    let positions = (0..lead.div_ceil(AHEAD_BLOCK)).map(|_| AtomicI64::new(i64::MIN)).collect();
    let a = Arc::new(Ahead { positions, on: AtomicBool::new(false), flush_to: AtomicU64::new(0), device_delay: AtomicU64::new(0), rolling: AtomicBool::new(false), lead, automatic });
    let (producer, consumer) = rtrb::RingBuffer::new(lead * channels);
    let (a2, slot2, shared2) = (a.clone(), slot.clone(), shared.clone());
    let h = std::thread::Builder::new().name("audio-ahead".into()).spawn(move || render_ahead(a2, slot2, producer, channels, rate, shared2)).ok()?;
    Some((AheadReader { a, ring: consumer, read: 0, thread: h.thread().clone() }, h))
}

/// The sound worked out ahead, as the callback reads it.
pub(crate) struct AheadReader {
    a: Arc<Ahead>,
    ring: rtrb::Consumer<f32>,
    read: u64,
    thread: std::thread::Thread,
}

pub(crate) fn open(probe: &Probe, slot: &Slot, shared: Arc<Shared>, ahead_ms: Option<u32>) -> Result<Driver, String> {
    let mut config: cpal::StreamConfig = probe.config.config();
    if let Some(buffer) = probe.buffer && let cpal::SupportedBufferSize::Range { min, max } = probe.config.buffer_size() {
        config.buffer_size = cpal::BufferSize::Fixed(buffer.clamp(*min, *max));
    }
    let channels = probe.config.channels() as usize;
    let rate = probe.config.sample_rate();
    let lead = (ahead_ms.unwrap_or(50).min(500) as usize * rate as usize / 1000).next_multiple_of(AHEAD_BLOCK);
    let (r, handle) = ahead(slot, &shared, channels, rate, lead, ahead_ms.is_none()).unzip();
    let stream = match build_any(probe, config, slot, shared.clone(), r) {
        Ok(s) => s,
        Err(_) if config.buffer_size != cpal::BufferSize::Default => {
            config.buffer_size = cpal::BufferSize::Default;
            build_any(probe, config, slot, shared.clone(), None)?
        }
        Err(e) => return Err(e),
    };
    stream.play().map_err(|e| e.to_string())?;
    Ok(Driver::Device(stream, handle))
}

fn build_any(probe: &Probe, config: cpal::StreamConfig, slot: &Slot, shared: Arc<Shared>, ahead: Option<AheadReader>) -> Result<cpal::Stream, String> {
    let channels = probe.config.channels() as usize;
    by_format!(probe.config.sample_format(), "sample format", build(&probe.device, config, channels, probe.outputs.clone(), slot.clone(), shared, ahead))
}

impl AheadReader {
    /// Fill the start of `out` from the ring, skipping anything from before a transport move.
    /// Returns frames filled, worker ownership, and the first frame's capture anchor.
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize, delay: u64) -> (usize, bool, Option<i64>) {
        let on = self.a.on.load(Ordering::Acquire);
        self.a.device_delay.store(delay, Ordering::Relaxed);
        let ready = self.ring.slots() / channels;
        let flush = self.a.flush_to.load(Ordering::Acquire);
        let skip = (flush.saturating_sub(self.read) as usize).min(ready);
        if skip > 0
            && let Ok(c) = self.ring.read_chunk(skip * channels)
        {
            c.commit_all();
            self.read += skip as u64;
        }
        let want = out.len() / channels;
        let n = (ready - skip).min(want);
        let mut anchor = None;
        if n > 0
            && let Ok(c) = self.ring.read_chunk(n * channels)
        {
            // Observe the matching timestamp after acquiring the samples, before
            // committing the read lets the worker recycle this block.
            let slot = (self.read / AHEAD_BLOCK as u64) as usize % self.a.positions.len();
            let from = self.a.positions[slot].load(Ordering::Relaxed);
            if from != i64::MIN {
                anchor = Some(from.saturating_add((self.read % AHEAD_BLOCK as u64) as i64));
            }
            let (a, b) = c.as_slices();
            convert(out, a.iter().chain(b));
            c.commit_all();
            self.read += n as u64;
        }
        if on { self.thread.unpark(); }
        (n, on, anchor)
    }
}

/// Open the input device the settings name, at the output's rate, on the same audio system.
pub(crate) fn open_input(probe: &Probe, want: &daw_core::AudioSettings, settings: Option<&daw_core::Settings>, capture: Capture, shared: Arc<Shared>) -> Result<(cpal::Stream, InputInfo), String> {
    if want.input.as_deref() == Some("") {
        return Err("input is off".into());
    }
    // ASIO is duplex. Reopening a different default driver can return the
    // wrong channels or fail while the selected output owns the interface.
    let mut note = None;
    let device = if probe.info.host.eq_ignore_ascii_case("ASIO") {
        probe.device.clone()
    } else {
        let host = cpal::host_from_id(probe.host).map_err(|e| e.to_string())?;
        let chosen = want.input.as_deref().and_then(|id| id.parse::<cpal::DeviceId>().ok()).and_then(|id| host.device_by_id(&id));
        if want.input.is_some() && chosen.is_none() {
            note = Some("The chosen input isn't connected, using the default".to_string());
        }
        chosen.or_else(|| host.default_input_device()).ok_or("no audio input device")?
    };
    let rate = probe.config.sample_rate();
    let default = device.default_input_config().map_err(|e| e.to_string())?;
    let config = if default.sample_rate() == rate {
        default
    } else {
        let ranges: Vec<_> = device.supported_input_configs().map_err(|e| e.to_string())?.collect();
        ranges
            .iter()
            .filter(|c| (c.min_sample_rate()..=c.max_sample_rate()).contains(&rate))
            .max_by_key(|c| (c.sample_format() == default.sample_format(), c.channels() == default.channels()))
            .map(|c| c.with_sample_rate(rate))
            .ok_or_else(|| format!("the input can't run at {rate} Hz"))?
    };
    let mut stream_config: cpal::StreamConfig = config.config();
    if let Some(buffer) = probe.buffer && let cpal::SupportedBufferSize::Range { min, max } = config.buffer_size() {
        stream_config.buffer_size = cpal::BufferSize::Fixed(buffer.clamp(*min, *max));
    }
    let channels = config.channels() as usize;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Default input".into());
    let inputs = settings.and_then(|s| s.input_ports.get(&format!("{}/{}", probe.info.host, name))).map_or(0..channels, |p| p.range(channels));
    if inputs.is_empty() { return Err("No input channels enabled for this device".into()); }
    let stream = by_format!(config.sample_format(), "input sample format", build_input(&device, stream_config, channels, inputs, capture, shared, rate))?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, InputInfo { name, channels: config.channels(), note }))
}

// Either half of a duplex device can disappear first. Let the UI finish
// the take and replace both streams together, outside the driver callback.
fn stream_status(shared: &Shared, kind: cpal::ErrorKind) {
    use cpal::ErrorKind::{DeviceChanged, DeviceNotAvailable, StreamInvalidated};
    if matches!(kind, DeviceChanged | DeviceNotAvailable | StreamInvalidated) {
        shared.reopen.store(true, Ordering::Relaxed);
        shared.fresh.store(true, Ordering::Release);
    }
}

fn build_input<T>(device: &cpal::Device, config: cpal::StreamConfig, channels: usize, inputs: std::ops::Range<usize>, mut capture: Capture, shared: Arc<Shared>, rate: u32) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let watch = shared.clone();
    let mut scratch = vec![0.0f32; 8192 * channels];
    device
        .build_input_stream(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                assert_no_alloc::assert_no_alloc(|| {
                    let captured = info.timestamp().capture.as_nanos() as i64;
                    let mut done = 0usize;
                    for chunk in data.chunks(scratch.len()) {
                        let buf = &mut scratch[..chunk.len()];
                        convert(buf, chunk);
                        let buf = pack_inputs(buf, channels, &inputs);
                        let at = captured + (done as f64 * 1e9 / rate as f64) as i64;
                        let moving = f32::from_bits(shared.moving.load(std::sync::atomic::Ordering::Relaxed)) as f64;
                        let place = |(pos, played): (i64, u64)| pos + ((at - played as i64) as f64 * 1e-9 * rate as f64 * moving).round() as i64;
                        capture.input_at(buf, inputs.len(), || shared.anchor.get().map(place), || shared.out_anchor.get().map(place));
                        done += chunk.len() / channels;
                    }
                });
            },
            move |err: cpal::Error| {
                if err.kind() != cpal::ErrorKind::Xrun {
                    watch.input_errors.fetch_add(1, Ordering::Relaxed);
                    stream_status(&watch, err.kind());
                } else {
                    watch.dropouts.fetch_add(1, Ordering::Relaxed);
                    if watch.recording.load(Ordering::Relaxed) {
                        watch.recording_dropouts.fetch_add(1, Ordering::Relaxed);
                    }
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// The output callback's work: the sound worked out ahead when there is some, then the rest
/// worked out now, handing the processor to the render-ahead thread when it can take over.
pub(crate) struct Feeder {
    held: Option<Box<Processor>>,
    scratch: Vec<f32>,
    ahead: Option<AheadReader>,
    slot: Slot,
    shared: Arc<Shared>,
    channels: usize,
    rate: f64,
}

impl Feeder {
    pub(crate) fn new(slot: Slot, shared: Arc<Shared>, channels: usize, rate: u32, ahead: Option<AheadReader>) -> Feeder {
        Feeder { held: None, scratch: vec![0.0; 8192 * channels], ahead, slot, shared, channels, rate: rate as f64 }
    }

    /// Fill `out`, whose first frame plays at `playback` nanoseconds, `delay` after now.
    pub(crate) fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], delay: u64, playback: u64) {
        let channels = self.channels;
        let frames = (out.len() / channels) as u32;
        if self.shared.frames.swap(frames, Ordering::Relaxed) != frames {
            self.shared.fresh.store(true, Ordering::Release);
        }
        let mut done = 0;
        if let Some(r) = self.ahead.as_mut() {
            let (n, on, from) = assert_no_alloc::assert_no_alloc(|| r.fill(out, channels, delay));
            done = n;
            if let Some(from) = from {
                self.shared.anchor.set(from, playback);
            } else if on || n > 0 {
                self.shared.anchor.clear();
            }
            if on {
                if n * channels < out.len() {
                    out[n * channels..].iter_mut().for_each(|s| *s = T::EQUILIBRIUM);
                    if r.a.rolling.load(Ordering::Relaxed) {
                        self.shared.starved.fetch_add(1, Ordering::Relaxed);
                    }
                }
                return;
            }
        }
        let out = &mut out[done * channels..];
        if out.is_empty() {
            return;
        }
        if self.held.is_none() {
            self.held = self.slot.take();
        }
        let Some(p) = self.held.as_mut() else {
            out.iter_mut().for_each(|s| *s = T::EQUILIBRIUM);
            return;
        };
        p.set_output_delay(delay);
        let (scratch, shared) = (&mut self.scratch, &self.shared);
        let starts = playback + (done as f64 * 1e9 / self.rate) as u64;
        assert_no_alloc::assert_no_alloc(|| {
            let mut from = None;
            for chunk in out.chunks_mut(scratch.len()) {
                let buf = &mut scratch[..chunk.len()];
                p.process(buf, channels);
                from.get_or_insert(p.transport().1);
                convert(chunk, buf.iter());
            }
            if let (true, Some(from)) = (p.transport().0, from) {
                shared.anchor.set(from, starts);
            } else {
                shared.anchor.clear();
            }
        });
        if let Some(r) = self.ahead.as_ref()
            && done == 0
            && !p.transport().0
            && p.can_anticipate()
            && (!r.a.automatic || p.needs_headroom())
            && frames as usize + AHEAD_BLOCK <= r.a.lead
        {
            self.slot.store(self.held.take());
            r.a.on.store(true, Ordering::Release);
            r.thread.unpark();
        }
    }

    /// Whether the callback is working the sound out itself.
    #[cfg(test)]
    pub(crate) fn direct(&self) -> bool {
        self.held.is_some()
    }
}

// Project channels always start at zero. Unmapped ports must never leak audio.
// Compact selected channels in place. The destination never starts past its source.
fn pack_inputs<'a, T: Copy>(buf: &'a mut [T], channels: usize, range: &std::ops::Range<usize>) -> &'a [T] {
    if range.len() == channels { return buf; }
    let mut written = 0;
    for start in (0..buf.len() / channels).map(|frame| frame * channels) {
        buf.copy_within(start + range.start..start + range.end, written);
        written += range.len();
    }
    &buf[..written]
}

fn map_outputs<T: Copy>(buf: &mut [T], channels: usize, range: &std::ops::Range<usize>, silence: T) {
    let width = range.len();
    if width == channels { return }
    for frame in buf.chunks_exact_mut(channels) {
        frame.copy_within(..width, range.start);
        frame[..range.start].fill(silence);
        frame[range.end..].fill(silence);
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, channels: usize, outputs: std::ops::Range<usize>, slot: Slot, shared: Arc<Shared>, ahead: Option<AheadReader>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let watch = shared.clone();
    let mut feeder = Feeder::new(slot, shared, channels, config.sample_rate, ahead);
    device
        .build_output_stream(
            config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                feeder.fill(out, ts.playback.duration_since(ts.callback).as_nanos() as u64, ts.playback.as_nanos() as u64);
                map_outputs(out, channels, &outputs, T::EQUILIBRIUM);
            },
            move |err: cpal::Error| {
                if err.kind() == cpal::ErrorKind::Xrun {
                    watch.dropouts.fetch_add(1, Ordering::Relaxed);
                } else {
                    watch.output_errors.fetch_add(1, Ordering::Relaxed);
                }
                stream_status(&watch, err.kind());
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// Open the loaded ASIO driver's own settings, where it keeps its buffer size.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn asio_panel() -> Result<(), String> {
    unsafe extern "C" {
        #[link_name = "\u{1}?ASIOControlPanel@@YAJXZ"]
        fn asio_control_panel() -> i32;
    }
    match unsafe { asio_control_panel() } {
        0 | 0x3f48_47a0 => Ok(()),
        e => Err(format!("the driver couldn't open its settings (ASIO error {e})")),
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(crate) fn asio_panel() -> Result<(), String> {
    Err("ASIO isn't in this build".into())
}

/// Drives the processor from a timer when no audio device is available, so transport and
/// meters still work.
pub(crate) fn null(mut processor: Processor, sample_rate: u32, shared: Arc<Shared>) -> Driver {
    let handle = std::thread::Builder::new()
        .name("audio-null".into())
        .spawn(move || {
            let mut buf = vec![0.0f32; NULL_FRAMES * 2];
            shared.frames.store(NULL_FRAMES as u32, Ordering::Relaxed);
            let period = Duration::from_secs_f64(NULL_FRAMES as f64 / sample_rate as f64);
            let mut next = Instant::now();
            while !shared.stop.load(Ordering::Relaxed) {
                processor.process(&mut buf, 2);
                next += period;
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                } else {
                    next = now;
                }
            }
        })
        .expect("spawn null audio thread");
    Driver::Null(Some(handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use daw_core::{Item, Project};
    use daw_media::Clip;

    const RATE: u32 = 48_000;

    #[test]
    fn stream_loss_requests_reopen_but_an_xrun_does_not() {
        let (engine, _processor) = crate::Engine::offline(&daw_core::Project::default(), RATE);
        assert_no_alloc::assert_no_alloc(|| {
            stream_status(&engine.shared, cpal::ErrorKind::Xrun);
            assert!(!engine.wants_reopen());
            stream_status(&engine.shared, cpal::ErrorKind::DeviceNotAvailable);
            assert!(engine.wants_reopen());
        });
    }

    #[test]
    fn port_ranges_shift_both_directions_without_crosstalk() {
        let mut data = [1,2,3,4,5,6,7,8,9,10];
        assert_no_alloc::assert_no_alloc(|| {
            assert_eq!(pack_inputs(&mut data, 5, &(1..4)), &[2,3,4,7,8,9]);
            data = [2,3,4,0,0,7,8,9,0,0];
            map_outputs(&mut data, 5, &(2..5), 0);
            assert_eq!(data, [0,0,2,3,4,0,0,7,8,9]);
            map_outputs(&mut data, 5, &(5..5), 0);
            assert_eq!(data, [0;10]);
        });
    }

    /// Opt in with a driver name. Use the current clock, never open an input,
    /// never fall back to a different device, and only play digital silence.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires DAW_ASIO_DEVICE and an idle ASIO interface"]
    fn asio_silent_edit_stress() {
        let name = std::env::var("DAW_ASIO_DEVICE").unwrap();
        let frames: u32 = std::env::var("DAW_ASIO_FRAMES").unwrap().parse().unwrap();
        let settings = daw_core::AudioSettings {
            host: Some("ASIO".into()),
            device: Some(cpal::DeviceId::new(cpal::HostId::Asio, &name).to_string()),
            buffer: Some(frames), input: Some(String::new()), ..Default::default()
        };
        let ids = imported_devices("ASIO", &name, &name).unwrap();
        assert_eq!(ids.0, ids.1);
        assert_eq!(settings.device.as_deref(), Some(ids.0.as_str()));
        let probe = probe(&settings).unwrap();
        assert_eq!(probe.fallback, None);
        assert_eq!(probe.host, cpal::HostId::Asio);
        let rate = probe.info.sample_rate;
        let mut p = Project { metronome: false, ..Default::default() };
        let samples = vec![0.0; rate as usize * 6];
        let clip = Arc::new(Clip::from_planes("silent.wav", rate, [samples.clone(), samples]));
        for _ in 0..48 {
            let mut t = p.new_track();
            t.items.push(Item::audio("silent.wav", 0.0, 6.0));
            t.fx = ["EQ", "Compressor"].into_iter().filter_map(daw_core::Builtin::new).map(daw_core::FxSlot::builtin).collect();
            daw_core::FxSlot::number(&mut t.fx);
            p.tracks.push(t);
        }
        let crate::Parts { mut engine, processor, .. } = crate::parts(&p, probe.info.clone());
        engine.sync(&p, |_| Some(clip.clone()));
        let slot = processor_slot(processor);
        engine.driver = Some(open(&probe, &slot, engine.shared.clone(), Some(0)).unwrap());
        engine.play();
        std::thread::sleep(Duration::from_millis(400));
        let start = engine.performance();
        for i in 0..200 {
            p.tracks[i % 48].volume_db -= 0.1;
            engine.sync(&p, |_| Some(clip.clone()));
            engine.poll();
            std::thread::sleep(Duration::from_millis(15));
        }
        let perf = engine.performance();
        engine.stop();
        println!("{} requested={frames} actual={:?} rate={rate} worst={} dropouts={}", probe.info.name, perf.buffer, perf.worst, perf.dropouts - start.dropouts);
        assert!(perf.worst > 0.0);
        assert_eq!(perf.buffer, Some(frames), "driver chose another size");
        assert_eq!(perf.dropouts, start.dropouts);
    }

    fn ramp() -> Arc<Clip> {
        let v: Vec<f32> = (0..RATE as usize * 4).map(|i| 0.01 + i as f32 * 1e-6).collect();
        Arc::new(Clip::from_planes("ramp.wav", RATE, [v.clone(), v]))
    }

    fn project() -> Project {
        let mut p = Project { metronome: false, ..Default::default() };
        let mut t = p.new_track();
        t.items.push(Item::audio("ramp.wav", 0.0, 4.0));
        p.tracks.push(t);
        p
    }

    /// Fill a callback's worth once the render-ahead thread has topped up what it keeps ready,
    /// as it has by the time a device calls back, however busy the machine is.
    fn callback(f: &mut Feeder, frames: usize) -> Vec<f32> {
        let until = Instant::now() + Duration::from_secs(2);
        while let Some(r) = f.ahead.as_ref()
            && r.a.on.load(Ordering::Acquire)
            && (r.ring.slots() < frames * 2 || r.ring.slots() / 2 + AHEAD_BLOCK <= r.a.lead)
            && Instant::now() < until
        {
            std::thread::yield_now();
        }
        let mut out = vec![0.0f32; frames * 2];
        assert_no_alloc::assert_no_alloc(|| f.fill(&mut out, 0, 0));
        out
    }

    #[test]
    fn automatic_buffering_leaves_small_projects_on_the_device_thread() {
        let p = project();
        let (engine, processor) = Engine::offline(&p, RATE);
        let slot = processor_slot(processor);
        let (reader, handle) = ahead(&slot, &engine.shared, 2, RATE, 2048, true).unwrap();
        let mut f = Feeder::new(slot, engine.shared.clone(), 2, RATE, Some(reader));
        callback(&mut f, 128);
        assert!(f.direct());
        engine.shared.stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn dry_recording_anchors_to_buffered_samples_not_the_worker_position() {
        let mut p = project();
        let mut bus = p.new_track();
        let mut gate = daw_core::FxSlot::builtin(daw_core::Builtin::new("Gate").unwrap());
        gate.sidechain = Some(p.tracks[0].id);
        bus.fx.push(gate);
        p.tracks[0].sends.push(daw_core::TrackSend::new(bus.id));
        p.tracks.push(bus);
        let mut dry = p.new_track();
        dry.armed = true;
        dry.monitor = false;
        p.tracks.push(dry);
        let clip = ramp();
        let (mut engine, processor) = Engine::offline(&p, RATE);
        engine.sync(&p, |_| Some(clip.clone()));
        let mut capture = engine.capture.take().unwrap();
        assert_eq!(engine.shared.anchor.get(), None);
        let (mut reference, mut direct) = Engine::offline(&p, RATE);
        reference.sync(&p, |_| Some(clip.clone()));
        // Prime the gate with identical stopped blocks in both runs.
        direct.process(&mut [0.; 192], 2);
        for _ in 0..2048 / AHEAD_BLOCK {
            direct.process(&mut [0.; AHEAD_BLOCK * 2], 2);
        }
        reference.shared.recording.store(true, Ordering::Release);
        reference.seek(1.0);
        reference.play();
        let mut expected = vec![0.; 96 * 96 * 2];
        for block in expected.chunks_mut(AHEAD_BLOCK * 2) {
            direct.process(block, 2);
        }
        let slot = processor_slot(processor);
        let (reader, handle) = ahead(&slot, &engine.shared, 2, RATE, 2048, false).unwrap();
        let mut f = Feeder::new(slot, engine.shared.clone(), 2, RATE, Some(reader));
        callback(&mut f, 96);
        assert!(!f.direct());
        // Wait for the initial queue to be full without consuming any audio.
        callback(&mut f, 0);
        assert_eq!(engine.shared.anchor.get(), None);

        let mut first = None;
        engine.shared.recording.store(true, Ordering::Release);
        engine.seek(1.0);
        engine.play();
        for _ in 0..96 {
            let heard = callback(&mut f, 96);
            let anchor = engine.shared.anchor.get();
            assert_no_alloc::assert_no_alloc(|| capture.input(&[0.2; 192], 2, || anchor.map(|a| a.0)));
            if let Some((at, _)) = anchor {
                let next = first.get_or_insert(RATE as i64);
                assert_eq!(at, *next, "96-frame reads split 256-frame worker blocks");
                let start = (at - RATE as i64) as usize * 2;
                assert!(heard == expected[start..start + 192], "send and sidechain timing changed at {at}: {} vs {}", heard[0], expected[start]);
                *next += 96;
            }
            assert!(!f.direct());
        }
        assert!(first.is_some());
        assert_eq!(engine.shared.rec_start.load(Ordering::Acquire), RATE as i64);
        assert_eq!(engine.shared.overruns.load(Ordering::Relaxed), 0);
        assert_eq!(engine.shared.starved.load(Ordering::Relaxed), 0);
        engine.shared.recording.store(false, Ordering::Release);
        engine.shared.stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn monitoring_input_fx_midi_and_loops_keep_armed_tracks_direct() {
        let mut p = project();
        p.tracks[0].armed = true;
        let can_buffer = |p: &Project| {
            let (engine, mut proc) = Engine::offline(p, RATE);
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut [0.; 256], 2));
            let can = proc.can_anticipate();
            drop(engine);
            can
        };
        assert!(can_buffer(&p));
        let (mut engine, processor) = Engine::offline(&p, RATE);
        engine.set_rate(0.5, true);
        assert!(!processor.can_anticipate());
        p.tracks[0].monitor = true;
        assert!(!can_buffer(&p));
        p.tracks[0].monitor = false;
        p.tracks[0].input_fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Utility").unwrap()));
        assert!(!can_buffer(&p));
        p.tracks[0].input_fx.clear();
        p.tracks[0].input = daw_core::Input::Midi { device: None, channel: 0 };
        assert!(!can_buffer(&p));
        p.tracks[0].input = daw_core::Input::default();
        p.looping = true;
        p.loop_range = (1.0, 2.0);
        assert!(!can_buffer(&p));
    }

    #[test]
    fn working_ahead_sounds_the_same_hands_back_for_monitoring_and_drops_audio_from_before_a_seek() {
        let mut p = project();
        let clip = ramp();
        let (mut reference, mut direct) = Engine::offline(&p, RATE);
        reference.sync(&p, |_| Some(clip.clone()));
        reference.play();
        let mut want = Vec::new();
        for _ in 0..200 {
            let mut b = vec![0.0f32; AHEAD_BLOCK * 2];
            direct.process(&mut b, 2);
            want.extend(b);
        }

        let (mut engine, processor) = Engine::offline(&p, RATE);
        engine.sync(&p, |_| Some(clip.clone()));
        let slot = processor_slot(processor);
        let (reader, handle) = ahead(&slot, &engine.shared, 2, RATE, 2048, false).unwrap();
        let mut f = Feeder::new(slot, engine.shared.clone(), 2, RATE, Some(reader));
        callback(&mut f, 128);
        assert!(!f.direct(), "stopped with nothing armed, the render-ahead thread takes over");
        engine.play();
        let mut got = Vec::new();
        while got.len() < 120 * AHEAD_BLOCK * 2 {
            got.extend(callback(&mut f, 128));
        }
        let first = got.iter().position(|&s| s != 0.0).unwrap();
        assert!(first < 2 * 4096 * 2, "play starts without waiting out what was ready: {first}");
        let heard = &got[first..];
        let want = &want[want.iter().position(|&s| s != 0.0).unwrap()..];
        let differ = heard.iter().zip(want).position(|(a, b)| a != b);
        assert_eq!(differ, None, "the same samples as working it out live: {:?} against {:?}", differ.map(|k| &heard[k..k + 4]), differ.map(|k| &want[k..k + 4]));
        assert_eq!(engine.shared.starved.load(Ordering::Relaxed), 0);

        p.tracks[0].armed = true;
        p.tracks[0].monitor = true;
        engine.sync(&p, |_| Some(clip.clone()));
        let mut after = Vec::new();
        for _ in 0..200 {
            after.extend(callback(&mut f, 128));
            if f.direct() && after.len() > 4096 * 2 {
                break;
            }
        }
        assert!(f.direct(), "a monitored track hands the sound back to the callback");
        let joined: Vec<f32> = heard[heard.len() - 1024..].iter().chain(&after).step_by(2).copied().collect();
        let step = joined[1] - joined[0];
        let broken = joined.windows(2).position(|w| (w[1] - w[0] - step).abs() > step * 0.5);
        assert_eq!(broken.map(|k| &joined[k..k + 3]), None, "nothing is skipped or repeated on the way, a step being {step}");

        p.tracks[0].armed = false;
        engine.sync(&p, |_| Some(clip.clone()));
        engine.pause();
        for _ in 0..40 {
            callback(&mut f, 128);
        }
        assert!(!f.direct(), "stopped and unarmed, it works ahead again");
        engine.seek(3.0);
        engine.play();
        let mut sought = Vec::new();
        while sought.len() < 4096 * 2 {
            sought.extend(callback(&mut f, 128));
        }
        let at = sought.iter().position(|&s| s > 0.1).expect("the seek is heard");
        assert!(at < 1024 * 2, "promptly: {at}");
        assert!(sought[at..].iter().step_by(2).all(|&s| s > 0.1), "with nothing from before it after");

        engine.shared.stop.store(true, Ordering::Relaxed);
        handle.thread().unpark();
        handle.join().unwrap();
    }
}
