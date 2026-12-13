//! The wavetable editor's operations, as pure functions over a table of 2048-sample frames:
//! drawing, the FFT area and its menu, frame management, sorting, the SINGLE, ALL and MORPH
//! menus, and importing from audio and images.
//!
//! FFT bins are numbered from 0 for the fundamental. Edits made through a [`Spectrum`] leave
//! the frame band-limited to its 512 bins with no DC, as the oscillator plays it. A "grid" is
//! the editor's grid size, the number of cells across a frame.

use super::tables::{CYCLE, pitch_period};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::f32::consts::{PI, TAU};
use std::ops::Range;
use std::sync::Arc;

pub type Frame = [f32; CYCLE];
pub const MAX_FRAMES: usize = 256;
pub const BINS: usize = 512;

/// A small seeded generator, so random edits come out the same on every machine.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub(crate) fn bipolar(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn wrap(p: f32) -> f32 {
    p - p.floor()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Turns phase `a` toward `b` the short way round.
fn lerp_phase(a: f32, b: f32, t: f32) -> f32 {
    let d = b - a;
    wrap(a + (d - d.round()) * t)
}

/// A frame's harmonics: `mag[h]` is the amplitude of harmonic `h + 1` and `phase[h]` its phase
/// in cycles (0 to 1), so a frame is the sum of `mag[h] · sin(2π((h + 1)·t + phase[h]))`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spectrum {
    pub mag: [f32; BINS],
    pub phase: [f32; BINS],
}

impl Default for Spectrum {
    fn default() -> Spectrum {
        Spectrum { mag: [0.0; BINS], phase: [0.0; BINS] }
    }
}

/// The FFT area's draw options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BinDraw {
    pub even_only: bool,
    pub odd_only: bool,
    pub quarters: bool,
    pub scale_by_bin: bool,
}

impl BinDraw {
    fn skips(self, bin: usize) -> bool {
        let odd = bin.is_multiple_of(2);
        (self.even_only && odd) || (self.odd_only && !odd)
    }

    fn snap(self, v: f32) -> f32 {
        if self.quarters { (v * 4.0).round() / 4.0 } else { v }
    }
}

/// The FFT menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpectrumOp {
    ClearAll,
    /// Clears every bin above this one.
    ClearHf(usize),
    /// Clears every bin below this one.
    ClearLf(usize),
    Saw,
    /// Each of the lowest `bins` on or off at a saw's level, or at half too with `half`.
    RandomizeLow { bins: usize, half: bool, seed: u64 },
    RandomizeAll(u64),
    Gaps(u64),
    ProgressiveFade,
    OctaveUp,
    OctaveDown,
    /// Repeats bins 0 to this one up through the spectrum.
    RepeatGroup(usize),
}

fn saw_level(bin: usize) -> f32 {
    2.0 / (PI * (bin + 1) as f32)
}

impl Spectrum {
    /// The height `bin` is drawn at in the FFT area, 0 to 1: the square root of its amplitude,
    /// times its bin number first with `scale_by_bin` so a saw draws flat.
    pub fn height(&self, bin: usize, draw: BinDraw) -> f32 {
        let m = self.mag[bin];
        if draw.scale_by_bin { (m * (bin + 1) as f32).sqrt() } else { m.sqrt() }
    }

    /// Sets `bin` from a height drawn in the FFT area. False when the options skip it.
    pub fn draw(&mut self, bin: usize, height: f32, draw: BinDraw) -> bool {
        if bin >= BINS || draw.skips(bin) {
            return false;
        }
        let h = draw.snap(height.clamp(0.0, 1.0));
        self.mag[bin] = if draw.scale_by_bin { h * h / (bin + 1) as f32 } else { h * h };
        true
    }

    /// Sets `bin`'s phase (0 to 1) as drawn in the phase area. False when the options skip it.
    pub fn draw_phase(&mut self, bin: usize, phase: f32, draw: BinDraw) -> bool {
        if bin >= BINS || draw.skips(bin) {
            return false;
        }
        self.phase[bin] = wrap(draw.snap(phase));
        true
    }

    pub fn apply(&mut self, op: SpectrumOp) {
        match op {
            SpectrumOp::ClearAll => self.mag.fill(0.0),
            SpectrumOp::ClearHf(bin) => self.mag[(bin + 1).min(BINS)..].fill(0.0),
            SpectrumOp::ClearLf(bin) => self.mag[..bin.min(BINS)].fill(0.0),
            SpectrumOp::Saw => self.mag.iter_mut().enumerate().for_each(|(b, m)| *m = saw_level(b)),
            SpectrumOp::RandomizeLow { bins, half, seed } => {
                let mut rng = Rng::new(seed);
                let steps = if half { 3 } else { 2 };
                for (b, m) in self.mag.iter_mut().enumerate().take(bins) {
                    *m = saw_level(b) * rng.below(steps) as f32 / (steps - 1) as f32;
                }
            }
            SpectrumOp::RandomizeAll(seed) => {
                let mut rng = Rng::new(seed);
                self.mag.iter_mut().enumerate().for_each(|(b, m)| *m = saw_level(b) * rng.unit());
            }
            SpectrumOp::Gaps(seed) => {
                let mut rng = Rng::new(seed);
                let mut on = rng.below(2) == 0;
                let mut run = 0;
                for m in &mut self.mag {
                    if run == 0 {
                        on = !on;
                        run = 1 + rng.below(4);
                    }
                    run -= 1;
                    if !on {
                        *m = 0.0;
                    }
                }
            }
            SpectrumOp::ProgressiveFade => self.mag.iter_mut().enumerate().for_each(|(b, m)| *m *= 1.0 - b as f32 / BINS as f32),
            SpectrumOp::OctaveUp => {
                let old = *self;
                *self = Spectrum::default();
                for b in 0..BINS / 2 {
                    self.mag[2 * b + 1] = old.mag[b];
                    self.phase[2 * b + 1] = old.phase[b];
                }
            }
            SpectrumOp::OctaveDown => {
                let old = *self;
                *self = Spectrum::default();
                for b in 0..BINS / 2 {
                    self.mag[b] = old.mag[2 * b + 1];
                    self.phase[b] = old.phase[2 * b + 1];
                }
            }
            SpectrumOp::RepeatGroup(cursor) => {
                let g = (cursor + 1).min(BINS);
                for b in g..BINS {
                    self.mag[b] = self.mag[b % g];
                    self.phase[b] = self.phase[b % g];
                }
            }
        }
    }
}

/// FFT plans and buffers for frames, made once and reused across an operation.
pub struct Fourier {
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Default for Fourier {
    fn default() -> Fourier {
        Fourier::new()
    }
}

impl Fourier {
    pub fn new() -> Fourier {
        let mut planner = FftPlanner::new();
        let fwd = planner.plan_fft_forward(CYCLE);
        let inv = planner.plan_fft_inverse(CYCLE);
        let scratch = vec![Complex::default(); fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len())];
        Fourier { fwd, inv, buf: vec![Complex::default(); CYCLE], scratch }
    }

    pub fn analyze(&mut self, frame: &Frame) -> Spectrum {
        for (b, s) in self.buf.iter_mut().zip(frame) {
            *b = Complex::new(*s, 0.0);
        }
        self.fwd.process_with_scratch(&mut self.buf, &mut self.scratch);
        let mut spec = Spectrum::default();
        let k = 2.0 / CYCLE as f32;
        for (h, c) in self.buf[1..=BINS].iter().enumerate() {
            spec.mag[h] = c.norm() * k;
            spec.phase[h] = if spec.mag[h] > 1e-7 { wrap((c.arg() + PI / 2.0) / TAU) } else { 0.0 };
        }
        spec
    }

