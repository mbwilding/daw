//! Saving a project somewhere new with its media: copied or moved into the project's own
//! folder, as Reaper's Save As does.

use crate::project::{Project, Source};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder inside a project's folder that holds its media, recordings included.
pub const MEDIA_DIR: &str = "Audio";

/// What Save As does with the files a project plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaMode {
    /// Leave every file where it is.
    Leave,
    /// Copy every file into the project's media folder.
    #[default]
    Copy,
    /// Move every file into the project's media folder, out of where it was.
    Move,
}

impl MediaMode {
    pub const ALL: [MediaMode; 3] = [MediaMode::Leave, MediaMode::Copy, MediaMode::Move];

    pub fn label(self) -> &'static str {
        match self {
            MediaMode::Leave => "Leave media where it is",
            MediaMode::Copy => "Copy all media into project directory",
            MediaMode::Move => "Move all media into project directory",
        }
    }
}

/// What gathering did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Gathered {
    pub copied: usize,
    pub moved: usize,
    /// Files the project points at that don't exist.
    pub missing: Vec<PathBuf>,
    /// Files that couldn't be copied or moved, with why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Every media path in the project, for rewriting.
fn paths_mut(p: &mut Project) -> Vec<&mut PathBuf> {
    let mut out = Vec::new();
    for t in &mut p.tracks {
        for i in &mut t.items {
            for take in &mut i.takes {
                if let Source::Audio { path } | Source::Image { path } = &mut take.source {
                    out.push(path);
                }
            }
        }
        if let Some(crate::instrument::Instrument::Sampler(s)) = &mut t.instrument {
            out.extend(s.zones.iter_mut().map(|z| &mut z.path));
        }
    }
    out
}

/// A name in `dir` for `from` that no other file has taken.
fn free_name(dir: &Path, from: &Path, taken: &mut Vec<PathBuf>) -> PathBuf {
    let stem = from.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "media".into());
    let ext = from.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") };
        let to = dir.join(name);
        if !to.exists() && !taken.contains(&to) {
            taken.push(to.clone());
            return to;
        }
        n += 1;
    }
}

/// Move a file, copying it across drives. `Ok(Some(why))` when it was copied but the original
/// couldn't be removed, as when something still has it open.
fn move_file(from: &Path, to: &Path) -> std::io::Result<Option<String>> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(None);
    }
    std::fs::copy(from, to)?;
    Ok(std::fs::remove_file(from).err().map(|e| format!("copied, but the original couldn't be removed: {e}")))
}

/// Copy or move every file the project plays into `dir`'s media folder and point the project
/// at the new files. Files already in that folder stay put. A file used in several places is
/// copied once.
pub fn gather(p: &mut Project, dir: &Path, mode: MediaMode) -> Gathered {
    let mut out = Gathered::default();
    if mode == MediaMode::Leave {
        return out;
    }
    let media = dir.join(MEDIA_DIR);
    let mut done: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut taken = Vec::new();
    for path in paths_mut(p) {
        if let Some(to) = done.get(path.as_path()) {
            *path = to.clone();
            continue;
        }
        if path.parent() == Some(media.as_path()) {
            continue;
        }
        if !path.is_file() {
            if !out.missing.contains(path) {
                out.missing.push(path.clone());
            }
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&media) {
            out.failed.push((path.clone(), e.to_string()));
            continue;
        }
        let to = free_name(&media, path, &mut taken);
        let result = match mode {
            MediaMode::Move => move_file(path, &to),
            _ => std::fs::copy(path.as_path(), &to).map(|_| None),
        };
        match result {
            Ok(kept) => {
                match (mode, kept) {
                    (MediaMode::Move, None) => out.moved += 1,
                    (_, Some(why)) => {
                        out.copied += 1;
                        out.failed.push((path.clone(), why));
                    }
                    _ => out.copied += 1,
                }
                done.insert(path.clone(), to.clone());
                *path = to;
            }
            Err(e) => out.failed.push((path.clone(), e.to_string())),
        }
    }
    out
}

/// Where Save As puts a project called `name` in `folder`: in a folder of its own when
/// `subfolder` is on.
pub fn project_path(folder: &Path, name: &str, subfolder: bool) -> PathBuf {
    let name = name.trim();
    let name = if name.is_empty() { "Untitled" } else { name };
    let dir = if subfolder { folder.join(name) } else { folder.to_path_buf() };
    dir.join(format!("{name}.{}", crate::file::EXTENSION))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Item;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("daw-gather-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn project_with(files: &[&Path]) -> Project {
        let mut p = Project::default();
        let mut t = p.new_track();
        for f in files {
            t.items.push(Item::audio(*f, 0.0, 1.0));
        }
        p.tracks.push(t);
        p
    }

    #[test]
    fn copying_brings_each_file_in_once_and_keeps_names_apart() {
        let root = scratch("copy");
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("kick.wav"), b"1").unwrap();
        std::fs::write(b.join("kick.wav"), b"2").unwrap();
        let missing = root.join("gone.wav");
        let mut p = project_with(&[&a.join("kick.wav"), &b.join("kick.wav"), &a.join("kick.wav"), &missing]);
        let dir = root.join("Song");
        let g = gather(&mut p, &dir, MediaMode::Copy);
        assert_eq!((g.copied, g.moved, g.missing.clone()), (2, 0, vec![missing.clone()]));
        let paths: Vec<PathBuf> = p.media().map(Path::to_path_buf).collect();
        let media = dir.join(MEDIA_DIR);
        assert_eq!(paths, vec![media.join("kick.wav"), media.join("kick (2).wav"), media.join("kick.wav"), missing]);
        assert_eq!(std::fs::read(media.join("kick (2).wav")).unwrap(), b"2");
        assert!(a.join("kick.wav").exists(), "copying leaves the original");
        let again = gather(&mut p, &dir, MediaMode::Copy);
        assert_eq!(again.copied, 0, "files already in the folder stay put");
    }

    #[test]
    fn moving_takes_the_file_away() {
        let root = scratch("move");
        std::fs::write(root.join("pad.wav"), b"x").unwrap();
        let mut p = project_with(&[&root.join("pad.wav")]);
        let g = gather(&mut p, &root.join("Song"), MediaMode::Move);
        assert_eq!(g.moved, 1);
        assert!(!root.join("pad.wav").exists());
        assert!(root.join("Song").join(MEDIA_DIR).join("pad.wav").exists());
    }

    #[test]
    fn a_project_can_have_a_folder_of_its_own() {
        let f = Path::new("C:/Music");
        assert_eq!(project_path(f, "Night", true), f.join("Night").join("Night.daw"));
        assert_eq!(project_path(f, " ", false), f.join("Untitled.daw"));
    }
}
