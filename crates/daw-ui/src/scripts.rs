//! Scripts: Rhai files in the scripts folder. Each is an action, `script:<name>`, in Edit >
//! Scripts, the action list and MCP. A script reads the project, changes it with the same
//! edits MCP's edit tool takes, runs other actions, makes macros and binds keys. Its edits undo
//! as one step. A script that defines `fn panel()` also shows controls in the Scripts panel,
//! each calling a function of the script.

use crate::app::State;
use daw_core::{Edit, Project, TrackId};
use rhai::{AST, Array, Dynamic, Engine, EvalAltResult, Map};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

/// What a script did, to apply once it ends.
#[derive(Default)]
pub struct Outcome {
    pub edits: Vec<Edit>,
    pub commands: Vec<String>,
    pub macros: Vec<daw_core::settings::Macro>,
    pub binds: Vec<(String, String)>,
    pub notices: Vec<String>,
}

struct Ctx {
    /// Shared with the caller until the script changes it.
    project: Rc<Project>,
    selected: Option<TrackId>,
    cursor: f64,
    out: Outcome,
}

const EXAMPLE: &str = r#"// A script is an action: run it from Actions > Scripts or the action list, or give it keys.
// Its edits undo as one step. What it can call:
//   tracks()          each track as #{ id, name, volume, pan, mute, solo }
//   project()         the whole project, as the project file has it
//   selected()        the selected track's id, or ()
//   cursor()          the edit cursor in seconds
//   edit(change)      any change MCP's edit tool takes, such as #{ Volume: #{ id: 1, db: -6.0 } }
//   add_track(name)   a new track; gives its id
//   run(action)       another action by its id, such as "zoom-fit", once the script ends
//   add_macro(name, [actions])   a new macro
//   bind(action, keys)       keys for an action, such as "mod+alt+d"
//   notice(text)      a message at the bottom of the window

let id = selected();
if id == () {
    notice("Select a track to duplicate its level as a new track");
    return;
}
let from = tracks().filter(|t| t.id == id)[0];
let copy = add_track(from.name + " copy");
edit(#{ Volume: #{ id: copy, db: from.volume - 6.0 } });
edit(#{ Pan: #{ id: copy, pan: -from.pan } });
bind("script:" + script_name(), "mod+alt+d");
notice("Added " + from.name + " copy, 6 dB down and panned opposite");
"#;

pub fn folder() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("scripts"))
}

fn path(name: &str) -> Option<PathBuf> {
    folder().map(|f| f.join(format!("{name}.rhai")))
}

/// The scripts there are, by name.
pub fn names() -> Vec<String> {
    let Some(dir) = folder() else { return Vec::new() };
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rhai")))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    out.sort();
    out
}

fn fail(e: impl std::fmt::Display) -> Box<EvalAltResult> {
    e.to_string().into()
}

fn context(project: &Rc<Project>, selected: Option<TrackId>, cursor: f64) -> Rc<RefCell<Ctx>> {
    Rc::new(RefCell::new(Ctx { project: project.clone(), selected, cursor, out: Outcome::default() }))
}

/// Run `source` against `project`, giving back what it did.
pub fn run(name: &str, source: &str, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64) -> Result<Outcome, String> {
    let ctx = context(project, selected, cursor);
    let engine = engine(name, &ctx);
    engine.run(source).map_err(|e| e.to_string())?;
    finish(engine, ctx).map(|(out, _)| out)
}

/// Compile `source`, to call its functions.
pub fn parse(name: &str, source: &str) -> Result<AST, String> {
    engine(name, &context(&Rc::default(), None, 0.0)).compile(source).map_err(|e| e.to_string())
}