    pub fn synthesize(&mut self, spec: &Spectrum, frame: &mut Frame) {
        self.buf.fill(Complex::default());
        let half = CYCLE as f32 / 2.0;
        for h in 0..BINS {
            let c = Complex::from_polar(spec.mag[h] * half, spec.phase[h] * TAU - PI / 2.0);
            self.buf[h + 1] = c;
            self.buf[CYCLE - h - 1] = c.conj();
        }
        self.inv.process_with_scratch(&mut self.buf, &mut self.scratch);
        for (s, b) in frame.iter_mut().zip(&self.buf) {
            *s = b.re / CYCLE as f32;
        }
    }

    pub fn edit(&mut self, frame: &mut Frame, f: impl FnOnce(&mut Spectrum)) {
        let mut spec = self.analyze(frame);
        f(&mut spec);
        self.synthesize(&spec, frame);
    }
}

pub fn spectrum(frame: &Frame) -> Spectrum {
    Fourier::new().analyze(frame)
}

pub fn set_spectrum(frame: &mut Frame, spec: &Spectrum) {
    Fourier::new().synthesize(spec, frame);
}

/// Runs an FFT menu item on one frame.
pub fn spectrum_op(frame: &mut Frame, op: SpectrumOp) {
    Fourier::new().edit(frame, |s| s.apply(op));
}

// Drawing

/// The drawing tools. Each draws across one grid cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Flat,
    Sine,
    SlopeUp,
    SlopeDown,
    CurveUp,
    CurveDown,
    PeakHalfSine,
    ValleyHalfSine,
    Linear,
    Curved,
    Nudge,
    Noise { seed: u64 },
    Mirror,
}

/// The width in samples of one cell of a grid.
pub fn cell(grid: usize) -> usize {
    CYCLE / grid.clamp(1, CYCLE)
}

/// Draws `tool` across the samples in `cell` at the pointer's height `value` (−1 to 1). Linear
/// and Curved join the cell's ends and ignore `value`; Nudge shifts by it, clipping at ±1;
/// Noise adds noise when it's positive and smooths it away when negative; Mirror copies the
/// cell to the opposite side of the frame's center.
pub fn draw(frame: &mut Frame, cell: Range<usize>, tool: Tool, value: f32) {
    let cell = cell.start.min(CYCLE)..cell.end.min(CYCLE);
    if cell.is_empty() {
        return;
    }
    let len = cell.len() as f32;
    let x0 = cell.start;
    let (a, b) = (frame[x0], frame[cell.end % CYCLE]);
    let old = *frame;
    let mut rng = Rng::new(if let Tool::Noise { seed } = tool { seed } else { 0 });
    for i in cell {
        let t = (i - x0) as f32 / len;
        let s = &mut frame[i];
        *s = match tool {
            Tool::Flat => value,
            Tool::Sine => value * (TAU * t).sin(),
            Tool::SlopeUp => value * (2.0 * t - 1.0),
            Tool::SlopeDown => value * (1.0 - 2.0 * t),
            Tool::CurveUp => value * (PI / 2.0 * t).sin(),
            Tool::CurveDown => value * (PI / 2.0 * t).cos(),
            Tool::PeakHalfSine => value.abs() * (PI * t).sin(),
            Tool::ValleyHalfSine => -value.abs() * (PI * t).sin(),
            Tool::Linear => lerp(a, b, t),
            Tool::Curved => lerp(a, b, 0.5 - 0.5 * (PI * t).cos()),
            Tool::Nudge => (*s + value).clamp(-1.0, 1.0),
            Tool::Noise { .. } if value >= 0.0 => (*s + value * rng.bipolar()).clamp(-1.0, 1.0),
            Tool::Noise { .. } => {
                let near = (0..5).map(|k| old[(i + CYCLE + k - 2) % CYCLE]).sum::<f32>() / 5.0;
                lerp(*s, near, value.abs().min(1.0))
            }
            Tool::Mirror => {
                let v = *s;
                frame[CYCLE - 1 - i] = v;
                continue;
            }
        };
    }
}

// SINGLE and ALL menus

/// The processes the SINGLE menu runs on a frame and the ALL menu on every frame. Fades take a
/// width in samples (see [`cell`]); Filter keeps this many harmonics and Redux holds each
/// sample this many times, both given the grid size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Process {
    Normalize,
    RemoveDc,
    FlipVertical,
    FlipHorizontal,
    ZeroCrossing,
    Silence,
    FadeEdges(usize),
    CrossfadeEdges(usize),
    Filter(usize),
    Redux(usize),
}

fn peak(frame: &Frame) -> f32 {
    frame.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

fn scale(frame: &mut Frame, g: f32) {
    frame.iter_mut().for_each(|v| *v *= g);
}

fn process_with(frame: &mut Frame, op: Process, fourier: &mut Option<Fourier>) {
    match op {
        Process::Normalize => {
            let p = peak(frame);
            if p > 1e-9 {
                scale(frame, 1.0 / p);
            }
        }
        Process::RemoveDc => {
            let mean = (frame.iter().map(|v| *v as f64).sum::<f64>() / CYCLE as f64) as f32;
            frame.iter_mut().for_each(|v| *v -= mean);
        }
        Process::FlipVertical => scale(frame, -1.0),
        Process::FlipHorizontal => frame.reverse(),
        Process::ZeroCrossing => {
            let rising = (0..CYCLE).filter(|&i| frame[(i + CYCLE - 1) % CYCLE] < 0.0 && frame[i] >= 0.0);
            if let Some(i) = rising.min_by_key(|&i| i.min(CYCLE - i)) {
                frame.rotate_left(i);
            }
        }
        Process::Silence => frame.fill(0.0),
        Process::FadeEdges(w) => {
            let w = w.clamp(1, CYCLE / 2);
            for i in 0..w {
                let g = i as f32 / w as f32;
                frame[i] *= g;
                frame[CYCLE - 1 - i] *= g;
            }
        }
        Process::CrossfadeEdges(w) => {
            let w = w.clamp(1, CYCLE / 2);
            for i in 0..w {
                let t = 0.5 * (1.0 - i as f32 / w as f32);
                let (a, b) = (frame[i], frame[CYCLE - 1 - i]);
                frame[i] = lerp(a, b, t);
                frame[CYCLE - 1 - i] = lerp(b, a, t);
            }
        }
        Process::Filter(keep) => fourier.get_or_insert_with(Fourier::new).edit(frame, |s| s.mag[keep.min(BINS)..].fill(0.0)),
        Process::Redux(hold) => {
            for chunk in frame.chunks_mut(hold.max(1)) {
                let v = chunk[0];
                chunk.fill(v);
            }
        }
    }
}

pub fn process(frame: &mut Frame, op: Process) {
    process_with(frame, op, &mut None);
}

pub fn process_all(table: &mut [Frame], op: Process) {
    let mut fourier = None;
    table.iter_mut().for_each(|f| process_with(f, op, &mut fourier));
}

/// Normalize Same: one gain for every frame, from the loudest.
pub fn normalize_same(table: &mut [Frame]) {
    let p = table.iter().map(peak).fold(0.0, f32::max);
    if p > 1e-9 {
        table.iter_mut().for_each(|f| scale(f, 1.0 / p));
    }
}

fn edit_all(table: &mut [Frame], mut f: impl FnMut(usize, &mut Spectrum)) {
    let mut fourier = Fourier::new();
    for (i, frame) in table.iter_mut().enumerate() {
        fourier.edit(frame, |s| f(i, s));
    }
}

pub fn remove_fundamental(table: &mut [Frame]) {
    edit_all(table, |_, s| s.mag[0] = 0.0);
}

/// Clears the lowest `bins` bins of every frame.
pub fn remove_low_spectra(table: &mut [Frame], bins: usize) {
    edit_all(table, |_, s| s.mag[..bins.min(BINS)].fill(0.0));
}

/// Zeroes the phases of the lowest `bins` bins of every frame.
pub fn remove_low_phases(table: &mut [Frame], bins: usize) {
    edit_all(table, |_, s| s.phase[..bins.min(BINS)].fill(0.0));
}

/// Turns every frame so its fundamental's phase is half a cycle, keeping its shape.
pub fn nudge_fundamental(table: &mut [Frame]) {
    edit_all(table, |_, s| {
        if s.mag[0] > 1e-7 {
            let d = 0.5 - s.phase[0];
            s.phase.iter_mut().enumerate().for_each(|(h, p)| *p = wrap(*p + (h + 1) as f32 * d));
        }
    });
}

/// Which half of a spectrum an operation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Spectra,
    Phases,
}

