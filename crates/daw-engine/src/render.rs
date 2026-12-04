use crate::Engine;
use daw_core::{Project, TrackId};
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

/// Seconds rendered past the last item, for reverb and release tails.
pub const TAIL_SECS: f64 = 1.0;
const CHUNK: usize = 4096;

/// Render the whole project to interleaved stereo, faster than real time, with the
/// metronome and loop off. Plugins load from `catalog` with the settings the project saved.
/// Plugin latency is taken off the front, so sound lines up with the timeline. `progress` hears
/// 0 to 1 as it goes.
pub fn render(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, progress: impl FnMut(f32)) -> Vec<f32> {
    render_range(project, rate, catalog, clips, (0.0, project.end()), TAIL_SECS, progress)
}

/// Render from `start` to `end` seconds, and `tail` seconds on for effects to ring out.
pub fn render_range(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, progress: impl FnMut(f32)) -> Vec<f32> {
    run(project, rate, catalog, clips, span, tail, &[], progress).0
}

/// Render each of `tracks` as it leaves the track, after its effects, fader and pan, in one
/// pass: a folder with its children, without its sends, its folder or the master. Each is
/// interleaved stereo lined up with the timeline.
#[allow(clippy::too_many_arguments)]
pub fn render_stems(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, tracks: &[TrackId], progress: impl FnMut(f32)) -> Vec<Vec<f32>> {
    run(project, rate, catalog, clips, span, tail, tracks, progress).1
}

#[allow(clippy::too_many_arguments)]
fn run(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, (start, end): (f64, f64), tail: f64, tracks: &[TrackId], mut progress: impl FnMut(f32)) -> (Vec<f32>, Vec<Vec<f32>>) {
    let mut project = Project { metronome: false, looping: false, ..daw_core::freeze::playable(project).into_owned() };
    project.master.outputs = vec![0];
    for t in &mut project.tracks {
        t.output.pairs.clear();
    }
    let frames = ((end - start).max(0.0) + tail.max(0.0)) * rate as f64;
    let frames = frames.ceil() as usize;
    let first = (start.max(0.0) * rate as f64).round() as i64;
    let plan = crate::graph::compile(&project, rate as f64, 0, &clips, &mut |_| None);
    let regions: Vec<_> = plan.nodes.iter().flat_map(|n| &n.items).collect();
    let _pins: Vec<_> = regions.iter().map(|r| r.clip.pin()).collect();
    let (mut engine, mut processor) = Engine::offline(&project, rate);
    engine.set_catalog(catalog.clone());
    engine.sync(&project, clips);
    engine.seek(start.max(0.0));
    engine.play();
    let latencies: Vec<usize> = tracks.iter().map(|&t| engine.track_latency(t)).collect();
    let skip = latencies.iter().copied().fold(engine.latency(), usize::max);
    if !tracks.is_empty() {
        processor.capture(tracks.to_vec());
    }
    let mut out = vec![0.0f32; (frames + skip) * 2];
    let chunks = out.len().div_ceil(CHUNK * 2).max(1);
    for (k, chunk) in out.chunks_mut(CHUNK * 2).enumerate() {
        let (a, b) = (first + (k * CHUNK) as i64, first + (k * CHUNK + chunk.len() / 2) as i64);
        for r in &regions {
            let (x, y) = (a.max(r.start), b.min(r.end));
            if x < y {
                let _ = r.clip.ensure((r.offset + x - r.start) as usize..(r.offset + y - r.start) as usize);
            }
        }
        engine.automate_plugins(&project, a as f64 / rate as f64);
        processor.process(chunk, 2);
        engine.poll();
        progress((k + 1) as f32 / chunks as f32);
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
    out.drain(..engine.latency() * 2);
    out.truncate(frames * 2);
    (out, stems)
}
