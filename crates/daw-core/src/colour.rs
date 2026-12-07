//! Custom colours for tracks, items, takes, markers and regions: picking random ones as REAPER's
//! "Set to one random color" does, gradients, and the hue, saturation and value a picker shows.

use crate::project::Rgb;
use serde::{Deserialize, Serialize};

/// What a new track's colour is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NewTrackColour {
    /// None of its own, drawn in the theme's track colour, as REAPER.
    #[default]
    Default,
    /// A random colour each.
    Random,
    /// The palette's colours in turn.
    Palette,
}

impl NewTrackColour {
    pub const ALL: [NewTrackColour; 3] = [NewTrackColour::Default, NewTrackColour::Random, NewTrackColour::Palette];

    pub fn label(self) -> &'static str {
        match self {
            NewTrackColour::Default => "Default colour",
            NewTrackColour::Random => "A random colour each",
            NewTrackColour::Palette => "Palette colours in turn",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            NewTrackColour::Default => "default",
            NewTrackColour::Random => "random",
            NewTrackColour::Palette => "palette",
        }
    }
}

/// `h` in turns (0 to 1), `s` and `v` from 0 to 1, as #RRGGBB.
pub fn from_hsv(h: f32, s: f32, v: f32) -> Rgb {
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let h = h.rem_euclid(1.0) * 6.0;
    let k = |n: f32| {
        let k = (n + h) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let byte = |x: f32| (x * 255.0).round() as u32;
    Rgb(byte(k(5.0)) << 16 | byte(k(3.0)) << 8 | byte(k(1.0)))
}

/// A colour's hue in turns, saturation and value.
pub fn to_hsv(c: Rgb) -> [f32; 3] {
    let [r, g, b] = [c.0 >> 16 & 255, c.0 >> 8 & 255, c.0 & 255].map(|x| x as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, if max == 0.0 { 0.0 } else { d / max }, max]
}

/// The colour `t` of the way from `a` to `b`, mixed in RGB.
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let ch = |c: Rgb, k: u32| (c.0 >> k & 255) as f32;
    let at = |k: u32| (ch(a, k) + (ch(b, k) - ch(a, k)) * t.clamp(0.0, 1.0)).round() as u32;
    Rgb(at(16) << 16 | at(8) << 8 | at(0))
}

/// `n` colours stepping evenly from `a` to `b`, as SWS's colour gradient.
pub fn gradient(a: Rgb, b: Rgb, n: usize) -> impl Iterator<Item = Rgb> {
    (0..n).map(move |k| if n < 2 { a } else { mix(a, b, k as f32 / (n - 1) as f32) })
}

/// A random colour bright enough to read on both themes, from `seed`, which moves on.
pub fn random(seed: &mut u64) -> Rgb {
    let mut next = || {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 40) as f32 / (1u64 << 24) as f32
    };
    let (h, s, v) = (next(), next(), next());
    from_hsv(h, 0.45 + 0.4 * s, 0.78 + 0.22 * v)
}

/// A seed for [`random`] that differs from run to run.
pub fn seed() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    (t ^ 0x9E37_79B9_7F4A_7C15).max(1)
}

/// `text` as a colour: `#RRGGBB`, `RRGGBB` or the short `#RGB`.
pub fn parse_hex(text: &str) -> Option<Rgb> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok().map(Rgb),
        3 => u32::from_str_radix(hex, 16).ok().map(|v| Rgb(((v >> 8 & 15) * 0x11_0000) | ((v >> 4 & 15) * 0x1100) | ((v & 15) * 0x11))),
        _ => None,
    }
}

/// `c` as `#RRGGBB`.
pub fn hex(c: Rgb) -> String {
    format!("#{:06X}", c.0 & 0xFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_goes_there_and_back() {
        for c in [0xFF0000, 0x00FF00, 0x0000FF, 0xFF8A4C, 0x2FD6B4, 0x808080, 0x000000, 0xFFFFFF, 0x5B8CFF] {
            let [h, s, v] = to_hsv(Rgb(c));
            assert_eq!(from_hsv(h, s, v), Rgb(c), "{c:06X}");
        }
        assert_eq!(from_hsv(1.0 / 3.0, 1.0, 1.0), Rgb(0x00FF00));
        assert_eq!(from_hsv(1.25, 1.0, 1.0), from_hsv(0.25, 1.0, 1.0), "hue wraps");
    }

    #[test]
    fn hex_reads_both_lengths() {
        assert_eq!(parse_hex("#3dd8ff"), Some(Rgb(0x3DD8FF)));
        assert_eq!(parse_hex(" FF8A4C "), Some(Rgb(0xFF8A4C)));
        assert_eq!(parse_hex("#f80"), Some(Rgb(0xFF8800)));
        assert_eq!(parse_hex("#ff8"), Some(Rgb(0xFFFF88)));
        assert_eq!([parse_hex("#12345"), parse_hex("zzzzzz"), parse_hex("+12345")], [None, None, None]);
        assert_eq!(hex(Rgb(0x0AA5D4)), "#0AA5D4");
    }

    #[test]
    fn random_colours_differ_and_stay_readable() {
        let mut seed = 12345;
        let picks: Vec<Rgb> = (0..32).map(|_| random(&mut seed)).collect();
        assert!(picks.windows(2).all(|w| w[0] != w[1]));
        for c in picks {
            let [_, s, v] = to_hsv(c);
            assert!((0.44..=0.86).contains(&s) && v >= 0.77, "{c:?}: {s} {v}");
        }
    }

    #[test]
    fn a_gradient_runs_end_to_end() {
        let g: Vec<Rgb> = gradient(Rgb(0x000000), Rgb(0xFF0000), 3).collect();
        assert_eq!(g, [Rgb(0), Rgb(0x800000), Rgb(0xFF0000)]);
        assert_eq!(gradient(Rgb(1), Rgb(2), 1).collect::<Vec<_>>(), [Rgb(1)]);
    }
}
