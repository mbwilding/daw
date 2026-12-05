//! An amp or pedal played by a neural capture: any NAM model, its input gated and driven,
//! its output brought to a common loudness and shaped by a tone stack. A model trained on its
//! gear's knobs hears them as extra inputs.

use crate::biquad::{Biquad, Shape};
use crate::nam::Model;
use crate::resample::Bridge;
use daw_core::fx::{AMP_KNOBS, Amp};

/// Frames the model works on at once.
const CHUNK: usize = 512;
/// The loudness models are brought to, in dB, when they say what they play at.
const TARGET_DB: f32 = -18.0;

/// The tone stack's bands: depth, bass, mid, treble and presence.
fn stack(a: &Amp) -> [(Shape, f32, f32, f32); 5] {
    [(Shape::Bell, 90.0, 1.0, a.depth_db), (Shape::LowShelf, 140.0, 0.7, a.bass_db), (Shape::Bell, 650.0, 0.8, a.mid_db), (Shape::HighShelf, 2800.0, 0.7, a.treble_db), (Shape::Bell, 5500.0, 0.9, a.presence_db)]
}

/// The tone stack's gain in dB at `f`.
pub fn amp_tone(a: &Amp, f: f32) -> f32 {
    stack(a).into_iter().map(|(shape, hz, q, db)| {
        let mut b = Biquad::default();
        b.set(shape, hz, q, db, 48_000.0);
        b.magnitude_db(f, 48_000.0)
    }).sum()
}

/// The right side's own capture, run only once the two sides differ, so a mono signal costs one.
struct Right {
    model: Box<Model>,
    bridge: Option<Box<Bridge>>,
    buf: Box<[f32; CHUNK]>,
    /// Running, since the sides last differed; it stops after a second of silence on both.
    live: bool,
    quiet: usize,
}

pub struct AmpFx {
    model: Option<Box<Model>>,
    right: Option<Box<Right>>,
    /// Converting to and from the model's rate when the project runs at another.
    bridge: Option<Box<Bridge>>,
    rate: f32,
    mono: Box<[f32; CHUNK]>,
    scratch: Box<[f32]>,
    /// Each knob's values across a chunk, `scratch.len()` apiece.
    knobs: Box<[f32]>,
    /// What each knob's 0 to 1 means to the model, from its file.
    ranges: [(f32, f32); AMP_KNOBS],
    want: [f32; AMP_KNOBS],
    now: [f32; AMP_KNOBS],
    tone: [Biquad; 5],
    level: f32,
    gate: f32,
    env: f32,
    open: f32,
    size: f32,
}

impl AmpFx {
    pub fn new(a: &Amp, rate: f32) -> AmpFx {
        let mut fx = AmpFx {
            model: None,
            right: None,
            bridge: None,
            rate,
            mono: Box::new([0.0; CHUNK]),
            scratch: vec![0.0; CHUNK].into(),
            knobs: vec![0.0; CHUNK * AMP_KNOBS].into(),
            ranges: [(0.0, 1.0); AMP_KNOBS],
            want: a.knobs,
            now: a.knobs,
            tone: Default::default(),
            level: 1.0,
            gate: 0.0,
            env: 0.0,
            open: 1.0,
            size: a.size,
        };
        fx.configure(a);
        fx
    }

    /// Play through `model`, made ready off the audio thread.
    pub fn set_model(&mut self, mut model: Model) {
        let bridge = model.sample_rate().filter(|&r| (r - self.rate as f64).abs() > 0.5 && (8_000.0..=384_000.0).contains(&r)).map(|r| Box::new(Bridge::new(self.rate as f64, r, CHUNK)));
        let most = bridge.as_ref().map_or(CHUNK, |b| b.most_inner().max(CHUNK));
        model.prepare(most);
        model.set_slim(self.size);
        self.scratch = vec![0.0; most].into();
        self.knobs = vec![0.0; most * AMP_KNOBS].into();
        self.ranges = [(0.0, 1.0); AMP_KNOBS];
        for (r, k) in self.ranges.iter_mut().zip(&model.metadata().knobs) {
            *r = (k.min, k.max);
        }
        self.right = Some(Box::new(Right { model: Box::new(model.clone()), bridge: bridge.clone(), buf: Box::new([0.0; CHUNK]), live: false, quiet: 0 }));
        self.bridge = bridge;
        self.model = Some(Box::new(model));
        self.level = self.loudness_gain(true);
    }

    pub fn model(&self) -> Option<&Model> {
        self.model.as_deref()
    }

