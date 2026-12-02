//! The Phase 1 exit check: 32 tracks streaming from disk at 128 frames per block, paced like a
//! real device. Run with `cargo run --release -p daw-engine --example bench`.

use daw_core::{Item, Project};
use daw_engine::Engine;
use daw_media::{Clip, Peaks};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const TRACKS: usize = 32;
const SECS: usize = 20;
const BLOCK: usize = 128;

fn main() {
    let dir = std::env::temp_dir().join(format!("daw-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let frames = RATE as usize * SECS;
    let mut clips = Vec::new();
    let mut project = Project { metronome: false, ..Default::default() };
    for k in 0..TRACKS {
        let path = dir.join(format!("{k}.pcm"));
        let freq = 110.0 + k as f32 * 20.0;
        let bytes: Vec<u8> = (0..frames).flat_map(|i| {
            let s = (i as f32 * std::f32::consts::TAU * freq / RATE as f32).sin() * 0.02;
            [s.to_le_bytes(), s.to_le_bytes()].concat()
        }).collect();
        std::fs::write(&path, bytes).unwrap();
        let name = format!("{k}.wav");
        clips.push(Arc::new(Clip::from_cache(&name, RATE, frames, Peaks::default(), &path).unwrap()));
        let mut t = project.new_track();
        let mut item = Item::audio(&name, 0.0, SECS as f64);
        item.fade_in = 0.01;
        t.items.push(item);
        project.tracks.push(t);
    }
    let (mut engine, mut processor) = Engine::offline(&project, RATE);
    engine.stream_from_disk();
    let lookup = clips.clone();
    engine.sync(&project, move |p| lookup.iter().find(|c| c.path == p).cloned());
    std::thread::sleep(Duration::from_millis(300));
    engine.play();

    let budget = Duration::from_secs_f64(BLOCK as f64 / RATE as f64);
    let blocks = (SECS - 1) * RATE as usize / BLOCK;
    let mut out = vec![0.0f32; BLOCK * 2];
    let (mut worst, mut total, mut over) = (Duration::ZERO, Duration::ZERO, 0);
    let start = Instant::now();
    for n in 0..blocks {
        let t = Instant::now();
        processor.process(&mut out, 2);
        let took = t.elapsed();
        worst = worst.max(took);
        total += took;
        if took > budget / 2 {
            over += 1;
        }
        engine.poll();
        let due = start + budget * (n as u32 + 1);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    let misses = engine.feed().misses;
    println!("{TRACKS} streamed tracks, {BLOCK} frame blocks ({:.2} ms budget), {blocks} blocks", budget.as_secs_f64() * 1000.0);
    println!("mean {:.1} us, worst {:.1} us, blocks over half the budget: {over}, late disk pages: {misses}", total.as_secs_f64() * 1e6 / blocks as f64, worst.as_secs_f64() * 1e6);
    drop((engine, processor, clips));
    let _ = std::fs::remove_dir_all(dir);
    if misses > 0 || worst > budget {
        std::process::exit(1);
    }
}
