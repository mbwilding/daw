//! REAPER projects (.rpp), read into a project of our own. They're never written back: saving
//! one makes a .daw.

use crate::automation::{Lane, Mode, Target, VOLUME_MIN};
use crate::curve::{Curve, Point, Shape};
use crate::file::FileError;
use crate::plugin::{Blob, PluginRef};
use crate::project::{ChannelMode, FadeShape, FxSlot, Item, Marker, PluginFormat, Project, Region, Rgb, SendMode, SendSignal, Source, Take, Track, TrackId, TrackSend, PALETTE};
use crate::stretch::{MAX_RATE, MIN_RATE};
use crate::tempo::{MAX_BPM, MIN_BPM};
use crate::{Cc, Chans, Note, Signature, StretchMarker, Tempo, TempoMap, Timebase};
use base64::Engine as _;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "rpp";

/// Deeper than any real project nests its chunks.
const MAX_DEPTH: usize = 64;

/// The most times a looped MIDI item's notes repeat, and the most notes the repeats make.
const MAX_LOOPS: usize = 4096;
const MAX_NOTES: usize = 1_000_000;

pub fn is_rpp(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Read the REAPER project at `path`, named after it, with its media found from its folder.
pub fn load(path: &Path) -> Result<Project, FileError> {
    let bytes = std::fs::read(path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut p = read(&String::from_utf8_lossy(&bytes), dir).map_err(FileError::Decode)?;
    if let Some(stem) = path.file_stem() {
        p.name = stem.to_string_lossy().into_owned();
    }
    Ok(p)
}

/// Convert a REAPER project's text, with relative media paths found from `dir`. Anything it
/// doesn't know is left out.
pub fn read(text: &str, dir: &Path) -> Result<Project, String> {
    let root = parse(text)?;
    let proj = root.chunks("REAPER_PROJECT").next().ok_or("not a REAPER project")?;
    let bgr = !proj.arg(1).is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        ["osx", "macos", "linux"].iter().any(|k| v.contains(k))
    });
    let mut p = Project { tempo: tempo(proj), ..Project::default() };
    let cx = Cx { dir, tempo: TempoMap::new(p.tempo.clone()), bgr };
    let (mut selection, mut loop_points) = (None, None);
    let mut master_fx = true;
    let mut open: Vec<(&str, Region)> = Vec::new();
    each_line(proj, |v| match v[0] {
        "LOOP" => p.looping = flag(v, 1),
        "SELECTION" => selection = num(v, 1).zip(num(v, 2)),
        "SELECTION2" => loop_points = num(v, 1).zip(num(v, 2)),
        "TIMELOCKMODE" => p.timebase = timebase(num(v, 1)).unwrap_or_default(),
        "MASTER_VOLUME" => {
            p.master.volume_db = db(num(v, 1).unwrap_or(1.0));
            p.master.pan = pan(num(v, 2));
        }
        "MASTERMUTESOLO" => p.master.mute = int(v, 1).unwrap_or(0) & 1 != 0,
        "MASTER_FX" => master_fx = flag(v, 1),
        "MARKER" => marker(v, &cx, &mut p, &mut open),
        _ => {}
    });
    p.markers.sort_by(|a, b| a.position.total_cmp(&b.position));
    p.regions.sort_by(|a, b| a.start.total_cmp(&b.start));
    if let Some(range) = loop_points.filter(|(a, b)| b > a).or(selection.filter(|(a, b)| b > a)) {
        p.loop_range = range;
    }
    if let Some(c) = proj.chunk("MASTERFXLIST") {
        p.master.fx = fx_chain(c, master_fx);
    }
    p.master.automation = lanes(proj, &[("MASTERVOLENV2", Target::Volume), ("MASTERVOLENV", Target::Volume), ("MASTERPANENV2", Target::Pan), ("MASTERPANENV", Target::Pan)]);
    tracks(proj, &cx, &mut p);
    p.assign_item_ids();
    Ok(p)
}

/// What converting needs to hand: where media is, the tempo to place MIDI by, and whether
/// colours are stored blue first, as on Windows.
struct Cx<'d> {
    dir: &'d Path,
    tempo: TempoMap,
    bgr: bool,
}

/// A chunk: `<NAME args`, the lines and chunks inside it in order, then `>`.
#[derive(Debug, Default)]
struct Chunk<'a> {
    head: Vec<&'a str>,
    nodes: Vec<Node<'a>>,
}

#[derive(Debug)]
enum Node<'a> {
    Line(&'a str),
    Chunk(Chunk<'a>),
}

impl<'a> Chunk<'a> {
    fn name(&self) -> &str {
        self.head.first().copied().unwrap_or("")
    }

    fn arg(&self, i: usize) -> Option<&'a str> {
        self.head.get(i + 1).copied()
    }

    fn lines(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.nodes.iter().filter_map(|n| match n {
            Node::Line(l) => Some(*l),
            Node::Chunk(_) => None,
        })
    }

    fn chunks<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Chunk<'a>> {
        self.nodes.iter().filter_map(move |n| match n {
            Node::Chunk(c) if c.name() == name => Some(c),
            _ => None,
        })
    }

    fn chunk(&self, name: &str) -> Option<&Chunk<'a>> {
        self.nodes.iter().find_map(|n| match n {
            Node::Chunk(c) if c.name() == name => Some(c),
            _ => None,
        })
    }
}

/// Space separated tokens; `"`, `'` or a backtick quote one with spaces in it.
fn tokens(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        let c = rest.chars().next()?;
        let (token, after) = if matches!(c, '"' | '\'' | '`') {
            let body = &rest[1..];
            match body.find(c) {
                Some(end) => (&body[..end], &body[end + 1..]),
                None => (body, ""),
            }
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        };
        rest = after;
        Some(token)
    })
}

/// The chunks in `text`, under an unnamed root. A chunk left open closes at the end.
fn parse(text: &str) -> Result<Chunk<'_>, String> {
    fn close<'a>(stack: &mut Vec<Chunk<'a>>) {
        if stack.len() > 1
            && let Some(c) = stack.pop()
            && let Some(top) = stack.last_mut()
        {
            top.nodes.push(Node::Chunk(c));
        }
    }
    let mut stack = vec![Chunk::default()];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix('<') {
            if stack.len() > MAX_DEPTH {
                return Err("the project's chunks are nested too deeply".into());
            }
            stack.push(Chunk { head: tokens(rest).collect(), nodes: Vec::new() });
        } else if line == ">" {
            close(&mut stack);
        } else if let Some(top) = stack.last_mut() {
            top.nodes.push(Node::Line(line));
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    Ok(stack.pop().unwrap_or_default())
}

