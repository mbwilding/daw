//! `fft`, `ifft`, their real forms, `convolve_c` and the MDCT, over the effect's memory. The
//! transforms are a port of WDL's `fft.c` (Cockos, after D. J. Bernstein's djbfft), so bins
//! come out in the same permuted order as in the host, and `fft_permute` and `fft_ipermute`
//! convert to and from natural order as they do there. Neither direction scales: a complex
//! round trip multiplies by the size, and `fft_real` doubles every bin.

use crate::run::{Ext, Machine};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// The largest transform, in complex points for `fft` and real ones for `fft_real`.
pub const MAX: usize = 32768;
const MAX_BITS: u32 = 15;
/// Memory is in blocks of this many slots, and a transform can't cross from one to the next.
const BLOCK: usize = 65536;

/// WDL's twiddle tables, each by its transform's size, and where each bin of a transform lands.
pub struct Tables {
    d: [Box<[(f64, f64)]>; 12],
    perm: Box<[u32]>,
}

/// The tables, made once on first use. Not for the audio thread.
pub fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut d: [Box<[(f64, f64)]>; 12] = Default::default();
        let lens = [3, 7, 15, 31, 63, 127, 127, 255, 511, 1023, 2047, 4095];
        for (k, &len) in lens.iter().enumerate() {
            let full = k < 6;
            let div = PI * 0.25 / (len + 1) as f64 * if full { 2.0 } else { 1.0 };
            let made: Vec<(f64, f64)> = (0..len).map(|x| if x & 1 == 0 || k == 0 { (((x + 1) as f64 * div).cos(), ((x + 1) as f64 * div).sin()) } else { d[k - 1][x >> 1] }).collect();
            d[k] = made.into_boxed_slice();
        }
        let mut perm = vec![0u32; 2 << MAX_BITS];
        let mut offs = 0;
        let mut n = 2;
        while n <= MAX {
            perm[offs] = 0;
            for i in 1..n {
                let j = freq(i as u32, n as u32) as usize;
                perm[offs + n - j] = i as u32;
            }
            offs += n;
            n *= 2;
        }
        Tables { d, perm: perm.into_boxed_slice() }
    })
}

fn freq(i: u32, n: u32) -> u32 {
    if n <= 2 {
        return i;
    }
    let mut m = n >> 1;
    if i < m {
        return freq(i, m) << 1;
    }
    let i = i - m;
    m >>= 1;
    if i < m {
        return (freq(i, m) << 2) + 1;
    }
    ((freq(i - m, m) << 2).wrapping_sub(1)) & (n - 1)
}

impl Tables {
    /// Where bin `k` of an `n` point transform is stored, as `WDL_fft_permute`.
    #[cfg(test)]
    pub fn permute(&self, n: usize, k: usize) -> usize {
        self.perm[n + k - 2] as usize
    }

    fn tab(&self, n: usize) -> &[u32] {
        &self.perm[n - 2..2 * n - 2]
    }

    fn d(&self, n: usize) -> &[(f64, f64)] {
        &self.d[n.trailing_zeros() as usize - 4]
    }

    fn sqrthalf(&self) -> f64 {
        self.d[0][1].0
    }
}

/// A complex view of the memory: point `i` is `d[2i]` and `d[2i + 1]`.
struct Cx<'a>(&'a mut [f64]);

impl Cx<'_> {
    #[inline(always)]
    fn re(&self, i: usize) -> f64 {
        self.0[2 * i]
    }
    #[inline(always)]
    fn im(&self, i: usize) -> f64 {
        self.0[2 * i + 1]
    }
    #[inline(always)]
    fn set_re(&mut self, i: usize, v: f64) {
        self.0[2 * i] = v;
    }
    #[inline(always)]
    fn set_im(&mut self, i: usize, v: f64) {
        self.0[2 * i + 1] = v;
    }
}

#[inline(always)]
fn transform(a: &mut Cx, i: [usize; 4], wre: f64, wim: f64) {
    let [a0, a1, a2, a3] = i;
    let mut t6 = a.re(a2);
    let mut t1 = a.re(a0) - t6;
    t6 += a.re(a0);
    a.set_re(a0, t6);
    let mut t3 = a.im(a3);
    let mut t4 = a.im(a1) - t3;
    let mut t8 = t1 - t4;
    t1 += t4;
    t3 += a.im(a1);
    a.set_im(a1, t3);
    let mut t5 = wre;
    let mut t7 = t8 * t5;
    t4 = t1 * t5;
    t8 *= wim;
    let mut t2 = a.re(a3);
    t3 = a.re(a1) - t2;
    t2 += a.re(a1);
    a.set_re(a1, t2);
    t1 *= wim;
    t6 = a.im(a2);
    t2 = a.im(a0) - t6;
    t6 += a.im(a0);
    a.set_im(a0, t6);
    t6 = t2 + t3;
    t2 -= t3;
    t3 = t6 * wim;
    t7 -= t3;
    a.set_re(a2, t7);
    t6 *= t5;
    t6 += t8;
    a.set_im(a2, t6);
    t5 *= t2;
    t5 -= t1;
    a.set_im(a3, t5);
    t2 *= wim;
    t4 += t2;
    a.set_re(a3, t4);
}

