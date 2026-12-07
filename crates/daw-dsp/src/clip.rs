//! The clipper: each sample's level shaped to stay under the ceiling, hard or with a knee,
//! at a higher rate when asked so what it adds doesn't fold back. The dry sound runs through
//! a matching up and down so the mix and Delta line up with it exactly, and a last clip at
//! the ceiling holds it against the ringing of coming back down, as KClip's final clip does.

use crate::oversample::Oversampler;
use daw_core::fx::{ClipShape, Clipper};

/// How much lower the tube shape clips its negative side, so it adds even harmonics.
const TUBE_LOW: f32 = 0.8;

/// `a`, a level of 0 or more, shaped by `shape` under `ceiling` with `knee` from 0 to 1.
fn shaped(a: f32, ceiling: f32, knee: f32, shape: ClipShape) -> f32 {
    let start = match shape {
        ClipShape::Hard => ceiling,
        _ => ceiling * (1.0 - 0.9 * knee.clamp(0.0, 1.0)),
    };
    if a <= start {
        return a;
    }
    let room = (ceiling - start).max(1e-9);
    let u = (a - start) / room;
    let g = match shape {
        ClipShape::Hard => return ceiling,
        ClipShape::Soft | ClipShape::Tube => u.tanh(),
        ClipShape::Smooth => if u < 2.0 { u - u * u / 4.0 } else { 1.0 },
    };
    start + room * g
}

/// What the clipper makes of one sample `x`, before the mix and linking.
pub fn clip_sample(c: &Clipper, x: f32) -> f32 {
    let ceiling = crate::db(c.ceiling_db);
    let top = if c.shape == ClipShape::Tube && x < 0.0 { ceiling * TUBE_LOW } else { ceiling };
    shaped(x.abs(), top, c.knee, c.shape).copysign(x)
}

/// One frame clipped, the channels sharing the louder one's gain as far as `link` asks.
fn frame(c: &Clipper, [l, r]: [f32; 2]) -> [f32; 2] {
    let (cl, cr) = (clip_sample(c, l), clip_sample(c, r));
    if c.link <= 0.0 {
        return [cl, cr];
    }
    let (loud, out) = if l.abs() >= r.abs() { (l, cl) } else { (r, cr) };
    let shared = if loud.abs() > 1e-12 { out / loud } else { 1.0 };
    let own = |x: f32, y: f32| if x.abs() > 1e-12 { y / x } else { 1.0 };
    let gain = |x: f32, y: f32| own(x, y) * (1.0 - c.link) + shared * c.link;
    [l * gain(l, cl), r * gain(r, cr)]
}

pub struct ClipperFx {
    s: Clipper,
    os: Option<Box<Oversampler>>,
    dry: Option<Box<Oversampler>>,
    /// The tube shape's offset, taken out by a high pass at a few hertz.
    dc: [[f32; 2]; 2],
    dc_k: f32,
    reduction: f32,
}

impl ClipperFx {
    pub fn new(c: &Clipper, rate: f32) -> ClipperFx {
        let factor = c.oversampling.factor();
        let os = (factor > 1).then(|| Box::new(Oversampler::new(factor)));
        let dry = (factor > 1).then(|| Box::new(Oversampler::new(factor)));
        ClipperFx { s: *c, os, dry, dc: [[0.0; 2]; 2], dc_k: (-std::f32::consts::TAU * 5.0 / rate.max(1.0)).exp(), reduction: 0.0 }
    }

    pub fn configure(&mut self, c: &Clipper) {
        self.s = *c;
    }

    pub fn latency(&self) -> usize {
        self.os.as_ref().map_or(0, |o| o.latency())
    }

    /// How far the loudest sample of the last block was brought down, in dB (0 or less).
    pub fn reduction_db(&self) -> f32 {
        self.reduction
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let c = self.s;
        let (mut peak_in, mut peak_out) = (0.0f32, 0.0f32);
        for f in buf.as_chunks_mut::<2>().0 {
            let x = *f;
            let (dry, wet) = match (self.os.as_mut(), self.dry.as_mut()) {
                (Some(os), Some(dry)) => {
                    for h in os.up(x).iter_mut() {
                        *h = frame(&c, *h);
                    }
                    dry.up(x);
                    // Coming back down rings past a hard edge: a last clip keeps the ceiling.
                    let top = crate::db(c.ceiling_db);
                    (dry.down(), os.down().map(|v| v.clamp(-top, top)))
                }
                _ => (x, frame(&c, x)),
            };
            let wet = if c.shape == ClipShape::Tube { self.block_dc(wet) } else { wet };
            peak_in = peak_in.max(dry[0].abs()).max(dry[1].abs());
            peak_out = peak_out.max(wet[0].abs()).max(wet[1].abs());
            *f = std::array::from_fn(|k| if c.delta { dry[k] - wet[k] } else { dry[k] + (wet[k] - dry[k]) * c.mix });
        }
        self.reduction = if peak_in > 1e-9 { (20.0 * (peak_out.max(1e-9) / peak_in).log10()).min(0.0) } else { 0.0 };
    }

