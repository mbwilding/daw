//! Hosted plugins in the engine's chains, using the test gain plugin as CLAP.

use daw_core::{Curve, FxSlot, Item, Lane, PluginFormat, PluginRef, Point, Project, Target};
use daw_engine::daw_host::{self, Catalog, Format};
use daw_engine::{Engine, Processor};
use daw_media::Clip;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The test plugin built and copied in as a CLAP, once for every test in the run.
fn installed() -> PathBuf {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(install).clone()
}

fn install() -> PathBuf {
    let release = !cfg!(debug_assertions);
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let mut cmd = std::process::Command::new(env!("CARGO"));
    cmd.args(["build", "-p", "daw-testplug"]).current_dir(env!("CARGO_MANIFEST_DIR"));
    if release {
        cmd.arg("--release");
    }
    assert!(cmd.status().unwrap().success(), "couldn't build the test plugin");
    let name = if cfg!(windows) { "daw_testplug.dll" } else if cfg!(target_os = "macos") { "libdaw_testplug.dylib" } else { "libdaw_testplug.so" };
    let lib = target.join(if release { "release" } else { "debug" }).join(name);
    let dir = daw_core::scratch::path("daw-engine-plugins");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Test Gain.clap");
    std::fs::copy(lib, &path).unwrap();
    path
}

fn level(p: &mut Processor) -> f32 {
    let mut out = vec![0.0; 1024 * 2];
    assert_no_alloc::assert_no_alloc(|| p.process(&mut out, 2));
    out[1000]
}

#[test]
fn moving_a_hosted_lane_to_output_keeps_its_trim_and_skips_the_shared_effect() {
    use daw_core::flow::{self, From};
    use daw_core::mix::db_to_gain;
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let gain = |db| {
        let mut plugin = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
        plugin.params.0.push(("Gain".into(), db));
        FxSlot::plugin(&info.name, PluginFormat::Clap, plugin)
    };
    let mut project = Project { metronome: false, ..Default::default() };
    let mut track = project.new_track();
    track.items.push(Item::audio("dc.wav", 0., 1.));
    project.tracks.push(track);
    let clip = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.25; 48_000], vec![0.25; 48_000]]));
    let (mut engine, mut processor) = Engine::offline(&project, 48_000);
    engine.set_catalog(Catalog { plugins: vec![info.clone()], ..Default::default() });
    engine.sync(&project, |_| Some(clip.clone()));
    engine.play();
    let dry = level(&mut processor);
    assert!(dry > 0.01);
    let fx = &mut project.tracks[0].fx;
    fx.extend([gain(-12.), gain(-6.)]);
    let end = flow::beside(fx, 0, gain(-10.));
    let key = fx[end].plugin.as_ref().unwrap().instance;
    assert!(flow::set_cable_gain(fx, From::Slot(end), Some(2), -3.));
    engine.sync(&project, |_| Some(clip.clone()));
    let joined = level(&mut processor) / dry;
    assert!((joined - db_to_gain(-18.) - db_to_gain(-19.)).abs() < 0.002, "joined {joined}");
    engine.plugin(key).unwrap().set(0, -9.);
    engine.poll();
    assert!(flow::move_join(&mut project.tracks[0].fx, end, None));
    engine.sync(&project, |_| Some(clip.clone()));
    let separate = level(&mut processor) / dry;
    assert!((separate - db_to_gain(-18.) - db_to_gain(-12.)).abs() < 0.002, "direct {separate}");
    assert!(flow::set_cable_gain(&mut project.tracks[0].fx, From::Slot(end), None, -9.));
    engine.sync(&project, |_| Some(clip.clone()));
    let adjusted = level(&mut processor) / dry;
    assert!((adjusted - 2. * db_to_gain(-18.)).abs() < 0.002, "adjusted {adjusted}");
}

#[test]
fn plugins_run_in_chains_and_keep_their_instance_across_edits() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };

    let mut project = Project { metronome: false, ..Default::default() };
    for _ in 0..2 {
        let mut t = project.new_track();
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
        project.tracks.push(t);
    }
    project.tracks[1].volume_db = -200.0;
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -6.0));
    let key = r.instance;
    let mut slot = FxSlot::plugin(&info.name, PluginFormat::Clap, r);
    slot.bypass = true;
    project.tracks[0].fx.push(slot);

    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![1.0; 48_000], vec![1.0; 48_000]]));
    let (mut engine, mut proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(catalog);
    engine.sync(&project, |_| Some(source.clone()));
    engine.play();
    let dry = level(&mut proc);
    assert!(dry > 0.1);
    assert!(engine.plugin(key).is_some(), "a bypassed plugin still loads");

    project.tracks[0].fx[0].bypass = false;
    engine.sync(&project, |_| Some(source.clone()));
    let wet = level(&mut proc);
    assert!((wet / dry - 0.501).abs() < 0.01, "the saved gain applies: {}", wet / dry);

    engine.plugin(key).unwrap().set(0, -20.0);
    engine.poll();
    let quieter = level(&mut proc);
    assert!((quieter / dry - 0.1).abs() < 0.005, "a change reaches the running plugin: {}", quieter / dry);

    project.tracks[0].fx_bypass = true;
    engine.sync(&project, |_| Some(source.clone()));
    assert!((level(&mut proc) - dry).abs() < 0.001);
    assert!(engine.plugin(key).is_some());
    project.tracks[0].fx_bypass = false;
    engine.sync(&project, |_| Some(source.clone()));
    assert!((level(&mut proc) - quieter).abs() < 0.001, "the same instance resumes at its edited gain");

    let moved = project.tracks[0].fx.remove(0);
    project.tracks[1].fx.push(moved);
    project.tracks[1].volume_db = 0.0;
    project.tracks[0].volume_db = -200.0;
    engine.sync(&project, |_| Some(source.clone()));
    let after = level(&mut proc);
    assert!((after / dry - 0.1).abs() < 0.005, "the same instance runs on its new track: {}", after / dry);

    engine.capture(&mut project);
    let saved = project.tracks[1].fx[0].plugin.as_ref().unwrap();
    assert_eq!(saved.params.get("Gain"), Some(-20.0));
    assert!(!saved.state.is_empty());

    project.tracks[1].fx.clear();
    engine.sync(&project, |_| Some(source.clone()));
    level(&mut proc);
    engine.poll();
    assert!(engine.plugin(key).is_none());
}

