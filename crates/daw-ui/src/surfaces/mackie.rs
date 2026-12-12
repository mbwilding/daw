//! Mackie Control Universal and its extender, behaving as REAPER's surfaces of those names.
//!
//! The protocol is Mackie's own, published with the MCU and spoken by many controllers: notes
//! on channel 1 are buttons (velocity 127 pressed, 0 let go) and their LEDs, pitch bend on
//! channels 1 to 9 the motor faders, CC 16 to 23 the V-pots (bit 6 the way, the rest how far)
//! and CC 48 to 55 their LED rings, CC 60 the jog wheel, CC 64 to 75 the time and assignment
//! displays, channel pressure the meters, and SysEx under `F0 00 00 66 14` (`15` for the
//! extender) the two-line display and the meters' mode. What each button does follows REAPER's
//! csurf_mcu, from its SDK (LGPL); the code is our own (docs/LICENSING.md says more).
//!
//! Where REAPER leaves a button to its action list, ours does something useful instead: Send
//! steps the V-pots through each track's sends, Plug-in turns them over to the selected
//! track's focused effect, and EQ to its first EQ. Any button can be mapped to a command.

use super::generic_midi::Mapped;
use super::model::{Position, Transport};
use super::{Act, Link, Out, Surface, View};
use daw_core::control_surface::{ControlSurface, SurfaceTracks};
use daw_core::timecode::TimeUnit;
use std::io::Write as _;

const NOTE: u8 = 0x90;
const CC: u8 = 0xB0;

const REC: u8 = 0x00;
const SOLO: u8 = 0x08;
const MUTE: u8 = 0x10;
const SELECT: u8 = 0x18;
const VPOT_PUSH: u8 = 0x20;
const ASSIGN_SEND: u8 = 0x29;
const ASSIGN_PAN: u8 = 0x2A;
const ASSIGN_PLUGIN: u8 = 0x2B;
const ASSIGN_EQ: u8 = 0x2C;
const BANK_LEFT: u8 = 0x2E;
const CHANNEL_RIGHT: u8 = 0x31;
const CHANNEL_LEFT: u8 = 0x30;
const FLIP: u8 = 0x32;
const GLOBAL: u8 = 0x33;
const SMPTE_BEATS: u8 = 0x35;
const F1: u8 = 0x36;
const SHIFT: u8 = 0x46;
const ALT: u8 = 0x49;
const READ: u8 = 0x4A;
const WRITE: u8 = 0x4B;
const TRIM: u8 = 0x4C;
const TOUCH: u8 = 0x4D;
const LATCH: u8 = 0x4E;
const SAVE: u8 = 0x50;
const UNDO: u8 = 0x51;
const MARKER: u8 = 0x54;
const CYCLE: u8 = 0x56;
const CLICK: u8 = 0x59;
const SOLO_CLEAR: u8 = 0x5A;
const REWIND: u8 = 0x5B;
const FORWARD: u8 = 0x5C;
const STOP: u8 = 0x5D;
const PLAY: u8 = 0x5E;
const RECORD: u8 = 0x5F;
const UP: u8 = 0x60;
const RIGHT: u8 = 0x63;
const ZOOM: u8 = 0x64;
const SCRUB: u8 = 0x65;
const FADER_TOUCH: u8 = 0x68;
const SMPTE_LED: u8 = 0x71;
const BEATS_LED: u8 = 0x72;
const RUDE_SOLO: u8 = 0x73;

const VPOT: u8 = 0x10;
const RING: u8 = 0x30;
const JOG: u8 = 0x3C;
const DIGITS: u8 = 0x40;

const LCD: u8 = 0x12;
const METER_MODE: u8 = 0x20;
/// What REAPER sends to leave the device as it was.
const RESET: u8 = 0x08;
/// What the device sends when it starts or is reset.
const WOKE: u8 = 0x01;

const ON: u8 = 0x7F;
const BLINK: u8 = 0x01;
/// A ring's LEDs filling from the left, rather than a single dot.
const RING_WRAP: u8 = 0x20;