/// Call `f` with each line's tokens, reusing one buffer.
fn each_line<'a>(c: &Chunk<'a>, mut f: impl FnMut(&[&'a str])) {
    let mut buf = Vec::new();
    for line in c.lines() {
        buf.clear();
        buf.extend(tokens(line));
        if !buf.is_empty() {
            f(&buf);
        }
    }
}

fn num(v: &[&str], i: usize) -> Option<f64> {
    v.get(i)?.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A whole number, also when written with a fraction.
fn int(v: &[&str], i: usize) -> Option<i64> {
    num(v, i).map(|x| x as i64)
}

fn flag(v: &[&str], i: usize) -> bool {
    num(v, i).is_some_and(|x| x != 0.0)
}

/// A linear gain as dB.
fn db(gain: f64) -> f32 {
    crate::mix::clamp_db(crate::mix::gain_to_db(gain.abs() as f32))
}

fn pan(v: Option<f64>) -> f32 {
    crate::mix::clamp_pan(v.unwrap_or(0.0) as f32)
}

/// A REAPER colour: it counts only with its 0x1000000 flag set, and Windows keeps it blue first.
fn colour(v: Option<&str>, bgr: bool) -> Option<Rgb> {
    let n: i64 = v?.parse().ok()?;
    if n & 0x100_0000 == 0 {
        return None;
    }
    let n = (n & 0xFF_FFFF) as u32;
    Some(Rgb(if bgr { ((n & 0xFF) << 16) | (n & 0xFF00) | ((n >> 16) & 0xFF) } else { n }))
}

fn timebase(v: Option<f64>) -> Option<Timebase> {
    match v? as i64 {
        0 => Some(Timebase::Time),
        1 => Some(Timebase::BeatsStretch),
        2 => Some(Timebase::Beats),
        3 => Some(Timebase::AutoStretch),
        _ => None,
    }
}

fn shape(v: Option<f64>) -> Shape {
    match v.unwrap_or(0.0) as i64 {
        1 => Shape::Square,
        2 => Shape::Slow,
        3 => Shape::FastStart,
        4 => Shape::FastEnd,
        5 => Shape::Bezier,
        _ => Shape::Linear,
    }
}

/// The tempo and time signature, with the tempo envelope's points moved from seconds to
/// quarter notes. Ramps other than square are taken as straight, so every point keeps its time.
fn tempo(proj: &Chunk) -> Tempo {
    let mut t = Tempo::default();
    each_line(proj, |v| {
        if v[0] == "TEMPO" {
            t.bpm = num(v, 1).unwrap_or(120.0).clamp(MIN_BPM, MAX_BPM);
            t.num = int(v, 2).filter(|n| (1..=64).contains(n)).unwrap_or(4) as u32;
            t.den = int(v, 3).filter(|n| (1..=64).contains(n)).unwrap_or(4) as u32;
        }
    });
    let Some(env) = proj.chunk("TEMPOENVEX") else { return t };
    let mut points = Vec::new();
    each_line(env, |v| {
        if v[0] == "PT"
            && let (Some(at), Some(bpm)) = (num(v, 1), num(v, 2))
        {
            let sig = int(v, 4).filter(|&s| s > 0).map(|s| ((s & 0xFFFF) as u32, (s >> 16) as u32)).filter(|&(n, d)| (1..=64).contains(&n) && (1..=64).contains(&d));
            points.push((at.max(0.0), bpm.clamp(MIN_BPM, MAX_BPM), shape(num(v, 3)) == Shape::Square, sig));
        }
    });
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut secs, mut bpm, mut square, mut qn) = (0.0, t.bpm, true, 0.0);
    for (k, &(at, value, sq, sig)) in points.iter().enumerate() {
        if k == 0 && at <= 1e-9 {
            t.bpm = value;
            t.shape = if sq { Shape::Square } else { Shape::Linear };
            if let Some((n, d)) = sig {
                (t.num, t.den) = (n, d);
            }
        } else {
            qn += span_qn(at - secs, bpm, value, square);
            t.changes.push(Point { at: qn, value, shape: if sq { Shape::Square } else { Shape::Linear }, tension: 0.0 });
            if let Some((n, d)) = sig {
                let bar = t.bar_at_qn(qn).round().max(0.0) as u32;
                if bar == 0 {
                    (t.num, t.den) = (n, d);
                } else if t.signature(bar as f64) != (n, d) {
                    t.signatures.push(Signature { bar, num: n, den: d });
                }
            }
        }
        (secs, bpm, square) = (at, value, sq);
    }
    t
}

/// Quarter notes in `secs` of tempo going from `c0` to `c1`: held, or straight in quarter notes
/// as [`Tempo`] ramps.
fn span_qn(secs: f64, c0: f64, c1: f64, square: bool) -> f64 {
    if square || (c1 - c0).abs() < 1e-9 { secs * c0 / 60.0 } else { secs * (c1 - c0) / (60.0 * (c1 / c0).ln()) }
}

/// A marker, or one end of a region: its start opens it and the next region line with its
/// number closes it.
fn marker<'a>(v: &[&'a str], cx: &Cx, p: &mut Project, open: &mut Vec<(&'a str, Region)>) {
    let (Some(&idx), Some(at)) = (v.get(1), num(v, 2)) else { return };
    let name = v.get(3).copied().unwrap_or("").to_string();
    if int(v, 4).unwrap_or(0) & 1 == 0 {
        p.markers.push(Marker { position: at, name });
        return;
    }
    if let Some(k) = open.iter().position(|(i, _)| *i == idx) {
        let (_, mut r) = open.swap_remove(k);
        r.end = at.max(r.start);
        p.regions.push(r);
    } else {
        let color = colour(v.get(5).copied(), cx.bgr).unwrap_or(PALETTE[(p.regions.len() + open.len()) % PALETTE.len()]);
        open.push((idx, Region { name, start: at, end: at, color }));
    }
}

/// A send waiting for every track to exist, with what it carries.
struct Recv {
    from: usize,
    to: usize,
    send: TrackSend,
    audio: bool,
    midi: bool,
}

fn tracks(proj: &Chunk, cx: &Cx, p: &mut Project) {
    let mut folders: Vec<TrackId> = Vec::new();
    let mut recvs = Vec::new();
    for (k, c) in proj.chunks("TRACK").enumerate() {
        let mut t = p.new_track();
        t.parent = folders.last().copied();
        let (bus, close) = track(c, &mut t, cx, k, &mut recvs);
        match bus {
            1 => folders.push(t.id),
            2 => {
                for _ in 0..close.unsigned_abs().max(1) {
                    folders.pop();
                }
            }
            _ => {}
        }
        p.tracks.push(t);
    }
    for r in recvs {
        if r.from == r.to || r.to >= p.tracks.len() {
            continue;
        }
        let to = p.tracks[r.to].id;
        let Some(src) = p.tracks.get_mut(r.from) else { continue };
        let midi_items = src.items.iter().any(|i| i.notes().is_some());
        let signal = match (r.audio, r.midi) {
            (true, true) if midi_items => SendSignal::Both,
            (true, _) => SendSignal::Audio,
            (false, true) => SendSignal::Midi,
            (false, false) => continue,
        };
        src.sends.push(TrackSend { to, signal, ..r.send });
    }
}

