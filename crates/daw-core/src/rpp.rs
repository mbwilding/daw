//! REAPER projects (.rpp), read into a project of our own. They're never written back: saving
//! one makes a .daw.

use crate::automation::{AutoItem, Lane, Mode, Target, VOLUME_MIN};
use crate::curve::{Curve, Point, Shape, fader_gain, fader_pos};
use crate::file::FileError;
use crate::flow::{INPUT, Link};
use crate::group::{Group, GroupId, Membership, Role, Vca};
use crate::plugin::{Blob, Params, PluginRef};
use crate::project::{ChannelMode, FadeShape, FixedLanes, FxSlot, Item, Marker, PluginFormat, Project, Region, Rgb, SendId, SendMode, SendSignal, Source, Take, TakeEnv, Track, TrackId, TrackSend, PALETTE};
use crate::stretch::{MAX_RATE, MIN_RATE};
use crate::tempo::{MAX_BPM, MIN_BPM};
use crate::chans::{ChanMap, Pins};
use crate::fx::Oversampling;
use crate::{Cc, Chans, Note, Signature, StretchMarker, Tempo, TempoMap, Timebase};
use base64::Engine as _;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "rpp";

/// Deeper than any real project nests its chunks.
const MAX_DEPTH: usize = 64;

/// The suffix REAPER gives the render of a sub-project it keeps beside it.
pub const PROXY_SUFFIX: &str = "-PROX";

/// The sub-project a REAPER proxy path stands for, `x.rpp` for `x.rpp-PROX`.
pub fn proxy_of(path: &Path) -> Option<PathBuf> {
    let s = path.to_str()?.strip_suffix(PROXY_SUFFIX)?;
    let rpp = PathBuf::from(s);
    is_rpp(&rpp).then_some(rpp)
}

/// The span REAPER renders of a sub-project: from its `=START` marker to its `=END` one, or
/// from the start to the end of its last item.
pub fn proxy_span(p: &Project) -> (f64, f64) {
    let at = |name: &str| p.markers.iter().find(|m| m.name == name).map(|m| m.position);
    let start = at("=START").unwrap_or(0.0);
    let end = at("=END").filter(|&e| e > start).unwrap_or_else(|| p.tracks.iter().flat_map(|t| &t.items).map(Item::end).fold(start, f64::max));
    (start, end)
}

/// How many fields REAPER's `GROUP_FLAGS` line has, one per thing a group links.
const GROUP_FIELDS: usize = 25;

/// A track's group flags: for each field, the groups it's set for, groups 33 to 64 above 32.
type GroupFlags = [u64; GROUP_FIELDS];

pub fn is_rpp(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Read the REAPER project at `path`, named after it, with its media found from its folder.
pub fn load(path: &Path) -> Result<Project, FileError> {
    load_report(path).map(|(project, _)| project)
}

pub(crate) fn load_report(path: &Path) -> Result<(Project, Vec<String>), FileError> {
    let bytes = std::fs::read(path)?;
    let dir = crate::file::folder(path)?;
    let mut warnings = Vec::new();
    let mut p = convert(&String::from_utf8_lossy(&bytes), &dir, &mut warnings).map_err(FileError::Decode)?;
    if let Some(stem) = path.file_stem() {
        p.name = stem.to_string_lossy().into_owned();
    }
    Ok((p, warnings))
}

/// Convert a REAPER project's text, with relative media paths found from `dir`. Anything it
/// doesn't know is left out.
pub fn read(text: &str, dir: &Path) -> Result<Project, String> {
    convert(text, dir, &mut Vec::new())
}

fn convert(text: &str, dir: &Path, warnings: &mut Vec<String>) -> Result<Project, String> {
    let root = parse(text)?;
    let proj = root.chunks("REAPER_PROJECT").next().ok_or("not a REAPER project")?;
    let bgr = !proj.arg(1).is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        ["osx", "macos", "linux"].iter().any(|k| v.contains(k))
    });
    let mut p = Project { tempo: tempo(proj), pan_law: crate::strip::PanLaw::Flat, ..Project::default() };
    // Files predating PANMODE use the legacy balance trim.
    p.master.pan_mode = crate::strip::PanMode::Balance;
    let mut pan_mode = crate::strip::PanMode::Balance;
    let mut pools = HashMap::new();
    pooled_events(proj, &mut pools, 0);
    let mut rate = 44100.0;
    let mut pitch_mode = crate::StretchMode::Signalsmith;
    each_line(proj, |v| {
        if v[0] == "SAMPLERATE" {
            rate = num(v, 1).filter(|r| (8000.0..=384000.0).contains(r)).unwrap_or(rate);
            p.sample_rate = flag(v, 2).then_some(rate as u32);
        } else if v[0] == "PANMODE" {
            pan_mode = rpp_pan_mode(int(v, 1)).unwrap_or_default();
        } else if v[0] == "DEFPITCHMODE" {
            pitch_mode = int(v, 1).and_then(crate::StretchMode::from_rpp).unwrap_or(pitch_mode);
        }
    });
    let track_notes = proj.chunk("EXTENSIONS").into_iter().flat_map(|e| e.chunks("S&M_TRACKNOTES")).filter_map(|c| Some((c.arg(0)?, notes(c)))).collect();
    let chunks = proj.chunks("POOLEDENV").filter_map(|c| Some((c.lines().find_map(|l| l.strip_prefix("ID ")).and_then(|v| v.trim().parse().ok())?, c))).collect();
    let auto_pools = AutoPools { chunks, tempo: TempoMap::new(p.tempo.clone()) };
    let cx = Cx { dir, pan_mode, finder: crate::paths::Finder::new(dir), tempo: TempoMap::new(p.tempo.clone()), bgr, pools, rate, track_notes, auto_pools, pitch_mode };
    let (mut selection, mut loop_points) = (None, None);
    let mut opened = crate::project::Opened::default();
    let mut render = RenderLines::default();
    let mut master_outs = Vec::new();
    let mut open: Vec<(&str, Region)> = Vec::new();
    let mut group_names: BTreeMap<usize, String> = BTreeMap::new();
    let mut disabled = 0u64;
    each_line(proj, |v| match v[0] {
        "GROUP_NAME" => {
            if let (Some(k), Some(name)) = (int(v, 1).and_then(|k| usize::try_from(k).ok()), v.get(2)) {
                group_names.insert(k, name.to_string());
            }
        }
        "GROUPS_DISABLED" => disabled = mask(v, 1) | mask(v, 2) << 32,
        "LOOP" => p.looping = flag(v, 1),
        "SELECTION" => selection = num(v, 1).zip(num(v, 2)),
        "SELECTION2" => loop_points = num(v, 1).zip(num(v, 2)),
        "TIMELOCKMODE" => p.timebase = timebase(num(v, 1)).unwrap_or_default(),
        "PANLAW" => p.pan_law = pan_law(num(v, 1)).unwrap_or(crate::strip::PanLaw::Flat),
        "MASTERAUTOMODE" => p.master.auto_mode = automation_mode(int(v, 1)),
        "MASTER_PANMODE" => p.master.pan_mode = rpp_pan_mode(int(v, 1)).unwrap_or_default(),
        "MASTER_VOLUME" => {
            p.master.pan_law = pan_law(num(v, 3)).unwrap_or(crate::strip::PanLaw::Flat);
            p.master.volume_db = db(num(v, 1).unwrap_or(1.0));
            p.master.pan = pan(num(v, 2));
        }
        "MASTERMUTESOLO" => p.master.mute = int(v, 1).unwrap_or(0) & 1 != 0,
        "MASTERTRACKVIEW" => p.master.hide_in_arrange = int(v, 1) == Some(0),
        "MIXERUIFLAGS" => p.master.hide_in_mixer = int(v, 2).unwrap_or(0) & 256 != 0,
        "MASTER_FX" => p.master.fx_bypass = !flag(v, 1),
        "MASTER_NCH" => p.master.channels = crate::chans::clamp_channels(int(v, 1).unwrap_or(2).clamp(2, crate::chans::MAX_CHANNELS as i64) as u8),
        "MARKER" => marker(v, &cx, &mut p, &mut open),
        "MASTERHWOUT" => master_outs.extend(hw_out(v)),
        "VIDEO_CONFIG" => p.video = crate::video::ProjectVideo::from_rpp(int(v, 1).unwrap_or(0), int(v, 2).unwrap_or(0), int(v, 3).unwrap_or(0x10100)),
        "TIMEMODE" if v.len() > 4 => p.frame_rate = crate::FrameRate::from_rpp(int(v, 4).unwrap_or(30), int(v, 5).unwrap_or(0)),
        "AUTOXFADE" => p.auto_crossfade = int(v, 1).unwrap_or(1) & 1 != 0,
        "PLAYRATE" => {
            opened.rate = num(v, 1).filter(|r| (crate::automation::RATE_MIN..=crate::automation::RATE_MAX).contains(r) && (r - 1.0).abs() > 1e-9);
            p.preserve_pitch = int(v, 2).is_none_or(|k| k != 0);
        }
        "RIPPLE" => {
            let flags = int(v, 2).unwrap_or(0);
            p.ripple.mode = match int(v, 1) {
                Some(1) => crate::ripple::Mode::PerTrack,
                Some(2) => crate::ripple::Mode::AllTracks,
                _ => crate::ripple::Mode::Off,
            };
            p.ripple.lanes = flags & 2 != 0;
            p.ripple.edges = flags & 4 != 0;
        }
        "ZOOM" => {
            if let Some(z) = num(v, 1).filter(|z| *z > 0.0) {
                opened.zoom = Some(z);
                opened.scroll = num(v, 2).map(|x| (x / z).max(0.0));
            }
        }
        "CURSOR" => opened.cursor = num(v, 1).map(|c| c.max(0.0)),
        "GRID" => opened.grid = num(v, 3).and_then(grid),
        "RENDER_RANGE" => render.range = int(v, 1).map(|k| (k, num(v, 2).unwrap_or(0.0), num(v, 3).unwrap_or(0.0), int(v, 4).unwrap_or(0), num(v, 5).unwrap_or(0.0))),
        "RENDER_FMT" => render.fmt = Some((int(v, 2).unwrap_or(2), int(v, 3).unwrap_or(0))),
        "RENDER_STEMS" => render.stems = int(v, 1).unwrap_or(0),
        "RENDER_DITHER" => render.dither = int(v, 1).unwrap_or(0),
        "RENDER_ADDTOPROJ" => render.add = int(v, 1).unwrap_or(0),
        "RENDER_1X" => render.speed = int(v, 1).map(|k| (k, int(v, 2).unwrap_or(0))),
        "RENDER_RESAMPLE" => render.resample = int(v, 1),
        "RENDER_TRIM" => render.trim = Some((num(v, 1).unwrap_or(0.0), num(v, 2).unwrap_or(0.0), num(v, 3).unwrap_or(0.0), num(v, 4).unwrap_or(0.0))),
        "RENDER_NORMALIZE" => render.normalize = int(v, 1).map(|f| (f, num(v, 2).unwrap_or(1.0), num(v, 3).unwrap_or(1.0), num(v, 4).unwrap_or(0.0), num(v, 5).unwrap_or(0.0))),
        "RENDER_FILE" => opened.render_folder = v.get(1).filter(|f| !f.is_empty()).map(|f| crate::paths::absolute(Path::new(f), cx.dir)),
        "RENDER_PATTERN" => opened.render_pattern = v.get(1).filter(|f| !f.is_empty()).map(|f| f.to_string()),
        _ => {}
    });
    if !master_outs.is_empty() {
        opened.explicit_master_outputs = true;
        p.master.outputs = master_outs;
    }
    if let Some(n) = proj.chunk("NOTES") {
        p.notes = notes(n);
    }
    if opened.render_pattern.is_none()
        && let Some(file) = opened.render_folder.take()
    {
        match split_render_file(&file.to_string_lossy()) {
            Some((folder, name)) => (opened.render_folder, opened.render_pattern) = (Some(folder.into()), Some(name.into())),
            None => opened.render_folder = Some(file),
        }
    }
    p.markers.sort_by(|a, b| a.position.total_cmp(&b.position));
    let mut used: Vec<u16> = p.markers.iter().map(|m| m.lane).collect();
    used.sort_unstable();
    used.dedup();
    for m in &mut p.markers {
        m.lane = used.binary_search(&m.lane).unwrap_or(0) as u16;
    }
    p.regions.sort_by(|a, b| a.start.total_cmp(&b.start));
    if let Some(range) = loop_points.filter(|(a, b)| b > a).or(selection.filter(|(a, b)| b > a)) {
        p.loop_range = range;
    }
    p.master.automation = lanes(proj, &cx.auto_pools, &[("MASTERVOLENV2", Target::Volume, Scale::Gain), ("MASTERVOLENV", Target::Volume, Scale::Gain), ("MASTERPANENV2", Target::Pan, Scale::Flip), ("MASTERPANENV", Target::Pan, Scale::Flip), ("MASTERMUTEENV", Target::Mute, Scale::Unmute), ("MASTERPLAYSPEEDENV", Target::PlayRate, Scale::Rate)]);
    p.master.automation.retain(|l| l.target != Target::PlayRate || !(l.off && l.items.is_empty() && l.curve.points.iter().all(|q| (q.value - 1.0).abs() < 1e-9)));
    if let Some(c) = proj.chunk("MASTERFXLIST") {
        let chain = fx_chain(c, p.master.channels as usize, &cx.auto_pools);
        (p.master.fx, p.master.fx_oversample, p.master.fx_pdc) = (chain.slots, chain.oversample, chain.pdc);
        p.master.automation.extend(chain.lanes);
        learned(&mut p, None, chain.learned);
    }
    let flags = tracks(proj, &cx, &mut p);
    if render.range.is_some() || render.fmt.is_some() {
        let mut spec = render_spec(&render, selection, proj.chunk("RENDER_CFG").and_then(decode), proj.chunk("RENDER_CFG2").and_then(decode));
        if render.stems & 3 != 0 {
            spec.stems = proj.chunks("TRACK").zip(&p.tracks).filter(|(c, _)| c.lines().any(|l| l.trim() == "SEL 1")).map(|(_, t)| t.id).collect();
        }
        if let Some(m) = proj.chunk("RENDER_METADATA") {
            spec.metadata = render_metadata(m);
        }
        opened.render = Some(spec);
    }
    if opened != crate::project::Opened::default() {
        p.opened = Some(Box::new(opened));
    }
    region_matrix(proj, &mut p);
    groups(&mut p, &flags, &group_names, disabled);
    item_groups(&mut p);
    p.assign_item_ids();
    share_pools(&mut p);
    for (i, (chunk, track)) in proj.chunks("TRACK").zip(&p.tracks).enumerate() {
        let name = format!("Track {} ({})", i + 1, track.name);
        let lost = chunk.chunks("ITEM").count().saturating_sub(track.items.len());
        if lost > 0 { warnings.push(format!("{name} skipped {lost} media items")); }
        for l in chunk.lines().filter(|l| l.starts_with("AUXRECV ")) {
            let fields = tokens(l).collect::<Vec<_>>();
            if !recv_line(&fields, i).is_some_and(|r| r.from != i && r.from < p.tracks.len() && (r.audio || r.midi)) {
                warnings.push(format!("{name} skipped receive {l}"));
            }
        }
    }
    fn inspect(c: &Chunk, warnings: &mut Vec<String>, depth: usize) {
        if depth > 64 { return }
        if matches!(c.name(), "ITEM" | "TAKE" | "TRACK") {
            for node in &c.nodes {
                let Node::Line(line) = node else { continue };
                if line.starts_with("CHANMODE ") {
                    let v: Vec<_> = tokens(line).collect();
                    if let Some(mode) = int(&v, 1).filter(|m| !(0..=4).contains(m)) {
                        warnings.push(format!("Take channel mode {mode} is unsupported. Using normal stereo."));
                    }
                } else if line.starts_with("AUXRECV ") {
                    let v: Vec<_> = tokens(line).collect();
                    let src = int(&v, 8).unwrap_or(0);
                    let dst = int(&v, 9).unwrap_or(0);
                    let paired = |channel| channel >= 0 && channel < i64::from(crate::chans::MAX_CHANNELS) && channel % 2 == 0;
                    if recv_line(&v, 0).is_none() {
                        warnings.push("Skipped an invalid track receive.".into());
                    } else if src >= 0 && (!paired(src) || !paired(dst)) {
                        warnings.push(format!("Receive from track {} uses channel codes {src} to {dst}. Approximated with stereo pairs.", int(&v, 1).unwrap_or_default().saturating_add(1)));
                    }
                }
            }
        }
        for child in c.nodes.iter().filter_map(|n| match n { Node::Chunk(x) => Some(x), _ => None }) {
            match child.name() {
                "VIDEO_EFFECT" | "DX" | "LV2" | "ARA" => warnings.push(format!("Unsupported {} {}", child.name(), child.arg(0).unwrap_or_default())),
                "VST" | "CLAP" | "AU" | "JS" if matches!(c.name(), "FXCHAIN" | "FXCHAIN_REC" | "TAKEFX" | "MASTERFXLIST" | "CONTAINER") => {
                    if child.name() != "JS" && !child.arg(0).is_some_and(|s| s.contains(':')) {
                        warnings.push(format!("Unrecognized {} header {}", child.name(), child.arg(0).unwrap_or_default()));
                    }
                }
                _ => inspect(child, warnings, depth + 1),
            }
        }
    }
    inspect(proj, warnings, 0);
    Ok(p)
}

/// Each pooled MIDI source REAPER saved with its events, by its `POOLEDEVTS` id, so copies
/// saved without them can be given them.
fn pooled_events<'d>(c: &'d Chunk<'d>, out: &mut HashMap<&'d str, &'d Chunk<'d>>, depth: usize) {
    for n in &c.nodes {
        let Node::Chunk(x) = n else { continue };
        if x.name() == "SOURCE" && matches!(x.arg(0), Some("MIDI" | "MIDIPOOL")) {
            if let Some(id) = pool_id(x)
                && has_events(x)
            {
                out.entry(id).or_insert(x);
            }
        } else if depth < MAX_DEPTH {
            pooled_events(x, out, depth + 1);
        }
    }
}

/// A MIDI source's pool id.
fn pool_id<'a>(c: &Chunk<'a>) -> Option<&'a str> {
    c.lines().find_map(|l| l.strip_prefix("POOLEDEVTS")).map(str::trim).filter(|g| !g.is_empty())
}

/// Whether a MIDI source holds events of its own.
fn has_events(c: &Chunk) -> bool {
    c.nodes.iter().any(|n| match n {
        Node::Line(l) => l.starts_with(['E', 'e', 'X', 'x']) && l.as_bytes().get(1).is_none_or(|b| matches!(b, b' ' | b'm' | b'M')),
        Node::Chunk(x) => x.name() == "X",
    })
}

/// Pooled MIDI takes, marked while reading by a hash of their pool id, given one of our pools
/// when more than one take shares it: named after the first item in it.
fn share_pools(p: &mut Project) {
    let mut first: HashMap<u64, (u64, usize)> = HashMap::new();
    for i in p.tracks.iter().flat_map(|t| &t.items) {
        for t in &i.takes {
            if let Source::Midi { pool: Some(key), .. } = t.source {
                let e = first.entry(key).or_insert((i.id.0, 0));
                e.1 += 1;
            }
        }
    }
    for t in p.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).flat_map(|i| i.takes.iter_mut()) {
        if let Source::Midi { pool, .. } = &mut t.source {
            *pool = pool.and_then(|k| first.get(&k)).filter(|f| f.1 > 1).map(|f| f.0);
        }
    }
}

/// A 32 bit mask, however it's written.
fn mask(v: &[&str], i: usize) -> u64 {
    int(v, i).map_or(0, |n| n as u32 as u64)
}

/// REAPER's groups, from the flags each track carries: every group a track is in for anything
/// becomes one of ours, named as the project names it.
fn groups(p: &mut Project, flags: &[GroupFlags], names: &BTreeMap<usize, String>, disabled: u64) {
    let used = flags.iter().flatten().fold(0u64, |a, f| a | f);
    for g in (0..64).filter(|g| used >> g & 1 != 0) {
        let id = GroupId(p.alloc_id().0);
        let name = names.get(&g).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| format!("Group {}", g + 1));
        p.groups.push(Group { id, name, color: PALETTE[g % PALETTE.len()], on: disabled >> g & 1 == 0 });
        for (t, f) in p.tracks.iter_mut().zip(flags) {
            let m = membership(f, g, id);
            if !m.is_empty() {
                t.groups.push(m);
            }
        }
    }
}

/// Items come in with REAPER's item group numbers: give each number an id of ours.
fn item_groups(p: &mut Project) {
    let mut ids: BTreeMap<u64, u64> = BTreeMap::new();
    let mut next = p.next_id;
    for i in p.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).filter(|i| i.group != 0) {
        i.group = *ids.entry(i.group).or_insert_with(|| {
            next += 1;
            next - 1
        });
    }
    p.next_id = next;
}

/// How a track takes part in group `g`, from REAPER's fields: lead then follow for volume, pan,
/// mute, solo, record arm, polarity and automation mode, the reversals, "do not lead when
/// following", width, the VCA's lead, follow and pre-FX follow, and media and razor editing.
fn membership(f: &GroupFlags, g: usize, id: GroupId) -> Membership {
    let bit = |k: usize| f[k] >> g & 1 != 0;
    let role = |lead: usize| match (bit(lead), bit(lead + 1)) {
        (true, true) => Some(Role::Both),
        (true, false) => Some(Role::Lead),
        (false, true) => Some(Role::Follow),
        _ => None,
    };
    Membership {
        volume: role(0),
        pan: role(2),
        mute: role(4),
        solo: role(6),
        arm: role(8),
        polarity: role(10),
        auto_mode: role(12),
        reverse_volume: bit(14),
        reverse_pan: bit(15),
        no_lead_when_following: bit(16),
        reverse_width: bit(17),
        width: role(18),
        vca: if bit(20) { Some(Vca::Lead) } else if bit(21) || bit(22) { Some(Vca::Follow) } else { None },
        vca_pre_fx: bit(22),
        media: role(23),
        ..Membership::new(id)
    }
}

/// What converting needs to hand: where media is, the tempo to place MIDI by, and whether
/// colors are stored blue first, as on Windows.
struct Cx<'d> {
    pan_mode: crate::strip::PanMode,
    dir: &'d Path,
    finder: crate::paths::Finder,
    tempo: TempoMap,
    bgr: bool,
    pools: HashMap<&'d str, &'d Chunk<'d>>,
    /// The project's sample rate, for offsets saved in samples.
    rate: f64,
    /// Track notes the SWS extension kept, by track id.
    track_notes: HashMap<&'d str, String>,
    auto_pools: AutoPools<'d>,
    /// The project's default pitch shift mode, for takes that leave theirs at -1.
    pitch_mode: crate::StretchMode,
}

/// Pooled automation patterns, `POOLEDENV` chunks by their ids, and the tempo their quarter
/// notes run at.
struct AutoPools<'d> {
    chunks: HashMap<i64, &'d Chunk<'d>>,
    tempo: TempoMap,
}

impl AutoPools<'_> {
    fn new() -> Self {
        AutoPools { chunks: HashMap::new(), tempo: TempoMap::new(crate::tempo::Tempo::default()) }
    }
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

fn automation_mode(mode: Option<i64>) -> Mode {
    match mode {
        Some(0) => Mode::TrimRead,
        Some(2) => Mode::Touch,
        Some(3) => Mode::Write,
        Some(4) => Mode::Latch,
        Some(5) => Mode::LatchPreview,
        _ => Mode::Read,
    }
}

fn rpp_pan_mode(mode: Option<i64>) -> Option<crate::strip::PanMode> {
    use crate::strip::PanMode;
    match mode? {
        0 => Some(PanMode::LegacyBalance),
        3 => Some(PanMode::ModernBalance),
        5 => Some(PanMode::StereoPan),
        6 => Some(PanMode::Dual),
        _ => None,
    }
}

/// A negative coefficient inherits the project law. Match supported center gains.
fn pan_law(gain: Option<f64>) -> Option<crate::strip::PanLaw> {
    use crate::strip::PanLaw;
    let gain = gain.filter(|g| *g > 0.0)?;
    [(1.0, PanLaw::Flat), (0.707946, PanLaw::Minus3), (0.595662, PanLaw::Minus4_5), (0.501187, PanLaw::Minus6)]
        .into_iter().find_map(|(g, law)| ((gain - g).abs() < 0.01).then_some(law))
}

fn pan(v: Option<f64>) -> f32 {
    crate::mix::clamp_pan(v.unwrap_or(0.0) as f32)
}

