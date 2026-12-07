//! MP3 (LAME), Ogg Vorbis (aoTuV) and Opus (libopus) encoders compiled into the program, so
//! every platform writes them the same way.

use crate::MediaError;
use crate::decode::deinterleave;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

fn io(e: std::io::Error) -> MediaError {
    MediaError::Io(e)
}

fn fail(what: &str) -> MediaError {
    MediaError::Decode(what.to_string())
}

/// An ID3v2.4 tag holding `tags` in UTF-8.
fn id3(tags: &[(&str, String)]) -> Vec<u8> {
    let syncsafe = |n: usize| [(n >> 21) as u8 & 0x7F, (n >> 14) as u8 & 0x7F, (n >> 7) as u8 & 0x7F, n as u8 & 0x7F];
    let mut frames = Vec::new();
    for (tag, v) in crate::known_tags(tags) {
        let lang: &[u8] = if tag.id3 == b"COMM" { b"eng\0" } else { b"" };
        frames.extend_from_slice(tag.id3);
        frames.extend_from_slice(&syncsafe(lang.len() + v.len() + 1));
        frames.extend_from_slice(&[0, 0, 3]);
        frames.extend_from_slice(lang);
        frames.extend_from_slice(v.as_bytes());
    }
    if frames.is_empty() {
        return frames;
    }
    let mut out = b"ID3\x04\x00\x00".to_vec();
    out.extend_from_slice(&syncsafe(frames.len()));
    out.extend(frames);
    out
}

struct Lame(*mut mp3lame_sys::lame_global_flags);

impl Drop for Lame {
    fn drop(&mut self) {
        unsafe { mp3lame_sys::lame_close(self.0) };
    }
}

/// Encode `audio` (interleaved, `channels` of them) as constant bit rate MP3 with LAME, handing
/// `sink` the stream as it comes, leaving room for LAME's info frame when `tag`.
fn lame_encode(rate: u32, audio: &[f32], channels: usize, kbps: u32, tag: bool, mut sink: impl FnMut(&[u8]) -> Result<(), MediaError>, mut progress: impl FnMut(f32)) -> Result<Lame, MediaError> {
    use mp3lame_sys as lame;
    let l = Lame(unsafe { lame::lame_init() });
    if l.0.is_null() {
        return Err(fail("LAME could not start"));
    }
    unsafe {
        lame::lame_set_in_samplerate(l.0, rate as i32);
        lame::lame_set_out_samplerate(l.0, rate as i32);
        lame::lame_set_num_channels(l.0, channels as i32);
        lame::lame_set_mode(l.0, if channels == 1 { lame::MPEG_mode::MONO } else { lame::MPEG_mode::JOINT_STEREO });
        lame::lame_set_VBR(l.0, lame::vbr_mode::vbr_off);
        lame::lame_set_brate(l.0, kbps as i32);
        lame::lame_set_quality(l.0, 2);
        lame::lame_set_bWriteVbrTag(l.0, tag as i32);
        if lame::lame_init_params(l.0) < 0 {
            return Err(MediaError::Unsupported(format!("MP3 can't be written at {rate} Hz and {kbps} kbps")));
        }
    }
    let frames = audio.len() / channels;
    const CHUNK: usize = 8192;
    let mut buf = vec![0u8; CHUNK * 5 / 4 + 7200];
    let mut at = 0;
    while at < frames {
        let n = CHUNK.min(frames - at);
        let block = audio[at * channels..(at + n) * channels].as_ptr();
        let wrote = unsafe {
            if channels == 1 {
                lame::lame_encode_buffer_ieee_float(l.0, block, block, n as i32, buf.as_mut_ptr(), buf.len() as i32)
            } else {
                lame::lame_encode_buffer_interleaved_ieee_float(l.0, block, n as i32, buf.as_mut_ptr(), buf.len() as i32)
            }
        };
        if wrote < 0 {
            return Err(fail("LAME could not encode"));
        }
        sink(&buf[..wrote as usize])?;
        at += n;
        progress(at as f32 / frames.max(1) as f32);
    }
    let wrote = unsafe { lame::lame_encode_flush(l.0, buf.as_mut_ptr(), buf.len() as i32) };
    if wrote > 0 {
        sink(&buf[..wrote as usize])?;
    }
    Ok(l)
}

