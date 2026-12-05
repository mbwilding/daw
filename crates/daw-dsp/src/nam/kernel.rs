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
}
