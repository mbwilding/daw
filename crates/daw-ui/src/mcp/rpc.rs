//! MCP's JSON-RPC messages, one per line.

use super::tools::{self, Ctx};
use crate::app::State;
use serde_json::{Value, json};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "This drives the daw, a digital audio workstation, live: in its window when one is open, or headless. \
Start with get_state to see the tracks, their ids and what's selected. Change the project with edit (each call is one undo step), \
run anything in the menus with command, and use the other tools for transport, files, effects, plugins, audio import, the view and settings. \
Times are in seconds unless a field says bars; bars count from 1.";

fn reply(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

/// Answer one message, or nothing for a notification.
pub fn handle(s: &mut State, line: &str, cx: &mut Ctx) -> Option<String> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, -32700, &format!("not JSON: {e}"))),
    };
    let id = msg.get("id").cloned()?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return Some(error(id, -32600, "no method"));
    };
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
            reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "daw", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({ "tools": tools::all().iter().map(|t| t.describe()).collect::<Vec<_>>() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            match tools::call(s, name, args, cx) {
                None => error(id, -32602, &format!("no tool named {name:?}")),
                Some(Ok(v)) => reply(id, json!({ "content": [{ "type": "text", "text": text(&v) }], "isError": false })),
                Some(Err(e)) => reply(id, json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
            }
        }
        _ => error(id, -32601, &format!("no method {method:?}")),
    })
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}
