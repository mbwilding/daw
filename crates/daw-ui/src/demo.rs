//! Synthesized clips for headless scenes, so screenshots show real waveforms without files.

use crate::app::State;
use daw_media::Clip;
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn clip(name: &str, secs: f64, f: impl Fn(f64, &mut u32) -> f32) -> Arc<Clip> {
    let frames = (secs * RATE as f64) as usize;
    let mut seed = 0x9E37_79B9u32;
    let mono: Vec<f32> = (0..frames).map(|i| f(i as f64 / RATE as f64, &mut seed)).collect();
    let mut c = Clip::from_planes(PathBuf::from(format!("demo/{name}.wav")), RATE, [mono.clone(), mono]);
    c.source_channels = 1;
    Arc::new(c)
}

fn noise(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// A stereo file whose sides differ, plucks on the left and a swell on the right, on a track
/// of its own: once as it is, and once playing its right side alone.
pub fn stereo(s: &mut State) {
    let tau = std::f64::consts::TAU;
    let beat = s.project.tempo.secs_at(1.0);
    let frames = (8.0 * RATE as f64) as usize;
    let at = |i: usize| i as f64 / RATE as f64;
    let left: Vec<f32> = (0..frames).map(|i| ((tau * 330.0 * at(i)).sin() * 0.7 * (-(at(i) % (beat / 2.0)) * 9.0).exp()) as f32).collect();
    let right: Vec<f32> = (0..frames).map(|i| ((tau * 110.0 * at(i)).sin() * 0.5 * (at(i) / 8.0 * std::f64::consts::PI).sin()) as f32).collect();
    let c = Arc::new(Clip::from_planes(PathBuf::from("demo/Stereo.wav"), RATE, [left, right]));
    let path = c.path.clone();
    s.media.insert(c);
    s.selected = s.project.tracks.last().map(|t| t.id);
    let bar = s.project.tempo.bar_start(1.0);
    s.add_media(std::slice::from_ref(&path), None, 0.0);
    let Some(track) = s.project.tracks.last().map(|t| t.id) else { return };
    s.add_media(&[path], Some(track), bar * 5.0);
    s.change_item("Item channels", crate::media::ItemRef { track, index: 1 }, |i| i.channels = daw_core::ChannelMode::Right);
}

pub fn items(s: &mut State) {
    let beat = s.project.tempo.secs_at(1.0);
    let tau = std::f64::consts::TAU;
    let drums = clip("Drums", 16.0, move |t, seed| {
        let b = t % beat;
        let kick = (tau * (50.0 + 90.0 * (-b * 30.0).exp()) * b).sin() * (-b * 8.0).exp();
        let h = (t + beat / 2.0) % beat;
        (kick * 0.9 + noise(seed) as f64 * 0.25 * (-h * 40.0).exp()) as f32
    });
    let bass = clip("Bass", 16.0, move |t, _| {
        let note = [55.0, 55.0, 65.4, 49.0][((t / (beat * 4.0)) as usize) % 4];
        ((tau * note * t).sin() * 0.6 * (0.6 + 0.4 * (-(t % beat) * 6.0).exp())) as f32
    });
    let pad = clip("Pad", 12.0, move |t, _| {
        let swell = (t / 12.0 * std::f64::consts::PI).sin();
        ([220.0, 277.2, 329.6].iter().map(|f| (tau * f * t).sin()).sum::<f64>() * 0.22 * swell) as f32
    });
    let vox = clip("Vocal", 6.0, move |t, seed| {
        let phrase = ((t * 1.7).sin().abs() * (t * 0.6).sin().abs()).powf(0.6);
        ((tau * 196.0 * t).sin() * 0.5 + noise(seed) as f64 * 0.12) as f32 * phrase as f32
    });
    let bar = s.project.tempo.bar_start(1.0);
    for (c, at) in [(drums, 0.0), (bass, 0.0), (pad, bar * 2.0), (vox, bar * 4.0)] {
        let path = c.path.clone();
        s.media.insert(c);
        s.selected = s.project.tracks.last().map(|t| t.id);
        s.add_media(&[path], None, at);
    }
    let vox_track = s.project.tracks[3].id;
    let second = s.project.track(vox_track).map(|t| t.items[0].clone()).unwrap();
    s.add_media(&[second.audio_path().unwrap().to_path_buf()], Some(vox_track), bar * 10.0);
    let r = crate::media::ItemRef { track: vox_track, index: 1 };
    s.add_take(r, PathBuf::from("demo/Pad.wav"));
    s.set_take(r, 0);
    s.set_item_color(r, Some(daw_core::PALETTE[5]));
    s.cursor = bar * 6.0;
}

/// The items demo with a video on a track of its own, shown in the Video panel.
pub fn video(s: &mut State) {
    items(s);
    let path = std::env::temp_dir().join("daw-demo-video.mp4");
    if !path.exists() {
        let audio: Vec<f32> = (0..RATE as usize * 12).flat_map(|i| {
            let v = ((i as f64 / RATE as f64 * 220.0 * std::f64::consts::TAU).sin() * 0.3) as f32;
            [v, v]
        }).collect();
        let out = daw_media::VideoOut { width: 320, height: 180, fps: daw_media::video::Rational(25, 1), ..Default::default() };
        let _ = daw_media::write_video(&path, RATE, &audio, out, |t, buf| {
            for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = ((i % 320) as f64 / 320.0, (i / 320) as f64 / 180.0);
                let hue = (x + t / 12.0) * std::f64::consts::TAU;
                let band = (((x * 8.0 + t * 0.5).floor() as i32 % 2) as f64) * 0.25 + 0.6 - y * 0.3;
                px.copy_from_slice(&[(hue.sin() * 0.5 + 0.5) * 255.0 * band, ((hue + 2.1).sin() * 0.5 + 0.5) * 255.0 * band, ((hue + 4.2).sin() * 0.5 + 0.5) * 255.0 * band, 255.0].map(|v| v as u8));
            }
        }, |_| {});
    }
    if let Ok(c) = daw_media::decode(&path, RATE) {
        s.media.insert(Arc::new(c));
    }
    s.add_track();
    s.selected = s.project.tracks.last().map(|t| t.id);
    s.add_media(std::slice::from_ref(&path), s.selected, 0.0);
    s.thumbs.prime(&path);
    s.dock = crate::app::Dock::Video;
    s.cursor = 4.0;
    s.video.show_now(&s.project, s.cursor);
}

