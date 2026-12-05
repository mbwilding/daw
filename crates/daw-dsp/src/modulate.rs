//! Runs an effect's modulation on the audio thread: its sources every [`CHUNK`] frames, and
//! the settings they make of the effect's own. Never allocates once built.

use daw_core::fx::Builtin;
use daw_core::modulation::{Envelope, Follower, Lfo, Listen, MidiInput, ModTarget, Modulation, Retrigger, SOURCES, STEPS, SourceKind, Trigger};

/// Frames between source updates.
pub const CHUNK: usize = 32;

/// Where the song is, for synced LFOs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx {
    pub bpm: f32,
    /// Quarter notes since the start, at the block's first frame.
    pub beats: f64,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Delay,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    phase: f64,
    step: usize,
    random: [f32; STEPS],
    stage: Stage,
    level: f32,
    from: f32,
    t: f32,
    gate: bool,
    held: f32,
    env: f32,
    fast: f32,
    slow: f32,
}

impl Default for Run {
    fn default() -> Self {
        Run { phase: 0.0, step: usize::MAX, random: [0.0; STEPS], stage: Stage::Idle, level: 0.0, from: 0.0, t: 0.0, gate: false, held: 0.0, env: 0.0, fast: -120.0, slow: -120.0 }
    }
}

pub struct Modulator {
    m: Modulation,
    rate: f32,
    runs: [Run; SOURCES],
    out: [[f32; 2]; SOURCES],
    amounts: Vec<f32>,
    held: u32,
    started: u32,
    velocity: f32,
    note: f32,
    bend: f32,
    pressure: f32,
    cc: [f32; 128],
    seed: u32,
    /// The band pass each source listening to one band hears through.
    bands: [Option<[crate::biquad::Biquad; 2]>; SOURCES],
    /// What the source being filtered hears, and what an auditioned source heard last tick.
    heard: Box<[f32]>,
    audition: Box<[f32]>,
    auditioning: usize,
}

/// Progress `t` along a curve from −1 (fast then slow) through 0 (straight) to 1 (slow then fast).
fn bend(t: f32, curve: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let k = curve * 6.0;
    if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
}

/// Which of `n` steps `p` (0 to 1 along the cycle) falls in, and how far through it, with the
/// cycle shared between its halves by `balance`.
fn step_at(n: usize, p: f32, balance: f32) -> (usize, f32) {
    let half = (0.5 * (1.0 + balance)).clamp(0.02, 0.98);
    let warped = if p < half { p * 0.5 / half } else { 0.5 + (p - half) * 0.5 / (1.0 - half) };
    let at = warped * n as f32;
    let i = (at as usize).min(n - 1);
    (i, at - i as f32)
}

/// An LFO's value at `p` along its cycle, `value` giving each step's value.
pub fn lfo_at(l: &Lfo, p: f32, balance: f32, glide: f32, value: impl Fn(usize) -> f32) -> f32 {
    let n = l.steps.len().clamp(1, STEPS);
    let (i, frac) = step_at(n, p.rem_euclid(1.0), balance);
    let step = l.steps[i];
    let g = (step.glide + glide).clamp(0.0, 1.0);
    let t = if g <= 0.0 || frac < 1.0 - g { 0.0 } else { (frac - (1.0 - g)) / g };
    let (a, b) = (value(i), value((i + 1) % n));
    let v = a + (b - a) * step.curve.shape(t);
    if l.snap { ((v * 24.0).round() / 24.0).clamp(-1.0, 1.0) } else { v.clamp(-1.0, 1.0) }
}

fn random(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
}

fn peak_db(buf: &[f32]) -> f32 {
    20.0 * buf.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-9).log10()
}

impl Modulator {
    pub fn new(m: &Modulation, rate: f32) -> Self {
        let mut cc = [0.0; 128];
        cc[7] = 100.0 / 127.0;
        Modulator { m: m.clone(), rate, runs: [Run::default(); SOURCES], out: [[0.0; 2]; SOURCES], amounts: vec![0.0; m.slots.len()], held: 0, started: 0, velocity: 0.0, note: 0.5, bend: 0.0, pressure: 0.0, cc,
            seed: 0x9E37_79B9,
            bands: [None; SOURCES],
            heard: vec![0.0; 2 * CHUNK].into_boxed_slice(),
            audition: vec![0.0; 2 * CHUNK].into_boxed_slice(),
            auditioning: 0,
        }
    }