    fn loudness_gain(&self, normalise: bool) -> f32 {
        match self.model.as_deref().and_then(Model::loudness) {
            Some(l) if normalise => crate::db((TARGET_DB - l).clamp(-36.0, 36.0)),
            _ => 1.0,
        }
    }

    pub fn configure(&mut self, a: &Amp) {
        for (b, (shape, hz, q, db)) in self.tone.iter_mut().zip(stack(a)) {
            b.set(shape, hz, q, db, self.rate);
        }
        self.want = a.knobs;
        self.gate = if a.gate_db <= -99.0 { 0.0 } else { crate::db(a.gate_db) };
        self.level = self.loudness_gain(a.normalise);
        if self.size != a.size {
            self.size = a.size;
            if let Some(m) = self.model.as_deref_mut() {
                m.set_slim(a.size);
            }
            if let Some(r) = self.right.as_deref_mut() {
                r.model.set_slim(a.size);
            }
        }
    }

    pub fn latency(&self) -> usize {
        self.model.as_deref().map_or(0, |m| m.latency() + self.bridge.as_ref().map_or(0, |b| b.latency()))
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let attack = 1.0 - (-1.0 / (0.001 * self.rate)).exp();
        let release = 1.0 - (-1.0 / (0.08 * self.rate)).exp();
        let silent_for = self.rate as usize;
        for chunk in buf.chunks_mut(2 * CHUNK) {
            let n = chunk.len() / 2;
            let (mut stereo, mut loud) = (false, false);
            let right = self.right.as_deref_mut();
            let mut rbuf = right.map(|r| &mut r.buf);
            for (k, f) in chunk.as_chunks::<2>().0.iter().enumerate() {
                stereo |= f[0] != f[1];
                loud |= f[0] != 0.0 || f[1] != 0.0;
                let x = (f[0] + f[1]) * 0.5;
                if self.gate > 0.0 {
                    self.env += (x.abs() - self.env) * if x.abs() > self.env { attack } else { release };
                    let target = if self.env > self.gate { 1.0 } else { 0.0 };
                    self.open += (target - self.open) * if target > self.open { attack } else { release };
                }
                let g = if self.gate > 0.0 { self.open } else { 1.0 };
                self.mono[k] = f[0] * g;
                if let Some(r) = rbuf.as_deref_mut() {
                    r[k] = f[1] * g;
                }
            }
            let both = match self.right.as_deref_mut() {
                Some(r) if self.model.is_some() => {
                    if stereo && !r.live {
                        r.model.reset();
                        if let Some(b) = r.bridge.as_deref_mut() {
                            b.reset();
                        }
                        r.live = true;
                    }
                    r.quiet = if loud { 0 } else { r.quiet + n };
                    if r.live && r.quiet > silent_for {
                        r.live = false;
                    }
                    r.live
                }
                _ => stereo,
            };
            let Some(model) = self.model.as_deref_mut() else {
                if both {
                    for (k, f) in chunk.as_chunks::<2>().0.iter().enumerate() {
                        self.scratch[k] = f[1];
                    }
                }
                self.finish(chunk, n, both, false);
                continue;
            };
            let extra = model.inputs().saturating_sub(1).min(AMP_KNOBS);
            let cap = self.scratch.len();
            let (from, to) = (self.now, self.want);
            let ranges = self.ranges;
            let knobs = &mut self.knobs;
            let scratch = &mut self.scratch;
            let mut play = |model: &mut Model, x: &mut [f32]| {
                let k = x.len();
                for (j, lane) in knobs.chunks_mut(cap).take(extra).enumerate() {
                    let step = (to[j] - from[j]) / k.max(1) as f32;
                    let (lo, hi) = ranges[j];
                    for (i, v) in lane[..k].iter_mut().enumerate() {
                        *v = lo + (hi - lo) * (from[j] + step * (i + 1) as f32);
                    }
                }
                let mut inputs: [&[f32]; AMP_KNOBS + 1] = [&[]; AMP_KNOBS + 1];
                inputs[0] = x;
                for (slot, lane) in inputs[1..].iter_mut().zip(knobs.chunks(cap)).take(extra) {
                    *slot = &lane[..k];
                }
                model.process(&inputs[..extra + 1], &mut scratch[..k]);
                x.copy_from_slice(&scratch[..k]);
            };
            match self.bridge.as_deref_mut() {
                Some(b) => b.run(&mut self.mono[..n], |x| play(model, x)),
                None => play(model, &mut self.mono[..n]),
            }
            if both && let Some(r) = self.right.as_deref_mut() {
                let Right { model, bridge, buf, .. } = r;
                match bridge.as_deref_mut() {
                    Some(b) => b.run(&mut buf[..n], |x| play(model, x)),
                    None => play(model, &mut buf[..n]),
                }
            }
            self.now = self.want;
            self.finish(chunk, n, both, true);
        }
    }

