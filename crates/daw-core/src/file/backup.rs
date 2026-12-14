//! Manual native saves. Recovery snapshots are deliberately separate.
use super::FileError;
use crate::settings::Backups;
use std::{fs, io, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const ROOT: &str = ".daw-history";
const ORIGINAL: &str = "# daw-backup-home ";

pub fn folder(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).join(ROOT).join(path.file_name().unwrap_or_default())
}

fn custom(backups: &Backups) -> Option<&Path> {
    backups.folder.as_deref().filter(|p| !p.as_os_str().is_empty())
}

pub fn folder_with(path: &Path, backups: &Backups) -> PathBuf {
    let Some(root) = custom(backups) else { return folder(path) };
    // A single backup drive can contain many different projects named
    // Song.daw. Use stable FNV-1a rather than a process-specific hash.
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let key = absolute.as_os_str().as_encoded_bytes().iter().fold(0xcbf29ce484222325_u64, |h, b| {
        let b = if cfg!(windows) { b.to_ascii_lowercase() } else { *b };
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!("-{key:016x}"));
    root.join(ROOT).join(name)
}

pub fn previous(path: &Path, backups: &Backups) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push(".previous.daw");
    folder_with(path, backups).join(name)
}

pub fn is_history(path: &Path) -> bool {
    path.parent().is_some_and(|dir| dir.iter().any(|part| part.eq_ignore_ascii_case(ROOT)))
}

pub(super) fn base(dir: &Path) -> Option<&Path> {
    let root = dir.parent()?;
    if root.file_name()?.eq_ignore_ascii_case(ROOT) { root.parent() } else { None }
}

/// Local backups travel with the project. Only an external copy needs to
/// remember the original folder. The rest of the file is byte-for-byte intact.
pub(super) fn media_folder(text: &str, local: &Path) -> Result<PathBuf, FileError> {
    let Some(json) = text.lines().next().and_then(|s| s.strip_prefix(ORIGINAL)) else { return Ok(local.to_owned()) };
    serde_json::from_str(json).map_err(|e| FileError::Decode(e.to_string()))
}

/// Return a directory to prune only when a new numbered copy was committed.
pub(super) fn preserve(path: &Path, backups: &Backups) -> Result<Option<PathBuf>, FileError> {
    match fs::metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(io::Error::other("Expected a regular project file").into()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut text = fs::read_to_string(path)?;
    // Never displace a usable previous version with a damaged project, or
    // overwrite a file written by a newer DAW. The user can still Save As.
    super::from_str(&text).map_err(|e| FileError::Decode(format!("Cannot replace the existing file. Save under another name. {e}")))?;
    if !backups.previous && !backups.timestamped { return Ok(None); }
    let dir = folder_with(path, backups);
    fs::create_dir_all(&dir)?;
    if custom(backups).is_some() {
        let home = serde_json::to_string(&super::folder(path)?).map_err(|e| FileError::Decode(e.to_string()))?;
        text.insert_str(0, &format!("{ORIGINAL}{home}\n"));
    }
    if backups.timestamped {
        let mut stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let mut tmp = super::stage(&text, &dir.join("version.daw"))?;
        loop {
            let file = dir.join(format!("save-{stamp:020}.daw"));
            match tmp.persist_noclobber(file) {
                Ok(_) => break,
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                    tmp = e.file;
                    stamp += 1;
                }
                Err(e) => return Err(e.error.into()),
            }
        }
    }
    if backups.previous { super::write(&text, &previous(path, backups))?; }
    Ok(backups.timestamped.then_some(dir))
}

pub(super) fn prune(dir: &Path, keep: usize) {
    if keep == 0 { return; }
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files: Vec<_> = entries.flatten().filter_map(|e| {
        let name = e.file_name();
        let digits = name.to_str()?.strip_prefix("save-")?.strip_suffix(".daw")?;
        (digits.len() == 20 && digits.bytes().all(|b| b.is_ascii_digit())).then(|| e.path())
    }).collect();
    files.sort_unstable();
    for old in files.iter().rev().skip(keep) { let _ = fs::remove_file(old); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Project, file::{load, save, save_snapshot_with_backups}};

    #[test]
    fn invalid_overwrite_keeps_the_previous_good_project_and_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Song.daw");
        let policy = Backups::default();
        let prev = previous(&path, &policy);
        save(&Project::default(), &path).unwrap();
        let good = fs::read(&path).unwrap();
        save(&Project::default(), &path).unwrap();
        fs::write(&path, "not a project").unwrap();
        for enabled in [true, false] {
            let options = Backups { previous: enabled, timestamped: enabled, ..Default::default() };
            assert!(save_snapshot_with_backups(Project::default(), &path, &options).is_err());
            assert_eq!(fs::read(&prev).unwrap(), good);
            assert_eq!(fs::read(&path).unwrap(), b"not a project");
            assert_eq!(fs::read_dir(folder(&path)).unwrap().count(), 2);
        }
    }

    #[test]
    fn backup_modes_are_independent_and_zero_keep_is_unlimited() {
        let dir = tempfile::tempdir().unwrap();
        for previous_enabled in [true, false] {
            for timestamped in [true, false] {
                let path = dir.path().join(format!("song-{previous_enabled}-{timestamped}.daw"));
                let policy = Backups { previous: previous_enabled, timestamped, keep: 0, ..Default::default() };
                for i in 0..4 {
                    let p = Project { name: i.to_string(), ..Default::default() };
                    save_snapshot_with_backups(p, &path, &policy).unwrap();
                }
                assert_eq!(load(&path).unwrap().name, "3");
                let prev = previous(&path, &policy);
                assert_eq!(prev.exists(), previous_enabled);
                if previous_enabled { assert_eq!(load(&prev).unwrap().name, "2"); }
                let count = fs::read_dir(folder(&path)).map_or(0, |entries| entries.count());
                assert_eq!(count, usize::from(previous_enabled) + 3 * usize::from(timestamped));
            }
        }
    }

    #[test]
    fn legacy_local_backups_find_media_when_project_folder_moves() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Song");
        let path = home.join("Song.daw");
        fs::create_dir_all(folder(&path)).unwrap();
        let mut project = Project::default();
        let media = home.join("bass.wav");
        fs::write(&media, b"bass").unwrap();
        let mut track = project.new_track();
        track.items.push(crate::Item::audio(&media, 0., 1.));
        project.tracks.push(track);
        save(&project, &path).unwrap();
        let name = "save-01234567891234567890.daw";
        fs::copy(&path, folder(&path).join(name)).unwrap();
        let moved = dir.path().join("Relocated");
        fs::rename(home, &moved).unwrap();
        let restored = load(&folder(&moved.join("Song.daw")).join(name)).unwrap();
        assert_eq!(restored.media().next().unwrap(), moved.join("bass.wav"));
    }
}
