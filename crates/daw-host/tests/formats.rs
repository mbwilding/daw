//! Loads the test gain plugin in each format and checks the whole round: describe, parameters,
//! processing, saving to the project's readable form and restoring.

use daw_host::{Format, load};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static BUILD: Mutex<Option<PathBuf>> = Mutex::new(None);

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
    let dir = std::env::temp_dir().join("daw-host-tests").join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The test plugin installed as a format would be.
fn installed(format: Format) -> PathBuf {
    let dir = scratch(&format!("{format:?}"));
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
    p.process(&mut buf, &[]);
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

fn exercise(format: Format) {
    let (db, mode, range) = scale(format);
    let path = installed(format);
    let found = daw_host::describe(format, &path).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let info = &found[0];
    assert_eq!(info.name, "Test Gain");
    assert_eq!(info.format, format);
    assert_eq!(daw_host::candidates(format, &[path.parent().unwrap().to_path_buf()]), vec![path.clone()]);

    let mut plugin = load(info).unwrap();
    assert_eq!(plugin.names(), ["Gain", "Mode"]);
    let gain = plugin.params()[0].clone();
    assert_eq!((gain.min, gain.max), range);
    assert_eq!(plugin.params()[1].steps, 2);

    plugin.set(0, db(-6.0));
    plugin.set(1, mode(2.0));
    assert_eq!(plugin.text(0), "-6.0 dB");
    assert_eq!(plugin.text(1), "Hot");

    let mut audio = plugin.activate(48_000.0, 256).unwrap();
    assert!((run(&mut audio, 1.0) - 0.501).abs() < 0.01);
    assert!(plugin.keyed() && audio.keyed(), "the sidechain input is found");
    let mut buf = vec![1.0; 128];
    audio.process_keyed(&mut buf, &[], Some(&[0.25; 128]));
    assert!((buf[64] - 0.751).abs() < 0.01, "the key reaches the sidechain: {}", buf[64]);
    assert!((run(&mut audio, 1.0) - 0.501).abs() < 0.01, "and leaves with it");
    assert_eq!((plugin.extra_pairs(), audio.extra_pairs()), (1, 1), "outputs 3 and 4 are found");
    assert!(audio.extra(0).unwrap()[..128].iter().all(|&v| (v - 1.0).abs() < 1e-6), "and carry the dry input");

    plugin.set(0, db(-20.0));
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
    let mut again = load(info).unwrap();
    again.restore(back.plugin.as_ref().unwrap()).unwrap();
    assert!(close(again.values()[0], db(-20.0)) && close(again.values()[1], mode(2.0)), "{:?}", again.values());

    let edited = yaml.replace(&format!("Gain: {}", saved[0]), &format!("Gain: {}", db(-12.0)));
    assert_ne!(edited, yaml);
    let back: daw_core::FxSlot = serde_yaml_ng::from_str(&edited).unwrap();
    let mut third = load(info).unwrap();
    third.restore(back.plugin.as_ref().unwrap()).unwrap();
    assert!(close(third.values()[0], db(-12.0)), "an edited parameter in the file wins over the saved state");
    let mut audio = third.activate(44_100.0, 64).unwrap();
    assert!((run(&mut audio, 1.0) - 0.251).abs() < 0.01);

    slot.plugin.as_mut().unwrap().params.0.clear();
    let mut fourth = load(info).unwrap();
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
    exercise(Format::Clap);
}

#[cfg(feature = "vst2")]
#[test]
fn vst2_round_trip() {
    exercise(Format::Vst2);
}

#[cfg(feature = "vst3")]
#[test]
fn vst3_round_trip() {
    exercise(Format::Vst3);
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
