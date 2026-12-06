//! FFmpeg, built in: the sound of files symphonia can't read, the pictures of video files, and
//! writing a render out as a video.

use crate::MediaError;
use crate::decode::Decoded;
use ffmpeg_next as ff;
use ff::format::{Pixel, Sample, sample};
use ff::software::{resampling, scaling};
pub use ff::Rational;
use ff::{ChannelLayout, codec, encoder, frame, media};
use std::path::Path;
use std::sync::Once;

// vcpkg's FFmpeg on Windows uses Media Foundation, whose GUIDs live in these system libraries.
#[cfg(windows)]
#[link(name = "mfuuid")]
#[link(name = "strmiids")]
#[link(name = "mfplat")]
unsafe extern "C" {}

pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ff::init();
        ff::log::set_level(ff::log::Level::Fatal);
    });
}

fn err(e: ff::Error) -> MediaError {
    MediaError::Decode(e.to_string())
}

pub(crate) fn fail(what: &'static str) -> impl Fn(ff::Error) -> MediaError {
    move |e| MediaError::Decode(format!("{what}: {e}"))
}

/// Write the packets `enc` has ready to `octx` as stream `index`, retimed from the first time
/// base to the second.
pub(crate) fn drain(enc: &mut encoder::Encoder, octx: &mut ff::format::context::Output, index: usize, (from, to): (Rational, Rational), what: &'static str) -> Result<(), MediaError> {
    let mut p = ff::Packet::empty();
    while enc.receive_packet(&mut p).is_ok() {
        p.set_stream(index);
        p.rescale_ts(from, to);
        p.write_interleaved(octx).map_err(fail(what))?;
    }
    Ok(())
}

/// Copy rows of `row` bytes from `src`, `src_stride` apart, to `dst`, `dst_stride` apart.
fn copy_rows(src: &[u8], src_stride: usize, dst: &mut [u8], dst_stride: usize, row: usize) {
    for (s, d) in src.chunks(src_stride).zip(dst.chunks_mut(dst_stride)) {
        d[..row].copy_from_slice(&s[..row]);
    }
}

/// Make `out` hold `samples` samples of planar float in `layout`, reusing it when its `room` is
/// enough.
fn make_room(out: &mut frame::Audio, room: &mut usize, samples: usize, layout: ChannelLayout) {
    if samples > *room {
        *out = frame::Audio::new(Sample::F32(sample::Type::Planar), samples, layout);
        *room = samples;
    } else {
        out.set_samples(*room);
    }
}

fn open(path: &Path) -> Result<ff::format::context::Input, MediaError> {
    init();
    ff::format::input(path).map_err(|e| MediaError::Unsupported(e.to_string()))
}

/// Where the container's timestamps start, in seconds.
fn start(input: &ff::format::context::Input) -> f64 {
    // SAFETY: reading a field of the open context.
    let t = unsafe { (*input.as_ptr()).start_time };
    if t == ff::ffi::AV_NOPTS_VALUE { 0.0 } else { t as f64 / ff::ffi::AV_TIME_BASE as f64 }
}

/// How long a file says it is, from its header, without decoding it.
pub fn probe_secs(path: &Path) -> Option<f64> {
    let input = open(path).ok()?;
    let d = input.duration();
    (d > 0).then(|| d as f64 / ff::ffi::AV_TIME_BASE as f64)
}

