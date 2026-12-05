//! The filter effect: up to four state variable filters in an analogue style, each driven into
//! its own saturation, delayed, levelled and panned, routed in series, in parallel or mixes of
//! both on both channels, left and right or mid and side, optionally at four times the rate.

use crate::multiband::balance;
use crate::oversample::Oversampler;
use crate::synth::filter::{Tuned, VoiceFilter, soft as clip};
use daw_core::fx::{FILTER_FX_FILTERS as FILTERS, FILTER_LONGEST_DELAY, FilterBand, FilterFx, FilterFxShape, FilterMode, FilterStyle};
use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{PI, SQRT_2};

/// How many times the rate the filters run at in high quality.
pub const FACTOR: usize = 4;
const K24: [f32; 2] = [1.847_759, 0.765_367];
const K48: [f32; 4] = [1.961_571, 1.662_939, 1.111_14, 0.390_181];
/// A bell's or shelf's Q at each slope, before the peak narrows it.
const SHELF_Q: [f32; 4] = [0.35, 0.7, 1.4, 2.8];
/// How long the input must be silent before self oscillation is quietened, in seconds.
const SILENCE: f32 = 0.1;

#[inline]
fn soft(x: f32, sat: f32) -> f32 {
    if sat <= 0.0 { x } else { clip(x * sat) / sat }
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// The pitch a note asks a key tracked frequency to move by, as a ratio from middle C.
fn track(note: Option<u8>, amount: f32) -> f32 {
    note.map_or(1.0, |n| ((n as f32 - 60.0) / 12.0 * amount).exp2())
}

/// A style's character: how hard the input and the resonance saturate, how much the
/// resonance holds itself back as it grows, and how far the band output bends the input.
#[derive(Clone, Copy, Default)]
struct Voice {
    sat: f32,
    hold: f32,
    bend: f32,
}

/// What a filter's settings make of it at a rate: the parts the audio and the drawing share.
#[derive(Clone, Copy, Default)]
struct Design {
    shape: FilterFxShape,
    /// State variable stages, or none for a one pole filter.
    stages: usize,
    k: [f32; 4],
    /// The band pass output's gain per stage.
    bp: [f32; 4],
    /// How the bell and shelves mix the input, band and low outputs.
    m: [f32; 3],
    /// Each side's frequency warped to the rate, the shelves' offset included.
    g: [f32; 2],
    voice: Voice,
    pre: f32,
    post: f32,
    /// The delay in samples and each side's output gain.
    delay: f32,
    gain: [f32; 2],
    /// Each side's frequency, for a Synthesiser type.
    fc: [f32; 2],
}

fn design(b: &FilterBand, split: bool, rate: f32) -> Design {
    use FilterFxShape::*;
    let shape = b.shape;
    let slope = shape.slope(b.slope);
    let stages = match (shape, slope) {
        (Synth, _) | (LowPass | HighPass | AllPass, 6) => 0,
        (Bell | LowShelf | HighShelf, _) | (_, 6 | 12) => 1,
        (_, 24) => 2,
        _ => 4,
    };
    let clean = b.style == FilterStyle::Clean;
    let (sat, hold, bend) = b.style.voice();
    let drive = b.drive.clamp(0.0, 1.0);
    let voice = Voice { sat: sat * (1.0 + 2.0 * drive), hold, bend };
    let pre = if clean { 1.0 } else { 1.0 + 4.0 * drive };
    let peak = b.peak.clamp(0.0, 1.0);
    let lowest = if clean { 0.03 } else { -0.04 };
    let res = |base: f32| base * (1.0 - peak) + lowest * peak;
    let mut k = [SQRT_2; 4];
    let mut bp = [1.0; 4];
    let mut m = [0.0; 3];
    let mut scale = 1.0;
    match shape {
        LowPass | HighPass => {
            let base: &[f32] = match stages {
                2 => &K24,
                4 => &K48,
                _ => &[SQRT_2],
            };
            k[..base.len()].copy_from_slice(base);
            k[base.len() - 1] = res(base[base.len() - 1]);
        }
        BandPass | Notch | AllPass => {
            let r = res(SQRT_2);
            let r = if shape == BandPass { r } else { r.max(0.05) };
            k = [r; 4];
            bp = [r.max(0.15); 4];
        }
        Bell | LowShelf | HighShelf => {
            let q = SHELF_Q[[6, 12, 24, 48].iter().position(|s| *s == slope).unwrap_or(1)] * (1.0 + 3.0 * peak);
            let a = db(b.gain_db.clamp(-30.0, 30.0) / 2.0);
            match shape {
                Bell => {
                    k[0] = 1.0 / (q * a);
                    m = [1.0, k[0] * (a * a - 1.0), 0.0];
                }
                LowShelf => {
                    k[0] = 1.0 / q;
                    scale = 1.0 / a.sqrt();
                    m = [1.0, k[0] * (a - 1.0), a * a - 1.0];
                }
                _ => {
                    k[0] = 1.0 / q;
                    scale = a.sqrt();
                    m = [a * a, k[0] * (1.0 - a) * a, 1.0 - a * a];
                }
            }
        }
        Synth => {}
    }
    let fc = if split { [b.freq; 2] } else { b.side_freqs() };
    let g = fc.map(|f| (PI * f.clamp(10.0, rate * 0.49) / rate).tan() * scale);
    let level = db(b.level_db);
    let gain = if split { [level; 2] } else { balance(b.out_pan).map(|x| x * level) };
    Design { shape, stages, k, bp, m, g, voice, pre, post: pre.powf(-0.8), delay: b.delay_ms.clamp(0.0, FILTER_LONGEST_DELAY) * 0.001 * rate, gain, fc }
}

/// The filters in use on one channel, in order, and how the routing groups them.
#[derive(Clone, Copy, Default)]
struct Plan {
    order: [usize; FILTERS],
    n: usize,
    groups: [usize; FILTERS],
    k: usize,
    series: bool,
}

fn plan(f: &FilterFx, c: usize) -> Plan {
    let (order, n) = f.chain(c);
    let (groups, k, series) = f.running_routing().groups(n);
    Plan { order, n, groups, k, series }
}

/// Run `x` through the plan's filters: `run` runs filter `i`.
#[inline]
fn route<T: Copy + Default + std::ops::Add<Output = T>>(p: &Plan, x: T, mut run: impl FnMut(usize, T) -> T) -> T {
    let mut at = 0;
    let mut out = if p.series { x } else { T::default() };
    for &size in &p.groups[..p.k] {
        let group = &p.order[at..at + size];
        at += size;
        if p.series {
            out = group.iter().fold(T::default(), |sum, &i| sum + run(i, out));
        } else {
            out = out + group.iter().fold(x, |v, &i| run(i, v));
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// One step at `g` and damping `k` in `v`'s voice: the driven input, band and low outputs
    /// and the damping it ran at.
    #[inline]
    fn tick(&mut self, x: f32, g: f32, k: f32, v: Voice) -> (f32, f32, f32, f32) {
        let v0 = soft(x + v.bend * self.ic1 * 0.5, v.sat);
        let k = k + v.hold * (self.ic1 * k).abs().min(4.0) * 0.25;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = v0 - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = soft(2.0 * v1 - self.ic1, v.sat * 0.5).clamp(-16.0, 16.0);
        self.ic2 = (2.0 * v2 - self.ic2).clamp(-16.0, 16.0);
        (v0, v1, v2, k)
    }
}

/// A short delay line read between samples.
struct Line {
    buf: Box<[f32]>,
    at: usize,
}

impl Line {
    fn new(len: usize) -> Line {
        Line { buf: vec![0.0; len.max(4)].into_boxed_slice(), at: 0 }
    }

    #[inline]
    fn run(&mut self, x: f32, delay: f32) -> f32 {
        let n = self.buf.len();
        self.at = (self.at + 1) % n;
        self.buf[self.at] = x;
        if delay <= 0.0 {
            return x;
        }
        let d = delay.min((n - 2) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.buf[(self.at + n - i) % n];
        let b = self.buf[(self.at + n - i - 1) % n];
        a + (b - a) * f
    }
}

/// One filter running.
struct Band {
    live: bool,
    channels: [bool; 2],
    d: Design,
    /// Where the frequencies, delay and gains are on their way to the design's.
    g: [f32; 2],
    delay: f32,
    gain: [f32; 2],
    svf: [[Svf; 4]; 2],
    one: [f32; 2],
    lines: [Line; 2],
    synth: Option<Box<[VoiceFilter; 2]>>,
    tuned: Tuned,
    fresh: bool,
}

impl Band {
    fn new(lines: usize, synth: bool) -> Band {
        Band {
            live: false,
            channels: [true; 2],
            d: Design::default(),
            g: [0.0; 2],
            delay: 0.0,
            gain: [1.0; 2],
            svf: Default::default(),
            one: [0.0; 2],
            lines: [Line::new(lines), Line::new(lines)],
            synth: synth.then(|| Box::new([VoiceFilter::default(), VoiceFilter::default()])),
            tuned: Tuned::default(),
            fresh: true,
        }
    }

    fn clear(&mut self) {
        self.svf = Default::default();
        self.one = [0.0; 2];
        if let Some(s) = self.synth.as_deref_mut() {
            s.iter_mut().for_each(VoiceFilter::clear);
        }
    }

    fn configure(&mut self, b: &FilterBand, i: usize, mode: FilterMode, note: Option<u8>, key_track: f32, rate: f32) {
        let was = self.live;
        self.live = b.live();
        if !self.live {
            return;
        }
        let split = mode.split();
        let tracked = FilterBand { freq: (b.freq * track(note, key_track)).clamp(10.0, 24_000.0), ..*b };
        let d = design(&tracked, split, rate);
        if !was || d.shape != self.d.shape || d.stages != self.d.stages {
            self.clear();
        }
        self.channels = if split { [FilterFx::channel(i) == 0, FilterFx::channel(i) == 1] } else { [true; 2] };
        if d.shape == FilterFxShape::Synth {
            let f = daw_core::synthesiser::Filter { on: true, kind: b.kind, cutoff: tracked.freq, resonance: b.peak, drive: b.drive, mix: 1.0, var: b.var, ..Default::default() };
            let pan = if split { 0.0 } else { -b.pan };
            self.tuned = Tuned::new(&f, tracked.freq, b.peak, b.drive, 1.0, pan, rate);
        }
        self.d = d;
        if self.fresh || !was {
            (self.g, self.delay, self.gain, self.fresh) = (d.g, d.delay, d.gain, false);
        }
    }

    #[inline]
    fn filter(&mut self, c: usize, x: f32) -> f32 {
        use FilterFxShape::*;
        let d = &self.d;
        let g = self.g[c];
        if d.shape == Synth {
            let Some(vf) = self.synth.as_deref_mut() else { return x };
            let mut frame = [[x, x]];
            vf[c].process(&self.tuned, &mut frame);
            return frame[0][c];
        }
        let x = x * d.pre;
        let y = if d.stages == 0 {
            let v0 = soft(x, d.voice.sat);
            let s = &mut self.one[c];
            let v = (v0 - *s) * g / (1.0 + g);
            let low = v + *s;
            *s = (low + v).clamp(-16.0, 16.0);
            match d.shape {
                HighPass => v0 - low,
                AllPass => 2.0 * low - v0,
                _ => low,
            }
        } else {
            let mut v = x;
            for j in 0..d.stages {
                let (v0, v1, v2, k) = self.svf[c][j].tick(v, g, d.k[j], d.voice);
                v = match d.shape {
                    LowPass => v2,
                    HighPass => v0 - k * v1 - v2,
                    BandPass => d.bp[j] * v1,
                    Notch => v0 - k * v1,
                    AllPass => v0 - 2.0 * k * v1,
                    _ => d.m[0] * v0 + d.m[1] * v1 + d.m[2] * v2,
                };
            }
            v
        };
        y * d.post
    }

    /// Filter, delay and level channel `c`'s `x`, gliding `sm` of the way to the design.
    #[inline]
    fn run(&mut self, c: usize, x: f32, sm: f32) -> f32 {
        if !self.live || !self.channels[c] {
            return x;
        }
        self.g[c] += (self.d.g[c] - self.g[c]) * sm;
        self.gain[c] += (self.d.gain[c] - self.gain[c]) * sm;
        if c == 0 || !self.channels[0] {
            self.delay += (self.d.delay - self.delay) * sm;
        }
        let y = self.filter(c, x);
        let y = if y.is_finite() {
            y
        } else {
            self.clear();
            0.0
        };
        self.lines[c].run(y, self.delay) * self.gain[c]
    }
}

pub struct FilterDsp {
    s: FilterFx,
    rate: f32,
    /// The rate the filters run at.
    high: f32,
    os: Option<Box<Oversampler>>,
    bands: [Band; FILTERS],
    plans: [Plan; 2],
    /// The dry sound, held back as long as oversampling delays the filtered.
    dry: [Line; 2],
    input: [f32; 2],
    output: [f32; 2],
    mix: f32,
    note: Option<u8>,
    silent: usize,
    mute: f32,
    smooth: f32,
    host_smooth: f32,
}

impl FilterDsp {
    pub fn new(s: &FilterFx, rate: f32) -> FilterDsp {
        let os = s.high_quality.then(|| Box::new(Oversampler::new(FACTOR)));
        let high = rate * if s.high_quality { FACTOR as f32 } else { 1.0 };
        let lines = (FILTER_LONGEST_DELAY * 0.001 * high) as usize + 4;
        let mask = s.layout() >> 1;
        let latency = os.as_ref().map_or(0, |o| o.latency());
        let smooth = |r: f32| 1.0 - (-1.0 / (0.002 * r)).exp();
        let mut fx = FilterDsp {
            s: *s,
            rate,
            high,
            os,
            bands: std::array::from_fn(|i| Band::new(lines, mask & 1 << i != 0)),
            plans: [Plan::default(); 2],
            dry: [Line::new(latency + 2), Line::new(latency + 2)],
            input: [1.0; 2],
            output: [1.0; 2],
            mix: s.mix,
            note: None,
            silent: 0,
            mute: 1.0,
            smooth: smooth(high),
            host_smooth: smooth(rate),
        };
        fx.configure(s);
        fx.input = fx.input_to();
        fx.output = fx.output_to();
        fx
    }

    fn input_to(&self) -> [f32; 2] {
        balance(self.s.input_pan).map(|b| b * db(self.s.input_db))
    }

    fn output_to(&self) -> [f32; 2] {
        balance(self.s.output_pan).map(|b| b * db(self.s.output_db))
    }

    pub fn configure(&mut self, s: &FilterFx) {
        self.s = *s;
        for (i, (band, b)) in self.bands.iter_mut().zip(&s.filters).enumerate() {
            band.configure(b, i, s.mode, self.note, s.key_track, self.high);
        }
        self.plans = [plan(s, 0), plan(s, 1)];
    }

    /// A note reached the effect: the frequencies follow it as far as the key tracking asks.
    pub fn note(&mut self, key: u8) {
        self.note = Some(key);
        let s = self.s;
        self.configure(&s);
    }

    pub fn latency(&self) -> usize {
        self.os.as_ref().map_or(0, |o| o.latency())
    }

    #[inline]
    fn wet(bands: &mut [Band; FILTERS], plans: &[Plan; 2], x: [f32; 2], sm: f32) -> [f32; 2] {
        [0, 1].map(|c| route(&plans[c], x[c], |i, v| bands[i].run(c, v, sm)))
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let (input, output) = (self.input_to(), self.output_to());
        let mid_side = self.s.mode == FilterMode::MidSide;
        let quiet = (SILENCE * self.rate) as usize;
        let (fall, rise) = (1.0 / (0.03 * self.rate), 1.0 / (0.002 * self.rate));
        let hs = self.host_smooth;
        let latency = self.latency() as f32;
        for f in buf.as_chunks_mut::<2>().0 {
            for c in 0..2 {
                self.input[c] += (input[c] - self.input[c]) * hs;
                self.output[c] += (output[c] - self.output[c]) * hs;
            }
            self.mix += (self.s.mix - self.mix) * hs;
            let dry = *f;
            let mut x = [f[0] * self.input[0], f[1] * self.input[1]];
            if mid_side {
                x = [(x[0] + x[1]) * 0.5, (x[0] - x[1]) * 0.5];
            }
            self.silent = if x[0].abs().max(x[1].abs()) < 1e-5 { self.silent + 1 } else { 0 };
            let muting = self.s.auto_mute && self.silent > quiet;
            if muting {
                if self.mute > 0.0 {
                    self.mute = (self.mute - fall).max(0.0);
                    if self.mute == 0.0 {
                        self.bands.iter_mut().for_each(Band::clear);
                    }
                }
            } else {
                self.mute = (self.mute + rise).min(1.0);
            }
            let mut y = match self.os.as_deref_mut() {
                Some(os) => {
                    for h in os.up(x).iter_mut() {
                        *h = Self::wet(&mut self.bands, &self.plans, *h, self.smooth);
                    }
                    os.down()
                }
                None => Self::wet(&mut self.bands, &self.plans, x, self.smooth),
            };
            if mid_side {
                y = [y[0] + y[1], y[0] - y[1]];
            }
            let dry = [self.dry[0].run(dry[0], latency), self.dry[1].run(dry[1], latency)];
            let mix = self.mix;
            for c in 0..2 {
                f[c] = dry[c] * (1.0 - mix) + y[c] * self.output[c] * self.mute * mix;
            }
        }
    }
}

/// One filter's response on channel `c` at each of `freqs`, as complex gains.
fn band_response(b: &FilterBand, split: bool, rate: f32, freqs: &[f32], c: usize) -> Vec<C> {
    use FilterFxShape::*;
    let one = C::new(1.0, 0.0);
    if !b.live() {
        return vec![one; freqs.len()];
    }
    let d = design(b, split, rate);
    let synth = (d.shape == Synth).then(|| {
        let f = daw_core::synthesiser::Filter { on: true, kind: b.kind, cutoff: d.fc[c], resonance: b.peak, var: b.var, mix: 1.0, ..Default::default() };
        crate::synth::filter_response(&f, freqs)
    });
    freqs
        .iter()
        .enumerate()
        .map(|(n, &hz)| {
            let h = if let Some(mags) = &synth {
                C::new(mags[n], 0.0)
            } else {
                let s = C::new(0.0, (PI * hz.min(rate * 0.499) / rate).tan() / d.g[c].max(1e-9));
                let mut h = one;
                if d.stages == 0 {
                    let low = one / (one + s);
                    h = match d.shape {
                        HighPass => s * low,
                        AllPass => (one - s) * low,
                        _ => low,
                    };
                }
                for j in 0..d.stages {
                    let k = d.k[j];
                    let den = s * s + s * k + one;
                    let (v1, v2) = (s / den, one / den);
                    h *= match d.shape {
                        LowPass => v2,
                        HighPass => s * s / den,
                        BandPass => v1 * d.bp[j],
                        Notch => one - v1 * k,
                        AllPass => one - v1 * (2.0 * k),
                        _ => one * d.m[0] + v1 * d.m[1] + v2 * d.m[2],
                    };
                }
                h * (d.pre * d.post)
            };
            let w = 2.0 * PI * hz * d.delay / rate;
            h * C::new(w.cos(), -w.sin()) * d.gain[c]
        })
        .collect()
}

fn to_db(h: C) -> f32 {
    20.0 * h.norm().max(1e-6).log10()
}

/// Filter `i`'s response on channel `c` (left or mid, right or side) at each of `freqs`, in dB.
pub fn filter_fx_band_response(f: &FilterFx, i: usize, rate: f32, freqs: &[f32], c: usize) -> Vec<f32> {
    f.filters.get(i).map_or_else(|| vec![0.0; freqs.len()], |b| band_response(b, f.mode.split(), rate, freqs, c).into_iter().map(to_db).collect())
}

/// What the whole effect does to channel `c` (left or mid, right or side) at each of `freqs`, in
/// dB: the filters as routed, their gains and the mix with the dry sound.
pub fn filter_fx_response(f: &FilterFx, rate: f32, freqs: &[f32], c: usize) -> Vec<f32> {
    let p = plan(f, c);
    let split = f.mode.split();
    let mut curves: [Option<Vec<C>>; FILTERS] = Default::default();
    for &i in &p.order[..p.n] {
        curves[i] = Some(band_response(&f.filters[i], split, rate, freqs, c));
    }
    let pans = if f.mode == FilterMode::MidSide { [1.0; 2] } else { [balance(f.input_pan)[c], balance(f.output_pan)[c]] };
    let gain = db(f.input_db + f.output_db) * pans[0] * pans[1];
    let mix = f.mix.clamp(0.0, 1.0);
    (0..freqs.len())
        .map(|n| {
            let wet = route(&p, C::new(1.0, 0.0), |i, v| curves[i].as_ref().map_or(v, |h| v * h[n]));
            to_db(C::new(1.0 - mix, 0.0) + wet * (gain * mix))
        })
        .collect()
}

#[cfg(test)]
#[path = "filterfx_tests.rs"]
mod tests;
