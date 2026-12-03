//! The built-in instruments' voices. Runs on the audio thread: never allocates.

use daw_core::{Envelope, Instrument, Wave, mix};
use daw_media::Clip;
use std::path::Path;
use std::sync::Arc;

pub const VOICES: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// Per-sample envelope steps, worked out once from an `Envelope`.
#[derive(Clone, Copy, Debug)]
struct Rates {
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl Rates {
    fn new(e: &Envelope, rate: f32) -> Self {
        let coef = |secs: f32| (-1.0 / (secs.max(0.0005) * rate) * 4.6).exp();
        Rates { attack: 1.0 / (e.attack.max(0.0005) * rate), decay: coef(e.decay), sustain: e.sustain.clamp(0.0, 1.0), release: coef(e.release) }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Adsr {
    stage: Stage,
    level: f32,
}

impl Adsr {
    fn next(&mut self, r: &Rates) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += r.attack;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level = r.sustain + (self.level - r.sustain) * r.decay;
                if (self.level - r.sustain).abs() < 1e-4 {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = r.sustain,
            Stage::Release => {
                self.level *= r.release;
                if self.level < 1e-4 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    held: bool,
    /// Released while the sustain pedal is down.
    sustained: bool,
    pitch: u8,
    velocity: f32,
    age: u64,
    amp: Adsr,
    filter: Adsr,
    phase: [f32; 2],
    ic: [f32; 2],
    zone: usize,
    at: f64,
    step: f64,
}

impl Voice {
    fn active(&self) -> bool {
        self.amp.stage != Stage::Idle
    }
}

struct SynthParams {
    wave: Wave,
    detune: f32,
    cutoff: f32,
    k: f32,
    filter_env: f32,
    amp: Rates,
    filter: Rates,
}

struct ZoneClip {
    low: u8,
    high: u8,
    root: u8,
    clip: Option<Arc<Clip>>,
}

enum Kind {
    Synth(SynthParams),
    Sampler { zones: Vec<ZoneClip>, one_shot: bool, amp: Rates },
}

/// One track's instrument and its sounding voices.
pub struct Voices {
    kind: Kind,
    voices: [Voice; VOICES],
    rate: f32,
    gain: f32,
    clock: u64,
    controls: Controls,
}

/// Controller state: the mod wheel opens the synth's filter, volume and expression scale the
/// level, the pitch wheel bends two semitones each way.
#[derive(Clone, Copy, Debug)]
struct Controls {
    sustain: bool,
    bend: f32,
    modulation: f32,
    volume: f32,
    expression: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Controls { sustain: false, bend: 0.0, modulation: 0.0, volume: 1.0, expression: 1.0 }
    }
}

fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

fn osc(wave: Wave, t: f32, dt: f32) -> f32 {
    match wave {
        Wave::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
        Wave::Square => {
            let s = if t < 0.5 { 1.0 } else { -1.0 };
            s + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt)
        }
        Wave::Triangle => 1.0 - 4.0 * (t - 0.5).abs(),
        Wave::Sine => (t * std::f32::consts::TAU).sin(),
    }
}

/// Frames between the synth filter following its envelope: often enough to sound smooth, rare
/// enough to keep its tan and exp2 off most samples.
const FILTER_STEP: usize = 8;

fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

impl Voices {
    pub fn new(instrument: &Instrument, rate: f32, clips: &dyn Fn(&Path) -> Option<Arc<Clip>>) -> Self {
        let (kind, gain_db) = match instrument {
            Instrument::Synth(s) => (
                Kind::Synth(SynthParams {
                    wave: s.wave,
                    detune: s.detune,
                    cutoff: s.cutoff.clamp(20.0, 20_000.0),
                    k: 2.0 - 2.0 * s.resonance.clamp(0.0, 0.98),
                    filter_env: s.filter_env,
                    amp: Rates::new(&s.amp, rate),
                    filter: Rates::new(&s.filter, rate),
                }),
                s.gain_db,
            ),
            Instrument::Sampler(s) => (
                Kind::Sampler {
                    zones: s.zones.iter().map(|z| ZoneClip { low: z.low, high: z.high, root: z.root, clip: clips(&z.path) }).collect(),
                    one_shot: s.one_shot,
                    amp: Rates::new(&Envelope { attack: s.attack, decay: 1.0, sustain: 1.0, release: s.release }, rate),
                },
                s.gain_db,
            ),
        };
        Voices { kind, voices: [Voice::default(); VOICES], rate, gain: mix::db_to_gain(gain_db), clock: 0, controls: Controls::default() }
    }

    pub fn clips(&self) -> impl Iterator<Item = &Arc<Clip>> {
        let zones: &[ZoneClip] = match &self.kind {
            Kind::Sampler { zones, .. } => zones,
            Kind::Synth(_) => &[],
        };
        zones.iter().filter_map(|z| z.clip.as_ref())
    }

    /// Take over the voices sounding in the instrument this one replaces, so editing the
    /// project doesn't cut notes off.
    pub fn adopt(&mut self, old: &mut Voices) {
        let same = matches!((&self.kind, &old.kind), (Kind::Synth(_), Kind::Synth(_)) | (Kind::Sampler { .. }, Kind::Sampler { .. }));
        if !same {
            return;
        }
        std::mem::swap(&mut self.voices, &mut old.voices);
        self.clock = old.clock;
        self.controls = old.controls;
        if let Kind::Sampler { zones, .. } = &self.kind {
            for v in &mut self.voices {
                if v.zone >= zones.len() {
                    v.amp.stage = Stage::Idle;
                }
            }
        }
    }

    pub fn note_on(&mut self, pitch: u8, velocity: u8) {
        if velocity == 0 {
            return self.note_off(pitch);
        }
        let (zone, step) = match &self.kind {
            Kind::Synth(_) => (0, 0.0),
            Kind::Sampler { zones, .. } => {
                let Some((i, z)) = zones.iter().enumerate().filter(|(_, z)| (z.low..=z.high).contains(&pitch)).min_by_key(|(_, z)| z.high - z.low) else { return };
                let Some(clip) = &z.clip else { return };
                let _ = clip;
                (i, ((pitch as f64 - z.root as f64) / 12.0).exp2())
            }
        };
        self.clock += 1;
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active())
            .or_else(|| self.voices.iter().enumerate().filter(|(_, v)| !v.held).min_by_key(|(_, v)| v.age).map(|(i, _)| i))
            .unwrap_or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(i, _)| i));
        let v = &mut self.voices[slot];
        let keep = if v.active() { v.phase } else { [0.0, 0.37] };
        *v = Voice { held: true, pitch, velocity: velocity as f32 / 127.0, age: self.clock, phase: keep, zone, step, ..Voice::default() };
        v.amp.stage = Stage::Attack;
        v.filter.stage = Stage::Attack;
    }

