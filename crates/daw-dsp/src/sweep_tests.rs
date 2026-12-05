use super::*;
use crate::Fx;
use crate::test::{RATE, rms};
use daw_core::fx::{Builtin, LfoShape};
use rustfft::FftPlanner;

fn run(b: Builtin, input: &[f32]) -> (Vec<f32>, Fx) {
    let mut fx = Fx::new(&b, RATE, 120.0);
    let mut buf = input.to_vec();
    fx.process(&mut buf);
    (buf, fx)
}

fn noise(frames: usize, amp: f32) -> Vec<f32> {
    let mut x = 0x1234_5678u32;
    (0..frames)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let v = (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp;
            [v, v]
        })
        .collect()
}

fn side(b: &[f32], c: usize) -> Vec<f32> {
    b.chunks(2).map(|f| f[c]).collect()
}

/// The steady gain of a sine at `hz` through `b`, on the left.
fn gain_at(b: Builtin, hz: f32) -> f32 {
    let input = crate::test::sine(hz, 0.25, 24_000);
    let (out, _) = run(b, &input);
    rms(&side(&out[24_000..], 0)) / rms(&side(&input[24_000..], 0))
}

/// The left side's magnitude response in dB from an impulse, one bin every `RATE / N` Hz.
const N: usize = 1 << 16;
fn spectrum(b: Builtin) -> Vec<f32> {
    let mut input = vec![0.0; 2 * N];
    input[0] = 1.0;
    input[1] = 1.0;
    let (out, fx) = run(b, &input);
    let skip = fx.latency();
    let mut bins: Vec<C> = side(&out, 0)[skip..].iter().map(|&v| C::new(v, 0.0)).collect();
    bins.resize(N, C::new(0.0, 0.0));
    FftPlanner::new().plan_fft_forward(N).process(&mut bins);
    bins[..N / 2].iter().map(|h| 20.0 * h.norm().max(1e-9).log10()).collect()
}

fn bin(hz: f32) -> usize {
    (hz / RATE * N as f32).round() as usize
}

/// How many separate dips below `db` the response has between 20 Hz and 20 kHz.
fn dips(db: &[f32], below: f32) -> usize {
    let span = &db[bin(20.0)..bin(20_000.0)];
    span.windows(2).filter(|w| w[0] >= below && w[1] < below).count()
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    dot / (a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt()).max(1e-9)
}

#[test]
fn the_chorus_spreads_its_voices_between_its_delays() {
    let c = Chorus { voices: 2.0, delay_ms: 5.0, delay2_ms: 15.0, depth_ms: 0.0, width: 0.0, mix: 1.0, low_cut: 10.0, high_cut: 20_000.0, ..Chorus::default() };
    let mut input = vec![0.0; 2 * 2400];
    input[0] = 1.0;
    input[1] = 1.0;
    let (out, _) = run(Builtin::Chorus(c), &input);
    let l = side(&out, 0);
    let loudest: Vec<usize> = {
        let mut at: Vec<usize> = (0..l.len()).collect();
        at.sort_by(|a, b| l[*b].abs().total_cmp(&l[*a].abs()));
        let mut picked: Vec<usize> = Vec::new();
        for i in at {
            if picked.iter().all(|p| p.abs_diff(i) > 20) {
                picked.push(i);
            }
            if picked.len() == 2 {
                break;
            }
        }
        picked.sort_unstable();
        picked
    };
    assert!(loudest[0].abs_diff(240) <= 2 && loudest[1].abs_diff(720) <= 2, "taps at 5 and 15 ms: {loudest:?}");
}

