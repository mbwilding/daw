//! Strings: numbered ones from 0 to 1023, and named strings and literals from 10000. Every
//! buffer is made with room to spare up front, and a string that would outgrow it is cut, so
//! nothing allocates while the effect runs. Numbers are written by hand rather than through
//! Rust's formatting.

use crate::run::{Ext, Machine, Node};

pub const USER: usize = 1024;
pub const NAMED: usize = 10000;
pub const SCRATCH: usize = 4096;
const USER_ROOM: usize = 256;
const NAMED_ROOM: usize = 1024;
const MAX_ARGS: usize = 32;

#[derive(Default)]
pub struct Text {
    user: Box<[Vec<u8>]>,
    named: Box<[Vec<u8>]>,
}

impl Text {
    /// Strings holding `named` to begin with, and the numbered ones when `user` is set.
    pub fn new(named: &[String], user: bool) -> Text {
        let user = if user { (0..USER).map(|_| Vec::with_capacity(USER_ROOM)).collect() } else { Box::new([]) as Box<[Vec<u8>]> };
        let named = named
            .iter()
            .map(|s| {
                let mut v = Vec::with_capacity(NAMED_ROOM.max(s.len()));
                v.extend_from_slice(s.as_bytes());
                v
            })
            .collect();
        Text { user, named }
    }

    fn index(h: f64) -> Option<(bool, usize)> {
        if h.is_nan() || h < 0.0 {
            return None;
        }
        let i = (h + crate::run::CLOSE) as usize;
        if i < USER {
            Some((true, i))
        } else if i >= NAMED {
            Some((false, i - NAMED))
        } else {
            None
        }
    }

    pub fn get(&self, h: f64) -> Option<&[u8]> {
        let (user, i) = Self::index(h)?;
        if user { self.user.get(i) } else { self.named.get(i) }.map(Vec::as_slice)
    }

    fn get_mut(&mut self, h: f64) -> Option<&mut Vec<u8>> {
        let (user, i) = Self::index(h)?;
        if user { self.user.get_mut(i) } else { self.named.get_mut(i) }
    }

    /// Replace a string's text, cut to its room.
    pub fn set(&mut self, h: f64, bytes: &[u8]) {
        if let Some(s) = self.get_mut(h) {
            s.clear();
            extend(s, bytes);
        }
    }

    pub fn string(&self, h: f64) -> String {
        self.get(h).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
    }
}

/// Add bytes without growing the buffer.
pub fn extend(v: &mut Vec<u8>, bytes: &[u8]) {
    let room = v.capacity() - v.len();
    v.extend_from_slice(&bytes[..bytes.len().min(room)]);
}

fn push(v: &mut Vec<u8>, b: u8) {
    if v.len() < v.capacity() {
        v.push(b);
    }
}

fn signum(o: std::cmp::Ordering) -> f64 {
    match o {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    }
}

fn lower(a: &[u8]) -> impl Iterator<Item = u8> + '_ {
    a.iter().map(u8::to_ascii_lowercase)
}

pub fn call(m: &mut Machine, e: Ext, args: &[Node]) -> f64 {
    let mut vals = [0.0; MAX_ARGS];
    let n = args.len().min(MAX_ARGS);
    for i in 0..n {
        vals[i] = args[i].eval(m);
    }
    let v = &vals[..n];
    let a = |i: usize| v.get(i).copied().unwrap_or(0.0);
    let text = &m.text;
    let scratch = &mut m.scratch;
    scratch.clear();
    let s = |h: f64| text.get(h).unwrap_or(&[]);
    let head = |b: &[u8], n: f64| -> usize { if n >= 0.0 { (n as usize).min(b.len()) } else { b.len() } };
    match e {
        Ext::Strlen => s(a(0)).len() as f64,
        Ext::Strcmp => signum(s(a(0)).cmp(s(a(1)))),
        Ext::Stricmp => signum(lower(s(a(0))).cmp(lower(s(a(1))))),
        Ext::Strncmp => {
            let (x, y) = (s(a(0)), s(a(1)));
            signum(x[..head(x, a(2))].cmp(&y[..head(y, a(2))]))
        }
        Ext::Strnicmp => {
            let (x, y) = (s(a(0)), s(a(1)));
            signum(lower(&x[..head(x, a(2))]).cmp(lower(&y[..head(y, a(2))])))
        }
        Ext::StrGetchar => {
            let b = s(a(0));
            let i = a(1);
            let k = if i < 0.0 { b.len() as f64 + i } else { i };
            if k >= 0.0 && (k as usize) < b.len() { b[k as usize] as f64 } else { 0.0 }
        }
        Ext::Strcpy | Ext::Strncpy | Ext::StrcpyFrom | Ext::StrcpySubstr => {
            let src = s(a(1));
            let part = match e {
                Ext::Strncpy => &src[..head(src, a(2))],
                Ext::StrcpyFrom => {
                    let at = if a(2) >= 0.0 { (a(2) as usize).min(src.len()) } else { 0 };
                    &src[at..]
                }
                Ext::StrcpySubstr => {
                    let at = if a(2) >= 0.0 { (a(2) as usize).min(src.len()) } else { src.len().saturating_sub((-a(2)) as usize) };
                    let rest = &src[at..];
                    &rest[..head(rest, a(3))]
                }
                _ => src,
            };
            extend(scratch, part);
            m.text.set(a(0), &m.scratch);
            a(0)
        }
        Ext::Strcat | Ext::Strncat => {
            let src = s(a(1));
            let part = if e == Ext::Strncat { &src[..head(src, a(2))] } else { src };
            extend(scratch, s(a(0)));
            extend(scratch, part);
            m.text.set(a(0), &m.scratch);
            a(0)
        }
        Ext::StrSetchar => {
            let (h, i, c) = (a(0), a(1), a(2));
            if let Some(b) = m.text.get_mut(h) {
                let k = if i < 0.0 { b.len() as f64 + i } else { i };
                if k >= 0.0 {
                    let k = k as usize;
                    if k < b.len() {
                        b[k] = c as i64 as u8;
                    } else if k == b.len() {
                        push(b, c as i64 as u8);
                    }
                }
            }
            h
        }
        Ext::Sprintf => {
            format(s(a(1)), &v[2.min(n)..], text, scratch);
            m.text.set(a(0), &m.scratch);
            a(0)
        }
        Ext::Printf => {
            format(s(a(0)), &v[1.min(n)..], text, scratch);
            if let Some(out) = m.print.as_mut() {
                out.push_str(&String::from_utf8_lossy(&m.scratch));
            }
            m.scratch.len() as f64
        }
        _ => 0.0,
    }
}

