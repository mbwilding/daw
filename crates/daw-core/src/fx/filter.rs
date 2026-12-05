//! The filter's settings: up to four analogue styled filters routed in series, in parallel or
//! in mixes of both, on both channels, left and right or mid and side, each with its own drive,
//! delay, level and pan; or a compact one or two filter view.

use super::{FilterStyle, Oversampling, Param, Slot, Unit, p, placed};
use crate::synthesiser::FilterKind;
use serde::{Deserialize, Serialize};

pub const FILTERS: usize = 4;
/// The most filters the compact view keeps.
pub const COMPACT_FILTERS: usize = 2;
/// The slopes a filter can take, in dB per octave.
pub const SLOPES: [u8; 4] = [6, 12, 24, 48];
/// The longest delay after a filter, in ms.
pub const LONGEST_DELAY: f32 = 50.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterFxShape {
    #[default]
    LowPass,
    HighPass,
    BandPass,
    Bell,
    LowShelf,
    HighShelf,
    Notch,
    AllPass,
    /// One of the Synthesiser's filter types, chosen by the filter's `kind`.
    Synth,
}

impl FilterFxShape {
    pub const ALL: [FilterFxShape; 9] = [
        FilterFxShape::LowPass,
        FilterFxShape::HighPass,
        FilterFxShape::BandPass,
        FilterFxShape::Bell,
        FilterFxShape::LowShelf,
        FilterFxShape::HighShelf,
        FilterFxShape::Notch,
        FilterFxShape::AllPass,
        FilterFxShape::Synth,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            FilterFxShape::LowPass => "Low pass",
            FilterFxShape::HighPass => "High pass",
            FilterFxShape::BandPass => "Band pass",
            FilterFxShape::Bell => "Bell",
            FilterFxShape::LowShelf => "Low shelf",
            FilterFxShape::HighShelf => "High shelf",
            FilterFxShape::Notch => "Notch",
            FilterFxShape::AllPass => "All pass",
            FilterFxShape::Synth => "Synth type",
        }
    }

    pub fn has_gain(self) -> bool {
        matches!(self, FilterFxShape::Bell | FilterFxShape::LowShelf | FilterFxShape::HighShelf)
    }

    /// The slopes it takes: none for a Synthesiser type, and no 6 dB for a band pass or notch.
    pub fn slopes(self) -> &'static [u8] {
        match self {
            FilterFxShape::Synth => &[],
            FilterFxShape::BandPass | FilterFxShape::Notch => &SLOPES[1..],
            _ => &SLOPES,
        }
    }

    /// The slope it runs at when asked for `slope`.
    pub fn slope(self, slope: u8) -> u8 {
        let all = self.slopes();
        if all.contains(&slope) { slope } else { all.iter().copied().find(|s| *s >= slope).or(all.last().copied()).unwrap_or(12) }
    }
}

/// How the filters work on the two channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    /// Every filter on both channels.
    #[default]
    Stereo,
    /// The first and third filters on the left, the second and fourth on the right.
    LeftRight,
    /// The first and third on the mid, the second and fourth on the side.
    MidSide,
}

impl FilterMode {
    pub const ALL: [FilterMode; 3] = [FilterMode::Stereo, FilterMode::LeftRight, FilterMode::MidSide];

    pub const fn name(self) -> &'static str {
        match self {
            FilterMode::Stereo => "Stereo",
            FilterMode::LeftRight => "Left/right",
            FilterMode::MidSide => "Mid/side",
        }
    }

    pub fn split(self) -> bool {
        self != FilterMode::Stereo
    }
}

/// The rates high quality offers to run the filters at.
pub const QUALITIES: [Oversampling; 4] = [Oversampling::X2, Oversampling::X4, Oversampling::X8, Oversampling::X16];
pub const QUALITY_NAMES: [&str; 4] = ["2x", "4x", "8x", "16x"];

/// A high quality rate as the filter's picker shows it.
pub fn quality_name(q: Oversampling) -> &'static str {
    QUALITY_NAMES[QUALITIES.iter().position(|x| *x == q).unwrap_or(1)]
}

