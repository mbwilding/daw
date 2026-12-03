//! The media browser: real folders on disk, filtered to audio and project files.

use crate::app::State;
use crate::kit::{self, card, caption, icon, stat};
use crate::theme::*;
use rune_ui::{El, TextEdit, col, row, text};
use std::path::{Path, PathBuf};

const LIMIT: usize = 400;

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

pub struct Browser {
    pub dir: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub selected: Option<PathBuf>,
    pub search: TextEdit,
    pub error: Option<String>,
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn documents() -> Option<PathBuf> {
    home().map(|h| h.join("Documents")).filter(|p| p.is_dir())
}

pub fn places() -> Vec<(&'static str, PathBuf)> {
    let Some(h) = home() else { return Vec::new() };
    [("Music", h.join("Music")), ("Documents", h.join("Documents")), ("Desktop", h.join("Desktop")), ("Home", h.clone())].into_iter().filter(|(_, p)| p.is_dir()).collect()
}

fn listable(path: &Path, dir: bool) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    if name.starts_with('.') {
        return false;
    }
    if dir {
        return true;
    }
    daw_media::is_audio(path) || path.extension().is_some_and(|e| e == daw_core::file::EXTENSION)
}

impl Browser {
    pub fn new() -> Self {
        let mut b = Self { dir: None, entries: Vec::new(), selected: None, search: TextEdit::new(""), error: None };
        if let Some((_, p)) = places().into_iter().next() {
            b.go(p);
        }
        b
    }

