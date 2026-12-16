//! The app's own MCP server. `daw mcp` speaks MCP over stdin and stdout through the open
//! window, so its changes show live. It runs headless, with the same state, engine and tools,
//! only when asked.

mod link;
mod rpc;
mod tools;

use crate::app::State;
pub use link::Inbox;
pub use tools::Ctx;
pub(crate) use tools::run_command;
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

/// `daw mcp`. Each call goes to the open window, found afresh when there isn't one yet, so
/// changes show live. With no window the tools say so, and nothing runs headless unless asked:
/// by `--headless`, or the headless tool, when explicitly requested.
pub fn serve(project: Option<PathBuf>, headless: bool) -> ExitCode {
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
    let wake: rune_ui::Waker = std::sync::Arc::new(move || drop(tx.send(Msg::Wake)));
    let mut route = Route { live: None, window: None, project, wake };
    if headless {
        route.start_headless();
    }
    let start = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Msg::Line(line)) if !line.trim().is_empty() => {
                let (answer, quit) = route.answer(&line);
                if let Some(text) = answer
                    && writeln!(out, "{text}").and_then(|_| out.flush()).is_err()
                {
                    break;
                }
                if quit {
                    break;
                }
            }
            Ok(Msg::End) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
        if let Some(s) = route.live.as_mut() {
            crate::app::tick(s, start.elapsed().as_secs_f64());
        }
    }
    if let Some(s) = route.live.as_mut() {
        s.capture_plugins();
    }
    ExitCode::SUCCESS
}

enum Msg {
    Line(String),
    Wake,
    End,
}

struct Route {
    /// The app running headless, once asked for.
    live: Option<State>,
    window: Option<link::Window>,
    /// The project to open when headless starts.
    project: Option<PathBuf>,
    wake: rune_ui::Waker,
}

impl Route {
    fn start_headless(&mut self) -> &mut State {
        log::info!("running headless");
        let mut s = State::new();
        crate::app::boot(&mut s, self.wake.clone());
        if let Some(p) = self.project.take()
            && let Err(e) = s.try_open(&p)
        {
            log::error!("{e}");
        }
        self.live.insert(s)
    }

    /// Answer a line, and whether to stop.
    fn answer(&mut self, line: &str) -> (Option<String>, bool) {
        if self.live.is_some() {
            return self.headless(line);
        }
        if self.window.is_none() {
            self.window = link::Window::attach();
            if self.window.is_some() {
                log::info!("driving the open window");
            }
        }
        let answered = serde_json::from_str::<serde_json::Value>(line).map_or(true, |m| m.get("id").is_some());
        if let Some(w) = self.window.as_mut() {
            match w.send(line, answered) {
                Ok(answer) => return (answer, false),
                Err(_) => {
                    log::info!("the window closed");
                    self.window = None;
                }
            }
        }
        if asks_for_headless(line) {
            self.start_headless();
            return self.headless(line);
        }
        (rpc::idle(line), false)
    }

    fn headless(&mut self, line: &str) -> (Option<String>, bool) {
        let Some(s) = self.live.as_mut() else { return (None, false) };
        let mut cx = Ctx { tx: None, quit: false };
        let answer = rpc::handle(s, line, &mut cx);
        (answer, cx.quit)
    }
}

fn asks_for_headless(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line).is_ok_and(|m| m["method"] == "tools/call" && m["params"]["name"] == "headless")
}

/// Keep stdout for the protocol alone (MCP or LSP): anything else printing to it, such as a plugin, goes to stderr.
#[cfg(windows)]
pub(crate) fn protocol_out() -> std::fs::File {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
        std::fs::File::from_raw_handle(out as RawHandle)
    }
}

