//! Offline render of a project to a WAV file, or a video file with the timeline's pictures, for
//! batch export and checks.

use crate::Format;
use daw_core::Project;
use daw_media::{Clip, MediaError, WavFormat, write_wav};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Every audio file `p` plays, decoded at `rate`, and stretched where it's stretched. `failed`
/// hears each file that won't decode, and gives up by returning an error.
pub fn clips(p: &Project, rate: u32, mut failed: impl FnMut(&Path, MediaError) -> Result<(), String>) -> Result<HashMap<PathBuf, Arc<Clip>>, String> {
    let mut clips = HashMap::new();
    for path in p.media() {
        if clips.contains_key(path) {
            continue;
        }
        match daw_media::decode(path, rate) {
            Ok(c) => {
                clips.insert(path.to_path_buf(), Arc::new(c));
            }
            Err(e) => failed(path, e)?,
        }
    }
    for item in p.tracks.iter().flat_map(|t| &t.items) {
        let (Some(warp), Some(key), Some(source)) = (item.warp(), item.audio_key(), item.audio_path().and_then(|p| clips.get(p).cloned())) else { continue };
        clips.entry(key.clone()).or_insert_with(|| Arc::new(daw_media::stretch(&source, &warp, key, &|_| {})));
    }
    Ok(clips)
}

pub fn run(project: &Path, out: &Path, rate: u32, format: Format) -> Result<(), String> {
    let format = match format {
        Format::F32 => WavFormat::Float32,
        Format::I24 => WavFormat::Int24,
        Format::I16 => WavFormat::Int16,
    };
    let loaded = daw_core::file::open(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let clips = clips(&loaded, rate, |path, e| {
        log::warn!("{}: {e}", path.display());
        Ok(())
    })?;
    let mut shown = 0;
    daw_ui::plugins::init();
    let catalog = daw_ui::plugins::catalog_path().map(|p| daw_engine::daw_host::Catalog::load(&p)).unwrap_or_default();
    let audio = daw_engine::render(&loaded, rate, &catalog, |p| clips.get(p).cloned(), |p| {
        let pct = (p * 100.0) as i32;
        if pct >= shown + 10 {
            shown = pct;
            eprint!("\r{pct}%");
        }
    });
    eprintln!();
    if daw_ui::video::renders_video(out) {
        daw_ui::video::render(&loaded, rate, &audio, out, 0.0, |_| {}).map_err(|e| format!("{}: {e}", out.display()))?;
    } else {
        write_wav(out, rate, &audio, format).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    println!("{} ({:.1} s)", out.display(), audio.len() as f64 / 2.0 / rate as f64);
    Ok(())
}
