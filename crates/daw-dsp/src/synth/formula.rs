//! Formulas that draw wavetable frames, in the syntax of Serum's formula parser. A formula is
//! compiled once to a short stack program with its constant parts folded, then run per sample
//! (or per FFT bin when it uses `q`).

use super::tables::CYCLE;
use super::wavetable_edit::{BINS, Fourier, Frame, MAX_FRAMES, Rng};
use std::fmt;

const MAX_DEPTH: usize = 64;
const MAX_NEST: usize = 256;
const RAND_SEED: u64 = 0x5EED_F0E7_A11E;
const USES_FRAME: u8 = 1;
const USES_BINS: u8 = 2;

/// What's wrong with a formula and where: `pos` counts characters from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub pos: usize,
    pub msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at character {}", self.msg, self.pos + 1)
    }
}

impl std::error::Error for Error {}

/// The values a formula can read. `input` is `in`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Vars {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub q: f64,
    pub input: f64,
    pub sel: f64,
    pub rand: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Var {
    W,
    X,
    Y,
    Z,
    Q,
    In,
    Sel,
    Rand,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bin {
    And,
    Or,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fold {
    Min,
    Max,
    Sum,
    Avg,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Num(f64),
    Var(Var),
    Neg,
    Bin(Bin),
    F1(Unary),
    Fold(Fold, u8),
    Select,
}

impl Op {
    fn arity(self) -> usize {
        match self {
            Op::Num(_) | Op::Var(_) => 0,
            Op::Neg | Op::F1(_) => 1,
            Op::Bin(_) => 2,
            Op::Fold(_, n) => n as usize,
            Op::Select => 3,
        }
    }
}

fn truth(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

fn binary(op: Bin, a: f64, b: f64) -> f64 {
    match op {
        Bin::And => truth(a != 0.0 && b != 0.0),
        Bin::Or => truth(a != 0.0 || b != 0.0),
        Bin::Lt => truth(a < b),
        Bin::Le => truth(a <= b),
        Bin::Gt => truth(a > b),
        Bin::Ge => truth(a >= b),
        Bin::Eq => truth(a == b),
        Bin::Ne => truth(a != b),
        Bin::Add => a + b,
        Bin::Sub => a - b,
        Bin::Mul => a * b,
        Bin::Div => a / b,
        Bin::Rem => a % b,
        Bin::Pow => a.powf(b),
    }
}

fn sign(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

type Unary = fn(f64) -> f64;

fn function(name: &str) -> Option<Result<Unary, Fold>> {
    Some(Ok(match name {
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "asinh" => f64::asinh,
        "acosh" => f64::acosh,
        "atanh" => f64::atanh,
        "log2" => f64::log2,
        "log10" | "log" => f64::log10,
        "ln" => f64::ln,
        "exp" => f64::exp,
        "sqrt" => f64::sqrt,
        "sign" => sign,
        "rint" => f64::round_ties_even,
        "abs" => f64::abs,
        "min" => return Some(Err(Fold::Min)),
        "max" => return Some(Err(Fold::Max)),
        "sum" => return Some(Err(Fold::Sum)),
        "avg" => return Some(Err(Fold::Avg)),
        _ => return None,
    }))
}

fn run(code: &[Op], v: &Vars) -> f64 {
    let mut st = [0.0f64; MAX_DEPTH];
    let mut sp = 0;
    for &op in code {
        match op {
            Op::Num(n) => {
                st[sp] = n;
                sp += 1;
            }
            Op::Var(var) => {
                st[sp] = match var {
                    Var::W => v.w,
                    Var::X => v.x,
                    Var::Y => v.y,
                    Var::Z => v.z,
                    Var::Q => v.q,
                    Var::In => v.input,
                    Var::Sel => v.sel,
                    Var::Rand => v.rand,
                };
                sp += 1;
            }
            Op::Neg => st[sp - 1] = -st[sp - 1],
            Op::F1(f) => st[sp - 1] = f(st[sp - 1]),
            Op::Bin(b) => {
                sp -= 1;
                st[sp - 1] = binary(b, st[sp - 1], st[sp]);
            }
            Op::Fold(k, n) => {
                let n = n as usize;
                let args = &st[sp - n..sp];
                let r = match k {
                    Fold::Min => args.iter().copied().fold(f64::INFINITY, f64::min),
                    Fold::Max => args.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    Fold::Sum => args.iter().sum(),
                    Fold::Avg => args.iter().sum::<f64>() / n as f64,
                };
                sp -= n - 1;
                st[sp - 1] = r;
            }
            Op::Select => {
                sp -= 2;
                st[sp - 1] = if st[sp - 1] != 0.0 { st[sp] } else { st[sp + 1] };
            }
        }
    }
    st[0]
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
    code: Vec<Op>,
    uses: u8,
    nest: usize,
}

type Parsed = Result<(), Error>;

impl<'a> Parser<'a> {
    fn err<T>(&self, pos: usize, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error { pos: self.s[..pos].chars().count(), msg: msg.into() })
    }

    fn rest(&self) -> &str {
        &self.s[self.pos..]
    }

    fn skip_ws(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_ws();
        if self.rest().starts_with(c) {
            self.pos += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char, after: &str) -> Parsed {
        if self.eat(c) { Ok(()) } else { self.unexpected(&format!("expected '{c}' {after}")) }
    }

    fn unexpected<T>(&self, what: &str) -> Result<T, Error> {
        match self.rest().chars().next() {
            Some(c) => self.err(self.pos, format!("{what}, found '{c}'")),
            None => self.err(self.pos, format!("{what}, but the formula ends")),
        }
    }

    fn ident(&mut self) -> Option<&'a str> {
        self.skip_ws();
        let r = self.rest();
        let n = r.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(r.len());
        if n == 0 || r.as_bytes()[0].is_ascii_digit() {
            return None;
        }
        self.pos += n;
        let s: &'a str = self.s;
        Some(&s[self.pos - n..self.pos])
    }

    fn emit(&mut self, op: Op) {
        self.code.push(op);
        let k = op.arity();
        let len = self.code.len();
        if k > 0 && len > k && self.code[len - 1 - k..len - 1].iter().all(|o| matches!(o, Op::Num(_))) {
            let v = run(&self.code[len - 1 - k..], &Vars::default());
            self.code.truncate(len - 1 - k);
            self.code.push(Op::Num(v));
        }
    }

    fn nested(&mut self, f: fn(&mut Self) -> Parsed) -> Parsed {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return self.err(self.pos, "formula nests too deeply");
        }
        f(self)?;
        self.nest -= 1;
        Ok(())
    }

    fn ternary(&mut self) -> Parsed {
        self.nested(Self::conditional)
    }

    fn conditional(&mut self) -> Parsed {
        self.binary(1)?;
        if self.eat('?') {
            self.ternary()?;
            self.expect(':', "to finish '?'")?;
            self.ternary()?;
            self.emit(Op::Select);
        }
        Ok(())
    }

    fn operator(&mut self) -> Option<(Bin, u8, usize)> {
        self.skip_ws();
        let r = self.rest();
        let two = [("&&", Bin::And, 1), ("||", Bin::Or, 2), ("<=", Bin::Le, 4), (">=", Bin::Ge, 4), ("!=", Bin::Ne, 4), ("==", Bin::Eq, 4)];
        let one = [("<", Bin::Lt, 4), (">", Bin::Gt, 4), ("+", Bin::Add, 5), ("-", Bin::Sub, 5), ("*", Bin::Mul, 6), ("/", Bin::Div, 6), ("%", Bin::Rem, 6)];
        two.iter().chain(&one).find(|(t, ..)| r.starts_with(t)).map(|&(t, op, p)| (op, p, t.len()))
    }

    fn binary(&mut self, min: u8) -> Parsed {
        self.unary()?;
        while let Some((op, prec, len)) = self.operator() {
            if prec < min {
                break;
            }
            self.pos += len;
            self.binary(prec + 1)?;
            self.emit(Op::Bin(op));
        }
        Ok(())
    }

    fn unary(&mut self) -> Parsed {
        if self.eat('-') {
            self.nested(Self::unary)?;
            self.emit(Op::Neg);
            Ok(())
        } else if self.eat('+') {
            self.nested(Self::unary)
        } else {
            self.primary()?;
            if self.eat('^') {
                self.nested(Self::unary)?;
                self.emit(Op::Bin(Bin::Pow));
            }
            Ok(())
        }
    }

    fn number(&mut self) -> Parsed {
        let start = self.pos;
        let b = self.s.as_bytes();
        let digits = |p: &mut usize| {
            let s = *p;
            while *p < b.len() && b[*p].is_ascii_digit() {
                *p += 1;
            }
            *p > s
        };
        let mut p = self.pos;
        let int = digits(&mut p);
        let frac = p < b.len() && b[p] == b'.' && {
            p += 1;
            digits(&mut p)
        };
        if !int && !frac {
            return self.err(start, "expected a number");
        }
        if p < b.len() && (b[p] == b'e' || b[p] == b'E') {
            let mut e = p + 1;
            if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
                e += 1;
            }
            if digits(&mut e) {
                p = e;
            }
        }
        let v: f64 = self.s[start..p].parse().or_else(|_| self.err(start, "malformed number"))?;
        self.pos = p;
        self.emit(Op::Num(v));
        Ok(())
    }

    fn primary(&mut self) -> Parsed {
        self.skip_ws();
        let start = self.pos;
        if self.eat('(') {
            self.ternary()?;
            return self.expect(')', "to close '('");
        }
        if self.rest().starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return self.number();
        }
        let Some(name) = self.ident() else { return self.unexpected("expected a value") };
        let var = match name {
            "pi" | "e" => {
                self.emit(Op::Num(if name == "pi" { std::f64::consts::PI } else { std::f64::consts::E }));
                return Ok(());
            }
            "w" => Var::W,
            "x" => Var::X,
            "y" => Var::Y,
            "z" => Var::Z,
            "q" => Var::Q,
            "in" => Var::In,
            "sel" => Var::Sel,
            "rand" => Var::Rand,
            _ => return self.call(name, start),
        };
        self.uses |= match var {
            Var::Y | Var::Z => USES_FRAME,
            Var::Q => USES_BINS,
            _ => 0,
        };
        self.emit(Op::Var(var));
        Ok(())
    }

    fn call(&mut self, name: &str, start: usize) -> Parsed {
        let Some(f) = function(name) else { return self.err(start, format!("unknown name '{name}'")) };
        if !self.eat('(') {
            return self.unexpected(&format!("expected '(' after '{name}'"));
        }
        let mut n = 0usize;
        if !self.eat(')') {
            loop {
                self.ternary()?;
                n += 1;
                if self.eat(')') {
                    break;
                }
                self.expect(',', "or ')' between arguments")?;
            }
        }
        match f {
            Ok(f1) if n == 1 => self.emit(Op::F1(f1)),
            Ok(_) => return self.err(start, format!("'{name}' takes one argument, not {n}")),
            Err(_) if n == 0 => return self.err(start, format!("'{name}' needs at least one argument")),
            Err(_) if n > u8::MAX as usize => return self.err(start, format!("'{name}' has too many arguments")),
            Err(k) => self.emit(Op::Fold(k, n as u8)),
        }
        Ok(())
    }

    /// Skips a leading `<name>=` (as in `z=(q>1)?in:0`); a `y` or `z` there still means every frame.
    fn assignment(&mut self) {
        let save = self.pos;
        if let Some(name) = self.ident() {
            let frame = matches!(name, "y" | "z");
            self.skip_ws();
            if self.rest().starts_with('=') && !self.rest().starts_with("==") {
                self.pos += 1;
                if frame {
                    self.uses |= USES_FRAME;
                }
                return;
            }
        }
        self.pos = save;
    }
}

