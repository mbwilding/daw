use super::*;
use crate::surfaces::komplete_kontrol::tests::tracks;
use crate::views::menus::{Cmd, run};

/// Talks to a real Komplete Kontrol S MK2 on its DAW port and nothing else: hello, a few
/// seconds of four tracks on its screens, then goodbye. Run by hand with `--ignored`.
#[test]
#[ignore]
fn a_real_komplete_kontrol() {
    use std::time::{Duration, Instant};
    let name = "Komplete Kontrol DAW - 1".to_string();
    let port = Port::open(Some(name.clone()), Some(name), None);
    let mut s = tracks(4);
    s.edit("Volume", Edit::Volume { id: s.project.tracks[1].id, db: -12.0 });
    s.edit("Mute", Edit::Mute { id: s.project.tracks[2].id, on: true });
    let mut model = Model::default();
    model.build(&s, 0.0);
    let mut kk = make(SurfaceKind::KompleteKontrol);
    let until = Instant::now() + Duration::from_secs(6);
    let (mut log, mut answered) = (Vec::new(), None);
    while Instant::now() < until {
        let mut out = Out::default();
        while let Some(e) = port.take() {
            match e {
                Event::Opened => kk.open(&mut out),
                Event::Failed(why) => panic!("{why}"),
                Event::Message(m) => {
                    let view = View { model: &model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None };
                    let mut acts = Vec::new();
                    kk.receive(&m, &view, &mut acts, &mut out);
                    log.push(format!("<- {m:02X?} {acts:?}"));
                }
            }
        }
        answered = answered.or(kk.status().filter(|s| s.contains("answered")));
        let view = View { model: &model, order: model.order(SurfaceTracks::All), start: 0, size: 8, fx: None };
        kk.show(&view, &mut out);
        log.extend(out.messages().map(|m| format!("-> {m:02X?}")));
        port.send(out);
        std::thread::sleep(Duration::from_millis(30));
    }
    let mut out = Out::default();
    kk.close(&mut out);
    log.extend(out.messages().map(|m| format!("-> {m:02X?}")));
    port.send(out);
    if let Some(h) = port.close() {
        let _ = h.join();
    }
    println!("{}\n{answered:?}", log.join("\n"));
    assert!(answered.is_some(), "the keyboard answered hello");
}

fn cmd(s: &mut State, id: &str) {
    run(s, Cmd::parse(id).unwrap_or_else(|| panic!("{id} is a command")));
}

fn device(s: &State, id: u32) -> &midi_port::Device {
    &s.surfaces.devices.iter().find(|(d, _)| *d == id).expect("the surface's device").1
}

/// A project of `n` tracks with a Komplete Kontrol that has said hello, and what it was sent.
fn connected(n: usize) -> (State, u32, Vec<Vec<u8>>) {
    let mut s = tracks(n);
    cmd(&mut s, "surface-add-komplete-kontrol");
    let id = s.settings.surfaces[0].id;
    s.surfaces_tick(0.0, 0.0);
    let _ = device(&s, id).events.send(Event::Opened);
    s.surfaces_tick(0.0, 0.0);
    assert_eq!(device(&s, id).take(), [vec![0xBF, 0x01, 0x04]], "the app says hello once the ports open");
    device(&s, id).say(&[0xBF, 0x01, 0x04]);
    s.surfaces_tick(0.0, 0.0);
    let sent = device(&s, id).take();
    (s, id, sent)
}

fn has_name(sent: &[Vec<u8>], slot: u8, name: &str) -> bool {
    sent.iter().any(|m| m.len() > 13 && m[10] == 0x48 && m[12] == slot && &m[13..m.len() - 1] == name.as_bytes())
}

