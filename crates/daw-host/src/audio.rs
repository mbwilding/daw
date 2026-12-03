//! The audio thread's side of a plugin. The engine works in interleaved stereo; plugins get
//! one buffer per channel, laid out here once for every format.

/// A MIDI message at a frame within the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub frame: u32,
    pub data: [u8; 3],
}

/// One block for a format's audio half: a buffer per channel in and out, and the sidechain
/// key when there is one.
pub(crate) struct Io<'a> {
    pub input: [&'a [f32]; 2],
    pub output: [&'a mut [f32]; 2],
    pub key: Option<[&'a [f32]; 2]>,
    pub frames: usize,
}

/// Put a stereo signal in a port's channels, mixed down for one, or silence without one.
pub(crate) fn fill(bufs: &mut [Box<[f32]>], src: Option<[&[f32]; 2]>, frames: usize) {
    match (src, bufs) {
        (_, []) => {}
        (Some([l, r]), [mono]) => mono[..frames].iter_mut().enumerate().for_each(|(i, s)| *s = 0.5 * (l[i] + r[i])),
        (Some([l, r]), [a, b, ..]) => {
            a[..frames].copy_from_slice(l);
            b[..frames].copy_from_slice(r);
        }
        (None, bufs) => bufs.iter_mut().for_each(|b| b[..frames].fill(0.0)),
    }
}

/// A format's raw calls on the audio thread.
pub(crate) trait Audio: Send {
    fn process(&mut self, io: Io, events: &[Event]);
    /// Whether the plugin has a sidechain input for a key.
    fn keyed(&self) -> bool {
        false
    }
    /// Called once on the audio thread before it lets the plugin go.
    fn stop(&mut self) {}
}

/// A running plugin, owned by the audio thread. Never allocates or locks.
pub struct Processor {
    audio: Box<dyn Audio>,
    input: [Box<[f32]>; 2],
    output: [Box<[f32]>; 2],
    key: [Box<[f32]>; 2],
    keyed: bool,
    stopped: bool,
}

impl Processor {
    pub(crate) fn new(audio: Box<dyn Audio>, max_frames: usize) -> Self {
        let buf = || vec![0.0; max_frames].into_boxed_slice();
        let keyed = audio.keyed();
        Processor { audio, input: [buf(), buf()], output: [buf(), buf()], key: [buf(), buf()], keyed, stopped: false }
    }

    /// Whether the plugin takes a sidechain key.
    pub fn keyed(&self) -> bool {
        self.keyed
    }

    /// Run the plugin over interleaved stereo in place. Events past the first block of
    /// `max_frames` are dropped.
    pub fn process(&mut self, buf: &mut [f32], events: &[Event]) {
        self.process_keyed(buf, events, None);
    }

    /// [`Self::process`] with an interleaved stereo key as long as `buf` for its sidechain.
    pub fn process_keyed(&mut self, buf: &mut [f32], events: &[Event], key: Option<&[f32]>) {
        crate::threads::mark_audio();
        if self.stopped {
            return;
        }
        let max = self.input[0].len();
        let key = key.filter(|k| self.keyed && k.len() >= buf.len());
        let mut events = events;
        for (n, chunk) in buf.chunks_mut(max * 2).enumerate() {
            let frames = chunk.len() / 2;
            for (i, f) in chunk.as_chunks::<2>().0.iter().enumerate() {
                self.input[0][i] = f[0];
                self.input[1][i] = f[1];
            }
            if let Some(k) = key {
                for (i, f) in k[n * max * 2..][..frames * 2].as_chunks::<2>().0.iter().enumerate() {
                    self.key[0][i] = f[0];
                    self.key[1][i] = f[1];
                }
            }
            let [l, r] = &mut self.output;
            let io = Io {
                input: [&self.input[0][..frames], &self.input[1][..frames]],
                output: [&mut l[..frames], &mut r[..frames]],
                key: key.map(|_| [&self.key[0][..frames], &self.key[1][..frames]]),
                frames,
            };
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