/// A compiled formula.
#[derive(Clone, Debug)]
pub struct Formula {
    code: Box<[Op]>,
    uses: u8,
}

impl Formula {
    pub fn compile(text: &str) -> Result<Formula, Error> {
        let mut p = Parser { s: text, pos: 0, code: Vec::new(), uses: 0, nest: 0 };
        p.assignment();
        p.skip_ws();
        if p.rest().is_empty() {
            return p.err(p.pos, "empty formula");
        }
        p.ternary()?;
        p.skip_ws();
        if !p.rest().is_empty() {
            return p.unexpected("expected an operator");
        }
        let mut depth = 0usize;
        let mut most = 0;
        for op in &p.code {
            depth = depth + 1 - op.arity();
            most = most.max(depth);
        }
        if most > MAX_DEPTH {
            return p.err(0, "formula nests too deeply");
        }
        Ok(Formula { code: p.code.into_boxed_slice(), uses: p.uses })
    }

    /// Whether it reads `y` or `z`, so every frame is drawn again.
    pub fn uses_frame(&self) -> bool {
        self.uses & USES_FRAME != 0
    }

    /// Whether it reads `q`, so it writes FFT bins rather than samples.
    pub fn uses_bins(&self) -> bool {
        self.uses & USES_BINS != 0
    }

