//! Offline renders compared with stored output. Run with `DAW_BLESS=1` to rewrite the goldens
//! after an intended change, then listen to them before committing.

use daw_core::{Item, Project, Tempo};
use daw_media::{Clip, WavFormat, decode, write_wav};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const RATE: u32 = 8_000;

fn tone(name: &str, secs: f64, freq: f64, amp: f32) -> Arc<Clip> {
    let frames = (secs * RATE as f64) as usize;
    let l: Vec<f32> = (0..frames).map(|i| (i as f64 * std::f64::consts::TAU * freq / RATE as f64).sin() as f32 * amp).collect();
    let r = l.iter().map(|s| s * 0.5).collect();
    Arc::new(Clip::from_planes(name, RATE, [l, r]))
}

fn track(p: &mut Project, items: Vec<Item>) -> daw_core::TrackId {
    let mut t = p.new_track();
    t.items = items;
    let id = t.id;
    p.tracks.push(t);
    id
}

fn check(name: &str, project: &Project, clips: &[Arc<Clip>]) {
    let by_path: HashMap<PathBuf, Arc<Clip>> = clips.iter().map(|c| (c.path.clone(), c.clone())).collect();
    let out = daw_engine::render(project, RATE, &Default::default(), |p| by_path.get(p).cloned(), |_| {});
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("{name}.wav"));
    if std::env::var_os("DAW_BLESS").is_some() {
        write_wav(&file, RATE, &out, WavFormat::Float32).unwrap();
        return;
    }
    let golden = decode(&file, RATE).unwrap_or_else(|e| panic!("{name}: no golden at {} ({e}); run with DAW_BLESS=1", file.display()));
    assert_eq!(golden.frames() * 2, out.len(), "{name}: length changed");
    for (i, frame) in out.as_chunks::<2>().0.iter().enumerate() {
        let want = golden.frame(i).unwrap();
        for c in 0..2 {
            assert!((frame[c] - want[c]).abs() < 1e-5, "{name}: frame {i} channel {c} is {} but the golden has {}", frame[c], want[c]);
        }
    }
}

#[test]
fn fades_gain_and_pan() {
    // These reference WAVs were authored with the original compensated pan law.
    let mut p = Project { pan_law: daw_core::strip::PanLaw::Minus3Compensated, ..Project::default() };
    let mut item = Item::audio("a", 0.25, 1.5);
    item.fade_in = 0.4;
    item.fade_out = 0.6;
    item.gain_db = -3.0;
    let id = track(&mut p, vec![item]);
    let t = p.track_mut(id).unwrap();
    t.volume_db = -2.0;
    t.pan = 0.5;
    check("fades", &p, &[tone("a", 2.0, 220.0, 0.8)]);
}

#[test]
fn overlapping_items_crossfade() {
    let mut p = Project::default();
    track(&mut p, vec![Item::audio("low", 0.0, 1.5), Item::audio("high", 1.0, 1.0)]);
    check("crossfade", &p, &[tone("low", 2.0, 110.0, 0.7), tone("high", 2.0, 440.0, 0.7)]);
}

#[test]
fn folders_mutes_and_master() {
    let mut p = Project { pan_law: daw_core::strip::PanLaw::Minus3Compensated, ..Project::default() };
    p.master.volume_db = -1.5;
    let folder = track(&mut p, vec![]);
    let a = track(&mut p, vec![Item::audio("a", 0.0, 1.0)]);
    let b = track(&mut p, vec![Item::audio("b", 0.0, 1.0)]);
    let c = track(&mut p, vec![Item::audio("c", 0.5, 1.0)]);
    p.track_mut(folder).unwrap().volume_db = -6.0;
    p.track_mut(a).unwrap().parent = Some(folder);
    p.track_mut(b).unwrap().parent = Some(folder);
    p.track_mut(b).unwrap().mute = true;
    p.track_mut(c).unwrap().pan = -1.0;
    check("folders", &p, &[tone("a", 1.0, 330.0, 0.6), tone("b", 1.0, 550.0, 0.6), tone("c", 1.0, 165.0, 0.6)]);
}

#[test]
fn offsets_and_tempo() {
    let mut p = Project { tempo: Tempo { bpm: 90.0, ..Tempo::default() }, ..Default::default() };
    let mut item = Item::audio("a", 0.5, 0.75);
    item.offset = 0.6;
    let mut muted = Item::audio("a", 1.5, 0.5);
    muted.muted = true;
    track(&mut p, vec![item, muted]);
    check("offset", &p, &[tone("a", 1.5, 260.0, 0.9)]);
}

