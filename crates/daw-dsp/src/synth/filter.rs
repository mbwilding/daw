//! A voice's filter, in stereo: state variable filters alone, in pairs and morphing, ladders,
//! combs, flangers and phasers with filters in their loops, shelves, ring modulators, sample and
//! hold, comb and allpass smearing, formants and a set of characterful circuits.

use daw_core::synthesizer::{Filter, FilterKind};
use std::f32::consts::{PI, TAU};

pub const LINE: usize = 8192;
const SEGS: usize = 8;
const SEG: usize = LINE / SEGS;
const DIFFUSE: [f32; 12] = [1.0, 0.77, 0.59, 0.41, 0.89, 0.67, 0.53, 0.37, 0.83, 0.71, 0.47, 0.31];
const SPREAD: [f32; 4] = [1.0, 1.13, 1.27, 1.41];
const VOWELS: [[[f32; 3]; 5]; 3] = [
    [[800.0, 1150.0, 2900.0], [400.0, 1600.0, 2700.0], [350.0, 2300.0, 3000.0], [450.0, 800.0, 2830.0], [325.0, 700.0, 2530.0]],
    [[800.0, 1150.0, 2800.0], [350.0, 2000.0, 2800.0], [270.0, 2140.0, 2950.0], [450.0, 800.0, 2830.0], [325.0, 700.0, 2700.0]],
    [[650.0, 1080.0, 2650.0], [400.0, 1700.0, 2600.0], [290.0, 1870.0, 2800.0], [400.0, 800.0, 2600.0], [350.0, 600.0, 2700.0]],
];

