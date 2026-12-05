//! EEL2 source as tokens.

use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    /// A variable or function name, lower case, dots and a leading `#` kept.
    Name(String),
    Str(String),
    /// An operator or punctuation.
    Op(&'static str),
}

/// A token and the line it starts on, counted from the code's first line.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

const OPS: [&str; 40] = [
    "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "^=", "|=", "&=", "~=", "+", "-", "*", "/", "%", "^", "|", "&", "~", "!", "<", ">", "=", "?",
    ":", "(", ")", "[", "]", ",", ";",
];

fn name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.'
}

/// Split code into tokens. `first_line` numbers the lines for errors.
pub fn lex(src: &str, first_line: u32) -> Result<Vec<Token>, Error> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = first_line;
    let err = |line: u32, msg: String| Error { line, msg };
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        let at = line;
        let push = |out: &mut Vec<Token>, tok| out.push(Token { tok, line: at });
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            if c == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X')) {
                let start = i + 2;
                i = start;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                push(&mut out, Tok::Num(u64::from_str_radix(&src[start..i], 16).unwrap_or(0) as f64));
                continue;
            }
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && matches!(b[i], b'e' | b'E') {
                let mut j = i + 1;
                if j < b.len() && matches!(b[j], b'+' | b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    i = j;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text = &src[start..i];
            let v = text.parse::<f64>().or_else(|_| text.trim_end_matches('.').parse::<f64>()).map_err(|_| err(at, format!("bad number {text}")))?;
            push(&mut out, Tok::Num(v));
            continue;
        }
        if c == b'$' {
            let rest = &src[i + 1..];
            let lower = rest.get(..3).map(str::to_ascii_lowercase).unwrap_or_else(|| rest.to_ascii_lowercase());
            if matches!(b.get(i + 1), Some(b'x' | b'X')) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) {
                let start = i + 2;
                i = start;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                push(&mut out, Tok::Num(u64::from_str_radix(&src[start..i], 16).unwrap_or(0) as f64));
            } else if b.get(i + 1) == Some(&b'~') {
                let start = i + 2;
                i = start;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let bits: u32 = src[start..i].parse().unwrap_or(0);
                push(&mut out, Tok::Num(if bits >= 64 { u64::MAX as f64 } else { ((1u64 << bits) - 1) as f64 }));
            } else if b.get(i + 1) == Some(&b'\'') {
                let start = i + 2;
                let end = src[start..].find('\'').map(|e| start + e).ok_or_else(|| err(at, "unclosed $' literal".into()))?;
                push(&mut out, Tok::Num(chars_value(&src[start..end])));
                i = end + 1;
            } else if lower.starts_with("pi") {
                push(&mut out, Tok::Num(std::f64::consts::PI));
                i += 3;
            } else if lower.starts_with("phi") {
                push(&mut out, Tok::Num(std::f64::consts::GOLDEN_RATIO));
                i += 4;
            } else if lower.starts_with('e') {
                push(&mut out, Tok::Num(std::f64::consts::E));
                i += 2;
            } else {
                return Err(err(at, format!("unknown constant ${}", rest.chars().take(4).collect::<String>())));
            }
            continue;
        }
        if c == b'\'' {
            let start = i + 1;
            let end = src[start..].find('\'').map(|e| start + e).ok_or_else(|| err(at, "unclosed character literal".into()))?;
            push(&mut out, Tok::Num(chars_value(&src[start..end])));
            i = end + 1;
            continue;
        }
        if c == b'"' {
            let mut s = String::new();
            i += 1;
            loop {
                let Some(&ch) = b.get(i) else { return Err(err(at, "unclosed string".into())) };
                match ch {
                    b'"' if b.get(i + 1) == Some(&b'"') => {
                        s.push('"');
                        i += 2;
                    }
                    b'"' => {
                        i += 1;
                        break;
                    }
                    b'\\' => {
                        let e = b.get(i + 1).copied().unwrap_or(b'\\');
                        match e {
                            b'n' => s.push('\n'),
                            b't' => s.push('\t'),
                            b'r' => s.push('\r'),
                            b'0' => s.push('\0'),
                            b'x' => {
                                let hex = src.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok());
                                if let Some(v) = hex {
                                    s.push(v as char);
                                    i += 2;
                                }
                            }
                            other => s.push(other as char),
                        }
                        i += 2;
                    }
                    _ => {
                        if ch == b'\n' {
                            line += 1;
                        }
                        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
                        s.push_str(&src[i..i + ch_len]);
                        i += ch_len;
                    }
                }
            }
            push(&mut out, Tok::Str(s));
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'#' || (c == b'.' && b.get(i + 1).is_some_and(|&n| n.is_ascii_alphabetic() || n == b'_')) {
            let start = i;
            i += 1;
            while i < b.len() && name_char(b[i]) {
                i += 1;
            }
            push(&mut out, Tok::Name(src[start..i].to_ascii_lowercase()));
            continue;
        }
        let Some(op) = OPS.iter().find(|o| src[i..].starts_with(**o)) else {
            return Err(err(at, format!("unexpected character {:?}", src[i..].chars().next().unwrap_or(' '))));
        };
        push(&mut out, Tok::Op(op));
        i += op.len();
    }
    Ok(out)
}

/// A character literal's value: its bytes packed big end first, as `'ab'` is 0x6162.
fn chars_value(s: &str) -> f64 {
    let mut v: u64 = 0;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let mut c = bytes[i];
        if c == b'\\' && i + 1 < bytes.len() {
            i += 1;
            c = match bytes[i] {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'0' => 0,
                o => o,
            };
        }
        v = (v << 8) | c as u64;
        i += 1;
    }
    v as f64
}
