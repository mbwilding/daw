//! Multiband saturation. Crossovers that sum back flat split the sound into up to six bands,
//! each bent by its own style with its own drive, dynamics, tone, mix and level, then the whole
//! takes a tilt and a dry mix. With one smooth band it is exactly the saturation that came
//! before it had bands.

use crate::biquad::{Biquad, Shape};
use crate::db;
use crate::detect::{split, to_db};
use crate::dynamics::tanh;
use crate::fir;
use crate::multiband::{SEGMENTS, Splitter};
use crate::oversample::Oversampler;
use crate::saturation_voice::{Amp, Fade, Octave, Tone, makeup};
use daw_core::fx::{Oversampling, Placement, Resolution, SAT_BANDS, SatBand, SatChannels, SatFilter, SatStyle, Saturation, XCurve};

/// The bits a bit crushed band keeps, as a step size, for a drive in dB.
fn crush_step(drive_db: f32) -> f32 {
    (16.0 - drive_db.max(0.0) * 0.38).max(1.5).exp2() * 0.5
}

/// A style's curve on its own, without the filters some styles wrap around it: `drive` is the
/// gain into it and `q` the bit crusher's step.
#[inline]
fn curve(style: SatStyle, drive: f32, q: f32, x: f32) -> f32 {
    let z = x * drive;
    match style {
        SatStyle::SubtleSaturation => (0.4 * z).atan() / 0.4,
        SatStyle::SubtleTube => (tanh(0.5 * z + 0.05) - tanh(0.05)) / 0.5,
        SatStyle::BrokenTube => {
            let w = tanh(2.4 * z + 0.9) - tanh(0.9);
            w.signum() * (w.abs() - 0.08).max(0.0) * 1.1
        }
        SatStyle::SubtleTape => {
            let w = 0.35 * z;
            w / (1.0 + w.abs().powf(2.2)).powf(1.0 / 2.2) / 0.35
        }
        SatStyle::LushTransformer => tanh(1.3 * z) / 1.05,
        SatStyle::AmericanClean => {
            if z > 0.0 {
                tanh(0.9 * z) / 0.95
            } else {
                tanh(0.8 * z) / 0.9
            }
        }
        SatStyle::BritishCrunch => (tanh(1.6 * z + 0.2) - tanh(0.2)) / 1.1,
        SatStyle::AmericanLead => tanh(2.5 * tanh(1.5 * z)) * 0.95,
        SatStyle::BritishLead => tanh(4.0 * tanh(2.0 * z + 0.3) - 4.0 * tanh(0.3)) * 0.9,
        SatStyle::Gentle => z / (1.0 + z.abs()),
        SatStyle::Smooth | SatStyle::Transformer | SatStyle::Smudge => tanh(z),
        SatStyle::Heavy => tanh(z * (1.0 + 0.3 * z * z).min(1e4)),
        SatStyle::HardClip => z.clamp(-1.0, 1.0),
        SatStyle::CleanTube => (tanh(0.8 * z + 0.1) - tanh(0.1)) / 0.8,
        SatStyle::WarmTube => tanh(z + 0.3) - tanh(0.3),
        SatStyle::HotTube => (tanh(1.3 * z + 0.6) - tanh(0.6)) / 1.1,
        SatStyle::LightTape => {
            let w = 0.6 * z;
            w / (1.0 + w.abs().powf(2.2)).powf(1.0 / 2.2) / 0.6
        }
        SatStyle::Tape => z / (1.0 + z.abs().powf(2.2)).powf(1.0 / 2.2),
        SatStyle::HeavyTape => {
            let w = 1.4 * z + 0.05 * z * z.abs().min(8.0);
            w / (1.0 + w.abs().powf(1.6)).powf(1.0 / 1.6)
        }
        SatStyle::DrivenTransformer => tanh(1.6 * z) / 1.1,
        SatStyle::CleanAmp => {
            if z > 0.0 {
                tanh(1.15 * z) / 1.1
            } else {
                tanh(z)
            }
        }
        SatStyle::Amp => {
            if z > 0.0 {
                tanh(1.5 * z) / 1.2
            } else {
                tanh(1.1 * z) / 1.1
            }
        }
        SatStyle::LeadAmp => tanh(3.0 * tanh(2.0 * z + 0.2) - 3.0 * tanh(0.2)) * 0.9,
        SatStyle::Breakdown => {
            let t = tanh(z);
            t.signum() * (t.abs() - 0.2).max(0.0) / 0.8
        }
        SatStyle::Foldback => 1.0 - (((z + 1.0).rem_euclid(4.0)) - 2.0).abs(),
        SatStyle::Rectify => 0.5 * (tanh(z) + tanh(z.abs())),
        SatStyle::Destroy => {
            let w = (0.6 * tanh(4.0 * z) + 0.4 * (3.0 * z).sin()).clamp(-1.0, 1.0);
            (w * 6.0).round() / 6.0
        }
        SatStyle::BitCrush => (x * q).round() / q,
        SatStyle::Decimate | SatStyle::XShaper | SatStyle::XShaperAsym => x,
        SatStyle::Diode1 => {
            if z >= 0.0 {
                1.0 - (-z).exp()
            } else {
                -(1.0 - (0.6 * z).exp()) / 0.6 * 0.5
            }
        }
        SatStyle::Diode2 => z / (1.0 + z.abs().min(1e4).powi(4)).powf(0.25),
        SatStyle::SineFold => (z * std::f32::consts::FRAC_PI_2).sin(),
        SatStyle::ZeroSquare => {
            let a = (z.abs() - 0.15).max(0.0) * 1.5;
            z.signum() * tanh(a.min(100.0) * a.min(100.0))
        }
        SatStyle::Asym => {
            if z >= 0.0 {
                tanh(z)
            } else {
                0.5 * tanh(2.0 * z)
            }
        }
    }
}

