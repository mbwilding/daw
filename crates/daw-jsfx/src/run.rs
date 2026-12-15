//! Compiled EEL2 and the machine it runs on. Running never allocates, locks or formats: every
//! buffer it touches is made when the machine is.

use crate::parse::Bin;
use crate::{fft, file, text};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// How close two values must be for `==` to call them equal, and how far from zero a value
/// must be to count as true. Memory addresses are rounded up by it too.
pub const CLOSE: f64 = 0.00001;
/// The most times `loop` and `while` go round.
pub const MAX_LOOP: i64 = 1 << 20;

pub fn truthy(v: f64) -> bool {
    v.abs() >= CLOSE
}

/// A summed memory address as a slot, rounded as the host does: plus 0.00001, then truncated.
/// Negative and unordered addresses give `usize::MAX`, which no buffer reaches.
pub fn slot(v: f64) -> usize {
    let v = v + CLOSE;
    if v >= 0.0 { v as usize } else { usize::MAX }
}

fn count(v: f64) -> i64 {
    let v = v + CLOSE;
    if v >= 1.0 { (v as i64).min(MAX_LOOP) } else { 0 }
}

#[derive(Clone, Debug)]
pub enum Node {
    Num(f64),
    Var(u32),
    /// A variable picked at run time: slot `base + i` for `lo <= i < hi`, as `spl(n)` and `slider(n)`.
    VarAt(u32, u32, u32, Box<Node>),
    Global(u32),
    Mem(Box<Node>),
    GMem(Box<Node>),
    SetVar(u32, Box<Node>),
    UpdateVar(Bin, u32, Box<Node>),
    Set(Box<Place>, Box<Node>),
    Update(Bin, Box<Place>, Box<Node>),
    Bin(Bin, Box<Node>, Box<Node>),
    Neg(Box<Node>),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    If(Box<Node>, Box<Node>, Box<Node>),
    /// `c ? x` with no else: the condition's own value when it's false.
    When(Box<Node>, Box<Node>),
    Seq(Box<[Node]>),
    Loop(Box<Node>, Box<Node>),
    While(Box<Node>),
    WhileDo(Box<Node>, Box<Node>),
    F1(fn(f64) -> f64, Box<Node>),
    F2(fn(f64, f64) -> f64, Box<Node>, Box<Node>),
    Ext(Ext, Box<[Node]>, Box<[Place]>),
}

/// Somewhere a value can be written.
#[derive(Clone, Debug)]
pub enum Place {
    Var(u32),
    VarAt(u32, u32, u32, Box<Node>),
    Global(u32),
    Mem(Box<Node>),
    GMem(Box<Node>),
    Cond(Box<Node>, Box<Place>, Box<Place>),
    /// Somewhere found after running some code, as `f(x = 0)` writes to `x` once it's set.
    After(Box<Node>, Box<Place>),
    /// Nowhere: writes are dropped and reads give zero.
    Temp,
    /// A number: reads give it and writes are dropped, as `file_var(0, 7)` writes 7.
    Const(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Addr {
    Var(usize),
    Ram(usize),
    GMem(usize),
    Global(usize),
    Const(f64),
    None,
}

/// Built-ins that need the machine rather than just their arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ext {
    Rand,
    Memcpy,
    Memset,
    Freembuf,
    MemGetValues,
    MemSetValues,
    MemMultiplySum,
    MemInsertShuffle,
    MemTop,
    StackPush,
    StackPop,
    StackPeek,
    StackExch,
    /// `sliderchange` and `slider_automate`: changes are found by comparing values after each
    /// block, so these only hand back their argument.
    Pass,
    SliderShow,
    MidiRecv,
    MidiSend,
    MidiSendBuf,
    MidiRecvBuf,
    MidiSyx,
    Fft,
    Ifft,
    FftReal,
    IfftReal,
    FftPermute,
    FftIpermute,
    ConvolveC,
    Mdct,
    Imdct,
    FileOpen,
    FileClose,
    FileRewind,
    FileVar,
    FileMem,
    FileAvail,
    FileRiff,
    FileText,
    FileString,
    Strlen,
    Strcpy,
    Strcat,
    Strcmp,
    Stricmp,
    Strncmp,
    Strnicmp,
    Strncpy,
    Strncat,
    StrGetchar,
    StrSetchar,
    StrcpyFrom,
    StrcpySubstr,
    Sprintf,
    Printf,
    AtomicSetifequal,
    AtomicExch,
    AtomicAdd,
    AtomicSet,
    AtomicGet,
    /// Something with no meaning here, such as drawing: always zero.
    Zero,
    /// The host's channel count.
    HostChannels,
    /// `slider_next_chg`: no changes are queued within a block.
    NoChange,
    /// Drawing, which only does anything on a machine with a [`crate::gfx::Gfx`].
    Gfx(crate::gfx::Op),
}

/// A MIDI message at a frame within the block. A SysEx message has status `0xF0`, and the
/// other two bytes say where its bytes, from `F0` to `F7`, start in the block's SysEx buffer:
/// [`MidiEvent::sysex`] makes one and [`sysex_at`] finds its bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiEvent {
    pub frame: u32,
    pub data: [u8; 3],
}