#[inline(always)]
fn transform_half(a: &mut Cx, i: [usize; 4], sqrthalf: f64) {
    let [a0, a1, a2, a3] = i;
    let mut t1 = a.re(a2);
    let mut t5 = a.re(a0) - t1;
    t1 += a.re(a0);
    a.set_re(a0, t1);
    let mut t4 = a.im(a3);
    let mut t8 = a.im(a1) - t4;
    t1 = t5 - t8;
    t5 += t8;
    t4 += a.im(a1);
    a.set_im(a1, t4);
    let mut t3 = a.re(a3);
    let mut t7 = a.re(a1) - t3;
    t3 += a.re(a1);
    a.set_re(a1, t3);
    t8 = a.im(a2);
    let mut t6 = a.im(a0) - t8;
    let mut t2 = t6 + t7;
    t6 -= t7;
    t8 += a.im(a0);
    a.set_im(a0, t8);
    t4 = t6 + t5;
    t3 = sqrthalf;
    t4 *= t3;
    a.set_re(a3, t4);
    t6 -= t5;
    t6 *= t3;
    a.set_im(a3, t6);
    t7 = t1 - t2;
    t7 *= t3;
    a.set_re(a2, t7);
    t2 += t1;
    t2 *= t3;
    a.set_im(a2, t2);
}

#[inline(always)]
fn transform_zero(a: &mut Cx, i: [usize; 4]) {
    let [a0, a1, a2, a3] = i;
    let mut t5 = a.re(a2);
    let mut t1 = a.re(a0) - t5;
    t5 += a.re(a0);
    a.set_re(a0, t5);
    let mut t8 = a.im(a3);
    let t4 = a.im(a1) - t8;
    let mut t7 = a.re(a3);
    let mut t6 = t1 - t4;
    a.set_re(a2, t6);
    t1 += t4;
    a.set_re(a3, t1);
    t8 += a.im(a1);
    a.set_im(a1, t8);
    let t3 = a.re(a1) - t7;
    t7 += a.re(a1);
    a.set_re(a1, t7);
    t6 = a.im(a2);
    let mut t2 = a.im(a0) - t6;
    t7 = t2 + t3;
    a.set_im(a2, t7);
    t2 -= t3;
    a.set_im(a3, t2);
    t6 += a.im(a0);
    a.set_im(a0, t6);
}

#[inline(always)]
fn untransform(a: &mut Cx, i: [usize; 4], wre: f64, wim: f64) {
    let [a0, a1, a2, a3] = i;
    let mut t6 = wre;
    let mut t1 = a.re(a2);
    t1 *= t6;
    let mut t8 = wim;
    let mut t3 = a.im(a2);
    t3 *= t8;
    let mut t2 = a.im(a2);
    let mut t4 = a.re(a2);
    let mut t5 = a.re(a3);
    t5 *= t6;
    let mut t7 = a.im(a3);
    t1 += t3;
    t7 *= t8;
    t5 -= t7;
    t3 = t5 + t1;
    t5 -= t1;
    t2 *= t6;
    t6 *= a.im(a3);
    t4 *= t8;
    t2 -= t4;
    t8 *= a.re(a3);
    t6 += t8;
    t1 = a.re(a0) - t3;
    t3 += a.re(a0);
    a.set_re(a0, t3);
    t7 = a.im(a1) - t5;
    t5 += a.im(a1);
    a.set_im(a1, t5);
    t4 = t2 - t6;
    t6 += t2;
    t8 = a.re(a1) - t4;
    t4 += a.re(a1);
    a.set_re(a1, t4);
    t2 = a.im(a0) - t6;
    t6 += a.im(a0);
    a.set_im(a0, t6);
    a.set_re(a2, t1);
    a.set_im(a3, t7);
    a.set_re(a3, t8);
    a.set_im(a2, t2);
}

