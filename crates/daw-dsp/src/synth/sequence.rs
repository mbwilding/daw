//! The arpeggiator and the clip player: what they hold and where they are, turned into notes
//! starting and stopping for the engine to play.

use super::random;
use daw_core::synthesizer::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ev {
    On(u8, u8),
    Off(u8),
}

/// How long things last this block, in frames at the output rate.
pub(super) struct Timing {
    pub step: f64,
    pub beat: f64,
    /// Frames until a quantized start may begin.
    pub start_in: f64,
    pub swing: f64,
}

const KEYS: usize = 64;
const ORDER: usize = 4 * KEYS;
const SHUFFLE: usize = ORDER * 16;

#[derive(Clone, Copy, Debug, Default)]
struct PatRun {
    i: usize,
    dir: i8,
    count: usize,
    end: usize,
    repeat: u8,
    cycles: usize,
    begun: bool,
    done: bool,
}

pub(super) struct ArpRun {
    /// The keys it plays, in the order they were pressed.
    pub keys: Vec<(u8, u8)>,
    pressed: Vec<u8>,
    fresh_keys: Vec<(u8, u8)>,
    fresh: bool,
    restart: bool,
    ever: bool,
    /// The slot a trigger key picked, over the settings' own.
    pub slot: Option<usize>,
    nudge: bool,
    started: bool,
    wait: f64,
    pos: f64,
    len: f64,
    gate: f64,
    gated: bool,
    step: u64,
    since: f64,
    pub playing: Vec<u8>,
    pending: Vec<(f64, u8, u8)>,
    order: Vec<u8>,
    shuffle: Vec<u16>,
    stale: bool,
    last: usize,
    decayed: f32,
    pat: PatRun,
    seed: u32,
}

/// The octaves a range climbs through, in order, each as a count of shifts.
fn octaves(slot: &ArpSlot, out: &mut [u8; 16]) -> usize {
    let n = slot.octaves.clamp(1, 8) as usize;
    let mut m = 0;
    let mut push = |o: usize| {
        out[m] = o as u8;
        m += 1;
    };
    match slot.range {
        ArpRange::Up | ArpRange::Random => (0..n).for_each(&mut push),
        ArpRange::Down => (0..n).rev().for_each(&mut push),
        ArpRange::UpDown => (0..n).chain((1..n.saturating_sub(1)).rev()).for_each(&mut push),
        ArpRange::DownUp => (0..n).rev().chain(1..n.saturating_sub(1)).for_each(&mut push),
    }
    if slot.range == ArpRange::Random { 1 } else { m }
}

/// The places in the sorted keys that mode `mode` visits over one cycle.
fn walk(mode: ArpMode, n: usize, out: &mut Vec<u8>) {
    out.clear();
    if n == 0 {
        return;
    }
    let up = 0..n as u8;
    let top = n as u8 - 1;
    match mode {
        ArpMode::Down => out.extend(up.rev()),
        ArpMode::UpDown => out.extend(up.clone().chain((1..top).rev())),
        ArpMode::DownUp => out.extend(up.clone().rev().chain(1..top)),
        ArpMode::UpAndDown => out.extend(up.clone().chain(up.rev())),
        ArpMode::DownAndUp => out.extend(up.clone().rev().chain(up)),
        ArpMode::ThumbUp | ArpMode::ThumbUpDown => {
            if n == 1 {
                out.push(0);
            }
            for i in 1..n as u8 {
                out.extend([0, i]);
            }
            if mode == ArpMode::ThumbUpDown {
                for i in (2..top).rev() {
                    out.extend([0, i]);
                }
            }
        }
        ArpMode::PinkyUp | ArpMode::PinkyUpDown => {
            if n == 1 {
                out.push(0);
            }
            for i in 0..top {
                out.extend([i, top]);
            }
            if mode == ArpMode::PinkyUpDown {
                for i in (1..top.saturating_sub(1)).rev() {
                    out.extend([i, top]);
                }
            }
        }
        ArpMode::Converge | ArpMode::Diverge | ArpMode::ConDiverge => {
            let (mut lo, mut hi) = (0i32, top as i32);
            while lo <= hi {
                out.push(lo as u8);
                if lo != hi {
                    out.push(hi as u8);
                }
                lo += 1;
                hi -= 1;
            }
            if mode == ArpMode::Diverge {
                out.reverse();
            } else if mode == ArpMode::ConDiverge && out.len() > 2 {
                for j in (1..out.len() - 1).rev() {
                    out.push(out[j]);
                }
            }
        }
        _ => out.extend(up),
    }
}

