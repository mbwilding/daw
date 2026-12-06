//! Capturing gear patched between an output and an input of the audio device: a level check
//! with a test tone, the round trip timed with a sweep, then the capture signal played through
//! the gear, what comes back lined up by that round trip and trained on as a capture of a block
//! is. The engine plays and records on its own callbacks; this steps through the legs on the UI
//! thread as each recording comes back, while the signal is made and the model trained on
//! threads of their own.

use crate::app::State;
use crate::capture::{Job, Msg, Setup, Status};
use daw_dsp::capture::{self as cap, Level, Signal, Verdict};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Where the gear is patched: the output channel that feeds it and the input channel its
/// output comes back on, both from 0, and the level the signal is sent at, in dBFS at its
/// peaks. With `only_level` it stops after the level check.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub output: usize,
    pub input: usize,
    pub level_db: f32,
    pub only_level: bool,
}

impl Default for Loop {
    fn default() -> Loop {
        Loop { output: 0, input: 0, level_db: 0.0, only_level: false }
    }
}

/// The longest round trip looked for, in seconds.
const MOST_TRIP: f32 = 0.25;
/// How far the gear's answer may slip between the timing and the capture, in seconds.
const SLIP: f32 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Leg {
    Level,
    Ping,
    /// Timed; waiting for the signal to be ready.
    Ready { trip: usize },
    Signal { trip: usize },
}

/// A capture through the loop before it trains.
pub struct Legs {
    leg: Leg,
    rate: u32,
    since: Instant,
    /// How long the leg playing should take.
    takes: Duration,
    pub(crate) signal: Option<Signal>,
    ping: Vec<f32>,
}

/// Seconds of the leg's recording beyond what's played, for the answer to come back in.
fn tail(rate: u32, trip: usize) -> usize {
    trip + (MOST_TRIP * rate as f32) as usize
}

impl State {
    /// Start capturing the gear on the loop `setup` names: the level check first.
    pub(crate) fn start_loop_capture(&mut self, setup: Setup) -> Result<(), String> {
        let lp = setup.hardware.clone().ok_or("no loop to capture through")?;
        let engine = self.engine.as_mut().ok_or("there's no audio engine")?;
        let rate = engine.info().sample_rate;
        let dir = if lp.only_level { None } else { Some(crate::views::amp_model::library().ok_or("there's nowhere to keep captures")?) };
        let tone = cap::test_tone(rate as f32, lp.level_db);
        let takes = Duration::from_secs_f32(tone.len() as f32 / rate as f32);
        engine.reamp(tone, lp.output, lp.input, tail(rate, 0))?;
        let (tx, rx) = channel();
        if dir.is_some() {
            let (di, secs, low, sender) = (setup.di.clone(), setup.secs, if setup.bass { 41.2 } else { 82.4 }, tx.clone());
            let level = 10f32.powf(lp.level_db / 20.0);
            std::thread::Builder::new()
                .name("capture-signal".into())
                .spawn(move || {
                    let msg = match crate::capture::playing(&di, rate) {
                        Ok(di) => {
                            let mut s = cap::signal(rate as f32, secs, low, &di, 0);
                            s.audio.iter_mut().for_each(|v| *v *= level);
                            Msg::Signal(s)
                        }
                        Err(e) => Msg::Done(Err(e)),
                    };
                    let _ = sender.send(msg);
                })
                .map_err(|e| e.to_string())?;
        }
        let legs = Legs { leg: Leg::Level, rate, since: Instant::now(), takes, signal: None, ping: cap::ping(rate as f32) };
        self.capture = Some(Job { setup, status: Status::Checking, rx, cancel: Arc::new(AtomicBool::new(false)), legs: Some(legs), tx: Some(tx) });
        Ok(())
    }

