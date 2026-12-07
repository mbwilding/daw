//! The transient shaper: attack and sustain raised or lowered by how far a fast envelope
//! runs ahead of a slow one, and how far a long tail outlasts a short one, as XLN's DS-10.
//! Mojo shapes the punch again in one band, the low end for a kick, the body of a snare or
//! the presence of a bus.

use daw_core::fx::{Transient, TransientAlgo, TransientMode};

fn coeff(ms: f32, rate: f32) -> f32 {
    (-1.0 / (ms * 0.001 * rate).max(1.0)).exp()
}

fn follow(env: &mut f32, x: f32, attack: f32, release: f32) {
    let k = if x > *env { attack } else { release };
    *env = x + (*env - x) * k;
}

/// Below this, in dBFS, the shaper leaves the sound alone rather than lift its noise.
const FLOOR_DB: f32 = -70.0;

/// The envelopes that find attacks and tails, shared by the transient shaper and the
/// limiter's transient emphasis.
#[derive(Clone, Copy)]
pub struct Shaper {
    fast: f32,
    slow: f32,
    long: f32,
    short: f32,
    gain_db: f32,
    k: [f32; 7],
    squared: bool,
}

impl Shaper {
    pub fn new(algo: TransientAlgo, rate: f32) -> Shaper {
        let (fast_ms, smooth_ms, squared, scale) = match algo {
            TransientAlgo::Classic => (0.2, 0.05, false, 1.0),
            TransientAlgo::Natural => (0.5, 1.0, true, 1.6),
            TransientAlgo::Smooth => (1.0, 3.0, true, 2.0),
        };
        let k = [coeff(fast_ms, rate), coeff(60.0 * scale, rate), coeff(15.0 * scale, rate), coeff(300.0 * scale, rate), coeff(30.0 * scale, rate), coeff(smooth_ms, rate), coeff(0.2, rate)];
        Shaper { fast: 0.0, slow: 0.0, long: 0.0, short: 0.0, gain_db: 0.0, k, squared }
    }

    /// How far the sound at `level` (linear) is into an attack and into its tail, in dB.
    pub fn tick(&mut self, level: f32) -> (f32, f32) {
        let x = if self.squared { level * level } else { level };
        let [fast, release, slow, long, short, _, instant] = self.k;
        follow(&mut self.fast, x, fast, release);
        follow(&mut self.slow, x, slow, release);
        follow(&mut self.long, x, instant, long);
        follow(&mut self.short, x, instant, short);
        // A power envelope falls half as many dB as a level one with the same time constant.
        let db = |v: f32| if self.squared { 20.0 * v.max(1e-12).log10() } else { 20.0 * v.max(1e-9).log10() };
        if db(self.fast) < FLOOR_DB {
            return (0.0, 0.0);
        }
        ((db(self.fast) - db(self.slow)).max(0.0), (db(self.long) - db(self.short)).max(0.0))
    }

    /// `target` dB eased as the algorithm eases its gain.
    pub fn ease(&mut self, target: f32) -> f32 {
        self.gain_db = target + (self.gain_db - target) * self.k[5];
        self.gain_db
    }
}

/// A two pole state variable filter, giving low, band and high parts that sum back to the
/// input (as low + k·band + high).
#[derive(Clone, Copy, Default)]
struct Svf {
    g: f32,
    k: f32,
    s: [[f32; 2]; 2],
}

impl Svf {
    fn new(hz: f32, q: f32, rate: f32) -> Svf {
        Svf { g: (std::f32::consts::PI * hz / rate).tan(), k: 1.0 / q, s: [[0.0; 2]; 2] }
    }

    fn tick(&mut self, c: usize, x: f32) -> [f32; 3] {
        let [s1, s2] = self.s[c];
        let (g, k) = (self.g, self.k);
        let hp = (x - (g + k) * s1 - s2) / (1.0 + g * (g + k));
        let bp = g * hp + s1;
        let lp = g * bp + s2;
        self.s[c] = [g * hp + bp, g * bp + lp];
        [lp, k * bp, hp]
    }
}

/// Each mode's Mojo band: which part of the filter, and where.
fn band(mode: TransientMode, rate: f32) -> (Svf, usize) {
    match mode {
        TransientMode::Kick => (Svf::new(110.0, 0.7, rate), 0),
        TransientMode::Snare => (Svf::new(220.0, 0.8, rate), 1),
        TransientMode::Bus => (Svf::new(4000.0, 0.7, rate), 2),
    }
}

