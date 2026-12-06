//! Biquad filters from the RBJ cookbook, and the EQ built from them.

use crate::eq_phase::FirEq;
use crate::spectral::Spectral;
use daw_core::fx::{Character, DynamicsMode, EQ_BANDS, Eq, EqBand, EqPhase, FilterShape, PanMode, Placement};
use std::f32::consts::{FRAC_1_SQRT_2, PI};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    LowPass,
    HighPass,
    Bell,
    LowShelf,
    HighShelf,
    Notch,
    BandPass,
    AllPass,
    LowPass1,
    HighPass1,
    AllPass1,
}

/// A stereo biquad in transposed direct form II.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    pub(crate) z: [[f32; 2]; 2],
    pub active: bool,
}

impl Default for Biquad {
    fn default() -> Self {
        Biquad { b: [1.0, 0.0, 0.0], a: [0.0, 0.0], z: [[0.0; 2]; 2], active: false }
    }
}

impl Biquad {
    pub fn set(&mut self, shape: Shape, freq: f32, q: f32, gain_db: f32, rate: f32) {
        let w = 2.0 * PI * (freq / rate).clamp(1e-5, 0.49);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q.max(0.01));
        let a = 10f32.powf(gain_db / 40.0);
        let k = (w / 2.0).tan();
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::Bell => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            Shape::Notch => (1.0, -2.0 * cos, 1.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::AllPass => (1.0 - alpha, -2.0 * cos, 1.0 + alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::LowPass1 => (k, k, 0.0, 1.0 + k, k - 1.0, 0.0),
            Shape::HighPass1 => (1.0, -1.0, 0.0, 1.0 + k, k - 1.0, 0.0),
            Shape::AllPass1 => (k - 1.0, k + 1.0, 0.0, 1.0 + k, k - 1.0, 0.0),
            Shape::LowShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) - (a - 1.0) * cos + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * cos), a * ((a + 1.0) - (a - 1.0) * cos - k), (a + 1.0) + (a - 1.0) * cos + k, -2.0 * ((a - 1.0) + (a + 1.0) * cos), (a + 1.0) + (a - 1.0) * cos - k)
            }
            Shape::HighShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) + (a - 1.0) * cos + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * cos), a * ((a + 1.0) + (a - 1.0) * cos - k), (a + 1.0) - (a - 1.0) * cos + k, 2.0 * ((a - 1.0) - (a + 1.0) * cos), (a + 1.0) - (a - 1.0) * cos - k)
            }
        };
        self.b = [b0 / a0, b1 / a0, b2 / a0];
        self.a = [a1 / a0, a2 / a0];
        self.active = true;
    }

    /// The bilinear transform of (b0 + b1 s + b2 s²) / (a0 + a1 s + a2 s²), s normalised to
    /// `freq`, where it is exact.
    pub fn set_analog(&mut self, num: [f32; 3], den: [f32; 3], freq: f32, rate: f32) {
        let k = (PI * freq.min(rate * 0.49) / rate).tan();
        let z = |c: [f32; 3]| [c[0] * k * k + c[1] * k + c[2], 2.0 * (c[0] * k * k - c[2]), c[0] * k * k - c[1] * k + c[2]];
        let (n, d) = (z(num), z(den));
        self.b = [n[0] / d[0], n[1] / d[0], n[2] / d[0]];
        self.a = [d[1] / d[0], d[2] / d[0]];
        self.active = true;
    }

    pub fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    /// The gain at `freq`, in dB.
    pub fn magnitude_db(&self, freq: f32, rate: f32) -> f32 {
        if !self.active {
            return 0.0;
        }
        let w = 2.0 * PI * freq / rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (self.b[0] + self.b[1] * c1 + self.b[2] * c2, -(self.b[1] * s1 + self.b[2] * s2));
        let (dr, di) = (1.0 + self.a[0] * c1 + self.a[1] * c2, -(self.a[0] * s1 + self.a[1] * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).max(1e-30).log10()
    }

    #[inline]
    pub fn tick(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        if !self.active {
            return;
        }
        for frame in buf.as_chunks_mut::<2>().0 {
            frame[0] = self.tick(0, frame[0]);
            frame[1] = self.tick(1, frame[1]);
        }
    }
}

const SECTIONS: usize = crate::analog::MOST;

/// The order of a brickwall cut at zero latency.
const BRICK_ORDER: usize = 16;

/// One EQ band as a cascade of up to eight sections.
#[derive(Clone, Copy, Default)]
pub(crate) struct BandFilter {
    sections: [Biquad; SECTIONS],
    count: usize,
    placement: Placement,
}

impl BandFilter {
    pub(crate) fn configure(&mut self, b: &EqBand, rate: f32) {
        self.configure_at(b, b.gain_db, rate);
    }