    pub fn note_off(&mut self, pitch: u8) {
        let one_shot = matches!(self.kind, Kind::Sampler { one_shot: true, .. });
        let sustain = self.controls.sustain;
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch) {
            v.held = false;
            if sustain {
                v.sustained = true;
            } else if !one_shot {
                v.amp.stage = Stage::Release;
                v.filter.stage = Stage::Release;
            }
        }
    }

    /// Play a note, controller or pitch bend message.
    pub fn message(&mut self, [status, a, b]: [u8; 3]) {
        let (a, b) = (a & 0x7F, b & 0x7F);
        match status & 0xF0 {
            0x90 if b > 0 => self.note_on(a, b),
            0x80 | 0x90 => self.note_off(a),
            0xE0 => self.controls.bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0 * 2.0,
            0xB0 => match a {
                1 => self.controls.modulation = b as f32 / 127.0,
                7 => self.controls.volume = (b as f32 / 127.0).powi(2),
                11 => self.controls.expression = (b as f32 / 127.0).powi(2),
                64 => self.set_sustain(b >= 64),
                120 | 123 => self.release_all(),
                121 => self.reset_controllers(),
                _ => {}
            },
            _ => {}
        }
    }

    fn set_sustain(&mut self, on: bool) {
        self.controls.sustain = on;
        if on {
            return;
        }
        let one_shot = matches!(self.kind, Kind::Sampler { one_shot: true, .. });
        for v in self.voices.iter_mut().filter(|v| v.sustained) {
            v.sustained = false;
            if !one_shot {
                v.amp.stage = Stage::Release;
                v.filter.stage = Stage::Release;
            }
        }
    }

    /// Back to no pedal, no bend and full level, as before a transport jump replays them.
    pub fn reset_controllers(&mut self) {
        self.set_sustain(false);
        self.controls = Controls::default();
    }

    /// Release every held note, as when the transport stops or jumps.
    pub fn release_all(&mut self) {
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.sustained = false;
            v.amp.stage = Stage::Release;
            v.filter.stage = Stage::Release;
        }
    }

    /// Add `out.len() / 2` frames of the voices into interleaved stereo `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        let rate = self.rate;
        let c = self.controls;
        let gain = self.gain * c.volume * c.expression;
        let bend = (c.bend / 12.0).exp2();
        match &self.kind {
            Kind::Synth(p) => {
                let nyquist = rate * 0.45;
                let detune = (p.detune / 1200.0).exp2();
                let cutoff = p.cutoff * (c.modulation * 4.0).exp2();
                for v in self.voices.iter_mut().filter(|v| v.active()) {
                    let f = hz(v.pitch as f32) * bend;
                    let dt = [f / rate, f * detune / rate];
                    let vel = v.velocity * v.velocity;
                    let (mut g, mut a1) = (0.0, 0.0);
                    for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let a = v.amp.next(&p.amp);
                        let fe = v.filter.next(&p.filter);
                        let mut s = 0.0;
                        for o in 0..2 {
                            s += osc(p.wave, v.phase[o], dt[o]);
                            v.phase[o] = (v.phase[o] + dt[o]).fract();
                        }
                        if i % FILTER_STEP == 0 {
                            let fc = (cutoff * (p.filter_env * fe * (0.5 + 0.5 * v.velocity)).exp2()).min(nyquist);
                            g = (std::f32::consts::PI * fc / rate).tan();
                            a1 = 1.0 / (1.0 + g * (g + p.k));
                        }
                        let v1 = a1 * (v.ic[0] + g * (s * 0.5 - v.ic[1]));
                        let v2 = v.ic[1] + g * v1;
                        v.ic = [2.0 * v1 - v.ic[0], 2.0 * v2 - v.ic[1]];
                        let y = v2 * a * vel * gain;
                        frame[0] += y;
                        frame[1] += y;
                        if !v.active() {
                            break;
                        }
                    }
                }
            }
            Kind::Sampler { zones, amp, .. } => {
                for v in self.voices.iter_mut().filter(|v| v.active()) {
                    let Some(clip) = zones.get(v.zone).and_then(|z| z.clip.as_ref()) else {
                        v.amp.stage = Stage::Idle;
                        continue;
                    };
                    let step = v.step * bend as f64 * clip.rate as f64 / rate as f64;
                    let frames = clip.frames();
                    let level = v.velocity * gain;
                    for frame in out.as_chunks_mut::<2>().0 {
                        let i = v.at as usize;
                        if i + 1 >= frames {
                            v.amp.stage = Stage::Idle;
                            break;
                        }
                        let (Some(x0), Some(x1)) = (clip.frame(i), clip.frame(i + 1)) else {
                            v.at += step;
                            continue;
                        };
                        let t = (v.at - i as f64) as f32;
                        let e = v.amp.next(amp) * level;
                        frame[0] += (x0[0] + (x1[0] - x0[0]) * t) * e;
                        frame[1] += (x0[1] + (x1[1] - x0[1]) * t) * e;
                        v.at += step;
                        if !v.active() {
                            break;
                        }
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub fn bend(&self) -> f32 {
        self.controls.bend
    }

    #[cfg(test)]
    pub fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synth_note_sounds_then_fades_after_release() {
        let mut v = Voices::new(&Instrument::Synth(Default::default()), 48_000.0, &|_| None);
        v.note_on(69, 100);
        let mut out = vec![0.0; 9600];
        v.render(&mut out);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05, "{peak}");
        v.note_off(69);
        let mut tail = vec![0.0; 96_000];
        v.render(&mut tail);
        assert_eq!(v.sounding(), 0);
        assert!(tail[tail.len() - 200..].iter().all(|s| s.abs() < 1e-6));
    }

    #[test]
    fn the_sustain_pedal_holds_released_notes_until_it_lifts() {
        let mut v = Voices::new(&Instrument::Synth(Default::default()), 48_000.0, &|_| None);
        let mut buf = vec![0.0; 2 * 4800];
        v.message([0xB0, 64, 127]);
        v.message([0x90, 60, 100]);
        v.message([0x80, 60, 0]);
        v.render(&mut buf);
        let quiet = |buf: &[f32]| buf[buf.len() - 200..].iter().all(|s| s.abs() < 1e-4);
        assert!(!quiet(&buf));
        v.message([0xB0, 64, 0]);
        for _ in 0..20 {
            buf.fill(0.0);
            v.render(&mut buf);
        }
        assert!(quiet(&buf));
        v.message([0xE0, 0x7F, 0x7F]);
        assert!((v.bend() - 2.0).abs() < 1e-3);
        v.message([0xB0, 121, 0]);
        assert_eq!(v.bend(), 0.0);
    }

    #[test]
    fn the_sampler_plays_an_octave_up_at_double_speed() {
        let clip = Arc::new(Clip::from_planes("s.wav", 48_000, [(0..1000).map(|i| i as f32 / 1000.0).collect(), vec![0.0; 1000]]));
        let mut s = daw_core::Sampler { attack: 0.0, ..Default::default() };
        s.add("s.wav".into(), 60);
        let found = clip.clone();
        let mut v = Voices::new(&Instrument::Sampler(s), 48_000.0, &move |_| Some(found.clone()));
        v.note_on(72, 127);
        let mut out = vec![0.0; 400];
        v.render(&mut out);
        assert!((out[100 * 2] - 0.2).abs() < 0.01, "{}", out[200]);
        let mut rest = vec![0.0; 2000];
        v.render(&mut rest);
        assert_eq!(v.sounding(), 0);
    }
}