/// How far the drive has moved an X-shaper from its curve A to its curve B, 0 to 1.
fn morph(drive_db: f32) -> f32 {
    (drive_db / 36.0).clamp(0.0, 1.0)
}

/// What the drawn curves make of `x`, `t` of the way from A to B.
#[inline]
fn xshape(curves: &[XCurve; 2], asym: bool, t: f32, x: f32) -> f32 {
    let x = x.clamp(-1.0, 1.0);
    let (a, b) = (curves[0].shape(x, asym), curves[1].shape(x, asym));
    a + (b - a) * t
}

/// What a style at a drive makes of a steady input, for drawing its curve; `curves` are the
/// X-shaper's.
pub fn transfer(style: SatStyle, drive_db: f32, curves: &[XCurve; 2], x: f32) -> f32 {
    if style.drawn() {
        return xshape(curves, style == SatStyle::XShaperAsym, morph(drive_db), x);
    }
    curve(style, db(drive_db), crush_step(drive_db), x)
}

/// A state variable filter that blends from low pass through band pass to high pass.
#[derive(Clone, Copy, Default)]
struct Morph {
    g: f32,
    k: f32,
    /// How much of the low, band and high outputs it plays.
    mix: [f32; 3],
    ic: [[f32; 2]; 2],
}

impl Morph {
    fn set(&mut self, kind: f32, freq: f32, q: f32, rate: f32) {
        self.g = (std::f32::consts::PI * freq.clamp(10.0, rate * 0.45) / rate).tan();
        self.k = 1.0 / q.max(0.1);
        let t = kind.clamp(0.0, 1.0) * 2.0;
        self.mix = if t <= 1.0 { [1.0 - t, t, 0.0] } else { [0.0, 2.0 - t, t - 1.0] };
    }

    #[inline]
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        let (a2, a3) = (self.g * a1, self.g * self.g * a1);
        std::array::from_fn(|c| {
            let [ic1, ic2] = &mut self.ic[c];
            let v3 = x[c] - *ic2;
            let v1 = a1 * *ic1 + a2 * v3;
            let v2 = *ic2 + a2 * *ic1 + a3 * v3;
            *ic1 = 2.0 * v1 - *ic1;
            *ic2 = 2.0 * v2 - *ic2;
            let high = x[c] - self.k * v1 - v2;
            self.mix[0] * v2 + self.mix[1] * self.k * v1 + self.mix[2] * high
        })
    }
}

/// A one pole low pass, per channel.
#[derive(Clone, Copy, Default)]
struct Pole {
    k: f32,
    y: [f32; 2],
}

impl Pole {
    fn set(&mut self, freq: f32, rate: f32) {
        self.k = 1.0 - (-std::f32::consts::TAU * freq / rate).exp();
    }

    #[inline]
    fn run(&mut self, c: usize, x: f32) -> f32 {
        self.y[c] += self.k * (x - self.y[c]);
        self.y[c]
    }
}

#[derive(Clone, Copy, Default)]
struct Band {
    on: bool,
    style: SatStyle,
    drive: f32,
    drive_db: f32,
    dynamics: f32,
    tilt: f32,
    mix: f32,
    level: f32,
    placement: Placement,
    env: f32,
    attack: f32,
    release: f32,
    tone: Pole,
    dc: Pole,
    /// What the style filters before or after bending: the transformer's flux, the amp's
    /// voicing and the tape's top end.
    pre: Pole,
    post: Pole,
    hold: f32,
    held: [f32; 2],
    count: f32,
    q: f32,
    feedback: f32,
    ring: Biquad,
    last: [f32; 2],
    /// Each channel's share of the drive, from the balance.
    gains: [f32; 2],
    mid_side: bool,
    curves: [XCurve; 2],
    morph: f32,
    amp: Amp,
    tone_eq: Tone,
    octave: Octave,
    fade: Fade,
    unrestricted: bool,
    /// The level after the band's pan, per channel of its pair.
    pans: [f32; 2],
    mute: bool,
}

/// What a pan from −1 to 1 leaves each channel: the far side falls to silence, the near side
/// stays whole.
fn pan_gains(pan: f32) -> [f32; 2] {
    let p = pan.clamp(-1.0, 1.0);
    [(1.0 - p).min(1.0), (1.0 + p).min(1.0)]
}