#[inline(always)]
fn untransform_half(a: &mut Cx, i: [usize; 4], sqrthalf: f64) {
    let [a0, a1, a2, a3] = i;
    let t6 = sqrthalf;
    let mut t1 = a.re(a2);
    let mut t2 = a.im(a2) - t1;
    t2 *= t6;
    t1 += a.im(a2);
    t1 *= t6;
    let mut t4 = a.im(a3);
    let mut t3 = a.re(a3) - t4;
    t3 *= t6;
    t4 += a.re(a3);
    t4 *= t6;
    let mut t8 = t3 - t1;
    let mut t7 = t2 - t4;
    t1 += t3;
    t2 += t4;
    t4 = a.im(a1) - t8;
    a.set_im(a3, t4);
    t8 += a.im(a1);
    a.set_im(a1, t8);
    t3 = a.re(a1) - t7;
    a.set_re(a3, t3);
    t7 += a.re(a1);
    a.set_re(a1, t7);
    let t5 = a.re(a0) - t1;
    a.set_re(a2, t5);
    t1 += a.re(a0);
    a.set_re(a0, t1);
    let t6 = a.im(a0) - t2;
    a.set_im(a2, t6);
    t2 += a.im(a0);
    a.set_im(a0, t2);
}

#[inline(always)]
fn untransform_zero(a: &mut Cx, i: [usize; 4]) {
    let [a0, a1, a2, a3] = i;
    let mut t2 = a.im(a3);
    let mut t3 = a.im(a2) - t2;
    t2 += a.im(a2);
    let mut t1 = a.re(a2);
    let mut t4 = a.re(a3) - t1;
    t1 += a.re(a3);
    let t5 = a.re(a0) - t1;
    a.set_re(a2, t5);
    let t6 = a.im(a0) - t2;
    a.set_im(a2, t6);
    let t7 = a.re(a1) - t3;
    a.set_re(a3, t7);
    let t8 = a.im(a1) - t4;
    a.set_im(a3, t8);
    t1 += a.re(a0);
    a.set_re(a0, t1);
    t2 += a.im(a0);
    a.set_im(a0, t2);
    t3 += a.re(a1);
    a.set_re(a1, t3);
    t4 += a.im(a1);
    a.set_im(a1, t4);
}

fn c2(a: &mut Cx, o: usize) {
    let t1 = a.re(o + 1);
    a.set_re(o + 1, a.re(o) - t1);
    a.set_re(o, a.re(o) + t1);
    let t1 = a.im(o + 1);
    a.set_im(o + 1, a.im(o) - t1);
    a.set_im(o, a.im(o) + t1);
}

fn c4(a: &mut Cx, o: usize) {
    let mut t5 = a.re(o + 2);
    let mut t1 = a.re(o) - t5;
    let mut t7 = a.re(o + 3);
    t5 += a.re(o);
    let t3 = a.re(o + 1) - t7;
    t7 += a.re(o + 1);
    let t8 = t5 + t7;
    a.set_re(o, t8);
    t5 -= t7;
    a.set_re(o + 1, t5);
    let mut t6 = a.im(o + 2);
    let mut t2 = a.im(o) - t6;
    t6 += a.im(o);
    t5 = a.im(o + 3);
    a.set_im(o + 2, t2 + t3);
    t2 -= t3;
    a.set_im(o + 3, t2);
    let t4 = a.im(o + 1) - t5;
    a.set_re(o + 3, t1 + t4);
    t1 -= t4;
    a.set_re(o + 2, t1);
    t5 += a.im(o + 1);
    a.set_im(o, t6 + t5);
    t6 -= t5;
    a.set_im(o + 1, t6);
}

fn c8(a: &mut Cx, o: usize, sqrthalf: f64) {
    let r = |i: usize| o + i;
    let mut t7 = a.im(r(4));
    let mut t4 = a.im(r(0)) - t7;
    t7 += a.im(r(0));
    a.set_im(r(0), t7);
    let mut t8 = a.re(r(6));
    let mut t5 = a.re(r(2)) - t8;
    t8 += a.re(r(2));
    a.set_re(r(2), t8);
    t7 = a.im(r(6));
    a.set_im(r(6), t4 - t5);
    t4 += t5;
    a.set_im(r(4), t4);
    let mut t6 = a.im(r(2)) - t7;
    t7 += a.im(r(2));
    a.set_im(r(2), t7);
    t8 = a.re(r(4));
    let mut t3 = a.re(r(0)) - t8;
    t8 += a.re(r(0));
    a.set_re(r(0), t8);
    a.set_re(r(4), t3 - t6);
    t3 += t6;
    a.set_re(r(6), t3);
    t7 = a.re(r(5));
    t3 = a.re(r(1)) - t7;
    t7 += a.re(r(1));
    a.set_re(r(1), t7);
    t8 = a.im(r(7));
    t6 = a.im(r(3)) - t8;
    t8 += a.im(r(3));
    a.set_im(r(3), t8);
    let mut t1 = t3 - t6;
    t3 += t6;
    t7 = a.im(r(5));
    t4 = a.im(r(1)) - t7;
    t7 += a.im(r(1));
    a.set_im(r(1), t7);
    t8 = a.re(r(7));
    t5 = a.re(r(3)) - t8;
    t8 += a.re(r(3));
    a.set_re(r(3), t8);
    let mut t2 = t4 - t5;
    t4 += t5;
    t6 = t1 - t4;
    t8 = sqrthalf;
    t6 *= t8;
    a.set_re(r(5), a.re(r(4)) - t6);
    t1 += t4;
    t1 *= t8;
    a.set_im(r(5), a.im(r(4)) - t1);
    t6 += a.re(r(4));
    a.set_re(r(4), t6);
    t1 += a.im(r(4));
    a.set_im(r(4), t1);
    t5 = t2 - t3;
    t5 *= t8;
    a.set_im(r(7), a.im(r(6)) - t5);
    t2 += t3;
    t2 *= t8;
    a.set_re(r(7), a.re(r(6)) - t2);
    t2 += a.re(r(6));
    a.set_re(r(6), t2);
    t5 += a.im(r(6));
    a.set_im(r(6), t5);
    c4(a, o);
}

