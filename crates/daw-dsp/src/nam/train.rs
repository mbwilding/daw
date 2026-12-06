//! Trains NAM's WaveNet on the CPU and writes the `.nam` file. The forward pass runs whole
//! segments through the matrix kernels playback uses, the backward pass is written out by hand,
//! and Adam steps on gradients summed over a batch split across threads. Weights are kept flat
//! in the order `wavenet.rs` loads them, so the file is the vector plus the config.

use super::{Knob, Metadata, kernel, stft};
use crate::synth::wavetable_edit::Rng;
use serde_json::{Map, Value, json};
use std::iter;
use std::ops::Range;
use std::thread;

const KERNEL: usize = 3;
const HEAD_SCALE: f32 = 0.02;
pub const MAX_KNOBS: usize = 8;

/// NAM's A1 WaveNet sizes, as its trainer defines them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Size {
    #[default]
    Standard,
    Lite,
    Feather,
    Nano,
}

impl Size {
    pub const ALL: [Size; 4] = [Size::Standard, Size::Lite, Size::Feather, Size::Nano];

    pub fn name(self) -> &'static str {
        match self {
            Size::Standard => "standard",
            Size::Lite => "lite",
            Size::Feather => "feather",
            Size::Nano => "nano",
        }
    }

    fn arch(self, inputs: usize) -> Arch {
        let pow = |r: Range<u32>| r.map(|i| 1usize << i);
        let c = match self {
            Size::Standard => 16,
            Size::Lite => 12,
            Size::Feather => 8,
            Size::Nano => 4,
        };
        let (first, second) = match self {
            Size::Standard => (pow(0..10).collect(), pow(0..10).collect()),
            _ => (pow(0..7).collect(), pow(7..10).chain(pow(0..10)).collect()),
        };
        Arch { inputs, arrays: vec![Dims { input: inputs, channels: c, head: c / 2, head_bias: false, dilations: first }, Dims { input: c, channels: c / 2, head: 1, head_bias: true, dilations: second }] }
    }
}

#[derive(Clone, Debug)]
pub struct TrainConfig {
    pub size: Size,
    pub epochs: usize,
    /// Segments per step.
    pub batch: usize,
    /// Output samples per segment; each also reads the receptive field before it.
    pub segment: usize,
    pub lr: f32,
    /// The learning rate shrinks by this fraction every epoch.
    pub lr_decay: f32,
    pub seed: u64,
    pub sample_rate: f64,
    /// Divide the loss by the target's energy, making it ESR rather than MSE.
    pub esr: bool,
    /// Coefficient of the first-order high-pass the second loss term sees.
    pub pre_emphasis: f32,
    /// Weight of the pre-emphasised term; zero leaves it out.
    pub pre_weight: f32,
    /// Weight of NAM's multi resolution spectral term on the pre-emphasised signals, taken
    /// over the target's energy too when `esr` is on, so it weighs against the ESR as NAM's
    /// weighs against its MSE. Zero leaves it out.
    pub spectral_weight: f32,
    /// Threads to use, zero for half the logical cores: past the physical cores, memory
    /// bandwidth runs out and more threads only slow it down.
    pub threads: usize,
}

impl Default for TrainConfig {
    fn default() -> TrainConfig {
        TrainConfig { size: Size::Standard, epochs: 100, batch: 16, segment: 8192, lr: 0.004, lr_decay: 0.007, seed: 0, sample_rate: 48000.0, esr: false, pre_emphasis: 0.85, pre_weight: 0.0, spectral_weight: stft::WEIGHT, threads: 0 }
    }
}

/// What the gear was fed and what came out, sample aligned. Each knob is a row of values, one
/// per sample, that the model takes as an extra input.
pub struct Dataset<'a> {
    pub input: &'a [f32],
    pub target: &'a [f32],
    pub knobs: Vec<&'a [f32]>,
    /// Samples held out of training and scored each epoch. Empty scores the whole recording.
    pub validation: Range<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub epoch: usize,
    pub epochs: usize,
    /// Steps done this epoch, out of `steps`.
    pub step: usize,
    pub steps: usize,
    /// The step's loss, or the epoch's mean at the end of an epoch.
    pub loss: f32,
    /// The validation ESR, given once at the end of each epoch.
    pub esr: Option<f32>,
}

/// Train a model of `data`. `progress` hears after every step and epoch; returning false stops
/// early, keeping the best model so far. `meta` is written into the file, with the loudness
/// filled in when it's missing and knobs named when the data has more than it names.
pub fn train(cfg: &TrainConfig, data: &Dataset, meta: &Metadata, progress: impl FnMut(Progress) -> bool) -> Result<Trained, String> {
    if data.knobs.len() > MAX_KNOBS {
        return Err(format!("at most {MAX_KNOBS} knobs"));
    }
    fit(Net::new(cfg.size.arch(1 + data.knobs.len())), cfg, data, meta, progress)
}

pub struct Trained {
    net: Net,
    weights: Vec<f32>,
    meta: Metadata,
    sample_rate: f64,
    esr: f32,
    training: Value,
}

impl Trained {
    /// ESR on the validation range, or on everything when there was none.
    pub fn esr(&self) -> f32 {
        self.esr
    }

    pub fn metadata(&self) -> &Metadata {
        &self.meta
    }

