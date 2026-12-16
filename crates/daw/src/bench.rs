//! `daw bench`: how fast the engine and media code run, on a synthetic session or a project,
//! measured block by block against the time a block has at the device's buffer size.

use daw_core::{Builtin, FxSlot, Item, Note, Project, TrackSend};
use daw_media::Clip;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub struct Options {
    pub project: Option<PathBuf>,
    pub tracks: usize,
    pub synths: usize,
    pub seconds: f64,
    pub rate: u32,
    pub block: usize,
    pub json: Option<PathBuf>,
    pub dry: bool,
}

pub fn run(o: &Options) -> Result<(), String> {
    if o.block == 0 || o.rate == 0 || !o.seconds.is_finite() || o.seconds <= 0.0 {
        return Err("Block size, sample rate and duration must be positive".into());
    }
    let (project, clips, what) = match &o.project {
        Some(path) => {
            let p = daw_core::file::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let clips = daw_engine::clips(&p, o.rate, &Default::default(), |path, e| Err(format!("{}: {e}", path.display())))?;
            let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            (p, clips, name)
        }
        None => {
            let (p, clips) = session(o.tracks, o.synths, o.seconds, o.rate);
            (p, clips, format!("synthetic: {} audio tracks, {} synths", o.tracks, o.synths))
        }
    };
    let (project, what) = if o.dry { (dry(project), format!("{what}, dry")) } else { (project, what) };
    let seconds = if o.project.is_some() { project.end().max(1.0) } else { o.seconds };
    let engine = engine(&project, &clips, o.rate, o.block, seconds);
    let budget = o.block as f64 / o.rate as f64 * 1000.0;
    println!("engine   {what}");
    println!("         {} tracks, {}-frame blocks at {} Hz: {budget:.2} ms each, on {} threads", project.tracks.len(), o.block, o.rate, engine["threads"].as_u64().unwrap_or(1));
    let e = |k: &str| engine[k].as_f64().unwrap_or(0.0);
    println!("compile  {:.2} ms first, loading plugins; {:.2} ms after an item edit; {:.3} ms for a fader move", e("compile_ms"), e("recompile_ms"), e("fader_ms"));
    let b = &engine["block_ms"];
    let f = |k: &str| b[k].as_f64().unwrap_or(0.0);
    println!("block    mean {:.3} ms  p50 {:.3}  p99 {:.3}  max {:.3}", f("mean"), f("p50"), f("p99"), f("max"));
    println!("load     {:.1}% of the budget at p50, {:.1}% at p99", f("p50") / budget * 100.0, f("p99") / budget * 100.0);
    println!("speed    {:.1}× real time", engine["realtime"].as_f64().unwrap_or(0.0));
    let render = render(&project, &clips, o.rate, seconds);
    println!("render   {:.1}× real time, the whole mix at once; output {}", render["realtime"].as_f64().unwrap_or(0.0), render["hash"].as_str().unwrap_or(""));
    let effects = effects(o.rate, o.block);
    println!("effects  build and one block each:");
    for (k, v) in effects.as_object().into_iter().flatten() {
        println!("         {k:<11} build {:>7.3} ms   block {:>6.2} µs", v["build_ms"].as_f64().unwrap_or(0.0), v["block_us"].as_f64().unwrap_or(0.0));
    }
    let media = media(&project, &clips, o.rate);
    for (k, v) in media.as_object().into_iter().flatten() {
        println!("{k:<8} {}", v["text"].as_str().unwrap_or(""));
    }
    if let Some(out) = &o.json {
        let all = json!({ "subject": what, "rate": o.rate, "block": o.block, "seconds": seconds, "engine": engine, "render": render, "effects": effects, "media": media, "version": daw_core::VERSION, "debug": cfg!(debug_assertions) });
        std::fs::write(out, serde_json::to_string_pretty(&all).unwrap_or_default()).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    if cfg!(debug_assertions) {
        println!("(a debug build: use a release build for numbers worth comparing)");
    }
    Ok(())
}

/// A busy mix: audio tracks with a chain each, in folders with bus compression, synths playing
/// chords, reverb sends, volume automation and a mastering chain.
fn session(tracks: usize, synths: usize, secs: f64, rate: u32) -> (Project, HashMap<PathBuf, Arc<Clip>>) {
    let mut p = Project { metronome: false, ..Default::default() };
    let fx = |kinds: &[&str]| -> Vec<FxSlot> {
        let mut v: Vec<FxSlot> = kinds.iter().filter_map(|k| Builtin::new(k)).map(FxSlot::builtin).collect();
        FxSlot::number(&mut v);
        v
    };
    let mut bus = p.new_track();
    bus.name = "Reverb bus".into();
    bus.fx = fx(&["Reverb", "EQ"]);
    let bus_id = bus.id;
    p.tracks.push(bus);
    let mut clips = HashMap::new();
    let mut folder = None;
    for k in 0..tracks {
        if k % 8 == 0 {
            let mut f = p.new_track();
            f.name = format!("Group {}", k / 8 + 1);
            f.fx = fx(&["Compressor"]);
            folder = Some(f.id);
            p.tracks.push(f);
        }
        let path = PathBuf::from(format!("bench-{k}.wav"));
        clips.insert(path.clone(), Arc::new(noise(&path, rate, secs, k as u32)));
        let mut t = p.new_track();
        t.name = format!("Audio {}", k + 1);
        t.parent = folder;
        t.items.push(Item::audio(&path, 0.0, secs));
        t.fx = fx(&["EQ", "Compressor", "Saturation", "Delay"]);
        if k % 4 == 0 {
            t.sends.push(TrackSend { level_db: -12.0, ..TrackSend::new(bus_id) });
        }
        if k % 3 == 0 {
            let points = (0..=(secs as usize)).map(|s| daw_core::Point::new(s as f64, if s % 2 == 0 { -6.0 } else { 0.0 })).collect();
            t.automation.push(daw_core::Lane { target: daw_core::Target::Volume, curve: daw_core::Curve::new(points), off: false, items: Vec::new(), trim: false, normalized: false });
        }
        p.tracks.push(t);
    }
    for k in 0..synths {
        let mut t = p.new_track();
        t.name = format!("Synth {}", k + 1);
        t.fx.push(daw_core::FxSlot::instrument(daw_core::Instrument::Synthesizer(Default::default())));
        let beats = secs * p.tempo.bpm / 60.0;
        let notes = (0..(beats * 2.0) as usize).flat_map(|n| [0u8, 4, 7, 11].map(|i| Note { start: n as f64 * 0.5, length: 0.45, pitch: 48 + ((k % 24) * 5 % 24) as u8 + i, velocity: 100, release_velocity: 0, id: 0, muted: false, channel: 0 })).collect();
        t.items.push(Item::midi(0.0, secs, notes));
        t.fx.extend(fx(&["EQ", "Delay"]));
        FxSlot::number(&mut t.fx);
        t.sends.push(TrackSend { level_db: -9.0, ..TrackSend::new(bus_id) });
        p.tracks.push(t);
    }
    p.master.fx = fx(&["EQ", "Multiband", "Limiter"]);
    (p, clips)
}

/// The session with nothing but its items: no effects, instruments, sends or envelopes.
fn dry(mut p: Project) -> Project {
    for t in &mut p.tracks {
        t.fx.clear();
        t.sends.clear();
        t.automation.clear();
    }
    p.master.fx.clear();
    p.master.automation.clear();
    p
}

/// Seconds of noise with a tone in it, different for every `seed`.
fn noise(path: &Path, rate: u32, secs: f64, seed: u32) -> Clip {
    let n = (rate as f64 * secs) as usize;
    let mut x = seed.wrapping_mul(747_796_405).wrapping_add(1);
    let hz = 110.0 * (1.0 + seed as f32 % 12.0 / 12.0);
    let l: Vec<f32> = (0..n)
        .map(|i| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let r = (x >> 8) as f32 / (1 << 24) as f32 - 0.5;
            r * 0.1 + (i as f32 * std::f32::consts::TAU * hz / rate as f32).sin() * 0.2
        })
        .collect();
    let r = l.iter().rev().copied().collect();
    Clip::from_planes(path, rate, [l, r])
}

