//! What a render writes: which stretch of time, which tracks, and in what format, planned out
//! as the files to make.

use crate::fx::Shaping;
use crate::project::{ItemId, Project, TrackId};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RenderSpec {
    #[serde(default)]
    pub bounds: Bounds,
    /// Render the whole mix through the master.
    #[serde(default = "crate::serde_util::yes")]
    pub mix: bool,
    /// Tracks to render a stem each for, as `stem_sound` says.
    #[serde(default)]
    pub stems: Vec<TrackId>,
    /// How much of the mix each stem keeps.
    #[serde(default)]
    pub stem_sound: StemSound,
    /// Write a stem whose track plays only mono audio as a mono file, as REAPER's "Tracks with
    /// only mono media to mono files" does. Its plugins and pan aren't looked at.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono_media: bool,
    /// Put the stems in one multichannel file (WAV, FLAC or AIFF) for each span, one or two
    /// channels each in the order of `stems`, instead of a file each.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_file: bool,
    #[serde(default)]
    pub format: RenderFormat,
    /// Kbit/s for MP3, AAC, Ogg Vorbis and Opus; none takes the format's usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    /// The sample rate written, resampled from the project's; none keeps the project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<u32>,
    /// Fold the stereo down to one channel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    /// Write every channel the master carries in the mix's file (WAV, FLAC to 8 channels, or
    /// AIFF), as REAPER's render channel count past two. Off, the mix is the master's first
    /// pair.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_channels: bool,
    /// Seconds rendered past the end, for reverb and release tails.
    #[serde(default = "tail")]
    pub tail: f64,
    /// Bring each file to a level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalise: Option<Normalise>,
    /// Hold the true peak under this many dBTP with a brickwall limiter, after normalising.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f32>,
    /// Add dither when writing 16 or 24 bit samples.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dither: bool,
    #[serde(default)]
    pub shaping: Shaping,
    /// Seconds each file fades in from silence and out to it.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_in: f64,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub fade_out: f64,
    /// Tags written into the files.
    #[serde(default)]
    pub metadata: Metadata,
    /// Write the markers and regions inside the render as cue points (WAV).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cues: bool,
    /// Put the rendered files on new tracks where they were rendered from.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_to_project: bool,
    /// Number new files rather than replace ones already there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_existing: bool,
    /// Measure each file's levels without writing anything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// The items `Items` bounds render, each to a file of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ItemId>,
}

fn tail() -> f64 {
    1.0
}

impl Default for RenderSpec {
    fn default() -> Self {
        RenderSpec {
            bounds: Bounds::Project,
            mix: true,
            stems: Vec::new(),
            stem_sound: StemSound::default(),
            mono_media: false,
            one_file: false,
            format: RenderFormat::default(),
            bitrate: None,
            rate: None,
            mono: false,
            all_channels: false,
            tail: tail(),
            normalise: None,
            limit: None,
            dither: false,
            shaping: Shaping::default(),
            fade_in: 0.0,
            fade_out: 0.0,
            metadata: Metadata::default(),
            cues: false,
            add_to_project: false,
            keep_existing: false,
            dry_run: false,
            items: Vec::new(),
        }
    }
}

impl RenderSpec {
    /// The bit rate lossy formats encode at.
    pub fn kbps(&self) -> u32 {
        self.bitrate.unwrap_or(self.format.default_kbps())
    }

    /// How many channels the mix of `project` is written with: every one its master carries
    /// when asked and the format holds them, or the first pair.
    pub fn mix_channels(&self, project: &Project) -> usize {
        let wide = project.master.pairs() as usize * 2;
        let most = if matches!(self.format, RenderFormat::Flac16 | RenderFormat::Flac24) { 8 } else { wide };
        if self.all_channels && !self.mono && self.format.holds_many_channels() && wide > 2 { wide.min(most) } else { 2 }
    }
}

/// How much of the mix a stem keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StemSound {
    /// The track soloed through its folder, sends and the master, as it sounds in the mix.
    #[default]
    ThroughMaster,
    /// As the track sends it on, after its effects, fader and pan: a folder with its children,
    /// without its sends, its own folder or the master. Every such stem renders in one pass.
    Track,
    /// The track's items alone: no effects, fader, pan, sends, automation, folder or master.
    /// An instrument still plays its notes, with nothing after it.
    Raw,
}