    /// The model's output for `audio` from silence, the way `Model` plays it after a reset.
    /// Missing knobs read as zero.
    pub fn render(&self, audio: &[f32], knobs: &[&[f32]]) -> Vec<f32> {
        let rows: Vec<&[f32]> = iter::once(audio).chain(knobs.iter().copied()).collect();
        let mut works: Vec<Work> = (0..threads(0)).map(|_| Work::default()).collect();
        self.net.predict(&self.weights, &mut works, &rows, 0..audio.len(), 8192)
    }

    pub fn to_nam_json(&self) -> String {
        let weights: Vec<Value> = self.weights.iter().chain(iter::once(&HEAD_SCALE)).map(|&w| Value::from(w)).collect();
        json!({
            "version": "0.5.4",
            "metadata": metadata_json(&self.meta, self.training.clone()),
            "architecture": "WaveNet",
            "config": self.net.arch.config(),
            "weights": weights,
            "sample_rate": self.sample_rate,
        })
        .to_string()
    }
}

fn metadata_json(meta: &Metadata, training: Value) -> Value {
    let mut m = Map::new();
    meta.write(&mut m);
    m.insert("training".into(), training);
    Value::Object(m)
}

fn threads(want: usize) -> usize {
    match want {
        0 => thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)),
        n => n,
    }
}

fn fit(net: Net, cfg: &TrainConfig, data: &Dataset, meta: &Metadata, mut progress: impl FnMut(Progress) -> bool) -> Result<Trained, String> {
    let n = data.input.len();
    if data.target.len() != n || data.knobs.iter().any(|k| k.len() != n) {
        return Err("the input, target and knobs must be the same length".into());
    }
    if !meta.knobs.is_empty() && meta.knobs.len() != data.knobs.len() {
        return Err(format!("the metadata names {} knobs but the data has {}", meta.knobs.len(), data.knobs.len()));
    }
    let (s, batch) = (cfg.segment.max(1), cfg.batch.max(1));
    let held = data.validation.start.min(n)..data.validation.end.min(n);
    let starts = Starts::new(n, net.lead, s, held.clone()).ok_or_else(|| format!("too little audio outside the validation range for a segment of {s} samples plus the model's receptive field of {}", net.lead + 1))?;
    let check = if held.is_empty() { 0..n } else { held.clone() };
    let rows: Vec<&[f32]> = iter::once(data.input).chain(data.knobs.iter().copied()).collect();
    let mut works: Vec<Work> = (0..threads(cfg.threads).min(batch)).map(|_| Work::default()).collect();
    let mut rng = Rng::new(cfg.seed);
    let mut p = net.init(&mut rng);
    let (mut pt, mut grad) = (vec![0.0; p.len()], vec![0.0; p.len()]);
    let mut adam = Adam::new(p.len());
    let steps = ((n - held.len()) / (s * batch)).max(1);
    let spectral = (cfg.spectral_weight > 0.0).then(|| stft::Spectral::new(&stft::RESOLUTIONS));
    let mut best: Option<(f32, Vec<f32>)> = None;
    let mut picks = vec![0; batch];
    let mut epochs = 0;
    'train: for epoch in 0..cfg.epochs {
        let lr = cfg.lr * (1.0 - cfg.lr_decay).powi(epoch as i32);
        let mut total = 0.0;
        for step in 0..steps {
            picks.iter_mut().for_each(|st| *st = starts.pick(&mut rng));
            net.transpose(&p, &mut pt);
            let b = Batch { rows: &rows, target: data.target, starts: &picks, s, obj: Objective::new(cfg, data.target, &picks, s), spectral: spectral.as_ref() };
            let loss = net.gradient(&p, &pt, &mut works, &b, &mut grad);
            if !loss.is_finite() {
                return Err("training diverged; try a lower learning rate".into());
            }
            adam.step(&mut p, &grad, lr);
            total += loss;
            if !progress(Progress { epoch, epochs: cfg.epochs, step: step + 1, steps, loss: loss as f32, esr: None }) {
                break 'train;
            }
        }
        epochs = epoch + 1;
        let esr = esr(&net.predict(&p, &mut works, &rows, check.clone(), s), &data.target[check.clone()]);
        if best.as_ref().is_none_or(|b| esr < b.0) {
            best = Some((esr, p.clone()));
        }
        if !progress(Progress { epoch, epochs: cfg.epochs, step: steps, steps, loss: (total / steps as f64) as f32, esr: Some(esr) }) {
            break;
        }
    }
    let p = best.map_or(p, |b| b.1);
    let y = net.predict(&p, &mut works, &rows, 0..n, s);
    let mut meta = meta.clone();
    if meta.loudness.is_none() {
        let rms = (y.iter().map(|v| (v * v) as f64).sum::<f64>() / n.max(1) as f64).sqrt();
        meta.loudness = Some((20.0 * rms.max(1e-10).log10()) as f32);
    }
    if meta.knobs.is_empty() {
        meta.knobs = data.knobs.iter().enumerate().map(|(i, k)| Knob::new(format!("Knob {}", i + 1), k.iter().copied().fold(f32::INFINITY, f32::min), k.iter().copied().fold(f32::NEG_INFINITY, f32::max))).collect();
    }
    let esr = esr(&y[check.clone()], &data.target[check]);
    let training = json!({
        "validation_esr": esr,
        "settings": {"architecture": cfg.size.name(), "epochs": epochs, "batch_size": batch, "segment": s, "lr": cfg.lr, "lr_decay": cfg.lr_decay, "esr_loss": cfg.esr, "pre_emphasis": cfg.pre_emphasis, "pre_emphasis_weight": cfg.pre_weight, "pre_emphasis_mrstft_weight": cfg.spectral_weight, "pre_emphasis_mrstft_coef": stft::PRE_EMPHASIS},
    });
    Ok(Trained { net, weights: p, meta, sample_rate: cfg.sample_rate, esr, training })
}

