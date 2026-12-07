//! Video settings as REAPER 7.86 has them: the project's preferred video size and how pictures
//! are resized to it (Project Settings > Video, `VIDEO_CONFIG`), and the size, frame rate and
//! aspect handling a render writes (the video format's settings in `RENDER_CFG`).

use serde::{Deserialize, Serialize};

/// The project's video settings, shared with everyone in a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectVideo {
    /// The preferred video size, width then height; none leaves it unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(u32, u32)>,
    /// Pictures on higher tracks cover those below them, as REAPER's default "items in lower
    /// numbered tracks replace higher"; off, lower tracks cover higher ones.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub top_covers: bool,
    /// Resize every picture to the preferred size before it's shown or rendered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resize_sources: bool,
    /// Resize what's shown or rendered to the preferred size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resize_output: bool,
    /// Keep the aspect ratio when resizing to the preferred size, with black bars; off
    /// stretches.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub letterbox: bool,
    /// Scale pictures with smooth (bicubic) filtering, as REAPER's "Use high quality filtering
    /// when resizing"; off scales with quick bilinear filtering.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub smooth: bool,
    /// Hide the pictures of tracks another track's solo silences, as REAPER's "Video is
    /// affected by the solo state of other tracks"; off, solo leaves the picture alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_hides: bool,
    /// Hide the pictures of tracks inside a muted folder, as REAPER's "Video is affected by
    /// muted parent tracks"; off, only a track's own mute hides its pictures.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted_parents_hide: bool,
    /// The pixels a render's FFV1 and Motion JPEG pictures are stored as, as REAPER's video
    /// colourspace.
    #[serde(default, skip_serializing_if = "Colourspace::is_auto")]
    pub colourspace: Colourspace,
    /// The colour standard a render converts its pictures with and tags them as.
    #[serde(default, skip_serializing_if = "Gamut::is_709")]
    pub gamut: Gamut,
}

/// How a render stores its pictures' colours, as REAPER's video colourspace setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Colourspace {
    /// Each codec's best: full colour for FFV1, 4:2:0 for Motion JPEG.
    #[default]
    Auto,
    /// 4:2:0, REAPER's I420/YV12.
    Yuv420,
    /// 4:2:2, REAPER's YUY2.
    Yuv422,
    /// RGB for FFV1, full colour YUV for Motion JPEG.
    Rgb,
}

impl Colourspace {
    pub const ALL: [Colourspace; 4] = [Colourspace::Auto, Colourspace::Yuv420, Colourspace::Yuv422, Colourspace::Rgb];

    fn is_auto(&self) -> bool {
        *self == Colourspace::Auto
    }

    pub fn label(self) -> &'static str {
        match self {
            Colourspace::Auto => "Auto",
            Colourspace::Yuv420 => "I420/YV12",
            Colourspace::Yuv422 => "YUY2",
            Colourspace::Rgb => "RGB",
        }
    }
}

/// The colour standard of a render's pictures, as REAPER's gamut setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Gamut {
    /// BT.601, standard definition.
    Bt601,
    /// BT.709, high definition: REAPER's default.
    #[default]
    Bt709,
    /// BT.2020, ultra high definition.
    Bt2020,
}

impl Gamut {
    pub const ALL: [Gamut; 3] = [Gamut::Bt601, Gamut::Bt709, Gamut::Bt2020];

    fn is_709(&self) -> bool {
        *self == Gamut::Bt709
    }

    pub fn label(self) -> &'static str {
        match self {
            Gamut::Bt601 => "BT.601 (SDTV)",
            Gamut::Bt709 => "BT.709 (HDTV)",
            Gamut::Bt2020 => "BT.2020 (UHDTV)",
        }
    }
}

impl Default for ProjectVideo {
    fn default() -> Self {
        ProjectVideo {
            size: None,
            top_covers: true,
            resize_sources: false,
            resize_output: false,
            letterbox: true,
            smooth: true,
            solo_hides: false,
            muted_parents_hide: false,
            colourspace: Colourspace::Auto,
            gamut: Gamut::Bt709,
        }
    }
}

impl ProjectVideo {
    /// From `VIDEO_CONFIG`'s width, height and flags, as REAPER 7.86 saves them: the low two
    /// bits the colourspace (auto, I420/YV12, YUY2, RGB), 0x100 lower numbered tracks cover
    /// higher, 0x200 resize sources, 0x400 resize output, 0x800 no high quality filtering,
    /// 0x1000 don't keep the aspect ratio, 0x2000 solo affects video, 0x4000 muted parents
    /// affect video and bits 16 and 17 the gamut (BT.601, BT.709, BT.2020). 0x8000, evaluating
    /// video processor automation at the start of the frame, is dropped: there are no video
    /// processors to automate.
    pub fn from_rpp(width: i64, height: i64, flags: i64) -> Self {
        let size = (width > 0 && height > 0).then(|| (width.min(MAX_SIDE as i64) as u32, height.min(MAX_SIDE as i64) as u32));
        let gamut = match (flags >> 16) & 3 {
            0 => Gamut::Bt601,
            2 => Gamut::Bt2020,
            _ => Gamut::Bt709,
        };
        ProjectVideo {
            size,
            top_covers: flags & 0x100 != 0,
            resize_sources: flags & 0x200 != 0,
            resize_output: flags & 0x400 != 0,
            letterbox: flags & 0x1000 == 0,
            smooth: flags & 0x800 == 0,
            solo_hides: flags & 0x2000 != 0,
            muted_parents_hide: flags & 0x4000 != 0,
            colourspace: Colourspace::ALL[(flags & 3) as usize],
            gamut,
        }
    }