impl ArpRun {
    pub fn new() -> ArpRun {
        ArpRun {
            keys: Vec::with_capacity(KEYS),
            pressed: Vec::with_capacity(KEYS),
            fresh_keys: Vec::with_capacity(KEYS),
            fresh: false,
            restart: false,
            ever: false,
            slot: None,
            nudge: false,
            started: false,
            wait: 0.0,
            pos: 0.0,
            len: 1.0,
            gate: 1.0,
            gated: false,
            step: 0,
            since: 0.0,
            playing: Vec::with_capacity(KEYS * 2),
            pending: Vec::with_capacity(KEYS * 2),
            order: Vec::with_capacity(ORDER),
            shuffle: Vec::with_capacity(SHUFFLE),
            stale: true,
            last: 0,
            decayed: 0.0,
            pat: PatRun::default(),
            seed: 0x1234_5679,
        }
    }

    pub fn press(&mut self, pitch: u8, velocity: u8, arp: &Arp) {
        let slot = &arp.slots[self.slot.unwrap_or(arp.slot as usize) % ARP_SLOTS];
        if self.pressed.is_empty() && arp.latch {
            self.keys.clear();
        }
        if self.keys.is_empty() {
            self.fresh = true;
            self.restart = !self.ever || slot.restart != ArpRestart::Off;
        } else if slot.restart == ArpRestart::Note {
            self.restart = true;
        }
        if !self.pressed.contains(&pitch) && self.pressed.len() < KEYS {
            self.pressed.push(pitch);
        }
        if !self.keys.iter().any(|k| k.0 == pitch) && self.keys.len() < KEYS {
            self.keys.push((pitch, velocity));
            self.stale = true;
        }
        if self.fresh_keys.len() < KEYS {
            self.fresh_keys.push((pitch, velocity));
        }
        self.nudge = true;
    }

    /// Let `pitch` go. Returns whether nothing is left to play.
    pub fn lift(&mut self, pitch: u8, arp: &Arp, sustain: bool) -> bool {
        self.pressed.retain(|&p| p != pitch);
        if !(arp.latch || arp.pedal_latch && sustain) {
            self.keys.retain(|k| k.0 != pitch);
            self.stale = true;
        }
        self.keys.is_empty()
    }

    /// The pedal came up: keys it latched go.
    pub fn pedal_up(&mut self, arp: &Arp) -> bool {
        if arp.pedal_latch && !arp.latch {
            let pressed = &self.pressed;
            self.keys.retain(|k| pressed.contains(&k.0));
            self.stale = true;
        }
        self.keys.is_empty()
    }

    pub fn clear(&mut self) {
        self.keys.clear();
        self.pressed.clear();
        self.fresh_keys.clear();
        self.playing.clear();
        self.pending.clear();
    }

    pub fn release(&mut self, out: &mut Vec<Ev>) {
        out.extend(self.playing.drain(..).map(Ev::Off));
        self.pending.clear();
    }

    fn reset(&mut self, slot: &ArpSlot) {
        self.step = 0;
        self.decayed = 0.0;
        self.since = 0.0;
        self.last = 0;
        let n = slot.pattern.steps.len();
        self.pat = PatRun { i: if slot.pattern.order == StepOrder::Reverse { n.saturating_sub(1) } else { 0 }, dir: 1, end: n, ..PatRun::default() };
    }

    pub fn tick(&mut self, slot: &ArpSlot, t: &Timing, n: usize, out: &mut Vec<Ev>) {
        if self.keys.is_empty() {
            self.release(out);
            return;
        }
        let nf = n as f64;
        let mut i = 0;
        while i < self.pending.len() {
            self.pending[i].0 -= nf;
            if self.pending[i].0 <= 0.0 {
                let (_, p, v) = self.pending.swap_remove(i);
                out.push(Ev::On(p, v));
                self.playing.push(p);
            } else {
                i += 1;
            }
        }
        if self.fresh {
            self.fresh = false;
            self.started = false;
            self.wait = t.start_in;
            if self.restart {
                self.reset(slot);
            }
            self.restart = false;
        } else if self.restart && self.started {
            self.restart = false;
            self.reset(slot);
            self.pos = 0.0;
            self.release(out);
            self.fire(slot, t, out);
        }
        if !self.started {
            if self.wait > nf {
                self.wait -= nf;
                return;
            }
            self.started = true;
            self.ever = true;
            self.pos = 0.0;
            self.release(out);
            self.fire(slot, t, out);
        }
        if slot.restart == ArpRestart::Beats {
            self.since += nf;
            let every = slot.restart_beats.max(0.0625) as f64 * t.beat;
            if self.since >= every {
                self.reset(slot);
                self.pos = 0.0;
                self.release(out);
                self.fire(slot, t, out);
            }
        }
        if !self.gated && self.pos >= self.len * self.gate {
            self.gated = true;
            if self.gate < 1.0 {
                self.release(out);
            }
        }
        if self.pos >= self.len {
            self.pos -= self.len;
            self.release(out);
            self.fire(slot, t, out);
        }
        self.pos += nf;
    }