impl MidiEvent {
    /// A SysEx message whose bytes start at `at` in the block's SysEx buffer.
    pub fn sysex(frame: u32, at: usize) -> MidiEvent {
        MidiEvent { frame, data: [0xF0, at as u8, (at >> 8) as u8] }
    }

    /// Where a SysEx message's bytes start, when it is one.
    pub fn sysex_start(&self) -> Option<usize> {
        (self.data[0] == 0xF0).then(|| self.data[1] as usize | (self.data[2] as usize) << 8)
    }
}

/// The SysEx message starting at `at` in `bytes`: up to and including its `F7`.
pub fn sysex_at(bytes: &[u8], at: usize) -> &[u8] {
    let rest = bytes.get(at..).unwrap_or(&[]);
    &rest[..rest.iter().position(|&b| b == 0xF7).map_or(rest.len(), |e| e + 1)]
}

pub const MIDI_MAX: usize = 1024;
/// Room for a block's SysEx bytes, each way: as far as [`MidiEvent::sysex`] can point.
pub const SYSEX: usize = 1 << 16;

pub struct Midi {
    pub input: Box<[MidiEvent]>,
    pub in_len: usize,
    pub in_pos: usize,
    pub output: Box<[MidiEvent]>,
    pub out_len: usize,
    /// The SysEx bytes the input's events point into, and how many there are.
    pub syx_in: Box<[u8]>,
    pub syx_in_len: usize,
    /// The SysEx bytes the output's events point into, and how many there are.
    pub syx_out: Box<[u8]>,
    pub syx_out_len: usize,
    /// Where the piece of the block being run starts, when a block is cut at slider changes:
    /// the code reads and sends frames from it.
    pub base: u32,
}

impl Midi {
    fn new() -> Self {
        let events = || vec![MidiEvent::default(); MIDI_MAX].into_boxed_slice();
        Midi { input: events(), in_len: 0, in_pos: 0, output: events(), out_len: 0, syx_in: Box::new([]), syx_in_len: 0, syx_out: Box::new([]), syx_out_len: 0, base: 0 }
    }

    /// A frame the code reads, from where the piece starts.
    fn local(&self, frame: u32) -> f64 {
        frame.saturating_sub(self.base) as f64
    }

    /// A frame the code sends at, from the block's start.
    fn global(&self, frame: f64) -> u32 {
        (frame.max(0.0) as u32).saturating_add(self.base)
    }

    /// Make room for SysEx both ways. Not for the audio thread.
    pub fn with_sysex(&mut self) {
        self.syx_in = vec![0; SYSEX].into_boxed_slice();
        self.syx_out = vec![0; SYSEX].into_boxed_slice();
    }

    pub fn send(&mut self, e: MidiEvent) {
        if self.out_len < self.output.len() {
            self.output[self.out_len] = e;
            self.out_len += 1;
        }
    }

