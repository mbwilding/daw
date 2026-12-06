//! Compressor, gate, limiter and saturation, built from the parts in [`crate::detect`].

use crate::biquad::BandFilter;
use crate::de_esser::Crossover;
use crate::detect::{Ballistics, Curve, Detector, KeyFilter, Lookahead, SteepKey, db_fast, split};
use crate::oversample::{GainStage, Oversampler};
use crate::{coeff, db};
use daw_core::fx::{self, Channels, CompCharacter as Character, CompressorStyle, DynamicsMode, GateStyle, Trigger};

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

/// The gain change in dB for a level: turned down past the threshold, lifted below it, or both.
#[derive(Clone, Copy, Default)]
struct Shape {
    down: Option<Curve>,
    up: Option<Curve>,
}

impl Shape {
    fn new(c: &fx::Compressor, threshold: f32, knee: f32) -> Shape {
        let curve = |ratio: f32, range| Curve { threshold, ratio: ratio.max(1.0), knee, range, mode: DynamicsMode::Compress };
        let down = if c.limits() { f32::INFINITY } else { c.ratio };
        let up = if c.style == CompressorStyle::ToTheMax { c.below_ratio } else { c.ratio };
        Shape { down: c.style.lowers().then(|| curve(down, -c.range_db.max(0.0))), up: c.style.lifts().then(|| curve(up, c.range_db.clamp(0.0, MOST_LIFT))) }
    }

    #[inline]
    fn gain(&self, level: f32) -> f32 {
        self.down.map_or(0.0, |d| d.gain(level)) + self.up.map_or(0.0, |u| u.gain(level))
    }

    /// Both stages moved `by` dB.
    fn shifted(mut self, by: f32) -> Shape {
        for c in [&mut self.down, &mut self.up].into_iter().flatten() {
            c.threshold += by;
        }
        self
    }

    /// The lifting stage moved `by` dB below the threshold.
    fn lift_under(mut self, by: f32) -> Shape {
        if let Some(u) = self.up.as_mut() {
            u.threshold -= by;
        }
        self
    }
}

/// How far below the threshold each of the three band style's lifting stages starts, low to
/// high, so the lows and highs only come up once they are well down.
const BAND_LIFT_UNDER: [f32; 3] = [4.0, 0.0, 6.0];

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
    fn set(&mut self, low: f32, high: f32, rate: f32) {
        let low = low.clamp(20.0, rate * 0.2);
        let high = high.clamp(low * 1.5, rate * 0.45);
        self.x[0].set(low, rate);
        self.x[1].set(high, rate);
        self.x[2].set(high, rate);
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
    /// Holds back the dry work and rest to meet a wet coloured after the gain change.
    align: [Lookahead; 2],
    /// Each channel's slow wander of drive, as a circuit warms and settles, toward a target
    /// picked afresh every so often.
    drift: [f32; 2],
    drift_to: [f32; 2],
    drift_k: f32,
    drift_left: u32,
    drift_every: u32,
    seed: u32,
}

/// How far the character's drive wanders either way, as a part of itself.
const DRIFT: f32 = 0.03;

impl Colour {
    fn new() -> Colour {
        Colour {
            kind: Character::Off,
            drive: 1.0,
            over: Oversampler::new(1),
            low: [0.0; 2],
            low_k: 0.0,
            align: [Lookahead::frames(0), Lookahead::frames(0)],
            drift: [0.0; 2],
            drift_to: [0.0; 2],
            drift_k: 0.0,
            drift_left: 0,
            drift_every: 1,
            seed: 0x2545_F491,
        }
    }

