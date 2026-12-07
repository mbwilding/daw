//! The wire between people in a session: TCP, encrypted and authenticated with the Noise
//! protocol keyed by the session password, so only people with the invite can join or listen.
//! Each connection has a thread that reads and one that writes; they talk to the UI thread
//! through channels and wake it, and never touch its state.

use super::proto::{Hello, Msg};
use rune_ui::Waker;
use snow::{Builder, StatelessTransportState};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::time::Duration;

const PARAMS: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const NOISE_MAX: usize = 65535;
const TAG: usize = 16;
/// The longest message taken, so a bad peer can't make us hold gigabytes.
const FRAME_MAX: usize = 64 << 20;

/// A message and any bytes that go with it, such as part of a file.
pub type Packet = (Msg, Vec<u8>);

/// What the network threads tell the UI thread.
pub enum Event {
    /// Someone joined the session hosted here and said hello.
    Joined { peer: u16, hello: Hello, conn: Conn },
    /// This guest reached the host.
    Connected { conn: Conn },
    Failed(String),
    Msg { peer: u16, msg: Msg },
    /// A file sent in parts has all arrived, under `key`.
    Stored { peer: u16, key: String, path: PathBuf },
    Gone { peer: u16, why: String },
    /// The router answered about opening the port: the address the world sees, if it worked.
    Mapped(Result<IpAddr, String>),
}

/// The key both ends derive from the session password.
pub fn key(password: &str) -> [u8; 32] {
    blake3::derive_key("daw collaborate 1", password.trim().as_bytes())
}

/// One open connection. Messages go out in order; bulk data such as files waits behind
/// anything else.
#[derive(Clone)]
pub struct Conn {
    ctrl: Sender<Packet>,
    bulk: SyncSender<Packet>,
    stream: Arc<TcpStream>,
}

impl Conn {
    pub fn send(&self, msg: Msg) {
        let _ = self.ctrl.send((msg, Vec::new()));
    }

    /// Queue a part of a file, waiting while the queue is full. For threads other than the UI's.
    pub fn send_bulk(&self, msg: Msg, bin: Vec<u8>) -> bool {
        self.bulk.send((msg, bin)).is_ok()
    }

