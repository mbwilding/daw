//! The audio thread's side of a plugin. The engine works in interleaved pairs; plugins get
//! one buffer per channel, laid out here once for every format.

/// A MIDI message at a frame within the block. A SysEx message has status `0xF0`, and the
/// other two bytes say where its bytes, from `F0` to `F7`, start in the SysEx bytes that come
/// with the block: [`Event::sysex_start`] reads it and [`sysex_at`] finds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    /// Signed pitch in cents for glides beyond the MPE wheel. Zero uses raw MIDI.
    pub wide_cents: i16,
    pub frame: u32,
    pub data: [u8; 3],
}

impl Event {
    /// A SysEx message whose bytes start at `at` in the block's SysEx bytes.
    pub fn sysex(frame: u32, at: usize) -> Event {
        Event { wide_cents: 0, frame, data: [0xF0, at as u8, (at >> 8) as u8] }
    }

    /// Where a SysEx message's bytes start, when it is one.
    pub fn sysex_start(&self) -> Option<usize> {
        (self.data[0] == 0xF0).then(|| self.data[1] as usize | (self.data[2] as usize) << 8)
    }
}

/// MPE sets the member wheel before note-on. Native note expressions need a
/// voice first. Defer just the member controls for notes starting at this frame.
/// Preserve raw MIDI order and keep the audio path allocation-free.
pub(crate) fn native_events(events: &[Event], native: bool) -> impl Iterator<Item = &Event> {
    events.chunk_by(|a, b| a.frame == b.frame).flat_map(move |group| {
        let mut starting = 0u16;
        if native && group.len() > 1 {
            for e in group {
                if matches!(e.data, [0x91..=0x9f, _, 1..=127]) {
                    starting |= 1 << (e.data[0] & 15);
                }
            }
        }
        let defer = move |e: &Event| starting & (1 << (e.data[0] & 15)) != 0
            && matches!(e.data, [0xd1..=0xdf | 0xe1..=0xef, _, _] | [0xb1..=0xbf, 74, _]);
        group.iter().filter(move |e| !defer(e))
            .chain(group.iter().take(if starting == 0 { 0 } else { group.len() }).filter(move |e| defer(e)))
    })
}

#[test]
fn native_bends_follow_the_new_voice_without_changing_midi_order() {
    let group = [[0x81, 57, 0], [0xe1, 127, 127], [0x91, 60, 100]]
        .map(|data| Event { frame: 2, data, wide_cents: if data[0] == 0xe1 { 6000 } else { 0 } });
    assert!(native_events(&group, true).copied().eq([group[0], group[2], group[1]]));
    assert!(native_events(&group, false).copied().eq(group));
}

/// The SysEx message starting at `at` in `bytes`: up to and including its `F7`.
pub fn sysex_at(bytes: &[u8], at: usize) -> &[u8] {
    let rest = bytes.get(at..).unwrap_or(&[]);
    &rest[..rest.iter().position(|&b| b == 0xF7).map_or(rest.len(), |e| e + 1)]
}

/// Room for one block's SysEx bytes: as far as [`Event::sysex`] can point.
pub const SYSEX: usize = 1 << 16;

/// A parameter change at a frame within the next block, in the value the plugin's audio half
/// takes ([`AudioValue::of`] the value the project holds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamPoint {
    pub frame: u32,
    pub id: u32,
    pub value: f64,
}

/// The most parameter changes one block carries.
pub const MAX_POINTS: usize = 1024;

/// How a parameter's value as the project holds it becomes the value its plugin's audio half
/// takes, worked out on the main thread so the audio thread can do it without the plugin.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum AudioValue {
    /// The same value, as CLAP, VST2, AU and JS effects take.
    #[default]
    Plain,
    /// From 0 to 1 across the range, as VST3 takes: the value held at evenly spaced points from
    /// 0 to 1, read back between them, or snapped to the nearest when the parameter has steps.
    Normalized { at: Box<[f64]>, stepped: bool },
}

