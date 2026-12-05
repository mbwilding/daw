//! The hot loops: a matrix product over frames and the transcendental activations. Each has a
//! plain body the compiler vectorises and, on x86, an AVX2 and FMA copy picked at run time.

const NATIVE_FMA: bool = cfg!(target_arch = "aarch64");

#[cfg(target_arch = "x86_64")]
fn wide() -> bool {
    std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")
}

#[inline(always)]
fn fma<const F: bool>(a: f32, b: f32, c: f32) -> f32 {
    if F { a.mul_add(b, c) } else { a * b + c }
}

/// `y[o][f] = b[o] + sum_j w[o][j] * x[offs[j] + f]` for the first `n` frames of each of `rows`
/// output rows (stride `ys`). The `j`s split evenly into `groups`, and output row `o` sums only
/// over its own group's share, so `w` holds `offs.len() / groups` weights per row.
#[allow(clippy::too_many_arguments)]
pub fn gemm(y: &mut [f32], ys: usize, rows: usize, groups: usize, w: &[f32], b: Option<&[f32]>, x: &[f32], offs: &[usize], n: usize) {
    #[cfg(target_arch = "x86_64")]
    if wide() {
        // SAFETY: the CPU has AVX2 and FMA.
        return unsafe { gemm_wide(y, ys, rows, groups, w, b, x, offs, n) };
    }
    gemm_body::<NATIVE_FMA, 16>(y, ys, rows, groups, w, b, x, offs, n);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn gemm_wide(y: &mut [f32], ys: usize, rows: usize, groups: usize, w: &[f32], b: Option<&[f32]>, x: &[f32], offs: &[usize], n: usize) {
    gemm_body::<true, 32>(y, ys, rows, groups, w, b, x, offs, n);
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn gemm_body<const F: bool, const L: usize>(y: &mut [f32], ys: usize, rows: usize, groups: usize, w: &[f32], b: Option<&[f32]>, x: &[f32], offs: &[usize], n: usize) {
    let (og, jg) = (rows / groups, offs.len() / groups);
    for g in 0..groups {
        let js = &offs[g * jg..][..jg];
        let (mut o, end) = (g * og, (g + 1) * og);
        while o + 2 <= end {
            rows_of::<F, L, 2>(y, ys, o, jg, w, b, x, js, n);
            o += 2;
        }
        if o < end {
            rows_of::<F, L, 1>(y, ys, o, jg, w, b, x, js, n);
        }
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn rows_of<const F: bool, const L: usize, const R: usize>(y: &mut [f32], ys: usize, o: usize, jg: usize, w: &[f32], b: Option<&[f32]>, x: &[f32], js: &[usize], n: usize) {
    let mut f = 0;
    while f + L <= n {
        tile::<F, L, R>(y, ys, o, jg, w, b, x, js, f);
        f += L;
    }
    while f + 4 <= n {
        tile::<F, 4, R>(y, ys, o, jg, w, b, x, js, f);
        f += 4;
    }
    while f < n {
        tile::<F, 1, R>(y, ys, o, jg, w, b, x, js, f);
        f += 1;
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn tile<const F: bool, const L: usize, const R: usize>(y: &mut [f32], ys: usize, o: usize, jg: usize, w: &[f32], b: Option<&[f32]>, x: &[f32], js: &[usize], f: usize) {
    let mut acc = [[0.0f32; L]; R];
    if let Some(b) = b {
        for (r, a) in acc.iter_mut().enumerate() {
            *a = [b[o + r]; L];
        }
    }
    let wr: [&[f32]; R] = std::array::from_fn(|r| &w[(o + r) * jg..][..jg]);
    for (j, &off) in js.iter().enumerate() {
        let xs: &[f32; L] = x[off + f..][..L].try_into().unwrap();
        for r in 0..R {
            let wv = wr[r][j];
            for l in 0..L {
                acc[r][l] = fma::<F>(wv, xs[l], acc[r][l]);
            }
        }
    }
    for (r, a) in acc.iter().enumerate() {
        y[(o + r) * ys + f..][..L].copy_from_slice(a);
    }
}

/// `out[r * cb.len() + j] += sum_{f < n} a[ra[r] + f] * b[cb[j] + f]`: dot products of rows of
/// `a` with rows of `b`, which is how `gemm`'s weight gradients come out.
pub fn gram(out: &mut [f32], a: &[f32], ra: &[usize], b: &[f32], cb: &[usize], n: usize) {
    #[cfg(target_arch = "x86_64")]
    if wide() {
        // SAFETY: the CPU has AVX2 and FMA.
        return unsafe { gram_wide(out, a, ra, b, cb, n) };
    }
    gram_body::<false>(out, a, ra, b, cb, n);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn gram_wide(out: &mut [f32], a: &[f32], ra: &[usize], b: &[f32], cb: &[usize], n: usize) {
    gram_body::<true>(out, a, ra, b, cb, n);
}

/// Runs in blocks of frames so a block of every `a` row stays in L1 while the `b` rows stream
/// past it, up to eight `a` rows at a time against one `b` row. `W` is set only when the CPU
/// has AVX2 and FMA.
#[inline(always)]
fn gram_body<const W: bool>(out: &mut [f32], a: &[f32], ra: &[usize], b: &[f32], cb: &[usize], n: usize) {
    const BLOCK: usize = 512;
    let mut f = 0;
    while f < n {
        let m = (n - f).min(BLOCK);
        for j in 0..cb.len() {
            let mut r = 0;
            while r + 8 <= ra.len() {
                gram_tile::<W, 8>(out, a, ra, r, b, cb, j, f, m);
                r += 8;
            }
            while r + 4 <= ra.len() {
                gram_tile::<W, 4>(out, a, ra, r, b, cb, j, f, m);
                r += 4;
            }
            while r < ra.len() {
                gram_tile::<W, 1>(out, a, ra, r, b, cb, j, f, m);
                r += 1;
            }
        }
        f += m;
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn gram_tile<const W: bool, const R: usize>(out: &mut [f32], a: &[f32], ra: &[usize], r: usize, b: &[f32], cb: &[usize], j: usize, f0: usize, n: usize) {
    const L: usize = 8;
    let br = &b[cb[j] + f0..][..n];
    let ar: [&[f32]; R] = std::array::from_fn(|i| &a[ra[r + i] + f0..][..n]);
    let full = n - n % L;
    let mut sums = [0.0f32; R];
    #[cfg(target_arch = "x86_64")]
    if W {
        // SAFETY: `W` means the CPU has AVX2 and FMA, and every load reads `L` frames below `full`.
        unsafe { sums = dots_wide(&ar, br, full) };
    }
    if !W {
        let mut acc = [[0.0f32; L]; R];
        for f in (0..full).step_by(L) {
            let bv: &[f32; L] = br[f..f + L].try_into().unwrap();
            for (acc, a) in acc.iter_mut().zip(&ar) {
                let av: &[f32; L] = a[f..f + L].try_into().unwrap();
                for l in 0..L {
                    acc[l] = fma::<NATIVE_FMA>(av[l], bv[l], acc[l]);
                }
            }
        }
        for (s, acc) in sums.iter_mut().zip(&acc) {
            *s = acc.iter().sum();
        }
    }
    let cols = cb.len();
    for (i, (mut s, a)) in sums.into_iter().zip(&ar).enumerate() {
        for f in full..n {
            s = fma::<NATIVE_FMA>(a[f], br[f], s);
        }
        out[(r + i) * cols + j] += s;
    }
}

/// The first `full` frames of each row of `ar` dotted with `b`, eight lanes at a time.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dots_wide<const R: usize>(ar: &[&[f32]; R], b: &[f32], full: usize) -> [f32; R] {
    use std::arch::x86_64::*;
    let mut acc = [_mm256_setzero_ps(); R];
    for f in (0..full).step_by(8) {
        let bv = unsafe { _mm256_loadu_ps(b.as_ptr().add(f)) };
        for (acc, a) in acc.iter_mut().zip(ar) {
            *acc = _mm256_fmadd_ps(unsafe { _mm256_loadu_ps(a.as_ptr().add(f)) }, bv, *acc);
        }
    }
    acc.map(|v| {
        let mut lanes = [0.0f32; 8];
        unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), v) };
        lanes.iter().sum()
    })
}

macro_rules! slice_op {
    ($name:ident, $wide:ident, $body:ident) => {
        pub fn $name(x: &mut [f32]) {
            #[cfg(target_arch = "x86_64")]
            if wide() {
                // SAFETY: the CPU has AVX2 and FMA.
                return unsafe { $wide(x) };
            }
            for v in x.iter_mut() {
                *v = $body::<NATIVE_FMA>(*v);
            }
        }

        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx2,fma")]
        fn $wide(x: &mut [f32]) {
            for v in x.iter_mut() {
                *v = $body::<true>(*v);
            }
        }
    };
}

slice_op!(tanh, tanh_wide, tanh1);
slice_op!(sigmoid, sigmoid_wide, sigmoid1);
slice_op!(silu, silu_wide, silu1);

const MAGIC: f32 = 12_582_912.0;

/// `e^x` to within a couple of units in the last place, branch free so it vectorises.
#[inline(always)]
fn exp1<const F: bool>(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let t = fma::<F>(x, std::f32::consts::LOG2_E, MAGIC);
    let k = t - MAGIC;
    let e = (t.to_bits().wrapping_sub(MAGIC.to_bits()) as i32).wrapping_add(127) << 23;
    let r = fma::<F>(k, -0.693_359_4, x);
    let r = fma::<F>(k, 2.121_944_4e-4, r);
    let mut p = 1.987_569_1e-4;
    p = fma::<F>(p, r, 1.398_2e-3);
    p = fma::<F>(p, r, 8.333_452e-3);
    p = fma::<F>(p, r, 4.166_579_6e-2);
    p = fma::<F>(p, r, 1.666_666_5e-1);
    p = fma::<F>(p, r, 5e-1);
    let q = fma::<F>(p, r * r, r) + 1.0;
    q * f32::from_bits(e as u32)
}

/// `tanh(x)` to within a couple of units in the last place.
#[inline(always)]
fn tanh1<const F: bool>(x: f32) -> f32 {
    let a = x.abs();
    let z = x * x;
    let mut p = -5.704_988_7e-3;
    p = fma::<F>(p, z, 2.063_909e-2);
    p = fma::<F>(p, z, -5.373_971_6e-2);
    p = fma::<F>(p, z, 1.333_144_2e-1);
    p = fma::<F>(p, z, -3.333_328e-1);
    let small = fma::<F>(x * z, p, x);
    let e = exp1::<F>(2.0 * a.min(10.0));
    let large = (1.0 - 2.0 / (e + 1.0)).copysign(x);
    if a < 0.625 { small } else { large }
}

#[inline(always)]
fn sigmoid1<const F: bool>(x: f32) -> f32 {
    1.0 / (1.0 + exp1::<F>(-x))
}

#[inline(always)]
fn silu1<const F: bool>(x: f32) -> f32 {
    x * sigmoid1::<F>(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worst(f: fn(&mut [f32]), reference: fn(f64) -> f64) -> f64 {
        let xs: Vec<f32> = (-200_000..=200_000).map(|i| i as f32 * 1e-4).collect();
        let mut ys = xs.clone();
        f(&mut ys);
        xs.iter().zip(&ys).map(|(&x, &y)| (y as f64 - reference(x as f64)).abs()).fold(0.0, f64::max)
    }

    #[test]
    fn transcendentals_match_libm() {
        assert!(worst(tanh, f64::tanh) < 3e-7);
        assert!(worst(sigmoid, |x| 1.0 / (1.0 + (-x).exp())) < 3e-7);
        assert!(worst(silu, |x| x / (1.0 + (-x).exp())) < 4e-6);
        let mut big = [100.0f32, -100.0, 1e-30, -1e-30, 0.0];
        tanh(&mut big);
        assert_eq!(big, [1.0, -1.0, 1e-30, -1e-30, 0.0]);
    }

    #[test]
    fn gemm_matches_naive() {
        let (rows, cols, taps, groups, xs, n) = (6, 4, 3, 2, 80, 37);
        let x: Vec<f32> = (0..cols * xs).map(|i| ((i * 7919) % 101) as f32 / 50.0 - 1.0).collect();
        let jg = cols / groups * taps;
        let w: Vec<f32> = (0..rows * jg).map(|i| ((i * 31) % 17) as f32 / 8.0 - 1.0).collect();
        let b: Vec<f32> = (0..rows).map(|i| i as f32 * 0.1).collect();
        let offs: Vec<usize> = (0..cols).flat_map(|i| (0..taps).map(move |k| i * xs + 10 - 2 * (taps - 1 - k))).collect();
        let mut y = vec![0.0; rows * n];
        gemm(&mut y, n, rows, groups, &w, Some(&b), &x, &offs, n);
        for o in 0..rows {
            let g = o / (rows / groups);
            for f in 0..n {
                let want: f32 = b[o] + (0..jg).map(|j| w[o * jg + j] * x[offs[g * jg + j] + f]).sum::<f32>();
                assert!((y[o * n + f] - want).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn gram_matches_naive() {
        let (n, xs) = (1100, 1200);
        let a: Vec<f32> = (0..7 * xs).map(|i| ((i * 7919) % 101) as f32 / 50.0 - 1.0).collect();
        let b: Vec<f32> = (0..3 * xs).map(|i| ((i * 31) % 17) as f32 / 8.0 - 1.0).collect();
        let ra: Vec<usize> = (0..7).map(|r| r * xs + 3).collect();
        let cb: Vec<usize> = (0..5).map(|j| (j % 3) * xs + j).collect();
        for f in [gram, gram_body::<false>] {
            let mut out = vec![1.0; 7 * 5];
            f(&mut out, &a, &ra, &b, &cb, n);
            for r in 0..7 {
                for j in 0..5 {
                    let want = 1.0 + (0..n).map(|f| a[ra[r] + f] * b[cb[j] + f]).sum::<f32>();
                    assert!((out[r * 5 + j] - want).abs() < 1e-4);
                }
            }
        }
    }
}
