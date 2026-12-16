//! What RPP projects bring that plays: take envelopes, looped items, fixed lanes, pre-FX
//! VCA followers and sub-projects.

use daw_core::group::{Group, GroupId, Membership, Vca};
use daw_core::project::FixedLanes;
use daw_core::{Curve, Item, Point, Project, TakeEnv};
use daw_engine::render_range;
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn dc(secs: f64) -> Arc<Clip> {
    let n = (secs * RATE as f64) as usize;
    Arc::new(Clip::from_planes("dc.wav", RATE, [vec![0.25; n], vec![0.25; n]]))
}

fn one_item(item: Item) -> Project {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    t.items.push(item);
    p.tracks.push(t);
    p
}

/// The frame `secs` in.
fn frame(p: &Project, clip: &Arc<Clip>, secs: f64) -> [f32; 2] {
    let out = daw_engine::render(p, RATE, &Default::default(), |_: &Path| Some(clip.clone()), |_| {});
    let k = (secs * RATE as f64) as usize * 2;
    [out[k], out[k + 1]]
}

fn flat(item: &mut Item, kind: TakeEnv, v: f64) {
    item.set_envelope(kind, Some(&Curve::new(vec![Point::new(item.position, v), Point::new(item.end(), v)])));
}

#[test]
fn fractional_edits_round_the_source_displacement_once() {
    let mut data = vec![0.0; RATE as usize];
    data[1000] = 0.25;
    let clip = Arc::new(Clip::from_planes("hit.wav", RATE, [data.clone(), data]));
    let mut item = Item::audio("hit.wav", 100.1 / RATE as f64, 0.1);
    item.offset = 100.56 / RATE as f64;
    assert_eq!(frame(&one_item(item), &clip, 1000.25 / RATE as f64), [0.25; 2]);
}

#[test]
fn rpp_fades_keep_subsample_timing() {
    let mut item = Item::audio("dc.wav", 0.25 / RATE as f64, 0.45 + 0.38 / RATE as f64);
    item.exact_fades = true;
    item.fade_in = 9601.3 / RATE as f64;
    item.fade_out = item.fade_in;
    item.fade_in_shape = daw_core::FadeShape::Linear;
    item.fade_out_shape = daw_core::FadeShape::Linear;
    let project = one_item(item);
    let clip = dc(0.5);
    for (sample, expected) in [(4800, 0.49990626), (16800, 0.49996355)] {
        let [level, _] = frame(&project, &clip, (sample as f64 + 0.25) / RATE as f64);
        assert!((4.0 * level - expected).abs() < 1e-6, "{sample}: {level}");
    }
}

#[test]
fn rpp_fade_out_reaches_zero_at_the_exclusive_end() {
    let mut item = Item::audio("dc.wav", 0.0, 0.1);
    item.exact_fades = true;
    item.fade_out = 4.0 / RATE as f64;
    item.fade_out_shape = daw_core::FadeShape::Linear;
    assert_eq!(frame(&one_item(item), &dc(0.2), 4799.25 / RATE as f64), [0.0625; 2]);
}

#[test]
fn take_envelopes_turn_down_pan_and_mute_the_take() {
    let clip = dc(2.0);
    let mut item = Item::audio("dc.wav", 0.0, 1.0);
    flat(&mut item, TakeEnv::Volume, -6.0);
    let [l, r] = frame(&one_item(item.clone()), &clip, 0.5);
    let want = 0.25 * daw_core::mix::db_to_gain(-6.0);
    assert!((l - want).abs() < 1e-4 && (r - want).abs() < 1e-4, "{l} {r}");
    let mut panned = Item::audio("dc.wav", 0.0, 1.0);
    flat(&mut panned, TakeEnv::Pan, -1.0);
    let [l, r] = frame(&one_item(panned), &clip, 0.5);
    assert!(l > 0.1 && r.abs() < 1e-4, "hard left: {l} {r}");
    flat(&mut item, TakeEnv::Mute, 1.0);
    assert_eq!(frame(&one_item(item), &clip, 0.5), [0.0; 2]);
}