fn esr(y: &[f32], t: &[f32]) -> f32 {
    let (e, p) = y.iter().zip(t).fold((0.0f64, 0.0f64), |(e, p), (&y, &t)| (e + ((y - t) as f64).powi(2), p + (t as f64).powi(2)));
    (e / p.max(1e-30)) as f32
}

/// Where a segment's first output sample may fall: after the receptive field, with nothing it
/// reads inside the validation range.
struct Starts {
    a: Range<usize>,
    b: Range<usize>,
}

impl Starts {
    fn new(n: usize, lead: usize, s: usize, held: Range<usize>) -> Option<Starts> {
        let span = |lo: usize, end: usize| lo..(end + 1).saturating_sub(s).max(lo);
        let (a, b) = if held.is_empty() { (span(lead, n), 0..0) } else { (span(lead, held.start), span(held.end + lead, n)) };
        (!a.is_empty() || !b.is_empty()).then_some(Starts { a, b })
    }

    fn pick(&self, rng: &mut Rng) -> usize {
        let i = rng.below(self.a.len() + self.b.len());
        if i < self.a.len() { self.a.start + i } else { self.b.start + i - self.a.len() }
    }
}

struct Adam {
    m: Vec<f32>,
    v: Vec<f32>,
    t: i32,
}

impl Adam {
    fn new(n: usize) -> Adam {
        Adam { m: vec![0.0; n], v: vec![0.0; n], t: 0 }
    }

    fn step(&mut self, p: &mut [f32], g: &[f32], lr: f32) {
        const B1: f32 = 0.9;
        const B2: f32 = 0.999;
        self.t += 1;
        let (c1, c2) = (1.0 - B1.powi(self.t), 1.0 - B2.powi(self.t));
        for (((p, g), m), v) in p.iter_mut().zip(g).zip(&mut self.m).zip(&mut self.v) {
            *m = B1 * *m + (1.0 - B1) * g;
            *v = B2 * *v + (1.0 - B2) * g * g;
            *p -= lr * (*m / c1) / ((*v / c2).sqrt() + 1e-8);
        }
    }
}

/// The loss of one segment, scaled for the whole batch: mean squared error plus a weighted
/// mean squared error of the pre-emphasised error, each over the target's energy for ESR, plus
/// NAM's weighted spectral term.
#[derive(Clone, Copy)]
struct Objective {
    coef: f32,
    k: f64,
    kp: f64,
    ks: f64,
}

impl Objective {
    fn new(cfg: &TrainConfig, target: &[f32], starts: &[usize], s: usize) -> Objective {
        let (b, a) = (starts.len() as f64, cfg.pre_emphasis);
        let (mut e, mut ep) = (1.0, 1.0);
        if cfg.esr {
            (e, ep) = (0.0, 0.0);
            for &st in starts {
                let t = &target[st..st + s];
                e += t.iter().map(|&v| (v as f64).powi(2)).sum::<f64>();
                ep += t.windows(2).map(|w| ((w[1] - a * w[0]) as f64).powi(2)).sum::<f64>();
            }
            e = (e / (b * s as f64)).max(1e-12);
            ep = (ep / (b * (s.max(2) - 1) as f64)).max(1e-12);
        }
        let kp = if cfg.pre_weight > 0.0 { cfg.pre_weight as f64 / (b * (s.max(2) - 1) as f64 * ep) } else { 0.0 };
        Objective { coef: a, k: 1.0 / (b * s as f64 * e), kp, ks: cfg.spectral_weight as f64 / (b * e) }
    }

    /// The loss, leaving its gradient with respect to `y` in `dy`.
    fn loss(&self, y: &[f32], t: &[f32], dy: &mut Vec<f32>, spectral: Option<(&stft::Spectral, &mut stft::Scratch)>) -> f64 {
        dy.clear();
        let mut sum = 0.0;
        let k2 = (2.0 * self.k) as f32;
        for (&y, &t) in y.iter().zip(t) {
            let e = y - t;
            sum += (e * e) as f64;
            dy.push(k2 * e);
        }
        sum *= self.k;
        if self.kp > 0.0 {
            let (a, kp2) = (self.coef, (2.0 * self.kp) as f32);
            let mut pre = 0.0;
            for i in 1..y.len() {
                let pe = (y[i] - t[i]) - a * (y[i - 1] - t[i - 1]);
                pre += (pe * pe) as f64;
                dy[i] += kp2 * pe;
                dy[i - 1] -= kp2 * a * pe;
            }
            sum += pre * self.kp;
        }
        if let Some((sp, scratch)) = spectral {
            sum += sp.loss(y, t, stft::PRE_EMPHASIS, self.ks, dy, scratch);
        }
        sum
    }
}

