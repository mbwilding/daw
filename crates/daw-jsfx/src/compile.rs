//! The syntax tree as nodes ready to run: names become variable slots, user functions are
//! inlined at each call with their namespaces worked out, and constants are folded.

use crate::Error;
use crate::parse::{Ast, Bin, Function};
use crate::run::{Ext, Node, Place, apply};
use std::collections::HashMap;
use std::rc::Rc;

pub const SPL0: u32 = 0;
pub const SLIDER1: u32 = 64;
pub const SLIDERS: u32 = 256;
/// Variables the host reads or sets, in this order after the sliders.
pub const SPECIAL: [&str; 41] = [
    "srate",
    "num_ch",
    "samplesblock",
    "tempo",
    "play_state",
    "play_position",
    "beat_position",
    "ts_num",
    "ts_denom",
    "pdc_delay",
    "pdc_bot_ch",
    "pdc_top_ch",
    "pdc_midi",
    "ext_noinit",
    "ext_nodenorm",
    "ext_tail_size",
    "trigger",
    "midi_bus",
    "ext_midi_bus",
    "ext_gr_meter",
    "ext_reset_mode",
    "gfx_r",
    "gfx_g",
    "gfx_b",
    "gfx_a",
    "gfx_a2",
    "gfx_w",
    "gfx_h",
    "gfx_x",
    "gfx_y",
    "gfx_mode",
    "gfx_clear",
    "gfx_texth",
    "gfx_dest",
    "gfx_ext_retina",
    "gfx_ext_flags",
    "mouse_x",
    "mouse_y",
    "mouse_cap",
    "mouse_wheel",
    "mouse_hwheel",
];

/// The slot of one of the [`SPECIAL`] variables.
pub const fn special(i: usize) -> u32 {
    SLIDER1 + SLIDERS + i as u32
}

pub const SRATE: u32 = special(0);
pub const NUM_CH: u32 = special(1);
pub const SAMPLESBLOCK: u32 = special(2);
pub const TEMPO: u32 = special(3);
pub const PLAY_STATE: u32 = special(4);
pub const PLAY_POSITION: u32 = special(5);
pub const BEAT_POSITION: u32 = special(6);
pub const TS_NUM: u32 = special(7);
pub const TS_DENOM: u32 = special(8);
pub const PDC_DELAY: u32 = special(9);
pub const EXT_NOINIT: u32 = special(13);
pub const EXT_NODENORM: u32 = special(14);

/// Which built-ins with machine state a program uses, so a machine only makes room for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    pub gmem: bool,
    pub strings: bool,
    pub fft: bool,
    pub mdct: bool,
}

