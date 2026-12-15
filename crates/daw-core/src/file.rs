use crate::paths;
use crate::project::Project;
use std::path::{Path, PathBuf};

pub mod backup;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("could not read or write the project: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not write the project: {0}")]
    Encode(serde_yaml_ng::Error),
    #[error("the project file is not valid: {0}")]
    Decode(String),
}

pub const EXTENSION: &str = "daw";
pub const FORMAT_VERSION: u32 = 1;

/// Missing versions use the original YAML layout. An unsupported version must
/// fail before editing so a later save cannot silently discard new fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(try_from = "u32", into = "u32")]
pub struct Version;

impl From<Version> for u32 {
    fn from(_: Version) -> Self { FORMAT_VERSION }
}

impl TryFrom<u32> for Version {
    type Error = String;
    fn try_from(v: u32) -> Result<Self, Self::Error> {
        if v == FORMAT_VERSION { Ok(Version) } else {
            Err(format!("unsupported project format version {v} (this build reads version {FORMAT_VERSION})"))
        }
    }
}

/// Files a project named that weren't where it said, as where it said and where they are.
pub type Found = Vec<(PathBuf, PathBuf)>;

/// The project as YAML, its paths as they are.
pub fn to_string(project: &Project) -> Result<String, FileError> {
    crate::yaml::to_string(project).map_err(FileError::Encode)
}

/// The project as its file at `path` holds it: media in the file's folder, or a folder inside
/// it, is named from there with forward slashes, so the folder can move, or open on another
/// system, and still find it. Media elsewhere keeps its absolute path, as REAPER does.
pub fn to_string_at(project: &Project, path: &Path) -> Result<String, FileError> {
    encode_at(project.clone(), path)
}

fn encode_at(mut named: Project, path: &Path) -> Result<String, FileError> {
    let dir = folder(path)?;
    paths::files_mut(&mut named, &mut |f| {
        if let Some(r) = paths::relative(f, &dir) {
            *f = PathBuf::from(r);
        }
    });
    to_string(&named)
}

pub fn from_str(text: &str) -> Result<Project, FileError> {
    serde_yaml_ng::from_str(text).map_err(|e| FileError::Decode(e.to_string()))
}

/// The folder a project file at `path` is in, absolute.
pub fn folder(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    Ok(path.parent().map(Path::to_path_buf).unwrap_or(path))
}

