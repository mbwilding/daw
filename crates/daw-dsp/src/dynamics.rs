//! Compressor, gate, limiter and saturation, built from the parts in [`crate::detect`].

use crate::biquad::{Biquad, Shape as Bq};
use crate::deesser::Crossover;
use crate::detect::{Ballistics, Curve, Detector, KeyFilter, Lookahead, TruePeak, db_fast, split, to_db};
use crate::oversample::Oversampler;
use crate::{coeff, db};
use daw_core::fx::{self, Channels, CompCharacter as Character, CompressorStyle, DynamicsMode, GateStyle, LimiterStyle, SideShape, Trigger};

/// How many dB a compressor turns a level down: nothing below the knee, `ratio` past it, and
/// a smooth bend `knee` dB wide around the threshold.
pub fn compression_db(threshold: f32, ratio: f32, knee: f32, level_db: f32) -> f32 {
    Curve::compressor(threshold, ratio, knee).gain(level_db)
}

/// How a style reads the level and bends the timing: an averaging window, feedback from the
/// output, extra knee, attack scaled, and how its release follows the gain.
struct Style {
    rms_ms: f32,
    feedback: bool,
    knee: f32,
    attack: f32,
    release: Release,
}

#[derive(Clone, Copy, PartialEq)]
enum Release {
    Even,
    /// Slower the deeper it has gone.
    Opto,
    /// Faster the deeper it has gone.
    Lunge,
}

fn style(style: CompressorStyle) -> Style {
    let c = |rms_ms, feedback, knee, attack, release| Style { rms_ms, feedback, knee, attack, release };
    match style {
        CompressorStyle::Clean | CompressorStyle::Upward | CompressorStyle::ToTheMax => c(0.0, false, 0.0, 1.0, Release::Even),
        CompressorStyle::Versatile => c(1.0, false, 2.0, 1.0, Release::Even),
        CompressorStyle::Smooth => c(6.0, false, 6.0, 1.5, Release::Even),
        CompressorStyle::Punch => c(0.0, false, 0.0, 3.0, Release::Even),
        CompressorStyle::OptoElectric => c(2.0, true, 3.0, 1.2, Release::Opto),
        CompressorStyle::VariMu => c(5.0, true, 18.0, 1.5, Release::Even),
        CompressorStyle::Classic => c(0.0, true, 0.0, 1.0, Release::Even),
        CompressorStyle::Opto => c(5.0, false, 6.0, 1.5, Release::Opto),
        CompressorStyle::Vocal => c(3.0, false, 8.0, 1.0, Release::Even),
        CompressorStyle::Mastering => c(20.0, false, 6.0, 1.0, Release::Even),
        CompressorStyle::Bus => c(10.0, true, 3.0, 1.0, Release::Even),
        CompressorStyle::Pumping => c(0.0, false, 0.0, 1.0, Release::Lunge),
    }
}

/// The most an upward style lifts, in dB.
const MOST_LIFT: f32 = 24.0;
/// The peak level, of a steady tone, auto threshold measures against: at it, the threshold is as set.
const AUTO_REFERENCE: f32 = -18.0;
/// How long a lifting style holds each peak it hears, so it doesn't lift between the peaks
/// of a wave.
const LIFT_HOLD_MS: f32 = 20.0;
/// The crossovers of the three band style.
const BAND_SPLITS: [f32; 2] = [200.0, 3000.0];

/// The gain change in dB for a level: turned down past the threshold, lifted below it, or both.
#[derive(Clone, Copy, Default)]
struct Shape {
    down: Option<Curve>,
    up: Option<Curve>,
}

impl Shape {
    fn new(c: &fx::Compressor, threshold: f32, knee: f32) -> Shape {
        let curve = |range| Curve { threshold, ratio: c.ratio.max(1.0), knee, range, mode: DynamicsMode::Compress };
        Shape { down: c.style.lowers().then(|| curve(-c.range_db.max(0.0))), up: c.style.lifts().then(|| curve(c.range_db.clamp(0.0, MOST_LIFT))) }
    }

    #[inline]
    fn gain(&self, level: f32) -> f32 {
        self.down.map_or(0.0, |d| d.gain(level)) + self.up.map_or(0.0, |u| u.gain(level))
    }

    fn at(mut self, threshold: f32) -> Shape {
        for c in [&mut self.down, &mut self.up].into_iter().flatten() {
            c.threshold = threshold;
        }
        self
    }
}

/// The gain change a compressor makes at a steady level, in dB, for drawing its curve.
pub fn compressor_db(c: &fx::Compressor, level_db: f32) -> f32 {
    Shape::new(c, c.threshold_db, c.knee_db.max(0.0) + style(c.style).knee).gain(level_db)
}

/// One band of the three band style: its own detector and timing.
#[derive(Clone, Copy, Default)]
struct Band {
    detector: Detector,
    env: [Ballistics; 2],
}

/// Splits a frame into low, mid and high parts that add back to it.
#[derive(Clone, Copy, Default)]
struct Splitter {
    x: [Crossover; 3],
}

impl Splitter {
    fn set(&mut self, rate: f32) {
        self.x[0].set(BAND_SPLITS[0], rate);
        self.x[1].set(BAND_SPLITS[1], rate);
        self.x[2].set(BAND_SPLITS[1], rate);
    }

    #[inline]
    fn run(&mut self, f: [f32; 2]) -> [[f32; 2]; 3] {
        let (low, rest) = self.x[0].run(f);
        let (mid, high) = self.x[1].run(rest);
        let (a, b) = self.x[2].run(low);
        [[a[0] + b[0], a[1] + b[1]], mid, high]
    }
}

/// Colour before or after the gain change, at a higher rate when asked.
struct Colour {
    kind: Character,
    drive: f32,
    over: Oversampler,
    /// One pole low pass state, per channel, for the bright character.
    low: [f32; 2],
    low_k: f32,
}

impl Colour {
    fn new() -> Colour {
        Colour { kind: Character::Off, drive: 1.0, over: Oversampler::new(1), low: [0.0; 2], low_k: 0.0 }
    }

    fn set(&mut self, c: &fx::Compressor, rate: f32) {
        self.kind = c.character;
        self.drive = db(c.drive_db);
        let factor = c.oversampling.factor();
        if self.over.factor() != factor {
            self.over = Oversampler::new(factor);
        }
        self.low_k = 1.0 - (-std::f32::consts::TAU * 2500.0 / (rate * factor as f32)).exp();
    }

    fn on(&self) -> bool {
        self.kind != Character::Off
    }

    fn latency(&self) -> usize {
        if self.on() { self.over.latency() } else { 0 }
    }

    #[inline]
    fn shape(kind: Character, d: f32, x: f32) -> f32 {
        const B: f32 = 0.2;
        let z = d * x;
        match kind {
            Character::Off => x,
            Character::Tube | Character::Bright => (tanh(z + B) - tanh(B)) / (d * (1.0 - tanh(B) * tanh(B))),
            Character::Diode => (if z > 0.0 { z / (1.0 + z) } else { tanh(1.4 * z) / 1.4 }) / d,
        }
    }

    fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        if !self.on() {
            return f;
        }
        let (kind, d, k) = (self.kind, self.drive, self.low_k);
        let low = &mut self.low;
        for s in self.over.up(f).iter_mut() {
            for c in 0..2 {
                s[c] = if kind == Character::Bright {
                    low[c] += k * (s[c] - low[c]);
                    let high = s[c] - low[c];
                    low[c] + Self::shape(kind, d, high)
                } else {
                    Self::shape(kind, d, s[c])
                };
            }
        }
        self.over.down()
    }
}

