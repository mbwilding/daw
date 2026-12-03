//! The audio thread's side of a plugin. The engine works in interleaved stereo; plugins get
//! one buffer per channel, laid out here once for every format.

/// A MIDI message at a frame within the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub frame: u32,
    pub data: [u8; 3],
}

/// One block for a format's audio half: a buffer per channel in and out.
pub(crate) struct Io<'a> {
    pub input: [&'a [f32]; 2],
    pub output: [&'a mut [f32]; 2],
    pub frames: usize,
}

/// A format's raw calls on the audio thread.
pub(crate) trait Audio: Send {
    fn process(&mut self, io: Io, events: &[Event]);
    /// Called once on the audio thread before it lets the plugin go.
    fn stop(&mut self) {}
}

/// A running plugin, owned by the audio thread. Never allocates or locks.
pub struct Processor {
    audio: Box<dyn Audio>,
    input: [Box<[f32]>; 2],
    output: [Box<[f32]>; 2],
    stopped: bool,
}

impl Processor {
    pub(crate) fn new(audio: Box<dyn Audio>, max_frames: usize) -> Self {
        let buf = || vec![0.0; max_frames].into_boxed_slice();
        Processor { audio, input: [buf(), buf()], output: [buf(), buf()], stopped: false }
    }

    /// Run the plugin over interleaved stereo in place. Events past the first block of
    /// `max_frames` are dropped.
    pub fn process(&mut self, buf: &mut [f32], events: &[Event]) {
        crate::threads::mark_audio();
        if self.stopped {
            return;
        }
        let max = self.input[0].len();
        let mut events = events;
        for chunk in buf.chunks_mut(max * 2) {
            let frames = chunk.len() / 2;
            for (i, f) in chunk.as_chunks::<2>().0.iter().enumerate() {
                self.input[0][i] = f[0];
                self.input[1][i] = f[1];
            }
            let [l, r] = &mut self.output;
            let io = Io { input: [&self.input[0][..frames], &self.input[1][..frames]], output: [&mut l[..frames], &mut r[..frames]], frames };
            self.audio.process(io, events);
            events = &[];
            for (i, f) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *f = [self.output[0][i], self.output[1][i]];
            }
        }
    }

    /// Stop processing, on the audio thread, before the processor is sent away to be dropped.
    pub fn stop(&mut self) {
        if !std::mem::replace(&mut self.stopped, true) {
            self.audio.stop();
        }
    }
}

impl Drop for Processor {
    fn drop(&mut self) {
        self.stop();
    }
}