#[test]
fn muted_notes_are_kept_but_not_played() {
    let clip = dc(0.0);
    let note = |muted| daw_core::Note { start: 0.0, length: 2.0, pitch: 60, velocity: 110, release_velocity: 0, id: 0, muted, channel: 0 };
    let mut p = one_item(Item::midi(0.0, 1.0, vec![note(true)]));
    p.tracks[0].fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
    let loud = |p: &Project| daw_engine::render(p, RATE, &Default::default(), |_: &Path| Some(clip.clone()), |_| {})[..RATE as usize].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert_eq!(loud(&p), 0.0);
    p.tracks[0].items[0].notes_mut().unwrap()[0].muted = false;
    assert!(loud(&p) > 0.01);
}

#[test]
fn a_looped_item_repeats_its_source_to_its_end() {
    let clip = dc(0.5);
    let mut item = Item::audio("dc.wav", 0.0, 2.0);
    assert_eq!(frame(&one_item(item.clone()), &clip, 1.25), [0.0; 2], "past its source, an item is quiet");
    item.looped = true;
    let [l, _] = frame(&one_item(item), &clip, 1.25);
    assert!((l - 0.25).abs() < 1e-4, "looped, it plays its source again: {l}");
}

/// A two second ramp, its value the seconds into it divided by ten.
fn ramp() -> Arc<Clip> {
    let n = 2 * RATE as usize;
    let v: Vec<f32> = (0..n).map(|k| k as f32 / RATE as f32 / 10.0).collect();
    Arc::new(Clip::from_planes("dc.wav", RATE, [v.clone(), v]))
}

#[test]
fn an_items_start_dragged_back_past_its_source_is_quiet_or_loops_round() {
    let clip = ramp();
    let tempo = daw_core::Tempo::default();
    let mut item = Item::audio("dc.wav", 1.0, 2.0);
    item.trim_start(0.0, &tempo, Some(2.0));
    assert_eq!(frame(&one_item(item.clone()), &clip, 0.5), [0.0; 2], "before its source starts it's quiet");
    let [l, _] = frame(&one_item(item.clone()), &clip, 1.5);
    assert!((l - 0.05).abs() < 1e-3, "its source plays where it did: {l}");
    let mut looped = Item { looped: true, ..Item::audio("dc.wav", 1.0, 2.0) };
    looped.trim_start(0.0, &tempo, Some(2.0));
    assert!((looped.offset - 1.0).abs() < 1e-9);
    let [l, _] = frame(&one_item(looped.clone()), &clip, 0.25);
    assert!((l - 0.125).abs() < 1e-3, "looped, the end of its source plays before it: {l}");
    looped.trim_end(4.5, &tempo);
    let [l, _] = frame(&one_item(looped), &clip, 3.5);
    assert!((l - 0.05).abs() < 1e-3, "and it repeats past its end: {l}");
}

#[test]
fn a_looped_midi_item_sounds_in_every_pass() {
    let clip = dc(0.0);
    let note = daw_core::Note { start: 0.0, length: 0.5, pitch: 60, velocity: 110, release_velocity: 0, id: 0, muted: false, channel: 0 };
    let mut item = Item::midi(0.0, 1.0, vec![note]);
    item.set_looped(true, &daw_core::Tempo::default());
    item.trim_end(3.0, &daw_core::Tempo::default());
    let mut p = one_item(item);
    p.tracks[0].fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
    let out = daw_engine::render(&p, RATE, &Default::default(), |_: &Path| Some(clip.clone()), |_| {});
    let loud = |a: f64, b: f64| out[(a * RATE as f64) as usize * 2..(b * RATE as f64) as usize * 2].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    for pass in 0..3 {
        let at = pass as f64;
        assert!(loud(at, at + 0.2) > 0.01, "pass {pass} plays");
    }
    assert!(loud(2.6, 2.95) < loud(2.0, 2.2) * 0.5, "and stops between passes");
}

