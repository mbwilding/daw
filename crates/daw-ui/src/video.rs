//! Video: the Video panel's picture at the playhead, thumbnails along video items, and rendering
//! to a video file. Decoding runs on threads of its own so playback never waits on it.

use daw_core::Project;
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

struct Want {
    path: PathBuf,
    secs: f64,
}

/// The Video panel's picture.
pub struct Monitor {
    pub pixels: Pixels,
    want: Arc<(Mutex<Option<Want>>, Condvar)>,
    last: Option<(PathBuf, i64)>,
    /// The file and time showing, if any.
    pub showing: Option<(PathBuf, f64)>,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor { pixels: Pixels::new(), want: Arc::default(), last: None, showing: None }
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
        let key = (path.clone(), (t * 240.0) as i64);
        if self.last.as_ref() != Some(&key) {
            self.last = Some(key);
            self.start();
            *self.want.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Want { path, secs: t });
            self.want.1.notify_one();
        }
        changed
    }

    /// Show the picture at `secs` now, decoding it on this thread: for headless scenes.
    pub fn show_now(&mut self, project: &Project, secs: f64) {
        self.showing = project.picture_at(secs, is_video).map(|(p, t)| (p.to_path_buf(), t));
        if let Some((path, t)) = &self.showing
            && let Some(img) = Frames::open(path).ok().and_then(|mut f| f.at(*t, largest(&f.info)))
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
                    && let Some(img) = frames.at(next.secs, largest(&frames.info))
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

/// Write a rendered mix to a video file with the timeline's pictures: the size and frame rate
/// of the project's first video (or the size of its first image, at 30 fps), or 1280 × 720 at
/// 30 fps without one.
/// Write `audio`, rendered from `start` seconds into the project, as video with the timeline's
/// pictures from there on.
pub fn render(project: &Project, rate: u32, audio: &[f32], path: &Path, start: f64, progress: impl FnMut(f32)) -> Result<(), String> {
    let first = project.pictures(is_video).next().and_then(|p| Some((Frames::open(p).ok()?.info, daw_media::is_image(p))));
    let still = daw_media::video::Rational(30, 1);
    let (size, fps) = match first {
        Some((i, image)) => (daw_media::fit(i.aspect(), (i.width.min(3840), i.height.min(2160))), if image { still } else { i.fps }),
        None => ((1280, 720), still),
    };
    let mut open: HashMap<PathBuf, Option<Frames>> = HashMap::new();
    let out = daw_media::VideoOut { width: size.0, height: size.1, fps };
    daw_media::write_video(
        path,
        rate,
        audio,
        out,
        |t, buf| {
            let Some((file, secs)) = project.picture_at(start + t, is_video) else { return };
            let Some(frames) = open.entry(file.to_path_buf()).or_insert_with(|| Frames::open(file).ok()) else { return };
            let Some(img) = frames.at(secs, size) else { return };
            let (x0, y0) = (((size.0 - img.width) / 2) as usize, ((size.1 - img.height) / 2) as usize);
            let (row, src) = (size.0 as usize * 4, img.width as usize * 4);
            for y in 0..img.height as usize {
                let at = (y0 + y) * row + x0 * 4;
                buf[at..at + src].copy_from_slice(&img.rgba[y * src..(y + 1) * src]);
            }
        },
        progress,
    )
    .map_err(|e| e.to_string())
}

/// Whether `path` names a video file a render can write.
pub fn renders_video(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| daw_media::RENDER_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Item;

    fn red(path: &Path) {
        let out = daw_media::VideoOut { width: 160, height: 90, fps: daw_media::video::Rational(25, 1) };
        daw_media::write_video(path, 48_000, &vec![0.0; 48_000 * 4], out, |_, buf| buf.as_chunks_mut::<4>().0.fill([230, 20, 20, 255]), |_| {}).unwrap();
    }

    #[test]
    fn a_render_shows_the_video_where_it_sits_on_the_timeline() {
        let dir = std::env::temp_dir().join(format!("daw-ui-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (source, out) = (dir.join("red.mp4"), dir.join("out.mp4"));
        red(&source);
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio(&source, 1.0, 2.0));
        p.tracks.push(t);
        render(&p, 48_000, &vec![0.0; 48_000 * 2 * 4], &out, 0.0, |_| {}).unwrap();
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
        let thumbs = Thumbs::new(None);
        thumbs.prime(&source);
        assert!(thumbs.get(&source).is_some_and(|s| !s.frames.is_empty()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn images_go_straight_on_the_timeline_and_cover_lower_tracks() {
        let dir = std::env::temp_dir().join(format!("daw-ui-image-{}", std::process::id()));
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
        render(&s.project, 48_000, &vec![0.0; 48_000 * 2 * 4], &out, 0.0, |_| {}).unwrap();
        let mut f = Frames::open(&out).unwrap();
        assert_eq!((f.info.width, f.info.height), (64, 36), "the first picture sets the size");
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
