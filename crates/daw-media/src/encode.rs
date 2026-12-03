//! Writing a render as compressed audio with FFmpeg's own encoders: FLAC and AAC.

use crate::MediaError;
use crate::video::init;
use ffmpeg_next as ff;
use ff::format::{Sample, sample};
use ff::{ChannelLayout, codec, encoder, frame};
use std::path::Path;

/// A compressed audio format a render can be written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Lossless, at 16 or 24 bits.
    Flac { bits: u8 },
    /// AAC in an MP4 audio file, at a bit rate in kbit/s.
    Aac { kbps: u32 },
}

impl Codec {
    pub fn extension(self) -> &'static str {
        match self {
            Codec::Flac { .. } => "flac",
            Codec::Aac { .. } => "m4a",
        }
    }
}

/// Write interleaved stereo at `rate` to `path` as `codec`. `progress` hears 0 to 1.
pub fn write_audio(path: &Path, rate: u32, audio: &[f32], codec: Codec, mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    init();
    fn fail(what: &'static str) -> impl Fn(ff::Error) -> MediaError {
        move |e| MediaError::Decode(format!("{what}: {e}"))
    }
    let (id, format, bits) = match codec {
        Codec::Flac { bits } => (codec::Id::FLAC, Sample::I32(sample::Type::Packed), bits.clamp(16, 24)),
        Codec::Aac { .. } => (codec::Id::AAC, Sample::F32(sample::Type::Planar), 0),
    };
    let mut octx = ff::format::output_as(path, if id == codec::Id::AAC { "ipod" } else { "flac" }).map_err(fail("can't write that kind of file"))?;
    let global = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);
    let found = encoder::find(id).ok_or_else(|| MediaError::Unsupported(format!("no {id:?} encoder")))?;
    let mut ctx = codec::context::Context::new_with_codec(found).encoder().audio().map_err(fail("audio encoder"))?;
    ctx.set_rate(rate as i32);
    ctx.set_channel_layout(ChannelLayout::STEREO);
    ctx.set_format(format);
    ctx.set_time_base(ff::Rational(1, rate as i32));
    if let Codec::Aac { kbps } = codec {
        ctx.set_bit_rate(kbps as usize * 1000);
    }
    if bits > 0 {
        unsafe { (*ctx.as_mut_ptr()).bits_per_raw_sample = bits as i32 };
    }
    if global {
        ctx.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut enc = ctx.open_as(found).map_err(fail("audio encoder"))?;
    let mut st = octx.add_stream(found).map_err(fail("audio stream"))?;
    st.set_parameters(&enc);
    st.set_time_base(ff::Rational(1, rate as i32));
    let index = st.index();
    octx.write_header().map_err(fail("writing"))?;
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
    let total = audio.len() / 2;
    let chunk = match enc.frame_size() {
        0 => 4096,
        n => n as usize,
    };
    let full = ((1i64 << (bits.max(16) - 1)) - 1) as f32;
    let mut sent = 0usize;
    while sent < total {
        let n = chunk.min(total - sent);
        let size = if id == codec::Id::AAC { chunk } else { n };
        let mut f = frame::Audio::new(format, size, ChannelLayout::STEREO);
        f.set_rate(rate);
        let src = &audio[sent * 2..(sent + n) * 2];
        match format {
            Sample::I32(_) => {
                let plane = f.plane_mut::<(i32, i32)>(0);
                for (d, s) in plane.iter_mut().zip(src.as_chunks::<2>().0) {
                    let q = |v: f32| ((v.clamp(-1.0, 1.0) * full).round() as i32) << (32 - bits.max(16) as i32);
                    *d = (q(s[0]), q(s[1]));
                }
            }
            _ => {
                for c in 0..2 {
                    let plane = f.plane_mut::<f32>(c);
                    plane.fill(0.0);
                    for (d, s) in plane.iter_mut().zip(src.as_chunks::<2>().0) {
                        *d = s[c];
                    }
                }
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
        write_audio(&path, 48_000, &audio, Codec::Flac { bits: 24 }, |_| {}).unwrap();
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
        write_audio(&path, 48_000, &audio, Codec::Aac { kbps: 256 }, |_| {}).unwrap();
        let back = crate::decode(&path, 48_000).unwrap();
        assert!((back.secs() - 1.0).abs() < 0.05, "{} s", back.secs());
        let peak = (0..back.frames()).filter_map(|i| back.frame(i)).map(|f| f[0].abs()).fold(0.0, f32::max);
        assert!((peak - 0.5).abs() < 0.05, "peak {peak}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
