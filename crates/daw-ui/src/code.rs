//! The code editor for JS effects: the open files, their problems found on a worker thread
//! after a pause in typing, completion and hover, and saving, which moves every slot running
//! the file over to the new code when it compiles.

use crate::app::{Dock, State};
use daw_core::PluginFormat;
use daw_engine::daw_host::{self, Format};
use daw_jsfx::lang::{Analysis, Completions, Diagnostic, Env, Item};
use rune_ui::{Key, KeyEvent, TextEdit, Tx, Waker};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// How long typing pauses before the problems are looked for again.
const PAUSE: Duration = Duration::from_millis(300);
/// The most completions the popup lists.
const MOST: usize = 200;

const TEMPLATE: &str = "desc:{name}
//author:
//tags:

slider1:gain_db=0<-24,24,0.1>Gain (dB)

in_pin:left input
in_pin:right input
out_pin:left output
out_pin:right output

@init
gain = 1;

@slider
gain = 10 ^ (gain_db / 20);

@sample
spl0 *= gain;
spl1 *= gain;
";

pub struct Doc {
    pub id: u64,
    pub path: PathBuf,
    pub edit: TextEdit,
    /// What the file held when it was opened or last saved.
    pub saved: String,
    /// One of REAPER's own: saving writes a copy into the app's folder instead.
    pub read_only: bool,
    /// Counts changes to the text.
    pub rev: u64,
    /// What the worker found, for the text at `checked`, moved along with edits since.
    pub problems: Vec<Diagnostic>,
    pub checked: u64,
    /// Why the last save didn't reach the slots running the file.
    pub failed: Option<String>,
    len: usize,
    local: Option<(u64, Analysis)>,
}

impl Doc {
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub fn dirty(&self) -> bool {
        self.edit.text != self.saved
    }

    fn analysis(&mut self) -> &Analysis {
        if self.local.as_ref().is_none_or(|(rev, _)| *rev != self.rev) {
            self.local = Some((self.rev, Analysis::new(&self.edit.text)));
        }
        &self.local.as_ref().expect("just made").1
    }

    fn complete(&mut self) -> Completions {
        let at = self.edit.focus;
        self.analysis();
        let a = &self.local.as_ref().expect("just made").1;
        a.complete(&self.edit.text, at)
    }

    /// Move the problems found for the text before an edit to where they are after it: the
    /// edit ended at the caret and changed the length by `delta`.
    fn follow_edit(&mut self, delta: isize) {
        let text = &self.edit.text;
        let from = (self.edit.focus as isize - delta).max(0) as usize;
        let shift = |at: usize| if at >= from { (at as isize + delta).max(from.min(self.edit.focus) as isize) as usize } else { at };
        for p in &mut self.problems {
            p.start = floor_char(text, shift(p.start).min(text.len()));
            p.end = floor_char(text, shift(p.end).min(text.len())).max(p.start);
        }
    }
}

fn floor_char(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub struct Popup {
    /// Where the word being completed starts.
    pub start: usize,
    pub items: Vec<Item>,
    pub pick: usize,
}

/// Documentation shown over the code for the word at bytes `start..end`.
pub struct Tip {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Default)]
pub struct Code {
    pub docs: Vec<Doc>,
    pub active: usize,
    pub popup: Option<Popup>,
    pub tip: Option<Tip>,
    next: u64,
    worker: Option<Worker>,
}

impl Code {
    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }

    pub fn doc_mut(&mut self) -> Option<&mut Doc> {
        self.docs.get_mut(self.active)
    }
}

struct Job {
    id: u64,
    rev: u64,
    path: PathBuf,
    text: String,
}

struct Found {
    id: u64,
    rev: u64,
    problems: Vec<Diagnostic>,
}

struct Worker {
    jobs: Sender<Job>,
    found: Receiver<Found>,
}