/// A REAPER color: it counts only with its 0x1000000 flag set, and Windows keeps it blue first.
fn parse_color(v: Option<&str>, bgr: bool) -> Option<Rgb> {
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

/// A click pattern REAPER saved as its text, or as `PATTERN`'s bits for `clicks` clicks.
fn click_pattern(text: Option<&str>, bits: Option<i64>, clicks: u32) -> Option<crate::click::ClickPattern> {
    use crate::click::ClickPattern;
    text.filter(|t| !t.is_empty()).map(ClickPattern::new).or_else(|| bits.filter(|b| *b != 0).map(|b| ClickPattern::from_bits(b as u64, clicks)))
}

/// The tempo and time signature, with the tempo envelope's points moved from seconds to
/// quarter notes. Ramps other than square are taken as straight, so every point keeps its time.
/// The metronome's pattern and speed come from `<METRONOME`'s `PATTERNSTR` (or `PATTERN`) and
/// `MULT`, and a time signature marker sets its own pattern from there when its flags have 8:
/// `PT`'s eleventh field holds the bits and its thirteenth the text.
fn tempo(proj: &Chunk) -> Tempo {
    let mut t = Tempo::default();
    each_line(proj, |v| {
        if v[0] == "TEMPO" {
            t.bpm = num(v, 1).unwrap_or(120.0).clamp(MIN_BPM, MAX_BPM);
            t.num = int(v, 2).filter(|n| (1..=64).contains(n)).unwrap_or(4) as u32;
            t.den = int(v, 3).filter(|n| (1..=64).contains(n)).unwrap_or(4) as u32;
        }
    });
    if let Some(m) = proj.chunk("METRONOME") {
        let (mut text, mut bits) = (None, None);
        each_line(m, |v| match v[0] {
            "PATTERNSTR" => text = v.get(1).map(|s| s.to_string()),
            "PATTERN" => bits = int(v, 2),
            "MULT" => t.click_speed = crate::click::ClickSpeed::from_mult(int(v, 1).unwrap_or(1)),
            _ => {}
        });
        t.pattern = click_pattern(text.as_deref(), bits, t.num);
    }
    let Some(env) = proj.chunk("TEMPOENVEX") else { return t };
    let mut points = Vec::new();
    each_line(env, |v| {
        if v[0] == "PT"
            && let (Some(at), Some(bpm)) = (num(v, 1), num(v, 2))
        {
            let flags = int(v, 6);
            let sig = int(v, 4)
                .filter(|&s| s > 0 && flags.is_none_or(|f| f & 1 != 0))
                .map(|s| ((s & 0xFFFF) as u32, (s >> 16) as u32))
                .filter(|&(n, d)| (1..=64).contains(&n) && (1..=64).contains(&d));
            let partial = flags.is_some_and(|f| f & 4 != 0);
            let pattern = sig.filter(|_| flags.is_some_and(|f| f & 8 != 0)).and_then(|(n, _)| click_pattern(v.get(12).copied(), int(v, 10), n));
            points.push((at.max(0.0), bpm.clamp(MIN_BPM, MAX_BPM), shape(num(v, 3)) == Shape::Square, sig, partial, pattern));
        }
    });
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut secs, mut bpm, mut square, mut qn) = (0.0, t.bpm, true, 0.0);
    for (k, &(at, value, sq, sig, partial, pattern)) in points.iter().enumerate() {
        if k == 0 && at <= 1e-9 {
            t.bpm = value;
            t.shape = if sq { Shape::Square } else { Shape::Linear };
            if let Some((n, d)) = sig {
                (t.num, t.den) = (n, d);
            }
            if pattern.is_some() {
                t.pattern = pattern;
            }
        } else {
            qn += span_qn(at - secs, bpm, value, square);
            t.changes.push(Point { at: qn, value, shape: if sq { Shape::Square } else { Shape::Linear }, tension: 0.0 });
            if let Some((n, d)) = sig {
                let bar = t.bar_at_qn(qn).round().max(0.0);
                let on_bar = (t.qn_at_bar(bar) - qn).abs() < 1e-6;
                let at = if partial && !on_bar { qn } else { t.qn_at_bar(bar) };
                if at <= 1e-9 {
                    (t.num, t.den) = (n, d);
                    t.pattern = pattern.or(t.pattern);
                } else if (partial && !on_bar) || t.signature(bar) != (n, d) || pattern.is_some() {
                    t.signatures.push(Signature { at, num: n, den: d, pattern });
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
        let lane = int(v, 10).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
        p.markers.push(Marker { position: at, name, lane, color: parse_color(v.get(5).copied(), cx.bgr) });
        return;
    }
    if let Some(k) = open.iter().position(|(i, _)| *i == idx) {
        let (_, mut r) = open.swap_remove(k);
        r.end = at.max(r.start);
        p.regions.push(r);
    } else {
        let color = parse_color(v.get(5).copied(), cx.bgr);
        open.push((idx, Region { name, start: at, end: at, color, matrix: Default::default() }));
    }
}

/// The region render matrix: each region's `REGIONRENDER` block after its start, the tracks
/// it renders by GUID with the channel count each file is forced to (0 for the render's own),
/// the master by its `MASTER_TRACKID` GUID, and the master mix (4) or every track (2) in its
/// marker flags. The entire project row is `ENTPROJREGION` with the same flags and its
/// `ENTPROJRENDER` block of tracks, as REAPER 7 writes them.
fn region_matrix(proj: &Chunk, p: &mut Project) {
    use crate::project::{RenderRow, RenderTarget};
    let mut guids: HashMap<&str, RenderTarget> = proj
        .chunks("TRACK")
        .zip(&p.tracks)
        .filter_map(|(c, t)| c.lines().find_map(|l| l.strip_prefix("TRACKID ")).or(c.arg(0)).map(|g| (g.trim(), RenderTarget::Track(t.id))))
        .collect();
    if let Some(g) = proj.lines().find_map(|l| l.strip_prefix("MASTER_TRACKID ")) {
        guids.insert(g.trim(), RenderTarget::Master);
    }
    let all: Vec<RenderTarget> = p.tracks.iter().map(|t| RenderTarget::Track(t.id)).collect();
    let flagged = |flags: i64| {
        let mut row = RenderRow::default();
        if flags & 4 != 0 {
            row.render.push(RenderTarget::Master);
        }
        if flags & 2 != 0 {
            row.render.extend(all.iter().copied());
        }
        row
    };
    let cells = |c: &Chunk, row: &mut RenderRow| {
        for line in c.lines() {
            let Some(rest) = line.strip_prefix("TRACK ") else { continue };
            let mut v = rest.split_whitespace();
            let Some(&target) = v.next().and_then(|g| guids.get(g)) else { continue };
            row.render.push(target);
            if let Some(n) = v.next().and_then(|n| n.parse::<u16>().ok()).filter(|&n| n > 0) {
                row.render_channels.push((target, n.min(64)));
            }
        }
    };
    let tidy = |mut row: RenderRow| {
        row.render.sort();
        row.render.dedup();
        row.render_channels.sort();
        row.render_channels.dedup_by_key(|c| c.0);
        row
    };
    let mut seen: HashMap<String, (f64, String)> = HashMap::new();
    let mut picks: Vec<((f64, String), RenderRow)> = Vec::new();
    let mut whole = flagged(proj.lines().find_map(|l| l.strip_prefix("ENTPROJREGION ")).and_then(|v| v.split_whitespace().next()?.parse().ok()).unwrap_or(0));
    let mut buf = Vec::new();
    for n in &proj.nodes {
        match n {
            Node::Line(l) if l.starts_with("MARKER ") => {
                buf.clear();
                buf.extend(tokens(l));
                let flags = int(&buf, 4).unwrap_or(0);
                let (Some(idx), Some(at)) = (buf.get(1), num(&buf, 2)) else { continue };
                if flags & 1 == 0 || seen.contains_key(*idx) {
                    continue;
                }
                let key = (at, buf.get(3).copied().unwrap_or("").to_string());
                seen.insert(idx.to_string(), key.clone());
                picks.push((key, flagged(flags)));
            }
            Node::Chunk(c) if c.name() == "REGIONRENDER" => {
                let Some(key) = c.arg(0).and_then(|i| seen.get(i)) else { continue };
                let Some((_, row)) = picks.iter_mut().find(|(k, _)| k == key) else { continue };
                cells(c, row);
            }
            Node::Chunk(c) if c.name() == "ENTPROJRENDER" => cells(c, &mut whole),
            _ => {}
        }
    }
    p.whole_matrix = tidy(whole);
    for ((start, name), row) in picks.into_iter().filter(|(_, r)| !r.render.is_empty()) {
        if let Some(r) = p.regions.iter_mut().find(|r| r.start == start && r.name == name && r.matrix.render.is_empty()) {
            r.matrix = tidy(row);
        }
    }
}

/// A send waiting for every track to exist, with what it carries and its envelopes.
struct Recv {
    from: usize,
    to: usize,
    send: TrackSend,
    audio: bool,
    midi: bool,
    lanes: Vec<(SendEnv, Lane)>,
}

/// Which of a send's controls an envelope moves.
#[derive(Clone, Copy)]
enum SendEnv {
    Volume,
    Pan,
    Mute,
}

impl SendEnv {
    fn target(self, send: SendId) -> Target {
        match self {
            SendEnv::Volume => Target::SendVolume { send },
            SendEnv::Pan => Target::SendPan { send },
            SendEnv::Mute => Target::SendMute { send },
        }
    }
}

/// Each track, and the group flags each carries.
fn tracks(proj: &Chunk, cx: &Cx, p: &mut Project) -> Vec<GroupFlags> {
    let mut folders: Vec<TrackId> = Vec::new();
    let mut recvs = Vec::new();
    let mut flags = Vec::new();
    let mut maps = Vec::new();
    for (k, c) in proj.chunks("TRACK").enumerate() {
        let mut t = p.new_track();
        t.parent = folders.last().copied();
        t.pan_mode = cx.pan_mode;
        let (bus, close, f) = track(c, &mut t, cx, k, &mut recvs, &mut maps);
        flags.push(f);
        match bus {
            1 => folders.push(t.id),
            2 => {
                let levels = usize::try_from(close.unsigned_abs()).unwrap_or(usize::MAX).max(1);
                folders.truncate(folders.len().saturating_sub(levels));
            }
            _ => {}
        }
        p.tracks.push(t);
    }
    p.midi_maps.extend(maps);
    for r in recvs {
        if r.from == r.to || r.to >= p.tracks.len() {
            continue;
        }
        let to = p.tracks[r.to].id;
        let id = SendId(p.alloc_id().0);
        let Some(src) = p.tracks.get_mut(r.from) else { continue };
        let signal = match (r.audio, r.midi) {
            (true, true) => SendSignal::Both,
            (true, false) => SendSignal::Audio,
            (false, true) => SendSignal::Midi,
            (false, false) => continue,
        };
        src.sends.push(TrackSend { to, signal, id, ..r.send });
        for (kind, mut lane) in r.lanes {
            lane.target = kind.target(id);
            src.automation.push(lane);
        }
    }
    flags
}

/// Fill `t` from its chunk. Returns its folder state (1 starts a folder, 2 ends as many as the
/// second number says) and its group flags.
fn track(c: &Chunk, t: &mut Track, cx: &Cx, index: usize, recvs: &mut Vec<Recv>, maps: &mut Vec<crate::midi_map::MidiMap>) -> (i64, i64, GroupFlags) {
    let mut bus = (0, 0);
    let mut flags = [0u64; GROUP_FIELDS];
    let (mut fixed, mut lane_count, mut solo, mut lane_names) = (false, 0usize, None::<Vec<u64>>, Vec::new());
    let (mut lane_flags, mut lane_rec, mut comp) = ((9, 0), (-1, -1), Vec::new());
    let mut open = false;
    for n in &c.nodes {
        match n {
            Node::Line(l) if l.starts_with("AUXRECV") => {
                let v: Vec<&str> = tokens(l).collect();
                open = match recv_line(&v, index) {
                    Some(r) => {
                        recvs.push(r);
                        true
                    }
                    None => false,
                };
            }
            Node::Chunk(e) => {
                let kind = match e.name() {
                    "AUXVOLENV" => (SendEnv::Volume, Scale::Gain),
                    "AUXPANENV" => (SendEnv::Pan, Scale::Flip),
                    "AUXMUTEENV" => (SendEnv::Mute, Scale::Unmute),
                    _ => continue,
                };
                if open && let Some(r) = recvs.last_mut()
                    && let Some(lane) = lane(e, kind.1, &cx.auto_pools, Lane::new(kind.0.target(SendId(0))))
                {
                    r.lanes.push((kind.0, lane));
                }
            }
            _ => {}
        }
    }
    each_line(c, |v| match v[0] {
        "GROUP_FLAGS" | "GROUP_FLAGS_HIGH" => {
            let shift = if v[0] == "GROUP_FLAGS" { 0 } else { 32 };
            for (k, f) in flags.iter_mut().enumerate() {
                *f |= mask(v, k + 1) << shift;
            }
        }
        "FREEMODE" => fixed = int(v, 1) == Some(2),
        "ITEMLANES" => lane_count = int(v, 1).unwrap_or(0).clamp(0, crate::project::MAX_FIXED_LANES as i64) as usize,
        "LANESOLO" => solo = Some((1..v.len()).map(|i| mask(v, i)).collect()),
        "LANENAME" => lane_names = v[1..].iter().map(|n| n.to_string()).collect(),
        "FIXEDLANES" => lane_flags = (int(v, 1).unwrap_or(9), int(v, 4).unwrap_or(0)),
        "LANEREC" => lane_rec = (int(v, 1).unwrap_or(-1), int(v, 2).unwrap_or(-1)),
        "LINKEDLANE" => {
            if let (Some(start), Some(end), Some(lane)) = (num(v, 1), num(v, 2), int(v, 3)) {
                comp.push(crate::project::CompArea { start, end, lane: lane.clamp(0, crate::project::MAX_FIXED_LANES as i64 - 1) as u16 });
            }
        }
        "NAME" => {
            if let Some(n) = v.get(1).filter(|n| !n.trim().is_empty()) {
                t.name = n.to_string();
            }
        }
        "PEAKCOL" => t.color = parse_color(v.get(1).copied(), cx.bgr),
        "PANMODE" => t.pan_mode = rpp_pan_mode(int(v, 1)).unwrap_or(cx.pan_mode),
        "WIDTH" => t.width = pan(num(v, 1).or(Some(1.0))),
        "VOLPAN" => {
            t.dual_pan = [pan(num(v, 4).or(Some(-1.0))), pan(num(v, 5).or(Some(1.0)))];
            t.pan_law = pan_law(num(v, 3));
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
        "NCHAN" => t.channels = crate::chans::clamp_channels(int(v, 1).unwrap_or(2).clamp(2, crate::chans::MAX_CHANNELS as i64) as u8),
        "FX" => t.fx_bypass = !flag(v, 1),
        "BEAT" => t.timebase = timebase(num(v, 1)),
        "AUTOMODE" => t.auto_mode = automation_mode(int(v, 1)),
        "SHOWINMIX" => {
            t.hide_in_mixer = num(v, 1) == Some(0.0);
            t.hide_in_arrange = num(v, 4) == Some(0.0);
        }
        "PLAYOFFS" => t.play_offset = play_offset(v, cx.rate),
        "TRACKHEIGHT" => t.height = num(v, 1).filter(|h| *h > 0.0).map(|h| h as f32),
        "SPACER" => t.spacer = (int(v, 1).unwrap_or(0) != 0).then_some(crate::project::SPACER_H),
        "CUSTOM_NOTE_ORDER" => t.note_order = crate::note_names::tidy_order((1..v.len()).filter_map(|k| u8::try_from(int(v, k)?).ok()).collect()),
        "HWOUT" => {
            if let Some(o) = hw_out(v) {
                t.output.pairs.push(o);
            }
        }
        "MIDIOUT" => t.midi_out = midi_out(v),
        "REC" => {
            t.armed = flag(v, 1);
            if let Some(input) = rec_input(int(v, 2).unwrap_or(-1)) {
                t.input = input;
            }
            t.monitor = int(v, 3).unwrap_or(0) != 0;
            t.record_mode = rec_mode(int(v, 4).unwrap_or(0));
        }
        "TRACKID" => {
            if let Some(n) = v.get(1).and_then(|g| cx.track_notes.get(g)) {
                t.notes.clone_from(n);
            }
        }
        _ => {}
    });
    t.automation = lanes(c, &cx.auto_pools, &[("VOLENV", Target::PreFxVolume, Scale::Gain), ("PANENV", Target::PreFxPan, Scale::Flip), ("WIDTHENV", Target::PreFxWidth, Scale::Width), ("VOLENV2", Target::Volume, Scale::Gain), ("PANENV2", Target::Pan, Scale::Flip), ("WIDTHENV2", Target::Width, Scale::Width), ("MUTEENV", Target::Mute, Scale::Unmute)]);
    let freeze = c.chunk("FREEZE");
    if let Some(fx) = freeze.and_then(|f| f.chunk("FXCHAIN")).or(c.chunk("FXCHAIN")) {
        let chain = fx_chain(fx, t.channels as usize, &cx.auto_pools);
        t.channels = crate::chans::clamp_channels(chain.width as u8);
        (t.fx, t.fx_oversample, t.fx_pdc) = (chain.slots, chain.oversample, chain.pdc);
        t.automation.extend(chain.lanes);
        maps.extend(chain.learned.into_iter().map(|(fx, param, control)| crate::midi_map::MidiMap::new(crate::midi_map::MidiTarget { owner: Some(t.id), fx, param }, control)));
    }
    if let Some(fx) = c.chunk("FXCHAIN_REC") {
        let chain = fx_chain(fx, t.channels as usize, &cx.auto_pools);
        (t.input_fx, t.input_fx_oversample, t.input_fx_pdc) = (chain.slots, chain.oversample, chain.pdc);
    }
    t.items = c.chunks("ITEM").filter_map(|i| item(i, cx)).collect();
    if let Some(n) = c.chunk("MIDINOTENAMES") {
        t.note_names = note_names(n);
    }
    if let Some(f) = freeze {
        let originals: Vec<Item> = f.chunks("ITEM").filter_map(|i| item(i, cx)).collect();
        if !originals.is_empty()
            && let Some(render) = t.items.iter().find(|i| i.audio_path().is_some())
        {
            t.frozen = render.audio_path().map(|path| crate::freeze::Frozen { path: path.to_path_buf(), start: render.position, length: render.length });
            t.items = originals;
        }
    }
    if fixed {
        let count = t.items.iter().map(|i| i.lane as usize + 1).max().unwrap_or(1).max(lane_count).max(1);
        let mut lanes = FixedLanes::new(count);
        for (k, l) in lanes.lanes.iter_mut().enumerate() {
            l.name = lane_names.get(k).filter(|n| **n != (k + 1).to_string()).cloned().unwrap_or_default();
            if let Some(words) = &solo {
                l.plays = words.get(k / 32).is_some_and(|w| w >> (k % 32) & 1 != 0);
            }
        }
        let n = lanes.lanes.len();
        let lane = |k: i64| u16::try_from(k).ok().filter(|&k| (k as usize) < n);
        let flags = lane_flags.0;
        lanes.auto_remove = flags & 1 != 0;
        lanes.auto_comp = flags & 2 == 0;
        lanes.record = if flags & 4 != 0 { crate::project::LaneRecord::Lanes } else { crate::project::LaneRecord::Layers };
        lanes.big = flags & 8 != 0;
        lanes.at_bottom = flags & 16 != 0;
        lanes.hide_buttons = flags & 32 != 0;
        lanes.mask = lane_flags.1 != 0;
        lanes.record_into = lane(lane_rec.0);
        lanes.comp_lane = lane(lane_rec.1);
        if lanes.comp_lane.is_some() {
            comp.retain(|c| c.end > c.start && (c.lane as usize) < n);
            comp.sort_by(|a, b| a.start.total_cmp(&b.start));
            lanes.comp = comp;
        }
        t.fixed_lanes = Some(lanes);
    } else {
        for i in &mut t.items {
            i.lane = 0;
        }
    }
    (bus.0, bus.1, flags)
}

/// A `PLAYOFFS` line: the offset, in samples at `rate` when its flags have 2 set, otherwise
/// in seconds, and none when its flags have 1 set, which turns it off.
fn play_offset(v: &[&str], rate: f64) -> f64 {
    let (value, flags) = (num(v, 1).unwrap_or(0.0), int(v, 2).unwrap_or(0));
    let secs = if flags & 2 != 0 { value / rate.max(1.0) } else { value };
    if flags & 1 != 0 { 0.0 } else { secs.clamp(-crate::edit::MAX_PLAY_OFFSET, crate::edit::MAX_PLAY_OFFSET) }
}

/// A `HWOUT` or `MASTERHWOUT` line: the device output (1024 set for one channel), how it's
/// sent, volume, pan, mute, polarity and the track's channel it plays from.
fn hw_out(v: &[&str]) -> Option<crate::project::HwOut> {
    let out = int(v, 1).filter(|o| *o >= 0)?;
    let pair = ((out & 1023) / 2).min(u16::MAX as i64) as u16;
    let from = int(v, 7).unwrap_or(0).max(0);
    Some(crate::project::HwOut { pair, level_db: db(num(v, 3).unwrap_or(1.0)), pan: pan(num(v, 4)), mute: flag(v, 5), polarity: flag(v, 6), from: ((from & 1023) / 2).min(crate::chans::MAX_PAIRS as i64 - 1) as u8 })
}

/// Where a MIDI port REAPER names by its place in this machine's list is kept until the window
/// opening the project puts a name to it: this, then the place counted from 0.
pub const PORT_BY_INDEX: &str = "#reaper-midi-out-";

/// A `MIDIOUT` line: the device in the bits above 5 and the channel below, 0 keeping each
/// message's own. -1 sends nowhere.
fn midi_out(v: &[&str]) -> Option<crate::project::MidiOut> {
    let n = int(v, 1).filter(|n| *n >= 0)?;
    Some(crate::project::MidiOut { port: format!("{PORT_BY_INDEX}{}", n >> 5), channel: ((n & 31) as u8).saturating_sub(1).min(15) })
}

/// A `REC` line's input: a device input from 0, a stereo pair from 1024, MIDI from 4096 (the
/// channel in the low five bits, 0 for all, and the device above, 63 for all; other devices
/// are numbered on REAPER's machine, so they come in as all), or none at -1.
fn rec_input(n: i64) -> Option<crate::project::Input> {
    use crate::project::Input;
    match n {
        -1 => Some(Input::None),
        0..1024 => Some(Input::Audio { channel: n as u16, stereo: false }),
        1024..2048 => Some(Input::Audio { channel: (n - 1024) as u16, stereo: true }),
        4096..8192 => Some(Input::Midi { device: None, channel: ((n & 31) as u8).min(16) }),
        _ => None,
    }
}

/// A `REC` line's record mode, as REAPER numbers them; output recording comes in as input.
fn rec_mode(n: i64) -> crate::project::RecordMode {
    use crate::project::RecordMode;
    match n {
        2 => RecordMode::Disabled,
        7 => RecordMode::MidiOverdub,
        8 => RecordMode::MidiReplace,
        9 => RecordMode::MidiTouchReplace,
        16 => RecordMode::MidiLatchReplace,
        _ => RecordMode::Input,
    }
}

/// An `AUXRECV` line: the track it comes from, how and how loud, and which channels.
fn recv_line(v: &[&str], to: usize) -> Option<Recv> {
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
        flat_pan: true,
        level_db: db(num(v, 3).unwrap_or(1.0)),
        pan: pan(num(v, 4)),
        mute: flag(v, 5),
        mono: flag(v, 6) || (src >= 0 && src & 1024 != 0),
        polarity: flag(v, 7),
        mode,
        chans: Chans { from: if src >= 0 { pair(src) } else { 0 }, to: pair(dst) },
        ..TrackSend::new(TrackId(0))
    };
    Some(Recv { from, to, send, audio: src >= 0, midi: int(v, 11).is_none_or(|m| m & 31 != 31), lanes: Vec::new() })
}

/// The first of each envelope chunk named in `kinds` that has points, as a lane.
fn lanes(c: &Chunk, pools: &AutoPools, kinds: &[(&str, Target, Scale)]) -> Vec<Lane> {
    let mut out: Vec<Lane> = Vec::new();
    for &(name, target, scale) in kinds {
        if out.iter().any(|l| l.target == target) {
            continue;
        }
        if let Some(lane) = c.chunk(name).and_then(|e| lane(e, scale, pools, Lane::new(target))) {
            out.push(lane);
        }
    }
    out
}

/// An envelope chunk's lane: its points and its automation items, if it has either.
fn lane(e: &Chunk, scale: Scale, pools: &AutoPools, lane: Lane) -> Option<Lane> {
    let items = auto_items(e, scale, pools);
    let (curve, off) = envelope(e, scale);
    let trim = matches!(lane.target, Target::Volume | Target::Pan | Target::Width | Target::Mute | Target::SendVolume { .. } | Target::SendPan { .. });
    (curve.is_some() || !items.is_empty()).then(|| Lane { curve: curve.unwrap_or_default(), off, items, trim, ..lane })
}

/// An envelope's automation items: each `POOLEDENVINST` line places a pooled pattern with its
/// id, position, length, start offset, rate, selection, baseline, amplitude and whether it
/// loops. A pattern's `PPT` points and its `SRCLEN` are in quarter notes, taken here at the
/// tempo where the item starts, and its values run from 0 to 1 over the envelope's range:
/// along the fader up to +6 dB for a volume envelope with `VOLTYPE 1`, from -1 to 1 for pan
/// and width (checked against REAPER 7.86).
fn auto_items(e: &Chunk, scale: Scale, pools: &AutoPools) -> Vec<AutoItem> {
    let fader = e.lines().any(|l| l.trim() == "VOLTYPE 1");
    let mut out = Vec::new();
    each_line(e, |v| {
        if v[0] != "POOLEDENVINST" {
            return;
        }
        let Some((id, pool)) = int(v, 1).and_then(|id| Some((id, *pools.chunks.get(&id)?))) else { return };
        let (Some(position), Some(length)) = (num(v, 2), num(v, 3).filter(|l| *l > 0.0)) else { return };
        let qn = 60.0 / pools.tempo.bpm_at(position.max(0.0)).max(1.0);
        let span = pool.lines().find_map(|l| l.strip_prefix("SRCLEN ")).and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| *s > 0.0).map_or(length, |s| s * qn);
        let mut raw = Vec::new();
        each_line(pool, |v| {
            if matches!(v[0], "PPT" | "PT")
                && let (Some(at), Some(n)) = (num(v, 1), num(v, 2))
            {
                raw.push(Point { at: at * qn, value: scale.of_unit(n, fader), shape: shape(num(v, 3)), tension: num(v, 7).unwrap_or(0.0).clamp(-1.0, 1.0) });
            }
        });
        let pattern = scaled(raw, scale, fader).unwrap_or_default();
        let mut item = AutoItem::new(position.max(0.0), length, span, pattern);
        item.offset = num(v, 4).unwrap_or(0.0).max(0.0);
        item.rate = num(v, 5).filter(|r| *r > 1e-6).unwrap_or(1.0);
        item.baseline = num(v, 7).unwrap_or(0.5).clamp(0.0, 1.0);
        item.amplitude = num(v, 8).unwrap_or(1.0).clamp(-1.0, 1.0);
        item.once = int(v, 9) == Some(0);
        item.pool = u32::try_from(id).ok();
        out.push(item);
    });
    out
}

/// A note's length from REAPER's grid, in whole notes: 4 for quarters, and whether it's a
/// triplet or dotted one.
fn grid(whole: f64) -> Option<(u32, Option<bool>)> {
    let note = |n: f64| (n.round() as u32).is_power_of_two().then_some(n.round() as u32).filter(|r| (n - *r as f64).abs() < 1e-3 && (1..=128).contains(r));
    if whole <= 0.0 {
        return None;
    }
    note(1.0 / whole).map(|n| (n, None)).or_else(|| note(2.0 / (3.0 * whole)).map(|n| (n, Some(true)))).or_else(|| note(1.5 / whole).map(|n| (n, Some(false))))
}

/// A project's render lines, as REAPER saves its render dialog.
#[derive(Default)]
struct RenderLines {
    /// `RENDER_RANGE`: the bounds, custom start and end, which bounds get the tail (a bit for
    /// each bounds number) and the tail in milliseconds.
    range: Option<(i64, f64, f64, i64, f64)>,
    /// `RENDER_FMT`: channels and sample rate.
    fmt: Option<(i64, i64)>,
    /// `RENDER_STEMS`: the source. 0 the master mix, 1 master and stems, 2 stems, 8 the
    /// region render matrix, 32 selected items, 64 selected items through the master; 16
    /// writes tracks with only mono media to mono files and 128 renders stems through the
    /// master.
    stems: i64,
    /// `RENDER_DITHER`: 1 dithers the master, 2 noise shapes it, 4 and 8 do so for stems.
    dither: i64,
    /// `RENDER_ADDTOPROJ`: 1 adds the files to the project.
    add: i64,
    /// `RENDER_NORMALIZE`: flags, the target and brickwall as gains, then the fade in and out
    /// in seconds.
    normalize: Option<(i64, f64, f64, f64, f64)>,
    /// `RENDER_1X`: the render speed and its limit.
    speed: Option<(i64, i64)>,
    /// `RENDER_RESAMPLE`: the render resample mode, then Project settings' playback resample
    /// mode and the render dialog's "Mix/process FX at project or hardware sample rate" (as
    /// REAPER 7.86 lays them out, `3 0 1` by default). We always mix at the project's rate
    /// and resample media for playback our own way, so only the first is used.
    resample: Option<i64>,
    /// `RENDER_TRIM`: the start and end trim thresholds as gains and the start and end pads in
    /// seconds, each on when `RENDER_NORMALIZE`'s flags say.
    trim: Option<(f64, f64, f64, f64)>,
}

/// Render settings from a project's render lines, the time selection and its format block.
fn render_spec(r: &RenderLines, selection: Option<(f64, f64)>, cfg: Option<Vec<u8>>, cfg2: Option<Vec<u8>>) -> crate::render::RenderSpec {
    use crate::render::{Bounds, StemSound};
    let (kind, start, end, tail_bits, tail_ms) = r.range.unwrap_or((1, 0.0, 0.0, 0, 0.0));
    let selected = selection.filter(|(a, b)| b > a);
    let bounds = match kind {
        0 if end > start => Bounds::Custom { start, end },
        2 => selected.map_or(Bounds::Project, |(start, end)| Bounds::Range { start, end }),
        3 => Bounds::Regions,
        5 => selected.map_or(Bounds::Regions, |(start, end)| Bounds::RegionsIn { start, end }),
        6 | 7 => Bounds::Markers,
        4 => Bounds::Items,
        _ => Bounds::Project,
    };
    let mut spec = crate::render::RenderSpec { bounds, ..Default::default() };
    let tail_bit = match kind {
        0 => 1,
        1 => 2,
        2 => 4,
        3 | 6 => 8,
        4 => 16,
        _ => 32,
    };
    spec.tail = if tail_bits & tail_bit != 0 { (tail_ms / 1000.0).clamp(0.0, 60.0) } else { 0.0 };
    if let Some((channels, rate)) = r.fmt {
        spec.mono = channels == 1;
        spec.all_channels = channels > 2;
        spec.rate = u32::try_from(rate).ok().filter(|r| (8000..=384000).contains(r));
    }
    let source = r.stems & (1 | 2 | 8 | 32 | 64);
    spec.mix = source & (2 | 8 | 32 | 64) == 0;
    spec.matrix = source & 8 != 0;
    if source & (32 | 64) != 0 {
        spec.bounds = Bounds::Items;
    }
    spec.stem_sound = match (r.stems & 128 != 0, source & 32 != 0) {
        (_, true) => StemSound::Raw,
        (true, _) => StemSound::ThroughMaster,
        _ => StemSound::Track,
    };
    spec.mono_media = r.stems & 16 != 0;
    spec.dither = r.dither & 5 != 0;
    spec.dither = spec.dither || r.dither & 10 != 0;
    spec.shaping = if r.dither & 10 != 0 { crate::fx::Shaping::Optimized } else { crate::fx::Shaping::Basic };
    spec.add_to_project = r.add & 1 != 0;
    if let Some((flags, target, wall, fade_in, fade_out)) = r.normalize {
        use crate::render::{Measure, Normalize};
        let measure = match flags & 14 {
            0 => Some(Measure::Lufs),
            2 => Some(Measure::Rms),
            4 => Some(Measure::Peak),
            6 => Some(Measure::TruePeak),
            8 => Some(Measure::Momentary),
            10 => Some(Measure::ShortTerm),
            _ => None,
        };
        let db = |g: f64| (20.0 * g.max(1e-9).log10()) as f32;
        spec.normalize = measure.filter(|_| flags & 1 != 0).map(|measure| Normalize { measure, target: db(target), only_louder: flags & 256 != 0, together: flags & (32 | 4096) != 0 });
        spec.limit = (flags & 64 != 0).then(|| db(wall));
        spec.fade_in = if flags & 512 != 0 { fade_in.max(0.0) } else { 0.0 };
        spec.fade_out = if flags & 1024 != 0 { fade_out.max(0.0) } else { 0.0 };
    }
    if let Some((format, bitrate, cues)) = cfg.as_deref().and_then(render_format) {
        (spec.format, spec.bitrate, spec.cues) = (format, bitrate, cues);
    }
    if let Some(video) = cfg.as_deref().and_then(render_video) {
        spec.video = video;
    }
    spec.secondary = cfg2.as_deref().and_then(render_format).map(|(format, bitrate, _)| crate::render::Secondary { format, bitrate });
    if let Some((k, cap)) = r.speed {
        spec.speed = crate::render::RenderSpeed::from_rpp(k, cap);
    }
    if let Some(k) = r.resample {
        spec.resample = crate::render::Resample::from_rpp(k);
    }
    if let (Some((flags, ..)), Some((start, end, pad_start, pad_end))) = (r.normalize, r.trim) {
        let db = |g: f64| (20.0 * g.max(1e-9).log10()) as f32;
        spec.trim_start = (flags & 16384 != 0).then(|| db(start));
        spec.trim_end = (flags & 32768 != 0).then(|| db(end));
        spec.pad_start = if flags & (1 << 16) != 0 { pad_start.clamp(0.0, 60.0) } else { 0.0 };
        spec.pad_end = if flags & (2 << 16) != 0 { pad_end.clamp(0.0, 60.0) } else { 0.0 };
    }
    spec
}

/// The format a `RENDER_CFG` or `RENDER_CFG2` block holds: its kind and bits, the bit rate of
/// a lossy one, and whether a WAV writes cues.
fn render_format(c: &[u8]) -> Option<(crate::render::RenderFormat, Option<u32>, bool)> {
    use crate::render::RenderFormat;
    let bits = c.get(4).copied();
    let field = |k: usize| u32_at(c, 4 + 4 * k);
    let kbps = |k: u32| Some(k).filter(|k| (8..=640).contains(k));
    Some(match c {
        _ if c.starts_with(b"evaw") => {
            let format = match bits {
                Some(8 | 16) => RenderFormat::Wav16,
                Some(32 | 64) => RenderFormat::Wav32,
                _ => RenderFormat::Wav24,
            };
            (format, None, c.get(5).is_some_and(|f| f & 8 != 0))
        }
        _ if c.starts_with(b"calf") => (if bits == Some(16) { RenderFormat::Flac16 } else { RenderFormat::Flac24 }, None, false),
        _ if c.starts_with(b"ffia") => (if bits == Some(16) { RenderFormat::Aiff16 } else { RenderFormat::Aiff24 }, None, false),
        _ if c.starts_with(b"l3pm") => {
            let rate = match (field(0), field(3)) {
                (_, Some(4)) => field(6).and_then(kbps),
                (Some(32 | 64), _) => None,
                (k, _) => k.and_then(kbps),
            };
            (RenderFormat::Mp3, rate, false)
        }
        _ if c.starts_with(b"vggo") => {
            let rate = match c.get(8) {
                Some(1) => u32_at(c, 9).and_then(kbps),
                Some(2) => u32_at(c, 13).and_then(kbps),
                _ => None,
            };
            (RenderFormat::Ogg, rate, false)
        }
        _ if c.starts_with(b"SggO") => (RenderFormat::Opus, c.get(4..8).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|k| k.is_finite()).map(|k| k.round() as u32).and_then(kbps), false),
        _ if c.starts_with(b"PMFF") || c.starts_with(b"FFMP") => {
            let format = match field(0) {
                Some(0) => RenderFormat::Avi,
                Some(1) => RenderFormat::Mpg,
                Some(2) => RenderFormat::Ts,
                Some(3 | 8) => RenderFormat::Mov,
                Some(4) => RenderFormat::Mkv,
                Some(5) => RenderFormat::Flv,
                Some(6) => RenderFormat::Webm,
                _ => RenderFormat::Mp4,
            };
            (format, None, false)
        }
        _ if c.starts_with(b" FIG") || c.starts_with(b"GIF ") => (RenderFormat::Gif, None, false),
        _ if c.starts_with(b"XAVF") || c.starts_with(b"FVAX") => (if field(0) == Some(2) { RenderFormat::Mov } else { RenderFormat::Mp4 }, None, false),
        _ if c.starts_with(b" FMW") && matches!(field(0), Some(0 | 2)) => (RenderFormat::Mp4, None, false),
        _ => return None,
    })
}

/// The video settings of a video `RENDER_CFG`: FFmpeg's (`PMFF`: container, video codec, video
/// kbps, audio codec, audio kbps, width, height, the frame rate as a float, keep source aspect
/// ratio, quality), macOS's (`FVAX`) and Windows Media's (` FMW`) alike, as REAPER 7.86 saves
/// them, and its GIF's (` FIG`: width, height, the most frames a second as a float, then a
/// byte for keeping the aspect ratio and one holding encode transparency in its lowest bit and
/// the low bits of color to ignore in the three above). The container is 0 AVI, 1 MPEG-1,
/// 2 MPEG-2 TS, 3 the old QT/MOV/MP4, 4 MKV, 5 FLV, 6 WebM, 7 MP4 and 8 MOV, and the video and
/// audio codecs are their places in that container's lists
/// ([`VideoCodec::from_rpp`](crate::video::VideoCodec::from_rpp),
/// [`VideoSound::from_rpp`](crate::video::VideoSound::from_rpp)). FFmpeg's H.264, AV1 and MJPEG
/// encode at the quality, its other codecs at the kbps; macOS and Windows Media encode H.264 at
/// the kbps.
fn render_video(c: &[u8]) -> Option<crate::video::VideoSpec> {
    use crate::video::{FPS_RANGE, MAX_SIDE, RppRate, VideoCodec, VideoSound, VideoSpec};
    let field = |k: usize| u32_at(c, 4 + 4 * k);
    let float = |at: usize| c.get(at..at + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64).filter(|f| FPS_RANGE.contains(f)).map(|f| (f * 1000.0).round() / 1000.0);
    let side = |v: Option<u32>| v.filter(|v| *v <= MAX_SIDE);
    if c.starts_with(b" FIG") || c.starts_with(b"GIF ") {
        let keep_aspect = c.get(16).is_none_or(|k| k & 1 != 0);
        let flags = c.get(17).copied().unwrap_or(0);
        return Some(VideoSpec { width: side(field(0))?, height: side(field(1))?, fps: float(12)?, keep_aspect, codec: VideoCodec::Gif, gif_low_bits: flags >> 1 & 7, gif_transparency: flags & 1 != 0, ..Default::default() });
    }
    let ffmpeg = c.starts_with(b"PMFF") || c.starts_with(b"FFMP");
    if !(ffmpeg || c.starts_with(b"XAVF") || c.starts_with(b"FVAX") || c.starts_with(b" FMW")) {
        return None;
    }
    let container = field(0).unwrap_or(7);
    let (codec, rate) = if ffmpeg { VideoCodec::from_rpp(container, field(1).unwrap_or(0)) } else { (VideoCodec::H264, RppRate::Kbps) };
    let kbps = field(2).filter(|k| rate == RppRate::Kbps && codec.takes_kbps() && (16..=1_000_000).contains(k));
    let quality = field(9).filter(|_| rate == RppRate::Quality && codec.takes_quality()).map(|q| q.clamp(1, 100) as u8);
    let audio = field(3).filter(|_| ffmpeg).and_then(|a| VideoSound::from_rpp(container, a));
    let audio_kbps = field(4).filter(|k| audio.is_some_and(VideoSound::takes_kbps) && (8..=1_000).contains(k));
    Some(VideoSpec { width: side(field(5))?, height: side(field(6))?, fps: float(32)?, keep_aspect: field(8).is_none_or(|k| k & 1 != 0), kbps, quality, codec, audio, audio_kbps, ..Default::default() })
}

/// Render tags from a `RENDER_METADATA` block: a `TAG` line for each, its scheme and field
/// (`ID3:TIT2`, `INFO:IART`, `VORBIS:ALBUM` and so on), then its value.
fn render_metadata(c: &Chunk) -> crate::render::Metadata {
    let mut m = crate::render::Metadata::default();
    for line in c.lines() {
        let v: Vec<&str> = tokens(line).collect();
        let (Some(key), Some(value)) = (v.get(1), v.get(2)) else { continue };
        let field = key.rsplit(':').next().unwrap_or(key).to_ascii_uppercase();
        let slot = match field.as_str() {
            "TIT2" | "INAM" | "TITLE" => &mut m.title,
            "TPE1" | "IART" | "ARTIST" => &mut m.artist,
            "TALB" | "IPRD" | "ALBUM" => &mut m.album,
            "TCON" | "IGNR" | "GENRE" => &mut m.genre,
            "TYER" | "TDRC" | "ICRD" | "DATE" | "YEAR" => &mut m.year,
            "COMM" | "ICMT" | "COMMENT" | "DESCRIPTION" => &mut m.comment,
            _ => continue,
        };
        if slot.is_empty() {
            *slot = value.to_string();
        }
    }
    m
}

/// A track's note names from its `MIDINOTENAMES` block: a line for each, its channel (-1 for
/// every channel), note number (128 and up name controllers) and name. Unnamed notes are
/// saved as `-`.
fn note_names(c: &Chunk) -> Vec<crate::note_names::NoteName> {
    let mut names: Vec<crate::note_names::NoteName> = c
        .lines()
        .filter_map(|l| {
            let v: Vec<&str> = tokens(l).collect();
            let channel = int(&v, 0)?;
            let number = u8::try_from(int(&v, 1)?).ok()?;
            let name = v.get(2).filter(|n| !n.is_empty() && **n != "-")?;
            let channel = u8::try_from(channel).ok().filter(|c| *c < 16);
            Some(if number < 128 { crate::note_names::NoteName::note(channel, number, *name) } else { crate::note_names::NoteName::cc(channel, number - 128, *name) })
        })
        .collect();
    crate::note_names::tidy(&mut names);
    names
}

/// A notes chunk's text: its lines, each saved after a `|`.
fn notes(c: &Chunk) -> String {
    c.lines().map(|l| l.strip_prefix('|').unwrap_or(l)).collect::<Vec<_>>().join("\n")
}

/// How an envelope's stored values become a lane's.
#[derive(Clone, Copy, PartialEq)]
enum Scale {
    /// Linear gain, to dB.
    Gain,
    /// Upside down: REAPER's pans have 1 at the left.
    Flip,
    /// REAPER's mute envelopes are 1 where it plays and 0 where it's muted.
    Unmute,
    /// A play rate, kept to the rates a lane plays.
    Rate,
    /// From -1 to 1, as a track's width.
    Width,
    /// A take's pitch in semitones; an automation item's 0 to 1 spans REAPER's ±3.
    Pitch,
    Plain,
}

impl Scale {
    /// An automation item's value, from 0 to 1 over the envelope's range, as the envelope
    /// keeps it.
    fn of_unit(self, n: f64, fader: bool) -> f64 {
        match self {
            Scale::Gain if fader => fader_gain(n.max(0.0) * fader_pos(2.0)),
            Scale::Gain => n.max(0.0) * 2.0,
            Scale::Flip | Scale::Width => n * 2.0 - 1.0,
            Scale::Pitch => (n * 2.0 - 1.0) * PITCH_RANGE,
            Scale::Unmute | Scale::Rate | Scale::Plain => n,
        }
    }
}

/// An envelope chunk's points as a lane's line, and whether it's off.
fn envelope(c: &Chunk, scale: Scale) -> (Option<Curve>, bool) {
    let (mut off, mut fader) = (false, false);
    let mut raw = Vec::new();
    each_line(c, |v| match v[0] {
        "ACT" => off = !flag(v, 1),
        "VOLTYPE" => fader = int(v, 1) == Some(1),
        "PT" => {
            if let (Some(at), Some(value)) = (num(v, 1), num(v, 2)) {
                raw.push(Point { at, value, shape: shape(num(v, 3)), tension: num(v, 7).unwrap_or(0.0).clamp(-1.0, 1.0) });
            }
        }
        _ => {}
    });
    (scaled(raw, scale, fader), off)
}

/// The semitones either side a take pitch envelope's automation items span, REAPER's default
/// (checked against REAPER 7.86: 2 semitones is saved as 0.8333).
const PITCH_RANGE: f64 = 3.0;

/// A take envelope with its automation items played into its line, as a take's envelope here
/// holds only points: each item's pattern, repeated over it, replaces the line across it.
fn take_curve(e: &Chunk, scale: Scale, pools: &AutoPools) -> Option<(Curve, bool)> {
    let items = auto_items(e, scale, pools);
    let (line, off) = envelope(e, scale);
    if items.is_empty() {
        return line.map(|c| (c, off));
    }
    let range = match scale {
        Scale::Pitch => Some((-PITCH_RANGE, PITCH_RANGE)),
        Scale::Flip => Some((-1.0, 1.0)),
        Scale::Unmute => Some((0.0, 1.0)),
        _ => None,
    };
    let inside = |at: f64| items.iter().any(|i| at >= i.position && at <= i.end());
    let mut points: Vec<Point> = line.as_ref().map_or(Vec::new(), |c| c.points.iter().filter(|p| !inside(p.at)).copied().collect());
    for i in &items {
        let shaped = |v: f64| range.map_or(v, |r| i.shape(v, r));
        if let Some(v) = line.as_ref().and_then(|c| c.value_at(i.position - 1e-6)) {
            points.push(Point::new(i.position - 1e-6, v));
        }
        points.extend(i.points().map(|p| Point { value: shaped(p.value), ..p }));
        if let Some(v) = i.value_at(i.end() - 1e-6) {
            points.push(Point::new(i.end() - 1e-6, shaped(v)));
        }
        if let Some(v) = line.as_ref().and_then(|c| c.value_at(i.end() + 1e-6)) {
            points.push(Point::new(i.end() + 1e-6, v));
        }
    }
    points.sort_by(|a, b| a.at.total_cmp(&b.at));
    Some((Curve::new(points), off))
}

/// An envelope's points as a lane's line, as `scale` says.
fn scaled(mut raw: Vec<Point>, scale: Scale, fader: bool) -> Option<Curve> {
    if raw.is_empty() {
        return None;
    }
    raw.sort_by(|a, b| a.at.total_cmp(&b.at));
    if !matches!(scale, Scale::Gain) {
        let segments = raw.len() - 1;
        for p in &mut raw[..segments] {
            if p.shape == Shape::Bezier { p.shape = Shape::ReaperBezier; }
        }
    }
    let points = match scale {
        Scale::Gain => gain_points(&raw, fader),
        Scale::Flip => raw.iter().map(|p| Point { value: (-p.value).clamp(-1.0, 1.0), ..*p }).collect(),
        Scale::Unmute => raw.iter().map(|p| Point { value: if p.value >= 0.5 { 0.0 } else { 1.0 }, shape: Shape::Square, ..*p }).collect(),
        Scale::Rate => raw.iter().map(|p| Point { value: p.value.clamp(crate::automation::RATE_MIN, crate::automation::RATE_MAX), ..*p }).collect(),
        Scale::Plain | Scale::Width | Scale::Pitch => raw,
    };
    Some(Curve::new(points))
}

/// Store only authored points. Interpolation uses the original gain or fader domain.
fn gain_points(raw: &[Point], fader: bool) -> Vec<Point> {
    raw.iter().enumerate().map(|(i, p)| {
        let value = (20.0 * p.value.abs().log10()).clamp(VOLUME_MIN, crate::mix::MAX_DB as f64);
        let shape = if i + 1 < raw.len() { p.shape.volume(fader) } else { p.shape };
        Point { value, shape, ..*p }
    }).collect()
}

/// A chain as read: its slots, the lanes of their parameter envelopes, and the parameters
/// learned to MIDI controls, by slot id.
#[derive(Default)]
struct Chain {
    slots: Vec<FxSlot>,
    lanes: Vec<Lane>,
    learned: Vec<(u32, u16, crate::midi_map::Control)>,
    /// How many channels it needs: more than the track's when a container has more.
    width: usize,
    /// The whole chain's oversampling.
    oversample: Oversampling,
    /// The whole chain's plugin delay compensation.
    pdc: crate::container::PdcMode,
    /// The id the next slot read takes, counted across the chain and its containers.
    next: u32,
}

/// A chain's plugins in order, each bypassed as the `BYPASS` line before it says,
/// with the lanes of their parameter envelopes, on a track of
/// `channels`. Effects REAPER runs in parallel hear what the one before heard and play beside
/// it; containers become slots holding chains of their own.
fn fx_chain(c: &Chunk, channels: usize, pools: &AutoPools) -> Chain {
    let width = container_width(c, 0).max(channels).min(crate::chans::MAX_CHANNELS as usize);
    let mut chain = Chain { width, next: 1, ..Chain::default() };
    let mut slots = Vec::new();
    chain_into(c, &mut chain, &mut slots, Reach { width, depth: 0, pools });
    let count = chain.next.saturating_sub(1);
    crate::container::visit_mut(&mut slots, &mut |s| {
        for m in &mut s.mods {
            m.link = m.link.filter(|l| l.fx <= count);
        }
    });
    chain.slots = slots;
    chain
}

/// The effects of an `.RfxChain` file, from REAPER's chunks
/// read as a project's chain is.
pub fn fx_chain_file(text: &str) -> Result<Vec<FxSlot>, String> {
    let root = parse(text)?;
    Ok(fx_chain(&root, 2, &AutoPools::new()).slots)
}

/// MIDI controls learned to plugin parameters, as this machine's mappings for the chain of
/// `owner`.
fn learned(p: &mut Project, owner: Option<TrackId>, learned: Vec<(u32, u16, crate::midi_map::Control)>) {
    for (fx, param, control) in learned {
        p.midi_maps.push(crate::midi_map::MidiMap::new(crate::midi_map::MidiTarget { owner, fx, param }, control));
    }
}

/// A `PARMLEARN` line: the parameter (then `:` and its name), then the MIDI message as its
/// status byte with its first data byte above it and the learn mode above that, then flags
/// (checked against REAPER 7.86). Only continuous controls are kept.
fn parm_learn(v: &[&str]) -> Option<(u16, crate::midi_map::Control)> {
    let param: u16 = v.get(1)?.split(':').next()?.parse().ok()?;
    let msg = int(v, 2)?;
    let (status, data) = ((msg & 0xFF) as u8, ((msg >> 8) & 0x7F) as u8);
    let (control, _) = crate::midi_map::Control::read([status, data, 0])?;
    Some((param, control))
}

/// A `PROGRAMENV` chunk: a parameter's modulation, from its base value, LFO, audio control
/// signal and link to another parameter. A `PLINK` line holds the scale, the effect by its place
/// in the chain (one less than the id the slot is given, then `:` and -1), the parameter (then
/// `:` and its name) and the offset, as REAPER 7.86 saves it.
fn program_env(c: &Chunk) -> Option<crate::param_mod::ParamMod> {
    use crate::param_mod::{Direction, LfoShape, ModAudio, ModLfo, ModLink, ParamMod};
    let param: u32 = c.arg(0)?.split(':').next()?.parse().ok()?;
    let mut m = ParamMod::new(param, 0.0);
    m.on = int(&c.head, 2).unwrap_or(0) & 1 == 0;
    let (mut lfo_on, mut audio_on, mut link_on) = (false, false, false);
    let mut lfo = ModLfo { shape: LfoShape::Sine, speed: 1.0, sync: false, phase: 0.0, strength: 1.0, direction: Direction::Centered };
    let mut audio = ModAudio { pair: 0, attack_ms: 300.0, release_ms: 300.0, min_db: -24.0, max_db: 0.0, strength: 1.0, direction: Direction::Up };
    let mut link = ModLink { fx: 0, param: 0, offset: 0.0, scale: 1.0 };
    each_line(c, |v| match v[0] {
        "PARAMBASE" => m.base = num(v, 1).unwrap_or(0.0).clamp(0.0, 1.0),
        "LFO" => lfo_on = flag(v, 1),
        "LFOWT" => (lfo.strength, lfo.direction) = (num(v, 1).unwrap_or(1.0), Direction::from_reaper(num(v, 2).unwrap_or(0.0))),
        "LFOSHAPE" => lfo.shape = LfoShape::from_reaper(int(v, 1).unwrap_or(0)),
        "LFOSYNC" => lfo.sync = flag(v, 1),
        "LFOSPEED" => {
            lfo.speed = num(v, 1).filter(|x| *x > 0.0).unwrap_or(1.0);
            lfo.phase = num(v, 2).unwrap_or(0.0).rem_euclid(1.0);
        }
        "AUDIOCTL" => audio_on = flag(v, 1),
        "AUDIOCTLWT" => (audio.strength, audio.direction) = (num(v, 1).unwrap_or(1.0), Direction::from_reaper(num(v, 2).unwrap_or(1.0))),
        "CHAN" => audio.pair = (int(v, 1).unwrap_or(0).max(0) / 2).min(crate::chans::MAX_PAIRS as i64 - 1) as u8,
        "RMS" => (audio.attack_ms, audio.release_ms) = (num(v, 1).unwrap_or(300.0).max(0.0), num(v, 2).unwrap_or(300.0).max(0.0)),
        "DBLO" => audio.min_db = num(v, 1).unwrap_or(-24.0),
        "DBHI" => audio.max_db = num(v, 1).unwrap_or(0.0),
        "PLINK" => {
            link_on = true;
            link.scale = num(v, 1).unwrap_or(1.0);
            link.fx = v.get(2).and_then(|f| f.split(':').next()?.parse::<u32>().ok()).map_or(0, |k| k.saturating_add(1));
            link.param = v.get(3).and_then(|p| p.split(':').next()?.parse::<u32>().ok()).unwrap_or(0);
            link.offset = num(v, 4).unwrap_or(0.0);
        }
        _ => {}
    });
    m.lfo = lfo_on.then_some(lfo);
    m.audio = audio_on.then_some(audio);
    m.link = (link_on && link.fx != 0).then_some(link);
    Some(m)
}

/// The most channels any container in `c` has, or 0.
fn container_width(c: &Chunk, depth: usize) -> usize {
    if depth > MAX_DEPTH {
        return 0;
    }
    c.chunks("CONTAINER")
        .map(|x| {
            let own = x.lines().find(|l| l.starts_with("CONTAINER_CFG")).and_then(|l| int(&tokens(l).collect::<Vec<_>>(), 1)).unwrap_or(0).clamp(0, 64) as usize;
            own.max(container_width(x, depth + 1))
        })
        .max()
        .unwrap_or(0)
}

/// How a chain is read: how many channels it runs on, how deep in containers, and the pooled
/// automation its envelopes place.
#[derive(Clone, Copy)]
struct Reach<'p> {
    width: usize,
    depth: usize,
    pools: &'p AutoPools<'p>,
}