    fn velocity(&mut self, slot: &ArpSlot, key: u8, accent: f32) -> u8 {
        let base = slot.velocity.unwrap_or(key) as f32;
        let v = base + (slot.target as f32 - base) * self.decayed + accent * 127.0;
        v.round().clamp(1.0, 127.0) as u8
    }

    fn emit(&mut self, notes: &[(u8, u8)], strum: f32, out: &mut Vec<Ev>) {
        let m = notes.len().max(1) as f64;
        for (j, &(p, v)) in notes.iter().enumerate() {
            let at = j as f64 * strum.clamp(0.0, 1.0) as f64 * self.len / m;
            if at <= 0.0 {
                out.push(Ev::On(p, v));
                if self.playing.len() < self.playing.capacity() {
                    self.playing.push(p);
                }
            } else if self.pending.len() < self.pending.capacity() {
                self.pending.push((at, p, v));
            }
        }
    }

    fn fire(&mut self, slot: &ArpSlot, t: &Timing, out: &mut Vec<Ev>) {
        let swing = slot.swing.max(t.swing as f32).clamp(0.0, 1.0) as f64;
        let swung = 1.0 + swing * 0.5 * if self.step.is_multiple_of(2) { 1.0 } else { -1.0 };
        self.len = t.step * swung;
        self.gate = slot.gate.clamp(0.05, 1.0) as f64;
        self.gated = false;
        let mut sorted = [(0u8, 0u8); KEYS];
        let n = self.keys.len().min(KEYS);
        sorted[..n].copy_from_slice(&self.keys[..n]);
        if slot.mode != ArpMode::Played {
            sorted[..n].sort_unstable();
        }
        let mut octs = [0u8; 16];
        let m = octaves(slot, &mut octs);
        let shift = |p: u8, o: u8| (p as i32 + o as i32 * slot.shift as i32).clamp(0, 127) as u8;
        let random_octave = |seed: &mut u32| (random(seed) * slot.octaves.clamp(1, 8) as f32).min(slot.octaves.clamp(1, 8) as f32 - 1.0) as u8;
        let plays = random(&mut self.seed) < slot.chance;
        let repeats = slot.repeats.max(1) as u64;
        let k = (self.step / repeats + slot.offset as u64) as usize;
        let mut notes = [(0u8, 0u8); KEYS];
        let mut count = 0;
        let mut strum = slot.strum;
        match slot.mode {
            ArpMode::Pattern => {
                let Some((st, o)) = self.pattern_step(slot, m, &octs) else {
                    self.step += 1;
                    self.fresh_keys.clear();
                    return;
                };
                self.len *= st.length.max(1) as f64;
                if st.strum > 0.0 {
                    strum = st.strum;
                }
                let o = if slot.range == ArpRange::Random { random_octave(&mut self.seed) } else { o };
                let mut newest = [(0u8, 0u8); KEYS];
                for (j, key) in self.keys.iter().rev().take(KEYS).enumerate() {
                    newest[j] = *key;
                }
                let pool: &[(u8, u8)] = match slot.pattern.play {
                    StepPlay::Newest => &newest[..n],
                    StepPlay::NewChord if !self.fresh_keys.is_empty() => &self.fresh_keys,
                    _ => &sorted[..n],
                };
                let pick: &[(u8, u8)] = match (slot.pattern.play, st.key) {
                    (_, None) => &[],
                    (StepPlay::Chord | StepPlay::NewChord, Some(_)) => pool,
                    (_, Some(i)) if (i as usize) < pool.len() => std::slice::from_ref(&pool[i as usize]),
                    (_, Some(i)) if slot.pattern.wrap && !pool.is_empty() => std::slice::from_ref(&pool[i as usize % pool.len()]),
                    _ => &[],
                };
                for &(p, v) in pick.iter().take(KEYS) {
                    notes[count] = (shift(p, o).saturating_add(st.pitch.min(24)).min(127), v);
                    count += 1;
                }
                for note in notes[..count].iter_mut() {
                    note.1 = self.velocity(slot, note.1, st.accent);
                }
            }
            ArpMode::Chord => {
                let o = if slot.range == ArpRange::Random { random_octave(&mut self.seed) } else { octs[k % m] };
                for &(p, v) in &sorted[..n] {
                    notes[count] = (shift(p, o), v);
                    count += 1;
                }
                for note in notes[..count].iter_mut() {
                    note.1 = self.velocity(slot, note.1, 0.0);
                }
            }
            mode => {
                let mut order = std::mem::take(&mut self.order);
                walk(mode, n, &mut order);
                let len = order.len().max(1);
                let total = len * m;
                let fresh_pick = self.step.is_multiple_of(repeats);
                let at = match mode {
                    ArpMode::Random if fresh_pick => (random(&mut self.seed) * total as f32) as usize,
                    ArpMode::RandomNoRepeat if fresh_pick => {
                        let mut at = (random(&mut self.seed) * total as f32) as usize;
                        if total > 1 && at.min(total - 1) == self.last {
                            at = (self.last + 1 + (random(&mut self.seed) * (total - 1) as f32) as usize) % total;
                        }
                        at
                    }
                    ArpMode::Drift if fresh_pick => {
                        let up = random(&mut self.seed) < 0.5;
                        (self.last + if up { 1 } else { total - 1 }) % total
                    }
                    ArpMode::Shuffle => {
                        if self.stale || self.shuffle.len() != total.min(SHUFFLE) {
                            self.shuffle.clear();
                            self.shuffle.extend((0..total.min(SHUFFLE)).map(|i| i as u16));
                            for i in (1..self.shuffle.len()).rev() {
                                let j = ((random(&mut self.seed) * (i + 1) as f32) as usize).min(i);
                                self.shuffle.swap(i, j);
                            }
                            self.stale = false;
                        }
                        self.shuffle.get(k % self.shuffle.len().max(1)).map_or(0, |&i| i as usize)
                    }
                    ArpMode::Random | ArpMode::RandomNoRepeat | ArpMode::Drift => self.last,
                    _ => k % total,
                }
                .min(total - 1);
                self.last = at;
                let o = if slot.range == ArpRange::Random { random_octave(&mut self.seed) } else { octs[at / len] };
                if let Some(&i) = order.get(at % len) {
                    let (p, v) = sorted[i as usize];
                    let v = self.velocity(slot, v, 0.0);
                    notes[0] = (shift(p, o), v);
                    count = 1;
                }
                self.order = order;
            }
        }
        self.decayed += (1.0 - self.decayed) * slot.decay.clamp(0.0, 1.0);
        self.step += 1;
        self.fresh_keys.clear();
        if plays {
            self.emit(&notes[..count], strum, out);
        }
    }