#[test]
fn a_plugin_that_isnt_installed_passes_audio_through_and_says_why() {
    let mut project = Project { metronome: false, ..Default::default() };
    let r = PluginRef::new("com.example.gone", "", None);
    let key = r.instance;
    project.master.fx.push(FxSlot::plugin("Gone", PluginFormat::Clap, r));
    let (mut engine, _proc) = Engine::offline(&project, 48_000);
    engine.sync(&project, |_| None);
    assert!(engine.plugin(key).is_none());
    assert!(engine.plugin_error(key).unwrap().contains("isn't installed"));
    assert_eq!(engine.failed_plugin_count(), 1);
    engine.sync(&Project::default(), |_| None);
    assert_eq!(engine.failed_plugin_count(), 0);
}

#[test]
fn parameter_modulation_moves_a_plugins_parameter_from_its_base() {
    use daw_core::param_mod::{Direction, LfoShape, ModLfo, ParamMod};
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut project = Project { metronome: false, ..Default::default() };
    let r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    let key = r.instance;
    let mut slot = FxSlot::plugin(&info.name, PluginFormat::Clap, r);
    let mut m = ParamMod::new(0, 0.5);
    m.lfo = Some(ModLfo { shape: LfoShape::Square, speed: 1.0, sync: false, phase: 0.0, strength: 0.5, direction: Direction::Up });
    slot.mods.push(m);
    project.master.fx.push(slot);
    let (mut engine, _proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(Catalog { plugins: vec![info], ..Default::default() });
    engine.sync(&project, |_| None);
    engine.automate_plugins(&project, 0.25);
    assert!((engine.plugin(key).unwrap().values()[0] + 24.0).abs() < 0.01, "the base is halfway across -60 to 12 dB");
    engine.automate_plugins(&project, 0.75);
    assert!((engine.plugin(key).unwrap().values()[0] - 12.0).abs() < 0.01, "the square's top adds half the range");
    project.master.fx[0].mods[0].on = false;
    engine.automate_plugins(&project, 0.25);
    assert!((engine.plugin(key).unwrap().values()[0] - 12.0).abs() < 0.01, "modulation that's off leaves it");
}

#[test]
fn an_instrument_plugin_plays_the_tracks_notes() {
    let path = installed();
    let mut info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    info.instrument = true;
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    let note = daw_core::Note { pitch: 60, velocity: 100, release_velocity: 0, start: 1.0, length: 1.0, id: 0, muted: false, channel: 0 };
    t.items.push(Item::midi(0.0, 2.0, vec![note]));
    t.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, info.reference()));
    project.tracks.push(t);
    let out = daw_engine::render(&project, 48_000, &catalog, |_| None, |_| {});
    let at = |secs: f64| out[(secs * 48_000.0) as usize * 2];
    assert_eq!(at(0.25), 0.0, "silent before the note");
    assert!((at(0.75) - 0.25 * daw_core::mix::pan_gains(0.0)[0]).abs() < 1e-4, "one note held: {}", at(0.75));
    assert_eq!(at(1.25), 0.0, "silent after it");
    let first = out.as_chunks::<2>().0.iter().position(|f| f[0] != 0.0).unwrap();
    assert_eq!(first, 24_000, "it starts on the beat");

    let (mut engine, mut proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(catalog);
    engine.sync(&project, |_| None);
    engine.seek(0.75);
    engine.play();
    let mut block = [0.; 1024];
    assert_no_alloc::assert_no_alloc(|| proc.process(&mut block, 2));
    assert!((block[1000] - at(0.75)).abs() < 1e-4, "the plugin receives the held note");
    let mut tail = vec![0.; 24_000];
    proc.process(&mut tail, 2);
    assert_eq!(tail[23_998], 0., "the original note-off reaches the plugin");
}

#[test]
fn a_plugin_hears_its_sidechain_key_from_another_track() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    for _ in 0..2 {
        let mut t = project.new_track();
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
        project.tracks.push(t);
    }
    project.tracks[0].mute = true;
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -200.0));
    let mut slot = FxSlot::plugin(&info.name, PluginFormat::Clap, r);
    slot.sidechain = Some(project.tracks[0].id);
    project.tracks[1].fx.push(slot);
    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 48_000], vec![0.5; 48_000]]));
    let out = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {});
    let at = out[24_000 * 2];
    let expected = 0.5 * daw_core::mix::pan_gains(0.0)[0];
    assert!((at - expected).abs() < 0.01, "the muted track's sound comes through the plugin's sidechain: {at}");
}

#[test]
fn a_plugin_hears_its_key_from_its_own_channels_3_4() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    for _ in 0..2 {
        let t = project.new_track();
        project.tracks.push(t);
    }
    let dst = project.tracks[1].id;
    project.tracks[0].items.push(Item::audio("dc.wav", 0.0, 1.0));
    project.tracks[0].parent_send = false;
    let id = project.alloc_send();
    project.tracks[0].sends.push(daw_core::TrackSend { id, chans: daw_core::Chans { from: 0, to: 1 }, ..daw_core::TrackSend::new(dst) });
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -200.0));
    project.tracks[1].channels = 4;
    project.tracks[1].fx.push(FxSlot { key_pair: 1, ..FxSlot::plugin(&info.name, PluginFormat::Clap, r) });
    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 48_000], vec![0.5; 48_000]]));
    let out = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {});
    assert!((out[24_000 * 2] - 0.5).abs() < 0.01, "the send on 3/4 reaches the plugin's sidechain: {}", out[24_000 * 2]);
    project.track_mut(dst).unwrap().fx[0].key_pair = 0;
    let out = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {});
    assert!(out[24_000 * 2].abs() < 1e-3, "without a key the plugin hears nothing on its sidechain");
}