impl StemSound {
    pub const ALL: [StemSound; 3] = [StemSound::ThroughMaster, StemSound::Track, StemSound::Raw];

    pub fn label(self) -> &'static str {
        match self {
            StemSound::ThroughMaster => "Through the master",
            StemSound::Track => "Track output, one pass",
            StemSound::Raw => "Raw, no effects or mixing",
        }
    }
}

/// How a file is brought to a level.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Normalise {
    pub measure: Measure,
    /// The level aimed at: dBFS for peaks and RMS, LUFS for loudness.
    pub target: f32,
    /// Only turn down what is over the target, never up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_louder: bool,
    /// Give every file the gain the first one (the mix, when it's rendered) needs, so stems
    /// still add up to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub together: bool,
}

/// What normalising measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    #[default]
    Peak,
    TruePeak,
    /// Integrated loudness, EBU R128.
    Lufs,
    /// The loudest short-term (3 s) loudness.
    ShortTerm,
    /// The loudest momentary (400 ms) loudness.
    Momentary,
    Rms,
}

impl Measure {
    pub const ALL: [Measure; 6] = [Measure::Lufs, Measure::ShortTerm, Measure::Momentary, Measure::Peak, Measure::TruePeak, Measure::Rms];

    pub fn label(self) -> &'static str {
        match self {
            Measure::Peak => "Peak",
            Measure::TruePeak => "True peak",
            Measure::Lufs => "Loudness (LUFS-I)",
            Measure::ShortTerm => "Loudest short-term (LUFS-S)",
            Measure::Momentary => "Loudest momentary (LUFS-M)",
            Measure::Rms => "RMS",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Measure::Peak | Measure::Rms => "dBFS",
            Measure::TruePeak => "dBTP",
            _ => "LUFS",
        }
    }
}

/// Tags a render writes into its files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Metadata {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub year: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl Metadata {
    /// The tags set, by their common names, for a file named `title` when none is given.
    pub fn tags(&self, title: &str) -> Vec<(&'static str, String)> {
        let title = if self.title.trim().is_empty() { title.to_string() } else { self.title.clone() };
        [("title", title), ("artist", self.artist.clone()), ("album", self.album.clone()), ("genre", self.genre.clone()), ("date", self.year.clone()), ("comment", self.comment.clone())]
            .into_iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .collect()
    }
}

/// The stretch of time a render covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Bounds {
    /// From the start to the end of the last item.
    #[default]
    Project,
    /// Between the loop points.
    Loop,
    /// Each region as its own file.
    Regions,
    /// Each region that overlaps two times in seconds, such as a time selection, as its own file.
    RegionsIn { start: f64, end: f64 },
    /// Between two times in seconds, such as a time selection.
    Range { start: f64, end: f64 },
    /// Each of the spec's `items` as a file of its own, through its track's effects, sends
    /// and the master, with the track's other items muted. The mix and stems don't apply.
    Items,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderFormat {
    Wav16,
    #[default]
    Wav24,
    Wav32,
    Flac16,
    Flac24,
    Aiff16,
    Aiff24,
    Mp3,
    /// AAC in an .m4a file.
    Aac,
    Ogg,
    Opus,
    /// Video with the timeline's pictures, H.264 and AAC.
    Mp4,
    Mov,
    Mkv,
}