    /// Set the band up as `b` with its gain at `gain_db`, keeping the running state.
    fn configure_at(&mut self, b: &EqBand, gain_db: f32, rate: f32) {
        let b = &EqBand { gain_db, ..*b };
        let old = self.count;
        let s = &mut self.sections;
        let steep = b.slope_db() != 12.0;
        let brick = b.slope_db() >= daw_core::fx::BRICKWALL as f32;
        self.count = match b.shape {
            FilterShape::Bell | FilterShape::Notch | FilterShape::AllPass | FilterShape::BandPass if !b.plain_slope() => from_analog(s, b, rate),
            FilterShape::LowCut | FilterShape::HighCut if !b.plain_slope() && !brick => from_analog(s, b, rate),
            FilterShape::Bell => {
                s[0].set(Shape::Bell, b.freq, b.q_at(gain_db), b.gain_db, rate);
                1
            }
            FilterShape::LowShelf | FilterShape::HighShelf | FilterShape::TiltShelf if steep => from_analog(s, b, rate),
            FilterShape::FlatTilt => from_analog(s, b, rate),
            FilterShape::AllPass => single(s, Shape::AllPass, b, rate),
            FilterShape::LowShelf => single(s, Shape::LowShelf, b, rate),
            FilterShape::HighShelf => single(s, Shape::HighShelf, b, rate),
            FilterShape::Notch => single(s, Shape::Notch, b, rate),
            FilterShape::BandPass => single(s, Shape::BandPass, b, rate),
            FilterShape::TiltShelf => {
                let q = b.q.min(0.71);
                s[0].set(Shape::LowShelf, b.freq, q, -b.gain_db / 2.0, rate);
                s[1].set(Shape::HighShelf, b.freq, q, b.gain_db / 2.0, rate);
                2
            }
            FilterShape::LowCut => cut(s, Shape::HighPass, Shape::HighPass1, b, rate),
            FilterShape::HighCut => cut(s, Shape::LowPass, Shape::LowPass1, b, rate),
        };
        for section in &mut self.sections[old.min(self.count)..self.count] {
            section.reset();
        }
        self.placement = b.placement;
    }

    #[inline]
    fn run(&mut self, ch: usize, mut x: f32) -> f32 {
        for s in &mut self.sections[..self.count] {
            x = s.tick(ch, x);
        }
        x
    }

    pub(crate) fn process(&mut self, buf: &mut [f32]) {
        for f in buf.as_chunks_mut::<2>().0 {
            match self.placement {
                Placement::Stereo => {
                    f[0] = self.run(0, f[0]);
                    f[1] = self.run(1, f[1]);
                }
                Placement::Left => f[0] = self.run(0, f[0]),
                Placement::Right => f[1] = self.run(1, f[1]),
                Placement::Mid | Placement::Side => {
                    let (mut m, mut s) = (0.5 * (f[0] + f[1]), 0.5 * (f[0] - f[1]));
                    if self.placement == Placement::Mid {
                        m = self.run(0, m);
                    } else {
                        s = self.run(0, s);
                    }
                    f[0] = m + s;
                    f[1] = m - s;
                }
            }
        }
    }

    pub(crate) fn magnitude_db(&self, freq: f32, rate: f32) -> f32 {
        self.sections[..self.count].iter().map(|s| s.magnitude_db(freq, rate)).sum()
    }
}

fn single(s: &mut [Biquad; SECTIONS], shape: Shape, b: &EqBand, rate: f32) -> usize {
    s[0].set(shape, b.freq, b.q, b.gain_db, rate);
    1
}

/// The analogue design brought over section by section, each exact at its own frequency.
fn from_analog(s: &mut [Biquad; SECTIONS], b: &EqBand, rate: f32) -> usize {
    let (sections, n) = crate::analog::sections_to(b, b.gain_db, rate * 0.45);
    let n = n.min(SECTIONS);
    for (d, a) in s.iter_mut().zip(&sections[..n]) {
        d.set_analog(a.num, a.den, a.freq, rate);
    }
    n
}

/// A Butterworth cut of `slope / 6` orders. Q above 0.71 adds resonance at the corner.
fn cut(s: &mut [Biquad; SECTIONS], two: Shape, one: Shape, b: &EqBand, rate: f32) -> usize {
    let order = if b.slope == daw_core::fx::BRICKWALL { BRICK_ORDER } else { (b.slope as usize / 6).clamp(1, BRICK_ORDER) };
    let pairs = order / 2;
    let mut n = 0;
    if order % 2 == 1 {
        s[0].set(one, b.freq, 1.0, 0.0, rate);
        n = 1;
    }
    for k in 0..pairs {
        let mut q = 1.0 / (2.0 * (PI * (2 * k + 1) as f32 / (2 * order) as f32).cos());
        if k + 1 == pairs {
            q *= b.q / FRAC_1_SQRT_2;
        }
        s[n].set(two, b.freq, q, 0.0, rate);
        n += 1;
    }
    n
}

/// The response of one band in dB at each of `freqs`, ignoring its placement: the digital
/// filter's at zero latency, the analogue one's otherwise.
pub fn band_response(b: &EqBand, phase: EqPhase, rate: f32, freqs: &[f32]) -> Vec<f32> {
    if phase != EqPhase::ZeroLatency {
        return freqs.iter().map(|&f| 20.0 * crate::analog::response(b, b.gain_db, f).norm().max(1e-9).log10()).collect();
    }
    let mut f = BandFilter::default();
    f.configure(b, rate);
    // Nothing passes above Nyquist, where a digital filter's response would mirror back.
    freqs.iter().map(|&x| f.magnitude_db(x.min(rate * 0.5), rate)).collect()
}

/// The EQ's summed response in dB at each of `freqs`, for the bands `placed` picks.
pub fn eq_response(e: &Eq, rate: f32, freqs: &[f32], placed: impl Fn(Placement) -> bool) -> Vec<f32> {
    let e = &e.scaled();
    let mut sum = vec![e.output_db; freqs.len()];
    for b in e.bands.iter().filter(|b| b.active() && placed(b.placement)) {
        for (s, g) in sum.iter_mut().zip(band_response(b, e.phase, rate, freqs)) {
            *s += g;
        }
    }
    sum
}

