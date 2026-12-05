//! `daw lsp`: the Language Server Protocol over stdin and stdout for JS effect files, so any
//! editor with an LSP client gets the in-app editor's highlighting, problems, completion,
//! hover and go to definition. Documents are synced whole on every change.

use daw_jsfx::lang::{Analysis, Env, ItemKind, Kind, Lines, Severity, SymbolKind};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PARSE_ERROR: i64 = -32700;
const NO_METHOD: i64 = -32601;
const BAD_PARAMS: i64 = -32602;

/// The semantic token types, in [`Kind::ALL`]'s order.
const TOKEN_TYPES: [&str; 16] = ["macro", "keyword", "string", "comment", "keyword", "function", "variable", "function", "variable", "parameter", "property", "number", "string", "operator", "namespace", "macro"];
const MODIFIERS: [&str; 2] = ["defaultLibrary", "declaration"];

struct Doc {
    text: String,
    lines: Lines,
    analysis: Analysis,
    env: Env,
}

/// The server's state: the open documents and where imports are looked for.
pub struct Server {
    docs: HashMap<String, Doc>,
    roots: Vec<PathBuf>,
    shut_down: bool,
    /// Set once `exit` arrives.
    pub done: bool,
}

/// Serve over stdin and stdout until the client says `exit`.
pub fn serve() -> ExitCode {
    crate::plugins::init();
    let out = crate::mcp::protocol_out();
    let mut server = Server::new(daw_engine::daw_host::js_roots());
    match run(&mut server, std::io::stdin().lock(), out) {
        Ok(()) if server.shut_down => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// Read framed messages from `input` and write the answers to `output`.
pub fn run(server: &mut Server, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    while !server.done {
        let Some(body) = read_message(&mut input)? else { return Ok(()) };
        let replies = match serde_json::from_slice::<Value>(&body) {
            Ok(msg) => server.handle(&msg),
            Err(e) => vec![json!({ "jsonrpc": "2.0", "id": null, "error": { "code": PARSE_ERROR, "message": e.to_string() } })],
        };
        for r in replies {
            let text = r.to_string();
            write!(output, "Content-Length: {}\r\n\r\n{text}", text.len())?;
        }
        output.flush()?;
    }
    Ok(())
}

fn read_message(input: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let l = line.trim_end();
        if l.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = l.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length.unwrap_or(0)];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

/// A `file://` URI's path.
pub fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = rest.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8(out).ok()?;
    let path = if cfg!(windows) { path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':')).unwrap_or(&path).to_string() } else { path };
    Some(PathBuf::from(path))
}

/// A path as a `file://` URI.
pub fn path_uri(path: &Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if p.starts_with('/') { "file://" } else { "file:///" });
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// LSP positions count UTF-16 units along a line.
fn position(text: &str, lines: &Lines, at: usize) -> Value {
    let at = at.min(text.len());
    let line = lines.line(at);
    let start = lines.start(line);
    let character: usize = text.get(start..at).map_or(0, |s| s.encode_utf16().count());
    json!({ "line": line, "character": character })
}

fn range(text: &str, lines: &Lines, start: usize, end: usize) -> Value {
    json!({ "start": position(text, lines, start), "end": position(text, lines, end) })
}

fn offset(text: &str, lines: &Lines, pos: &Value) -> usize {
    let line = pos["line"].as_u64().unwrap_or(0) as usize;
    if line >= lines.count() {
        return text.len();
    }
    let start = lines.start(line);
    let mut units = pos["character"].as_u64().unwrap_or(0) as usize;
    let mut at = start;
    for c in text[start..].chars() {
        if c == '\n' || units == 0 {
            break;
        }
        units = units.saturating_sub(c.len_utf16());
        at += c.len_utf8();
    }
    at
}

fn item_kind(k: ItemKind) -> u32 {
    match k {
        ItemKind::Function | ItemKind::Builtin => 3,
        ItemKind::Variable => 6,
        ItemKind::BuiltinVar => 21,
        ItemKind::Parameter => 6,
        ItemKind::Slider => 10,
        ItemKind::Keyword => 14,
        ItemKind::Section => 9,
        ItemKind::Header => 14,
    }
}

impl Server {
    pub fn new(roots: Vec<PathBuf>) -> Server {
        Server { docs: HashMap::new(), roots, shut_down: false, done: false }
    }