#[test]
fn more_voices_and_detune_spread_the_chorus() {
    let base = Chorus { voices: 8.0, spread: 0.0, detune: 0.0, delay2_ms: 12.0, width: 0.0, depth_ms: 6.0, rate_hz: 1.5, mix: 1.0, ..Chorus::default() };
    let input = crate::test::sine(440.0, 0.3, 96_000);
    let wet = |c: Chorus| side(&run(Builtin::Chorus(c), &input).0[2 * 48_000..], 0);
    let one = wet(Chorus { voices: 1.0, ..base });
    let locked = wet(base);
    assert!(correlation(&one, &locked) > 0.999, "voices that move together sound as one");
    let detuned = wet(Chorus { detune: 1.0, ..base });
    assert!(correlation(&one, &detuned) < 0.9, "detune pulls them apart: {}", correlation(&one, &detuned));
    let spread = wet(Chorus { spread: 1.0, ..base });
    assert!(correlation(&one, &spread) < 0.9, "and so does spreading their sweeps");
    let narrow = run(Builtin::Chorus(Chorus { detune: 1.0, ..base }), &input).0;
    assert!(narrow.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-6), "no width keeps a mono sound mono");
    let wide = run(Builtin::Chorus(Chorus { detune: 1.0, width: 1.0, ..base }), &input).0;
    let s: f32 = wide.chunks(2).map(|f| (f[0] - f[1]).abs()).sum::<f32>() / wide.len() as f32;
    assert!(s > 0.01, "width spreads the voices across the sides: {s}");
}

#[test]
fn every_chorus_mode_runs_its_voices_and_feedback_stays_bounded() {
    for mode in ChorusMode::ALL {
        let c = Chorus { mode, voices: 8.0, feedback: 0.9, mix: 1.0, ..Chorus::default() };
        let (out, _) = run(Builtin::Chorus(c), &noise(48_000, 0.5));
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 8.0), "{mode:?}");
        assert!(rms(&out) > 0.05, "{mode:?}");
    }
    assert_eq!([ChorusMode::Ensemble, ChorusMode::Tri, ChorusMode::Dimension].map(|mode| Chorus { mode, ..Chorus::default() }.voice_count()), [2, 3, 2]);
    let input = crate::test::sine(440.0, 0.3, 48_000);
    let ens = run(Builtin::Chorus(Chorus { mode: ChorusMode::Ensemble, mix: 1.0, depth_ms: 4.0, ..Chorus::default() }), &input).0;
    let (l, r) = (side(&ens[48_000..], 0), side(&ens[48_000..], 1));
    assert!(correlation(&l, &r) < 0.95, "the ensemble's voices sweep against each other, one each side");
    let hot = gain_at(Builtin::Chorus(Chorus { feedback: 0.8, high_cut: 1000.0, depth_ms: 0.0, mix: 1.0, voices: 1.0, ..Chorus::default() }), 6000.0);
    assert!(hot < 0.3, "the loop's high cut darkens the wet: {hot}");
}

#[test]
fn the_flangers_comb_notches_fall_at_odd_halves_of_its_delay() {
    let f = Flanger { manual: 1.0, depth: 0.0, delay_ms: 1.0, feedback: 0.0, mix: 0.5, ..Flanger::default() };
    assert!((f.offset_ms(1.0) - 1.0).abs() < 1e-6);
    let db = spectrum(Builtin::Flanger(f));
    for notch in [500.0, 1500.0, 2500.0, 3500.0] {
        assert!(db[bin(notch)] < -30.0, "a notch at {notch} Hz: {}", db[bin(notch)]);
    }
    for peak in [1000.0, 2000.0, 3000.0] {
        assert!(db[bin(peak)].abs() < 0.5, "full at {peak} Hz: {}", db[bin(peak)]);
    }
    let inverted = spectrum(Builtin::Flanger(Flanger { invert: true, ..f }));
    assert!(inverted[bin(1000.0)] < -30.0 && inverted[bin(500.0)].abs() < 0.5, "turned over, the notches fall where the peaks were");
    let drawn = flanger_response(&f, 1.0, RATE, &[500.0, 1000.0, 1250.0]);
    assert!(drawn[0] < -30.0 && drawn[1].abs() < 0.1 && (drawn[2] - db[bin(1250.0)]).abs() < 0.5, "the display draws what it plays: {drawn:?}");
}

