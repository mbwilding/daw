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

/// Three top level tracks landing on a six channel master's pairs, each a tone of its own
/// level.
fn surround() -> Project {
    let mut p = Project { metronome: false, ..Default::default() };
    p.master.channels = 6;
    for (k, db) in [0.0, -6.0, -12.0].into_iter().enumerate() {
        let t = track(&mut p, Some("tone.wav"));
        let t = p.track_mut(t).unwrap();
        (t.volume_db, t.parent_chans) = (db, Chans { from: 0, to: k as u8 });
    }
    p
}

fn levels(audio: &[f32], channels: usize) -> Vec<f32> {
    let frames = audio.len() / channels;
    let (a, b) = (frames / 3, frames * 2 / 3);
    (0..channels).map(|c| (audio[a * channels..b * channels].iter().skip(c).step_by(channels).map(|s| s * s).sum::<f32>() / (b - a) as f32).sqrt()).collect()
}

#[test]
fn tracks_land_on_the_master_pair_they_ask_for_and_a_wide_render_keeps_each() {
    let p = surround();
    let tone = sine("tone.wav", 220.0, 0.3);
    let wide = daw_engine::render_master(&p, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {});
    assert_eq!(wide.len(), 6 * RATE as usize, "six channels for a second");
    let got = levels(&wide, 6);
    let alone = 0.3 / std::f32::consts::SQRT_2;
    for (pair, db) in [0.0f32, -6.0, -12.0].into_iter().enumerate() {
        let want = alone * 10f32.powf(db / 20.0);
        assert!((got[2 * pair] - want).abs() < 0.01 && (got[2 * pair + 1] - want).abs() < 0.01, "pair {pair}: {got:?}");
    }
    let stereo = daw_engine::render_range(&p, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {});
    let front = levels(&stereo, 2);
    assert!((front[0] - alone).abs() < 0.01, "a stereo render is the master's 1/2: {front:?}");
    let mut narrow = p.clone();
    narrow.master.channels = 2;
    let only = levels(&daw_engine::render_range(&narrow, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {}), 2);
    assert!((only[0] - alone).abs() < 0.01, "with a stereo master, routes to its 3/4 and 5/6 go quiet: {only:?}");
}

#[test]
fn the_master_fader_takes_every_channel_and_its_outputs_pick_pairs() {
    let mut p = surround();
    p.master.volume_db = -6.0;
    let mut gain = Builtin::new("Utility").unwrap();
    if let Builtin::Utility(u) = &mut gain {
        u.gain_db = -6.0;
    }
    p.master.fx.push(FxSlot::builtin(gain));
    p.master.outputs = vec![HwOut::new(0), HwOut { from: 2, ..HwOut::new(1) }, HwOut { from: 1, ..HwOut::new(2) }];
    let tone = sine("tone.wav", 220.0, 0.3);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(tone.clone()));
    engine.play();
    let mut out = vec![0.0f32; 6 * 512];
    let mut all = Vec::new();
    for _ in 0..60 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 6));
        all.extend_from_slice(&out);
    }
    let got = levels(&all, 6);
    let alone = 0.3 / std::f32::consts::SQRT_2;
    let db = |d: f32| alone * 10f32.powf(d / 20.0);
    assert!((got[0] - db(-12.0)).abs() < 0.01, "1/2 through the fader and the Utility: {got:?}");
    assert!((got[2] - db(-24.0)).abs() < 0.01, "outputs 3/4 play the master's 5/6, the built-in Utility running on every pair: {got:?}");
    assert!((got[4] - db(-18.0)).abs() < 0.01, "outputs 5/6 play the master's 3/4: {got:?}");
    let feed = engine.feed();
    assert_eq!(feed.master_channels, 6);
    assert!(feed.master_wide[..6].iter().all(|&m| m > 0.01), "a meter for every channel: {:?}", &feed.master_wide[..6]);
}

#[test]
fn a_six_channel_master_renders_to_a_six_channel_file() {
    let p = surround();
    let tone = sine("tone.wav", 220.0, 0.3);
    let mut audio = daw_engine::render_master(&p, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {});
    let spec = daw_core::render::RenderSpec { rate: Some(44_100), all_channels: true, format: daw_core::render::RenderFormat::Wav24, ..Default::default() };
    assert_eq!(spec.mix_channels(&p), 6);
    let (rate, _) = daw_engine::finish::finish_wide(&mut audio, 6, RATE, &spec, None).unwrap();
    assert_eq!(rate, 44_100);
    assert_eq!(audio.len() % 6, 0);
    assert!((audio.len() / 6).abs_diff(44_100) < 64, "a second at the new rate: {}", audio.len() / 6);
    let got = levels(&audio, 6);
    let alone = 0.3 / std::f32::consts::SQRT_2;
    assert!((got[0] - alone).abs() < 0.01 && (got[4] - alone * 10f32.powf(-12.0 / 20.0)).abs() < 0.01, "each pair keeps its level through the rate change: {got:?}");
    let path = std::env::temp_dir().join(format!("daw-six-{}.wav", std::process::id()));
    daw_media::write_wav_with(&path, rate, &audio, 6, daw_media::WavFormat::Int24, &[], &[]).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 6, "six channels");
    assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 44_100);
    assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 0x3F, "named as 5.1");
}

