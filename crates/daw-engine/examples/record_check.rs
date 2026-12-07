//! Record two seconds from the default input with the real devices and report where the audio
//! landed. Run with `cargo run -p daw-engine --example record_check`.

use daw_core::{AudioSettings, Project};
use daw_engine::{Engine, RecordPlan, RecordTarget};
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let mut project = Project::default();
    let mut t = project.new_track();
    t.armed = true;
    let id = t.id;
    project.tracks.push(t);
    project.metronome = false;
    let mut engine = Engine::start(&project, &AudioSettings::default(), Arc::new(|| {}));
    let info = engine.info().clone();
    println!("output: {} {} Hz, input: {:?}, input error: {:?}", info.name, info.sample_rate, info.input, info.input_error);
    if info.input.is_none() {
        return;
    }
    engine.sync(&project, |_| None);
    std::thread::sleep(Duration::from_millis(300));
    let dir = std::env::temp_dir().join("daw-record-check");
    let rate = engine.sample_rate();
    engine.seek(1.0);
    engine.record(RecordPlan { targets: vec![RecordTarget { track: id, left: 0, right: None, dir: dir.clone(), name: "check".into(), printed: false }], from: rate as i64, looping: None, speed: None }).unwrap();
    engine.play();
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(10));
        engine.poll();
    }
    println!("input started at frame {:?} (play began at {})", engine.record_start(), rate as i64);
    engine.stop_recording();
    engine.stop();
    let r = loop {
        engine.poll();
        if let Some(r) = engine.recordings() {
            break r;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    match r {
        Ok(list) => {
            for rec in &list {
                println!("position {} frames ({:.1} ms after play), length {:.3} s, files {:?}", rec.position, (rec.position - rate as i64) as f64 * 1000.0 / rate, rec.length as f64 / rate, rec.files);
            }
        }
        Err(e) => println!("error: {e}"),
    }
    println!("overruns {}", engine.overruns());
    let _ = std::fs::remove_dir_all(dir);
}
