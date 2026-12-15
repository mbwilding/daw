//! The plugins as a host sees them: loaded by daw's own host from the built library, each one
//! listed with its parameters, sounding as the app's built-in does, and keeping its settings.

use daw_host::{Format, Plugin, Processor};
use daw_plugins::effect::{Kind, kind_by_id, kinds};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static BUILD: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The plugin library, built for this profile.
fn library() -> PathBuf {
    let mut built = BUILD.lock().unwrap();
    if let Some(p) = built.as_ref() {
        return p.clone();
    }
    let release = !cfg!(debug_assertions);
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let mut cmd = std::process::Command::new(env!("CARGO"));
    cmd.args(["build", "--locked", "-p", "daw-plugins"]).current_dir(env!("CARGO_MANIFEST_DIR"));
    if release {
        cmd.arg("--release");
    }
    assert!(cmd.status().unwrap().success(), "couldn't build the plugins");
    let name = if cfg!(windows) { "daw_plugins.dll" } else if cfg!(target_os = "macos") { "libdaw_plugins.dylib" } else { "libdaw_plugins.so" };
    let path = target.join(if release { "release" } else { "debug" }).join(name);
    *built = Some(path.clone());
    path
}

/// The library installed as `format` would be.
fn installed(format: Format) -> PathBuf {
    let dir = daw_core::scratch::path(&format!("daw-plugins-{format:?}"));
    let lib = library();
    let path = dir.join(if format == Format::Vst3 { "daw.vst3" } else { "daw.clap" });
    let binary = if cfg!(target_os = "macos") {
        path.join("Contents/MacOS/daw")
    } else if format == Format::Vst3 {
        let arch = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "aarch64") => "arm64-win/daw.vst3",
            ("windows", "x86") => "x86-win/daw.vst3",
            ("windows", _) => "x86_64-win/daw.vst3",
            (_, "aarch64") => "aarch64-linux/daw.so",
            _ => "x86_64-linux/daw.so",
        };
        path.join("Contents").join(arch)
    } else {
        path.clone()
    };
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    std::fs::copy(lib, binary).unwrap();
    path
}

fn load(format: Format, kind: &Kind) -> Plugin {
    let found = daw_host::describe(format, &installed(format)).unwrap();
    let info = found.iter().find(|p| p.name == kind.name).unwrap_or_else(|| panic!("{} is listed", kind.name));
    daw_host::load(info).expect("it loads")
}

/// A second of a loud tone with a quiet one under it, interleaved stereo, in blocks.
fn tone() -> Vec<f32> {
    (0..48_000).flat_map(|i| {
        let t = i as f32 / 48_000.0;
        let s = (t * 220.0 * std::f32::consts::TAU).sin() * 0.9 + (t * 3_000.0 * std::f32::consts::TAU).sin() * 0.1;
        [s, s * 0.8]
    }).collect()
}

fn run(p: &mut Processor, input: &[f32]) -> Vec<f32> {
    let mut out = input.to_vec();
    for block in out.chunks_mut(256 * 2) {
        p.process(block, &[]);
    }
    out
}

/// Set the plugin's parameters by name, then let a few silent blocks pass so the switches
/// and choices, applied off the audio thread, are in.
fn settle(p: &mut Processor) {
    for _ in 0..12 {
        run(p, &vec![0.0; 256 * 2]);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    run(p, &vec![0.0; WARM * 2]);
}

/// Frames of silence an effect hears before it's compared, long enough for a neural capture
/// to come to rest.
const WARM: usize = 48_000;

fn sounds_as_built_in(format: Format, id: &str, set: &[(&str, f64)]) {
    let kind = kind_by_id(id).unwrap();
    let mut plugin = load(format, kind);
    assert_eq!(plugin.names().len(), kind.params.len(), "{id}: every parameter is there");
    let mut values: Vec<f64> = kind.params.iter().map(|p| p.default).collect();
    for &(name, v) in set {
        let at = kind.params.iter().position(|p| p.name == name).unwrap_or_else(|| panic!("{id} has {name}"));
        let host = plugin.names().iter().position(|n| n == name).unwrap();
        plugin.set(host, v);
        values[at] = v;
    }
    let mut audio = plugin.activate(48_000.0, 256, 2).unwrap();
    settle(&mut audio);
    let heard = run(&mut audio, &tone());
    let reference = daw_plugins::effect::Shared::new(kind);
    for (k, &v) in values.iter().enumerate() {
        reference.set(k, v);
    }
    let mut fx = reference.build(&reference.settings(), 48_000.0);
    for block in vec![0.0; (12 * 256 + WARM) * 2].chunks_mut(256 * 2) {
        fx.process(block);
    }
    let mut want = tone();
    for block in want.chunks_mut(256 * 2) {
        fx.process(block);
    }
    let worst = heard.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "{format:?} {id}: as the built-in, but out by {worst}");
    if matches!(id, "rs.daw.cab" | "rs.daw.tuner") {
        assert_eq!(heard, tone(), "{id} passes audio through");
    } else {
        assert!(heard.iter().zip(&tone()).any(|(a, b)| (a - b).abs() > 1e-3), "{format:?} {id}: and it does something");
    }
    audio.stop();
    drop(audio);
    plugin.deactivate().unwrap();
}

