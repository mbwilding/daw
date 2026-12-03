//! Scripts: Rhai files in the scripts folder. Each is an action, `script:<name>`, in Edit >
//! Scripts, the action list and MCP. A script reads the project, changes it with the same
//! edits MCP's edit tool takes, runs other actions, makes macros and binds keys. Its edits undo
//! as one step.

use crate::app::State;
use daw_core::{Edit, Project, TrackId};
use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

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
    project: Project,
    selected: Option<TrackId>,
    cursor: f64,
    out: Outcome,
}

const EXAMPLE: &str = r#"// A script is an action: run it from Edit > Scripts or the action list, or give it keys.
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

/// Run `source` against `project`, giving back what it did.
pub fn run(name: &str, source: &str, project: &Project, selected: Option<TrackId>, cursor: f64) -> Result<Outcome, String> {
    let ctx = Rc::new(RefCell::new(Ctx { project: project.clone(), selected, cursor, out: Outcome::default() }));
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
    engine.register_fn("project", move || -> Result<Dynamic, Box<EvalAltResult>> { rhai::serde::to_dynamic(&c.borrow().project) });
    let c = ctx.clone();
    engine.register_fn("selected", move || -> Dynamic { c.borrow().selected.map_or(Dynamic::UNIT, |t| Dynamic::from(t.0 as i64)) });
    let c = ctx.clone();
    engine.register_fn("cursor", move || -> f64 { c.borrow().cursor });
    let c = ctx.clone();
    engine.register_fn("edit", move |change: Dynamic| -> Result<(), Box<EvalAltResult>> {
        let json: serde_json::Value = rhai::serde::from_dynamic(&change)?;
        let e: Edit = serde_json::from_value(json).map_err(fail)?;
        let mut cx = c.borrow_mut();
        e.clone().apply(&mut cx.project).map_err(fail)?;
        cx.out.edits.push(e);
        Ok(())
    });
    let c = ctx.clone();
    engine.register_fn("add_track", move |name: &str| -> Result<i64, Box<EvalAltResult>> {
        let mut cx = c.borrow_mut();
        let mut t = cx.project.new_track();
        t.name = name.to_string();
        let id = t.id;
        let e = Edit::InsertTrack { index: cx.project.tracks.len(), track: Box::new(t) };
        e.clone().apply(&mut cx.project).map_err(fail)?;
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
        c.borrow_mut().out.macros.push(daw_core::settings::Macro { name: name.to_string(), steps });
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
    engine.run(source).map_err(|e| e.to_string())?;
    drop(engine);
    let ctx = Rc::try_unwrap(ctx).map_err(|_| "the script is still running".to_string())?;
    Ok(ctx.into_inner().out)
}

impl State {
    /// Run the script called `name`, applying its edits as one step. Gives back the actions it
    /// asked to run.
    pub fn run_script(&mut self, name: &str) -> Vec<String> {
        let Some(source) = path(name).and_then(|p| std::fs::read_to_string(p).ok()) else {
            self.notice = Some(format!("There's no script called {name}"));
            return Vec::new();
        };
        match run(name, &source, &self.project, self.selected, self.cursor) {
            Ok(out) => self.apply_script(name, out),
            Err(e) => {
                self.notice = Some(format!("{name}: {e}"));
                Vec::new()
            }
        }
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
        let name = (1..).map(|k| if k == 1 { "Duplicate quieter".to_string() } else { format!("Duplicate quieter {k}") }).find(|n| !dir.join(format!("{n}.rhai")).exists())?;
        let file = dir.join(format!("{name}.rhai"));
        std::fs::write(&file, EXAMPLE).ok()?;
        self.last_script = Some(file.clone());
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_script_adds_a_track_and_binds_itself_to_a_key() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[1].id;
        s.selected = Some(id);
        let before = s.project.tracks.len();
        let out = run("Duplicate quieter", EXAMPLE, &s.project, s.selected, 0.0).unwrap();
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
    fn a_bad_edit_or_endless_loop_stops_with_a_message() {
        let p = Project::default();
        assert!(run("x", "edit(#{ Volume: #{ id: 99, db: 0.0 } });", &p, None, 0.0).is_err());
        assert!(run("x", "loop { }", &p, None, 0.0).is_err());
        let out = run("x", "run(\"zoom-fit\"); add_macro(\"Fit and snap\", [\"zoom-fit\", \"snap\"]);", &p, None, 0.0).unwrap();
        assert_eq!(out.commands, vec!["zoom-fit"]);
        assert_eq!(out.macros[0].steps, vec!["zoom-fit", "snap"]);
    }
}