    /// The box a picture is resized into first, when the preferred size is set and something
    /// resizes to it, and whether it keeps its aspect ratio there.
    pub fn resize_box(&self) -> Option<((u32, u32), bool)> {
        self.size.filter(|_| self.resize_sources || self.resize_output).map(|s| (s, self.letterbox))
    }
}

/// The widest or tallest picture a render or the preferred size can be.
pub const MAX_SIDE: u32 = 16_384;

/// How a render writes its pictures, as REAPER's video format settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VideoSpec {
    /// Pixels across. 0 takes it from `height` at 16:9, and 0 for both is 1920 × 1080, as
    /// REAPER does. Odd sizes are rounded up to even. DV ignores it: it's always standard
    /// definition.
    #[serde(default = "width")]
    pub width: u32,
    #[serde(default = "height")]
    pub height: u32,
    /// Frames a second; 29.97, 59.94 and 23.976 are written at their exact 1000/1001 rates.
    /// MPEG-1 and MPEG-2 take the nearest of their standard rates, DV 25 or 29.97.
    #[serde(default = "fps")]
    pub fps: f64,
    /// Fit each picture inside with black bars, as REAPER's "Keep source aspect ratio"; off,
    /// pictures are stretched to fill the frame.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub keep_aspect: bool,
    /// The video's bit rate in kbit/s; none picks one from the size and frame rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbps: Option<u32>,
    /// REAPER's quality factor, 1 to 100 %: H.264, AV1 and Motion JPEG encode at it rather
    /// than at a bit rate (100 the finest). None encodes them at `kbps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
    #[serde(default, skip_serializing_if = "VideoCodec::is_default")]
    pub codec: VideoCodec,
    /// The sound's codec, as REAPER's audio codec; none picks the codec's usual one for the
    /// file ([`VideoCodec::sound`]). One the file can't hold is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<VideoSound>,
    /// The sound's bit rate in kbit/s for AAC, MP3, MP2, AC3 and Opus; none picks the codec's
    /// usual rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_kbps: Option<u32>,
    /// A GIF ignores colour changes in this many of each channel's low bits (0 to 7), keeping
    /// the last frame's pixel, as REAPER's "Ignore changes in low bits of color": smaller
    /// files, coarser motion.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub gif_low_bits: u8,
    /// A GIF leaves what no picture covers transparent, as REAPER's "Encode transparency".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gif_transparency: bool,
}

/// The codec a video render writes its pictures with: FFmpeg's own encoders, OpenH264, libvpx
/// and SVT-AV1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    /// H.264, with AAC sound.
    #[default]
    H264,
    /// Motion JPEG: every frame a picture of its own, quick to cut.
    Mjpeg,
    /// FFV1: lossless.
    Ffv1,
    /// Apple ProRes 422 HQ.
    ProRes,
    /// VP8, with Opus sound.
    Vp8,
    /// VP9, with Opus sound.
    Vp9,
    /// An animated GIF, without sound.
    Gif,
    /// MPEG-4 Part 2, the format REAPER's XviD writes.
    Mpeg4,
    /// DV, standard definition: 720 × 576 at 25 fps, or 720 × 480 at 29.97.
    Dv,
    /// Huffyuv: lossless.
    Huffyuv,
    /// MPEG-1 video, with MP3 sound in an MPEG-1 file.
    Mpeg1,
    /// MPEG-2 video.
    Mpeg2,
    /// Sorenson H.263, Flash video's FLV1.
    Flv1,
    /// AV1, from SVT-AV1.
    Av1,
}

/// How REAPER's FFmpeg render encodes a codec: at its quality factor, at its kbps, or at
/// neither (a lossless or fixed rate codec, or none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RppRate {
    Quality,
    Kbps,
    Fixed,
}

/// The sound a video file carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VideoSound {
    Aac,
    /// MP3, from LAME.
    Mp3,
    /// MPEG-1 Layer II.
    Mp2,
    /// Dolby Digital.
    Ac3,
    /// 16-bit PCM.
    Pcm16,
    /// 24-bit PCM.
    Pcm,
    /// 32-bit float PCM.
    Float,
    Vorbis,
    Opus,
    /// No sound at all.
    None,
}

impl VideoSound {
    pub const ALL: [VideoSound; 10] = [VideoSound::Aac, VideoSound::Mp3, VideoSound::Mp2, VideoSound::Ac3, VideoSound::Pcm16, VideoSound::Pcm, VideoSound::Float, VideoSound::Vorbis, VideoSound::Opus, VideoSound::None];

