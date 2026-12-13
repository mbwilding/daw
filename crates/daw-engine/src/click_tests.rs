//! Click source items: their clicks land on the beats through the track's effects and fader,
//! in renders and stems, follow tempo changes as they're made, and cost nothing to play.

use crate::tests::run;
use crate::{Engine, render_range, render_stems};
use daw_core::click::{ClickFollow, ClickSource};
use daw_core::curve::{Point, Shape};
use daw_core::{Item, Project, TempoMap};
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

const RATE: usize = 48_000;

#[test]
fn metronome_lands_on_the_audio_through_hiron_tempo_and_meter_changes() {
    let tempo = daw_core::rpp::read(r#"<REAPER_PROJECT 0.1
TEMPO 169 4 4
<METRONOME 6 2
PATTERN 2863311530 2863311529
MULT 1
>
<TEMPOENVEX
ACT 1 -1
PT 0 106 1
PT 81.509433962264 159 1 262147 0 1
PT 190.188679245283 106 1
>
>"#, Path::new(".")).unwrap().tempo;
    for delayed in [false, true] {
        let mut p = Project { tempo: tempo.clone(), metronome: true, ..Default::default() };
        let mut t = p.new_track();
        let start = 81.509433962264 - 4.0 * 60.0 / 106.0;
        let base = (start * RATE as f64).round() as usize - 1000;
        let mut signal = vec![0.0; RATE * 5];
        let mut beats = Vec::new();
        for k in 0..10 {
            let time = if k < 4 { start + k as f64 * 60.0 / 106.0 } else { 81.509433962264 + (k - 4) as f64 * 60.0 / 159.0 };
            let frame = (time * RATE as f64).round() as usize - base;
            signal[frame] = 0.25;
            beats.push(frame);
        }
        let pulse = Arc::new(Clip::from_planes("pulse.wav", RATE as u32, [signal, vec![0.0; RATE * 5]]));
        t.items.push(Item::audio("pulse.wav", base as f64 / RATE as f64, 5.0));
        p.tracks.push(t);
        if delayed {
            p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
        }
        let (mut engine, mut proc) = Engine::offline(&p, RATE as u32);
        let mut spec = daw_core::settings::Metronome { volume_db: 0.0, ..Default::default() };
        spec.accent.sample = Some("accent.wav".into());
        spec.beat.sample = Some("beat.wav".into());
        engine.set_metronome(&spec);
        engine.sync(&p, |path| {
            if path == Path::new("pulse.wav") { return Some(pulse.clone()); }
            let level = if path == Path::new("accent.wav") { 0.5 } else { 0.25 };
            Some(Arc::new(Clip::from_planes(path, RATE as u32, [vec![0.0], vec![level]])))
        });
        let latency = engine.latency();
        assert_eq!(latency > 0, delayed);
        engine.seek(base as f64 / RATE as f64);
        engine.play();
        proc.set_output_delay(4_000_000);
        let mut out = [0.0; 254];
        let mut clicks = Vec::new();
        let mut audio = Vec::new();
        for block in 0..(RATE * 45 / 10 / 127) {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
            for (i, [l, r]) in out.as_chunks::<2>().0.iter().enumerate() {
                if l.abs() > 0.1 { audio.push(block * 127 + i); }
                if r.abs() > 0.1 { clicks.push((block * 127 + i, *r > 0.4)); }
            }
        }
        assert_eq!(audio, beats.iter().map(|i| i + latency).collect::<Vec<_>>());
        assert_eq!(clicks, audio.into_iter().enumerate().map(|(k, i)| (i, matches!(k, 0 | 4 | 7))).collect::<Vec<_>>());
    }
}

#[test]
fn delayed_metronome_discards_pending_beats_on_seek_and_resumes_on_the_next_loop() {
    let mut p = Project { loop_range: (0.0, 0.01), looping: true, metronome: true, ..Default::default() };
    p.master.fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
    let (mut engine, mut proc) = Engine::offline(&p, RATE as u32);
    let mut spec = daw_core::settings::Metronome::default();
    spec.accent.sample = Some("pulse.wav".into());
    engine.set_metronome(&spec);
    let sample = Arc::new(Clip::from_planes("pulse.wav", RATE as u32, [vec![1.0], vec![1.0]]));
    engine.sync(&p, |_| Some(sample.clone()));
    engine.play();
    let delay = engine.latency();
    assert!(delay > 32);
    assert!(run(&mut proc, 32).iter().all(|v| *v == 0.0));
    engine.seek(0.0);
    let out = run(&mut proc, 1200);
    let clicks: Vec<_> = out.as_chunks::<2>().0.iter().enumerate().filter_map(|(i, f)| (f[0] > 0.0).then_some(i)).collect();
    assert_eq!(clicks, [480 + delay, 960 + delay]);
}

fn no_clips(_: &Path) -> Option<Arc<Clip>> {
    None
}

/// 120 then 90 at bar 3, 4/4 then 3/4 from bar 3 and 6/8 from bar 5.
fn changing() -> daw_core::Tempo {
    let mut t = daw_core::Tempo::new(120.0, 4, 4);
    t.set_points(vec![Point { at: 0.0, value: 120.0, shape: Shape::Square, tension: 0.0 }, Point { at: 8.0, value: 90.0, shape: Shape::Square, tension: 0.0 }]);
    t.set_signature(8.0, Some((3, 4)));
    t.set_signature(14.0, Some((6, 8)));
    t
}

fn utility(db: f32) -> daw_core::FxSlot {
    let mut b = daw_core::Builtin::new("Utility").unwrap();
    b.set(0, db);
    daw_core::FxSlot::builtin(b)
}

/// A project with one track playing a click source from 0 to `len` seconds, through a 6 dB cut
/// in its effects and a 6 dB lower fader.
fn clicking(len: f64) -> Project {
    let mut p = Project { metronome: false, tempo: changing(), ..Default::default() };
    let mut t = p.new_track();
    t.volume_db = -6.0;
    t.fx.push(utility(-6.0));
    t.items.push(Item::click(0.0, len, ClickSource::default()));
    p.tracks.push(t);
    p.assign_item_ids();
    p
}

/// Where each click starts in interleaved stereo `out`, and its peak on the left.
fn onsets(out: &[f32]) -> Vec<(usize, f32)> {
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < left.len() {
        if left[i].abs() > 1e-6 {
            let end = (i + RATE / 50).min(left.len());
            found.push((i, left[i..end].iter().fold(0.0f32, |m, s| m.max(s.abs()))));
            i = end;
        } else {
            i += 1;
        }
    }
    found
}

/// Whether the clicks in `out` start on `frames`, a sine's first frame being silent.
fn starts(out: &[f32], frames: &[usize]) -> bool {
    let got = onsets(out);
    got.len() == frames.len() && got.iter().zip(frames).all(|(g, f)| g.0.abs_diff(*f) <= 1)
}

#[test]
fn a_click_source_plays_every_beat_with_bar_accents_through_the_tracks_effects_and_fader() {
    let p = clicking(12.0);
    let out = render_range(&p, RATE as u32, &Default::default(), no_clips, (0.0, 12.0), 0.0, |_| {});
    let got = onsets(&out);
    let map = TempoMap::new(p.tempo.clone());
    let want = ClickSource::default().clicks(&p.tracks[0].items[0], &map, 0.0, 12.0);
    assert_eq!(got.len(), want.len(), "{got:?}");
    let quarter = daw_core::mix::db_to_gain(-12.0);
    for (g, w) in got.iter().zip(&want) {
        let frame = (w.at * RATE as f64).round() as usize;
        assert!(g.0.abs_diff(frame) <= 1, "a click at {} for the beat at {}", g.0, frame);
        let level = if w.sound == 0 { 0.5 } else { 0.25 } * quarter;
        assert!((g.1 - level).abs() < level * 0.02, "{} against {level} at {}", g.1, w.at);
    }
    let bars: Vec<f64> = want.iter().filter(|c| c.sound == 0).map(|c| c.at).collect();
    assert_eq!(bars.len(), 6);
    assert!([0.0, 2.0, 4.0, 6.0, 8.0, 10.0].iter().zip(&bars).all(|(a, b)| (a - b).abs() < 1e-9), "accents on every bar through the tempo and signature changes: {bars:?}");
}

#[test]
fn item_volume_fades_and_mute_shape_the_clicks_and_stems_carry_them() {
    let mut p = clicking(4.0);
    let id = p.tracks[0].id;
    let i = &mut p.tracks[0].items[0];
    i.gain_db = -6.0;
    i.fade_in = 1.0;
    i.fade_in_shape = daw_core::FadeShape::Linear;
    let out = render_range(&p, RATE as u32, &Default::default(), no_clips, (0.0, 4.0), 0.0, |_| {});
    let got = onsets(&out);
    let full = 0.25 * daw_core::mix::db_to_gain(-18.0);
    let (_, level) = got.iter().find(|(f, _)| f.abs_diff(RATE / 2) <= 1).copied().unwrap();
    assert!((level - full * 0.5).abs() < full * 0.03, "half way through a linear fade in: {level} against {full}");
    let stems = render_stems(&p, RATE as u32, &Default::default(), no_clips, (0.0, 4.0), 0.0, &[id], |_| {});
    assert_eq!(onsets(&stems[0]).iter().map(|o| o.0).collect::<Vec<_>>(), got.iter().map(|o| o.0).collect::<Vec<_>>(), "the stem holds the same clicks");
    p.tracks[0].items[0].muted = true;
    let out = render_range(&p, RATE as u32, &Default::default(), no_clips, (0.0, 4.0), 0.0, |_| {});
    assert!(out.iter().all(|s| *s == 0.0), "a muted click source is silent");
}

#[test]
fn a_tempo_change_moves_the_clicks_as_it_is_made_and_playing_never_allocates() {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    t.items.push(Item::click(0.0, 60.0, ClickSource { follow: ClickFollow::Project, ..Default::default() }));
    p.tracks.push(t);
    p.assign_item_ids();
    let (mut engine, mut proc) = Engine::offline(&p, RATE as u32);
    engine.sync(&p, no_clips);
    engine.play();
    let mut out = vec![0.0f32; 512];
    for _ in 0..8 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
    }
    engine.seek(0.0);
    let block = run(&mut proc, RATE);
    assert!(starts(&block, &[0, RATE / 2]), "120: a click every half second");
    p.tempo = daw_core::Tempo::new(60.0, 4, 4);
    engine.sync(&p, no_clips);
    engine.seek(0.0);
    let block = run(&mut proc, 2 * RATE);
    assert!(starts(&block, &[0, RATE]), "60, straight away: a click a second");
}

