//! The app's own MCP server. `daw mcp` speaks MCP over stdin and stdout: through the open
//! window when there is one, so its changes show live, or headless with the same state, engine
//! and tools when there isn't.

mod link;
mod rpc;
mod tools;

use crate::app::State;
pub use link::Inbox;
pub use tools::Ctx;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub(crate) use link::listen;

/// Answer any MCP requests waiting for the window. Returns whether there were any.
pub(crate) fn answer(s: &mut State, tx: &mut rune_ui::Tx) -> bool {
    let waiting = s.mcp.as_ref().map(Inbox::take).unwrap_or_default();
    if waiting.is_empty() {
        return false;
    }
    let mut cx = Ctx { tx: Some(tx), quit: false };
    for r in waiting {
        let _ = r.reply.send(rpc::handle(s, &r.line, &mut cx));
    }
    if cx.quit
        && let Some(tx) = cx.tx
    {
        s.mcp = None;
        tx.quit();
    }
    true
}

/// Answer one line of MCP without a window, as tests and the headless server do.
pub fn handle(s: &mut State, line: &str) -> Option<String> {
    rpc::handle(s, line, &mut Ctx { tx: None, quit: false })
}

/// `daw mcp`.
pub fn serve(project: Option<PathBuf>, headless: bool) -> ExitCode {
    if !headless && let Some(stream) = link::attach() {
        eprintln!("daw: driving the open window");
        link::relay(stream);
        return ExitCode::SUCCESS;
    }
    eprintln!("daw: running headless");
    run_headless(project);
    ExitCode::SUCCESS
}

enum Msg {
    Line(String),
    Wake,
    End,
}

fn run_headless(project: Option<PathBuf>) {
    let mut out = protocol_out();
    let (tx, rx) = mpsc::channel();
    let lines = tx.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines.send(Msg::Line(line)).is_err() {
                return;
            }
        }
        let _ = lines.send(Msg::End);
    });
    let mut s = State::new();
    crate::app::boot(&mut s, std::sync::Arc::new(move || drop(tx.send(Msg::Wake))));
    if let Some(p) = project
        && let Err(e) = s.try_open(&p)
    {
        eprintln!("daw: {e}");
    }
    let start = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Msg::Line(line)) if !line.trim().is_empty() => {
                let mut cx = Ctx { tx: None, quit: false };
                if let Some(text) = rpc::handle(&mut s, &line, &mut cx)
                    && writeln!(out, "{text}").and_then(|_| out.flush()).is_err()
                {
                    break;
                }
                if cx.quit {
                    break;
                }
            }
            Ok(Msg::End) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
        crate::app::tick(&mut s, start.elapsed().as_secs_f64());
    }
    s.capture_plugins();
}

/// Keep stdout for MCP alone: anything else printing to it, such as a plugin, goes to stderr.
#[cfg(windows)]
fn protocol_out() -> std::fs::File {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
        std::fs::File::from_raw_handle(out as RawHandle)
    }
}

