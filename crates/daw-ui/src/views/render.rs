//! The render dialog: what stretch of time, the mix or stems, the format, and where it goes.

use crate::app::State;
use crate::kit::{self, ghost_button, icon, label};
use crate::theme::*;
use daw_core::fx::Shaping;
use daw_core::project::{RenderRow, RenderTarget};
use daw_core::render::{Bounds, Measure, Normalize, RenderFormat, RenderSpec, RenderSpeed, Resample, Secondary, StemSound, WILDCARDS};
use daw_core::video::{RATES as FRAME_RATES, SIZES, VideoCodec, VideoSound, VideoSpec};
use rune_ui::{El, PopupMenu, Tx, col, el, row, text, text_input};
use std::path::{Path, PathBuf};

/// Which tracks get a stem of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stems {
    Selected,
    All,
}

/// Audio source for a render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Master,
    MasterAndStems,
    Stems,
    /// The region render matrix: for each region, what it ticks.
    Matrix,
    /// The selected items, a file each.
    Items,
}

impl Source {
    pub const ALL: [Source; 5] = [Source::Master, Source::MasterAndStems, Source::Stems, Source::Matrix, Source::Items];

    fn label(self) -> &'static str {
        match self {
            Source::Master => "Master mix",
            Source::MasterAndStems => "Master mix and stems",
            Source::Stems => "Stems",
            Source::Matrix => "Region render matrix",
            Source::Items => "Selected items",
        }
    }

    fn stems(self) -> bool {
        matches!(self, Source::MasterAndStems | Source::Stems)
    }
}

/// A row of the region render matrix: the entire project's, or a region's by its index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixRow {
    Whole,
    Region(usize),
}

pub struct RenderDialog {
    pub(crate) conflicts: crate::media::Replacements,
    pub spec: RenderSpec,
    pub folder: PathBuf,
    pub stems: Stems,
    pub source: Source,
}

const TAILS: [f64; 6] = [0.0, 0.5, 1.0, 2.0, 4.0, 8.0];
const FADES: [f64; 7] = [0.0, 0.05, 0.1, 0.5, 1.0, 2.0, 5.0];
const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
const LIMITS: [f32; 5] = [-0.1, -0.3, -0.5, -1.0, -2.0];
/// The tags the dialog edits, in the order of `State::render_tags`.
const TAGS: [&str; 6] = ["Title", "Artist", "Album", "Genre", "Year", "Comment"];

/// The levels offered to normalize to by each measure, the first being where it starts.
fn targets(m: Measure) -> &'static [f32] {
    match m {
        Measure::Lufs | Measure::ShortTerm | Measure::Momentary => &[-14.0, -9.0, -11.0, -16.0, -18.0, -23.0, -24.0],
        Measure::Peak | Measure::TruePeak => &[-1.0, -0.1, -0.3, -2.0, -3.0, -6.0],
        Measure::Rms => &[-16.0, -12.0, -14.0, -18.0, -20.0],
    }
}

impl State {
    pub fn open_render_dialog(&mut self, tx: &mut Tx) {
        let folder = self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(crate::views::browser::documents).unwrap_or_else(|| PathBuf::from("."));
        let mut spec = self.render_spec.clone();
        spec.bounds = match spec.bounds {
            Bounds::Loop if !self.project.has_loop() => Bounds::Project,
            Bounds::Regions if self.project.regions.is_empty() => Bounds::Project,
            Bounds::Items if self.item.is_none() => Bounds::Project,
            Bounds::Range { .. } => self.selection.map_or(Bounds::Project, |(start, end)| Bounds::Range { start, end }),
            Bounds::RegionsIn { .. } => self.selection.filter(|_| !self.project.regions.is_empty()).map_or(Bounds::Regions, |(start, end)| Bounds::RegionsIn { start, end }),
            b => b,
        };
        let source = match (spec.matrix, spec.bounds, spec.mix, spec.stems.is_empty()) {
            (true, ..) => Source::Matrix,
            (_, Bounds::Items, ..) if self.item.is_some() => Source::Items,
            (_, _, true, false) => Source::MasterAndStems,
            (_, _, false, false) => Source::Stems,
            _ => Source::Master,
        };
        if spec.bounds == Bounds::Items {
            spec.bounds = Bounds::Project;
        }
        let folder = self.render_folder.clone().unwrap_or(folder);
        self.render_name = rune_ui::TextEdit::new(self.render_pattern.clone().unwrap_or_else(|| self.project.name.clone()));
        self.render_video = video_fields(&spec.video);
        self.render_dialog = Some(RenderDialog { conflicts: Default::default(), spec, folder, stems: Stems::Selected, source });
        tx.focus("render-name", true);
    }

    /// Set the dialog's video size and frame rate from `from`.
    fn video_from(&mut self, from: crate::video::VideoFrom) {
        let Some((size, fps)) = crate::video::video_from(&self.project, self.cursor, from) else {
            self.notice = Some(match from {
                crate::video::VideoFrom::Cursor => "No picture at the edit cursor to take the size from".into(),
                _ => "No pictures on the timeline to take the size from".into(),
            });
            return;
        };
        if let Some(d) = self.render_dialog.as_mut() {
            d.spec.video.take(size, fps);
            self.render_video = video_fields(&d.spec.video);
        }
    }

    /// Open the render dialog on the region render matrix.
    pub fn open_render_matrix(&mut self, tx: &mut Tx) {
        if self.project.regions.is_empty() && self.project.end() <= 0.0 {
            self.notice = Some("Add something to render first: the matrix picks what renders for the whole project and each region".into());
            return;
        }
        self.open_render_dialog(tx);
        if let Some(d) = self.render_dialog.as_mut() {
            d.source = Source::Matrix;
        }
    }

    /// Change a row of the region render matrix with `change`, as one undo step named `what`.
    fn change_matrix(&mut self, row: MatrixRow, what: &str, change: impl FnOnce(&mut RenderRow)) {
        match row {
            MatrixRow::Whole => {
                let mut whole = self.project.whole_matrix.clone();
                change(&mut whole);
                self.edit(what, daw_core::Edit::WholeMatrix { row: whole });
            }
            MatrixRow::Region(k) => {
                let mut regions = self.project.regions.clone();
                let Some(r) = regions.get_mut(k) else { return };
                change(&mut r.matrix);
                self.edit(what, daw_core::Edit::SetRegions { regions });
            }
        }
    }

    /// Tick or untick what a row of the region render matrix renders.
    pub fn toggle_matrix(&mut self, row: MatrixRow, target: RenderTarget) {
        self.change_matrix(row, "Region render matrix", |r| r.toggle(target));
    }

    /// Force the channels a matrix row's file of `target` is rendered with (`None` for the
    /// render's own), ticking it.
    pub fn set_matrix_channels(&mut self, row: MatrixRow, target: RenderTarget, channels: Option<u16>) {
        self.change_matrix(row, "Region render channels", |r| {
            if !r.render.contains(&target) {
                r.toggle(target);
            }
            r.set_channels(target, channels);
        });
    }

    /// A row of the region render matrix.
    pub fn matrix_row(&self, row: MatrixRow) -> Option<&RenderRow> {
        match row {
            MatrixRow::Whole => Some(&self.project.whole_matrix),
            MatrixRow::Region(k) => self.project.regions.get(k).map(|r| &r.matrix),
        }
    }

