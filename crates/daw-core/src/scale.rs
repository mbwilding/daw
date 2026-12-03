//! Keys and scales, for highlighting, snapping and building chords in the piano roll.

use serde::{Deserialize, Serialize};

/// A scale, as semitones above its root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Major,
    Minor,
    HarmonicMinor,
    MelodicMinor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    MajorBlues,
    Egyptian,
    HarmonicMajor,
    PhrygianDominant,
    LydianDominant,
    Altered,
    DoubleHarmonic,
    HungarianMinor,
    HungarianMajor,
    NeapolitanMinor,
    NeapolitanMajor,
    Persian,
    Enigmatic,
    BebopDominant,
    BebopMajor,
    WholeTone,
    DiminishedWholeHalf,
    DiminishedHalfWhole,
    Augmented,
    Prometheus,
    Hirajoshi,
    InSen,
    Iwato,
    Kumoi,
    Pelog,
}

impl Scale {
    pub const ALL: [Scale; 37] = [Scale::Major, Scale::Minor, Scale::HarmonicMinor, Scale::MelodicMinor, Scale::Dorian, Scale::Phrygian, Scale::Lydian, Scale::Mixolydian, Scale::Locrian, Scale::MajorPentatonic, Scale::MinorPentatonic, Scale::Blues, Scale::MajorBlues, Scale::Egyptian, Scale::HarmonicMajor, Scale::PhrygianDominant, Scale::LydianDominant, Scale::Altered, Scale::DoubleHarmonic, Scale::HungarianMinor, Scale::HungarianMajor, Scale::NeapolitanMinor, Scale::NeapolitanMajor, Scale::Persian, Scale::Enigmatic, Scale::BebopDominant, Scale::BebopMajor, Scale::WholeTone, Scale::DiminishedWholeHalf, Scale::DiminishedHalfWhole, Scale::Augmented, Scale::Prometheus, Scale::Hirajoshi, Scale::InSen, Scale::Iwato, Scale::Kumoi, Scale::Pelog];
    /// The scales by family, the everyday ones first under "common".
    pub const GROUPS: &[(&str, &[Scale])] = &[
        ("common", &[Scale::Major, Scale::Minor, Scale::HarmonicMinor, Scale::MelodicMinor]),
        ("Modes", &[Scale::Dorian, Scale::Phrygian, Scale::Lydian, Scale::Mixolydian, Scale::Locrian]),
        ("Pentatonic and blues", &[Scale::MajorPentatonic, Scale::MinorPentatonic, Scale::Blues, Scale::MajorBlues, Scale::Egyptian]),
        ("Harmonic and melodic", &[Scale::HarmonicMajor, Scale::PhrygianDominant, Scale::LydianDominant, Scale::Altered, Scale::DoubleHarmonic, Scale::HungarianMinor, Scale::HungarianMajor, Scale::NeapolitanMinor, Scale::NeapolitanMajor, Scale::Persian, Scale::Enigmatic]),
        ("Jazz and symmetric", &[Scale::BebopDominant, Scale::BebopMajor, Scale::WholeTone, Scale::DiminishedWholeHalf, Scale::DiminishedHalfWhole, Scale::Augmented, Scale::Prometheus]),
        ("Japanese and Indonesian", &[Scale::Hirajoshi, Scale::InSen, Scale::Iwato, Scale::Kumoi, Scale::Pelog]),
    ];