    pub fn label(self) -> &'static str {
        match self {
            VideoSound::Aac => "AAC",
            VideoSound::Mp3 => "MP3",
            VideoSound::Mp2 => "MP2",
            VideoSound::Ac3 => "AC3",
            VideoSound::Pcm16 => "16 bit PCM",
            VideoSound::Pcm => "24 bit PCM",
            VideoSound::Float => "32 bit FP",
            VideoSound::Vorbis => "Vorbis",
            VideoSound::Opus => "Opus",
            VideoSound::None => "None",
        }
    }

    /// Whether a file with extension `ext` can hold it, as REAPER's lists offer (with Vorbis
    /// and Opus in MKV too): AVI MP3, AAC, AC3 and PCM; MPEG-1 MP3 and MP2; MPEG-2 TS AAC, MP3
    /// and MP2; MP4, MOV and MKV AAC, MP3 and PCM; FLV MP3 and AAC; WebM Vorbis and Opus. Every
    /// file but a GIF can go without.
    pub fn fits(self, ext: &str) -> bool {
        use VideoSound::*;
        let pcm = matches!(self, Pcm16 | Pcm | Float);
        match ext {
            "avi" => matches!(self, Mp3 | Aac | Ac3 | None) || pcm,
            "mpg" => matches!(self, Mp3 | Mp2 | None),
            "ts" => matches!(self, Aac | Mp3 | Mp2 | None),
            "mp4" | "mov" => matches!(self, Aac | Mp3 | None) || pcm,
            "mkv" => matches!(self, Aac | Mp3 | Vorbis | Opus | None) || pcm,
            "flv" => matches!(self, Mp3 | Aac | None),
            "webm" => matches!(self, Vorbis | Opus | None),
            "gif" => self == None,
            _ => false,
        }
    }

    /// Whether it's encoded at a bit rate.
    pub fn takes_kbps(self) -> bool {
        matches!(self, VideoSound::Aac | VideoSound::Mp3 | VideoSound::Mp2 | VideoSound::Ac3 | VideoSound::Opus)
    }

    /// The bit rate it's written at when none is set.
    pub fn default_kbps(self) -> u32 {
        match self {
            VideoSound::Opus => 192,
            VideoSound::Mp3 => 320,
            VideoSound::Ac3 => 448,
            _ => 256,
        }
    }

    /// The bit rates the dialog offers for it.
    pub fn bitrates(self) -> &'static [u32] {
        match self {
            VideoSound::Opus => &[64, 96, 128, 160, 192, 256],
            VideoSound::Ac3 => &[192, 256, 384, 448, 640],
            VideoSound::Mp2 => &[128, 160, 192, 256, 320, 384],
            _ if self.takes_kbps() => &[128, 160, 192, 256, 320],
            _ => &[],
        }
    }

    /// The sound REAPER 7.86's FFmpeg render names: its place in the audio list of the
    /// container (as [`VideoCodec::from_rpp`] numbers them). AVI: MP3, AAC, AC3, 16 bit PCM, 24
    /// bit PCM, 32 bit FP, DV Audio, none; MPEG-1: MP3, MP2, none; MPEG-2 TS: AAC, MP3, MP2,
    /// none; MKV: MP3, AAC, 16, 24, 32 bit, none; FLV: MP3, AAC, none; WebM: Vorbis, Opus,
    /// none; MP4, MOV and the old QT/MOV/MP4: AAC, MP3, 16, 24, 32 bit, none. DV Audio, which
    /// FFmpeg has no encoder for, comes in as 16 bit PCM, which DV's sound is.
    pub fn from_rpp(container: u32, index: u32) -> Option<VideoSound> {
        use VideoSound::*;
        let list: &[VideoSound] = match container {
            0 => &[Mp3, Aac, Ac3, Pcm16, Pcm, Float, Pcm16, None],
            1 => &[Mp3, Mp2, None],
            2 => &[Aac, Mp3, Mp2, None],
            4 => &[Mp3, Aac, Pcm16, Pcm, Float, None],
            5 => &[Mp3, Aac, None],
            6 => &[Vorbis, Opus, None],
            3 | 7 | 8 => &[Aac, Mp3, Pcm16, Pcm, Float, None],
            _ => &[],
        };
        list.get(index as usize).copied()
    }
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 14] = [
        VideoCodec::H264,
        VideoCodec::Mjpeg,
        VideoCodec::Ffv1,
        VideoCodec::ProRes,
        VideoCodec::Vp8,
        VideoCodec::Vp9,
        VideoCodec::Gif,
        VideoCodec::Mpeg4,
        VideoCodec::Dv,
        VideoCodec::Huffyuv,
        VideoCodec::Mpeg1,
        VideoCodec::Mpeg2,
        VideoCodec::Flv1,
        VideoCodec::Av1,
    ];

    fn is_default(&self) -> bool {
        *self == VideoCodec::H264
    }

    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Mjpeg => "Motion JPEG",
            VideoCodec::Ffv1 => "FFV1 (lossless)",
            VideoCodec::ProRes => "ProRes 422 HQ",
            VideoCodec::Vp8 => "VP8",
            VideoCodec::Vp9 => "VP9",
            VideoCodec::Gif => "GIF",
            VideoCodec::Mpeg4 => "MPEG-4 (XviD)",
            VideoCodec::Dv => "DV",
            VideoCodec::Huffyuv => "Huffyuv (lossless)",
            VideoCodec::Mpeg1 => "MPEG-1",
            VideoCodec::Mpeg2 => "MPEG-2",
            VideoCodec::Flv1 => "FLV1",
            VideoCodec::Av1 => "AV1",
        }
    }

    /// Whether a file with extension `ext` can hold it, as REAPER's lists offer and FFmpeg
    /// writes: MP4 H.264, AV1, MPEG-4, MPEG-2 and Motion JPEG; MOV those but AV1 (which FFmpeg
    /// puts only in MP4), DV, FFV1 and ProRes; AVI H.264, MPEG-4, DV, Motion JPEG, FFV1, Huffyuv
    /// and MPEG-2; MKV everything but GIF; WebM VP8, VP9 and AV1; an MPEG-1 file MPEG-1; an
    /// MPEG-2 transport stream MPEG-2; FLV H.264 and FLV1; and a GIF only itself.
    pub fn fits(self, ext: &str) -> bool {
        use VideoCodec::*;
        match ext {
            "mp4" => matches!(self, H264 | Av1 | Mpeg4 | Mpeg2 | Mjpeg),
            "avi" => matches!(self, H264 | Mpeg4 | Dv | Mjpeg | Ffv1 | Huffyuv | Mpeg2),
            "mov" => matches!(self, H264 | Mpeg4 | Mpeg2 | Mjpeg | Dv | Ffv1 | ProRes),
            "mkv" => self != Gif,
            "webm" => matches!(self, Vp8 | Vp9 | Av1),
            "mpg" => self == Mpeg1,
            "ts" => self == Mpeg2,
            "flv" => matches!(self, H264 | Flv1),
            "gif" => self == Gif,
            _ => false,
        }
    }

    /// The first codec a file with extension `ext` holds.
    pub fn first_for(ext: &str) -> VideoCodec {
        VideoCodec::ALL.into_iter().find(|c| c.fits(ext)).unwrap_or_default()
    }

    /// Its usual sound in a file with extension `ext`: none in a GIF, Opus in WebM or with VP8
    /// and VP9, 24-bit PCM in AVI (which holds AAC badly), MP3 in MPEG-1 and FLV files as
    /// REAPER's lists start, AAC in MP4 and transport streams or with H.264 and AV1, otherwise
    /// 24-bit PCM so a lossless or editing codec keeps its sound whole.
    pub fn sound(self, ext: &str) -> VideoSound {
        match ext {
            "gif" => VideoSound::None,
            "webm" => VideoSound::Opus,
            "avi" => VideoSound::Pcm,
            "mpg" | "flv" => VideoSound::Mp3,
            "mp4" | "ts" => VideoSound::Aac,
            _ if matches!(self, VideoCodec::H264 | VideoCodec::Av1) => VideoSound::Aac,
            _ if matches!(self, VideoCodec::Vp8 | VideoCodec::Vp9) => VideoSound::Opus,
            _ => VideoSound::Pcm,
        }
    }

    /// Whether it encodes at REAPER's quality factor when one is set.
    pub fn takes_quality(self) -> bool {
        matches!(self, VideoCodec::H264 | VideoCodec::Mjpeg | VideoCodec::Av1)
    }

    /// Whether it encodes at a bit rate.
    pub fn takes_kbps(self) -> bool {
        matches!(self, VideoCodec::H264 | VideoCodec::Mjpeg | VideoCodec::Vp8 | VideoCodec::Vp9 | VideoCodec::Mpeg4 | VideoCodec::Mpeg1 | VideoCodec::Mpeg2 | VideoCodec::Flv1 | VideoCodec::Av1)
    }

    /// The codec a REAPER project's FFmpeg render names: its container (0 AVI, 1 MPEG-1,
    /// 2 MPEG-2 TS, 3 the old QT/MOV/MP4, 4 MKV, 5 FLV, 6 WebM, 7 MP4, 8 MOV) and its place in
    /// that container's list as REAPER 7.86's lists run (AVI: XviD, H.264, DV, MJPEG, FFV1,
    /// Huffyuv, MPEG-2, none; MPEG-1: MPEG-1, none; MPEG-2 TS: MPEG-2, none; the old
    /// QT/MOV/MP4: H.264, MPEG-2, MJPEG, none; MKV: H.264, XviD, FFV1, Huffyuv, MJPEG, MPEG-2,
    /// none, H.265, AV1; FLV: H.264, FLV1, none; WebM: VP8, VP9, AV1, none; MP4 and MOV:
    /// H.264, H.265, AV1, MPEG-2, MJPEG, none). XviD comes in as MPEG-4 Part 2, the format it
    /// writes. H.265, which has no encoder we can ship, AV1 in MOV, which FFmpeg won't put
    /// there, and none come in as H.264 (as MPEG-1, MPEG-2 or VP8 in files that can't hold
    /// it). With it
    /// comes how REAPER encodes the codec it names: H.264, H.265, AV1 and MJPEG at the quality
    /// factor, DV, FFV1, Huffyuv and none at neither, and the rest at the kbps.
    pub fn from_rpp(container: u32, index: u32) -> (VideoCodec, RppRate) {
        use RppRate::*;
        use VideoCodec::*;
        let list: &[(VideoCodec, RppRate)] = match container {
            0 => &[(Mpeg4, Kbps), (H264, Quality), (Dv, Fixed), (Mjpeg, Quality), (Ffv1, Fixed), (Huffyuv, Fixed), (Mpeg2, Kbps)],
            1 => &[(Mpeg1, Kbps)],
            2 => &[(Mpeg2, Kbps)],
            3 => &[(H264, Quality), (Mpeg2, Kbps), (Mjpeg, Quality)],
            4 => &[(H264, Quality), (Mpeg4, Kbps), (Ffv1, Fixed), (Huffyuv, Fixed), (Mjpeg, Quality), (Mpeg2, Kbps), (H264, Fixed), (H264, Quality), (Av1, Quality)],
            5 => &[(H264, Quality), (Flv1, Kbps)],
            6 => &[(Vp8, Kbps), (Vp9, Kbps), (Av1, Quality)],
            7 => &[(H264, Quality), (H264, Quality), (Av1, Quality), (Mpeg2, Kbps), (Mjpeg, Quality)],
            8 => &[(H264, Quality), (H264, Quality), (H264, Quality), (Mpeg2, Kbps), (Mjpeg, Quality)],
            _ => &[],
        };
        let none = match (container, list.first()) {
            (1 | 2 | 6, Some((first, _))) => *first,
            _ => H264,
        };
        list.get(index as usize).copied().unwrap_or((none, Fixed))
    }

    /// The frame rates its stream can carry, when it can't carry any: MPEG-1 and MPEG-2's
    /// standard rates, DV's two.
    fn rates(self) -> Option<&'static [f64]> {
        match self {
            VideoCodec::Mpeg1 | VideoCodec::Mpeg2 => Some(&[24000.0 / 1001.0, 24.0, 25.0, 30000.0 / 1001.0, 30.0, 50.0, 60000.0 / 1001.0, 60.0]),
            VideoCodec::Dv => Some(&[25.0, 30000.0 / 1001.0]),
            _ => None,
        }
    }
}