/// What a dynamic band listens to and how its gain moves.
#[derive(Clone, Copy, Default)]
struct Dynamic {
    on: bool,
    keyed: bool,
    listen: Biquad,
    curve: crate::detect::Curve,
    env: crate::detect::Ballistics,
    /// The gain change last set on the filter, to retune only when it moves.
    set: f32,
    settings: EqBand,
    /// The long term level it hears in dB, when its threshold follows it.
    auto: Option<f32>,
}

/// Attack and release in ms that follow a band's frequency: a few of its cycles to catch it,
/// many more to let go.
pub(crate) fn auto_times(freq: f32) -> (f32, f32) {
    let cycle = 1000.0 / freq.max(10.0);
    ((3.0 * cycle).clamp(0.5, 40.0), (60.0 * cycle).clamp(40.0, 600.0))
}

/// The filter a dynamic band listens through.
fn listen_filter(b: &EqBand, rate: f32) -> Biquad {
    let (shape, freq, q) = match b.shape {
        _ if b.free => (Shape::BandPass, b.trigger_freq, b.trigger_q.max(0.1)),
        FilterShape::LowShelf => (Shape::LowPass, b.freq, FRAC_1_SQRT_2),
        FilterShape::HighShelf => (Shape::HighPass, b.freq, FRAC_1_SQRT_2),
        _ => (Shape::BandPass, b.freq, b.q.max(0.3)),
    };
    let mut f = Biquad::default();
    f.set(shape, freq, q, 0.0, rate);
    f
}

/// Where an automatic threshold sits on its own: the default threshold, which a band's set
/// threshold is counted from.
pub(crate) const AUTO_FROM: f32 = -30.0;

/// The threshold a band with an automatic threshold uses, for the long term level `level` it
/// hears: a peak 3 dB over an even level is where it starts at the default.
#[inline]
pub(crate) fn auto_threshold(threshold: f32, level: f32) -> f32 {
    level + 3.0 + (threshold - AUTO_FROM)
}

/// Fold a block's level into a long term one, `keep` of the old staying, ignoring silence.
#[inline]
pub(crate) fn follow_level(long: &mut f32, now: f32, keep: f32) {
    if now > -70.0 {
        *long = keep * *long + (1.0 - keep) * now;
    }
}

/// What the soloed band lets through: its own region of the spectrum.
fn solo_filter(b: &EqBand, rate: f32) -> Biquad {
    let mut f = Biquad::default();
    match b.shape {
        FilterShape::LowShelf | FilterShape::LowCut => f.set(Shape::LowPass, b.freq, FRAC_1_SQRT_2, 0.0, rate),
        FilterShape::HighShelf | FilterShape::HighCut => f.set(Shape::HighPass, b.freq, FRAC_1_SQRT_2, 0.0, rate),
        _ => f.set(Shape::BandPass, b.freq, b.q.max(0.3), 0.0, rate),
    }
    f
}

/// Frames worked through at a time, so dynamic bands retune their filters this often.
const CHUNK: usize = 16;

pub struct EqFx {
    bands: [BandFilter; EQ_BANDS],
    active: [bool; EQ_BANDS],
    dynamic: [Dynamic; EQ_BANDS],
    any_dynamic: bool,
    solo: Option<Biquad>,
    /// Each side's output gain, with polarity and balance.
    output: [f32; 2],
    rate: f32,
    /// The natural or linear phase path, in place of the filters.
    fir: Option<Box<FirEq>>,
    spectral: Option<Box<Spectral>>,
    character: Character,
    /// The dynamic band being auditioned: what its detector hears, played instead.
    audition: Option<(bool, Biquad)>,
    solo_gain: f32,
    /// The output balance works on the mid and side.
    mid_side: bool,
}

impl Default for EqFx {
    fn default() -> Self {
        EqFx {
            bands: [BandFilter::default(); EQ_BANDS],
            active: [false; EQ_BANDS],
            dynamic: [Dynamic::default(); EQ_BANDS],
            any_dynamic: false,
            solo: None,
            output: [1.0; 2],
            rate: 48_000.0,
            fir: None,
            spectral: None,
            character: Character::Clean,
            audition: None,
            solo_gain: 1.0,
            mid_side: false,
        }
    }
}

/// Saturate what the EQ changed, `wet` against the input `dry`, so lifts pick up harmonics.
#[inline]
fn color(character: Character, wet: &mut [f32; 2], dry: [f32; 2]) {
    use crate::dynamics::tanh;
    const BIAS: f32 = 0.3;
    for (w, d) in wet.iter_mut().zip(dry) {
        let change = *w - d;
        *w = d + match character {
            Character::Clean => change,
            Character::Subtle => tanh(1.5 * change) / 1.5,
            Character::Warm => {
                let t = tanh(BIAS);
                (tanh(2.0 * change + BIAS) - t) / (2.0 * (1.0 - t * t))
            }
        };
    }
}

/// The output change in dB that makes up for the bands' average lift or cut, over a spread of
/// frequencies weighted to the middle of the range.
fn auto_gain(bands: &[BandFilter; EQ_BANDS], active: &[bool; EQ_BANDS], rate: f32) -> f32 {
    const POINTS: usize = 32;
    let mut sum = 0.0;
    let mut weight = 0.0;
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let f = 40.0 * 400f32.powf(t);
        let w = 1.0 - (2.0 * t - 1.0).powi(2) * 0.6;
        let g: f32 = bands.iter().zip(active).filter(|(_, on)| **on).map(|(b, _)| b.magnitude_db(f, rate)).sum();
        sum += g.clamp(-30.0, 30.0) * w;
        weight += w;
    }
    -sum / weight * 0.5
}

