//! An OSC surface's UDP socket, on threads of its own: one waits for packets and hands them to
//! the UI thread, the other sends what the UI thread has for the device. Feedback goes to the
//! device's address, or with none to wherever packets last came from; when that changes, the
//! last of every address is sent again so a device that just appeared shows everything.

use super::midi_port::{Event, Port, ToDevice};
use super::osc::packet;
use rune_ui::Waker;
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Listen on `listen` on every interface, sending feedback to `host` on `send`.
#[cfg_attr(test, allow(dead_code))]
pub fn open(listen: u16, host: Option<String>, send: u16, wake: Option<Waker>) -> Port {
    Port::spawn(move |rx, tx| match bind(SocketAddr::from(([0, 0, 0, 0], listen))) {
        Ok(socket) => run(socket, host, send, rx, tx, wake),
        Err(e) => {
            let _ = tx.send(Event::Failed(e));
            if let Some(w) = &wake {
                w();
            }
        }
    })
}

/// Bind `at`, waiting a moment for a surface that's closing to let go of it.
pub(crate) fn bind(at: SocketAddr) -> Result<UdpSocket, String> {
    let until = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match UdpSocket::bind(at) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Couldn't listen on UDP port {}: {e}", at.port())),
        }
    }
}

/// Talk to the device over `socket` until the UI thread says stop.
pub(crate) fn run(socket: UdpSocket, host: Option<String>, send: u16, rx: Receiver<ToDevice>, tx: Sender<Event>, wake: Option<Waker>) {
    let notify = |tx: &Sender<Event>, e: Event| {
        let _ = tx.send(e);
        if let Some(w) = &wake {
            w();
        }
    };
    let fixed = match host.as_deref().map(|h| (h, send).to_socket_addrs().map_err(|e| e.to_string()).and_then(|mut a| a.next().ok_or_else(|| "no address".into()))) {
        Some(Err(e)) => return notify(&tx, Event::Failed(format!("Couldn't find the OSC device {}: {e}", host.unwrap_or_default()))),
        Some(Ok(a)) => Some(a),
        None => None,
    };
    let Ok(reader) = socket.try_clone() else { return notify(&tx, Event::Failed("Couldn't read the OSC socket".into())) };
    let _ = reader.set_read_timeout(Some(Duration::from_millis(200)));
    let stop = Arc::new(AtomicBool::new(false));
    let (peer_tx, peers) = std::sync::mpsc::channel();
    let listening = {
        let (stop, tx, wake) = (stop.clone(), tx.clone(), wake.clone());
        std::thread::Builder::new().name("surface osc in".into()).spawn(move || {
            let mut buf = vec![0u8; 65536];
            while !stop.load(Ordering::Relaxed) {
                let Ok((n, from)) = reader.recv_from(&mut buf) else { continue };
                let _ = peer_tx.send(from);
                let _ = tx.send(Event::Message(buf[..n].to_vec()));
                if let Some(w) = &wake {
                    w();
                }
            }
        })
    };
    if listening.is_err() {
        return notify(&tx, Event::Failed("Couldn't start the OSC surface's thread".into()));
    }
    notify(&tx, Event::Opened);
    let mut peer: Option<SocketAddr> = None;
    let mut latest: HashMap<String, Vec<u8>> = HashMap::new();
    loop {
        let got = rx.recv_timeout(Duration::from_millis(100));
        let mut moved = false;
        while let Ok(p) = peers.try_recv() {
            let p = SocketAddr::new(p.ip(), send);
            moved |= peer != Some(p);
            peer = Some(p);
        }
        let to = fixed.or(peer);
        if moved
            && fixed.is_none()
            && let Some(to) = to
        {
            for m in latest.values() {
                let _ = socket.send_to(m, to);
            }
        }
        match got {
            Ok(ToDevice::Send(out)) => {
                for m in out.messages() {
                    if let Some(to) = to {
                        let _ = socket.send_to(m, to);
                    }
                    if let Some(a) = packet::address(m) {
                        match latest.get_mut(a) {
                            Some(v) => {
                                v.clear();
                                v.extend_from_slice(m);
                            }
                            None => {
                                latest.insert(a.to_string(), m.to_vec());
                            }
                        }
                    }
                }
            }
            Ok(ToDevice::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    stop.store(true, Ordering::Relaxed);
    if let Ok(h) = listening {
        let _ = h.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::Out;

    fn wait(port: &Port, until: impl Fn(&Event) -> bool) -> Event {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(e) = port.take() {
                if until(&e) {
                    return e;
                }
            } else if std::time::Instant::now() > end {
                panic!("nothing came");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn packets_come_in_and_feedback_goes_back_to_the_sender_on_loopback() {
        let socket = bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let ours = socket.local_addr().unwrap();
        let device = UdpSocket::bind("127.0.0.1:0").unwrap();
        device.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let send = device.local_addr().unwrap().port();
        let port = Port::spawn(move |rx, tx| run(socket, None, send, rx, tx, None));
        assert_eq!(wait(&port, |_| true), Event::Opened);
        let mut out = Out::default();
        let mut m = Vec::new();
        packet::write(&mut m, "/track/1/name", Some(packet::Arg::Str("Kick")));
        out.push(&m);
        port.send(out);
        let mut play = Vec::new();
        packet::write(&mut play, "/play", Some(packet::Arg::Float(1.0)));
        device.send_to(&play, ours).unwrap();
        assert_eq!(wait(&port, |e| matches!(e, Event::Message(_))), Event::Message(play.clone()));
        let mut buf = [0u8; 1500];
        let (n, _) = device.recv_from(&mut buf).expect("what was sent before the device appeared goes to it");
        assert_eq!(packet::address(&buf[..n]), Some("/track/1/name"));
        if let Some(h) = port.close() {
            h.join().unwrap();
        }
    }
}
