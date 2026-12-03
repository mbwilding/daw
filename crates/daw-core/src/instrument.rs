//! Built-in instruments a track can play its MIDI through.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Instrument {
    Synth(Synth),
    Sampler(Sampler),
}

impl Instrument {
    pub fn name(&self) -> &'static str {
        match self {
            Instrument::Synth(_) => "Synth",
            Instrument::Sampler(_) => "Sampler",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Wave {
    #[default]
    Saw,
    Square,
    Triangle,
    Sine,
}

impl Wave {
    pub const ALL: [Wave; 4] = [Wave::Saw, Wave::Square, Wave::Triangle, Wave::Sine];

    pub fn name(self) -> &'static str {
        match self {
            Wave::Saw => "Saw",
            Wave::Square => "Square",
            Wave::Triangle => "Triangle",
            Wave::Sine => "Sine",
        }
    }
}

/// Attack, decay and release in seconds; sustain as a level from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Envelope {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// Two detuned oscillators through a resonant low-pass filter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Synth {
    pub wave: Wave,
    /// The second oscillator's detune in cents.
    pub detune: f32,
    pub cutoff: f32,
    /// 0 to 1.
    pub resonance: f32,
    /// How far the filter envelope opens the cutoff, in octaves.
    pub filter_env: f32,
    pub amp: Envelope,
    pub filter: Envelope,
    pub gain_db: f32,
}

impl Default for Synth {
    fn default() -> Self {
        Synth {
            wave: Wave::Saw,
            detune: 8.0,
            cutoff: 1200.0,
            resonance: 0.25,
            filter_env: 2.5,
            amp: Envelope { attack: 0.005, decay: 0.3, sustain: 0.7, release: 0.25 },
            filter: Envelope { attack: 0.002, decay: 0.4, sustain: 0.2, release: 0.3 },
            gain_db: -9.0,
        }
    }
}

/// A sample mapped across notes. It plays at its own pitch on `root`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Zone {
    pub path: PathBuf,
    pub root: u8,
    pub low: u8,
    pub high: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Sampler {
    pub zones: Vec<Zone>,
    /// Play each sample to its end, ignoring note offs, as for drums.
    pub one_shot: bool,
    pub attack: f32,
    pub release: f32,
    pub gain_db: f32,
}

impl Default for Sampler {
    fn default() -> Self {
        Sampler { zones: Vec::new(), one_shot: true, attack: 0.001, release: 0.1, gain_db: 0.0 }
    }
}

impl Sampler {
    /// The zone that plays `pitch`: the narrowest that covers it.
    pub fn zone_for(&self, pitch: u8) -> Option<usize> {
        self.zones.iter().enumerate().filter(|(_, z)| (z.low..=z.high).contains(&pitch)).min_by_key(|(_, z)| z.high - z.low).map(|(i, _)| i)
    }

    /// Add a sample, splitting the keyboard so each zone covers the notes nearest its root.
    pub fn add(&mut self, path: PathBuf, root: u8) {
        self.zones.push(Zone { path, root, low: 0, high: 127 });
        self.zones.sort_by_key(|z| z.root);
        let roots: Vec<u8> = self.zones.iter().map(|z| z.root).collect();
        for (i, z) in self.zones.iter_mut().enumerate() {
            z.low = if i == 0 { 0 } else { ((roots[i - 1] as u16 + roots[i] as u16) / 2 + 1) as u8 };
            z.high = if i + 1 == roots.len() { 127 } else { ((roots[i] as u16 + roots[i + 1] as u16) / 2) as u8 };
        }
    }
}

impl Sampler {
    /// Put a one-shot on the next free key from C1 up, as a drum kit is laid out.
    pub fn add_hit(&mut self, path: PathBuf) -> u8 {
        let key = (36..=127).find(|k| !self.zones.iter().any(|z| (z.low..=z.high).contains(k))).unwrap_or(127);
        self.zones.push(Zone { path, root: key, low: key, high: key });
        key
    }

    /// Add a sample the way this sampler is set up: a key each when one-shot, otherwise
    /// split by root, read from a note name in the file name such as `Piano_C#3.wav`.
    pub fn add_sample(&mut self, path: PathBuf) -> u8 {
        if self.one_shot {
            return self.add_hit(path);
        }
        let root = path.file_stem().and_then(|s| parse_note(&s.to_string_lossy())).unwrap_or(60);
        self.add(path, root);
        root
    }
}

/// The last note name in `s`, such as `A#2` or `C-1`.
pub fn parse_note(s: &str) -> Option<u8> {
    const STEPS: [(char, i32); 7] = [('C', 0), ('D', 2), ('E', 4), ('F', 5), ('G', 7), ('A', 9), ('B', 11)];
    let chars: Vec<char> = s.chars().collect();
    (0..chars.len()).rev().find_map(|i| {
        let step = STEPS.iter().find(|(c, _)| *c == chars[i].to_ascii_uppercase())?.1;
        if i > 0 && chars[i - 1].is_ascii_alphabetic() {
            return None;
        }
        let mut j = i + 1;
        let mut pitch = step;
        match chars.get(j) {
            Some('#') => {
                pitch += 1;
                j += 1;
            }
            Some('b') if chars.get(j + 1).is_some_and(|c| c.is_ascii_digit() || *c == '-') => {
                pitch -= 1;
                j += 1;
            }
            _ => {}
        }
        let rest: String = chars[j..].iter().take_while(|c| c.is_ascii_digit() || **c == '-').collect();
        let octave: i32 = rest.parse().ok()?;
        u8::try_from((octave + 1) * 12 + pitch).ok().filter(|p| *p < 128)
    })
}

pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[pitch as usize % 12], pitch as i32 / 12 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_split_the_keyboard_between_their_roots() {
        let mut s = Sampler::default();
        s.add("c.wav".into(), 60);
        s.add("g.wav".into(), 67);
        s.add("c2.wav".into(), 72);
        let spans: Vec<_> = s.zones.iter().map(|z| (z.low, z.high)).collect();
        assert_eq!(spans, vec![(0, 63), (64, 69), (70, 127)]);
        assert_eq!(s.zone_for(66), Some(1));
        assert_eq!(note_name(60), "C4");
        assert_eq!(parse_note("Piano_C#3"), Some(49));
        assert_eq!(parse_note("bass a1 soft"), Some(33));
        assert_eq!(parse_note("Kick"), None);
        let mut kit = Sampler::default();
        assert_eq!((kit.add_sample("k.wav".into()), kit.add_sample("s.wav".into())), (36, 37));
    }
}