#[test]
fn a_plugin_works_on_every_channel_of_a_wide_track_and_starts_again_when_they_change() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    for _ in 0..2 {
        let t = project.new_track();
        project.tracks.push(t);
    }
    let dst = project.tracks[1].id;
    project.tracks[0].items.push(Item::audio("dc.wav", 0.0, 1.0));
    project.tracks[0].parent_send = false;
    let id = project.alloc_send();
    project.tracks[0].sends.push(daw_core::TrackSend { id, chans: daw_core::Chans { from: 0, to: 2 }, ..daw_core::TrackSend::new(dst) });
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -6.0));
    let key = r.instance;
    project.tracks[1].channels = 6;
    project.tracks[1].parent_chans = daw_core::Chans { from: 2, to: 0 };
    project.tracks[1].fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, r));
    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 48_000], vec![0.5; 48_000]]));
    let (mut engine, mut proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(catalog);
    let mut play = |project: &Project, engine: &mut Engine, bypass: bool| {
        let mut p = project.clone();
        p.tracks[1].fx[0].bypass = bypass;
        engine.sync(&p, |_| Some(source.clone()));
        engine.play();
        level(&mut proc);
        engine.poll();
        level(&mut proc)
    };
    let (dry, wet) = (play(&project, &mut engine, true), play(&project, &mut engine, false));
    assert!(dry > 0.1 && (wet / dry - 0.501).abs() < 0.01, "the plugin works on channels 5 and 6: {wet} over {dry}");
    assert_eq!(engine.plugin(key).unwrap().width(), 6);

    project.tracks[1].channels = 4;
    project.tracks[1].parent_chans.from = 1;
    project.tracks[0].sends[0].chans.to = 1;
    let (dry, wet) = (play(&project, &mut engine, true), play(&project, &mut engine, false));
    assert_eq!(engine.plugin(key).unwrap().width(), 4, "it starts again as wide as the track");
    assert!(dry > 0.1 && (wet / dry - 0.501).abs() < 0.01, "and works on channels 3 and 4: {wet} over {dry}");
}

#[test]
fn a_track_plays_a_plugins_second_output_pair() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    for _ in 0..2 {
        let t = project.new_track();
        project.tracks.push(t);
    }
    project.tracks[0].items.push(Item::audio("dc.wav", 0.0, 1.0));
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -60.0));
    let mut slot = FxSlot::plugin(&info.name, PluginFormat::Clap, r);
    slot.id = 7;
    project.tracks[0].fx.push(slot);
    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 48_000], vec![0.5; 48_000]]));
    let quiet = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {})[24_000 * 2];
    let (from, to) = (project.tracks[0].id, project.tracks[1].id);
    daw_core::Edit::PluginOut { id: to, out: Some(daw_core::PluginOut { track: from, fx: 7, pair: 1 }) }.apply(&mut project).unwrap();
    assert_eq!(project.process_order(), vec![0, 1]);
    let out = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {});
    let expected = 0.5 * daw_core::mix::pan_gains(0.0)[0];
    assert!((out[24_000 * 2] - quiet - expected).abs() < 0.01, "outputs 3 and 4 play on the other track: {} over {quiet}", out[24_000 * 2]);
    project.tracks[0].fx[0].oversample = daw_core::fx::Oversampling::X4;
    let out = daw_engine::render(&project, 48_000, &catalog, |_| Some(source.clone()), |_| {});
    assert!((out[24_000 * 2] - quiet - expected).abs() < 0.01, "oversampled, they come back down at the project's rate: {} over {quiet}", out[24_000 * 2]);
    assert!(daw_core::Edit::PluginOut { id: from, out: Some(daw_core::PluginOut { track: to, fx: 7, pair: 1 }) }.apply(&mut project).is_err(), "no loops");
}

/// This test program, run as a plugin's own process.
fn child() -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args(["plugins::plugin_process", "--exact", "--nocapture", "--test-threads", "1"]).env("DAW_PLUGIN_PROCESS", "1");
    c
}

#[test]
fn plugin_process() {
    if std::env::var_os("DAW_PLUGIN_PROCESS").is_some() {
        std::process::exit(daw_host::sandbox::serve());
    }
}

