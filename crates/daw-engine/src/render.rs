use crate::Engine;
use daw_core::{Project, TrackId};
use daw_media::{Clip, MediaError};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Seconds rendered past the last item, for reverb and release tails.
pub const TAIL_SECS: f64 = 1.0;
const CHUNK: usize = 4096;

// A high-latency chain may need several entire blocks of preroll. A stem
// with more latency than the master can also leave whole blocks after it.
fn master_window(chunk: &[f32], channels: usize, from: usize, lead: usize, frames: usize) -> (usize, &[f32]) {
    let len = chunk.len() / channels;
    let start = lead.saturating_sub(from).min(len);
    let end = (lead + frames).saturating_sub(from).min(len);
    (from.saturating_sub(lead).min(frames), &chunk[start * channels..end * channels])
}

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
    render_interruptible(project, rate, catalog, clips, span, tail, (&[], false), || false, progress).unwrap_or_default().0
}

/// [`render_range`] with every channel the master carries, interleaved: as many as the
/// project's master has.
pub fn render_master<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<f32> {
    render_interruptible(project, rate, catalog, clips, span, tail, (&[], true), || false, progress).unwrap_or_default().0
}

/// Render each of `tracks` as it leaves the track, after its effects, fader and pan, in one
/// pass: a folder with its children, without its sends, its folder or the master. Each is
/// interleaved stereo lined up with the timeline.
#[allow(clippy::too_many_arguments)]
pub fn render_stems<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, span: (f64, f64), tail: f64, tracks: &[TrackId], progress: impl FnMut(&Chunk<'_>) -> K) -> Vec<Vec<f32>> {
    render_interruptible(project, rate, catalog, clips, span, tail, (tracks, false), || false, progress).unwrap_or_default().1
}