    /// The settings the dialog shows, with its stems turned into tracks.
    fn render_choice(&self) -> Option<(RenderSpec, PathBuf)> {
        let d = self.render_dialog.as_ref()?;
        let mut spec = d.spec.clone();
        spec.stems = match d.stems {
            _ if !d.source.stems() => Vec::new(),
            Stems::Selected => self.selected_tracks(),
            Stems::All => {
                let raw = d.spec.stem_sound == StemSound::Raw;
                self.project.tracks.iter().filter(|t| !t.items.is_empty() || (!raw && self.project.is_folder(t.id))).map(|t| t.id).collect()
            }
        };
        spec.mix = matches!(d.source, Source::Master | Source::MasterAndStems);
        spec.matrix = d.source == Source::Matrix;
        if d.source == Source::Items {
            spec.bounds = Bounds::Items;
        }
        spec.items = self.selected_items().into_iter().filter_map(|r| self.item(r)).map(|i| i.id).collect();
        let [title, artist, album, genre, year, comment] = self.render_tags.each_ref().map(|t| t.text.trim().to_string());
        spec.metadata = daw_core::render::Metadata { title, artist, album, genre, year, comment };
        let [w, h, fps] = self.render_video.each_ref().map(|t| t.text.trim());
        if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
            spec.video.take((w, h), None);
        }
        if let Ok(fps) = fps.replace(',', ".").parse::<f64>() {
            spec.video.take((spec.video.width, spec.video.height), Some(fps));
        }
        let name = self.render_name.text.trim();
        let name = if name.is_empty() { "Render" } else { name };
        Some((spec, d.folder.join(format!("{name}.{}", d.spec.format.extension()))))
    }

    pub fn confirm_render_dialog(&mut self) {
        self.submit_render(false, false);
    }

    fn submit_render(&mut self, queue: bool, replace: bool) {
        let Some((mut spec, base)) = self.render_choice() else { return };
        spec.dry_run = false;
        let paths = match self.render_plan(&self.project, &spec, &base) {
            Ok(jobs) => crate::media::render_files(&jobs),
            Err(e) => { self.notice = Some(e); return }
        };
        if self.render_queue.iter().any(|q| !q.spec.dry_run && q.files.iter().any(|p| paths.contains(p))) {
            self.notice = Some("A queued render already uses this destination. Choose another name.".into());
            return;
        }
        let mut conflicts = crate::media::Replacements::new();
        for path in paths {
            match crate::media::destination_stamp(&path) {
                Ok(Some(stamp)) => { conflicts.insert(path, stamp); }
                Ok(None) => {}
                Err(e) => { self.notice = Some(e); return }
            }
        }
        let Some(d) = self.render_dialog.as_mut() else { return };
        if !conflicts.is_empty() && (!replace || spec.keep_existing || d.conflicts != conflicts) {
            d.conflicts = conflicts;
            return;
        }
        d.conflicts.clear();
        if queue {
            match self.queue_render_of(None, spec, base, Some(conflicts)) {
                Ok(files) => self.notice = Some(format!("Queued {}, {} in the queue", if files.len() == 1 { "1 file".to_string() } else { format!("{} files", files.len()) }, self.render_queue.len())),
                Err(e) => self.notice = Some(e),
            }
            return;
        }
        self.keep_render_place();
        match self.render_approved(None, spec, base, Some(conflicts)) {
            Ok(_) => self.render_dialog = None,
            Err(e) => self.notice = Some(e),
        }
    }

    /// Remember the dialog's folder and name pattern for the next render.
    fn keep_render_place(&mut self) {
        if let Some(d) = &self.render_dialog {
            self.render_folder = Some(d.folder.clone());
            let name = self.render_name.text.trim();
            self.render_pattern = (!name.is_empty() && name != self.project.name).then(|| name.to_string());
        }
    }

    /// Measure what the dialog would render, writing nothing, and keep it open.
    pub fn dry_run_render_dialog(&mut self) {
        let Some((mut spec, base)) = self.render_choice() else { return };
        spec.dry_run = true;
        if let Err(e) = self.start_render(spec, base) {
            self.notice = Some(e);
        }
    }
}

/// The text of the dialog's video width, height and frame rate fields for `v`.
fn video_fields(v: &VideoSpec) -> [rune_ui::TextEdit; 3] {
    let fps = format!("{:.3}", v.fps);
    let fps = fps.trim_end_matches('0').trim_end_matches('.');
    [v.width.to_string(), v.height.to_string(), fps.to_string()].map(rune_ui::TextEdit::new)
}

/// The video kbit/s the dialog offers besides picking one from the size.
const VIDEO_KBPS: [u32; 7] = [1000, 2000, 4000, 8000, 12_000, 20_000, 40_000];

/// The quality factors the dialog offers for H.264, AV1 and Motion JPEG, the 95 % among them.
const VIDEO_QUALITY: [u8; 9] = [100, 95, 90, 85, 80, 70, 60, 50, 30];

/// The video section: size and frame rate fields, the menu of sizes, rates and where to
/// take them from, the aspect ratio, codec and bit rate, the sound's codec and bit rate, and a
/// GIF's transparency and low bits.
fn video_section(s: &State, spec: &RenderSpec) -> El {
    let number = |key: &str, k: usize, label: &str, access: for<'a> fn(&'a mut State) -> &'a mut rune_ui::TextEdit| kit::field::plain(key, &s.render_video[k], label, access).w(76.0);
    let size = row()
        .gap(6.0)
        .center_y()
        .child(number("render-video-width", 0, "Width", |s| &mut s.render_video[0]))
        .child(text("×".to_string()).font(BODY).color(DIM()))
        .child(number("render-video-height", 1, "Height", |s| &mut s.render_video[1]));
    let rate = row().gap(6.0).center_y().child(number("render-video-fps", 2, "Frame rate", |s| &mut s.render_video[2])).child(text("fps".to_string()).font(BODY).color(DIM()));
    let presets = kit::picker(
        "render-video-presets",
        "Presets",
        180.0,
        |_: &State| {
            let sizes = SIZES.iter().map(|&(w, h, name)| (format!("size:{w}x{h}"), format!("{w} × {h} ({name})")));
            let rates = FRAME_RATES.iter().map(|&f| (format!("fps:{f}"), format!("{f} fps")));
            let from = [("from:cursor", "From the picture at the edit cursor"), ("from:project", "From the project"), ("from:timeline", "Largest on the timeline")].map(|(k, v)| (k.to_string(), v.to_string()));
            PopupMenu::picker(sizes.chain(rates).chain(from), "")
        },
        |s: &mut State, id: &str| {
            use crate::video::VideoFrom;
            let from = match id {
                "from:cursor" => Some(VideoFrom::Cursor),
                "from:project" => Some(VideoFrom::Project),
                "from:timeline" => Some(VideoFrom::Timeline),
                _ => None,
            };
            if let Some(from) = from {
                return s.video_from(from);
            }
            let Some(d) = s.render_dialog.as_mut() else { return };
            if let Some((w, h)) = id.strip_prefix("size:").and_then(|v| v.split_once('x')) {
                d.spec.video.take((w.parse().unwrap_or(1920), h.parse().unwrap_or(1080)), None);
            } else if let Some(f) = id.strip_prefix("fps:").and_then(|f| f.parse().ok()) {
                d.spec.video.take((d.spec.video.width, d.spec.video.height), Some(f));
            }
            s.render_video = video_fields(&d.spec.video);
        },
    );
    let (kbps, quality) = (spec.video.kbps, spec.video.quality);
    let codec = spec.video.codec;
    let codecs = picker("render-video-codec", codec.label(), format!("{codec:?}"), |_, d| VideoCodec::ALL.iter().filter(|c| c.fits(d.spec.format.extension()) && daw_media::video::writes(**c)).map(|c| (format!("{c:?}"), c.label().to_string())).collect(), pick_codec);
    let ext = spec.format.extension();
    let sound = spec.video.sound(ext);
    let sound_label = match spec.video.audio.filter(|a| a.fits(ext)) {
        Some(a) => a.label().to_string(),
        None => format!("Automatic ({})", sound.label()),
    };
    let sounds = (codec != VideoCodec::Gif).then(|| {
        field(
            "Audio",
            picker("render-video-audio", &sound_label, spec.video.audio.map_or("auto".into(), |a| format!("{a:?}")), |_, d| {
                let ext = d.spec.format.extension();
                std::iter::once(("auto".to_string(), format!("Automatic ({})", d.spec.video.codec.sound(ext).label()))).chain(VideoSound::ALL.iter().filter(|a| a.fits(ext)).map(|a| (format!("{a:?}"), a.label().to_string()))).collect()
            }, |d, id| d.spec.video.audio = VideoSound::ALL.into_iter().find(|a| format!("{a:?}") == id)),
        )
    });
    let audio_kbps = spec.video.audio_kbps;
    let sound_rate = sound.takes_kbps().then(|| {
        let label = audio_kbps.map_or(format!("Automatic ({} kbps)", sound.default_kbps()), |k| format!("{k} kbps"));
        field(
            "Audio bit rate",
            picker("render-video-audio-kbps", &label, audio_kbps.map_or("auto".into(), |k| k.to_string()), |_, d| {
                let sound = d.spec.video.sound(d.spec.format.extension());
                std::iter::once(("auto".to_string(), format!("Automatic ({} kbps)", sound.default_kbps()))).chain(sound.bitrates().iter().map(|k| (k.to_string(), format!("{k} kbps")))).collect()
            }, |d, id| d.spec.video.audio_kbps = id.parse().ok()),
        )
    });
    let gif = (codec == VideoCodec::Gif).then(|| {
        let bits = spec.video.gif_low_bits;
        let label = if bits == 0 { "0 (full quality)".to_string() } else { bits.to_string() };
        [
            toggle("render-gif-transparency", spec.video.gif_transparency, "Encode transparency", true, |d| d.spec.video.gif_transparency = !d.spec.video.gif_transparency),
            field("Ignore low bits", picker("render-gif-low-bits", &label, bits.to_string(), |_, _| (0..8u8).map(|b| (b.to_string(), if b == 0 { "0 (full quality)".to_string() } else { b.to_string() })).collect(), |d, id| d.spec.video.gif_low_bits = id.parse().unwrap_or(0))),
        ]
    });
    let quality_picker = codec.takes_quality().then(|| {
        let label = quality.map_or("Off (bit rate)".into(), |q| format!("{q} %"));
        field(
            "Quality",
            picker("render-video-quality", &label, quality.map_or("off".into(), |q| q.to_string()), |_, _| std::iter::once(("off".to_string(), "Off (bit rate)".to_string())).chain(VIDEO_QUALITY.iter().map(|q| (q.to_string(), format!("{q} %")))).collect(), |d, id| d.spec.video.quality = id.parse().ok()),
        )
    });
    let by_rate = codec.takes_kbps() && (quality.is_none() || !codec.takes_quality());
    pair(
        vec![
            field("Size", size),
            field("Frame rate", rate),
            field("Fill from", presets),
            field("Codec", codecs),
        ]
        .into_iter()
        .chain(sounds)
        .chain(sound_rate)
        .collect(),
        vec![
            toggle("render-video-aspect", spec.video.keep_aspect, "Keep source aspect ratio", true, |d| d.spec.video.keep_aspect = !d.spec.video.keep_aspect),
        ]
        .into_iter()
        .chain(quality_picker)
        .chain(by_rate.then(|| field("Video bit rate", picker("render-video-kbps", &kbps.map_or("Automatic".into(), |k| format!("{k} kbps")), kbps.map_or("auto".into(), |k| k.to_string()), |_, _| std::iter::once(("auto".to_string(), "Automatic".to_string())).chain(VIDEO_KBPS.iter().map(|k| (k.to_string(), format!("{k} kbps")))).collect(), |d, id| d.spec.video.kbps = id.parse().ok()))))
        .chain(gif.into_iter().flatten())
        .collect(),
    )
}

