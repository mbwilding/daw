//! The built-in effects. Each works on interleaved stereo in place, never allocates once
//! built, and can take over another instance's state so edits don't cut tails off.

mod analog;
mod biquad;
mod deesser;
pub mod detect;
pub mod eqmatch;
mod dynamics;
mod eqphase;
mod fir;
mod mbphase;
mod multiband;
mod oversample;
mod saturate;
mod space;
mod spectral;

use daw_core::fx::Builtin;

pub use biquad::{Biquad, band_response, eq_response};
pub use multiband::regions;
pub use saturate::transfer;
pub use dynamics::compression_db;
pub use detect::TruePeak;
pub use space::{reverb_damping, reverb_decay, reverb_size};

/// How many gain readings [`Fx::changes`] can give: one per EQ band at most.
pub const METERS: usize = daw_core::fx::EQ_BANDS;

/// One built-in effect, ready to run at a sample rate and tempo.
pub struct Fx {
    settings: Builtin,
    rate: f32,
    bpm: f32,
    kind: Kind,
    /// The gains before and after, as they reached the end of the last block.
    input: f32,
    output: f32,
}

/// Scale `buf` by a gain moving from `from` to `to` across it, so a change doesn't click.
fn ramp(buf: &mut [f32], from: &mut f32, to: f32) {
    if *from == 1.0 && to == 1.0 {
        return;
    }
    let frames = buf.len() / 2;
    let step = (to - *from) / frames.max(1) as f32;
    let mut g = *from;
    for f in buf.as_chunks_mut::<2>().0 {
        g += step;
        f[0] *= g;
        f[1] *= g;
    }
    *from = to;
}

enum Kind {
    Eq(Box<biquad::EqFx>),
    Multiband(Box<multiband::MultibandFx>),
    Compressor(Box<dynamics::Compressor>),
    Gate(Box<dynamics::Gate>),
    Delay(space::Delay),
    Reverb(Box<space::Reverb>),
    Limiter(Box<dynamics::Limiter>),
    Saturation(Box<saturate::SaturationFx>),
    DeEsser(Box<deesser::DeEsserFx>),
}

impl Fx {
    pub fn new(settings: &Builtin, rate: f32, bpm: f32) -> Fx {
        let kind = match settings {
            Builtin::Eq(e) => Kind::Eq(Box::new(biquad::EqFx::new(e, rate))),
            Builtin::Multiband(m) => Kind::Multiband(Box::new(multiband::MultibandFx::with(m, rate))),
            Builtin::Compressor(_) => Kind::Compressor(Box::new(dynamics::Compressor::new(rate))),
            Builtin::Gate(_) => Kind::Gate(Box::new(dynamics::Gate::new(rate))),
            Builtin::Delay(_) => Kind::Delay(space::Delay::new(rate, bpm)),
            Builtin::Reverb(_) => Kind::Reverb(Box::new(space::Reverb::new(rate))),
            Builtin::Limiter(l) => Kind::Limiter(Box::new(dynamics::Limiter::new(rate, l.oversampling))),
            Builtin::Saturation(s) => Kind::Saturation(Box::new(saturate::SaturationFx::new(s, rate))),
            Builtin::DeEsser(_) => Kind::DeEsser(Box::new(deesser::DeEsserFx::new(rate))),
        };
        let (input, output) = settings.gains();
        let mut fx = Fx { settings: *settings, rate, bpm, kind, input: db(input), output: db(output) };
        fx.configure(settings);
        fx
    }

    pub fn settings(&self) -> &Builtin {
        &self.settings
    }