impl RenderFormat {
    pub const ALL: [RenderFormat; 14] = [Self::Wav16, Self::Wav24, Self::Wav32, Self::Flac16, Self::Flac24, Self::Aiff16, Self::Aiff24, Self::Mp3, Self::Aac, Self::Ogg, Self::Opus, Self::Mp4, Self::Mov, Self::Mkv];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav16 | Self::Wav24 | Self::Wav32 => "wav",
            Self::Flac16 | Self::Flac24 => "flac",
            Self::Aiff16 | Self::Aiff24 => "aiff",
            Self::Mp3 => "mp3",
            Self::Aac => "m4a",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
            Self::Mp4 => "mp4",
            Self::Mov => "mov",
            Self::Mkv => "mkv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wav16 => "WAV 16-bit",
            Self::Wav24 => "WAV 24-bit",
            Self::Wav32 => "WAV 32-bit float",
            Self::Flac16 => "FLAC 16-bit",
            Self::Flac24 => "FLAC 24-bit",
            Self::Aiff16 => "AIFF 16-bit",
            Self::Aiff24 => "AIFF 24-bit",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Ogg => "Ogg Vorbis",
            Self::Opus => "Opus",
            Self::Mp4 => "MP4 video",
            Self::Mov => "MOV video",
            Self::Mkv => "MKV video",
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Mov | Self::Mkv)
    }

    /// Whether it's encoded at a bit rate.
    pub fn is_lossy(self) -> bool {
        matches!(self, Self::Mp3 | Self::Aac | Self::Ogg | Self::Opus) || self.is_video()
    }

    /// The bits of each integer sample, which dither suits; none for float and lossy.
    pub fn bits(self) -> Option<u8> {
        match self {
            Self::Wav16 | Self::Flac16 | Self::Aiff16 => Some(16),
            Self::Wav24 | Self::Flac24 | Self::Aiff24 => Some(24),
            _ => None,
        }
    }

    /// The rate a file of this format is written at when `wanted` is asked for: Opus is
    /// always 48 kHz and MP3 goes no higher.
    pub fn rate_for(self, wanted: u32) -> u32 {
        match self {
            Self::Opus => 48_000,
            Self::Mp3 if wanted > 48_000 => if wanted.is_multiple_of(11_025) { 44_100 } else { 48_000 },
            Self::Mp3 if wanted < 32_000 => 32_000,
            _ => wanted,
        }
    }

    pub fn default_kbps(self) -> u32 {
        match self {
            Self::Mp3 => 320,
            Self::Opus => 192,
            _ => 256,
        }
    }

    /// The bit rates offered for it.
    pub fn bitrates(self) -> &'static [u32] {
        match self {
            Self::Mp3 => &[128, 160, 192, 256, 320],
            Self::Opus => &[64, 96, 128, 160, 192, 256],
            Self::Aac | Self::Ogg => &[128, 160, 192, 256, 320],
            _ => &[],
        }
    }

    /// Whether the file can hold cue points.
    /// Whether a file of this format can hold more than two channels.
    pub fn holds_many_channels(self) -> bool {
        matches!(self, Self::Wav16 | Self::Wav24 | Self::Wav32 | Self::Flac16 | Self::Flac24 | Self::Aiff16 | Self::Aiff24)
    }

    pub fn takes_cues(self) -> bool {
        matches!(self, Self::Wav16 | Self::Wav24 | Self::Wav32)
    }

    /// The format a file name asks for, keeping `bits` for WAV, FLAC and AIFF.
    pub fn from_extension(ext: &str, fallback: RenderFormat) -> Option<RenderFormat> {
        let deep = matches!(fallback.bits(), Some(24)) || fallback == Self::Wav32;
        Some(match ext.to_ascii_lowercase().as_str() {
            "wav" if fallback.extension() == "wav" => fallback,
            "wav" => if deep { Self::Wav24 } else { Self::Wav16 },
            "flac" if fallback.extension() == "flac" => fallback,
            "flac" => if deep { Self::Flac24 } else { Self::Flac16 },
            "aif" | "aiff" if fallback.extension() == "aiff" => fallback,
            "aif" | "aiff" => if deep { Self::Aiff24 } else { Self::Aiff16 },
            "mp3" => Self::Mp3,
            "m4a" | "aac" => Self::Aac,
            "ogg" => Self::Ogg,
            "opus" => Self::Opus,
            "mp4" => Self::Mp4,
            "mov" => Self::Mov,
            "mkv" => Self::Mkv,
            _ => return None,
        })
    }
}

/// When a render was started, for the `$date` and `$time` wildcards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    /// As YYYY-MM-DD.
    pub date: String,
    /// As HH-MM.
    pub time: String,
}

/// The wildcards a render's name can hold, and what each becomes.
pub const WILDCARDS: [(&str, &str); 10] = [
    ("$project", "the project's name"),
    ("$track", "the stem's track, or Master"),
    ("$tracknumber", "the stem's track number"),
    ("$region", "the region's name"),
    ("$regionnumber", "the region's number"),
    ("$item", "the item's take"),
    ("$index", "the file's number in this render"),
    ("$date", "today, as 2026-12-04"),
    ("$time", "the time, as 14-30"),
    ("$bpm", "the song's tempo"),
];

