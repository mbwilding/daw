//! The EQ's natural and linear phase paths. The bands' analogue responses are multiplied
//! together for each part of the stereo signal they work on and played through FFT
//! convolution: natural phase keeps the analogue phase, linear phase drops it.

use crate::analog;
use crate::detect::Lookahead;
use crate::fir::{self, BLOCK, Convolver, Designer, Kernel, Morph};
use daw_core::fx::{EQ_BANDS, Eq, EqBand, EqPhase, Placement};
use rustfft::num_complex::Complex32 as C;

const LEFT: usize = 0;
const RIGHT: usize = 1;
const MID: usize = 2;
const SIDE: usize = 3;

/// Frames between redesigns while dynamic bands move.
const REDESIGN: usize = 1024;

fn parts_of(p: Placement) -> &'static [usize] {
    match p {
        Placement::Stereo => &[LEFT, RIGHT],
        Placement::Left => &[LEFT],
        Placement::Right => &[RIGHT],
        Placement::Mid => &[MID],
        Placement::Side => &[SIDE],
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    /// One filter for both channels.
    Mono,
    /// A filter for each channel.
    Stereo,
    /// Mid or side bands too, which mix the channels.
    Matrix,
}

struct Set {
    kernels: [Kernel; 4],
    layout: Layout,
}

pub(crate) struct FirEq {
    natural: bool,
    conv: Convolver,
    design: Designer,
    sets: Morph<Set>,
    out: Vec<[f32; 2]>,
    alt: Vec<[f32; 2]>,
    freqs: Vec<f32>,
    /// The static bands' responses multiplied together for each part of the signal.
    fixed: [Vec<C>; 4],
    work: [Vec<C>; 4],
    one: Vec<C>,
    layout: Layout,
    solo: Option<EqBand>,
    solo_gain: f32,
    moving: [Option<EqBand>; EQ_BANDS],
    designed: [f32; EQ_BANDS],
    dirty: bool,
    since: usize,
    dry: Lookahead,
}

impl FirEq {
    pub fn new(e: &Eq, rate: f32) -> FirEq {
        let scale = ((rate / 48_000.0).round() as usize).max(1).next_power_of_two();
        let natural = e.phase == EqPhase::Natural;
        let (len, delay) = if natural { (8192 * scale, 512 * scale) } else { let n = fir::taps(e.resolution, rate); (n, n / 2) };
        let design = Designer::new(len, delay);
        let parts = design.parts();
        let bins = design.bins();
        let set = || Set { kernels: std::array::from_fn(|_| Kernel::new(parts)), layout: Layout::Mono };
        let freqs = (0..bins).map(|i| design.freq(i, rate).max(0.5)).collect();
        let curve = || vec![C::new(1.0, 0.0); bins];
        FirEq {
            natural,
            conv: Convolver::new(parts),
            sets: Morph::new(set(), set()),
            out: vec![[0.0; 2]; BLOCK],
            alt: vec![[0.0; 2]; BLOCK],
            freqs,
            fixed: std::array::from_fn(|_| curve()),
            work: std::array::from_fn(|_| curve()),
            one: curve(),
            layout: Layout::Mono,
            solo: None,
            solo_gain: 1.0,
            moving: [None; EQ_BANDS],
            designed: [0.0; EQ_BANDS],
            dirty: false,
            since: 0,
            dry: Lookahead::frames(BLOCK + delay),
            design,
        }
    }

    pub fn latency(&self) -> usize {
        BLOCK + self.design.delay()
    }

    /// Multiply `b`'s response with its gain at `gain_db` into the curves of the parts it works on.
    fn add(&mut self, b: &EqBand, gain_db: f32, into_fixed: bool) {
        self.one.fill(C::new(1.0, 0.0));
        analog::apply(b, gain_db, self.freqs.iter().copied(), &mut self.one);
        if !self.natural {
            self.one.iter_mut().for_each(|v| *v = C::new(v.norm(), 0.0));
        }
        let curves = if into_fixed { &mut self.fixed } else { &mut self.work };
        for &part in parts_of(b.placement) {
            for (c, v) in curves[part].iter_mut().zip(&self.one) {
                *c *= v;
            }
        }
    }