#[test]
fn feedback_polarity_moves_the_flangers_peaks_and_the_phasers_resonance() {
    let f = Flanger { manual: 1.0, depth: 0.0, delay_ms: 1.0, mix: 0.5, ..Flanger::default() };
    let up = spectrum(Builtin::Flanger(Flanger { feedback: 0.7, ..f }));
    let down = spectrum(Builtin::Flanger(Flanger { feedback: -0.7, ..f }));
    assert!(up[bin(1000.0)] > down[bin(1000.0)] + 6.0, "positive feedback rings at whole multiples");
    assert!(down[bin(500.0)] > up[bin(500.0)] + 10.0, "negative at the odd halves");
    let drawn = flanger_response(&Flanger { feedback: -0.7, ..f }, 1.0, RATE, &[500.0]);
    assert!((drawn[0] - down[bin(500.0)]).abs() < 0.5);

    let p = Phaser { depth: 0.0, feedback: 0.0, mix: 0.5, stages: 4.0, freq: 1000.0, ..Phaser::default() };
    let notch = phaser_notches(&p, 0.0, RATE)[0];
    let plus = spectrum(Builtin::Phaser(Phaser { feedback: 0.6, ..p }));
    let minus = spectrum(Builtin::Phaser(Phaser { feedback: -0.6, ..p }));
    assert!(minus[bin(notch)] > plus[bin(notch)] + 8.0, "negative feedback resonates where the notch was: {} {}", minus[bin(notch)], plus[bin(notch)]);
    let drawn = phaser_response(&Phaser { feedback: -0.6, ..p }, 0.0, RATE, &[notch, 3000.0]);
    assert!((drawn[0] - minus[bin(notch)]).abs() < 1.0 && (drawn[1] - minus[bin(3000.0)]).abs() < 1.0, "{drawn:?}");
}

#[test]
fn through_zero_flanging_cancels_where_the_two_meet() {
    let f = Flanger { through_zero: true, invert: true, manual: 0.5, depth: 0.0, feedback: 0.0, mix: 0.5, ..Flanger::default() };
    let input = noise(9600, 0.5);
    let (out, fx) = run(Builtin::Flanger(f), &input);
    assert_eq!(fx.latency(), 480, "the dry waits ten ms");
    assert!(rms(&out[2 * 1000..]) < 1e-4, "wet and dry cancel at zero: {}", rms(&out[2 * 1000..]));
    let (out, _) = run(Builtin::Flanger(Flanger { invert: false, ..f }), &input);
    let lead = &out[2 * 480..];
    assert!(lead.iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-4), "upright, they add up to the input, late by the dry's wait");
    let either = |pos: f32| run(Builtin::Flanger(Flanger { manual: pos, ..f }), &input).0;
    let (ahead, behind) = (either(0.45), either(0.55));
    assert!(rms(&ahead[4000..]) > 0.05 && (rms(&ahead[4000..]) - rms(&behind[4000..])).abs() < 0.02, "the wet runs ahead of the dry and behind it alike");
    let swept = Flanger { depth: 1.0, rate_hz: 2.0, ..f };
    let (out, _) = run(Builtin::Flanger(swept), &noise(48_000, 0.5));
    assert!(out.iter().all(|v| v.is_finite()));
}

#[test]
fn the_flangers_lfo_and_follower_move_its_sweep() {
    let f = Flanger { depth: 1.0, manual: 0.5, rate_hz: 1.0, shape: LfoShape::Sine, ..Flanger::default() };
    let mut fx = Fx::new(&Builtin::Flanger(f), RATE, 120.0);
    let mut seen = (1.0f32, 0.0f32);
    for _ in 0..48 {
        let mut buf = vec![0.0; 2 * 1000];
        fx.process(&mut buf);
        let (r, n) = fx.changes();
        assert_eq!(n, SWEEP_READINGS);
        seen = (seen.0.min(r[1]), seen.1.max(r[1]));
    }
    assert!(seen.0 < 0.05 && seen.1 > 0.95, "a full sweep over a turn: {seen:?}");
    let follow = Flanger { depth: 0.0, manual: 0.1, env_amount: 0.8, ..Flanger::default() };
    let at = |amp: f32| {
        let (_, fx) = run(Builtin::Flanger(follow), &crate::test::sine(300.0, amp, 9600));
        fx.changes().0[1]
    };
    let (loud, quiet) = (at(0.9), at(0.01));
    assert!(loud > quiet + 0.4, "the louder input pushes the sweep further: {loud} {quiet}");
    let by_level = |amp: f32| {
        let input = crate::test::sine(1500.0, amp, 24_000);
        let (out, _) = run(Builtin::Flanger(Flanger { feedback: 0.0, mix: 0.5, ..follow }), &input);
        rms(&side(&out[24_000..], 0)) / amp
    };
    assert!((by_level(0.9) - by_level(0.01)).abs() > 0.1, "and moves the notches the sound passes through");
}