/// Time the graph's compile and every block of `secs` of playback.
fn engine(p: &Project, clips: &HashMap<PathBuf, Arc<Clip>>, rate: u32, block: usize, secs: f64) -> Value {
    let (mut engine, mut proc) = daw_engine::Engine::offline(p, rate);
    let t = Instant::now();
    engine.sync(p, |path| clips.get(path).cloned());
    let compile = t.elapsed().as_secs_f64() * 1000.0;
    let mut edited = p.clone();
    let t = Instant::now();
    for k in 0..10 {
        if let Some(t) = edited.tracks.iter_mut().find(|t| !t.items.is_empty()) {
            t.items[0].gain_db = -(k as f32);
        }
        engine.sync(&edited, |path| clips.get(path).cloned());
    }
    let recompile = t.elapsed().as_secs_f64() * 100.0;
    let t = Instant::now();
    for k in 0..10 {
        if let Some(t) = edited.tracks.first_mut() {
            t.volume_db = -(k as f32);
        }
        engine.sync(&edited, |path| clips.get(path).cloned());
    }
    let fader = t.elapsed().as_secs_f64() * 100.0;
    engine.sync(p, |path| clips.get(path).cloned());
    proc.process(&mut [0.0; 512], 2);
    engine.poll();
    engine.play();
    let blocks = ((secs * rate as f64) as usize).div_ceil(block);
    let mut out = vec![0.0f32; block * 2];
    let mut times = Vec::with_capacity(blocks);
    let all = Instant::now();
    for k in 0..blocks {
        if k % 64 == 0 {
            engine.automate_plugins(p, (k * block) as f64 / rate as f64);
            engine.poll();
        }
        let t = Instant::now();
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut out, 2));
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let total = all.elapsed().as_secs_f64();
    let budget = block as f64 * 1000.0 / rate as f64;
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    json!({
        "compile_ms": compile,
        "recompile_ms": recompile,
        "fader_ms": fader,
        "blocks": blocks,
        "budget_ms": budget,
        "over_budget": times.iter().filter(|&&ms| ms > budget).count(),
        "block_ms": { "mean": mean, "p50": at(0.5), "p99": at(0.99), "max": at(1.0) },
        "realtime": secs / total.max(1e-9),
        "plugin_latency_frames": engine.latency(),
        "threads": proc.threads(),
    })
}

