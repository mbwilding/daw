//! EEL2 tokens as a syntax tree, with the language's own precedence.

use crate::Error;
use crate::lex::{Tok, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Shl,
    Shr,
    Or,
    And,
    Xor,
    Eq,
    Ne,
    ExactEq,
    ExactNe,
    Lt,
    Gt,
    Le,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ast {
    Num(f64),
    Str(String),
    Name(String),
    /// `base[index]`, or `base[]` with no index.
    Index(Box<Ast>, Option<Box<Ast>>),
    Call(String, Vec<Ast>),
    Neg(Box<Ast>),
    Not(Box<Ast>),
    Bin(Bin, Box<Ast>, Box<Ast>),
    AndAlso(Box<Ast>, Box<Ast>),
    OrElse(Box<Ast>, Box<Ast>),
    Cond(Box<Ast>, Box<Ast>, Option<Box<Ast>>),
    /// `target = value`, or `target op= value` with the operator.
    Assign(Option<Bin>, Box<Ast>, Box<Ast>),
    Seq(Vec<Ast>),
    Function(Box<Function>),
    /// A statement and the line it starts on.
    At(u32, Box<Ast>),
}

impl Default for Ast {
    fn default() -> Self {
        Ast::Num(0.0)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Function {
    pub name: String,
    /// Each parameter, and whether it takes a namespace (`name*`) rather than a value.
    pub params: Vec<(String, bool)>,
    pub locals: Vec<String>,
    pub instance: Vec<String>,
    /// The globals it may reach, when it names them: then other plain names are its own.
    pub globals: Option<Vec<String>>,
    pub body: Ast,
    pub line: u32,
}

pub fn parse(tokens: &[Token]) -> Result<Ast, Error> {
    let mut p = Parser { t: tokens, i: 0 };
    let ast = p.seq()?;
    if p.i < p.t.len() {
        return Err(p.error(&format!("unexpected {}", p.describe())));
    }
    Ok(ast)
}

/// An assignment, which binds to the last operand of `&&` and `||` before it as EEL2 does:
/// `a && b = c` sets `b` only when `a` holds.
fn assign_into(op: Option<Bin>, lhs: Ast, rhs: Ast) -> Ast {
    match lhs {
        Ast::AndAlso(a, b) => Ast::AndAlso(a, Box::new(assign_into(op, *b, rhs))),
        Ast::OrElse(a, b) => Ast::OrElse(a, Box::new(assign_into(op, *b, rhs))),
        lhs => Ast::Assign(op, Box::new(lhs), Box::new(rhs)),
    }
}

struct Parser<'a> {
    t: &'a [Token],
    i: usize,
}

const ASSIGN: [(&str, Option<Bin>); 10] = [
    ("=", None),
    ("+=", Some(Bin::Add)),
    ("-=", Some(Bin::Sub)),
    ("*=", Some(Bin::Mul)),
    ("/=", Some(Bin::Div)),
    ("%=", Some(Bin::Mod)),
    ("^=", Some(Bin::Pow)),
    ("|=", Some(Bin::Or)),
    ("&=", Some(Bin::And)),
    ("~=", Some(Bin::Xor)),
];

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.t.get(self.i).map(|t| &t.tok)
    }

    fn line(&self) -> u32 {
        self.t.get(self.i).or_else(|| self.t.last()).map_or(0, |t| t.line)
    }

    fn error(&self, msg: &str) -> Error {
        Error { line: self.line(), msg: msg.to_string() }
    }

    fn describe(&self) -> String {
        match self.peek() {
            None => "end of code".into(),
            Some(Tok::Op(o)) => format!("'{o}'"),
            Some(Tok::Name(n)) => format!("'{n}'"),
            Some(Tok::Num(n)) => format!("number {n}"),
            Some(Tok::Str(_)) => "string".into(),
        }
    }

    fn is(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }

    fn eat(&mut self, op: &str) -> bool {
        let yes = self.is(op);
        if yes {
            self.i += 1;
        }
        yes
    }

    fn expect(&mut self, op: &str) -> Result<(), Error> {
        if self.eat(op) { Ok(()) } else { Err(self.error(&format!("expected '{op}' but found {}", self.describe()))) }
    }

    /// Statements split by `;`, up to a closing bracket, a comma or the end.
    fn seq(&mut self) -> Result<Ast, Error> {
        let mut items = Vec::new();
        loop {
            while self.eat(";") {}
            if self.peek().is_none() || self.is(")") || self.is(",") || self.is("]") {
                break;
            }
            if matches!(self.peek(), Some(Tok::Name(n)) if n == "function") && matches!(self.t.get(self.i + 1).map(|t| &t.tok), Some(Tok::Name(_))) {
                items.push(Ast::Function(Box::new(self.function()?)));
                continue;
            }
            let line = self.line();
            items.push(Ast::At(line, Box::new(self.assign()?)));
            if !self.eat(";") {
                break;
            }
        }
        Ok(match items.pop() {
            Some(Ast::At(_, a)) if items.is_empty() => *a,
            Some(last) => {
                items.push(last);
                Ast::Seq(items)
            }
            None => Ast::Seq(items),
        })
    }

    fn function(&mut self) -> Result<Function, Error> {
        let line = self.line();
        self.i += 1;
        let Some(Tok::Name(name)) = self.peek() else { return Err(self.error("expected a function name")) };
        let mut f = Function { name: name.clone(), line, ..Function::default() };
        self.i += 1;
        self.expect("(")?;
        f.params = self.names()?.into_iter().collect();
        while let Some(Tok::Name(kw)) = self.peek() {
            let list = match kw.as_str() {
                "local" | "static" => &mut f.locals,
                "instance" => &mut f.instance,
                "global" | "globals" => f.globals.get_or_insert_with(Vec::new),
                _ => break,
            };
            self.i += 1;
            self.expect("(")?;
            let names = self.names()?;
            list.extend(names.into_iter().map(|(n, _)| n));
        }
        self.expect("(")?;
        f.body = self.seq()?;
        self.expect(")")?;
        Ok(f)
    }

    /// Names up to a closing bracket, split by spaces or commas, each with whether a `*`
    /// follows it.
    fn names(&mut self) -> Result<Vec<(String, bool)>, Error> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Op(")")) => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(Tok::Op(",")) => self.i += 1,
                Some(Tok::Op("*")) => {
                    if let Some(last) = out.last_mut() {
                        last.1 = true;
                    }
                    self.i += 1;
                }
                Some(Tok::Name(n)) => {
                    out.push((n.clone(), false));
                    self.i += 1;
                }
                _ => return Err(self.error(&format!("unexpected {} in a name list", self.describe()))),
            }
        }
    }

    fn assign(&mut self) -> Result<Ast, Error> {
        let lhs = self.ternary()?;
        if let Some(Tok::Op(o)) = self.peek()
            && let Some(&(_, op)) = ASSIGN.iter().find(|(s, _)| s == o)
        {
            self.i += 1;
            let rhs = self.assign()?;
            return Ok(assign_into(op, lhs, rhs));
        }
        Ok(lhs)
    }

    fn ternary(&mut self) -> Result<Ast, Error> {
        let cond = self.logic()?;
        if !self.eat("?") {
            return Ok(cond);
        }
        let then = self.assign()?;
        let other = if self.eat(":") { Some(Box::new(self.assign()?)) } else { None };
        Ok(Ast::Cond(Box::new(cond), Box::new(then), other))
    }

    fn logic(&mut self) -> Result<Ast, Error> {
        let mut lhs = self.compare()?;
        loop {
            if self.eat("&&") {
                lhs = Ast::AndAlso(Box::new(lhs), Box::new(self.compare()?));
            } else if self.eat("||") {
                lhs = Ast::OrElse(Box::new(lhs), Box::new(self.compare()?));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn level(&mut self, ops: &[(&str, Bin)], next: fn(&mut Self) -> Result<Ast, Error>) -> Result<Ast, Error> {
        let mut lhs = next(self)?;
        'outer: loop {
            for &(s, op) in ops {
                if self.eat(s) {
                    lhs = Ast::Bin(op, Box::new(lhs), Box::new(next(self)?));
                    continue 'outer;
                }
            }
            return Ok(lhs);
        }
    }

    fn compare(&mut self) -> Result<Ast, Error> {
        self.level(&[("===", Bin::ExactEq), ("!==", Bin::ExactNe), ("==", Bin::Eq), ("!=", Bin::Ne), ("<=", Bin::Le), (">=", Bin::Ge), ("<", Bin::Lt), (">", Bin::Gt)], Self::bits)
    }

    fn bits(&mut self) -> Result<Ast, Error> {
        self.level(&[("|", Bin::Or), ("&", Bin::And), ("~", Bin::Xor)], Self::sum)
    }

    fn sum(&mut self) -> Result<Ast, Error> {
        self.level(&[("+", Bin::Add), ("-", Bin::Sub)], Self::product)
    }

    fn product(&mut self) -> Result<Ast, Error> {
        self.level(&[("*", Bin::Mul), ("/", Bin::Div)], Self::shift)
    }

    fn shift(&mut self) -> Result<Ast, Error> {
        self.level(&[("<<", Bin::Shl), (">>", Bin::Shr)], Self::modulo)
    }

    fn modulo(&mut self) -> Result<Ast, Error> {
        self.level(&[("%", Bin::Mod)], Self::power)
    }

    fn power(&mut self) -> Result<Ast, Error> {
        self.level(&[("^", Bin::Pow)], Self::unary)
    }

    fn unary(&mut self) -> Result<Ast, Error> {
        if self.eat("-") {
            return Ok(match self.unary()? {
                Ast::Num(n) => Ast::Num(-n),
                a => Ast::Neg(Box::new(a)),
            });
        }
        if self.eat("+") {
            return self.unary();
        }
        if self.eat("!") {
            return Ok(Ast::Not(Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Ast, Error> {
        let mut a = self.primary()?;
        while self.eat("[") {
            let index = if self.is("]") { None } else { Some(Box::new(self.seq()?)) };
            self.expect("]")?;
            a = Ast::Index(Box::new(a), index);
        }
        Ok(a)
    }

    fn primary(&mut self) -> Result<Ast, Error> {
        match self.peek() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Ast::Num(*n))
            }
            Some(Tok::Str(s)) => {
                self.i += 1;
                let mut s = s.clone();
                while let Some(Tok::Str(more)) = self.peek() {
                    s.push_str(more);
                    self.i += 1;
                }
                Ok(Ast::Str(s))
            }
            Some(Tok::Name(n)) => {
                self.i += 1;
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.seq()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    if n == "while" && args.len() == 1 && self.eat("(") {
                        args.push(self.seq()?);
                        self.expect(")")?;
                    }
                    return Ok(Ast::Call(n.clone(), args));
                }
                Ok(Ast::Name(n.clone()))
            }
            Some(Tok::Op("(")) => {
                self.i += 1;
                let inner = self.seq()?;
                self.expect(")")?;
                Ok(inner)
            }
            _ => Err(self.error(&format!("unexpected {}", self.describe()))),
        }
    }
}