    /// Send a SysEx message, adding the `F0` and `F7` around `payload` when it lacks them.
    /// Dropped when there's no room left.
    pub fn send_sysex(&mut self, frame: u32, payload: impl ExactSizeIterator<Item = u8> + Clone) -> bool {
        let mut bytes = payload.clone();
        let first = bytes.next();
        let last = bytes.last().or(first);
        let len = payload.len() + usize::from(first != Some(0xF0)) + usize::from(last != Some(0xF7));
        let at = self.syx_out_len;
        if self.out_len >= self.output.len() || at + len > self.syx_out.len() || len < 2 {
            return false;
        }
        let out = &mut self.syx_out[at..at + len];
        let mut i = 0;
        if first != Some(0xF0) {
            out[0] = 0xF0;
            i = 1;
        }
        for b in payload {
            out[i] = b;
            i += 1;
        }
        if i < len {
            out[i] = 0xF7;
        }
        self.syx_out_len += len;
        self.send(MidiEvent::sysex(frame, at));
        true
    }

    /// Pass an input event on to the output, bringing its SysEx bytes with it.
    pub fn pass(&mut self, e: MidiEvent) {
        match e.sysex_start() {
            Some(at) => {
                let Midi { syx_in, syx_in_len, syx_out, syx_out_len, output, out_len, .. } = self;
                let bytes = sysex_at(&syx_in[..*syx_in_len], at);
                let to = *syx_out_len;
                if *out_len < output.len() && to + bytes.len() <= syx_out.len() && !bytes.is_empty() {
                    syx_out[to..to + bytes.len()].copy_from_slice(bytes);
                    *syx_out_len += bytes.len();
                    output[*out_len] = MidiEvent::sysex(e.frame, to);
                    *out_len += 1;
                }
            }
            None => self.send(e),
        }
    }

    /// The bytes of an input SysEx event.
    pub fn sysex_in(&self, e: MidiEvent) -> &[u8] {
        e.sysex_start().map_or(&[], |at| sysex_at(&self.syx_in[..self.syx_in_len], at))
    }
}

/// Memory shared between effects by name, as `gmem[]`.
pub struct Shared(pub Box<[AtomicU64]>);

impl Shared {
    /// Zeroed memory the system hands over untouched, so only what's used takes room.
    pub fn new(slots: usize) -> Self {
        // SAFETY: all zero bits are a valid `AtomicU64`.
        Shared(unsafe { Box::<[AtomicU64]>::new_zeroed_slice(slots).assume_init() })
    }
}

/// Everything a running effect reads and writes.
pub struct Machine {
    pub vars: Box<[f64]>,
    pub ram: Box<[f64]>,
    pub gmem: Option<Arc<Shared>>,
    pub globals: Box<[Arc<AtomicU64>]>,
    pub stack: Box<[f64]>,
    pub sp: usize,
    pub rng: u64,
    pub midi: Midi,
    pub text: text::Text,
    pub scratch: Vec<u8>,
    pub files: file::Files,
    pub fft: Option<&'static fft::Tables>,
    /// Room for the MDCT's input, when the effect uses it.
    pub work: Box<[f64]>,
    /// What `printf` writes, while the preprocessor runs.
    pub print: Option<String>,
    /// What `@gfx` draws on, on the machine that draws.
    pub gfx: Option<Box<crate::gfx::Gfx>>,
}

impl Machine {
    pub fn new(vars: usize, ram: usize) -> Self {
        Machine {
            vars: vec![0.0; vars].into_boxed_slice(),
            ram: vec![0.0; ram].into_boxed_slice(),
            gmem: None,
            globals: Box::new([]),
            stack: vec![0.0; 4096].into_boxed_slice(),
            sp: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            midi: Midi::new(),
            text: text::Text::default(),
            scratch: Vec::with_capacity(text::SCRATCH),
            files: file::Files::default(),
            fft: None,
            work: Box::new([]),
            print: None,
            gfx: None,
        }
    }

    /// Make room for `n` variables, keeping their values. Not for the audio thread.
    pub fn fit(&mut self, n: usize) {
        if n > self.vars.len() {
            let mut v = std::mem::take(&mut self.vars).into_vec();
            v.resize(n, 0.0);
            self.vars = v.into_boxed_slice();
        }
    }

