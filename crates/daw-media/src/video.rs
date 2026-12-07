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
    /// The container seeks by guessing a time's place in the file (FFmpeg's discontinuous
    /// timestamp formats, MPEG program and transport streams).
    guessed: bool,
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
        // SAFETY: reading the flags of the open context's demuxer.
        let guessed = unsafe { (*(*input.as_ptr()).iformat).flags } & ff::ffi::AVFMT_TS_DISCONT != 0;
        Ok(Frames { input, stream: index, time_base, start, decoder, scaler: None, shown: None, next: None, ended: false, guessed, smooth: true, info })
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

    fn seek_to(&mut self, secs: Option<f64>) {
        match secs {
            Some(secs) => {
                let ts = ((secs + self.start) * ff::ffi::AV_TIME_BASE as f64) as i64;
                let _ = self.input.seek(ts, ..ts);
            }
            // SAFETY: rewinding the open context to its first byte.
            None => unsafe {
                ff::ffi::av_seek_frame(self.input.as_mut_ptr(), -1, 0, ff::ffi::AVSEEK_FLAG_BYTE);
            },
        }
        self.decoder.flush();
        self.shown = None;
        self.next = None;
        self.ended = false;
    }

    /// Seek to the keyframe at or before `secs`. MPEG program and transport streams, which seek
    /// by guessing where in the file a time is, can land past it (or past the end), so for them
    /// it steps further back until the first frame is no later, rewinding to the start at worst.
    fn seek(&mut self, secs: f64) {
        if !self.guessed {
            return self.seek_to(Some(secs));
        }
        let mut back = 0.0;
        loop {
            self.seek_to((back < 32.0 && secs - back > 0.0 || back == 0.0).then_some(secs - back));
            let first = self.pull();
            let late = first.as_ref().is_none_or(|(t, _)| *t > secs + 1e-3);
            self.next = first;
            if !late || back >= 32.0 || secs - back <= 0.0 && back > 0.0 {
                return;
            }
            back = if back == 0.0 { 1.0 } else { back * 2.0 };
        }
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
pub const RENDER_EXTENSIONS: [&str; 9] = ["mp4", "mov", "mkv", "avi", "webm", "mpg", "ts", "flv", "gif"];

/// How a render is written as video.
pub struct VideoOut {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    /// The video's kbit/s; none picks one from the size and frame rate.
    pub kbps: Option<u32>,
    /// REAPER's quality factor, 1 to 100 %, which H.264, AV1 and Motion JPEG encode at instead
    /// of `kbps`.
    pub quality: Option<u8>,
    pub codec: VideoCodec,
    pub colourspace: Colourspace,
    pub gamut: Gamut,
    /// The sound's codec; none, or one the file can't hold, takes the codec's usual one.
    pub audio: Option<VideoSound>,
    /// The sound's kbit/s; none takes the codec's usual rate.
    pub audio_kbps: Option<u32>,
    /// How much wider than tall each pixel is shown.
    pub pixel_aspect: Rational,
    /// A GIF ignores colour changes in this many low bits of each channel.
    pub gif_low_bits: u8,
    /// A GIF leaves pixels less than half opaque transparent.
    pub gif_transparency: bool,
}

impl Default for VideoOut {
    fn default() -> Self {
        VideoOut {
            width: 1920,
            height: 1080,
            fps: Rational(30, 1),
            kbps: None,
            quality: None,
            codec: VideoCodec::H264,
            colourspace: Colourspace::Auto,
            gamut: Gamut::Bt709,
            audio: None,
            audio_kbps: None,
            pixel_aspect: Rational(1, 1),
            gif_low_bits: 0,
            gif_transparency: false,
        }
    }
}

pub use daw_core::video::{Colourspace, Gamut, VideoCodec, VideoSound};

/// The encoder for `codec` and the pixels it takes, stored as `colourspace` says where the
/// codec can be, for pictures `height` tall.
fn video_encoder(c: VideoCodec, colourspace: Colourspace, height: u32) -> Option<(ff::Codec, Pixel)> {
    let by_name = |name: &str| encoder::find_by_name(name);
    Some(match c {
        VideoCodec::H264 => (by_name("libopenh264").or_else(|| encoder::find(codec::Id::H264)).or_else(|| encoder::find(codec::Id::MPEG4))?, Pixel::YUV420P),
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
        VideoCodec::ProRes => (by_name("prores_ks").or_else(|| encoder::find(codec::Id::PRORES))?, Pixel::YUV422P10LE),
        VideoCodec::Vp8 => (by_name("libvpx").or_else(|| encoder::find(codec::Id::VP8))?, Pixel::YUV420P),
        VideoCodec::Vp9 => (by_name("libvpx-vp9").or_else(|| encoder::find(codec::Id::VP9))?, Pixel::YUV420P),
        VideoCodec::Gif => (encoder::find(codec::Id::GIF)?, Pixel::RGB8),
        VideoCodec::Mpeg4 => (by_name("mpeg4")?, Pixel::YUV420P),
        VideoCodec::Dv => (by_name("dvvideo")?, if height == 480 { Pixel::YUV411P } else { Pixel::YUV420P }),
        VideoCodec::Huffyuv => (by_name("huffyuv")?, if colourspace == Colourspace::Rgb { Pixel::RGB24 } else { Pixel::YUV422P }),
        VideoCodec::Mpeg1 => (by_name("mpeg1video")?, Pixel::YUV420P),
        VideoCodec::Mpeg2 => (by_name("mpeg2video")?, Pixel::YUV420P),
        VideoCodec::Flv1 => (by_name("flv")?, Pixel::YUV420P),
        VideoCodec::Av1 => (by_name("libsvtav1").or_else(|| by_name("libaom-av1"))?, Pixel::YUV420P),
    })
}

/// Whether this build has an encoder for `codec`.
pub fn writes(codec: VideoCodec) -> bool {
    init();
    video_encoder(codec, Colourspace::Auto, 576).is_some()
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

/// SVT-AV1's constant rate factor for REAPER's quality factor: 100 % the finest (1), 0 % the
/// coarsest (63).
pub fn av1_crf(quality: u8) -> i32 {
    1 + ((100 - quality.min(100) as i32) * 62 + 50) / 100
}

/// The Motion JPEG quantiser scale for REAPER's quality factor: 100 % the finest (2), 0 % the
/// coarsest (31).
pub fn mjpeg_qscale(quality: u8) -> i32 {
    2 + ((100 - quality.min(100) as i32) * 29 + 50) / 100
}

/// The rate `sound` is written at for audio at `rate`: Opus only at 48 kHz; MP3, MP2 and AC3
/// at 32, 44.1 or 48 kHz; AAC at 96 kHz at most. Others move to 44.1 kHz from rates of its
/// family, otherwise 48 kHz.
fn sound_rate(sound: VideoSound, rate: u32) -> u32 {
    let near = if rate.is_multiple_of(11_025) { 44_100 } else { 48_000 };
    match sound {
        VideoSound::Opus => 48_000,
        VideoSound::Mp3 | VideoSound::Mp2 | VideoSound::Ac3 if ![32_000, 44_100, 48_000].contains(&rate) => near,
        VideoSound::Aac if rate > 96_000 => near,
        _ => rate,
    }
}

/// The bit rate in `table` nearest `kbps`.
fn nearest(kbps: u32, table: &[u32]) -> u32 {
    table.iter().copied().min_by_key(|t| t.abs_diff(kbps)).unwrap_or(kbps)
}

/// Where each frame of an MPEG audio Layer III stream starts and how long it is, and the
/// samples a frame holds.
fn mp3_frames(data: &[u8]) -> (Vec<(usize, usize)>, usize) {
    const MPEG1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const MPEG2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let (mut frames, mut per, mut at) = (Vec::new(), 1152, 0);
    while let Some(head) = data.get(at..at + 4) {
        let h = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let (version, layer, bits, rate, pad) = (h >> 19 & 3, h >> 17 & 3, (h >> 12 & 15) as usize, (h >> 10 & 3) as usize, h >> 9 & 1);
        if h >> 21 != 0x7FF || layer != 1 || version == 1 || bits == 0 || bits == 15 || rate == 3 {
            at += 1;
            continue;
        }
        let hz = [44_100, 48_000, 32_000][rate] >> [2, 0, 1, 0][version as usize];
        let (kbps, scale) = if version == 3 { (MPEG1[bits], 144) } else { (MPEG2[bits], 72) };
        per = if version == 3 { 1152 } else { 576 };
        let len = (scale * kbps * 1000 / hz + pad) as usize;
        frames.push((at, len.min(data.len() - at)));
        at += len.max(1);
    }
    (frames, per)
}

/// Keep `prev`'s pixel wherever `buf` changes it only in each channel's low `bits`, as REAPER's
/// GIF does, and remember what's kept.
fn steady(buf: &mut [u8], prev: &mut Vec<u8>, bits: u8) {
    if prev.len() != buf.len() {
        prev.clear();
        prev.extend_from_slice(buf);
        return;
    }
    let mask = 0xFFu8 << bits.min(7);
    for (b, p) in buf.as_chunks_mut::<4>().0.iter_mut().zip(prev.as_chunks_mut::<4>().0.iter_mut()) {
        if (0..3).all(|k| (b[k] ^ p[k]) & mask == 0) && (b[3] >= 128) == (p[3] >= 128) {
            *b = *p;
        } else {
            *p = *b;
        }
    }
}

/// `indices` (RGB 3:3:2) as a paletted picture whose pixels `rgba` leaves less than half opaque
/// are transparent: the least used colour gives up its slot, its pixels moving to the nearest
/// blue.
fn transparent(indices: &frame::Video, rgba: &[u8], w: usize, h: usize) -> frame::Video {
    let mut out = frame::Video::new(Pixel::PAL8, w as u32, h as u32);
    let (src, src_stride) = (indices.data(0), indices.stride(0));
    let mut count = [0u32; 256];
    for y in 0..h {
        for &i in &src[y * src_stride..][..w] {
            count[i as usize] += 1;
        }
    }
    let t = (0..256).min_by_key(|&i| count[i]).unwrap_or(0) as u8;
    let stride = out.stride(0);
    let dst = out.data_mut(0);
    for y in 0..h {
        for x in 0..w {
            let i = src[y * src_stride + x];
            dst[y * stride + x] = if rgba[(y * w + x) * 4 + 3] < 128 { t } else if i == t { t ^ 1 } else { i };
        }
    }
    // SAFETY: a paletted frame's second plane is its 256 entry palette.
    let palette = unsafe { std::slice::from_raw_parts_mut((*out.as_mut_ptr()).data[1], 1024) };
    for (i, p) in palette.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let alpha = if i == t as usize { 0 } else { 255 };
        *p = u32::from_be_bytes([alpha, (i >> 5) as u8 * 36, (i >> 2 & 7) as u8 * 36, (i & 3) as u8 * 85]).to_ne_bytes();
    }
    out
}

/// Fill `f` with `part` (interleaved stereo), in whichever sample format it holds, silence
/// after it.
fn fill(f: &mut frame::Audio, part: &[f32]) {
    let clip = |v: &f32| v.clamp(-1.0, 1.0) as f64;
    match f.format() {
        Sample::I16(sample::Type::Packed) => {
            let bytes = f.data_mut(0);
            bytes.fill(0);
            for (d, v) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(part) {
                *d = ((clip(v) * 32_767.0).round() as i16).to_le_bytes();
            }
        }
        Sample::I32(sample::Type::Packed) => {
            let bytes = f.data_mut(0);
            bytes.fill(0);
            for (d, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(part) {
                *d = ((clip(v) * 2_147_483_647.0) as i32).to_le_bytes();
            }
        }
        Sample::F32(sample::Type::Packed) => {
            let bytes = f.data_mut(0);
            bytes.fill(0);
            for (d, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(part) {
                *d = v.to_le_bytes();
            }
        }
        _ => {
            for c in 0..2 {
                let plane = f.plane_mut::<f32>(c);
                plane.fill(0.0);
                for (d, s) in plane.iter_mut().zip(part.as_chunks::<2>().0) {
                    *d = s[c];
                }
            }
        }
    }
}

/// How a video file's sound is written: by one of FFmpeg's encoders, or as the frames of an
/// MP3 stream LAME made.
enum SoundOut {
    Encoder(encoder::Audio, Sample),
    Mp3 { data: Vec<u8>, frames: Vec<(usize, usize)>, per: usize, next: usize },
}

/// Add `sound` (at `rate`, `kbps`) to `octx` as a stream, for `audio` (interleaved stereo).
fn add_sound(octx: &mut ff::format::context::Output, sound: VideoSound, rate: u32, kbps: Option<u32>, audio: &[f32], global: bool) -> Result<(SoundOut, usize), MediaError> {
    let kbps = kbps.unwrap_or(sound.default_kbps());
    if sound == VideoSound::Mp3 {
        let data = crate::lossy::mp3_stream(rate, audio, kbps)?;
        let (frames, per) = mp3_frames(&data);
        // SAFETY: a new stream of the open output, whose parameters are set before the header
        // is written.
        let index = unsafe {
            let st = ff::ffi::avformat_new_stream(octx.as_mut_ptr(), std::ptr::null());
            if st.is_null() {
                return Err(MediaError::Decode("audio stream".into()));
            }
            let par = &mut *(*st).codecpar;
            par.codec_type = ff::ffi::AVMediaType::AVMEDIA_TYPE_AUDIO;
            par.codec_id = ff::ffi::AVCodecID::AV_CODEC_ID_MP3;
            par.sample_rate = rate as i32;
            ff::ffi::av_channel_layout_default(&mut par.ch_layout, 2);
            par.bit_rate = kbps as i64 * 1000;
            par.frame_size = per as i32;
            (*st).time_base = ff::ffi::AVRational { num: 1, den: rate as i32 };
            (*st).index as usize
        };
        return Ok((SoundOut::Mp3 { data, frames, per, next: 0 }, index));
    }
    let planar = Sample::F32(sample::Type::Planar);
    let (id, format, bit_rate) = match sound {
        VideoSound::Pcm16 => (codec::Id::PCM_S16LE, Sample::I16(sample::Type::Packed), rate as usize * 32),
        VideoSound::Pcm => (codec::Id::PCM_S24LE, Sample::I32(sample::Type::Packed), rate as usize * 48),
        VideoSound::Float => (codec::Id::PCM_F32LE, Sample::F32(sample::Type::Packed), rate as usize * 64),
        VideoSound::Opus => (codec::Id::OPUS, planar, kbps as usize * 1000),
        VideoSound::Vorbis => (codec::Id::VORBIS, planar, kbps as usize * 1000),
        VideoSound::Mp2 => (codec::Id::MP2, Sample::I16(sample::Type::Packed), nearest(kbps, &[32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384]) as usize * 1000),
        VideoSound::Ac3 => (codec::Id::AC3, planar, nearest(kbps, &[32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640]) as usize * 1000),
        _ => (codec::Id::AAC, planar, kbps as usize * 1000),
    };
    let acodec = encoder::find(id).ok_or_else(|| MediaError::Unsupported(format!("no {} encoder", sound.label())))?;
    let mut aenc = codec::context::Context::new_with_codec(acodec).encoder().audio().map_err(fail("audio encoder"))?;
    aenc.set_rate(rate as i32);
    aenc.set_channel_layout(ChannelLayout::STEREO);
    aenc.set_format(format);
    aenc.set_bit_rate(bit_rate);
    aenc.set_time_base(Rational(1, rate as i32));
    if global {
        aenc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    if matches!(sound, VideoSound::Opus | VideoSound::Vorbis) {
        // SAFETY: setting a field of the unopened context. FFmpeg's own Opus and Vorbis
        // encoders are marked experimental.
        unsafe { (*aenc.as_mut_ptr()).strict_std_compliance = ff::ffi::FF_COMPLIANCE_EXPERIMENTAL };
    }
    let aenc = aenc.open_as(acodec).map_err(fail("audio encoder"))?;
    let mut ast = octx.add_stream(acodec).map_err(fail("audio stream"))?;
    ast.set_parameters(&aenc);
    ast.set_time_base(Rational(1, rate as i32));
    Ok((SoundOut::Encoder(aenc, format), ast.index()))
}

/// Write `audio` (interleaved stereo at `rate`) with pictures from `picture`, which gets each
/// frame's time and fills an RGBA buffer `width` × `height`, to a video file in `out`'s codec,
/// with the sound `out` asks for when the file holds it, otherwise the one
/// [`VideoCodec::sound`] says, resampled to a rate it takes.
pub fn write_video(path: &Path, rate: u32, audio: &[f32], out: VideoOut, mut picture: impl FnMut(f64, &mut [u8]), mut progress: impl FnMut(f32)) -> Result<(), MediaError> {
    init();
    let (w, h) = (out.width.max(2) & !1, out.height.max(2) & !1);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !out.codec.fits(&ext) {
        return Err(MediaError::Unsupported(format!("{} can't go in a .{ext} file", out.codec.label())));
    }
    if out.codec == VideoCodec::Dv && !matches!((w, h, out.fps.numerator(), out.fps.denominator()), (720, 576, 25, 1) | (720, 480, 30000, 1001)) {
        return Err(MediaError::Unsupported("DV is 720 × 576 at 25 fps or 720 × 480 at 29.97".into()));
    }
    let sound = out.audio.filter(|a| a.fits(&ext)).unwrap_or_else(|| out.codec.sound(&ext));
    let srate = sound_rate(sound, rate);
    let resampled = if srate != rate && sound != VideoSound::None { Some(crate::resample_stereo(audio, rate, srate)?) } else { None };
    let audio = resampled.as_deref().unwrap_or(audio);
    let mut octx = ff::format::output(path).map_err(fail("can't write that kind of file"))?;
    let global = octx.format().flags().contains(ff::format::Flags::GLOBAL_HEADER);

    let gif_alpha = out.codec == VideoCodec::Gif && out.gif_transparency;
    let (vcodec, scaled) = video_encoder(out.codec, out.colourspace, h).ok_or_else(|| MediaError::Unsupported(format!("no {} encoder in this build", out.codec.label())))?;
    let pixel = if gif_alpha { Pixel::PAL8 } else { scaled };
    let frame_tb = Rational(out.fps.denominator(), out.fps.numerator());
    let mut venc = codec::context::Context::new_with_codec(vcodec).encoder().video().map_err(fail("video encoder"))?;
    venc.set_width(w);
    venc.set_height(h);
    venc.set_format(pixel);
    venc.set_time_base(frame_tb);
    venc.set_frame_rate(Some(out.fps));
    venc.set_aspect_ratio(out.pixel_aspect);
    let quality = out.quality.filter(|_| out.codec.takes_quality());
    let auto_rate = (w as f64 * h as f64 * f64::from(out.fps) * 0.12) as usize;
    venc.set_bit_rate(match (out.codec, quality) {
        (VideoCodec::Av1, Some(_)) => 0,
        _ => out.kbps.map_or(auto_rate, |k| k as usize * 1000),
    });
    venc.set_gop(f64::from(out.fps).round().max(1.0) as u32 * 2);
    let yuv = is_yuv(scaled);
    let (space, primaries, trc) = colour_tags(out.gamut);
    if yuv {
        venc.set_colorspace(space);
        venc.set_color_primaries(primaries);
        venc.set_color_transfer_characteristic(trc);
        venc.set_color_range(if jpeg_range(scaled) { ff::color::Range::JPEG } else { ff::color::Range::MPEG });
    }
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
        VideoCodec::Av1 => {
            options.set("preset", "8");
            if let Some(q) = quality {
                options.set("crf", &av1_crf(q).to_string());
            }
        }
        _ => {}
    }
    let mut venc = venc.open_as_with(vcodec, options).map_err(fail("video encoder"))?;
    let mut vst = octx.add_stream(vcodec).map_err(fail("video stream"))?;
    vst.set_parameters(&venc);
    vst.set_time_base(frame_tb);
    // SAFETY: a field of the stream just added, before the header is written.
    unsafe { (*vst.as_mut_ptr()).sample_aspect_ratio = out.pixel_aspect.into() };
    let vindex = vst.index();

    let mut audio_out = match sound {
        VideoSound::None => None,
        sound => Some(add_sound(&mut octx, sound, srate, out.audio_kbps, audio, global)?),
    };

    octx.write_header().map_err(fail("writing"))?;
    let vtb = octx.stream(vindex).map(|s| s.time_base()).unwrap_or(frame_tb);
    let atb = audio_out.as_ref().and_then(|(_, i)| octx.stream(*i)).map(|s| s.time_base()).unwrap_or(Rational(1, srate as i32));
    let sample_tb = Rational(1, srate as i32);

    let drain_video = |enc: &mut encoder::Video, octx: &mut ff::format::context::Output| drain(enc, octx, vindex, (frame_tb, vtb), "writing video");
    let drain_audio = |enc: &mut encoder::Audio, octx: &mut ff::format::context::Output, index: usize| drain(enc, octx, index, (sample_tb, atb), "writing audio");

    let frames_total = audio.len() / 2;
    let fps = f64::from(out.fps);
    let count = ((frames_total as f64 / srate as f64) * fps).ceil().max(1.0) as i64;
    let scale_flags = if out.codec == VideoCodec::Gif { scaling::Flags::BILINEAR | scaling::Flags::ERROR_DIFFUSION } else { scaling::Flags::BILINEAR };
    let mut scaler = scaling::Context::get(Pixel::RGBA, w, h, scaled, w, h, scale_flags).map_err(fail("scaling"))?;
    if yuv {
        set_matrix(&mut scaler, space, false, jpeg_range(scaled));
    }
    let mut rgba = frame::Video::new(Pixel::RGBA, w, h);
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let mut kept = Vec::new();
    let low_bits = if out.codec == VideoCodec::Gif { out.gif_low_bits.min(7) } else { 0 };
    let mut sent_audio = 0usize;
    for i in 0..count {
        let t = i as f64 / fps;
        buf.fill(0);
        picture(t, &mut buf);
        if low_bits > 0 {
            steady(&mut buf, &mut kept, low_bits);
        }
        let (stride, row) = (rgba.stride(0), w as usize * 4);
        copy_rows(&buf, row, rgba.data_mut(0), stride, row);
        let mut converted = frame::Video::empty();
        if out.codec == VideoCodec::Gif && i > 0 {
            // Error diffusion carries on from the last frame, so a picture that hasn't changed
            // would dither differently and be written again: each frame starts afresh.
            scaler = scaling::Context::get(Pixel::RGBA, w, h, scaled, w, h, scale_flags).map_err(fail("scaling"))?;
        }
        scaler.run(&rgba, &mut converted).map_err(fail("scaling"))?;
        if gif_alpha {
            converted = transparent(&converted, &buf, w as usize, h as usize);
        }
        converted.set_pts(Some(i));
        if frame_quality > 0 {
            converted.set_quality(frame_quality as usize);
        }
        venc.send_frame(&converted).map_err(fail("encoding video"))?;
        drain_video(&mut venc, &mut octx)?;
        let until = frames_total.min((((i + 1) as f64 / fps) * srate as f64) as usize);
        match audio_out.as_mut() {
            Some((SoundOut::Encoder(aenc, aformat), aindex)) => {
                let chunk = match aenc.frame_size() {
                    0 => 1024,
                    n => n as usize,
                };
                while sent_audio < until {
                    let n = chunk.min(frames_total - sent_audio);
                    let mut f = frame::Audio::new(*aformat, chunk, ChannelLayout::STEREO);
                    f.set_rate(srate);
                    fill(&mut f, &audio[sent_audio * 2..(sent_audio + n) * 2]);
                    f.set_pts(Some(sent_audio as i64));
                    aenc.send_frame(&f).map_err(fail("encoding audio"))?;
                    drain_audio(aenc, &mut octx, *aindex)?;
                    sent_audio += n;
                }
            }
            Some((SoundOut::Mp3 { data, frames, per, next }, aindex)) => {
                let last = i + 1 == count;
                while let Some(&(at, len)) = frames.get(*next).filter(|_| last || *next * *per < until) {
                    let mut p = ff::Packet::copy(&data[at..at + len]);
                    let pts = (*next * *per) as i64;
                    p.set_pts(Some(pts));
                    p.set_dts(Some(pts));
                    p.set_duration(*per as i64);
                    p.set_stream(*aindex);
                    p.rescale_ts(sample_tb, atb);
                    p.write_interleaved(&mut octx).map_err(fail("writing audio"))?;
                    *next += 1;
                }
            }
            None => {}
        }
        progress((i + 1) as f32 / count as f32);
    }
    venc.send_eof().map_err(fail("encoding video"))?;
    drain_video(&mut venc, &mut octx)?;
    if let Some((SoundOut::Encoder(aenc, _), aindex)) = audio_out.as_mut() {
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
        let w = (out.width.max(2) & !1) as usize;
        made_pic(name, out, |t, buf| {
            let c = COLOURS[(t as usize).min(2)];
            for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let grain = if x < w / 4 { ((x * 37 + y * 101 + (t * 25.0) as usize * 53) % 97) as u8 } else { 0 };
                px.copy_from_slice(&[c[0].saturating_add(grain), c[1].saturating_add(grain), c[2].saturating_add(grain), 255]);
            }
        })
    }

    /// Three seconds of a 440 Hz tone at half scale, with pictures from `picture`.
    fn made_pic(name: &str, out: VideoOut, picture: impl FnMut(f64, &mut [u8])) -> std::path::PathBuf {
        let path = daw_core::scratch::path(&format!("daw-video-{name}"));
        write_video(&path, 48_000, &tone(48_000), out, picture, |_| {}).unwrap_or_else(|e| panic!("{name}: {e}"));
        path
    }

    fn tone(rate: u32) -> Vec<f32> {
        (0..rate as usize * 3)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
                [v, v]
            })
            .collect()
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

    /// The loudest sample of a file's sound and how long it is, in seconds.
    fn heard(path: &Path) -> (f32, f64) {
        let d = decode_audio(path, 48_000, [0, 1], &|_| {}).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        (d.planes[0].iter().fold(0.0f32, |m, v| m.max(v.abs())), d.planes[0].len() as f64 / 48_000.0)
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
    /// JPEG, FFV1, ProRes, GIF, MPEG-4, DV, Huffyuv, MPEG-1, MPEG-2 and FLV1 from FFmpeg's own
    /// encoders, H.264 from OpenH264, VP8 and VP9 from libvpx and AV1 from SVT-AV1, each with
    /// its usual sound (MP3 from LAME in MPEG-1 and FLV files) and none in a GIF.
    #[test]
    fn each_codec_writes_and_reads_back_in_the_files_that_hold_it() {
        for codec in VideoCodec::ALL {
            if !writes(codec) {
                assert!(cfg!(not(windows)), "the Windows build has every encoder, {codec:?} among them");
                continue;
            }
            for ext in RENDER_EXTENSIONS.iter().filter(|e| codec.fits(e)) {
                let dv = codec == VideoCodec::Dv;
                let out = VideoOut { width: if dv { 720 } else { 160 }, height: if dv { 576 } else { 90 }, fps: Rational(25, 1), codec, ..Default::default() };
                let path = made_out(&format!("codec-{codec:?}.{ext}"), out);
                let mut f = Frames::open(&path).unwrap_or_else(|e| panic!("{codec:?} in {ext}: {e}"));
                let shown = if dv { (768, 576) } else { (160, 90) };
                assert_eq!((f.info.width, f.info.height), shown, "{codec:?} in {ext}");
                for t in [0.5, 1.5, 2.5, 0.3] {
                    assert!(near(&f.at(t, (80, 80)).unwrap(), COLOURS[t as usize]), "{codec:?} in {ext} at {t}");
                }
                if codec.sound(ext) == VideoSound::None {
                    assert!(decode_audio(&path, 48_000, [0, 1], &|_| {}).is_err(), "a GIF has no sound");
                } else {
                    let (peak, secs) = heard(&path);
                    assert!((peak - 0.5).abs() < 0.04, "{codec:?} in {ext}: {peak}");
                    assert!((secs - 3.0).abs() < 0.1, "{codec:?} in {ext}: {secs} s");
                }
                let _ = std::fs::remove_file(path);
            }
        }
        assert!(!VideoCodec::ProRes.fits("mp4") && !VideoCodec::Ffv1.fits("mp4") && VideoCodec::Mjpeg.fits("mp4"));
        assert_eq!(RENDER_EXTENSIONS.iter().filter(|e| VideoCodec::Vp9.fits(e)).count(), 2, "WebM and MKV");
        let refused = write_video(&daw_core::scratch::path("daw-video-refused.mp4"), 48_000, &[0.0; 96_000], VideoOut { width: 16, height: 16, fps: Rational(25, 1), codec: VideoCodec::ProRes, ..Default::default() }, |_, _| {}, |_| {});
        assert!(matches!(refused, Err(MediaError::Unsupported(_))));
        let dv = write_video(&daw_core::scratch::path("daw-video-dv.avi"), 48_000, &[0.0; 96_000], VideoOut { width: 640, height: 360, fps: Rational(25, 1), codec: VideoCodec::Dv, ..Default::default() }, |_, _| {}, |_| {});
        assert!(matches!(dv, Err(MediaError::Unsupported(_))), "DV is standard definition only");
    }

    /// Every sound REAPER's lists offer in each file, read back, resampled to a rate it takes:
    /// Opus only at 48 kHz, MP2 and AC3 at 48 kHz at most.
    #[test]
    fn each_sound_writes_and_reads_back_in_the_files_that_hold_it() {
        for ext in RENDER_EXTENSIONS.iter().filter(|e| **e != "gif") {
            let codec = VideoCodec::first_for(ext);
            for sound in VideoSound::ALL.into_iter().filter(|s| s.fits(ext)) {
                let path = made_out(&format!("sound-{sound:?}.{ext}"), VideoOut { width: 64, height: 36, fps: Rational(25, 1), codec, audio: Some(sound), ..Default::default() });
                if sound == VideoSound::None {
                    assert!(decode_audio(&path, 48_000, [0, 1], &|_| {}).is_err(), "{ext} without sound");
                    assert!(Frames::open(&path).is_ok(), "{ext} without sound still has its pictures");
                } else {
                    let (peak, secs) = heard(&path);
                    assert!((peak - 0.5).abs() < 0.05, "{sound:?} in {ext}: {peak}");
                    assert!((secs - 3.0).abs() < 0.1, "{sound:?} in {ext}: {secs} s");
                }
                let _ = std::fs::remove_file(path);
            }
        }
        for (sound, ext) in [(VideoSound::Opus, "webm"), (VideoSound::Mp2, "mpg"), (VideoSound::Ac3, "avi"), (VideoSound::Mp3, "mkv")] {
            let path = daw_core::scratch::path(&format!("daw-video-96k-{sound:?}.{ext}"));
            let out = VideoOut { width: 64, height: 36, fps: Rational(25, 1), codec: VideoCodec::first_for(ext), audio: Some(sound), audio_kbps: Some(300), ..Default::default() };
            write_video(&path, 96_000, &tone(96_000), out, |_, _| {}, |_| {}).unwrap_or_else(|e| panic!("{sound:?} at 96 kHz: {e}"));
            let d = decode_audio(&path, 48_000, [0, 1], &|_| {}).unwrap();
            assert_eq!(d.source_rate, 48_000, "{sound:?} from 96 kHz");
            let _ = std::fs::remove_file(path);
        }
    }

    /// REAPER's quality factor: finer for H.264, AV1 and Motion JPEG as it rises, and their
    /// files grow with it.
    #[test]
    fn the_quality_factor_sets_h264_av1_and_mjpeg_fineness() {
        assert_eq!((h264_qp(100), h264_qp(95), h264_qp(50), h264_qp(0)), (0, 3, 26, 51));
        assert_eq!((mjpeg_qscale(100), mjpeg_qscale(95), mjpeg_qscale(0)), (2, 3, 31));
        assert_eq!((av1_crf(100), av1_crf(50), av1_crf(0)), (1, 32, 63));
        for (codec, ext) in [(VideoCodec::H264, "mp4"), (VideoCodec::Mjpeg, "avi"), (VideoCodec::Av1, "mkv")] {
            if !writes(codec) {
                continue;
            }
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

    /// DV's pixels are shown wider or narrower than square, as the picture asks.
    #[test]
    fn dv_shows_its_pixels_at_their_aspect() {
        for (fps, size, aspect, shown) in [(Rational(25, 1), (720, 576), Rational(64, 45), (1024, 576)), (Rational(30000, 1001), (720, 480), Rational(8, 9), (640, 480))] {
            let path = made_out(&format!("dv-{}.mov", size.1), VideoOut { width: size.0, height: size.1, fps, codec: VideoCodec::Dv, pixel_aspect: aspect, ..Default::default() });
            let f = Frames::open(&path).unwrap();
            assert_eq!((f.info.width, f.info.height), shown, "{aspect:?}");
            let _ = std::fs::remove_file(path);
        }
    }

    /// REAPER's GIF options: transparency leaves what no picture covers see-through from frame
    /// to frame, and ignoring low bits of colour keeps frames that only flicker in them from
    /// being written again.
    #[test]
    fn gif_transparency_and_low_bits() {
        let out = || VideoOut { width: 64, height: 36, fps: Rational(10, 1), codec: VideoCodec::Gif, ..Default::default() };
        let half = |t: f64, buf: &mut [u8]| {
            let c = COLOURS[(t as usize).min(2)];
            for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if i % 64 >= 32 {
                    *px = [c[0], c[1], c[2], 255];
                }
            }
        };
        let path = made_pic("clear.gif", VideoOut { gif_transparency: true, ..out() }, half);
        let mut f = Frames::open(&path).unwrap();
        for t in [0.5, 1.5, 2.5] {
            let img = f.at(t, (64, 36)).unwrap();
            let at = |x: usize, y: usize| &img.rgba[(y * 64 + x) * 4..][..4];
            assert!((0..36).all(|y| (0..32).all(|x| at(x, y)[3] == 0)), "uncovered at {t}");
            assert!((0..36).all(|y| (32..64).all(|x| at(x, y)[3] == 255)), "covered at {t}");
            let mut sum = [0u32; 3];
            for y in 10..26 {
                for x in 40..56 {
                    (0..3).for_each(|k| sum[k] += at(x, y)[k] as u32);
                }
            }
            let c = COLOURS[t as usize];
            assert!(sum.iter().zip(c).all(|(a, b)| (*a as i32 / 256 - b as i32).abs() < 40), "{t}: {sum:?}");
        }
        let _ = std::fs::remove_file(path);
        let path = made_pic("opaque.gif", out(), half);
        assert_eq!(Frames::open(&path).unwrap().at(0.5, (64, 36)).unwrap().rgba[18 * 64 * 4 + 35], 255, "without transparency everything is opaque");
        let _ = std::fs::remove_file(path);
        let flicker = |t: f64, buf: &mut [u8]| {
            let n = (t * 10.0).round() as usize;
            for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let v = ((i * 7 + n * 3) % 8) as u8;
                *px = [192 + v, 64 + v, 128 + v, 255];
            }
        };
        let size = |bits: u8| {
            let path = made_pic(&format!("bits-{bits}.gif"), VideoOut { gif_low_bits: bits, ..out() }, flicker);
            let n = std::fs::metadata(&path).unwrap().len();
            let _ = std::fs::remove_file(path);
            n
        };
        let (all, steady) = (size(0), size(3));
        assert!(steady * 2 < all, "{steady} bytes ignoring 3 low bits, {all} keeping them");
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