impl Band {
    fn configure(&mut self, b: &SatBand, s: &Saturation, rate: f32) {
        self.unrestricted = s.unrestricted;
        self.feedback = b.feedback.clamp(0.0, if s.unrestricted { 1.5 } else { 0.95 });
        self.ring.set(Shape::BandPass, b.feedback_freq.clamp(20.0, rate * 0.45), 1.5, 0.0, rate);
        let balance = (s.balance.clamp(-1.0, 1.0) + b.drive_pan.clamp(-1.0, 1.0)) * 12.0;
        self.gains = [db(-balance), db(balance)];
        self.pans = pan_gains(b.level_pan);
        self.mute = b.mute;
        self.amp.set(b.style, rate);
        self.tone_eq.set(b, rate);
        self.octave.set(rate);
        self.fade.set(rate);
        self.mid_side = s.channels == SatChannels::MidSide;
        let global_db = s.drive_db;
        self.on = b.on;
        self.style = b.style;
        self.drive_db = global_db + b.drive_db;
        self.drive = db(self.drive_db);
        self.dynamics = b.dynamics;
        self.tilt = b.tone * 0.8;
        self.mix = b.mix;
        let made_up = if s.compensate { makeup(b.style, self.drive_db, &s.x_curves) } else { 1.0 };
        self.level = if b.level_db <= -60.0 { 0.0 } else { db(b.level_db) * made_up };
        self.placement = b.placement;
        self.attack = crate::coeff(10.0, rate);
        self.release = crate::coeff(120.0, rate);
        self.tone.set(1000.0, rate);
        self.dc.set(10.0, rate);
        let heat = (self.drive_db / 36.0).clamp(0.0, 1.0);
        match b.style {
            SatStyle::Transformer => self.pre.set(60.0, rate),
            SatStyle::LushTransformer => {
                self.pre.set(90.0, rate);
                self.post.set(12_000.0, rate);
            }
            SatStyle::DrivenTransformer => self.pre.set(120.0, rate),
            SatStyle::CleanAmp => {
                self.pre.set(150.0, rate);
                self.post.set(10_000.0, rate);
            }
            SatStyle::Amp => {
                self.pre.set(250.0, rate);
                self.post.set(7000.0, rate);
            }
            SatStyle::LeadAmp => {
                self.pre.set(500.0, rate);
                self.post.set(5000.0, rate);
            }
            SatStyle::LightTape => self.post.set(20_000.0 - 6000.0 * heat, rate),
            SatStyle::Tape => self.post.set(18_000.0 - 9000.0 * heat, rate),
            SatStyle::HeavyTape => self.post.set(14_000.0 - 8000.0 * heat, rate),
            SatStyle::Smudge => self.pre.set(300.0, rate),
            _ => {}
        }
        self.hold = 1.0 + heat * heat * 63.0 * rate / 48_000.0;
        self.q = crush_step(self.drive_db);
        self.curves = s.x_curves;
        self.morph = morph(self.drive_db);
    }

    /// The band's part of the sound through its channel pair, drive balance and feedback.
    #[inline]
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut w = if self.mid_side { [(x[0] + x[1]) * 0.5, (x[0] - x[1]) * 0.5] } else { x };
        let feedback = if self.feedback > 0.0 && !self.unrestricted { self.feedback * self.fade.run(w) } else { self.feedback };
        for c in 0..2 {
            if feedback > 0.0 {
                w[c] += feedback * self.ring.tick(c, self.last[c]);
            }
            w[c] *= self.gains[c];
        }
        let mut y = self.bend(w);
        if self.feedback > 0.0 {
            self.last = [y[0].clamp(-4.0, 4.0), y[1].clamp(-4.0, 4.0)];
        }
        y = [y[0] * self.pans[0], y[1] * self.pans[1]];
        if self.mid_side { [y[0] + y[1], y[0] - y[1]] } else { y }
    }

    /// The band's part of the sound, bent.
    #[inline]
    fn bend(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut y = [0.0; 2];
        if self.style == SatStyle::Decimate {
            self.count += 1.0;
            if self.count >= self.hold {
                self.count -= self.hold;
                self.held = x;
            }
            y = self.held;
        }
        for c in 0..2 {
            let z = x[c] * self.drive;
            y[c] = match self.style {
                SatStyle::LightTape | SatStyle::Tape | SatStyle::HeavyTape => self.post.run(c, curve(self.style, self.drive, self.q, x[c])),
                SatStyle::Transformer => {
                    let flux = self.pre.run(c, z);
                    tanh(z - flux) + tanh(flux)
                }
                SatStyle::DrivenTransformer => {
                    let flux = self.pre.run(c, z);
                    (tanh(1.8 * (z - flux)) + tanh(2.0 * flux)) / 1.5
                }
                SatStyle::LushTransformer => {
                    let flux = self.pre.run(c, z);
                    self.post.run(c, (tanh(1.3 * (z - flux)) / 1.3 + tanh(1.6 * flux)) / 1.2)
                }
                SatStyle::AmericanClean | SatStyle::AmericanLead | SatStyle::BritishCrunch | SatStyle::BritishLead => {
                    let voiced = self.amp.pre(c, x[c]);
                    self.amp.post(c, curve(self.style, self.drive, self.q, voiced))
                }
                SatStyle::Breakdown => {
                    let sub = self.octave.run(c, x[c]);
                    curve(SatStyle::Breakdown, self.drive, self.q, x[c]) * 0.7 + 0.5 * tanh(self.drive * sub)
                }
                SatStyle::CleanAmp | SatStyle::Amp | SatStyle::LeadAmp => {
                    let push = if self.style == SatStyle::LeadAmp { 1.0 } else { 0.5 };
                    let voiced = x[c] + push * (x[c] - self.pre.run(c, x[c]));
                    self.post.run(c, curve(self.style, self.drive, self.q, voiced))
                }
                SatStyle::Smudge => {
                    let t = tanh(z);
                    let smear = self.pre.run(c, t.abs());
                    tanh(z + 1.5 * smear * t.signum()) * 0.8
                }
                SatStyle::Decimate => y[c],
                SatStyle::XShaper => xshape(&self.curves, false, self.morph, x[c]),
                SatStyle::XShaperAsym => xshape(&self.curves, true, self.morph, x[c]),
                style => curve(style, self.drive, self.q, x[c]),
            };
            if matches!(self.style, SatStyle::SubtleTube | SatStyle::BrokenTube | SatStyle::BritishCrunch | SatStyle::BritishLead | SatStyle::Breakdown | SatStyle::AmericanClean | SatStyle::WarmTube | SatStyle::CleanTube | SatStyle::HotTube | SatStyle::HeavyTape | SatStyle::CleanAmp | SatStyle::Amp | SatStyle::LeadAmp | SatStyle::Rectify | SatStyle::Smudge | SatStyle::Diode1 | SatStyle::Asym | SatStyle::XShaperAsym) {
                y[c] -= self.dc.run(c, y[c]);
            }
        }
        if self.dynamics != 0.0 {
            let level = to_db(x[0].abs().max(x[1].abs()));
            let k = if level > self.env { self.attack } else { self.release };
            self.env = level + k * (self.env - level);
            let env = self.env.max(-80.0);
            let cut = if self.dynamics < 0.0 { -self.dynamics * env.min(0.0) } else { -self.dynamics * (env + 30.0).max(0.0) };
            let g = db((cut * 0.5).max(-18.0));
            y = [y[0] * g, y[1] * g];
        }
        if self.tilt != 0.0 {
            for (c, v) in y.iter_mut().enumerate() {
                let low = self.tone.run(c, *v);
                *v = low * (1.0 - self.tilt) + (*v - low) * (1.0 + self.tilt);
            }
        }
        if self.tone_eq.on {
            for (c, v) in y.iter_mut().enumerate() {
                *v = self.tone_eq.run(c, *v);
            }
        }
        y
    }
}

