//! Video: the Video panel's picture at the playhead, thumbnails along video items, and rendering
//! to a video file. Decoding runs on threads of its own so playback never waits on it.

use daw_core::Project;
use daw_core::video::VideoSpec;
use daw_media::{Frames, VideoInfo, is_video};
use rune_ui::{Pixels, Waker};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

/// The largest picture the Video panel decodes; the GPU scales it to the panel.
const MONITOR_MAX: (u32, u32) = (1920, 1080);

/// The size the Video panel decodes `info`'s pictures at: their own, up to [`MONITOR_MAX`].
fn largest(info: &VideoInfo) -> (u32, u32) {
    (info.width.min(MONITOR_MAX.0), info.height.min(MONITOR_MAX.1))
}

/// How the Video panel shows pictures: through the project's preferred size when it resizes
/// to it (the box and whether pictures letterbox in it), and with smooth filtering or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    resize: Option<((u32, u32), bool)>,
    smooth: bool,
}

impl Look {
    fn of(project: &Project) -> Look {
        Look { resize: project.video.resize_box(), smooth: project.video.smooth }
    }
}

struct Want {
    path: PathBuf,
    secs: f64,
    look: Look,
}

/// The picture `frames` shows at `secs` as the Video panel draws it: at its own size, or, when
/// the project resizes to its preferred size, in a black frame of that shape (up to
/// [`MONITOR_MAX`]) placed as a render places it, as REAPER's video window shows it.
fn monitor_image(frames: &mut Frames, secs: f64, look: Look) -> Option<daw_media::Image> {
    frames.smooth = look.smooth;
    let Some(((bw, bh), _)) = look.resize else { return frames.at(secs, largest(&frames.info)) };
    let canvas = if bw <= MONITOR_MAX.0 && bh <= MONITOR_MAX.1 { (bw.max(2), bh.max(2)) } else { daw_media::fit(bw as f32 / bh.max(1) as f32, MONITOR_MAX) };
    let (x0, y0, w, h) = daw_core::video::place(frames.info.aspect() as f64, canvas, true, look.resize);
    let img = frames.at_size(secs, (w, h))?;
    let row = canvas.0 as usize * 4;
    let mut rgba = [0, 0, 0, 255].repeat(canvas.0 as usize * canvas.1 as usize);
    let src = img.width as usize * 4;
    for y in 0..img.height as usize {
        let at = (y0 as usize + y) * row + x0 as usize * 4;
        rgba[at..at + src].copy_from_slice(&img.rgba[y * src..(y + 1) * src]);
    }
    Some(daw_media::Image { width: canvas.0, height: canvas.1, rgba })
}

/// The Video panel's picture.
pub struct Monitor {
    pub pixels: Pixels,
    want: Arc<(Mutex<Option<Want>>, Condvar)>,
    last: Option<(PathBuf, i64, Look)>,
    /// The file and time showing, if any.
    pub showing: Option<(PathBuf, f64)>,
    /// The picture size a floating Video window was last fitted to.
    pub fitted: Option<(u32, u32)>,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor { pixels: Pixels::new(), want: Arc::default(), last: None, showing: None, fitted: None }
    }
}