#[derive(Clone, Debug)]
struct Dims {
    input: usize,
    channels: usize,
    head: usize,
    head_bias: bool,
    dilations: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Arch {
    inputs: usize,
    arrays: Vec<Dims>,
}

impl Arch {
    fn config(&self) -> Value {
        let layers: Vec<Value> = self
            .arrays
            .iter()
            .map(|a| json!({"input_size": a.input, "condition_size": self.inputs, "head_size": a.head, "channels": a.channels, "kernel_size": KERNEL, "dilations": a.dilations, "activation": "Tanh", "gated": false, "head_bias": a.head_bias}))
            .collect();
        let mut c = json!({"layers": layers, "head": null, "head_scale": HEAD_SCALE});
        if self.inputs > 1 {
            c["in_channels"] = self.inputs.into();
        }
        c
    }
}

/// Where each matrix starts in the flat weights.
struct Layer {
    d: usize,
    conv: usize,
    conv_b: usize,
    mix: usize,
    out: usize,
    out_b: usize,
}

struct Array {
    input: usize,
    c: usize,
    h: usize,
    rechannel: usize,
    layers: Vec<Layer>,
    head: usize,
    head_b: Option<usize>,
}

struct Net {
    arch: Arch,
    inputs: usize,
    arrays: Vec<Array>,
    params: usize,
    /// Input samples each output needs before it: the receptive field less one.
    lead: usize,
}

/// One segment's view of the data as an array sees it: the model's inputs (the condition),
/// what this array reads, and how many outputs survive to the end.
struct Io<'a> {
    inputs: usize,
    cond: &'a [f32],
    n: usize,
    src: &'a [f32],
    n0: usize,
    s: usize,
}

struct Batch<'a> {
    rows: &'a [&'a [f32]],
    target: &'a [f32],
    starts: &'a [usize],
    s: usize,
    obj: Objective,
    spectral: Option<&'a stft::Spectral>,
}

/// A thread's activations, gradient buffers and summed gradient, kept between steps.
#[derive(Default)]
struct Work {
    x: Vec<f32>,
    arrays: Vec<Acts>,
    y: Vec<f32>,
    dy: Vec<f32>,
    back: Back,
    spec: stft::Scratch,
    offs: Vec<usize>,
    grad: Vec<f32>,
    loss: f64,
}

#[derive(Default)]
struct Acts {
    xs: Vec<Vec<f32>>,
    zs: Vec<Vec<f32>>,
    lens: Vec<usize>,
    acc: Vec<f32>,
    head: Vec<f32>,
}

impl Acts {
    fn out(&self) -> &[f32] {
        self.xs.last().expect("an array has layers")
    }

    fn len(&self) -> usize {
        *self.lens.last().expect("an array has layers")
    }
}

#[derive(Default)]
struct Back {
    dx: [Vec<f32>; 2],
    pad: Vec<f32>,
    dacc: Vec<f32>,
    dhead: Vec<f32>,
    ones: Vec<f32>,
    ra: Vec<usize>,
    cb: Vec<usize>,
}

fn sized(v: &mut Vec<f32>, n: usize) -> &mut [f32] {
    v.resize(n, 0.0);
    v
}

fn row_offs(offs: &mut Vec<usize>, rows: usize, stride: usize, start: usize) {
    offs.clear();
    offs.extend((0..rows).map(|i| i * stride + start));
}

/// Offsets of each row's taps, oldest first, or newest first for the transposed convolution.
fn tap_offs(offs: &mut Vec<usize>, rows: usize, stride: usize, d: usize, reverse: bool) {
    offs.clear();
    offs.extend((0..rows).flat_map(|i| (0..KERNEL).map(move |k| i * stride + d * if reverse { KERNEL - 1 - k } else { k })));
}

impl Work {
    /// `inputs` rows of `n` samples from `from`, silent outside the data.
    fn load(&mut self, rows: &[&[f32]], inputs: usize, from: isize, n: usize) {
        for (r, row) in sized(&mut self.x, inputs * n).chunks_exact_mut(n).enumerate() {
            let src = rows.get(r).copied().unwrap_or_default();
            let skip = (-from).clamp(0, n as isize) as usize;
            let start = (from + skip as isize) as usize;
            let take = src.len().saturating_sub(start).min(n - skip);
            row[..skip].fill(0.0);
            row[skip..skip + take].copy_from_slice(&src[start..start + take]);
            row[skip + take..].fill(0.0);
        }
    }
}

impl Net {
    fn new(arch: Arch) -> Net {
        let inputs = arch.inputs;
        let mut at = 0;
        let mut take = |n: usize| {
            at += n;
            at - n
        };
        let arrays: Vec<Array> = arch
            .arrays
            .iter()
            .map(|a| {
                let (c, h) = (a.channels, a.head);
                let rechannel = take(c * a.input);
                let layers = a.dilations.iter().map(|&d| Layer { d, conv: take(c * c * KERNEL), conv_b: take(c), mix: take(c * inputs), out: take(c * c), out_b: take(c) }).collect();
                let head = take(h * c);
                Array { input: a.input, c, h, rechannel, layers, head, head_b: a.head_bias.then(|| take(h)) }
            })
            .collect();
        let lead = arch.arrays.iter().flat_map(|a| &a.dilations).map(|d| (KERNEL - 1) * d).sum();
        Net { inputs, arrays, params: at, lead, arch }
    }