fn pick_codec(d: &mut RenderDialog, id: &str) {
    if let Some(c) = VideoCodec::ALL.into_iter().find(|c| format!("{c:?}") == id) {
        d.spec.video.codec = c;
    }
}

fn pick_format(d: &mut RenderDialog, id: &str) {
    if let Some(f) = RenderFormat::ALL.into_iter().find(|f| format!("{f:?}") == id) {
        d.spec.format = f;
        if !f.bitrates().contains(&d.spec.kbps()) {
            d.spec.bitrate = None;
        }
        if !d.spec.video.codec.fits(f.extension()) {
            d.spec.video.codec = VideoCodec::first_for(f.extension());
        }
    }
}

fn close(s: &mut State) {
    s.render_dialog = None;
}

fn dialog(s: &mut State) -> Option<&mut RenderDialog> {
    s.render_dialog.as_mut()
}

type Options = fn(&State, &RenderDialog) -> Vec<(String, String)>;

fn picker(key: &str, value: &str, current: String, options: Options, pick: fn(&mut RenderDialog, &str)) -> El {
    picker_w(key, 180.0, value, current, options, pick)
}

fn picker_w(key: &str, w: f32, value: &str, current: String, options: Options, pick: fn(&mut RenderDialog, &str)) -> El {
    kit::picker(
        key,
        value,
        w,
        move |s: &State| PopupMenu::picker(s.render_dialog.as_ref().map_or(Vec::new(), |d| options(s, d)), &current),
        move |s: &mut State, id| {
            if let Some(d) = dialog(s) {
                pick(d, id);
            }
        },
    )
}

fn fades(_: &State, _: &RenderDialog) -> Vec<(String, String)> {
    FADES.iter().map(|&t| (t.to_string(), secs(t))).collect()
}

/// The renders waiting, each removable, and a button to run them.
fn queue(s: &State) -> Option<El> {
    if s.render_queue.is_empty() {
        return None;
    }
    let rows = s.render_queue.iter().enumerate().map(|(k, q)| {
        let files = if q.files.len() == 1 { q.files[0].display().to_string() } else { format!("{} files in {}", q.files.len(), q.files[0].parent().map_or(String::new(), |d| d.display().to_string())) };
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(format!("{}.", k + 1)).font(MONO).color(DIM()))
            .child(col().grow(1.0).min_w(0.0).child(text(q.name.clone()).font(BODY).color(TEXT()).truncate()).child(text(files).font(SMALL).color(DIM()).truncate()))
            .child(ghost_button(&format!("render-queue-remove-{k}"), icon::CLOSE, 24.0, "Take this render out of the queue").on_press(move |s: &mut State| {
                if k < s.render_queue.len() {
                    s.render_queue.remove(k);
                }
            }))
    });
    let running = s.render_queue_running;
    let run = kit::text_button("render-queue-run", if running { "Queue running" } else { "Render queue" }, Some(TEAL()));
    let run = if running { run.opacity(0.5) } else { run.on_press(|s: &mut State| s.run_render_queue()) };
    Some(
        col()
            .w_full()
            .gap(6.0)
            .child(label(&format!("Queue, {}", s.render_queue.len())))
            .child(crate::kit::scroll_bar(col().w_full().gap(6.0).max_h(160.0).scroll(rune_ui::ScrollSpec::default()).children(rows)))
            .child(row().w_full().gap(10.0).justify_end().child(kit::text_button("render-queue-clear", "Clear", None).on_press(|s: &mut State| s.clear_render_queue())).child(run)),
    )
}

fn field(name: &str, control: El) -> El {
    kit::field::labeled(name, 12.0, control).key(format!("render-field-{}", name.to_lowercase().replace(' ', "-")))
}

fn field_if(name: &str, enabled: bool, control: El) -> El {
    let f = field(name, control);
    if enabled { f } else { f.opacity(0.4) }
}

/// Two columns of fields side by side.
fn pair(left: Vec<El>, right: Vec<El>) -> El {
    row().w_full().gap(24.0).items_start().child(col().grow(1.0).w(0.0).min_w(0.0).gap(6.0).children(left)).child(col().grow(1.0).w(0.0).min_w(0.0).gap(6.0).children(right))
}

fn section(name: &str) -> El {
    col().w_full().gap(6.0).pt(6.0).child(el().w_full().h(1.0).fill(fg(0.08))).child(label(name))
}

fn secs(v: f64) -> String {
    if v == 0.0 { "None".into() } else { format!("{v} s") }
}

pub fn khz(rate: u32) -> String {
    let k = rate as f64 / 1000.0;
    if k.fract() == 0.0 { format!("{k:.0} kHz") } else { format!("{k:.1} kHz") }
}

fn level(v: f32) -> String {
    if v.is_finite() { format!("{v:.1}") } else { "-inf".into() }
}

fn toggle(key: &str, on: bool, name: &str, enabled: bool, flip: fn(&mut RenderDialog)) -> El {
    kit::field::tick(key, on, false, name, enabled, move |s: &mut State| {
        if let Some(d) = dialog(s) {
            flip(d);
        }
    })
}