impl Part {
    fn take(self, to: &mut Spectrum, from: &Spectrum) {
        match self {
            Part::Spectra => to.mag = from.mag,
            Part::Phases => to.phase = from.phase,
        }
    }
}

/// Set Spectra or Set Phases (This Frame to All).
pub fn copy_part(table: &mut [Frame], from: usize, part: Part) {
    let Some(src) = table.get(from) else { return };
    let mut fourier = Fourier::new();
    let src = fourier.analyze(src);
    for (i, frame) in table.iter_mut().enumerate() {
        if i != from {
            fourier.edit(frame, |s| part.take(s, &src));
        }
    }
}

fn other_index(i: usize, n: usize, m: usize) -> usize {
    (i * m / n.max(1)).min(m - 1)
}

/// Set Spectra or Set Phases from another table, its frames matched by position.
pub fn part_from(table: &mut [Frame], other: &[Frame], part: Part) {
    if other.is_empty() {
        return;
    }
    let (n, m) = (table.len(), other.len());
    let mut fourier = Fourier::new();
    for i in 0..n {
        let src = fourier.analyze(&other[other_index(i, n, m)]);
        fourier.edit(&mut table[i], |s| part.take(s, &src));
    }
}

/// Subtract Spectra from another table, its frames matched by position.
pub fn subtract_spectra(table: &mut [Frame], other: &[Frame]) {
    if other.is_empty() {
        return;
    }
    let (n, m) = (table.len(), other.len());
    let mut fourier = Fourier::new();
    for i in 0..n {
        let src = fourier.analyze(&other[other_index(i, n, m)]);
        fourier.edit(&mut table[i], |s| s.mag.iter_mut().zip(&src.mag).for_each(|(a, b)| *a = (*a - b).max(0.0)));
    }
}

/// The mean of `n` values near `at` within `radius`, or their circular mean for phases.
fn smooth(n: usize, at: usize, radius: usize, phases: bool, get: impl Fn(usize) -> f32) -> f32 {
    let near = at.saturating_sub(radius)..(at + radius + 1).min(n);
    let count = near.len() as f32;
    if phases {
        let (c, s) = near.map(|k| (get(k) * TAU).sin_cos()).fold((0.0, 0.0), |(c, s), (sn, cs)| (c + cs, s + sn));
        if c.abs() + s.abs() < 1e-9 { get(at) } else { wrap(s.atan2(c) / TAU) }
    } else {
        near.map(get).sum::<f32>() / count
    }
}

fn blur_radius(grid: usize) -> usize {
    (grid / 2).max(1)
}

/// Blur Spectra or Phases across adjacent bins, over a span of `grid` bins.
pub fn blur_bins(table: &mut [Frame], grid: usize, part: Part) {
    let r = blur_radius(grid);
    edit_all(table, |_, s| {
        let old = *s;
        let (src, dst) = match part {
            Part::Spectra => (&old.mag, &mut s.mag),
            Part::Phases => (&old.phase, &mut s.phase),
        };
        for (b, v) in dst.iter_mut().enumerate() {
            *v = smooth(BINS, b, r, part == Part::Phases, |k| src[k]);
        }
    });
}

/// Blur Spectra or Phases across adjacent frames, over a span of `grid` frames.
pub fn blur_frames(table: &mut [Frame], grid: usize, part: Part) {
    let r = blur_radius(grid);
    let mut fourier = Fourier::new();
    let old: Vec<Spectrum> = table.iter().map(|f| fourier.analyze(f)).collect();
    let n = old.len();
    for (f, frame) in table.iter_mut().enumerate() {
        let mut s = old[f];
        for b in 0..BINS {
            match part {
                Part::Spectra => s.mag[b] = smooth(n, f, r, false, |k| old[k].mag[b]),
                Part::Phases => s.phase[b] = smooth(n, f, r, true, |k| old[k].phase[b]),
            }
        }
        fourier.synthesize(&s, frame);
    }
}

/// Catmull-Rom read of `src` at `x`, wrapping round it or silent past its ends.
fn read(src: &[f32], x: f64, wrapping: bool) -> f32 {
    let n = src.len() as isize;
    let i = x.floor() as isize;
    let t = (x - x.floor()) as f32;
    let at = |k: isize| {
        if wrapping {
            src[k.rem_euclid(n) as usize]
        } else if (0..n).contains(&k) {
            src[k as usize]
        } else {
            0.0
        }
    };
    let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// `len` samples of `src` from `start`, stretched to one frame.
fn cut(src: &[f32], start: f64, len: f64, wrapping: bool) -> Frame {
    let step = len / CYCLE as f64;
    std::array::from_fn(|i| read(src, start + i as f64 * step, wrapping))
}

/// Resize Tables to be Half: each frame's halves become two frames (256 at most).
pub fn resize_half(table: &mut Vec<Frame>) {
    let n = table.len();
    let len = (n * 2).min(MAX_FRAMES);
    table.resize(len, [0.0; CYCLE]);
    let half = (CYCLE / 2) as f64;
    for k in (0..n).rev() {
        let f = table[k];
        for (j, slot) in [2 * k, 2 * k + 1].into_iter().enumerate() {
            if slot < len {
                table[slot] = cut(&f, j as f64 * half, half, true);
            }
        }
    }
}

/// Resize Tables to be Double: each frame joined with the next into one.
pub fn resize_double(table: &mut Vec<Frame>) {
    let n = table.len().div_ceil(2);
    for k in 0..n {
        let a = table[2 * k];
        let b = table.get(2 * k + 1).copied().unwrap_or(a);
        let at = |s: usize| if s < CYCLE { a[s] } else { b[s - CYCLE] };
        table[k] = std::array::from_fn(|i| 0.5 * (at(2 * i) + at(2 * i + 1)));
    }
    table.truncate(n);
}

/// Create PWM from This Table to All: 256 frames, the selected one squeezed narrower in each.
pub fn pwm(table: &mut Vec<Frame>, selected: usize) {
    let Some(&src) = table.get(selected.min(table.len().saturating_sub(1))) else { return };
    table.clear();
    table.extend((0..MAX_FRAMES).map(|k| {
        let duty = 1.0 - k as f64 / MAX_FRAMES as f64;
        let width = duty * CYCLE as f64;
        std::array::from_fn(|i| if (i as f64) < width { read(&src, i as f64 / duty, true) } else { 0.0 })
    }));
}

// Frames

/// The default table: one saw.
pub fn saw() -> Frame {
    std::array::from_fn(|i| 2.0 * (i as f32 / CYCLE as f32 + 0.5).fract() - 1.0)
}

/// Init All: back to a single saw.
pub fn init_all(table: &mut Vec<Frame>) {
    table.clear();
    table.push(saw());
}

/// Inserts a copy of frame `at` after it.
pub fn insert(table: &mut Vec<Frame>, at: usize) {
    if table.is_empty() {
        table.push(saw());
    } else if table.len() < MAX_FRAMES {
        let at = at.min(table.len() - 1);
        table.insert(at + 1, table[at]);
    }
}

/// Removes the frames in `range`, unless that would leave none. False when nothing went.
pub fn remove(table: &mut Vec<Frame>, range: Range<usize>) -> bool {
    let r = range.start.min(table.len())..range.end.min(table.len());
    if r.is_empty() || r.len() >= table.len() {
        return false;
    }
    table.drain(r);
    true
}

/// Remove: beginning to selected.
pub fn remove_to(table: &mut Vec<Frame>, selected: usize) -> bool {
    remove(table, 0..selected + 1)
}

/// Remove: selected to end.
pub fn remove_from(table: &mut Vec<Frame>, selected: usize) -> bool {
    let n = table.len();
    remove(table, selected..n)
}

/// Remove All (Except Selected).
pub fn keep_only(table: &mut Vec<Frame>, range: Range<usize>) {
    let r = range.start.min(table.len())..range.end.min(table.len());
    if !r.is_empty() {
        table.truncate(r.end);
        table.drain(..r.start);
    }
}

/// Reduce To: keeps every `nth` frame from the first.
pub fn reduce(table: &mut Vec<Frame>, nth: usize) {
    let nth = nth.max(1);
    let mut i = 0;
    table.retain(|_| {
        i += 1;
        (i - 1) % nth == 0
    });
}

pub fn copy(table: &[Frame], range: Range<usize>) -> Vec<Frame> {
    table[range.start.min(table.len())..range.end.min(table.len())].to_vec()
}

/// Writes `frames` over the table from `at`, growing it up to 256 frames.
pub fn paste(table: &mut Vec<Frame>, at: usize, frames: &[Frame]) {
    let at = at.min(table.len());
    let end = (at + frames.len()).min(MAX_FRAMES);
    if end > table.len() {
        table.resize(end, [0.0; CYCLE]);
    }
    table[at..end].copy_from_slice(&frames[..end - at]);
}

/// Moves a frame, as dragging its thumbnail does.
pub fn move_frame(table: &mut [Frame], from: usize, to: usize) {
    let n = table.len();
    if from >= n || to >= n {
        return;
    }
    if from < to {
        table[from..=to].rotate_left(1);
    } else {
        table[to..=from].rotate_right(1);
    }
}

// Sorting

/// The SORT menu. The spectral sorts go from least to most.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortBy {
    /// The bin holding each frame's loudest harmonic.
    PeakBin,
    /// Where the spectrum's weight sits on average.
    Centroid,
    /// The loudest harmonic's level.
    PeakAmount,
    /// How many bins hold energy.
    BinCount,
    /// The highest bin that holds energy.
    HighestBin,
    Fundamental,
    Random(u64),
    Reverse,
}

