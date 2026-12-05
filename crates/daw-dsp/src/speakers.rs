//! Cab impulses voiced to guitar speakers' published response curves. Each curve is the
//! maker's on-axis measurement read off its data sheet in third octaves and set to 0 dB at
//! 1 kHz. Below 160 Hz, where the makers measure on different baffles, the cabinet takes over:
//! a closed 4x12's tuned bump or an open back's thinner low end. A close dynamic mic voices the
//! top. The app builds the impulses in as files; this is how they are made and checked.

use crate::cab::{bell, high_pass, low_pass, min_phase, shelf};

/// The third octave bands the curves are read at, in Hz.
pub const BANDS: [f32; 24] = [50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10_000.0];

/// The rate the built-in impulses are made at.
pub const RATE: u32 = 48_000;
/// Their length in samples.
pub const LEN: usize = 4096;
/// Where the cabinet takes the low end over from the published curve.
pub const HAND_OVER: f32 = 160.0;
const FFT: usize = 1 << 16;

/// A speaker: its name, free air resonance and published curve at `BANDS`.
pub struct Speaker {
    pub name: &'static str,
    pub fs: f32,
    pub db: [f32; 24],
}

pub const SPEAKERS: [Speaker; 6] = [
    Speaker { name: "V30", fs: 75.0, db: [-12.7, -9.6, -8.3, -6.2, -5.0, -3.3, -2.5, -1.6, -2.4, -2.3, -0.5, 0.1, -0.1, 0.0, -1.7, 0.5, 2.9, 3.5, 3.9, 2.1, -4.7, -16.1, -21.5, -22.3] },
    Speaker { name: "T75", fs: 85.0, db: [-11.3, -8.0, -6.8, -4.5, -3.2, -1.9, -1.5, -1.1, -1.6, -2.0, -0.4, 0.0, 0.4, 0.0, -2.8, 0.4, 3.8, 6.1, 4.0, -2.1, -4.6, -19.0, -21.0, -27.6] },
    Speaker { name: "Greenback", fs: 75.0, db: [-12.3, -7.9, -5.8, -3.3, -2.1, -1.4, -1.4, -1.1, -1.9, -2.4, -0.5, 0.2, 1.1, 0.0, -1.0, -1.5, 4.4, 5.2, 6.3, 5.4, 0.0, -11.4, -19.7, -19.3] },
    Speaker { name: "G12H", fs: 85.0, db: [-11.3, -8.4, -7.4, -5.2, -3.6, -2.0, -1.2, -0.4, -0.7, -1.3, 0.5, 1.2, 0.2, 0.0, -0.6, -2.7, 4.0, 7.7, 7.5, 5.6, 1.5, -8.1, -19.8, -20.7] },
    Speaker { name: "C12N", fs: 113.0, db: [-22.5, -16.6, -9.4, -3.9, -0.9, -0.4, -2.0, -3.1, -4.3, -6.2, -5.0, -3.5, -2.4, 0.0, 2.4, -0.7, 6.8, 4.7, 3.1, 2.5, -3.2, -5.2, -15.0, -29.2] },
    Speaker { name: "V128", fs: 89.0, db: [-14.4, -10.4, -6.7, -4.5, -3.2, -2.6, -3.6, -3.6, -3.6, -2.8, -2.6, -2.3, -0.9, 0.0, -3.1, -0.6, 4.7, 5.4, 4.3, -0.4, -3.9, -10.8, -18.8, -21.0] },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cabinet {
    Closed4x12,
    Open2x12,
    Open1x12,
}

impl Cabinet {
    pub const ALL: [Cabinet; 3] = [Cabinet::Closed4x12, Cabinet::Open2x12, Cabinet::Open1x12];

    pub fn name(self) -> &'static str {
        match self {
            Cabinet::Closed4x12 => "4x12",
            Cabinet::Open2x12 => "2x12 Open",
            Cabinet::Open1x12 => "1x12 Open",
        }
    }

    /// The cabinet's low end in dB at `f` for a speaker resonating at `fs`: a closed box
    /// raises the resonance into a bump and holds the lows; an open back lets them cancel.
    pub fn low_end(self, fs: f32, f: f32) -> f32 {
        match self {
            Cabinet::Closed4x12 => high_pass(f, fs * 1.15, 1.1),
            Cabinet::Open2x12 => high_pass(f, fs, 0.65) + shelf(f, 130.0, -4.0, false),
            Cabinet::Open1x12 => high_pass(f, fs * 1.1, 0.6) + shelf(f, 160.0, -5.0, false),
        }
    }
}

/// The name a built-in impulse goes by, such as "V30 4x12".
pub fn name(s: &Speaker, c: Cabinet) -> String {
    format!("{} {}", s.name, c.name())
}

