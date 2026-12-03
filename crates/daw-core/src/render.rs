//! What a render writes: which stretch of time, which tracks, and in what format, planned out
//! as the files to make.

use crate::project::{ItemId, Project, TrackId};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RenderSpec {
    #[serde(default)]
    pub bounds: Bounds,
    /// Render the whole mix through the master.
    #[serde(default = "yes")]
    pub mix: bool,
    /// Tracks to render a file each for, soloed through the master so their folder, sends and
    /// master effects stay in.
    #[serde(default)]
    pub stems: Vec<TrackId>,
    #[serde(default)]
    pub format: RenderFormat,
    /// Seconds rendered past the end, for reverb and release tails.
    #[serde(default = "tail")]
    pub tail: f64,
    /// Bring each file's peak to this level in dBFS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalise: Option<f32>,
    /// The items `Items` bounds render, each to a file of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ItemId>,
}

fn yes() -> bool {
    true
}

fn tail() -> f64 {
    1.0
}

impl Default for RenderSpec {
    fn default() -> Self {
        RenderSpec { bounds: Bounds::Project, mix: true, stems: Vec::new(), format: RenderFormat::default(), tail: tail(), normalise: None, items: Vec::new() }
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
    /// AAC at 256 kbit/s in an .m4a file.
    Aac,
    /// Video with the timeline's pictures, H.264 and AAC.
    Mp4,
    Mov,
    Mkv,
}

impl RenderFormat {
    pub const ALL: [RenderFormat; 9] = [Self::Wav16, Self::Wav24, Self::Wav32, Self::Flac16, Self::Flac24, Self::Aac, Self::Mp4, Self::Mov, Self::Mkv];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav16 | Self::Wav24 | Self::Wav32 => "wav",
            Self::Flac16 | Self::Flac24 => "flac",
            Self::Aac => "m4a",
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
            Self::Aac => "AAC 256 kbit/s",
            Self::Mp4 => "MP4 video",
            Self::Mov => "MOV video",
            Self::Mkv => "MKV video",
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Mov | Self::Mkv)
    }

    /// The format a file name asks for, keeping `bits` for WAV and FLAC.
    pub fn from_extension(ext: &str, fallback: RenderFormat) -> Option<RenderFormat> {
        let deep = matches!(fallback, Self::Wav24 | Self::Wav32 | Self::Flac24);
        Some(match ext.to_ascii_lowercase().as_str() {
            "wav" if fallback.extension() == "wav" => fallback,
            "wav" => if deep { Self::Wav24 } else { Self::Wav16 },
            "flac" if fallback.extension() == "flac" => fallback,
            "flac" => if deep { Self::Flac24 } else { Self::Flac16 },
            "m4a" | "aac" => Self::Aac,
            "mp4" => Self::Mp4,
            "mov" => Self::Mov,
            "mkv" => Self::Mkv,
            _ => return None,
        })
    }
}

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
}