/// The bands split with linear phase filters, at the base rate.
struct Linear {
    bands: fir::Bands<SAT_BANDS>,
    /// The spans and order the kernels were made for.
    made: ([(usize, f32, f32); SAT_BANDS], usize, usize),
}

impl Linear {
    fn new(rate: f32, extra: usize) -> Box<Linear> {
        Box::new(Linear { bands: fir::Bands::new(Resolution::Medium, rate, extra), made: ([(0, 0.0, 0.0); SAT_BANDS], 0, 0) })
    }

    fn latency(&self) -> usize {
        self.bands.latency()
    }

    fn configure(&mut self, spans: &[(usize, f32, f32)], order: usize, rate: f32) {
        let mut key = ([(0, 0.0, 0.0); SAT_BANDS], spans.len(), order);
        key.0[..spans.len()].copy_from_slice(spans);
        if key == self.made {
            return;
        }
        self.made = key;
        let low = |f: f32, edge: f32| 1.0 / (1.0 + (f / edge.clamp(10.0, rate * 0.45)).powi(order as i32));
        self.bands.design(spans.len(), |j, f| {
            let left = spans[..j].iter().map(|sp| 1.0 - low(f, sp.2)).product::<f32>();
            if j + 1 < spans.len() { left * low(f, spans[j].2) } else { left }
        });
    }

    /// Take in a frame; hand back the delayed dry sound and each band's part.
    #[inline]
    fn split(&mut self, x: [f32; 2], n: usize, segs: &mut [[f32; 2]; SEGMENTS]) -> [f32; 2] {
        self.bands.split(x, n, segs)
    }
}

pub struct SaturationFx {
    os: Option<Oversampler>,
    splitter: Splitter,
    /// Linear phase splitting, with an oversampler for each band when oversampling.
    linear: Option<Box<Linear>>,
    band_os: Vec<Oversampler>,
    /// The band each segment belongs to, low to high.
    owners: [usize; SAT_BANDS],
    count: usize,
    bands: [Band; SAT_BANDS],
    solos: u8,
    /// The input's and output's level per channel, from their pans.
    pan_in: [f32; 2],
    pan_out: [f32; 2],
    segs: [[f32; 2]; SEGMENTS],
    tilt: f32,
    mix: f32,
    out: f32,
    lp: f32,
    low: [f32; 2],
    place: SatFilter,
    /// The filter at the rate the bands run, and one per band at the base rate for linear phase.
    filter: Morph,
    seg_filters: [Morph; SAT_BANDS],
    /// The filter's settings, kept to tune it again for each note.
    tune: (f32, f32, f32, f32),
    rate: f32,
    note: Option<u8>,
}

impl SaturationFx {
    /// A saturation built for `s`'s oversampling and phase, which it keeps: others need another.
    pub fn new(s: &Saturation, rate: f32) -> Self {
        let factor = (s.oversampling != Oversampling::Off).then(|| s.oversampling.factor());
        let band_os: Vec<Oversampler> = if s.linear { factor.map(|f| (0..SAT_BANDS).map(|_| Oversampler::new(f)).collect()).unwrap_or_default() } else { Vec::new() };
        let extra = band_os.first().map_or(0, Oversampler::latency);
        let mut fx = SaturationFx {
            os: factor.filter(|_| !s.linear).map(Oversampler::new),
            splitter: Splitter::default(),
            linear: s.linear.then(|| Linear::new(rate, extra)),
            band_os,
            owners: [0; SAT_BANDS],
            count: 0,
            bands: [Band::default(); SAT_BANDS],
            solos: 0,
            pan_in: [1.0; 2],
            pan_out: [1.0; 2],
            segs: [[0.0; 2]; SEGMENTS],
            tilt: 0.0,
            mix: 1.0,
            out: 1.0,
            lp: 0.0,
            low: [0.0; 2],
            place: SatFilter::Off,
            filter: Morph::default(),
            seg_filters: [Morph::default(); SAT_BANDS],
            tune: (0.0, 1000.0, 1.0, 0.0),
            rate,
            note: None,
        };
        fx.configure(s, rate);
        fx
    }

