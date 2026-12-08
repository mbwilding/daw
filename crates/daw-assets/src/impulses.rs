//! Impulse responses built into the app, played from memory under paths of their own.

use crate::builtin::Builtins;
use std::path::{Path, PathBuf};

/// "Zilla Djent", then cabs voiced to speakers' published curves (`daw_dsp::speakers` makes
/// them), named for the speaker and cabinet.
static IMPULSES: Builtins = Builtins::new(
    daw_core::builtin::IMPULSE,
    "wav",
    &[
        ("Zilla Djent", include_bytes!("impulses/ZillaCabDjent.wav")),
        ("V30 4x12", include_bytes!("impulses/V30-4x12.wav")),
        ("V30 2x12 Open", include_bytes!("impulses/V30-2x12-Open.wav")),
        ("V30 1x12 Open", include_bytes!("impulses/V30-1x12-Open.wav")),
        ("T75 4x12", include_bytes!("impulses/T75-4x12.wav")),
        ("T75 2x12 Open", include_bytes!("impulses/T75-2x12-Open.wav")),
        ("T75 1x12 Open", include_bytes!("impulses/T75-1x12-Open.wav")),
        ("Greenback 4x12", include_bytes!("impulses/Greenback-4x12.wav")),
        ("Greenback 2x12 Open", include_bytes!("impulses/Greenback-2x12-Open.wav")),
        ("Greenback 1x12 Open", include_bytes!("impulses/Greenback-1x12-Open.wav")),
        ("G12H 4x12", include_bytes!("impulses/G12H-4x12.wav")),
        ("G12H 2x12 Open", include_bytes!("impulses/G12H-2x12-Open.wav")),
        ("G12H 1x12 Open", include_bytes!("impulses/G12H-1x12-Open.wav")),
        ("C12N 4x12", include_bytes!("impulses/C12N-4x12.wav")),
        ("C12N 2x12 Open", include_bytes!("impulses/C12N-2x12-Open.wav")),
        ("C12N 1x12 Open", include_bytes!("impulses/C12N-1x12-Open.wav")),
        ("V128 4x12", include_bytes!("impulses/V128-4x12.wav")),
        ("V128 2x12 Open", include_bytes!("impulses/V128-2x12-Open.wav")),
        ("V128 1x12 Open", include_bytes!("impulses/V128-1x12-Open.wav")),
    ],
);

/// The names of the built-in impulses, in order.
pub fn names() -> impl Iterator<Item = &'static str> {
    IMPULSES.names()
}

/// The path a project keeps for the built-in impulse called `name`.
pub fn key(name: &str) -> PathBuf {
    IMPULSES.key(name)
}

/// The name of the built-in impulse at `path`.
pub fn name(path: &Path) -> Option<&'static str> {
    IMPULSES.name(path)
}

/// The WAV file of the built-in impulse at `path`.
pub fn bytes(path: &Path) -> Option<&'static [u8]> {
    IMPULSES.bytes(path)
}

/// The built-in impulse at `path` at `rate` Hz, each channel up to `longest` seconds.
pub fn audio(path: &Path, rate: u32, longest: f32) -> Option<[Vec<f32>; 2]> {
    let mut wav = hound::WavReader::new(std::io::Cursor::new(bytes(path)?)).ok()?;
    let spec = wav.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().filter_map(Result::ok).map(|s| s as f32 * scale).collect()
        }
    };
    let ch = spec.channels.max(1) as usize;
    let frames = (samples.len() / ch).min((longest * spec.sample_rate as f32) as usize);
    let planes = [0, 1].map(|c| (0..frames).map(|f| samples[f * ch + c.min(ch - 1)]).collect::<Vec<f32>>());
    if spec.sample_rate == rate { Some(planes) } else { crate::resample(&planes, spec.sample_rate, rate).ok() }
}
