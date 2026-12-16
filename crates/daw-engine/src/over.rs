//! Effects run at a multiple of the project's rate, as the FX oversampling: what reaches
//! one is raised to the higher rate through the half band filters the Filter's High quality
//! uses, it works there, and what it gives comes back down. A whole chain or container goes up
//! once around all its effects ([`Span`]), each of them working on the raised sound. Everything
//! is made off the audio thread, which only fills and reads it.

use crate::graph::{Buffer, Delay, EVENTS, MAX_BLOCK, Stage};
use daw_core::FxSlot;
use daw_core::fx::Oversampling;
use daw_dsp::oversample::Oversampler;
use daw_host::Event;

pub struct Over {
    /// How many times the project's rate the effect runs at.
    factor: usize,
    /// How far its sound is raised here: `factor`, or what's left inside a span.
    step: usize,
    /// One for each channel pair it works on at `step`, pair 1/2 first; none at 1.
    pairs: Box<[Oversampler]>,
    /// Each pair at the effect's rate, interleaved.
    high: Box<[Box<[f32]>]>,
    key: Oversampler,
    key_high: Box<[f32]>,
    events: Box<[Event]>,
    /// Frames at the effect's rate its output is held back, so the whole delay comes to whole
    /// frames at the rate its sound comes in at, with a line for each pair to hold it.
    pad: usize,
    pads: Box<[Delay]>,
    /// Its plugin's extra output pairs brought down to the project's rate, each with its
    /// oversampler.
    extra: Box<[(Oversampler, Buffer)]>,
}

/// A block raised to the higher rate, for the effect to work on in place.
pub struct High<'a> {
    pub buf: &'a mut [f32],
    pub pairs: &'a mut [Box<[f32]>],
    pub key: Option<&'a [f32]>,
    pub events: &'a [Event],
}

fn delay(frames: usize) -> Delay {
    let mut d = Delay::frames(frames);
    d.set_len(frames);
    d
}

fn room(len: usize) -> Box<[f32]> {
    vec![0.0; len].into_boxed_slice()
}

impl Over {
    /// Running at `factor` times the rate over `pairs` channel pairs, or none at 1.
    pub fn new(factor: usize, pairs: usize) -> Option<Box<Over>> {
        (factor > 1).then(|| Over::make(factor, factor, pairs))
    }

    /// Running at `factor` times the project's rate inside a span already raised `span` times:
    /// its sound goes the rest of the way, while its key and MIDI come from the project's rate.
    pub fn inside(span: usize, factor: usize, pairs: usize) -> Box<Over> {
        Over::make(factor.max(span), (factor / span).max(1), pairs)
    }

    fn make(factor: usize, step: usize, pairs: usize) -> Box<Over> {
        let pairs = if step > 1 { pairs.max(1) } else { 0 };
        Box::new(Over {
            factor,
            step,
            pairs: (0..pairs).map(|_| Oversampler::new(step)).collect(),
            high: (0..pairs).map(|_| room(MAX_BLOCK * 2 * factor)).collect(),
            key: Oversampler::new(factor),
            key_high: room(MAX_BLOCK * 2 * factor),
            events: vec![Event { wide_cents: 0, frame: 0, data: [0; 3] }; EVENTS].into_boxed_slice(),
            pad: 0,
            pads: Box::new([]),
            extra: Box::new([]),
        })
    }

    pub fn factor(&self) -> usize {
        self.factor
    }

    /// How late the effect hears its sound, in frames at the rate it comes in at: the way up,
    /// half of going up and back down.
    pub fn lead(&self) -> f64 {
        self.pairs.first().map_or(0, Oversampler::latency) as f64 / 2.0
    }

    /// The whole delay in frames at the rate its sound comes in at (the project's, or its
    /// span's): going up and back down, and the effect's own `raw` frames at its rate.
    pub fn latency(&self, raw: usize) -> usize {
        self.pairs.first().map_or(0, Oversampler::latency) + (raw + self.pad) / self.step
    }

    /// Hold the output back so an effect delaying by `raw` frames at the higher rate comes
    /// out whole frames late at the rate its sound comes in at, rather than between them.
    pub fn align(&mut self, raw: usize) {
        let pad = (self.step - raw % self.step) % self.step;
        if pad != self.pad || self.pads.len() != self.pairs.len() {
            self.pad = pad;
            self.pads = if pad == 0 { Box::new([]) } else { (0..self.pairs.len()).map(|_| delay(pad)).collect() };
        }
    }

