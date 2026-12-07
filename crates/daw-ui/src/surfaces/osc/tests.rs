use super::packet::{self, Arg};
use super::*;
use crate::app::State;
use crate::surfaces::komplete_kontrol::tests::tracks;
use crate::surfaces::midi_port::{Device, Event};
use crate::views::menus::{Cmd, run};

fn cmd(s: &mut State, id: &str) {
    run(s, Cmd::parse(id).unwrap_or_else(|| panic!("{id} is a command")));
}

fn device(s: &State, id: u32) -> &Device {
    &s.surfaces.devices.iter().find(|(d, _)| *d == id).expect("the surface's device").1
}

fn msg(address: &str, arg: Option<Arg>) -> Vec<u8> {
    let mut m = Vec::new();
    packet::write(&mut m, address, arg);
    m
}

/// What was sent, as (address, first argument as text).
fn read(sent: &[Vec<u8>]) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for p in sent {
        packet::each(p, &mut |m| {
            let v = match m.first() {
                Some(Arg::Str(s)) => s.to_string(),
                Some(a) => format!("{}", a.number().unwrap_or(f32::NAN)),
                None => String::new(),
            };
            all.push((m.address.to_string(), v));
        });
    }
    all
}

fn value(sent: &[(String, String)], address: &str) -> Option<String> {
    sent.iter().rev().find(|(a, _)| a == address).map(|(_, v)| v.clone())
}

/// A project of `n` tracks with an OSC surface open on the built-in pattern, and what it sent.
fn connected(n: usize) -> (State, u32, Vec<(String, String)>) {
    let mut s = tracks(n);
    cmd(&mut s, "surface-add-osc");
    let id = s.settings.surfaces[0].id;
    s.surfaces_tick(0.0, 0.0);
    let _ = device(&s, id).events.send(Event::Opened);
    s.surfaces_tick(0.0, 0.0);
    let sent = read(&device(&s, id).take());
    (s, id, sent)
}

