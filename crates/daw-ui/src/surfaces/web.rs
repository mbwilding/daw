//! REAPER's web browser interface: a page in a browser polls the app with REAPER's command
//! scheme, `/_/` then commands split by `;`, and gets back tab separated lines. Following the
//! scheme lets pages written for REAPER talk to us too; the page served at `/` is our own.
//!
//! What's understood: `TRANSPORT`, `BEATPOS`, `NTRACK`, `TRACK`, `TRACK/n`, `TRACK/a-b`,
//! `MARKER`, `REGION`, `GET/n` (a command's state), `GET/REPEAT`,
//! `SET/TRACK/n/VOL|PAN|MUTE|SOLO|RECARM|SEL|P_NAME/v`, sends as `GET/TRACK/n/SEND/m` and
//! `SET/TRACK/n/SEND/m/VOL|PAN|MUTE/v` (hardware outputs from 0, then sends, receives from -1),
//! `GET/EXTSTATE/section/key`, `SET/EXTSTATE/section/key/value` and `SET/EXTSTATEPERSIST/...`,
//! undo points as `SET/UNDO/name`, `SET/UNDO_BEGIN` and `SET/UNDO_END/name`, `SET/POS/secs`,
//! `SET/POS_STR/m:ss`, `SET/REPEAT/v`, REAPER's numbers for common actions, and of our own
//! `ACTIONS` (every command, by id) and `_id` or a bare id to run one.
//!
//! Commands are split at `;` before their escapes are decoded, so an extended state's value
//! can hold an escaped `;` or `/`. Commands that change something act first; what's asked for
//! is answered once they have, so `SET/TRACK/1/MUTE/-1;TRACK/1` sends back the track as it now
//! is.

use super::model::{RouteView, Strip};
use super::{Act, Move, Out, Route, RouteChange, Surface, View, Whose};
use daw_core::control_surface::ControlSurface;
use std::borrow::Cow;
use std::fmt::Write as _;

/// The web interface's half of the conversation: requests waiting for their answer.
pub struct Web {
    pending: Vec<(u64, String)>,
    status: String,
}

impl Web {
    pub fn new(c: &ControlSurface) -> Web {
        let host = if c.net.lan { lan_address().unwrap_or_else(|| "this machine's address".into()) } else { "localhost".into() };
        let mut status = format!("Open http://{host}:{}/ in a browser", c.listen());
        if c.net.lan {
            status.push_str(", from any machine on the network");
        }
        if c.net.login.as_deref().is_some_and(|l| !l.is_empty()) {
            status.push_str(" (it asks for the login)");
        }
        Web { pending: Vec::new(), status }
    }
}

/// This machine's address on its network, as the route out would use. Nothing is sent.
fn lan_address() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("10.254.254.254:1").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// Run REAPER's action number `n` where we have the command it is.
pub fn reaper_action(n: u32, view: &View, acts: &mut Vec<Act>) {
    let id = match n {
        1007 if view.transport().playing => return,
        1007 | 1008 => "play-pause",
        40044 => "play-stop",
        1016 => "stop",
        1013 => "record",
        1068 => "loop",
        40364 => "metronome",
        40042 => "go-start",
        40043 => "go-end",
        40029 => "undo",
        40030 => "redo",
        40026 => "save",
        40157 => "add-marker",
        40172 => "marker-prev",
        40173 => "marker-next",
        40001 => "add-track",
        _ => return,
    };
    acts.push(Act::Command(id));
}

/// REAPER's play state: 0 stopped, 1 playing, 5 recording.
fn play_state(view: &View) -> u8 {
    let t = view.transport();
    if t.recording {
        5
    } else if t.playing {
        1
    } else {
        0
    }
}

fn gain(db: f32) -> f32 {
    if db <= daw_core::mix::MIN_DB { 0.0 } else { daw_core::mix::db_to_gain(db) }
}

fn db_of(gain: f32) -> f32 {
    if gain <= 0.0 { daw_core::mix::MIN_DB } else { daw_core::mix::gain_to_db(gain) }
}

/// The track a REAPER track number means: 0 the master, then each track from 1.
fn track<'a>(view: &'a View, n: usize) -> Option<&'a Strip> {
    if n == 0 { Some(&view.model.master) } else { view.strip(n - 1) }
}

/// A command with its `%XX` escapes decoded, borrowed when it has none.
fn decoded(cmd: &str) -> Cow<'_, str> {
    if cmd.contains('%') { Cow::Owned(super::http_port::percent_decode(cmd)) } else { Cow::Borrowed(cmd) }
}

