//! The convolution editor: the impulse response's shape over time after the predelay, the file
//! it comes from, and its mix, predelay, cuts and width. Drag across for predelay, up and down
//! for mix.

pub use daw_gui::editors::convolution::*;
use super::fx_kit::read;
use crate::app::State;
use daw_core::fx::{Builtin, Convolution, Impulse};
use daw_core::{Edit, TrackId};
use std::path::Path;

impl State {
    /// Play the convolution in `slot` through the impulse response in `path`. One undo step.
    pub fn set_impulse(&mut self, owner: Option<TrackId>, slot: usize, path: &Path) -> Result<(), String> {
        if read::<Convolution>(self, owner, slot).is_none() {
            return Err("that slot isn't a convolution".into());
        }
        if !path.is_file() {
            return Err(format!("{} isn't a file", path.display()));
        }
        let mut fx = self.chain(owner).to_vec();
        fx[slot].impulse = Some(path.to_path_buf());
        self.try_edit("Load impulse response", Edit::SetFx { owner, fx }).map_err(|e| e.to_string())?;
        self.notice = Some(format!("Playing through {}", file_name(path)));
        Ok(())
    }

    /// Play the convolution in `slot` through a built-in response, dropping any file. One undo step.
    pub fn use_builtin_impulse(&mut self, owner: Option<TrackId>, slot: usize, kind: Impulse) {
        let mut fx = self.chain(owner).to_vec();
        let Some(f) = fx.get_mut(slot) else { return };
        let Some(Builtin::Convolution(c)) = f.builtin.as_mut() else { return };
        c.impulse = kind;
        f.impulse = None;
        if let Err(e) = self.try_edit("Built-in impulse", Edit::SetFx { owner, fx }) {
            self.notice = Some(e.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_an_impulse_response_is_one_step() {
        let mut s = State::new();
        crate::demo::items(&mut s);
        let id = Some(s.project.tracks[1].id);
        s.add_fx(id, "Convolution");
        let dir = daw_core::scratch::path("daw-conv");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("room.wav");
        let ir: Vec<f32> = (0..4800).flat_map(|i| {
            let v = (-(i as f32) / 800.0).exp() * if i % 2 == 0 { 1.0 } else { -1.0 };
            [v, v]
        }).collect();
        daw_media::write_wav(&path, 48_000, &ir, daw_media::WavFormat::Float32).unwrap();
        s.set_impulse(id, 0, &path).unwrap();
        assert_eq!(s.chain(id)[0].impulse.as_deref(), Some(path.as_path()));
        assert!(s.project.media().any(|p| p == path), "the project asks for it to be loaded");
        s.undo();
        assert_eq!(s.chain(id)[0].impulse, None);
        assert!(s.set_impulse(id, 0, &dir.join("missing.wav")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
