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

/// A scaler's source format, size and colour standard, the size it scales to and whether it
/// filters smoothly.
type ScaleKey = (Pixel, u32, u32, u32, u32, ff::color::Space, bool);

/// swscale's coefficients for a colour standard.
fn coefficients(space: ff::color::Space) -> *const i32 {
    use ff::color::Space;
    let cs = match space {
        Space::BT709 => ff::ffi::SWS_CS_ITU709,
        Space::BT2020NCL | Space::BT2020CL => ff::ffi::SWS_CS_BT2020,
        Space::FCC => ff::ffi::SWS_CS_FCC,
        Space::SMPTE240M => ff::ffi::SWS_CS_SMPTE240M,
        _ => ff::ffi::SWS_CS_ITU601,
    };
    // SAFETY: swscale hands back a pointer into its own static table.
    unsafe { ff::ffi::sws_getCoefficients(cs) }
}

/// Make `ctx` convert between YUV in the colour standard `space` (on whichever side is YUV)
/// and RGB, with full range YUV when `full`.
fn set_matrix(ctx: &mut scaling::Context, space: ff::color::Space, yuv_in: bool, full: bool) {
    let table = coefficients(space);
    let rgb = coefficients(ff::color::Space::BT709);
    let (src, src_full, dst, dst_full) = if yuv_in { (table, full, rgb, true) } else { (rgb, true, table, full) };
    // SAFETY: the context is live and the tables are swscale's own.
    unsafe {
        ff::ffi::sws_setColorspaceDetails(ctx.as_mut_ptr(), src, src_full as i32, dst, dst_full as i32, 0, 1 << 16, 1 << 16);
    }
}

/// Whether `p` is one of the full range (JPEG) YUV formats.
fn jpeg_range(p: Pixel) -> bool {
    matches!(p, Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P | Pixel::YUVJ411P)
}

/// Whether `p` holds YUV, which a colour matrix applies to.
fn is_yuv(p: Pixel) -> bool {
    !matches!(p, Pixel::RGBA | Pixel::RGB24 | Pixel::BGR24 | Pixel::BGRA | Pixel::GBRP | Pixel::RGB8 | Pixel::BGR8 | Pixel::PAL8 | Pixel::GRAY8 | Pixel::ARGB | Pixel::ABGR | Pixel::RGBZ | Pixel::BGRZ | Pixel::ZRGB | Pixel::ZBGR)
}