    /// Where the bands of the effect it moves lie, as (band, low edge, high edge), so the
    /// sources listening to one band hear only that.
    pub fn set_bands(&mut self, spans: &[(usize, f32, f32)]) {
        use crate::biquad::{Biquad, Shape};
        for (k, s) in self.m.sources.iter().enumerate().take(SOURCES) {
            let band = match &s.kind {
                SourceKind::Envelope(e) if e.trigger != Trigger::Notes => e.band,
                SourceKind::Follower(f) => f.band,
                _ => None,
            };
            self.bands[k] = band.and_then(|b| spans.iter().find(|s| s.0 == b as usize)).map(|&(_, low, high)| {
                let mut f = self.bands[k].unwrap_or([Biquad::default(); 2]);
                if low > 0.0 {
                    f[0].set(Shape::HighPass, low.min(self.rate * 0.45), std::f32::consts::FRAC_1_SQRT_2, 0.0, self.rate);
                } else {
                    f[0] = Biquad::default();
                }
                if high.is_finite() {
                    f[1].set(Shape::LowPass, high.min(self.rate * 0.45), std::f32::consts::FRAC_1_SQRT_2, 0.0, self.rate);
                } else {
                    f[1] = Biquad::default();
                }
                f
            });
        }
    }

    /// What an auditioned source heard in the last tick, to play in place of the effect.
    pub fn audition(&self, frames: usize) -> Option<&[f32]> {
        (self.auditioning >= 2 * frames && frames > 0).then(|| &self.audition[..2 * frames])
    }

    /// What source `k` hears of `buf`: through its band pass when it listens to one band, into
    /// the buffer kept for that. The level it hears goes to its second output.
    fn hear(&mut self, k: usize, buf: &[f32], audition: bool) -> Box<[f32]> {
        let mut heard = std::mem::take(&mut self.heard);
        let n = buf.len().min(heard.len());
        heard[..n].copy_from_slice(&buf[..n]);
        if let Some(f) = self.bands[k].as_mut() {
            for fr in heard[..n].as_chunks_mut::<2>().0 {
                for (c, v) in fr.iter_mut().enumerate() {
                    *v = f.iter_mut().filter(|b| b.active).fold(*v, |x, b| b.tick(c, x));
                }
            }
        }
        if audition {
            self.audition[..n].copy_from_slice(&heard[..n]);
            self.auditioning = n;
        }
        self.out[k][1] = ((peak_db(&heard[..n]) + 60.0) / 60.0).clamp(0.0, 1.0);
        heard
    }

    /// Carry running state over from the modulator this one replaces.
    pub fn adopt(&mut self, old: &Modulator) {
        for (k, (s, o)) in self.m.sources.iter().zip(&old.m.sources).enumerate() {
            if std::mem::discriminant(&s.kind) == std::mem::discriminant(&o.kind) {
                self.runs[k] = old.runs[k];
                self.out[k] = old.out[k];
            }
        }
        (self.held, self.velocity, self.note, self.bend, self.pressure, self.cc) = (old.held, old.velocity, old.note, old.bend, old.pressure, old.cc);
    }

    pub fn outputs(&self) -> &[[f32; 2]; SOURCES] {
        &self.out
    }

    /// Take a MIDI message.
    pub fn message(&mut self, [status, a, b]: [u8; 3]) {
        match status & 0xF0 {
            0x90 if b > 0 => {
                if self.held == 0 {
                    self.started |= 2;
                }
                self.started |= 1;
                self.held += 1;
                self.velocity = b as f32 / 127.0;
                self.note = a as f32 / 127.0;
            }
            0x80 | 0x90 => self.held = self.held.saturating_sub(1),
            0xB0 if a == 123 => self.held = 0,
            0xB0 => self.cc[(a & 0x7F) as usize] = b as f32 / 127.0,
            0xE0 => self.bend = (((b as i32) << 7 | a as i32) - 8192) as f32 / 8192.0,
            0xD0 => self.pressure = a as f32 / 127.0,
            0xA0 => self.pressure = b as f32 / 127.0,
            _ => {}
        }
    }

    /// A source's parameter with what the slots moving it add, from their last outputs.
    fn param(&self, source: usize, index: usize) -> f32 {
        let kind = &self.m.sources[source].kind;
        let (Some(p), Some(v)) = (kind.params().get(index), kind.get(index)) else { return 0.0 };
        let mut norm = p.normalise(v);
        for (k, slot) in self.m.slots.iter().enumerate() {
            if slot.on && slot.target == (ModTarget::Source { source: source as u8, param: index as u8 }) {
                norm += self.amounts.get(k).copied().unwrap_or(slot.amount) * self.out[slot.source as usize][slot.output as usize & 1];
            }
        }
        p.denormalise(norm)
    }