fn sort_key(s: &Spectrum, by: SortBy) -> f32 {
    let (top, loudest) = s.mag.iter().enumerate().fold((0, 0.0f32), |(i, m), (b, &v)| if v > m { (b, v) } else { (i, m) });
    let floor = (loudest * 1e-3).max(1e-6);
    match by {
        SortBy::PeakBin => top as f32,
        SortBy::Centroid => {
            let total: f32 = s.mag.iter().sum();
            if total > 0.0 { s.mag.iter().enumerate().map(|(b, m)| (b + 1) as f32 * m).sum::<f32>() / total } else { 0.0 }
        }
        SortBy::PeakAmount => loudest,
        SortBy::BinCount => s.mag.iter().filter(|m| **m > floor).count() as f32,
        SortBy::HighestBin => s.mag.iter().rposition(|m| *m > floor).map_or(0.0, |b| (b + 1) as f32),
        SortBy::Fundamental => s.mag[0],
        SortBy::Random(_) | SortBy::Reverse => 0.0,
    }
}

/// Reorders so position `i` holds what was at `order[i]`.
fn permute(table: &mut [Frame], order: &[usize]) {
    for i in 0..order.len() {
        let mut j = order[i];
        while j < i {
            j = order[j];
        }
        table.swap(i, j);
    }
}

pub fn sort(table: &mut [Frame], by: SortBy) {
    match by {
        SortBy::Reverse => table.reverse(),
        SortBy::Random(seed) => {
            let mut rng = Rng::new(seed);
            for i in (1..table.len()).rev() {
                table.swap(i, rng.below(i + 1));
            }
        }
        _ => {
            let mut fourier = Fourier::new();
            let keys: Vec<f32> = table.iter().map(|f| sort_key(&fourier.analyze(f), by)).collect();
            let mut order: Vec<usize> = (0..table.len()).collect();
            order.sort_by(|&a, &b| keys[a].total_cmp(&keys[b]));
            permute(table, &order);
        }
    }
}

// Morphing

/// The MORPH menu's ways of filling between frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Morph {
    Crossfade,
    Spectral,
    SpectralZeroFundamental,
    SpectralZeroPhases,
}

/// Spreads the frames across 256 and fills between them. Returns where the original (key)
/// frames now sit, for [`remove_morph`]; `None` unless there are 2 to 255 frames. The
/// zero-phase modes rewrite the key frames with their phases zeroed.
pub fn morph(table: &mut Vec<Frame>, mode: Morph) -> Option<Vec<usize>> {
    let n = table.len();
    if !(2..MAX_FRAMES).contains(&n) {
        return None;
    }
    let last = MAX_FRAMES - 1;
    let keys: Vec<usize> = (0..n).map(|k| (k * last + (n - 1) / 2) / (n - 1)).collect();
    let mut fourier = Fourier::new();
    let spectra: Vec<Spectrum> = match mode {
        Morph::Crossfade => Vec::new(),
        _ => table
            .iter()
            .map(|f| {
                let mut s = fourier.analyze(f);
                match mode {
                    Morph::SpectralZeroFundamental => s.phase[0] = 0.0,
                    Morph::SpectralZeroPhases => s.phase.fill(0.0),
                    _ => {}
                }
                s
            })
            .collect(),
    };
    table.resize(MAX_FRAMES, [0.0; CYCLE]);
    for k in (0..n).rev() {
        let f = table[k];
        table[keys[k]] = f;
    }
    for seg in 0..n - 1 {
        let (a, b) = (keys[seg], keys[seg + 1]);
        for j in a + 1..b {
            let t = (j - a) as f32 / (b - a) as f32;
            if mode == Morph::Crossfade {
                let (fa, fb) = (table[a], table[b]);
                table[j] = std::array::from_fn(|i| lerp(fa[i], fb[i], t));
            } else {
                let (sa, sb) = (&spectra[seg], &spectra[seg + 1]);
                let mut s = Spectrum::default();
                for h in 0..BINS {
                    s.mag[h] = lerp(sa.mag[h], sb.mag[h], t);
                    s.phase[h] = lerp_phase(sa.phase[h], sb.phase[h], t);
                }
                fourier.synthesize(&s, &mut table[j]);
            }
        }
    }
    if matches!(mode, Morph::SpectralZeroFundamental | Morph::SpectralZeroPhases) {
        for (s, &k) in spectra.iter().zip(&keys) {
            fourier.synthesize(s, &mut table[k]);
        }
    }
    Some(keys)
}

/// Remove Morph Tables: keeps only the key frames [`morph`] returned.
pub fn remove_morph(table: &mut Vec<Frame>, keys: &[usize]) {
    let mut kept = 0;
    for &k in keys {
        if k < table.len() && k >= kept {
            table[kept] = table[k];
            kept += 1;
        }
    }
    if kept > 0 {
        table.truncate(kept);
    }
}

// Importing and exporting

/// How [`import_audio`] cuts a recording into frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Import {
    /// Follows the pitch, starting each cycle on a rising zero crossing.
    ZeroSnap,
    /// Follows the pitch, a cycle of its length at a time.
    Follow,
    /// Resynthesizes the harmonics of the average pitch tuned to the nearest note.
    Estimate,
    /// Cycles of the average pitch's length, one after another.
    Average,
    /// Spectra of windows of 256, 512, 1024 or 2048 samples spread through the recording.
    Fft(usize),
    /// Cycles of this many samples, as typed in the formula field (see [`parse_split`]).
    Samples(f32),
}