#[test]
fn a_click_sample_plays_in_place_of_the_tone_and_a_missing_one_falls_back_to_it() {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    let mut src = ClickSource { volume_db: 0.0, others_db: 0.0, ..Default::default() };
    src.sounds[0].sample = Some("tick.wav".into());
    t.items.push(Item::click(0.0, 1.0, src));
    p.tracks.push(t);
    p.assign_item_ids();
    let tick = Arc::new(Clip::from_planes("tick.wav", RATE as u32, [vec![0.75; 10], vec![0.75; 10]]));
    let with = render_range(&p, RATE as u32, &Default::default(), |q: &Path| (q == Path::new("tick.wav")).then(|| tick.clone()), (0.0, 1.0), 0.0, |_| {});
    assert!((with[0] - 0.75).abs() < 1e-6 && with[20] == 0.0, "the sample's ten frames");
    let without = render_range(&p, RATE as u32, &Default::default(), no_clips, (0.0, 1.0), 0.0, |_| {});
    let peak = without[..RATE / 50 * 2].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!((peak - 1.0).abs() < 0.01, "a collaborator without the sample hears sound A's tone: {peak}");
}

/// One click source item as a REAPER project file has it, read straight from its text.
struct Saved {
    track: usize,
    position: f64,
    length: f64,
    offset: f64,
    looped: bool,
    muted: bool,
    gain: f64,
    pan: f64,
    fades: (f64, f64),
    vol: (f64, f64),
    follows: bool,
}

