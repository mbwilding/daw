//! Projects of any number of tracks, as REAPER's: every one plays, meters, renders and stems.

use daw_core::{Item, Project, TrackId};
use daw_media::Clip;
use std::sync::Arc;

const RATE: u32 = 48_000;
const MANY: usize = 3000;

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn tone() -> Arc<Clip> {
    let wave: Vec<f32> = (0..RATE as usize).map(|i| 0.25 * (i as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin()).collect();
    Arc::new(Clip::from_planes("tone.wav", RATE, [wave.clone(), wave]))
}

/// `n` tracks, those `sounding` says playing the tone.
fn project(n: usize, sounding: impl Fn(usize) -> bool) -> (Project, Vec<TrackId>) {
    let mut p = Project { metronome: false, ..Default::default() };
    for i in 0..n {
        let mut t = p.new_track();
        if sounding(i) {
            t.items.push(Item::audio("tone.wav", 0.0, 1.0));
        }
        p.tracks.push(t);
    }
    let ids = p.tracks.iter().map(|t| t.id).collect();
    (p, ids)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Play blocks without allocating, reading the feed after each as the UI does, until every
/// one of the feed's buffers has room for the running graph's tracks and has been read.
fn play(engine: &mut daw_engine::Engine, proc: &mut daw_engine::Processor, blocks: usize) -> daw_engine::Feed {
    let mut out = vec![0.0f32; 2 * 512];
    let mut feed = daw_engine::Feed::default();
    for _ in 0..blocks {
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        engine.poll();
        feed.clone_from(engine.feed());
    }
    feed
}

#[test]
fn three_thousand_tracks_all_play_and_meter() {
    let clip = tone();
    let (p, _) = project(MANY, |_| true);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&p, RATE);
    engine.sync(&p, |_| Some(clip.clone()));
    engine.play();
    let feed = play(&mut engine, &mut proc, 6);
    assert_eq!(feed.generation, engine.generation());
    assert!(feed.tracks.len() >= MANY);
    let silent: Vec<usize> = (0..MANY).filter(|&i| feed.tracks[i][0] < 0.1 || feed.mean_square(i, false)[0] <= 0.0).collect();
    assert!(silent.is_empty(), "every track plays and meters, the last included: {} silent, first {:?}", silent.len(), silent.first());
}

#[test]
fn tracks_past_a_thousand_render_and_stem() {
    let clip = tone();
    let (p, ids) = project(MANY, |i| i == MANY - 1);
    let mix = daw_engine::render_range(&p, RATE, &Default::default(), |_| Some(clip.clone()), (0.0, 0.5), 0.0, |_| {});
    assert!(peak(&mix) > 0.1, "the last track is heard in the render: {}", peak(&mix));
    let stems = daw_engine::render_stems(&p, RATE, &Default::default(), |_| Some(clip.clone()), (0.0, 0.5), 0.0, &[ids[MANY - 1], ids[1500], ids[0]], |_| {});
    assert_eq!(stems.len(), 3);
    assert!(peak(&stems[0]) > 0.1, "the last track's stem holds it: {}", peak(&stems[0]));
    assert_eq!(peak(&stems[1]), 0.0);
    assert_eq!(peak(&stems[2]), 0.0);
}

#[test]
fn adding_and_removing_tracks_while_playing_never_allocates_on_the_audio_thread() {
    let clip = tone();
    let clips = |_: &std::path::Path| Some(clip.clone());
    let (small, _) = project(2, |_| true);
    let (mut engine, mut proc) = daw_engine::Engine::offline(&small, RATE);
    engine.sync(&small, clips);
    engine.play();
    let feed = play(&mut engine, &mut proc, 2);
    assert!(feed.tracks.len() < 64, "a small project's feed holds only its tracks: {}", feed.tracks.len());
    for n in [3, MANY, 10, MANY, 1] {
        let (p, _) = project(n, |i| i == n - 1);
        engine.sync(&p, clips);
        let feed = play(&mut engine, &mut proc, 6);
        assert_eq!(feed.generation, engine.generation());
        assert!(feed.tracks.len() >= n, "{n} tracks: room for {}", feed.tracks.len());
        assert!(feed.tracks[n - 1][0] > 0.1, "the last of {n} tracks meters: {:?}", feed.tracks[n - 1]);
        assert!(feed.master[0] > 0.1, "and is heard");
    }
}