/// Each built-in effect's cost to build, as every graph compile does, and to run a block.
fn effects(rate: u32, block: usize) -> Value {
    let mut out = serde_json::Map::new();
    let input: Vec<f32> = (0..block * 2).map(|i| (i as f32 * 0.37).sin() * 0.4).collect();
    for kind in Builtin::KINDS {
        let Some(settings) = Builtin::new(kind) else { continue };
        let t = Instant::now();
        let mut fx = daw_dsp::Fx::new(&settings, rate as f32, 120.0);
        let build = t.elapsed().as_secs_f64() * 1000.0;
        let mut buf = input.clone();
        for _ in 0..64 {
            buf.copy_from_slice(&input);
            fx.process(&mut buf);
        }
        let runs = 2000;
        let t = Instant::now();
        for _ in 0..runs {
            buf.copy_from_slice(&input);
            fx.process(&mut buf);
        }
        let block_us = t.elapsed().as_secs_f64() * 1e6 / runs as f64;
        out.insert(kind.to_string(), json!({ "build_ms": build, "block_us": block_us }));
    }
    Value::Object(out)
}

/// Items stretched and pitch shifted at once on one track, for [`live_stretch`].
const STRETCHED: usize = 8;

/// What stretching an item live costs: the share of a core each of [`STRETCHED`] items playing
/// `clip` stretched and pitch shifted on one track takes, beyond playing them as they are, and
/// how much faster than real time they all play.
/// Render the whole session as the Render dialog does, and a hash of what came out, so a change
/// meant only to make it faster can be seen to give the same samples.
fn render(p: &Project, clips: &HashMap<PathBuf, Arc<Clip>>, rate: u32, secs: f64) -> Value {
    let t = Instant::now();
    let out = daw_engine::render_range(p, rate, &Default::default(), |path| clips.get(path).cloned(), (0.0, secs), 0.0, |_| {});
    let took = t.elapsed().as_secs_f64();
    let hash = out.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, s| (h ^ s.to_bits() as u64).wrapping_mul(0x100_0000_01b3));
    json!({ "seconds": took, "realtime": secs / took.max(1e-9), "hash": format!("{hash:016x}") })
}