/// A short delay of whole frames, to line the dry up with a coloured wet.
#[derive(Default)]
struct Align {
    line: Vec<[f32; 2]>,
    at: usize,
}

impl Align {
    fn set(&mut self, frames: usize) {
        if self.line.len() != frames {
            self.line = vec![[0.0; 2]; frames];
            self.at = 0;
        }
    }

    #[inline]
    fn push(&mut self, f: [f32; 2]) -> [f32; 2] {
        if self.line.is_empty() {
            return f;
        }
        let out = std::mem::replace(&mut self.line[self.at], f);
        self.at = (self.at + 1) % self.line.len();
        out
    }
}

/// The most MIDI messages a block keeps for note triggering.
const CUES: usize = 128;

/// What the detector hears when it isn't the sound: a pulse in time or the notes played, and
/// the EQ on it when it is.
struct Side {
    trigger: Trigger,
    audition: bool,
    eq: [Biquad; fx::SIDE_BANDS],
    used: [bool; fx::SIDE_BANDS],
    pulse: f64,
    pulse_decay: f32,
    note_decay: f32,
    bpm: f32,
    rate: f32,
    /// Song position in beats at the block's start, while playing.
    beats: Option<f64>,
    /// Frames into the block so far.
    at: u32,
    /// Where a free running pulse is, in beats, when the song is stopped.
    free: f64,
    last_pulse: i64,
    env: f32,
    held: u32,
    velocity: f32,
    cues: [(u32, [u8; 3]); CUES],
    cue_n: usize,
    cue_i: usize,
}

impl Side {
    fn new(rate: f32) -> Side {
        Side {
            trigger: Trigger::Sound,
            audition: false,
            eq: [Biquad::default(); fx::SIDE_BANDS],
            used: [false; fx::SIDE_BANDS],
            pulse: 1.0,
            pulse_decay: 0.0,
            note_decay: coeff(80.0, rate),
            bpm: 120.0,
            rate,
            beats: None,
            at: 0,
            free: 0.0,
            last_pulse: -1,
            env: 0.0,
            held: 0,
            velocity: 0.0,
            cues: [(0, [0; 3]); CUES],
            cue_n: 0,
            cue_i: 0,
        }
    }

    fn set(&mut self, s: &fx::SideChain, rate: f32) {
        self.trigger = s.trigger;
        self.audition = s.audition;
        self.rate = rate;
        self.pulse = s.pulse.clamp(1.0 / 64.0, 16.0) as f64;
        self.set_pulse_decay();
        for (k, b) in s.eq.iter().enumerate() {
            self.used[k] = b.used;
            let shape = match b.shape {
                SideShape::Bell => Bq::Bell,
                SideShape::LowShelf => Bq::LowShelf,
                SideShape::HighShelf => Bq::HighShelf,
                SideShape::LowCut => Bq::HighPass,
                SideShape::HighCut => Bq::LowPass,
            };
            self.eq[k].set(shape, b.freq, b.q.max(0.025), b.gain_db, rate);
        }
    }

    fn set_pulse_decay(&mut self) {
        let ms = 0.3 * self.pulse as f32 * 60_000.0 / self.bpm.max(1.0);
        self.pulse_decay = coeff(ms, self.rate);
    }

    /// The block about to run: its MIDI and where the song is.
    fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        if bpm != self.bpm {
            self.bpm = bpm;
            self.set_pulse_decay();
        }
        self.beats = playing.then_some(beats);
        self.at = 0;
        self.cue_n = 0;
        self.cue_i = 0;
        for e in events.into_iter().take(CUES) {
            self.cues[self.cue_n] = e;
            self.cue_n += 1;
        }
    }

    /// The next frame of what the detector hears, from `sound` when triggered by it.
    #[inline]
    fn hear(&mut self, sound: [f32; 2]) -> [f32; 2] {
        let step = self.bpm as f64 / 60.0 / self.rate as f64;
        let out = match self.trigger {
            Trigger::Sound => {
                let mut x = sound;
                for k in (0..fx::SIDE_BANDS).filter(|&k| self.used[k]) {
                    x = [self.eq[k].tick(0, x[0]), self.eq[k].tick(1, x[1])];
                }
                x
            }
            Trigger::Pulse => {
                let at = match self.beats {
                    Some(b) => b + self.at as f64 * step,
                    None => {
                        self.free += step;
                        self.free
                    }
                };
                let n = (at / self.pulse).floor() as i64;
                if n != self.last_pulse {
                    self.last_pulse = n;
                    self.env = 1.0;
                } else {
                    self.env *= self.pulse_decay;
                }
                [self.env; 2]
            }
            Trigger::Notes => {
                while self.cue_i < self.cue_n && self.cues[self.cue_i].0 <= self.at {
                    let [status, _, vel] = self.cues[self.cue_i].1;
                    match status & 0xF0 {
                        0x90 if vel > 0 => {
                            self.held += 1;
                            self.velocity = vel as f32 / 127.0;
                        }
                        0x80 | 0x90 => self.held = self.held.saturating_sub(1),
                        _ => {}
                    }
                    self.cue_i += 1;
                }
                self.env = if self.held > 0 { self.velocity } else { self.env * self.note_decay };
                [self.env; 2]
            }
        };
        self.at += 1;
        out
    }
}

