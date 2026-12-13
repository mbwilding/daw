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
            let t = s.project.tracks.last_mut().unwrap();
            files.push((t.id, 0, name.into()));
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

#[test]
fn stale_panel_cannot_apply_to_the_old_selection_or_with_old_settings() {
    let mut s = State::new();
    plucks(&mut s, "first.wav", 480);
    plucks(&mut s, "second.wav", 880);
    let a = s.project.tracks[0].id;
    let b = s.project.tracks[1].id;
    s.open_timing_panel(a);
    s.preview_selected().unwrap();
    finish(&mut s);
    s.toggle_timing_audio();
    assert!(s.timing.listening.is_some());
    s.timing.draft.sensitivity += 1;
    s.timing_poll();
    assert!(s.timing.listening.is_none());
    assert!(s.apply_timing().is_err());
    s.timing.draft.sensitivity -= 1;
    assert_eq!(s.timing_changed(), None);
    s.select_tracks(&[b]);
    assert!(s.apply_timing().is_err());
    s.preview_selected().unwrap();
    finish(&mut s);
    s.apply_timing().unwrap();
    assert!(s.project.tracks[0].items[0].stretch.is_empty());
    assert!(!s.project.tracks[1].items[0].stretch.is_empty());
}

fn amp_before_di() -> State {
    use daw_core::group::{Group, GroupId, Membership, Role};
    let mut s = State::new();
    plucks(&mut s, "amp.wav", 900);
    plucks(&mut s, "di.wav", 480);
    let g = GroupId(s.project.alloc_id().0);
    s.edit("Group", Edit::PutGroup { index: 0, group: Group { id: g, name: "Guitar".into(), color: daw_core::Rgb(0), on: true } });
    for (i, role) in [Role::Follow, Role::Lead].into_iter().enumerate() {
        let id = s.project.tracks[i].id;
        s.edit("Role", Edit::SetMembership { id, membership: Membership { media: Some(role), ..Membership::new(g) } });
    }
    s
}

#[test]
fn explicit_media_lead_wins_over_track_order_and_focus() {
    let mut s = amp_before_di();
    let amp = s.project.tracks[0].id;
    let di = s.project.tracks[1].id;
    s.select_tracks(&[di, amp]);
    s.open_timing_panel(amp);
    s.preview_selected().unwrap();
    finish(&mut s);
    let p = s.timing.preview.as_ref().unwrap();
    assert_eq!(p.passes.len(), 2);
    assert!(p.passes.iter().all(|pass| pass.link.0 == s.project.tracks[1].items[0].id));
    s.apply_timing().unwrap();
    assert_eq!(s.project.tracks[0].items[0].stretch, s.project.tracks[1].items[0].stretch);
}

#[test]
fn recording_uses_pass_numbers_across_different_lane_histories_and_respects_lead_preview() {
    let mut s = amp_before_di();
    s.settings.record.guitar_timing = GuitarTiming::SurgicalApply;
    s.project.tracks[1].timing = Some(TimingProfile { after: AfterRecording::Preview, ..Default::default() });
    let mut files = Vec::new();
    for (i, names) in [["amp.wav", "amp2.wav"], ["di.wav", "di2.wav"]].into_iter().enumerate() {
        plucks(&mut s, names[1], 1000+i*200);
        let second = s.project.tracks.pop().unwrap().items.remove(0);
        let t = &mut s.project.tracks[i];
        t.items.push(second);
        for (pass, name) in names.into_iter().enumerate() {
            t.items[pass].lane = (pass + 3*i) as u16;
            files.push((t.id, pass, name.into()));
        }
    }
    let original = s.project.clone();
    s.queue_guitar_timing(files);
    finish(&mut s);
    assert_eq!(s.project, original);
    let p = s.timing.preview.as_ref().unwrap();
    assert_eq!(p.passes.len(), 4);
    for it in &s.project.tracks[1].items {
        assert_eq!(p.passes.iter().filter(|v| v.link.0 == it.id).count(), 2);
    }
    s.apply_timing().unwrap();
    let tracks = &s.project.tracks;
    for pass in 0..2 { assert_eq!(tracks[0].items[pass].stretch, tracks[1].items[pass].stretch); }
    assert_ne!(tracks[0].items[0].stretch, tracks[0].items[1].stretch);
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
