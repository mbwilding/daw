//! The Synthesiser's voices. Runs on the audio thread: never allocates once built.

mod filter;
pub mod tables;

pub use filter::response as filter_response;
pub use tables::{Wavetable, builtin as wavetable};

use crate::modulate::lfo_at;
use daw_core::synthesiser::*;
use filter::{Tuned, VoiceFilter, soft};
use std::sync::Arc;

/// Frames between modulation updates.
const CTRL: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
}

/// Progress `t` along a curve from −1 (fast then slow) through 0 (straight) to 1 (slow then fast).
fn curve(t: f32, c: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let k = c * 6.0;
    if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
}

#[derive(Clone, Copy, Debug, Default)]
struct EnvRun {
    stage: Stage,
    p: f32,
    level: f32,
    from: f32,
}

impl EnvRun {
    fn start(&mut self) {
        (self.stage, self.p, self.from) = (Stage::Attack, 0.0, self.level);
    }

    fn release(&mut self) {
        if self.stage != Stage::Idle {
            (self.stage, self.p, self.from) = (Stage::Release, 0.0, self.level);
        }
    }

    /// Step `h` seconds with times `[attack, hold, decay, sustain, release]`.
    fn tick(&mut self, e: &Env, t: &[f32], h: f32) -> f32 {
        let step = |p: &mut f32, secs: f32| {
            *p += if secs <= 1e-4 { 1.0 } else { h / secs };
            *p >= 1.0
        };
        let sustain = t[3].clamp(0.0, 1.0);
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                let done = step(&mut self.p, t[0]);
                self.level = self.from + (1.0 - self.from) * curve(self.p, e.attack_curve);
                if done {
                    (self.stage, self.p, self.level) = (Stage::Hold, 0.0, 1.0);
                }
            }
            Stage::Hold => {
                if step(&mut self.p, t[1]) {
                    (self.stage, self.p) = (Stage::Decay, 0.0);
                }
            }
            Stage::Decay => {
                let done = step(&mut self.p, t[2]);
                self.level = sustain + (1.0 - sustain) * (1.0 - curve(self.p, e.decay_curve));
                if done {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = sustain,
            Stage::Release => {
                let done = step(&mut self.p, t[4]);
                self.level = self.from * (1.0 - curve(self.p, e.release_curve));
                if done || self.level < 1e-5 {
                    (self.stage, self.level) = (Stage::Idle, 0.0);
                }
            }
        }
        self.level
    }
}

#[derive(Clone, Copy, Debug)]
struct LfoRun {
    phase: f32,
    age: f32,
    chaos: [f32; 3],
    value: f32,
}

impl Default for LfoRun {
    fn default() -> Self {
        LfoRun { phase: 0.0, age: 0.0, chaos: [0.1, 0.0, 0.0], value: 0.0 }
    }
}

impl LfoRun {
    fn tick(&mut self, l: &SynthLfo, hz: f32, rise: f32, h: f32, envelope: bool) -> f32 {
        self.age += h;
        let v = match l.chaos {
            Chaos::Off => {
                self.phase += hz * h;
                if envelope {
                    self.phase = self.phase.min(0.9999);
                } else {
                    self.phase = self.phase.fract();
                }
                if l.lfo.steps.is_empty() { 0.0 } else { lfo_at(&l.lfo, self.phase + l.lfo.phase, l.lfo.balance, l.lfo.glide, |i| l.lfo.steps[i].value) }
            }
            chaos => {
                let steps = ((hz * h * 200.0).ceil() as usize).clamp(1, 64);
                let dt = (hz * h * 2.0 / steps as f32).min(0.02);
                let [mut x, mut y, mut z] = self.chaos;
                for _ in 0..steps {
                    let (dx, dy, dz) = match chaos {
                        Chaos::Lorenz => (10.0 * (y - x), x * (28.0 - z) - y, x * y - 8.0 / 3.0 * z),
                        _ => (-y - z, x + 0.2 * y, 0.2 + z * (x - 5.7)),
                    };
                    (x, y, z) = (x + dx * dt, y + dy * dt, z + dz * dt);
                }
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    (x, y, z) = (0.1, 0.0, 0.0);
                }
                self.chaos = [x, y, z];
                (x / if chaos == Chaos::Lorenz { 20.0 } else { 10.0 }).clamp(-1.0, 1.0)
            }
        };
        let fade = if rise > 0.0 { (self.age / rise).min(1.0) } else { 1.0 };
        self.value = v * fade;
        self.value
    }
}

