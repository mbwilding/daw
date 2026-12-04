use std::sync::Arc;

/// Frames per bucket at the finest level.
pub const BASE: usize = 64;

/// Buckets per shared block. A level's full blocks are shared by every copy of it, so copying
/// the peaks of a file still loading costs only the blocks still filling.
const BLOCK: usize = 1 << 12;

/// Each channel's min and max, and the brightness of both together, at levels of 64, 128, 256
/// ... frames per bucket, so a waveform at any zoom reads from a level close to one bucket per
/// column. A bucket is `[left min, left max, right min, right max]`.
#[derive(Clone, Debug, Default)]
pub struct Peaks {
    levels: Vec<Level>,
}

/// A growing list kept in fixed blocks, the full ones shared between copies.
#[derive(Clone, Debug)]
struct Blocks<T> {
    full: Vec<Arc<[T]>>,
    tail: Vec<T>,
}

impl<T> Default for Blocks<T> {
    fn default() -> Self {
        Self { full: Vec::new(), tail: Vec::new() }
    }
}

impl<T: Copy> Blocks<T> {
    fn len(&self) -> usize {
        self.full.len() * BLOCK + self.tail.len()
    }

    fn get(&self, i: usize) -> T {
        match self.full.get(i / BLOCK) {
            Some(b) => b[i % BLOCK],
            None => self.tail[i - self.full.len() * BLOCK],
        }
    }

    fn push(&mut self, v: T) {
        if self.tail.len() == BLOCK {
            let full = std::mem::replace(&mut self.tail, Vec::with_capacity(BLOCK));
            self.full.push(full.into());
        }
        self.tail.push(v);
    }

    fn iter(&self) -> impl Iterator<Item = T> + '_ {
        self.full.iter().flat_map(|b| b.iter()).chain(&self.tail).copied()
    }
}

#[derive(Clone, Debug, Default)]
struct Level {
    range: Blocks<[f32; 4]>,
    bright: Blocks<u8>,
}

impl Level {
    fn len(&self) -> usize {
        self.range.len()
    }

    fn push(&mut self, range: [f32; 4], bright: u8) {
        self.range.push(range);
        self.bright.push(bright);
    }

    /// Buckets `from..to` merged into one bucket of the level above.
    fn parent(&self, from: usize, to: usize) -> ([f32; 4], u8) {
        let range = (from..to).map(|i| self.range.get(i)).fold(EMPTY, merge);
        let bright = (from..to).map(|i| self.bright.get(i) as u32).sum::<u32>() / (to - from) as u32;
        (range, bright as u8)
    }
}

/// One column of a drawn waveform.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Column {
    /// Both channels together.
    pub lo: f32,
    pub hi: f32,
    /// The left's and the right's min and max.
    pub sides: [[f32; 2]; 2],
    /// Roughly where the energy sits, from 0 (lows) to 1 (highs).
    pub bright: f32,
}

const EMPTY: [f32; 4] = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];

fn merge(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].max(b[3])]
}

/// Brightness from the zero crossing rate: about 80 Hz maps to 0 and 8 kHz to 1, on a log scale.
fn brightness(crossings: usize, frames: usize, rate: u32) -> u8 {
    if frames < 2 {
        return 0;
    }
    let hz = crossings as f32 / (frames - 1) as f32 * rate as f32 / 2.0;
    let x = ((hz.max(80.0) / 80.0).log2() / 100f32.log2()).clamp(0.0, 1.0);
    (x * 255.0).round() as u8
}

/// Builds peaks as audio arrives, a bucket at a time, so a file can be drawn while it loads.
#[derive(Clone, Debug, Default)]
pub struct PeaksBuilder {
    pub rate: u32,
    peaks: Peaks,
    seen: usize,
}

impl PeaksBuilder {
    pub fn new(rate: u32) -> Self {
        Self { rate, ..Self::default() }
    }

    /// Take in the frames of `planes` past those seen before: whole buckets only, unless `last`.
    pub fn feed(&mut self, planes: &[Vec<f32>; 2], last: bool) {
        let len = planes[0].len().min(planes[1].len());
        let end = if last { len } else { self.seen + (len.saturating_sub(self.seen)) / BASE * BASE };
        if end <= self.seen {
            return;
        }
        for (l, r) in planes[0][self.seen..end].chunks(BASE).zip(planes[1][self.seen..end].chunks(BASE)) {
            let range = |side: &[f32]| side.iter().fold([f32::MAX, f32::MIN], |[lo, hi], &s| [lo.min(s), hi.max(s)]);
            let ([a, b], [c, d]) = (range(l), range(r));
            let mono = l.iter().zip(r).map(|(a, b)| a + b);
            let mut prev = 0.0f32;
            let mut crossings = 0;
            for (k, s) in mono.enumerate() {
                if k > 0 && (s >= 0.0) != (prev >= 0.0) && (s - prev).abs() > 1e-4 {
                    crossings += 1;
                }
                prev = s;
            }
            self.peaks.push([a, b, c, d], brightness(crossings, l.len(), self.rate));
        }
        self.seen = end;
    }