    /// Move every source on by `frames`, `input` and `key` being the audio it hears.
    pub fn tick(&mut self, input: &[f32], key: Option<&[f32]>, ctx: &Ctx, frames: usize) {
        let dt = frames as f32 / self.rate;
        self.auditioning = 0;
        for k in 0..self.m.sources.len().min(SOURCES) {
            let out = match &self.m.sources[k].kind {
                SourceKind::Lfo(_) => self.lfo(k, ctx, dt),
                SourceKind::Envelope(e) => {
                    let e = *e;
                    let buf = if e.trigger == Trigger::Key { key.unwrap_or(input) } else { input };
                    let n = buf.len().min(2 * CHUNK);
                    let heard = self.hear(k, buf, e.auditioned());
                    let mut out = self.envelope(k, &e, &heard[..n], None, dt);
                    out[1] = self.out[k][1];
                    self.heard = heard;
                    out
                }
                SourceKind::Follower(f) => {
                    let f = *f;
                    let buf = if f.listen == Listen::Key { key.unwrap_or(input) } else { input };
                    let n = buf.len().min(2 * CHUNK);
                    let heard = self.hear(k, buf, f.auditioned());
                    let mut out = self.follow(k, &f, &heard[..n]);
                    out[1] = self.out[k][1];
                    self.heard = heard;
                    out
                }
                SourceKind::Midi(m) => {
                    let raw = match m.input {
                        MidiInput::Velocity => self.velocity,
                        MidiInput::Note => self.note,
                        MidiInput::PitchBend => self.bend,
                        MidiInput::ModWheel => self.cc[1],
                        MidiInput::Aftertouch => self.pressure,
                        MidiInput::Controller => self.cc[(m.controller & 0x7F) as usize],
                    };
                    [raw.signum() * m.response.apply(raw.abs()), 0.0]
                }
                SourceKind::Xy(x) if x.slider => [self.param(k, 0), 0.0],
                SourceKind::Xy(_) => [self.param(k, 0), self.param(k, 1)],
            };
            self.out[k] = out;
        }
        self.started = 0;
        for k in 0..self.m.slots.len() {
            let slot = self.m.slots[k];
            let mut a = slot.amount;
            for s in &self.m.slots {
                if s.on && s.target == ModTarget::Amount(k as u16) {
                    a += s.amount * self.out[s.source as usize][s.output as usize & 1];
                }
            }
            self.amounts[k] = if slot.on { a.clamp(-1.0, 1.0) * if slot.invert { -1.0 } else { 1.0 } } else { 0.0 };
        }
    }

    fn lfo(&mut self, k: usize, ctx: &Ctx, dt: f32) -> [f32; 2] {
        let (rate, offset, balance, glide, phase) = (self.param(k, 0), self.param(k, 1), self.param(k, 2), self.param(k, 3), self.param(k, 4));
        let Self { m, runs, seed, started, .. } = self;
        let SourceKind::Lfo(l) = &m.sources[k].kind else { return [0.0; 2] };
        let n = l.steps.len().clamp(1, STEPS);
        let retrigger = match l.retrigger {
            Retrigger::Free => false,
            Retrigger::Notes => *started & 1 != 0,
            Retrigger::Legato => *started & 2 != 0,
        };
        let run = &mut runs[k];
        if retrigger {
            run.phase = 0.0;
        }
        match l.sync {
            Some(bars) => {
                let cycle = (bars as f64 * 4.0 * offset as f64).max(1e-6);
                if ctx.playing && l.retrigger == Retrigger::Free {
                    run.phase = (ctx.beats / cycle).fract();
                } else {
                    run.phase = (run.phase + dt as f64 * ctx.bpm.max(1.0) as f64 / 60.0 / cycle).fract();
                }
            }
            None => run.phase = (run.phase + dt as f64 * rate as f64).fract(),
        }
        let p = (run.phase as f32 + phase).fract();
        let (i, _) = step_at(n, p, balance);
        if i != run.step {
            run.step = i;
            if l.steps[i].random {
                run.random[i] = random(seed);
            }
        }
        let run = &*run;
        [lfo_at(l, p, balance, glide, |j| if l.steps[j].random { run.random[j] } else { l.steps[j].value }), 0.0]
    }

