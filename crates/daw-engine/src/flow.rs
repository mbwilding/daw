//! A chain drawn as a graph, ready to run: what each stage hears, what plays at the output, a
//! buffer for each stage's sound, and delays lining up paths with different latency.

use crate::graph::{Buffer, Delay, MAX_BLOCK, Stage};
use daw_core::flow::{From, outputs, sources};

/// One sound a stage hears: a stage's output, or the chain's input at `from == stages`.
pub struct Tap {
    from: usize,
    gain: f32,
    delay: Option<Delay>,
}

pub struct Flow {
    inputs: Box<[Box<[Tap]>]>,
    outs: Box<[Tap]>,
    /// Each stage's output, then the chain's input.
    bufs: Box<[Buffer]>,
    scratch: Box<Buffer>,
}

fn add(taps: &mut Vec<(usize, f32)>, from: usize, gain: f32) {
    match taps.iter_mut().find(|t| t.0 == from) {
        Some(t) => t.1 += gain,
        None => taps.push((from, gain)),
    }
}

fn taps(list: Vec<(usize, f32)>) -> Box<[Tap]> {
    list.into_iter().map(|(from, gain)| Tap { from, gain, delay: None }).collect()
}

/// Sources with their gains.
type Taps = Vec<(usize, f32)>;

/// The slots that have a stage, in order, for a chain.
pub fn staged(chain: &[(usize, Stage)]) -> Vec<usize> {
    chain.iter().map(|(k, _)| *k).collect()
}

/// What each stage hears and what reaches the output, as (source, gain), for `slots` whose
/// stages sit at `staged`. A source of `staged.len()` is the chain's input.
fn plan(slots: &[daw_core::FxSlot], staged: &[usize]) -> (Vec<Taps>, Taps) {
    let n = staged.len();
    let mut heard: Vec<Vec<(usize, f32)>> = Vec::with_capacity(slots.len());
    let mut out_of: Vec<Vec<(usize, f32)>> = Vec::with_capacity(slots.len());
    for k in 0..slots.len() {
        let mut h = Vec::new();
        for (f, db) in sources(slots, k) {
            let g = daw_core::mix::db_to_gain(db);
            match f {
                From::Input => add(&mut h, n, g),
                From::Slot(j) => out_of[j].iter().for_each(|&(s, x)| add(&mut h, s, x * g)),
            }
        }
        out_of.push(match staged.iter().position(|j| *j == k) {
            Some(i) => vec![(i, 1.0)],
            None => h.clone(),
        });
        heard.push(h);
    }
    let mut outs = Vec::new();
    for (k, o) in outputs(slots).into_iter().enumerate() {
        if o {
            out_of[k].iter().for_each(|&(s, x)| add(&mut outs, s, x));
        }
    }
    (staged.iter().map(|k| std::mem::take(&mut heard[*k])).collect(), outs)
}

/// The running graph for `slots`, whose stages `chain` holds, or `None` for a plain line.
/// Slots without a stage, as bypassed built-ins are, pass on what they hear.
pub fn build(slots: &[daw_core::FxSlot], chain: &[(usize, Stage)]) -> Option<Box<Flow>> {
    if daw_core::flow::is_plain(slots) {
        return None;
    }
    let n = chain.len();
    let (heard, outs) = plan(slots, &staged(chain));
    let inputs = heard.into_iter().map(taps).collect();
    Some(Box::new(Flow { inputs, outs: taps(outs), bufs: vec![[0.0; MAX_BLOCK * 2]; n + 1].into_boxed_slice(), scratch: Box::new([0.0; MAX_BLOCK * 2]) }))
}

/// Every tap's gain in the order [`Flow::set_gains`] takes them, for a chain whose cables
/// differ from the running one's only in level.
pub fn gains(slots: &[daw_core::FxSlot], staged: &[usize]) -> Option<Box<[f32]>> {
    if daw_core::flow::is_plain(slots) {
        return None;
    }
    let (heard, outs) = plan(slots, staged);
    Some(heard.iter().flatten().chain(&outs).map(|t| t.1).collect())
}

fn delay(frames: usize) -> Option<Delay> {
    (frames > 0).then(|| {
        let mut d = Delay::frames(frames);
        d.set_len(frames);
        d
    })
}