    pub fn go(&mut self, dir: PathBuf) {
        self.entries.clear();
        self.error = None;
        match std::fs::read_dir(&dir) {
            Ok(rd) => {
                for e in rd.flatten().take(LIMIT * 4) {
                    let path = e.path();
                    let Ok(meta) = e.metadata() else { continue };
                    if listable(&path, meta.is_dir()) {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.entries.push(Entry { path, name, dir: meta.is_dir(), size: meta.len() });
                    }
                }
                self.entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                self.entries.truncate(LIMIT);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.dir = Some(dir);
    }

    fn visible(&self) -> impl Iterator<Item = &Entry> {
        let q = self.search.text.trim().to_lowercase();
        self.entries.iter().filter(move |e| q.is_empty() || e.name.to_lowercase().contains(&q))
    }
}

fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

fn place_row(name: &'static str, path: PathBuf, current: bool, color: rune_ui::Color) -> El {
    row()
        .h(32.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(if current { fg(0.05) } else { fg(0.0) })
        .hover_fill(fg(0.05))
        .role("button")
        .label(format!("Open {name}"))
        .on_press(move |s: &mut State| s.browser.go(path.clone()))
        .child(icon::FOLDER.el(16.0, color))
        .child(text(name).font(BODY).color(if current { TEXT() } else { TEXT_2() }))
}

fn entry_row(e: &Entry, selected: bool, playing: bool) -> El {
    let path = e.path.clone();
    let dir = e.dir;
    let is_project = !dir && path.extension().is_some_and(|x| x == daw_core::file::EXTENSION);
    let (glyph, color) = if dir { (icon::FOLDER, hex(0x5B8CFF)) } else if is_project { (icon::FILE, CYAN()) } else { (icon::WAVE, ORANGE()) };
    let open = path.clone();
    let audio = !dir && !is_project;
    let mut r = row()
        .key(format!("entry-{}", e.name))
        .h(if dir { 32.0 } else { 44.0 })
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(9.0)
        .fill(if selected { CYAN().alpha(0.08) } else { fg(0.0) })
        .border(1.0, if selected { CYAN().alpha(0.35) } else { fg(0.0) })
        .hover_fill(fg(0.04))
        .role("button")
        .label(e.name.clone())
        .on_press(move |s: &mut State| {
            if dir {
                s.browser.go(path.clone());
            } else {
                s.browser.selected = Some(path.clone());
                if audio {
                    let stop = s.previewing(&path);
                    s.preview((!stop).then(|| path.clone()));
                }
            }
        })
        .on_double_press(move |s: &mut State| {
            if is_project {
                s.open_path(&open);
            } else if audio {
                s.preview(None);
                let (track, at) = (s.selected, s.cursor);
                s.add_media(std::slice::from_ref(&open), track, at);
            }
        })
        .child(glyph.el(16.0, color))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(e.name.clone()).font(BODY).color(TEXT()).truncate())
                .children((!dir).then(|| text(size_text(e.size)).font(MONO).color(FAINT()))),
        )
        .children(playing.then(|| text("▶").font(SMALL).color(CYAN())));
    if audio {
        r = r.drag_payload(crate::media::MediaDrag(e.path.clone())).drag_preview_label(e.name.clone());
    }
    r
}

/// The browser folded to a strip, with buttons to unfold it.
fn rail() -> El {
    col()
        .key("browser")
        .w(48.0)
        .h_full()
        .gap(8.0)
        .py(14.0)
        .items_center()
        .fill(SIDE().alpha(0.72))
        .child(kit::ghost_button("browser-show", icon::SIDEBAR, 30.0, "Show the browser (Ctrl+B)").on_press(|s: &mut State| s.toggle_browser()))
        .child(kit::ghost_button("browser-show-search", icon::SEARCH, 30.0, "Search").on_press(|s: &mut State| s.toggle_browser()))
}

pub fn view(s: &State) -> El {
    if s.settings.hide_browser {
        return rail();
    }
    let b = &s.browser;
    let current = b.dir.clone();
    let colors = [ORANGE(), TEAL(), VIOLET(), hex(0x5B8CFF)];
    let places = col().gap(2.0).child(caption("Places").pb(4.0)).children(places().into_iter().zip(colors).map(|((name, path), c)| {
        let on = current.as_ref() == Some(&path);
        place_row(name, path, on, c)
    }));
    let up = current.as_ref().and_then(|d| d.parent()).map(Path::to_path_buf);
    let heading = row()
        .gap(8.0)
        .center_y()
        .child(caption(&current.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Files".into())).grow(1.0).min_w(0.0).truncate())
        .children(up.map(|p| kit::ghost_button("browser-up", icon::UP, 24.0, "Up one folder").on_press(move |s: &mut State| s.browser.go(p.clone()))));
    let list: Vec<El> = b.visible().map(|e| entry_row(e, b.selected.as_ref() == Some(&e.path), s.previewing(&e.path))).collect();
    let body = if let Some(err) = &b.error {
        kit::empty_state(icon::FOLDER, "Can't read this folder", err)
    } else if list.is_empty() {
        kit::empty_state(icon::WAVE, "No audio here", "Audio files and projects in this folder show up here.")
    } else {
        col().gap(2.0).children(list)
    };
    let mut panel = col()
        .key("browser")
        .w(272.0)
        .h_full()
        .gap(14.0)
        .padding(14.0)
        .fill(SIDE().alpha(0.72))
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(kit::field::search("browser-search", &b.search, "Search this folder", |s: &mut State| &mut s.browser.search).grow(1.0).min_w(0.0))
                .child(kit::ghost_button("browser-hide", icon::SIDEBAR, 30.0, "Hide the browser (Ctrl+B)").on_press(|s: &mut State| s.toggle_browser())),
        )
        .child(places)
        .child(heading)
        .child(col().key("browser-list").grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::default()).child(body));
    if let Some(sel) = b.selected.as_ref().and_then(|p| b.entries.iter().find(|e| &e.path == p)) {
        let ext = sel.path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        panel = panel.child(
            card()
                .gap(10.0)
                .padding(12.0)
                .child(text(sel.name.clone()).font(NAME).color(TEXT()).truncate())
                .child(row().gap(18.0).child(stat("Format", text(ext).font(MONO).color(TEXT_2()))).child(stat("Size", text(size_text(sel.size)).font(MONO).color(TEXT_2()))))
                .child(text("Click to preview. Drag onto a track, or double click to add at the edit cursor.").font(SUB).color(FAINT()).wrap()),
        );
    }
    panel
}