/// Two channel maps of one link together, `None` being each of `width` channels to its own.
fn merged(a: Option<&ChanMap>, b: Option<&ChanMap>, width: usize) -> Option<ChanMap> {
    let straight = ChanMap::straight(width);
    let m = a.unwrap_or(&straight).union(b.unwrap_or(&straight));
    (m != straight).then_some(m)
}

/// Add `link` to `list`, merging its channels into a link already there from the same place.
fn hear(list: &mut Vec<Link>, link: Link, width: usize) {
    match list.iter_mut().find(|l| l.from == link.from) {
        Some(l) => l.chans = merged(l.chans.as_ref(), link.chans.as_ref(), width),
        None => list.push(link),
    }
}

/// Read the effects of `c`, a chain or a container, onto `out`. Each effect hears what the one
/// before it plays, unless REAPER's `PARALLEL` line before it puts it beside that one, hearing
/// what it hears and adding to what it plays. Returns the oversampling `FX_OVERSAMPLE` gives
/// it.
///
/// REAPER 7 saves an effect's instance oversampling as `NEXT_FX_OVERSAMPLE` before it, a
/// doubling count, and the oversampling of a whole chain as `FX_OVERSAMPLE` ahead of its
/// effects. A container's (`NEXT_FX_OVERSAMPLE` before it, or `FX_OVERSAMPLE` inside) is the
/// container slot's, which its effects run at together.
fn chain_into(c: &Chunk, chain: &mut Chain, out: &mut Vec<FxSlot>, at: Reach) -> Oversampling {
    let (mut bypass, mut parallel, mut offline, mut auto) = (false, false, false, false);
    let mut next = Oversampling::Off;
    let mut own = Oversampling::Off;
    let (mut heard, mut sum) = (vec![Link::new(INPUT)], Vec::<Link>::new());
    let mut first = true;
    let mut last: Option<usize> = None;
    for n in &c.nodes {
        match n {
            Node::Line(l) => {
                let v: Vec<&str> = tokens(l).take(4).collect();
                match v.first() {
                    Some(&"BYPASS") => (bypass, offline) = (flag(&v, 1), flag(&v, 2)),
                    Some(&"AUTOBYPASS") => auto = flag(&v, 1),
                    Some(&"PARALLEL") => parallel = flag(&v, 1),
                    Some(&"PDC_OPTIONS") if at.depth == 0 => chain.pdc = crate::container::PdcMode::from_reaper(int(&v, 1).unwrap_or(1)),
                    Some(&"FX_OVERSAMPLE") => {
                        let os = Oversampling::from_shift(int(&v, 1).unwrap_or(0)).min(Oversampling::X16);
                        match at.depth {
                            0 => chain.oversample = os,
                            _ => own = own.max(os),
                        }
                    }
                    Some(&"NEXT_FX_OVERSAMPLE") => next = Oversampling::from_shift(int(&v, 1).unwrap_or(0)),
                    Some(&"WET") => {
                        if let Some(s) = last.and_then(|k| out.get_mut(k)) {
                            s.wet = num(&v, 1).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
                        }
                    }
                    Some(&"WAK") => {
                        if let Some(s) = last.and_then(|k| out.get_mut(k)) {
                            let embed = int(&v, 2).unwrap_or(0);
                            (s.embed_tcp, s.embed_mcp) = (embed & 1 != 0, embed & 2 != 0);
                        }
                    }
                    Some(&"PARMLEARN") => {
                        if let (Some(id), Some((param, control))) = (last.map(|k| out[k].id), parm_learn(&v)) {
                            chain.learned.push((id, param, control));
                        }
                    }
                    _ => {}
                }
            }
            Node::Chunk(x) if x.name() == "PARMENV" => {
                if let Some(lane) = last.and_then(|k| param_lane(x, &out[k], at.pools)) {
                    chain.lanes.push(lane);
                }
            }
            Node::Chunk(x) if x.name() == "PROGRAMENV" => {
                if let Some(k) = last
                    && let Some(m) = program_env(x)
                {
                    out[k].mods.push(m);
                }
            }
            Node::Chunk(x) if x.name() == "JS_PINMAP" => {
                if let Some(k) = last {
                    out[k].pins = decode(x).and_then(|d| js_pins(&d));
                }
            }
            Node::Chunk(x) if x.name() == "JS_SER" => {
                if let Some(r) = last.and_then(|k| out[k].plugin.as_mut())
                    && let Some(d) = decode(x)
                {
                    r.state.insert("serialize".into(), Blob::from_bytes(&d));
                }
            }
            Node::Chunk(x) if matches!(x.name(), "IN_PINS" | "OUT_PINS") => {}
            Node::Chunk(x) => {
                if !first && !parallel {
                    heard = std::mem::take(&mut sum);
                    if heard.is_empty() {
                        heard = vec![Link::new(INPUT)];
                    }
                }
                first = false;
                last = None;
                let slot = if x.name() == "CONTAINER" {
                    (at.depth < MAX_DEPTH).then(|| container(x, chain, at))
                } else {
                    plugin(x)
                };
                let plays = match slot {
                    Some(mut slot) => {
                        slot.bypass = bypass;
                        (slot.offline, slot.auto_bypass) = (offline, auto);
                        slot.oversample = slot.oversample.max(next).min(Oversampling::X16);
                        if !slot.is_container() {
                            slot.id = chain.next;
                            chain.next += 1;
                        }
                        slot.inputs = heard.clone();
                        last = Some(out.len());
                        let id = slot.id;
                        out.push(slot);
                        vec![Link::new(id)]
                    }
                    None if parallel => Vec::new(),
                    None => heard.clone(),
                };
                for l in plays {
                    hear(&mut sum, l, at.width);
                }
                (bypass, parallel, offline, auto) = (false, false, false, false);
                next = Oversampling::Off;
            }
        }
    }
    let plain = out.iter().enumerate().all(|(k, s)| matches!(s.inputs[..], [Link { from, chans: None, .. }] if from == if k == 0 { INPUT } else { out[k - 1].id }));
    if plain {
        out.iter_mut().for_each(|s| s.inputs.clear());
    }
    own
}

/// A container: its effects in a chain of their own, its channel count, and its pins. Its
/// input pins (`IN_PINS`) take the channels it hears into its own, counted from 1 as the
/// track's are, and its output pins (`OUT_PINS`) play its channels back to the track's, a
/// channel no output pin plays to passing it by.
fn container(x: &Chunk, chain: &mut Chain, at: Reach) -> FxSlot {
    let cfg: Vec<i64> = x.lines().find(|l| l.starts_with("CONTAINER_CFG")).map(|l| tokens(l).skip(1).filter_map(|t| t.parse().ok()).collect()).unwrap_or_default();
    let count = |i: usize| cfg.get(i).map_or(at.width, |&n| (n.max(0) as usize).min(at.width));
    let (channels, ins, outs) = (count(0), count(1), count(2));
    let id = chain.next;
    chain.next += 1;
    let mut inner = Vec::new();
    let os = chain_into(x, chain, &mut inner, Reach { depth: at.depth + 1, ..at });
    let mut slot = FxSlot::container(inner);
    slot.id = id;
    slot.name = renamed(x.arg(1)).unwrap_or("Container").to_string();
    slot.oversample = os;
    let pins = Pins { ins: text_pins(x.chunk("IN_PINS"), ins.min(channels)), outs: text_pins(x.chunk("OUT_PINS"), outs.min(channels)) };
    slot.pins = (pins != Pins::straight(channels, channels)).then_some(pins);
    if let Some(c) = slot.container.as_mut() {
        c.channels = if cfg.is_empty() { 0 } else { channels as u8 };
    }
    slot
}

/// A pin map REAPER keeps as text, as a container's `IN_PINS` and `OUT_PINS`: `pins` pins, pin
/// `i` on channel `i` unless a `PIN i` line lists its channels (counted from 0), none when it
/// lists none.
fn text_pins(c: Option<&Chunk>, pins: usize) -> ChanMap {
    let all = crate::chans::PIN_CHANNELS as i64;
    let mut m = ChanMap::straight(pins);
    if let Some(c) = c {
        each_line(c, |v| {
            if v[0] == "PIN"
                && let Some(i) = int(v, 1).filter(|i| (0..all).contains(i))
            {
                m.put(i as usize, (2..v.len()).filter_map(|k| int(v, k)).filter(|c| (0..all).contains(c)).fold(0, |m, c| m | (1 << c)));
            }
        });
    }
    m
}

/// A pin connector from REAPER's masks, each pin's channels as 128 bits, or none when each pin
/// is on its own channel, as with no pin connector.
fn pins_of(ins: &[u128], outs: &[u128]) -> Option<Pins> {
    let straight = |m: &[u128]| m.iter().enumerate().all(|(i, &b)| i < 128 && b == 1u128 << i);
    if straight(ins) && straight(outs) {
        return None;
    }
    let map = |m: &[u128]| {
        let mut d = Box::new([0u128; crate::chans::PIN_CHANNELS]);
        for (e, &b) in d.iter_mut().zip(m) {
            *e = b;
        }
        ChanMap::from_dense(&d)
    };
    Some(Pins { ins: map(ins), outs: map(outs) })
}

/// The 64 bit word `k` of a list starting at `at` in `data`.
fn word_at(data: &[u8], at: usize, k: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at + k * 8..at + k * 8 + 8)?.try_into().ok()?))
}

/// Pin masks at `at` in `data`: a count of 64 bit words, then each pin's channels. Also returns
/// where they end. While a pin reaches past channel 64, REAPER 7.86 writes each pin's first 64
/// channels, then each pin's next 64, padded with nothing to 12 words, then a word holding 2
/// (words a pin) and the count of pins, and three it leaves as they were in memory.
fn masks(data: &[u8], at: usize) -> Option<(Vec<u128>, usize)> {
    let n = u32_at(data, at)? as usize;
    let (first, end) = (at + 4, at + 4 + n * 8);
    let wide = n.checked_sub(4).and_then(|k| Some((k, word_at(data, first, k)?))).and_then(|(k, w)| {
        let pins = (w >> 32) as usize;
        (w as u32 == 2 && pins > 0 && (pins * 2).max(12) == k).then_some(pins)
    });
    let list = match wide {
        Some(pins) => (0..pins.min(crate::chans::PIN_CHANNELS)).map(|p| Some(word_at(data, first, p)? as u128 | (word_at(data, first, pins + p)? as u128) << 64)).collect::<Option<Vec<u128>>>()?,
        None => (0..n.min(crate::chans::PIN_CHANNELS)).map(|k| word_at(data, first, k).map(u128::from)).collect::<Option<Vec<u128>>>()?,
    };
    data.get(..end)?;
    Some((list, end))
}