#[test]
fn a_plugin_in_its_own_process_renders_the_same_and_its_crash_is_reported() {
    daw_host::sandbox::set_launcher(child);
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    t.items.push(Item::audio("tone.wav", 0.0, 1.0));
    let mut r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    r.params.0.push(("Gain".into(), -6.0));
    t.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, r));
    let mut ramp = Lane::new(Target::Param { fx: t.fx[0].id, param: 0 });
    ramp.curve = Curve::new(vec![Point::new(0.0, -24.0), Point::new(0.5, 0.0)]);
    t.automation.push(ramp);
    project.tracks.push(t);
    let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.03).sin() * 0.5).collect();
    let source = Arc::new(Clip::from_planes("tone.wav", 48_000, [tone.clone(), tone]));
    let render = |project: &Project| daw_engine::render_range(project, 48_000, &catalog, |_| Some(source.clone()), (0.0, 0.5), 0.0, |_| {});
    let here = render(&project);
    project.tracks[0].fx[0].plugin.as_mut().unwrap().sandboxed = true;
    let apart = render(&project);
    assert_eq!(here.len(), apart.len());
    assert!(here.iter().any(|s| s.abs() > 0.1));
    assert!(here.iter().zip(&apart).all(|(a, b)| (a - b).abs() < 1e-6), "the same sound from its own process, automation and all");
    let peak = |s: &[f32]| s.iter().fold(0f32, |m, x| m.max(x.abs()));
    assert!(peak(&here[..4000]) < peak(&here[here.len() - 4000..]) * 0.5, "the gain ramps up");

    let key = project.tracks[0].fx[0].plugin.as_ref().unwrap().instance;
    let (mut engine, mut proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(catalog.clone());
    engine.stage_project_plugins(true);
    engine.sync(&project, |_| Some(source.clone()));
    assert_eq!(engine.plugins_left(), 1);
    let started = std::time::Instant::now();
    while !engine.prepare_project_plugins() {
        assert!(started.elapsed().as_secs() < 30);
        assert_eq!(engine.plugins_left(), 1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    engine.sync(&project, |_| Some(source.clone()));
    assert_eq!(engine.plugins_left(), 0);
    let restored = engine.plugin_ref(key).expect("the startup worker handed off the loaded plugin");
    assert_eq!(restored.names()[0], "Gain");
    assert_eq!(restored.values()[0], -6.0, "restore the saved override before automation runs");
    assert!(!engine.unsaved_plugins());
    engine.play();
    let pid = engine.plugin(key).and_then(|p| p.process_id()).expect("it runs apart");
    level(&mut proc);
    #[cfg(windows)]
    let killed = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
    #[cfg(unix)]
    let killed = std::process::Command::new("kill").args(["-9", &pid.to_string()]).output();
    assert!(killed.unwrap().status.success());
    let started = std::time::Instant::now();
    while !engine.plugin_crashed(key) {
        assert!(started.elapsed().as_secs() < 10, "the engine never noticed");
        engine.poll();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(engine.plugin_error(key).is_some());
    assert_eq!(engine.take_stopped_plugins(), [key]);
    engine.poll();
    assert!(engine.take_stopped_plugins().is_empty());
    engine.reload_plugins(&mut project, &[key]);
    engine.sync(&project, |_| Some(source.clone()));
    let restored = engine.plugin(key).and_then(|p| p.process_id()).expect("worker restarted");
    assert_ne!(restored, pid);
    assert!(engine.plugin_error(key).is_none());
    assert!(level(&mut proc).abs() > 0.);
}

#[test]
fn a_js_effect_follows_the_tempo_and_passes_its_midi_down_the_chain() {
    let dir = daw_core::scratch::path("daw-engine-tests-js");
    std::fs::create_dir_all(&dir).unwrap();
    let up = dir.join("up");
    std::fs::write(&up, "desc:Octave Up\n@block\nwhile (midirecv(o, a, b, c)) (midisend(o, a, b + 12, c));\n").unwrap();
    let show = dir.join("show");
    std::fs::write(&show, "desc:Show\n@block\nwhile (midirecv(o, a, b, c)) ((a & 0xF0) == 0x90 ? pitch = b);\n@sample\nspl0 = pitch / 1000;\nspl1 = tempo / 1000;\n").unwrap();
    let infos: Vec<_> = [&up, &show].iter().map(|p| daw_host::describe(Format::Js, p).unwrap().remove(0)).collect();
    let catalog = Catalog { plugins: infos.clone(), ..Default::default() };
    let mut project = Project { metronome: false, tempo: daw_core::Tempo::new(90.0, 4, 4), ..Default::default() };
    let mut t = project.new_track();
    t.items.push(Item::midi(0.0, 2.0, vec![daw_core::Note { pitch: 60, velocity: 100, release_velocity: 0, start: 1.0, length: 1.0, id: 0, muted: false, channel: 0 }]));
    for i in &infos {
        t.fx.push(FxSlot::plugin(&i.name, PluginFormat::Js, i.reference()));
    }
    project.tracks.push(t);
    let out = daw_engine::render(&project, 48_000, &catalog, |_| None, |_| {});
    let gains = daw_core::mix::pan_gains(0.0);
    let at = |secs: f64| [out[(secs * 48_000.0) as usize * 2], out[(secs * 48_000.0) as usize * 2 + 1]];
    assert!((at(0.1)[1] - 0.09 * gains[1]).abs() < 1e-4, "it hears the tempo: {:?}", at(0.1));
    assert_eq!(at(0.1)[0], 0.0);
    assert!((at(1.2)[0] - 0.072 * gains[0]).abs() < 1e-4, "the second hears the first's note an octave up: {:?}", at(1.2));
}

#[test]
fn a_js_effect_hears_sysex_from_the_one_before_and_the_timeline_across_a_tempo_change() {
    let dir = daw_core::scratch::path("daw-engine-tests-js-syx");
    std::fs::create_dir_all(&dir).unwrap();
    let send = dir.join("send");
    std::fs::write(&send, "desc:Send SysEx\n@block\nwhile (midirecv(o, a, b, c)) ((a & 0xF0) == 0x90 ? (100[0] = 0x7D; 100[1] = b; 100[2] = 0x55; midisend_buf(o, 100, 3)));\n").unwrap();
    let hear = dir.join("hear");
    std::fs::write(&hear, "desc:Hear SysEx\n@block\nwhile ((n = midirecv_buf(o, 200, 64)) > 0) (200[0] == 0xF0 && 200[n - 1] == 0xF7 ? (got = 200[2]; len = n));\n@sample\nspl0 = got / 1000;\nspl1 = len / 100;\n").unwrap();
    let pos = dir.join("pos");
    std::fs::write(&pos, "desc:Position\n@sample\nspl0 = play_position / 10;\nspl1 = beat_position / 10;\n").unwrap();
    let infos: Vec<_> = [&send, &hear, &pos].iter().map(|p| daw_host::describe(Format::Js, p).unwrap().remove(0)).collect();
    let catalog = Catalog { plugins: infos.clone(), ..Default::default() };
    let gains = daw_core::mix::pan_gains(0.0);
    let at = |out: &[f32], secs: f64| [out[(secs * 48_000.0) as usize * 2] / gains[0], out[(secs * 48_000.0) as usize * 2 + 1] / gains[1]];

    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    t.items.push(Item::midi(0.0, 2.0, vec![daw_core::Note { pitch: 60, velocity: 100, release_velocity: 0, start: 1.0, length: 1.0, id: 0, muted: false, channel: 0 }]));
    t.fx.push(FxSlot::plugin(&infos[0].name, PluginFormat::Js, infos[0].reference()));
    t.fx.push(FxSlot::plugin(&infos[1].name, PluginFormat::Js, infos[1].reference()));
    project.tracks.push(t);
    let heard = at(&daw_engine::render(&project, 48_000, &catalog, |_| None, |_| {}), 1.2);
    assert!((heard[0] - 0.06).abs() < 1e-4 && (heard[1] - 0.05).abs() < 1e-4, "the second hears F0 7D 3C 55 F7 from the first: {heard:?}");

    let mut project = Project { metronome: false, tempo: daw_core::Tempo::new(120.0, 4, 4), ..Default::default() };
    project.tempo.set_points(vec![Point { shape: daw_core::Shape::Square, ..Point::new(0.0, 120.0) }, Point::new(4.0, 60.0)]);
    let mut t = project.new_track();
    t.items.push(Item::midi(0.0, 4.0, Vec::new()));
    t.fx.push(FxSlot::plugin(&infos[2].name, PluginFormat::Js, infos[2].reference()));
    project.tracks.push(t);
    let [secs, beats] = at(&daw_engine::render(&project, 48_000, &catalog, |_| None, |_| {}), 3.0);
    assert!((secs - 0.3).abs() < 0.002, "play_position is the transport's seconds: {secs}");
    assert!((beats - 0.5).abs() < 0.002, "beat_position follows the tempo map, two beats a second and then one: {beats}");
}

/// The late test plugin: it holds its output back a millisecond at the rate it runs at.
fn late() -> (daw_host::PluginInfo, Catalog) {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().into_iter().find(|p| p.name == "Test Gain Late").unwrap();
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    (info, catalog)
}

#[test]
fn nested_parallel_and_sidechain_paths_keep_one_impulse_with_latency_and_bypass() {
    let (late, mut catalog) = late();
    let gain = daw_host::describe(Format::Clap, &installed()).unwrap().remove(0);
    catalog.plugins.push(gain.clone());
    let mut wave = vec![0.0; 4800];
    wave[2043] = 0.125;
    let clip = Arc::new(Clip::from_planes("pulse.wav", 48000, [wave.clone(), wave]));
    let mut p = Project { metronome: false, ..Default::default() };
    let mut outer = p.new_track();
    let mut inner = p.new_track();
    let mut source = p.new_track();
    let mut bus = p.new_track();
    let mut keyed = p.new_track();
    source.parent = Some(inner.id);
    inner.parent = Some(outer.id);
    source.items.push(Item::audio("pulse.wav", 0.0, 0.1));
    source.sends.push(daw_core::TrackSend::new(bus.id));
    let mut slot = FxSlot::plugin(&gain.name, PluginFormat::Clap, gain.reference());
    slot.sidechain = Some(source.id);
    keyed.fx.push(slot);
    let delay = || FxSlot::plugin(&late.name, PluginFormat::Clap, late.reference());
    outer.fx.push(delay());
    inner.fx.push(delay());
    bus.fx.push(delay());
    source.fx.push(delay());
    p.tracks.extend([outer, inner, source, bus, keyed]);
    for track in &mut p.tracks { FxSlot::number(&mut track.fx); }
    let render = |p: &Project| daw_engine::render_range(p, 48000, &catalog, |_| Some(clip.clone()), (0.0, 0.1), 0.0, |_| {});
    let active = render(&p);
    // The same source now reaches the keyed stage before its main input.
    p.tracks[4].fx.splice(0..0, [delay(), delay()]);
    FxSlot::number(&mut p.tracks[4].fx);
    let early = render(&p);
    p.tracks[4].fx.drain(0..2);
    for track in &mut p.tracks[..4] { track.fx[0].bypass = true; }
    let bypassed = render(&p);
    assert!(bypassed[2043 * 2] > 0.25, "all three paths must contribute");
    for output in [active, early] {
        assert_eq!(output.len(), bypassed.len());
        for (i, (&a, &b)) in output.iter().zip(&bypassed).enumerate() {
            assert!((a - b).abs() < 1e-6, "frame {}: {a} vs {b}", i / 2);
        }
    }
}

#[test]
fn automation_restarts_at_the_current_value_after_seek_stop_and_loop() {
    let info = daw_host::describe(Format::Clap, &installed()).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let clip = Arc::new(Clip::from_planes("dc.wav", 48000, [vec![1.0; 48000], vec![1.0; 48000]]));
    let mut p = Project { metronome: false, looping: true, loop_range: (0.1, 0.3), ..Default::default() };
    let mut t = p.new_track();
    t.items.push(Item::audio("dc.wav", 0.0, 1.0));
    t.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, info.reference()));
    FxSlot::number(&mut t.fx);
    let mut lane = Lane::new(Target::Param { fx: t.fx[0].id, param: 0 });
    lane.curve = Curve::new(vec![Point::new(0.0, 0.0).shaped(daw_core::curve::Shape::Square), Point::new(0.2, -24.0)]);
    t.automation.push(lane);
    p.tracks.push(t);
    let (mut engine, mut proc) = Engine::offline(&p, 48000);
    engine.set_catalog(catalog);
    engine.sync(&p, |_| Some(clip.clone()));
    engine.play();
    for (time, db) in [(0.12, 0.0), (0.22, -24.0), (0.295, 0.0), (0.24, -24.0)] {
        if time == 0.24 {
            engine.stop();
            let mut silence = [0.0; 1024];
            proc.process(&mut silence, 2);
            engine.play();
        }
        engine.seek(time);
        let mut out = [0.0; 2048];
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        assert!((out[2000] - daw_core::mix::db_to_gain(db)).abs() < 1e-4, "at {time}: {}", out[2000]);
    }
}

#[test]
fn the_next_insert_reads_the_delayed_audio_position_on_track_and_master() {
    let (late, mut catalog) = late();
    let dir = daw_core::scratch::path("daw-insert-clock");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clock");
    std::fs::write(&path, "desc:Clock\n@sample\nspl0 = play_position; spl1 = beat_position;\n").unwrap();
    let clock = daw_host::describe(Format::Js, &path).unwrap().remove(0);
    catalog.plugins.push(clock.clone());
    for master in [false, true] {
        let mut project = Project { metronome: false, tempo: daw_core::Tempo::new(120.0, 4, 4), ..Default::default() };
        let mut t = project.new_track();
        t.items.push(Item::midi(0.0, 1.0, Vec::new()));
        t.fx.push(FxSlot::plugin(&late.name, PluginFormat::Clap, PluginRef::new(&late.id, &late.vendor, Some(installed()))));
        let chain = if master { &mut project.master.fx } else { &mut t.fx };
        chain.push(FxSlot::plugin(&clock.name, PluginFormat::Js, clock.reference()));
        project.tracks.push(t);
        let output = daw_engine::render(&project, 48_000, &catalog, |_| None, |_| {});
        let gains = daw_core::mix::pan_gains(0.0);
        // After the renderer trims 48 frames, this is the first frame of call five.
        let frame = 4 * 256 - 48;
        let seconds = frame as f32 / 48_000.0;
        let heard = &output[2 * frame..2 * frame + 2];
        let gain = if master { [1.0, 1.0] } else { gains };
        assert!((heard[0] - seconds * gain[0]).abs() < 1e-6, "master={master}, {heard:?}");
        assert!((heard[1] - 2.0 * seconds * gain[1]).abs() < 1e-6, "master={master}, {heard:?}");
    }
}

#[test]
fn an_oversampled_plugin_runs_at_the_higher_rate_and_its_delay_is_made_up_for() {
    use daw_core::fx::Oversampling;
    let (info, catalog) = late();
    let rate = 48_000usize;
    let mut wave = vec![0.0f32; rate];
    for (i, s) in wave[..rate / 2].iter_mut().enumerate() {
        *s = 0.5 * (i as f32 * 1000.0 * std::f32::consts::TAU / rate as f32).sin();
    }
    wave[rate * 3 / 4] = 1.0;
    let clip = Arc::new(Clip::from_planes("tone.wav", rate as u32, [wave.clone(), wave.clone()]));
    for os in [Oversampling::Off, Oversampling::X2, Oversampling::X4, Oversampling::X8, Oversampling::X16] {
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(Item::audio("tone.wav", 0.0, 1.0));
        let r = PluginRef::new(&info.id, &info.vendor, Some(installed()));
        let key = r.instance;
        t.fx.push(FxSlot { oversample: os, ..FxSlot::plugin(&info.name, PluginFormat::Clap, r) });
        project.tracks.push(t);
        let factor = os.factor();
        let (mut engine, mut proc) = Engine::offline(&project, rate as u32);
        engine.set_catalog(catalog.clone());
        engine.sync(&project, |_| Some(clip.clone()));
        let filters = if factor > 1 { daw_dsp::oversample::Oversampler::new(factor).latency() } else { 0 };
        assert_eq!(engine.plugin(key).unwrap().latency() as usize, 48 * factor, "{factor}x: started at {factor} times the rate, its millisecond is {factor} times the frames");
        assert_eq!(engine.latency(), filters + 48, "{factor}x: the filters' delay and the plugin's, at the project's rate");
        project.tracks[0].fx[0].bypass = true;
        engine.sync(&project, |_| Some(clip.clone()));
        assert_eq!(engine.latency(), 0, "bypass must skip {factor}x filters too");
        assert!(engine.plugin(key).is_some());
        project.tracks[0].fx[0].bypass = false;
        engine.sync(&project, |_| Some(clip.clone()));
        assert_eq!(engine.latency(), filters + 48);
        engine.play();
        let mut out = vec![0.0f32; 256 * 2];
        for _ in 0..8 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        }
        let rendered = daw_engine::render_range(&project, rate as u32, &catalog, |_| Some(clip.clone()), (0.0, 1.0), 0.0, |_| {});
        let left: Vec<f32> = rendered.iter().step_by(2).copied().collect();
        let peak = (rate * 5 / 8..rate * 7 / 8).max_by(|&a, &b| left[a].abs().total_cmp(&left[b].abs())).unwrap();
        assert_eq!(peak, rate * 3 / 4, "{factor}x: the click lands where it is on the timeline");
        let level = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
        let (got, want) = (level(&left[rate / 8..rate * 3 / 8]), level(&wave[rate / 8..rate * 3 / 8]));
        assert!((20.0 * (got / want).log10()).abs() < 0.05, "{factor}x: the tone keeps its level: {got} against {want}");
    }
}

