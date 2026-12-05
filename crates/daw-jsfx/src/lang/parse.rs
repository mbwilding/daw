//! EEL2 tokens read with the language's grammar, noting what each name does (read, written,
//! called, defined) instead of building a tree, and carrying on past mistakes.

use super::lex::{Lexeme, T};
use super::{Diagnostic, Sec, Severity, docs};

/// A variable named in code.
#[derive(Clone, Debug)]
pub struct Ev {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub read: bool,
    pub write: bool,
    /// The function whose body it's in.
    pub func: Option<u32>,
    pub sec: Sec,
    /// Passed for a function's `name*` parameter: a namespace, not a value.
    pub ns: bool,
}

#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub args: u32,
    pub sec: Sec,
    pub func: Option<u32>,
    /// For each argument that's a lone name, the variable it is.
    pub bare: Vec<Option<u32>>,
    /// The first argument, when it's a number.
    pub first: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Func {
    pub name: String,
    pub start: u32,
    pub end: u32,
    /// The whole definition.
    pub def: (u32, u32),
    pub params: Vec<(String, bool)>,
    pub locals: Vec<String>,
    pub instance: Vec<String>,
    pub globals: Option<Vec<String>>,
    pub sec: Sec,
}

/// What a name token turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    None,
    Ev(u32),
    Call(u32),
    Def(u32),
    Keyword,
    Param(u32),
}

#[derive(Default)]
pub struct Out {
    pub evs: Vec<Ev>,
    pub calls: Vec<Call>,
    pub funcs: Vec<Func>,
    pub diags: Vec<Diagnostic>,
}

/// The variables an expression would set if assigned to.
enum Lhs {
    No,
    One(u32),
    Many(Vec<u32>),
}

impl Lhs {
    fn join(a: Lhs, b: Option<Lhs>) -> Lhs {
        let mut v = Vec::new();
        for l in std::iter::once(a).chain(b) {
            match l {
                Lhs::No => {}
                Lhs::One(i) => v.push(i),
                Lhs::Many(m) => v.extend(m),
            }
        }
        match v.len() {
            0 => Lhs::No,
            1 => Lhs::One(v[0]),
            _ => Lhs::Many(v),
        }
    }

    fn each(&self) -> &[u32] {
        match self {
            Lhs::No => &[],
            Lhs::One(i) => std::slice::from_ref(i),
            Lhs::Many(v) => v,
        }
    }
}

const ASSIGN: [&str; 10] = ["=", "+=", "-=", "*=", "/=", "%=", "^=", "|=", "&=", "~="];
/// Parse errors kept per section, so a mangled file stays quick.
const MOST_ERRORS: usize = 64;

struct Parser<'a> {
    t: &'a [Lexeme],
    roles: &'a mut [Role],
    text: &'a str,
    i: usize,
    sec: Sec,
    func: Option<u32>,
    out: &'a mut Out,
    errors: usize,
    last_error: Option<u32>,
}

/// A number literal's value, for `slider(3)`.
pub fn number(s: &str) -> Option<f64> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).ok().map(|v| v as f64);
    }
    s.parse().ok().or_else(|| s.trim_end_matches('.').parse().ok())
}

/// Read one section's tokens, noting each name token's role in `roles`.
pub fn parse(t: &[Lexeme], roles: &mut [Role], text: &str, sec: Sec, out: &mut Out) {
    let mut p = Parser { t, roles, text, i: 0, sec, func: None, out, errors: 0, last_error: None };
    loop {
        p.seq();
        let Some(l) = p.cur() else { break };
        let msg = format!("unexpected {}", p.describe());
        p.error(l.start, l.end, msg);
        p.i += 1;
    }
}

