//! The audio thread's side of a plugin. The engine works in interleaved stereo; plugins get
//! one buffer per channel, laid out here once for every format.

/// A MIDI message at a frame within the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub frame: u32,
    pub data: [u8; 3],
}

/// Where the project is in time at a block's first frame, for plugins that follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub tempo: f64,
    pub playing: bool,
    pub seconds: f64,
    /// Quarter notes from the start.
    pub beats: f64,
    pub ts_num: f64,
    pub ts_denom: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Transport { tempo: 120.0, playing: false, seconds: 0.0, beats: 0.0, ts_num: 4.0, ts_denom: 4.0 }
    }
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

/// Take a port's channels as the stereo output, doubling one, or pass `input` through when
/// the plugin gave nothing.
pub(crate) fn drain(bufs: Option<&[Box<[f32]>]>, input: [&[f32]; 2], output: [&mut [f32]; 2], frames: usize) {
    let [l, r] = output;
    let [a, b] = match bufs {
        Some([a, b, ..]) => [&a[..frames], &b[..frames]],
        Some([a]) => [&a[..frames]; 2],
        _ => input,
    };
    l.copy_from_slice(a);
    r.copy_from_slice(b);
}

/// Call into a plugin from the audio thread. Its own code may allocate, which the audio
/// thread's guard allows only here, so the host's side stays checked.
pub(crate) fn foreign<R>(call: impl FnOnce() -> R) -> R {
    assert_no_alloc::permit_alloc(call)
}

/// A format's raw calls on the audio thread.
pub(crate) trait Audio: Send {
    fn process(&mut self, io: Io, events: &[Event]);
    /// Whether the plugin has a sidechain input for a key.
    fn keyed(&self) -> bool {
        false
    }
    /// How many stereo output pairs the plugin has past its main one.
    fn extra_pairs(&self) -> usize {
        0
    }
    /// Channel `ch` of extra output pair `pair` from the block just processed.
    fn extra_out(&self, _pair: usize, _ch: usize) -> Option<&[f32]> {
        None
    }
    /// Called once on the audio thread before it lets the plugin go.
    fn stop(&mut self) {}
    /// Where the project is for the next block.
    fn transport(&mut self, _t: &Transport) {}
    /// The MIDI the last block sent on, for a plugin that passes MIDI along its chain.
    fn midi_out(&self) -> Option<&[Event]> {
        None
    }
    /// How long a block may take before it's passed over, for plugins in another process.
    fn set_patience(&mut self, _patience: std::time::Duration) {}
}

/// A running plugin, owned by the audio thread. Never allocates or locks.
pub struct Processor {
    audio: Box<dyn Audio>,
    input: [Box<[f32]>; 2],
    output: [Box<[f32]>; 2],
    key: [Box<[f32]>; 2],
    keyed: bool,
    /// Each extra output pair, interleaved, from the last call.
    extra: Vec<Box<[f32]>>,
    stopped: bool,
}

impl Processor {
    pub(crate) fn new(audio: Box<dyn Audio>, max_frames: usize) -> Self {
        let buf = || vec![0.0; max_frames].into_boxed_slice();
        let keyed = audio.keyed();
        let extra = (0..audio.extra_pairs()).map(|_| vec![0.0; max_frames * 2].into_boxed_slice()).collect();
        Processor { audio, input: [buf(), buf()], output: [buf(), buf()], key: [buf(), buf()], keyed, extra, stopped: false }
    }

    /// How many stereo output pairs the plugin has past its main one.
    pub fn extra_pairs(&self) -> usize {
        self.extra.len()
    }

    /// Extra output pair `pair`, 0 being the plugin's outputs 3 and 4, interleaved: the first
    /// `max_frames` of the last call.
    pub fn extra(&self, pair: usize) -> Option<&[f32]> {
        self.extra.get(pair).map(|b| &b[..])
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
            if n == 0 {
                for (p, out) in self.extra.iter_mut().enumerate() {
                    for ch in 0..2 {
                        let src = self.audio.extra_out(p, ch).or_else(|| self.audio.extra_out(p, 0));
                        for (i, f) in out.as_chunks_mut::<2>().0.iter_mut().take(frames).enumerate() {
                            f[ch] = src.and_then(|s| s.get(i)).copied().unwrap_or(0.0);
                        }
                    }
                }
            }
            for (i, f) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *f = [self.output[0][i], self.output[1][i]];
            }
        }
    }

    /// Tell the plugin where the project is before the next block.
    pub fn set_transport(&mut self, t: &Transport) {
        self.audio.transport(t);
    }

    /// The MIDI the plugin sent on in the last call, in place of what it was given, when it's
    /// one that passes MIDI along: what follows it in the chain hears this instead.
    pub fn midi_out(&self) -> Option<&[Event]> {
        if self.stopped { None } else { self.audio.midi_out() }
    }

    /// Stop processing, on the audio thread, before the processor is sent away to be dropped.
    /// How long a block may wait on a plugin in its own process before it's passed over dry,
    /// longer for renders than live playback.
    pub fn set_patience(&mut self, patience: std::time::Duration) {
        self.audio.set_patience(patience);
    }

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