#[test]
fn notes_reach_an_oversampled_plugin_when_they_play() {
    use daw_core::fx::Oversampling;
    let (info, catalog) = late();
    let rate = 48_000usize;
    for os in [Oversampling::Off, Oversampling::X4] {
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(Item::midi(0.0, 2.0, vec![daw_core::Note { pitch: 60, velocity: 100, release_velocity: 0, start: 1.0, length: 2.0, id: 0, muted: false, channel: 0 }]));
        let r = PluginRef::new(&info.id, &info.vendor, Some(installed()));
        t.fx.push(FxSlot { oversample: os, ..FxSlot::plugin(&info.name, PluginFormat::Clap, r) });
        project.tracks.push(t);
        let rendered = daw_engine::render_range(&project, rate as u32, &catalog, |_| None, (0.0, 1.5), 0.0, |_| {});
        let left: Vec<f32> = rendered.iter().step_by(2).copied().collect();
        let on = rate / 2;
        assert!(left[on - 64].abs() < 0.02, "{os:?}: quiet before the note: {}", left[on - 64]);
        assert!((left[on + 64] - 0.25).abs() < 0.02, "{os:?}: the note is held from where it starts: {}", left[on + 64]);
    }
}

#[test]
fn a_plugins_note_names_are_found_on_its_chain_and_followed_as_they_change() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    let r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
    let key = r.instance;
    t.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, r));
    project.tracks.push(t);
    let (mut engine, mut proc) = Engine::offline(&project, 48_000);
    engine.set_catalog(Catalog { plugins: vec![info], ..Default::default() });
    engine.sync(&project, |_| None);
    engine.poll();
    assert!(engine.note_names_changed(), "a plugin with names loading counts as a change");
    let name = |e: &Engine| e.plugin_note_names(&project.tracks[0].fx).and_then(|n| daw_core::note_names::name_of(n, 0, 36)).map(str::to_string);
    assert_eq!(name(&engine).as_deref(), Some("Kick Clean"));
    engine.plugin(key).unwrap().set(1, 2.0);
    engine.poll();
    level(&mut proc);
    engine.poll();
    assert!(engine.note_names_changed(), "the plugin said its names changed");
    assert_eq!(name(&engine).as_deref(), Some("Kick Hot"));
    let mut bypassed = project.tracks[0].fx.clone();
    bypassed[0].bypass = true;
    assert!(engine.plugin_note_names(&bypassed).is_none(), "a bypassed plugin names nothing");
}