fn line_up(taps: &mut [Tap], ready: &[usize]) -> usize {
    let most = taps.iter().map(|t| ready[t.from]).max().unwrap_or(0);
    for t in taps {
        t.delay = delay(most - ready[t.from]);
    }
    most
}

impl Flow {
    /// Take new levels for every tap, as [`gains`] lists them.
    pub fn set_gains(&mut self, gains: &[f32]) {
        for (t, g) in self.inputs.iter_mut().flat_map(|i| i.iter_mut()).chain(self.outs.iter_mut()).zip(gains) {
            t.gain = *g;
        }
    }

    /// Delay the paths that reach each stage and the output sooner, given each stage's
    /// latency, and return the latency from the chain's input to its output.
    pub fn align(&mut self, latency: &[usize]) -> usize {
        let n = self.inputs.len();
        let mut ready = vec![0usize; n + 1];
        for i in 0..n {
            ready[i] = line_up(&mut self.inputs[i], &ready) + latency.get(i).copied().unwrap_or(0);
        }
        line_up(&mut self.outs, &ready)
    }

    /// Keep the chain's input, before the first stage runs.
    pub fn start(&mut self, buf: &[f32]) {
        let n = self.inputs.len();
        self.bufs[n][..buf.len()].copy_from_slice(buf);
    }

    /// Fill `buf` with what stage `stage` hears, or with the output for `None`.
    pub fn gather(&mut self, stage: Option<usize>, buf: &mut [f32]) {
        let Flow { inputs, outs, bufs, scratch } = self;
        let taps = match stage {
            Some(i) => &mut inputs[i][..],
            None => &mut outs[..],
        };
        buf.fill(0.0);
        let len = buf.len();
        for t in taps.iter_mut() {
            let src = &bufs[t.from][..len];
            let src = match t.delay.as_mut() {
                Some(d) => {
                    scratch[..len].copy_from_slice(src);
                    d.run(&mut scratch[..len]);
                    &scratch[..len]
                }
                None => src,
            };
            for (o, s) in buf.iter_mut().zip(src) {
                *o += s * t.gain;
            }
        }
    }

    /// Keep stage `stage`'s output for the stages after it.
    pub fn keep(&mut self, stage: usize, buf: &[f32]) {
        self.bufs[stage][..buf.len()].copy_from_slice(buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::FxSlot;
    use daw_core::flow::branch;
    use daw_core::fx::Builtin;

    fn utility(gain_db: f32) -> FxSlot {
        let mut b = Builtin::new("Utility").unwrap();
        b.set(0, gain_db);
        FxSlot::builtin(b)
    }

    #[test]
    fn parallel_paths_sum_at_the_output_and_bypassed_slots_pass_their_sound_on() {
        let mut slots = vec![utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let chain: Vec<(usize, Stage)> = vec![(0, Stage::Builtin(daw_dsp::Fx::new(slots[0].builtin.as_ref().unwrap(), 48_000.0, 120.0)))];
        let mut f = build(&slots, &chain).unwrap();
        assert_eq!(f.align(&[0]), 0);
        let mut buf = [0.5f32; 8];
        f.start(&buf);
        f.gather(Some(0), &mut buf);
        f.keep(0, &buf);
        f.gather(None, &mut buf);
        assert_eq!(buf, [1.0; 8], "the second slot has no stage, so it passes the input on beside the first");
    }

    #[test]
    fn a_path_with_less_latency_waits_for_the_other() {
        let mut slots = vec![utility(0.0)];
        branch(&mut slots, From::Input, utility(0.0));
        let chain: Vec<(usize, Stage)> = slots.iter().enumerate().map(|(k, s)| (k, Stage::Builtin(daw_dsp::Fx::new(s.builtin.as_ref().unwrap(), 48_000.0, 120.0)))).collect();
        let mut f = build(&slots, &chain).unwrap();
        assert_eq!(f.align(&[3, 0]), 3);
        assert!(f.outs.iter().any(|t| t.from == 1 && t.delay.as_ref().is_some_and(|d| d.latency() == 3)));
        assert!(f.outs.iter().any(|t| t.from == 0 && t.delay.is_none()));
    }
}
