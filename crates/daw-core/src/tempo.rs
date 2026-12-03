use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tempo {
    pub bpm: f64,
    pub num: u32,
    pub den: u32,
}

impl Default for Tempo {
    fn default() -> Self {
        Self { bpm: 120.0, num: 4, den: 4 }
    }
}

pub const MIN_BPM: f64 = 20.0;
pub const MAX_BPM: f64 = 400.0;

impl Tempo {
    pub fn beat_secs(&self) -> f64 {
        60.0 / self.bpm * 4.0 / self.den as f64
    }

    pub fn bar_secs(&self) -> f64 {
        self.beat_secs() * self.num as f64
    }

    pub fn to_bars(&self, secs: f64) -> f64 {
        secs / self.bar_secs()
    }

    pub fn bar_start(&self, bar: f64) -> f64 {
        bar * self.bar_secs()
    }

    pub fn bbt(&self, secs: f64) -> String {
        let beats = (secs.max(0.0) / self.beat_secs()).max(0.0);
        let bar = (beats / self.num as f64).floor();
        let beat = (beats - bar * self.num as f64).floor();
        let ticks = ((beats.fract()) * 1000.0).floor().min(999.0);
        format!("{}.{}.{:03}", bar as u64 + 1, beat as u64 + 1, ticks as u64)
    }

    pub fn snap(&self, secs: f64, division: u32) -> f64 {
        let step = 240.0 / self.bpm / division.max(1) as f64;
        (secs / step).round() * step
    }
}

pub fn clock(secs: f64) -> String {
    let secs = secs.max(0.0);
    let m = (secs / 60.0).floor();
    let s = secs - m * 60.0;
    format!("{:02}:{:06.3}", m as u64, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bbt_formats_bars_beats_ticks() {
        let t = Tempo { bpm: 120.0, num: 4, den: 4 };
        assert_eq!(t.bbt(0.0), "1.1.000");
        assert_eq!(t.bbt(0.5), "1.2.000");
        assert_eq!(t.bbt(2.25), "2.1.500");
    }

    #[test]
    fn clock_formats_minutes_seconds() {
        assert_eq!(clock(0.0), "00:00.000");
        assert_eq!(clock(83.25), "01:23.250");
    }

    #[test]
    fn eighth_note_denominator_shortens_beats() {
        let t = Tempo { bpm: 120.0, num: 6, den: 8 };
        assert!((t.beat_secs() - 0.25).abs() < 1e-9);
        assert!((t.bar_secs() - 1.5).abs() < 1e-9);
    }
}