/// A plugin parameter's lane is played on the audio thread, stamped to the frame: a square step
/// of the gain from 0 to -60 dB half way between frames 1000 and 1001 lands on frame 1001, in
/// a block of its own and when the plugin runs oversampled.
#[test]
fn plugin_automation_lands_on_its_frame_inside_a_block() {
    use daw_core::curve::Shape;
    use daw_core::fx::Oversampling;
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let rate = 48_000usize;
    let clip = Arc::new(Clip::from_planes("dc.wav", rate as u32, [vec![1.0; rate], vec![1.0; rate]]));
    for os in [Oversampling::Off, Oversampling::X4] {
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
        let r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
        let slot = FxSlot { oversample: os, ..FxSlot::plugin(&info.name, PluginFormat::Clap, r) };
        t.fx.push(slot);
        FxSlot::number(&mut t.fx);
        let fx = t.fx[0].id;
        let mut lane = Lane::new(Target::Param { fx, param: 0 });
        lane.curve = Curve::new(vec![Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(1000.5 / rate as f64, -60.0).shaped(Shape::Square)]);
        t.automation.push(lane);
        project.tracks.push(t);
        let rendered = daw_engine::render_range(&project, rate as u32, &catalog, |_| Some(clip.clone()), (0.0, 0.05), 0.0, |_| {});
        let left: Vec<f32> = rendered.iter().step_by(2).copied().collect();
        if os == Oversampling::Off {
            assert!((left[1000] - 1.0).abs() < 1e-3, "0 dB up to frame 1000: {}", left[1000]);
            assert!((left[1001] - 0.001).abs() < 1e-4, "-60 dB from frame 1001: {}", left[1001]);
        } else {
            assert!((left[900] - 1.0).abs() < 1e-2, "{os:?}: 0 dB before: {}", left[900]);
            assert!((left[1100] - 0.001).abs() < 1e-3, "{os:?}: -60 dB after: {}", left[1100]);
            let half = (900..1100).find(|&i| left[i] < 0.5).unwrap();
            assert!((998..=1004).contains(&half), "{os:?}: the step comes down at its frame, not a block's: {half}");
        }
        assert!((left[2000] - 0.001).abs() < 1e-4);
        let mut m = daw_core::param_mod::ParamMod::new(1, 0.0);
        m.lfo = Some(daw_core::param_mod::ModLfo { shape: daw_core::param_mod::LfoShape::Square, speed: 40.0, sync: false, phase: 0.0, strength: 1.0, direction: daw_core::param_mod::Direction::Up });
        project.tracks[0].fx[0].mods.push(m);
        let (mut engine, mut proc) = Engine::offline(&project, rate as u32);
        engine.set_catalog(catalog.clone());
        engine.sync(&project, |_| Some(clip.clone()));
        engine.play();
        let mut out = vec![0.0f32; 256 * 2];
        for _ in 0..16 {
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        }
        assert!(out[0].abs() < 0.01, "{os:?}: the lane plays live too: {}", out[0]);
    }
}