impl Job {
    /// `project` as this file hears it: its track soloed, and only its item on that track.
    pub fn project(&self, project: &Project) -> Project {
        let mut p = soloed(project, self.solo);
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

/// The files `spec` makes from `project`, named from `base` (a path whose extension is
/// replaced): the mix keeps the name, stems and regions add theirs after a dash.
pub fn plan(project: &Project, spec: &RenderSpec, base: &Path) -> Result<Vec<Job>, String> {
    if spec.bounds == Bounds::Items {
        return plan_items(project, spec, base);
    }
    let spans: Vec<(Option<String>, f64, f64)> = match spec.bounds {
        Bounds::Project => vec![(None, 0.0, project.end())],
        Bounds::Loop if project.has_loop() => vec![(None, project.loop_range.0, project.loop_range.1)],
        Bounds::Loop => return Err("there are no loop points".into()),
        Bounds::Regions if project.regions.is_empty() => return Err("there are no regions".into()),
        Bounds::Regions => project.regions.iter().enumerate().map(|(k, r)| (Some(if r.name.trim().is_empty() { format!("Region {}", k + 1) } else { r.name.clone() }), r.start, r.end)).collect(),
        Bounds::Range { start, end } => vec![(None, start.max(0.0), end)],
        Bounds::Items => Vec::new(),
    };
    if let Some((_, a, b)) = spans.iter().find(|(_, a, b)| b <= a) {
        return Err(format!("nothing to render between {a:.2} s and {b:.2} s"));
    }
    let mut who: Vec<(Option<String>, Option<TrackId>)> = Vec::new();
    if spec.mix {
        who.push((None, None));
    }
    for &id in &spec.stems {
        let t = project.track(id).ok_or_else(|| format!("no track {}", id.0))?;
        who.push((Some(t.name.clone()), Some(id)));
    }
    if who.is_empty() {
        return Err("choose the mix or some tracks to render".into());
    }
    let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Render".into());
    let dir = base.parent().unwrap_or(Path::new(""));
    let mut jobs = Vec::new();
    let mut used = std::collections::HashSet::new();
    for (span, start, end) in &spans {
        for (track, solo) in &who {
            let mut name = stem.clone();
            for part in [span, track].into_iter().flatten() {
                name.push_str(" - ");
                name.push_str(&clean(part));
            }
            let mut path = dir.join(format!("{name}.{}", spec.format.extension()));
            let mut n = 2;
            while !used.insert(path.clone()) {
                path = dir.join(format!("{name} ({n}).{}", spec.format.extension()));
                n += 1;
            }
            jobs.push(Job { path, start: *start, end: *end, solo: *solo, item: None });
        }
    }
    Ok(jobs)
}

/// A file for each of the spec's items, named after its take.
fn plan_items(project: &Project, spec: &RenderSpec, base: &Path) -> Result<Vec<Job>, String> {
    if spec.items.is_empty() {
        return Err("select an item to render".into());
    }
    let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Render".into());
    let dir = base.parent().unwrap_or(Path::new(""));
    let mut used = std::collections::HashSet::new();
    let mut jobs = Vec::new();
    for &id in &spec.items {
        let (track, item) = project.tracks.iter().find_map(|t| Some((t, t.items.iter().find(|i| i.id == id)?))).ok_or_else(|| format!("no item {}", id.0))?;
        if item.length <= 0.0 {
            return Err(format!("item {} is empty", id.0));
        }
        let take = item.take().map(|t| t.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| track.name.clone());
        let name = format!("{stem} - {}", clean(&take));
        let mut path = dir.join(format!("{name}.{}", spec.format.extension()));
        let mut n = 2;
        while !used.insert(path.clone()) {
            path = dir.join(format!("{name} ({n}).{}", spec.format.extension()));
            n += 1;
        }
        jobs.push(Job { path, start: item.position, end: item.end(), solo: Some(track.id), item: Some(id) });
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
        let jobs = plan(&p, &spec, Path::new("out/Song.wav")).unwrap();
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
        let jobs = plan(&p, &spec, Path::new("out/Song.wav")).unwrap();
        let names: Vec<String> = jobs.iter().map(|j| j.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Song - b.wav", "Song - a.wav"]);
        assert_eq!((jobs[0].start, jobs[0].end), (10.0, 12.0));
        let heard = jobs[0].project(&p);
        assert!(heard.tracks[0].solo && !heard.tracks[1].solo);
        assert_eq!(heard.tracks[0].items.iter().map(|i| i.muted).collect::<Vec<_>>(), [true, false]);
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Items, ..Default::default() }, Path::new("a.wav")).is_err());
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
        assert!(plan(&p, &RenderSpec { mix: false, ..Default::default() }, Path::new("a.wav")).is_err());
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Loop, ..Default::default() }, Path::new("a.wav")).is_err());
        assert!(plan(&p, &RenderSpec { bounds: Bounds::Range { start: 3.0, end: 3.0 }, ..Default::default() }, Path::new("a.wav")).is_err());
    }
}