    /// A note started: the filter follows it as far as its key tracking says.
    pub fn note(&mut self, key: u8) {
        self.note = Some(key);
        self.tune_filter();
    }

    fn tune_filter(&mut self) {
        let (kind, freq, q, track) = self.tune;
        let freq = freq * self.note.map_or(1.0, |n| ((n as f32 - 60.0) / 12.0 * track).exp2());
        let factor = self.os.as_ref().map_or(1, |o| o.factor()) as f32;
        self.filter.set(kind, freq, q, self.rate * factor);
        for f in &mut self.seg_filters {
            f.set(kind, freq, q, self.rate);
        }
    }

    pub fn latency(&self) -> usize {
        match &self.linear {
            Some(lin) => lin.latency() + self.band_os.first().map_or(0, Oversampler::latency),
            None => self.os.as_ref().map_or(0, |o| o.latency()),
        }
    }

    pub fn configure(&mut self, s: &Saturation, base: f32) {
        let factor = self.os.as_ref().or(self.band_os.first()).map_or(1, |o| o.factor());
        let rate = base * factor as f32;
        let (spans, n) = s.spans();
        let mut edges = [0.0; SAT_BANDS];
        for (k, &(i, _, _)) in spans[..n].iter().enumerate() {
            self.owners[k] = i;
            if k > 0 {
                edges[k - 1] = spans[k].1.clamp(10.0, base * 0.45);
            }
        }
        self.count = n;
        let order = s.slope.order();
        match self.linear.as_mut() {
            Some(lin) => lin.configure(&spans[..n], order, base),
            None => self.splitter.configure_slope(&edges[..n.saturating_sub(1)], order, rate),
        }
        for (band, b) in self.bands.iter_mut().zip(&s.bands) {
            band.configure(b, s, rate);
        }
        self.solos = s.solos();
        self.pan_in = pan_gains(s.input_pan);
        self.pan_out = pan_gains(s.output_pan);
        self.tilt = (s.tone - 0.5) * 0.8;
        self.mix = s.mix;
        self.out = db(s.output_db);
        self.lp = 1.0 - (-std::f32::consts::TAU * 1000.0 / base).exp();
        self.place = s.filter;
        self.tune = (s.filter_type, s.filter_freq, s.filter_q, s.key_track);
        self.tune_filter();
    }

    /// What segment `k` adds to the wet sound.
    #[inline]
    fn part(&mut self, k: usize, seg: [f32; 2]) -> [f32; 2] {
        let i = self.owners[k];
        if self.solos != 0 && self.solos & (1 << i) == 0 {
            return [0.0; 2];
        }
        let band = &mut self.bands[i];
        if band.mute {
            return [0.0; 2];
        }
        if !band.on {
            return seg;
        }
        let (work, rest) = split(band.placement, seg);
        let y = band.run(work);
        std::array::from_fn(|c| rest[c] + (work[c] * (1.0 - band.mix) + y[c] * band.mix) * band.level)
    }

    /// The wet sound toned and mixed with the dry.
    #[inline]
    fn finish(&mut self, x: [f32; 2], wet: [f32; 2], lp: f32) -> [f32; 2] {
        std::array::from_fn(|c| {
            self.low[c] += lp * (wet[c] - self.low[c]);
            let high = wet[c] - self.low[c];
            let toned = self.low[c] * (1.0 - self.tilt) + high * (1.0 + self.tilt);
            (x[c] * (1.0 - self.mix) + toned * self.mix) * self.out * self.pan_out[c]
        })
    }