    /// Answer one message: replies to a request, and any notifications it causes.
    pub fn handle(&mut self, msg: &Value) -> Vec<Value> {
        let method = msg["method"].as_str().unwrap_or("");
        let id = msg.get("id").cloned();
        let p = &msg["params"];
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(capabilities()),
            "shutdown" => {
                self.shut_down = true;
                Ok(Value::Null)
            }
            "exit" => {
                self.done = true;
                return Vec::new();
            }
            "textDocument/didOpen" => return self.open(&p["textDocument"]),
            "textDocument/didChange" => return self.change(p),
            "textDocument/didClose" => {
                let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
                self.docs.remove(&uri);
                return vec![publish(&uri, Vec::new())];
            }
            "textDocument/completion" => self.with_doc(p, |d, at| completion(d, at)),
            "textDocument/hover" => self.with_doc(p, |d, at| d.analysis.hover(&d.text, at).map_or(Value::Null, |h| json!({ "contents": { "kind": "markdown", "value": hover_markdown(&h.text) }, "range": range(&d.text, &d.lines, h.start, h.end) }))),
            "textDocument/definition" => self.with_doc(p, |d, at| d.analysis.definition(at).map_or(Value::Null, |t| target(d, &t))),
            "textDocument/signatureHelp" => self.with_doc(p, |d, at| {
                d.analysis.signature_at(&d.text, at).map_or(Value::Null, |(sig, arg)| json!({ "signatures": [{ "label": sig }], "activeSignature": 0, "activeParameter": arg }))
            }),
            "textDocument/documentSymbol" => self.with_doc(p, |d, _| symbols(d)),
            "textDocument/semanticTokens/full" => self.with_doc(p, |d, _| json!({ "data": semantic(d) })),
            _ if id.is_none() => return Vec::new(),
            _ => Err((NO_METHOD, format!("unknown method {method}"))),
        };
        let Some(id) = id else { return Vec::new() };
        vec![match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        }]
    }

    fn with_doc(&self, p: &Value, f: impl FnOnce(&Doc, usize) -> Value) -> Result<Value, (i64, String)> {
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("");
        let d = self.docs.get(uri).ok_or((BAD_PARAMS, format!("{uri} isn't open")))?;
        let at = offset(&d.text, &d.lines, &p["position"]);
        Ok(f(d, at))
    }

    fn analyse(&mut self, uri: &str, text: String) -> Vec<Value> {
        let path = uri_path(uri);
        let mut env = match self.docs.remove(uri) {
            Some(d) => d.env,
            None => Env::new(path, self.roots.clone()),
        };
        let analysis = Analysis::with_env(&text, &mut env);
        let lines = Lines::new(&text);
        let diags = analysis
            .diagnostics
            .iter()
            .map(|d| json!({ "range": range(&text, &lines, d.start, d.end), "severity": if d.severity == Severity::Error { 1 } else { 2 }, "source": "daw", "message": d.message }))
            .collect();
        self.docs.insert(uri.to_string(), Doc { text, lines, analysis, env });
        vec![publish(uri, diags)]
    }

    fn open(&mut self, doc: &Value) -> Vec<Value> {
        let uri = doc["uri"].as_str().unwrap_or("").to_string();
        let text = doc["text"].as_str().unwrap_or("").to_string();
        self.analyse(&uri, text)
    }

    fn change(&mut self, p: &Value) -> Vec<Value> {
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        let Some(text) = p["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str()) else { return Vec::new() };
        self.analyse(&uri, text.to_string())
    }
}

fn publish(uri: &str, diagnostics: Vec<Value>) -> Value {
    json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": { "uri": uri, "diagnostics": diagnostics } })
}

fn capabilities() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": { "openClose": true, "change": 1 },
            "completionProvider": { "triggerCharacters": ["@", "."] },
            "hoverProvider": true,
            "definitionProvider": true,
            "documentSymbolProvider": true,
            "signatureHelpProvider": { "triggerCharacters": ["(", ","] },
            "semanticTokensProvider": { "legend": { "tokenTypes": TOKEN_TYPES, "tokenModifiers": MODIFIERS }, "full": true },
        },
        "serverInfo": { "name": "daw", "version": daw_core::VERSION },
    })
}

/// A hover's first line is code: a signature or a name.
fn hover_markdown(text: &str) -> String {
    let (head, rest) = text.split_once('\n').unwrap_or((text, ""));
    format!("```eel2\n{head}\n```\n{rest}")
}