/// Write `audio` (interleaved, `channels` of them) as a constant bit rate MP3 with LAME, with
/// an ID3 tag and LAME's info frame for gapless playback.
pub fn write_mp3(path: &Path, rate: u32, audio: &[f32], channels: usize, kbps: u32, tags: &[(&str, String)], progress: impl FnMut(f32)) -> Result<(), MediaError> {
    let mut f = std::fs::File::create(path).map_err(io)?;
    let tag = id3(tags);
    f.write_all(&tag).map_err(io)?;
    let l = lame_encode(rate, audio, channels, kbps, true, |b| f.write_all(b).map_err(io), progress)?;
    let mut buf = vec![0u8; 7200];
    let size = unsafe { mp3lame_sys::lame_get_lametag_frame(l.0, buf.as_mut_ptr(), buf.len()) };
    if size > 0 && size <= buf.len() {
        f.seek(SeekFrom::Start(tag.len() as u64)).map_err(io)?;
        f.write_all(&buf[..size]).map_err(io)?;
    }
    Ok(())
}

/// `audio` (interleaved stereo) as a bare constant bit rate MP3 stream, without tags or info
/// frame, to go inside a video file.
pub(crate) fn mp3_stream(rate: u32, audio: &[f32], kbps: u32) -> Result<Vec<u8>, MediaError> {
    let mut out = Vec::new();
    lame_encode(rate, audio, 2, kbps, false, |b| {
        out.extend_from_slice(b);
        Ok(())
    }, |_| {})?;
    Ok(out)
}

/// Write `audio` as Ogg Vorbis with aoTuV, aiming at `kbps`.
pub fn write_vorbis(path: &Path, rate: u32, audio: &[f32], channels: usize, kbps: u32, tags: &[(&str, String)], mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    use std::num::{NonZeroU8, NonZeroU32};
    let err = |e: vorbis_rs::VorbisError| MediaError::Decode(format!("Vorbis: {e}"));
    let f = std::io::BufWriter::new(std::fs::File::create(path).map_err(io)?);
    let rate_nz = NonZeroU32::new(rate).ok_or_else(|| fail("no rate"))?;
    let ch = NonZeroU8::new(channels as u8).ok_or_else(|| fail("no channels"))?;
    let serial = (rate as i32).wrapping_mul(31).wrapping_add(audio.len() as i32);
    let mut b = vorbis_rs::VorbisEncoderBuilder::new_with_serial(rate_nz, ch, f, serial);
    let target = NonZeroU32::new(kbps.max(32) * 1000).ok_or_else(|| fail("no bit rate"))?;
    b.bitrate_management_strategy(vorbis_rs::VorbisBitrateManagementStrategy::Vbr { target_bitrate: target });
    b.comment_tags(crate::known_tags(tags).map(|(t, v)| (t.vorbis, v))).map_err(err)?;
    let mut enc = b.build().map_err(err)?;
    let frames = audio.len() / channels;
    const CHUNK: usize = 4096;
    let mut block = vec![Vec::with_capacity(CHUNK); channels];
    let mut at = 0;
    while at < frames {
        let n = CHUNK.min(frames - at);
        deinterleave(&audio[at * channels..(at + n) * channels], &mut block);
        enc.encode_audio_block(&block).map_err(err)?;
        at += n;
        progress(at as f32 / frames.max(1) as f32);
    }
    enc.finish().map_err(err)?.flush().map_err(io)
}

/// Pages of an Ogg stream, written as packets come.
struct Ogg<W: Write> {
    out: W,
    serial: u32,
    sequence: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    first: bool,
}

fn crc(data: &[u8]) -> u32 {
    let mut c = 0u32;
    for &b in data {
        c ^= (b as u32) << 24;
        for _ in 0..8 {
            c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04C1_1DB7 } else { c << 1 };
        }
    }
    c
}

impl<W: Write> Ogg<W> {
    fn new(out: W, serial: u32) -> Self {
        Ogg { out, serial, sequence: 0, lacing: Vec::new(), body: Vec::new(), first: true }
    }

    fn add(&mut self, packet: &[u8]) {
        let mut left = packet.len();
        loop {
            let n = left.min(255);
            self.lacing.push(n as u8);
            left -= n;
            if n < 255 {
                break;
            }
        }
        self.body.extend_from_slice(packet);
    }

    fn fits(&self, packet: &[u8]) -> bool {
        self.lacing.len() + packet.len() / 255 < 255
    }

    fn flush(&mut self, granule: i64, last: bool) -> std::io::Result<()> {
        if self.lacing.is_empty() && !last {
            return Ok(());
        }
        let mut page = b"OggS\0".to_vec();
        page.push(if self.first { 2 } else { 0 } | if last { 4 } else { 0 });
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&self.serial.to_le_bytes());
        page.extend_from_slice(&self.sequence.to_le_bytes());
        page.extend_from_slice(&[0; 4]);
        page.push(self.lacing.len() as u8);
        page.append(&mut self.lacing);
        page.append(&mut self.body);
        let sum = crc(&page);
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        self.out.write_all(&page)?;
        self.sequence += 1;
        self.first = false;
        Ok(())
    }
}

