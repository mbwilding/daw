//! A control surface's MIDI ports, on a thread of their own. What the device sends reaches the
//! UI thread over a channel and wakes it; what the UI thread has for the device goes the other
//! way. A port another program holds fails here as a message, never as a hang on the UI thread.

use rune_ui::Waker;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

/// Messages for a device, each a whole MIDI message, kept end to end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Out {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl Out {
    pub fn push(&mut self, message: &[u8]) {
        self.bytes.extend_from_slice(message);
        self.end();
    }

    /// The bytes to write the next message into, finished by [`Out::end`].
    pub fn open(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }

    pub fn end(&mut self) {
        if self.ends.last() != Some(&self.bytes.len()) {
            self.ends.push(self.bytes.len());
        }
    }

    pub fn messages(&self) -> impl Iterator<Item = &[u8]> {
        let mut from = 0;
        self.ends.iter().map(move |&end| {
            let m = &self.bytes[from..end];
            from = end;
            m
        })
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
}

/// What a port's thread tells the UI thread.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Opened,
    Failed(String),
    Message(Vec<u8>),
}

pub(crate) enum ToDevice {
    Send(Out),
    Stop,
}

/// A surface's open MIDI ports, by way of their thread.
pub struct Port {
    tx: Sender<ToDevice>,
    rx: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Port {
    /// Open the input and output named, each optional, on a new thread.
    #[cfg_attr(test, allow(dead_code))]
    pub fn open(input: Option<String>, output: Option<String>, wake: Option<Waker>) -> Port {
        Port::spawn(move |from_ui, to_ui| run(input, output, from_ui, to_ui, wake))
    }

    /// A port whose device is talked to by `body` on a new thread, as each transport does.
    pub(crate) fn spawn(body: impl FnOnce(Receiver<ToDevice>, Sender<Event>) + Send + 'static) -> Port {
        let (tx, from_ui) = mpsc::channel();
        let (to_ui, rx) = mpsc::channel();
        let failed = to_ui.clone();
        let thread = std::thread::Builder::new().name("surface".into()).spawn(move || body(from_ui, to_ui)).ok();
        if thread.is_none() {
            let _ = failed.send(Event::Failed("Couldn't start the surface's thread".into()));
        }
        Port { tx, rx, thread }
    }

    pub fn send(&self, out: Out) {
        if !out.is_empty() {
            let _ = self.tx.send(ToDevice::Send(out));
        }
    }

    /// The next thing the thread has said, if any.
    pub fn take(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }

    /// Close the ports once what was sent has gone, giving back the thread to wait for.
    pub fn close(mut self) -> Option<JoinHandle<()>> {
        let _ = self.tx.send(ToDevice::Stop);
        self.thread.take()
    }

    /// A port with no device behind it, and the end a test plays the device from.
    #[cfg(test)]
    pub fn fake() -> (Port, Device) {
        let (tx, sent) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        (Port { tx, rx, thread: None }, Device { events, sent })
    }
}

/// The device's end of a fake port, for tests.
#[cfg(test)]
pub struct Device {
    pub events: Sender<Event>,
    sent: Receiver<ToDevice>,
}

#[cfg(test)]
impl Device {
    /// Every message sent to the device since the last call.
    pub fn take(&self) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        while let Ok(m) = self.sent.try_recv() {
            if let ToDevice::Send(out) = m {
                all.extend(out.messages().map(<[u8]>::to_vec));
            }
        }
        all
    }

    pub fn say(&self, message: &[u8]) {
        let _ = self.events.send(Event::Message(message.to_vec()));
    }
}

#[cfg_attr(test, allow(dead_code))]
fn run(input: Option<String>, output: Option<String>, rx: Receiver<ToDevice>, tx: Sender<Event>, wake: Option<Waker>) {
    let notify = |e: Event| {
        let _ = tx.send(e);
        if let Some(w) = &wake {
            w();
        }
    };
    let held = match input.as_deref().map(|name| open_input(name, tx.clone(), wake.clone())).transpose() {
        Ok(c) => c,
        Err(e) => return notify(Event::Failed(e)),
    };
    let mut out = match output.as_deref().map(open_output).transpose() {
        Ok(c) => c,
        Err(e) => return notify(Event::Failed(e)),
    };
    notify(Event::Opened);
    while let Ok(m) = rx.recv() {
        match m {
            ToDevice::Send(batch) => {
                if let Some(c) = out.as_mut() {
                    for message in batch.messages() {
                        let _ = c.send(message);
                    }
                }
            }
            ToDevice::Stop => break,
        }
    }
    drop(held);
}

#[cfg_attr(test, allow(dead_code))]
fn open_input(name: &str, tx: Sender<Event>, wake: Option<Waker>) -> Result<midir::MidiInputConnection<()>, String> {
    let mut input = midir::MidiInput::new("daw surface").map_err(|e| e.to_string())?;
    input.ignore(midir::Ignore::TimeAndActiveSense);
    let port = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| n == name)).ok_or_else(|| format!("{name} isn't connected"))?;
    input
        .connect(
            &port,
            "daw-surface-in",
            move |_, bytes, _| {
                let _ = tx.send(Event::Message(bytes.to_vec()));
                if let Some(w) = &wake {
                    w();
                }
            },
            (),
        )
        .map_err(|_| format!("Couldn't open the MIDI input {name}: another program may be using it"))
}

#[cfg_attr(test, allow(dead_code))]
fn open_output(name: &str) -> Result<midir::MidiOutputConnection, String> {
    let output = midir::MidiOutput::new("daw surface").map_err(|e| e.to_string())?;
    let port = output.ports().into_iter().find(|p| output.port_name(p).is_ok_and(|n| n == name)).ok_or_else(|| format!("{name} isn't connected"))?;
    output.connect(&port, "daw-surface-out").map_err(|_| format!("Couldn't open the MIDI output {name}: another program may be using it"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_keeps_each_message_whole() {
        let mut out = Out::default();
        out.push(&[0xBF, 1, 4]);
        out.open().extend_from_slice(&[0xF0, 1, 2, 0xF7]);
        out.end();
        out.end();
        assert_eq!(out.messages().collect::<Vec<_>>(), [&[0xBF, 1, 4][..], &[0xF0, 1, 2, 0xF7]]);
        let (port, device) = Port::fake();
        port.send(out);
        port.send(Out::default());
        assert_eq!(device.take().len(), 2, "an empty batch sends nothing");
    }
}
