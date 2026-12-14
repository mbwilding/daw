//! Arrange previews use source peaks, never a second pass through the audio engine.
use super::*;
use daw_core::Routing;

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Master(&'a Routing<'a>, &'a [bool]),
    Folder(TrackId, &'a [usize]),
}

// Time-anchored tiles let follow mode move existing geometry between frames.
const TILE: usize = 512;

pub(super) fn tiles(s: &State, h: f32, source: Source<'_>) -> El {
    let layers = enabled(s, source);
    if layers == (false, false) { return el().absolute(0., 0.).size(0., 0.); }
    let width = s.lives.lane_width.get();
    let mut lane = exact(el().absolute(0., 0.).size(width, h).clip_rounded(0.));
    if width < 1. { return lane; }
    let scale = width as f64 / s.bars.max(0.01) as f64;
    let origin = s.view * scale + f64::from(s.lives.follow_offset.get()[0]);
    let first = (origin / TILE as f64).floor() as i64;
    let end = ((origin + width as f64 + f64::from(s.lives.follow_pad.get())) / TILE as f64).ceil() as i64;
    let name = match source {
        Source::Master(..) => "master-mix".to_string(),
        Source::Folder(id, _) => format!("folder-mix-{}", id.0),
    };
    let key = (layers, s.changes, s.media_completed, tempo_key(&s.project.tempo), scale.to_bits(), h.to_bits(), s.peaks_zoom.to_bits());
    for index in first..end {
        let start = index as f64 * TILE as f64;
        let tile = memo(format!("{name}-{index}"), (index, key), || {
            canvas(draw(s, source, start, scale, h)).cache().motion(Spring::NONE).size(TILE as f32, h)
        });
        lane = lane.child(exact(el().key(format!("{name}-position-{index}")).live_offset(&s.lives.follow_offset).absolute((start - origin) as f32, 0.).size(TILE as f32, h).child(tile)));
    }
    lane
}

// Count a track once even if several buses feed the master. Exclude disconnected
// tracks and disabled sends. Sidechains alone do not contribute a waveform.
fn connected(r: &Routing, audible: &[bool], midi: bool) -> Vec<bool> {
    let mut inputs = vec![Vec::new(); r.tracks().len()];
    let mut stack = Vec::new();
    for (i, t) in r.tracks().iter().enumerate() {
        if !audible[i] { continue; }
        if t.parent_send {
            if let Some(parent) = t.parent.and_then(|id| r.index(id)) {
                inputs[parent].push(i);
            } else {
                stack.push(i);
            }
        }
        for send in &t.sends {
            if !send.mute && (if midi { send.signal.midi() } else { send.signal.audio() }) && let Some(dest) = r.index(send.to) {
                inputs[dest].push(i);
            }
        }
    }
    let mut heard = vec![false; inputs.len()];
    while let Some(i) = stack.pop() {
        if !std::mem::replace(&mut heard[i], true) { stack.extend_from_slice(&inputs[i]); }
    }
    heard
}

fn enabled(s: &State, source: Source<'_>) -> (bool, bool) {
    let settings = &s.settings;
    match source {
        Source::Master(..) => (!settings.hide_master_audio_preview, !settings.hide_master_midi_preview),
        Source::Folder(..) => (!settings.hide_parent_audio_preview, !settings.hide_parent_midi_preview),
    }
}

struct Summary {
    energy: [f32; TILE],
    notes: Vec<([f32; 4], Color)>,
}

fn summarize(s: &State, source: Source<'_>, start: f64, scale: f64, h: f32) -> Summary {
    let tempo = &s.project.tempo;
    let width = TILE as f32;
    let x = |secs| (tempo.to_bars(secs) * scale - start) as f32;
    let from = tempo.bar_start(start / scale);
    let to = tempo.bar_start((start + TILE as f64) / scale);
    let mut energy = [0f32; TILE];
    let mut notes = Vec::new();
    let (waves, pitches) = enabled(s, source);
    let mut add = |t: &Track, audio: bool, midi: bool| {
        for item in &t.items {
            if item.end() <= from || item.position >= to || !t.plays(item) { continue; }
            let left = x(item.position);
            let right = x(item.end());
            if right <= left || right <= 0. || left >= width { continue; }
            if item.notes().is_some() {
                if !pitches || !midi { continue; }
                let clock = item.note_clock(tempo);
                for n in item.played_notes(tempo).iter().filter(|n| !n.muted) {
                    let a = x(clock.secs(n.start)).max(left).max(0.);
                    let b = x(clock.secs(n.start + n.length)).min(right).min(width);
                    if b > a {
                        let y = 2. + 127u8.saturating_sub(n.pitch) as f32 / 127. * (h - 6.);
                        notes.push(([a, y, (b - a).max(1.), 1.8], track_rgb(t.color).mix(TEXT(), 0.35)));
                    }
                }
                continue;
            }
            if !waves || !audio { continue; }
            let Some(path) = item.source_key() else { continue };
            let Some(Status::Ready(clip)) = s.media.status(&path) else { continue };
            let a = left.max(0.).floor() as usize;
            let b = right.min(width).ceil() as usize;
            let span = ((-left / (right - left)).max(0.) as f64, ((width - left) / (right - left)).min(1.) as f64);
            let peaks = wave_columns(tempo, item.position, &clip.peaks, clip.rate, (item.offset, item.length), item.warp().as_ref(), span, b - a, item.loop_period(clip.secs()));
            let gain = item.play_gain() * mix::db_to_gain(t.volume_db);
            let lanes = wave_lanes(item.channels, clip.source_channels);
            for (sum, p) in energy[a..b].iter_mut().zip(peaks) {
                let peak = lanes.iter().map(|pick| {
                    let [lo, hi] = pick(&p);
                    hi.abs().max(lo.abs())
                }).fold(0., f32::max);
                *sum += (peak * gain).powi(2);
            }
        }
    };
    match source {
        Source::Master(r, audible) => {
            let audio = connected(r, audible, false);
            let midi = connected(r, audible, true);
            for (i, t) in r.tracks().iter().enumerate() {
                if audio[i] || midi[i] { add(t, audio[i], audio[i] || midi[i]); }
            }
        }
        Source::Folder(_, children) => {
            for &i in children {
                if let Some(t) = s.project.tracks.get(i) { add(t, true, true); }
            }
        }
    }
    Summary { energy, notes }
}

fn draw(s: &State, source: Source<'_>, start: f64, scale: f64, h: f32) -> Shape {
    let Summary { energy, notes } = summarize(s, source, start, scale, h);
    let width = TILE as f32;
    let mut shape = Shape::new();
    if energy.iter().any(|&e| e > 0.) {
        let mid = h * 0.5;
        // A soft display scale leaves headroom for dense arrangements.
        let points = (0..=TILE).map(|i| {
            let peak = energy[i.min(TILE - 1)].sqrt() * s.peaks_zoom;
            let rise = (mid - 4.) * peak / (0.45 + peak);
            (i as f32, mid - rise, mid + rise)
        });
        shape = shape.triangles(strip(points), [TEAL().alpha(0.46)]);
    }
    for (rect, color) in notes { shape = shape.rect(rect, color); }
    shape.view_box(width, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master(s: &State) -> Summary {
        let routing = s.project.routing();
        summarize(s, Source::Master(&routing, &mix::audible_all(&routing)), 0., 256., 80.)
    }

    #[test]
    fn previews_stay_on_the_ruler_while_following_across_tile_edges() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.bars = 4.;
        let mut rt = crate::cursor::window(s);
        rt.frame(0.5);
        for (px, bars) in [(128., 4.), (510., 4.), (515., 4.), (520., 4.), (1028., 2.), (300., 8.), (0., 4.)] {
            rt.update(|s, tx| {
                tx.instant();
                s.bars = bars;
                s.view = px * bars as f64 / s.lives.lane_width.get() as f64;
            });
            rt.frame(1. / 144.);
            let ruler = crate::cursor::rect(&rt, "ruler");
            let mut seen = 0;
            for e in rt.elements() {
                if let Some(index) = e.key.as_deref().and_then(|key| key.strip_prefix("master-mix-position-")) {
                    seen += 1;
                    let x = ruler[0] + index.parse::<f32>().unwrap() * TILE as f32 - px as f32;
                    assert!((e.rect[0] - x).abs() <= 1., "scroll {px}, expected {x}, got {:?}, target {:?}", e.rect, e.target);
                }
            }
            assert!(seen > 0);
        }
    }

    #[test]
    fn ruler_and_tracks_follow_the_same_position() {
        let mut s = State::new();
        crate::demo::midi(&mut s);
        s.bars = 4.;
        s.settings.center_playhead = true;
        s.playing = true;
        let parent = s.project.tracks[0].id;
        s.project.tracks[1].parent = Some(parent);
        let clip = s.project.tracks[1].items[0].id;
        let start = s.project.tempo.bar_start(3.);
        let end = s.project.tempo.bar_start(4.);
        s.project.markers = vec![daw_core::Marker { name: "A".into(), position: start, color: None, lane: 0 }];
        s.project.regions = vec![daw_core::project::Region { name: "A".into(), start, end, color: None, matrix: Default::default() }];
        s.selection = Some((start, end));
        let mut rt = crate::cursor::window(s);
        rt.frame(0.5);
        for i in 0..90 {
            rt.state.view = i as f64 * 0.01;
            assert!(move_viewport(&rt.state));
            rt.frame(1. / 144.);
            let left = |key: &str| crate::cursor::rect(&rt, key)[0];
            let zero = left("ruler") + pos_x(&rt.state, 0.);
            for key in [format!("item-{}", clip.0), format!("folder-mix-{}-position-0", parent.0), "master-mix-position-0".into()] {
                assert!((left(&key) - zero).abs() < 1.1, "{key} at {} expected {zero} on frame {i}", left(&key));
            }
            let expected = left("ruler") + pos_x(&rt.state, start);
            for (key, inset) in [("marker-0", 0.), ("marker-line-0", 0.), ("ruler-bar-3", 0.), ("selection", 0.), ("ruler-selection", 0.), ("region-0", 2.)] {
                assert!((left(key) - expected - inset).abs() < 1.1, "{key} at {} expected {expected} on frame {i}", left(key));
            }
        }
    }

    #[test]
    fn nested_midi_and_audio_are_previewed_once_and_follow_routing() {
        let mut s = State::new();
        for _ in 0..3 { s.add_track(); }
        let parent = s.project.tracks[0].id;
        let bus = s.project.tracks[1].id;
        s.project.tracks[1].parent = Some(parent);
        let child = &mut s.project.tracks[2];
        child.parent = Some(bus);
        let n = daw_core::Note { start: 0., length: 1., pitch: 60, velocity: 100, muted: false, channel: 0, id: 0 };
        child.items.push(Item::midi(0., 2., vec![n, daw_core::Note { muted: true, ..n }]));
        child.items.push(Item::audio("sum.wav", 0., 1.));
        s.media.insert(std::sync::Arc::new(daw_media::Clip::from_planes("sum.wav", 48000, [vec![0.5; 48000], vec![0.; 48000]])));
        let preview = master(&s);
        assert_eq!(preview.notes.len(), 1);
        assert!(preview.energy[12] > 0. && preview.energy[400] == 0.);
        let folder = summarize(&s, Source::Folder(parent, &[1, 2]), 0., 256., 80.);
        assert_eq!(folder.notes[0].0, preview.notes[0].0);
        assert_eq!(folder.energy, preview.energy);
        s.settings.hide_master_midi_preview = true;
        s.settings.hide_parent_audio_preview = true;
        let folder = summarize(&s, Source::Folder(parent, &[1, 2]), 0., 256., 80.);
        assert_eq!(folder.notes.len(), 1);
        assert!(folder.energy.iter().all(|v| *v == 0.));
        assert!(master(&s).notes.is_empty());
        s.settings.hide_master_midi_preview = false;
        s.project.tracks[2].sends.push(daw_core::TrackSend::new(parent));
        assert_eq!(master(&s).energy, preview.energy);
        s.project.tracks[2].parent_send = false;
        assert_eq!(master(&s).energy, preview.energy);
        s.project.tracks[2].sends[0].mute = true;
        assert!(master(&s).energy.iter().all(|v| *v == 0.));
        s.project.tracks[2].parent_send = true;
        s.project.tracks[0].mute = true;
        assert!(master(&s).notes.is_empty());
        assert!(master(&s).energy.iter().all(|v| *v == 0.));
    }
}