/// Write `audio`, which must be at 48 kHz, as Ogg Opus with libopus at `kbps`.
pub fn write_opus(path: &Path, rate: u32, audio: &[f32], channels: usize, kbps: u32, tags: &[(&str, String)], mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    use unsafe_libopus as unsafe_op;
    if rate != 48_000 {
        return Err(MediaError::Unsupported("Opus is written at 48 kHz".into()));
    }
    struct Enc(*mut unsafe_op::OpusEncoder);
    impl Drop for Enc {
        fn drop(&mut self) {
            unsafe { unsafe_op::opus_encoder_destroy(self.0) };
        }
    }
    let mut error = 0;
    let enc = Enc(unsafe { unsafe_op::opus_encoder_create(48_000, channels as i32, unsafe_op::OPUS_APPLICATION_AUDIO, &mut error) });
    if error != unsafe_op::OPUS_OK || enc.0.is_null() {
        return Err(fail("libopus could not start"));
    }
    let mut lookahead = 0i32;
    unsafe {
        unsafe_op::opus_encoder_ctl!(enc.0, unsafe_op::OPUS_SET_BITRATE_REQUEST, (kbps * 1000) as i32);
        unsafe_op::opus_encoder_ctl!(enc.0, unsafe_op::OPUS_SET_SIGNAL_REQUEST, unsafe_op::OPUS_SIGNAL_MUSIC);
        unsafe_op::opus_encoder_ctl!(enc.0, unsafe_op::OPUS_SET_COMPLEXITY_REQUEST, 10);
        unsafe_op::opus_encoder_ctl!(enc.0, unsafe_op::OPUS_GET_LOOKAHEAD_REQUEST, &mut lookahead);
    }
    let pre_skip = lookahead.max(0) as usize;
    let file = std::io::BufWriter::new(std::fs::File::create(path).map_err(io)?);
    let mut ogg = Ogg::new(file, 0x6461_7701 ^ audio.len() as u32);
    let mut head = b"OpusHead\x01".to_vec();
    head.push(channels as u8);
    head.extend_from_slice(&(pre_skip as u16).to_le_bytes());
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&[0, 0, 0]);
    ogg.add(&head);
    ogg.flush(0, false).map_err(io)?;
    let vendor = b"daw";
    let mut tags_packet = b"OpusTags".to_vec();
    tags_packet.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags_packet.extend_from_slice(vendor);
    tags_packet.extend_from_slice(&(crate::known_tags(tags).count() as u32).to_le_bytes());
    for (t, v) in crate::known_tags(tags) {
        tags_packet.extend_from_slice(&((t.vorbis.len() + 1 + v.len()) as u32).to_le_bytes());
        tags_packet.extend_from_slice(t.vorbis.as_bytes());
        tags_packet.push(b'=');
        tags_packet.extend_from_slice(v.as_bytes());
    }
    ogg.add(&tags_packet);
    ogg.flush(0, false).map_err(io)?;
    const FRAME: usize = 960;
    let frames = audio.len() / channels;
    let total = frames + pre_skip;
    let size = FRAME * channels;
    let mut tail = vec![0.0f32; size];
    let mut packet = vec![0u8; 4000];
    let mut granule = 0i64;
    let end = (pre_skip + frames) as i64;
    for k in 0..total.div_ceil(FRAME) {
        let block = match audio.get(k * size..(k + 1) * size) {
            Some(b) => b,
            None => {
                let rest = audio.get(k * size..).unwrap_or_default();
                tail[..rest.len()].copy_from_slice(rest);
                tail[rest.len()..].fill(0.0);
                &tail[..]
            }
        };
        let n = unsafe { unsafe_op::opus_encode_float(enc.0, block.as_ptr(), FRAME as i32, packet.as_mut_ptr(), packet.len() as i32) };
        if n < 0 {
            return Err(fail("libopus could not encode"));
        }
        let data = &packet[..n as usize];
        if !ogg.fits(data) {
            ogg.flush(granule.min(end), false).map_err(io)?;
        }
        ogg.add(data);
        granule = ((k + 1) * FRAME) as i64;
        if granule % 48_000 == 0 {
            ogg.flush(granule.min(end), false).map_err(io)?;
        }
        progress((k * FRAME) as f32 / total.max(1) as f32);
    }
    ogg.flush(end, true).map_err(io)?;
    ogg.out.flush().map_err(io)
}
