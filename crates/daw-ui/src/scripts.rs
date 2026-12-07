//! Scripts: Rhai files in the scripts folder. Each is an action, `script:<name>`, in Edit >
//! Scripts, the action list and MCP. A script reads the project, changes it with the same
//! edits MCP's edit tool takes, runs other actions, makes macros and binds keys. Its edits undo
//! as one step. A script that defines `fn panel()` also shows controls in the Scripts panel,
//! each calling a function of the script. `daw script` and MCP's `script` tool run a script
//! file or source outside the menus, the command line one headless.

use crate::app::State;
use daw_core::{Edit, Project, TrackId};
use rhai::{AST, Array, Dynamic, Engine, EvalAltResult, Map};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
    /// A project file it opened in place of the one it was given, to open before its edits.
    pub open: Option<PathBuf>,
    /// Saves and renders, in the order it asked for them.
    pub files: Vec<FileStep>,
}

/// A save or render a script asked for, of the project as it was then: `None` when that's the
/// project as the script left it.
#[allow(clippy::large_enum_variant)]
pub enum FileStep {
    Save { project: Option<Rc<Project>>, path: PathBuf },
    Render { project: Option<Rc<Project>>, path: PathBuf, spec: daw_core::render::RenderSpec },
}

impl FileStep {
    fn project_mut(&mut self) -> &mut Option<Rc<Project>> {
        match self {
            FileStep::Save { project, .. } | FileStep::Render { project, .. } => project,
        }
    }
}

/// Where a script runs: its name, the folder its relative paths start from, the values it was
/// given and the project's file.
#[derive(Clone, Default)]
pub struct Env {
    pub name: String,
    pub dir: Option<PathBuf>,
    pub args: Map,
    pub file: Option<PathBuf>,
}

impl Env {
    /// A script in the scripts folder.
    pub fn named(name: &str, file: Option<PathBuf>) -> Env {
        Env { name: name.to_string(), dir: folder(), args: Map::new(), file }
    }

    fn resolve(&self, p: &str) -> PathBuf {
        let p = PathBuf::from(p);
        match &self.dir {
            Some(d) if p.is_relative() => d.join(p),
            _ => p,
        }
    }
}