/// Cuts a mono recording into at most 256 frames. `None` when it's empty or no pitch shows.
pub fn import_audio(mono: &[f32], rate: f32, method: Import) -> Option<Vec<Frame>> {
    if mono.is_empty() {
        return None;
    }
    match method {
        Import::Fft(size) => Some(import_fft(mono, size)),
        Import::Samples(p) => (p >= 2.0).then(|| cut_constant(mono, p as f64)),
        _ => {
            let period = average_period(mono, rate)?;
            Some(match method {
                Import::Estimate => estimate(mono, rate, period),
                Import::Follow => follow(mono, period, false),
                Import::ZeroSnap => follow(mono, period, true),
                _ => cut_constant(mono, period),
            })
        }
    }
}

/// The median of the pitch periods found in quarter seconds spread through the recording.
pub fn average_period(mono: &[f32], rate: f32) -> Option<f64> {
    const LOOKS: usize = 16;
    let step = ((rate * 0.25) as usize).max(1);
    let windows = mono.len().div_ceil(step);
    let looks = windows.min(LOOKS);
    let mut found: Vec<f32> = (0..looks).filter_map(|k| pitch_period(&mono[k * windows / looks * step..], rate)).collect();
    if found.is_empty() {
        return None;
    }
    let mid = found.len() / 2;
    Some(*found.select_nth_unstable_by(mid, f32::total_cmp).1 as f64)
}

fn cut_constant(mono: &[f32], period: f64) -> Vec<Frame> {
    let count = ((mono.len() as f64 / period) as usize).clamp(1, MAX_FRAMES);
    (0..count).map(|k| cut(mono, k as f64 * period, period, false)).collect()
}

/// The period near `guess` of the cycle starting at `pos`, by normalized autocorrelation.
fn local_period(mono: &[f32], pos: f64, guess: f64) -> Option<f64> {
    let start = pos as usize;
    let win = (2.0 * guess) as usize;
    let (lo, hi) = (((guess * 0.88) as usize).max(2), (guess * 1.14).ceil() as usize);
    if start + win + hi + 2 > mono.len() {
        return None;
    }
    let a = &mono[start..start + win];
    let ea: f32 = a.iter().map(|v| v * v).sum();
    if ea < 1e-9 {
        return None;
    }
    let corr = |lag: usize| {
        let b = &mono[start + lag..start + lag + win];
        let eb: f32 = b.iter().map(|v| v * v).sum();
        a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / (ea * eb).sqrt().max(1e-12)
    };
    let (lag, best) = (lo..=hi).map(|l| (l, corr(l))).fold((lo, f32::MIN), |m, c| if c.1 > m.1 { c } else { m });
    if best < 0.3 {
        return None;
    }
    let (l, r) = (corr(lag - 1), corr(lag + 1));
    let d = l - 2.0 * best + r;
    let shift = if d.abs() > 1e-9 { (0.5 * (l - r) / d).clamp(-0.5, 0.5) } else { 0.0 };
    Some(lag as f64 + shift as f64)
}

/// The rising zero crossing nearest `x` within `radius`, to a fraction of a sample.
fn crossing_near(mono: &[f32], x: f64, radius: f64) -> Option<f64> {
    let lo = ((x - radius).max(1.0)) as usize;
    let hi = ((x + radius) as usize).min(mono.len().saturating_sub(1));
    (lo..=hi)
        .filter(|&i| mono[i - 1] < 0.0 && mono[i] >= 0.0)
        .map(|i| (i - 1) as f64 + (-mono[i - 1] / (mono[i] - mono[i - 1])) as f64)
        .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()))
}

fn follow(mono: &[f32], period: f64, snap: bool) -> Vec<Frame> {
    let len = mono.len() as f64;
    let mut pos = if snap { crossing_near(mono, period * 0.5, period * 0.5).unwrap_or(0.0) } else { 0.0 };
    let mut p = period;
    let mut frames = Vec::new();
    while frames.len() < MAX_FRAMES && pos + p <= len {
        p = local_period(mono, pos, p).unwrap_or(p).clamp(period * 0.5, period * 2.0);
        let mut next = pos + p;
        if snap && let Some(c) = crossing_near(mono, next, p * 0.25) {
            next = c;
        }
        if next < pos + 2.0 {
            break;
        }
        frames.push(cut(mono, pos, next - pos, false));
        pos = next;
    }
    if frames.is_empty() { cut_constant(mono, period) } else { frames }
}

fn estimate(mono: &[f32], rate: f32, period: f64) -> Vec<Frame> {
    use std::f64::consts::{FRAC_PI_2, TAU as TAU64};
    let note = (69.0 + 12.0 * (rate as f64 / period / 440.0).log2()).round();
    let p = rate as f64 / (440.0 * 2f64.powf((note - 69.0) / 12.0));
    let harmonics = ((0.5 * p).ceil() as usize).saturating_sub(1).clamp(1, BINS);
    let w = ((4.0 * p).round() as usize).max(4);
    let window: Vec<f64> = (0..w).map(|n| 0.5 - 0.5 * (TAU64 * n as f64 / w as f64).cos()).collect();
    let norm: f64 = window.iter().sum();
    let count = ((mono.len().saturating_sub(w) as f64 / p) as usize + 1).min(MAX_FRAMES);
    let mut fourier = Fourier::new();
    (0..count)
        .map(|k| {
            let s = k as f64 * p;
            let si = s as usize;
            let off = s - si as f64;
            let mut spec = Spectrum::default();
            for h in 0..harmonics {
                let rad = TAU64 * (h + 1) as f64 / p;
                let (ss, sc) = rad.sin_cos();
                let (mut pi, mut pr) = (rad * off).sin_cos();
                let (mut re, mut im) = (0.0, 0.0);
                for (n, win) in window.iter().enumerate() {
                    let x = win * mono.get(si + n).copied().unwrap_or(0.0) as f64;
                    re += x * pr;
                    im += x * pi;
                    (pr, pi) = (pr * sc + pi * ss, pi * sc - pr * ss);
                }
                spec.mag[h] = (2.0 * re.hypot(im) / norm) as f32;
                spec.phase[h] = wrap(((im.atan2(re) + FRAC_PI_2) / TAU64) as f32);
            }
            let mut frame = [0.0; CYCLE];
            fourier.synthesize(&spec, &mut frame);
            frame
        })
        .collect()
}

fn import_fft(mono: &[f32], size: usize) -> Vec<Frame> {
    let n = size.clamp(256, 2048).next_power_of_two();
    let windows = (mono.len() / n).max(1);
    let count = windows.min(MAX_FRAMES);
    let fft = FftPlanner::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect();
    let norm: f32 = window.iter().sum();
    let mut buf = vec![Complex::default(); n];
    let mut fourier = Fourier::new();
    (0..count)
        .map(|k| {
            let start = n * if windows <= MAX_FRAMES { k } else { k * (windows - 1) / (MAX_FRAMES - 1) };
            for (i, (b, w)) in buf.iter_mut().zip(&window).enumerate() {
                *b = Complex::new(mono.get(start + i).copied().unwrap_or(0.0) * w, 0.0);
            }
            fft.process(&mut buf);
            let mut spec = Spectrum::default();
            for (h, c) in buf[1..(n / 2).min(BINS + 1)].iter().enumerate() {
                spec.mag[h] = 2.0 * c.norm() / norm;
                spec.phase[h] = wrap((c.arg() + PI / 2.0) / TAU);
            }
            let mut frame = [0.0; CYCLE];
            fourier.synthesize(&spec, &mut frame);
            frame
        })
        .collect()
}

