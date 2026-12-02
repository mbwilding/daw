//! Built-in effects: their settings, and a uniform parameter list for editing and automation.

use serde::{Deserialize, Serialize};

/// How a parameter is shown and dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    Db,
    Hz,
    Ms,
    Ratio,
    Percent,
    Beats,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: Unit,
    /// Dragged and automated on a logarithmic scale.
    pub log: bool,
}

const fn p(name: &'static str, min: f32, max: f32, default: f32, unit: Unit, log: bool) -> Param {
    Param { name, min, max, default, unit, log }
}

impl Param {
    /// `value` as 0 to 1 along the parameter's scale.
    pub fn normalise(&self, value: f32) -> f32 {
        let v = value.clamp(self.min, self.max);
        if self.log && self.min > 0.0 { (v / self.min).ln() / (self.max / self.min).ln() } else { (v - self.min) / (self.max - self.min) }
    }

    pub fn denormalise(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if self.log && self.min > 0.0 { self.min * (self.max / self.min).powf(t) } else { self.min + (self.max - self.min) * t }
    }

    pub fn format(&self, value: f32) -> String {
        match self.unit {
            Unit::Db => format!("{value:+.1} dB"),
            Unit::Hz if value >= 1000.0 => format!("{:.2} kHz", value / 1000.0),
            Unit::Hz => format!("{value:.0} Hz"),
            Unit::Ms if value >= 1000.0 => format!("{:.2} s", value / 1000.0),
            Unit::Ms => format!("{value:.1} ms"),
            Unit::Ratio => format!("{value:.1}:1"),
            Unit::Percent => format!("{:.0}%", value * 100.0),
            Unit::Beats => format!("{value:.3} beats"),
            Unit::Plain => format!("{value:.2}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

/// Low cut, low shelf, two bells, high shelf and high cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Eq {
    pub low_cut: f32,
    pub bands: [Band; 4],
    pub high_cut: f32,
}

impl Default for Eq {
    fn default() -> Self {
        Eq {
            low_cut: 20.0,
            bands: [Band { freq: 100.0, gain_db: 0.0, q: 0.7 }, Band { freq: 500.0, gain_db: 0.0, q: 1.0 }, Band { freq: 2500.0, gain_db: 0.0, q: 1.0 }, Band { freq: 8000.0, gain_db: 0.0, q: 0.7 }],
            high_cut: 20_000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Compressor { threshold_db: -18.0, ratio: 4.0, attack_ms: 10.0, release_ms: 120.0, knee_db: 6.0, makeup_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub threshold_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub range_db: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Gate { threshold_db: -45.0, attack_ms: 1.0, hold_ms: 30.0, release_ms: 120.0, range_db: -80.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Delay {
    /// Delay time in beats, so it follows the tempo.
    pub beats: f32,
    pub feedback: f32,
    /// Cutoff of the low pass in the feedback path.
    pub tone: f32,
    pub mix: f32,
    pub ping_pong: f32,
}

impl Default for Delay {
    fn default() -> Self {
        Delay { beats: 0.75, feedback: 0.35, tone: 6000.0, mix: 0.25, ping_pong: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reverb {
    pub size: f32,
    pub damping: f32,
    pub predelay_ms: f32,
    pub width: f32,
    pub mix: f32,
}

impl Default for Reverb {
    fn default() -> Self {
        Reverb { size: 0.7, damping: 0.5, predelay_ms: 12.0, width: 1.0, mix: 0.25 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limiter {
    pub gain_db: f32,
    pub ceiling_db: f32,
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter { gain_db: 0.0, ceiling_db: -0.3, release_ms: 60.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saturation {
    pub drive_db: f32,
    /// Tilt after the drive: below 0.5 darker, above brighter.
    pub tone: f32,
    pub mix: f32,
    pub output_db: f32,
}

impl Default for Saturation {
    fn default() -> Self {
        Saturation { drive_db: 9.0, tone: 0.5, mix: 1.0, output_db: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Builtin {
    Eq(Eq),
    Compressor(Compressor),
    Gate(Gate),
    Delay(Delay),
    Reverb(Reverb),
    Limiter(Limiter),
    Saturation(Saturation),
}

const EQ: [Param; 14] = [
    p("Low cut", 20.0, 1000.0, 20.0, Unit::Hz, true),
    p("Low freq", 20.0, 1000.0, 100.0, Unit::Hz, true),
    p("Low gain", -18.0, 18.0, 0.0, Unit::Db, false),
    p("Low Q", 0.3, 4.0, 0.7, Unit::Plain, true),
    p("Mid 1 freq", 40.0, 8000.0, 500.0, Unit::Hz, true),
    p("Mid 1 gain", -18.0, 18.0, 0.0, Unit::Db, false),
    p("Mid 1 Q", 0.2, 12.0, 1.0, Unit::Plain, true),
    p("Mid 2 freq", 100.0, 16_000.0, 2500.0, Unit::Hz, true),
    p("Mid 2 gain", -18.0, 18.0, 0.0, Unit::Db, false),
    p("Mid 2 Q", 0.2, 12.0, 1.0, Unit::Plain, true),
    p("High freq", 1000.0, 20_000.0, 8000.0, Unit::Hz, true),
    p("High gain", -18.0, 18.0, 0.0, Unit::Db, false),
    p("High Q", 0.3, 4.0, 0.7, Unit::Plain, true),
    p("High cut", 1000.0, 20_000.0, 20_000.0, Unit::Hz, true),
];
const COMPRESSOR: [Param; 6] = [
    p("Threshold", -60.0, 0.0, -18.0, Unit::Db, false),
    p("Ratio", 1.0, 20.0, 4.0, Unit::Ratio, true),
    p("Attack", 0.1, 200.0, 10.0, Unit::Ms, true),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Knee", 0.0, 24.0, 6.0, Unit::Db, false),
    p("Makeup", 0.0, 24.0, 0.0, Unit::Db, false),
];
const GATE: [Param; 5] = [
    p("Threshold", -80.0, 0.0, -45.0, Unit::Db, false),
    p("Attack", 0.05, 50.0, 1.0, Unit::Ms, true),
    p("Hold", 0.0, 500.0, 30.0, Unit::Ms, false),
    p("Release", 5.0, 2000.0, 120.0, Unit::Ms, true),
    p("Range", -80.0, 0.0, -80.0, Unit::Db, false),
];
const DELAY: [Param; 5] = [
    p("Time", 0.0625, 4.0, 0.75, Unit::Beats, true),
    p("Feedback", 0.0, 0.95, 0.35, Unit::Percent, false),
    p("Tone", 500.0, 20_000.0, 6000.0, Unit::Hz, true),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
    p("Ping pong", 0.0, 1.0, 0.0, Unit::Percent, false),
];
const REVERB: [Param; 5] = [
    p("Size", 0.0, 1.0, 0.7, Unit::Percent, false),
    p("Damping", 0.0, 1.0, 0.5, Unit::Percent, false),
    p("Predelay", 0.0, 200.0, 12.0, Unit::Ms, false),
    p("Width", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Mix", 0.0, 1.0, 0.25, Unit::Percent, false),
];
const LIMITER: [Param; 3] = [p("Gain", 0.0, 24.0, 0.0, Unit::Db, false), p("Ceiling", -24.0, 0.0, -0.3, Unit::Db, false), p("Release", 1.0, 1000.0, 60.0, Unit::Ms, true)];
const SATURATION: [Param; 4] = [p("Drive", 0.0, 36.0, 9.0, Unit::Db, false), p("Tone", 0.0, 1.0, 0.5, Unit::Percent, false), p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false), p("Output", -24.0, 12.0, 0.0, Unit::Db, false)];

impl Builtin {
    pub const KINDS: [&'static str; 7] = ["EQ", "Compressor", "Gate", "Delay", "Reverb", "Limiter", "Saturation"];

    /// A built-in by name from [`Builtin::KINDS`], at its defaults.
    pub fn new(kind: &str) -> Option<Builtin> {
        Some(match kind {
            "EQ" => Builtin::Eq(Eq::default()),
            "Compressor" => Builtin::Compressor(Compressor::default()),
            "Gate" => Builtin::Gate(Gate::default()),
            "Delay" => Builtin::Delay(Delay::default()),
            "Reverb" => Builtin::Reverb(Reverb::default()),
            "Limiter" => Builtin::Limiter(Limiter::default()),
            "Saturation" => Builtin::Saturation(Saturation::default()),
            _ => return None,
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Builtin::Eq(_) => "EQ",
            Builtin::Compressor(_) => "Compressor",
            Builtin::Gate(_) => "Gate",
            Builtin::Delay(_) => "Delay",
            Builtin::Reverb(_) => "Reverb",
            Builtin::Limiter(_) => "Limiter",
            Builtin::Saturation(_) => "Saturation",
        }
    }

    pub fn params(&self) -> &'static [Param] {
        match self {
            Builtin::Eq(_) => &EQ,
            Builtin::Compressor(_) => &COMPRESSOR,
            Builtin::Gate(_) => &GATE,
            Builtin::Delay(_) => &DELAY,
            Builtin::Reverb(_) => &REVERB,
            Builtin::Limiter(_) => &LIMITER,
            Builtin::Saturation(_) => &SATURATION,
        }
    }

    fn fields(&mut self) -> Vec<&mut f32> {
        match self {
            Builtin::Eq(e) => {
                let [a, b, c, d] = &mut e.bands;
                vec![&mut e.low_cut, &mut a.freq, &mut a.gain_db, &mut a.q, &mut b.freq, &mut b.gain_db, &mut b.q, &mut c.freq, &mut c.gain_db, &mut c.q, &mut d.freq, &mut d.gain_db, &mut d.q, &mut e.high_cut]
            }
            Builtin::Compressor(c) => vec![&mut c.threshold_db, &mut c.ratio, &mut c.attack_ms, &mut c.release_ms, &mut c.knee_db, &mut c.makeup_db],
            Builtin::Gate(g) => vec![&mut g.threshold_db, &mut g.attack_ms, &mut g.hold_ms, &mut g.release_ms, &mut g.range_db],
            Builtin::Delay(d) => vec![&mut d.beats, &mut d.feedback, &mut d.tone, &mut d.mix, &mut d.ping_pong],
            Builtin::Reverb(r) => vec![&mut r.size, &mut r.damping, &mut r.predelay_ms, &mut r.width, &mut r.mix],
            Builtin::Limiter(l) => vec![&mut l.gain_db, &mut l.ceiling_db, &mut l.release_ms],
            Builtin::Saturation(s) => vec![&mut s.drive_db, &mut s.tone, &mut s.mix, &mut s.output_db],
        }
    }

    pub fn get(&self, index: usize) -> Option<f32> {
        self.clone().fields().get(index).map(|v| **v)
    }

    /// Set parameter `index`, clamped to its range.
    pub fn set(&mut self, index: usize, value: f32) {
        let Some(param) = self.params().get(index).copied() else { return };
        if let Some(v) = self.fields().into_iter().nth(index) {
            *v = value.clamp(param.min, param.max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_lists_a_param_per_field_starting_at_its_default() {
        for kind in Builtin::KINDS {
            let mut b = Builtin::new(kind).unwrap();
            assert_eq!(b.kind(), kind);
            let params = b.params();
            assert_eq!(b.fields().len(), params.len(), "{kind}");
            for (i, p) in params.iter().enumerate() {
                assert_eq!(b.get(i), Some(p.default), "{kind} {}", p.name);
                assert!((p.denormalise(p.normalise(p.default)) - p.default).abs() < p.default.abs() * 1e-4 + 1e-4);
            }
        }
        let mut c = Builtin::new("Compressor").unwrap();
        c.set(1, 100.0);
        assert_eq!(c.get(1), Some(20.0));
    }
}