/// Write a 24-bit BMP, `f` giving each pixel's color from the top left.
pub fn bmp(path: &std::path::Path, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> std::io::Result<()> {
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut b = Vec::with_capacity(size as usize);
    b.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, row * h, 2835, 2835, 0, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..h).rev() {
        for x in 0..w {
            let [r, g, bl] = f(x, y);
            b.extend_from_slice(&[bl, g, r]);
        }
        b.resize(b.len() + (row - w * 3) as usize, 0);
    }
    std::fs::write(path, b)
}

/// The video demo with an image on a track above it, and the video dragged from the browser
/// over the bass track.
pub fn images(s: &mut State) {
    video(s);
    let image = std::env::temp_dir().join("daw-demo-cover.bmp");
    let _ = bmp(&image, 320, 180, |x, y| {
        let ring = (((x as f32 - 160.0).hypot(y as f32 - 90.0) / 18.0) as u32).is_multiple_of(2);
        if ring { [250, 170, 40] } else { [40, 30, 90] }
    });
    let video_track = s.project.tracks.last().map(|t| t.id);
    s.selected = s.project.tracks.get(3).map(|t| t.id);
    s.add_media(std::slice::from_ref(&image), None, 6.0);
    s.thumbs.prime(&image);
    s.cursor = 7.0;
    s.video.show_now(&s.project, s.cursor);
    let video_path = video_track.and_then(|id| s.project.track(id)).and_then(|t| t.items[0].audio_path()).map(std::path::Path::to_path_buf);
    s.drop_hover = Some((s.project.tracks.get(1).map(|t| t.id), 9.0));
    s.drop_file = video_path;
}

