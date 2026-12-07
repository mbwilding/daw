//! Native Instruments' host integration, which Komplete Kontrol S-series MK2 keyboards (and the
//! A and M series and the S MK3) speak on their "Komplete Kontrol DAW" MIDI port, with NI's Host
//! Integration Agent running.
//!
//! NI doesn't document it. The facts here (the message numbers, the handshake, the SysEx layout
//! and how each message behaves) were learnt from ReaKontrol, James Teh's REAPER extension, and
//! the meters' layout from DrivenByMoss; the code is our own (docs/LICENSING.md says more).
//!
//! Buttons and knobs are CCs on channel 16. The screens are SysEx: `F0 00 21 09 00 00 44 43 01
//! 00`, a command, a value, an index (a slot of eight), any data, then `F7`. The app says hello
//! with the newest protocol it speaks and the keyboard answers with its own; from then on the
//! app tells it what it shows and the keyboard sends presses and relative turns. Before protocol
//! 4 the keyboard has no page for the app's effects, so, as ReaKontrol does, the encoder's press
//! turns the mixer over to the focused effect's parameters.

use super::{Act, Out, Surface, View, model::StripKind};
use std::collections::HashMap;
use std::fmt::Write as _;

const CC: u8 = 0xBF;
const HEAD: [u8; 10] = [0xF0, 0x00, 0x21, 0x09, 0x00, 0x00, 0x44, 0x43, 0x01, 0x00];
/// The newest protocol spoken here: the S MK3's, which brings parameter pages.
const VERSION: u8 = 4;

const HELLO: u8 = 0x01;
const GOODBYE: u8 = 0x02;
const SURFACE_CONFIG: u8 = 0x03;
const BANK_MAPPING: u8 = 0x05;
const SYSEX_PARAMS: u8 = 0x06;
const PLAY: u8 = 0x10;
const RESTART: u8 = 0x11;
const REC: u8 = 0x12;
const COUNT: u8 = 0x13;
const STOP: u8 = 0x14;
const LOOP: u8 = 0x16;
const METRO: u8 = 0x17;
const TEMPO: u8 = 0x18;
const SET_TEMPO: u8 = 0x19;
const UNDO: u8 = 0x20;
const REDO: u8 = 0x21;
const QUANTISE: u8 = 0x22;
const AUTO: u8 = 0x23;
const NAV_TRACKS: u8 = 0x30;
const NAV_BANKS: u8 = 0x31;
const NAV_CLIPS: u8 = 0x32;
const MOVE_TRANSPORT: u8 = 0x34;
const MOVE_LOOP: u8 = 0x35;
const TRACK_AVAIL: u8 = 0x40;
const INSTANCE: u8 = 0x41;
const TRACK_SELECTED: u8 = 0x42;
const TRACK_MUTED: u8 = 0x43;
const TRACK_SOLOED: u8 = 0x44;
const TRACK_ARMED: u8 = 0x45;
const VOLUME_TEXT: u8 = 0x46;
const PAN_TEXT: u8 = 0x47;
const TRACK_NAME: u8 = 0x48;
const TRACK_VU: u8 = 0x49;
const MUTED_BY_SOLO: u8 = 0x4A;
const KNOB_VOLUME: u8 = 0x50;
const KNOB_PAN: u8 = 0x58;
const PLAY_CLIP: u8 = 0x60;
const CHANGE_VOLUME: u8 = 0x64;
const CHANGE_PAN: u8 = 0x65;
const TOGGLE_MUTE: u8 = 0x66;
const TOGGLE_SOLO: u8 = 0x67;
const SELECTED_AVAIL: u8 = 0x68;
const SELECTED_MUTED_BY_SOLO: u8 = 0x69;
const KNOB_PARAM: u8 = 0x70;
const SELECT_PLUGIN: u8 = 0x70;
const PLUGIN_NAMES: u8 = 0x71;
const PARAM_NAME: u8 = 0x72;
const PARAM_VALUE: u8 = 0x73;
const PARAM_PAGE: u8 = 0x74;
const PARAM_HIGH_RES: u8 = 0x7F;

/// How far one step of a knob moves a fader, pan or parameter: a full sweep is 254 steps.
const STEP: f32 = 1.0 / 254.0;
/// The longest name sent, in characters.
const NAME_MAX: usize = 32;