    #[inline]
    fn frame(&mut self, x: [f32; 2], lp: f32) -> [f32; 2] {
        let into = if self.place == SatFilter::Pre { self.filter.run(x) } else { x };
        self.splitter.split(into, &mut self.segs);
        let mut wet = [0.0f32; 2];
        for k in 0..self.count {
            let p = self.part(k, self.segs[k]);
            wet = [wet[0] + p[0], wet[1] + p[1]];
        }
        if self.place == SatFilter::Post {
            wet = self.filter.run(wet);
        }
        self.finish(x, wet, lp)
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        if let Some(mut lin) = self.linear.take() {
            let mut band_os = std::mem::take(&mut self.band_os);
            for f in buf.as_chunks_mut::<2>().0 {
                let dry = lin.split([f[0] * self.pan_in[0], f[1] * self.pan_in[1]], self.count, &mut self.segs);
                let mut wet = [0.0f32; 2];
                for k in 0..self.count {
                    let seg = if self.place == SatFilter::Pre { self.seg_filters[k].run(self.segs[k]) } else { self.segs[k] };
                    let p = match band_os.get_mut(k) {
                        Some(os) => {
                            for v in os.up(seg).iter_mut() {
                                *v = self.part(k, *v);
                            }
                            os.down()
                        }
                        None => self.part(k, seg),
                    };
                    wet = [wet[0] + p[0], wet[1] + p[1]];
                }
                if self.place == SatFilter::Post {
                    wet = self.seg_filters[0].run(wet);
                }
                *f = self.finish(dry, wet, self.lp);
            }
            self.band_os = band_os;
            self.linear = Some(lin);
            return;
        }
        let factor = self.os.as_ref().map_or(1, |o| o.factor()) as f32;
        let lp = if factor > 1.0 { 1.0 - (1.0 - self.lp).powf(1.0 / factor) } else { self.lp };
        for f in buf.as_chunks_mut::<2>().0 {
            let x = [f[0] * self.pan_in[0], f[1] * self.pan_in[1]];
            *f = match self.os.take() {
                Some(mut os) => {
                    for v in os.up(x).iter_mut() {
                        *v = self.frame(*v, lp);
                    }
                    let y = os.down();
                    self.os = Some(os);
                    y
                }
                None => self.frame(x, lp),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    /// The saturation as it was before it had bands.
    fn old(s: &Saturation, buf: &mut [f32]) {
        let drive = db(s.drive_db);
        let tilt = (s.tone - 0.5) * 0.8;
        let lp = 1.0 - (-std::f32::consts::TAU * 1000.0 / RATE).exp();
        let mut low = [0.0f32; 2];
        for frame in buf.as_chunks_mut::<2>().0 {
            for (c, x) in frame.iter_mut().enumerate() {
                let y = tanh(*x * drive);
                low[c] += lp * (y - low[c]);
                let high = y - low[c];
                let toned = low[c] * (1.0 - tilt) + high * (1.0 + tilt);
                *x = (*x * (1.0 - s.mix) + toned * s.mix) * db(s.output_db);
            }
        }
    }

    #[test]
    fn one_smooth_band_sounds_as_the_saturation_did() {
        let s = Saturation { drive_db: 18.0, tone: 0.7, mix: 0.8, output_db: -3.0, compensate: false, ..Saturation::default() };
        let mut a = sine(220.0, 0.7, 4800);
        let mut b = a.clone();
        SaturationFx::new(&s, RATE).process(&mut a);
        old(&s, &mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn bands_at_rest_sum_back_flat() {
        let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
        s.bands[0].style = SatStyle::HardClip;
        s.add(300.0).unwrap();
        s.add(3000.0).unwrap();
        let mut buf = sine(1000.0, 0.25, 9600);
        let dry = buf.clone();
        SaturationFx::new(&s, RATE).process(&mut buf);
        assert!((rms(&buf[4800..]) - rms(&dry[4800..])).abs() < 0.01, "{} vs {}", rms(&buf[4800..]), rms(&dry[4800..]));
    }

    #[test]
    fn every_slope_and_linear_phase_sum_back_flat() {
        for linear in [false, true] {
            for slope in daw_core::fx::MbSlope::ALL {
                let mut s = Saturation { drive_db: 0.0, slope, linear, ..Saturation::default() };
                s.bands[0].style = SatStyle::HardClip;
                s.add(300.0).unwrap();
                s.add(3000.0).unwrap();
                let mut fx = SaturationFx::new(&s, RATE);
                let mut buf = sine(1000.0, 0.25, 24_000);
                let dry = buf.clone();
                fx.process(&mut buf);
                let (a, b) = (rms(&buf[2 * 12_000..]), rms(&dry[2 * 12_000..]));
                assert!((a - b).abs() < 0.01, "{slope:?} linear {linear}: {a} vs {b}");
                if linear {
                    let lag = 2 * fx.latency();
                    let worst = buf[2 * 12_000..].iter().zip(&dry[2 * 12_000 - lag..]).map(|(y, x)| (y - x).abs()).fold(0.0, f32::max);
                    assert!(worst < 0.01, "{slope:?} linear phase only delays: {worst}");
                }
            }
        }
    }

    #[test]
    fn linear_phase_oversampling_stays_in_step() {
        let mut s = Saturation { drive_db: 0.0, linear: true, oversampling: Oversampling::X4, ..Saturation::default() };
        s.bands[0].style = SatStyle::HardClip;
        s.add(1000.0).unwrap();
        let mut fx = SaturationFx::new(&s, RATE);
        let mut buf = sine(500.0, 0.25, 24_000);
        let dry = buf.clone();
        fx.process(&mut buf);
        let lag = 2 * fx.latency();
        let worst = buf[2 * 12_000..].iter().zip(&dry[2 * 12_000 - lag..]).map(|(y, x)| (y - x).abs()).fold(0.0, f32::max);
        assert!(worst < 0.02, "{worst}");
    }

    #[test]
    fn feedback_rings_at_its_frequency() {
        let level = |feedback: f32| {
            let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
            s.bands[0] = SatBand { feedback, feedback_freq: 3000.0, ..s.bands[0] };
            let mut buf = sine(3000.0, 0.02, 24_000);
            SaturationFx::new(&s, RATE).process(&mut buf);
            rms(&buf[2 * 12_000..])
        };
        let (off, on) = (level(0.0), level(0.8));
        assert!(on > off * 2.0, "{off} then {on}");
        assert!(on < 2.0, "it stays bounded: {on}");
    }

    #[test]
    fn mid_side_and_balance_choose_what_is_driven() {
        let out = |channels: SatChannels| {
            let mut s = Saturation { drive_db: 12.0, channels, balance: 1.0, ..Saturation::default() };
            s.bands[0].style = SatStyle::HardClip;
            let mut buf = sine(440.0, 0.5, 4800);
            SaturationFx::new(&s, RATE).process(&mut buf);
            buf
        };
        let stereo = out(SatChannels::Stereo);
        assert!(stereo.chunks(2).any(|f| (f[0] - f[1]).abs() > 0.1), "the right is driven harder than the left");
        let ms = out(SatChannels::MidSide);
        assert!(ms.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-5), "a mono sound has no side to drive");
    }

    #[test]
    fn each_band_saturates_only_its_part() {
        let mut s = Saturation { drive_db: 0.0, compensate: false, ..Saturation::default() };
        let high = s.add(2000.0).unwrap();
        s.bands[high].drive_db = 30.0;
        s.bands[high].style = SatStyle::HardClip;
        let mut low = sine(100.0, 0.5, 9600);
        let mut top = sine(6000.0, 0.5, 9600);
        let mut fx = SaturationFx::new(&s, RATE);
        fx.process(&mut low);
        let mut fx = SaturationFx::new(&s, RATE);
        fx.process(&mut top);
        assert!((peak(&low[4800..]) - 0.5).abs() < 0.05, "the low band is left alone: {}", peak(&low[4800..]));
        assert!(rms(&top[4800..]) > rms(&sine(6000.0, 0.5, 4800)) * 1.2, "the top is driven into clipping");
    }

    #[test]
    fn every_style_stays_finite_and_bounded() {
        for style in SatStyle::ALL {
            for os in [Oversampling::Off, Oversampling::X4] {
                let mut s = Saturation { drive_db: 24.0, oversampling: os, ..Saturation::default() };
                s.bands[0].style = style;
                s.bands[0].dynamics = 0.5;
                s.bands[0].tone = -0.5;
                let mut buf = sine(440.0, 0.9, 4800);
                SaturationFx::new(&s, RATE).process(&mut buf);
                assert!(buf.iter().all(|v| v.is_finite() && v.abs() < 4.0), "{style:?} {os:?} peaks at {}", peak(&buf));
                assert!(rms(&buf) > 0.05, "{style:?} {os:?} makes sound");
            }
        }
    }

    /// How much of the sound isn't the 440 Hz it was fed, as a share of the whole.
    fn harshness(style: SatStyle) -> f32 {
        let mut s = Saturation { drive_db: 12.0, ..Saturation::default() };
        s.bands[0].style = style;
        let mut buf = sine(440.0, 0.5, 19_200);
        SaturationFx::new(&s, RATE).process(&mut buf);
        let tail: Vec<f32> = buf[2 * 9600..].iter().step_by(2).copied().collect();
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in tail.iter().enumerate() {
            let w = std::f32::consts::TAU * 440.0 * i as f32 / RATE;
            re += v * w.cos();
            im += v * w.sin();
        }
        let n = tail.len() as f32;
        let fundamental = 2.0 * (re * re + im * im) / (n * n);
        let all = tail.iter().map(|v| v * v).sum::<f32>() / n;
        ((all - fundamental).max(0.0) / all).sqrt()
    }

    #[test]
    fn each_family_goes_from_mild_to_harsh() {
        use daw_core::fx::SatFamily;
        for style in SatStyle::ALL {
            assert_eq!(SatFamily::ALL.iter().filter(|f| f.styles().contains(&style)).count(), 1, "{style:?} sits in one family");
        }
        for f in [SatFamily::Saturation, SatFamily::Tube, SatFamily::Tape, SatFamily::Transformer, SatFamily::Amp] {
            let h: Vec<f32> = f.styles().iter().map(|s| harshness(*s)).collect();
            assert!(h.windows(2).all(|w| w[0] < w[1]), "{f:?}: {h:?}");
        }
    }

    #[test]
    fn solo_plays_one_band() {
        let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
        let high = s.add(2000.0).unwrap();
        s.bands[high].solo = true;
        let mut buf = sine(100.0, 0.5, 9600);
        SaturationFx::new(&s, RATE).process(&mut buf);
        assert!(rms(&buf[4800..]) < 0.02, "the low band is silent: {}", rms(&buf[4800..]));
    }

    #[test]
    fn several_bands_solo_at_once_and_muted_bands_are_silent() {
        let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
        let mid = s.add(1000.0).unwrap();
        let top = s.add(5000.0).unwrap();
        s.bands[0].solo = true;
        s.bands[top].solo = true;
        let level = |s: &Saturation, freq: f32| {
            let mut buf = sine(freq, 0.5, 9600);
            SaturationFx::new(s, RATE).process(&mut buf);
            rms(&buf[4800..])
        };
        assert!(level(&s, 100.0) > 0.3 && level(&s, 10_000.0) > 0.3, "both soloed bands play");
        assert!(level(&s, 2200.0) < 0.05, "the band between them doesn't");
        s.bands.iter_mut().for_each(|b| b.solo = false);
        s.bands[mid].mute = true;
        assert!(level(&s, 2200.0) < 0.05 && level(&s, 100.0) > 0.3, "a muted band is silent, the rest play");
    }

    #[test]
    fn positive_dynamics_squash_and_negative_expand() {
        let spread = |dynamics: f32| {
            let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
            s.bands[0].dynamics = dynamics;
            let mut loud = sine(440.0, 0.8, 9600);
            let mut quiet = sine(440.0, 0.05, 9600);
            SaturationFx::new(&s, RATE).process(&mut loud);
            SaturationFx::new(&s, RATE).process(&mut quiet);
            to_db(rms(&loud[4800..])) - to_db(rms(&quiet[4800..]))
        };
        let (flat, squash, open) = (spread(0.0), spread(1.0), spread(-1.0));
        assert!(squash < flat - 3.0 && open > flat + 3.0, "{squash} {flat} {open}");
    }

    #[test]
    fn compensation_keeps_the_level_as_the_drive_rises() {
        let level = |drive_db: f32, compensate: bool| {
            let s = Saturation { drive_db, compensate, ..Saturation::default() };
            let mut buf = sine(440.0, 0.25, 9600);
            SaturationFx::new(&s, RATE).process(&mut buf);
            to_db(rms(&buf[4800..]))
        };
        assert!((level(24.0, true) - level(0.0, true)).abs() < 1.5, "{} {}", level(24.0, true), level(0.0, true));
        assert!(level(24.0, false) - level(0.0, false) > 6.0);
    }

    #[test]
    fn band_tone_pans_and_level_shape_its_output() {
        let mut s = Saturation { drive_db: 0.0, compensate: false, ..Saturation::default() };
        s.bands[0].style = SatStyle::Gentle;
        let run = |s: &Saturation, freq: f32| {
            let mut buf = sine(freq, 0.1, 9600);
            SaturationFx::new(s, RATE).process(&mut buf);
            buf
        };
        let base = rms(&run(&s, 60.0)[4800..]);
        s.bands[0].bass = 12.0;
        assert!(rms(&run(&s, 60.0)[4800..]) > base * 2.5, "the bass shelf lifts the lows");
        s.bands[0].bass = 0.0;
        s.bands[0].level_pan = 1.0;
        let buf = run(&s, 440.0);
        let (l, r): (Vec<f32>, Vec<f32>) = buf[4800..].as_chunks::<2>().0.iter().map(|f| (f[0], f[1])).unzip();
        assert!(rms(&l) < 1e-4 && rms(&r) > 0.05, "panned hard right");
        s.bands[0].level_pan = 0.0;
        s.bands[0].level_db = -60.0;
        assert!(rms(&run(&s, 440.0)[4800..]) < 1e-6, "the bottom of the level is silence");
    }

    #[test]
    fn restricted_feedback_dies_away_in_silence() {
        let tail = |unrestricted: bool| {
            let mut s = Saturation { drive_db: 12.0, unrestricted, ..Saturation::default() };
            s.bands[0].feedback = 1.0;
            let mut buf = sine(1000.0, 0.5, 4800);
            buf.extend(std::iter::repeat_n(0.0, 2 * 48_000));
            SaturationFx::new(&s, RATE).process(&mut buf);
            rms(&buf[buf.len() - 9600..])
        };
        assert!(tail(false) < 1e-4, "{}", tail(false));
        assert!(tail(true) > tail(false));
    }

    #[test]
    fn breakdown_adds_an_octave_down() {
        let mut s = Saturation { drive_db: 6.0, ..Saturation::default() };
        s.bands[0].style = SatStyle::Breakdown;
        let mut buf = sine(400.0, 0.5, 19_200);
        SaturationFx::new(&s, RATE).process(&mut buf);
        let tail: Vec<f32> = buf[2 * 9600..].iter().step_by(2).copied().collect();
        let power = |f: f32| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in tail.iter().enumerate() {
                let w = std::f32::consts::TAU * f * i as f32 / RATE;
                re += v * w.cos();
                im += v * w.sin();
            }
            re * re + im * im
        };
        assert!(power(200.0) > 0.05 * power(400.0), "{} {}", power(200.0), power(400.0));
    }

    #[test]
    fn the_x_shaper_moves_from_curve_a_to_curve_b_with_the_drive() {
        let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
        s.bands[0].style = SatStyle::XShaper;
        let mut buf = sine(440.0, 0.5, 4800);
        let want = buf.clone();
        SaturationFx::new(&s, RATE).process(&mut buf);
        assert!(buf.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3), "curve A is a straight line");
        s.drive_db = 36.0;
        assert!((transfer(SatStyle::XShaper, 36.0, &s.x_curves, 0.5) - s.x_curves[1].shape(0.5, false)).abs() < 1e-6);
        assert!((transfer(SatStyle::XShaper, 36.0, &s.x_curves, -0.5) + s.x_curves[1].shape(0.5, false)).abs() < 1e-6, "symmetric");
        let mut flat = s;
        flat.x_curves[1] = daw_core::fx::XCurve { points: [0.5; daw_core::fx::XCURVE_POINTS] };
        flat.bands[0].style = SatStyle::XShaperAsym;
        assert!(transfer(SatStyle::XShaperAsym, 36.0, &flat.x_curves, 0.7).abs() < 1e-6, "a flat line through the middle silences the asymmetric shaper");
    }

    #[test]
    fn the_filter_shapes_before_or_after_and_follows_notes() {
        let level = |filter: SatFilter, kind: f32, hz: f32, note: Option<u8>| {
            let s = Saturation { drive_db: 0.0, filter, filter_type: kind, filter_freq: 500.0, key_track: 1.0, ..Saturation::default() };
            let mut fx = SaturationFx::new(&s, RATE);
            if let Some(n) = note {
                fx.note(n);
            }
            let mut buf = sine(hz, 0.3, 9600);
            fx.process(&mut buf);
            rms(&buf[4800..])
        };
        let open = level(SatFilter::Off, 0.0, 5000.0, None);
        for place in [SatFilter::Pre, SatFilter::Post] {
            assert!(level(place, 0.0, 5000.0, None) < open * 0.1, "{place:?} low pass takes out the highs");
            assert!(level(place, 1.0, 5000.0, None) > open * 0.8, "{place:?} high pass keeps them");
            assert!(level(place, 1.0, 60.0, None) < open * 0.1, "{place:?} high pass takes out the lows");
        }
        assert!(level(SatFilter::Pre, 0.0, 5000.0, Some(96)) > open * 0.5, "three octaves up the low pass opens past 5 kHz");
    }
}