/// The pin maps at the head of REAPER's wrapping of a VST, VST3 or AU, after its id and magic
/// number: its input pins' masks, then its outputs'.
fn header_pins(data: &[u8]) -> Option<Pins> {
    let (ins, at) = masks(data, 8)?;
    let (outs, _) = masks(data, at)?;
    pins_of(&ins, &outs)
}

/// A JS effect's pin connector from its `JS_PINMAP`: a version, then for its inputs and for its
/// outputs a record's size, a version, the track's channels, the count of pins and their masks:
/// past 64 channels, each pin's first 64, then each pin's next 64 (REAPER 7.86).
fn js_pins(data: &[u8]) -> Option<Pins> {
    let record = |at: usize| -> Option<(Vec<u128>, usize)> {
        let len = u32_at(data, at)? as usize;
        let wide = u32_at(data, at + 8)? > 64;
        let n = u32_at(data, at + 12)? as usize;
        let first = at + 16;
        let end = first + n * if wide { 16 } else { 8 };
        let list = (0..n.min(crate::chans::PIN_CHANNELS)).map(|p| Some(word_at(data, first, p)? as u128 | if wide { (word_at(data, first, n + p)? as u128) << 64 } else { 0 })).collect::<Option<Vec<u128>>>()?;
        (end == at + 4 + len).then_some((list, end))
    };
    let (ins, at) = record(4)?;
    let (outs, _) = record(at)?;
    pins_of(&ins, &outs)
}

/// A `PARMENV` envelope of a plugin as a lane. REAPER names the parameter by its place in the
/// plugin's list, with values from 0 to 1: for a VST2 plugin that's its id and its value, and
/// for the others the lane waits for the plugin to load to name them.
fn param_lane(c: &Chunk, slot: &FxSlot, pools: &AutoPools) -> Option<Lane> {
    slot.plugin.as_ref()?;
    let index: u32 = c.arg(0)?.split(':').next()?.parse().ok()?;
    lane(c, Scale::Plain, pools, Lane { normalized: slot.format != PluginFormat::Vst2, ..Lane::new(Target::Param { fx: slot.id, param: index }) })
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
    let wrapped = (format != PluginFormat::Clap).then(|| decode(c)).flatten();
    let mut params = Params::default();
    let mut put = |key: &str, bytes: &[u8]| {
        if !bytes.is_empty() {
            state.insert(key.to_string(), Blob::from_bytes(bytes));
        }
    };
    let id = match format {
        PluginFormat::Vst3 => {
            if let Some((body, _)) = wrapped.as_deref().and_then(|d| unwrap_vst(d, true)) {
                let (processor, controller) = split_vst3(body);
                put("processor", processor);
                put("controller", controller);
            }
            c.head.iter().skip(2).find_map(|a| a.split_once('{')).map(|(_, h)| h.trim_end_matches('}').to_ascii_uppercase()).unwrap_or_default()
        }
        PluginFormat::Vst2 => {
            match wrapped.as_deref().and_then(|d| unwrap_vst(d, true)) {
                Some((body, true)) => put("chunk", body),
                Some((body, false)) => params = vst2_params(body),
                None => {}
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
            if let Some((body, _)) = wrapped.as_deref().and_then(|d| unwrap_vst(d, false)) {
                put("class-info", body);
            }
            let code = |i: usize| c.arg(i).and_then(|n| n.parse::<i64>().ok()).filter(|&n| n > 0).map(|n| String::from_utf8_lossy(&(n as u32).to_be_bytes()).into_owned());
            match (code(3), code(4), code(5)) {
                (Some(kind), Some(sub), Some(maker)) => format!("{kind}:{sub}:{maker}"),
                _ => c.arg(1).unwrap_or_default().to_string(),
            }
        }
    };
    // Keep opaque payloads even if this version cannot interpret the wrapper.
    if state.is_empty() && params.is_empty() && let Some(bytes) = wrapped.as_deref().filter(|d| !d.is_empty()) {
        state.insert("reaper-raw".into(), Blob::from_bytes(bytes));
    }
    let mut r = PluginRef::new(id, vendor, None);
    r.instrument = instrument;
    r.state = state;
    r.params = params;
    let pins = match format {
        PluginFormat::Clap => clap_pins(c),
        _ => wrapped.as_deref().and_then(header_pins),
    };
    let shown = match format {
        PluginFormat::Vst2 | PluginFormat::Vst3 => c.arg(3),
        _ => c.arg(2),
    };
    let mut slot = FxSlot { pins, ..FxSlot::plugin(renamed(shown).unwrap_or(name), format, r) };
    slot.preset = preset(c);
    Some(slot)
}

/// The name an effect was given in REAPER, when it has one. One that reads like a plugin's
/// own, "VST: Name (Vendor)", is cut to the name.
fn renamed(shown: Option<&str>) -> Option<&str> {
    let s = shown?.trim();
    let s = s.split_once(": ").filter(|(k, _)| ["VST", "VSTi", "VST3", "VST3i", "CLAP", "CLAPi", "AU", "AUi", "JS"].contains(k)).map_or(s, |(_, n)| name_vendor(n).0);
    (!s.is_empty()).then_some(s)
}

/// The preset an effect was last set from: its `PRESETNAME` line, unless it names none.
fn preset(c: &Chunk) -> String {
    c.lines().find_map(|l| l.strip_prefix("PRESETNAME ")).and_then(|l| tokens(l).next()).filter(|n| !n.is_empty() && *n != "-").unwrap_or("").to_string()
}

/// A CLAP plugin's pin connector. A CLAP's state has no wrapping to hold masks, so REAPER keeps
/// it as a container's, in `IN_PINS` and `OUT_PINS` chunks inside its own: a `PIN` line for each
/// pin moved off its own channel (counted from 0, any of the 128), none after it when the pin
/// plays nowhere, and a pin left unlisted on its own channel (checked against REAPER 7.86).
fn clap_pins(c: &Chunk) -> Option<Pins> {
    let (ins, outs) = (c.chunk("IN_PINS"), c.chunk("OUT_PINS"));
    let all = crate::chans::PIN_CHANNELS;
    let pins = Pins { ins: text_pins(ins, all), outs: text_pins(outs, all) };
    (pins != Pins::straight(all, all)).then_some(pins)
}

/// A JS effect, by its path under REAPER's Effects folder. The first line holds each slider's
/// value, `-` for numbers it has no slider for; base64 lines after it hold what `@serialize`
/// wrote, which REAPER 7.86 saves in a `JS_SER` chunk after this one instead. The slot is named
/// after the file.
fn js(c: &Chunk) -> Option<FxSlot> {
    let path = c.arg(0)?.replace('\\', "/");
    let sliders: String = c
        .lines()
        .next()
        .map(|l| tokens(l).take(64).enumerate().filter_map(|(i, v)| v.parse::<f64>().ok().map(|x| format!("slider{}={x}\n", i + 1))).collect())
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
    let name = renamed(c.arg(1)).map_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string(), str::to_string);
    let mut slot = FxSlot::plugin(name, PluginFormat::Js, r);
    slot.preset = preset(c);
    Some(slot)
}

/// The marker REAPER puts before a VST2 plugin's parameter values when it saves them in place
/// of a chunk.
pub(crate) const PARAM_MARKER: [u8; 8] = [0xEF, 0xBE, 0xAD, 0xDE, 0x0D, 0xF0, 0xAD, 0xDE];

/// A VST2 plugin's parameter values as REAPER saves them: the marker, then one value from 0 to
/// 1 per parameter in order. They're named by index, which the host matches to the plugin's ids.
fn vst2_params(body: &[u8]) -> Params {
    let Some(values) = body.strip_prefix(&PARAM_MARKER[..]) else { return Params::default() };
    Params(values.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).enumerate().filter(|(_, v)| v.is_finite()).map(|(k, v)| (format!("#{k}"), v as f64)).collect())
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

/// The plugin's own bytes inside REAPER's wrapping of a VST, VST3 or AU: an id and a magic
/// number (for an AU, 1001 and 0, so only a VST's is checked), the pin maps, the size, a flag,
/// then the bytes. True when the flag says they're its saved chunk; false when they're its
/// parameter values.
fn unwrap_vst(data: &[u8], vst: bool) -> Option<(&[u8], bool)> {
    let magic = u32_at(data, 4)?;
    if vst && magic != 0xFEED_5EEE && magic != 0xFEED_5EEF {
        return None;
    }
    let ins = u32_at(data, 8)? as usize;
    let at = 12usize.checked_add(ins.checked_mul(8)?)?;
    let outs = u32_at(data, at)? as usize;
    let at = at.checked_add(4)?.checked_add(outs.checked_mul(8)?)?;
    let size = u32_at(data, at)? as usize;
    let chunk = u32_at(data, at.checked_add(4)?)? != 0;
    let start = at.checked_add(12)?;
    let body = data.get(start..)?;
    Some((&body[..size.min(body.len())], chunk))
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
    Click(crate::click::ClickSource),
}

/// A MIDI source's notes and controllers in its own beats, how long it is in beats, and the
/// tempo it keeps when it ignores the project's.
struct Midi {
    notes: Vec<Note>,
    cc: Vec<Cc>,
    text: Vec<crate::midi_text::TextEvent>,
    len: f64,
    fixed: Option<crate::SourceTempo>,
    /// Its REAPER pool, as [`pool_key`] gives it.
    pool: Option<u64>,
    /// The channels it plays and the one it sends on, which pooled copies keep each their own.
    channel: crate::MidiChannel,
}

/// One take of an item, as REAPER keeps it.
struct TakeInfo {
    name: Option<String>,
    source: Option<(Src, f64)>,
    /// Where its section ends in its source, when the section plays backwards.
    reversed: Option<f64>,
    /// The stretch of its audio file it plays, when its source is a section of one.
    section: Option<crate::project::Section>,
    offset: f64,
    rate: f64,
    pitch: f64,
    /// Its pitch shift mode, or `None` for the project's.
    mode: Option<crate::StretchMode>,
    preserve: bool,
    gain: f64,
    pan: f64,
    channels: ChannelMode,
    stretch: Vec<StretchMarker>,
    selected: bool,
    color: Option<Rgb>,
    /// Its envelopes, by seconds from the item's start at its own rate.
    envelopes: Vec<(TakeEnv, Curve)>,
    fx: Vec<FxSlot>,
    fx_oversample: Oversampling,
    markers: Vec<crate::project::TakeMarker>,
}

impl TakeInfo {
    fn new(selected: bool) -> Self {
        TakeInfo { name: None, source: None, reversed: None, section: None, offset: 0.0, rate: 1.0, pitch: 0.0, preserve: true, mode: None, gain: 1.0, pan: 0.0, channels: ChannelMode::Normal, stretch: Vec::new(), selected, color: None, envelopes: Vec::new(), fx: Vec::new(), fx_oversample: Oversampling::Off, markers: Vec::new() }
    }
}

/// A take envelope chunk's kind and how its values read.
fn take_envelope(name: &str) -> Option<(TakeEnv, Scale)> {
    Some(match name {
        "VOLENV" => (TakeEnv::Volume, Scale::Gain),
        "PANENV" => (TakeEnv::Pan, Scale::Flip),
        "MUTEENV" => (TakeEnv::Mute, Scale::Unmute),
        "PITCHENV" => (TakeEnv::Pitch, Scale::Pitch),
        _ => return None,
    })
}

fn fade(v: &[&str]) -> (f64, FadeShape) {
    let auto = num(v, 3).unwrap_or(0.0);
    let len = if auto > 0.0 { auto } else { num(v, 2).unwrap_or(0.0) };
    // Modern chunks store the full shape (including the fractional variant)
    // first. The legacy shape field alone loses the distinction between 1 and 1.1.
    let direction = num(v, if auto > 0.0 { 7 } else { 6 }).unwrap_or(0.0)
        * if v[0] == "FADEOUT" { -1.0 } else { 1.0 };
    let shape = match (num(v, 1), direction) {
        (Some(1.1), 0.0) => FadeShape::ReaperPower,
        (Some(1.0), 0.0) if v.len() >= 8 => FadeShape::QuadraticOut,
        (Some(2.0), 1.0) => FadeShape::QuadraticIn,
        (Some(2.0), -1.0) => FadeShape::QuadraticOut,
        (Some(2.0), 0.0) => FadeShape::Linear,
        _ => match int(v, 4) {
            Some(0) => FadeShape::Linear,
            Some(2 | 4) => FadeShape::Slow,
            Some(3) => FadeShape::Fast,
            Some(5 | 6) => FadeShape::SCurve,
            _ => FadeShape::EqualPower,
        },
    };
    (len.max(0.0), shape)
}

/// Stretch markers: a place in the item, the source time there and, from REAPER 6, the slope
/// of the rate on to the next marker, `+` between.
fn stretch_markers(v: &[&str]) -> Vec<StretchMarker> {
    v.split(|t| *t == "+").filter_map(|g| Some(StretchMarker { pos: num(g, 0)?, source: num(g, 1)?, slope: num(g, 2).unwrap_or(0.0) })).collect()
}