/// One file a render writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
    /// The track soloed for a stem, or none for the mix.
    pub solo: Option<TrackId>,
    /// The only item heard on the soloed track.
    pub item: Option<ItemId>,
    /// How much of the mix the stem keeps.
    pub sound: StemSound,
    /// Stems written together into this one multichannel file, in channel order.
    pub tracks: Vec<TrackId>,
}

impl Job {
    /// `project` as this file hears it: its track soloed, and only its item on that track.
    pub fn project(&self, project: &Project) -> Project {
        if self.item.is_none() && self.sound == StemSound::Track && (self.solo.is_some() || !self.tracks.is_empty()) {
            let mut p = project.clone();
            for t in &mut p.tracks {
                t.solo = false;
            }
            return p;
        }
        let mut p = match (self.solo, self.sound) {
            (Some(id), StemSound::Raw) => {
                let tracks = project.tracks.iter().filter(|t| t.id == id).map(|t| crate::project::Track {
                    solo: true,
                    items: t.items.clone(),
                    fx: t.fx.iter().filter(|s| s.plays_notes() && !s.bypass).cloned().collect(),
                    parent: None,
                    sends: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    mute: false,
                    listen_mute: false,
                    frozen: None,
                    output: Default::default(),
                    plugin_out: None,
                    polarity: false,
                    pan_mode: Default::default(),
                    pan_law: Some(crate::strip::PanLaw::Flat),
                    parent_send: true,
                    ..t.shell()
                });
                let master = crate::project::Master { fx: Vec::new(), volume_db: 0.0, pan: 0.0, outputs: project.master.outputs.clone(), ..Default::default() };
                project.with(tracks.collect(), master)
            }
            _ => soloed(project, self.solo),
        };
        if let Some(id) = self.item {
            for t in p.tracks.iter_mut().filter(|t| Some(t.id) == self.solo) {
                for i in &mut t.items {
                    i.muted |= i.id != id;
                }
            }
        }
        p
    }
}

