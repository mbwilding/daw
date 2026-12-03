//! Biquad filters from the RBJ cookbook, and the EQ built from them.

use daw_core::fx::{DynamicsMode, EQ_BANDS, Eq, EqBand, FilterShape, Placement};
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

const SECTIONS: usize = 8;

/// One EQ band as a cascade of up to eight sections.
#[derive(Clone, Copy, Default)]
struct BandFilter {
    sections: [Biquad; SECTIONS],
    count: usize,
    placement: Placement,
}

impl BandFilter {
    fn configure(&mut self, b: &EqBand, rate: f32) {
        self.configure_at(b, b.gain_db, rate);
    }

    /// Set the band up as `b` with its gain at `gain_db`, keeping the running state.
    fn configure_at(&mut self, b: &EqBand, gain_db: f32, rate: f32) {
        let b = &EqBand { gain_db, ..*b };
        let old = self.count;
        let s = &mut self.sections;
        self.count = match b.shape {
            FilterShape::Bell => single(s, Shape::Bell, b, rate),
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

    fn process(&mut self, buf: &mut [f32]) {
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

    fn magnitude_db(&self, freq: f32, rate: f32) -> f32 {
        self.sections[..self.count].iter().map(|s| s.magnitude_db(freq, rate)).sum()
    }
}

fn single(s: &mut [Biquad; SECTIONS], shape: Shape, b: &EqBand, rate: f32) -> usize {
    s[0].set(shape, b.freq, b.q, b.gain_db, rate);
    1
}

/// A Butterworth cut of `slope / 6` orders. Q above 0.71 adds resonance at the corner.
fn cut(s: &mut [Biquad; SECTIONS], two: Shape, one: Shape, b: &EqBand, rate: f32) -> usize {
    let order = (b.slope as usize / 6).clamp(1, 2 * SECTIONS - 1);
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

/// The response of one band in dB at each of `freqs`, ignoring its placement.
pub fn band_response(b: &EqBand, rate: f32, freqs: &[f32]) -> Vec<f32> {
    let mut f = BandFilter::default();
    f.configure(b, rate);
    freqs.iter().map(|&x| f.magnitude_db(x, rate)).collect()
}

/// The EQ's summed response in dB at each of `freqs`, for the bands `placed` picks.
pub fn eq_response(e: &Eq, rate: f32, freqs: &[f32], placed: impl Fn(Placement) -> bool) -> Vec<f32> {
    let mut sum = vec![e.output_db; freqs.len()];
    for b in e.bands.iter().filter(|b| b.active() && placed(b.placement)) {
        for (s, g) in sum.iter_mut().zip(band_response(b, rate, freqs)) {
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
    output: f32,
    rate: f32,
}

impl Default for EqFx {
    fn default() -> Self {
        EqFx { bands: [BandFilter::default(); EQ_BANDS], active: [false; EQ_BANDS], dynamic: [Dynamic::default(); EQ_BANDS], any_dynamic: false, solo: None, output: 1.0, rate: 48_000.0 }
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
    /// Runs on the audio thread when only settings change, so it works without allocating.
    pub fn configure(&mut self, e: &Eq, rate: f32) {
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
            d.on = on && b.is_dynamic();
            if d.on {
                self.any_dynamic = true;
                d.keyed = b.keyed;
                let (shape, q) = match b.shape {
                    FilterShape::LowShelf => (Shape::LowPass, FRAC_1_SQRT_2),
                    FilterShape::HighShelf => (Shape::HighPass, FRAC_1_SQRT_2),
                    _ => (Shape::BandPass, b.q.max(0.3)),
                };
                d.listen.set(shape, b.freq, q, 0.0, rate);
                let mode = if b.range_db < 0.0 { DynamicsMode::Compress } else { DynamicsMode::Expand };
                d.curve = crate::detect::Curve { threshold: b.threshold_db, ratio: 2.0, knee: 6.0, range: b.range_db, mode };
                d.env.set(b.attack_ms, b.release_ms, 0.0, rate);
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
        let auto = if e.auto_gain { auto_gain(&self.bands, &self.active, rate) } else { 0.0 };
        self.output = crate::db(e.output_db + auto);
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        self.process_keyed(buf, None);
    }

    /// Run the EQ, with dynamic bands that ask for it listening to `key`.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: Option<&[f32]>) {
        if let Some(solo) = self.solo.as_mut() {
            for f in buf.as_chunks_mut::<2>().0 {
                *f = [solo.tick(0, f[0]), solo.tick(1, f[1])];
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
                    for f in heard.as_chunks::<2>().0 {
                        let v = [d.listen.tick(0, f[0]), d.listen.tick(1, f[1])];
                        loudest = loudest.max(v[0].abs()).max(v[1].abs());
                    }
                    let target = d.curve.gain(crate::detect::to_db(loudest));
                    let frames = chunk.len() / 2;
                    let mut env = d.env.env;
                    for _ in 0..frames {
                        env = d.env.follow(target);
                    }
                    if (env - d.set).abs() > 0.05 {
                        self.bands[k].configure_at(&d.settings, d.settings.gain_db + env, rate);
                        d.set = env;
                    }
                }
            }
            for (band, _) in self.bands.iter_mut().zip(self.active).filter(|(_, on)| *on) {
                band.process(chunk);
            }
        }
        if self.output != 1.0 {
            for s in buf.iter_mut() {
                *s *= self.output;
            }
        }
    }

    /// Each dynamic band's gain change in dB as it is now.
    pub fn changes(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| if self.dynamic[i].on { self.dynamic[i].env.env } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    fn through(e: &Eq, freq: f32) -> [f32; 2] {
        let mut fx = EqFx::default();
        fx.configure(e, RATE);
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
        EqBand { used: true, shape, freq, gain_db, q: if shape.has_slope() { FRAC_1_SQRT_2 } else { 1.0 }, ..EqBand::default() }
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
