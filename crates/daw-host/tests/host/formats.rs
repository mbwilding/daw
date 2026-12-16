//! Loads the test gain plugin in each format and checks the whole round: describe, parameters,
//! processing, saving to the project's readable form and restoring.

use daw_host::{Format, Plugin, PluginInfo, Processor, load};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static BUILD: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Run a block as the engine does: the host's side mustn't allocate.
fn guarded<R>(f: impl FnOnce() -> R) -> R {
    assert_no_alloc::assert_no_alloc(f)
}

/// The test plugin library, built for this profile.
fn library() -> PathBuf {
    let mut built = BUILD.lock().unwrap();
    if let Some(p) = built.as_ref() {
        return p.clone();
    }
    let release = !cfg!(debug_assertions);
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let profile_dir = target.join(if release { "release" } else { "debug" });
    let mut cmd = std::process::Command::new(env!("CARGO"));
    cmd.args(["build", "-p", "daw-testplug"]).current_dir(env!("CARGO_MANIFEST_DIR"));
    if release {
        cmd.arg("--release");
    }
    assert!(cmd.status().unwrap().success(), "couldn't build the test plugin");
    let name = if cfg!(windows) { "daw_testplug.dll" } else if cfg!(target_os = "macos") { "libdaw_testplug.dylib" } else { "libdaw_testplug.so" };
    let path = profile_dir.join(name);
    *built = Some(path.clone());
    path
}