/// What the formula field takes before an import: samples per cycle (one to four digits) or a
/// note name such as `C#2` or `Bb0`, turned into samples at 44.1 kHz. Octaves count from C0 as
/// MIDI note 0, so F1 is about 22 Hz, as Serum names them.
pub fn parse_split(text: &str) -> Option<f32> {
    let t = text.trim();
    if (1..=4).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) {
        return t.parse::<f32>().ok().filter(|v| *v >= 2.0);
    }
    let mut chars = t.chars();
    let pc = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    let (shift, rest) = match (rest.strip_prefix('#'), rest.strip_prefix('b')) {
        (Some(r), _) => (1, r),
        (_, Some(r)) => (-1, r),
        _ => (0, rest),
    };
    let octave: i32 = rest.parse().ok()?;
    let note = 12 * octave + pc + shift;
    let hz = 440.0 * 2f64.powf((note - 69) as f64 / 12.0);
    Some((44_100.0 / hz).round() as f32)
}

/// One frame from a whole file taken as a single cycle.
pub fn single_cycle(samples: &[f32]) -> Frame {
    if samples.is_empty() { [0.0; CYCLE] } else { cut(samples, 0.0, samples.len() as f64, true) }
}

/// A table from several single-cycle files, one frame each (256 at most).
pub fn single_cycles<'a>(files: impl IntoIterator<Item = &'a [f32]>) -> Vec<Frame> {
    files.into_iter().take(MAX_FRAMES).map(single_cycle).collect()
}

/// A table from grayscale pixel rows: each column (at most 256, spread across a wider image)
/// becomes a frame read top to bottom, black silent and white full scale.
pub fn import_image(pixels: &[u8], width: usize, height: usize) -> Option<Vec<Frame>> {
    if width == 0 || height == 0 || pixels.len() < width * height {
        return None;
    }
    let frames = width.min(MAX_FRAMES);
    let step = (height - 1) as f32 / (CYCLE - 1) as f32;
    let table = (0..frames)
        .map(|f| {
            let col = if width <= MAX_FRAMES { f } else { (f * (width - 1) + (MAX_FRAMES - 1) / 2) / (MAX_FRAMES - 1) };
            let lum = |row: usize| pixels[row * width + col] as f32 / 255.0;
            std::array::from_fn(|i| {
                let y = i as f32 * step;
                let r = y as usize;
                lerp(lum(r), lum((r + 1).min(height - 1)), y - r as f32)
            })
        })
        .collect();
    Some(table)
}

/// Every frame end to end, for writing as one WAV of 2048 samples per frame.
pub fn export(table: &[Frame]) -> &[f32] {
    table.as_flattened()
}