/// REAPER's send number: from 0 the hardware outputs then the sends, from -1 the receives.
fn route_of(y: &str) -> Option<Route> {
    let y: i64 = y.parse().ok()?;
    Some(if y >= 0 { Route::Send(y as usize) } else { Route::Receive((-y - 1) as usize) })
}

/// The send or receive REAPER's send number `y` means on track `s`.
fn route_view(s: &Strip, y: i64) -> Option<&RouteView> {
    if y >= 0 { s.sends.get(y as usize) } else { s.receives.get((-y - 1) as usize) }
}

/// A `section/key/value` of REAPER's extended state, each part decoded.
fn ext_parts(rest: &str) -> (String, String, String) {
    let mut parts = rest.splitn(3, '/');
    let mut next = || decoded(parts.next().unwrap_or("")).into_owned();
    (next(), next(), next())
}

/// Act on one command that changes something.
fn set(raw: &str, view: &View, acts: &mut Vec<Act>) {
    let raw = raw.trim();
    for (prefix, persist) in [("SET/EXTSTATE/", false), ("SET/EXTSTATEPERSIST/", true)] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            let (section, key, value) = ext_parts(rest);
            if !section.is_empty() && !key.is_empty() {
                acts.push(Act::ExtState { section, key, value, persist });
            }
            return;
        }
    }
    let cmd = decoded(raw);
    let cmd = cmd.as_ref();
    if cmd == "SET/UNDO_BEGIN" {
        acts.push(Act::UndoBegin);
    } else if let Some(label) = cmd.strip_prefix("SET/UNDO_END/").or(cmd.strip_prefix("SET/UNDO/")).or((cmd == "SET/UNDO_END").then_some("")) {
        acts.push(Act::UndoEnd(label.to_string()));
    } else if let Some(rest) = cmd.strip_prefix("SET/TRACK/") {
        let mut parts = rest.splitn(3, '/');
        let (Some(n), Some(what), Some(v)) = (parts.next().and_then(|n| n.parse::<usize>().ok()), parts.next(), parts.next()) else { return };
        let Some(s) = track(view, n) else { return };
        let slot = n.checked_sub(1);
        if what == "P_NAME" {
            if slot.is_some() {
                acts.push(Act::Rename(slot, v.to_string()));
            }
            return;
        }
        let v = v.trim_end_matches(['g', 'e']);
        match what {
            "VOL" => {
                let relative = v.starts_with(['+', '-']);
                let db = v.parse::<f32>().ok().map(|v| if relative { s.db + v } else { db_of(v) });
                if let Some(db) = db {
                    acts.push(if n == 0 { Act::MasterVolume(db) } else { Act::SetVolume(slot, db) });
                }
            }
            "PAN" => {
                let pan = match v.strip_prefix('+') {
                    Some(by) => by.parse::<f32>().ok().map(|by| s.pan + by),
                    None => v.parse::<f32>().ok(),
                };
                if let Some(pan) = pan {
                    acts.push(if n == 0 { Act::MasterPan(pan) } else { Act::SetPan(slot, pan) });
                }
            }
            "SEND" => {
                let mut parts = v.splitn(3, '/');
                let (Some(route), Some(what), Some(v)) = (parts.next().and_then(route_of), parts.next(), parts.next()) else { return };
                let v = v.trim_end_matches(['e', 'E']);
                let change = match (what, v.parse::<f32>()) {
                    ("VOL", Ok(gain)) => RouteChange::Level(Move::To(db_of(gain))),
                    ("PAN", Ok(pan)) => RouteChange::Pan(Move::To(pan)),
                    ("MUTE", Ok(m)) if m < 0.0 => RouteChange::Mute(None),
                    ("MUTE", Ok(m)) => RouteChange::Mute(Some(m > 0.0)),
                    _ => return,
                };
                acts.push(Act::Route(slot.map_or(Whose::Master, Whose::Slot), route, change));
            }
            "MUTE" | "SOLO" | "RECARM" | "SEL" => {
                let Ok(v) = v.parse::<i32>() else { return };
                let state = match what {
                    "MUTE" => s.mute,
                    "SOLO" => s.solo,
                    "RECARM" => s.armed,
                    _ => s.selected,
                };
                if v >= 0 && (v > 0) == state {
                    return;
                }
                acts.push(match (what, slot) {
                    ("MUTE", None) => Act::MasterMute,
                    (_, None) => return,
                    ("MUTE", s) => Act::Mute(s),
                    ("SOLO", s) => Act::Solo(s),
                    ("RECARM", s) => Act::Arm(s),
                    (_, Some(k)) => Act::Select(k),
                });
            }
            _ => {}
        }
    } else if let Some(v) = cmd.strip_prefix("SET/POS/") {
        if let Ok(secs) = v.parse::<f64>() {
            acts.push(Act::Seek(secs.max(0.0)));
        }
    } else if let Some(v) = cmd.strip_prefix("SET/POS_STR/") {
        let secs = match v.split_once(':') {
            Some((m, s)) => m.parse::<f64>().ok().zip(s.parse::<f64>().ok()).map(|(m, s)| m * 60.0 + s),
            None => v.parse().ok(),
        };
        if let Some(secs) = secs {
            acts.push(Act::Seek(secs.max(0.0)));
        }
    } else if let Some(v) = cmd.strip_prefix("SET/REPEAT/") {
        if let Ok(v) = v.parse::<i32>()
            && (v < 0 || (v > 0) != view.transport().looping)
        {
            acts.push(Act::Command("loop"));
        }
    } else if let Some(v) = cmd.strip_prefix("SET/TEMPO/") {
        if let Ok(bpm) = v.parse::<f64>() {
            acts.push(Act::Tempo(bpm));
        }
    } else if let Ok(n) = cmd.parse::<u32>() {
        reaper_action(n, view, acts);
    } else if !cmd.is_empty() && !is_query(cmd) && !cmd.starts_with("SET/") {
        acts.push(Act::Run(cmd.trim_start_matches('_').to_string()));
    }
}

