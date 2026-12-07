//! Mackie's HUI, as Pro Tools surfaces speak it, behaving as REAPER's "HUI (partial)" surface
//! and going a little further where it stops.
//!
//! HUI's switches sit in zones of up to eight ports: the device sends `B0 0F zone` then
//! `B0 2F port` (bit 6 set when pressed), and the host lights a switch's LED with `B0 0C zone`
//! then `B0 2C port`. Zones 0 to 7 are the strips (port 0 the fader's touch, then select,
//! mute, solo, auto, the V-pot's press, insert and record). Faders are `B0 0k` high and
//! `B0 2k` low, V-pots `B0 4k` steps (bit 6 the way) with their rings at `B0 1k`, the meters
//! polyphonic pressure, and the displays SysEx under `F0 00 00 66 05 00`: `10` a strip's four
//! characters, `11` the time display and `12` the main display, ten characters a zone. The host
//! pings with `90 00 00` each second. What each switch does follows REAPER's csurf_babyhui,
//! from its SDK (LGPL); the code is our own (docs/LICENSING.md says more).

use super::model::Position;
use super::{Act, Link, Out, Surface, View};

const CC: u8 = 0xB0;
const ZONE_IN: u8 = 0x0F;
const PORT_IN: u8 = 0x2F;
const ZONE_OUT: u8 = 0x0C;
const PORT_OUT: u8 = 0x2C;
const FADER_HIGH: u8 = 0x00;
const FADER_LOW: u8 = 0x20;
const VPOT: u8 = 0x40;
const RING: u8 = 0x10;
const JOG: u8 = 0x0D;
const HEAD: [u8; 6] = [0xF0, 0x00, 0x00, 0x66, 0x05, 0x00];
const SCRIBBLE: u8 = 0x10;
const TIME: u8 = 0x11;
const MAIN: u8 = 0x12;

const TOUCH: u8 = 0;
const SELECT: u8 = 1;
const MUTE: u8 = 2;
const SOLO: u8 = 3;
const AUTO: u8 = 4;
const VSEL: u8 = 5;
const REC: u8 = 7;

/// The zone of the bank and channel switches: channel left, bank left, channel right and
/// bank right.
const BANKS: u8 = 0x0A;
/// REAPER takes this zone's third switch for flip, as a Yamaha DM2000 has it.
const ASSIGN: u8 = 0x0B;
const FLIP: u8 = 2;
/// And this zone's fourth for following the mixer's tracks.
const ASSIGN_2: u8 = 0x0C;
const GLOBAL: u8 = 3;
const KEYS: u8 = 0x08;
const UNDO: u8 = 3;
const SAVE: u8 = 7;
const TRANSPORT: u8 = 0x0E;
const REWIND: u8 = 1;
const FORWARD: u8 = 2;
const STOP: u8 = 3;
const PLAY: u8 = 4;
const RECORD: u8 = 5;
const TRANSPORT_2: u8 = 0x0F;
const RTZ: u8 = 0;
const END: u8 = 1;
const LOOP: u8 = 3;
const TIME_LEDS: u8 = 0x16;
const BEATS_LED: u8 = 2;

const ZONES: usize = 0x1E;
/// How often the host pings.
const PING: f64 = 1.0;
const FINE: f32 = 1.0 / 200.0;

/// A HUI's half of the conversation.
pub struct Hui {
    open: bool,
    now: f64,
    pinged: f64,
    flip: bool,
    /// The zone its last switch message named.
    zone: Option<u8>,
    /// Each fader's high seven bits, waiting for the low.
    high: [u8; 8],
    touched: [bool; 8],
    leds: [[Option<bool>; 8]; ZONES],
    faders: [Option<u16>; 8],
    rings: [Option<u8>; 8],
    meters: [[Option<u8>; 2]; 8],
    scribbles: [Option<[u8; 4]>; 8],
    main: [Option<[u8; 10]>; 8],
    time: Option<[u8; 8]>,
}

impl Default for Hui {
    fn default() -> Self {
        Hui { open: false, now: 0.0, pinged: f64::NEG_INFINITY, flip: false, zone: None, high: [0; 8], touched: [false; 8], leds: [[None; 8]; ZONES], faders: [None; 8], rings: [None; 8], meters: [[None; 2]; 8], scribbles: [None; 8], main: [None; 8], time: None }
    }
}

fn sysex(out: &mut Out, command: u8, data: &[u8]) {
    let m = out.open();
    m.extend_from_slice(&HEAD);
    m.push(command);
    m.extend(data.iter().map(|b| b & 0x7F));
    m.push(0xF7);
    out.end();
}

/// `text` as `N` display characters, printable ASCII, padded with spaces.
fn chars<const N: usize>(text: &str) -> [u8; N] {
    let mut b = [b' '; N];
    for (b, c) in b.iter_mut().zip(text.chars()) {
        *b = if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' };
    }
    b
}

