//! An oscillator's warps: bending where its cycle is read, or shaping what's read.

use daw_core::curve::Curve;
use daw_core::synthesiser::{FmKind, Warp};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// A cycle bent from point `t` by `w` at `a`, with `src` the source's level and `remap` the
/// oscillator's drawn curve.
#[inline]
pub fn phase(w: Warp, a: f32, t: f32, src: f32, remap: &Curve) -> f32 {
    bent(w, a, t, src, remap).clamp(0.0, 0.99999)
}

#[inline]
fn bent(w: Warp, a: f32, t: f32, src: f32, remap: &Curve) -> f32 {
    let mixed = |to: f32| t + (to - t) * a;
    let remapped = |x: f32| remap.value_at(x.clamp(0.0, 1.0) as f64).map_or(x, |v| v as f32).clamp(0.0, 0.99999);
    let bend = |e: f32| if t < 0.5 { 0.5 * (2.0 * t).powf(e) } else { 1.0 - 0.5 * (2.0 - 2.0 * t).powf(e) };
    let asym = |m: f32| if t < m { 0.5 * t / m } else { 0.5 + 0.5 * (t - m) / (1.0 - m) };
    match w {
        Warp::Sync | Warp::WindowSync => (t * (1.0 + a * 15.0)).fract(),
        Warp::Quantise => {
            let q = 2.0 + (1.0 - a) * (1.0 - a) * 254.0;
            (t * q).floor() / q
        }
        Warp::BendPlus => bend(1.0 + a * 3.0),
        Warp::BendMinus => bend(1.0 / (1.0 + a * 3.0)),
        Warp::BendBoth => {
            let d = (a - 0.5) * 2.0;
            bend(if d >= 0.0 { 1.0 + d * 3.0 } else { 1.0 / (1.0 - d * 3.0) })
        }
        Warp::Pwm => {
            let w = 1.0 - a * 0.95;
            if t < w { t / w } else { 0.0 }
        }
        Warp::Asym => asym(0.5 - a * 0.45),
        Warp::AsymMinus => asym(0.5 + a * 0.45),
        Warp::AsymBoth => asym(0.5 - (a - 0.5) * 0.9),
        Warp::Mirror => {
            let m = if t < 0.5 { 2.0 * t } else { 2.0 - 2.0 * t };
            mixed(m).clamp(0.0, 0.99999)
        }
        Warp::Remap1 => mixed(remapped(t)),
        Warp::Remap2 => mixed(if t < 0.5 { 0.5 * remapped(2.0 * t) } else { 1.0 - 0.5 * remapped(2.0 - 2.0 * t) }),
        Warp::Remap3 => mixed(remapped(0.5 - 0.5 * (PI * t).cos())),
        Warp::Remap4 => {
            let q = t * 4.0;
            mixed((q.floor() + remapped(q.fract())) * 0.25)
        }
        Warp::Pd => (t + a * src).rem_euclid(1.0).min(0.99999),
        _ => t,
    }
}

/// How much FM speeds the cycle up by at source level `src`.
#[inline]
pub fn fm(kind: FmKind, a: f32, src: f32) -> f32 {
    match kind {
        FmKind::ThroughZero => 1.0 + a * 8.0 * src,
        FmKind::Linear => (1.0 + a * 8.0 * src).max(0.0),
        FmKind::Exp => (a * 4.0 * src).exp2(),
    }
}