/// Call the script's function `func` with `args`, without running the rest of the script.
/// Gives back what it did, what the function returned and the project as it left it.
pub fn call(name: &str, ast: &AST, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64, func: &str, args: Vec<Dynamic>) -> Result<(Outcome, Dynamic, Rc<Project>), String> {
    let n = args.len();
    if !ast.iter_functions().any(|f| f.name == func && f.params.len() == n) {
        return Err(format!("there's no fn {func} taking {n} value{}", if n == 1 { "" } else { "s" }));
    }
    let ctx = context(project, selected, cursor);
    let engine = engine(name, &ctx);
    let back: Dynamic = engine.call_fn_with_options(rhai::CallFnOptions::new().eval_ast(false), &mut rhai::Scope::new(), ast, func, args).map_err(|e| e.to_string())?;
    let (out, project) = finish(engine, ctx)?;
    Ok((out, back, project))
}

fn finish(engine: Engine, ctx: Rc<RefCell<Ctx>>) -> Result<(Outcome, Rc<Project>), String> {
    drop(engine);
    let ctx = Rc::try_unwrap(ctx).map_err(|_| "the script is still running".to_string())?.into_inner();
    Ok((ctx.out, ctx.project))
}

/// The project out of `p`, copied only when something else still holds it.
fn unshare(p: Rc<Project>) -> Project {
    Rc::try_unwrap(p).unwrap_or_else(|p| Project::clone(&p))
}

fn engine(name: &str, ctx: &Rc<RefCell<Ctx>>) -> Engine {
    let mut engine = Engine::new();
    engine.set_max_operations(20_000_000);
    engine.set_max_call_levels(64);
    let c = ctx.clone();
    engine.register_fn("tracks", move || -> Array {
        c.borrow()
            .project
            .tracks
            .iter()
            .map(|t| {
                let mut m = Map::new();
                m.insert("id".into(), Dynamic::from(t.id.0 as i64));
                m.insert("name".into(), t.name.clone().into());
                m.insert("volume".into(), Dynamic::from(t.volume_db as f64));
                m.insert("pan".into(), Dynamic::from(t.pan as f64));
                m.insert("mute".into(), t.mute.into());
                m.insert("solo".into(), t.solo.into());
                m.into()
            })
            .collect()
    });
    let c = ctx.clone();
    engine.register_fn("project", move || -> Result<Dynamic, Box<EvalAltResult>> { rhai::serde::to_dynamic(&*c.borrow().project) });
    let c = ctx.clone();
    engine.register_fn("selected", move || -> Dynamic { c.borrow().selected.map_or(Dynamic::UNIT, |t| Dynamic::from(t.0 as i64)) });
    let c = ctx.clone();
    engine.register_fn("cursor", move || -> f64 { c.borrow().cursor });
    let c = ctx.clone();
    engine.register_fn("edit", move |change: Dynamic| -> Result<(), Box<EvalAltResult>> {
        let json: serde_json::Value = rhai::serde::from_dynamic(&change)?;
        let e: Edit = serde_json::from_value(json).map_err(fail)?;
        let mut cx = c.borrow_mut();
        e.clone().apply(Rc::make_mut(&mut cx.project)).map_err(fail)?;
        cx.out.edits.push(e);
        Ok(())
    });
    let c = ctx.clone();
    engine.register_fn("add_track", move |name: &str| -> Result<i64, Box<EvalAltResult>> {
        let mut cx = c.borrow_mut();
        let project = Rc::make_mut(&mut cx.project);
        let mut t = project.new_track();
        t.name = name.to_string();
        let id = t.id;
        let e = Edit::InsertTrack { index: project.tracks.len(), track: Box::new(t) };
        e.clone().apply(project).map_err(fail)?;
        cx.out.edits.push(e);
        Ok(id.0 as i64)
    });
    let c = ctx.clone();
    engine.register_fn("run", move |id: &str| -> Result<(), Box<EvalAltResult>> {
        if crate::views::menus::Cmd::parse(id).is_none() {
            return Err(fail(format!("no action {id:?}")));
        }
        c.borrow_mut().out.commands.push(id.to_string());
        Ok(())
    });
    let c = ctx.clone();
    engine.register_fn("add_macro", move |name: &str, steps: Array| {
        let steps = steps.into_iter().map(|s| s.to_string()).collect();
        c.borrow_mut().out.macros.push(daw_core::settings::Macro { name: name.to_string(), steps, one_undo: true });
    });
    let c = ctx.clone();
    engine.register_fn("bind", move |id: &str, keys: &str| -> Result<(), Box<EvalAltResult>> {
        keys.parse::<rune_ui::Chord>().map_err(|_| fail(format!("{keys:?} isn't a key chord")))?;
        c.borrow_mut().out.binds.push((id.to_string(), keys.to_string()));
        Ok(())
    });
    let c = ctx.clone();
    engine.register_fn("notice", move |text: &str| c.borrow_mut().out.notices.push(text.to_string()));
    let script = name.to_string();
    engine.register_fn("script_name", move || script.clone());
    let c = ctx.clone();
    engine.on_print(move |text| c.borrow_mut().out.notices.push(text.to_string()));
    engine
}

