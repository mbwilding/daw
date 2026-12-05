//! MIDI sent to external ports. The audio thread stamps each message with the audio clock;
//! this thread sends it when that audio reaches the speakers.

use crate::processor::Shared;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

/// A message for output `port`, due when the frame `clock` frames into the stream plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutMidi {
    pub port: u8,
    pub clock: i64,
    pub message: [u8; 3],
}

/// Queue a SysEx message for output `port`: a head with status `F0` and the byte count, then
/// the bytes three to an entry, all made visible at once. Dropped whole when there's no room.
/// Never allocates.
pub fn push_sysex(ring: &mut rtrb::Producer<OutMidi>, port: u8, clock: i64, bytes: &[u8]) {
    let len = bytes.len().min(u16::MAX as usize);
    let Ok(chunk) = ring.write_chunk_uninit(1 + len.div_ceil(3)) else { return };
    let head = OutMidi { port, clock, message: [0xF0, len as u8, (len >> 8) as u8] };
    let body = bytes[..len].chunks(3).map(|c| OutMidi { port, clock, message: [c[0], c.get(1).copied().unwrap_or(0), c.get(2).copied().unwrap_or(0)] });
    chunk.fill_from_iter(std::iter::once(head).chain(body));
}

/// Take the next message from the ring with the bytes to send: a SysEx one gathered whole.
fn pop(ring: &mut rtrb::Consumer<OutMidi>) -> Option<(OutMidi, Vec<u8>)> {
    let e = ring.pop().ok()?;
    if e.message[0] != 0xF0 {
        return Some((e, e.message.to_vec()));
    }
    let len = e.message[1] as usize | (e.message[2] as usize) << 8;
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        let Ok(c) = ring.pop() else { break };
        bytes.extend_from_slice(&c.message[..(len - bytes.len()).min(3)]);
    }
    Some((e, bytes))
}

pub struct Sender {
    ports: mpsc::Sender<(u8, midir::MidiOutputConnection)>,
    names: Vec<String>,
}

/// Output ports that can be opened.
pub fn available() -> Vec<String> {
    let Ok(out) = midir::MidiOutput::new("daw") else { return Vec::new() };
    out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
}

impl Sender {
    pub fn spawn(shared: Arc<Shared>, rate: f64, mut ring: rtrb::Consumer<OutMidi>) -> (Sender, std::thread::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel::<(u8, midir::MidiOutputConnection)>();
        let handle = std::thread::Builder::new()
            .name("midi-out".into())
            .spawn(move || {
                let mut conns: Vec<Option<midir::MidiOutputConnection>> = Vec::new();
                let mut pending: Vec<(OutMidi, Vec<u8>)> = Vec::with_capacity(1024);
                while !shared.stop.load(Ordering::Relaxed) {
                    while let Ok((i, c)) = rx.try_recv() {
                        let i = i as usize;
                        if conns.len() <= i {
                            conns.resize_with(i + 1, || None);
                        }
                        conns[i] = Some(c);
                    }
                    while let Some(e) = pop(&mut ring) {
                        pending.push(e);
                    }
                    if !pending.is_empty() {
                        let now = shared.epoch.elapsed().as_nanos() as i64;
                        let anchor = shared.out_anchor.get();
                        pending.retain(|(e, bytes)| {
                            let due = anchor.map_or(now, |(clock, wall)| wall as i64 + ((e.clock - clock) as f64 * 1e9 / rate) as i64);
                            if due > now + 500_000 {
                                return true;
                            }
                            if let Some(Some(c)) = conns.get_mut(e.port as usize) {
                                let _ = c.send(bytes);
                            }
                            false
                        });
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
            .expect("spawn the MIDI output thread");
        (Sender { ports: tx, names: Vec::new() }, handle)
    }

    /// A sender that knows `names` as already open, for tests.
    #[cfg(test)]
    pub fn fake(names: Vec<String>) -> Sender {
        Sender { ports: mpsc::channel().0, names }
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    /// The index of output `name`, opening it the first time.
    pub fn port(&mut self, name: &str) -> Option<u8> {
        if let Some(i) = self.names.iter().position(|n| n == name) {
            return Some(i as u8);
        }
        if self.names.len() >= u8::MAX as usize {
            return None;
        }
        let out = midir::MidiOutput::new("daw").ok()?;
        let port = out.ports().into_iter().find(|p| out.port_name(p).is_ok_and(|n| n == name))?;
        let conn = out.connect(&port, "daw-out").ok()?;
        let i = self.names.len() as u8;
        self.ports.send((i, conn)).ok()?;
        self.names.push(name.to_string());
        Some(i)
    }
}