    /// Move a capture through the loop along when its leg's recording is back. Returns whether
    /// anything changed.
    pub(crate) fn loop_poll(&mut self) -> bool {
        let Some(job) = self.capture.as_mut() else { return false };
        let Some(legs) = job.legs.as_mut() else { return false };
        let Some(engine) = self.engine.as_mut() else { return false };
        let lp = job.setup.hardware.clone().unwrap_or_default();
        let rate = legs.rate;
        if job.cancel.load(Ordering::Relaxed) {
            engine.stop_reamp();
            return self.loop_failed("cancelled".into());
        }
        if let (Leg::Ready { trip }, Some(signal)) = (legs.leg, legs.signal.as_ref()) {
            legs.takes = Duration::from_secs_f32(signal.audio.len() as f32 / rate as f32);
            if let Err(e) = engine.reamp(signal.audio.clone(), lp.output, lp.input, tail(rate, trip)) {
                return self.loop_failed(e);
            }
            legs.leg = Leg::Signal { trip };
            legs.since = Instant::now();
            job.status = Status::Playing(0.0);
            return true;
        }
        let Some(back) = engine.reamped() else {
            let gone = legs.since.elapsed();
            if matches!(legs.leg, Leg::Signal { .. }) {
                job.status = Status::Playing((gone.as_secs_f32() / legs.takes.as_secs_f32().max(1e-3)).min(1.0));
            }
            if !matches!(legs.leg, Leg::Ready { .. }) && gone > legs.takes + Duration::from_secs(5) {
                return self.loop_failed("nothing came back from the input: check the audio input is running".into());
            }
            return matches!(legs.leg, Leg::Signal { .. });
        };
        match legs.leg {
            Leg::Level => {
                let l = cap::level(&back);
                self.capture_level = Some(l);
                let said = describe(&l);
                match l.verdict {
                    Verdict::Silent | Verdict::Clipping => return self.loop_failed(said),
                    _ if lp.only_level => {
                        self.capture = None;
                        self.notice = Some(said);
                        return true;
                    }
                    Verdict::Low => self.notice = Some(said),
                    Verdict::Good => {}
                }
                let ping = legs.ping.clone();
                legs.takes = Duration::from_secs_f32(ping.len() as f32 / rate as f32);
                if let Err(e) = engine.reamp(ping, lp.output, lp.input, tail(rate, 0)) {
                    return self.loop_failed(e);
                }
                legs.leg = Leg::Ping;
                legs.since = Instant::now();
                job.status = Status::Timing;
            }
            Leg::Ping => {
                let (trip, sure) = cap::round_trip(&legs.ping, &back, (MOST_TRIP * rate as f32) as usize);
                if sure < 0.2 {
                    return self.loop_failed("the timing sweep didn't come back clearly: check nothing else feeds the input, and that the gear passes sound".into());
                }
                self.capture_trip = Some(trip);
                legs.leg = Leg::Ready { trip };
                legs.since = Instant::now();
            }
            Leg::Signal { trip } => {
                let Some(signal) = legs.signal.take() else { return self.loop_failed("the signal went missing".into()) };
                let lag = cap::refine(&signal, &back, trip, (SLIP * rate as f32) as usize, rate as f32);
                let output = cap::line_up(&back, lag, daw_engine::capture::margin(rate), signal.audio.len());
                if output.iter().any(|v| v.abs() >= 10f32.powf(cap::CLIP_DB / 20.0)) {
                    self.notice = Some("Some of the capture clipped on its way back; turn the input down and capture again for a closer model".into());
                }
                let Some(tx) = job.tx.take() else { return false };
                job.legs = None;
                job.status = Status::Training { epoch: 0, of: job.setup.epochs, esr: f32::NAN };
                let (setup, stop) = (job.setup.clone(), job.cancel.clone());
                let rec = daw_engine::capture::Recording { output, passes: vec![Vec::new()], lag: lag as isize };
                let spawned = std::thread::Builder::new().name("capture".into()).spawn(move || {
                    let done = crate::views::amp_model::library().ok_or_else(|| "there's nowhere to keep captures".to_string()).and_then(|dir| {
                        let json = crate::capture::learn(&setup, |_| signal.clone(), &rec, rate, &tx, &stop)?;
                        crate::capture::keep(&dir, &setup.name, json)
                    });
                    let _ = tx.send(Msg::Done(done));
                });
                if let Err(e) = spawned {
                    return self.loop_failed(e.to_string());
                }
            }
            Leg::Ready { .. } => {}
        }
        true
    }

    fn loop_failed(&mut self, why: String) -> bool {
        if let Some(job) = self.capture.take() {
            self.notice = Some(format!("The capture of {} didn't finish: {why}", job.setup.name));
        }
        true
    }
}

/// A level check's result in words.
pub fn describe(l: &Level) -> String {
    format!("Return peaks at {:.1} dBFS ({:.1} dBFS RMS): {}", l.peak_db, l.rms_db, l.verdict.advice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_capture_needs_a_device_and_an_input() {
        let mut s = State::new();
        let setup = Setup { hardware: Some(Loop::default()), ..Setup::new(None, 0, "Gear".into()) };
        assert!(s.start_capture(setup).is_err(), "no engine in a test, so nothing to play through");
        assert!(s.capture.is_none());
    }
}
