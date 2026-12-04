//! Loudness of steady sounds as people hear it: ISO 532-1 (Zwicker), stationary method, free
//! field. Tables as the standard gives them, by way of MoSQITo's port of its reference code.

/// Third-octave bands the method reads, 25 Hz to 12.5 kHz.
pub const BANDS: usize = 28;

/// Centre of third-octave band `k`, 0 being 25 Hz and 16 being 1 kHz.
pub fn band_centre(k: usize) -> f64 {
    1000.0 * 10f64.powf((k as f64 - 16.0) / 10.0)
}

/// The band holding `freq`, if one does.
pub fn band_of(freq: f64) -> Option<usize> {
    let k = (10.0 * (freq / 1000.0).log10() + 16.0).round();
    (0.0..BANDS as f64).contains(&k).then_some(k as usize)
}

const RAP: [f64; 8] = [45.0, 55.0, 65.0, 71.0, 80.0, 90.0, 100.0, 120.0];

const DLL: [[f64; 11]; 8] = [
    [-32.0, -24.0, -16.0, -10.0, -5.0, 0.0, -7.0, -3.0, 0.0, -2.0, 0.0],
    [-29.0, -22.0, -15.0, -10.0, -4.0, 0.0, -7.0, -2.0, 0.0, -2.0, 0.0],
    [-27.0, -19.0, -14.0, -9.0, -4.0, 0.0, -6.0, -2.0, 0.0, -2.0, 0.0],
    [-25.0, -17.0, -12.0, -9.0, -3.0, 0.0, -5.0, -2.0, 0.0, -2.0, 0.0],
    [-23.0, -16.0, -11.0, -7.0, -3.0, 0.0, -4.0, -1.0, 0.0, -1.0, 0.0],
    [-20.0, -14.0, -10.0, -6.0, -3.0, 0.0, -4.0, -1.0, 0.0, -1.0, 0.0],
    [-18.0, -12.0, -9.0, -6.0, -2.0, 0.0, -3.0, -1.0, 0.0, -1.0, 0.0],
    [-15.0, -10.0, -8.0, -4.0, -2.0, 0.0, -3.0, -1.0, 0.0, -1.0, 0.0],
];

const LTQ: [f64; 20] = [30.0, 18.0, 12.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0];

const A0: [f64; 20] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -0.5, -1.6, -3.2, -5.4, -5.6, -4.0, -1.5, 2.0, 5.0, 12.0];

const DCB: [f64; 20] = [-0.25, -0.6, -0.8, -0.8, -0.5, 0.0, 0.5, 1.1, 1.5, 1.7, 1.8, 1.8, 1.7, 1.6, 1.4, 1.2, 0.8, 0.5, 0.0, -0.5];

const ZUP: [f64; 21] = [0.9, 1.8, 2.8, 3.5, 4.4, 5.4, 6.6, 7.9, 9.2, 10.6, 12.3, 13.8, 15.2, 16.7, 18.1, 19.3, 20.6, 21.8, 22.7, 23.6, 24.0];

const RNS: [f64; 18] = [21.5, 18.0, 15.1, 11.5, 9.0, 6.1, 4.4, 3.1, 2.13, 1.36, 0.82, 0.42, 0.30, 0.22, 0.15, 0.10, 0.035, 0.0];

const USL: [[f64; 8]; 18] = [
    [13.0, 8.2, 6.3, 5.5, 5.5, 5.5, 5.5, 5.5],
    [9.0, 7.5, 6.0, 5.1, 4.5, 4.5, 4.5, 4.5],
    [7.8, 6.7, 5.6, 4.9, 4.4, 3.9, 3.9, 3.9],
    [6.2, 5.4, 4.6, 4.0, 3.5, 3.2, 3.2, 3.2],
    [4.5, 3.8, 3.6, 3.2, 2.9, 2.7, 2.7, 2.7],
    [3.7, 3.0, 2.8, 2.35, 2.2, 2.2, 2.2, 2.2],
    [2.9, 2.3, 2.1, 1.9, 1.8, 1.7, 1.7, 1.7],
    [2.4, 1.7, 1.5, 1.35, 1.3, 1.3, 1.3, 1.3],
    [1.95, 1.45, 1.3, 1.15, 1.1, 1.1, 1.1, 1.1],
    [1.5, 1.2, 0.94, 0.86, 0.82, 0.82, 0.82, 0.82],
    [0.72, 0.67, 0.64, 0.63, 0.62, 0.62, 0.62, 0.62],
    [0.59, 0.53, 0.51, 0.50, 0.42, 0.42, 0.42, 0.42],
    [0.40, 0.33, 0.26, 0.24, 0.24, 0.22, 0.22, 0.22],
    [0.27, 0.21, 0.20, 0.18, 0.17, 0.17, 0.17, 0.17],
    [0.16, 0.15, 0.14, 0.12, 0.11, 0.11, 0.11, 0.11],
    [0.12, 0.11, 0.10, 0.08, 0.08, 0.08, 0.08, 0.08],
    [0.09, 0.08, 0.07, 0.06, 0.06, 0.06, 0.06, 0.05],
    [0.06, 0.05, 0.03, 0.02, 0.02, 0.02, 0.02, 0.02],
];

