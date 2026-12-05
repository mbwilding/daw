//! A JS effect through the same round as every other format: describe, parameters,
//! processing with MIDI and the transport, saving to the project's form and restoring.

use daw_host::{Event, Format, Transport};
use std::path::PathBuf;

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const EFFECT: &str = "desc:Test Gain\n\
    //author: Tester\n\
    slider1:0<-60,12,0.1>Gain (dB)\n\
    slider2:1<0,2,1{Up,Down,Off}>Shift\n\
    slider3:0<0,1000,1>-Count\n\
    @init\ncount = 0; seen = 0;\n\
    @slider\ng = 10 ^ (slider1 / 20);\n\
    @block\nslider3 += 1;\nt = tempo;\n\
    while (midirecv(o, a, b, c)) (slider2 < 2 ? b += slider2 == 0 ? 12 : -12; midisend(o, a, b, c); seen += 1);\n\
    @sample\nspl0 *= g;\nspl1 *= g * (t == 90 ? 1 : 0);\n\
    @serialize\nfile_var(0, seen);\n";

fn installed(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("daw-host-tests").join(format!("js-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test_gain.jsfx");
    std::fs::write(&path, EFFECT).unwrap();
    path
}

#[test]
fn a_js_effect_runs_saves_and_restores() {
    let path = installed("round");
    let info = daw_host::describe(Format::Js, &path).unwrap().pop().unwrap();
    assert_eq!((info.id.as_str(), info.name.as_str(), info.vendor.as_str()), ("test_gain.jsfx", "Test Gain", "Tester"));
    let mut p = daw_host::load(&info).unwrap();
    assert_eq!(p.names(), ["Gain (dB)", "Shift", "Count"]);
    assert!(p.params()[2].hidden);
    assert_eq!((p.params()[1].steps, p.text(1).as_str()), (2, "Down"));
    let gain = p.names().iter().position(|n| n == "Gain (dB)").unwrap();
    p.set(gain, -6.0);
    assert_eq!(p.text(gain), "-6.0");
    let mut run = p.activate(48000.0, 64, 2).unwrap();
    let mut buf = vec![0.5f32; 128];
    run.set_transport(&Transport { tempo: 90.0, playing: true, ..Transport::default() });
    let events = [Event { frame: 2, data: [0x90, 60, 100] }];
    assert_no_alloc::assert_no_alloc(|| run.process(&mut buf, &events));
    assert!((buf[0] - 0.5 * 0.501).abs() < 0.001 && (buf[1] - buf[0]).abs() < 1e-6, "{:?}", &buf[..2]);
    assert_eq!(run.midi_out(), Some(&[Event { frame: 2, data: [0x90, 48, 100] }][..]));
    p.idle();
    assert_eq!(p.values()[2], 1.0, "a slider the code moves is heard on the main thread");
    let mut r = info.reference();
    p.capture(&mut r).unwrap();
    assert_eq!(r.params.get("Gain (dB)"), Some(-6.0));
    assert!(r.params.get("Count").is_none(), "hidden sliders stay out of the named values");
    let sliders = String::from_utf8(r.state["sliders"].to_bytes().unwrap()).unwrap();
    assert!(sliders.contains("slider3=1\n"), "{sliders}");
    for _ in 0..50 {
        assert_no_alloc::assert_no_alloc(|| run.process(&mut buf, &[]));
        p.idle();
        p.capture(&mut r).unwrap();
        if r.state.get("serialize").and_then(|b| b.to_bytes().ok()).is_some_and(|b| b == 1f32.to_le_bytes()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert_eq!(r.state["serialize"].to_bytes().unwrap(), 1f32.to_le_bytes(), "@serialize's state comes back from the audio thread");
    let text = daw_core::yaml::to_string(&r).unwrap();
    let back: daw_core::PluginRef = serde_yaml_ng::from_str(&text).unwrap();
    let mut q = daw_host::load(&info).unwrap();
    q.restore(&back).unwrap();
    assert_eq!(q.values()[gain], -6.0);
    let mut run2 = q.activate(48000.0, 64, 2).unwrap();
    let mut buf = vec![0.5f32; 8];
    run2.process(&mut buf, &[]);
    assert!((buf[0] - 0.5 * 0.501).abs() < 0.001);
    let mut s = info.reference();
    q.capture(&mut s).unwrap();
    assert_eq!(s.state["serialize"].to_bytes().unwrap(), 1f32.to_le_bytes(), "restoring ran @serialize with the saved state");
    run.stop();
    run2.stop();
}

#[test]
fn its_pins_say_how_many_channels_it_takes() {
    let dir = std::env::temp_dir().join("daw-host-tests").join(format!("js-pins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wide = dir.join("wide");
    std::fs::write(&wide, "desc:Wide
in_pin:1
in_pin:2
in_pin:3
in_pin:4
out_pin:1
out_pin:2
out_pin:3
out_pin:4
@sample
spl2 *= 2;
spl3 = num_ch / 10;
").unwrap();
    let plain = dir.join("plain");
    std::fs::write(&plain, "desc:Plain
@sample
spl0 = 0;
spl2 = 1;
").unwrap();
    let run = |path: &std::path::Path| {
        let info = daw_host::describe(Format::Js, path).unwrap().pop().unwrap();
        let mut p = daw_host::load(&info).unwrap();
        let mut proc = p.activate(48000.0, 64, 4).unwrap();
        let mut buf = vec![0.5f32; 16];
        let mut pairs = [vec![0.25f32; 16]];
        assert_no_alloc::assert_no_alloc(|| proc.process_wide(&mut buf, &mut pairs, &[], daw_host::Key::None));
        proc.stop();
        (proc.width(), buf[0], pairs[0][0], pairs[0][1])
    };
    assert_eq!(run(&wide), (4, 0.5, 0.5, 0.4));
    assert_eq!(run(&plain), (2, 0.0, 0.25, 0.25), "a stereo effect leaves 3/4 alone");
}

#[test]
fn its_drawing_sees_the_running_effect_and_moves_its_sliders() {
    let dir = std::env::temp_dir().join("daw-host-tests").join(format!("js-gfx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("meter");
    std::fs::write(&path, "desc:Meter\nslider1:0<0,1,0.01>Mix\n@init\nbuf = 1000;\n@block\nbuf[3] = 0.5;\nseen = slider1;\n@gfx 40 10\ngfx_set(1, 1, 1);\ngfx_rect(0, 0, buf[3] * gfx_w, gfx_h);\nmouse_cap & 1 ? (slider1 = mouse_x / gfx_w; sliderchange(slider1));\n").unwrap();
    let info = daw_host::describe(Format::Js, &path).unwrap().pop().unwrap();
    let mut p = daw_host::load(&info).unwrap();
    let mut run = p.activate(48000.0, 64, 2).unwrap();
    let mut buf = vec![0.0f32; 128];
    let mut rgba = Vec::new();
    let g = p.gfx().expect("it draws");
    assert_eq!((g.size(), g.hz()), ((40, 10), 30));
    g.frame(40, 10, &daw_host::GfxInput::default(), &mut rgba);
    assert_eq!(rgba.len(), 40 * 10 * 4);
    assert_eq!(rgba[..4], [0, 0, 0, 255], "nothing from the audio side yet");
    for _ in 0..20 {
        assert_no_alloc::assert_no_alloc(|| run.process(&mut buf, &[]));
        p.gfx().unwrap().frame(40, 10, &daw_host::GfxInput::default(), &mut rgba);
    }
    assert_eq!((rgba[19 * 4], rgba[20 * 4]), (255, 0), "half the width, from memory the audio thread wrote");
    p.gfx().unwrap().frame(40, 10, &daw_host::GfxInput { x: 30.0, y: 5.0, cap: daw_host::mouse_cap::LEFT, ..Default::default() }, &mut rgba);
    p.idle();
    assert_eq!(p.values()[0], 0.75, "a slider the drawing moves is the plugin's parameter");
    assert_no_alloc::assert_no_alloc(|| run.process(&mut buf, &[]));
    run.stop();
}

#[test]
fn a_broken_effect_says_where() {
    let dir = std::env::temp_dir().join("daw-host-tests").join(format!("js-broken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("broken");
    std::fs::write(&path, "desc:Broken\n@init\nx = 1;\ny = (2 +;\n").unwrap();
    let info = daw_host::describe(Format::Js, &path).unwrap().pop().unwrap();
    let e = daw_host::load(&info).err().unwrap();
    assert!(e.0.contains("line 4"), "{e}");
}

#[test]
fn the_catalog_finds_js_effects_in_its_folders() {
    let path = installed("scan");
    let dir = path.parent().unwrap().to_path_buf();
    std::fs::write(dir.join("notes.txt"), "nothing here").unwrap();
    std::fs::write(dir.join("lib.jsfx-inc"), "desc:not listed\n@init\n").unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub").join("other"), "desc:Other One\n@sample\n").unwrap();
    let found = daw_host::candidates(Format::Js, std::slice::from_ref(&dir));
    let mut names: Vec<String> = found.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["other", "test_gain.jsfx"]);
}

#[test]
#[ignore = "needs REAPER installed"]
fn reapers_effects_are_listed_and_load() {
    let plugins = daw_host::candidates(Format::Js, &daw_host::search_paths(Format::Js)).iter().flat_map(|p| daw_host::describe(Format::Js, p).unwrap()).collect();
    let catalog = daw_host::Catalog { plugins, ..Default::default() };
    let js: Vec<_> = catalog.plugins.iter().collect();
    println!("{} JS effects listed", js.len());
    let volume = js.iter().find(|p| p.id == "utility/volume").expect("utility/volume");
    let mut p = daw_host::load(volume).unwrap();
    assert!(!p.names().is_empty());
    assert!(catalog.resolve(Format::Js, &daw_core::PluginRef::new("Utility/Volume", "", None)).is_some());
    let mut run = p.activate(48000.0, 64, 2).unwrap();
    let mut buf = vec![0.5f32; 128];
    assert_no_alloc::assert_no_alloc(|| run.process(&mut buf, &[]));
    run.stop();
}