impl Monitor {
    /// Show the picture at `secs` on the timeline. Returns whether what's showing changed from
    /// a picture to none or back.
    pub fn follow(&mut self, project: &Project, secs: f64) -> bool {
        let at = project.picture_at(secs, is_video).map(|(p, t)| (p.to_path_buf(), t));
        let changed = at.is_some() != self.showing.is_some();
        self.showing = at.clone();
        let Some((path, t)) = at else {
            self.last = None;
            return changed;
        };
        let look = Look::of(project);
        let key = (path.clone(), (t * 240.0) as i64, look);
        if self.last.as_ref() != Some(&key) {
            self.last = Some(key);
            self.start();
            *self.want.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Want { path, secs: t, look });
            self.want.1.notify_one();
        }
        changed
    }

    /// Show the picture at `secs` now, decoding it on this thread: for headless scenes.
    pub fn show_now(&mut self, project: &Project, secs: f64) {
        self.showing = project.picture_at(secs, is_video).map(|(p, t)| (p.to_path_buf(), t));
        if let Some((path, t)) = &self.showing
            && let Some(img) = Frames::open(path).ok().and_then(|mut f| monitor_image(&mut f, *t, Look::of(project)))
        {
            self.pixels.set(img.width, img.height, img.rgba);
        }
    }

    fn start(&mut self) {
        if Arc::strong_count(&self.want) > 1 {
            return;
        }
        let (want, pixels) = (self.want.clone(), self.pixels.clone());
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || {
            let mut open: Option<(PathBuf, Frames)> = None;
            loop {
                let next = {
                    let mut w = want.0.lock().unwrap_or_else(|e| e.into_inner());
                    while w.is_none() {
                        w = want.1.wait(w).unwrap_or_else(|e| e.into_inner());
                    }
                    w.take().expect("waited for it")
                };
                if open.as_ref().is_none_or(|(p, _)| *p != next.path) {
                    open = Frames::open(&next.path).ok().map(|f| (next.path.clone(), f));
                }
                if let Some((_, frames)) = open.as_mut()
                    && let Some(img) = monitor_image(frames, next.secs, next.look)
                {
                    pixels.set(img.width, img.height, img.rgba);
                }
            }
        });
    }
}

/// Thumbnails along one video file, every `step` seconds from its start.
pub struct Strip {
    pub info: VideoInfo,
    pub step: f64,
    pub frames: Vec<Pixels>,
}

impl Strip {
    /// The thumbnail nearest `secs` into the file.
    pub fn at(&self, secs: f64) -> Option<&Pixels> {
        let i = (secs / self.step).round().max(0.0) as usize;
        self.frames.get(i.min(self.frames.len().saturating_sub(1)))
    }
}

/// How tall thumbnails are decoded, in pixels.
const THUMB_H: u32 = 96;

/// Thumbnail strips for the video files on the timeline, made in the background as they're
/// first asked for.
pub struct Thumbs {
    strips: RefCell<HashMap<PathBuf, Option<Arc<Strip>>>>,
    to: Sender<PathBuf>,
    from: Receiver<(PathBuf, Option<Strip>)>,
}

impl Thumbs {
    pub fn new(wake: Option<Waker>) -> Thumbs {
        let (to, jobs) = mpsc::channel::<PathBuf>();
        let (done, from) = mpsc::channel();
        let _ = std::thread::Builder::new().name("thumbnails".into()).spawn(move || {
            for path in jobs {
                let strip = strip(&path);
                if done.send((path, strip)).is_err() {
                    return;
                }
                if let Some(w) = &wake {
                    w();
                }
            }
        });
        Thumbs { strips: RefCell::default(), to, from }
    }

    /// `path`'s thumbnails, or none yet (asking for them the first time).
    pub fn get(&self, path: &Path) -> Option<Arc<Strip>> {
        let mut strips = self.strips.borrow_mut();
        match strips.get(path) {
            Some(s) => s.clone(),
            None => {
                strips.insert(path.to_path_buf(), None);
                let _ = self.to.send(path.to_path_buf());
                None
            }
        }
    }

    /// Make `path`'s thumbnails now, on this thread: for headless scenes.
    pub fn prime(&self, path: &Path) {
        self.strips.borrow_mut().insert(path.to_path_buf(), strip(path).map(Arc::new));
    }

    /// Take finished strips. Returns whether any arrived.
    pub fn poll(&self) -> bool {
        let mut any = false;
        for (path, strip) in self.from.try_iter() {
            self.strips.borrow_mut().insert(path, strip.map(Arc::new));
            any = true;
        }
        any
    }
}

fn strip(path: &Path) -> Option<Strip> {
    let mut frames = Frames::open(path).ok()?;
    let info = frames.info;
    let secs = if info.secs > 0.0 { info.secs } else { 1.0 };
    let step = (secs / 240.0).max(0.5);
    let count = ((secs / step).ceil() as usize).max(1);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let img = frames.near(i as f64 * step, THUMB_H)?;
        out.push(Pixels::from_rgba(img.width, img.height, img.rgba));
    }
    Some(Strip { info, step, frames: out })
}

