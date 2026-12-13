//! The multi resolution spectral loss NAM's trainer adds to its MSE: auraloss's
//! `MultiResolutionSTFTLoss` with its defaults, taken of the pre-emphasized output and target,
//! with its gradient written out. Each resolution scores spectral convergence plus the mean L1
//! distance of log magnitudes over a centered, reflect padded STFT with a periodic Hann window,
//! and the resolutions are averaged.

use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// auraloss's default resolutions: FFT size, hop and window length.
pub const RESOLUTIONS: [(usize, usize, usize); 3] = [(1024, 120, 600), (2048, 240, 1200), (512, 50, 240)];
/// NAM's weight for the term and its pre-emphasis coefficient (`_CAB_MRSTFT_PRE_EMPH_*`).
pub const WEIGHT: f32 = 2.0e-4;
pub const PRE_EMPHASIS: f32 = 0.85;
const EPS: f32 = 1e-8;

struct Res {
    n: usize,
    hop: usize,
    /// The Hann window, centered in a frame of `n`.
    window: Box<[f32]>,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
}

/// The plans for each resolution, shared by every thread.
pub struct Spectral {
    res: Vec<Res>,
}

/// One thread's buffers, kept between segments.
#[derive(Default)]
pub struct Scratch {
    u: Vec<f32>,
    v: Vec<f32>,
    du: Vec<f32>,
    dpad: Vec<f32>,
    frame: Vec<C>,
    spec: Vec<C>,
    ymag: Vec<f32>,
    fft: Vec<C>,
}

/// Where padded index `p` reads from in a signal of `len`, reflecting at both ends.
fn reflect(p: isize, len: usize) -> usize {
    if len < 2 {
        return 0;
    }
    let period = 2 * (len as isize - 1);
    let q = p.rem_euclid(period);
    (if q < len as isize { q } else { period - q }) as usize
}

impl Spectral {
    pub fn new(resolutions: &[(usize, usize, usize)]) -> Spectral {
        let mut planner = FftPlanner::new();
        let res = resolutions
            .iter()
            .map(|&(n, hop, win)| {
                let mut window = vec![0.0; n];
                let at = (n - win) / 2;
                for (i, w) in window[at..at + win].iter_mut().enumerate() {
                    *w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / win as f32).cos();
                }
                Res { n, hop, window: window.into(), fwd: planner.plan_fft_forward(n), inv: planner.plan_fft_inverse(n) }
            })
            .collect();
        Spectral { res }
    }

    /// The loss of output `y` against target `t`, pre-emphasized by `coef`, times `scale`, with
    /// its gradient times `scale` added to `dy`. Spectral convergence is taken over this one
    /// segment; auraloss takes it over the whole batch at once, which a batch split across
    /// threads can't see. The log magnitude term's mean is the same either way.
    pub fn loss(&self, y: &[f32], t: &[f32], coef: f32, scale: f64, dy: &mut [f32], s: &mut Scratch) -> f64 {
        let len = y.len().saturating_sub(1);
        if len < 2 || scale == 0.0 {
            return 0.0;
        }
        s.u.clear();
        s.u.extend(y.windows(2).map(|w| w[1] - coef * w[0]));
        s.v.clear();
        s.v.extend(t.windows(2).map(|w| w[1] - coef * w[0]));
        s.du.clear();
        s.du.resize(len, 0.0);
        let mut total = 0.0;
        let k = scale / self.res.len() as f64;
        for r in &self.res {
            total += r.loss(&s.u, &s.v, k, &mut s.du, &mut s.frame, &mut s.spec, &mut s.ymag, &mut s.dpad, &mut s.fft);
        }
        for (i, &d) in s.du.iter().enumerate() {
            dy[i + 1] += d;
            dy[i] -= coef * d;
        }
        total * k
    }
}