    /// PyTorch's default: uniform within one over the square root of the fan in.
    fn init(&self, rng: &mut Rng) -> Vec<f32> {
        let mut p = vec![0.0; self.params];
        let mut fill = |at: usize, n: usize, fan: usize| {
            let k = 1.0 / (fan as f32).sqrt();
            p[at..at + n].iter_mut().for_each(|v| *v = k * rng.bipolar());
        };
        for a in &self.arrays {
            let c = a.c;
            fill(a.rechannel, c * a.input, a.input);
            for l in &a.layers {
                fill(l.conv, c * c * KERNEL, c * KERNEL);
                fill(l.conv_b, c, c * KERNEL);
                fill(l.mix, c * self.inputs, self.inputs);
                fill(l.out, c * c, c);
                fill(l.out_b, c, c);
            }
            fill(a.head, a.h * c, c);
            if let Some(b) = a.head_b {
                fill(b, a.h, c);
            }
        }
        p
    }

    /// Every matrix transposed in place of the original, for the backward pass.
    fn transpose(&self, p: &[f32], t: &mut [f32]) {
        let mut tr = |at: usize, rows: usize, cols: usize, taps: usize| {
            for o in 0..rows {
                for i in 0..cols {
                    let (src, dst) = (&p[at + (o * cols + i) * taps..][..taps], at + (i * rows + o) * taps);
                    t[dst..dst + taps].copy_from_slice(src);
                }
            }
        };
        for a in &self.arrays {
            tr(a.rechannel, a.c, a.input, 1);
            for l in &a.layers {
                tr(l.conv, a.c, a.c, KERNEL);
                tr(l.out, a.c, a.c, 1);
            }
            tr(a.head, a.h, a.c, 1);
        }
    }

    /// Run `w.x` (`inputs` rows of `n` samples) through, leaving the last `n - lead` outputs in `w.y`.
    fn forward(&self, p: &[f32], w: &mut Work, n: usize) {
        let s = n - self.lead;
        w.arrays.resize_with(self.arrays.len(), Acts::default);
        for (a, arr) in self.arrays.iter().enumerate() {
            let (done, rest) = w.arrays.split_at_mut(a);
            let prev = done.last();
            let io = Io { inputs: self.inputs, cond: &w.x, n, src: prev.map_or(&w.x[..], Acts::out), n0: prev.map_or(n, Acts::len), s };
            arr.forward(p, &io, prev.map(|a| &a.head[..]), &mut rest[0], &mut w.offs);
        }
        w.y.clear();
        w.y.extend(w.arrays[self.arrays.len() - 1].head[..s].iter().map(|v| v * HEAD_SCALE));
    }

    /// Add the gradient of the loss whose gradient with respect to the outputs is `w.dy` to `w.grad`.
    fn backward(&self, t: &[f32], w: &mut Work, n: usize) {
        let s = n - self.lead;
        let b = &mut w.back;
        b.dhead.clear();
        b.dhead.extend(w.dy.iter().map(|v| v * HEAD_SCALE));
        if b.ones.len() < n {
            b.ones.resize(n, 1.0);
        }
        let last = self.arrays.len() - 1;
        for (a, arr) in self.arrays.iter().enumerate().rev() {
            let (done, rest) = w.arrays.split_at(a);
            let prev = done.last();
            let io = Io { inputs: self.inputs, cond: &w.x, n, src: prev.map_or(&w.x[..], Acts::out), n0: rest[0].lens[0], s };
            arr.backward(t, &mut w.grad, &io, &rest[0], a < last, b, a > 0);
        }
    }

    /// The batch's loss, with its gradient in `grad`.
    fn gradient(&self, p: &[f32], pt: &[f32], works: &mut [Work], b: &Batch, grad: &mut [f32]) -> f64 {
        let n = b.s + self.lead;
        let per = b.starts.len().div_ceil(works.len());
        thread::scope(|sc| {
            for (w, part) in works.iter_mut().zip(b.starts.chunks(per)) {
                sc.spawn(move || {
                    w.grad.clear();
                    w.grad.resize(self.params, 0.0);
                    w.loss = 0.0;
                    for &st in part {
                        w.load(b.rows, self.inputs, (st - self.lead) as isize, n);
                        self.forward(p, w, n);
                        w.loss += b.obj.loss(&w.y, &b.target[st..st + b.s], &mut w.dy, b.spectral.map(|sp| (sp, &mut w.spec)));
                        self.backward(pt, w, n);
                    }
                });
            }
        });
        grad.fill(0.0);
        let mut loss = 0.0;
        for (w, _) in works.iter().zip(b.starts.chunks(per)) {
            grad.iter_mut().zip(&w.grad).for_each(|(g, v)| *g += v);
            loss += w.loss;
        }
        loss
    }

    /// The outputs for `range` of `rows`, `chunk` at a time across the workers, each chunk
    /// reading the receptive field before it.
    fn predict(&self, p: &[f32], works: &mut [Work], rows: &[&[f32]], range: Range<usize>, chunk: usize) -> Vec<f32> {
        let mut out = vec![0.0; range.len()];
        let per = out.len().div_ceil(works.len()).max(1);
        thread::scope(|sc| {
            for ((i, part), w) in out.chunks_mut(per).enumerate().zip(works.iter_mut()) {
                let base = range.start + i * per;
                sc.spawn(move || {
                    for (j, piece) in part.chunks_mut(chunk).enumerate() {
                        let n = piece.len() + self.lead;
                        w.load(rows, self.inputs, (base + j * chunk) as isize - self.lead as isize, n);
                        self.forward(p, w, n);
                        piece.copy_from_slice(&w.y);
                    }
                });
            }
        });
        out
    }
}