fn width() -> u32 {
    1920
}

fn height() -> u32 {
    1080
}

fn fps() -> f64 {
    30.0
}

impl Default for VideoSpec {
    fn default() -> Self {
        VideoSpec { width: width(), height: height(), fps: fps(), keep_aspect: true, kbps: None, quality: None, codec: VideoCodec::H264, audio: None, audio_kbps: None, gif_low_bits: 0, gif_transparency: false }
    }
}

/// The sizes REAPER's video settings menu offers, with their names.
pub const SIZES: [(u32, u32, &str); 8] = [
    (320, 240, "QVGA"),
    (640, 480, "VGA"),
    (800, 600, "SVGA"),
    (1024, 768, "XGA"),
    (1280, 720, "HD"),
    (1920, 1080, "Full HD"),
    (720, 1280, "9:16 HD"),
    (1080, 1920, "9:16 Full HD"),
];

/// The frame rates REAPER's video settings menu offers.
pub const RATES: [f64; 8] = [24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0];

/// The frame rates a render can be, as REAPER allows.
pub const FPS_RANGE: std::ops::RangeInclusive<f64> = 0.01..=1000.0;

impl VideoSpec {
    /// Take `size` and, when there is one, `fps`, as REAPER's menu fills its fields.
    pub fn take(&mut self, size: (u32, u32), fps: Option<f64>) {
        (self.width, self.height) = (size.0.min(MAX_SIDE), size.1.min(MAX_SIDE));
        if let Some(f) = fps.filter(|f| FPS_RANGE.contains(f)) {
            self.fps = f;
        }
    }