    #[inline]
    fn wander(&mut self) {
        if self.drift_left == 0 {
            self.drift_left = self.drift_every;
            for t in &mut self.drift_to {
                self.seed ^= self.seed << 13;
                self.seed ^= self.seed >> 17;
                self.seed ^= self.seed << 5;
                *t = (self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * DRIFT;
            }
        }
        self.drift_left -= 1;
        for c in 0..2 {
            self.drift[c] += self.drift_k * (self.drift_to[c] - self.drift[c]);
        }
    }

    /// Changing the oversampling builds the oversampler again, so it's part of the layout and
    /// never changes on the audio thread.
    fn set(&mut self, c: &fx::Compressor, rate: f32) {
        self.kind = c.character;
        self.drive = db(c.drive_db);
        let factor = c.oversampling.factor();
        if self.over.factor() != factor {
            self.over = Oversampler::new(factor);
            let most = self.over.latency();
            self.align = [Lookahead::frames(most), Lookahead::frames(most)];
        }
        self.low_k = 1.0 - (-std::f32::consts::TAU * 2500.0 / (rate * factor as f32)).exp();
        self.drift_every = (rate * 0.7) as u32;
        self.drift_k = 1.0 - coeff(400.0, rate);
        let lag = if c.character_after { self.latency() } else { 0 };
        self.align.iter_mut().for_each(|a| a.set_len(lag));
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
        self.wander();
        let (kind, k) = (self.kind, self.low_k);
        let d = [self.drive * (1.0 + self.drift[0]), self.drive * (1.0 + self.drift[1])];
        let low = &mut self.low;
        for s in self.over.up(f).iter_mut() {
            for c in 0..2 {
                s[c] = if kind == Character::Bright {
                    low[c] += k * (s[c] - low[c]);
                    let high = s[c] - low[c];
                    low[c] + Self::shape(kind, d[c], high)
                } else {
                    Self::shape(kind, d[c], s[c])
                };
            }
        }
        self.over.down()
    }
}

/// The most MIDI messages a block keeps for note triggering.
const CUES: usize = 128;

/// What the detector hears when it isn't the sound: a pulse in time or the notes played, and
/// the EQ on it when it is.
struct Side {
    trigger: Trigger,
    audition: bool,
    eq: [BandFilter; fx::SIDE_BANDS],
    used: [bool; fx::SIDE_BANDS],
    gain: f32,
    pulse: f64,
    /// The part of each pulse it stays up for.
    length: f64,
    note_decay: f32,
    bpm: f32,
    rate: f32,
    /// Song position in beats at the block's start, while playing.
    beats: Option<f64>,
    /// Frames into the block so far.
    at: u32,
    /// Where a free running pulse is, in beats, when the song is stopped.
    free: f64,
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
            eq: [BandFilter::default(); fx::SIDE_BANDS],
            used: [false; fx::SIDE_BANDS],
            gain: 1.0,
            pulse: 1.0,
            length: 0.3,
            note_decay: coeff(80.0, rate),
            bpm: 120.0,
            rate,
            beats: None,
            at: 0,
            free: 0.0,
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
        self.gain = db(s.gain_db);
        self.pulse = (s.pulse.clamp(1.0 / 64.0, 16.0) / s.pulse_offset.clamp(0.5, 2.0)) as f64;
        self.length = s.pulse_length.clamp(0.01, 1.0) as f64;
        for (k, b) in s.eq.iter().enumerate() {
            self.used[k] = b.active();
            if self.used[k] {
                self.eq[k].configure(&b.eq(), rate);
            }
        }
    }

    /// The block about to run: its MIDI and where the song is.
    fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        self.bpm = bpm;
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
                    self.eq[k].process(&mut x);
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
                let phase = at / self.pulse;
                self.env = if phase - phase.floor() < self.length { 1.0 } else { 0.0 };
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
        if self.gain == 1.0 { out } else { [out[0] * self.gain, out[1] * self.gain] }
    }
}