/// Fill `t` from its chunk. Returns its folder state: 1 starts a folder, 2 ends as many as the
/// second number says.
fn track(c: &Chunk, t: &mut Track, cx: &Cx, index: usize, recvs: &mut Vec<Recv>) -> (i64, i64) {
    let mut bus = (0, 0);
    let mut fx_on = true;
    each_line(c, |v| match v[0] {
        "NAME" => {
            if let Some(n) = v.get(1).filter(|n| !n.trim().is_empty()) {
                t.name = n.to_string();
            }
        }
        "PEAKCOL" => {
            if let Some(c) = colour(v.get(1).copied(), cx.bgr) {
                t.color = c;
            }
        }
        "VOLPAN" => {
            t.volume_db = db(num(v, 1).unwrap_or(1.0));
            t.pan = pan(num(v, 2));
        }
        "MUTESOLO" => {
            t.mute = flag(v, 1);
            t.solo = flag(v, 2);
            t.solo_defeat = flag(v, 3);
        }
        "IPHASE" => t.polarity = flag(v, 1),
        "ISBUS" => bus = (int(v, 1).unwrap_or(0), int(v, 2).unwrap_or(0)),
        "BUSCOMP" => {
            t.collapsed = int(v, 1) == Some(2);
            t.mixer_collapsed = flag(v, 2);
        }
        "MAINSEND" => {
            t.parent_send = flag(v, 1);
            t.parent_chans.to = (int(v, 2).unwrap_or(0).max(0) / 2).min(crate::chans::MAX_PAIRS as i64 - 1) as u8;
        }
        "NCHAN" => t.channels = crate::chans::clamp_channels(int(v, 1).unwrap_or(2).clamp(2, 64) as u8),
        "FX" => fx_on = flag(v, 1),
        "BEAT" => t.timebase = timebase(num(v, 1)),
        "AUTOMODE" => {
            t.auto_mode = match int(v, 1) {
                Some(2) => Mode::Touch,
                Some(3) => Mode::Write,
                Some(4 | 5) => Mode::Latch,
                _ => Mode::Read,
            }
        }
        "SHOWINMIX" => {
            t.hide_in_mixer = num(v, 1) == Some(0.0);
            t.hide_in_arrange = num(v, 4) == Some(0.0);
        }
        "AUXRECV" => {
            if let Some(r) = recv(v, index) {
                recvs.push(r);
            }
        }
        _ => {}
    });
    if let Some(fx) = c.chunk("FXCHAIN") {
        t.fx = fx_chain(fx, fx_on);
    }
    t.items = c.chunks("ITEM").filter_map(|i| item(i, cx)).collect();
    t.automation = lanes(c, &[("VOLENV2", Target::Volume), ("PANENV2", Target::Pan)]);
    bus
}

/// An `AUXRECV` line: the track it comes from, how and how loud, and which channels.
fn recv(v: &[&str], to: usize) -> Option<Recv> {
    let from = usize::try_from(int(v, 1)?).ok()?;
    let mode = match int(v, 2) {
        Some(1) => SendMode::PreFx,
        Some(2 | 3) => SendMode::PreFader,
        _ => SendMode::PostFader,
    };
    let src = int(v, 8).unwrap_or(0);
    let dst = int(v, 9).unwrap_or(0).max(0);
    let pair = |ch: i64| ((ch & 1023) / 2).min(crate::chans::MAX_PAIRS as i64 - 1) as u8;
    let send = TrackSend {
        level_db: db(num(v, 3).unwrap_or(1.0)),
        pan: pan(num(v, 4)),
        mute: flag(v, 5),
        mono: flag(v, 6) || (src >= 0 && src & 1024 != 0),
        polarity: flag(v, 7),
        mode,
        chans: Chans { from: if src >= 0 { pair(src) } else { 0 }, to: pair(dst) },
        ..TrackSend::new(TrackId(0))
    };
    Some(Recv { from, to, send, audio: src >= 0, midi: int(v, 11).is_none_or(|m| m & 31 != 31) })
}

/// The first of each envelope chunk named in `kinds` that has points, as a lane.
fn lanes(c: &Chunk, kinds: &[(&str, Target)]) -> Vec<Lane> {
    let mut out: Vec<Lane> = Vec::new();
    for &(name, target) in kinds {
        if out.iter().any(|l| l.target == target) {
            continue;
        }
        if let Some(lane) = c.chunk(name).and_then(|e| lane(e, target)) {
            out.push(lane);
        }
    }
    out
}

/// A volume or pan envelope as a lane. Volume is read as gain; one in fader scaling is left
/// out, not knowing REAPER's fader curve. Pan is upside down in REAPER: 1 is left.
fn lane(c: &Chunk, target: Target) -> Option<Lane> {
    let mut lane = Lane::new(target);
    let mut fader = false;
    let mut points = Vec::new();
    each_line(c, |v| match v[0] {
        "ACT" => lane.off = !flag(v, 1),
        "VOLTYPE" => fader = int(v, 1) == Some(1),
        "PT" => {
            if let (Some(at), Some(value)) = (num(v, 1), num(v, 2)) {
                let value = match target {
                    Target::Volume => (db(value) as f64).max(VOLUME_MIN),
                    _ => (-value).clamp(-1.0, 1.0),
                };
                points.push(Point { at, value, shape: shape(num(v, 3)), tension: num(v, 7).unwrap_or(0.0).clamp(-1.0, 1.0) });
            }
        }
        _ => {}
    });
    if points.is_empty() || (fader && target == Target::Volume) {
        return None;
    }
    lane.curve = Curve::new(points);
    Some(lane)
}

/// A chain's plugins in order, each bypassed as the `BYPASS` line before it says, and all of
/// them when the chain is off.
fn fx_chain(c: &Chunk, on: bool) -> Vec<FxSlot> {
    let mut out = Vec::new();
    let mut bypass = false;
    for n in &c.nodes {
        match n {
            Node::Line(l) => {
                let v: Vec<&str> = tokens(l).take(3).collect();
                if v.first() == Some(&"BYPASS") {
                    bypass = flag(&v, 1) || flag(&v, 2);
                }
            }
            Node::Chunk(p) => {
                if let Some(mut slot) = plugin(p) {
                    slot.bypass = bypass || !on;
                    out.push(slot);
                }
                bypass = false;
            }
        }
    }
    out
}

/// A VST, VST3, CLAP, AU or JS plugin, found by its id as the scanner records it, with its
/// saved state where REAPER's form of it can be unwrapped. Other kinds are left out.
fn plugin(c: &Chunk) -> Option<FxSlot> {
    if c.name() == "JS" {
        return js(c);
    }
    let (kind, rest) = c.arg(0)?.split_once(':')?;
    let (format, instrument) = match (c.name(), kind.trim()) {
        ("VST", "VST") => (PluginFormat::Vst2, false),
        ("VST", "VSTi") => (PluginFormat::Vst2, true),
        ("VST", "VST3") => (PluginFormat::Vst3, false),
        ("VST", "VST3i") => (PluginFormat::Vst3, true),
        ("CLAP", "CLAP") => (PluginFormat::Clap, false),
        ("CLAP", "CLAPi") => (PluginFormat::Clap, true),
        ("AU", "AU") => (PluginFormat::Au, false),
        ("AU", "AUi") => (PluginFormat::Au, true),
        _ => return None,
    };
    let (name, vendor) = name_vendor(rest.trim());
    let mut state = BTreeMap::new();
    let mut put = |key: &str, bytes: &[u8]| {
        if !bytes.is_empty() {
            state.insert(key.to_string(), Blob::from_bytes(bytes));
        }
    };
    let id = match format {
        PluginFormat::Vst3 => {
            if let Some((body, _)) = decode(c).as_deref().and_then(unwrap_vst) {
                let (processor, controller) = split_vst3(body);
                put("processor", processor);
                put("controller", controller);
            }
            c.head.iter().skip(2).find_map(|a| a.split_once('{')).map(|(_, h)| h.trim_end_matches('}').to_ascii_uppercase()).unwrap_or_default()
        }
        PluginFormat::Vst2 => {
            if let Some((body, true)) = decode(c).as_deref().and_then(unwrap_vst) {
                put("chunk", body);
            }
            let number = |a: &str| a.split(['<', '{']).next().and_then(|n| n.parse::<i64>().ok());
            let uid = c.arg(4).and_then(number).or_else(|| c.head.iter().skip(2).filter(|a| a.contains('<')).find_map(|a| number(a)));
            uid.map(|n| daw_vst2_sys::id_text(n as u32 as i32)).unwrap_or_default()
        }
        PluginFormat::Clap => {
            if let Some(bytes) = c.chunk("STATE").and_then(decode) {
                put("state", &bytes);
            }
            c.arg(1).unwrap_or_default().to_string()
        }
        _ => {
            if let Some((body, _)) = decode(c).as_deref().and_then(unwrap_vst) {
                put("class-info", body);
            }
            c.arg(1).unwrap_or_default().to_string()
        }
    };
    let mut r = PluginRef::new(id, vendor, None);
    r.instrument = instrument;
    r.state = state;
    Some(FxSlot::plugin(name, format, r))
}

