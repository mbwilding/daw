//! Sends, their modes, polarity, mono, automation and MIDI, and outputs straight to the device.

use daw_core::{Builtin, FxSlot, HwOut, Item, Lane, Note, Point, Project, SendMode, SendSignal, Target, TrackId, TrackSend};
use daw_engine::Engine;
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn dc(l: f32, r: f32) -> Arc<Clip> {
    Arc::new(Clip::from_planes("dc.wav", RATE, [vec![l; RATE as usize * 2], vec![r; RATE as usize * 2]]))
}

fn track(p: &mut Project, audio: bool) -> TrackId {
    let mut t = p.new_track();
    if audio {
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
    }
    let id = t.id;
    p.tracks.push(t);
    id
}

/// The frame half a second in.
fn middle(p: &Project, clip: &Arc<Clip>) -> [f32; 2] {
    let out = daw_engine::render(p, RATE, &Default::default(), |_: &Path| Some(clip.clone()), |_| {});
    let k = RATE as usize / 2 * 2;
    [out[k], out[k + 1]]
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

fn send(p: &mut Project, from: TrackId, s: TrackSend) {
    let id = p.alloc_send();
    p.track_mut(from).unwrap().sends.push(TrackSend { id, ..s });
}

#[test]
fn a_flipped_send_cancels_the_track_it_comes_from() {
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    send(&mut p, src, TrackSend::new(bus));
    assert!(near(middle(&p, &clip), [0.5, 0.5]), "the send doubles it");
    p.track_mut(src).unwrap().sends[0].polarity = true;
    assert!(near(middle(&p, &clip), [0.0, 0.0]), "flipped, it cancels it");
}

#[test]
fn a_mono_send_mixes_its_two_sides_before_its_pan_places_it() {
    let clip = dc(0.4, 0.1);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    p.track_mut(src).unwrap().parent_send = false;
    send(&mut p, src, TrackSend { mono: true, ..TrackSend::new(bus) });
    assert!(near(middle(&p, &clip), [0.25, 0.25]), "{:?}", middle(&p, &clip));
    p.track_mut(src).unwrap().sends[0].pan = 1.0;
    let right = middle(&p, &clip);
    assert!(near(right, [0.0, 0.25 * std::f32::consts::SQRT_2]), "{right:?}");
    p.track_mut(src).unwrap().sends[0].mono = false;
    assert!(near(middle(&p, &clip), [0.0, 0.1 * std::f32::consts::SQRT_2]), "a stereo send's pan balances it");
}

#[test]
fn each_send_mode_taps_the_track_at_its_own_place() {
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    let mut quieter = FxSlot::builtin(Builtin::new("Utility").unwrap());
    if let Some(Builtin::Utility(u)) = quieter.builtin.as_mut() {
        u.gain_db = -6.0;
    }
    let t = p.track_mut(src).unwrap();
    t.fx.push(quieter);
    t.volume_db = -12.0;
    t.parent_send = false;
    send(&mut p, src, TrackSend::new(bus));
    let g = daw_core::mix::db_to_gain;
    for (mode, want) in [(SendMode::PreFx, 0.25), (SendMode::PreFader, 0.25 * g(-6.0)), (SendMode::PostFader, 0.25 * g(-18.0))] {
        p.track_mut(src).unwrap().sends[0].mode = mode;
        let got = middle(&p, &clip);
        assert!(near(got, [want; 2]), "{mode:?}: {got:?} against {want}");
    }
}

#[test]
fn a_pre_fx_send_lines_up_with_a_slower_path_through_plugin_latency() {
    let mut l = vec![0.0f32; RATE as usize];
    l[1000] = 0.1;
    let click = Arc::new(Clip::from_planes("dc.wav", RATE, [l.clone(), l]));
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    let t = p.track_mut(src).unwrap();
    t.fx.push(FxSlot::builtin(Builtin::new("Limiter").unwrap()));
    send(&mut p, src, TrackSend { mode: SendMode::PreFx, ..TrackSend::new(bus) });
    let out = daw_engine::render(&p, RATE, &Default::default(), |_: &Path| Some(click.clone()), |_| {});
    let loudest = (0..out.len() / 2).max_by(|&a, &b| out[2 * a].abs().total_cmp(&out[2 * b].abs())).unwrap();
    assert_eq!(loudest, 1000, "the click lands where it is, its latency taken off");
    assert!((out[2 * 1000] - 0.2).abs() < 0.01, "the send before the limiter is held back to meet the track after it: {}", out[2 * 1000]);
}

#[test]
fn latency_keeps_short_envelopes_on_their_source_frames() {
    use daw_core::curve::Shape;
    let clip = dc(0.1, 0.1);
    for mode in [SendMode::PreFx, SendMode::PreFader, SendMode::PostFader] {
        let mut p = Project { metronome: false, ..Default::default() };
        let bus = track(&mut p, false);
        let src = track(&mut p, true);
        let limiter = || FxSlot::builtin(Builtin::new("Limiter").unwrap());
        let t = p.track_mut(src).unwrap();
        t.parent_send = false;
        t.fx.push(limiter());
        send(&mut p, src, TrackSend { mode, ..TrackSend::new(bus) });
        let id = p.track(src).unwrap().sends[0].id;
        let gate = |target, start: usize| {
            let mut l = Lane::new(target);
            for (f, v) in [(0, 0.0), (start, 1.0), (start + 9, 0.0)] {
                l.curve.insert(Point::new(f as f64 / RATE as f64, v).shaped(Shape::Square));
            }
            l
        };
        p.track_mut(src).unwrap().automation = vec![gate(Target::SendMute { send: id }, 4001), gate(Target::Mute, 4101)];
        let t = p.track_mut(bus).unwrap();
        t.fx.push(limiter());
        t.automation.push(gate(Target::Mute, 4201));
        p.master.fx.push(limiter());
        p.master.automation.push(gate(Target::Mute, 4301));
        let out = daw_engine::render(&p, RATE, &Default::default(), |_| Some(clip.clone()), |_| {});
        for f in 3900..4400 {
            let closed = (4001..4010).contains(&f) || (mode == SendMode::PostFader && (4101..4110).contains(&f))
                || (4201..4210).contains(&f) || (4301..4310).contains(&f);
            assert_eq!(out[2*f].abs() < 0.001, closed, "{mode:?} frame {f}: {}", out[2*f]);
        }
    }
}

#[test]
fn short_mutes_and_send_reopens_land_inside_one_block() {
    use daw_core::curve::Shape;
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    p.track_mut(src).unwrap().parent_send = false;
    send(&mut p, src, TrackSend { mute: true, ..TrackSend::new(bus) });
    let id = p.track(src).unwrap().sends[0].id;
    let gate = |target, start, end, rest| {
        let mut l = Lane::new(target);
        l.curve = daw_core::Curve::new([(0.0, rest), (start, 1.0 - rest), (end, rest)].map(|(f, v)|
            Point::new(f / RATE as f64, v).shaped(Shape::Square)).to_vec());
        l
    };
    p.track_mut(src).unwrap().automation = vec![
        gate(Target::SendMute { send: id }, 1100.5, 1140.5, 1.0),
        gate(Target::Mute, 1110.5, 1115.5, 0.0),
    ];
    p.master.automation.push(gate(Target::Mute, 1120.5, 1127.5, 0.0));
    let out = daw_engine::render(&p, RATE, &Default::default(), |_| Some(clip.clone()), |_| {});
    for f in 1080..1160 {
        let open = (1101..1141).contains(&f) && !(1111..1116).contains(&f) && !(1121..1128).contains(&f);
        let v = if open { 0.25 } else { 0.0 };
        assert!(near([out[2*f], out[2*f+1]], [v; 2]), "frame {f}: {}", out[2*f]);
    }
}

#[test]
fn send_automation_moves_its_level_and_mutes_it() {
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    p.track_mut(src).unwrap().parent_send = false;
    send(&mut p, src, TrackSend::new(bus));
    let id = p.track(src).unwrap().sends[0].id;
    let lane = |target, v| Lane { target, curve: daw_core::Curve::new(vec![Point::new(0.0, v), Point::new(1.0, v)]), off: false, items: Vec::new(), trim: false, normalized: false };
    p.track_mut(src).unwrap().automation = vec![lane(Target::SendVolume { send: id }, -6.0)];
    let got = middle(&p, &clip);
    assert!(near(got, [0.25 * daw_core::mix::db_to_gain(-6.0); 2]), "{got:?}");
    p.track_mut(src).unwrap().automation.push(lane(Target::SendMute { send: id }, 1.0));
    assert!(near(middle(&p, &clip), [0.0; 2]), "muted by its lane");
}

#[test]
fn a_midi_send_plays_another_tracks_instrument() {
    let clip = dc(0.0, 0.0);
    let mut p = Project { metronome: false, ..Default::default() };
    let keys = track(&mut p, false);
    p.track_mut(keys).unwrap().items.push(Item::midi(0.0, 1.0, vec![Note { start: 0.0, length: 2.0, pitch: 60, velocity: 110, release_velocity: 0, id: 0, muted: false, channel: 0 }]));
    let synth = track(&mut p, false);
    p.track_mut(synth).unwrap().fx.push(FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
    send(&mut p, keys, TrackSend { signal: SendSignal::Midi, ..TrackSend::new(synth) });
    let loud = |p: &Project| {
        let out = daw_engine::render(p, RATE, &Default::default(), |_: &Path| Some(clip.clone()), |_| {});
        out[..RATE as usize].iter().fold(0.0f32, |m, s| m.max(s.abs()))
    };
    assert!(loud(&p) > 0.01, "the instrument plays the notes sent to it");
    p.track_mut(keys).unwrap().sends[0].signal = SendSignal::Audio;
    assert_eq!(loud(&p), 0.0, "an audio send carries no notes");
    p.track_mut(keys).unwrap().sends[0].signal = SendSignal::Both;
    p.track_mut(keys).unwrap().mute = true;
    assert_eq!(loud(&p), 0.0, "a muted track sends no notes");
}

#[test]
fn outputs_straight_to_the_device_have_their_own_level_pan_and_polarity() {
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let src = track(&mut p, true);
    p.track_mut(src).unwrap().parent_send = true;
    p.track_mut(src).unwrap().output.pairs = vec![HwOut { level_db: -6.0, polarity: true, ..HwOut::new(1) }];
    p.master.outputs = vec![HwOut { pan: 1.0, ..HwOut::new(0) }];
    let (mut engine, mut proc) = Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(clip.clone()));
    engine.play();
    let mut out = vec![0.0f32; 4 * 4_800];
    for _ in 0..3 {
        proc.process(&mut out, 4);
    }
    let f = &out[4 * 4_000..4 * 4_001];
    let g = daw_core::mix::db_to_gain(-6.0);
    assert!(f[0].abs() < 1e-4 && (f[1] - 0.25 * std::f32::consts::SQRT_2).abs() < 1e-4, "the master's output pans right: {f:?}");
    assert!((f[2] + 0.25 * g).abs() < 1e-4 && (f[3] + 0.25 * g).abs() < 1e-4, "the track's output is quieter and flipped: {f:?}");

    p.track_mut(src).unwrap().output.pairs[0].mute = true;
    p.master.outputs[0].level_db = -6.0;
    engine.sync(&p, |_| Some(clip.clone()));
    for _ in 0..2 {
        proc.process(&mut out, 4);
    }
    let f = &out[4 * 4_000..4 * 4_001];
    assert!(f[2].abs() < 1e-6 && (f[1] - 0.25 * g * std::f32::consts::SQRT_2).abs() < 1e-4, "{f:?}");
    p.track_mut(src).unwrap().sends.clear();
    assert_eq!(engine.builds(), 1, "levels, pans, mutes and polarity of outputs take the light path");
}

#[test]
fn moving_a_send_takes_the_light_path_and_a_new_mode_builds_again() {
    let clip = dc(0.25, 0.25);
    let mut p = Project { metronome: false, ..Default::default() };
    let bus = track(&mut p, false);
    let src = track(&mut p, true);
    p.track_mut(src).unwrap().parent_send = false;
    send(&mut p, src, TrackSend::new(bus));
    let (mut engine, mut proc) = Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(clip.clone()));
    engine.play();
    let mut out = vec![0.0f32; 2 * 4_800];
    let mut level = |engine: &mut Engine, p: &Project| {
        engine.sync(p, |_| Some(clip.clone()));
        proc.process(&mut out, 2);
        out[2 * 4_000]
    };
    assert!((level(&mut engine, &p) - 0.25).abs() < 1e-4);
    let s = &mut p.track_mut(src).unwrap().sends[0];
    s.level_db = -6.0;
    s.polarity = true;
    let got = level(&mut engine, &p);
    assert!((got + 0.25 * daw_core::mix::db_to_gain(-6.0)).abs() < 1e-3, "{got}");
    assert_eq!(engine.builds(), 1);
    p.track_mut(src).unwrap().sends[0].mode = SendMode::PreFx;
    level(&mut engine, &p);
    assert_eq!(engine.builds(), 2);
}