/// How soon a second press counts as a double press, as REAPER's 250 ms.
const DOUBLE: f64 = 0.25;
/// How often a held arrow repeats.
const REPEAT: f64 = 0.1;
/// How long the Save and Undo buttons stay lit after a press.
const SAVE_LIT: f64 = 1.0;
const UNDO_LIT: f64 = 0.15;
/// How long after a fader is moved untouched it's put back.
const REPOSITION: f64 = 0.25;
/// The quietest level the meters show, in dB, and how fast REAPER reckons they fall.
const VU_BOTTOM: f32 = 70.0;
const VU_FALL: f32 = VU_BOTTOM / 1.4;
/// How far a V-pot step moves a fader or send, and a parameter, of its travel.
const FINE: f32 = 1.0 / 200.0;
const PARAM_STEP: f32 = 1.0 / 100.0;
/// The display's width per line, and per strip.
const LINE: usize = 56;
const CELL: usize = 7;

/// What the V-pots move, chosen by the assignment buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Assign {
    Pan,
    /// A send, by its place among each track's sends.
    Send(usize),
    Plugin,
    Eq,
}

/// A Mackie Control's (or extender's) half of the conversation.
pub struct Mackie {
    extender: bool,
    open: bool,
    now: f64,
    assign: Assign,
    flip: bool,
    mixer: bool,
    /// The time display shows bars and beats rather than the transport's second clock.
    beats: bool,
    touch_only: bool,
    marker_keys: bool,
    /// Shift, Option, Control and Alt, a bit each.
    modifiers: u8,
    /// The arrows held, a bit each from Up.
    arrows: u8,
    arrow_next: f64,
    zoom: bool,
    scrub: bool,
    touched: [bool; 9],
    /// A fader moved untouched in touch-only mode: when to put the faders back.
    reposition: Option<f64>,
    last_press: Option<(u8, f64)>,
    save_lit: f64,
    undo_lit: f64,
    notes: [Option<u8>; 128],
    faders: [Option<u16>; 9],
    rings: [Option<u8>; 8],
    digits: [Option<u8>; 12],
    lcd: Option<[u8; 2 * LINE]>,
    /// Each meter's held level in dB, falling as the device's own do.
    meters: [f32; 8],
    meters_at: f64,
    mapped: Mapped,
}

impl Mackie {
    pub fn new(extender: bool) -> Self {
        Mackie {
            extender,
            open: false,
            now: 0.0,
            assign: Assign::Pan,
            flip: false,
            mixer: false,
            beats: true,
            touch_only: false,
            marker_keys: false,
            modifiers: 0,
            arrows: 0,
            arrow_next: 0.0,
            zoom: false,
            scrub: false,
            touched: [false; 9],
            reposition: None,
            last_press: None,
            save_lit: f64::NEG_INFINITY,
            undo_lit: f64::NEG_INFINITY,
            notes: [None; 128],
            faders: [None; 9],
            rings: [None; 8],
            digits: [None; 12],
            lcd: None,
            meters: [-1e5; 8],
            meters_at: 0.0,
            mapped: Mapped::default(),
        }
    }

    fn head(&self) -> [u8; 5] {
        [0xF0, 0x00, 0x00, 0x66, if self.extender { 0x15 } else { 0x14 }]
    }

    fn sysex(&self, out: &mut Out, body: &[u8]) {
        let m = out.open();
        m.extend_from_slice(&self.head());
        m.extend(body.iter().map(|b| b & 0x7F));
        m.push(0xF7);
        out.end();
    }

    /// Forget everything sent, so it all goes again.
    fn forget(&mut self) {
        self.notes = [None; 128];
        self.faders = [None; 9];
        self.rings = [None; 8];
        self.digits = [None; 12];
        self.lcd = None;
        self.meters = [-1e5; 8];
        self.mapped.forget();
    }

    fn note(&mut self, out: &mut Out, n: u8, v: u8) {
        let at = &mut self.notes[n as usize & 0x7F];
        if *at != Some(v) {
            *at = Some(v);
            out.push(&[NOTE, n, v]);
        }
    }

    fn lit(&mut self, out: &mut Out, n: u8, on: bool) {
        self.note(out, n, if on { ON } else { 0 });
    }

    fn fader(&mut self, out: &mut Out, k: usize, v: u16) {
        if self.faders[k] != Some(v) {
            self.faders[k] = Some(v);
            out.push(&[0xE0 | k as u8, (v & 0x7F) as u8, (v >> 7) as u8]);
        }
    }

