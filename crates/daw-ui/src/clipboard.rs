//! App-only clipboard. Each domain is replaced atomically and read only on paste.
//! Copying media keeps file references. No polling or work on the audio thread.
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, io::{self, Read, Write}, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

pub(crate) const ARRANGE: &str = "arrange";
pub(crate) const AUTOMATION: &str = "automation";
pub(crate) const FX: &str = "fx";
pub(crate) const NOTES: &str = "notes";

pub(crate) struct Clipboard {
    root: Option<PathBuf>,
    session: [u8; 16],
    pub foreign_tracks: bool,
    pub automation: Vec<daw_core::Point>,
}

impl Default for Clipboard {
    fn default() -> Self {
        let root = if cfg!(test) { None } else { crate::dirs::cache().map(|d| d.with_file_name("clipboard-v1")) };
        let mut clipboard = Self { root, session: [0; 16], foreign_tracks: false, automation: Vec::new() };
        clipboard.new_project();
        clipboard
    }
}

impl Clipboard {
    pub fn new_project(&mut self) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        self.session[..8].copy_from_slice(&stamp.to_le_bytes());
        self.session[8..12].copy_from_slice(&std::process::id().to_le_bytes());
        self.session[12..].copy_from_slice(&NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_le_bytes());
        self.foreign_tracks = true;
    }

    pub fn has(&self, kind: &str) -> bool {
        self.root.as_ref().is_some_and(|dir| dir.join(kind).is_file())
    }

    pub fn publish(&mut self, kind: &str, data: impl Serialize, notice: &mut Option<String>) {
        if kind == ARRANGE { self.foreign_tracks = false; }
        let Some(dir) = &self.root else { return };
        let tmp = dir.join(format!("{kind}-{:032x}.tmp", u128::from_le_bytes(self.session)));
        let result = (|| -> io::Result<()> {
            fs::create_dir_all(dir)?;
            let bytes = serde_yaml_ng::to_string(&data).map_err(io::Error::other)?;
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&self.session)?;
            file.write_all(bytes.as_bytes())?;
            drop(file);
            fs::rename(&tmp, dir.join(kind))
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(tmp);
            *notice = Some(format!("Copied locally only. Clipboard sharing failed: {e}"));
            self.root = None;
        }
    }

    pub fn read<T: DeserializeOwned>(&self, kind: &str) -> io::Result<Option<T>> {
        let Some(dir) = &self.root else { return Ok(None) };
        let mut file = match fs::File::open(dir.join(kind)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            f => f?,
        };
        let mut source = [0; 16];
        file.read_exact(&mut source)?;
        if source == self.session { return Ok(None) }
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        serde_yaml_ng::from_slice(&data).map(Some).map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::State, views::fx_chain::FxCmd};

    #[test]
    fn copy_between_processes() {
        const ENV: &str = "DAW_TEST_CLIPBOARD_DIR";
        let mut s = State::new();
        if let Some(dir) = std::env::var_os(ENV) {
            s.clipboard.root = Some(dir.into());
            crate::demo::items(&mut s);
            s.new_midi_item();
            s.insert_note();
            s.select_all_notes();
            s.copy_notes();
            assert!(!s.note_clipboard.is_empty());
            s.select_all_items();
            assert!(s.copy_items());
            let id = s.project.tracks[0].id;
            s.selected = Some(id);
            s.add_fx(Some(id), "Compressor");
            s.fx_command(FxCmd::CopyAll);
            assert!(s.clipboard.has(FX), "{:?}", s.notice);
            s.add_lane(id, daw_core::Target::Volume);
            let lane = crate::views::curve::LaneId::Auto(Some(id), 0);
            s.lane_set(lane, vec![daw_core::Point::new(2.0, -6.0)], crate::kit::Gesture::Step);
            s.pick_points(lane, vec![0]);
            s.copy_focused();
            assert!(s.clipboard.has(AUTOMATION), "{:?}", s.notice);
            return;
        }
        let dir = daw_core::scratch::path("clipboard");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "clipboard::tests::copy_between_processes"])
            .env(ENV, &dir).status().unwrap();
        assert!(status.success());
        s.clipboard.root = Some(dir.clone());
        s.paste_focused();
        let items = || s.project.tracks.iter().flat_map(|t| &t.items);
        assert!(items().any(|i| i.notes().is_none()), "{:?}", s.notice);
        assert!(items().any(|i| i.notes().is_some_and(|n| !n.is_empty())));
        let id = s.project.tracks[0].id;
        s.selected = Some(id);
        s.fx_command(FxCmd::Paste);
        assert!(s.project.tracks[0].fx.iter().any(|f| f.name == "Compressor"), "{:?}", s.notice);
        s.new_midi_item();
        s.paste_notes();
        assert_eq!(s.note_clipboard.len(), 1);
        s.add_lane(id, daw_core::Target::Volume);
        let lane = crate::views::curve::LaneId::Auto(Some(id), 0);
        s.paste_points(lane, 5.0);
        assert!(s.lane_points(lane).contains(&daw_core::Point::new(5.0, -6.0)));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn foreign_track_cannot_adopt_an_unrelated_parent() {
        let dir = daw_core::scratch::path("track-clipboard");
        let mut a = State::new();
        a.clipboard.root = Some(dir.clone());
        a.add_track();
        a.add_track();
        let parent = a.project.tracks[0].id;
        a.project.tracks[1].parent = Some(parent);
        a.select_tracks(&[a.project.tracks[1].id]);
        a.copy_focused();
        let mut b = State::new();
        b.clipboard.root = Some(dir.clone());
        b.add_track();
        assert_eq!(parent, b.project.tracks[0].id);
        b.paste_focused();
        assert_eq!(b.project.tracks.len(), 2, "{:?}", b.notice);
        assert_eq!(b.project.tracks[1].parent, None);
        fs::remove_dir_all(dir).unwrap();
    }
}
