//! Multiband saturation. Crossovers that sum back flat split the sound into up to six bands,
//! each bent by its own style with its own drive, dynamics, tone, mix and level, then the whole
//! takes a tilt and a dry mix. With one smooth band it is exactly the saturation that came
//! before it had bands.

use crate::db;
use crate::detect::{split, to_db};
use crate::dynamics::tanh;
use crate::multiband::{SEGMENTS, Splitter};
use crate::oversample::Oversampler;
use daw_core::fx::{Oversampling, Placement, SAT_BANDS, SatBand, SatStyle, Saturation};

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
        SatStyle::Decimate => x,
    }
}

/// What a style at a drive makes of a steady input, for drawing its curve.
pub fn transfer(style: SatStyle, drive_db: f32, x: f32) -> f32 {
    curve(style, db(drive_db), crush_step(drive_db), x)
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
}

impl Band {
    fn configure(&mut self, b: &SatBand, global_db: f32, rate: f32) {
        self.on = b.on;
        self.style = b.style;
        self.drive_db = global_db + b.drive_db;
        self.drive = db(self.drive_db);
        self.dynamics = b.dynamics;
        self.tilt = b.tone * 0.8;
        self.mix = b.mix;
        self.level = db(b.level_db);
        self.placement = b.placement;
        self.attack = crate::coeff(10.0, rate);
        self.release = crate::coeff(120.0, rate);
        self.tone.set(1000.0, rate);
        self.dc.set(10.0, rate);
        let heat = (self.drive_db / 36.0).clamp(0.0, 1.0);
        match b.style {
            SatStyle::Transformer => self.pre.set(60.0, rate),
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
                style => curve(style, self.drive, self.q, x[c]),
            };
            if matches!(self.style, SatStyle::WarmTube | SatStyle::CleanTube | SatStyle::HotTube | SatStyle::HeavyTape | SatStyle::CleanAmp | SatStyle::Amp | SatStyle::LeadAmp | SatStyle::Rectify | SatStyle::Smudge) {
                y[c] -= self.dc.run(c, y[c]);
            }
        }
        if self.dynamics != 0.0 {
            let level = to_db(x[0].abs().max(x[1].abs()));
            let k = if level > self.env { self.attack } else { self.release };
            self.env = level + k * (self.env - level);
            let env = self.env.max(-80.0);
            let cut = if self.dynamics > 0.0 { self.dynamics * env.min(0.0) } else { self.dynamics * (env + 30.0).max(0.0) };
            let g = db((cut * 0.5).max(-18.0));
            y = [y[0] * g, y[1] * g];
        }
        if self.tilt != 0.0 {
            for (c, v) in y.iter_mut().enumerate() {
                let low = self.tone.run(c, *v);
                *v = low * (1.0 - self.tilt) + (*v - low) * (1.0 + self.tilt);
            }
        }
        y
    }
}

pub struct SaturationFx {
    os: Option<Oversampler>,
    splitter: Splitter,
    /// The band each segment belongs to, low to high.
    owners: [usize; SAT_BANDS],
    count: usize,
    bands: [Band; SAT_BANDS],
    solo: Option<usize>,
    segs: [[f32; 2]; SEGMENTS],
    tilt: f32,
    mix: f32,
    out: f32,
    lp: f32,
    low: [f32; 2],
}

impl SaturationFx {
    /// A saturation built for `s`'s oversampling, which it keeps: another factor needs another.
    pub fn new(s: &Saturation, rate: f32) -> Self {
        let os = (s.oversampling != Oversampling::Off).then(|| Oversampler::new(s.oversampling.factor()));
        let mut fx = SaturationFx {
            os,
            splitter: Splitter::default(),
            owners: [0; SAT_BANDS],
            count: 0,
            bands: [Band::default(); SAT_BANDS],
            solo: None,
            segs: [[0.0; 2]; SEGMENTS],
            tilt: 0.0,
            mix: 1.0,
            out: 1.0,
            lp: 0.0,
            low: [0.0; 2],
        };
        fx.configure(s, rate);
        fx
    }

    pub fn latency(&self) -> usize {
        self.os.as_ref().map_or(0, |o| o.latency())
    }

    pub fn configure(&mut self, s: &Saturation, rate: f32) {
        let rate = rate * self.os.as_ref().map_or(1, |o| o.factor()) as f32;
        let (spans, n) = s.spans();
        let mut edges = [0.0; SAT_BANDS];
        for (k, &(i, _, _)) in spans[..n].iter().enumerate() {
            self.owners[k] = i;
            if k > 0 {
                edges[k - 1] = spans[k].1.clamp(10.0, rate * 0.45);
            }
        }
        self.count = n;
        self.splitter.configure(&edges[..n.saturating_sub(1)], rate);
        for (band, b) in self.bands.iter_mut().zip(&s.bands) {
            band.configure(b, s.drive_db, rate);
        }
        self.solo = s.soloed();
        self.tilt = (s.tone - 0.5) * 0.8;
        self.mix = s.mix;
        self.out = db(s.output_db);
        self.lp = 1.0 - (-std::f32::consts::TAU * 1000.0 / rate).exp();
    }

    #[inline]
    fn frame(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.splitter.split(x, &mut self.segs);
        let mut wet = [0.0f32; 2];
        for k in 0..self.count {
            let i = self.owners[k];
            if self.solo.is_some_and(|s| s != i) {
                continue;
            }
            let seg = self.segs[k];
            let band = &mut self.bands[i];
            if !band.on {
                wet = [wet[0] + seg[0], wet[1] + seg[1]];
                continue;
            }
            let (work, rest) = split(band.placement, seg);
            let y = band.bend(work);
            for c in 0..2 {
                wet[c] += rest[c] + (work[c] * (1.0 - band.mix) + y[c] * band.mix) * band.level;
            }
        }
        let mut out = [0.0; 2];
        for c in 0..2 {
            self.low[c] += self.lp * (wet[c] - self.low[c]);
            let high = wet[c] - self.low[c];
            let toned = self.low[c] * (1.0 - self.tilt) + high * (1.0 + self.tilt);
            out[c] = (x[c] * (1.0 - self.mix) + toned * self.mix) * self.out;
        }
        out
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for f in buf.as_chunks_mut::<2>().0 {
            let x = *f;
            *f = match self.os.take() {
                Some(mut os) => {
                    for v in os.up(x).iter_mut() {
                        *v = self.frame(*v);
                    }
                    let y = os.down();
                    self.os = Some(os);
                    y
                }
                None => self.frame(x),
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
        let s = Saturation { drive_db: 18.0, tone: 0.7, mix: 0.8, output_db: -3.0, ..Saturation::default() };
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
    fn each_band_saturates_only_its_part() {
        let mut s = Saturation { drive_db: 0.0, ..Saturation::default() };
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
}