impl Array {
    /// Each layer's input and activation stay in `acts` for the backward pass. The head only
    /// sums the last `s` samples, the only ones the output sees.
    fn forward(&self, p: &[f32], io: &Io, prev_head: Option<&[f32]>, acts: &mut Acts, offs: &mut Vec<usize>) {
        let (c, s) = (self.c, io.s);
        acts.xs.resize_with(self.layers.len() + 1, Vec::new);
        acts.zs.resize_with(self.layers.len(), Vec::new);
        acts.lens.clear();
        acts.lens.push(io.n0);
        row_offs(offs, self.input, io.n0, 0);
        kernel::gemm(sized(&mut acts.xs[0], c * io.n0), io.n0, c, 1, &p[self.rechannel..][..c * self.input], None, io.src, offs, io.n0);
        let acc = sized(&mut acts.acc, c * s);
        match prev_head {
            Some(h) => acc.copy_from_slice(&h[..c * s]),
            None => acc.fill(0.0),
        }
        for (l, layer) in self.layers.iter().enumerate() {
            let ni = acts.lens[l];
            let no = ni - (KERNEL - 1) * layer.d;
            acts.lens.push(no);
            let (done, rest) = acts.xs.split_at_mut(l + 1);
            let x = &done[l];
            let z = sized(&mut acts.zs[l], c * no);
            tap_offs(offs, c, ni, layer.d, false);
            kernel::gemm(z, no, c, 1, &p[layer.conv..][..c * c * KERNEL], Some(&p[layer.conv_b..][..c]), x, offs, no);
            for (o, row) in z.chunks_exact_mut(no).enumerate() {
                for j in 0..io.inputs {
                    let m = p[layer.mix + o * io.inputs + j];
                    row.iter_mut().zip(&io.cond[j * io.n + io.n - no..][..no]).for_each(|(v, c)| *v += m * c);
                }
                kernel::tanh(row);
            }
            for (a, z) in acc.chunks_exact_mut(s).zip(z.chunks_exact(no)) {
                a.iter_mut().zip(&z[no - s..]).for_each(|(a, z)| *a += z);
            }
            let next = sized(&mut rest[0], c * no);
            row_offs(offs, c, no, 0);
            kernel::gemm(next, no, c, 1, &p[layer.out..][..c * c], Some(&p[layer.out_b..][..c]), z, offs, no);
            for (nx, x) in next.chunks_exact_mut(no).zip(x.chunks_exact(ni)) {
                nx.iter_mut().zip(&x[ni - no..]).for_each(|(a, b)| *a += b);
            }
        }
        row_offs(offs, c, s, 0);
        kernel::gemm(sized(&mut acts.head, self.h * s), s, self.h, 1, &p[self.head..][..self.h * c], self.head_b.map(|b| &p[b..][..self.h]), acc, offs, s);
    }