/// The levels of each file the last render made or measured.
pub(super) fn stats(s: &State) -> Option<El> {
    if s.render_stats.is_empty() {
        return None;
    }
    let cell = |v: String, w: f32| text(v).font(MONO).color(TEXT_2()).w(w).truncate();
    let head = |v: &str, w: f32| text(v.to_string()).font(SMALL).color(DIM()).w(w);
    let header = row().w_full().gap(8.0).child(text("File".to_string()).font(SMALL).color(DIM()).grow(1.0).min_w(0.0)).child(head("Peak", 56.0)).child(head("True pk", 56.0)).child(head("LUFS-I", 56.0)).child(head("LUFS-S", 56.0)).child(head("RMS", 56.0));
    let rows = s.render_stats.iter().take(12).map(|r| {
        let name = r.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let l = &r.levels;
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(name).font(SMALL).color(TEXT()).grow(1.0).min_w(0.0).truncate())
            .child(cell(level(l.peak), 56.0))
            .child(cell(level(l.true_peak), 56.0))
            .child(cell(level(l.lufs), 56.0))
            .child(cell(level(l.short_term), 56.0))
            .child(cell(level(l.rms), 56.0))
    });
    let more = (s.render_stats.len() > 12).then(|| text(format!("and {} more", s.render_stats.len() - 12)).font(SMALL).color(DIM()));
    let l = &s.render_stats[0].levels;
    let [bass, mid, treble] = l.bands.map(level);
    let balance = format!("First file  •  Bass {bass}   Mid {mid}   Treble {treble} dBFS  •  PLR {} LU", level(l.true_peak - l.lufs));
    let overs: usize = s.render_stats.iter().map(|r| r.levels.overs).sum();
    let warning = (overs > 0).then(|| text(format!("{overs} frames over 0 dBFS before encoding. Check the render ceiling.")).font(SMALL).color(AMBER_TEXT()));
    Some(col().w_full().gap(4.0).child(section("Last render")).child(header).children(rows).children(more)
        .child(text(balance).font(SMALL).color(TEXT_2()).wrap()).children(warning))
}

/// Where the sound comes from: the mix, stems, the region render matrix or the selected items,
/// and how stems and items are heard.
fn source_column(s: &State, d: &RenderDialog) -> El {
    let p = &s.project;
    let spec = &d.spec;
    let picked = s.selected_tracks();
    let items = s.selected_items().len();
    let source = |v: Source| {
        let enabled = match v {
            Source::Matrix => !p.regions.is_empty(),
            Source::Items => items > 0,
            _ => true,
        };
        let name = match v {
            Source::Items if items > 1 => format!("{items} selected items, a file each"),
            Source::Items if items == 1 => "Selected item".into(),
            _ => v.label().to_string(),
        };
        kit::field::tick(&format!("render-src-{v:?}").to_lowercase(), d.source == v, true, &name, enabled, move |s: &mut State| {
            if let Some(d) = dialog(s) {
                d.source = v;
            }
        })
    };
    let stems_of = match picked.len() {
        0 => "Selected tracks (none)".to_string(),
        1 => p.track(picked[0]).map_or("Selected track".into(), |t| format!("Selected: {}", t.name)),
        n => format!("{n} selected tracks"),
    };
    let of = picker_w("render-stems-of", 200.0, if d.stems == Stems::All { "Every track" } else { &stems_of }, format!("{:?}", d.stems), |s, _| {
        let n = s.selected_tracks().len();
        vec![("Selected".into(), format!("Selected tracks ({n})")), ("All".into(), "Every track".into())]
    }, |d, id| d.stems = if id == "All" { Stems::All } else { Stems::Selected });
    let stems_on = d.source.stems();
    let sounds: &'static [StemSound] = match d.source {
        Source::Items => &[StemSound::ThroughMaster, StemSound::Raw],
        Source::Matrix => &[StemSound::ThroughMaster, StemSound::Track],
        _ => &StemSound::ALL,
    };
    let sound_label = |v: StemSound, source: Source| match (source, v) {
        (Source::Items, StemSound::Raw) => "Alone, as the item sounds",
        (Source::Items | Source::Matrix, StemSound::ThroughMaster) => "Through the master",
        _ => v.label(),
    };
    let shown = if sounds.contains(&spec.stem_sound) { spec.stem_sound } else { sounds[0] };
    let sound_on = !matches!(d.source, Source::Master);
    let sound = {
        let p = kit::picker(
            "render-stem-sound",
            sound_label(shown, d.source),
            200.0,
            move |s: &State| {
                let Some(d) = s.render_dialog.as_ref() else { return PopupMenu::new() };
                let list = match d.source {
                    Source::Items => vec![StemSound::ThroughMaster, StemSound::Raw],
                    Source::Matrix => vec![StemSound::ThroughMaster, StemSound::Track],
                    _ => StemSound::ALL.to_vec(),
                };
                let src = d.source;
                PopupMenu::picker(list.into_iter().map(|v| (format!("{v:?}"), sound_label(v, src).to_string())), &format!("{:?}", d.spec.stem_sound))
            },
            |s: &mut State, id| {
                if let Some(d) = dialog(s)
                    && let Some(v) = StemSound::ALL.into_iter().find(|v| format!("{v:?}") == id)
                {
                    d.spec.stem_sound = v;
                }
            },
        );
        if sound_on { p } else { p.disabled(true) }
    };
    col()
        .gap(2.0)
        .grow(1.0)
        .w(0.0)
        .child(label("Source"))
        .children(Source::ALL.map(source))
        .child(field_if("Stems of", stems_on, if stems_on { of } else { of.disabled(true) }).pt(4.0))
        .child(field_if(if d.source == Source::Items { "Items" } else { "Heard" }, sound_on, sound))
        .child(toggle("render-mono-media", spec.mono_media, "Tracks with only mono media to mono files", sound_on && !spec.mono, |d| d.spec.mono_media = !d.spec.mono_media))
        .child(toggle("render-one-file", spec.one_file, "Stems in one multichannel file", stems_on && spec.format.holds_many_channels(), |d| d.spec.one_file = !d.spec.one_file))
}

/// The stretch of time rendered: the project, a custom range, the time selection, the loop,
/// regions or markers. The matrix and items set their own.
fn bounds_column(s: &State, d: &RenderDialog) -> El {
    let p = &s.project;
    let bounds = d.spec.bounds;
    let own = matches!(d.source, Source::Matrix | Source::Items);
    let selection = s.selection.filter(|(a, b)| b > a);
    let (sel_a, sel_b) = selection.unwrap_or((0.0, 0.0));
    let regions = p.regions.len();
    let bound = |key: &str, b: Bounds, name: String, enabled: bool| {
        let on = !own && std::mem::discriminant(&bounds) == std::mem::discriminant(&b);
        kit::field::tick(key, on, true, &name, enabled && !own, move |s: &mut State| {
            if let Some(d) = dialog(s) {
                d.spec.bounds = b;
            }
        })
    };
    let (ca, cb) = match bounds {
        Bounds::Custom { start, end } => (start, end),
        _ => selection.unwrap_or((0.0, p.end())),
    };
    let custom_field = |key: &'static str, name: &'static str, v: f64, end: bool| {
        super::item_props::number(key, name, v, super::item_props::param(name, 0.0, 1e6, daw_core::fx::Unit::Secs), (0.01, v), move |s: &mut State, v, _| {
            if let Some(d) = dialog(s) {
                let (a, b) = match d.spec.bounds {
                    Bounds::Custom { start, end } => (start, end),
                    _ => (ca, cb),
                };
                d.spec.bounds = if end { Bounds::Custom { start: a, end: v.max(0.0) } } else { Bounds::Custom { start: v.max(0.0), end: b } };
            }
        })
    };
    let custom = matches!(bounds, Bounds::Custom { .. }) && !own;
    let note = match d.source {
        Source::Matrix => Some("Each region with something ticked in the matrix"),
        Source::Items => Some("Each item from its start to its end"),
        _ => None,
    };
    col()
        .gap(2.0)
        .grow(1.0)
        .w(0.0)
        .child(label("Bounds"))
        .children(note.map(|n| text(n.to_string()).font(SMALL).color(DIM()).wrap()))
        .child(bound("render-project", Bounds::Project, format!("Entire project, {:.1} s", p.end()), true))
        .child(bound("render-custom", Bounds::Custom { start: ca, end: cb }, "Custom time range".into(), true))
        .children(custom.then(|| row().gap(8.0).pl(26.0).child(custom_field("render-custom-start", "Start", ca, false)).child(custom_field("render-custom-end", "End", cb, true))))
        .child(bound("render-selection", Bounds::Range { start: sel_a, end: sel_b }, if selection.is_some() { format!("Time selection, {:.1} s", sel_b - sel_a) } else { "Time selection".into() }, selection.is_some()))
        .child(bound("render-loop", Bounds::Loop, if p.has_loop() { format!("Loop, {:.1} s", p.loop_range.1 - p.loop_range.0) } else { "Loop".into() }, p.has_loop()))
        .child(bound("render-regions", Bounds::Regions, match regions {
            0 => "Project regions".into(),
            1 => "1 region".into(),
            n => format!("{n} regions, a file each"),
        }, regions > 0))
        .child({
            let inside = selection.map_or(0, |(a, b)| p.regions.iter().filter(|r| r.end > a && r.start < b).count());
            bound("render-regions-in", Bounds::RegionsIn { start: sel_a, end: sel_b }, match (selection.is_some(), inside) {
                (false, _) => "Regions in the time selection".into(),
                (true, 1) => "1 region in the time selection".into(),
                (true, n) => format!("{n} regions in the time selection"),
            }, inside > 0)
        })
        .child(bound("render-markers", Bounds::Markers, match p.markers.len() {
            0 => "Project markers".into(),
            n => format!("Between {n} markers, a file each"),
        }, !p.markers.is_empty()))
}

