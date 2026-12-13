//! Manual save history. Media stays relative to the live project folder.
use std::{fs, io, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const ROOT: &str = ".daw-history";
const KEEP: usize = 20;

pub fn folder(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).join(ROOT).join(path.file_name().unwrap_or_default())
}

pub(crate) fn base(path: &Path) -> Option<&Path> {
    let root = path.parent()?.parent()?;
    root.file_name()?.eq_ignore_ascii_case(ROOT).then(|| root.parent()).flatten()
}

pub(crate) fn preserve(path: &Path) -> io::Result<()> {
    if !path.try_exists()? { return Ok(()) }
    if !fs::metadata(path)?.is_file() { return Err(io::Error::other("Expected a regular project file")) }
    let dir = folder(path);
    fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dest = dir.join(format!("save-{stamp:020}.daw"));
    let mut src = fs::File::open(path)?;
    let mut out = fs::File::create_new(&dest)?;
    let result = io::copy(&mut src, &mut out).and_then(|_| out.sync_all());
    drop(out);
    if result.is_err() { let _ = fs::remove_file(dest); }
    result
}

pub(crate) fn prune(path: &Path) {
    let Ok(entries) = fs::read_dir(folder(path)) else { return };
    let mut files: Vec<_> = entries.flatten().filter_map(|e| {
        let name = e.file_name();
        let digits = name.to_str()?.strip_prefix("save-")?.strip_suffix(".daw")?;
        (digits.len() == 20 && digits.bytes().all(|b| b.is_ascii_digit())).then(|| e.path())
    }).collect();
    files.sort_unstable();
    for old in files.iter().rev().skip(KEEP) { let _ = fs::remove_file(old); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaMode, Project, write, open};

    #[test]
    fn history_restores_as_copy_and_rotates_only_our_saves() {
        let dir = daw_core::scratch::path("save-history");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Song.daw");
        let mut p = Project::default();
        for _ in 0..KEEP+2 {
            write(p.clone(), path.clone(), MediaMode::Leave).unwrap();
            let t = p.new_track();
            p.tracks.push(t);
        }
        let extra = folder(&path).join("notes.daw");
        fs::write(&extra, "keep").unwrap();
        prune(&path);
        let mut files: Vec<_> = fs::read_dir(folder(&path)).unwrap().map(|e| e.unwrap().path()).filter(|f| f != &extra).collect();
        files.sort();
        assert_eq!(files.len(), KEEP);
        assert!(extra.exists());
        let last = files.pop().unwrap();
        let copy = open(&last).unwrap();
        assert!(copy.path.is_none());
        assert_eq!(copy.project.tracks.len(), KEEP);
        assert!(write(p, last, MediaMode::Leave).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
