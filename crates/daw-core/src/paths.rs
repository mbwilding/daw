//! Every file a project names, walked in one place: saving them from the project's folder,
//! gathering them into it, sending them to collaborators and finding moved ones all see the
//! same files. Each struct is taken apart field by field, so a new field won't compile until
//! it's named here as a path or not.

use crate::builtin::is_builtin;
use crate::click::ClickSource;
use crate::edit::Edit;
use crate::freeze::Frozen;
use crate::instrument::{Instrument, Sampler, Zone};
use crate::project::{FxSlot, Item, Master, Project, Source, Take, Track};
use crate::settings::ClickSound;
use crate::synthesizer::{Oscs, Region, Synthesizer};
use std::cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

/// What a path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Sound the engine decodes: audio and video files, samples, impulse responses, renders.
    Sound,
    /// A still picture.
    Picture,
    /// A neural capture.
    Model,
    /// A sample an instrument plays, often one of a library other projects share.
    Sample,
}

/// Writes the walkers once and makes them twice: reading and changing.
macro_rules! walkers {
    ($project:ident, $track:ident, $item:ident, $slot:ident, $($m:tt)?) => {
        /// Every path in the project, built-in media included. Plugin locations aren't media:
        /// they're where this machine keeps its plugins.
        pub fn $project<'a>(p: &'a $($m)? Project, f: &mut dyn FnMut(Kind, &'a $($m)? PathBuf)) {
            let Project { monitor_fx: _, tracks, master, format_version: _, name: _, tempo: _, regions: _, markers: _, loop_range: _, looping: _, metronome: _, key: _, key_snap: _, next_id: _, midi_maps: _, groups: _, pan_law: _, solo_cuts_parent: _, timebase: _, tempo_timebase: _, marker_timebase: _, region_timebase: _, follow_tempo: _, notes: _, sample_rate: _, auto_crossfade: _, preserve_pitch: _, frame_rate: _, video: _, whole_matrix: _, ripple: _, opened: _ } = p;
            for t in tracks {
                $track(t, f);
            }
            let Master { fx, pan_mode: _, pan_law: _, volume_db: _, pan: _, outputs: _, mute: _, mono: _, polarity: _, automation: _, auto_mode: _, show_automation: _, hide_in_arrange: _, hide_in_mixer: _, channels: _, fx_oversample: _, fx_bypass: _, fx_pdc: _ } = master;
            for s in fx {
                $slot(s, f);
            }
        }

        pub fn $track<'a>(t: &'a $($m)? Track, f: &mut dyn FnMut(Kind, &'a $($m)? PathBuf)) {
            let Track { items, fx, input_fx, frozen, id: _, name: _, color: _, color_override: _, volume_db: _, pan: _, mono: _, mute: _, listen_mute: _, solo: _, armed: _, timing: _, lanes: _, midi_out: _, monitor: _, input: _, record_mode: _, parent: _, collapsed: _, sends: _, automation: _, show_automation: _, height: _, output: _, plugin_out: _, auto_mode: _, groups: _, solo_plain: _, solo_defeat: _, hide_in_mixer: _, hide_in_arrange: _, mixer_collapsed: _, polarity: _, pan_mode: _, width: _, dual_pan: _, pan_law: _, parent_send: _, meter: _, channels: _, parent_chans: _, timebase: _, fixed_lanes: _, play_offset: _, notes: _, fx_oversample: _, input_fx_oversample: _, fx_bypass: _, fx_pdc: _, input_fx_pdc: _, spacer: _, note_names: _, note_order: _ } = t;
            for i in items {
                $item(i, f);
            }
            for s in fx.into_iter().chain(input_fx) {
                $slot(s, f);
            }
            if let Some(Frozen { path, start: _, length: _ }) = frozen {
                f(Kind::Sound, path);
            }
        }

        pub fn $item<'a>(i: &'a $($m)? Item, f: &mut dyn FnMut(Kind, &'a $($m)? PathBuf)) {
            let Item { takes, id: _, position: _, length: _, offset: _, gain_db: _, fade_in: _, fade_out: _, exact_fades: _, fade_in_shape: _, fade_out_shape: _, fade_in_curve: _, fade_out_curve: _, active_take: _, muted: _, color: _, timebase: _, rate: _, pitch: _, preserve_pitch: _, stretch_mode: _, stretch: _, channels: _, midi_channel: _, looped: _, lane: _, reversed: _, locked: _, snap_offset: _, notes: _, group: _ } = i;
            for Take { playback: _, source, fx, name: _, volume: _, pan: _, mute: _, pitch: _, correction: _, fx_oversample: _, fx_pdc: _, markers: _, gain_db: _, balance: _, polarity: _, guides: _, color: _ } in takes {
                match source {
                    Source::Audio { path, section: _ } => f(Kind::Sound, path),
                    Source::Image { path } => f(Kind::Picture, path),
                    Source::Click(ClickSource { sounds, follow: _, bpm: _, num: _, den: _, pattern: _, speed: _, volume_db: _, others_db: _, length_ms: _, shape: _, preserve_pitch: _ }) => {
                        for ClickSound { sample, pitch_hz: _ } in sounds {
                            if let Some(path) = sample {
                                f(Kind::Sound, path);
                            }
                        }
                    }
                    Source::Midi { notes: _, cc: _, pool: _, expression: _, text: _, tempo: _, length: _ } => {}
                }
                for s in fx {
                    $slot(s, f);
                }
            }
        }

        pub fn $slot<'a>(s: &'a $($m)? FxSlot, f: &mut dyn FnMut(Kind, &'a $($m)? PathBuf)) {
            let FxSlot { impulse, model, instrument, plugin: _, id: _, name: _, format: _, bypass: _, builtin: _, sidechain: _, modulation: _, key_pair: _, inputs: _, out: _, wet: _, preset: _, mods: _, out_chans: _, pins: _, oversample: _, container_oversample: _, container, offline: _, auto_bypass: _, embed_tcp: _, track_controls: _, embed_mcp: _ } = s;
            if let Some(c) = container {
                for x in & $($m)? c.fx {
                    $slot(x, f);
                }
            }
            if let Some(path) = impulse {
                f(Kind::Sound, path);
            }
            if let Some(path) = model {
                f(Kind::Model, path);
            }
            match instrument {
                Some(Instrument::Synthesizer(synth)) => {
                    let Synthesizer { oscs, noise_audio, sub: _, noise: _, filters: _, envs: _, lfos: _, macros: _, matrix: _, voicing: _, glide: _, gain_db: _, effects: _, arp: _, keyboard: _, sequencer: _, velocity_curve: _, note_curve: _, voice_control: _, quality: _, tuning: _, pan_law: _ } = & $($m)? **synth;
                    let Oscs { audio, regions, used: _, osc: _, remaps: _, slices: _, masks: _ } = oscs;
                    for path in audio.into_iter().flatten() {
                        f(Kind::Sample, path);
                    }
                    if let Some(path) = noise_audio {
                        f(Kind::Sample, path);
                    }
                    for Region { path, root: _, keys: _, velocities: _, tune: _, gain_db: _, looped: _, loop_frames: _ } in regions.into_iter().flatten() {
                        f(Kind::Sample, path);
                    }
                }
                Some(Instrument::Sampler(Sampler { zones, one_shot: _, attack: _, release: _, gain_db: _ })) => {
                    for Zone { path, root: _, low: _, high: _ } in zones {
                        f(Kind::Sample, path);
                    }
                }
                None => {}
            }
        }
    };
}