/// Write `audio`, rendered from `start` seconds into the project, as video with the timeline's
/// pictures from there on, at `video`'s size and frame rate. Each picture goes into the frame
/// as REAPER renders it: through the project's preferred size first when the project resizes to
/// it, then fitted with black bars or stretched as `video` says.
pub fn render(project: &Project, video: &VideoSpec, rate: u32, audio: &[f32], path: &Path, start: f64, progress: impl FnMut(f32)) -> Result<(), String> {
    let size = video.size();
    let (num, den) = video.fps_ratio();
    let (pn, pd) = video.pixel_aspect();
    let par = pn as f64 / pd as f64;
    let resize = project.video.resize_box().map(|((w, h), letterbox)| (((w as f64 / par).round() as u32, h), letterbox));
    let mut open: HashMap<PathBuf, Option<Frames>> = HashMap::new();
    let out = daw_media::VideoOut {
        width: size.0,
        height: size.1,
        fps: daw_media::video::Rational(num, den),
        kbps: video.kbps,
        quality: video.quality,
        codec: video.codec,
        colourspace: project.video.colourspace,
        gamut: project.video.gamut,
        audio: video.audio,
        audio_kbps: video.audio_kbps,
        pixel_aspect: daw_media::video::Rational(pn, pd),
        gif_low_bits: video.gif_low_bits,
        gif_transparency: video.gif_transparency,
    };
    let smooth = project.video.smooth;
    daw_media::write_video(
        path,
        rate,
        audio,
        out,
        |t, buf| {
            let Some((file, secs)) = project.picture_at(start + t, is_video) else { return };
            if !open.contains_key(file) {
                open.insert(file.to_path_buf(), Frames::open(file).ok().map(|mut f| {
                    f.smooth = smooth;
                    f
                }));
            }
            let Some(Some(frames)) = open.get_mut(file) else { return };
            let (x0, y0, w, h) = daw_core::video::place(frames.info.aspect() as f64 / par, size, video.keep_aspect, resize);
            let Some(img) = frames.at_size(secs, (w, h)) else { return };
            let (row, src) = (size.0 as usize * 4, img.width as usize * 4);
            for y in 0..img.height as usize {
                let at = (y0 as usize + y) * row + x0 as usize * 4;
                buf[at..at + src].copy_from_slice(&img.rgba[y * src..(y + 1) * src]);
            }
        },
        progress,
    )
    .map_err(|e| e.to_string())
}

/// Where a render's video size and frame rate can be taken from, as REAPER's video settings
/// menu offers, and the timeline's largest as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VideoFrom {
    /// The picture showing at the edit cursor, as REAPER's "Get width/height/framerate from
    /// current video item".
    Cursor,
    /// The project's preferred video size (0 × 0 when unset) and its frame rate.
    Project,
    /// The largest picture and the highest frame rate among the timeline's videos and images.
    Timeline,
}

/// A picture file's size and, for a video, its frame rate.
pub fn picture_info(path: &Path) -> Option<(u32, u32, Option<f64>)> {
    let info = Frames::open(path).ok()?.info;
    Some((info.width, info.height, (!daw_media::is_image(path)).then(|| f64::from(info.fps))))
}

/// The size and frame rate `from` gives for `project` with the edit cursor at `cursor`: none
/// when there's no picture to take them from.
pub fn video_from(project: &Project, cursor: f64, from: VideoFrom) -> Option<((u32, u32), Option<f64>)> {
    match from {
        VideoFrom::Cursor => project.picture_at(cursor, is_video).and_then(|(p, _)| picture_info(p)).map(|(w, h, fps)| ((w, h), fps)),
        VideoFrom::Project => Some((project.video.size.unwrap_or((0, 0)), Some(project.frame_rate.fps()))),
        VideoFrom::Timeline => {
            let mut seen = std::collections::HashSet::new();
            daw_core::video::largest(project.pictures(is_video).filter(|p| seen.insert(*p)).filter_map(picture_info))
        }
    }
}

