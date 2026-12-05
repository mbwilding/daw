//! Fixed item lanes: later lanes masking earlier ones while they play.

use daw_core::{Item, Project};
use daw_core::project::FixedLanes;
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

const RATE: u32 = 48_000;

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn sine(name: &str, freq: f32, amp: f32) -> Arc<Clip> {
    let wave: Vec<f32> = (0..RATE as usize * 3).map(|i| amp * (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin()).collect();
    Arc::new(Clip::from_planes(name, RATE, [wave.clone(), wave]))
}

fn render(p: &Project) -> Vec<f32> {
    let (low, high) = (sine("low.wav", 110.0, 0.3), sine("high.wav", 880.0, 0.3));
    daw_engine::render(p, RATE, &Default::default(), |path: &Path| Some(if path == Path::new("high.wav") { high.clone() } else { low.clone() }), |_| {}).iter().step_by(2).copied().collect()
}

fn rms(x: &[f32], from: f64, to: f64) -> f32 {
    let w = &x[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
    (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt()
}

/// A track with a long item on lane 0 and a short one under it on lane 1, both lanes playing.
fn stacked(mask: bool) -> Project {
    let mut p = Project { metronome: false, ..Default::default() };
    let mut t = p.new_track();
    t.fixed_lanes = Some(FixedLanes { mask, ..FixedLanes::new(2) });
    t.items = vec![Item::audio("low.wav", 0.0, 2.0), Item { lane: 1, ..Item::audio("high.wav", 0.5, 1.0) }];
    p.tracks.push(t);
    p.assign_item_ids();
    p
}

#[test]
fn a_later_lane_masks_an_earlier_one_only_where_it_has_media() {
    let alone = {
        let mut p = stacked(false);
        p.tracks[0].items.remove(0);
        render(&p)
    };
    let (layered, masked) = (render(&stacked(false)), render(&stacked(true)));
    let one = rms(&alone, 0.7, 1.3);
    assert!(rms(&layered, 0.7, 1.3) > one * 1.3, "without masking both lanes sound");
    assert!((rms(&masked, 0.7, 1.3) - one).abs() < one * 0.02, "masked, only the later lane sounds there");
    assert!((rms(&masked, 0.1, 0.4) - rms(&layered, 0.1, 0.4)).abs() < 1e-4, "before it the earlier lane plays on");
    assert!(rms(&masked, 1.6, 1.9) > 0.15, "and after it");
}