/// What a file's name is made from.
struct Names<'a> {
    track: Option<(&'a str, usize)>,
    /// A stem's file, whose track's name is added when the pattern doesn't place it.
    stem: bool,
    region: Option<(&'a str, usize)>,
    item: Option<&'a str>,
}

/// `pattern` with its wildcards filled in. A stem's track and a region's name are added after a
/// dash when the pattern doesn't place them, so every file is told apart.
fn expand(pattern: &str, project: &Project, n: &Names, index: usize, stamp: &Stamp) -> String {
    let track = n.track.map_or("Master".to_string(), |(t, _)| t.to_string());
    let vars: [(&str, String); 10] = [
        ("$tracknumber", n.track.map_or(String::new(), |(_, k)| k.to_string())),
        ("$regionnumber", n.region.map_or(String::new(), |(_, k)| k.to_string())),
        ("$project", project.name.clone()),
        ("$track", track),
        ("$region", n.region.map_or(String::new(), |(r, _)| r.to_string())),
        ("$item", n.item.unwrap_or_default().to_string()),
        ("$index", index.to_string()),
        ("$date", stamp.date.clone()),
        ("$time", stamp.time.clone()),
        ("$bpm", format!("{}", (project.tempo.bpm * 100.0).round() / 100.0)),
    ];
    let mut name = pattern.to_string();
    for (k, v) in &vars {
        name = name.replace(k, &clean(v));
    }
    for (part, wildcard) in [(n.region.map(|r| r.0), "$region"), (n.track.filter(|_| n.stem).map(|t| t.0), "$track"), (n.item, "$item")] {
        if let Some(part) = part
            && !pattern.contains(wildcard)
        {
            name.push_str(" - ");
            name.push_str(&clean(part));
        }
    }
    let name = clean(&name);
    if name.is_empty() { "Render".into() } else { name }
}

/// A path in `dir` named `name` that no other file of this render takes, nor, with `keep`, any
/// file already there.
fn free(dir: &Path, name: &str, ext: &str, used: &mut std::collections::HashSet<PathBuf>, keep: bool) -> PathBuf {
    let mut path = dir.join(format!("{name}.{ext}"));
    let mut n = 2;
    while used.contains(&path) || (keep && path.exists()) {
        path = dir.join(format!("{name} ({n}).{ext}"));
        n += 1;
    }
    used.insert(path.clone());
    path
}

/// A stretch to render: its region's name and number if it's one, its start and end.
type Span = (Option<(String, usize)>, f64, f64);

/// The files `spec` makes from `project`, named from `base`: its folder, and a file name (whose
/// extension is replaced) that may hold [`WILDCARDS`].
pub fn plan(project: &Project, spec: &RenderSpec, base: &Path, stamp: &Stamp) -> Result<Vec<Job>, String> {
    if spec.bounds == Bounds::Items {
        return plan_items(project, spec, base, stamp);
    }
    let spans: Vec<Span> = match spec.bounds {
        Bounds::Project => vec![(None, 0.0, project.end())],
        Bounds::Loop if project.has_loop() => vec![(None, project.loop_range.0, project.loop_range.1)],
        Bounds::Loop => return Err("there are no loop points".into()),
        Bounds::Regions if project.regions.is_empty() => return Err("there are no regions".into()),
        Bounds::Regions | Bounds::RegionsIn { .. } => {
            let within = |r: &crate::project::Region| match spec.bounds {
                Bounds::RegionsIn { start, end } => r.end > start && r.start < end,
                _ => true,
            };
            let spans: Vec<Span> = project.regions.iter().enumerate().filter(|(_, r)| within(r)).map(|(k, r)| (Some((if r.name.trim().is_empty() { format!("Region {}", k + 1) } else { r.name.clone() }, k + 1)), r.start, r.end)).collect();
            if spans.is_empty() {
                return Err("no region is in the time selection".into());
            }
            spans
        }
        Bounds::Range { start, end } => vec![(None, start.max(0.0), end)],
        Bounds::Items => Vec::new(),
    };
    if let Some((_, a, b)) = spans.iter().find(|(_, a, b)| b <= a) {
        return Err(format!("nothing to render between {a:.2} s and {b:.2} s"));
    }
    let mut who: Vec<Option<(String, usize, TrackId)>> = Vec::new();
    if spec.mix {
        who.push(None);
    }
    for &id in &spec.stems {
        let k = project.tracks.iter().position(|t| t.id == id).ok_or_else(|| format!("no track {}", id.0))?;
        who.push(Some((project.tracks[k].name.clone(), k + 1, id)));
    }
    if who.is_empty() {
        return Err("choose the mix or some tracks to render".into());
    }
    if spec.one_file && !spec.stems.is_empty() {
        if !spec.format.holds_many_channels() {
            return Err("one multichannel file needs WAV, FLAC or AIFF".into());
        }
        who.retain(Option::is_none);
        who.push(Some(("Stems".into(), 0, spec.stems[0])));
    }
    let pattern = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "$project".into());
    let dir = base.parent().unwrap_or(Path::new(""));
    let mut jobs = Vec::new();
    let mut used = std::collections::HashSet::new();
    for (span, start, end) in &spans {
        for track in &who {
            let names = Names { track: track.as_ref().map(|(n, k, _)| (n.as_str(), *k)), stem: track.is_some(), region: span.as_ref().map(|(n, k)| (n.as_str(), *k)), item: None };
            let name = expand(&pattern, project, &names, jobs.len() + 1, stamp);
            let path = free(dir, &name, spec.format.extension(), &mut used, spec.keep_existing);
            let solo = track.as_ref().map(|t| t.2);
            let tracks = if track.is_some() && spec.one_file { spec.stems.clone() } else { Vec::new() };
            jobs.push(Job { path, start: *start, end: *end, solo: solo.filter(|_| tracks.is_empty()), item: None, sound: spec.stem_sound, tracks });
        }
    }
    Ok(jobs)
}

/// Whether all `track` plays is one channel, as REAPER's "only mono media" asks: it has items,
/// none of them MIDI, and each is a mono file (`channels` gives a file's), plays one channel of
/// its file, or is on a mono track. With `children`, the tracks in its folder count too; with
/// `item`, only that item.
pub fn mono_media(project: &Project, track: TrackId, children: bool, item: Option<ItemId>, channels: impl Fn(&crate::Item) -> usize) -> bool {
    let routing = project.routing();
    let mut any = false;
    for t in project.tracks.iter().filter(|t| t.id == track || (children && routing.is_ancestor(track, t.id))) {
        for i in t.items.iter().filter(|i| t.plays(i) && item.is_none_or(|id| i.id == id)) {
            if i.audio_path().is_none() || !(t.mono || i.channels.is_mono() || channels(i) == 1) {
                return false;
            }
            any = true;
        }
    }
    any
}

