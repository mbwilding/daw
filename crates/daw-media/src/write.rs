use crate::MediaError;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WavFormat {
    Float32,
    Int24,
    Int16,
}

/// Write interleaved stereo to a WAV file. Integer formats are clipped to full scale.
pub fn write_wav(path: &Path, rate: u32, interleaved: &[f32], format: WavFormat) -> Result<(), MediaError> {
    let (bits, sample_format) = match format {
        WavFormat::Float32 => (32, hound::SampleFormat::Float),
        WavFormat::Int24 => (24, hound::SampleFormat::Int),
        WavFormat::Int16 => (16, hound::SampleFormat::Int),
    };
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: bits, sample_format };
    let err = |e: hound::Error| match e {
        hound::Error::IoError(e) => MediaError::Io(e),
        e => MediaError::Decode(e.to_string()),
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(err)?;
    let full = ((1i64 << (bits - 1)) - 1) as f32;
    for &s in interleaved {
        match format {
            WavFormat::Float32 => w.write_sample(s).map_err(err)?,
            _ => w.write_sample((s.clamp(-1.0, 1.0) * full).round() as i32).map_err(err)?,
        }
    }
    w.finalize().map_err(err)
}