fn completion(d: &Doc, at: usize) -> Value {
    let c = d.analysis.complete(&d.text, at);
    let r = range(&d.text, &d.lines, c.start, at);
    let items: Vec<Value> = c
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| json!({ "label": it.label, "kind": item_kind(it.kind), "detail": it.detail, "documentation": it.doc, "sortText": format!("{i:05}"), "textEdit": { "range": r, "newText": it.insert } }))
        .collect();
    json!({ "isIncomplete": false, "items": items })
}

fn target(d: &Doc, t: &daw_jsfx::lang::Target) -> Value {
    match &t.path {
        None => json!({ "uri": d.env.path.as_deref().map(path_uri).unwrap_or_default(), "range": range(&d.text, &d.lines, t.start, t.end) }),
        Some(p) => {
            let text = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let lines = Lines::new(&text);
            json!({ "uri": path_uri(p), "range": range(&text, &lines, t.start, t.end) })
        }
    }
}

fn symbols(d: &Doc) -> Value {
    let list: Vec<Value> = d
        .analysis
        .symbols()
        .into_iter()
        .map(|s| {
            let kind = match s.kind {
                SymbolKind::Section => 3,
                SymbolKind::Function => 12,
                SymbolKind::Slider => 8,
            };
            json!({ "name": s.name, "detail": s.detail, "kind": kind, "range": range(&d.text, &d.lines, s.range.0, s.range.1), "selectionRange": range(&d.text, &d.lines, s.pick.0, s.pick.1) })
        })
        .collect();
    Value::Array(list)
}

