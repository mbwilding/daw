use crate::Engine;
use daw_core::{Project, TrackId};
use daw_media::{Clip, MediaError};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Seconds rendered past the last item, for reverb and release tails.
pub const TAIL_SECS: f64 = 1.0;
const CHUNK: usize = 4096;

/// Every audio file `p` plays, decoded at `rate`. A missing
/// REAPER sub-project render is made from its project, with plugins from `catalog`. `failed`
/// hears each file that won't decode, and gives up by returning an error.
pub fn clips(p: &Project, rate: u32, catalog: &daw_host::Catalog, failed: impl FnMut(&Path, MediaError) -> Result<(), String>) -> Result<HashMap<PathBuf, Arc<Clip>>, String> {
    clips_nested(p, rate, catalog, 0, failed)
}

fn clips_nested(p: &Project, rate: u32, catalog: &daw_host::Catalog, depth: usize, mut failed: impl FnMut(&Path, MediaError) -> Result<(), String>) -> Result<HashMap<PathBuf, Arc<Clip>>, String> {
    let mut clips = HashMap::new();
    let keys = p.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.source_key()).map(std::borrow::Cow::into_owned).collect::<Vec<_>>();
    for path in p.media().chain(keys.iter().map(PathBuf::as_path)) {
        if clips.contains_key(path) {
            continue;
        }
        match daw_media::decode(path, rate) {
            Ok(c) => {
                clips.insert(path.to_path_buf(), Arc::new(c));
            }
            Err(_) if needs_render(path) => match subproject_nested(path, rate, catalog, depth) {
                Ok(out) => {
                    clips.insert(path.to_path_buf(), Arc::new(interleaved_clip(path, rate, &out)));
                }
                Err(e) => log::warn!("{}: {e}", path.display()),
            },
            Err(e) => failed(path, e)?,
        }
    }
    Ok(clips)
}

/// The deepest sub-projects inside sub-projects are rendered.
const MAX_NESTING: usize = 4;

/// Whether `path` is a REAPER sub-project render that isn't there, but whose project is.
pub fn needs_render(path: &Path) -> bool {
    !path.exists() && daw_core::rpp::proxy_of(path).is_some_and(|p| p.is_file())
}

/// Render the REAPER project that the sub-project render `proxy` stands for, as REAPER makes
/// it: from its `=START` marker to its `=END` one, or from the start to the end of its last
/// item. It's interleaved stereo.
pub fn subproject(proxy: &Path, rate: u32, catalog: &daw_host::Catalog) -> Result<Vec<f32>, String> {
    subproject_nested(proxy, rate, catalog, 0)
}

/// Interleaved stereo as a clip named `path`.
pub fn interleaved_clip(path: &Path, rate: u32, audio: &[f32]) -> Clip {
    let (l, r) = audio.as_chunks::<2>().0.iter().map(|f| (f[0], f[1])).unzip();
    Clip::from_planes(path, rate, [l, r])
}

fn subproject_nested(proxy: &Path, rate: u32, catalog: &daw_host::Catalog, depth: usize) -> Result<Vec<f32>, String> {
    let rpp = daw_core::rpp::proxy_of(proxy).ok_or("not a sub-project")?;
    if depth >= MAX_NESTING {
        return Err("sub-projects nest too deep".into());
    }
    let p = daw_core::file::open(&rpp).map_err(|e| format!("{}: {e}", rpp.display()))?;
    let clips = clips_nested(&p, rate, catalog, depth + 1, |path, e| {
        log::warn!("{}: {e}", path.display());
        Ok(())
    })?;
    Ok(render_range(&p, rate, catalog, |x| clips.get(x).cloned(), daw_core::rpp::proxy_span(&p), 0.0, |_| {}))
}

/// A block of a render as it's made, lined up as the finished render will be.
pub struct Chunk<'a> {
    /// How far the render has got, 0 to 1.
    pub done: f32,
    /// Interleaved, `channels` to a frame; empty while plugin latency is taken off the front.
    pub audio: &'a [f32],
    pub channels: usize,
    /// The frame of the render `audio` starts at, and the frames the render will have.
    pub at: usize,
    pub frames: usize,
}

/// What a render's watcher answers each chunk: `false` stops it, nothing carries on.
pub trait Keep {
    fn keep(self) -> bool;
}

impl Keep for () {
    fn keep(self) -> bool {
        true
    }
}

impl Keep for bool {
    fn keep(self) -> bool {
        self
    }
}

/// Render the whole project to interleaved stereo, faster than real time, with the
/// metronome and loop off. Plugins load from `catalog` with the settings the project saved.
/// Plugin latency is taken off the front, so sound lines up with the timeline. `progress` sees
/// each chunk as it's made, and stops the render by answering `false`.
pub fn render<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<f32> {
    render_range(project, rate, catalog, clips, (0.0, project.end()), TAIL_SECS, progress)
}

/// Render from `start` to `end` seconds, and `tail` seconds on for effects to ring out.
pub fn render_range<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<f32> {
    run(project, rate, catalog, clips, span, tail, (&[], false), progress).0
}

/// [`render_range`] with every channel the master carries, interleaved: as many as the
/// project's master has.
pub fn render_master<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<f32> {
    run(project, rate, catalog, clips, span, tail, (&[], true), progress).0
}