/// Names shared by every section of one effect.
pub struct Compiler {
    vars: HashMap<String, u32>,
    pub count: u32,
    /// `_global.` variables, shared by every effect.
    pub globals: Vec<String>,
    /// Literals and named strings, as handles from [`crate::text::NAMED`].
    pub strings: Vec<String>,
    named: HashMap<String, u32>,
    funcs: HashMap<String, Rc<Function>>,
    pub uses: Uses,
    temps: u32,
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

enum Res {
    Local(u32),
    Name(String),
}

struct Scope {
    func: String,
    ns: String,
    locals: HashMap<String, u32>,
    instance: Vec<String>,
    spaces: HashMap<String, String>,
    globals: Option<Vec<String>>,
}

/// What kind of argument each position of a built-in takes: `v` a value, `p` somewhere to
/// write. A trailing `*` repeats the kind before it.
fn spec(name: &str) -> Option<(Ext, &'static str)> {
    Some(match name {
        "rand" => (Ext::Rand, "v"),
        "memcpy" => (Ext::Memcpy, "vvv"),
        "memset" => (Ext::Memset, "vvv"),
        "freembuf" => (Ext::Freembuf, "v"),
        "mem_get_values" => (Ext::MemGetValues, "vp*"),
        "mem_set_values" => (Ext::MemSetValues, "v*"),
        "mem_multiply_sum" => (Ext::MemMultiplySum, "vvv"),
        "mem_insert_shuffle" => (Ext::MemInsertShuffle, "vvv"),
        "__memtop" => (Ext::MemTop, ""),
        "stack_push" => (Ext::StackPush, "v"),
        "stack_pop" => (Ext::StackPop, "p"),
        "stack_peek" => (Ext::StackPeek, "v"),
        "stack_exch" => (Ext::StackExch, "p"),
        "sliderchange" | "slider_automate" | "__denormal_likely" | "__denormal_unlikely" => (Ext::Pass, "v*"),
        "slider_show" => (Ext::SliderShow, "v*"),
        "midirecv" => (Ext::MidiRecv, "p*"),
        "midisend" => (Ext::MidiSend, "v*"),
        "midisend_buf" => (Ext::MidiSendBuf, "vvv"),
        "midirecv_buf" => (Ext::MidiRecvBuf, "pvv"),
        "midisyx" => (Ext::MidiSyx, "vvv"),
        "fft" => (Ext::Fft, "vv"),
        "ifft" => (Ext::Ifft, "vv"),
        "fft_real" => (Ext::FftReal, "vv"),
        "ifft_real" => (Ext::IfftReal, "vv"),
        "fft_permute" => (Ext::FftPermute, "vv"),
        "fft_ipermute" => (Ext::FftIpermute, "vv"),
        "convolve_c" => (Ext::ConvolveC, "vvv"),
        "mdct" => (Ext::Mdct, "vv"),
        "imdct" => (Ext::Imdct, "vv"),
        "file_open" => (Ext::FileOpen, "p"),
        "file_close" => (Ext::FileClose, "v"),
        "file_rewind" => (Ext::FileRewind, "v"),
        "file_var" => (Ext::FileVar, "vp"),
        "file_mem" => (Ext::FileMem, "vvv"),
        "file_avail" => (Ext::FileAvail, "v"),
        "file_riff" => (Ext::FileRiff, "vpp"),
        "file_text" => (Ext::FileText, "v"),
        "file_string" => (Ext::FileString, "vv"),
        "strlen" => (Ext::Strlen, "v"),
        "strcpy" => (Ext::Strcpy, "vv"),
        "strcat" => (Ext::Strcat, "vv"),
        "strcmp" => (Ext::Strcmp, "vv"),
        "stricmp" => (Ext::Stricmp, "vv"),
        "strncmp" => (Ext::Strncmp, "vvv"),
        "strnicmp" => (Ext::Strnicmp, "vvv"),
        "strncpy" => (Ext::Strncpy, "vvv"),
        "strncat" => (Ext::Strncat, "vvv"),
        "str_getchar" => (Ext::StrGetchar, "v*"),
        "str_setchar" => (Ext::StrSetchar, "v*"),
        "strcpy_from" => (Ext::StrcpyFrom, "vvv"),
        "strcpy_substr" => (Ext::StrcpySubstr, "v*"),
        "sprintf" => (Ext::Sprintf, "v*"),
        "printf" => (Ext::Printf, "v*"),
        "atomic_setifequal" => (Ext::AtomicSetifequal, "pvv"),
        "atomic_exch" => (Ext::AtomicExch, "pv"),
        "atomic_add" => (Ext::AtomicAdd, "pv"),
        "atomic_set" => (Ext::AtomicSet, "pv"),
        "atomic_get" => (Ext::AtomicGet, "p"),
        "get_host_numchan" => (Ext::HostChannels, ""),
        "slider_next_chg" => (Ext::NoChange, "v*"),
        "set_host_numchan" | "get_pin_mapping" | "set_pin_mapping" | "get_pinmapper_flags" | "set_pinmapper_flags" | "get_host_placement" | "export_buffer_to_project" | "sleep" | "time" | "time_precise"
        | "match" | "matchi" | "str_delsub" | "str_insert" | "strcpy_fromslider" | "midisend_str" | "midirecv_str" | "extension_api" | "file_exists" => (Ext::Zero, "v*"),
        n if crate::gfx::op(n).is_some() => crate::gfx::op(n).map(|(o, k)| (Ext::Gfx(o), k))?,
        n if n.starts_with("gfx_") || n.starts_with("mouse_") => (Ext::Zero, "v*"),
        _ => return None,
    })
}

fn sqrt_abs(x: f64) -> f64 {
    x.abs().sqrt()
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn f1(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
        "sqrt" => sqrt_abs,
        "sqr" => |x| x * x,
        "exp" => f64::exp,
        "log" => f64::ln,
        "log10" => f64::log10,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "sign" => sign,
        "invsqrt" => |x| 1.0 / x.sqrt(),
        _ => return None,
    })
}

