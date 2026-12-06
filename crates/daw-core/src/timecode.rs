//! The project's frame rate and timecode, as REAPER's: a whole number of frames a second, or
//! that number slowed by 1000/1001 counted with drop frames or without.

use serde::{Deserialize, Serialize};

/// The video frame rate timecode and frame counts use, as REAPER's project frame rate
/// (`TIMEMODE`'s fourth and fifth fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FrameRate {
    /// Frames counted in each second of timecode: 24, 25, 30 and so on.
    pub base: u16,
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub pulldown: Pulldown,
}

/// How a rate is slowed from its whole number of frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pulldown {
    /// The whole number of frames a second.
    #[default]
    None,
    /// Slowed by 1000/1001, with frames 0 and 1 skipped at each minute but every tenth so the
    /// timecode keeps to the clock: 29.97DF.
    Drop,
    /// Slowed by 1000/1001 and counted without dropping, so the timecode falls behind the
    /// clock: 29.97ND, 23.976.
    NonDrop,
}

impl Default for FrameRate {
    fn default() -> Self {
        FrameRate { base: 30, pulldown: Pulldown::None }
    }
}

/// The rates REAPER's project settings offer, in its order.
pub const RATES: [FrameRate; 10] = [
    FrameRate { base: 24, pulldown: Pulldown::NonDrop },
    FrameRate { base: 24, pulldown: Pulldown::None },
    FrameRate { base: 25, pulldown: Pulldown::None },
    FrameRate { base: 30, pulldown: Pulldown::Drop },
    FrameRate { base: 30, pulldown: Pulldown::NonDrop },
    FrameRate { base: 30, pulldown: Pulldown::None },
    FrameRate { base: 48, pulldown: Pulldown::None },
    FrameRate { base: 50, pulldown: Pulldown::None },
    FrameRate { base: 60, pulldown: Pulldown::None },
    FrameRate { base: 75, pulldown: Pulldown::None },
];

/// Frame numbers skipped at each minute in drop frame timecode, which REAPER keeps at two
/// whatever the rate, though it skips them as often as the rate's drift calls for.
const DROPPED: u64 = 2;

impl FrameRate {
    /// The most frames a second a project can have.
    pub const MAX: u16 = 1000;

    /// From `TIMEMODE`'s frame base and drop flag: 1 for drop frame, 2 for non drop at
    /// 1000/1001.
    pub fn from_rpp(base: i64, drop: i64) -> Self {
        let base = if base > 0 { base.min(Self::MAX as i64) as u16 } else { 30 };
        let pulldown = match drop {
            1 => Pulldown::Drop,
            2 => Pulldown::NonDrop,
            _ => Pulldown::None,
        };
        FrameRate { base, pulldown }
    }

    /// Frames a second.
    pub fn fps(self) -> f64 {
        let base = self.base.max(1) as f64;
        if self.pulldown == Pulldown::None { base } else { base * 1000.0 / 1001.0 }
    }

    /// As REAPER names it: 30, 29.97DF, 29.97ND, 23.976.
    pub fn label(self) -> String {
        let fps = self.fps();
        let short = |digits: usize| {
            let s = format!("{fps:.digits$}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        match self.pulldown {
            Pulldown::None => self.base.to_string(),
            Pulldown::Drop => format!("{}DF", short(2)),
            Pulldown::NonDrop if self.base == 30 || self.base == 60 => format!("{}ND", short(2)),
            Pulldown::NonDrop => short(3),
        }
    }

    /// A short key for menus and MCP: `30`, `29.97df`, `29.97nd`, `23.976`.
    pub fn key(self) -> String {
        self.label().to_ascii_lowercase()
    }

    /// The rate a [`FrameRate::key`] or label names.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        if let Some(r) = RATES.into_iter().find(|r| r.key() == s) {
            return Some(r);
        }
        let (num, pulldown) = match s.strip_suffix("df") {
            Some(n) => (n, Some(Pulldown::Drop)),
            None => match s.strip_suffix("nd") {
                Some(n) => (n, Some(Pulldown::NonDrop)),
                None => (s.as_str(), None),
            },
        };
        let fps: f64 = num.trim().parse().ok().filter(|f: &f64| f.is_finite() && *f > 0.0)?;
        let base = fps.round();
        let slowed = (base - fps).abs() > 1e-3;
        if !(1.0..=Self::MAX as f64).contains(&base) && !slowed {
            return None;
        }
        let base = if slowed { (fps * 1001.0 / 1000.0).round() } else { base };
        let pulldown = pulldown.unwrap_or(if slowed { Pulldown::NonDrop } else { Pulldown::None });
        Some(FrameRate { base: base.clamp(1.0, Self::MAX as f64) as u16, pulldown })
    }

    /// The frame `secs` falls in, counted from zero, as REAPER's absolute frames.
    pub fn frames(self, secs: f64) -> i64 {
        (secs * self.fps() + 1e-6).floor() as i64
    }

    /// Hours, minutes, seconds and frames at `secs`, drop frames skipped where they apply.
    pub fn hmsf(self, secs: f64) -> (u64, u64, u64, u64) {
        let base = self.base.max(1) as u64;
        let mut f = self.frames(secs.max(0.0)).max(0) as u64;
        if self.pulldown == Pulldown::Drop && base > DROPPED {
            let drift = DROPPED as f64 * base as f64 / 30.0;
            let (minute, tens) = (60.0 * base as f64 - drift, 600.0 * base as f64 - 9.0 * drift);
            let at = f as f64;
            let d = (at / tens + 1e-9).floor();
            let m = at - d * tens;
            let late = if m > drift { ((m - drift) / minute + 1e-9).floor() } else { 0.0 };
            f += DROPPED * (9.0 * d + late) as u64;
        }
        (f / (base * 3600), f / (base * 60) % 60, f / base % 60, f % base)
    }

    /// Timecode at `secs` with `sep` between its parts, as REAPER writes it: hours to two
    /// digits, or as many as they take in drop frame.
    pub fn timecode(self, secs: f64, sep: char) -> String {
        let (h, m, s, f) = self.hmsf(secs);
        if self.pulldown == Pulldown::Drop { format!("{h}{sep}{m:02}{sep}{s:02}{sep}{f:02}") } else { format!("{h:02}{sep}{m:02}{sep}{s:02}{sep}{f:02}") }
    }
}