pub struct Compressor {
    shape: Shape,
    threshold: f32,
    makeup: f32,
    mix: f32,
    dry: f32,
    placement: Channels,
    feedback: bool,
    release: Release,
    auto_release: bool,
    detector: Detector,
    key: KeyFilter,
    env: [Ballistics; 2],
    /// A slow average of the gain change, for auto release.
    slow: f32,
    slow_coeff: f32,
    /// The input's short term power and long term level in dB, for auto threshold.
    auto: Option<[f32; 2]>,
    auto_coeff: [f32; 2],
    look: Lookahead,
    last: [f32; 2],
    bands: Option<Box<([Band; 3], Splitter, Splitter)>>,
    colour: Colour,
    after: bool,
    align: [Align; 2],
    side: Box<Side>,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Compressor {
            shape: Shape::default(),
            threshold: 0.0,
            makeup: 0.0,
            mix: 1.0,
            dry: 0.0,
            placement: Channels::Stereo,
            feedback: false,
            release: Release::Even,
            auto_release: false,
            detector: Detector::default(),
            key: KeyFilter::default(),
            env: [Ballistics::default(); 2],
            slow: 0.0,
            slow_coeff: coeff(500.0, rate),
            auto: None,
            auto_coeff: [coeff(50.0, rate), coeff(1000.0, rate)],
            look: Lookahead::new(rate),
            last: [0.0; 2],
            bands: None,
            colour: Colour::new(),
            after: false,
            align: Default::default(),
            side: Box::new(Side::new(rate)),
        }
    }

    pub fn configure(&mut self, c: &fx::Compressor, rate: f32) {
        let st = style(c.style);
        let (hold, peaks) = (c.hold_ms, if c.style.lifts() { LIFT_HOLD_MS } else { 0.0 });
        self.threshold = c.threshold_db;
        self.shape = Shape::new(c, c.threshold_db, c.knee_db.max(0.0) + st.knee);
        let auto = if c.auto_gain { -self.shape.gain(-12.0) * 0.5 } else { 0.0 };
        self.makeup = c.makeup_db + auto;
        self.mix = c.mix.clamp(0.0, 2.0);
        self.dry = if c.dry_db <= fx::DRY_OFF { 0.0 } else { db(c.dry_db) };
        self.placement = c.placement;
        self.feedback = st.feedback;
        self.release = st.release;
        self.auto_release = c.auto_release;
        self.detector.set(st.rms_ms, c.link, rate);
        self.detector.hold_peaks(peaks, rate);
        self.key.set(c.key_low, c.key_high, rate);
        for e in &mut self.env {
            e.set(c.attack_ms * st.attack, c.release_ms, hold, rate);
        }
        if c.auto_threshold {
            self.auto.get_or_insert([db(AUTO_REFERENCE - 3.0).powi(2), AUTO_REFERENCE]);
        } else {
            self.auto = None;
        }
        if c.style == CompressorStyle::ToTheMax {
            let b = self.bands.get_or_insert_with(Default::default);
            for band in &mut b.0 {
                band.detector.set(st.rms_ms, c.link, rate);
                band.detector.hold_peaks(peaks, rate);
                for e in &mut band.env {
                    e.set(c.attack_ms * st.attack, c.release_ms, hold, rate);
                }
            }
            b.1.set(rate);
            b.2.set(rate);
        } else {
            self.bands = None;
        }
        self.look.set(c.lookahead_ms, rate);
        self.colour.set(c, rate);
        self.after = c.character_after;
        self.side.set(&c.side, rate);
        let lag = if self.after { self.colour.latency() } else { 0 };
        self.align.iter_mut().for_each(|a| a.set(lag));
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.colour.latency()
    }

    /// The block about to run: the MIDI reaching it, the tempo and where the song is.
    pub fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        self.side.cue(events, bpm, beats, playing);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Compress `buf` by how loud `key` is, or `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let deeper = self.mix.max(1.0);
        let mix = self.mix.min(1.0);
        let colour_first = self.colour.on() && !self.after;
        let colour_last = self.colour.on() && self.after;
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let input = if colour_first { self.colour.run(*frame) } else { *frame };
            let sound = match key {
                Some(k) => [k[2 * i], k[2 * i + 1]],
                None if self.feedback => self.last,
                None => split(self.placement.hears(), input).0,
            };
            let sound = if self.side.trigger == Trigger::Sound { self.key.run(sound) } else { sound };
            let heard = self.side.hear(sound);
            if self.side.audition {
                *frame = heard;
                continue;
            }
            let shape = match self.auto.as_mut() {
                Some([power, level]) => {
                    let [fast, slow] = self.auto_coeff;
                    *power = fast * *power + (1.0 - fast) * 0.5 * (heard[0] * heard[0] + heard[1] * heard[1]);
                    let now = 10.0 * power.max(1e-12).log10() + 3.0;
                    if now > -70.0 {
                        *level = slow * *level + (1.0 - slow) * now;
                    }
                    self.shape.at(self.threshold + *level - AUTO_REFERENCE)
                }
                None => self.shape,
            };
            let depth = self.reduction_db();
            self.slow = self.slow_coeff * self.slow + (1.0 - self.slow_coeff) * depth;
            let mut scale = match self.release {
                Release::Even => 1.0,
                Release::Opto => 1.0 / (1.0 + -depth.min(0.0) / 6.0),
                Release::Lunge => 1.0 + -depth.min(0.0) / 3.0,
            };
            if self.auto_release {
                scale *= (1.0 + (self.slow - depth).max(0.0) / 3.0).min(4.0) / (1.0 + (depth - self.slow).max(0.0) / 6.0);
            }
            let (work, rest) = split(self.placement.works(), self.look.push(input));
            let mut wet = [0.0f32; 2];
            if let Some(b) = self.bands.as_deref_mut() {
                let (bands, hear, play) = b;
                let parts = hear.run(heard);
                let audio = play.run(work);
                for (k, band) in bands.iter_mut().enumerate() {
                    let levels = band.detector.level(parts[k]);
                    for c in 0..2 {
                        let env = band.env[c].follow_down(shape.gain(levels[c]), scale);
                        wet[c] += audio[k][c] * db_fast(env * deeper + self.makeup);
                    }
                }
                self.env[0].env = bands.iter().map(|b| b.env[0].env.min(b.env[1].env)).fold(0.0, f32::min);
                self.env[1].env = self.env[0].env;
            } else {
                let levels = self.detector.level(heard);
                for c in 0..2 {
                    let env = self.env[c].follow_down(shape.gain(levels[c]), scale);
                    let g = if env.abs() < 1e-4 && self.makeup == 0.0 { 1.0 } else { db_fast(env * deeper + self.makeup) };
                    wet[c] = work[c] * g;
                }
            }
            self.last = wet;
            let (wet, work, rest) = if colour_last { (self.colour.run(wet), self.align[0].push(work), self.align[1].push(rest)) } else { (wet, work, rest) };
            for c in 0..2 {
                frame[c] = rest[c] + work[c] * (1.0 + self.dry) + (wet[c] - work[c]) * mix;
            }
        }
    }

    /// The gain change now, in dB: below zero turning down, above it lifting.
    pub fn reduction_db(&self) -> f32 {
        let [a, b] = [self.env[0].env, self.env[1].env];
        if a.abs() >= b.abs() { a } else { b }
    }
}

pub struct Gate {
    curve: Curve,
    close: f32,
    open: [bool; 2],
    hold: usize,
    held: [usize; 2],
    style: GateStyle,
    mix: f32,
    detector: Detector,
    key: KeyFilter,
    env: [Ballistics; 2],
    look: Lookahead,
    placement: Channels,
    side: Box<Side>,
    /// The worked channels and the rest, raised to apply a fast gain without folding back.
    os: Option<Box<[Oversampler; 2]>>,
    last: [f32; 2],
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Gate {
            curve: Curve::default(),
            close: 0.0,
            open: [false; 2],
            hold: 0,
            held: [0; 2],
            style: GateStyle::Clean,
            mix: 1.0,
            detector: Detector::default(),
            key: KeyFilter::default(),
            env: [Ballistics::default(); 2],
            look: Lookahead::new(rate),
            placement: Channels::Stereo,
            side: Box::new(Side::new(rate)),
            os: None,
            last: [1.0; 2],
        }
    }

    pub fn configure(&mut self, g: &fx::Gate, rate: f32) {
        self.curve = Curve { threshold: g.threshold_db, ratio: g.ratio.max(1.0), knee: g.knee_db.max(0.0), range: g.range_db.min(-0.01), mode: DynamicsMode::Expand };
        let (attack, release, hold, hysteresis, rms) = match g.style {
            GateStyle::Classic => (0.5, 0.7, 0.0, 4.0, 0.0),
            GateStyle::Vocal => (1.5, 1.5, 0.0, 0.0, 10.0),
            GateStyle::Guitar => (1.0, 3.0, 60.0, 2.0, 0.0),
            _ => (1.0, 1.0, 0.0, 0.0, 0.0),
        };
        self.close = g.threshold_db - g.hysteresis_db.max(hysteresis);
        self.hold = ((g.hold_ms.max(0.0) + hold) * 0.001 * rate) as usize;
        self.style = g.style;
        self.mix = g.mix.clamp(0.0, 1.0);
        self.detector.set(rms, g.link, rate);
        self.detector.hold_peaks(10.0, rate);
        self.placement = g.placement;
        self.key.set(g.key_low, g.key_high, rate);
        self.side.set(&g.side, rate);
        for e in &mut self.env {
            e.set(g.release_ms * release, g.attack_ms * attack, 0.0, rate);
        }
        let factor = g.oversampling.factor();
        if self.os.as_ref().map_or(1, |o| o[0].factor()) != factor {
            self.os = (factor > 1).then(|| Box::new([Oversampler::new(factor), Oversampler::new(factor)]));
        }
        self.look.set(g.lookahead_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.os.as_ref().map_or(0, |o| o[0].latency())
    }

    /// The block about to run: the MIDI reaching it, the tempo and where the song is.
    pub fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        self.side.cue(events, bpm, beats, playing);
    }

    /// The gain change for how far open it is, `env` running from the range up to 0.
    fn change(&self, env: f32) -> f32 {
        match self.style {
            GateStyle::Ducking => self.curve.range - env,
            GateStyle::Upward => env - self.curve.range,
            _ => env,
        }
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Open the gate on `key`, or on `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let sound = key.map_or_else(|| split(self.placement.hears(), *frame).0, |k| [k[2 * i], k[2 * i + 1]]);
            let sound = if self.side.trigger == Trigger::Sound { self.key.run(sound) } else { sound };
            let heard = self.side.hear(sound);
            if self.side.audition {
                *frame = heard;
                continue;
            }
            let levels = self.detector.level(heard);
            let mut g = [1.0f32; 2];
            for c in 0..2 {
                if levels[c] >= self.curve.threshold {
                    self.open[c] = true;
                } else if levels[c] < self.close {
                    self.open[c] = false;
                }
                if self.open[c] {
                    self.held[c] = self.hold;
                } else if self.held[c] > 0 {
                    self.held[c] -= 1;
                }
                let target = if self.open[c] || self.held[c] > 0 { 0.0 } else { self.curve.gain(levels[c]) };
                let env = self.env[c].follow(target);
                g[c] = 1.0 + (db_fast(self.change(env)) - 1.0) * self.mix;
            }
            let (x, rest) = split(self.placement.works(), self.look.push(*frame));
            match self.os.as_deref_mut() {
                Some([work, others]) => {
                    let n = work.factor() as f32;
                    for (j, f) in work.up(x).iter_mut().enumerate() {
                        let t = (j + 1) as f32 / n;
                        for c in 0..2 {
                            f[c] *= self.last[c] + (g[c] - self.last[c]) * t;
                        }
                    }
                    others.up(rest);
                    let (x, rest) = (work.down(), others.down());
                    *frame = [x[0] + rest[0], x[1] + rest[1]];
                }
                None => *frame = [rest[0] + x[0] * g[0], rest[1] + x[1] * g[1]],
            }
            self.last = g;
        }
    }

    pub fn reduction_db(&self) -> f32 {
        let [a, b] = self.env.map(|e| self.change(e.env));
        if a.abs() >= b.abs() { a } else { b }
    }
}