    /// The size asked for: zeros filled in as REAPER fills them, rounded up to even sides.
    fn asked(&self) -> (u32, u32) {
        let (w, h) = match (self.width.min(MAX_SIDE), self.height.min(MAX_SIDE)) {
            (0, 0) => (width(), height()),
            (0, h) => ((h as f64 * 16.0 / 9.0).round() as u32, h),
            (w, 0) => (w, (w as f64 * 9.0 / 16.0).round() as u32),
            s => s,
        };
        (even(w), even(h))
    }

    /// Whether DV writes NTSC (720 × 480 at 29.97) rather than PAL (720 × 576 at 25): when the
    /// frame rate is nearer 29.97.
    fn ntsc(&self) -> bool {
        (self.fps() - 30000.0 / 1001.0).abs() < (self.fps() - 25.0).abs()
    }

    /// The size written: the size asked for, except DV's own.
    pub fn size(&self) -> (u32, u32) {
        match self.codec {
            VideoCodec::Dv if self.ntsc() => (720, 480),
            VideoCodec::Dv => (720, 576),
            _ => self.asked(),
        }
    }

    /// How much wider than tall each pixel is shown: square, except DV's, which is 16:9 when
    /// the size asked for is wider than 3:2 and 4:3 otherwise.
    pub fn pixel_aspect(&self) -> (i32, i32) {
        if self.codec != VideoCodec::Dv {
            return (1, 1);
        }
        let (w, h) = self.asked();
        match (w as f64 / h as f64 > 1.5, self.ntsc()) {
            (true, true) => (32, 27),
            (true, false) => (64, 45),
            (false, true) => (8, 9),
            (false, false) => (16, 15),
        }
    }