    fn addr(&mut self, p: &Place) -> Addr {
        match p {
            Place::Var(i) => Addr::Var(*i as usize),
            &Place::VarAt(base, lo, hi, ref i) => {
                let k = slot(i.eval(self));
                if k >= lo as usize && k < hi as usize { Addr::Var(base as usize + k - lo as usize) } else { Addr::None }
            }
            Place::Global(i) => Addr::Global(*i as usize),
            Place::Mem(a) => {
                let s = slot(a.eval(self));
                if s < self.ram.len() { Addr::Ram(s) } else { Addr::None }
            }
            Place::GMem(a) => {
                let s = slot(a.eval(self));
                if self.gmem.as_ref().is_some_and(|g| s < g.0.len()) { Addr::GMem(s) } else { Addr::None }
            }
            Place::Cond(c, a, b) => {
                if truthy(c.eval(self)) {
                    self.addr(a)
                } else {
                    self.addr(b)
                }
            }
            Place::After(n, p) => {
                n.eval(self);
                self.addr(p)
            }
            Place::Temp => Addr::None,
            &Place::Const(v) => Addr::Const(v),
        }
    }

    fn read(&self, a: Addr) -> f64 {
        match a {
            Addr::Var(i) => self.vars[i],
            Addr::Ram(i) => self.ram[i],
            Addr::GMem(i) => self.gmem.as_ref().map_or(0.0, |g| f64::from_bits(g.0[i].load(Ordering::Relaxed))),
            Addr::Global(i) => f64::from_bits(self.globals[i].load(Ordering::Relaxed)),
            Addr::Const(v) => v,
            Addr::None => 0.0,
        }
    }

    fn write(&mut self, a: Addr, v: f64) {
        match a {
            Addr::Var(i) => self.vars[i] = v,
            Addr::Ram(i) => self.ram[i] = v,
            Addr::GMem(i) => {
                if let Some(g) = &self.gmem {
                    g.0[i].store(v.to_bits(), Ordering::Relaxed);
                }
            }
            Addr::Global(i) => self.globals[i].store(v.to_bits(), Ordering::Relaxed),
            Addr::Const(_) | Addr::None => {}
        }
    }

    pub fn get(&mut self, p: &Place) -> f64 {
        let a = self.addr(p);
        self.read(a)
    }

    pub fn put(&mut self, p: &Place, v: f64) {
        let a = self.addr(p);
        self.write(a, v);
    }

    /// The memory from `start` for up to `len` slots, cut to what exists.
    pub fn span(&self, start: f64, len: f64) -> std::ops::Range<usize> {
        let s = slot(start).min(self.ram.len());
        let n = if len >= 1.0 { len as usize } else { 0 };
        s..s.saturating_add(n).min(self.ram.len())
    }

    fn random(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }

