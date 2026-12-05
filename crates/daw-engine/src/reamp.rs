//! Playing a signal out of one output channel and recording one input channel beside it, for
//! capturing gear patched between them. The output callback plays the signal and marks the
//! output clock it started at; the input callback records into a buffer made ready here, each
//! frame at its place against that clock as the devices' timestamps tell, so what's left to
//! measure is the gear and the converters. Neither callback allocates: buffers move between
//! threads in ring buffers.

use crate::processor::{Command, Shared};
use crate::{Engine, driver};
use std::sync::atomic::Ordering;

/// The signal the output callback plays, and how far it has got.
pub struct Out {
    signal: Box<[f32]>,
    channel: usize,
    at: usize,
}

impl Out {
    /// Write the signal into `channel` of the interleaved `dst`, whose first frame is output
    /// frame `clock`, marking the clock it starts at. Returns whether it has all been played.
    pub(crate) fn play(&mut self, dst: &mut [f32], channels: usize, clock: i64, shared: &Shared) -> bool {
        if self.at == 0 {
            shared.reamp_clock.store(clock, Ordering::Release);
        }
        if self.channel < channels {
            for frame in dst.chunks_exact_mut(channels) {
                frame[self.channel] = self.signal.get(self.at).copied().unwrap_or(0.0);
                self.at += 1;
            }
        } else {
            self.at += dst.len() / channels.max(1);
        }
        self.at >= self.signal.len()
    }
}

/// The buffer the input callback records into, each frame at its place after the signal
/// started.
pub struct Take {
    buf: Box<[f32]>,
    channel: usize,
    filled: usize,
}

impl Take {
    /// Keep `channel` of the interleaved `data`, whose first frame `clock` places on the output
    /// clock (or, with no timestamps, straight after what came before). Returns whether the
    /// buffer is full.
    pub(crate) fn record(&mut self, data: &[f32], channels: usize, clock: Option<i64>, shared: &Shared) -> bool {
        let start = shared.reamp_clock.load(Ordering::Acquire);
        if start == i64::MIN {
            return false;
        }
        let frames = data.len() / channels.max(1);
        let first = clock.map_or(self.filled as i64, |c| c - start);
        for (i, f) in data.chunks_exact(channels.max(1)).enumerate() {
            let at = first + i as i64;
            if (0..self.buf.len() as i64).contains(&at) {
                self.buf[at as usize] = f.get(self.channel).copied().unwrap_or(0.0);
            }
        }
        self.filled = self.filled.max((first + frames as i64).clamp(0, self.buf.len() as i64) as usize);
        self.filled >= self.buf.len()
    }
}

/// The engine's half: where it hands buffers to the input callback and takes them back.
pub(crate) struct Rings {
    pub to: rtrb::Producer<Box<Take>>,
    pub back: rtrb::Consumer<Box<Take>>,
    pub busy: bool,
}

/// The input callback's half.
pub(crate) struct Ends {
    pub from: rtrb::Consumer<Box<Take>>,
    pub done: rtrb::Producer<Box<Take>>,
    pub take: Option<Box<Take>>,
}

impl Ends {
    pub(crate) fn input(&mut self, data: &[f32], channels: usize, clock: impl FnOnce() -> Option<i64>, shared: &Shared) {
        if self.take.is_none() {
            self.take = self.from.pop().ok();
        }
        let Some(t) = self.take.as_deref_mut() else { return };
        if (t.filled < t.buf.len() && !t.record(data, channels, clock(), shared)) || self.done.is_full() {
            return;
        }
        if let Some(t) = self.take.take() {
            let _ = self.done.push(t);
        }
    }
}

pub(crate) fn rings() -> (Rings, Ends) {
    let (to, from) = rtrb::RingBuffer::new(1);
    let (done, back) = rtrb::RingBuffer::new(1);
    (Rings { to, back, busy: false }, Ends { from, done, take: None })
}

impl Engine {
    /// Play `signal` out of output channel `output` (from 0) and record input channel `input`
    /// beside it, for `tail` frames past its end; [`Engine::reamped`] answers the recording.
    /// Refused without a device playing and an input open, or while one is under way.
    pub fn reamp(&mut self, signal: Vec<f32>, output: usize, input: usize, tail: usize) -> Result<(), String> {
        if !matches!(self.driver, Some(driver::Driver::Device(..))) {
            return Err("no audio device is playing".into());
        }
        let inputs = self.info.input.as_ref().map(|i| i.channels as usize).ok_or("no audio input is open: choose one in the audio settings")?;
        if output >= self.info.channels as usize {
            return Err(format!("the output has {} channels; channels count from 0", self.info.channels));
        }
        if input >= inputs {
            return Err(format!("the input has {inputs} channels; channels count from 0"));
        }
        self.start_reamp(signal, output, input, tail)
    }