    fn envelope(&mut self, k: usize, e: &Envelope, input: &[f32], key: Option<&[f32]>, dt: f32) -> [f32; 2] {
        let threshold = self.param(k, 0);
        let (delay, attack, decay, sustain, hold, release) = (self.param(k, 1) / 1000.0, self.param(k, 2) / 1000.0, self.param(k, 3) / 1000.0, self.param(k, 4), self.param(k, 5) / 1000.0, self.param(k, 6) / 1000.0);
        let (start, gate) = match e.trigger {
            Trigger::Notes => (self.started & 1 != 0, self.held > 0),
            Trigger::Input | Trigger::Key => {
                let db = peak_db(if e.trigger == Trigger::Key { key.unwrap_or(input) } else { input });
                let was = self.runs[k].gate;
                let on = if was { db > threshold - 3.0 } else { db > threshold };
                (on && !was, on)
            }
        };
        let run = &mut self.runs[k];
        run.gate = gate;
        if start {
            run.stage = if delay > 0.0 { Stage::Delay } else { Stage::Attack };
            run.from = run.level;
            run.t = 0.0;
            run.held = 0.0;
        }
        run.t += dt;
        if !gate && matches!(run.stage, Stage::Delay | Stage::Attack | Stage::Decay | Stage::Sustain) {
            run.held += dt;
            if run.held >= hold {
                run.stage = Stage::Release;
                run.from = run.level;
                run.t = 0.0;
            }
        }
        match run.stage {
            Stage::Idle => run.level = 0.0,
            Stage::Delay if run.t >= delay => (run.stage, run.t) = (Stage::Attack, 0.0),
            Stage::Delay => {}
            Stage::Attack => {
                let p = run.t / attack.max(1e-4);
                run.level = run.from + (1.0 - run.from) * bend(p, e.attack_curve);
                if p >= 1.0 {
                    (run.stage, run.t, run.level) = (Stage::Decay, 0.0, 1.0);
                }
            }
            Stage::Decay => {
                let p = run.t / decay.max(1e-4);
                run.level = 1.0 + (sustain - 1.0) * bend(p, e.decay_curve);
                if p >= 1.0 {
                    run.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => run.level = sustain,
            Stage::Release => {
                let p = run.t / release.max(1e-4);
                run.level = run.from * (1.0 - bend(p, e.release_curve));
                if p >= 1.0 {
                    (run.stage, run.level) = (Stage::Idle, 0.0);
                }
            }
        }
        [if e.neutral { run.level - sustain } else { run.level }, 0.0]
    }

    fn follow(&mut self, k: usize, f: &Follower, buf: &[f32]) -> [f32; 2] {
        let (attack, release, gain) = (self.param(k, 0), self.param(k, 1), self.param(k, 2));
        let coef = |ms: f32| (-1.0 / (ms.max(0.05) * 0.001 * self.rate)).exp();
        let (a, r) = (coef(attack), coef(release));
        let (fa, fr, sa, sr) = (coef(1.0), coef(20.0), coef(30.0), coef(300.0));
        let run = &mut self.runs[k];
        for fr2 in buf.as_chunks::<2>().0 {
            let x = fr2[0].abs().max(fr2[1].abs());
            run.env = x + (run.env - x) * if x > run.env { a } else { r };
            if f.transient {
                let db = 20.0 * x.max(1e-9).log10();
                run.fast = db + (run.fast - db) * if db > run.fast { fa } else { fr };
                run.slow = db + (run.slow - db) * if db > run.slow { sa } else { sr };
            }
        }
        let v = if f.transient { ((run.fast - run.slow) / 24.0 + gain / 24.0).clamp(0.0, 1.0) } else { ((20.0 * run.env.max(1e-9).log10() + gain + 60.0) / 60.0).clamp(0.0, 1.0) };
        [v, 0.0]
    }

    /// Whether [`Modulator::apply`] would give other than `running`, what it gave `base`
    /// last, comparing only the parameters its slots move.
    pub fn moves(&self, base: &Builtin, running: &Builtin) -> bool {
        let params = base.params();
        self.m.slots.iter().any(|slot| {
            let ModTarget::Param(i) = slot.target else { return false };
            let (Some(p), Some(mut v)) = (params.get(i as usize), base.get(i as usize)) else { return false };
            for (k, s) in self.m.slots.iter().enumerate().filter(|(_, s)| s.target == slot.target) {
                let by = self.amounts[k] * self.out[s.source as usize % SOURCES][s.output as usize & 1];
                if by != 0.0 {
                    v = p.denormalise(p.normalise(v) + by).clamp(p.min, p.max);
                }
            }
            running.get(i as usize) != Some(v)
        })
    }

    /// `base` with every slot's movement added, along each parameter's own scale.
    pub fn apply(&self, base: &Builtin) -> Builtin {
        let mut b = *base;
        let params = base.params();
        for (k, slot) in self.m.slots.iter().enumerate() {
            let ModTarget::Param(i) = slot.target else { continue };
            let (Some(p), Some(v)) = (params.get(i as usize), b.get(i as usize)) else { continue };
            let by = self.amounts[k] * self.out[slot.source as usize % SOURCES][slot.output as usize & 1];
            if by != 0.0 {
                b.set(i as usize, p.denormalise(p.normalise(v) + by));
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::modulation::{ModTarget, SourceKind};

    fn modulation(kind: &str, target: ModTarget) -> Modulation {
        let mut m = Modulation::default();
        m.add(SourceKind::new(kind).unwrap());
        m.connect(0, 0, target);
        m
    }

    #[test]
    fn an_lfo_swings_a_parameter_both_ways_once_a_cycle() {
        let m = modulation("LFO", ModTarget::Param(0));
        let mut md = Modulator::new(&m, 48_000.0);
        let mut base = Builtin::new("Compressor").unwrap();
        let p = base.params()[0];
        base.set(0, p.denormalise(0.5));
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let silent = [0.0f32; CHUNK * 2];
        for _ in 0..48_000 / CHUNK {
            md.tick(&silent, None, &Ctx::default(), CHUNK);
            let v = md.apply(&base).get(0).unwrap();
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let centre = base.get(0).unwrap();
        assert!(p.normalise(hi) - p.normalise(centre) > 0.45, "up to half the range: {hi}");
        assert!(p.normalise(centre) - p.normalise(lo) > 0.45, "and down: {lo}");
    }

    #[test]
    fn a_synced_lfo_follows_the_song() {
        let mut m = modulation("LFO", ModTarget::Param(0));
        if let SourceKind::Lfo(l) = &mut m.sources[0].kind {
            l.sync = Some(1.0);
        }
        let mut md = Modulator::new(&m, 48_000.0);
        let silent = [0.0f32; CHUNK * 2];
        let at = |md: &mut Modulator, beats| {
            md.tick(&silent, None, &Ctx { bpm: 120.0, beats, playing: true }, CHUNK);
            md.outputs()[0][0]
        };
        assert!((at(&mut md, 0.0) - 1.0).abs() < 1e-3, "a bar starts on the first step");
        assert!((at(&mut md, 2.0) + 1.0).abs() < 1e-3, "and is on the second halfway through");
        assert!((at(&mut md, 4.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn an_envelope_opens_on_a_note_and_closes_after_release() {
        let mut m = modulation("Envelope", ModTarget::Param(0));
        if let SourceKind::Envelope(e) = &mut m.sources[0].kind {
            e.trigger = Trigger::Notes;
        }
        let mut md = Modulator::new(&m, 48_000.0);
        let silent = [0.0f32; CHUNK * 2];
        let run = |md: &mut Modulator, ms: usize| {
            for _ in 0..ms * 48 / CHUNK {
                md.tick(&silent, None, &Ctx::default(), CHUNK);
            }
            md.outputs()[0][0]
        };
        assert_eq!(run(&mut md, 10), 0.0);
        md.message([0x90, 60, 100]);
        assert!(run(&mut md, 5) > 0.3);
        let sustained = run(&mut md, 500);
        assert!((sustained - 0.5).abs() < 1e-3, "{sustained}");
        md.message([0x80, 60, 0]);
        assert!(run(&mut md, 1000) < 1e-3);
    }

    #[test]
    fn a_follower_rises_with_the_input_and_a_slot_can_scale_another() {
        let mut m = modulation("Follower", ModTarget::Param(0));
        m.add(SourceKind::new("Slider").unwrap());
        m.connect(1, 0, ModTarget::Amount(0));
        let mut md = Modulator::new(&m, 48_000.0);
        let loud = [0.5f32; CHUNK * 2];
        for _ in 0..200 {
            md.tick(&loud, None, &Ctx::default(), CHUNK);
        }
        let level = md.outputs()[0][0];
        assert!((level - (1.0 - 6.02 / 60.0)).abs() < 0.02, "{level}");
        assert_eq!(md.amounts[0], 0.5, "a slider at rest leaves the amount");
    }

    #[test]
    fn an_effect_runs_with_its_modulation_and_keeps_its_own_settings() {
        let mut base = Builtin::new("Compressor").unwrap();
        let out = base.params().iter().position(|p| p.name == "Makeup").unwrap();
        let p = base.params()[out];
        base.set(out, p.denormalise(0.5));
        let mut fx = crate::Fx::new(&base, 48_000.0, 120.0);
        let mut m = modulation("LFO", ModTarget::Param(out as u16));
        m.slots[0].amount = 0.3;
        fx.modulate(&m);
        let ctx = Ctx { bpm: 120.0, beats: 0.0, playing: true };
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for _ in 0..200 {
            let mut buf = vec![0.0f32; 512];
            fx.run_block(&mut buf, None, [], ctx);
            let v = p.normalise(fx.applied().get(out).unwrap());
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(hi - lo > 0.4, "the output swings: {lo}..{hi}");
        assert_eq!(fx.settings().get(out), base.get(out), "its own settings stay put");
    }

    fn follower_on(m: &mut Modulation, f: impl FnOnce(&mut Follower)) {
        if let SourceKind::Follower(fo) = &mut m.sources[0].kind {
            f(fo);
        }
    }

    fn tone(freq: f32, frames: usize, from: usize) -> Vec<f32> {
        (from..from + frames).flat_map(|i| [(std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin() * 0.5; 2]).collect()
    }

    #[test]
    fn a_follower_on_a_band_hears_only_that_band_and_reports_its_level() {
        let mut m = modulation("Follower", ModTarget::Param(0));
        follower_on(&mut m, |f| f.band = Some(1));
        let level = |freq: f32| {
            let mut md = Modulator::new(&m, 48_000.0);
            md.set_bands(&[(0, 0.0, 1000.0), (1, 1000.0, f32::INFINITY)]);
            for c in 0..300 {
                md.tick(&tone(freq, CHUNK, c * CHUNK), None, &Ctx::default(), CHUNK);
            }
            md.outputs()[0]
        };
        let (low, high) = (level(100.0), level(8000.0));
        assert!(high[0] > low[0] + 0.3, "{low:?} {high:?}");
        assert!(high[1] > low[1] + 0.3, "the level it hears is its second output: {low:?} {high:?}");
    }

    #[test]
    fn an_auditioned_source_plays_the_side_chain_or_band_it_hears() {
        let run = |kind: &str, f: fn(&mut Follower), key: Option<&[f32]>| {
            let mut b = Builtin::new(kind).unwrap();
            if let Builtin::Saturation(s) = &mut b {
                s.add(1000.0);
            }
            let mut fx = crate::Fx::new(&b, 48_000.0, 120.0);
            let mut m = modulation("Follower", ModTarget::Param(0));
            follower_on(&mut m, f);
            fx.modulate(&m);
            let mut buf = tone(440.0, 256, 0);
            fx.run_block(&mut buf, key, [], Ctx::default());
            buf
        };
        let key = tone(3000.0, 256, 0);
        assert_eq!(run("Delay", |f| (f.listen, f.audition) = (Listen::Key, true), Some(&key)), key, "any effect plays the side chain its follower hears");
        let dry = tone(440.0, 256, 0);
        assert_ne!(run("Saturation", |f| f.audition = true, None), dry, "hearing the whole input there's nothing to audition, so the effect plays");
        let high = run("Saturation", |f| (f.band, f.audition) = (Some(1), true), None);
        let peak = |b: &[f32]| b[256..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak(&high) < 0.5 * peak(&dry), "a band's audition plays what passes its filter: {}", peak(&high));
    }

    #[test]
    fn an_inverted_slot_moves_its_target_the_other_way() {
        let mut m = modulation("Slider", ModTarget::Param(0));
        if let SourceKind::Xy(x) = &mut m.sources[0].kind {
            x.x = 1.0;
        }
        let mut md = Modulator::new(&m, 48_000.0);
        md.tick(&[0.0; 2 * CHUNK], None, &Ctx::default(), CHUNK);
        let up = md.amounts[0];
        m.invert_source(0);
        let mut md = Modulator::new(&m, 48_000.0);
        md.tick(&[0.0; 2 * CHUNK], None, &Ctx::default(), CHUNK);
        assert_eq!(md.amounts[0], -up);
    }
}
