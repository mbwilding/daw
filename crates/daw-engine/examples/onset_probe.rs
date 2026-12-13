//! Measure agreement with visible REAPER stretch markers, not a ground-truth score.
//! Usage: onset_probe guitar|bass track-name file.rpp [threshold-db] [sensitivity-percent]
use daw_core::settings::Material;
use daw_dsp::onset::{Params, detect};
use std::{collections::BTreeMap, path::Path, sync::Arc};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("Usage: onset_probe guitar|bass|drums track-name file.rpp [threshold-db] [sensitivity-percent]");
        std::process::exit(2);
    }
    let material = match args[1].as_str() {
        "bass" => Material::Bass,
        "guitar" => Material::Guitar,
        "drums" => Material::Drums,
        _ => panic!("Choose guitar, bass or drums"),
    };
    let threshold_db = args.get(4).map_or(-48.0, |s| s.parse().unwrap());
    let sensitivity = args.get(5).map_or(50.0, |s| s.parse::<f32>().unwrap()) / 100.0;
    let project = daw_core::rpp::load(Path::new(&args[3])).unwrap();
    let mut files = BTreeMap::new();
    let map = daw_core::tempo::TempoMap::new(project.tempo.clone());
    let (mut proposed, mut closer, mut farther) = (0, 0, 0);
    let (mut before, mut after) = (0.0, 0.0);
    for track in project.tracks.iter().filter(|t| t.name.eq_ignore_ascii_case(&args[2])) {
        for item in &track.items {
            let Some(path) = item.audio_path() else { continue };
            if item.reversed.is_some() || item.section().is_some() || item.channels.picks().is_some() { continue }
            // Reconstruct timing with a constant rate from the take's first
            // visible sample. Use the original marker destinations as a
            // separate reference for the rhythm chooser, without detection.
            let origin = item.time_to_source(item.position);
            let pairs: Vec<_> = item.stretch.iter().filter_map(|m| {
                let raw = item.position + (m.source - origin) / item.rate;
                let edited = item.take_to_time(m.pos);
                (raw > item.position && raw < item.end() && edited > item.position + 0.001 && edited < item.end() - 0.001)
                    .then_some((raw, edited))
            }).collect();
            let times: Vec<_> = pairs.iter().map(|p| p.0).collect();
            let rhythm = daw_core::rhythm::Rhythm::new(&map, 16, &times);
            for (raw, edited) in pairs {
                let target = rhythm.target(raw);
                if target == raw || (target - raw).abs() > 0.045 { continue }
                let err = (raw - edited).abs();
                let next = (raw + 0.75 * (target - raw) - edited).abs();
                proposed += 1;
                before += err;
                after += next;
                closer += usize::from(next < err);
                farther += usize::from(next > err);
            }
            for m in &item.stretch {
                if m.pos <= item.offset + 0.001 || m.pos >= item.offset + item.length - 0.001 { continue }
                let (_, _, hits) = files.entry((path, item.channels.label())).or_insert_with(|| (project.tempo.bpm_at(item.position), item.channels, Vec::new()));
                hits.push(m.source);
            }
        }
    }
    let (mut skipped, mut count, mut detected) = (0, 0, 0);
    let mut errors = Vec::new();
    for ((path, _), (bpm, channels, mut refs)) in files {
        refs.sort_by(f64::total_cmp);
        refs.dedup_by(|a,b| (*a - *b).abs() < 0.001);
        let Ok(audio) = daw_media::decode(path, 48000) else {
            if skipped == 0 { eprintln!("Missing or unreadable: {}", path.display()); }
            skipped += 1;
            continue;
        };
        let clip = Arc::new(audio);
        let from = ((refs[0] - 0.3).max(0.0) * 48000.0) as usize;
        let end = (((refs.last().unwrap() + 0.3) * 48000.0) as usize).min(clip.frames());
        if from >= end { skipped += 1; continue }
        let samples = clip.analysis_samples(from..end, channels);
        let hits = detect(&samples, 48000.0, &Params { bpm, sensitivity, threshold_db, material, ..Default::default() });
        count += refs.len();
        detected += hits.times.len();
        // Each detection may explain at most one reference marker.
        let mut used = vec![false; hits.times.len()];
        for reference in refs {
            let at = reference - from as f64 / 48000.0;
            let i = hits.times.partition_point(|&x| x < at - 0.025);
            let j = hits.times.partition_point(|&x| x <= at + 0.025);
            if let Some(k) = (i..j).filter(|&k| !used[k]).min_by(|&a, &b| (hits.times[a] - at).abs().total_cmp(&(hits.times[b] - at).abs())) {
                errors.push((hits.times[k] - at) * 1000.0);
                used[k] = true;
            }
        }
    }
    if proposed > 0 {
        let ms = 1000.0 / proposed as f64;
        println!("{} 1/16 rhythm suggestions before spacing guards: {proposed}, {closer} closer and {farther} farther from manual timing at 75%, mean absolute error {:.2} to {:.2} ms", args[2], before * ms, after * ms);
    }
    errors.sort_by(f64::total_cmp);
    let median = errors.get(errors.len() / 2).copied().unwrap_or(f64::NAN);
    let within = |ms| errors.iter().filter(|x| x.abs() <= ms).count();
    println!("{} {:?}: {count} visible source markers, {detected} detections in surrounding spans, matches within 5/10/25 ms: {}/{}/{}, median signed error {median:.2} ms, skipped {skipped} sources", args[2], material, within(5.0), within(10.0), errors.len());
}