/// The items demo with stretch markers on the drums' hits, one dragged late, the vocal slowed
/// down, and the drums made taller and the bass shorter.
pub fn stretch(s: &mut State) {
    items(s);
    let drums = crate::media::ItemRef { track: s.project.tracks[0].id, index: 0 };
    s.settings.transients.sensitivity = 40.0;
    let _ = s.stretch_at_transients(drums, true);
    if let Some(mut item) = s.item(drums).cloned()
        && item.stretch.len() > 6
    {
        let (a, b) = (item.stretch[4].pos, item.stretch[6].pos);
        item.stretch[5].pos = a + (b - a) * 0.8;
        s.set_item("Move stretch marker", drums, item);
    }
    s.item = Some(drums);
    s.bars = 1.5;
    let vox = crate::media::ItemRef { track: s.project.tracks[3].id, index: 0 };
    s.stretch_command(vox, "rate-0.75");
    let (d, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
    s.edit("Track height", daw_core::Edit::Height { id: d, height: Some(140.0) });
    s.edit("Track height", daw_core::Edit::Height { id: b, height: Some(48.0) });
}

/// A reverb bus fed by the vocal before its fader and the pad after, with the vocal selected.
pub fn routing(s: &mut State) {
    s.settings.mixer_routing = true;
    items(s);
    let mut bus = s.project.new_track();
    bus.name = "Reverb bus".into();
    bus.fx = vec![daw_core::FxSlot::builtin(daw_core::Builtin::new("Reverb").expect("built in"))];
    let id = bus.id;
    s.edit("Add track", daw_core::Edit::InsertTrack { index: s.project.tracks.len(), track: Box::new(bus) });
    let (pad, vox) = (s.project.tracks[2].id, s.project.tracks[3].id);
    let send = |level_db, mode, pan| daw_core::TrackSend { level_db, mode, pan, ..daw_core::TrackSend::new(id) };
    s.edit("Add send", daw_core::Edit::SetSends { id: vox, sends: vec![send(-4.5, daw_core::SendMode::PreFader, 0.0)] });
    s.edit("Add send", daw_core::Edit::SetSends { id: pad, sends: vec![send(-12.0, daw_core::SendMode::PostFader, -0.3)] });
    s.selected = Some(vox);
}

/// The routing demo with sends of every kind: the drums send twice to the bus, once before the
/// effects flipped and in mono, the keys send their notes, and the bus plays to a second output
/// pair at its own level.
pub fn sends(s: &mut State) {
    use daw_core::{Edit, HwOut, Output, SendMode, SendSignal, TrackSend};
    routing(s);
    let (drums, keys, bus) = (s.project.tracks[0].id, s.project.tracks[1].id, s.project.tracks.last().expect("bus").id);
    let put = |s: &mut State, id, send| s.edit("Add send", Edit::PutSend { id, index: None, send: Box::new(send) });
    put(s, drums, TrackSend { level_db: -9.0, ..TrackSend::new(bus) });
    put(s, drums, TrackSend { level_db: -6.0, mode: SendMode::PreFx, polarity: true, mono: true, ..TrackSend::new(bus) });
    put(s, keys, TrackSend { signal: SendSignal::Midi, ..TrackSend::new(bus) });
    let pairs = vec![HwOut { level_db: -3.0, pan: -0.2, ..HwOut::new(1) }];
    s.edit("Output", Edit::Output { id: bus, output: Output { pairs } });
    s.selected = Some(bus);
}

/// The routing demo with a side chain on channels 3/4: the drums send to the bass's 3/4, where
/// its compressor keys from, and the pad plays into the bus's 3/4 from its own.
pub fn channels(s: &mut State) {
    use daw_core::{Chans, Edit, TrackSend};
    routing(s);
    let (drums, bass, pad, bus) = (s.project.tracks[0].id, s.project.tracks[1].id, s.project.tracks[2].id, s.project.tracks.last().expect("bus").id);
    s.add_fx(Some(bass), "Compressor");
    s.change_chain(Some(bass), "Key", crate::kit::Gesture::Step, |fx| fx[0].key_pair = 1);
    s.edit("Add send", Edit::PutSend { id: drums, index: None, send: Box::new(TrackSend { level_db: -3.0, chans: Chans { from: 0, to: 1 }, ..TrackSend::new(bass) }) });
    let k = s.project.track(pad).and_then(|t| t.sends.first()).map(|x| x.id);
    if let Some(e) = k.and_then(|k| s.send_edit(pad, k, |x| x.chans = Chans { from: 0, to: 1 })) {
        s.edit("Send channels", e);
    }
    s.edit("Channels", Edit::Channels { id: bus, channels: 6 });
    s.selected = Some(bass);
}

/// A big session for measuring the UI: the items demo copied onto 64 tracks, each with an EQ and
/// a compressor, with the mixer open.
pub fn big(s: &mut State) {
    items(s);
    let originals = s.project.tracks.clone();
    let bar = s.project.tempo.bar_start(1.0);
    for k in 0..60 {
        let from = &originals[k % originals.len()];
        let mut t = s.project.new_track();
        t.name = format!("{} {}", from.name, k / originals.len() + 2);
        t.color = Some(daw_core::PALETTE[k % daw_core::PALETTE.len()]);
        t.items = from.items.iter().map(|i| daw_core::Item { id: daw_core::ItemId(0), position: i.position + bar * (k % 4) as f64, ..i.clone() }).collect();
        t.fx = ["EQ", "Compressor"].map(|n| daw_core::FxSlot::builtin(daw_core::Builtin::new(n).expect("built in"))).to_vec();
        s.edit("Add track", daw_core::Edit::InsertTrack { index: s.project.tracks.len(), track: Box::new(t) });
    }
    s.selected = Some(s.project.tracks[0].id);
}

/// Two regions on the ruler and the render dialog set to cut them into FLAC files with stems.
pub fn render(s: &mut State) {
    items(s);
    let c = |k: usize| daw_core::PALETTE[k % daw_core::PALETTE.len()];
    let regions = vec![
        daw_core::project::Region { name: "Verse".into(), start: 0.0, end: 8.0, color: Some(c(2)), matrix: Default::default() },
        daw_core::project::Region { name: "Chorus".into(), start: 8.0, end: 16.0, color: Some(c(5)), matrix: Default::default() },
    ];
    s.edit("Regions", daw_core::Edit::SetRegions { regions });
    s.selection = Some((4.0, 12.0));
    s.render_name = rune_ui::TextEdit::new("Demo song");
    let spec = daw_core::render::RenderSpec { bounds: daw_core::render::Bounds::Regions, format: daw_core::render::RenderFormat::Flac24, normalize: Some(daw_core::render::Normalize { measure: daw_core::render::Measure::Lufs, target: -14.0, only_louder: false, together: true }), limit: Some(-1.0), dither: true, cues: true, ..Default::default() };
    s.render_tags[1] = rune_ui::TextEdit::new("The Demo Band");
    let folder = PathBuf::from("Renders");
    s.render_stats = vec![crate::media::Rendered { path: folder.join("Demo song - Verse.flac"), start: 0.0, secs: 8.0, levels: daw_engine::finish::Levels { overs: 0, bands: [-20.1, -17.2, -27.0], peak: -1.2, true_peak: -1.0, lufs: -14.0, short_term: -12.6, momentary: -10.9, rms: -15.8 }, gain: 2.5 }];
    for (name, files) in [("Demo song - master", 1), ("Demo song - stems", 6)] {
        let files = (0..files).map(|k| folder.join(format!("{name} {k}.wav"))).collect();
        s.render_queue.push_back(crate::media::QueuedRender { approved: None, name: name.into(), spec: spec.clone(), base: folder.join(name), project: s.project.clone(), files });
    }
    s.render_dialog = Some(crate::views::render::RenderDialog { conflicts: Default::default(), spec, folder, stems: crate::views::render::Stems::All, source: crate::views::render::Source::MasterAndStems });
}

/// The render window most of the way through a song that goes over 0 dB in its last chorus.
pub fn render_progress(s: &mut State) {
    s.render_watch = Some(watch_of_a_song(0.62, 2));
    let (_tx, rx) = std::sync::mpsc::channel();
    s.rendering = Some(rx);
}

/// The render window once the song is done, with each file's levels.
pub fn render_done(s: &mut State) {
    render(s);
    s.render_dialog = None;
    let mut w = watch_of_a_song(1.0, 6);
    w.took = Some(std::time::Duration::from_secs_f64(9.4));
    s.render_watch = Some(w);
}

fn watch_of_a_song(done: f32, lanes: usize) -> crate::render_watch::Watch {
    use crate::render_watch::{BINS, Watch};
    let mut w = Watch::new(3, 3.0 * 64.0);
    w.started = std::time::Instant::now().checked_sub(std::time::Duration::from_secs_f64(5.8 * done as f64 / 0.62)).unwrap_or_else(std::time::Instant::now);
    (w.file, w.name, w.done) = (((done * 3.0) as usize).min(2), "Demo song - Chorus.flac".into(), done);
    w.filled = ((done * 3.0).fract() * BINS as f32) as usize;
    if done >= 1.0 {
        w.filled = BINS;
    }
    w.wave.clear(lanes);
    for k in 0..BINS {
        let t = k as f32 / BINS as f32;
        let section = if t < 0.2 { 0.35 } else if t < 0.45 { 0.55 } else if t < 0.55 { 0.3 } else { 0.85 };
        for l in 0..lanes {
            let beat = 0.75 + 0.25 * ((k as f32 * (0.9 + l as f32 * 0.07)).sin() * (k as f32 * 0.13).cos()).abs();
            let v = (section * beat * (1.0 - l as f32 * 0.04)).min(1.2) + if t > 0.8 && (k + l * 11) % 37 < 2 { 0.3 } else { 0.0 };
            w.wave.peaks[k * lanes + l] = v;
            w.wave.over[k * lanes + l] = v > 1.0;
        }
    }
    let made = w.filled * lanes;
    w.overs = w.wave.over[..made].iter().filter(|&&o| o).count() as u64 * 7;
    w.peak = w.wave.peaks[..made].iter().copied().fold(0.0, f32::max);
    w
}

/// A file dragged over the bass track before anything is known of it, and one dropped on the
/// pad track still waiting for its length.
pub fn loading(s: &mut State) {
    items(s);
    let dir = std::env::temp_dir();
    s.drop_hover = Some((s.project.tracks.get(1).map(|t| t.id), 9.0));
    s.drop_file = Some(dir.join("Field recording.wav"));
    if let Some(t) = s.project.tracks.get(2) {
        s.pending.push(crate::media::Pending { path: dir.join("Rehearsal take.flac"), track: Some(t.id), position: 12.0 });
    }
}

/// The items demo plus a synth track with a chord progression open in the piano roll.
pub fn midi(s: &mut State) {
    items(s);
    s.add_track();
    let id = s.project.tracks.last().map(|t| t.id).expect("a track was added");
    s.edit("Rename", daw_core::Edit::Rename { id, name: "Keys".into() });
    s.selected = Some(id);
    s.cursor = 0.0;
    s.add_instrument(id, "Synthesizer");
    s.new_midi_item();
    let chords: [[u8; 3]; 4] = [[57, 60, 64], [53, 57, 60], [48, 52, 55], [55, 59, 62]];
    let mut notes = Vec::new();
    for (bar, chord) in chords.iter().enumerate() {
        for (k, &p) in chord.iter().enumerate() {
            notes.push(daw_core::Note { start: bar as f64 * 2.0, length: 1.75, pitch: p, velocity: 70 + 15 * k as u8, release_velocity: 0, id: 0, muted: false, channel: 0 });
        }
        notes.push(daw_core::Note { start: bar as f64 * 2.0 + 0.5, length: 0.25, pitch: chord[2] + 12, velocity: 110, release_velocity: 0, id: 0, muted: false, channel: 0 });
        notes.push(daw_core::Note { start: bar as f64 * 2.0 + 1.0, length: 0.5, pitch: chord[1] + 12, velocity: 90, release_velocity: 0, id: 0, muted: false, channel: 0 });
    }
    if let Some(r) = s.item
        && let Some(mut item) = s.item(r).cloned()
    {
        if let Some(list) = item.notes_mut() {
            *list = notes;
        }
        s.set_item("Notes", r, item);
    }
}

/// Load the same portable session readers can open. Headless captures have
/// no media worker, so populate waveforms before drawing the first frame.
#[cfg(debug_assertions)]
pub(crate) fn daw(s: &mut State) {
    let folder = PathBuf::from("demo");
    let path = folder.join("daw.daw");
    s.project =
        daw_core::file::load(&path).expect("open demo/daw.daw from the repository root");
    s.path = Some(path);
    s.browser.project_dir = Some(folder.clone());
    s.browser.dir = Some(folder.join("Audio"));
    for track in &mut s.project.tracks {
        let arp = track.name == "Arp";
        track.height = Some(if arp { 104.0 } else { 48.0 });
        track.show_automation = arp;
        for path in track.items.iter().filter_map(|item| item.audio_path()) {
            if s.media.get(path).is_some() {
                continue;
            }
            let clip = daw_media::decode(path, s.media.rate()).expect("decode demo media");
            s.media.insert(Arc::new(clip));
            s.browser.entries.push(crate::views::browser::Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path: path.to_owned(),
                dir: false,
                size: path.metadata().unwrap().len(),
            });
        }
        let level = 0.22 + (track.id.0 as f32 * 1.37).sin().abs() * 0.59;
        s.lives
            .track(track.id)
            .apply([level, level * 0.87], 1. / 60.);
    }
    s.lives.master.apply([0.86, 0.82], 1. / 60.);
    s.browser.entries.sort_by(|a, b| a.name.cmp(&b.name));
    s.selected = s
        .project
        .tracks
        .iter()
        .find(|t| t.name == "Arp")
        .map(|t| t.id);
    // Enlarge the quiet stereo swells without changing their playback gain.
    s.peaks_zoom = 8.0;
    // Match the stock windowed layout even when capturing without a desktop.
    let layout = daw_core::layout::Layout::default();
    s.settings.panels_in_windows = Some(layout.panels_in_windows.unwrap_or(true));
    s.settings.hide_browser = layout.hide_browser;
    s.settings.hide_performance = layout.hide_performance;
    s.settings.hide_dock = layout.hide_dock;
    let tempo = &s.project.tempo;
    s.bars = tempo.bar_at_qn(tempo.qn_at(s.project.loop_range.1)) as f32 + 0.25;
    s.cursor = s.project.tempo.bar_start(6.0);
    crate::views::performance::demo_readings(s);
    // Expand every tie at the top of the Busiest first list.
    if let Some(reading) = &s.perf.reading {
        let rows = reading.tracks.iter().filter(|t| t.track.is_some() && !t.fx.is_empty());
        let peak = rows.clone().map(|t| t.cpu).fold(0.0, f32::max);
        s.perf.open = rows.filter(|t| t.cpu == peak).map(|t| t.track).collect();
    }
    s.dock = crate::app::Dock::Mixer;
}