#[cfg(unix)]
pub(crate) fn protocol_out() -> std::fs::File {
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
    fn video_renders_take_their_size_and_rate_over_mcp_and_the_project_video_settings_are_an_edit() {
        let dir = daw_core::scratch::path("daw-mcp-video");
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("still.bmp");
        crate::demo::bmp(&image, 96, 72, |_, _| [20, 200, 40]).unwrap();
        let mut s = State::new();
        s.add_media(std::slice::from_ref(&image), None, 0.0);
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Small"), "format": "mkv", "tail": 0.0, "video": { "width": 64, "height": 0, "fps": 12.5, "keep_aspect": false }, "wait": true }));
        assert!(!err, "{text}");
        let f = daw_media::Frames::open(&dir.join("Small.mkv")).unwrap();
        assert_eq!((f.info.width, f.info.height, f.info.fps), (64, 36, daw_media::video::Rational(25, 2)), "a 0 height comes from the width at 16:9");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Timeline"), "format": "mp4", "tail": 0.0, "video": { "fps": 10.0 }, "video_from": "timeline", "wait": true }));
        assert!(!err, "{text}");
        let f = daw_media::Frames::open(&dir.join("Timeline.mp4")).unwrap();
        assert_eq!((f.info.width, f.info.height, f.info.fps), (96, 72, daw_media::video::Rational(10, 1)), "the image's size, the frame rate as asked");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Cut"), "format": "mov", "tail": 0.0, "video": { "width": 64, "height": 48, "fps": 10.0, "codec": "pro_res" }, "wait": true }));
        assert!(!err, "{text}");
        assert_eq!(daw_media::Frames::open(&dir.join("Cut.mov")).unwrap().info.width, 64, "ProRes in a MOV");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Wrong"), "format": "mp4", "tail": 0.0, "video": { "codec": "ffv1" }, "wait": true }));
        assert!(err && text.contains("FFV1"), "{text}");
        let (err, text) = call(&mut s, "edit", json!({ "edit": { "ProjectVideo": { "video": { "size": [1280, 720], "resize_output": true } } } }));
        assert!(!err, "{text}");
        assert_eq!(s.project.video, daw_core::video::ProjectVideo { size: Some((1280, 720)), resize_output: true, ..Default::default() });
        assert!(call(&mut s, "edit", json!({ "edit": { "ProjectVideo": { "video": { "size": [0, 720] } } } })).0, "a side of 0 is refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_script_tool_runs_source_or_a_file_as_one_undo_step() {
        let mut s = State::new();
        let (err, text) = call(&mut s, "script", json!({ "source": "add_track(\"Lead\"); add_track(args().second); run(\"add-track\"); notice(\"three\"); tracks().len()", "args": { "second": "Pad" } }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((v["value"].clone(), v["edits"].clone(), v["notices"].clone(), v["commands"].clone()), (json!(2), json!(2), json!(["three"]), json!(["add-track"])));
        assert_eq!(s.project.tracks.len(), 3, "the command runs once the script ends");
        assert!(!call(&mut s, "undo", json!({})).0);
        assert!(!call(&mut s, "undo", json!({})).0);
        assert!(s.project.tracks.is_empty(), "the script's edits undo as one step");
        let dir = daw_core::scratch::path("daw-mcp-script");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("count.rhai");
        std::fs::write(&file, "fn count(a) { a.n * 2 }").unwrap();
        let (err, text) = call(&mut s, "script", json!({ "file": file, "call": "count", "args": { "n": 21 } }));
        assert!(!err, "{text}");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["value"], 42);
        let (err, text) = call(&mut s, "script", json!({ "source": "run(\"actions\");" }));
        assert!(err && text.contains("needs the window"), "{text}");
        assert!(call(&mut s, "script", json!({})).0, "a file or source is needed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn items_picked_over_mcp_glue_with_a_command() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let a = s.project.tracks[0].id;
        let note = daw_core::Note { start: 0.0, length: 0.5, pitch: 60, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 };
        for (k, at) in [0.0, 1.0].into_iter().enumerate() {
            let item = daw_core::Item::midi(at, 1.0, vec![note]);
            assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a.0, "index": k, "item": item } } })).0);
        }
        let ids: Vec<u64> = s.project.tracks[0].items.iter().map(|i| i.id.0).collect();
        assert!(call(&mut s, "view", json!({ "select_items": [ids[0], 999_999] })).0, "an unknown item is an error");
        assert!(!call(&mut s, "view", json!({ "select_items": ids })).0);
        let (err, text) = call(&mut s, "command", json!({ "id": "item-glue" }));
        assert!(!err, "{text}");
        let items = &s.project.tracks[0].items;
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].position, items[0].length, items[0].notes().map(<[_]>::len)), (0.0, 2.0, Some(2)));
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
        for variant in ["InsertTrack", "SetFx", "Tempo", "SetTempo", "SetAutomation", "ShowAutomation", "InsertMarker", "Batch", "NoteExpression", "release_velocity"] {
            assert!(edit.contains(variant), "the edit schema lacks {variant}");
        }
    }

    #[test]
    fn the_midi_learn_tool_maps_effect_and_instrument_parameters() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id;
        s.add_instrument(id, "Synthesizer");
        s.add_fx(Some(id), "Compressor");
        let (err, text) = call(&mut s, "midi_learn", json!({ "action": "set", "track": id.0, "slot": 1, "param": "threshold", "control": { "cc": { "channel": 0, "number": 74 } }, "min": 0.2 }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "midi_learn", json!({ "action": "set", "track": id.0, "slot": 0, "param": 0, "control": { "pitch_bend": { "channel": 1 } }, "invert": true }));
        assert!(!err, "{text}");
        let listed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(listed["mappings"].as_array().unwrap().len(), 2, "{text}");
        assert_eq!(listed["mappings"][0]["param_name"], "Threshold");
        assert_eq!(listed["mappings"][0]["min"], 0.2f32 as f64);
        assert!(s.midi_messages([[0xE1, 0, 0]], 0.0), "pitch bend moves the synthesizer");
        assert!(s.midi_messages([[0xB0, 74, 127]], 0.0), "the controller moves the compressor");
        let (err, _) = call(&mut s, "midi_learn", json!({ "action": "remove", "track": id.0, "slot": 1, "param": "Threshold" }));
        assert!(!err);
        assert_eq!(s.project.midi_maps.len(), 1);
        assert!(call(&mut s, "midi_learn", json!({ "action": "set", "track": id.0, "slot": 1, "param": "Nope", "control": { "pressure": { "channel": 0 } } })).0);
        assert!(!call(&mut s, "midi_learn", json!({ "action": "learn", "track": id.0, "slot": 1, "param": 1 })).0);
        assert!(s.midi.learning.is_some());
    }

    #[test]
    fn the_wavetable_tool_draws_a_table_the_oscillator_plays() {
        let mut s = State::new();
        let dir = daw_core::scratch::path("daw-wt");
        std::fs::create_dir_all(&dir).unwrap();
        s.path = Some(dir.join("song.daw"));
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id;
        s.add_instrument(id, "Synthesizer");
        let steps = json!([
            { "do": "formula", "text": "sin(pi*x*(1+z*3))" },
            { "do": "menu", "menu": "all", "item": "normalize" },
            { "do": "menu", "menu": "frames", "item": "reduce" },
            { "do": "export", "path": dir.join("out.wav").display().to_string() },
        ]);
        let (err, text) = call(&mut s, "synth_wavetable", json!({ "track": id.0, "osc": 1, "steps": steps }));
        assert!(err && text.contains("no oscillator in slot 1"), "only Osc A is there yet: {text}");
        let (err, text) = call(&mut s, "synth_osc", json!({ "track": id.0, "action": "add" }));
        assert!(!err && text.contains("\"made\": 1"), "{text}");
        let (err, text) = call(&mut s, "synth_wavetable", json!({ "track": id.0, "osc": 1, "steps": steps }));
        assert!(!err, "{text}");
        assert!(text.contains("\"frames\": 32"), "{text}");
        let syn = s.synthesizer(crate::views::instrument::Inst { track: id, slot: 0 }).unwrap();
        assert_eq!(syn.oscs[1].cycle, Some(2048));
        let file = syn.oscs.audio[1].clone().unwrap();
        assert!(file.starts_with(dir.join("Wavetables")) && file.exists());
        assert_eq!(std::fs::metadata(dir.join("out.wav")).unwrap().len(), std::fs::metadata(&file).unwrap().len());
        assert!(s.wt_editor.is_none());

        let (err, text) = call(&mut s, "synth_wavetable", json!({ "track": id.0, "osc": 1, "steps": [{ "do": "menu", "menu": "all", "item": "nope" }] }));
        assert!(err && text.contains("s-peak"), "{text}");
        let (err, text) = call(&mut s, "synth_wavetable", json!({ "track": id.0, "osc": 0, "steps": [{ "do": "formula", "text": "sin(" }] }));
        assert!(err && text.starts_with("step 0"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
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
        let (err, text) = call(&mut s, "search", json!({ "query": "comp" }));
        assert!(!err && text.contains("\"kind\": \"Compressor\""), "{text}");
        assert!(!call(&mut s, "view", json!({ "browser_search": "snare" })).0);
        assert_eq!(s.browser.search.text, "snare");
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
    fn a_js_effect_is_added_by_its_name_or_path() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        s.catalog.plugins.push(daw_engine::daw_host::PluginInfo { format: daw_core::PluginFormat::Js, id: "utility/volume".into(), name: "Utility: Volume".into(), vendor: String::new(), version: String::new(), path: "volume".into(), instrument: false });
        let (err, text) = call(&mut s, "add_effect", json!({ "track": id, "plugin": { "format": "Js", "id": "utility: volume" } }));
        assert!(!err, "{text}");
        assert!(!call(&mut s, "add_effect", json!({ "track": id, "plugin": { "format": "Js", "id": "Utility/Volume" } })).0);
        assert!(call(&mut s, "add_effect", json!({ "track": id, "plugin": { "format": "Js", "id": "nope" } })).0);
        let fx = &s.project.tracks[0].fx;
        assert_eq!(fx.len(), 2);
        assert_eq!((fx[0].format, fx[0].plugin.as_ref().unwrap().id.as_str()), (daw_core::PluginFormat::Js, "utility/volume"));
    }

    #[test]
    fn built_in_effect_parameters_are_read_and_set_by_name_and_undo() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        assert!(!call(&mut s, "add_effect", json!({ "track": id, "kind": "Compressor" })).0);
        let (err, text) = call(&mut s, "plugin_params", json!({ "track": id, "slot": 0, "set": [{ "param": "ratio", "value": 6.0 }, { "param": 0, "value": -30.0 }] }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["params"][1]["value"], 6.0);
        assert_eq!(v["params"][0]["value"], -30.0);
        let Some(daw_core::Builtin::Compressor(c)) = s.project.tracks[0].fx[0].builtin else { panic!("a compressor") };
        assert_eq!((c.ratio, c.threshold_db), (6.0, -30.0));
        assert!(call(&mut s, "plugin_params", json!({ "track": id, "slot": 0, "set": [{ "param": "nope", "value": 1.0 }] })).0);
        assert_eq!(s.history.undo_label(), Some("Set parameters"));
        let (err, text) = call(&mut s, "undo", json!({}));
        assert!(!err, "{text}");
        let Some(daw_core::Builtin::Compressor(c)) = s.project.tracks[0].fx[0].builtin else { panic!("a compressor") };
        assert_ne!((c.ratio, c.threshold_db), (6.0, -30.0), "one undo puts both back");
        assert!(!call(&mut s, "add_effect", json!({ "track": id, "kind": "Phaser" })).0);
        let (err, text) = call(&mut s, "plugin_params", json!({ "track": id, "slot": 1, "set": [{ "param": "freq", "text": "A4" }, { "param": "mix", "text": "25%" }] }));
        assert!(!err, "{text}");
        let Some(daw_core::Builtin::Phaser(p)) = s.project.tracks[0].fx[1].builtin else { panic!("a phaser") };
        assert_eq!((p.freq, p.mix), (440.0, 0.25), "a typed value reads as the dial reads it");
        assert!(call(&mut s, "plugin_params", json!({ "track": id, "slot": 1, "set": [{ "param": "freq", "text": "loud" }] })).0);
    }

    #[test]
    fn each_display_takes_its_range_to_the_nearest_it_offers() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        for kind in ["Filter", "EQ", "Multiband", "Compressor"] {
            assert!(!call(&mut s, "add_effect", json!({ "track": id, "kind": kind })).0, "{kind}");
        }
        let range = |s: &mut State, slot: usize, r: f32| {
            let (err, text) = call(s, "fx_display", json!({ "track": id, "slot": slot, "range_db": r, "zoom": [100.0, 2000.0] }));
            assert!(!err, "{text}");
            serde_json::from_str::<Value>(&text).unwrap()["range_db"].as_f64().unwrap()
        };
        assert_eq!(range(&mut s, 0, 40.0), 36.0);
        assert_eq!(s.fx_ui.filter_range, 36.0);
        assert_eq!(range(&mut s, 1, 20.0), 18.0);
        assert_eq!(range(&mut s, 2, 40.0), 30.0);
        assert!(call(&mut s, "fx_display", json!({ "track": id, "slot": 3, "range_db": 12.0 })).0, "a compressor has no display range");
        let filter = s.project.tracks[0].fx[0].id;
        assert!(!s.fx_ui.fx_view.view(Some(s.project.tracks[0].id), filter).is_full(), "the filter zooms");
    }

    #[test]
    fn the_video_panel_opens_from_the_menu_and_the_view_tool() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "dock-video" })).0);
        assert_eq!(s.dock, crate::app::Dock::Video);
        assert!(s.video_shown());
        assert!(!call(&mut s, "command", json!({ "id": "dock-mixer" })).0);
        let (err, text) = call(&mut s, "view", json!({ "dock": "Video" }));
        assert!(!err, "{text}");
        assert_eq!(s.dock, crate::app::Dock::Video);
    }

    #[test]
    fn with_no_window_the_tools_say_so_and_the_protocol_still_answers() {
        let list: Value = serde_json::from_str(&rpc::idle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string()).unwrap()).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "headless"));
        let r: Value = serde_json::from_str(&rpc::idle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "get_state" } }).to_string()).unwrap()).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], rpc::NO_WINDOW);
        assert!(rpc::idle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string()).is_none());
        assert!(super::asks_for_headless(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "headless" } }).to_string()));
        let mut s = State::new();
        let (err, text) = call(&mut s, "headless", json!({}));
        assert!(!err, "{text}");
    }

    #[test]
    fn tempo_maps_and_automation_are_driven_and_reported() {
        let mut s = State::new();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        let tempo = json!({ "bpm": 100.0, "num": 4, "den": 4, "shape": "linear", "changes": [{ "at": 8.0, "value": 140.0 }], "signatures": [{ "at": 8.0, "num": 7, "den": 8 }] });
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
        assert!(!call(&mut s, "command", json!({ "id": "toggle-master-mixer" })).0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "MasterShowInArrange": { "on": false } } })).0);
        let (_, state) = call(&mut s, "get_state", json!({}));
        let state: Value = serde_json::from_str(&state).unwrap();
        assert_eq!(state["tempo"]["map"]["changes"][0]["value"], 140.0);
        assert_eq!(state["tempo"]["map"]["signatures"][0]["num"], 7);
        assert_eq!(state["tempo"]["shown"], true);
        assert_eq!((&state["master"]["row_shown"], &state["master"]["strip_shown"]), (&json!(false), &json!(false)));
        assert_eq!(state["snap"]["grid"], "1/8T");
        let lanes = &state["tracks"][0]["automation"];
        assert_eq!(lanes[0]["name"], "Volume");
        assert_eq!(lanes[1]["name"], "Compressor: Threshold");
        assert_eq!(lanes[1]["target"]["fx"], fx);
        assert_eq!(state["tracks"][0]["fx"][0]["id"], fx);
    }

    #[test]
    fn missing_media_can_be_skipped_rescanned_and_located() {
        let root = daw_core::scratch::path("daw-mcp-missing");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("Song.daw");
        let mut p = daw_core::Project::default();
        let mut t = p.new_track();
        let original = root.join("lost.wav");
        t.items.push(daw_core::Item::audio(&original, 0.0, 1.0));
        p.tracks.push(t);
        daw_core::file::save(&p, &file).unwrap();
        let mut s = State::new();
        assert!(!call(&mut s, "file", json!({"action":"open","path":file})).0);
        assert_eq!(s.missing.as_ref().unwrap().paths[0], original);
        assert!(!call(&mut s, "file", json!({"action":"skip"})).0);
        assert!(s.missing.is_none() && !s.history.dirty());
        assert!(!call(&mut s, "file", json!({"action":"missing"})).0);
        let new = root.join("renamed.wav");
        std::fs::write(&new, b"RIFF").unwrap();
        assert!(!call(&mut s, "file", json!({"action":"locate","path":new})).0);
        assert!(s.missing.is_none() && s.history.dirty());
        assert_eq!(s.project.media().next().unwrap(), new);
        drop(s);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_as_gathers_the_media_into_a_folder_of_its_own() {
        let root = daw_core::scratch::path("daw-mcp-save-as");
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
    fn hits_become_stretch_markers_that_quantize_and_render_stretched() {
        let dir = daw_core::scratch::path("daw-mcp-stretch");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("hits.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let n = rate as usize * 2;
        let mut data = vec![0.0f32; n * 2];
        for hit in [0.27, 0.74, 1.26] {
            let start = (hit * rate as f64) as usize;
            for i in 0..2400 {
                let v = (i as f32 * 0.4).sin() * 0.8 * (-(i as f32) / 600.0).exp();
                data[(start + i) * 2] = v;
                data[(start + i) * 2 + 1] = v;
            }
        }
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        let item = daw_core::Item::audio(&wav, 0.0, 2.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": id, "index": 0, "item": item } } })).0);
        let wait = |s: &mut State, done: &dyn Fn(&State) -> bool| {
            let start = std::time::Instant::now();
            while !done(s) {
                assert!(start.elapsed().as_secs() < 20, "timed out");
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.media_poll();
            }
        };
        wait(&mut s, &|s| s.media.get(&wav).is_some());
        let (err, text) = call(&mut s, "transients", json!({ "track": id, "item": 0 }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        let hits: Vec<f64> = v["transients"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap()).collect();
        assert_eq!(hits.len(), 3, "{hits:?}");
        assert_eq!(s.project.tracks[0].items[0].stretch.len(), 5, "the hits and the item's ends");
        s.item = Some(crate::media::ItemRef { track: s.project.tracks[0].id, index: 0 });
        s.lives.lane_width.set(4000.0);
        s.bars = 2.0;
        s.grid = crate::grid::Grid::parse("1/16").unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "stretch-quantize" })).0);
        let item = s.project.tracks[0].items[0].clone();
        let on_grid = |t: f64| (crate::views::arrange::grid_snap(&s, t) - t).abs() < 1e-9;
        assert!(item.stretch[1..4].iter().all(|m| on_grid(item.take_to_time(m.pos))), "{:?}", item.stretch);
        let heard = daw_engine::render_range(&s.project, rate, &s.catalog, |p| s.media.get(p), (0.0, 2.5), 0.0, |_| {});
        let first = item.stretch[1];
        let loud = heard.as_chunks::<2>().0.iter().position(|f| f[0].abs() > 0.3).unwrap() as f64 / rate as f64;
        assert!((loud - item.take_to_time(first.pos)).abs() < 0.01, "first hit plays at {loud}, pinned at {}", first.pos);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_settings_drive_tab_and_dynamic_split() {
        let dir = daw_core::scratch::path("daw-mcp-dynsplit");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("hits.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let mut data = vec![0.0f32; rate as usize * 4];
        for (hit, amp) in [(0.3, 0.8), (0.8, 0.8), (1.3, 0.05)] {
            let start = (hit * rate as f64) as usize;
            for i in 0..12000 {
                let v = (i as f32 * 0.4).sin() * amp * (-(i as f32) / 900.0).exp();
                data[(start + i) * 2] = v;
                data[(start + i) * 2 + 1] = v;
            }
        }
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let id = s.project.tracks[0].id.0;
        let item = daw_core::Item::audio(&wav, 0.0, 2.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": id, "index": 0, "item": item } } })).0);
        let start = std::time::Instant::now();
        while s.media.get(&wav).is_none() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
        }

        let (err, text) = call(&mut s, "transient_settings", json!({ "threshold_db": -12.0, "material": "drums" }));
        assert!(!err, "{text}");
        assert_eq!(s.settings.transients.material, daw_core::settings::Material::Drums);
        let (err, text) = call(&mut s, "transients", json!({ "track": id, "item": 0, "find_only": true }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["detector"], "drums");
        assert_eq!(v["transients"].as_array().unwrap().len(), 2, "the quiet hit is under the threshold: {text}");
        assert!(s.project.tracks[0].items[0].stretch.is_empty(), "find_only leaves the markers");
        let (_, text) = call(&mut s, "transients", json!({ "track": id, "item": 0, "find_only": true, "threshold_db": -60.0 }));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["transients"].as_array().unwrap().len(), 3, "an override takes the quiet hit too: {text}");

        assert!(!call(&mut s, "transient_settings", json!({ "reset": true, "threshold_db": -60.0 })).0);
        s.item = Some(crate::media::ItemRef { track: s.project.tracks[0].id, index: 0 });
        s.cursor = 0.0;
        assert!(!call(&mut s, "command", json!({ "id": "transient-next" })).0);
        assert!((s.cursor - 0.3).abs() < 0.005, "Tab goes to the first hit, not {}", s.cursor);
        assert!(!call(&mut s, "command", json!({ "id": "transient-next" })).0);
        assert!((s.cursor - 0.8).abs() < 0.005, "and the next, not {}", s.cursor);
        assert!(!call(&mut s, "command", json!({ "id": "transient-prev" })).0);
        assert!((s.cursor - 0.3).abs() < 0.005, "Shift+Tab goes back, not {}", s.cursor);

        let (err, text) = call(&mut s, "dynamic_split", json!({ "track": id, "item": 0 }));
        assert!(!err, "{text}");
        let starts: Vec<f64> = s.project.tracks[0].items.iter().map(|i| i.position).collect();
        assert_eq!(starts.len(), 4, "{starts:?}");
        assert!(starts[1..].iter().zip([0.3, 0.8, 1.3]).all(|(a, b)| (a - b).abs() < 0.005), "{starts:?}");
        assert!(!call(&mut s, "command", json!({ "id": "undo" })).0);
        assert_eq!(s.project.tracks[0].items.len(), 1, "one undo step");

        let settings = json!({ "at_transients": false, "remove_silence": true, "gate_threshold_db": -20.0, "min_silence_ms": 50.0 });
        let (err, text) = call(&mut s, "dynamic_split", json!({ "track": id, "item": 0, "settings": settings }));
        assert!(!err, "{text}");
        let kept: Vec<(f64, f64)> = s.project.tracks[0].items.iter().map(|i| (i.position, i.end())).collect();
        assert_eq!(kept.len(), 2, "the gate keeps the two loud hits and drops the rest: {kept:?}");
        assert!(kept.iter().zip([0.3, 0.8]).all(|((a, b), hit)| a <= &hit && hit - a < 0.01 && b - hit > 0.03 && b - hit < 0.3), "{kept:?}");
        assert!(s.settings.dynamic_split.remove_silence, "the settings given are kept");

        assert!(!call(&mut s, "command", json!({ "id": "undo" })).0);
        let (err, text) = call(&mut s, "dynamic_split", json!({ "track": id, "item": 0, "settings": { "chromatic_midi": true, "slice_sampler": true } }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["sampler"], true, "{text}");
        assert_eq!(s.project.tracks.len(), 2);
        let slices = &s.project.tracks[1];
        assert_eq!((slices.name.as_str(), s.project.tracks[0].items.len()), ("Slices", 4));
        let notes = slices.items[0].notes().unwrap();
        assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [36, 37, 38, 39], "up the chromatic scale from C1");
        let at = |k: usize| slices.items[0].note_secs(&s.project.tempo, notes[k].start);
        assert!((at(1) - 0.3).abs() < 0.005 && (at(2) - 0.8).abs() < 0.005, "{} {}", at(1), at(2));
        assert!(notes[0].velocity < notes[3].velocity && notes[3].velocity < notes[1].velocity, "velocity follows each slice's peak: {notes:?}");
        let Some(daw_core::instrument::Instrument::Synthesizer(synth)) = &slices.fx[0].instrument else { panic!("a sampler on the slices track") };
        assert_eq!((synth.oscs.audio[0].as_deref(), synth.oscs.slices[0].len()), (Some(wav.as_path()), 4));
        assert!(!call(&mut s, "edit", json!({ "edit": { "Mute": { "id": id, "on": true } } })).0);
        let heard = daw_engine::render_range(&s.project, rate, &s.catalog, |p| s.media.get(p), (0.0, 1.0), 0.0, |_| {});
        let loud = heard.as_chunks::<2>().0.iter().position(|f| f[0].abs() > 0.05).map(|i| i as f64 / rate as f64);
        assert!(loud.is_some_and(|t| (t - 0.3).abs() < 0.02), "the second note plays the first hit's slice: {loud:?}");
        for _ in 0..2 {
            assert!(!call(&mut s, "command", json!({ "id": "undo" })).0);
        }
        assert_eq!((s.project.tracks.len(), s.project.tracks[0].items.len()), (1, 1), "the split and the slices track are one undo step");

        s.item = Some(crate::media::ItemRef { track: s.project.tracks[0].id, index: 0 });
        s.set_dynamic_split(daw_core::settings::DynamicSplit::default());
        s.split_dialog = true;
        assert!(s.split_preview_tick());
        let item_id = s.project.tracks[0].items[0].id;
        assert_eq!(s.split_preview(item_id).map(|(at, _)| at.len()), Some(3), "the dialog shows where it would cut");
        assert!(!s.split_preview_tick(), "and works it out again only when something changes");
        s.split_dialog = false;
        assert!(s.split_preview_tick() && s.split_preview(item_id).is_none());

        let (err, text) = call(&mut s, "dynamic_split", json!({ "track": id, "item": 0, "settings": { "action": "transient_guides" } }));
        assert!(!err, "{text}");
        let item = &s.project.tracks[0].items[0];
        assert_eq!((s.project.tracks[0].items.len(), item.takes[0].guides.len()), (1, 3), "guides leave the item whole");
        assert!(!call(&mut s, "command", json!({ "id": "stretch-clear-guides" })).0);
        assert!(s.project.tracks[0].items[0].takes[0].guides.is_empty());
        assert!(!call(&mut s, "command", json!({ "id": "stretch-guides" })).0);
        assert_eq!(s.project.tracks[0].items[0].takes[0].guides.len(), 3, "Calculate transient guides");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recorder_file_explodes_and_its_stems_share_one_file() {
        let dir = daw_core::scratch::path("daw-mcp-explode");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("poly.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let levels = [0.1f32, 0.2, 0.3, 0.4];
        let data: Vec<f32> = (0..rate as usize).flat_map(|_| levels).collect();
        daw_media::write_wav_with(&wav, rate, &data, 4, daw_media::WavFormat::Float32, &[], &[]).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let a = s.project.tracks[0].id;
        let item = daw_core::Item::audio(&wav, 0.0, 1.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a.0, "index": 0, "item": item } } })).0);
        let wait = |s: &mut State, keys: &[std::path::PathBuf]| {
            let start = std::time::Instant::now();
            while keys.iter().any(|k| s.media.get(k).is_none()) {
                assert!(start.elapsed().as_secs() < 20, "timed out");
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.media_poll();
            }
        };
        wait(&mut s, std::slice::from_ref(&wav));
        s.item = Some(crate::media::ItemRef { track: a, index: 0 });
        let (err, text) = call(&mut s, "command", json!({ "id": "explode" }));
        assert!(!err, "{text}");
        let kids: Vec<_> = s.project.tracks.iter().filter(|t| t.parent == Some(a)).cloned().collect();
        assert_eq!(kids.len(), 4, "a track for each channel");
        assert!(kids.iter().all(|t| t.mono && t.items.len() == 1));
        use daw_core::ChannelMode as M;
        assert_eq!(kids.iter().map(|t| t.items[0].channels).collect::<Vec<_>>(), [M::Left, M::Right, M::Channel(2), M::Channel(3)]);
        assert!(s.project.tracks[0].items[0].muted, "the original is muted");
        let keys: Vec<_> = kids.iter().filter_map(|t| t.items[0].source_key()).map(std::borrow::Cow::into_owned).collect();
        wait(&mut s, &keys);

        let ids: Vec<u64> = kids.iter().map(|t| t.id.0).collect();
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Take"), "mix": false, "stems": ids, "stem_sound": "raw", "mono_media": true, "one_file": true, "format": "wav32", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let file = dir.join("Take - Stems.wav");
        assert_eq!(daw_media::decode(&file, rate).unwrap().source_channels, 4, "a mono channel for each mono stem");
        for (k, want) in levels.iter().enumerate() {
            let c = daw_media::decode(&daw_core::project::channel_key(&file, [k, k]), rate).unwrap();
            let got = c.frame(rate as usize / 2).unwrap()[0];
            assert!((got - want).abs() < 1e-3, "channel {k}: {got}");
        }

        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Folder"), "mix": false, "stems": [a.0], "stem_sound": "track", "mono_media": true, "format": "wav32", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let folder = daw_media::decode(&dir.join("Folder - Track 1.wav"), rate).unwrap();
        assert_eq!(folder.source_channels, 1, "a folder of mono tracks is a mono stem");
        let got = folder.frame(rate as usize / 2).unwrap()[0];
        assert!((got - 1.0).abs() < 1e-3, "the folder sums its channels in one pass: {got}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn regions_render_as_files_with_a_stem_each() {
        let dir = daw_core::scratch::path("daw-mcp-render");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let data: Vec<f32> = (0..rate as usize * 2).flat_map(|i| [(i as f32 * 0.05).sin() * 0.25; 2]).collect();
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        for _ in 0..2 {
            assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        }
        let (a, b) = (s.project.tracks[0].id.0, s.project.tracks[1].id.0);
        let item = daw_core::Item::audio(&wav, 0.0, 2.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a, "index": 0, "item": item } } })).0);
        let start = std::time::Instant::now();
        while s.media.get(&wav).is_none() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
        }
        let regions = json!([{ "name": "Intro", "start": 0.0, "end": 0.5, "color": "#3366CC" }, { "name": "Out", "start": 1.0, "end": 2.0, "color": "#3366CC" }]);
        let (err, text) = call(&mut s, "edit", json!({ "edit": { "SetRegions": { "regions": regions } } }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Song"), "bounds": { "kind": "regions" }, "stems": [b], "format": "flac16", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let names = ["Song - Intro.flac", "Song - Intro - Track 2.flac", "Song - Out.flac", "Song - Out - Track 2.flac"];
        for n in names {
            assert!(dir.join(n).exists(), "{n} in {text}");
        }
        let intro = daw_media::decode(&dir.join(names[0]), rate).unwrap();
        assert!((intro.secs() - 0.5).abs() < 0.01, "{}", intro.secs());
        assert!((0..intro.frames()).any(|f| intro.frame(f).unwrap()[0].abs() > 0.1), "the mix has the tone");
        let stem = daw_media::decode(&dir.join(names[1]), rate).unwrap();
        assert!((0..stem.frames()).all(|f| stem.frame(f).unwrap()[0].abs() < 1e-4), "the empty track's stem is silent");

        let peak = |path: &std::path::Path| {
            let c = daw_media::decode(path, rate).unwrap();
            (0..c.frames()).filter_map(|f| c.frame(f)).map(|f| f[0].abs()).fold(0.0f32, f32::max)
        };
        assert!(!call(&mut s, "edit", json!({ "edit": { "Volume": { "id": a, "db": -12.0 } } })).0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "MasterVolume": { "db": -6.0 } } })).0);
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Raw"), "mix": false, "stems": [a], "stem_sound": "raw", "format": "wav32", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Mixed"), "mix": false, "stems": [a], "format": "wav32", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let (raw, mixed) = (peak(&dir.join("Raw - Track 1.wav")), peak(&dir.join("Mixed - Track 1.wav")));
        assert!((raw - 0.25).abs() < 0.01, "a raw stem is the item as it is: {raw}");
        assert!((mixed / raw - daw_core::mix::db_to_gain(-18.0)).abs() < 0.01, "a mixed stem keeps the fader and master: {mixed}");
        assert!(!call(&mut s, "edit", json!({ "edit": { "Volume": { "id": a, "db": 0.0 } } })).0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "MasterVolume": { "db": 0.0 } } })).0);

        let wait = |s: &mut State| {
            while s.rendering.is_some() {
                if !s.render_poll() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        let spec = json!({
            "path": dir.join("$project $regionnumber $region"), "bounds": { "kind": "regions" }, "format": "wav24", "tail": 0.0,
            "rate": 44100, "mono": true, "fade_out": 0.1, "normalize": { "measure": "lufs", "target": -20.0 }, "limit": -1.0,
            "dither": true, "metadata": { "artist": "Tester" }, "cues": true, "keep_existing": true, "wait": true,
        });
        let mut dry = spec.clone();
        dry["dry_run"] = json!(true);
        let (err, text) = call(&mut s, "render", dry);
        assert!(!err, "{text}");
        let levels: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(levels["levels"].as_array().map(Vec::len), Some(2), "{text}");
        assert!((levels["levels"][1]["lufs_i"].as_f64().unwrap() + 20.0).abs() < 0.5, "{text}");
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(" 2 Out")), "a dry run writes nothing");
        let (err, text) = call(&mut s, "render", spec);
        assert!(!err, "{text}");
        wait(&mut s);
        let out = dir.join("Untitled 2 Out.wav");
        let bytes = std::fs::read(&out).unwrap_or_else(|e| panic!("{e}: {text}"));
        let u16_at = |k: usize| u16::from_le_bytes([bytes[k], bytes[k + 1]]);
        let u32_at = |k: usize| u32::from_le_bytes(bytes[k..k + 4].try_into().unwrap());
        assert_eq!((u16_at(22), u32_at(24), u16_at(34)), (1, 44_100, 24), "mono, 44.1 kHz, 24-bit");
        let data = bytes.windows(4).position(|w| w == b"data").unwrap();
        assert!((u32_at(data + 4) as i64 / 3 - 44_100).abs() < 10, "{}", u32_at(data + 4) / 3);
        assert!(bytes.windows(6).any(|w| w == b"Tester") && bytes.windows(4).any(|w| w == b"cue "), "tags and cues are written");
        let tracks = s.project.tracks.len();
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("Again"), "format": "wav16", "tail": 0.0, "add_to_project": true, "keep_existing": true, "wait": true }));
        assert!(!err, "{text}");
        wait(&mut s);
        let start = std::time::Instant::now();
        while s.project.tracks.len() == tracks {
            assert!(start.elapsed().as_secs() < 20, "the render never joined the project");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
            s.resolve_pending();
        }
        assert!(s.project.tracks.last().unwrap().items[0].position.abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn matrix_channels_trimming_and_a_second_format_shape_the_files() {
        let dir = daw_core::scratch::path("daw-mcp-shape");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let data: Vec<f32> = (0..rate as usize).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let a = s.project.tracks[0].id.0;
        let item = daw_core::Item::audio(&wav, 0.5, 1.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a, "index": 0, "item": item } } })).0);
        let start = std::time::Instant::now();
        while s.media.get(&wav).is_none() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
        }
        let regions = json!([{ "name": "Verse", "start": 0.0, "end": 2.0, "color": "#3366CC", "render": ["master", { "track": a }], "render_channels": [["master", 6], [{ "track": a }, 1]] }]);
        let (err, text) = call(&mut s, "edit", json!({ "edit": { "SetRegions": { "regions": regions } } }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "render", json!({ "path": dir.join("$region $track"), "matrix": true, "format": "wav24", "tail": 0.0, "wait": true }));
        assert!(!err, "{text}");
        let header = |name: &str| {
            let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}: {text}"));
            let u16_at = |k: usize| u16::from_le_bytes([bytes[k], bytes[k + 1]]);
            let data = bytes.windows(4).position(|w| w == b"data").unwrap();
            let len = u32::from_le_bytes(bytes[data + 4..data + 8].try_into().unwrap()) as usize;
            (u16_at(22), len / (u16_at(22) as usize * 3))
        };
        let (master, frames) = header("Verse Master.wav");
        assert_eq!(master, 6, "the master's cell forces six channels");
        assert_eq!(frames, rate as usize * 2);
        assert_eq!(header("Verse Track 1.wav").0, 1, "the track's cell forces mono");

        let (err, text) = call(&mut s, "render", json!({
            "path": dir.join("Trimmed"), "format": "wav24", "tail": 0.0, "trim_start": -60.0, "trim_end": -60.0, "pad_end": 0.25,
            "secondary": { "format": "mp3", "bitrate": 128 }, "resample": "sinc64", "speed": "limit2x", "wait": true,
        }));
        assert!(!err, "{text}");
        let (ch, frames) = header("Trimmed.wav");
        assert_eq!(ch, 2);
        let secs = frames as f64 / rate as f64;
        assert!((secs - 1.25).abs() < 0.01, "half a second of silence went from the front and a quarter was padded at the end: {secs}");
        let mp3 = daw_media::decode(&dir.join("Trimmed.mp3"), rate).unwrap_or_else(|e| panic!("{e}: {text}"));
        assert!((mp3.secs() - 1.25).abs() < 0.08, "the second file has the same sound: {}", mp3.secs());
        let peak = (0..mp3.frames()).filter_map(|f| mp3.frame(f)).map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.3, "{peak}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The render window's Pause holds a render where it is, and Stop ends it and the queue
    /// behind it without writing the file, all through commands and get_state.
    #[test]
    fn a_render_pauses_and_stops_from_its_window() {
        let dir = daw_core::scratch::path("daw-mcp-render-stop");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let data: Vec<f32> = (0..rate as usize * 30).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let a = s.project.tracks[0].id;
        let item = daw_core::Item::audio(&wav, 0.0, 30.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a.0, "index": 0, "item": item } } })).0);
        let start = std::time::Instant::now();
        while s.media.get(&wav).is_none() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
        }
        for name in ["First", "Second"] {
            assert!(!call(&mut s, "render", json!({ "path": dir.join(name), "format": "wav32", "tail": 0.0, "queue": true })).0);
        }
        assert!(!call(&mut s, "render_queue", json!({ "action": "run" })).0);
        assert!(!call(&mut s, "command", json!({ "id": "render-pause" })).0);
        let progress = |s: &mut State| serde_json::from_str::<Value>(&call(s, "get_state", json!({})).1).unwrap()["render_progress"].clone();
        std::thread::sleep(std::time::Duration::from_millis(150));
        s.render_poll();
        let held = progress(&mut s);
        assert_eq!(held["paused"], json!(true), "{held}");
        std::thread::sleep(std::time::Duration::from_millis(150));
        s.render_poll();
        assert_eq!(progress(&mut s)["done"], held["done"], "nothing moves while paused");
        assert!(s.rendering.is_some());
        assert!(!call(&mut s, "command", json!({ "id": "render-stop" })).0);
        while s.rendering.is_some() {
            assert!(start.elapsed().as_secs() < 60, "timed out");
            if !s.render_poll() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        assert_eq!(s.notice.as_deref(), Some("Render stopped"));
        assert_eq!(progress(&mut s)["stopped"], json!(true));
        assert!(!dir.join("First.wav").exists() && !dir.join("Second.wav").exists(), "nothing was written");
        assert!(!s.render_queue_running && s.render_queue.len() == 1, "the queue stopped behind it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queued_renders_keep_the_project_as_it_was_and_run_in_turn() {
        let dir = daw_core::scratch::path("daw-mcp-queue");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        let mut s = State::new();
        let rate = s.media.rate();
        let data: Vec<f32> = (0..rate as usize).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
        daw_media::write_wav(&wav, rate, &data, daw_media::WavFormat::Float32).unwrap();
        assert!(!call(&mut s, "command", json!({ "id": "add-track" })).0);
        let a = s.project.tracks[0].id;
        let item = daw_core::Item::audio(&wav, 0.0, 1.0);
        assert!(!call(&mut s, "edit", json!({ "edit": { "InsertItem": { "track": a.0, "index": 0, "item": item } } })).0);
        let start = std::time::Instant::now();
        while s.media.get(&wav).is_none() {
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.media_poll();
        }
        let render = |s: &mut State, name: &str, queue: bool| call(s, "render", json!({ "path": dir.join(name), "format": "wav32", "tail": 0.0, "queue": queue }));
        assert!(!render(&mut s, "Loud", true).0);
        s.edit("Volume", daw_core::Edit::Volume { id: a, db: -12.0 });
        assert!(!render(&mut s, "Quiet", true).0);
        let (_, text) = call(&mut s, "get_state", json!({}));
        let state: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(state["render_queue"].as_array().map(Vec::len), Some(2));
        assert!(!dir.join("Loud.wav").exists(), "queueing doesn't start anything");
        let (err, text) = call(&mut s, "render_queue", json!({ "action": "run" }));
        assert!(!err, "{text}");
        assert!(s.rendering.is_some());
        assert!(!render(&mut s, "Later", false).0, "a render asked for while busy joins the queue");
        assert_eq!(s.render_queue.len(), 2);
        let start = std::time::Instant::now();
        while s.rendering.is_some() {
            assert!(start.elapsed().as_secs() < 60, "timed out");
            if !s.render_poll() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        assert!(s.render_queue.is_empty() && !s.render_queue_running, "{:?}", s.notice);
        let peak = |name: &str| {
            let c = daw_media::decode(&dir.join(name), rate).unwrap();
            (0..c.frames()).map(|f| c.frame(f).unwrap()[0].abs()).fold(0.0f32, f32::max)
        };
        let (loud, quiet, later) = (peak("Loud.wav"), peak("Quiet.wav"), peak("Later.wav"));
        assert!(loud > 0.3, "{loud}");
        assert!((quiet / loud - daw_core::mix::db_to_gain(-12.0)).abs() < 0.02, "the second render kept the quieter track: {loud} {quiet}");
        assert!((later - quiet).abs() < 1e-3);
        let _ = std::fs::remove_dir_all(&dir);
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
    fn an_lfo_draws_in_a_cc_lane_and_the_cc_lane_commands_run() {
        let mut s = State::new();
        let (err, _) = call(&mut s, "cc_lfo", json!({}));
        assert!(err, "with no MIDI item it says so");
        s.add_track();
        s.new_midi_item();
        let (err, text) = call(&mut s, "cc_lfo", json!({ "controller": 11, "whole_item": true, "lfo": { "shape": "square", "cycles": 2 } }));
        assert!(!err, "{text}");
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((out["controller"].as_u64(), out["points"].as_u64()), (Some(11), Some(5)), "{text}");
        let item = s.item(s.item.unwrap()).unwrap();
        assert!(item.cc().iter().all(|c| c.controller == 11 && (c.value == 127 || c.value == 0)));
        s.undo();
        assert!(s.item(s.item.unwrap()).unwrap().cc().is_empty(), "one undo step");
        s.piano.lane = crate::views::piano::Lane::Cc(1);
        for id in ["cc-lfo", "cc-nudge-left", "cc-move-right", "cc-value-up", "cc-value-down"] {
            let (err, text) = call(&mut s, "command", json!({ "id": id }));
            assert!(!err, "{id}: {text}");
        }
        assert!(s.cc_lfo.is_some(), "the cc-lfo command opens the LFO window");
    }

    #[test]
    fn item_loop_defaults_change_in_parts_and_loop_menu_commands_run() {
        let mut s = State::new();
        let (err, text) = call(&mut s, "loop_defaults", json!({ "midi": false, "limit_edges": true }));
        assert!(!err, "{text}");
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((out["midi"].as_bool(), out["imported"].as_bool(), out["limit_edges"].as_bool()), (Some(false), Some(true), Some(true)));
        assert!(!s.settings.loop_defaults.midi && s.settings.limit_edges);
        let (_, text) = call(&mut s, "loop_defaults", json!({ "reset": true }));
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((out["midi"].as_bool(), out["limit_edges"].as_bool()), (Some(true), Some(false)));
        s.add_track();
        s.new_midi_item();
        let (err, text) = call(&mut s, "command", json!({ "id": "item-loop" }));
        assert!(!err, "{text}");
        assert!(!s.item(s.item.unwrap()).unwrap().looped, "Loop item source toggles a MIDI item too");
        for id in ["loop-defaults", "limit-edges", "item-loop-section"] {
            let (err, text) = call(&mut s, "command", json!({ "id": id }));
            assert!(!err, "{id}: {text}");
        }
        assert!(s.prefs.as_ref().is_some_and(|p| p.window == crate::views::prefs::Window::Preferences && p.window.pages()[p.page].name == "Project") && s.settings.limit_edges, "Item loop defaults opens Preferences at its page");
    }

    #[test]
    fn about_says_how_this_daw_was_built() {
        let mut s = State::new();
        let (err, text) = call(&mut s, "about", json!({}));
        assert!(!err, "{text}");
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(out["version"].as_str(), Some(daw_core::VERSION));
        for key in ["commit", "commit_label", "date", "profile", "rustc", "target", "os", "arch", "report"] {
            assert!(out[key].as_str().is_some_and(|v| !v.is_empty()), "{key} in {text}");
        }
        assert!(out["dirty"].is_boolean());
        let (err, text) = call(&mut s, "command", json!({ "id": "about-copy" }));
        assert!(!err, "{text}");
    }

    #[test]
    fn a_rpp_project_opens_as_a_new_project_with_no_file() {
        let dir = daw_core::scratch::path("daw-rpp");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rpp = dir.join("Night drive.rpp");
        let text = "<REAPER_PROJECT 0.1 \"7.0/win64\" 0\n  TEMPO 140 4 4\n  <TRACK\n    NAME Bass\n    <ITEM\n      POSITION 1\n      LENGTH 2\n      <SOURCE WAVE\n        FILE \"bass.wav\"\n      >\n    >\n  >\n>\n";
        std::fs::write(&rpp, text).unwrap();
        let mut s = State::new();
        let (err, out) = call(&mut s, "file", json!({ "action": "open", "path": rpp }));
        assert!(!err, "{out}");
        assert_eq!(s.path, None, "saving asks for a .daw");
        assert_eq!(s.project.name, "Night drive");
        assert_eq!(s.project.tempo.bpm, 140.0);
        assert_eq!(s.project.tracks[0].name, "Bass");
        assert_eq!(s.project.tracks[0].items[0].audio_path(), Some(dir.join("bass.wav").as_path()));
        assert!(s.settings.recent[0].ends_with("Night drive.rpp"));
        assert!(call(&mut s, "file", json!({ "action": "save" })).0, "no file to save to yet");
        assert!(call(&mut s, "file", json!({ "action": "save", "path": rpp })).0, "the .rpp is never written");
        assert_eq!(std::fs::read_to_string(&rpp).unwrap(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opened_and_saved_projects_are_kept_as_recent() {
        let dir = daw_core::scratch::path("daw-recent");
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
    fn mcp_lane_insertion_and_join_changes_are_undoable_inside_containers() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        let id = owner.unwrap().0;
        for kind in ["Gate", "EQ", "Delay"] { s.add_fx(owner, kind); }
        let (err, text) = call(&mut s, "fx_chain", json!({"track": id, "action": "move_to_container", "slots": [1, 2]}));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "fx_chain", json!({"track": id, "action": "open", "slot": 1}));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "add_effect", json!({"track": id, "kind": "Saturation", "beside": 0}));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "show", "slot": 1}));
        assert!(!err, "{text}");
        let graph: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(graph["groups"], json!([{"from": null, "to": 2, "lanes": [[0], [1]]}]));
        assert_eq!(graph["join_targets"], json!([null]));
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "gain", "from": 1, "to": 2, "gain_db": -4.0}));
        assert!(!err, "{text}");
        let before = s.project.chain_of(owner).unwrap().to_vec();
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "move_join", "slot": 1}));
        assert!(!err, "{text}");
        let graph: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(graph["slots"][1]["output_gain_db"], -4.0);
        assert_eq!(graph["groups"], json!([{"from": null, "to": null, "lanes": [[0, 2], [1]]}]));
        let top = s.project.chain_of(owner).unwrap();
        assert_eq!(top.len(), 2);
        assert!(top[1].is_container());
        assert_eq!(top[0].name, "Gate");
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "gain", "from": 1, "gain_db": -7.0}));
        assert!(!err, "{text}");
        assert_eq!(s.chain(owner)[1].out_gain_db, -7.);
        assert!(call(&mut s, "fx_graph", json!({"track": id, "action": "move_join", "slot": 1, "destination": 1})).0);
        s.undo();
        s.undo();
        assert_eq!(s.project.chain_of(owner).unwrap(), before);
    }

    #[test]
    fn mcp_placements_use_the_same_shared_split_and_mix_as_the_rack() {
        let mut s = State::new();
        for args in [
            json!({"kind": "Gate"}),
            json!({"kind": "EQ", "beside": 0}),
            json!({"kind": "Delay", "before_split": -1}),
            json!({"kind": "Limiter"}),
            json!({"kind": "Saturation", "after_mix": 3}),
        ] {
            let (err, text) = call(&mut s, "add_effect", args);
            assert!(!err, "{text}");
        }
        let (err, text) = call(&mut s, "fx_graph", json!({"action": "move", "slot": 3, "before_split": true, "from": 0}));
        assert!(!err, "{text}");
        let graph: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(graph["groups"], json!([{"from": 1, "to": 4, "lanes": [[2], [3]]}]));
        let (err, text) = call(&mut s, "fx_graph", json!({"action": "move", "slot": 1, "after_mix": true, "to": 4}));
        assert!(!err, "{text}");
        let graph: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(graph["groups"], json!([{"from": 0, "to": 3, "lanes": [[1], [2]]}]));
        assert!(call(&mut s, "add_effect", json!({"kind": "EQ", "beside": 0, "before_split": 0})).0);
        assert!(call(&mut s, "add_effect", json!({"kind": "EQ", "beside": 20})).0);
        assert!(call(&mut s, "fx_graph", json!({"action": "gain", "from": 1, "gain_db": -6.0})).0);
    }

    #[test]
    fn rerouting_an_extra_send_to_output_over_mcp_is_one_edit() {
        let mut s = State::new();
        s.add_track();
        let owner = s.selected;
        let id = owner.unwrap().0;
        for name in ["EQ", "Gate", "Saturation"] { s.add_fx(owner, name); }
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "connect", "from": 0}));
        assert!(!err, "{text}");
        let before = s.chain(owner).to_vec();
        let (err, text) = call(&mut s, "fx_graph", json!({"track": id, "action": "reroute", "from": 0, "to": 1}));
        assert!(!err, "{text}");
        assert_eq!(daw_core::flow::sources(s.chain(owner), 1).count(), 0);
        assert_eq!(daw_core::flow::outputs(s.chain(owner)), [true, false, true]);
        s.undo();
        assert_eq!(s.chain(owner), before);
    }

    #[test]
    fn an_amp_rig_is_built_wired_and_given_a_capture_over_mcp() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id.0;
        for kind in ["Amp", "Cab"] {
            let (err, text) = call(&mut s, "add_effect", json!({ "track": id, "kind": kind }));
            assert!(!err, "{text}");
        }
        let (err, text) = call(&mut s, "add_effect", json!({ "track": id, "kind": "Gate", "on_cable": [null, 0] }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "add_effect", json!({ "track": id, "kind": "Delay", "branch_from": 1 }));
        assert!(!err, "{text}");
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "show" }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["plain"], false);
        let names: Vec<&str> = v["slots"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names[..2], ["Gate", "Amp"]);
        let delay = names.iter().position(|n| *n == "Delay").unwrap();
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "gain", "from": 1, "to": delay, "gain_db": -6.0 }));
        assert!(!err && text.contains("-6"), "{text}");
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "connect", "from": delay, "to": 1 }));
        assert!(err, "a loop is refused: {text}");
        let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../daw-dsp/tests/nam/models/lstm.nam");
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "amp_model", "slot": 1, "path": model }));
        assert!(!err, "{text}");
        assert!(text.contains("\"kind\""), "answers what the model is: {text}");
        let (err, _) = call(&mut s, "fx_graph", json!({ "track": id, "action": "amp_model", "slot": 0, "path": model }));
        assert!(err, "only an amp takes a model");
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "remove", "slot": 0 }));
        assert!(!err, "{text}");
        assert!(matches!(s.chain(Some(daw_core::TrackId(id)))[0].builtin, Some(daw_core::fx::Builtin::Amp(_))), "the amp now hears the input");
    }

    #[test]
    fn pin_connectors_and_cable_channels_are_set_over_mcp() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id.0;
        for kind in ["Utility", "EQ"] {
            call(&mut s, "add_effect", json!({ "track": id, "kind": kind }));
        }
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "pins", "slot": 0, "ins": [[2], [1]] }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["slots"][0]["pins"]["ins"], json!([[2], [1]]), "{text}");
        assert_eq!(v["channels"], 2);
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "channels", "from": 0, "to": 1, "chans": [[1, 2], []] }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["slots"][1]["inputs"][0]["chans"], json!([[1, 2]]), "the cable sums both into channel 1: {text}");
        assert_eq!(v["plain"], false);
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "channels", "from": 1, "chans": [[2], [1]] }));
        assert!(!err, "{text}");
        assert!(s.chain(Some(daw_core::TrackId(id)))[1].out_chans.is_some(), "the output can be mapped too");
        let (err, _) = call(&mut s, "fx_graph", json!({ "track": id, "action": "channels", "from": 1, "to": 0, "chans": [[1]] }));
        assert!(err, "a cable that isn't there can't carry channels");
        let (err, text) = call(&mut s, "fx_graph", json!({ "track": id, "action": "pins", "slot": 0 }));
        assert!(!err, "{text}");
        assert_eq!(s.chain(Some(daw_core::TrackId(id)))[0].pins, None, "neither map clears the pin connector");
    }

    #[test]
    fn the_model_library_lists_by_gear_and_loads_over_mcp_and_gear_capture_needs_a_device() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = s.project.tracks[0].id.0;
        call(&mut s, "add_effect", json!({ "track": id, "kind": "Amp" }));
        let folder = daw_core::scratch::path("mcp-models");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Drive.nam"), crate::views::amp_model::tests::sample_model()).unwrap();
        s.settings.model_folders = vec![folder.clone()];
        let (err, text) = call(&mut s, "models", json!({ "action": "list", "query": "test drive" }));
        assert!(!err, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["groups"]["pedal"][0]["name"], "Test drive", "{text}");
        assert!(v["groups"].get("amp").is_none(), "the search leaves the rest out");
        let (err, text) = call(&mut s, "models", json!({ "action": "load", "model": "Test drive", "track": id, "slot": 0 }));
        assert!(!err, "{text}");
        assert_eq!(s.chain(Some(daw_core::TrackId(id)))[0].name, "Test drive");
        let _ = std::fs::remove_dir_all(folder);
        let (err, text) = call(&mut s, "capture_hardware", json!({ "action": "check", "output": 2, "input": 0, "track": id, "slot": 0 }));
        assert!(err && text.contains("engine"), "no device in a test to play through: {text}");
        let (err, text) = call(&mut s, "capture_hardware", json!({ "action": "status" }));
        assert!(!err && serde_json::from_str::<Value>(&text).unwrap()["running"] == false, "{text}");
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
        assert_eq!(s.settings.sizes.dock(), 9999.0, "no fixed limit: only a window that's laid out holds it back");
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