#[test]
fn a_surface_added_from_preferences_connects_and_shows_the_tracks() {
    let (mut s, id, sent) = connected(3);
    assert!(s.surfaces.status(&s.settings.surfaces[0]).starts_with("Connected: the keyboard answered, protocol 4"));
    assert!(has_name(&sent, 0, "T1") && has_name(&sent, 2, "T3"), "{sent:02X?}");
    s.surfaces_tick(0.1, 0.1);
    assert!(device(&s, id).take().is_empty(), "nothing changed, nothing sent");
    let page = crate::views::prefs::PREFERENCES.iter().find(|p| p.name == "Control/OSC/web").expect("the page");
    let titles: Vec<String> = (page.rows)(&s)
        .into_iter()
        .filter_map(|r| match r {
            Row::Text(t) => Some(t),
            Row::Toggle { id, .. } | Row::Button { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    assert!(titles.iter().any(|t| t.contains("Connected")), "{titles:?}");
    assert!(titles.contains(&format!("surface-{id}-follow")) && titles.contains(&format!("surface-{id}-remove")));
    cmd(&mut s, &format!("surface-{id}-remove"));
    s.surfaces_tick(0.2, 0.1);
    let bye = device(&s, id).take();
    assert_eq!(bye.last(), Some(&vec![0xBF, 0x02, 0]), "removing it says goodbye");
    assert!(s.settings.surfaces.is_empty() && s.surfaces.running.is_empty());
}

#[test]
fn knobs_and_buttons_change_the_project_as_edits() {
    let (mut s, id, _) = connected(3);
    let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
    let undo = s.history.undo_label().map(str::to_string);
    device(&s, id).say(&[0xBF, 0x50, 10]);
    device(&s, id).say(&[0xBF, 0x50, 10]);
    s.surfaces_tick(1.0, 0.0);
    let db = s.project.track(a).unwrap().volume_db;
    assert!(db > 0.0, "turning up from 0 dB raises the fader: {db}");
    assert_eq!(s.history.undo_label().map(str::to_string), undo, "no undo step while the knob turns");
    let shown = device(&s, id).take();
    assert!(shown.iter().any(|m| m.len() > 13 && m[10] == 0x46 && m[12] == 0), "the new level shows: {shown:02X?}");
    s.surfaces_tick(2.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Volume"), "one undo step once it rests");
    s.undo();
    assert_eq!(s.project.track(a).unwrap().volume_db, 0.0);
    device(&s, id).say(&[0xBF, 0x43, 1]);
    s.surfaces_tick(3.0, 0.0);
    assert!(s.project.track(b).unwrap().mute, "a slot's mute button mutes its track");
    assert_eq!(s.history.undo_label(), Some("Mute"));
    device(&s, id).say(&[0xBF, 0x30, 1]);
    s.surfaces_tick(3.1, 0.0);
    assert_eq!(s.selected, Some(b), "the encoder steps to the next track");
    device(&s, id).say(&[0xBF, 0x58, 0x70]);
    s.surfaces_tick(3.2, 0.0);
    assert!(s.project.track(a).unwrap().pan < 0.0, "a pan knob turned left pans left");
    device(&s, id).say(&[0xBF, 0x16, 1]);
    s.surfaces_tick(3.3, 0.0);
    assert!(s.project.looping, "loop runs the Repeat command");
}

#[test]
fn the_bank_follows_the_selected_track_and_banks_by_eight() {
    let (mut s, id, _) = connected(12);
    let tenth = s.project.tracks[9].id;
    s.select_tracks(&[tenth]);
    s.surfaces_tick(1.0, 0.0);
    let sent = device(&s, id).take();
    assert!(has_name(&sent, 1, "T10"), "the bank moved to show track 10 in its second slot: {sent:02X?}");
    assert!(sent.contains(&sysex_avail(4, 0)), "slots past the last track are empty");
    device(&s, id).say(&[0xBF, 0x31, 0x7F]);
    s.surfaces_tick(1.1, 0.0);
    assert!(has_name(&device(&s, id).take(), 0, "T1"), "bank left goes back to the first eight");
    assert_eq!(s.selected, Some(tenth), "banking doesn't change the selection");
    cmd(&mut s, &format!("surface-{id}-follow"));
    assert!(!s.settings.surfaces[0].follow);
    s.select_tracks(&[s.project.tracks[11].id]);
    s.surfaces_tick(1.2, 0.0);
    assert!(!has_name(&device(&s, id).take(), 3, "T12"), "without following the bank stays put");
}

fn sysex_avail(slot: u8, kind: u8) -> Vec<u8> {
    let mut m = vec![0xF0, 0x00, 0x21, 0x09, 0x00, 0x00, 0x44, 0x43, 0x01, 0x00, 0x40, kind, slot];
    m.push(0xF7);
    m
}

#[test]
fn the_knobs_move_the_focused_effects_parameters() {
    let (mut s, id, _) = connected(2);
    let a = s.project.tracks[0].id;
    s.add_fx(Some(a), "Compressor");
    s.surfaces_tick(1.0, 0.0);
    let sent = device(&s, id).take();
    assert!(sent.iter().any(|m| m.len() > 13 && m[10] == 0x71 && &m[13..m.len() - 1] == b"Compressor"), "the chain's names go to the keyboard: {sent:02X?}");
    let name = |m: &Vec<u8>| m.len() > 13 && m[10] == 0x72 && m[12] == 0;
    assert!(sent.iter().any(name), "the first parameter's name shows");
    let before = s.project.track(a).unwrap().fx[0].get_param(0).unwrap();
    device(&s, id).say(&[0xF0, 0x00, 0x21, 0x09, 0x00, 0x00, 0x44, 0x43, 0x01, 0x00, 0x7F, 2, 0, 0x7F, 0x07, 0xF7]);
    s.surfaces_tick(1.1, 0.0);
    let after = s.project.track(a).unwrap().fx[0].get_param(0).unwrap();
    assert!(after > before, "a high resolution turn moves the parameter up: {before} to {after}");
    s.settle_midi(5.0);
    assert_eq!(s.history.undo_label(), Some("MIDI control"), "it rests as one undo step, as MIDI learn's do");
}

#[test]
fn surface_commands_parse() {
    for id in ["surface-add-komplete-kontrol", "surfaces-refresh", "surface-3-remove", "surface-3-in:Komplete Kontrol DAW - 1", "surface-3-out-none", "surface-3-offset-8", "surface-3-tracks-mixer", "surface-3-size-16", "surface-3-off"] {
        assert!(SurfaceCmd::parse(id).is_some(), "{id}");
    }
    assert_eq!(SurfaceCmd::parse("surface-3-in:A: B"), Some(SurfaceCmd::Input(3, Some("A: B".into()))), "a port's name may hold anything");
    assert!(SurfaceCmd::parse("surface-x-remove").is_none() && SurfaceCmd::parse("surface-3-size-0").is_none());
}

#[test]
fn a_port_that_fails_gives_a_notice_and_is_tried_again() {
    let mut s = tracks(1);
    cmd(&mut s, "surface-add-komplete-kontrol");
    let id = s.settings.surfaces[0].id;
    s.surfaces_tick(0.0, 0.0);
    let _ = device(&s, id).events.send(Event::Failed("Couldn't open the MIDI input X: another program may be using it".into()));
    s.surfaces_tick(0.5, 0.0);
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("another program")), "{:?}", s.notice);
    assert!(s.surfaces.status(&s.settings.surfaces[0]).contains("another program"));
    s.surfaces_tick(1.0, 0.0);
    assert_eq!(s.surfaces.running.len(), 1);
    s.surfaces_tick(RETRY + 1.0, 0.0);
    assert_eq!(s.surfaces.status(&s.settings.surfaces[0]), "Opening its ports", "it tries its ports again a while later");
}

/// A project of `n` tracks with a surface of each kind given added and its ports open, and
/// their ids.
fn running(n: usize, kinds: &[SurfaceKind]) -> (State, Vec<u32>) {
    let mut s = tracks(n);
    for k in kinds {
        cmd(&mut s, &format!("surface-add-{}", k.key()));
    }
    let ids: Vec<u32> = s.settings.surfaces.iter().map(|c| c.id).collect();
    s.surfaces_tick(0.0, 0.0);
    for &id in &ids {
        let _ = device(&s, id).events.send(Event::Opened);
    }
    s.surfaces_tick(0.0, 0.0);
    for &id in &ids {
        device(&s, id).take();
    }
    (s, ids)
}

fn mackie_name(sent: &[Vec<u8>], id: u8, slot: u8, name: &str) -> bool {
    let mut want = name.as_bytes().to_vec();
    want.resize(7, b' ');
    sent.iter().any(|m| m.len() == 15 && m[..6] == [0xF0, 0x00, 0x00, 0x66, id, 0x12] && m[6] == slot * 7 && m[7..14] == want[..])
}

#[test]
fn a_mackie_and_its_extender_bank_together() {
    let (mut s, ids) = running(20, &[SurfaceKind::MackieControl, SurfaceKind::MackieExtender]);
    let (mcu, ext) = (ids[0], ids[1]);
    cmd(&mut s, &format!("surface-{ext}-offset-8"));
    s.surfaces_tick(0.1, 0.0);
    assert!(mackie_name(&device(&s, ext).take(), 0x15, 0, "T9"), "the extender starts eight tracks on");
    device(&s, mcu).say(&[0x90, 0x2F, 0x7F]);
    s.surfaces_tick(0.2, 0.0);
    assert!(mackie_name(&device(&s, mcu).take(), 0x14, 0, "T9"), "bank right on the main unit moves it eight");
    assert!(mackie_name(&device(&s, ext).take(), 0x15, 0, "T17"), "and the extender with it");
    device(&s, mcu).say(&[0x90, 0x30, 0x7F]);
    s.surfaces_tick(0.3, 0.0);
    assert!(mackie_name(&device(&s, mcu).take(), 0x14, 0, "T8"), "channel left moves one");
    s.select_tracks(&[s.project.tracks[2].id]);
    s.surfaces_tick(0.4, 0.0);
    assert!(mackie_name(&device(&s, mcu).take(), 0x14, 0, "T1"), "the bank follows the selected track back to the start");
    device(&s, mcu).say(&[0x90, 0x32, 0x7F]);
    s.surfaces_tick(0.5, 0.0);
    let a9 = s.project.tracks[8].id;
    device(&s, ext).say(&[0xE0, 0x00, 0x00]);
    s.surfaces_tick(0.6, 0.0);
    assert_eq!(s.project.track(a9).unwrap().pan, -1.0, "Flip on the main unit flips the extender too: its fader pans");
    device(&s, mcu).say(&[0x90, 0x33, 0x7F]);
    s.surfaces_tick(0.7, 0.0);
    assert!(s.settings.surfaces.iter().all(|c| c.tracks == SurfaceTracks::Mixer), "Global View has both follow the mixer's tracks");
}

#[test]
fn a_mackie_fader_held_is_one_undo_step_from_touch_to_release() {
    let (mut s, ids) = running(2, &[SurfaceKind::MackieControl]);
    let id = ids[0];
    let a = s.project.tracks[0].id;
    let undo = s.history.undo_label().map(str::to_string);
    device(&s, id).say(&[0x90, 0x68, 0x7F]);
    device(&s, id).say(&[0xE0, 0x00, 0x30]);
    s.surfaces_tick(1.0, 0.0);
    let db = s.project.track(a).unwrap().volume_db;
    assert!(db < 0.0, "the fader set the level: {db}");
    s.surfaces_tick(5.0, 0.0);
    assert_eq!(s.history.undo_label().map(str::to_string), undo, "no undo step while the fader is held");
    let sent = device(&s, id).take();
    assert!(!sent.iter().any(|m| m[0] == 0xE0), "a held fader isn't moved under the hand");
    device(&s, id).say(&[0x90, 0x68, 0x00]);
    s.surfaces_tick(5.1, 0.0);
    assert_eq!(s.history.undo_label(), Some("Volume"), "letting go makes it one step");
    device(&s, id).say(&[0xE8, 0x7F, 0x7F]);
    s.surfaces_tick(5.2, 0.0);
    assert!(s.project.master.volume_db > 0.0, "the master fader moves the master");
    s.surfaces_tick(6.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Master volume"));
    device(&s, id).say(&[0x90, 0x10, 0x7F]);
    s.surfaces_tick(6.1, 0.0);
    assert!(s.project.track(a).unwrap().mute);
}

#[test]
fn a_mackie_send_mode_moves_sends() {
    let (mut s, ids) = running(2, &[SurfaceKind::MackieControl]);
    let id = ids[0];
    let (a, b) = (s.project.tracks[0].id, s.project.tracks[1].id);
    s.edit("Send", Edit::PutSend { id: a, index: None, send: Box::new(daw_core::project::TrackSend::new(b)) });
    let before = s.project.track(a).unwrap().sends[0].level_db;
    device(&s, id).say(&[0x90, 0x29, 0x7F]);
    device(&s, id).say(&[0xB0, 0x10, 0x05]);
    s.surfaces_tick(1.0, 0.0);
    assert!(s.project.track(a).unwrap().sends[0].level_db > before, "a V-pot turned up raises the send");
    s.surfaces_tick(2.0, 0.0);
    assert_eq!(s.history.undo_label(), Some("Send volume"));
}

#[test]
fn a_hui_switch_mutes_through_the_app() {
    let (mut s, ids) = running(2, &[SurfaceKind::Hui]);
    let id = ids[0];
    for m in [[0xB0, 0x0F, 1], [0xB0, 0x2F, 0x42]] {
        device(&s, id).say(&m);
    }
    s.surfaces_tick(1.0, 0.0);
    assert!(s.project.tracks[1].mute);
    let sent = device(&s, id).take();
    assert!(sent.windows(2).any(|w| w[0] == vec![0xB0, 0x0C, 1] && w[1] == vec![0xB0, 0x2C, 0x42]), "its mute lights: {sent:02X?}");
}

#[test]
fn a_generic_controller_learns_a_control_and_sends_it_back() {
    let (mut s, ids) = running(2, &[SurfaceKind::GenericMidi]);
    let id = ids[0];
    let a = s.project.tracks[0].id;
    cmd(&mut s, &format!("surface-{id}-learn-volume-0"));
    assert!(s.surfaces.learning.is_some());
    let page = crate::views::prefs::PREFERENCES.iter().find(|p| p.name == "Control/OSC/web").expect("the page");
    let has_text = |s: &State, t: &str| (page.rows)(s).into_iter().any(|r| matches!(r, Row::Text(x) if x.contains(t)));
    assert!(has_text(&s, "Move a control on the device to map it to Track 1 volume"));
    device(&s, id).say(&[0xB0, 74, 30]);
    s.surfaces_tick(1.0, 0.0);
    assert_eq!(s.settings.surfaces[0].mappings, [Mapping::new(SurfaceControl::Cc { channel: 0, number: 74 }, ControlTarget::Volume { slot: Some(0) })]);
    assert!(s.surfaces.learning.is_none() && s.notice.as_deref() == Some("CC 74 (ch 1) does Track 1 volume"), "{:?}", s.notice);
    assert_eq!(s.project.track(a).unwrap().volume_db, 0.0, "the control learnt moves nothing yet");
    device(&s, id).say(&[0xB0, 74, 0]);
    s.surfaces_tick(1.1, 0.0);
    assert!(s.project.track(a).unwrap().volume_db <= daw_core::mix::MIN_DB, "now it sets the fader");
    cmd(&mut s, &format!("surface-{id}-map-0-feedback"));
    s.surfaces_tick(1.2, 0.0);
    assert_eq!(device(&s, id).take(), [vec![0xB0, 74, 0]], "with feedback on, its value goes back");
    cmd(&mut s, &format!("surface-{id}-map-0-mode-relative"));
    assert_eq!(s.settings.surfaces[0].mappings[0].mode, ControlMode::Relative);
    let titles: Vec<String> = (page.rows)(&s).into_iter().filter_map(|r| if let Row::Choice { title, .. } = r { Some(title) } else { None }).collect();
    assert!(titles.contains(&"CC 74 (ch 1): Track 1 volume".to_string()) && titles.contains(&"Learn a control".to_string()), "{titles:?}");
    cmd(&mut s, &format!("surface-{id}-map-0-remove"));
    assert!(s.settings.surfaces[0].mappings.is_empty());
}

#[test]
fn new_surface_commands_parse() {
    for id in ["surface-add-mackie-control", "surface-add-mackie-extender", "surface-add-hui", "surface-add-generic-midi", "surface-2-touch-only", "surface-2-marker-keys", "surface-2-own-bank", "surface-2-learn-cancel", "surface-2-learn-cmd:play-pause", "surface-2-learn-bank--1", "surface-2-map-0-feedback", "surface-2-map-3-mode-relative-offset", "surface-2-map-1-remove"] {
        assert!(SurfaceCmd::parse(id).is_some(), "{id}");
    }
    assert_eq!(SurfaceCmd::parse("surface-2-learn-cmd:play-pause"), Some(SurfaceCmd::Learn(2, Some(ControlTarget::Command { id: "play-pause".into() }))));
    assert!(SurfaceCmd::parse("surface-2-map-0-mode-sideways").is_none() && SurfaceCmd::parse("surface-2-learn-nothing-1").is_none());
}