/// Whether `cmd` asks for something rather than changing it.
fn is_query(cmd: &str) -> bool {
    matches!(cmd, "TRANSPORT" | "BEATPOS" | "NTRACK" | "TRACK" | "MARKER" | "REGION" | "ACTIONS") || cmd.starts_with("TRACK/") || cmd.starts_with("GET/")
}

/// Write a name with the tabs and line breaks that would split its line taken out.
fn clean(out: &mut String, name: &str) {
    out.extend(name.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }));
}

/// REAPER's colour: Windows' byte order with a flag saying it's set, or 0 for none.
fn color(rgb: Option<u32>) -> u32 {
    rgb.map_or(0, |rgb| 0x0100_0000 | (rgb >> 16 & 0xFF) | (rgb & 0xFF00) | (rgb & 0xFF) << 16)
}

fn track_line(out: &mut String, n: usize, s: &Strip) {
    use super::model::StripKind;
    let flags = (s.kind == StripKind::Folder) as u32 | (s.selected as u32) << 1 | ((s.kind == StripKind::Instrument) as u32) << 2 | (s.mute as u32) << 3 | (s.solo as u32) << 4 | (s.armed as u32) << 6;
    let peak = s.meter[0].max(s.meter[1]);
    let peak = if peak > 0.0 { (daw_core::mix::gain_to_db(peak) * 10.0).round().max(-1500.0) as i32 } else { -1500 };
    out.push_str("TRACK\t");
    let _ = write!(out, "{n}\t");
    if n == 0 {
        out.push_str("MASTER");
    } else {
        clean(out, &s.name);
    }
    let (sends, receives, hw) = (s.track_sends().len(), s.receives.len(), s.hw);
    let _ = writeln!(out, "\t{flags}\t{:.6}\t{:.6}\t{peak}\t{peak}\t1.000000\t0\t{sends}\t{receives}\t{hw}\t{}", gain(s.db), s.pan, color(s.color));
}

/// Write text with REAPER's escapes for tabs, line breaks and backslashes.
fn escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
}

/// The number the web interface gives the track at `index` in the model's tracks, or -1 when
/// it isn't one it lists.
fn web_number(view: &View, index: usize) -> i64 {
    view.order.iter().position(|&i| i == index).map_or(-1, |at| at as i64 - view.start as i64 + 1)
}