    fn ring(&mut self, out: &mut Out, k: usize, v: u8) {
        if self.rings[k] != Some(v) {
            self.rings[k] = Some(v);
            out.push(&[CC, RING + k as u8, v]);
        }
    }

    fn digit(&mut self, out: &mut Out, k: usize, v: u8) {
        if self.digits[k] != Some(v) {
            self.digits[k] = Some(v);
            out.push(&[CC, DIGITS + k as u8, v]);
        }
    }

    fn press(&mut self, n: u8, view: &View, acts: &mut Vec<Act>) {
        let double = self.last_press.is_some_and(|(b, at)| b == n && self.now - at < DOUBLE);
        self.last_press = Some((n, self.now));
        let shift = self.modifiers & 1 != 0;
        let mut cmd = |id: &'static str| acts.push(Act::Command(id));
        let slot = (n & 7) as usize;
        match n {
            REC..=0x07 => acts.push(Act::Arm(Some(slot))),
            SOLO..=0x0F if double => {
                cmd("clear-solos");
                acts.push(Act::Solo(Some(slot)));
            }
            SOLO..=0x0F => acts.push(Act::Solo(Some(slot))),
            MUTE..=0x17 => acts.push(Act::Mute(Some(slot))),
            SELECT..=0x1F if double => acts.push(Act::Select(slot)),
            SELECT..=0x1F => acts.push(Act::SelectToggle(slot)),
            VPOT_PUSH..=0x27 => match self.assign {
                Assign::Pan if self.flip => acts.push(Act::SetVolume(Some(slot), 0.0)),
                Assign::Pan => acts.push(Act::SetPan(Some(slot), 0.0)),
                _ => {}
            },
            ASSIGN_PAN => self.assign = Assign::Pan,
            ASSIGN_SEND => {
                let most = (0..8).filter_map(|k| view.strip(k)).map(|s| s.track_sends().len()).max().unwrap_or(0).max(1);
                self.assign = match self.assign {
                    Assign::Send(k) => Assign::Send((k + 1) % most),
                    _ => Assign::Send(0),
                };
            }
            ASSIGN_PLUGIN => self.assign = Assign::Plugin,
            ASSIGN_EQ => {
                self.assign = Assign::Eq;
                acts.push(Act::FxNamed("eq"));
            }
            BANK_LEFT..=CHANNEL_RIGHT => {
                let by = if n & 1 == 1 { 1 } else { -1 };
                let channel = n >= CHANNEL_LEFT;
                acts.push(match self.assign {
                    Assign::Plugin | Assign::Eq if channel => Act::FxStep(by),
                    Assign::Plugin | Assign::Eq => Act::Page(by),
                    _ if channel => Act::Channel(by),
                    _ => Act::Bank(by),
                });
            }
            FLIP => acts.push(Act::Flip),
            GLOBAL => acts.push(Act::GlobalView),
            SMPTE_BEATS => self.beats = !self.beats,
            F1..=0x3D if self.marker_keys => acts.push(Act::Run(format!("goto-marker-{}", n - F1 + 1))),
            READ => cmd("auto-mode-read"),
            TRIM => cmd("auto-mode-trim/read"),
            WRITE => cmd("auto-mode-write"),
            TOUCH => cmd("auto-mode-touch"),
            LATCH => cmd("auto-mode-latch"),
            SAVE => {
                cmd(if shift { "save-as" } else { "save" });
                self.save_lit = self.now + SAVE_LIT;
            }
            UNDO => {
                cmd(if shift { "redo" } else { "undo" });
                self.undo_lit = self.now + UNDO_LIT;
            }
            MARKER => cmd(if shift { "add-region" } else { "add-marker" }),
            CYCLE => cmd("loop"),
            CLICK => cmd("metronome"),
            SOLO_CLEAR => cmd("clear-solos"),
            REWIND => cmd("marker-prev"),
            FORWARD => cmd("marker-next"),
            STOP => cmd("stop"),
            PLAY if !view.transport().playing => cmd("play-pause"),
            RECORD => cmd("record"),
            ZOOM => self.zoom = !self.zoom,
            SCRUB => self.scrub = !self.scrub,
            _ => {}
        }
    }

