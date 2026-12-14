//! Peak history on the analyzer worker. The audio callback only writes its existing stereo tap.
const HZ: usize = 1024;
// Keep one extra display column so the window can end on a fixed bucket boundary.
const CAPACITY: usize = 20 * HZ + 20;
type Peaks = [f32; 4];
type Energy = [[f32; 3]; 3]; // L, R, mono; low, mid, high

fn fractions([lo, mid, hi]: [f32; 3]) -> [f32; 2] {
    let sum = (lo + mid + hi).max(1e-18);
    [lo / sum, hi / sum]
}

pub(crate) struct History {
    bins: Box<[Peaks]>,
    stereo: Box<[[f32; 4]]>,
    bands: Box<[Energy]>,
    energy: Energy,
    coeff: [f32; 2],
    filters: [[f32; 2]; 2],
    tint: [f32; 2],
    stereo_head: usize,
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
        let coeff = [220.0, 3200.0].map(|hz| {
            let k = (std::f32::consts::PI * (hz / rate.max(1) as f32).min(0.45)).tan();
            k / (1.0 + k)
        });
        Self { coeff, filters: Default::default(), energy: Default::default(), tint: [0.0; 2],
            bands: vec![Energy::default(); CAPACITY].into_boxed_slice(), stereo: vec![[0.0; 4]; 4096].into_boxed_slice(), stereo_head: 0, mono: vec![[0.0; 2]; CAPACITY].into_boxed_slice(), sum: [0.0; 2], written: 0, bins: vec![[0.0; 4]; CAPACITY].into_boxed_slice(), next: 0, peak: [0.0; 4], phase: 0, rate: (rate as usize).max(HZ) }
    }

    pub fn clear(&mut self) {
        self.bands.fill(Energy::default());
        self.energy = Energy::default();
        self.filters = Default::default();
        self.tint = [0.0; 2];
        self.stereo.fill([0.0; 4]);
        self.stereo_head = 0;
        self.bins.fill([0.0; 4]);
        self.mono.fill([0.0; 2]);
        self.sum = [0.0; 2];
        self.written = 0;
        self.next = 0;
        self.phase = 0;
        self.peak = [0.0; 4];
    }

    pub fn push(&mut self, left: f32, right: f32) {
        // Complementary one-pole splits on the analyzer worker. Filtering
        // before summing keeps the mono display true to phase cancellation.
        let mut mono = [0.0; 3];
        for (ch, mut v) in [left, right].into_iter().enumerate() {
            for (k, m) in mono.iter_mut().enumerate() {
                let band = if k == 2 { v } else {
                    let state = &mut self.filters[ch][k];
                    let delta = (v - *state) * self.coeff[k];
                    let low = *state + delta;
                    *state = low + delta;
                    low
                };
                v -= band;
                self.energy[ch][k] += band * band;
                *m += 0.5 * band;
            }
        }
        for (e, m) in self.energy[2].iter_mut().zip(mono) { *e += m * m; }
        self.stereo[self.stereo_head] = [left, right, self.tint[0], self.tint[1]];
        self.stereo_head = (self.stereo_head + 1) % self.stereo.len();
        merge(&mut self.peak, [left, left, right, right]);
        let mid = (left + right) * 0.5;
        self.sum = [self.sum[0].min(mid), self.sum[1].max(mid)];
        self.phase += HZ;
        if self.phase >= self.rate {
            self.phase -= self.rate;
            self.bands[self.next] = self.energy;
            let next = fractions(std::array::from_fn(|k| self.energy[0][k] + self.energy[1][k]));
            for (v, n) in self.tint.iter_mut().zip(next) { *v += (n - *v) * 0.32; }
            self.energy = Energy::default();
            self.mono[self.next] = self.sum;
            self.sum = [0.0; 2];
            self.written += 1;
            self.bins[self.next] = self.peak;
            self.next = (self.next + 1) % CAPACITY;
            self.peak = [0.0; 4];
        }
    }

    /// Simultaneous pairs in time order. Peak bins lose the phase relationship.
    pub fn stereo(&self, out: &mut [[f32; 4]; 4096]) {
        let (start, end) = self.stereo.split_at(self.stereo_head);
        out[..end.len()].copy_from_slice(end);
        out[end.len()..].copy_from_slice(start);
    }

    pub fn read(&self, seconds: u8, mono: bool, out: &mut [Peaks], mut colors: Option<&mut [Peaks]>) {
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
            if let Some(color) = colors.as_deref_mut().and_then(|c| c.get_mut(i)) {
                let energy = |ch: usize| {
                    let mut bands = [0.0; 3];
                    for j in first..end.max(first + 1) {
                        for (v, e) in bands.iter_mut().zip(self.bands[j % CAPACITY][ch]) { *v += e; }
                    }
                    fractions(bands)
                };
                let [l, h] = energy(if mono { 2 } else { 0 });
                let [r, t] = if mono { [l, h] } else { energy(1) };
                *color = [l, h, r, t];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_follow_frequency_per_channel_and_cancel_in_mono() {
        let mut history = History::new(48000);
        let mut peaks = [[0.; 4]; 1];
        let mut colors = peaks;
        for i in 0..96000 {
            let t = i as f32 * std::f32::consts::TAU / 48000.;
            let bass = (60. * t).sin();
            let high = (10000. * t).sin();
            history.push(bass + high, -bass);
        }
        history.read(1, false, &mut peaks, Some(&mut colors));
        assert!(colors[0][2] > 0.85 && colors[0][1] > 0.40);
        history.read(1, true, &mut peaks, Some(&mut colors));
        assert!(colors[0][0] < 0.01 && colors[0][1] > 0.85);
    }

    #[test]
    fn stereo_trace_keeps_sample_pairs_through_wrap_and_reset() {
        let mut h = History::new(48000);
        for n in 0..5000 { h.push(n as f32, -(n as f32)); }
        let mut pairs = [[0.0; 4]; 4096];
        h.stereo(&mut pairs);
        assert_eq!(pairs[0][..2], [904., -904.]);
        assert_eq!(pairs[4095][..2], [4999., -4999.]);
        h.clear();
        h.stereo(&mut pairs);
        assert!(pairs.iter().all(|p| *p == [0.; 4]));
    }

    #[test]
    fn summed_waveform_cancels_opposite_polarity_and_scrolls_in_fixed_buckets() {
        let mut h = History::new(HZ as u32);
        let mut out = [[0.0; 4]; 1024];
        h.push(1.0, -1.0);
        for _ in 0..2 { h.push(0.0, 0.0); }
        h.read(3, true, &mut out, None);
        assert_eq!(out[1023], [0.0; 4]);
        for step in 0..6 {
            h.read(3, false, &mut out, None);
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
            h.read(1, false, &mut out, None);
            assert_eq!(out[0], [-0.3, 1.2, -1.2, 0.2]);
            assert_eq!(out[255], [-0.3, 0.0, 0.0, 0.2]);
            h.read(5, false, &mut out, None);
            assert_eq!(out[0], [0.0; 4]);
            // At 21 seconds four bins of the current 20-bin column are
            // incomplete. The transient sits at the start of column 205.
            assert_eq!(out[205][1], 1.2);
            h.clear();
            h.read(20, false, &mut out, None);
            assert!(out.iter().all(|p| *p == [0.0; 4]));
        }
    }
}