#[test]
fn an_osc_surface_shows_the_bank_and_answers_touchosc_style_addresses() {
    let (mut s, id, sent) = connected(3);
    assert!(s.surfaces.status(&s.settings.surfaces[0]).starts_with("Listening on UDP port 8000, feedback to the device that last sent, on port 9000"), "{}", s.surfaces.status(&s.settings.surfaces[0]));
    assert_eq!(value(&sent, "/track/1/name").as_deref(), Some("T1"));
    assert_eq!(value(&sent, "/track/3/name").as_deref(), Some("T3"));
    assert_eq!(value(&sent, "/track/4/name").as_deref(), Some(""), "slots past the last track are empty");
    assert_eq!(value(&sent, "/track/1/volume/str").as_deref(), Some("0.0 dB"));
    assert_eq!(value(&sent, "/track/2/number/str").as_deref(), Some("2"));
    assert_eq!(value(&sent, "/track/name").as_deref(), Some("T1"), "addresses without a place are the selected track");
    assert_eq!(value(&sent, "/master/volume/str").as_deref(), Some("0.0 dB"));
    assert_eq!(value(&sent, "/stop").as_deref(), Some("1"));
    s.surfaces_tick(0.1, 0.0);
    assert!(device(&s, id).take().is_empty(), "nothing changed, nothing sent");

    let b = s.project.tracks[1].id;
    device(&s, id).say(&msg("/track/2/mute", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.0, 0.0);
    assert!(s.project.track(b).unwrap().mute, "a mute switch mutes its slot's track");
    assert_eq!(value(&read(&device(&s, id).take()), "/track/2/mute").as_deref(), Some("1"), "and its state goes back");
    device(&s, id).say(&msg("/track/2/mute", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.1, 0.0);
    assert!(s.project.track(b).unwrap().mute, "a switch set to what it is changes nothing");
    device(&s, id).say(&msg("/track/2/mute/toggle", Some(Arg::Int(1))));
    s.surfaces_tick(1.2, 0.0);
    assert!(!s.project.track(b).unwrap().mute, "a toggle turns it over");

    let a = s.project.tracks[0].id;
    let undo = s.history.undo_label().map(str::to_string);
    device(&s, id).say(&msg("/track/1/volume", Some(Arg::Float(norm(-6.0)))));
    s.surfaces_tick(2.0, 0.0);
    assert!((s.project.track(a).unwrap().volume_db + 6.0).abs() < 0.05, "a fader at -6 dB's travel sets -6 dB: {}", s.project.track(a).unwrap().volume_db);
    assert_eq!(s.history.undo_label().map(str::to_string), undo, "no undo step while the fader moves");
    assert_eq!(value(&read(&device(&s, id).take()), "/track/1/volume/str").as_deref(), Some("-6.0 dB"));
    s.surfaces_tick(3.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Volume"), "one undo step once it rests");

    device(&s, id).say(&msg("/track/3/volume/db", Some(Arg::Float(-12.0))));
    device(&s, id).say(&msg("/track/pan", Some(Arg::Float(0.25))));
    s.surfaces_tick(3.1, 0.0);
    assert!((s.project.tracks[2].volume_db + 12.0).abs() < 1e-3, "a value address takes dB");
    assert!((s.project.track(a).unwrap().pan + 0.5).abs() < 1e-3, "the selected track's pan");

    device(&s, id).say(&msg("/repeat", Some(Arg::Float(1.0))));
    device(&s, id).say(&msg("/repeat", Some(Arg::Float(0.0))));
    s.surfaces_tick(4.0, 0.0);
    assert!(s.project.looping, "a press turns repeat on and its release does nothing");
    assert_eq!(value(&read(&device(&s, id).take()), "/repeat").as_deref(), Some("1"));

    let metronome = s.project.metronome;
    device(&s, id).say(&msg("/action/metronome", None));
    s.surfaces_tick(4.1, 0.0);
    assert_ne!(s.project.metronome, metronome, "an action address runs a command by its id");
    device(&s, id).say(&msg("/action", Some(Arg::Int(40364))));
    s.surfaces_tick(4.2, 0.0);
    assert_eq!(s.project.metronome, metronome, "or by REAPER's number for it");

    device(&s, id).say(&msg("/master/volume/db", Some(Arg::Float(-3.0))));
    device(&s, id).say(&msg("/master/mute/toggle", Some(Arg::Float(1.0))));
    s.surfaces_tick(4.3, 0.0);
    assert!((s.project.master.volume_db + 3.0).abs() < 1e-3 && s.project.master.mute, "the master's fader and mute");

    device(&s, id).say(&msg("/tempo/raw", Some(Arg::Float(90.0))));
    s.surfaces_tick(4.4, 0.0);
    assert!((s.project.tempo.bpm_at(0.0) - 90.0).abs() < 1e-6, "the tempo");
}

#[test]
fn banks_markers_and_the_focused_effect() {
    let (mut s, id, _) = connected(12);
    device(&s, id).say(&msg("/device/track/bank/+", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.0, 0.0);
    let sent = read(&device(&s, id).take());
    assert_eq!(value(&sent, "/track/1/name").as_deref(), Some("T9"), "the next bank");
    assert_eq!(value(&sent, "/device/track/bank/select").as_deref(), Some("2"));
    device(&s, id).say(&msg("/device/track/bank/select", Some(Arg::Int(1))));
    device(&s, id).say(&msg("/track/2/select", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.1, 0.0);
    assert_eq!(s.selected, Some(s.project.tracks[1].id), "back to the first bank, then its second track selected");

    s.edit("Marker", daw_core::Edit::InsertMarker { index: 0, marker: daw_core::Marker::new(4.0, "Verse") });
    device(&s, id).say(&msg("/marker/1", Some(Arg::Float(1.0))));
    s.surfaces_tick(2.0, 0.0);
    assert_eq!(s.cursor, 4.0, "going to marker 1");
    assert_eq!(value(&read(&device(&s, id).take()), "/time").as_deref(), Some("4"));
    device(&s, id).say(&msg("/time", Some(Arg::Float(1.5))));
    s.surfaces_tick(2.1, 0.0);
    assert_eq!(s.cursor, 1.5, "a time sets the edit cursor");

    let b = s.project.tracks[1].id;
    s.add_fx(Some(b), "Compressor");
    s.surfaces_tick(3.0, 0.0);
    let sent = read(&device(&s, id).take());
    assert_eq!(value(&sent, "/fx/name").as_deref(), Some("Compressor"));
    let name = value(&sent, "/fxparam/1/name").expect("the first parameter's name");
    assert!(!name.is_empty());
    let before = s.project.track(b).unwrap().fx[0].get_param(0).unwrap();
    device(&s, id).say(&msg("/fxparam/1/value", Some(Arg::Float(1.0))));
    s.surfaces_tick(3.1, 0.0);
    assert!(s.project.track(b).unwrap().fx[0].get_param(0).unwrap() > before, "a parameter's value moves it");
}

#[test]
fn a_pattern_of_our_own_or_read_from_reaper_decides_the_addresses() {
    let dir = daw_core::scratch::path("osc-pattern");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Phone.ReaperOSC");
    std::fs::write(&file, "PLAY t/transport/go\nTRACK_NAME s/strip/@/label\n").unwrap();
    let (mut s, id, _) = connected(2);
    let name = s.import_osc_pattern(id, &file).expect("it reads");
    assert_eq!(s.settings.surfaces[0].net.pattern.as_deref(), Some(name.as_str()));
    s.surfaces_tick(1.0, 0.0);
    let _ = device(&s, id).events.send(Event::Opened);
    s.surfaces_tick(1.1, 0.0);
    let sent = read(&device(&s, id).take());
    assert_eq!(value(&sent, "/strip/1/label").as_deref(), Some("T1"), "the new pattern's addresses: {sent:?}");
    assert!(value(&sent, "/track/1/name").is_none(), "and not the default's");
    let rows = (crate::views::prefs::PREFERENCES.iter().find(|p| p.name == "Control/OSC/web").unwrap().rows)(&s);
    assert!(rows.iter().any(|r| matches!(r, crate::views::prefs::Row::Field { id: f, value, .. } if *f == format!("surface-{id}-listen") && value == "8000")));
    cmd(&mut s, &format!("surface-{id}-pattern-default"));
    cmd(&mut s, &format!("surface-{id}-listen:9100"));
    cmd(&mut s, &format!("surface-{id}-host:192.168.1.20"));
    cmd(&mut s, &format!("surface-{id}-send:9001"));
    let c = &s.settings.surfaces[0];
    assert_eq!((c.net.pattern.clone(), c.listen(), c.net.host.as_deref(), c.send()), (None, 9100, Some("192.168.1.20"), 9001));
    cmd(&mut s, &format!("surface-{id}-host:"));
    assert_eq!(s.settings.surfaces[0].net.host, None, "an empty address replies to whoever sent");
}

#[test]
fn a_pattern_that_doesnt_read_says_so_and_uses_the_default() {
    let mut c = daw_core::control_surface::ControlSurface::new(1, daw_core::control_surface::SurfaceKind::Osc);
    c.net.pattern = Some("No such pattern".into());
    let osc = Osc::new(&c);
    assert!(osc.status().unwrap().contains("using the built-in pattern"));
    assert!(!osc.bindings.is_empty());
}

/// Send from the first track to the third, at -6 dB a quarter right.
fn with_send(s: &mut State) {
    let (a, c) = (s.project.tracks[0].id, s.project.tracks[2].id);
    let send = daw_core::TrackSend { level_db: -6.0, pan: 0.25, ..daw_core::TrackSend::new(c) };
    s.edit("Send", daw_core::Edit::PutSend { id: a, index: None, send: Box::new(send) });
}

#[test]
fn sends_receives_and_the_masters_outputs_go_both_ways() {
    let (mut s, id, first) = connected(3);
    with_send(&mut s);
    s.surfaces_tick(0.5, 0.0);
    let sent = [first, read(&device(&s, id).take())].concat();
    assert_eq!(value(&sent, "/track/1/send/1/name").as_deref(), Some("T3"), "a send is named for the track it goes to: {sent:?}");
    assert_eq!(value(&sent, "/track/1/send/1/volume/str").as_deref(), Some("-6.0 dB"));
    let mut pan = String::new();
    crate::kit::control::write_pan(&mut pan, 0.25);
    assert_eq!(value(&sent, "/track/1/send/1/pan/str"), Some(pan));
    assert_eq!(value(&sent, "/track/send/1/name").as_deref(), Some("T3"), "the selected track's");
    assert_eq!(value(&sent, "/track/1/send/2/name").as_deref(), Some(""), "a send that isn't there is empty");
    assert_eq!(value(&sent, "/track/3/recv/1/name").as_deref(), Some("T1"), "a receive is named for the track it's from");
    assert_eq!(value(&sent, "/track/3/recv/1/volume/str").as_deref(), Some("-6.0 dB"));
    assert_eq!(value(&sent, "/master/send/1/name").as_deref(), Some("Out 1/2"), "the master's sends are its outputs");

    let a = s.project.tracks[0].id;
    device(&s, id).say(&msg("/track/1/send/1/volume", Some(Arg::Float(norm(-12.0)))));
    s.surfaces_tick(1.0, 0.0);
    assert!((s.project.track(a).unwrap().sends[0].level_db + 12.0).abs() < 0.05, "a send's fader: {}", s.project.track(a).unwrap().sends[0].level_db);
    assert_eq!(value(&read(&device(&s, id).take()), "/track/1/send/1/volume/str").as_deref(), Some("-12.0 dB"), "and it goes back");
    s.surfaces_tick(2.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Send volume"), "one undo step once it rests");

    device(&s, id).say(&msg("/track/3/recv/1/pan", Some(Arg::Float(0.0))));
    s.surfaces_tick(2.1, 0.0);
    assert_eq!(s.project.track(a).unwrap().sends[0].pan, -1.0, "a receive moves the send it is");
    device(&s, id).say(&msg("/master/send/1/volume", Some(Arg::Float(norm(-3.0)))));
    s.surfaces_tick(2.2, 0.0);
    assert!((s.project.master.outputs[0].level_db + 3.0).abs() < 0.05, "the master's output: {}", s.project.master.outputs[0].level_db);
}

#[test]
fn any_tracks_effect_parameters_by_track_effect_and_parameter() {
    let (mut s, id, first) = connected(3);
    let b = s.project.tracks[1].id;
    s.add_fx(Some(b), "Compressor");
    s.add_fx(Some(b), "Compressor");
    s.selected = Some(s.project.tracks[0].id);
    s.surfaces_tick(0.5, 0.0);
    let sent = [first, read(&device(&s, id).take())].concat();
    assert_eq!(value(&sent, "/track/2/fx/1/name").as_deref(), Some("Compressor"), "{sent:?}");
    assert_eq!(value(&sent, "/track/1/fx/1/name").as_deref(), Some(""));
    let first = value(&sent, "/track/2/fx/2/fxparam/1/value").expect("the second effect's first parameter").parse::<f32>().unwrap();
    let param = |s: &State, fx: usize, k: usize| s.project.track(b).unwrap().fx[fx].get_param(k).unwrap();
    let before = param(&s, 1, 0);

    device(&s, id).say(&msg("/track/2/fx/2/fxparam/1/value", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.0, 0.0);
    assert!(param(&s, 1, 0) > before, "the second track's second effect's first parameter moves");
    let now = value(&read(&device(&s, id).take()), "/track/2/fx/2/fxparam/1/value").unwrap().parse::<f32>().unwrap();
    assert!(now > first, "and goes back");

    let mut list = Vec::new();
    packet::write(&mut list, "/track/2/fx/1,1/fxparam/1,2/value", Some(Arg::Float(1.0)));
    list.truncate(list.len() - 8);
    list.extend_from_slice(b",ff\0");
    list.extend_from_slice(&1.0f32.to_be_bytes());
    list.extend_from_slice(&1.0f32.to_be_bytes());
    let (p0, p1) = (param(&s, 0, 0), param(&s, 0, 1));
    device(&s, id).say(&list);
    s.surfaces_tick(1.1, 0.0);
    assert!(param(&s, 0, 0) > p0 && param(&s, 0, 1) > p1, "a list of places sets each to its own value");

    s.selected = Some(b);
    s.surfaces_tick(1.2, 0.0);
    let sent = read(&device(&s, id).take());
    assert_eq!(value(&sent, "/fx/2/name").as_deref(), Some("Compressor"), "the selected track's effects by number");
    assert!(value(&sent, "/fx/1/fxparam/1/name").is_some_and(|n| !n.is_empty()));
}

#[test]
fn rotary_values_turn_as_reapers_do() {
    assert_eq!(turn(Some(1.0), 0.0), Some(1.0));
    assert_eq!(turn(Some(-3.0), 0.0), Some(-3.0), "how far from a centre of 0 is how far it turns");
    assert_eq!(turn(Some(0.0), 0.0), None, "at the centre it doesn't turn");
    assert_eq!(turn(None, 0.0), None);
    assert_eq!(turn(Some(0.7), 0.5), Some(1.0), "from a centre of 0.5, a step each way");
    assert_eq!(turn(Some(0.2), 0.5), Some(-1.0));
    assert_eq!(turn(Some(0.5), 0.5), None);

    let (mut s, id, _) = connected(1);
    let bpm = |s: &State| s.project.tempo.bpm_at(0.0);
    let start = bpm(&s);
    device(&s, id).say(&msg("/tempo/rotary", Some(Arg::Float(1.0))));
    s.surfaces_tick(1.0, 0.0);
    assert!((bpm(&s) - start - 1.0).abs() < 1e-6, "the built-in pattern's tempo rotary");
    device(&s, id).say(&msg("/tempo/rotary", Some(Arg::Float(0.0))));
    s.surfaces_tick(1.1, 0.0);
    assert!((bpm(&s) - start - 1.0).abs() < 1e-6, "its centre leaves it");

    let dir = daw_core::scratch::path("osc-rotary");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Half.ReaperOSC");
    std::fs::write(&file, "DEVICE_ROTARY_CENTER 0.5\nTEMPO r/tempo/rotary\n").unwrap();
    s.import_osc_pattern(id, &file).expect("it reads");
    s.surfaces_tick(2.0, 0.0);
    let _ = device(&s, id).events.send(Event::Opened);
    s.surfaces_tick(2.1, 0.0);
    let start = bpm(&s);
    device(&s, id).say(&msg("/tempo/rotary", Some(Arg::Float(0.5))));
    s.surfaces_tick(2.2, 0.0);
    assert_eq!(bpm(&s), start, "0.5 is no change when it's the centre");
    device(&s, id).say(&msg("/tempo/rotary", Some(Arg::Float(0.2))));
    s.surfaces_tick(2.3, 0.0);
    assert!((bpm(&s) - start + 1.0).abs() < 1e-6, "below it turns down: {}", bpm(&s));
}

#[test]
fn a_device_renames_a_track() {
    let (mut s, id, _) = connected(2);
    device(&s, id).say(&msg("/track/2/name", Some(Arg::Str("Vox"))));
    s.surfaces_tick(1.0, 0.0);
    assert_eq!(s.project.tracks[1].name, "Vox");
}