/// The time display's eight digits, right to left as HUI takes them, each 0 to 9 with 0x10
/// for the point after it: bars, beats and thousandths of a beat.
fn digits(at: &Position) -> [u8; 8] {
    let mut d = [0u8; 8];
    let [bar, beat, ticks] = at.bbt();
    let all = [bar / 100, bar / 10, bar, beat / 10, beat, ticks / 100, ticks / 10, ticks];
    for (k, n) in all.into_iter().enumerate() {
        d[7 - k] = (n % 10) as u8 | if k == 2 || k == 4 { 0x10 } else { 0 };
    }
    d
}

impl Hui {
    fn led(&mut self, out: &mut Out, zone: u8, port: u8, on: bool) {
        let at = &mut self.leds[zone as usize][port as usize];
        if *at != Some(on) {
            *at = Some(on);
            out.push(&[CC, ZONE_OUT, zone]);
            out.push(&[CC, PORT_OUT, port | if on { 0x40 } else { 0 }]);
        }
    }

    fn forget(&mut self) {
        let fresh = Hui::default();
        (self.leds, self.faders, self.rings, self.meters, self.scribbles, self.main, self.time) = (fresh.leds, fresh.faders, fresh.rings, fresh.meters, fresh.scribbles, fresh.main, fresh.time);
    }

    /// A switch pressed or let go.
    fn switch(&mut self, zone: u8, port: u8, down: bool, view: &View, acts: &mut Vec<Act>) {
        let mut cmd = |id: &'static str| acts.push(Act::Command(id));
        match (zone, port) {
            (0..=7, TOUCH) => {
                self.touched[zone as usize] = down;
                acts.push(Act::Touch(Some(zone as usize), down));
            }
            _ if !down => {}
            (0..=7, SELECT) => acts.push(Act::SelectToggle(zone as usize)),
            (0..=7, MUTE) => acts.push(Act::Mute(Some(zone as usize))),
            (0..=7, SOLO) => acts.push(Act::Solo(Some(zone as usize))),
            (0..=7, AUTO | VSEL) if self.flip => acts.push(Act::SetVolume(Some(zone as usize), 0.0)),
            (0..=7, AUTO | VSEL) => acts.push(Act::SetPan(Some(zone as usize), 0.0)),
            (0..=7, REC) => acts.push(Act::Arm(Some(zone as usize))),
            (BANKS, 0..=3) => {
                let by = if port >= 2 { 1 } else { -1 };
                acts.push(if port & 1 == 1 { Act::Bank(by) } else { Act::Channel(by) });
            }
            (ASSIGN, FLIP) => acts.push(Act::Flip),
            (ASSIGN_2, GLOBAL) => acts.push(Act::GlobalView),
            (KEYS, UNDO) => cmd("undo"),
            (KEYS, SAVE) => cmd("save"),
            (TRANSPORT, REWIND) => cmd("rewind"),
            (TRANSPORT, FORWARD) => cmd("forward"),
            (TRANSPORT, STOP) => cmd("stop"),
            (TRANSPORT, PLAY) if !view.transport().playing => cmd("play-pause"),
            (TRANSPORT, RECORD) => cmd("record"),
            (TRANSPORT_2, RTZ) => cmd("go-start"),
            (TRANSPORT_2, END) => cmd("go-end"),
            (TRANSPORT_2, LOOP) => cmd("loop"),
            _ => {}
        }
    }
}

impl Surface for Hui {
    fn open(&mut self, _out: &mut Out) {
        self.open = true;
        self.forget();
        self.pinged = f64::NEG_INFINITY;
    }