/// How the filters in use are joined, numbered in their order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterRouting {
    /// 1 › 2 › 3 › 4.
    #[default]
    Serial,
    /// 1 + 2 + 3 + 4.
    Parallel,
    /// (1 › 2) + (3 › 4): two chains side by side.
    Chains,
    /// (1 + 2) › (3 + 4): two pairs one after the other.
    Pairs,
    /// 1 › (2 + 3 + 4).
    SplitAfter,
    /// (1 + 2 + 3) › 4.
    JoinBefore,
}

impl FilterRouting {
    pub const ALL: [FilterRouting; 6] = [FilterRouting::Serial, FilterRouting::Parallel, FilterRouting::Chains, FilterRouting::Pairs, FilterRouting::SplitAfter, FilterRouting::JoinBefore];

    pub const fn name(self) -> &'static str {
        match self {
            FilterRouting::Serial => "Serial",
            FilterRouting::Parallel => "Parallel",
            FilterRouting::Chains => "Two chains",
            FilterRouting::Pairs => "Two pairs",
            FilterRouting::SplitAfter => "First, then split",
            FilterRouting::JoinBefore => "Split, then last",
        }
    }

    /// The routings that differ from one another with `n` filters, in each channel's share when
    /// `split`.
    pub fn choices(n: usize, split: bool) -> &'static [FilterRouting] {
        use FilterRouting::*;
        match (n, split) {
            (_, true) | (2, _) => &[Serial, Parallel],
            (0 | 1, _) => &[Serial],
            (3, _) => &[Serial, Parallel, Chains, Pairs, SplitAfter],
            _ => &Self::ALL,
        }
    }

    /// The groups the `n` filters in use fall into, by their order. When `series`, the groups
    /// run one after another and the filters in each side by side; otherwise the groups run
    /// side by side, each a chain. Returns each group's size, how many groups and `series`.
    pub fn groups(self, n: usize) -> ([usize; FILTERS], usize, bool) {
        use FilterRouting::*;
        let n = n.min(FILTERS);
        let mut out = [0; FILTERS];
        let (k, series) = match (self, n) {
            (_, 0) => (0, true),
            (_, 1) => {
                out[0] = 1;
                (1, true)
            }
            (Serial | Parallel, _) | (Chains | Pairs | SplitAfter | JoinBefore, 2) => {
                out[..n].fill(1);
                (n, self != Parallel && self != Chains)
            }
            (Chains | Pairs, _) => {
                out[..2].copy_from_slice(&[2, n - 2]);
                (2, self == Pairs)
            }
            (SplitAfter, _) => {
                out[..2].copy_from_slice(&[1, n - 1]);
                (2, true)
            }
            (JoinBefore, _) => {
                out[..2].copy_from_slice(&[n - 1, 1]);
                (2, true)
            }
        };
        (out, k, series)
    }
}

/// One filter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct FilterBand {
    #[serde(skip)]
    pub used: bool,
    pub on: bool,
    pub shape: FilterFxShape,
    pub style: FilterStyle,
    /// dB per octave: 6, 12, 24 or 48. A bell or shelf grows narrower as it steepens.
    pub slope: u8,
    pub freq: f32,
    /// Resonance, 0 to 1: the pass shapes ring and most styles sing by themselves at the top.
    pub peak: f32,
    /// The bell's and shelves' gain.
    pub gain_db: f32,
    /// How hard the filter's input is driven into its style's saturation.
    pub drive: f32,
    /// Spreads the frequency between the sides: below zero the left is lower and the right
    /// higher, by up to two octaves each. Stereo mode only.
    pub pan: f32,
    /// A short delay after the filter, for combs, Haas and flanging with the others.
    pub delay_ms: f32,
    pub level_db: f32,
    /// The filter's output balance. Stereo mode only.
    pub out_pan: f32,
    /// The Synthesiser filter type a Synth type filter runs.
    pub kind: FilterKind,
    /// That type's own control.
    pub var: f32,
}

