use super::*;

fn plucks(s: &mut State, name: &str, delta: usize) {
    let mut x = vec![0.0; 96000];
    for k in 1..8 {
        let start = 12000 * k + delta;
        for (j, v) in x[start..start+6000].iter_mut().enumerate() {
            *v = (0.09 * j as f32).sin() * (-0.001 * j as f32).exp() * 0.5;
        }
    }
    s.media.insert(Arc::new(Clip::from_planes(name, 48000, [x.clone(), x])));
    let mut track = s.project.new_track();
    track.items.push(Item::audio(name, 0.0, 2.0));
    s.project.tracks.push(track);
    s.project.assign_item_ids();
}

fn finish(s: &mut State) {
    for _ in 0..500 {
        s.timing_poll();
        if s.timing.selection.is_none() && s.timing.pending.is_none() { return }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("Timing did not finish");
}

#[test]
fn multitrack_duplicates_share_manual_moves_while_doubles_keep_their_own_attacks() {
    let mut s = State::new();
    plucks(&mut s, "left.wav", 480);
    plucks(&mut s, "double.wav", 900);
    let first = s.project.tracks[0].id;
    let other = s.project.tracks[1].id;
    s.select_tracks(&[first]);
    s.duplicate_tracks();
    let copy = s.selected.unwrap();
    s.select_tracks(&[other, copy, first]);
    s.open_timing_panel(first);
    s.save_timing_profile(Some(AfterRecording::Preview));
    assert!(s.project.tracks.iter().all(|t| t.timing == Some(s.timing.draft)));
    let original = s.project.clone();
    s.preview_selected().unwrap();
    finish(&mut s);
    let p = s.timing.preview.as_ref().expect("preview");
    assert_eq!(p.passes.len(), 3);
    assert_eq!(p.passes[0].link, p.passes[1].link);
    assert_ne!(p.passes[0].link, p.passes[2].link);
    s.change_anchor(0, 1, |a| a.manual = Some(-0.005));
    s.apply_timing().unwrap();
    let markers = |id| s.project.track(id).unwrap().items[0].stretch.clone();
    assert!(!markers(first).is_empty());
    assert_eq!(markers(first), markers(copy));
    assert_ne!(markers(first), markers(other));
    s.undo();
    assert_eq!(s.project, original);
    s.redo();
    s.select_tracks(&[first]);
    s.duplicate_tracks();
    assert_eq!(s.project.track(s.selected.unwrap()).unwrap().items[0].stretch, s.project.track(first).unwrap().items[0].stretch);
    assert_eq!(s.project.track(s.selected.unwrap()).unwrap().timing, s.project.track(first).unwrap().timing);
}

#[test]
fn mixed_recording_profiles_respect_off_and_preview_even_in_a_linked_batch() {
    for linked in [false, true] {
        let mut s = State::new();
        s.settings.record.guitar_timing = GuitarTiming::SurgicalApply;
        let mut files = Vec::new();
        for (i, after) in [AfterRecording::Apply, AfterRecording::Preview, AfterRecording::Off].into_iter().enumerate() {
            let name = format!("rec{i}.wav");
            plucks(&mut s, &name, 480 + i * 200);
            files.push(name.into());
            let t = s.project.tracks.last_mut().unwrap();
            t.timing = Some(TimingProfile { after, ..Default::default() });
            if linked { t.items[0].group = 1; }
        }
        s.queue_guitar_timing(files);
        finish(&mut s);
        assert_eq!(s.project.tracks[0].items[0].stretch.is_empty(), linked);
        assert!(s.project.tracks[1].items[0].stretch.is_empty());
        s.apply_timing().unwrap();
        assert!(!s.project.tracks[1].items[0].stretch.is_empty());
        assert!(s.project.tracks[2].items[0].stretch.is_empty());
        if linked { assert_eq!(s.project.tracks[0].items[0].stretch, s.project.tracks[1].items[0].stretch); }
    }
}

fn session() -> State {
    let mut s = State::new();
    crate::demo::items(&mut s);
    let track = s.project.tracks[0].id;
    s.selected = Some(track);
    s.item = Some(ItemRef { track, index: 0 });
    s.open_timing_panel(track);
    let it = &s.project.tracks[0].items[0];
    let style = Style::Custom(TimingProfile::default(), s.grid);
    let map = TempoMap::new(s.project.tempo.clone());
    let points = suggest(it, &map, style, &[0.515, 1.01, 1.51, 2.01], &[], &[1.51]);
    let pass = Pass { id: it.id, take: 0, link: (it.id, 0), style, points, material: Material::Guitar };
    s.show_timing(Preview { style, revision: s.history.revision(), passes: vec![pass], strength: 1.0, mixed: false }, false).unwrap();
    s
}

#[test]
fn original_and_edited_views_leave_the_transport_running_and_cancel_restores_original() {
    let mut s = session();
    let original = s.project.clone();
    let rev = s.history.revision();
    let (engine, mut proc) = daw_engine::Engine::offline(&s.project, 48000);
    s.engine = Some(engine);
    s.sync();
    s.engine.as_mut().unwrap().play();
    s.playing = true;
    let mut buffer = [0.0; 512];
    let mut last = 0.0;
    for edited in [true, false, true] {
        s.toggle_timing_audio();
        let mut view = std::borrow::Cow::Borrowed(&s.project);
        s.timing.overlay(&mut view, rev);
        let it = &view.tracks[0].items[0];
        if edited {
            let w = it.warp().unwrap();
            assert!((w.pos_at(0.515) - 0.5).abs() < 1e-7);
            assert!((w.pos_at(1.51) - 1.51).abs() < 1e-7);
        } else { assert_eq!(*view, original); }
        for _ in 0..12 {
            proc.process(&mut buffer, 2);
            s.engine.as_mut().unwrap().poll();
        }
        let now = s.engine.as_mut().unwrap().secs();
        assert!(s.playing && now > last);
        last = now;
        assert_eq!(s.history.revision(), rev);
        assert_eq!(s.project, original);
    }
    s.cancel_timing();
    assert!(s.timing.listening.is_none());
    assert_eq!(s.project, original);
}

#[test]
fn attack_click_drag_and_double_click_are_preview_only() {
    let s = session();
    let original = s.project.clone();
    let id = s.project.tracks[0].items[0].id;
    let mut rt = crate::cursor::window(s);
    let mut tick = 1.0;
    let key = format!("timing-pin-{}-1", id.0);
    let point = crate::cursor::middle(&rt, key.as_str());
    crate::cursor::click_with(&mut rt, point, Default::default(), &mut tick);
    assert!(rt.state.timing.preview.as_ref().unwrap().passes[0].points[1].excluded);
    crate::cursor::drag_with(&mut rt, key.as_str(), (5.0, 0.0), Default::default(), &mut tick);
    assert!(rt.state.timing.preview.as_ref().unwrap().passes[0].points[1].manual.is_some());
    let handles = format!("timing-handles-{}", id.0);
    let [x,y,w,h] = crate::cursor::rect(&rt, &handles);
    let n = rt.state.timing.preview.as_ref().unwrap().passes[0].points.len();
    crate::cursor::double_with(&mut rt, (x+w*0.2, y+h/2.0), Default::default(), &mut tick);
    assert_eq!(rt.state.timing.preview.as_ref().unwrap().passes[0].points.len(), n+1);
    assert_eq!(rt.state.project, original);
}

#[test]
fn saved_track_override_wins_over_default_and_undo_restores_inheritance() {
    let mut s = session();
    let id = s.project.tracks[0].id;
    s.settings.record.guitar_timing = GuitarTiming::Apply;
    s.save_timing_profile(Some(AfterRecording::Off));
    assert!(!s.timing_enabled(id));
    assert!(s.timing_enabled(s.project.tracks[1].id));
    s.undo();
    assert!(s.timing_enabled(id));
    s.timing.draft.material = Material::Bass;
    s.timing.draft.strength = 93;
    s.save_timing_profile(Some(AfterRecording::Preview));
    let saved = serde_json::to_vec(&s.project).unwrap();
    let loaded: daw_core::Project = serde_json::from_slice(&saved).unwrap();
    assert_eq!(loaded.track(id).unwrap().timing, Some(s.timing.draft));
}

#[test]
fn weak_string_transitions_are_reviewed_while_a_sharp_pick_remains_editable() {
    let mut x: Vec<_> = (0..48000).map(|i| (i as f32 * 0.03).sin() * 0.25).collect();
    x[24000] += 0.8;
    let hits = daw_dsp::onset::Onsets { times: vec![0.25,0.5], material: Material::Bass, features: Default::default() };
    assert_eq!(weak_attacks(&x,48000.0,&hits), [0.25]);
}
