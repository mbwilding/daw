//! Optional, read-only integration check using an edited REAPER project.
use super::*;
use daw_core::tempo::TempoMap;
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[test]
#[ignore = "requires DAW_TIMING_RPP and DAW_TIMING_TRACKS with local audio"]
fn replay_guitar_edits() {
    let path = std::env::var("DAW_TIMING_RPP").unwrap();
    let names = std::env::var("DAW_TIMING_TRACKS").unwrap();
    let surgical = std::env::var("DAW_TIMING_GRID").ok().map(|g| crate::grid::Grid::parse(&g).expect("grid division, e.g. 16 or 16T"));
    let technical = std::env::var("DAW_TIMING_PRESET").as_deref() == Ok("technical");
    let style = if technical { Style::Custom(TimingProfile::default(), surgical.expect("set DAW_TIMING_GRID")) }
        else { surgical.map_or(Style::Natural(16), Style::Surgical) };
    let (mut aligned, mut held) = (0,0);
    let project = daw_core::rpp::load(Path::new(&path)).unwrap();
    let map = TempoMap::new(project.tempo.clone());
    let mut files = BTreeMap::<_, Vec<_>>::new();
    for track in &project.tracks {
        if !names.split(',').any(|name| track.name.eq_ignore_ascii_case(name.trim())) { continue }
        for it in &track.items {
            if it.reversed.is_some() || it.section().is_some() || it.channels.picks().is_some() { continue }
            if let Some(path) = it.audio_path() { files.entry(path).or_default().push(it); }
        }
    }
    let (mut items, mut missing, mut moved, mut compared) = (0,0,0,0);
    let (mut better, mut worse, mut same) = (0,0,0);
    let mut sums = [0.0; 2];
    for (path, takes) in files {
        let Ok(clip) = daw_media::decode(path, 48000) else { missing += 1; continue };
        let clip = Arc::new(clip);
        for original in takes {
            // Keep the cut, first audible sample and original play rate.
            // No interior reference marker is supplied to the detector.
            let mut raw = original.clone();
            raw.offset = original.time_to_source(raw.position) / raw.rate;
            raw.stretch.clear();
            let mut points = automatic::analyze(&raw, &clip, &map, style, 0.5);
            let moves = points.iter().filter(|a| a.shift != 0.0).count();
            items += 1;
            moved += moves;
            if surgical.is_some() {
                if !points.iter().any(|a| !matches!(a.pin, Pin::None)) { continue }
            } else {
                if moves == 0 { continue }
                for point in &mut points { point.shift *= 0.75; }
            }
            apply(&mut raw, &points, Material::Guitar).unwrap();
            let w = raw.warp().unwrap();
            if let Some(grid) = surgical {
                for a in &points {
                    let t = raw.take_to_time(w.pos_at(raw.time_to_take(a.at) * raw.rate));
                    match a.pin {
                        Pin::Grid => {
                            let target = if technical { a.at + a.shift } else { map.secs_at(map.tempo().snap_qn(map.qn_at(a.at), Step::Qn(grid.qn()))) };
                            assert!((t - target).abs() < 1e-7);
                            aligned += 1;
                        }
                        Pin::Held => {
                            assert!((t - a.at).abs() < 1e-7);
                            held += 1;
                        }
                        _ => continue,
                    }
                    assert!(raw.stretch.iter().any(|m| (m.pos - raw.time_to_take(t)).abs() < 1e-7));
                }
            }
            for m in &original.stretch {
                let t = original.take_to_time(m.pos);
                let at = raw.take_to_time(m.source / raw.rate);
                if t <= raw.position + 0.001 || t >= raw.end() - 0.001 || at <= raw.position || at >= raw.end() { continue }
                let new = raw.take_to_time(w.pos_at(m.source));
                let errors = [(at-t).abs(), (new-t).abs()];
                compared += 1;
                for k in 0..2 { sums[k] += errors[k]; }
                match errors[1] - errors[0] {
                    d if d < -0.001 => better += 1,
                    d if d > 0.001 => worse += 1,
                    _ => same += 1,
                }
            }
        }
    }
    if surgical.is_some() { println!("Surgical timing: {aligned} on grid, {held} held"); }
    assert!(items > 0, "No readable guitar items");
    println!("{items} items, {missing} missing files, {moved} proposed moves, {compared} visible references on changed items, {better} closer, {worse} farther, {same} within 1 ms of previous error");
    if compared > 0 {
        let ms = 1000.0 / compared as f64;
        println!("Mean absolute timing error {:.2} to {:.2} ms", sums[0]*ms, sums[1]*ms);
    }
}