/// Decode a file's sound to stereo at `rate`, with the source's rate and channel count.
pub(crate) fn decode_audio(path: &Path, rate: u32, [a, b]: [usize; 2], progress: &dyn Fn(crate::Progress)) -> Result<Decoded, MediaError> {
    let picked = [a, b] != [0, 1];
    let size = std::fs::metadata(path).map(|m| m.len().max(1)).unwrap_or(1);
    let mut input = open(path)?;
    let stream = input.streams().best(media::Type::Audio).ok_or_else(|| MediaError::Unsupported("no audio track".into()))?;
    let index = stream.index();
    let mut decoder = codec::context::Context::from_parameters(stream.parameters()).and_then(|c| c.decoder().audio()).map_err(|e| MediaError::Unsupported(e.to_string()))?;
    let mut out = Decoded { source_rate: decoder.rate(), channels: decoder.channels() as usize, ..Default::default() };
    if input.duration() > 0 {
        out.reserve((input.duration() as f64 / ff::ffi::AV_TIME_BASE as f64 * rate as f64) as u64);
    }
    let push = |out: &frame::Audio, planes: &mut [Vec<f32>; 2]| {
        let n = out.samples();
        let at = |k: usize| if k < out.planes() { k } else { 0 };
        planes[0].extend_from_slice(&out.plane::<f32>(at(a))[..n]);
        planes[1].extend_from_slice(&out.plane::<f32>(at(b))[..n]);
    };
    let mut resampler: Option<(resampling::Context, Sample, ChannelLayout, u32, ChannelLayout)> = None;
    let (mut converted, mut room) = (frame::Audio::empty(), 0);
    let mut take = |frame: &mut frame::Audio, planes: &mut [Vec<f32>; 2]| -> Result<(), MediaError> {
        let layout = match frame.channel_layout() {
            l if l.channels() == frame.channels() as i32 && !l.is_empty() => l,
            _ => ChannelLayout::default(frame.channels() as i32),
        };
        // PCM in a MOV comes without its layout; the resampler wants the one it was made with.
        if frame.channel_layout() != layout {
            frame.set_channel_layout(layout);
        }
        if resampler.as_ref().is_none_or(|(_, f, l, r, _)| (*f, *l, *r) != (frame.format(), layout, frame.rate())) {
            // Mono stays mono and is copied to both sides, rather than mixed down 3 dB.
            let to = if picked { layout } else if layout.channels() == 1 { ChannelLayout::MONO } else { ChannelLayout::STEREO };
            let ctx = resampling::Context::get(frame.format(), layout, frame.rate(), Sample::F32(sample::Type::Planar), to, rate).map_err(err)?;
            resampler = Some((ctx, frame.format(), layout, frame.rate(), to));
            room = 0;
        }
        let (ctx, .., to) = resampler.as_mut().expect("made above");
        let need = (frame.samples() as u64 * rate as u64 / frame.rate().max(1) as u64) as usize + 64;
        make_room(&mut converted, &mut room, need, *to);
        ctx.run(frame, &mut converted).map_err(err)?;
        push(&converted, planes);
        Ok(())
    };
    let mut decoded = frame::Audio::empty();
    for (s, packet) in input.packets() {
        if s.index() != index || decoder.send_packet(&packet).is_err() {
            continue;
        }
        while decoder.receive_frame(&mut decoded).is_ok() {
            (out.source_rate, out.channels) = (decoded.rate(), decoded.channels() as usize);
            take(&mut decoded, &mut out.planes)?;
        }
        if let Ok(at) = u64::try_from(packet.position()) {
            out.report(at as f32 / size as f32, rate, progress);
        }
    }
    let _ = decoder.send_eof();
    while decoder.receive_frame(&mut decoded).is_ok() {
        take(&mut decoded, &mut out.planes)?;
    }
    if let Some((mut ctx, .., to)) = resampler {
        loop {
            make_room(&mut converted, &mut room, 4096, to);
            if ctx.flush(&mut converted).is_err() || converted.samples() == 0 {
                break;
            }
            push(&converted, &mut out.planes);
        }
    }
    if out.planes[0].is_empty() {
        return Err(MediaError::Decode("no audio decoded".into()));
    }
    Ok(out)
}

/// A video file's picture: its size as shown, frame rate and length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    pub secs: f64,
}

impl Info {
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }
}

/// An RGBA picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The largest size with `aspect` that fits in `max`.
pub fn fit(aspect: f32, max: (u32, u32)) -> (u32, u32) {
    let (w, h) = (max.0.max(2) as f32, max.1.max(2) as f32);
    let (w, h) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
    ((w.round() as u32).max(2) & !1, (h.round() as u32).max(2) & !1)
}

/// A scaler's source format and size, and the size it scales to.
type ScaleKey = (Pixel, u32, u32, u32, u32);

/// Reads a video file's frames by time, decoding forward from the last one asked for and
/// seeking only when a time is behind it or well ahead.
pub struct Frames {
    input: ff::format::context::Input,
    stream: usize,
    time_base: f64,
    start: f64,
    decoder: ff::decoder::Video,
    scaler: Option<(scaling::Context, ScaleKey)>,
    shown: Option<(f64, frame::Video)>,
    next: Option<(f64, frame::Video)>,
    ended: bool,
    pub info: Info,
}

// SAFETY: every FFmpeg context in a `Frames` is owned by it alone and used from one thread at a time.
unsafe impl Send for Frames {}