    #[inline]
    pub fn eval(&self, v: &Vars) -> f64 {
        run(&self.code, v)
    }

    /// Draws the selected frame, or every frame when it reads `y` or `z` (a single frame grows
    /// to 256 first). With `q` it writes bins 1 to 512: a value `v` is an amplitude of `v²`,
    /// the phase turned half a cycle when `v` is negative, and `in` and `sel` read bins the same
    /// way, so `(1/q)^0.5` is a saw.
    pub fn apply(&self, table: &mut Vec<Frame>, selected: usize) {
        self.apply_to(table, selected, false);
    }

    /// As [`Formula::apply`], drawing every frame even when it doesn't read `y` or `z`, with
    /// `sel` still the selected frame.
    pub fn apply_every(&self, table: &mut Vec<Frame>, selected: usize) {
        self.apply_to(table, selected, true);
    }

    fn apply_to(&self, table: &mut Vec<Frame>, selected: usize, every: bool) {
        if table.is_empty() {
            table.push([0.0; CYCLE]);
        }
        if self.uses_frame() && table.len() == 1 {
            table.resize(MAX_FRAMES, table[0]);
        }
        let n = table.len();
        let selected = selected.min(n - 1);
        let frames = if every || self.uses_frame() { 0..n } else { selected..selected + 1 };
        let span = (n - 1).max(1) as f64;
        let mut rng = Rng::new(RAND_SEED);
        let rand: [f32; CYCLE] = std::array::from_fn(|_| rng.bipolar());
        let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
        let mut v = Vars::default();
        if self.uses_bins() {
            let mut fourier = Fourier::new();
            let sel = fourier.analyse(&table[selected]);
            for f in frames {
                v.y = f as f64 / span;
                v.z = v.y * 2.0 - 1.0;
                let mut spec = fourier.analyse(&table[f]);
                for b in 0..BINS {
                    v.q = (b + 1) as f64;
                    v.w = b as f64 / BINS as f64;
                    v.x = v.w * 2.0 - 1.0;
                    v.input = (spec.mag[b] as f64).sqrt();
                    v.sel = (sel.mag[b] as f64).sqrt();
                    v.rand = rand[b] as f64;
                    let out = finite(self.eval(&v));
                    spec.mag[b] = (out * out) as f32;
                    if out < 0.0 {
                        spec.phase[b] = (spec.phase[b] + 0.5).fract();
                    }
                }
                fourier.synthesise(&spec, &mut table[f]);
            }
        } else {
            let sel = table[selected];
            for f in frames {
                v.y = f as f64 / span;
                v.z = v.y * 2.0 - 1.0;
                for (i, s) in table[f].iter_mut().enumerate() {
                    v.w = i as f64 / CYCLE as f64;
                    v.x = v.w * 2.0 - 1.0;
                    v.input = *s as f64;
                    v.sel = sel[i] as f64;
                    v.rand = rand[i] as f64;
                    *s = finite(self.eval(&v)) as f32;
                }
            }
        }
    }
}