walkers!(each, each_in_track, each_in_item, each_in_slot,);
walkers!(each_mut, each_in_track_mut, each_in_item_mut, each_in_slot_mut, mut);

/// Every file the project names, to rewrite where it is. Built-in media isn't in a file, so
/// it's left out.
pub fn files_mut<'a>(p: &'a mut Project, f: &mut dyn FnMut(&'a mut PathBuf)) {
    each_mut(p, &mut |_, path| only_files(path, f));
}

/// Every file the project names and what it is, built-in media left out.
pub fn kinds_mut<'a>(p: &'a mut Project, f: &mut dyn FnMut(Kind, &'a mut PathBuf)) {
    each_mut(p, &mut |kind, path| {
        if !is_builtin(path) {
            f(kind, path);
        }
    });
}

pub fn track_files_mut<'a>(t: &'a mut Track, f: &mut dyn FnMut(&'a mut PathBuf)) {
    each_in_track_mut(t, &mut |_, path| only_files(path, f));
}

pub fn item_files_mut<'a>(i: &'a mut Item, f: &mut dyn FnMut(&'a mut PathBuf)) {
    each_in_item_mut(i, &mut |_, path| only_files(path, f));
}

pub fn slot_files_mut<'a>(s: &'a mut FxSlot, f: &mut dyn FnMut(&'a mut PathBuf)) {
    each_in_slot_mut(s, &mut |_, path| only_files(path, f));
}