impl Job {
    /// Whether this file is a stem written as mono for `spec`'s `mono_media`.
    pub fn mono_media(&self, project: &Project, spec: &RenderSpec, channels: impl Fn(&crate::Item) -> usize) -> bool {
        spec.mono_media && self.solo.is_some_and(|t| mono_media(project, t, self.sound != StemSound::Raw, self.item, channels))
    }
}

/// A file for each of the spec's items, named after its take.
fn plan_items(project: &Project, spec: &RenderSpec, base: &Path, stamp: &Stamp) -> Result<Vec<Job>, String> {
    if spec.items.is_empty() {
        return Err("select an item to render".into());
    }
    let pattern = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "$project".into());
    let dir = base.parent().unwrap_or(Path::new(""));
    let mut used = std::collections::HashSet::new();
    let mut jobs = Vec::new();
    for &id in &spec.items {
        let (k, track, item) = project.tracks.iter().enumerate().find_map(|(k, t)| Some((k, t, t.items.iter().find(|i| i.id == id)?))).ok_or_else(|| format!("no item {}", id.0))?;
        if item.length <= 0.0 {
            return Err(format!("item {} is empty", id.0));
        }
        let take = item.take().map(|t| t.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| track.name.clone());
        let names = Names { track: Some((&track.name, k + 1)), stem: false, region: None, item: Some(&take) };
        let name = expand(&pattern, project, &names, jobs.len() + 1, stamp);
        let path = free(dir, &name, spec.format.extension(), &mut used, spec.keep_existing);
        jobs.push(Job { path, start: item.position, end: item.end(), solo: Some(track.id), item: Some(id), sound: StemSound::ThroughMaster, tracks: Vec::new() });
    }
    Ok(jobs)
}

/// `project` with only `solo` soloed, for rendering a stem; the project itself for the mix.
pub fn soloed(project: &Project, solo: Option<TrackId>) -> Project {
    let mut p = project.clone();
    if let Some(id) = solo {
        for t in &mut p.tracks {
            t.solo = t.id == id;
        }
    }
    p
}