fn c16(a: &mut Cx, o: usize, t: &Tables) {
    let (w, h) = (t.d(16)[0], t.sqrthalf());
    transform_zero(a, [o, o + 4, o + 8, o + 12]);
    transform(a, [o + 1, o + 5, o + 9, o + 13], w.0, w.1);
    transform_half(a, [o + 2, o + 6, o + 10, o + 14], h);
    transform(a, [o + 3, o + 7, o + 11, o + 15], w.1, w.0);
    c4(a, o + 8);
    c4(a, o + 12);
    c8(a, o, h);
}

/// `a[0..8n]` with twiddles `w[0..2n-1]`, for transforms up to 512 points.
fn cpass(a: &mut Cx, o: usize, w: &[(f64, f64)], n: usize) {
    let (mut p0, mut p1, mut p2, mut p3) = (o, o + 2 * n, o + 4 * n, o + 6 * n);
    let mut wi = 0;
    transform_zero(a, [p0, p1, p2, p3]);
    transform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[0].0, w[0].1);
    let mut k = n - 1;
    loop {
        transform(a, [p0 + 2, p1 + 2, p2 + 2, p3 + 2], w[wi + 1].0, w[wi + 1].1);
        transform(a, [p0 + 3, p1 + 3, p2 + 3, p3 + 3], w[wi + 2].0, w[wi + 2].1);
        k -= 1;
        if k == 0 {
            break;
        }
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi += 2;
    }
}

/// `a[0..8n]` with twiddles `w[0..n-1]`, for transforms of 1024 points and up.
fn cpassbig(a: &mut Cx, o: usize, w: &[(f64, f64)], n: usize, h: f64) {
    let (mut p0, mut p1, mut p2, mut p3) = (o, o + 2 * n, o + 4 * n, o + 6 * n);
    transform_zero(a, [p0, p1, p2, p3]);
    transform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[0].0, w[0].1);
    p0 += 2;
    p1 += 2;
    p2 += 2;
    p3 += 2;
    let mut wi = 0usize;
    let mut k = n - 2;
    loop {
        transform(a, [p0, p1, p2, p3], w[wi + 1].0, w[wi + 1].1);
        transform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi + 2].0, w[wi + 2].1);
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi += 2;
        k -= 2;
        if k == 0 {
            break;
        }
    }
    transform_half(a, [p0, p1, p2, p3], h);
    transform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi].1, w[wi].0);
    p0 += 2;
    p1 += 2;
    p2 += 2;
    p3 += 2;
    k = n - 2;
    loop {
        transform(a, [p0, p1, p2, p3], w[wi - 1].1, w[wi - 1].0);
        transform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi - 2].1, w[wi - 2].0);
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi -= 2;
        k -= 2;
        if k == 0 {
            break;
        }
    }
}

fn forward(a: &mut Cx, o: usize, n: usize, t: &Tables) {
    match n {
        2 => c2(a, o),
        4 => c4(a, o),
        8 => c8(a, o, t.sqrthalf()),
        16 => c16(a, o, t),
        _ => {
            if n <= 512 {
                cpass(a, o, t.d(n), n / 8);
            } else {
                cpassbig(a, o, t.d(n), n / 8, t.sqrthalf());
            }
            forward(a, o + n / 2, n / 4, t);
            forward(a, o + 3 * n / 4, n / 4, t);
            forward(a, o, n / 2, t);
        }
    }
}

fn u4(a: &mut Cx, o: usize) {
    let mut t1 = a.re(o + 1);
    let mut t3 = a.re(o) - t1;
    let mut t6 = a.re(o + 2);
    t1 += a.re(o);
    let t8 = a.re(o + 3) - t6;
    t6 += a.re(o + 3);
    a.set_re(o, t1 + t6);
    t1 -= t6;
    a.set_re(o + 2, t1);
    let mut t2 = a.im(o + 1);
    let mut t4 = a.im(o) - t2;
    t2 += a.im(o);
    let mut t5 = a.im(o + 3);
    a.set_im(o + 1, t4 + t8);
    t4 -= t8;
    a.set_im(o + 3, t4);
    let t7 = a.im(o + 2) - t5;
    t5 += a.im(o + 2);
    a.set_re(o + 1, t3 + t7);
    t3 -= t7;
    a.set_re(o + 3, t3);
    a.set_im(o, t2 + t5);
    t2 -= t5;
    a.set_im(o + 2, t2);
}