/// Render each of `tracks` as it leaves the track, after its effects, fader and pan, in one
/// pass: a folder with its children, without its sends, its folder or the master. Each is
/// interleaved stereo lined up with the timeline.
#[allow(clippy::too_many_arguments)]
pub fn render_stems<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, tracks: &[TrackId], progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<Vec<f32>> {
    run(project, rate, catalog, clips, span, tail, (tracks, false), progress).1
}

#[allow(clippy::too_many_arguments)]
fn run<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, (start, end): (f64, f64), tail: f64, (tracks, wide): (&[TrackId], bool), mut progress: impl FnMut(&Chunk<'_>) -> K) -> (Vec<f32>, Vec<Vec<f32>>) {
    let mut project = Project { metronome: false, looping: false, ..daw_core::play::playable(project).into_owned() };
    let channels = if wide { project.master.pairs() as usize * 2 } else { 2 };
    project.master.outputs = (0..channels as u16 / 2).map(|k| daw_core::HwOut { from: k as u8, ..daw_core::HwOut::new(k) }).collect();
    for t in &mut project.tracks {
        t.output.pairs.clear();
    }
    let enveloped = project.rate_lane().is_some();
    let played = if enveloped { project.played_secs(start.max(0.0), end) } else { (end - start).max(0.0) };
    let frames = (played + tail.max(0.0)) * rate as f64;
    let frames = frames.ceil() as usize;
    let fastest = project.rate_lane().filter(|_| enveloped).map_or(1.0, |l| l.curve.points.iter().map(|p| p.value).fold(1.0, f64::max).min(daw_core::automation::RATE_MAX));
    let first = (start.max(0.0) * rate as f64).round() as i64;
    let (mut engine, mut processor) = Engine::offline_to_sync(rate);
    processor.set_workers(crate::pool::render_workers(project.tracks.len()));
    engine.set_catalog(catalog.clone());
    // Before the graph is built, so it comes with every stretcher a play rate keeping the pitch needs.
    engine.set_rate(1.0, project.preserve_pitch);
    engine.sync(&project, clips);
    engine.seek(start.max(0.0));
    engine.play();
    let (spans, samples) = processor.sources();
    let _pins: Vec<_> = spans.iter().map(|s| s.clip.pin()).chain(samples.iter().map(|c| c.pin())).collect();
    for c in &samples {
        let _ = c.ensure(0..c.frames());
    }
    let latencies: Vec<usize> = tracks.iter().map(|&t| engine.track_latency(t)).collect();
    let lead = engine.latency();
    let skip = latencies.iter().copied().fold(lead, usize::max);
    if !tracks.is_empty() {
        processor.capture(tracks.to_vec());
    }
    let mut out = vec![0.0f32; (frames + skip) * channels];
    let chunks = out.len().div_ceil(CHUNK * channels).max(1);
    let mut at = first;
    for (k, chunk) in out.chunks_mut(CHUNK * channels).enumerate() {
        if k > 0 {
            at = processor.position();
        }
        let (a, b) = (at, at + ((chunk.len() / channels) as f64 * fastest).ceil() as i64);
        for s in &spans {
            if let Some((from, to)) = s.source(a, b) {
                let _ = s.clip.ensure(from..to);
            }
        }
        engine.automate_plugins(&project, a as f64 / rate as f64);
        engine.settle_plugins();
        processor.process(chunk, channels);
        engine.poll();
        let from = k * CHUNK;
        let (a, b) = (from.max(lead).min(lead + frames), (from + chunk.len() / channels).min(lead + frames));
        let audio = &chunk[(a.max(from) - from) * channels..(b.max(a) - from) * channels];
        if !progress(&Chunk { done: (k + 1) as f32 / chunks as f32, audio, channels, at: a - lead, frames }).keep() {
            break;
        }
    }
    let stems = processor
        .captured()
        .into_iter()
        .zip(&latencies)
        .map(|(mut s, &lat)| {
            s.resize((frames + skip) * 2, 0.0);
            s.drain(..lat * 2);
            s.truncate(frames * 2);
            s
        })
        .collect();
    out.drain(..lead * channels);
    out.truncate(frames * channels);
    (out, stems)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An offline render decodes what each item plays, a section of a file as well as the file.
    #[test]
    fn offline_clips_hold_each_items_section() {
        let path = daw_core::scratch::path("section.wav");
        daw_media::write_wav(&path, 48_000, &[0.25; 9600], daw_media::WavFormat::Float32).unwrap();
        let mut p = Project::default();
        let mut t = daw_core::Track::new(TrackId(1), "t", None);
        let mut i = daw_core::Item::audio(path.clone(), 0.0, 0.05);
        i.offset = 0.02;
        assert!(i.loop_section(0.1));
        t.items.push(i);
        p.tracks.push(t);
        let clips = clips(&p, 48_000, &daw_host::Catalog::default(), |_, e| Err(e.to_string())).unwrap();
        let key = p.tracks[0].items[0].source_key().unwrap();
        assert_eq!(clips.get(key.as_ref()).map(|c| c.frames()), Some(2400));
        let _ = std::fs::remove_file(path);
    }
}