/// Answer one command that asks for something.
fn query(raw: &str, view: &View, out: &mut String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("GET/EXTSTATE/") {
        let mut parts = rest.splitn(2, '/');
        let (section, key) = (decoded(parts.next().unwrap_or("")), decoded(parts.next().unwrap_or("")));
        out.push_str("EXTSTATE\t");
        escaped(out, &section);
        out.push('\t');
        escaped(out, &key);
        out.push('\t');
        escaped(out, view.model.ext.get(&section, &key).unwrap_or(""));
        out.push('\n');
        return;
    }
    let cmd = decoded(raw);
    let cmd = cmd.as_ref();
    let t = view.transport();
    let pos = &view.model.position;
    let tracks = view.order.len().min(view.size);
    match cmd {
        "TRANSPORT" => {
            let _ = write!(out, "TRANSPORT\t{}\t{:.6}\t{}\t", play_state(view), pos.secs, t.looping as u8);
            let secs = pos.secs.max(0.0);
            let m = (secs / 60.0).floor();
            let _ = write!(out, "{}:{:06.3}\t", m as u64, secs - m * 60.0);
            super::osc::write_beats(out, pos);
            out.push('\n');
        }
        "BEATPOS" => {
            let _ = writeln!(out, "BEATPOS\t{}\t{:.6}\t{:.6}\t{}\t{:.6}\t{}\t{}", play_state(view), pos.secs, pos.qn, pos.bar as u64, pos.beat, pos.num, pos.den);
        }
        "NTRACK" => {
            let _ = writeln!(out, "NTRACK\t{tracks}");
        }
        "TRACK" => {
            for n in 0..=tracks {
                if let Some(s) = track(view, n) {
                    track_line(out, n, s);
                }
            }
        }
        "MARKER" | "REGION" => {
            let (list, marks) = if cmd == "MARKER" { ("MARKER", &view.model.markers) } else { ("REGION", &view.model.regions) };
            let _ = writeln!(out, "{list}_LIST");
            for (k, m) in marks.iter().enumerate() {
                out.push_str(list);
                out.push('\t');
                clean(out, &m.name);
                if cmd == "MARKER" {
                    let _ = writeln!(out, "\t{}\t{:.6}\t{}", k + 1, m.start, color(m.color));
                } else {
                    let _ = writeln!(out, "\t{}\t{:.6}\t{:.6}\t{}", k + 1, m.start, m.end, color(m.color));
                }
            }
            let _ = writeln!(out, "{list}_LIST_END");
        }
        "ACTIONS" => {
            for (id, title) in &view.model.actions {
                let _ = write!(out, "ACTION\t{id}\t");
                clean(out, title);
                out.push('\n');
            }
        }
        "GET/REPEAT" => {
            let _ = writeln!(out, "GET/REPEAT\t{}", t.looping as u8);
        }
        _ => {
            if let Some(rest) = cmd.strip_prefix("GET/TRACK/")
                && let Some((n, y)) = rest.split_once("/SEND/")
            {
                let (Ok(n), Ok(y)) = (n.parse::<usize>(), y.parse::<i64>()) else { return };
                let Some(r) = track(view, n).and_then(|s| route_view(s, y)) else { return };
                let other = r.other.map_or(-1, |i| web_number(view, i));
                let _ = writeln!(out, "SEND\t{n}\t{y}\t{}\t{:.6}\t{:.6}\t{other}", (r.mute as u32) << 3, gain(r.db), r.pan);
                return;
            }
            if let Some(range) = cmd.strip_prefix("TRACK/") {
                let (a, b) = match range.split_once('-') {
                    Some((a, b)) => (a.parse::<usize>().ok(), b.parse::<usize>().ok()),
                    None => (range.parse().ok(), range.parse().ok()),
                };
                if let (Some(a), Some(b)) = (a, b) {
                    for n in a..=b.min(tracks) {
                        if let Some(s) = track(view, n) {
                            track_line(out, n, s);
                        }
                    }
                }
            } else if let Some(id) = cmd.strip_prefix("GET/")
                && !id.contains('/')
            {
                let state = match id {
                    "40364" | "metronome" => t.metronome as i32,
                    "1068" | "loop" => t.looping as i32,
                    "1013" | "record" => t.recording as i32,
                    "1007" | "40044" | "play-pause" | "play-stop" => t.playing as i32,
                    _ => -1,
                };
                let _ = writeln!(out, "CMDSTATE\t{id}\t{state}");
            }
        }
    }
}

impl Surface for Web {
    fn open(&mut self, _out: &mut Out) {
        self.pending.clear();
    }

    fn receive(&mut self, message: &[u8], view: &View, acts: &mut Vec<Act>, _out: &mut Out) {
        let Some((id, commands)) = message.split_first_chunk::<8>() else { return };
        let commands = String::from_utf8_lossy(commands).into_owned();
        if commands.split(';').any(|c| c.trim().starts_with("SET/UNDO/")) {
            acts.push(Act::UndoBegin);
        }
        for cmd in commands.split(';') {
            set(cmd, view, acts);
        }
        self.pending.push((u64::from_le_bytes(*id), commands));
    }

    fn show(&mut self, view: &View, out: &mut Out) {
        let mut text = String::new();
        for (id, commands) in self.pending.drain(..) {
            text.clear();
            for cmd in commands.split(';') {
                query(cmd, view, &mut text);
            }
            let b = out.open();
            b.extend_from_slice(&id.to_le_bytes());
            b.extend_from_slice(text.as_bytes());
            out.end();
        }
    }

    fn close(&mut self, _out: &mut Out) {}

    fn status(&self) -> Option<String> {
        Some(self.status.clone())
    }

    fn wants_actions(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