/// A control in a script's panel. Each but `Text` calls a function of the script: a button with
/// nothing, a slider with its value as it moves, a toggle with its new state.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    Text { text: String },
    Button { label: String, call: String },
    Slider { label: String, min: f64, max: f64, value: f64, call: String },
    Toggle { label: String, on: bool, call: String },
}

impl Control {
    pub fn label(&self) -> &str {
        match self {
            Control::Text { text } => text,
            Control::Button { label, .. } | Control::Slider { label, .. } | Control::Toggle { label, .. } => label,
        }
    }

    fn read(d: Dynamic) -> Result<Control, String> {
        let m = d.try_cast::<Map>().ok_or("each control is a map, such as #{ button: \"Go\", calls: \"go\" }")?;
        let text = |k: &str| m.get(k).map(|v| v.to_string());
        let num = |k: &str| m.get(k).and_then(|v| v.as_float().ok().or_else(|| v.as_int().ok().map(|i| i as f64)));
        let call = || text("calls").ok_or_else(|| "a control needs calls: the name of the function it runs".to_string());
        if let Some(text) = text("text") {
            return Ok(Control::Text { text });
        }
        if let Some(label) = text("button") {
            return Ok(Control::Button { label, call: call()? });
        }
        if let Some(label) = text("slider") {
            let (min, max) = (num("min").unwrap_or(0.0), num("max").unwrap_or(1.0));
            if max.is_nan() || min.is_nan() || max <= min {
                return Err(format!("{label}: max has to be above min"));
            }
            return Ok(Control::Slider { label, min, max, value: num("value").unwrap_or(min).clamp(min, max), call: call()? });
        }
        if let Some(label) = text("toggle") {
            return Ok(Control::Toggle { label, on: m.get("on").and_then(|v| v.as_bool().ok()).unwrap_or(false), call: call()? });
        }
        Err("a control is a text, button, slider or toggle".into())
    }
}

/// A script's panel as its `panel()` last gave it, or why it couldn't.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Panel {
    pub script: String,
    pub controls: Vec<Control>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The panel of the script `name`, when it defines `fn panel()`.
pub fn panel(name: &str, source: &str, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64) -> Option<Panel> {
    if !source.contains("fn panel") {
        return None;
    }
    panel_of(name, parse(name, source).and_then(|ast| call(name, &ast, project, selected, cursor, "panel", Vec::new())))
}

/// The panel what `panel()` gave makes.
fn panel_of(name: &str, got: Result<(Outcome, Dynamic, Rc<Project>), String>) -> Option<Panel> {
    if matches!(&got, Err(e) if e.starts_with("there's no fn panel")) {
        return None;
    }
    let controls = got.and_then(|(_, d, _)| d.try_cast::<Array>().ok_or_else(|| "panel() gives back an array of controls".to_string())).and_then(|a| a.into_iter().map(Control::read).collect::<Result<Vec<_>, _>>());
    Some(match controls {
        Ok(controls) => Panel { script: name.to_string(), controls, error: None },
        Err(e) => Panel { script: name.to_string(), controls: Vec::new(), error: Some(e) },
    })
}