fn only_files<'a>(path: &'a mut PathBuf, f: &mut dyn FnMut(&'a mut PathBuf)) {
    if !is_builtin(path) {
        f(path);
    }
}

/// Every file an edit names.
pub fn edit_files_mut(e: &mut Edit, f: &mut dyn FnMut(&mut PathBuf)) {
    match e {
        Edit::InsertTrack { track, .. } => track_files_mut(track, f),
        Edit::SetItems { items, .. } => items.iter_mut().for_each(|i| item_files_mut(i, f)),
        Edit::InsertItem { item, .. } | Edit::SetItem { item, .. } | Edit::PutItem { item, .. } => item_files_mut(item, f),
        Edit::SetFx { fx, .. } => fx.iter_mut().for_each(|s| slot_files_mut(s, f)),
        Edit::PutSlot { slot, .. } => slot_files_mut(slot, f),
        Edit::Freeze { frozen: Some(z), .. } => f(&mut z.path),
        Edit::Batch(steps) => steps.iter_mut().for_each(|s| edit_files_mut(s, f)),
        _ => {}
    }
}

/// `path` with its `.` and `..` worked out, without looking at the disk.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            c => out.push(c),
        }
    }
    out
}

/// Whether two parts of a path name the same thing: case aside on Windows, whose file names
/// don't care.
fn same(a: Component, b: Component) -> bool {
    if cfg!(windows) { a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase() } else { a == b }
}