    fn block_dc(&mut self, y: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|k| {
            let [last_in, last_out] = self.dc[k];
            let out = y[k] - last_in + self.dc_k * last_out;
            self.dc[k] = [y[k], out];
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::fx::Oversampling;

    fn run(c: Clipper, f: impl Fn(usize) -> f32, n: usize) -> Vec<f32> {
        let mut fx = ClipperFx::new(&c, 48_000.0);
        let mut buf: Vec<f32> = (0..n).flat_map(|i| [f(i), f(i)]).collect();
        for block in buf.chunks_mut(512) {
            fx.process(block);
        }
        buf
    }

    fn sine(i: usize) -> f32 {
        2.0 * (i as f32 * std::f32::consts::TAU * 1000.0 / 48_000.0).sin()
    }

    #[test]
    fn every_shape_stays_under_the_ceiling_and_leaves_quiet_sound_alone() {
        for shape in ClipShape::ALL {
            let c = Clipper { shape, ceiling_db: -6.0, ..Clipper::default() };
            let top = crate::db(-6.0) + 1e-4;
            assert!(run(c, sine, 4800).iter().all(|v| v.abs() <= top), "{shape:?} passes the ceiling");
            assert_eq!(clip_sample(&c, 0.01), 0.01, "{shape:?} touches quiet sound");
        }
        let hard = Clipper { shape: ClipShape::Hard, ceiling_db: -6.0, ..Clipper::default() };
        assert!((clip_sample(&hard, 1.0) - crate::db(-6.0)).abs() < 1e-6);
        let soft = Clipper { shape: ClipShape::Soft, knee: 1.0, ..hard };
        assert!(clip_sample(&soft, 0.4) < 0.4, "a wide knee starts bending below the ceiling");
    }

    #[test]
    fn delta_plays_what_is_taken_and_mix_blends_back() {
        let c = Clipper { ceiling_db: -6.0, oversampling: Oversampling::Off, ..Clipper::default() };
        let full = run(c, sine, 4800);
        let delta = run(Clipper { delta: true, ..c }, sine, 4800);
        assert!(full.iter().zip(&delta).enumerate().all(|(i, (a, b))| (a + b - sine(i / 2)).abs() < 1e-5), "the clipped sound and what it took add back up");
        let half = run(Clipper { mix: 0.5, ..c }, sine, 4800);
        assert!(half.iter().zip(&full).enumerate().all(|(i, (h, f))| (h - (f + sine(i / 2)) / 2.0).abs() < 1e-5));
    }

    #[test]
    fn oversampling_folds_less_back_and_reports_its_delay() {
        let aliases = |os: Oversampling| {
            let c = Clipper { ceiling_db: -12.0, oversampling: os, shape: ClipShape::Hard, ..Clipper::default() };
            let tone = |i: usize| 2.0 * (i as f32 * std::f32::consts::TAU * 9_100.0 / 48_000.0).sin();
            let out = run(c, tone, 48_000);
            let left: Vec<f32> = out.iter().step_by(2).skip(4800).copied().collect();
            let at = |hz: f32| {
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (i, v) in left.iter().enumerate() {
                    let ph = i as f32 * std::f32::consts::TAU * hz / 48_000.0;
                    re += v * ph.cos();
                    im += v * ph.sin();
                }
                (re * re + im * im).sqrt()
            };
            at(48_000.0 - 3.0 * 9_100.0)
        };
        assert!(aliases(Oversampling::X4) < aliases(Oversampling::Off) * 0.3, "{} {}", aliases(Oversampling::X4), aliases(Oversampling::Off));
        assert!(ClipperFx::new(&Clipper { oversampling: Oversampling::X4, ..Clipper::default() }, 48_000.0).latency() > 0);
    }

    #[test]
    fn linked_channels_share_the_louder_ones_gain_and_reduction_is_reported() {
        let c = Clipper { ceiling_db: -6.0, shape: ClipShape::Hard, link: 1.0, ..Clipper::default() };
        let [l, r] = frame(&c, [1.0, 0.25]);
        assert!((r / l - 0.25).abs() < 1e-6, "the balance kept");
        let [_, r] = frame(&Clipper { link: 0.0, ..c }, [1.0, 0.25]);
        assert_eq!(r, 0.25, "unlinked, the quiet side is left alone");
        let mut fx = ClipperFx::new(&c, 48_000.0);
        let mut buf: Vec<f32> = (0..480).flat_map(|i| [sine(i), sine(i)]).collect();
        fx.process(&mut buf);
        assert!((fx.reduction_db() + 12.0).abs() < 0.5, "{}", fx.reduction_db());
    }
}