#[test]
fn sends_reach_their_bus_before_or_after_the_fader() {
    let clips: HashMap<PathBuf, Arc<Clip>> = [tone("a", 1.0, 220.0, 0.5)].into_iter().map(|c| (c.path.clone(), c)).collect();
    let render = |p: &Project| daw_engine::render(p, RATE, &Default::default(), |q| clips.get(q).cloned(), |_| {});
    let mut dry = Project::default();
    track(&mut dry, vec![Item::audio("a", 0.0, 1.0)]);
    let want = render(&dry);
    let mut p = Project::default();
    let bus = track(&mut p, vec![]);
    let src = track(&mut p, vec![Item::audio("a", 0.0, 1.0)]);
    let t = p.track_mut(src).unwrap();
    t.volume_db = daw_core::mix::MIN_DB;
    t.sends.push(daw_core::TrackSend { mode: daw_core::SendMode::PreFader, ..daw_core::TrackSend::new(bus) });
    let pre = render(&p);
    assert_eq!(pre.len(), want.len());
    assert!(pre.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-5), "a pre-fader send ignores the fader");
    p.track_mut(src).unwrap().sends[0].mode = daw_core::SendMode::PostFader;
    assert!(render(&p).iter().all(|s| s.abs() < 1e-6), "a post-fader send follows it");
    p.track_mut(src).unwrap().volume_db = 0.0;
    p.track_mut(bus).unwrap().mute = true;
    assert!(render(&p).iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-5), "a muted bus drops the send, not the track");
}

#[test]
fn plugin_latency_is_compensated_across_tracks() {
    let mut l = vec![0.0f32; RATE as usize];
    l[1000] = 0.1;
    let click = Arc::new(Clip::from_planes("click", RATE, [l.clone(), l]));
    let clips: HashMap<PathBuf, Arc<Clip>> = [(click.path.clone(), click)].into_iter().collect();
    let mut p = Project::default();
    let slow = track(&mut p, vec![Item::audio("click", 0.0, 1.0)]);
    track(&mut p, vec![Item::audio("click", 0.0, 1.0)]);
    p.track_mut(slow).unwrap().fx.push(daw_core::FxSlot::builtin(daw_core::Builtin::new("Limiter").unwrap()));
    let out = daw_engine::render(&p, RATE, &Default::default(), |q| clips.get(q).cloned(), |_| {});
    let heard: Vec<usize> = out.as_chunks::<2>().0.iter().enumerate().filter(|(_, f)| f[0].abs() > 1e-4).map(|(i, _)| i).collect();
    assert_eq!(heard, vec![1000], "both tracks land together where the item says");
}

#[test]
fn parallel_limiter_and_two_folder_levels_align_with_the_dry_track() {
    let mut samples = vec![0.0; RATE as usize];
    samples[1000] = 0.1;
    let click = Arc::new(Clip::from_planes("click", RATE, [samples.clone(), samples]));
    let mut p = Project::default();
    let root = track(&mut p, Vec::new());
    let inner = track(&mut p, Vec::new());
    let nested = track(&mut p, vec![Item::audio("click", 0.0, 1.0)]);
    track(&mut p, vec![Item::audio("click", 0.0, 1.0)]);
    let fx = |name| daw_core::FxSlot::builtin(daw_core::Builtin::new(name).unwrap());
    p.track_mut(root).unwrap().fx.push(fx("Limiter"));
    let folder = p.track_mut(inner).unwrap();
    folder.parent = Some(root);
    folder.fx.push(fx("Limiter"));
    let child = p.track_mut(nested).unwrap();
    child.parent = Some(inner);
    child.fx.push(fx("Utility"));
    daw_core::FxSlot::number(&mut child.fx);
    daw_core::flow::beside(&mut child.fx, 0, fx("Limiter"));
    let out = daw_engine::render(&p, RATE, &Default::default(), |_| Some(click.clone()), |_| {});
    let hits: Vec<_> = out.as_chunks::<2>().0.iter().enumerate().filter(|(_, f)| f[0].abs() > 1e-4).map(|(i, _)| i).collect();
    assert_eq!(hits, [1000]);
    assert!((out[2000] - 0.3).abs() < 1e-4, "three aligned paths: {}", out[2000]);
}

#[test]
fn a_range_matches_the_same_stretch_of_the_whole() {
    let clips: HashMap<PathBuf, Arc<Clip>> = [tone("a", 2.0, 220.0, 0.5)].into_iter().map(|c| (c.path.clone(), c)).collect();
    let mut p = Project::default();
    track(&mut p, vec![Item::audio("a", 0.0, 2.0)]);
    let whole = daw_engine::render(&p, RATE, &Default::default(), |q| clips.get(q).cloned(), |_| {});
    let part = daw_engine::render_range(&p, RATE, &Default::default(), |q| clips.get(q).cloned(), (0.5, 1.0), 0.0, |_| {});
    assert_eq!(part.len(), RATE as usize / 2 * 2);
    let skip = RATE as usize / 50;
    let from = RATE as usize / 2;
    for i in skip..part.len() / 2 {
        assert!((part[i * 2] - whole[(from + i) * 2]).abs() < 1e-5, "frame {i}");
    }
}