fn keeps_its_settings(format: Format) {
    let kind = kind_by_id("rs.daw.limiter").unwrap();
    let mut plugin = load(format, kind);
    let at = |p: &Plugin, name: &str| p.names().iter().position(|n| n == name).unwrap();
    let (style, ceiling) = (at(&plugin, "Style"), at(&plugin, "Ceiling"));
    plugin.set(style, 2.0);
    plugin.set(ceiling, -2.5);
    let mut r = daw_core::PluginRef::new(&kind.id, daw_plugins::VENDOR, None);
    plugin.capture(&mut r).unwrap();
    let mut again = load(format, kind);
    again.restore(&r).unwrap();
    assert_eq!((again.values()[style], again.values()[ceiling]), (2.0, -2.5), "{format:?}");
    assert_eq!(again.text(style), "Dynamic");
}

fn listed(format: Format) {
    let found = daw_host::describe(format, &installed(format)).unwrap();
    let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, kinds().iter().map(|k| k.name).collect::<Vec<_>>(), "{format:?}");
}

#[test]
fn tone_generator_runs_on_silent_input_in_both_formats() {
    let kind = kind_by_id("rs.daw.tonegenerator").unwrap();
    for format in [Format::Clap, Format::Vst3] {
        let mut plugin = load(format, kind);
        let frequency = plugin.names().iter().position(|name| name == "Freq").unwrap();
        plugin.set(frequency, 440.0);
        let mut audio = plugin.activate(48_000.0, 256, 2).unwrap();
        settle(&mut audio);
        let output = run(&mut audio, &vec![0.0; 48_000 * 2]);
        let left: Vec<_> = output.iter().step_by(2).copied().collect();
        let cycles = left.windows(2).filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0).count();
        assert!((439..=441).contains(&cycles), "{format:?} generated {cycles} Hz");
        let peak = left.iter().copied().map(f32::abs).fold(0.0, f32::max);
        assert!((peak - 10_f32.powf(-18.0 / 20.0)).abs() < 0.001, "{format:?} peak {peak}");
        audio.stop();
        drop(audio);
        plugin.deactivate().unwrap();
    }
}

fn sound(format: Format) {
    sounds_as_built_in(format, "rs.daw.limiter", &[("Gain", 9.0), ("Style", 2.0), ("Ceiling", -1.0)]);
    sounds_as_built_in(format, "rs.daw.compressor", &[("Threshold", -30.0), ("Ratio", 6.0)]);
    sounds_as_built_in(format, "rs.daw.eq", &[("Band 2", 1.0), ("Band 2 Gain", 9.0), ("Band 2 Freq", 3_000.0)]);
    sounds_as_built_in(format, "rs.daw.clipper", &[("Input", 9.0), ("Oversampling", 2.0)]);
    sounds_as_built_in(format, "rs.daw.amp", &[("Output", -6.0)]);
    sounds_as_built_in(format, "rs.daw.cab", &[]);
    sounds_as_built_in(format, "rs.daw.tuner", &[]);
}

/// A compressor keyed from its sidechain only once External sidechain is on.
fn keyed(format: Format) {
    let kind = kind_by_id("rs.daw.compressor").unwrap();
    let mut plugin = load(format, kind);
    let at = |p: &Plugin, name: &str| p.names().iter().position(|n| n == name).unwrap();
    plugin.set(at(&plugin, "Threshold"), -12.0);
    plugin.set(at(&plugin, "Ratio"), 20.0);
    let mut audio = plugin.activate(48_000.0, 256, 2).unwrap();
    settle(&mut audio);
    let sine = |amp: f32, hz: f32, at: usize| -> Vec<f32> { (0..256).flat_map(|i| [((at + i) as f32 / 48_000.0 * hz * std::f32::consts::TAU).sin() * amp; 2]).collect() };
    let level = |audio: &mut Processor| {
        let mut rms = 0.0f32;
        for b in 0..100 {
            let mut buf = sine(0.1, 440.0, b * 256);
            audio.process_keyed(&mut buf, &[], Some(&sine(0.9, 100.0, b * 256)));
            rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
        }
        rms
    };
    assert!(plugin.keyed() && audio.keyed(), "{format:?}: the host finds the sidechain");
    let own = level(&mut audio);
    plugin.set(at(&plugin, "External sidechain"), 1.0);
    settle(&mut audio);
    let keyed = level(&mut audio);
    assert!(own > 0.06 && keyed < own * 0.5, "{format:?}: a quiet signal passes on its own ({own}) and ducks under a loud key ({keyed})");
}