#[test]
fn imported_master_items_run_before_the_ui_resolves_the_plugin() {
    use daw_core::{automation::AutoItem, curve::Shape};
    let info = daw_host::describe(Format::Clap, &installed()).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    t.items.push(Item::audio("dc.wav", 0.0, 1.0));
    project.tracks.push(t);
    project.master.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, info.reference()));
    FxSlot::number(&mut project.master.fx);
    let mut lane = Lane::new(Target::Param { fx: project.master.fx[0].id, param: 0 });
    lane.normalized = true;
    lane.curve = Curve::new(vec![Point::new(0.0, 60.0 / 72.0)]);
    let time = |frame: f64| frame / 48000.0;
    let pattern = Curve::new(vec![Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(time(5.0), 1.0)]);
    let mut item = AutoItem::new(time(1000.5), time(23.0), time(13.0), pattern);
    item.amplitude = 0.5;
    lane.items.push(item);
    project.master.automation.push(lane);
    let clip = Arc::new(Clip::from_planes("dc.wav", 48000, [vec![1.0; 48000], vec![1.0; 48000]]));
    let render = |p: &Project| daw_engine::render_range(p, 48000, &catalog, |_| Some(clip.clone()), (0.0, 0.05), 0.0, |_| {});
    let out = render(&project);
    for (frame, db) in [(1000, 0.0), (1001, -42.0), (1005, -42.0), (1006, -6.0), (1014, -42.0), (1019, -6.0), (1024, 0.0)] {
        assert!((out[2 * frame] - daw_core::mix::db_to_gain(db)).abs() < 0.0001, "frame {frame}: {}", out[2 * frame]);
    }
    let mut resolved = project.clone();
    let (mut engine, mut proc) = Engine::offline(&project, 48000);
    engine.set_catalog(catalog.clone());
    engine.sync(&project, |_| Some(clip.clone()));
    let key = project.master.fx[0].plugin.as_ref().unwrap().instance;
    engine.automate_plugins(&project, time(1001.0));
    let plugin = engine.plugin_ref(key).unwrap();
    assert!((plugin.values()[0] + 42.0).abs() < 1e-6);
    plugin.params()[0].resolve_lane(&mut resolved.master.automation[0]);
    engine.play();
    let mut block = [0.0; 512];
    for _ in 0..6 { assert_no_alloc::assert_no_alloc(|| proc.process(&mut block, 2)); }
    assert_eq!(render(&resolved), out);

    // The same pattern must still land on the same frames after a delayed
    // track and a second latency-producing stage upstream in the master.
    project.master.fx.insert(0, FxSlot::plugin(&info.name, PluginFormat::Clap, info.reference()));
    FxSlot::number(&mut project.master.fx);
    project.tracks[0].fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, info.reference()));
    FxSlot::number(&mut project.tracks[0].fx);
    let delayed = render(&project);
    for f in 950..1100 {
        assert!((delayed[2*f] - out[2*f]).abs() < 0.0001, "frame {f}: {}", delayed[2*f]);
    }
}