const PANEL_EXAMPLE: &str = r#"// A panel script: panel() gives the controls the Scripts panel shows, read again whenever the
// project changes. Each control calls a function below. Everything a script can call works here:
// see the top of a new script from Actions > Scripts for the list.
//   #{ text: "..." }                                       a line of text
//   #{ button: "Label", calls: "fn_name" }                  calls fn_name()
//   #{ slider: "Label", min: 0, max: 1, value: 0.5, calls: "fn_name" }  calls fn_name(value) as it moves
//   #{ toggle: "Label", on: true, calls: "fn_name" }        calls fn_name(on)

fn panel() {
    let id = selected();
    if id == () {
        return [#{ text: "Select a track to trim its level and pan." }];
    }
    let t = tracks().filter(|t| t.id == id)[0];
    [
        #{ text: t.name },
        #{ slider: "Level", min: -36.0, max: 6.0, value: t.volume, calls: "level" },
        #{ slider: "Pan", min: -1.0, max: 1.0, value: t.pan, calls: "pan" },
        #{ toggle: "Mute", on: t.mute, calls: "mute" },
        #{ button: "Reset", calls: "reset" },
    ]
}

fn level(db) { edit(#{ Volume: #{ id: selected(), db: db } }); }
fn pan(p) { edit(#{ Pan: #{ id: selected(), pan: p } }); }
fn mute(on) { edit(#{ Mute: #{ id: selected(), on: on } }); }
fn reset() {
    level(0.0);
    pan(0.0);
    notice("Level and pan back to the middle");
}
"#;

/// A slider being dragged: the project as it was, to try each value against.
pub struct PanelDrag {
    pub script: String,
    pub control: usize,
    pub value: f64,
    base: Rc<Project>,
}

/// When the panels were last read, to read them again only on a change.
#[derive(Default)]
pub struct PanelWatch {
    changes: u64,
    selected: Option<TrackId>,
    files: Vec<(String, Option<SystemTime>)>,
    checked: Option<std::time::Instant>,
    /// Kept as set, for pictures of the panel.
    pinned: bool,
    compiled: HashMap<String, Compiled>,
}

/// A script as compiled when its file had the time `stamp`.
#[derive(Clone)]
struct Compiled {
    stamp: Option<SystemTime>,
    /// It says `fn panel`, so it may lay out a panel.
    panel: bool,
    ast: Result<Rc<AST>, String>,
}

fn stamp(name: &str) -> Option<SystemTime> {
    path(name).and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok())
}

fn stamps() -> Vec<(String, Option<SystemTime>)> {
    names().into_iter().map(|n| {
        let t = stamp(&n);
        (n, t)
    }).collect()
}

/// Script `name` compiled, from `cache` while its file still has the time `stamp`.
fn compiled(cache: &mut HashMap<String, Compiled>, name: &str, stamp: Option<SystemTime>) -> Option<Compiled> {
    if let Some(c) = cache.get(name).filter(|c| stamp.is_some() && c.stamp == stamp) {
        return Some(c.clone());
    }
    let source = path(name).and_then(|p| std::fs::read_to_string(p).ok())?;
    let c = Compiled { stamp, panel: source.contains("fn panel"), ast: parse(name, &source).map(Rc::new) };
    cache.insert(name.to_string(), c.clone());
    Some(c)
}

impl State {
    /// Run the script called `name`, applying its edits as one step. Gives back the actions it
    /// asked to run.
    pub fn run_script(&mut self, name: &str) -> Vec<String> {
        let Some(source) = path(name).and_then(|p| std::fs::read_to_string(p).ok()) else {
            self.notice = Some(format!("There's no script called {name}"));
            return Vec::new();
        };
        let (selected, cursor) = (self.selected, self.cursor);
        match self.lend(|p| run(name, &source, p, selected, cursor)) {
            Ok(out) => self.apply_script(name, out),
            Err(e) => {
                self.notice = Some(format!("{name}: {e}"));
                Vec::new()
            }
        }
    }

    /// Whether the Scripts panel is showing, docked or in its window.
    pub fn panels_shown(&self) -> bool {
        (self.dock == crate::app::Dock::Scripts && !self.settings.hide_dock) || self.is_floating(crate::app::Dock::Scripts)
    }

    /// Lend the project to scripts, taking it back after without a copy unless a script kept it.
    fn lend<R>(&mut self, f: impl FnOnce(&Rc<Project>) -> R) -> R {
        let shared = Rc::new(std::mem::take(&mut self.project));
        let r = f(&shared);
        self.project = unshare(shared);
        r
    }

    /// Read the scripts' panels again when the project, the selection or a script has changed,
    /// once any drag or other gesture has ended.
    pub fn panels_poll(&mut self) -> bool {
        if !self.panels_shown() || self.panel_drag.is_some() || self.panel_watch.pinned || self.in_gesture() {
            return false;
        }
        let w = &self.panel_watch;
        let fresh = w.checked.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500));
        if w.changes == self.changes && w.selected == self.selected && fresh {
            return false;
        }
        let files = stamps();
        if w.checked.is_some() && w.changes == self.changes && w.selected == self.selected && w.files == files {
            self.panel_watch.checked = Some(std::time::Instant::now());
            return false;
        }
        let w = &mut self.panel_watch;
        (w.changes, w.selected, w.checked, w.pinned) = (self.changes, self.selected, Some(std::time::Instant::now()), false);
        self.read_panels_of(files)
    }

    /// Read every script's panel now. Says whether any changed.
    pub fn read_panels(&mut self) -> bool {
        self.read_panels_of(stamps())
    }

    fn read_panels_of(&mut self, files: Vec<(String, Option<SystemTime>)>) -> bool {
        let cache = &mut self.panel_watch.compiled;
        cache.retain(|n, _| files.iter().any(|(f, _)| f == n));
        let scripts: Vec<(&str, Compiled)> = files.iter().filter_map(|(n, t)| Some((n.as_str(), compiled(cache, n, *t)?))).filter(|(_, c)| c.panel).collect();
        let (selected, cursor) = (self.selected, self.cursor);
        let panels: Vec<Panel> = self.lend(|p| scripts.into_iter().filter_map(|(n, c)| panel_of(n, c.ast.and_then(|ast| call(n, &ast, p, selected, cursor, "panel", Vec::new())))).collect());
        self.panel_watch.files = files;
        let changed = panels != self.panels;
        self.panels = panels;
        changed
    }

    /// Use control `control` of `script`'s panel: press a button, set a slider, flip a toggle.
    /// A slider's `Begin` and `Update` try the value live; `Commit` keeps it as one undo step.
    /// Gives back the actions it asked to run.
    pub fn panel_use(&mut self, script: &str, control: usize, value: f64, g: crate::kit::Gesture) -> Result<Vec<String>, String> {
        let c = compiled(&mut self.panel_watch.compiled, script, stamp(script)).ok_or_else(|| format!("There's no script called {script}"))?;
        self.use_control(script, c.ast, control, value, g)
    }

    fn use_control(&mut self, script: &str, ast: Result<Rc<AST>, String>, control: usize, value: f64, g: crate::kit::Gesture) -> Result<Vec<String>, String> {
        use crate::kit::Gesture;
        let c = self.panels.iter().find(|p| p.script == script).and_then(|p| p.controls.get(control)).cloned().ok_or_else(|| format!("{script} has no control {control}"))?;
        let (call_name, arg, label) = match &c {
            Control::Text { .. } => return Err("text does nothing when used".into()),
            Control::Button { label, call } => (call.clone(), None, label.clone()),
            Control::Toggle { label, on, call } => (call.clone(), Some(Dynamic::from(if g == Gesture::Step { !on } else { value > 0.5 })), label.clone()),
            Control::Slider { label, min, max, call, .. } => (call.clone(), Some(Dynamic::from(value.clamp(*min, *max))), label.clone()),
        };
        let args: Vec<Dynamic> = arg.into_iter().collect();
        let live = matches!(g, Gesture::Begin | Gesture::Update) && matches!(c, Control::Slider { .. });
        if g == Gesture::Cancel {
            if let Some(d) = self.panel_drag.take() {
                self.project = unshare(d.base);
                self.sync();
            }
            return Ok(Vec::new());
        }
        if live {
            let ast = ast?;
            let base = match self.panel_drag.take() {
                Some(d) if d.script == script && d.control == control => d.base,
                _ => Rc::new(self.project.clone()),
            };
            let (_, _, after) = call(script, &ast, &base, self.selected, self.cursor, &call_name, args)?;
            self.project = if Rc::ptr_eq(&after, &base) { Project::clone(&base) } else { unshare(after) };
            self.panel_drag = Some(PanelDrag { script: script.to_string(), control, value, base });
            self.sync();
            return Ok(Vec::new());
        }
        if let Some(d) = self.panel_drag.take() {
            self.project = unshare(d.base);
        }
        let (selected, cursor) = (self.selected, self.cursor);
        let out = ast.and_then(|ast| self.lend(|p| call(script, &ast, p, selected, cursor, &call_name, args).map(|(out, ..)| out)));
        let out = match out {
            Ok(out) => out,
            Err(e) => {
                self.sync();
                return Err(e);
            }
        };
        let had = out.edits.is_empty();
        let commands = self.apply_script(&label, out);
        if had {
            self.sync();
        }
        Ok(commands)
    }

    /// Show the example panel as if it were in the scripts folder, for pictures of the panel.
    pub fn example_panel(&mut self) {
        let (selected, cursor) = (self.selected, self.cursor);
        self.panels = self.lend(|p| panel("Track trim", PANEL_EXAMPLE, p, selected, cursor)).into_iter().collect();
        self.panel_watch = PanelWatch { pinned: true, ..Default::default() };
    }

    /// Write the example panel script to a new file, ready to change. Returns the file.
    pub fn new_panel_script(&mut self) -> Option<PathBuf> {
        let dir = folder()?;
        std::fs::create_dir_all(&dir).ok()?;
        let name = crate::dirs::free_name(&dir, "Track trim", ".rhai", |k| format!("Track trim {k}"));
        let file = dir.join(format!("{name}.rhai"));
        std::fs::write(&file, PANEL_EXAMPLE).ok()?;
        self.last_script = Some(file.clone());
        self.panel_watch = PanelWatch::default();
        Some(file)
    }

    fn apply_script(&mut self, name: &str, out: Outcome) -> Vec<String> {
        if !out.edits.is_empty() {
            self.edit(name, Edit::Batch(out.edits));
        }
        let settings = !out.macros.is_empty() || !out.binds.is_empty();
        for m in out.macros {
            self.settings.macros.retain(|x| x.name != m.name);
            self.settings.macros.push(m);
        }
        for (id, keys) in out.binds {
            if let Ok(c) = keys.parse() {
                crate::keys::bind(&mut self.settings, &id, Some(c));
            }
        }
        if settings {
            self.save_settings();
        }
        if let Some(n) = out.notices.last() {
            self.notice = Some(n.clone());
        }
        out.commands
    }

    /// Write the example script to a new file, ready to change. Returns the file.
    pub fn new_script(&mut self) -> Option<PathBuf> {
        let dir = folder()?;
        std::fs::create_dir_all(&dir).ok()?;
        let name = crate::dirs::free_name(&dir, "Duplicate quieter", ".rhai", |k| format!("Duplicate quieter {k}"));
        let file = dir.join(format!("{name}.rhai"));
        std::fs::write(&file, EXAMPLE).ok()?;
        self.last_script = Some(file.clone());
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::Gesture;

    #[test]
    fn the_example_script_adds_a_track_and_binds_itself_to_a_key() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[1].id;
        s.selected = Some(id);
        let before = s.project.tracks.len();
        let out = run("Duplicate quieter", EXAMPLE, &Rc::new(s.project.clone()), s.selected, 0.0).unwrap();
        assert_eq!(out.edits.len(), 3);
        assert_eq!(out.binds, vec![("script:Duplicate quieter".to_string(), "mod+alt+d".to_string())]);
        let commands = s.apply_script("Duplicate quieter", out);
        assert!(commands.is_empty());
        assert_eq!(s.project.tracks.len(), before + 1);
        let copy = s.project.tracks.last().unwrap();
        assert_eq!(copy.volume_db, s.project.tracks[1].volume_db - 6.0);
        assert_eq!(crate::keys::bound(&s.settings, "script:Duplicate quieter"), vec!["mod+alt+d"]);
        s.undo();
        assert_eq!(s.project.tracks.len(), before, "one step undoes it all");
    }

    #[test]
    fn a_panel_lays_out_controls_and_a_slider_drag_undoes_as_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let shared = |s: &State| Rc::new(s.project.clone());
        let trim = || parse("Trim", PANEL_EXAMPLE).map(Rc::new);
        assert!(panel("x", EXAMPLE, &shared(&s), None, 0.0).is_none(), "a script without fn panel has no panel");
        let p = panel("Trim", PANEL_EXAMPLE, &shared(&s), None, 0.0).unwrap();
        assert!(matches!(&p.controls[..], [Control::Text { .. }]), "{p:?}");
        let id = s.project.tracks[1].id;
        s.selected = Some(id);
        let p = panel("Trim", PANEL_EXAMPLE, &shared(&s), s.selected, 0.0).unwrap();
        assert_eq!(p.controls.iter().map(Control::label).collect::<Vec<_>>(), [s.project.tracks[1].name.as_str(), "Level", "Pan", "Mute", "Reset"]);
        s.panels = vec![p];
        let before = s.project.tracks[1].volume_db;
        let undo = s.history.undo_label().map(str::to_string);
        for (v, g) in [(-3.0, Gesture::Begin), (-9.0, Gesture::Update), (-12.0, Gesture::Update)] {
            s.use_control("Trim", trim(), 1, v, g).unwrap();
            assert_eq!(s.project.tracks[1].volume_db, v as f32, "each value is tried live");
            assert_eq!(s.history.undo_label().map(str::to_string), undo, "and kept out of the history");
        }
        s.use_control("Trim", trim(), 1, -12.0, Gesture::Commit).unwrap();
        assert_eq!(s.project.tracks[1].volume_db, -12.0);
        s.undo();
        assert_eq!(s.project.tracks[1].volume_db, before, "one undo takes the whole drag back");
        s.use_control("Trim", trim(), 3, 0.0, Gesture::Step).unwrap();
        assert!(s.project.tracks[1].mute, "a toggle flips");
        s.use_control("Trim", trim(), 4, 0.0, Gesture::Step).unwrap();
        assert_eq!((s.project.tracks[1].volume_db, s.project.tracks[1].pan), (0.0, 0.0));
        assert!(s.use_control("Trim", trim(), 0, 0.0, Gesture::Step).is_err(), "text does nothing");
        let bad = panel("Bad", "fn panel() { [#{ slider: \"S\" }] }", &shared(&s), None, 0.0).unwrap();
        assert!(bad.error.unwrap().contains("calls"));
    }

    #[test]
    fn a_bad_edit_or_endless_loop_stops_with_a_message() {
        let p = Rc::new(Project::default());
        assert!(run("x", "edit(#{ Volume: #{ id: 99, db: 0.0 } });", &p, None, 0.0).is_err());
        assert!(run("x", "loop { }", &p, None, 0.0).is_err());
        let out = run("x", "run(\"zoom-fit\"); add_macro(\"Fit and snap\", [\"zoom-fit\", \"snap\"]);", &p, None, 0.0).unwrap();
        assert_eq!(out.commands, vec!["zoom-fit"]);
        assert_eq!(out.macros[0].steps, vec!["zoom-fit", "snap"]);
    }
}