impl EqFx {
    /// An EQ built for `e`'s phase mode, which it keeps: another mode needs another EQ.
    pub fn new(e: &Eq, rate: f32) -> EqFx {
        let mut fx = EqFx { fir: (e.phase != EqPhase::ZeroLatency).then(|| Box::new(FirEq::new(&e.scaled(), rate))), spectral: e.spectral().then(|| Box::new(Spectral::with(rate, e.resolution))), ..EqFx::default() };
        fx.configure(e, rate);
        fx
    }

    pub fn latency(&self) -> usize {
        self.fir.as_ref().map_or(0, |f| f.latency()) + self.spectral.as_ref().map_or(0, |s| s.latency())
    }

    /// Runs on the audio thread when only settings change, so it works without allocating.
    pub fn configure(&mut self, e: &Eq, rate: f32) {
        let e = &e.scaled();
        self.rate = rate;
        self.any_dynamic = false;
        for (k, b) in e.bands.iter().enumerate() {
            let on = b.active();
            if on {
                if !self.active[k] {
                    self.bands[k].count = 0;
                }
                self.bands[k].configure(b, rate);
            }
            self.active[k] = on;
            let d = &mut self.dynamic[k];
            d.on = on && b.is_dynamic() && !b.is_spectral();
            if d.on {
                self.any_dynamic = true;
                d.keyed = b.keyed;
                let z = d.listen.z;
                d.listen = listen_filter(b, rate);
                d.listen.z = z;
                d.auto = if b.auto_threshold { Some(d.auto.unwrap_or(AUTO_FROM - 3.0)) } else { None };
                let mode = if b.range_db < 0.0 { DynamicsMode::Compress } else { DynamicsMode::Expand };
                d.curve = crate::detect::Curve { threshold: b.threshold_db, ratio: 2.0, knee: 6.0, range: b.range_db, mode };
                let (attack, release) = if b.auto_timing { auto_times(b.freq) } else { (b.attack_ms, b.release_ms) };
                d.env.set(attack, release, 0.0, rate);
                d.settings = *b;
                d.set = 0.0;
                if d.env.env != 0.0 {
                    self.bands[k].configure_at(b, b.gain_db + d.env.env, rate);
                    d.set = d.env.env;
                }
            } else {
                d.env.reset();
            }
        }
        self.solo = e.soloed().map(|i| {
            let mut f = solo_filter(&e.bands[i], rate);
            if let Some(old) = self.solo {
                f.z = old.z;
            }
            f
        });
        self.audition = e.auditioned().map(|i| {
            let mut f = listen_filter(&e.bands[i], rate);
            if let Some((_, old)) = self.audition {
                f.z = old.z;
            }
            (e.bands[i].keyed, f)
        });
        self.solo_gain = crate::db(e.solo_db);
        let auto = if e.auto_gain { auto_gain(&self.bands, &self.active, rate) } else { 0.0 };
        let out = crate::db(e.output_db + auto) * if e.invert { -1.0 } else { 1.0 };
        let pan = e.pan.clamp(-1.0, 1.0);
        self.output = [out * (1.0 - pan).min(1.0), out * (1.0 + pan).min(1.0)];
        self.mid_side = e.pan_mode == PanMode::MidSide && pan != 0.0;
        self.character = e.character;
        let moving = std::array::from_fn(|k| self.dynamic[k].on);
        let envs = self.envs();
        if let Some(fir) = self.fir.as_mut() {
            fir.configure(e, &moving, &envs);
        }
        if let Some(s) = self.spectral.as_mut() {
            s.configure(e, rate);
        }
    }