fn stage(text: &str, path: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(folder(path)?)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

/// Atomically replace a UTF-8 file, including application-owned YAML.
pub fn write(text: &str, path: &Path) -> Result<(), FileError> {
    stage(text, path)?.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Save the project as its own file, its media named from the file's folder.
pub fn save(project: &Project, path: &Path) -> Result<(), FileError> {
    save_snapshot(project.clone(), path)
}

/// Consume a staged copy so naming its media relative to the destination needs no second clone.
pub fn save_snapshot(project: Project, path: &Path) -> Result<(), FileError> {
    save_snapshot_with_backups(project, path, &crate::settings::Backups::default())
}

/// Stage the entire replacement before changing history. Only a successful
/// atomic replacement authorizes pruning older versions.
pub fn save_snapshot_with_backups(project: Project, path: &Path, backups: &crate::settings::Backups) -> Result<(), FileError> {
    if backup::is_history(path) {
        return Err(std::io::Error::other("Save outside the project history folder").into());
    }
    let tmp = stage(&encode_at(project, path)?, path)?;
    let history = backup::preserve(path, backups)?;
    tmp.persist(path).map_err(|e| e.error)?;
    if let Some(dir) = history { backup::prune(&dir, backups.keep); }
    Ok(())
}

/// Publish a numbered project only if no other writer claimed that name.
pub fn save_new_snapshot(project: Project, path: &Path) -> Result<(), FileError> {
    if backup::is_history(path) {
        return Err(std::io::Error::other("Save outside the project history folder").into());
    }
    stage(&encode_at(project, path)?, path)?.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

/// Save a copy kept away from the project's folder, such as an autosave: every path stays
/// absolute so it finds the media wherever it's kept, as REAPER's saved copies do.
pub fn save_copy(project: &Project, path: &Path) -> Result<(), FileError> {
    write(&to_string(project)?, path)
}

/// Keep the recovery destination and the snapshot in the same atomic write.
/// A YAML comment keeps this readable by older versions as an ordinary project.
pub fn save_recovery(project: &Project, path: &Path, original: Option<&Path>) -> Result<(), FileError> {
    let original = serde_json::to_string(&original.map(|p| p.to_string_lossy())).map_err(|e| FileError::Decode(e.to_string()))?;
    let text = format!("# daw-original {original}\n{}", to_string(project)?);
    write(&text, path)
}

pub fn recovery_original(path: &Path, legacy: &Path) -> Option<PathBuf> {
    use std::io::{BufRead, BufReader};
    let line = BufReader::new(std::fs::File::open(path).ok()?).lines().next()?.ok()?;
    if let Some(json) = line.strip_prefix("# daw-original ") {
        return serde_json::from_str::<Option<PathBuf>>(json).ok().flatten();
    }
    std::fs::read_to_string(legacy).ok().filter(|s| !s.is_empty()).map(PathBuf::from)
}

pub fn load(path: &Path) -> Result<Project, FileError> {
    read(path).map(|(p, _)| p)
}

/// Read the project at `path`. Paths named from its folder become absolute again, so the
/// project in memory holds only absolute paths, and a file that isn't where it says is looked
/// for by name in the folder and those inside it, the project then pointing at what's found.
pub fn read(path: &Path) -> Result<(Project, Found), FileError> {
    let dir = folder(path)?;
    if let Some(base) = backup::base(&dir) {
        let text = std::fs::read_to_string(path)?;
        return decode_in(&text, &backup::media_folder(&text, base)?);
    }
    read_in(path, &dir)
}

/// Read the project at `path` as though it were kept in `dir`: for a copy kept elsewhere,
/// such as an autosave, whose missing media is looked for in the project's own folder.
pub fn read_in(path: &Path, dir: &Path) -> Result<(Project, Found), FileError> {
    decode_in(&std::fs::read_to_string(path)?, dir)
}

fn decode_in(text: &str, dir: &Path) -> Result<(Project, Found), FileError> {
    let mut p = from_str(text)?;
    p.assign_item_ids();
    paths::files_mut(&mut p, &mut |f| *f = paths::absolute(f, dir));
    let found = paths::relink(&mut p, &paths::Finder::new(dir));
    Ok((p, found))
}

/// Register a reader here to support a project format in the browser, scripts, CLI and UI.
/// Imports have no writable project path until saved in the native format.
pub struct Format {
    pub name: &'static str,
    pub extension: &'static str,
    pub native: bool,
    load: fn(&Path) -> Result<Loaded, FileError>,
}

pub struct Loaded {
    pub project: Project,
    pub found: Found,
    pub warnings: Vec<String>,
}

fn native(path: &Path) -> Result<Loaded, FileError> {
    read(path).map(|(project, found)| Loaded { project, found, warnings: Vec::new() })
}

pub const FORMATS: &[Format] = &[
    Format { name: "daw", extension: EXTENSION, native: true, load: native },
    Format { name: "REAPER", extension: crate::rpp::EXTENSION, native: false, load: |path| crate::rpp::load_report(path).map(|(project, warnings)| Loaded { project, found: Found::new(), warnings }) },
];

pub fn format(path: &Path) -> Option<&'static Format> {
    let ext = path.extension()?.to_str()?;
    FORMATS.iter().find(|f| ext.eq_ignore_ascii_case(f.extension))
}

pub fn import_format(path: &Path) -> Option<&'static Format> {
    format(path).filter(|f| !f.native)
}

pub fn open(path: &Path) -> Result<Project, FileError> {
    open_found(path).map(|(p, _)| p)
}

pub fn open_found(path: &Path) -> Result<(Project, Found), FileError> {
    open_report(path).map(|r| (r.project, r.found))
}

pub fn open_report(path: &Path) -> Result<Loaded, FileError> {
    format(path).map_or_else(|| native(path), |f| (f.load)(path))
}

pub fn is_project(path: &Path) -> bool {
    format(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{FxSlot, PluginFormat, TrackSend};

    #[test]
    fn project_round_trips_through_yaml() {
        let mut p = Project::default();
        let mut a = p.new_track();
        let b = p.new_track();
        a.color = Some(crate::Rgb(0xFF8A4C));
        a.fx.push(FxSlot::plugin("EQ", PluginFormat::Clap, crate::plugin::PluginRef::new("com.example.eq", "", None)));
        a.sends.push(TrackSend { level_db: -6.0, ..TrackSend::new(b.id) });
        p.tracks.push(a);
        p.tracks.push(b);
        p.tempo.bpm = 128.0;
        let mut eq = crate::fx::Eq::default();
        eq.add(crate::fx::EqBand { placement: crate::fx::Placement::Side, ..crate::fx::EqBand::at(2500.0, -3.0) });
        p.master.fx.push(FxSlot::builtin(crate::Builtin::Eq(eq)));
        p.master.volume_db = f32::NEG_INFINITY;
        p.loop_range = (1.5, 9.25);
        let text = to_string(&p).unwrap();
        assert!(text.starts_with("name:"), "{text}");
        assert!(text.contains("color: '#") && text.contains("- band: 1"), "{text}");
        assert_eq!(from_str(&text).unwrap(), p);
    }

    #[test]
    fn unversioned_projects_upgrade_and_future_versions_fail() {
        let p = Project::default();
        let text = to_string(&p).unwrap();
        let tag = format!("format_version: {FORMAT_VERSION}");
        assert!(text.contains(&tag));
        assert_eq!(from_str(&text.replace(&tag, "")).unwrap(), p);
        let future = text.replace(&tag, "format_version: 999");
        assert!(from_str(&future).unwrap_err().to_string().contains("unsupported project format version 999"));
    }

    #[test]
    fn bad_files_report_an_error() {
        assert!(matches!(from_str("not a project"), Err(FileError::Decode(_))));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = crate::scratch::path(&format!("daw-file-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn media(p: &Project) -> Vec<PathBuf> {
        p.media().map(Path::to_path_buf).collect()
    }

    /// The paths as the file at `path` names them.
    fn named(path: &Path) -> Vec<PathBuf> {
        media(&from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
    }

    /// A file on another drive, or volume, that isn't there.
    fn other_drive() -> PathBuf {
        if cfg!(windows) { PathBuf::from("Q:\\Samples\\snare.wav") } else { PathBuf::from("/Volumes/Other/Samples/snare.wav") }
    }

    /// A project in `root/Song` playing a file in its folder, one in a folder inside it, one in
    /// the folder above and one on another drive.
    fn song(root: &Path) -> (PathBuf, Project) {
        let dir = root.join("Song");
        std::fs::create_dir_all(dir.join("Audio").join("Takes")).unwrap();
        std::fs::write(dir.join("kick.wav"), b"k").unwrap();
        std::fs::write(dir.join("Audio").join("Takes").join("gtr.wav"), b"g").unwrap();
        std::fs::write(root.join("loop.wav"), b"l").unwrap();
        let mut p = Project::default();
        let mut t = p.new_track();
        for (k, f) in [dir.join("kick.wav"), dir.join("Audio").join("Takes").join("gtr.wav"), root.join("loop.wav"), other_drive()].into_iter().enumerate() {
            t.items.push(crate::project::Item::audio(f, k as f64, 1.0));
        }
        p.tracks.push(t);
        (dir.join("Song.daw"), p)
    }

    #[test]
    fn media_in_the_folder_is_saved_from_it_and_the_rest_stays_absolute() {
        let root = scratch("save");
        let (file, p) = song(&root);
        save(&p, &file).unwrap();
        assert_eq!(named(&file), [PathBuf::from("kick.wav"), PathBuf::from("Audio/Takes/gtr.wav"), root.join("loop.wav"), other_drive()]);
        let (back, found) = read(&file).unwrap();
        assert_eq!(media(&back), media(&p), "absolute again in memory");
        assert!(found.is_empty());
    }

    #[test]
    fn every_path_a_project_holds_is_saved_from_its_folder_and_read_back() {
        let dir = scratch("every");
        let (p, n) = crate::paths::tests::every_path(&dir);
        let file = dir.join("Every.daw");
        save(&p, &file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(&*dir.to_string_lossy()), "every path is named from the folder:\n{text}");
        let mut raw = from_str(&text).unwrap();
        let mut relative = 0;
        crate::paths::files_mut(&mut raw, &mut |f| relative += usize::from(f.is_relative()));
        assert_eq!(relative, n);
        let mut want = p;
        want.assign_item_ids();
        assert_eq!(load(&file).unwrap(), want);
    }

    #[test]
    fn moving_the_project_folder_keeps_every_link_inside_it() {
        let root = scratch("move");
        let (file, p) = song(&root);
        save(&p, &file).unwrap();
        let moved = root.join("Moved");
        std::fs::rename(root.join("Song"), &moved).unwrap();
        let (back, found) = read(&moved.join("Song.daw")).unwrap();
        assert_eq!(media(&back), [moved.join("kick.wav"), moved.join("Audio").join("Takes").join("gtr.wav"), root.join("loop.wav"), other_drive()]);
        assert!(back.media().take(3).all(Path::exists));
        assert!(found.is_empty());
    }

    #[test]
    fn saving_somewhere_new_names_media_from_there() {
        let root = scratch("save-as");
        let (_, p) = song(&root);
        let above = root.join("Mix.daw");
        save(&p, &above).unwrap();
        assert_eq!(named(&above), [PathBuf::from("Song/kick.wav"), PathBuf::from("Song/Audio/Takes/gtr.wav"), PathBuf::from("loop.wav"), other_drive()]);
        let inside = root.join("Song").join("Audio").join("Takes").join("Take.daw");
        save(&p, &inside).unwrap();
        assert_eq!(named(&inside), [root.join("Song").join("kick.wav"), PathBuf::from("gtr.wav"), root.join("loop.wav"), other_drive()], "files above the new folder stay absolute");
        let away = root.join("Elsewhere").join("Away.daw");
        std::fs::create_dir_all(away.parent().unwrap()).unwrap();
        save(&p, &away).unwrap();
        assert_eq!(named(&away), media(&p));
        for f in [above, inside, away] {
            assert_eq!(media(&load(&f).unwrap()), media(&p), "{}", f.display());
        }
    }

    #[test]
    fn a_file_that_moved_is_found_by_name_and_saved_where_it_was_found() {
        let root = scratch("found");
        let (file, p) = song(&root);
        save(&p, &file).unwrap();
        let dir = root.join("Song");
        std::fs::create_dir_all(dir.join("Old")).unwrap();
        std::fs::rename(dir.join("Audio").join("Takes").join("gtr.wav"), dir.join("Old").join("gtr.wav")).unwrap();
        let (back, found) = read(&file).unwrap();
        assert_eq!(found, [(dir.join("Audio").join("Takes").join("gtr.wav"), dir.join("Old").join("gtr.wav"))]);
        assert_eq!(media(&back)[1], dir.join("Old").join("gtr.wav"));
        assert_eq!(media(&back)[3], other_drive(), "nothing of that name, so it stays missing");
        save(&back, &file).unwrap();
        assert_eq!(named(&file)[1], PathBuf::from("Old/gtr.wav"));
    }

    #[test]
    fn either_separator_reads_on_every_system() {
        let root = scratch("separators");
        let (file, p) = song(&root);
        let text = to_string_at(&p, &file).unwrap();
        assert!(text.contains("path: Audio/Takes/gtr.wav"), "forward slashes, so Windows, macOS and Linux all read it:\n{text}");
        std::fs::write(&file, text.replace("path: Audio/Takes/gtr.wav", "path: Audio\\Takes\\gtr.wav")).unwrap();
        assert_eq!(media(&load(&file).unwrap()), media(&p));
    }

    #[test]
    fn a_copy_kept_elsewhere_keeps_absolute_paths_and_looks_in_the_project_folder() {
        let root = scratch("copy");
        let (_, p) = song(&root);
        let copy = root.join("autosave").join("autosave.daw");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        save_copy(&p, &copy).unwrap();
        assert_eq!(named(&copy), media(&p));
        let dir = root.join("Song");
        std::fs::rename(dir.join("kick.wav"), dir.join("Audio").join("kick.wav")).unwrap();
        let (back, found) = read_in(&copy, &dir).unwrap();
        assert_eq!(media(&back)[0], dir.join("Audio").join("kick.wav"));
        assert_eq!(found.len(), 1);
    }
}
