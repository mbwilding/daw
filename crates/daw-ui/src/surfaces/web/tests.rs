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

/// A project of `n` tracks with the web interface open.
fn serving(n: usize) -> (State, u32) {
    let mut s = tracks(n);
    cmd(&mut s, "surface-add-web");
    let id = s.settings.surfaces[0].id;
    s.surfaces_tick(0.0, 0.0);
    let _ = device(&s, id).events.send(Event::Opened);
    s.surfaces_tick(0.0, 0.0);
    (s, id)
}

/// Ask as a browser would, with request number `n`, and give back the answer.
fn ask(s: &mut State, id: u32, n: u64, commands: &str, t: f64) -> String {
    let mut m = n.to_le_bytes().to_vec();
    m.extend_from_slice(commands.as_bytes());
    device(s, id).say(&m);
    s.surfaces_tick(t, 0.0);
    let sent = device(s, id).take();
    let reply = sent.iter().find(|r| r[..8] == n.to_le_bytes()).unwrap_or_else(|| panic!("request {n} is answered: {sent:?}"));
    String::from_utf8(reply[8..].to_vec()).unwrap()
}

#[test]
fn the_web_interface_answers_reaper_style_requests() {
    let (mut s, id) = serving(3);
    assert_eq!(s.surfaces.status(&s.settings.surfaces[0]), "Open http://localhost:8080/ in a browser");
    let a = ask(&mut s, id, 1, "TRANSPORT;NTRACK;TRACK", 0.1);
    let lines: Vec<&str> = a.lines().collect();
    assert!(lines[0].starts_with("TRANSPORT\t0\t0.000000\t0\t0:00.000\t1.1.000"), "{a}");
    assert_eq!(lines[1], "NTRACK\t3");
    assert!(lines[2].starts_with("TRACK\t0\tMASTER\t0\t1.000000\t0.000000\t-1500\t-1500"), "{a}");
    assert!(lines[3].starts_with("TRACK\t1\tT1\t2\t"), "the first track, selected: {a}");
    assert_eq!(lines.len(), 6);

    let b = s.project.tracks[1].id;
    let a = ask(&mut s, id, 2, "SET/TRACK/2/MUTE/-1;TRACK/2", 1.0);
    assert!(s.project.track(b).unwrap().mute, "a toggle mutes it");
    let flags: u32 = a.split('\t').nth(3).unwrap().parse().unwrap();
    assert_eq!(flags & 8, 8, "and what's sent back is the track as it now is: {a}");
    ask(&mut s, id, 3, "SET/TRACK/2/MUTE/1", 1.1);
    assert!(s.project.track(b).unwrap().mute, "setting it to what it is changes nothing");

    ask(&mut s, id, 4, "SET/TRACK/1/VOL/0.5;SET/TRACK/0/VOL/2;SET/TRACK/3/PAN/-0.5", 2.0);
    assert!((s.project.tracks[0].volume_db + 6.0206).abs() < 0.01, "volume is a gain: {}", s.project.tracks[0].volume_db);
    assert!((s.project.master.volume_db - 6.0206).abs() < 0.01, "track 0 is the master");
    assert!((s.project.tracks[2].pan + 0.5).abs() < 1e-4);
    ask(&mut s, id, 5, "SET/TRACK/1/VOL/+1", 2.1);
    assert!((s.project.tracks[0].volume_db + 5.0206).abs() < 0.01, "a sign makes it relative, in dB");
    s.surfaces_tick(3.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Master volume"), "a drag rests as one undo step");

    let metronome = s.project.metronome;
    ask(&mut s, id, 6, "40364", 3.1);
    assert_ne!(s.project.metronome, metronome, "REAPER's number for the metronome");
    let a = ask(&mut s, id, 7, "_metronome;GET/40364", 3.2);
    assert_eq!(s.project.metronome, metronome, "and our own command by id");
    assert_eq!(a, format!("CMDSTATE\t40364\t{}\n", metronome as u8));
    let a = ask(&mut s, id, 8, "SET/REPEAT/1;TRANSPORT", 3.3);
    assert!(s.project.looping && a.split('\t').nth(3) == Some("1"), "{a}");
}

#[test]
fn markers_regions_and_actions_are_listed() {
    let (mut s, id) = serving(1);
    s.edit("Marker", daw_core::Edit::InsertMarker { index: 0, marker: daw_core::Marker::new(2.5, "Chorus\tone") });
    let a = ask(&mut s, id, 1, "MARKER;REGION", 0.1);
    assert_eq!(a, "MARKER_LIST\nMARKER\tChorus one\t1\t2.500000\t0\nMARKER_LIST_END\nREGION_LIST\nREGION_LIST_END\n");
    ask(&mut s, id, 2, "SET/POS/2.5", 0.2);
    assert_eq!(s.cursor, 2.5);
    let a = ask(&mut s, id, 3, "ACTIONS", 0.3);
    assert!(a.lines().any(|l| l.starts_with("ACTION\tplay-pause\t")), "every command is listed by id");
    let a = ask(&mut s, id, 4, "BEATPOS", 0.4);
    assert!(a.starts_with("BEATPOS\t0\t2.500000\t"), "{a}");
}

#[test]
fn the_web_settings_change_from_preferences() {
    let (mut s, id) = serving(1);
    cmd(&mut s, &format!("surface-{id}-listen:8181"));
    cmd(&mut s, &format!("surface-{id}-lan"));
    cmd(&mut s, &format!("surface-{id}-login:me:pass word"));
    let c = &s.settings.surfaces[0];
    assert_eq!((c.listen(), c.net.lan, c.net.login.as_deref()), (8181, true, Some("me:pass word")));
    cmd(&mut s, &format!("surface-{id}-login:"));
    cmd(&mut s, &format!("surface-{id}-listen:8080"));
    assert_eq!(s.settings.surfaces[0].net.login, None);
    assert_eq!(s.settings.surfaces[0].net.listen, None, "the default port isn't kept");
}

#[test]
fn the_login_has_a_password_field_that_hides_it() {
    let (mut s, id) = serving(1);
    cmd(&mut s, &format!("surface-{id}-user:me"));
    assert_eq!(s.settings.surfaces[0].net.login.as_deref(), Some("me:"));
    cmd(&mut s, &format!("surface-{id}-password:pa:ss"));
    assert_eq!(s.settings.surfaces[0].net.login.as_deref(), Some("me:pa:ss"), "the password keeps the username");
    let rows = (crate::views::prefs::PREFERENCES.iter().find(|p| p.name == "Control/OSC/web").unwrap().rows)(&s);
    let field = |what: &str| {
        rows.iter()
            .find_map(|r| match r {
                crate::views::prefs::Row::Field { id: f, value, secret, .. } if *f == format!("surface-{id}-{what}") => Some((value.clone(), *secret)),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(field("user"), ("me".to_string(), false));
    assert_eq!(field("password"), ("pa:ss".to_string(), true), "the password's field hides what's typed");
    cmd(&mut s, &format!("surface-{id}-user:"));
    cmd(&mut s, &format!("surface-{id}-password:"));
    assert_eq!(s.settings.surfaces[0].net.login, None, "no username or password is no login");
}

#[test]
fn sends_and_receives_as_reapers_web_interface_has_them() {
    let (mut s, id) = serving(3);
    let (a, c) = (s.project.tracks[0].id, s.project.tracks[2].id);
    s.edit("Send", daw_core::Edit::PutSend { id: a, index: None, send: Box::new(daw_core::TrackSend::new(c)) });
    let reply = ask(&mut s, id, 1, "TRACK/1;TRACK/3;GET/TRACK/1/SEND/0;GET/TRACK/3/SEND/-1;GET/TRACK/0/SEND/0;GET/TRACK/1/SEND/1", 0.1);
    let lines: Vec<&str> = reply.lines().collect();
    let counts = |line: &str| line.split('\t').skip(10).take(3).collect::<Vec<_>>().join(",");
    assert_eq!(counts(lines[0]), "1,0,0", "sends, receives and outputs counted: {reply}");
    assert_eq!(counts(lines[1]), "0,1,0");
    assert_eq!(lines[2], "SEND\t1\t0\t0\t1.000000\t0.000000\t3", "a send and the track it goes to");
    assert_eq!(lines[3], "SEND\t3\t-1\t0\t1.000000\t0.000000\t1", "a receive and the track it's from");
    assert_eq!(lines[4], "SEND\t0\t0\t0\t1.000000\t0.000000\t-1", "the master's output");
    assert_eq!(lines.len(), 5, "a send that isn't there isn't answered");

    let reply = ask(&mut s, id, 2, "SET/TRACK/1/SEND/0/VOL/0.5;SET/TRACK/1/SEND/0/MUTE/-1;SET/TRACK/3/SEND/-1/PAN/0.5e;GET/TRACK/1/SEND/0", 1.0);
    let x = &s.project.track(a).unwrap().sends[0];
    assert!((x.level_db + 6.0206).abs() < 0.01 && x.mute && (x.pan - 0.5).abs() < 1e-6, "{x:?}");
    assert!(reply.starts_with("SEND\t1\t0\t8\t0.5"), "muted shows as 8: {reply}");
    ask(&mut s, id, 3, "SET/TRACK/0/SEND/0/MUTE/1", 1.1);
    assert!(s.project.master.outputs[0].mute, "the master's output mutes");
}

#[test]
fn extended_state_is_kept_by_section_and_key() {
    let (mut s, id) = serving(1);
    let a = ask(&mut s, id, 1, "SET/EXTSTATE/web%20test/k/a%3Bb%2Fc%09d;GET/EXTSTATE/web%20test/k;GET/EXTSTATE/web%20test/none", 0.1);
    assert_eq!(a, "EXTSTATE\tweb test\tk\ta;b/c\\td\nEXTSTATE\tweb test\tnone\t\n", "escaped parts decoded, and tabs escaped as REAPER's are");
    ask(&mut s, id, 2, "SET/EXTSTATEPERSIST/web%20test/kept/yes;SET/EXTSTATE/web%20test/k/b", 0.2);
    s.surfaces.model.ext.restart();
    let a = ask(&mut s, id, 3, "GET/EXTSTATE/web%20test/kept;GET/EXTSTATE/web%20test/k", 0.3);
    assert_eq!(a, "EXTSTATE\tweb test\tkept\tyes\nEXTSTATE\tweb test\tk\t\n", "only what was asked to persist comes back after a restart");
}

#[test]
fn undo_points_and_blocks_make_one_step() {
    let (mut s, id) = serving(2);
    ask(&mut s, id, 1, "SET/UNDO_BEGIN;SET/TRACK/1/MUTE/1;SET/TRACK/2/MUTE/1;SET/TRACK/1/VOL/0.5;SET/UNDO_END/Mute%20both", 0.1);
    assert_eq!(s.history.undo_label(), Some("Mute both"));
    assert!(s.project.tracks.iter().all(|t| t.mute));
    cmd(&mut s, "undo");
    assert!(s.project.tracks.iter().all(|t| !t.mute) && s.project.tracks[0].volume_db == 0.0, "one undo takes it all back");

    ask(&mut s, id, 2, "SET/TRACK/2/P_NAME/Lead%20vox;SET/TRACK/2/SOLO/1;GET/TRACK/2;SET/UNDO/Rename%20Track", 1.0);
    assert_eq!((s.project.tracks[1].name.as_str(), s.history.undo_label()), ("Lead vox", Some("Rename Track")));
    cmd(&mut s, "undo");
    assert!(s.project.tracks[1].name == "T2" && !s.project.tracks[1].solo, "a request's changes undo as its undo point");
    let a = ask(&mut s, id, 3, "SET/REPEAT/1;GET/REPEAT", 1.1);
    assert_eq!(a, "GET/REPEAT\t1\n");
}

#[test]
fn a_track_with_no_colour_sends_reapers_zero() {
    let (mut s, id) = serving(2);
    s.project.tracks[0].color = None;
    s.project.tracks[1].color = Some(daw_core::Rgb(0xFF0000));
    let a = ask(&mut s, id, 1, "TRACK/1;TRACK/2", 0.1);
    let colour = |line: &str| line.split('\t').nth(13).unwrap().to_string();
    let lines: Vec<&str> = a.lines().collect();
    assert_eq!(colour(lines[0]), "0", "{a}");
    assert_eq!(colour(lines[1]), (0x0100_0000u32 | 0xFF).to_string(), "REAPER's 0x01BBGGRR: {a}");
}
