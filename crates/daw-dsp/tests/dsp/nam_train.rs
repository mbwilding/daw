//! The NAM trainer: what it writes plays back the same through `Model`, and it learns.

use daw_dsp::nam::train::{Dataset, Progress, Size, TrainConfig, train};
use daw_dsp::nam::{Metadata, Model};
use std::time::Instant;

const RATE: f64 = 48000.0;

/// Noise whose level jumps every 2048 samples, so every part of a curve gets exercised.
fn signal(n: usize, seed: u64) -> Vec<f32> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut gain = 0.5;
    (0..n)
        .map(|i| {
            if i % 2048 == 0 {
                gain = 0.02 + 0.98 * next() * next();
            }
            gain * (2.0 * next() - 1.0)
        })
        .collect()
}

/// A soft clipper whose drive follows `drive`, then a one-pole low pass at 3 kHz.
fn gear(x: &[f32], drive: impl Fn(usize) -> f32) -> Vec<f32> {
    let a = 1.0 - (-std::f32::consts::TAU * 3000.0 / RATE as f32).exp();
    let mut y = 0.0;
    x.iter()
        .enumerate()
        .map(|(i, &x)| {
            y += a * ((drive(i) * x).tanh() * 0.5 - y);
            y
        })
        .collect()
}

fn play(json: &str, inputs: &[&[f32]]) -> Vec<f32> {
    let mut m = Model::parse(json).unwrap();
    m.prepare(64);
    let mut out = vec![0.0; inputs[0].len()];
    m.process(inputs, &mut out);
    out
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

fn quick(size: Size, epochs: usize) -> TrainConfig {
    TrainConfig { size, epochs, batch: 8, segment: 2048, threads: 0, ..TrainConfig::default() }
}

#[test]
fn what_it_writes_plays_back_the_same() {
    let x = signal(24000, 1);
    let knob: Vec<f32> = (0..x.len()).map(|i| (i / 3000 % 2) as f32).collect();
    let y = gear(&x, |i| 1.0 + 4.0 * knob[i]);
    let meta = Metadata { name: Some("Test".into()), modeled_by: Some("daw".into()), gear_type: Some("pedal".into()), ..Metadata::default() };
    for knobs in [vec![], vec![&knob[..]]] {
        let data = Dataset { input: &x, target: &y, knobs: knobs.clone(), validation: 20000..24000 };
        let t = train(&quick(Size::Nano, 1), &data, &meta, |_| true).unwrap();
        let json = t.to_nam_json();
        let ins: Vec<&[f32]> = std::iter::once(&x[..]).chain(knobs.iter().copied()).collect();
        let want = t.render(&x, &knobs);
        let got = play(&json, &ins);
        let peak = want.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let err = worst(&want, &got);
        println!("{} knobs: playback differs by {err:.2e} (peak {peak:.3})", knobs.len());
        assert!(err < 1e-5 * peak.max(1.0), "{err}");

        let m = Model::parse(&json).unwrap();
        assert_eq!(m.inputs(), 1 + knobs.len());
        assert_eq!(m.sample_rate(), Some(RATE));
        assert_eq!(m.metadata().name.as_deref(), Some("Test"));
        assert_eq!(m.metadata().gear_type.as_deref(), Some("pedal"));
        assert!(m.loudness().is_some_and(f32::is_finite));
        assert_eq!(m.metadata().knobs.len(), knobs.len());
        if let Some(k) = m.metadata().knobs.first() {
            assert_eq!((k.name.as_str(), k.min, k.max), ("Knob 1", 0.0, 1.0));
        }
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["metadata"]["training"]["validation_esr"].as_f64().unwrap() as f32, t.esr());
    }
}

#[test]
fn loss_falls() {
    let x = signal(48000, 2);
    let y = gear(&x, |_| 3.0);
    let data = Dataset { input: &x, target: &y, knobs: vec![], validation: 40000..48000 };
    let mut esrs = Vec::new();
    let cfg = TrainConfig { batch: 4, segment: 1024, ..quick(Size::Nano, 4) };
    let t = train(&cfg, &data, &Metadata::default(), |p: Progress| {
        esrs.extend(p.esr);
        true
    })
    .unwrap();
    println!("ESR by epoch {esrs:?}");
    assert!(esrs[3] < 0.7 * esrs[0]);
    assert_eq!(t.esr(), esrs.iter().copied().fold(f32::INFINITY, f32::min));
}