/// Shape `x`, read at point `t`, by `w` at `a`; `pole` is what the filter warps keep between
/// samples.
#[inline]
pub fn out(w: Warp, a: f32, t: f32, x: f32, src: f32, pole: &mut f32, rate: f32) -> f32 {
    let norm = |f: &dyn Fn(f32) -> f32| {
        let top = f(1.0).abs().max(f(-1.0).abs()).max(1e-6);
        f(x) / top
    };
    match w {
        Warp::Flip if t >= 1.0 - a => -x,
        Warp::Pwm if t >= 1.0 - a * 0.95 => 0.0,
        Warp::WindowSync => x * (1.0 - (a * 4.0).min(1.0) * (1.0 - (PI * t).sin())),
        Warp::Bits if a > 0.0 => {
            let q = 2.0 + (1.0 - a) * 62.0;
            (x * q).round() / q
        }
        Warp::LowPass | Warp::HighPass => {
            let open = if w == Warp::LowPass { 1.0 - a } else { a };
            let fc = 20.0 * 1000f32.powf(open.clamp(0.0, 1.0));
            let g = 1.0 - (-TAU * fc / rate).exp();
            *pole += g * (x - *pole);
            if w == Warp::LowPass { *pole } else { x - *pole }
        }
        Warp::Tube => {
            let (k, b) = (1.0 + a * 10.0, a * 0.3);
            norm(&|x| (k * x + b).tanh() - b.tanh())
        }
        Warp::SoftClip => {
            let k = 1.0 + a * 9.0;
            norm(&|x| k * x / (1.0 + (k * x).abs()))
        }
        Warp::HardClip => (x * (1.0 + a * 15.0)).clamp(-1.0, 1.0),
        Warp::Diode1 => {
            let k = 1.0 + a * 10.0;
            if x > 0.0 { (k * x).tanh() / k.tanh() } else { x * (1.0 - a * 0.8) }
        }
        Warp::Diode2 => {
            let y = if x > 0.0 { x } else { x * (1.0 - a) };
            let k = 1.0 + a * 4.0;
            (k * y).tanh() / k.tanh()
        }
        Warp::LinearFold => {
            let u = (x * (1.0 + a * 7.0) + 1.0).rem_euclid(4.0);
            if u < 2.0 { u - 1.0 } else { 3.0 - u }
        }
        Warp::Fold => (x * (1.0 + a * 7.0) * FRAC_PI_2).sin(),
        Warp::ZeroSquare => x + a * (x.signum() * x * x - x),
        Warp::AsymDrive => {
            let (k, b) = (1.0 + a * 8.0, a * 0.5);
            let top = ((k * (1.0 + b)).tanh() - (k * b).tanh()).abs().max(((k * (b - 1.0)).tanh() - (k * b).tanh()).abs()).max(1e-6);
            ((k * (x + b)).tanh() - (k * b).tanh()) / top
        }
        Warp::Rectify => x + a * (2.0 * x.abs() - 1.0 - x),
        Warp::SineShaper => x + a * ((x * FRAC_PI_2 * (1.0 + a * 4.0)).sin() - x),
        Warp::Stomp => {
            let k = 1.0 + a * 20.0;
            if x > 0.0 { (k * x).tanh() / k.tanh() } else { (k * 0.6 * x).tanh() / k.tanh() }
        }
        Warp::Tape => {
            let k = 1.0 + a * 6.0;
            norm(&|x| k * x / (1.0 + (k * x).powi(2)).sqrt())
        }
        Warp::SoftSat => {
            let k = 1.0 + a * 4.0;
            (k * x).atan() / k.atan()
        }
        Warp::Drive => {
            let k = 1.0 + a * 15.0;
            (x * k).tanh() / k.tanh()
        }
        Warp::Am => x * (1.0 - a + a * (0.5 + 0.5 * src)),
        Warp::Ring => x * (1.0 - a + a * src),
        _ => x,
    }
}

/// Blend a cycle `x` with its copy half a cycle on, `y`: 0.5 leaves it, 0 keeps only the odd
/// harmonics and 1 only the even.
#[inline]
pub fn odd_even(a: f32, x: f32, y: f32) -> f32 {
    let (odd, even) = ((x - y) * 0.5, (x + y) * 0.5);
    if a < 0.5 { odd + even * a * 2.0 } else { even + odd * (1.0 - a) * 2.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::curve::Point;

    #[test]
    fn every_shaping_warp_keeps_full_scale_and_stays_in_bounds() {
        let line = Curve::new(vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)]);
        for w in Warp::ALL {
            for a in [0.0, 0.3, 1.0] {
                let mut st = 0.0;
                for i in 0..200 {
                    let t = i as f32 / 200.0;
                    let x = (t * TAU).sin();
                    let p = phase(w, a, t, x, &line);
                    assert!((0.0..1.0).contains(&p), "{w:?} {a} bends {t} to {p}");
                    let y = out(w, a, t, x, x, &mut st, 48_000.0);
                    assert!(y.is_finite() && (y.abs() <= 1.0001 || matches!(w, Warp::LowPass | Warp::HighPass)), "{w:?} {a} at {t}: {y}");
                }
            }
        }
        let st = &mut 0.0;
        assert!((out(Warp::Drive, 1.0, 0.0, 1.0, 0.0, st, 48_000.0) - 1.0).abs() < 1e-5);
        let stepped = (0..1000).map(|i| phase(Warp::Quantise, 0.9, i as f32 / 1000.0, 0.0, &line)).collect::<Vec<_>>();
        assert!(stepped.windows(2).filter(|w| w[0] != w[1]).count() < 10);
    }

    #[test]
    fn odd_even_splits_a_square_from_a_saw() {
        let saw = |t: f32| 2.0 * (t.rem_euclid(1.0)) - 1.0;
        let odd: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).map(|t| odd_even(0.0, saw(t), saw(t + 0.5))).collect();
        assert!(odd.iter().all(|v| (v.abs() - 0.5).abs() < 1e-4), "a saw's odd harmonics are a square");
        assert_eq!(odd_even(0.5, 0.3, -0.7), 0.3);
    }
}