pub struct Compressor {
    shape: Shape,
    /// The three band style's shapes, each lifting from its own depth.
    band_shapes: [Shape; 3],
    makeup: f32,
    mix: f32,
    dry: f32,
    /// What the compressed signal's mid and side are scaled by.
    balance: [f32; 2],
    listen: bool,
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
    /// Holds back what the detector hears by as much as a fixed delay is longer than the
    /// lookahead.
    hear_late: Lookahead,
    last: [f32; 2],
    bands: Option<Box<([Band; 3], Splitter, Splitter)>>,
    /// The three band style's gains, low to high, in dB.
    band_db: [f32; 3],
    colour: Colour,
    after: bool,
    /// Applies the gain change at a higher rate, when oversampling and nothing else does.
    os: Option<Box<GainStage>>,
    side: Box<Side>,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Compressor {
            shape: Shape::default(),
            band_shapes: [Shape::default(); 3],
            makeup: 0.0,
            mix: 1.0,
            dry: 0.0,
            balance: [1.0; 2],
            listen: false,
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
            hear_late: Lookahead::new(rate),
            last: [0.0; 2],
            bands: None,
            band_db: [0.0; 3],
            colour: Colour::new(),
            after: false,
            os: None,
            side: Box::new(Side::new(rate)),
        }
    }

    pub fn configure(&mut self, c: &fx::Compressor, rate: f32) {
        let st = style(c.style);
        let (hold, peaks) = (c.hold_ms, if c.style.lifts() { LIFT_HOLD_MS } else { 0.0 });
        let attack = if c.limits() { c.attack_ms.min(10.0) } else { c.attack_ms };
        self.shape = Shape::new(c, c.threshold_db, c.knee_db.max(0.0) + st.knee);
        self.band_shapes = BAND_LIFT_UNDER.map(|u| self.shape.lift_under(u));
        let auto = if c.auto_gain { -self.shape.gain(-12.0) * 0.5 } else { 0.0 };
        self.makeup = c.makeup_db + auto;
        self.mix = c.mix.clamp(0.0, 2.0);
        self.dry = if c.dry_db <= fx::DRY_OFF { 0.0 } else { db(c.dry_db) };
        let tilt = c.wet_balance.clamp(-1.0, 1.0);
        self.balance = [1.0 - tilt.max(0.0), 1.0 + tilt.min(0.0)];
        self.listen = c.listen;
        self.placement = c.placement;
        self.feedback = st.feedback;
        self.release = st.release;
        self.auto_release = c.auto_release;
        self.detector.set(st.rms_ms, c.link, rate);
        self.detector.hold_peaks(peaks, rate);
        self.key.set(c.key_low, c.key_high, rate);
        for e in &mut self.env {
            e.set(attack * st.attack, c.release_ms, hold, rate);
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
                    e.set(attack * st.attack, c.release_ms, hold, rate);
                }
            }
            b.1.set(c.x_low, c.x_high, rate);
            b.2.set(c.x_low, c.x_high, rate);
            self.band_db = [c.low_db, c.mid_db, c.high_db];
        } else {
            self.bands = None;
        }
        let frames = |ms: f32| (ms.clamp(0.0, crate::detect::MAX_LOOKAHEAD_MS) * 0.001 * rate) as usize;
        let (delay, ahead) = (frames(c.delay_ms()), frames(c.lookahead()));
        self.look.set_len(delay);
        self.hear_late.set_len(delay - ahead.min(delay));
        self.colour.set(c, rate);
        self.after = c.character_after;
        let gain_os = !(c.character != Character::Off && c.character_after) && c.style != CompressorStyle::ToTheMax;
        GainStage::follow(&mut self.os, if gain_os { c.oversampling } else { fx::Oversampling::Off });
        self.side.set(&c.side, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.colour.latency() + self.os.as_ref().map_or(0, |o| o.latency())
    }

    /// The block about to run: the MIDI reaching it, the tempo and where the song is.
    pub fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        self.side.cue(events, bpm, beats, playing);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// The compressed signal's mid and side scaled by the wet balance.
    #[inline]
    fn balanced(&self, f: [f32; 2]) -> [f32; 2] {
        if self.balance == [1.0; 2] {
            return f;
        }
        let (m, s) = (0.5 * (f[0] + f[1]) * self.balance[0], 0.5 * (f[0] - f[1]) * self.balance[1]);
        [m + s, m - s]
    }

    /// Compress `buf` by how loud `key` is, or `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        let deeper = self.mix.max(1.0);
        let mix = self.mix.min(1.0);
        let colour_first = self.colour.on() && !self.after;
        let colour_last = self.colour.on() && self.after;
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let input = if colour_first { self.colour.run(*frame) } else { *frame };
            let fed_back = key.is_none() && self.feedback;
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
            let heard = if fed_back { heard } else { self.hear_late.push(heard) };
            let by = match self.auto.as_mut() {
                Some([power, level]) => {
                    let [fast, slow] = self.auto_coeff;
                    *power = fast * *power + (1.0 - fast) * 0.5 * (heard[0] * heard[0] + heard[1] * heard[1]);
                    let now = 10.0 * power.max(1e-12).log10() + 3.0;
                    if now > -70.0 {
                        *level = slow * *level + (1.0 - slow) * now;
                    }
                    *level - AUTO_REFERENCE
                }
                None => 0.0,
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
            let shaped = self.balanced(work);
            let mut g = [1.0f32; 2];
            let mut wet = [0.0f32; 2];
            if let Some(b) = self.bands.as_deref_mut() {
                let (bands, hear, play) = b;
                let parts = hear.run(heard);
                let audio = play.run(shaped);
                for (k, band) in bands.iter_mut().enumerate() {
                    let levels = band.detector.level(parts[k]);
                    let shape = self.band_shapes[k].shifted(by);
                    for c in 0..2 {
                        let env = band.env[c].follow_down(shape.gain(levels[c]), scale);
                        wet[c] += audio[k][c] * db_fast(env * deeper + self.makeup + self.band_db[k]);
                    }
                }
                self.env[0].env = bands.iter().map(|b| b.env[0].env.min(b.env[1].env)).fold(0.0, f32::min);
                self.env[1].env = self.env[0].env;
            } else {
                let shape = self.shape.shifted(by);
                let levels = self.detector.level(heard);
                for c in 0..2 {
                    let env = self.env[c].follow_down(shape.gain(levels[c]), scale);
                    g[c] = if env.abs() < 1e-4 && self.makeup == 0.0 { 1.0 } else { db_fast(env * deeper + self.makeup) };
                    wet[c] = shaped[c] * g[c];
                }
            }
            self.last = wet;
            if colour_last || self.bands.is_some() {
                let (wet, work, rest) = if colour_last { (self.colour.run(wet), self.colour.align[0].push(work), self.colour.align[1].push(rest)) } else { (wet, work, rest) };
                for c in 0..2 {
                    frame[c] = if self.listen { work[c] * (mix - self.dry) - wet[c] * mix } else { rest[c] + work[c] * (1.0 + self.dry - mix) + wet[c] * mix };
                }
                continue;
            }
            let (other, gain) = if self.listen {
                ([work[0] * (mix - self.dry), work[1] * (mix - self.dry)], [-g[0] * mix, -g[1] * mix])
            } else {
                let keep = 1.0 + self.dry - mix;
                ([rest[0] + work[0] * keep, rest[1] + work[1] * keep], [g[0] * mix, g[1] * mix])
            };
            *frame = match self.os.as_deref_mut() {
                Some(os) => os.run(shaped, other, gain),
                None => [other[0] + shaped[0] * gain[0], other[1] + shaped[1] * gain[1]],
            };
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
    /// The upward style's curve: lifting above its own threshold, no further than the range.
    up: Curve,
    close: f32,
    open: [bool; 2],
    hold: usize,
    held: [usize; 2],
    style: GateStyle,
    mix: f32,
    dry: f32,
    /// What each detector hears, from -1 for the left to 1 for the right.
    sources: [f32; 2],
    mid_side: bool,
    detector: Detector,
    key: SteepKey,
    env: [Ballistics; 2],
    look: Lookahead,
    placement: Channels,
    side: Box<Side>,
    os: Option<Box<GainStage>>,
}

