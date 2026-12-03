//! How `daw mcp` reaches an open window: the window listens on a local port, written with a
//! token to a file in the app's data folder, and each line of MCP goes through it.

use rune_ui::Waker;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub struct Request {
    pub line: String,
    pub reply: Sender<Option<String>>,
}

/// Requests waiting for the window's next frame. Dropping it stops advertising the port.
pub struct Inbox {
    rx: Receiver<Request>,
    token: String,
}

impl Inbox {
    pub fn take(&self) -> Vec<Request> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Some(path) = file()
            && read(&path).is_some_and(|(_, t)| t == self.token)
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn file() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("mcp.json"))
}

fn read(path: &std::path::Path) -> Option<(u16, String)> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some((v["port"].as_u64()? as u16, v["token"].as_str()?.to_string()))
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.write_u32(std::process::id());
    let a = h.finish();
    h.write_u64(a);
    format!("{a:016x}{:016x}", h.finish())
}

/// Listen for `daw mcp` on a local port, waking the window for each request.
pub fn listen(wake: Waker) -> Option<Inbox> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = token();
    let path = file()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, serde_json::json!({ "port": port, "token": token, "pid": std::process::id() }).to_string()).ok()?;
    let (tx, rx) = mpsc::channel();
    let expected = token.clone();
    std::thread::Builder::new()
        .name("mcp".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, wake, expected) = (tx.clone(), wake.clone(), expected.clone());
                let _ = std::thread::Builder::new().name("mcp-client".into()).spawn(move || client(stream, &tx, &wake, &expected));
            }
        })
        .ok()?;
    Some(Inbox { rx, token })
}

fn client(stream: TcpStream, tx: &Sender<Request>, wake: &Waker, expected: &str) {
    let Ok(mut out) = stream.try_clone() else { return };
    let mut lines = BufReader::new(stream).lines();
    if !lines.next().and_then(Result::ok).is_some_and(|t| t.trim() == expected) || writeln!(out, "{HELLO}").is_err() {
        return;
    }
    for line in lines {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let (reply, answer) = mpsc::channel();
        if tx.send(Request { line, reply }).is_err() {
            return;
        }
        wake();
        match answer.recv() {
            Ok(Some(text)) => {
                if writeln!(out, "{text}").and_then(|_| out.flush()).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
}

const HELLO: &str = "daw";

/// Connect to an open window, if there is one and it answers.
pub fn attach() -> Option<TcpStream> {
    let (port, token) = read(&file()?)?;
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).ok()?;
    writeln!(stream, "{token}").ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut hello = [0u8; HELLO.len() + 1];
    std::io::Read::read_exact(&mut stream, &mut hello).ok()?;
    if &hello[..HELLO.len()] != HELLO.as_bytes() {
        return None;
    }
    stream.set_read_timeout(None).ok()?;
    Some(stream)
}

/// Pass stdin to the window and its answers to stdout until either side closes.
pub fn relay(stream: TcpStream) {
    let Ok(back) = stream.try_clone() else { return };
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for line in BufReader::new(back).lines() {
            let Ok(line) = line else { break };
            if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
        eprintln!("daw: the window closed");
        std::process::exit(0);
    });
    let mut to = stream;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if writeln!(to, "{line}").and_then(|_| to.flush()).is_err() {
            break;
        }
    }
    let _ = to.shutdown(std::net::Shutdown::Both);
}
