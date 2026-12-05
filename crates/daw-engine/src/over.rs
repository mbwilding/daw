//! Effects run at a multiple of the project's rate, as REAPER's FX instance oversampling: what
//! reaches one is raised to the higher rate through the half band filters the Filter's High
//! quality uses, it works there, and what it gives comes back down. Everything is made off the
//! audio thread, which only fills and reads it.

use crate::graph::{Buffer, Delay, EVENTS, MAX_BLOCK};
use daw_dsp::oversample::Oversampler;
use daw_host::Event;

pub struct Over {
    factor: usize,
    /// One for each channel pair it works on, pair 1/2 first.
    pairs: Box<[Oversampler]>,
    /// Each pair at the higher rate, interleaved.
    high: Box<[Box<[f32]>]>,
    key: Oversampler,
    key_high: Box<[f32]>,
    events: Box<[Event]>,
    /// Frames at the higher rate its output is held back, so the whole delay comes to whole
    /// frames at the project's rate, with a line for each pair to hold it.
    pad: usize,
    pads: Box<[Delay]>,
    /// Its plugin's extra output pairs brought down, each with its oversampler.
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

impl Over {
    /// Running at `factor` times the rate over `pairs` channel pairs, or none at 1.
    pub fn new(factor: usize, pairs: usize) -> Option<Box<Over>> {
        (factor > 1).then(|| {
            let pairs = pairs.max(1);
            let high = || vec![0.0; MAX_BLOCK * 2 * factor].into_boxed_slice();
            Box::new(Over {
                factor,
                pairs: (0..pairs).map(|_| Oversampler::new(factor)).collect(),
                high: (0..pairs).map(|_| high()).collect(),
                key: Oversampler::new(factor),
                key_high: high(),
                events: vec![Event { frame: 0, data: [0; 3] }; EVENTS].into_boxed_slice(),
                pad: 0,
                pads: Box::new([]),
                extra: Box::new([]),
            })
        })
    }

    pub fn factor(&self) -> usize {
        self.factor
    }

    /// The whole delay in frames at the project's rate: going up and back down, and the
    /// effect's own `raw` frames at its rate.
    pub fn latency(&self, raw: usize) -> usize {
        self.pairs[0].latency() + (raw + self.pad) / self.factor
    }

    /// Hold the output back so an effect delaying by `raw` frames at the higher rate comes
    /// out whole frames late at the project's rate, rather than between them.
    pub fn align(&mut self, raw: usize) {
        let pad = (self.factor - raw % self.factor) % self.factor;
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
        if old.factor != self.factor {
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

    /// Raise a block: pair 1/2 in `buf`, as many of the pairs past it in `own` as it works on,
    /// the key and the events, whose frames are counted again at the higher rate.
    pub fn up<'a>(&'a mut self, buf: &[f32], own: &[Buffer], key: Option<&[f32]>, events: &[Event]) -> High<'a> {
        let f = self.factor;
        let n = buf.len() / 2;
        let used = self.pairs.len().min(1 + own.len());
        for (p, (os, high)) in self.pairs.iter_mut().zip(self.high.iter_mut()).take(used).enumerate() {
            let src = if p == 0 { buf } else { &own[p - 1][..n * 2] };
            raise(os, src, &mut high[..n * f * 2], f);
        }
        let key = key.map(|k| {
            raise(&mut self.key, &k[..n * 2], &mut self.key_high[..n * f * 2], f);
            &self.key_high[..n * f * 2]
        });
        let m = events.len().min(self.events.len());
        for (d, e) in self.events.iter_mut().zip(&events[..m]) {
            *d = Event { frame: e.frame * f as u32, data: e.data };
        }
        let (main, rest) = self.high.split_at_mut(1);
        High { buf: &mut main[0][..n * f * 2], pairs: &mut rest[..used - 1], key, events: &self.events[..m] }
    }

    /// Bring the block the effect worked on back down into `buf` and the pairs of `own` it
    /// works on.
    pub fn down(&mut self, buf: &mut [f32], own: &mut [Buffer]) {
        let f = self.factor;
        let n = buf.len() / 2;
        let used = self.pairs.len().min(1 + own.len());
        for p in 0..used {
            let dst: &mut [f32] = if p == 0 { &mut *buf } else { &mut own[p - 1][..n * 2] };
            lower(&mut self.pairs[p], &self.high[p][..n * f * 2], self.pads.get_mut(p), dst);
        }
    }

    /// Bring down extra output pair `k` of its plugin, given at the higher rate.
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
            let h = o.up(&buf[..n * 2], &own, None, &[Event { frame: 5, data: [0x90, 60, 100] }]);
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
}
