//! Project lifecycle shared by the desktop and headless sessions.

pub mod import_settings;
mod key_import;
pub mod audio_import;
pub mod recording;
pub mod edit;
pub mod transport;
pub mod report;
pub mod live_notes;
pub mod versions;

/// Queue media needed for the next engine sync, including selected channel
/// views and custom clicks. The session does not own a device or decoder.
pub fn request_media(p: &Project, click: &daw_core::settings::Metronome, mut request: impl FnMut(&Path)) {
    for path in p.media().chain(click.samples()) { request(path); }
    for key in p.tracks.iter().flat_map(|t| &t.items).filter(|i| i.channels.picks().is_some()).filter_map(daw_core::Item::source_key) {
        request(&key);
    }
}

use daw_core::{History, Project, file, gather::{self, Gathered, MediaMode}};
use std::path::{Path, PathBuf};

pub fn project_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into())
}

pub struct Opened {
    pub project: Project,
    pub path: Option<PathBuf>,
    pub found: file::Found,
    pub missing: Vec<PathBuf>,
    pub report: Option<Vec<String>>,
}

pub fn open(path: &Path) -> Result<Opened, String> {
    if versions::is_history(path) && file::import_format(path).is_none() {
        let (project, found) = file::read(path).map_err(|e| format!("Could not restore version: {e}"))?;
        return Ok(Opened { missing: missing_files(&project), project, path: None, found, report: None });
    }
    let file::Loaded { mut project, found, warnings } = file::open_report(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    project.name = project_name(path);
    let missing = missing_files(&project);
    let report = file::import_format(path).map(|f| report::summary(f.name, &project, &missing, warnings));
    Ok(Opened { project, report, path: file::import_format(path).is_none().then(|| path.to_owned()), found, missing })
}

pub fn destination(folder: &Path, name: &str, subfolder: bool) -> Result<PathBuf, String> {
    let name = name.trim();
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Give the project a valid file name without directory separators".into());
    }
    let path = gather::project_path(folder, name, subfolder);
    std::fs::create_dir_all(file::folder(&path).map_err(|e| e.to_string())?).map_err(|e| format!("Could not make the project folder: {e}"))?;
    Ok(path)
}

/// An immutable snapshot crosses to the file worker. Only a successful write may change
/// the live session, which can have newer edits by the time the worker returns.
pub struct Saved {
    pub path: PathBuf,
    staged: gather::Staged,
}

pub fn write(snapshot: Project, path: PathBuf, mode: MediaMode) -> Result<Saved, String> {
    write_with_backups(snapshot, path, mode, &Default::default())
}

pub fn write_with_backups(mut snapshot: Project, path: PathBuf, mode: MediaMode, backups: &daw_core::settings::Backups) -> Result<Saved, String> {
    if let Some(format) = file::import_format(&path) {
        return Err(format!("{} projects only open here: save as a .{} file", format.name, file::EXTENSION));
    }
    if versions::is_history(&path) { return Err("Save outside the project history folder".into()); }
    let dir = file::folder(&path).map_err(|e| e.to_string())?;
    snapshot.name = project_name(&path);
    let staged = gather::stage(&mut snapshot, &dir, mode).map_err(|e| format!("Could not gather media: {e}"))?;
    file::save_snapshot_with_backups(snapshot, &path, backups).map_err(|e| format!("Could not save: {e}"))?;
    Ok(Saved { path, staged: staged.published() })
}

