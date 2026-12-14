//! The browser: folders of media and projects on disk, the effects and instruments, and a
//! search across all of them.

use crate::app::State;
use crate::kit::{self, card, caption, icon, stat};
use crate::theme::*;
use super::devices;
use rune_ui::{DragPayload, El, Mods, TextEdit, Tx, col, row, text};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::SystemTime;

const LIMIT: usize = 400;
const INDEX_MAX: usize = 50_000;
const INDEX_DEPTH: usize = 10;
const SKIP: [&str; 6] = ["node_modules", "target", "appdata", "library", "$recycle.bin", "my games"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    #[default]
    Media,
    Plugins,
    Projects,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Entry {
    fn project(&self) -> bool {
        !self.dir && daw_core::file::is_project(&self.path)
    }
}

pub struct Browser {
    pub dir: Option<PathBuf>,
    pub entries: Vec<Entry>,
    /// The file last clicked.
    pub selected: Option<PathBuf>,
    /// Every file chosen, by clicking or with Ctrl and Shift.
    pub picked: HashSet<PathBuf>,
    /// Where a Shift click's run starts.
    anchor: Option<PathBuf>,
    /// Bumped whenever `picked` changes.
    picks: u64,
    pub search: TextEdit,
    pub error: Option<String>,
    pub tab: Tab,
    /// The effect or instrument last clicked.
    pub device: Option<devices::Kind>,
    /// Every media file and project under the places, found in the background.
    pub index: Option<Arc<Vec<Entry>>>,
    indexing: Option<Receiver<Vec<Entry>>>,
    /// Bumped whenever `entries` changes, so what's drawn from them can be kept.
    generation: u64,
    cache: RefCell<Cache>,
}

/// The index the browser has found.
type Index = Arc<Vec<Entry>>;

/// What the browser worked out last, kept until what it came from changes.
#[derive(Default)]
struct Cache {
    projects: Option<(Index, Rc<[Entry]>)>,
    found: Option<(FoundKey, Rc<Found>)>,
    recent: Option<(Vec<PathBuf>, Rc<[Entry]>)>,
}

/// What a search's results depend on.
struct FoundKey {
    query: String,
    generation: u64,
    index: Option<Arc<Vec<Entry>>>,
    devices: Rc<[devices::Device]>,
}

impl FoundKey {
    fn same(&self, query: &str, generation: u64, index: Option<&Arc<Vec<Entry>>>, devices: &Rc<[devices::Device]>) -> bool {
        self.query == query && self.generation == generation && Rc::ptr_eq(&self.devices, devices) && match (&self.index, index) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// Media files and projects under `roots`, skipping hidden folders and ones full of other
/// things.
pub fn index(roots: &[PathBuf]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if kind.is_symlink() || name.starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                if depth < INDEX_DEPTH && !SKIP.contains(&name.to_lowercase().as_str()) {
                    stack.push((path, depth + 1));
                }
            } else if listable(&path, false) {
                let meta = e.metadata().ok();
                out.push(Entry { path, name, dir: false, size: meta.as_ref().map_or(0, |m| m.len()), modified: meta.and_then(|m| m.modified().ok()) });
                if out.len() >= INDEX_MAX {
                    return out;
                }
            }
        }
    }
    out
}

fn roots() -> Vec<PathBuf> {
    let all: Vec<PathBuf> = places().into_iter().filter(|(n, _)| *n != "Home").map(|(_, p)| p).collect();
    all.iter().filter(|p| !all.iter().any(|q| q != *p && p.starts_with(q))).cloned().collect()
}

/// Lower-case words of a search, all of which must match.
pub fn words(q: &str) -> Vec<String> {
    q.split_whitespace().map(str::to_lowercase).collect()
}

fn hit(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w))
}

/// What a search finds, each kind best first.
#[derive(Default)]
pub struct Found {
    pub media: Vec<Entry>,
    pub devices: Vec<devices::Device>,
    pub projects: Vec<Entry>,
}

pub const FOUND_MAX: usize = 60;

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

/// Named folders and where they are.
type Places = Vec<(String, PathBuf)>;