impl AudioValue {
    /// The points a [`AudioValue::Normalized`] keeps of `plain`, the value held at a point
    /// from 0 to 1: as few as describe it, two for a straight line.
    pub fn normalized(steps: u32, plain: impl Fn(f64) -> f64) -> AudioValue {
        let stepped = (1..=256).contains(&steps);
        let n = if stepped { steps as usize + 1 } else { 129 };
        let at: Vec<f64> = (0..n).map(|k| plain(k as f64 / (n - 1) as f64)).collect();
        let (a, b) = (at[0], at[n - 1]);
        let span = (b - a).abs().max(1e-12);
        let straight = !stepped && at.iter().enumerate().all(|(k, v)| (v - (a + (b - a) * k as f64 / (n - 1) as f64)).abs() <= span * 1e-6);
        AudioValue::Normalized { at: if straight { vec![a, b] } else { at }.into_boxed_slice(), stepped }
    }

    /// What the audio half takes for `plain`.
    pub fn of(&self, plain: f64) -> f64 {
        let AudioValue::Normalized { at, stepped } = self else { return plain };
        let n = at.len();
        if n < 2 {
            return 0.0;
        }
        let rising = at[n - 1] >= at[0];
        let k = at.partition_point(|&v| if rising { v < plain } else { v > plain });
        let t = match k {
            0 => 0.0,
            k if k >= n => (n - 1) as f64,
            k => {
                let (lo, hi) = (at[k - 1], at[k]);
                let f = if hi != lo { ((plain - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
                if *stepped { (k - 1) as f64 + f.round() } else { (k - 1) as f64 + f }
            }
        };
        t / (n - 1) as f64
    }
}

/// Active repeat range, ending just before the return to the start.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransportLoop {
    pub seconds: [f64; 2],
    pub beats: [f64; 2],
}

/// Where the project is in time at a block's first frame, for plugins that follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub tempo: f64,
    pub playing: bool,
    pub recording: bool,
    pub cycle: Option<TransportLoop>,
    pub seconds: f64,
    /// Quarter notes from the start.
    pub beats: f64,
    /// Zero-based measure index and the quarter note at its beginning.
    pub bar: i32,
    pub bar_start: f64,
    pub ts_num: f64,
    pub ts_denom: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Transport { tempo: 120.0, playing: false, recording: false, cycle: None, seconds: 0.0, beats: 0.0, bar: 0, bar_start: 0.0, ts_num: 4.0, ts_denom: 4.0 }
    }
}

/// The most MIDI events a plugin that passes MIDI along hands on from one call.
const MIDI_PASSED: usize = 1024;

/// The most channels a plugin's main bus is given, as many as a track carries.
pub const MAX_WIDTH: usize = daw_core::chans::MAX_CHANNELS as usize;

/// The widths to ask a plugin's main bus for, widest first: as many channels as the track
/// carries, then each even count below it down to stereo.
pub(crate) fn widths(channels: usize) -> impl Iterator<Item = usize> {
    (1..=channels.clamp(2, MAX_WIDTH) / 2).rev().map(|n| n * 2)
}

/// How many of a track's channels a main bus of `bus` channels takes: as many as both have,
/// and at least the stereo pair, which a mono bus mixes down and doubles.
pub(crate) fn width_of(bus: usize, channels: usize) -> usize {
    (bus.min(channels.clamp(2, MAX_WIDTH)) & !1).max(2)
}

/// One block for a format's audio half: a buffer per channel of the main bus in and out, and
/// the sidechain key when there is one.
pub(crate) struct Io<'a, 'b> {
    pub input: &'b [&'a [f32]],
    pub output: &'b mut [&'a mut [f32]],
    pub key: Option<[&'a [f32]; 2]>,
    pub frames: usize,
    /// Parameter changes within the block, in frame order, after those from the main thread.
    pub params: &'b [ParamPoint],
}

