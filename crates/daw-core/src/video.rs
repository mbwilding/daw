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
    /// REAPER does. Odd sizes are rounded up to even.
    #[serde(default = "width")]
    pub width: u32,
    #[serde(default = "height")]
    pub height: u32,
    /// Frames a second; 29.97, 59.94 and 23.976 are written at their exact 1000/1001 rates.
    #[serde(default = "fps")]
    pub fps: f64,
    /// Fit each picture inside with black bars, as REAPER's "Keep source aspect ratio"; off,
    /// pictures are stretched to fill the frame.
    #[serde(default = "crate::serde_util::yes", skip_serializing_if = "crate::serde_util::is_yes")]
    pub keep_aspect: bool,
    /// The video's bit rate in kbit/s; none picks one from the size and frame rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbps: Option<u32>,
    /// REAPER's quality factor, 1 to 100 %: H.264 and Motion JPEG encode at it rather than at
    /// a bit rate (100 the finest). None encodes them at `kbps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
    #[serde(default, skip_serializing_if = "VideoCodec::is_default")]
    pub codec: VideoCodec,
}

/// The codec a video render writes its pictures with: FFmpeg's own encoders, OpenH264 and
/// libvpx.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSound {
    Aac,
    /// 24-bit PCM.
    Pcm,
    Opus,
    None,
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 7] = [VideoCodec::H264, VideoCodec::Mjpeg, VideoCodec::Ffv1, VideoCodec::ProRes, VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Gif];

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
        }
    }

    /// Whether a file with extension `ext` can hold it: MP4 takes H.264 and Motion JPEG, AVI
    /// those and FFV1, MOV those and ProRes, WebM VP8 and VP9, MKV everything but GIF, and a
    /// GIF only itself.
    pub fn fits(self, ext: &str) -> bool {
        use VideoCodec::*;
        match ext {
            "mp4" => matches!(self, H264 | Mjpeg),
            "avi" => matches!(self, H264 | Mjpeg | Ffv1),
            "mov" => matches!(self, H264 | Mjpeg | Ffv1 | ProRes),
            "mkv" => self != Gif,
            "webm" => matches!(self, Vp8 | Vp9),
            "gif" => self == Gif,
            _ => false,
        }
    }

    /// The first codec a file with extension `ext` holds.
    pub fn first_for(ext: &str) -> VideoCodec {
        VideoCodec::ALL.into_iter().find(|c| c.fits(ext)).unwrap_or_default()
    }

    /// Its sound in a file with extension `ext`: none in a GIF, Opus in WebM or with VP8 and
    /// VP9, 24-bit PCM in AVI (which holds AAC badly), AAC with H.264 or in MP4, otherwise
    /// 24-bit PCM so a lossless or editing codec keeps its sound whole.
    pub fn sound(self, ext: &str) -> VideoSound {
        match ext {
            "gif" => VideoSound::None,
            "webm" => VideoSound::Opus,
            "avi" => VideoSound::Pcm,
            "mp4" => VideoSound::Aac,
            _ if self == VideoCodec::H264 => VideoSound::Aac,
            _ if matches!(self, VideoCodec::Vp8 | VideoCodec::Vp9) => VideoSound::Opus,
            _ => VideoSound::Pcm,
        }
    }

    /// Whether it encodes at REAPER's quality factor when one is set.
    pub fn takes_quality(self) -> bool {
        matches!(self, VideoCodec::H264 | VideoCodec::Mjpeg)
    }

    /// Whether it encodes at a bit rate.
    pub fn takes_kbps(self) -> bool {
        matches!(self, VideoCodec::H264 | VideoCodec::Mjpeg | VideoCodec::Vp8 | VideoCodec::Vp9)
    }

    /// The codec a REAPER project's FFmpeg render names: its container (0 AVI, 1 MPEG-1,
    /// 2 MPEG-2 TS, 3 the old QT/MOV/MP4, 4 MKV, 5 FLV, 6 WebM, 7 MP4, 8 MOV) and its place in
    /// that container's list as REAPER 7.86's lists run (AVI: XviD, H.264, DV, MJPEG, FFV1,
    /// Huffyuv, MPEG-2, none; MKV: H.264, XviD, FFV1, Huffyuv, MJPEG, MPEG-2, none, H.265,
    /// AV1; WebM: VP8, VP9, AV1, none; MP4 and MOV: H.264, H.265, AV1, MPEG-2, MJPEG, none).
    /// Codecs we don't write come in as the nearest we do: Huffyuv as FFV1, AV1 in WebM as
    /// VP9, and the rest (XviD, DV, MPEG-1, MPEG-2, FLV1, H.265, AV1 and none) as H.264. With it
    /// comes how REAPER encodes the codec it names: H.264 (and H.265 and AV1, its kin in
    /// REAPER's lists) and MJPEG at the quality factor, DV, FFV1, Huffyuv and none at neither,
    /// and the rest at the kbps.
    pub fn from_rpp(container: u32, index: u32) -> (VideoCodec, RppRate) {
        use RppRate::*;
        use VideoCodec::*;
        let list: &[(VideoCodec, RppRate)] = match container {
            0 => &[(H264, Kbps), (H264, Quality), (H264, Fixed), (Mjpeg, Quality), (Ffv1, Fixed), (Ffv1, Fixed), (H264, Kbps)],
            1 | 2 => &[(H264, Kbps)],
            3 => &[(H264, Quality), (H264, Kbps), (Mjpeg, Quality)],
            4 => &[(H264, Quality), (H264, Kbps), (Ffv1, Fixed), (Ffv1, Fixed), (Mjpeg, Quality), (H264, Kbps), (H264, Fixed), (H264, Quality), (H264, Quality)],
            5 => &[(H264, Quality), (H264, Kbps)],
            6 => &[(Vp8, Kbps), (Vp9, Kbps), (Vp9, Kbps)],
            7 | 8 => &[(H264, Quality), (H264, Quality), (H264, Quality), (H264, Kbps), (Mjpeg, Quality)],
            _ => &[],
        };
        list.get(index as usize).copied().unwrap_or((H264, Fixed))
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
        VideoSpec { width: width(), height: height(), fps: fps(), keep_aspect: true, kbps: None, quality: None, codec: VideoCodec::H264 }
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

    /// The size written: zeros filled in as REAPER fills them, rounded up to even sides.
    pub fn size(&self) -> (u32, u32) {
        let (w, h) = match (self.width.min(MAX_SIDE), self.height.min(MAX_SIDE)) {
            (0, 0) => (width(), height()),
            (0, h) => ((h as f64 * 16.0 / 9.0).round() as u32, h),
            (w, 0) => (w, (w as f64 * 9.0 / 16.0).round() as u32),
            s => s,
        };
        (even(w), even(h))
    }

    /// The frame rate as a fraction: 1000/1001 rates exactly, whole rates over 1, anything
    /// else to a thousandth.
    pub fn fps_ratio(&self) -> (i32, i32) {
        ratio(self.fps)
    }

    /// The frame rate kept inside what REAPER allows.
    pub fn fps(&self) -> f64 {
        if self.fps.is_finite() { self.fps.clamp(*FPS_RANGE.start(), *FPS_RANGE.end()) } else { fps() }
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
        assert_eq!([0, 1, 2, 3].map(|i| codec(6, i)), [Vp8, Vp9, Vp9, H264], "WebM: VP8, VP9, AV1, none");
        assert_eq!([2, 3, 4, 7].map(|i| codec(4, i)), [Ffv1, Ffv1, Mjpeg, H264], "MKV: FFV1, Huffyuv, MJPEG, H.265");
        assert_eq!([1, 3, 4, 5].map(|i| codec(0, i)), [H264, Mjpeg, Ffv1, Ffv1], "AVI: H.264, MJPEG, FFV1, Huffyuv");
        assert_eq!([0, 4].map(|i| codec(7, i)), [H264, Mjpeg], "MP4: H.264 first, MJPEG fifth");
        assert_eq!(codec(8, 4), Mjpeg);
        assert_eq!([0, 2, 3, 6].map(|i| VideoCodec::from_rpp(0, i).1), [RppRate::Kbps, RppRate::Fixed, RppRate::Quality, RppRate::Kbps], "AVI's XviD, DV, MJPEG and MPEG-2");
        assert_eq!((VideoCodec::first_for("webm"), VideoCodec::first_for("gif"), VideoCodec::first_for("avi")), (Vp8, Gif, H264));
        assert_eq!((Gif.sound("gif"), Vp9.sound("webm"), H264.sound("avi"), Mjpeg.sound("mp4"), ProRes.sound("mov")), (VideoSound::None, VideoSound::Opus, VideoSound::Pcm, VideoSound::Aac, VideoSound::Pcm));
    }
}
