//! Playing a capture signal through a chain, offline, and bringing back what the chain made,
//! lined up and at the level it left the chain, for training a model of it. Knobs swept for a
//! conditioned capture hold each setting for one pass of the signal.

use daw_core::automation::{Lane, Target};
use daw_core::curve::{Curve, Point, Shape};
use daw_core::{FxSlot, Item, Project};
use daw_media::Clip;
use std::sync::Arc;

/// A knob to sweep: a parameter of a slot in the chain, by the slot's id, and the settings it
/// takes in turn, in the parameter's own units.
#[derive(Clone, Debug, PartialEq)]
pub struct Knob {
    pub fx: u32,
    pub param: u32,
    pub values: Vec<f64>,
}

/// What came back: the chain's sound, mono, one pass of the signal per knob setting, lined up
/// with the signal; each pass's knob settings, as indices into each knob's values; and how late
/// the chain answers after what it reports, in frames, found on the pass where its answer to the
/// blip stood out most. Below zero when a plugin reports more latency than it has.
pub struct Recording {
    pub output: Vec<f32>,
    pub passes: Vec<Vec<usize>>,
    pub lag: isize,
}

/// Frames the output is kept late by beyond where its answer was found to start, as a model can
/// learn a short delay but not answer before it's played: a third of a millisecond.
pub fn margin(rate: u32) -> usize {
    rate as usize / 3000
}

/// The most passes a capture plays unless it asks for more; past this, knob settings are drawn
/// rather than all tried.
pub const MOST_PASSES: usize = 25;

/// How many passes `passes` gives.
pub fn count(knobs: &[Knob], most: usize) -> usize {
    knobs.iter().map(|k| k.values.len().max(1)).product::<usize>().min(most.max(1))
}

/// Every combination of knob settings, the first knob changing slowest, while there are no
/// more than `most`. Past that, `most` combinations in which each knob still visits all its
/// settings evenly, shuffled independently so the knobs are heard together in many ways.
pub fn passes(knobs: &[Knob], most: usize) -> Vec<Vec<usize>> {
    let all = knobs.iter().map(|k| k.values.len().max(1)).product::<usize>();
    let most = most.max(1);
    if all <= most {
        return knobs.iter().fold(vec![Vec::new()], |acc, k| acc.into_iter().flat_map(|p| (0..k.values.len().max(1)).map(move |i| [p.clone(), vec![i]].concat())).collect());
    }
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let columns: Vec<Vec<usize>> = knobs
        .iter()
        .map(|k| {
            let mut c: Vec<usize> = (0..most).map(|i| i % k.values.len().max(1)).collect();
            for i in (1..c.len()).rev() {
                c.swap(i, next(i + 1));
            }
            c
        })
        .collect();
    (0..most).map(|i| columns.iter().map(|c| c[i]).collect()).collect()
}