fn u8(a: &mut Cx, o: usize, sqrthalf: f64) {
    let r = |i: usize| o + i;
    u4(a, o);
    let mut t1 = a.re(r(5));
    a.set_re(r(5), a.re(r(4)) - t1);
    t1 += a.re(r(4));
    let mut t3 = a.re(r(7));
    a.set_re(r(7), a.re(r(6)) - t3);
    t3 += a.re(r(6));
    let mut t8 = t3 - t1;
    t1 += t3;
    let mut t6 = a.im(r(2)) - t8;
    t8 += a.im(r(2));
    a.set_im(r(2), t8);
    let mut t5 = a.re(r(0)) - t1;
    a.set_re(r(4), t5);
    t1 += a.re(r(0));
    a.set_re(r(0), t1);
    let mut t2 = a.im(r(5));
    a.set_im(r(5), a.im(r(4)) - t2);
    t2 += a.im(r(4));
    let mut t4 = a.im(r(7));
    a.set_im(r(7), a.im(r(6)) - t4);
    t4 += a.im(r(6));
    a.set_im(r(6), t6);
    let mut t7 = t2 - t4;
    t2 += t4;
    t3 = a.re(r(2)) - t7;
    a.set_re(r(6), t3);
    t7 += a.re(r(2));
    a.set_re(r(2), t7);
    t6 = a.im(r(0)) - t2;
    a.set_im(r(4), t6);
    t2 += a.im(r(0));
    a.set_im(r(0), t2);
    t6 = sqrthalf;
    t1 = a.re(r(5));
    t2 = a.im(r(5)) - t1;
    t2 *= t6;
    t1 += a.im(r(5));
    t1 *= t6;
    t4 = a.im(r(7));
    t3 = a.re(r(7)) - t4;
    t3 *= t6;
    t4 += a.re(r(7));
    t4 *= t6;
    t8 = t3 - t1;
    t1 += t3;
    t7 = t2 - t4;
    t2 += t4;
    t4 = a.im(r(3)) - t8;
    a.set_im(r(7), t4);
    t5 = a.re(r(1)) - t1;
    a.set_re(r(5), t5);
    t3 = a.re(r(3)) - t7;
    a.set_re(r(7), t3);
    t6 = a.im(r(1)) - t2;
    a.set_im(r(5), t6);
    t8 += a.im(r(3));
    a.set_im(r(3), t8);
    t1 += a.re(r(1));
    a.set_re(r(1), t1);
    t7 += a.re(r(3));
    a.set_re(r(3), t7);
    t2 += a.im(r(1));
    a.set_im(r(1), t2);
}

fn u16(a: &mut Cx, o: usize, t: &Tables) {
    let (w, h) = (t.d(16)[0], t.sqrthalf());
    u8(a, o, h);
    u4(a, o + 8);
    u4(a, o + 12);
    untransform_zero(a, [o, o + 4, o + 8, o + 12]);
    untransform_half(a, [o + 2, o + 6, o + 10, o + 14], h);
    untransform(a, [o + 1, o + 5, o + 9, o + 13], w.0, w.1);
    untransform(a, [o + 3, o + 7, o + 11, o + 15], w.1, w.0);
}

fn upass(a: &mut Cx, o: usize, w: &[(f64, f64)], n: usize) {
    let (mut p0, mut p1, mut p2, mut p3) = (o, o + 2 * n, o + 4 * n, o + 6 * n);
    let mut wi = 0;
    untransform_zero(a, [p0, p1, p2, p3]);
    untransform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[0].0, w[0].1);
    let mut k = n - 1;
    loop {
        untransform(a, [p0 + 2, p1 + 2, p2 + 2, p3 + 2], w[wi + 1].0, w[wi + 1].1);
        untransform(a, [p0 + 3, p1 + 3, p2 + 3, p3 + 3], w[wi + 2].0, w[wi + 2].1);
        k -= 1;
        if k == 0 {
            break;
        }
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi += 2;
    }
}