    /// Make room to bring down `n` extra output pairs of its plugin.
    pub fn set_extra(&mut self, n: usize) {
        if self.extra.len() != n {
            self.extra = (0..n).map(|_| (Oversampler::new(self.factor), [0.0; MAX_BLOCK * 2])).collect();
        }
    }

    /// Take over a replaced instance's filter state, so a rebuilt graph doesn't click.
    pub fn adopt(&mut self, old: &mut Over) {
        if (old.factor, old.step) != (self.factor, self.step) {
            return;
        }
        if old.pairs.len() == self.pairs.len() {
            std::mem::swap(&mut self.pairs, &mut old.pairs);
        }
        std::mem::swap(&mut self.key, &mut old.key);
        if old.pad == self.pad && old.pads.len() == self.pads.len() {
            std::mem::swap(&mut self.pads, &mut old.pads);
        }
        if old.extra.len() == self.extra.len() {
            std::mem::swap(&mut self.extra, &mut old.extra);
        }
    }

    /// Raise pair 1/2 in `buf` and as many of the pairs past it in `own` as it works on.
    fn raise_all<P: AsRef<[f32]>>(&mut self, buf: &[f32], own: &[P]) {
        let s = self.step;
        let n = buf.len() / 2;
        let used = self.pairs.len().min(1 + own.len());
        for (p, (os, high)) in self.pairs.iter_mut().zip(self.high.iter_mut()).take(used).enumerate() {
            let src = if p == 0 { buf } else { &own[p - 1].as_ref()[..n * 2] };
            raise(os, src, &mut high[..n * s * 2], s);
        }
    }

    /// The raised block of `frames` at the rate its sound comes in at, over `used` pairs, with
    /// the key and the events raised from the project's rate, the events' frames counted again
    /// at the effect's.
    fn raised<'a>(&'a mut self, frames: usize, used: usize, key: Option<&[f32]>, events: &[Event]) -> High<'a> {
        let Over { high, key: ko, key_high, events: ev, factor, step, .. } = self;
        let (key, events) = raise_rest((ko, key_high, ev, *factor), key, events);
        let (main, rest) = high.split_at_mut(1);
        High { buf: &mut main[0][..frames * *step * 2], pairs: &mut rest[..used.saturating_sub(1)], key, events }
    }

    /// Raise a block at the project's rate: pair 1/2 in `buf`, as many of the pairs past it in
    /// `own` as it works on, the key and the events.
    pub fn up<'a>(&'a mut self, buf: &[f32], own: &[Buffer], key: Option<&[f32]>, events: &[Event]) -> High<'a> {
        self.raise_all(buf, own);
        let used = self.pairs.len().min(1 + own.len());
        self.raised(buf.len() / 2, used, key, events)
    }

    /// The same for an effect inside a span, whose sound `buf` and `own` already run at the
    /// span's rate: raised the rest of the way, or worked on where it is.
    pub fn up_inside<'a>(&'a mut self, buf: &'a mut [f32], own: &'a mut [Box<[f32]>], key: Option<&[f32]>, events: &[Event]) -> High<'a> {
        if self.step == 1 {
            let Over { key: ko, key_high, events: ev, factor, .. } = self;
            let (key, events) = raise_rest((ko, key_high, ev, *factor), key, events);
            return High { buf, pairs: own, key, events };
        }
        self.raise_all(buf, own);
        let used = self.pairs.len().min(1 + own.len());
        self.raised(buf.len() / 2, used, key, events)
    }

    /// Bring the block the effect worked on back down into `buf` and the pairs of `own` it
    /// works on.
    pub fn down<P: AsMut<[f32]>>(&mut self, buf: &mut [f32], own: &mut [P]) {
        let s = self.step;
        let n = buf.len() / 2;
        let used = self.pairs.len().min(1 + own.len());
        for p in 0..used {
            let dst: &mut [f32] = if p == 0 { &mut *buf } else { &mut own[p - 1].as_mut()[..n * 2] };
            lower(&mut self.pairs[p], &self.high[p][..n * s * 2], self.pads.get_mut(p), dst);
        }
    }

    /// Bring down extra output pair `k` of its plugin, given at its rate, for a block of
    /// `frames` at the project's.
    pub fn lower_extra(&mut self, k: usize, src: &[f32], frames: usize) {
        let f = self.factor;
        if let Some((os, out)) = self.extra.get_mut(k) {
            let len = (frames * f * 2).min(src.len());
            lower(os, &src[..len], None, &mut out[..len / f]);
        }
    }

    /// Extra output pair `k`, brought down, from the last block.
    pub fn extra(&self, k: usize) -> Option<&[f32]> {
        self.extra.get(k).map(|(_, b)| &b[..])
    }
}