    /// The peaks of what has arrived so far.
    pub fn peaks(&self) -> Peaks {
        self.peaks.clone().sealed()
    }

    /// The peaks of everything fed.
    pub fn finish(self) -> Peaks {
        self.peaks.sealed()
    }
}

impl Peaks {
    pub fn build(planes: &[Vec<f32>; 2], rate: u32) -> Self {
        let mut b = PeaksBuilder::new(rate);
        b.feed(planes, true);
        b.finish()
    }

    /// Peaks from their finest level.
    pub fn from_base(base: impl IntoIterator<Item = [f32; 4]>, bright: impl IntoIterator<Item = u8>) -> Self {
        let mut peaks = Self::default();
        for (r, b) in base.into_iter().zip(bright) {
            peaks.push(r, b);
        }
        peaks.sealed()
    }

    /// Add a bucket to the finest level, and to each level above every bucket it completes.
    fn push(&mut self, mut range: [f32; 4], mut bright: u8) {
        for k in 0.. {
            if k == self.levels.len() {
                self.levels.push(Level::default());
            }
            let level = &mut self.levels[k];
            level.push(range, bright);
            let n = level.len();
            if n % 2 == 1 {
                return;
            }
            (range, bright) = level.parent(n - 2, n);
        }
    }

    /// Add the buckets above a level's odd last one, up to a level of one bucket.
    fn sealed(mut self) -> Self {
        if self.levels.is_empty() {
            self.levels.push(Level::default());
        }
        let mut k = 0;
        while self.levels[k].len() > 1 {
            let n = self.levels[k].len();
            let want = n.div_ceil(2);
            if k + 1 == self.levels.len() {
                self.levels.push(Level::default());
            }
            if self.levels[k + 1].len() < want {
                let (range, bright) = self.levels[k].parent(2 * (want - 1), n);
                self.levels[k + 1].push(range, bright);
            }
            k += 1;
        }
        self
    }

