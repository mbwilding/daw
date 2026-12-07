//! The web interface's HTTP server, on threads of its own and hand-rolled over `std::net`: one
//! accepts connections, each connection gets a short-lived thread, and REAPER-style command
//! requests (`/_/TRANSPORT;TRACK`) go to the UI thread as messages, numbered so each answer
//! finds its way back. The page, and any of the user's own in the `www` folder, are served
//! without the UI thread.
//!
//! A message to the UI thread is the request's number (8 bytes, little endian) then its
//! commands; an answer is the number then the text to send back.

use super::midi_port::{Event, Port, ToDevice};
use rune_ui::Waker;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// The page the interface serves at `/`.
pub const PAGE: &str = include_str!("web/page.html");

/// How long a request waits for the UI thread's answer.
const ANSWER: Duration = Duration::from_secs(3);
/// The longest request head read.
const HEAD_MAX: usize = 16 * 1024;

/// Serve on `listen`, on this machine alone or with `lan` on every interface.
#[cfg_attr(test, allow(dead_code))]
pub fn open(listen: u16, lan: bool, login: Option<String>, wake: Option<Waker>) -> Port {
    let at = SocketAddr::from((if lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] }, listen));
    Port::spawn(move |rx, tx| match bind(at) {
        Ok(listener) => run(listener, login, crate::dirs::data().map(|d| d.join("www")), rx, tx, wake),
        Err(e) => {
            let _ = tx.send(Event::Failed(e));
            if let Some(w) = &wake {
                w();
            }
        }
    })
}

/// Bind `at`, waiting a moment for a surface that's closing to let go of it.
pub(crate) fn bind(at: SocketAddr) -> Result<TcpListener, String> {
    let until = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match TcpListener::bind(at) {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Couldn't serve on port {}: {e}", at.port())),
        }
    }
}

/// What a connection's thread needs.
#[derive(Clone)]
struct Conn {
    to_ui: Sender<Event>,
    wake: Option<Waker>,
    asks: Sender<(u64, Sender<Vec<u8>>)>,
    login: Option<Arc<str>>,
    root: Option<Arc<std::path::Path>>,
}

/// Serve on `listener` until the UI thread says stop.
pub(crate) fn run(listener: TcpListener, login: Option<String>, root: Option<std::path::PathBuf>, rx: Receiver<ToDevice>, tx: Sender<Event>, wake: Option<Waker>) {
    let notify = |e: Event| {
        let _ = tx.send(e);
        if let Some(w) = &wake {
            w();
        }
    };
    let Ok(local) = listener.local_addr() else { return notify(Event::Failed("Couldn't serve: no address".into())) };
    let stop = Arc::new(AtomicBool::new(false));
    let (asks, asked) = mpsc::channel();
    let conn = Conn { to_ui: tx.clone(), wake: wake.clone(), asks, login: login.filter(|l| !l.is_empty()).map(Arc::from), root: root.map(Arc::from) };
    let accepting = {
        let stop = stop.clone();
        std::thread::Builder::new().name("surface web".into()).spawn(move || {
            let mut next = 0u64;
            for stream in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                next += 1;
                let (conn, id) = (conn.clone(), next);
                let _ = std::thread::Builder::new().name("surface web request".into()).spawn(move || serve(stream, id, &conn));
            }
        })
    };
    let Ok(accepting) = accepting else { return notify(Event::Failed("Couldn't start the web interface's thread".into())) };
    notify(Event::Opened);
    let mut waiting: HashMap<u64, Sender<Vec<u8>>> = HashMap::new();
    while let Ok(m) = rx.recv() {
        match m {
            ToDevice::Send(out) => {
                waiting.extend(asked.try_iter());
                for m in out.messages() {
                    let Some((id, body)) = m.split_first_chunk::<8>() else { continue };
                    if let Some(reply) = waiting.remove(&u64::from_le_bytes(*id)) {
                        let _ = reply.send(body.to_vec());
                    }
                }
            }
            ToDevice::Stop => break,
        }
    }
    stop.store(true, Ordering::Relaxed);
    let wake_at = if local.ip().is_unspecified() { SocketAddr::from(([127, 0, 0, 1], local.port())) } else { local };
    let _ = TcpStream::connect_timeout(&wake_at, Duration::from_millis(200));
    let _ = accepting.join();
}