struct Ctx {
    /// Shared with the caller until the script changes it.
    project: Rc<Project>,
    selected: Option<TrackId>,
    cursor: f64,
    file: Option<PathBuf>,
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
//   open(file)        open a project in place of this one
//   save() save(file) save the project as it is now, once the script ends
//   render(file, #{ ... })   render the project as it is now, once the script ends, with
//                     the render tool's options, such as #{ format: "flac", tail: 0.5 }
//   path(file)        a file named from this script's folder
//   read_text(file)   a text file's contents
//   files(folder)     the files in a folder; files(folder, "wav") those with an extension
//   args()            the values given with daw script --arg or MCP's script tool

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

fn context(env: &Env, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64) -> Rc<RefCell<Ctx>> {
    Rc::new(RefCell::new(Ctx { project: project.clone(), selected, cursor, file: env.file.clone(), out: Outcome::default() }))
}

/// Run `source` against `project`, giving back what it did and the value it ended with.
pub fn run(env: &Env, source: &str, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64) -> Result<(Outcome, Dynamic), String> {
    let ctx = context(env, project, selected, cursor);
    let engine = engine(env, &ctx);
    let back = engine.eval::<Dynamic>(source).map_err(|e| e.to_string())?;
    finish(engine, ctx).map(|(out, _)| (out, back))
}

/// Compile `source`, to call its functions.
pub fn parse(name: &str, source: &str) -> Result<AST, String> {
    let env = Env::named(name, None);
    engine(&env, &context(&env, &Rc::default(), None, 0.0)).compile(source).map_err(|e| e.to_string())
}

fn has_fn(ast: &AST, func: &str, n: usize) -> bool {
    ast.iter_functions().any(|f| f.name == func && f.params.len() == n)
}

/// Call the script's function `func` with `args`, without running the rest of the script.
/// Gives back what it did, what the function returned and the project as it left it.
pub fn call(env: &Env, ast: &AST, project: &Rc<Project>, selected: Option<TrackId>, cursor: f64, func: &str, args: Vec<Dynamic>) -> Result<(Outcome, Dynamic, Rc<Project>), String> {
    let n = args.len();
    if !has_fn(ast, func, n) {
        return Err(format!("there's no fn {func} taking {n} value{}", if n == 1 { "" } else { "s" }));
    }
    let ctx = context(env, project, selected, cursor);
    let engine = engine(env, &ctx);
    let back: Dynamic = engine.call_fn_with_options(rhai::CallFnOptions::new().eval_ast(false), &mut rhai::Scope::new(), ast, func, args).map_err(|e| e.to_string())?;
    let (out, project) = finish(engine, ctx)?;
    Ok((out, back, project))
}

fn finish(engine: Engine, ctx: Rc<RefCell<Ctx>>) -> Result<(Outcome, Rc<Project>), String> {
    drop(engine);
    let mut ctx = Rc::try_unwrap(ctx).map_err(|_| "the script is still running".to_string())?.into_inner();
    for step in &mut ctx.out.files {
        let p = step.project_mut();
        if p.as_ref().is_some_and(|p| Rc::ptr_eq(p, &ctx.project)) {
            *p = None;
        }
    }
    Ok((ctx.out, ctx.project))
}

/// The project out of `p`, copied only when something else still holds it.
fn unshare(p: Rc<Project>) -> Project {
    Rc::try_unwrap(p).unwrap_or_else(|p| Project::clone(&p))
}

fn engine(env: &Env, ctx: &Rc<RefCell<Ctx>>) -> Engine {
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
    let script = env.name.clone();
    engine.register_fn("script_name", move || script.clone());
    let c = ctx.clone();
    engine.on_print(move |text| c.borrow_mut().out.notices.push(text.to_string()));
    files_api(&mut engine, env, ctx);
    engine
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// What a script reaches beyond the project: files named from its folder, opening, saving and
/// rendering projects, and the values it was given.
fn files_api(engine: &mut Engine, env: &Env, ctx: &Rc<RefCell<Ctx>>) {
    let env = Rc::new(env.clone());
    let e = env.clone();
    engine.register_fn("args", move || e.args.clone());
    let e = env.clone();
    engine.register_fn("script_dir", move || e.dir.as_deref().map_or_else(String::new, shown));
    let e = env.clone();
    engine.register_fn("path", move |p: &str| shown(&e.resolve(p)));
    let e = env.clone();
    engine.register_fn("read_text", move |p: &str| -> Result<String, Box<EvalAltResult>> {
        let path = e.resolve(p);
        std::fs::read_to_string(&path).map_err(|err| fail(format!("{}: {err}", path.display())))
    });
    let list = |e: &Env, dir: &str, ext: Option<&str>| -> Result<Array, Box<EvalAltResult>> {
        let dir = e.resolve(dir);
        let mut out: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|err| fail(format!("{}: {err}", dir.display())))?
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.is_file() && ext.is_none_or(|x| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x.trim_start_matches('.')))))
            .collect();
        out.sort();
        Ok(out.iter().map(|p| shown(p).into()).collect())
    };
    let e = env.clone();
    engine.register_fn("files", move |dir: &str| list(&e, dir, None));
    let e = env.clone();
    engine.register_fn("files", move |dir: &str, ext: &str| list(&e, dir, Some(ext)));
    let c = ctx.clone();
    engine.register_fn("project_path", move || -> Dynamic { c.borrow().file.as_deref().map_or(Dynamic::UNIT, |p| shown(p).into()) });
    let (e, c) = (env.clone(), ctx.clone());
    engine.register_fn("open", move |p: &str| -> Result<(), Box<EvalAltResult>> {
        let path = e.resolve(p);
        let (mut project, _) = daw_core::file::open_found(&path).map_err(|err| fail(format!("Could not open {}: {err}", path.display())))?;
        project.name = crate::app::project_name(&path);
        let mut cx = c.borrow_mut();
        cx.project = Rc::new(project);
        cx.file = (!daw_core::rpp::is_rpp(&path)).then(|| path.clone());
        cx.out.edits.clear();
        cx.out.open = Some(path);
        Ok(())
    });
    let c = ctx.clone();
    engine.register_fn("save", move || -> Result<(), Box<EvalAltResult>> {
        let mut cx = c.borrow_mut();
        let path = cx.file.clone().ok_or_else(|| fail("the project has no file yet: give save a path"))?;
        let project = Some(cx.project.clone());
        cx.out.files.push(FileStep::Save { project, path });
        Ok(())
    });
    let (e, c) = (env.clone(), ctx.clone());
    engine.register_fn("save", move |p: &str| -> Result<(), Box<EvalAltResult>> {
        let mut path = e.resolve(p);
        if path.extension().is_none() {
            path.set_extension(daw_core::file::EXTENSION);
        }
        if daw_core::rpp::is_rpp(&path) {
            return Err(fail(format!("REAPER projects only open here: save as a .{} file", daw_core::file::EXTENSION)));
        }
        let mut cx = c.borrow_mut();
        cx.file = Some(path.clone());
        let project = Some(cx.project.clone());
        cx.out.files.push(FileStep::Save { project, path });
        Ok(())
    });
    let render = |e: &Env, c: &RefCell<Ctx>, p: &str, options: Option<Map>| -> Result<(), Box<EvalAltResult>> {
        let path = e.resolve(p);
        let format_given = options.as_ref().is_some_and(|o| o.contains_key("format"));
        let mut spec: daw_core::render::RenderSpec = match options {
            Some(o) => {
                let json: serde_json::Value = rhai::serde::from_dynamic(&o.into())?;
                serde_json::from_value(json).map_err(|err| fail(format!("render options: {err}")))?
            }
            None => daw_core::render::RenderSpec::default(),
        };
        if !format_given && let Some(f) = path.extension().and_then(|x| daw_core::render::RenderFormat::from_extension(&x.to_string_lossy(), spec.format)) {
            spec.format = f;
        }
        let mut cx = c.borrow_mut();
        let project = Some(cx.project.clone());
        cx.out.files.push(FileStep::Render { project, path, spec });
        Ok(())
    };
    let (e, c) = (env.clone(), ctx.clone());
    engine.register_fn("render", move |p: &str| render(&e, &c, p, None));
    let (e, c) = (env, ctx.clone());
    engine.register_fn("render", move |p: &str, options: Map| render(&e, &c, p, Some(options)));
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
    panel_of(name, parse(name, source).and_then(|ast| call(&Env::named(name, None), &ast, project, selected, cursor, "panel", Vec::new())))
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
        let (selected, cursor, env) = (self.selected, self.cursor, Env::named(name, self.path.clone()));
        match self.lend(|p| run(&env, &source, p, selected, cursor)).and_then(|(out, _)| self.apply_script(name, out)) {
            Ok(done) => done.commands,
            Err(e) => {
                self.notice = Some(format!("{name}: {e}"));
                Vec::new()
            }
        }
    }

    /// Run a script file, or source with no file, outside the menus: its top level, or its
    /// function `call` (given the args when it takes a value). Applies its edits as one step,
    /// then runs the actions it asked for through `cx`, failing on one that needs the window
    /// when there's none.
    pub fn run_script_request(&mut self, r: Request, cx: &mut crate::mcp::Ctx) -> Result<Report, String> {
        let (name, source, dir) = match (r.file, r.source) {
            (Some(f), None) => {
                let f = std::path::absolute(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                let source = std::fs::read_to_string(&f).map_err(|e| format!("Could not read {}: {e}", f.display()))?;
                let name = f.file_stem().map_or_else(|| "script".into(), |s| s.to_string_lossy().into_owned());
                (name, source, f.parent().map(Path::to_path_buf))
            }
            (None, Some(source)) => ("script".to_string(), source, self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(|| std::env::current_dir().ok())),
            _ => return Err("give a script file or its source, one of the two".into()),
        };
        let env = Env { name, dir, args: r.args, file: self.path.clone() };
        let (selected, cursor) = (self.selected, self.cursor);
        let ran = match &r.call {
            None => self.lend(|p| run(&env, &source, p, selected, cursor)),
            Some(f) => parse(&env.name, &source).and_then(|ast| {
                let args = if has_fn(&ast, f, 1) { vec![Dynamic::from(env.args.clone())] } else { Vec::new() };
                self.lend(|p| call(&env, &ast, p, selected, cursor, f, args).map(|(out, back, _)| (out, back)))
            }),
        };
        let (out, back) = ran.map_err(|e| format!("{}: {e}", env.name))?;
        let value = if back.is_unit() { serde_json::Value::Null } else { rhai::serde::from_dynamic(&back).map_err(|e| e.to_string())? };
        let (notices, edits) = (out.notices.clone(), out.edits.len());
        let done = self.apply_script(&env.name, out)?;
        for id in &done.commands {
            if matches!(crate::views::menus::Cmd::parse(id), Some(crate::views::menus::Cmd::Script(_) | crate::views::menus::Cmd::Macro(_))) {
                continue;
            }
            if !crate::mcp::run_command(self, id, cx).map_err(|e| format!("{id}: {e}"))? {
                return Err(format!("{id} needs the window: run it with daw open"));
            }
        }
        if r.wait {
            self.await_renders()?;
        }
        Ok(Report { value, notices, edits, commands: done.commands, rendered: done.rendered, saved: done.saved })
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
        let (selected, cursor, file) = (self.selected, self.cursor, self.path.clone());
        let panels: Vec<Panel> = self.lend(|p| scripts.into_iter().filter_map(|(n, c)| panel_of(n, c.ast.and_then(|ast| call(&Env::named(n, file.clone()), &ast, p, selected, cursor, "panel", Vec::new())))).collect());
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
        let env = Env::named(script, self.path.clone());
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
            let (_, _, after) = call(&env, &ast, &base, self.selected, self.cursor, &call_name, args)?;
            self.project = if Rc::ptr_eq(&after, &base) { Project::clone(&base) } else { unshare(after) };
            self.panel_drag = Some(PanelDrag { script: script.to_string(), control, value, base });
            self.sync();
            return Ok(Vec::new());
        }
        if let Some(d) = self.panel_drag.take() {
            self.project = unshare(d.base);
        }
        let (selected, cursor) = (self.selected, self.cursor);
        let out = ast.and_then(|ast| self.lend(|p| call(&env, &ast, p, selected, cursor, &call_name, args).map(|(out, ..)| out)));
        let out = match out {
            Ok(out) => out,
            Err(e) => {
                self.sync();
                return Err(e);
            }
        };
        let had = out.edits.is_empty();
        let applied = self.apply_script(&label, out);
        if had {
            self.sync();
        }
        Ok(applied?.commands)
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

    /// Apply what a script did: the project it opened, its edits as one step, its macros and
    /// keys, then its saves and renders in order. Gives back the actions it asked to run.
    fn apply_script(&mut self, name: &str, out: Outcome) -> Result<Applied, String> {
        if let Some(path) = &out.open {
            self.try_open(path)?;
        }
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
        let mut done = Applied { commands: out.commands, ..Default::default() };
        for step in out.files {
            match step {
                FileStep::Save { project: None, path } => {
                    self.try_save(&path)?;
                    done.saved.push(path);
                }
                FileStep::Save { project: Some(p), path } => {
                    let mut p = unshare(p);
                    p.name = crate::app::project_name(&path);
                    daw_core::file::save(&p, &path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
                    done.saved.push(path);
                }
                FileStep::Render { project, path, spec } => {
                    self.settle_media(project.as_deref());
                    done.rendered.extend(self.render_project(project.map(unshare), spec, path)?);
                }
            }
        }
        if let Some(n) = out.notices.last() {
            self.notice = Some(n.clone());
        }
        Ok(done)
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

/// What applying a script did beyond its edits.
#[derive(Default)]
pub struct Applied {
    pub commands: Vec<String>,
    pub rendered: Vec<PathBuf>,
    pub saved: Vec<PathBuf>,
}

/// A script to run outside the menus: a file, or source with no file.
#[derive(Default)]
pub struct Request {
    pub file: Option<PathBuf>,
    pub source: Option<String>,
    /// A function to call in place of the top level.
    pub call: Option<String>,
    pub args: Map,
    /// Wait for its renders to finish.
    pub wait: bool,
}

/// What running a script did.
#[derive(Debug, Default, serde::Serialize)]
pub struct Report {
    /// What it ended with or its function returned; null for nothing.
    pub value: serde_json::Value,
    pub notices: Vec<String>,
    pub edits: usize,
    pub commands: Vec<String>,
    pub rendered: Vec<PathBuf>,
    pub saved: Vec<PathBuf>,
}

/// What `daw script` was asked to do.
pub struct Cli {
    pub file: PathBuf,
    pub project: Option<PathBuf>,
    /// Save once it's done: to the path, or the project's own file with none.
    pub save: Option<Option<PathBuf>>,
    pub call: Option<String>,
    pub args: Vec<(String, String)>,
}

/// `daw script`: run a script file headless, with the state and engine `daw mcp --headless`
/// uses. Prints its notices and value; a failure goes to stderr with a failing exit code.
pub fn cli(c: Cli) -> std::process::ExitCode {
    let mut s = State::new();
    crate::app::boot(&mut s, std::sync::Arc::new(|| {}));
    s.settings_loaded = false;
    match headless(&mut s, c) {
        Ok((printed, report)) => {
            for f in report.rendered.iter().chain(&report.saved) {
                eprintln!("{}", f.display());
            }
            print!("{printed}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// A `--arg` value: JSON when it reads as JSON, such as a number, otherwise text.
fn arg_value(v: &str) -> Dynamic {
    serde_json::from_str::<serde_json::Value>(v).ok().and_then(|j| rhai::serde::to_dynamic(j).ok()).unwrap_or_else(|| v.into())
}

/// Run `c` against `s`, giving what it prints and its report.
fn headless(s: &mut State, c: Cli) -> Result<(String, Report), String> {
    if let Some(p) = &c.project {
        s.try_open(p)?;
    }
    let args = c.args.into_iter().map(|(k, v)| (k.into(), arg_value(&v))).collect();
    let report = s.run_script_request(Request { file: Some(c.file), source: None, call: c.call, args, wait: true }, &mut crate::mcp::Ctx { tx: None, quit: false })?;
    if let Some(save) = c.save {
        let path = save.or_else(|| s.path.clone()).ok_or("--save needs a path: the project has no file yet")?;
        s.try_save(&path)?;
    }
    Ok((printed(&report), report))
}

/// The notices a script gave, a line each, then its value: text as it is, a map or array as
/// JSON.
fn printed(r: &Report) -> String {
    let mut out: String = r.notices.iter().map(|n| format!("{n}\n")).collect();
    match &r.value {
        serde_json::Value::Null => {}
        serde_json::Value::String(t) => out.push_str(&format!("{t}\n")),
        v @ (serde_json::Value::Array(_) | serde_json::Value::Object(_)) => out.push_str(&format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default())),
        v => out.push_str(&format!("{v}\n")),
    }
    out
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
        let out = run(&Env::named("Duplicate quieter", None), EXAMPLE, &Rc::new(s.project.clone()), s.selected, 0.0).unwrap().0;
        assert_eq!(out.edits.len(), 3);
        assert_eq!(out.binds, vec![("script:Duplicate quieter".to_string(), "mod+alt+d".to_string())]);
        let commands = s.apply_script("Duplicate quieter", out).unwrap().commands;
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
        assert!(run(&Env::named("x", None), "edit(#{ Volume: #{ id: 99, db: 0.0 } });", &p, None, 0.0).is_err());
        assert!(run(&Env::named("x", None), "loop { }", &p, None, 0.0).is_err());
        let out = run(&Env::named("x", None), "run(\"zoom-fit\"); add_macro(\"Fit and snap\", [\"zoom-fit\", \"snap\"]);", &p, None, 0.0).unwrap().0;
        assert_eq!(out.commands, vec!["zoom-fit"]);
        assert_eq!(out.macros[0].steps, vec!["zoom-fit", "snap"]);
    }

    fn cli(dir: &Path, script: &str, source: &str) -> Cli {
        let file = dir.join(script);
        std::fs::write(&file, source).unwrap();
        Cli { file, project: None, save: None, call: None, args: Vec::new() }
    }

    #[test]
    fn a_script_runs_headless_against_a_project_and_saves_it() {
        let dir = daw_core::scratch::path("daw-script-headless");
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.daw");
        let mut p = Project::default();
        let mut t = p.new_track();
        t.name = "Drums".into();
        p.tracks.push(t);
        daw_core::file::save(&p, &song).unwrap();
        std::fs::write(dir.join("names.txt"), "Bass\nKeys\n").unwrap();
        let source = r#"
            let n = tracks().len();
            for t in tracks() { edit(#{ Volume: #{ id: t.id, db: args().gain } }); }
            for name in read_text("names.txt").split("\n") { if name != "" { add_track(name); } }
            notice("trimmed " + n);
            #{ before: n, names: tracks().map(|t| t.name), here: files(".", "txt").len() }
        "#;
        let mut c = cli(&dir, "tidy.rhai", source);
        c.project = Some(song.clone());
        c.save = Some(Some(dir.join("out.daw")));
        c.args = vec![("gain".into(), "-6".into())];
        let mut s = State::new();
        let (printed, report) = headless(&mut s, c).unwrap();
        assert!(printed.starts_with("trimmed 1\n{"), "{printed}");
        let value: serde_json::Value = serde_json::from_str(&printed["trimmed 1\n".len()..]).unwrap();
        assert_eq!(value, serde_json::json!({ "before": 1, "names": ["Drums", "Bass", "Keys"], "here": 1 }));
        assert_eq!(report.edits, 3);
        let out = daw_core::file::load(&dir.join("out.daw")).unwrap();
        assert_eq!(out.tracks.iter().map(|t| (t.name.as_str(), t.volume_db)).collect::<Vec<_>>(), [("Drums", -6.0), ("Bass", 0.0), ("Keys", 0.0)]);
        s.undo();
        assert_eq!(s.project.tracks.len(), 1, "one undo takes the whole script back");

        let mut c = cli(&dir, "call.rhai", "notice(\"top level\");\nfn add(a) { add_track(a.name); a.name + \" added\" }");
        c.call = Some("add".into());
        c.args = vec![("name".into(), "Lead".into())];
        let (printed, _) = headless(&mut State::new(), c).unwrap();
        assert_eq!(printed, "Lead added\n", "only the function runs, and text prints as it is");

        let mut c = cli(&dir, "saves.rhai", "add_track(\"A\"); save(\"a\"); add_track(\"B\"); save(\"b.daw\"); open(\"song.daw\"); add_track(\"C\"); project_path()");
        c.project = Some(song.clone());
        let mut s = State::new();
        let (printed, report) = headless(&mut s, c).unwrap();
        assert_eq!(printed.trim(), song.display().to_string(), "open makes the opened file the project's");
        assert_eq!(report.saved, [dir.join("a.daw"), dir.join("b.daw")]);
        let names = |f: &str| daw_core::file::load(&dir.join(f)).unwrap().tracks.into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert_eq!((names("a.daw"), names("b.daw")), (vec!["Drums".to_string(), "A".into()], vec!["Drums".to_string(), "A".into(), "B".into()]), "each save keeps the project as it was then");
        assert_eq!(s.project.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Drums", "C"], "the opened project with the edits after it");

        assert!(headless(&mut State::new(), cli(&dir, "window.rhai", "run(\"actions\");")).unwrap_err().contains("needs the window"));
        let e = headless(&mut State::new(), cli(&dir, "bad.rhai", "edit(#{ Volume: #{ id: 999, db: 0.0 } });")).unwrap_err();
        assert!(e.starts_with("bad: "), "{e}");
        let mut c = cli(&dir, "nofile.rhai", "1");
        c.save = Some(None);
        assert!(headless(&mut State::new(), c).unwrap_err().contains("--save needs a path"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_script_renders_the_project_as_it_was_when_it_asked() {
        let dir = daw_core::scratch::path("daw-script-render");
        std::fs::create_dir_all(&dir).unwrap();
        let (wav, rate) = (dir.join("tone.wav"), 48_000);
        let data: Vec<f32> = (0..rate as usize * 2).map(|i| if (i / 2) % 100 < 50 { 0.5 } else { -0.5 }).collect();
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        let song = dir.join("song.daw");
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(daw_core::Item::audio(&wav, 0.0, 1.0));
        p.tracks.push(t);
        daw_core::file::save(&p, &song).unwrap();
        let source = r#"
            render("loud.wav", #{ tail: 0.0, format: "wav32" });
            edit(#{ Volume: #{ id: tracks()[0].id, db: -12.0 } });
            render("out/quiet.wav", #{ tail: 0.0 });
        "#;
        let mut c = cli(&dir, "render.rhai", source);
        c.project = Some(song);
        let (_, report) = headless(&mut State::new(), c).unwrap();
        assert_eq!(report.rendered, [dir.join("loud.wav"), dir.join("out").join("quiet.wav")]);
        let peak = |f: &Path| {
            let c = daw_media::decode(f, rate).unwrap();
            (0..c.frames()).filter_map(|i| c.frame(i)).fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        let (loud, quiet) = (peak(&dir.join("loud.wav")), peak(&dir.join("out").join("quiet.wav")));
        assert!(loud > 0.3, "{loud}");
        assert!((20.0 * (quiet / loud).log10() + 12.0).abs() < 0.5, "the second render hears the edit made before it: {loud} {quiet}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