/// Channel counts a render matrix cell can force.
const MATRIX_CHANNELS: [(u16, &str); 6] = [(1, "Mono"), (2, "Stereo"), (4, "4 channels"), (6, "6 channels"), (8, "8 channels"), (16, "16 channels")];

/// Thresholds silence is trimmed below, in dBFS.
const TRIMS: [f32; 6] = [-120.0, -90.0, -72.0, -60.0, -48.0, -40.0];

/// Seconds of silence a file can be padded with.
const PADS: [f64; 7] = [0.0, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0];

fn trim_picker(key: &str, v: Option<f32>, pick: fn(&mut RenderDialog, &str)) -> El {
    picker(key, &v.map_or("Off".into(), |v| format!("{v} dBFS")), v.map_or("off".into(), |v| v.to_string()), |_, _| std::iter::once(("off".to_string(), "Off".to_string())).chain(TRIMS.iter().map(|&v| (v.to_string(), format!("{v} dBFS")))).collect(), pick)
}

fn pad_picker(key: &str, v: f64, pick: fn(&mut RenderDialog, &str)) -> El {
    picker(key, &secs(v), v.to_string(), |_, _| PADS.iter().map(|&v| (v.to_string(), secs(v))).collect(), pick)
}

/// The region render matrix: the entire project's row then one for each region, a column for
/// the master mix and each track, and a tick where the row renders it.
fn matrix(s: &State) -> El {
    let p = &s.project;
    const NAME_W: f32 = 140.0;
    const COL: f32 = 64.0;
    let columns: Vec<(RenderTarget, String, rune_ui::Color)> = std::iter::once((RenderTarget::Master, "Master".to_string(), CYAN())).chain(p.tracks.iter().map(|t| (RenderTarget::Track(t.id), t.name.clone(), track_rgb(t.color)))).collect();
    let head = row().gap(2.0).child(el().w(NAME_W)).children(columns.iter().map(|(_, name, color)| col().w(COL).gap(3.0).items_center().child(text(name.clone()).font(SMALL).color(DIM()).w(COL - 4.0).truncate().align(rune_ui::Align::Center)).child(el().size(COL - 24.0, 3.0).radius(1.5).fill(*color))));
    let line = |which: MatrixRow, r: &RenderRow, name: String, of: &str| {
        let slug = match which {
            MatrixRow::Whole => "whole".to_string(),
            MatrixRow::Region(k) => k.to_string(),
        };
        row().gap(2.0).center_y().child(text(name).font(BODY).color(TEXT()).w(NAME_W).truncate()).children(columns.iter().map(|&(target, ref tname, color)| {
            let on = r.render.contains(&target);
            let key = match target {
                RenderTarget::Master => format!("render-matrix-{slug}-master"),
                RenderTarget::Track(id) => format!("render-matrix-{slug}-{}", id.0),
            };
            let forced = r.channels(target);
            let cell = row().key(key).size(26.0, 22.0).radius(6.0).center().role("switch").checked(on).label(format!("Render {tname} for {of}")).help("Right click to force its channels");
            let cell = if on { cell.fill(color.alpha(0.85)).border(1.0, color).hover_fill(color) } else { cell.fill(fg(0.03)).border(1.0, fg(0.08)).hover_fill(fg(0.1)) };
            let cell = cell.children(forced.filter(|_| on).map(|n| text(n.to_string()).font(SMALL).color(TEXT())));
            let cell = cell.on_press(move |s: &mut State| s.toggle_matrix(which, target)).on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
                let current = s.matrix_row(which).and_then(|r| r.channels(target)).map_or("auto".to_string(), |n| n.to_string());
                let options = std::iter::once(("auto".to_string(), "The render's channels".to_string())).chain(MATRIX_CHANNELS.iter().map(|&(n, name)| (n.to_string(), name.to_string())));
                tx.popup_menu(crate::keys::hint(&s.settings, PopupMenu::picker(options, &current)), at, move |s: &mut State, picked, _| {
                    if let Some(id) = picked {
                        s.set_matrix_channels(which, target, id.parse().ok());
                    }
                });
            });
            row().w(COL).h(26.0).center().child(cell)
        }))
    };
    let whole = line(MatrixRow::Whole, &p.whole_matrix, "<entire project>".to_string(), "the entire project");
    let rows = p.regions.iter().enumerate().map(|(k, r)| {
        let name = if r.name.trim().is_empty() { format!("Region {}", k + 1) } else { format!("{}. {}", k + 1, r.name) };
        line(MatrixRow::Region(k), &r.matrix, name, &r.name)
    });
    let ticked = p.whole_matrix.render.len() + p.regions.iter().map(|r| r.matrix.render.len()).sum::<usize>();
    let rows_ticked = usize::from(!p.whole_matrix.render.is_empty()) + p.regions.iter().filter(|r| !r.matrix.render.is_empty()).count();
    col()
        .w_full()
        .gap(4.0)
        .child(section("Region render matrix"))
        .child(text(if ticked == 0 { "Tick what each region renders: the master mix, tracks, or both. Regions with nothing ticked aren't rendered; the entire project row renders across the whole project.".to_string() } else { format!("{ticked} files from {rows_ticked} rows") }).font(SMALL).color(DIM()).wrap())
        .child(crate::kit::scroll_bars_xy(col().key("render-matrix-scroll").w_full().gap(2.0).max_h(220.0).scroll_xy().child(head).child(whole).children(rows)))
}