    /// An arrow's step: scrolling the view, or zooming it with Zoom lit.
    fn arrow(&self, n: u8, acts: &mut Vec<Act>) {
        let id = match (n - UP, self.zoom) {
            (0, false) => "scroll-up",
            (1, false) => "scroll-down",
            (2, false) => "scroll-left",
            (3, false) => "scroll-right",
            (0, true) => "zoom-taller",
            (1, true) => "zoom-shorter",
            (2, true) => "zoom-out",
            _ => "zoom-in",
        };
        acts.push(Act::Command(id));
    }

    fn button(&mut self, n: u8, down: bool, view: &View, acts: &mut Vec<Act>) {
        match n {
            SHIFT..=ALT => {
                let bit = 1 << (n - SHIFT);
                self.modifiers = if down { self.modifiers | bit } else { self.modifiers & !bit };
            }
            UP..=RIGHT => {
                let bit = 1 << (n - UP);
                if down {
                    self.arrows |= bit;
                    self.arrow(n, acts);
                    self.arrow_next = self.now + REPEAT;
                } else {
                    self.arrows &= !bit;
                }
            }
            n if (FADER_TOUCH..=FADER_TOUCH + 8).contains(&n) => {
                let k = (n - FADER_TOUCH) as usize;
                self.touched[k] = down;
                acts.push(if k == 8 { Act::TouchMaster(down) } else { Act::Touch(Some(k), down) });
            }
            _ if down => self.press(n, view, acts),
            _ => {}
        }
    }

    /// The LCD's two lines, each strip seven characters, its name over its value.
    fn lines(&self, view: &View) -> [u8; 2 * LINE] {
        let mut lcd = [b' '; 2 * LINE];
        let plugin = matches!(self.assign, Assign::Plugin | Assign::Eq);
        let (names, values) = lcd.split_at_mut(LINE);
        for k in 0..8 {
            let top = &mut names[k * CELL..k * CELL + CELL - 1];
            let bottom = &mut values[k * CELL..k * CELL + CELL - 1];
            if plugin {
                let Some(p) = view.fx.and_then(|f| f.params.get(k)) else { continue };
                put(top, &p.name);
                put(bottom, &p.text);
                continue;
            }
            let Some(s) = view.strip(k) else { continue };
            if s.name.is_empty() {
                let _ = write!(std::io::Cursor::new(top), "  {:02}", view.start + k + 1);
            } else {
                put(top, &s.name);
            }
            let mut cell = std::io::Cursor::new(bottom);
            match self.assign {
                Assign::Send(n) => {
                    if let Some(db) = s.track_sends().get(n).map(|r| r.db) {
                        volume(&mut cell, db);
                    }
                }
                _ if self.touched[k] != self.flip => volume(&mut cell, s.db),
                _ => pan(&mut cell, s.pan),
            }
        }
        lcd
    }

    fn show_lcd(&mut self, view: &View, out: &mut Out) {
        let lcd = self.lines(view);
        let was = self.lcd.unwrap_or([0; 2 * LINE]);
        for line in 0..2 {
            for k in 0..8 {
                let at = line * LINE + k * CELL;
                if lcd[at..at + CELL] != was[at..at + CELL] {
                    let mut body = [0u8; 2 + CELL];
                    body[0] = LCD;
                    body[1] = at as u8;
                    body[2..].copy_from_slice(&lcd[at..at + CELL]);
                    self.sysex(out, &body);
                }
            }
        }
        self.lcd = Some(lcd);
    }

    /// The meters, as REAPER drives them: a level goes when it reaches the one the device is
    /// showing as it falls, so the device's own fall carries it between.
    fn show_meters(&mut self, view: &View, out: &mut Out) {
        let fall = if self.meters_at > 0.0 { VU_FALL * (self.now - self.meters_at) as f32 } else { 0.0 };
        self.meters_at = self.now;
        for (k, shown) in self.meters.iter_mut().enumerate() {
            let Some(s) = view.strip(k) else { continue };
            let db = daw_core::mix::gain_to_db((s.meter[0] + s.meter[1]) * 0.5);
            if *shown > -2.0 * VU_BOTTOM {
                *shown -= fall;
            }
            if db.is_nan() || db < *shown {
                continue;
            }
            *shown = db;
            let v = if db >= 0.0 { 0x0D } else if db < -VU_BOTTOM { 0 } else { ((db + VU_BOTTOM) * 13.0 / VU_BOTTOM) as u8 };
            out.push(&[0xD0, (k as u8) << 4 | v]);
        }
    }