/// Drives on Windows; elsewhere the root and mounted volumes. Looked up again every few seconds,
/// so a drive plugged in shows up.
pub fn drives() -> Vec<(String, PathBuf)> {
    thread_local! {
        static SEEN: std::cell::RefCell<Option<(std::time::Instant, Places)>> = const { std::cell::RefCell::new(None) };
    }
    SEEN.with_borrow_mut(|seen| {
        if seen.as_ref().is_none_or(|(at, _)| at.elapsed().as_secs() >= 3) {
            *seen = Some((std::time::Instant::now(), list_drives()));
        }
        seen.as_ref().map(|(_, d)| d.clone()).unwrap_or_default()
    })
}

#[cfg(windows)]
fn list_drives() -> Vec<(String, PathBuf)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    const NO_ROOT: u32 = 1;
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const CDROM: u32 = 5;
    // SAFETY: plain Win32 calls with buffers that outlive them.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            let root = format!("{letter}:\\");
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind <= NO_ROOT {
                return None;
            }
            let mut label = [0u16; 261];
            let local = matches!(kind, REMOVABLE | FIXED | CDROM);
            let ready = local && unsafe { GetVolumeInformationW(wide.as_ptr(), label.as_mut_ptr(), label.len() as u32, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) } != 0;
            if local && !ready {
                return None;
            }
            let label = String::from_utf16_lossy(&label[..label.iter().position(|c| *c == 0).unwrap_or(0)]);
            let label = match (label.is_empty(), kind) {
                (false, _) => label,
                (true, FIXED) => "Local Disk".into(),
                (true, _) => String::new(),
            };
            let name = if label.is_empty() { format!("{letter}:") } else { format!("{label} ({letter}:)") };
            Some((name, PathBuf::from(root)))
        })
        .collect()
}

#[cfg(not(windows))]
fn list_drives() -> Vec<(String, PathBuf)> {
    let user = std::env::var("USER").unwrap_or_default();
    let mounts = [PathBuf::from("/Volumes"), PathBuf::from("/media").join(&user), PathBuf::from("/run/media").join(&user)];
    let mut out = vec![("Computer".to_string(), PathBuf::from("/"))];
    for dir in mounts {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                out.push((e.file_name().to_string_lossy().into_owned(), e.path()));
            }
        }
    }
    out
}

fn listable(path: &Path, dir: bool) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    if name.starts_with('.') {
        return false;
    }
    if dir {
        return true;
    }
    crate::media::placeable(path) || daw_core::file::is_project(path)
}

impl Browser {
    pub fn new() -> Self {
        let mut b = Self { dir: None, entries: Vec::new(), selected: None, picked: HashSet::new(), anchor: None, picks: 0, search: TextEdit::new(""), error: None, tab: Tab::Media, device: None, index: None, indexing: None, generation: 0, cache: RefCell::default() };
        if let Some((_, p)) = places().into_iter().next() {
            b.go(p);
        }
        b
    }