/// Compiles `text` and draws it into `table`, as [`Formula::apply`].
pub fn apply(table: &mut Vec<Frame>, selected: usize, text: &str) -> Result<(), Error> {
    Formula::compile(text)?.apply(table, selected);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::wavetable_edit::{saw, spectrum};

    fn eval(text: &str) -> f64 {
        Formula::compile(text).unwrap().eval(&Vars::default())
    }

    fn at(text: &str, v: Vars) -> f64 {
        Formula::compile(text).unwrap().eval(&v)
    }

    #[test]
    fn operators_bind_by_priority() {
        assert_eq!(eval("1+2*3"), 7.0);
        assert_eq!(eval("(1+2)*3"), 9.0);
        assert_eq!(eval("2^3^2"), 512.0);
        assert_eq!(eval("-2^2"), -4.0);
        assert_eq!(eval("2^-1"), 0.5);
        assert_eq!(eval("7%4*2"), 6.0);
        assert_eq!(eval("1+1==2"), 1.0);
        assert_eq!(eval("3>2>1"), 0.0, "comparisons share a priority and go left to right");
        assert_eq!(eval("0||1&&0"), 0.0, "&& binds looser than ||");
        assert_eq!(eval("1||0&&1"), 1.0);
        assert_eq!(eval("1?2:3"), 2.0);
        assert_eq!(eval("0?2:0?4:5"), 5.0);
        assert_eq!(eval("1>2?10:20+1"), 21.0);
        assert_eq!(eval("10-4-3"), 3.0);
        assert_eq!(eval("8/4/2"), 1.0);
    }

    #[test]
    fn functions_constants_and_variables() {
        assert!((eval("sin(pi/2)") - 1.0).abs() < 1e-12);
        assert!((eval("ln(e)") - 1.0).abs() < 1e-12);
        assert_eq!(eval("log(1000)"), 3.0);
        assert_eq!(eval("log2(8)"), 3.0);
        assert_eq!(eval("min(3, 1, 2)"), 1.0);
        assert_eq!(eval("max(3, 1, 2)"), 3.0);
        assert_eq!(eval("sum(1,2,3)"), 6.0);
        assert_eq!(eval("avg(1,2,3)"), 2.0);
        assert_eq!(eval("sign(-3)+abs(-2)+rint(2.5)"), 3.0);
        assert_eq!(eval("1e3+.5"), 1000.5);
        let v = Vars { w: 0.25, x: -0.5, y: 0.5, z: 0.0, q: 3.0, input: 0.1, sel: 0.2, rand: -0.3 };
        assert_eq!(at("w+x+y+z+q+in+sel+rand", v), 0.25 - 0.5 + 0.5 + 3.0 + 0.1 + 0.2 - 0.3);
        assert_eq!(at("sum(in, w*4)", v), 1.1);
    }

    #[test]
    fn constant_parts_are_folded() {
        let f = Formula::compile("sin(w*(2*pi))").unwrap();
        assert_eq!(f.code.len(), 4, "{:?}", f.code);
        assert_eq!(Formula::compile("1+2*3").unwrap().code.len(), 1);
    }

    #[test]
    fn reports_what_reads_frames_and_bins() {
        let f = Formula::compile("q<z*256").unwrap();
        assert!(f.uses_frame() && f.uses_bins());
        let f = Formula::compile("sin(w*2*pi)").unwrap();
        assert!(!f.uses_frame() && !f.uses_bins());
        let f = Formula::compile("z=(q>1)?in:0").unwrap();
        assert!(f.uses_frame() && f.uses_bins());
        let f = Formula::compile("a = in*2").unwrap();
        assert!(!f.uses_frame());
        assert!(Formula::compile("y==1").unwrap().uses_frame());
    }

    #[test]
    fn errors_say_where_and_what() {
        let e = |t: &str| Formula::compile(t).unwrap_err();
        assert_eq!(e("1+").to_string(), "expected a value, but the formula ends at character 3");
        assert_eq!(e("sin(1").msg, "expected ',' or ')' between arguments, but the formula ends");
        assert_eq!(e("foo(1)"), Error { pos: 0, msg: "unknown name 'foo'".into() });
        assert_eq!(e("2*sin(1,2)"), Error { pos: 2, msg: "'sin' takes one argument, not 2".into() });
        assert_eq!(e("max()").msg, "'max' needs at least one argument");
        assert_eq!(e("1 2"), Error { pos: 2, msg: "expected an operator, found '2'".into() });
        assert_eq!(e("(1+2"), Error { pos: 4, msg: "expected ')' to close '(', but the formula ends".into() });
        assert_eq!(e("1?2"), Error { pos: 3, msg: "expected ':' to finish '?', but the formula ends".into() });
        assert_eq!(e("  ").msg, "empty formula");
        assert_eq!(e("sin 1").msg, "expected '(' after 'sin', found '1'");
        assert_eq!(e("1 # 2").pos, 2);
        let deep = format!("{}1{}", "(x+".repeat(80), ")".repeat(80));
        assert_eq!(e(&deep).msg, "formula nests too deeply");
        assert_eq!(e(&"-".repeat(100_000)).msg, "formula nests too deeply");
    }

    #[test]
    fn a_sine_from_w() {
        let mut t = vec![[0.0; CYCLE]];
        apply(&mut t, 0, "sin(w*2*pi)").unwrap();
        assert_eq!(t.len(), 1);
        for (i, s) in t[0].iter().enumerate() {
            assert!((s - (i as f32 / CYCLE as f32 * std::f32::consts::TAU).sin()).abs() < 1e-5);
        }
    }

    #[test]
    fn q_under_17_keeps_the_first_16_harmonics() {
        let mut t = vec![[0.0; CYCLE]];
        apply(&mut t, 0, "q<17").unwrap();
        let s = spectrum(&t[0]);
        assert!(s.mag[..16].iter().all(|m| (m - 1.0).abs() < 1e-3), "{:?}", &s.mag[..17]);
        assert!(s.mag[16..].iter().all(|m| *m < 1e-3));
    }

    #[test]
    fn root_of_one_over_q_is_a_saw() {
        let mut t = vec![[0.0; CYCLE]];
        apply(&mut t, 0, "(1/q)^0.5").unwrap();
        let s = spectrum(&t[0]);
        for (b, m) in s.mag.iter().enumerate().take(64) {
            assert!((m * (b + 1) as f32 - 1.0).abs() < 1e-3, "bin {b}: {m}");
        }
        let ramp: Vec<f32> = (0..CYCLE).map(|i| 1.0 - 2.0 * i as f32 / CYCLE as f32).collect();
        let dot: f32 = t[0].iter().zip(&ramp).map(|(a, b)| a * b).sum();
        let norm = t[0].iter().map(|a| a * a).sum::<f32>().sqrt() * ramp.iter().map(|b| b * b).sum::<f32>().sqrt();
        assert!(dot / norm > 0.99, "{}", dot / norm);
    }

    #[test]
    fn odd_q_keeps_odd_harmonics_and_q_over_1_drops_the_fundamental() {
        let mut t = vec![saw()];
        let before = spectrum(&t[0]);
        apply(&mut t, 0, "((q%2)==1)?in:0").unwrap();
        let s = spectrum(&t[0]);
        for b in 0..100 {
            if b % 2 == 0 {
                assert!((s.mag[b] - before.mag[b]).abs() < 1e-3 * before.mag[0], "odd harmonic {}", b + 1);
            } else {
                assert!(s.mag[b] < 1e-4, "even harmonic {}: {}", b + 1, s.mag[b]);
            }
        }
        let mut t = vec![saw()];
        apply(&mut t, 0, "(q>1)?in:0").unwrap();
        let s = spectrum(&t[0]);
        assert!(s.mag[0] < 1e-4);
        assert!((s.mag[1] - before.mag[1]).abs() < 1e-3);
    }

    #[test]
    fn y_or_z_draws_every_frame() {
        let mut t = vec![[0.0; CYCLE]];
        apply(&mut t, 0, "q<z*256").unwrap();
        assert_eq!(t.len(), MAX_FRAMES);
        let count = |f: &Frame| spectrum(f).mag.iter().filter(|m| **m > 0.5).count();
        assert_eq!(count(&t[0]), 0);
        assert_eq!(count(&t[255]), 255);
        assert!(count(&t[128]) > count(&t[64]));

        let mut t = vec![saw(), saw(), saw()];
        apply(&mut t, 0, "z=(q>1)?in:0").unwrap();
        assert_eq!(t.len(), 3);
        assert!(t.iter().all(|f| spectrum(f).mag[0] < 1e-4));

        let mut t = vec![saw(), saw()];
        apply(&mut t, 1, "in*0").unwrap();
        assert!(t[0].iter().any(|s| *s != 0.0) && t[1].iter().all(|s| *s == 0.0));

        let mut t = vec![[0.0; CYCLE], saw(), [0.5; CYCLE]];
        Formula::compile("sel").unwrap().apply_every(&mut t, 1);
        assert!(t.iter().all(|f| *f == saw()), "every frame drawn reads the selected one as sel");
    }

    #[test]
    fn sel_and_rand_stay_fixed_across_frames() {
        let mut t = vec![[0.0; CYCLE], [0.5; CYCLE]];
        apply(&mut t, 1, "sel+rand+y*0").unwrap();
        assert_eq!(t[0], t[1]);
        assert!(t[0].iter().any(|s| *s != t[0][0]));
        assert!(t[0].iter().all(|s| (-0.5..=1.5).contains(s)));
    }
}