/// The click source items of a REAPER project, and how many plugins are in each track's chain.
fn saved(text: &str) -> (Vec<Saved>, Vec<usize>) {
    let mut chains = Vec::new();
    let mut found = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut track = 0;
    #[allow(clippy::type_complexity)]
    let mut item: Option<(Vec<(String, Vec<f64>)>, bool)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(tag) = line.strip_prefix('<') {
            let mut words = tag.split_whitespace();
            let name = words.next().unwrap_or("").to_string();
            match name.as_str() {
                "TRACK" => {
                    track += 1;
                    chains.push(0);
                }
                "VST" | "JS" | "AU" | "CLAP" | "DX" | "LV2" if stack.len() == 3 && stack[1] == "TRACK" && stack[2] == "FXCHAIN" => chains[track - 1] += 1,
                "ITEM" => item = Some((Vec::new(), false)),
                "SOURCE" if words.next() == Some("CLICK") => {
                    if let Some(i) = item.as_mut() {
                        i.1 = true;
                    }
                }
                _ => {}
            }
            stack.push(name);
        } else if line == ">" {
            if stack.pop().as_deref() == Some("ITEM")
                && let Some((keys, true)) = item.take()
            {
                let get = |k: &str, n: usize| keys.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.get(n).copied());
                let src = |k: &str, n: usize| keys.iter().rev().find(|(key, _)| key == k).and_then(|(_, v)| v.get(n).copied());
                found.push(Saved {
                    track,
                    position: get("POSITION", 0).unwrap_or(0.0),
                    length: get("LENGTH", 0).unwrap_or(0.0),
                    offset: get("SOFFS", 0).unwrap_or(0.0),
                    looped: get("LOOP", 0).unwrap_or(1.0) != 0.0,
                    muted: get("MUTE", 0).unwrap_or(0.0) != 0.0,
                    gain: get("VOLPAN", 0).unwrap_or(1.0) * get("VOLPAN", 2).unwrap_or(1.0),
                    pan: get("VOLPAN", 1).unwrap_or(0.0),
                    fades: (get("FADEIN", 1).unwrap_or(0.0), get("FADEOUT", 1).unwrap_or(0.0)),
                    vol: (src("VOL", 0).unwrap_or(0.5), src("VOL", 1).unwrap_or(0.25)),
                    follows: src("AUTO", 0).unwrap_or(1.0) == 1.0,
                });
            }
        } else if let Some((keys, _)) = item.as_mut() {
            let mut words = line.split_whitespace();
            if let Some(k) = words.next() {
                keys.push((k.to_string(), words.map_while(|w| w.parse().ok()).collect()));
            }
        }
    }
    (found, chains)
}

