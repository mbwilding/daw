//! Spectral waveforms: low, mid and high band envelopes drawn as layered fills.

use crate::session::{Kind, bass_notes};
use crate::theme::white;
use rune_ui::{Color, Shape};

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        let mut s = self.0;
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        self.0 = s;
        s as f32 / u32::MAX as f32
    }
}

fn envelope(a: &[f32]) -> Vec<[f32; 2]> {
    let mut pts: Vec<[f32; 2]> = a.iter().enumerate().map(|(i, v)| [i as f32, 20.0 - v.clamp(0.02, 1.0) * 18.0]).collect();
    pts.extend(a.iter().enumerate().rev().map(|(i, v)| [i as f32, 20.0 + v.clamp(0.02, 1.0) * 18.0]));
    pts
}

pub fn audio(kind: Kind, bars: f32, seed: u32, color: Color) -> Shape {
    let n = (bars * 24.0).round() as usize;
    let mut r = Rng(seed.wrapping_mul(2_654_435_761).max(1));
    let (mut lo, mut mi, mut hi) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
    let sf = seed as f32;
    for i in 0..=n {
        let beat = i as f32 / n as f32 * bars * 4.0;
        let fb = beat.fract();
        let x = r.next();
        let (l, m, h) = match kind {
            Kind::Kick => {
                let e = (-fb * 8.0).exp();
                (0.95 * e, 0.4 * e, 0.1 * e + 0.015 * x)
            }
            Kind::Snare => {
                let e = if (beat.floor() as i32) % 2 == 1 { (-fb * 5.0).exp() } else { 0.0 };
                (0.3 * e, 0.8 * e * (0.8 + 0.2 * x), 0.55 * e * (0.6 + 0.4 * x))
            }
            Kind::Hats => {
                let e = (-((beat * 2.0).fract()) * 9.0).exp();
                (0.02, 0.14 * e, (0.3 + 0.3 * x) * e + 0.04 * x)
            }
            Kind::Pad => {
                let att = (beat / 3.0).min(1.0);
                let s = 0.55 + 0.15 * (beat * 0.6 + sf).sin() + 0.07 * (beat * 2.1).sin();
                (0.4 * s * att, 0.62 * s * att, 0.2 * s * att * (0.8 + 0.2 * x))
            }
            Kind::Vox => {
                let g = ((beat * 0.85 + sf).sin() * 1.5 - 0.15).clamp(0.0, 1.0) * (0.55 + 0.45 * x);
                (0.18 * g, 0.78 * g, 0.38 * g * (0.5 + 0.5 * r.next()))
            }
            Kind::Riser => {
                let p = (i as f32 / n as f32).powf(1.7);
                (0.08 + 0.15 * p, 0.55 * p * (0.85 + 0.15 * x), 0.92 * p * (0.7 + 0.3 * x))
            }
            _ => (0.0, 0.0, 0.0),
        };
        lo.push(l);
        mi.push(m);
        hi.push(h);
    }
    Shape::new()
        .fill(envelope(&lo), color.alpha(0.9))
        .fill(envelope(&mi), color.mix(white(1.0), 0.45).alpha(0.75))
        .fill(envelope(&hi), Color { r: 0.92, g: 0.97, b: 1.0, a: 0.62 })
        .view_box(n as f32, 40.0)
}

pub fn midi(start_bar: u32, bars: u32, color: Color) -> Shape {
    let beats = bars as f32 * 4.0;
    bass_notes(start_bar, bars).iter().fold(Shape::new(), |s, n| {
        let y = (1.0 - (n.pitch as f32 - 22.0) / 22.0) * 78.0 + 4.0;
        let (x0, x1) = (n.beat, n.beat + n.len);
        let c = if n.octave_up { color.mix(white(1.0), 0.35) } else { color };
        s.fill(vec![[x0, y], [x1, y], [x1, y + 7.0], [x0, y + 7.0]], c)
    })
    .view_box(beats, 100.0)
}

pub fn one_shot(decay: f32, n: usize, color: Color) -> Shape {
    let a: Vec<f32> = (0..=n)
        .map(|i| {
            let x = i as f32 / n as f32;
            (-x * decay).exp() * (0.75 + 0.25 * (x * 60.0).sin().abs())
        })
        .collect();
    Shape::new().fill(envelope(&a), color).view_box(n as f32, 40.0)
}