    pub fn go(&mut self, dir: PathBuf) {
        self.generation += 1;
        self.picked.clear();
        self.anchor = None;
        self.picks += 1;
        self.entries.clear();
        self.error = None;
        match std::fs::read_dir(&dir) {
            Ok(rd) => {
                for e in rd.flatten().take(LIMIT * 4) {
                    let path = e.path();
                    let Ok(meta) = e.metadata() else { continue };
                    if listable(&path, meta.is_dir()) {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.entries.push(Entry { path, name, dir: meta.is_dir(), size: meta.len(), modified: meta.modified().ok() });
                    }
                }
                self.entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
                self.entries.truncate(LIMIT);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.dir = Some(dir);
    }

    /// What the list shows now: the search's media, or this folder.
    fn with_shown<R>(&self, f: impl FnOnce(&[Entry]) -> R) -> R {
        if !self.search.text.trim().is_empty()
            && let Some((_, found)) = &self.cache.borrow().found
        {
            return f(&found.media);
        }
        f(&self.entries)
    }

    /// A search result picked with a plain click: the browser goes to where it lives (into it,
    /// for a folder), picks it there and clears the search.
    pub fn show_found(&mut self, path: &Path, dir: bool) {
        let at = if dir { Some(path) } else { path.parent() };
        let Some(at) = at else { return };
        self.search = TextEdit::new("");
        self.tab = Tab::Media;
        self.go(at.to_path_buf());
        if !dir {
            self.click(path, Mods::default());
        }
    }

    /// A click on the file at `path`: alone it chooses just that file, Ctrl or Cmd adds or
    /// takes it away, and Shift chooses the run from the last click to it.
    pub fn click(&mut self, path: &Path, mods: Mods) {
        self.picks += 1;
        self.selected = Some(path.to_path_buf());
        let run = self.anchor.as_deref().filter(|_| mods.shift).and_then(|from| {
            self.with_shown(|es| {
                let a = es.iter().position(|e| e.path == from)?;
                let b = es.iter().position(|e| e.path == path)?;
                Some(es[a.min(b)..=a.max(b)].iter().filter(|e| !e.dir).map(|e| e.path.clone()).collect::<Vec<_>>())
            })
        });
        let toggle = mods.cmd || mods.ctrl;
        if let Some(run) = run {
            if !toggle {
                self.picked.clear();
            }
            self.picked.extend(run);
            return;
        }
        self.anchor = Some(path.to_path_buf());
        if !toggle {
            self.picked.clear();
            self.picked.insert(path.to_path_buf());
        } else if !self.picked.remove(path) {
            self.picked.insert(path.to_path_buf());
        }
    }

    /// The chosen files that can go on the timeline, in the order the list shows them.
    pub fn chosen_media(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.with_shown(|es| es.iter().filter(|e| self.picked.contains(&e.path)).map(|e| e.path.clone()).collect());
        if out.len() < self.picked.len() {
            let rest: Vec<PathBuf> = self.picked.iter().filter(|p| !out.contains(p)).cloned().collect();
            out.extend(rest);
        }
        out.retain(|p| crate::media::placeable(p));
        out
    }

    /// What dragging the file at `path` carries: every chosen file when it's one of them.
    fn dragged(&self, path: &Path) -> Vec<PathBuf> {
        if self.picked.contains(path) && self.picked.len() > 1 { self.chosen_media() } else { vec![path.to_path_buf()] }
    }

    fn wants_index(&self) -> bool {
        !self.search.text.trim().is_empty() || self.tab == Tab::Projects
    }

    /// Start indexing when something needs it, and take a finished index. Returns whether
    /// one finished.
    pub fn poll(&mut self) -> bool {
        if self.index.is_none() && self.indexing.is_none() && self.wants_index() {
            let (tx, rx) = std::sync::mpsc::channel();
            let roots = roots();
            std::thread::Builder::new().name("daw-index".into()).spawn(move || tx.send(index(&roots))).ok();
            self.indexing = Some(rx);
        }
        let Some(Ok(found)) = self.indexing.as_ref().map(|rx| rx.try_recv()) else { return false };
        self.indexing = None;
        self.index = Some(Arc::new(found));
        true
    }

    /// The index, waiting for it if it's being built.
    pub fn index_now(&mut self) -> Arc<Vec<Entry>> {
        if let Some(rx) = self.indexing.take() {
            self.index = rx.recv().ok().map(Arc::new);
        }
        self.index.get_or_insert_with(|| Arc::new(index(&roots()))).clone()
    }

    pub fn indexing(&self) -> bool {
        self.indexing.is_some()
    }

    /// Project files under the places, newest first.
    pub fn projects(&self) -> Rc<[Entry]> {
        let Some(index) = &self.index else { return Rc::from([]) };
        let mut cache = self.cache.borrow_mut();
        if let Some((from, p)) = &cache.projects
            && Arc::ptr_eq(from, index)
        {
            return p.clone();
        }
        let mut p: Vec<Entry> = index.iter().filter(|e| e.project()).cloned().collect();
        p.sort_by_key(|e| std::cmp::Reverse(e.modified));
        let p: Rc<[Entry]> = p.into();
        cache.projects = Some((index.clone(), p.clone()));
        p
    }

    /// Everything matching `q`: this folder's entries before the rest of the index.
    pub fn find(&self, s: &State, q: &str) -> Found {
        self.search_with(&devices::all(s), q)
    }

    fn search_with(&self, all: &[devices::Device], q: &str) -> Found {
        let w = words(q);
        let mut media: Vec<Entry> = self.entries.iter().filter(|e| !e.project() && hit(&e.name, &w)).cloned().collect();
        let here: HashSet<PathBuf> = media.iter().map(|m| m.path.clone()).collect();
        for e in self.index.iter().flat_map(|i| i.iter()) {
            if media.len() >= FOUND_MAX {
                break;
            }
            if !e.project() && hit(&e.name, &w) && !here.contains(&e.path) {
                media.push(e.clone());
            }
        }
        media.truncate(FOUND_MAX);
        let devices = all.iter().filter(|d| d.matches(&w)).take(FOUND_MAX).cloned().collect();
        let projects = self.projects().iter().filter(|e| hit(&e.name, &w)).take(FOUND_MAX).cloned().collect();
        Found { media, devices, projects }
    }

    /// [`Browser::find`], worked out again only when the search, the folder, the index or the
    /// plugins change.
    fn found(&self, s: &State, q: &str) -> Rc<Found> {
        let all = devices::all(s);
        if let Some((key, found)) = &self.cache.borrow().found
            && key.same(q, self.generation, self.index.as_ref(), &all)
        {
            return found.clone();
        }
        let found = Rc::new(self.search_with(&all, q));
        self.cache.borrow_mut().found = Some((FoundKey { query: q.to_string(), generation: self.generation, index: self.index.clone(), devices: all }, found.clone()));
        found
    }

    /// The recent projects that are still there, newest first, looked for again only when
    /// the list changes.
    fn recent(&self, list: &[PathBuf]) -> Rc<[Entry]> {
        let mut cache = self.cache.borrow_mut();
        if let Some((from, r)) = &cache.recent
            && from.as_slice() == list
        {
            return r.clone();
        }
        let r: Rc<[Entry]> = list
            .iter()
            .filter_map(|p| {
                let meta = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                Some(Entry { path: p.clone(), name, dir: false, size: meta.len(), modified: meta.modified().ok() })
            })
            .collect();
        cache.recent = Some((list.to_vec(), r.clone()));
        r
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

fn place_row(name: &str, path: PathBuf, current: bool, glyph: kit::icon::Icon, color: rune_ui::Color) -> El {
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
        .child(glyph.el(16.0, color))
        .child(text(name.to_string()).font(BODY).color(if current { TEXT() } else { TEXT_2() }).truncate())
}

fn entry_row(e: &Entry, selected: bool, playing: bool, show_dir: bool) -> El {
    let path = e.path.clone();
    let dir = e.dir;
    let is_project = !dir && daw_core::file::is_project(&path);
    let image = daw_media::is_image(&path);
    let midi = daw_midi::smf::is_midi(&path);
    let (glyph, color) = if dir {
        (icon::FOLDER, hex(0x5B8CFF))
    } else if is_project {
        (icon::FILE, CYAN())
    } else if image {
        (icon::IMAGE, TEAL())
    } else if midi {
        (icon::PIANO, VIOLET())
    } else {
        (icon::WAVE, ORANGE())
    };
    let open = path.clone();
    let media = !dir && !is_project;
    let mut r = row()
        .key(format!("entry-{}", e.path.display()))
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
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let mods = tx.mods();
            let plain = !(mods.shift || mods.cmd || mods.ctrl);
            if show_dir && plain {
                s.browser.show_found(&path, dir);
                tx.scroll_into_view(format!("entry-{}", path.display()));
            } else if dir {
                s.browser.go(path.clone());
                return;
            } else {
                s.browser.click(&path, mods);
            }
            if dir {
                return;
            }
            if media && !image && !midi && !(mods.shift || mods.cmd || mods.ctrl) {
                let stop = s.previewing(&path);
                s.preview((!stop).then(|| path.clone()));
            }
        })
        .on_double_press(move |s: &mut State| {
            if is_project {
                s.open_path(&open);
            } else if media {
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
                .children((!dir && !show_dir).then(|| text(size_text(e.size)).font(MONO).color(FAINT())))
                .children((!dir && show_dir).then(|| text(e.path.parent().map(|p| p.display().to_string()).unwrap_or_default()).font(SUB).color(FAINT()).truncate())),
        )
        .children(playing.then(|| text("▶").font(SMALL).color(CYAN())));
    if media {
        let from = e.path.clone();
        let shown = e.path.clone();
        let name = e.name.clone();
        r = r
            .draggable(move |s: &State| Some(DragPayload::new(crate::media::MediaDrag(s.browser.dragged(&from)))))
            .drag_preview(move |s: &State| {
                let n = s.browser.dragged(&shown).len();
                let label = if n > 1 { format!("{n} files") } else { name.clone() };
                row().h(28.0).px(12.0).center_y().radius(8.0).fill(PANEL()).border(1.0, CYAN().alpha(0.5)).child(text(label).font(BODY).color(TEXT()))
            });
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
        .child(kit::ghost_button("browser-show", icon::SIDEBAR, 30.0, "Show the browser (Ctrl+Alt+X)").on_press(|s: &mut State| s.toggle_browser()))
        .child(kit::ghost_button("browser-show-search", icon::SEARCH, 30.0, "Search").on_press(|s: &mut State, tx: &mut Tx| {
            s.toggle_browser();
            tx.focus("browser-search", true);
        }))
}

fn tabs(current: Tab) -> El {
    kit::segmented_fill(&[(Tab::Media, "Media"), (Tab::Plugins, "Plugins"), (Tab::Projects, "Projects")], current, |s: &mut State, t| s.browser.tab = t)
}

/// A section whose heading folds it away.
fn foldable(s: &State, name: &'static str, rows: impl FnOnce() -> Vec<El>) -> El {
    let open = !s.settings.folded.contains(name);
    let head = row()
        .key(format!("browser-fold-{name}"))
        .gap(4.0)
        .pb(4.0)
        .center_y()
        .role("button")
        .label(format!("{name}: {}", if open { "fold away" } else { "show" }))
        .child(if open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT }.el(12.0, FAINT()))
        .child(caption(name))
        .on_press(move |s: &mut State| {
            if !s.settings.folded.remove(name) {
                s.settings.folded.insert(name.to_string());
            }
            s.save_settings();
        });
    col().gap(2.0).child(head).children(if open { rows() } else { Vec::new() })
}

pub(crate) fn section(name: &str, rows: Vec<El>) -> Option<El> {
    (!rows.is_empty()).then(|| col().gap(2.0).child(caption(name).pb(4.0)).children(rows))
}

pub(crate) fn list(key: &str, body: El) -> El {
    crate::kit::scroll_bar(col().key(key).grow(1.0).min_h(0.0).scroll(rune_ui::ScrollSpec::default()).child(body))
}

fn searching(b: &Browser) -> Option<El> {
    b.indexing().then(|| row().gap(8.0).px(10.0).center_y().child(text("Looking through your folders…").font(SMALL).color(FAINT())))
}

fn results(s: &State, q: &str) -> El {
    let b = &s.browser;
    let found = b.found(s, q);
    let rows = |es: &[Entry]| es.iter().map(|e| entry_row(e, b.picked.contains(&e.path), s.previewing(&e.path), true)).collect::<Vec<_>>();
    let sounds = section("Sounds", rows(&found.media));
    let plugins = section("Effects and instruments", found.devices.iter().map(|d| devices::row_el(s, d)).collect());
    let projects = section("Projects", rows(&found.projects));
    let mut order = vec![sounds, plugins, projects];
    match b.tab {
        Tab::Media => {}
        Tab::Plugins => order.swap(0, 1),
        Tab::Projects => order.rotate_right(1),
    }
    let empty = order.iter().all(Option::is_none);
    let body = col().gap(14.0).children(searching(b)).children(order.into_iter().flatten());
    list("browser-results", if empty && !b.indexing() { kit::empty_state(icon::SEARCH, "Nothing found", &format!("Nothing matches \"{}\".", q.trim())) } else { body })
}

fn plugins(s: &State) -> El {
    let all = devices::all(s);
    let builtin: Vec<El> = all.iter().filter(|d| d.format == daw_core::PluginFormat::Builtin).map(|d| devices::row_el(s, d)).collect();
    let effects: Vec<El> = all.iter().filter(|d| d.format != daw_core::PluginFormat::Builtin && !d.instrument).map(|d| devices::row_el(s, d)).collect();
    let instruments: Vec<El> = all.iter().filter(|d| d.format != daw_core::PluginFormat::Builtin && d.instrument).map(|d| devices::row_el(s, d)).collect();
    let scanning = s.plugin_scan.is_some();
    let rescan = kit::text_button("browser-rescan", if scanning { "Looking for plugins…" } else { "Rescan plugins" }, None).on_press(|s: &mut State| s.rescan_plugins());
    list(
        "browser-plugins",
        col().gap(14.0).child(super::prefs::paths_button("browser-paths")).child(rescan).children(section("Built in", builtin)).children(section("Effect plugins", effects)).children(section("Instrument plugins", instruments)),
    )
}

fn projects(s: &State) -> El {
    let b = &s.browser;
    let row_for = |e: &Entry| entry_row(e, b.picked.contains(&e.path), false, true);
    let recent = b.recent(&s.settings.recent);
    let found: Vec<El> = b.projects().iter().filter(|e| !recent.iter().any(|r| r.path == e.path)).map(row_for).collect();
    let recent: Vec<El> = recent.iter().map(row_for).collect();
    let body = if recent.is_empty() && found.is_empty() && !b.indexing() {
        kit::empty_state(icon::FILE, "No projects yet", "Projects you open or save, and those in your Music, Documents or Desktop folders, show up here.")
    } else {
        col().gap(14.0).children(section("Recent", recent)).children(searching(b)).children(section("In your folders", found))
    };
    list("browser-projects", body)
}

pub fn view(s: &State) -> El {
    if s.settings.hide_browser {
        return rail();
    }
    let b = &s.browser;
    let q = b.search.text.trim().to_string();
    let top = col()
        .gap(10.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(kit::field::search("browser-search", &b.search, "Search everything", |s: &mut State| &mut s.browser.search).grow(1.0).min_w(0.0))
                .child(kit::ghost_button("browser-hide", icon::SIDEBAR, 30.0, "Hide the browser (Ctrl+Alt+X)").on_press(|s: &mut State| s.toggle_browser())),
        )
        .child(tabs(b.tab));
    let panel = col().key("browser").w(s.browser_w()).h_full().gap(14.0).padding(14.0).fill(SIDE().alpha(0.72)).child(top);
    let device_card = || b.device.as_ref().and_then(|k| devices::all(s).iter().find(|d| &d.kind == k).map(|d| devices::card(s, d)));
    if !q.is_empty() {
        return panel.child(results(s, &q)).children(device_card());
    }
    match b.tab {
        Tab::Media => {}
        Tab::Plugins => return panel.child(plugins(s)).children(device_card()),
        Tab::Projects => return panel.child(projects(s)),
    }
    let current = b.dir.clone();
    let colors = [ORANGE(), TEAL(), VIOLET(), hex(0x5B8CFF)];
    let places = foldable(s, "Places", || {
        places().into_iter().zip(colors).map(|((name, path), c)| {
            let on = current.as_ref() == Some(&path);
            place_row(name, path, on, icon::FOLDER, c)
        }).collect()
    });
    let drives = foldable(s, "Drives", || {
        drives().into_iter().map(|(name, path)| {
            let on = current.as_ref() == Some(&path);
            place_row(&name, path, on, icon::DRIVE, DIM())
        }).collect()
    });
    let up = current.as_ref().and_then(|d| d.parent()).map(Path::to_path_buf);
    let name = current.as_ref().map(|d| d.file_name().map_or_else(|| d.display().to_string(), |n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "Files".into());
    let heading = caption(&name).truncate();
    let parent = up.map(|p| {
        row()
            .key("browser-up")
            .h(32.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(9.0)
            .hover_fill(fg(0.04))
            .role("button")
            .label("Up one folder")
            .help("Up one folder")
            .child(icon::FOLDER.el(16.0, hex(0x5B8CFF)))
            .child(text("..").font(BODY).color(TEXT()))
            .on_press(move |s: &mut State| s.browser.go(p.clone()))
    });
    let body = if let Some(err) = &b.error {
        kit::empty_state(icon::FOLDER, "Can't read this folder", err)
    } else if b.entries.is_empty() {
        kit::empty_state(icon::WAVE, "No media here", "Audio, video, image and MIDI files and projects in this folder show up here.")
    } else {
        let playing = b.entries.iter().position(|e| s.previewing(&e.path));
        crate::theme::memo("browser-entries", (b.generation, b.picks, playing), || {
            col().gap(2.0).children(b.entries.iter().enumerate().map(|(k, e)| entry_row(e, b.picked.contains(&e.path), playing == Some(k), false)))
        })
    };
    let mut panel = panel
        .child(places)
        .child(drives)
        .child(heading)
        .child(crate::kit::scroll_bar(col().key("browser-list").grow(1.0).min_h(0.0).gap(2.0).scroll(rune_ui::ScrollSpec::default()).children(parent).child(body)));
    if let Some(sel) = b.selected.as_ref().and_then(|p| b.entries.iter().find(|e| &e.path == p)) {
        let ext = sel.path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        panel = panel.child(
            card()
                .gap(10.0)
                .padding(12.0)
                .child(text(sel.name.clone()).font(NAME).color(TEXT()).truncate())
                .child(row().gap(18.0).child(stat("Format", text(ext).font(MONO).color(TEXT_2()))).child(stat("Size", text(size_text(sel.size)).font(MONO).color(TEXT_2()))))
                .child(text("Click to preview, Ctrl or Shift click to choose several. Drag onto a track, or double click to add at the edit cursor.").font(SUB).color(FAINT()).wrap()),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_a_search_result_goes_to_its_folder_picks_it_and_clears_the_search() {
        let root = daw_core::scratch::path("daw-found");
        std::fs::create_dir_all(root.join("Kicks/Deep")).unwrap();
        let boom = root.join("Kicks").join("Deep").join("boom.wav");
        std::fs::write(&boom, b"").unwrap();
        let mut s = State::new();
        s.browser.go(root.clone());
        s.browser.index = Some(Arc::new(index(std::slice::from_ref(&root))));
        s.browser.search = TextEdit::new("boom");
        let mut rt = crate::cursor::window(s);
        rt.frame(0.0);
        let key = format!("entry-{}", boom.display());
        let r = crate::cursor::rect(&rt, &key);
        let at = (r[0] + 20.0, r[1] + r[3] / 2.0);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(0.1);
        let b = &rt.state.browser;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(b.search.text, "", "the search clears");
        assert_eq!(b.dir.as_deref(), Some(root.join("Kicks").join("Deep").as_path()), "it goes to the file's folder");
        assert_eq!(b.selected.as_deref(), Some(boom.as_path()), "and picks the file there");
    }

    #[test]
    fn the_index_finds_audio_and_projects_but_not_hidden_or_skipped_folders() {
        let root = daw_core::scratch::path("daw-index");
        for d in ["Kicks/Deep", ".hidden", "node_modules"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["Kicks/Deep/boom.wav", "song.daw", "notes.txt", ".hidden/secret.wav", "node_modules/x.wav"] {
            std::fs::write(root.join(f), b"").unwrap();
        }
        let mut names: Vec<String> = index(std::slice::from_ref(&root)).into_iter().map(|e| e.name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["boom.wav", "song.daw"]);
        assert!(hit("Deep Kick 01.wav", &words("kick DEEP")));
        assert!(!hit("Deep Kick 01.wav", &words("kick snare")));
    }

    #[test]
    fn at_its_narrowest_the_browser_still_fits_its_three_tabs() {
        for tab in [super::Tab::Media, super::Tab::Plugins, super::Tab::Projects] {
            let mut s = crate::app::State::new();
            s.settings.sizes.browser = Some(0.0);
            s.browser.tab = tab;
            let rt = crate::cursor::window(s);
            let els = rt.elements();
            let panel = crate::cursor::rect(&rt, "browser");
            let inside = |r: [f32; 4], o: [f32; 4], m: f32| r[0] >= o[0] + m - 0.5 && r[0] + r[2] <= o[0] + o[2] - m + 0.5;
            let list = els.iter().find(|e| e.role == "tablist" && inside(e.rect, panel, 0.0)).expect("the tabs").rect;
            assert!(inside(list, panel, 14.0), "{tab:?}: the tabs sit inside the panel's padding: {list:?} in {panel:?}");
            let row = |r: [f32; 4]| r[1] >= list[1] && r[1] + r[3] <= list[1] + list[3];
            let tabs: Vec<_> = els.iter().filter(|e| e.role == "tab" && row(e.rect)).collect();
            assert_eq!(tabs.len(), 3, "{tab:?}: all three tabs");
            for t in tabs {
                let name = t.label.as_deref().unwrap_or_default();
                let words = els.iter().find(|e| e.text.as_deref() == Some(name) && row(e.rect)).expect("the tab's name").rect;
                assert!(inside(t.rect, list, 3.0), "{tab:?}: {name} stays inside the tabs' outline: {:?} in {list:?}", t.rect);
                assert!(inside(words, t.rect, 8.0), "{tab:?}: {name} fits its tab with room either side: {words:?} in {:?}", t.rect);
            }
        }
    }
}