    /// The frame rate as a fraction: 1000/1001 rates exactly, whole rates over 1, anything
    /// else to a thousandth; the nearest a codec with set rates can carry.
    pub fn fps_ratio(&self) -> (i32, i32) {
        ratio(self.fps())
    }

    /// The frame rate kept inside what REAPER allows and, for MPEG-1, MPEG-2 and DV, moved to
    /// the nearest rate they carry.
    pub fn fps(&self) -> f64 {
        let f = if self.fps.is_finite() { self.fps.clamp(*FPS_RANGE.start(), *FPS_RANGE.end()) } else { fps() };
        match self.codec.rates() {
            Some(rates) => rates.iter().copied().min_by(|a, b| (a - f).abs().total_cmp(&(b - f).abs())).unwrap_or(f),
            None => f,
        }
    }

    /// The sound written into a file with extension `ext`: the one chosen when the file holds
    /// it, otherwise the codec's usual one.
    pub fn sound(&self, ext: &str) -> VideoSound {
        self.audio.filter(|a| a.fits(ext)).unwrap_or_else(|| self.codec.sound(ext))
    }
}

/// `fps` as a fraction: 1000/1001 rates exactly, whole rates over 1, anything else to a
/// thousandth.
pub fn ratio(fps: f64) -> (i32, i32) {
    let fps = if fps.is_finite() { fps.clamp(*FPS_RANGE.start(), *FPS_RANGE.end()) } else { 30.0 };
    let whole = fps.round();
    if (fps - whole).abs() < 1e-6 {
        return (whole as i32, 1);
    }
    let slowed = (fps * 1.001).round();
    if (fps - slowed * 1000.0 / 1001.0).abs() < 0.006 {
        return (slowed as i32 * 1000, 1001);
    }
    let (mut n, mut d) = ((fps * 1000.0).round() as i32, 1000);
    let g = gcd(n, d);
    (n, d) = (n / g, d / g);
    (n, d)
}

fn gcd(a: i32, b: i32) -> i32 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

fn even(v: u32) -> u32 {
    (v.max(2) + 1) & !1
}

/// Where a picture of `aspect` (width over height) lands in a frame of `out`: its left, top,
/// width and height. With `resize` set it first goes into a box of that size, letterboxed or
/// stretched as it says, and that box goes into the frame; then (or without it) into the frame
/// keeping its aspect ratio or not as `keep_aspect` says, as REAPER renders.
pub fn place(aspect: f64, out: (u32, u32), keep_aspect: bool, resize: Option<((u32, u32), bool)>) -> (u32, u32, u32, u32) {
    let frame = (0.0, 0.0, out.0 as f64, out.1 as f64);
    let fit = |aspect: f64, (x, y, w, h): (f64, f64, f64, f64), keep: bool| {
        if !keep || !aspect.is_finite() || aspect <= 0.0 {
            return (x, y, w, h);
        }
        let (fw, fh) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
        (x + (w - fw) / 2.0, y + (h - fh) / 2.0, fw, fh)
    };
    let area = match resize {
        Some(((bw, bh), letterbox)) if bw > 0 && bh > 0 => fit(aspect, fit(bw as f64 / bh as f64, frame, keep_aspect), letterbox),
        _ => fit(aspect, frame, keep_aspect),
    };
    let (x, y, w, h) = area;
    let (x, y) = (x.round().max(0.0) as u32, y.round().max(0.0) as u32);
    let w = (w.round() as u32).clamp(1, out.0.saturating_sub(x).max(1));
    let h = (h.round() as u32).clamp(1, out.1.saturating_sub(y).max(1));
    (x, y, w, h)
}