    /// The main unit's own buttons and displays.
    fn show_main(&mut self, view: &View, out: &mut Out) {
        let t = *view.transport();
        self.lit(out, RECORD, t.recording);
        self.lit(out, PLAY, t.playing);
        self.lit(out, STOP, !t.playing);
        self.lit(out, CYCLE, t.looping);
        self.lit(out, CLICK, t.metronome);
        self.lit(out, SOLO_CLEAR, view.model.soloing);
        self.note(out, RUDE_SOLO, if view.model.soloing { BLINK } else { 0 });
        let mut modes = [false; daw_core::Mode::ALL.len()];
        for s in view.model.tracks.iter().filter(|s| s.selected) {
            modes[s.auto as usize] = true;
        }
        let several = modes.iter().filter(|m| **m).count() > 1;
        for (n, mode) in [(TRIM, daw_core::Mode::TrimRead), (READ, daw_core::Mode::Read), (TOUCH, daw_core::Mode::Touch), (LATCH, daw_core::Mode::Latch), (WRITE, daw_core::Mode::Write)] {
            let preview = n == LATCH && modes[daw_core::Mode::LatchPreview as usize];
            self.note(out, n, if preview { BLINK } else if !modes[mode as usize] { 0 } else if several { BLINK } else { ON });
        }
        self.note(out, FLIP, if self.flip { BLINK } else { 0 });
        self.lit(out, GLOBAL, self.mixer);
        self.lit(out, ZOOM, self.zoom);
        self.lit(out, SCRUB, self.scrub);
        self.lit(out, SAVE, self.now < self.save_lit);
        self.lit(out, UNDO, self.now < self.undo_lit);
        self.lit(out, ASSIGN_PAN, self.assign == Assign::Pan);
        self.lit(out, ASSIGN_SEND, matches!(self.assign, Assign::Send(_)));
        self.lit(out, ASSIGN_PLUGIN, self.assign == Assign::Plugin);
        self.lit(out, ASSIGN_EQ, self.assign == Assign::Eq);
        self.lit(out, SMPTE_LED, !self.beats && t.clock.0 == TimeUnit::Hmsf);
        self.lit(out, BEATS_LED, self.beats);
        let clock = clock(&t, &view.model.position, self.beats);
        for (k, &c) in clock.iter().rev().enumerate() {
            self.digit(out, k, c);
        }
        let assign = match self.assign {
            Assign::Pan => {
                let n = view.start + 1;
                [b'0' + (n / 10 % 10) as u8, b'0' + (n % 10) as u8]
            }
            Assign::Send(k) => [b'S' & 0x3F, b'0' + ((k + 1) % 10) as u8],
            Assign::Plugin => [b'P' & 0x3F, b'L' & 0x3F],
            Assign::Eq => [b'E' & 0x3F, b'Q' & 0x3F],
        };
        self.digit(out, 11, assign[0]);
        self.digit(out, 10, assign[1]);
        let fader = view.model.master.db;
        if !self.touched[8] {
            self.fader(out, 8, to14(crate::kit::scale::fill(fader)));
        }
    }
}