/// Put a signal in a port's channels: each channel its own, both of a pair mixed down for a
/// mono port, and silence for channels the signal lacks or with no signal at all.
pub(crate) fn fill<S: AsRef<[f32]>>(bufs: &mut [Box<[f32]>], src: Option<&[S]>, frames: usize) {
    match (src, bufs) {
        (_, []) => {}
        (Some([l, r, ..]), [mono]) => mono[..frames].iter_mut().zip(l.as_ref().iter().zip(r.as_ref())).for_each(|(s, (l, r))| *s = 0.5 * (l + r)),
        (src, bufs) => {
            let src = src.unwrap_or(&[]);
            for (c, b) in bufs.iter_mut().enumerate() {
                match src.get(c) {
                    Some(x) => b[..frames].copy_from_slice(&x.as_ref()[..frames]),
                    None => b[..frames].fill(0.0),
                }
            }
        }
    }
}

/// Take a port's channels as the output, doubling a mono one, and pass `input` through for
/// channels the port lacks or when the plugin gave nothing.
pub(crate) fn drain(bufs: Option<&[Box<[f32]>]>, input: &[&[f32]], output: &mut [&mut [f32]], frames: usize) {
    for (c, out) in output.iter_mut().enumerate() {
        let src: &[f32] = match bufs {
            Some([mono]) if c < 2 => mono,
            Some(b) if c < b.len() => &b[c],
            _ => input[c],
        };
        out[..frames].copy_from_slice(&src[..frames]);
    }
}

/// Call into a plugin from the audio thread. Its own code may allocate, which the audio
/// thread's guard allows only here, so the host's side stays checked.
pub(crate) fn foreign<R>(call: impl FnOnce() -> R) -> R {
    assert_no_alloc::permit_alloc(call)
}

/// A format's raw calls on the audio thread.
pub(crate) trait Audio: Send {
    fn process(&mut self, io: Io, events: &[Event]);
    /// How many channels of the track the main bus takes, as it was negotiated.
    fn width(&self) -> usize {
        2
    }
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
    /// The SysEx bytes the next block's events point into, for a plugin that takes SysEx,
    /// which says so by returning true. Plugins that don't never see SysEx events.
    fn sysex_in(&mut self, _bytes: &[u8]) -> bool {
        false
    }
    /// The SysEx bytes the last block's [`Audio::midi_out`] points into.
    fn sysex_out(&self) -> &[u8] {
        &[]
    }
    /// How long a block may take before it's passed over, for plugins in another process.
    fn set_patience(&mut self, _patience: std::time::Duration) {}
}

/// Where a block's sidechain key comes from: nowhere, interleaved stereo as long as the
/// block, or one of the track's own pairs past 1/2 that is handed in with it.
#[derive(Clone, Copy, Debug)]
pub enum Key<'a> {
    None,
    Stereo(&'a [f32]),
    Pair(usize),
}

/// A running plugin, owned by the audio thread. Never allocates or locks.
pub struct Processor {
    audio: Box<dyn Audio>,
    input: Box<[Box<[f32]>]>,
    output: Box<[Box<[f32]>]>,
    key: [Box<[f32]>; 2],
    keyed: bool,
    /// Each extra output pair, interleaved, from the last call.
    extra: Vec<Box<[f32]>>,
    /// What a plugin that passes MIDI along sent over the whole of the last call, and how much,
    /// with the SysEx bytes it points into.
    midi: Option<(Box<[Event]>, usize)>,
    sysex: Option<(Box<[u8]>, usize)>,
    /// Room to leave SysEx out of the events for a plugin that doesn't take it.
    plain: Box<[Event]>,
    takes_sysex: bool,
    /// Parameter changes for the next call, by frame, and how many.
    points: Box<[ParamPoint]>,
    scheduled: usize,
    // Some VST3 processors apply the last queue value to the entire call.
    step_frames: Vec<u32>,
    split_events: Box<[Event]>,
    rate: f64,
    transport: Option<Transport>,
    stopped: bool,
    /// Held while the processor lives, so the plugin knows when it may stop and start again.
    _alive: std::sync::Arc<()>,
}

