//! Track channel counts and the channel pairs routes take from and land on, as Reaper's
//! `I_NCHAN`, `I_SRCCHAN` and `I_DSTCHAN`. Pairs count from 0: pair 0 is channels 1 and 2.

use serde::{Deserialize, Serialize};

/// The most channels a track carries.
pub const MAX_CHANNELS: u8 = 16;

/// The most channel pairs a track carries.
pub const MAX_PAIRS: u8 = MAX_CHANNELS / 2;

/// The channels a track carries by default.
pub const STEREO: u8 = 2;

/// Which pair of the sending track a route takes and which pair of where it goes it lands on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Chans {
    /// The sending track's pair: 0 is channels 1 and 2.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub from: u8,
    /// The receiving track's pair.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_default")]
    pub to: u8,
}

impl Chans {
    /// Both pairs within what a track can carry.
    pub fn clamped(self) -> Chans {
        Chans { from: self.from.min(MAX_PAIRS - 1), to: self.to.min(MAX_PAIRS - 1) }
    }

    /// Its pairs in words for a cable's pill, or none for the usual 1/2 into 1/2.
    pub fn tag(self) -> Option<String> {
        match (self.from, self.to) {
            (0, 0) => None,
            (0, to) => Some(pair_label(to)),
            (from, to) => Some(format!("{}→{}", pair_label(from), pair_label(to))),
        }
    }
}

/// A pair's channels, as "3/4".
pub fn pair_label(pair: u8) -> String {
    format!("{}/{}", pair as u16 * 2 + 1, pair as u16 * 2 + 2)
}

/// An even channel count from 2 to [`MAX_CHANNELS`], nearest `n` and not below it.
pub fn clamp_channels(n: u8) -> u8 {
    (n.saturating_add(n % 2)).clamp(STEREO, MAX_CHANNELS)
}

/// The channels a track needs to carry `pair`.
pub fn channels_for(pair: u8) -> u8 {
    clamp_channels((pair.min(MAX_PAIRS - 1) + 1) * 2)
}

/// The channel counts a track can be set to.
pub fn counts() -> impl Iterator<Item = u8> {
    (1..=MAX_PAIRS).map(|p| p * 2)
}

pub fn is_stereo(n: &u8) -> bool {
    *n == STEREO
}

pub fn stereo() -> u8 {
    STEREO
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_even_and_in_range() {
        assert_eq!([0, 1, 2, 3, 4, 15, 16, 40].map(clamp_channels), [2, 2, 2, 4, 4, 16, 16, 16]);
        assert_eq!([0, 1, 7, 9].map(channels_for), [2, 4, 16, 16]);
        assert_eq!(Chans { from: 0, to: 1 }.tag().as_deref(), Some("3/4"));
        assert_eq!(Chans { from: 1, to: 0 }.tag().as_deref(), Some("3/4→1/2"));
        assert_eq!(Chans::default().tag(), None);
    }
}
