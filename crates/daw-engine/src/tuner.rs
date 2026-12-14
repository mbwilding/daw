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
    /// A live tuner insert at this FX slot. Slots without a stable routing ID use their index.
    pub fn insert_tuner(&self, owner: Option<daw_core::TrackId>, id: u32, slot: usize) -> Option<&std::sync::Arc<daw_dsp::pitch::Tap>> {
        self.places.tuner(owner, id, slot)
    }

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
    fn insert_tuners_hear_their_own_position_without_changing_a_sample_or_allocating() {
        use daw_core::{Builtin, FxSlot, Project, fx::Tone};
        let mut project = Project { metronome: false, ..Default::default() };
        let mut track = project.new_track();
        let id = track.id;
        let tone = |freq| FxSlot::builtin(Builtin::Tone(Tone { freq, replace: true, ..Default::default() }));
        track.fx = vec![tone(55.), tone(220.)];
        project.tracks.push(track);
        let (mut reference, mut dry) = crate::Engine::offline(&project, 48000);
        project.tracks[0].fx.insert(1, FxSlot::builtin(Builtin::Tuner));
        project.tracks[0].fx.push(FxSlot::builtin(Builtin::Tuner));
        project.master.fx.push(FxSlot::builtin(Builtin::Tuner));
        let (mut e, mut proc) = crate::Engine::offline(&project, 48000);
        let first = e.insert_tuner(Some(id), 0, 1).unwrap().listen();
        let second = e.insert_tuner(Some(id), 0, 3).unwrap().listen();
        let master = e.insert_tuner(None, 0, 0).unwrap().listen();
        assert_eq!(e.latency(), reference.latency());
        reference.play();
        e.play();
        for _ in 0..80 {
            let mut expected = [0.; 512];
            let mut output = [0.; 512];
            dry.process(&mut expected, 2);
            assert_no_alloc::assert_no_alloc(|| proc.process(&mut output, 2));
            assert_eq!(output, expected);
        }
        for (source, hz) in [(&first, 55.), (&second, 220.), (&master, 220.)] {
            let (_, samples) = source.samples(0);
            let pitch = daw_dsp::pitch::tuner(&samples, source.rate()).unwrap();
            assert!((pitch - hz).abs() < 0.1, "{pitch} Hz instead of {hz}");
        }
        project.tracks[0].fx[1].bypass = true;
        project.master.fx_bypass = true;
        e.sync(&project, |_| None);
        assert!(e.insert_tuner(Some(id), 0, 1).is_none());
        assert!(e.insert_tuner(None, 0, 0).is_none());
        let still_live = e.insert_tuner(Some(id), 0, 3).unwrap().listen();
        let old = first.end();
        assert_no_alloc::assert_no_alloc(|| proc.process(&mut [0.; 512], 2));
        assert_eq!(first.end(), old);
        assert_eq!(still_live.end(), 256);
    }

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