impl Frames {
    pub fn open(path: &Path) -> Result<Frames, MediaError> {
        let input = open(path)?;
        let stream = input.streams().best(media::Type::Video).ok_or_else(|| MediaError::Unsupported("no video track".into()))?;
        let index = stream.index();
        let time_base = f64::from(stream.time_base());
        let sane = |r: Rational| r.numerator() > 0 && r.denominator() > 0;
        let fps = match (stream.avg_frame_rate(), stream.rate()) {
            (avg, base) if sane(avg) && sane(base) && (f64::from(avg) / f64::from(base) - 1.0).abs() < 0.05 => base,
            (avg, _) if sane(avg) => avg,
            (_, base) if sane(base) => base,
            _ => Rational(30, 1),
        };
        let decoder = codec::context::Context::from_parameters(stream.parameters()).and_then(|c| c.decoder().video()).map_err(|e| MediaError::Unsupported(e.to_string()))?;
        let sar = decoder.aspect_ratio();
        let width = match (sar.numerator(), sar.denominator()) {
            (n, d) if n > 0 && d > 0 => (decoder.width() as f64 * n as f64 / d as f64).round() as u32,
            _ => decoder.width(),
        };
        let secs = match input.duration() {
            d if d > 0 => d as f64 / ff::ffi::AV_TIME_BASE as f64,
            _ => match stream.duration() {
                d if d > 0 => d as f64 * time_base,
                _ => 0.0,
            },
        };
        let start = start(&input);
        let info = Info { width: width.max(1), height: decoder.height().max(1), fps, secs };
        Ok(Frames { input, stream: index, time_base, start, decoder, scaler: None, shown: None, next: None, ended: false, info })
    }

    fn pull(&mut self) -> Option<(f64, frame::Video)> {
        loop {
            let mut f = frame::Video::empty();
            if self.decoder.receive_frame(&mut f).is_ok() {
                let pts = f.timestamp().or(f.pts()).unwrap_or(0);
                return Some((pts as f64 * self.time_base - self.start, f));
            }
            if self.ended {
                return None;
            }
            let mut sent = false;
            for (s, packet) in self.input.packets() {
                if s.index() == self.stream {
                    let _ = self.decoder.send_packet(&packet);
                    sent = true;
                    break;
                }
            }
            if !sent {
                let _ = self.decoder.send_eof();
                self.ended = true;
            }
        }
    }

    fn seek(&mut self, secs: f64) {
        let ts = ((secs + self.start) * ff::ffi::AV_TIME_BASE as f64) as i64;
        let _ = self.input.seek(ts, ..ts);
        self.decoder.flush();
        self.shown = None;
        self.next = None;
        self.ended = false;
    }

    /// Make the frame showing at `secs` the shown one; `exact` false settles for the keyframe
    /// before it.
    fn reach(&mut self, secs: f64, exact: bool) {
        let behind = self.shown.as_ref().is_some_and(|(t, _)| secs < *t);
        let far = self.shown.as_ref().is_none_or(|(t, _)| secs > t + 2.0);
        if behind || (far && self.next.as_ref().is_none_or(|(t, _)| secs > t + 2.0)) {
            self.seek(secs);
        }
        loop {
            if self.next.is_none() {
                self.next = self.pull();
            }
            match self.next.take() {
                Some((t, f)) if t <= secs + 1e-4 || self.shown.is_none() => {
                    self.shown = Some((t, f));
                    if !exact {
                        return;
                    }
                }
                other => {
                    self.next = other;
                    return;
                }
            }
        }
    }

    fn image(&mut self, size: (u32, u32)) -> Option<Image> {
        let (_, f) = self.shown.as_ref()?;
        let key = (f.format(), f.width(), f.height(), size.0, size.1);
        if self.scaler.as_ref().is_none_or(|(_, k)| *k != key) {
            let ctx = scaling::Context::get(f.format(), f.width(), f.height(), Pixel::RGBA, size.0, size.1, scaling::Flags::BILINEAR).ok()?;
            self.scaler = Some((ctx, key));
        }
        let (ctx, _) = self.scaler.as_mut()?;
        let mut out = frame::Video::empty();
        ctx.run(f, &mut out).ok()?;
        let row = size.0 as usize * 4;
        let mut rgba = vec![0; row * size.1 as usize];
        copy_rows(out.data(0), out.stride(0), &mut rgba, row, row);
        Some(Image { width: size.0, height: size.1, rgba })
    }