/// Raise `key` from the project's rate `f` times into `key_high`, and count the frames of
/// `events` again at that rate into `ev`.
fn raise_rest<'a>((ko, key_high, ev, f): (&mut Oversampler, &'a mut [f32], &'a mut [Event], usize), key: Option<&[f32]>, events: &[Event]) -> (Option<&'a [f32]>, &'a [Event]) {
    let key = key.map(|k| {
        let len = (k.len() * f).min(key_high.len());
        raise(ko, &k[..len / f], &mut key_high[..len], f);
        &key_high[..len]
    });
    let m = events.len().min(ev.len());
    for (d, e) in ev.iter_mut().zip(&events[..m]) {
        *d = Event { wide_cents: e.wide_cents, frame: e.frame * f as u32, data: e.data };
    }
    (key, &ev[..m])
}

/// A run of a chain's stages raised once before the first and brought down once after the
/// last, as the host oversamples a whole chain or container: every stage between works on the
/// raised sound, through its own [`Over::inside`].
pub struct Span {
    /// The first and last stage in it, by place in the chain.
    pub first: usize,
    pub last: usize,
    over: Box<Over>,
}

impl Span {
    pub fn factor(&self) -> usize {
        self.over.factor
    }

    /// Raise the chain's sound, `buf` and the pairs past it in `own`, before the first stage.
    pub fn up(&mut self, buf: &[f32], own: &[Buffer]) {
        self.over.raise_all(buf, own);
    }

    /// The raised sound for a block of `frames` at the project's rate: pair 1/2 and the pairs
    /// past it.
    pub fn high(&mut self, frames: usize) -> (&mut [f32], &mut [Box<[f32]>]) {
        let n = frames * self.over.step;
        let (main, rest) = self.over.high.split_at_mut(1);
        (&mut main[0][..n * 2], rest)
    }

    /// Bring the chain's sound back down after the last stage.
    pub fn down(&mut self, buf: &mut [f32], own: &mut [Buffer]) {
        self.over.down(buf, own);
    }

    fn adopt(&mut self, old: &mut Span) {
        self.over.adopt(&mut old.over);
    }
}

/// What a stage heard, kept to mix back under what it gives as its slot's wet share says,
/// held back as long as the stage delays its sound so the two line up.
pub struct Dry {
    bufs: Box<[Box<[f32]>]>,
    lines: Box<[Delay]>,
    pub live: bool,
    bypass: bool,
    warming: usize,
}

impl Dry {
    fn new(pairs: usize, rate: usize) -> Box<Dry> {
        Box::new(Dry { bufs: (0..pairs.max(1)).map(|_| room(MAX_BLOCK * 2 * rate)).collect(), lines: Box::new([]), live: false, bypass: false, warming: 0 })
    }

    pub fn adopt(&mut self, old: &mut Dry) {
        if self.lines.len() == old.lines.len() && self.lines.first().map(Delay::latency) == old.lines.first().map(Delay::latency) {
            std::mem::swap(&mut self.lines, &mut old.lines);
            if self.live && !self.bypass {
                self.warming = if old.bypass { self.lines.first().map_or(0, Delay::latency) } else { old.warming };
            }
        }
    }

    /// Hold the dry sound back `frames`, at the rate it's mixed at.
    pub fn set_delay(&mut self, frames: usize) {
        let now = self.lines.first().map_or(0, Delay::latency);
        if now != frames || (frames > 0 && self.lines.len() != self.bufs.len()) {
            self.lines = if frames == 0 { Box::new([]) } else { (0..self.bufs.len()).map(|_| delay(frames)).collect() };
        }
    }

    /// Skip plugin processing while continuing to advance its compensated dry signal.
    pub fn bypass<P: AsMut<[f32]>>(&mut self, buf: &mut [f32], own: &mut [P]) {
        let Some((first, rest)) = self.lines.split_first_mut() else { return };
        first.run(buf);
        for (line, pair) in rest.iter_mut().zip(own) {
            line.run(&mut pair.as_mut()[..buf.len()]);
        }
    }

