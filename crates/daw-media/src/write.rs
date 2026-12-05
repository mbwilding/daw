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
    write_wav_with(path, rate, interleaved, 2, format, &[], &[])
}

/// A cue point a WAV file carries: a marker, or a region when it has a length.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub frame: u32,
    pub frames: Option<u32>,
    pub name: String,
}

/// The speakers a file of `channels` channels feeds, as WAVEFORMATEXTENSIBLE's channel mask
/// gives them: the layouts FLAC and Windows assume for 1 to 8 channels (quad, 5.0, 5.1, 6.1
/// and 7.1 among them), and none for other counts, whose channels are played as they come.
pub fn speaker_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x33,
        5 => 0x37,
        6 => 0x3F,
        7 => 0x70F,
        8 => 0x63F,
        _ => 0,
    }
}

/// Write `interleaved` with `channels` channels to a WAV file, with `tags` by their common
/// names as an INFO list and `cues` as cue points with labels. Integer formats are clipped
/// to full scale. A file of more than two channels is WAVEFORMATEXTENSIBLE with the speakers
/// [`speaker_mask`] gives.
pub fn write_wav_with(path: &Path, rate: u32, interleaved: &[f32], channels: u16, format: WavFormat, tags: &[(&str, String)], cues: &[Cue]) -> Result<(), MediaError> {
    let (bits, sample_format) = match format {
        WavFormat::Float32 => (32, hound::SampleFormat::Float),
        WavFormat::Int24 => (24, hound::SampleFormat::Int),
        WavFormat::Int16 => (16, hound::SampleFormat::Int),
    };
    let spec = hound::WavSpec { channels: channels.max(1), sample_rate: rate, bits_per_sample: bits, sample_format };
    let err = |e: hound::Error| match e {
        hound::Error::IoError(e) => MediaError::Io(e),
        e => MediaError::Decode(e.to_string()),
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(err)?;
    let full = (1i64 << (bits - 1)) as f32;
    for &s in interleaved {
        match format {
            WavFormat::Float32 => w.write_sample(s).map_err(err)?,
            _ => w.write_sample((s * full).round().clamp(-full, full - 1.0) as i32).map_err(err)?,
        }
    }
    w.finalize().map_err(err)?;
    set_mask(path, speaker_mask(channels.max(1)))?;
    let extra = chunks(tags, cues);
    if extra.is_empty() {
        return Ok(());
    }
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let end = f.seek(SeekFrom::End(0))?;
    f.write_all(&extra)?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&((end + extra.len() as u64 - 8) as u32).to_le_bytes())?;
    Ok(())
}

/// Put `mask` in a WAVEFORMATEXTENSIBLE file's format chunk, which hound fills with the first
/// speakers in order whatever the layout. Other files are left alone.
fn set_mask(path: &Path, mask: u32) -> Result<(), MediaError> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let mut head = [0u8; 44];
    if f.read_exact(&mut head).is_err() || &head[12..16] != b"fmt " || head[20..22] != [0xFE, 0xFF] {
        return Ok(());
    }
    f.seek(SeekFrom::Start(40))?;
    f.write_all(&mask.to_le_bytes())?;
    Ok(())
}

/// The INFO list, cue chunk and label list for `tags` and `cues`.
fn chunks(tags: &[(&str, String)], cues: &[Cue]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    fn text(s: &str) -> Vec<u8> {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        b
    }
    let mut out = Vec::new();
    let mut info = crate::known_tags(tags).peekable();
    if info.peek().is_some() {
        let mut body = b"INFO".to_vec();
        for (tag, v) in info {
            chunk(&mut body, tag.riff, &text(v));
        }
        chunk(&mut out, b"LIST", &body);
    }
    if !cues.is_empty() {
        let mut body = (cues.len() as u32).to_le_bytes().to_vec();
        for (k, c) in cues.iter().enumerate() {
            for v in [k as u32 + 1, c.frame] {
                body.extend_from_slice(&v.to_le_bytes());
            }
            body.extend_from_slice(b"data");
            for v in [0, 0, c.frame] {
                body.extend_from_slice(&v.to_le_bytes());
            }
        }
        chunk(&mut out, b"cue ", &body);
        let mut adtl = b"adtl".to_vec();
        for (k, c) in cues.iter().enumerate() {
            let id = (k as u32 + 1).to_le_bytes();
            if !c.name.is_empty() {
                let mut l = id.to_vec();
                l.extend(text(&c.name));
                chunk(&mut adtl, b"labl", &l);
            }
            if let Some(len) = c.frames {
                let mut l = id.to_vec();
                l.extend_from_slice(&len.to_le_bytes());
                l.extend_from_slice(b"rgn ");
                l.extend_from_slice(&[0; 8]);
                chunk(&mut adtl, b"ltxt", &l);
            }
        }
        chunk(&mut out, b"LIST", &adtl);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_cues_follow_the_samples_and_the_file_still_reads() {
        let path = std::env::temp_dir().join(format!("daw-wav-cues-{}.wav", std::process::id()));
        let data: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let cues = [Cue { frame: 100, frames: None, name: "Drop".into() }, Cue { frame: 1000, frames: Some(2000), name: "Verse".into() }];
        write_wav_with(&path, 48_000, &data, 1, WavFormat::Int16, &[("title", "Song".into()), ("artist", "Band".into())], &cues).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8);
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(has(b"INAM") && has(b"IART"));
        assert!(has(b"Song\0") && has(b"cue ") && has(b"Verse\0") && has(b"rgn "));
        let r = hound::WavReader::open(&path).unwrap();
        assert_eq!((r.spec().channels, r.len()), (1, 4800));
        let back = crate::decode(&path, 48_000).unwrap();
        assert_eq!(back.frames(), 4800);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_wide_file_names_its_speakers() {
        for (channels, format, mask) in [(6, WavFormat::Int24, 0x3F), (4, WavFormat::Float32, 0x33), (8, WavFormat::Int16, 0x63F), (10, WavFormat::Int24, 0)] {
            let path = std::env::temp_dir().join(format!("daw-wav-mask-{channels}-{}.wav", std::process::id()));
            let data: Vec<f32> = (0..480 * channels).map(|i| ((i % channels) as f32 + 1.0) * 0.05).collect();
            write_wav_with(&path, 48_000, &data, channels as u16, format, &[("title", "Wide".into())], &[]).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(bytes[20..22], [0xFE, 0xFF], "{channels} channels are WAVEFORMATEXTENSIBLE");
            assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]) as usize, channels);
            assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), mask, "{channels} channels");
            let mut r = hound::WavReader::open(&path).unwrap();
            assert_eq!(r.spec().channels as usize, channels);
            let full = (1i64 << (r.spec().bits_per_sample - 1)) as f32;
            let firsts: Vec<f32> = match format {
                WavFormat::Float32 => r.samples::<f32>().take(channels).map(Result::unwrap).collect(),
                _ => r.samples::<i32>().take(channels).map(|s| s.unwrap() as f32 / full).collect(),
            };
            assert!(firsts.iter().enumerate().all(|(c, v)| (v - (c as f32 + 1.0) * 0.05).abs() < 1e-3), "{channels} channels keep their order: {firsts:?}");
            let _ = std::fs::remove_file(&path);
        }
    }
}