/// Each frame on its own, for writing as single-cycle files.
pub fn export_cycles(table: &[Frame]) -> impl Iterator<Item = &[f32]> {
    table.iter().map(|f| f.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(h: usize, amp: f32, phase: f32) -> Frame {
        std::array::from_fn(|i| amp * (TAU * (h as f32 * i as f32 / CYCLE as f32 + phase)).sin())
    }

    fn close(a: &Frame, b: &Frame, tol: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < tol)
    }

    #[test]
    fn draw_tools_fill_their_cell() {
        let mut f = [0.0; CYCLE];
        draw(&mut f, 0..512, Tool::Flat, 0.5);
        assert!(f[..512].iter().all(|v| *v == 0.5) && f[512..].iter().all(|v| *v == 0.0));

        let mut f = [0.0; CYCLE];
        draw(&mut f, 0..cell(4), Tool::Sine, 1.0);
        assert!((f[128] - 1.0).abs() < 1e-5 && (f[384] + 1.0).abs() < 1e-5 && f[600] == 0.0);

        let mut f = [0.0; CYCLE];
        draw(&mut f, 0..100, Tool::SlopeUp, 1.0);
        assert!(f[0] == -1.0 && f[50].abs() < 1e-6 && f[99] > 0.95);
        draw(&mut f, 0..100, Tool::SlopeDown, 1.0);
        assert!(f[0] == 1.0 && f[99] < -0.95);
        draw(&mut f, 0..100, Tool::CurveUp, 1.0);
        assert!(f[0] == 0.0 && f[50] > 0.7 && f[99] > 0.99);
        draw(&mut f, 0..100, Tool::CurveDown, 1.0);
        assert!(f[0] == 1.0 && f[99] < 0.02);
        draw(&mut f, 0..100, Tool::PeakHalfSine, -0.8);
        assert!((f[50] - 0.8).abs() < 1e-5 && f[0] == 0.0);
        draw(&mut f, 0..100, Tool::ValleyHalfSine, 0.8);
        assert!((f[50] + 0.8).abs() < 1e-5);

        let mut f = [0.0; CYCLE];
        f[100] = 1.0;
        f[200] = -1.0;
        draw(&mut f, 100..200, Tool::Linear, 0.0);
        assert!(f[150].abs() < 1e-6 && (f[125] - 0.5).abs() < 1e-6);
        f[100] = 1.0;
        draw(&mut f, 100..200, Tool::Curved, 0.0);
        assert!(f[150].abs() < 1e-6 && f[125] > 0.5 && f[110] > 0.9);

        let mut f = [0.5; CYCLE];
        draw(&mut f, 0..10, Tool::Nudge, 0.8);
        assert!(f[0] == 1.0 && f[10] == 0.5);
        draw(&mut f, 0..10, Tool::Nudge, -0.2);
        assert!((f[0] - 0.8).abs() < 1e-6);

        let mut f = [0.0; CYCLE];
        draw(&mut f, 0..CYCLE, Tool::Noise { seed: 3 }, 0.5);
        let energy = |f: &Frame| f.iter().map(|v| v * v).sum::<f32>();
        let noisy = energy(&f);
        assert!(noisy > 10.0 && f.iter().all(|v| v.abs() <= 0.5));
        draw(&mut f, 0..CYCLE, Tool::Noise { seed: 3 }, -1.0);
        assert!(energy(&f) < noisy * 0.5);

        let mut f = saw();
        draw(&mut f, 0..CYCLE / 2, Tool::Mirror, 0.0);
        assert!((0..CYCLE).all(|i| f[i] == f[CYCLE - 1 - i]));
    }

    #[test]
    fn single_processes() {
        let mut f = sine(1, 0.25, 0.0);
        process(&mut f, Process::Normalize);
        assert!((peak(&f) - 1.0).abs() < 1e-6);

        let mut f = saw();
        let before = f;
        process(&mut f, Process::FlipVertical);
        assert!(f.iter().zip(&before).all(|(a, b)| *a == -b));
        process(&mut f, Process::FlipHorizontal);
        assert!((0..CYCLE).all(|i| f[i] == -before[CYCLE - 1 - i]));

        let mut f = [0.3; CYCLE];
        process(&mut f, Process::RemoveDc);
        assert!(f.iter().all(|v| v.abs() < 1e-6));

        let mut f = sine(1, 1.0, 0.3);
        process(&mut f, Process::ZeroCrossing);
        assert!(f[CYCLE - 1] < 0.0 && f[0] >= 0.0 && f[0] < 0.01);

        let mut f = [1.0; CYCLE];
        process(&mut f, Process::FadeEdges(cell(8)));
        assert!(f[0] == 0.0 && f[CYCLE - 1] == 0.0 && f[CYCLE / 2] == 1.0 && (f[128] - 0.5).abs() < 1e-6);

        let mut f = saw();
        process(&mut f, Process::CrossfadeEdges(16));
        assert!((f[0] - f[CYCLE - 1]).abs() < 1e-6, "{} {}", f[0], f[CYCLE - 1]);

        let mut f = saw();
        process(&mut f, Process::Filter(4));
        let s = spectrum(&f);
        assert!(s.mag[3] > 0.1 && s.mag[4..].iter().all(|m| *m < 1e-4));

        let mut f = saw();
        process(&mut f, Process::Redux(8));
        assert!(f.chunks(8).all(|c| c.iter().all(|v| *v == c[0])));

        let mut t = vec![sine(1, 0.5, 0.0), sine(1, 0.25, 0.0)];
        normalize_same(&mut t);
        assert!((peak(&t[0]) - 1.0).abs() < 1e-5 && (peak(&t[1]) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn fft_round_trips_magnitudes_and_phases() {
        let mut f = [0.0; CYCLE];
        for (h, a, p) in [(1, 0.5, 0.0), (3, 0.25, 0.25), (17, 0.1, 0.6), (512, 0.05, 0.1)] {
            let s = sine(h, a, p);
            f.iter_mut().zip(&s).for_each(|(x, y)| *x += y);
        }
        let s = spectrum(&f);
        assert!((s.mag[0] - 0.5).abs() < 1e-4 && (s.phase[0] < 1e-4 || s.phase[0] > 1.0 - 1e-4));
        assert!((s.mag[2] - 0.25).abs() < 1e-4 && (s.phase[2] - 0.25).abs() < 1e-4);
        assert!((s.mag[16] - 0.1).abs() < 1e-4 && (s.phase[16] - 0.6).abs() < 1e-3);
        assert!((s.mag[511] - 0.05).abs() < 1e-4);
        assert!(s.mag[1] < 1e-5);
        let mut back = [0.0; CYCLE];
        set_spectrum(&mut back, &s);
        assert!(close(&f, &back, 1e-4));
    }

    #[test]
    fn fft_menu() {
        let mut s = Spectrum::default();
        s.apply(SpectrumOp::Saw);
        assert!(s.mag.iter().enumerate().all(|(b, m)| (m * (b + 1) as f32 - 2.0 / PI).abs() < 1e-5));
        let mut f = [0.0; CYCLE];
        spectrum_op(&mut f, SpectrumOp::Saw);
        let ramp: Frame = std::array::from_fn(|i| 1.0 - 2.0 * i as f32 / CYCLE as f32);
        assert!(f[CYCLE / 4..3 * CYCLE / 4].iter().zip(&ramp[CYCLE / 4..]).all(|(a, b)| (a - b).abs() < 0.01));

        let mut t = s;
        t.apply(SpectrumOp::ClearHf(9));
        assert!(t.mag[9] > 0.0 && t.mag[10..].iter().all(|m| *m == 0.0));
        let mut t = s;
        t.apply(SpectrumOp::ClearLf(9));
        assert!(t.mag[..9].iter().all(|m| *m == 0.0) && t.mag[9] > 0.0);
        let mut t = s;
        t.apply(SpectrumOp::OctaveUp);
        assert!(t.mag[0] == 0.0 && t.mag[1] == s.mag[0] && t.mag[3] == s.mag[1] && t.mag[2] == 0.0);
        t.apply(SpectrumOp::OctaveDown);
        assert_eq!(t.mag[..BINS / 2], s.mag[..BINS / 2]);
        let mut t = s;
        t.apply(SpectrumOp::RepeatGroup(2));
        assert!(t.mag[3] == s.mag[0] && t.mag[5] == s.mag[2] && t.mag[6] == s.mag[0]);
        let mut t = s;
        t.apply(SpectrumOp::RandomizeLow { bins: 8, half: true, seed: 1 });
        assert!(t.mag[..8].iter().enumerate().all(|(b, m)| [0.0, 0.5, 1.0].iter().any(|k| (m - k * saw_level(b)).abs() < 1e-6)));
        assert_eq!(t.mag[8..], s.mag[8..]);
        let mut t = s;
        t.apply(SpectrumOp::Gaps(5));
        let gone = t.mag.iter().filter(|m| **m == 0.0).count();
        assert!(gone > 100 && gone < 412, "{gone}");
        let mut t = s;
        t.apply(SpectrumOp::ProgressiveFade);
        assert!(t.mag[0] == s.mag[0] && t.mag[256] < s.mag[256] * 0.51);

        let mut d = Spectrum::default();
        let even = BinDraw { even_only: true, quarters: true, ..BinDraw::default() };
        assert!(!d.draw(0, 0.6, even));
        assert!(d.draw(1, 0.6, even));
        assert!((d.mag[1] - 0.25).abs() < 1e-6 && (d.height(1, even) - 0.5).abs() < 1e-6);
        let scaled = BinDraw { scale_by_bin: true, ..BinDraw::default() };
        for b in 0..BINS {
            d.draw(b, 0.8, scaled);
        }
        assert!((d.mag[9] * 10.0 - 0.64).abs() < 1e-6 && (d.height(9, scaled) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn frame_management() {
        let mk = |n: usize| -> Vec<Frame> { (0..n).map(|k| [k as f32; CYCLE]).collect() };
        let id = |t: &[Frame]| t.iter().map(|f| f[0] as usize).collect::<Vec<_>>();
        let mut t = mk(4);
        insert(&mut t, 1);
        assert_eq!(id(&t), [0, 1, 1, 2, 3]);
        assert!(remove(&mut t, 1..3));
        assert_eq!(id(&t), [0, 2, 3]);
        assert!(!remove(&mut t, 0..3));
        let mut t = mk(5);
        remove_to(&mut t, 1);
        assert_eq!(id(&t), [2, 3, 4]);
        remove_from(&mut t, 2);
        assert_eq!(id(&t), [2, 3]);
        let mut t = mk(6);
        keep_only(&mut t, 2..4);
        assert_eq!(id(&t), [2, 3]);
        let mut t = mk(7);
        reduce(&mut t, 3);
        assert_eq!(id(&t), [0, 3, 6]);
        let mut t = mk(3);
        let c = copy(&t, 0..2);
        paste(&mut t, 2, &c);
        assert_eq!(id(&t), [0, 1, 0, 1]);
        move_frame(&mut t, 0, 3);
        assert_eq!(id(&t), [1, 0, 1, 0]);
        let mut t = mk(255);
        insert(&mut t, 0);
        insert(&mut t, 0);
        assert_eq!(t.len(), MAX_FRAMES);
        init_all(&mut t);
        assert_eq!(t, vec![saw()]);
    }

    #[test]
    fn sorting() {
        let tops = |t: &[Frame]| t.iter().map(|f| sort_key(&spectrum(f), SortBy::PeakBin) as usize).collect::<Vec<_>>();
        let mut t: Vec<Frame> = [5, 1, 3].iter().map(|&h| sine(h, 1.0, 0.0)).collect();
        sort(&mut t, SortBy::PeakBin);
        assert_eq!(tops(&t), [0, 2, 4]);
        sort(&mut t, SortBy::Reverse);
        assert_eq!(tops(&t), [4, 2, 0]);

        let mut t = vec![sine(1, 0.9, 0.0), sine(1, 0.2, 0.0), sine(1, 0.5, 0.0)];
        sort(&mut t, SortBy::Fundamental);
        assert!(peak(&t[0]) < peak(&t[1]) && peak(&t[1]) < peak(&t[2]));

        let mut t: Vec<Frame> = (0..20).map(|k| [k as f32; CYCLE]).collect();
        sort(&mut t, SortBy::Random(9));
        let mut ids: Vec<usize> = t.iter().map(|f| f[0] as usize).collect();
        assert_ne!(ids, (0..20).collect::<Vec<_>>());
        ids.sort();
        assert_eq!(ids, (0..20).collect::<Vec<_>>());

        let mut t: Vec<Frame> = [4, 9, 2, 7, 1, 8].iter().map(|&h| sine(h, 1.0, 0.0)).collect();
        sort(&mut t, SortBy::HighestBin);
        assert_eq!(tops(&t), [0, 1, 3, 6, 7, 8]);
    }

    #[test]
    fn spectral_morph_fills_256_and_can_be_undone() {
        let keys_in = vec![sine(1, 1.0, 0.0), sine(2, 1.0, 0.0), sine(3, 0.5, 0.25)];
        let mut t = keys_in.clone();
        let keys = morph(&mut t, Morph::Spectral).unwrap();
        assert_eq!(t.len(), MAX_FRAMES);
        assert_eq!(keys, [0, 128, 255]);
        for (k, f) in keys.iter().zip(&keys_in) {
            assert_eq!(&t[*k], f);
        }
        let mid = spectrum(&t[64]);
        assert!((mid.mag[0] - 0.5).abs() < 0.01 && (mid.mag[1] - 0.5).abs() < 0.01, "{} {}", mid.mag[0], mid.mag[1]);
        remove_morph(&mut t, &keys);
        assert_eq!(t, keys_in);

        let mut t = keys_in.clone();
        let keys = morph(&mut t, Morph::Crossfade).unwrap();
        assert!(close(&t[64], &std::array::from_fn(|i| 0.5 * (keys_in[0][i] + keys_in[1][i])), 0.01));
        assert_eq!(keys.len(), 3);

        let mut t = keys_in.clone();
        morph(&mut t, Morph::SpectralZeroPhases).unwrap();
        assert!(spectrum(&t[255]).phase[2].abs() < 1e-4);
        assert!(morph(&mut vec![saw()], Morph::Spectral).is_none());

        let mut t: Vec<Frame> = (0..17).map(|_| saw()).collect();
        assert_eq!(morph(&mut t, Morph::Crossfade).unwrap()[..3], [0, 16, 32]);
    }

    #[test]
    fn all_menu() {
        let mut t = vec![saw(), sine(2, 1.0, 0.0)];
        remove_fundamental(&mut t);
        assert!(spectrum(&t[0]).mag[0] < 1e-5 && spectrum(&t[0]).mag[1] > 0.3);

        let mut t = vec![sine(1, 1.0, 0.1), sine(1, 1.0, 0.3)];
        nudge_fundamental(&mut t);
        assert!(t.iter().all(|f| (spectrum(f).phase[0] - 0.5).abs() < 1e-3));

        let mut t = vec![saw(), sine(1, 0.5, 0.2)];
        copy_part(&mut t, 0, Part::Spectra);
        let s = spectrum(&t[1]);
        assert!((s.mag[1] - saw_level(1)).abs() < 0.01 && (s.phase[0] - 0.2).abs() < 1e-3);

        let mut t = vec![saw()];
        subtract_spectra(&mut t, &[sine(1, 0.5, 0.0)]);
        assert!((spectrum(&t[0]).mag[0] - (saw_level(0) - 0.5)).abs() < 0.01);

        let mut t = vec![sine(10, 1.0, 0.0)];
        blur_bins(&mut t, 2, Part::Spectra);
        let s = spectrum(&t[0]);
        assert!((s.mag[9] - 1.0 / 3.0).abs() < 1e-3 && (s.mag[10] - 1.0 / 3.0).abs() < 1e-3);
        let mut t = vec![sine(1, 1.0, 0.0), sine(1, 0.0, 0.0), sine(1, 1.0, 0.0)];
        blur_frames(&mut t, 2, Part::Spectra);
        assert!((spectrum(&t[1]).mag[0] - 2.0 / 3.0).abs() < 1e-3);

        let mut t = vec![saw(), sine(1, 1.0, 0.0), sine(2, 1.0, 0.0)];
        resize_half(&mut t);
        assert_eq!(t.len(), 6);
        assert!(close(&t[4], &sine(1, 1.0, 0.0), 1e-3));
        assert!(close(&t[5], &sine(1, 1.0, 0.0), 1e-3));
        resize_double(&mut t);
        assert_eq!(t.len(), 3);
        assert!(close(&t[2], &sine(2, 1.0, 0.0), 1e-2));

        let mut t = vec![saw()];
        pwm(&mut t, 0);
        assert_eq!(t.len(), MAX_FRAMES);
        assert_eq!(t[0], saw());
        assert!(t[128][CYCLE / 2..].iter().all(|v| *v == 0.0) && t[128][500] > 0.9);
    }

    #[test]
    fn importing_a_tone_gives_cycles_at_its_pitch() {
        let rate = 48_000.0;
        let hz = 220.0;
        let mono: Vec<f32> = (0..rate as usize).map(|i| (TAU * hz * i as f32 / rate).sin()).collect();
        assert!((average_period(&mono, rate).unwrap() - (rate / hz) as f64).abs() < 0.5);
        for method in [Import::Average, Import::Follow, Import::ZeroSnap, Import::Estimate, Import::Samples(rate / hz)] {
            let t = import_audio(&mono, rate, method).unwrap();
            assert!(t.len() > 100 && t.len() <= MAX_FRAMES, "{method:?}: {}", t.len());
            for f in &t[..t.len() - 1] {
                let s = spectrum(f);
                assert!(s.mag[0] > 0.9 && s.mag[1..].iter().all(|m| *m < 0.05), "{method:?}: {} {}", s.mag[0], s.mag[1]);
            }
        }
        let t = import_audio(&mono, rate, Import::Fft(2048)).unwrap();
        assert_eq!(t.len(), 23);
        let s = spectrum(&t[3]);
        let top = s.mag.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        assert_eq!(top, (hz * 2048.0 / rate).round() as usize - 1);
        assert!(import_audio(&vec![0.0; 10_000], rate, Import::Average).is_none());
        assert!(import_audio(&[], rate, Import::Fft(256)).is_none());
    }

    #[test]
    fn split_overrides() {
        assert_eq!(parse_split("2048"), Some(2048.0));
        assert_eq!(parse_split(" 1024 "), Some(1024.0));
        assert_eq!(parse_split("C2"), Some(1348.0));
        assert_eq!(parse_split("B0"), Some(2857.0));
        assert_eq!(parse_split("C#2"), parse_split("Db2"));
        assert_eq!(parse_split("A4").unwrap(), (44_100.0f32 / 220.0).round());
        assert_eq!(parse_split("H2"), None);
        assert_eq!(parse_split("12345"), None);
    }

    #[test]
    fn single_cycles_and_images() {
        let one: Vec<f32> = (0..600).map(|i| (TAU * i as f32 / 600.0).sin()).collect();
        let t = single_cycles([one.as_slice(), one.as_slice()]);
        assert_eq!(t.len(), 2);
        assert!(close(&t[0], &sine(1, 1.0, 0.0), 1e-3));

        let (w, h) = (3, 4);
        let px = [0, 255, 128, 0, 255, 128, 0, 255, 128, 0, 255, 128];
        let t = import_image(&px, w, h).unwrap();
        assert_eq!(t.len(), 3);
        assert!(t[0].iter().all(|v| *v == 0.0) && t[1].iter().all(|v| *v == 1.0));
        assert!((t[2][100] - 128.0 / 255.0).abs() < 1e-6);
        let ramp: Vec<u8> = (0..=255).collect();
        let t = import_image(&ramp, 1, 256).unwrap();
        assert!(t[0][0] == 0.0 && t[0][CYCLE - 1] == 1.0 && (t[0][CYCLE / 2] - 0.5).abs() < 0.01);
        assert_eq!(import_image(&[0; 600], 300, 2).unwrap().len(), MAX_FRAMES);
        assert!(import_image(&px, 4, 4).is_none());
    }

    #[test]
    fn export_is_the_frames_end_to_end() {
        let t = vec![saw(), sine(1, 1.0, 0.0)];
        let all = export(&t);
        assert_eq!(all.len(), 2 * CYCLE);
        assert_eq!(all[CYCLE..], t[1]);
        assert_eq!(export_cycles(&t).count(), 2);
    }

    #[test]
    fn formulas_apply_to_tables() {
        let mut t = vec![saw()];
        crate::synth::formula::apply(&mut t, 0, "(q>1)?in:0").unwrap();
        assert!(spectrum(&t[0]).mag[0] < 1e-5);
        assert!(crate::synth::formula::apply(&mut t, 0, "sin(").is_err());
    }
}
