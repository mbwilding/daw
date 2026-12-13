//! One optional input tap, independent of monitoring, playback and recording.
use std::sync::atomic::{
    AtomicU32, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

const SIZE: usize = 131072;
pub(crate) struct Tap {
    channel: AtomicUsize,
    written: AtomicUsize,
    samples: Box<[AtomicU32]>,
}

impl Default for Tap {
    fn default() -> Self {
        Self { channel: AtomicUsize::new(usize::MAX), written: AtomicUsize::new(0), samples: (0..SIZE).map(|_| AtomicU32::new(0)).collect() }
    }
}

impl Tap {
    pub fn capture(&self, data: &[f32], channels: usize) {
        let ch = self.channel.load(Acquire);
        if ch >= channels {
            return;
        }
        let mut next = self.written.load(Relaxed);
        for frame in data.chunks_exact(channels) {
            self.samples[next % SIZE].store(frame[ch].to_bits(), Relaxed);
            next = next.wrapping_add(1);
        }
        self.written.store(next, Release);
    }
}

impl crate::Engine {
    pub fn tune_input(&self, input: Option<usize>) -> usize {
        let tap = &self.shared.tuner;
        tap.channel.store(input.unwrap_or(usize::MAX), Release);
        tap.written.load(Acquire)
    }

    /// Snapshot at most a third of a second since the selector last changed.
    pub fn tuner_samples(&self, from: usize) -> (usize, Vec<f32>) {
        let tap = &self.shared.tuner;
        let end = tap.written.load(Acquire);
        let count = end.saturating_sub(from).min(self.sample_rate() as usize / 3).min(SIZE / 2);
        (end, (end - count..end).map(|i| f32::from_bits(tap.samples[i % SIZE].load(Relaxed))).collect())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_selected_input_reaches_tuner_without_arming() {
        let (mut e, _p) = crate::Engine::offline(&Default::default(), 48000);
        let from = e.tune_input(Some(1));
        assert_no_alloc::assert_no_alloc(|| assert!(!e.offline_input(&[0.4, 0.2, 0.5, 0.3], 2, None)));
        assert_eq!(e.tuner_samples(from).1, vec![0.2, 0.3]);
        e.tune_input(None);
        assert!(!e.offline_input(&[0.2, 0.1], 2, None));
        assert_eq!(e.tuner_samples(from).0, 2);
    }
}