fn filter(smooth: bool) -> scaling::Flags {
    if smooth { scaling::Flags::BICUBIC } else { scaling::Flags::FAST_BILINEAR }
}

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
    /// Scale pictures smoothly (bicubic) rather than quickly (bilinear), as REAPER's high
    /// quality filtering when resizing.
    pub smooth: bool,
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
        Ok(Frames { input, stream: index, time_base, start, decoder, scaler: None, shown: None, next: None, ended: false, smooth: true, info })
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
        let space = match f.color_space() {
            ff::color::Space::Unspecified if f.height() >= 720 => ff::color::Space::BT709,
            s => s,
        };
        let key = (f.format(), f.width(), f.height(), size.0, size.1, space, self.smooth);
        if self.scaler.as_ref().is_none_or(|(_, k)| *k != key) {
            let mut ctx = scaling::Context::get(f.format(), f.width(), f.height(), Pixel::RGBA, size.0, size.1, filter(self.smooth)).ok()?;
            if is_yuv(f.format()) {
                set_matrix(&mut ctx, space, true, jpeg_range(f.format()) || f.color_range() == ff::color::Range::JPEG);
            }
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
pub const RENDER_EXTENSIONS: [&str; 6] = ["mp4", "mov", "mkv", "avi", "webm", "gif"];

/// How a render is written as video.
pub struct VideoOut {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    /// The video's kbit/s; none picks one from the size and frame rate.
    pub kbps: Option<u32>,
    /// REAPER's quality factor, 1 to 100 %, which H.264 and Motion JPEG encode at instead of
    /// `kbps`.
    pub quality: Option<u8>,
    pub codec: VideoCodec,
    pub colourspace: Colourspace,
    pub gamut: Gamut,
}

impl Default for VideoOut {
    fn default() -> Self {
        VideoOut { width: 1920, height: 1080, fps: Rational(30, 1), kbps: None, quality: None, codec: VideoCodec::H264, colourspace: Colourspace::Auto, gamut: Gamut::Bt709 }
    }
}

pub use daw_core::video::{Colourspace, Gamut, VideoCodec, VideoSound};

/// The encoder for `codec` and the pixels it takes, stored as `colourspace` says where the
/// codec can be.
fn video_encoder(c: VideoCodec, colourspace: Colourspace) -> Option<(ff::Codec, Pixel)> {
    Some(match c {
        VideoCodec::H264 => (encoder::find_by_name("libopenh264").or_else(|| encoder::find(codec::Id::H264)).or_else(|| encoder::find(codec::Id::MPEG4))?, Pixel::YUV420P),
        VideoCodec::Mjpeg => (
            encoder::find(codec::Id::MJPEG)?,
            match colourspace {
                Colourspace::Yuv422 => Pixel::YUVJ422P,
                Colourspace::Rgb => Pixel::YUVJ444P,
                _ => Pixel::YUVJ420P,
            },
        ),
        VideoCodec::Ffv1 => (
            encoder::find(codec::Id::FFV1)?,
            match colourspace {
                Colourspace::Yuv420 => Pixel::YUV420P,
                Colourspace::Yuv422 => Pixel::YUV422P,
                Colourspace::Rgb => Pixel::BGRZ,
                Colourspace::Auto => Pixel::YUV444P,
            },
        ),
        VideoCodec::ProRes => (encoder::find_by_name("prores_ks").or_else(|| encoder::find(codec::Id::PRORES))?, Pixel::YUV422P10LE),
        VideoCodec::Vp8 => (encoder::find_by_name("libvpx").or_else(|| encoder::find(codec::Id::VP8))?, Pixel::YUV420P),
        VideoCodec::Vp9 => (encoder::find_by_name("libvpx-vp9").or_else(|| encoder::find(codec::Id::VP9))?, Pixel::YUV420P),
        VideoCodec::Gif => (encoder::find(codec::Id::GIF)?, Pixel::RGB8),
    })
}

/// FFmpeg's names for a colour standard: its matrix, primaries and transfer.
fn colour_tags(g: Gamut) -> (ff::color::Space, ff::color::Primaries, ff::color::TransferCharacteristic) {
    use ff::color::{Primaries, Space, TransferCharacteristic as Trc};
    match g {
        Gamut::Bt601 => (Space::SMPTE170M, Primaries::SMPTE170M, Trc::SMPTE170M),
        Gamut::Bt709 => (Space::BT709, Primaries::BT709, Trc::BT709),
        Gamut::Bt2020 => (Space::BT2020NCL, Primaries::BT2020, Trc::BT2020_10),
    }
}

/// The H.264 quantiser for REAPER's quality factor: 100 % the finest (0), 0 % the coarsest
/// (51), in even steps.
pub fn h264_qp(quality: u8) -> i32 {
    ((100 - quality.min(100) as i32) * 51 + 50) / 100
}

/// The Motion JPEG quantiser scale for REAPER's quality factor: 100 % the finest (2), 0 % the
/// coarsest (31).
pub fn mjpeg_qscale(quality: u8) -> i32 {
    2 + ((100 - quality.min(100) as i32) * 29 + 50) / 100
}

/// Write `audio` (interleaved stereo at `rate`) with pictures from `picture`, which gets each
/// frame's time and fills an RGBA buffer `width` × `height`, to a video file in `out`'s codec,
/// with the sound [`VideoCodec::sound`] says (AAC, 24-bit PCM, Opus at 48 kHz, or none in a
/// GIF).
pub fn write_video(path: &Path, rate: u32, audio: &[f32], out: VideoOut, mut picture: impl FnMut(f64, &mut [u8]), mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    init();
    let (w, h) = (out.width.max(2) & !1, out.height.max(2) & !1);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !out.codec.fits(&ext) {
        return Err(MediaError::Unsupported(format!("{} can't go in a .{ext} file", out.codec.label())));
    }
    let sound = out.codec.sound(&ext);
    if sound == VideoSound::Opus && rate != 48_000 {
        return Err(MediaError::Unsupported("Opus sound is written at 48 kHz".into()));
    }
    let mut octx = ff::format::output(path).map_err(fail("can't write that kind of file"))?;
    let global = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);

    let (vcodec, pixel) = video_encoder(out.codec, out.colourspace).ok_or_else(|| MediaError::Unsupported(format!("no {} encoder", out.codec.label())))?;
    let frame_tb = Rational(out.fps.denominator(), out.fps.numerator());
    let mut venc = codec::context::Context::new_with_codec(vcodec).encoder().video().map_err(fail("video encoder"))?;
    venc.set_width(w);
    venc.set_height(h);
    venc.set_format(pixel);
    venc.set_time_base(frame_tb);
    venc.set_frame_rate(Some(out.fps));
    venc.set_bit_rate(out.kbps.map_or((w as f64 * h as f64 * f64::from(out.fps) * 0.12) as usize, |k| k as usize * 1000));
    venc.set_gop(f64::from(out.fps).round().max(1.0) as u32 * 2);
    let yuv = is_yuv(pixel);
    let (space, primaries, trc) = colour_tags(out.gamut);
    if yuv {
        venc.set_colorspace(space);
        venc.set_color_primaries(primaries);
        venc.set_color_transfer_characteristic(trc);
        venc.set_color_range(if jpeg_range(pixel) { ff::color::Range::JPEG } else { ff::color::Range::MPEG });
    }
    let quality = out.quality.filter(|_| out.codec.takes_quality());
    let mut flags = codec::Flags::empty();
    if global {
        flags |= codec::Flags::GLOBAL_HEADER;
    }
    let mut frame_quality = 0;
    match (out.codec, quality) {
        (VideoCodec::H264, Some(q)) => {
            let qp = h264_qp(q).max(1);
            venc.set_qmin(qp);
            venc.set_qmax(qp);
        }
        (VideoCodec::Mjpeg, Some(q)) => {
            flags |= codec::Flags::QSCALE;
            frame_quality = mjpeg_qscale(q) * ff::ffi::FF_QP2LAMBDA;
            venc.set_global_quality(frame_quality);
        }
        _ => {}
    }
    venc.set_flags(flags);
    let mut options = ff::Dictionary::new();
    match out.codec {
        VideoCodec::ProRes => options.set("profile", "3"),
        VideoCodec::Vp8 | VideoCodec::Vp9 => {
            options.set("deadline", "good");
            options.set("cpu-used", "4");
            options.set("row-mt", "1");
        }
        VideoCodec::H264 if quality.is_some() => options.set("rc_mode", "quality"),
        _ => {}
    }
    let mut venc = venc.open_as_with(vcodec, options).map_err(fail("video encoder"))?;
    let mut vst = octx.add_stream(vcodec).map_err(fail("video stream"))?;
    vst.set_parameters(&venc);
    vst.set_time_base(frame_tb);
    let vindex = vst.index();

    let mut audio_out = match sound {
        VideoSound::None => None,
        sound => {
            let (acodec, aformat, kbps) = match sound {
                VideoSound::Pcm => (encoder::find(codec::Id::PCM_S24LE), Sample::I32(sample::Type::Packed), rate as usize * 48),
                VideoSound::Opus => (encoder::find(codec::Id::OPUS), Sample::F32(sample::Type::Planar), 192_000),
                _ => (encoder::find(codec::Id::AAC), Sample::F32(sample::Type::Planar), 256_000),
            };
            let acodec = acodec.ok_or_else(|| MediaError::Unsupported("no audio encoder".into()))?;
            let mut aenc = codec::context::Context::new_with_codec(acodec).encoder().audio().map_err(fail("audio encoder"))?;
            aenc.set_rate(rate as i32);
            aenc.set_channel_layout(ChannelLayout::STEREO);
            aenc.set_format(aformat);
            aenc.set_bit_rate(kbps);
            aenc.set_time_base(Rational(1, rate as i32));
            if global {
                aenc.set_flags(codec::Flags::GLOBAL_HEADER);
            }
            if sound == VideoSound::Opus {
                // SAFETY: setting a field of the unopened context. FFmpeg's own Opus encoder is
                // marked experimental.
                unsafe { (*aenc.as_mut_ptr()).strict_std_compliance = ff::ffi::FF_COMPLIANCE_EXPERIMENTAL };
            }
            let aenc = aenc.open_as(acodec).map_err(fail("audio encoder"))?;
            let mut ast = octx.add_stream(acodec).map_err(fail("audio stream"))?;
            ast.set_parameters(&aenc);
            ast.set_time_base(Rational(1, rate as i32));
            Some((aenc, ast.index(), aformat))
        }
    };

    octx.write_header().map_err(fail("writing"))?;
    let vtb = octx.stream(vindex).map(|s| s.time_base()).unwrap_or(frame_tb);
    let atb = audio_out.as_ref().and_then(|(_, i, _)| octx.stream(*i)).map(|s| s.time_base()).unwrap_or(Rational(1, rate as i32));

    let drain_video = |enc: &mut encoder::Video, octx: &mut ff::format::context::Output| drain(enc, octx, vindex, (frame_tb, vtb), "writing video");
    let drain_audio = |enc: &mut encoder::Audio, octx: &mut ff::format::context::Output, index: usize| drain(enc, octx, index, (Rational(1, rate as i32), atb), "writing audio");

    let frames_total = audio.len() / 2;
    let fps = f64::from(out.fps);
    let count = ((frames_total as f64 / rate as f64) * fps).ceil().max(1.0) as i64;
    let scale_flags = if out.codec == VideoCodec::Gif { scaling::Flags::BILINEAR | scaling::Flags::ERROR_DIFFUSION } else { scaling::Flags::BILINEAR };
    let mut scaler = scaling::Context::get(Pixel::RGBA, w, h, pixel, w, h, scale_flags).map_err(fail("scaling"))?;
    if yuv {
        set_matrix(&mut scaler, space, false, jpeg_range(pixel));
    }
    let mut rgba = frame::Video::new(Pixel::RGBA, w, h);
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let mut sent_audio = 0usize;
    for i in 0..count {
        let t = i as f64 / fps;
        buf.fill(0);
        picture(t, &mut buf);
        let (stride, row) = (rgba.stride(0), w as usize * 4);
        copy_rows(&buf, row, rgba.data_mut(0), stride, row);
        let mut converted = frame::Video::empty();
        scaler.run(&rgba, &mut converted).map_err(fail("scaling"))?;
        converted.set_pts(Some(i));
        if frame_quality > 0 {
            converted.set_quality(frame_quality as usize);
        }
        venc.send_frame(&converted).map_err(fail("encoding video"))?;
        drain_video(&mut venc, &mut octx)?;
        if let Some((aenc, aindex, aformat)) = audio_out.as_mut() {
            let chunk = match aenc.frame_size() {
                0 => 1024,
                n => n as usize,
            };
            let until = (((i + 1) as f64 / fps) * rate as f64) as usize;
            while sent_audio < frames_total.min(until) {
                let n = chunk.min(frames_total - sent_audio);
                let mut f = frame::Audio::new(*aformat, chunk, ChannelLayout::STEREO);
                f.set_rate(rate);
                let part = &audio[sent_audio * 2..(sent_audio + n) * 2];
                if sound == VideoSound::Pcm {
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
                drain_audio(aenc, &mut octx, *aindex)?;
                sent_audio += n;
            }
        }
        progress((i + 1) as f32 / count as f32);
    }
    venc.send_eof().map_err(fail("encoding video"))?;
    drain_video(&mut venc, &mut octx)?;
    if let Some((aenc, aindex, _)) = audio_out.as_mut() {
        aenc.send_eof().map_err(fail("encoding audio"))?;
        drain_audio(aenc, &mut octx, *aindex)?;
    }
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
        made_out(name, VideoOut { width: 160, height: 90, fps: Rational(25, 1), codec, ..Default::default() })
    }

    fn made_out(name: &str, out: VideoOut) -> std::path::PathBuf {
        let path = daw_core::scratch::path(&format!("daw-video-{name}"));
        let rate = 48_000;
        let audio: Vec<f32> = (0..rate as usize * 3).flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
            [v, v]
        }).collect();
        let w = (out.width.max(2) & !1) as usize;
        write_video(&path, rate, &audio, out, |t, buf| {
            let c = COLOURS[(t as usize).min(2)];
            for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let grain = if x < w / 4 { ((x * 37 + y * 101 + (t * 25.0) as usize * 53) % 97) as u8 } else { 0 };
                px.copy_from_slice(&[c[0].saturating_add(grain), c[1].saturating_add(grain), c[2].saturating_add(grain), 255]);
            }
        }, |_| {})
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        path
    }

    /// Whether the middle of `img`, averaged over a few pixels to see through a GIF's
    /// dithering, is near `c`.
    fn near(img: &Image, c: [u8; 3]) -> bool {
        let mut sum = [0u32; 3];
        let (cx, cy) = (img.width / 2, img.height / 2);
        for y in cy - 4..cy + 4 {
            for x in cx - 4..cx + 4 {
                let at = ((y * img.width + x) * 4) as usize;
                for k in 0..3 {
                    sum[k] += img.rgba[at + k] as u32;
                }
            }
        }
        sum.iter().zip(c).all(|(a, b)| (*a as i32 / 64 - b as i32).abs() < 40)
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

    /// Every codec in each file that holds it, with its pictures and sound read back: Motion
    /// JPEG, FFV1, ProRes and GIF from FFmpeg's own encoders, H.264 from OpenH264 and VP8 and
    /// VP9 from libvpx, with Opus sound in WebM and none in a GIF.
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
                if codec.sound(ext) == VideoSound::None {
                    assert!(decode_audio(&path, 48_000, [0, 1], &|_| {}).is_err(), "a GIF has no sound");
                } else {
                    let d = decode_audio(&path, 48_000, [0, 1], &|_| {}).unwrap();
                    let peak = d.planes[0].iter().fold(0.0f32, |m, v| m.max(v.abs()));
                    assert!((peak - 0.5).abs() < 0.03, "{codec:?} in {ext}: {peak}");
                }
                let _ = std::fs::remove_file(path);
            }
        }
        assert!(!VideoCodec::ProRes.fits("mp4") && !VideoCodec::Ffv1.fits("mp4") && VideoCodec::Mjpeg.fits("mp4"));
        assert_eq!(RENDER_EXTENSIONS.iter().filter(|e| VideoCodec::Vp9.fits(e)).count(), 2, "WebM and MKV");
        let opus = write_video(&daw_core::scratch::path("daw-video-44k.webm"), 44_100, &[0.0; 88_200], VideoOut { width: 16, height: 16, fps: Rational(25, 1), codec: VideoCodec::Vp8, ..Default::default() }, |_, _| {}, |_| {});
        assert!(matches!(opus, Err(MediaError::Unsupported(_))), "Opus sound wants 48 kHz, which the render gives WebM");
        let refused = write_video(&daw_core::scratch::path("daw-video-refused.mp4"), 48_000, &[0.0; 96_000], VideoOut { width: 16, height: 16, fps: Rational(25, 1), codec: VideoCodec::ProRes, ..Default::default() }, |_, _| {}, |_| {});
        assert!(matches!(refused, Err(MediaError::Unsupported(_))));
    }

    /// REAPER's quality factor: finer for H.264 and Motion JPEG as it rises, and their files
    /// grow with it.
    #[test]
    fn the_quality_factor_sets_h264_and_mjpeg_fineness() {
        assert_eq!((h264_qp(100), h264_qp(95), h264_qp(50), h264_qp(0)), (0, 3, 26, 51));
        assert_eq!((mjpeg_qscale(100), mjpeg_qscale(95), mjpeg_qscale(0)), (2, 3, 31));
        for (codec, ext) in [(VideoCodec::H264, "mp4"), (VideoCodec::Mjpeg, "avi")] {
            let size = |q: u8| {
                let path = made_out(&format!("quality-{q}.{ext}"), VideoOut { width: 160, height: 90, fps: Rational(25, 1), codec, quality: Some(q), ..Default::default() });
                let mut f = Frames::open(&path).unwrap();
                assert!(near(&f.at(1.5, (160, 90)).unwrap(), COLOURS[1]), "{codec:?} at {q} %");
                let n = std::fs::metadata(&path).unwrap().len();
                let _ = std::fs::remove_file(path);
                n
            };
            let (fine, coarse) = (size(95), size(20));
            assert!(fine > coarse, "{codec:?}: {fine} at 95 %, {coarse} at 20 %");
        }
    }

    /// REAPER's gamut and colourspace: pictures are converted with the standard's matrix and
    /// tagged with it, so they read back in their own colours, and FFV1 and Motion JPEG store
    /// the pixels the colourspace asks for.
    #[test]
    fn gamut_and_colourspace_reach_the_file() {
        use ff::color::Space;
        for (gamut, space) in [(Gamut::Bt601, Space::SMPTE170M), (Gamut::Bt709, Space::BT709), (Gamut::Bt2020, Space::BT2020NCL)] {
            let path = made_out(&format!("gamut-{gamut:?}.mkv"), VideoOut { width: 160, height: 90, fps: Rational(25, 1), codec: VideoCodec::Ffv1, colourspace: Colourspace::Yuv420, gamut, ..Default::default() });
            let mut f = Frames::open(&path).unwrap();
            assert_eq!((f.decoder.color_space(), f.decoder.format()), (space, Pixel::YUV420P), "{gamut:?}");
            for t in [0.5, 1.5, 2.5] {
                let img = f.at(t, (160, 90)).unwrap();
                let mid = ((45 * 160 + 80) * 4) as usize;
                let got = &img.rgba[mid..mid + 3];
                assert!(got.iter().zip(COLOURS[t as usize]).all(|(a, b)| (*a as i32 - b as i32).abs() < 12), "{gamut:?} at {t}: {got:?}");
            }
            let _ = std::fs::remove_file(path);
        }
        for (codec, colourspace, pixel) in [(VideoCodec::Ffv1, Colourspace::Rgb, Pixel::BGRZ), (VideoCodec::Ffv1, Colourspace::Yuv422, Pixel::YUV422P), (VideoCodec::Ffv1, Colourspace::Auto, Pixel::YUV444P), (VideoCodec::Mjpeg, Colourspace::Yuv422, Pixel::YUVJ422P), (VideoCodec::Mjpeg, Colourspace::Auto, Pixel::YUVJ420P)] {
            let path = made_out(&format!("cs-{codec:?}-{colourspace:?}.mkv"), VideoOut { width: 160, height: 90, fps: Rational(25, 1), codec, colourspace, ..Default::default() });
            let mut f = Frames::open(&path).unwrap();
            assert_eq!(f.decoder.format(), pixel, "{codec:?} as {colourspace:?}");
            assert!(near(&f.at(0.5, (160, 90)).unwrap(), COLOURS[0]), "{codec:?} as {colourspace:?}");
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn quick_filtering_still_scales_the_picture() {
        let path = made("filter.mp4");
        let mut f = Frames::open(&path).unwrap();
        f.smooth = false;
        assert!(near(&f.at(0.5, (100, 100)).unwrap(), COLOURS[0]));
        f.smooth = true;
        assert!(near(&f.at(0.6, (100, 100)).unwrap(), COLOURS[0]));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn pictures_fit_inside_at_even_sizes() {
        assert_eq!(fit(16.0 / 9.0, (1920, 1920)), (1920, 1080));
        assert_eq!(fit(16.0 / 9.0, (100, 1000)), (100, 56));
        assert_eq!(fit(1.0, (301, 200)), (200, 200));
    }
}