    /// Keep what the stage is about to hear: pair 1/2 in `buf`, the pairs past it in `own`.
    pub fn keep<P: AsRef<[f32]>>(&mut self, buf: &[f32], own: &[P]) {
        let n = buf.len();
        for (p, d) in self.bufs.iter_mut().enumerate() {
            match if p == 0 { Some(buf) } else { own.get(p - 1).map(|o| &o.as_ref()[..n]) } {
                Some(src) => d[..n].copy_from_slice(src),
                None => break,
            }
        }
    }

    /// Mix the kept sound, lined up, under what the stage gave, `share` of it being the stage.
    pub fn mix<P: AsMut<[f32]>>(&mut self, share: f32, buf: &mut [f32], own: &mut [P]) {
        let n = buf.len();
        for (p, d) in self.bufs.iter_mut().enumerate() {
            let out: &mut [f32] = if p == 0 {
                &mut *buf
            } else {
                match own.get_mut(p - 1) {
                    Some(o) => &mut o.as_mut()[..n],
                    None => break,
                }
            };
            let d = &mut d[..n];
            if let Some(line) = self.lines.get_mut(p) {
                line.run(d);
            }
            // On re-enable the plugin's first latency-length output is stale.
            let warm = self.warming.min(n / 2) * 2;
            out[..warm].copy_from_slice(&d[..warm]);
            if share < 1.0 {
                for (s, x) in out[warm..].iter_mut().zip(&d[warm..]) {
                    *s = x + (*s - x) * share;
                }
            }
        }
        self.warming = self.warming.saturating_sub(n / 2);
    }
}

/// How a chain's stages run oversampled, and the dry sound each stage mixed under its wet
/// share keeps, by place.
#[derive(Default)]
pub struct Overs {
    /// Stable slot identities in processing order, including gaps left by bypass.
    pub ids: Box<[u32]>,
    pub each: Box<[Option<Box<Over>>]>,
    pub spans: Box<[Span]>,
    pub dry: Box<[Option<Box<Dry>>]>,
}

/// How many channel pairs a stage works on, on a chain of `pairs`.
fn stage_pairs(s: &Stage, pairs: usize) -> usize {
    match s {
        Stage::Plugin { .. } => pairs,
        Stage::Builtin(fx) => fx.pairs(),
        Stage::Instrument(_) => 1,
    }
}

/// Whether stages `from..=to` of `fx` can run as one span: each after the first hears only the
/// slot before it, none has a pin connector, and nothing past them, nor the chain's output,
/// hears any but the last.
fn joinable(slots: &[FxSlot], fx: &[(usize, Stage)], from: usize, to: usize) -> bool {
    let (a, b) = (fx[from].0, fx[to].0);
    if slots[a..=b].iter().any(|s| s.pins.is_some()) || slots[a + 1..=b].iter().any(|s| !s.inputs.is_empty()) {
        return false;
    }
    if daw_core::flow::is_plain(slots) {
        return true;
    }
    let inside: Vec<u32> = slots[a..b].iter().map(|s| s.id).collect();
    let outs = daw_core::flow::outputs(slots);
    !slots[b + 1..].iter().any(|s| s.inputs.iter().any(|l| inside.contains(&l.from))) && !outs[a..b].iter().any(|&o| o) && !slots[a..b].iter().any(|s| s.out)
}

/// What runs each stage of a chain oversampled by `chain` on `pairs` channel pairs: runs of
/// two or more side by side with the same chain or container oversampling go up once around
/// them all, and the rest, or a run that can't be joined, each on its own at the highest rate
/// its slot, chain or container asks.
pub fn overs(slots: &[FxSlot], chain: Oversampling, fx: &[(usize, Stage)], pairs: usize) -> Overs {
    // A bypassed hosted instance remains loaded but skips processing. It must
    // neither introduce filter latency nor start or end a shared rate span.
    let active = |i: usize| slots.get(fx[i].0).filter(|_| !matches!(fx[i].1, Stage::Plugin { bypass: true, .. }));
    let span = |i: usize| active(i).map_or(1, |s| s.span_factor(chain));
    let rate = |i: usize| active(i).map_or(1, |s| s.rate_factor(chain));
    let mut each: Vec<Option<Box<Over>>> = (0..fx.len()).map(|i| Over::new(rate(i), stage_pairs(&fx[i].1, pairs))).collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < fx.len() {
        let s = span(i);
        let mut j = i;
        while j + 1 < fx.len() && span(j + 1) == s {
            j += 1;
        }
        if s > 1 && j > i && joinable(slots, fx, i, j) {
            for (k, o) in each.iter_mut().enumerate().take(j + 1).skip(i) {
                *o = Some(Over::inside(s, rate(k), stage_pairs(&fx[k].1, pairs)));
            }
            spans.push(Span { first: i, last: j, over: Over::make(s, s, pairs) });
        }
        i = j + 1;
    }
    let dry = fx
        .iter()
        .enumerate()
        .map(|(i, (k, s))| {
            let wet = slots.get(*k).map_or(1.0, |s| s.wet);
            let within = spans.iter().find(|sp| (sp.first..=sp.last).contains(&i)).map_or(1, Span::factor);
            (wet.is_finite() && wet < 1.0).then(|| Dry::new(stage_pairs(s, pairs), within))
        })
        .collect();
    let ids = fx.iter().map(|(k, _)| slots.get(*k).map_or(0, |s| s.id)).collect();
    Overs { ids, each: each.into(), spans: spans.into(), dry }
}