/// Render a master or stems. Cancellation discards partial buffers and checks
/// between plugin loads, before reserving output storage and between blocks.
/// An in-flight plugin call must return before its instance can be released.
#[allow(clippy::too_many_arguments)]
pub fn render_interruptible<K: Keep>(project: &Project, rate: u32, catalog: &daw_host::Catalog, clips: impl Fn(&Path) -> Option<Arc<Clip>>, (start, end): (f64, f64), tail: f64, (tracks, wide): (&[TrackId], bool), stopped: impl Fn() -> bool, mut progress: impl FnMut(&Chunk<'_>) -> K) -> Option<(Vec<f32>, Vec<Vec<f32>>)> {
    if stopped() { return None }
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
    engine.sync_until(&project, clips, &stopped);
    if stopped() { return None }
    if !engine.failed.is_empty() {
        let reasons: std::collections::BTreeSet<_> = engine.failed.values().map(String::as_str).collect();
        log::warn!("Rendering with {} unavailable plug-in instances: {}", engine.failed_plugin_count(), reasons.into_iter().collect::<Vec<_>>().join(", "));
    }
    engine.seek(start.max(0.0));
    engine.play();
    let (spans, samples) = processor.prepare_export();
    let _pins: Vec<_> = spans.iter().map(|s| s.clip.pin()).chain(samples.iter().map(|c| c.pin())).collect();
    for c in &samples {
        if stopped() { return None }
        let _ = c.ensure(0..c.frames());
    }
    if stopped() { return None }
    let latencies: Vec<usize> = tracks.iter().map(|&t| engine.track_latency(t)).collect();
    let lead = engine.latency();
    let skip = latencies.iter().copied().fold(lead, usize::max);
    if !tracks.is_empty() {
        processor.capture_sized(tracks.to_vec(), frames + skip);
    }
    // Keep only the requested audio. For stems the master is just a progress
    // preview, so long exports need only one reusable master block.
    let mut out = if tracks.is_empty() { Vec::with_capacity(frames * channels) } else { Vec::new() };
    let chunks = (frames + skip).div_ceil(CHUNK);
    let mut scratch = vec![0.0f32; CHUNK.min(frames + skip) * channels];
    let mut at = first;
    for k in 0..chunks {
        if stopped() { return None }
        let chunk = &mut scratch[..(frames + skip - k * CHUNK).min(CHUNK) * channels];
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
        let (offset, audio) = master_window(chunk, channels, k * CHUNK, lead, frames);
        if tracks.is_empty() { out.extend_from_slice(audio); }
        if !progress(&Chunk { done: (k + 1) as f32 / chunks as f32, audio, channels, at: offset, frames }).keep() || stopped() {
            return None;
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
    if tracks.is_empty() { out.resize(frames * channels, 0.0); }
    Some((out, stems))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_discards_partial_stems_and_allows_another_render() {
        let mut p = Project::default();
        let track = p.new_track();
        let ids = [track.id];
        p.tracks.push(track);
        let catalog = daw_host::Catalog::default();
        for last in [1, 3, 12] {
            let mut count = 0;
            let out = render_interruptible(&p, 48000, &catalog, |_| None, (0., 1.), 0., (&ids, false), || false, |_| {
                count += 1;
                count != last
            });
            assert!(out.is_none());
            assert_eq!(count, last);
        }
        let out = render_stems(&p, 48000, &catalog, |_| None, (0., 1.), 0., &ids, |_| {});
        assert_eq!(out[0].len(), 96_000);
    }

    #[test]
    fn master_window_skips_whole_latency_blocks_and_stem_padding() {
        for channels in [2, 6] {
            let lead = 3 * CHUNK + 34;
            let frames = CHUNK + 17;
            let input: Vec<_> = (0..(7 * CHUNK + 11) * channels).map(|v| v as f32).collect();
            let mut output = Vec::new();
            for (k, chunk) in input.chunks(CHUNK * channels).enumerate() {
                let (offset, kept) = master_window(chunk, channels, k * CHUNK, lead, frames);
                assert_eq!(offset * channels, output.len());
                output.extend_from_slice(kept);
            }
            assert_eq!(output, input[lead * channels..(lead + frames) * channels]);
        }
    }

    #[test]
    fn explicit_zero_fades_and_short_take_steps_survive_reopening() {
        let text = "<REAPER_PROJECT
          <TRACK
            <ITEM
              LENGTH 1
              FADEIN 1 0 0 1 0 0 0
              FADEOUT 1 0 0 1 0 0 0
              <SOURCE WAVE
                FILE dc.wav
              >
              <VOLENV
                PT 0 1 1
                PT 0.001 0 1
                PT 0.00125 1 1
              >
            >
          >
        >";
        let p = daw_core::rpp::read(text, Path::new(".")).unwrap();
        let p = daw_core::file::from_str(&daw_core::file::to_string(&p).unwrap()).unwrap();
        let clip = Arc::new(Clip::from_planes("dc.wav", 48000, [vec![0.5; 48000], vec![0.5; 48000]]));
        let out = render(&p, 48000, &Default::default(), |_| Some(clip.clone()), |_| {});
        for (i, &x) in out[..96000].iter().enumerate() {
            let expected = if (48..60).contains(&(i / 2)) { 0.0 } else { 0.5 };
            assert!((x - expected).abs() < 1e-6, "sample {i} was {x}");
        }
    }

    #[test]
    fn master_preserves_quiet_audio_between_canceling_tracks() {
        let tracks = ["positive", "quiet", "negative"].map(|name| format!("<TRACK
          <ITEM
            LENGTH 1
            <SOURCE WAVE
              FILE {name}.wav
            >
          >
        >")).join("\n");
        let p = daw_core::rpp::read(&format!("<REAPER_PROJECT\n{tracks}\n>"), Path::new(".")).unwrap();
        let quiet = 2.0f32.powi(-27);
        let run = |p: &Project| render(p, 48000, &Default::default(), |path| {
            let v = if path.ends_with("positive.wav") { 1.0 } else if path.ends_with("negative.wav") { -1.0 } else { quiet };
            Some(Arc::new(Clip::from_planes(path, 48000, [vec![v; 48000], vec![v; 48000]])))
        }, |_| {});
        let out = run(&p);
        let mut solo = p;
        solo.tracks = vec![solo.tracks[1].clone()];
        let reference = run(&solo);
        assert_eq!(reference[48000], quiet);
        assert!(out == reference, "master summing changed the quiet track");
    }

    #[test]
    fn reaper_gain_ramps_follow_the_authored_scale_after_reopening() {
        for fader in [0, 1] {
            let text = format!("<REAPER_PROJECT
              <TRACK
                VOLPAN 0.25 0 -1 -1 1
                <VOLENV2
                  VOLTYPE {fader}
                  PT 0 0.5 0
                  PT 1 1 0
                  PT 2 0.5 0
                >
                <ITEM
                  POSITION 0
                  LENGTH 3
                  <SOURCE WAVE
                    FILE signal.wav
                  >
                >
              >
            >");
            let p = daw_core::rpp::read(&text, Path::new(".")).unwrap();
            let p = daw_core::file::from_str(&daw_core::file::to_string(&p).unwrap()).unwrap();
            let clip = Arc::new(Clip::from_planes("signal.wav", 48000, [vec![1.0; 144000], vec![1.0; 144000]]));
            let out = render(&p, 48000, &Default::default(), |_| Some(clip.clone()), |_| {});
            for i in 480..96000 {
                let t = 1.0 - (i as f64 / 48000.0 - 1.0).abs();
                let gain = if fader == 0 {
                    0.5 + 0.5 * t
                } else {
                    let x = (0.5924487 + (0.71621785 - 0.5924487) * t).powi(3);
                    1.99053585 * x * (1.0 + x)
                };
                for &sample in &out[2*i..2*i+2] {
                    assert!((sample as f64 - gain * 0.25).abs() < 2e-7, "scale {fader}, frame {i}, sample {sample}, gain {gain}");
                }
            }
        }
    }

    #[test]
    fn reaper_envelopes_follow_the_static_track_send_and_master_controls() {
        let text = "<REAPER_PROJECT
          MASTER_VOLUME 0.5 0.25 -1 -1 1
          <MASTERVOLENV2
            PT 0 1 1
          >
          <MASTERPANENV2
            PT 0 0.25 1
          >
          <TRACK
            VOLPAN 0.5 0.25 -1 -1 1
            MAINSEND 0 0
            <VOLENV2
              PT 0 0.5 1
            >
            <PANENV2
              PT 0 0.25 1
            >
            <ITEM
              POSITION 0
              LENGTH 1
              <SOURCE WAVE
                FILE signal.wav
              >
            >
          >
          <TRACK
            AUXRECV 0 0 0.5 0.25 0 0 0 0 0 -1:U 0 -1 ''
            <AUXVOLENV
              PT 0 1 1
            >
            <AUXPANENV
              PT 0 0.25 1
            >
          >
        >";
        let p = daw_core::rpp::read(text, Path::new(".")).unwrap();
        let p = daw_core::file::from_str(&daw_core::file::to_string(&p).unwrap()).unwrap();
        let clip = Arc::new(Clip::from_planes("signal.wav", 48000, [vec![1.0; 48000], vec![1.0; 48000]]));
        let out = render(&p, 48000, &Default::default(), |_| Some(clip.clone()), |_| {});
        // Opposite 25% balances attenuate both channels by 0.75 at each stage.
        let expected = 0.5f32.powi(4) * 0.75f32.powi(3);
        for &sample in &out[48000..48002] { assert!((sample - expected).abs() < 1e-6, "{sample} vs {expected}"); }
    }

    #[test]
    fn imported_loop_passes_keep_channels_offsets_and_lane_solos_through_comping() {
        let text = "<REAPER_PROJECT
          <TRACK
            <ITEM
              POSITION 0
              LENGTH 1
              SOFFS 0
              CHANMODE 4
              <SOURCE WAVE
                FILE pass.wav
              >
              TAKE SEL
              SOFFS 1
              CHANMODE 3
              <SOURCE WAVE
                FILE pass.wav
              >
            >
          >
          <TRACK
            FREEMODE 2
            ITEMLANES 2
            LANESOLO 2 0 0 0
            <ITEM
              POSITION 0
              LENGTH 1
              YPOS 0 0.5 2
              CHANMODE 3
              <SOURCE WAVE
                FILE pass.wav
              >
            >
            <ITEM
              POSITION 0
              LENGTH 1
              YPOS 0.5 0.5 2
              CHANMODE 4
              SOFFS 1
              <SOURCE WAVE
                FILE pass.wav
              >
            >
          >
        >";
        let p = daw_core::rpp::read(text, Path::new(".")).unwrap();
        let mut p = daw_core::file::from_str(&daw_core::file::to_string(&p).unwrap()).unwrap();
        let ids = [p.tracks[0].id, p.tracks[1].id];
        let i = &p.tracks[0].items[0];
        assert_eq!((i.active_take, i.offset, i.channels), (1, 1.0, daw_core::ChannelMode::Left));
        assert_eq!(i.take_view(0).0, 0.0);
        let plane = |a, b| [vec![a; 48000], vec![b; 48000]].concat();
        let clip = Arc::new(Clip::from_planes("pass.wav", 48000, [plane(0.1, 0.3), plane(0.2, 0.4)]));
        let edit = daw_core::Edit::comp(&p, ids[0], 0, 0, (0.25, 0.75)).unwrap();
        let undo = edit.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].items[1].offset, 0.25);
        let stems = render_stems(&p, 48000, &Default::default(), |_| Some(clip.clone()), (0.0, 1.0), 0.0, &ids, |_| {});
        for (frame, level) in [(6000, 0.3), (24000, 0.2), (42000, 0.3)] {
            for side in 0..2 {
                assert!((stems[0][2*frame + side] - level).abs() < 1e-5);
                assert!((stems[1][2*frame + side] - 0.4).abs() < 1e-5);
            }
        }
        undo.apply(&mut p).unwrap();
        assert_eq!(p.tracks[0].items[0].active_take, 1);
    }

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
