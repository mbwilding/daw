//! Shared backup layout for Save and Open previous version.
pub use daw_core::file::backup::{folder, folder_with, is_history, previous};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaMode, Project, open, write, write_with_backups};
    use daw_core::{Item, settings::Backups};
    use std::fs;

    #[test]
    fn simultaneous_new_versions_never_replace_one_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Mix_009.daw");
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|threads| {
            for name in ["First", "Second"] {
                let (path, start) = (&path, &start);
                threads.spawn(move || {
                    let mut project = Project::default();
                    let mut track = project.new_track();
                    track.name = name.into();
                    project.tracks.push(track);
                    start.wait();
                    crate::write_new_version(project, path).unwrap();
                });
            }
        });
        let mut names = ["Mix_010.daw", "Mix_011.daw"].map(|name| {
            let loaded = open(&dir.path().join(name)).unwrap();
            loaded.project.tracks[0].name.clone()
        });
        names.sort();
        assert_eq!(names, ["First", "Second"]);
    }

    #[test]
    fn history_restores_as_copy_and_rotates_only_our_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Song.daw");
        let policy = Backups { keep: 2, ..Default::default() };
        let mut p = Project::default();
        write(p.clone(), path.clone(), MediaMode::Leave).unwrap();
        assert!(!folder(&path).exists());
        fs::create_dir_all(folder(&path)).unwrap();
        let extra = folder(&path).join("notes.daw");
        fs::write(&extra, "keep").unwrap();
        for _ in 0..4 {
            let t = p.new_track();
            p.tracks.push(t);
            write_with_backups(p.clone(), path.clone(), MediaMode::Leave, &policy).unwrap();
        }
        let prev = previous(&path, &policy);
        assert_eq!(prev.file_name().unwrap(), "Song.previous.daw");
        let mut files: Vec<_> = fs::read_dir(folder(&path)).unwrap().map(|e| e.unwrap().path())
            .filter(|f| f != &extra && f != &prev).collect();
        files.sort();
        assert_eq!(files.len(), 2);
        assert_eq!(fs::read_to_string(&extra).unwrap(), "keep");
        assert_eq!(open(&files[0]).unwrap().project.tracks.len(), 2);
        for last in [&files[1], &prev] {
            let copy = open(last).unwrap();
            assert!(copy.path.is_none());
            assert_eq!(copy.project.tracks.len(), 3);
            assert!(write(p.clone(), last.clone(), MediaMode::Leave).is_err());
        }
    }

    #[test]
    fn custom_backups_keep_relative_media_and_identical_project_names_separate() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Backups { folder: Some(dir.path().join("Backups")), ..Default::default() };
        let mut saved = Vec::new();
        for name in ["first", "second"] {
            let home = dir.path().join(name);
            fs::create_dir(&home).unwrap();
            let path = home.join("Mix.daw");
            let media = home.join("bass.wav");
            fs::write(&media, b"bass").unwrap();
            let mut p = Project::default();
            let mut track = p.new_track();
            track.items.push(Item::audio(&media, 0., 1.));
            p.tracks.push(track);
            write_with_backups(p, path.clone(), MediaMode::Leave, &policy).unwrap();
            write_with_backups(Project::default(), path.clone(), MediaMode::Leave, &policy).unwrap();
            assert!(!folder(&path).exists());
            saved.push((folder_with(&path, &policy), media));
        }
        assert_ne!(saved[0].0, saved[1].0);
        for (dir, media) in saved {
            let files = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
            assert_eq!(files.len(), 2);
            for file in files {
                let restored = open(&file).unwrap();
                assert!(restored.path.is_none());
                assert!(restored.missing.is_empty());
                assert_eq!(restored.project.media().next().unwrap(), media);
            }
        }
    }

    #[test]
    fn failed_backup_leaves_live_save_and_staged_media_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Song.daw");
        write(Project::default(), path.clone(), MediaMode::Leave).unwrap();
        let before = fs::read(&path).unwrap();
        let media = dir.path().join("bass.wav");
        fs::write(&media, b"bass").unwrap();
        let mut p = Project::default();
        let mut track = p.new_track();
        track.items.push(Item::audio(&media, 0., 1.));
        p.tracks.push(track);
        let policy = Backups { folder: Some(media.clone()), ..Default::default() };
        assert!(write_with_backups(p, path.clone(), MediaMode::Move, &policy).is_err());
        assert_eq!(fs::read(path).unwrap(), before);
        assert_eq!(fs::read(media).unwrap(), b"bass");
        assert_eq!(fs::read_dir(dir.path().join("Audio")).unwrap().count(), 0);
    }
}