/// A Komplete Kontrol keyboard's half of the conversation.
pub struct KompleteKontrol {
    /// The protocol the keyboard answered with, or 0 before it has.
    version: u8,
    /// The bank buttons step through tracks rather than parameter pages.
    tracks: bool,
    /// Before protocol 4: the mixer shows the focused effect's parameters.
    fx_mixer: bool,
    /// What each CC was last sent as.
    ccs: [Option<u8>; 128],
    /// What each SysEx was last sent with, value then data, by command and slot.
    sent: HashMap<(u8, u8), Vec<u8>>,
    scratch: Vec<u8>,
    text: String,
}

impl Default for KompleteKontrol {
    fn default() -> Self {
        Self { version: 0, tracks: true, fx_mixer: false, ccs: [None; 128], sent: HashMap::new(), scratch: Vec::new(), text: String::new() }
    }
}

/// A 7 bit value sent as a signed step: 127 is -1.
fn signed(v: u8) -> i32 {
    if v <= 63 { v as i32 } else { v as i32 - 128 }
}

fn lights(prev: bool, next: bool) -> u8 {
    prev as u8 | (next as u8) << 1
}

fn to_cc(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 127.0).round() as u8
}

fn fader(db: f32) -> f32 {
    crate::kit::scale::fill(db)
}

/// The kind of track the keyboard draws.
fn kind_code(k: StripKind) -> u8 {
    match k {
        StripKind::Audio => 3,
        StripKind::Instrument => 2,
        StripKind::Folder => 4,
    }
}