/// The speaker's published curve at `f` in dB: straight between bands on a log scale, falling
/// 24 dB an octave above the last.
pub fn published(s: &Speaker, f: f32) -> f32 {
    let i = BANDS.partition_point(|&b| b <= f);
    match i {
        0 => s.db[0],
        24 => s.db[23] - 24.0 * (f / BANDS[23]).log2(),
        i => {
            let t = (f / BANDS[i - 1]).log2() / (BANDS[i] / BANDS[i - 1]).log2();
            s.db[i - 1] + (s.db[i] - s.db[i - 1]) * t
        }
    }
}

/// A close dynamic mic on the cone near the cap: its low cut, proximity lift, presence peak
/// and top.
pub fn mic(f: f32) -> f32 {
    high_pass(f, 50.0, std::f32::consts::FRAC_1_SQRT_2) + shelf(f, 200.0, 3.0, false) + bell(f, 5500.0, 3.0, 1.5) + low_pass(f, 15_000.0, 2)
}

/// What the impulse of `s` in `c` should measure at `f`, in dB.
pub fn target(s: &Speaker, c: Cabinet, f: f32) -> f32 {
    published(s, f.max(HAND_OVER)) + c.low_end(s.fs, f) + mic(f)
}

/// The impulse of `s` in `c`: `LEN` taps at `RATE`, minimum phase, level at unity across the
/// guitar's range.
pub fn impulse(s: &Speaker, c: Cabinet) -> Vec<f32> {
    let rate = RATE as f32;
    let mut mag: Vec<f32> = (0..=FFT / 2).map(|i| 10f32.powf(target(s, c, (i as f32 * rate / FFT as f32).max(1.0)) / 20.0)).collect();
    min_phase(&mut mag, FFT, rate, LEN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustfft::FftPlanner;
    use rustfft::num_complex::Complex32 as C;

    /// The mean power of `power` (over FFT bins) through the third octave around `f`, in dB.
    fn third(power: &[f32], f: f32) -> f32 {
        let bin = |hz: f32| (hz * FFT as f32 / RATE as f32).round() as usize;
        let (lo, hi) = (bin(f / 2f32.powf(1.0 / 6.0)), bin(f * 2f32.powf(1.0 / 6.0)));
        10.0 * (power[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32).log10()
    }

    fn spectrum(ir: &[f32]) -> Vec<f32> {
        let mut buf: Vec<C> = ir.iter().map(|&v| C::new(v, 0.0)).chain(std::iter::repeat(C::default())).take(FFT).collect();
        FftPlanner::<f32>::new().plan_fft_forward(FFT).process(&mut buf);
        buf[..=FFT / 2].iter().map(|v| v.norm_sqr()).collect()
    }

    #[test]
    fn each_cab_impulse_measures_its_speakers_published_curve_in_its_cabinet() {
        let rate = RATE as f32;
        for s in &SPEAKERS {
            for c in Cabinet::ALL {
                let ir = impulse(s, c);
                assert_eq!(ir.len(), LEN);
                let peak = ir.iter().enumerate().fold((0, 0.0f32), |m, (k, v)| if v.abs() > m.1 { (k, v.abs()) } else { m });
                assert!(peak.0 < 24, "{}: minimum phase puts the energy up front, peaked at {}", name(s, c), peak.0);
                let heard = spectrum(&ir);
                let power = |db: &dyn Fn(f32) -> f32| (0..=FFT / 2).map(|i| 10f32.powf(db((i as f32 * rate / FFT as f32).max(1.0)) / 10.0)).collect::<Vec<f32>>();
                let wanted = power(&|f| target(s, c, f));
                let curve = power(&|f| published(s, f));
                let around = power(&|f| c.low_end(s.fs, f) + mic(f));
                let at_1k = third(&heard, 1000.0) - third(&wanted, 1000.0);
                for &f in &BANDS[1..] {
                    let miss = third(&heard, f) - third(&wanted, f) - at_1k;
                    assert!(miss.abs() < 1.0, "{} misses its target by {miss:.2} dB at {f} Hz", name(s, c));
                }
                let lift = |f: f32| third(&heard, f) - third(&around, f) - third(&heard, 1000.0) + third(&around, 1000.0);
                let read = |f: f32| third(&curve, f) - third(&curve, 1000.0);
                for &f in BANDS.iter().filter(|f| (200.0..=8000.0).contains(*f)) {
                    let miss = lift(f) - read(f);
                    assert!(miss.abs() < 1.5, "{} misses the published curve by {miss:.2} dB at {f} Hz", name(s, c));
                }
            }
        }
    }

    #[test]
    fn a_closed_4x12_holds_more_low_end_than_an_open_back() {
        for s in &SPEAKERS {
            let at = |c| target(s, c, 90.0) - target(s, c, 1000.0);
            assert!(at(Cabinet::Closed4x12) > at(Cabinet::Open2x12) + 2.0, "{}", s.name);
            assert!(at(Cabinet::Open2x12) > at(Cabinet::Open1x12), "{}", s.name);
        }
    }
}