/// A request's line and the headers we read.
struct Request {
    path: String,
    authorization: Option<String>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0u8; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf).ok().filter(|&n| n > 0)?;
        head.extend_from_slice(&buf[..n]);
        if head.len() > HEAD_MAX {
            return None;
        }
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (_method, path) = (first.next()?, first.next()?);
    let authorization = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim().to_string());
    Some(Request { path: path.to_string(), authorization })
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n{extra}\r\n", body.len());
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Answer one connection's request.
fn serve(mut stream: TcpStream, id: u64, c: &Conn) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(req) = read_request(&mut stream) else { return };
    if let Some(login) = &c.login {
        let given = req.authorization.as_deref().and_then(|a| a.strip_prefix("Basic ")).and_then(|b| base64_decode(b.trim()));
        if given.as_deref() != Some(login.as_bytes()) {
            return respond(&mut stream, "401 Unauthorized", "text/plain", "WWW-Authenticate: Basic realm=\"daw\"\r\n", b"A login is needed");
        }
    }
    let path = req.path.split(['?', '#']).next().unwrap_or("/");
    if let Some(commands) = path.strip_prefix("/_/") {
        let (reply, answer) = mpsc::channel();
        if c.asks.send((id, reply)).is_err() {
            return respond(&mut stream, "503 Service Unavailable", "text/plain", "", b"");
        }
        let mut m = id.to_le_bytes().to_vec();
        m.extend_from_slice(commands.as_bytes());
        let _ = c.to_ui.send(Event::Message(m));
        if let Some(w) = &c.wake {
            w();
        }
        return match answer.recv_timeout(ANSWER) {
            Ok(body) => respond(&mut stream, "200 OK", "text/plain; charset=utf-8", "", &body),
            Err(_) => respond(&mut stream, "503 Service Unavailable", "text/plain", "", b"The app didn't answer"),
        };
    }
    if let Some(r) = super::web_remote::serve(&req.path) {
        return respond(&mut stream, "200 OK", r.kind, if r.gzip { "Content-Encoding: gzip\r\n" } else { "" }, r.body);
    }
    if path == "/" || path == "/index.html" {
        return respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", PAGE.as_bytes());
    }
    let file = percent_decode(path.trim_start_matches('/'));
    let safe = !file.is_empty() && file.split(['/', '\\']).all(|p| !p.is_empty() && p != "." && p != "..") && !file.contains(':');
    match c.root.as_deref().filter(|_| safe).map(|r| r.join(&file)).and_then(|p| std::fs::read(p).ok()) {
        Some(body) => respond(&mut stream, "200 OK", content_type(&file), "", &body),
        None => respond(&mut stream, "404 Not Found", "text/plain", "", b"Not found"),
    }
}