    pub(crate) fn start_reamp(&mut self, signal: Vec<f32>, output: usize, input: usize, tail: usize) -> Result<(), String> {
        if self.reamp.busy {
            return Err("the loop is already playing".into());
        }
        self.shared.reamp_clock.store(i64::MIN, Ordering::Release);
        let take = Box::new(Take { buf: vec![0.0; signal.len() + tail].into(), channel: input, filled: 0 });
        self.reamp.to.push(take).map_err(|_| "the loop is already playing")?;
        self.reamp.busy = true;
        self.send(Command::Reamp(Box::new(Out { signal: signal.into(), channel: output, at: 0 })));
        Ok(())
    }

    /// Stop the signal playing; its recording still comes back once its time is up.
    pub fn stop_reamp(&mut self) {
        if self.reamp.busy {
            self.send(Command::Reamp(Box::new(Out { signal: Box::default(), channel: usize::MAX, at: 0 })));
        }
    }

    /// The recording [`Engine::reamp`] made, once it's done.
    pub fn reamped(&mut self) -> Option<Vec<f32>> {
        let t = self.reamp.back.pop().ok()?;
        self.reamp.busy = false;
        Some(t.buf.into_vec())
    }

    /// Whether a loop is playing or recording.
    pub fn reamping(&self) -> bool {
        self.reamp.busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::Project;

    /// The engine's two callbacks on a loop through gear: the output in blocks of 128, the
    /// input in blocks of 100 a little behind, each input frame stamped with the output frame
    /// playing as it was captured, and the gear answering `late` frames after that.
    fn through(signal: &[f32], late: usize, stamped: bool) -> Vec<f32> {
        let (mut engine, mut processor) = Engine::offline(&Project::default(), 48_000);
        let mut capture = engine.capture.take().unwrap();
        engine.start_reamp(signal.to_vec(), 1, 0, 2_000).unwrap();
        assert!(engine.start_reamp(signal.to_vec(), 1, 0, 0).is_err(), "one at a time");
        let mut wire: Vec<f32> = vec![0.0; 5_000 + late];
        let mut out = [0.0f32; 128 * 2];
        let mut heard = 0usize;
        let mut block = [0.0f32; 100 * 3];
        for _ in 0..(signal.len() + 10_000) / 128 {
            processor.process(&mut out, 2);
            wire.extend(out.chunks(2).map(|f| (3.0 * f[1]).tanh() * 0.5));
            while heard + 100 <= wire.len() {
                for (i, f) in block.chunks_mut(3).enumerate() {
                    f.copy_from_slice(&[wire[heard + i], 0.0, 0.0]);
                }
                let at = heard as i64 - 5_000;
                capture.input_at(&block, 3, || None, || stamped.then_some(at));
                heard += 100;
            }
            engine.flush();
            if let Some(r) = engine.reamped() {
                return r;
            }
        }
        panic!("the take never came back")
    }

    #[test]
    fn a_loop_comes_back_lined_up_by_the_clocks_with_the_gears_own_delay_left() {
        let signal: Vec<f32> = (0..20_000).map(|i| if i == 500 { 0.8 } else { 0.2 * (i as f32 * 0.01).sin() }).collect();
        let back = through(&signal, 37, true);
        assert_eq!(back.len(), signal.len() + 2_000);
        let lag = back.iter().position(|v| (v - (3.0f32 * 0.8).tanh() * 0.5).abs() < 1e-4).unwrap();
        assert_eq!(lag, 500 + 37, "the clocks line the recording up with the signal, leaving the gear's delay");
        assert!((back[9_000 + 37] - (3.0 * signal[9_000]).tanh() * 0.5).abs() < 1e-5);
        let loose = through(&signal, 37, false);
        let at = loose.iter().position(|v| (v - (3.0f32 * 0.8).tanh() * 0.5).abs() < 1e-4).unwrap();
        assert!(at >= 537, "without timestamps it starts on the first block after the signal: {at}");
    }
}