fn upassbig(a: &mut Cx, o: usize, w: &[(f64, f64)], n: usize, h: f64) {
    let (mut p0, mut p1, mut p2, mut p3) = (o, o + 2 * n, o + 4 * n, o + 6 * n);
    untransform_zero(a, [p0, p1, p2, p3]);
    untransform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[0].0, w[0].1);
    p0 += 2;
    p1 += 2;
    p2 += 2;
    p3 += 2;
    let mut wi = 0usize;
    let mut k = n - 2;
    loop {
        untransform(a, [p0, p1, p2, p3], w[wi + 1].0, w[wi + 1].1);
        untransform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi + 2].0, w[wi + 2].1);
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi += 2;
        k -= 2;
        if k == 0 {
            break;
        }
    }
    untransform_half(a, [p0, p1, p2, p3], h);
    untransform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi].1, w[wi].0);
    p0 += 2;
    p1 += 2;
    p2 += 2;
    p3 += 2;
    k = n - 2;
    loop {
        untransform(a, [p0, p1, p2, p3], w[wi - 1].1, w[wi - 1].0);
        untransform(a, [p0 + 1, p1 + 1, p2 + 1, p3 + 1], w[wi - 2].1, w[wi - 2].0);
        p0 += 2;
        p1 += 2;
        p2 += 2;
        p3 += 2;
        wi -= 2;
        k -= 2;
        if k == 0 {
            break;
        }
    }
}

fn inverse(a: &mut Cx, o: usize, n: usize, t: &Tables) {
    match n {
        2 => c2(a, o),
        4 => u4(a, o),
        8 => u8(a, o, t.sqrthalf()),
        16 => u16(a, o, t),
        _ => {
            inverse(a, o, n / 2, t);
            inverse(a, o + n / 2, n / 4, t);
            inverse(a, o + 3 * n / 4, n / 4, t);
            if n <= 512 {
                upass(a, o, t.d(n), n / 8);
            } else {
                upassbig(a, o, t.d(n), n / 8, t.sqrthalf());
            }
        }
    }
}

/// A complex transform of `n` points stored as pairs, in place: `WDL_fft`. The forward one
/// leaves bin `k` at [`Tables::permute`]`(n, k)`, and the inverse takes them from there.
pub fn complex(t: &Tables, d: &mut [f64], n: usize, inverse_: bool) {
    let mut a = Cx(&mut d[..2 * n]);
    if inverse_ { inverse(&mut a, 0, n, t) } else { forward(&mut a, 0, n, t) }
}

/// `n` real values in, `n/2` complex values out in the permuted order of an `n/2` point
/// transform, each twice the plain DFT's, with the first pair holding the DC and Nyquist
/// bins: `WDL_real_fft`. The inverse takes that back to `n` values, times `n`.
pub fn real(t: &Tables, d: &mut [f64], n: usize, inv: bool) {
    let half = n / 2;
    let (quart, eighth) = (half / 2, half / 4);
    let perm = t.tab(half);
    let w = t.d(n);
    if !inv {
        complex(t, d, half, false);
        let (a, b) = (d[0], d[1]);
        d[0] = (a + b) * 2.0;
        d[1] = (a - b) * 2.0;
    } else {
        let (a, b) = (d[0], d[1]);
        d[0] = a + b;
        d[1] = a - b;
    }
    let mut i = 1;
    while i < quart {
        let p = perm[i] as usize;
        let q = perm[half - i] as usize;
        let (mut twr, twi) = if i < eighth {
            w[i - 1]
        } else if i > eighth {
            let (re, im) = w[quart - i - 1];
            (im, re)
        } else {
            (t.sqrthalf(), t.sqrthalf())
        };
        if !inv {
            twr = -twr;
        }
        let (pr, pi, qr, qi) = (d[2 * p], d[2 * p + 1], d[2 * q], d[2 * q + 1]);
        let (sr, si, dr, di) = (pr + qr, pi + qi, pr - qr, pi - qi);
        let tw1 = twr * si + twi * dr;
        let tw2 = twi * si - twr * dr;
        d[2 * p] = sr - tw1;
        d[2 * p + 1] = di - tw2;
        d[2 * q] = sr + tw1;
        d[2 * q + 1] = -(di + tw2);
        i += 1;
    }
    let p = perm[i] as usize;
    d[2 * p] *= 2.0;
    d[2 * p + 1] *= -2.0;
    if inv {
        complex(t, d, half, true);
    }
}

/// Cycle leaders for reordering each size in place, from EEL2's `eel_fft.h`.
fn leaders(bits: u32) -> &'static [u32] {
    match bits {
        2 | 3 | 5 => &[1],
        4 => &[1, 3],
        6 => &[1, 3, 9],
        7 => &[1, 3, 4, 9, 14],
        8 => &[1, 3, 6, 12, 13, 14, 19],
        9 => &[1, 4, 7, 9, 18, 50, 115],
        10 => &[1, 3, 4, 25, 26, 77, 79],
        11 => &[1, 58, 59, 106, 135, 206, 210, 212],
        12 => &[1, 3, 12, 25, 54, 221, 313, 431, 453],
        13 => &[1, 12, 18, 26, 30, 100, 101, 106, 113, 144, 150, 237, 244, 247, 386, 468, 513, 1210, 4839],
        14 => &[1, 3, 6, 24, 1219],
        15 => &[1, 3, 4, 7, 13, 18, 31, 64, 113, 145, 203, 246, 594, 956, 1871, 2439, 4959, 19175],
        _ => &[],
    }
}