#[test]
fn only_the_fixed_lanes_that_play_are_heard() {
    let clip = dc(2.0);
    let mut item = Item::audio("dc.wav", 0.0, 1.0);
    item.lane = 1;
    let mut p = one_item(item);
    p.tracks[0].fixed_lanes = Some(FixedLanes::new(2));
    assert!(frame(&p, &clip, 0.5)[0] > 0.2);
    p.tracks[0].fixed_lanes.as_mut().unwrap().solo(0);
    assert_eq!(frame(&p, &clip, 0.5), [0.0; 2], "its lane doesn't play");
    p.tracks[0].fixed_lanes = None;
    assert!(frame(&p, &clip, 0.5)[0] > 0.2, "without fixed lanes every item plays");
}

#[test]
fn a_pre_fx_vca_follower_is_scaled_by_its_lead() {
    let clip = dc(2.0);
    let mut p = Project { metronome: false, ..Default::default() };
    let mut lead = p.new_track();
    let mut follower = p.new_track();
    let g = GroupId(p.alloc_id().0);
    p.groups.push(Group { id: g, name: "VCA".into(), color: daw_core::Rgb(0), on: true });
    lead.groups.push(Membership { vca: Some(Vca::Lead), ..Membership::new(g) });
    lead.volume_db = -6.0;
    follower.groups.push(Membership { vca: Some(Vca::Follow), vca_pre_fx: true, ..Membership::new(g) });
    follower.items.push(Item::audio("dc.wav", 0.0, 1.0));
    p.tracks.extend([lead, follower]);
    let [l, _] = frame(&p, &clip, 0.5);
    assert!((l - 0.25 * daw_core::mix::db_to_gain(-6.0)).abs() < 1e-4, "{l}");
    p.tracks[0].mute = true;
    assert_eq!(frame(&p, &clip, 0.5), [0.0; 2], "muting the lead mutes it");
}

#[test]
fn a_sub_project_without_its_render_is_rendered_from_its_project() {
    let dir = daw_core::scratch::path("daw-subproject");
    std::fs::create_dir_all(&dir).unwrap();
    let audio: Vec<f32> = std::iter::repeat_n(0.5f32, RATE as usize * 4).collect();
    daw_media::write_wav(&dir.join("tone.wav"), RATE, &audio, daw_media::WavFormat::Float32).unwrap();
    let rpp = "<REAPER_PROJECT 0.1 \"7.0/win64\" 0
  MARKER 1 0.5 =START 0
  MARKER 2 1.5 =END 0
  <TRACK
    <ITEM
      POSITION 0
      LENGTH 2
      <SOURCE WAVE
        FILE \"tone.wav\"
      >
    >
  >
>
";
    std::fs::write(dir.join("sub.rpp"), rpp).unwrap();
    let proxy = dir.join("sub.rpp-PROX");
    assert!(daw_engine::needs_render(&proxy));
    let out = daw_engine::subproject(&proxy, RATE, &Default::default());
    let parent = one_item(Item::audio(&proxy, 0.0, 1.0));
    let clips = daw_engine::clips(&parent, RATE, &Default::default(), |p, e| Err(format!("{}: {e}", p.display())));
    let _ = std::fs::remove_dir_all(&dir);
    let out = out.unwrap();
    assert_eq!(out.len(), RATE as usize * 2, "from =START to =END");
    assert!(out[RATE as usize] > 0.1, "it plays what the sub-project plays");
    assert!(clips.unwrap().contains_key(&proxy), "rendering for playback or export makes it too");
}

/// One looped item as an RPP project saves it, read straight from its text: its place, its
/// active take's offset and rate, and how many beats its MIDI source lasts.
struct Saved {
    track: usize,
    position: f64,
    length: f64,
    offset: f64,
    rate: f64,
    midi: Option<f64>,
}

/// A MIDI event line's tag: `kind` in either case, selected, and any flags after it, as `Em`
/// for a muted event.
fn event(tag: &str, kind: char) -> bool {
    let mut c = tag.chars();
    c.next().is_some_and(|k| k.eq_ignore_ascii_case(&kind)) && c.all(|f| f.is_ascii_lowercase())
}