fn scratch(name: &str) -> PathBuf {
    let dir = daw_core::scratch::path(&format!("daw-host-tests-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The test plugin installed as a format would be.
fn installed(format: Format, tag: &str) -> PathBuf {
    let dir = scratch(&format!("{format:?}{tag}"));
    let lib = library();
    let path = match format {
        Format::Clap => dir.join("Test Gain.clap"),
        Format::Vst2 => dir.join(if cfg!(windows) { "Test Gain.dll" } else { "Test Gain.so" }),
        Format::Vst3 => {
            let bundle = dir.join("Test Gain.vst3");
            let arch = if cfg!(windows) { "x86_64-win" } else { "x86_64-linux" };
            let inner = bundle.join("Contents").join(arch);
            std::fs::create_dir_all(&inner).unwrap();
            std::fs::copy(&lib, inner.join(if cfg!(windows) { "Test Gain.vst3" } else { "Test Gain.so" })).unwrap();
            return bundle;
        }
        _ => unreachable!(),
    };
    std::fs::copy(&lib, &path).unwrap();
    path
}

fn run(p: &mut daw_host::Processor, level: f32) -> f32 {
    let mut buf = vec![level; 128];
    guarded(|| p.process(&mut buf, &[]));
    buf[64]
}

/// A gain in dB, a mode index, and the expected parameter range, as the format sees them:
/// VST2 only knows values from 0 to 1.
type Map = Box<dyn Fn(f64) -> f64>;

fn scale(format: Format) -> (Map, Map, (f64, f64)) {
    if format == Format::Vst2 {
        (Box::new(|db| (db + 60.0) / 72.0), Box::new(|m| m / 2.0), (0.0, 1.0))
    } else {
        (Box::new(|db| db), Box::new(|m| m), (-60.0, 12.0))
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

/// Load a plugin here or in a process of its own.
fn open(info: &PluginInfo, apart: bool) -> Plugin {
    let loaded = if apart {
        daw_host::sandbox::set_launcher(child);
        daw_host::load_sandboxed(info)
    } else {
        load(info)
    };
    loaded.expect("the plugin loads")
}

/// Start a plugin, patient enough with one in its own process that a slow test machine
/// doesn't pass blocks over.
fn start(p: &mut Plugin, rate: f64, frames: u32) -> Processor {
    start_wide(p, rate, frames, 2)
}

/// [`start`] for a track of `channels`.
fn start_wide(p: &mut Plugin, rate: f64, frames: u32, channels: usize) -> Processor {
    let mut a = p.activate(rate, frames, channels).unwrap();
    a.set_patience(std::time::Duration::from_secs(10));
    a
}

/// Run a block over a track of `channels` whose channel `c` holds `c + 1`, and return what
/// each channel holds after.
fn run_wide(p: &mut Processor, channels: usize) -> Vec<f32> {
    let frames = 128;
    let pair = |k: usize| (0..frames).flat_map(|_| [(2 * k + 1) as f32, (2 * k + 2) as f32]).collect::<Vec<f32>>();
    let mut buf = pair(0);
    let mut pairs: Vec<Vec<f32>> = (1..channels / 2).map(pair).collect();
    guarded(|| p.process_wide(&mut buf, &mut pairs, &[], daw_host::Key::None));
    let at = 64 * 2;
    std::iter::once(&buf).chain(&pairs).flat_map(|b| [b[at], b[at + 1]]).collect()
}

/// The test plugin takes a main bus as wide as tracks of 4, 6 and 8 channels, falls back to
/// its widest for a track wider than that and passes the rest through, and its stereo only
/// sibling falls back to stereo. A track's channels changing starts it again at the new width.
fn wide(format: Format, apart: bool) {
    let path = installed(format, if apart { "-wide-apart" } else { "-wide" });
    let found = daw_host::describe(format, &path).unwrap();
    let mut plugin = open(&found[0], apart);
    plugin.set(0, if format == Format::Vst2 { 54.0 / 72.0 } else { -6.0 });
    let half = 10f32.powf(-6.0 / 20.0);
    for channels in [4, 6, 8, 12, 2] {
        let mut audio = start_wide(&mut plugin, 48_000.0, 256, channels);
        let width = channels.min(WIDEST);
        assert_eq!((audio.width(), plugin.width(), plugin.channels()), (width, width, channels), "{format:?} on {channels} channels");
        let out = run_wide(&mut audio, channels);
        for (c, v) in out.iter().enumerate() {
            let want = (c + 1) as f32 * if c < width { half } else { 1.0 };
            assert!((v - want).abs() < 0.01, "{format:?} on {channels} channels: channel {} gives {v}, not {want}", c + 1);
        }
        assert!(plugin.deactivate().is_err(), "it can't stop while its processor runs");
        audio.stop();
        drop(audio);
        plugin.deactivate().unwrap();
    }
    if format != Format::Vst2 {
        let stereo = found.iter().find(|p| p.name == "Test Gain Stereo").expect("the stereo plugin is found");
        let mut plugin = open(stereo, apart);
        plugin.set(0, -6.0);
        let mut audio = start_wide(&mut plugin, 48_000.0, 256, 6);
        assert_eq!(audio.width(), 2, "a stereo plugin falls back to stereo");
        let out = run_wide(&mut audio, 6);
        assert!((out[0] - half).abs() < 0.01 && (out[1] - 2.0 * half).abs() < 0.01 && out[2..] == [3.0, 4.0, 5.0, 6.0], "and passes the other channels through: {out:?}");
    }
}

/// The widest main bus the test plugin takes.
const WIDEST: usize = 8;

/// The blocks Test Streamer is silent for, playing live.
const STREAM_BLOCKS: u32 = 4;

#[test]
fn clap_buses_as_wide_as_the_track() {
    wide(Format::Clap, false);
}

#[test]
fn vst3_buses_as_wide_as_the_track() {
    wide(Format::Vst3, false);
}

#[test]
fn vst2_buses_as_wide_as_the_track() {
    wide(Format::Vst2, false);
}

#[test]
fn wide_buses_reach_a_plugin_in_its_own_process() {
    wide(Format::Clap, true);
}

/// Test Streamer plays silence while its samples load when playing live, and waits for them,
/// so a render starts with sound, once told it's rendering offline; and back again after.
fn streams(format: Format, apart: bool) {
    let path = installed(format, if apart { "-streams-apart" } else { "-streams" });
    let found = daw_host::describe(format, &path).unwrap();
    let info = found.iter().find(|p| p.name == "Test Streamer").expect("the streamer is found");
    let mut plugin = open(info, apart);
    for offline in [false, true, false] {
        plugin.set_offline(offline);
        let mut audio = start(&mut plugin, 48_000.0, 256);
        let first = run(&mut audio, 1.0);
        let heard = (0..STREAM_BLOCKS).map(|_| run(&mut audio, 1.0)).last().unwrap();
        assert_eq!((first != 0.0, heard != 0.0), (offline, true), "{format:?} offline {offline}: its first block gives {first}, a later one {heard}");
        audio.stop();
        drop(audio);
        plugin.deactivate().unwrap();
    }
}

#[test]
fn clap_streams_offline() {
    streams(Format::Clap, false);
}

#[test]
fn vst3_streams_offline() {
    streams(Format::Vst3, false);
}

#[test]
fn offline_reaches_a_plugin_in_its_own_process() {
    streams(Format::Vst3, true);
}

/// This test program, run as a plugin's own process.
fn child() -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args(["formats::plugin_process", "--exact", "--nocapture", "--test-threads", "1"]).env("DAW_PLUGIN_PROCESS", "1");
    c
}

#[test]
fn plugin_process() {
    if std::env::var_os("DAW_PLUGIN_PROCESS").is_some() {
        std::process::exit(daw_host::sandbox::serve());
    }
}

fn exercise(format: Format, apart: bool) {
    let path = installed(format, if apart { "-apart" } else { "" });
    exercise_at(format, apart, path);
}

#[cfg(all(windows, target_arch = "x86_64", target_env = "msvc"))]
#[test]
fn x86_plugins_round_trip_in_the_embedded_worker() {
    let dir = scratch("x86");
    let status = std::process::Command::new(env!("CARGO"))
        .args(["build", "--locked", "-p", "daw-testplug", "--target", "i686-pc-windows-msvc", "--target-dir"])
        .arg(&dir).current_dir(env!("CARGO_MANIFEST_DIR")).status().unwrap();
    assert!(status.success());
    let lib = dir.join("i686-pc-windows-msvc/debug/daw_testplug.dll");
    for format in [Format::Vst2, Format::Clap, Format::Vst3] {
        let folder = dir.join(format!("{format:?}"));
        std::fs::create_dir_all(&folder).unwrap();
        let path = match format {
            Format::Vst2 => folder.join("Test Gain.dll"),
            Format::Clap => folder.join("Test Gain.clap"),
            _ => folder.join("Test Gain.vst3"),
        };
        if format == Format::Vst3 {
            let inner = path.join("Contents/x86-win");
            std::fs::create_dir_all(&inner).unwrap();
            std::fs::copy(&lib, inner.join("Test Gain.vst3")).unwrap();
        } else {
            std::fs::copy(&lib, &path).unwrap();
        }
        // Scans must keep the 32-bit process as a direct child, with cancellable pipes.
        use std::io::Read;
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["scan-plugin", "--watch-parent"]).arg(format!("{format:?}")).arg(&path);
        let mut child = daw_host::worker::Worker::spawn(&mut cmd, format, &path).unwrap();
        let mut bytes = Vec::new();
        child.take_stdout().unwrap().read_to_end(&mut bytes).unwrap();
        assert!(child.wait().unwrap().success());
        assert!(daw_host::worker::payload(&bytes).contains("Test Gain"));
        exercise_at(format, false, path);
    }
}

#[cfg(all(windows, target_arch = "x86_64", target_env = "msvc"))]
#[test]
#[ignore = "set DAW_TEST_X86_PLUGIN to an installed 32-bit VST2 with a GUI"]
fn x86_installed_editor_and_render() {
    let path = PathBuf::from(std::env::var_os("DAW_TEST_X86_PLUGIN").unwrap());
    let info = &daw_host::describe(Format::Vst2, &path).unwrap()[0];
    assert!(daw_host::protection::begin(info, false).isolated);
    let mut plugin = load(info).unwrap();
    let mut state = info.reference();
    plugin.capture(&mut state).unwrap();
    drop(plugin);
    let mut plugin = load(info).unwrap();
    plugin.restore(&state).unwrap();
    plugin.set_offline(true);
    let mut audio = start(&mut plugin, 48000.0, 256);
    for _ in 0..96 {
        assert!(run(&mut audio, 0.05).is_finite());
    }
    audio.stop();
    drop(audio);
    assert!(plugin.has_editor());
    let picture = plugin.picture_hidden(daw_host::PICTURE_AFTER).unwrap();
    assert!(picture.width > 0 && picture.height > 0);
}

fn exercise_at(format: Format, apart: bool, path: PathBuf) {
    let (db, mode, range) = scale(format);
    let found = daw_host::describe(format, &path).unwrap();
    assert_eq!(found.len(), match format { Format::Vst2 => 1, Format::Clap => 4, _ => 3 }, "{found:?}");
    let info = &found[0];
    assert_eq!(info.name, "Test Gain");
    assert_eq!(info.format, format);
    assert_eq!(daw_host::candidates(format, &[path.parent().unwrap().to_path_buf()]), vec![path.clone()]);

    let mut plugin = open(info, apart);
    assert_eq!(plugin.names(), ["Gain", "Mode"]);
    let gain = plugin.params()[0].clone();
    assert_eq!((gain.min, gain.max), range);
    assert_eq!(plugin.params()[1].steps, 2);

    plugin.set(0, db(-6.0));
    plugin.set(1, mode(2.0));
    assert_eq!(plugin.text(0), "-6.0 dB");
    assert_eq!(plugin.text(1), "Hot");

    let mut audio = start(&mut plugin, 48_000.0, 256);
    assert!((run(&mut audio, 1.0) - 0.501).abs() < 0.01);
    assert!(plugin.keyed() && audio.keyed(), "the sidechain input is found");
    let mut buf = vec![1.0; 128];
    let key = [0.25; 128];
    guarded(|| audio.process_keyed(&mut buf, &[], Some(&key)));
    assert!((buf[64] - 0.751).abs() < 0.01, "the key reaches the sidechain: {}", buf[64]);
    assert!((run(&mut audio, 1.0) - 0.501).abs() < 0.01, "and leaves with it");
    assert_eq!((plugin.extra_pairs(), audio.extra_pairs()), (1, 1), "outputs 3 and 4 are found");
    assert!(audio.extra(0).unwrap()[..128].iter().all(|&v| (v - 1.0).abs() < 1e-6), "and carry the dry input");

    plugin.set(0, db(-20.0));
    plugin.settle();
    assert!((run(&mut audio, 1.0) - 0.1).abs() < 0.01, "a change while running reaches the audio thread");

    let mut r = info.reference();
    plugin.capture(&mut r).unwrap();
    let mut slot = daw_core::FxSlot::plugin(&info.name, format, r);
    let yaml = daw_core::yaml::to_string(&slot).unwrap();
    let saved = back_values(&yaml);
    assert!(close(saved[0], db(-20.0)) && close(saved[1], mode(2.0)), "{yaml}");
    audio.stop();
    drop(audio);
    drop(plugin);

    let back: daw_core::FxSlot = serde_yaml_ng::from_str(&yaml).unwrap();
    let mut again = open(info, apart);
    again.restore(back.plugin.as_ref().unwrap()).unwrap();
    assert!(close(again.values()[0], db(-20.0)) && close(again.values()[1], mode(2.0)), "{:?}", again.values());

    let edited = yaml.replace(&format!("Gain: {}", saved[0]), &format!("Gain: {}", db(-12.0)));
    assert_ne!(edited, yaml);
    let back: daw_core::FxSlot = serde_yaml_ng::from_str(&edited).unwrap();
    let mut third = open(info, apart);
    third.restore(back.plugin.as_ref().unwrap()).unwrap();
    assert!(close(third.values()[0], db(-12.0)), "an edited parameter in the file wins over the saved state");
    let mut audio = start(&mut third, 44_100.0, 64);
    assert!((run(&mut audio, 1.0) - 0.251).abs() < 0.01);
    let mut shared = back.plugin.clone().unwrap();
    shared.params.0.iter_mut().find(|(n, _)| n == "Gain").unwrap().1 = db(-6.0);
    third.follow(&shared);
    assert!(close(third.values()[0], db(-6.0)), "a change someone else made in a shared session reaches the running plugin");
    third.settle();
    assert!((run(&mut audio, 1.0) - 0.501).abs() < 0.01);
    third.set(1, mode(1.0));
    shared.params.0.iter_mut().find(|(n, _)| n == "Gain").unwrap().1 = db(-20.0);
    third.follow(&shared);
    assert!(close(third.values()[0], db(-6.0)), "but not over a change of its own not yet saved");

    slot.plugin.as_mut().unwrap().params.0.clear();
    let mut fourth = open(info, apart);
    fourth.restore(slot.plugin.as_ref().unwrap()).unwrap();
    assert!(close(fourth.values()[0], db(-20.0)), "the saved state alone brings it back");
}

/// The parameter values a saved slot holds, in order.
fn back_values(yaml: &str) -> Vec<f64> {
    let slot: daw_core::FxSlot = serde_yaml_ng::from_str(yaml).unwrap();
    slot.plugin.unwrap().params.0.iter().map(|(_, v)| *v).collect()
}

#[test]
fn clap_round_trip() {
    exercise(Format::Clap, false);
}

#[test]
fn clap_round_trip_in_its_own_process() {
    exercise(Format::Clap, true);
}

/// A CLAP plugin that would rather have CLAP notes gets them, and an MPE member channel's
/// bend reaches it as that channel's tuning expression.
fn clap_notes(apart: bool) {
    let path = installed(Format::Clap, if apart { "-notes-apart" } else { "-notes" });
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut plugin = open(&info, apart);
    let mut audio = start(&mut plugin, 48_000.0, 256);
    let mut block = |events: &[daw_host::Event]| {
        let mut buf = vec![0.0; 128];
        guarded(|| audio.process(&mut buf, events));
        buf[64]
    };
    let quiet = block(&[]);
    let held = block(&[daw_host::Event { wide_cents: 0, frame: 0, data: [0x91, 60, 100] }]);
    assert!((held - quiet - 0.25).abs() < 1e-3, "the note arrives: {quiet} {held}");
    let wide = block(&[daw_host::Event { wide_cents: 6000, frame: 0, data: [0xE1, 127, 127] }]);
    assert!((wide - held - 0.60).abs() < 1e-3, "native tuning goes beyond the MIDI wheel: {held} {wide}");
    let up = 8192 + 8192 / 4;
    let bent = block(&[daw_host::Event { wide_cents: 0, frame: 0, data: [0xE1, (up & 0x7F) as u8, (up >> 7) as u8] }]);
    assert!((bent - held - 0.12).abs() < 1e-3, "a 12 semitone bend on its channel tunes it: {held} {bent}");
    let off = block(&[daw_host::Event { wide_cents: 0, frame: 0, data: [0x81, 60, 0] }]);
    assert!((off - quiet - 0.12).abs() < 1e-3, "{off}");
}

#[test]
fn clap_notes_and_expression_go_natively() {
    clap_notes(false);
}

#[test]
fn clap_notes_and_expression_go_natively_to_its_own_process() {
    clap_notes(true);
}

/// The names a plugin gives its notes come through, per channel where the format has them,
/// and change when the plugin says they did.
fn note_names(format: Format, apart: bool) {
    use daw_core::note_names::name_of;
    let (_, mode, _) = scale(format);
    let path = installed(format, if apart { "-names-apart" } else { "-names" });
    let info = daw_host::describe(format, &path).unwrap().remove(0);
    let mut plugin = open(&info, apart);
    let names = plugin.note_names();
    assert_eq!((name_of(names, 0, 36), name_of(names, 3, 38)), (Some("Kick Clean"), Some("Snare")), "{format:?} {names:?}");
    assert_eq!(name_of(names, 9, 42), Some("Hat"));
    assert_eq!(name_of(names, 0, 42), if format == Format::Vst3 { Some("Hat") } else { None }, "VST3's pitch names are for every channel");
    assert_eq!(name_of(names, 15, 100), if format == Format::Clap { Some("Any") } else { None }, "a CLAP name can cover every key");
    assert_eq!(name_of(names, 0, 37), None);
    plugin.take_names_changed();
    plugin.set(1, mode(2.0));
    plugin.idle();
    assert!(plugin.take_names_changed(), "{format:?} said its names changed");
    assert_eq!(name_of(plugin.note_names(), 0, 36), Some("Kick Hot"));
    plugin.idle();
    assert!(!plugin.take_names_changed());
}

#[test]
fn clap_note_names() {
    note_names(Format::Clap, false);
}

#[test]
fn clap_note_names_from_its_own_process() {
    note_names(Format::Clap, true);
}

#[test]
fn vst3_program_pitch_names() {
    note_names(Format::Vst3, false);
}

#[test]
fn vst2_midi_key_names() {
    note_names(Format::Vst2, false);
}

/// A VST3 plugin gets notes with ids, a member channel's bend as its note's tuning
/// expression, and controllers as the parameters its MIDI mapping names.
fn vst3_notes(apart: bool) {
    let path = installed(Format::Vst3, if apart { "-notes-apart" } else { "-notes" });
    let info = daw_host::describe(Format::Vst3, &path).unwrap().remove(0);
    let mut plugin = open(&info, apart);
    let mut audio = start(&mut plugin, 48_000.0, 256);
    let mut block = |input: f32, events: &[daw_host::Event]| {
        let mut buf = vec![input; 128];
        guarded(|| audio.process(&mut buf, events));
        buf[64]
    };
    let quiet = block(0.0, &[]);
    let held = block(0.0, &[daw_host::Event { wide_cents: 0, frame: 0, data: [0x91, 60, 100] }]);
    assert!((held - quiet - 0.25).abs() < 1e-3, "the note arrives: {quiet} {held}");
    let wide = block(0.0, &[daw_host::Event { wide_cents: 6000, frame: 0, data: [0xE1, 127, 127] }]);
    assert!((wide - held - 0.60).abs() < 1e-3, "native tuning goes beyond the MIDI wheel: {held} {wide}");
    let up = 8192 + 8192 / 4;
    let bent = block(0.0, &[daw_host::Event { wide_cents: 0, frame: 0, data: [0xE1, (up & 0x7F) as u8, (up >> 7) as u8] }]);
    assert!((bent - held - 0.12).abs() < 1e-3, "a 12 semitone bend on its channel tunes its note: {held} {bent}");
    let off = block(0.0, &[daw_host::Event { wide_cents: 0, frame: 0, data: [0x81, 60, 0] }]);
    assert!((off - quiet - 0.12).abs() < 1e-3, "{off}");
    let level = block(0.1, &[]) - off;
    let loud = block(0.1, &[daw_host::Event { wide_cents: 0, frame: 0, data: [0xB0, 7, 127] }]) - off;
    assert!(loud > level * 3.0, "MIDI volume turns the gain up through the plugin's mapping: {level} {loud}");
}

#[test]
fn vst3_notes_expression_and_controllers() {
    vst3_notes(false);
}

#[test]
fn vst3_notes_expression_and_controllers_in_its_own_process() {
    vst3_notes(true);
}

#[cfg(feature = "vst2")]
#[test]
fn vst2_round_trip() {
    exercise(Format::Vst2, false);
}

#[cfg(feature = "vst2")]
#[test]
fn vst2_round_trip_in_its_own_process() {
    exercise(Format::Vst2, true);
}

#[cfg(feature = "vst3")]
#[test]
fn vst3_round_trip() {
    exercise(Format::Vst3, false);
}

#[cfg(feature = "vst3")]
#[test]
fn vst3_round_trip_in_its_own_process() {
    exercise(Format::Vst3, true);
}

#[test]
fn a_plugin_whose_process_dies_is_passed_over_dry() {
    let path = installed(Format::Clap, "-crash");
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut plugin = open(&info, true);
    plugin.set(0, -20.0);
    let mut audio = start(&mut plugin, 48_000.0, 256);
    assert!((run(&mut audio, 1.0) - 0.1).abs() < 0.01);
    assert!(!plugin.crashed());
    kill(plugin.process_id().expect("it has a process"));
    let started = std::time::Instant::now();
    while !plugin.crashed() {
        assert!(started.elapsed().as_secs() < 10, "the host never noticed");
        plugin.idle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    audio.set_patience(std::time::Duration::from_millis(50));
    assert_eq!(run(&mut audio, 1.0), 1.0, "the sound goes past it untouched");
    let mut r = info.reference();
    assert!(plugin.capture(&mut r).is_err(), "and saying so beats saving nothing");
}

fn kill(pid: u32) {
    #[cfg(windows)]
    let status = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
    #[cfg(unix)]
    let status = std::process::Command::new("kill").args(["-9", &pid.to_string()]).output();
    assert!(status.unwrap().status.success());
}

#[test]
fn a_missing_plugin_says_why() {
    let info = daw_host::PluginInfo { format: Format::Clap, id: "nope".into(), name: "Nope".into(), vendor: String::new(), version: String::new(), path: Path::new("does/not/exist.clap").into(), instrument: false };
    assert!(load(&info).is_err());
}

#[test]
fn a_rescan_only_checks_new_or_changed_files() {
    let dir = scratch("update");
    let first = dir.join("One.clap");
    std::fs::copy(library(), &first).unwrap();
    let checked = std::cell::RefCell::new(Vec::new());
    let describe = |f: Format, p: &Path| {
        if !p.starts_with(&dir) {
            return Ok(Vec::new());
        }
        checked.borrow_mut().push(p.to_path_buf());
        daw_host::describe(f, p)
    };
    let extra = [dir.clone()];
    let known = daw_host::update(&Default::default(), &extra, describe);
    assert_eq!(checked.take(), std::slice::from_ref(&first));
    assert!(known.plugins.iter().any(|p| p.path == first));

    let again = daw_host::update(&known, &extra, describe);
    assert!(checked.take().is_empty(), "nothing changed, so nothing is loaded");
    assert_eq!(again.plugins, known.plugins);

    let second = dir.join("Two.clap");
    std::fs::copy(library(), &second).unwrap();
    let junk = dir.join("Broken.clap");
    std::fs::write(&junk, b"not a plugin").unwrap();
    let grown = daw_host::update(&again, &extra, describe);
    let mut seen = checked.take();
    seen.sort();
    assert_eq!(seen, [junk.clone(), second.clone()]);
    assert!(grown.failed.iter().any(|f| f.path == junk));

    let settled = daw_host::update(&grown, &extra, describe);
    assert!(checked.take().is_empty(), "a file that failed isn't retried until it changes");
    assert!(settled.failed.iter().any(|f| f.path == junk));

    std::fs::write(&junk, b"still not a plugin").unwrap();
    std::fs::remove_file(&first).unwrap();
    let after = daw_host::update(&settled, &extra, describe);
    assert_eq!(checked.take(), [junk]);
    assert!(!after.plugins.iter().any(|p| p.path == first), "a removed file drops out");
    assert!(after.plugins.iter().any(|p| p.path == second));
}

/// A plugin's editor sits in the app's window, shows where it's placed, and moves out into a
/// window of its own and back.
#[cfg(windows)]
#[test]
fn a_clap_editor_embeds_in_the_app_window_and_pops_out() {
    for apart in [false, true] {
        editor_round_trip(apart);
    }
}

#[cfg(windows)]
fn editor_round_trip(apart: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let path = installed(Format::Clap, "-embed");
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut plugin = open(&info, apart);
    let app = unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let app = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, -32000, -32000, 800, 600, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        ShowWindow(app, SW_SHOWNOACTIVATE);
        app
    };
    assert!(plugin.can_embed());
    assert_eq!(plugin.embed_editor().unwrap(), (320, 200));
    assert_eq!(plugin.embedded_size(), Some((320, 200)));
    assert!(!plugin.editor_open(), "embedded isn't its own window");
    plugin.place_editor(Some(daw_host::Place { x: 10, y: 10, clip: [10, 10, 320, 120] }));
    plugin.idle();
    // Space goes to the editor's native child. The app may own its message
    // queue or the isolated plugin worker may own it.
    unsafe {
        let clip = GetWindow(app, GW_CHILD);
        let inner = GetWindow(clip, GW_CHILD);
        let child = GetWindow(inner, GW_CHILD);
        assert!(!child.is_null());
        assert_ne!(PostMessageW(child, WM_KEYDOWN, 0x20, 0), 0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            plugin.idle();
            if daw_host::take_editor_space() { break; }
            assert!(std::time::Instant::now() < deadline, "editor Space did not reach the transport, apart={apart}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    plugin.open_editor("Test Gain").unwrap();
    assert!(!plugin.sync_editor_bypass(true));
    plugin.idle();
    assert!(!plugin.sync_editor_bypass(false));
    assert!(plugin.toggle_editor_pin().unwrap());
    assert!(!plugin.toggle_editor_pin().unwrap());
    assert_eq!(plugin.embedded_size(), None, "it left the app's window");
    assert!(plugin.editor_open());
    assert!(plugin.embed_editor().is_err(), "it stays in its own window while that's open");
    plugin.close_editor();
    assert_eq!(plugin.embed_editor().unwrap(), (320, 200), "and comes back once it's closed");
    drop(plugin);
    unsafe { DestroyWindow(app) };
}

#[cfg(windows)]
#[test]
fn a_separate_process_editor_pins_without_reopening() {
    let path = installed(Format::Clap, "-pin-apart");
    let info = daw_host::describe(Format::Clap, &path).unwrap().remove(0);
    let mut plugin = open(&info, true);
    plugin.open_editor("Pin test").unwrap();
    assert!(plugin.toggle_editor_pin().unwrap());
    assert!(!plugin.toggle_editor_pin().unwrap());
    assert!(plugin.editor_open());
    plugin.close_editor();
    assert!(!plugin.editor_open());
}

/// A change the audio thread works out lands on its own frame: the gain drops from 0 to -60 dB
/// at frame 100 of a block, in the value the format's audio half takes, and the host's side
/// of handing it over doesn't allocate.
fn timed(format: Format, apart: bool) {
    let path = installed(format, if apart { "-timed-apart" } else { "-timed" });
    let info = daw_host::describe(format, &path).unwrap().remove(0);
    let mut plugin = open(&info, apart);
    let (index, gain, to_audio) = plugin.audio_target(0).expect("the gain");
    assert_eq!(index, 0);
    assert_eq!(matches!(to_audio, daw_host::AudioValue::Normalized { .. }), format == Format::Vst3, "only VST3 takes values from 0 to 1 from the host");
    let mut p = start(&mut plugin, 48_000.0, 512);
    plugin.set(0, if format == Format::Vst2 { 60.0 / 72.0 } else { 0.0 });
    plugin.settle();
    run(&mut p, 1.0);
    let mut buf = vec![1.0f32; 256 * 2];
    guarded(|| {
        assert!(p.schedule(daw_host::ParamPoint { frame: 100, id: 0, value: to_audio.of(gain.min) }));
        p.process(&mut buf, &[]);
    });
    assert!((buf[99 * 2] - 1.0).abs() < 1e-3, "{format:?}: still 0 dB before: {}", buf[99 * 2]);
    assert!((buf[100 * 2] - 0.001).abs() < 1e-4, "{format:?}: -60 dB from frame 100: {}", buf[100 * 2]);
    assert!((buf[255 * 2 + 1] - 0.001).abs() < 1e-4);
    assert!((run(&mut p, 1.0) - 0.001).abs() < 1e-4, "{format:?}: and it stays there");
    if format == Format::Vst3 {
        // Duplicate boundaries must not generate zero-length calls. Keep a
        // one-frame pulse even when the last change ends the block.
        buf.fill(1.0);
        guarded(|| {
            for (frame, value) in [(127, 0.0), (127, 0.0), (128, gain.min), (255, 0.0)] {
                assert!(p.schedule_step(daw_host::ParamPoint { frame, id: 0, value: to_audio.of(value) }));
            }
            p.process(&mut buf, &[]);
        });
        for (i, &sample) in buf.iter().enumerate() {
            let expected = if matches!(i / 2, 127 | 255) { 1.0 } else { 0.001 };
            assert!((sample - expected).abs() < 1e-4, "sample {i} was {sample}");
        }
    }
}

#[test]
fn clap_parameter_changes_land_on_their_frame() {
    timed(Format::Clap, false);
}

#[test]
fn clap_parameter_changes_land_on_their_frame_in_its_own_process() {
    timed(Format::Clap, true);
}

#[cfg(feature = "vst3")]
#[test]
fn vst3_parameter_changes_land_on_their_frame() {
    timed(Format::Vst3, false);
}

#[cfg(feature = "vst3")]
#[test]
fn vst3_parameter_changes_land_on_their_frame_in_its_own_process() {
    timed(Format::Vst3, true);
}

#[cfg(feature = "vst2")]
#[test]
fn vst2_parameter_changes_split_the_block_where_they_fall() {
    timed(Format::Vst2, false);
}
