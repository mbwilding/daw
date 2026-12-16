//! Browse and search for media in the current folder.

mod search;

use crate::app::State;
use crate::kit::{self, card, caption, icon, stat};
use crate::theme::*;
use rune_ui::{DragPayload, El, Mods, TextEdit, Tx, col, row, text};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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
    pub(crate) project_dir: Option<PathBuf>,
    reveal: Option<Entry>,
    listing: Option<std::sync::mpsc::Receiver<std::io::Result<Vec<Entry>>>>,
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
    matches: search::Search,
    /// MCP searches are separate, so they never change the visible query or results.
    tools: search::Search,
    /// Bumped whenever `entries` changes, so what's drawn from them can be kept.
    generation: u64,
}

/// Lower-case words of a search, all of which must match.
pub fn words(q: &str) -> Vec<String> {
    q.split_whitespace().map(str::to_lowercase).collect()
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

/// Named folders and where they are.
type Places = Vec<(String, PathBuf)>;

/// Drives on Windows; elsewhere the root and mounted volumes. Looked up again every few seconds,
/// so a drive plugged in shows up.
pub fn drives() -> Vec<(String, PathBuf)> {
    // Documentation scenes must not enumerate the contributor's volumes.
    if cfg!(debug_assertions)
        && !crate::app::windowed()
        && std::env::var_os("DAW_DOCS_PANEL").is_some()
    {
        return Vec::new();
    }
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
    crate::media::placeable(path)
}

impl Browser {
    pub fn new() -> Self {
        let mut b = Self { dir: None, project_dir: None, listing: None, reveal: None, entries: Vec::new(), selected: None, picked: HashSet::new(), anchor: None, picks: 0, search: TextEdit::new(""), error: None, matches: Default::default(), tools: Default::default(), generation: 0 };
        if let Some((_, p)) = places().into_iter().next() {
            b.go(p);
        }
        b
    }

    fn start_folder(&mut self, dir: PathBuf) {
        self.listing = None;
        self.reveal = None;
        self.matches = Default::default();
        self.search = TextEdit::new("");
        self.selected = None;
        self.generation += 1;
        self.picked.clear();
        self.anchor = None;
        self.picks += 1;
        self.entries.clear();
        self.error = None;
        self.dir = Some(dir);
    }

    fn read_folder(dir: &Path) -> std::io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for e in std::fs::read_dir(dir)?.flatten().take(LIMIT * 4) {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if listable(&path, meta.is_dir()) {
                let name = e.file_name().to_string_lossy().into_owned();
                entries.push(Entry { path, name, dir: meta.is_dir(), size: meta.len() });
            }
        }
        entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
        entries.truncate(LIMIT);
        Ok(entries)
    }

    fn finish_folder(&mut self, result: std::io::Result<Vec<Entry>>) {
        self.listing = None;
        self.generation += 1;
        match result {
            Ok(entries) => self.entries = entries,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn go(&mut self, dir: PathBuf) {
        let result = Self::read_folder(&dir);
        self.start_folder(dir);
        self.finish_folder(result);
    }

    fn poll_folder(&mut self) -> bool {
        let Some(job) = &self.listing else { return false };
        match job.try_recv() {
            Ok(result) => self.finish_folder(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(_) => self.finish_folder(Err(std::io::Error::other("Folder loading stopped"))),
        }
        true
    }

    /// What the list shows now: the search's media, or this folder.
    fn with_shown<R>(&self, f: impl FnOnce(&[Entry]) -> R) -> R {
        let q = self.search.text.trim();
        if q.is_empty() { f(&self.entries) } else { f(&self.found(q)) }
    }

    /// Wait for a background folder read before scrolling to a recursive result.
    pub(crate) fn finish_reveal(&mut self, tx: &mut Tx) {
        if self.listing.is_some() { return; }
        let Some(picked) = self.reveal.take() else { return };
        if self.error.is_some() || !self.search.text.is_empty() { return; }
        let path = picked.path.clone();
        if !self.entries.iter().any(|e| e.path == path) {
            // A recursive match may lie beyond the folder listing's display cap.
            if self.entries.len() != LIMIT { return; }
            self.entries.pop();
            self.entries.push(picked);
            self.entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
            self.generation += 1;
        }
        self.click(&path, Mods::default());
        tx.scroll_into_view(format!("entry-{}", path.display()));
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

    /// Start only for a visible, non-empty search. Changing folders, hiding the
    /// browser or clearing the field discards the old receiver immediately.
    pub fn poll(&mut self, wake: Option<&rune_ui::Waker>, visible: bool) -> bool {
        let folder = self.poll_folder();
        let q = self.search.text.trim();
        let changed = if let Some(dir) = self.dir.as_ref().filter(|_| visible && !q.is_empty()) {
            self.matches.poll(q, || search::Scope::Folder(dir.clone()), wake)
        } else {
            self.matches.clear()
        };
        if changed { self.generation += 1; }
        changed || folder
    }

    pub fn indexing(&self) -> bool { self.matches.busy() }
    fn found(&self, q: &str) -> Rc<[Entry]> { self.matches.results(q) }
    fn truncated(&self) -> bool { self.matches.truncated }
    fn search_error(&self) -> Option<&str> { self.matches.error.as_deref() }

    pub(crate) fn tool_search(&mut self, query: &str) -> (Rc<[Entry]>, bool, bool) {
        let query = query.trim();
        self.tools.poll(query, || search::Scope::Places(home()), None);
        (self.tools.results(query), self.tools.busy(), self.tools.truncated)
    }
}

impl State {
    /// Dropping the previous receiver on navigation prevents a slow share
    /// from replacing the new location when its read completes.
    pub(crate) fn browse_media(&mut self, dir: PathBuf) {
        if self.waker.is_none() {
            self.browser.go(dir);
            return;
        }
        self.browser.start_folder(dir.clone());
        match self.on_thread("media-folder", move || Browser::read_folder(&dir)) {
            Ok(job) => self.browser.listing = Some(job),
            Err(e) => self.browser.error = Some(e),
        }
    }

    pub(crate) fn project_media(&mut self, path: &Path) {
        let Ok(path) = std::path::absolute(path) else { return };
        if let Some(dir) = path.parent() {
            self.browser.project_dir = Some(dir.to_path_buf());
            self.browse_media(dir.to_path_buf());
        }
    }

    pub(crate) fn favorite_media(&self, dir: &Path) -> bool {
        self.settings.favorite_folders.iter().any(|p| daw_core::settings::same_file(p,dir))
    }

    pub(crate) fn toggle_favorite_media(&mut self, dir: PathBuf) {
        if self.favorite_media(&dir) {
            self.settings.favorite_folders.retain(|p| !daw_core::settings::same_file(p,&dir));
        } else {
            self.settings.favorite_folders.insert(0,dir);
            self.settings.folded.remove("Favorites");
        }
        self.save_settings();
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

fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn favorite_button(s: &State, key: &str, dir: PathBuf) -> El {
    let favorite = s.favorite_media(&dir);
    let star = icon::Icon { filled: favorite, ..icon::STAR };
    let help = if favorite { "Remove from Favorites" } else { "Add folder to Favorites" };
    kit::icon_button(key, star, [26.; 2], favorite.then(AMBER), help)
        .on_press(move |s: &mut State| s.toggle_favorite_media(dir.clone()))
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
        .help(path.display().to_string())
        .label(format!("Open {name}"))
        .on_press(move |s: &mut State| s.browse_media(path.clone()))
        .child(glyph.el(16.0, color))
        .child(text(name.to_string()).font(BODY).color(if current { TEXT() } else { TEXT_2() }).min_w(0.).grow(1.).truncate())
}

fn toggle_preview(s: &mut State, path: &Path) {
    s.preview((!s.previewing(path)).then(|| path.to_path_buf()));
}

fn auditionable(path: &Path) -> bool {
    !daw_media::is_image(path) && !daw_midi::smf::is_midi(path)
}

/// Keep navigation local to the browser, including its search field.
fn media_key(s: &mut State, event: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    use rune_ui::Key;
    if event.mods != Mods::default() || !matches!(event.key, Key::Up | Key::Down) { return false; }
    let audition = s.settings.auto_audition;
    let path = s.browser.with_shown(|entries| {
        let current = s.browser.selected.as_ref().and_then(|path| entries.iter().position(|e| &e.path == path));
        let eligible = |e: &&Entry| !e.dir && (!audition || auditionable(&e.path));
        let next = if event.key == Key::Down {
            entries[current.map_or(0, |i| i + 1)..].iter().find(eligible)
        } else {
            entries[..current.unwrap_or(entries.len())].iter().rfind(eligible)
        };
        next.map(|e| e.path.clone())
    });
    if let Some(path) = path {
        s.browser.click(&path, Mods::default());
        tx.scroll_into_view(format!("entry-{}", path.display()));
        if audition { s.preview(Some(path)); }
    }
    true
}

fn entry_row(e: &Entry, selected: bool, playing: bool, show_dir: bool) -> El {
    let path = e.path.clone();
    let dir = e.dir;
    let image = daw_media::is_image(&path);
    let midi = daw_midi::smf::is_midi(&path);
    let (glyph, color) = if dir {
        (icon::FOLDER, accent_text(hex(0x5B8CFF)))
    } else if image {
        (icon::IMAGE, TEAL())
    } else if midi {
        (icon::PIANO, VIOLET())
    } else {
        (icon::WAVE, ORANGE())
    };
    let open = path.clone();
    let media = !dir;
    let audible = media && !image && !midi;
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
            tx.focus("browser", false);
            if dir {
                s.browse_media(path.clone());
                return;
            }
            s.browser.click(&path, mods);
            if audible && plain && s.settings.auto_audition {
                toggle_preview(s, &path);
            }
        })
        .on_double_press(move |s: &mut State| {
            if media {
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
        .children(show_dir.then(|| {
            let path = e.path.clone();
            kit::icon_button(&format!("reveal-{}", path.display()), icon::FOLDER, [24.; 2], None, "Show in folder")
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let Some(at) = path.parent() else { return };
                    let picked = s.browser.found(s.browser.search.text.trim()).iter().find(|e| e.path == path).cloned();
                    s.browse_media(at.to_path_buf());
                    s.browser.reveal = picked;
                    s.browser.finish_reveal(tx);
                })
        }))
        .children(audible.then(|| {
            let path = e.path.clone();
            let (glyph, help) = if playing { (icon::STOP, "Stop preview") } else { (icon::PLAY, "Preview audio") };
            kit::icon_button(&format!("preview-{}", path.display()), glyph, [24.; 2], playing.then(CYAN), help)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.focus("browser", false);
                    if !s.browser.picked.contains(&path) { s.browser.click(&path, Mods::default()); }
                    toggle_preview(s, &path);
                })
        }));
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
    let found = b.found(q);
    let body = if let Some(err) = b.search_error() {
        kit::empty_state(icon::FOLDER, "Can't search this folder", err)
    } else if found.is_empty() && !b.indexing() {
        kit::empty_state(icon::SEARCH, "No media found", &format!("Nothing matches \"{}\".", q.trim()))
    } else {
        col().gap(2.0).children(searching(b))
            .children(b.truncated().then(|| text(format!("Showing the first {LIMIT} matches. Refine your search to see more.")).font(SUB).color(FAINT()).wrap()))
            .child({
                let playing = found.iter().position(|e| s.previewing(&e.path));
                crate::theme::memo("browser-search-entries", (b.generation, b.picks, q.to_owned(), found.len(), playing), || {
                    col().gap(2.0).children(found.iter().enumerate().map(|(k, e)| entry_row(e, b.picked.contains(&e.path), playing == Some(k), true)))
                })
            })
    };
    list("browser-results", body)
}

pub(super) fn content(s: &State, window_h: f32, legacy: bool, width: f32) -> El {
    let b = &s.browser;
    let q = b.search.text.trim();
    let top = col()
        .gap(10.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(kit::field::search("browser-search", &b.search, "Search media", |s: &mut State| &mut s.browser.search).grow(1.0).min_w(0.0))
                .children(legacy.then(|| kit::icon_button("browser-hide", icon::PIN, [26.; 2], Some(CYAN()), "Auto-hide Media")
                    .on_press(|s: &mut State| s.toggle_browser()))),
        )
        .child(row().center_y().gap(6.)
            .child(caption("Media").grow(1.0))
            .children(b.project_dir.clone().map(|dir| {
                let here = b.dir.as_ref().is_some_and(|p| daw_core::settings::same_file(p, &dir));
                kit::text_button("media-project", "Project", here.then(CYAN)).h(26.)
                    .help(format!("Open project folder · {}", dir.display()))
                    .on_press(move |s: &mut State| s.browse_media(dir.clone()))
            }))
            .child(kit::icon_button("auto-audition", icon::PLAY, [26.; 2], s.settings.auto_audition.then(|| accent_text(hex(0x39D980))),
                if s.settings.auto_audition { "Audition on · Stop automatically previewing selections" } else { "Audition off · Automatically preview selected audio" })
                .checked(s.settings.auto_audition)
                .help("Audition: use Up and Down to preview samples as you browse.")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    super::menus::pick(s, "auto-audition", tx);
                    tx.focus("browser", false);
                })));
    let panel = col().key("browser").focusable(true).on_key_preview(media_key).w_full().h_full().gap(14.0).padding(14.0).fill(SIDE().alpha(0.72)).child(top);
    if !q.is_empty() {
        return panel.child(results(s, q));
    }
    let current = b.dir.clone();
    let colors = [ORANGE(), TEAL(), VIOLET(), hex(0x5B8CFF)];
    let places = foldable(s, "Places", || {
        places().into_iter().zip(colors).map(|((name, path), c)| {
            let on = current.as_ref() == Some(&path);
            place_row(name, path, on, icon::FOLDER, accent_text(c))
        }).collect()
    });
    let drives = foldable(s, "Drives", || {
        drives().into_iter().map(|(name, path)| {
            let on = current.as_ref() == Some(&path);
            place_row(&name, path, on, icon::DRIVE, DIM())
        }).collect()
    });
    let up = current.as_ref().and_then(|d| d.parent()).map(Path::to_path_buf);
    let favorites = (!s.settings.favorite_folders.is_empty()).then(|| foldable(s, "Favorites", || {
        s.settings.favorite_folders.iter().enumerate().map(|(i, dir)| {
            let on = current.as_ref().is_some_and(|d| daw_core::settings::same_file(d, dir));
            row().w_full().center_y().gap(4.)
                .child(place_row(&folder_name(dir),dir.clone(),on,icon::FOLDER,AMBER()).key(format!("favorite-{i}")).grow(1.).min_w(0.))
                .child(favorite_button(s, &format!("unfavorite-{i}"), dir.clone()))
        }).collect()
    }));
    let name = current.as_deref().map(folder_name).unwrap_or_else(|| "Files".into());
    let heading = row().center_y().gap(6.)
        .child(caption(&name).grow(1.).min_w(0.).truncate().help(current.as_ref().map(|p| p.display().to_string()).unwrap_or_default()))
        .children(current.map(|dir| favorite_button(s, "media-favorite", dir)));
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
            .child(icon::FOLDER.el(16.0, accent_text(hex(0x5B8CFF))))
            .child(text("..").font(BODY).color(TEXT()))
            .on_press(move |s: &mut State| s.browse_media(p.clone()))
    });
    let body = if let Some(err) = &b.error {
        kit::empty_state(icon::FOLDER, "Can't read this folder", err)
    } else if b.listing.is_some() {
        text("Reading folder…").font(SMALL).color(DIM())
    } else if b.entries.is_empty() {
        kit::empty_state(icon::WAVE, "No media here", "Audio, video, image and MIDI files in this folder show up here.")
    } else {
        let playing = b.entries.iter().position(|e| s.previewing(&e.path));
        crate::theme::memo("browser-entries", (b.generation, b.picks, playing), || {
            col().gap(2.0).children(b.entries.iter().enumerate().map(|(k, e)| entry_row(e, b.picked.contains(&e.path), playing == Some(k), false)))
        })
    };
    // A long list of mapped drives must leave room for the media rows.
    let locations = col().key("browser-locations").gap(14.0)
        .scroll(rune_ui::ScrollSpec::default()).children(favorites).child(places).child(drives);
    let files = kit::scroll_bar(col().key("browser-list").grow(1.).min_h(0.).gap(2.).scroll(rune_ui::ScrollSpec::default()).children(parent).child(body));
    if width >= 560. {
        return panel.child(row().w_full().grow(1.).min_h(0.).gap(14.)
            .child(kit::scroll_bar(locations.w((width * 0.28).clamp(180., 320.)).h_full()))
            .child(col().grow(1.).min_w(0.).gap(8.).child(heading).child(files)));
    }
    let mut panel = panel.child(kit::scroll_bar(locations.max_h((window_h * 0.32).max(84.)))).child(heading).child(files);
    if window_h >= 720. && let Some(sel) = b.selected.as_ref().and_then(|p| b.entries.iter().find(|e| &e.path == p)) {
        let ext = sel.path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        panel = panel.child(
            card()
                .gap(10.0)
                .padding(12.0)
                .child(text(sel.name.clone()).font(NAME).color(TEXT()).truncate())
                .child(row().gap(18.0).child(stat("Format", text(ext).font(MONO).color(TEXT_2()))).child(stat("Size", text(size_text(sel.size)).font(MONO).color(TEXT_2()))))
                .child(text("Use ▶ to preview audio. Ctrl or Shift click to choose several. Drag onto a track, or double click to add at the edit cursor.").font(SUB).color(FAINT()).wrap()),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn finish_search(b: &mut Browser, q: &str) -> Rc<[Entry]> {
        b.search = TextEdit::new(q);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            b.poll(None, true);
            if !b.indexing() { return b.found(q); }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn search_results_keep_the_filter_for_audition_and_multiselect_until_revealed() {
        let root = daw_core::scratch::path("daw-found");
        std::fs::create_dir_all(root.join("Kicks/Deep")).unwrap();
        let boom = root.join("Kicks").join("Deep").join("boom.wav");
        let other = root.join("boom.wav");
        std::fs::write(&boom, b"").unwrap();
        std::fs::write(&other, b"").unwrap();
        let mut s = State::new();
        s.browser.go(root.clone());
        s.settings.auto_audition = true;
        s.media.insert(Arc::new(daw_media::Clip::from_planes(boom.clone(), 48000, [vec![0.; 48000], vec![0.; 48000]])));
        let matches = finish_search(&mut s.browser, "boom");
        assert_eq!(matches.len(), 2);
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        rt.frame(t);
        crate::cursor::click_with(&mut rt, "browser-search", Mods::default(), &mut t);
        for entry in matches.iter() {
            rt.key(rune_ui::KeyEvent { key: rune_ui::Key::Down, mods: Mods::default() });
            t += 0.1;
            rt.frame(t);
            assert_eq!(rt.state.browser.selected.as_ref(), Some(&entry.path));
            assert_eq!(rt.state.browser.search.text, "boom");
        }
        rt.state.preview(None);
        crate::cursor::click_with(&mut rt, format!("entry-{}", boom.display()).as_str(), Mods::default(), &mut t);
        assert_eq!(rt.state.browser.search.text, "boom");
        assert_eq!(rt.state.browser.dir.as_ref(), Some(&root));
        assert!(rt.state.previewing(&boom));
        crate::cursor::click_with(&mut rt, format!("entry-{}", other.display()).as_str(), Mods { ctrl: true, ..Default::default() }, &mut t);
        assert_eq!(rt.state.browser.dragged(&boom), [other, boom.clone()]);
        assert_eq!(rt.state.browser.search.text, "boom");
        crate::cursor::click_with(&mut rt, format!("reveal-{}", boom.display()).as_str(), Mods::default(), &mut t);
        let b = &rt.state.browser;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(b.search.text, "", "the search clears");
        assert_eq!(b.dir.as_deref(), Some(root.join("Kicks").join("Deep").as_path()), "it goes to the file's folder");
        assert_eq!(b.selected.as_deref(), Some(boom.as_path()), "and picks the file there");
    }

    #[test]
    fn browser_arrows_follow_selection_and_audition_only_when_enabled() {
        use rune_ui::{Key, KeyEvent};
        let mut s = State::new();
        s.browser.dir = None;
        s.browser.error = None;
        s.browser.entries = ["folder", "kick.wav", "loop.mid", "cover.png", "snare.wav"].into_iter()
            .map(|name| Entry { path: name.into(), name: name.into(), dir: name == "folder", size: 10 }).collect();
        for path in ["kick.wav", "snare.wav"] {
            s.media.insert(Arc::new(daw_media::Clip::from_planes(path, 48000, [vec![0.; 4800], vec![0.; 4800]])));
        }
        let mut rt = crate::cursor::window(s);
        let mut time = 0.2;
        let arrow = |rt: &mut rune_ui::Runtime<State>, key, time: &mut f64| {
            rt.key(KeyEvent { key, mods: Mods::default() });
            *time += 0.1;
            rt.frame(*time);
        };
        crate::cursor::click_with(&mut rt, "entry-kick.wav", Mods::default(), &mut time);
        arrow(&mut rt, Key::Down, &mut time);
        assert_eq!(rt.state.browser.selected.as_deref(), Some(Path::new("loop.mid")));
        assert!(rt.state.preview.is_none());
        crate::cursor::click_with(&mut rt, "auto-audition", Mods::default(), &mut time);
        for (key, path) in [(Key::Up, "kick.wav"), (Key::Down, "snare.wav"), (Key::Down, "snare.wav"), (Key::Up, "kick.wav")] {
            arrow(&mut rt, key, &mut time);
            assert_eq!(rt.state.browser.selected.as_deref(), Some(Path::new(path)));
            assert!(rt.state.previewing(Path::new(path)));
        }
        crate::cursor::click_with(&mut rt, "auto-audition", Mods::default(), &mut time);
        arrow(&mut rt, Key::Down, &mut time);
        assert!(rt.state.preview.is_none());
        assert_eq!(rt.state.browser.selected.as_deref(), Some(Path::new("loop.mid")));
    }

    #[test]
    fn media_selection_is_silent_by_default_but_explicit_preview_and_auto_audition_work() {
        let mut s = State::new();
        let path = PathBuf::from("kick.wav");
        s.media.insert(Arc::new(daw_media::Clip::from_planes("kick.wav", 48000, [vec![0.; 48000], vec![0.; 48000]])));
        s.browser.error = None;
        s.browser.dir = None;
        s.browser.entries = vec![Entry { path: path.clone(), name: "kick.wav".into(), dir: false, size: 100 }];
        let mut rt = crate::cursor::window(s);
        let mut t = 0.2;
        rt.frame(t);
        for (key, expected) in [
            ("entry-kick.wav", false), ("preview-kick.wav", true), ("preview-kick.wav", false),
            ("auto-audition", false), ("entry-kick.wav", true), ("auto-audition", false),
        ] {
            crate::cursor::click_with(&mut rt, key, Default::default(), &mut t);
            assert_eq!(rt.state.browser.selected.as_deref(), Some(path.as_path()));
            assert_eq!(rt.state.previewing(&path), expected, "{key}");
        }
    }

    #[test]
    fn recursive_search_is_scoped_to_media_in_the_current_folder() {
        let root = daw_core::scratch::path("daw-media-search");
        for d in ["Kicks/Deep", "Kicks/.hidden", "Other"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["Kicks/Deep/boom.wav", "Kicks/Deep/boom.daw", "Kicks/Deep/boom.txt", "Kicks/.hidden/boom.wav", "Other/boom.wav"] {
            std::fs::write(root.join(f), b"").unwrap();
        }
        let mut b = Browser::new();
        b.go(root.join("Kicks"));
        assert!(!b.poll(None, true));
        assert!(!b.indexing());
        let found = finish_search(&mut b, "BOOm");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, root.join("Kicks/Deep/boom.wav"));
        assert_eq!(finish_search(&mut b, "deep BOOM").len(), 1);
        assert!(finish_search(&mut b, "kick boom").is_empty());

        b.search = TextEdit::new("boom");
        b.poll(None, true);
        b.go(root.join("Other"));
        assert!(b.found("boom").is_empty());
        assert_eq!(finish_search(&mut b, "boom")[0].path, root.join("Other/boom.wav"));
        b.search = TextEdit::new("voice");
        b.poll(None, true);
        b.poll(None, false);
        assert!(!b.indexing());
        b.poll(None, true);
        b.search = TextEdit::new("   ");
        b.poll(None, true);
        assert!(!b.indexing());
        assert!(b.found("voice").is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "requires a GPU for sidebar pixel readback"]
    fn media_browser_stays_visible_while_following_playback() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.playing = true;
        s.settings.center_playhead = true;
        let spec = rune_ui::AppSpec::new("Browser", (1440., 900.), State::new, crate::app::view);
        let mut ui = spec.with_state(s).headless_stepper(rune_ui::tooling::HeadlessStepperConfig::default().fps(144.)).unwrap();
        ui.step_frames(15).unwrap();
        for query in ["sample", "", "voice", ""] {
            ui.runtime_mut().update(|s, _| s.browser.search = TextEdit::new(query));
            for i in 0..32 {
                let s = ui.state_mut();
                s.view += 8. * s.bars as f64 / s.lives.lane_width.get() as f64;
                s.lives.view.set(s.view);
                if !crate::views::arrange::move_viewport(s) { ui.runtime_mut().invalidate(); }
                let image = ui.step_and_read_rgba().unwrap().0;
                let [left, top, width, height] = crate::cursor::rect(ui.runtime(), "browser");
                let mut ink = 0;
                for row in (top + 110.) as usize..(top + height) as usize {
                    for col in left as usize..(left + width - 8.) as usize {
                        let px = (row * image.width as usize + col) * 4;
                        if image.bytes[px + 1] > 85 { ink += 1; }
                    }
                }
                assert!(ink > 120, "{query} frame {i}, only {ink} foreground pixels in the media browser");
            }
        }
    }

    #[test]
    fn favorites_follow_the_app_and_the_project_shortcut_follows_the_tab() {
        let root = daw_core::scratch::path("media-tabs");
        let samples = root.join("Samples");
        let native = root.join("Session").join("test.daw");
        let rpp = root.join("Mix").join("test.rpp");
        for dir in [&samples, native.parent().unwrap(), rpp.parent().unwrap()] { std::fs::create_dir_all(dir).unwrap(); }
        daw_core::file::save(&daw_core::Project::default(), &native).unwrap();
        std::fs::write(&rpp,"<REAPER_PROJECT 0.1\n<TRACK\nNAME Guitar\n>\n>\n").unwrap();
        let mut s = State::new();
        s.try_open(&rpp).unwrap();
        assert!(s.path.is_none());
        assert_eq!(s.browser.dir.as_deref(),rpp.parent());
        s.browse_media(samples.clone());
        let mut rt = crate::cursor::window(s);
        let mut t = 0.1;
        crate::cursor::click_with(&mut rt,"media-favorite",Default::default(),&mut t);
        assert_eq!(rt.state.settings.favorite_folders, std::slice::from_ref(&samples));
        let yaml = daw_core::yaml::to_string(&rt.state.settings).unwrap();
        let restored: daw_core::Settings = serde_yaml_ng::from_str(&yaml).unwrap();
        assert_eq!(restored.favorite_folders, std::slice::from_ref(&samples));
        rt.state.new_tab();
        rt.state.try_open(&native).unwrap();
        assert_eq!(rt.state.browser.dir.as_deref(),native.parent());
        rt.state.switch_tab(0);
        assert_eq!(rt.state.browser.dir.as_ref(),Some(&samples));
        assert_eq!(rt.state.browser.project_dir.as_deref(),rpp.parent());
        rt.invalidate();
        t += 0.3;
        rt.frame(t);
        crate::cursor::click_with(&mut rt,"media-project",Default::default(),&mut t);
        assert_eq!(rt.state.browser.dir.as_deref(),rpp.parent());
        assert!(crate::cursor::rect(&rt,"media-project")[2] > 0.);
        std::fs::remove_dir(&samples).unwrap();
        crate::cursor::click_with(&mut rt,"unfavorite-0",Default::default(),&mut t);
        assert!(rt.state.settings.favorite_folders.is_empty());
        assert_eq!(rt.state.browser.dir.as_deref(),rpp.parent());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn late_folder_results_cannot_replace_a_new_location() {
        let mut b = Browser::new();
        let (tx,rx) = std::sync::mpsc::channel();
        b.listing = Some(rx);
        b.start_folder("Samples".into());
        assert!(tx.send(Ok(vec![])).is_err());
        assert!(!b.poll_folder());
        assert_eq!(b.dir.as_deref(), Some(Path::new("Samples")));
    }

    #[test]
    fn narrow_media_browser_fits_search_and_auto_audition() {
        let mut s = State::new();
        s.settings.sizes.browser = Some(0.);
        let mut rt = crate::cursor::window(s);
        assert!(!rt.elements().iter().any(|el| el.key.as_deref() == Some("media-project")));
        let root = daw_core::scratch::path("browser-save");
        std::fs::create_dir_all(&root).unwrap();
        rt.state.try_save(&root.join("new.daw")).unwrap();
        rt.invalidate();
        rt.frame(0.1);
        assert_eq!(rt.state.browser.dir.as_ref(),Some(&root));
        let _ = std::fs::remove_dir_all(&root);
        let [left, _, width, _] = crate::cursor::rect(&rt, "browser");
        for key in ["browser-search", "auto-audition", "browser-hide", "media-favorite", "media-project"] {
            let [x, _, w, _] = crate::cursor::rect(&rt, key);
            assert!(w > 0. && x >= left && x + w <= left + width + 0.5, "{key} outside media browser");
        }
    }
}