/// The lowest of the values pushed over a sliding window, kept as a queue rising from front to
/// back so its lowest is at the front, each with the count it leaves at.
struct MinWindow {
    queue: Box<[(f32, u64)]>,
    front: usize,
    len: usize,
    count: u64,
}

impl MinWindow {
    fn new(span: usize) -> MinWindow {
        MinWindow { queue: vec![(1.0, 0); span + 2].into_boxed_slice(), front: 0, len: 0, count: 0 }
    }

    /// The lowest of `g` and the `span - 1` values before it.
    #[inline]
    fn push(&mut self, g: f32, span: usize) -> f32 {
        let cap = self.queue.len();
        let back = |s: &Self| (s.front + s.len - 1) % cap;
        while self.len > 0 && self.queue[back(self)].0 >= g {
            self.len -= 1;
        }
        let at = (self.front + self.len) % cap;
        self.queue[at] = (g, self.count + span as u64);
        self.len += 1;
        self.count += 1;
        while self.queue[self.front].1 < self.count {
            self.front = (self.front + 1) % cap;
            self.len -= 1;
        }
        self.queue[self.front].0
    }
}

/// A look-ahead peak limiter: its gain comes down over the look-ahead before each peak, so the
/// output never passes the ceiling, and releases in its style's way.
pub struct Limiter {
    input: f32,
    ceiling: f32,
    dither: Option<f32>,
    /// The noise shaping filter, fed the quantisation error of each channel.
    shape: &'static [f32],
    errors: [[f32; 3]; 2],
    seed: u32,
    unity: bool,
    dc: Option<f32>,
    dc_state: [[f32; 2]; 2],
    core: Core,
    /// Raises the rate for the core and brings it back down, when oversampling.
    os: Option<Box<Oversampler>>,
    /// The key, raised to the same rate.
    key_os: Option<Box<Oversampler>>,
}

/// Error feedback for noise shaping: none, a first order tilt, and a three tap curve after the
/// ear's, quietest in the middle.
const SHAPES: [&[f32]; 3] = [&[], &[1.0], &[1.623, -0.982, 0.109]];

/// The limiter itself, at the rate it works at.
struct Core {
    ceiling: f32,
    release: f32,
    release_ln: f32,
    attack: f32,
    link: f32,
    release_link: f32,
    style: LimiterStyle,
    true_peak: bool,
    audition: bool,
    /// The delayed sound, each frame with the gain each channel needs when it plays.
    delay: Box<[([f32; 2], [f32; 2])]>,
    len: usize,
    at: usize,
    window: [MinWindow; 2],
    /// The gain to come back up to, linked by the release link.
    window_up: [MinWindow; 2],
    env: [f32; 2],
    slow: f32,
    slow_coeff: f32,
    peaks: TruePeak,
    /// The sound held back while the true peak reading catches up with it.
    fifo: [[f32; 2]; TruePeak::LATENCY],
    fifo_at: usize,
}

impl Limiter {
    pub fn new(rate: f32, oversampling: fx::Oversampling) -> Self {
        let factor = oversampling.factor();
        let rate = rate * factor as f32;
        let max = (crate::detect::MAX_LOOKAHEAD_MS * 0.001 * rate) as usize + 2 + factor;
        let mut l = Limiter {
            input: 1.0,
            ceiling: 1.0,
            dither: None,
            shape: SHAPES[0],
            errors: [[0.0; 3]; 2],
            seed: 0x9E37_79B9,
            unity: false,
            dc: None,
            dc_state: [[0.0; 2]; 2],
            core: Core {
                ceiling: 1.0,
                release: 0.0,
                release_ln: 0.0,
                attack: 0.0,
                link: 1.0,
                release_link: 1.0,
                style: LimiterStyle::Transparent,
                true_peak: false,
                audition: false,
                delay: vec![([0.0; 2], [1.0; 2]); max].into_boxed_slice(),
                len: 1,
                at: 0,
                window: [MinWindow::new(max), MinWindow::new(max)],
                window_up: [MinWindow::new(max), MinWindow::new(max)],
                env: [1.0; 2],
                slow: 1.0,
                slow_coeff: coeff(400.0, rate),
                peaks: TruePeak::default(),
                fifo: [[0.0; 2]; TruePeak::LATENCY],
                fifo_at: 0,
            },
            os: (factor > 1).then(|| Box::new(Oversampler::new(factor))),
            key_os: (factor > 1).then(|| Box::new(Oversampler::new(factor))),
        };
        l.configure(&fx::Limiter { oversampling, ..fx::Limiter::default() }, rate / factor as f32);
        l
    }