    fn ext(&mut self, e: Ext, v: &[Node], p: &[Place]) -> f64 {
        let arg = |m: &mut Machine, i: usize| v.get(i).map_or(0.0, |n| n.eval(m));
        match e {
            Ext::Rand => {
                let x = arg(self, 0);
                self.random() * if x < 1.0 { 1.0 } else { x }
            }
            Ext::Memcpy => {
                let (dst, src, len) = (arg(self, 0), arg(self, 1), arg(self, 2));
                let d = self.span(dst, len);
                let s = self.span(src, len);
                let n = d.len().min(s.len());
                self.ram.copy_within(s.start..s.start + n, d.start);
                dst
            }
            Ext::Memset => {
                let (dst, val, len) = (arg(self, 0), arg(self, 1), arg(self, 2));
                let r = self.span(dst, len);
                self.ram[r].fill(val);
                dst
            }
            Ext::Freembuf => arg(self, 0),
            Ext::MemGetValues => {
                let at = slot(arg(self, 0));
                for (i, place) in p.iter().enumerate() {
                    let x = self.ram.get(at.wrapping_add(i)).copied().unwrap_or(0.0);
                    self.put(place, x);
                }
                p.len() as f64
            }
            Ext::MemSetValues => {
                let at = slot(arg(self, 0));
                for (i, n) in v.iter().enumerate().skip(1) {
                    let x = n.eval(self);
                    if let Some(s) = self.ram.get_mut(at.wrapping_add(i - 1)) {
                        *s = x;
                    }
                }
                (v.len().saturating_sub(1)) as f64
            }
            Ext::MemMultiplySum => {
                let (a, b, len) = (arg(self, 0), arg(self, 1), arg(self, 2));
                let ra = self.span(a, len);
                let x = &self.ram[ra.clone()];
                if b < 0.0 {
                    match b as i64 {
                        -1 => x.iter().map(|v| v * v).sum(),
                        -2 => x.iter().map(|v| v.abs()).sum(),
                        _ => x.iter().sum(),
                    }
                } else {
                    let rb = self.span(b, len);
                    let n = ra.len().min(rb.len());
                    self.ram[ra.start..ra.start + n].iter().zip(&self.ram[rb.start..rb.start + n]).map(|(a, b)| a * b).sum()
                }
            }
            Ext::MemInsertShuffle => {
                let (buf, len, value) = (arg(self, 0), arg(self, 1), arg(self, 2));
                let r = self.span(buf, len);
                if r.is_empty() {
                    return 0.0;
                }
                let last = self.ram[r.end - 1];
                self.ram.copy_within(r.start..r.end - 1, r.start + 1);
                self.ram[r.start] = value;
                last
            }
            Ext::MemTop => self.ram.len() as f64,
            Ext::StackPush => {
                let x = arg(self, 0);
                let n = self.stack.len();
                self.stack[self.sp % n] = x;
                self.sp = (self.sp + 1) % n;
                x
            }
            Ext::StackPop => {
                let n = self.stack.len();
                self.sp = (self.sp + n - 1) % n;
                let x = self.stack[self.sp];
                if let Some(place) = p.first() {
                    self.put(place, x);
                }
                x
            }
            Ext::StackPeek => {
                let n = self.stack.len();
                let k = slot(arg(self, 0)) % n;
                self.stack[(self.sp + n * 2 - 1 - k) % n]
            }
            Ext::StackExch => {
                let n = self.stack.len();
                let top = (self.sp + n - 1) % n;
                let Some(place) = p.first() else { return 0.0 };
                let x = self.get(place);
                let old = std::mem::replace(&mut self.stack[top], x);
                self.put(place, old);
                old
            }
            Ext::Pass => arg(self, 0),
            Ext::SliderShow => 1.0,
            Ext::MidiRecv => {
                let e = loop {
                    if self.midi.in_pos >= self.midi.in_len {
                        return 0.0;
                    }
                    let e = self.midi.input[self.midi.in_pos];
                    self.midi.in_pos += 1;
                    if e.sysex_start().is_none() {
                        break e;
                    }
                    self.midi.pass(e);
                };
                let [a, b, c] = e.data.map(f64::from);
                let at = self.midi.local(e.frame);
                let vals: [f64; 4] = if p.len() >= 4 { [at, a, b, c] } else { [at, a, b + c * 256.0, 0.0] };
                for (place, x) in p.iter().zip(vals) {
                    self.put(place, x);
                }
                1.0
            }
            Ext::MidiSend => {
                let frame = arg(self, 0);
                let a = arg(self, 1);
                let (b, c) = if v.len() >= 4 {
                    (arg(self, 2), arg(self, 3))
                } else {
                    let bc = arg(self, 2) as i64;
                    ((bc & 0xff) as f64, ((bc >> 8) & 0xff) as f64)
                };
                self.midi.send(MidiEvent { frame: self.midi.global(frame), data: [a as i64 as u8, b as i64 as u8, c as i64 as u8] });
                a
            }
            Ext::MidiSendBuf | Ext::MidiSyx => {
                let (frame, buf, len) = (arg(self, 0), arg(self, 1), arg(self, 2));
                let r = self.span(buf, len);
                let frame = self.midi.global(frame);
                let bytes = self.ram[r.clone()].iter().map(|x| *x as i64 as u8);
                let first = self.ram.get(r.start).map_or(0, |x| *x as i64 as u8);
                if e == Ext::MidiSendBuf && (1..=3).contains(&r.len()) && (0x80..0xF0).contains(&first) {
                    let mut data = [0u8; 3];
                    for (d, x) in data.iter_mut().zip(bytes) {
                        *d = x;
                    }
                    self.midi.send(MidiEvent { frame, data });
                    return r.len() as f64;
                }
                if !r.is_empty() && self.midi.send_sysex(frame, bytes) { r.len() as f64 } else { 0.0 }
            }
            Ext::MidiRecvBuf => {
                let (buf, max) = (arg(self, 0), arg(self, 1));
                if self.midi.in_pos >= self.midi.in_len {
                    return 0.0;
                }
                let e = self.midi.input[self.midi.in_pos];
                let len = if e.sysex_start().is_some() { self.midi.sysex_in(e).len() } else { midi_len(e.data[0]) };
                let r = self.span(buf, len as f64);
                if (max as usize) < len || r.len() < len || len == 0 {
                    return 0.0;
                }
                self.midi.in_pos += 1;
                let Machine { midi, ram, .. } = self;
                let bytes = if e.sysex_start().is_some() { midi.sysex_in(e) } else { &e.data[..len] };
                for (s, d) in ram[r].iter_mut().zip(bytes) {
                    *s = *d as f64;
                }
                if let Some(place) = p.first() {
                    let at = self.midi.local(e.frame);
                    self.put(place, at);
                }
                len as f64
            }
            Ext::Fft | Ext::Ifft | Ext::FftReal | Ext::IfftReal | Ext::FftPermute | Ext::FftIpermute | Ext::ConvolveC | Ext::Mdct | Ext::Imdct => {
                let (a, b, c) = (arg(self, 0), arg(self, 1), arg(self, 2));
                fft::call(self, e, a, b, c)
            }
            Ext::FileOpen | Ext::FileClose | Ext::FileRewind | Ext::FileVar | Ext::FileMem | Ext::FileAvail | Ext::FileRiff | Ext::FileText | Ext::FileString => file::call(self, e, v, p),
            Ext::Strlen
            | Ext::Strcpy
            | Ext::Strcat
            | Ext::Strcmp
            | Ext::Stricmp
            | Ext::Strncmp
            | Ext::Strnicmp
            | Ext::Strncpy
            | Ext::Strncat
            | Ext::StrGetchar
            | Ext::StrSetchar
            | Ext::StrcpyFrom
            | Ext::StrcpySubstr
            | Ext::Sprintf
            | Ext::Printf => text::call(self, e, v),
            Ext::AtomicSetifequal => {
                let (Some(place), Some(new), Some(cmp)) = (p.first(), v.first(), v.get(1)) else { return 0.0 };
                let (new, cmp) = (new.eval(self), cmp.eval(self));
                let old = self.get(place);
                if old == cmp {
                    self.put(place, new);
                }
                old
            }
            Ext::AtomicExch => {
                let (Some(place), Some(new)) = (p.first(), v.first()) else { return 0.0 };
                let new = new.eval(self);
                let old = self.get(place);
                self.put(place, new);
                old
            }
            Ext::AtomicAdd => {
                let (Some(place), Some(d)) = (p.first(), v.first()) else { return 0.0 };
                let d = d.eval(self);
                let x = self.get(place) + d;
                self.put(place, x);
                x
            }
            Ext::AtomicSet => {
                let (Some(place), Some(x)) = (p.first(), v.first()) else { return 0.0 };
                let x = x.eval(self);
                self.put(place, x);
                x
            }
            Ext::AtomicGet => p.first().map_or(0.0, |place| self.get(place)),
            Ext::Zero => {
                for n in v {
                    n.eval(self);
                }
                0.0
            }
            Ext::HostChannels => 2.0,
            Ext::NoChange => -1.0,
            Ext::Gfx(op) => crate::gfx::call(self, op, v, p),
        }
    }
}