/// The time display's ten characters, left to right, as REAPER fills a Mackie's: bars, beats
/// and thousandths of a beat, or the transport's second clock (hours, minutes, seconds and
/// milliseconds; seconds; samples; timecode; or frames). Blanks are spaces.
pub(super) fn clock(t: &Transport, at: &Position, beats: bool) -> [u8; 10] {
    let mut d = [b' '; 10];
    let digit = |n: u64| b'0' + (n % 10) as u8;
    if beats {
        let [bar, beat, ticks] = at.bbt();
        if bar >= 100 {
            d[0] = digit(bar / 100);
        }
        if bar >= 10 {
            d[1] = digit(bar / 10);
        }
        d[2] = digit(bar);
        if beat >= 10 {
            d[3] = digit(beat / 10);
        }
        d[4] = digit(beat);
        d[7] = digit(ticks / 100);
        d[8] = digit(ticks / 10);
        d[9] = digit(ticks);
        return d;
    }
    let secs = at.secs.max(0.0);
    let (unit, rate, sample_rate) = t.clock;
    let mut buf = [b' '; 24];
    let len = {
        let mut c = std::io::Cursor::new(&mut buf[..]);
        let _ = match unit {
            TimeUnit::MinSec => {
                let s = secs as u64;
                let ms = ((secs - s as f64) * 1000.0) as u64;
                if s >= 3600 { write!(c, "{}{:02}{:02}{:03}", s / 3600, s / 60 % 60, s % 60, ms) } else { write!(c, "{:02}{:02}{:03}", s / 60 % 60, s % 60, ms) }
            }
            TimeUnit::Seconds => write!(c, "{} {:02}", secs as u64, (secs * 100.0) as u64 % 100),
            TimeUnit::Samples => write!(c, "{}", (secs * sample_rate as f64).round() as u64),
            TimeUnit::Hmsf => {
                let (h, m, s, f) = rate.hmsf(secs);
                write!(c, "{h:02}{m:02}{s:02} {f:02}")
            }
            TimeUnit::Frames => write!(c, "{}", rate.frames(secs)),
        };
        c.position() as usize
    };
    let text = &buf[..len];
    let take = text.len().min(10);
    d[10 - take..].copy_from_slice(&text[text.len() - take..]);
    d
}

/// A fader's travel, 0 to 1, as the 14 bits of its pitch bend.
fn to14(at: f32) -> u16 {
    (at.clamp(0.0, 1.0) * 16383.0).round() as u16
}

/// A ring showing a single dot at `at` of the way round, as REAPER draws pans.
fn dot(at: f32) -> u8 {
    1 + (((at.clamp(0.0, 1.0) * 127.0).round() as u32 * 11) >> 7) as u8
}

/// A ring filled from the left to `at` of the way round.
fn wrap(at: f32) -> u8 {
    RING_WRAP | (1 + (at.clamp(0.0, 1.0) * 10.0).round() as u8)
}

/// `text`'s first characters into `cell`, as printable ASCII.
fn put(cell: &mut [u8], text: &str) {
    for (b, c) in cell.iter_mut().zip(text.chars()) {
        *b = if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' };
    }
}

fn volume(c: &mut std::io::Cursor<&mut [u8]>, db: f32) {
    let _ = if db <= daw_core::mix::MIN_DB || !db.is_finite() { write!(c, " -inf") } else { write!(c, "{:>5.1}", if db.abs() < 0.05 { 0.0 } else { db }) };
}

fn pan(c: &mut std::io::Cursor<&mut [u8]>, pan: f32) {
    let _ = if pan.abs() < 0.005 { write!(c, "  C") } else { write!(c, " {}{:.0}", if pan < 0.0 { 'L' } else { 'R' }, pan.abs() * 100.0) };
}

impl Surface for Mackie {
    fn open(&mut self, out: &mut Out) {
        self.open = true;
        self.forget();
        for k in 0..8 {
            self.sysex(out, &[METER_MODE, k, 0x03]);
        }
        for k in 0..8u8 {
            out.push(&[0xD0, k << 4 | 0x0F]);
        }
    }