fn live_stretch(clip: &Arc<Clip>, rate: u32) -> (f64, f64) {
    let secs = clip.secs().min(10.0);
    let make = |stretched: bool| {
        let mut p = Project::default();
        let mut t = p.new_track();
        for k in 0..STRETCHED {
            let mut i = Item::audio(&clip.path, 0.0, secs);
            if stretched {
                i.set_rate(0.8 + k as f64 * 0.02);
                i.pitch = (k % 3) as f64;
            }
            t.items.push(i);
        }
        p.tracks.push(t);
        p
    };
    let time = |p: &Project| {
        let t = Instant::now();
        let _ = daw_engine::render_range(p, rate, &Default::default(), |_| Some(clip.clone()), (0.0, secs), 0.0, |_| {});
        t.elapsed().as_secs_f64()
    };
    let plain = time(&make(false));
    let stretched = time(&make(true));
    ((stretched - plain).max(0.0) / STRETCHED as f64 / secs, secs / stretched.max(1e-9))
}

/// Time the media work the app does on files: peaks, transients and stretching.
fn media(p: &Project, clips: &HashMap<PathBuf, Arc<Clip>>, rate: u32) -> Value {
    let longest = p.media().filter_map(|path| clips.get(path)).max_by_key(|c| c.frames()).cloned().or_else(|| clips.values().max_by_key(|c| c.frames()).cloned());
    let Some(clip) = longest else { return json!({}) };
    let secs = clip.secs();
    let planes: [Vec<f32>; 2] = [0, 1].map(|c| (0..clip.frames()).map(|i| clip.frame(i).map_or(0.0, |f| f[c])).collect());
    let t = Instant::now();
    let _ = daw_media::Peaks::build(&planes, rate);
    let peaks = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let found = daw_dsp::onset::detect(&clip.mono(0..clip.frames()), clip.rate as f32, &daw_dsp::onset::Params::default());
    let (hits, material) = (found.times, found.material.label());
    let transients = t.elapsed().as_secs_f64();
    let (per_item, speed) = live_stretch(&clip, rate);
    let mut decode = Value::Null;
    if let Some(path) = p.media().find(|path| path.exists()) {
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        let t = Instant::now();
        if daw_media::decode(path, rate).is_ok() {
            let d = t.elapsed().as_secs_f64();
            decode = json!({ "secs": d, "bytes": size, "text": format!("{:.1} MB in {:.1} ms ({:.0} MB/s)", size as f64 / 1e6, d * 1000.0, size as f64 / 1e6 / d.max(1e-9)) });
        }
    }
    let rt = |d: f64| secs / d.max(1e-9);
    let mut out = json!({
        "peaks": { "secs": peaks, "text": format!("{secs:.1} s of audio in {:.1} ms ({:.0}× real time)", peaks * 1000.0, rt(peaks)) },
        "hits": { "secs": transients, "found": hits.len(), "detector": material, "text": format!("{} transients ({material}) in {secs:.1} s in {:.1} ms ({:.0}× real time)", hits.len(), transients * 1000.0, rt(transients)) },
        "stretch": { "core_per_item": per_item, "text": format!("{:.2}% of a core for each item stretched live, {STRETCHED} at once on a track ({speed:.1}× real time)", per_item * 100.0) },
    });
    if !decode.is_null() {
        out["decode"] = decode;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_bench_exercises_instruments_routing_automation_and_live_blocks() {
        let (p, clips) = session(4, 1, 1.0, 48_000);
        let synth = p.tracks.last().unwrap();
        assert!(synth.fx[0].instrument.is_some());
        assert_eq!(synth.fx.len(), 3);
        assert!(p.tracks.iter().any(|t| !t.automation.is_empty() && !t.sends.is_empty()));
        for block in [32, 64, 128, 256] {
            let result = engine(&p, &clips, 48_000, block, 0.02);
            assert_eq!(result["blocks"], 960usize.div_ceil(block));
            assert_eq!(result["budget_ms"], block as f64 / 48.0);
        }
    }
}