/// Write `fmt` with each `%` conversion filled from `args`, as C's printf does.
pub fn format(fmt: &[u8], args: &[f64], text: &Text, out: &mut Vec<u8>) {
    let mut args = args.iter().copied();
    let mut i = 0;
    while i < fmt.len() {
        let c = fmt[i];
        i += 1;
        if c != b'%' {
            push(out, c);
            continue;
        }
        if fmt.get(i) == Some(&b'%') {
            push(out, b'%');
            i += 1;
            continue;
        }
        let (mut left, mut zero, mut plus, mut space) = (false, false, false, false);
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => {}
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        while let Some(d) = fmt.get(i).filter(|d| d.is_ascii_digit()) {
            width = width * 10 + (d - b'0') as usize;
            i += 1;
        }
        let mut prec: Option<usize> = None;
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            let mut p = 0;
            while let Some(d) = fmt.get(i).filter(|d| d.is_ascii_digit()) {
                p = p * 10 + (d - b'0') as usize;
                i += 1;
            }
            prec = Some(p.min(30));
        }
        while matches!(fmt.get(i), Some(b'l' | b'h' | b'L' | b'q')) {
            i += 1;
        }
        let Some(&conv) = fmt.get(i) else { break };
        i += 1;
        let mut field = Field::default();
        let x = if conv == b's' || conv == b'c' || conv.is_ascii_alphabetic() { args.next().unwrap_or(0.0) } else { 0.0 };
        match conv {
            b'd' | b'i' | b'u' => field.int(x as i64, plus, space),
            b'x' | b'X' => field.hex(x as i64 as u64, conv == b'X'),
            b'f' | b'F' => field.fixed(x, prec.unwrap_or(6), plus, space),
            b'e' | b'E' => field.exp(x, prec.unwrap_or(6), plus, space),
            b'g' | b'G' => field.general(x, prec.unwrap_or(6), plus, space),
            b'c' => {
                let mut v = x as i64 as u64;
                let mut bytes = [0u8; 8];
                let mut k = 0;
                while v > 0 && k < 8 {
                    bytes[k] = (v & 0xff) as u8;
                    v >>= 8;
                    k += 1;
                }
                for b in bytes[..k.max(1)].iter().rev() {
                    field.push(*b);
                }
            }
            b's' => {
                let s = text.get(x).unwrap_or(&[]);
                let s = &s[..prec.map_or(s.len(), |p| p.min(s.len()))];
                pad(out, s, width, left, false);
                continue;
            }
            _ => continue,
        }
        let zero = zero && !left && matches!(conv, b'd' | b'i' | b'u' | b'x' | b'X' | b'f' | b'F' | b'e' | b'E' | b'g' | b'G');
        pad(out, field.bytes(), width, left, zero);
    }
}