    /// The picture showing `secs` into the file, scaled to fit in `max`.
    pub fn at(&mut self, secs: f64, max: (u32, u32)) -> Option<Image> {
        self.reach(secs.max(0.0), true);
        self.image(fit(self.info.aspect(), max))
    }

    /// The picture showing `secs` into the file, scaled to exactly `size`.
    pub fn at_size(&mut self, secs: f64, size: (u32, u32)) -> Option<Image> {
        self.reach(secs.max(0.0), true);
        self.image((size.0.max(1), size.1.max(1)))
    }

    /// A picture near `secs`, quick to reach, `height` tall: for thumbnails.
    pub fn near(&mut self, secs: f64, height: u32) -> Option<Image> {
        self.seek(secs.max(0.0));
        self.reach(secs.max(0.0), false);
        let h = height.max(2) & !1;
        self.image((((h as f32 * self.info.aspect()).round() as u32 & !1).max(2), h))
    }
}

/// The video formats a render can write.
pub const RENDER_EXTENSIONS: [&str; 3] = ["mp4", "mov", "mkv"];

/// How a render is written as video.
pub struct VideoOut {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    /// The video's kbit/s; none picks one from the size and frame rate.
    pub kbps: Option<u32>,
    pub codec: VideoCodec,
}

pub use daw_core::video::VideoCodec;

/// The encoder for `codec` and the pixels it takes.
fn video_encoder(c: VideoCodec) -> Option<(ff::Codec, Pixel)> {
    Some(match c {
        VideoCodec::H264 => (encoder::find_by_name("libopenh264").or_else(|| encoder::find(codec::Id::H264)).or_else(|| encoder::find(codec::Id::MPEG4))?, Pixel::YUV420P),
        VideoCodec::Mjpeg => (encoder::find(codec::Id::MJPEG)?, Pixel::YUVJ420P),
        VideoCodec::Ffv1 => (encoder::find(codec::Id::FFV1)?, Pixel::YUV444P),
        VideoCodec::ProRes => (encoder::find_by_name("prores_ks").or_else(|| encoder::find(codec::Id::PRORES))?, Pixel::YUV422P10LE),
    })
}