/// How a time is shown, as REAPER's time units past measures and beats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeUnit {
    #[default]
    MinSec,
    Seconds,
    Samples,
    /// Hours, minutes, seconds and frames at the project frame rate.
    Hmsf,
    /// Frames from the start at the project frame rate.
    Frames,
}

impl TimeUnit {
    pub const ALL: [TimeUnit; 5] = [Self::MinSec, Self::Seconds, Self::Samples, Self::Hmsf, Self::Frames];

    pub fn key(self) -> &'static str {
        match self {
            Self::MinSec => "minsec",
            Self::Seconds => "seconds",
            Self::Samples => "samples",
            Self::Hmsf => "hmsf",
            Self::Frames => "frames",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.key() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MinSec => "Minutes:Seconds",
            Self::Seconds => "Seconds",
            Self::Samples => "Samples",
            Self::Hmsf => "Hours:Minutes:Seconds:Frames",
            Self::Frames => "Absolute frames",
        }
    }

    /// `secs` in this unit, frames at `rate` and samples at `sample_rate`.
    pub fn format(self, secs: f64, rate: FrameRate, sample_rate: u32) -> String {
        let secs = secs.max(0.0);
        match self {
            Self::MinSec => crate::tempo::clock(secs),
            Self::Seconds => format!("{secs:.3}"),
            Self::Samples => ((secs * sample_rate as f64).round() as i64).to_string(),
            Self::Hmsf => rate.timecode(secs, ':'),
            Self::Frames => rate.frames(secs).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(base: u16, pulldown: Pulldown) -> FrameRate {
        FrameRate { base, pulldown }
    }

    #[test]
    fn timecode_and_frames_match_what_reaper_shows() {
        let cases = [
            (rate(30, Pulldown::None), ["01:01:01:15", "00:10:00:00", "00:01:00:00", "00:00:59:29"], 30),
            (rate(30, Pulldown::Drop), ["1:01:01:15", "0:10:00:00", "0:00:59:28", "0:00:59:27"], 29),
            (rate(30, Pulldown::NonDrop), ["01:00:57:25", "00:09:59:12", "00:00:59:28", "00:00:59:27"], 29),
            (rate(24, Pulldown::Drop), ["1:01:02:10", "0:10:00:03", "0:00:59:22", "0:00:59:22"], 23),
            (rate(24, Pulldown::NonDrop), ["01:00:57:20", "00:09:59:09", "00:00:59:22", "00:00:59:22"], 23),
            (rate(48, Pulldown::NonDrop), ["01:00:57:40", "00:09:59:19", "00:00:59:45", "00:00:59:44"], 47),
            (rate(60, Pulldown::Drop), ["1:00:59:40", "0:09:59:42", "0:00:59:56", "0:00:59:55"], 59),
            (rate(75, Pulldown::None), ["01:01:01:37", "00:10:00:00", "00:01:00:00", "00:00:59:74"], 75),
            (rate(120, Pulldown::None), ["01:01:01:60", "00:10:00:00", "00:01:00:00", "00:00:59:118"], 120),
        ];
        for (r, want, second) in cases {
            let got = [3661.5, 600.0, 60.0, 59.99].map(|t| r.timecode(t, ':'));
            assert_eq!(got, want, "{}", r.label());
            assert_eq!(r.frames(1.0), second, "{}", r.label());
        }
        let r = rate(30, Pulldown::None);
        assert_eq!((r.frames(0.99), r.frames(2.3), r.frames(1.31)), (29, 69, 39), "floored, as REAPER counts them");
    }

    #[test]
    fn names_follow_reapers_list_and_parse_back() {
        let names: Vec<String> = RATES.iter().map(|r| r.label()).collect();
        assert_eq!(names, ["23.976", "24", "25", "29.97DF", "29.97ND", "30", "48", "50", "60", "75"]);
        for r in RATES {
            assert_eq!(FrameRate::parse(&r.key()), Some(r));
        }
        assert_eq!(FrameRate::parse("59.94DF"), Some(rate(60, Pulldown::Drop)));
        assert_eq!(FrameRate::parse("47.952"), Some(rate(48, Pulldown::NonDrop)));
        assert_eq!(FrameRate::parse("120"), Some(rate(120, Pulldown::None)));
        assert_eq!(FrameRate::parse("fast"), None);
        let df = rate(30, Pulldown::Drop);
        assert_eq!(TimeUnit::ALL.map(|u| u.format(61.5, df, 48_000)), ["01:01.500", "61.500", "2952000", "0:01:01:15", "1843"]);
        assert_eq!((FrameRate::from_rpp(24, 2), FrameRate::from_rpp(30, 1), FrameRate::from_rpp(0, 0)), (rate(24, Pulldown::NonDrop), rate(30, Pulldown::Drop), FrameRate::default()));
    }
}