/// The editor opens inside the host's window and draws there: dark, with its text on it.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn draws_its_editor(format: Format) {
    let kind = kind_by_id("rs.daw.limiter").unwrap();
    let mut plugin = load(format, kind);
    let ceiling = plugin.names().iter().position(|n| n == "Ceiling").unwrap();
    plugin.set(ceiling, -2.5);
    let pic = plugin.picture_hidden(std::time::Duration::from_millis(1500)).unwrap_or_else(|e| panic!("{format:?}: {e}"));
    let (w, h) = (pic.width as f32, pic.height as f32);
    assert!((w / h - 920.0 / 600.0).abs() < 0.02, "{format:?}: {w}x{h}");
    let px = |x: u32, y: u32| &pic.rgba[((y * pic.width + x) * 4) as usize..][..3];
    let corner = px(pic.width - 2, pic.height - 2);
    assert!(corner.iter().all(|&c| c < 50) && corner.iter().map(|&c| c as u32).sum::<u32>() > 20, "{format:?}: the background is rune's, {corner:?}");
    let bright = pic.rgba.as_chunks::<4>().0.iter().filter(|p| p[..3].iter().all(|&c| c > 180)).count();
    assert!(bright > 200, "{format:?}: there's text, {bright} bright pixels");
}

/// An editor shown in a visible window, then closed, and the library unloaded: nothing rune left
/// running in it may crash.
#[cfg(windows)]
fn unloads_after_showing_its_editor(format: Format) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let app = unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let app = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, -32000, -32000, 800, 600, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        ShowWindow(app, SW_SHOWNOACTIVATE);
        app
    };
    let mut plugin = load(format, kind_by_id("rs.daw.limiter").unwrap());
    plugin.embed_editor().unwrap_or_else(|e| panic!("{format:?}: {e}"));
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(500) {
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    plugin.unembed_editor();
    drop(plugin);
    std::thread::sleep(std::time::Duration::from_millis(1000));
    unsafe { DestroyWindow(app) };
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
#[test]
fn plugins_draw_their_editors_in_the_hosts_window() {
    if cfg!(unix) && std::env::var_os("DISPLAY").is_none() {
        assert!(std::env::var_os("DAW_X11_TEST_STRICT").is_none(), "no X display");
        return;
    }
    // On Linux the editors run from the host's main thread run loop, and daw's host takes the
    // first thread to load a plugin as its main one: draw in a process of its own.
    if cfg!(unix) && std::env::var_os("DAW_DRAW_ALONE").is_none() {
        let me = std::env::current_exe().unwrap();
        let alone = std::process::Command::new(me).args(["plugins_draw_their_editors_in_the_hosts_window", "--exact", "--nocapture"]).env("DAW_DRAW_ALONE", "1").status().unwrap();
        assert!(alone.success(), "the editors drew in a process of their own");
        return;
    }
    draws_its_editor(Format::Clap);
    draws_its_editor(Format::Vst3);
}

#[cfg(windows)]
#[test]
fn plugins_unload_safely_after_showing_their_editors() {
    unloads_after_showing_its_editor(Format::Clap);
    unloads_after_showing_its_editor(Format::Vst3);
}

#[test]
fn every_built_in_is_listed_as_a_plugin() {
    listed(Format::Clap);
    listed(Format::Vst3);
}

#[test]
fn clap_plugins_sound_as_the_built_ins() {
    sound(Format::Clap);
}

#[test]
fn vst3_plugins_sound_as_the_built_ins() {
    sound(Format::Vst3);
}

#[test]
fn plugins_keep_their_settings() {
    keeps_its_settings(Format::Clap);
    keeps_its_settings(Format::Vst3);
}

#[test]
fn a_sidechain_keys_the_compressor_once_asked() {
    keyed(Format::Clap);
    keyed(Format::Vst3);
}