    /// Apply new settings of the same kind, keeping the running state.
    pub fn configure(&mut self, settings: &Builtin) {
        let (rate, bpm) = (self.rate, self.bpm);
        match (&mut self.kind, settings) {
            (Kind::Eq(k), Builtin::Eq(s)) => k.configure(s, rate),
            (Kind::Multiband(k), Builtin::Multiband(s)) => k.configure(s, rate),
            (Kind::Compressor(k), Builtin::Compressor(s)) => k.configure(s, rate),
            (Kind::Gate(k), Builtin::Gate(s)) => k.configure(s, rate),
            (Kind::Delay(k), Builtin::Delay(s)) => k.configure(s, rate, bpm),
            (Kind::Reverb(k), Builtin::Reverb(s)) => k.configure(s, rate),
            (Kind::Limiter(k), Builtin::Limiter(s)) => k.configure(s, rate),
            (Kind::Saturation(k), Builtin::Saturation(s)) => k.configure(s, rate),
            (Kind::DeEsser(k), Builtin::DeEsser(s)) => k.configure(s, rate),
            _ => return,
        }
        self.settings = *settings;
    }

    /// Take over `old`'s running state when it is the same kind of effect at the same rate
    /// and tempo, keeping this one's settings. `old` is left with this one's fresh state.
    pub fn adopt(&mut self, old: &mut Fx) -> bool {
        let same = std::mem::discriminant(&self.kind) == std::mem::discriminant(&old.kind) && self.rate == old.rate && self.bpm == old.bpm && self.settings.layout() == old.settings.layout();
        if same {
            let settings = self.settings;
            std::mem::swap(&mut self.kind, &mut old.kind);
            std::mem::swap(&mut self.input, &mut old.input);
            std::mem::swap(&mut self.output, &mut old.output);
            self.configure(&settings);
        }
        same
    }

    /// Run the effect with `key` driving its detector, for the effects that take one.
    pub fn process_keyed(&mut self, buf: &mut [f32], key: &[f32]) {
        if !matches!(self.kind, Kind::Compressor(_) | Kind::Gate(_) | Kind::Eq(_) | Kind::Multiband(_)) {
            return self.process(buf);
        }
        let (input, output) = self.settings.gains();
        ramp(buf, &mut self.input, db(input));
        match &mut self.kind {
            Kind::Compressor(k) => k.process_keyed(buf, Some(key)),
            Kind::Gate(k) => k.process_keyed(buf, Some(key)),
            Kind::Eq(k) => k.process_keyed(buf, Some(key)),
            Kind::Multiband(k) => k.process_keyed(buf, Some(key)),
            _ => {}
        }
        ramp(buf, &mut self.output, db(output));
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let (input, output) = self.settings.gains();
        ramp(buf, &mut self.input, db(input));
        self.run(buf);
        ramp(buf, &mut self.output, db(output));
    }

    fn run(&mut self, buf: &mut [f32]) {
        match &mut self.kind {
            Kind::Eq(k) => k.process(buf),
            Kind::Multiband(k) => k.process(buf),
            Kind::Compressor(k) => k.process(buf),
            Kind::Gate(k) => k.process(buf),
            Kind::Delay(k) => k.process(buf),
            Kind::Reverb(k) => k.process(buf),
            Kind::Limiter(k) => k.process(buf),
            Kind::Saturation(k) => k.process(buf),
            Kind::DeEsser(k) => k.process(buf),
        }
    }

    /// Frames the effect delays its output by.
    pub fn latency(&self) -> usize {
        match &self.kind {
            Kind::Eq(k) => k.latency(),
            Kind::Limiter(k) => k.latency(),
            Kind::Compressor(k) => k.latency(),
            Kind::Gate(k) => k.latency(),
            Kind::Multiband(k) => k.latency(),
            Kind::DeEsser(k) => k.latency(),
            Kind::Saturation(k) => k.latency(),
            _ => 0,
        }
    }