/// A new working version shares the project directory and media. Race-safe
/// publication matters when two running instances pick the same next number.
pub fn write_new_version(mut snapshot: Project, current: &Path) -> Result<Saved, String> {
    let stem = current.file_stem().and_then(|s| s.to_str()).ok_or("Choose a project name using Save As first")?;
    let (base, mut last, width) = match stem.rsplit_once('_') {
        Some((base, suffix)) if !base.is_empty() && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
            (base, suffix.parse::<u64>().map_err(|_| "Project version number is too large")?, suffix.len().max(3)),
        _ => (stem, 0, 3),
    };
    loop {
        last = last.checked_add(1).ok_or("Project version number is too large")?;
        let path = current.with_file_name(format!("{base}_{last:0width$}.daw"));
        match path.symlink_metadata() {
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not check version name: {e}")),
        }
        snapshot.name = project_name(&path);
        match file::save_new_snapshot(snapshot.clone(), &path) {
            Ok(()) => return Ok(Saved { path, staged: gather::Staged::default().published() }),
            Err(file::FileError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not save new version: {e}")),
        }
    }
}

impl Saved {
    pub fn apply(self, project: &mut Project, history: &mut History, current: &mut Option<PathBuf>, revision: u64) -> gather::Staged {
        project.name = project_name(&self.path);
        *current = Some(self.path);
        self.staged.apply(project, history);
        if history.revision() == revision {
            history.mark_saved();
        }
        self.staged
    }
}

pub fn save(project: &mut Project, history: &mut History, current: &mut Option<PathBuf>, path: &Path, mode: MediaMode) -> Result<Gathered, String> {
    save_with_backups(project, history, current, path, mode, &Default::default())
}

pub fn save_with_backups(project: &mut Project, history: &mut History, current: &mut Option<PathBuf>, path: &Path, mode: MediaMode, backups: &daw_core::settings::Backups) -> Result<Gathered, String> {
    let saved = write_with_backups(project.clone(), path.to_owned(), mode, backups)?;
    Ok(saved.apply(project, history, current, history.revision()).finish(true))
}

/// Include artwork, instruments and effects, but skip built-ins and renderable subprojects.
pub fn missing_files(project: &Project) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut missing = Vec::new();
    daw_core::paths::each(project, &mut |_, path| {
        if !path.as_os_str().is_empty() && seen.insert(path) && !daw_core::builtin::is_builtin(path)
            && !path.is_file() && !daw_core::rpp::proxy_of(path).is_some_and(|p| p.is_file())
        {
            missing.push(path.clone());
        }
    });
    missing
}

/// Build the bounded directory index once on a worker, without borrowing the session.
pub fn search(dir: &Path, missing: &[PathBuf]) -> file::Found {
    search_until(dir, missing, &std::sync::atomic::AtomicBool::new(false))
}

pub fn search_until(dir: &Path, missing: &[PathBuf], canceled: &std::sync::atomic::AtomicBool) -> file::Found {
    let finder = daw_core::paths::Finder::scan(dir, canceled);
    missing.iter().take_while(|_| !canceled.load(std::sync::atomic::Ordering::Relaxed)).filter_map(|p| finder.find(p).map(|to| (p.clone(), to))).collect()
}