/// A six channel master whose pairs hear the tone at 0, -6 and -12 dB, through `fx`: each
/// channel's level.
fn wide_through(fx: Builtin) -> Vec<f32> {
    let mut p = surround();
    p.master.fx.push(FxSlot::builtin(fx));
    let tone = sine("tone.wav", 220.0, 0.3);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(tone.clone()));
    engine.play();
    let mut out = vec![0.0f32; 6 * 512];
    for _ in 0..4 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 6));
    }
    levels(&daw_engine::render_master(&p, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {}), 6)
}

#[test]
fn built_ins_run_on_every_pair_of_six_channels_with_their_detectors_linked() {
    let db = |a: f32, b: f32| 20.0 * (a / b).log10();
    let alone = 0.3 / std::f32::consts::SQRT_2;
    let mut gain = Builtin::new("Utility").unwrap();
    if let Builtin::Utility(u) = &mut gain {
        u.gain_db = 6.0;
    }
    let got = wide_through(gain);
    for (c, level) in got.iter().enumerate() {
        let want = alone * 10f32.powf((6.0 - 6.0 * (c / 2) as f32) / 20.0);
        assert!((level - want).abs() < 0.01, "a built-in without a detector runs on each pair: channel {} {got:?}", c + 1);
    }
    let mut limiter = Builtin::new("Limiter").unwrap();
    if let Builtin::Limiter(l) = &mut limiter {
        (l.gain_db, l.ceiling_db) = (12.0, -1.0);
    }
    let got = wide_through(limiter);
    assert!(got[0] < alone * 4.0 * 0.85, "the loud pair is limited: {got:?}");
    for c in 1..6 {
        let want = -6.0 * (c / 2) as f32;
        assert!((db(got[c], got[0]) - want).abs() < 0.5, "every channel moves with the loudest, keeping its place: channel {} {got:?}", c + 1);
    }
    let mut comp = Builtin::new("Compressor").unwrap();
    if let Builtin::Compressor(c) = &mut comp {
        (c.threshold_db, c.ratio, c.attack_ms, c.release_ms, c.knee_db) = (-30.0, 10.0, 1.0, 50.0, 0.0);
    }
    let got = wide_through(comp);
    assert!(got[0] < alone * 0.5, "pair 1/2 is compressed: {got:?}");
    assert!((db(got[4], got[0]) + 12.0).abs() < 0.5, "pair 5/6, below the threshold on its own, takes the same gain as 1/2: {got:?}");
}

#[test]
fn a_hundred_and_twenty_eight_channel_master_takes_routes_to_its_high_pairs() {
    let mut p = Project { metronome: false, ..Default::default() };
    p.master.channels = 128;
    let folder = track(&mut p, None);
    let child = track(&mut p, Some("tone.wav"));
    let sender = track(&mut p, Some("tone.wav"));
    let c = p.track_mut(child).unwrap();
    (c.parent, c.parent_chans) = (Some(folder), Chans { from: 0, to: 20 });
    let mut gain = Builtin::new("Utility").unwrap();
    if let Builtin::Utility(u) = &mut gain {
        u.gain_db = -6.0;
    }
    let f = p.track_mut(folder).unwrap();
    (f.channels, f.parent_chans) = (64, Chans { from: 20, to: 50 });
    f.fx.push(FxSlot::builtin(gain));
    let s = p.track_mut(sender).unwrap();
    (s.parent_send, s.volume_db) = (false, -12.0);
    send(&mut p, sender, TrackSend { chans: Chans { from: 0, to: 31 }, ..TrackSend::new(folder) });
    p.track_mut(folder).unwrap().output.pairs = vec![HwOut { from: 31, ..HwOut::new(1) }];
    let tone = sine("tone.wav", 220.0, 0.3);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(tone.clone()));
    engine.play();
    let mut out = vec![0.0f32; 4 * 512];
    let mut all = Vec::new();
    for _ in 0..40 {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 4));
        all.extend_from_slice(&out);
    }
    let alone = 0.3 / std::f32::consts::SQRT_2;
    let db = |d: f32| alone * 10f32.powf(d / 20.0);
    let outs = levels(&all, 4);
    assert!((outs[2] - db(-18.0)).abs() < 0.01, "outputs 3/4 play the folder's 63/64, the send through the Utility: {outs:?}");
    assert_eq!(engine.feed().master_channels, 128);
    let wide = daw_engine::render_master(&p, RATE, &Default::default(), |_| Some(tone.clone()), (0.0, 1.0), 0.0, |_| {});
    assert_eq!(wide.len(), 128 * RATE as usize, "128 channels for a second");
    let got = levels(&wide, 128);
    assert!((got[100] - db(-6.0)).abs() < 0.01 && (got[101] - db(-6.0)).abs() < 0.01, "the child lands on the folder's 41/42 and the folder plays it to the master's 101/102: {:?}", &got[96..104]);
    assert!(got.iter().enumerate().filter(|&(c, _)| c != 100 && c != 101).all(|(_, &l)| l < 1e-6), "nothing else is heard");
}