/// Write `audio` (interleaved stereo at `rate`) with pictures from `picture`, which gets each
/// frame's time and fills an RGBA buffer `width` × `height`, to a video file in `out`'s codec,
/// with AAC or, as [`VideoCodec::pcm_sound`] says, 24-bit PCM.
pub fn write_video(path: &Path, rate: u32, audio: &[f32], out: VideoOut, mut picture: impl FnMut(f64, &mut [u8]), mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    init();
    let (w, h) = (out.width.max(2) & !1, out.height.max(2) & !1);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !out.codec.fits(&ext) {
        return Err(MediaError::Unsupported(format!("{} can't go in a .{ext} file", out.codec.label())));
    }
    let mut octx = ff::format::output(path).map_err(fail("can't write that kind of file"))?;
    let global = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);

    let (vcodec, pixel) = video_encoder(out.codec).ok_or_else(|| MediaError::Unsupported(format!("no {} encoder", out.codec.label())))?;
    let frame_tb = Rational(out.fps.denominator(), out.fps.numerator());
    let mut venc = codec::context::Context::new_with_codec(vcodec).encoder().video().map_err(fail("video encoder"))?;
    venc.set_width(w);
    venc.set_height(h);
    venc.set_format(pixel);
    venc.set_time_base(frame_tb);
    venc.set_frame_rate(Some(out.fps));
    venc.set_bit_rate(out.kbps.map_or((w as f64 * h as f64 * f64::from(out.fps) * 0.12) as usize, |k| k as usize * 1000));
    venc.set_gop(f64::from(out.fps).round().max(1.0) as u32 * 2);
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut options = ff::Dictionary::new();
    if out.codec == VideoCodec::ProRes {
        options.set("profile", "3");
    }
    let mut venc = venc.open_as_with(vcodec, options).map_err(fail("video encoder"))?;
    let mut vst = octx.add_stream(vcodec).map_err(fail("video stream"))?;
    vst.set_parameters(&venc);
    vst.set_time_base(frame_tb);
    let vindex = vst.index();

    let pcm = out.codec.pcm_sound(&ext);
    let (acodec, aformat) = if pcm { (encoder::find(codec::Id::PCM_S24LE), Sample::I32(sample::Type::Packed)) } else { (encoder::find(codec::Id::AAC), Sample::F32(sample::Type::Planar)) };
    let acodec = acodec.ok_or_else(|| MediaError::Unsupported("no audio encoder".into()))?;
    let mut aenc = codec::context::Context::new_with_codec(acodec).encoder().audio().map_err(fail("audio encoder"))?;
    aenc.set_rate(rate as i32);
    aenc.set_channel_layout(ChannelLayout::STEREO);
    aenc.set_format(aformat);
    aenc.set_bit_rate(if pcm { rate as usize * 48 } else { 256_000 });
    aenc.set_time_base(Rational(1, rate as i32));
    if global {
        aenc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut aenc = aenc.open_as(acodec).map_err(fail("audio encoder"))?;
    let mut ast = octx.add_stream(acodec).map_err(fail("audio stream"))?;
    ast.set_parameters(&aenc);
    ast.set_time_base(Rational(1, rate as i32));
    let aindex = ast.index();

    octx.write_header().map_err(fail("writing"))?;
    let vtb = octx.stream(vindex).map(|s| s.time_base()).unwrap_or(frame_tb);
    let atb = octx.stream(aindex).map(|s| s.time_base()).unwrap_or(Rational(1, rate as i32));

    let drain_video = |enc: &mut encoder::Video, octx: &mut ff::format::context::Output| drain(enc, octx, vindex, (frame_tb, vtb), "writing video");
    let drain_audio = |enc: &mut encoder::Audio, octx: &mut ff::format::context::Output| drain(enc, octx, aindex, (Rational(1, rate as i32), atb), "writing audio");

    let frames_total = audio.len() / 2;
    let chunk = match aenc.frame_size() {
        0 => 1024,
        n => n as usize,
    };
    let fps = f64::from(out.fps);
    let count = ((frames_total as f64 / rate as f64) * fps).ceil().max(1.0) as i64;
    let mut scaler = scaling::Context::get(Pixel::RGBA, w, h, pixel, w, h, scaling::Flags::BILINEAR).map_err(fail("scaling"))?;
    let mut rgba = frame::Video::new(Pixel::RGBA, w, h);
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let mut sent_audio = 0usize;
    for i in 0..count {
        let t = i as f64 / fps;
        buf.fill(0);
        picture(t, &mut buf);
        let (stride, row) = (rgba.stride(0), w as usize * 4);
        copy_rows(&buf, row, rgba.data_mut(0), stride, row);
        let mut yuv = frame::Video::empty();
        scaler.run(&rgba, &mut yuv).map_err(fail("scaling"))?;
        yuv.set_pts(Some(i));
        venc.send_frame(&yuv).map_err(fail("encoding video"))?;
        drain_video(&mut venc, &mut octx)?;
        let until = (((i + 1) as f64 / fps) * rate as f64) as usize;
        while sent_audio < frames_total.min(until) {
            let n = chunk.min(frames_total - sent_audio);
            let mut f = frame::Audio::new(aformat, chunk, ChannelLayout::STEREO);
            f.set_rate(rate);
            let part = &audio[sent_audio * 2..(sent_audio + n) * 2];
            if pcm {
                let bytes = f.data_mut(0);
                bytes.fill(0);
                for (d, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(part) {
                    *d = ((v.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0) as i32).to_le_bytes();
                }
            } else {
                for c in 0..2 {
                    let plane = f.plane_mut::<f32>(c);
                    plane.fill(0.0);
                    for (k, v) in plane[..n].iter_mut().enumerate() {
                        *v = part[k * 2 + c];
                    }
                }
            }
            f.set_pts(Some(sent_audio as i64));
            aenc.send_frame(&f).map_err(fail("encoding audio"))?;
            drain_audio(&mut aenc, &mut octx)?;
            sent_audio += n;
        }
        progress((i + 1) as f32 / count as f32);
    }
    venc.send_eof().map_err(fail("encoding video"))?;
    drain_video(&mut venc, &mut octx)?;
    aenc.send_eof().map_err(fail("encoding audio"))?;
    drain_audio(&mut aenc, &mut octx)?;
    octx.write_trailer().map_err(fail("writing"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLOURS: [[u8; 3]; 3] = [[220, 30, 30], [30, 200, 40], [40, 60, 230]];

    fn made(name: &str) -> std::path::PathBuf {
        made_with(name, VideoCodec::H264)
    }

    fn made_with(name: &str, codec: VideoCodec) -> std::path::PathBuf {
        let path = daw_core::scratch::path(&format!("daw-video-{name}"));
        let rate = 48_000;
        let audio: Vec<f32> = (0..rate as usize * 3).flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
            [v, v]
        }).collect();
        let out = VideoOut { width: 160, height: 90, fps: Rational(25, 1), kbps: None, codec };
        write_video(&path, rate, &audio, out, |t, buf| {
            let c = COLOURS[(t as usize).min(2)];
            for px in buf.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }, |_| {})
        .unwrap();
        path
    }

    fn near(img: &Image, c: [u8; 3]) -> bool {
        let mid = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
        img.rgba[mid..mid + 3].iter().zip(c).all(|(a, b)| (*a as i32 - b as i32).abs() < 40)
    }

    #[test]
    fn a_rendered_video_reads_back_by_time_with_its_sound() {
        for ext in ["mp4", "mkv"] {
            let path = made(&format!("round.{ext}"));
            let mut f = Frames::open(&path).unwrap();
            assert_eq!((f.info.width, f.info.height), (160, 90), "{ext}");
            assert!((f.info.secs - 3.0).abs() < 0.2, "{ext}: {}", f.info.secs);
            for t in [2.5, 0.5, 1.5, 0.1, 2.9] {
                let img = f.at(t, (80, 80)).unwrap();
                assert_eq!((img.width, img.height), (80, 44));
                assert!(near(&img, COLOURS[t as usize]), "{ext} at {t}");
            }
            assert!(near(&f.near(0.3, 32).unwrap(), COLOURS[0]), "{ext}");
            let Decoded { planes, source_rate, channels, .. } = decode_audio(&path, 44_100, [0, 1], &|_| {}).unwrap();
            assert!((probe_secs(&path).unwrap() - 3.0).abs() < 0.2);
            assert_eq!((source_rate, channels), (48_000, 2));
            assert!((planes[0].len() as f64 / 44_100.0 - 3.0).abs() < 0.1);
            assert!(planes[0].iter().fold(0.0f32, |m, v| m.max(v.abs())) > 0.4);
            let _ = std::fs::remove_file(path);
        }
    }

    /// Motion JPEG, FFV1 and ProRes come from FFmpeg's own encoders, already in the build, in
    /// each file that holds them, with their pictures and sound read back.
    #[test]
    fn each_codec_writes_and_reads_back_in_the_files_that_hold_it() {
        for codec in VideoCodec::ALL {
            for ext in RENDER_EXTENSIONS.iter().filter(|e| codec.fits(e)) {
                let path = made_with(&format!("codec-{codec:?}.{ext}"), codec);
                let mut f = Frames::open(&path).unwrap_or_else(|e| panic!("{codec:?} in {ext}: {e}"));
                assert_eq!((f.info.width, f.info.height), (160, 90), "{codec:?} in {ext}");
                for t in [0.5, 1.5, 2.5] {
                    assert!(near(&f.at(t, (80, 80)).unwrap(), COLOURS[t as usize]), "{codec:?} in {ext} at {t}");
                }
                let d = decode_audio(&path, 48_000, [0, 1], &|_| {}).unwrap();
                let peak = d.planes[0].iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!((peak - 0.5).abs() < 0.02, "{codec:?} in {ext}: {peak}");
                let _ = std::fs::remove_file(path);
            }
        }
        assert!(!VideoCodec::ProRes.fits("mp4") && !VideoCodec::Ffv1.fits("mp4") && VideoCodec::Mjpeg.fits("mp4"));
        let refused = write_video(&daw_core::scratch::path("daw-video-refused.mp4"), 48_000, &[0.0; 96_000], VideoOut { width: 16, height: 16, fps: Rational(25, 1), kbps: None, codec: VideoCodec::ProRes }, |_, _| {}, |_| {});
        assert!(matches!(refused, Err(MediaError::Unsupported(_))));
    }

    #[test]
    fn pictures_fit_inside_at_even_sizes() {
        assert_eq!(fit(16.0 / 9.0, (1920, 1920)), (1920, 1080));
        assert_eq!(fit(16.0 / 9.0, (100, 1000)), (100, 56));
        assert_eq!(fit(1.0, (301, 200)), (200, 200));
    }
}