pub(super) fn content_type(file: &str) -> &'static str {
    match file.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("ttf") => "font/ttf",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// `%XX` escapes decoded; a `+` stays a plus, as REAPER's relative values need it.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut k = 0;
    while k < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[k], b.get(k + 1).and_then(|&c| hex(c)), b.get(k + 2).and_then(|&c| hex(c))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                k += 3;
            }
            (c, _, _) => {
                out.push(c);
                k += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Standard base64, as HTTP's Basic login sends it.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().take_while(|&c| c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::Out;

    fn get(at: SocketAddr, path: &str, auth: Option<&str>) -> String {
        let mut s = TcpStream::connect(at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let auth = auth.map_or(String::new(), |a| format!("Authorization: Basic {a}\r\n"));
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n{auth}\r\n").unwrap();
        let mut bytes = Vec::new();
        s.read_to_end(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// A server on loopback, a stand-in UI thread answering each command with its reverse.
    fn serving(login: Option<&str>, root: Option<std::path::PathBuf>) -> (SocketAddr, std::thread::JoinHandle<()>, Arc<AtomicBool>) {
        let listener = bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let at = listener.local_addr().unwrap();
        let login = login.map(str::to_string);
        let port = Port::spawn(move |rx, tx| run(listener, login, root, rx, tx, None));
        let done = Arc::new(AtomicBool::new(false));
        let (port_tx, port_rx) = mpsc::channel::<Port>();
        let stop = done.clone();
        let ui = std::thread::spawn(move || {
            let port = port_rx.recv().unwrap();
            while !stop.load(Ordering::Relaxed) {
                while let Some(e) = port.take() {
                    if let Event::Message(m) = e {
                        let mut out = Out::default();
                        let b = out.open();
                        b.extend_from_slice(&m[..8]);
                        b.extend(m[8..].iter().rev());
                        out.end();
                        port.send(out);
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if let Some(h) = port.close() {
                h.join().unwrap();
            }
        });
        port_tx.send(port).unwrap();

        (at, ui, done)
    }

    #[test]
    fn commands_reach_the_ui_thread_and_answers_come_back_on_loopback() {
        let (at, ui, done) = serving(None, None);
        let answer = get(at, "/_/TRACK;SET/UNDO/a%3Bb", None);
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("bB3%a/ODNU/TES;KCART"), "commands go as sent, for the web interface to split and decode, and their answer comes back: {answer}");
        let page = get(at, "/", None);
        assert!(page.contains("text/html") && page.contains("<!DOCTYPE html>"), "the page is served");
        assert!(get(at, "/nothing.js", None).starts_with("HTTP/1.1 404"));
        done.store(true, Ordering::Relaxed);
        ui.join().unwrap();
    }

    #[test]
    fn a_login_is_asked_for_and_the_www_folder_is_served() {
        let root = daw_core::scratch::path("web-root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("mine.html"), "my page").unwrap();
        let (at, ui, done) = serving(Some("me:secret"), Some(root));
        let refused = get(at, "/", None);
        assert!(refused.starts_with("HTTP/1.1 401") && refused.contains("WWW-Authenticate: Basic"), "{refused}");
        assert!(get(at, "/", Some("bWU6d3Jvbmc=")).starts_with("HTTP/1.1 401"), "a wrong password is refused");
        let mine = get(at, "/mine.html", Some("bWU6c2VjcmV0"));
        assert!(mine.starts_with("HTTP/1.1 200") && mine.ends_with("my page"), "{mine}");
        assert!(get(at, "/../mine.html", Some("bWU6c2VjcmV0")).starts_with("HTTP/1.1 404"), "nothing outside the folder");
        done.store(true, Ordering::Relaxed);
        ui.join().unwrap();
    }

    #[test]
    fn the_rune_remote_is_served_with_its_types() {
        let (at, ui, done) = serving(None, None);
        let index = get(at, "/?rune", None);
        assert!(index.starts_with("HTTP/1.1 200") && index.contains("text/html"), "{index}");
        let page = get(at, "/", None);
        assert!(page.contains("<!DOCTYPE html>") && !page.contains("/remote/app.js"), "the HTML page stays the default");
        if index.contains("/remote/app.js") {
            let wasm = get(at, "/remote/app_bg.wasm", None);
            assert!(wasm.starts_with("HTTP/1.1 200"), "{}", wasm.chars().take(200).collect::<String>());
            let head = &wasm[..wasm.find("\r\n\r\n").unwrap()];
            assert!(head.contains("Content-Type: application/wasm") && head.contains("Content-Encoding: gzip"), "{head}");
        }
        done.store(true, Ordering::Relaxed);
        ui.join().unwrap();
    }

    #[test]
    fn decoding() {
        assert_eq!(percent_decode("SET/TRACK/1/VOL/+1%3BTRACK%2F1"), "SET/TRACK/1/VOL/+1;TRACK/1");
        assert_eq!(base64_decode("bWU6c2VjcmV0").unwrap(), b"me:secret");
        assert_eq!(base64_decode("YQ==").unwrap(), b"a");
        assert!(base64_decode("not base64!").is_none());
    }
}
