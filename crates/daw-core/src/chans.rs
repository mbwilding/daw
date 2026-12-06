//! Track channel counts and the channel pairs routes take from and land on, as Reaper's
//! `I_NCHAN`, `I_SRCCHAN` and `I_DSTCHAN`. Pairs count from 0: pair 0 is channels 1 and 2.

use serde::{Deserialize, Serialize};

/// The most channels a track carries, as REAPER's 128.
pub const MAX_CHANNELS: u8 = 128;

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

/// How many channels a [`ChanMap`] reaches: pin connectors and cable channel maps rewire the
/// first 16 of a track's channels, and the channels past them go their own way.
pub const PIN_CHANNELS: usize = 16;

const CH: usize = PIN_CHANNELS;

/// Which channels feed which, for up to [`PIN_CHANNELS`]: for each channel fed (or each pin),
/// the channels feeding it (or that it feeds) as bits, channel 1 being bit 0. Saved as lists
/// of channel numbers from 1, leaving out the empty ones at the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChanMap(pub [u16; CH]);

impl ChanMap {
    /// Each of the first `n` channels to itself.
    pub fn straight(n: usize) -> ChanMap {
        ChanMap(std::array::from_fn(|i| if i < n { 1 << i } else { 0 }))
    }

    /// The bits of entry `i`, none past the last.
    pub fn get(&self, i: usize) -> u16 {
        self.0.get(i).copied().unwrap_or(0)
    }

    /// Turn bit `bit` of entry `i` on or off.
    pub fn set(&mut self, i: usize, bit: usize, on: bool) {
        if let (Some(e), true) = (self.0.get_mut(i), bit < CH) {
            if on {
                *e |= 1 << bit;
            } else {
                *e &= !(1 << bit);
            }
        }
    }

    /// Map `this` after `first`, both read as each channel fed from the channels feeding it:
    /// what feeds each of `this`'s channels through `first`. `None` is each to itself.
    pub fn after(this: Option<ChanMap>, first: Option<ChanMap>) -> Option<ChanMap> {
        match (this, first) {
            (a, None) => a,
            (None, b) => b,
            (Some(a), Some(b)) => Some(ChanMap(a.0.map(|m| (0..CH).filter(|c| m & (1 << c) != 0).fold(0, |acc, c| acc | b.0[c])))),
        }
    }

    /// The same routes read the other way: for each channel, the channels it feeds.
    pub fn flipped(&self) -> ChanMap {
        ChanMap(std::array::from_fn(|c| (0..CH).filter(|&d| self.0[d] & (1 << c) != 0).fold(0, |acc, d| acc | (1 << d))))
    }
}

impl Serialize for ChanMap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let len = self.0.iter().rposition(|m| *m != 0).map_or(0, |i| i + 1);
        let lists: Vec<Vec<u8>> = self.0[..len].iter().map(|m| (0..CH as u8).filter(|c| m & (1 << c) != 0).map(|c| c + 1).collect()).collect();
        lists.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ChanMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let lists = Vec::<Vec<u8>>::deserialize(d)?;
        let mut m = ChanMap::default();
        for (i, list) in lists.iter().enumerate().take(CH) {
            for &c in list.iter().filter(|&&c| (1..=CH as u8).contains(&c)) {
                m.set(i, c as usize - 1, true);
            }
        }
        Ok(m)
    }
}

impl schemars::JsonSchema for ChanMap {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ChanMap".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "array",
            "maxItems": CH,
            "items": { "type": "array", "items": { "type": "integer", "minimum": 1, "maximum": CH } },
            "description": "One list per channel (or pin): the channel numbers, from 1, it hears or plays to. Empty lists at the end can be left out."
        })
    }
}

/// An effect's pin connector, as Reaper's: which of the channels it sits on feed each of its
/// input pins, and which channels each output pin plays to. A channel no output pin plays to
/// passes it by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pins {
    /// For each input pin, the channels summed into it.
    pub ins: ChanMap,
    /// For each output pin, the channels it plays to.
    pub outs: ChanMap,
}

impl Pins {
    /// Each of `ins` input pins hearing its own channel and each of `outs` output pins playing
    /// to its own, as an effect sits with no pin connector.
    pub fn straight(ins: usize, outs: usize) -> Pins {
        Pins { ins: ChanMap::straight(ins), outs: ChanMap::straight(outs) }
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
        assert_eq!([0, 1, 2, 3, 4, 15, 16, 40, 127, 200].map(clamp_channels), [2, 2, 2, 4, 4, 16, 16, 40, 128, 128]);
        assert_eq!([0, 1, 7, 9, 63, 64].map(channels_for), [2, 4, 16, 20, 128, 128]);
        assert_eq!(Chans { from: 0, to: 1 }.tag().as_deref(), Some("3/4"));
        assert_eq!(Chans { from: 1, to: 0 }.tag().as_deref(), Some("3/4→1/2"));
        assert_eq!(Chans::default().tag(), None);
    }

    #[test]
    fn channel_maps_compose_flip_and_read_as_channel_lists() {
        let mut swap = ChanMap::default();
        swap.set(0, 1, true);
        swap.set(1, 0, true);
        let mut sum = ChanMap::default();
        sum.set(0, 0, true);
        sum.set(0, 1, true);
        assert_eq!(ChanMap::after(Some(swap), Some(swap)), Some(ChanMap::straight(2)), "two swaps undo each other");
        assert_eq!(ChanMap::after(Some(sum), Some(swap)).map(|m| m.get(0)), Some(0b11));
        assert_eq!(ChanMap::after(None, Some(swap)), Some(swap));
        assert_eq!(sum.flipped().get(1), 0b01, "channel 2 feeds channel 1");
        let text = serde_json::to_string(&sum).unwrap();
        assert_eq!(text, "[[1,2]]");
        assert_eq!(serde_json::from_str::<ChanMap>("[[1,2],[],[0,17]]").unwrap(), sum, "channels out of range are dropped");
    }
}