/// Every token as LSP's relative five numbers, split at line ends.
fn semantic(d: &Doc) -> Vec<u32> {
    let mut data = Vec::with_capacity(d.analysis.tokens.len() * 5);
    let (mut last_line, mut last_char) = (0u32, 0u32);
    for t in &d.analysis.tokens {
        let ty = Kind::ALL.iter().position(|k| *k == t.kind).unwrap_or(0) as u32;
        let modifiers = match t.kind {
            Kind::Builtin | Kind::BuiltinVar => 1,
            _ => 0,
        };
        let (mut s, e) = (t.start as usize, (t.end as usize).min(d.text.len()));
        while s < e {
            let line = d.lines.line(s);
            let line_start = d.lines.start(line);
            let piece_end = d.text[s..e].find('\n').map_or(e, |p| s + p);
            let character = d.text[line_start..s].encode_utf16().count() as u32;
            let length = d.text[s..piece_end].encode_utf16().count() as u32;
            if length > 0 {
                let line = line as u32;
                let delta_char = if line == last_line { character - last_char } else { character };
                data.extend([line - last_line, delta_char, length, ty, modifiers]);
                (last_line, last_char) = (line, character);
            }
            s = piece_end + 1;
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(msgs: &[Value]) -> Vec<u8> {
        let mut out = Vec::new();
        for m in msgs {
            let t = m.to_string();
            out.extend(format!("Content-Length: {}\r\n\r\n{t}", t.len()).into_bytes());
        }
        out
    }

    fn unframe(mut bytes: &[u8]) -> Vec<Value> {
        let mut out = Vec::new();
        while let Some(body) = read_message(&mut bytes).unwrap() {
            out.push(serde_json::from_slice(&body).unwrap());
        }
        out
    }

    #[test]
    fn a_session_over_stdio_answers_every_request() {
        let dir = std::env::temp_dir().join(format!("daw-lsp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.jsfx-inc"), "@init\nfunction twice(x) (x * 2);\n").unwrap();
        let path = dir.join("tone é.jsfx");
        let uri = path_uri(&path);
        assert_eq!(uri_path(&uri).as_deref(), Some(path.as_path()), "{uri}");
        let text = "desc:Tone\nimport lib.jsfx-inc\nslider1:gain=0<-24,24>Gain\n@init\nfunction db(v) (10 ^ (v / 20));\n@sample\nspl0 *= db(gain) + twice(1) + sinn(2);\nspl0 = (spl0;\n";
        let pos = |needle: &str, plus: usize| {
            let at = text.find(needle).unwrap() + plus;
            let line = text[..at].matches('\n').count();
            json!({ "line": line, "character": at - text[..at].rfind('\n').map_or(0, |p| p + 1) })
        };
        let doc = json!({ "uri": uri });
        let input = frame(&[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": { "textDocument": { "uri": uri, "languageId": "jsfx", "version": 1, "text": text } } }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "textDocument/completion", "params": { "textDocument": doc, "position": pos("db(gain)", 1) } }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "textDocument/hover", "params": { "textDocument": doc, "position": pos("db(gain)", 1) } }),
            json!({ "jsonrpc": "2.0", "id": 4, "method": "textDocument/definition", "params": { "textDocument": doc, "position": pos("twice(1)", 2) } }),
            json!({ "jsonrpc": "2.0", "id": 5, "method": "textDocument/semanticTokens/full", "params": { "textDocument": doc } }),
            json!({ "jsonrpc": "2.0", "id": 6, "method": "textDocument/documentSymbol", "params": { "textDocument": doc } }),
            json!({ "jsonrpc": "2.0", "id": 7, "method": "textDocument/signatureHelp", "params": { "textDocument": doc, "position": pos("db(gain)", 4) } }),
            json!({ "jsonrpc": "2.0", "method": "textDocument/didChange", "params": { "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": "desc:Tone\n@sample\nspl0 = 1;\n" }] } }),
            json!({ "jsonrpc": "2.0", "id": 8, "method": "workspace/unknownThing", "params": {} }),
            json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": doc } }),
            json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown" }),
            json!({ "jsonrpc": "2.0", "method": "exit" }),
        ]);
        let mut server = Server::new(Vec::new());
        let mut output = Vec::new();
        run(&mut server, input.as_slice(), &mut output).unwrap();
        assert!(server.done && server.shut_down);
        let out = unframe(&output);
        let reply = |id: u64| out.iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("no reply {id}: {out:?}"));
        let caps = &reply(1)["result"]["capabilities"];
        assert_eq!(caps["textDocumentSync"]["change"], 1);
        assert_eq!(caps["semanticTokensProvider"]["legend"]["tokenTypes"].as_array().unwrap().len(), Kind::ALL.len());

        let published: Vec<&Value> = out.iter().filter(|m| m["method"] == "textDocument/publishDiagnostics").collect();
        assert_eq!(published.len(), 3, "on open, change and close");
        let first: Vec<(&str, u64, u64)> = published[0]["params"]["diagnostics"].as_array().unwrap().iter().map(|d| (d["message"].as_str().unwrap(), d["severity"].as_u64().unwrap(), d["range"]["start"]["line"].as_u64().unwrap())).collect();
        assert!(first.contains(&("unknown function sinn()", 1, 6)), "{first:?}");
        assert!(first.iter().any(|(m, s, l)| m.contains("never closed") && *s == 1 && *l == 7), "{first:?}");
        assert!(published[1]["params"]["diagnostics"].as_array().unwrap().is_empty());
        assert!(published[2]["params"]["diagnostics"].as_array().unwrap().is_empty());

        let items = reply(2)["result"]["items"].as_array().unwrap();
        let db = items.iter().find(|i| i["label"] == "db").expect("the effect's function");
        assert_eq!((db["kind"].as_u64(), db["detail"].as_str()), (Some(3), Some("function db(v)")));
        assert_eq!(db["textEdit"]["range"]["start"], pos("db(gain)", 0));
        let hover = reply(3)["result"]["contents"]["value"].as_str().unwrap();
        assert!(hover.starts_with("```eel2\nfunction db(v)\n```"), "{hover}");
        let def = &reply(4)["result"];
        assert_eq!(def["uri"].as_str().unwrap(), path_uri(&dir.join("lib.jsfx-inc")));
        assert_eq!(def["range"]["start"], json!({ "line": 1, "character": 9 }));
        let data = reply(5)["result"]["data"].as_array().unwrap();
        assert_eq!(data.len() % 5, 0);
        assert_eq!(data[..5].iter().map(|v| v.as_u64().unwrap()).collect::<Vec<_>>(), [0, 0, 5, 1, 0], "desc: first, as a header key");
        let symbols: Vec<&str> = reply(6)["result"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(symbols, ["slider1", "@init", "db", "@sample"]);
        assert_eq!(reply(7)["result"]["signatures"][0]["label"], "function db(v)");
        assert_eq!(reply(8)["error"]["code"], NO_METHOD);
        assert_eq!(reply(9)["result"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn positions_count_utf16_units() {
        let text = "a = \"é😀\"; b\nc";
        let lines = Lines::new(text);
        let b = text.find('b').unwrap();
        let p = position(text, &lines, b);
        assert_eq!(p, json!({ "line": 0, "character": 11 }));
        assert_eq!(offset(text, &lines, &p), b);
        assert_eq!(offset(text, &lines, &json!({ "line": 1, "character": 0 })), text.len() - 1);
        assert_eq!(offset(text, &lines, &json!({ "line": 9, "character": 0 })), text.len());
    }
}