/// A take of an item as an RPP project saves it: its own lines, its MIDI source's ticks and
/// ticks a beat, and the pool it shares them through.
#[derive(Default)]
struct TakeText {
    keys: Vec<(String, Vec<f64>)>,
    midi: Option<(f64, f64)>,
    pool: Option<String>,
}

type Keys = Vec<(String, Vec<f64>)>;

fn first(keys: &Keys, k: &str, n: usize) -> Option<f64> {
    keys.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.get(n).copied())
}

/// Every looped item in an RPP project's text, with its selected take's offset and source.
fn looped(text: &str) -> Vec<Saved> {
    let mut found = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut item: Option<(Keys, Vec<TakeText>, usize)> = None;
    let mut pools: Vec<(String, f64)> = Vec::new();
    let mut track = 0;
    for line in text.lines().map(str::trim) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let in_source = stack.iter().any(|s| s == "SOURCE");
        if let Some(tag) = line.strip_prefix('<') {
            let name = tag.split_whitespace().next().unwrap_or("").to_string();
            track += usize::from(name == "TRACK");
            if name == "ITEM" {
                item = Some((Vec::new(), vec![TakeText::default()], 0));
            }
            if let Some(take) = item.as_mut().and_then(|(_, takes, _)| takes.last_mut()) {
                if name == "SOURCE" && matches!(words.get(1).copied(), Some("MIDI" | "MIDIPOOL")) && take.midi.is_none() {
                    take.midi = Some((0.0, 960.0));
                }
                if event(&name, 'X')
                    && let Some((ticks, _)) = take.midi.as_mut()
                {
                    *ticks += words.get(1).and_then(|w| w.parse::<f64>().ok()).unwrap_or(0.0);
                }
            }
            stack.push(name);
            continue;
        }
        if line == ">" {
            if stack.pop().as_deref() == Some("ITEM")
                && let Some((keys, takes, sel)) = item.take()
            {
                let mut beats = Vec::new();
                for t in &takes {
                    let mut b = t.midi.map(|(ticks, ppq)| ticks / ppq);
                    if let Some(g) = &t.pool {
                        match b {
                            Some(x) if x > 0.0 => pools.push((g.clone(), x)),
                            _ => b = pools.iter().find(|(id, _)| id == g).map(|p| p.1).or(b),
                        }
                    }
                    beats.push(b);
                }
                let take = &takes[sel];
                if first(&keys, "LOOP", 0) == Some(1.0) {
                    found.push(Saved {
                        track,
                        position: first(&keys, "POSITION", 0).unwrap_or(0.0).max(0.0),
                        length: first(&keys, "LENGTH", 0).unwrap_or(0.0),
                        offset: first(&take.keys, "SOFFS", 0).unwrap_or(0.0),
                        rate: first(&take.keys, "PLAYRATE", 0).unwrap_or(1.0),
                        midi: beats[sel],
                    });
                }
            }
            continue;
        }
        let Some((keys, takes, sel)) = item.as_mut() else { continue };
        let Some(&k) = words.first() else { continue };
        if !in_source {
            if k == "TAKE" && stack.last().is_some_and(|s| s == "ITEM") {
                takes.push(TakeText::default());
                if words.contains(&"SEL") {
                    *sel = takes.len() - 1;
                }
                continue;
            }
            let values: Vec<f64> = words[1..].iter().map_while(|w| w.parse().ok()).collect();
            if keys.iter().all(|(key, _)| key != k) {
                keys.push((k.to_string(), values.clone()));
            }
            let take = takes.last_mut().unwrap();
            if take.keys.iter().all(|(key, _)| key != k) {
                take.keys.push((k.to_string(), values));
            }
            continue;
        }
        let take = takes.last_mut().unwrap();
        let Some((ticks, ppq)) = take.midi.as_mut() else { continue };
        match k {
            "HASDATA" => *ppq = words.get(2).and_then(|w| w.parse().ok()).unwrap_or(960.0),
            "POOLEDEVTS" => take.pool = words.get(1).map(|w| w.to_string()),
            k if event(k, 'E') => *ticks += words.get(1).and_then(|w| w.parse::<f64>().ok()).unwrap_or(0.0),
            _ => {}
        }
    }
    found
}