    /// Takes the gradient of the head's output in `b.dhead` and, when `have_dx`, of the last
    /// layer's output in `b.dx[0]`. Leaves the previous array's in the same places: its head's
    /// in `b.dhead` and, when `want_src`, its last layer's in `b.dx[0]`.
    #[allow(clippy::too_many_arguments)]
    fn backward(&self, t: &[f32], g: &mut [f32], io: &Io, acts: &Acts, mut have_dx: bool, b: &mut Back, want_src: bool) {
        let (c, h, s) = (self.c, self.h, io.s);
        row_offs(&mut b.ra, h, s, 0);
        row_offs(&mut b.cb, c, s, 0);
        kernel::gram(&mut g[self.head..][..h * c], &b.dhead, &b.ra, &acts.acc, &b.cb, s);
        if let Some(hb) = self.head_b {
            kernel::gram(&mut g[hb..][..h], &b.dhead, &b.ra, &b.ones, &[0], s);
        }
        let dacc = sized(&mut b.dacc, c * s);
        kernel::gemm(dacc, s, c, 1, &t[self.head..][..h * c], None, &b.dhead, &b.ra, s);
        for (l, layer) in self.layers.iter().enumerate().rev() {
            let (ni, no) = (acts.lens[l], acts.lens[l + 1]);
            let dd = (KERNEL - 1) * layer.d;
            let ps = no + 2 * dd;
            let [dx, dxl] = &mut b.dx;
            let pad = sized(&mut b.pad, c * ps);
            let z = &acts.zs[l];
            if have_dx {
                row_offs(&mut b.ra, c, no, 0);
                kernel::gemm(&mut pad[dd..], ps, c, 1, &t[layer.out..][..c * c], None, dx, &b.ra, no);
                kernel::gram(&mut g[layer.out..][..c * c], dx, &b.ra, z, &b.ra, no);
                kernel::gram(&mut g[layer.out_b..][..c], dx, &b.ra, &b.ones, &[0], no);
            }
            for (o, row) in pad.chunks_exact_mut(ps).enumerate() {
                row[..dd].fill(0.0);
                row[dd + no..].fill(0.0);
                let row = &mut row[dd..dd + no];
                if !have_dx {
                    row.fill(0.0);
                }
                row[no - s..].iter_mut().zip(&dacc[o * s..][..s]).for_each(|(v, a)| *v += a);
                row.iter_mut().zip(&z[o * no..][..no]).for_each(|(v, z)| *v *= 1.0 - z * z);
            }
            row_offs(&mut b.ra, c, ps, dd);
            tap_offs(&mut b.cb, c, ni, layer.d, false);
            kernel::gram(&mut g[layer.conv..][..c * c * KERNEL], pad, &b.ra, &acts.xs[l], &b.cb, no);
            kernel::gram(&mut g[layer.conv_b..][..c], pad, &b.ra, &b.ones, &[0], no);
            row_offs(&mut b.cb, io.inputs, io.n, io.n - no);
            kernel::gram(&mut g[layer.mix..][..c * io.inputs], pad, &b.ra, io.cond, &b.cb, no);
            tap_offs(&mut b.cb, c, ps, layer.d, true);
            let dxl = sized(dxl, c * ni);
            kernel::gemm(dxl, ni, c, 1, &t[layer.conv..][..c * c * KERNEL], None, pad, &b.cb, ni);
            if have_dx {
                for (a, d) in dxl.chunks_exact_mut(ni).zip(dx.chunks_exact(no)) {
                    a[dd..].iter_mut().zip(d).for_each(|(a, d)| *a += d);
                }
            }
            b.dx.swap(0, 1);
            have_dx = true;
        }
        row_offs(&mut b.ra, c, io.n0, 0);
        row_offs(&mut b.cb, self.input, io.n0, 0);
        kernel::gram(&mut g[self.rechannel..][..c * self.input], &b.dx[0], &b.ra, io.src, &b.cb, io.n0);
        if want_src {
            let [dx0, ds] = &mut b.dx;
            kernel::gemm(sized(ds, self.input * io.n0), io.n0, self.input, 1, &t[self.rechannel..][..c * self.input], None, dx0, &b.ra, io.n0);
            b.dx.swap(0, 1);
        }
        std::mem::swap(&mut b.dacc, &mut b.dhead);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Net {
        Net::new(Arch { inputs: 2, arrays: vec![Dims { input: 2, channels: 3, head: 2, head_bias: false, dilations: vec![1, 2] }, Dims { input: 3, channels: 2, head: 1, head_bias: true, dilations: vec![1, 4] }] })
    }

    /// The forward pass as NAM's PyTorch model writes it, in f64 and without any of the
    /// trainer's shortcuts: valid convolutions shrinking every layer, heads trimmed to fit.
    fn reference(net: &Net, p: &[f64], x: &[Vec<f64>]) -> Vec<f64> {
        let n = x[0].len();
        let mut src = x.to_vec();
        let mut head: Option<Vec<Vec<f64>>> = None;
        for a in &net.arrays {
            let len = src[0].len();
            let mut h: Vec<Vec<f64>> = (0..a.c).map(|o| (0..len).map(|t| (0..a.input).map(|i| p[a.rechannel + o * a.input + i] * src[i][t]).sum()).collect()).collect();
            let mut acc = head.take();
            for l in &a.layers {
                let (ni, no) = (h[0].len(), h[0].len() - 2 * l.d);
                let z: Vec<Vec<f64>> = (0..a.c)
                    .map(|o| {
                        (0..no)
                            .map(|t| {
                                let conv: f64 = (0..a.c).flat_map(|i| (0..KERNEL).map(move |k| (i, k))).map(|(i, k)| p[l.conv + (o * a.c + i) * KERNEL + k] * h[i][t + k * l.d]).sum();
                                let mix: f64 = (0..net.inputs).map(|j| p[l.mix + o * net.inputs + j] * x[j][n - no + t]).sum();
                                (p[l.conv_b + o] + conv + mix).tanh()
                            })
                            .collect()
                    })
                    .collect();
                h = (0..a.c).map(|o| (0..no).map(|t| h[o][t + ni - no] + p[l.out_b + o] + (0..a.c).map(|c| p[l.out + o * a.c + c] * z[c][t]).sum::<f64>()).collect()).collect();
                acc = Some(match acc {
                    None => z,
                    Some(prev) => prev.iter().zip(&z).map(|(p, z)| p[p.len() - no..].iter().zip(z).map(|(p, z)| p + z).collect()).collect(),
                });
            }
            let acc = acc.unwrap();
            head = Some((0..a.h).map(|o| (0..acc[0].len()).map(|t| a.head_b.map_or(0.0, |b| p[b + o]) + (0..a.c).map(|c| p[a.head + o * a.c + c] * acc[c][t]).sum::<f64>()).collect()).collect());
            src = h;
        }
        head.unwrap()[0].iter().map(|v| v * HEAD_SCALE as f64).collect()
    }

    fn reference_loss(obj: &Objective, y: &[f64], t: &[f32]) -> f64 {
        let e: Vec<f64> = y.iter().zip(t).map(|(y, &t)| y - t as f64).collect();
        let mse: f64 = e.iter().map(|e| e * e).sum::<f64>() * obj.k;
        let pre: f64 = e.windows(2).map(|w| (w[1] - obj.coef as f64 * w[0]).powi(2)).sum::<f64>() * obj.kp;
        mse + pre
    }

    #[test]
    fn gradient_matches_finite_differences() {
        let net = tiny();
        let mut rng = Rng::new(7);
        let p = net.init(&mut rng);
        let s = 40;
        let n = s + net.lead;
        let rows: Vec<Vec<f32>> = (0..net.inputs).map(|_| (0..n).map(|_| rng.bipolar()).collect()).collect();
        let target: Vec<f32> = (0..n).map(|_| 0.05 * rng.bipolar()).collect();
        let cfg = TrainConfig { esr: true, pre_weight: 0.5, spectral_weight: 0.0, ..TrainConfig::default() };
        let starts = [net.lead];
        let obj = Objective::new(&cfg, &target, &starts, s);
        let views: Vec<&[f32]> = rows.iter().map(Vec::as_slice).collect();
        let mut pt = vec![0.0; p.len()];
        net.transpose(&p, &mut pt);
        let mut grad = vec![0.0; p.len()];
        let mut works = vec![Work::default()];
        let b = Batch { rows: &views, target: &target, starts: &starts, s, obj, spectral: None };
        let loss = net.gradient(&p, &pt, &mut works, &b, &mut grad);

        let x: Vec<Vec<f64>> = rows.iter().map(|r| r.iter().map(|&v| v as f64).collect()).collect();
        let mut q: Vec<f64> = p.iter().map(|&v| v as f64).collect();
        let t = &target[net.lead..];
        let y = reference(&net, &q, &x);
        let fwd = y.iter().zip(&works[0].y).map(|(a, &b)| (a - b as f64).abs()).fold(0.0, f64::max);
        assert!(fwd < 1e-6, "forward differs from the reference by {fwd:e}");
        assert!((reference_loss(&obj, &y, t) - loss).abs() < 1e-6 * loss.abs());

        let (mut worst, mut biggest) = (0.0f64, 0.0f64);
        for i in 0..q.len() {
            let h = 1e-6;
            let v = q[i];
            q[i] = v + h;
            let up = reference_loss(&obj, &reference(&net, &q, &x), t);
            q[i] = v - h;
            let down = reference_loss(&obj, &reference(&net, &q, &x), t);
            q[i] = v;
            let numeric = (up - down) / (2.0 * h);
            worst = worst.max((numeric - grad[i] as f64).abs());
            biggest = biggest.max(numeric.abs());
        }
        let rel = worst / biggest;
        println!("{} parameters, worst gradient error {worst:.3e} of {biggest:.3e} ({rel:.2e} relative)", q.len());
        assert!(rel < 1e-5);
    }

    #[test]
    fn the_sizes_are_nams_a1_wavenets() {
        let nam = |c: usize, h: usize, first: &[usize], second: &[usize]| {
            json!([
                {"input_size": 1, "condition_size": 1, "channels": c, "head_size": h, "kernel_size": 3, "dilations": first, "activation": "Tanh", "gated": false, "head_bias": false},
                {"input_size": c, "condition_size": 1, "channels": h, "head_size": 1, "kernel_size": 3, "dilations": second, "activation": "Tanh", "gated": false, "head_bias": true},
            ])
        };
        let full: Vec<usize> = (0..10).map(|i| 1 << i).collect();
        let short: Vec<usize> = (0..7).map(|i| 1 << i).collect();
        let long: Vec<usize> = [128, 256, 512].into_iter().chain(full.iter().copied()).collect();
        for (size, want) in [(Size::Standard, nam(16, 8, &full, &full)), (Size::Lite, nam(12, 6, &short, &long)), (Size::Feather, nam(8, 4, &short, &long)), (Size::Nano, nam(4, 2, &short, &long))] {
            let c = size.arch(1).config();
            assert_eq!(c["layers"], want, "{}", size.name());
            assert!((c["head_scale"].as_f64().unwrap() - 0.02).abs() < 1e-8);
            assert!(c.get("in_channels").is_none());
        }
        assert_eq!(Size::Nano.arch(3).config()["in_channels"], json!(3), "a knob is another input and condition channel");
    }

    #[test]
    fn the_spectral_term_reaches_the_weights() {
        let net = tiny();
        let mut rng = Rng::new(3);
        let p = net.init(&mut rng);
        let s = 300;
        let n = s + net.lead;
        let rows: Vec<Vec<f32>> = (0..net.inputs).map(|_| (0..n).map(|_| rng.bipolar()).collect()).collect();
        let target: Vec<f32> = (0..n).map(|i| 0.05 * (i as f32 * 0.3).sin()).collect();
        let views: Vec<&[f32]> = rows.iter().map(Vec::as_slice).collect();
        let sp = stft::Spectral::new(&[(64, 8, 40), (128, 16, 96)]);
        let starts = [net.lead];
        let obj = Objective { coef: 0.85, k: 0.0, kp: 0.0, ks: 1.0 };
        let mut works = vec![Work::default()];
        let loss = |q: &[f32], grad: &mut [f32], works: &mut Vec<Work>| {
            let mut qt = vec![0.0; q.len()];
            net.transpose(q, &mut qt);
            let b = Batch { rows: &views, target: &target, starts: &starts, s, obj, spectral: Some(&sp) };
            net.gradient(q, &qt, works, &b, grad)
        };
        let mut grad = vec![0.0; p.len()];
        let at = loss(&p, &mut grad, &mut works);
        assert!(at > 0.0);
        let dir: Vec<f32> = grad.iter().map(|g| g / grad.iter().map(|g| g * g).sum::<f32>().sqrt()).collect();
        let h = 1e-3;
        let moved = |sign: f32, works: &mut Vec<Work>| loss(&p.iter().zip(&dir).map(|(p, d)| p + sign * h * d).collect::<Vec<_>>(), &mut vec![0.0; p.len()], works);
        let numeric = (moved(1.0, &mut works) - moved(-1.0, &mut works)) / (2.0 * h as f64);
        let analytic: f64 = grad.iter().zip(&dir).map(|(g, d)| (g * d) as f64).sum();
        assert!((numeric / analytic - 1.0).abs() < 0.05, "{numeric} against {analytic}");
        assert!(moved(-1.0, &mut works) < at, "a step down the gradient lowers it");
    }

}
