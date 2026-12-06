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

/// How many channels a [`ChanMap`] reaches: every channel a track carries.
pub const PIN_CHANNELS: usize = MAX_CHANNELS as usize;

const CH: usize = PIN_CHANNELS;

/// Channels as bits, channel 1 being bit 0.
pub type ChanBits = u128;

/// Every entry of a map laid out.
pub type Dense = [ChanBits; CH];

/// Which channels feed which, for up to [`PIN_CHANNELS`]: for each channel fed (or each pin),
/// the channels feeding it (or that it feeds) as bits, channel 1 being bit 0. Kept sparse:
/// each of the first `straight` entries is its own channel and the rest are none, apart from
/// the entries listed, so a map that changes a few channels costs a few entries however wide
/// the track. Saved as lists of channel numbers from 1, leaving out the empty ones at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChanMap {
    straight: u8,
    /// The entries that differ from the straight run, sorted by entry.
    set: Box<[(u8, ChanBits)]>,
}

fn own(i: usize) -> ChanBits {
    1 << i
}

impl ChanMap {
    /// Each of the first `n` channels to itself.
    pub fn straight(n: usize) -> ChanMap {
        ChanMap { straight: n.min(CH) as u8, set: Box::default() }
    }

    /// The bits of entry `i`, none past the last.
    pub fn get(&self, i: usize) -> ChanBits {
        match self.set.binary_search_by_key(&i, |e| e.0 as usize) {
            Ok(k) => self.set[k].1,
            Err(_) if i < self.straight as usize => own(i),
            Err(_) => 0,
        }
    }

    /// How many entries it keeps apart from its straight run.
    pub fn entries(&self) -> usize {
        self.set.len()
    }

    /// Every entry laid out.
    pub fn dense(&self) -> Box<Dense> {
        let mut d = Box::new([0; CH]);
        for (i, e) in d.iter_mut().enumerate().take(self.straight as usize) {
            *e = own(i);
        }
        for &(i, b) in &self.set {
            d[i as usize] = b;
        }
        d
    }

    /// The map holding `d`, with the straight run that leaves the fewest entries over.
    pub fn from_dense(d: &Dense) -> ChanMap {
        let mut cost = d.iter().filter(|b| **b != 0).count();
        let mut best = (0, cost);
        for (n, &b) in d.iter().enumerate() {
            cost = cost + (b != own(n)) as usize - (b != 0) as usize;
            if cost < best.1 {
                best = (n + 1, cost);
            }
        }
        let n = best.0;
        let set = d.iter().enumerate().filter(|&(i, &b)| b != if i < n { own(i) } else { 0 }).map(|(i, &b)| (i as u8, b)).collect();
        ChanMap { straight: n as u8, set }
    }

    /// Turn bit `bit` of entry `i` on or off.
    pub fn set(&mut self, i: usize, bit: usize, on: bool) {
        if i < CH && bit < CH {
            let b = self.get(i);
            self.put(i, if on { b | own(bit) } else { b & !own(bit) });
        }
    }

    /// Set entry `i` to `bits`.
    pub fn put(&mut self, i: usize, bits: ChanBits) {
        if i < CH && self.get(i) != bits {
            let mut d = self.dense();
            d[i] = bits;
            *self = ChanMap::from_dense(&d);
        }
    }

    /// Map `this` after `first`, both read as each channel fed from the channels feeding it:
    /// what feeds each of `this`'s channels through `first`. `None` is each to itself.
    pub fn after(this: Option<&ChanMap>, first: Option<&ChanMap>) -> Option<ChanMap> {
        match (this, first) {
            (a, None) => a.cloned(),
            (None, b) => b.cloned(),
            (Some(a), Some(b)) => {
                let (a, b) = (a.dense(), b.dense());
                Some(ChanMap::from_dense(&a.map(|m| channels(m).fold(0, |acc, c| acc | b[c]))))
            }
        }
    }

    /// The same routes read the other way: for each channel, the channels it feeds.
    pub fn flipped(&self) -> ChanMap {
        let mut d = [0; CH];
        for (to, m) in self.dense().iter().enumerate() {
            for c in channels(*m) {
                d[c] |= own(to);
            }
        }
        ChanMap::from_dense(&d)
    }

    /// Every entry of both together.
    pub fn union(&self, other: &ChanMap) -> ChanMap {
        let (a, b) = (self.dense(), other.dense());
        ChanMap::from_dense(&std::array::from_fn(|i| a[i] | b[i]))
    }
}

/// The channels set in `bits`, lowest first.
pub fn channels(mut bits: ChanBits) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (bits != 0).then(|| {
            let c = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            c
        })
    })
}

/// The bits of the first `n` channels.
pub fn first(n: usize) -> ChanBits {
    if n >= CH { ChanBits::MAX } else { (1 << n) - 1 }
}

impl Serialize for ChanMap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let d = self.dense();
        let len = d.iter().rposition(|m| *m != 0).map_or(0, |i| i + 1);
        let lists: Vec<Vec<u8>> = d[..len].iter().map(|m| channels(*m).map(|c| c as u8 + 1).collect()).collect();
        lists.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ChanMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let lists = Vec::<Vec<u8>>::deserialize(d)?;
        let mut m = Box::new([0; CH]);
        for (e, list) in m.iter_mut().zip(&lists) {
            *e = list.iter().map(|&c| c as usize).filter(|c| (1..=CH).contains(c)).fold(0, |acc, c| acc | own(c - 1));
        }
        Ok(ChanMap::from_dense(&m))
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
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
        assert_eq!(ChanMap::after(Some(&swap), Some(&swap)), Some(ChanMap::straight(2)), "two swaps undo each other");
        assert_eq!(ChanMap::after(Some(&sum), Some(&swap)).map(|m| m.get(0)), Some(0b11));
        assert_eq!(ChanMap::after(None, Some(&swap)), Some(swap.clone()));
        assert_eq!(sum.flipped().get(1), 0b01, "channel 2 feeds channel 1");
        let text = serde_json::to_string(&sum).unwrap();
        assert_eq!(text, "[[1,2]]");
        assert_eq!(serde_json::from_str::<ChanMap>("[[1,2],[],[0,200]]").unwrap(), sum, "channels out of range are dropped");
    }

    #[test]
    fn a_wide_map_keeps_only_what_differs_from_straight() {
        let mut m = ChanMap::straight(128);
        m.set(100, 100, false);
        m.set(100, 3, true);
        assert_eq!(m.entries(), 1, "one remapped channel of 128 is one entry");
        assert_eq!((m.get(100), m.get(127), m.get(5)), (1 << 3, 1 << 127, 1 << 5));
        m.set(100, 3, false);
        m.set(100, 100, true);
        assert_eq!(m, ChanMap::straight(128), "back to straight is the plain map, equal to any other");
        let mut few = ChanMap::default();
        few.set(120, 0, true);
        assert_eq!((few.entries(), few.get(120), few.get(0)), (1, 1, 0));
        let flipped = few.flipped();
        assert_eq!((flipped.get(0), flipped.entries()), (1 << 120, 1));
        let back: ChanMap = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m, "128 channels survive saving");
        assert_eq!(channels(1 | 1 << 64 | 1 << 127).collect::<Vec<_>>(), [0, 64, 127]);
        assert_eq!(first(128), u128::MAX);
        assert_eq!(std::mem::size_of::<ChanMap>(), 24, "a map with nothing over is a count and an empty list");
    }
}