    fn receive(&mut self, m: &[u8], view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        let [status, n, v] = *m else { return };
        if status & 0xF0 != CC {
            return;
        }
        match n {
            ZONE_IN => self.zone = Some(v & 0x7F),
            PORT_IN => {
                if let Some(zone) = self.zone {
                    self.switch(zone, v & 0x0F, v & 0x40 != 0, view, acts);
                }
            }
            n if (FADER_HIGH..FADER_HIGH + 8).contains(&n) => self.high[n as usize] = v & 0x7F,
            n if (FADER_LOW..FADER_LOW + 8).contains(&n) => {
                let k = (n - FADER_LOW) as usize;
                let value = (self.high[k] as u16) << 7 | (v & 0x7F) as u16;
                self.faders[k] = Some(value);
                let at = value as f32 / 16383.0;
                acts.push(if self.flip { Act::SetPan(Some(k), at * 2.0 - 1.0) } else { Act::SetVolume(Some(k), super::fader_db(at)) });
            }
            n if (VPOT..VPOT + 8).contains(&n) => {
                let k = (n - VPOT) as usize;
                let steps = (v & 0x3F) as f32 * if v & 0x40 != 0 { 1.0 } else { -1.0 };
                acts.push(if self.flip { Act::Volume(Some(k), steps * FINE) } else { Act::Pan(Some(k), steps / 63.0) });
            }
            JOG => {
                let steps = if v & 0x40 != 0 { -((v & 0x3F) as i32) } else { (v & 0x3F) as i32 };
                if steps != 0 {
                    acts.push(Act::Jog(steps, false));
                }
            }
            _ => {}
        }
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        if !self.open {
            return;
        }
        if self.now - self.pinged >= PING {
            self.pinged = self.now;
            out.push(&[0x90, 0x00, 0x00]);
        }
        let mut main_top = [b' '; 40];
        let mut main_bottom = [b' '; 40];
        for k in 0..8 {
            let s = view.strip(k);
            let z = k as u8;
            if !self.touched[k] {
                let v = s.map_or(0, |s| (if self.flip { (s.pan + 1.0) / 2.0 } else { crate::kit::scale::fill(s.db) }.clamp(0.0, 1.0) * 16383.0).round() as u16);
                if self.faders[k] != Some(v) {
                    self.faders[k] = Some(v);
                    out.push(&[CC, FADER_HIGH + z, (v >> 7) as u8]);
                    out.push(&[CC, FADER_LOW + z, (v & 0x7F) as u8]);
                }
            }
            let ring = s.map_or(0, |s| {
                let at = if self.flip { crate::kit::scale::fill(s.db) } else { (s.pan + 1.0) / 2.0 };
                1 + (((at.clamp(0.0, 1.0) * 127.0).round() as u32 * 11) >> 7) as u8
            });
            if self.rings[k] != Some(ring) {
                self.rings[k] = Some(ring);
                out.push(&[CC, RING + z, ring]);
            }
            let (selected, mute, solo, armed) = s.map_or((false, false, false, false), |s| (s.selected, s.mute, s.solo, s.armed));
            self.led(out, z, SELECT, selected);
            self.led(out, z, MUTE, mute);
            self.led(out, z, SOLO, solo);
            self.led(out, z, REC, armed);
            let name: [u8; 4] = chars(s.map_or("", |s| s.name.as_str()));
            if self.scribbles[k] != Some(name) {
                self.scribbles[k] = Some(name);
                let mut data = [z, 0, 0, 0, 0];
                data[1..].copy_from_slice(&name);
                sysex(out, SCRIBBLE, &data);
            }
            for side in 0..2 {
                let level = s.map_or(0, |s| {
                    let db = daw_core::mix::gain_to_db(s.meter[side]);
                    if db >= 0.0 { 12 } else if db.is_nan() || db < -60.0 { 0 } else { ((db + 60.0) * 12.0 / 60.0) as u8 }
                });
                if self.meters[k][side] != Some(level) {
                    self.meters[k][side] = Some(level);
                    out.push(&[0xA0, z, (side as u8) << 4 | level]);
                }
            }
            if let Some(s) = s {
                main_top[k * 5..k * 5 + 4].copy_from_slice(&chars::<4>(&s.name));
                let mut cell = std::io::Cursor::new(&mut main_bottom[k * 5..k * 5 + 5]);
                let _ = if s.db <= daw_core::mix::MIN_DB || !s.db.is_finite() { std::io::Write::write_all(&mut cell, b"-inf") } else { std::io::Write::write_fmt(&mut cell, format_args!("{:.1}", s.db)) };
            }
        }
        for (zone, text) in main_top.chunks(10).chain(main_bottom.chunks(10)).enumerate() {
            let text: [u8; 10] = text.try_into().expect("ten characters a zone");
            if self.main[zone] != Some(text) {
                self.main[zone] = Some(text);
                let mut data = [zone as u8; 11];
                data[1..].copy_from_slice(&text);
                sysex(out, MAIN, &data);
            }
        }
        let t = *view.transport();
        let time = digits(&view.model.position);
        if self.time != Some(time) {
            self.time = Some(time);
            sysex(out, TIME, &time);
        }
        self.led(out, TIME_LEDS, BEATS_LED, true);
        self.led(out, TRANSPORT, PLAY, t.playing);
        self.led(out, TRANSPORT, STOP, !t.playing);
        self.led(out, TRANSPORT, RECORD, t.recording);
        self.led(out, TRANSPORT_2, LOOP, t.looping);
        self.led(out, ASSIGN, FLIP, self.flip);
    }

    fn close(&mut self, out: &mut Out) {
        if self.open {
            for k in 0..8u8 {
                sysex(out, SCRIBBLE, &[k, b' ', b' ', b' ', b' ']);
            }
        }
        self.open = false;
    }

    fn tick(&mut self, t: f64, _acts: &mut Vec<Act>) {
        self.now = t;
    }

    fn link(&mut self, link: &Link) {
        if self.flip != link.flip {
            self.flip = link.flip;
            self.faders = [None; 8];
            self.rings = [None; 8];
        }
    }
}

#[cfg(test)]
mod tests;
