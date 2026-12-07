//! Offline render of a project to a WAV file, or a video file with the timeline's pictures, for
//! batch export and checks.

use crate::Format;
use daw_engine::clips;
use daw_media::{WavFormat, write_wav};
use std::path::Path;

pub fn run(project: &Path, out: &Path, rate: u32, format: Format) -> Result<(), String> {
    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let rate = daw_core::render::RenderFormat::from_extension(&ext, daw_core::render::RenderFormat::Wav24).map_or(rate, |f| f.rate_for(rate));
    let format = match format {
        Format::F32 => WavFormat::Float32,
        Format::I24 => WavFormat::Int24,
        Format::I16 => WavFormat::Int16,
    };
    let loaded = daw_core::file::open(project).map_err(|e| format!("{}: {e}", project.display()))?;
    daw_ui::plugins::init();
    let catalog = daw_ui::plugins::catalog_path().map(|p| daw_engine::daw_host::Catalog::load(&p)).unwrap_or_default();
    let clips = clips(&loaded, rate, &catalog, |path, e| {
        log::warn!("{}: {e}", path.display());
        Ok(())
    })?;
    let mut shown = 0;
    let audio = daw_engine::render(&loaded, rate, &catalog, |p| clips.get(p).cloned(), |p| {
        let pct = (p.done * 100.0) as i32;
        if pct >= shown + 10 {
            shown = pct;
            eprint!("\r{pct}%");
        }
    });
    eprintln!();
    if daw_ui::video::renders_video(out) {
        let mut video = loaded.opened.as_ref().and_then(|o| o.render.as_ref()).map(|r| r.video).unwrap_or_default();
        if !video.codec.fits(&ext) {
            video.codec = daw_core::video::VideoCodec::first_for(&ext);
        }
        daw_ui::video::render(&loaded, &video, rate, &audio, out, 0.0, |_| {}).map_err(|e| format!("{}: {e}", out.display()))?;
    } else {
        write_wav(out, rate, &audio, format).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    println!("{} ({:.1} s)", out.display(), audio.len() as f64 / 2.0 / rate as f64);
    Ok(())
}