/// Reorder `n` complex points in place: `natural` brings permuted bins into natural order, as
/// `fft_permute` does, and otherwise back, as `fft_ipermute`.
pub fn reorder(t: &Tables, d: &mut [f64], n: usize, natural: bool) {
    let tab = t.tab(n);
    for &s in leaders(n.trailing_zeros()) {
        let s = s as usize;
        if natural {
            let (sr, si) = (d[2 * s], d[2 * s + 1]);
            let mut l = s;
            loop {
                let i = tab[l] as usize;
                if i == s {
                    break;
                }
                d[2 * l] = d[2 * i];
                d[2 * l + 1] = d[2 * i + 1];
                l = i;
            }
            d[2 * l] = sr;
            d[2 * l + 1] = si;
        } else {
            let mut a = (d[2 * s], d[2 * s + 1]);
            let mut i = s;
            loop {
                i = tab[i] as usize;
                if i == s {
                    break;
                }
                let next = (d[2 * i], d[2 * i + 1]);
                d[2 * i] = a.0;
                d[2 * i + 1] = a.1;
                a = next;
            }
            d[2 * s] = a.0;
            d[2 * s + 1] = a.1;
        }
    }
}

/// The MDCT of `n` values into the first `n/2`, using `work` for the input.
fn mdct(d: &mut [f64], work: &mut [f64], n: usize) {
    let h = n / 2;
    work[..n].copy_from_slice(&d[..n]);
    for (k, out) in d[..h].iter_mut().enumerate() {
        let step = PI / h as f64 * (k as f64 + 0.5);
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
        let step = PI / h as f64 * (k as f64 + 0.5);
        let (mut s, mut c) = (step * (0.5 + h as f64 / 2.0)).sin_cos();
        let (ds, dc) = step.sin_cos();
        for y in &mut d[..n] {
            *y += x * c;
            (c, s) = (c * dc - s * ds, s * dc + c * ds);
        }
    }
}

/// The size EEL2 takes from a length: the power of two at or below it, up to [`MAX`].
fn bits(len: f64) -> u32 {
    let mut l = (len + 0.0001) as i64;
    let mut b = 0;
    while l > 1 && b < MAX_BITS {
        b += 1;
        l >>= 1;
    }
    b
}

/// The memory at `start` for `len` slots, when it's there and within one block.
fn within(m: &Machine, start: f64, len: usize) -> Option<std::ops::Range<usize>> {
    let s = (start + 0.0001) as i64;
    if s < 0 {
        return None;
    }
    let s = s as usize;
    (s / BLOCK == (s + len - 1) / BLOCK && s + len <= m.ram.len()).then_some(s..s + len)
}

