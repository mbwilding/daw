//! MIDI sent to external ports. The audio thread stamps each message with the audio clock;
//! this thread sends it when that audio reaches the speakers.

use crate::processor::Shared;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// A message for output `port`, due when the frame `clock` frames into the stream plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutMidi {
    pub port: u8,
    pub clock: i64,
    pub message: [u8; 3],
    /// Only bends originating on member channels use the MPE range. Ordinary
    /// global wheel data may also reach channels 2-16 via track routing.
    pub member_bend: bool,
}

impl OutMidi {
    pub fn routed(port: u8, clock: i64, mut message: [u8; 3], status: u8) -> Self {
        let member_bend = matches!(message[0], 0xE1..=0xEF);
        message[0] = status;
        Self { port, clock, message, member_bend }
    }
}

/// Queue a SysEx message for output `port`: a head with status `F0` and the byte count, then
/// the bytes three to an entry, all made visible at once. Dropped whole when there's no room.
/// Never allocates.
pub fn push_sysex(ring: &mut rtrb::Producer<OutMidi>, port: u8, clock: i64, bytes: &[u8]) {
    let len = bytes.len().min(u16::MAX as usize);
    let Ok(chunk) = ring.write_chunk_uninit(1 + len.div_ceil(3)) else { return };
    let head = OutMidi { port, clock, member_bend: false, message: [0xF0, len as u8, (len >> 8) as u8] };
    let body = bytes[..len].chunks(3).map(|c| OutMidi { port, clock, member_bend: false, message: [c[0], c.get(1).copied().unwrap_or(0), c.get(2).copied().unwrap_or(0)] });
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
    config: daw_core::settings::MpePorts,
    ranges: Arc<[AtomicU8; 256]>,
}

/// Output ports that can be opened.
pub fn available() -> Vec<String> {
    let Ok(out) = midir::MidiOutput::new("daw") else { return Vec::new() };
    out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
}

impl Sender {
    pub fn spawn(shared: Arc<Shared>, rate: f64, mut ring: rtrb::Consumer<OutMidi>) -> (Sender, std::thread::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel::<(u8, midir::MidiOutputConnection)>();
        let ranges = Arc::new(std::array::from_fn(|_| AtomicU8::new(48)));
        let active = ranges.clone();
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
                                if e.member_bend {
                                    let range = active[e.port as usize].load(Ordering::Relaxed);
                                    let scaled = daw_core::expression::scale_bend(e.message, daw_core::expression::PITCH_RANGE as u8, range);
                                    let _ = c.send(&scaled);
                                } else if e.message[0] & 0xF0 == 0xD0 {
                                    let _ = c.send(&bytes[..2]);
                                } else {
                                    let _ = c.send(bytes);
                                }
                            }
                            false
                        });
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
            .expect("spawn the MIDI output thread");
        (Sender { ports: tx, names: Vec::new(), config: Default::default(), ranges }, handle)
    }

    /// A sender that knows `names` as already open, for tests.
    #[cfg(test)]
    pub fn fake(names: Vec<String>) -> Sender {
        Sender { ports: mpsc::channel().0, names, config: Default::default(), ranges: Arc::new(std::array::from_fn(|_| AtomicU8::new(48))) }
    }

    pub fn configure(&mut self, config: &daw_core::settings::MpePorts) {
        self.config.clone_from(config);
        for (i, name) in self.names.iter().enumerate() {
            self.ranges[i].store(config.output_range(name), Ordering::Relaxed);
        }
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
        self.ranges[i as usize].store(self.config.output_range(name), Ordering::Relaxed);
        self.ports.send((i, conn)).ok()?;
        self.names.push(name.to_string());
        Some(i)
    }
}

#[test]
fn a_routed_global_wheel_stays_global_on_an_external_member_channel() {
    let wheel = OutMidi::routed(0, 0, [0xE0, 0, 96], 0xE2);
    let member = OutMidi::routed(0, 0, [0xE2, 0, 96], 0xE2);
    assert_eq!(wheel.message, member.message);
    assert!(!wheel.member_bend);
    assert!(member.member_bend);
    let mut sender = Sender::fake(vec!["Keyboard".into(), "Synth".into()]);
    let mut settings = daw_core::settings::MpePorts::default();
    settings.outputs.insert("Synth".into(), 12);
    sender.configure(&settings);
    assert_eq!(sender.ranges[0].load(Ordering::Relaxed), 48);
    assert_eq!(sender.ranges[1].load(Ordering::Relaxed), 12);
}