pub fn relink(project: &mut Project, history: &mut History, found: &file::Found) {
    let paths: std::collections::HashMap<_, _> = found.iter().map(|(from, to)| (from.as_path(), to)).collect();
    let mut changed = false;
    let mut remap = |path: &mut PathBuf| {
        if let Some(to) = paths.get(path.as_path()) && path != *to {
            path.clone_from(to);
            changed = true;
        }
    };
    daw_core::paths::files_mut(project, &mut remap);
    history.files_mut(&mut remap);
    if changed {
        history.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{Edit, Item, FxSlot, instrument::{Instrument, Sampler, Zone}};
    use std::fs;

    fn song(path: &Path) -> Project {
        let mut p = Project::default();
        let mut t = p.new_track();
        t.items.push(Item::audio(path, 0.0, 1.0));
        p.tracks.push(t);
        p
    }

    #[test]
    fn failed_move_rolls_back_and_preserves_the_live_session() {
        let root = tempfile::tempdir().unwrap();
        let wav = root.path().join("kick.wav");
        fs::write(&wav, b"kick").unwrap();
        let mut p = song(&wav);
        let mut current = Some(root.path().join("Old.daw"));
        let mut history = History::default();
        let original = p.name.clone();
        let path = destination(root.path(), "Song", true).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(save(&mut p, &mut history, &mut current, &path, MediaMode::Move).is_err());
        assert_eq!(p.name, original);
        assert_eq!(current.unwrap(), root.path().join("Old.daw"));
        assert!(!history.dirty());
        assert_eq!(p.media().next().unwrap(), wav);
        assert_eq!(fs::read(wav).unwrap(), b"kick");
        assert_eq!(fs::read_dir(path.parent().unwrap().join("Audio")).unwrap().count(), 0);
    }

    #[test]
    fn shared_sample_is_never_moved_and_unrelated_tmp_survives() {
        let root = tempfile::tempdir().unwrap();
        let wav = root.path().join("snare.wav");
        fs::write(&wav, b"snare").unwrap();
        let mut p = song(&wav);
        let zone = Zone { path: wav.clone(), root: 60, low: 0, high: 127 };
        p.tracks[0].fx.push(FxSlot::instrument(Instrument::Sampler(Sampler { zones: vec![zone], one_shot: false, attack: 0.0, release: 0.1, gain_db: 0.0 })));
        let path = destination(root.path(), "Song", true).unwrap();
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, b"unrelated").unwrap();
        let report = save(&mut p, &mut History::default(), &mut None, &path, MediaMode::Move).unwrap();
        assert_eq!((report.copied, report.samples_kept, report.moved), (1, 1, 0));
        assert!(wav.exists());
        assert_eq!(fs::read(tmp).unwrap(), b"unrelated");
        let paths: Vec<_> = p.media().collect();
        assert_eq!(paths[0], paths[1]);
        assert!(paths[0].starts_with(path.parent().unwrap().join("Audio/Samples")));
    }

    #[test]
    fn moving_keeps_undo_and_redo_playable() {
        let root = tempfile::tempdir().unwrap();
        let wav = root.path().join("bass.wav");
        fs::write(&wav, b"bass").unwrap();
        let mut p = song(&wav);
        let track = p.tracks[0].id;
        let mut h = History::default();
        h.apply(&mut p, "replace", Edit::SetItems { track, items: vec![Item::audio(&wav, 1.0, 1.0)] }).unwrap();
        let path = destination(root.path(), "Song", true).unwrap();
        save(&mut p, &mut h, &mut None, &path, MediaMode::Move).unwrap();
        assert!(!wav.exists());
        h.undo(&mut p).unwrap();
        assert!(p.media().next().unwrap().is_file());
        h.redo(&mut p).unwrap();
        assert!(p.media().next().unwrap().is_file());
    }

    #[test]
    fn native_and_imported_projects_share_offline_recovery() {
        let root = tempfile::tempdir().unwrap();
        let native = root.path().join("Session.DAW");
        let imported = root.path().join("Session.RPP");
        file::save(&song(&root.path().join("lost.wav")), &native).unwrap();
        let text = "<REAPER_PROJECT 0.1\n<TRACK\n<ITEM\nPOSITION 0\nLENGTH 1\n<SOURCE WAVE\nFILE lost.wav\n>\n>\n>\n>\n";
        fs::write(&imported, text).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::create_dir(elsewhere.path().join("one")).unwrap();
        let to = elsewhere.path().join("one/lost.wav");
        fs::write(&to, b"source").unwrap();
        for path in [&native, &imported] {
            assert!(file::is_project(path));
            let mut opened = open(path).unwrap();
            assert_eq!(opened.path.is_some(), path == &native);
            assert_eq!(opened.missing.len(), 1);
            let found = search(elsewhere.path(), &opened.missing);
            let mut h = History::default();
            relink(&mut opened.project, &mut h, &found);
            assert!(h.dirty());
            assert_eq!(opened.project.media().next().unwrap(), to);
            assert!(save(&mut opened.project, &mut h, &mut opened.path, &imported, MediaMode::Leave).is_err());
            assert_eq!(fs::read_to_string(&imported).unwrap(), text);
        }
        fs::create_dir(elsewhere.path().join("two")).unwrap();
        fs::write(elsewhere.path().join("two/lost.wav"), b"other").unwrap();
        assert!(search(elsewhere.path(), &[root.path().join("lost.wav")]).is_empty());
    }
}