    fn envs(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| if self.dynamic[i].on { self.dynamic[i].env.env } else { 0.0 })
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Run the EQ, with dynamic bands that ask for it listening to `key`.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        if let Some((keyed, filter)) = self.audition.as_mut() {
            let heard = key.filter(|_| *keyed);
            for (i, f) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let x = heard.map_or(*f, |k| [k[2 * i], k[2 * i + 1]]);
                *f = [filter.tick(0, x[0]), filter.tick(1, x[1])];
            }
            return;
        }
        if let Some(solo) = self.solo.as_mut().filter(|_| self.fir.is_none()) {
            let g = self.solo_gain;
            for f in buf.as_chunks_mut::<2>().0 {
                *f = [g * solo.tick(0, f[0]), g * solo.tick(1, f[1])];
            }
            return;
        }
        let rate = self.rate;
        for (c, chunk) in buf.chunks_mut(2 * CHUNK).enumerate() {
            if self.any_dynamic {
                let keys = key.map(|k| &k[c * 2 * CHUNK..(c * 2 * CHUNK + chunk.len()).min(k.len())]);
                for (k, d) in self.dynamic.iter_mut().enumerate().filter(|(_, d)| d.on) {
                    let heard = match keys {
                        Some(kb) if d.keyed => kb,
                        _ => &*chunk,
                    };
                    let mut loudest = 0.0f32;
                    let mut power = 0.0f32;
                    for f in heard.as_chunks::<2>().0 {
                        let v = [d.listen.tick(0, f[0]), d.listen.tick(1, f[1])];
                        loudest = loudest.max(v[0].abs()).max(v[1].abs());
                        power += 0.5 * (v[0] * v[0] + v[1] * v[1]);
                    }
                    let frames = chunk.len() / 2;
                    if let Some(level) = d.auto.as_mut() {
                        let now = 10.0 * (power / frames.max(1) as f32).max(1e-12).log10();
                        follow_level(level, now, crate::coeff(1000.0, rate / frames.max(1) as f32));
                        d.curve.threshold = auto_threshold(d.settings.threshold_db, *level);
                    }
                    let target = d.curve.gain(crate::detect::to_db(loudest));
                    let mut env = d.env.env;
                    for _ in 0..frames {
                        env = d.env.follow(target);
                    }
                    if let Some(fir) = self.fir.as_mut() {
                        fir.moved(k, env);
                    } else if (env - d.set).abs() > 0.05 {
                        self.bands[k].configure_at(&d.settings, d.settings.gain_db + env, rate);
                        d.set = env;
                    }
                }
            }
            let character = self.character;
            if self.fir.is_some() {
                let envs = self.envs();
                if let Some(fir) = self.fir.as_mut() {
                    fir.process(chunk, &envs, |wet, dry| color(character, wet, dry));
                }
                continue;
            }
            let mut dry = [0.0f32; 2 * CHUNK];
            if character != Character::Clean {
                dry[..chunk.len()].copy_from_slice(chunk);
            }
            for (band, _) in self.bands.iter_mut().zip(self.active).filter(|(_, on)| *on) {
                band.process(chunk);
            }
            if character != Character::Clean {
                for (wet, d) in chunk.as_chunks_mut::<2>().0.iter_mut().zip(dry.as_chunks::<2>().0) {
                    color(character, wet, *d);
                }
            }
        }
        if let Some(s) = self.spectral.as_mut() {
            s.process(buf, key);
        }
        if self.mid_side {
            for f in buf.as_chunks_mut::<2>().0 {
                let (m, s) = (0.5 * (f[0] + f[1]) * self.output[0], 0.5 * (f[0] - f[1]) * self.output[1]);
                *f = [m + s, m - s];
            }
        } else if self.output != [1.0; 2] {
            for f in buf.as_chunks_mut::<2>().0 {
                f[0] *= self.output[0];
                f[1] *= self.output[1];
            }
        }
    }

    /// Each dynamic band's gain change in dB as it is now.
    pub fn changes(&self) -> [f32; EQ_BANDS] {
        let envs = self.envs();
        std::array::from_fn(|i| self.spectral.as_ref().and_then(|s| s.reading(i)).unwrap_or(envs[i]))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_zero_latency_boost_draws_no_mirror_above_nyquist() {
        let b = EqBand { used: true, on: true, shape: FilterShape::Bell, freq: 20_000.0, gain_db: 12.0, q: 1.0, ..Default::default() };
        let freqs = [24_000.0, 26_000.0, 28_000.0, 30_000.0];
        let r = band_response(&b, EqPhase::ZeroLatency, 48_000.0, &freqs);
        assert!(r.iter().all(|g| (g - r[0]).abs() < 1e-3), "flat from Nyquist up, no second bump: {r:?}");
    }

    use super::*;
    use crate::test::*;

    fn through(e: &Eq, freq: f32) -> [f32; 2] {
        let mut fx = EqFx::new(e, RATE);
        let mut buf: Vec<f32> = (0..48_000).flat_map(|i| {
            let s = 0.25 * (std::f32::consts::TAU * freq * i as f32 / RATE).sin();
            [s, s * 0.5]
        }).collect();
        fx.process(&mut buf);
        let tail = &buf[48_000..];
        let side = |c: usize| tail.iter().skip(c).step_by(2).copied().collect::<Vec<_>>();
        [to_db(rms(&side(0)) / (0.25 * FRAC_1_SQRT_2)), to_db(rms(&side(1)) / (0.125 * FRAC_1_SQRT_2))]
    }

    fn band(shape: FilterShape, freq: f32, gain_db: f32) -> EqBand {
        EqBand { used: true, shape, freq, gain_db, q: shape.natural_q(), ..EqBand::default() }
    }

    fn settle(e: &Eq, tones: &[(f32, f32)], seconds: usize) -> f32 {
        let mut fx = EqFx::new(e, RATE);
        let n = 48_000 * seconds;
        let mut buf: Vec<f32> = (0..2 * n).map(|i| tones.iter().map(|(f, a)| a * (std::f32::consts::TAU * f * (i / 2) as f32 / RATE).sin()).sum()).collect();
        let input = buf.clone();
        fx.process(&mut buf);
        let at = |x: &[f32]| {
            let f = tones[0].0;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, s) in x[2 * (n - 24_000)..].iter().step_by(2).enumerate() {
                let t = std::f32::consts::TAU * f * i as f32 / RATE;
                re += s * t.cos();
                im += s * t.sin();
            }
            (re * re + im * im).sqrt()
        };
        crate::detect::to_db(at(&buf) / at(&input))
    }

    #[test]
    fn gain_scale_invert_pan_and_split() {
        let mut e = Eq::default();
        e.add(band(FilterShape::Bell, 1000.0, 6.0));
        let twice = through(&Eq { gain_scale: 2.0, ..e }, 1000.0)[0];
        assert!((twice - 12.0).abs() < 0.2, "twice as far: {twice} from {}", through(&e, 1000.0)[0]);
        assert!(through(&Eq { gain_scale: 0.0, ..e }, 1000.0)[0].abs() < 0.1, "flat");
        let mut fx = EqFx::new(&Eq { invert: true, pan: 1.0, ..Eq::default() }, RATE);
        let mut buf = vec![0.5f32, 0.5];
        fx.process(&mut buf);
        assert_eq!(buf, [0.0, -0.5], "turned over and all to the right");
        let mut split = e;
        let j = split.split(0, daw_core::fx::SplitInto::MidSide).unwrap();
        assert_eq!((split.bands[0].placement, split.bands[j].placement), (Placement::Mid, Placement::Side));
        assert_eq!(split.bands[j].gain_db, 6.0);
    }

    #[test]
    fn free_triggers_and_automatic_thresholds() {
        let dynamic = EqBand { dynamic: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, ..band(FilterShape::Bell, 200.0, 0.0) };
        let mut free = Eq::default();
        free.add(EqBand { free: true, trigger_freq: 5000.0, trigger_q: 2.0, ..dynamic });
        assert!(settle(&free, &[(200.0, 0.5)], 1).abs() < 0.5, "it hears nothing where it listens");
        assert!(settle(&free, &[(200.0, 0.5), (5000.0, 0.5)], 1) < -6.0, "highs where it listens move the band");

        let mut set = Eq::default();
        set.add(dynamic);
        let mut auto = Eq::default();
        auto.add(EqBand { auto_threshold: true, ..dynamic });
        assert!(settle(&set, &[(200.0, 0.3)], 4) < -6.0, "a set threshold catches a steady loud tone");
        assert!(settle(&auto, &[(200.0, 0.3)], 4) > -3.0, "an automatic one rises to meet it");
    }

    #[test]
    fn bells_shelves_and_tilts_shape_the_response() {
        let mut e = Eq::default();
        assert!(through(&e, 1000.0)[0].abs() < 0.05, "flat with no bands");
        e.add(band(FilterShape::Bell, 1000.0, 12.0));
        assert!((through(&e, 1000.0)[0] - 12.0).abs() < 0.3);
        assert!(through(&e, 8000.0)[0] < 1.0);
        e.add(band(FilterShape::HighShelf, 8000.0, -6.0));
        assert!((through(&e, 18_000.0)[0] + 6.0).abs() < 1.0);
        let drawn = eq_response(&e, RATE, &[1000.0, 18_000.0], |_| true);
        assert!((drawn[0] - through(&e, 1000.0)[0]).abs() < 0.3 && (drawn[1] - through(&e, 18_000.0)[0]).abs() < 0.5);
        let mut t = Eq::default();
        t.add(band(FilterShape::TiltShelf, 1000.0, 12.0));
        let [low, high] = [through(&t, 40.0)[0], through(&t, 16_000.0)[0]];
        assert!(low < -4.0 && high > 4.0, "{low} {high}");
    }

    #[test]
    fn cut_slopes_get_steeper() {
        let at = |slope: u8| {
            let mut e = Eq::default();
            e.add(EqBand { slope, ..band(FilterShape::LowCut, 400.0, 0.0) });
            through(&e, 100.0)[0]
        };
        let (gentle, steep) = (at(6), at(48));
        assert!((gentle + 12.3).abs() < 1.0, "6 dB per octave, two octaves down: {gentle}");
        assert!((steep + 96.0).abs() < 4.0, "48 dB per octave: {steep}");
        assert!(at(18) < at(12) && at(12) < gentle);
        let mut e = Eq::default();
        e.add(band(FilterShape::HighCut, 2000.0, 0.0));
        assert!(through(&e, 16_000.0)[0] < -30.0);
        let mut n = Eq::default();
        n.add(EqBand { q: 4.0, ..band(FilterShape::Notch, 1000.0, 0.0) });
        assert!(through(&n, 1000.0)[0] < -30.0 && through(&n, 4000.0)[0].abs() < 0.5);
    }

    #[test]
    fn a_dynamic_band_moves_with_the_level_and_solo_plays_only_the_band() {
        let mut e = Eq::default();
        e.add(EqBand { dynamic: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, ..band(FilterShape::Bell, 1000.0, 0.0) });
        let loud = through(&e, 1000.0)[0];
        assert!(loud < -8.0, "a loud tone at the band turns it down: {loud}");
        let quiet = {
            let mut fx = EqFx::default();
            fx.configure(&e, RATE);
            let mut buf: Vec<f32> = sine(1000.0, 0.001, 48_000);
            fx.process(&mut buf);
            to_db(rms(&buf[48_000..]) / (0.001 * FRAC_1_SQRT_2))
        };
        assert!(quiet.abs() < 0.3, "under the threshold it stays flat: {quiet}");
        assert!(through(&e, 8000.0)[0].abs() < 1.0, "away from the band nothing moves");
        let mut s = Eq::default();
        s.add(EqBand { solo: true, q: 4.0, ..band(FilterShape::Bell, 1000.0, 6.0) });
        assert!(through(&s, 1000.0)[0].abs() < 0.5 && through(&s, 100.0)[0] < -20.0);
    }

    #[test]
    fn auto_gain_makes_up_for_a_broad_lift() {
        let mut e = Eq::default();
        e.add(band(FilterShape::Bell, 1000.0, 9.0));
        e.bands[0].q = 0.3;
        let plain = through(&e, 1000.0)[0];
        e.auto_gain = true;
        let made_up = through(&e, 1000.0)[0];
        assert!(made_up < plain - 1.0, "{plain} {made_up}");
    }

    #[test]
    fn natural_and_linear_phase_keep_the_shape_and_delay_by_their_latency() {
        for phase in [EqPhase::Natural, EqPhase::Linear] {
            let mut e = Eq { phase, resolution: daw_core::fx::Resolution::High, ..Eq::default() };
            e.add(band(FilterShape::Bell, 1000.0, 12.0));
            e.add(EqBand { slope: 24, ..band(FilterShape::LowCut, 80.0, 0.0) });
            for f in [40.0, 300.0, 1000.0, 5000.0] {
                let want = eq_response(&e, RATE, &[f], |_| true)[0];
                let got = through(&e, f)[0];
                assert!((got - want).abs() < 0.3, "{phase:?} at {f} Hz: {got} vs {want}");
            }
            let high = {
                let mut e = Eq { phase, ..Eq::default() };
                e.add(band(FilterShape::Bell, 16_000.0, 12.0));
                e
            };
            let want = 20.0 * crate::analog::response(&high.bands[0], 12.0, 20_000.0).norm().log10();
            assert!((through(&high, 20_000.0)[0] - want).abs() < 0.5, "{phase:?}: no cramping near the top");
        }
        let mut e = Eq { phase: EqPhase::Linear, ..Eq::default() };
        e.add(band(FilterShape::Bell, 1000.0, 9.0));
        let mut fx = EqFx::new(&e, RATE);
        let lat = fx.latency();
        assert_eq!(lat, crate::fir::BLOCK + 2048);
        let mut buf = vec![0.0f32; 2 * 8192];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        let at = |i: usize| buf[2 * i];
        for n in [1, 5, 40, 300] {
            assert!((at(lat - n) - at(lat + n)).abs() < 1e-3, "linear phase rings evenly either side: {n} {} {}", at(lat - n), at(lat + n));
        }
        assert!(at(lat) > 0.5);
    }

    #[test]
    fn every_mode_places_solos_and_moves_dynamic_bands() {
        for phase in [EqPhase::Natural, EqPhase::Linear] {
            let mut side = Eq { phase, ..Eq::default() };
            side.add(EqBand { placement: Placement::Side, ..band(FilterShape::Bell, 1000.0, -60.0) });
            let [l, _] = through(&side, 1000.0);
            assert!((l - 20.0 * 0.75f32.log10()).abs() < 0.5, "{phase:?}: {l}");
            let mut right = Eq { phase, ..Eq::default() };
            right.add(EqBand { placement: Placement::Right, ..band(FilterShape::Bell, 1000.0, -12.0) });
            let [l, r] = through(&right, 1000.0);
            assert!(l.abs() < 0.1 && (r + 12.0).abs() < 0.3, "{phase:?}: {l} {r}");
            let mut dynamic = Eq { phase, ..Eq::default() };
            dynamic.add(EqBand { dynamic: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, ..band(FilterShape::Bell, 1000.0, 0.0) });
            assert!(through(&dynamic, 1000.0)[0] < -8.0, "{phase:?}");
            let mut solo = Eq { phase, ..Eq::default() };
            solo.add(EqBand { solo: true, q: 4.0, ..band(FilterShape::Bell, 1000.0, 6.0) });
            assert!(through(&solo, 1000.0)[0].abs() < 0.5 && through(&solo, 100.0)[0] < -20.0, "{phase:?}");
        }
    }

    #[test]
    fn a_spectral_band_delays_by_its_window_and_reports_its_change() {
        for phase in [EqPhase::ZeroLatency, EqPhase::Linear] {
            let mut e = Eq { phase, ..Eq::default() };
            e.add(EqBand { dynamic: true, spectral: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 1.0, ..band(FilterShape::Bell, 1000.0, 0.0) });
            let mut fx = EqFx::new(&e, RATE);
            let fir = if phase == EqPhase::Linear { crate::fir::BLOCK + 2048 } else { 0 };
            assert_eq!(fx.latency(), fir + 2048);
            let mut buf = sine(1000.0, 0.5, 48_000);
            fx.process(&mut buf);
            assert!(to_db(rms(&buf[48_000..]) / (0.5 * FRAC_1_SQRT_2)) < -8.0, "{phase:?}");
            assert!(fx.changes()[0] < -8.0, "{phase:?}: {}", fx.changes()[0]);
        }
    }

    #[test]
    fn character_adds_harmonics_where_the_bands_lift() {
        let harmonic = |character: Character| {
            let mut e = Eq { character, ..Eq::default() };
            e.add(band(FilterShape::Bell, 500.0, 12.0));
            let mut fx = EqFx::new(&e, RATE);
            let mut buf = sine(500.0, 0.5, 48_000);
            fx.process(&mut buf);
            let tail = &buf[48_000..];
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, s) in tail.iter().step_by(2).enumerate() {
                let t = std::f32::consts::TAU * 1500.0 * i as f32 / RATE;
                re += s * t.cos();
                im += s * t.sin();
            }
            to_db(2.0 * (re * re + im * im).sqrt() / (tail.len() / 2) as f32)
        };
        let (clean, subtle, warm) = (harmonic(Character::Clean), harmonic(Character::Subtle), harmonic(Character::Warm));
        assert!(clean < -90.0 && subtle > -50.0 && warm > -50.0, "{clean} {subtle} {warm}");
    }

    #[test]
    fn fractional_and_zero_slopes_tilt_a_cut_by_just_that_much() {
        let cut = |db: f32| {
            let mut b = band(FilterShape::LowCut, 2000.0, 0.0);
            b.set_slope(db);
            b
        };
        let at = |b: &EqBand, f: f32| band_response(b, EqPhase::ZeroLatency, RATE, &[f])[0];
        let analog = |b: &EqBand, f: f32| 20.0 * crate::analog::response(b, 0.0, f).norm().log10();
        let flat = cut(0.0);
        assert!(at(&flat, 100.0).abs() < 0.01 && at(&flat, 2000.0).abs() < 0.01, "0 dB per octave leaves it flat");
        let half = cut(3.5);
        assert_eq!((half.slope, half.slope_frac), (3, 0.5));
        let fall = at(&half, 2000.0 / 4.0) - at(&half, 2000.0 / 16.0);
        assert!((fall - 7.0).abs() < 1.5, "3.5 dB per octave over two octaves: {fall}");
        let steeper = cut(9.5);
        let fall = at(&steeper, 2000.0 / 4.0) - at(&steeper, 2000.0 / 16.0);
        assert!((fall - 19.0).abs() < 2.0, "9.5 dB per octave: {fall}");
        for f in [60.0, 300.0, 1500.0] {
            assert!((at(&steeper, f) - analog(&steeper, f)).abs() < 0.3, "the digital cut follows the analogue one at {f} Hz");
        }
    }

    #[test]
    fn steeper_bells_notches_band_passes_and_all_passes_keep_their_middle() {
        let shaped = |shape: FilterShape, slope: u8, gain: f32| EqBand { slope, q: 2.0, ..band(shape, 1000.0, gain) };
        let at = |b: &EqBand, f: f32| band_response(b, EqPhase::ZeroLatency, RATE, &[f])[0];
        let (gentle, steep) = (shaped(FilterShape::Bell, 12, 12.0), shaped(FilterShape::Bell, 48, 12.0));
        assert!((at(&steep, 1000.0) - 12.0).abs() < 0.2, "the same peak: {}", at(&steep, 1000.0));
        assert!(at(&steep, 2000.0) < at(&gentle, 2000.0) * 0.6, "falling away faster: {} {}", at(&steep, 2000.0), at(&gentle, 2000.0));
        assert!(at(&steep, 1100.0) > at(&gentle, 1100.0), "with a flatter top");
        let notch = shaped(FilterShape::Notch, 36, 0.0);
        assert!(at(&notch, 1000.0) < -40.0 && at(&notch, 4000.0).abs() < 0.5, "{} {}", at(&notch, 1000.0), at(&notch, 4000.0));
        let (pass, steep_pass) = (shaped(FilterShape::BandPass, 12, 0.0), shaped(FilterShape::BandPass, 48, 0.0));
        assert!(at(&steep_pass, 1000.0).abs() < 0.5, "the middle passes: {}", at(&steep_pass, 1000.0));
        assert!(at(&steep_pass, 8000.0) < at(&pass, 8000.0) - 12.0);
        let all = shaped(FilterShape::AllPass, 24, 0.0);
        for f in [100.0, 1000.0, 9000.0] {
            assert!(at(&all, f).abs() < 0.05, "an all pass of any order keeps the level at {f} Hz");
        }
        let turns = crate::analog::response(&all, 0.0, 1000.0).arg().abs();
        assert!(turns < 0.05, "two half turns at its frequency come back round: {turns}");
    }

    #[test]
    fn audition_solo_level_and_mid_side_balance() {
        let mut e = Eq::default();
        e.add(EqBand { dynamic: true, audition: true, threshold_db: 0.0, ..band(FilterShape::Bell, 4000.0, 0.0) });
        assert!(through(&e, 200.0)[0] < -20.0 && through(&e, 4000.0)[0].abs() < 0.5, "auditioning plays only what the band hears");
        let mut s = Eq { solo_db: -6.0, ..Eq::default() };
        s.add(EqBand { solo: true, q: 4.0, ..band(FilterShape::Bell, 1000.0, 6.0) });
        assert!((through(&s, 1000.0)[0] + 6.0).abs() < 0.5, "the solo plays at its level");
        let mut fx = EqFx::new(&Eq { pan: 1.0, pan_mode: PanMode::MidSide, ..Eq::default() }, RATE);
        let mut buf = vec![0.5f32, 0.5, 0.5, -0.5];
        fx.process(&mut buf);
        assert_eq!(buf, [0.0, 0.0, 0.5, -0.5], "balanced all to the side, the mid goes");
    }

    #[test]
    fn auto_timing_follows_the_band() {
        let (low, high) = (auto_times(60.0), auto_times(6000.0));
        assert!(low.0 > high.0 && low.1 > high.1, "lows take longer: {low:?} {high:?}");
        let mut e = Eq::default();
        e.add(EqBand { dynamic: true, auto_timing: true, threshold_db: -30.0, range_db: -12.0, attack_ms: 500.0, ..band(FilterShape::Bell, 1000.0, 0.0) });
        assert!(through(&e, 1000.0)[0] < -8.0, "its own slow attack is set aside");
    }

    #[test]
    fn placement_picks_the_channel_or_the_mid_or_side() {
        let mut e = Eq::default();
        e.add(EqBand { placement: Placement::Right, ..band(FilterShape::Bell, 1000.0, -12.0) });
        let [l, r] = through(&e, 1000.0);
        assert!(l.abs() < 0.05 && (r + 12.0).abs() < 0.3, "{l} {r}");
        let mut side = Eq::default();
        side.add(EqBand { placement: Placement::Side, ..band(FilterShape::Bell, 1000.0, -60.0) });
        let [l, r] = through(&side, 1000.0);
        assert!((l - r).abs() > 2.0, "with the side gone, both channels carry only the mid");
        let mid = 20.0 * (0.75f32 / 1.0).log10();
        assert!((l - mid).abs() < 0.5, "{l} vs {mid}");
    }
}
