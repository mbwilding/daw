//! How a strip's gain stage sounds: polarity, pan modes, width, the parent send, the master's
//! mute, mono and automation, and what the meters read.

use crate::tests::run;
use crate::{Engine, Processor};
use daw_core::strip::{MonoMode, PanLaw, PanMode};
use daw_core::{Item, Lane, Point, Project, Target, TrackSend};
use daw_media::Clip;
use std::sync::Arc;

/// A project of one track playing a clip that's 0.5 on the left and 0.1 on the right.
fn lopsided() -> (Project, Arc<Clip>) {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    t.items.push(Item::audio("dc.wav", 0.0, 10.0));
    p.tracks.push(t);
    (p, Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 480_000], vec![0.1; 480_000]])))
}

fn frame(proc: &mut Processor) -> [f32; 2] {
    let out = run(proc, 4_800);
    [out[9_000], out[9_001]]
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

fn lane(target: Target, v: f64) -> Lane {
    Lane { target, curve: daw_core::Curve::new(vec![Point::new(0.0, v)]), off: false, items: Vec::new(), trim: false, normalized: false }
}

#[test]
fn polarity_width_and_dual_pan_reach_the_running_graph_without_building_it() {
    let (mut p, dc) = lopsided();
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    assert!(near(frame(&mut proc), [0.5, 0.1]));
    let mut sync = |p: &Project, proc: &mut Processor| {
        engine.sync(p, |_| Some(dc.clone()));
        frame(proc)
    };
    p.tracks[0].polarity = true;
    assert!(near(sync(&p, &mut proc), [-0.5, -0.1]), "flipped");
    p.tracks[0].polarity = false;
    p.tracks[0].pan_mode = PanMode::Stereo;
    p.tracks[0].width = 0.0;
    assert!(near(sync(&p, &mut proc), [0.3, 0.3]), "no width is mono");
    p.tracks[0].width = -1.0;
    assert!(near(sync(&p, &mut proc), [0.1, 0.5]), "negative width swaps");
    p.tracks[0].pan_mode = PanMode::Dual;
    p.tracks[0].dual_pan = [1.0, -1.0];
    p.tracks[0].pan_law = Some(PanLaw::Minus6);
    assert!(near(sync(&p, &mut proc), [0.1, 0.5]), "each side panned across");
    p.tracks[0].pan_mode = PanMode::Balance;
    p.tracks[0].pan_law = None;
    p.pan_law = PanLaw::Minus6;
    assert!(near(sync(&p, &mut proc), [0.25, 0.05]), "the project's law, 6 dB down at the center");
    drop(sync);
    assert_eq!(engine.builds(), 1, "all on the light path");
}

#[test]
fn width_automation_narrows_the_track() {
    let (mut p, dc) = lopsided();
    p.tracks[0].pan_mode = PanMode::Stereo;
    p.tracks[0].automation.push(lane(Target::Width, 0.0));
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    assert!(near(frame(&mut proc), [0.3, 0.3]));
}

#[test]
fn post_fader_sends_hear_the_polarity_flip_and_pre_fader_ones_dont() {
    let (mut p, dc) = lopsided();
    let bus = p.new_track();
    let bus_id = bus.id;
    p.tracks.push(bus);
    p.tracks[0].polarity = true;
    p.tracks[0].parent_send = false;
    p.tracks[0].sends.push(TrackSend::new(bus_id));
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    assert!(near(frame(&mut proc), [-0.5, -0.1]), "only the bus plays, flipped");
    p.tracks[0].sends[0].mode = daw_core::SendMode::PreFader;
    engine.sync(&p, |_| Some(dc.clone()));
    assert!(near(frame(&mut proc), [0.5, 0.1]), "a pre-fader send taps before the flip");
}

#[test]
fn a_track_without_its_parent_send_skips_its_folder() {
    let (mut p, dc) = lopsided();
    let folder = p.new_track();
    p.tracks[0].parent = Some(folder.id);
    p.tracks.push(folder);
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    assert!(near(frame(&mut proc), [0.5, 0.1]));
    p.tracks[0].parent_send = false;
    engine.sync(&p, |_| Some(dc.clone()));
    assert_eq!(frame(&mut proc), [0.0, 0.0]);
}

#[test]
fn the_master_mutes_folds_to_mono_flips_and_follows_its_automation() {
    let (mut p, dc) = lopsided();
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    let mut sync = |p: &Project, proc: &mut Processor| {
        engine.sync(p, |_| Some(dc.clone()));
        frame(proc)
    };
    p.master.mono = MonoMode::Left;
    assert!(near(sync(&p, &mut proc), [0.5, 0.5]));
    p.master.mono = MonoMode::Mono;
    assert!(near(sync(&p, &mut proc), [0.3, 0.3]));
    p.master.polarity = true;
    assert!(near(sync(&p, &mut proc), [-0.3, -0.3]));
    p.master.mute = true;
    assert_eq!(sync(&p, &mut proc), [0.0, 0.0]);
    p.master = Default::default();
    p.master.automation.push(lane(Target::Volume, -6.0));
    let g = daw_core::mix::db_to_gain(-6.0);
    assert!(near(sync(&p, &mut proc), [0.5 * g, 0.1 * g]));
    p.master.automation.push(lane(Target::Pan, 1.0));
    assert!(near(sync(&p, &mut proc), [0.0, 0.1 * g * std::f32::consts::SQRT_2]), "panned hard right by its lane, the center at unity");
    p.master.automation[1].off = true;
    assert!(near(sync(&p, &mut proc), [0.5 * g, 0.1 * g]), "a lane turned off is ignored");
    p.master.automation.push(lane(Target::Mute, 1.0));
    assert_eq!(sync(&p, &mut proc), [0.0, 0.0]);
}

#[test]
fn meters_read_before_the_fader_and_as_rms() {
    let (mut p, dc) = lopsided();
    p.tracks[0].volume_db = daw_core::mix::MIN_DB;
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    run(&mut proc, 4_800);
    engine.feed();
    run(&mut proc, 4_800);
    let feed = engine.feed().clone();
    assert_eq!(feed.tracks[0], [0.0, 0.0], "nothing after the fader");
    assert!(near(feed.pre[0], [0.5, 0.1]), "{:?}", feed.pre[0]);
    let rms = feed.mean_square(0, true).map(f32::sqrt);
    assert!(near(rms, [0.5, 0.1]), "a steady level's RMS is the level: {rms:?}");
    assert_eq!(feed.mean_square(0, false), [0.0, 0.0]);
}

#[test]
fn a_chain_drawn_as_a_graph_plays_its_paths_side_by_side() {
    use daw_core::flow::{From, branch, connect};
    let utility = |db: f32| {
        let mut b = daw_core::fx::Builtin::new("Utility").unwrap();
        b.set(0, db);
        daw_core::FxSlot::builtin(b)
    };
    let (mut p, dc) = lopsided();
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    let dry = frame(&mut proc);
    let mut sync = |p: &Project, proc: &mut Processor| {
        engine.sync(p, |_| Some(dc.clone()));
        frame(proc)
    };
    p.tracks[0].fx = vec![utility(-6.0206)];
    assert!(near(sync(&p, &mut proc), dry.map(|v| v * 0.5)), "a line");
    branch(&mut p.tracks[0].fx, From::Input, utility(0.0));
    assert!(near(sync(&p, &mut proc), dry.map(|v| v * 1.5)), "two paths add at the output");
    p.tracks[0].fx.push(utility(0.0));
    let last = p.tracks[0].fx.len() - 1;
    assert!(connect(&mut p.tracks[0].fx, From::Slot(0), last));
    assert!(near(sync(&p, &mut proc), dry.map(|v| v * 1.5)), "and merge into a slot after them");
    p.tracks[0].fx[0].bypass = true;
    assert!(near(sync(&p, &mut proc), dry.map(|v| v * 2.0)), "a bypassed block passes its sound on");
}

#[test]
fn an_amp_plays_each_side_through_its_capture_with_no_latency() {
    let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../daw-dsp/tests/nam/models/lstm.nam");
    let (mut p, dc) = lopsided();
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    let mut sync = |p: &Project, proc: &mut Processor| {
        engine.sync(p, |_| Some(dc.clone()));
        engine.play();
        frame(proc)
    };
    p.tracks[0].fx = vec![daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Amp").unwrap())];
    let bare = sync(&p, &mut proc);
    assert!(near(bare, [0.5, 0.1]), "with no capture each side passes through: {bare:?}");
    p.tracks[0].fx[0].model = Some(model.clone());
    let played = sync(&p, &mut proc);
    assert!(!near(played, bare) && played.iter().all(|v| v.is_finite()), "the capture shapes the sound: {played:?}");
    assert!((played[0] - played[1]).abs() > 1e-6, "sides that differ play through captures of their own");
}

#[test]
fn a_cable_level_reaches_the_running_graph_without_building_it() {
    use daw_core::flow::{From, branch, set_gain};
    let utility = || daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Utility").unwrap());
    let (mut p, dc) = lopsided();
    p.tracks[0].fx = vec![utility()];
    branch(&mut p.tracks[0].fx, From::Input, utility());
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    engine.sync(&p, |_| Some(dc.clone()));
    engine.play();
    let both = frame(&mut proc);
    let builds = engine.builds();
    set_gain(&mut p.tracks[0].fx, From::Input, 1, -6.0206);
    engine.sync(&p, |_| Some(dc.clone()));
    let quieter = frame(&mut proc);
    assert_eq!(engine.builds(), builds, "a level is part of the mix");
    assert!(near(quieter, both.map(|v| v * 0.75)), "{both:?} then {quieter:?}");
    p.tracks[0].fx[0].out_gain_db = -6.0206;
    engine.sync(&p, |_| Some(dc.clone()));
    assert!(near(frame(&mut proc), both.map(|v| v * 0.5)), "each parallel lane is now at half level");
    p.tracks[0].fx[0].out_gain_db = 0.0;
    engine.sync(&p, |_| Some(dc.clone()));
    assert!(near(frame(&mut proc), quieter), "restoring the output level leaves the other lane alone");
    assert_eq!(engine.builds(), builds, "output gains update in the running mix");
}

#[test]
fn an_output_level_can_be_added_to_a_plain_chain_and_reset() {
    let (mut p, dc) = lopsided();
    p.master.fx = vec![daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Utility").unwrap())];
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    for (db, level) in [(0.0, 1.0), (-6.0206, 0.5), (0.0, 1.0)] {
        p.master.fx[0].out_gain_db = db;
        engine.sync(&p, |_| Some(dc.clone()));
        engine.play();
        assert!(near(frame(&mut proc), [0.5 * level, 0.1 * level]), "at {db} dB");
    }
}

#[test]
fn pin_connectors_and_channel_maps_route_channels_in_the_running_graph() {
    use daw_core::chans::{ChanMap, Pins};
    use daw_core::flow::{From, branch, set_chans};
    let utility = |db: f32| {
        let mut b = daw_core::fx::Builtin::new("Utility").unwrap();
        b.set(0, db);
        daw_core::FxSlot::builtin(b)
    };
    let map = |routes: &[(usize, usize)]| {
        let mut m = ChanMap::default();
        for &(i, c) in routes {
            m.set(i, c, true);
        }
        m
    };
    let (mut p, dc) = lopsided();
    let (mut engine, mut proc) = Engine::offline(&p, 48_000);
    let mut sync = |p: &Project, proc: &mut Processor| {
        engine.sync(p, |_| Some(dc.clone()));
        engine.play();
        frame(proc)
    };
    let mut swapped = utility(0.0);
    swapped.pins = Some(Pins { ins: map(&[(0, 1), (1, 0)]), outs: ChanMap::straight(2) });
    p.tracks[0].fx = vec![swapped];
    assert!(near(sync(&p, &mut proc), [0.1, 0.5]), "the pins hear the sides crossed");
    let mut left = utility(-6.0206);
    left.pins = Some(Pins { ins: ChanMap::straight(2), outs: map(&[(0, 0)]) });
    p.tracks[0].fx = vec![left];
    assert!(near(sync(&p, &mut proc), [0.25, 0.1]), "only the left pin plays back; the right passes by");
    p.tracks[0].fx = vec![utility(0.0)];
    p.tracks[0].fx[0].out_chans = Some(map(&[(0, 0), (0, 1)]));
    assert!(near(sync(&p, &mut proc), [0.6, 0.0]), "both sides into the left of the output");
    p.tracks[0].fx = vec![utility(0.0)];
    branch(&mut p.tracks[0].fx, From::Input, utility(-6.0206));
    set_chans(&mut p.tracks[0].fx, From::Input, 1, Some(map(&[(1, 0)])));
    assert!(near(sync(&p, &mut proc), [0.5, 0.35]), "a path hearing only the left, on its right");
}