impl Worker {
    /// A thread that checks each file's latest text once typing pauses, with its imports.
    fn spawn(wake: Option<Waker>) -> Worker {
        let (jobs, rx) = mpsc::channel::<Job>();
        let (tx, found) = mpsc::channel();
        std::thread::Builder::new()
            .name("js-problems".into())
            .spawn(move || {
                let mut envs: HashMap<PathBuf, Env> = HashMap::new();
                let mut waiting: HashMap<u64, Job> = HashMap::new();
                loop {
                    let next = if waiting.is_empty() { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(PAUSE) };
                    match next {
                        Ok(job) => {
                            waiting.insert(job.id, job);
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            for (_, job) in waiting.drain() {
                                let env = envs.entry(job.path.clone()).or_insert_with(|| Env::new(Some(job.path.clone()), daw_host::js_roots()));
                                let problems = Analysis::with_env(&job.text, env).diagnostics;
                                if tx.send(Found { id: job.id, rev: job.rev, problems }).is_err() {
                                    return;
                                }
                            }
                            if let Some(w) = &wake {
                                w();
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("spawn the JS problems thread");
        Worker { jobs, found }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Where a read-only file lands when copied into the app's folder, with " copy" added until
/// the name is free.
fn copy_target(path: &Path) -> Option<PathBuf> {
    let first = crate::plugins::js_folder()?.join(path.file_name()?);
    if !first.exists() {
        return Some(first);
    }
    let stem = first.file_stem()?.to_string_lossy().into_owned();
    let ext = first.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let name = crate::dirs::free_name(first.parent()?, &format!("{stem} copy"), &ext, |n| format!("{stem} copy {n}"));
    Some(first.with_file_name(format!("{name}{ext}")))
}

impl State {
    /// Open a JS effect or include file in the code editor, or bring it forward if it's open.
    pub fn open_code(&mut self, path: &Path) -> Result<(), String> {
        if let Some(i) = self.code.docs.iter().position(|d| same_file(&d.path, path)) {
            self.code.active = i;
        } else {
            let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let read_only = std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
            self.code.next += 1;
            let mut edit = TextEdit::new(text.as_str());
            edit.set_caret(0);
            let len = text.len();
            self.code.docs.push(Doc { id: self.code.next, path: path.to_path_buf(), edit, saved: text, read_only, rev: 0, problems: Vec::new(), checked: 0, failed: None, len, local: None });
            self.code.active = self.code.docs.len() - 1;
            self.check_code();
        }
        self.code.popup = None;
        self.code.tip = None;
        if self.is_floating(Dock::Code) {
            self.float_panel(Dock::Code, None);
        } else {
            self.show_dock(Dock::Code);
        }
        Ok(())
    }

    /// Open the JS effect in a chain's slot in the code editor.
    pub fn edit_fx_code(&mut self, owner: Option<daw_core::TrackId>, slot: usize) -> Result<(), String> {
        let f = self.chain(owner).get(slot).ok_or("no effect in that slot")?;
        let r = f.plugin.as_ref().filter(|_| f.format == PluginFormat::Js).ok_or_else(|| format!("{} isn't a JS effect", f.name))?;
        let path = self.catalog.resolve(Format::Js, r).map(|i| i.path).or_else(|| r.path.clone()).ok_or_else(|| format!("{}'s file isn't installed here", f.name))?;
        self.open_code(&path)
    }

    /// The JS effect in the focused effect slot, opened in the code editor.
    pub fn edit_focused_code(&mut self) -> Result<(), String> {
        let owner = self.fx_owner().ok_or("Pick a JS effect in the effects panel first")?;
        let slot = self.focused_fx(owner).ok_or("Pick a JS effect in the effects panel first")?;
        self.edit_fx_code(owner, slot)
    }

    /// Make a JS effect from the template in the app's Effects folder and open it.
    pub fn new_js_effect(&mut self) -> Result<PathBuf, String> {
        let dir = crate::plugins::js_folder().ok_or("There's no folder for the app's effects")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = crate::dirs::free_name(&dir, "New effect", ".jsfx", |n| format!("New effect {n}"));
        let path = dir.join(format!("{name}.jsfx"));
        std::fs::write(&path, TEMPLATE.replace("{name}", &name)).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
        self.catalog_js(&path);
        self.open_code(&path)?;
        self.notice = Some(format!("Made {name}: it's in the plugin list as a JS effect"));
        Ok(path)
    }

    /// Put a JS effect file in the plugin list, or bring its entry up to date. The next scan
    /// writes it to disk.
    fn catalog_js(&mut self, path: &Path) {
        let Ok(found) = daw_host::describe(Format::Js, path) else { return };
        self.catalog.plugins.retain(|p| !(p.format == Format::Js && same_file(&p.path, path)));
        self.catalog.plugins.extend(found);
        if let Some(e) = self.engine.as_mut() {
            e.set_catalog(self.catalog.clone());
        }
    }

    /// Ask the worker to look over the open file again.
    fn check_code(&mut self) {
        let wake = self.waker.clone();
        let Some(d) = self.code.docs.get(self.code.active) else { return };
        let w = self.code.worker.get_or_insert_with(|| Worker::spawn(wake));
        let _ = w.jobs.send(Job { id: d.id, rev: d.rev, path: d.path.clone(), text: d.edit.text.clone() });
    }

    /// Take what the worker found. Returns whether anything shown changed.
    pub fn code_poll(&mut self) -> bool {
        let Some(w) = &self.code.worker else { return false };
        let mut any = false;
        while let Ok(f) = w.found.try_recv() {
            if let Some(d) = self.code.docs.iter_mut().find(|d| d.id == f.id && d.rev == f.rev) {
                d.problems = f.problems;
                d.checked = f.rev;
                any = true;
            }
        }
        any
    }

    /// The open file's text changed.
    pub fn code_changed(&mut self) {
        let Some(d) = self.code.doc_mut() else { return };
        let delta = d.edit.text.len() as isize - d.len as isize;
        d.follow_edit(delta);
        d.len = d.edit.text.len();
        d.rev += 1;
        let bytes = d.edit.text.as_bytes();
        let typed = delta == 1 && d.edit.focus > 0 && bytes.get(d.edit.focus - 1).copied().is_some_and(is_word);
        self.code.tip = None;
        self.check_code();
        if typed || self.code.popup.is_some() {
            self.complete_code(false);
        }
    }

    /// Show what can be typed at the caret. Unless `asked`, only while a word is being typed.
    pub fn complete_code(&mut self, asked: bool) {
        let Some(d) = self.code.doc_mut() else { return };
        if d.read_only {
            return;
        }
        let mut c = d.complete();
        let word = c.start < d.edit.focus;
        if c.items.is_empty() || !(word || asked) {
            self.code.popup = None;
            return;
        }
        c.items.truncate(MOST);
        let keep = self.code.popup.as_ref().and_then(|p| p.items.get(p.pick)).and_then(|old| c.items.iter().position(|i| i.label == old.label));
        self.code.popup = Some(Popup { start: c.start, items: c.items, pick: keep.unwrap_or(0) });
    }

    /// Type the picked completion in place of the word it completes.
    pub fn accept_completion(&mut self) {
        let Some(p) = self.code.popup.take() else { return };
        let Some(item) = p.items.get(p.pick) else { return };
        let Some(d) = self.code.doc_mut() else { return };
        let at = d.edit.focus;
        d.edit.set_selection(p.start.min(at), at);
        d.edit.insert(&item.insert);
        self.code_changed();
        self.code.popup = None;
    }

    /// Keys the code editor takes before its text field: saving, and the completion popup.
    pub fn code_key(&mut self, e: &KeyEvent) -> bool {
        if e.is_command('s') && !e.mods.shift {
            self.save_code();
            return true;
        }
        if e.is_command(' ') {
            self.complete_code(true);
            return true;
        }
        let Some(p) = self.code.popup.as_mut() else {
            if e.key == Key::Escape {
                self.code.tip = None;
                return true;
            }
            return false;
        };
        let n = p.items.len().max(1);
        match e.key {
            Key::Up => p.pick = (p.pick + n - 1) % n,
            Key::Down => p.pick = (p.pick + 1) % n,
            Key::PageUp => p.pick = p.pick.saturating_sub(8),
            Key::PageDown => p.pick = (p.pick + 8).min(n - 1),
            Key::Enter | Key::Tab => self.accept_completion(),
            Key::Escape => self.code.popup = None,
            Key::Left | Key::Right | Key::Home | Key::End => {
                self.code.popup = None;
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Whether Ctrl+S saves the open code rather than the project: the code tab is showing
    /// with a file in it, as the focused editor owns its save in REAPER.
    pub fn code_owns_save(&self) -> bool {
        !self.code.docs.is_empty() && self.panel_shown(Dock::Code)
    }

    /// Show the documentation for what's at byte `at` of the open file, if anything.
    pub fn hover_code(&mut self, at: Option<usize>, tx: &mut Tx) {
        let Some(at) = at else {
            if self.code.tip.take().is_none() {
                tx.live_only();
            }
            return;
        };
        if self.code.tip.as_ref().is_some_and(|t| t.start <= at && at < t.end) {
            tx.live_only();
            return;
        }
        let Some(d) = self.code.doc_mut() else { return };
        d.analysis();
        let a = &d.local.as_ref().expect("just made").1;
        let tip = a.hover(&d.edit.text, at).filter(|h| h.start <= at && at < h.end.max(h.start + 1)).map(|h| Tip { start: h.start, end: h.end.max(h.start + 1), text: h.text });
        if tip.is_none() && self.code.tip.is_none() {
            tx.live_only();
        }
        self.code.tip = tip;
    }

    /// Put the caret on a problem and scroll it into view.
    pub fn jump_to_problem(&mut self, i: usize, tx: &mut Tx) {
        let Some(d) = self.code.doc_mut() else { return };
        let Some(p) = d.problems.get(i) else { return };
        let (start, end) = (p.start, p.end);
        d.edit.set_selection(start, end);
        let line = d.edit.text[..start].matches('\n').count();
        tx.scroll_to(crate::views::code::SCROLL, 0.0, (crate::views::code::line_y(line) - 120.0).max(0.0));
    }

    /// Write the open file. When it compiles, every slot running it moves to the new code,
    /// keeping its slider values; when it doesn't, they keep the code they have.
    pub fn save_code(&mut self) {
        let Some(d) = self.code.doc() else { return };
        if d.read_only {
            self.notice = Some(format!("{} is one of REAPER's own, so it opens read only: save a copy to change it", d.name()));
            return;
        }
        let (path, text) = (d.path.clone(), d.edit.text.clone());
        if let Err(e) = std::fs::write(&path, &text) {
            self.notice = Some(format!("Couldn't write {}: {e}", path.display()));
            return;
        }
        let is_effect = daw_jsfx::header(&text).is_some();
        let compiled = if is_effect { daw_jsfx::Program::compile(&text, Some(&path), &daw_host::js_roots()).map(drop).map_err(|e| e.to_string()) } else { Ok(()) };
        let Some(d) = self.code.doc_mut() else { return };
        d.saved = text;
        let name = d.name();
        if let Err(e) = compiled {
            d.failed = Some(e.clone());
            self.notice = Some(format!("Saved {name}, but it didn't compile, so its slots keep the code they had: {e}"));
            return;
        }
        d.failed = None;
        self.check_code();
        if !is_effect {
            self.notice = Some(format!("Saved {name}"));
            return;
        }
        self.catalog_js(&path);
        let keys = self.slots_running(&path);
        if keys.is_empty() {
            self.notice = Some(format!("Saved {name}"));
            return;
        }
        if let Some(e) = self.engine.as_mut() {
            e.reload_plugins(&mut self.project, &keys);
        }
        self.sync();
        self.notice = Some(format!("Saved {name}: {} slot(s) now run the new code", keys.len()));
    }

    /// The instance keys of the slots running the JS effect in `path`.
    pub fn slots_running(&self, path: &Path) -> Vec<u64> {
        let slots = self.project.tracks.iter().flat_map(|t| &t.fx).chain(&self.project.master.fx);
        slots
            .filter(|s| s.format == PluginFormat::Js)
            .filter_map(|s| s.plugin.as_ref())
            .filter(|r| self.catalog.resolve(Format::Js, r).map(|i| i.path).or_else(|| r.path.clone()).is_some_and(|p| same_file(&p, path)))
            .map(|r| r.instance)
            .collect()
    }

    /// Write one of REAPER's effects, as edited, into the app's own folder and carry on there.
    pub fn save_code_copy(&mut self) {
        let Some(d) = self.code.doc() else { return };
        let Some(to) = copy_target(&d.path) else {
            self.notice = Some("There's no folder for the app's effects".into());
            return;
        };
        if let Some(dir) = to.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            self.notice = Some(format!("Couldn't make {}: {e}", dir.display()));
            return;
        }
        if let Err(e) = std::fs::write(&to, &d.edit.text) {
            self.notice = Some(format!("Couldn't write {}: {e}", to.display()));
            return;
        }
        let Some(d) = self.code.doc_mut() else { return };
        d.path = to.clone();
        d.read_only = false;
        d.saved = d.edit.text.clone();
        d.failed = None;
        let name = d.name();
        self.catalog_js(&to);
        self.check_code();
        self.notice = Some(format!("Saved a copy as {name} in the app's Effects folder"));
    }

    /// Close the open file, unsaved changes and all.
    pub fn close_code(&mut self) {
        if self.code.active < self.code.docs.len() {
            self.code.docs.remove(self.code.active);
        }
        self.code.active = self.code.active.min(self.code.docs.len().saturating_sub(1));
        self.code.popup = None;
        self.code.tip = None;
        if self.code.docs.is_empty() && self.dock == Dock::Code {
            self.dock = Dock::Fx;
        }
    }

    pub fn show_code_doc(&mut self, i: usize) {
        if i < self.code.docs.len() {
            self.code.active = i;
            self.code.popup = None;
            self.code.tip = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::Mods;

    const EFFECT: &str = "desc:Tone\nslider1:gain=0<-24,24,0.1>Gain\n@init\nfunction db(v) (10 ^ (v / 20));\n@sample\nspl0 *= db(gain);\n";

    fn file(name: &str, text: &str) -> PathBuf {
        let dir = daw_core::scratch::path(&format!("daw-ui-tests-code-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.jsfx"));
        std::fs::write(&path, text).unwrap();
        path
    }

    fn checked(s: &mut State) {
        for _ in 0..200 {
            s.code_poll();
            if s.code.doc().is_some_and(|d| d.checked == d.rev) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the worker never answered");
    }

    #[test]
    fn typing_completes_hovers_and_underlines_problems() {
        let path = file("typing", EFFECT);
        let mut s = State::new();
        s.open_code(&path).unwrap();
        assert_eq!(s.dock, Dock::Code);
        assert!(s.docked_panels().contains(&Dock::Code));
        let mut rt = crate::cursor::window(s);
        let area = crate::cursor::rect(&rt, crate::views::code::AREA);
        let (x, y) = (area[0] + 200.0, area[1] + crate::views::code::line_y(5) + 4.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        rt.update(|s, _| {
            let d = s.code.doc_mut().unwrap();
            assert!(d.edit.focused, "a click in the code focuses it");
            let end = d.edit.text.len();
            d.edit.set_caret(end);
        });
        let key = |rt: &mut rune_ui::Runtime<State>, key: Key, t: f64| {
            rt.key(KeyEvent { key, mods: Mods::default() });
            rt.frame(t);
        };
        for (i, c) in ["s", "p", "l", "1", " ", "=", " ", "d"].into_iter().enumerate() {
            key(&mut rt, Key::Text(c.into()), 0.2 + i as f64 * 0.01);
        }
        rt.update(|s, _| {
            let p = s.code.popup.as_ref().expect("typing a word offers completions");
            assert_eq!(p.items[p.pick].label, "db", "the effect's own function first");
        });
        key(&mut rt, Key::Down, 0.4);
        key(&mut rt, Key::Up, 0.41);
        key(&mut rt, Key::Enter, 0.42);
        rt.update(|s, _| {
            assert!(s.code.popup.is_none());
            assert!(s.code.doc().unwrap().edit.text.ends_with("spl1 = db("), "{:?}", s.code.doc().unwrap().edit.text);
        });
        key(&mut rt, Key::Text("1".into()), 0.43);
        rt.update(|s, _| checked(s));
        rt.frame(1.0);
        rt.update(|s, _| {
            let d = s.code.doc().unwrap();
            assert!(d.problems.iter().any(|p| p.severity == daw_jsfx::lang::Severity::Error && p.message.contains("never closed")), "{:?}", d.problems);
            assert!(d.dirty());
            let (spans, fills, waves) = crate::views::code::marks(d);
            assert!(!spans.is_empty() && spans.iter().all(|s| s.bg.is_some()));
            assert!(!waves.is_empty(), "a wavy line under each problem");
            assert_eq!(fills.len(), 1, "one marked line");
        });
        assert!(crate::cursor::rect(&rt, "code-problem-0")[2] > 0.0, "the problem is listed");
        rt.update(|s, _| {
            s.code.doc_mut().unwrap().edit.set_caret(0);
            s.code.popup = None;
        });
        rt.frame(1.1);
        let text = EFFECT.to_string();
        let at = text.find("db(gain)").unwrap() + 1;
        let (px, py) = crate::views::code::place(&text, at);
        let area = crate::cursor::rect(&rt, crate::views::code::AREA);
        rt.pointer_move(area[0] + px + 2.0, area[1] + py + 4.0);
        rt.frame(1.2);
        rt.frame(1.3);
        rt.update(|s, _| {
            let tip = s.code.tip.as_ref().expect("hovering a word shows what it is");
            assert!(tip.text.starts_with("function db(v)"), "{}", tip.text);
        });
        assert!(crate::cursor::rect(&rt, "code-tip")[2] > 0.0);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(1.31);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(1.32);
        rt.update(|s, _| {
            assert!(s.code.tip.is_none(), "Esc closes the tip");
            assert!(s.code.doc().unwrap().edit.focused, "and with nothing to close keeps the code focused");
        });
        rt.key(KeyEvent { key: Key::Command('s'), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } });
        rt.frame(1.4);
        rt.update(|s, _| {
            assert!(!s.code.doc().unwrap().dirty(), "Ctrl+S saves");
            assert!(s.code.doc().unwrap().failed.is_some(), "an unclosed bracket doesn't compile");
        });
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("spl1 = db(1"));
    }

    #[test]
    fn saving_swaps_every_slot_running_the_file_and_a_failed_compile_keeps_the_old_code() {
        let path = file("swap", EFFECT);
        let mut s = State::new();
        crate::demo::items(&mut s);
        let (engine, processor) = daw_engine::Engine::offline(&s.project, 48000);
        s.engine = Some(engine);
        let info = daw_host::describe(Format::Js, &path).unwrap().pop().unwrap();
        s.catalog.plugins.push(info.clone());
        let (a, b) = (Some(s.project.tracks[0].id), Some(s.project.tracks[1].id));
        s.add_plugin(a, PluginFormat::Js, &info.id);
        s.add_plugin(b, PluginFormat::Js, &info.id);
        let key = |s: &State, t| s.chain(t)[0].plugin.as_ref().unwrap().instance;
        let (ka, kb) = (key(&s, a), key(&s, b));
        assert_eq!(s.slots_running(&path), [ka, kb]);
        let e = s.engine.as_mut().unwrap();
        assert_eq!(e.plugin(ka).map(|p| p.names().to_vec()), Some(vec!["Gain".to_string()]), "{:?}", e.plugin_error(ka));
        e.plugin(ka).unwrap().set(0, -6.0);
        e.plugin(kb).unwrap().set(0, 3.0);

        s.edit_fx_code(a, 0).unwrap();
        let swapped = EFFECT.replace("@init", "slider2:pan=0<-1,1,0.01>Pan\n@init");
        s.code.doc_mut().unwrap().edit.replace_text(swapped.as_str());
        s.code_changed();
        s.save_code();
        assert!(s.code.doc().unwrap().failed.is_none(), "{:?}", s.code.doc().unwrap().failed);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), swapped);
        let e = s.engine.as_mut().unwrap();
        for (k, gain) in [(ka, -6.0), (kb, 3.0)] {
            let p = e.plugin(k).expect("started again");
            assert_eq!(p.names(), ["Gain", "Pan"], "the new code runs in every slot");
            assert_eq!(p.values()[0], gain, "slider values come through");
        }

        let broken = swapped.replace("spl0 *= db(gain);", "spl0 *= db(gain;");
        s.code.doc_mut().unwrap().edit.replace_text(broken.as_str());
        s.code_changed();
        s.save_code();
        assert!(s.code.doc().unwrap().failed.is_some());
        assert!(s.notice.as_deref().is_some_and(|n| n.contains("didn't compile")), "{:?}", s.notice);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "the file is written all the same");
        let e = s.engine.as_mut().unwrap();
        assert_eq!(e.plugin(ka).unwrap().names(), ["Gain", "Pan"], "the old code keeps running");
        assert_eq!(e.plugin(ka).unwrap().values()[0], -6.0);
        drop(processor);
    }

    #[test]
    fn problems_follow_edits_before_the_worker_answers() {
        let mut d = Doc { id: 1, path: PathBuf::new(), edit: TextEdit::new("ab cd"), saved: String::new(), read_only: false, rev: 0, problems: vec![Diagnostic { start: 3, end: 5, severity: daw_jsfx::lang::Severity::Error, message: String::new() }], checked: 0, failed: None, len: 5, local: None };
        d.edit.set_caret(1);
        d.edit.insert("xx");
        d.follow_edit(2);
        assert_eq!((d.problems[0].start, d.problems[0].end), (5, 7));
        d.edit.set_selection(0, 7);
        d.edit.insert("é");
        d.follow_edit(2 - 7);
        assert!(d.edit.text.is_char_boundary(d.problems[0].start) && d.problems[0].end <= d.edit.text.len());
    }

    #[test]
    fn short_code_fills_its_viewport() {
        let path = file("short", "desc:Short\n@sample\nspl0 *= 0.5;\n");
        let mut s = State::new();
        s.open_code(&path).unwrap();
        let mut rt = crate::cursor::window(s);
        for (i, h) in [280.0, 680.0].into_iter().enumerate() {
            rt.update(|s, _| s.settings.sizes.resize_dock(Dock::Code, h));
            for j in 1..5 { rt.frame((i * 5 + j) as f64); }
            let get = |key| crate::cursor::rect(&rt, key);
            let dock = get("docker");
            let scroll = get("code-scroll");
            let area = get("code-area");
            assert!((scroll[1] + scroll[3] - dock[1] - dock[3]).abs() < 1.0);
            assert!(area[2] >= scroll[2] - 1.0 && area[3] >= scroll[3] - 1.0);
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn ctrl_s_saves_the_code_while_its_tab_shows_and_hover_follows_a_scroll_across() {
        let long = format!("desc:Wide\n@init\nfunction db(v) (10 ^ (v / 20));\n@sample\nspl0 = {}db(1);\n", "0 + ".repeat(120));
        let path = file("wide", &long);
        let mut s = State::new();
        s.open_code(&path).unwrap();
        let d = s.code.doc_mut().unwrap();
        d.edit.set_caret(0);
        d.edit.insert("// note\n");
        s.code_changed();
        let ctrl_s = KeyEvent { key: Key::Command('s'), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } };
        assert!(crate::app::on_key_capture(&mut s, &ctrl_s, &mut Tx::default()), "the window takes Ctrl+S before anything focused");
        assert!(!s.code.doc().unwrap().dirty(), "Ctrl+S saves the open code, not the project");
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("// note\n"));
        s.dock = Dock::Mixer;
        assert!(!s.code_owns_save(), "with the code tab hidden, Ctrl+S is the project's again");
        s.dock = Dock::Code;
        let mut rt = crate::cursor::window(s);
        rt.frame(0.1);

        let text = format!("// note\n{long}");
        let at = text.rfind("db(1)").unwrap() + 1;
        let (px, py) = crate::views::code::place(&text, at);
        rt.update(|_, tx| tx.scroll_to_instant(crate::views::code::SCROLL, px - 400.0, 0.0));
        rt.frame(0.3);
        rt.frame(0.4);
        let area = crate::cursor::rect(&rt, crate::views::code::AREA);
        assert!(area[0] < -100.0, "scrolled across: {area:?}");
        rt.pointer_move(area[0] + px + 2.0, area[1] + py + 4.0);
        rt.frame(0.5);
        rt.frame(0.6);
        rt.update(|s, _| {
            let tip = s.code.tip.as_ref().expect("the word under the pointer, scrolled across");
            assert!(tip.text.starts_with("function db(v)"), "{}", tip.text);
        });
    }
}