fn f2(name: &str) -> Option<fn(f64, f64) -> f64> {
    Some(match name {
        "atan2" => f64::atan2,
        "pow" => f64::powf,
        "min" => f64::min,
        "max" => f64::max,
        _ => return None,
    })
}

fn join(ns: &str, name: &str) -> String {
    if ns.is_empty() { name.to_string() } else { format!("{ns}.{name}") }
}

fn parent(ns: &str) -> &str {
    ns.rsplit_once('.').map_or("", |(a, _)| a)
}

/// Gather the function definitions at a section's top level.
fn collect(a: &Ast, out: &mut HashMap<String, Rc<Function>>) {
    match a {
        Ast::Function(f) => {
            out.insert(f.name.clone(), Rc::new((**f).clone()));
        }
        Ast::Seq(items) => items.iter().for_each(|i| collect(i, out)),
        _ => {}
    }
}

impl Compiler {
    pub fn new() -> Self {
        let mut vars = HashMap::new();
        for i in 0..64 {
            vars.insert(format!("spl{i}"), SPL0 + i);
        }
        for i in 0..SLIDERS {
            vars.insert(format!("slider{}", i + 1), SLIDER1 + i);
        }
        for (i, n) in SPECIAL.iter().enumerate() {
            vars.insert(n.to_string(), special(i));
        }
        Compiler { vars, count: special(SPECIAL.len()), globals: Vec::new(), strings: Vec::new(), named: HashMap::new(), funcs: HashMap::new(), uses: Uses::default(), temps: 0 }
    }

    /// Make `name` another name for slot `slot`, as a slider's own variable name is.
    pub fn alias(&mut self, name: &str, slot: u32) {
        self.vars.insert(name.to_ascii_lowercase(), slot);
    }

    pub fn slot(&mut self, name: &str) -> u32 {
        if let Some(&s) = self.vars.get(name) {
            return s;
        }
        let s = self.count;
        self.count += 1;
        self.vars.insert(name.to_string(), s);
        s
    }

    pub fn take_vars(&mut self) -> HashMap<String, u32> {
        std::mem::take(&mut self.vars)
    }

    fn string(&mut self, key: String, text: &str) -> f64 {
        let n = self.strings.len() as u32;
        let i = *self.named.entry(key).or_insert(n);
        if i == n {
            self.strings.push(text.to_string());
        }
        (crate::text::NAMED as u32 + i) as f64
    }

    /// Compile one section. Functions `@init` defines can be called from every later section;
    /// those of other sections stay within them.
    pub fn section(&mut self, ast: &Ast, id: u8, shares_functions: bool) -> Result<Node, Error> {
        let mut local = HashMap::new();
        collect(ast, &mut local);
        if shares_functions {
            self.funcs.extend(local.drain());
        }
        let mut s = Section { c: self, id, local, scopes: Vec::new(), line: 0 };
        s.expr(ast)
    }
}

struct Section<'a> {
    c: &'a mut Compiler,
    id: u8,
    local: HashMap<String, Rc<Function>>,
    scopes: Vec<Scope>,
    line: u32,
}