    /// Gain changes in dB at the end of the last block: one per band for the multiband and the
    /// EQ, one for the other dynamics effects, none for the rest.
    pub fn changes(&self) -> ([f32; METERS], usize) {
        let mut out = [0.0; METERS];
        let one = |out: &mut [f32; METERS], v: f32| {
            out[0] = v;
            1
        };
        let n = match &self.kind {
            Kind::Multiband(k) => {
                out[..daw_core::fx::MB_BANDS].copy_from_slice(&k.changes());
                daw_core::fx::MB_BANDS
            }
            Kind::Eq(k) => {
                out = k.changes();
                METERS
            }
            Kind::DeEsser(k) => one(&mut out, k.reduction_db()),
            Kind::Compressor(k) => one(&mut out, k.reduction_db()),
            Kind::Gate(k) => one(&mut out, k.reduction_db()),
            Kind::Limiter(k) => one(&mut out, k.reduction_db()),
            _ => 0,
        };
        (out, n)
    }
}

pub(crate) fn db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// The per-sample smoothing coefficient for a time constant in milliseconds.
pub(crate) fn coeff(ms: f32, rate: f32) -> f32 {
    if ms <= 0.0 { 0.0 } else { (-1.0 / (ms * 0.001 * rate)).exp() }
}

#[cfg(test)]
pub(crate) mod test {
    pub const RATE: f32 = 48_000.0;

    pub fn sine(freq: f32, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| {
            let s = amp * (std::f32::consts::TAU * freq * i as f32 / RATE).sin();
            [s, s]
        }).collect()
    }

    pub fn rms(buf: &[f32]) -> f32 {
        (buf.iter().map(|s| s * s).sum::<f32>() / buf.len().max(1) as f32).sqrt()
    }

    pub fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    pub use crate::detect::to_db;
}

#[cfg(test)]
mod tests {
    use super::test::*;
    use super::*;

    #[test]
    fn adopting_keeps_the_tail_and_takes_the_new_settings() {
        let mut reverb = Builtin::new("Reverb").unwrap();
        let mut old = Fx::new(&reverb, RATE, 120.0);
        let mut buf = vec![0.0; 2 * 4800];
        buf[0] = 1.0;
        buf[1] = 1.0;
        old.process(&mut buf);
        reverb.set(4, 0.5);
        let mut new = Fx::new(&reverb, RATE, 120.0);
        assert!(new.adopt(&mut old));
        assert_eq!(new.settings().get(4), Some(0.5));
        let mut next = vec![0.0; 2 * 4800];
        new.process(&mut next);
        assert!(rms(&next) > 1e-4, "the tail carries on");
        let mut eq = Fx::new(&Builtin::new("Multiband").unwrap(), RATE, 120.0);
        assert!(!eq.adopt(&mut new));
    }

    #[test]
    fn every_builtin_stays_finite_on_loud_noise() {
        for kind in Builtin::KINDS {
            let mut fx = Fx::new(&Builtin::new(kind).unwrap(), RATE, 120.0);
            let mut seed = 1u32;
            let mut buf: Vec<f32> = (0..2 * 48_000)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as f32 / (1u32 << 23) as f32 * 4.0 - 2.0
                })
                .collect();
            for chunk in buf.chunks_mut(512) {
                fx.process(chunk);
            }
            assert!(buf.iter().all(|s| s.is_finite()), "{kind}");
        }
    }

    #[test]
    fn input_and_output_gains_ramp_in_without_a_jump() {
        let mut b = Builtin::new("Gate").unwrap();
        if let Builtin::Gate(g) = &mut b {
            g.threshold_db = -80.0;
        }
        let mut fx = Fx::new(&b, RATE, 120.0);
        let mut warm = vec![0.5; 2 * 4800];
        fx.process(&mut warm);
        if let Builtin::Gate(g) = &mut b {
            g.input_db = 6.0;
            g.output_db = -12.0;
        }
        fx.configure(&b);
        let mut buf = vec![0.5; 2 * 512];
        fx.process(&mut buf);
        let first = buf[0] / warm[warm.len() - 1];
        assert!((first - 1.0).abs() < 0.01, "starts where it was, {first}");
        let want = db(6.0 - 12.0);
        let mut more = vec![0.5; 2 * 512];
        fx.process(&mut more);
        let last = more[more.len() - 1] / warm[warm.len() - 1];
        assert!((last - want).abs() < 0.01, "ends at the new gains, {last} not {want}");
    }
}
