//! Offline render of a project to a WAV file, or a video file with the timeline's pictures, for
//! batch export and checks.

use crate::Format;
use daw_media::{WavFormat, decode, write_wav};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub fn run(project: &Path, out: &Path, rate: u32, format: Format) -> Result<(), String> {
    let format = match format {
        Format::F32 => WavFormat::Float32,
        Format::I24 => WavFormat::Int24,
        Format::I16 => WavFormat::Int16,
    };
    let loaded = daw_core::file::load(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let mut clips = HashMap::new();
    for path in loaded.media() {
        if clips.contains_key(path) {
            continue;
        }
        match decode(path, rate) {
            Ok(c) => {
                clips.insert(path.to_path_buf(), Arc::new(c));
            }
            Err(e) => eprintln!("warning: {}: {e}", path.display()),
        }
    }
    for item in loaded.tracks.iter().flat_map(|t| &t.items) {
        let (Some(warp), Some(key), Some(source)) = (item.warp(), item.audio_key(), item.audio_path().and_then(|p| clips.get(p).cloned())) else { continue };
        if !clips.contains_key(&key) {
            clips.insert(key.clone(), Arc::new(daw_media::stretch(&source, &warp, key, &|_| {})));
        }
    }
    let mut shown = 0;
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
