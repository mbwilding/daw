//! Peak history on the analyzer worker. The audio callback only writes its existing stereo tap.
const HZ: usize = 500;
const CAPACITY: usize = 20 * HZ;
type Peaks = [f32; 4];

pub(crate) struct History {
    bins: Box<[Peaks]>,
    next: usize,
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
        Self { bins: vec![[0.0; 4]; CAPACITY].into_boxed_slice(), next: 0, peak: [0.0; 4], phase: 0, rate: (rate as usize).max(HZ) }
    }

    pub fn clear(&mut self) {
        self.bins.fill([0.0; 4]);
        self.next = 0;
        self.phase = 0;
        self.peak = [0.0; 4];
    }

    pub fn push(&mut self, left: f32, right: f32) {
        merge(&mut self.peak, [left, left, right, right]);
        self.phase += HZ;
        if self.phase >= self.rate {
            self.phase -= self.rate;
            self.bins[self.next] = self.peak;
            self.next = (self.next + 1) % CAPACITY;
            self.peak = [0.0; 4];
        }
    }

    pub fn read(&self, seconds: u8, out: &mut [Peaks]) {
        let count = usize::from(seconds.clamp(1, 20)) * HZ;
        let start = self.next + CAPACITY - count;
        let width = out.len();
        for (i, peak) in out.iter_mut().enumerate() {
            let first = start + i * count / width;
            let end = start + (i + 1) * count / width;
            *peak = self.bins[first % CAPACITY];
            for j in first + 1..end { merge(peak, self.bins[j % CAPACITY]); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_survive_opposite_polarity_wrap_and_fractional_sample_counts() {
        for rate in [44100, 48000, 96000] {
            let mut h = History::new(rate);
            for _ in 0..rate * 20 { h.push(0.0, 0.0); }
            assert_eq!(h.next, 0);
            h.push(1.2, -1.2);
            for _ in 1..rate { h.push(-0.3, 0.2); }
            let mut out = [[0.0; 4]; 256];
            h.read(1, &mut out);
            assert_eq!(out[0], [-0.3, 1.2, -1.2, 0.2]);
            assert_eq!(out[255], [-0.3, 0.0, 0.0, 0.2]);
            h.read(5, &mut out);
            assert_eq!(out[0], [0.0; 4]);
            assert_eq!(out[204][1], 1.2);
            h.clear();
            h.read(20, &mut out);
            assert!(out.iter().all(|p| *p == [0.0; 4]));
        }
    }
}