#[derive(Clone)]
struct Voice {
    held: bool,
    sustained: bool,
    channel: u8,
    pitch: u8,
    velocity: f32,
    random: f32,
    age: u64,
    note: f32,
    glide_from: f32,
    glide_p: f32,
    envs: [EnvRun; ENVS],
    lfos: [LfoRun; LFOS],
    vals: [f32; PARAM_COUNT],
    phases: [[f32; UNISON]; OSCS],
    sub_phase: f32,
    noise: [f32; 4],
    fm: [[f32; CTRL]; OSCS],
    filters: [VoiceFilter; FILTERS],
    amp: f32,
}

impl Voice {
    fn new(vals: [f32; PARAM_COUNT]) -> Voice {
        Voice {
            held: false,
            sustained: false,
            channel: 0,
            pitch: 0,
            velocity: 0.0,
            random: 0.0,
            age: 0,
            note: 0.0,
            glide_from: 0.0,
            glide_p: 1.0,
            envs: [EnvRun::default(); ENVS],
            lfos: [LfoRun::default(); LFOS],
            vals,
            phases: [[0.0; UNISON]; OSCS],
            sub_phase: 0.0,
            noise: [0.0; 4],
            fm: [[0.0; CTRL]; OSCS],
            filters: [VoiceFilter::default(), VoiceFilter::default()],
            amp: 0.0,
        }
    }

    fn active(&self) -> bool {
        self.envs[0].stage != Stage::Idle
    }

    fn release(&mut self) {
        self.envs.iter_mut().for_each(EnvRun::release);
    }

    fn pitch_now(&self) -> f32 {
        self.glide_from + (self.note - self.glide_from) * self.glide_p.min(1.0)
    }
}

#[derive(Clone, Copy, Debug)]
struct Member {
    bend: f32,
    pressure: f32,
    timbre: f32,
}

impl Default for Member {
    fn default() -> Self {
        Member { bend: 0.0, pressure: 0.0, timbre: 0.5 }
    }
}

#[derive(Clone, Copy, Debug)]
struct Controls {
    sustain: bool,
    bend: f32,
    wheel: f32,
    pressure: f32,
    volume: f32,
    expression: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Controls { sustain: false, bend: 0.0, wheel: 0.0, pressure: 0.0, volume: 1.0, expression: 1.0 }
    }
}

fn random(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32
}

fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