    pub fn steps(self) -> &'static [u8] {
        match self {
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::MelodicMinor => &[0, 2, 3, 5, 7, 9, 11],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::Locrian => &[0, 1, 3, 5, 6, 8, 10],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
            Scale::MajorBlues => &[0, 2, 3, 4, 7, 9],
            Scale::Egyptian => &[0, 2, 5, 7, 10],
            Scale::HarmonicMajor => &[0, 2, 4, 5, 7, 8, 11],
            Scale::PhrygianDominant => &[0, 1, 4, 5, 7, 8, 10],
            Scale::LydianDominant => &[0, 2, 4, 6, 7, 9, 10],
            Scale::Altered => &[0, 1, 3, 4, 6, 8, 10],
            Scale::DoubleHarmonic => &[0, 1, 4, 5, 7, 8, 11],
            Scale::HungarianMinor => &[0, 2, 3, 6, 7, 8, 11],
            Scale::HungarianMajor => &[0, 3, 4, 6, 7, 9, 10],
            Scale::NeapolitanMinor => &[0, 1, 3, 5, 7, 8, 11],
            Scale::NeapolitanMajor => &[0, 1, 3, 5, 7, 9, 11],
            Scale::Persian => &[0, 1, 4, 5, 6, 8, 11],
            Scale::Enigmatic => &[0, 1, 4, 6, 8, 10, 11],
            Scale::BebopDominant => &[0, 2, 4, 5, 7, 9, 10, 11],
            Scale::BebopMajor => &[0, 2, 4, 5, 7, 8, 9, 11],
            Scale::WholeTone => &[0, 2, 4, 6, 8, 10],
            Scale::DiminishedWholeHalf => &[0, 2, 3, 5, 6, 8, 9, 11],
            Scale::DiminishedHalfWhole => &[0, 1, 3, 4, 6, 7, 9, 10],
            Scale::Augmented => &[0, 3, 4, 7, 8, 11],
            Scale::Prometheus => &[0, 2, 4, 6, 9, 10],
            Scale::Hirajoshi => &[0, 2, 3, 7, 8],
            Scale::InSen => &[0, 1, 5, 7, 10],
            Scale::Iwato => &[0, 1, 5, 6, 10],
            Scale::Kumoi => &[0, 2, 3, 7, 9],
            Scale::Pelog => &[0, 1, 3, 7, 8],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scale::Major => "Major",
            Scale::Minor => "Minor",
            Scale::HarmonicMinor => "Harmonic minor",
            Scale::MelodicMinor => "Melodic minor",
            Scale::Dorian => "Dorian",
            Scale::Phrygian => "Phrygian",
            Scale::Lydian => "Lydian",
            Scale::Mixolydian => "Mixolydian",
            Scale::Locrian => "Locrian",
            Scale::MajorPentatonic => "Major pentatonic",
            Scale::MinorPentatonic => "Minor pentatonic",
            Scale::Blues => "Blues",
            Scale::MajorBlues => "Major blues",
            Scale::Egyptian => "Egyptian",
            Scale::HarmonicMajor => "Harmonic major",
            Scale::PhrygianDominant => "Phrygian dominant",
            Scale::LydianDominant => "Lydian dominant",
            Scale::Altered => "Altered",
            Scale::DoubleHarmonic => "Double harmonic",
            Scale::HungarianMinor => "Hungarian minor",
            Scale::HungarianMajor => "Hungarian major",
            Scale::NeapolitanMinor => "Neapolitan minor",
            Scale::NeapolitanMajor => "Neapolitan major",
            Scale::Persian => "Persian",
            Scale::Enigmatic => "Enigmatic",
            Scale::BebopDominant => "Bebop dominant",
            Scale::BebopMajor => "Bebop major",
            Scale::WholeTone => "Whole tone",
            Scale::DiminishedWholeHalf => "Diminished (whole, half)",
            Scale::DiminishedHalfWhole => "Diminished (half, whole)",
            Scale::Augmented => "Augmented",
            Scale::Prometheus => "Prometheus",
            Scale::Hirajoshi => "Hirajoshi",
            Scale::InSen => "In sen",
            Scale::Iwato => "Iwato",
            Scale::Kumoi => "Kumoi",
            Scale::Pelog => "Pelog",
        }
    }
}

pub const PITCH_CLASSES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// A scale on a root, 0 for C up to 11 for B.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Key {
    pub root: u8,
    pub scale: Scale,
}

impl Key {
    pub fn contains(&self, pitch: u8) -> bool {
        self.scale.steps().contains(&((pitch + 12 - self.root % 12) % 12))
    }

    pub fn name(&self) -> String {
        format!("{} {}", PITCH_CLASSES[(self.root % 12) as usize], self.scale.name())
    }

    /// The nearest pitch in the key, rounding down on a tie.
    pub fn nearest(&self, pitch: u8) -> u8 {
        (0..=6i32).flat_map(|d| [-d, d]).map(|d| pitch as i32 + d).find(|&p| (0..=127).contains(&p) && self.contains(p as u8)).unwrap_or(pitch as i32) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scale_starts_on_its_root_and_climbs_inside_an_octave() {
        for s in Scale::ALL {
            let st = s.steps();
            assert_eq!(st[0], 0, "{}", s.name());
            assert!(st.windows(2).all(|w| w[0] < w[1]) && *st.last().unwrap() < 12, "{}", s.name());
        }
        let grouped: usize = Scale::GROUPS.iter().map(|(_, g)| g.len()).sum();
        assert_eq!(grouped, Scale::ALL.len(), "every scale is in one group");
        assert_eq!(&Scale::ALL[..2], &[Scale::Major, Scale::Minor]);
    }

    #[test]
    fn snapping_finds_the_nearest_note_in_the_key() {
        let a = Key { root: 9, scale: Scale::HarmonicMinor };
        assert!(a.contains(68), "G# is in A harmonic minor");
        assert_eq!(a.nearest(67), 68, "G goes up to G#, as F# isn't in it either");
        assert_eq!(a.nearest(70), 69, "A# rounds down to A on a tie");
    }
}