    /// Level and tone each side into `chunk`: the left from `mono`, the right from the right
    /// capture's buffer when `modelled`, else from `scratch`, or the left again when not `both`.
    fn finish(&mut self, chunk: &mut [f32], n: usize, both: bool, modelled: bool) {
        for (k, f) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate().take(n) {
            let mut l = self.mono[k] * self.level;
            for b in &mut self.tone {
                l = b.tick(0, l);
            }
            if !both {
                *f = [l, l];
                continue;
            }
            let x = match self.right.as_deref() {
                Some(r) if modelled => r.buf[k],
                _ => self.scratch[k],
            };
            let mut r = x * self.level;
            for b in &mut self.tone {
                r = b.tick(1, r);
            }
            *f = [l, r];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::RATE;

    #[test]
    fn with_no_model_it_passes_the_sound_through_its_tone_stack() {
        let mut fx = AmpFx::new(&Amp::default(), RATE);
        let mut buf = vec![0.25f32, 0.75, 0.25, 0.75];
        fx.process(&mut buf);
        assert_eq!(buf, [0.25, 0.75, 0.25, 0.75], "each side keeps its own");
    }

    #[test]
    fn one_capture_plays_a_mono_signal_and_two_play_sides_that_differ() {
        let model = || Model::parse(include_str!("../tests/nam/models/wavenet.nam")).unwrap();
        let tone = |i: usize, hz: f32| (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.3;
        let run = |fx: &mut AmpFx, frames: &dyn Fn(usize) -> [f32; 2]| {
            let mut buf: Vec<f32> = (0..RATE as usize / 4).flat_map(frames).collect();
            for c in buf.chunks_mut(256) {
                fx.process(c);
            }
            buf
        };
        let mut fx = AmpFx::new(&Amp { normalise: false, ..Amp::default() }, RATE);
        fx.set_model(model());
        let mono = run(&mut fx, &|i| [tone(i, 220.0); 2]);
        assert!(mono.chunks(2).all(|f| f[0] == f[1]));
        assert!(!fx.right.as_ref().unwrap().live, "a mono signal leaves the right capture asleep");

        let mut split = AmpFx::new(&Amp { normalise: false, ..Amp::default() }, RATE);
        split.set_model(model());
        let both = run(&mut split, &|i| [tone(i, 220.0), tone(i, 330.0)]);
        let mut left = AmpFx::new(&Amp { normalise: false, ..Amp::default() }, RATE);
        left.set_model(model());
        let alone = run(&mut left, &|i| [tone(i, 330.0); 2]);
        assert!(split.right.as_ref().unwrap().live);
        let gap = both.chunks(2).zip(alone.chunks(2)).map(|(a, b)| (a[1] - b[0]).abs()).fold(0.0, f32::max);
        assert!(gap < 1e-4, "the right side plays as its own amp would: {gap}");
        assert!(both.chunks(2).zip(&mono.chunks(2).collect::<Vec<_>>()).all(|(a, b)| (a[0] - b[0]).abs() < 1e-4), "and the left as before");
    }

    #[test]
    fn a_model_made_at_another_rate_sounds_the_same_through_the_bridge() {
        let model = || Model::parse(include_str!("../tests/nam/models/linear_short.nam")).unwrap();
        let level = |rate: f32| {
            let mut fx = AmpFx::new(&Amp { normalise: false, ..Amp::default() }, rate);
            fx.set_model(model());
            let mut buf: Vec<f32> = (0..rate as usize).flat_map(|i| {
                let v = (std::f32::consts::TAU * 5000.0 * i as f32 / rate).sin() * 0.1;
                [v, v]
            }).collect();
            for c in buf.chunks_mut(512) {
                fx.process(c);
            }
            let tail = &buf[buf.len() / 2..];
            ((tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt(), fx.latency())
        };
        let (at_48, none) = level(48_000.0);
        let (at_44, lag) = level(44_100.0);
        assert_eq!(none, 0);
        assert!(lag > 0, "the bridge's delay is reported");
        assert!((at_44 / at_48 - 1.0).abs() < 0.03, "{at_44} against {at_48}");
    }
}