/// Every REAPER project in `DAW_CLICK_PROJECTS` with a click source opens with its click items
/// as saved, each playing on the project's beats with A and B at their saved levels.
#[test]
#[ignore = "reads REAPER projects from DAW_CLICK_PROJECTS"]
fn real_projects_with_click_sources_open_with_them_playing() {
    let Ok(dir) = std::env::var("DAW_CLICK_PROJECTS") else { return };
    let (mut projects, mut items, mut heard_items, mut chained, mut mastered) = (0, 0, 0, 0, 0);
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if !daw_core::rpp::is_rpp(&path) {
            continue;
        }
        let (want, chains) = saved(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        if want.is_empty() {
            continue;
        }
        projects += 1;
        let p = daw_core::rpp::load(&path).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        let got: Vec<(usize, &Item)> = p.tracks.iter().enumerate().flat_map(|(k, t)| t.items.iter().filter(|i| i.click_source().is_some()).map(move |i| (k + 1, i))).collect();
        assert_eq!(got.len(), want.len(), "{}: every click source comes in", path.display());
        let map = TempoMap::new(p.tempo.clone());
        for ((track, i), w) in got.iter().zip(&want) {
            items += 1;
            let at = format!("{} item at {}", path.display(), w.position);
            assert_eq!(*track, w.track, "{at}: on its track");
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            assert!(near(i.position, w.position) && near(i.length, w.length) && near(i.offset, w.offset), "{at}: place {:?}", (i.position, i.length, i.offset));
            assert_eq!((i.looped, i.muted), (w.looped, w.muted), "{at}: loop and mute");
            assert!(near(i.fade_in, w.fades.0) && near(i.fade_out, w.fades.1), "{at}: fades {:?}", (i.fade_in, i.fade_out));
            assert!((daw_core::mix::db_to_gain(i.gain_db) as f64 - w.gain).abs() < 1e-3, "{at}: volume {} against {}", i.gain_db, w.gain);
            assert_eq!(i.click_source().unwrap().follow == ClickFollow::Project, w.follows, "{at}: follows the project");
            let chain = &p.tracks[track - 1];
            assert_eq!(chain.fx.len(), chains[track - 1], "{at}: the track's chain");
            chained += usize::from(!chain.fx.is_empty());
            let mut path = Some(chain);
            let mut open = !i.muted && chain.plays(i);
            while let Some(t) = path {
                open &= !t.mute && t.parent_send;
                path = t.parent.and_then(|id| p.track(id));
            }
            if open && i.length > 1.0 {
                mastered += 1;
                let solo = daw_core::render::soloed(&p, Some(chain.id));
                let start = i.position + i.fade_in.max(0.05);
                let out = render_range(&solo, RATE as u32, &Default::default(), no_clips, (start, (start + 2.0).min(i.end())), 0.0, |_| {});
                assert!(out.iter().any(|v| v.abs() > 1e-3), "{at}: heard through the track's chain, its folders and the master");
            }

            let mut alone = Project { metronome: false, tempo: p.tempo.clone(), ..Default::default() };
            let mut t = alone.new_track();
            t.items.push(Item { muted: false, ..(*i).clone() });
            alone.tracks.push(t);
            alone.assign_item_ids();
            let from = i.position + i.fade_in + 0.01;
            let to = (i.end() - i.fade_out - 0.01).min(from + 8.0);
            if to - from < 0.5 || !w.follows {
                continue;
            }
            heard_items += 1;
            let out = render_range(&alone, RATE as u32, &Default::default(), no_clips, (from, to), 0.0, |_| {});
            let heard = onsets(&out);
            let beat_at = |secs: f64| {
                let qn = map.qn_at(secs);
                qn * map.signature(map.bar_at_qn(qn).floor()).1 as f64 / 4.0
            };
            let beats = (beat_at(to - 0.005).floor() - beat_at(from).ceil()) as usize + 1;
            assert!(heard.len().abs_diff(beats) <= 1, "{at}: {} clicks for {beats} beats", heard.len());
            for (f, peak) in &heard[..heard.len().min(beats)] {
                let secs = from + *f as f64 / RATE as f64;
                let b = beat_at(secs);
                assert!((b - b.round()).abs() * 60.0 / map.bpm_at(secs) < 3.0 / RATE as f64, "{at}: a click at {secs} is on a beat ({b})");
                if w.pan == 0.0 {
                    let bars = map.to_bars(secs);
                    let level = if (bars - bars.round()).abs() < 1e-4 { w.vol.0 } else { w.vol.1 } * w.gain;
                    assert!((*peak as f64 - level).abs() < level * 0.02 + 1e-4, "{at}: {peak} at {secs} against {level}");
                }
            }
        }
    }
    eprintln!("{projects} projects, {items} click items, {heard_items} heard on their beats, {chained} on tracks with effects, {mastered} reaching the master");
    assert!(projects > 0);
}

