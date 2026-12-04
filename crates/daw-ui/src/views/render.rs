//! The render dialog: what stretch of time, the mix or stems, the format, and where it goes.

use crate::app::State;
use crate::kit::{self, ghost_button, icon, label};
use crate::theme::*;
use daw_core::render::{Bounds, RenderFormat, RenderSpec};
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
const PEAKS: [f32; 4] = [-0.1, -1.0, -3.0, -6.0];

impl State {
    pub fn open_render_dialog(&mut self, tx: &mut Tx) {
        let folder = self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(crate::views::browser::documents).unwrap_or_else(|| PathBuf::from("."));
        let mut spec = self.render_spec.clone();
        spec.bounds = match spec.bounds {
            Bounds::Loop if !self.project.has_loop() => Bounds::Project,
            Bounds::Regions if self.project.regions.is_empty() => Bounds::Project,
            Bounds::Items if self.item.is_none() => Bounds::Project,
            Bounds::Range { .. } => self.selection.map_or(Bounds::Project, |(start, end)| Bounds::Range { start, end }),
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
            Stems::Selected => self.selected.into_iter().collect(),
            Stems::All => self.project.tracks.iter().filter(|t| !t.items.is_empty() || self.project.is_folder(t.id)).map(|t| t.id).collect(),
        };
        spec.items = self.item.and_then(|r| self.item(r)).map(|i| i.id).into_iter().collect();
        let name = self.render_name.text.trim();
        let name = if name.is_empty() { "Render" } else { name };
        Some((spec, d.folder.join(format!("{name}.{}", d.spec.format.extension()))))
    }

    pub fn confirm_render_dialog(&mut self) {
        let Some((spec, base)) = self.render_choice() else { return };
        match self.start_render(spec, base) {
            Ok(_) => self.render_dialog = None,
            Err(e) => self.notice = Some(e),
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
    let anchor = key.to_string();
    row()
        .key(key)
        .w(220.0)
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
    row().w_full().gap(16.0).center_y().justify_between().child(text(name.to_string()).font(BODY).color(TEXT_2())).child(control)
}

fn secs(v: f64) -> String {
    if v == 0.0 { "None".into() } else { format!("{v} s") }
}

pub fn view(s: &State, d: &RenderDialog) -> El {
    let p = &s.project;
    let bounds = d.spec.bounds;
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
    let selected = s.selected.and_then(|id| p.track(id)).map(|t| t.name.clone());
    let formats: Vec<(String, String)> = RenderFormat::ALL.iter().map(|f| (format!("{f:?}"), f.label().to_string())).collect();
    let tails: Vec<(String, String)> = TAILS.iter().map(|&t| (t.to_string(), secs(t))).collect();
    let peaks: Vec<(String, String)> = std::iter::once(("off".to_string(), "Off".to_string())).chain(PEAKS.iter().map(|&db| (db.to_string(), format!("Peak at {db} dBFS")))).collect();
    let plan = s.render_choice().map(|(spec, base)| daw_core::render::plan(p, &spec, &base));
    let summary = match &plan {
        Some(Ok(jobs)) if jobs.len() == 1 => (format!("Writes {}", crate::kit::shown(&jobs[0].path)), DIM()),
        Some(Ok(jobs)) => (format!("Writes {} files, starting with {}", jobs.len(), jobs[0].path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())), DIM()),
        Some(Err(e)) => (format!("Can't render: {e}"), AMBER_TEXT()),
        None => (String::new(), DIM()),
    };
    let ready = matches!(plan, Some(Ok(_)));
    let busy = s.rendering.is_some();
    let replaces = match &plan {
        Some(Ok(jobs)) => jobs.iter().filter(|j| j.path.exists()).count(),
        _ => 0,
    };
    let location = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).center_y().radius(8.0).fill(fg(0.04)).border(1.0, fg(0.1)).child(text(d.folder.display().to_string()).font(BODY).color(TEXT()).truncate()))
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
        .w_full()
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .fill(WELL())
        .border(1.0, fg(0.12))
        .color(TEXT())
        .label("File name")
        .on_edit(|s: &mut State| &mut s.render_name)
        .on_submit(|s: &mut State, _| s.confirm_render_dialog());
    let card = col()
        .key("render-dialog")
        .w(560.0)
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
        .child(label("Name"))
        .child(name)
        .child(label("Location"))
        .child(location)
        .child(
            row()
                .w_full()
                .gap(24.0)
                .items_start()
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .child(label("Time"))
                        .child(bound("render-project", Bounds::Project, format!("Whole project, {:.1} s", p.end()), true))
                        .child(bound("render-selection", Bounds::Range { start: sel_a, end: sel_b }, if selection.is_some() { format!("Time selection, {:.1} s", sel_b - sel_a) } else { "Time selection".into() }, selection.is_some()))
                        .child(bound("render-loop", Bounds::Loop, if p.has_loop() { format!("Loop, {:.1} s", p.loop_range.1 - p.loop_range.0) } else { "Loop".into() }, p.has_loop()))
                        .child(bound("render-regions", Bounds::Regions, match regions {
                            0 => "Regions".into(),
                            1 => "1 region".into(),
                            n => format!("{n} regions, a file each"),
                        }, regions > 0))
                        .child(bound("render-item", Bounds::Items, match s.item.and_then(|r| s.item(r)) {
                            Some(i) => format!("Selected item, {:.1} s, through its track", i.length),
                            None => "Selected item".into(),
                        }, s.item.is_some())),
                )
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .child(label("Tracks"))
                        .child(tick("render-mix", d.spec.mix, false, "Master mix", true, |s| {
                            if let Some(d) = dialog(s) {
                                d.spec.mix = !d.spec.mix;
                            }
                        }))
                        .child(stem("render-stems-none", Stems::None, "No stems".into(), true))
                        .child(stem("render-stems-selected", Stems::Selected, selected.map_or("Selected track as a stem".into(), |n| format!("{n} as a stem")), s.selected.is_some()))
                        .child(stem("render-stems-all", Stems::All, "Every track as a stem".into(), !p.tracks.is_empty())),
                ),
        )
        .child(label("Output"))
        .child(field("Format", picker("render-format", d.spec.format.label().into(), formats, format!("{:?}", d.spec.format), |d, id| {
            if let Some(f) = RenderFormat::ALL.into_iter().find(|f| format!("{f:?}") == id) {
                d.spec.format = f;
            }
        })))
        .child(field("Tail", picker("render-tail", secs(d.spec.tail), tails, d.spec.tail.to_string(), |d, id| d.spec.tail = id.parse().unwrap_or(1.0))))
        .child(field("Normalise", picker("render-normalise", d.spec.normalise.map_or("Off".into(), |db| format!("Peak at {db} dBFS")), peaks, d.spec.normalise.map_or("off".into(), |db| db.to_string()), |d, id| d.spec.normalise = id.parse().ok())))
        .child(text(summary.0).font(SMALL).color(summary.1).wrap().max_w(520.0))
        .children((replaces > 0).then(|| text(if replaces == 1 { "One file is already there and will be replaced.".to_string() } else { format!("{replaces} files are already there and will be replaced.") }).font(SMALL).color(AMBER_TEXT())))
        .children(queue(s))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_end()
                .child(kit::text_button("render-cancel", "Cancel", None).on_press(|s: &mut State| s.render_dialog = None))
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