/// Specific loudness in each of the 20 approximated critical bands, and a 0 after them.
fn core(levels: &[f64; BANDS]) -> [f64; 21] {
    let mut groups = [0.0; 3];
    for (i, &level) in levels[..11].iter().enumerate() {
        let j = (0..7).find(|&j| level <= RAP[j] - DLL[j][i]).unwrap_or(7);
        groups[[0, 0, 0, 0, 0, 0, 1, 1, 1, 2, 2][i]] += 10f64.powf((level + DLL[j][i]) / 10.0);
    }
    let mut nm = [0.0; 21];
    for (i, n) in nm.iter_mut().take(20).enumerate() {
        let le = if i < 3 { if groups[i] > 0.0 { 10.0 * groups[i].log10() } else { f64::NEG_INFINITY } } else { levels[i + 8] } - A0[i];
        if le <= LTQ[i] {
            continue;
        }
        let le = le - DCB[i];
        let s = 0.25;
        *n = (0.0635 * 10f64.powf(0.025 * LTQ[i]) * ((1.0 - s + s * 10f64.powf(0.1 * (le - LTQ[i]))).powf(0.25) - 1.0)).max(0.0);
    }
    let korry = 0.4 + 0.32 * nm[0].powf(0.2);
    if korry <= 1.0 {
        nm[0] *= korry;
    }
    nm
}

/// The range of specific loudness `n` falls in, for the steepness of a falling slope.
fn range(n: f64, equal_too: bool) -> usize {
    RNS.iter().filter(|&&r| if equal_too { n <= r } else { n < r }).count().min(17)
}

/// Total loudness in sone of a steady sound with these third-octave levels in dB SPL, heard
/// face on in a free field.
pub fn sone(levels: &[f64; BANDS]) -> f64 {
    let nm = core(levels);
    let (mut total, mut z1, mut n1) = (0.0, 0.0, 0.0f64);
    let mut j = 0;
    for (i, &n) in nm.iter().enumerate() {
        let zup = ZUP[i] + 0.0001;
        let slope = |j: usize| USL[j][if i == 0 { 7 } else { (i - 1).min(7) }];
        loop {
            let (z2, n2) = if n1 > n {
                let mut n2 = RNS[j].max(n);
                let mut dz = (n1 - n2) / slope(j);
                let mut z2 = z1 + dz;
                if z2 > zup {
                    z2 = zup;
                    dz = z2 - z1;
                    n2 = n1 - dz * slope(j);
                }
                total += dz * (n1 + n2) / 2.0;
                (z2, n2)
            } else {
                if n1 < n {
                    j = range(n, false);
                }
                total += n * (zup - z1);
                (zup, n)
            };
            if n2 <= RNS[j] && j < 17 {
                j = range(n2, true);
            }
            (z1, n1) = (z2, n2);
            if z1 >= zup - 1e-9 {
                break;
            }
        }
    }
    total.max(0.0)
}

/// Third-octave levels of a steady sound made of `(freq, peak)` partials, where a sine peaking
/// at 1 sounds at `full_scale_db` SPL.
pub fn levels(partials: impl IntoIterator<Item = (f64, f64)>, full_scale_db: f64) -> [f64; BANDS] {
    let mut power = [0.0; BANDS];
    for (freq, peak) in partials {
        if let Some(k) = band_of(freq) {
            power[k] += peak * peak;
        }
    }
    power.map(|p| if p > 0.0 { full_scale_db + 10.0 * p.log10() } else { -100.0 })
}

/// The gain that makes a sound of these partials as loud as `target` sone, found to 0.01 dB.
pub fn gain_for(target: f64, partials: impl Iterator<Item = (f64, f64)> + Clone, full_scale_db: f64) -> f64 {
    let (mut lo, mut hi) = (-60.0, 30.0);
    while hi - lo > 0.01 {
        let mid = (lo + hi) / 2.0;
        if sone(&levels(partials.clone(), full_scale_db + mid)) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    10f64.powf((lo + hi) / 40.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, db: f64) -> [f64; BANDS] {
        let mut levels = [-100.0; BANDS];
        levels[band_of(freq).unwrap()] = db;
        levels
    }

    #[test]
    fn bands_run_from_25_hz_to_12_5_khz() {
        assert!((band_centre(0) - 25.1).abs() < 0.1 && (band_centre(27) - 12589.0).abs() < 1.0);
        assert_eq!((band_of(1000.0), band_of(1100.0), band_of(20.0)), (Some(16), Some(16), None));
    }

    #[test]
    fn a_1_khz_tone_at_40_db_is_about_one_sone_and_doubles_every_10_db() {
        let at = |db| sone(&tone(1000.0, db));
        assert!((0.9..1.1).contains(&at(40.0)), "{}", at(40.0));
        for db in [50.0, 60.0, 70.0] {
            let ratio = at(db) / at(db - 10.0);
            assert!((1.8..2.2).contains(&ratio), "{db} dB: {ratio}");
        }
        assert_eq!(sone(&[-100.0; BANDS]), 0.0);
    }

    #[test]
    fn the_gain_found_matches_the_loudness_asked_for() {
        let partials = [(500.0, 1.0), (1500.0, 0.5), (4000.0, 0.3)];
        let target = sone(&levels([(1000.0, 1.0)], 70.0));
        let g = gain_for(target, partials.iter().copied(), 70.0);
        let got = sone(&levels(partials.map(|(f, a)| (f, a * g)), 70.0));
        assert!((got / target - 1.0).abs() < 0.01, "{got} vs {target}");
    }

    #[test]
    fn energy_spread_over_more_bands_sounds_louder() {
        let one = sone(&tone(1000.0, 60.0));
        let mut spread = [-100.0; BANDS];
        for k in [13, 16, 19, 22] {
            spread[k] = 60.0 - 10.0 * 4f64.log10();
        }
        assert!(sone(&spread) > one * 1.5, "{} vs {one}", sone(&spread));
    }
}
