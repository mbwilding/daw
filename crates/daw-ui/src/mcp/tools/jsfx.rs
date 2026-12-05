//! The tool for JS effect code: its problems, what can be typed at a place and what a word
//! there is, and the code editor's open file.

use super::{Ctx, tool};
use crate::app::State;
use daw_engine::daw_host;
use daw_jsfx::lang::{Analysis, Env, Lines, Severity};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn tools() -> [super::Tool; 1] {
    [tool(
        "jsfx",
        "JS effect code (.jsfx and .jsfx-inc, REAPER's EEL2): its errors and warnings with line, column and byte range, and at a byte offset the completions there and the documentation for the word. Reads `text`, else the file at `path`, else the code editor's open file. `open` opens a file in the code editor first; `replace` types new text over the open file, as the user would, so the menu command js-save (Ctrl+S) writes it and swaps every slot running it to the new code when it compiles. js-new makes a new effect from a template, js-edit opens the focused slot's code.",
        jsfx,
    )]
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct JsfxArgs {
    /// Code to read. Leave out to read `path`, or the code editor's open file.
    #[serde(default)]
    text: Option<String>,
    /// A .jsfx or .jsfx-inc file: read when there's no `text`, and where its imports are looked for beside.
    #[serde(default)]
    path: Option<PathBuf>,
    /// A byte offset into the code: also list what can be typed there and what the word there is.
    #[serde(default)]
    at: Option<usize>,
    /// Open this file in the code editor before anything else.
    #[serde(default)]
    open: Option<PathBuf>,
    /// Put this text in the code editor's open file in place of what it holds (unsaved until js-save).
    #[serde(default)]
    replace: Option<String>,
    /// The most completions to list (default 30).
    #[serde(default)]
    limit: Option<usize>,
}

fn jsfx(s: &mut State, a: JsfxArgs, _: &mut Ctx) -> Result<Value, String> {
    if let Some(p) = &a.open {
        s.open_code(p)?;
    }
    if let Some(t) = a.replace {
        let d = s.code.doc_mut().ok_or("nothing is open in the code editor")?;
        if d.read_only {
            return Err(format!("{} is one of REAPER's own and opens read only: run js-save-copy first", d.name()));
        }
        let all = d.edit.text.len();
        d.edit.set_selection(0, all);
        d.edit.insert(&t);
        s.code_changed();
        s.code.popup = None;
    }
    let (text, path, editor) = match (a.text, a.path) {
        (Some(t), p) => (t, p, None),
        (None, Some(p)) => (std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("couldn't read {}: {e}", p.display()))?, Some(p), None),
        (None, None) => {
            let d = s.code.doc().ok_or("give text or path, or open a file in the code editor")?;
            let info = json!({ "path": d.path, "read_only": d.read_only, "unsaved": d.dirty(), "last_save_failed": d.failed });
            (d.edit.text.clone(), Some(d.path.clone()), Some(info))
        }
    };
    let mut env = Env::new(path, daw_host::js_roots());
    let analysis = Analysis::with_env(&text, &mut env);
    let lines = Lines::new(&text);
    let place = |at: usize| {
        let line = lines.line(at);
        json!({ "line": line + 1, "column": text[lines.start(line)..at.min(text.len())].chars().count() + 1 })
    };
    let problems: Vec<Value> = analysis
        .diagnostics
        .iter()
        .map(|d| json!({ "severity": if d.severity == Severity::Error { "error" } else { "warning" }, "message": d.message, "start": d.start, "end": d.end, "at": place(d.start), "text": text.get(d.start..d.end).unwrap_or("") }))
        .collect();
    let mut out = json!({ "errors": analysis.errors().count(), "problems": problems });
    if let Some(info) = editor {
        out["editor"] = info;
    }
    if let Some(at) = a.at {
        let at = at.min(text.len());
        if !text.is_char_boundary(at) {
            return Err(format!("byte {at} is inside a character"));
        }
        let c = analysis.complete(&text, at);
        let items: Vec<Value> = c.items.iter().take(a.limit.unwrap_or(30)).map(|i| json!({ "label": i.label, "kind": format!("{:?}", i.kind), "detail": i.detail, "insert": i.insert })).collect();
        out["completions"] = json!({ "replace_from": c.start, "total": c.items.len(), "items": items });
        out["hover"] = analysis.hover(&text, at).map_or(Value::Null, |h| json!({ "start": h.start, "end": h.end, "text": h.text }));
        out["signature"] = analysis.signature_at(&text, at).map_or(Value::Null, |(sig, arg)| json!({ "label": sig, "argument": arg }));
        out["definition"] = analysis.definition(at).map_or(Value::Null, |t| json!({ "path": t.path, "start": t.start, "end": t.end }));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::menus::{self, Cmd};

    #[test]
    fn reads_problems_completions_and_drives_the_editor() {
        let mut s = State::new();
        let mut cx = Ctx { tx: None, quit: false };
        let text = "desc:x\n@init\nfunction db(v) (10 ^ (v / 20));\n@sample\nspl0 *= db(1) + sinn(2);\nspl0 = d";
        let at = text.len();
        let r = super::super::call(&mut s, "jsfx", json!({ "text": text, "at": at }), &mut cx).unwrap().unwrap();
        assert_eq!(r["errors"], 1, "{r}");
        assert_eq!(r["problems"][0]["message"], "unknown function sinn()");
        assert_eq!(r["problems"][0]["at"], json!({ "line": 5, "column": 17 }));
        assert_eq!(r["completions"]["items"][0]["label"], "db");
        assert_eq!(r["completions"]["replace_from"], at - 1);

        let dir = std::env::temp_dir().join(format!("daw-ui-jsfx-tool-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsfx");
        std::fs::write(&path, "desc:t\n@sample\nspl0 = 0;\n").unwrap();
        let r = super::super::call(&mut s, "jsfx", json!({ "open": path, "replace": "desc:t\n@sample\nspl0 = q;\n" }), &mut cx).unwrap().unwrap();
        assert_eq!(r["editor"]["unsaved"], true, "{r}");
        assert_eq!(r["problems"][0]["message"], "q is read but never set");
        assert_eq!(Cmd::parse("js-save"), Some(Cmd::JsSave));
        menus::run(&mut s, Cmd::JsSave);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "desc:t\n@sample\nspl0 = q;\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