impl Res {
    #[allow(clippy::too_many_arguments)]
    fn loss(&self, x: &[f32], t: &[f32], k: f64, dx: &mut [f32], frame: &mut Vec<C>, spec: &mut Vec<C>, ymag: &mut Vec<f32>, dpad: &mut Vec<f32>, fft: &mut Vec<C>) -> f64 {
        let (n, len) = (self.n, x.len());
        let (bins, pad) = (n / 2 + 1, (n / 2) as isize);
        let frames = 1 + len / self.hop;
        frame.resize(n, C::default());
        spec.resize(frames * bins, C::default());
        ymag.resize(frames * bins, 0.0);
        fft.resize(self.fwd.get_inplace_scratch_len().max(self.inv.get_inplace_scratch_len()), C::default());
        let mag = |c: C| c.norm_sqr().max(EPS).sqrt();
        let fill = |frame: &mut Vec<C>, src: &[f32], f: usize| {
            for (j, (v, w)) in frame.iter_mut().zip(&self.window).enumerate() {
                *v = C::new(w * src[reflect((f * self.hop) as isize + j as isize - pad, len)], 0.0);
            }
        };
        let (mut diff, mut energy, mut logs) = (0.0f64, 0.0f64, 0.0f64);
        for f in 0..frames {
            fill(frame, t, f);
            self.fwd.process_with_scratch(frame, fft);
            for (m, c) in ymag[f * bins..][..bins].iter_mut().zip(&frame[..bins]) {
                *m = mag(*c);
            }
            fill(frame, x, f);
            self.fwd.process_with_scratch(frame, fft);
            spec[f * bins..][..bins].copy_from_slice(&frame[..bins]);
            for (c, &my) in frame[..bins].iter().zip(&ymag[f * bins..][..bins]) {
                let mx = mag(*c);
                diff += ((my - mx) as f64).powi(2);
                energy += (my as f64).powi(2);
                logs += (mx.ln() - my.ln()).abs() as f64;
            }
        }
        let (d, e) = (diff.sqrt(), energy.sqrt().max(1e-30));
        let count = (frames * bins) as f64;
        let sc = if d > 0.0 { (k / (d * e)) as f32 } else { 0.0 };
        let lg = (k / count) as f32;
        dpad.clear();
        dpad.resize(len + n, 0.0);
        for f in 0..frames {
            for (j, v) in frame.iter_mut().enumerate() {
                *v = if j < bins {
                    let c = spec[f * bins + j];
                    let (mx, my) = (mag(c), ymag[f * bins + j]);
                    if c.norm_sqr() > EPS {
                        let g = sc * (mx - my) + lg * (mx.ln() - my.ln()).signum() / mx;
                        c * (g / mx)
                    } else {
                        C::default()
                    }
                } else {
                    C::default()
                };
            }
            self.inv.process_with_scratch(frame, fft);
            let at = f * self.hop;
            for ((d, v), w) in dpad[at..at + n].iter_mut().zip(frame.iter()).zip(&self.window) {
                *d += w * v.re;
            }
        }
        for (p, &g) in dpad.iter().enumerate() {
            if g != 0.0 {
                dx[reflect(p as isize - pad, len)] += g;
            }
        }
        (d / e) + logs / count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, hz: f32, phase: f32) -> Vec<f32> {
        (0..n).map(|i| 0.3 * (std::f32::consts::TAU * hz * i as f32 / 48_000.0 + phase).sin() + 0.02 * ((i * 7919 % 101) as f32 / 50.0 - 1.0)).collect()
    }

    fn value(sp: &Spectral, y: &[f32], t: &[f32]) -> f64 {
        let mut dy = vec![0.0; y.len()];
        sp.loss(y, t, PRE_EMPHASIS, 1.0, &mut dy, &mut Scratch::default())
    }

    #[test]
    fn it_is_zero_for_the_same_signal_and_grows_as_the_spectra_part() {
        let sp = Spectral::new(&RESOLUTIONS);
        let t = tone(4096, 440.0, 0.0);
        assert!(value(&sp, &t, &t).abs() < 1e-9);
        let shifted = tone(4096, 440.0, 1.3);
        let near = tone(4096, 470.0, 0.0);
        let far = tone(4096, 2500.0, 0.0);
        let (a, b, c) = (value(&sp, &shifted, &t), value(&sp, &near, &t), value(&sp, &far, &t));
        assert!(a < b && b < c, "a change of phase costs least, a far pitch most: {a} {b} {c}");
        let quiet: Vec<f32> = t.iter().map(|v| v * 0.5).collect();
        assert!(value(&sp, &quiet, &t) > 0.1, "level counts");
    }

    /// Louder throughout than the target, so the log term's sign holds steady in every bin as
    /// the differences are taken, and noisy, so no bin is near silent.
    #[test]
    fn its_gradient_matches_finite_differences() {
        let sp = Spectral::new(&[(64, 8, 40), (32, 5, 24)]);
        let mut rng = crate::synth::wavetable_edit::Rng::new(5);
        let t: Vec<f32> = tone(200, 900.0, 0.0).iter().map(|v| v + 0.1 * rng.bipolar()).collect();
        let mut y: Vec<f32> = tone(200, 1100.0, 0.4).iter().map(|v| 2.0 * (v + 0.1 * rng.bipolar())).collect();
        let mut dy = vec![0.0; y.len()];
        sp.loss(&y, &t, PRE_EMPHASIS, 1.0, &mut dy, &mut Scratch::default());
        let (mut worst, mut biggest) = (0.0f64, 0.0f64);
        for i in (0..y.len()).step_by(3) {
            let h = 1e-3;
            let v = y[i];
            y[i] = v + h;
            let up = value(&sp, &y, &t);
            y[i] = v - h;
            let down = value(&sp, &y, &t);
            y[i] = v;
            let numeric = (up - down) / (2.0 * h as f64);
            worst = worst.max((numeric - dy[i] as f64).abs());
            biggest = biggest.max(numeric.abs());
        }
        assert!(worst / biggest < 5e-2, "worst {worst:e} of {biggest:e}");
    }

    #[test]
    fn reflection_folds_back_at_both_ends() {
        assert_eq!((-1..6).map(|p| reflect(p, 4)).collect::<Vec<_>>(), [1, 0, 1, 2, 3, 2, 1]);
    }
}