impl Overs {
    pub fn prepare_bypass(&mut self, i: usize, pairs: usize, bypass: bool) {
        let dry = self.dry[i].get_or_insert_with(|| Dry::new(pairs, 1));
        dry.live = true;
        dry.bypass = bypass;
    }

    /// The span stage `i` runs in, if any.
    pub fn span_of(&self, i: usize) -> Option<usize> {
        self.spans.iter().position(|s| (s.first..=s.last).contains(&i))
    }

    /// Each stage's delay at the project's rate, from its own `raw` at the rate it runs at,
    /// with every stage of a span but the last at 0 and the last carrying the whole span's,
    /// made whole frames on the way. The dry sound each keeps is held back to match.
    pub fn latencies(&mut self, raw: &[usize]) -> Vec<usize> {
        for (o, &r) in self.each.iter_mut().zip(raw) {
            if let Some(o) = o {
                o.align(r);
            }
        }
        let own = self.own(raw);
        for (d, &l) in self.dry.iter_mut().zip(&own) {
            if let Some(d) = d {
                d.set_delay(l);
            }
        }
        for s in self.spans.iter_mut() {
            s.over.align(own[s.first..=s.last].iter().sum());
        }
        self.reported(raw)
    }

    /// Each stage's delay at the rate its sound comes in at (the project's, or its span's).
    fn own(&self, raw: &[usize]) -> Vec<usize> {
        raw.iter().zip(self.each.iter()).map(|(&r, o)| o.as_ref().map_or(r, |o| o.latency(r))).collect()
    }

    /// [`Overs::latencies`] as they stand, without lining anything up again.
    pub fn reported(&self, raw: &[usize]) -> Vec<usize> {
        let mut out = self.own(raw);
        for s in self.spans.iter() {
            let inner = out[s.first..=s.last].iter().sum();
            out[s.first..=s.last].fill(0);
            out[s.last] = s.over.latency(inner);
        }
        out
    }

    /// Take over a replaced chain's spans' filter state, where they cover the same stages.
    pub fn adopt_spans(&mut self, old: &mut Overs) {
        for s in self.spans.iter_mut() {
            if let Some(o) = old.spans.iter_mut().find(|o| (o.first, o.last, o.factor()) == (s.first, s.last, s.factor())) {
                s.adopt(o);
            }
        }
    }
}

/// Raise interleaved stereo `src` into `dst`, `f` times as long.
fn raise(os: &mut Oversampler, src: &[f32], dst: &mut [f32], f: usize) {
    for (frame, out) in src.as_chunks::<2>().0.iter().zip(dst.chunks_exact_mut(2 * f)) {
        for (o, x) in out.as_chunks_mut::<2>().0.iter_mut().zip(os.up(*frame).iter()) {
            *o = *x;
        }
    }
}