/// How many bytes a MIDI message with this status byte has.
pub fn midi_len(status: u8) -> usize {
    match status & 0xf0 {
        0xc0 | 0xd0 => 2,
        0xf0 => match status {
            0xf1 | 0xf3 => 2,
            0xf2 => 3,
            _ => 1,
        },
        _ => 3,
    }
}

pub fn apply(op: Bin, a: f64, b: f64) -> f64 {
    let flag = |c: bool| if c { 1.0 } else { 0.0 };
    match op {
        Bin::Add => a + b,
        Bin::Sub => a - b,
        Bin::Mul => a * b,
        Bin::Div => a / b,
        Bin::Mod => {
            let d = b.abs() as i64;
            if d == 0 { 0.0 } else { (a.abs() as i64 % d) as f64 }
        }
        Bin::Pow => a.powf(b),
        Bin::Shl => ((a as i32).wrapping_shl(b as i32 as u32)) as f64,
        Bin::Shr => ((a as i32).wrapping_shr(b as i32 as u32)) as f64,
        Bin::Or => ((a as i64) | (b as i64)) as f64,
        Bin::And => ((a as i64) & (b as i64)) as f64,
        Bin::Xor => ((a as i64) ^ (b as i64)) as f64,
        Bin::Eq => flag((a - b).abs() < CLOSE),
        Bin::Ne => flag((a - b).abs() >= CLOSE),
        Bin::ExactEq => flag(a == b),
        Bin::ExactNe => flag(a != b),
        Bin::Lt => flag(a < b),
        Bin::Gt => flag(a > b),
        Bin::Le => flag(a <= b),
        Bin::Ge => flag(a >= b),
    }
}