fn pan_gains(p: f32) -> [f32; 2] {
    let a = (p.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    [a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2]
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

type Buses = [[[f32; 2]; CTRL]; 3];

#[inline]
fn send(bufs: &mut Buses, to: Send, i: usize, l: f32, r: f32) {
    let mut add = |k: usize| {
        bufs[k][i][0] += l;
        bufs[k][i][1] += r;
    };
    match to {
        Send::A => add(0),
        Send::B => add(1),
        Send::Both => {
            add(0);
            add(1);
        }
        Send::Direct => add(2),
    }
}

fn sub_wave(shape: SubShape, t: f32, dt: f32) -> f32 {
    match shape {
        SubShape::Sine => (t * std::f32::consts::TAU).sin(),
        SubShape::Triangle => 4.0 * ((t + 0.75).fract() - 0.5).abs() - 1.0,
        SubShape::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
        SubShape::Square => (if t < 0.5 { 1.0 } else { -1.0 }) + poly_blep(t, dt) - poly_blep((t + 0.5).fract(), dt),
    }
}

/// A cycle bent from point `t` by `w` at `a`.
#[inline]
fn warp_phase(w: Warp, a: f32, t: f32, src: f32) -> f32 {
    match w {
        Warp::Sync => (t * (1.0 + a * 15.0)).fract(),
        Warp::BendPlus | Warp::BendMinus => {
            let e = if w == Warp::BendPlus { 1.0 + a * 3.0 } else { 1.0 / (1.0 + a * 3.0) };
            if t < 0.5 { 0.5 * (2.0 * t).powf(e) } else { 1.0 - 0.5 * (2.0 - 2.0 * t).powf(e) }
        }
        Warp::Pwm => {
            let w = 1.0 - a * 0.95;
            if t < w { t / w } else { 0.0 }
        }
        Warp::Asym => {
            let m = 0.5 - a * 0.45;
            if t < m { 0.5 * t / m } else { 0.5 + 0.5 * (t - m) / (1.0 - m) }
        }
        Warp::Mirror => {
            let m = if t < 0.5 { 2.0 * t } else { 2.0 - 2.0 * t };
            (t + (m - t) * a).clamp(0.0, 0.99999)
        }
        Warp::Fm => (t + a * 2.0 * src).rem_euclid(1.0),
        _ => t,
    }
}

#[inline]
fn warp_out(w: Warp, a: f32, t: f32, x: f32, src: f32) -> f32 {
    match w {
        Warp::Flip if t >= 1.0 - a => -x,
        Warp::Quantise if a > 0.0 => {
            let q = 2.0 + (1.0 - a) * 62.0;
            (x * q).round() / q
        }
        Warp::Am => x * (1.0 - a + a * (0.5 + 0.5 * src)),
        Warp::Ring => x * (1.0 - a + a * src),
        Warp::Pwm if t >= 1.0 - a * 0.95 => 0.0,
        _ => x,
    }
}

/// One track's Synthesiser and its sounding voices.
pub struct SynthEngine {
    s: Synthesiser,
    tables: [Arc<Wavetable>; OSCS],
    rate: f32,
    base: [f32; PARAM_COUNT],
    base_n: [f32; PARAM_COUNT],
    routes: Vec<Route>,
    voices: Vec<Voice>,
    free: [LfoRun; LFOS],
    held: Vec<(u8, u8)>,
    clock: u64,
    last_pitch: Option<f32>,
    bpm: f32,
    ctl: Controls,
    members: [Member; 16],
    seed: u32,
}

impl SynthEngine {
    pub fn new(s: &Synthesiser, rate: f32) -> SynthEngine {
        let base = s.values();
        let params = Synthesiser::params();
        let base_n = std::array::from_fn(|i| params[i].normalise(base[i]));
        SynthEngine {
            s: s.clone(),
            tables: std::array::from_fn(|o| wavetable(s.oscs[o].table)),
            rate,
            base,
            base_n,
            routes: s.matrix.iter().filter(|r| r.on && (r.target as usize) < PARAM_COUNT).copied().collect(),
            voices: (0..VOICES).map(|_| Voice::new(base)).collect(),
            free: [LfoRun::default(); LFOS],
            held: Vec::with_capacity(128),
            clock: 0,
            last_pitch: None,
            bpm: 120.0,
            ctl: Controls::default(),
            members: [Member::default(); 16],
            seed: 0x9E37_79B9,
        }
    }

    /// Take over what's sounding in the engine this one replaces.
    pub fn adopt(&mut self, old: &mut SynthEngine) {
        std::mem::swap(&mut self.voices, &mut old.voices);
        std::mem::swap(&mut self.held, &mut old.held);
        (self.free, self.clock, self.last_pitch, self.bpm, self.ctl, self.members, self.seed) = (old.free, old.clock, old.last_pitch, old.bpm, old.ctl, old.members, old.seed);
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        self.bpm = bpm.max(1.0);
    }

    pub fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }

    fn polyphony(&self) -> usize {
        if self.s.voicing.mono { 1 } else { (self.s.voicing.polyphony as usize).clamp(1, VOICES) }
    }

    fn start_voice(&mut self, slot: usize, channel: u8, pitch: u8, velocity: u8, glide_from: Option<f32>, retrigger: bool) {
        let r = random(&mut self.seed);
        let mut phases = [[0.0; UNISON]; OSCS];
        for (o, osc) in self.s.oscs.iter().enumerate() {
            for p in phases[o].iter_mut() {
                *p = if osc.random_phase { random(&mut self.seed) } else { osc.phase };
            }
        }
        self.clock += 1;
        let glide = self.s.glide;
        let v = &mut self.voices[slot];
        let fresh = !v.active();
        v.held = true;
        v.sustained = false;
        v.channel = channel;
        v.pitch = pitch;
        v.velocity = velocity as f32 / 127.0;
        v.age = self.clock;
        v.random = r;
        let from = glide_from.filter(|_| glide > 0.0);
        v.glide_from = from.unwrap_or(pitch as f32);
        v.glide_p = if from.is_some() { 0.0 } else { 1.0 };
        v.note = pitch as f32;
        if retrigger {
            if fresh {
                v.phases = phases;
                v.sub_phase = 0.0;
                v.filters.iter_mut().for_each(VoiceFilter::clear);
                v.amp = 0.0;
                v.envs = [EnvRun::default(); ENVS];
            }
            v.envs.iter_mut().for_each(EnvRun::start);
            for (run, l) in v.lfos.iter_mut().zip(&self.s.lfos) {
                if l.mode != LfoMode::Free {
                    *run = LfoRun { phase: 0.0, age: 0.0, ..*run };
                }
            }
        }
        self.last_pitch = Some(pitch as f32);
    }

    fn note_on(&mut self, channel: u8, pitch: u8, velocity: u8) {
        if self.held.len() < self.held.capacity() {
            self.held.push((channel, pitch));
        }
        let glide_always = self.s.voicing.always_glide;
        if self.s.voicing.mono {
            let overlapping = self.voices[0].active() && self.voices[0].held;
            let from = if overlapping || glide_always { self.voices[0].active().then_some(self.voices[0].pitch_now()).or(self.last_pitch) } else { None };
            let retrigger = !(overlapping && self.s.voicing.legato);
            return self.start_voice(0, channel, pitch, velocity, from, retrigger);
        }
        let poly = self.polyphony();
        let slot = (0..poly)
            .find(|&i| !self.voices[i].active())
            .or_else(|| (0..poly).filter(|&i| !self.voices[i].held).min_by_key(|&i| self.voices[i].age))
            .unwrap_or_else(|| (0..poly).min_by_key(|&i| self.voices[i].age).unwrap_or(0));
        let from = if glide_always { self.last_pitch } else { None };
        self.start_voice(slot, channel, pitch, velocity, from, true);
    }

    fn note_off(&mut self, channel: u8, pitch: u8) {
        if let Some(i) = self.held.iter().rposition(|&n| n == (channel, pitch)) {
            self.held.remove(i);
        }
        if self.s.voicing.mono {
            let v = &self.voices[0];
            if v.held && v.pitch == pitch && v.channel == channel {
                if let Some(&(ch, back)) = self.held.last() {
                    let from = Some(self.voices[0].pitch_now());
                    let velocity = (self.voices[0].velocity * 127.0) as u8;
                    self.start_voice(0, ch, back, velocity, from, false);
                    return;
                }
            } else {
                return;
            }
        }
        let sustain = self.ctl.sustain;
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch && v.channel == channel) {
            v.held = false;
            if sustain {
                v.sustained = true;
            } else {
                v.release();
            }
        }
    }

    fn set_sustain(&mut self, on: bool) {
        self.ctl.sustain = on;
        if !on {
            for v in self.voices.iter_mut().filter(|v| v.sustained) {
                v.sustained = false;
                v.release();
            }
        }
    }

    pub fn reset_controllers(&mut self) {
        self.set_sustain(false);
        self.ctl = Controls::default();
        self.members = [Member::default(); 16];
    }

    pub fn release_all(&mut self) {
        self.held.clear();
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            v.held = false;
            v.sustained = false;
            v.release();
        }
    }

    /// Play a note, controller or bend. Channels 2 to 16 are MPE members.
    pub fn message(&mut self, [status, a, b]: [u8; 3]) {
        let (a, b) = (a & 0x7F, b & 0x7F);
        let ch = status & 0x0F;
        let m = &mut self.members[ch as usize];
        let bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0;
        match status & 0xF0 {
            0x90 if b > 0 => self.note_on(ch, a, b),
            0x80 | 0x90 => self.note_off(ch, a),
            0xE0 if ch > 0 => m.bend = bend * daw_core::expression::PITCH_RANGE,
            0xD0 if ch > 0 => m.pressure = a as f32 / 127.0,
            0xB0 if ch > 0 && a == 74 => m.timbre = b as f32 / 127.0,
            0xE0 => self.ctl.bend = bend,
            0xD0 => self.ctl.pressure = a as f32 / 127.0,
            0xB0 => match a {
                1 => self.ctl.wheel = b as f32 / 127.0,
                7 => self.ctl.volume = (b as f32 / 127.0).powi(2),
                11 => self.ctl.expression = (b as f32 / 127.0).powi(2),
                64 => self.set_sustain(b >= 64),
                74 => self.members[0].timbre = b as f32 / 127.0,
                120 | 123 => self.release_all(),
                121 => self.reset_controllers(),
                _ => {}
            },
            _ => {}
        }
    }

    fn lfo_hz(&self, k: usize, vals: &[f32; PARAM_COUNT]) -> f32 {
        let l = &self.s.lfos[k].lfo;
        match l.sync {
            Some(bars) => self.bpm / 60.0 / (bars * 4.0 * l.offset).max(1e-3),
            None => vals[LFO_START + k * LFO_PARAMS],
        }
    }

    /// Add `out.len() / 2` frames into interleaved stereo `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        for block in out.chunks_mut(CTRL * 2) {
            self.block(block);
        }
    }

    fn block(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        let h = n as f32 / self.rate;
        let lfos = self.s.lfos.len().min(LFOS);
        for k in 0..lfos {
            if self.s.lfos[k].mode == LfoMode::Free {
                let hz = self.lfo_hz(k, &self.base);
                self.free[k].tick(&self.s.lfos[k], hz, 0.0, h, false);
            }
        }
        let global = self.ctl.volume * self.ctl.expression;
        let mut voices = std::mem::take(&mut self.voices);
        for v in voices.iter_mut().filter(|v| v.active()) {
            self.voice_block(v, out, n, h, global);
        }
        self.voices = voices;
    }

    fn source(&self, v: &Voice, s: ModSource) -> f32 {
        let m = self.members[v.channel as usize];
        match s {
            ModSource::Velocity => v.velocity,
            ModSource::Note => v.pitch as f32 / 127.0,
            ModSource::ModWheel => self.ctl.wheel,
            ModSource::Aftertouch => self.ctl.pressure.max(m.pressure),
            ModSource::PitchBend => (self.ctl.bend + m.bend / daw_core::expression::PITCH_RANGE).clamp(-1.0, 1.0),
            ModSource::Timbre => m.timbre,
            ModSource::Random => v.random,
            ModSource::Env(i) => v.envs.get(i as usize).map_or(0.0, |e| e.level),
            ModSource::Lfo(i) => match self.s.lfos.get(i as usize) {
                Some(l) if l.mode == LfoMode::Free => self.free[i as usize].value,
                Some(_) => v.lfos[i as usize].value,
                None => 0.0,
            },
            ModSource::Macro(i) => self.base.get(MACRO_START + i as usize).copied().unwrap_or(0.0),
        }
    }

    fn voice_block(&mut self, v: &mut Voice, out: &mut [f32], n: usize, h: f32, global: f32) {
        let rate = self.rate;
        for (e, run) in v.envs.iter_mut().enumerate() {
            let t = &v.vals[ENV_START + e * ENV_PARAMS..ENV_START + (e + 1) * ENV_PARAMS];
            run.tick(&self.s.envs[e], t, h);
        }
        for k in 0..self.s.lfos.len().min(LFOS) {
            let l = &self.s.lfos[k];
            if l.mode != LfoMode::Free {
                let hz = self.lfo_hz(k, &v.vals);
                let rise = v.vals[LFO_START + k * LFO_PARAMS + 1];
                v.lfos[k].tick(l, hz, rise, h, l.mode == LfoMode::Envelope);
            }
        }
        let params = Synthesiser::params();
        v.vals = self.base;
        let mut acc = [0.0f32; PARAM_COUNT];
        for r in &self.routes {
            let mut x = self.source(v, r.source);
            if !r.source.bipolar() && r.bipolar {
                x = 2.0 * x - 1.0;
            }
            if r.curve != 0.0 {
                x = x.signum() * curve(x.abs(), r.curve);
            }
            if let Some(aux) = r.aux {
                x *= self.source(v, aux);
            }
            acc[r.target as usize] += r.amount * x;
        }
        for r in &self.routes {
            let t = r.target as usize;
            v.vals[t] = params[t].denormalise(self.base_n[t] + acc[t]);
        }
        if self.s.glide > 0.0 && v.glide_p < 1.0 {
            v.glide_p = (v.glide_p + h / v.vals[GLIDE].max(1e-3)).min(1.0);
        }
        let m = self.members[v.channel as usize];
        let pitch = v.pitch_now() + self.ctl.bend * self.s.voicing.bend_range + m.bend;
        let vals = v.vals;

        let mut bufs = [[[0.0f32; 2]; CTRL]; 3];

        for o in 0..OSCS {
            let osc = &self.s.oscs[o];
            if !osc.on {
                continue;
            }
            let b = OSC_START + o * OSC_PARAMS;
            let units = (osc.unison as usize).clamp(1, UNISON);
            let note = pitch + osc.octave as f32 * 12.0 + vals[b + OSC_SEMITONES] + vals[b + OSC_FINE] / 100.0;
            let (level, pan, detune, blend, width) = (vals[b + 1], vals[b + 2], vals[b + 5], vals[b + 6], vals[b + 7]);
            let mut dts = [0.0f32; UNISON];
            let mut gains = [[0.0f32; 2]; UNISON];
            let mut weights = [0.0f32; UNISON];
            let mut norm = 0.0;
            for j in 0..units {
                let spread = if units == 1 { 0.0 } else { 2.0 * j as f32 / (units - 1) as f32 - 1.0 };
                dts[j] = hz(note + spread * detune) / rate;
                let w = if units == 1 { 1.0 } else { 1.0 - spread.abs() * (1.0 - blend) };
                weights[j] = w;
                norm += w * w;
                let g = pan_gains(pan + spread * width);
                gains[j] = [g[0] * w * level, g[1] * w * level];
            }
            let norm = 1.0 / norm.max(1e-6).sqrt();
            for j in 0..units {
                weights[j] *= norm;
                gains[j][0] *= norm;
                gains[j][1] *= norm;
            }
            let (w0, w1) = (osc.warps[0], osc.warps[1]);
            let (a0, a1) = (vals[b + 9], vals[b + 10]);
            let sync = [(w0, a0), (w1, a1)].iter().map(|&(w, a)| if w == Warp::Sync { 1.0 + a * 15.0 } else { 1.0 }).fold(1.0, f32::max);
            let table = &self.tables[o];
            let level_i = table.level(dts[units - 1] * sync);
            let position = vals[b + OSC_POSITION];
            let src = if o == 0 { v.fm[OSCS - 1] } else { v.fm[o - 1] };
            let phases = &mut v.phases[o];
            let mut mono = [0.0f32; CTRL];
            for i in 0..n {
                let s = src[i];
                let (mut l, mut r, mut m) = (0.0, 0.0, 0.0);
                for j in 0..units {
                    let t0 = phases[j];
                    let t1 = warp_phase(w0, a0, t0, s);
                    let t2 = warp_phase(w1, a1, t1, s);
                    let mut x = table.read(level_i, position, t2);
                    x = warp_out(w0, a0, t0, x, s);
                    x = warp_out(w1, a1, t0, x, s);
                    m += x * weights[j];
                    l += x * gains[j][0];
                    r += x * gains[j][1];
                    let p = t0 + dts[j];
                    phases[j] = if p >= 1.0 { p - 1.0 } else { p };
                }
                mono[i] = m;
                send(&mut bufs, osc.send, i, l, r);
            }
            v.fm[o] = mono;
        }

        if self.s.sub.on {
            let sub = &self.s.sub;
            let dt = hz(pitch - 12.0 * sub.octave.min(2) as f32) / rate;
            let g = pan_gains(vals[SUB_START + 1]);
            let level = vals[SUB_START];
            for i in 0..n {
                let x = sub_wave(sub.shape, v.sub_phase, dt) * level;
                v.sub_phase = (v.sub_phase + dt).fract();
                send(&mut bufs, sub.send, i, x * g[0], x * g[1]);
            }
        }

        if self.s.noise.on {
            let noise = &self.s.noise;
            let g = pan_gains(vals[NOISE_START + 1]);
            let level = vals[NOISE_START];
            for i in 0..n {
                let white = random(&mut self.seed) * 2.0 - 1.0;
                let st = &mut v.noise;
                let x = match noise.colour {
                    NoiseColour::White => white,
                    NoiseColour::Pink => {
                        st[0] = 0.99765 * st[0] + white * 0.099046;
                        st[1] = 0.963 * st[1] + white * 0.2965164;
                        st[2] = 0.57 * st[2] + white * 1.0526913;
                        (st[0] + st[1] + st[2] + white * 0.1848) * 0.25
                    }
                    NoiseColour::Brown => {
                        st[3] = (st[3] + white * 0.04).clamp(-1.0, 1.0) * 0.998;
                        st[3] * 2.5
                    }
                    NoiseColour::Crackle => {
                        if white.abs() > 0.9985 { white.signum() } else { 0.0 }
                    }
                };
                let x = x * level;
                send(&mut bufs, noise.send, i, x * g[0], x * g[1]);
            }
        }

        let [mut a, mut bb, direct] = bufs;
        let tune = |k: usize| {
            let f = &self.s.filters[k];
            let b = FILTER_START + k * FILTER_PARAMS;
            let fc = vals[b + FILTER_CUTOFF] * ((pitch - 60.0) / 12.0 * vals[b + 5]).exp2();
            Tuned::new(f, fc, vals[b + 1], vals[b + 2], vals[b + 3], vals[b + 4], rate)
        };
        let (fa, fb) = (self.s.filters[0].on, self.s.filters[1].on);
        if fa {
            v.filters[0].process(&tune(0), &mut a[..n]);
        }
        match self.s.routing {
            FilterRouting::Serial => {
                for i in 0..n {
                    bb[i][0] += a[i][0];
                    bb[i][1] += a[i][1];
                }
                if fb {
                    v.filters[1].process(&tune(1), &mut bb[..n]);
                }
            }
            FilterRouting::Parallel => {
                if fb {
                    v.filters[1].process(&tune(1), &mut bb[..n]);
                }
                for i in 0..n {
                    bb[i][0] += a[i][0];
                    bb[i][1] += a[i][1];
                }
            }
        }

        let vs = self.s.voicing.velocity.clamp(0.0, 1.0);
        let target = v.envs[0].level * (1.0 - vs + vs * v.velocity * v.velocity) * daw_core::mix::db_to_gain(vals[GAIN]) * global * 0.5;
        let step = (target - v.amp) / n as f32;
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            v.amp += step;
            let l = bb[i][0] + direct[i][0];
            let r = bb[i][1] + direct[i][1];
            frame[0] += soft(l * v.amp * 0.5) * 2.0;
            frame[1] += soft(r * v.amp * 0.5) * 2.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn run(e: &mut SynthEngine, secs: f32) -> Vec<f32> {
        let mut out = vec![0.0; (secs * RATE) as usize * 2];
        e.render(&mut out);
        out
    }

    fn peak(b: &[f32]) -> f32 {
        b.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    fn crossings(b: &[f32]) -> usize {
        let l: Vec<f32> = b.chunks(2).map(|f| f[0]).collect();
        l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    #[test]
    fn a_note_sounds_at_its_pitch_then_fades_after_release() {
        let mut s = Synthesiser::default();
        s.oscs[0].position = 0.0;
        s.oscs[0].random_phase = false;
        s.filters[0].on = false;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 0.5);
        assert!(peak(&out) > 0.05);
        let c = crossings(&out[24_000..]);
        assert!((c as f32 - 440.0 * 0.25).abs() <= 2.0, "{c}");
        e.message([0x80, 69, 0]);
        let tail = run(&mut e, 1.0);
        assert_eq!(e.sounding(), 0);
        assert!(peak(&tail[tail.len() - 200..]) < 1e-6);
    }

    #[test]
    fn unison_spreads_voices_across_the_stereo_field() {
        let mut s = Synthesiser::default();
        s.oscs[0].unison = 7;
        s.oscs[0].detune = 0.3;
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.5);
        let diff: f32 = out.chunks(2).map(|f| (f[0] - f[1]).abs()).sum();
        assert!(diff > 1.0, "{diff}");
        let mut mono = s.clone();
        mono.oscs[0].width = 0.0;
        let mut e = SynthEngine::new(&mono, RATE);
        e.message([0x90, 57, 100]);
        let out = run(&mut e, 0.2);
        assert!(out.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-4));
    }

    #[test]
    fn an_lfo_routed_to_pitch_wobbles_it_and_a_macro_moves_the_cutoff() {
        let mut s = Synthesiser::default();
        s.oscs[0].position = 0.0;
        s.filters[0].on = false;
        s.lfos[0].lfo.rate_hz = 1.0;
        s.connect(ModSource::Lfo(0), (OSC_START + OSC_SEMITONES) as u16, 0.25);
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 69, 100]);
        let out = run(&mut e, 1.0);
        let first = crossings(&out[..24_000]);
        let second = crossings(&out[24_000..48_000]);
        assert!(first.abs_diff(second) > 20, "{first} {second}");

        let bright = |m: f32| {
            let mut s = Synthesiser::default();
            s.filters[0].cutoff = 200.0;
            s.matrix.clear();
            s.connect(ModSource::Macro(0), (FILTER_START + FILTER_CUTOFF) as u16, 0.5);
            s.macros[0] = m;
            let mut e = SynthEngine::new(&s, RATE);
            e.message([0x90, 45, 100]);
            let out = run(&mut e, 0.3);
            out.chunks(2).map(|f| f[0]).collect::<Vec<f32>>().windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
        };
        assert!(bright(1.0) > bright(0.0) * 2.0, "{} {}", bright(1.0), bright(0.0));
    }

    #[test]
    fn mono_legato_glides_without_starting_the_envelope_again() {
        let mut s = Synthesiser::default();
        s.voicing.mono = true;
        s.voicing.legato = true;
        s.glide = 0.2;
        s.envs[0] = Env { attack: 0.3, ..Env::default() };
        let mut e = SynthEngine::new(&s, RATE);
        e.message([0x90, 60, 100]);
        run(&mut e, 0.1);
        let level = e.voices[0].envs[0].level;
        e.message([0x90, 67, 100]);
        run(&mut e, 0.01);
        assert!(e.voices[0].envs[0].level > level, "kept rising");
        assert_eq!(e.sounding(), 1);
        let mid = e.voices[0].pitch_now();
        assert!(mid > 60.0 && mid < 67.0, "{mid}");
        e.message([0x80, 67, 0]);
        assert_eq!(e.voices[0].note, 60.0, "back to the held note");
        let mut poly = Synthesiser::default();
        poly.voicing.polyphony = 2;
        let mut e = SynthEngine::new(&poly, RATE);
        for p in [60, 64, 67] {
            e.message([0x90, p, 100]);
        }
        assert_eq!(e.sounding(), 2);
    }

    #[test]
    fn every_filter_and_warp_stays_finite() {
        for kind in FilterKind::ALL {
            for warp in Warp::ALL {
                let mut s = Synthesiser::default();
                s.oscs[0].warps = [warp, Warp::Off];
                s.oscs[0].warp_amounts = [0.7, 0.0];
                s.oscs[1].on = true;
                s.oscs[1].table = Table::Fm;
                s.filters[0] = Filter { on: true, kind, resonance: 0.9, drive: 0.5, ..Filter::default() };
                s.sub.on = true;
                s.noise.on = true;
                s.noise.colour = NoiseColour::Pink;
                let mut e = SynthEngine::new(&s, RATE);
                e.message([0x90, 48, 127]);
                let out = run(&mut e, 0.05);
                assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{kind:?} {warp:?}");
            }
        }
    }
}