#[inline]
pub fn soft(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

#[derive(Clone, Copy, Default)]
struct Svf {
    ic: [f32; 2],
}

#[derive(Clone, Copy, Default)]
struct Coef {
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Coef {
    fn new(fc: f32, k: f32, rate: f32) -> Coef {
        Coef::from_g((PI * fc.clamp(10.0, rate * 0.49) / rate).tan(), k)
    }

    fn from_g(g: f32, k: f32) -> Coef {
        let a1 = 1.0 / (1.0 + g * (g + k));
        Coef { k, a1, a2: g * a1, a3: g * g * a1 }
    }
}

impl Svf {
    /// Low, band and high pass outputs.
    #[inline]
    fn tick(&mut self, c: &Coef, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic[1];
        let v1 = c.a1 * self.ic[0] + c.a2 * v3;
        let v2 = self.ic[1] + c.a2 * self.ic[0] + c.a3 * v3;
        self.ic = [2.0 * v1 - self.ic[0], 2.0 * v2 - self.ic[1]];
        (v2, v1, x - c.k * v1 - v2)
    }

    /// As [`Svf::tick`], with the resonant state saturated by `fat`.
    #[inline]
    fn fat(&mut self, c: &Coef, x: f32, fat: f32) -> (f32, f32, f32) {
        let out = self.tick(c, x);
        if fat > 0.0 {
            let k = 1.0 + fat * 4.0;
            self.ic[0] = soft(self.ic[0] * k) / k;
        }
        out
    }

    #[inline]
    fn clip(&mut self) {
        self.ic = self.ic.map(|v| v.clamp(-1.2, 1.2));
    }
}

#[inline]
fn pick(o: (f32, f32, f32), which: u8) -> f32 {
    match which {
        b'L' => o.0,
        b'B' => o.1,
        b'H' => o.2,
        b'P' => o.0 - o.2,
        _ => o.0 + o.2,
    }
}

#[inline]
fn one_pole(s: &mut f32, g: f32, x: f32) -> f32 {
    *s += g * (x - *s);
    *s
}

fn pole_g(fc: f32, rate: f32) -> f32 {
    1.0 - (-TAU * fc.clamp(5.0, rate * 0.45) / rate).exp()
}

/// One channel's running state.
#[derive(Clone)]
struct Side {
    svf: [Svf; 4],
    ladder: [f32; 4],
    poles: [f32; 6],
    allpass: [f32; 12],
    feedback: f32,
    phase: [f32; 2],
    hold: f32,
    count: f32,
    glide: f32,
    line: Vec<f32>,
    at: usize,
}

impl Side {
    fn new() -> Side {
        Side { svf: [Svf::default(); 4], ladder: [0.0; 4], poles: [0.0; 6], allpass: [0.0; 12], feedback: 0.0, phase: [0.0; 2], hold: 0.0, count: 0.0, glide: -1.0, line: vec![0.0; LINE], at: 0 }
    }

    fn clear(&mut self) {
        (self.svf, self.ladder, self.poles, self.allpass) = ([Svf::default(); 4], [0.0; 4], [0.0; 6], [0.0; 12]);
        (self.feedback, self.phase, self.hold, self.count, self.glide, self.at) = (0.0, [0.0; 2], 0.0, 0.0, -1.0, 0);
        self.line.fill(0.0);
    }

    #[inline]
    fn tap(&self, delay: f32) -> f32 {
        let d = delay.clamp(1.0, (LINE - 2) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.line[(self.at + LINE - i) % LINE];
        let b = self.line[(self.at + LINE - i - 1) % LINE];
        a + (b - a) * f
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % LINE;
        self.line[self.at] = x;
    }

    /// Segment `k` of the line as its own short delay, `d` back from where it writes next.
    #[inline]
    fn seg_read(&self, k: usize, d: f32) -> f32 {
        let d = (d as usize).clamp(1, SEG - 2);
        self.line[k * SEG + (self.at + SEG - d) % SEG]
    }

    #[inline]
    fn seg_write(&mut self, k: usize, x: f32) {
        self.line[k * SEG + self.at % SEG] = x;
    }

    /// An allpass on segment `k`.
    #[inline]
    fn seg_allpass(&mut self, k: usize, d: f32, g: f32, v: f32) -> f32 {
        let read = self.seg_read(k, d);
        let w = v + g * read;
        self.seg_write(k, w);
        read - g * w
    }

    #[inline]
    fn ladder(&mut self, g: f32, x: f32, res: f32, fat: f32) -> [f32; 4] {
        let s = &mut self.ladder;
        let sat = |v: f32| if fat > 0.0 { soft(v * (1.0 + fat * 2.0)) / (1.0 + fat) } else { soft(v) };
        let input = sat(x * (1.0 + res) - res * 3.9 * s[3]);
        s[0] += g * (input - soft(s[0]));
        s[1] += g * (soft(s[0]) - soft(s[1]));
        s[2] += g * (soft(s[1]) - soft(s[2]));
        s[3] += g * (soft(s[2]) - soft(s[3]));
        *s
    }
}

/// One channel's tuning for the current block.
#[derive(Clone, Copy, Default)]
struct Tuning {
    c: [Coef; 4],
    g: [f32; 4],
    delay: f32,
    delay2: f32,
    allpass: f32,
    gains: [f32; 3],
    step: [f32; 2],
    m: [f32; 3],
}

/// The filter's coefficients for the current block.
#[derive(Clone, Copy, Default)]
pub struct Tuned {
    kind: FilterKind,
    sides: [Tuning; 2],
    res: f32,
    var: f32,
    drive: f32,
    clean: bool,
    mix: f32,
    level: f32,
}

fn shelf(fc: f32, db: f32, k: f32, rate: f32, kind: u8) -> (Coef, [f32; 3]) {
    let a = 10f32.powf(db / 40.0);
    let t = (PI * fc.clamp(10.0, rate * 0.49) / rate).tan();
    match kind {
        b'L' => (Coef::from_g(t / a.sqrt(), k), [1.0, k * (a - 1.0), a * a - 1.0]),
        b'H' => (Coef::from_g(t * a.sqrt(), k), [a * a, k * (1.0 - a) * a, 1.0 - a * a]),
        _ => {
            let k = k / a;
            (Coef::from_g(t, k), [1.0, k * (a * a - 1.0), 0.0])
        }
    }
}

impl Tuning {
    fn new(kind: FilterKind, fc: f32, res: f32, var: f32, rate: f32) -> Tuning {
        use FilterKind::*;
        let k = 2.0 - 1.98 * res;
        let mut t = Tuning::default();
        let second = fc * ((var - 0.5) * 8.0).exp2();
        match kind {
            LowPass24 | HighPass24 | Band24 | Peak24 | Notch24 => {
                t.c[0] = Coef::new(fc, std::f32::consts::SQRT_2, rate);
                t.c[1] = Coef::new(fc, k, rate);
            }
            LowPass6 | HighPass6 => t.g[0] = pole_g(fc, rate),
            LowPass18 | HighPass18 => {
                t.c[0] = Coef::new(fc, k, rate);
                t.g[0] = pole_g(fc, rate);
            }
            LowPass12 | HighPass12 | BandPass | Notch | Peak12 | MorphLbh | MorphLph | MorphLnh | MorphBpn | Buzz | PoleZero => t.c[0] = Coef::new(fc, k, rate),
            LowHigh | LowBand | LowPeak | LowNotch | HighBand | HighPeak | HighNotch | BandPeak | BandNotch | PeakPeak | PeakNotch | NotchNotch => {
                t.c[0] = Coef::new(fc, k, rate);
                t.c[1] = Coef::new(second, k, rate);
            }
            Ladder6 | Ladder12 | Ladder18 | Ladder24 | Ladder | DiodeLadder | BrightLadder | DirtyLadder => t.g[0] = 1.0 - (-TAU * fc.min(rate * 0.45) / rate).exp(),
            CombPlus | CombMinus => {
                t.delay = rate / fc;
                t.delay2 = t.delay * (1.0 + (var - 0.5) * 0.2);
            }
            CombLow | FlangeLow | PhaserLow => {
                t.delay = rate / fc;
                t.g[0] = pole_g(20.0 * 1000f32.powf(var), rate);
                t.allpass = allpass_coef(fc, rate);
            }
            CombHigh | FlangeHigh | PhaserHigh => {
                t.delay = rate / fc;
                t.g[0] = pole_g(20.0 * 1000f32.powf(var), rate);
                t.allpass = allpass_coef(fc, rate);
            }
            CombBand | FlangeBand | PhaserBand => {
                t.delay = rate / fc;
                let w = (0.25 + var * 4.0).exp2();
                t.g[0] = pole_g(fc * w, rate);
                t.g[1] = pole_g(fc / w, rate);
                t.allpass = allpass_coef(fc, rate);
            }
            Phaser => t.allpass = allpass_coef(fc, rate),
            LowShelf6 | BandEq6 | HighShelf6 => {
                t.g[0] = pole_g(fc, rate);
                t.g[1] = pole_g(fc * 1.5, rate);
                t.m[0] = 10f32.powf((var - 0.5) * 48.0 / 20.0) - 1.0;
            }
            LowShelf12 | BandEq12 | HighShelf12 => {
                let which = match kind {
                    LowShelf12 => b'L',
                    HighShelf12 => b'H',
                    _ => b'B',
                };
                (t.c[0], t.m) = shelf(fc, (var - 0.5) * 48.0, k.max(0.3), rate, which);
            }
            RingMod => t.step = [fc / rate; 2],
            RingMod2 => {
                let s = 1.0 + var;
                t.step = [fc / s / rate, fc * s / rate];
            }
            SampleHold | SampleHoldMinus => t.step[0] = fc / rate,
            Combs | Allpasses | Reverb => {
                t.delay = rate / fc;
                t.g[0] = 1.0 - var * 0.95;
            }
            DirtyLow => {
                t.c[0] = Coef::new(fc, std::f32::consts::SQRT_2, rate);
                t.c[1] = Coef::new(fc, k, rate);
                t.c[2] = Coef::new(fc * 2.0, 0.25, rate);
            }
            SmoothLow => {
                t.c[0] = Coef::new(fc, k.max(0.4), rate);
                t.c[1] = Coef::new(fc, std::f32::consts::SQRT_2, rate);
            }
            AddBass => {
                t.c[0] = Coef::new(fc, k, rate);
                t.allpass = allpass_coef(fc, rate);
            }
            Formant | Formant2 | Formant3 => {
                let set = match kind {
                    Formant => 0,
                    Formant2 => 1,
                    _ => 2,
                };
                let v = ((fc / 20.0).log2() / 9.97 * 4.0).clamp(0.0, 4.0);
                let (i, x) = ((v as usize).min(3), v - (v as usize).min(3) as f32);
                let shift = ((var - 0.5) * 2.0).exp2();
                for j in 0..3 {
                    let hz = (VOWELS[set][i][j] + (VOWELS[set][i + 1][j] - VOWELS[set][i][j]) * x) * shift;
                    t.c[j] = Coef::new(hz, 0.25 - 0.2 * res, rate);
                    t.gains[j] = [1.0, 0.6, 0.35][j];
                }
            }
            BandReject => {
                let w = (var * 3.0).exp2();
                t.c[0] = Coef::new(fc / w, k, rate);
                t.c[1] = Coef::new(fc * w, k, rate);
            }
            DistComb1Low | DistComb1Band | DistComb2Low | DistComb2Band => {
                t.c[0] = Coef::new(fc, k.max(0.2), rate);
                t.delay = rate / (20.0 * 1000f32.powf(var));
            }
            ScreamLow | ScreamBand => {
                t.c[0] = Coef::new(fc, k.max(0.3), rate);
                t.c[1] = Coef::new(fc * ((var - 0.5) * 4.0).exp2(), 0.5, rate);
            }
            DjMixer => {
                let p = ((fc / 20.0).log2() / 1000f32.log2()).clamp(0.0, 1.0);
                if p < 0.48 {
                    t.c[0] = Coef::new(20.0 * 1000f32.powf(p / 0.48), k.max(1.0), rate);
                    t.m[0] = 1.0;
                } else if p > 0.52 {
                    t.c[0] = Coef::new(20.0 * 1000f32.powf((p - 0.52) / 0.48), k.max(1.0), rate);
                    t.m[0] = 2.0;
                }
            }
            Diffuser => t.delay = rate / fc,
            Comb2 => {
                t.delay = rate / fc;
                t.delay2 = rate / (fc * ((var - 0.5) * 4.0).exp2());
            }
            Multimode => {
                t.c[0] = Coef::new(fc, std::f32::consts::SQRT_2, rate);
                t.c[1] = Coef::new(fc, k, rate);
            }
            BandPass4 => {
                t.c[0] = Coef::new(fc, k.max(0.5), rate);
                t.c[1] = Coef::new(fc, k.max(0.5), rate);
            }
        }
        t
    }
}

fn allpass_coef(fc: f32, rate: f32) -> f32 {
    let w = (PI * fc.min(rate * 0.45) / rate).tan();
    (w - 1.0) / (w + 1.0)
}

impl Tuned {
    /// Tune `f` to cutoff `fc` (after modulation and key tracking), with its Var and level as
    /// stored.
    pub fn new(f: &Filter, fc: f32, resonance: f32, drive: f32, mix: f32, pan: f32, rate: f32) -> Tuned {
        Tuned::with(f, fc, resonance, drive, mix, pan, f.var, f.level, rate)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with(f: &Filter, fc: f32, resonance: f32, drive: f32, mix: f32, pan: f32, var: f32, level_db: f32, rate: f32) -> Tuned {
        let res = resonance.clamp(0.0, 1.0);
        let var = var.clamp(0.0, 1.0);
        let fc = fc.clamp(20.0, 20_000.0);
        let spread = (pan.clamp(-1.0, 1.0) * 2.0).exp2();
        let sides = [Tuning::new(f.kind, (fc / spread).clamp(20.0, 20_000.0), res, var, rate), Tuning::new(f.kind, (fc * spread).clamp(20.0, 20_000.0), res, var, rate)];
        Tuned { kind: f.kind, sides, res, var, drive: drive.clamp(0.0, 1.0), clean: f.clean, mix: mix.clamp(0.0, 1.0), level: 10f32.powf(level_db / 20.0) }
    }

    #[inline]
    fn pre(&self, x: f32) -> f32 {
        if self.drive <= 0.0 { x } else { soft(x * (1.0 + self.drive * 15.0)) / (1.0 + self.drive * 3.0) }
    }
}

/// Both channels of one filter in one voice.
#[derive(Clone)]
pub struct VoiceFilter {
    sides: [Side; 2],
}

impl Default for VoiceFilter {
    fn default() -> Self {
        VoiceFilter { sides: [Side::new(), Side::new()] }
    }
}

impl VoiceFilter {
    pub fn clear(&mut self) {
        self.sides.iter_mut().for_each(Side::clear);
    }

    /// Filter `buf` (stereo frames) in place.
    pub fn process(&mut self, t: &Tuned, buf: &mut [[f32; 2]]) {
        let (gain_in, gain_out) = if t.clean { (1.0 / 16.0, 16.0) } else { (1.0, 1.0) };
        for (c, side) in self.sides.iter_mut().enumerate() {
            let u = &t.sides[c];
            for frame in buf.iter_mut() {
                let dry = frame[c];
                let x = t.pre(dry * gain_in);
                let y = run(t, u, side, x) * gain_out;
                let y = if t.clean || t.drive <= 0.0 { y } else { soft(y) };
                frame[c] = (dry + (y - dry) * t.mix) * t.level;
            }
        }
    }
}

#[inline]
fn run(t: &Tuned, u: &Tuning, side: &mut Side, x: f32) -> f32 {
    use FilterKind::*;
    let (res, var) = (t.res, t.var);
    let fat = var;
    match t.kind {
        LowPass6 => one_pole(&mut side.poles[0], u.g[0], x),
        HighPass6 => x - one_pole(&mut side.poles[0], u.g[0], x),
        LowPass12 => side.svf[0].fat(&u.c[0], x, fat).0,
        HighPass12 => side.svf[0].fat(&u.c[0], x, fat).2,
        LowPass18 => {
            let a = side.svf[0].fat(&u.c[0], x, fat).0;
            one_pole(&mut side.poles[0], u.g[0], a)
        }
        HighPass18 => {
            let a = side.svf[0].fat(&u.c[0], x, fat).2;
            a - one_pole(&mut side.poles[0], u.g[0], a)
        }
        LowPass24 | HighPass24 | Band24 | Peak24 | Notch24 => {
            let which = match t.kind {
                LowPass24 => b'L',
                HighPass24 => b'H',
                Band24 => b'B',
                Peak24 => b'P',
                _ => b'N',
            };
            let a = pick(side.svf[0].tick(&u.c[0], x), which);
            pick(side.svf[1].fat(&u.c[1], a, fat), which)
        }
        BandPass => side.svf[0].fat(&u.c[0], x, fat).1,
        Peak12 => pick(side.svf[0].fat(&u.c[0], x, fat), b'P'),
        Notch => pick(side.svf[0].fat(&u.c[0], x, fat), b'N'),
        LowHigh | LowBand | LowPeak | LowNotch | HighBand | HighPeak | HighNotch | BandPeak | BandNotch | PeakPeak | PeakNotch | NotchNotch => {
            let [a, b] = pair(t.kind);
            let first = pick(side.svf[0].tick(&u.c[0], x), a);
            pick(side.svf[1].tick(&u.c[1], first), b)
        }
        MorphLbh | MorphLph | MorphLnh | MorphBpn => {
            let o = side.svf[0].tick(&u.c[0], x);
            let [p, q, r] = match t.kind {
                MorphLbh => *b"LBH",
                MorphLph => *b"LPH",
                MorphLnh => *b"LNH",
                _ => *b"BPN",
            };
            let m = var * 2.0;
            if m < 1.0 { pick(o, p) + (pick(o, q) - pick(o, p)) * m } else { pick(o, q) + (pick(o, r) - pick(o, q)) * (m - 1.0) }
        }
        Ladder6 | Ladder12 | Ladder18 | Ladder24 => {
            let tap = match t.kind {
                Ladder6 => 0,
                Ladder12 => 1,
                Ladder18 => 2,
                _ => 3,
            };
            side.ladder(u.g[0], x, res, fat)[tap]
        }
        Ladder | DiodeLadder | BrightLadder | DirtyLadder => {
            let target = u.g[0];
            if side.glide < 0.0 {
                side.glide = target;
            }
            let smooth = if t.kind == DirtyLadder { 0.0 } else { var };
            side.glide += (target - side.glide) * (1.0 - smooth * 0.998);
            let g = side.glide;
            match t.kind {
                Ladder => side.ladder(g, x, res, 0.0)[3],
                DirtyLadder => {
                    let pain = var;
                    let y = side.ladder(g, x * (1.0 + pain * 3.0) + pain * 0.2, res, pain)[3];
                    y - pain * 0.05
                }
                DiodeLadder => {
                    let s = &mut side.ladder;
                    let input = soft(x - res * 4.6 * s[3]);
                    s[0] += g * (input - s[0] + 0.5 * (s[1] - s[0]));
                    s[1] += g * (s[0] - s[1] + 0.5 * (s[2] - s[1]));
                    s[2] += g * (s[1] - s[2] + 0.5 * (s[3] - s[2]));
                    s[3] += g * (s[2] - s[3]);
                    s[3] * (1.0 + res)
                }
                _ => {
                    let s = &mut side.ladder;
                    let input = (x - res * 4.0 * s[3]).clamp(-4.0, 4.0);
                    s[0] += g * (input - s[0]);
                    s[1] += g * (s[0] - s[1]);
                    s[2] += g * (s[1] - s[2]);
                    s[3] += g * (s[2] - s[3]);
                    s[3]
                }
            }
        }
        CombPlus | CombMinus => {
            let fb = res * 0.97 * if t.kind == CombMinus { -1.0 } else { 1.0 };
            let y = x + fb * side.tap(u.delay2);
            side.push(if t.clean { y } else { soft(y) });
            y * (1.0 - res * 0.5)
        }
        CombLow | CombHigh | CombBand | FlangeLow | FlangeHigh | FlangeBand => {
            let tapped = side.tap(u.delay);
            let filtered = loop_filter(t.kind, u, side, tapped);
            let fb = res * 0.95;
            let w = soft(x + fb * filtered);
            side.push(w);
            if matches!(t.kind, CombLow | CombHigh | CombBand) { w * (1.0 - res * 0.5) } else { 0.5 * (x + tapped) }
        }
        PhaserLow | PhaserHigh | PhaserBand | Phaser => {
            let stages = if t.kind == Phaser { 2 + (var * 10.0) as usize } else { 4 };
            let fb = if t.kind == Phaser { side.feedback } else { loop_filter(t.kind, u, side, side.feedback) };
            let mut v = x + fb * res * 0.9;
            for s in side.allpass.iter_mut().take(stages) {
                let y = u.allpass * v + *s;
                *s = v - u.allpass * y;
                v = y;
            }
            side.feedback = v;
            0.5 * (x + v)
        }
        LowShelf6 | BandEq6 | HighShelf6 => {
            let lo = one_pole(&mut side.poles[0], u.g[0], x);
            let part = match t.kind {
                LowShelf6 => lo,
                HighShelf6 => x - lo,
                _ => {
                    let hp = x - lo;
                    one_pole(&mut side.poles[1], u.g[1], hp)
                }
            };
            x + u.m[0] * part
        }
        LowShelf12 | BandEq12 | HighShelf12 => {
            let (lp, bp, _) = side.svf[0].tick(&u.c[0], x);
            u.m[0] * x + u.m[1] * bp + u.m[2] * lp
        }
        RingMod => {
            side.phase[0] = (side.phase[0] + u.step[0]).fract();
            x * (side.phase[0] * TAU).sin()
        }
        RingMod2 => {
            side.phase[0] = (side.phase[0] + u.step[0]).fract();
            side.phase[1] = (side.phase[1] + u.step[1]).fract();
            x * 0.5 * ((side.phase[0] * TAU).sin() + (side.phase[1] * TAU).sin())
        }
        SampleHold | SampleHoldMinus => {
            side.count += u.step[0];
            if side.count >= 1.0 {
                side.count -= side.count.floor();
                side.hold = x;
            }
            if t.kind == SampleHold { side.hold } else { x - side.hold }
        }
        Combs | Reverb => {
            let mut sum = 0.0;
            for (k, s) in SPREAD.iter().enumerate() {
                let d = u.delay * s;
                let read = side.seg_read(k, d);
                let lp = one_pole(&mut side.poles[k], u.g[0], read);
                side.seg_write(k, x + res * 0.92 * lp);
                sum += read;
            }
            let mut v = sum * 0.25;
            if t.kind == Reverb {
                for k in 0..2 {
                    v = side.seg_allpass(4 + k, u.delay * [1.24, 0.44][k], 0.6, v);
                }
            }
            side.at += 1;
            v
        }
        Allpasses => {
            let mut v = one_pole(&mut side.poles[0], u.g[0].max(0.05), x);
            let g = 0.2 + res * 0.7;
            for (k, s) in SPREAD.iter().enumerate() {
                v = side.seg_allpass(k, u.delay * s * 0.5, g, v);
            }
            side.at += 1;
            v
        }
        DirtyLow => {
            let d = soft(x * 1.5);
            let a = side.svf[0].tick(&u.c[0], d).0;
            let lp = side.svf[1].tick(&u.c[1], a).0;
            let peak = side.svf[2].tick(&u.c[2], lp).1;
            soft(lp + var * peak * 2.0)
        }
        SmoothLow => {
            let a = side.svf[0].tick(&u.c[0], (x * 1.2).tanh()).0;
            side.svf[1].tick(&u.c[1], a.tanh()).0
        }
        AddBass => {
            let ap = u.allpass * x + side.allpass[0];
            side.allpass[0] = x - u.allpass * ap;
            let lp = side.svf[0].tick(&u.c[0], ap).0;
            soft(lp * 1.3) + var * ap
        }
        Formant | Formant2 | Formant3 => (0..3).map(|k| side.svf[k].tick(&u.c[k], x).1 * u.gains[k]).sum::<f32>() * 2.0,
        BandReject => {
            let lo = side.svf[0].tick(&u.c[0], x).0;
            let hi = side.svf[1].tick(&u.c[1], x).2;
            lo + hi
        }
        DistComb1Low | DistComb1Band | DistComb2Low | DistComb2Band => {
            let sign = if matches!(t.kind, DistComb1Low | DistComb1Band) { 1.0 } else { -1.0 };
            let fb = sign * (0.3 + res * 0.65) * soft(side.tap(u.delay) * 1.5);
            let o = side.svf[0].tick(&u.c[0], x + fb);
            let y = if matches!(t.kind, DistComb1Low | DistComb2Low) { o.0 } else { o.1 };
            side.push(y);
            y
        }
        ScreamLow | ScreamBand => {
            let scream = soft(side.feedback * (1.0 + t.drive * 8.0));
            let o = side.svf[0].tick(&u.c[0], x + res * 1.5 * scream);
            let y = if t.kind == ScreamLow { o.0 } else { o.1 };
            side.feedback = side.svf[1].tick(&u.c[1], y).1;
            y
        }
        Buzz => {
            let o = side.svf[0].tick(&u.c[0], x.clamp(-1.0, 1.0));
            side.svf[0].clip();
            let m = var * 2.0;
            let (lp, notch, hp) = (o.0, o.0 + o.2, o.2);
            if m < 1.0 { lp + (notch - lp) * m } else { notch + (hp - notch) * (m - 1.0) }
        }
        DjMixer => match u.m[0] as u8 {
            1 => side.svf[0].tick(&u.c[0], x).0,
            2 => side.svf[0].tick(&u.c[0], x).2,
            _ => x,
        },
        Diffuser => {
            let stages = 1 + (var * 7.0) as usize;
            let g = 0.3 + 0.6 * res;
            let mut v = x;
            for (k, scale) in DIFFUSE.iter().enumerate().take(stages.min(SEGS)) {
                v = side.seg_allpass(k, u.delay * scale, g, v);
            }
            side.at += 1;
            v
        }
        PoleZero => {
            let o = side.svf[0].tick(&u.c[0], x);
            o.0 + 0.25 * (o.0 + o.2)
        }
        Comb2 => {
            let fb = res * 0.9;
            let (a, b) = (side.seg_read(0, u.delay), side.seg_read(1, u.delay2));
            side.seg_write(0, x + fb * a);
            side.seg_write(1, x + fb * b);
            side.at += 1;
            0.5 * (a + b) * (1.0 - res * 0.5) + 0.5 * x * (1.0 - res)
        }
        Multimode => {
            let a = side.svf[0].tick(&u.c[0], x);
            let b = side.svf[1].tick(&u.c[1], a.0 + a.2);
            let (lp, notch, hp) = (b.0, b.0 + b.2, b.2);
            let m = var * 2.0;
            if m < 1.0 { lp + (notch - lp) * m } else { notch + (hp - notch) * (m - 1.0) }
        }
        BandPass4 => {
            let a = side.svf[0].tick(&u.c[0], x).1;
            side.svf[1].tick(&u.c[1], a).1
        }
    }
}

fn pair(kind: FilterKind) -> [u8; 2] {
    use FilterKind::*;
    match kind {
        LowHigh => *b"LH",
        LowBand => *b"LB",
        LowPeak => *b"LP",
        LowNotch => *b"LN",
        HighBand => *b"HB",
        HighPeak => *b"HP",
        HighNotch => *b"HN",
        BandPeak => *b"BP",
        BandNotch => *b"BN",
        PeakPeak => *b"PP",
        PeakNotch => *b"PN",
        _ => *b"NN",
    }
}

#[inline]
fn loop_filter(kind: FilterKind, u: &Tuning, side: &mut Side, x: f32) -> f32 {
    use FilterKind::*;
    match kind {
        CombLow | FlangeLow | PhaserLow => one_pole(&mut side.poles[0], u.g[0], x),
        CombHigh | FlangeHigh | PhaserHigh => x - one_pole(&mut side.poles[0], u.g[0], x),
        _ => {
            let lp = one_pole(&mut side.poles[0], u.g[0], x);
            lp - one_pole(&mut side.poles[1], u.g[1], lp)
        }
    }
}

/// Whether a type has a frequency response to draw: those that move pitches or hold samples don't.
pub fn draws(kind: FilterKind) -> bool {
    !matches!(kind, FilterKind::RingMod | FilterKind::RingMod2 | FilterKind::SampleHold | FilterKind::SampleHoldMinus)
}

const RESPONSE_RATE: f32 = 48_000.0;
const RESPONSE_N: usize = 8192;

/// How the filter shapes each of `freqs`, as a gain, for drawing: from its impulse response.
pub fn response(f: &Filter, freqs: &[f32]) -> Vec<f32> {
    if !f.on || !draws(f.kind) {
        return vec![1.0; freqs.len()];
    }
    let t = Tuned::with(f, f.cutoff, f.resonance, 0.0, 1.0, 0.0, f.var, f.level, RESPONSE_RATE);
    let mut vf = VoiceFilter::default();
    let mut buf = vec![[0.0f32; 2]; RESPONSE_N];
    buf[0] = [0.05; 2];
    vf.process(&t, &mut buf);
    let mut spec: Vec<rustfft::num_complex::Complex<f32>> = buf.iter().map(|x| rustfft::num_complex::Complex::new(x[0] * 20.0, 0.0)).collect();
    rustfft::FftPlanner::new().plan_fft_forward(RESPONSE_N).process(&mut spec);
    let mag: Vec<f32> = spec[..RESPONSE_N / 2].iter().map(|c| c.norm()).collect();
    freqs
        .iter()
        .map(|&hz| {
            let x = (hz / RESPONSE_RATE * RESPONSE_N as f32).clamp(0.0, (RESPONSE_N / 2 - 2) as f32);
            let i = x as usize;
            let g = mag[i] + (mag[i + 1] - mag[i]) * (x - i as f32);
            let g = 1.0 + (g - 1.0) * f.mix;
            g.max(1e-6)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level_with(kind: FilterKind, hz: f32, var: f32) -> f32 {
        let rate = 48_000.0;
        let f = Filter { on: true, kind, cutoff: 1000.0, resonance: 0.0, var, ..Filter::default() };
        let t = Tuned::new(&f, f.cutoff, f.resonance, 0.0, 1.0, 0.0, rate);
        let mut vf = VoiceFilter::default();
        let mut buf: Vec<[f32; 2]> = (0..9600).map(|i| [(i as f32 * 2.0 * PI * hz / rate).sin(); 2]).collect();
        vf.process(&t, &mut buf);
        buf[4800..].iter().fold(0.0f32, |m, f| m.max(f[0].abs()))
    }

    fn level(kind: FilterKind, hz: f32) -> f32 {
        level_with(kind, hz, 0.0)
    }

    #[test]
    fn the_pass_filters_keep_their_side_of_the_cutoff() {
        assert!(level(FilterKind::LowPass24, 100.0) > 0.9);
        assert!(level(FilterKind::LowPass24, 8000.0) < 0.02);
        assert!(level(FilterKind::HighPass12, 100.0) < 0.05);
        assert!(level(FilterKind::Ladder, 8000.0) < 0.05);
        assert!(level(FilterKind::Ladder, 100.0) > 0.5);
        assert!(level(FilterKind::LowPass6, 8000.0) < level(FilterKind::LowPass6, 100.0) * 0.2);
        assert!(level(FilterKind::LowPass18, 8000.0) < 0.01);
        assert!(level(FilterKind::Ladder12, 8000.0) < level(FilterKind::Ladder6, 8000.0));
        let f = Filter { on: true, kind: FilterKind::LowPass24, cutoff: 1000.0, resonance: 0.0, ..Filter::default() };
        let r = response(&f, &[100.0, 8000.0]);
        assert!(r[0] > 0.9 && r[1] < 0.02, "{r:?}");
    }

    #[test]
    fn var_moves_the_second_filter_and_the_shelf_gain() {
        assert!(level_with(FilterKind::LowHigh, 300.0, 0.0) > level_with(FilterKind::LowHigh, 300.0, 0.9), "a higher high pass cuts the lows");
        assert!(level_with(FilterKind::LowShelf12, 100.0, 1.0) > 4.0, "+24 dB on the lows");
        assert!(level_with(FilterKind::LowShelf12, 100.0, 0.0) < 0.2, "−24 dB on the lows");
        assert!(level_with(FilterKind::MorphLbh, 100.0, 0.0) > 0.9 && level_with(FilterKind::MorphLbh, 100.0, 1.0) < 0.1, "morphs from low to high pass");
    }

    #[test]
    fn pan_moves_the_cutoff_apart_between_channels() {
        let rate = 48_000.0;
        let f = Filter { on: true, kind: FilterKind::LowPass24, cutoff: 1000.0, resonance: 0.0, ..Filter::default() };
        let t = Tuned::new(&f, 1000.0, 0.0, 0.0, 1.0, -1.0, rate);
        let mut vf = VoiceFilter::default();
        let mut buf: Vec<[f32; 2]> = (0..9600).map(|i| [(i as f32 * 2.0 * PI * 2500.0 / rate).sin(); 2]).collect();
        vf.process(&t, &mut buf);
        let peak = |c: usize| buf[4800..].iter().fold(0.0f32, |m, f| m.max(f[c].abs()));
        assert!(peak(0) > peak(1) * 4.0, "the left cutoff rose: {} vs {}", peak(0), peak(1));
    }

    #[test]
    fn every_type_stays_finite_when_pushed() {
        for kind in FilterKind::ALL {
            let f = Filter { on: true, kind, cutoff: 800.0, resonance: 1.0, var: 1.0, drive: 1.0, ..Filter::default() };
            let t = Tuned::new(&f, 800.0, 1.0, 1.0, 1.0, 0.5, 48_000.0);
            let mut vf = VoiceFilter::default();
            let mut buf: Vec<[f32; 2]> = (0..4800).map(|i| [((i * 7) % 97) as f32 / 48.0 - 1.0; 2]).collect();
            vf.process(&t, &mut buf);
            assert!(buf.iter().all(|x| x[0].is_finite() && x[0].abs() < 100.0), "{kind:?}");
            assert_eq!(response(&f, &[100.0, 1000.0]).len(), 2);
        }
    }
}