    pub fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn send_raw(s: &mut TcpStream, buf: &[u8]) -> io::Result<()> {
    s.write_all(&(buf.len() as u16).to_be_bytes())?;
    s.write_all(buf)
}

fn recv_raw(s: &mut TcpStream, buf: &mut Vec<u8>) -> io::Result<()> {
    let mut len = [0u8; 2];
    s.read_exact(&mut len)?;
    buf.resize(u16::from_be_bytes(len) as usize, 0);
    s.read_exact(buf)
}

fn bad(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn handshake(s: &mut TcpStream, key: &[u8; 32], initiator: bool) -> io::Result<StatelessTransportState> {
    let b = Builder::new(PARAMS.parse().map_err(bad)?).psk(0, key);
    let mut hs = if initiator { b.build_initiator() } else { b.build_responder() }.map_err(bad)?;
    let (mut out, mut inp, mut scratch) = (vec![0u8; NOISE_MAX], Vec::new(), vec![0u8; NOISE_MAX]);
    if initiator {
        let n = hs.write_message(&[], &mut out).map_err(bad)?;
        send_raw(s, &out[..n])?;
        recv_raw(s, &mut inp)?;
        hs.read_message(&inp, &mut scratch).map_err(|_| bad("the password doesn't match"))?;
    } else {
        recv_raw(s, &mut inp)?;
        hs.read_message(&inp, &mut scratch).map_err(|_| bad("the password doesn't match"))?;
        let n = hs.write_message(&[], &mut out).map_err(bad)?;
        send_raw(s, &out[..n])?;
    }
    hs.into_stateless_transport_mode().map_err(bad)
}

/// A message as bytes: its length, the length of its JSON, the JSON, then any data.
pub fn encode(msg: &Msg, bin: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(msg).unwrap_or_default();
    let mut out = Vec::with_capacity(8 + json.len() + bin.len());
    out.extend_from_slice(&((4 + json.len() + bin.len()) as u32).to_be_bytes());
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(bin);
    out
}

/// The first whole message at the front of `buf`, taken off it.
pub fn decode(buf: &mut Vec<u8>) -> io::Result<Option<Packet>> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes(buf[..4].try_into().expect("four")) as usize;
    if !(4..=FRAME_MAX).contains(&len) {
        return Err(bad("a message too long"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let mut rest = Vec::with_capacity(buf.capacity());
    rest.extend_from_slice(&buf[4 + len..]);
    let mut frame = std::mem::replace(buf, rest);
    frame.truncate(4 + len);
    let jl = u32::from_be_bytes(frame[4..8].try_into().expect("four")) as usize;
    if 8 + jl > frame.len() {
        return Err(bad("a broken message"));
    }
    let msg: Msg = serde_json::from_slice(&frame[8..8 + jl]).map_err(bad)?;
    frame.drain(..8 + jl);
    Ok(Some((msg, frame)))
}

fn writer(mut s: TcpStream, t: Arc<StatelessTransportState>, ctrl: Receiver<Packet>, bulk: Receiver<Packet>) {
    let mut nonce = 0u64;
    let mut out = vec![0u8; NOISE_MAX];
    let mut write = |s: &mut TcpStream, (msg, bin): Packet| -> io::Result<()> {
        for part in encode(&msg, &bin).chunks(NOISE_MAX - TAG) {
            let n = t.write_message(nonce, part, &mut out).map_err(bad)?;
            nonce += 1;
            send_raw(s, &out[..n])?;
        }
        Ok(())
    };
    loop {
        let next = match ctrl.try_recv() {
            Ok(p) => Some(p),
            Err(mpsc::TryRecvError::Disconnected) => return,
            Err(mpsc::TryRecvError::Empty) => bulk.try_recv().ok(),
        };
        let next = match next {
            Some(p) => p,
            None => match ctrl.recv_timeout(Duration::from_millis(10)) {
                Ok(p) => p,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
        };
        if write(&mut s, next).is_err() {
            let _ = s.shutdown(Shutdown::Both);
            return;
        }
    }
}

/// Where parts of files arriving on a connection are written.
#[derive(Clone)]
pub struct Sink {
    pub dir: PathBuf,
    /// Keep files under their own names, made unique, rather than by the hash of their key.
    pub named: bool,
}

struct Reader {
    s: TcpStream,
    t: Arc<StatelessTransportState>,
    nonce: u64,
    plain: Vec<u8>,
    raw: Vec<u8>,
    scratch: Vec<u8>,
}

impl Reader {
    fn next(&mut self) -> io::Result<Packet> {
        loop {
            if let Some(p) = decode(&mut self.plain)? {
                return Ok(p);
            }
            recv_raw(&mut self.s, &mut self.raw)?;
            let n = self.t.read_message(self.nonce, &self.raw, &mut self.scratch).map_err(bad)?;
            self.nonce += 1;
            self.plain.extend_from_slice(&self.scratch[..n]);
        }
    }
}

/// Read messages until the connection ends, writing file parts to `sink` as they come.
fn read_loop(mut r: Reader, peer: u16, sink: Sink, events: Sender<Event>, wake: Waker) {
    let mut files: std::collections::HashMap<String, (PathBuf, std::fs::File)> = std::collections::HashMap::new();
    let why = loop {
        let (msg, bin) = match r.next() {
            Ok(p) => p,
            Err(e) => break e.to_string(),
        };
        if let Msg::Part { key, name, done, at } = &msg {
            if !files.contains_key(key) {
                let _ = std::fs::create_dir_all(&sink.dir);
                let part = sink.dir.join(format!("{}.part", &blake3::hash(key.as_bytes()).to_hex()[..16]));
                match std::fs::File::create(&part) {
                    Ok(f) => {
                        files.insert(key.clone(), (part, f));
                    }
                    Err(e) => break format!("couldn't keep a file: {e}"),
                }
            }
            if let Some((_, f)) = files.get_mut(key) {
                let wrote = match at {
                    Some(at) => f.seek(SeekFrom::Start(*at)).and_then(|_| f.write_all(&bin)).and_then(|()| f.seek(SeekFrom::End(0)).map(|_| ())),
                    None => f.write_all(&bin),
                };
                if let Err(e) = wrote {
                    break format!("couldn't write a file: {e}");
                }
            }
            if *done && let Some((part, f)) = files.remove(key) {
                drop(f);
                let path = if sink.named { free(&sink.dir, name) } else { place(&sink.dir, key, name) };
                if std::fs::rename(&part, &path).is_ok() {
                    let _ = events.send(Event::Stored { peer, key: key.clone(), path });
                    wake();
                }
            }
            continue;
        }
        if events.send(Event::Msg { peer, msg }).is_err() {
            return;
        }
        wake();
    };
    for (part, f) in files.into_values() {
        drop(f);
        let _ = std::fs::remove_file(part);
    }
    let _ = events.send(Event::Gone { peer, why });
    wake();
}

/// Where a file sent under `key` is kept in `dir`: named by the key's hash, keeping its
/// extension so it decodes as what it is.
pub fn place(dir: &std::path::Path, key: &str, name: &str) -> PathBuf {
    let ext: String = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).collect()).unwrap_or_default();
    let hash = &blake3::hash(key.as_bytes()).to_hex()[..16];
    dir.join(if ext.is_empty() { hash.to_string() } else { format!("{hash}.{ext}") })
}

/// A file name in `dir` like `name` that nothing has taken.
fn free(dir: &std::path::Path, name: &str) -> PathBuf {
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' }).collect();
    let p = std::path::Path::new(&name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.trim_matches('.').is_empty()).unwrap_or_else(|| "file".into());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    dir.join(format!("{}{ext}", crate::dirs::free_name(dir, &stem, &ext, |n| format!("{stem} ({n})"))))
}

fn open(s: TcpStream, t: StatelessTransportState) -> io::Result<(Conn, Reader)> {
    s.set_nodelay(true)?;
    s.set_read_timeout(None)?;
    let t = Arc::new(t);
    let (ctrl, ctrl_rx) = mpsc::channel();
    let (bulk, bulk_rx) = mpsc::sync_channel(32);
    let w = s.try_clone()?;
    let wt = t.clone();
    std::thread::Builder::new().name("collab-write".into()).spawn(move || writer(w, wt, ctrl_rx, bulk_rx))?;
    let conn = Conn { ctrl, bulk, stream: Arc::new(s.try_clone()?) };
    Ok((conn, Reader { s, t, nonce: 0, plain: Vec::new(), raw: Vec::new(), scratch: vec![0u8; NOISE_MAX] }))
}

/// Listening for people joining. Dropping it stops.
pub struct Listener {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Listener {
    /// One that listens to nothing, to show a session.
    pub fn idle(port: u16) -> Self {
        Self { port, stop: Arc::new(AtomicBool::new(true)) }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Tests listen on loopback only, so the firewall doesn't ask about every new test build.
pub const LOOPBACK_ONLY: bool = cfg!(test);

/// Listen on `port` (or any free one if it's taken) for people with the password.
pub fn host(port: u16, password: &str, sink: Sink, events: Sender<Event>, wake: Waker) -> io::Result<Listener> {
    let ip = if LOOPBACK_ONLY { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    let listener = TcpListener::bind((ip, port)).or_else(|_| TcpListener::bind((ip, 0)))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let key = key(password);
    let (flag, next) = (stop.clone(), Arc::new(AtomicU16::new(1)));
    std::thread::Builder::new().name("collab-listen".into()).spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            let Ok((mut s, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let (events, wake, sink, next) = (events.clone(), wake.clone(), sink.clone(), next.clone());
            let _ = std::thread::Builder::new().name("collab-peer".into()).spawn(move || {
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let Ok(t) = handshake(&mut s, &key, false) else { return };
                let Ok((conn, mut r)) = open(s, t) else { return };
                let _ = r.s.set_read_timeout(Some(Duration::from_secs(10)));
                let Ok((Msg::Hello(hello), _)) = r.next() else { return conn.close() };
                let _ = r.s.set_read_timeout(None);
                let peer = next.fetch_add(1, Ordering::Relaxed);
                if events.send(Event::Joined { peer, hello, conn }).is_err() {
                    return;
                }
                wake();
                read_loop(r, peer, sink, events, wake);
            });
        }
    })?;
    Ok(Listener { port, stop })
}

/// Reach the host at the first of `addrs` that answers, and say hello.
pub fn join(addrs: Vec<SocketAddr>, password: &str, hello: Hello, sink: Sink, events: Sender<Event>, wake: Waker) {
    let key = key(password);
    let _ = std::thread::Builder::new().name("collab-join".into()).spawn(move || {
        let mut why = "no address to try".to_string();
        for addr in addrs {
            let mut s = match TcpStream::connect_timeout(&addr, Duration::from_secs(4)) {
                Ok(s) => s,
                Err(e) => {
                    why = format!("{addr}: {e}");
                    continue;
                }
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
            let t = match handshake(&mut s, &key, true) {
                Ok(t) => t,
                Err(e) => {
                    why = e.to_string();
                    continue;
                }
            };
            let Ok((conn, r)) = open(s, t) else { continue };
            conn.send(Msg::Hello(hello));
            let _ = events.send(Event::Connected { conn });
            wake();
            return read_loop(r, 0, sink, events, wake);
        }
        let _ = events.send(Event::Failed(why));
        wake();
    });
}

/// This computer's address on its local network, found without sending anything.
pub fn lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

/// Ask the router to pass `port` through to this computer, and what address the world sees.
pub fn map_port(port: u16, events: Sender<Event>, wake: Waker) {
    let _ = std::thread::Builder::new().name("collab-upnp".into()).spawn(move || {
        let found = (|| {
            let gw = igd_next::search_gateway(igd_next::SearchOptions { timeout: Some(Duration::from_secs(3)), ..Default::default() }).map_err(|e| e.to_string())?;
            let ip = lan_ip().ok_or("no local network")?;
            gw.add_port(igd_next::PortMappingProtocol::TCP, port, SocketAddr::new(ip, port), 4 * 3600, "daw collaborate").map_err(|e| e.to_string())?;
            gw.get_external_ip().map_err(|e| e.to_string())
        })();
        let _ = events.send(Event::Mapped(found));
        wake();
    });
}

/// Stop passing `port` through, best effort.
pub fn unmap_port(port: u16) {
    let _ = std::thread::Builder::new().name("collab-upnp".into()).spawn(move || {
        if let Ok(gw) = igd_next::search_gateway(igd_next::SearchOptions { timeout: Some(Duration::from_secs(2)), ..Default::default() }) {
            let _ = gw.remove_port(igd_next::PortMappingProtocol::TCP, port);
        }
    });
}

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

fn base32(bytes: &[u8]) -> String {
    let (mut out, mut acc, mut bits) = (String::new(), 0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn unbase32(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = c.to_ascii_lowercase();
        let c = match c {
            'o' => '0',
            'i' | 'l' => '1',
            c => c,
        };
        let v = ALPHABET.iter().position(|&a| a as char == c)? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// What someone needs to join: where the host can be reached and the password.
#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub addrs: Vec<SocketAddr>,
    pub password: String,
}

impl Invite {
    pub fn code(&self) -> String {
        let mut b = vec![1u8, self.addrs.len().min(8) as u8];
        for a in self.addrs.iter().take(8) {
            match a.ip() {
                IpAddr::V4(ip) => {
                    b.push(4);
                    b.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    b.push(6);
                    b.extend_from_slice(&ip.octets());
                }
            }
            b.extend_from_slice(&a.port().to_be_bytes());
        }
        b.extend_from_slice(self.password.as_bytes());
        format!("daw-{}", base32(&b))
    }

    pub fn parse(code: &str) -> Option<Invite> {
        let b = unbase32(code.trim().strip_prefix("daw-")?)?;
        let (&version, rest) = b.split_first()?;
        if version != 1 {
            return None;
        }
        let (&n, mut rest) = rest.split_first()?;
        let mut addrs = Vec::new();
        for _ in 0..n {
            let (&kind, r) = rest.split_first()?;
            let len = if kind == 4 { 4 } else { 16 };
            let ip: IpAddr = if kind == 4 { <[u8; 4]>::try_from(r.get(..4)?).ok()?.into() } else { <[u8; 16]>::try_from(r.get(..16)?).ok()?.into() };
            let port = u16::from_be_bytes(r.get(len..len + 2)?.try_into().ok()?);
            addrs.push(SocketAddr::new(ip, port));
            rest = &r[len + 2..];
        }
        Some(Invite { addrs, password: String::from_utf8(rest.to_vec()).ok()? })
    }
}

/// A password that's easy to read out: four groups of four.
pub fn password() -> String {
    let mut b = [0u8; 10];
    getrandom(&mut b);
    let s = base32(&b);
    s.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

fn getrandom(out: &mut [u8]) {
    let mut h = blake3::Hasher::new();
    h.update(&std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().to_le_bytes());
    h.update(&std::process::id().to_le_bytes());
    let local = 0u8;
    h.update(&(&local as *const u8 as usize).to_le_bytes());
    use std::hash::{BuildHasher, Hasher};
    let mut r = std::collections::hash_map::RandomState::new().build_hasher();
    r.write_u8(0);
    h.update(&r.finish().to_le_bytes());
    let mut x = h.finalize_xof();
    x.fill(out);
}

/// Where someone typed to join: an invite code, or a host name or address with a port.
pub fn resolve(text: &str, default_port: u16) -> Result<Vec<SocketAddr>, String> {
    use std::net::ToSocketAddrs;
    let t = text.trim();
    let with_port = if t.parse::<SocketAddr>().is_ok() || t.rsplit_once(':').is_some_and(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok()) { t.to_string() } else { format!("{t}:{default_port}") };
    with_port.to_socket_addrs().map(|a| a.collect()).map_err(|e| format!("can't find {t}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites_carry_addresses_and_the_password() {
        let inv = Invite { addrs: vec!["192.168.1.20:47800".parse().unwrap(), "[2001:db8::7]:5000".parse().unwrap()], password: password() };
        let code = inv.code();
        assert!(code.starts_with("daw-"));
        assert_eq!(Invite::parse(&code), Some(inv.clone()));
        assert_eq!(Invite::parse(&code.to_uppercase().replacen("DAW-", "daw-", 1)), Some(inv));
        assert_eq!(password().len(), 19);
        assert_ne!(password(), password());
    }

    #[test]
    fn messages_split_and_join_whole() {
        let mut buf = encode(&Msg::Bye, b"tail");
        buf.extend(encode(&Msg::Need { paths: vec!["a.wav".into()] }, &[]));
        let (m, bin) = decode(&mut buf).unwrap().unwrap();
        assert!(matches!(m, Msg::Bye) && bin == b"tail");
        let half = buf.split_off(buf.len() / 2);
        assert!(decode(&mut buf).unwrap().is_none());
        buf.extend(half);
        assert!(matches!(decode(&mut buf).unwrap().unwrap().0, Msg::Need { .. }));
    }

    #[test]
    fn a_wrong_password_is_turned_away() {
        let (tx, rx) = mpsc::channel();
        let wake: Waker = Arc::new(|| {});
        let dir = daw_core::scratch::path("daw-net-test");
        let l = host(0, "right", Sink { dir: dir.clone(), named: true }, tx.clone(), wake.clone()).unwrap();
        let addr: SocketAddr = (Ipv4Addr::LOCALHOST, l.port).into();
        let hello = Hello { name: "Guest".into(), version: super::super::proto::VERSION, plugins: Vec::new() };
        join(vec![addr], "wrong", hello.clone(), Sink { dir: dir.clone(), named: false }, tx.clone(), wake.clone());
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Event::Failed(_)));
        join(vec![addr], "right", hello, Sink { dir, named: false }, tx, wake);
        let mut joined = false;
        for _ in 0..2 {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Event::Joined { hello, .. } => joined = hello.name == "Guest",
                Event::Connected { .. } => {}
                _ => panic!("unexpected"),
            }
        }
        assert!(joined);
    }
}
