//! EEL2 code as tokens with their byte ranges, carrying on past anything it can't read.

use super::{Diagnostic, Severity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum T {
    Num,
    Name,
    Str,
    Op(&'static str),
    /// Something that isn't a token, already reported.
    Bad,
}

#[derive(Clone, Copy, Debug)]
pub struct Lexeme {
    pub start: u32,
    pub end: u32,
    pub t: T,
}

const OPS: [&str; 40] = [
    "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "^=", "|=", "&=", "~=", "+", "-", "*", "/", "%", "^", "|", "&", "~", "!", "<", ">", "=", "?",
    ":", "(", ")", "[", "]", ",", ";",
];

fn name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.'
}

/// Where the line holding byte `i` ends.
fn line_end(b: &[u8], i: usize, to: usize) -> usize {
    b[i..to].iter().position(|&c| c == b'\n').map_or(to, |p| i + p)
}

/// Read `text[from..to]` into `out`, comments into `comments`, and problems into `diags`.
pub fn lex(text: &str, from: usize, to: usize, out: &mut Vec<Lexeme>, comments: &mut Vec<(u32, u32)>, diags: &mut Vec<Diagnostic>) {
    let b = text.as_bytes();
    let mut i = from;
    let bad = |diags: &mut Vec<Diagnostic>, s: usize, e: usize, msg: String| diags.push(Diagnostic { start: s, end: e.max(s + 1).min(to.max(s + 1)), severity: Severity::Error, message: msg });
    while i < to {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let push = |out: &mut Vec<Lexeme>, end: usize, t: T| out.push(Lexeme { start: start as u32, end: end as u32, t });
        if c == b'/' && b.get(i + 1) == Some(&b'/') && i + 1 < to {
            i = line_end(b, i, to);
            comments.push((start as u32, i as u32));
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') && i + 1 < to {
            i += 2;
            while i < to && !(b[i] == b'*' && i + 1 < to && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(to);
            comments.push((start as u32, i as u32));
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && i + 1 < to && b[i + 1].is_ascii_digit()) {
            if c == b'0' && i + 1 < to && matches!(b[i + 1], b'x' | b'X') {
                i += 2;
                while i < to && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
            } else {
                while i < to && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                if i < to && matches!(b[i], b'e' | b'E') {
                    let mut j = i + 1;
                    if j < to && matches!(b[j], b'+' | b'-') {
                        j += 1;
                    }
                    if j < to && b[j].is_ascii_digit() {
                        i = j;
                        while i < to && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                let t = &text[start..i];
                if t.parse::<f64>().is_err() && t.trim_end_matches('.').parse::<f64>().is_err() {
                    bad(diags, start, i, format!("{t} isn't a number"));
                    push(out, i, T::Bad);
                    continue;
                }
            }
            push(out, i, T::Num);
            continue;
        }
        if c == b'$' {
            let low = |k: usize| (i + 1 + k < to).then(|| b[i + 1 + k].to_ascii_lowercase());
            let next = low(0);
            let end = match next {
                Some(b'x') if i + 2 < to && b[i + 2].is_ascii_hexdigit() => {
                    let mut j = i + 2;
                    while j < to && b[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                    Some(j)
                }
                Some(b'~') => {
                    let mut j = i + 2;
                    while j < to && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    Some(j)
                }
                Some(b'\'') => text[i + 2..to].find('\'').map(|e| i + 2 + e + 1).or_else(|| {
                    bad(diags, start, line_end(b, i, to), "this character literal has no closing quote".into());
                    None
                }),
                Some(b'p') if low(1) == Some(b'i') => Some(i + 3),
                Some(b'p') if low(1) == Some(b'h') && low(2) == Some(b'i') => Some(i + 4),
                Some(b'e') => Some(i + 2),
                _ => {
                    let e = (i + 1..to).find(|&j| !name_char(b[j])).unwrap_or(to).max(i + 1);
                    bad(diags, start, e, format!("unknown constant {}", &text[start..e]));
                    None
                }
            };
            match end {
                Some(e) => {
                    i = e;
                    push(out, i, T::Num);
                }
                None => {
                    i = (i + 1..to).find(|&j| !name_char(b[j]) && b[j] != b'\'').unwrap_or(to).max(i + 1);
                    push(out, i, T::Bad);
                }
            }
            continue;
        }
        if c == b'\'' {
            match text[i + 1..to].find('\'') {
                Some(e) => {
                    i = i + 1 + e + 1;
                    push(out, i, T::Num);
                }
                None => {
                    let e = line_end(b, i, to);
                    bad(diags, start, e, "this character literal has no closing quote".into());
                    i = e;
                    push(out, i, T::Bad);
                }
            }
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut closed = false;
            while i < to {
                match b[i] {
                    b'"' if i + 1 < to && b[i + 1] == b'"' => i += 2,
                    b'"' => {
                        i += 1;
                        closed = true;
                        break;
                    }
                    b'\\' => i += 2,
                    _ => i += 1,
                }
            }
            i = i.min(to);
            if closed {
                push(out, i, T::Str);
            } else {
                bad(diags, start, line_end(b, start, to), "this string has no closing quote".into());
                push(out, i, T::Bad);
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'#' || (c == b'.' && i + 1 < to && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_')) {
            i += 1;
            while i < to && name_char(b[i]) {
                i += 1;
            }
            push(out, i, T::Name);
            continue;
        }
        match OPS.iter().find(|o| text[i..to].starts_with(**o)) {
            Some(op) => {
                i += op.len();
                push(out, i, T::Op(op));
            }
            None => {
                let ch = text[i..].chars().next().unwrap_or(' ');
                i += ch.len_utf8();
                bad(diags, start, i, format!("unexpected character '{ch}'"));
                push(out, i, T::Bad);
            }
        }
    }
}
