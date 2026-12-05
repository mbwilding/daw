//! `fft`, `ifft`, their real forms, `convolve_c` and the MDCT, over the effect's memory. Results
//! come out in natural order, so `fft_permute` and `fft_ipermute` have nothing left to do.
//! Neither direction scales: a round trip multiplies by the size.

use crate::run::{Ext, Machine};
use std::sync::OnceLock;

/// The largest transform, in complex points for `fft` and real ones for `fft_real`.
pub const MAX: usize = 32768;

pub struct Tables {
    cos: Box<[f64]>,
    sin: Box<[f64]>,
}

/// Twiddles for every size up to [`MAX`], made once on first use. Not for the audio thread.
pub fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let (cos, sin) = (0..MAX / 2).map(|k| (std::f64::consts::TAU * k as f64 / MAX as f64).sin_cos()).map(|(s, c)| (c, s)).unzip::<f64, f64, Vec<f64>, Vec<f64>>();
        Tables { cos: cos.into_boxed_slice(), sin: sin.into_boxed_slice() }
    })
}

impl Tables {
    /// cos and sin of 2πk/n, for k below n/2.
    fn turn(&self, k: usize, n: usize) -> (f64, f64) {
        let i = k * (MAX / n);
        (self.cos[i], self.sin[i])
    }
}

fn valid(n: f64) -> Option<usize> {
    let n = n as usize;
    (n.is_power_of_two() && (2..=MAX).contains(&n)).then_some(n)
}

/// A complex transform of `n` points stored as pairs, in place.
pub fn complex(t: &Tables, d: &mut [f64], n: usize, inverse: bool) {
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            d.swap(2 * i, 2 * j);
            d.swap(2 * i + 1, 2 * j + 1);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let (c, s) = t.turn(k, len);
                let s = if inverse { s } else { -s };
                let (i, j) = (start + k, start + k + half);
                let (xr, xi) = (d[2 * j], d[2 * j + 1]);
                let (tr, ti) = (xr * c - xi * s, xr * s + xi * c);
                d[2 * j] = d[2 * i] - tr;
                d[2 * j + 1] = d[2 * i + 1] - ti;
                d[2 * i] += tr;
                d[2 * i + 1] += ti;
            }
        }
        len <<= 1;
    }
}

/// `n` real values in, `n/2` complex values out: the first pair holds the DC and Nyquist bins.
pub fn real(t: &Tables, d: &mut [f64], n: usize) {
    let m = n / 2;
    complex(t, d, m, false);
    let (r0, i0) = (d[0], d[1]);
    d[0] = r0 + i0;
    d[1] = r0 - i0;
    for k in 1..=m / 2 {
        let (zr, zi) = (d[2 * k], d[2 * k + 1]);
        let (yr, yi) = (d[2 * (m - k)], d[2 * (m - k) + 1]);
        let (er, ei) = (0.5 * (zr + yr), 0.5 * (zi - yi));
        let (or, oi) = (0.5 * (zi + yi), -0.5 * (zr - yr));
        let (c, s) = t.turn(k, n);
        let (wr, wi) = (c, -s);
        let (pr, pi) = (wr * or - wi * oi, wr * oi + wi * or);
        d[2 * k] = er + pr;
        d[2 * k + 1] = ei + pi;
        d[2 * (m - k)] = er - pr;
        d[2 * (m - k) + 1] = -(ei - pi);
    }
}

/// The inverse of [`real`], times `n`.
pub fn real_inverse(t: &Tables, d: &mut [f64], n: usize) {
    let m = n / 2;
    let (x0, xm) = (d[0], d[1]);
    d[0] = x0 + xm;
    d[1] = x0 - xm;
    for k in 1..=m / 2 {
        let (ar, ai) = (d[2 * k], d[2 * k + 1]);
        let (br, bi) = (d[2 * (m - k)], -d[2 * (m - k) + 1]);
        let (er, ei) = (ar + br, ai + bi);
        let (dr, di) = (ar - br, ai - bi);
        let (c, s) = t.turn(k, n);
        let (or, oi) = (dr * c - di * s, dr * s + di * c);
        d[2 * k] = er - oi;
        d[2 * k + 1] = ei + or;
        d[2 * (m - k)] = er + oi;
        d[2 * (m - k) + 1] = -ei + or;
    }
    complex(t, d, m, true);
}

/// The MDCT of `n` values into the first `n/2`, using `work` for the input.
fn mdct(d: &mut [f64], work: &mut [f64], n: usize) {
    let h = n / 2;
    work[..n].copy_from_slice(&d[..n]);
    for (k, out) in d[..h].iter_mut().enumerate() {
        let step = std::f64::consts::PI / h as f64 * (k as f64 + 0.5);
        let (mut s, mut c) = (step * (0.5 + h as f64 / 2.0)).sin_cos();
        let (ds, dc) = step.sin_cos();
        let mut sum = 0.0;
        for x in &work[..n] {
            sum += x * c;
            (c, s) = (c * dc - s * ds, s * dc + c * ds);
        }
        *out = sum;
    }
}

/// The inverse MDCT of `n/2` values into `n`.
fn imdct(d: &mut [f64], work: &mut [f64], n: usize) {
    let h = n / 2;
    work[..h].copy_from_slice(&d[..h]);
    d[..n].fill(0.0);
    for (k, x) in work[..h].iter().enumerate() {
        let step = std::f64::consts::PI / h as f64 * (k as f64 + 0.5);
        let (mut s, mut c) = (step * (0.5 + h as f64 / 2.0)).sin_cos();
        let (ds, dc) = step.sin_cos();
        for y in &mut d[..n] {
            *y += x * c;
            (c, s) = (c * dc - s * ds, s * dc + c * ds);
        }
    }
}

pub fn call(m: &mut Machine, e: Ext, a: f64, b: f64, c: f64) -> f64 {
    let Some(t) = m.fft else { return 0.0 };
    match e {
        Ext::ConvolveC => {
            let r = m.span(a, 2.0 * c);
            let s = m.span(b, 2.0 * c);
            let n = r.len().min(s.len()) / 2;
            for k in 0..n {
                let (xr, xi) = (m.ram[r.start + 2 * k], m.ram[r.start + 2 * k + 1]);
                let (yr, yi) = (m.ram[s.start + 2 * k], m.ram[s.start + 2 * k + 1]);
                m.ram[r.start + 2 * k] = xr * yr - xi * yi;
                m.ram[r.start + 2 * k + 1] = xr * yi + xi * yr;
            }
            a
        }
        Ext::FftPermute => a,
        _ => {
            let Some(n) = valid(b) else { return a };
            let len = match e {
                Ext::Fft | Ext::Ifft => 2 * n,
                _ => n,
            };
            let r = m.span(a, len as f64);
            if r.len() < len {
                return a;
            }
            let d = &mut m.ram[r];
            match e {
                Ext::Fft => complex(t, d, n, false),
                Ext::Ifft => complex(t, d, n, true),
                Ext::FftReal if n >= 4 => real(t, d, n),
                Ext::IfftReal if n >= 4 => real_inverse(t, d, n),
                Ext::Mdct if m.work.len() >= n && n >= 4 => mdct(d, &mut m.work, n),
                Ext::Imdct if m.work.len() >= n && n >= 4 => imdct(d, &mut m.work, n),
                _ => {}
            }
            a
        }
    }
}