fn pad(out: &mut Vec<u8>, s: &[u8], width: usize, left: bool, zero: bool) {
    let fill = width.saturating_sub(s.len());
    if left {
        extend(out, s);
        (0..fill).for_each(|_| push(out, b' '));
    } else if zero {
        let sign = s.first().filter(|c| matches!(c, b'-' | b'+' | b' ')).is_some() as usize;
        extend(out, &s[..sign]);
        (0..fill).for_each(|_| push(out, b'0'));
        extend(out, &s[sign..]);
    } else {
        (0..fill).for_each(|_| push(out, b' '));
        extend(out, s);
    }
}

/// One conversion's text, built in place.
struct Field {
    buf: [u8; 96],
    len: usize,
}

impl Default for Field {
    fn default() -> Self {
        Field { buf: [0; 96], len: 0 }
    }
}

impl Field {
    fn push(&mut self, b: u8) {
        if self.len < self.buf.len() {
            self.buf[self.len] = b;
            self.len += 1;
        }
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    fn sign(&mut self, negative: bool, plus: bool, space: bool) {
        if negative {
            self.push(b'-');
        } else if plus {
            self.push(b'+');
        } else if space {
            self.push(b' ');
        }
    }

    fn digits(&mut self, mut v: u128, min: usize) {
        let mut tmp = [0u8; 40];
        let mut k = 0;
        while (v > 0 || k < min.max(1)) && k < tmp.len() {
            tmp[k] = b'0' + (v % 10) as u8;
            v /= 10;
            k += 1;
        }
        for d in tmp[..k].iter().rev() {
            self.push(*d);
        }
    }

    fn int(&mut self, v: i64, plus: bool, space: bool) {
        self.sign(v < 0, plus, space);
        self.digits(v.unsigned_abs() as u128, 1);
    }

    fn hex(&mut self, v: u64, upper: bool) {
        let digits: &[u8; 16] = if upper { b"0123456789ABCDEF" } else { b"0123456789abcdef" };
        let mut tmp = [0u8; 16];
        let mut k = 0;
        let mut v = v;
        while v > 0 || k == 0 {
            tmp[k] = digits[(v & 15) as usize];
            v >>= 4;
            k += 1;
        }
        for d in tmp[..k].iter().rev() {
            self.push(*d);
        }
    }

    fn special(&mut self, v: f64, plus: bool, space: bool) -> bool {
        if v.is_nan() {
            b"nan".iter().for_each(|&b| self.push(b));
            return true;
        }
        if v.is_infinite() {
            self.sign(v < 0.0, plus, space);
            b"inf".iter().for_each(|&b| self.push(b));
            return true;
        }
        false
    }

    fn fixed(&mut self, v: f64, prec: usize, plus: bool, space: bool) {
        if self.special(v, plus, space) {
            return;
        }
        let a = v.abs();
        if a >= 1e30 {
            return self.exp(v, prec, plus, space);
        }
        let scale = 10f64.powi(prec as i32);
        let scaled = (a * scale).round();
        let units = 10u128.pow(prec as u32);
        let n = scaled as u128;
        self.sign(v < 0.0 && n > 0, plus, space);
        self.digits(n / units, 1);
        if prec > 0 {
            self.push(b'.');
            self.digits(n % units, prec);
        }
    }

    fn exp(&mut self, v: f64, prec: usize, plus: bool, space: bool) {
        if self.special(v, plus, space) {
            return;
        }
        let a = v.abs();
        let mut e = if a == 0.0 { 0 } else { a.log10().floor() as i32 };
        let mut mant = a / 10f64.powi(e);
        if (mant * 10f64.powi(prec as i32)).round() >= 10f64.powi(prec as i32 + 1) {
            mant /= 10.0;
            e += 1;
        }
        self.fixed(if v < 0.0 { -mant } else { mant }, prec, plus, space);
        self.push(b'e');
        self.push(if e < 0 { b'-' } else { b'+' });
        self.digits(e.unsigned_abs() as u128, 2);
    }

    fn general(&mut self, v: f64, prec: usize, plus: bool, space: bool) {
        if self.special(v, plus, space) {
            return;
        }
        let p = prec.max(1);
        let e = if v == 0.0 { 0 } else { v.abs().log10().floor() as i32 };
        let start = self.len;
        let exp_form = e < -4 || e >= p as i32;
        if exp_form {
            self.exp(v, p - 1, plus, space);
        } else {
            self.fixed(v, (p as i32 - 1 - e).max(0) as usize, plus, space);
        }
        let (body_end, tail) = match self.buf[start..self.len].iter().position(|&b| b == b'e') {
            Some(k) => (start + k, self.len),
            None => (self.len, self.len),
        };
        if self.buf[start..body_end].contains(&b'.') {
            let mut cut = body_end;
            while cut > start && self.buf[cut - 1] == b'0' {
                cut -= 1;
            }
            if cut > start && self.buf[cut - 1] == b'.' {
                cut -= 1;
            }
            let moved = tail - body_end;
            self.buf.copy_within(body_end..tail, cut);
            self.len = cut + moved;
        }
    }
}