/// Bring interleaved stereo `src` at the higher rate down into `dst`, through `pad` first.
fn lower(os: &mut Oversampler, src: &[f32], mut pad: Option<&mut Delay>, dst: &mut [f32]) {
    let f = os.factor();
    for (out, frames) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src.chunks_exact(2 * f)) {
        for (h, x) in os.high().iter_mut().zip(frames.as_chunks::<2>().0) {
            *h = match pad.as_deref_mut() {
                Some(d) => d.push(*x),
                None => *x,
            };
        }
        *out = os.down();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_bypass_keeps_delayed_audio_and_covers_restart_without_allocating() {
        let make = |bypass| {
            let mut d = Dry::new(1, 1);
            d.live = true;
            d.bypass = bypass;
            d.set_delay(3);
            d
        };
        let (mut active, mut off, mut back) = (make(false), make(true), make(false));
        let mut pairs: [Vec<f32>; 0] = [];
        assert_no_alloc::assert_no_alloc(|| {
            active.keep(&[1., 1., 2., 2., 3., 3.], &pairs);
            active.mix(1.0, &mut [0.; 6], &mut pairs);
            off.adopt(&mut active);
            let mut block = [4., 4., 5., 5.];
            off.bypass(&mut block, &mut pairs);
            assert_eq!(block, [1., 1., 2., 2.]);
            back.adopt(&mut off);
            back.keep(&[6., 6., 7., 7.], &pairs);
            back.mix(1.0, &mut block, &mut pairs);
            assert_eq!(block, [3., 3., 4., 4.]);
            back.keep(&[8., 8., 9., 9.], &pairs);
            block = [0., 0., 60., 60.];
            back.mix(1.0, &mut block, &mut pairs);
            assert_eq!(block, [5., 5., 60., 60.]);
        });
    }

    /// An impulse on each pair through an effect that delays by `raw` frames at the higher
    /// rate: the delay reported, and where each comes out at the project's rate.
    fn impulse_through(factor: usize, raw: usize) -> (usize, [usize; 2]) {
        let mut o = Over::new(factor, 2).unwrap();
        o.align(raw);
        let mut lines = [delay(raw), delay(raw)];
        let n = 128;
        let (mut main, mut second) = (Vec::new(), Vec::new());
        for block in 0..3 {
            let mut buf = [0.0f32; MAX_BLOCK * 2];
            let mut own = [[0.0f32; MAX_BLOCK * 2]];
            if block == 0 {
                buf[20] = 1.0;
                own[0][21] = 1.0;
            }
            let h = o.up(&buf[..n * 2], &own, None, &[Event { wide_cents: 0, frame: 5, data: [0x90, 60, 100] }]);
            assert_eq!((h.buf.len(), h.pairs.len()), (n * 2 * factor, 1));
            assert_eq!(h.events[0].frame, 5 * factor as u32, "events land at the same time at the higher rate");
            lines[0].run(h.buf);
            lines[1].run(&mut h.pairs[0][..n * 2 * factor]);
            o.down(&mut buf[..n * 2], &mut own);
            main.extend_from_slice(&buf[..n * 2]);
            second.extend_from_slice(&own[0][..n * 2]);
        }
        let peak = |v: &[f32], c: usize| v.iter().skip(c).step_by(2).enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        (o.latency(raw), [peak(&main, 0), peak(&second, 1)])
    }

    #[test]
    fn going_up_and_down_is_a_whole_delay_it_reports() {
        for factor in [2, 4, 8, 16] {
            for raw in [0, 3, factor, 5 * factor + 1] {
                let (latency, peaks) = impulse_through(factor, raw);
                assert_eq!(peaks, [10 + latency; 2], "{factor}x around {raw} frames, both pairs");
                assert!(latency * factor >= raw, "{factor}x around {raw} frames");
            }
        }
    }

    #[test]
    fn inside_a_span_an_effect_goes_the_rest_of_the_way_and_its_key_and_midi_the_whole() {
        let mut o = Over::inside(4, 16, 1);
        assert_eq!((o.factor(), o.step), (16, 4));
        let mut buf = vec![0.0f32; 64 * 4 * 2].into_boxed_slice();
        let mut own: [Box<[f32]>; 0] = [];
        let key = [0.5f32; 128];
        let h = o.up_inside(&mut buf, &mut own, Some(&key), &[Event { wide_cents: 0, frame: 3, data: [0x90, 60, 100] }]);
        assert_eq!(h.buf.len(), 64 * 16 * 2, "four times again what the span raised");
        assert_eq!(h.key.unwrap().len(), 64 * 16 * 2, "the key from the project's rate, sixteen times");
        assert_eq!(h.events[0].frame, 48);
        let mut same = Over::inside(4, 2, 1);
        assert_eq!(same.step, 1);
        let ptr = buf.as_ptr();
        let h = same.up_inside(&mut buf, &mut own, None, &[]);
        assert_eq!(h.buf.as_ptr(), ptr, "an effect asking no more than its span works where it is");
        assert_eq!(same.latency(7), 7);
    }
}