impl Parser<'_> {
    fn cur(&self) -> Option<Lexeme> {
        self.t.get(self.i).copied()
    }

    fn word(&self, l: Lexeme) -> &str {
        &self.text[l.start as usize..l.end as usize]
    }

    fn is(&self, op: &str) -> bool {
        matches!(self.cur(), Some(Lexeme { t: T::Op(o), .. }) if o == op)
    }

    fn eat(&mut self, op: &str) -> bool {
        let yes = self.is(op);
        if yes {
            self.i += 1;
        }
        yes
    }

    fn is_name(&self, at: usize, word: &str) -> bool {
        self.t.get(at).is_some_and(|l| l.t == T::Name && self.word(*l).eq_ignore_ascii_case(word))
    }

    fn describe(&self) -> String {
        match self.cur() {
            None => "the end of the section".into(),
            Some(l) => match l.t {
                T::Str => "a string".into(),
                T::Num => format!("number {}", self.word(l)),
                _ => format!("'{}'", self.word(l)),
            },
        }
    }

    fn error(&mut self, start: u32, end: u32, msg: String) {
        if self.last_error == Some(start) || self.errors >= MOST_ERRORS {
            return;
        }
        self.last_error = Some(start);
        self.errors += 1;
        self.out.diags.push(Diagnostic { start: start as usize, end: end.max(start + 1) as usize, severity: Severity::Error, message: msg });
    }

    /// Report a missing `op` at the token found instead, or at `open` when the section ends.
    fn expect(&mut self, op: &str, open: Option<Lexeme>) -> bool {
        if self.eat(op) {
            return true;
        }
        match (self.cur(), open) {
            (None, Some(o)) => {
                let msg = format!("this '{}' is never closed", self.word(o));
                self.error(o.start, o.end, msg);
            }
            (None, None) => {
                if let Some(l) = self.t.last().copied() {
                    self.error(l.start, l.end, format!("expected '{op}' after this"));
                }
            }
            (Some(l), _) => {
                let msg = format!("expected '{op}' but found {}", self.describe());
                self.error(l.start, l.end, msg);
            }
        }
        false
    }

    fn at_stop(&self) -> bool {
        self.cur().is_none() || self.is(")") || self.is(",") || self.is("]")
    }

    fn starts_value(&self) -> bool {
        match self.cur() {
            Some(Lexeme { t: T::Num | T::Name | T::Str | T::Bad, .. }) => true,
            Some(Lexeme { t: T::Op(o), .. }) => matches!(o, "(" | "-" | "+" | "!"),
            None => false,
        }
    }

    fn seq(&mut self) -> Lhs {
        let mut last = Lhs::No;
        loop {
            while self.eat(";") {}
            if self.at_stop() {
                break;
            }
            if self.cur().is_some_and(|l| l.t == T::Bad) {
                self.i += 1;
                continue;
            }
            if self.is_name(self.i, "function") && self.t.get(self.i + 1).is_some_and(|l| l.t == T::Name) {
                self.function();
                last = Lhs::No;
                continue;
            }
            last = self.assign();
            if self.eat(";") || self.at_stop() {
                continue;
            }
            let Some(l) = self.cur() else { break };
            if self.starts_value() {
                let msg = format!("expected ';' before {}", self.describe());
                self.error(l.start, l.end, msg);
            } else {
                let msg = format!("unexpected {}", self.describe());
                self.error(l.start, l.end, msg);
                self.i += 1;
            }
        }
        last
    }

    fn function(&mut self) {
        let def_start = self.t[self.i].start;
        self.roles[self.i] = Role::Keyword;
        self.i += 1;
        let name = self.t[self.i];
        let idx = self.out.funcs.len() as u32;
        self.roles[self.i] = Role::Def(idx);
        self.out.funcs.push(Func { name: self.word(name).to_ascii_lowercase(), start: name.start, end: name.end, def: (def_start, name.end), sec: self.sec, ..Func::default() });
        self.i += 1;
        let open = self.cur();
        if self.expect("(", None) {
            let params = self.names(idx, open);
            self.out.funcs[idx as usize].params = params;
        }
        while let Some(l) = self.cur().filter(|l| l.t == T::Name) {
            let kw = self.word(l).to_ascii_lowercase();
            if !matches!(kw.as_str(), "local" | "static" | "instance" | "global" | "globals") {
                break;
            }
            self.roles[self.i] = Role::Keyword;
            self.i += 1;
            let open = self.cur();
            if !self.expect("(", None) {
                continue;
            }
            let names: Vec<String> = self.names(idx, open).into_iter().map(|(n, _)| n).collect();
            let f = &mut self.out.funcs[idx as usize];
            match kw.as_str() {
                "local" | "static" => f.locals.extend(names),
                "instance" => f.instance.extend(names),
                _ => f.globals.get_or_insert_with(Vec::new).extend(names),
            }
        }
        let open = self.cur();
        let opened = self.expect("(", None);
        let outer = self.func.replace(idx);
        self.seq();
        self.func = outer;
        if opened {
            self.expect(")", open);
        }
        let end = self.t[..self.i].last().map_or(name.end, |l| l.end);
        self.out.funcs[idx as usize].def.1 = end;
    }

    fn names(&mut self, func: u32, open: Option<Lexeme>) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        loop {
            let Some(l) = self.cur() else {
                self.expect(")", open);
                return out;
            };
            match l.t {
                T::Op(")") => {
                    self.i += 1;
                    return out;
                }
                T::Op(",") => self.i += 1,
                T::Op("*") => {
                    if let Some(last) = out.last_mut() {
                        last.1 = true;
                    }
                    self.i += 1;
                }
                T::Name => {
                    out.push((self.word(l).to_ascii_lowercase(), false));
                    self.roles[self.i] = Role::Param(func);
                    self.i += 1;
                }
                _ => {
                    let msg = format!("unexpected {} in a list of names", self.describe());
                    self.error(l.start, l.end, msg);
                    return out;
                }
            }
        }
    }

    fn mark(&mut self, lhs: &Lhs, plain: bool) {
        for &i in lhs.each() {
            let e = &mut self.out.evs[i as usize];
            e.write = true;
            if plain {
                e.read = false;
            }
        }
    }

    fn assign(&mut self) -> Lhs {
        let lhs = self.ternary();
        if let Some(Lexeme { t: T::Op(o), .. }) = self.cur()
            && ASSIGN.contains(&o)
        {
            self.i += 1;
            self.mark(&lhs, o == "=");
            self.assign();
        }
        lhs
    }

    fn ternary(&mut self) -> Lhs {
        let c = self.logic();
        if !self.eat("?") {
            return c;
        }
        let then = self.assign();
        let other = if self.eat(":") { Some(self.assign()) } else { None };
        Lhs::join(then, other)
    }

    fn logic(&mut self) -> Lhs {
        let mut l = self.compare();
        while self.eat("&&") || self.eat("||") {
            l = self.compare();
        }
        l
    }

    fn level(&mut self, ops: &[&str], next: fn(&mut Self) -> Lhs) -> Lhs {
        let mut l = next(self);
        while ops.iter().any(|o| self.is(o)) {
            self.i += 1;
            next(self);
            l = Lhs::No;
        }
        l
    }

    fn compare(&mut self) -> Lhs {
        self.level(&["===", "!==", "==", "!=", "<=", ">=", "<", ">"], Self::bits)
    }

    fn bits(&mut self) -> Lhs {
        self.level(&["|", "&", "~"], Self::sum)
    }

    fn sum(&mut self) -> Lhs {
        self.level(&["+", "-"], Self::product)
    }

    fn product(&mut self) -> Lhs {
        self.level(&["*", "/"], Self::shift)
    }

    fn shift(&mut self) -> Lhs {
        self.level(&["<<", ">>"], Self::modulo)
    }

    fn modulo(&mut self) -> Lhs {
        self.level(&["%"], Self::power)
    }

    fn power(&mut self) -> Lhs {
        self.level(&["^"], Self::unary)
    }

    fn unary(&mut self) -> Lhs {
        if self.eat("-") || self.eat("!") {
            self.unary();
            return Lhs::No;
        }
        if self.eat("+") {
            return self.unary();
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Lhs {
        let mut l = self.primary();
        while self.is("[") {
            let open = self.cur();
            self.i += 1;
            if !self.is("]") {
                self.seq();
            }
            self.expect("]", open);
            l = Lhs::No;
        }
        l
    }

    fn primary(&mut self) -> Lhs {
        let Some(l) = self.cur() else {
            let msg = format!("expected a value but found {}", self.describe());
            if let Some(last) = self.t.last().copied() {
                self.error(last.start, last.end, msg);
            }
            return Lhs::No;
        };
        match l.t {
            T::Num => {
                self.i += 1;
                Lhs::No
            }
            T::Str => {
                while self.cur().is_some_and(|l| l.t == T::Str) {
                    self.i += 1;
                }
                Lhs::No
            }
            T::Bad => {
                self.i += 1;
                Lhs::No
            }
            T::Name if self.t.get(self.i + 1).is_some_and(|n| n.t == T::Op("(")) => self.call(),
            T::Name => {
                let idx = self.out.evs.len() as u32;
                self.out.evs.push(Ev { name: self.word(l).to_ascii_lowercase(), start: l.start, end: l.end, read: true, write: false, func: self.func, sec: self.sec, ns: false });
                self.roles[self.i] = Role::Ev(idx);
                self.i += 1;
                Lhs::One(idx)
            }
            T::Op("(") => {
                self.i += 1;
                let inner = self.seq();
                self.expect(")", Some(l));
                inner
            }
            T::Op(o) if matches!(o, ")" | "]" | "," | ";") => {
                let msg = format!("expected a value but found {}", self.describe());
                self.error(l.start, l.end, msg);
                Lhs::No
            }
            T::Op(_) => {
                let msg = format!("unexpected {}", self.describe());
                self.error(l.start, l.end, msg);
                self.i += 1;
                Lhs::No
            }
        }
    }

    fn call(&mut self) -> Lhs {
        let name = self.t[self.i];
        let open = self.t[self.i + 1];
        let lname = self.word(name).to_ascii_lowercase();
        let idx = self.out.calls.len() as u32;
        self.roles[self.i] = Role::Call(idx);
        self.i += 2;
        let builtin = docs::function(&lname);
        self.out.calls.push(Call { name: lname, start: name.start, end: name.end, args: 0, sec: self.sec, func: self.func, bare: Vec::new(), first: None });
        let mut args = 0u32;
        let mut bare = Vec::new();
        let mut first = None;
        if !self.eat(")") {
            loop {
                let before = self.i;
                let l = self.seq();
                let lone = self.i == before + 1;
                if lone && args == 0 && self.t[before].t == T::Num {
                    first = number(self.word(self.t[before]));
                }
                bare.push(match l {
                    Lhs::One(e) if lone => Some(e),
                    _ => None,
                });
                if builtin.is_some_and(|b| b.writes(args as usize)) {
                    self.mark(&l, false);
                }
                args += 1;
                if self.eat(")") {
                    break;
                }
                if !self.expect(",", Some(open)) {
                    break;
                }
            }
        }
        if self.out.calls[idx as usize].name == "while" && args == 1 && self.is("(") {
            let open = self.cur();
            self.i += 1;
            self.seq();
            self.expect(")", open);
            args = 2;
        }
        let c = &mut self.out.calls[idx as usize];
        c.args = args;
        c.bare = bare;
        c.first = first;
        Lhs::No
    }
}