pub fn call(m: &mut Machine, e: Ext, a: f64, b: f64, c: f64) -> f64 {
    let Some(t) = m.fft else { return a };
    match e {
        Ext::ConvolveC => {
            let n = ((c + 0.0001) as i64).max(0) as usize & !1;
            if n < 2 || 2 * n > BLOCK {
                return a;
            }
            let (Some(r), Some(s)) = (within(m, a, 2 * n), within(m, b, 2 * n)) else { return a };
            for k in 0..n {
                let (xr, xi) = (m.ram[r.start + 2 * k], m.ram[r.start + 2 * k + 1]);
                let (yr, yi) = (m.ram[s.start + 2 * k], m.ram[s.start + 2 * k + 1]);
                m.ram[r.start + 2 * k] = xr * yr - xi * yi;
                m.ram[r.start + 2 * k + 1] = xi * yr + xr * yi;
            }
            a
        }
        Ext::FftPermute | Ext::FftIpermute => {
            let bits = bits(b);
            if bits < 3 {
                return a;
            }
            let n = 1usize << bits;
            if let Some(r) = within(m, a, 2 * n) {
                reorder(t, &mut m.ram[r], n, e == Ext::FftPermute);
            }
            a
        }
        Ext::Fft | Ext::Ifft | Ext::FftReal | Ext::IfftReal => {
            let bits = bits(b);
            if bits < 4 {
                return a;
            }
            let n = 1usize << bits;
            let len = if matches!(e, Ext::Fft | Ext::Ifft) { 2 * n } else { n };
            let Some(r) = within(m, a, len) else { return a };
            let d = &mut m.ram[r];
            match e {
                Ext::Fft => complex(t, d, n, false),
                Ext::Ifft => complex(t, d, n, true),
                Ext::FftReal => real(t, d, n, false),
                _ => real(t, d, n, true),
            }
            a
        }
        _ => {
            let n = b as usize;
            if !(n.is_power_of_two() && (4..=MAX).contains(&n)) || m.work.len() < n {
                return a;
            }
            let r = m.span(a, n as f64);
            if r.len() < n {
                return a;
            }
            let d = &mut m.ram[r];
            if e == Ext::Mdct { mdct(d, &mut m.work, n) } else { imdct(d, &mut m.work, n) }
            a
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(n: usize) -> Vec<f64> {
        (0..n).map(|i| ((i as f64) * 0.7 + 0.3).sin() * 0.5 + ((i * i) as f64 * 0.13).cos() * 0.25 + (i % 3) as f64 * 0.1).collect()
    }

    /// The plain DFT of `n` complex points, `sign` -1 for forward.
    fn dft(x: &[f64], n: usize, sign: f64) -> Vec<(f64, f64)> {
        (0..n)
            .map(|k| {
                (0..n).fold((0.0, 0.0), |(r, i), t| {
                    let a = sign * 2.0 * PI * ((k * t) % n) as f64 / n as f64;
                    let (s, c) = a.sin_cos();
                    (r + x[2 * t] * c - x[2 * t + 1] * s, i + x[2 * t] * s + x[2 * t + 1] * c)
                })
            })
            .collect()
    }

    fn worst(a: impl Iterator<Item = f64>) -> f64 {
        a.fold(0.0, f64::max)
    }

    #[test]
    fn bins_land_where_wdl_puts_them() {
        let t = tables();
        for n in [16usize, 32, 64, 128, 256, 512, 1024, 2048, 4096] {
            let x = input(2 * n);
            let mut d = x.clone();
            complex(t, &mut d, n, false);
            let want = dft(&x, n, -1.0);
            let err = worst((0..n).map(|k| {
                let p = t.permute(n, k);
                (d[2 * p] - want[k].0).abs().max((d[2 * p + 1] - want[k].1).abs())
            }));
            assert!(err < 1e-9 * n as f64, "{n}: {err}");
            let mut natural = d.clone();
            reorder(t, &mut natural, n, true);
            assert!(worst((0..n).map(|k| (natural[2 * k] - want[k].0).abs().max((natural[2 * k + 1] - want[k].1).abs()))) < 1e-9 * n as f64);
            reorder(t, &mut natural, n, false);
            assert_eq!(natural, d, "{n}: ipermute undoes permute");
        }
    }

    #[test]
    fn the_inverse_takes_permuted_bins_back() {
        let t = tables();
        let mut n = 16;
        while n <= MAX {
            let x = input(2 * n);
            let mut d = x.clone();
            complex(t, &mut d, n, false);
            complex(t, &mut d, n, true);
            let err = worst(d.iter().zip(&x).map(|(a, b)| (a / n as f64 - b).abs()));
            assert!(err < 1e-12, "{n}: {err}");
            n *= 2;
        }
    }

    #[test]
    fn real_bins_are_doubled_and_permuted_by_half_the_size() {
        let t = tables();
        let mut n = 16;
        while n <= MAX {
            let r = input(n);
            let mut d = r.clone();
            real(t, &mut d, n, false);
            let h = n / 2;
            if n <= 2048 {
                let want = dft(&r.iter().flat_map(|v| [*v, 0.0]).collect::<Vec<_>>(), n, -1.0);
                assert!((d[0] - 2.0 * want[0].0).abs() < 1e-9 && (d[1] - 2.0 * want[h].0).abs() < 1e-9, "{n}: DC and Nyquist share the first pair");
                let err = worst((1..h).map(|k| {
                    let p = t.permute(h, k);
                    (d[2 * p] - 2.0 * want[k].0).abs().max((d[2 * p + 1] - 2.0 * want[k].1).abs())
                }));
                assert!(err < 1e-9 * n as f64, "{n}: {err}");
            }
            real(t, &mut d, n, true);
            let err = worst(d.iter().zip(&r).map(|(a, b)| (a / (2 * n) as f64 - b).abs()));
            assert!(err < 1e-12, "{n}: a round trip is 2n times: {err}");
            n *= 2;
        }
    }

    #[test]
    fn the_permutation_is_wdls() {
        let t = tables();
        let p: Vec<usize> = (0..16).map(|k| t.permute(16, k)).collect();
        assert_eq!(p, [0, 12, 6, 11, 3, 15, 5, 9, 1, 13, 7, 10, 2, 14, 4, 8]);
        for bits in 3..=MAX_BITS {
            let n = 1usize << bits;
            let mut seen = vec![false; n];
            let mut starts = Vec::new();
            for k in 0..n {
                if seen[k] || t.permute(n, k) == k {
                    seen[k] = true;
                    continue;
                }
                starts.push(k as u32);
                let mut i = k;
                while !seen[i] {
                    seen[i] = true;
                    i = t.permute(n, i);
                }
            }
            assert_eq!(starts, leaders(bits), "{n}: the cycles start where EEL2's tables say");
        }
    }
}