#[cfg(unix)]
fn protocol_out() -> std::fs::File {
    use std::os::fd::FromRawFd;
    unsafe {
        let out = libc::dup(1);
        libc::dup2(2, 1);
        std::fs::File::from_raw_fd(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn ask(s: &mut State, id: u64, method: &str, params: Value) -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
        serde_json::from_str(&handle(s, &line).expect("a reply")).unwrap()
    }

    fn call(s: &mut State, name: &str, args: Value) -> (bool, String) {
        let r = ask(s, 9, "tools/call", json!({ "name": name, "arguments": args }));
        (r["result"]["isError"].as_bool().unwrap(), r["result"]["content"][0]["text"].as_str().unwrap().to_string())
    }

    #[test]
    fn every_tool_takes_an_object_and_is_named_once() {
        let mut s = State::new();
        let tools = ask(&mut s, 1, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().clone();
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for t in &tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
            assert!(!t["description"].as_str().unwrap().is_empty());
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tools.len());
        let edit = tools.iter().find(|t| t["name"] == "edit").unwrap().to_string();
        for variant in ["InsertTrack", "SetFx", "Tempo", "SetTempo", "SetAutomation", "ShowAutomation", "InsertMarker", "Batch"] {
            assert!(edit.contains(variant), "the edit schema lacks {variant}");
        }
    }

    #[test]
    fn a_session_drives_the_project() {
        let mut s = State::new();
        let init = ask(&mut s, 1, "initialize", json!({ "protocolVersion": "2025-03-26" }));
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle(&mut s, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());

        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        assert!(!call(&mut s, "edit", json!({ "edit": { "Rename": { "id": id, "name": "Keys" } } })).0);
        assert!(!call(&mut s, "edit", json!({ "label": "Quieter", "edit": { "Volume": { "id": id, "db": -12.0 } } })).0);
        assert!(!call(&mut s, "add_effect", json!({ "track": id, "kind": "EQ" })).0);
        s.browser.index = Some(std::sync::Arc::new(Vec::new()));
        let (err, text) = call(&mut s, "search", json!({ "query": "comp" }));
        assert!(!err && text.contains("\"kind\": \"Compressor\""), "{text}");
        assert!(!call(&mut s, "view", json!({ "browser_tab": "plugins", "browser_search": "eq" })).0);
        assert_eq!((s.browser.tab, s.browser.search.text.as_str()), (crate::views::browser::Tab::Plugins, "eq"));
        assert_eq!(s.project.tracks[0].name, "Keys");
        assert_eq!(s.project.tracks[0].fx.len(), 1);

        let (err, text) = call(&mut s, "undo", json!({}));
        assert!(!err && text.contains("Add EQ"));
        assert!(s.project.tracks[0].fx.is_empty());

        assert!(!call(&mut s, "transport", json!({ "action": "seek", "bar": 3 })).0);
        assert_eq!(s.cursor, s.project.tempo.bar_start(2.0));

        let (_, state) = call(&mut s, "get_state", json!({}));
        let state: Value = serde_json::from_str(&state).unwrap();
        assert_eq!(state["tracks"][0]["volume_db"], -12.0);
        assert_eq!(state["undo"], "Quieter");
        assert_eq!(state["redo"], "Add EQ");

        let mut item = daw_core::Item::audio("a.wav", 0.0, 4.0);
        item.takes.push(daw_core::Take::audio("b.wav"));
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": id, "index": 0, "item": item } } })).0);
        let (err, text) = call(&mut s, "comp", json!({ "track": id, "take": 1, "span": [1.0, 2.0] }));
        assert!(!err, "{text}");
        assert_eq!(s.project.tracks[0].items.iter().map(|i| i.active_take).collect::<Vec<_>>(), vec![0, 1, 0]);
        assert!(call(&mut s, "comp", json!({ "track": id, "take": 1, "span": [1.0, 2.0] })).0);

        assert!(call(&mut s, "edit", json!({ "edit": { "Volume": { "id": 999, "db": 0.0 } } })).0);
        assert!(call(&mut s, "add_effect", json!({ "kind": "Nope" })).0);
        assert!(call(&mut s, "command", json!({ "id": "nope" })).0);
        assert!(call(&mut s, "file", json!({ "action": "open" })).0);
        assert_eq!(ask(&mut s, 2, "tools/call", json!({ "name": "nope" }))["error"]["code"], -32602);
        assert_eq!(ask(&mut s, 3, "nope", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn tempo_maps_and_automation_are_driven_and_reported() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        let tempo = json!({ "bpm": 100.0, "num": 4, "den": 4, "shape": "linear", "changes": [{ "at": 8.0, "value": 140.0 }], "signatures": [{ "bar": 2, "num": 7, "den": 8 }] });
        let (err, text) = call(&mut s, "edit", json!({ "edit": { "SetTempo": { "tempo": tempo } } }));
        assert!(!err, "{text}");
        assert!(!call(&mut s, "add_effect", json!({ "track": id, "kind": "Compressor" })).0);
        let fx = s.project.tracks[0].fx[0].id;
        let lanes = json!([
            { "target": { "kind": "volume" }, "curve": { "points": [{ "at": 0.0, "value": -6.0 }, { "at": 2.0, "value": 0.0, "shape": "fast_end" }] } },
            { "target": { "kind": "param", "fx": fx, "param": 0 }, "curve": { "points": [{ "at": 1.0, "value": -30.0 }] } },
        ]);
        let (err, text) = call(&mut s, "edit", json!({ "edit": { "SetAutomation": { "id": id, "lanes": lanes } } }));
        assert!(!err, "{text}");
        assert!(!call(&mut s, "edit", json!({ "edit": { "ShowAutomation": { "id": id, "on": true } } })).0);
        assert!(!call(&mut s, "command", json!({ "id": "grid-8T" })).0);
        assert!(!call(&mut s, "command", json!({ "id": "toggle-tempo" })).0);
        let (_, state) = call(&mut s, "get_state", json!({}));
        let state: Value = serde_json::from_str(&state).unwrap();
        assert_eq!(state["tempo"]["map"]["changes"][0]["value"], 140.0);
        assert_eq!(state["tempo"]["map"]["signatures"][0]["num"], 7);
        assert_eq!(state["tempo"]["shown"], true);
        assert_eq!(state["snap"]["grid"], "1/8T");
        let lanes = &state["tracks"][0]["automation"];
        assert_eq!(lanes[0]["name"], "Volume");
        assert_eq!(lanes[1]["name"], "Compressor: Threshold");
        assert_eq!(lanes[1]["target"]["fx"], fx);
        assert_eq!(state["tracks"][0]["fx"][0]["id"], fx);
    }

    #[test]
    fn save_as_gathers_the_media_into_a_folder_of_its_own() {
        let root = std::env::temp_dir().join(format!("daw-mcp-save-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let wav = root.join("kick.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        let item = daw_core::Item::audio(&wav, 0.0, 1.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": id, "index": 0, "item": item } } })).0);
        let (err, text) = call(&mut s, "file", json!({ "action": "save_as", "path": root, "name": "Night", "subfolder": true, "media": "copy" }));
        assert!(!err, "{text}");
        let dir = root.join("Night");
        assert!(dir.join("Night.daw").is_file());
        assert_eq!(s.project.tracks[0].items[0].audio_path(), Some(dir.join("Audio").join("kick.wav").as_path()));
        assert!(wav.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_menu_command_can_be_listed() {
        let mut s = State::new();
        let (err, text) = call(&mut s, "command", json!({}));
        assert!(!err);
        let list: Vec<Value> = serde_json::from_str(&text).unwrap();
        assert!(list.iter().any(|c| c["id"] == "add-track" && c["menu"] == "Insert"));
    }

    #[test]
    fn the_metronome_sound_changes_in_parts_and_is_kept_for_every_project() {
        let mut s = State::new();
        let set = |s: &mut State, args: Value| {
            let (err, text) = call(s, "metronome", args);
            (err, if err { Value::Null } else { serde_json::from_str::<Value>(&text).unwrap() })
        };
        let (_, out) = set(&mut s, json!({ "volume_db": -20.0, "accent": { "pitch_hz": 2000.0 }, "wave": "Square" }));
        assert_eq!(out["volume_db"], -20.0);
        assert_eq!(out["accent"]["pitch_hz"], 2000.0);
        assert_eq!(out["beat"]["pitch_hz"], 1320.0, "what isn't given stays");
        assert_eq!(s.settings.metronome.wave, daw_core::Wave::Square);
        let missing = std::env::temp_dir().join("daw-no-such-click.wav");
        assert!(set(&mut s, json!({ "beat": { "sample": missing } })).0);
        assert!(s.settings.metronome.beat.sample.is_none());
        let (_, out) = set(&mut s, json!({ "length_ms": 9999.0 }));
        assert_eq!(out["length_ms"], 250.0, "kept in range");
        let (_, out) = set(&mut s, json!({ "reset": true }));
        assert_eq!(out["volume_db"], -9.0);
        let (err, text) = call(&mut s, "command", json!({ "id": "metronome-settings" }));
        assert!(!err, "{text}");
        assert!(s.metronome_open);
    }

    #[test]
    fn opened_and_saved_projects_are_kept_as_recent() {
        let dir = std::env::temp_dir().join(format!("daw-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = State::new();
        for name in ["a", "b", "c"] {
            let (err, text) = call(&mut s, "file", json!({ "action": "save", "path": dir.join(format!("{name}.daw")) }));
            assert!(!err, "{text}");
        }
        let (_, text) = call(&mut s, "recent", json!({}));
        let v: Value = serde_json::from_str(&text).unwrap();
        let names: Vec<String> = v["recent"].as_array().unwrap().iter().map(|r| std::path::Path::new(r["path"].as_str().unwrap()).file_stem().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["c", "b", "a"]);
        assert_eq!(v["max"], 50);
        let (err, text) = call(&mut s, "command", json!({ "id": "recent-2" }));
        assert!(!err, "{text}");
        assert!(s.path.as_ref().unwrap().ends_with("a.daw"));
        assert!(s.settings.recent[0].ends_with("a.daw"), "opening moves it to the top");
        std::fs::remove_file(dir.join("b.daw")).unwrap();
        call(&mut s, "command", json!({ "id": "recent-2" }));
        assert_eq!(s.settings.recent.len(), 2, "a project that's gone comes off the list");
        call(&mut s, "command", json!({ "id": "recent-max-0" }));
        assert!(s.settings.recent.is_empty());
        call(&mut s, "recent", json!({ "action": "set_max", "max": 50 }));
        assert_eq!(s.settings.recent_max, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panels_float_resize_and_layouts_bring_them_back() {
        let mut s = State::new();
        let (err, text) = call(&mut s, "layout", json!({ "action": "float", "panel": "mixer" }));
        assert!(!err, "{text}");
        assert!(s.is_floating(daw_core::layout::Panel::Mixer));
        assert!(!s.docked_panels().contains(&daw_core::layout::Panel::Mixer));
        assert_ne!(s.dock, daw_core::layout::Panel::Mixer, "the dock shows another panel");
        call(&mut s, "layout", json!({ "action": "resize", "browser_width": 400, "dock_height": 9999 }));
        assert_eq!(s.settings.sizes.browser(), 400.0);
        assert_eq!(s.settings.sizes.dock(s.dock), 900.0);
        let (err, text) = call(&mut s, "layout", json!({ "action": "save", "name": "Two screens" }));
        assert!(!err, "{text}");
        call(&mut s, "layout", json!({ "action": "reset" }));
        assert!(s.settings.floating.is_empty());
        assert_eq!(s.settings.sizes.browser(), daw_core::layout::BROWSER_W);
        let (_, text) = call(&mut s, "command", json!({ "id": "layout-apply-0" }));
        assert!(text.contains("Two screens"), "{text}");
        assert!(s.is_floating(daw_core::layout::Panel::Mixer));
        assert_eq!(s.settings.sizes.browser(), 400.0);
        call(&mut s, "command", json!({ "id": "float-mixer" }));
        assert!(!s.is_floating(daw_core::layout::Panel::Mixer), "the menu item docks it again");
        let (err, _) = call(&mut s, "layout", json!({ "action": "delete", "name": "two screens" }));
        assert!(!err);
        assert!(s.settings.layouts.is_empty());
    }

    #[test]
    fn the_console_reads_the_log_by_level_and_text() {
        crate::console::init();
        let mut s = State::new();
        log::warn!("console test: the knob fell off");
        log::info!("console test: all fine");
        let (err, text) = call(&mut s, "console", json!({ "level": "warn", "filter": "console test" }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        let lines: Vec<&str> = v["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
        assert_eq!(lines, ["console test: the knob fell off"]);
        let (_, text) = call(&mut s, "view", json!({ "dock": "Console" }));
        assert!(!text.is_empty());
        assert_eq!(s.dock, crate::app::Dock::Console);
    }
}