/// A name with the characters file systems refuse taken out.
fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    s.trim().trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Region;

    fn project() -> Project {
        let mut p = Project::default();
        for name in ["Drums", "Vox/Lead"] {
            let mut t = p.new_track();
            t.name = name.into();
            t.items.push(crate::Item::audio("a.wav", 0.0, 8.0));
            p.tracks.push(t);
        }
        p.regions = vec![Region { name: "Verse".into(), start: 0.0, end: 4.0, color: p.tracks[0].color }, Region { name: String::new(), start: 4.0, end: 8.0, color: p.tracks[0].color }];
        p
    }

    #[test]
    fn regions_and_stems_each_get_a_file() {
        let p = project();
        let spec = RenderSpec { bounds: Bounds::Regions, stems: vec![p.tracks[1].id], format: RenderFormat::Flac24, ..Default::default() };
        let jobs = plan(&p, &spec, Path::new("out/Song.wav"), &Stamp::default()).unwrap();
        let names: Vec<String> = jobs.iter().map(|j| j.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Song - Verse.flac", "Song - Verse - Vox_Lead.flac", "Song - Region 2.flac", "Song - Region 2 - Vox_Lead.flac"]);
        assert_eq!((jobs[2].start, jobs[2].end, jobs[3].solo), (4.0, 8.0, Some(p.tracks[1].id)));
    }

    #[test]
    fn each_item_renders_alone_through_its_track() {
        let mut p = project();
        p.assign_item_ids();
        p.tracks[0].items.push(crate::Item::audio("b.wav", 10.0, 2.0));
        p.assign_item_ids();
        let (first, second) = (p.tracks[0].items[0].id, p.tracks[0].items[1].id);
        let spec = RenderSpec { bounds: Bounds::Items, items: vec![second, first], ..Default::default() };
        let jobs = plan(&p, &spec, Path::new("out/Song.wav"), &Stamp::default()).unwrap();
        let names: Vec<String> = jobs.iter().map(|j| j.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Song - b.wav", "Song - a.wav"]);
        assert_eq!((jobs[0].start, jobs[0].end), (10.0, 12.0));
        let heard = jobs[0].project(&p);
        assert!(heard.tracks[0].solo && !heard.tracks[1].solo);
        assert_eq!(heard.tracks[0].items.iter().map(|i| i.muted).collect::<Vec<_>>(), [true, false]);
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Items, ..Default::default() }, Path::new("a.wav"), &Stamp::default()).is_err());
    }

    #[test]
    fn wildcards_name_each_file() {
        let mut p = project();
        p.name = "Tune".into();
        let stamp = Stamp { date: "2026-12-04".into(), time: "14-30".into() };
        let spec = RenderSpec { bounds: Bounds::Regions, stems: vec![p.tracks[0].id], ..Default::default() };
        let jobs = plan(&p, &spec, Path::new("out/$project $date $regionnumber-$region ($track) $index.wav"), &stamp).unwrap();
        let names: Vec<String> = jobs.iter().map(|j| j.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names[0], "Tune 2026-12-04 1-Verse (Master) 1.wav");
        assert_eq!(names[1], "Tune 2026-12-04 1-Verse (Drums) 2.wav");
        assert_eq!(names[3], "Tune 2026-12-04 2-Region 2 (Drums) 4.wav");
    }

    #[test]
    fn files_that_would_share_a_name_are_numbered_and_existing_ones_kept_if_asked() {
        let dir = std::env::temp_dir().join(format!("daw-render-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Song.wav"), b"").unwrap();
        let p = project();
        let base = dir.join("Song.wav");
        assert_eq!(plan(&p, &RenderSpec::default(), &base, &Stamp::default()).unwrap()[0].path, dir.join("Song.wav"));
        let keep = RenderSpec { keep_existing: true, ..Default::default() };
        assert_eq!(plan(&p, &keep, &base, &Stamp::default()).unwrap()[0].path, dir.join("Song (2).wav"));
        let twice = RenderSpec { stems: vec![p.tracks[0].id, p.tracks[0].id], mix: false, ..Default::default() };
        let jobs = plan(&p, &twice, &dir.join("$project.wav"), &Stamp::default()).unwrap();
        assert_ne!(jobs[0].path, jobs[1].path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn track_output_stems_hear_the_project_with_no_solo() {
        let mut p = project();
        p.tracks[1].solo = true;
        let spec = RenderSpec { mix: false, stems: vec![p.tracks[0].id], stem_sound: StemSound::Track, ..Default::default() };
        let job = &plan(&p, &spec, Path::new("a.wav"), &Stamp::default()).unwrap()[0];
        assert!(job.project(&p).tracks.iter().all(|t| !t.solo));
        let spec = RenderSpec { stem_sound: StemSound::ThroughMaster, ..spec };
        let job = &plan(&p, &spec, Path::new("a.wav"), &Stamp::default()).unwrap()[0];
        assert!(job.project(&p).tracks[0].solo && !job.project(&p).tracks[1].solo);
    }

    #[test]
    fn stems_can_share_one_multichannel_file() {
        let p = project();
        let ids = vec![p.tracks[0].id, p.tracks[1].id];
        let spec = RenderSpec { mix: true, stems: ids.clone(), one_file: true, bounds: Bounds::Regions, ..Default::default() };
        let jobs = plan(&p, &spec, Path::new("Song.wav"), &Stamp::default()).unwrap();
        assert_eq!(jobs.len(), 4, "the mix and one stems file for each region");
        assert!(jobs[0].tracks.is_empty() && jobs[1].tracks == ids && jobs[1].solo.is_none());
        assert!(jobs[1].path.to_string_lossy().contains("Stems"));
        assert!(plan(&p, &RenderSpec { format: RenderFormat::Mp3, ..spec }, Path::new("a.mp3"), &Stamp::default()).is_err());
    }

    #[test]
    fn only_mono_media_makes_a_mono_stem() {
        let mut p = project();
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.tracks[0].items = vec![crate::Item::audio("mono.wav", 0.0, 1.0)];
        p.tracks[1].items = vec![crate::Item::audio("stereo.wav", 0.0, 1.0)];
        let channels = |i: &crate::Item| if i.audio_path() == Some(Path::new("mono.wav")) { 1 } else { 2 };
        assert!(mono_media(&p, a, true, None, channels));
        assert!(!mono_media(&p, b, true, None, channels));
        p.tracks[1].items[0].channels = crate::ChannelMode::Left;
        assert!(mono_media(&p, b, true, None, channels), "an item playing one channel is mono");
        p.tracks[1].parent = Some(a);
        p.tracks[1].items[0].channels = crate::ChannelMode::Normal;
        assert!(!mono_media(&p, a, true, None, channels), "a folder hears its children");
        assert!(mono_media(&p, a, false, None, channels), "a raw stem only its own items");
        p.tracks[0].items.push(crate::Item::midi(0.0, 1.0, Vec::new()));
        assert!(!mono_media(&p, a, false, None, channels), "an instrument may play in stereo");
        p.tracks[0].items.clear();
        assert!(!mono_media(&p, a, false, None, channels), "an empty track isn't");
    }

    #[test]
    fn a_raw_stem_is_its_items_alone() {
        let mut p = project();
        let (a, b) = (p.tracks[0].id, p.tracks[1].id);
        p.tracks[1].parent = Some(a);
        p.tracks[1].volume_db = -12.0;
        p.tracks[1].pan = 0.5;
        p.tracks[1].sends.push(crate::project::TrackSend::new(a));
        p.tracks[1].fx.push(crate::FxSlot::builtin(crate::Builtin::new("Saturation").unwrap()));
        p.tracks[1].fx.insert(0, crate::FxSlot::instrument(crate::Instrument::Synthesiser(Box::default())));
        p.master.volume_db = -6.0;
        let spec = RenderSpec { mix: false, stems: vec![b], stem_sound: StemSound::Raw, ..Default::default() };
        let heard = plan(&p, &spec, Path::new("a.wav"), &Stamp::default()).unwrap()[0].project(&p);
        assert_eq!(heard.tracks.len(), 1);
        let t = &heard.tracks[0];
        assert_eq!((t.id, t.parent, t.volume_db, t.pan, t.sends.len()), (b, None, 0.0, 0.0, 0));
        assert_eq!(t.fx.len(), 1, "only the instrument stays");
        assert!(t.fx[0].plays_notes());
        assert_eq!(t.items, p.tracks[1].items, "items keep their own gain and fades");
        assert_eq!(heard.master.volume_db, 0.0);
    }

    #[test]
    fn regions_in_a_range_render_alone() {
        let p = project();
        let spec = RenderSpec { bounds: Bounds::RegionsIn { start: 5.0, end: 6.0 }, ..Default::default() };
        let jobs = plan(&p, &spec, Path::new("Song.wav"), &Stamp::default()).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].start, jobs[0].end), (4.0, 8.0));
        assert!(jobs[0].path.to_string_lossy().contains("Region 2"));
        assert!(plan(&p, &RenderSpec { bounds: Bounds::RegionsIn { start: 9.0, end: 10.0 }, ..Default::default() }, Path::new("a.wav"), &Stamp::default()).is_err());
    }

    #[test]
    fn a_file_name_picks_its_format() {
        assert_eq!(RenderFormat::from_extension("FLAC", RenderFormat::Wav24), Some(RenderFormat::Flac24));
        assert_eq!(RenderFormat::from_extension("wav", RenderFormat::Flac16), Some(RenderFormat::Wav16));
        assert_eq!(RenderFormat::from_extension("mp3", RenderFormat::Wav24), Some(RenderFormat::Mp3));
        assert_eq!(RenderFormat::from_extension("txt", RenderFormat::Wav24), None);
    }

    #[test]
    fn a_stem_solos_only_its_track() {
        let mut p = project();
        p.tracks[0].solo = true;
        let s = soloed(&p, Some(p.tracks[1].id));
        assert_eq!(s.tracks.iter().map(|t| t.solo).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn an_empty_choice_says_why() {
        let p = project();
        assert!(plan(&p, &RenderSpec { mix: false, ..Default::default() }, Path::new("a.wav"), &Stamp::default()).is_err());
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Loop, ..Default::default() }, Path::new("a.wav"), &Stamp::default()).is_err());
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Range { start: 3.0, end: 3.0 }, ..Default::default() }, Path::new("a.wav"), &Stamp::default()).is_err());
    }
}