/// Play `signal(pass)` at `rate` through `chain` once per knob setting, up to `most` settings,
/// and bring back what it made. Every pass's signal is as long as the first, with its blip in
/// the same place. Each pass is its own render, so memory holds one pass at a time besides
/// what's come back.
pub fn record(chain: &[FxSlot], signal: impl Fn(usize) -> daw_dsp::capture::Signal, rate: u32, catalog: &daw_host::Catalog, knobs: &[Knob], most: usize, mut progress: impl FnMut(f32)) -> Result<Recording, String> {
    let runs = passes(knobs, most);
    let len = signal(0).audio.len();
    let secs = len as f64 / rate as f64;
    let mut fx = chain.to_vec();
    FxSlot::number(&mut fx);
    if let Some(k) = knobs.iter().find(|k| !fx.iter().any(|f| f.id == k.fx)) {
        return Err(format!("no slot with id {} to turn", k.fx));
    }
    let irs: std::collections::HashMap<&std::path::Path, Arc<Clip>> = fx.iter().filter_map(|f| f.impulse.as_deref()).filter_map(|p| Some((p, Arc::new(daw_media::load(p, rate, None).ok()?)))).collect();
    let pre = rate as usize / 10;
    let stride = len + 2 * pre;
    let mut output = Vec::with_capacity(stride * runs.len());
    let mut gain = 1.0f32;
    let (mut lag, mut clearest) = (0, -1.0f32);
    let mono = |s: &[f32]| s.as_chunks::<2>().0.iter().map(|f| 0.5 * (f[0] + f[1])).collect::<Vec<f32>>();
    let n = runs.len() as f32;
    for (i, pass) in runs.iter().enumerate() {
        let signal = signal(i);
        if signal.audio.len() != len {
            return Err("the passes' signals differ in length".into());
        }
        let clip = Arc::new(Clip::from_planes("capture.wav", rate, [signal.audio.clone(), signal.audio.clone()]));
        let mut project = Project { metronome: false, ..Default::default() };
        let mut wet = project.new_track();
        wet.items.push(Item::audio("capture.wav", pre as f64 / rate as f64, secs));
        wet.fx.clone_from(&fx);
        for (knob, &v) in knobs.iter().zip(pass) {
            let at = Point::new(0.0, knob.values.get(v).copied().unwrap_or_default()).shaped(Shape::Square);
            wet.automation.push(Lane { target: Target::Param { fx: knob.fx, param: knob.param }, curve: Curve::new(vec![at]), off: false, items: Vec::new(), trim: false, normalized: false });
        }
        let mut ids = vec![wet.id];
        project.tracks.push(wet);
        if i == 0 {
            let mut dry = project.new_track();
            dry.items.push(Item::audio("capture.wav", pre as f64 / rate as f64, secs));
            ids.push(dry.id);
            project.tracks.push(dry);
        }
        let clips = |p: &std::path::Path| irs.get(p).cloned().or_else(|| (p == std::path::Path::new("capture.wav")).then(|| clip.clone()));
        let stems = crate::render::render_stems(&project, rate, catalog, clips, (0.0, secs + 2.0 * pre as f64 / rate as f64), 0.0, &ids, |p| progress((i as f32 + p.done) / n));
        let mut stems = stems.into_iter().map(|s| mono(&s));
        let wet = stems.next().ok_or("the render came back short")?;
        if let Some(dry) = stems.next() {
            let energy = |s: &[f32]| s.iter().map(|v| (v * v) as f64).sum::<f64>();
            gain = (energy(&dry) / energy(&signal.audio).max(1e-12)).sqrt() as f32;
            if gain.is_nan() || gain <= 1e-4 {
                return Err("the track played nothing back".into());
            }
        }
        let (l, clear) = daw_dsp::capture::lag(&signal.audio, &wet, signal.blip, 2 * pre);
        if clear > clearest {
            (lag, clearest) = (l, clear);
        }
        let start = output.len();
        output.extend(wet.iter().take(stride).map(|v| v / gain));
        output.resize(start + stride, 0.0);
    }
    let from = lag.saturating_sub(margin(rate));
    for p in 0..runs.len() {
        output.copy_within(p * stride + from..p * stride + from + len, p * len);
    }
    output.truncate(len * runs.len());
    if output.iter().all(|v| v.abs() < 1e-6) {
        return Err("the chain made no sound from the signal".into());
    }
    Ok(Recording { output, passes: runs, lag: lag as isize - pre as isize })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_comes_back_lined_up_at_the_chains_level_once_per_knob_setting() {
        let signal = daw_dsp::capture::signal(48_000.0, 20.0, 82.0, &[], 0);
        let mut amp = daw_core::fx::Builtin::new("Utility").unwrap();
        amp.set(0, -6.0206);
        let chain = vec![FxSlot::builtin(amp)];
        let r = record(&chain, |_| daw_dsp::capture::signal(48_000.0, 20.0, 82.0, &[], 0), 48_000, &daw_host::Catalog::default(), &[], MOST_PASSES, |_| {}).unwrap();
        assert_eq!(r.lag, 0);
        let at = signal.audio.len() / 2;
        let was = at - margin(48_000);
        assert!((r.output[at] - signal.audio[was] * 0.5).abs() < 1e-4, "kept late by the margin: {} against {}", r.output[at], signal.audio[was] * 0.5);
        let knob = Knob { fx: 1, param: 0, values: vec![0.0, -12.0] };
        let r = record(&chain, |_| daw_dsp::capture::signal(48_000.0, 20.0, 82.0, &[], 0), 48_000, &daw_host::Catalog::default(), &[knob], MOST_PASSES, |_| {}).unwrap();
        assert_eq!(r.passes, [vec![0], vec![1]]);
        let n = signal.audio.len();
        assert!((r.output[at] - signal.audio[was]).abs() < 1e-3, "the first pass at 0 dB");
        assert!((r.output[n + at] - signal.audio[was] * 0.2512).abs() < 1e-3, "the second at -12 dB: {}", r.output[n + at]);
    }

    #[test]
    fn many_knobs_play_a_bounded_number_of_passes_that_still_visit_every_setting() {
        let knob = |param| Knob { fx: 1, param, values: vec![0.0, 0.25, 0.5, 0.75, 1.0] };
        assert_eq!(passes(&[knob(0), knob(1)], MOST_PASSES).len(), 25);
        let p = passes(&[knob(0), knob(1), knob(2)], 50);
        assert_eq!(p.len(), 50);
        assert_eq!(count(&[knob(0), knob(1), knob(2)], 50), 50);
        for k in 0..3 {
            for v in 0..5 {
                assert_eq!(p.iter().filter(|p| p[k] == v).count(), 10);
            }
        }
        assert!(p.iter().any(|p| p[0] != p[1]), "the knobs move apart");
    }

}
