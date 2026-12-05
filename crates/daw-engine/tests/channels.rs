//! Track channel counts, and the pairs sends, the parent send and outputs take and land on.

use daw_core::{Builtin, Chans, FxSlot, HwOut, Item, Project, TrackId, TrackSend};
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

const RATE: u32 = 48_000;

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn sine(name: &str, freq: f32, amp: f32) -> Arc<Clip> {
    let wave: Vec<f32> = (0..RATE as usize * 2).map(|i| amp * (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin()).collect();
    Arc::new(Clip::from_planes(name, RATE, [wave.clone(), wave]))
}

fn track(p: &mut Project, clip: Option<&str>) -> TrackId {
    let mut t = p.new_track();
    if let Some(c) = clip {
        t.items.push(Item::audio(c, 0.0, 1.5));
    }
    let id = t.id;
    p.tracks.push(t);
    id
}

fn send(p: &mut Project, from: TrackId, s: TrackSend) {
    let id = p.alloc_send();
    p.track_mut(from).unwrap().sends.push(TrackSend { id, ..s });
}

/// The master's left channel, rendered with a tone and a key.
fn render(p: &Project) -> Vec<f32> {
    let (tone, key) = (sine("tone.wav", 220.0, 0.3), sine("key.wav", 60.0, 0.9));
    daw_engine::render(p, RATE, &Default::default(), |path: &Path| Some(if path == Path::new("key.wav") { key.clone() } else { tone.clone() }), |_| {}).iter().step_by(2).copied().collect()
}

fn rms(x: &[f32], from: f64, to: f64) -> f32 {
    let w = &x[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
    (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt()
}

/// A bass with a compressor keyed from its own channels 3/4, and a kick sending only there.
fn side_chain() -> (Project, TrackId, TrackId) {
    let mut p = Project { metronome: false, ..Default::default() };
    let bass = track(&mut p, Some("tone.wav"));
    let kick = track(&mut p, Some("key.wav"));
    let mut comp = Builtin::new("Compressor").unwrap();
    if let Builtin::Compressor(c) = &mut comp {
        (c.threshold_db, c.ratio, c.attack_ms, c.release_ms) = (-40.0, 20.0, 1.0, 50.0);
    }
    let t = p.track_mut(bass).unwrap();
    t.channels = 4;
    t.fx.push(FxSlot { key_pair: 1, ..FxSlot::builtin(comp) });
    p.track_mut(kick).unwrap().parent_send = false;
    send(&mut p, kick, TrackSend { chans: Chans { from: 0, to: 1 }, ..TrackSend::new(bass) });
    (p, bass, kick)
}

#[test]
fn a_send_into_channels_3_4_keys_the_compressor_that_listens_there() {
    let (mut p, _, kick) = side_chain();
    let ducked = rms(&render(&p), 0.5, 1.0);
    p.track_mut(kick).unwrap().sends[0].mute = true;
    let open = rms(&render(&p), 0.5, 1.0);
    let alone = 0.3 / std::f32::consts::SQRT_2;
    assert!((open - alone).abs() < 0.02, "with the key quiet the bass plays through: {open}");
    assert!(ducked < open * 0.3, "the kick on 3/4 ducks the bass: {ducked} against {open}");
}

#[test]
fn channels_3_4_stay_out_of_the_parent_unless_it_takes_them() {
    let (mut p, bass, _) = side_chain();
    let t = p.track_mut(bass).unwrap();
    t.items.clear();
    t.fx.clear();
    assert!(rms(&render(&p), 0.5, 1.0) < 1e-6, "the parent send takes 1/2, so the key on 3/4 isn't heard");
    p.track_mut(bass).unwrap().parent_chans = Chans { from: 1, to: 0 };
    let heard = rms(&render(&p), 0.5, 1.0);
    assert!((heard - 0.9 / std::f32::consts::SQRT_2).abs() < 0.02, "taking 3/4 into the master's 1/2 plays the kick: {heard}");
    p.track_mut(bass).unwrap().volume_db = -6.0;
    let faded = rms(&render(&p), 0.5, 1.0);
    assert!((faded / heard - daw_core::mix::db_to_gain(-6.0)).abs() < 0.01, "the fader moves every pair: {faded}");
}

#[test]
fn a_route_to_a_pair_the_target_lacks_is_quiet() {
    let (mut p, bass, _) = side_chain();
    let t = p.track_mut(bass).unwrap();
    (t.channels, t.parent_chans) = (2, Chans { from: 1, to: 0 });
    t.items.clear();
    assert!(rms(&render(&p), 0.5, 1.0) < 1e-6, "with two channels there's no 3/4 to send to or play from");
}

#[test]
fn a_folder_takes_a_child_on_its_own_pair_and_plays_it_from_there() {
    let mut p = Project { metronome: false, ..Default::default() };
    let folder = track(&mut p, None);
    let child = track(&mut p, Some("tone.wav"));
    let c = p.track_mut(child).unwrap();
    c.parent = Some(folder);
    c.parent_chans = Chans { from: 0, to: 2 };
    p.track_mut(folder).unwrap().channels = 6;
    assert!(rms(&render(&p), 0.5, 1.0) < 1e-6, "the child lands on the folder's 5/6, which it doesn't play");
    p.track_mut(folder).unwrap().parent_chans = Chans { from: 2, to: 0 };
    let heard = rms(&render(&p), 0.5, 1.0);
    assert!((heard - 0.3 / std::f32::consts::SQRT_2).abs() < 0.02, "played from 5/6: {heard}");
}

#[test]
fn a_hardware_output_plays_the_pair_it_takes() {
    let (mut p, bass, _) = side_chain();
    let t = p.track_mut(bass).unwrap();
    t.items.clear();
    t.fx.clear();
    t.parent_send = false;
    t.output.pairs = vec![HwOut { from: 1, ..HwOut::new(1) }];
    let key = sine("key.wav", 60.0, 0.9);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(key.clone()));
    engine.play();
    let mut out = vec![0.0f32; 4 * 4_800];
    let mut engine_out = Vec::new();
    for _ in 0..5 {
        proc.process(&mut out, 4);
        engine_out.extend(out.as_chunks::<4>().0.iter().map(|f| [f[0], f[2]]));
    }
    let (main, second): (Vec<f32>, Vec<f32>) = engine_out[4_800..].iter().map(|f| (f[0], f[1])).unzip();
    let level = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
    assert!(level(&main) < 1e-6);
    assert!((level(&second) - 0.9 / std::f32::consts::SQRT_2).abs() < 0.02, "outputs 3/4 play the track's 3/4: {}", level(&second));
}

#[test]
fn routing_between_pairs_never_allocates_on_the_audio_thread() {
    let (mut p, bass, kick) = side_chain();
    let k = p.track_mut(kick).unwrap();
    k.channels = 4;
    k.parent_chans = Chans { from: 1, to: 0 };
    k.output.pairs = vec![HwOut { from: 1, ..HwOut::new(1) }];
    let mut keyed = FxSlot::builtin(Builtin::new("Compressor").unwrap());
    (keyed.sidechain, keyed.key_pair) = (Some(bass), 1);
    let mut p2 = p.clone();
    p2.tracks.swap(0, 1);
    p2.track_mut(kick).unwrap().sends.clear();
    p2.track_mut(kick).unwrap().fx.push(keyed);
    for p in [p, p2] {
        let (tone, key) = (sine("tone.wav", 220.0, 0.3), sine("key.wav", 60.0, 0.9));
        let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
        engine.sync(&p, |path: &Path| Some(if path == Path::new("key.wav") { key.clone() } else { tone.clone() }));
        engine.play();
        let mut out = vec![0.0f32; 4 * 512];
        for _ in 0..8 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 4));
        }
        assert!(out.iter().any(|s| s.abs() > 1e-3));
    }
}
