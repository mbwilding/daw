//! Writing a render as compressed audio: FLAC, AIFF and AAC with FFmpeg's own encoders, and MP3,
//! Ogg Vorbis and Opus with the encoders compiled in beside it.

use crate::MediaError;
use crate::video::init;
use ffmpeg_next as ff;
use ff::format::{Sample, sample};
use ff::{ChannelLayout, codec, encoder, frame};
use std::path::Path;

/// An audio format a render can be written as through FFmpeg.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Lossless, at 16 or 24 bits.
    Flac { bits: u8 },
    /// Uncompressed AIFF at 16 or 24 bits.
    Aiff { bits: u8 },
    /// AAC in an MP4 audio file, at a bit rate in kbit/s.
    Aac { kbps: u32 },
    Mp3 { kbps: u32 },
    Vorbis { kbps: u32 },
    /// Opus, which is always 48 kHz.
    Opus { kbps: u32 },
}

impl Codec {
    pub fn extension(self) -> &'static str {
        match self {
            Codec::Flac { .. } => "flac",
            Codec::Aiff { .. } => "aiff",
            Codec::Aac { .. } => "m4a",
            Codec::Mp3 { .. } => "mp3",
            Codec::Vorbis { .. } => "ogg",
            Codec::Opus { .. } => "opus",
        }
    }

    fn muxer(self) -> &'static str {
        match self {
            Codec::Flac { .. } => "flac",
            Codec::Aiff { .. } => "aiff",
            Codec::Aac { .. } => "ipod",
            _ => "",
        }
    }

    /// FFmpeg's encoder for it, for the formats FFmpeg writes.
    fn encoder(self) -> Option<ff::Codec> {
        match self {
            Codec::Flac { .. } => encoder::find(codec::Id::FLAC),
            Codec::Aiff { bits } => encoder::find(if bits > 16 { codec::Id::PCM_S24BE } else { codec::Id::PCM_S16BE }),
            Codec::Aac { .. } => encoder::find(codec::Id::AAC),
            Codec::Mp3 { .. } | Codec::Vorbis { .. } | Codec::Opus { .. } => None,
        }
    }

    fn kbps(self) -> Option<u32> {
        match self {
            Codec::Aac { kbps } | Codec::Mp3 { kbps } | Codec::Vorbis { kbps } | Codec::Opus { kbps } => Some(kbps),
            _ => None,
        }
    }

    fn bits(self) -> u8 {
        match self {
            Codec::Flac { bits } | Codec::Aiff { bits } => bits.clamp(16, 24),
            _ => 0,
        }
    }

    /// Whether this build can write it.
    pub fn available(self) -> bool {
        init();
        matches!(self, Codec::Mp3 { .. } | Codec::Vorbis { .. } | Codec::Opus { .. }) || self.encoder().is_some()
    }
}

/// The sample format to hand `found`: the first it takes that holds `bits`, else float.
fn sample_format(found: &ff::Codec, bits: u8) -> Sample {
    let takes: Vec<Sample> = found.audio().ok().and_then(|a| a.formats()).map(|f| f.collect()).unwrap_or_default();
    let fits = |s: &Sample| match s {
        Sample::I16(_) => bits <= 16,
        Sample::I32(_) | Sample::F32(_) | Sample::F64(_) => true,
        _ => false,
    };
    let prefer = [Sample::F32(sample::Type::Planar), Sample::F32(sample::Type::Packed), Sample::I32(sample::Type::Packed), Sample::I32(sample::Type::Planar), Sample::I16(sample::Type::Packed), Sample::I16(sample::Type::Planar)];
    if bits > 0
        && let Some(s) = takes.iter().find(|s| matches!(s, Sample::I32(_)) || (bits <= 16 && matches!(s, Sample::I16(_))))
    {
        return *s;
    }
    prefer.into_iter().find(|p| takes.contains(p) && fits(p)).or_else(|| takes.first().copied()).unwrap_or(Sample::F32(sample::Type::Planar))
}