/// `text` as the keyboard can show it: printable ASCII, others as '?', at most `max` long.
fn ascii(into: &mut Vec<u8>, text: &str, max: usize) {
    into.extend(text.chars().take(max).map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' }));
}

impl KompleteKontrol {
    fn cc(&mut self, out: &mut Out, number: u8, value: u8) {
        let at = &mut self.ccs[number as usize & 0x7F];
        if *at != Some(value) {
            *at = Some(value);
            out.push(&[CC, number, value & 0x7F]);
        }
    }

    /// Send a SysEx unless it's what was last sent for its command and slot.
    fn sysex(&mut self, out: &mut Out, command: u8, value: u8, index: u8, data: impl FnOnce(&mut Vec<u8>)) {
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        buf.push(value);
        data(&mut buf);
        let sent = self.sent.entry((command, index)).or_default();
        if *sent != buf {
            sent.clone_from(&buf);
            let m = out.open();
            m.extend_from_slice(&HEAD);
            m.extend([command, value & 0x7F, index & 0x7F]);
            m.extend(buf[1..].iter().map(|b| b & 0x7F));
            m.push(0xF7);
            out.end();
        }
        self.scratch = buf;
    }

    fn text_sysex(&mut self, out: &mut Out, command: u8, index: u8, max: usize) {
        let text = std::mem::take(&mut self.text);
        self.sysex(out, command, 0, index, |b| ascii(b, &text, max));
        self.text = text;
    }

    /// Forget what was sent for a slot, so it all goes again: the keyboard clears a slot that
    /// has no track.
    fn forget_slot(&mut self, index: u8) {
        self.sent.retain(|&(c, i), _| i != index || !(TRACK_SELECTED..=MUTED_BY_SOLO).contains(&c) || c == TRACK_VU);
        for c in [KNOB_VOLUME, KNOB_PAN] {
            self.ccs[(c + index) as usize] = None;
        }
    }

    fn forget(&mut self, commands: &[u8]) {
        self.sent.retain(|(c, _), _| !commands.contains(c));
    }

    /// The keyboard answered hello: set it up and send everything again.
    fn hello(&mut self, version: u8, out: &mut Out) {
        self.version = version.clamp(1, VERSION);
        self.ccs = [None; 128];
        self.sent.clear();
        self.cc(out, QUANTISE, 1);
        self.cc(out, TEMPO, 1);
        self.cc(out, NAV_CLIPS, 3);
        self.sysex(out, SURFACE_CONFIG, 1, 0, |b| b.extend_from_slice(b"track_orientation"));
        if self.version >= 4 {
            self.cc(out, SYSEX_PARAMS, 1);
        }
    }

    fn show_mixer(&mut self, view: &View, out: &mut Out) {
        let mut vu = [0u8; 16];
        for k in 0..8u8 {
            let Some(s) = view.strip(k as usize) else {
                if self.sent.get(&(TRACK_AVAIL, k)).is_none_or(|v| v.first() != Some(&0)) {
                    self.forget_slot(k);
                }
                self.sysex(out, TRACK_AVAIL, 0, k, |_| {});
                continue;
            };
            self.sysex(out, TRACK_AVAIL, kind_code(s.kind), k, |_| {});
            self.sysex(out, TRACK_SELECTED, s.selected as u8, k, |_| {});
            self.sysex(out, TRACK_MUTED, s.mute as u8, k, |_| {});
            self.sysex(out, TRACK_SOLOED, s.solo as u8, k, |_| {});
            self.sysex(out, TRACK_ARMED, s.armed as u8, k, |_| {});
            self.sysex(out, MUTED_BY_SOLO, (view.model.soloing && !s.solo) as u8, k, |_| {});
            self.text.clear();
            write_volume(&mut self.text, s.db);
            self.text_sysex(out, VOLUME_TEXT, k, NAME_MAX);
            self.text.clear();
            crate::kit::control::write_pan(&mut self.text, s.pan);
            self.text_sysex(out, PAN_TEXT, k, NAME_MAX);
            self.text.clone_from(&s.name);
            self.text_sysex(out, TRACK_NAME, k, NAME_MAX);
            self.cc(out, KNOB_VOLUME + k, to_cc(fader(s.db)));
            self.cc(out, KNOB_PAN + k, to_cc((s.pan + 1.0) / 2.0));
            for (c, g) in s.meter.iter().enumerate() {
                vu[2 * k as usize + c] = to_cc(fader(daw_core::mix::gain_to_db(*g)));
            }
        }
        self.sysex(out, TRACK_VU, 2, 0, |b| b.extend_from_slice(&vu));
        self.cc(out, NAV_BANKS, lights(view.bank_prev(), view.bank_next()));
        self.cc(out, NAV_TRACKS, lights(view.track_step(false), view.track_step(true)));
    }

    /// Before protocol 4, the mixer standing in for the focused effect's parameter page.
    fn show_fx_mixer(&mut self, view: &View, out: &mut Out) {
        let fx = view.fx;
        for k in 0..8u8 {
            let Some(p) = fx.and_then(|f| f.params.get(k as usize)) else {
                self.sysex(out, TRACK_AVAIL, 0, k, |_| {});
                continue;
            };
            self.sysex(out, TRACK_AVAIL, 1, k, |_| {});
            self.text.clone_from(&p.name);
            self.text_sysex(out, TRACK_NAME, k, NAME_MAX);
            self.text.clone_from(&p.text);
            self.text_sysex(out, VOLUME_TEXT, k, NAME_MAX);
            self.text.clear();
            self.text_sysex(out, PAN_TEXT, k, NAME_MAX);
            for c in [TRACK_SELECTED, TRACK_SOLOED, TRACK_MUTED, TRACK_ARMED, MUTED_BY_SOLO] {
                self.sysex(out, c, 0, k, |_| {});
            }
            self.cc(out, KNOB_VOLUME + k, if p.switch { 127 * (p.norm >= 0.5) as u8 } else { to_cc(p.norm) });
        }
        self.sysex(out, TRACK_VU, 2, 0, |b| b.extend_from_slice(&[0; 16]));
        let (page, pages) = fx.map_or((0, 0), |f| (f.page, f.pages));
        self.cc(out, NAV_BANKS, lights(page > 0, page + 1 < pages));
        let (focus, count) = fx.map_or((None, 0), |f| (f.focus, f.names.len()));
        self.cc(out, NAV_TRACKS, lights(focus.is_some_and(|f| f > 0), focus.is_some_and(|f| f + 1 < count)));
    }

    /// Protocol 4's plugin page: the track's effects, the focused one and a page of its
    /// parameters.
    fn show_params(&mut self, view: &View, out: &mut Out) {
        let Some(fx) = view.fx else { return };
        let names_were = self.sent.get(&(PLUGIN_NAMES, 0)).cloned();
        self.sysex(out, PLUGIN_NAMES, 0, 0, |b| {
            for (k, n) in fx.names.iter().enumerate() {
                if k > 0 {
                    b.push(0);
                }
                ascii(b, n, NAME_MAX);
            }
        });
        if self.sent.get(&(PLUGIN_NAMES, 0)) != names_were.as_ref() {
            self.forget(&[SELECT_PLUGIN, PARAM_PAGE, PARAM_NAME, PARAM_VALUE]);
        }
        if let Some(f) = fx.focus {
            self.sysex(out, SELECT_PLUGIN, 0, f as u8, |_| {});
        }
        self.sysex(out, PARAM_PAGE, fx.pages as u8, fx.page as u8, |_| {});
        for k in 0..8u8 {
            let Some(p) = fx.params.get(k as usize) else {
                self.sysex(out, PARAM_NAME, 0, k, |_| {});
                continue;
            };
            self.sysex(out, PARAM_NAME, if p.switch { 2 } else { 0 }, k, |b| ascii(b, &p.name, NAME_MAX));
            self.sysex(out, PARAM_VALUE, 0, k, |b| ascii(b, &p.text, NAME_MAX));
            self.cc(out, KNOB_PARAM + k, to_cc(p.norm));
        }
    }
}

/// A fader's level as the keyboard shows it, such as "-6.0 dB" or "-inf dB".
fn write_volume(out: &mut String, db: f32) {
    if db <= daw_core::mix::MIN_DB || !db.is_finite() {
        out.push_str("-inf dB");
    } else {
        let _ = write!(out, "{:.1} dB", if db.abs() < 0.05 { 0.0 } else { db });
    }
}

impl Surface for KompleteKontrol {
    fn open(&mut self, out: &mut Out) {
        self.version = 0;
        out.push(&[CC, HELLO, VERSION]);
    }

    fn receive(&mut self, m: &[u8], view: &View, acts: &mut Vec<Act>, out: &mut Out) {
        if m.len() > HEAD.len() + 3 && m.starts_with(&HEAD) {
            let (command, value, index, data) = (m[10], m[11], m[12], &m[13..m.len() - 1]);
            match command {
                SET_TEMPO if data.len() >= 5 => {
                    let ticks = data[..5].iter().enumerate().fold(0u64, |t, (k, &b)| t | (b as u64 & 0x7F) << (7 * k));
                    if ticks > 0 {
                        acts.push(Act::Tempo(60.0 / (ticks as f64 * 1e-8)));
                    }
                }
                SELECT_PLUGIN => acts.push(Act::Fx(index as usize)),
                PARAM_HIGH_RES if data.len() >= 2 => {
                    let raw = data[0] as i32 | (data[1] as i32) << 7;
                    let by = (if raw > 8192 { raw - 16384 } else { raw }) as f32 / 8191.0;
                    let slot = index as usize;
                    acts.push(match value {
                        0 => Act::Volume(Some(slot), by),
                        1 => Act::Pan(Some(slot), 2.0 * by),
                        _ => Act::Param(slot, by),
                    });
                }
                _ => {}
            }
            return;
        }
        let [CC, number, value] = *m else { return };
        let step = signed(value);
        let mut cmd = |id| acts.push(Act::Command(id));
        match number {
            HELLO => self.hello(value, out),
            BANK_MAPPING => self.tracks = value == 0,
            PLAY => cmd("play-pause"),
            RESTART => {
                cmd("go-start");
                if !view.transport().playing {
                    cmd("play-pause");
                }
            }
            REC => cmd("record"),
            COUNT => cmd("count-in"),
            STOP => cmd("stop"),
            LOOP => cmd("loop"),
            METRO => cmd("metronome"),
            TEMPO => cmd("tap-tempo"),
            UNDO => cmd("undo"),
            REDO => cmd("redo"),
            QUANTISE => cmd("notes-quantise"),
            AUTO => cmd(if view.transport().writing { "auto-mode-read" } else { "auto-mode-latch" }),
            NAV_TRACKS if self.fx_mixer => acts.push(Act::FxStep(step.signum())),
            NAV_TRACKS => acts.push(Act::Track(step.signum())),
            NAV_BANKS if self.tracks && !self.fx_mixer => acts.push(Act::Bank(step.signum())),
            NAV_BANKS => acts.push(Act::Page(step.signum())),
            NAV_CLIPS if self.fx_mixer => acts.push(Act::Page(step.signum())),
            NAV_CLIPS => cmd(if step > 0 { "marker-next" } else { "marker-prev" }),
            MOVE_TRANSPORT => cmd(if step > 0 { "cursor-right-grid" } else { "cursor-left-grid" }),
            MOVE_LOOP => cmd(if step > 0 { "loop-shift-right" } else { "loop-shift-left" }),
            PLAY_CLIP if self.version < 4 => {
                self.fx_mixer = !self.fx_mixer;
                self.forget(&[TRACK_AVAIL, TRACK_NAME, VOLUME_TEXT, PAN_TEXT, TRACK_SELECTED, TRACK_SOLOED, TRACK_MUTED, TRACK_ARMED, MUTED_BY_SOLO, TRACK_VU]);
                for k in 0..8 {
                    self.ccs[(KNOB_VOLUME + k) as usize] = None;
                }
            }
            TRACK_SELECTED if !self.fx_mixer => acts.push(Act::Select(value as usize)),
            TRACK_MUTED if !self.fx_mixer => acts.push(Act::Mute(Some(value as usize))),
            TRACK_SOLOED if !self.fx_mixer => acts.push(Act::Solo(Some(value as usize))),
            TRACK_ARMED if !self.fx_mixer => acts.push(Act::Arm(Some(value as usize))),
            n if (KNOB_VOLUME..KNOB_VOLUME + 8).contains(&n) => {
                let slot = (n - KNOB_VOLUME) as usize;
                acts.push(if self.fx_mixer { Act::Param(slot, step as f32 * STEP) } else { Act::Volume(Some(slot), step as f32 * STEP) });
            }
            n if (KNOB_PAN..KNOB_PAN + 8).contains(&n) && !self.fx_mixer => acts.push(Act::Pan(Some((n - KNOB_PAN) as usize), 2.0 * step as f32 * STEP)),
            CHANGE_VOLUME => acts.push(Act::Volume(None, step as f32 * STEP)),
            CHANGE_PAN => acts.push(Act::Pan(None, 2.0 * step as f32 * STEP)),
            TOGGLE_MUTE => acts.push(Act::Mute(None)),
            TOGGLE_SOLO => acts.push(Act::Solo(None)),
            n if (KNOB_PARAM..KNOB_PARAM + 8).contains(&n) => acts.push(Act::Param((n - KNOB_PARAM) as usize, step as f32 * STEP)),
            _ => {}
        }
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        if self.version == 0 {
            return;
        }
        let t = *view.transport();
        self.cc(out, PLAY, t.playing as u8);
        self.cc(out, STOP, !t.playing as u8);
        self.cc(out, REC, t.recording as u8);
        self.cc(out, LOOP, t.looping as u8);
        self.cc(out, METRO, t.metronome as u8);
        self.cc(out, COUNT, t.count_in as u8);
        self.cc(out, UNDO, t.can_undo as u8);
        self.cc(out, REDO, t.can_redo as u8);
        self.cc(out, AUTO, t.writing as u8);
        if self.version >= 4 && t.bpm > 0.0 {
            let ticks = (60.0 / t.bpm / 1e-8).round() as u64;
            self.sysex(out, SET_TEMPO, 0, 0, |b| b.extend((0..5).map(|k| (ticks >> (7 * k)) as u8 & 0x7F)));
        }
        if self.fx_mixer { self.show_fx_mixer(view, out) } else { self.show_mixer(view, out) }
        let selected = view.selected();
        self.text.clone_from(&view.model.instance);
        self.text_sysex(out, INSTANCE, 0, 64);
        self.cc(out, SELECTED_AVAIL, selected.map_or(0, |s| kind_code(s.kind)));
        self.cc(out, SELECTED_MUTED_BY_SOLO, selected.is_some_and(|s| view.model.soloing && !s.solo) as u8);
        self.cc(out, TOGGLE_MUTE, selected.is_some_and(|s| s.mute) as u8);
        self.cc(out, TOGGLE_SOLO, selected.is_some_and(|s| s.solo) as u8);
        if self.version >= 4 {
            self.show_params(view, out);
        }
    }

    fn close(&mut self, out: &mut Out) {
        if self.version > 0 {
            for k in 0..8 {
                self.sysex(out, TRACK_AVAIL, 0, k, |_| {});
            }
        }
        out.push(&[CC, GOODBYE, 0]);
        self.version = 0;
    }

    fn wants_fx(&self) -> bool {
        self.version >= 4 || self.fx_mixer
    }

    fn status(&self) -> Option<String> {
        Some(match self.version {
            0 => "waiting for the keyboard to answer (is NI's Host Integration Agent running?)".into(),
            v => format!("the keyboard answered, protocol {v}"),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