impl Node {
    pub fn eval(&self, m: &mut Machine) -> f64 {
        match self {
            Node::Num(v) => *v,
            Node::Var(i) => m.vars[*i as usize],
            &Node::VarAt(base, lo, hi, ref i) => {
                let k = slot(i.eval(m));
                if k >= lo as usize && k < hi as usize { m.vars[base as usize + k - lo as usize] } else { 0.0 }
            }
            Node::Global(i) => f64::from_bits(m.globals[*i as usize].load(Ordering::Relaxed)),
            Node::Mem(a) => {
                let s = slot(a.eval(m));
                m.ram.get(s).copied().unwrap_or(0.0)
            }
            Node::GMem(a) => {
                let s = slot(a.eval(m));
                m.gmem.as_ref().and_then(|g| g.0.get(s)).map_or(0.0, |x| f64::from_bits(x.load(Ordering::Relaxed)))
            }
            Node::SetVar(i, v) => {
                let v = v.eval(m);
                m.vars[*i as usize] = v;
                v
            }
            Node::UpdateVar(op, i, v) => {
                let v = v.eval(m);
                let r = apply(*op, m.vars[*i as usize], v);
                m.vars[*i as usize] = r;
                r
            }
            Node::Set(p, v) => {
                let a = m.addr(p);
                let v = v.eval(m);
                m.write(a, v);
                v
            }
            Node::Update(op, p, v) => {
                let a = m.addr(p);
                let v = v.eval(m);
                let r = apply(*op, m.read(a), v);
                m.write(a, r);
                r
            }
            Node::Bin(op, a, b) => {
                let a = a.eval(m);
                apply(*op, a, b.eval(m))
            }
            Node::Neg(a) => -a.eval(m),
            Node::Not(a) => {
                if truthy(a.eval(m)) {
                    0.0
                } else {
                    1.0
                }
            }
            Node::And(a, b) => {
                if truthy(a.eval(m)) && truthy(b.eval(m)) {
                    1.0
                } else {
                    0.0
                }
            }
            Node::Or(a, b) => {
                if truthy(a.eval(m)) || truthy(b.eval(m)) {
                    1.0
                } else {
                    0.0
                }
            }
            Node::If(c, t, e) => {
                if truthy(c.eval(m)) {
                    t.eval(m)
                } else {
                    e.eval(m)
                }
            }
            Node::When(c, t) => {
                let c = c.eval(m);
                if truthy(c) { t.eval(m) } else { c }
            }
            Node::Seq(items) => {
                let mut v = 0.0;
                for n in items.iter() {
                    v = n.eval(m);
                }
                v
            }
            Node::Loop(n, body) => {
                let mut v = 0.0;
                for _ in 0..count(n.eval(m)) {
                    v = body.eval(m);
                }
                v
            }
            Node::While(body) => {
                let mut n = 0;
                loop {
                    let v = body.eval(m);
                    n += 1;
                    if !truthy(v) || n >= MAX_LOOP {
                        return v;
                    }
                }
            }
            Node::WhileDo(c, body) => {
                let mut v = 0.0;
                let mut n = 0;
                while n < MAX_LOOP && truthy(c.eval(m)) {
                    v = body.eval(m);
                    n += 1;
                }
                v
            }
            Node::F1(f, a) => f(a.eval(m)),
            Node::F2(f, a, b) => {
                let a = a.eval(m);
                f(a, b.eval(m))
            }
            Node::Ext(e, v, p) => m.ext(*e, v, p),
        }
    }
}
