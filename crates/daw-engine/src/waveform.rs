//! Peak history on the analyzer worker. The audio callback only writes its existing stereo tap.
const HZ: usize = 1024;
// Keep one extra display column so the window can end on a fixed bucket boundary.
const CAPACITY: usize = 20 * HZ + 20;
type Peaks = [f32; 4];

pub(crate) struct History {
    bins: Box<[Peaks]>,
    mono: Box<[[f32; 2]]>,
    sum: [f32; 2],
    next: usize,
    written: u64,
    peak: Peaks,
    phase: usize,
    rate: usize,
}

fn merge(a: &mut Peaks, b: Peaks) {
    a[0] = a[0].min(b[0]);
    a[1] = a[1].max(b[1]);
    a[2] = a[2].min(b[2]);
    a[3] = a[3].max(b[3]);
}

impl History {
    pub fn new(rate: u32) -> Self {
        Self { mono: vec![[0.0; 2]; CAPACITY].into_boxed_slice(), sum: [0.0; 2], written: 0, bins: vec![[0.0; 4]; CAPACITY].into_boxed_slice(), next: 0, peak: [0.0; 4], phase: 0, rate: (rate as usize).max(HZ) }
    }

    pub fn clear(&mut self) {
        self.bins.fill([0.0; 4]);
        self.mono.fill([0.0; 2]);
        self.sum = [0.0; 2];
        self.written = 0;
        self.next = 0;
        self.phase = 0;
        self.peak = [0.0; 4];
    }

    pub fn push(&mut self, left: f32, right: f32) {
        merge(&mut self.peak, [left, left, right, right]);
        let mid = (left + right) * 0.5;
        self.sum = [self.sum[0].min(mid), self.sum[1].max(mid)];
        self.phase += HZ;
        if self.phase >= self.rate {
            self.phase -= self.rate;
            self.mono[self.next] = self.sum;
            self.sum = [0.0; 2];
            self.written += 1;
            self.bins[self.next] = self.peak;
            self.next = (self.next + 1) % CAPACITY;
            self.peak = [0.0; 4];
        }
    }

    pub fn read(&self, seconds: u8, mono: bool, out: &mut [Peaks]) {
        let count = usize::from(seconds.clamp(1, 20)) * HZ;
        let width = out.len();
        if width == 0 { return; }
        // A transient always belongs to the same bucket as the history scrolls.
        let step = (count / width).clamp(1, 20);
        let start = self.next + CAPACITY - count - (self.written % step as u64) as usize;
        let sample = |i: usize| {
            let index = i % CAPACITY;
            if mono {
                let [lo, hi] = self.mono[index];
                [lo, hi, lo, hi]
            } else { self.bins[index] }
        };
        for (i, peak) in out.iter_mut().enumerate() {
            let first = start + i * count / width;
            let end = start + (i + 1) * count / width;
            *peak = sample(first);
            for j in first + 1..end { merge(peak, sample(j)); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summed_waveform_cancels_opposite_polarity_and_scrolls_in_fixed_buckets() {
        let mut h = History::new(HZ as u32);
        let mut out = [[0.0; 4]; 1024];
        h.push(1.0, -1.0);
        for _ in 0..2 { h.push(0.0, 0.0); }
        h.read(3, true, &mut out);
        assert_eq!(out[1023], [0.0; 4]);
        for step in 0..6 {
            h.read(3, false, &mut out);
            assert_eq!(out[1023 - step / 3], [0.0, 1.0, -1.0, 0.0]);
            h.push(0.0, 0.0);
        }
    }

    #[test]
    fn peaks_survive_opposite_polarity_wrap_and_fractional_sample_counts() {
        for rate in [44100, 48000, 96000] {
            let mut h = History::new(rate);
            for _ in 0..rate * 20 { h.push(0.0, 0.0); }
            assert_eq!(h.written, (20 * HZ) as u64);
            h.push(1.2, -1.2);
            for _ in 1..rate { h.push(-0.3, 0.2); }
            let mut out = [[0.0; 4]; 256];
            h.read(1, false, &mut out);
            assert_eq!(out[0], [-0.3, 1.2, -1.2, 0.2]);
            assert_eq!(out[255], [-0.3, 0.0, 0.0, 0.2]);
            h.read(5, false, &mut out);
            assert_eq!(out[0], [0.0; 4]);
            // At 21 seconds four bins of the current 20-bin column are
            // incomplete. The transient sits at the start of column 205.
            assert_eq!(out[205][1], 1.2);
            h.clear();
            h.read(20, false, &mut out);
            assert!(out.iter().all(|p| *p == [0.0; 4]));
        }
    }
}
