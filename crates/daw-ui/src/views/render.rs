//! The render dialog: what stretch of time, the mix or stems, the format, and where it goes.

use crate::app::State;
use crate::kit::{self, ghost_button, icon, label};
use crate::theme::*;
use daw_core::fx::Shaping;
use daw_core::render::{Bounds, Measure, Normalise, RenderFormat, RenderSpec, StemSound, WILDCARDS};
use rune_ui::{El, FileDialogOptions, PopupMenu, Tx, col, el, row, text, text_input};
use std::path::{Path, PathBuf};

/// Which tracks get a stem of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stems {
    None,
    Selected,
    All,
}

pub struct RenderDialog {
    pub spec: RenderSpec,
    pub folder: PathBuf,
    pub stems: Stems,
}

const TAILS: [f64; 6] = [0.0, 0.5, 1.0, 2.0, 4.0, 8.0];
const FADES: [f64; 7] = [0.0, 0.05, 0.1, 0.5, 1.0, 2.0, 5.0];
const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
const LIMITS: [f32; 5] = [-0.1, -0.3, -0.5, -1.0, -2.0];
/// The tags the dialog edits, in the order of `State::render_tags`.
const TAGS: [&str; 6] = ["Title", "Artist", "Album", "Genre", "Year", "Comment"];

/// The levels offered to normalise to by each measure, the first being where it starts.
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
        let stems = if spec.stems.is_empty() { Stems::None } else { Stems::Selected };
        self.render_name = rune_ui::TextEdit::new(self.project.name.clone());
        self.render_dialog = Some(RenderDialog { spec, folder, stems });
        tx.focus("render-name", true);
    }

    /// The settings the dialog shows, with its stems turned into tracks.
    fn render_choice(&self) -> Option<(RenderSpec, PathBuf)> {
        let d = self.render_dialog.as_ref()?;
        let mut spec = d.spec.clone();
        spec.stems = match d.stems {
            Stems::None => Vec::new(),
            Stems::Selected => self.selected_tracks(),
            Stems::All => {
                let raw = d.spec.stem_sound == StemSound::Raw;
                self.project.tracks.iter().filter(|t| !t.items.is_empty() || (!raw && self.project.is_folder(t.id))).map(|t| t.id).collect()
            }
        };
        spec.items = self.item.and_then(|r| self.item(r)).map(|i| i.id).into_iter().collect();
        let [title, artist, album, genre, year, comment] = self.render_tags.each_ref().map(|t| t.text.trim().to_string());
        spec.metadata = daw_core::render::Metadata { title, artist, album, genre, year, comment };
        let name = self.render_name.text.trim();
        let name = if name.is_empty() { "Render" } else { name };
        Some((spec, d.folder.join(format!("{name}.{}", d.spec.format.extension()))))
    }

    pub fn confirm_render_dialog(&mut self) {
        let Some((mut spec, base)) = self.render_choice() else { return };
        spec.dry_run = false;
        match self.start_render(spec, base) {
            Ok(_) => self.render_dialog = None,
            Err(e) => self.notice = Some(e),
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

    /// Queue what the dialog shows and leave it open for the next one.
    pub fn queue_render_dialog(&mut self) {
        let Some((spec, base)) = self.render_choice() else { return };
        match self.queue_render(spec, base) {
            Ok(files) => self.notice = Some(format!("Queued {}, {} in the queue", if files.len() == 1 { "1 file".to_string() } else { format!("{} files", files.len()) }, self.render_queue.len())),
            Err(e) => self.notice = Some(e),
        }
    }
}

fn dialog(s: &mut State) -> Option<&mut RenderDialog> {
    s.render_dialog.as_mut()
}

fn tick(key: &str, on: bool, round: bool, name: &str, enabled: bool, press: impl Fn(&mut State) + 'static) -> El {
    let accent = if enabled { CYAN() } else { fg(0.2) };
    let mark = el().size(16.0, 16.0).radius(if round { 8.0 } else { 4.0 }).border(1.5, if on { accent } else { fg(0.3) }).center().children(on.then(|| el().size(8.0, 8.0).radius(if round { 4.0 } else { 2.0 }).fill(accent)));
    let r = row().key(key).gap(10.0).py(3.0).center_y().role(if round { "radio" } else { "checkbox" }).label(name.to_string()).child(mark).child(text(name.to_string()).font(BODY).color(if enabled { TEXT() } else { GHOST() }));
    if enabled { r.on_press(move |s: &mut State| press(s)) } else { r }
}

fn picker(key: &str, value: String, options: Vec<(String, String)>, current: String, pick: fn(&mut RenderDialog, &str)) -> El {
    picker_w(key, 180.0, value, options, current, pick)
}

fn picker_w(key: &str, w: f32, value: String, options: Vec<(String, String)>, current: String, pick: fn(&mut RenderDialog, &str)) -> El {
    let anchor = key.to_string();
    row()
        .key(key)
        .w(w)
        .h(32.0)
        .px(10.0)
        .center_y()
        .justify_between()
        .radius(8.0)
        .fill(fg(0.04))
        .border(1.0, fg(0.1))
        .hover_fill(fg(0.08))
        .role("button")
        .label(value.clone())
        .child(text(value).font(BODY).color(TEXT()).truncate())
        .child(kit::icon::CHEVRON_DOWN.el(12.0, DIM()))
        .on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(PopupMenu::picker(options.clone(), &current), anchor.clone(), move |s: &mut State, picked, _| {
                if let (Some(id), Some(d)) = (picked, dialog(s)) {
                    pick(d, id);
                }
            });
        })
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
            .child(col().w_full().gap(6.0).max_h(160.0).scroll(rune_ui::ScrollSpec::default()).children(rows))
            .child(row().w_full().gap(10.0).justify_end().child(kit::text_button("render-queue-clear", "Clear", None).on_press(|s: &mut State| s.clear_render_queue())).child(run)),
    )
}

