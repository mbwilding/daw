//! Saving a project somewhere new with its media: copied or moved into the project's own
//! folder, as Reaper's Save As does.

use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder inside a project's folder that holds its media, recordings included.
pub const MEDIA_DIR: &str = "Audio";

/// The folder inside the media folder that holds instruments' samples, each in a folder named
/// as the one it came from, so a library's files stay together and keep their names.
pub const SAMPLES_DIR: &str = "Samples";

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
    /// Instruments' samples copied when moving, as a library's files may be other projects' too.
    pub samples_kept: usize,
    /// Files the project points at that don't exist.
    pub missing: Vec<PathBuf>,
    /// Files that couldn't be copied or moved, with why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Until commit the staged copies are ours to clean up on failure.
#[derive(Default)]
pub struct Staged {
    paths: HashMap<PathBuf, PathBuf>,
    remove: Vec<(PathBuf, std::fs::Metadata)>,
    report: Gathered,
    committed: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.committed {
            for path in self.paths.values() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

impl Staged {
    /// The destination project is durable. Its media must survive even when the UI closes
    /// before accepting the result. Only the live session can authorize source removal.
    pub fn published(mut self) -> Self {
        self.committed = true;
        self
    }

    pub fn apply(&self, project: &mut Project, history: &mut crate::History) {
        if !self.paths.is_empty() {
            let mut remap = |path: &mut PathBuf| {
                if let Some(to) = self.paths.get(path) {
                    path.clone_from(to);
                }
            };
            crate::paths::files_mut(project, &mut remap);
            history.files_mut(&mut remap);
        }
    }

    /// File deletion can run on a worker after the live session points at the new media.
    pub fn finish(mut self, allow_move: bool) -> Gathered {
        assert!(self.committed, "publish the project before removing originals");
        if !allow_move {
            self.remove.clear();
        }
        for (path, original) in self.remove.drain(..) {
            // A recorder or external editor may have changed the source during a long save.
            if !std::fs::metadata(&path).is_ok_and(|now| now.len() == original.len() && now.modified().ok() == original.modified().ok()) {
                self.report.failed.push((path, "source changed during save, kept original".into()));
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    self.report.copied -= 1;
                    self.report.moved += 1;
                }
                Err(e) => self.report.failed.push((path, format!("copied, but the original couldn't be removed: {e}"))),
            }
        }
        std::mem::take(&mut self.report)
    }
}

fn copy_unique(folder: &Path, from: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let mut input = std::fs::File::open(from)?;
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    std::io::copy(&mut input, &mut tmp)?;
    tmp.as_file().sync_all()?;
    let stem = from.file_stem().unwrap_or_default();
    for n in 1.. {
        let mut name = stem.to_os_string();
        if n > 1 {
            name.push(format!(" ({n})"));
        }
        if let Some(ext) = from.extension() {
            name.push(".");
            name.push(ext);
        }
        let to = folder.join(name);
        match tmp.persist_noclobber(&to) {
            Ok(_) => return Ok(to),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.error),
        }
    }
    unreachable!()
}

/// Classify every use before moving anything. Only the disposable snapshot changes here.
pub fn stage(snapshot: &mut Project, dir: &Path, mode: MediaMode) -> std::io::Result<Staged> {
    let mut staged = Staged::default();
    if mode == MediaMode::Leave {
        return Ok(staged);
    }
    let media = dir.join(MEDIA_DIR);
    let mut uses = HashMap::new();
    let mut order = Vec::new();
    crate::paths::each(snapshot, &mut |kind, path| {
        if path.as_os_str().is_empty() || crate::builtin::is_builtin(path) {
            return;
        }
        let sample = uses.entry(path).or_insert_with(|| {
            order.push(path);
            false
        });
        *sample |= kind == crate::paths::Kind::Sample;
    });
    // A sample can also be referenced through a symlink, a different case or a path with "..".
    let mut protected = std::collections::HashSet::new();
    if mode == MediaMode::Move {
        for (&path, &sample) in &uses {
            if sample && let Ok(real) = path.canonicalize() {
                protected.insert(real);
            }
        }
    }
    for path in order {
        if path.starts_with(&media) {
            continue;
        }
        let metadata = match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                staged.report.missing.push(path.clone());
                continue;
            }
            result => result?,
        };
        let sample = uses[path] || (!protected.is_empty() && protected.contains(&path.canonicalize()?));
        if !metadata.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} is not a media file", path.display())));
        }
        let folder = if sample {
            media.join(SAMPLES_DIR).join(path.parent().and_then(Path::file_name).unwrap_or_default())
        } else {
            media.clone()
        };
        let to = copy_unique(&folder, path)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        staged.report.copied += 1;
        if mode == MediaMode::Move {
            if sample {
                staged.report.samples_kept += 1;
            } else {
                staged.remove.push((path.clone(), metadata));
            }
        }
        staged.paths.insert(path.clone(), to);
    }
    crate::paths::files_mut(snapshot, &mut |path| {
        if let Some(to) = staged.paths.get(path) {
            path.clone_from(to);
        }
    });
    Ok(staged)
}