    fn receive(&mut self, m: &[u8], view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        if self.mapped.receive(m, acts) {
            return;
        }
        if m.len() > 6 && m[..5] == self.head() && m[5] == WOKE {
            self.forget();
            return;
        }
        match *m {
            [s, lsb, msb] if s & 0xF0 == 0xE0 && (s & 0x0F) < if self.extender { 8 } else { 9 } => {
                let k = (s & 0x0F) as usize;
                let v = (msb as u16 & 0x7F) << 7 | (lsb as u16 & 0x7F);
                if self.touch_only && !self.touched[k] {
                    self.reposition = Some(self.now + REPOSITION);
                    return;
                }
                self.faders[k] = Some(v);
                let at = v as f32 / 16383.0;
                acts.push(match k {
                    8 => Act::MasterVolume(super::fader_db(at)),
                    _ if self.flip => Act::SetPan(Some(k), at * 2.0 - 1.0),
                    _ => Act::SetVolume(Some(k), super::fader_db(at)),
                });
            }
            [CC, n, v] if (VPOT..VPOT + 8).contains(&n) => {
                let k = (n - VPOT) as usize;
                let steps = if v & 0x40 != 0 { -((v & 0x3F) as i32) } else { (v & 0x3F) as i32 } as f32;
                acts.push(match self.assign {
                    Assign::Pan if self.flip => Act::Volume(Some(k), steps * FINE),
                    Assign::Pan => Act::Pan(Some(k), steps / 31.0),
                    Assign::Send(n) => Act::Send(Some(k), n, steps * FINE),
                    Assign::Plugin | Assign::Eq => Act::Param(k, steps * PARAM_STEP),
                });
            }
            [CC, JOG, v] => {
                let steps = if v < 0x40 { v as i32 } else { -((v - 0x40) as i32) };
                if steps != 0 {
                    acts.push(Act::Jog(steps, self.scrub));
                }
            }
            [NOTE, n, v] => self.button(n, v >= 0x40, view, acts),
            [0x80, n, _] => self.button(n, false, view, acts),
            _ => {}
        }
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        if !self.open {
            return;
        }
        if self.reposition.is_some_and(|at| self.now >= at) {
            self.reposition = None;
            self.faders = [None; 9];
        }
        let plugin = matches!(self.assign, Assign::Plugin | Assign::Eq);
        for k in 0..8 {
            let s = view.strip(k);
            if !self.touched[k] && self.reposition.is_none() {
                let v = s.map_or(0, |s| to14(if self.flip { (s.pan + 1.0) / 2.0 } else { crate::kit::scale::fill(s.db) }));
                self.fader(out, k, v);
            }
            let ring = match (s, self.assign) {
                _ if plugin => view.fx.and_then(|f| f.params.get(k)).map_or(0, |p| wrap(p.norm)),
                (None, _) => 0,
                (Some(s), Assign::Send(n)) => s.track_sends().get(n).map_or(0, |r| wrap(crate::kit::scale::fill(r.db))),
                (Some(s), _) if self.flip => dot(crate::kit::scale::fill(s.db)),
                (Some(s), _) => dot((s.pan + 1.0) / 2.0),
            };
            self.ring(out, k, ring);
            let (armed, solo, mute, selected) = s.map_or((false, false, false, false), |s| (s.armed, s.solo, s.mute, s.selected));
            self.lit(out, REC + k as u8, armed);
            self.note(out, SOLO + k as u8, if solo { BLINK } else { 0 });
            self.lit(out, MUTE + k as u8, mute);
            self.lit(out, SELECT + k as u8, selected);
        }
        self.show_lcd(view, out);
        self.show_meters(view, out);
        if !self.extender {
            self.show_main(view, out);
        }
        self.mapped.show(view, out);
    }

    fn close(&mut self, out: &mut Out) {
        if self.open {
            let mut body = [b' '; 2 + 2 * LINE];
            (body[0], body[1]) = (LCD, 0);
            self.sysex(out, &body);
            for k in 0..if self.extender { 8 } else { 9 } {
                out.push(&[0xE0 | k, 0, 0]);
            }
        }
        self.sysex(out, &[RESET, 0x00]);
        self.open = false;
    }

    fn wants_fx(&self) -> bool {
        matches!(self.assign, Assign::Plugin | Assign::Eq) || self.mapped.wants_fx()
    }

    fn configure(&mut self, config: &ControlSurface) {
        self.touch_only = config.touch_only;
        self.marker_keys = config.marker_keys;
        self.mixer = config.tracks == SurfaceTracks::Mixer;
        self.mapped.configure(&config.mappings);
    }

    fn tick(&mut self, t: f64, acts: &mut Vec<Act>) {
        self.now = t;
        if self.arrows != 0 && t >= self.arrow_next {
            self.arrow_next = t + REPEAT;
            for k in 0..4 {
                if self.arrows & 1 << k != 0 {
                    self.arrow(UP + k, acts);
                }
            }
        }
    }

    fn link(&mut self, link: &Link) {
        if self.flip != link.flip {
            self.flip = link.flip;
            self.faders = [None; 9];
            self.rings = [None; 8];
        }
    }
}

#[cfg(test)]
mod tests;