fn field(name: &str, control: El) -> El {
    row().w_full().gap(12.0).center_y().justify_between().child(text(name.to_string()).font(BODY).color(TEXT_2()).truncate().min_w(0.0)).child(control)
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

fn khz(rate: u32) -> String {
    let k = rate as f64 / 1000.0;
    if k.fract() == 0.0 { format!("{k:.0} kHz") } else { format!("{k:.1} kHz") }
}

fn level(v: f32) -> String {
    if v.is_finite() { format!("{v:.1}") } else { "-inf".into() }
}

fn toggle(key: &str, on: bool, name: &str, enabled: bool, flip: fn(&mut RenderDialog)) -> El {
    tick(key, on, false, name, enabled, move |s| {
        if let Some(d) = dialog(s) {
            flip(d);
        }
    })
}

/// The levels of each file the last render made or measured.
fn stats(s: &State) -> Option<El> {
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
    Some(col().w_full().gap(4.0).child(section("Last render")).child(header).children(rows).children(more))
}

pub fn view(s: &State, d: &RenderDialog) -> El {
    let p = &s.project;
    let spec = &d.spec;
    let bounds = spec.bounds;
    let selection = s.selection.filter(|(a, b)| b > a);
    let regions = p.regions.len();
    let bound = |key: &str, b: Bounds, name: String, enabled: bool| {
        let on = std::mem::discriminant(&bounds) == std::mem::discriminant(&b);
        tick(key, on, true, &name, enabled, move |s| {
            if let Some(d) = dialog(s) {
                d.spec.bounds = b;
            }
        })
    };
    let (sel_a, sel_b) = selection.unwrap_or((0.0, 0.0));
    let stem = |key: &str, v: Stems, name: String, enabled: bool| {
        tick(key, d.stems == v, true, &name, enabled, move |s| {
            if let Some(d) = dialog(s) {
                d.stems = v;
            }
        })
    };
    let picked = s.selected_tracks();
    let selected = match picked.len() {
        0 => "Selected tracks as stems".to_string(),
        1 => p.track(picked[0]).map_or("Selected track as a stem".into(), |t| format!("{} as a stem", t.name)),
        n => format!("{n} selected tracks as stems"),
    };
    let sounds: Vec<(String, String)> = StemSound::ALL.iter().map(|v| (format!("{v:?}"), v.label().to_string())).collect();
    let format = spec.format;
    let formats: Vec<(String, String)> = RenderFormat::ALL.iter().map(|f| (format!("{f:?}"), f.label().to_string())).collect();
    let tails: Vec<(String, String)> = TAILS.iter().map(|&t| (t.to_string(), secs(t))).collect();
    let fades: Vec<(String, String)> = FADES.iter().map(|&t| (t.to_string(), secs(t))).collect();
    let project_rate = s.media.rate();
    let written = format.rate_for(spec.rate.unwrap_or(project_rate));
    let rates: Vec<(String, String)> = std::iter::once(("project".to_string(), format!("Project, {}", khz(project_rate)))).chain(RATES.iter().map(|&r| (r.to_string(), khz(r)))).collect();
    let rate_shown = match spec.rate {
        None => format!("Project, {}", khz(project_rate)),
        Some(r) => khz(r),
    };
    let rate_note = (written != spec.rate.unwrap_or(project_rate)).then(|| format!("{} is written at {}", format.label(), khz(written)));
    let bitrates: Vec<(String, String)> = format.bitrates().iter().map(|&k| (k.to_string(), format!("{k} kbps"))).collect();
    let measures: Vec<(String, String)> = std::iter::once(("off".to_string(), "Off".to_string())).chain(Measure::ALL.iter().map(|m| (format!("{m:?}"), m.label().to_string()))).collect();
    let norm = spec.normalise;
    let target_opts: Vec<(String, String)> = norm.map_or(Vec::new(), |n| targets(n.measure).iter().map(|&v| (v.to_string(), format!("{v} {}", n.measure.unit()))).collect());
    let limits: Vec<(String, String)> = std::iter::once(("off".to_string(), "Off".to_string())).chain(LIMITS.iter().map(|&v| (v.to_string(), format!("{v} dBTP")))).collect();
    let shapings: Vec<(String, String)> = Shaping::ALL.iter().map(|sh| (format!("{sh:?}"), sh.name().to_string())).collect();
    let plan = s.render_choice().map(|(spec, base)| daw_core::render::plan(p, &spec, &base, &crate::media::stamp()));
    let ready = matches!(plan, Some(Ok(_)));
    let busy = s.rendering.is_some();
    let names: Vec<El> = match &plan {
        Some(Ok(jobs)) => {
            let shown = jobs.iter().take(4).map(|j| text(j.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())).font(MONO).color(TEXT_2()).truncate());
            let more = (jobs.len() > 4).then(|| text(format!("and {} more", jobs.len() - 4)).font(SMALL).color(DIM()));
            std::iter::once(text(if jobs.len() == 1 { "Writes 1 file".to_string() } else { format!("Writes {} files", jobs.len()) }).font(SMALL).color(DIM())).chain(shown).chain(more).collect()
        }
        Some(Err(e)) => vec![text(format!("Can't render: {e}")).font(SMALL).color(AMBER_TEXT()).wrap()],
        None => Vec::new(),
    };
    let replaces = match &plan {
        Some(Ok(jobs)) if !spec.keep_existing => jobs.iter().filter(|j| j.path.exists()).count(),
        _ => 0,
    };
    let location = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.1)).child(text(crate::kit::shown(&d.folder)).font(BODY).color(TEXT()).truncate()))
        .child(kit::text_button("render-browse", "Browse…", None).on_press_tx(|s: &mut State, tx: &mut Tx| {
            let start = s.render_dialog.as_ref().map(|d| d.folder.clone());
            let options = FileDialogOptions { title: "Choose where renders go".into(), directory: start, ..FileDialogOptions::default() };
            tx.open_folder(options, |s: &mut State, r, _| {
                if let (Some(dir), Some(d)) = (s.chosen(r), s.render_dialog.as_mut()) {
                    d.folder = dir;
                }
            });
        }));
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
    let wildcards: Vec<(String, String)> = WILDCARDS.iter().map(|(w, what)| (w.to_string(), format!("{w}  {what}"))).collect();
    let wildcard_button = kit::text_button("render-wildcards", "Wildcards", None).on_press_tx(move |_: &mut State, tx: &mut Tx| {
        tx.popup_menu(PopupMenu::picker(wildcards.clone(), ""), "render-wildcards".to_string(), |s: &mut State, picked, tx| {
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
            field("Format", picker("render-format", format.label().into(), formats, format!("{format:?}"), |d, id| {
                if let Some(f) = RenderFormat::ALL.into_iter().find(|f| format!("{f:?}") == id) {
                    d.spec.format = f;
                    if !f.bitrates().contains(&d.spec.kbps()) {
                        d.spec.bitrate = None;
                    }
                }
            })),
            field_if("Bit rate", lossy_audio, {
                let p = picker("render-bitrate", format!("{} kbps", spec.kbps()), bitrates, spec.kbps().to_string(), |d, id| d.spec.bitrate = id.parse().ok());
                if lossy_audio { p } else { p.disabled(true) }
            }),
            field("Tail", picker("render-tail", secs(spec.tail), tails, spec.tail.to_string(), |d, id| d.spec.tail = id.parse().unwrap_or(1.0))),
        ],
        vec![
            field("Sample rate", picker("render-rate", rate_shown, rates, spec.rate.map_or("project".into(), |r| r.to_string()), |d, id| d.spec.rate = id.parse().ok())),
            field("Channels", picker("render-channels", if spec.mono { "Mono".into() } else { "Stereo".into() }, vec![("stereo".into(), "Stereo".into()), ("mono".into(), "Mono".into())], if spec.mono { "mono".into() } else { "stereo".into() }, |d, id| d.spec.mono = id == "mono")),
            field("Fade in", picker("render-fade-in", secs(spec.fade_in), fades.clone(), spec.fade_in.to_string(), |d, id| d.spec.fade_in = id.parse().unwrap_or(0.0))),
            field("Fade out", picker("render-fade-out", secs(spec.fade_out), fades, spec.fade_out.to_string(), |d, id| d.spec.fade_out = id.parse().unwrap_or(0.0))),
        ],
    );
    let levels = pair(
        vec![
            field("Normalise", picker("render-normalise", norm.map_or("Off".into(), |n| n.measure.label().to_string()), measures, norm.map_or("off".into(), |n| format!("{:?}", n.measure)), |d, id| {
                d.spec.normalise = Measure::ALL.into_iter().find(|m| format!("{m:?}") == id).map(|measure| {
                    let was = d.spec.normalise;
                    let keep = was.filter(|w| w.measure.unit() == measure.unit()).map(|w| w.target);
                    Normalise { measure, target: keep.unwrap_or(targets(measure)[0]), only_louder: was.is_some_and(|w| w.only_louder), together: was.is_some_and(|w| w.together) }
                });
            })),
            field_if("Target", norm.is_some(), {
                let p = picker("render-target", norm.map_or("—".into(), |n| format!("{} {}", n.target, n.measure.unit())), target_opts, norm.map_or(String::new(), |n| n.target.to_string()), |d, id| {
                    if let (Some(n), Ok(v)) = (d.spec.normalise.as_mut(), id.parse()) {
                        n.target = v;
                    }
                });
                if norm.is_some() { p } else { p.disabled(true) }
            }),
            toggle("render-only-louder", norm.is_some_and(|n| n.only_louder), "Only turn down, never up", norm.is_some(), |d| {
                if let Some(n) = d.spec.normalise.as_mut() {
                    n.only_louder = !n.only_louder;
                }
            }),
            toggle("render-together", norm.is_some_and(|n| n.together), "Same gain for every file", norm.is_some(), |d| {
                if let Some(n) = d.spec.normalise.as_mut() {
                    n.together = !n.together;
                }
            }),
        ],
        vec![
            field("Limit true peak", picker("render-limit", spec.limit.map_or("Off".into(), |v| format!("{v} dBTP")), limits, spec.limit.map_or("off".into(), |v| v.to_string()), |d, id| d.spec.limit = id.parse().ok())),
            toggle("render-dither", spec.dither && dither_ok, if dither_ok { "Dither" } else { "Dither (16 and 24-bit only)" }, dither_ok, |d| d.spec.dither = !d.spec.dither),
            field_if("Noise shaping", spec.dither && dither_ok, {
                let p = picker("render-shaping", spec.shaping.name().into(), shapings, format!("{:?}", spec.shaping), |d, id| {
                    if let Some(sh) = Shaping::ALL.into_iter().find(|sh| format!("{sh:?}") == id) {
                        d.spec.shaping = sh;
                    }
                });
                if spec.dither && dither_ok { p } else { p.disabled(true) }
            }),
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
    let body = col()
        .key("render-body")
        .w_full()
        .max_h(tall - 130.0)
        .gap(8.0)
        .pr(6.0)
        .scroll(rune_ui::ScrollSpec::default())
        .child(label("Name"))
        .child(row().w_full().gap(8.0).center_y().child(name).child(wildcard_button))
        .child(label("Location"))
        .child(location)
        .child(
            row()
                .w_full()
                .gap(24.0)
                .items_start()
                .pt(4.0)
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .w(0.0)
                        .child(label("Time"))
                        .child(bound("render-project", Bounds::Project, format!("Whole project, {:.1} s", p.end()), true))
                        .child(bound("render-selection", Bounds::Range { start: sel_a, end: sel_b }, if selection.is_some() { format!("Time selection, {:.1} s", sel_b - sel_a) } else { "Time selection".into() }, selection.is_some()))
                        .child(bound("render-loop", Bounds::Loop, if p.has_loop() { format!("Loop, {:.1} s", p.loop_range.1 - p.loop_range.0) } else { "Loop".into() }, p.has_loop()))
                        .child(bound("render-regions", Bounds::Regions, match regions {
                            0 => "Regions".into(),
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
                        .child(bound("render-item", Bounds::Items, match s.item.and_then(|r| s.item(r)) {
                            Some(i) => format!("Selected item, {:.1} s, through its track", i.length),
                            None => "Selected item".into(),
                        }, s.item.is_some())),
                )
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .w(0.0)
                        .child(label("Tracks"))
                        .child(toggle("render-mix", spec.mix, "Master mix", true, |d| d.spec.mix = !d.spec.mix))
                        .child(stem("render-stems-none", Stems::None, "No stems".into(), true))
                        .child(stem("render-stems-selected", Stems::Selected, selected, !picked.is_empty()))
                        .child(stem("render-stems-all", Stems::All, "Every track as a stem".into(), !p.tracks.is_empty()))
                        .child(field_if("Stems", d.stems != Stems::None, {
                            let p = picker_w("render-stem-sound", 200.0, spec.stem_sound.label().into(), sounds, format!("{:?}", spec.stem_sound), |d, id| {
                                if let Some(v) = StemSound::ALL.into_iter().find(|v| format!("{v:?}") == id) {
                                    d.spec.stem_sound = v;
                                }
                            });
                            if d.stems != Stems::None { p } else { p.disabled(true) }
                        }).pt(4.0))
                        .child(toggle("render-mono-media", spec.mono_media, "Tracks with only mono media to mono files", d.stems != Stems::None && !spec.mono, |d| d.spec.mono_media = !d.spec.mono_media))
                        .child(toggle("render-one-file", spec.one_file, "Stems in one multichannel file", d.stems != Stems::None && spec.format.holds_many_channels(), |d| d.spec.one_file = !d.spec.one_file)),
                ),
        )
        .child(section("Output"))
        .child(output)
        .children(rate_note.map(|n| text(n).font(SMALL).color(DIM())))
        .child(section("Level"))
        .child(levels)
        .child(section("Tags"))
        .child(pair(vec![tag(0), tag(2), tag(4)], vec![tag(1), tag(3), tag(5)]))
        .child(section("Options"))
        .child(options)
        .child(col().w_full().gap(3.0).pt(6.0).children(names))
        .children((replaces > 0).then(|| text(if replaces == 1 { "One file is already there and will be replaced.".to_string() } else { format!("{replaces} files are already there and will be replaced.") }).font(SMALL).color(AMBER_TEXT())))
        .children(stats(s))
        .children(queue(s));
    let card = col()
        .key("render-dialog")
        .w(720.0)
        .max_h(tall)
        .padding(20.0)
        .gap(10.0)
        .radius(14.0)
        .fill(PANEL().alpha(0.97))
        .border(1.0, fg(0.1))
        .shadow(20.0, 60.0, SHADOW())
        .role("dialog")
        .label("Render")
        .on_press(|_: &mut State| {})
        .child(text("Render").font(TITLE).color(TEXT()))
        .child(body)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_end()
                .child(kit::text_button("render-cancel", "Cancel", None).on_press(|s: &mut State| s.render_dialog = None))
                .child({
                    let b = kit::text_button("render-dry-run", "Dry run", None).help("Measure each file's levels without writing anything");
                    if ready && !busy { b.on_press(|s: &mut State| s.dry_run_render_dialog()) } else { b.opacity(0.5) }
                })
                .child({
                    let b = kit::text_button("render-queue-add", "Add to queue", None);
                    if ready { b.on_press(|s: &mut State| s.queue_render_dialog()) } else { b.opacity(0.5) }
                })
                .child({
                    let b = kit::text_button("render-confirm", if busy { "Render next" } else { "Render" }, Some(CYAN()));
                    if ready { b.on_press(|s: &mut State| s.confirm_render_dialog()) } else { b.opacity(0.5) }
                }),
        );
    el().key("render-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(hex(0x000000).alpha(0.45)).center().on_press(|s: &mut State| s.render_dialog = None).child(card)
}