#[cfg(test)]
fn gather(p: &mut Project, dir: &Path, mode: MediaMode) -> Gathered {
    let staged = stage(&mut p.clone(), dir, mode).unwrap().published();
    staged.apply(p, &mut crate::History::default());
    staged.finish(true)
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
        let d = crate::scratch::path(&format!("daw-gather-{name}"));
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
    fn a_source_changed_while_saving_is_kept() {
        let root = scratch("changed");
        let path = root.join("input.wav");
        std::fs::write(&path, b"before").unwrap();
        let mut p = project_with(&[&path]);
        let staged = stage(&mut p.clone(), &root.join("Song"), MediaMode::Move).unwrap();
        std::fs::write(&path, b"more audio").unwrap();
        let staged = staged.published();
        staged.apply(&mut p, &mut crate::History::default());
        let report = staged.finish(true);
        assert_eq!((report.moved, report.copied, report.failed.len()), (0, 1, 1));
        assert_eq!(std::fs::read(path).unwrap(), b"more audio");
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
    fn instrument_samples_keep_their_folders_and_are_copied_even_when_moving() {
        use crate::instrument::{Instrument, Sampler, Zone};
        let root = scratch("samples");
        let (strings, piano) = (root.join("Library").join("Strings"), root.join("Library").join("Piano"));
        std::fs::create_dir_all(&strings).unwrap();
        std::fs::create_dir_all(&piano).unwrap();
        for f in [strings.join("C4.wav"), strings.join("G4.wav"), piano.join("C4.wav")] {
            std::fs::write(f, b"s").unwrap();
        }
        std::fs::write(root.join("vox.wav"), b"v").unwrap();
        let mut p = project_with(&[&root.join("vox.wav")]);
        let zone = |path: PathBuf| Zone { path, root: 60, low: 0, high: 127 };
        let sampler = Sampler { zones: vec![zone(strings.join("C4.wav")), zone(strings.join("G4.wav")), zone(piano.join("C4.wav"))], one_shot: false, attack: 0.0, release: 0.1, gain_db: 0.0 };
        p.tracks[0].fx.push(crate::project::FxSlot::instrument(Instrument::Sampler(sampler)));
        let dir = root.join("Song");
        let g = gather(&mut p, &dir, MediaMode::Move);
        let samples = dir.join(MEDIA_DIR).join(SAMPLES_DIR);
        assert_eq!((g.moved, g.copied, g.samples_kept), (1, 3, 3));
        let mut paths: Vec<PathBuf> = p.media().map(Path::to_path_buf).collect();
        paths.sort();
        let mut want = vec![dir.join(MEDIA_DIR).join("vox.wav"), samples.join("Piano").join("C4.wav"), samples.join("Strings").join("C4.wav"), samples.join("Strings").join("G4.wav")];
        want.sort();
        assert_eq!(paths, want);
        assert!(strings.join("C4.wav").exists() && piano.join("C4.wav").exists(), "the library stays whole");
        assert!(!root.join("vox.wav").exists(), "the project's own media moved");
        assert_eq!(gather(&mut p, &dir, MediaMode::Copy).copied, 0, "gathered samples stay put");
    }

    #[test]
    fn a_project_can_have_a_folder_of_its_own() {
        let f = Path::new("C:/Music");
        assert_eq!(project_path(f, "Night", true), f.join("Night").join("Night.daw"));
        assert_eq!(project_path(f, " ", false), f.join("Untitled.daw"));
    }
}