    /// The pattern's next step and the octave it plays in, or none once a one-shot is done.
    fn pattern_step(&mut self, slot: &ArpSlot, m: usize, octs: &[u8; 16]) -> Option<(PatternStep, u8)> {
        let steps = &slot.pattern.steps;
        let len = steps.len();
        if len == 0 {
            return None;
        }
        let nudge = std::mem::take(&mut self.nudge);
        let mut seed = self.seed;
        let mut rand = |n: usize| ((random(&mut seed) * n as f32) as usize).min(n - 1);
        let p = &mut self.pat;
        if p.done {
            return None;
        }
        if !p.begun {
            p.begun = true;
            if slot.pattern.order == StepOrder::RandomEnd {
                p.end = 1 + rand(len);
            }
        } else if p.repeat + 1 < slot.repeats.max(1) {
            p.repeat += 1;
        } else {
            p.repeat = 0;
            match slot.pattern.order {
                StepOrder::Forward => {
                    p.i += 1;
                    if p.i >= len {
                        p.i = 0;
                        p.cycles += 1;
                    }
                }
                StepOrder::Reverse => {
                    if p.i == 0 {
                        p.i = len - 1;
                        p.cycles += 1;
                    } else {
                        p.i -= 1;
                    }
                }
                StepOrder::Pendulum => {
                    if len > 1 {
                        if p.dir > 0 && p.i + 1 >= len {
                            p.dir = -1;
                        } else if p.dir < 0 && p.i == 0 {
                            p.dir = 1;
                            p.cycles += 1;
                        }
                        p.i = (p.i as isize + p.dir as isize) as usize;
                    }
                }
                StepOrder::Random => p.i = rand(len),
                StepOrder::RandomNoRepeat => {
                    if len > 1 {
                        p.i = (p.i + 1 + rand(len - 1)) % len;
                    }
                }
                StepOrder::RandomStart => {
                    p.count += 1;
                    if p.count >= len {
                        p.count = 0;
                        p.i = rand(len);
                        p.cycles += 1;
                    } else {
                        p.i = (p.i + 1) % len;
                    }
                }
                StepOrder::RandomEnd => {
                    p.count += 1;
                    if p.count >= p.end {
                        p.count = 0;
                        p.i = 0;
                        p.end = 1 + rand(len);
                        p.cycles += 1;
                    } else {
                        p.i = (p.i + 1) % len;
                    }
                }
                StepOrder::OneShot => {
                    p.i += 1;
                    if p.i >= len {
                        p.done = true;
                        self.seed = seed;
                        return None;
                    }
                }
                StepOrder::Static => {
                    if nudge {
                        p.i = (p.i + 1) % len;
                    }
                }
            }
        }
        let at = (p.i.min(len - 1), octs[p.cycles % m.max(1)]);
        self.seed = seed;
        Some((steps[at.0], at.1))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ClipRun {
    on: bool,
    wait: f64,
    step: u32,
    frac: f64,
    dir: i8,
    end: u32,
    velocity: f32,
    nudge: bool,
}

/// The clips playing and the notes they hold down.
pub(super) struct SeqRun {
    runs: [ClipRun; CLIPS],
    /// Each held note's pitch, the ticks it has left and its clip.
    pub sounding: Vec<(u8, f64, u8)>,
    transpose: i32,
    held: Vec<u8>,
    seed: u32,
}

impl SeqRun {
    pub fn new() -> SeqRun {
        SeqRun { runs: [ClipRun::default(); CLIPS], sounding: Vec::with_capacity(256), transpose: 0, held: Vec::with_capacity(16), seed: 0x2468_ACE1 }
    }

    pub fn playing(&self) -> bool {
        self.runs.iter().any(|r| r.on)
    }

    /// Clip `k`'s key went down: start it, or stop it if it toggles and is playing.
    pub fn trigger(&mut self, k: usize, velocity: u8, q: &Sequencer, start_in: f64, song_ticks: f64, out: &mut Vec<Ev>) {
        let c = &q.clips[k];
        if self.runs[k].on && !c.hold {
            self.stop(k, out);
            return;
        }
        if !q.poly {
            for j in 0..CLIPS {
                if j != k && self.runs[j].on {
                    self.stop(j, out);
                }
            }
        }
        self.stop(k, out);
        let grid = c.grid.max(1);
        let (_, s1) = span(c);
        let at = start_tick(c, song_ticks);
        let (step, frac) = ((at / grid as f64) as u32, at % grid as f64);
        let step = if c.order == StepOrder::Reverse && c.restart { s1 - 1 } else { step };
        self.runs[k] = ClipRun { on: true, wait: start_in, step, frac, dir: 1, end: s1, velocity: velocity as f32 / 127.0, nudge: false };
    }

    /// Clip `k`'s key came up.
    pub fn untrigger(&mut self, k: usize, q: &Sequencer, out: &mut Vec<Ev>) {
        if q.clips[k].hold {
            self.stop(k, out);
        }
    }

    pub fn stop(&mut self, k: usize, out: &mut Vec<Ev>) {
        self.runs[k].on = false;
        let mut i = 0;
        while i < self.sounding.len() {
            if self.sounding[i].2 as usize == k {
                out.push(Ev::Off(self.sounding.swap_remove(i).0));
            } else {
                i += 1;
            }
        }
    }

    pub fn stop_all(&mut self, out: &mut Vec<Ev>) {
        for k in 0..CLIPS {
            self.stop(k, out);
        }
        self.held.clear();
        self.transpose = 0;
    }

    /// A key outside the trigger octave went down. Returns whether a playing clip took it.
    pub fn key_down(&mut self, pitch: u8, q: &Sequencer) -> bool {
        let mut took = false;
        for (k, r) in self.runs.iter_mut().enumerate() {
            if r.on && q.clips[k].keys != KeySpan::Off {
                took = true;
                r.nudge = true;
            }
        }
        if took {
            self.transpose = pitch as i32 - q.root as i32;
            if !self.held.contains(&pitch) && self.held.len() < self.held.capacity() {
                self.held.push(pitch);
            }
        }
        took
    }

    pub fn key_up(&mut self, pitch: u8, q: &Sequencer) -> bool {
        let had = self.held.contains(&pitch);
        self.held.retain(|&p| p != pitch);
        had && self.runs.iter().enumerate().any(|(k, r)| r.on && q.clips[k].keys != KeySpan::Off)
    }

    fn advance(&mut self, k: usize, c: &Clip) {
        let (s0, s1) = span(c);
        let count = (s1 - s0).max(1);
        let mut seed = self.seed;
        let mut rand = |n: u32| ((random(&mut seed) * n as f32) as u32).min(n.saturating_sub(1));
        let r = &mut self.runs[k];
        let wrap_to = if c.wrap { s0 } else { 0 };
        match c.order {
            StepOrder::Forward | StepOrder::Static => {
                r.step += 1;
                if r.step >= s1 {
                    r.step = wrap_to;
                }
            }
            StepOrder::OneShot => {
                r.step += 1;
                if r.step >= s1 {
                    self.seed = seed;
                    self.runs[k].on = false;
                    return;
                }
            }
            StepOrder::Reverse => r.step = if r.step <= s0 || r.step == 0 { s1 - 1 } else { r.step - 1 },
            StepOrder::Pendulum => {
                if count > 1 {
                    if r.dir > 0 && r.step + 1 >= s1 {
                        r.dir = -1;
                    } else if r.dir < 0 && r.step <= s0 {
                        r.dir = 1;
                    }
                    r.step = (r.step as i64 + r.dir as i64).clamp(s0 as i64, s1 as i64 - 1) as u32;
                }
            }
            StepOrder::Random => r.step = s0 + rand(count),
            StepOrder::RandomNoRepeat => {
                if count > 1 {
                    r.step = s0 + (r.step.saturating_sub(s0) + 1 + rand(count - 1)) % count;
                }
            }
            StepOrder::RandomStart => {
                r.step += 1;
                if r.step >= s1 {
                    r.step = s0 + rand(count);
                }
            }
            StepOrder::RandomEnd => {
                r.step += 1;
                if r.step >= r.end.min(s1) {
                    r.step = wrap_to;
                    r.end = s0 + 1 + rand(count);
                }
            }
        }
        self.seed = seed;
    }

    #[allow(clippy::too_many_arguments)]
    fn fire(&mut self, k: usize, c: &Clip, root: u8, kb: &Keyboard, from: f64, to: f64, out: &mut Vec<Ev>) {
        let grid = c.grid.max(1) as f64;
        let base = self.runs[k].step as f64 * grid;
        let (lo, hi) = (base + from, base + to);
        let first = c.notes.partition_point(|n| (n.at as f64) < lo);
        let mut shifts = [0i32; 16];
        let count = match c.keys {
            KeySpan::Mono => {
                shifts[0] = self.transpose;
                1
            }
            KeySpan::Offset => {
                shifts[0] = self.held.last().map_or(0, |&p| p as i32 - root as i32);
                1
            }
            KeySpan::Poly if !self.held.is_empty() => {
                for (j, &p) in self.held.iter().take(16).enumerate() {
                    shifts[j] = p as i32 - root as i32;
                }
                self.held.len().min(16)
            }
            _ => 1,
        };
        let velocity = self.runs[k].velocity;
        for n in c.notes[first..].iter().take_while(|n| (n.at as f64) < hi) {
            if n.muted || n.at >= c.length {
                continue;
            }
            let v = if c.velocity { (n.velocity as f32 * velocity).round().clamp(1.0, 127.0) as u8 } else { n.velocity.max(1) };
            for &sh in &shifts[..count] {
                let p = kb.map((root as i32 + n.pitch as i32 + c.transpose as i32 + sh).clamp(0, 127) as u8);
                if self.sounding.len() < self.sounding.capacity() {
                    out.push(Ev::On(p, v));
                    self.sounding.push((p, n.length.max(1) as f64, k as u8));
                }
            }
        }
    }

    /// Move every playing clip on `n` frames.
    pub fn tick(&mut self, q: &Sequencer, ticks_per_frame: f64, n: usize, kb: &Keyboard, out: &mut Vec<Ev>) {
        let nf = n as f64;
        let mut i = 0;
        while i < self.sounding.len() {
            let k = self.sounding[i].2 as usize;
            if self.runs[k].wait <= 0.0 {
                self.sounding[i].1 -= ticks_per_frame * nf * q.clips[k].speed.max(0.01) as f64;
            }
            if self.sounding[i].1 <= 0.0 {
                out.push(Ev::Off(self.sounding.swap_remove(i).0));
            } else {
                i += 1;
            }
        }
        for k in 0..CLIPS {
            if !self.runs[k].on {
                continue;
            }
            let c = &q.clips[k];
            let mut left = ticks_per_frame * c.speed.max(0.01) as f64 * nf;
            if self.runs[k].wait > 0.0 {
                self.runs[k].wait -= nf;
                if self.runs[k].wait > 0.0 {
                    continue;
                }
                left = ticks_per_frame * c.speed.max(0.01) as f64 * -self.runs[k].wait;
                self.runs[k].wait = 0.0;
                let from = self.runs[k].frac;
                self.fire(k, c, q.root, kb, from, from, out);
            }
            let grid = c.grid.max(1) as f64;
            if c.order == StepOrder::Static {
                if std::mem::take(&mut self.runs[k].nudge) {
                    self.advance(k, c);
                    self.fire(k, c, q.root, kb, 0.0, grid, out);
                }
                continue;
            }
            let mut from = self.runs[k].frac;
            let mut guard = 0;
            while self.runs[k].on && guard < 64 {
                guard += 1;
                let to = (from + left).min(grid);
                self.fire(k, c, q.root, kb, from, to, out);
                left -= to - from;
                if to >= grid {
                    self.advance(k, c);
                    from = 0.0;
                } else {
                    self.runs[k].frac = to;
                    break;
                }
            }
        }
    }
}

/// The steps a clip loops over: from its start to its end, by its grid.
/// Where in clip `c`, in ticks, it starts when triggered at song position `song_ticks`: its
/// offset when it restarts, or else where the song has got to round its loop.
pub fn start_tick(c: &Clip, song_ticks: f64) -> f64 {
    if c.restart {
        return c.offset.min(c.length.saturating_sub(1)) as f64;
    }
    let grid = c.grid.max(1);
    let (s0, s1) = span(c);
    let loop_ticks = ((s1 - s0) * grid) as f64;
    (song_ticks * c.speed as f64).rem_euclid(loop_ticks.max(1.0)) + (s0 * grid) as f64
}

/// Quarter notes from song position `beats` to the next multiple of `q`, for a quantized start:
/// none when the song isn't playing, `q` is off or it's already on one.
pub fn quantize_wait(beats: f64, q: f64, playing: bool) -> f64 {
    if q <= 0.0 || !playing {
        return 0.0;
    }
    let left = q - beats.rem_euclid(q);
    if left < 1e-6 || q - left < 1e-6 { 0.0 } else { left }
}

fn span(c: &Clip) -> (u32, u32) {
    let grid = c.grid.max(1);
    let end = c.end.clamp(1, c.length.max(1));
    let s1 = end.div_ceil(grid).max(1);
    let s0 = (c.start / grid).min(s1 - 1);
    (s0, s1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(mode: ArpMode, n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        walk(mode, n, &mut v);
        v
    }

    #[test]
    fn each_mode_walks_the_keys_its_own_way() {
        assert_eq!(order(ArpMode::Up, 4), [0, 1, 2, 3]);
        assert_eq!(order(ArpMode::UpDown, 4), [0, 1, 2, 3, 2, 1]);
        assert_eq!(order(ArpMode::DownUp, 4), [3, 2, 1, 0, 1, 2]);
        assert_eq!(order(ArpMode::UpAndDown, 3), [0, 1, 2, 2, 1, 0]);
        assert_eq!(order(ArpMode::ThumbUp, 4), [0, 1, 0, 2, 0, 3]);
        assert_eq!(order(ArpMode::PinkyUp, 4), [0, 3, 1, 3, 2, 3]);
        assert_eq!(order(ArpMode::Converge, 5), [0, 4, 1, 3, 2]);
        assert_eq!(order(ArpMode::Diverge, 5), [2, 3, 1, 4, 0]);
        assert_eq!(order(ArpMode::ConDiverge, 4), [0, 3, 1, 2, 1, 3]);
        assert_eq!(order(ArpMode::ThumbUp, 1), [0]);
        assert_eq!(order(ArpMode::PinkyUpDown, 1), [0]);
    }

    #[test]
    fn a_range_climbs_its_octaves_in_order() {
        let mut o = [0u8; 16];
        let slot = |range, octaves| ArpSlot { range, octaves, ..ArpSlot::default() };
        let n = octaves(&slot(ArpRange::UpDown, 3), &mut o);
        assert_eq!(&o[..n], [0, 1, 2, 1]);
        let n = octaves(&slot(ArpRange::Down, 3), &mut o);
        assert_eq!(&o[..n], [2, 1, 0]);
    }

    fn notes(slot: &ArpSlot, keys: &[u8], steps: usize) -> Vec<Vec<u8>> {
        let mut a = ArpRun::new();
        let mut arp = Arp { on: true, ..Arp::default() };
        arp.slots[0] = slot.clone();
        for &k in keys {
            a.press(k, 100, &arp);
        }
        let t = Timing { step: 16.0, beat: 64.0, start_in: 0.0, swing: 0.0 };
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for _ in 0..steps {
            out.clear();
            a.tick(slot, &t, 16, &mut out);
            let mut on: Vec<u8> = out.iter().filter_map(|e| if let Ev::On(p, _) = e { Some(*p) } else { None }).collect();
            on.sort();
            seen.push(on);
        }
        seen
    }

    #[test]
    fn the_arpeggiator_plays_a_step_each_step_through_its_octaves() {
        let slot = ArpSlot { octaves: 2, ..ArpSlot::default() };
        let got: Vec<u8> = notes(&slot, &[60, 64], 5).into_iter().flatten().collect();
        assert_eq!(got, [60, 64, 72, 76, 60]);
        let slot = ArpSlot { repeats: 2, ..ArpSlot::default() };
        let got: Vec<u8> = notes(&slot, &[60, 64], 4).into_iter().flatten().collect();
        assert_eq!(got, [60, 60, 64, 64]);
        let slot = ArpSlot { chance: 0.0, ..ArpSlot::default() };
        assert!(notes(&slot, &[60, 64], 4).iter().all(Vec::is_empty));
    }

    #[test]
    fn a_pattern_picks_keys_by_place_and_rests_or_wraps() {
        let steps = vec![PatternStep { key: Some(2), ..PatternStep::default() }, PatternStep { key: None, ..PatternStep::default() }, PatternStep { key: Some(0), pitch: 12, ..PatternStep::default() }];
        let mut slot = ArpSlot { mode: ArpMode::Pattern, pattern: Pattern { steps, ..Pattern::default() }, ..ArpSlot::default() };
        assert_eq!(notes(&slot, &[60, 64], 4), [vec![60], vec![], vec![72], vec![60]], "key 2 of two wraps to the lowest");
        slot.pattern.wrap = false;
        assert_eq!(notes(&slot, &[60, 64], 3), [vec![], vec![], vec![72]]);
        slot.pattern.play = StepPlay::Chord;
        assert_eq!(notes(&slot, &[60, 64], 1), [vec![60, 64]]);
        slot.pattern.play = StepPlay::Held;
        slot.pattern.order = StepOrder::OneShot;
        assert_eq!(notes(&slot, &[60, 64], 5)[3..], [Vec::<u8>::new(), Vec::new()], "once through, then quiet");
    }

    #[test]
    fn clip_operations_do_what_they_say() {
        let kb = Keyboard { scale: Scale::Major, ..Keyboard::default() };
        let mut c = Clip::default();
        c.toggle(0, 0, 100);
        c.toggle(TICKS, 1, 100);
        c.apply(ClipOp::ConformToScale, &[], &kb);
        assert!(c.notes.iter().all(|n| n.pitch == 0), "C♯ goes down to C");
        c.apply(ClipOp::Legato, &[], &kb);
        assert_eq!(c.notes[0].length, TICKS);
        let chosen = c.apply(ClipOp::Duplicate, &[0, 1], &kb);
        assert_eq!(c.notes.len(), 4);
        assert_eq!(chosen.len(), 2);
        c.apply(ClipOp::Chop, &[0], &kb);
        assert_eq!(c.notes.len(), 7, "a beat cut into sixteenths");
        c.apply(ClipOp::Mute, &[0], &kb);
        assert!(c.notes[0].muted);
        let mut c = Clip::default();
        c.notes.push(ClipNote { at: 10, length: 20, pitch: 0, velocity: 100, muted: false });
        c.apply(ClipOp::Quantize(1.0), &[], &kb);
        assert_eq!(c.notes[0].at, 0);
        c.apply(ClipOp::ScaleClip(2.0), &[], &kb);
        assert_eq!((c.length, c.notes[0].length), (8 * TICKS, 40));
    }
}