/// A JS effect, by its path under REAPER's Effects folder. The first line holds each slider's
/// value, `-` for numbers it has no slider for; base64 lines after it hold what `@serialize`
/// wrote. The slot is named after the file.
fn js(c: &Chunk) -> Option<FxSlot> {
    let path = c.arg(0)?.replace('\\', "/");
    let sliders: String = c
        .lines()
        .next()
        .map(|l| tokens(l).enumerate().filter_map(|(i, v)| v.parse::<f64>().ok().map(|x| format!("slider{}={x}\n", i + 1))).collect())
        .unwrap_or_default();
    let mut r = PluginRef::new(path.clone(), "", None);
    if !sliders.is_empty() {
        r.state.insert("sliders".into(), Blob::from_bytes(sliders.as_bytes()));
    }
    let mut serial = Vec::new();
    for line in c.lines().skip(1) {
        match base64::engine::general_purpose::STANDARD.decode(line.trim()) {
            Ok(b) => serial.extend(b),
            Err(_) => break,
        }
    }
    if !serial.is_empty() {
        r.state.insert("serialize".into(), Blob::from_bytes(&serial));
    }
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    Some(FxSlot::plugin(name, PluginFormat::Js, r))
}

/// A plugin's name and vendor from REAPER's "Name (Vendor)", leaving off a channel count after.
fn name_vendor(s: &str) -> (&str, &str) {
    fn trailing_group(s: &str) -> Option<usize> {
        if !s.ends_with(')') {
            return None;
        }
        let mut depth = 0;
        for (i, c) in s.char_indices().rev() {
            match c {
                ')' => depth += 1,
                '(' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let mut s = s.trim();
    while let Some(open) = trailing_group(s) {
        let inner = &s[open + 1..s.len() - 1];
        let head = s[..open].trim_end();
        if head.is_empty() {
            break;
        }
        let io = inner.chars().any(|c| c.is_ascii_digit()) && (inner.ends_with("out") || inner.ends_with("ch") || inner.contains("->"));
        s = head;
        if !io {
            return (s, inner);
        }
    }
    (s, "")
}

/// The base64 lines of a chunk as bytes, or `None` if one doesn't decode. Lines with spaces
/// aren't data and are passed over.
fn decode(c: &Chunk) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for line in c.lines().filter(|l| !l.contains([' ', '\t', '"'])) {
        out.extend(base64::engine::general_purpose::STANDARD.decode(line).ok()?);
    }
    (!out.is_empty()).then_some(out)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The plugin's own bytes inside REAPER's wrapping of a VST or VST3: its id, a magic number,
/// the pin maps, the size, then the bytes. True when they're its saved chunk; false when they're
/// its parameter values, which can't be matched to names without it.
fn unwrap_vst(data: &[u8]) -> Option<(&[u8], bool)> {
    let magic = u32_at(data, 4)?;
    if magic != 0xFEED_5EEE && magic != 0xFEED_5EEF {
        return None;
    }
    let ins = u32_at(data, 8)? as usize;
    let at = 12usize.checked_add(ins.checked_mul(8)?)?;
    let outs = u32_at(data, at)? as usize;
    let at = at.checked_add(4)?.checked_add(outs.checked_mul(8)?)?;
    let size = u32_at(data, at)? as usize;
    let start = at.checked_add(12)?;
    let body = data.get(start..)?;
    Some((&body[..size.min(body.len())], magic == 0xFEED_5EEE))
}

/// A VST3's processor and controller state. REAPER writes the processor's size, a 1, its
/// bytes, then the controller's size in eight bytes and its bytes; anything else is taken as
/// the processor's alone.
fn split_vst3(body: &[u8]) -> (&[u8], &[u8]) {
    let parts = || {
        let n = u32_at(body, 0)? as usize;
        if u32_at(body, 4)? != 1 {
            return None;
        }
        let processor = body.get(8..8usize.checked_add(n)?)?;
        let rest = &body[8 + n..];
        let m = u64::from_le_bytes(rest.get(..8)?.try_into().ok()?) as usize;
        Some((processor, rest.get(8..8usize.checked_add(m)?).unwrap_or(&[])))
    };
    parts().unwrap_or((body, &[]))
}

/// What a take plays, as read before its item is known.
enum Src {
    File(PathBuf),
    Midi(Midi),
}

/// A MIDI source's notes and controllers in its own beats, how long it is in beats, and the
/// tempo it keeps when it ignores the project's.
struct Midi {
    notes: Vec<Note>,
    cc: Vec<Cc>,
    len: f64,
    fixed: Option<f64>,
}

/// One take of an item, as REAPER keeps it.
struct TakeInfo {
    name: Option<String>,
    source: Option<(Src, f64)>,
    offset: f64,
    rate: f64,
    pitch: f64,
    preserve: bool,
    gain: f64,
    channels: ChannelMode,
    stretch: Vec<(f64, f64)>,
    selected: bool,
    color: Option<Rgb>,
}

impl TakeInfo {
    fn new(selected: bool) -> Self {
        TakeInfo { name: None, source: None, offset: 0.0, rate: 1.0, pitch: 0.0, preserve: true, gain: 1.0, channels: ChannelMode::Normal, stretch: Vec::new(), selected, color: None }
    }
}

fn fade(v: &[&str]) -> (f64, FadeShape) {
    let auto = num(v, 3).unwrap_or(0.0);
    let len = if auto > 0.0 { auto } else { num(v, 2).unwrap_or(0.0) };
    let shape = match int(v, 4) {
        Some(0) => FadeShape::Linear,
        Some(2 | 4) => FadeShape::Slow,
        Some(3) => FadeShape::Fast,
        Some(5 | 6) => FadeShape::SCurve,
        _ => FadeShape::EqualPower,
    };
    (len.max(0.0), shape)
}

/// Stretch markers: pairs of a place in the item and the source time there, `+` between.
fn stretch_markers(v: &[&str]) -> Vec<(f64, f64)> {
    v.split(|t| *t == "+").filter_map(|g| num(g, 0).zip(num(g, 1))).collect()
}

/// An item and its takes. Takes without a source REAPER can play are left out, and so is an
/// item with none. The playing take's offset, rate and stretch markers become the item's.
fn item(c: &Chunk, cx: &Cx) -> Option<Item> {
    let mut takes = vec![TakeInfo::new(false)];
    let (mut position, mut length, mut looped, mut muted, mut gain) = (0.0, 0.0, false, false, 1.0);
    let (mut fade_in, mut fade_out) = ((0.0, FadeShape::default()), (0.0, FadeShape::default()));
    let (mut color, mut timebase_of) = (None, None);
    let mut buf = Vec::new();
    for n in &c.nodes {
        let Node::Line(line) = n else {
            if let (Node::Chunk(s), Some(t)) = (n, takes.last_mut())
                && s.name() == "SOURCE"
            {
                t.source = source(s, cx);
            }
            continue;
        };
        buf.clear();
        buf.extend(tokens(line));
        let v = buf.as_slice();
        if v.first() == Some(&"TAKE") {
            takes.push(TakeInfo::new(v.contains(&"SEL")));
            continue;
        }
        let Some(t) = takes.last_mut() else { continue };
        match v.first().copied() {
            Some("POSITION") => position = num(v, 1).unwrap_or(0.0).max(0.0),
            Some("LENGTH") => length = num(v, 1).unwrap_or(0.0).max(0.0),
            Some("LOOP") => looped = flag(v, 1),
            Some("MUTE") => muted = flag(v, 1),
            Some("FADEIN") => fade_in = fade(v),
            Some("FADEOUT") => fade_out = fade(v),
            Some("COLOR") => color = colour(v.get(1).copied(), cx.bgr),
            Some("BEAT") => timebase_of = timebase(num(v, 1)),
            Some("VOLPAN") => {
                gain = num(v, 1).unwrap_or(1.0);
                t.gain = num(v, 3).unwrap_or(1.0);
            }
            Some("TAKEVOLPAN") => t.gain = num(v, 2).unwrap_or(1.0),
            Some("NAME") => t.name = v.get(1).filter(|n| !n.is_empty()).map(|n| n.to_string()),
            Some("SOFFS") => t.offset = num(v, 1).unwrap_or(0.0),
            Some("PLAYRATE") => {
                t.rate = num(v, 1).filter(|r| *r > 0.0).unwrap_or(1.0).clamp(MIN_RATE, MAX_RATE);
                t.preserve = num(v, 2).is_none_or(|p| p != 0.0);
                t.pitch = num(v, 3).unwrap_or(0.0).clamp(-48.0, 48.0);
            }
            Some("CHANMODE") => {
                t.channels = match int(v, 1) {
                    Some(1) => ChannelMode::Reverse,
                    Some(2) => ChannelMode::Mono,
                    Some(3) => ChannelMode::Left,
                    Some(4) => ChannelMode::Right,
                    _ => ChannelMode::Normal,
                }
            }
            Some("TAKECOLOR") => t.color = colour(v.get(1).copied(), cx.bgr),
            Some("SM") => t.stretch = stretch_markers(&v[1..]),
            _ => {}
        }
    }
    takes.retain(|t| t.source.is_some());
    let active = takes.iter().position(|t| t.selected).unwrap_or(0);
    let a = takes.get(active)?;
    let midi = matches!(a.source, Some((Src::Midi(_), _)));
    let start = a.source.as_ref().map_or(0.0, |s| s.1);
    let rate = if midi { 1.0 } else { a.rate };
    let offset = (a.offset + start) / rate;
    let mut item = Item::audio("", position, length);
    item.offset = offset;
    item.gain_db = db(gain * a.gain);
    (item.fade_in, item.fade_in_shape) = fade_in;
    (item.fade_out, item.fade_out_shape) = fade_out;
    item.muted = muted;
    item.color = color.or(a.color);
    item.timebase = timebase_of;
    item.channels = a.channels;
    if !midi {
        (item.rate, item.pitch, item.preserve_pitch) = (rate, a.pitch, a.preserve);
        item.stretch = a.stretch.iter().map(|&(pos, src)| StretchMarker { pos: (a.offset + start + pos) / rate, source: src + start }).collect();
    }
    let origin = cx.tempo.qn_at(position - offset);
    item.takes = takes
        .into_iter()
        .filter_map(|t| {
            let (src, start) = t.source?;
            let source = match src {
                Src::File(path) if crate::project::is_image(&path) => Source::Image { path },
                Src::File(path) => Source::Audio { path },
                Src::Midi(m) => midi_source(m, position - (t.offset + start), origin, position + length, looped, &cx.tempo),
            };
            let take = match source {
                Source::Audio { path } => Take::audio(path),
                Source::Image { path } => Take::image(path),
                s => Take { source: s, ..Take::midi(Vec::new()) },
            };
            Some(match t.name {
                Some(name) => Take { name, ..take },
                None => take,
            })
        })
        .collect();
    item.active_take = active.min(item.takes.len().saturating_sub(1));
    Some(item)
}

/// A take's source: a file, MIDI, or a section of either, with how far into it the section
/// starts. Sources that play nothing REAPER would hear here are `None`.
fn source(c: &Chunk, cx: &Cx) -> Option<(Src, f64)> {
    match c.arg(0)? {
        "SECTION" => {
            let mut start = 0.0;
            each_line(c, |v| {
                if v[0] == "STARTPOS" {
                    start = num(v, 1).unwrap_or(0.0);
                }
            });
            let (src, inner) = source(c.chunk("SOURCE")?, cx)?;
            Some((src, start + inner))
        }
        "MIDI" => Some((Src::Midi(midi(c)?), 0.0)),
        "EMPTY" | "CLICK" | "LTC" | "RPP_PROJECT" | "VIDEOEFFECT" => None,
        _ => {
            let mut file = None;
            each_line(c, |v| {
                if v[0] == "FILE" && file.is_none() {
                    file = v.get(1).map(|f| media_path(f, cx.dir));
                }
            });
            Some((Src::File(file?), 0.0))
        }
    }
}

/// A media path: absolute, or from the project's folder. One that's gone is looked for in the
/// project's folder by name, as REAPER does.
fn media_path(file: &str, dir: &Path) -> PathBuf {
    let text = if cfg!(windows) { file.to_string() } else { file.replace('\\', "/") };
    let path = PathBuf::from(&text);
    let drive = text.as_bytes().get(1) == Some(&b':');
    if !path.is_absolute() && !drive {
        return dir.join(path);
    }
    if !path.exists()
        && let Some(name) = path.file_name()
        && dir.join(name).exists()
    {
        return dir.join(name);
    }
    path
}

/// The notes and controllers of an in-project MIDI source, in its own beats. One that reads a
/// MIDI file instead is `None`.
fn midi(c: &Chunk) -> Option<Midi> {
    let mut per_qn = 960.0;
    let mut fixed = None;
    let mut tick = 0u64;
    let mut held: HashMap<(u8, u8), VecDeque<(u64, u8)>> = HashMap::new();
    let mut notes = Vec::new();
    let mut cc = Vec::new();
    let delta = |t: Option<&&str>| t.and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    let event = |t: &str, k: char| t.starts_with([k, k.to_ascii_lowercase()]) && t[1..].chars().all(|c| c == 'm' || c == 'M');
    let mut buf = Vec::new();
    for n in &c.nodes {
        let line = match n {
            Node::Line(l) => l,
            Node::Chunk(x) => {
                if x.name() == "X" {
                    tick = tick.saturating_add(delta(x.head.get(1)));
                }
                continue;
            }
        };
        buf.clear();
        buf.extend(tokens(line));
        let v = buf.as_slice();
        let Some(&first) = v.first() else { continue };
        match first {
            "HASDATA" => per_qn = num(v, 2).filter(|q| *q > 0.0).unwrap_or(960.0),
            "IGNTEMPO" if flag(v, 1) => fixed = num(v, 2).filter(|b| *b > 0.0),
            "FILE" => return None,
            t if event(t, 'X') => tick = tick.saturating_add(delta(v.get(1))),
            t if event(t, 'E') => {
                tick = tick.saturating_add(delta(v.get(1)));
                let byte = |i: usize| v.get(i).and_then(|b| u8::from_str_radix(b, 16).ok()).unwrap_or(0);
                let [status, a, b] = [byte(2), byte(3), byte(4)];
                if t.contains(['m', 'M']) {
                    continue;
                }
                let key = (status & 0x0F, a & 0x7F);
                match status & 0xF0 {
                    0x90 if b > 0 => held.entry(key).or_default().push_back((tick, b & 0x7F)),
                    0x80 | 0x90 => {
                        if let Some((on, velocity)) = held.get_mut(&key).and_then(VecDeque::pop_front) {
                            notes.push(Note { start: on as f64 / per_qn, length: (tick - on) as f64 / per_qn, pitch: key.1, velocity, id: 0 });
                        }
                    }
                    0xB0 if a < 120 => cc.extend(Cc::from_message(tick as f64 / per_qn, [status, a, b])),
                    0xE0 => cc.extend(Cc::from_message(tick as f64 / per_qn, [status, a, b])),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for ((_, pitch), queue) in held {
        for (on, velocity) in queue {
            notes.push(Note { start: on as f64 / per_qn, length: (tick - on) as f64 / per_qn, pitch, velocity, id: 0 });
        }
    }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    Some(Midi { notes, cc, len: tick as f64 / per_qn, fixed })
}

/// A MIDI source placed in its item: its beats from `origin_secs`, where REAPER starts it,
/// moved to beats from `origin`, where the item's offset starts it here, and repeated to the
/// item's end when it loops.
fn midi_source(m: Midi, origin_secs: f64, origin: f64, end_secs: f64, looped: bool, tempo: &TempoMap) -> Source {
    let from = tempo.qn_at(origin_secs);
    let at = |beat: f64| match m.fixed {
        Some(bpm) => tempo.qn_at(origin_secs + beat * 60.0 / bpm),
        None => from + beat,
    } - origin;
    let end = match m.fixed {
        Some(bpm) => (end_secs - origin_secs) * bpm / 60.0,
        None => tempo.qn_at(end_secs) - from,
    };
    let repeats = if looped && m.len > 1e-6 && end > m.len { ((end / m.len - 1e-6).ceil() as usize).clamp(1, MAX_LOOPS) } else { 1 };
    let repeats = repeats.min(MAX_NOTES / (m.notes.len() + m.cc.len()).max(1)).max(1);
    let mut notes = Vec::with_capacity(m.notes.len() * repeats);
    let mut cc = Vec::with_capacity(m.cc.len() * repeats);
    for k in 0..repeats {
        let shift = k as f64 * m.len;
        notes.extend(m.notes.iter().map(|n| {
            let start = at(n.start + shift);
            Note { start, length: (at(n.start + n.length + shift) - start).max(0.0), ..*n }
        }));
        cc.extend(m.cc.iter().map(|c| Cc { beat: at(c.beat + shift), ..*c }));
    }
    Source::Midi { notes, cc, pool: None, expression: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn project(body: &str) -> Project {
        read(&format!("<REAPER_PROJECT 0.1 \"7.0/win64\" 0\n{body}\n>\n"), Path::new("proj")).unwrap()
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// REAPER's wrapping of a VST's bytes, as `magic` says, with two inputs and two outputs.
    fn wrapped(id: u32, magic: u32, body: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        for w in [id, magic, 2] {
            b.extend(w.to_le_bytes());
        }
        b.extend([0u8; 16]);
        b.extend(2u32.to_le_bytes());
        b.extend([0u8; 16]);
        for w in [body.len() as u32, 1, 0x0010_0000] {
            b.extend(w.to_le_bytes());
        }
        b.extend(body);
        b
    }

    #[test]
    fn the_tempo_envelope_moves_to_quarter_notes_and_keeps_each_points_time() {
        let p = project(
            "TEMPO 100 4 4
            <TEMPOENVEX
              ACT 1 -1
              PT 0 120 1
              PT 2 60 1 262147
              PT 4 60 0
              PT 6 120 1
            >",
        );
        let t = &p.tempo;
        assert_eq!(t.bpm, 120.0);
        assert_eq!(t.changes.len(), 3);
        assert!(close(t.changes[0].at, 4.0));
        assert!(close(t.changes[1].at, 6.0));
        assert!(close(t.changes[2].at, 6.0 + 2.0 / 2f64.ln()));
        assert_eq!(t.changes[1].shape, Shape::Linear);
        for (point, secs) in t.changes.iter().zip([2.0, 4.0, 6.0]) {
            assert!(close(TempoMap::new(t.clone()).secs_at(point.at), secs), "{point:?}");
        }
        assert_eq!(t.signatures, [Signature { bar: 1, num: 3, den: 4 }]);
    }

    #[test]
    fn folders_open_with_isbus_1_and_close_as_many_levels_as_isbus_2_says() {
        let p = project(
            "<TRACK
              NAME Drums
              ISBUS 1 1
            >
            <TRACK
              NAME Kicks
              ISBUS 1 1
            >
            <TRACK
              NAME Kick
              ISBUS 2 -2
            >
            <TRACK
              NAME Bass
              ISBUS 0 0
            >
            <TRACK
              NAME \"\"
            >",
        );
        let names: Vec<&str> = p.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Drums", "Kicks", "Kick", "Bass", "Track 5"]);
        let id = |k: usize| p.tracks[k].id;
        assert_eq!(p.tracks[0].parent, None);
        assert_eq!(p.tracks[1].parent, Some(id(0)));
        assert_eq!(p.tracks[2].parent, Some(id(1)));
        assert_eq!(p.tracks[3].parent, None);
    }

    #[test]
    fn a_track_brings_its_mix_and_colour() {
        let p = project(
            "<TRACK
              NAME Vox
              PEAKCOL 16842751
              VOLPAN 0.5 -0.25 -1 -1 1
              MUTESOLO 1 0 1
              IPHASE 1
              MAINSEND 0 0
              NCHAN 6
            >",
        );
        let t = &p.tracks[0];
        assert_eq!(t.color, Rgb(0xFFFF00), "Windows keeps blue first: 0x00FFFF is yellow");
        assert!((t.volume_db + 6.0206).abs() < 1e-3);
        assert_eq!(t.pan, -0.25);
        assert!(t.mute && !t.solo && t.solo_defeat && t.polarity && !t.parent_send);
        assert_eq!(t.channels, 6);
        assert_eq!(colour(Some("16842751"), false), Some(Rgb(0x00FFFF)));
        assert_eq!(colour(Some("16576"), true), None, "no flag, no colour");
    }

    #[test]
    fn an_item_keeps_its_offset_rate_fades_takes_and_stretch_markers() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 1
                LENGTH 2
                LOOP 0
                FADEIN 1 0.1 0 0 0 0
                FADEOUT 1 0.2 0 5 0 0
                MUTE 1 0
                VOLPAN 0.5 0 1 -1
                NAME first
                SOFFS 9
                <SOURCE WAVE
                  FILE \"snare.wav\"
                >
                TAKE NULL
                TAKE SEL
                NAME kick
                TAKEVOLPAN 0 0.5 -1
                SOFFS 0.5
                PLAYRATE 2 0 3 -1 0 0.0025
                <SOURCE SECTION
                  LENGTH 3
                  STARTPOS 0.25
                  <SOURCE WAVE
                    FILE \"Audio\\kick.wav\"
                  >
                >
                SM 0 1 + 1 2.5 0.3
              >
            >",
        );
        let i = &p.tracks[0].items[0];
        assert_eq!((i.position, i.length), (1.0, 2.0));
        assert!(close(i.offset, 0.375));
        assert_eq!((i.rate, i.pitch, i.preserve_pitch), (2.0, 3.0, false));
        assert_eq!((i.fade_in, i.fade_in_shape), (0.1, FadeShape::Linear));
        assert_eq!((i.fade_out, i.fade_out_shape), (0.2, FadeShape::SCurve));
        assert!(i.muted);
        assert!((i.gain_db + 12.0412).abs() < 1e-3);
        assert_eq!(i.takes.len(), 2, "the empty take is left out");
        assert_eq!(i.active_take, 1);
        assert_eq!(i.takes[0].name, "first");
        assert_eq!(i.takes[1].name, "kick");
        let kick = if cfg!(windows) { Path::new("proj").join("Audio\\kick.wav") } else { Path::new("proj").join("Audio/kick.wav") };
        assert_eq!(i.audio_path(), Some(kick.as_path()));
        assert_eq!(i.stretch.len(), 2);
        assert!(close(i.stretch[0].pos, 0.375) && close(i.stretch[0].source, 1.25));
        assert!(close(i.stretch[1].pos, 0.875) && close(i.stretch[1].source, 2.75));
        assert_ne!(i.id.0, 0);
    }

    #[test]
    fn a_midi_item_brings_its_notes_and_controllers_in_beats() {
        let p = project(
            "TEMPO 120 4 4
            <TRACK
              <ITEM
                POSITION 2
                LENGTH 1
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  E 0 90 3c 64
                  E 480 80 3c 00
                  Em 0 90 30 7f
                  Em 240 80 30 00
                  <X 240 0
                    /wNSaHl0aG0=
                  >
                  e 0 91 40 50
                  E 960 81 40 00
                  E 0 b0 07 64
                  E 0 e0 00 50
                  E 0 b0 7b 00
                >
              >
            >",
        );
        let i = &p.tracks[0].items[0];
        let notes = i.notes().unwrap();
        assert_eq!(notes.len(), 2, "the muted note is left out");
        assert_eq!((notes[0].start, notes[0].length, notes[0].pitch, notes[0].velocity), (0.0, 0.5, 60, 100));
        assert_eq!((notes[1].start, notes[1].length, notes[1].pitch, notes[1].velocity), (1.0, 1.0, 64, 80));
        assert_eq!(i.cc(), [Cc { beat: 2.0, controller: 7, value: 100 }, Cc { beat: 2.0, controller: Cc::PITCH_BEND, value: 80 }]);
        assert!(close(i.note_secs(&p.tempo, 1.0), 2.5));
    }

    #[test]
    fn a_looped_midi_item_repeats_its_notes_to_its_end() {
        let p = project(
            "TEMPO 120 4 4
            <TRACK
              <ITEM
                POSITION 0
                LENGTH 3
                LOOP 1
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  E 0 90 3c 64
                  E 960 80 3c 00
                  E 960 b0 7b 00
                >
              >
            >",
        );
        let starts: Vec<f64> = p.tracks[0].items[0].notes().unwrap().iter().map(|n| n.start).collect();
        assert_eq!(starts, [0.0, 2.0, 4.0]);
    }

    #[test]
    fn plugins_come_in_by_id_with_their_state_and_bypass() {
        let mut vst3 = Vec::new();
        vst3.extend(3u32.to_le_bytes());
        vst3.extend(1u32.to_le_bytes());
        vst3.extend(b"abc");
        vst3.extend(2u64.to_le_bytes());
        vst3.extend(b"xy");
        let data = b64(&wrapped(756089518, 0xFEED_5EEE, &vst3));
        let (head, tail) = data.split_at(40);
        let chunk = b64(&wrapped(1400128611, 0xFEED_5EEE, b"WIDGET = Decapitator;"));
        let params = b64(&wrapped(1, 0xFEED_5EEF, &[0; 8]));
        let serial = b64(&2.5f32.to_le_bytes());
        let p = project(&format!(
            "<TRACK
              FX 1
              <FXCHAIN
                SHOW 0
                BYPASS 1 0 0
                <VST \"VST3i: Pro-Q 3 (FabFilter) (2->8ch)\" \"FabFilter Pro-Q 3.vst3\" 0 \"\" 756089518{{72c4db717a4d459ab97e51745d84b39d}} \"\"
                  {head}
                  {tail}
                  AAAQAAAA
                >
                PRESETNAME Default
                BYPASS 0 0 0
                <VST \"VST: Decapitator (SoundToys)\" Decapitator.dll 0 \"\" 1400128611<56535453744463646563617069746174> \"\"
                  {chunk}
                >
                BYPASS 0 0 0
                <JS utility/volume \"\"
                  -6 0.5 - - -
                  {serial}
                >
                BYPASS 0 1 0
                <VST \"VST: OTT (Xfer Records)\" OTT_x64.dll 0 \"\" 1483101268<5653> \"\"
                  {params}
                >
              >
            >"
        ));
        let fx: Vec<_> = p.tracks[0].fx.iter().filter(|f| f.format != PluginFormat::Js).cloned().collect();
        let js = &p.tracks[0].fx[2];
        let r = js.plugin.as_ref().unwrap();
        assert_eq!((js.name.as_str(), js.format, r.id.as_str()), ("volume", PluginFormat::Js, "utility/volume"));
        assert_eq!(r.state["sliders"].to_bytes().unwrap(), b"slider1=-6\nslider2=0.5\n");
        assert_eq!(r.state["serialize"].to_bytes().unwrap(), 2.5f32.to_le_bytes());
        let r = fx[0].plugin.as_ref().unwrap();
        assert_eq!((fx[0].name.as_str(), fx[0].format, fx[0].bypass), ("Pro-Q 3", PluginFormat::Vst3, true));
        assert_eq!((r.id.as_str(), r.vendor.as_str(), r.instrument), ("72C4DB717A4D459AB97E51745D84B39D", "FabFilter", true));
        assert_eq!(r.state["processor"].to_bytes().unwrap(), b"abc");
        assert_eq!(r.state["controller"].to_bytes().unwrap(), b"xy");
        let r = fx[1].plugin.as_ref().unwrap();
        assert_eq!((fx[1].name.as_str(), fx[1].format, fx[1].bypass), ("Decapitator", PluginFormat::Vst2, false));
        assert_eq!((r.id.as_str(), r.vendor.as_str()), ("StDc", "SoundToys"));
        assert_eq!(r.state["chunk"].to_bytes().unwrap(), b"WIDGET = Decapitator;");
        assert!(fx[2].bypass, "offline is bypassed");
        assert!(fx[2].plugin.as_ref().unwrap().state.is_empty(), "parameter values without names are left out");
    }

    #[test]
    fn a_receive_becomes_a_send_on_the_track_it_comes_from() {
        let p = project(
            "<TRACK
              NAME Gtr
            >
            <TRACK
              NAME Verb
              AUXRECV 0 3 0.5 -0.25 1 0 1 2 0 -1:U 31 -1 ''
              AUXRECV 0 1 1 0 0 0 0 -1 0 -1:U 0 -1 ''
            >",
        );
        let s = &p.tracks[0].sends;
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].to, p.tracks[1].id);
        assert_eq!((s[0].mode, s[0].pan, s[0].mute, s[0].polarity, s[0].signal), (SendMode::PreFader, -0.25, true, true, SendSignal::Audio));
        assert!((s[0].level_db + 6.0206).abs() < 1e-3);
        assert_eq!(s[0].chans, Chans { from: 1, to: 0 });
        assert_eq!((s[1].mode, s[1].signal), (SendMode::PreFx, SendSignal::Midi));
        assert_ne!(s[0].id, s[1].id);
    }

    #[test]
    fn markers_regions_and_the_loop_come_in() {
        let p = project(
            "LOOP 1
            SELECTION 4 8
            MARKER 2 3 Chorus 0 0 1 R {A}
            MARKER 1 0 Intro 1 16777471 1 R {B}
            MARKER 1 12 \"\" 1
            MARKER 3 1.5 \"Verse one\" 0 0 1 R
            ",
        );
        assert_eq!(p.markers, [Marker { position: 1.5, name: "Verse one".into() }, Marker { position: 3.0, name: "Chorus".into() }]);
        assert_eq!(p.regions, [Region { name: "Intro".into(), start: 0.0, end: 12.0, color: Rgb(0xFF0000) }]);
        assert!(p.looping);
        assert_eq!(p.loop_range, (4.0, 8.0));
    }

    #[test]
    fn volume_and_pan_envelopes_become_lanes() {
        let p = project(
            "<TRACK
              <VOLENV2
                ACT 1 -1
                PT 0 1 0
                PT 2 0.5 1
              >
              <PANENV2
                ACT 0 -1
                PT 1 1 0
              >
            >
            MASTER_VOLUME 0.5 0 -1 -1 1
            <MASTERVOLENV2
              VOLTYPE 1
              PT 0 0.7 0
            >",
        );
        let lanes = &p.tracks[0].automation;
        assert_eq!(lanes.len(), 2);
        assert_eq!(lanes[0].target, Target::Volume);
        let pts = &lanes[0].curve.points;
        assert_eq!((pts[0].at, pts[0].value, pts[0].shape), (0.0, 0.0, Shape::Linear));
        assert!((pts[1].value + 6.0206).abs() < 1e-3 && pts[1].shape == Shape::Square);
        assert!(lanes[1].off && lanes[1].target == Target::Pan);
        assert_eq!(lanes[1].curve.points[0].value, -1.0, "REAPER's 1 is left");
        assert!((p.master.volume_db + 6.0206).abs() < 1e-3);
        assert!(p.master.automation.is_empty(), "fader scaled volume is left out");
    }

    #[test]
    fn plugin_names_lose_their_vendor_and_channel_count() {
        assert_eq!(name_vendor("Kontakt (Native Instruments) (64 out)"), ("Kontakt", "Native Instruments"));
        assert_eq!(name_vendor("Ozone 9 Maximizer (iZotope, Inc.)"), ("Ozone 9 Maximizer", "iZotope, Inc."));
        assert_eq!(name_vendor("Plain"), ("Plain", ""));
        assert_eq!(name_vendor("(odd)"), ("(odd)", ""));
    }

    #[test]
    fn bad_input_is_an_error_or_a_project_but_never_a_panic() {
        assert!(read("hello", Path::new(".")).is_err());
        assert!(read("", Path::new(".")).is_err());
        assert!(read(&"<A\n".repeat(200), Path::new(".")).is_err());
        let odd = [
            "<REAPER_PROJECT\n<TRACK\n<ITEM\nPOSITION nan\nLENGTH -4\n<SOURCE MIDI\nHASDATA 1 0 QN\nE 99999999999999999999 90 zz\nE 5 80\n",
            "<REAPER_PROJECT\nTEMPO 0 0 0\n<TEMPOENVEX\nPT 5 -3 9 99999999999\nPT 1\nPT 1 1e400\n>\nMARKER x\nMARKER 1 2 \"a 1\n>\n>\n>",
            "<REAPER_PROJECT\n<TRACK\nISBUS 2 -99\nAUXRECV 99 3 1\nAUXRECV -1\n<FXCHAIN\n<VST \"VST3: x\" y 0 \"\" 1{\n%%%%\n>\n<VST \"VST: x\"\n7u3e/gIAAAD/////\n>\n>\n>",
            "<REAPER_PROJECT\n<TRACK\n<ITEM\nTAKE SEL\nSM + + 1\nPLAYRATE 0 0 1e9\n<SOURCE SECTION\n<SOURCE SECTION\n>\n>\n>\n>",
        ];
        for text in odd {
            let _ = read(text, Path::new("."));
        }
        let looped = "<REAPER_PROJECT\n<TRACK\n<ITEM\nPOSITION 0\nLENGTH 100000\nLOOP 1\n<SOURCE MIDI\nHASDATA 1 960 QN\nE 0 90 3c 64\nE 1 80 3c 00\n>\n>\n>\n>";
        let p = read(looped, Path::new(".")).unwrap();
        assert!(p.tracks[0].items[0].notes().unwrap().len() <= MAX_LOOPS, "a tiny loop is kept from filling memory");
    }

    #[test]
    fn rpp_files_are_known_by_extension() {
        assert!(is_rpp(Path::new("Song.RPP")) && is_rpp(Path::new("a/b.rpp")));
        assert!(!is_rpp(Path::new("Song.rpp-bak")) && !is_rpp(Path::new("Song.daw")));
    }

    /// Opens the REAPER projects in `DAW_RPP` (paths separated as in PATH) and prints what came
    /// in. `cargo test -p daw-core rpp -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_projects_open() {
        let paths = std::env::var_os("DAW_RPP").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default();
        for path in paths {
            let p = load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            println!("{}: {} bpm {}/{}, {} tempo changes, {} markers, {} regions", p.name, p.tempo.bpm, p.tempo.num, p.tempo.den, p.tempo.changes.len(), p.markers.len(), p.regions.len());
            for t in &p.tracks {
                let depth = p.depth(t.id);
                let fx: Vec<String> = t.fx.iter().map(|f| format!("{} [{:?} {}{}]", f.name, f.format, f.plugin.as_ref().map_or("", |r| r.id.as_str()), f.plugin.as_ref().map_or(String::new(), |r| format!(" {}", r.state.keys().cloned().collect::<Vec<_>>().join("+"))))).collect();
                let midi = t.items.iter().filter_map(|i| i.notes()).map(<[Note]>::len).sum::<usize>();
                let missing = t.items.iter().filter_map(Item::audio_path).filter(|a| !a.exists()).count();
                println!("{}{} {:.1} dB, {} items ({} notes, {} files missing), {} sends, fx: {}", "  ".repeat(depth + 1), t.name, t.volume_db, t.items.len(), midi, missing, t.sends.len(), fx.join(", "));
            }
            println!("  master {:.1} dB, fx: {}", p.master.volume_db, p.master.fx.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
}