/// An item and its takes. Takes without a source REAPER can play are left out, and so is an
/// item with none. The playing take's offset, rate and stretch markers become the item's.
fn item(c: &Chunk, cx: &Cx) -> Option<Item> {
    let mut takes = vec![TakeInfo::new(false)];
    let (mut position, mut length, mut looped, mut muted, mut gain) = (0.0, 0.0, false, false, 1.0);
    let mut exact_fades = false;
    let (mut fade_in, mut fade_out) = ((0.0, FadeShape::default()), (0.0, FadeShape::default()));
    let (mut color, mut timebase_of, mut ypos) = (None, None, None);
    let (mut locked, mut snap_offset, mut item_notes) = (false, 0.0, String::new());
    let mut group = 0;
    let mut buf = Vec::new();
    for n in &c.nodes {
        let Node::Line(line) = n else {
            if let (Node::Chunk(s), Some(t)) = (n, takes.last_mut()) {
                if s.name() == "SOURCE" {
                    t.source = source(s, cx);
                    t.section = section(s);
                    t.reversed = match t.section {
                        Some(sec) => reversed(s).then_some(sec.length),
                        None => t.source.as_ref().and_then(|(_, start)| reversed_end(s, *start)),
                    };
                } else if s.name() == "TAKEFX" {
                    let chain = fx_chain(s, 2, &cx.auto_pools);
                    (t.fx, t.fx_oversample) = (chain.slots, chain.oversample);
                } else if s.name() == "NOTES" {
                    item_notes = notes(s);
                } else if let Some((kind, scale)) = take_envelope(s.name())
                    && let Some((curve, false)) = take_curve(s, scale, &cx.auto_pools)
                {
                    t.envelopes.push((kind, curve));
                }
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
            Some("YPOS") => ypos = num(v, 1).zip(num(v, 2)),
            Some("GROUP") => group = int(v, 1).filter(|&g| g > 0).map_or(0, |g| g as u64),
            Some("FADEIN") => { exact_fades = true; fade_in = fade(v); }
            Some("FADEOUT") => { exact_fades = true; fade_out = fade(v); }
            Some("COLOR") => color = parse_color(v.get(1).copied(), cx.bgr),
            Some("BEAT") => timebase_of = timebase(num(v, 1)),
            Some("VOLPAN") => {
                gain = num(v, 1).unwrap_or(1.0);
                t.pan = num(v, 2).unwrap_or(0.0);
                t.gain = num(v, 3).unwrap_or(1.0);
            }
            Some("TAKEVOLPAN") => {
                t.pan = num(v, 1).unwrap_or(0.0);
                t.gain = num(v, 2).unwrap_or(1.0);
            }
            Some("NAME") => t.name = v.get(1).filter(|n| !n.is_empty()).map(|n| n.to_string()),
            Some("SOFFS") => t.offset = num(v, 1).unwrap_or(0.0),
            Some("PLAYRATE") => {
                t.rate = num(v, 1).filter(|r| *r > 0.0).unwrap_or(1.0).clamp(MIN_RATE, MAX_RATE);
                t.preserve = num(v, 2).is_none_or(|p| p != 0.0);
                t.pitch = num(v, 3).unwrap_or(0.0).clamp(-48.0, 48.0);
                t.mode = int(v, 4).and_then(crate::StretchMode::from_rpp);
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
            Some("TAKECOLOR") => t.color = parse_color(v.get(1).copied(), cx.bgr),
            Some("SM") => t.stretch.extend(stretch_markers(&v[1..])),
            Some("LOCK") => locked = int(v, 1).unwrap_or(0) & 1 != 0,
            Some("SNAPOFFS") => snap_offset = num(v, 1).unwrap_or(0.0).max(0.0),
            Some("TKM") => {
                if let Some(at) = num(v, 1) {
                    t.markers.push(crate::project::TakeMarker { at, name: v.get(2).map_or_else(String::new, |n| n.to_string()), color: parse_color(v.get(3).copied(), cx.bgr) });
                }
            }
            _ => {}
        }
    }
    takes.retain(|t| t.source.is_some());
    let active = takes.iter().position(|t| t.selected).unwrap_or(0);
    let a = takes.get(active)?;
    let midi = matches!(a.source, Some((Src::Midi(_), _)));
    let start = if a.reversed.is_some() || a.section.is_some() { 0.0 } else { a.source.as_ref().map_or(0.0, |s| s.1) };
    let rate = if midi { 1.0 } else { a.rate };
    let offset = (a.offset + start) / rate;
    let mut item = Item::audio("", position, length);
    item.offset = offset;
    item.gain_db = db(gain);
    item.exact_fades = exact_fades;
    (item.fade_in, item.fade_in_shape) = fade_in;
    (item.fade_out, item.fade_out_shape) = fade_out;
    item.muted = muted;
    item.locked = locked;
    item.snap_offset = snap_offset.min(length);
    item.notes = item_notes;
    item.group = group;
    item.color = color;
    item.timebase = timebase_of;
    item.channels = a.channels;
    item.lane = ypos.filter(|&(_, h)| h > 1e-6).map_or(0, |(top, h)| (top / h).round().clamp(0.0, crate::project::MAX_FIXED_LANES as f64 - 1.0) as u16);
    if let Some((Src::Midi(m), _)) = &a.source {
        item.midi_channel = m.channel;
    }
    let midi_length = a.source.as_ref().and_then(|(s, _)| match s {
        Src::Midi(m) => Some(m.len),
        _ => None,
    });
    if !midi {
        item.reversed = a.reversed;
        (item.rate, item.pitch, item.preserve_pitch) = (rate, a.pitch, a.preserve);
        item.stretch_mode = a.mode.unwrap_or(cx.pitch_mode);
        item.stretch = a.stretch.iter().map(|m| StretchMarker { pos: (a.offset + start + m.pos) / rate, source: m.source + start, slope: m.slope }).collect();
    }
    item.looped = looped;
    let origin = cx.tempo.qn_at(position - offset);
    let multiple = takes.len() > 1;
    item.takes = takes
        .into_iter()
        .filter_map(|t| {
            let (src, start) = t.source?;
            let source = match src {
                Src::File(path) if crate::project::is_image(&path) => Source::Image { path },
                Src::File(path) => Source::Audio { path, section: t.section },
                Src::Midi(m) => midi_source(m, position - (t.offset + start), origin, position - offset, &cx.tempo),
                Src::Click(c) => Source::Click(c),
            };
            let mut take = match source {
                Source::Audio { path, section } => Take { source: Source::Audio { path: path.clone(), section }, ..Take::audio(path) },
                Source::Image { path } => Take::image(path),
                Source::Click(c) => Take::click(c),
                s => Take { source: s, ..Take::midi(Vec::new()) },
            };
            if matches!(take.source, Source::Audio { .. } | Source::Click(_)) {
                let start = if t.reversed.is_some() || t.section.is_some() { 0.0 } else { start };
                let origin = (t.offset + start) / t.rate;
                if multiple {
                    take.playback = Some(Box::new(crate::project::TakePlayback {
                        origin, channels: t.channels, rate: t.rate, pitch: t.pitch, preserve: t.preserve,
                        mode: t.mode.unwrap_or(cx.pitch_mode), reversed: t.reversed,
                        stretch: t.stretch.iter().map(|m| StretchMarker { pos: origin + m.pos / t.rate, source: m.source + start, slope: m.slope }).collect(),
                    }));
                }
                for (kind, curve) in t.envelopes {
                    *kind.of_mut(&mut take) = Some(Curve { points: curve.points.into_iter().map(|p| Point { at: origin + p.at, ..p }).collect() });
                }
            }
            (take.fx, take.fx_oversample) = (t.fx, t.fx_oversample);
            take.markers = t.markers;
            take.color = t.color;
            (take.gain_db, take.balance, take.polarity) = (db(t.gain.abs()), t.pan.clamp(-1.0, 1.0) as f32, t.gain < 0.0);
            Some(match t.name {
                Some(name) => Take { name, ..take },
                None => take,
            })
        })
        .collect();
    item.active_take = active.min(item.takes.len().saturating_sub(1));
    if midi && item.midi_length().is_none() {
        item.set_midi_length(midi_length.unwrap_or(0.0));
    }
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
        "MIDI" | "MIDIPOOL" => Some((Src::Midi(midi(c, cx)?), 0.0)),
        "CLICK" => Some((Src::Click(click(c, cx)), 0.0)),
        "EMPTY" | "LTC" | "VIDEOEFFECT" => None,
        kind => {
            let file = file_of(c, cx)?;
            if kind == "RPP_PROJECT" {
                let mut proxy = file.into_os_string();
                proxy.push(PROXY_SUFFIX);
                return Some((Src::File(proxy.into()), 0.0));
            }
            Some((Src::File(file), 0.0))
        }
    }
}

/// A click source's settings, from REAPER's `<SOURCE CLICK`: `AUTO` follows the project (1),
/// its tempo with an own pattern (2) or nothing (0), then preserve pitch; `VOL` is sound A's
/// gain then B, C and D's; `FREQ` A and B's pitches then the tone's shape; `SAMPLES` A to D,
/// with `SPLIGNORE` saying A and B play their tones anyway and `SPLDEF` giving C and D's pitch,
/// sample and the same flag; `PATTERNSTR` the pattern, or `PATTERN` two bits a beat.
fn click(c: &Chunk, cx: &Cx) -> crate::click::ClickSource {
    use crate::click::{ClickFollow, ClickShape, ClickSource, ClickSpeed};
    let mut s = ClickSource::default();
    let (mut vol, mut others) = (0.5, 0.25);
    let (mut samples, mut ignore) = ([None, None, None, None], [false; 4]);
    let mut bits = None;
    let mut text = None;
    let sample = |v: &[&str], i: usize| v.get(i).filter(|p| !p.is_empty()).map(|p| media_path(p, cx));
    each_line(c, |v| match v[0] {
        "AUTO" => {
            s.follow = match int(v, 1) {
                Some(0) => ClickFollow::Own,
                Some(2) => ClickFollow::Tempo,
                _ => ClickFollow::Project,
            };
            s.preserve_pitch = flag(v, 2);
        }
        "BPM" => s.bpm = num(v, 1).unwrap_or(120.0),
        "BPI" => (s.num, s.den) = (int(v, 1).unwrap_or(4).max(1) as u32, int(v, 2).unwrap_or(4).max(1) as u32),
        "VOL" => (vol, others) = (num(v, 1).unwrap_or(vol), num(v, 2).unwrap_or(others)),
        "BEATLEN" => s.length_ms = num(v, 1).unwrap_or(4.0) as f32,
        "FREQ" => {
            for (k, sound) in s.sounds.iter_mut().take(2).enumerate() {
                sound.pitch_hz = num(v, k + 1).unwrap_or(sound.pitch_hz as f64) as f32;
            }
            s.shape = match int(v, 3) {
                Some(3) => ClickShape::Triangle,
                Some(4) => ClickShape::Square,
                Some(5) => ClickShape::SineSquare,
                _ => ClickShape::Sine,
            };
        }
        "SAMPLES" => {
            for (k, at) in samples.iter_mut().enumerate() {
                *at = sample(v, k + 1);
            }
        }
        "SPLIGNORE" => (ignore[0], ignore[1]) = (flag(v, 1), flag(v, 2)),
        "SPLDEF" => {
            if let Some(k) = int(v, 1).filter(|k| (2..4).contains(k)).map(|k| k as usize) {
                s.sounds[k].pitch_hz = num(v, 2).unwrap_or(s.sounds[k].pitch_hz as f64) as f32;
                if let Some(p) = sample(v, 3) {
                    samples[k] = Some(p);
                }
                ignore[k] = flag(v, 4);
            }
        }
        "PATTERN" => bits = int(v, 2),
        "PATTERNSTR" => text = v.get(1).map(|t| t.to_string()),
        "MULT" => s.speed = ClickSpeed::from_mult(int(v, 1).unwrap_or(1)),
        _ => {}
    });
    for (k, p) in samples.into_iter().enumerate() {
        s.sounds[k].sample = p.filter(|_| !ignore[k]);
    }
    s.volume_db = db(vol);
    s.others_db = db(others) - s.volume_db;
    if let Some(p) = text.map(|t| crate::click::ClickPattern::new(&t)).or_else(|| click_pattern(None, bits, s.num)) {
        s.pattern = p.as_str().to_string();
    }
    s.clamped()
}

/// The stretch of a file a section source plays, nested sections adding up, unless it wraps
/// MIDI or has no length (a whole file reversed).
fn section(c: &Chunk) -> Option<crate::project::Section> {
    if c.arg(0)? != "SECTION" {
        return None;
    }
    let (mut start, mut length, mut fade) = (0.0, 0.0, 0.0);
    each_line(c, |v| match v[0] {
        "STARTPOS" => start = num(v, 1).unwrap_or(0.0),
        "LENGTH" => length = num(v, 1).unwrap_or(0.0),
        "OVERLAP" => fade = num(v, 1).unwrap_or(0.0).max(0.0),
        _ => {}
    });
    let inner = c.chunk("SOURCE")?;
    if matches!(inner.arg(0), Some("MIDI" | "MIDIPOOL" | "CLICK" | "EMPTY")) {
        return None;
    }
    if let Some(deeper) = section(inner) {
        start += deeper.start;
        length = if length > 0.0 { length.min(deeper.length) } else { deeper.length };
    }
    (length > 1e-9).then_some(crate::project::Section { start: start.max(0.0), length, fade: fade.min(length) })
}

/// Whether a section plays backwards: its `MODE` has 2 set.
fn reversed(c: &Chunk) -> bool {
    let mut mode = 0;
    each_line(c, |v| {
        if v[0] == "MODE" {
            mode = int(v, 1).unwrap_or(0);
        }
    });
    mode & 2 != 0
}

/// Where a section that plays backwards ends in its source (its `MODE` has 2 set), given how
/// far in it starts. A reversed section without a length is the whole file reversed.
fn reversed_end(c: &Chunk, start: f64) -> Option<f64> {
    if c.arg(0)? != "SECTION" {
        return None;
    }
    let (mut mode, mut length) = (0, 0.0);
    each_line(c, |v| match v[0] {
        "MODE" => mode = int(v, 1).unwrap_or(0),
        "LENGTH" => length = num(v, 1).unwrap_or(0.0),
        _ => {}
    });
    (mode & 2 != 0).then_some(if length > 0.0 { start + length } else { WHOLE_FILE })
}

/// A reversal point past the end of any file, so the whole of it plays backwards.
const WHOLE_FILE: f64 = 1e9;

/// The media file a source's `FILE` line names.
fn file_of(c: &Chunk, cx: &Cx) -> Option<PathBuf> {
    let mut file = None;
    each_line(c, |v| {
        if v[0] == "FILE" && file.is_none() {
            file = v.get(1).map(|f| media_path(f, cx));
        }
    });
    file
}

/// The folder and name of a render file with an extension, with either separator, as the
/// project may come from another system.
fn split_render_file(file: &str) -> Option<(&str, &str)> {
    let at = file.rfind(['/', '\\'])?;
    let (stem, _) = file[at + 1..].rsplit_once('.').filter(|(stem, _)| !stem.is_empty())?;
    let folder = &file[..at];
    let root = folder.is_empty() || folder.ends_with(':');
    Some((if root { &file[..=at] } else { folder }, stem))
}

/// A media path: absolute, or from the project's folder. One that's gone is looked for by
/// name in the project's folder and those inside it, as REAPER looks in the folder.
fn media_path(file: &str, cx: &Cx) -> PathBuf {
    let path = crate::paths::absolute(Path::new(file), cx.dir);
    if path.exists() { path } else { cx.finder.find(&path).unwrap_or(path) }
}

/// The notes, controllers and text events of a MIDI source, in its own beats: those in the
/// Notes sounding, by channel and pitch: each one's start tick, velocity and mute.
type Held = HashMap<(u8, u8), VecDeque<(u64, u8, bool)>>;

/// project, or the MIDI file it reads, every track of it together.
fn midi(c: &Chunk, cx: &Cx) -> Option<Midi> {
    let pool = pool_id(c);
    let (mut filter, mut send) = (None, None);
    for line in c.lines().filter(|l| l.trim_start().starts_with(['F', 'O'])) {
        let v: Vec<&str> = tokens(line).collect();
        match v.first().copied() {
            Some("FILTER") => filter = int(&v, 1),
            Some("OUTCH") => send = int(&v, 1),
            _ => {}
        }
    }
    let channel = crate::MidiChannel::from_rpp(filter, send);
    let c = match pool.and_then(|id| cx.pools.get(id)) {
        Some(data) if !has_events(c) => *data,
        _ => c,
    };
    let mut per_qn = 960.0;
    let mut fixed = None;
    let mut tick = 0u64;
    let mut held: Held = HashMap::new();
    let mut file = None;
    let mut notes = Vec::new();
    let mut cc: Vec<Cc> = Vec::new();
    let mut text = Vec::new();
    let delta = |t: Option<&&str>| t.and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    let event = |t: &str, k: char| t.starts_with([k, k.to_ascii_lowercase()]) && t[1..].chars().all(|c| c == 'm' || c == 'M');
    let mut buf = Vec::new();
    let mut shaped = false;
    for n in &c.nodes {
        let line = match n {
            Node::Line(l) => l,
            Node::Chunk(x) => {
                shaped = false;
                if event(x.name(), 'X') {
                    tick = tick.saturating_add(delta(x.head.get(1)));
                    if let Some(e) = decode(x).and_then(|b| meta_text(&b, tick as f64 / per_qn)) {
                        text.push(e);
                    }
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
            "IGNTEMPO" if flag(v, 1) => {
                fixed = num(v, 2).filter(|b| *b > 0.0).map(|bpm| crate::SourceTempo { bpm, num: int(v, 3).and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).unwrap_or(4), den: int(v, 4).and_then(|n| u32::try_from(n).ok()).filter(|n| n.is_power_of_two()).unwrap_or(4) })
            }
            "FILE" => file = v.get(1).map(|f| media_path(f, cx)),
            t if event(t, 'X') => {
                shaped = false;
                tick = tick.saturating_add(delta(v.get(1)));
            }
            t if event(t, 'E') => {
                tick = tick.saturating_add(delta(v.get(1)));
                let byte = |i: usize| v.get(i).and_then(|b| u8::from_str_radix(b, 16).ok()).unwrap_or(0);
                let [status, a, b] = [byte(2), byte(3), byte(4)];
                let muted = t.contains(['m', 'M']);
                let channel = status & 0x0F;
                let key = (channel, a & 0x7F);
                match status & 0xF0 {
                    0x90 if b > 0 => held.entry(key).or_default().push_back((tick, b & 0x7F, muted)),
                    0x80 | 0x90 => {
                        if let Some((on, velocity, muted)) = held.get_mut(&key).and_then(VecDeque::pop_front) {
                            notes.push(Note { start: on as f64 / per_qn, length: (tick - on) as f64 / per_qn, pitch: key.1, velocity, id: 0, muted, channel });
                        }
                    }
                    _ if muted => {}
                    0xB0 if a < 120 => cc.extend(Cc::from_message(tick as f64 / per_qn, [status, a, b])),
                    0xE0 => cc.extend(Cc::from_message(tick as f64 / per_qn, [status, a, b])),
                    _ => {}
                }
                shaped = !muted && (status & 0xF0 == 0xB0 && a < 120 || status & 0xF0 == 0xE0);
            }
            "ENV" if shaped => {
                if let Some(last) = cc.last_mut() {
                    *last = cc_shape(*last, int(v, 1), num(v, 2));
                }
            }
            _ => {}
        }
    }
    if let Some(path) = file {
        return midi_file(&path, fixed).map(|m| Midi { channel, ..m });
    }
    for ((channel, pitch), queue) in held {
        for (on, velocity, muted) in queue {
            notes.push(Note { start: on as f64 / per_qn, length: (tick - on) as f64 / per_qn, pitch, velocity, id: 0, muted, channel });
        }
    }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    crate::midi_text::sort(&mut text);
    Some(Midi { notes, cc, text, len: tick as f64 / per_qn, fixed, pool: pool.map(pool_key), channel })
}

/// A controller with the shape REAPER saved on the `ENV` line after it: 0 square, 1 linear,
/// 2 slow start and end, 3 fast start, 4 fast end, 5 bezier with its tension.
fn cc_shape(c: Cc, shape: Option<i64>, tension: Option<f64>) -> Cc {
    use crate::curve::Shape as S;
    let tension = tension.unwrap_or(0.0).clamp(-1.0, 1.0) as f32;
    let shape = match shape {
        Some(1) => S::Linear,
        Some(2) => S::Slow,
        Some(3) => S::FastStart,
        Some(4) => S::FastEnd,
        Some(5) => S::Bezier,
        _ => S::Square,
    };
    Cc { shape, tension: if shape == S::Bezier { tension } else { 0.0 }, ..c }
}

/// A text event from a long event's bytes: a meta event's type and text after `FF`.
fn meta_text(bytes: &[u8], beat: f64) -> Option<crate::midi_text::TextEvent> {
    let [0xFF, kind, rest @ ..] = bytes else { return None };
    let kind = crate::midi_text::TextKind::from_meta(*kind)?;
    Some(crate::midi_text::TextEvent::new(beat, kind, String::from_utf8_lossy(rest).trim_end_matches('\0').to_string()))
}

/// A pool id as a number, to know which takes share it until they're given a pool of ours.
fn pool_key(id: &str) -> u64 {
    let mut h = crate::stretch::Fnv::default();
    h.bytes(id.as_bytes());
    h.0
}

/// A MIDI file's notes, controllers and text, every track's together, in beats from its start.
fn midi_file(path: &Path, fixed: Option<crate::SourceTempo>) -> Option<Midi> {
    let bytes = std::fs::read(path).ok()?;
    let smf = crate::smf::read(&bytes, "").ok()?;
    let mut notes = Vec::new();
    let mut cc = Vec::new();
    let mut text = Vec::new();
    for part in smf.parts {
        notes.extend(part.notes);
        cc.extend(part.cc);
        text.extend(part.text);
    }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    cc.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    crate::midi_text::sort(&mut text);
    Some(Midi { notes, cc, text, len: smf.length, fixed, pool: None, channel: crate::MidiChannel::ALL })
}

/// A MIDI source placed in its item: its beats from `origin_secs`, where REAPER starts it,
/// moved to beats from `origin`, where the item's offset starts it here (at `start_secs`). It
/// keeps its length, which a looped item repeats, and a source with its own tempo keeps it.
fn midi_source(m: Midi, origin_secs: f64, origin: f64, start_secs: f64, tempo: &TempoMap) -> Source {
    let from = tempo.qn_at(origin_secs);
    let at = |beat: f64| match m.fixed {
        Some(t) => beat + (origin_secs - start_secs) * t.bpm / 60.0,
        None => from + beat - origin,
    };
    let notes = m.notes.iter().map(|n| {
        let start = at(n.start);
        Note { start, length: (at(n.start + n.length) - start).max(0.0), ..*n }
    });
    let cc = m.cc.iter().map(|c| Cc { beat: at(c.beat), ..*c });
    let text = m.text.iter().map(|e| crate::midi_text::TextEvent { beat: at(e.beat), ..e.clone() });
    Source::Midi { notes: notes.collect(), cc: cc.collect(), pool: m.pool, expression: Vec::new(), text: text.collect(), tempo: m.fixed, length: m.len.max(0.0) }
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

    /// REAPER 7.86 saved this: a take pitch envelope whose automation item has points at -12,
    /// 0, 3 and 12 semitones, stored over its ±3 semitone range.
        #[test]
    fn a_take_pitch_envelopes_automation_item_plays_into_its_line() {
        let p = project(
            "<POOLEDENV
              ID 3
              NAME \"\"
              SRCLEN 4
              LFO 0 0 0 0 0
              PPT 0 0 0 0 0
              PPT 1 0.5 0 0 0
              PPT 2 1 0 0 0
              PPT 3 0.8333333333 0 0 0
            >
            <TRACK
              <ITEM
                POSITION 0
                LENGTH 8
                <SOURCE WAVE
                  FILE \"a.wav\"
                >
                <PITCHENV
                  EGUID {00000000-0000-0000-0000-000000000001}
                  ACT 1 -1
                  VIS 1 1 1
                  LANEHEIGHT 0 0
                  ARM 0
                  DEFSHAPE 0 -1 -1
                  PT 0 0 0
                  POOLEDENVINST 3 1 2 0 1 1 0.5 1 1 0 0 3 0 0 0.012 0 1
                >
              >
            >",
        );
        let pitch = p.tracks[0].items[0].takes[0].pitch.as_ref().expect("a pitch envelope");
        let at = |secs: f64| pitch.value_at(secs).unwrap();
        assert!((at(1.0) + 3.0).abs() < 1e-6, "the item's first point, -3 at its bottom: {}", at(1.0));
        assert!(at(1.5).abs() < 1e-6 && (at(2.0) - 3.0).abs() < 1e-6, "0 and +3");
        assert!((at(2.5) - 2.0).abs() < 1e-6, "0.8333 is 2 semitones");
        assert!(at(0.5).abs() < 1e-6 && at(3.5).abs() < 1e-6, "the line either side");
    }

    /// A JS effect's chain as REAPER 7.86 saved it, its `@serialize` writing numbers and
    /// strings into a `JS_SER` chunk after the effect's own (its `WAK` set to show the TCP
    /// embed here, to check what follows the state still reaches the effect).

    #[test]
    fn js_state_comes_from_reapers_js_ser_chunk() {
        let p = project(
            "<TRACK
              FX 1
              <FXCHAIN
                SHOW 0
                LASTSEL 0
                DOCKED 0
                BYPASS 0 0 0
                <JS t/serstr \"\"
                  0.5 - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
                >
                <JS_SER
                  AACgPwUAAABIZWxsbwAAAAAAYEAAAAAABwAAAGEgYixjImQAAADgQA==
                >
                MULTIFXLINK 0
                FLOATPOS 0 0 0 0
                FXID {943C81EF-641A-4E3A-BD52-2A1E19EBC029}
                WAK 0 1
                BYPASS 0 0 0
                <JS utility/volume \"\"
                  -6 - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
                >
              >
            >",
        );
        let fx = &p.tracks[0].fx;
        assert_eq!(fx.len(), 2, "the state is no effect of its own");
        let r = fx[0].plugin.as_ref().unwrap();
        let want: &[u8] = b"\x00\x00\xa0?\x05\x00\x00\x00Hello\x00\x00\x00\x00\x00`@\x00\x00\x00\x00\x07\x00\x00\x00a b,c\x22d\x00\x00\x00\xe0@";
        assert_eq!(r.state["serialize"].as_bytes(), want);
        assert!(fx[0].embed_tcp);
        assert_eq!((fx[0].id, fx[1].id), (1, 2));
        assert!(fx.iter().all(|s| s.inputs.is_empty()), "the two still play one after the other");
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// REAPER's wrapping of a VST's bytes, as `magic` says, with two inputs and two outputs:
    /// its chunk, or with `chunk` false, its parameter values.
    fn wrapped(id: u32, magic: u32, chunk: bool, body: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        for w in [id, magic, 2] {
            b.extend(w.to_le_bytes());
        }
        b.extend([1u64, 2].map(u64::to_le_bytes).concat());
        b.extend(2u32.to_le_bytes());
        b.extend([1u64, 2].map(u64::to_le_bytes).concat());
        for w in [body.len() as u32, chunk as u32, 0x0010_0000] {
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
        assert_eq!(t.signatures, [Signature { at: 4.0, num: 3, den: 4, pattern: None }]);
    }

    #[test]
    fn a_time_signature_allowing_a_partial_measure_starts_a_bar_where_it_lands() {
        let p = project(
            "TEMPO 120 4 4
            <TEMPOENVEX
              PT 0 120 1 262148 0 1
              PT 3.25 120 1 262147 0 5
              PT 6 120 1 262148 0 1
              PT 7.1 120 1 262148 0 1
            >",
        );
        let t = &p.tempo;
        assert!(close(t.signatures[0].at, 6.5), "half a beat into bar 2 cuts it short");
        assert_eq!((t.signatures[0].num, t.signatures[0].den), (3, 4));
        assert!(close(t.qn_at_bar(2.0), 6.5));
        assert!(close(t.signatures[1].at, 12.5), "without the flag a change sits on the nearest bar");
        assert_eq!(t.signatures.len(), 2, "a change to the signature already playing on a bar line is no change");
    }

    #[test]
    fn a_real_partial_measure_comes_in_mid_bar() {
        // Keyan.rpp (REAPER 6.04): 7/8 at 107 from 152.18 s, in bar 96 of 4/4 at 150.
        let p = project(
            "TEMPO 107 4 4
            <TEMPOENVEX
              ACT 1 -1
              VIS 1 0 1
              LANEHEIGHT 0 0
              ARM 0
              DEFSHAPE 1 -1 -1
              PT 0.000000000000 150.0000000000 1 262148 0 1
              PT 152.178393591687 107.0000000000 1 524295 0 5
            >",
        );
        let t = &p.tempo;
        let qn = 152.178393591687 * 150.0 / 60.0;
        assert_eq!(t.signatures.len(), 1);
        assert!(close(t.signatures[0].at, qn));
        assert!(close(t.bar_qn(95.0), qn - 380.0), "bar 96 is cut short");
        assert!(close(t.bar_at_qn(qn), 96.0));
        assert_eq!(t.signature(96.0), (7, 8));
        assert!(close(TempoMap::new(t.clone()).secs_at(t.qn_at_bar(97.0)), 152.178393591687 + 3.5 * 60.0 / 107.0));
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
              PEAKCOL 16842751
              BUSCOMP 2 1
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
        assert_eq!(p.tracks[1].color, Some(Rgb(0xFFFF00)));
        assert!(p.tracks[1].collapsed && p.tracks[1].mixer_collapsed);
        let saved = crate::file::to_string(&p).unwrap();
        let reopened = crate::file::from_str(&saved).unwrap();
        assert_eq!(reopened.tracks, p.tracks);
    }

    #[test]
    fn a_track_brings_its_mix_and_parse_color() {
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
        assert_eq!(t.color, Some(Rgb(0xFFFF00)), "Windows keeps blue first: 0x00FFFF is yellow");
        assert!((t.volume_db + 6.0206).abs() < 1e-3);
        assert_eq!(t.pan, -0.25);
        assert!(t.mute && !t.solo && t.solo_defeat && t.polarity && !t.parent_send);
        assert_eq!(t.channels, 6);
        assert_eq!(parse_color(Some("16842751"), false), Some(Rgb(0x00FFFF)));
        assert_eq!(parse_color(Some("16576"), true), None, "no flag, no color");
    }

    /// REAPER 7.86 saves a new track's PEAKCOL as 16576 with no flag, and keeps item and take
    /// colors apart, the take's drawn over the item's.
    #[test]
    fn default_colors_stay_default_and_takes_keep_their_own() {
        let p = project(
            "<TRACK
              PEAKCOL 16576
              <ITEM
                POSITION 0
                LENGTH 1
                COLOR 16777471 B
                <SOURCE WAVE
                  FILE \"a.wav\"
                >
                TAKE SEL
                TAKECOLOR 16842496 B
                <SOURCE WAVE
                  FILE \"b.wav\"
                >
              >
            >",
        );
        let t = &p.tracks[0];
        assert_eq!(t.color, None);
        let i = &t.items[0];
        assert_eq!(i.color, Some(Rgb(0xFF0000)));
        assert_eq!((i.takes[0].color, i.takes[1].color), (None, Some(Rgb(0x00FF00))));
        assert_eq!(i.shown_color(t.color), Some(Rgb(0x00FF00)), "the playing take's color shows");
    }

    #[test]
    fn hiron_fades_match_reaper_float_renders_at_quarter_half_and_three_quarters() {
        for (line, expected) in [
            ("FADEIN 1.1 0 0.017799 1 1 0 0", [0.384688, 0.709762, 0.924926]),
            ("FADEOUT 1 0.011383 0 1 0 0 0", [0.4375, 0.75, 0.9375]),
            ("FADEIN 2 0.028337 0 2 0 1 1", [0.0625, 0.25, 0.5625]),
            ("FADEOUT 2 3.695382 0 2 0 -1 -1", [0.0625, 0.25, 0.5625]),
        ] {
            let (_, shape) = fade(&line.split_whitespace().collect::<Vec<_>>());
            for (x, gain) in [0.25, 0.5, 0.75].into_iter().zip(expected) {
                assert!((shape.gain(x) - gain).abs() < 1e-6, "{line} at {x}");
            }
        }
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
        assert!(close(i.offset, 0.25), "into the section, at the item's rate");
        assert_eq!(i.section().map(|s| (s.start, s.length)), Some((0.25, 3.0)));
        assert_eq!((i.rate, i.pitch, i.preserve_pitch), (2.0, 3.0, false));
        assert_eq!((i.fade_in, i.fade_in_shape), (0.1, FadeShape::Linear));
        assert_eq!((i.fade_out, i.fade_out_shape), (0.2, FadeShape::SCurve));
        assert!(i.muted);
        assert!((i.gain_db + 6.0206).abs() < 1e-3);
        assert_eq!(i.takes.len(), 2, "the empty take is left out");
        assert!((i.takes[1].gain_db + 6.0206).abs() < 1e-3, "the take keeps its own volume");
        assert_eq!((i.takes[0].gain_db, i.takes[0].balance, i.takes[0].polarity), (0.0, 0.0, false));
        assert_eq!(i.active_take, 1);
        assert_eq!(i.takes[0].name, "first");
        assert_eq!(i.takes[1].name, "kick");
        let kick = if cfg!(windows) { Path::new("proj").join("Audio\\kick.wav") } else { Path::new("proj").join("Audio/kick.wav") };
        assert_eq!(i.audio_path(), Some(kick.as_path()));
        assert_eq!(i.stretch.len(), 2);
        assert!(close(i.stretch[0].pos, 0.25) && close(i.stretch[0].source, 1.0));
        assert!(close(i.stretch[1].pos, 0.75) && close(i.stretch[1].source, 2.5));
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
        assert_eq!(notes.len(), 3);
        assert_eq!((notes[0].start, notes[0].length, notes[0].pitch, notes[0].velocity, notes[0].muted), (0.0, 0.5, 60, 100, false));
        assert_eq!((notes[1].start, notes[1].length, notes[1].pitch, notes[1].muted), (0.5, 0.25, 48, true), "a muted note is kept, muted");
        assert_eq!((notes[2].start, notes[2].length, notes[2].pitch, notes[2].velocity, notes[2].muted), (1.0, 1.0, 64, 80, false));
        assert_eq!(i.cc(), [Cc::new(2.0, 7, 100), Cc::new(2.0, Cc::PITCH_BEND, 80)]);
        assert!(close(i.note_secs(&p.tempo, 1.0), 2.5));
    }

    #[test]
    fn midi_text_shapes_channels_and_its_own_tempo_come_in() {
        let p = project(
            "TEMPO 120 4 4
            <TRACK
              <MIDINOTENAMES
                -1 36 Kick 0 36
                9 38 \"Snare 10\" 0 38
                0 1 - 0 1
                -1 202 Cutoff 0 202
              >
              CUSTOM_NOTE_ORDER 36 38 42 38 200
              <ITEM
                POSITION 0
                LENGTH 4
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  IGNTEMPO 1 60 3 8
                  E 0 92 3c 64 -12
                  <X 0 0 0 0 5 Hel
                    /wVIZWw=
                  >
                  E 960 82 3c 00
                  E 0 b2 4a 00
                  ENV 5 0.5 0
                  E 960 b2 4a 7f
                  E 0 b0 7b 00
                >
              >
            >",
        );
        let t = &p.tracks[0];
        use crate::note_names::NoteName;
        assert_eq!(t.note_names, [NoteName::note(None, 36, "Kick"), NoteName::cc(None, 74, "Cutoff"), NoteName::note(Some(9), 38, "Snare 10")]);
        assert_eq!(t.note_order, [36, 38, 42], "the custom note order, each note once");
        let i = &t.items[0];
        assert_eq!(i.source_tempo(), Some(crate::SourceTempo { bpm: 60.0, num: 3, den: 8 }), "a source with its own tempo keeps it");
        let n = i.notes().unwrap()[0];
        assert_eq!((n.start, n.length, n.channel), (0.0, 1.0, 2));
        assert!(close(i.note_secs(&p.tempo, 1.0), 1.0), "a beat lasts a second at the source's 60 BPM");
        let cc = i.cc();
        assert_eq!((cc[0].channel, cc[0].controller, cc[0].shape, cc[0].tension), (2, 74, crate::curve::Shape::Bezier, 0.5));
        assert_eq!(cc[1].shape, crate::curve::Shape::Square);
        assert_eq!(i.text(), [crate::midi_text::TextEvent::new(0.0, crate::midi_text::TextKind::Lyric, "Hel")]);
    }

    #[test]
    fn reapers_simple_windowed_pitch_modes_come_in_and_others_play_with_signalsmith() {
        use crate::StretchMode;
        let mode = |head: &str, playrate: &str| {
            let p = project(&format!("{head}\n<TRACK\n<ITEM\nPOSITION 0\nLENGTH 1\nPLAYRATE {playrate}\n<SOURCE WAVE\nFILE \"a.wav\"\n>\n>\n>"));
            p.tracks[0].items[0].stretch_mode
        };
        assert_eq!(mode("", "1 1 0 -1 0 0.0025"), StretchMode::Signalsmith);
        assert_eq!(mode("", "1 1 0 131072 0 0.0025"), StretchMode::Windowed { window_ms: 50.0, fade_ms: 25.0 }, "Simple windowed's first submode: 50 ms, 25 ms fades");
        assert_eq!(mode("", "1 1 0 131083 0 0.0025"), StretchMode::Windowed { window_ms: 100.0, fade_ms: 14.0 }, "submode 11: 100 ms, fades a seventh of it");
        assert_eq!(mode("", "1 1 0 131112 0 0.0025"), StretchMode::Windowed { window_ms: 5.0, fade_ms: 2.0 });
        assert_eq!(mode("DEFPITCHMODE 131092 0", "1 1 0 -1 0 0.0025"), StretchMode::Windowed { window_ms: 300.0, fade_ms: 150.0 }, "-1 takes the project's default");
        assert_eq!(mode("DEFPITCHMODE 131092 0", "1 1 0 589824 0 0.0025"), StretchMode::Signalsmith, "elastique and the rest play with Signalsmith");
    }

    #[test]
    fn a_midi_items_play_channels_and_send_channel_come_in() {
        let item = |lines: &str| {
            let p = project(&format!("<TRACK\n<ITEM\nPOSITION 0\nLENGTH 1\n<SOURCE MIDI\nHASDATA 1 960 QN\nE 0 92 3c 64\nE 960 82 3c 00\n{lines}\n>\n>\n>"));
            p.tracks[0].items[0].midi_channel
        };
        use crate::MidiChannel;
        assert_eq!(item(""), MidiChannel::ALL);
        assert_eq!(item("FILTER 32773"), MidiChannel { only: 0x8005, send: None }, "REAPER 7.86 saved channels 1, 3 and 16 as 32773");
        assert_eq!(item("OUTCH 5"), MidiChannel::force(4), "OUTCH counts from 1");
        let both = item("TRANSPOSE 3\nFILTER 2\nOUTCH 10");
        assert_eq!(both, MidiChannel { only: 2, send: Some(9) });
        assert_eq!((both.map(0), both.map(1)), (None, Some(9)), "channel 2 alone plays, on channel 10");
        assert_eq!(crate::project::channel_list(0x8005 | 0x38), "1,3-6,16");
        assert_eq!(crate::project::parse_channel_list("1, 3-6,16"), Some(0x803D));
        assert_eq!(crate::project::parse_channel_list("0"), None);
    }

    #[test]
    fn render_settings_place_and_the_region_matrix_come_in() {
        let p = project(
            "RENDER_FILE \"C:\\Renders\"
            RENDER_PATTERN \"$project - $region\"
            RENDER_FMT 0 2 48000
            RENDER_RANGE 3 0 0 8 1500
            RENDER_STEMS 1
            RENDER_DITHER 3
            RENDER_ADDTOPROJ 1
            RENDER_NORMALIZE 247297 0.125893 0.891251 0.5 1 0 0
            RENDER_1X 4 0
            RENDER_RESAMPLE 3 0 1
            RENDER_TRIM 0.0010000000 0.0100000000 0.250000 0.500000
            MASTER_TRACKID {M}
            <RENDER_CFG2
              ZXZhdxAAAQ==
            >
            <RENDER_METADATA
              TAG ID3:TIT2 \"Night drive\"
              TAG INFO:IART Someone
            >
            <RENDER_CFG
              bDNwbcAAAAAAAAAABQAAAP////8EAAAAwAAAAAAAAAA=
            >
            MARKER 1 0 Verse 5 0 1 R {A} 0
            <REGIONRENDER 1
              TRACK {T2} 1
              TRACK {M} 6
            >
            MARKER 1 8 \"\" 1
            MARKER 2 8 Chorus 1 0 1 R {B} 0
            MARKER 2 16 \"\" 1
            <TRACK {T1}
              TRACKID {T1}
              SEL 1
            >
            <TRACK {T2}
              TRACKID {T2}
              SEL 0
            >",
        );
        let o = p.opened.as_deref().unwrap();
        assert_eq!((o.render_folder.as_deref(), o.render_pattern.as_deref()), (Some(Path::new("C:\\Renders")), Some("$project - $region")));
        let r = o.render.as_ref().unwrap();
        use crate::render::{Bounds, Measure, RenderFormat};
        assert_eq!((r.bounds, r.tail, r.mix, r.stems.as_slice()), (Bounds::Regions, 1.5, true, &[p.tracks[0].id][..]), "master and stems of the selected tracks, with the tail regions get");
        assert_eq!((r.format, r.bitrate, r.rate, r.dither, r.add_to_project), (RenderFormat::Mp3, Some(192), Some(48000), true, true));
        let n = r.normalize.unwrap();
        assert_eq!((n.measure, n.target.round(), r.fade_in, r.fade_out), (Measure::Lufs, -18.0, 0.5, 1.0));
        assert_eq!((r.metadata.title.as_str(), r.metadata.artist.as_str()), ("Night drive", "Someone"));
        use crate::project::RenderTarget;
        assert_eq!(p.regions[0].matrix.render, [RenderTarget::Master, RenderTarget::Track(p.tracks[1].id)]);
        assert_eq!((p.regions[0].matrix.channels(RenderTarget::Master), p.regions[0].matrix.channels(RenderTarget::Track(p.tracks[1].id))), (Some(6), Some(1)), "the number after each track forces its channels");
        assert!(p.regions[1].matrix.render.is_empty());
        use crate::render::{RenderSpeed, Resample, Secondary};
        assert_eq!((r.speed, r.resample), (RenderSpeed::Idle1x, Resample::Sinc192));
        assert_eq!((r.trim_start.map(f32::round), r.trim_end.map(f32::round), r.pad_start, r.pad_end), (Some(-60.0), Some(-40.0), 0.25, 0.5));
        assert_eq!(r.secondary, Some(Secondary { format: RenderFormat::Wav16, bitrate: None }));
    }

    #[test]
    fn video_settings_come_in_as_reaper_7_86_saves_them() {
        use crate::render::RenderFormat;
        use crate::video::{ProjectVideo, VideoSpec};
        let video = |cfg: &str, config: &str| {
            let p = project(&format!("RENDER_FMT 0 2 48000\nVIDEO_CONFIG {config}\n<RENDER_CFG\n{cfg}\n>"));
            let r = p.opened.as_ref().and_then(|o| o.render.clone()).unwrap();
            (r.format, r.video, p.video)
        };
        let default = "UE1GRgAAAAACAAAAAAgAAAMAAACAAAAAgAcAADgEAAAAAPBBAQAAAF8AAAAAAA==";
        let dv = VideoSpec { codec: crate::video::VideoCodec::Dv, audio: Some(crate::video::VideoSound::Pcm16), ..VideoSpec::default() };
        assert_eq!(video(default, "0 0 65792"), (RenderFormat::Avi, dv, ProjectVideo::default()), "the FFmpeg defaults: AVI's DV with 16 bit PCM, 1920 x 1080 at 30, keeping the aspect ratio");
        let cfg = |container: u32, w: u32, h: u32, fps: f32, keep: u32| {
            let mut b = b"PMFF".to_vec();
            for v in [container, 4, 2048, 2, 128, w, h, fps.to_bits(), keep, 95] {
                b.extend(v.to_le_bytes());
            }
            b.extend([0, 0]);
            b64(&b)
        };
        let (format, v, _) = video(&cfg(4, 1280, 720, 25.0, 1), "0 0 65792");
        assert_eq!((format, v.width, v.height, v.fps, v.keep_aspect, v.kbps), (RenderFormat::Mkv, 1280, 720, 25.0, true, None), "MKV, and no kbps for its MJPEG");
        assert_eq!((v.codec, v.quality), (crate::video::VideoCodec::Mjpeg, Some(95)), "MKV's fifth codec at REAPER's quality");
        let (format, v, _) = video(&cfg(8, 640, 0, 29.97, 0), "0 0 65792");
        assert_eq!(v.codec, crate::video::VideoCodec::Mjpeg, "MOV's fifth codec");
        assert_eq!((format, v.width, v.height, v.fps, v.keep_aspect), (RenderFormat::Mov, 640, 0, 29.97, false), "MOV, stretching, a 0 height kept for the render to fill in");
        assert_eq!(v.size(), (640, 360));
        assert_eq!(video(&cfg(7, 320, 240, 60.0, 1), "0 0 65792").0, RenderFormat::Mp4);
        let codec = |container: u32, codec: u32| {
            let mut b = b"PMFF".to_vec();
            for v in [container, codec, 3000, 0, 128, 640, 360, 25f32.to_bits(), 1, 80] {
                b.extend(v.to_le_bytes());
            }
            b.extend([0, 0]);
            let (format, v, _) = video(&b64(&b), "0 0 65792");
            (format, v.codec, v.kbps, v.quality)
        };
        use crate::video::VideoCodec as C;
        assert_eq!(codec(6, 0), (RenderFormat::Webm, C::Vp8, Some(3000), None), "WebM's VP8, rendered by REAPER 7.86 from this, at its kbps");
        assert_eq!(codec(6, 1), (RenderFormat::Webm, C::Vp9, Some(3000), None));
        assert_eq!(codec(0, 4), (RenderFormat::Avi, C::Ffv1, None, None), "AVI's FFV1, as REAPER 7.86 renders it");
        assert_eq!(codec(0, 3), (RenderFormat::Avi, C::Mjpeg, None, Some(80)), "AVI's MJPEG");
        assert_eq!(codec(4, 2).1, C::Ffv1, "MKV's FFV1, as REAPER 7.86 renders it");
        assert_eq!(codec(7, 0), (RenderFormat::Mp4, C::H264, None, Some(80)), "MP4's H.264 at its quality");
        assert_eq!(codec(0, 0), (RenderFormat::Avi, C::Mpeg4, Some(3000), None), "AVI's XviD, as the MPEG-4 Part 2 it writes");
        assert_eq!(codec(1, 0), (RenderFormat::Mpg, C::Mpeg1, Some(3000), None), "MPEG-1");
        assert_eq!(codec(2, 0), (RenderFormat::Ts, C::Mpeg2, Some(3000), None), "MPEG-2 TS");
        assert_eq!(codec(5, 1), (RenderFormat::Flv, C::Flv1, Some(3000), None), "FLV's FLV1");
        assert_eq!(codec(6, 2), (RenderFormat::Webm, C::Av1, None, Some(80)), "WebM's AV1 at its quality");
        assert_eq!((codec(4, 3).1, codec(0, 2).1, codec(7, 3).1), (C::Huffyuv, C::Dv, C::Mpeg2), "MKV's Huffyuv, AVI's DV and MP4's MPEG-2");
        let sound = |container: u32, audio: u32, kbps: u32| {
            let mut b = b"PMFF".to_vec();
            for v in [container, 0, 3000, audio, kbps, 640, 360, 25f32.to_bits(), 1, 80] {
                b.extend(v.to_le_bytes());
            }
            b.extend([0, 0]);
            let v = video(&b64(&b), "0 0 65792").1;
            (v.audio, v.audio_kbps)
        };
        use crate::video::VideoSound as S;
        assert_eq!(sound(0, 2, 192), (Some(S::Ac3), Some(192)), "AVI's AC3 at its kbps");
        assert_eq!(sound(0, 4, 192), (Some(S::Pcm), None), "24 bit PCM has no kbps");
        assert_eq!(sound(1, 1, 256), (Some(S::Mp2), Some(256)), "MPEG-1's MP2");
        assert_eq!(sound(6, 1, 128), (Some(S::Opus), Some(128)), "WebM's Opus");
        assert_eq!(sound(7, 5, 128), (Some(S::None), None), "MP4 without sound");
        assert_eq!(sound(7, 9, 128), (None, None), "past the list");
        let mut gif = b" FIG".to_vec();
        gif.extend(320u32.to_le_bytes());
        gif.extend(180u32.to_le_bytes());
        gif.extend(12.5f32.to_le_bytes());
        gif.extend([0, 0]);
        let (format, v, _) = video(&b64(&gif), "0 0 65792");
        assert_eq!((format, v.width, v.height, v.fps, v.keep_aspect, v.codec), (RenderFormat::Gif, 320, 180, 12.5, false, C::Gif), "REAPER's own GIF format");
        assert_eq!((v.gif_low_bits, v.gif_transparency), (0, false));
        let gif = |flags: [u8; 2]| {
            let mut b = b" FIG".to_vec();
            b.extend(640u32.to_le_bytes());
            b.extend(360u32.to_le_bytes());
            b.extend(30f32.to_le_bytes());
            b.extend(flags);
            let v = video(&b64(&b), "0 0 65792").1;
            (v.keep_aspect, v.gif_low_bits, v.gif_transparency)
        };
        assert_eq!(gif([0, 0x0B]), (false, 5, true), "REAPER 7.86 saved transparency and 5 low bits as 0x0B");
        assert_eq!(gif([0, 0x0E]), (false, 7, false), "7 low bits without transparency");
        assert_eq!(gif([1, 0x02]), (true, 1, false), "preserving the aspect ratio, 1 low bit");
        let wmf = "IEZNVwAAAAAAAAAAAAgAAAAAAACAAAAAgAcAADgEAAAAAPBBAQAAAF8AAAAAAA==";
        let (format, v, _) = video(wmf, "0 0 65792");
        assert_eq!((format, v.kbps), (RenderFormat::Mp4, Some(2048)), "Windows Media encodes at its kbps");
        let (_, _, pv) = video(default, "800 600 69888");
        assert_eq!(pv, ProjectVideo { size: Some((800, 600)), letterbox: false, ..Default::default() });
        let (_, _, pv) = video(default, "1280 720 66816");
        assert_eq!((pv.size, pv.resize_output, pv.resize_sources), (Some((1280, 720)), true, false));
        assert!(!video(default, "0 0 65536").2.top_covers);
    }

    #[test]
    fn render_speed_comes_in_as_reaper_7_86_reads_it() {
        use crate::render::RenderSpeed::*;
        let table = [("0 0", Full), ("1 0", Limit1x), ("1 1", Limit1x), ("1 2", Limit2x), ("1 3", Limit2x), ("2 0", Online), ("3 0", IdleFull), ("3 2", IdleFull), ("4 0", Idle1x), ("4 2", Idle2x), ("5 0", Online), ("9 0", Online), ("1", Limit1x)];
        for (fields, want) in table {
            let p = project(&format!("RENDER_FMT 0 2 0
RENDER_1X {fields}"));
            assert_eq!(p.opened.as_deref().and_then(|o| o.render.as_ref()).map(|r| r.speed), Some(want), "RENDER_1X {fields}");
        }
    }

    #[test]
    fn the_frame_rate_comes_from_timemode() {
        use crate::{FrameRate, Pulldown};
        let table = [("TIMEMODE 1 5 -1 30 0 0 -1 0", FrameRate { base: 30, pulldown: Pulldown::None }), ("TIMEMODE 1 0 -1 24 2", FrameRate { base: 24, pulldown: Pulldown::NonDrop }), ("TIMEMODE 1 9 -1 30 1 0 -1", FrameRate { base: 30, pulldown: Pulldown::Drop }), ("TIMEMODE 1 9 -1 60 0 0 -1", FrameRate { base: 60, pulldown: Pulldown::None }), ("TIMEMODE 1 5", FrameRate::default())];
        for (line, want) in table {
            assert_eq!(project(line).frame_rate, want, "{line}");
        }
    }

    #[test]
    fn the_matrix_entire_project_row_comes_in() {
        let p = project(
            "MASTER_TRACKID {M}
            ENTPROJREGION 4 0
            <ENTPROJRENDER
              TRACK {T2} 1
              TRACK {X} 0
            >
            MARKER 1 2 One 1 0 1 R {A} 0
            MARKER 1 4 \"\" 1
            <TRACK {T1}
              TRACKID {T1}
            >
            <TRACK {T2}
              TRACKID {T2}
            >",
        );
        use crate::project::RenderTarget;
        let t2 = p.tracks[1].id;
        assert_eq!(p.whole_matrix.render, [RenderTarget::Master, RenderTarget::Track(t2)], "the master by its flag, a track by its GUID, and an unknown GUID dropped");
        assert_eq!(p.whole_matrix.channels(RenderTarget::Track(t2)), Some(1));
        assert!(p.regions[0].matrix.render.is_empty());
        let all = project("ENTPROJREGION 2 0
<TRACK {T1}
>
<TRACK {T2}
>");
        assert_eq!(all.whole_matrix.render, [RenderTarget::Track(all.tracks[0].id), RenderTarget::Track(all.tracks[1].id)], "flag 2 is every track");
        assert!(project("ENTPROJREGION 1 0").whole_matrix.render.is_empty(), "REAPER's default row renders nothing");
    }

    #[test]
    fn an_old_render_file_with_no_pattern_splits_into_folder_and_name() {
        let p = project("RENDER_FILE \"D:\\Mixes\\Song (Instrumental).mp3\"\nRENDER_PATTERN \"\"\nRENDER_FMT 0 2 0\nRENDER_RANGE 1 0 0 18 1000\nRENDER_STEMS 136");
        let o = p.opened.as_deref().unwrap();
        assert_eq!((o.render_folder.as_deref(), o.render_pattern.as_deref()), (Some(Path::new("D:\\Mixes")), Some("Song (Instrumental)")));
        let r = o.render.as_ref().unwrap();
        assert!(r.matrix && !r.mix && r.tail == 1.0 && r.stem_sound == crate::render::StemSound::ThroughMaster);
    }

    #[test]
    fn a_looped_midi_item_keeps_its_source_and_repeats_it_to_its_end() {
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
              <ITEM
                POSITION 4
                LENGTH 3
                LOOP 0
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  E 0 90 3c 64
                  E 960 80 3c 00
                  E 960 b0 7b 00
                >
              >
            >",
        );
        let (looped, plain) = (&p.tracks[0].items[0], &p.tracks[0].items[1]);
        assert!(looped.looped && !plain.looped);
        assert_eq!(looped.notes().unwrap().len(), 1, "the source is kept as it is, not flattened");
        assert_eq!((looped.midi_length(), plain.midi_length()), (Some(2.0), Some(2.0)));
        let starts: Vec<f64> = looped.played_notes(&p.tempo).iter().map(|n| n.start).collect();
        assert_eq!(starts, [0.0, 2.0, 4.0]);
        assert_eq!(plain.played_notes(&p.tempo).len(), 1);
    }

    #[test]
    fn a_looped_midi_items_offset_past_its_source_and_pooled_copies_keep_looping() {
        let p = project(
            "TEMPO 120 4 4
            <TRACK
              <ITEM
                POSITION 1
                LENGTH 2
                LOOP 1
                SOFFS 2.5
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  POOLEDEVTS {A}
                  E 0 90 3c 64
                  E 480 80 3c 00
                  E 1440 b0 7b 00
                >
              >
              <ITEM
                POSITION 4
                LENGTH 4
                LOOP 1
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  POOLEDEVTS {A}
                >
              >
            >",
        );
        let (a, b) = (&p.tracks[0].items[0], &p.tracks[0].items[1]);
        assert_eq!((a.midi_length(), b.midi_length()), (Some(2.0), Some(2.0)));
        assert!(a.pool().is_some() && a.pool() == b.pool());
        let starts = |i: &Item| i.played_notes(&p.tempo).iter().map(|n| p.tempo.secs_at(p.tempo.qn_at(i.position - i.offset) + n.start)).filter(|t| *t >= i.position - 1e-9 && *t < i.end()).collect::<Vec<_>>();
        assert_eq!(starts(a), [1.5, 2.5], "2.5 s in is a quarter of the way through its third pass");
        assert_eq!(starts(b), [4.0, 5.0, 6.0, 7.0]);
    }

    #[test]
    fn looped_sections_come_in_as_sections() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 0
                LENGTH 5
                LOOP 1
                SOFFS 0.25
                <SOURCE SECTION
                  LENGTH 1.5
                  STARTPOS 0.5
                  OVERLAP 0.02
                  <SOURCE WAVE
                    FILE \"a.wav\"
                  >
                >
              >
            >",
        );
        let i = &p.tracks[0].items[0];
        assert!(i.looped);
        assert_eq!(i.section(), Some(crate::project::Section { start: 0.5, length: 1.5, fade: 0.02 }));
        assert!(close(i.offset, 0.25), "the offset counts from the section's start");
        assert!(i.source_key().unwrap().to_string_lossy().ends_with("a.wav#sec-0.5-1.5-0.02"));
        assert_eq!(i.loop_points(&p.tempo, Some(1.5)), [1.25, 2.75, 4.25]);
    }

    #[test]
    fn disabled_track_and_master_chains_keep_individual_switches() {
        let slots = "BYPASS 1 0 0\n<JS utility/volume \"\"\n-3\n>\nBYPASS 0 0 0\n<JS utility/volume \"\"\n-6\n>";
        let p = project(&format!("MASTER_FX 0\n<MASTERFXLIST\n{slots}\n>\n<TRACK\nFX 0\n<FXCHAIN\n{slots}\n>\n>"));
        let mut q = crate::file::from_str(&crate::file::to_string(&p).unwrap()).unwrap();
        assert!(q.master.fx_bypass && q.tracks[0].fx_bypass);
        let before = q.clone();
        for owner in [None, Some(q.tracks[0].id)] {
            let undo = crate::Edit::ChainBypass { owner, bypass: false }.apply(&mut q).unwrap();
            let fx = q.chain_of(owner).unwrap();
            assert!(fx[0].bypass && !fx[1].bypass);
            assert!(matches!(crate::sync::diff(&before, &q).as_slice(), [crate::Edit::ChainBypass { bypass: false, .. }]));
            undo.apply(&mut q).unwrap();
            assert_eq!(q, before);
        }
    }

    #[test]
    fn plugins_come_in_by_id_with_their_state_and_bypass() {
        let mut vst3 = Vec::new();
        vst3.extend(3u32.to_le_bytes());
        vst3.extend(1u32.to_le_bytes());
        vst3.extend(b"abc");
        vst3.extend(2u64.to_le_bytes());
        vst3.extend(b"xy");
        let data = b64(&wrapped(756089518, 0xFEED_5EEE, true, &vst3));
        let (head, tail) = data.split_at(40);
        let chunk = b64(&wrapped(1400128611, 0xFEED_5EEE, true, b"WIDGET = Decapitator;"));
        let mut values = PARAM_MARKER.to_vec();
        for v in [0.25f32, 0.75] {
            values.extend(v.to_le_bytes());
        }
        values.extend(b"Default\0");
        let params = b64(&wrapped(1, 0xFEED_5EEF, false, &values));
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
                  -6 0.5 - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - 3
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
        assert_eq!(r.state["sliders"].as_bytes(), b"slider1=-6\nslider2=0.5\n", "the preset name after the 64 sliders is no slider");
        assert_eq!(r.state["serialize"].as_bytes(), 2.5f32.to_le_bytes());
        let r = fx[0].plugin.as_ref().unwrap();
        assert_eq!((fx[0].name.as_str(), fx[0].format, fx[0].bypass), ("Pro-Q 3", PluginFormat::Vst3, true));
        assert_eq!((r.id.as_str(), r.vendor.as_str(), r.instrument), ("72C4DB717A4D459AB97E51745D84B39D", "FabFilter", true));
        assert_eq!(r.state["processor"].as_bytes(), b"abc");
        assert_eq!(r.state["controller"].as_bytes(), b"xy");
        let r = fx[1].plugin.as_ref().unwrap();
        assert_eq!((fx[1].name.as_str(), fx[1].format, fx[1].bypass), ("Decapitator", PluginFormat::Vst2, false));
        assert_eq!((r.id.as_str(), r.vendor.as_str()), ("StDc", "SoundToys"));
        assert_eq!(r.state["chunk"].as_bytes(), b"WIDGET = Decapitator;");
        assert!(fx[2].offline && !fx[2].bypass, "offline is its own");
        let r = fx[2].plugin.as_ref().unwrap();
        assert!(r.state.is_empty());
        assert_eq!(r.params.0[..2], [("#0".to_string(), 0.25), ("#1".to_string(), 0.75)], "parameter values come in by index");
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
    fn markers_keep_the_ruler_lanes_they_sit_in_closed_up_from_the_top() {
        let p = project(
            "RULERLANE 1 4 \"\" 0 -1 {L1}
            RULERLANE 2 8 Main 0 -1 {L2}
            RULERLANE 3 0 Verse 0 -1 {L3}
            RULERLANE 4 0 \"\" 0 -1 {L4}
            MARKER 1 1 A 0 0 1 R {A} 0 2
            MARKER 2 2 B 0 0 1 R {B} 0 4
            MARKER 3 5 C 0 0 1 R {C} 0 2
            MARKER 4 3 R 1 0 1 R {D} 0 1
            MARKER 4 4 \"\" 1
            ",
        );
        let lanes: Vec<(&str, u16)> = p.markers.iter().map(|m| (m.name.as_str(), m.lane)).collect();
        assert_eq!(lanes, [("A", 0), ("B", 1), ("C", 0)], "REAPER 7.86 writes a marker's ruler lane last; empty lanes close up");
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
        assert_eq!(p.markers, [Marker::new(1.5, "Verse one"), Marker::new(3.0, "Chorus")]);
        assert_eq!(p.regions, [Region { name: "Intro".into(), start: 0.0, end: 12.0, color: Some(Rgb(0xFF0000)), matrix: Default::default() }]);
        assert!(p.looping);
        assert_eq!(p.loop_range, (4.0, 8.0));
    }

    #[test]
    fn report_flags_approximated_channel_routing() {
        let mut warnings = Vec::new();
        convert("<REAPER_PROJECT\n<TRACK\n<ITEM\nCHANMODE 7\n>\n>\n<TRACK\nAUXRECV 0 0 1 0 0 0 0 1025 0\n>\n>", Path::new("."), &mut warnings).unwrap();
        assert!(warnings.iter().any(|s| s.contains("channel mode 7")));
        assert!(warnings.iter().any(|s| s.contains("1025")));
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
        assert_eq!(pts.len(), 2);
        assert_eq!((pts[0].at, pts[0].value, pts[0].shape), (0.0, 0.0, Shape::LinearGain));
        let mid = lanes[0].curve.value_at(1.0).unwrap();
        assert!((mid - 20.0 * 0.75f64.log10()).abs() < 1e-6, "halfway in gain: {mid:?}");
        let last = pts.last().unwrap();
        assert!((last.value + 6.0206).abs() < 1e-3 && last.shape == Shape::Square);
        assert!(lanes[1].off && lanes[1].target == Target::Pan);
        assert_eq!(lanes[1].curve.points[0].value, -1.0, "REAPER's 1 is left");
        assert!((p.master.volume_db + 6.0206).abs() < 1e-3);
        let m = &p.master.automation[0];
        assert!(m.target == Target::Volume && (m.curve.points[0].value - 20.0 * 0.7f64.log10()).abs() < 1e-3, "a fader scaled envelope's points are still gains");
    }

    #[test]
    fn reapers_fader_puts_unity_at_716_and_twelve_db_at_the_top() {
        assert!((fader_pos(1.0) - 716.217_850_312_61).abs() < 1e-6);
        assert!((fader_pos(0.5) - 592.4487).abs() < 1e-3);
        assert!((fader_pos(2.0) - 852.7745).abs() < 1e-3);
        assert!((db(fader_gain(1000.0)) as f64 - 12.0).abs() < 1e-3);
        for g in [0.01, 0.3, 1.0, 3.0] {
            assert!((fader_gain(fader_pos(g)) - g).abs() < 1e-9);
        }
    }

    #[test]
    fn a_fader_scaled_volume_envelope_moves_along_the_fader() {
        let p = project(
            "<TRACK
              <VOLENV2
                VOLTYPE 1
                PT 0 0.5 0
                PT 1 2 0
              >
            >",
        );
        let curve = &p.tracks[0].automation[0].curve;
        assert_eq!(curve.points.len(), 2);
        let mid = curve.value_at(0.5).unwrap();
        let want = fader_gain((fader_pos(0.5) + fader_pos(2.0)) / 2.0);
        assert!((mid - 20.0 * want.log10()).abs() < 1e-6, "{mid:?}");
        assert!(want < 1.25 - 1e-3, "halfway along the fader is below halfway in gain");
    }

    #[test]
    fn send_envelopes_follow_their_receive_onto_the_send() {
        let p = project(
            "<TRACK
              NAME Gtr
            >
            <TRACK
              NAME Verb
              AUXRECV 0 0 1 0 0 0 0 0 0 -1:U 0 -1 ''
              <AUXVOLENV
                ACT 1 -1
                PT 0 0.5 0
              >
              <AUXPANENV
                PT 0 1 0
              >
              AUXRECV 0 0 1 0 0 0 0 0 0 -1:U 0 -1 ''
              <AUXMUTEENV
                PT 0 0 1
              >
            >",
        );
        let src = &p.tracks[0];
        let (a, b) = (src.sends[0].id, src.sends[1].id);
        let lane = |t: Target| src.automation.iter().find(|l| l.target == t).unwrap_or_else(|| panic!("no {t:?}"));
        assert!((lane(Target::SendVolume { send: a }).curve.points[0].value + 6.0206).abs() < 1e-3);
        assert_eq!(lane(Target::SendPan { send: a }).curve.points[0].value, -1.0);
        assert_eq!(lane(Target::SendMute { send: b }).curve.points[0].value, 1.0, "REAPER's 0 is muted");
        assert_eq!(src.automation.len(), 3);
    }

    #[test]
    fn automation_modes_keep_preview_out_of_recording() {
        let tracks = (0..6).map(|mode| format!("<TRACK\nAUTOMODE {mode}\n>")).collect::<Vec<_>>().join("\n");
        let p = project(&format!("MASTERAUTOMODE 5\n{tracks}"));
        let p = crate::file::from_str(&crate::file::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.master.auto_mode, Mode::LatchPreview);
        assert!(!p.master.auto_mode.writes());
        let modes = p.tracks.iter().map(|t| t.auto_mode).collect::<Vec<_>>();
        assert_eq!(modes, [Mode::TrimRead, Mode::Read, Mode::Touch, Mode::Write, Mode::Latch, Mode::LatchPreview]);
    }

    #[test]
    fn pan_modes_width_and_trim_survive_native_round_trip() {
        use crate::strip::PanMode;
        let p = project("PANMODE 3
            PANLAW 1
            MASTER_PANMODE 3
            <TRACK
              VOLPAN 1 0.25 -1 -1 1
              WIDTH 0.5
              <WIDTHENV2
                PT 0 0.4 0
              >
              <PANENV2
                PT 0 0.25 0
              >
            >
            <TRACK
              PANMODE 5
              VOLPAN 1 0.25 -1 -1 1
              WIDTH 0.4
            >
            <TRACK
              PANMODE 6
              VOLPAN 1 0.25 -1 -0.7 0.3
            >
            <TRACK
              PANMODE 0
              VOLPAN 1 0.25 -1 -1 1
              <PANENV2
                PT 0 0.25 0
              >
            >");
        let p = crate::file::from_str(&crate::file::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.master.pan_mode, PanMode::ModernBalance);
        let expected = [
            (PanMode::ModernBalance, [[0.6, 0.4], [0.4, 0.6]]),
            (PanMode::StereoPan, [[0.525, 0.225], [0.35, 0.65]]),
            (PanMode::Dual, [[1.0, 0.7], [0.3, 1.0]]),
            (PanMode::LegacyBalance, [[0.75, 0.0], [0.0, 0.75]]),
        ];
        assert_eq!(p.tracks.len(), expected.len());
        for (track, (mode, matrix)) in p.tracks.iter().zip(expected) {
            assert_eq!(track.pan_mode, mode);
            let gain = track.stage(p.pan_law).gains_at(&track.automation, 0.0);
            for (actual, want) in gain.into_iter().flatten().zip(matrix.into_iter().flatten()) {
                assert!((actual - want).abs() < 1e-6, "{mode:?} produced {gain:?}");
            }
        }
    }

    #[test]
    fn track_mute_and_width_envelopes_come_in() {
        let p = project(
            "<TRACK
              <WIDTHENV2
                PT 0 -0.5 0
              >
              <MUTEENV
                PT 0 1 1
                PT 2 0 1
              >
            >",
        );
        let a = &p.tracks[0].automation;
        assert_eq!(a.iter().find(|l| l.target == Target::Width).unwrap().curve.points[0].value, -0.5);
        let mute: Vec<f64> = a.iter().find(|l| l.target == Target::Mute).unwrap().curve.points.iter().map(|p| p.value).collect();
        assert_eq!(mute, [0.0, 1.0]);
    }

    #[test]
    fn plugin_parameter_envelopes_become_param_lanes() {
        let chunk = b64(&wrapped(1400128611, 0xFEED_5EEE, true, b"x"));
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                <VST \"VST: Decapitator (SoundToys)\" Decapitator.dll 0 \"\" 1400128611<56535453744463646563617069746174> \"\"
                  {chunk}
                >
                <PARMENV 8 0 1 0.5
                  ACT 1 -1
                  PT 0 0.25 0
                >
                BYPASS 0 0 0
                <VST \"VST3: Pro-Q 3 (FabFilter)\" \"FabFilter Pro-Q 3.vst3\" 0 \"\" 756089518{{72c4db717a4d459ab97e51745d84b39d}} \"\"
                  {chunk}
                >
                <PARMENV 3:wet 0 1 0.5
                  PT 1 0.75 0
                >
              >
            >"
        ));
        let t = &p.tracks[0];
        let (vst2, vst3) = (t.fx[0].id, t.fx[1].id);
        let l = &t.automation[0];
        assert_eq!((l.target, l.normalized, l.curve.points[0].value), (Target::Param { fx: vst2, param: 8 }, false, 0.25), "a VST2's index is its id");
        let l = &t.automation[1];
        assert_eq!((l.target, l.normalized, l.curve.points[0].value), (Target::Param { fx: vst3, param: 3 }, true, 0.75), "the others wait for their plugin");
    }

    #[test]
    fn parallel_effects_and_containers_become_one_routed_chain() {
        let chunk = b64(&wrapped(1, 0xFEED_5EEE, true, b"x"));
        let vst = |name: &str| format!("<VST \"VST: {name} (Co)\" {name}.dll 0 \"\" 1<00> \"\"\n{chunk}\n>");
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                {a}
                PARALLEL 1
                BYPASS 0 0 0
                {b}
                BYPASS 1 0 0
                <CONTAINER Container \"\"
                  CONTAINER_CFG 2 2 2 0
                  BYPASS 0 0 0
                  {c}
                  BYPASS 0 0 0
                  {d}
                >
              >
            >
            <TRACK
              <FXCHAIN
                BYPASS 0 0 0
                {a}
                BYPASS 0 0 0
                <CONTAINER Container \"\"
                  BYPASS 0 0 0
                  {b}
                >
              >
            >",
            a = vst("A"),
            b = vst("B"),
            c = vst("C"),
            d = vst("D")
        ));
        assert!(p.tracks[0].fx[2].is_container() && p.tracks[0].fx[2].bypass, "the container comes in as one");
        let fx = &played(&p, 0);
        let names: Vec<&str> = fx.iter().filter(|s| s.plugin.is_some()).map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C", "D"]);
        let from = |k: usize| crate::flow::sources(fx, k).map(|(_, l)| l.from).collect::<Vec<_>>();
        assert_eq!(from(0), [INPUT]);
        assert_eq!(from(1), [INPUT], "parallel with A: it hears what A hears");
        assert_eq!(from(2), [fx[0].id, fx[1].id], "after both, it hears them summed");
        assert_eq!(from(3), [fx[2].id]);
        assert!(!fx[0].bypass && !fx[1].bypass && fx[2].bypass && fx[3].bypass, "a bypassed container bypasses what's in it");
        let plain = &played(&p, 1);
        assert_eq!(plain.len(), 2);
        assert!(plain.iter().all(|s| s.inputs.is_empty()), "a container in series is a plain chain");
    }

    #[test]
    fn reaper_7s_oversampling_comes_in_on_each_effect() {
        let chunk = b64(&wrapped(1, 0xFEED_5EEE, true, b"x"));
        let vst = |name: &str| format!("<VST \"VST: {name} (Co)\" {name}.dll 0 \"\" 1<00> \"\"
{chunk}
>");
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                NEXT_FX_OVERSAMPLE 1
                BYPASS 0 0 0
                {a}
                BYPASS 0 0 0
                {b}
                NEXT_FX_OVERSAMPLE 9
                BYPASS 0 0 0
                {c}
              >
            >
            <TRACK
              <FXCHAIN
                FX_OVERSAMPLE 2
                NEXT_FX_OVERSAMPLE 3
                BYPASS 0 0 0
                <CONTAINER Container \"\"
                  CONTAINER_CFG 2 2 2 0
                  BYPASS 0 0 0
                  {a}
                  NEXT_FX_OVERSAMPLE 4
                  BYPASS 0 0 0
                  {b}
                >
                NEXT_FX_OVERSAMPLE 1
                BYPASS 0 0 0
                {c}
              >
            >",
            a = vst("A"),
            b = vst("B"),
            c = vst("C")
        ));
        let os = |t: usize| played(&p, t).iter().map(|s| s.oversample).collect::<Vec<_>>();
        let held = |t: usize| played(&p, t).iter().map(|s| s.container_oversample).collect::<Vec<_>>();
        assert_eq!(os(0), [Oversampling::X2, Oversampling::Off, Oversampling::X16], "each effect's own, read before it, not carried on and 16 times at most");
        assert_eq!((p.tracks[0].fx_oversample, held(0)), (Oversampling::Off, vec![Oversampling::Off; 3]));
        assert_eq!(p.tracks[1].fx_oversample, Oversampling::X4, "the chain's goes to the chain, not each effect");
        assert_eq!(os(1), [Oversampling::Off, Oversampling::X16, Oversampling::X2], "each effect keeps only its own");
        assert_eq!(held(1), [Oversampling::X8, Oversampling::X8, Oversampling::Off], "the container's goes to the slots in it");
        assert_eq!(played(&p, 1).iter().map(|s| s.rate_factor(p.tracks[1].fx_oversample)).collect::<Vec<_>>(), [8, 16, 4], "each runs at the highest of the three");
    }

    #[test]
    fn a_wide_master_comes_in_with_its_channels_and_the_pairs_tracks_land_on() {
        let p = project(
            "RENDER_FMT 0 6 0
            MASTER_NCH 6 2
            MASTERHWOUT 2 0 1 0 0 0 2 -1
            <TRACK
              MAINSEND 1 4
            >
            <TRACK
              MAINSEND 1 0
            >",
        );
        assert_eq!(p.master.channels, 6);
        assert_eq!((p.master.outputs[0].pair, p.master.outputs[0].from), (1, 1), "outputs 3/4 play the master's 3/4");
        assert_eq!(p.tracks[0].parent_chans.to, 2, "the first lands on the master's 5/6");
        assert_eq!(p.tracks[1].parent_chans.to, 0);
        let r = p.opened.as_deref().unwrap().render.as_ref().unwrap();
        assert!(r.all_channels && !r.mono, "six channels to render renders every one");
        assert_eq!(project("MASTER_NCH 64 2").master.channels, 64, "every channel REAPER's master carries");
        assert_eq!(project("MASTER_NCH 128 2").master.channels, 128);
    }

    /// A track's chain as it plays, containers opened up.
    fn played(p: &Project, t: usize) -> Vec<FxSlot> {
        crate::container::playable(&p.tracks[t].fx, p.tracks[t].pairs() as usize * 2).into_owned()
    }

    fn bits(m: &ChanMap) -> Vec<u128> {
        let len = m.dense().iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
        m.dense()[..len].to_vec()
    }

    #[test]
    fn a_plugins_pin_maps_come_in_from_reapers_wrapping() {
        let mut head = Vec::new();
        for w in [1u32, 0xFEED_5EEE, 2] {
            head.extend(w.to_le_bytes());
        }
        head.extend([2u64, 1].map(u64::to_le_bytes).concat());
        head.extend(2u32.to_le_bytes());
        head.extend([1u64, 0].map(u64::to_le_bytes).concat());
        for w in [1u32, 1, 0x0010_0000] {
            head.extend(w.to_le_bytes());
        }
        head.push(b'x');
        let swapped = format!("<VST \"VST: A (Co)\" A.dll 0 \"\" 1<00> \"\"\n{}\n>", b64(&head));
        let straight = format!("<VST \"VST: B (Co)\" B.dll 0 \"\" 1<00> \"\"\n{}\n>", b64(&wrapped(1, 0xFEED_5EEE, true, b"x")));
        let p = project(&format!("<TRACK\n<FXCHAIN\nBYPASS 0 0 0\n{swapped}\nBYPASS 0 0 0\n{straight}\n>\n>"));
        let fx = &p.tracks[0].fx;
        let pins = fx[0].pins.clone().expect("a pin map that isn't each pin on its own channel");
        assert_eq!(bits(&pins.ins), [2, 1], "its inputs hear the sides crossed");
        assert_eq!(bits(&pins.outs), [1], "its right output plays nowhere");
        assert_eq!(fx[1].pins, None, "each pin on its own channel is no pin connector");
        assert!(fx.iter().all(|s| s.inputs.is_empty()), "pins don't make a chain a graph");
    }

    /// Masks past channel 64 in the layout REAPER 7.86 saves (checked by setting pins with
    /// `TrackFX_SetPinMappings` on a 128 channel track and reading its state back): each pin's
    /// first 64 channels, then each pin's next 64, padded to 12 words, a word of 2 and the count
    /// of pins, and three words of whatever was in memory. A JS effect's `JS_PINMAP` gives the
    /// track's channels, and past 64 each pin's two halves the same way, with no padding.
    #[test]
    fn pin_maps_past_channel_64_come_in_as_reaper_writes_them() {
        let wide = |lows: &[u64], highs: &[u64]| {
            let n = lows.len();
            let mut words: Vec<u64> = lows.iter().chain(highs).copied().collect();
            words.resize((n * 2).max(12), 0);
            words.extend([2 | (n as u64) << 32, 0xFEFE_FEFF_FEEE_FFEF, 0xFFFF_FFFF_EE7E_F77F, 0x7FE7_FE7F_E777_F77F]);
            let mut b = (words.len() as u32).to_le_bytes().to_vec();
            b.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            b
        };
        let mut head = [1u32, 0xFEED_5EEE].map(u32::to_le_bytes).concat();
        head.extend(wide(&[1, 2, 4, 8, 0x10, 0x20, 0x40, 0], &[0, 0, 0, 0, 0, 0, 0, 1 << 56]));
        head.extend(wide(&[0, 2], &[1, 0]));
        for w in [1u32, 1, 0x0010_0000] {
            head.extend(w.to_le_bytes());
        }
        head.push(b'x');
        let pins = header_pins(&head).expect("pins past channel 64");
        let mut ins: Vec<u128> = (0..7).map(|i| 1 << i).collect();
        ins.push(1 << 120);
        assert_eq!(bits(&pins.ins), ins, "the eighth input on channel 121");
        assert_eq!(bits(&pins.outs), [1 << 64, 2], "the first output on channel 65");
        assert_eq!(unwrap_vst(&head, true), Some((&b"x"[..], true)), "and the plugin's own bytes still come after them");
        let mut few = [1u32, 0xFEED_5EEE].map(u32::to_le_bytes).concat();
        few.extend(wide(&[1, 2, 4, 0], &[0, 0, 0, 2]));
        few.extend(2u32.to_le_bytes());
        few.extend([1u64, 2].map(u64::to_le_bytes).concat());
        assert_eq!(bits(&header_pins(&few).unwrap().ins), [1, 2, 4, 1 << 65], "four pins padded to 12 words, beside two plain outputs");

        let record = |channels: u32, lows: &[u64], highs: &[u64]| {
            let words: Vec<u64> = lows.iter().chain(highs).copied().collect();
            let mut b = ((12 + words.len() * 8) as u32).to_le_bytes().to_vec();
            for w in [1000, channels, lows.len() as u32] {
                b.extend(w.to_le_bytes());
            }
            b.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            b
        };
        let mut js = 1000u32.to_le_bytes().to_vec();
        js.extend(record(66, &[1, 2], &[0, 0]));
        js.extend(record(66, &[1, 0], &[0, 2]));
        let pins = js_pins(&js).expect("a JS effect's pins past channel 64");
        assert_eq!((bits(&pins.ins), bits(&pins.outs)), (vec![1, 2], vec![1, 1 << 65]), "inputs on their own channels, the second output on channel 66");
    }

    #[test]
    fn a_containers_documented_pin_maps_route_its_channels_and_pass_the_rest() {
        // The layout the REAPER chunk reference documents: four channels, inputs 2 and 4 from
        // the track's 1 and 3, 1 and 3 off; outputs 1 and 2 to the track's 3 and 4.
        let vst = |name: &str| format!("<VST \"VST: {name} (Co)\" {name}.dll 0 \"\" 1<00> \"\"\n{}\n>", b64(&wrapped(1, 0xFEED_5EEE, true, b"x")));
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                {a}
                BYPASS 0 0 0
                <CONTAINER Container \"\"
                  CONTAINER_CFG 4 4 2 0
                  <IN_PINS
                    PIN 0
                    PIN 1 0
                    PIN 2
                    PIN 3 2
                  >
                  <OUT_PINS
                    PIN 0 2
                    PIN 1 3
                  >
                  BYPASS 0 0 0
                  {b}
                >
                BYPASS 0 0 0
                {c}
              >
            >",
            a = vst("A"),
            b = vst("B"),
            c = vst("C")
        ));
        let t = &p.tracks[0];
        assert_eq!(t.channels, 4, "the track takes the container's four channels");
        let fx = &played(&p, 0);
        let names: Vec<&str> = fx.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"]);
        let into = &fx[1].inputs[0];
        assert_eq!(into.from, fx[0].id);
        assert_eq!(bits(&into.chans.clone().unwrap()), [0, 0b0001, 0, 0b0100], "its inputs take channels 1 and 3 onto 2 and 4");
        let after: Vec<(u32, Vec<u128>)> = fx[2].inputs.iter().map(|l| (l.from, l.chans.as_ref().map(bits).unwrap_or_default())).collect();
        assert_eq!(after, [(fx[1].id, vec![0, 0, 0b0001, 0b0010]), (fx[0].id, vec![0b0001, 0b0010])], "its outputs play onto 3 and 4, and 1 and 2 pass it by");
    }

    #[test]
    fn a_real_container_runs_its_plugins_on_its_own_channels() {
        // From a REAPER 7.14 project: a four channel container of two analyzers whose pins take
        // channels 3 and 4, on a four channel track.
        let p = project(
            "<TRACK
              NCHAN 2
              <FXCHAIN
                BYPASS 0 0 0
                <CONTAINER Container Analyser
                  CONTAINER_CFG 4 4 4 0
                  <IN_PINS
                  >
                  <OUT_PINS
                  >
                  SHOW 0
                  LASTSEL 1
                  DOCKED 0
                  BYPASS 0 0 0
                  <VST \"VST3: GUI_less (Shameless Plugs)\" GUI_less.vst3 0 \"\" 200693380{F2AEE70D00DE4F4ED626F14B2AB732D7} \"\"
                    hFb2C+5e7f4CAAAABAAAAAAAAAAIAAAAAAAAAAQAAAAEAAAAAAAAAAgAAAAAAAAABAAAAAAAAAAIAAAAAAAAADQAAAABAAAA//8QAA==
                    JAAAAAEAAAAiPbEWaqmLQAAAAJTt/E1ADzVXyLHAwUAAAAAAAAAywAAAAAAAAAAAAAAAAA==
                    AAAQAAAA
                  >
                  FLOATPOS 120 516 618 245
                  FXID {F51F6ED0-D29B-4CC1-975C-3FEE3871ECAF}
                  WAK 0 0
                >
              >
            >",
        );
        let t = &p.tracks[0];
        assert_eq!(t.channels, 4, "a container wider than its track widens it");
        assert!(t.fx[0].pins.is_none() && t.fx[0].inputs.is_empty() && t.fx[0].out_chans.is_none(), "a container of all four channels each to its own is a plain chain");
        assert_eq!(t.fx[0].name, "Analyser", "the container keeps its name");
        let s = &t.fx[0].container.as_ref().unwrap().fx[0];
        let pins = s.pins.clone().expect("its pins");
        assert_eq!(bits(&pins.ins), [0b0100, 0b1000], "inputs on channels 3 and 4");
        assert_eq!(bits(&pins.outs), [0b0100, 0b1000, 0b0100, 0b1000]);
        assert!(s.plugin.as_ref().unwrap().state.contains_key("processor"), "and its state still comes out of the wrapping");
    }

    #[test]
    fn a_js_effects_pin_map_comes_from_its_own_chunk() {
        let p = project(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                <JS \"Guitar/tremolo\" \"\"
                  0 - -
                >
                <JS_PINMAP
                  6AMAABwAAADoAwAABgAAAAIAAAAFAAAAAAAAAAoAAAAAAAAAHAAAAOgD
                  AAAGAAAAAgAAAAUAAAAAAAAACgAAAAAAAAA=
                >
              >
            >",
        );
        let pins = p.tracks[0].fx[0].pins.clone().expect("the documented pin map");
        assert_eq!(bits(&pins.ins), [0b0101, 0b1010], "each input hears two channels");
        assert_eq!(bits(&pins.outs), [0b0101, 0b1010]);
    }

    /// The metronome's pattern and speed, and a time signature marker setting its own (flag 8),
    /// as REAPER 7.86 saves them; a marker that only keeps one (no flag 8) leaves it.
    #[test]
    fn the_metronomes_patterns_come_in_with_its_speed() {
        let p = project(
            "TEMPO 120 4 4\n<METRONOME 6 2\nVOL 0.25 0.125\nPATTERN 0 169\nPATTERNSTR ABBB\nMULT -1\n>\n<TEMPOENVEX\nPT 0 120 1 262148 0 1 0 \"\" 0 169 0 ABBB\nPT 2 120 1 262150 0 9 0 \"\" 0 2729 0 CADB.A\nPT 5 120 1 262147 0 1 0 \"\" 0 41 0 ABB\nPT 6.5 120 1 262148 0 9 0 \"\" 0 119 0\n>",
        );
        let t = &p.tempo;
        assert_eq!((t.pattern.map(|p| p.as_str().to_string()), t.click_speed), (Some("ABBB".into()), crate::click::ClickSpeed::Half));
        let sigs: Vec<_> = t.signatures.iter().map(|s| (s.at, s.num, s.pattern.map(|p| p.as_str().to_string()))).collect();
        assert_eq!(sigs, [(4.0, 6, Some("CADB.A".into())), (10.0, 3, None), (13.0, 4, Some("CACA".into()))], "the bits stand in for a missing text");
        assert_eq!(t.click_pattern_at(12.0).map(|p| p.as_str()), Some("CADB.A"));
    }

    #[test]
    fn a_claps_pins_and_pins_past_channel_16_come_in() {
        let p = project(
            "<TRACK
              NCHAN 32
              <FXCHAIN
                BYPASS 0 0 0
                <CLAP \"CLAP: Thing (Co)\" com.co.thing \"\"
                  <IN_PINS
                    PIN 0 20
                    PIN 1 21
                  >
                  <OUT_PINS
                    PIN 30 0
                  >
                >
                BYPASS 0 0 0
                <CLAP \"CLAP: Other (Co)\" com.co.other \"\"
                  <IN_PINS
                  >
                  <OUT_PINS
                  >
                >
              >
            >",
        );
        let fx = &p.tracks[0].fx;
        let pins = fx[0].pins.clone().expect("a CLAP's pins from its own IN_PINS and OUT_PINS");
        assert_eq!((pins.ins.get(0), pins.ins.get(1), pins.ins.get(2)), (1 << 20, 1 << 21, 1 << 2), "an unlisted pin stays on its own channel");
        assert_eq!((pins.outs.get(30), pins.outs.get(0)), (1, 1));
        assert_eq!((pins.ins.entries(), pins.outs.entries()), (2, 1), "only the moved pins are kept");
        assert_eq!(fx[1].pins, None, "empty lists are no pin connector");
    }

    /// As REAPER 7.86 saves a CLAP on a 128 channel track after `TrackFX_SetPinMappings` moved
    /// input 1 to channel 69, input 2 to channel 6, cleared output 1 and moved output 2 to 35.
    #[test]
    fn a_claps_pins_come_in_as_reaper_saves_them() {
        let p = project(
            "<TRACK\nNCHAN 128\n<FXCHAIN\nBYPASS 0 0 0\n<CLAP \"CLAP: Test Gain Stereo (daw)\" rs.daw.test-gain-stereo \"\"\nCFG 4 0 0 \"\"\n<IN_PINS\nPIN 0 68\nPIN 1 5\n>\n<OUT_PINS\nPIN 0\nPIN 1 34\n>\n<STATE\nZ2Fpbj0wCm1vZGU9MAo=\n>\n>\n>\n>",
        );
        let pins = p.tracks[0].fx[0].pins.clone().expect("the pins REAPER moved");
        assert_eq!((pins.ins.get(0), pins.ins.get(1), pins.ins.get(2), pins.ins.get(3)), (1 << 68, 1 << 5, 1 << 2, 1 << 3), "the sidechain pins it didn't list stay put");
        assert_eq!((pins.outs.get(0), pins.outs.get(1), pins.outs.get(2)), (0, 1 << 34, 1 << 2), "a listed pin with no channels plays nowhere");
    }

    #[test]
    fn a_containers_wet_mixes_its_input_past_its_plugins() {
        let vst = |name: &str| format!("<VST \"VST: {name} (Co)\" {name}.dll 0 \"\" 1<00> \"\"\n{}\n>", b64(&wrapped(1, 0xFEED_5EEE, true, b"x")));
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                {a}
                BYPASS 0 0 0
                <CONTAINER Container \"\"
                  CONTAINER_CFG 2 2 2 0
                  BYPASS 0 0 0
                  {b}
                >
                FXID {{00000000-0000-0000-0000-000000000000}}
                WET 0.25 0
                BYPASS 0 0 0
                {c}
              >
            >",
            a = vst("A"),
            b = vst("B"),
            c = vst("C")
        ));
        assert_eq!(p.tracks[0].fx[1].wet, 0.25, "the level is the container's");
        let fx = &played(&p, 0);
        assert_eq!(fx[1].wet, 1.0, "the container's level isn't its plugin's");
        let heard: Vec<(u32, f32)> = fx[2].inputs.iter().map(|l| (l.from, l.gain_db)).collect();
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert_eq!(heard[0].0, fx[1].id);
        assert!((heard[0].1 - 20.0 * 0.25f32.log10()).abs() < 1e-3, "a quarter of the container");
        assert_eq!(heard[1].0, fx[0].id);
        assert!((heard[1].1 - 20.0 * 0.75f32.log10()).abs() < 1e-3, "and three quarters of what it heard");
    }

    #[test]
    fn clap_state_is_its_own_bytes() {
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                <CLAP \"CLAP: Surge XT (Surge Synth Team)\" org.surge-synth-team.surge-xt \"\"
                  CFG 4 760 335 \"\"
                  <STATE
                    {}
                  >
                >
              >
            >",
            b64(b"surge state")
        ));
        let s = &p.tracks[0].fx[0];
        let r = s.plugin.as_ref().unwrap();
        assert_eq!((s.format, r.id.as_str()), (PluginFormat::Clap, "org.surge-synth-team.surge-xt"));
        assert_eq!(r.state.values().next().unwrap().as_bytes(), b"surge state");
    }

    #[test]
    fn an_au_comes_in_by_its_codes_with_its_class_info() {
        let mut data = Vec::new();
        for w in [1001u32, 0, 1] {
            data.extend(w.to_le_bytes());
        }
        data.extend(3u64.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(3u64.to_le_bytes());
        let plist = b"<?xml version=\"1.0\"?><plist/>";
        for w in [plist.len() as u32, 1, 0] {
            data.extend(w.to_le_bytes());
        }
        data.extend(plist);
        data.extend([0u8; 4]);
        let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                <AU \"AU: AUDelay (Apple)\" \"Apple: AUDelay\" \"\" {} {} {}
                  {}
                >
              >
            >",
            code(b"aufx"),
            code(b"dely"),
            code(b"appl"),
            b64(&data)
        ));
        let s = &p.tracks[0].fx[0];
        let r = s.plugin.as_ref().unwrap();
        assert_eq!((s.format, r.id.as_str()), (PluginFormat::Au, "aufx:dely:appl"));
        assert!(std::str::from_utf8(r.state["class-info"].as_bytes()).unwrap().contains("<plist"), "the class info is the plist inside");
    }

    #[test]
    fn groups_come_in_with_their_names_and_what_each_track_does() {
        let mut lead = vec!["0"; GROUP_FIELDS];
        lead[0] = "1";
        lead[4] = "3";
        lead[14] = "1";
        lead[20] = "2";
        let mut follow = vec!["0"; GROUP_FIELDS];
        follow[1] = "1";
        follow[5] = "2";
        follow[16] = "1";
        follow[22] = "2";
        let p = project(&format!(
            "GROUP_NAME 0 Drums
            GROUPS_DISABLED 2 0
            <TRACK
              GROUP_FLAGS {}
            >
            <TRACK
              GROUP_FLAGS {}
              GROUP_FLAGS_HIGH 0 0 0 0 1
            >",
            lead.join(" "),
            follow.join(" ")
        ));
        let names: Vec<(&str, bool)> = p.groups.iter().map(|g| (g.name.as_str(), g.on)).collect();
        assert_eq!(names, [("Drums", true), ("Group 2", false), ("Group 33", true)]);
        let (drums, two, high) = (p.groups[0].id, p.groups[1].id, p.groups[2].id);
        let m = p.tracks[0].membership(drums).unwrap();
        assert_eq!((m.volume, m.mute, m.reverse_volume), (Some(Role::Lead), Some(Role::Lead), true));
        let m = p.tracks[0].membership(two).unwrap();
        assert_eq!((m.mute, m.vca), (Some(Role::Lead), Some(Vca::Lead)));
        let m = p.tracks[1].membership(drums).unwrap();
        assert_eq!((m.volume, m.no_lead_when_following), (Some(Role::Follow), true));
        let m = p.tracks[1].membership(two).unwrap();
        assert_eq!((m.mute, m.vca, m.vca_pre_fx), (Some(Role::Follow), Some(Vca::Follow), true));
        assert_eq!(p.tracks[1].membership(high).unwrap().mute, Some(Role::Lead));
        assert_eq!((m.media, p.tracks[0].membership(drums).unwrap().media), (None, None));
    }

    #[test]
    fn media_edit_grouping_and_item_groups_come_in() {
        let mut lead = vec!["0"; GROUP_FIELDS];
        lead[23] = "1";
        let mut follow = vec!["0"; GROUP_FIELDS];
        follow[24] = "1";
        let item = |at: u32, group: u32| format!("<ITEM
POSITION {at}
LENGTH 1
GROUP {group}
<SOURCE WAVE
FILE a.wav
>
>");
        let p = project(&format!(
            "<TRACK
GROUP_FLAGS {}
{}
{}
>
<TRACK
GROUP_FLAGS {}
{}
{}
>",
            lead.join(" "),
            item(0, 7),
            item(2, 3),
            follow.join(" "),
            item(0, 7),
            item(2, 0)
        ));
        let g = p.groups[0].id;
        assert_eq!((p.tracks[0].membership(g).unwrap().media, p.tracks[1].membership(g).unwrap().media), (Some(Role::Lead), Some(Role::Follow)));
        let (a, b) = (&p.tracks[0].items, &p.tracks[1].items);
        assert!(a[0].group != 0 && a[0].group == b[0].group, "items in REAPER's group 7 share a group");
        assert!(a[1].group != 0 && a[1].group != a[0].group && b[1].group == 0);
        assert!(p.next_id > a[0].group.max(a[1].group), "fresh ids stay clear of the groups");
    }

    #[test]
    fn fixed_lanes_come_in_with_the_lanes_that_play() {
        let p = project(
            "<TRACK
              FREEMODE 2
              ITEMLANES 3
              LANESOLO 4 0 0 0
              LANENAME Comp 2 \"Take B\"
              <ITEM
                POSITION 0
                LENGTH 1
                YPOS 0.666667 0.333333 2
                <SOURCE WAVE
                  FILE a.wav
                >
              >
              <ITEM
                POSITION 0
                LENGTH 1
                YPOS 0 0.333333 2
                <SOURCE WAVE
                  FILE b.wav
                >
              >
            >
            <TRACK
              <ITEM
                POSITION 0
                LENGTH 1
                YPOS 0.5 0.5 2
                <SOURCE WAVE
                  FILE c.wav
                >
              >
            >",
        );
        let t = &p.tracks[0];
        let f = t.fixed_lanes.as_ref().unwrap();
        assert_eq!(f.lanes.iter().map(|l| (l.name.as_str(), l.plays)).collect::<Vec<_>>(), [("Comp", false), ("", false), ("Take B", true)]);
        assert_eq!((t.items[0].lane, t.items[1].lane), (2, 0));
        assert!(t.plays(&t.items[0]) && !t.plays(&t.items[1]));
        assert!(p.tracks[1].fixed_lanes.is_none() && p.tracks[1].items[0].lane == 0, "free item positions are left alone");
        assert!(!f.mask && !f.at_bottom && f.record_into.is_none() && f.comp.is_empty());
    }

    #[test]
    fn reapers_other_lane_settings_come_in() {
        let p = project(
            "<TRACK
              FREEMODE 2
              FIXEDLANES 38 0 0 0 0
              ITEMLANES 2
            >",
        );
        let f = p.tracks[0].fixed_lanes.as_ref().unwrap();
        assert!(!f.auto_remove && !f.auto_comp && !f.big && f.hide_buttons && !f.at_bottom);
        assert_eq!(f.record, crate::project::LaneRecord::Lanes, "4: new lanes play alone");
    }

    #[test]
    fn fixed_lane_options_and_comp_areas_come_in() {
        let p = project(
            "<TRACK
              FREEMODE 2
              FIXEDLANES 25 0 0 1 0
              ITEMLANES 3
              LANEREC 2 0 -1 1
              LINKEDLANE 0 1.5 1 0 -1 0.01 0.01
              LINKEDLANE 1.5 3 2 0 -1 0.01 0.01
              LINKEDLANE 3 4 9 0 -1 0.01 0.01
            >",
        );
        let f = p.tracks[0].fixed_lanes.as_ref().unwrap();
        assert!(f.mask && f.at_bottom);
        assert!(f.auto_remove && f.auto_comp && f.big && !f.hide_buttons, "REAPER's lane settings 25: auto remove, big lanes, at the bottom");
        assert_eq!(f.record, crate::project::LaneRecord::Layers, "without 4, new lanes play along");
        assert_eq!((f.record_into, f.comp_lane), (Some(2), Some(0)));
        assert_eq!(f.comp.iter().map(|c| (c.start, c.end, c.lane)).collect::<Vec<_>>(), [(0.0, 1.5, 1), (1.5, 3.0, 2)]);
    }

    /// Two click sources as REAPER 7.86 saved them (Insert > Click source, then their settings
    /// changed): one following the project with fades and item volume, one muted with its own
    /// tempo, pattern, tone, levels and an offset, not looped.
    pub(crate) const CLICKS: &str = r#"<REAPER_PROJECT 0.1 "7.86/win64" 1796532842 0
  TEMPO 120 4 4 0
  <TEMPOENVEX
    PT 0.000000000000 120.0000000000 1 262148 0 1 0 "" 0 169 0 ABBB
    PT 4.000000000000 90.0000000000 1 262147 0 1 0 "" 0 41 0 ABB
  >
  <TRACK {E692C641-48E8-4A2D-9ED4-6C118B6EC680}
    NAME Click
    VOLPAN 0.5 0 -1 -1 1
    <FXCHAIN
      BYPASS 0 0 0
      <JS utility/volume ""
        6 0 - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -
      >
      FXID {4B82753E-DD8C-466E-90E6-F15CCAC140C0}
    >
    <ITEM
      POSITION 1
      SNAPOFFS 0
      LENGTH 6
      LOOP 1
      ALLTAKES 0
      FADEIN 1 0.5 0 1 0 0 0 1 0 0 1 0 0
      FADEOUT 1 0.25 0 1 0 0 0 1 0 0 1 0 0
      MUTE 0 0
      IGUID {B9DB360C-222B-4F85-BFD6-4AD19AC3E352}
      IID 1
      NAME "Click source"
      VOLPAN 0.5 0 1 -1
      SOFFS 0
      PLAYRATE 1 1 0 -1 0 0.0025
      CHANMODE 0
      GUID {0C9D153E-4837-42D6-988C-277200E2A729}
      <SOURCE CLICK
        AUTO 1 0
        BPM 120
        BPI 4 4
        VOL 0.5 0.25
        BEATLEN 4
        FREQ 1760 880 1
        SAMPLES "" "" "" ""
        SPLIGNORE 0 0
        SPLDEF 2 660 "" 0 ""
        SPLDEF 3 440 "" 0 ""
        PATTERN 0 169
        PATTERNSTR ABBB
        MULT 1
      >
    >
    <ITEM
      POSITION 8
      SNAPOFFS 0
      LENGTH 4
      LOOP 0
      ALLTAKES 0
      FADEIN 1 0 0 1 0 0 0 1 0 0 1 0 0
      FADEOUT 1 0 0 1 0 0 0 1 0 0 1 0 0
      MUTE 1 0
      IGUID {3F0BD81B-2523-4CF2-BDC4-E8F8DD193AD0}
      IID 2
      NAME "Click source"
      VOLPAN 1 0 1 -1
      SOFFS 0.3
      PLAYRATE 1 1 0 -1 0 0.0025
      CHANMODE 0
      GUID {660A6D4A-E267-453C-9FDC-C0A6C54D7743}
      <SOURCE CLICK
        AUTO 0 1
        BPM 90
        BPI 3 4
        VOL 0.707946 0.177828
        BEATLEN 10
        FREQ 1500 750 3
        SAMPLES "" "" "" ""
        SPLIGNORE 0 0
        SPLDEF 2 660 "" 0 ""
        SPLDEF 3 440 "" 0 ""
        PATTERN 0 33
        PATTERNSTR A.C
        MULT 1
      >
    >
  >
>
"#;

    #[test]
    fn click_sources_come_in_with_their_settings_as_reaper_saved_them() {
        use crate::click::{ClickFollow, ClickShape};
        let p = read(CLICKS, Path::new(".")).unwrap();
        let t = &p.tracks[0];
        assert_eq!(t.items.len(), 2);
        assert_eq!(t.fx.len(), 1, "the track's chain comes too");
        let (a, b) = (&t.items[0], &t.items[1]);
        assert_eq!(a.take().unwrap().name, "Click source");
        let ca = a.click_source().unwrap();
        assert_eq!((ca.follow, ca.preserve_pitch, ca.shape), (ClickFollow::Project, false, ClickShape::Sine));
        assert!(close(a.position, 1.0) && close(a.length, 6.0) && a.looped && !a.muted);
        assert!(close(a.fade_in, 0.5) && close(a.fade_out, 0.25) && (a.gain_db + 6.0206).abs() < 1e-3);
        assert!((ca.gain(0) - 0.5).abs() < 1e-4 && (ca.gain(1) - 0.25).abs() < 1e-4 && ca.length_ms == 4.0);
        assert_eq!(ca.sounds.iter().map(|s| s.pitch_hz).collect::<Vec<_>>(), [1760.0, 880.0, 660.0, 440.0]);
        let cb = b.click_source().unwrap();
        assert_eq!((cb.follow, cb.preserve_pitch, cb.shape, cb.num, cb.den, cb.pattern.as_str()), (ClickFollow::Own, true, ClickShape::Triangle, 3, 4, "A.C"));
        assert!(close(cb.bpm, 90.0) && close(b.offset, 0.3) && !b.looped && b.muted);
        assert!((cb.volume_db - ca.volume_db - 3.0206).abs() < 1e-2 && (cb.others_db + 12.0).abs() < 1e-2, "{} {}", cb.volume_db, cb.others_db);
        let map = crate::TempoMap::new(p.tempo.clone());
        let beats: Vec<f64> = ca.clicks(a, &map, 0.0, 100.0).iter().map(|c| c.at).collect();
        assert!(close(beats[0], 1.0) && close(beats[2], 2.0) && close(beats[6], 4.0) && close(beats[7], 4.0 + 2.0 / 3.0), "{beats:?}");
        let own = cb.clicks(b, &map, 0.0, 100.0);
        assert_eq!(own.iter().map(|c| c.sound).collect::<Vec<_>>(), [2], "a measure of A . C at 90 from 0.3 s in leaves the C at 1.333 s");
        assert!(close(own[0].at, 8.0 + 4.0 / 3.0 - 0.3));
    }

    /// A click source as REAPER 4 to 6 saved it, the way every one in a real project library
    /// was: a single beats field, both sounds at full level, tones at 800 and 1600 Hz, samples
    /// from another machine and the old two word pattern.
    #[test]
    fn click_sources_saved_by_older_reapers_come_in_following_the_project() {
        let p = project(
            r#"TEMPO 141 4 4
            <TRACK
              <ITEM
                POSITION 872.959452749467
                LENGTH 50.14925373134349
                LOOP 1
                FADEOUT 1 0.035 0 1 0 0
                NAME "Click source"
                VOLPAN 1 0 1 -1
                SOFFS 0
                <SOURCE CLICK
                  AUTO 1
                  BPM 141
                  BPI 4
                  VOL 1 1
                  FREQ 800 1600 1
                  BEATLEN 4
                  SAMPLES "C:\Users\anon\Documents\Click Samples\AD Click 1.wav" "C:\Users\anon\Documents\Click Samples\AD Click 2.wav"
                  PATTERN 2863311530 2863311529
                >
              >
            >"#,
        );
        let i = &p.tracks[0].items[0];
        let c = i.click_source().expect("a click source");
        assert!(close(i.position, 872.959452749467) && close(i.length, 50.14925373134349) && i.looped && close(i.fade_out, 0.035) && i.gain_db.abs() < 1e-4);
        assert_eq!((c.follow, c.num, c.den), (crate::click::ClickFollow::Project, 4, 4));
        assert!(c.gain(0) == 1.0 && c.gain(1) == 1.0 && c.sounds[0].pitch_hz == 800.0 && c.sounds[1].pitch_hz == 1600.0);
        assert_eq!(c.samples().count(), 2, "the samples are kept, and play as tones where they're missing");
        let map = crate::TempoMap::new(p.tempo.clone());
        let clicks = c.clicks(i, &map, i.position, i.position + 4.0);
        let beat = 60.0 / 141.0;
        assert!(clicks.len() >= 9 && clicks.iter().all(|k| ((k.at / beat) - (k.at / beat).round()).abs() < 1e-6), "on the project's beats");
        assert!(clicks.iter().all(|k| (k.sound == 0) == (((k.at / beat).round() as i64) % 4 == 0)), "A on each bar, B between");
    }

    #[test]
    fn take_envelopes_and_looping_come_in_on_audio_items() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 10
                LENGTH 8
                LOOP 1
                <SOURCE WAVE
                  FILE a.wav
                >
                PLAYRATE 2 1 0 -1 0 0.0025
                SOFFS 1
                <VOLENV
                  PT 0 0.5 1
                >
                <PANENV
                  PT 1 1 1
                >
                <MUTEENV
                  PT 0 0 1
                >
                <PITCHENV
                  PT 2 3 1
                >
              >
            >",
        );
        let i = &p.tracks[0].items[0];
        assert!(i.looped);
        let take = i.take().unwrap();
        let vol = take.volume.as_ref().unwrap();
        assert!(close(vol.points[0].at, 0.5) && (vol.points[0].value + 6.0206).abs() < 1e-3, "{vol:?}");
        let pan = take.pan.as_ref().unwrap();
        assert!(close(pan.points[0].at, 1.5) && pan.points[0].value == -1.0, "in the take's time, and REAPER's 1 is left: {pan:?}");
        assert_eq!(take.mute.as_ref().unwrap().points[0].value, 1.0);
        assert!(close(take.pitch.as_ref().unwrap().points[0].at, 2.5));
        let on_timeline = i.envelope(TakeEnv::Pan).unwrap();
        assert!(close(on_timeline.points[0].at, 10.5), "a second of source at double speed is half a second along: {on_timeline:?}");
    }

    #[test]
    fn a_midi_file_source_reads_the_file() {
        let dir = crate::scratch::path("daw-rpp-midi");
        std::fs::create_dir_all(&dir).unwrap();
        let mut smf = midly::Smf::new(midly::Header::new(midly::Format::SingleTrack, midly::Timing::Metrical(480.into())));
        let ev = |delta: u32, message| midly::TrackEvent { delta: delta.into(), kind: midly::TrackEventKind::Midi { channel: 0.into(), message } };
        smf.tracks.push(vec![
            ev(0, midly::MidiMessage::NoteOn { key: 60.into(), vel: 100.into() }),
            ev(480, midly::MidiMessage::NoteOff { key: 60.into(), vel: 0.into() }),
            ev(0, midly::MidiMessage::NoteOn { key: 62.into(), vel: 90.into() }),
            ev(960, midly::MidiMessage::NoteOff { key: 62.into(), vel: 0.into() }),
            midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack) },
        ]);
        smf.save(dir.join("riff.mid")).unwrap();
        let p = read(
            "<REAPER_PROJECT 0.1 \"7.0/win64\" 0
            TEMPO 120 4 4
            <TRACK
              <ITEM
                POSITION 0
                LENGTH 1.5
                SOFFS 0.5
                <SOURCE MIDI
                  FILE \"riff.mid\" 1
                >
              >
            >
            >",
            &dir,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let i = &p.tracks[0].items[0];
        let notes = i.notes().unwrap();
        assert_eq!(notes.iter().map(|n| (n.pitch, n.start, n.length)).collect::<Vec<_>>(), [(60, 0.0, 1.0), (62, 1.0, 2.0)]);
        assert!(close(i.offset, 0.5), "the item starts half a second in");
    }

    #[test]
    fn a_sub_project_plays_its_render() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 0
                LENGTH 4
                <SOURCE RPP_PROJECT
                  FILE \"song/verse.rpp\"
                >
              >
            >",
        );
        let path = p.tracks[0].items[0].audio_path().unwrap();
        assert!(path.ends_with("verse.rpp-PROX"), "{}", path.display());
        assert_eq!(proxy_of(path).unwrap().file_name().unwrap(), "verse.rpp");
        assert!(proxy_of(Path::new("a.wav")).is_none());
        let sub = Project { markers: vec![Marker::new(1.0, "=START"), Marker::new(3.0, "=END")], ..Default::default() };
        assert_eq!(proxy_span(&sub), (1.0, 3.0));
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
        assert!(p.tracks[0].items[0].played_notes(&p.tempo).len() <= 4096, "a tiny loop is kept from filling memory");
    }

    #[test]
    fn rpp_files_are_known_by_extension() {
        assert!(is_rpp(Path::new("Song.RPP")) && is_rpp(Path::new("a/b.rpp")));
        assert!(!is_rpp(Path::new("Song.rpp-bak")) && !is_rpp(Path::new("Song.daw")));
    }

    #[test]
    fn pooled_midi_copies_get_their_notes_and_share_one_pool() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 0
                LENGTH 2
                <SOURCE MIDIPOOL
                  HASDATA 1 960 QN
                  POOLEDEVTS {AAAA}
                  E 0 90 3c 60
                  E 480 80 3c 00
                  E 1440 b0 7b 00
                >
              >
              <ITEM
                POSITION 4
                LENGTH 2
                <SOURCE MIDIPOOL
                  HASDATA 1 960 QN
                  POOLEDEVTS {AAAA}
                >
              >
              <ITEM
                POSITION 8
                LENGTH 2
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  POOLEDEVTS {BBBB}
                  E 0 90 40 60
                  E 480 80 40 00
                >
              >
            >",
        );
        let items = &p.tracks[0].items;
        assert_eq!(items[0].notes(), items[1].notes(), "the copy saved without events gets the pool's");
        assert_eq!(items[1].notes().map(<[Note]>::len), Some(1));
        assert_eq!(items[0].pool(), Some(items[0].id.0));
        assert_eq!(items[1].pool(), items[0].pool());
        assert_eq!(items[2].pool(), None, "a pool of one isn't shared");
    }

    #[test]
    fn a_reversed_section_plays_backwards_from_its_end() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 1
                LENGTH 2
                SOFFS 0.5
                <SOURCE SECTION
                  LENGTH 3
                  MODE 2
                  STARTPOS 1
                  OVERLAP 0.01
                  <SOURCE WAVE
                    FILE \"a.wav\"
                  >
                >
              >
              <ITEM
                POSITION 1
                LENGTH 2
                SOFFS 0.5
                <SOURCE SECTION
                  LENGTH 3
                  MODE 1
                  STARTPOS 1
                  <SOURCE WAVE
                    FILE \"a.wav\"
                  >
                >
              >
            >",
        );
        let (back, fwd) = (&p.tracks[0].items[0], &p.tracks[0].items[1]);
        assert_eq!(back.reversed, Some(3.0));
        assert!(close(back.offset, 0.5), "into the reversed section, which starts at its end");
        assert!(back.source_key().unwrap().to_string_lossy().ends_with("a.wav#sec-1-3-0.01#rev-3"));
        assert_eq!(fwd.reversed, None);
        assert_eq!(fwd.section().map(|s| (s.start, s.length)), Some((1.0, 3.0)));
        assert!(close(fwd.offset, 0.5));
    }

    #[test]
    fn stretch_markers_keep_reapers_slopes() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 0
                LENGTH 4
                SM 0 0 0.25 + 2 1.5
                SM 4 4
                <SOURCE WAVE
                  FILE \"a.wav\"
                >
              >
            >",
        );
        let s = &p.tracks[0].items[0].stretch;
        assert_eq!(s.iter().map(|m| m.slope).collect::<Vec<_>>(), [0.25, 0.0, 0.0]);
        let w = p.tracks[0].items[0].warp().unwrap();
        assert!(w.speed_at(0.0) < w.speed_at(1.9), "it speeds up across the sloped stretch");
    }

    #[test]
    fn effect_settings_modulation_learning_and_take_effects_come_in() {
        let chunk = b64(&wrapped(1400128611, 0xFEED_5EEE, true, b"x"));
        let vst = |shown: &str| format!("<VST \"VST: Decapitator (SoundToys)\" Decapitator.dll 0 \"{shown}\" 1400128611<56535453744463646563617069746174> \"\"\n{chunk}\nPRESETNAME \"Warm\"\n>");
        let p = project(&format!(
            "<TRACK
              <FXCHAIN
                BYPASS 0 0 0
                {}
                WET 0.5
                PARMLEARN 3 2992 0
                <PROGRAMENV 2 0
                  PARAMBASE 0.25
                  LFO 1
                  LFOWT 0.5 1
                  LFOSHAPE 3
                  LFOSPEED 2 0.5
                  PLINK 1 1 4 0.1
                >
                BYPASS 0 0 0
                {}
              >
              <FXCHAIN_REC
                BYPASS 0 0 0
                {}
              >
              <ITEM
                POSITION 0
                LENGTH 2
                LOCK 1
                SNAPOFFS 0.5
                <NOTES
                  |first
                  |second
                >
                NAME a
                TKM 0.25 \"hit\" 0
                <SOURCE WAVE
                  FILE \"a.wav\"
                >
                <TAKEFX
                  BYPASS 1 0 0
                  {}
                >
              >
            >",
            vst("Grit"),
            vst("VST: Decapitator (x86) (SoundToys)"),
            vst(""),
            vst("")
        ));
        let t = &p.tracks[0];
        assert_eq!(t.fx.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Grit", "Decapitator (x86)"]);
        assert_eq!((t.fx[0].wet, t.fx[1].wet, t.fx[0].preset.as_str()), (0.5, 1.0, "Warm"));
        let m = &t.fx[0].mods[0];
        assert_eq!((m.param, m.base), (2, 0.25));
        let lfo = m.lfo.unwrap();
        assert_eq!((lfo.speed, lfo.phase, lfo.strength, lfo.shape), (2.0, 0.5, 0.5, crate::param_mod::LfoShape::from_reaper(3)));
        let link = m.link.unwrap();
        assert_eq!((link.fx, link.param, link.offset, link.scale), (t.fx[1].id, 4, 0.1, 1.0));
        let map = p.midi_maps[0];
        assert_eq!((map.target.owner, map.target.fx, map.target.param, map.control), (Some(t.id), t.fx[0].id, 3, crate::midi_map::Control::Cc { channel: 0, number: 11 }));
        assert_eq!(t.input_fx.len(), 1);
        let i = &t.items[0];
        assert_eq!((i.locked, i.snap_offset, i.notes.as_str()), (true, 0.5, "first\nsecond"));
        let take = &i.takes[0];
        assert_eq!((take.fx.len(), take.fx[0].bypass), (1, true));
        assert_eq!((take.markers[0].at, take.markers[0].name.as_str()), (0.25, "hit"));
    }

    #[test]
    fn project_and_track_settings_come_in() {
        let p = project(
            "SAMPLERATE 48000 1 0
            AUTOXFADE 0
            ZOOM 50 100 0
            CURSOR 3.5
            GRID 3199 8 0.16666666666667 8 1 0 0 0
            RENDER_RANGE 0 2 6 18 1000
            RENDER_FMT 0 1 96000
            RENDER_STEMS 0
            <RENDER_CFG
              ZXZhdxgAAQ==
            >
            MASTERHWOUT 2 0 1 0 0 0 0 -1
            <NOTES 0 2
              |Mix notes
            >
            <EXTENSIONS
              <S&M_TRACKNOTES {AAA}
                |Bass DI
              >
            >
            <TRACK
              TRACKID {AAA}
              TRACKHEIGHT 80 0
              PLAYOFFS 4800 2
              HWOUT 1028 0 0.5 0 0 0 2 -1
              MIDIOUT 65
              REC 1 1026 1 0 0 0 0
            >
            <TRACK
              PLAYOFFS 0.25 1
            >",
        );
        assert_eq!((p.sample_rate, p.auto_crossfade, p.notes.as_str()), (Some(48000), false, "Mix notes"));
        assert_eq!(p.master.outputs[0].pair, 1);
        let o = p.opened.as_deref().unwrap();
        assert_eq!((o.zoom, o.scroll, o.cursor, o.grid), (Some(50.0), Some(2.0), Some(3.5), Some((4, Some(true)))));
        let r = o.render.as_ref().unwrap();
        assert_eq!((r.bounds, r.mono, r.rate, r.format), (crate::render::Bounds::Custom { start: 2.0, end: 6.0 }, true, Some(96000), crate::render::RenderFormat::Wav24));
        assert_eq!(r.tail, 0.0, "the tail flags leave custom bounds out");
        let t = &p.tracks[0];
        assert_eq!((t.notes.as_str(), t.height, t.play_offset), ("Bass DI", Some(80.0), 0.1));
        let hw = &t.output.pairs[0];
        assert_eq!((hw.pair, hw.from, (hw.level_db + 6.02).abs() < 0.01), (2, 1, true));
        assert_eq!(t.midi_out, Some(crate::project::MidiOut { port: format!("{PORT_BY_INDEX}2"), channel: 0 }));
        assert_eq!((t.armed, &t.input, t.monitor), (true, &crate::project::Input::Audio { channel: 2, stereo: true }, true));
        assert_eq!(p.tracks[1].play_offset, 0.0, "a bypassed offset doesn't apply");
    }

    #[test]
    fn where_the_master_shows_comes_in_from_reaper_7_86s_lines() {
        let p = project("MIXERUIFLAGS 11 48 0
            MASTERTRACKVIEW 0 0.6667 0.5 0.5 0 0 0 0 0 0 0 0 0 0 1");
        assert!(p.master.hide_in_arrange && !p.master.hide_in_mixer, "REAPER's own default: the mixer only");
        let p = project("MIXERUIFLAGS 11 304 0
            MASTERTRACKVIEW 1 0.6667 0.5 0.5 0 0 0 0 0 0 0 0 0 0 1");
        assert!(!p.master.hide_in_arrange && p.master.hide_in_mixer);
        let p = project("<TRACK
            >");
        assert!(!p.master.hide_in_arrange && !p.master.hide_in_mixer, "shown where the project doesn't say");
    }

    #[test]
    fn the_master_playrate_envelope_ripple_and_spacers_come_in() {
        let p = project(
            "RIPPLE 2 6
            PLAYRATE 1.25 0 0.25 4
            <MASTERPLAYSPEEDENV
              ACT 1 -1
              VIS 1 1 1
              PT 0 1 1
              PT 37.33333333 0.496 2
              PT 41.66666667 0.05 0
              PT 44 2 5 0 0 0 0.4
            >
            <TRACK
            >
            <TRACK
              SPACER 1
            >",
        );
        let lane = p.master.automation.iter().find(|l| l.target == Target::PlayRate).unwrap();
        assert!(!lane.off);
        let pts = &lane.curve.points;
        assert_eq!(pts.iter().map(|q| q.value).collect::<Vec<_>>(), [1.0, 0.496, crate::automation::RATE_MIN, 2.0], "rates are kept to what a lane plays");
        assert_eq!(pts.iter().map(|q| q.shape).collect::<Vec<_>>(), [Shape::Square, Shape::Slow, Shape::Linear, Shape::Bezier]);
        assert_eq!(pts[3].tension, 0.4);
        assert!(p.rate_lane().is_some());
        assert!(!p.preserve_pitch);
        assert_eq!(p.opened.as_deref().unwrap().rate, Some(1.25));
        assert_eq!(p.ripple, crate::ripple::Ripple { mode: crate::ripple::Mode::AllTracks, lanes: true, edges: true, ..Default::default() });
        assert_eq!((p.tracks[0].spacer, p.tracks[1].spacer), (None, Some(crate::project::SPACER_H)));

        let p = project(
            "RIPPLE 1 0
            PLAYRATE 1 1 0.25 4
            <MASTERPLAYSPEEDENV
              ACT 0 -1
              VIS 0 1 1
              PT 0 1 0
            >",
        );
        assert!(p.master.automation.is_empty(), "REAPER's unused playrate envelope stays out");
        assert!(p.preserve_pitch && p.opened.is_none());
        assert_eq!(p.ripple.mode, crate::ripple::Mode::PerTrack);
    }

    #[test]
    fn bezier_points_keep_their_tension() {
        let p = project(
            "<TRACK
              <PANENV2
                PT 0 1 5 0 0 0 0.6
                PT 2 0.5 0
              >
            >",
        );
        let pt = p.tracks[0].automation[0].curve.points[0];
        assert_eq!((pt.shape, pt.tension), (crate::curve::Shape::ReaperBezier, 0.6));
    }

    /// Automation items as REAPER 7.86 saved them at 60 bpm: on a volume envelope with fader
    /// scaling, -6 dB then +6 dB a second apart; on pan and width, 0.5 then -0.5. Then the
    /// second item of a pool placed with an offset, rate, baseline and amplitude and not
    /// looping.
    #[test]
    fn live_midi_and_pooled_send_automation_survive_without_source_items() {
        let p = project("TEMPO 60 4 4 0
            <POOLEDENV
              ID 1
              SRCLEN 4
              PPT 0 0.75 0 0 0
              PPT 1 0.25 0 0 0
            >
            <TRACK
            >
            <TRACK
              AUXRECV 0 0 1 0 0 0 0 0 0 -1:U 0 -1 ''
              <AUXPANENV
                POOLEDENVINST 1 2 4 0 1 0 0.5 1 1 0 0 1 0 0 0.012 0 1
              >
            >");
        let t = &p.tracks[0];
        assert_eq!(t.sends[0].signal, SendSignal::Both);
        assert_eq!(t.automation[0].target, Target::SendPan { send: t.sends[0].id });
        assert_eq!(t.automation[0].items.len(), 1);
    }

    #[test]
    fn disabled_item_only_envelopes_stay_off_after_reopening() {
        let p = project("TEMPO 60 4 4 0
            <POOLEDENV
              ID 1
              SRCLEN 4
              PPT 0 0.75 0 0 0
            >
            <TRACK
              <PANENV2
                ACT 0 -1
                POOLEDENVINST 1 2 4 0 1 0 0.5 1 1 0 0 1
              >
            >");
        let mut q = crate::file::from_str(&crate::file::to_string(&p).unwrap()).unwrap();
        let lane = &mut q.tracks[0].automation[0];
        assert!(lane.off);
        assert_eq!(lane.value_at(3.0), None);
        lane.off = false;
        assert_eq!(lane.value_at(3.0), Some(-0.5));
    }

    #[test]
    fn automation_items_place_their_pooled_patterns() {
        let p = project(
            "TEMPO 60 4 4 0
            <POOLEDENV
              ID 1
              SRCLEN 4
              PPT 0 0.6947307965 0 0 0
              PPT 1 1 0 0 0
            >
            <POOLEDENV
              ID 2
              SRCLEN 4
              PPT 0 0.75 0 0 0
              PPT 1 0.25 0 0 0
            >
            <POOLEDENV
              ID 3
              SRCLEN 4
              PPT 0 0.75 0 0 0
              PPT 1 0.25 0 0 0
            >
            <TRACK
              <VOLENV2
                EGUID {2D65D381-F6E5-4DA7-8938-CBF65645B03E}
                ACT 1 -1
                VIS 1 1 1
                LANEHEIGHT 0 0
                ARM 1
                DEFSHAPE 0 -1 -1
                VOLTYPE 1
                POOLEDENVINST 1 2 4 0 1 0 0.5 1 1 0 0 1 0 0 0.012 0 1
                POOLEDENVINST 1 5 3 0.5 2 1 0.25 -0.5 0 0 0 2 0 0 0.012 0 1
                POOLEDENVINST 9 20 1 0 1 0 0.5 1 1 0 0 3 0 0 0.012 0 1
                PT 0 1 0
              >
              <PANENV2
                ACT 1 -1
                POOLEDENVINST 2 2 4 0 1 0 0.5 1 1 0 0 2 0 0 0.012 0 1
              >
              <WIDTHENV2
                ACT 1 -1
                POOLEDENVINST 3 2 4 0 1 1 0.5 1 1 0 0 3 0 0 0.012 0 1
              >
            >",
        );
        let lanes = &p.tracks[0].automation;
        let lane = |t: Target| lanes.iter().find(|l| l.target == t).unwrap();
        let vol = lane(Target::Volume);
        assert_eq!(vol.items.len(), 2, "an item whose pool is missing is left out");
        let (a, b) = (&vol.items[0], &vol.items[1]);
        assert_eq!((a.position, a.length, a.span, a.once, a.pool), (2.0, 4.0, 4.0, false, Some(1)), "quarter notes at 60 bpm are seconds");
        let ends = |c: &Curve| (c.points[0].at, c.points[0].value, c.points.last().unwrap().at, c.points.last().unwrap().value);
        let (t0, v0, t1, v1) = ends(&a.pattern);
        assert!(close(t0, 0.0) && close(t1, 1.0));
        assert!((v0 + 6.02).abs() < 0.01 && (v1 - 6.02).abs() < 0.01, "{v0} {v1}: along the fader to +6 dB");
        assert_eq!((b.position, b.length, b.offset, b.rate, b.baseline, b.amplitude, b.once), (5.0, 3.0, 0.5, 2.0, 0.25, -0.5, true));
        let (_, pan0, _, pan1) = ends(&lane(Target::Pan).items[0].pattern);
        assert_eq!((pan0, pan1), (-0.5, 0.5), "REAPER's 0.5 is half left, flipped as the lane's points are");
        let (_, w0, _, w1) = ends(&lane(Target::Width).items[0].pattern);
        assert_eq!((w0, w1), (0.5, -0.5));
        let p = project(
            "TEMPO 120 4 4 0
            <POOLEDENV
              ID 1
              SRCLEN 4
              PPT 2 0.001172643 0 0 0
            >
            <TRACK
              <VOLENV2
                VOLTYPE 1
                POOLEDENVINST 1 1 2 0 1 0 0.5 1 1 0 0 1 0 0 0.012 0 1
              >
            >",
        );
        let a = &p.tracks[0].automation[0].items[0];
        assert_eq!((a.span, a.pattern.points[0].at), (2.0, 1.0), "at 120 bpm a quarter note is half a second");
    }

    /// A parameter link and two MIDI learns as REAPER 7.86 saved them: ReaComp's ratio
    /// following half of ReaEQ's third parameter plus 0.1, and ReaEQ's first two parameters on
    /// CC 7 of channel 2 and note 60 of channel 1.
    #[test]
    fn reapers_parameter_links_and_learned_controls_come_in() {
        let p = project(
            "<TRACK
              <FXCHAIN
                SHOW 0
                LASTSEL 0
                DOCKED 0
                BYPASS 0 0 0
                <VST \"VST: ReaEQ (Cockos)\" reaeq.dll 0 \"\" 1919247729<56535472656571726561657100000000> \"\"
                  cWVlcu5e7f4CAAAAAQAAAAAAAAACAAAAAAAAAAIAAAABAAAAAAAAAAIAAAAAAAAAzQAAAAEAAAAAABAA
                  IQAAAAUAAAAAAAAAAQAAAAAAAAAAAFlAAAAAAAAA8D+amZmZmZnpPwEIAAAAAQAAAAAAAAAAwHJAAAAAAAAA8D8AAAAAAAAAQAEIAAAAAQAAAAAAAAAAQI9AAAAAAAAA
                  8D8AAAAAAAAAQAEBAAAAAQAAAAAAAAAAiLNAAAAAAAAA8D+amZmZmZnpPwEEAAAAAAAAAAAAAAAAAFlAAAAAAAAA8D8AAAAAAAAAQAEBAAAAAQAAAAAAAAAAAPA/AAAA
                  AAAAAAAAAAAAAgABAA==
                  AAAQAAAA
                >
                MULTIFXLINK 0
                FLOATPOS 0 0 0 0
                FXID {816AC5C9-B937-470C-B2E5-9A1E4C27EFB1}
                PARMLEARN 0:_Freq_Low_Shelf 1969 0
                PARMLEARN 1:_Gain_Low_Shelf 81040 0
                WAK 0 0
                BYPASS 0 0 0
                <VST \"VST: ReaComp (Cockos)\" reacomp.dll 0 \"\" 1919247213<5653547265636D726561636F6D700000> \"\"
                  bWNlcu9e7f4EAAAAAQAAAAAAAAACAAAAAAAAAAQAAAAAAAAACAAAAAAAAAACAAAAAQAAAAAAAAACAAAAAAAAAFwAAAAAAAAAAAAQAA==
                  776t3g3wrd4AAIA/zczMPqabxDsK16M8AAAAAAAAAAAAAIA/AAAAAAAAAAAAAAAAnNEHMwAAgD8AAAAAzcxMPQAAAAAAAAAAAAAAAAAAgD4AAAAAAAAAAAAAAAA=
                  AAAQAAAA
                >
                MULTIFXLINK 0
                FLOATPOS 0 0 0 0
                FXID {52CCB10B-1D69-4219-BECC-9B0233F3D30A}
                <PROGRAMENV 1:_Ratio 0 \"Ratio / ReaComp\"
                  PARAMBASE 0.25
                  LFO 0
                  LFOWT 1 1
                  AUDIOCTL 0
                  AUDIOCTLWT 1 1
                  PLINK 0.5 0:-1 2:_BW_Low_Shelf 0.1 \"\"
                >
                WAK 0 0
              >
            >",
        );
        let t = &p.tracks[0];
        let m = &t.fx[1].mods[0];
        assert_eq!((m.param, m.on, m.base, m.lfo.is_some(), m.audio.is_some()), (1, true, 0.25, false, false));
        let l = m.link.as_ref().unwrap();
        assert_eq!((l.fx, l.param, l.scale, l.offset), (t.fx[0].id, 2, 0.5, 0.1));
        let maps: Vec<_> = p.midi_maps.iter().map(|m| (m.target.owner, m.target.fx, m.target.param, m.control)).collect();
        assert_eq!(maps, [(Some(t.id), t.fx[0].id, 0, crate::midi_map::Control::Cc { channel: 1, number: 7 })], "a learned note isn't a continuous control");
    }

    /// Take markers on a MIDI take as REAPER 7.86 saved them: one colored, one with a name of
    /// two words.
    #[test]
    fn reapers_take_markers_come_in() {
        let p = project(
            "<TRACK
              <ITEM
                POSITION 0
                LENGTH 4
                NAME \"\"
                GUID {1D483AF9-CF02-4165-AFE3-0269A33109FA}
                TKM 0.5 Verse 16777471 0
                TKM 1.25 \"two words\" 0 0
                <SOURCE MIDI
                  HASDATA 1 960 QN
                  E 0 90 3c 64
                  E 960 80 3c 00
                  E 6720 b0 7b 00
                >
              >
            >",
        );
        let m = &p.tracks[0].items[0].take().unwrap().markers;
        assert_eq!(m.iter().map(|m| (m.at, m.name.as_str())).collect::<Vec<_>>(), [(0.5, "Verse"), (1.25, "two words")]);
        assert_eq!((m[0].color, m[1].color), (Some(crate::project::Rgb(0xFF0000)), None), "red, as ColorToNative(255, 0, 0) gave it");
    }

    /// A track frozen to stereo as REAPER 7.86 saved it: the empty chain and the render in the
    /// track, the chain and the original item kept in `FREEZE`.
    #[test]
    fn a_frozen_track_keeps_its_render_and_plays_it() {
        let p = project(
            "<TRACK
              NCHAN 2
              FX 1
              <FXCHAIN
                SHOW 0
                LASTSEL 0
                DOCKED 0
              >
              <FREEZE 0
                <FXCHAIN
                  SHOW 0
                  LASTSEL 0
                  DOCKED 0
                  BYPASS 0 0 0
                  <VST \"VSTi: ReaSynth (Cockos)\" reasynth.dll 0 \"\" 1919251321<5653547265737972656173796E746800> \"\"
                    eXNlcu9e7f4AAAAAAgAAAAEAAAAAAAAAAgAAAAAAAABEAAAAAAAAAAAAEAA=
                    776t3g3wrd6mm8Q7F7fROgAAAAAAAAAAAAAAAM5NAD/pZ4g9AAAAAAAAAD8AAIA/AACAPwAAAD8AAAAAAAAAAAAAAAA=
                    AAAQAAAA
                  >
                  MULTIFXLINK 0
                  FLOATPOS 0 0 0 0
                  FXID {9CFC1B67-81A8-4A96-9505-F6E69911C252}
                  WAK 0 0
                >
                <ITEM {5D149B4A-B2A2-4C26-9F20-A34B1AA3D516}
                  POSITION 0
                  SNAPOFFS 0
                  LENGTH 4
                  LOOP 1
                  NAME \"\"
                  <SOURCE MIDI
                    HASDATA 1 960 QN
                    E 0 90 3c 64
                    E 960 80 3c 00
                    E 6720 b0 7b 00
                  >
                >
              >
              <ITEM
                POSITION 0
                SNAPOFFS 0
                LENGTH 5
                LOOP 0
                FREEZE 0 5 0
                LOCK 1
                NAME \"Freeze 1\"
                <SOURCE WAVE
                  FILE \"C:\\Media\\reaper_freeze.wav\"
                >
              >
            >",
        );
        let t = &p.tracks[0];
        let f = t.frozen.as_ref().unwrap();
        assert_eq!((f.path.as_path(), f.start, f.length), (Path::new("C:\\Media\\reaper_freeze.wav"), 0.0, 5.0));
        assert_eq!((t.items.len(), t.items[0].notes().map(<[Note]>::len), t.items[0].length), (1, Some(1), 4.0));
        assert_eq!((t.fx.len(), t.fx[0].name.as_str()), (1, "ReaSynth"));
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
                let lanes: Vec<String> = t.automation.iter().map(|l| format!("{:?}{}", l.target, if l.normalized { "?" } else { "" })).collect();
                let takes = t.items.iter().map(|i| i.envelopes().count()).sum::<usize>();
                println!("{}{} {:.1} dB, {} items ({} notes, {} files missing, {} take envelopes), {} sends, fx: {}, lanes: {}", "  ".repeat(depth + 1), t.name, t.volume_db, t.items.len(), midi, missing, takes, t.sends.len(), fx.join(", "), lanes.join(" "));
            }
            println!("  master {:.1} dB, fx: {}, {} groups", p.master.volume_db, p.master.fx.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "), p.groups.len());
        }
    }
}