#[test]
fn the_phasers_notches_follow_its_stages() {
    for stages in [2, 4, 8, 12, 24] {
        let p = Phaser { stages: stages as f32, depth: 0.0, feedback: 0.0, mix: 0.5, freq: 1000.0, ..Phaser::default() };
        let notches = phaser_notches(&p, 0.0, RATE);
        assert_eq!(notches.len(), stages / 2, "{stages} stages");
        let db = spectrum(Builtin::Phaser(p));
        assert_eq!(dips(&db, -12.0), stages / 2, "{stages} stages make {} notches", stages / 2);
        for hz in notches {
            assert!(db[bin(hz)] < -20.0, "{stages} stages: a notch at {hz:.0} Hz, {} dB", db[bin(hz)]);
        }
    }
    let odd = Phaser { stages: 7.0, ..Phaser::default() };
    assert_eq!(odd.stage_count() % 2, 0, "stages run in pairs");
}

#[test]
fn the_phasers_sweep_and_follower_move_its_notches() {
    let follow = Phaser { depth: 0.0, env_amount: 0.5, freq: 400.0, ..Phaser::default() };
    let octaves = |amp: f32| {
        let (_, fx) = run(Builtin::Phaser(follow), &crate::test::sine(300.0, amp, 9600));
        let r = fx.changes().0;
        (r[1], r[2])
    };
    let (loud, quiet) = (octaves(0.9), octaves(0.01));
    assert!(loud.0 > quiet.0 + 1.0, "louder input lifts the notches: {loud:?} {quiet:?}");
    let swept = Phaser { depth: 2.0, rate_hz: 1.0, spread: 0.5, ..Phaser::default() };
    let mut fx = Fx::new(&Builtin::Phaser(swept), RATE, 120.0);
    let mut apart = 0.0f32;
    let mut range = (0.0f32, 0.0f32);
    for _ in 0..48 {
        let mut buf = vec![0.0; 2 * 1000];
        fx.process(&mut buf);
        let r = fx.changes().0;
        apart = apart.max((r[1] - r[2]).abs());
        range = (range.0.min(r[1]), range.1.max(r[1]));
    }
    assert!(range.0 < -1.9 && range.1 > 1.9, "two octaves each way: {range:?}");
    assert!(apart > 2.5, "a quarter turn's stereo offset puts the sides apart: {apart}");
}

#[test]
fn the_mix_crossfades_dry_and_wet() {
    let input = noise(4800, 0.5);
    for b in [Builtin::Chorus(Chorus { mix: 0.0, ..Chorus::default() }), Builtin::Flanger(Flanger { mix: 0.0, ..Flanger::default() }), Builtin::Phaser(Phaser { mix: 0.0, ..Phaser::default() })] {
        let (out, _) = run(b, &input);
        assert!(out.iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-6), "{} at no mix is dry", b.kind());
    }
    let wet = Flanger { mix: 1.0, manual: 1.0, depth: 0.0, delay_ms: 1.0, feedback: 0.0, ..Flanger::default() };
    let (out, _) = run(Builtin::Flanger(wet), &input);
    assert!(out[2 * 48..].iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-5), "all wet is the delayed sound alone");
    let half = run(Builtin::Flanger(Flanger { mix: 0.5, ..wet }), &input).0;
    assert!(half[2 * 48..].iter().zip(&input).zip(&input[2 * 48..]).all(|((h, late), now)| (h - 0.5 * (late + now)).abs() < 1e-5), "half of each");
}
