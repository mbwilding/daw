//! An amp or pedal played by a neural capture: any NAM model, its input gated and driven,
//! its output brought to a common loudness and shaped by a tone stack. A model trained on its
//! gear's knobs hears them as extra inputs.

use crate::biquad::{Biquad, Shape};
use crate::nam::Model;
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

pub struct AmpFx {
    model: Option<Box<Model>>,
    rate: f32,
    mono: Box<[f32; CHUNK]>,
    out: Box<[f32; CHUNK]>,
    knobs: Box<[[f32; CHUNK]; AMP_KNOBS]>,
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
            rate,
            mono: Box::new([0.0; CHUNK]),
            out: Box::new([0.0; CHUNK]),
            knobs: Box::new([[0.0; CHUNK]; AMP_KNOBS]),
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
        model.prepare(CHUNK);
        model.set_slim(self.size);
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
        }
    }

    pub fn latency(&self) -> usize {
        self.model.as_deref().map_or(0, Model::latency)
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let attack = 1.0 - (-1.0 / (0.001 * self.rate)).exp();
        let release = 1.0 - (-1.0 / (0.08 * self.rate)).exp();
        for chunk in buf.chunks_mut(2 * CHUNK) {
            let n = chunk.len() / 2;
            for (m, f) in self.mono.iter_mut().zip(chunk.as_chunks::<2>().0) {
                let x = (f[0] + f[1]) * 0.5;
                if self.gate > 0.0 {
                    self.env += (x.abs() - self.env) * if x.abs() > self.env { attack } else { release };
                    let target = if self.env > self.gate { 1.0 } else { 0.0 };
                    self.open += (target - self.open) * if target > self.open { attack } else { release };
                }
                *m = if self.gate > 0.0 { x * self.open } else { x };
            }
            let Some(model) = self.model.as_deref_mut() else {
                self.out[..n].copy_from_slice(&self.mono[..n]);
                self.finish(chunk, n);
                continue;
            };
            let extra = model.inputs().saturating_sub(1).min(AMP_KNOBS);
            for k in 0..extra {
                let (from, to) = (self.now[k], self.want[k]);
                let step = (to - from) / n as f32;
                for (i, v) in self.knobs[k][..n].iter_mut().enumerate() {
                    *v = from + step * (i + 1) as f32;
                }
                self.now[k] = to;
            }
            let mut inputs: [&[f32]; AMP_KNOBS + 1] = [&[]; AMP_KNOBS + 1];
            inputs[0] = &self.mono[..n];
            for k in 0..extra {
                inputs[k + 1] = &self.knobs[k][..n];
            }
            model.process(&inputs[..extra + 1], &mut self.out[..n]);
            self.finish(chunk, n);
        }
    }

    fn finish(&mut self, chunk: &mut [f32], n: usize) {
        for (f, y) in chunk.as_chunks_mut::<2>().0.iter_mut().zip(&self.out[..n]) {
            let mut v = y * self.level;
            for b in &mut self.tone {
                v = b.tick(0, v);
            }
            *f = [v, v];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::RATE;

    #[test]
    fn with_no_model_it_passes_the_sound_through_its_tone_stack_in_mono() {
        let mut fx = AmpFx::new(&Amp::default(), RATE);
        let mut buf = vec![0.25f32, 0.75, 0.25, 0.75];
        fx.process(&mut buf);
        assert!(buf.iter().all(|v| (v - 0.5).abs() < 1e-6), "{buf:?}");
    }
}
