//! What REAPER projects bring that plays: take envelopes, looped items, fixed lanes, pre-FX
//! VCA followers and sub-projects.

use daw_core::group::{Group, GroupId, Membership, Vca};
use daw_core::project::FixedLanes;
use daw_core::{Curve, Item, Point, Project, TakeEnv};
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
    let note = |muted| daw_core::Note { start: 0.0, length: 2.0, pitch: 60, velocity: 110, id: 0, muted, channel: 0 };
    let mut p = one_item(Item::midi(0.0, 1.0, vec![note(true)]));
    p.tracks[0].fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesiser(Default::default())));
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
    let dir = std::env::temp_dir().join(format!("daw-subproject-{}", std::process::id()));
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
