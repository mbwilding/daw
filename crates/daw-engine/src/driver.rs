use crate::processor::{Processor, Shared};
use crate::record::Capture;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PREFERRED_FRAMES: u32 = 256;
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

pub(crate) enum Driver {
    Device(#[allow(dead_code)] cpal::Stream),
    Null(Option<std::thread::JoinHandle<()>>),
}

pub(crate) struct Probe {
    host: cpal::HostId,
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    buffer: u32,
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
    Ok(Probe { host: host.id(), device, config, buffer: want.buffer.unwrap_or(PREFERRED_FRAMES), info, fallback })
}

pub(crate) type Slot = Arc<Mutex<Option<Processor>>>;

/// Open the probed device. The processor waits in `slot` until the first callback takes it, so
/// on failure it is still there for the null driver.
pub(crate) fn open(probe: &Probe, slot: &Slot, shared: Arc<Shared>) -> Result<Driver, String> {
    let mut config: cpal::StreamConfig = probe.config.config();
    if let cpal::SupportedBufferSize::Range { min, max } = probe.config.buffer_size() {
        config.buffer_size = cpal::BufferSize::Fixed(probe.buffer.clamp(*min, *max));
    }
    let stream = match build_any(probe, config, slot, shared.clone()) {
        Ok(s) => s,
        Err(_) if config.buffer_size != cpal::BufferSize::Default => {
            config.buffer_size = cpal::BufferSize::Default;
            build_any(probe, config, slot, shared)?
        }
        Err(e) => return Err(e),
    };
    stream.play().map_err(|e| e.to_string())?;
    Ok(Driver::Device(stream))
}

fn build_any(probe: &Probe, config: cpal::StreamConfig, slot: &Slot, shared: Arc<Shared>) -> Result<cpal::Stream, String> {
    let channels = probe.config.channels() as usize;
    match probe.config.sample_format() {
        SampleFormat::F32 => build::<f32>(&probe.device, config, channels, slot.clone(), shared),
        SampleFormat::I16 => build::<i16>(&probe.device, config, channels, slot.clone(), shared),
        SampleFormat::U16 => build::<u16>(&probe.device, config, channels, slot.clone(), shared),
        SampleFormat::I32 => build::<i32>(&probe.device, config, channels, slot.clone(), shared),
        f => Err(format!("unsupported sample format {f}")),
    }
}

/// Open the input device the settings name, at the output's rate, on the same audio system.
pub(crate) fn open_input(probe: &Probe, want: &daw_core::AudioSettings, capture: Capture, shared: Arc<Shared>) -> Result<(cpal::Stream, InputInfo), String> {
    if want.input.as_deref() == Some("") {
        return Err("input is off".into());
    }
    let host = cpal::host_from_id(probe.host).map_err(|e| e.to_string())?;
    let mut note = None;
    let chosen = want.input.as_deref().and_then(|id| id.parse::<cpal::DeviceId>().ok()).and_then(|id| host.device_by_id(&id));
    if want.input.is_some() && chosen.is_none() {
        note = Some("the chosen input isn't connected, using the default".to_string());
    }
    let device = chosen.or_else(|| host.default_input_device()).ok_or("no audio input device")?;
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
    if let cpal::SupportedBufferSize::Range { min, max } = config.buffer_size() {
        stream_config.buffer_size = cpal::BufferSize::Fixed(probe.buffer.clamp(*min, *max));
    }
    let channels = config.channels() as usize;
    let stream = match config.sample_format() {
        SampleFormat::F32 => build_input::<f32>(&device, stream_config, channels, capture, shared, rate),
        SampleFormat::I16 => build_input::<i16>(&device, stream_config, channels, capture, shared, rate),
        SampleFormat::U16 => build_input::<u16>(&device, stream_config, channels, capture, shared, rate),
        SampleFormat::I32 => build_input::<i32>(&device, stream_config, channels, capture, shared, rate),
        f => Err(format!("unsupported input sample format {f}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Default input".into());
    Ok((stream, InputInfo { name, channels: config.channels(), note }))
}

fn build_input<T>(device: &cpal::Device, config: cpal::StreamConfig, channels: usize, mut capture: Capture, shared: Arc<Shared>, rate: u32) -> Result<cpal::Stream, String>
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
                        for (d, s) in buf.iter_mut().zip(chunk) {
                            *d = f32::from_sample_(*s);
                        }
                        let at = captured + (done as f64 * 1e9 / rate as f64) as i64;
                        capture.input(buf, channels, || shared.anchor.get().map(|(pos, played)| pos + ((at - played as i64) as f64 * 1e-9 * rate as f64).round() as i64));
                        done += chunk.len() / channels;
                    }
                });
            },
            move |err: cpal::Error| {
                if err.kind() != cpal::ErrorKind::Xrun {
                    log::warn!("audio input error: {err}");
                } else if watch.recording.load(Ordering::Relaxed) {
                    watch.dropouts.fetch_add(1, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, channels: usize, slot: Slot, shared: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut held: Option<Processor> = None;
    let mut scratch = vec![0.0f32; 8192 * channels];
    device
        .build_output_stream(
            config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                if held.is_none() {
                    held = slot.try_lock().ok().and_then(|mut s| s.take());
                }
                let Some(p) = held.as_mut() else {
                    out.iter_mut().for_each(|s| *s = T::EQUILIBRIUM);
                    return;
                };
                let ts = info.timestamp();
                p.set_output_delay(ts.playback.duration_since(ts.callback).as_nanos() as u64);
                assert_no_alloc::assert_no_alloc(|| {
                    let mut from = None;
                    for chunk in out.chunks_mut(scratch.len()) {
                        let buf = &mut scratch[..chunk.len()];
                        p.process(buf, channels);
                        from.get_or_insert(p.transport().1);
                        for (d, s) in chunk.iter_mut().zip(buf.iter()) {
                            *d = T::from_sample(*s);
                        }
                    }
                    if let (true, Some(from)) = (p.transport().0, from) {
                        shared.anchor.set(from, info.timestamp().playback.as_nanos() as u64);
                    } else {
                        shared.anchor.clear();
                    }
                });
            },
            |err| log::error!("audio stream error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Drives the processor from a timer when no audio device is available, so transport and
/// meters still work.
pub(crate) fn null(mut processor: Processor, sample_rate: u32, shared: Arc<Shared>) -> Driver {
    let handle = std::thread::Builder::new()
        .name("audio-null".into())
        .spawn(move || {
            let mut buf = vec![0.0f32; NULL_FRAMES * 2];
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
