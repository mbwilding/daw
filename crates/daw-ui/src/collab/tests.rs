use super::*;
use std::io::Write;
use std::time::{Duration, Instant};

fn tick_until(people: &mut [&mut State], what: &str, done: impl Fn(&[&mut State]) -> bool) {
    let start = Instant::now();
    let mut t = 1.0;
    while !done(people) {
        assert!(start.elapsed() < Duration::from_secs(15), "timed out waiting for {what}");
        for s in people.iter_mut() {
            s.collab_tick(t);
        }
        t += 0.05;
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The song and mix without where its files are, as each computer keeps them in its own place.
fn song(p: &Project) -> Project {
    let mut q = p.clone();
    project_paths(&mut q, &mut |path| *path = PathBuf::new());
    q.keep_personal(&Project::default());
    q
}

fn wav(name: &str, secs: f32) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("daw-collab-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let frames = (48_000.0 * secs) as usize;
    let data: Vec<f32> = (0..frames * 2).map(|i| ((i / 2) as f32 * 0.01).sin() * 0.3).collect();
    daw_media::write_wav(&path, 48_000, &data, daw_media::WavFormat::Float32).unwrap();
    path
}

fn session() -> (State, State) {
    let mut host = State::new();
    host.settings.collab.port = 0;
    host.settings.collab.name = "Host".into();
    for _ in 0..3 {
        host.add_track();
    }
    let a = host.project.tracks[0].id;
    let mut item = daw_core::Item::audio(wav("drums.wav", 0.5), 0.0, 0.5);
    item.id = daw_core::ItemId(0);
    host.edit("Add", Edit::InsertItem { track: a, index: 0, item: Box::new(item) });
    let code = host.host_session(Some("secret words".into())).unwrap();
    let mut guest = State::new();
    guest.settings.collab.name = "Guest".into();
    guest.join_session(&code, None).unwrap();
    tick_until(&mut [&mut host, &mut guest], "the guest to join", |p| p[1].collab.as_ref().is_some_and(Collab::ready) && p[0].collab.as_ref().is_some_and(|c| c.people.len() == 2));
    (host, guest)
}

#[test]
fn a_guest_gets_the_song_and_their_mix_changes_reach_everyone() {
    let (mut host, mut guest) = session();
    assert_eq!(song(&guest.project), song(&host.project));
    assert_eq!(guest.collab.as_ref().unwrap().me, 1);
    let local = guest.project.tracks[0].items[0].audio_path().unwrap().to_path_buf();
    tick_until(&mut [&mut host, &mut guest], "the drums to arrive", |_| local.is_file());
    assert_eq!(std::fs::metadata(&local).unwrap().len(), std::fs::metadata(host.project.tracks[0].items[0].audio_path().unwrap()).unwrap().len());

    let (a, b) = (host.project.tracks[0].id, host.project.tracks[1].id);
    guest.edit("Volume", Edit::Volume { id: a, db: -9.0 });
    guest.edit("Solo", Edit::Solo { id: b, on: true });
    host.edit("Mute", Edit::Mute { id: b, on: true });
    host.edit("Rename", Edit::Rename { id: a, name: "Kit".into() });
    tick_until(&mut [&mut host, &mut guest], "both changes everywhere", |p| p[0].project.tracks[0].volume_db == -9.0 && p[1].project.tracks[0].name == "Kit" && p[1].project.tracks[1].mute);
    assert!(!host.project.tracks[1].solo, "solo is the guest's own");
    assert!(guest.project.tracks[1].solo);

    guest.undo();
    guest.undo();
    tick_until(&mut [&mut host, &mut guest], "the undo", |p| p[0].project.tracks[0].volume_db == 0.0);
    tick_until(&mut [&mut host, &mut guest], "the same song", |p| song(&p[0].project) == song(&p[1].project) && p[1].collab.as_ref().unwrap().unconfirmed() == 0);
    for s in [&host, &guest] {
        let c = s.collab.as_ref().unwrap();
        assert!(diff(&c.seen, &s.project).is_empty(), "what was sent, applied, is the song as it is");
    }
}

#[test]
fn edits_made_at_once_on_both_sides_all_land_and_ids_never_clash() {
    let (mut host, mut guest) = session();
    let (a, c) = (host.project.tracks[0].id, host.project.tracks[2].id);
    for k in 0..4 {
        let at = 1.0 + k as f64;
        guest.edit("Add", Edit::InsertItem { track: c, index: 0, item: Box::new(daw_core::Item::midi(at, 0.5, Vec::new())) });
        host.edit("Add", Edit::InsertItem { track: a, index: 0, item: Box::new(daw_core::Item::midi(at, 0.5, Vec::new())) });
        guest.add_track();
        host.add_track();
    }
    tick_until(&mut [&mut host, &mut guest], "everything everywhere", |p| p[0].project.tracks.len() == 11 && song(&p[0].project) == song(&p[1].project) && p[1].collab.as_ref().unwrap().unconfirmed() == 0);
    let ids: HashSet<u64> = host.project.tracks.iter().map(|t| t.id.0).chain(host.project.tracks.iter().flat_map(|t| t.items.iter().map(|i| i.id.0))).collect();
    let count = host.project.tracks.len() + host.project.tracks.iter().map(|t| t.items.len()).sum::<usize>();
    assert_eq!(ids.len(), count, "no two things share an id");
    assert_eq!(host.project.track(c).unwrap().items.len(), 4);
    for s in [&host, &guest] {
        assert!(diff(&s.collab.as_ref().unwrap().seen, &s.project).is_empty(), "applying what was sent keeps up with the song");
    }
}

#[test]
fn a_guests_own_file_reaches_the_host_and_its_recording_shows_as_it_comes_in() {
    let (mut host, mut guest) = session();
    let b = host.project.tracks[1].id;
    let take = wav("guest take.wav", 0.25);
    guest.edit("Record", Edit::InsertItem { track: b, index: 0, item: Box::new(daw_core::Item::audio(take.clone(), 2.0, 0.25)) });
    tick_until(&mut [&mut host, &mut guest], "the take on the host", |p| p[0].project.track(b).is_some_and(|t| !t.items.is_empty()));
    let kept = host.project.track(b).unwrap().items[0].audio_path().unwrap().to_path_buf();
    assert_ne!(kept, take, "the host keeps its own copy");
    assert_eq!(std::fs::read(&kept).unwrap(), std::fs::read(&take).unwrap());
    tick_until(&mut [&mut host, &mut guest], "the same song", |p| song(&p[0].project) == song(&p[1].project) && p[1].collab.as_ref().unwrap().unconfirmed() == 0);
    assert_eq!(guest.project.track(b).unwrap().items[0].audio_path(), Some(take.as_path()), "the guest still plays its own file");

    let peaks = vec![[-0.5, 0.5]; 10];
    guest.collab.as_ref().unwrap().broadcast(&Msg::Live { by: 1, track: b, start: 4.0, per: 0.01, from: 0, peaks: peaks.clone() });
    guest.collab.as_ref().unwrap().broadcast(&Msg::Live { by: 1, track: b, start: 4.0, per: 0.01, from: 10, peaks: peaks.clone() });
    tick_until(&mut [&mut host, &mut guest], "the level to show", |p| p[0].collab.as_ref().unwrap().live.iter().any(|l| l.track == b && l.peaks.len() == 20));

    let notes = vec![crate::recording::LiveNote { start: 4.0, end: 4.5, pitch: 60 }];
    guest.collab.as_ref().unwrap().broadcast(&Msg::LiveNotes { by: 1, track: b, start: 4.0, notes: notes.clone() });
    tick_until(&mut [&mut host, &mut guest], "the notes to show", |p| p[0].collab.as_ref().unwrap().live.iter().any(|l| l.track == b && l.notes == notes));
}

#[test]
fn a_guest_without_a_plugin_plays_the_hosts_render_and_keeps_the_rest_live() {
    let mut p = Project::default();
    let mut t = p.new_track();
    t.items.push(daw_core::Item::midi(0.0, 2.0, Vec::new()));
    let mut synth = daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("EQ").unwrap());
    synth.plugin = Some(serde_json::from_value(serde_json::json!({ "id": "com.example.synth" })).unwrap());
    synth.builtin = None;
    t.fx = vec![synth, daw_core::FxSlot::builtin(daw_core::fx::Builtin::new("Compressor").unwrap())];
    daw_core::FxSlot::number(&mut t.fx);
    let id = t.id;
    p.tracks.push(t);
    assert_eq!(proxy_upto(&p.tracks[0], &[]), Some(1));
    assert_eq!(proxy_upto(&p.tracks[0], &["com.example.synth".into()]), None);
    let render = wav("render.wav", 0.1);
    let have = HashMap::from([(id, proto::Proxy { path: render.clone(), start: 0.0, length: 2.0, upto: 1, controls: Vec::new() })]);
    assert!(matches!(proxy::overlay(&p, &have, &HashSet::new()), std::borrow::Cow::Borrowed(_)), "a render plays once it has arrived");
    let view = proxy::overlay(&p, &have, &HashSet::from([id]));
    let t = &view.tracks[0];
    assert_eq!(t.items[0].audio_path(), Some(render.as_path()));
    assert_eq!(t.fx.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Compressor"], "effects after the render still run here");
    assert_eq!(p.tracks[0].fx.len(), 2, "the shared project keeps its plugin");
}

#[test]
fn three_people_see_each_others_changes_and_who_is_there() {
    let (mut host, mut one) = session();
    let code = host.collab.as_ref().unwrap().invite().unwrap();
    let mut two = State::new();
    two.settings.collab.name = "Second".into();
    two.join_session(&code, None).unwrap();
    tick_until(&mut [&mut host, &mut one, &mut two], "everyone to see three people", |p| p.iter().all(|s| s.collab.as_ref().is_some_and(|c| c.ready() && c.people.len() == 3)));
    let names: Vec<String> = one.collab.as_ref().unwrap().people.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Host", "Guest", "Second"]);
    let a = host.project.tracks[0].id;
    one.edit("Pan", Edit::Pan { id: a, pan: -0.5 });
    one.seek(3.0);
    tick_until(&mut [&mut host, &mut one, &mut two], "the second guest to hear the first", |p| p[2].project.tracks[0].pan == -0.5 && p[2].collab.as_ref().unwrap().presence.get(&1).is_some_and(|x| x.playhead == 3.0));
    two.leave_session();
    tick_until(&mut [&mut host, &mut one, &mut two], "the others to see them go", |p| p[0].collab.as_ref().unwrap().people.len() == 2 && p[1].collab.as_ref().unwrap().people.len() == 2);
}

#[test]
fn a_take_reaches_the_host_while_it_records_and_ends_whole() {
    let (mut host, mut guest) = session();
    let b = host.project.tracks[1].id;
    let whole = std::fs::read(wav("whole.wav", 0.3)).unwrap();
    let path = wav("take.wav", 0.01);
    let mut growing = whole[..whole.len() / 2].to_vec();
    growing[4..8].copy_from_slice(&[0; 4]);
    std::fs::write(&path, &growing).unwrap();
    {
        let c = guest.collab.as_mut().unwrap();
        let Role::Guest { conn: Some(conn), .. } = &c.role else { panic!("joined") };
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        c.streams.insert(path.clone(), done.clone());
        c.uploading.insert(path.clone());
        stream_file(conn.clone(), path.clone(), done);
    }
    std::thread::sleep(Duration::from_millis(300));
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&whole[whole.len() / 2..]).unwrap();
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.write_all(&whole[..64]).unwrap();
    drop(f);
    guest.edit("Record", Edit::InsertItem { track: b, index: 0, item: Box::new(daw_core::Item::audio(path.clone(), 0.0, 0.3)) });
    tick_until(&mut [&mut host, &mut guest], "the take on the host", |p| p[0].project.track(b).is_some_and(|t| !t.items.is_empty()));
    let kept = host.project.track(b).unwrap().items[0].audio_path().unwrap().to_path_buf();
    assert_eq!(std::fs::read(&kept).unwrap(), whole, "what was sent as it grew, with its finished header, is the whole take");
}