/// A frame's mid and side, or back: the same sum and difference, halved one way.
#[inline]
fn to_mid_side(f: [f32; 2]) -> [f32; 2] {
    [0.5 * (f[0] + f[1]), 0.5 * (f[0] - f[1])]
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Gate {
            curve: Curve::default(),
            up: Curve::default(),
            close: 0.0,
            open: [false; 2],
            hold: 0,
            held: [0; 2],
            style: GateStyle::Clean,
            mix: 1.0,
            dry: 0.0,
            sources: [-1.0, 1.0],
            mid_side: false,
            detector: Detector::default(),
            key: SteepKey::default(),
            env: [Ballistics::default(); 2],
            look: Lookahead::new(rate),
            placement: Channels::Stereo,
            side: Box::new(Side::new(rate)),
            os: None,
        }
    }

    pub fn configure(&mut self, g: &fx::Gate, rate: f32) {
        self.curve = Curve { threshold: g.threshold_db, ratio: g.ratio.max(1.0), knee: g.knee_db.max(0.0), range: g.range_db.min(-0.01), mode: DynamicsMode::Expand };
        self.up = Curve { threshold: g.up_threshold_db, ratio: g.up_ratio.max(1.0), knee: g.knee_db.max(0.0), range: (-g.range_db).max(0.01), mode: DynamicsMode::Expand };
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
        self.dry = if g.dry_db <= fx::DRY_OFF { 0.0 } else { db(g.dry_db) };
        self.sources = [g.source_left.clamp(-1.0, 1.0), g.source_right.clamp(-1.0, 1.0)];
        self.mid_side = g.mid_side;
        self.detector.set(rms, g.link, rate);
        self.detector.hold_peaks(10.0, rate);
        self.placement = g.placement;
        self.key.set(g.key_low, g.key_high, rate);
        self.side.set(&g.side, rate);
        for e in &mut self.env {
            if g.style == GateStyle::Upward {
                e.set(g.attack_ms, g.release_ms, g.hold_ms, rate);
            } else {
                e.set(g.release_ms * release, g.attack_ms * attack, 0.0, rate);
            }
        }
        GainStage::follow(&mut self.os, g.oversampling);
        self.look.set(g.lookahead_ms, rate);
    }

    pub fn latency(&self) -> usize {
        self.look.latency() + self.os.as_ref().map_or(0, |o| o.latency())
    }

    /// The block about to run: the MIDI reaching it, the tempo and where the song is.
    pub fn cue(&mut self, events: impl IntoIterator<Item = (u32, [u8; 3])>, bpm: f32, beats: f64, playing: bool) {
        self.side.cue(events, bpm, beats, playing);
    }

    /// The gain change for how far open it is, `env` running from the range up to 0, or for
    /// the upward style, how far it lifts.
    fn change(&self, env: f32) -> f32 {
        match self.style {
            GateStyle::Ducking => self.curve.range - env,
            _ => env,
        }
    }

    /// What each channel's detector hears, mixed from the two by its source.
    #[inline]
    fn route(&self, f: [f32; 2]) -> [f32; 2] {
        if self.sources == [-1.0, 1.0] {
            return f;
        }
        self.sources.map(|p| f[0] * (1.0 - p) * 0.5 + f[1] * (1.0 + p) * 0.5)
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Open the gate on `key`, or on `buf` itself without one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        for (i, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let f = if self.mid_side { to_mid_side(*frame) } else { *frame };
            let k = key.map(|k| [k[2 * i], k[2 * i + 1]]).map(|k| if self.mid_side { to_mid_side(k) } else { k });
            let sound = k.unwrap_or_else(|| split(self.placement.hears(), f).0);
            let sound = if self.side.trigger == Trigger::Sound { self.key.run(sound) } else { sound };
            let heard = self.side.hear(sound);
            if self.side.audition {
                *frame = heard;
                continue;
            }
            let levels = self.detector.level(self.route(heard));
            let mut g = [1.0f32; 2];
            for c in 0..2 {
                if self.style == GateStyle::Upward {
                    let env = self.env[c].follow(self.up.gain(levels[c]));
                    g[c] = 1.0 + (db_fast(env) - 1.0) * self.mix;
                    continue;
                }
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
            let (x, rest) = split(self.placement.works(), self.look.push(f));
            let other = [rest[0] + x[0] * self.dry, rest[1] + x[1] * self.dry];
            let out = match self.os.as_deref_mut() {
                Some(os) => os.run(x, other, g),
                None => [other[0] + x[0] * g[0], other[1] + x[1] * g[1]],
            };
            *frame = if self.mid_side { [out[0] + out[1], out[0] - out[1]] } else { out };
        }
    }

    pub fn reduction_db(&self) -> f32 {
        let [a, b] = self.env.map(|e| self.change(e.env));
        if a.abs() >= b.abs() { a } else { b }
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

        let mut max = compressor(|c| (c.style, c.range_db, c.below_ratio) = (CompressorStyle::ToTheMax, 12.0, 4.0));
        let loud = settle(&mut max, 1.0, 1000.0);
        let quiet = settle(&mut max, 0.01, 1000.0);
        assert!((loud + 12.0).abs() < 2.0 && (quiet + 28.0).abs() < 1.5, "both ways, each no further than the range: {loud} and {quiet}");
        let mut flat = compressor(|c| (c.style, c.ratio, c.below_ratio) = (CompressorStyle::ToTheMax, 1.0, 1.0));
        for f in [80.0, 1000.0, 9000.0] {
            assert!(settle(&mut flat, 0.5, f).abs() - 6.02 < 0.3, "its bands add back flat at {f} Hz");
        }
    }

    #[test]
    fn the_three_bands_move_their_crossovers_and_take_their_own_gains() {
        let gains = |c: &mut fx::Compressor| (c.style, c.ratio, c.below_ratio, c.low_db, c.high_db) = (CompressorStyle::ToTheMax, 1.0, 1.0, 6.0, -12.0);
        let mut c = compressor(gains);
        assert!((settle(&mut c, 0.25, 30.0) + 12.04 - 6.0).abs() < 0.6, "the low band lifted 6 dB");
        let high = settle(&mut c, 0.25, 9000.0);
        assert!((high + 12.04 + 12.0).abs() < 0.6, "the high band down 12 dB: {high}");
        assert!((settle(&mut c, 0.25, 1000.0) + 12.04).abs() < 0.6, "the middle as it was");
        let mut moved = compressor(|c| {
            gains(c);
            c.x_high = 10_000.0;
        });
        assert!((settle(&mut moved, 0.25, 5000.0) + 12.04).abs() < 1.0, "5 kHz is in the middle once the high crossover moves up");
        let mut gentle = compressor(|c| (c.style, c.range_db, c.below_ratio) = (CompressorStyle::ToTheMax, 24.0, 2.0));
        let quiet = settle(&mut gentle, 0.01, 1000.0);
        assert!((quiet + 30.0).abs() < 1.5, "20 dB under at 2:1 below comes up 10: {quiet}");
    }

    #[test]
    fn the_top_of_the_ratio_limits() {
        let mut c = compressor(|c| c.ratio = fx::LIMIT_RATIO);
        let out = settle(&mut c, 1.0, 1000.0);
        assert!((out + 20.0).abs() < 1.0, "held at the threshold: {out}");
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
        assert_eq!(compressor(|c| (c.character, c.oversampling) = (Character::Tube, fx::Oversampling::X4)).latency(), over.latency(), "coloured after, only the colour is oversampled");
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
        let up = fx::Gate { style: fx::GateStyle::Upward, range_db: -6.0, up_threshold_db: -30.0, up_ratio: 2.0, ..Default::default() };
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

    #[test]
    fn the_side_chain_level_moves_what_the_detector_hears() {
        assert!(settle(&mut compressor(|c| c.side.gain_db = -30.0), 1.0, 200.0).abs() < 0.5, "a quieter key leaves it under the threshold");
        let hot = settle(&mut compressor(|c| c.side.gain_db = 30.0), 0.01, 200.0);
        assert!((hot + 47.5).abs() < 1.5, "a hotter key pushes a quiet sound 10 dB over: {hot}");
    }

    #[test]
    fn the_pulse_runs_faster_with_its_offset_and_stays_up_for_its_length() {
        let run = |length: f32| {
            let mut c = compressor(|c| (c.side.trigger, c.side.pulse, c.side.pulse_offset, c.side.pulse_length) = (Trigger::Pulse, 1.0, 2.0, length));
            c.cue([], 120.0, 0.0, true);
            let mut buf = vec![0.1f32; 2 * 48_000];
            c.process(&mut buf);
            buf
        };
        let at = |b: &[f32], ms: f32| b[2 * (ms * 48.0) as usize];
        let short = run(0.3);
        assert!(at(&short, 240.0) > 0.08 && at(&short, 252.0) < 0.05, "twice as often: down again on the eighth");
        assert!(at(&run(0.9), 240.0) < 0.05, "a longer pulse holds it down longer");
    }

    #[test]
    fn listening_plays_what_it_takes_away() {
        let mut l = compressor(|c| c.listen = true);
        assert!(settle(&mut l, 0.01, 200.0) < -80.0, "nothing taken from a quiet sound");
        let taken = settle(&mut l, 1.0, 200.0);
        assert!((taken - to_db(1.0 - db(-15.0))).abs() < 1.0, "the part it turned down: {taken}");
    }

    #[test]
    fn a_fixed_lookahead_delay_keeps_the_latency_while_the_lookahead_moves() {
        let fixed = |ahead: f32| compressor(|c| (c.lookahead_ms, c.max_lookahead_ms) = (ahead, 5.0));
        for ahead in [0.0, 2.0, 20.0] {
            assert_eq!(fixed(ahead).latency(), 240);
        }
        let hit_at = |mut c: Compressor| {
            let mut hit = vec![0.0; 2 * 4800];
            hit[2 * 2000..].fill(1.0);
            c.process(&mut hit);
            hit[2 * 2240]
        };
        assert!(hit_at(fixed(5.0)) < 0.3, "it hears the hit coming");
        assert!(hit_at(fixed(0.0)) > 0.9, "with no lookahead it meets the hit as it plays");
    }

    #[test]
    fn the_wet_balance_tilts_the_compressed_signal_between_mid_and_side() {
        assert!(settle(&mut compressor(|c| c.wet_balance = 1.0), 1.0, 200.0) < -60.0, "a mono sound has no side");
        assert!((settle(&mut compressor(|c| c.wet_balance = -1.0), 1.0, 200.0) + 15.0).abs() < 1.5, "all mid keeps it");
    }

    #[test]
    fn oversampling_applies_the_gain_change_at_the_higher_rate() {
        let mut c = compressor(|c| c.oversampling = fx::Oversampling::X4);
        assert!(c.latency() > 0);
        assert!((settle(&mut c, 1.0, 200.0) + 15.0).abs() < 1.5);
    }

    #[test]
    fn the_character_drifts_a_little() {
        let mut tube = compressor(|c| (c.threshold_db, c.character, c.drive_db) = (0.0, Character::Tube, 18.0));
        let mut buf = sine(100.0, 0.8, 48_000 * 4);
        tube.process(&mut buf);
        let peaks: Vec<f32> = buf.chunks(2 * 4800).skip(1).map(peak).collect();
        let (lo, hi) = peaks.iter().fold((f32::MAX, 0.0f32), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        assert!(hi - lo > 1e-5, "it moves");
        assert!(to_db(hi) - to_db(lo) < 0.5, "but only a little: {lo} {hi}");
    }

    #[test]
    fn side_chain_bands_take_any_shape_slope_and_placement() {
        let band = |shape: fx::FilterShape, slope: u8, on: bool, placement: fx::Placement| {
            compressor(move |c| {
                let k = c.side.add().unwrap();
                c.side.eq[k] = fx::SideBand { used: true, on, shape, freq: 1000.0, gain_db: 0.0, q: 0.71, slope, placement };
            })
        };
        let cut = |slope, on, placement| settle(&mut band(fx::FilterShape::LowCut, slope, on, placement), 1.0, 500.0);
        let (gentle, steep) = (cut(12, true, fx::Placement::Stereo), cut(48, true, fx::Placement::Stereo));
        assert!(gentle < -3.0 && steep.abs() < 0.5, "a steeper cut keeps an octave down out: {gentle} {steep}");
        assert!(cut(48, false, fx::Placement::Stereo) < -12.0, "a bypassed band does nothing");
        assert!(cut(48, true, fx::Placement::Side) < -12.0, "a band on the side leaves a mono sound's mid to drive it");
        assert!(settle(&mut band(fx::FilterShape::AllPass, 12, true, fx::Placement::Stereo), 1.0, 500.0) < -12.0, "an all pass only turns the phase");
    }

    #[test]
    fn the_gate_works_on_mid_and_side_routes_its_detectors_and_adds_dry() {
        let gate = |f: &dyn Fn(&mut fx::Gate)| {
            let mut s = fx::Gate { threshold_db: -30.0, link: 0.0, ..Default::default() };
            f(&mut s);
            let mut g = Gate::new(RATE);
            g.configure(&s, RATE);
            g
        };
        let mut ms = gate(&|g| g.mid_side = true);
        assert!(side_after(db(-10.0), db(-60.0), &mut |b| ms.process(b)) < db(-70.0), "a quiet side shuts by itself");
        let mut lr = gate(&|_| {});
        assert!((side_after(db(-10.0), db(-60.0), &mut |b| lr.process(b)) - db(-60.0)).abs() < db(-66.0), "left and right are both loud");

        let left = |f: &dyn Fn(&mut fx::Gate)| {
            let mut g = gate(f);
            let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
                let s = (std::f32::consts::TAU * 200.0 * i as f32 / RATE).sin();
                [s, 0.001 * s]
            }).collect();
            g.process(&mut buf);
            buf[48_000..].iter().step_by(2).fold(0.0f32, |m, x| m.max(x.abs()))
        };
        assert!(left(&|_| {}) > 0.99, "the left opens on itself");
        assert!(left(&|g| g.source_left = 1.0) < 0.001, "hearing the quiet right, it shuts");

        let mut dry = gate(&|g| g.dry_db = -6.0);
        let mut quiet = sine(200.0, db(-60.0), 48_000);
        dry.process(&mut quiet);
        assert!((to_db(peak(&quiet[48_000..])) + 66.0).abs() < 0.5, "shut, only the dry is left");

        let mut up = gate(&|g| (g.style, g.up_threshold_db, g.up_ratio, g.range_db) = (fx::GateStyle::Upward, -30.0, 1.5, -24.0));
        let mut buf = sine(200.0, db(-20.0), 48_000);
        up.process(&mut buf);
        assert!((to_db(peak(&buf[48_000..])) + 15.0).abs() < 0.5, "10 dB over at 1.5:1 lifts 5 dB");
    }
}