impl Default for FilterBand {
    fn default() -> Self {
        FilterBand {
            used: false,
            on: true,
            shape: FilterFxShape::LowPass,
            style: FilterStyle::Smooth,
            slope: 12,
            freq: 2000.0,
            peak: 0.2,
            gain_db: 0.0,
            drive: 0.0,
            pan: 0.0,
            delay_ms: 0.0,
            level_db: 0.0,
            out_pan: 0.0,
            kind: FilterKind::LowPass24,
            var: 0.5,
        }
    }
}

impl Slot for FilterBand {
    fn used(&self) -> bool {
        self.used
    }

    fn mark(&mut self) {
        self.used = true;
    }
}

impl FilterBand {
    pub fn at(shape: FilterFxShape, freq: f32) -> FilterBand {
        FilterBand { used: true, shape, freq, slope: shape.slope(12), ..FilterBand::default() }
    }

    /// Whether it shapes the sound: placed and switched on.
    pub fn live(&self) -> bool {
        self.used && self.on
    }

    /// The frequency each side hears: below zero pan the left is lower and the right higher.
    pub fn side_freqs(&self) -> [f32; 2] {
        let spread = 4f32.powf(self.pan.clamp(-1.0, 1.0));
        [self.freq * spread, self.freq / spread]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct FilterFx {
    #[serde(with = "placed")]
    #[schemars(with = "Vec<placed::Placed<FilterBand>>")]
    pub filters: [FilterBand; FILTERS],
    pub routing: FilterRouting,
    pub mode: FilterMode,
    /// The filtered sound against the dry.
    pub mix: f32,
    /// The gain and balance into the filters and out of them, on the filtered sound alone.
    pub input_db: f32,
    pub input_pan: f32,
    pub output_db: f32,
    pub output_pan: f32,
    /// How far every frequency follows the notes reaching the effect, 0 to 1.
    pub key_track: f32,
    /// Run the filters at a higher rate, for less aliasing as they're driven.
    pub high_quality: bool,
    /// How many times the rate high quality runs at: one of [`QUALITIES`].
    pub quality: Oversampling,
    /// Quieten filters singing by themselves once the input has been silent a moment.
    pub auto_mute: bool,
    /// The one or two filter view: big dials for each, and no more than two.
    pub compact: bool,
}

fn first_filter() -> [FilterBand; FILTERS] {
    let mut f = [FilterBand::default(); FILTERS];
    f[0].used = true;
    f
}

impl Default for FilterFx {
    fn default() -> Self {
        FilterFx {
            filters: first_filter(),
            routing: FilterRouting::Serial,
            mode: FilterMode::Stereo,
            mix: 1.0,
            input_db: 0.0,
            input_pan: 0.0,
            output_db: 0.0,
            output_pan: 0.0,
            key_track: 0.0,
            high_quality: false,
            quality: Oversampling::X4,
            auto_mute: true,
            compact: false,
        }
    }
}

impl FilterFx {
    /// How many filters it may hold.
    pub fn room(&self) -> usize {
        if self.compact { COMPACT_FILTERS } else { FILTERS }
    }

    /// What changes how the running filter is built: how many times the rate it runs at, and
    /// which filters are Synthesiser types, which need lines made for them.
    pub fn layout(&self) -> u32 {
        let synth = self.filters.iter().enumerate().filter(|(_, f)| f.used && f.shape == FilterFxShape::Synth).fold(0, |m, (i, _)| m | 1 << i);
        self.factor() as u32 | synth << 5
    }

    /// How many times the rate the filters run at: 1 unless high quality is on.
    pub fn factor(&self) -> usize {
        if self.high_quality { self.quality.factor().clamp(2, 16) } else { 1 }
    }

    pub fn count(&self) -> usize {
        self.filters.iter().filter(|f| f.used).count()
    }

    /// The filters in use, in order.
    pub fn used(&self) -> impl Iterator<Item = (usize, &FilterBand)> {
        self.filters.iter().enumerate().filter(|(_, f)| f.used)
    }

    /// Which channel filter `i` works on when the mode splits them: 0 for left or mid.
    pub fn channel(i: usize) -> usize {
        i & 1
    }

    /// The filters in use on channel `c` (left or mid, right or side), in order, and how many:
    /// every one unless the mode splits them.
    pub fn chain(&self, c: usize) -> ([usize; FILTERS], usize) {
        let mut out = [0; FILTERS];
        let mut n = 0;
        for (i, _) in self.used().filter(|(i, _)| !self.mode.split() || Self::channel(*i) == c) {
            out[n] = i;
            n += 1;
        }
        (out, n)
    }

    /// The routing as it runs: with the mode splitting them, each channel's filters run in
    /// series unless they're asked to run in parallel.
    pub fn running_routing(&self) -> FilterRouting {
        if self.mode.split() && self.routing != FilterRouting::Parallel { FilterRouting::Serial } else { self.routing }
    }

    /// Add a filter of `shape` at `freq`, or a pair of them, one for each channel, while the
    /// mode splits them. Returns the first one's index.
    pub fn add(&mut self, shape: FilterFxShape, freq: f32) -> Option<usize> {
        let room = self.room();
        let band = FilterBand::at(shape, freq.clamp(20.0, 20_000.0));
        if self.mode.split() {
            let pair = (0..room / 2).find(|k| !self.filters[2 * k].used && !self.filters[2 * k + 1].used)?;
            self.filters[2 * pair] = band;
            self.filters[2 * pair + 1] = band;
            return Some(2 * pair);
        }
        let i = (0..room).find(|&i| !self.filters[i].used)?;
        self.filters[i] = band;
        Some(i)
    }

    /// Take filter `i` away, and its twin on the other channel while the mode splits them.
    pub fn remove(&mut self, i: usize) {
        if i >= FILTERS {
            return;
        }
        self.filters[i] = FilterBand::default();
        if self.mode.split() {
            self.filters[i ^ 1] = FilterBand::default();
        }
    }

    /// Switch to the compact view or back; the compact view keeps the first two filters in use.
    pub fn set_compact(&mut self, on: bool) {
        self.compact = on;
        if !on {
            return;
        }
        let mut kept = [FilterBand::default(); FILTERS];
        for (to, f) in kept.iter_mut().zip(self.filters.iter().filter(|f| f.used).take(COMPACT_FILTERS)) {
            *to = *f;
        }
        self.filters = kept;
        if self.count() == 0 {
            self.filters = first_filter();
        }
        self.mode = FilterMode::Stereo;
        if !FilterRouting::choices(self.count(), false).contains(&self.routing) {
            self.routing = FilterRouting::Serial;
        }
    }
}

const BASE: [Param; 6] = [
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
    p("Input", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Input pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Output", -36.0, 36.0, 0.0, Unit::Db, false),
    p("Output pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Key track", 0.0, 1.0, 0.0, Unit::Percent, false),
];
const BAND: [Param; 9] = [
    p("Freq", 20.0, 20_000.0, 2000.0, Unit::Hz, true),
    p("Peak", 0.0, 1.0, 0.2, Unit::Percent, false),
    p("Gain", -24.0, 24.0, 0.0, Unit::Db, false),
    p("Drive", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Delay", 0.0, LONGEST_DELAY, 0.0, Unit::Ms, false),
    p("Level", -36.0, 12.0, 0.0, Unit::Db, false),
    p("Out pan", -1.0, 1.0, 0.0, Unit::Plain, false),
    p("Var", 0.0, 1.0, 0.5, Unit::Percent, false),
];

pub const FILTER_START: usize = BASE.len();
pub const BAND_PARAMS: usize = BAND.len();

/// Each filter parameter's place within its filter's.
pub mod band {
    pub const FREQ: usize = 0;
    pub const PEAK: usize = 1;
    pub const GAIN: usize = 2;
    pub const DRIVE: usize = 3;
    pub const PAN: usize = 4;
    pub const DELAY: usize = 5;
    pub const LEVEL: usize = 6;
    pub const OUT_PAN: usize = 7;
    pub const VAR: usize = 8;
}

/// The index of filter `i`'s parameter `k` (one of [`band`]).
pub const fn param(i: usize, k: usize) -> usize {
    FILTER_START + i * BAND_PARAMS + k
}

pub static PARAMS: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = BASE.to_vec();
    v.extend((0..FILTERS).flat_map(|f| BAND.iter().map(move |p| Param { name: Box::leak(format!("Filter {} {}", f + 1, p.name).into_boxed_str()), ..*p })));
    v
});

impl FilterFx {
    fields! { $
        pub(super) fn (this, i) {
            if i < FILTER_START {
                return [r!(this.mix), r!(this.input_db), r!(this.input_pan), r!(this.output_db), r!(this.output_pan), r!(this.key_track)].into_iter().nth(i);
            }
            let j = i - FILTER_START;
            let f = at!(this.filters, j / BAND_PARAMS)?;
            [r!(f.freq), r!(f.peak), r!(f.gain_db), r!(f.drive), r!(f.pan), r!(f.delay_ms), r!(f.level_db), r!(f.out_pan), r!(f.var)].into_iter().nth(j % BAND_PARAMS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routings_group_the_filters_in_use() {
        use FilterRouting::*;
        let g = |r: FilterRouting, n: usize| {
            let (sizes, k, series) = r.groups(n);
            (sizes[..k].to_vec(), series)
        };
        assert_eq!(g(Serial, 3), (vec![1, 1, 1], true));
        assert_eq!(g(Parallel, 4), (vec![1, 1, 1, 1], false));
        assert_eq!(g(Chains, 4), (vec![2, 2], false));
        assert_eq!(g(Pairs, 4), (vec![2, 2], true));
        assert_eq!(g(SplitAfter, 4), (vec![1, 3], true));
        assert_eq!(g(JoinBefore, 4), (vec![3, 1], true));
        assert_eq!(g(SplitAfter, 3), (vec![1, 2], true));
        assert_eq!(g(Chains, 2), (vec![1, 1], false), "two chains of one are parallel");
        assert_eq!(g(Pairs, 2), (vec![1, 1], true), "two pairs of one are serial");
        assert_eq!(g(Parallel, 1), (vec![1], true));
        for n in 0..=FILTERS {
            for r in FilterRouting::ALL {
                let (sizes, k, _) = r.groups(n);
                assert_eq!(sizes[..k].iter().sum::<usize>(), n, "{r:?} {n}");
            }
        }
        assert_eq!(FilterRouting::choices(4, true), &[Serial, Parallel]);
    }

    #[test]
    fn split_modes_add_and_remove_filters_in_pairs_and_compact_keeps_two() {
        let mut f = FilterFx { mode: FilterMode::LeftRight, ..FilterFx::default() };
        f.filters = [FilterBand::default(); FILTERS];
        assert_eq!(f.add(FilterFxShape::LowPass, 500.0), Some(0));
        assert!(f.filters[1].used && f.filters[1].freq == 500.0);
        assert_eq!(f.add(FilterFxShape::HighPass, 100.0), Some(2));
        assert_eq!(f.add(FilterFxShape::Bell, 100.0), None, "full");
        f.remove(3);
        assert!(!f.filters[2].used && !f.filters[3].used);
        f.mode = FilterMode::Stereo;
        f.add(FilterFxShape::Bell, 1000.0);
        f.add(FilterFxShape::Notch, 3000.0);
        assert_eq!(f.count(), 4);
        f.set_compact(true);
        assert_eq!(f.count(), 2);
        assert_eq!(f.add(FilterFxShape::Bell, 1000.0), None, "the compact view holds two");
        assert_eq!(FilterFxShape::Notch.slope(6), 12);
        assert_eq!(FilterFxShape::Bell.slope(48), 48);
    }
}