/// The largest size and highest frame rate among `videos` (their width, height and frame
/// rate, none for a still): what a render needs to lose nothing from any of them.
pub fn largest(videos: impl IntoIterator<Item = (u32, u32, Option<f64>)>) -> Option<((u32, u32), Option<f64>)> {
    let mut best: Option<((u32, u32), Option<f64>)> = None;
    for (w, h, fps) in videos {
        let b = best.get_or_insert(((w, h), fps));
        if w as u64 * h as u64 > b.0.0 as u64 * b.0.1 as u64 {
            b.0 = (w, h);
        }
        if fps.is_some_and(|f| b.1.is_none_or(|g| f > g)) {
            b.1 = fps;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_sides_and_odd_sizes_come_out_as_reaper_writes_them() {
        let spec = |width, height| VideoSpec { width, height, ..Default::default() };
        assert_eq!(VideoSpec::default().size(), (1920, 1080), "REAPER's default");
        assert_eq!(spec(0, 0).size(), (1920, 1080), "0 × 0 rendered 1920 × 1080 whatever the videos");
        assert_eq!(spec(0, 480).size(), (854, 480), "a 0 width rendered 854 × 480 for a 4:3, a 16:9 and a portrait video alike");
        assert_eq!(spec(640, 0).size(), (640, 360));
        assert_eq!(spec(641, 361).size(), (642, 362), "rounded up to even");
    }

    #[test]
    fn frame_rates_keep_their_exact_fractions() {
        assert_eq!(ratio(30.0), (30, 1));
        assert_eq!(ratio(29.97), (30000, 1001), "REAPER wrote 29.97 as 30000/1001");
        assert_eq!(ratio(59.94), (60000, 1001));
        assert_eq!(ratio(23.976), (24000, 1001));
        assert_eq!(ratio(crate::FrameRate { base: 30, pulldown: crate::Pulldown::Drop }.fps()), (30000, 1001));
        assert_eq!(ratio(12.5), (25, 2));
        assert_eq!(ratio(0.0), (1, 100), "kept inside REAPER's range");
    }

    #[test]
    fn pictures_fit_letterboxed_stretched_or_windowboxed_as_reaper_renders() {
        assert_eq!(place(4.0 / 3.0, (1920, 1080), true, None), (240, 0, 1440, 1080), "a 4:3 picture pillarboxed and scaled up");
        assert_eq!(place(16.0 / 9.0, (640, 480), true, None), (0, 60, 640, 360), "letterboxed");
        assert_eq!(place(16.0 / 9.0, (640, 480), false, None), (0, 0, 640, 480), "stretched without keep aspect");
        assert_eq!(place(16.0 / 9.0, (1280, 720), true, Some(((800, 600), true))), (160, 90, 960, 540), "resized to a preferred 800 × 600 first, it windowboxes");
        assert_eq!(place(16.0 / 9.0, (1280, 720), true, Some(((800, 600), false))), (160, 0, 960, 720), "stretched into the preferred box");
    }

    #[test]
    fn the_largest_size_and_highest_rate_are_found_apart() {
        let got = largest([(640, 360, Some(24.0)), (1280, 720, Some(25.0)), (320, 240, Some(60.0)), (4000, 3000, None)]);
        assert_eq!(got, Some(((4000, 3000), Some(60.0))));
        assert_eq!(largest([]), None);
    }

    #[test]
    fn video_config_flags_read_as_reaper_saves_them() {
        assert_eq!(ProjectVideo::from_rpp(0, 0, 65792), ProjectVideo::default(), "REAPER 7.86's default");
        let v = ProjectVideo::from_rpp(800, 600, 0x10100 | 0x200 | 0x400 | 0x1000);
        assert_eq!(v, ProjectVideo { size: Some((800, 600)), resize_sources: true, resize_output: true, letterbox: false, ..Default::default() });
        assert!(!ProjectVideo::from_rpp(0, 0, 65536).top_covers, "higher numbered tracks cover lower");
        assert_eq!(v.resize_box(), Some(((800, 600), false)));
        assert_eq!(ProjectVideo::from_rpp(0, 0, 0x10300).resize_box(), None, "nothing to resize to");
    }

    /// Each of REAPER 7.86's Project Settings > Video choices, saved on its own over the
    /// default 65792.
    #[test]
    fn the_rest_of_video_config_reads_as_reaper_saves_it() {
        let one = |flags| ProjectVideo::from_rpp(0, 0, flags);
        let base = ProjectVideo::default();
        assert_eq!(one(67840), ProjectVideo { smooth: false, ..base }, "high quality filtering unticked");
        assert_eq!(one(73984), ProjectVideo { solo_hides: true, ..base });
        assert_eq!(one(82176), ProjectVideo { muted_parents_hide: true, ..base });
        assert_eq!(one(98560), base, "automation at the start of the frame has nothing to act on");
        assert_eq!([65793, 65794, 65795].map(|f| one(f).colourspace), [Colourspace::Yuv420, Colourspace::Yuv422, Colourspace::Rgb]);
        assert_eq!([256, 65792, 131328].map(|f| one(f).gamut), [Gamut::Bt601, Gamut::Bt709, Gamut::Bt2020]);
    }

    #[test]
    fn reapers_ffmpeg_codec_lists_come_in_by_container() {
        use VideoCodec::*;
        let codec = |c, i| VideoCodec::from_rpp(c, i).0;
        assert_eq!([0, 1, 2, 3].map(|i| codec(6, i)), [Vp8, Vp9, Av1, Vp8], "WebM: VP8, VP9, AV1, none");
        assert_eq!([1, 2, 3, 4, 5, 7, 8].map(|i| codec(4, i)), [Mpeg4, Ffv1, Huffyuv, Mjpeg, Mpeg2, H264, Av1], "MKV: XviD, FFV1, Huffyuv, MJPEG, MPEG-2, H.265, AV1");
        assert_eq!([0, 1, 2, 3, 4, 5, 6].map(|i| codec(0, i)), [Mpeg4, H264, Dv, Mjpeg, Ffv1, Huffyuv, Mpeg2], "AVI: XviD, H.264, DV, MJPEG, FFV1, Huffyuv, MPEG-2");
        assert_eq!([codec(1, 0), codec(2, 0), codec(5, 1), codec(3, 1)], [Mpeg1, Mpeg2, Flv1, Mpeg2], "MPEG-1, MPEG-2 TS, FLV's FLV1 and the old QT's MPEG-2");
        assert_eq!([0, 1, 2, 3, 4].map(|i| codec(7, i)), [H264, H264, Av1, Mpeg2, Mjpeg], "MP4: H.264, H.265, AV1, MPEG-2, MJPEG");
        assert_eq!(codec(8, 4), Mjpeg);
        assert_eq!([0, 2, 3, 6].map(|i| VideoCodec::from_rpp(0, i).1), [RppRate::Kbps, RppRate::Fixed, RppRate::Quality, RppRate::Kbps], "AVI's XviD, DV, MJPEG and MPEG-2");
        assert_eq!(VideoCodec::from_rpp(6, 2).1, RppRate::Quality, "AV1 at the quality factor");
        assert_eq!((VideoCodec::first_for("webm"), VideoCodec::first_for("gif"), VideoCodec::first_for("avi")), (Vp8, Gif, H264));
        assert_eq!((VideoCodec::first_for("mpg"), VideoCodec::first_for("ts"), VideoCodec::first_for("flv")), (Mpeg1, Mpeg2, H264));
        assert_eq!((Gif.sound("gif"), Vp9.sound("webm"), H264.sound("avi"), Mjpeg.sound("mp4"), ProRes.sound("mov")), (VideoSound::None, VideoSound::Opus, VideoSound::Pcm, VideoSound::Aac, VideoSound::Pcm));
        assert_eq!((Mpeg1.sound("mpg"), Mpeg2.sound("ts"), Flv1.sound("flv"), Av1.sound("mkv")), (VideoSound::Mp3, VideoSound::Aac, VideoSound::Mp3, VideoSound::Aac));
        for ext in ["mp4", "mov", "mkv", "avi", "webm", "mpg", "ts", "flv", "gif"] {
            for c in VideoCodec::ALL.into_iter().filter(|c| c.fits(ext)) {
                assert!(c.sound(ext).fits(ext), "{c:?}'s sound in {ext}");
            }
        }
        for (container, ext) in ["avi", "mpg", "ts", "mov", "mkv", "flv", "webm", "mp4", "mov"].into_iter().enumerate() {
            for i in 0..10 {
                assert!(codec(container as u32, i).fits(ext), "{ext}'s codec {i}");
            }
        }
    }

    #[test]
    fn reapers_audio_codec_lists_come_in_by_container() {
        use VideoSound::*;
        let sound = |c, i| VideoSound::from_rpp(c, i);
        assert_eq!((0..8).map(|i| sound(0, i)).collect::<Vec<_>>(), [Mp3, Aac, Ac3, Pcm16, Pcm, Float, Pcm16, None].map(Some), "AVI, as REAPER 7.86's dialog numbers them");
        assert_eq!((0..6).map(|i| sound(4, i)).collect::<Vec<_>>(), [Mp3, Aac, Pcm16, Pcm, Float, None].map(Some), "MKV");
        assert_eq!([sound(6, 0), sound(6, 1), sound(6, 2)], [Some(Vorbis), Some(Opus), Some(None)], "WebM");
        assert_eq!([sound(8, 2), sound(7, 0), sound(1, 1), sound(2, 0), sound(5, 0)], [Pcm16, Aac, Mp2, Aac, Mp3].map(Some), "MOV, MP4, MPEG-1, MPEG-2 TS and FLV");
        assert_eq!(sound(5, 3), Option::None, "past the end");
        for c in 0..9 {
            let ext = ["avi", "mpg", "ts", "mov", "mkv", "flv", "webm", "mp4", "mov"][c as usize];
            for i in 0..10 {
                if let Some(s) = sound(c, i) {
                    assert!(s.fits(ext), "{s:?} in {ext}");
                }
            }
        }
        let spec = VideoSpec { audio: Some(Ac3), ..Default::default() };
        assert_eq!((spec.sound("avi"), spec.sound("mp4")), (Ac3, Aac), "a sound the file can't hold falls back to the usual one");
    }

    #[test]
    fn dv_and_mpeg_take_the_sizes_and_rates_they_carry() {
        let spec = |codec, width, height, fps| VideoSpec { width, height, fps, codec, ..Default::default() };
        let pal = spec(VideoCodec::Dv, 1920, 1080, 30.0 - 4.0);
        assert_eq!((pal.size(), pal.fps_ratio(), pal.pixel_aspect()), ((720, 576), (25, 1), (64, 45)), "16:9 PAL DV");
        let ntsc = spec(VideoCodec::Dv, 640, 480, 30.0);
        assert_eq!((ntsc.size(), ntsc.fps_ratio(), ntsc.pixel_aspect()), ((720, 480), (30000, 1001), (8, 9)), "4:3 NTSC DV");
        assert_eq!(spec(VideoCodec::Mpeg1, 640, 360, 12.5).fps_ratio(), (24000, 1001), "MPEG-1's nearest standard rate");
        assert_eq!(spec(VideoCodec::Mpeg2, 640, 360, 50.0).fps_ratio(), (50, 1));
        assert_eq!(spec(VideoCodec::H264, 640, 360, 12.5).fps_ratio(), (25, 2), "others keep theirs");
        assert_eq!(spec(VideoCodec::H264, 640, 360, 12.5).pixel_aspect(), (1, 1));
    }
}