/// Lanes arrive one at a time, already ordered within each lane. Preserve the
/// arrival order of simultaneous events without shifting the queue on every
/// insertion or allocating scratch storage for a stable sort.
fn order_points(points: &mut [ParamPoint]) {
    if points.is_sorted_by_key(|p| p.frame) { return }
    const { assert!(MAX_POINTS <= u16::MAX as usize) }
    let mut indices = [0u16; MAX_POINTS];
    let order = &mut indices[..points.len()];
    for (i, slot) in order.iter_mut().enumerate() { *slot = i as u16; }
    order.sort_unstable_by_key(|&i| (points[i as usize].frame, i));
    // Each entry is the source for that destination. Follow each cycle once.
    for i in 0..order.len() {
        if order[i] as usize == i { continue }
        let first = points[i];
        let mut dst = i;
        loop {
            let src = order[dst] as usize;
            order[dst] = dst as u16;
            if src == i { break }
            points[dst] = points[src];
            dst = src;
        }
        points[dst] = first;
    }
}

impl Processor {
    pub(crate) fn new(audio: Box<dyn Audio>, max_frames: usize, rate: f64, vst3: bool, alive: std::sync::Arc<()>) -> Self {
        let buf = || vec![0.0; max_frames].into_boxed_slice();
        let keyed = audio.keyed();
        let width = audio.width().clamp(2, MAX_WIDTH);
        let extra = (0..audio.extra_pairs()).map(|_| vec![0.0; max_frames * 2].into_boxed_slice()).collect();
        let mut audio = audio;
        let events = || vec![Event { wide_cents: 0, frame: 0, data: [0; 3] }; MIDI_PASSED].into_boxed_slice();
        let midi = audio.midi_out().map(|_| (events(), 0));
        let takes_sysex = audio.sysex_in(&[]);
        let sysex = midi.as_ref().map(|_| (vec![0; SYSEX].into_boxed_slice(), 0));
        Processor { audio, input: (0..width).map(|_| buf()).collect(), output: (0..width).map(|_| buf()).collect(), key: [buf(), buf()], keyed, extra, midi, sysex, plain: events(), takes_sysex, points: vec![ParamPoint { frame: 0, id: 0, value: 0.0 }; MAX_POINTS].into_boxed_slice(), scheduled: 0,
            step_frames: Vec::with_capacity(if vst3 { MAX_POINTS } else { 0 }),
            split_events: if vst3 { events() } else { Box::default() },
            transport: None, rate, stopped: false, _alive: alive }
    }

    /// How many of the track's channels the plugin takes: 2 for stereo, more for a main bus
    /// as wide as the track.
    pub fn width(&self) -> usize {
        self.input.len()
    }

    /// How many stereo output pairs the plugin has past its main bus.
    pub fn extra_pairs(&self) -> usize {
        self.extra.len()
    }

    /// Extra output pair `pair`, 0 being the first output past the main bus, interleaved: the
    /// first `max_frames` of the last call.
    pub fn extra(&self, pair: usize) -> Option<&[f32]> {
        self.extra.get(pair).map(|b| &b[..])
    }

    /// Change a parameter at a frame of the next call, at the rate the plugin runs. Returns
    /// false when the call has as many changes as it can take.
    pub fn schedule(&mut self, point: ParamPoint) -> bool {
        if self.scheduled >= self.points.len() {
            return false;
        }
        self.points[self.scheduled] = point;
        self.scheduled += 1;
        true
    }

    /// Keep discontinuities out of earlier audio even for block-rate VST3s.
    /// Ordinary ramp points still share the same processing call.
    pub fn schedule_step(&mut self, point: ParamPoint) -> bool {
        if !self.schedule(point) { return false }
        if point.frame > 0 && !self.split_events.is_empty()
            && let Err(at) = self.step_frames.binary_search(&point.frame) {
            // At most one entry per scheduled point, preallocated at activation.
            self.step_frames.insert(at, point.frame);
        }
        true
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
        self.process_wide::<&mut [f32]>(buf, &mut [], events, key.map_or(Key::None, Key::Stereo));
    }