impl Section<'_> {
    fn err(&self, msg: String) -> Error {
        Error { line: self.line, msg }
    }

    fn resolve(&self, name: &str) -> Res {
        let Some(scope) = self.scopes.last() else {
            let bare = name.strip_prefix("this.").or_else(|| name.strip_prefix('.')).unwrap_or(name);
            return Res::Name(bare.trim_start_matches('.').to_string());
        };
        if name == "this" {
            return Res::Name(scope.ns.clone());
        }
        if let Some(rest) = name.strip_prefix("this.").or_else(|| name.strip_prefix('.')) {
            let mut ns = scope.ns.as_str();
            let mut rest = rest;
            while let Some(r) = rest.strip_prefix('.') {
                ns = parent(ns);
                rest = r;
            }
            return Res::Name(join(ns, rest));
        }
        let (first, tail) = match name.split_once('.') {
            Some((f, t)) => (f, Some(t)),
            None => (name, None),
        };
        if tail.is_none()
            && let Some(&s) = scope.locals.get(name)
        {
            return Res::Local(s);
        }
        if scope.instance.iter().any(|i| i == first) {
            return Res::Name(join(&scope.ns, name));
        }
        if let Some(ns) = scope.spaces.get(first) {
            return Res::Name(tail.map_or_else(|| ns.clone(), |t| join(ns, t)));
        }
        Res::Name(name.to_string())
    }

    fn var(&mut self, name: &str) -> Place {
        if let Some(scope) = self.scopes.last()
            && let Some(globals) = &scope.globals
            && !name.contains('.')
            && !scope.locals.contains_key(name)
            && !scope.instance.iter().any(|i| i == name)
            && !scope.spaces.contains_key(name)
            && !globals.iter().any(|g| g == name)
            && self.c.vars.get(name).is_none_or(|&s| s >= special(SPECIAL.len()))
        {
            let key = format!("\u{1}{}\u{1}{}\u{1}{name}", self.id, scope.func);
            return Place::Var(self.c.slot(&key));
        }
        match self.resolve(name) {
            Res::Local(s) => Place::Var(s),
            Res::Name(n) if n.starts_with("_global.") => {
                let i = match self.c.globals.iter().position(|g| *g == n) {
                    Some(i) => i,
                    None => {
                        self.c.globals.push(n);
                        self.c.globals.len() - 1
                    }
                };
                Place::Global(i as u32)
            }
            Res::Name(n) => Place::Var(self.c.slot(&n)),
        }
    }

    fn namespace(&self, prefix: &str) -> String {
        match self.resolve(prefix) {
            Res::Name(n) => n,
            Res::Local(_) => prefix.to_string(),
        }
    }

    /// The function a call names, and the namespace before its last dot: `a.b.f()` finds
    /// `a.b.f`, `b.f` or `f`, and runs it in `a.b`.
    fn function(&self, name: &str) -> Option<(String, Rc<Function>)> {
        let find = |n: &str| self.local.get(n).or_else(|| self.c.funcs.get(n)).cloned();
        let prefix = name.rsplit_once('.').map_or("", |(p, _)| p);
        let mut rest = name;
        loop {
            if let Some(f) = find(rest) {
                return Some((prefix.to_string(), f));
            }
            rest = rest.split_once('.')?.1;
        }
    }

    fn arity(&self, name: &str, args: &[Ast], n: usize) -> Result<(), Error> {
        if args.len() == n { Ok(()) } else { Err(self.err(format!("{name}() takes {n} argument(s), not {}", args.len()))) }
    }

    fn calls_user(&self, a: &Ast) -> bool {
        match a {
            Ast::Call(n, args) => self.function(n).is_some() || args.iter().any(|x| self.calls_user(x)),
            Ast::Index(a, b) => self.calls_user(a) || b.as_deref().is_some_and(|b| self.calls_user(b)),
            Ast::Neg(a) | Ast::Not(a) => self.calls_user(a),
            Ast::Bin(_, a, b) | Ast::AndAlso(a, b) | Ast::OrElse(a, b) | Ast::Assign(_, a, b) => self.calls_user(a) || self.calls_user(b),
            Ast::Cond(a, b, c) => self.calls_user(a) || self.calls_user(b) || c.as_deref().is_some_and(|c| self.calls_user(c)),
            Ast::Seq(items) => items.iter().any(|i| self.calls_user(i)),
            Ast::At(_, a) => self.calls_user(a),
            _ => false,
        }
    }

    fn string_name(&mut self, name: &str) -> f64 {
        if name == "#" {
            self.c.temps += 1;
            let key = format!("\u{1}#{}", self.c.temps);
            return self.c.string(key, "");
        }
        let key = match self.resolve(name) {
            Res::Name(n) => n,
            Res::Local(s) => format!("\u{1}local{s}"),
        };
        self.c.string(key, "")
    }

    fn expr(&mut self, a: &Ast) -> Result<Node, Error> {
        Ok(match a {
            Ast::Num(n) => Node::Num(*n),
            Ast::Str(s) => Node::Num(self.c.string(format!("\u{1}\"{s}"), s)),
            Ast::Name(n) if n.starts_with('#') => {
                self.c.uses.strings = true;
                Node::Num(self.string_name(n))
            }
            Ast::Name(n) => match self.var(n) {
                Place::Var(s) => Node::Var(s),
                Place::Global(g) => Node::Global(g),
                _ => Node::Num(0.0),
            },
            Ast::Index(base, index) => match self.place(a)? {
                Place::Mem(at) => Node::Mem(at),
                Place::GMem(at) => Node::GMem(at),
                _ => unreachable!("an index is memory: {base:?}[{index:?}]"),
            },
            Ast::Call(name, args) => self.call(name, args)?,
            Ast::Neg(x) => match self.expr(x)? {
                Node::Num(n) => Node::Num(-n),
                x => Node::Neg(Box::new(x)),
            },
            Ast::Not(x) => Node::Not(Box::new(self.expr(x)?)),
            Ast::Bin(op, x, y) => match (self.expr(x)?, self.expr(y)?) {
                (Node::Num(a), Node::Num(b)) => Node::Num(apply(*op, a, b)),
                (x, y) => Node::Bin(*op, Box::new(x), Box::new(y)),
            },
            Ast::AndAlso(x, y) => Node::And(Box::new(self.expr(x)?), Box::new(self.expr(y)?)),
            Ast::OrElse(x, y) => Node::Or(Box::new(self.expr(x)?), Box::new(self.expr(y)?)),
            Ast::Cond(c, t, None) => Node::When(Box::new(self.expr(c)?), Box::new(self.expr(t)?)),
            Ast::Cond(c, t, Some(e)) => Node::If(Box::new(self.expr(c)?), Box::new(self.expr(t)?), Box::new(self.expr(e)?)),
            Ast::Assign(op, target, value) => {
                if let (None, Ast::Name(n)) = (op, &**target)
                    && n.starts_with('#')
                {
                    self.c.uses.strings = true;
                    let h = self.string_name(n);
                    let v = self.expr(value)?;
                    return Ok(Node::Ext(Ext::Strcpy, Box::new([Node::Num(h), v]), Box::new([])));
                }
                let place = self.place(target)?;
                let value = self.expr(value)?;
                match (op, place) {
                    (None, Place::Var(s)) => Node::SetVar(s, Box::new(value)),
                    (Some(op), Place::Var(s)) => Node::UpdateVar(*op, s, Box::new(value)),
                    (None, p) => Node::Set(Box::new(p), Box::new(value)),
                    (Some(op), p) => Node::Update(*op, Box::new(p), Box::new(value)),
                }
            }
            Ast::Seq(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items.iter().filter(|i| !matches!(i, Ast::Function(_))) {
                    out.push(self.expr(i)?);
                }
                match out.len() {
                    0 => Node::Num(0.0),
                    1 => out.pop().unwrap_or(Node::Num(0.0)),
                    _ => Node::Seq(out.into_boxed_slice()),
                }
            }
            Ast::Function(_) => Node::Num(0.0),
            Ast::At(line, a) => {
                self.line = *line;
                self.expr(a)?
            }
        })
    }

    fn place(&mut self, a: &Ast) -> Result<Place, Error> {
        Ok(match a {
            Ast::Name(n) if n.starts_with('#') => Place::Temp,
            Ast::Name(n) => self.var(n),
            Ast::Index(base, index) => {
                if matches!(&**base, Ast::Name(n) if n == "gmem") {
                    self.c.uses.gmem = true;
                    let at = match index {
                        Some(i) => self.expr(i)?,
                        None => Node::Num(0.0),
                    };
                    return Ok(Place::GMem(Box::new(at)));
                }
                let b = self.expr(base)?;
                let at = match index {
                    None => b,
                    Some(i) => match (b, self.expr(i)?) {
                        (Node::Num(x), Node::Num(y)) => Node::Num(x + y),
                        (b, Node::Num(0.0)) => b,
                        (b, i) => Node::Bin(Bin::Add, Box::new(b), Box::new(i)),
                    },
                };
                Place::Mem(Box::new(at))
            }
            Ast::Call(n, args) if (n == "spl" || n == "slider") && args.len() == 1 => {
                let i = Box::new(self.expr(&args[0])?);
                if n == "spl" { Place::VarAt(SPL0, 0, 64, i) } else { Place::VarAt(SLIDER1, 1, SLIDERS + 1, i) }
            }
            Ast::Cond(c, t, e) => {
                let c = self.expr(c)?;
                let t = self.place(t)?;
                let e = match e {
                    Some(e) => self.place(e)?,
                    None => Place::Temp,
                };
                Place::Cond(Box::new(c), Box::new(t), Box::new(e))
            }
            Ast::Seq(items) if !items.is_empty() => {
                let (last, before) = items.split_last().unwrap_or((&items[0], &[]));
                let target = self.place(last)?;
                if before.is_empty() {
                    return Ok(target);
                }
                Place::After(Box::new(self.expr(&Ast::Seq(before.to_vec()))?), Box::new(target))
            }
            Ast::Assign(_, target, _) => {
                let run = self.expr(a)?;
                Place::After(Box::new(run), Box::new(self.place(target)?))
            }
            Ast::At(_, a) => self.place(a)?,
            Ast::Num(n) => Place::Const(*n),
            Ast::Str(_) => Place::Temp,
            other => return Err(self.err(format!("can't assign to {}", describe(other)))),
        })
    }

    fn call(&mut self, name: &str, args: &[Ast]) -> Result<Node, Error> {
        match name {
            "loop" => {
                self.arity(name, args, 2)?;
                return Ok(Node::Loop(Box::new(self.expr(&args[0])?), Box::new(self.expr(&args[1])?)));
            }
            "while" => {
                return match args {
                    [body] => Ok(Node::While(Box::new(self.expr(body)?))),
                    [c, body] => Ok(Node::WhileDo(Box::new(self.expr(c)?), Box::new(self.expr(body)?))),
                    _ => Err(self.err("while() takes one or two arguments".into())),
                };
            }
            _ => {}
        }
        if let Some((prefix, f)) = self.function(name) {
            let builtin = f1(name).is_some() || f2(name).is_some() || spec(name).is_some();
            if !(builtin && self.scopes.iter().any(|s| s.func == f.name)) {
                return self.inline(&prefix, &f, args);
            }
        }
        if let Some(f) = f1(name) {
            self.arity(name, args, 1)?;
            return Ok(match self.expr(&args[0])? {
                Node::Num(x) => Node::Num(f(x)),
                x => Node::F1(f, Box::new(x)),
            });
        }
        if let Some(f) = f2(name) {
            self.arity(name, args, 2)?;
            return Ok(match (self.expr(&args[0])?, self.expr(&args[1])?) {
                (Node::Num(a), Node::Num(b)) => Node::Num(f(a, b)),
                (a, b) => Node::F2(f, Box::new(a), Box::new(b)),
            });
        }
        if (name == "spl" || name == "slider") && args.len() == 1 {
            return Ok(match self.place(&Ast::Call(name.to_string(), args.to_vec()))? {
                Place::VarAt(b, lo, hi, i) => Node::VarAt(b, lo, hi, i),
                _ => Node::Num(0.0),
            });
        }
        let Some((ext, kinds)) = spec(name) else { return Err(self.err(format!("unknown function {name}()"))) };
        match ext {
            Ext::Fft | Ext::Ifft | Ext::FftReal | Ext::IfftReal | Ext::FftPermute | Ext::FftIpermute | Ext::ConvolveC => self.c.uses.fft = true,
            Ext::Mdct | Ext::Imdct => {
                self.c.uses.fft = true;
                self.c.uses.mdct = true;
            }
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
            | Ext::Printf
            | Ext::FileString => self.c.uses.strings = true,
            Ext::Gfx(o) if crate::gfx::takes_strings(o) => self.c.uses.strings = true,
            _ => {}
        }
        let kinds = kinds.as_bytes();
        let mut vals = Vec::new();
        let mut places = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let k = match kinds.get(i) {
                Some(b'*') => kinds.get(i.wrapping_sub(1)).copied().unwrap_or(b'v'),
                Some(&k) => k,
                None if kinds.last() == Some(&b'*') => kinds[kinds.len() - 2],
                None => b'v',
            };
            if k == b'p' {
                places.push(self.place(a)?);
            } else {
                vals.push(self.expr(a)?);
            }
        }
        Ok(Node::Ext(ext, vals.into_boxed_slice(), places.into_boxed_slice()))
    }

    fn inline(&mut self, prefix: &str, f: &Rc<Function>, args: &[Ast]) -> Result<Node, Error> {
        if self.scopes.iter().any(|s| s.func == f.name) {
            return Err(self.err(format!("{}() calls itself, which EEL2 doesn't allow", f.name)));
        }
        if args.len() != f.params.len() {
            return Err(self.err(format!("{}() takes {} argument(s), not {}", f.name, f.params.len(), args.len())));
        }
        let ns = if prefix.is_empty() { f.name.clone() } else { self.namespace(prefix) };
        let id = self.id;
        let mut scope = Scope { func: f.name.clone(), ns, locals: HashMap::new(), instance: f.instance.clone(), spaces: HashMap::new(), globals: f.globals.clone() };
        for name in f.params.iter().filter(|(_, space)| !space).map(|(n, _)| n).chain(&f.locals) {
            let s = self.c.slot(&format!("\u{1}{id}\u{1}{}\u{1}{name}", f.name));
            scope.locals.insert(name.clone(), s);
        }
        let careful = args.iter().skip(1).any(|a| self.calls_user(a));
        let mut out = Vec::new();
        let mut moves = Vec::new();
        for ((name, space), a) in f.params.iter().zip(args) {
            if *space {
                let Ast::Name(n) = a else { return Err(self.err(format!("{}() wants a namespace for {name}", f.name))) };
                scope.spaces.insert(name.clone(), self.namespace(n));
                continue;
            }
            let v = self.expr(a)?;
            let s = scope.locals[name];
            if careful {
                self.c.temps += 1;
                let t = self.c.slot(&format!("\u{1}tmp{}", self.c.temps));
                out.push(Node::SetVar(t, Box::new(v)));
                moves.push(Node::SetVar(s, Box::new(Node::Var(t))));
            } else {
                out.push(Node::SetVar(s, Box::new(v)));
            }
        }
        out.extend(moves);
        self.scopes.push(scope);
        let body = self.expr(&f.body);
        self.scopes.pop();
        out.push(body?);
        Ok(if out.len() == 1 { out.pop().unwrap_or(Node::Num(0.0)) } else { Node::Seq(out.into_boxed_slice()) })
    }
}

fn describe(a: &Ast) -> &'static str {
    match a {
        Ast::Call(..) => "a function's result",
        Ast::Bin(..) | Ast::Neg(_) | Ast::Not(_) | Ast::AndAlso(..) | Ast::OrElse(..) => "a calculation",
        Ast::Assign(..) => "an assignment",
        _ => "that",
    }
}