pub struct TransientFx {
    s: Transient,
    shaper: Shaper,
    svf: Svf,
    part: usize,
    rate: f32,
    gain_db: f32,
}

impl TransientFx {
    pub fn new(t: &Transient, rate: f32) -> TransientFx {
        let (svf, part) = band(t.mode, rate);
        TransientFx { s: *t, shaper: Shaper::new(t.algorithm, rate), svf, part, rate, gain_db: 0.0 }
    }

    pub fn configure(&mut self, t: &Transient) {
        if t.algorithm != self.s.algorithm {
            self.shaper = Shaper::new(t.algorithm, self.rate);
        }
        if t.mode != self.s.mode {
            (self.svf, self.part) = band(t.mode, self.rate);
        }
        self.s = *t;
    }

    /// The gain it puts on the sound now, in dB: above 0 on an attack it lifts.
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let t = self.s;
        if t.attack == 0.0 && t.sustain == 0.0 && t.mojo == 0.0 {
            self.gain_db = 0.0;
            return;
        }
        for f in buf.as_chunks_mut::<2>().0 {
            let (attack, tail) = self.shaper.tick(f[0].abs().max(f[1].abs()));
            // Only the attack's part is eased: the tail's comes from slow envelopes already, and
            // easing it would carry a lifted tail into the next hit.
            let g = (self.shaper.ease(t.attack * attack) + t.sustain * tail).clamp(-24.0, 18.0);
            let mojo = (t.mojo * (attack * 0.8 - tail * 0.5)).clamp(-12.0, 12.0);
            let (gain, band_gain) = (crate::db(g), crate::db(mojo));
            for c in 0..2 {
                let dry = f[c];
                let parts = self.svf.tick(c, dry);
                let b = parts[self.part];
                let wet = (dry - b + b * band_gain) * gain;
                f[c] = dry + (wet - dry) * t.mix;
            }
            self.gain_db = g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hits a quarter of a second apart, each a sharp attack and a slow tail.
    fn hits(n: usize) -> Vec<f32> {
        (0..n).flat_map(|i| {
            let t = (i % 12_000) as f32 / 48_000.0;
            let v = 0.5 * (-t * 12.0).exp() * (t * 900.0 * std::f32::consts::TAU).sin();
            [v, v]
        }).collect()
    }

    fn energy(buf: &[f32], from: f32, to: f32) -> f32 {
        let at = |s: f32| ((s * 48_000.0) as usize * 2).min(buf.len());
        buf[at(from)..at(to)].iter().map(|v| v * v).sum()
    }

    fn run(t: Transient) -> Vec<f32> {
        let mut fx = TransientFx::new(&t, 48_000.0);
        let mut buf = hits(48_000);
        for block in buf.chunks_mut(256) {
            fx.process(block);
        }
        buf
    }

    #[test]
    fn attack_lifts_the_hit_and_sustain_the_tail() {
        let dry = run(Transient::default());
        let hit = |b: &[f32]| energy(b, 0.5, 0.505);
        let tail = |b: &[f32]| energy(b, 0.58, 0.74);
        for algorithm in [TransientAlgo::Classic, TransientAlgo::Natural, TransientAlgo::Smooth] {
            let more = run(Transient { attack: 1.0, algorithm, ..Transient::default() });
            assert!(hit(&more) > hit(&dry) * 1.4, "{algorithm:?}: {} {}", hit(&more), hit(&dry));
            let less = run(Transient { sustain: -1.0, algorithm, ..Transient::default() });
            assert!(tail(&less) < tail(&dry) * 0.6, "{algorithm:?} tail");
            let longer = run(Transient { sustain: 1.0, algorithm, ..Transient::default() });
            assert!(tail(&longer) > tail(&dry) * 1.4, "{algorithm:?} longer tail");
        }
        assert_eq!(dry, hits(48_000), "at rest it leaves the sound alone");
    }

    #[test]
    fn the_filter_parts_sum_back_and_mix_blends() {
        let mut svf = Svf::new(220.0, 0.8, 48_000.0);
        for i in 0..1000 {
            let x = (i as f32 * 0.37).sin();
            let [lp, bp, hp] = svf.tick(0, x);
            assert!((lp + bp + hp - x).abs() < 1e-4);
        }
        let dry = hits(48_000);
        let half = run(Transient { attack: 1.0, mix: 0.0, ..Transient::default() });
        assert_eq!(half, dry, "no mix, no change");
        let mojo = run(Transient { mojo: 1.0, mode: TransientMode::Kick, ..Transient::default() });
        assert_ne!(mojo, dry, "Mojo shapes its band");
    }
}