    /// Run the plugin in place over a track's channels: `buf` is pair 1/2 and `pairs` the
    /// pairs past it, each interleaved and at least as long as `buf`. Pairs past the plugin's
    /// width are left as they are, and so are its channels past the pairs given.
    pub fn process_wide<P: AsMut<[f32]> + AsRef<[f32]>>(&mut self, buf: &mut [f32], pairs: &mut [P], events: &[Event], key: Key) {
        self.process_with_sysex(buf, pairs, events, &[], key);
    }

    /// [`Self::process_wide`] with the SysEx bytes `events` point into. A plugin that doesn't
    /// take SysEx hears the rest.
    pub fn process_with_sysex<P: AsMut<[f32]> + AsRef<[f32]>>(&mut self, buf: &mut [f32], pairs: &mut [P], events: &[Event], sysex: &[u8], key: Key) {
        self.process_timed(buf, pairs, events, sysex, key, None);
    }

    /// Use the caller's timeline at the start of each processing call, including
    /// internal splits. Offsets are in frames at the plug-in's sample rate.
    pub fn process_timed<P: AsMut<[f32]> + AsRef<[f32]>>(&mut self, buf: &mut [f32], pairs: &mut [P], events: &[Event], sysex: &[u8], key: Key, clock: Option<&dyn Fn(usize) -> Transport>) {
        crate::threads::mark_audio();
        let points = std::mem::replace(&mut self.scheduled, 0);
        if self.stopped {
            self.step_frames.clear();
            return;
        }
        order_points(&mut self.points[..points]);
        let max = self.input[0].len();
        let all = self.input.len();
        let width = all.min(2 + 2 * pairs.len());
        let key = match key {
            Key::Stereo(k) if k.len() >= buf.len() => Some((k, None)),
            Key::Pair(p) if p < pairs.len() => Some((&[][..], Some(p))),
            _ => None,
        }
        .filter(|_| self.keyed);
        let mut events = events;
        if self.takes_sysex {
            self.audio.sysex_in(sysex);
        } else if events.iter().any(|e| e.sysex_start().is_some()) {
            let mut n = 0;
            for e in events.iter().filter(|e| e.sysex_start().is_none()).take(self.plain.len()) {
                self.plain[n] = *e;
                n += 1;
            }
            events = &self.plain[..n];
        }
        if let Some((_, len)) = &mut self.midi {
            *len = 0;
        }
        if let Some((_, len)) = &mut self.sysex {
            *len = 0;
        }
        let mut next_point = 0;
        let mut offset = 0;
        let mut cuts = self.step_frames.iter().copied().peekable();
        // A dense step lane should not rescan the entire MIDI block per step.
        let ordered = !self.step_frames.is_empty() && events.is_sorted_by_key(|e| e.frame);
        while offset < buf.len() / 2 {
            let start = offset as u32;
            let limit = (offset / max + 1) * max;
            let mut end = limit.min(buf.len() / 2);
            if let Some(&cut) = cuts.peek() && cut as usize <= end {
                end = cut as usize;
                cuts.next();
            }
            let frames = end - offset;
            let at = offset * 2..end * 2;
            let chunk = &mut buf[at.clone()];
            if let Some(at) = clock {
                self.audio.transport(&at(offset));
            } else if offset != 0 && let Some(mut t) = self.transport {
                if t.playing {
                    let elapsed = offset as f64 / self.rate;
                    t.seconds += elapsed;
                    t.beats += elapsed * t.tempo / 60.0;
                }
                self.audio.transport(&t);
            }
            let first_point = next_point;
            while next_point < points && self.points[next_point].frame < start + frames as u32 {
                self.points[next_point].frame -= start;
                next_point += 1;
            }
            for c in 0..width {
                let src: &[f32] = if c < 2 { chunk } else { &pairs[c / 2 - 1].as_ref()[at.clone()] };
                for (d, f) in self.input[c].iter_mut().zip(src.as_chunks::<2>().0) {
                    *d = f[c & 1];
                }
            }
            for b in &mut self.input[width..] {
                b[..frames].fill(0.0);
            }
            if let Some((k, own)) = key {
                let k = match own {
                    Some(p) => &pairs[p].as_ref()[at.clone()],
                    None => &k[at.clone()],
                };
                for (i, f) in k.as_chunks::<2>().0.iter().enumerate() {
                    self.key[0][i] = f[0];
                    self.key[1][i] = f[1];
                }
            }
            let ins: [&[f32]; MAX_WIDTH] = std::array::from_fn(|c| self.input.get(c).map_or(&[][..], |b| &b[..frames]));
            let mut outs = self.output.iter_mut();
            let mut outs: [&mut [f32]; MAX_WIDTH] = std::array::from_fn(|_| outs.next().map_or(Default::default(), |b| &mut b[..frames]));
            let io = Io { input: &ins[..all], output: &mut outs[..all], key: key.map(|_| [&self.key[0][..frames], &self.key[1][..frames]]), frames, params: &self.points[first_point..next_point] };
            let local = if offset >= max {
                &[][..]
            } else if self.step_frames.is_empty() {
                events
            } else {
                let pending = if ordered {
                    let take = events.partition_point(|e| e.frame < end as u32);
                    let (current, rest) = events.split_at(take);
                    events = rest;
                    current
                } else {
                    events
                };
                let mut used = 0;
                for e in pending.iter().filter(|e| e.frame >= start && e.frame < end as u32).take(self.split_events.len()) {
                    self.split_events[used] = Event { frame: e.frame - start, ..*e };
                    used += 1;
                }
                &self.split_events[..used]
            };
            self.audio.process(io, local);
            if let (Some((kept, len)), Some(out)) = (&mut self.midi, self.audio.midi_out()) {
                let from = self.audio.sysex_out();
                for e in out.iter() {
                    if *len >= kept.len() {
                        break;
                    }
                    let frame = e.frame + start;
                    kept[*len] = match (e.sysex_start(), &mut self.sysex) {
                        (None, _) => Event { wide_cents: e.wide_cents, frame, data: e.data },
                        (Some(at), Some((bytes, used))) => {
                            let msg = sysex_at(from, at);
                            if msg.is_empty() || *used + msg.len() > bytes.len() {
                                continue;
                            }
                            bytes[*used..*used + msg.len()].copy_from_slice(msg);
                            *used += msg.len();
                            Event::sysex(frame, *used - msg.len())
                        }
                        (Some(_), None) => continue,
                    };
                    *len += 1;
                }
            }
            if offset < max {
                for (p, out) in self.extra.iter_mut().enumerate() {
                    for ch in 0..2 {
                        let src = self.audio.extra_out(p, ch).or_else(|| self.audio.extra_out(p, 0));
                        for (i, f) in out[at.clone()].as_chunks_mut::<2>().0.iter_mut().enumerate() {
                            f[ch] = src.and_then(|s| s.get(i)).copied().unwrap_or(0.0);
                        }
                    }
                }
            }
            for c in 0..width {
                let dst: &mut [f32] = if c < 2 { &mut *chunk } else { &mut pairs[c / 2 - 1].as_mut()[at.clone()] };
                for (f, s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(&self.output[c][..frames]) {
                    f[c & 1] = *s;
                }
            }
            offset = end;
        }
        self.step_frames.clear();
    }

    /// Tell the plugin where the project is before the next block.
    pub fn set_transport(&mut self, t: &Transport) {
        self.transport = Some(*t);
        self.audio.transport(t);
    }

    /// Whether downstream effects can receive MIDI generated by this instance.
    pub fn sends_midi(&self) -> bool {
        self.midi.is_some()
    }

    /// The MIDI the plugin sent on in the last call, in place of what it was given, when it's
    /// one that passes MIDI along: what follows it in the chain hears this instead.
    pub fn midi_out(&self) -> Option<&[Event]> {
        self.midi.as_ref().filter(|_| !self.stopped).map(|(e, n)| &e[..*n])
    }

    /// The SysEx bytes the events of [`Self::midi_out`] point into.
    pub fn sysex_out(&self) -> &[u8] {
        self.sysex.as_ref().map_or(&[], |(b, n)| &b[..*n])
    }

    /// How long a block may wait on a plugin in its own process before it's passed over dry,
    /// longer for renders than live playback.
    pub fn set_patience(&mut self, patience: std::time::Duration) {
        self.audio.set_patience(patience);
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

#[cfg(test)]
mod tests {
    use super::*;

    // A deliberately block-rate processor. The last parameter wins for the
    // entire call, even if the host passed a sample offset.
    #[derive(Default)]
    struct BlockGain {
        gain: f32,
        clock: Transport,
        sent: Vec<Event>,
        extra: [f32; 16],
    }

    impl Audio for BlockGain {
        fn keyed(&self) -> bool { true }
        fn transport(&mut self, t: &Transport) { self.clock = *t; }
        fn extra_pairs(&self) -> usize { 1 }
        fn extra_out(&self, _: usize, _: usize) -> Option<&[f32]> { Some(&self.extra) }
        fn midi_out(&self) -> Option<&[Event]> { Some(&self.sent) }

        fn process(&mut self, io: Io, events: &[Event]) {
            let start = io.input[0][0] as usize;
            assert_eq!(self.clock.seconds * 1024.0, start as f64);
            assert_eq!(self.clock.beats * 512.0, start as f64);
            for p in io.params {
                assert!((p.frame as usize) < io.frames);
                self.gain = p.value as f32;
            }
            self.sent.clear();
            for e in events {
                assert!((e.frame as usize) < io.frames);
                self.sent.push(*e);
            }
            for i in 0..io.frames {
                io.output[0][i] = self.gain;
                io.output[1][i] = io.key.unwrap()[1][i];
                self.extra[i] = self.gain;
            }
        }
    }

    #[test]
    fn interleaved_automation_is_stable_at_capacity_without_allocating() {
        for n in [0, 1, 3, 33, 257, MAX_POINTS] {
            let mut changes: Vec<_> = (0..n).map(|i| ParamPoint {
                frame: ((i * 73) % 113) as u32,
                id: (i / 33) as u32,
                value: i as f64,
            }).collect();
            let mut expected = changes.clone();
            expected.sort_by_key(|p| p.frame);
            assert_no_alloc::assert_no_alloc(|| order_points(&mut changes));
            assert_eq!(changes, expected);
        }
    }

    #[test]
    fn steps_split_only_the_affected_plugin_and_rebase_each_stream() {
        let fx = BlockGain { sent: Vec::with_capacity(4), ..Default::default() };
        let mut p = Processor::new(Box::new(fx), 16, 1024.0, true, Default::default());
        p.set_transport(&Transport { playing: true, ..Default::default() });
        let mut buf = std::array::from_fn::<_, 32, _>(|i| (i / 2) as f32);
        let key = buf;
        let events = [0, 4, 5, 15].map(|frame| Event { wide_cents: 0, frame, data: [0x90, 60, 50] });
        assert_no_alloc::assert_no_alloc(|| {
            for (frame, value) in [(12, 3.0), (5, 2.0), (5, 2.0), (0, 1.0)] {
                assert!(p.schedule_step(ParamPoint { frame, id: 0, value }));
            }
            p.process_keyed(&mut buf, &events, Some(&key));
        });
        for i in 0..16 {
            let gain = if i < 5 { 1.0 } else if i < 12 { 2.0 } else { 3.0 };
            assert_eq!(buf[i * 2], gain);
            assert_eq!(buf[i * 2 + 1], i as f32);
            assert_eq!(p.extra(0).unwrap()[i * 2], gain);
        }
        assert_eq!(p.midi_out().unwrap().iter().map(|e| e.frame).collect::<Vec<_>>(), [0, 4, 5, 15]);
        assert!(p.step_frames.is_empty());
    }
}