/// The metronome plays its own pattern and speed, and a time signature change that sets a
/// pattern, and a click source following the project plays the same, all while playing live
/// without allocating.
#[test]
fn the_metronome_and_a_click_source_following_it_play_its_patterns() {
    use daw_core::click::{ClickPattern, ClickSpeed};
    let mut tempo = daw_core::Tempo { pattern: Some(ClickPattern::new("A.B.")), click_speed: ClickSpeed::Two, ..daw_core::Tempo::new(120.0, 4, 4) };
    tempo.signatures.push(daw_core::tempo::Signature { at: 4.0, num: 4, den: 4, pattern: Some(ClickPattern::new("AB")) });
    let p = Project { tempo, ..Default::default() };
    let (mut engine, mut proc) = Engine::offline(&p, RATE as u32);
    engine.play();
    let mut out = Vec::new();
    let mut block = vec![0.0f32; 1024 * 2];
    for _ in 0..(RATE * 4 / 1024) {
        block.fill(0.0);
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut block, 2));
        out.extend_from_slice(&block);
    }
    let mut got: Vec<usize> = onsets(&out).iter().map(|o| o.0).collect();
    got.dedup_by(|b, a| *b - *a < RATE / 20);
    let eighth = RATE / 4;
    let want: Vec<usize> = [0, 2, 4, 6, 8, 9, 10, 11, 12, 13, 14, 15].iter().map(|k| k * eighth).collect();
    assert!(got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| g.abs_diff(*w) <= 1), "eighths, every other one resting in the first bar: {got:?}");
    let mut q = p.clone();
    q.metronome = false;
    let mut t = q.new_track();
    t.items.push(Item::click(0.0, 4.0, ClickSource::default()));
    q.tracks.push(t);
    let rendered = render_range(&q, RATE as u32, &Default::default(), no_clips, (0.0, 4.0), 0.0, |_| {});
    assert!(starts(&rendered, &want), "{:?}", onsets(&rendered));
}