#[test]
fn stopping_early_keeps_a_model() {
    let x = signal(30000, 3);
    let y = gear(&x, |_| 2.0);
    let data = Dataset { input: &x, target: &y, knobs: vec![], validation: 0..0 };
    let mut calls = 0;
    let t = train(&quick(Size::Nano, 50), &data, &Metadata::default(), |_| {
        calls += 1;
        calls < 2
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert!(t.esr().is_finite());
    assert!(train(&quick(Size::Nano, 1), &Dataset { input: &x[..100], target: &y[..100], knobs: vec![], validation: 0..0 }, &Metadata::default(), |_| true).is_err());
}

/// A soft clipper and a low pass, learnt to under 1% ESR in a few seconds.
#[test]
#[ignore = "slow; run with --release"]
fn learns_a_soft_clipper() {
    let x = signal(48000 * 8, 4);
    let y = gear(&x, |_| 3.0);
    let data = Dataset { input: &x, target: &y, knobs: vec![], validation: 48000 * 7..48000 * 8 };
    let start = Instant::now();
    let cfg = TrainConfig { size: Size::Feather, epochs: 150, batch: 16, segment: 8192, ..TrainConfig::default() };
    let t = train(&cfg, &data, &Metadata::default(), |p| {
        if let Some(e) = p.esr
            && p.epoch % 25 == 24
        {
            println!("epoch {} ESR {e:.4}", p.epoch + 1);
        }
        true
    })
    .unwrap();
    println!("feather: ESR {:.4} in {:.1?}", t.esr(), start.elapsed());
    assert!(t.esr() < 0.01);
}

/// One knob sets the drive, and the model follows it.
#[test]
#[ignore = "slow; run with --release"]
fn learns_a_drive_knob() {
    let x = signal(48000 * 16, 5);
    let knob: Vec<f32> = (0..x.len()).map(|i| ((i / 6000) % 5) as f32 / 4.0).collect();
    let y = gear(&x, |i| 1.0 + 7.0 * knob[i]);
    let data = Dataset { input: &x, target: &y, knobs: vec![&knob], validation: 48000 * 15..48000 * 16 };
    let start = Instant::now();
    let cfg = TrainConfig { size: Size::Feather, epochs: 120, batch: 16, segment: 8192, ..TrainConfig::default() };
    let t = train(&cfg, &data, &Metadata::default(), |_| true).unwrap();
    println!("feather with a knob: ESR {:.4} in {:.1?}", t.esr(), start.elapsed());
    assert!(t.esr() < 0.03);
    let probe = signal(24000, 6);
    let low = t.render(&probe, &[&vec![0.0; probe.len()]]);
    let high = t.render(&probe, &[&vec![1.0; probe.len()]]);
    let (want_low, want_high) = (gear(&probe, |_| 1.0), gear(&probe, |_| 8.0));
    let (lo, hi, crossed) = (esr(&low, &want_low), esr(&high, &want_high), esr(&low, &want_high));
    println!("ESR with the knob at 0: {lo:.4}, at 1: {hi:.4}, at 0 against the gear at 1: {crossed:.4}");
    assert!(lo < 0.05 && hi < 0.05 && crossed > 0.3);
}

fn esr(y: &[f32], t: &[f32]) -> f32 {
    y.iter().zip(t).map(|(y, t)| (y - t) * (y - t)).sum::<f32>() / t.iter().map(|t| t * t).sum::<f32>()
}

/// Training throughput for each size: output samples a second over a few full-size steps.
#[test]
#[ignore = "benchmark; run with --release"]
fn throughput() {
    let x = signal(48000 * 60, 7);
    let y = gear(&x, |_| 3.0);
    let threads: usize = std::env::var("NAM_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(0);
    for size in Size::ALL {
        let cfg = TrainConfig { size, epochs: 1, batch: 16, segment: 8192, threads, ..TrainConfig::default() };
        let data = Dataset { input: &x, target: &y, knobs: vec![], validation: 0..0 };
        let mut marks = Vec::new();
        let start = Instant::now();
        train(&cfg, &data, &Metadata::default(), |p| {
            marks.push(Instant::now());
            p.step < 21
        })
        .unwrap();
        let timed = (marks[20] - marks[0]).as_secs_f64();
        let rate = 20.0 * 16.0 * 8192.0 / timed;
        let three_minutes = 48000.0 * 180.0;
        println!("{:8}: {:>9.0} samples/s, an epoch of 3 minutes takes {:.1} s, 100 epochs {:.1} min (total {:.1?})", size.name(), rate, three_minutes / rate, 100.0 * three_minutes / rate / 60.0, start.elapsed());
    }
}