pub fn view(s: &State, d: &RenderDialog) -> El {
    let p = &s.project;
    let spec = &d.spec;
    let format = spec.format;
    let project_rate = s.project.sample_rate.unwrap_or(s.media.rate());
    let written = format.rate_for(spec.rate.unwrap_or(project_rate));
    let rate_shown = match spec.rate {
        None => format!("Project, {}", khz(project_rate)),
        Some(r) => khz(r),
    };
    let rate_note = (written != spec.rate.unwrap_or(project_rate)).then(|| format!("{} is written at {}", format.label(), khz(written)));
    let norm = spec.normalize;
    // Preview the base names without probing the filesystem during layout.
    let plan = s.render_choice().map(|(mut spec, base)| {
        spec.keep_existing = false;
        s.render_plan(p, &spec, &base).map(|jobs| crate::media::render_files(&jobs))
    });
    let ready = matches!(plan, Some(Ok(_)));
    let busy = s.rendering.is_some();
    let files = plan.as_ref().and_then(|r| r.as_ref().ok()).map_or(&[][..], Vec::as_slice);
    let replace = !d.conflicts.is_empty() && !spec.keep_existing && d.conflicts.keys().all(|f| files.contains(f));
    let count = files.len();
    let summary = match &plan {
        Some(Err(e)) => format!("Can't render: {e}"),
        _ if replace => format!("Files to replace: {} of {count} · {}", d.conflicts.len(), d.conflicts.keys().next().unwrap().display()),
        _ if spec.keep_existing => format!("{count} {} · Number new files when names conflict", if count == 1 { "file" } else { "files" }),
        _ if count == 1 => "Writes 1 file".into(),
        _ => format!("Writes {count} files"),
    };
    let names = files.iter().take(4).map(|path| text(path.file_name().unwrap_or_default().to_string_lossy().into_owned()).font(MONO).color(TEXT_2()).truncate());
    let location = super::save::folder_box("render-browse", &d.folder, "Choose where renders go", |s| s.render_dialog.as_ref().map(|d| d.folder.clone()), |s, dir| {
        if let Some(d) = dialog(s) {
            d.folder = dir;
        }
    });
    let name = text_input(&s.render_name, BODY)
        .key("render-name")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .fill(WELL())
        .border(1.0, fg(0.12))
        .color(TEXT())
        .label("File name")
        .on_edit(|s: &mut State| &mut s.render_name)
        .on_submit(|s: &mut State, _| s.confirm_render_dialog());
    let wildcard_button = kit::text_button("render-wildcards", "Wildcards", None).on_press(|_: &mut State, tx: &mut Tx| {
        let wildcards = WILDCARDS.iter().map(|(w, what)| (w.to_string(), format!("{w}  {what}")));
        tx.popup_menu(PopupMenu::picker(wildcards, ""), "render-wildcards".to_string(), |s: &mut State, picked, tx| {
            if let Some(w) = picked {
                let mut name = s.render_name.text.clone();
                if !name.is_empty() && !name.ends_with(' ') && !name.ends_with('-') {
                    name.push(' ');
                }
                name.push_str(w);
                s.render_name = rune_ui::TextEdit::new(name);
                tx.focus("render-name", false);
            }
        });
    });
    let edits: [for<'a> fn(&'a mut State) -> &'a mut rune_ui::TextEdit; 6] = [
        |s| &mut s.render_tags[0],
        |s| &mut s.render_tags[1],
        |s| &mut s.render_tags[2],
        |s| &mut s.render_tags[3],
        |s| &mut s.render_tags[4],
        |s| &mut s.render_tags[5],
    ];
    let tag = |k: usize| col().gap(3.0).w_full().child(text(TAGS[k].to_string()).font(SMALL).color(DIM())).child(kit::field::plain(&format!("render-tag-{k}"), &s.render_tags[k], TAGS[k], edits[k]));
    let lossy_audio = format.is_lossy() && !format.is_video();
    let dither_ok = format.bits().is_some();
    let output = pair(
        vec![
            field("Format", picker("render-format", format.label(), format!("{format:?}"), |_, _| RenderFormat::ALL.iter().map(|f| (format!("{f:?}"), f.label().to_string())).collect(), pick_format)),
            field_if("Bit rate", lossy_audio, {
                let p = picker("render-bitrate", &format!("{} kbps", spec.kbps()), spec.kbps().to_string(), |_, d| d.spec.format.bitrates().iter().map(|&k| (k.to_string(), format!("{k} kbps"))).collect(), |d, id| d.spec.bitrate = id.parse().ok());
                if lossy_audio { p } else { p.disabled(true) }
            }),
            field("Tail", picker("render-tail", &secs(spec.tail), spec.tail.to_string(), |_, _| TAILS.iter().map(|&t| (t.to_string(), secs(t))).collect(), |d, id| d.spec.tail = id.parse().unwrap_or(1.0))),
        ],
        vec![
            field("Sample rate", picker("render-rate", &rate_shown, spec.rate.map_or("project".into(), |r| r.to_string()), |s, _| std::iter::once(("project".to_string(), format!("Project, {}", khz(s.project.sample_rate.unwrap_or(s.media.rate()))))).chain(RATES.iter().map(|&r| (r.to_string(), khz(r)))).collect(), |d, id| d.spec.rate = id.parse().ok())),
            field("Channels", {
                let (label, current) = match (spec.mono, spec.all_channels && s.project.master.channels > 2) {
                    (true, _) => ("Mono".to_string(), "mono"),
                    (false, true) => (format!("Every master channel, {}", s.project.master.channels), "all"),
                    _ => ("Stereo".to_string(), "stereo"),
                };
                picker("render-channels", &label, current.into(), |s, _| {
                    let n = s.project.master.channels;
                    let mut options = vec![("stereo".to_string(), "Stereo".to_string()), ("mono".into(), "Mono".into())];
                    if n > 2 {
                        options.push(("all".into(), format!("Every master channel, {n}")));
                    }
                    options
                }, |d, id| (d.spec.mono, d.spec.all_channels) = (id == "mono", id == "all"))
            }),
            field("Fade in", picker("render-fade-in", &secs(spec.fade_in), spec.fade_in.to_string(), fades, |d, id| d.spec.fade_in = id.parse().unwrap_or(0.0))),
            field("Fade out", picker("render-fade-out", &secs(spec.fade_out), spec.fade_out.to_string(), fades, |d, id| d.spec.fade_out = id.parse().unwrap_or(0.0))),
        ],
    );
    let levels = pair(
        vec![
            field("Normalize", picker("render-normalize", norm.map_or("Off", |n| n.measure.label()), norm.map_or("off".into(), |n| format!("{:?}", n.measure)), |_, _| std::iter::once(("off".to_string(), "Off".to_string())).chain(Measure::ALL.iter().map(|m| (format!("{m:?}"), m.label().to_string()))).collect(), |d, id| {
                d.spec.normalize = Measure::ALL.into_iter().find(|m| format!("{m:?}") == id).map(|measure| {
                    let was = d.spec.normalize;
                    let keep = was.filter(|w| w.measure.unit() == measure.unit()).map(|w| w.target);
                    Normalize { measure, target: keep.unwrap_or(targets(measure)[0]), only_louder: was.is_some_and(|w| w.only_louder), together: was.is_some_and(|w| w.together) }
                });
            })),
            field_if("Target", norm.is_some(), {
                let p = picker("render-target", &norm.map_or("—".into(), |n| format!("{} {}", n.target, n.measure.unit())), norm.map_or(String::new(), |n| n.target.to_string()), |_, d| d.spec.normalize.map_or(Vec::new(), |n| targets(n.measure).iter().map(|&v| (v.to_string(), format!("{v} {}", n.measure.unit()))).collect()), |d, id| {
                    if let (Some(n), Ok(v)) = (d.spec.normalize.as_mut(), id.parse()) {
                        n.target = v;
                    }
                });
                if norm.is_some() { p } else { p.disabled(true) }
            }),
            toggle("render-only-louder", norm.is_some_and(|n| n.only_louder), "Only turn down, never up", norm.is_some(), |d| {
                if let Some(n) = d.spec.normalize.as_mut() {
                    n.only_louder = !n.only_louder;
                }
            }),
            toggle("render-together", norm.is_some_and(|n| n.together), "Same gain for every file", norm.is_some(), |d| {
                if let Some(n) = d.spec.normalize.as_mut() {
                    n.together = !n.together;
                }
            }),
        ],
        vec![
            field("Limit true peak", picker("render-limit", &spec.limit.map_or("Off".into(), |v| format!("{v} dBTP")), spec.limit.map_or("off".into(), |v| v.to_string()), |_, _| std::iter::once(("off".to_string(), "Off".to_string())).chain(LIMITS.iter().map(|&v| (v.to_string(), format!("{v} dBTP")))).collect(), |d, id| d.spec.limit = id.parse().ok())),
            toggle("render-dither", spec.dither && dither_ok, if dither_ok { "Dither" } else { "Dither (16 and 24-bit only)" }, dither_ok, |d| d.spec.dither = !d.spec.dither),
            field_if("Noise shaping", spec.dither && dither_ok, {
                let p = picker("render-shaping", spec.shaping.name(), format!("{:?}", spec.shaping), |_, _| Shaping::ALL.iter().map(|sh| (format!("{sh:?}"), sh.name().to_string())).collect(), |d, id| {
                    if let Some(sh) = Shaping::ALL.into_iter().find(|sh| format!("{sh:?}") == id) {
                        d.spec.shaping = sh;
                    }
                });
                if spec.dither && dither_ok { p } else { p.disabled(true) }
            }),
        ],
    );
    let second = spec.secondary;
    let second_lossy = second.is_some_and(|x| x.format.is_lossy() && !x.format.is_video());
    let processing = pair(
        vec![
            field("Speed", picker("render-speed", spec.speed.label(), format!("{:?}", spec.speed), |_, _| RenderSpeed::ALL.iter().map(|v| (format!("{v:?}"), v.label().to_string())).collect(), |d, id| {
                if let Some(v) = RenderSpeed::ALL.into_iter().find(|v| format!("{v:?}") == id) {
                    d.spec.speed = v;
                }
            })),
            field("Resample", picker("render-resample", spec.resample.label(), format!("{:?}", spec.resample), |_, _| Resample::ALL.iter().map(|v| (format!("{v:?}"), v.label().to_string())).collect(), |d, id| {
                if let Some(v) = Resample::ALL.into_iter().find(|v| format!("{v:?}") == id) {
                    d.spec.resample = v;
                }
            })),
            field("Second format", picker("render-second", second.map_or("Off", |x| x.format.label()), second.map_or("off".into(), |x| format!("{:?}", x.format)), |_, _| std::iter::once(("off".to_string(), "Off".to_string())).chain(RenderFormat::ALL.iter().filter(|f| !f.is_video()).map(|f| (format!("{f:?}"), f.label().to_string()))).collect(), |d, id| {
                d.spec.secondary = RenderFormat::ALL.into_iter().find(|f| format!("{f:?}") == id).map(|format| Secondary { format, bitrate: d.spec.secondary.and_then(|x| x.bitrate).filter(|k| format.bitrates().contains(k)) });
            })),
            field_if("Second bit rate", second_lossy, {
                let kbps = second.map_or(0, |x| x.spec(spec).kbps());
                let p = picker("render-second-bitrate", &format!("{kbps} kbps"), kbps.to_string(), |_, d| d.spec.secondary.map_or(Vec::new(), |x| x.format.bitrates().iter().map(|&k| (k.to_string(), format!("{k} kbps"))).collect()), |d, id| {
                    if let Some(x) = d.spec.secondary.as_mut() {
                        x.bitrate = id.parse().ok();
                    }
                });
                if second_lossy { p } else { p.disabled(true) }
            }),
        ],
        vec![
            field("Trim silence at start", trim_picker("render-trim-start", spec.trim_start, |d, id| d.spec.trim_start = id.parse().ok())),
            field("Trim silence at end", trim_picker("render-trim-end", spec.trim_end, |d, id| d.spec.trim_end = id.parse().ok())),
            field("Pad start", pad_picker("render-pad-start", spec.pad_start, |d, id| d.spec.pad_start = id.parse().unwrap_or(0.0))),
            field("Pad end", pad_picker("render-pad-end", spec.pad_end, |d, id| d.spec.pad_end = id.parse().unwrap_or(0.0))),
        ],
    );
    let options = pair(
        vec![
            toggle("render-cues", spec.cues && format.takes_cues(), if format.takes_cues() { "Markers and regions as cues" } else { "Markers and regions as cues (WAV)" }, format.takes_cues(), |d| d.spec.cues = !d.spec.cues),
            toggle("render-add", spec.add_to_project, "Add the files to the project", true, |d| d.spec.add_to_project = !d.spec.add_to_project),
        ],
        vec![toggle("render-keep", spec.keep_existing, "Keep existing files, number new ones", true, |d| d.spec.keep_existing = !d.spec.keep_existing)],
    );
    let tall = (s.lives.work_h.get() + 40.0).clamp(360.0, 900.0);
    let body = crate::kit::scroll_bar(col()
        .key("render-body")
        .w_full()
        .max_h(tall - 158.0)
        .gap(8.0)
        .pr(6.0)
        .scroll(rune_ui::ScrollSpec::default())
        .children(s.engine.as_ref().map(|e| e.failed_plugin_count()).filter(|&n| n > 0).map(|n| {
            text(format!("Unavailable plug-in instances in this project: {n}. Check the FX chains before exporting. The mix may sound different."))
                .key("render-plugin-warning").font(SMALL).color(AMBER_TEXT()).wrap()
        }))
        .child(label("Name"))
        .child(row().w_full().gap(8.0).center_y().child(name).child(wildcard_button))
        .child(label("Location"))
        .child(location)
        .child(row().w_full().gap(24.0).items_start().pt(4.0).child(source_column(s, d)).child(bounds_column(s, d)))
        .children((d.source == Source::Matrix).then(|| matrix(s).key("render-matrix-section")))
        .child(section("Output"))
        .child(output)
        .children(rate_note.map(|n| text(n).key("render-rate-note").font(SMALL).color(DIM())))
        .children(format.is_video().then(|| section("Video").key("render-video-title")))
        .children(format.is_video().then(|| video_section(s, spec).key("render-video-section")))
        .child(section("Level"))
        .child(levels)
        .child(section("Processing"))
        .child(processing)
        .child(section("Tags"))
        .child(pair(vec![tag(0), tag(2), tag(4)], vec![tag(1), tag(3), tag(5)]))
        .child(section("Options"))
        .child(options)
        .child(col().w_full().gap(3.0).pt(6.0).children(names))
        .children(stats(s).map(|e| e.key("render-stats")))
        .children(queue(s).map(|e| e.key("render-queue-list"))));
    let card = kit::dialog::<State>("render-dialog", "Render", 720.0, 20.0)
        .max_h(tall)
        .gap(10.0)
        .child(text("Render").font(TITLE).color(TEXT()))
        .child(body)
        .child(text(summary).key(if replace { "render-replaces" } else { "render-summary" }).font(SMALL)
            .color(if replace || !ready { AMBER_TEXT() } else { TEXT_2() }).max_w(680.).truncate()
            .help(files.iter().filter(|p| !replace || d.conflicts.contains_key(*p)).take(20).map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")))
        .child(kit::dialog_actions([
            kit::cancel("render-cancel", close),
            if replace {
                kit::text_button("render-keep-both", "Keep both", None).on_press(|s: &mut State| {
                    if let Some(d) = dialog(s) { d.conflicts.clear(); d.spec.keep_existing = true; }
                })
            } else { el() },
            {
                let b = kit::text_button("render-dry-run", "Dry run", None).help("Measure each file's levels without writing anything");
                if ready && !busy { b.on_press(|s: &mut State| s.dry_run_render_dialog()) } else { b.opacity(0.5) }
            },
            {
                let b = kit::text_button("render-queue-add", if replace { "Queue replacement" } else { "Add to queue" }, None);
                if ready { b.on_press(move |s: &mut State| s.submit_render(true, replace)) } else { b.opacity(0.5) }
            },
            {
                let b = kit::text_button("render-confirm", if replace { "Replace" } else if busy { "Render next" } else { "Render" }, Some(CYAN()));
                if ready { b.on_press(move |s: &mut State| s.submit_render(false, replace)) } else { b.opacity(0.5) }
            },
        ]));
    kit::scrim("render-scrim", card, close)
}

#[cfg(test)]
mod tests {
    use crate::app::State;
    use daw_core::project::RenderTarget;

    #[test]
    fn secondary_file_requires_explicit_approval_and_queue_reserves_both_names() {
        use daw_core::render::{RenderFormat, Secondary};
        let dir = daw_core::scratch::path("render-conflict");
        std::fs::create_dir_all(&dir).unwrap();
        let mut rt = crate::cursor::window(State::new());
        rt.update(|s, tx| {
            s.add_track();
            s.new_midi_item();
            s.open_render_dialog(tx);
            s.render_name = rune_ui::TextEdit::new("Test");
            let d = s.render_dialog.as_mut().unwrap();
            d.folder = dir.clone();
            d.spec.format = RenderFormat::Wav24;
            d.spec.secondary = Some(Secondary { format: RenderFormat::Mp3, bitrate: None });
            let (spec, base) = s.render_choice().unwrap();
            let files = crate::media::render_files(&s.render_plan(&s.project, &spec, &base).unwrap());
            assert_eq!(files.len(), 2);
            std::fs::write(&files[1], "old").unwrap();
            s.confirm_render_dialog();
            assert!(s.rendering.is_none());
            assert!(s.render_dialog.as_ref().unwrap().conflicts.contains_key(&files[1]));
            std::fs::write(&files[0], "appeared").unwrap();
            s.submit_render(true, true);
            assert!(s.render_queue.is_empty());
            s.submit_render(true, true);
            assert_eq!(s.render_queue[0].files, files);
            s.submit_render(true, true);
            assert_eq!(s.render_queue.len(), 1);
        });
    }

    #[test]
    fn the_matrix_ticks_what_each_region_renders_one_undo_step_each() {
        let mut s = State::new();
        s.add_track();
        let id = s.project.tracks[0].id;
        s.project.regions.push(daw_core::project::Region { name: "Verse".into(), start: 0.0, end: 4.0, color: None, matrix: Default::default() });
        let verse = super::MatrixRow::Region(0);
        s.toggle_matrix(verse, RenderTarget::Master);
        s.toggle_matrix(verse, RenderTarget::Track(id));
        assert_eq!(s.project.regions[0].matrix.render, [RenderTarget::Master, RenderTarget::Track(id)]);
        s.toggle_matrix(verse, RenderTarget::Master);
        assert_eq!(s.project.regions[0].matrix.render, [RenderTarget::Track(id)]);
        s.undo();
        assert_eq!(s.project.regions[0].matrix.render.len(), 2);
        s.set_matrix_channels(super::MatrixRow::Whole, RenderTarget::Track(id), Some(1));
        assert_eq!((s.project.whole_matrix.render.as_slice(), s.project.whole_matrix.channels(RenderTarget::Track(id))), (&[RenderTarget::Track(id)][..], Some(1)), "forcing a cell of the entire project row ticks it");
        s.undo();
        assert!(s.project.whole_matrix.render.is_empty());
    }

    #[test]
    fn the_video_section_shows_for_video_formats_and_its_fields_reach_the_render() {
        use daw_core::render::RenderFormat;
        let mut rt = crate::cursor::window(State::new());
        rt.update(|s, tx| s.open_render_dialog(tx));
        rt.frame(0.1);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("render-video-width")), "no video settings for WAV");
        assert_eq!(rt.state.render_video.each_ref().map(|t| t.text.clone()), ["1920", "1080", "30"], "the defaults");
        rt.update(|s, _| s.render_dialog.as_mut().unwrap().spec.format = RenderFormat::Mkv);
        rt.frame(0.2);
        crate::cursor::rect(&rt, "render-video-width");
        crate::cursor::rect(&rt, "render-video-presets");
        rt.update(|s, _| {
            s.render_video = ["1280", "720", "29,97"].map(rune_ui::TextEdit::new);
            s.render_dialog.as_mut().unwrap().spec.video.keep_aspect = false;
        });
        let (spec, path) = rt.state.render_choice().unwrap();
        assert_eq!((spec.video.width, spec.video.height, spec.video.fps, spec.video.keep_aspect), (1280, 720, 29.97, false), "a comma reads as a decimal point");
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("mkv"));
        rt.update(|s, _| {
            s.project.video.size = Some((800, 600));
            s.project.frame_rate = daw_core::FrameRate { base: 24, pulldown: daw_core::Pulldown::None };
            s.video_from(crate::video::VideoFrom::Project);
        });
        assert_eq!(rt.state.render_video.each_ref().map(|t| t.text.clone()), ["800", "600", "24"], "from the project's preferred size and frame rate");
        rt.update(|s, _| s.video_from(crate::video::VideoFrom::Cursor));
        assert!(rt.state.notice.as_deref().is_some_and(|n| n.contains("edit cursor")), "nothing to take it from says so");
        assert_eq!(rt.state.render_video[0].text, "800");
    }

    #[test]
    fn the_codec_picker_offers_what_the_file_holds() {
        use daw_core::render::RenderFormat;
        use daw_core::video::{VideoCodec, VideoSound};
        let mut rt = crate::cursor::window(State::new());
        rt.update(|s, tx| s.open_render_dialog(tx));
        rt.update(|s, _| s.render_dialog.as_mut().unwrap().spec.format = RenderFormat::Mov);
        rt.frame(0.1);
        crate::cursor::rect(&rt, "render-video-codec");
        let d = rt.state.render_dialog.as_mut().unwrap();
        super::pick_codec(d, "ProRes");
        assert_eq!(d.spec.video.codec, VideoCodec::ProRes);
        super::pick_format(d, "Mp4");
        assert_eq!((d.spec.format, d.spec.video.codec), (RenderFormat::Mp4, VideoCodec::H264), "MP4 can't hold ProRes");
        super::pick_codec(d, "Mjpeg");
        super::pick_format(d, "Mkv");
        assert_eq!(rt.state.render_choice().unwrap().0.video.codec, VideoCodec::Mjpeg, "and the render takes it");
        let d = rt.state.render_dialog.as_mut().unwrap();
        super::pick_format(d, "Webm");
        assert_eq!(d.spec.video.codec, VideoCodec::Vp8, "WebM takes VP8 first");
        super::pick_format(d, "Mpg");
        assert_eq!(d.spec.video.codec, VideoCodec::Mpeg1, "an MPEG-1 file holds MPEG-1");
        rt.update(|s, _| super::pick_format(s.render_dialog.as_mut().unwrap(), "Gif"));
        assert_eq!(rt.state.render_dialog.as_ref().unwrap().spec.video.codec, VideoCodec::Gif);
        rt.frame(0.15);
        rt.frame(0.18);
        crate::cursor::rect(&rt, "render-gif-low-bits");
        crate::cursor::rect(&rt, "render-gif-transparency");
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("render-video-audio")), "a GIF has no sound");
        rt.update(|s, _| super::pick_format(s.render_dialog.as_mut().unwrap(), "Avi"));
        assert_eq!(rt.state.render_dialog.as_ref().unwrap().spec.video.codec, VideoCodec::H264);
        rt.frame(0.2);
        crate::cursor::rect(&rt, "render-video-audio");
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("render-video-audio-kbps")), "AVI's usual 24-bit PCM has no bit rate");
        rt.update(|s, _| s.render_dialog.as_mut().unwrap().spec.video.audio = Some(VideoSound::Ac3));
        rt.frame(0.25);
        crate::cursor::rect(&rt, "render-video-audio-kbps");
        crate::cursor::rect(&rt, "render-video-quality");
        crate::cursor::rect(&rt, "render-video-kbps");
        rt.update(|s, _| s.render_dialog.as_mut().unwrap().spec.video.quality = Some(95));
        rt.frame(0.3);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("render-video-kbps")), "the quality factor takes the place of the bit rate");
        let (spec, path) = rt.state.render_choice().unwrap();
        assert_eq!((spec.format, spec.video.quality, path.extension().and_then(|e| e.to_str())), (RenderFormat::Avi, Some(95), Some("avi")));
    }

    /// A render to each new container and codec, through the render path, read back.
    #[test]
    fn renders_write_each_container_and_codec() {
        use daw_core::render::RenderFormat;
        use daw_core::video::VideoCodec;
        let dir = daw_core::scratch::path("daw-ui-render-containers");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.mp4");
        let red = daw_media::VideoOut { width: 160, height: 90, fps: daw_media::video::Rational(25, 1), ..Default::default() };
        daw_media::write_video(&source, 48_000, &vec![0.0; 48_000 * 4], red, |_, buf| buf.as_chunks_mut::<4>().0.fill([230, 20, 20, 255]), |_| {}).unwrap();
        let mut p = daw_core::Project::default();
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio(&source, 0.0, 2.0));
        p.tracks.push(t);
        let more = [(RenderFormat::Mpg, VideoCodec::Mpeg1), (RenderFormat::Ts, VideoCodec::Mpeg2), (RenderFormat::Flv, VideoCodec::Flv1), (RenderFormat::Webm, VideoCodec::Av1), (RenderFormat::Avi, VideoCodec::Dv), (RenderFormat::Mkv, VideoCodec::Huffyuv), (RenderFormat::Mp4, VideoCodec::Mpeg4)];
        for (format, codec) in [(RenderFormat::Avi, VideoCodec::Ffv1), (RenderFormat::Webm, VideoCodec::Vp9), (RenderFormat::Gif, VideoCodec::Gif)].into_iter().chain(more) {
            let out = dir.join(format!("out.{}", format.extension()));
            let video = daw_core::video::VideoSpec { width: 160, height: 90, fps: 10.0, codec, ..Default::default() };
            let rate = format.rate_for(44_100);
            crate::video::render(&p, &video, rate, &vec![0.0; rate as usize * 2 * 2], &out, 0.0, |_| {}).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            let mut f = daw_media::Frames::open(&out).unwrap();
            let img = f.at(1.0, (160, 90)).unwrap_or_else(|| panic!("{format:?} {codec:?}: {:?}", f.info));
            let mid = ((45 * 160 + 80) * 4) as usize;
            assert!(img.rgba[mid] > 150 && img.rgba[mid + 2] < 100, "{format:?}: {:?}", &img.rgba[mid..mid + 3]);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