/// Write `audio`, interleaved with `channels` channels (1 or 2 for the lossy codecs, up to 8
/// for FLAC), at `rate` to `path` as
/// `codec`, tagged with `tags` by their common names (title, artist, album, genre, date,
/// comment). `progress` hears 0 to 1.
pub fn write_audio(path: &Path, rate: u32, audio: &[f32], channels: u16, codec: Codec, tags: &[(&str, String)], mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    let channels = channels.max(1) as usize;
    if matches!(codec, Codec::Flac { .. }) && channels > 8 {
        return Err(MediaError::Unsupported(format!("FLAC holds at most 8 channels, not {channels}")));
    }
    let lossy = channels.min(2);
    match codec {
        Codec::Mp3 { kbps } => return crate::lossy::write_mp3(path, rate, audio, lossy, kbps, tags, progress),
        Codec::Vorbis { kbps } => return crate::lossy::write_vorbis(path, rate, audio, lossy, kbps, tags, progress),
        Codec::Opus { kbps } => return crate::lossy::write_opus(path, rate, audio, lossy, kbps, tags, progress),
        _ => {}
    }
    init();
    fn fail(what: &'static str) -> impl Fn(ff::Error) -> MediaError {
        move |e| MediaError::Decode(format!("{what}: {e}"))
    }
    let found = codec.encoder().ok_or_else(|| MediaError::Unsupported(format!("this build has no {} encoder", codec.extension())))?;
    let layout = match channels {
        1 => ChannelLayout::MONO,
        2 => ChannelLayout::STEREO,
        n => ChannelLayout::default(n as i32),
    };
    if let Some(rates) = found.audio().ok().and_then(|a| a.rates()) {
        let rates: Vec<i32> = rates.collect();
        if !rates.is_empty() && !rates.contains(&(rate as i32)) {
            return Err(MediaError::Unsupported(format!("{} can't be written at {rate} Hz", codec.extension())));
        }
    }
    let bits = codec.bits();
    let format = sample_format(&found, bits);
    let mut octx = ff::format::output_as(path, codec.muxer()).map_err(fail("can't write that kind of file"))?;
    let global = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);
    let mut ctx = codec::context::Context::new_with_codec(found).encoder().audio().map_err(fail("audio encoder"))?;
    ctx.set_rate(rate as i32);
    ctx.set_channel_layout(layout);
    ctx.set_format(format);
    ctx.set_time_base(ff::Rational(1, rate as i32));
    if let Some(kbps) = codec.kbps() {
        ctx.set_bit_rate(kbps as usize * 1000);
    }
    unsafe {
        let c = ctx.as_mut_ptr();
        if bits > 0 {
            (*c).bits_per_raw_sample = bits as i32;
        }
        (*c).strict_std_compliance = -2;
    }
    if global {
        ctx.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut enc = ctx.open_as(found).map_err(fail("audio encoder"))?;
    let mut st = octx.add_stream(found).map_err(fail("audio stream"))?;
    st.set_parameters(&enc);
    st.set_time_base(ff::Rational(1, rate as i32));
    let index = st.index();
    let mut meta = ff::Dictionary::new();
    for (k, v) in tags {
        meta.set(k, v);
    }
    octx.set_metadata(meta);
    let mut options = ff::Dictionary::new();
    if matches!(codec, Codec::Aiff { .. }) {
        options.set("write_id3v2", "1");
    }
    octx.write_header_with(options).map_err(fail("writing"))?;
    let tb = octx.stream(index).map(|s| s.time_base()).unwrap_or(ff::Rational(1, rate as i32));
    let drain = |enc: &mut encoder::Audio, octx: &mut ff::format::context::Output| -> Result<(), MediaError> {
        let mut p = ff::Packet::empty();
        while enc.receive_packet(&mut p).is_ok() {
            p.set_stream(index);
            p.rescale_ts(ff::Rational(1, rate as i32), tb);
            p.write_interleaved(octx).map_err(fail("writing audio"))?;
        }
        Ok(())
    };
    let total = audio.len() / channels;
    let caps = found.capabilities();
    let fixed = !caps.contains(codec::capabilities::Capabilities::VARIABLE_FRAME_SIZE) && enc.frame_size() > 0;
    let chunk = if fixed { enc.frame_size() as usize } else { 4096 };
    let pad = fixed && !caps.contains(codec::capabilities::Capabilities::SMALL_LAST_FRAME);
    let shift = if bits > 0 { 32 - bits as i32 } else { 0 };
    let full = if bits > 0 { (1i64 << (bits - 1)) as f32 } else { 2_147_483_648.0 };
    let i32_of = |v: f32| -> i32 {
        let q = (v * full).round().clamp(-full, full - 1.0) as i64;
        if bits > 0 { (q << shift) as i32 } else { q as i32 }
    };
    let i16_of = |v: f32| (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
    let mut sent = 0usize;
    while sent < total {
        let n = chunk.min(total - sent);
        let size = if pad { chunk } else { n };
        let mut f = frame::Audio::new(format, size, layout);
        f.set_rate(rate);
        let src = &audio[sent * channels..(sent + n) * channels];
        let at = |i: usize, c: usize| src.get(i * channels + c).copied().unwrap_or(0.0);
        let planar = format.is_planar();
        for c in 0..if planar { channels } else { 1 } {
            let per = if planar { 1 } else { channels };
            let ch = |k: usize| if planar { (k, c) } else { (k / channels, k % channels) };
            let len = size * per;
            match format {
                Sample::F32(_) => f.plane_mut::<f32>(c)[..len].iter_mut().enumerate().for_each(|(k, d)| *d = at(ch(k).0, ch(k).1)),
                Sample::F64(_) => f.plane_mut::<f64>(c)[..len].iter_mut().enumerate().for_each(|(k, d)| *d = at(ch(k).0, ch(k).1) as f64),
                Sample::I32(_) => f.plane_mut::<i32>(c)[..len].iter_mut().enumerate().for_each(|(k, d)| *d = i32_of(at(ch(k).0, ch(k).1))),
                Sample::I16(_) => f.plane_mut::<i16>(c)[..len].iter_mut().enumerate().for_each(|(k, d)| *d = i16_of(at(ch(k).0, ch(k).1))),
                _ => return Err(MediaError::Unsupported(format!("{format:?} samples"))),
            }
        }
        f.set_pts(Some(sent as i64));
        enc.send_frame(&f).map_err(fail("encoding audio"))?;
        drain(&mut enc, &mut octx)?;
        sent += n;
        progress(sent as f32 / total.max(1) as f32);
    }
    enc.send_eof().map_err(fail("encoding audio"))?;
    drain(&mut enc, &mut octx)?;
    octx.write_trailer().map_err(fail("writing"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, secs: f64) -> Vec<f32> {
        (0..(rate as f64 * secs) as usize).flat_map(|i| {
            let v = (i as f64 * std::f64::consts::TAU * 440.0 / rate as f64).sin() as f32 * 0.5;
            [v, -v]
        }).collect()
    }

    #[test]
    fn flac_comes_back_sample_for_sample() {
        let dir = std::env::temp_dir().join(format!("daw-encode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.flac");
        let audio = tone(48_000, 0.5);
        write_audio(&path, 48_000, &audio, 2, Codec::Flac { bits: 24 }, &[], |_| {}).unwrap();
        let back = crate::decode(&path, 48_000).unwrap();
        assert_eq!(back.frames(), audio.len() / 2);
        for i in (0..back.frames()).step_by(997) {
            let [l, r] = back.frame(i).unwrap();
            assert!((l - audio[i * 2]).abs() < 1e-5 && (r - audio[i * 2 + 1]).abs() < 1e-5, "frame {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aac_keeps_the_length_and_the_level() {
        let dir = std::env::temp_dir().join(format!("daw-encode-aac-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.m4a");
        let audio = tone(48_000, 1.0);
        write_audio(&path, 48_000, &audio, 2, Codec::Aac { kbps: 256 }, &[], |_| {}).unwrap();
        let back = crate::decode(&path, 48_000).unwrap();
        assert!((back.secs() - 1.0).abs() < 0.05, "{} s", back.secs());
        let peak = (0..back.frames()).filter_map(|i| back.frame(i)).map(|f| f[0].abs()).fold(0.0, f32::max);
        assert!((peak - 0.5).abs() < 0.05, "peak {peak}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multichannel_files_write_and_each_channel_reads_back_alone() {
        let dir = std::env::temp_dir().join(format!("daw-multi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frames = 4_800;
        let audio: Vec<f32> = (0..frames).flat_map(|_| (0..6).map(|c| 0.1 * (c + 1) as f32)).collect();
        let wav = dir.join("six.wav");
        crate::write_wav_with(&wav, 48_000, &audio, 6, crate::WavFormat::Float32, &[], &[]).unwrap();
        let mut files = vec![wav];
        for (name, codec) in [("six.flac", Codec::Flac { bits: 24 }), ("six.aiff", Codec::Aiff { bits: 24 })] {
            let path = dir.join(name);
            write_audio(&path, 48_000, &audio, 6, codec, &[], |_| {}).unwrap_or_else(|e| panic!("{name}: {e}"));
            files.push(path);
        }
        for path in &files {
            let whole = crate::decode(path, 48_000).unwrap();
            assert_eq!(whole.source_channels, 6, "{}", path.display());
            for (picks, want) in [([0, 1], [0.1, 0.2]), ([3, 3], [0.4, 0.4]), ([4, 5], [0.5, 0.6])] {
                let clip = crate::decode(&daw_core::project::channel_key(path, picks), 48_000).unwrap();
                let got = clip.frame(2_000).unwrap();
                assert!((got[0] - want[0]).abs() < 1e-4 && (got[1] - want[1]).abs() < 1e-4, "{}: {picks:?} gave {got:?}", path.display());
            }
        }
        assert!(write_audio(&dir.join("nine.flac"), 48_000, &vec![0.0; 900], 9, Codec::Flac { bits: 16 }, &[], |_| {}).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_format_writes_and_reads_back_with_its_tags() {
        let dir = std::env::temp_dir().join(format!("daw-encode-all-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let audio: Vec<f32> = tone(48_000, 1.0).chunks(2).flat_map(|f| [f[0], f[0] * 0.8]).collect();
        let mono: Vec<f32> = audio.chunks(2).map(|f| f[0]).collect();
        let tags = [("title", "Tone".to_string()), ("artist", "Someone".to_string())];
        for codec in [Codec::Flac { bits: 16 }, Codec::Aiff { bits: 24 }, Codec::Aiff { bits: 16 }, Codec::Mp3 { kbps: 192 }, Codec::Vorbis { kbps: 192 }, Codec::Opus { kbps: 128 }] {
            assert!(codec.available(), "{codec:?}");
            for (k, (data, channels)) in [(&audio, 2), (&mono, 1)].into_iter().enumerate() {
                let path = dir.join(format!("tone{k}.{}", codec.extension()));
                write_audio(&path, 48_000, data, channels, codec, &tags, |_| {}).unwrap_or_else(|e| panic!("{codec:?}: {e}"));
                let back = crate::decode(&path, 48_000).unwrap_or_else(|e| panic!("{codec:?}: {e}"));
                assert!((back.secs() - 1.0).abs() < 0.1, "{codec:?} {} s", back.secs());
                let peak = (0..back.frames()).filter_map(|i| back.frame(i)).map(|f| f[0].abs()).fold(0.0, f32::max);
                assert!((peak - 0.5).abs() < 0.08, "{codec:?} peak {peak}");
                let ictx = ff::format::input(&path).unwrap();
                let found = ictx.metadata().get("title").map(str::to_string).or_else(|| ictx.streams().next().and_then(|s| s.metadata().get("title").map(str::to_string)));
                assert_eq!(found.as_deref(), Some("Tone"), "{codec:?} keeps its title");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