/// Where an RPP project copied away from its folder had its media: the copy's name and the
/// project it came from, a line each in `origins.txt`.
fn origin(dir: &Path, copy: &Path) -> Option<std::path::PathBuf> {
    let list = std::fs::read_to_string(dir.join("origins.txt")).ok()?;
    let name = copy.file_name()?.to_str()?;
    list.lines().find_map(|l| l.split_once('\t').filter(|(c, _)| *c == name).map(|(_, o)| std::path::PathBuf::from(o)))
}

/// The RPP projects in `DAW_LOOP_PROJECTS` (the first `DAW_LOOP_MAX`, 20 unless set, as
/// rendering is slow) open with each looped item where it was, its offset and its MIDI
/// source's own length as saved, still looped rather than flattened, and playing its source
/// again past each notch. A directory of copies can say where each came from in `origins.txt`,
/// so their media is found.
#[test]
#[ignore = "reads RPP projects from DAW_LOOP_PROJECTS"]
fn real_projects_with_looped_items_open_with_them_repeating() {
    use daw_core::{Instrument, Source};
    let Ok(dir) = std::env::var("DAW_LOOP_PROJECTS") else { return };
    let dir = Path::new(&dir);
    let (mut projects, mut items, mut midi_heard, mut audio_heard, mut repeating) = (0, 0, 0, 0, 0);
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| daw_core::rpp::is_rpp(p)).collect();
    names.sort();
    names.truncate(std::env::var("DAW_LOOP_MAX").ok().and_then(|n| n.parse().ok()).unwrap_or(20));
    for path in names {
        let want = looped(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        if want.is_empty() {
            continue;
        }
        let p = daw_core::rpp::load(&path).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        projects += 1;
        let home = origin(dir, &path).and_then(|o| o.parent().map(Path::to_path_buf));
        let (mut heard_midi, mut heard_audio) = (0, 0);
        for w in &want {
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            let at = format!("{} item at {}", path.display(), w.position);
            let saved_offset = |i: &Item| if i.notes().is_some() { w.offset } else { w.offset / w.rate };
            let here = p.tracks.get(w.track.wrapping_sub(1)).into_iter().flat_map(|t| &t.items).filter(|i| near(i.position, w.position) && near(i.length, w.length));
            let Some(i) = here.min_by(|a, b| (a.offset - saved_offset(a)).abs().total_cmp(&(b.offset - saved_offset(b)).abs())) else { panic!("{at}: comes in on track {}", w.track) };
            items += 1;
            assert!(i.looped, "{at}: still loops");
            if i.click_source().is_some() || i.take().is_none() {
                continue;
            }
            let midi = i.notes().is_some();
            if midi {
                assert!(near(i.offset, w.offset), "{at}: offset {} against {}", i.offset, w.offset);
                let beats = w.midi.unwrap_or(0.0);
                if beats > 0.0 {
                    assert!((i.midi_length().unwrap_or(0.0) - beats).abs() < 1e-6, "{at}: its source lasts {beats} beats, not {:?}", i.midi_length());
                }
            } else if i.section().is_none() && i.audio_path().is_some() && i.warp().is_none() {
                assert!((i.offset - w.offset / w.rate).abs() < 1e-6, "{at}: offset {} against {}", i.offset, w.offset / w.rate);
            }
            let points = i.loop_points(&p.tempo, None);
            if midi && !points.is_empty() {
                repeating += 1;
                let len = i.midi_loop().unwrap();
                let source: Vec<_> = i.notes().unwrap().iter().filter(|n| (0.0..len).contains(&n.start) && !n.muted).collect();
                let clock = i.note_clock(&p.tempo);
                let played = i.played_notes(&p.tempo);
                for &lp in &points {
                    let pass = clock.qn(lp);
                    let here = played.iter().filter(|n| n.start >= pass - 1e-9 && n.start < pass + len - 1e-9 && clock.secs(n.start) < i.end()).count();
                    let whole = clock.secs(pass + len) <= i.end() + 1e-9;
                    assert!(!whole || here == source.len(), "{at}: the pass at {lp} plays {here} of its source's {} notes", source.len());
                }
                let first = source.iter().map(|n| n.start).fold(f64::MAX, f64::min);
                let lp = clock.secs(clock.qn(points[0]) + first);
                if heard_midi < 2 && !source.is_empty() && i.source_tempo().is_none() && lp + 0.1 < i.end() {
                    heard_midi += 1;
                    midi_heard += 1;
                    let mut alone = Project { metronome: false, tempo: p.tempo.clone(), ..Default::default() };
                    let mut t = alone.new_track();
                    t.fx.push(daw_core::FxSlot::instrument(Instrument::Synthesizer(Default::default())));
                    t.items.push(Item { muted: false, midi_channel: daw_core::MidiChannel::ALL, ..i.clone() });
                    alone.tracks.push(t);
                    alone.assign_item_ids();
                    let out = render_range(&alone, RATE, &Default::default(), |_: &Path| None, (lp, (lp + 0.25).min(i.end())), 0.0, |_| {});
                    assert!(out.iter().any(|v| v.abs() > 1e-4), "{at}: its second pass sounds at {lp}");
                }
            }
            let Some(file) = i.audio_path().filter(|_| heard_audio < 2 && (i.rate - 1.0).abs() < 1e-9 && i.warp().is_none() && i.reversed.is_none()) else { continue };
            let file = if file.exists() { file.to_path_buf() } else { home.as_ref().map(|h| h.join(file.strip_prefix(dir).unwrap_or(file))).filter(|f| f.exists()).unwrap_or_else(|| file.to_path_buf()) };
            if !file.exists() || std::fs::metadata(&file).map_or(true, |m| m.len() > 300 << 20) {
                continue;
            }
            let mut copy = Item { muted: false, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, pitch: 0.0, ..i.clone() };
            for t in &mut copy.takes {
                if let Source::Audio { path, .. } = &mut t.source {
                    *path = file.clone();
                }
                (t.volume, t.pan, t.mute, t.pitch) = (None, None, None, None);
                t.fx.clear();
            }
            let key = copy.source_key().unwrap().into_owned();
            let Ok(clip) = daw_media::load(&key, RATE, None) else { continue };
            let clip = Arc::new(clip);
            let points = copy.loop_points(&p.tempo, Some(clip.secs()));
            let Some(&lp) = points.first() else { continue };
            repeating += 1;
            heard_audio += 1;
            audio_heard += 1;
            let span = (lp + 0.01, (lp + 0.2).min(copy.end()));
            if span.1 - span.0 < 0.02 {
                continue;
            }
            let render = |item: Item| {
                let mut alone = Project { metronome: false, tempo: p.tempo.clone(), ..Default::default() };
                let mut t = alone.new_track();
                t.items.push(item);
                alone.tracks.push(t);
                alone.assign_item_ids();
                render_range(&alone, RATE, &Default::default(), |_: &Path| Some(clip.clone()), span, 0.0, |_| {})
            };
            let start = Item { looped: false, offset: 0.0, position: lp, length: copy.end() - lp, ..copy.clone() };
            let (a, b) = (render(copy), render(start));
            let off = |(da, db): (usize, usize)| a[da * 2..].iter().zip(&b[db * 2..]).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
            let worst = [(0, 0), (1, 0), (0, 1)].map(off).into_iter().fold(f32::MAX, f32::min);
            assert!(worst < 1e-3, "{at}: past the notch at {lp} it plays its source from the start again, to a frame, off by {worst}");
        }
    }
    eprintln!("{projects} projects, {items} looped items, {repeating} repeating past their source, {midi_heard} MIDI and {audio_heard} audio heard repeating");
}