/// At twice the speed, a step at timeline frame 1000.5 is reached on output frame 501, inside
/// the block, for a CLAP and for a JS effect, which cuts its block there.
#[test]
fn plugin_automation_follows_the_play_rate_and_reaches_js_effects_inside_a_block() {
    use daw_core::curve::Shape;
    let path = installed();
    let clap = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let dir = daw_core::scratch::path("daw-engine-tests-js-auto");
    std::fs::create_dir_all(&dir).unwrap();
    let gain = dir.join("gain");
    std::fs::write(&gain, "desc:Gain\nslider1:0<-60,12,0.1>Gain (dB)\n@slider\ng = 10 ^ (slider1 / 20);\n@sample\nspl0 *= g;\nspl1 *= g;\n").unwrap();
    let js = daw_host::describe(Format::Js, &gain).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![clap.clone(), js.clone()], ..Default::default() };
    let rate = 48_000usize;
    let clip = Arc::new(Clip::from_planes("dc.wav", rate as u32, [vec![1.0; rate], vec![1.0; rate]]));
    for (speed, slot) in [(2.0, FxSlot::plugin(&clap.name, PluginFormat::Clap, PluginRef::new(&clap.id, &clap.vendor, Some(path.clone())))), (2.0, FxSlot::plugin(&js.name, PluginFormat::Js, js.reference())), (1.0, FxSlot::plugin(&js.name, PluginFormat::Js, js.reference()))] {
        let mut project = Project { metronome: false, preserve_pitch: false, ..Default::default() };
        let mut lane = Lane::new(Target::PlayRate);
        lane.curve = Curve::new(vec![Point::new(0.0, speed)]);
        project.master.automation.push(lane);
        let mut t = project.new_track();
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
        let name = slot.name.clone();
        let param = if slot.format == PluginFormat::Js { 1 } else { 0 };
        t.fx.push(slot);
        FxSlot::number(&mut t.fx);
        let mut lane = Lane::new(Target::Param { fx: t.fx[0].id, param });
        lane.curve = Curve::new(vec![Point::new(0.0, 0.0).shaped(Shape::Square), Point::new(1000.5 / rate as f64, -60.0).shaped(Shape::Square)]);
        t.automation.push(lane);
        project.tracks.push(t);
        let rendered = daw_engine::render_range(&project, rate as u32, &catalog, |_| Some(clip.clone()), (0.0, 0.05), 0.0, |_| {});
        let left: Vec<f32> = rendered.iter().step_by(2).copied().collect();
        let step = if speed == 2.0 { 501 } else { 1001 };
        assert!((left[step - 1] - 1.0).abs() < 1e-2, "{name} at {speed}: 0 dB up to frame {}: {}", step - 1, left[step - 1]);
        assert!((left[step] - 0.001).abs() < 1e-4, "{name} at {speed}: -60 dB from frame {step}: {}", left[step]);
    }
}

/// Parameter modulation runs on the audio thread once a block, on a track's chain and on a
/// take's: a square LFO at 1 Hz moves the gain from its base of -24 dB up half the range, to
/// +12 dB, for the second half of each second, with nothing moving it from the main thread.
#[test]
fn parameter_modulation_runs_a_block_at_a_time_on_track_and_take_chains() {
    use daw_core::param_mod::{Direction, LfoShape, ModLfo, ParamMod};
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let rate = 48_000usize;
    let clip = Arc::new(Clip::from_planes("dc.wav", rate as u32, [vec![1.0; rate], vec![1.0; rate]]));
    for on_take in [false, true] {
        let mut project = Project { metronome: false, ..Default::default() };
        let mut t = project.new_track();
        t.items.push(Item::audio("dc.wav", 0.0, 1.0));
        let r = PluginRef::new(&info.id, &info.vendor, Some(path.clone()));
        let mut slot = FxSlot::plugin(&info.name, PluginFormat::Clap, r);
        let mut m = ParamMod::new(0, 0.5);
        m.lfo = Some(ModLfo { shape: LfoShape::Square, speed: 1.0, sync: false, phase: 0.0, strength: 0.5, direction: Direction::Up });
        slot.mods.push(m);
        if on_take {
            t.items[0].takes[0].fx.push(slot);
        } else {
            t.fx.push(slot);
        }
        project.tracks.push(t);
        let rendered = daw_engine::render_range(&project, rate as u32, &catalog, |_| Some(clip.clone()), (0.0, 1.0), 0.0, |_| {});
        let left: Vec<f32> = rendered.iter().step_by(2).copied().collect();
        let db = |x: f32| 20.0 * x.log10();
        assert!((db(left[rate / 4]) + 24.0).abs() < 0.1, "take {on_take}: the base: {}", db(left[rate / 4]));
        assert!((db(left[rate * 3 / 4]) - 12.0).abs() < 0.1, "take {on_take}: the square's top: {}", db(left[rate * 3 / 4]));
    }
}

/// A render tells plugins it's offline, so a sampler streaming from disk
/// waits for its samples rather than rendering the silence it plays live while they load.
#[test]
fn a_render_waits_for_a_plugin_streaming_from_disk() {
    let path = installed();
    let info = daw_host::describe(Format::Clap, &path).unwrap().into_iter().find(|p| p.name == "Test Streamer").unwrap();
    let catalog = Catalog { plugins: vec![info.clone()], ..Default::default() };
    let mut project = Project { metronome: false, ..Default::default() };
    let mut t = project.new_track();
    t.items.push(Item::audio("dc.wav", 0.0, 1.0));
    t.fx.push(FxSlot::plugin(&info.name, PluginFormat::Clap, PluginRef::new(&info.id, &info.vendor, Some(path.clone()))));
    project.tracks.push(t);
    let source = Arc::new(Clip::from_planes("dc.wav", 48_000, [vec![0.5; 48_000], vec![0.5; 48_000]]));
    let first = |project: &Project| daw_engine::render(project, 48_000, &catalog, |_| Some(source.clone()), |_| {}).chunks(2).position(|f| f[0] != 0.0);
    let streamed = first(&project);
    project.tracks[0].fx.clear();
    assert_eq!(streamed, first(&project), "the render has sound as soon as it would dry");
}