/// How a project file in `dir` names `path`: from `dir`, with forward slashes so it reads the
/// same on every system, when it's in `dir` or a folder inside it, as REAPER does. `None`
/// keeps it absolute, as REAPER keeps files above the folder and on other drives.
pub fn relative(path: &Path, dir: &Path) -> Option<String> {
    if !path.is_absolute() || !dir.is_absolute() {
        return None;
    }
    let (path, dir) = (clean(path), clean(dir));
    let mut rest = path.components();
    if !dir.components().all(|d| rest.next().is_some_and(|c| same(c, d))) {
        return None;
    }
    let parts = rest.map(|c| c.as_os_str().to_str()).collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether a path a project names is absolute on some system: from a root, a drive or a
/// server. One from another system stays as it is, to be found by name.
fn looks_absolute(text: &str) -> bool {
    let b = text.as_bytes();
    Path::new(text).is_absolute() || text.starts_with(['/', '\\']) || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// The file a project in `dir` means by `named`: a path from `dir`, with either separator, or
/// an absolute one as it is.
pub fn absolute(named: &Path, dir: &Path) -> PathBuf {
    let Some(text) = named.to_str() else { return named.to_path_buf() };
    if text.is_empty() || is_builtin(named) || looks_absolute(text) {
        return named.to_path_buf();
    }
    let mut out = clean(dir);
    for part in text.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// How far into a folder the search for a missing file looks, and how many entries it reads
/// at most, so a project kept in a big folder still opens quickly.
const DEPTH: usize = 8;
const MOST: usize = 100_000;

/// Finds files a project names that aren't where it says, by name in the project's folder and
/// the folders inside it. REAPER looks only in the folder itself; looking inside too finds
/// recordings in `Audio` and media sorted into folders. The folder is read once, the first
/// time something is missing.
pub struct Finder {
    dir: PathBuf,
    names: OnceCell<HashMap<String, Vec<PathBuf>>>,
}

impl Finder {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Finder { dir: dir.into(), names: OnceCell::new() }
    }

    /// Stop enumerating promptly when the dialog closes or switches projects.
    pub fn scan(dir: &Path, canceled: &std::sync::atomic::AtomicBool) -> Self {
        Self { dir: dir.to_owned(), names: OnceCell::from(names(dir, || canceled.load(std::sync::atomic::Ordering::Relaxed))) }
    }

    /// Where the file `missing` names is now: of the files with its name, the one sharing the
    /// most folders with it nearest its end, then the shallowest.
    pub fn find(&self, missing: &Path) -> Option<PathBuf> {
        let text = missing.to_string_lossy();
        let mut parts = text.rsplit(['/', '\\']).filter(|s| !s.is_empty()).map(str::to_lowercase);
        let name = parts.next()?;
        let folders: Vec<String> = parts.collect();
        let found = self.names.get_or_init(|| names(&self.dir, || false)).get(&name)?;
        let shared = |f: &PathBuf| f.parent().into_iter().flat_map(Path::components).rev().zip(&folders).take_while(|(c, w)| c.as_os_str().to_string_lossy().to_lowercase() == **w).count();
        // Directory enumeration order must never decide between equally plausible takes.
        let score = |f: &PathBuf| (shared(f), std::cmp::Reverse(f.components().count()));
        let best = found.iter().max_by_key(|f| score(f))?;
        let rank = score(best);
        (!found.iter().any(|other| other != best && score(other) == rank)).then(|| best.clone())
    }
}

/// Every file under `dir` by its name in lower case, shallowest first.
fn names(dir: &Path, canceled: impl Fn() -> bool) -> HashMap<String, Vec<PathBuf>> {
    let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut queue = VecDeque::from([(dir.to_path_buf(), 0)]);
    let mut read = 0;
    while let Some((at, depth)) = queue.pop_front() {
        if canceled() { break; }
        let Ok(entries) = std::fs::read_dir(&at) else { continue };
        for e in entries.flatten() {
            read += 1;
            if read > MOST || canceled() {
                return out;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if depth < DEPTH {
                    queue.push_back((e.path(), depth + 1));
                }
            } else if kind.is_file() {
                out.entry(e.file_name().to_string_lossy().to_lowercase()).or_default().push(e.path());
            }
        }
    }
    out
}

/// Point each file in `p` that isn't there at the one `finder` finds by its name, as REAPER
/// does as it opens a project. Returns each that was found, as where it was and where it is.
pub fn relink(p: &mut Project, finder: &Finder) -> Vec<(PathBuf, PathBuf)> {
    let mut found = Vec::new();
    let mut checked = HashMap::new();
    files_mut(p, &mut |path| {
        if path.as_os_str().is_empty() {
            return;
        }
        let replacement = checked.entry(path.clone()).or_insert_with(|| {
            if path.is_file() {
                return None;
            }
            let to = finder.find(path)?;
            found.push((path.clone(), to.clone()));
            Some(to)
        });
        if let Some(to) = replacement {
            path.clone_from(to);
        }
    });
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::click::ClickSource;
    use crate::project::Item;

    fn scratch(name: &str) -> PathBuf {
        let d = crate::scratch::path(&format!("daw-paths-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn root() -> PathBuf {
        if cfg!(windows) { PathBuf::from("D:\\Music") } else { PathBuf::from("/music") }
    }

    #[test]
    fn files_in_the_folder_are_named_from_it_with_forward_slashes() {
        let dir = root().join("Song");
        assert_eq!(relative(&dir.join("kick.wav"), &dir).as_deref(), Some("kick.wav"));
        assert_eq!(relative(&dir.join("Audio").join("Takes").join("gtr.wav"), &dir).as_deref(), Some("Audio/Takes/gtr.wav"));
        assert_eq!(relative(&dir.join("Audio").join("..").join("kick.wav"), &dir).as_deref(), Some("kick.wav"), "worked out before comparing");
        assert_eq!(relative(&root().join("loop.wav"), &dir), None, "above the folder stays absolute, as REAPER keeps it");
        assert_eq!(relative(&root().join("Other").join("pad.wav"), &dir), None);
        assert_eq!(relative(&root().join("Songs").join("x.wav"), &dir), None, "a folder whose name only starts the same is elsewhere");
        assert_eq!(relative(Path::new("daw:impulse/Zilla Djent.wav"), &dir), None);
        assert_eq!(relative(&dir, &dir), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_names_files_whatever_their_case_and_keeps_other_drives_absolute() {
        let dir = Path::new("D:\\Music\\Song");
        assert_eq!(relative(Path::new("d:\\music\\SONG\\Audio\\b.wav"), dir).as_deref(), Some("Audio/b.wav"));
        assert_eq!(relative(Path::new("D:/Music/Song/Audio/b.wav"), dir).as_deref(), Some("Audio/b.wav"), "either separator");
        assert_eq!(relative(Path::new("C:\\Samples\\b.wav"), dir), None);
        assert_eq!(absolute(Path::new("C:\\Samples\\b.wav"), dir), PathBuf::from("C:\\Samples\\b.wav"));
    }

    #[test]
    fn relative_names_resolve_from_the_folder_with_either_separator() {
        let dir = root().join("Song");
        let want = dir.join("Audio").join("Takes").join("gtr.wav");
        assert_eq!(absolute(Path::new("Audio/Takes/gtr.wav"), &dir), want);
        assert_eq!(absolute(Path::new("Audio\\Takes\\gtr.wav"), &dir), want, "a project saved on Windows by hand, or by REAPER");
        assert_eq!(absolute(Path::new("./Audio/x/../Takes/gtr.wav"), &dir), want);
        assert_eq!(absolute(Path::new("../loop.wav"), &dir), root().join("loop.wav"), "REAPER reads names above the folder too");
        let abs = root().join("Other").join("pad.wav");
        assert_eq!(absolute(&abs, &dir), abs);
        assert_eq!(absolute(Path::new("daw:impulse/Zilla Djent.wav"), &dir), PathBuf::from("daw:impulse/Zilla Djent.wav"));
        assert_eq!(absolute(Path::new(""), &dir), PathBuf::new());
    }

    #[test]
    fn absolute_paths_from_another_system_stay_as_they_are() {
        let dir = root().join("Song");
        for p in ["C:\\Users\\me\\kick.wav", "C:/Users/me/kick.wav", "/Users/me/kick.wav", "\\\\server\\share\\kick.wav"] {
            assert_eq!(absolute(Path::new(p), &dir), PathBuf::from(p), "{p}");
        }
    }

    #[test]
    fn a_missing_file_is_found_by_name_in_the_folder_or_one_inside() {
        let dir = scratch("find");
        std::fs::create_dir_all(dir.join("Audio").join("Takes")).unwrap();
        std::fs::create_dir_all(dir.join("Old")).unwrap();
        std::fs::write(dir.join("Audio").join("Takes").join("gtr.wav"), b"1").unwrap();
        std::fs::write(dir.join("Old").join("Gtr.WAV"), b"2").unwrap();
        std::fs::write(dir.join("pad.wav"), b"3").unwrap();
        let f = Finder::new(&dir);
        assert_eq!(f.find(Path::new("C:\\Elsewhere\\Audio\\Takes\\gtr.wav")), Some(dir.join("Audio").join("Takes").join("gtr.wav")), "the one whose folders match");
        assert_eq!(f.find(Path::new("/gone/Old/gtr.wav")), Some(dir.join("Old").join("Gtr.WAV")));
        assert_eq!(f.find(Path::new("/gone/pad.wav")), Some(dir.join("pad.wav")));
        assert_eq!(f.find(Path::new("/gone/nothing.wav")), None);
    }

    #[test]
    fn relinking_points_missing_files_at_what_was_found_once_each() {
        let dir = scratch("relink");
        std::fs::create_dir_all(dir.join("Audio")).unwrap();
        std::fs::write(dir.join("Audio").join("kick.wav"), b"1").unwrap();
        let gone = root().join("gone").join("kick.wav");
        let lost = root().join("gone").join("lost.wav");
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio(&gone, 0.0, 1.0));
        t.items.push(Item::audio(&gone, 1.0, 1.0));
        t.items.push(Item::audio(&lost, 2.0, 1.0));
        p.tracks.push(t);
        let found = relink(&mut p, &Finder::new(&dir));
        let now = dir.join("Audio").join("kick.wav");
        assert_eq!(found, vec![(gone, now.clone())]);
        assert_eq!(p.media().collect::<Vec<_>>(), vec![now.as_path(), now.as_path(), lost.as_path()]);
    }

    /// A project with a different file in `root` in every place one can be, and how many.
    pub(crate) fn every_path(root: &Path) -> (Project, usize) {
        use crate::instrument::{Instrument, Sampler};
        let mut n = 0;
        let mut next = |kind: &str| {
            n += 1;
            root.join(format!("{kind}{n}.wav"))
        };
        let mut p = Project::default();
        let mut t = p.new_track();
        let mut synth = Synthesizer::default();
        synth.oscs.audio[0] = Some(next("osc"));
        synth.noise_audio = Some(next("noise"));
        synth.add_osc();
        synth.oscs.regions[1].push(Region { path: next("region"), root: 60, keys: [0, 127], velocities: [0, 127], tune: 0.0, gain_db: 0.0, looped: false, loop_frames: None });
        let mut sampler = Sampler::default();
        sampler.add(next("zone"), 60);
        let mut slot = FxSlot::instrument(Instrument::Synthesizer(Box::new(synth)));
        slot.impulse = Some(next("impulse"));
        slot.model = Some(next("model"));
        t.fx.push(slot);
        t.input_fx.push(FxSlot::instrument(Instrument::Sampler(sampler)));
        let mut item = Item::audio(next("audio"), 0.0, 1.0);
        let mut take_fx = FxSlot::builtin(crate::fx::Builtin::new("Convolution").unwrap());
        take_fx.impulse = Some(next("take-impulse"));
        item.takes[0].fx.push(take_fx);
        t.items.push(item);
        t.items.push(Item::image(next("picture"), 1.0, 1.0));
        let mut click = ClickSource::default();
        click.sounds[2].sample = Some(next("click"));
        let mut clicks = Item::audio(PathBuf::new(), 2.0, 1.0);
        clicks.takes[0].source = Source::Click(click);
        t.items.push(clicks);
        t.frozen = Some(Frozen { path: next("frozen"), start: 0.0, length: 1.0 });
        p.tracks.push(t);
        let mut master = FxSlot::builtin(crate::fx::Builtin::new("Convolution").unwrap());
        master.impulse = Some(next("master-impulse"));
        p.master.fx.push(master);
        (p, n)
    }

    #[test]
    fn every_path_in_a_project_is_walked() {
        let (mut p, n) = every_path(&root());
        let mut seen = Vec::new();
        files_mut(&mut p, &mut |path| {
            seen.push(path.clone());
            *path = PathBuf::from("walked");
        });
        assert_eq!(seen.len(), n, "{seen:?}");
        let text = crate::file::to_string(&p).unwrap();
        assert!(!text.contains(&*root().to_string_lossy()), "a path the walk missed is left in the file:\n{text}");
    }

    #[test]
    fn media_is_every_sound_and_files_leave_out_built_ins() {
        let (mut p, _) = every_path(&root());
        p.tracks[0].fx.push(FxSlot::builtin(crate::fx::Builtin::new("Cab").unwrap()));
        let media: Vec<PathBuf> = p.media().map(Path::to_path_buf).collect();
        assert!(media.iter().any(|m| is_builtin(m)), "the engine decodes built-in impulses");
        assert!(!media.iter().any(|m| m.to_string_lossy().contains("picture") || m.to_string_lossy().contains("model")));
        let mut files = Vec::new();
        files_mut(&mut p, &mut |f| files.push(f.clone()));
        assert!(!files.iter().any(|f| is_builtin(f)), "built-ins are never gathered or sent");
    }
}