    fn factor(&self) -> usize {
        self.os.as_ref().map_or(1, |o| o.factor())
    }

    pub fn configure(&mut self, l: &fx::Limiter, rate: f32) {
        let rate = rate * self.factor() as f32;
        self.input = db(l.gain_db);
        self.ceiling = db(l.ceiling_db);
        self.dither = l.dither.bits().map(|b| 2f32.powi(1 - b as i32));
        self.shape = SHAPES[fx::Shaping::ALL.iter().position(|s| *s == l.shaping).unwrap_or(0)];
        self.unity = l.unity;
        self.dc = l.dc_filter.then(|| 1.0 - std::f32::consts::TAU * 5.0 / (rate / self.factor() as f32));
        let c = &mut self.core;
        c.ceiling = self.ceiling;
        let release = l.release_ms * match l.style {
            LimiterStyle::Dynamic => 0.5,
            LimiterStyle::Aggressive => 0.35,
            LimiterStyle::Safe => 2.0,
            LimiterStyle::Allround => 0.8,
            LimiterStyle::Bus => 3.0,
            _ => 1.0,
        };
        c.release = coeff(release, rate);
        c.release_ln = c.release.max(1e-30).ln();
        let lookahead = l.lookahead_ms.clamp(0.1, crate::detect::MAX_LOOKAHEAD_MS);
        let attack = match l.style {
            LimiterStyle::Punchy => l.attack_ms.max(lookahead * 0.5),
            LimiterStyle::Bus => l.attack_ms.max(lookahead * 0.8),
            LimiterStyle::Allround => l.attack_ms.max(lookahead * 0.25),
            LimiterStyle::Safe => 0.0,
            _ => l.attack_ms,
        };
        c.attack = coeff(attack.min(lookahead), rate);
        c.link = l.link.clamp(0.0, 1.0);
        c.release_link = l.release_link.clamp(0.0, 1.0);
        c.audition = l.audition;
        c.style = l.style;
        c.true_peak = l.true_peak;
        let mut len = ((lookahead * 0.001 * rate) as usize).clamp(1, c.delay.len() - 2);
        if let Some(os) = &self.os {
            let factor = os.factor();
            let held = len + if c.true_peak { TruePeak::LATENCY } else { 0 };
            len += (factor - held % factor) % factor;
        }
        if len != c.len {
            c.delay.fill(([0.0; 2], [1.0; 2]));
            c.at = 0;
            c.len = len;
        }
    }

    pub fn latency(&self) -> usize {
        let held = self.core.len + if self.core.true_peak { TruePeak::LATENCY } else { 0 };
        match &self.os {
            Some(os) => held / os.factor() + os.latency(),
            None => held,
        }
    }

    #[inline]
    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Limit `buf` by the peaks of `key`, or its own without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let mut x = [frame[0] * self.input, frame[1] * self.input];
            if let Some(r) = self.dc {
                for (c, v) in x.iter_mut().enumerate() {
                    let [x1, y1] = self.dc_state[c];
                    let y = *v - x1 + r * y1;
                    self.dc_state[c] = [*v, y];
                    *v = y;
                }
            }
            let k = key.map(|k| [k[2 * i] * self.input, k[2 * i + 1] * self.input]);
            let y = match self.os.as_mut() {
                Some(os) => {
                    let keys = match (k, self.key_os.as_mut()) {
                        (Some(k), Some(ko)) => Some(ko.up(k)),
                        _ => None,
                    };
                    let up = os.up(x);
                    for (j, f) in up.iter_mut().enumerate() {
                        *f = self.core.tick(*f, keys.as_ref().map(|ks| ks[j]));
                    }
                    os.down()
                }
                None => self.core.tick(x, k),
            };
            for c in 0..2 {
                let mut y = y[c];
                if self.core.audition {
                    frame[c] = y;
                    continue;
                }
                if let Some(lsb) = self.dither {
                    let d = (self.noise() - self.noise()) * lsb;
                    let e = &mut self.errors[c];
                    let v = y - self.shape.iter().zip(e.iter()).map(|(h, e)| h * e).sum::<f32>();
                    let q = ((v + d) / lsb).round() * lsb;
                    e.rotate_right(1);
                    e[0] = q - v;
                    y = q;
                }
                y = y.clamp(-self.ceiling, self.ceiling);
                frame[c] = if self.unity { y / self.input } else { y };
            }
        }
    }

    pub fn reduction_db(&self) -> f32 {
        to_db(self.core.env[0].min(self.core.env[1]))
    }
}

impl Core {
    #[inline]
    fn tick(&mut self, mut x: [f32; 2], key: Option<[f32; 2]>) -> [f32; 2] {
        let n = self.len;
        if self.style == LimiterStyle::Aggressive {
            let soft = self.ceiling * 1.4;
            x = x.map(|v| soft * tanh(v / soft));
        }
        let heard = key.unwrap_or(x);
        let peaks = if self.true_peak {
            let late = std::mem::replace(&mut self.fifo[self.fifo_at], x);
            self.fifo_at = (self.fifo_at + 1) % TruePeak::LATENCY;
            let p = self.peaks.push(heard);
            x = late;
            p
        } else {
            [heard[0].abs(), heard[1].abs()]
        };
        let own = peaks.map(|p| if p > self.ceiling { self.ceiling / p } else { 1.0 });
        let shared = own[0].min(own[1]);
        let linked = |l: f32| own.map(|g| shared.powf(l) * g.powf(1.0 - l));
        let need = linked(self.link);
        let up = linked(self.release_link);
        let (out, needed) = std::mem::replace(&mut self.delay[self.at], (x, need));
        self.at = if self.at + 1 >= n { 0 } else { self.at + 1 };
        let deepest = self.env[0].min(self.env[1]);
        self.slow = self.slow_coeff * self.slow + (1.0 - self.slow_coeff) * deepest;
        let release = match self.style {
            LimiterStyle::Transparent | LimiterStyle::Dynamic | LimiterStyle::Allround | LimiterStyle::Modern if deepest < self.slow => (self.release_ln * 2.0).exp(),
            _ => self.release,
        };
        let mut y = [0.0f32; 2];
        for c in 0..2 {
            let down = self.window[c].push(need[c], n + 1);
            let back = self.window_up[c].push(up[c], n + 1);
            let env = self.env[c];
            let next = if down < env {
                self.attack * env + (1.0 - self.attack) * down
            } else {
                let to = back.min(1.0);
                to + (env - to) * release
            };
            self.env[c] = next.min(needed[c]);
            y[c] = if self.audition { out[c] * (1.0 - self.env[c]) } else { out[c] * self.env[c] };
        }
        y
    }
}

