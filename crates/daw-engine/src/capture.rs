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
/// with the signal; and each pass's knob settings, as indices into each knob's values.
pub struct Recording {
    pub output: Vec<f32>,
    pub passes: Vec<Vec<usize>>,
    pub lag: usize,
}

/// The most passes a capture plays; past this, knob settings are drawn rather than all tried.
pub const MOST_PASSES: usize = 25;

/// Every combination of knob settings, the first knob changing slowest, while there are no
/// more than `MOST_PASSES`. Past that, `MOST_PASSES` combinations in which each knob still
/// visits all its settings evenly, shuffled independently so the knobs are heard together in
/// many ways.
pub fn passes(knobs: &[Knob]) -> Vec<Vec<usize>> {
    let all = knobs.iter().map(|k| k.values.len().max(1)).product::<usize>();
    if all <= MOST_PASSES {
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
            let mut c: Vec<usize> = (0..MOST_PASSES).map(|i| i % k.values.len().max(1)).collect();
            for i in (1..c.len()).rev() {
                c.swap(i, next(i + 1));
            }
            c
        })
        .collect();
    (0..MOST_PASSES).map(|i| columns.iter().map(|c| c[i]).collect()).collect()
}

/// Play `signal` at `rate` through `chain` once per knob setting and bring back what it made.
pub fn record(chain: &[FxSlot], signal: &daw_dsp::capture::Signal, rate: u32, catalog: &daw_host::Catalog, knobs: &[Knob], mut progress: impl FnMut(f32)) -> Result<Recording, String> {
    let runs = passes(knobs);
    let len = signal.audio.len();
    let secs = len as f64 / rate as f64;
    let mut planes = [Vec::with_capacity(len * runs.len()), Vec::new()];
    for _ in &runs {
        planes[0].extend_from_slice(&signal.audio);
    }
    planes[1] = planes[0].clone();
    let clip = Arc::new(Clip::from_planes("capture.wav", rate, planes));
    let mut project = Project { metronome: false, ..Default::default() };
    let total = secs * runs.len() as f64;
    let mut wet = project.new_track();
    wet.items.push(Item::audio("capture.wav", 0.0, total));
    wet.fx = chain.to_vec();
    FxSlot::number(&mut wet.fx);
    for (k, knob) in knobs.iter().enumerate() {
        if !wet.fx.iter().any(|f| f.id == knob.fx) {
            return Err(format!("no slot with id {} to turn", knob.fx));
        }
        let points = runs.iter().enumerate().map(|(i, p)| Point::new(i as f64 * secs, knob.values.get(p[k]).copied().unwrap_or_default()).shaped(Shape::Square)).collect();
        wet.automation.push(Lane { target: Target::Param { fx: knob.fx, param: knob.param }, curve: Curve::new(points), off: false, items: Vec::new() });
    }
    let mut dry = project.new_track();
    dry.items = wet.items.clone();
    let ids = [wet.id, dry.id];
    project.tracks = vec![wet, dry];
    let stems = crate::render::render_stems(&project, rate, catalog, |_| Some(clip.clone()), (0.0, total), 0.0, &ids, &mut progress);
    let [wet, dry] = <[Vec<f32>; 2]>::try_from(stems).map_err(|_| "the render came back short".to_string())?;
    let mono = |s: &[f32]| s.as_chunks::<2>().0.iter().map(|f| 0.5 * (f[0] + f[1])).collect::<Vec<f32>>();
    let (wet, dry) = (mono(&wet), mono(&dry));
    let energy = |s: &[f32]| s.iter().take(len).map(|v| (v * v) as f64).sum::<f64>();
    let gain = (energy(&dry) / energy(&signal.audio).max(1e-12)).sqrt() as f32;
    if gain.is_nan() || gain <= 1e-4 {
        return Err("the track played nothing back".into());
    }
    let lag = daw_dsp::capture::lag(&signal.audio, &wet, signal.blip, rate as usize / 10);
    let mut output: Vec<f32> = wet.iter().skip(lag).map(|v| v / gain).collect();
    output.resize(len * runs.len(), 0.0);
    if output.iter().all(|v| v.abs() < 1e-6) {
        return Err("the chain made no sound from the signal".into());
    }
    Ok(Recording { output, passes: runs, lag })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_comes_back_lined_up_at_the_chains_level_once_per_knob_setting() {
        let signal = daw_dsp::capture::signal(48_000.0, 20.0, 82.0);
        let mut amp = daw_core::fx::Builtin::new("Utility").unwrap();
        amp.set(0, -6.0206);
        let chain = vec![FxSlot::builtin(amp)];
        let r = record(&chain, &signal, 48_000, &daw_host::Catalog::default(), &[], |_| {}).unwrap();
        assert_eq!(r.lag, 0);
        let at = signal.audio.len() / 2;
        assert!((r.output[at] - signal.audio[at] * 0.5).abs() < 1e-4, "{} against {}", r.output[at], signal.audio[at] * 0.5);
        let knob = Knob { fx: 1, param: 0, values: vec![0.0, -12.0] };
        let r = record(&chain, &signal, 48_000, &daw_host::Catalog::default(), &[knob], |_| {}).unwrap();
        assert_eq!(r.passes, [vec![0], vec![1]]);
        let n = signal.audio.len();
        assert!((r.output[at] - signal.audio[at]).abs() < 1e-3, "the first pass at 0 dB");
        assert!((r.output[n + at] - signal.audio[at] * 0.2512).abs() < 1e-3, "the second at -12 dB: {}", r.output[n + at]);
    }

    #[test]
    fn many_knobs_play_a_bounded_number_of_passes_that_still_visit_every_setting() {
        let knob = |param| Knob { fx: 1, param, values: vec![0.0, 0.25, 0.5, 0.75, 1.0] };
        assert_eq!(passes(&[knob(0), knob(1)]).len(), 25);
        let p = passes(&[knob(0), knob(1), knob(2)]);
        assert_eq!(p.len(), MOST_PASSES);
        for k in 0..3 {
            for v in 0..5 {
                assert_eq!(p.iter().filter(|p| p[k] == v).count(), 5);
            }
        }
        assert!(p.iter().any(|p| p[0] != p[1]), "the knobs move apart");
    }
}