/// Whether `path` names a video file a render can write.
pub fn renders_video(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| daw_media::RENDER_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Item;

    /// A second of `colour` at `size` and `fps`.
    fn clip(path: &Path, size: (u32, u32), fps: i32, colour: [u8; 3]) {
        let out = daw_media::VideoOut { width: size.0, height: size.1, fps: daw_media::video::Rational(fps, 1), ..Default::default() };
        let [r, g, b] = colour;
        daw_media::write_video(path, 48_000, &vec![0.0; 48_000 * 4], out, |_, buf| buf.as_chunks_mut::<4>().0.fill([r, g, b, 255]), |_| {}).unwrap();
    }

    fn red(path: &Path) {
        clip(path, (160, 90), 25, [230, 20, 20]);
    }

    fn spec(width: u32, height: u32, fps: f64) -> VideoSpec {
        VideoSpec { width, height, fps, ..Default::default() }
    }

    /// The colour at `(x, y)` of the frame `t` seconds into `f`.
    fn at(f: &mut Frames, t: f64, x: u32, y: u32) -> [u8; 3] {
        let (w, h) = (f.info.width, f.info.height);
        let img = f.at_size(t, (w, h)).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    }

    fn black(c: [u8; 3]) -> bool {
        c.iter().all(|v| *v < 30)
    }

    fn reddish(c: [u8; 3]) -> bool {
        c[0] > 170 && c[1] < 80 && c[2] < 80
    }

    fn bluish(c: [u8; 3]) -> bool {
        c[2] > 170 && c[0] < 80
    }

    #[test]
    fn renders_take_reapers_size_rate_and_fitting_and_fill_from_where_its_menu_says() {
        let dir = daw_core::scratch::path("daw-ui-video-fit");
        std::fs::create_dir_all(&dir).unwrap();
        let (wide, square, out) = (dir.join("wide.mp4"), dir.join("square.mp4"), dir.join("out.mp4"));
        red(&wide);
        clip(&square, (120, 90), 50, [20, 40, 230]);
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio(&wide, 0.0, 2.0));
        p.tracks.push(t);
        let mut t = p.new_track();
        t.items.push(Item::audio(&square, 2.0, 2.0));
        p.tracks.push(t);
        assert_eq!(video_from(&p, 3.0, VideoFrom::Cursor), Some(((120, 90), Some(50.0))), "the picture at the edit cursor, as REAPER's current video item");
        assert_eq!(video_from(&p, 9.0, VideoFrom::Cursor), None, "nothing at the cursor leaves the settings alone");
        assert_eq!(video_from(&p, 0.0, VideoFrom::Project), Some(((0, 0), Some(30.0))), "no preferred size, and the project frame rate");
        assert_eq!(video_from(&p, 0.0, VideoFrom::Timeline), Some(((160, 90), Some(50.0))), "the largest picture and the highest rate, from different videos");
        let audio = vec![0.0; 48_000 * 2 * 4];
        render(&p, &spec(128, 96, 29.97), 48_000, &audio, &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert_eq!((f.info.width, f.info.height, f.info.fps), (128, 96, daw_media::video::Rational(30000, 1001)), "explicit settings win over every video's own");
        assert!(black(at(&mut f, 1.0, 64, 4)) && reddish(at(&mut f, 1.0, 64, 48)), "a 16:9 picture letterboxed into 4:3");
        assert!(bluish(at(&mut f, 3.0, 64, 4)) && bluish(at(&mut f, 3.0, 2, 48)), "a 4:3 picture fills it");
        render(&p, &VideoSpec { keep_aspect: false, ..spec(128, 96, 25.0) }, 48_000, &audio, &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert_eq!(f.info.fps, daw_media::video::Rational(25, 1));
        assert!(reddish(at(&mut f, 1.0, 64, 4)), "stretched to fill without keep source aspect ratio");
        p.video = daw_core::video::ProjectVideo { size: Some((64, 64)), resize_output: true, ..Default::default() };
        render(&p, &spec(128, 96, 25.0), 48_000, &audio, &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert!(black(at(&mut f, 1.0, 6, 48)) && black(at(&mut f, 1.0, 64, 12)) && reddish(at(&mut f, 1.0, 64, 48)), "through a square preferred size first, it windowboxes as REAPER's does");
        p.video.top_covers = false;
        let mut t = p.new_track();
        t.items.push(Item::audio(&square, 0.0, 2.0));
        p.tracks.insert(0, t);
        assert_eq!(p.picture_at(1.0, is_video).map(|(f, _)| f), Some(wide.as_path()), "lower tracks cover higher ones when the project says");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_render_shows_the_video_where_it_sits_on_the_timeline() {
        let dir = daw_core::scratch::path("daw-ui-video");
        std::fs::create_dir_all(&dir).unwrap();
        let (source, out) = (dir.join("red.mp4"), dir.join("out.mp4"));
        red(&source);
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio(&source, 1.0, 2.0));
        p.tracks.push(t);
        render(&p, &spec(160, 90, 25.0), 48_000, &vec![0.0; 48_000 * 2 * 4], &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert_eq!((f.info.width, f.info.height), (160, 90));
        let mid = |f: &mut Frames, t: f64| {
            let img = f.at(t, (160, 90)).unwrap();
            let i = ((45 * 160 + 80) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
        };
        assert!(mid(&mut f, 0.5).iter().all(|c| *c < 30));
        let [r, g, b] = mid(&mut f, 1.5);
        assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");
        assert!(mid(&mut f, 3.5).iter().all(|c| *c < 30));
        let mut m = Monitor::default();
        m.show_now(&p, 2.0);
        assert_eq!(m.showing.as_ref().map(|(_, t)| *t), Some(1.0));
        assert_eq!(m.pixels.size(), (160, 90));
        p.video = daw_core::video::ProjectVideo { size: Some((64, 64)), resize_output: true, ..Default::default() };
        m.show_now(&p, 2.0);
        assert_eq!(m.pixels.size(), (64, 64), "the panel shows the frame at the preferred size, as REAPER's video window does");
        let px = |m: &Monitor, x: u32, y: u32| {
            let (w, _) = m.pixels.size();
            let rgba = m.pixels.rgba();
            let i = ((y * w + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        assert!(px(&m, 32, 4).iter().all(|c| *c < 30) && px(&m, 32, 32)[0] > 180, "letterboxed into it");
        p.video.letterbox = false;
        m.show_now(&p, 2.0);
        assert!(px(&m, 32, 4)[0] > 180, "stretched into it without letterboxing");
        p.video.resize_output = false;
        m.show_now(&p, 2.0);
        assert_eq!(m.pixels.size(), (160, 90), "its own size when nothing resizes");
        let thumbs = Thumbs::new(None);
        thumbs.prime(&source);
        assert!(thumbs.get(&source).is_some_and(|s| !s.frames.is_empty()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn images_go_straight_on_the_timeline_and_cover_lower_tracks() {
        let dir = daw_core::scratch::path("daw-ui-image");
        std::fs::create_dir_all(&dir).unwrap();
        let (image, video, out) = (dir.join("blue.bmp"), dir.join("red.mp4"), dir.join("out.mp4"));
        crate::demo::bmp(&image, 64, 36, |_, _| [20, 40, 230]).unwrap();
        red(&video);
        let mut s = crate::app::State::new();
        s.add_media(std::slice::from_ref(&image), None, 1.0);
        assert!(s.pending.is_empty(), "an image needs no loading");
        let item = &s.project.tracks[0].items[0];
        assert_eq!((item.image_path(), item.position, item.length), (Some(image.as_path()), 1.0, crate::media::IMAGE_SECS));
        let mut t = s.project.new_track();
        t.items.push(Item::audio(&video, 0.0, 4.0));
        s.project.tracks.push(t);
        render(&s.project, &spec(64, 36, 25.0), 48_000, &vec![0.0; 48_000 * 2 * 4], &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert_eq!((f.info.width, f.info.height), (64, 36));
        let mid = |f: &mut Frames, t: f64| {
            let img = f.at(t, (64, 36)).unwrap();
            let i = ((18 * 64 + 32) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
        };
        let [r, _, b] = mid(&mut f, 0.5);
        assert!(r > 150 && b < 80, "the video shows before the image: {r} {b}");
        let [r, _, b] = mid(&mut f, 2.0);
        assert!(b > 150 && r < 80, "the higher image covers it: {r} {b}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