/// tanh to within a ten-thousandth, from Lambert's continued fraction: much quicker than the
/// library's.
#[inline]
pub(crate) fn tanh(x: f32) -> f32 {
    if x.abs() >= 4.97 {
        return x.signum();
    }
    let x2 = x * x;
    let p = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let q = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    (p / q).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn the_quick_tanh_matches_the_librarys() {
        for i in -8000..=8000 {
            let x = i as f32 / 1000.0;
            assert!((tanh(x) - x.tanh()).abs() < 1e-4, "tanh({x}) = {} not {}", tanh(x), x.tanh());
        }
    }

    #[test]
    fn the_limiters_window_finds_the_lowest_gain_it_holds() {
        let mut w = MinWindow::new(64);
        let n = 13;
        let mut seed = 7u32;
        let mut seen = Vec::new();
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let g = (seed >> 8) as f32 / (1 << 24) as f32;
            seen.push(g);
            let want = seen[seen.len().saturating_sub(n)..].iter().copied().fold(f32::MAX, f32::min);
            assert_eq!(w.push(g, n), want);
        }
    }

    fn compressor(f: impl FnOnce(&mut fx::Compressor)) -> Compressor {
        let mut s = fx::Compressor { threshold_db: -20.0, ratio: 4.0, attack_ms: 1.0, release_ms: 50.0, knee_db: 0.0, ..Default::default() };
        f(&mut s);
        let mut c = Compressor::new(RATE);
        c.configure(&s, RATE);
        c
    }

    #[test]
    fn the_compressor_settles_to_its_ratio_above_the_threshold() {
        let mut c = compressor(|_| {});
        let mut buf = sine(200.0, 1.0, 48_000);
        c.process(&mut buf);
        let out = to_db(peak(&buf[48_000..]));
        assert!((out + 15.0).abs() < 1.5, "{out}");
        let mut quiet = sine(200.0, 0.01, 48_000);
        c.process(&mut quiet);
        let mut quiet = sine(200.0, 0.01, 48_000);
        c.process(&mut quiet);
        assert!((peak(&quiet[48_000..]) - 0.01).abs() < 0.001, "below the threshold it leaves the level alone");
    }

    fn settle(c: &mut Compressor, amp: f32, freq: f32) -> f32 {
        let mut buf = sine(freq, amp, 48_000);
        c.process(&mut buf);
        to_db(peak(&buf[48_000..]))
    }

    #[test]
    fn upward_styles_lift_what_is_quiet() {
        let mut up = compressor(|c| (c.style, c.range_db) = (CompressorStyle::Upward, 24.0));
        let quiet = settle(&mut up, 0.01, 1000.0);
        assert!((quiet + 25.0).abs() < 1.5, "20 dB under at 4:1 comes up 15: {quiet}");
        assert!(settle(&mut up, 1.0, 1000.0).abs() < 0.5, "it leaves loud parts alone");

        let mut max = compressor(|c| (c.style, c.range_db) = (CompressorStyle::ToTheMax, 12.0));
        let loud = settle(&mut max, 1.0, 1000.0);
        let quiet = settle(&mut max, 0.01, 1000.0);
        assert!((loud + 12.0).abs() < 2.0 && (quiet + 28.0).abs() < 1.5, "both ways, each no further than the range: {loud} and {quiet}");
        let mut flat = compressor(|c| (c.style, c.ratio) = (CompressorStyle::ToTheMax, 1.0));
        for f in [80.0, 1000.0, 9000.0] {
            assert!(settle(&mut flat, 0.5, f).abs() - 6.02 < 0.3, "its bands add back flat at {f} Hz");
        }
    }

    #[test]
    fn mix_past_full_and_dry_gain() {
        let double = settle(&mut compressor(|c| c.mix = 2.0), 1.0, 200.0);
        assert!((double + 30.0).abs() < 2.0, "200% turns down twice as far: {double}");
        let parallel = settle(&mut compressor(|c| c.dry_db = -6.0), 1.0, 200.0);
        assert!((parallel + 3.4).abs() < 1.0, "half the dry added back: {parallel}");
        assert!((settle(&mut compressor(|c| c.dry_db = fx::DRY_OFF), 1.0, 200.0) + 15.0).abs() < 1.5);
    }

    #[test]
    fn character_colours_without_changing_quiet_levels() {
        let mut tube = compressor(|c| (c.threshold_db, c.character, c.drive_db) = (0.0, Character::Tube, 12.0));
        assert!((settle(&mut tube, 0.001, 1000.0) - to_db(0.001)).abs() < 0.3, "unity for small signals");
        let mut buf = sine(1000.0, 0.7, 4800);
        let dry = buf.clone();
        tube.process(&mut buf);
        let diff = buf.iter().zip(&dry).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(diff > 0.05, "loud parts bend: {diff}");
        let over = compressor(|c| (c.character, c.oversampling) = (Character::Diode, fx::Oversampling::X4));
        assert!(over.latency() > 0);
        assert_eq!(compressor(|c| c.oversampling = fx::Oversampling::X4).latency(), 0, "nothing to oversample without a character");
    }

    #[test]
    fn auto_threshold_compresses_quiet_and_loud_alike() {
        let depth = |auto: bool, amp: f32| {
            let mut c = compressor(|c| (c.auto_threshold, c.threshold_db) = (auto, -30.0));
            let mut buf = sine(200.0, amp, 48_000 * 5);
            c.process(&mut buf);
            to_db(peak(&buf[2 * 48_000 * 4..])) - to_db(amp)
        };
        let (loud, quiet) = (depth(true, 1.0), depth(true, 0.01));
        assert!(quiet < -3.0 && (loud - quiet).abs() < 2.0, "{loud} and {quiet}");
        assert!(depth(false, 0.01).abs() < 0.5, "without it the quiet one is under the threshold");
    }

    #[test]
    fn pulses_and_notes_trigger_it_without_any_sound_to_hear() {
        let mut pulse = compressor(|c| (c.side.trigger, c.side.pulse) = (Trigger::Pulse, 1.0));
        pulse.cue([], 120.0, 0.0, true);
        let mut buf = vec![0.1f32; 2 * 48_000];
        pulse.process(&mut buf);
        let at = |b: &[f32], ms: f32| b[2 * (ms * 48.0) as usize];
        assert!(at(&buf, 2.0) < 0.05 && at(&buf, 499.0) > at(&buf, 400.0) && at(&buf, 502.0) < 0.05, "down on each beat, back up between");

        let mut notes = compressor(|c| c.side.trigger = Trigger::Notes);
        notes.cue([(1000, [0x90, 60, 127]), (20_000, [0x80, 60, 0])], 120.0, 0.0, true);
        let mut buf = vec![0.1f32; 2 * 48_000];
        notes.process(&mut buf);
        assert!(at(&buf, 15.0) > 0.099, "nothing before the note");
        assert!(at(&buf, 300.0) < 0.05, "down while it's held");
        assert!(at(&buf, 900.0) > 0.099, "back once it's let go");
    }

    #[test]
    fn the_side_chain_eq_shapes_what_it_hears_and_audition_plays_it() {
        let mut cut = compressor(|c| {
            c.side.add();
            c.side.eq[0].freq = 1000.0;
        });
        assert!(settle(&mut cut, 1.0, 60.0) > -2.0, "a low cut keeps bass from driving it");
        assert!(settle(&mut cut, 1.0, 5000.0) < -10.0, "but highs still do");
        let mut listen = compressor(|c| {
            c.side.add();
            c.side.eq[0].freq = 1000.0;
            c.side.audition = true;
        });
        assert!(settle(&mut listen, 1.0, 60.0) < -40.0, "audition plays the cut sound");
    }

    #[test]
    fn range_mix_and_lookahead_shape_the_compressor() {
        let settle = |c: &mut Compressor| {
            let mut buf = sine(200.0, 1.0, 48_000);
            c.process(&mut buf);
            to_db(peak(&buf[48_000..]))
        };
        assert!((settle(&mut compressor(|c| c.range_db = 3.0)) + 3.0).abs() < 0.5, "never more than the range");
        let half = settle(&mut compressor(|c| c.mix = 0.5));
        assert!(half > -6.5 && half < -3.0, "half dry: {half}");
        let mut ahead = compressor(|c| c.lookahead_ms = 5.0);
        assert_eq!(ahead.latency(), 240);
        let mut hit = vec![0.0; 2 * 4800];
        for f in hit[2 * 2000..].chunks_mut(2) {
            f[0] = 1.0;
            f[1] = 1.0;
        }
        ahead.process(&mut hit);
        assert!(hit[2 * 2240] < 0.9, "it is already turning down when the hit plays");
        for style in CompressorStyle::ALL.into_iter().filter(|s| s.lowers()) {
            assert!(settle(&mut compressor(|c| c.style = style)) < -6.0, "{style:?} compresses");
        }
    }

    #[test]
    fn mid_side_compression_leaves_the_other_part_alone() {
        let mut c = compressor(|c| c.placement = Channels::Side);
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 200.0 * i as f32 / RATE).sin();
            [s, s]
        }).collect();
        c.process(&mut buf);
        assert!((peak(&buf[48_000..]) - 1.0).abs() < 1e-3, "a mono signal has no side to compress");
    }

    /// A second of a 200 Hz mid at `mid` and a 3 kHz side at `side`, through `f`, measured as
    /// the side's peak at the end.
    fn side_after(mid: f32, side: f32, f: &mut dyn FnMut(&mut [f32])) -> f32 {
        let wave = |hz: f32, i: usize| (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| [mid * wave(200.0, i) + side * wave(3000.0, i), mid * wave(200.0, i) - side * wave(3000.0, i)]).collect();
        f(&mut buf);
        buf[48_000..].as_chunks::<2>().0.iter().map(|[l, r]| (0.5 * (l - r)).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn the_mid_can_trigger_the_side_and_the_side_the_mid() {
        let mut by_mid = compressor(|c| c.placement = Channels::SideByMid);
        assert!(side_after(1.0, 0.05, &mut |b| by_mid.process(b)) < 0.02, "a loud mid turns a quiet side down");
        let mut by_mid = compressor(|c| c.placement = Channels::SideByMid);
        assert!((side_after(0.01, 1.0, &mut |b| by_mid.process(b)) - 1.0).abs() < 0.02, "a loud side alone doesn't");
        let mut gate = Gate::new(RATE);
        gate.configure(&fx::Gate { placement: Channels::SideByMid, threshold_db: -30.0, ..Default::default() }, RATE);
        assert!(side_after(0.001, 1.0, &mut |b| gate.process(b)) < 0.01, "a quiet mid shuts the side even when it is loud");
    }

    #[test]
    fn the_gate_opens_each_channel_by_itself_when_unlinked() {
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate { link: 0.0, threshold_db: -30.0, ..Default::default() }, RATE);
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 200.0 * i as f32 / RATE).sin();
            [s, 0.003 * s]
        }).collect();
        g.process(&mut buf);
        let right = buf[48_000..].as_chunks::<2>().0.iter().map(|f| f[1].abs()).fold(0.0, f32::max);
        assert!(right < 0.0003, "the quiet right shuts though the left is open: {right}");
    }

    #[test]
    fn the_gate_closes_below_its_threshold() {
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate::default(), RATE);
        let mut quiet = sine(200.0, db(-60.0), 48_000);
        g.process(&mut quiet);
        assert!(peak(&quiet[48_000..]) < 1e-5);
        let mut loud = sine(200.0, db(-20.0), 48_000);
        g.process(&mut loud);
        assert!((peak(&loud[48_000..]) - db(-20.0)).abs() < 0.01);
    }

    #[test]
    fn the_gate_expands_ducks_and_holds_open_with_hysteresis() {
        let run = |s: fx::Gate, amp: f32| {
            let mut g = Gate::new(RATE);
            g.configure(&s, RATE);
            let mut buf = sine(200.0, amp, 48_000);
            g.process(&mut buf);
            to_db(peak(&buf[48_000..]))
        };
        let gentle = run(fx::Gate { ratio: 2.0, threshold_db: -30.0, ..Default::default() }, db(-40.0));
        assert!((gentle + 50.0).abs() < 1.0, "2:1 below the threshold doubles the distance: {gentle}");
        let ducked = run(fx::Gate { style: fx::GateStyle::Ducking, range_db: -12.0, threshold_db: -30.0, ..Default::default() }, db(-10.0));
        assert!((ducked + 22.0).abs() < 1.0, "a loud key turns it down by the range: {ducked}");
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate { threshold_db: -30.0, hysteresis_db: 10.0, hold_ms: 0.0, ..Default::default() }, RATE);
        let mut open = sine(200.0, db(-20.0), 4800);
        g.process(&mut open);
        let mut between = sine(200.0, db(-35.0), 48_000);
        g.process(&mut between);
        assert!((to_db(peak(&between[48_000..])) + 35.0).abs() < 0.1, "stays open until 10 dB under");
    }

    #[test]
    fn upward_gates_lift_and_notes_open_the_gate() {
        let run = |s: fx::Gate, amp: f32| {
            let mut g = Gate::new(RATE);
            g.configure(&s, RATE);
            let mut buf = sine(200.0, amp, 48_000);
            g.process(&mut buf);
            to_db(peak(&buf[48_000..]))
        };
        let up = fx::Gate { style: fx::GateStyle::Upward, range_db: -6.0, threshold_db: -30.0, ..Default::default() };
        assert!((run(up, db(-20.0)) + 14.0).abs() < 0.5, "open lifts by the range");
        assert!((run(up, db(-50.0)) + 50.0).abs() < 0.5, "closed leaves it be");

        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate { range_db: -60.0, threshold_db: -30.0, side: fx::SideChain { trigger: Trigger::Notes, ..Default::default() }, ..Default::default() }, RATE);
        g.cue([(12_000, [0x90, 60, 127]), (18_000, [0x80, 60, 0])], 120.0, 0.0, true);
        let mut buf = vec![0.1f32; 2 * 48_000];
        g.process(&mut buf);
        let at = |ms: f32| buf[2 * (ms * 48.0) as usize].abs();
        assert!(at(200.0) < 0.01, "shut before the note");
        assert!(at(340.0) > 0.09, "open while it's held");
        assert!(at(950.0) < 0.01, "shut again after");
    }

    #[test]
    fn an_oversampled_gate_still_gates() {
        let mut g = Gate::new(RATE);
        g.configure(&fx::Gate { threshold_db: -30.0, range_db: -40.0, oversampling: fx::Oversampling::X4, ..Default::default() }, RATE);
        let lag = g.latency();
        assert!(lag > 0, "going up and down takes time");
        let mut loud = sine(200.0, db(-10.0), 48_000);
        g.process(&mut loud);
        assert!((to_db(peak(&loud[48_000..])) + 10.0).abs() < 0.2, "open passes it");
        let mut quiet = sine(200.0, db(-40.0), 48_000);
        g.process(&mut quiet);
        assert!((to_db(peak(&quiet[48_000..])) + 80.0).abs() < 1.0, "closed takes the range off");
    }

    fn limiter(f: impl FnOnce(&mut fx::Limiter)) -> Limiter {
        let mut s = fx::Limiter { gain_db: 6.0, ceiling_db: -1.0, release_ms: 50.0, ..Default::default() };
        f(&mut s);
        let mut l = Limiter::new(RATE, fx::Oversampling::Off);
        l.configure(&s, RATE);
        l
    }

    #[test]
    fn the_limiter_never_passes_the_ceiling() {
        for style in LimiterStyle::ALL {
            for attack in [0.0, 1.0] {
                let mut l = limiter(|l| {
                    l.style = style;
                    l.attack_ms = attack;
                });
                let mut buf = sine(100.0, 1.0, 48_000);
                buf[20_000] = 3.0;
                l.process(&mut buf);
                assert!(peak(&buf) <= db(-1.0) + 1e-5, "{style:?} {}", peak(&buf));
                assert!(peak(&buf) > db(-1.5), "{style:?}");
            }
        }
        assert_eq!(limiter(|_| {}).latency(), 72);
        assert_eq!(limiter(|l| l.true_peak = true).latency(), 76);
    }

    #[test]
    fn true_peak_limiting_keeps_the_peaks_between_samples_under_too() {
        let mut l = limiter(|l| {
            l.true_peak = true;
            l.gain_db = 12.0;
        });
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = (std::f32::consts::TAU * 12_000.0 * i as f32 / RATE + 0.785).sin() * 0.7;
            [s, s]
        }).collect();
        l.process(&mut buf);
        let mut check = TruePeak::default();
        let most = buf[4800..].as_chunks::<2>().0.iter().fold(0.0f32, |m, f| m.max(check.push(*f)[0]));
        assert!(to_db(most) < -0.8, "{}", to_db(most));
    }

    #[test]
    fn oversampling_reports_its_delay_and_catches_more_between_samples() {
        let made = |os: fx::Oversampling, gain_db: f32| {
            let s = fx::Limiter { gain_db, ceiling_db: -1.0, release_ms: 50.0, oversampling: os, ..Default::default() };
            let mut l = Limiter::new(RATE, os);
            l.configure(&s, RATE);
            l
        };
        for os in [fx::Oversampling::X2, fx::Oversampling::X4, fx::Oversampling::X32] {
            let mut l = made(os, 0.0);
            let lat = l.latency();
            let mut buf = vec![0.0f32; 2 * 4096];
            buf[2 * 10] = 0.5;
            l.process(&mut buf);
            let at = buf.iter().step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
            assert_eq!(at, 10 + lat, "{os:?}");
        }
        let tone = || -> Vec<f32> {
            (0..48_000).flat_map(|i| {
                let s = (std::f32::consts::TAU * 12_000.0 * i as f32 / RATE + 0.785).sin() * 0.7;
                [s, s]
            }).collect()
        };
        let between = |os| {
            let mut l = made(os, 12.0);
            let mut buf = tone();
            l.process(&mut buf);
            assert!(peak(&buf) <= db(-1.0) + 1e-5);
            let mut check = TruePeak::default();
            to_db(buf[4800..].as_chunks::<2>().0.iter().fold(0.0f32, |m, f| m.max(check.push(*f)[0])))
        };
        let (plain, over) = (between(fx::Oversampling::Off), between(fx::Oversampling::X8));
        assert!(over < plain - 1.0 && over < 0.0, "{plain} {over}");
    }

    #[test]
    fn dither_lands_on_the_bit_grid() {
        let mut l = limiter(|l| {
            l.dither = fx::Dither::Bits16;
            l.gain_db = 0.0;
        });
        let mut buf = sine(100.0, 0.25, 4800);
        l.process(&mut buf);
        let lsb = 2f32.powi(-15);
        assert!(buf.iter().all(|v| ((v / lsb) - (v / lsb).round()).abs() < 1e-3));
    }

    #[test]
    fn noise_shaping_pushes_the_error_up_and_stays_on_the_grid() {
        let tilt = |shaping: fx::Shaping| {
            let mut l = limiter(|l| (l.dither, l.shaping, l.gain_db) = (fx::Dither::Bits20, shaping, 0.0));
            let dry = sine(100.0, 0.25, 48_000);
            let mut buf = dry.clone();
            l.process(&mut buf);
            let lsb = 2f32.powi(-19);
            assert!(buf.iter().all(|v| ((v / lsb) - (v / lsb).round()).abs() < 2e-2), "{shaping:?} lands on 20 bits");
            let lag = 2 * l.latency();
            let e: Vec<f32> = buf[lag..].iter().zip(&dry).step_by(2).map(|(a, b)| a - b).collect();
            let level: f32 = e.iter().map(|x| x * x).sum();
            let change: f32 = e.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
            change / level
        };
        let (basic, optimised, weighted) = (tilt(fx::Shaping::Basic), tilt(fx::Shaping::Optimised), tilt(fx::Shaping::Weighted));
        assert!(optimised > basic * 1.2 && weighted > basic * 1.2, "the error moves to the top: {basic} {optimised} {weighted}");
    }

    #[test]
    fn release_link_brings_the_quiet_side_down_with_the_loud_one() {
        let right = |release_link: f32| {
            let mut l = limiter(|l| (l.link, l.release_link) = (0.0, release_link));
            let mut buf: Vec<f32> = (0..48_000).flat_map(|i| [if i % 4800 < 2400 { 1.0 } else { 0.1 }, 0.2]).collect();
            l.process(&mut buf);
            buf[48_000..].iter().skip(1).step_by(2).fold(1.0f32, |a, x| a.min(x.abs()))
        };
        let (apart, together) = (right(0.0), right(1.0));
        assert!((apart - 0.4).abs() < 0.01, "unlinked, the right only takes the gain: {apart}");
        assert!(together < 0.3, "linked, it follows the left down as it releases: {together}");
    }

    #[test]
    fn dc_filter_unity_gain_audition_and_key() {
        let mut dc = limiter(|l| (l.dc_filter, l.gain_db) = (true, 0.0));
        let mut buf = vec![0.3f32; 2 * 48_000];
        dc.process(&mut buf);
        assert!(buf[2 * 47_000..].iter().all(|v| v.abs() < 0.01), "the offset is gone");

        let mut unity = limiter(|l| (l.unity, l.gain_db) = (true, 12.0));
        assert!((settle_limiter(&mut unity, 0.05) - to_db(0.05)).abs() < 0.2, "quiet sound comes out as it went in");

        let mut listen = limiter(|l| l.audition = true);
        assert!(settle_limiter(&mut listen, 0.05) < -60.0, "nothing taken from a quiet sound");
        assert!(settle_limiter(&mut listen, 1.0) > -12.0, "plenty from a loud one");

        let mut keyed = limiter(|l| l.gain_db = 0.0);
        let mut buf = sine(200.0, 0.1, 48_000);
        let key = sine(200.0, 2.0, 48_000);
        keyed.process_keyed(&mut buf, Some(&key));
        assert!(peak(&buf[48_000..]) < 0.06, "a loud key turns a quiet sound down");
    }

    fn settle_limiter(l: &mut Limiter, amp: f32) -> f32 {
        let mut buf = sine(200.0, amp, 48_000);
        l.process(&mut buf);
        to_db(peak(&buf[48_000..]))
    }
}
