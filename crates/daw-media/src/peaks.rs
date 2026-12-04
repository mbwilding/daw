/// Frames per bucket at the finest level.
pub const BASE: usize = 64;

/// Each channel's min and max, and the brightness of both together, at levels of 64, 128, 256
/// ... frames per bucket, so a waveform at any zoom reads from a level close to one bucket per
/// column. A bucket is `[left min, left max, right min, right max]`.
#[derive(Clone, Debug, Default)]
pub struct Peaks {
    levels: Vec<Vec<[f32; 4]>>,
    bright: Vec<Vec<u8>>,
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

fn merge(a: [f32; 4], b: &[f32; 4]) -> [f32; 4] {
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
    base: Vec<[f32; 4]>,
    bright: Vec<u8>,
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
            self.base.push([a, b, c, d]);
            let mono = l.iter().zip(r).map(|(a, b)| a + b);
            let mut prev = 0.0f32;
            let mut crossings = 0;
            for (k, s) in mono.enumerate() {
                if k > 0 && (s >= 0.0) != (prev >= 0.0) && (s - prev).abs() > 1e-4 {
                    crossings += 1;
                }
                prev = s;
            }
            self.bright.push(brightness(crossings, l.len(), self.rate));
        }
        self.seen = end;
    }

    /// The peaks of what has arrived so far.
    pub fn peaks(&self) -> Peaks {
        Peaks::from_base(self.base.clone(), self.bright.clone())
    }
}

impl Peaks {
    pub fn build(planes: &[Vec<f32>; 2], rate: u32) -> Self {
        let mut b = PeaksBuilder::new(rate);
        b.feed(planes, true);
        Self::from_base(b.base, b.bright)
    }

    /// Rebuild the coarser levels from the finest.
    pub fn from_base(base: Vec<[f32; 4]>, bright: Vec<u8>) -> Self {
        let mut levels = vec![base];
        let mut bright = vec![bright];
        while levels.last().is_some_and(|l| l.len() > 1) {
            let next = levels.last().unwrap().chunks(2).map(|p| p.iter().fold(EMPTY, merge)).collect();
            levels.push(next);
            let b = bright.last().unwrap().chunks(2).map(|p| (p.iter().map(|&v| v as u32).sum::<u32>() / p.len() as u32) as u8).collect();
            bright.push(b);
        }
        Self { levels, bright }
    }

    pub fn base(&self) -> &[[f32; 4]] {
        self.levels.first().map_or(&[], Vec::as_slice)
    }

    pub fn base_bright(&self) -> &[u8] {
        self.bright.first().map_or(&[], Vec::as_slice)
    }

    /// `columns` min/max pairs covering `frames` frames from `start`.
    pub fn columns(&self, start: f64, frames: f64, columns: usize) -> Vec<[f32; 2]> {
        self.detail(start, frames, columns).into_iter().map(|c| [c.lo, c.hi]).collect()
    }

    /// Like `columns`, with each column's brightness.
    pub fn detail(&self, start: f64, frames: f64, columns: usize) -> Vec<Column> {
        let per_col = frames / columns.max(1) as f64;
        let top = self.levels.len().saturating_sub(1);
        let level = ((per_col / BASE as f64).max(1.0).log2().floor() as usize).min(top);
        let Some(data) = self.levels.get(level) else { return vec![Column::default(); columns] };
        let bright = self.bright.get(level).map_or(&[][..], Vec::as_slice);
        let bucket = (BASE << level) as f64;
        (0..columns)
            .map(|c| {
                let a = ((start + c as f64 * per_col) / bucket).floor().max(0.0) as usize;
                let b = (((start + (c + 1) as f64 * per_col) / bucket).ceil() as usize).max(a + 1);
                let span = &data[a.min(data.len())..b.min(data.len())];
                if span.is_empty() {
                    return Column::default();
                }
                let [l0, l1, r0, r1] = span.iter().fold(EMPTY, merge);
                let tones = &bright[a.min(bright.len())..b.min(bright.len())];
                let bright = if tones.is_empty() { 0.0 } else { tones.iter().map(|&v| v as f32).sum::<f32>() / tones.len() as f32 / 255.0 };
                Column { lo: l0.min(r0), hi: l1.max(r1), sides: [[l0, l1], [r0, r1]], bright }
            })
            .collect()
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
}