    /// `moving` marks the bands whose gain follows the level, with `envs` their changes now.
    pub fn configure(&mut self, e: &Eq, moving: &[bool; EQ_BANDS], envs: &[f32; EQ_BANDS]) {
        self.solo = e.soloed().map(|i| e.bands[i]);
        self.solo_gain = crate::db(e.solo_db);
        let placed = |p: &[Placement]| e.bands.iter().any(|b| b.active() && p.contains(&b.placement));
        self.layout = if placed(&[Placement::Mid, Placement::Side]) {
            Layout::Matrix
        } else if placed(&[Placement::Left, Placement::Right]) {
            Layout::Stereo
        } else {
            Layout::Mono
        };
        self.fixed.iter_mut().for_each(|c| c.fill(C::new(1.0, 0.0)));
        for (k, b) in e.bands.iter().enumerate() {
            self.moving[k] = None;
            if !b.active() {
                continue;
            }
            if moving[k] {
                self.moving[k] = Some(*b);
            } else {
                self.add(b, b.gain_db, true);
            }
        }
        self.redesign(envs);
    }

    /// Note a dynamic band's change now, to redesign when it has moved enough.
    pub fn moved(&mut self, k: usize, env: f32) {
        if (env - self.designed[k]).abs() > 0.1 {
            self.dirty = true;
        }
    }

    fn redesign(&mut self, envs: &[f32; EQ_BANDS]) {
        self.dirty = false;
        self.since = 0;
        if let Some(b) = self.solo {
            for (o, &f) in self.one.iter_mut().zip(&self.freqs) {
                let v = analog::solo(&b, f) * self.solo_gain;
                *o = if self.natural { v } else { C::new(v.norm(), 0.0) };
            }
            let Set { kernels, layout } = self.sets.next();
            self.design.design(&self.one, &mut kernels[0]);
            *layout = Layout::Mono;
            return;
        }
        for (w, f) in self.work.iter_mut().zip(&self.fixed) {
            w.copy_from_slice(f);
        }
        for k in 0..EQ_BANDS {
            if let Some(b) = self.moving[k] {
                self.designed[k] = envs[k];
                self.add(&b, b.gain_db + envs[k], false);
            }
        }
        let Set { kernels, layout } = self.sets.next();
        *layout = self.layout;
        let [l, r, m, s] = &self.work;
        match self.layout {
            Layout::Mono => self.design.design(l, &mut kernels[0]),
            Layout::Stereo => {
                self.design.design(l, &mut kernels[0]);
                self.design.design(r, &mut kernels[1]);
            }
            Layout::Matrix => {
                let combos: [(&Vec<C>, f32); 4] = [(l, 1.0), (r, -1.0), (l, -1.0), (r, 1.0)];
                for (kernel, (from, sign)) in kernels.iter_mut().zip(combos) {
                    for (i, o) in self.one.iter_mut().enumerate() {
                        *o = (m[i] + s[i] * sign) * 0.5 * from[i];
                    }
                    self.design.design(&self.one, kernel);
                }
            }
        }
    }

    /// The EQ's output for each frame, with the input as it was `latency` frames ago beside it.
    pub fn process(&mut self, chunk: &mut [f32], envs: &[f32; EQ_BANDS], mut each: impl FnMut(&mut [f32; 2], [f32; 2])) {
        for f in chunk.as_chunks_mut::<2>().0 {
            let x = *f;
            *f = self.out[self.conv.fill()];
            let dry = self.dry.push(x);
            each(f, dry);
            self.since += 1;
            if self.conv.push(x) {
                if self.dirty && self.since >= REDESIGN {
                    self.redesign(envs);
                }
                let (now, next) = self.sets.step();
                let run = |conv: &mut Convolver, set: &Set, out: &mut [[f32; 2]]| {
                    let k = &set.kernels;
                    match set.layout {
                        Layout::Mono => conv.mono(&k[0], out),
                        Layout::Stereo => conv.stereo(&k[0], &k[1], out),
                        Layout::Matrix => conv.matrix([&k[0], &k[1], &k[2], &k[3]], out),
                    }
                };
                match next {
                    Some(next) => {
                        run(&mut self.conv, now, &mut self.alt);
                        run(&mut self.conv, next, &mut self.out);
                        fir::crossfade(&self.alt, &mut self.out);
                    }
                    None => run(&mut self.conv, now, &mut self.out),
                }
            }
        }
    }
}