    pub fn base(&self) -> impl Iterator<Item = [f32; 4]> + '_ {
        self.levels.first().into_iter().flat_map(|l| l.range.iter())
    }

    pub(crate) fn base_len(&self) -> usize {
        self.levels.first().map_or(0, Level::len)
    }

    pub fn base_bright(&self) -> impl Iterator<Item = u8> + '_ {
        self.levels.first().into_iter().flat_map(|l| l.bright.iter())
    }

    fn level(&self, per_col: f64) -> usize {
        let top = self.levels.len().saturating_sub(1);
        ((per_col / BASE as f64).max(1.0).log2().floor() as usize).min(top)
    }

    /// The column covering frames `from` to `to`, read from `level`.
    fn span(&self, level: usize, from: f64, to: f64) -> Column {
        let Some(l) = self.levels.get(level) else { return Column::default() };
        let bucket = (BASE << level) as f64;
        let a = (from / bucket).floor().max(0.0) as usize;
        let b = ((to / bucket).ceil() as usize).max(a + 1).min(l.len());
        if a >= b {
            return Column::default();
        }
        let [l0, l1, r0, r1] = (a..b).map(|i| l.range.get(i)).fold(EMPTY, merge);
        let bright = (a..b).map(|i| l.bright.get(i) as f32).sum::<f32>() / (b - a) as f32 / 255.0;
        Column { lo: l0.min(r0), hi: l1.max(r1), sides: [[l0, l1], [r0, r1]], bright }
    }

    /// One column covering `frames` frames from `start`, without allocating.
    pub fn column(&self, start: f64, frames: f64) -> Column {
        self.span(self.level(frames), start, start + frames)
    }

    /// `columns` columns covering `frames` frames from `start`.
    pub fn iter_columns(&self, start: f64, frames: f64, columns: usize) -> impl Iterator<Item = Column> + '_ {
        let per_col = frames / columns.max(1) as f64;
        let level = self.level(per_col);
        (0..columns).map(move |c| self.span(level, start + c as f64 * per_col, start + (c + 1) as f64 * per_col))
    }

    /// `columns` min/max pairs covering `frames` frames from `start`.
    pub fn columns(&self, start: f64, frames: f64, columns: usize) -> Vec<[f32; 2]> {
        self.iter_columns(start, frames, columns).map(|c| [c.lo, c.hi]).collect()
    }

    /// Like `columns`, with each column's brightness.
    pub fn detail(&self, start: f64, frames: f64, columns: usize) -> Vec<Column> {
        self.iter_columns(start, frames, columns).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highs_are_brighter_than_lows() {
        let rate = 48_000;
        let tone = |hz: f32| -> Vec<f32> { (0..rate as usize).map(|i| (i as f32 * std::f32::consts::TAU * hz / rate as f32).sin()).collect() };
        let low = Peaks::build(&[tone(100.0), tone(100.0)], rate);
        let high = Peaks::build(&[tone(6000.0), tone(6000.0)], rate);
        let (l, h) = (low.detail(0.0, rate as f64, 4)[1].bright, high.detail(0.0, rate as f64, 4)[1].bright);
        assert!(l < 0.15 && h > 0.85, "{l} {h}");
    }

    #[test]
    fn peaks_built_as_audio_arrives_match_those_built_at_once() {
        let rate = 48_000;
        let wave: Vec<f32> = (0..10_000).map(|i| (i as f32 * 0.01).sin() * (i as f32 / 10_000.0)).collect();
        let whole = Peaks::build(&[wave.clone(), wave.clone()], rate);
        let mut b = PeaksBuilder::new(rate);
        let mut so_far: [Vec<f32>; 2] = Default::default();
        for chunk in wave.chunks(1000) {
            so_far[0].extend_from_slice(chunk);
            so_far[1].extend_from_slice(chunk);
            b.feed(&so_far, false);
        }
        b.feed(&so_far, true);
        assert_eq!(b.peaks().detail(0.0, 10_000.0, 50), whole.detail(0.0, 10_000.0, 50));
        let quiet: Vec<f32> = wave.iter().map(|s| s * 0.5).collect();
        let sides = Peaks::build(&[wave.clone(), quiet], rate).detail(0.0, 10_000.0, 1)[0];
        assert!((sides.sides[0][1] - 2.0 * sides.sides[1][1]).abs() < 1e-3 && sides.hi == sides.sides[0][1], "each channel keeps its own peaks");
        let mut half = PeaksBuilder::new(rate);
        half.feed(&[wave[..5_000].to_vec(), wave[..5_000].to_vec()], false);
        assert_eq!(half.peaks().columns(0.0, 4_992.0, 10), whole.columns(0.0, 4_992.0, 10), "the first half draws before the rest arrives");
    }

    #[test]
    fn levels_grown_a_bucket_at_a_time_match_those_built_from_the_base() {
        let n = BASE * (BLOCK * 2 + 777) + 13;
        let wave: Vec<f32> = (0..n).map(|i| (i as f32 * 0.003).sin() * ((i % 5_000) as f32 / 5_000.0)).collect();
        let whole = Peaks::build(&[wave.clone(), wave.clone()], 48_000);
        let again = Peaks::from_base(whole.base(), whole.base_bright().collect::<Vec<_>>());
        let mut b = PeaksBuilder::new(48_000);
        let mut so_far: [Vec<f32>; 2] = Default::default();
        for chunk in wave.chunks(BASE * 1_000 + 7) {
            so_far[0].extend_from_slice(chunk);
            so_far[1].extend_from_slice(chunk);
            b.feed(&so_far, false);
            let part = b.peaks();
            let len = so_far[0].len() / BASE * BASE;
            assert_eq!(part.detail(0.0, len as f64, 37), Peaks::build(&[so_far[0][..len].to_vec(), so_far[1][..len].to_vec()], 48_000).detail(0.0, len as f64, 37));
        }
        b.feed(&so_far, true);
        let grown = b.finish();
        for cols in [1, 3, 100, 5_000] {
            assert_eq!(grown.detail(0.0, n as f64, cols), whole.detail(0.0, n as f64, cols));
            assert_eq!(again.detail(0.0, n as f64, cols), whole.detail(0.0, n as f64, cols));
        }
        assert!(grown.base().eq(whole.base()) && again.base_bright().eq(whole.base_bright()));
        for (start, frames) in [(0.0, 100.0), (12_345.6, 7_000.0), (n as f64 - 50.0, 500.0), (-10.0, 1e9)] {
            assert_eq!(whole.column(start, frames), whole.detail(start, frames, 1)[0]);
        }
    }
}
